//! Writes the solids of a Fusion file as a STEP file.
//!
//! STEP describes a solid in the same terms: faces on surfaces, bounded by loops of edges on curves. So everything the
//! app can do with STEP files works for Fusion files as well: smooth faces, real edges, cuts, volume.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

use crate::asm::{Model, Record, Token, Value, Vector, CLOSE, DIRECTION, DOUBLE, INT, MISPLACED, OPEN, POSITION,
    TRUE};
use crate::step::{cross, dot, listed, minus, norm, number, plus, times, unit, Place, Spline, StepFile, Writer};

/// Fusion stores centimetres
const SCALE: f64 = 10.0;
/// Pieces for one turn of a thread. Off by less than a thousandth of a percent of the radius
const HELIX_STEPS: f64 = 24.0;

type Res<T> = Result<T, String>;
// ---- Curves and surfaces made of polynomials ----

/// The spline at the start of `tokens`. Both ends of a knot list are stored one short
fn read_spline(tokens: &[Token], directions: usize) -> Res<Spline> {
    let rational = tokens[0].text() == b"nurbs";
    let mut rest = tokens[1..].iter();
    let mut next = || rest.next().ok_or(MISPLACED);
    let mut degrees = Vec::new();
    for _ in 0..directions {
        degrees.push(next()?.int()?);
    }
    let mut token = next()?;
    while token.tag != INT {
        token = next()?; // open, closed or periodic, and which directions have weights
    }
    let mut counts = vec![token.int()?];
    for _ in 1..directions {
        counts.push(next()?.int()?);
    }
    let (mut knots, mut sizes) = (Vec::new(), Vec::new());
    for n in counts {
        let mut list = Vec::new();
        for _ in 0..n {
            list.push((next()?.real()?, next()?.int()?));
        }
        knots.push(list);
    }
    for (k, &degree) in knots.iter_mut().zip(&degrees) {
        if k.len() < 2 || !(1..=25).contains(&degree) || k.iter().any(|(_, n)| !(0..1_000_000).contains(n)) {
            return Err("knots".into());
        }
        k[0].1 += 1;
        k.last_mut().unwrap().1 += 1;
        sizes.push(usize::try_from(k.iter().map(|(_, n)| n).sum::<i64>() - degree - 1).unwrap_or(0));
    }
    let wide = if rational { 4 } else { 3 };
    let count = sizes.iter().try_fold(1usize, |n, s| n.checked_mul(*s)).ok_or("control points")?;
    let values = rest.as_slice();
    if sizes.iter().any(|&s| s < 2) || values.len() / wide < count || values[..count * wide].iter().any(|t| t.tag != DOUBLE) {
        return Err("control points".into());
    }
    let row = if directions == 2 { sizes[1] } else { count };
    let (mut points, mut weights) = (Vec::with_capacity(count), Vec::new());
    for i in 0..count {
        // The file holds a surface with its first direction in each row
        let at = wide * if directions == 2 { i % row * sizes[0] + i / row } else { i };
        points.push([values[at].real()?, values[at + 1].real()?, values[at + 2].real()?]);
        if rational {
            weights.push(values[at + 3].real()?);
        }
    }
    Ok(Spline { degrees: degrees.iter().map(|&d| d as usize).collect(), knots, points,
        weights: rational.then_some(weights), row })
}

/// The contents of the first bracket of a record, or of the one it refers to
fn definition<'m, 'a>(model: &'m Model<'a>, tokens: &'m [Token<'a>]) -> Res<&'m [Token<'a>]> {
    for (i, _) in tokens.iter().enumerate().filter(|(_, t)| t.tag == OPEN) {
        let first = tokens.get(i + 1).ok_or(MISPLACED)?;
        if first.is_name() && first.text() == b"ref" {
            let number = tokens.get(i + 2).ok_or(MISPLACED)?.int()?;
            return model.block(number).ok_or_else(|| "a missing definition".into());
        }
        let mut depth = 0;
        for (j, token) in tokens.iter().enumerate().skip(i) {
            depth += i32::from(token.tag == OPEN) - i32::from(token.tag == CLOSE);
            if depth == 0 {
                return Ok(&tokens[i + 1..j]);
            }
        }
    }
    Err("no definition".into())
}

/// Fusion stores how a shape was made (a rounding, a loft) and, directly beside it, the spline that it draws. Splines in
/// deeper brackets belong to the shapes it was made from.
fn own_spline(model: &Model, tokens: &[Token], directions: usize) -> Res<Spline> {
    let tokens = definition(model, tokens)?;
    let mut depth = 0;
    for (i, token) in tokens.iter().enumerate() {
        depth += i32::from(token.tag == OPEN) - i32::from(token.tag == CLOSE);
        if depth == 0 && token.is_name() && matches!(token.text(), b"nubs" | b"nurbs")
            && (tokens.get(i + 2).ok_or(MISPLACED)?.tag == INT) == (directions == 2) {
            return read_spline(&tokens[i..], directions);
        }
    }
    let kind = tokens.first().ok_or(MISPLACED)?.text();
    if kind.starts_with(b"helix") {
        return Helix::new(tokens)?.spline(directions);
    }
    Err(format!("no spline in {}", String::from_utf8_lossy(kind)))
}

/// The edges and flanks of threads and springs are stored by their formula only
struct Helix {
    flank: bool,
    center: Vector,
    major: Vector,
    minor: Vector,
    pitch: Vector,
    axis: Vector,
    line: Option<Vector>,
    taper: f64,
    range: (f64, f64),
    across: (f64, f64),
}

impl Helix {
    fn new(tokens: &[Token]) -> Res<Self> {
        let first = tokens.iter().position(|t| t.tag == POSITION).ok_or(MISPLACED)?;
        let numbers: Vec<f64> = tokens[..first].iter().filter(|t| t.tag == DOUBLE).filter_map(|t| t.real().ok()).collect();
        let rest = &tokens[first..];
        let vectors: Vec<Vector> = rest.iter()
            .filter_map(|t| if let Value::Vector(v) = t.value { Some(v) } else { None }).collect();
        let (&[center, major, minor, pitch, axis, ..], &[a, b, ..], &[.., c, d]) = (&vectors[..], &numbers[..], &numbers[..])
        else {
            return Err(MISPLACED.into());
        };
        Ok(Self { flank: tokens[0].text() == b"helix_spl_line", center, major, minor, pitch, axis,
            line: vectors.get(5).copied(), taper: rest.iter().find(|t| t.tag == DOUBLE).ok_or(MISPLACED)?.real()?,
            range: (c, d), across: (a, b) })
    }

    /// Point and derivative
    fn at(&self, t: f64, u: f64) -> Res<(Vector, Vector)> {
        let turns = t / TAU;
        let wide = 1.0 + self.taper * turns;
        let grow = self.taper / TAU;
        let out = plus(times(self.major, t.cos()), times(self.minor, t.sin()));
        let side = minus(times(self.minor, t.cos()), times(self.major, t.sin()));
        let mut point = plus(plus(self.center, times(out, wide)), times(self.pitch, turns));
        let mut slope = plus(plus(times(side, wide), times(out, grow)), times(self.pitch, 1.0 / TAU));
        if u != 0.0 {
            let [x, y, z] = self.line.ok_or(MISPLACED)?;
            point = plus(point, times(plus(plus(times(out, x), times(side, y)), times(self.axis, z)), u));
            slope = plus(slope, times(minus(times(side, x), times(out, y)), u));
        }
        Ok((point, slope))
    }

    fn spline(&self, directions: usize) -> Res<Spline> {
        if directions == 2 && !self.flank {
            return Err("an unknown helix".into());
        }
        let (low, high) = self.range;
        let n = ((high - low) / TAU * HELIX_STEPS).ceil().max(2.0);
        if !(high > low && n <= 100_000.0) {
            return Err("helix".into());
        }
        let step = (high - low) / n;
        let n = n as usize;
        let times_: Vec<f64> = (0..=n).map(|i| if i == n { high } else { i as f64 * step + low }).collect();
        let row = |u: f64| -> Res<Vec<Vector>> {
            let mut points = Vec::with_capacity(3 * n + 1);
            for (i, &t) in times_.iter().enumerate() {
                let (p, d) = self.at(t, u)?;
                let third = times(d, step / 3.0);
                if i == 0 {
                    points.push(p);
                } else {
                    points.push(minus(p, third));
                }
                if i == n {
                    points.push(p);
                } else {
                    points.push(plus(p, third));
                }
            }
            Ok(points)
        };
        let knots = times_.iter().enumerate().map(|(i, &t)| (t, if i == 0 || i == n { 4 } else { 2 })).collect();
        if directions == 1 {
            let points = row(0.0)?;
            return Ok(Spline { degrees: vec![3], knots: vec![knots], row: points.len(), points, weights: None });
        }
        let (low, high) = self.across;
        let mut points = row(low)?;
        let row_ = points.len();
        points.extend(row(high)?);
        Ok(Spline { degrees: vec![1, 3], knots: vec![vec![(low, 2), (high, 2)], knots], points, weights: None, row: row_ })
    }
}

// ---- Faces, edges and points ----

type Corner = (usize, Vector);
type Curve = (usize, bool, Option<Rc<Spline>>);

/// Writes the faces of one body. Counts what it has to leave out.
struct Body<'m, 'a, 'w> {
    model: &'m Model<'a>,
    w: &'w mut Writer,
    vertices: HashMap<i64, Corner>,
    edges: HashMap<i64, Vec<usize>>,
    curves: HashMap<i64, Curve>,
    missing: usize,
}

impl<'m, 'a> Body<'m, 'a, '_> {
    /// The records from `first` on, each pointing to the next one. `owner` is where they point to whom they belong to
    fn chain(&self, first: i64, owner: Option<(usize, i64)>) -> Res<Vec<(i64, &'m Record<'a>)>> {
        let (mut out, mut seen, mut at) = (Vec::new(), HashSet::new(), first);
        while let Some(record) = self.model.get(at) {
            if !seen.insert(at) {
                break;
            }
            if let Some((place, owner)) = owner {
                if record.pointer(place)? != owner {
                    break;
                }
            }
            out.push((at, record));
            at = record.pointer(2)?;
        }
        Ok(out)
    }

    fn vertex(&mut self, pointer: i64) -> Res<Corner> {
        if let Some(&known) = self.vertices.get(&pointer) {
            return Ok(known);
        }
        let point = self.model.need(self.model.need(pointer)?.pointer(3)?)?;
        let [p] = point.vectors(POSITION).map_err(|_| "a corner without a place")?;
        let place = self.w.point(p)?;
        let corner = (self.w.add(&format!("VERTEX_POINT('',#{place})")), p);
        self.vertices.insert(pointer, corner);
        Ok(corner)
    }

    /// (line of the curve, whether it runs against its spline, the spline)
    fn curve(&mut self, pointer: i64) -> Res<Curve> {
        if let Some(known) = self.curves.get(&pointer) {
            return Ok(known.clone());
        }
        let record = self.model.need(pointer)?;
        let curve = match record.kind() {
            b"straight" => {
                let ([point], [along]) = (record.vectors(POSITION)?, record.vectors(DIRECTION)?);
                (self.w.line(point, along)?, false, None)
            }
            b"ellipse" => {
                let ([center], [normal, major]) = (record.vectors(POSITION)?, record.vectors(DIRECTION)?);
                let [ratio] = record.reals()?;
                (self.w.ellipse(center, normal, major, ratio)?, false, None)
            }
            b"intcurve" => {
                let against = record.first_choice()?;
                let spline = own_spline(self.model, &record.tokens, 1)?;
                (spline.write(self.w)?, against, Some(Rc::new(spline)))
            }
            kind => return Err(format!("curve {}", String::from_utf8_lossy(kind))),
        };
        self.curves.insert(pointer, curve.clone());
        Ok(curve)
    }

    /// The lines of an edge. None for the tip of a cone, which has no length. Two if it runs over the ends of a closed
    /// spline, which STEP readers do not expect.
    fn edge(&mut self, pointer: i64) -> Res<Vec<usize>> {
        if let Some(known) = self.edges.get(&pointer) {
            return Ok(known.clone());
        }
        let record = self.model.need(pointer)?;
        let [_, _, start, end, _, curve] = record.pointers()?;
        if curve < 0 {
            self.edges.insert(pointer, Vec::new());
            return Ok(Vec::new());
        }
        let (line, mut against, spline) = self.curve(curve)?;
        let mut ends = vec![self.vertex(start)?.0, self.vertex(end)?.0];
        let turned = record.tokens.iter().any(|t| t.tag == TRUE);
        if let Some(spline) = spline {
            let sign = if turned != against { -1.0 } else { 1.0 };
            let [first, last] = record.reals()?;
            if let Some(point) = spline.cut(sign * first, sign * last, start == end)? {
                let place = self.w.point(point)?;
                ends.insert(1, self.w.add(&format!("VERTEX_POINT('',#{place})")));
            }
        }
        against ^= turned;
        let way = if against { ".F." } else { ".T." };
        let lines: Vec<_> = ends.windows(2)
            .map(|e| self.w.add(&format!("EDGE_CURVE('',#{},#{},#{line},{way})", e[0], e[1]))).collect();
        self.edges.insert(pointer, lines.clone());
        Ok(lines)
    }

    /// (line of the surface, whether it points the other way)
    fn surface(&mut self, record: &Record, points: &[Vector], cut: Option<Vector>) -> Res<(usize, bool)> {
        match record.kind() {
            b"plane" => {
                let ([center], [normal, x]) = (record.vectors(POSITION)?, record.vectors(DIRECTION)?);
                let place = self.w.place(center, normal, x)?;
                Ok((self.w.add(&format!("PLANE('',#{place})")), false))
            }
            b"sphere" => {
                let ([center], [axis, x], [radius]) = (record.vectors(POSITION)?, record.vectors(DIRECTION)?, record.reals()?);
                let place = self.w.place(center, axis, x)?;
                let size = number(radius.abs() * SCALE)?;
                Ok((self.w.add(&format!("SPHERICAL_SURFACE('',#{place},{size})")), radius < 0.0))
            }
            b"torus" => {
                let ([center], [axis, x]) = (record.vectors(POSITION)?, record.vectors(DIRECTION)?);
                let [big, small] = record.reals()?;
                let place = self.w.place(center, axis, x)?;
                let sizes = format!("{},{}", number(big.abs() * SCALE)?, number(small.abs() * SCALE)?);
                let line = if big.abs() >= small.abs() {
                    self.w.add(&format!("TOROIDAL_SURFACE('',#{place},{sizes})"))
                } else if big > 0.0 {
                    self.w.add(&format!("DEGENERATE_TOROIDAL_SURFACE('',#{place},{sizes},.T.)"))
                } else {
                    self.barrel(center, unit(axis)?, unit(x)?, -big, small.abs())?
                };
                Ok((line, small < 0.0))
            }
            b"cone" => self.cone(record, points, cut),
            b"spline" => {
                let against = record.first_choice()?;
                Ok((own_spline(self.model, &record.tokens, 2)?.write(self.w)?, against))
            }
            kind => Err(format!("surface {}", String::from_utf8_lossy(kind))),
        }
    }

    /// The inside of a ring that overlaps itself, as an arc turned around the axis. STEP has a ring for it too, but
    /// OpenCASCADE takes the outside of that.
    fn barrel(&mut self, center: Vector, axis: Vector, out: Vector, far: f64, radius: f64) -> Res<usize> {
        let half = (far / radius).acos();
        let circle = self.w.ellipse(minus(center, times(out, far)), cross(out, axis), times(out, -radius), 1.0)?;
        let arc = self.w.add(&format!("TRIMMED_CURVE('',#{circle},(PARAMETER_VALUE({})),(PARAMETER_VALUE({})),.T.,\
            .PARAMETER.)", number(PI - half)?, number(PI + half)?));
        let (p, d) = (self.w.point(center)?, self.w.direction(axis)?);
        let line = self.w.add(&format!("AXIS1_PLACEMENT('',#{p},#{d})"));
        Ok(self.w.add(&format!("SURFACE_OF_REVOLUTION('',#{arc},#{line})")))
    }

    fn cone(&mut self, record: &Record, points: &[Vector], cut: Option<Vector>) -> Res<(usize, bool)> {
        let ([center], [axis, mut major]) = (record.vectors(POSITION)?, record.vectors(DIRECTION)?);
        let [ratio, sine, cosine] = record.reals()?;
        let mut axis = unit(axis)?;
        let (radius, inward) = (norm(major), cosine < 0.0);
        let round = (ratio - 1.0).abs() < 1e-9;
        if let (true, Some(cut)) = (round, cut) {
            let out = minus(cut, center);
            let out = minus(out, times(axis, dot(out, axis)));
            if norm(out) > 1e-3 * radius {
                major = out;
            }
        }
        if sine.abs() < 1e-10 {
            if round {
                let place = self.w.place(center, axis, major)?;
                let size = number(radius * SCALE)?;
                return Ok((self.w.add(&format!("CYLINDRICAL_SURFACE('',#{place},{size})")), inward));
            }
            let base = self.w.ellipse(center, axis, major, ratio)?;
            let along = self.w.vector(axis)?;
            return Ok((self.w.add(&format!("SURFACE_OF_LINEAR_EXTRUSION('',#{base},#{along})")), inward));
        }
        let mut slope = sine / cosine;
        if round {
            if slope < 0.0 {
                (axis, slope) = (times(axis, -1.0), -slope);
            }
            let place = self.w.place(center, axis, major)?;
            let (size, angle) = (number(radius * SCALE)?, number(slope.atan())?);
            return Ok((self.w.add(&format!("CONICAL_SURFACE('',#{place},{size},{angle})")), inward));
        }
        // An elliptical cone, as a spline that is just long enough
        if points.is_empty() {
            return Err(MISPLACED.into());
        }
        let heights = points.iter().map(|&p| dot(minus(p, center), axis));
        let (low, high) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), h| (a.min(h), b.max(h)));
        let more = 0.1 * (high - low) + 1e-3;
        let tip = -radius / slope;
        let (low, high) = (low - more, high + more);
        let (low, high) = if slope > 0.0 { (low.max(tip), high) } else { (low, high.min(tip)) };
        let minor = times(cross(axis, major), ratio);
        let ring = [(1., 0.), (1., 1.), (0., 1.), (-1., 1.), (-1., 0.), (-1., -1.), (0., -1.), (1., -1.), (1., 0.)];
        let (mut grid, mut weights) = (Vec::new(), Vec::new());
        for (i, (x, y)) in ring.into_iter().enumerate() {
            for h in [low, high] {
                let out = times(plus(times(major, x), times(minor, y)), 1.0 + h * slope / radius);
                grid.push(plus(plus(center, times(axis, h)), out));
                weights.push(if i % 2 == 0 { 1.0 } else { 0.5f64.sqrt() });
            }
        }
        let knots = vec![vec![(0., 3), (1., 2), (2., 2), (3., 2), (4., 3)], vec![(low, 2), (high, 2)]];
        let spline = Spline { degrees: vec![2, 1], knots, points: grid, weights: Some(weights), row: 2 };
        Ok((spline.write(self.w)?, inward))
    }

    /// (edges as lines, corners in their order). The tip of a cone is a loop with a corner and no edges.
    fn ring(&mut self, record: &Record) -> Res<(Vec<usize>, Vec<Corner>)> {
        let (mut edges, mut corners) = (Vec::new(), Vec::new());
        for (_, side) in self.chain(record.pointer(3)?, None)? {
            let edge = side.pointer(5)?;
            let mut lines = self.edge(edge)?;
            let [_, _, start, end] = self.model.need(edge)?.pointers()?;
            let back = side.first_choice()?;
            corners.push(self.vertex(if back { end } else { start })?);
            if back {
                lines.reverse();
            }
            edges.extend(lines.into_iter().map(|line| self.oriented(line, back)));
        }
        Ok((edges, corners))
    }

    fn oriented(&mut self, line: usize, back: bool) -> usize {
        self.w.add(&format!("ORIENTED_EDGE('',*,*,#{line},{})", if back { ".F." } else { ".T." }))
    }

    fn face(&mut self, pointer: i64, record: &Record) -> Res<usize> {
        let [_, _, _, first, _, _, surface] = record.pointers()?;
        let (mut points, mut tips, mut rings) = (Vec::new(), Vec::new(), Vec::new());
        for (_, ring) in self.chain(first, Some((4, pointer)))? {
            let (edges, corners) = self.ring(ring)?;
            points.extend(corners.iter().map(|c| c.1));
            if edges.is_empty() {
                tips.push(*corners.first().ok_or(MISPLACED)?);
            } else {
                rings.push((edges, corners));
            }
        }
        let whole = tips.is_empty() && rings.is_empty();
        let shape = self.model.need(surface)?;
        // Fusion lets a face run all around a cylinder. OpenCASCADE cuts it open along a line, and that goes wrong when
        // the line passes close to a corner instead of through it
        let mut cut = rings.iter().find(|(_, c)| c.len() == 1).map(|(_, c)| c[0].1);
        if let (b"cone", &[(tip, start)], [(edges, corners)]) = (shape.kind(), &tips[..], &mut rings[..]) {
            let (corner, place) = corners[0];
            let along = self.w.vector(minus(place, start))?;
            let from = self.w.point(start)?;
            let line = self.w.add(&format!("LINE('',#{from},#{along})"));
            let seam = self.w.add(&format!("EDGE_CURVE('',#{tip},#{corner},#{line},.T.)"));
            let (there, back) = (self.oriented(seam, false), self.oriented(seam, true));
            edges.insert(0, there);
            edges.push(back);
            tips.clear();
            cut = Some(place);
        }
        let (line, against) = self.surface(shape, &points, cut)?;
        if whole {
            // a whole ball or ring
            let ([center], [axis, x]) = (shape.vectors(POSITION)?, shape.vectors(DIRECTION)?);
            let p = match shape.kind() {
                b"sphere" => plus(center, times(unit(axis)?, shape.reals::<1>()?[0].abs())),
                b"torus" => plus(center, times(unit(x)?, shape.reals::<2>()?.iter().sum())),
                _ => return Err("a face without an outline".into()),
            };
            let place = self.w.point(p)?;
            tips = vec![(self.w.add(&format!("VERTEX_POINT('',#{place})")), p)];
        }
        let mut ends: Vec<_> = rings.into_iter().map(|(edges, _)| self.w.add(&format!("EDGE_LOOP('',{})", listed(edges)))).collect();
        if ends.is_empty() {
            ends = tips.into_iter().map(|(corner, _)| self.w.add(&format!("VERTEX_LOOP('',#{corner})"))).collect();
        }
        let bounds: Vec<_> = ends.into_iter().map(|ring| self.w.add(&format!("FACE_BOUND('',#{ring},.T.)"))).collect();
        let way = if record.first_choice()? != against { ".F." } else { ".T." };
        Ok(self.w.add(&format!("ADVANCED_FACE('',{},#{line},{way})", listed(bounds))))
    }

    /// The lines of the solids and open surfaces of a body
    fn solids(&mut self, body: i64) -> Res<Vec<usize>> {
        let mut out = Vec::new();
        for (_, lump) in self.chain(self.model.need(body)?.pointer(2)?, None)? {
            for (_, shell) in self.chain(lump.pointer(3)?, None)? {
                let (mut faces, mut closed) = (Vec::new(), true);
                for (at, record) in self.chain(shell.pointer(4)?, None)? {
                    match self.face(at, record) {
                        Ok(face) => faces.push(face),
                        Err(reason) => {
                            eprintln!("a face was left out: {reason}");
                            self.missing += 1;
                            closed = false;
                            continue;
                        }
                    }
                    closed = closed && self.closed(at, record)?;
                }
                if faces.is_empty() {
                    continue;
                }
                let kind = if closed { "CLOSED" } else { "OPEN" };
                let shell = self.w.add(&format!("{kind}_SHELL('',{})", listed(faces)));
                out.push(self.w.add(&if closed {
                    format!("MANIFOLD_SOLID_BREP('',#{shell})")
                } else {
                    format!("SHELL_BASED_SURFACE_MODEL('',(#{shell}))")
                }));
            }
        }
        Ok(out)
    }

    /// Whether every edge has a face on its other side
    fn closed(&self, pointer: i64, record: &Record) -> Res<bool> {
        for (_, ring) in self.chain(record.pointer(3)?, Some((4, pointer)))? {
            for (_, side) in self.chain(ring.pointer(3)?, None)? {
                if side.pointer(4)? < 0 && self.model.need(side.pointer(5)?)?.pointer(5)? >= 0 {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// The bodies with these numbers, as (place in the file, colour). Older states of a body follow the current one and share
/// its number.
fn wanted(model: &Model, keys: &Keys) -> Res<Vec<(i64, Option<[f64; 3]>)>> {
    let mut bodies = Vec::new();
    for (at, record) in model.records.iter().enumerate().filter(|(_, r)| r.kind() == b"body") {
        bodies.push((at as i64, record.tokens.iter().find(|t| t.tag == INT).ok_or(MISPLACED)?.int()?));
    }
    if bodies.iter().all(|&(_, key)| key < 0) {
        for (i, body) in bodies.iter_mut().enumerate() {
            body.1 = i as i64; // without numbers their order counts
        }
    }
    let mut seen = HashSet::new();
    Ok(bodies.into_iter().filter(|&(_, key)| seen.insert(key))
        .filter_map(|(at, key)| Some((at, keys.iter().find(|(k, _)| *k == key)?.1))).collect())
}

/// Numbers of bodies in a file, and their colour if they have one
pub type Keys = Vec<(i64, Option<[f64; 3]>)>;

/// The solids of one component: the contents of an .smb file, and which bodies to take
pub struct Part {
    pub data: Vec<u8>,
    pub keys: Keys,
}

/// `copies` are pairs of a part and its place. Returns (STEP file or None, faces left out)
pub fn write(parts: &[Part], copies: &[(usize, Place)]) -> Res<(Option<String>, usize)> {
    let mut file = StepFile::new(SCALE)?;
    let (mut missing, mut made) = (0, HashMap::new());
    for (i, part) in parts.iter().enumerate() {
        let model = Model::new(&part.data)?;
        let mut items = Vec::new();
        let mut body = Body { model: &model, w: &mut file.writer, vertices: HashMap::new(), edges: HashMap::new(),
            curves: HashMap::new(), missing: 0 };
        for (at, color) in wanted(&model, &part.keys)? {
            for line in body.solids(at)? {
                items.push(line);
                if let Some(color) = color {
                    body.w.paint(line, color)?;
                }
            }
        }
        missing += body.missing;
        if !items.is_empty() {
            made.insert(i, file.part("", items));
        }
    }
    let copies: Vec<_> = copies.iter().filter_map(|(part, place)| Some((*made.get(part)?, *place))).collect();
    Ok((file.finish(&copies)?, missing))
}
