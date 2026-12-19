//! Offset surfaces (Surface › Offset): faces of a body copied out at a signed distance along
//! their normals, as a new surface body. Each face goes onto its surface's offset, SMLib's exact
//! offset (`smlib_offset_sheet`) of the face on its own; the offsets are then stitched where they
//! meet within the tolerance, so neighbouring faces moved to the same place along their shared
//! edge (meeting smoothly) keep sharing it. Across a sharp edge, faces moved with
//! [`OffsetCorners::Extended`] stay joined, each extended until the offsets meet or trimmed where
//! they cross (tangency-labs/solidcraft#32027, [`crate::surfaces::offset_faces_joined`]); with
//! [`OffsetCorners::Apart`] ([`offset_surface`]) they come apart. Faces that
//! close up make a solid. An offset SMLib cannot make (one that would fold a face over) is its
//! error, never a fitted surface.

use crate::body::Body;
use crate::{KernelError, OffsetCorners, OffsetKeptApart, Result};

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
    use cad_geom::det::DetMath;
    use solidcore_record::Vec3;
    use solidcraft_geom::prelude::*;

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }
    fn face_at(b: &Body, p: Vec3) -> usize {
        crate::surfaces::nearest_face(b, p).unwrap()
    }
    fn edges(b: &Body) -> usize {
        b.edge_count()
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
        let record = cover.record();
        let s = solidcore_ops::eval_surface::ExactSurface::new(&record.faces[0].surface).unwrap();
        let out = offset_surface(&cover, &[0], 1.5, 0.01).unwrap();
        let mesh = out.mesh(&crate::MeshTolerance::chord(0.05)).unwrap();
        for p in mesh.positions.iter().step_by(7) {
            let uv = s.project(*p, None, f64::INFINITY).unwrap();
            let dist = s.point(uv).unwrap().dist(*p);
            assert!((dist - 1.5).abs() < 0.03, "{dist} at {p:?}");
        }
    }

    /// A line swept round a closed 3D spline (eight fit points round a circle of radius 25, up and
    /// down by 4 in turn) is one face, closed round the path on its seam. Offset by 1 it stays one
    /// face closed on its seam, not a loop with a gap where the path's ends meet (#18117).
    #[test]
    fn a_wall_swept_round_a_closed_spline_keeps_its_seam() {
        use crate::{PointPath, PointPiece, SweepOptions};
        use solidcore_record::{Plane, Seg2, Vec2};
        let fit: Vec<Vec3> = (0..=8)
            .map(|i| {
                let t = std::f64::consts::TAU * (i % 8) as f64 / 8.0;
                Vec3::new(25.0 * t.det_cos(), 25.0 * t.det_sin(), if i % 2 == 0 { 10.0 } else { 6.0 })
            })
            .collect();
        let path = PointPath { pieces: vec![PointPiece::Spline { fit, reversed: false }] };
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 10.0), x: Vec3::X, y: Vec3::Y };
        let line = vec![Seg2::Line { a: Vec2::new(25.0, 0.0), b: Vec2::new(31.0, 0.0) }];
        let wall = crate::surfaces::sweep_sheet_point_path_with(&plane, &[line], &path, &SweepOptions::default()).unwrap();
        assert!(wall.face_count() == 1 && edges(&wall) == 3, "{} faces, {} edges", wall.face_count(), edges(&wall));
        let out = offset_surface(&wall, &[0], 1.0, 0.01).unwrap();
        assert!(out.is_surface() && out.face_count() == 1, "{} faces", out.face_count());
        assert_eq!(edges(&out), 3, "the offset closes on its seam");
    }

    // ---- corners (tangency-labs/solidcraft#32027) ------------------------------------------

    /// The sheet of the chains `chains` (lines in the xy plane) extruded 40 along z: each face's
    /// normal is its line's direction crossed with z.
    fn extruded(chains: &[Vec<(f64, f64)>]) -> Body {
        use solidcore_record::{Plane, Seg2, Vec2};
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

    /// Rows 2, 3 and 14: at 45° and 135° each leg grows or shrinks by d cot(θ/2); at 45° moved
    /// in by 20, leg a is 1.7157 long; by 21 it would vanish: the faces move apart, as 0.65.0
    /// moves them, with a note naming it.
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
        assert_eq!(format!("{:?}", out.record()), format!("{:?}", apart.record()));
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(
            notes.first().map(ToString::to_string).as_deref(),
            Some(format!("faces 0, 1 kept apart: joined, nothing of face {leg_a}'s offset would be left").as_str())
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

    /// Rows 7, 8, 10 and 25: a single face, and faces meeting smoothly (a tangent arc; a turn of
    /// 5e-4 rad, under the tangency angle), take today's path: extended gives apart's body. So do
    /// several components none of which turns (the block's top and bottom; three faces apart),
    /// offset together as apart offsets them.
    #[test]
    fn extended_corners_leave_single_and_smooth_faces_as_they_were() {
        use solidcore_record::{Plane, Seg2, Vec2};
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
            assert_eq!(format!("{:?}", joined.record()), format!("{:?}", apart.record()), "{faces:?} by {d}");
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
    #[test]
    fn extended_corners_that_cannot_close_move_the_faces_apart_saying_so() {
        let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 20.0)).unwrap();
        let all: Vec<usize> = (0..b.face_count()).collect();
        let (joined, kept_apart) = offset_surface_with(&b, &all, -10.0, 0.01, OffsetCorners::Extended).unwrap();
        let apart = offset_surface(&b, &all, -10.0, 0.01).unwrap();
        assert_eq!(format!("{:?}", joined.record()), format!("{:?}", apart.record()));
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
                "faces 0, 1, 2, 3, 4, 5 kept apart: the joined offset could not be closed: a face closes to nothing there (in the raw offset surface (S2): {}, {cause})",
                note.defect
            )
        );
    }

    /// Row 22 (#32959): an L whose legs face different ways cannot be joined (a thicken refuses
    /// it), but each leg moved on its own is what 0.66.0 builds: extended gives apart's body,
    /// the two 40 × 50 and 40 × 80 faces each moved 5 along its own normal (5200 mm², 8
    /// edges), with one note naming the edge they share (either leg may be the turned one), and
    /// no option the window lacks.
    #[test]
    fn extended_corners_keep_faces_facing_different_ways_apart_saying_so() {
        let l = l_sheet(90.0);
        let turned = crate::surfaces::reverse_faces(&l, &[Vec3::new(0.0, 25.0, 20.0)]).unwrap();
        let (out, notes) = offset_surface_with(&turned, &[0, 1], 5.0, 0.01, OffsetCorners::Extended).unwrap();
        let apart = offset_surface_with(&turned, &[0, 1], 5.0, 0.01, OffsetCorners::Apart).unwrap().0;
        assert_eq!(format!("{:?}", out.record()), format!("{:?}", apart.record()));
        assert!(rel(measure(&out).unwrap().area, 5200.0) < 1e-9 && edges(&out) == 8);
        let [note] = notes.as_slice() else { panic!("one note: {notes:?}") };
        assert_eq!((note.faces.as_slice(), note.defect.as_str()), (&[0, 1][..], OffsetKeptApart::FACING_APART), "{note}");
        let shared = (0..turned.record().edges.len()).find(|&e| turned.record().edges[e].uses.len() == 2).expect("the corner edge");
        assert_eq!((note.edge, note.face), (Some(shared), None), "{note}");
        assert_eq!(
            note.to_string(),
            format!(
                "faces 0, 1 kept apart: the faces either side of edge {shared} face different ways, so their offsets cannot be joined \
                 there; Reverse Normal on one of them joins them"
            )
        );
    }

    /// The walls `walls`, each extruded from a line out of the origin (so each has an edge on the
    /// z axis, run the same way), as one open sheet whose z-axis edge all of them use. Stitch
    /// leaves a third face on an edge open, so the record is joined by hand: the walls' records
    /// one after another, every z-axis edge and vertex made the first wall's, one shell,
    /// then canonical order (which works each edge's uses out from the loops). A record read
    /// from a file can hold such a sheet.
    fn joined_on_the_z_axis(walls: &[&Body]) -> Body {
        use solidcore_record::brep as b;
        // the walls' records one after another (each wall's items numbered after the last's)
        let empty = b::Brep {
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
            ..walls[0].record().clone()
        };
        let mut r = empty;
        let mut faces: Vec<b::OrientedFace> = Vec::new();
        for w in walls {
            let w = w.record();
            let n = |len: usize| u32::try_from(len).unwrap();
            let (f0, e0, v0) = (n(r.faces.len()), n(r.edges.len()), n(r.vertices.len()));
            for shell in &w.shells {
                if let b::Shell::Faces { faces: fs, .. } = shell {
                    faces.extend(fs.iter().map(|f| b::OrientedFace { face: f.face + f0, forward: f.forward }));
                }
            }
            r.faces.extend(w.faces.iter().cloned().map(|mut f| {
                for l in &mut f.loops {
                    match l {
                        b::Loop::Edges { edges } => edges.iter_mut().for_each(|u| u.edge += e0),
                        b::Loop::Vertex { vertex } => *vertex += v0,
                    }
                }
                f
            }));
            r.edges.extend(w.edges.iter().cloned().map(|mut e| {
                e.vertices = e.vertices.map(|v| v + v0);
                e.uses.iter_mut().for_each(|u| u.face += f0);
                e
            }));
            r.vertices.extend(w.vertices.iter().cloned());
        }
        let on_axis = |p: [f64; 3]| p[0].abs() < 1e-9 && p[1].abs() < 1e-9;
        let spines: Vec<usize> = (0..r.edges.len()).filter(|&e| r.edges[e].vertices.iter().all(|&v| on_axis(r.vertices[v as usize].point))).collect();
        assert_eq!(spines.len(), walls.len(), "one z-axis edge per wall");
        let keep = spines[0];
        for &e in &spines[1..] {
            assert_eq!((&r.edges[e].curve, r.edges[e].interval), (&r.edges[keep].curve, r.edges[keep].interval), "the z-axis edges run the same way");
        }
        let kept_at = |r: &b::Brep, v: usize| {
            let z = r.vertices[v].point[2];
            r.edges[keep].vertices.into_iter().find(|&k| (r.vertices[k as usize].point[2] - z).abs() < 1e-9).expect("a kept vertex at that height")
        };
        let remap: Vec<u32> =
            (0..r.vertices.len()).map(|v| if on_axis(r.vertices[v].point) { kept_at(&r, v) } else { u32::try_from(v).unwrap() }).collect();
        for edge in &mut r.edges {
            for v in &mut edge.vertices {
                *v = remap[*v as usize];
            }
        }
        for face in &mut r.faces {
            for l in &mut face.loops {
                match l {
                    b::Loop::Edges { edges } => {
                        for oe in edges.iter_mut().filter(|oe| spines.contains(&(oe.edge as usize))) {
                            oe.edge = u32::try_from(keep).unwrap();
                        }
                    }
                    b::Loop::Vertex { vertex } => *vertex = remap[*vertex as usize],
                }
            }
        }
        r.shells = vec![b::Shell::Faces { faces, wires: Vec::new() }];
        r.regions = vec![b::Region { shells: vec![0], void: false }];
        Body::from_record(r.canonical().unwrap().brep).unwrap()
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
        let spine = (0..y.record().edges.len()).find(|&e| y.record().edges[e].uses.len() == 3).expect("the Y's spine");
        let all: Vec<usize> = (0..y.face_count()).collect();
        assert_eq!(all.len(), 3);
        let (out, notes) = offset_surface_with(&y, &all, 2.0, 0.01, OffsetCorners::Extended).unwrap();
        let apart = offset_surface_with(&y, &all, 2.0, 0.01, OffsetCorners::Apart).unwrap().0;
        assert_eq!(format!("{:?}", out.record()), format!("{:?}", apart.record()));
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
        let r = b.record();
        let mut up: Vec<usize> = (0..r.faces.len()).collect();
        let mut sound = true;
        let mut free = 0;
        for e in &r.edges {
            match e.uses.as_slice() {
                [_] => free += 1,
                [u, v] => {
                    let (a, z) = (root(&up, u.face as usize), root(&up, v.face as usize));
                    up[a.max(z)] = a.min(z);
                }
                _ => sound = false,
            }
        }
        for s in &r.shells {
            let solidcore_record::brep::Shell::Faces { faces, .. } = s else { continue };
            let first = root(&up, faces[0].face as usize);
            sound &= faces.iter().all(|f| root(&up, f.face as usize) == first);
        }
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
        assert_eq!(format!("{:?}", joined.record()), format!("{:?}", apart.record()));
        assert_eq!(notes.len(), 1, "{notes:?}");
    }

    /// A box's top and bottom (100 × 60, 20 apart) moved in by 10 both land on z = 10 with one
    /// outline: the two moved faces lie on each other entirely. SMLib's stitch, which runs before
    /// the sewing check, refuses that (status 1001), as main and 0.66.0 do ("SMLib stitch: SMLib
    /// failed (status 1001)"): an error, not a panic and not a body.
    #[test]
    fn faces_whose_offsets_lie_on_each_other_are_refused_by_the_stitch_as_on_main() {
        let b = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 20.0)).unwrap();
        let faces = [face_at(&b, Vec3::new(50.0, 30.0, 20.0)), face_at(&b, Vec3::new(50.0, 30.0, 0.0))];
        let e = offset_surface(&b, &faces, -10.0, 0.01).unwrap_err().to_string();
        assert!(e.contains("stitch"), "{e}");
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
    /// meet smoothly; the faces come apart (the smooth seams with them, a known limit), each its
    /// own offset: 10 · (20 + 4π + 15 + 2π + 4) = 10 · (39 + 6π), radii 4.
    #[test]
    fn a_smooth_sheet_whose_offset_meets_itself_is_not_welded() {
        use solidcore_record::{Plane, Seg2, Vec2};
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
        // no edge cut where the last face's corners land: 5 faces of 4 edges, all free
        assert_eq!(sewn_soundly(&out), (true, 20));
        assert_eq!((out.face_count(), out.shell_count(), edges(&out)), (5, 5, 20));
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
        use solidcore_record::{Plane, Seg2, Vec2};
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
}
