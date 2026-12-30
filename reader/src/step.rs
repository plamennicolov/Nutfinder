//! The STEP files that the reader writes for OpenCASCADE, from formats that describe a solid in the same terms.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use crate::asm::{Vector, MISPLACED};

type Res<T> = Result<T, String>;
/// Rows of a turn, and the move in the last column, in the unit of the file
pub type Place = [[f64; 4]; 4];
pub const HERE: Place = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];

pub fn plus(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] + b[i])
}

pub fn minus(a: Vector, b: Vector) -> Vector {
    std::array::from_fn(|i| a[i] - b[i])
}

pub fn times(a: Vector, by: f64) -> Vector {
    a.map(|v| v * by)
}

pub fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: Vector, b: Vector) -> Vector {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn norm(v: Vector) -> f64 {
    dot(v, v).sqrt()
}

pub fn unit(v: Vector) -> Res<Vector> {
    let length = norm(v);
    if length > 0.0 { Ok(v.map(|c| c / length)) } else { Err("a direction without length".into()) }
}

/// Collects the numbered lines of a STEP file
#[derive(Default)]
pub struct Writer {
    text: String,
    count: usize,
    known: HashMap<String, usize>,
    /// Millimetres in one unit of the file that is read
    scale: f64,
    /// Colours of solids and faces
    styles: Vec<usize>,
}

impl Writer {
    pub fn add(&mut self, line: &str) -> usize {
        self.count += 1;
        writeln!(self.text, "#{}={line};", self.count).unwrap();
        self.count
    }

    pub fn once(&mut self, line: String) -> usize {
        if let Some(&known) = self.known.get(&line) {
            return known;
        }
        let made = self.add(&line);
        self.known.insert(line, made);
        made
    }

    pub fn point(&mut self, p: Vector) -> Res<usize> {
        let p = triple(times(p, self.scale))?;
        Ok(self.once(format!("CARTESIAN_POINT('',{p})")))
    }

    pub fn direction(&mut self, d: Vector) -> Res<usize> {
        let d = triple(d)?;
        Ok(self.once(format!("DIRECTION('',{d})")))
    }

    pub fn place(&mut self, origin: Vector, axis: Vector, reference: Vector) -> Res<usize> {
        let (p, a, r) = (self.point(origin)?, self.direction(unit(axis)?)?, self.direction(unit(reference)?)?);
        Ok(self.once(format!("AXIS2_PLACEMENT_3D('',#{p},#{a},#{r})")))
    }

    pub fn vector(&mut self, along: Vector) -> Res<usize> {
        let d = self.direction(unit(along)?)?;
        Ok(self.add(&format!("VECTOR('',#{d},1.)")))
    }

    pub fn line(&mut self, start: Vector, along: Vector) -> Res<usize> {
        let (p, v) = (self.point(start)?, self.vector(along)?);
        Ok(self.add(&format!("LINE('',#{p},#{v})")))
    }

    pub fn ellipse(&mut self, center: Vector, normal: Vector, major: Vector, ratio: f64) -> Res<usize> {
        let big = norm(major);
        if (ratio - 1.0).abs() < 1e-9 {
            let place = self.place(center, normal, major)?;
            return Ok(self.add(&format!("CIRCLE('',#{place},{})", number(big * self.scale)?)));
        }
        let small = big * ratio.abs();
        let (major, big, small) =
            if small > big { (cross(unit(normal)?, major), small, big) } else { (major, big, small) };
        let place = self.place(center, normal, major)?;
        Ok(self.add(&format!("ELLIPSE('',#{place},{},{})", number(big * self.scale)?, number(small * self.scale)?)))
    }

    /// Give a solid or a face a colour
    pub fn paint(&mut self, item: usize, color: [f64; 3]) -> Res<()> {
        let color = [number(color[0])?, number(color[1])?, number(color[2])?].join(",");
        let color = self.once(format!("COLOUR_RGB('',{color})"));
        let fill = self.once(format!("FILL_AREA_STYLE_COLOUR('',#{color})"));
        let fill = self.once(format!("FILL_AREA_STYLE('',(#{fill}))"));
        let area = self.once(format!("SURFACE_STYLE_FILL_AREA(#{fill})"));
        let side = self.once(format!("SURFACE_SIDE_STYLE('',(#{area}))"));
        let side = self.once(format!("SURFACE_STYLE_USAGE(.BOTH.,#{side})"));
        let style = self.once(format!("PRESENTATION_STYLE_ASSIGNMENT((#{side}))"));
        let style = self.add(&format!("STYLED_ITEM('',(#{style}),#{item})"));
        self.styles.push(style);
        Ok(())
    }
}

/// The shortest text that gives this number again, in the form of STEP: always with a point
pub fn number(v: f64) -> Res<String> {
    if !v.is_finite() {
        return Err("not a number".into());
    }
    let size = v.abs();
    if v != 0.0 && !(1e-4..1e16).contains(&size) {
        let text = format!("{v:e}");
        let (digits, power) = text.split_once('e').unwrap();
        let point = if digits.contains('.') { "" } else { "." };
        return Ok(format!("{digits}{point}E{power}"));
    }
    Ok(format!("{v:?}"))
}

/// As STEP writes it between two quotes: other letters than the English ones become numbers
fn text(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        match c {
            '\'' | '\\' => out.extend([c, c]),
            ' '..='~' => out.push(c),
            _ => {
                let units: String = c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("{u:04X}")).collect();
                write!(out, "\\X2\\{units}\\X0\\").unwrap();
            }
        }
    }
    out
}

pub fn triple(v: Vector) -> Res<String> {
    Ok(format!("({},{},{})", number(v[0])?, number(v[1])?, number(v[2])?))
}

pub fn listed(items: impl IntoIterator<Item = usize>) -> String {
    joined(items.into_iter().map(|i| format!("#{i}")))
}

pub fn joined(items: impl IntoIterator<Item = String>) -> String {
    format!("({})", items.into_iter().collect::<Vec<_>>().join(","))
}

// ---- Curves and surfaces made of polynomials ----

pub struct Spline {
    pub degrees: Vec<usize>,
    /// For each direction: values, and how often each counts
    pub knots: Vec<Vec<(f64, i64)>>,
    /// All rows after each other. A curve is one row, a surface has the points of its second direction in each row
    pub points: Vec<Vector>,
    pub weights: Option<Vec<f64>>,
    pub row: usize,
}

impl Spline {
    /// A point in the middle of a curve
    fn middle(&self) -> Res<Vector> {
        let degree = self.degrees[0];
        let knots: Vec<f64> = self.knots[0].iter().flat_map(|&(v, n)| std::iter::repeat_n(v, n.max(0) as usize)).collect();
        let point = |i: usize| -> Option<[f64; 4]> {
            let (p, w) = (self.points.get(i)?, self.weights.as_ref().map_or(1.0, |w| w[i]));
            Some([p[0] * w, p[1] * w, p[2] * w, w])
        };
        let t = (knots.first().ok_or(MISPLACED)? + knots.last().ok_or(MISPLACED)?) / 2.0;
        let at = knots.iter().take(self.points.len()).rposition(|&v| v <= t).ok_or(MISPLACED)?;
        let first = at.checked_sub(degree).ok_or(MISPLACED)?;
        let mut near = (0..=degree).map(|i| point(first + i)).collect::<Option<Vec<_>>>().ok_or(MISPLACED)?;
        for step in 1..=degree {
            for i in (step..=degree).rev() {
                let (low, high) = (knots[first + i], *knots.get(at + 1 + i - step).ok_or(MISPLACED)?);
                let part = if high > low { (t - low) / (high - low) } else { 0.0 };
                near[i] = std::array::from_fn(|c| (1.0 - part) * near[i - 1][c] + part * near[i][c]);
            }
        }
        let [x, y, z, w] = near[degree];
        Ok([x / w, y / w, z / w])
    }

    /// Where to divide an edge that runs over both ends of a closed curve, or all the way around it
    pub fn cut(&self, one: f64, two: f64, closed: bool) -> Res<Option<Vector>> {
        let (low, high) = (self.knots[0][0].0, self.knots[0][self.knots[0].len() - 1].0);
        if norm(minus(self.points[0], self.points[self.points.len() - 1])) > 1e-6 {
            return Ok(None);
        }
        let (first, last) = (one.min(two), one.max(two));
        let little = (high - low) * 1e-6;
        if [low, high].iter().any(|&end| first + little < end && end < last - little) {
            return Ok(Some(self.points[0]));
        }
        if closed { self.middle().map(Some) } else { Ok(None) }
    }

    pub fn write(&self, w: &mut Writer) -> Res<usize> {
        let surface = self.degrees.len() == 2;
        let mut points = Vec::with_capacity(self.points.len());
        for &p in &self.points {
            points.push(w.point(p)?);
        }
        let grid = if surface { joined(points.chunks(self.row).map(|r| listed(r.iter().copied()))) } else { listed(points) };
        let degrees = self.degrees.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
        let repeats: Vec<_> = self.knots.iter().map(|k| joined(k.iter().map(|(_, n)| n.to_string()))).collect();
        let repeats = repeats.join(",");
        let mut values = Vec::new();
        for k in &self.knots {
            values.push(joined(k.iter().map(|&(v, _)| number(v)).collect::<Res<Vec<_>>>()?));
        }
        let values = values.join(",");
        let name = if surface { "SURFACE" } else { "CURVE" };
        let closed = if surface { ".F.,.F.,.F." } else { ".F.,.F." };
        let Some(weights) = &self.weights else {
            return Ok(w.add(&format!("B_SPLINE_{name}_WITH_KNOTS('',{degrees},{grid},.UNSPECIFIED.,{closed},{repeats},\
                                      {values},.UNSPECIFIED.)")));
        };
        let weights = weights.iter().map(|&v| number(v)).collect::<Res<Vec<_>>>()?;
        let weights =
            if surface { joined(weights.chunks(self.row).map(|r| joined(r.iter().cloned()))) } else { joined(weights) };
        Ok(w.add(&format!("(BOUNDED_{name}()B_SPLINE_{name}({degrees},{grid},.UNSPECIFIED.,{closed})\
            B_SPLINE_{name}_WITH_KNOTS({repeats},{values},.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()\
            RATIONAL_B_SPLINE_{name}({weights})REPRESENTATION_ITEM(''){name}())")))
    }
}

// ---- The whole file ----

const HEAD: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));
ENDSEC;
DATA;
";

/// A part in the file: its product, and its shape
pub type Made = (usize, usize);

/// A file with parts, which can stand in several places
pub struct StepFile {
    pub writer: Writer,
    context: usize,
    origin: usize,
    of_part: usize,
    stage: usize,
    count: usize,
}

impl StepFile {
    /// `scale`: millimetres in one unit of the coordinates that will be written
    pub fn new(scale: f64) -> Res<Self> {
        let mut writer = Writer { scale, ..Writer::default() };
        let w = &mut writer;
        let application = w.add("APPLICATION_CONTEXT('')");
        let length = w.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
        let angle = w.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
        let solid = w.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
        let exact = w.add(&format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.01),#{length},'','')"));
        let context = w.add(&format!("(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{exact}))\
            GLOBAL_UNIT_ASSIGNED_CONTEXT((#{length},#{angle},#{solid}))REPRESENTATION_CONTEXT('',''))"));
        let origin = w.place([0., 0., 0.], [0., 0., 1.], [1., 0., 0.])?;
        let of_part = w.add(&format!("PRODUCT_CONTEXT('',#{application},'mechanical')"));
        let stage = w.add(&format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{application},'design')"));
        Ok(Self { writer, context, origin, of_part, stage, count: 0 })
    }

    fn product(&mut self, name: &str, items: impl IntoIterator<Item = usize>) -> Made {
        let (w, context) = (&mut self.writer, self.context);
        let product = w.add(&format!("PRODUCT('{name}','{name}','',(#{}))", self.of_part));
        let formation = w.add(&format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
        let product = w.add(&format!("PRODUCT_DEFINITION('design','',#{formation},#{})", self.stage));
        let items = listed([self.origin].into_iter().chain(items));
        let shape = w.add(&format!("SHAPE_REPRESENTATION('',{items},#{context})"));
        let defined = w.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{product})"));
        w.add(&format!("SHAPE_DEFINITION_REPRESENTATION(#{defined},#{shape})"));
        (product, shape)
    }

    /// `items`: the lines of its solids and open surfaces. Without a name it gets a number
    pub fn part(&mut self, name: &str, items: Vec<usize>) -> Made {
        self.count += 1;
        let name = if name.is_empty() { format!("Part {}", self.count) } else { text(name) };
        self.product(&name, items)
    }

    /// Puts parts in their places. None if there are none
    pub fn finish(mut self, copies: &[(Made, Place)]) -> Res<Option<String>> {
        if copies.is_empty() {
            return Ok(None);
        }
        let moved = |place: &Place| place.iter().flatten().zip(HERE.iter().flatten()).any(|(a, b)| (a - b).abs() > 1e-12);
        if copies.len() > 1 || moved(&copies[0].1) {
            let column = |m: &Place, c: usize| [m[0][c], m[1][c], m[2][c]];
            let mut places = Vec::new();
            for (_, m) in copies {
                places.push(self.writer.place(column(m, 3), column(m, 2), column(m, 0))?);
            }
            let mut seen = HashSet::from([self.origin]);
            let items: Vec<_> = places.iter().copied().filter(|p| seen.insert(*p)).collect();
            let (whole, together) = self.product("design", items);
            let (w, origin) = (&mut self.writer, self.origin);
            for (i, (((defined, shape), _), place)) in copies.iter().zip(places).enumerate() {
                let used = w.add(&format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('{}','','',#{whole},#{defined},$)", i + 1));
                let used = w.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{used})"));
                let to = w.add(&format!("ITEM_DEFINED_TRANSFORMATION('','',#{origin},#{place})"));
                let relation = w.add(&format!("(REPRESENTATION_RELATIONSHIP('','',#{shape},#{together})\
                    REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{to})SHAPE_REPRESENTATION_RELATIONSHIP())"));
                w.add(&format!("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{relation},#{used})"));
            }
        }
        let w = &mut self.writer;
        if !w.styles.is_empty() {
            let styles = listed(std::mem::take(&mut w.styles));
            w.add(&format!("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',{styles},#{})", self.context));
        }
        Ok(Some(format!("{HEAD}{}ENDSEC;\nEND-ISO-10303-21;\n", w.text)))
    }
}

#[cfg(test)]
mod tests {
    use super::{number, text};

    #[test]
    fn numbers_have_a_point() {
        let texts: Vec<_> = [0.0, -0.0, 30.0, 0.1, 1e-5, -1.5e-7, 1e16, 123456789.25].iter().map(|&v| number(v).unwrap()).collect();
        assert_eq!(texts, ["0.0", "-0.0", "30.0", "0.1", "1.E-5", "-1.5E-7", "1.E16", "123456789.25"]);
        assert!(number(f64::NAN).is_err());
    }

    #[test]
    fn names_are_written_in_plain_letters() {
        assert_eq!(text(r"Rob's \ 5"), r"Rob''s \\ 5");
        assert_eq!(text("Ø5 я"), r"\X2\00D8\X0\5 \X2\044F\X0\");
    }
}
