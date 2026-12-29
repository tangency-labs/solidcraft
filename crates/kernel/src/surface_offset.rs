//! Offset surfaces (Surface › Offset): faces of a body copied out at a signed distance along
//! their normals, as a new surface body. Each face goes onto its surface's exact
//! offset, the face on its own; the offsets are then stitched where they
//! meet within the tolerance, so neighbouring faces moved to the same place along their shared
//! edge (meeting smoothly) keep sharing it. Across a sharp edge, faces moved with
//! [`OffsetCorners::Extended`] are to stay joined, each extended until the offsets meet or
//! trimmed where they cross (tangency-labs/solidcraft#32027); scx has no joined sheet offset yet,
//! so where such an edge would come apart the offset is refused as unported
//! ([`crate::surfaces::offset_faces_joined`]). With [`OffsetCorners::Apart`] ([`offset_surface`])
//! they come apart. Faces that
//! close up make a solid. An offset scx cannot make (one that would fold a face over) is its
//! error, never a fitted surface.

use std::collections::BTreeSet;

use solidcraft_values::Vec3;

use crate::body::Body;
use crate::history::FaceOrigin;
use crate::surfaces::use_faces;
use crate::{KernelError, OffsetCorners, OffsetKeptApart, OffsetsCross, Result};

/// The picked faces of `body` (indices in its face order) offset by `distance` along their
/// outward normals (negative: against them) into one surface body, each on its own: across a
/// sharp edge they come apart ([`OffsetCorners::Apart`]). `tolerance`: how far apart two
/// offsets' edges may be and still be one edge. A distance of zero copies the faces. The
/// history is over `[body]`: each face is the offset of the one it came from.
pub fn offset_surface(body: &Body, faces: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    let picked = picked(body, faces, distance, tolerance)?;
    crate::surfaces::offset_faces(body, &picked, distance, tolerance)
}

/// [`offset_surface`] with the picked faces' sharp edges as `corners` says: kept, each face
/// extended or trimmed to meet its neighbour ([`OffsetCorners::Extended`]), or opened, each face
/// on its own ([`OffsetCorners::Apart`], [`offset_surface`] itself). With the body, the faces
/// extended corners could not join and moved apart instead, each said by an
/// [`OffsetKeptApart`] (none for [`OffsetCorners::Apart`]).
pub fn offset_surface_with(
    body: &Body,
    faces: &[usize],
    distance: f64,
    tolerance: f64,
    corners: OffsetCorners,
) -> Result<(Body, Vec<OffsetKeptApart>)> {
    let picked = picked(body, faces, distance, tolerance)?;
    match corners {
        OffsetCorners::Apart => Ok((crate::surfaces::offset_faces(body, &picked, distance, tolerance)?, Vec::new())),
        OffsetCorners::Extended => crate::surfaces::offset_faces_joined(body, &picked, distance, tolerance),
    }
}

/// The most pairs of faces [`offsets_that_cross`] intersects. Only pairs that share no corner and
/// whose boxes meet count: an ordinary offset has none or a few.
const MAX_CROSSING_PAIRS: usize = 64;

/// Two faces of `body` whose offsets in `moved` ([`offset_surface_with`]'s result over `body`)
/// cross each other (#40106). Neighbours are joined where their offsets meet, but nothing trims
/// two faces that share no corner, so a sheet moved too far passes through itself.
///
/// Faces that share a corner of `body` (neighbours across an edge among them) are not compared:
/// the offset joins them, or says it moved them apart, and their offsets may meet at that corner.
/// Nor is a crossing past the first [`MAX_CROSSING_PAIRS`] pairs whose boxes meet found, nor one
/// scx leaves undecided. Offsets that only touch do not cross. `moved` is only read.
///
/// # Errors
/// `moved` has no history over `body`, or is a mesh body; the comparison ran out of its work; a stop.
pub fn offsets_that_cross(body: &Body, moved: &Body) -> Result<Option<OffsetsCross>> {
    let what = "crossing offsets";
    let unknown = || KernelError::Failed(format!("{what}: the offset does not say which face each of its faces came from"));
    let history = moved.history().ok_or_else(unknown)?;
    let sources = history
        .faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [FaceOrigin::Face { operand: 0, face } | FaceOrigin::Offset { operand: 0, face }] => Ok(*face),
            _ => Err(unknown()),
        })
        .collect::<Result<Vec<usize>>>()?;
    // the corners of each face of `body`: its edges' ends
    let topology = body.topology();
    let mut corners: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); body.face_count()];
    for (e, ends) in (0..body.edge_count()).filter_map(|e| Some((e, topology.edge_vertices(e)?))) {
        for face in use_faces(body, e) {
            if let Some(own) = corners.get_mut(face) {
                own.extend(ends);
            }
        }
    }
    let apart = |i: usize, j: usize| {
        let of = |k: usize| sources.get(k).and_then(|f| corners.get(*f));
        of(i).zip(of(j)).is_some_and(|(a, b)| a.is_disjoint(b))
    };
    let boxes = moved.face_boxes();
    let reach = moved.tolerance();
    let meet = |i: usize, j: usize| {
        let Some((a, b)) = boxes.as_ref().and_then(|x| x.get(i).zip(x.get(j))) else { return true };
        let within = |lo: f64, hi: f64| lo <= hi + reach;
        within(a.min.x, b.max.x)
            && within(b.min.x, a.max.x)
            && within(a.min.y, b.max.y)
            && within(b.min.y, a.max.y)
            && within(a.min.z, b.max.z)
            && within(b.min.z, a.max.z)
    };
    let brep = moved.scx()?;
    let mut pairs = Vec::new();
    for (i, j) in (0..sources.len()).flat_map(|i| (i + 1..sources.len()).map(move |j| (i, j))) {
        if pairs.len() == MAX_CROSSING_PAIRS {
            break;
        }
        if apart(i, j) && meet(i, j) {
            pairs.push((moved.face_id(i)?, moved.face_id(j)?));
        }
    }
    if pairs.is_empty() {
        return Ok(None);
    }
    let (mut budget, stop) = crate::body::work();
    let (found, _) = match scx_check::faces_cross_pairs(brep, &pairs, &mut budget, &stop) {
        Ok(found) => found,
        Err(scx_check::CheckError::Cancelled) => return Err(KernelError::Stopped(format!("{what}: cancelled"))),
        Err(e) => return Err(KernelError::Failed(format!("{what}: {}", e.name()))),
    };
    for finding in &found {
        let scx_check::Finding::FacesCross { a, b, witness, .. } = finding else { continue };
        let source = |f| moved.face_index(f).and_then(|i| sources.get(i).copied()).ok_or_else(unknown);
        let (a, b) = (source(*a)?, source(*b)?);
        return Ok(Some(OffsetsCross { faces: [a.min(b), a.max(b)], at: Vec3::new(witness.x, witness.y, witness.z) }));
    }
    Ok(None)
}

/// The faces `faces` of `body` each once, in the order given, with the distance and tolerance
/// checked: [`offset_surface`]'s arguments.
fn picked(body: &Body, faces: &[usize], distance: f64, tolerance: f64) -> Result<Vec<usize>> {
    body.require_brep("offset")?;
    if !(distance.is_finite() && distance.abs() < 1e6) {
        return Err(KernelError::Invalid("the offset distance must be finite".into()));
    }
    if !(tolerance.is_finite() && (1e-6..=10.0).contains(&tolerance)) {
        return Err(KernelError::Invalid("the offset tolerance must be 0.000001…10 mm".into()));
    }
    let count = body.face_count();
    let mut picked: Vec<usize> = Vec::new();
    for &i in faces {
        if i >= count {
            return Err(KernelError::Invalid("no such face".into()));
        }
        if !picked.contains(&i) {
            picked.push(i);
        }
    }
    if picked.is_empty() {
        return Err(KernelError::Invalid("pick the faces to offset".into()));
    }
    Ok(picked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{box_solid, cylinder, measure, sphere};
    use solidcraft_math::det::DetMath;

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }
    fn face_at(b: &Body, p: Vec3) -> usize {
        crate::surfaces::nearest_face(b, p).unwrap()
    }
    fn edges(b: &Body) -> usize {
        b.edge_count()
    }

    /// Test change (port, c18): main's c18 offset tests sample a face over its record's
    /// parameter rectangle (`record().faces[..].domain`, `solidcore_ops::pcurve::surface_points`),
    /// which the port does not have. The same `(n + 1)²` grid here is over the face's uv box in
    /// scx (`Face::uv_box`, the hull of its loops: the whole rectangle for these four-sided,
    /// untrimmed faces), on its exact surface.
    fn face_samples(b: &Body, face: usize, n: u32) -> Vec<[f64; 3]> {
        let brep = b.scx().unwrap();
        let f = brep.face(b.face_id(face).unwrap()).unwrap();
        let bx = f.uv_box().unwrap();
        let (u0, u1, v0, v1) = (bx.x_min(), bx.x_max(), bx.y_min(), bx.y_max());
        let at = |i: u32, n: u32, lo: f64, hi: f64| lo + (hi - lo) * f64::from(i) / f64::from(n);
        (0..=n)
            .flat_map(|i| (0..=n).map(move |j| (i, j)))
            .map(|(i, j)| {
                let p = f.surface().point(scx_num::vector2d::Point2::new(at(i, n, u0, u1), at(j, n, v0, v1)));
                [p.x, p.y, p.z]
            })
            .collect()
    }

    /// A sheet of two planes 40 high meeting at 5e-4 rad (-50..0 along x, then 50 on at that
    /// angle) offset face by face sews its two offsets along their shared edge again: 2 faces, 7
    /// edges, as the sheet. The stitch's check runs on the result as the stitch made it; checked
    /// after the export that proves its history (#28985), the edge's ends fell outside the face's
    /// domain (SMLib's Test #70 to #72) and this valid offset was refused (#32959).
    #[test]
    fn a_sheet_kinked_a_hair_offsets_face_by_face() {
        use solidcraft_values::{Plane, Seg2, Vec2};
        let psi: f64 = 5e-4;
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let pts = [(-50.0, 0.0), (0.0, 0.0), (50.0 * psi.det_cos(), 50.0 * psi.det_sin())];
        let segs: Vec<Seg2> = pts.windows(2).map(|w| Seg2::Line { a: Vec2::new(w[0].0, w[0].1), b: Vec2::new(w[1].0, w[1].1) }).collect();
        let near = crate::surfaces::extrude_sheet(&plane, &[segs], 0.0, 40.0).unwrap();
        assert_eq!((near.face_count(), edges(&near)), (2, 7));
        let out = offset_surface(&near, &[0, 1], 2.0, 0.01).unwrap();
        assert_eq!((out.face_count(), edges(&out)), (2, 7));
        // As the app evaluates a feature (each feature checked at its end, the steps' checks
        // deferred) and as the rig does (each step checked), the kept offset passes the feature's
        // end check too, and so does the two faces' own stitch; with checks off (where no end
        // check runs) both build.
        use crate::validation::{Validation, check_kept, validating};
        let leg = |pts: [(f64, f64); 2]| {
            let seg = Seg2::Line { a: Vec2::new(pts[0].0, pts[0].1), b: Vec2::new(pts[1].0, pts[1].1) };
            crate::surfaces::extrude_sheet(&plane, &[vec![seg]], 0.0, 40.0).unwrap()
        };
        let (a, b) = (leg([pts[0], pts[1]]), leg([pts[1], pts[2]]));
        for mode in [Validation::EachFeature, Validation::EachStep, Validation::Off] {
            let (made, _) = validating(mode, || offset_surface(&near, &[0, 1], 2.0, 0.01));
            let made = made.unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            let (sewn, _) = validating(mode, || crate::surfaces::stitch(&[&a, &b], 0.0));
            let sewn = sewn.unwrap_or_else(|e| panic!("{mode:?}, the stitch: {e}"));
            assert_eq!(sewn.face_count(), 2, "{mode:?}");
            if mode != Validation::Off {
                validating(mode, || check_kept(&made)).0.unwrap_or_else(|e| panic!("{mode:?}, the kept offset: {e}"));
                validating(mode, || check_kept(&sewn)).0.unwrap_or_else(|e| panic!("{mode:?}, the kept stitch: {e}"));
            }
            // Test change (port, c18): main's last assertion here, that the stitch's own pass is
            // not taken as the record's check (`validation::known_now`), reads SMLib's cache of
            // check verdicts, which the port does not have: scx's check of a kept body is its own
            // (decision 7). Every other assertion is main's.
        }
    }

    /// Planes move exactly: a box's top 5 up is a 10 × 10 square at z = 15. Two faces across a
    /// sharp edge come apart (8 edges, none shared); a zero distance copies.
    #[test]
    fn planes_move_and_sharp_edges_come_apart() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let top = face_at(&b, Vec3::new(5.0, 5.0, 10.0));
        let up = offset_surface(&b, &[top], 5.0, 0.01).unwrap();
        let m = measure(&up).unwrap();
        assert!(up.is_surface() && rel(m.area, 100.0) < 1e-9 && (m.bbox.min.z - 15.0).abs() < 1e-9, "{m:?}");
        let side = face_at(&b, Vec3::new(5.0, 0.0, 5.0));
        let two = offset_surface(&b, &[top, side], 1.0, 0.01).unwrap();
        assert!(two.face_count() == 2 && edges(&two) == 8);
        let copy = offset_surface(&b, &[top, side], 0.0, 0.01).unwrap();
        assert!(copy.face_count() == 2 && rel(measure(&copy).unwrap().area, 200.0) < 1e-9);
    }

    /// A cylinder's side (one face, closed round its seam) moved out by 2 keeps its seam joined,
    /// with radius 12: area 2π·12·20. Moved in past its axis, refused.
    #[test]
    fn a_cylinder_side_changes_radius() {
        let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let d = 10.0 / 2f64.sqrt();
        let side = [face_at(&c, Vec3::new(d, d, 10.0))];
        assert_eq!(face_at(&c, Vec3::new(-d, -d, 10.0)), side[0], "the side is one face");
        let out = offset_surface(&c, &side, 2.0, 0.01).unwrap();
        assert!(out.face_count() == 1);
        let want = 2.0 * std::f64::consts::PI * 12.0 * 20.0;
        assert!(rel(measure(&out).unwrap().area, want) < 1e-3, "{} vs {want}", measure(&out).unwrap().area); // (measured on meshes)
        let joined = offset_surface(&c, &side, 0.0, 0.01).unwrap();
        assert_eq!(edges(&out), edges(&joined), "the side still closes on its seam");
        assert!(offset_surface(&c, &side, -10.5, 0.01).is_err());
    }

    /// A tube's bore moved by +1 goes into the bore (radius 17), by -1 into the wall (19); a box's bottom by +5 goes down.
    #[test]
    fn a_face_used_from_its_surfaces_back_moves_out_of_the_body() {
        let outer = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 20.0).unwrap();
        let hole = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 18.0, 22.0).unwrap();
        let tube = crate::boolean(&outer, &hole, crate::BoolOp::Cut).unwrap().unwrap();
        let d = 18.0 / 2f64.sqrt();
        let bore = [face_at(&tube, Vec3::new(d, d, 10.0))];
        for (dist, r) in [(1.0, 17.0), (-1.0, 19.0)] {
            let m = measure(&offset_surface(&tube, &bore, dist, 0.01).unwrap()).unwrap();
            let want = 2.0 * std::f64::consts::PI * r * 20.0;
            assert!(rel(m.area, want) < 1e-3 && (m.bbox.max.x - r).abs() < 1e-3, "{dist}: {m:?} vs radius {r}");
        }
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let bottom = face_at(&b, Vec3::new(5.0, 5.0, 0.0));
        let m = measure(&offset_surface(&b, &[bottom], 5.0, 0.01).unwrap()).unwrap();
        assert!((m.bbox.min.z + 5.0).abs() < 1e-9 && (m.bbox.max.z + 5.0).abs() < 1e-9, "{m:?}");
    }

    /// A sphere (fitted faces) moved out by 2: area 4π·12², within the tolerance; moved in to
    /// its centre, refused.
    #[test]
    fn a_sphere_is_fitted_and_refused_past_its_centre() {
        let s = sphere(Vec3::ZERO, 10.0).unwrap();
        let all: Vec<usize> = (0..s.face_count()).collect();
        let out = offset_surface(&s, &all, 2.0, 0.01).unwrap();
        let want = 4.0 * std::f64::consts::PI * 144.0;
        assert!(rel(measure(&out).unwrap().area, want) < 2e-3, "{} vs {want}", measure(&out).unwrap().area); // (measured on meshes)
        // The patches meet smoothly: their offsets still share every edge, and close up.
        assert_eq!(edges(&out), edges(&s));
        assert!(!out.is_surface(), "the offset sphere closes into a solid");
        assert!(rel(measure(&out).unwrap().volume, 4.0 / 3.0 * std::f64::consts::PI * 1728.0) < 2e-3, "outward"); // (measured on meshes)
        assert!(offset_surface(&s, &all, -10.0, 0.01).is_err());
    }

    /// A doubly curved patch (a saddle, a B-spline height field) moved by 1.5: every point of the
    /// offset lies 1.5 from the patch, within the tolerance.
    #[test]
    fn a_bspline_patch_is_offset_within_the_tolerance() {
        let b = box_solid(Vec3::new(-14.0, -14.0, 0.0), Vec3::new(14.0, 14.0, 20.0)).unwrap();
        let tool = cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
        let cup = crate::boolean(&b, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let z = |x: f64| 50.0 - (1600.0 - x * x).sqrt();
        let rim = [Vec3::new(14.0, 0.0, z(14.0)), Vec3::new(0.0, 14.0, z(0.0)), Vec3::new(-14.0, 0.0, z(-14.0)), Vec3::new(0.0, -14.0, z(0.0))];
        let cover = crate::patch_edges(&cup, &rim).unwrap();
        let out = offset_surface(&cover, &[0], 1.5, 0.01).unwrap();
        let mesh = out.mesh(&crate::MeshTolerance::chord(0.05)).unwrap();
        for p in mesh.positions.iter().step_by(7) {
            let (dist, _) = cover.nearest_face(*p).unwrap();
            assert!((dist - 1.5).abs() < 0.03, "{dist} at {p:?}");
        }
    }

    /// A line swept round a closed 3D spline (eight fit points round a circle of radius 25, up and
    /// down by 4 in turn) is one face, closed round the path on its seam. Offset by 1 it stays one
    /// face closed on its seam, not a loop with a gap where the path's ends meet (#18117).
    #[test]
    #[ignore = "scx PF3087: offset of a wall swept round a closed spline (was: scx gap: ObliqueProfile — a surface sweep of curves scx does not place on the path)"]
    fn a_wall_swept_round_a_closed_spline_keeps_its_seam() {
        use crate::{PathPiece, PointPath, SweepControl};
        use solidcraft_values::{Plane, Seg2, Vec2};
        let fit: Vec<Vec3> = (0..=8)
            .map(|i| {
                let t = std::f64::consts::TAU * (i % 8) as f64 / 8.0;
                Vec3::new(25.0 * t.det_cos(), 25.0 * t.det_sin(), if i % 2 == 0 { 10.0 } else { 6.0 })
            })
            .collect();
        let path = PointPath { pieces: vec![PathPiece::Spline { fit, reversed: false }] };
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 10.0), x: Vec3::X, y: Vec3::Y };
        let line = vec![Seg2::Line { a: Vec2::new(25.0, 0.0), b: Vec2::new(31.0, 0.0) }];
        let wall = crate::surfaces::sweep_sheet_point_path_with(&plane, &[line], &path, &SweepControl::default()).unwrap();
        assert!(wall.face_count() == 1 && edges(&wall) == 3, "{} faces, {} edges", wall.face_count(), edges(&wall));
        let out = offset_surface(&wall, &[0], 1.0, 0.01).unwrap();
        assert!(out.is_surface() && out.face_count() == 1, "{} faces", out.face_count());
        assert_eq!(edges(&out), 3, "the offset closes on its seam");
    }

    // ---- corners (tangency-labs/solidcraft#32027) ------------------------------------------

    /// The sheet of the chains `chains` (lines in the xy plane) extruded 40 along z: each face's
    /// normal is its line's direction crossed with z.
    fn extruded(chains: &[Vec<(f64, f64)>]) -> Body {
        use solidcraft_values::{Plane, Seg2, Vec2};
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let segs: Vec<Vec<Seg2>> = chains
            .iter()
            .map(|c| c.windows(2).map(|w| Seg2::Line { a: Vec2::new(w[0].0, w[0].1), b: Vec2::new(w[1].0, w[1].1) }).collect())
            .collect();
        crate::surfaces::extrude_sheet(&plane, &segs, 0.0, 40.0).unwrap()
    }

    /// The L of the matrix's rows: leg a (50 long, at `theta` degrees) into the corner, then leg b
    /// along x (80), 40 high; the normals point away from the wedge, so a positive distance
    /// separates the offsets at the corner.
    fn l_sheet(theta: f64) -> Body {
        let t = theta.to_radians();
        extruded(&[vec![(50.0 * t.det_cos(), 50.0 * t.det_sin()), (0.0, 0.0), (80.0, 0.0)]])
    }

    /// Every face of `b`'s history is the offset of one face of `picked`, made new, and every
    /// picked face has one.
    fn offsets_of(b: &Body, picked: &[usize]) {
        use crate::history::{Change, FaceOrigin};
        let h = b.history().expect("a history");
        let mut seen = std::collections::BTreeSet::new();
        for f in &h.faces {
            match f.origins.as_slice() {
                [FaceOrigin::Offset { operand: 0, face }] if picked.contains(face) => {
                    seen.insert(*face);
                }
                other => panic!("a face from {other:?}"),
            }
            assert_eq!(f.change, Change::Generated);
        }
        assert_eq!(seen.len(), picked.len(), "{seen:?}");
    }

    /// The sheet of `segs`, one chain in the xy plane, extruded 10 along z.
    fn wall_of(segs: Vec<solidcraft_values::Seg2>) -> Body {
        let plane = solidcraft_values::Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let n = segs.len();
        let sheet = crate::surfaces::extrude_sheet(&plane, &[segs], 0.0, 10.0).unwrap();
        assert_eq!(sheet.face_count(), n);
        sheet
    }

    /// The faces of `b` at two points, by index, ascending: what a crossing of the two must name,
    /// whatever order the sheet keeps its faces in.
    fn faces_at(b: &Body, p: Vec3, q: Vec3) -> [usize; 2] {
        let (i, j) = (face_at(b, p), face_at(b, q));
        assert_ne!(i, j);
        [i.min(j), i.max(j)]
    }

    /// Every face of `b` offset by `d` with its corners joined, and the two that cross.
    fn moved(b: &Body, d: f64) -> (Body, Option<OffsetsCross>) {
        let all: Vec<usize> = (0..b.face_count()).collect();
        let (out, _) = offset_surface_with(b, &all, d, 0.01, OffsetCorners::Extended).unwrap_or_else(|e| panic!("by {d}: {e}"));
        let cross = offsets_that_cross(b, &out).unwrap_or_else(|e| panic!("by {d}: {e}"));
        (out, cross)
    }

    /// #40106: a round of radius 10 with a wall 45 long tangent to each of its ends, each leaning
    /// 10° in, 10 high. Moved in by d, the walls lie on the lines x cos 10° + y sin 10° = 10 - d
    /// and its mirror image, which cross at x = 0, y = (10 - d) / sin 10°, and each open end is
    /// 2.0339 - d cos 10° from the middle: they cross from d = 2.0653 on. By 3 they do, at
    /// y = 40.31, no edge of one inside the other (both walls run from z = 0 to 10), and the sheet is
    /// built uncut, 2 · 45 · 10 + 7 · (200° in radians) · 10. By 2 they do not; nor out by 3.
    ///
    /// Test change (scx port): main also asks that its body check, which looks for an edge running through
    /// a face, finds none; scx's compares the faces themselves and does find these two.
    #[test]
    fn walls_that_lean_together_cross_once_moved_past_the_middle() {
        use solidcraft_values::{Seg2, Vec2};
        let (s, c) = (10f64.to_radians().det_sin(), 10f64.to_radians().det_cos());
        let (end, open) = (Vec2::new(10.0 * c, 10.0 * s), Vec2::new(10.0 * c - 45.0 * s, 10.0 * s + 45.0 * c));
        let mirror = |p: Vec2| Vec2::new(-p.x, p.y);
        let u = wall_of(vec![
            Seg2::Line { a: open, b: end },
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 10f64.to_radians(), sweep: -200f64.to_radians() },
            Seg2::Line { a: mirror(end), b: mirror(open) },
        ]);
        let (out, cross) = moved(&u, 3.0);
        let cross = cross.expect("the walls cross");
        let middle = Vec3::new((open.x + end.x) / 2.0, (open.y + end.y) / 2.0, 5.0);
        assert_eq!(cross.faces, faces_at(&u, middle, Vec3::new(-middle.x, middle.y, 5.0)), "the two walls");
        assert!(cross.at.x.abs() < 1e-6 && (cross.at.y - 7.0 / s).abs() < 1e-6 && cross.at.z > 0.0 && cross.at.z < 10.0, "{cross:?}");
        assert!(rel(measure(&out).unwrap().area, 900.0 + 70.0 * 200f64.to_radians()) < 1e-9);
        for d in [2.0, -3.0] {
            assert_eq!(moved(&u, d).1, None, "by {d}");
        }
    }

    /// Curved and closed (#40106): an outline of two rounds of radius 10 and, between them, two
    /// arcs of radius 15 bowed in, all tangent, 4 across at the waist, so the centres are 17 off
    /// the long axis and √(25² - 17²) off the short. Moved in by 3 the waist's arcs have radius 18
    /// about the same centres and cross on the long axis at x = ±√(18² - 17²) = ±5.916. By 2 they
    /// touch along one line and by 1 they are 2 apart: neither is a crossing.
    #[test]
    fn a_closed_wall_crosses_itself_at_its_waist_and_touching_there_does_not() {
        use solidcraft_values::{Seg2, Vec2};
        let along = (25f64 * 25.0 - 17.0 * 17.0).sqrt();
        let turn = 17f64.det_atan2(along);
        let (half, pi) = (std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
        let round = |x: f64, from: f64| Seg2::Arc { center: Vec2::new(x, 0.0), radius: 10.0, start: from, sweep: 2.0 * (pi - turn) };
        let waist = |y: f64, from: f64| Seg2::Arc { center: Vec2::new(0.0, y), radius: 15.0, start: from, sweep: -2.0 * (half - turn) };
        let ring = wall_of(vec![round(along, turn - pi), waist(17.0, -turn), round(-along, turn), waist(-17.0, pi - turn)]);
        let (out, cross) = moved(&ring, -3.0);
        let cross = cross.expect("the waist crosses");
        assert_eq!(cross.faces, faces_at(&ring, Vec3::new(0.0, 2.0, 5.0), Vec3::new(0.0, -2.0, 5.0)), "the two arcs of the waist");
        assert!((cross.at.x.abs() - 35f64.sqrt()).abs() < 1e-6 && cross.at.y.abs() < 1e-6, "{cross:?}");
        let want = 10.0 * (2.0 * 7.0 * 2.0 * (pi - turn) + 2.0 * 18.0 * 2.0 * (half - turn));
        assert!(rel(measure(&out).unwrap().area, want) < 1e-9, "{} vs {want}", measure(&out).unwrap().area);
        for d in [-2.0, -1.0, 3.0] {
            assert_eq!(moved(&ring, d).1, None, "by {d}");
        }
    }

    /// Faces that meet are no crossing (#40106): a block's six faces moved out and in, joined along
    /// every edge; an L's legs moved into a corner of 45° they cannot be joined in, moved apart
    /// through each other and said so already; and a wall whose foot comes to lie on the floor moved
    /// up to it (a floor 80 long, a wall standing 10 above it at x = 40, moved by 10). Moved by 12
    /// the floor passes through the wall.
    #[test]
    fn faces_that_meet_along_an_edge_at_a_corner_or_at_a_foot_do_not_cross() {
        let block = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0)).unwrap();
        for d in [2.0, -2.0] {
            assert_eq!(moved(&block, d).1, None, "the block by {d}");
        }
        let l = l_sheet(45.0);
        let (_, notes) = offset_surface_with(&l, &[0, 1], -21.0, 0.01, OffsetCorners::Extended).unwrap();
        assert_eq!((notes.len(), moved(&l, -21.0).1), (1, None));
        let floor_and_wall = extruded(&[vec![(0.0, 0.0), (80.0, 0.0)], vec![(40.0, 10.0), (40.0, 50.0)]]);
        assert_eq!(moved(&floor_and_wall, -10.0).1, None, "the wall stands on the floor");
        let cross = moved(&floor_and_wall, -12.0).1.expect("the floor passes through the wall");
        assert_eq!(cross.faces, faces_at(&floor_and_wall, Vec3::new(10.0, 0.0, 20.0), Vec3::new(40.0, 40.0, 20.0)));
        assert!((cross.at.y - 12.0).abs() < 1e-6, "{cross:?}");
    }

    /// A wall of 40 arcs, each tangent to the next and bowed the other way, moved out by 1: many
    /// neighbours and no crossing (#40106).
    #[test]
    fn a_wavy_wall_of_many_faces_does_not_cross() {
        use solidcraft_values::{Seg2, Vec2};
        let (pi, step) = (std::f64::consts::PI, 10.0 * 2f64.sqrt());
        let arc = |i: i32| {
            let (y, from, sweep) = if i % 2 == 0 { (0.0, 0.75, -0.5) } else { (step, 1.25, 0.5) };
            Seg2::Arc { center: Vec2::new(f64::from(i) * step, y), radius: 10.0, start: from * pi, sweep: sweep * pi }
        };
        let (out, cross) = moved(&wall_of((0..40).map(arc).collect()), 1.0);
        assert_eq!((out.face_count(), cross), (40, None));
    }

    /// Rows 1 and 1′: the L at 90° offset by ±5 with its corner extended keeps one sheet of two
    /// faces sharing the mitre: h (a + b ± 2 d) = 5600 / 4800, 7 edges, each face the offset of
    /// its own. Apart, they come apart (5200, 8 edges).
    #[test]
    fn extended_corners_join_an_l_across_its_sharp_edge() {
        let l = l_sheet(90.0);
        for (d, want) in [(5.0, 5600.0), (-5.0, 4800.0), (2.0, 5360.0), (-2.0, 5040.0)] {
            let (out, kept_apart) = offset_surface_with(&l, &[0, 1], d, 0.01, OffsetCorners::Extended).unwrap();
            assert!(kept_apart.is_empty(), "d {d}: {kept_apart:?}");
            let m = measure(&out).unwrap();
            assert!(out.is_surface() && rel(m.area, want) < 1e-9, "d {d}: {m:?}");
            assert_eq!((out.face_count(), edges(&out)), (2, 7), "d {d}");
            offsets_of(&out, &[0, 1]);
        }
        let out = offset_surface_with(&l, &[0, 1], 5.0, 0.01, OffsetCorners::Extended).unwrap().0;
        let m = measure(&out).unwrap();
        assert!((m.bbox.min.x + 5.0).abs() < 1e-9 && (m.bbox.min.y + 5.0).abs() < 1e-9, "{m:?}");
        let apart = offset_surface_with(&l, &[0, 1], 5.0, 0.01, OffsetCorners::Apart).unwrap().0;
        assert!(rel(measure(&apart).unwrap().area, 5200.0) < 1e-9 && edges(&apart) == 8);
    }

    /// #36774: the side and top of a cylinder (radius 12, 25 high) offset by d join in one sheet
    /// wherever it stands: a side of radius 12 + d and height 25 + d and a disc of that radius,
    /// 2π (12 + d) (25 + d) + π (12 + d)². At x = 550 they were left apart: the rounding of the
    /// cylinder's axes there is 4.000000000000001 units in the last place, and the proof that the
    /// moved rim lies on the moved side took at most 4.
    #[test]
    fn a_cylinders_side_and_top_join_wherever_it_stands() {
        for (x, y) in [(0.0, 0.0), (550.0, 0.0), (0.0, 700.0), (5000.0, 3000.0)] {
            let c = cylinder(Vec3::new(x, y, 0.0), Vec3::Z, 12.0, 25.0).unwrap();
            let d45 = 12.0 / 2f64.sqrt();
            let faces = [face_at(&c, Vec3::new(x + d45, y + d45, 12.0)), face_at(&c, Vec3::new(x, y, 25.0))];
            for d in [3.0, -7.0] {
                let (out, kept_apart) = offset_surface_with(&c, &faces, d, 0.01, OffsetCorners::Extended).unwrap();
                assert!(kept_apart.is_empty(), "({x}, {y}) by {d}: {kept_apart:?}");
                let (r, h) = (12.0 + d, 25.0 + d);
                let want = std::f64::consts::PI * r * (2.0 * h + r);
                let area = measure(&out).unwrap().area;
                assert!(rel(area, want) < 1e-9, "({x}, {y}) by {d}: {area} vs {want}");
                assert_eq!(out.face_count(), 2, "({x}, {y}) by {d}");
                offsets_of(&out, &faces);
            }
        }
    }

    /// Rows 2, 3 and 14: at 45° and 135° each leg grows or shrinks by d cot(θ/2); at 45° moved
    /// in by 20, leg a is 1.7157 long; by 21 it would vanish: the faces move apart, as 0.65.0
    /// moves them, with a note naming it.
    ///
    /// Test change (port, behaviour decision 98, APP-1): the note names the faces and edges by
    /// their numbers counted from 1 (face index i is "face {i + 1}"); main's words gave the
    /// indices from 0. The note's data (faces, face, edge) keeps the indices.
    #[test]
    fn extended_corners_extend_and_trim_at_other_angles_and_keep_a_vanishing_face_apart() {
        let cot = |deg: f64| 1.0 / (deg.to_radians() / 2.0).det_tan();
        for (theta, d) in [(45.0, 5.0), (45.0, -5.0), (135.0, 5.0), (135.0, -5.0), (45.0, -20.0)] {
            let out = offset_surface_with(&l_sheet(theta), &[0, 1], d, 0.01, OffsetCorners::Extended).unwrap().0;
            let want = 40.0 * (130.0 + 2.0 * d * cot(theta));
            assert!(rel(measure(&out).unwrap().area, want) < 1e-9, "{theta}° by {d}");
            assert_eq!((out.face_count(), edges(&out)), (2, 7));
        }
        let l = l_sheet(45.0);
        let leg_a = face_at(&l, Vec3::new(10.0, 10.0, 20.0));
        let (out, notes) = offset_surface_with(&l, &[0, 1], -21.0, 0.01, OffsetCorners::Extended).unwrap();
        let apart = offset_surface_with(&l, &[0, 1], -21.0, 0.01, OffsetCorners::Apart).unwrap().0;
        assert!(rel(measure(&out).unwrap().area, 5200.0) < 1e-9 && edges(&out) == 8, "each face moved on its own keeps its 40 × 50 and 40 × 80");
        assert_eq!(same(&out), same(&apart));
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(
            notes.first().map(ToString::to_string).as_deref(),
            Some(format!("faces 1, 2 kept apart: joined, nothing of face {}'s offset would be left", leg_a + 1).as_str())
        );
    }

    /// Row 14′ a hair past its limit (#32027): at 45° moved in by 20.7107, the limit 50 tan 22.5°
    /// rounded out, leg a closes to nothing at its mitre. The joined construction stops there
    /// and the note says a face closes to nothing, as at the limit itself, not that a closed
    /// rail met an open one.
    #[test]
    fn extended_corners_a_hair_past_a_legs_limit_say_it_closes_to_nothing() {
        let (_, notes) = offset_surface_with(&l_sheet(45.0), &[0, 1], -20.7107, 0.01, OffsetCorners::Extended).unwrap();
        let [note] = notes.as_slice() else { panic!("one note: {notes:?}") };
        assert!(note.defect.contains("collapsed"), "{note}");
        assert!(note.to_string().contains("a face closes to nothing there"), "{note}");
    }

    /// A hole's wall and the ring round its mouth, offset by d, join in one sheet wherever the part
    /// stands: a wall of radius r - d and height h + d and a ring from there to the outside,
    /// 2π (r - d) (h + d) + π (R² - (r - d)²). They were left apart at the last two places, a few
    /// hundred millimetres out: the proof that the moved rim lies on both faces ran out of steps.
    #[test]
    fn a_holes_wall_and_mouth_join_wherever_it_stands() {
        let (outer, hole, h) = (16.0, 10.0, 25.0);
        for (o, axis) in [(Vec3::ZERO, Vec3::X), (Vec3::new(300.0, 400.0, 0.0), Vec3::X), (Vec3::new(700.0, 900.0, -200.0), Vec3::X)] {
            let tool = cylinder(o - axis, axis, hole, h + 2.0).unwrap();
            let part = crate::boolean(&cylinder(o, axis, outer, h).unwrap(), &tool, crate::BoolOp::Cut).unwrap().unwrap();
            let faces = [face_at(&part, o + Vec3::Z * hole + axis * (h / 2.0)), face_at(&part, o + Vec3::Z * 13.0 + axis * h)];
            for d in [2.0, -2.0] {
                let (out, kept_apart) = offset_surface_with(&part, &faces, d, 0.01, OffsetCorners::Extended).unwrap();
                assert!(kept_apart.is_empty(), "{o:?} by {d}: {kept_apart:?}");
                let r = hole - d;
                let want = std::f64::consts::PI * (2.0 * r * (h + d) + outer * outer - r * r);
                let area = measure(&out).unwrap().area;
                assert!(rel(area, want) < 1e-9, "{o:?} by {d}: {area} vs {want}");
                assert_eq!(out.face_count(), 2, "{o:?} by {d}");
            }
        }
    }

    /// Rows 7, 8, 10 and 25: a single face, and faces meeting smoothly (a tangent arc; a turn of
    /// 5e-4 rad, under the tangency angle), take today's path: extended gives apart's body. So do
    /// several components none of which turns (the block's top and bottom; three faces apart),
    /// offset together as apart offsets them.
    #[test]
    fn extended_corners_leave_single_and_smooth_faces_as_they_were() {
        use solidcraft_values::{Plane, Seg2, Vec2};
        let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 20.0)).unwrap();
        let top = face_at(&b, Vec3::new(50.0, 30.0, 20.0));
        let tangent = {
            let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
            let segs = vec![
                Seg2::Line { a: Vec2::new(-20.0, 0.0), b: Vec2::new(0.0, 0.0) },
                Seg2::Arc { center: Vec2::new(0.0, -10.0), radius: 10.0, start: std::f64::consts::FRAC_PI_2, sweep: -std::f64::consts::FRAC_PI_2 },
            ];
            crate::surfaces::extrude_sheet(&plane, &[segs], 0.0, 10.0).unwrap()
        };
        let psi: f64 = 5e-4;
        let near = extruded(&[vec![(-50.0, 0.0), (0.0, 0.0), (50.0 * psi.det_cos(), 50.0 * psi.det_sin())]]);
        let bottom = face_at(&b, Vec3::new(50.0, 30.0, 0.0));
        // Three single faces, apart from one another.
        let apart = extruded(&[vec![(0.0, 0.0), (40.0, 0.0)], vec![(60.0, 0.0), (100.0, 0.0)], vec![(0.0, 30.0), (40.0, 30.0)]]);
        for (body, faces, d) in [
            (&b, vec![top], 5.0),
            (&b, vec![top], -5.0),
            (&b, vec![top], 500.0),
            (&tangent, vec![0, 1], 2.0),
            (&tangent, vec![0, 1], -2.0),
            (&near, vec![0, 1], 2.0),
            // Two components (the top and the bottom), neither turning: one face-by-face offset.
            (&b, vec![top, bottom], 5.0),
            (&apart, vec![0, 1, 2], 2.0),
        ] {
            let joined = offset_surface_with(body, &faces, d, 0.01, OffsetCorners::Extended).unwrap().0;
            let apart = offset_surface(body, &faces, d, 0.01).unwrap();
            assert_eq!(same(&joined), same(&apart), "{faces:?} by {d}");
        }
    }

    /// A 15 mm arc turns 45° between two tangent lines. Raising the middle section 3 mm
    /// bends the loft but keeps both seams smooth. The three four-sided faces still share
    /// two edges after offsetting, leaving eight free edges and no faces kept apart (#38604).
    #[test]
    fn extended_corners_report_no_gap_when_the_loft_sews_back_together() {
        use solidcraft_math::{PlaneGeom as _, Seg2Geom as _};
        use solidcraft_values::{Plane, Seg2, Vec2};
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, SQRT_2};
        let section = |x, z| {
            let arc = Seg2::Arc { center: Vec2::new(15.0 * (1.0 - SQRT_2), z - 15.0), radius: 15.0, start: FRAC_PI_2, sweep: -FRAC_PI_4 };
            let first = Seg2::Line { a: Vec2::new(-60.0, z), b: arc.start() };
            let last = Seg2::Line { a: arc.end(), b: Vec2::new(20.0 * SQRT_2, z - 20.0 * SQRT_2) };
            (Plane::YZ.offset(x), vec![first, arc, last])
        };
        let (a, m, b) = (section(0.0, -3.0), section(100.0, 0.0), section(200.0, -3.0));
        for sections in [vec![a.clone(), b.clone()], vec![a, m, b]] {
            let sheet = crate::surfaces::loft_sheet(&sections).unwrap();
            let (out, notes) = offset_surface_with(&sheet, &[2, 1, 0], -0.5, 0.01, OffsetCorners::Extended).unwrap();
            for b in [&sheet, &out] {
                assert_eq!((b.shell_count(), b.face_count(), edges(b)), (1, 3, 10));
                assert_eq!(sewn_soundly(b), (true, 8));
            }
            offsets_of(&out, &[2, 1, 0]);
            assert!(notes.is_empty(), "{} sections: {notes:?}", sections.len());
        }
    }

    /// Rows 16 and 21: the L moved and turned keeps its area; an L and a face apart from it are
    /// two shells, the L joined and the face moved alone (5600 + 4000), each face the offset of
    /// its own.
    #[test]
    fn extended_corners_follow_a_moved_body_and_keep_components_apart() {
        let (s, c) = (30f64.to_radians().det_sin(), 30f64.to_radians().det_cos());
        let m = [[1.0, 0.0, 0.0, 10.0], [0.0, c, -s, 20.0], [0.0, s, c, 30.0], [0.0, 0.0, 0.0, 1.0]];
        let moved = crate::transform_matrix(&l_sheet(90.0), m).unwrap();
        let out = offset_surface_with(&moved, &[0, 1], 5.0, 0.01, OffsetCorners::Extended).unwrap().0;
        assert!(rel(measure(&out).unwrap().area, 5600.0) < 1e-9);
        assert_eq!((out.face_count(), edges(&out)), (2, 7));

        let two = extruded(&[vec![(0.0, 50.0), (0.0, 0.0), (80.0, 0.0)], vec![(200.0, 0.0), (300.0, 0.0)]]);
        let all: Vec<usize> = (0..two.face_count()).collect();
        let out = offset_surface_with(&two, &all, 5.0, 0.01, OffsetCorners::Extended).unwrap().0;
        assert!(rel(measure(&out).unwrap().area, 9600.0) < 1e-9);
        assert_eq!(out.face_count(), 3);
        assert_eq!(out.shell_count(), 2);
        offsets_of(&out, &all);
    }

    /// Row 5′ (#33025's block): the block 100 × 60 × 20's six faces moved in by 10 close its
    /// 20 high sides to nothing, which the joined construction cannot close (a mitre line
    /// collapses): the faces move apart, as corners "apart" moves them, and the note says so,
    /// naming the faces and what the construction found. Never a refusal apart does not make.
    ///
    /// Test change (port, behaviour decision 98, APP-1): the note names the faces and edges by
    /// their numbers counted from 1 (face index i is "face {i + 1}"); main's words gave the
    /// indices from 0. The note's data (faces, face, edge) keeps the indices.
    #[test]
    fn extended_corners_that_cannot_close_move_the_faces_apart_saying_so() {
        let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 20.0)).unwrap();
        let all: Vec<usize> = (0..b.face_count()).collect();
        let (joined, kept_apart) = offset_surface_with(&b, &all, -10.0, 0.01, OffsetCorners::Extended).unwrap();
        let apart = offset_surface(&b, &all, -10.0, 0.01).unwrap();
        assert_eq!(same(&joined), same(&apart));
        let [note] = kept_apart.as_slice() else { panic!("one note: {kept_apart:?}") };
        assert_eq!(note.faces, all, "{note}");
        assert!(note.defect.contains("collapsed"), "{note}");
        assert_eq!(note.stage.as_deref(), Some("the raw offset surface (S2)"), "{note}");
        let cause = note.cause.as_deref().unwrap_or_else(|| panic!("a cause: {note}"));
        // the readable words, then the construction's own defect and the kernel error's kind
        // (#33080: the stage and the cause are said)
        assert_eq!(
            note.to_string(),
            format!(
                "faces 1, 2, 3, 4, 5, 6 kept apart: the joined offset could not be closed: a face closes to nothing there (in the raw offset surface (S2): {}, {cause})",
                note.defect
            )
        );
    }

    /// Row 22 (#32959): an L whose legs face different ways cannot be joined (a thicken refuses
    /// it), but each leg moved on its own is what 0.66.0 builds: extended gives apart's body,
    /// the two 40 × 50 and 40 × 80 faces each moved 5 along its own normal (5200 mm², 8
    /// edges), with one note naming the edge they share (either leg may be the turned one), and
    /// no option the window lacks.
    ///
    /// Test change (port, behaviour decision 98, APP-1): the note names the faces and edges by
    /// their numbers counted from 1 (face index i is "face {i + 1}"); main's words gave the
    /// indices from 0. The note's data (faces, face, edge) keeps the indices.
    #[test]
    fn extended_corners_keep_faces_facing_different_ways_apart_saying_so() {
        let l = l_sheet(90.0);
        let turned = crate::surfaces::reverse_faces(&l, &[Vec3::new(0.0, 25.0, 20.0)]).unwrap();
        let (out, notes) = offset_surface_with(&turned, &[0, 1], 5.0, 0.01, OffsetCorners::Extended).unwrap();
        let apart = offset_surface_with(&turned, &[0, 1], 5.0, 0.01, OffsetCorners::Apart).unwrap().0;
        assert_eq!(same(&out), same(&apart));
        assert!(rel(measure(&out).unwrap().area, 5200.0) < 1e-9 && edges(&out) == 8);
        let [note] = notes.as_slice() else { panic!("one note: {notes:?}") };
        assert_eq!((note.faces.as_slice(), note.defect.as_str()), (&[0, 1][..], OffsetKeptApart::FACING_APART), "{note}");
        let shared = (0..turned.edge_count()).find(|&e| turned.topology().edge_faces(e).len() == 2).expect("the corner edge");
        assert_eq!((note.edge, note.face), (Some(shared), None), "{note}");
        assert_eq!(
            note.to_string(),
            format!(
                "faces 1, 2 kept apart: the faces either side of edge {} face different ways, so their offsets cannot be joined \
                 there; Reverse Normal on one of them joins them",
                shared + 1
            )
        );
    }

    /// Test change (port, c19): main's #32959 tests compare the joined and the apart offsets'
    /// solidcore records (`format!("{:?}", body.record())`), which the port does not have. "The
    /// same body" is read here as the same faces, edges and shells, the same area and the same
    /// box: what the record equality implies of the two results, on scx's bodies.
    fn same(b: &Body) -> (usize, usize, usize, String) {
        let m = measure(b).unwrap();
        (b.face_count(), b.edge_count(), b.shell_count(), format!("{:.9} {:?}", m.area, m.bbox))
    }

    /// The walls `walls`, each extruded from a line out of the origin (so each has an edge on the
    /// z axis), as one open sheet whose z-axis edge all of them use.
    ///
    /// Test change (port, c19): main joins the walls' solidcore records by hand (every z-axis
    /// edge and vertex made the first wall's, one shell, canonical order), as a file can hold such
    /// a sheet; the port has no record to edit. Here the walls are stitched (`crate::stitch`)
    /// along the edge they share, which is the same sheet where the stitch joins a third face
    /// on an edge; the test then asserts the spine has three faces, as main's does.
    fn joined_on_the_z_axis(walls: &[&Body]) -> Body {
        crate::stitch(walls, 0.0).unwrap()
    }

    /// Row 23 (#32959): a Y of three 40 high walls 10 long from one spine has no one way its
    /// offsets meet across that edge, but each wall moved on its own is what 0.66.0 builds:
    /// extended gives apart's body, three 10 × 40 faces (1200 mm²), with one note naming the
    /// spine.
    #[test]
    fn extended_corners_keep_three_faces_on_one_edge_apart_saying_so() {
        let wall = |x: f64, y: f64| extruded(&[vec![(0.0, 0.0), (x, y)]]);
        let (a, b, c) = (wall(10.0, 0.0), wall(-5.0, 75f64.sqrt()), wall(-5.0, -(75f64.sqrt())));
        let y = joined_on_the_z_axis(&[&a, &b, &c]);
        let spine = (0..y.edge_count()).find(|&e| y.topology().edge_faces(e).len() == 3).expect("the Y's spine");
        let all: Vec<usize> = (0..y.face_count()).collect();
        assert_eq!(all.len(), 3);
        let (out, notes) = offset_surface_with(&y, &all, 2.0, 0.01, OffsetCorners::Extended).unwrap();
        let apart = offset_surface_with(&y, &all, 2.0, 0.01, OffsetCorners::Apart).unwrap().0;
        assert_eq!(same(&out), same(&apart));
        assert!(rel(measure(&out).unwrap().area, 1200.0) < 1e-9, "{:?}", measure(&out));
        let [note] = notes.as_slice() else { panic!("one note: {notes:?}") };
        assert_eq!((note.faces.as_slice(), note.defect.as_str(), note.edge), (all.as_slice(), OffsetKeptApart::EDGE_OF_THREE, Some(spine)), "{note}");
    }

    // ---- apart never welds (tangency-labs/solidcraft#33587) --------------------------------

    /// Whether every edge of `b` has at most two uses and every shell's faces are joined through
    /// edges two of them share: no faces welded at a vertex or cut where another's corner lands
    /// (#33587's invariant). With it, the free edges: those of one use.
    fn sewn_soundly(b: &Body) -> (bool, usize) {
        fn root(up: &[usize], mut k: usize) -> usize {
            while up[k] != k {
                k = up[k];
            }
            k
        }
        let mut up: Vec<usize> = (0..b.face_count()).collect();
        let mut sound = true;
        let mut free = 0;
        for e in 0..b.edge_count() {
            match crate::surfaces::use_faces(b, e)[..] {
                [_] => free += 1,
                [u, v] => {
                    let (a, z) = (root(&up, u), root(&up, v));
                    up[a.max(z)] = a.min(z);
                }
                _ => sound = false,
            }
        }
        // As many groups joined through edges as shells: no shell holds two groups.
        let groups = (0..up.len()).filter(|&f| root(&up, f) == f).count();
        sound &= groups == b.shell_count();
        (sound, free)
    }

    /// The issue's L (leg a 50 at 45°, leg b 80, 40 high) moved apart into its wedge. Leg b goes
    /// to y = |d|; leg a's free end edge goes |d| along (1, −1)/√2 from (50/√2, 50/√2), to
    /// y = 50/√2 − |d|/√2, which lies in leg b's moved plane where 50/√2 − |d|(1 + 1/√2) = 0,
    /// |d| = 50 tan 22.5° = 20.7107 (there x = 50): within the stitch's 0.01, from −20.705 to
    /// −20.716, its corners land on leg b's moved top and bottom edges. The two faces share no edge there (they meet across a sharp one), so at every
    /// distance they are two open shells of 4 free edges each, 40·(50 + 80) = 5200, and no edge
    /// is cut or used three times. The joined path's fallback at −20.7107 gives the same body.
    #[test]
    fn apart_faces_are_never_sewn_where_one_lands_on_another() {
        let l = l_sheet(45.0);
        for d in [-20.7, -20.704, -20.705, -20.7107, -20.716, -20.717, -21.0] {
            let out = offset_surface(&l, &[0, 1], d, 0.01).unwrap();
            assert!(rel(measure(&out).unwrap().area, 5200.0) < 1e-9, "d {d}");
            assert_eq!((out.face_count(), out.shell_count(), edges(&out)), (2, 2, 8), "d {d}");
            assert_eq!(sewn_soundly(&out), (true, 8), "d {d}");
            offsets_of(&out, &[0, 1]);
        }
        let (joined, notes) = offset_surface_with(&l, &[0, 1], -20.7107, 0.01, OffsetCorners::Extended).unwrap();
        let apart = offset_surface(&l, &[0, 1], -20.7107, 0.01).unwrap();
        // Test change (c28): main compares the two records' text; the port has none, so the
        // topology and every vertex are compared.
        assert_eq!(joined.topology(), apart.topology());
        let corners = |b: &Body| (0..b.vertex_count()).map(|v| b.vertex_point(v)).collect::<Vec<_>>();
        assert_eq!(corners(&joined), corners(&apart));
        assert_eq!(notes.len(), 1, "{notes:?}");
    }

    /// A box's top and bottom (100 × 60, 20 apart) moved in by 10 both land on z = 10 with one
    /// outline: the two moved faces lie on each other entirely. They share no edge on the box, so
    /// they are two open shells of 4 free edges each, 2 · 100 · 60 = 12000 together.
    // Test change (D139, scx PF7474): main's stitch refuses this (status 1001), and this test, then
    // named `faces_whose_offsets_lie_on_each_other_are_refused_by_the_stitch_as_on_main`, wanted
    // that refusal; faces that only land on each other now stay apart at full overlap too.
    #[test]
    fn faces_whose_offsets_lie_on_each_other_stay_two_faces() {
        let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 20.0)).unwrap();
        let faces = [face_at(&b, Vec3::new(50.0, 30.0, 20.0)), face_at(&b, Vec3::new(50.0, 30.0, 0.0))];
        let out = offset_surface(&b, &faces, -10.0, 0.01).unwrap();
        assert!(rel(measure(&out).unwrap().area, 12000.0) < 1e-9);
        assert_eq!((out.face_count(), out.shell_count(), edges(&out)), (2, 2, 8));
        assert_eq!(sewn_soundly(&out), (true, 8));
        offsets_of(&out, &faces);
    }

    /// The top and the front of a 10 × 1 × 1 box moved in by 1: the top goes to z = 0, the front
    /// (y = 0) to y = 1, and the top's far edge and the front's bottom edge both become
    /// (x, 1, 0), x 0…10, end to end. The faces share an edge, (x, 0, 1), but turn by 90° across
    /// it, so its images ((x, 0, 0) on the top, (x, 1, 1) on the front) lie 2·1·sin 45° = √2
    /// apart, far beyond the stitch's 0.01: the coinciding edges are not its image and are not
    /// sewn (main and 0.66.0 sew them: one shell of 7 edges). Two shells of 4 free edges,
    /// 10 + 10 = 20.
    #[test]
    fn faces_meeting_sharply_are_not_sewn_where_their_free_edges_coincide() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 1.0, 1.0)).unwrap();
        let faces = [face_at(&b, Vec3::new(5.0, 0.5, 1.0)), face_at(&b, Vec3::new(5.0, 0.0, 0.5))];
        let out = offset_surface(&b, &faces, -1.0, 0.01).unwrap();
        assert!(rel(measure(&out).unwrap().area, 20.0) < 1e-9);
        assert_eq!((out.face_count(), out.shell_count(), edges(&out)), (2, 2, 8));
        assert_eq!(sewn_soundly(&out), (true, 8));
        offsets_of(&out, &faces);
    }

    /// All six faces of the same box moved in (tangency-labs/solidcraft#33025): by −10 top and
    /// bottom land on z = 10, by −30 the two 100 × 20 sides land on y = 30, by −20 each side's
    /// corners land on the moved top's and bottom's edges. The faces' shared edges move to
    /// different places in each pair of neighbours (a top edge at (0, y, 20) goes to (0, y, −d)
    /// on the top and (−d, y, 20) on the side), so no two moved edges are images of one source
    /// edge: nothing is sewn. Six open shells of 4 free edges, each face its own offset, area
    /// 2·6000 + 2·1200 + 2·2000 = 18400 at every distance (main and 0.66.0 build these too: one
    /// shell of 40 edges at −20, a body that can't be measured at −10 and −30).
    #[test]
    fn a_blocks_faces_moved_onto_each_other_come_apart() {
        let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 20.0)).unwrap();
        let points = [(50.0, 30.0, 20.0), (50.0, 30.0, 0.0), (0.0, 30.0, 10.0), (100.0, 30.0, 10.0), (50.0, 0.0, 10.0), (50.0, 60.0, 10.0)];
        let faces: Vec<usize> = points.iter().map(|&(x, y, z)| face_at(&b, Vec3::new(x, y, z))).collect();
        for d in [-10.0, -20.0, -30.0] {
            let out = offset_surface(&b, &faces, d, 0.01).unwrap();
            assert!(rel(measure(&out).unwrap().area, 18400.0) < 1e-9, "d {d}");
            assert_eq!((out.face_count(), out.shell_count(), edges(&out)), (6, 6, 24), "d {d}");
            assert_eq!(sewn_soundly(&out), (true, 24), "d {d}");
            offsets_of(&out, &faces);
        }
    }

    /// A smooth spiral sheet, 10 high: a line (0, 0)–(20, 0), a half turn of radius 5 round
    /// (20, 5), a line back to (5, 10), a quarter turn of radius 5 round (5, 5) and a line down
    /// to (0, 1), each tangent to the next, the normals outward. Moved in by 1, the last line's
    /// end edge goes to x = 1, y = 1, inside the first line's offset (y = 1, x 0…20), its corners
    /// on that face's top and bottom edges. That weld is refused even inside a sheet whose faces
    /// meet smoothly, while the 4 smooth seams, edges the faces shared, stay joined: one shell of
    /// 5 · 4 − 4 = 16 edges, 16 − 4 = 12 of them free. Each face is its own offset: 10 · (20 + 4π + 15 + 2π + 4) = 10 · (39 + 6π), radii 4.
    #[test]
    fn a_smooth_sheet_whose_offset_meets_itself_is_not_welded() {
        use solidcraft_values::{Plane, Seg2, Vec2};
        use std::f64::consts::{FRAC_PI_2, PI};
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let segs = vec![
            Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) },
            Seg2::Arc { center: Vec2::new(20.0, 5.0), radius: 5.0, start: -FRAC_PI_2, sweep: PI },
            Seg2::Line { a: Vec2::new(20.0, 10.0), b: Vec2::new(5.0, 10.0) },
            Seg2::Arc { center: Vec2::new(5.0, 5.0), radius: 5.0, start: FRAC_PI_2, sweep: FRAC_PI_2 },
            Seg2::Line { a: Vec2::new(0.0, 5.0), b: Vec2::new(0.0, 1.0) },
        ];
        let spiral = crate::surfaces::extrude_sheet(&plane, &[segs], 0.0, 10.0).unwrap();
        let all: Vec<usize> = (0..spiral.face_count()).collect();
        assert_eq!(all.len(), 5);
        let out = offset_surface(&spiral, &all, -1.0, 0.01).unwrap();
        let want = 10.0 * (39.0 + 6.0 * PI);
        assert!(rel(measure(&out).unwrap().area, want) < 1e-3, "{} vs {want}", measure(&out).unwrap().area); // (measured on meshes)
        // Test change (D139, scx PF7474): main leaves every face apart where one weld fails (5 shells,
        // 20 free edges); the smooth seams stay now. No edge is cut where the last face's corners land.
        assert_eq!(sewn_soundly(&out), (true, 12));
        assert_eq!((out.face_count(), out.shell_count(), edges(&out)), (5, 1, 16));
        offsets_of(&out, &all);
        // Moved out by 1 nothing lands anywhere: the smooth seams stay sewn, one shell.
        let out = offset_surface(&spiral, &all, 1.0, 0.01).unwrap();
        assert_eq!((out.face_count(), out.shell_count()), (5, 1));
        assert_eq!(sewn_soundly(&out), (true, 12));
    }

    /// Faces closed on their own seams, sharing a closed edge of one vertex, stay sewn as main
    /// sews them: a line (10, 0)–(10, 10) and a quarter arc tangent to it (centre (15, 10),
    /// radius 5, up to (15, 15)) turned a full turn about z: a cylinder and a quarter torus that
    /// share the circle at z = 10. Moved by ±1 the line goes to x = 10 + s and the arc to radius
    /// 5 − s (s = ±1, the side the normals give). By Pappus the cylinder is 2π(10 + s)·10 and the
    /// arc, of length (π/2)ρ with its centroid at x = 15 − 2ρ/π (ρ = 5 − s), turns to
    /// π²ρ(15 − 2ρ/π). One shell, the two end circles free.
    #[test]
    fn faces_closed_on_their_seams_and_sharing_a_circle_stay_sewn() {
        use solidcraft_values::{Plane, Seg2, Vec2};
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let segs = vec![
            Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) },
            Seg2::Arc { center: Vec2::new(15.0, 10.0), radius: 5.0, start: PI, sweep: -FRAC_PI_2 },
        ];
        let spun = crate::surfaces::revolve_sheet(&plane, &[segs], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, TAU).unwrap();
        assert_eq!((spun.face_count(), spun.shell_count()), (2, 1));
        let area = |s: f64| {
            let rho = 5.0 - s;
            2.0 * PI * (10.0 + s) * 10.0 + PI * PI * rho * (15.0 - 2.0 * rho / PI)
        };
        let mut got = Vec::new();
        for d in [1.0, -1.0] {
            let out = offset_surface(&spun, &[0, 1], d, 0.01).unwrap();
            assert_eq!((out.face_count(), out.shell_count()), (2, 1), "d {d}");
            assert_eq!(sewn_soundly(&out), (true, 2), "d {d}");
            got.push(measure(&out).unwrap().area);
        }
        // the two distances move the faces to the two sides, whichever the normals point to
        let (a, b) = (area(1.0), area(-1.0));
        let near = |x: f64, y: f64| rel(x, y) < 1e-3; // (measured on meshes)
        assert!((near(got[0], a) && near(got[1], b)) || (near(got[0], b) && near(got[1], a)), "{got:?} vs {a}, {b}");
    }

    /// One open STEP face on a loft through five elliptical sections, as an imported fuselage
    /// skin is often held: degree 12 round the section, in two spans joined `C1` (an interior
    /// knot of multiplicity 11), and 4 along the length, on 24 × 5 points (the half ellipse from
    /// keel to crown, 1.2 m long), the file stating 1e-7 mm, as the exporters' default.
    fn elliptic_loft_step() -> String {
        use std::fmt::Write as _;
        // (station, half width, half height, rise)
        let stations = [
            (-100.0, 300.0, 355.0, 0.0),
            (250.0, 330.0, 370.0, 20.0),
            (600.0, 360.0, 400.0, 60.0),
            (950.0, 320.0, 360.0, 10.0),
            (1100.0, 290.0, 330.0, 0.0),
        ];
        let mut lines: Vec<String> = Vec::new();
        let mut add = |e: String| {
            lines.push(e);
            lines.len()
        };
        let rows: Vec<Vec<usize>> = (0..24)
            .map(|i| {
                let th = -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * f64::from(i) / 23.0;
                stations
                    .iter()
                    .map(|&(x, a, b, c)| add(format!("CARTESIAN_POINT('',({x:?},{:?},{:?}))", a * th.det_sin(), b * th.det_cos() + c)))
                    .collect()
            })
            .collect();
        let list = |ids: &[usize]| ids.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",");
        let net = rows.iter().map(|r| format!("({})", list(r))).collect::<Vec<_>>().join(",");
        let srf =
            add(format!("B_SPLINE_SURFACE_WITH_KNOTS('',12,4,({net}),.UNSPECIFIED.,.F.,.F.,.F.,(13,11,13),(5,5),(0.,0.5,1.),(0.,1.),.UNSPECIFIED.)"));
        let along_u = |j: usize| rows.iter().map(|r| r[j]).collect::<Vec<_>>();
        let u_curve =
            |pts: &[usize]| format!("B_SPLINE_CURVE_WITH_KNOTS('',12,({}),.UNSPECIFIED.,.F.,.F.,(13,11,13),(0.,0.5,1.),.UNSPECIFIED.)", list(pts));
        let v_curve = |pts: &[usize]| format!("B_SPLINE_CURVE_WITH_KNOTS('',4,({}),.UNSPECIFIED.,.F.,.F.,(5,5),(0.,1.),.UNSPECIFIED.)", list(pts));
        let c1 = add(u_curve(&along_u(0)));
        let c2 = add(v_curve(&rows[23]));
        let c3 = add(u_curve(&along_u(4)));
        let c4 = add(v_curve(&rows[0]));
        let v: Vec<usize> = [rows[0][0], rows[23][0], rows[23][4], rows[0][4]].iter().map(|&p| add(format!("VERTEX_POINT('',#{p})"))).collect();
        let e1 = add(format!("EDGE_CURVE('',#{},#{},#{c1},.T.)", v[0], v[1]));
        let e2 = add(format!("EDGE_CURVE('',#{},#{},#{c2},.T.)", v[1], v[2]));
        let e3 = add(format!("EDGE_CURVE('',#{},#{},#{c3},.T.)", v[3], v[2]));
        let e4 = add(format!("EDGE_CURVE('',#{},#{},#{c4},.T.)", v[0], v[3]));
        let o: Vec<usize> =
            [(e1, "T"), (e2, "T"), (e3, "F"), (e4, "F")].iter().map(|(e, s)| add(format!("ORIENTED_EDGE('',*,*,#{e},.{s}.)"))).collect();
        let lp = add(format!("EDGE_LOOP('',({}))", list(&o)));
        let fb = add(format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
        let face = add(format!("ADVANCED_FACE('',(#{fb}),#{srf},.T.)"));
        let sh = add(format!("OPEN_SHELL('',(#{face}))"));
        let model = add(format!("SHELL_BASED_SURFACE_MODEL('loft',(#{sh}))"));
        let u1 = add("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )".into());
        let u2 = add("( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )".into());
        let u3 = add("( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() )".into());
        let unc = add(format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#{u1},'distance_accuracy_value','')"));
        let ctx = add(format!(
            "( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{u1},#{u2},#{u3})) REPRESENTATION_CONTEXT('','3D') )"
        ));
        let ac = add("APPLICATION_CONTEXT('automotive design')".into());
        let pc = add(format!("PRODUCT_CONTEXT('',#{ac},'mechanical')"));
        let pdc = add(format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{ac},'design')"));
        let pr = add(format!("PRODUCT('loft','loft','',(#{pc}))"));
        let pdf = add(format!("PRODUCT_DEFINITION_FORMATION('','',#{pr})"));
        let pd = add(format!("PRODUCT_DEFINITION('design','',#{pdf},#{pdc})"));
        let pds = add(format!("PRODUCT_DEFINITION_SHAPE('','',#{pd})"));
        let origin = add("CARTESIAN_POINT('',(0.,0.,0.))".into());
        let z = add("DIRECTION('',(0.,0.,1.))".into());
        let x = add("DIRECTION('',(1.,0.,0.))".into());
        let ax = add(format!("AXIS2_PLACEMENT_3D('',#{origin},#{z},#{x})"));
        let rep = add(format!("MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#{ax},#{model}),#{ctx})"));
        add(format!("SHAPE_DEFINITION_REPRESENTATION(#{pds},#{rep})"));
        let mut text = String::from(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('loft.step','',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n",
        );
        for (i, line) in lines.iter().enumerate() {
            let _ = writeln!(text, "#{}={line};", i + 1);
        }
        text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        text
    }

    /// An imported elliptical loft of degree 12 whose two spans join `C1` (multiplicity 11), its
    /// file stating 1e-7 mm, offset 1.2 mm inward: its certified net has a `C0` knot at the joint,
    /// where the offset's normal is only continuous, and it is written as it is (the base is `C1`,
    /// so the offset is tangent continuous there). Main refused it after minutes: it fitted the
    /// face again by a sampled approximation to a quarter of 1e-7, which never got there. That
    /// fit runs away, so the result states 250 times the file's tolerance (2.5e-5 mm) and its
    /// net is fitted to a quarter of that. Every sampled point of the offset face, 21 × 21 over
    /// its net, lies 1.2 ± 1e-6 mm from the loft (its nearest point), at the joining tolerance
    /// 0.023 mm.
    #[test]
    fn an_imported_degree_12_loft_joined_c1_offsets_by_its_certified_net() {
        let base = crate::step_import(&elliptic_loft_step()).unwrap().bodies.remove(0).body;
        let d = -1.2;
        for tol in [0.023] {
            let off = offset_surface(&base, &[0], d, tol).unwrap();
            assert_eq!(off.face_count(), 1);
            let points = face_samples(&off, 0, 20);
            let (mut least, mut largest) = (f64::INFINITY, 0.0_f64);
            for p in points {
                let gap = base.closest_to_point(&[0], &[], p).unwrap().unwrap().distance;
                least = least.min(gap);
                largest = largest.max(gap);
            }
            assert!(
                (least - d.abs()).abs() <= 1e-6 && (largest - d.abs()).abs() <= 1e-6,
                "tolerance {tol}: the offset lies {least} to {largest} from the loft, not 1.2 ± 1e-6"
            );
        }
    }

    /// The offset sheet of the imported elliptical loft (degree 12, two spans joined `C1`), its
    /// certified net's `C0` knot proved tangent continuous, is itself a face later operations
    /// take (#22180): offset again by -1.0 it builds (that offset's base is the written net,
    /// whose knots are of full multiplicity, so its face is refitted to the tolerance the sheet
    /// states), every sampled point 1.0 ± 1e-6 mm from the sheet, and thickened by -1.0 it is a
    /// valid solid whose inner skin is 1.0 ± 1e-6 mm from the sheet; neither refuses the joint
    /// as a crease.
    #[test]
    fn the_offset_sheet_of_a_c1_joined_loft_offsets_and_thickens_again() {
        let base = crate::step_import(&elliptic_loft_step()).unwrap().bodies.remove(0).body;
        let sheet = offset_surface(&base, &[0], -1.2, 0.023).unwrap();
        let gaps = |made: &Body, face: usize| {
            face_samples(made, face, 10)
                .into_iter()
                .map(|p| sheet.closest_to_point(&[0], &[], p).unwrap().unwrap().distance)
                .fold((f64::INFINITY, 0.0_f64), |(lo, hi), g| (lo.min(g), hi.max(g)))
        };
        let started = std::time::Instant::now();
        let again = offset_surface(&sheet, &[0], -1.0, 0.023).unwrap();
        let (lo, hi) = gaps(&again, 0);
        assert!((lo - 1.0).abs() <= 1e-6 && (hi - 1.0).abs() <= 1e-6, "offset again: {lo} to {hi}");
        let solid = crate::thicken(&sheet, -1.0, false).unwrap();
        let inner = (0..solid.face_count()).max_by(|&a, &b| gaps(&solid, a).0.total_cmp(&gaps(&solid, b).0)).unwrap();
        let (lo, hi) = gaps(&solid, inner);
        assert!((lo - 1.0).abs() <= 1e-6 && (hi - 1.0).abs() <= 1e-6, "thickened: {lo} to {hi}");
        eprintln!("offset again and thickened in {:?}", started.elapsed());
    }

    /// #34218: a 100 × 60 × 20 block's top (z = 20, normal +z) and bottom (z = 0, normal −z)
    /// moved in by 10 both land on z = 10 with the same 100 × 60 outline, exactly on each other.
    /// Their sources share no edge, so they come out side by side unsewn, as at any other
    /// distance: 2 faces, 2 shells, 4 + 4 edges, 2 · 100 · 60 = 12000 mm², every point at z = 10,
    /// each face the offset of its own. The stitch of both at once refused them (SMLib status
    /// 1001); each alone stitches. Both corner modes give it, and it passes the feature's end
    /// check. The ends (x = 0 and x = 100, normals ∓x) moved in by 50 both land on x = 50:
    /// 2 · 60 · 20 = 2400 mm². [`offset_surface`] (Frame Trim's cope, which has its own way past
    /// a refused offset) keeps the stitch's refusal.
    #[test]
    fn faces_moved_onto_each_other_come_out_side_by_side() {
        use crate::history::FaceOrigin;
        use crate::validation::{Validation, check_kept, validating};
        let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 20.0)).unwrap();
        let (top, bottom) = (face_at(&b, Vec3::new(50.0, 30.0, 20.0)), face_at(&b, Vec3::new(50.0, 30.0, 0.0)));
        let sources = |out: &Body| {
            let mut from: Vec<usize> = out
                .history()
                .expect("the offset's history")
                .faces
                .iter()
                .map(|f| match f.origins.as_slice() {
                    [FaceOrigin::Offset { operand: 0, face }] => *face,
                    o => panic!("not one offset face: {o:?}"),
                })
                .collect();
            from.sort_unstable();
            from
        };
        let mut want_from = vec![top, bottom];
        want_from.sort_unstable();
        for corners in [OffsetCorners::Apart, OffsetCorners::Extended] {
            let (made, _) = validating(Validation::EachFeature, || offset_surface_with(&b, &[top, bottom], -10.0, 0.01, corners));
            let (out, notes) = made.unwrap_or_else(|e| panic!("{corners:?}: {e}"));
            assert!(notes.is_empty(), "{corners:?}: {notes:?}");
            assert_eq!((out.face_count(), out.shell_count(), edges(&out)), (2, 2, 8), "{corners:?}");
            assert!(out.is_surface(), "{corners:?}");
            let m = measure(&out).unwrap();
            assert!(rel(m.area, 12000.0) < 1e-9, "{corners:?}: {m:?}");
            assert!((m.bbox.min.z - 10.0).abs() < 1e-9 && (m.bbox.max.z - 10.0).abs() < 1e-9, "{corners:?}: {m:?}");
            assert_eq!(sources(&out), want_from, "{corners:?}");
            validating(Validation::EachFeature, || check_kept(&out)).0.unwrap_or_else(|e| panic!("{corners:?}, the kept offset: {e}"));
        }
        let ends = [face_at(&b, Vec3::new(0.0, 30.0, 10.0)), face_at(&b, Vec3::new(100.0, 30.0, 10.0))];
        let (out, _) = offset_surface_with(&b, &ends, -50.0, 0.01, OffsetCorners::Apart).unwrap();
        let m = measure(&out).unwrap();
        assert_eq!((out.face_count(), out.shell_count()), (2, 2));
        assert!(rel(m.area, 2400.0) < 1e-9 && (m.bbox.min.x - 50.0).abs() < 1e-9 && (m.bbox.max.x - 50.0).abs() < 1e-9, "{m:?}");
        assert!(offset_surface(&b, &[top, bottom], -10.0, 0.01).is_err(), "the cope's offset keeps its refusal");
    }
}
