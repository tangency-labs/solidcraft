//! Points along a polyline by length: the point a share of the way along it, and how far along
//! it the point nearest a given one lies (a drawing leader's end on an edge, #22195). Points are
//! [`Vec3`].

use cad_values::Vec3;

use crate::affine::distance_along;
use crate::vec_geom::Vec3Geom;

/// The polyline's pieces, each from one point to the next.
fn pieces(line: &[Vec3]) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
    line.iter().copied().zip(line.iter().skip(1).copied())
}

/// The point `t` of the way along polyline `line` (0 its first point, 1 its last), by length; `None`
/// for a line of no length.
#[must_use]
pub fn polyline_point_at(line: &[Vec3], t: f64) -> Option<Vec3> {
    let total: f64 = pieces(line).map(|(a, b)| a.dist(b)).sum();
    if !(total > 0.0 && t.is_finite()) {
        return None;
    }
    let goal = total * t.clamp(0.0, 1.0);
    let mut acc = 0.0;
    for (a, b) in pieces(line) {
        let l = a.dist(b);
        if l > 0.0 && acc + l >= goal {
            return Some(a + (b - a) * ((goal - acc) / l));
        }
        acc += l;
    }
    line.last().copied()
}

/// How far along polyline `line` its point nearest `at` lies, as a part of its length (0 to 1);
/// `None` when the polyline has no length. A drawing leader picked on an edge keeps this fraction
/// so it follows the edge when the model changes.
#[must_use]
pub fn polyline_fraction_at(line: &[Vec3], at: Vec3) -> Option<f64> {
    let total: f64 = pieces(line).map(|(a, b)| a.dist(b)).sum();
    if total.is_nan() || total <= 0.0 {
        return None;
    }
    let (mut acc, mut best) = (0.0, None::<(f64, f64)>);
    for (a, b) in pieces(line) {
        let d = b - a;
        let l = a.dist(b);
        if l > 0.0 {
            // How far along the segment the pick's foot is.
            let s = (distance_along(a.into(), d.into(), at.into()) / (l * l)).clamp(0.0, 1.0);
            let gap = (a + d * s).dist(at);
            if best.is_none_or(|(g, _)| gap < g) {
                best = Some((gap, (acc + s * l) / total));
            }
        }
        acc += l;
    }
    best.map(|(_, f)| f.clamp(0.0, 1.0))
}

/// Whether a rail that ends at `last` can level off to the end of a path (at `end`, heading
/// `t_end`) after leaving it at `p` (heading `t`): the rail's end lies ahead of `p`, not past the
/// path's end plane, and closer to that plane than to the path beside it. `None` when `t_end` has
/// no direction.
pub fn rail_end_levels(last: Vec3, p: Vec3, t: Vec3, end: Vec3, t_end: Vec3) -> Option<bool> {
    let t_end = t_end.normalized()?;
    let short = (end - last).dot(t_end);
    let off = last - end;
    let beside = off.dot(off) - short * short;
    // NaN keeps the comparisons' original reading: an unknown heading or distance does not
    // refuse on its own, an unknown `short` does.
    let ahead = (last - p).dot(t);
    let near = 3.0 * short * short;
    let ahead_ok = ahead.is_nan() || ahead >= 0.0;
    let near_ok = near.is_nan() || beside.is_nan() || near <= beside;
    Some(ahead_ok && short >= 0.0 && near_ok)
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
}

#[cfg(test)]
mod rail_end_tests {
    use super::rail_end_levels;
    use cad_values::Vec3;

    /// A guide rail that stops short of a straight path's end (#34925) levels off when its end
    /// lies ahead, before the end plane and near it; not when behind, past it or far beside it.
    #[test]
    fn rail_end_levels_near_the_end_plane() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let (o, end) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
        assert_eq!(
            rail_end_levels(Vec3::new(9.5, 5.0, 0.0), o, x, end, x),
            Some(true)
        );
        assert_eq!(
            rail_end_levels(Vec3::new(-1.0, 5.0, 0.0), o, x, end, x),
            Some(false)
        );
        assert_eq!(
            rail_end_levels(Vec3::new(11.0, 5.0, 0.0), o, x, end, x),
            Some(false)
        );
        assert_eq!(
            rail_end_levels(Vec3::new(2.0, 1.0, 0.0), o, x, end, x),
            Some(false)
        );
        assert_eq!(
            rail_end_levels(Vec3::new(9.5, 5.0, 0.0), o, x, end, o),
            None
        );
    }
}
