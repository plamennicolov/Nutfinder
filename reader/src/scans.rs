//! 3D scans that are too large to show whole.
//!
//! A scan can hold tens of millions of points, more than there is memory for and far more than the window can turn
//! smoothly. Above a limit, all points inside the same small cube become one point in their middle. The PLY file is then
//! read in pieces, twice.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::mesh::{fan, Header, Numbers, Order, Row, DAMAGED};
use crate::scene::{minus, Color, Point, Shape};

type Result<T> = std::result::Result<T, String>;

pub struct Limits {
    /// Of a cloud, or triangles of a mesh. Above this it is thinned
    pub most: usize,
    /// About how many points are left then. A mesh has twice as many triangles
    pub cloud: usize,
    pub mesh: usize,
}

pub const LIMITS: Limits = Limits { most: 3_000_000, cloud: 2_000_000, mesh: 700_000 };
/// The longest header that is looked for
const HEADER: usize = 1 << 16;
/// For the number of a cube along each axis
const BITS: u32 = 21;
const NONE: u32 = u32::MAX;

pub struct Thin {
    pub shape: Shape,
    pub size: Point,
    /// As many as the file holds
    pub points: usize,
    pub triangles: usize,
}

struct Cubes {
    low: Point,
    side: f64,
}

impl Cubes {
    /// The number of the cube that a point is in
    fn of(&self, p: &[f32; 3]) -> u64 {
        (0..3).fold(0, |n, i| n << BITS | ((f64::from(p[i]) - self.low[i]) / self.side) as u64)
    }
}

/// The scan in a PLY file, or None if it can be read whole
pub fn thin(path: &Path, limits: &Limits) -> Result<Option<Thin>> {
    let failed = |e: std::io::Error| e.to_string();
    let mut file = File::open(path).map_err(failed)?;
    let mut start = Vec::new();
    file.by_ref().take(HEADER as u64).read_to_end(&mut start).map_err(failed)?;
    let Ok(header) = Header::new(&start) else { return Ok(None) };
    let find = |name| header.elements.iter().position(|e| e.name == name);
    let Some(at_points) = find("vertex") else { return Ok(None) };
    let faces = find("face").map(|i| (i, header.elements[i].count)).filter(|f| f.1 > 0);
    let (vertex, triangles) = (&header.elements[at_points], faces.map_or(0, |f| f.1));
    if header.order == Order::Text || faces.is_some_and(|f| f.0 < at_points)
        || triangles.max(if triangles > 0 { 0 } else { vertex.count }) <= limits.most {
        return Ok(None);
    }
    let mut row = Row::default();
    // From the first number of the first point on
    let mut from_points = || -> Result<_> {
        let mut data = BufReader::with_capacity(1 << 20, File::open(path).map_err(failed)?);
        data.seek(SeekFrom::Start(header.length as u64)).map_err(failed)?;
        let mut numbers = Numbers::Binary { data, big: header.order == Order::Big };
        for element in &header.elements[..at_points] {
            for _ in 0..element.count {
                element.read(&mut numbers, &mut row)?;
            }
        }
        Ok(numbers)
    };

    let mut numbers = from_points()?;
    let mut line = Row::default();
    let mut points: Vec<[f32; 3]> = Vec::new();
    let (mut low, mut high, mut good) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], 0);
    for _ in 0..vertex.count {
        vertex.read(&mut numbers, &mut line)?;
        let p = line.at.map(|v| v as f32);
        points.push(p);
        if placed(&p) {
            good += 1;
            for i in 0..3 {
                (low[i], high[i]) = (low[i].min(f64::from(p[i])), high[i].max(f64::from(p[i])));
            }
        }
    }
    if good == 0 {
        return Err("The file holds points without a place".into());
    }

    // A surface fills four times as many cubes of half the size, so one try tells the right size
    let wanted = if triangles > 0 { limits.mesh } else { limits.cloud };
    let size = minus(&high, &low);
    let longest = size.iter().fold(1e-9, |a: f64, b| a.max(*b));
    let smallest = longest / f64::from((1 << BITS) - 2);
    let mut cubes = Cubes { low, side: longest / 400.0 };
    let used = |cubes: &Cubes| points.iter().filter(|p| placed(p)).map(|p| cubes.of(p)).collect::<FxHashSet<_>>().len();
    let mut count = used(&cubes);
    for _ in 0..3 {
        cubes.side = (cubes.side * (count as f64 / wanted as f64).sqrt()).max(smallest);
        count = used(&cubes);
        if count * 10 < wanted * 13 || cubes.side <= smallest {
            break;
        }
    }

    let mut known: FxHashMap<u64, u32> = FxHashMap::with_capacity_and_hasher(count, Default::default());
    let mut totals = vec![[0f64; 9]; count];
    let mut each = vec![0f64; count];
    let mut numbers = from_points()?;
    let mut number = Vec::with_capacity(points.len());
    for p in points {
        vertex.read(&mut numbers, &mut line)?;
        if !placed(&p) {
            number.push(NONE);
            continue;
        }
        let next = known.len() as u32;
        let i = *known.entry(cubes.of(&p)).or_insert(next);
        number.push(i);
        let total = totals.get_mut(i as usize).ok_or("The file changed while it was read")?;
        each[i as usize] += 1.0;
        let color = line.color.map(f64::from);
        let normal = line.normal.map(|v| if v.is_finite() { f64::from(v) } else { 0.0 });
        let length = normal.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-20);
        for k in 0..3 {
            total[k] += f64::from(p[k]);
            total[3 + k] += normal[k] / length;
            total[6 + k] += color[k];
        }
    }
    let middle = |first: usize| totals.iter().zip(&each).map(move |(t, n)| [0, 1, 2].map(|k| t[first + k] / n));
    let mut shape = Shape { points: middle(0).collect(), ..Shape::default() };
    if vertex.smooth {
        shape.normals = middle(3).map(|n| {
            let length = n.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-20);
            n.map(|v| (v / length) as f32)
        }).collect();
    }
    if vertex.colored {
        shape.color = Color::Points(middle(6).map(|c| c.map(|v| v.round() as u8)).collect());
    }
    if let Some((at_faces, _)) = faces {
        for element in &header.elements[at_points + 1..at_faces] {
            for _ in 0..element.count {
                element.read(&mut numbers, &mut line)?;
            }
        }
        // The triangles between the points that are left, each one once
        let mut seen = FxHashSet::default();
        for _ in 0..triangles {
            header.elements[at_faces].read(&mut numbers, &mut line)?;
            for corner in &mut line.polygon {
                *corner = *number.get(*corner as usize).ok_or(DAMAGED)?;
            }
            for [a, b, c] in fan(&line.polygon) {
                if a == b || b == c || a == c || [a, b, c].contains(&NONE) {
                    continue;
                }
                // Begin with the lowest number, which keeps the side that faces outwards
                let turned = if a < b && a < c { [a, b, c] } else if b < c { [b, c, a] } else { [c, a, b] };
                if seen.insert(turned) {
                    shape.triangles.push(turned);
                }
            }
        }
        if shape.triangles.is_empty() {
            return Err("The scan holds no surface".into());
        }
    }
    Ok(Some(Thin { shape, size, points: vertex.count, triangles }))
}

fn placed(p: &[f32; 3]) -> bool {
    p.iter().all(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{cross, dot};

    /// A square of 120 x 120 points, 1 apart, and its triangles if it is `solid`. One point has no place
    fn sheet(solid: bool, gap: usize) -> Vec<u8> {
        const N: u32 = 120;
        let mut out = format!("ply\nformat binary_little_endian 1.0\nelement vertex {}\n", N * N).into_bytes();
        for name in ["x", "y", "z", "nx", "ny", "nz"] {
            out.extend(format!("property float {name}\n").bytes());
        }
        if solid {
            out.extend(format!("element face {}\nproperty list uchar uint vertex_indices\n", 2 * (N - 1) * (N - 1)).bytes());
        }
        out.extend(b"end_header\n");
        for i in 0..N * N {
            let x = if i as usize == gap { f32::NAN } else { (i % N) as f32 };
            out.extend([x, (i / N) as f32, 0., 0., 0., 1.].iter().flat_map(|v| v.to_le_bytes()));
        }
        for i in (0..(N - 1) * N).filter(|i| solid && i % N < N - 1) {
            for corners in [[i, i + 1, i + N], [i + 1, i + N + 1, i + N]] {
                out.push(3);
                out.extend(corners.iter().flat_map(|v| v.to_le_bytes()));
            }
        }
        out
    }

    fn read(name: &str, data: &[u8], limits: &Limits) -> Result<Option<Thin>> {
        let path = std::env::temp_dir().join(format!("nutfinder-test-{}-{name}.ply", std::process::id()));
        std::fs::write(&path, data).unwrap();
        let found = thin(&path, limits);
        std::fs::remove_file(path).unwrap();
        found
    }

    const SMALL: Limits = Limits { most: 5000, cloud: 1000, mesh: 1000 };

    #[test]
    fn large_scans_are_thinned() {
        for (name, solid) in [("mesh", true), ("cloud", false)] {
            assert!(read(name, &sheet(solid, usize::MAX), &LIMITS).unwrap().is_none());
            let found = read(name, &sheet(solid, usize::MAX), &SMALL).unwrap().unwrap();
            let shape = &found.shape;
            assert!((500..1500).contains(&shape.points.len()));
            assert_eq!((found.points, found.size), (14_400, [119., 119., 0.]));
            assert!(shape.normals.iter().all(|n| *n == [0., 0., 1.]));
            assert_eq!(found.triangles, if solid { 28_322 } else { 0 });
            assert_eq!(shape.triangles.is_empty(), !solid);
            let areas: Vec<f64> = shape.triangles.iter().map(|t| {
                let [a, b, c] = t.map(|i| shape.points[i as usize]);
                dot(&cross(&minus(&b, &a), &minus(&c, &a)), &[0., 0., 0.5])
            }).collect();
            assert!(areas.len() < 3200 && areas.iter().all(|a| *a >= -1e-3)); // no triangle was turned over
            let whole = areas.iter().sum::<f64>() / 119.0 / 119.0;
            assert!(!solid || (whole - 1.0).abs() < 0.06, "{whole}"); // no holes and nothing twice
        }
    }

    #[test]
    fn points_without_a_place_are_left_out() {
        for solid in [true, false] {
            let found = read(&format!("gap-{solid}"), &sheet(solid, 125), &SMALL).unwrap().unwrap();
            assert_eq!(found.size, [119., 119., 0.]);
            assert!(found.shape.points.iter().flatten().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn a_file_that_is_cut_off_is_an_error() {
        let data = sheet(true, usize::MAX);
        assert!(read("cut", &data[..data.len() - 5], &SMALL).is_err_and(|e| e.contains("incomplete")));
    }
}
