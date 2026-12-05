//! Measurements on the anchors of SolidCraft cable and hose routes. The engine places the
//! anchors and checks against parts; this crate computes only on the placed points.

use std::f64::consts::PI;

use cad_values::Vec3;
use solidcraft_math::Vec3Geom;

/// A cable's maximum change of direction at an intermediate anchor, and the size of a bend
/// there if a radius was given.
pub struct Turn {
    pub anchor: usize,
    pub max_deg: f64,
    pub at_sample: usize,
    pub radius_mm: Option<f64>,
    pub arc_mm: Option<f64>,
    pub bulge_mm: Option<f64>,
}

/// The deepest circular arc whose chord is a span and whose length includes all the spare cable.
pub struct SlackLoop {
    pub span: usize,
    pub at_sample: usize,
    pub depth_mm: f64,
}

/// Route measurements across the sampled poses, in millimetres and degrees.
pub struct Measurements {
    pub lengths_mm: Vec<f64>,
    pub min_mm: f64,
    pub max_mm: f64,
    pub swing_mm: f64,
    pub longest_sample: usize,
    pub shortest_sample: usize,
    pub turns: Vec<Turn>,
    pub excess_mm: Option<Vec<f64>>,
    pub slack_loop: Option<SlackLoop>,
}

/// Measure sampled poses in order, with the same anchors in each pose. `radii` gives one
/// optional bend radius per anchor. Returns `None` for no poses, fewer than two anchors, or a
/// pose with the wrong anchor count. The caller validates the radii and optional cut length.
pub fn measure(poses: &[Vec<Vec3>], radii: &[Option<f64>], cut_length: Option<f64>) -> Option<Measurements> {
    let anchors = radii.len();
    if poses.is_empty() || anchors < 2 || poses.iter().any(|pose| pose.len() != anchors) {
        return None;
    }
    let mut lengths = Vec::with_capacity(poses.len());
    let mut excess = cut_length.map(|_| Vec::with_capacity(poses.len()));
    let mut deepest: Option<SlackLoop> = None;
    let mut turns = vec![(f64::NEG_INFINITY, 0); anchors - 2];
    let mut spans = Vec::with_capacity(anchors - 1);
    for (sample, pose) in poses.iter().enumerate() {
        spans.clear();
        spans.extend(pose.windows(2).map(|pair| {
            let leg = pair[1] - pair[0];
            (leg, leg.len())
        }));
        let length: f64 = spans.iter().map(|&(_, length)| length).sum();
        lengths.push(length);
        for ((max_turn, at), pair) in turns.iter_mut().zip(spans.windows(2)) {
            let [(a, l1), (b, l2)] = [pair[0], pair[1]];
            // A turn is the change of travel direction. Treat an unreadable direction at
            // coincident anchors as the worst case, a fold back.
            let turn = if l1 < 1e-9 || l2 < 1e-9 { PI } else { (a.dot(b) / (l1 * l2)).clamp(-1.0, 1.0).acos() };
            if turn > *max_turn {
                *max_turn = turn;
                *at = sample;
            }
        }
        if let (Some(cut), Some(excess)) = (cut_length, &mut excess) {
            let spare = cut - length;
            excess.push(spare);
            if spare > 0.0 {
                for (span, &(_, d)) in spans.iter().enumerate() {
                    let depth = loop_depth(d, d + spare);
                    if deepest.as_ref().is_none_or(|best| depth > best.depth_mm) {
                        deepest = Some(SlackLoop { span, at_sample: sample, depth_mm: depth });
                    }
                }
            }
        }
    }
    let min = lengths.iter().copied().fold(f64::INFINITY, f64::min);
    let max = lengths.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let longest_sample = lengths.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?.0;
    let shortest_sample = lengths.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1))?.0;
    let turns = turns
        .into_iter()
        .zip(radii.iter().copied().skip(1))
        .enumerate()
        .map(|(i, ((turn, at_sample), radius_mm))| Turn {
            anchor: i + 1,
            max_deg: turn.to_degrees(),
            at_sample,
            radius_mm,
            arc_mm: radius_mm.map(|r| r * turn),
            bulge_mm: radius_mm.map(|r| r * (1.0 - (turn / 2.0).cos())),
        })
        .collect();
    Some(Measurements {
        lengths_mm: lengths,
        min_mm: min,
        max_mm: max,
        swing_mm: max - min,
        longest_sample,
        shortest_sample,
        turns,
        excess_mm: excess,
        slack_loop: deepest,
    })
}

/// The depth of a circular arc with chord `d` and arc length `length`. With a vanishing chord
/// the arc tends to a circle, and its depth tends to the diameter.
fn loop_depth(d: f64, length: f64) -> f64 {
    if d < 1e-9 || length / d > 1e9 {
        return length / PI;
    }
    // theta / sin(theta) grows from 1 to infinity on (0, pi): bisect it to length / d.
    let want = length / d;
    let (mut lo, mut hi) = (1e-9, PI - 1e-9);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if mid / mid.sin() < want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let theta = 0.5 * (lo + hi);
    (d / (2.0 * theta.sin())) * (1.0 - theta.cos())
}

/// The radial shortfall of an inscribed cross-section polygon with `sides >= 3`.
pub fn tube_chord_error(radius: f64, sides: usize) -> f64 {
    radius * (1.0 - (PI / sides as f64).cos())
}

/// The tube of `radius` around `route`, with `sides` to its cross-section polygon, as triangle
/// buffers in the route's coordinates: a prism along each span, with caps over the anchors.
/// The polygon sits inside the round surface by its chord, `radius * (1 - cos(pi / sides))`,
/// which a caller measuring distances takes off again; a bend's outside is chorded across,
/// short of a round cable's reach at the bend. Winding is not read: distance queries do not
/// see it. A span of no length adds nothing; the caps of its neighbours cover the anchor.
///
/// # Errors
///
/// A message for a `radius` that is not finite and above 0, or `sides` outside 3…256.
pub fn tube(route: &[Vec3], radius: f64, sides: usize) -> Result<(Vec<Vec3>, Vec<[u32; 3]>), String> {
    if !radius.is_finite() || radius <= 0.0 {
        return Err(format!("route tube: radius {radius}"));
    }
    if !(3..=256).contains(&sides) {
        return Err(format!("route tube: {sides} sides"));
    }
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for pair in route.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let along = b - a;
        let span = along.len();
        if span < 1e-9 {
            continue;
        }
        let axis = along / span;
        // Any direction across the axis completes its frame.
        let across = if axis.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
        let side = axis.cross(across);
        let width = side.len();
        if width < 1e-9 {
            continue;
        }
        let u = side / width;
        let v = axis.cross(u);
        let ring = |centre: Vec3, positions: &mut Vec<Vec3>| {
            for k in 0..sides {
                let angle = 2.0 * PI * k as f64 / sides as f64;
                let (c, s) = (radius * angle.cos(), radius * angle.sin());
                positions.push(centre + u * c + v * s);
            }
        };
        let base = positions.len() as u32;
        ring(a, &mut positions);
        ring(b, &mut positions);
        for k in 0..sides {
            let next = (k + 1) % sides;
            let (ra, rb) = (base + k as u32, base + sides as u32 + k as u32);
            let (na, nb) = (base + next as u32, base + sides as u32 + next as u32);
            triangles.push([ra, rb, nb]);
            triangles.push([ra, nb, na]);
        }
        positions.push(a);
        let cap = positions.len() as u32 - 1;
        for k in 0..sides {
            triangles.push([cap, base + k as u32, base + ((k + 1) % sides) as u32]);
        }
        positions.push(b);
        let cap = positions.len() as u32 - 1;
        for k in 0..sides {
            triangles.push([cap, base + sides as u32 + ((k + 1) % sides) as u32, base + sides as u32 + k as u32]);
        }
    }
    Ok((positions, triangles))
}

#[cfg(test)]
mod tests {
    use super::{PI, Vec3, measure, tube};
    use solidcraft_math::Vec3Geom;

    #[test]
    fn equal_poses_keep_the_extrema_and_slack_tie_order() {
        let poses = vec![vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 0.0)]; 2];
        // A diameter of 2 mm takes a semicircle of length pi, so cut_length = 2 + pi
        // leaves enough cable for a 1 mm deep arc on either span at either pose.
        let got = measure(&poses, &[None, Some(2.0), None], Some(2.0 + PI)).unwrap();
        assert_eq!(got.lengths_mm, [4.0, 4.0]);
        assert_eq!((got.shortest_sample, got.longest_sample), (0, 1));
        let bend = &got.turns[0];
        assert_eq!((bend.anchor, bend.at_sample, bend.max_deg), (1, 0, 90.0));
        assert!((bend.arc_mm.unwrap() - PI).abs() < 1e-12);
        assert!((bend.bulge_mm.unwrap() - (2.0 - 2.0_f64.sqrt())).abs() < 1e-12);
        let slack = got.slack_loop.unwrap();
        assert_eq!((slack.span, slack.at_sample), (0, 0));
        assert!((slack.depth_mm - 1.0).abs() < 1e-12);
    }

    /// One span of four sides: two rings and two cap centres, four side quads and two cap
    /// fans; every ring vertex sits on its end's circle.
    #[test]
    fn one_span_makes_two_rings_and_two_caps() {
        let (positions, triangles) = tube(&[Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)], 2.0, 4).unwrap();
        assert_eq!(positions.len(), 2 * 4 + 2);
        assert_eq!(triangles.len(), 4 * 4);
        for v in &positions[..4] {
            assert!((v.len() - 2.0).abs() < 1e-12, "{v:?}");
        }
    }

    /// A span of no length adds nothing: its neighbours' caps cover the anchor.
    #[test]
    fn a_span_of_no_length_adds_nothing() {
        let with = tube(&[Vec3::ZERO, Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)], 2.0, 8).unwrap();
        let without = tube(&[Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)], 2.0, 8).unwrap();
        assert_eq!(with.0.len(), without.0.len());
        assert_eq!(with.1.len(), without.1.len());
    }

    #[test]
    fn a_bad_radius_or_side_count_is_refused() {
        assert!(tube(&[Vec3::ZERO, Vec3::X], 0.0, 8).is_err());
        assert!(tube(&[Vec3::ZERO, Vec3::X], 2.0, 2).is_err());
    }
}
