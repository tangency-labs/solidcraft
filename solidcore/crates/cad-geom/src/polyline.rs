//! Points along a polyline by length: the point a share of the way along it, and how far along
//! it the point nearest a given one lies (a drawing leader's end on an edge, #22195). Points are
//! [`Vec3`].

use cad_values::Vec3;

use crate::affine::distance_along;
use crate::vector::length_and_unit;

/// The polyline's pieces, each from one point to the next.
fn pieces(line: &[Vec3]) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
    line.iter().copied().zip(line.iter().skip(1).copied())
}

fn is_finite(p: Vec3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

enum Segment {
    Zero,
    Finite(f64, Vec3),
    Overflow,
}

/// Segment length and unit direction, scaled so large finite segments do not overflow `l * l`.
fn segment_length_and_unit(a: Vec3, b: Vec3) -> Segment {
    let d = b - a;
    if !is_finite(d) {
        return Segment::Overflow;
    }
    match length_and_unit(d.into()) {
        Some((l, u)) if l.is_finite() => Segment::Finite(l, Vec3::from(u)),
        Some(_) => Segment::Overflow,
        None => Segment::Zero,
    }
}

fn total_length(line: &[Vec3]) -> Option<f64> {
    if !line.iter().all(|&p| is_finite(p)) {
        return None;
    }
    let mut total = 0.0;
    for (a, b) in pieces(line) {
        match segment_length_and_unit(a, b) {
            Segment::Finite(l, _) => total += l,
            Segment::Zero => {}
            Segment::Overflow => return None,
        }
    }
    (total > 0.0 && total.is_finite()).then_some(total)
}

fn scaled_dist(a: Vec3, b: Vec3) -> f64 {
    let d = b - a;
    if !is_finite(d) {
        return f64::INFINITY;
    }
    length_and_unit(d.into()).map_or(0.0, |(l, _)| l)
}

/// The point `t` of the way along polyline `line` (0 its first point, 1 its last), by length; `None`
/// for a line of no length, infinite length, or non-finite inputs.
#[must_use]
pub fn polyline_point_at(line: &[Vec3], t: f64) -> Option<Vec3> {
    if !t.is_finite() {
        return None;
    }
    let total = total_length(line)?;
    let goal = total * t.clamp(0.0, 1.0);
    let mut acc = 0.0;
    for (a, b) in pieces(line) {
        let Segment::Finite(l, _) = segment_length_and_unit(a, b) else {
            continue;
        };
        if acc + l >= goal {
            let frac = ((goal - acc) / l).clamp(0.0, 1.0);
            let p = a + (b - a) * frac;
            return is_finite(p).then_some(p);
        }
        acc += l;
    }
    line.last().copied()
}

/// How far along polyline `line` its point nearest `at` lies, as a part of its length (0 to 1);
/// `None` when the polyline has no length, infinite length, or non-finite inputs. A drawing leader
/// picked on an edge keeps this fraction so it follows the edge when the model changes.
#[must_use]
pub fn polyline_fraction_at(line: &[Vec3], at: Vec3) -> Option<f64> {
    if !is_finite(at) {
        return None;
    }
    let total = total_length(line)?;
    let (mut acc, mut best) = (0.0, None::<(f64, f64)>);
    for (a, b) in pieces(line) {
        let Segment::Finite(l, u) = segment_length_and_unit(a, b) else {
            continue;
        };
        let d = b - a;
        // Project onto the unit direction before dividing by `l` so large finite segments do not
        // overflow `l * l`.
        let raw_s = distance_along(a.into(), u.into(), at.into()) / l;
        if raw_s.is_nan() {
            acc += l;
            continue;
        }
        let s = raw_s.clamp(0.0, 1.0);
        let gap = scaled_dist(a + d * s, at);
        let frac = (acc + s * l) / total;
        if gap.is_finite() && frac.is_finite() && best.is_none_or(|(g, _)| gap < g) {
            best = Some((gap, frac));
        }
        acc += l;
    }
    best.map(|(_, f)| f.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::{polyline_fraction_at, polyline_point_at};
    use crate::vec_geom::Vec3Geom;
    use cad_values::Vec3;

    /// A drawing leader on an edge's polyline (#22195): the fraction of its length nearest a
    /// picked point, and the point a fraction along it, are each other's inverse and measure by
    /// length.
    #[test]
    fn polyline_fraction_and_point_measure_by_length() {
        let line = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(10.0, 30.0, 0.0),
        ];
        let f = polyline_fraction_at(&line, Vec3::new(12.0, 10.0, 5.0)).unwrap();
        assert!((f - 0.5).abs() < 1e-12, "{f}");
        let p = polyline_point_at(&line, f).unwrap();
        assert!(p.dist(Vec3::new(10.0, 10.0, 0.0)) < 1e-12, "{p:?}");
        assert_eq!(
            polyline_fraction_at(&line, Vec3::new(-5.0, 1.0, 0.0)),
            Some(0.0)
        );
        assert_eq!(polyline_point_at(&line, 2.0), Some(line[2]));
        let still = [Vec3::new(1.0, 1.0, 1.0); 2];
        assert_eq!(polyline_fraction_at(&still, Vec3::new(0.0, 0.0, 0.0)), None);
        assert_eq!(polyline_point_at(&still, 0.5), None);
        assert_eq!(polyline_point_at(&line, f64::NAN), None);
    }

    #[test]
    fn polyline_rejects_non_finite_queries_or_total_and_handles_large_segments() {
        let unit = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)];
        // NaN or infinite query point must return None, never Some(NaN).
        assert_eq!(
            polyline_fraction_at(&unit, Vec3::new(f64::NAN, 0.0, 0.0)),
            None
        );
        assert_eq!(
            polyline_fraction_at(&unit, Vec3::new(f64::INFINITY, 0.0, 0.0)),
            None
        );

        // Large finite segment (> 1.34e154) must not overflow l * l into Some(NaN).
        let huge_seg = [Vec3::ZERO, Vec3::new(1e200, 0.0, 0.0)];
        let f = polyline_fraction_at(&huge_seg, Vec3::new(0.5e200, 0.0, 0.0)).unwrap();
        assert!((f - 0.5).abs() < 1e-12, "{f}");
        let p = polyline_point_at(&huge_seg, 0.5).unwrap();
        assert!(
            (p.x - 0.5e200).abs() <= 1e188 && p.y == 0.0 && p.z == 0.0,
            "{p:?}"
        );

        // Infinite total length must be rejected by both functions instead of returning
        // Some(line.last()) or Some(NaN).
        let inf_line = [
            Vec3::ZERO,
            Vec3::new(f64::MAX, 0.0, 0.0),
            Vec3::new(f64::MAX, f64::MAX, 0.0),
        ];
        assert_eq!(polyline_point_at(&inf_line, 0.0), None);
        assert_eq!(polyline_point_at(&inf_line, 0.5), None);
        assert_eq!(polyline_fraction_at(&inf_line, Vec3::ZERO), None);
    }
}
