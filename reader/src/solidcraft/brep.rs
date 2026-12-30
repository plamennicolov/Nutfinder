//! The shape of a SolidCraft body, and the same as STEP. The format is described in docs/native-brep.md of SolidCraft.
//!
//! In millimetres and radians. Where SolidCraft works with a spline in the form of a circle or a cylinder, it stores both.
//! STEP gets the simple form, and the spline says in which direction it runs.

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

use serde::Deserialize;

use crate::asm::Vector;
use crate::step::{cross, dot, listed, minus, norm, number, plus, times, unit, Spline, Writer};

type Res<T> = Result<T, String>;
/// Points on an edge that are looked at when a ball gets its axes
const STEPS: u32 = 16;
/// x, y and z times the weight, and the weight
type Weighted = [f64; 4];

#[derive(Deserialize)]
pub struct Brep {
    regions: Vec<Region>,
    shells: Vec<Shell>,
    pub faces: Vec<Face>,
    edges: Vec<Edge>,
    vertices: Vec<Vertex>,
}

#[derive(Deserialize)]
struct Region {
    /// The outer one first
    shells: Vec<usize>,
    void: bool,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Shell {
    Faces { faces: Vec<Side> },
    /// Edges or points without a face
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Side {
    face: usize,
    /// The outside is where the normal of the surface points to
    forward: bool,
}

#[derive(Deserialize)]
pub struct Face {
    surface: Surface,
    nurbs: Option<Surface>,
    loops: Vec<Loop>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Loop {
    Edges { edges: Vec<Use> },
    Vertex { vertex: usize },
}

#[derive(Deserialize)]
struct Use {
    edge: usize,
    forward: bool,
}

#[derive(Deserialize)]
struct Edge {
    curve: Curve,
    nurbs: Option<Curve>,
    interval: [f64; 2],
    vertices: [usize; 2],
}

#[derive(Deserialize)]
struct Vertex {
    point: Vector,
}

#[derive(Clone, Copy, Deserialize)]
struct Frame {
    origin: Vector,
    #[serde(rename = "x_axis")]
    x: Vector,
    #[serde(rename = "y_axis")]
    y: Vector,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Curve {
    Line { start: Vector, end: Vector },
    Circle { frame: Frame, radius: f64 },
    Ellipse { frame: Frame, radii: [f64; 2] },
    Spline { knots: Vec<f64>, points: Vec<Vector> },
    RationalSpline { knots: Vec<f64>, homogeneous: Vec<Weighted> },
    Polyline { points: Vec<Vector> },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Surface {
    Plane { origin: Vector, u_axis: Vector, v_axis: Vector },
    PlaneThrough { origin: Vector, u_point: Vector, v_point: Vector },
    Cylinder { frame: Frame, radius: f64 },
    Cone { frame: Frame, radius_at_origin: f64, half_angle: f64 },
    Sphere { frame: Frame, radius: f64 },
    Torus { frame: Frame, major_radius: f64, minor_radius: f64 },
    Spline { u_knots: Vec<f64>, v_knots: Vec<f64>, points: Vec<Vec<Vector>> },
    RationalSpline { u_knots: Vec<f64>, v_knots: Vec<f64>, homogeneous: Vec<Vec<Weighted>> },
    /// Roundings, threads and the like, which are drawn as their spline
    #[serde(other)]
    Other,
}

impl Frame {
    fn z(&self) -> Vector {
        cross(self.x, self.y)
    }

    /// The part of the way from the axis to a point that stands on the axis
    fn out(&self, p: Vector) -> Vector {
        let (way, z) = (minus(p, self.origin), self.z());
        minus(way, times(z, dot(way, z)))
    }
}

// ---- Splines ----

fn heavy(p: Vector) -> Weighted {
    [p[0], p[1], p[2], 1.0]
}

fn mix(a: Weighted, b: Weighted, part: f64) -> Weighted {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part)
}

fn place([x, y, z, w]: Weighted) -> Vector {
    [x / w, y / w, z / w]
}

/// A curve in one or, as a row of a surface, more directions
struct Nurbs {
    degree: usize,
    knots: Vec<f64>,
    points: Vec<Weighted>,
    rational: bool,
}

/// The degree of a spline with these knots and this many points
fn degree(knots: &[f64], count: usize) -> Res<usize> {
    let degree = knots.len().checked_sub(count + 1).filter(|d| (1..=25).contains(d) && count > *d).ok_or("knots")?;
    if knots.windows(2).any(|k| !k[0].is_finite() || k[1] < k[0]) || knots[degree] >= knots[count] {
        return Err("knots".into());
    }
    Ok(degree)
}

/// Each value, and how often it is there
fn counted(knots: &[f64]) -> Vec<(f64, i64)> {
    let little = 1e-12 * (knots[knots.len() - 1] - knots[0]);
    let mut out: Vec<(f64, i64)> = Vec::new();
    for &k in knots {
        match out.last_mut() {
            Some((last, count)) if k - *last <= little => *count += 1,
            _ => out.push((k, 1)),
        }
    }
    out
}

impl Nurbs {
    fn new(knots: Vec<f64>, points: Vec<Weighted>, rational: bool) -> Res<Self> {
        Ok(Self { degree: degree(&knots, points.len())?, knots, points, rational })
    }

    fn range(&self) -> [f64; 2] {
        [self.knots[self.degree], self.knots[self.points.len()]]
    }

    /// Add a knot, which changes nothing about the curve
    fn insert(&mut self, t: f64) {
        let at = self.knots.partition_point(|&k| k <= t).clamp(self.degree + 1, self.points.len()) - 1;
        let first = at - self.degree;
        let near: Vec<_> = (first + 1..=at).map(|i| {
            let (low, high) = (self.knots[i], self.knots[i + self.degree]);
            mix(self.points[i - 1], self.points[i], if high > low { (t - low) / (high - low) } else { 0.0 })
        }).collect();
        self.points.splice(first + 1..at, near);
        self.knots.insert(at + 1, t);
    }

    /// The part from `a` to `b`. It begins and ends exactly there
    fn part(&self, a: f64, b: f64) -> Res<Self> {
        let [low, high] = self.range();
        let little = 1e-9 * (high - low);
        // Ends that are nearly at a knot are meant to be there
        let exact = |t: f64| self.knots.iter().copied().find(|k| (k - t).abs() <= little).unwrap_or(t).clamp(low, high);
        let (a, b) = (exact(a), exact(b));
        if a >= b {
            return Err("an edge without length".into());
        }
        let mut whole = Self { degree: self.degree, knots: self.knots.clone(), points: self.points.clone(),
            rational: self.rational };
        for end in [a, b] {
            while whole.knots.iter().filter(|k| **k == end).count() < self.degree {
                whole.insert(end);
            }
        }
        // The last knot at the start, and the first at the end, each with as many beside it as a curve needs
        let first = whole.knots.partition_point(|&k| k <= a) - 1;
        let last = whole.knots.partition_point(|&k| k < b);
        let points = whole.points[first - self.degree..last].to_vec();
        let mut knots = vec![a; self.degree + 1];
        knots.extend(&whole.knots[first + 1..last]);
        knots.extend(vec![b; self.degree + 1]);
        Self::new(knots, points, self.rational)
    }

    fn at(&self, t: f64) -> Vector {
        place(blend(&self.knots, self.degree, self.points.len(), t, |i| self.points[i]))
    }

    fn write(&self, w: &mut Writer) -> Res<usize> {
        let row = self.points.len();
        spline(vec![self.degree], vec![counted(&self.knots)], &self.points, self.rational, row).write(w)
    }
}

/// de Boor: the point at `t`
fn blend(knots: &[f64], degree: usize, count: usize, t: f64, point: impl Fn(usize) -> Weighted) -> Weighted {
    let at = knots.partition_point(|&k| k <= t).clamp(degree + 1, count) - 1;
    let first = at - degree;
    let mut near: Vec<_> = (first..=at).map(point).collect();
    for step in 1..=degree {
        for i in (step..=degree).rev() {
            let (low, high) = (knots[first + i], knots[at + 1 + i - step]);
            near[i] = mix(near[i - 1], near[i], if high > low { (t - low) / (high - low) } else { 0.0 });
        }
    }
    near[degree]
}

fn spline(degrees: Vec<usize>, knots: Vec<Vec<(f64, i64)>>, points: &[Weighted], rational: bool, row: usize) -> Spline {
    Spline { degrees, knots, points: points.iter().map(|p| place(*p)).collect(),
        weights: rational.then(|| points.iter().map(|p| p[3]).collect()), row }
}

struct Net {
    degrees: [usize; 2],
    knots: [Vec<f64>; 2],
    /// Along the second direction in each row
    points: Vec<Weighted>,
    rational: bool,
    row: usize,
}

impl Net {
    fn new(u: &[f64], v: &[f64], rows: Vec<Vec<Weighted>>, rational: bool) -> Res<Self> {
        let row = rows.first().map_or(0, Vec::len);
        if rows.iter().any(|r| r.len() != row) {
            return Err("control points".into());
        }
        let degrees = [degree(u, rows.len())?, degree(v, row)?];
        Ok(Self { degrees, knots: [u.to_vec(), v.to_vec()], points: rows.concat(), rational, row })
    }

    fn range(&self, way: usize) -> [f64; 2] {
        let count = if way == 0 { self.points.len() / self.row } else { self.row };
        [self.knots[way][self.degrees[way]], self.knots[way][count]]
    }

    fn at(&self, u: f64, v: f64) -> Vector {
        place(blend(&self.knots[0], self.degrees[0], self.points.len() / self.row, u, |i| {
            blend(&self.knots[1], self.degrees[1], self.row, v, |j| self.points[i * self.row + j])
        }))
    }

    /// A point and a normal, which can have any length
    fn normal(&self, u: f64, v: f64) -> (Vector, Vector) {
        let ([a, b], [c, d]) = (self.range(0), self.range(1));
        let (du, dv) = (1e-4 * (b - a), 1e-4 * (d - c));
        let along = minus(self.at(u + du, v), self.at(u - du, v));
        (self.at(u, v), cross(along, minus(self.at(u, v + dv), self.at(u, v - dv))))
    }

    fn write(&self, w: &mut Writer) -> Res<usize> {
        let knots = self.knots.iter().map(|k| counted(k)).collect();
        spline(self.degrees.to_vec(), knots, &self.points, self.rational, self.row).write(w)
    }
}

impl Curve {
    fn nurbs(&self) -> Res<Option<Nurbs>> {
        let light = |points: &[Vector]| points.iter().map(|p| heavy(*p)).collect::<Vec<_>>();
        Ok(Some(match self {
            Self::Spline { knots, points } => Nurbs::new(knots.clone(), light(points), false)?,
            Self::RationalSpline { knots, homogeneous } => Nurbs::new(knots.clone(), homogeneous.clone(), true)?,
            Self::Polyline { points } if points.len() > 1 => {
                let last = points.len() - 1;
                let knots = [0].into_iter().chain(0..=last).chain([last]).map(|k| k as f64).collect();
                Nurbs::new(knots, light(points), false)?
            }
            _ => return Ok(None),
        }))
    }
}

impl Surface {
    fn net(&self) -> Res<Option<Net>> {
        Ok(Some(match self {
            Self::Spline { u_knots, v_knots, points } => {
                let rows = points.iter().map(|r| r.iter().map(|p| heavy(*p)).collect()).collect();
                Net::new(u_knots, v_knots, rows, false)?
            }
            Self::RationalSpline { u_knots, v_knots, homogeneous } => Net::new(u_knots, v_knots, homogeneous.clone(), true)?,
            _ => return Ok(None),
        }))
    }

    /// The normal at a point of the surface
    fn normal(&self, p: Vector) -> Option<Vector> {
        match self {
            Self::Cylinder { frame, .. } => Some(frame.out(p)),
            Self::Cone { frame, half_angle, .. } => {
                Some(minus(times(unit(frame.out(p)).ok()?, half_angle.cos()), times(frame.z(), half_angle.sin())))
            }
            Self::Sphere { frame, .. } => Some(minus(p, frame.origin)),
            Self::Torus { frame, major_radius, .. } => {
                let ring = plus(frame.origin, times(unit(frame.out(p)).ok()?, *major_radius));
                Some(minus(p, ring))
            }
            _ => None,
        }
    }
}

// ---- Writing ----

/// A loop of a face, as it is written
enum Outline<'b> {
    Edges(Vec<&'b Use>),
    Point(usize),
}

/// Writes one body. Counts the faces that it has to leave out
pub struct Body<'b, 'w> {
    brep: &'b Brep,
    w: &'w mut Writer,
    colors: &'b HashMap<usize, [f64; 3]>,
    vertices: HashMap<usize, usize>,
    edges: HashMap<usize, Vec<usize>>,
    pub missing: usize,
}

impl<'b, 'w> Body<'b, 'w> {
    /// `colors` of single faces
    pub fn new(brep: &'b Brep, colors: &'b HashMap<usize, [f64; 3]>, w: &'w mut Writer) -> Self {
        Self { brep, w, colors, vertices: HashMap::new(), edges: HashMap::new(), missing: 0 }
    }

    /// The lines of the solids and open surfaces
    pub fn write(&mut self) -> Res<Vec<usize>> {
        let brep = self.brep;
        let (mut out, mut done) = (Vec::new(), HashSet::new());
        for region in brep.regions.iter().skip(1).filter(|r| !r.void) {
            let (mut shells, mut whole) = (Vec::new(), true);
            for (i, &shell) in region.shells.iter().enumerate() {
                let closed = self.closed(shell)?;
                if i > 0 && !closed {
                    continue; // a surface that lies inside of the solid
                }
                done.insert(shell);
                let (faces, complete) = self.faces(shell)?;
                whole &= complete && closed;
                shells.push(faces);
            }
            shells.retain(|s| !s.is_empty());
            if !whole {
                out.extend(shells.into_iter().map(|s| self.open(s)));
                continue;
            }
            let shells: Vec<_> = shells.into_iter().map(|s| self.w.add(&format!("CLOSED_SHELL('',{})", listed(s)))).collect();
            out.push(match shells[..] {
                [] => continue,
                [only] => self.w.add(&format!("MANIFOLD_SOLID_BREP('',#{only})")),
                [outer, ref voids @ ..] => {
                    // Their faces already point out of the material
                    let voids: Vec<_> = voids.iter()
                        .map(|s| self.w.add(&format!("ORIENTED_CLOSED_SHELL('',*,#{s},.T.)"))).collect();
                    self.w.add(&format!("BREP_WITH_VOIDS('',#{outer},{})", listed(voids)))
                }
            });
        }
        // What encloses nothing
        for shell in brep.regions.iter().flat_map(|r| &r.shells).copied() {
            if !done.contains(&shell) && !self.closed(shell)? && done.insert(shell) {
                let (faces, _) = self.faces(shell)?;
                if !faces.is_empty() {
                    out.push(self.open(faces));
                }
            }
        }
        Ok(out)
    }

    fn open(&mut self, faces: Vec<usize>) -> usize {
        let shell = self.w.add(&format!("OPEN_SHELL('',{})", listed(faces)));
        self.w.add(&format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))"))
    }

    fn sides(&self, shell: usize) -> Res<&'b [Side]> {
        match self.brep.shells.get(shell).ok_or("a missing shell")? {
            Shell::Faces { faces } => Ok(faces),
            Shell::Other => Ok(&[]),
        }
    }

    /// Whether every edge has a face on its other side
    fn closed(&self, shell: usize) -> Res<bool> {
        let mut uses: HashMap<usize, usize> = HashMap::new();
        for side in self.sides(shell)? {
            for ring in &self.brep.faces.get(side.face).ok_or("a missing face")?.loops {
                if let Loop::Edges { edges } = ring {
                    edges.iter().for_each(|e| *uses.entry(e.edge).or_default() += 1);
                }
            }
        }
        Ok(uses.values().all(|n| *n > 1))
    }

    /// The lines of the faces, and whether all are there
    fn faces(&mut self, shell: usize) -> Res<(Vec<usize>, bool)> {
        let (mut out, sides) = (Vec::new(), self.sides(shell)?);
        for side in sides {
            match self.face(side) {
                Ok(face) => {
                    if let Some(color) = self.colors.get(&side.face) {
                        self.w.paint(face, *color)?;
                    }
                    out.push(face);
                }
                Err(reason) => {
                    eprintln!("a face was left out: {reason}");
                    self.missing += 1;
                }
            }
        }
        let complete = out.len() == sides.len();
        Ok((out, complete))
    }

    fn point(&self, vertex: usize) -> Res<Vector> {
        Ok(self.brep.vertices.get(vertex).ok_or("a missing corner")?.point)
    }

    fn corner(&mut self, p: Vector) -> Res<usize> {
        let place = self.w.point(p)?;
        Ok(self.w.add(&format!("VERTEX_POINT('',#{place})")))
    }

    fn vertex(&mut self, vertex: usize) -> Res<usize> {
        if let Some(&known) = self.vertices.get(&vertex) {
            return Ok(known);
        }
        let made = self.corner(self.point(vertex)?)?;
        self.vertices.insert(vertex, made);
        Ok(made)
    }

    fn edge_of(&self, edge: usize) -> Res<&'b Edge> {
        Ok(self.brep.edges.get(edge).ok_or("a missing edge")?)
    }

    fn edge_line(&mut self, from: usize, to: usize, curve: usize, forward: bool) -> usize {
        let way = if forward { ".T." } else { ".F." };
        self.w.add(&format!("EDGE_CURVE('',#{from},#{to},#{curve},{way})"))
    }

    /// The lines of an edge. Two for a closed spline, because STEP readers have to guess where the ends of an edge are on
    /// its curve
    fn edge(&mut self, number: usize) -> Res<Vec<usize>> {
        if let Some(known) = self.edges.get(&number) {
            return Ok(known.clone());
        }
        let edge = self.edge_of(number)?;
        let [from, to] = [self.vertex(edge.vertices[0])?, self.vertex(edge.vertices[1])?];
        let lines = match &edge.curve {
            Curve::Line { start, end } => {
                let line = self.w.line(*start, minus(*end, *start))?;
                vec![self.edge_line(from, to, line, true)]
            }
            Curve::Circle { frame, radius } => {
                let line = self.w.ellipse(frame.origin, frame.z(), times(frame.x, *radius), 1.0)?;
                let forward = turns(edge, frame)?;
                vec![self.edge_line(from, to, line, forward)]
            }
            Curve::Ellipse { frame, radii: [a, b] } => {
                let line = self.w.ellipse(frame.origin, frame.z(), times(frame.x, *a), b / a)?;
                let forward = turns(edge, frame)?;
                vec![self.edge_line(from, to, line, forward)]
            }
            curve => {
                let nurbs = match edge.nurbs.as_ref().map_or(Ok(None), Curve::nurbs)? {
                    Some(nurbs) => nurbs,
                    None => curve.nurbs()?.ok_or("an unknown curve")?,
                };
                let [a, b] = edge.interval;
                if from == to {
                    let half = (a + b) / 2.0;
                    let middle = self.corner(nurbs.at(half))?;
                    let (one, two) = (nurbs.part(a, half)?.write(self.w)?, nurbs.part(half, b)?.write(self.w)?);
                    vec![self.edge_line(from, middle, one, true), self.edge_line(middle, to, two, true)]
                } else {
                    let line = nurbs.part(a, b)?.write(self.w)?;
                    vec![self.edge_line(from, to, line, true)]
                }
            }
        };
        self.edges.insert(number, lines.clone());
        Ok(lines)
    }

    fn oriented(&mut self, line: usize, forward: bool) -> usize {
        self.w.add(&format!("ORIENTED_EDGE('',*,*,#{line},{})", if forward { ".T." } else { ".F." }))
    }

    /// Where an edge begins, in the direction in which a loop uses it
    fn start(&self, each: &Use) -> Res<usize> {
        Ok(self.edge_of(each.edge)?.vertices[usize::from(!each.forward)])
    }

    fn end(&self, each: &Use) -> Res<usize> {
        Ok(self.edge_of(each.edge)?.vertices[usize::from(each.forward)])
    }

    /// The loops of a face. A ball has no seam, and a whole ring only the usual ones: STEP readers find them on their own,
    /// and expect them where the file does not have them
    fn outlines(&self, face: &'b Face) -> Res<Vec<Outline<'b>>> {
        let ball = matches!(face.surface, Surface::Sphere { .. });
        let ring = matches!(face.surface, Surface::Torus { major_radius, minor_radius, .. } if major_radius > minor_radius);
        let mut out = Vec::new();
        for each in &face.loops {
            let edges = match each {
                Loop::Vertex { .. } if ball => continue,
                Loop::Vertex { vertex } => {
                    out.push(Outline::Point(*vertex));
                    continue;
                }
                Loop::Edges { edges } => edges,
            };
            let mut left: Vec<&Use> = edges.iter()
                .filter(|e| edges.iter().filter(|o| o.edge == e.edge).count() == 1).collect();
            if left.len() == edges.len() || !ball && !(ring && left.is_empty()) {
                out.push(Outline::Edges(edges.iter().collect()));
                continue;
            }
            // Without the seam, the rest can be several loops
            while !left.is_empty() {
                let mut chain = vec![left.remove(0)];
                let first = self.start(chain[0])?;
                loop {
                    let end = self.end(chain[chain.len() - 1])?;
                    if end == first {
                        break;
                    }
                    let mut next = None;
                    for (i, other) in left.iter().enumerate() {
                        if self.start(other)? == end {
                            next = Some(i);
                            break;
                        }
                    }
                    chain.push(left.remove(next.ok_or("a loop that is not closed")?));
                }
                out.push(Outline::Edges(chain));
            }
        }
        Ok(out)
    }

    /// Axes for a ball: STEP readers cut it open from pole to pole, which should not touch the outline of the face
    fn poles(&self, center: Vector, loops: &[Outline], usual: &Frame) -> Res<(Vector, Vector)> {
        let mut points = Vec::new();
        for ring in loops {
            let Outline::Edges(edges) = ring else { continue };
            for each in edges {
                let edge = self.edge_of(each.edge)?;
                for i in 0..STEPS {
                    let p = edge.at((f64::from(i) + 0.5) / f64::from(STEPS))?.map_or_else(|| self.point(edge.vertices[0]), Ok)?;
                    points.push(unit(minus(p, center))?);
                }
                points.push(unit(minus(self.point(edge.vertices[0])?, center))?);
            }
        }
        // How far the outline stays away from the cut
        let gap = |z: Vector, x: Vector| {
            let y = cross(z, x);
            points.iter().map(|&p| {
                if dot(p, x) > 0.0 { dot(p, y).abs().min(1.0).asin() } else { dot(p, z).abs().min(1.0).acos() }
            }).fold(f64::INFINITY, f64::min)
        };
        let mut best = (usual.z(), usual.x);
        let mut widest = gap(best.0, best.1);
        for direction in 0..27 {
            if widest > 0.2 {
                break;
            }
            let way = [direction % 3, direction / 3 % 3, direction / 9].map(|v| f64::from(v) - 1.0);
            let Ok(z) = unit(plus(plus(times(usual.x, way[0]), times(usual.y, way[1])), times(usual.z(), way[2]))) else {
                continue;
            };
            let side = unit(cross(z, if dot(z, usual.x).abs() < 0.8 { usual.x } else { usual.y }))?;
            for turn in 0..36 {
                let angle = f64::from(turn) * TAU / 36.0;
                let x = plus(times(side, angle.cos()), times(cross(z, side), angle.sin()));
                let found = gap(z, x);
                if found > widest {
                    (best, widest) = ((z, x), found);
                }
            }
        }
        Ok(best)
    }

    fn face(&mut self, side: &Side) -> Res<usize> {
        let face = self.brep.faces.get(side.face).ok_or("a missing face")?;
        let (mut rings, mut tips) = (Vec::new(), Vec::new());
        let loops = self.outlines(face)?;
        for ring in &loops {
            match ring {
                Outline::Point(vertex) => tips.push(*vertex),
                Outline::Edges(edges) => {
                    let mut lines = Vec::new();
                    for each in edges {
                        let mut parts = self.edge(each.edge)?;
                        if !each.forward {
                            parts.reverse();
                        }
                        lines.extend(parts.into_iter().map(|line| self.oriented(line, each.forward)));
                    }
                    rings.push(lines);
                }
            }
        }
        if let (Surface::Cone { .. }, &[tip], [ring], Some(Outline::Edges(edges))) =
            (&face.surface, &tips[..], &mut rings[..], loops.iter().find(|l| matches!(l, Outline::Edges(_)))) {
            // STEP readers expect a line from the tip of a cone to its edge, where it can be cut open
            let first = edges.first().ok_or("a loop without edges")?;
            let start = self.start(first)?;
            let (a, b) = (self.point(tip)?, self.point(start)?);
            let line = self.w.line(a, minus(b, a))?;
            let (tip, start) = (self.vertex(tip)?, self.vertex(start)?);
            let seam = self.edge_line(tip, start, line, true);
            let (there, back) = (self.oriented(seam, true), self.oriented(seam, false));
            ring.insert(0, there);
            ring.push(back);
        }
        let (surface, same) = self.surface(face, &loops)?;
        if loops.is_empty() {
            let corner = match &face.surface {
                Surface::Sphere { frame, radius } => plus(frame.origin, times(frame.z(), *radius)),
                Surface::Torus { frame, major_radius, minor_radius } => {
                    plus(frame.origin, times(frame.x, major_radius + minor_radius))
                }
                _ => return Err("a face without an outline".into()),
            };
            let corner = self.corner(corner)?;
            let ring = self.w.add(&format!("VERTEX_LOOP('',#{corner})"));
            let bound = self.w.add(&format!("FACE_BOUND('',#{ring},.T.)"));
            let way = if side.forward == same { ".T." } else { ".F." };
            return Ok(self.w.add(&format!("ADVANCED_FACE('',(#{bound}),#{surface},{way})")));
        }
        // Loops run around the normal of the surface, also where the outside is on the other side
        let way = if side.forward { ".T." } else { ".F." };
        let mut bounds = Vec::new();
        for ring in rings {
            let ring = self.w.add(&format!("EDGE_LOOP('',{})", listed(ring)));
            bounds.push(self.w.add(&format!("FACE_BOUND('',#{ring},{way})")));
        }
        let way = if side.forward == same { ".T." } else { ".F." };
        Ok(self.w.add(&format!("ADVANCED_FACE('',{},#{surface},{way})", listed(bounds))))
    }

    /// (line of the surface, whether its normal is that of the file)
    fn surface(&mut self, face: &Face, loops: &[Outline]) -> Res<(usize, bool)> {
        let net = match &face.nurbs {
            Some(nurbs) => nurbs.net()?,
            None => face.surface.net()?,
        };
        if let Some(simple) = self.simple(face, loops, net.as_ref())? {
            return Ok(simple);
        }
        Ok((net.ok_or("an unknown surface")?.write(self.w)?, true))
    }

    /// The same for surfaces that STEP has a name for
    fn simple(&mut self, face: &Face, loops: &[Outline], net: Option<&Net>) -> Res<Option<(usize, bool)>> {
        let plane = |w: &mut Writer, origin, u, v| {
            let place = w.place(origin, cross(u, v), u)?;
            Ok(Some((w.add(&format!("PLANE('',#{place})")), true)))
        };
        let frame = match &face.surface {
            Surface::Plane { origin, u_axis, v_axis } => return plane(self.w, *origin, *u_axis, *v_axis),
            Surface::PlaneThrough { origin, u_point, v_point } => {
                return plane(self.w, *origin, minus(*u_point, *origin), minus(*v_point, *origin));
            }
            Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. } | Surface::Sphere { frame, .. }
            | Surface::Torus { frame, .. } => frame,
            _ => return Ok(None),
        };
        let Some(x) = self.seam(face, loops, frame)? else { return Ok(None) };
        let mut same = true;
        if let Some(net) = net {
            let ([a, b], [c, d]) = (net.range(0), net.range(1));
            // Not in the middle, which can be a corner of the net
            let (p, normal) = net.normal(a + 0.47 * (b - a), c + 0.47 * (d - c));
            let turn = dot(face.surface.normal(p).ok_or("a surface without a normal")?, normal);
            if turn == 0.0 || !turn.is_finite() {
                return Ok(None);
            }
            same = turn > 0.0;
        }
        let ball = matches!(face.surface, Surface::Sphere { .. });
        let (mut z, x) = if ball { self.poles(frame.origin, loops, frame)? } else { (frame.z(), x) };
        let w = &mut *self.w;
        let line = match face.surface {
            Surface::Cylinder { radius, .. } => {
                let place = w.place(frame.origin, z, x)?;
                format!("CYLINDRICAL_SURFACE('',#{place},{})", number(radius)?)
            }
            Surface::Cone { radius_at_origin, half_angle, .. } => {
                if half_angle < 0.0 {
                    z = times(z, -1.0);
                }
                let place = w.place(frame.origin, z, x)?;
                format!("CONICAL_SURFACE('',#{place},{},{})", number(radius_at_origin)?, number(half_angle.abs())?)
            }
            Surface::Sphere { radius, .. } => {
                let place = w.place(frame.origin, z, x)?;
                format!("SPHERICAL_SURFACE('',#{place},{})", number(radius)?)
            }
            Surface::Torus { major_radius, minor_radius, .. } if major_radius > minor_radius => {
                let place = w.place(frame.origin, z, x)?;
                format!("TOROIDAL_SURFACE('',#{place},{},{})", number(major_radius)?, number(minor_radius)?)
            }
            _ => return Ok(None),
        };
        Ok(Some((w.add(&line), same)))
    }

    /// The direction in which a round surface closes on itself: where the face has an edge there, exactly through it.
    /// None if the surface is better drawn as its spline
    fn seam(&self, face: &Face, loops: &[Outline], frame: &Frame) -> Res<Option<Vector>> {
        let mut seen = HashSet::new();
        let mut found = None;
        for ring in loops {
            let Outline::Edges(edges) = ring else { continue };
            for each in edges.iter().filter(|e| !seen.insert(e.edge)) {
                let edge = self.edge_of(each.edge)?;
                let p = edge.at(0.5)?.map_or_else(|| self.point(edge.vertices[0]), Ok)?;
                let out = frame.out(p);
                if let (Surface::Torus { major_radius, minor_radius, .. }, Curve::Circle { frame: ring, .. }) =
                    (&face.surface, &edge.curve) {
                    if norm(cross(ring.z(), frame.z())) < 1e-6 {
                        // The other seam of a ring runs around the axis, in STEP on the outside
                        if (norm(out) - major_radius - minor_radius).abs() > 1e-6 * major_radius {
                            return Ok(None);
                        }
                        continue;
                    }
                }
                if norm(out) > 1e-9 {
                    found = Some(out);
                }
            }
        }
        Ok(Some(found.unwrap_or(frame.x)))
    }
}

impl Edge {
    /// The point after this part of the way, if the curve is known
    fn at(&self, part: f64) -> Res<Option<Vector>> {
        let t = self.interval[0] + part * (self.interval[1] - self.interval[0]);
        if let Some(nurbs) = self.nurbs.as_ref().unwrap_or(&self.curve).nurbs()? {
            return Ok(Some(nurbs.at(t)));
        }
        Ok(match &self.curve {
            Curve::Line { start, end } => Some(plus(*start, times(minus(*end, *start), t))),
            Curve::Circle { frame, radius } => Some(turned(frame, *radius, *radius, t)),
            Curve::Ellipse { frame, radii: [a, b] } => Some(turned(frame, *a, *b, t)),
            _ => None,
        })
    }
}

fn turned(frame: &Frame, a: f64, b: f64, angle: f64) -> Vector {
    plus(frame.origin, plus(times(frame.x, a * angle.cos()), times(frame.y, b * angle.sin())))
}

/// Whether an edge on a circle or an ellipse runs in its direction
fn turns(edge: &Edge, frame: &Frame) -> Res<bool> {
    let [a, b] = edge.interval;
    let Some(nurbs) = edge.nurbs.as_ref().map_or(Ok(None), Curve::nurbs)? else {
        return if b - a <= TAU + 1e-6 { Ok(true) } else { Err("an edge that is too long".into()) };
    };
    let (one, two) = (nurbs.at(a), nurbs.at(a + 1e-3 * (b - a)));
    let turn = dot(cross(minus(one, frame.origin), minus(two, one)), frame.z());
    if turn == 0.0 { Err("an edge without length".into()) } else { Ok(turn > 0.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_spline_is_the_same_curve() {
        let points = [[0., 0., 0., 1.], [1., 3., 0., 1.], [4., 2., 1., 2.], [5., 5., 1., 1.], [9., 1., 0., 1.], [7., 0., 3., 1.]];
        let whole = Nurbs::new(vec![0., 0., 0., 0., 1., 2., 3., 3., 3., 3.], points.to_vec(), true).unwrap();
        for [a, b] in [[0.0, 3.0], [0.5, 2.5], [1.0, 2.0], [1.0, 1.4], [1.2, 1.3], [0.0, 0.1], [2.5, 3.0]] {
            let part = whole.part(a, b).unwrap();
            assert_eq!(part.range(), [a, b]);
            for i in 0..=10 {
                let t = a + (b - a) * f64::from(i) / 10.0;
                assert!(norm(minus(part.at(t), whole.at(t))) < 1e-12, "{a} to {b} at {t}");
            }
            assert!(norm(minus(place(part.points[0]), whole.at(a))) < 1e-12);
        }
        assert!(whole.part(1.0, 1.0).is_err());
    }
}
