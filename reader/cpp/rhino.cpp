// A thin layer over openNURBS, the free library of Rhino's makers. See src/rhino.rs.
//
// Rhino saves the triangles it shows on the screen with most surfaces, so they are used as they are, with the real edges.
// Surfaces without them (very old files, or saved with "Save small") go into a new Rhino file.
#include <algorithm>
#include <array>
#include <cstdint>
#include <map>
#include <memory>
#include <string>
#include <vector>

#include "opennurbs.h"

struct NfRhinoSink {
    void* context;
    // Returns nothing: the shapes are numbered from 0. `normals` are as many as `points`
    void (*shape)(void* context, const double* points, const float* normals, size_t count, const uint32_t* triangles,
                  size_t triangle_count, const double* lines, size_t line_count, const uint8_t* color);
    void (*place)(void* context, size_t shape, const double* matrix, int64_t faces);
    void (*name)(void* context, const char* text);
    void (*bare)(void* context, const void* data, size_t size, int64_t faces);
};

namespace {

constexpr int DEEPEST = 40;    // levels of blocks in blocks, and of layers in layers
constexpr int CURVE = 48;      // straight pieces for a curved edge, or more if it has many spans
constexpr size_t MOST = 1000000;  // copies of shapes

struct Known {
    bool shown = false;
    size_t shape = 0;
    int64_t faces = 0;
    std::unique_ptr<ON_Brep> bare;  // a solid without triangles
};

class Reader {
public:
    Reader(const ONX_Model& model, const NfRhinoSink& sink) : model(model), sink(sink) {}

    void show(const ON_ModelGeometryComponent& item, const ON_Xform& place, int depth) {
        const ON_Geometry* geometry = item.Geometry(nullptr);
        const ON_3dmObjectAttributes* look = item.Attributes(nullptr);
        if (!geometry || !look || depth > DEEPEST || placed > MOST || geometry->ObjectType() == ON::clipplane_object
            || !visible(*look))
            return;
        if (const auto* instance = ON_InstanceRef::Cast(geometry)) {
            const ON_ModelComponentReference found = model.ComponentFromId(
                ON_ModelComponent::Type::InstanceDefinition, instance->m_instance_definition_uuid);
            const auto* block = ON_InstanceDefinition::FromModelComponentRef(found, nullptr);
            if (!block)
                return;
            name(block->Name());
            const ON_Xform inner = place * instance->m_xform;
            const ON_SimpleArray<ON_UUID>& ids = block->InstanceGeometryIdList();
            for (int i = 0; i < ids.Count(); ++i) {
                const ON_ModelComponentReference part =
                    model.ComponentFromId(ON_ModelComponent::Type::ModelGeometry, ids[i]);
                if (const auto* found_part = ON_ModelGeometryComponent::FromModelComponentRef(part, nullptr))
                    show(*found_part, inner, depth + 1);
            }
            return;
        }
        // A block can stand in many places
        auto [entry, fresh] = known.try_emplace(item.RuntimeSerialNumber());
        Known& solid = entry->second;
        if (fresh)
            read(*geometry, color(*look), solid);
        if (!solid.shown && !solid.bare)
            return;
        name(look->Name());
        if (const ON_Layer* found = layer(look->m_layer_index))
            name(found->Name());
        ++placed;
        if (solid.bare) {
            auto copy = std::make_unique<ON_Brep>(*solid.bare);
            copy->Transform(place);
            ON_3dmObjectAttributes simple;
            const ON_Color own = color(*look);
            const int parts[] = {own.Red(), own.Green(), own.Blue()};
            if (*std::max_element(parts, parts + 3) - *std::min_element(parts, parts + 3) >= 12) {  // else a default
                simple.SetColorSource(ON::color_from_object);
                simple.m_color = own;
            }
            bare_faces += copy->m_F.Count();
            bare.AddModelGeometryComponent(copy.get(), &simple);
            return;
        }
        double matrix[12];
        for (int row = 0; row < 3; ++row)
            std::copy_n(place.m_xform[row], 4, matrix + 4 * row);
        sink.place(sink.context, solid.shape, matrix, solid.faces);
    }

    void finish() {
        if (!bare_faces)
            return;
        bare.m_settings.m_ModelUnitsAndTolerances.m_unit_system = ON_UnitSystem(ON::LengthUnitSystem::Millimeters);
        const int version = 7;  // cadmpeg cannot read every file of version 8
        ON_Write3dmBufferArchive out(0, 0, 10 * version, ON::Version());
        const bool fine = bare.Write(out, version);
        sink.bare(sink.context, out.Buffer(), fine ? out.SizeOfArchive() : 0, bare_faces);
    }

private:
    const ONX_Model& model;
    const NfRhinoSink& sink;
    std::map<ON__UINT64, Known> known;
    ONX_Model bare;
    int64_t bare_faces = 0;
    size_t shapes = 0, placed = 0;

    const ON_Layer* layer(int index) const {
        return ON_Layer::FromModelComponentRef(
            model.ComponentFromIndex(ON_ModelComponent::Type::Layer, index), nullptr);
    }

    bool visible(const ON_3dmObjectAttributes& look) const {
        const ON_Layer* at = layer(look.m_layer_index);
        for (int i = 0; at && i < DEEPEST; ++i) {
            if (!at->IsVisible())
                return false;
            at = ON_Layer::FromModelComponentRef(
                model.ComponentFromId(ON_ModelComponent::Type::Layer, at->ParentLayerId()), nullptr);
        }
        return look.IsVisible();
    }

    ON_Color color(const ON_3dmObjectAttributes& look) const {
        switch (look.ColorSource()) {
        case ON::color_from_object:
            return look.m_color;
        case ON::color_from_material: {
            const ON_ModelComponentReference found = model.MaterialFromAttributes(look);
            const ON_Material* material = ON_Material::FromModelComponentRef(found, &ON_Material::Default);
            const auto physical = material->PhysicallyBased();
            return physical ? ON_Color(physical->BaseColor()) : material->Diffuse();
        }
        default: {
            const ON_Layer* found = layer(look.m_layer_index);
            return found ? found->Color() : ON_Color(0, 0, 0);
        }
        }
    }

    void name(const ON_wString& text) const {
        const ON_String letters(text);
        if (letters.IsNotEmpty())
            sink.name(sink.context, static_cast<const char*>(letters));
    }

    void read(const ON_Geometry& geometry, const ON_Color& own, Known& out) {
        std::vector<const ON_Mesh*> meshes;
        std::unique_ptr<ON_Mesh> smooth;
        std::unique_ptr<ON_Brep> made;
        const ON_Brep* solid = nullptr;
        if (const auto* mesh = ON_Mesh::Cast(&geometry)) {
            meshes = {mesh};
        } else if (const auto* subd = ON_SubD::Cast(&geometry)) {
            ON_SubD finer(*subd);
            finer.GlobalSubdivide(3);  // comes close to the surface that Rhino shows
            smooth.reset(finer.GetControlNetMesh(nullptr, ON_SubDGetControlNetMeshPriority::Geometry));
            meshes = {smooth.get()};
        } else if (const auto* extrusion = ON_Extrusion::Cast(&geometry)) {
            made.reset(extrusion->BrepForm(nullptr, true));
            solid = made.get();
            meshes = {extrusion->m_mesh_cache.Mesh(ON::any_mesh)};
        } else if (const auto* brep = ON_Brep::Cast(&geometry)) {
            solid = brep;
            for (int i = 0; i < brep->m_F.Count(); ++i)
                meshes.push_back(brep->m_F[i].Mesh(ON::any_mesh));
        } else if (const auto* surface = ON_Surface::Cast(&geometry)) {
            made.reset(surface->BrepForm());
            solid = made.get();
            meshes = {nullptr};
        } else {
            return;  // curves, points and texts
        }
        const bool from_solid = !ON_Mesh::Cast(&geometry) && !smooth;
        if (from_solid) {
            if (!solid || !solid->m_F.Count())
                return;
            const auto empty = [](const ON_Mesh* mesh) { return !mesh || !mesh->FaceCount(); };
            if (std::any_of(meshes.begin(), meshes.end(), empty)) {
                out.bare = made ? std::move(made) : std::make_unique<ON_Brep>(*solid);
                return;
            }
        }
        std::vector<double> points, lines;
        std::vector<float> normals;
        std::vector<uint32_t> triangles;
        for (const ON_Mesh* mesh : meshes)
            if (mesh)
                add(*mesh, points, normals, triangles);
        if (triangles.empty())
            return;
        if (from_solid) {
            edges(*solid, lines);
            out.faces = solid->m_F.Count();
        }
        const uint8_t rgb[] = {uint8_t(own.Red()), uint8_t(own.Green()), uint8_t(own.Blue())};
        sink.shape(sink.context, points.data(), normals.data(), points.size() / 3, triangles.data(), triangles.size() / 3,
                   lines.data(), lines.size() / 6, rgb);
        out.shown = true;
        out.shape = shapes++;
    }

    static void add(const ON_Mesh& mesh, std::vector<double>& points, std::vector<float>& normals,
                    std::vector<uint32_t>& triangles) {
        const int count = mesh.VertexCount();
        const auto start = uint32_t(points.size() / 3);
        std::unique_ptr<ON_Mesh> copy;
        const ON_Mesh* source = &mesh;
        if (!mesh.HasVertexNormals()) {
            copy = std::make_unique<ON_Mesh>(mesh);
            copy->ComputeVertexNormals();
            source = copy.get();
        }
        const bool fine = source->HasVertexNormals();
        for (int i = 0; i < count; ++i) {
            const ON_3dPoint p = mesh.Vertex(i);
            points.insert(points.end(), {p.x, p.y, p.z});
            const ON_3fVector n = fine ? source->m_N[i] : ON_3fVector(0, 0, 1);
            normals.insert(normals.end(), {n.x, n.y, n.z});
        }
        for (int i = 0; i < mesh.FaceCount(); ++i) {
            const int* v = mesh.m_F[i].vi;
            if (std::any_of(v, v + 4, [&](int k) { return k < 0 || k >= count; }))
                continue;
            for (const auto& [a, b, c] : {std::array{0, 1, 2}, std::array{0, 2, 3}})
                if (a == 0 && (b == 1 || v[2] != v[3]))  // a triangle repeats its last corner
                    triangles.insert(triangles.end(), {start + v[a], start + v[b], start + v[c]});
        }
    }

    static void edges(const ON_Brep& solid, std::vector<double>& lines) {
        for (int i = 0; i < solid.m_E.Count(); ++i) {
            const ON_BrepEdge& edge = solid.m_E[i];
            if (edge.TrimCount() == 2 && edge.Trim(0) && edge.Trim(1)
                && edge.Trim(0)->FaceIndexOf() == edge.Trim(1)->FaceIndexOf())
                continue;  // where a round surface meets itself
            const int steps = edge.IsLinear(1e-6) ? 1 : std::min(400, std::max(CURVE, 6 * edge.SpanCount()));
            const ON_Interval domain = edge.Domain();
            ON_3dPoint last = edge.PointAt(domain.ParameterAt(0));
            for (int k = 1; k <= steps; ++k) {
                const ON_3dPoint next = edge.PointAt(domain.ParameterAt(double(k) / steps));
                if (last.IsValid() && next.IsValid())
                    lines.insert(lines.end(), {last.x, last.y, last.z, next.x, next.y, next.z});
                last = next;
            }
        }
    }
};

}  // namespace

extern "C" {

// Millimetres for each unit of the file, 0 if it has none, or -1 if it cannot be read
double nf_rhino(const uint8_t* data, size_t size, const NfRhinoSink* sink) try {
    static const bool started = (ON::Begin(), true);
    (void)started;
    ON_Read3dmBufferArchive archive(size, data, false, 0, 0);
    ONX_Model model;
    if (!model.Read(archive))
        return -1;
    const ON_UnitSystem unit = model.m_settings.m_ModelUnitsAndTolerances.m_unit_system;
    const bool known = unit.IsSet() && unit.UnitSystem() != ON::LengthUnitSystem::None
        && unit.UnitSystem() != ON::LengthUnitSystem::CustomUnits;
    const double scale = known ? unit.MillimetersPerUnit(ON_DBL_QNAN) : 0;
    ON_Xform place(ON_Xform::IdentityTransformation);
    if (known)
        place = ON_Xform::DiagonalTransformation(scale);
    Reader reader(model, *sink);
    ONX_ModelComponentIterator items(model, ON_ModelComponent::Type::ModelGeometry);
    for (auto item = items.FirstComponentReference(); !item.IsEmpty(); item = items.NextComponentReference()) {
        const auto* geometry = ON_ModelGeometryComponent::FromModelComponentRef(item, nullptr);
        const ON_3dmObjectAttributes* look = geometry ? geometry->Attributes(nullptr) : nullptr;
        if (look && !look->IsInstanceDefinitionObject())
            reader.show(*geometry, place, 0);
    }
    reader.finish();
    return scale;
} catch (...) {
    return -1;
}

}
