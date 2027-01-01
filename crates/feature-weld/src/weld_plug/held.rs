//! Whether a part holds room of what is to fill a hole: the fill would then run through it. Read off the two bodies
//! themselves, whatever was found to stand in the hole before; where it is so, nothing is filled.

use solidcraft_kernel::{Body, BoolOp, PointClass, affine, boolean, datum, profiles, transform};

use super::standing::{inner_point, ways_out};
use super::{Result, apart, reach_of, v3};
use crate::weld_build::TOUCH;

/// Whether `part` holds room of `fill`. A film no thicker than the kernel's tolerance is a part that touches it.
pub(super) fn holds_room(fill: &Body, part: &Body, tol: f64) -> Result<bool> {
    if part.is_mesh() {
        return mesh_holds(fill, part);
    }
    let across = reach_of(fill)?;
    let film = tol * across * across;
    Ok(boolean(fill, part, BoolOp::Intersect)?.is_some_and(|held| held.volume_at(1e-9).is_none_or(|v: f64| v > film)))
}

fn inside(b: &Body, p: [f64; 3]) -> Result<bool> {
    Ok(b.classify_point(v3(p))? == PointClass::Inside)
}

/// [`holds_room`] of a mesh body, by its own triangles: a side of one runs through the fill, deeper in it than parts
/// that touch lie, or a point just in from a face of the fill is in the mesh.
fn mesh_holds(fill: &Body, mesh: &Body) -> Result<bool> {
    let Some((points, triangles)) = mesh.triangle_mesh() else { return Ok(false) };
    let bounds = fill.exact_bounds()?;
    let (lo, hi): ([f64; 3], [f64; 3]) = (bounds.min.into(), bounds.max.into());
    let walls: Vec<usize> = (0..fill.face_count()).collect();
    let deep = |p: [f64; 3]| -> Result<bool> { Ok(inside(fill, p)? && fill.closest_to_point(&walls, &[], p)?.is_none_or(|c| c.distance > TOUCH)) };

    let mut sides: Vec<[u32; 2]> = triangles.iter().flat_map(|&[a, b, c]| [[a, b], [b, c], [c, a]]).map(|[a, b]| [a.min(b), a.max(b)]).collect();
    sides.sort_unstable();
    sides.dedup();
    let corner = |i: u32| -> Option<[f64; 3]> { points.get(i as usize).map(|&p| p.into()) };
    for [i, j] in sides {
        let (Some(a), Some(b)) = (corner(i), corner(j)) else { continue };
        if (0..3).any(|k| a[k].max(b[k]) <= lo[k] || a[k].min(b[k]) >= hi[k]) {
            continue;
        }
        let Some(way) = affine::directed_unit(affine::parallelogram_point(b, a, [0.0; 3], -1.0, 0.0)) else { continue };
        let long = affine::distance_along(a, way, b);
        // the stretches of the side between the fill's faces, each in the fill or out of it
        let mut stops: Vec<f64> = vec![0.0];
        stops.extend(fill.face_hits_by_ray(a, way)?.iter().map(|hit| hit.distance).filter(|d| *d < long));
        stops.push(long);
        for (from, to) in stops.iter().zip(stops.iter().skip(1)) {
            if deep(affine::parallelogram_point(a, way, [0.0; 3], f64::midpoint(*from, *to), 0.0))? {
                return Ok(true);
            }
        }
    }
    for &f in &walls {
        let Some(on) = inner_point(fill, f) else { continue };
        let Some(out) = fill.face_normal_at(f, v3(on))? else { continue };
        let p = affine::parallelogram_point(on, out.into(), [0.0; 3], -2.0 * TOUCH, 0.0);
        if deep(p)? && inside(mesh, p)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the part `floor` under a hole reaches up into `fill`, which stands on it along `up`: beside an edge of it, a
/// little over or under that, is a point of both. An edge that only lies against the fill, a tube's seam under a
/// sleeve's hole, has none. Read so, as the two share the face the fill stands on. A round part of it with no edge near,
/// a dome, by what it holds of the fill moved up a little.
pub(super) fn floor_reaches(fill: &Body, floor: &Body, up: [f64; 3]) -> Result<bool> {
    let bounds = fill.exact_bounds()?;
    let (lo, hi): ([f64; 3], [f64; 3]) = (bounds.min.into(), bounds.max.into());
    let beside = 3.0 * TOUCH;
    let ways = ways_out(up)?;
    for (edge, (_, points)) in floor.edge_faces_and_points().iter().enumerate() {
        // (by its points first: most edges of the part lie elsewhere)
        let points: Vec<[f64; 3]> = points.iter().map(|&p| p.into()).collect();
        if (0..3).any(|k| points.iter().all(|p| p[k] <= lo[k] - beside) || points.iter().all(|p| p[k] >= hi[k] + beside)) {
            continue;
        }
        for k in 0..=8 {
            let on: [f64; 3] = datum::point_along_edge(floor, edge, f64::from(k) / 8.0)?.0.into();
            for step in [2.0 * TOUCH, -2.0 * TOUCH] {
                for &way in &ways {
                    let p = affine::parallelogram_point(on, up, way, step, TOUCH);
                    if (0..3).all(|k| p[k] > lo[k] && p[k] < hi[k]) && inside(fill, p)? && inside(floor, p)? {
                        return Ok(true);
                    }
                }
            }
        }
    }
    if (0..floor.face_count()).all(|f| floor.planar_face(f).is_some()) {
        return Ok(false);
    }
    // (moved up off the face the two share)
    let off = affine::parallelogram_point([0.0; 3], up, [0.0; 3], 2.0 * TOUCH, 0.0);
    let lifted = transform(fill, v3(off), v3([0.0; 3]), v3(up), 0.0)?;
    Ok(!apart(&lifted, floor)? && holds_room(&lifted, floor, profiles::zone_tolerance()?)?)
}
