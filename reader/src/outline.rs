//! The outermost points of a model. With them the app knows, before the 3D view is loaded, where the part will be in it.

use crate::scene::{bounds, dot, minus, Point, Shape};

/// Directions in which the outermost point is looked for
const DIRECTIONS: usize = 394;
/// Points that are looked at together. Most groups are left out, because their box says that no point of it is outermost
const GROUP: usize = 64;
/// The number for a distance of half the diagonal of the box around the model
const MOST: f64 = 32767.0;

/// Evenly around, and along the axes, so that the sides of the box are exact
fn directions() -> impl Iterator<Item = Point> {
    let axes = [[1., 0., 0.], [-1., 0., 0.], [0., 1., 0.], [0., -1., 0.], [0., 0., 1.], [0., 0., -1.]];
    axes.into_iter().chain((0..DIRECTIONS).map(|i| {
        let z = 1.0 - (2 * i + 1) as f64 / DIRECTIONS as f64;
        let (across, angle) = ((1.0 - z * z).sqrt(), i as f64 * 2.399_963);
        [across * angle.cos(), across * angle.sin(), z]
    }))
}

/// x, y and z of each point, seen from the middle of the box around the model
pub fn points(parts: &[Shape]) -> Vec<i16> {
    let (low, high) = bounds(parts);
    let across = minus(&high, &low);
    let half = dot(&across, &across).sqrt() / 2.0;
    if !(half > 0.0 && half.is_finite()) {
        return Vec::new();
    }
    let groups: Vec<(&[Point], Point, Point)> = parts.iter().flat_map(|p| p.points.chunks(GROUP)).map(|group| {
        let (mut low, mut high) = (group[0], group[0]);
        for p in group {
            for i in 0..3 {
                low[i] = low[i].min(p[i]);
                high[i] = high[i].max(p[i]);
            }
        }
        (group, std::array::from_fn(|i| (low[i] + high[i]) / 2.0), std::array::from_fn(|i| (high[i] - low[i]) / 2.0))
    }).collect();
    let mut found: Vec<Point> = Vec::new();
    for way in directions() {
        // One of the points found so far is nearly outermost here too, which leaves few groups to look at
        let (mut most, mut best) = (found.iter().map(|p| dot(p, &way)).fold(f64::NEG_INFINITY, f64::max), None);
        for (group, middle, side) in &groups {
            if dot(middle, &way) + dot(side, &way.map(f64::abs)) <= most {
                continue;
            }
            for p in *group {
                let far = dot(p, &way);
                if far > most {
                    (most, best) = (far, Some(*p));
                }
            }
        }
        if let Some(best) = best {
            found.push(best);
        }
    }
    let middle: Point = std::array::from_fn(|i| (low[i] + high[i]) / 2.0);
    found.iter().flat_map(|p| minus(p, &middle).map(|v| (v / half * MOST).round() as i16)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_has_eight_points_whatever_is_inside() {
        let corner = |n: usize| std::array::from_fn(|i| [100.0, 130.0 + 10.0 * i as f64][n >> i & 1]);
        let inside = (0..5000).map(|i| std::array::from_fn(|k| 101.0 + ((i * (k + 3)) % 29) as f64));
        let shape = Shape { points: inside.chain((0..8).map(corner)).collect(), ..Shape::default() };
        let found = points(&[shape]);
        assert_eq!(found.len(), 8 * 3);
        let length = (30f64 * 30.0 + 40.0 * 40.0 + 50.0 * 50.0).sqrt();
        for p in found.as_chunks::<3>().0 {
            let size = p.map(|v| (f64::from(v).abs() / MOST * length).round());
            assert_eq!(size, [30.0, 40.0, 50.0]);
        }
    }

    #[test]
    fn a_ball_keeps_a_few_hundred_and_a_single_point_none() {
        let ball: Vec<Point> = (0..200_000).map(|i| {
            let z = 1.0 - (2 * i + 1) as f64 / 200_000.0;
            let (r, a) = ((1.0 - z * z).sqrt(), i as f64 * 2.399_963);
            [r * a.cos(), r * a.sin(), z]
        }).collect();
        let found = points(&[Shape { points: ball, ..Shape::default() }]);
        assert!((300..=400).contains(&(found.len() / 3)), "{}", found.len() / 3);
        assert!(points(&[Shape { points: vec![[1.0; 3]], ..Shape::default() }]).is_empty());
        assert!(points(&[]).is_empty());
    }
}
