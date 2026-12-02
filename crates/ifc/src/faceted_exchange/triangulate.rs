use super::geometry::{relative, signed_area};
use super::math::Vec3Math;
use super::mesh::Refusal;
use solidcraft_kernel::api::Vec3;
use std::collections::HashMap;

type P2 = [f64; 2];
type P3 = [f64; 3];

fn face_normal(outer: &[P3]) -> Option<P3> {
    let origin = outer.first().copied().unwrap_or([0.; 3]);
    let mut normal = [0.0f64; 3];
    for (p, q) in outer.iter().zip(outer.iter().cycle().skip(1)) {
        let (p, q) = (relative(*p, origin), relative(*q, origin));
        normal[0] += (p[1] - q[1]) * (p[2] + q[2]);
        normal[1] += (p[2] - q[2]) * (p[0] + q[0]);
        normal[2] += (p[0] - q[0]) * (p[1] + q[1]);
    }
    let len = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
    (len.is_finite() && len >= 1e-12).then(|| normal.map(|c| c / len))
}

/// Correct a marked outer bound that is smaller than another ring, only when constrained
/// triangulation proves that the larger ring encloses all the others as separate holes.
/// The rings must be planar within `precision`; ambiguous or crossing bounds are refused.
pub fn repair_outer_bound(outer: &mut Vec<P3>, holes: &mut [Vec<P3>], precision: f64) -> Result<bool, Refusal> {
    if !precision.is_finite() || precision <= 0. {
        return Err(Refusal::Invalid);
    }
    if holes.is_empty() {
        return Ok(false);
    }
    let normal = face_normal(outer).ok_or(Refusal::Invalid)?;
    let origin = outer.first().copied().ok_or(Refusal::Invalid)?;
    let axis = normal.iter().enumerate().max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs())).map(|(i, _)| i).ok_or(Refusal::Invalid)?;
    let project = |point: &P3| {
        let [x, y, z] = relative(*point, origin);
        match axis {
            0 => [y, z],
            1 => [z, x],
            _ => [x, y],
        }
    };
    let rings: Vec<Vec<P2>> =
        std::iter::once(outer.as_slice()).chain(holes.iter().map(Vec::as_slice)).map(|ring| ring.iter().map(project).collect()).collect();
    let areas: Vec<f64> = rings.iter().map(|ring| signed_area(ring)).collect();
    if areas.iter().any(|area| !area.is_finite()) {
        return Err(Refusal::Invalid);
    }
    let (outer_area, hole_areas) = areas.split_first().ok_or(Refusal::Invalid)?;
    let Some((replacement, _)) =
        hole_areas.iter().enumerate().filter(|(_, area)| area.abs() > outer_area.abs()).max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
    else {
        return Ok(false);
    };
    let normal = Vec3::from(normal);
    if outer
        .iter()
        .chain(holes.iter().flatten())
        .any(|point| !point.iter().all(|x| x.is_finite()) || Vec3::from(relative(*point, origin)).dot(normal).abs() > precision)
    {
        return Err(Refusal::Invalid);
    }
    let mut points = Vec::new();
    let mut loops = Vec::new();
    for ring in &rings {
        let start = points.len();
        points.extend_from_slice(ring);
        loops.push(start..points.len());
    }
    let triangles = solidcraft_mesh_fit::mesh_reconstruction::cap::triangulate(&points, &loops).ok_or(Refusal::Invalid)?;
    let mut edges = HashMap::<(u32, u32), i32>::new();
    for [a, b, c] in triangles {
        for (a, b) in [(a, b), (b, c), (c, a)] {
            *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    for (i, (ring, area)) in loops.iter().zip(areas).enumerate() {
        if area == 0. {
            return Err(Refusal::Invalid);
        }
        let winding = if area > 0. { 1 } else { -1 };
        let expected = if i == replacement + 1 { winding } else { -winding };
        for (a, b) in ring.clone().zip(ring.clone().cycle().skip(1)) {
            let a = u32::try_from(a).map_err(|_| Refusal::Limit)?;
            let b = u32::try_from(b).map_err(|_| Refusal::Limit)?;
            let net = edges.get(&(a.min(b), a.max(b))).copied().unwrap_or(0);
            if net * (if a < b { 1 } else { -1 }) != expected {
                return Err(Refusal::Invalid);
            }
        }
    }
    std::mem::swap(outer, holes.get_mut(replacement).ok_or(Refusal::Invalid)?);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mislabeled_outer_bound_is_repaired_without_changing_its_points() {
        for (offset, tilted) in [(0., false), (100_000_000., false), (0., true)] {
            let at = |x, y| {
                if tilted { [x, 0.6 * y, 0.8 * y] } else { [offset + x, offset + y, 0.] }
            };
            let actual_outer = vec![at(0., 0.), at(10., 0.), at(10., 10.), at(0., 10.)];
            let first_hole = vec![at(2., 2.), at(4., 2.), at(4., 4.), at(2., 4.)];
            let mut outer = first_hole.clone();
            let mut holes = [actual_outer.clone(), vec![at(6., 6.), at(7., 6.), at(7., 7.), at(6., 7.)]];
            assert_eq!(repair_outer_bound(&mut outer, &mut holes, 1e-4), Ok(true));
            assert_eq!(outer, actual_outer);
            assert_eq!(holes[0], first_hole);
            let (points, triangles) = crate::geometry::triangulate_face(&outer, &holes);
            let area = crate::geometry::Mesh::new(points, triangles).area_mm2();
            assert!((area - 95.).abs() < 1e-6, "{area}");
            assert_eq!(repair_outer_bound(&mut outer, &mut holes, 1e-4), Ok(false));
        }
    }

    #[test]
    fn a_larger_bound_is_not_enough_to_reinterpret_a_face() {
        let square = |x, y, z, side| vec![[x, y, z], [x + side, y, z], [x + side, y + side, z], [x, y + side, z]];
        let enclosing = square(0., 0., 0., 10.);
        for (mut outer, mut holes) in [
            (square(20., 2., 0., 2.), vec![enclosing.clone()]),
            (square(-1., 2., 0., 2.), vec![enclosing.clone()]),
            (square(0., 2., 0., 2.), vec![enclosing.clone()]),
            (square(2., 2., 0., 2.), vec![enclosing.clone(), square(20., 2., 0., 1.)]),
            (square(2., 2., 1., 2.), vec![enclosing]),
        ] {
            let before = (outer.clone(), holes.clone());
            assert_eq!(repair_outer_bound(&mut outer, &mut holes, 1e-4), Err(Refusal::Invalid));
            assert_eq!((outer, holes), before);
        }
    }
}
