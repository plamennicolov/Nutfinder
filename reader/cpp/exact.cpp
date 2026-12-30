// The only part of Nutfinder that is not Rust: a thin layer over OpenCASCADE.
//
// It reads STEP, IGES and BREP data into one document, makes triangles, and returns the model as a GLB file together with
// its real edges. No C++ exception may leave this file, because Rust cannot catch it.
#include <BRepAdaptor_Curve.hxx>
#include <BRepAdaptor_Surface.hxx>
#include <BRepBuilderAPI_Copy.hxx>
#include <BRepBuilderAPI_NurbsConvert.hxx>
#include <BRepGProp.hxx>
#include <BRepLib_ToolTriangulatedShape.hxx>
#include <BRepMesh_IncrementalMesh.hxx>
#include <BRepTools.hxx>
#include <BRep_Builder.hxx>
#include <BRep_Tool.hxx>
#include <BinTools.hxx>
#include <BinTools_ShapeSet.hxx>
#include <GProp_GProps.hxx>
#include <IGESCAFControl_Reader.hxx>
#include <Message.hxx>
#include <Message_Messenger.hxx>
#include <NCollection_IndexedMap.hxx>
#include <NCollection_IndexedDataMap.hxx>
#include <Poly_PolygonOnTriangulation.hxx>
#include <Poly_Triangulation.hxx>
#include <RWGltf_CafWriter.hxx>
#include <STEPCAFControl_Reader.hxx>
#include <ShapeFix_Shape.hxx>
#include <Standard_Failure.hxx>
#include <TDF_Label.hxx>
#include <TDF_Tool.hxx>
#include <TDocStd_Document.hxx>
#include <TopExp.hxx>
#include <TopExp_Explorer.hxx>
#include <TopTools_ShapeMapHasher.hxx>
#include <TopoDS.hxx>
#include <TopoDS_Edge.hxx>
#include <TopoDS_Face.hxx>
#include <Quantity_Color.hxx>
#include <XCAFDoc_ColorTool.hxx>
#include <XCAFDoc_DocumentTool.hxx>
#include <XCAFDoc_ShapeTool.hxx>
#include <gp_Cone.hxx>
#include <gp_Cylinder.hxx>
#include <gp_Pln.hxx>
#include <gp_Sphere.hxx>
#include <gp_Torus.hxx>

#ifdef _WIN32
#include <io.h>
#else
#include <unistd.h>
#endif

#include <cmath>
#include <cstdint>
#include <cstring>
#include <functional>
#include <istream>
#include <streambuf>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace {

// ---- Reading from memory ----

struct Bytes : std::streambuf {
    Bytes(const char* data, size_t size) {
        char* start = const_cast<char*>(data);
        setg(start, start, start + size);
    }
    pos_type seekoff(off_type off, std::ios_base::seekdir from, std::ios_base::openmode) override {
        char* base = from == std::ios_base::beg ? eback() : from == std::ios_base::cur ? gptr() : egptr();
        if (off < eback() - base || off > egptr() - base) return pos_type(off_type(-1));
        setg(eback(), base + off, egptr());
        return pos_type(gptr() - eback());
    }
    pos_type seekpos(pos_type at, std::ios_base::openmode mode) override {
        return seekoff(off_type(at), std::ios_base::beg, mode);
    }
};

struct Same {
    bool operator()(const TopoDS_Shape& a, const TopoDS_Shape& b) const { return a.IsSame(b); }
};
using Hash = TopTools_ShapeMapHasher;

struct Matrix {
    double v[3][4];
    explicit Matrix(const gp_Trsf& move) {
        for (int r = 0; r < 3; r++)
            for (int c = 0; c < 4; c++) v[r][c] = move.Value(r + 1, c + 1);
    }
    void apply(const double* p, double* out) const {
        for (int r = 0; r < 3; r++) out[r] = v[r][0] * p[0] + v[r][1] * p[1] + v[r][2] * p[2] + v[r][3];
    }
};

using Points = std::vector<double>;  // six numbers for each line segment

bool has(const TopoDS_Shape& shape, TopAbs_ShapeEnum kind, TopAbs_ShapeEnum avoid = TopAbs_SHAPE) {
    return TopExp_Explorer(shape, kind, avoid).More();
}

// ---- Triangles ----

// Largest turn between two neighbouring segments of a curve, in radians, by the number of faces in the model.
// 0.1 draws a full circle with 63 segments. Machines with very many faces get fewer, so that they still open fast.
double smoothness(int64_t faces) {
    return faces <= 800 ? 0.1 : faces <= 3000 ? 0.14 : faces <= 12000 ? 0.2 : faces <= 40000 ? 0.3 : 0.4;
}

double area(const Handle(Poly_Triangulation) & mesh) {
    double total = 0;
    for (int i = 1; i <= mesh->NbTriangles(); i++) {
        int a, b, c;
        mesh->Triangle(i).Get(a, b, c);
        const gp_Pnt p = mesh->Node(a);
        total += gp_Vec(p, mesh->Node(b)).Crossed(gp_Vec(p, mesh->Node(c))).Magnitude();
    }
    return total / 2;
}

TopoDS_Shape fixed(const TopoDS_Shape& shape) {
    ShapeFix_Shape fix(shape);
    fix.Perform();
    return fix.Shape();
}

Handle(Poly_Triangulation) mesh_alone(const TopoDS_Face& face, double angle) {
    GProp_GProps exact;
    BRepGProp::SurfaceProperties(face, exact);
    const std::function<TopoDS_Shape()> versions[] = {
        [&] { return BRepBuilderAPI_NurbsConvert(face, true).Shape(); },
        [&] { return BRepBuilderAPI_Copy(face).Shape(); },
        [&] { return fixed(BRepBuilderAPI_Copy(face).Shape()); },
    };
    for (double turn : {angle, 0.25, 0.4}) {
        for (const auto& version : versions) {
            TopoDS_Face other;
            try {
                other = TopoDS::Face(version());
                BRepMesh_IncrementalMesh(other, 0.05, true, turn, false);
            } catch (const Standard_Failure&) {  // also shapes that are no longer a single face
                continue;
            }
            TopLoc_Location place;
            Handle(Poly_Triangulation) mesh = BRep_Tool::Triangulation(other, place);
            if (mesh.IsNull() || !mesh->NbTriangles()) continue;
            // Exact normals, as the writer computes for all other faces. Averaged ones differ where a cone closes on
            // itself, and its outline would then have a gap.
            BRepLib_ToolTriangulatedShape::ComputeNormals(other, mesh);
            if (!mesh->HasNormals()) mesh->ComputeNormals();
            if (!place.IsIdentity()) {
                const gp_Trsf move = place.Transformation();
                for (int i = 1; i <= mesh->NbNodes(); i++) {
                    mesh->SetNode(i, mesh->Node(i).Transformed(move));
                    mesh->SetNormal(i, mesh->Normal(i).Transformed(move));
                }
            }
            if (exact.Mass() > 0 && std::abs(area(mesh) / exact.Mass() - 1) > 0.1) continue;  // another surface
            mesh->RemoveUVNodes();  // they belong to the other version
            return mesh;
        }
    }
    return {};
}

// The mesher silently leaves out some faces, mostly small cones such as countersinks, which leaves holes in the model.
// Mesh those again one by one, as slightly different versions of the same surface. Returns how many still fail.
int64_t repair(const std::vector<TopoDS_Shape>& shapes, double angle) {
    int64_t missing = 0;
    std::unordered_set<TopoDS_Shape, Hash, Same> tried;
    for (const auto& shape : shapes) {
        for (TopExp_Explorer walk(shape, TopAbs_FACE); walk.More(); walk.Next()) {
            const TopoDS_Face face = TopoDS::Face(walk.Current().Located(TopLoc_Location()));
            TopLoc_Location place;
            if (!BRep_Tool::Triangulation(face, place).IsNull() || !tried.insert(face).second) continue;
            if (Handle(Poly_Triangulation) mesh = mesh_alone(face, angle); !mesh.IsNull())
                BRep_Builder().UpdateFace(face, mesh);  // shared by every copy of the part
            else
                missing++;
        }
    }
    return missing;
}

// ---- Edges ----

// Many programs save a hole as two halves. The line between them is not an edge of the part.
bool same_surface(const TopoDS_Face& one, const TopoDS_Face& two) {
    const BRepAdaptor_Surface a(one, false), b(two, false);
    const double angle = 1e-4, gap = 1e-4;
    if (a.GetType() != b.GetType()) return false;
    switch (a.GetType()) {
    case GeomAbs_Plane:
        return a.Plane().Position().IsCoplanar(b.Plane().Position(), gap, angle);
    case GeomAbs_Cylinder: {
        const gp_Cylinder p = a.Cylinder(), q = b.Cylinder();
        return std::abs(p.Radius() - q.Radius()) < gap && p.Axis().IsCoaxial(q.Axis(), angle, gap);
    }
    case GeomAbs_Cone: {
        const gp_Cone p = a.Cone(), q = b.Cone();
        return p.Apex().Distance(q.Apex()) < gap && p.Axis().IsCoaxial(q.Axis(), angle, gap) &&
               std::abs(std::abs(p.SemiAngle()) - std::abs(q.SemiAngle())) < angle;
    }
    case GeomAbs_Sphere: {
        const gp_Sphere p = a.Sphere(), q = b.Sphere();
        return std::abs(p.Radius() - q.Radius()) < gap && p.Location().Distance(q.Location()) < gap;
    }
    case GeomAbs_Torus: {
        const gp_Torus p = a.Torus(), q = b.Torus();
        return std::abs(p.MajorRadius() - q.MajorRadius()) < gap && std::abs(p.MinorRadius() - q.MinorRadius()) < gap &&
               p.Location().Distance(q.Location()) < gap && p.Axis().IsParallel(q.Axis(), angle);
    }
    default:
        return false;
    }
}

Points part_edges(const TopoDS_Shape& part) {
    NCollection_IndexedDataMap<TopoDS_Shape, NCollection_List<TopoDS_Shape>, TopTools_ShapeMapHasher> owners;
    TopExp::MapShapesAndAncestors(part, TopAbs_EDGE, TopAbs_FACE, owners);
    Points out;
    for (int i = 1; i <= owners.Extent(); i++) {
        const TopoDS_Edge edge = TopoDS::Edge(owners.FindKey(i));
        std::vector<TopoDS_Face> faces;
        for (const TopoDS_Shape& f : owners.FindFromIndex(i)) faces.push_back(TopoDS::Face(f));
        if (faces.empty() || BRep_Tool::Degenerated(edge) || BRep_Tool::IsClosed(edge, faces[0]))
            continue;  // a point, or the seam where a cylinder closes on itself
        if (faces.size() == 2 && same_surface(faces[0], faces[1])) continue;
        Handle(Poly_Triangulation) mesh;
        Handle(Poly_PolygonOnTriangulation) polygon;
        TopLoc_Location place;
        for (const auto& face : faces) {  // a repaired face does not know its edges, but its neighbour does
            place = TopLoc_Location();
            mesh = BRep_Tool::Triangulation(face, place);
            if (!mesh.IsNull()) polygon = BRep_Tool::PolygonOnTriangulation(edge, mesh, place);
            if (!polygon.IsNull()) break;
        }
        if (polygon.IsNull()) continue;
        std::vector<int> nodes;
        for (int k = 1; k <= polygon->NbNodes(); k++) nodes.push_back(polygon->Node(k));
        if (nodes.size() > 4 && BRepAdaptor_Curve(edge).GetType() == GeomAbs_Line) nodes = {nodes.front(), nodes.back()};
        const gp_Trsf move = place.Transformation();
        gp_Pnt before;
        for (size_t k = 0; k < nodes.size(); k++) {
            gp_Pnt p = mesh->Node(nodes[k]);
            if (!place.IsIdentity()) p.Transform(move);
            if (k) out.insert(out.end(), {before.X(), before.Y(), before.Z(), p.X(), p.Y(), p.Z()});
            before = p;
        }
    }
    return out;
}

Points edges(const std::vector<TopoDS_Shape>& shapes) {
    std::unordered_map<TopoDS_Shape, Points, Hash, Same> known;
    Points out;
    const std::pair<TopAbs_ShapeEnum, TopAbs_ShapeEnum> kinds[] = {
        {TopAbs_SOLID, TopAbs_SHAPE}, {TopAbs_SHELL, TopAbs_SOLID}, {TopAbs_FACE, TopAbs_SHELL}};
    for (const auto& shape : shapes) {
        for (const auto& [kind, avoid] : kinds) {
            for (TopExp_Explorer walk(shape, kind, avoid); walk.More(); walk.Next()) {
                const TopoDS_Shape part = walk.Current();
                const TopoDS_Shape base = part.Located(TopLoc_Location());  // every screw of the same kind is one shape
                auto found = known.find(base);
                if (found == known.end()) found = known.emplace(base, part_edges(base)).first;
                const Matrix place(part.Location().Transformation());
                const Points& lines = found->second;
                const size_t start = out.size();
                out.resize(start + lines.size());
                for (size_t k = 0; k < lines.size(); k += 3) place.apply(&lines[k], &out[start + k]);
            }
        }
    }
    return out;
}

// NaN if any part is an open surface or there is no solid
double volume(const std::vector<TopoDS_Shape>& shapes) {
    double total = 0;
    for (const auto& shape : shapes) {
        if (has(shape, TopAbs_FACE, TopAbs_SOLID)) return NAN;
        for (TopExp_Explorer solids(shape, TopAbs_SOLID); solids.More(); solids.Next()) {
            GProp_GProps result;
            BRepGProp::VolumeProperties(solids.Current(), result, false, false, true);  // from the triangles: fast
            total += std::abs(result.Mass());
        }
    }
    return total > 0 ? total : NAN;
}

// ---- Reading ----

struct Document {
    Handle(TDocStd_Document) file = new TDocStd_Document("step");
    std::vector<TopoDS_Shape> kept;              // shapes to be placed, see nf_keep
    std::vector<std::vector<TDF_Label>> parts;   // what each file of an assembly brought in, see nf_part
    TDF_Label whole;                             // the assembly that they are placed in, if there is one
    Points lines;
    std::string error;

    Document() { XCAFDoc_DocumentTool::SetLengthUnit(file, 0.001); }
    Handle(XCAFDoc_ShapeTool) shapes() const { return XCAFDoc_DocumentTool::ShapeTool(file->Main()); }
};

TopLoc_Location location(const double* m) {
    gp_Trsf move;
    move.SetValues(m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9], m[10], m[11]);
    return TopLoc_Location(move);
}

const char* const UNREADABLE = "The file could not be read";
const char* const EMPTY = "The file contains no shape that can be shown";

template <class Reader> void options(Reader& reader) {
    reader.SetColorMode(true);
    reader.SetNameMode(false);
    reader.SetLayerMode(false);
}

// A shape in OpenCASCADE's own format, as text or binary. Null if it has no faces
TopoDS_Shape brep(const char* data, size_t size) {
    TopoDS_Shape shape;
    Bytes bytes(data, size);
    std::istream in(&bytes);
    const std::string head(data, std::min<size_t>(size, 64));
    if (head.find("Open CASCADE Topology") != std::string::npos) {
        int32_t last[3] = {0, 0, 0};
        if (size >= sizeof last) std::memcpy(last, data + size - sizeof last, sizeof last);
        const auto [number, place, side] = last;
        BinTools_ShapeSet shapes;
        shapes.Read(in);
        if (number > 0 && number <= shapes.NbShapes() && place >= 0 && place <= shapes.Locations().NbLocations() &&
            side >= 0 && side < 4) {
            // This is how FreeCAD ends the file. OpenCASCADE itself writes other numbers there
            shape = shapes.Shape(number).Located(shapes.Locations().Location(place));
            shape.Orientation(static_cast<TopAbs_Orientation>(side));
        } else {
            in.clear();
            in.seekg(0);
            BinTools::Read(shape, in);
        }
    } else {
        // OpenCASCADE hangs on some files without a face, such as a lone point
        const std::string text(data, size);
        if (text.find("\nFa\n") != std::string::npos || text.find("\nFa\r\n") != std::string::npos)
            BRepTools::Read(shape, in, BRep_Builder());
    }
    return shape.IsNull() || !has(shape, TopAbs_FACE) ? TopoDS_Shape() : shape;
}

// Runs `work`. Returns false and keeps the reason if it fails in any way
template <class Work> bool guarded(Document* document, Work work) {
    try {
        const char* problem = work();
        if (!problem) return true;
        document->error = problem;
    } catch (const std::exception& e) {  // also OpenCASCADE's own errors
        document->error = std::string(UNREADABLE) + " (" + e.what() + ")";
    } catch (...) {
        document->error = UNREADABLE;
    }
    return false;
}

}  // namespace

extern "C" {

struct NfFacts {
    int64_t faces, missing;
    double volume;        // in cubic millimetres; NaN if any part is an open surface
    const double* lines;  // six numbers for each segment, in millimetres; valid until the document is freed
    size_t segments;
};

// OpenCASCADE prints progress and warnings to the standard output, which is for the answers of the program
void nf_quiet() { Message::DefaultMessenger()->ChangePrinters().Clear(); }

Document* nf_new() {
    try {
        return new Document();
    } catch (...) {
        return nullptr;
    }
}

void nf_free(Document* document) { delete document; }

const char* nf_error(const Document* document) { return document->error.c_str(); }

// OpenCASCADE and its helpers may print to the standard output, which is for the answers of the program. Sends all that
// to the error output instead. Returns the real standard output: a handle on Windows, a file number elsewhere
intptr_t nf_take_output() {
#ifdef _WIN32
    const int real = _dup(1);
    if (real < 0 || _dup2(2, 1) != 0) return -1;
    return _get_osfhandle(real);
#else
    const int real = dup(1);
    return real < 0 || dup2(2, 1) < 0 ? -1 : real;
#endif
}

bool nf_step(Document* document, const char* data, size_t size) {
    return guarded(document, [&]() -> const char* {
        Bytes bytes(data, size);
        std::istream in(&bytes);
        STEPCAFControl_Reader reader;
        options(reader);
        if (reader.ReadStream("model.step", in) != IFSelect_RetDone) return UNREADABLE;
        return reader.Transfer(document->file) ? nullptr : EMPTY;
    });
}

// Read a STEP file as one part of an assembly. Returns its number, or -1. nf_component puts it in its places
int64_t nf_part(Document* document, const char* data, size_t size) {
    std::unordered_set<std::string> before;
    const auto free_shapes = [&] {
        NCollection_Sequence<TDF_Label> labels;
        document->shapes()->GetFreeShapes(labels);
        return labels;
    };
    const auto entry = [](const TDF_Label& label) {
        TCollection_AsciiString text;
        TDF_Tool::Entry(label, text);
        return std::string(text.ToCString());
    };
    const bool fine = guarded(document, [&]() -> const char* {
        for (const TDF_Label& label : free_shapes()) before.insert(entry(label));
        return nullptr;
    });
    if (!fine || !nf_step(document, data, size)) return -1;
    return guarded(document, [&]() -> const char* {
        std::vector<TDF_Label> found;
        for (const TDF_Label& label : free_shapes())
            if (!before.count(entry(label))) found.push_back(label);
        document->parts.push_back(std::move(found));
        return nullptr;
    }) ? int64_t(document->parts.size()) - 1 : -1;
}

// `matrix`: three rows of four numbers, in millimetres
bool nf_component(Document* document, int64_t part, const double* matrix) {
    return guarded(document, [&]() -> const char* {
        const auto shapes = document->shapes();
        if (document->whole.IsNull()) document->whole = shapes->NewShape();
        for (const TDF_Label& label : document->parts.at(size_t(part)))
            shapes->AddComponent(document->whole, label, location(matrix));
        return nullptr;
    });
}

// Read a shape without showing it yet. Returns its number, or -1 if it has no faces. nf_place puts it in its places
int64_t nf_keep(Document* document, const char* data, size_t size) {
    return guarded(document, [&]() -> const char* {
        const TopoDS_Shape shape = brep(data, size);
        if (shape.IsNull()) return EMPTY;
        document->kept.push_back(shape);
        return nullptr;
    }) ? int64_t(document->kept.size()) - 1 : -1;
}

// `matrix` as in nf_component, or null. `colors`: three bytes for each face, or for the whole shape, or none
bool nf_place(Document* document, int64_t number, const double* matrix, const uint8_t* colors, size_t count) {
    return guarded(document, [&]() -> const char* {
        const auto shapes = document->shapes();
        const auto painter = XCAFDoc_DocumentTool::ColorTool(document->file->Main());
        if (document->whole.IsNull()) document->whole = shapes->NewShape();
        TopoDS_Shape shape = document->kept.at(size_t(number));
        if (matrix) shape.Move(location(matrix));
        // Added only once for all copies of a shape
        const TDF_Label base = shapes->AddShape(shape.Located(TopLoc_Location()), false);
        const TDF_Label label = shapes->AddComponent(document->whole, base, shape.Location());
        const auto color = [&](size_t i) {
            return Quantity_Color(colors[3 * i] / 255.0, colors[3 * i + 1] / 255.0, colors[3 * i + 2] / 255.0,
                                  Quantity_TOC_sRGB);
        };
        if (!count) return nullptr;
        NCollection_IndexedMap<TopoDS_Shape, TopTools_ShapeMapHasher> faces;
        if (count > 1) TopExp::MapShapes(XCAFDoc_ShapeTool::GetShape(base), TopAbs_FACE, faces);
        if (count == 1 || size_t(faces.Extent()) != count) {
            painter->SetColor(label, color(0), XCAFDoc_ColorSurf);
            return nullptr;
        }
        for (size_t i = 0; i < count; i++) {
            const TDF_Label part = shapes->AddSubShape(base, faces.FindKey(int(i) + 1));
            if (!part.IsNull()) painter->SetColor(part, color(i), XCAFDoc_ColorSurf);
        }
        return nullptr;
    });
}

// This reader can only read a file, so `path` is a copy in the app's own work folder
bool nf_iges(Document* document, const char* path) {
    return guarded(document, [&]() -> const char* {
        IGESCAFControl_Reader reader;
        options(reader);
        if (reader.ReadFile(path) != IFSelect_RetDone) return UNREADABLE;
        return reader.Transfer(document->file) ? nullptr : EMPTY;
    });
}

bool nf_brep(Document* document, const char* data, size_t size) {
    return guarded(document, [&]() -> const char* {
        const TopoDS_Shape shape = brep(data, size);
        if (shape.IsNull()) return EMPTY;
        document->shapes()->AddShape(shape, false);
        return nullptr;
    });
}

// Make the triangles and write them to `path` as a GLB file in metres
bool nf_finish(Document* document, const char* path, NfFacts* facts) {
    return guarded(document, [&]() -> const char* {
        if (!document->whole.IsNull()) document->shapes()->UpdateAssemblies();
        NCollection_Sequence<TDF_Label> labels;
        document->shapes()->GetFreeShapes(labels);
        std::vector<TopoDS_Shape> shapes;
        for (const TDF_Label& label : labels) shapes.push_back(XCAFDoc_ShapeTool::GetShape(label));
        facts->faces = 0;
        for (const auto& shape : shapes)
            for (TopExp_Explorer walk(shape, TopAbs_FACE); walk.More(); walk.Next()) facts->faces++;
        if (!facts->faces) return "The file contains no surfaces that can be shown";
        const double angle = smoothness(facts->faces);
        // The angle decides. The distance is relative to the size of each edge, so it suits screws and machines alike
        for (const auto& shape : shapes) BRepMesh_IncrementalMesh(shape, 0.05, true, angle, true);
        facts->missing = repair(shapes, angle);
        document->lines = edges(shapes);
        facts->lines = document->lines.data();
        facts->segments = document->lines.size() / 6;
        RWGltf_CafWriter writer(path, true);
        writer.SetMergeFaces(true);
        writer.SetParallel(true);
        NCollection_IndexedDataMap<TCollection_AsciiString, TCollection_AsciiString> info;
        if (!writer.Perform(document->file, info, Message_ProgressRange())) return "The file could not be converted";
        facts->volume = volume(shapes);
        return nullptr;
    });
}

#ifdef NF_CHECK
}  // extern "C"

#include <BRepPrimAPI_MakeCone.hxx>

// A cone whose side the mesher has left out. Files that do this are rare, so the tests of the Rust code call this check.
extern "C" const char* nf_check_repair() {
    static std::string answer;
    try {
        const TopoDS_Shape cone = BRepPrimAPI_MakeCone(3, 5, 2).Shape();
        BRepMesh_IncrementalMesh(cone, 0.05, true, 0.1, true);
        const TopoDS_Face side = TopoDS::Face(TopExp_Explorer(cone, TopAbs_FACE).Current());
        TopLoc_Location place;
        const double before = area(BRep_Tool::Triangulation(side, place));
        BRepTools::Clean(side);
        if (!BRep_Tool::Triangulation(side, place).IsNull()) return "the side still has triangles";
        if (repair({cone}, 0.1)) return "the side was not repaired";
        const Handle(Poly_Triangulation) mesh = BRep_Tool::Triangulation(side, place);
        if (std::abs(area(mesh) / before - 1) > 0.005) return "the repaired side has another size";
        if (!mesh->HasNormals()) return "the repaired side has no normals";
        // Normals of the surface itself, not averages: the same on both sides of the line where the cone closes
        for (int i = 1; i <= mesh->NbNodes(); i++) {
            const gp_Pnt p = mesh->Node(i);
            const gp_Dir outward(p.X(), p.Y(), -std::hypot(p.X(), p.Y()));
            if (!mesh->Normal(i).IsEqual(outward, 1e-5)) return "a normal does not stand on the surface";
        }
        if (part_edges(cone).size() < 2 * 60 * 6) return "the circles are not taken from the flat ends";
        return nullptr;
    } catch (const Standard_Failure& e) {
        answer = e.GetMessageString();
        return answer.c_str();
    }
}
#else
}  // extern "C"
#endif
