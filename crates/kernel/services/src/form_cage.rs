//! Subdivision control cages: scx-forms `cage`, and main's later cage services that scx does not
//! have. Those keep main's interface: [`bridge_rings`] answers a bridge of one row of faces, which
//! has no rings, and refuses more; [`interpolate`] refuses. [`on_one_line`] reads the given points
//! only. [`offset_aims`], [`bound_aims`] and [`offset_limit`] are main's maths
//! ([`crate::form_offset`]) on SolidCraft's vectors.

pub use crate::form_offset::OffsetRefused;
pub use scx_forms::cage::*;

use solidcraft_values::Vec3;

/// The most rows of faces a bridge may have (main's bound).
pub const MAX_BRIDGE_SEGMENTS: usize = 64;

/// A cage service scx does not have yet, in words for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CageUnported(pub &'static str);

impl std::fmt::Display for CageUnported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "not supported yet: {}", self.0)
    }
}

impl std::error::Error for CageUnported {}

/// Where interpolated points end.
#[derive(Clone, Debug, PartialEq)]
pub struct Interpolated {
    /// Each target's point and where it ends, in the order of the targets.
    pub points: Vec<(usize, Vec3)>,
    /// The largest distance left between a target and its place on the surface, in mm.
    pub deviation: f64,
}

/// Where the points named in `targets` have to be so that each one's place on the limit surface is
/// its target, by the evaluator `limits` (main's `form_cage::interpolate`, #38902). scx-forms has
/// no such solve, so it is refused by name.
///
/// # Errors
/// [`CageUnported`], always.
pub fn interpolate<F>(_points: &[Vec3], _targets: &[(usize, Vec3)], _tolerance: f64, _limits: F) -> Result<Interpolated, CageUnported>
where
    F: FnMut(&[Vec3]) -> Option<Vec<Vec3>>,
{
    Err(CageUnported("moving a Form's control points until its surface passes through where they were"))
}

/// The points between the two ends of each strand of a bridge, ring by ring (main's
/// `form_cage::bridge_rings`, #38358). A bridge of one row of faces has none; scx-forms does not
/// place the rings of more, so those are refused by name.
///
/// # Errors
/// [`CageUnported`] for more than one segment.
pub fn bridge_rings(
    _points: &[Vec3],
    _faces: &[Vec<usize>],
    _strands: &[[usize; 2]],
    segments: usize,
    _blend: f64,
) -> Result<Vec<Vec3>, CageUnported> {
    if segments == 1 { Ok(Vec::new()) } else { Err(CageUnported("a Form bridge of more than one segment. Choose one segment.")) }
}

/// Whether the corners of a face lie on one line, so that the face has no area: every corner within
/// a millionth of the face's size of the line through its two ends (the corner farthest from the
/// first in coordinate order, and the one farthest from that). Corners that coincide lie on one line
/// too, and so does a face with a corner that is not finite.
///
/// # Errors
/// None: main's signature.
pub fn on_one_line(corners: &[Vec3]) -> Result<bool, CageUnported> {
    let order = |p: &Vec3, q: &Vec3| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)).then(p.z.total_cmp(&q.z));
    let Some(low) = corners.iter().copied().min_by(order) else { return Ok(true) };
    let away = |from: Vec3, p: Vec3| [p.x - from.x, p.y - from.y, p.z - from.z];
    let side = corners.iter().flat_map(|&p| away(low, p)).fold(0.0, |most: f64, d| if d.is_finite() { most.max(d.abs()) } else { f64::INFINITY });
    if !(side.is_finite() && side > 0.0) {
        return Ok(true);
    }
    // In units of the longest side, so that no absolute length enters.
    let local = |from: Vec3, p: Vec3| away(from, p).map(|d| d / side);
    let length = |[x, y, z]: [f64; 3]| (x * x + y * y + z * z).sqrt();
    let farthest = |from: Vec3| corners.iter().copied().max_by(|&p, &q| length(local(from, p)).total_cmp(&length(local(from, q))));
    let Some(start) = farthest(low) else { return Ok(true) };
    let Some(end) = farthest(start) else { return Ok(true) };
    let along = local(start, end);
    let size = length(along);
    if size <= 0.0 {
        return Ok(true);
    }
    let [ax, ay, az] = along;
    Ok(corners.iter().all(|&p| {
        let [x, y, z] = local(start, p);
        length([ay * z - az * y, az * x - ax * z, ax * y - ay * x]) <= 1e-6 * size * size
    }))
}

fn vectors(points: &[Vec3]) -> Vec<scx_num::vector3d::Vec3> {
    points.iter().map(|p| scx_num::vector3d::Vec3::new(p.x, p.y, p.z)).collect()
}

fn from_vectors(vectors: Vec<scx_num::vector3d::Vec3>) -> Vec<Vec3> {
    vectors.into_iter().map(|v| Vec3::new(v.x, v.y, v.z)).collect()
}

/// Where Thicken aims the limit point of each of the first `count` points of a subdivided cage's
/// limit points: along the normal, or the mitre of two sides that the fully sharp edges `sharp`
/// part ([`crate::form_offset::offset_aims`]).
///
/// # Errors
/// [`OffsetRefused`]: a distance or point that is not finite, a cage past the budget, a face or
/// point without a normal.
pub fn offset_aims(points: &[Vec3], faces: &[Vec<usize>], sharp: &[[usize; 2]], count: usize, distance: f64) -> Result<Vec<Vec3>, OffsetRefused> {
    if points.len() > scx_forms::subdivision::MAX_STEP_POINTS {
        return Err(OffsetRefused("control normal budget exceeded"));
    }
    crate::form_offset::offset_aims(&vectors(points), faces, sharp, count, distance).map(from_vectors)
}

/// The aims of a sheet's controls kept within what its cage allows
/// ([`crate::form_offset::bound_aims`]).
///
/// # Errors
/// [`OffsetRefused`]: as [`offset_aims`], and an aim count other than the points'.
pub fn bound_aims(points: &[Vec3], faces: &[Vec<usize>], sharp: &[[usize; 2]], aims: &[Vec3], distance: f64) -> Result<Vec<Vec3>, OffsetRefused> {
    crate::form_offset::bound_aims(&vectors(points), faces, sharp, &vectors(aims), distance).map(from_vectors)
}

/// A sheet's controls moved so that its limit points move by `aims`; `rows` is its limit-point
/// map ([`crate::form_offset::offset_limit`]).
///
/// # Errors
/// [`OffsetRefused`]: a number that is not finite, and rows or aims that do not fit the controls.
pub fn offset_limit(points: &[Vec3], rows: &[Vec<(usize, f64)>], aims: &[Vec3], distance: f64) -> Result<Vec<Vec3>, OffsetRefused> {
    crate::form_offset::offset_limit(&vectors(points), rows, &vectors(aims), distance).map(from_vectors)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Three points of the x axis are on one line, at any size; one lifted by a thousandth of
    /// their span is not, one lifted by a ten-millionth still is.
    #[test]
    fn corners_on_one_line_are_told_at_any_size() {
        for size in [1e-6, 1.0, 1e6] {
            let at = |lift: f64| [Vec3::new(size, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.5 * size, lift * size, 0.0)];
            assert!(on_one_line(&at(0.0)).unwrap() && on_one_line(&at(1e-7)).unwrap(), "{size}");
            assert!(!on_one_line(&at(1e-3)).unwrap(), "{size}");
        }
        assert!(on_one_line(&[Vec3::new(1.0, 2.0, 3.0); 3]).unwrap());
        assert!(on_one_line(&[Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)]).unwrap());
    }

    /// One row of faces has no rings; more are refused by name.
    #[test]
    fn a_bridge_of_more_rows_is_refused_by_name() {
        assert_eq!(bridge_rings(&[], &[], &[], 1, 0.0), Ok(Vec::new()));
        assert!(bridge_rings(&[], &[], &[], 2, 0.0).unwrap_err().to_string().contains("more than one segment"));
    }
}
