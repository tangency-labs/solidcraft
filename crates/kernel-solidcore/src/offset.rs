//! What analytic surface a face of the schema 4 record lies on, with its outward side, and the
//! faces that continue a chosen face on the same surface (a hole's wall stored in halves).
//! Moving faces along their normals (offset faces, shell, draft) is SMLib's
//! (`crate::offset_backend`).

use solidcore_record::brep::{Brep, Surface};

use crate::body::Body;

/// The analytic surface a face lies on, with its outward side: kernel-api's, under the path its
/// callers always used.
pub use solidcraft_kernel_api::brep_values::Surf;
pub(crate) use solidcraft_kernel_api::brep_values::surf_from;

/// What surface face `face` of the record `b` lies on, as its record says (planes, cylinders,
/// cones, spheres and tori; `None` for a free-form face). The record's analytic surfaces have
/// their natural normals away from their axis or centre, so a face is convex when its shell
/// uses its natural side.
pub fn surf_of(b: &Brep, face: usize) -> Option<Surf> {
    let f = b.faces.get(face)?;
    surf_from(&f.surface, record_face_sense(b, face)?)
}

/// Whether face `face` of the record `b` faces the way its surface does: its normal out of the
/// material is the surface's own normal. `forward` in a shell is about the face's NURBS form,
/// which may run against its surface.
pub(crate) fn record_face_sense(b: &Brep, face: usize) -> Option<bool> {
    let f = b.faces.get(face)?;
    Some(solidcraft_kernel_api::brep_values::natural_out(b, face)? != solidcore_ops::label::form_turns(f)?)
}

/// The record edges each face of `b` uses: kernel-api's, under the path its callers always used.
pub use solidcraft_kernel_api::brep_values::face_edges;

/// The chosen faces and every face on the same surface joined to them (the halves of a hole's
/// wall, the pieces a slot and its seam leave of a round), as face indices. Pieces of a face split
/// on purpose (Split Face) stay apart.
pub fn with_same_surface(b: &Body, chosen: &[usize]) -> Vec<usize> {
    if b.is_mesh() {
        return chosen.to_vec();
    }
    let tol = (b.size() * 1e-7).max(1e-9) * 100.0;
    let (surfs, edges): (Vec<Option<Surf>>, Vec<Vec<u32>>) = if b.held_body().is_some() {
        // What its kernel gives: each face's exact surface and side, and its loops.
        let topology = b.topology();
        let surf = |i: usize| {
            let exact = b.face_exact(i)?;
            surf_from(&exact.surface, true)?;
            surf_from(&exact.surface, b.face_sense(i)?)
        };
        let edges = |i: usize| {
            let mut out: Vec<u32> = topology.face_edge_loops(i).unwrap_or_default().into_iter().flatten().map(|(e, _)| e).collect();
            out.sort_unstable();
            out.dedup();
            out
        };
        ((0..topology.face_count()).map(surf).collect(), (0..topology.face_count()).map(edges).collect())
    } else {
        let record = b.record();
        ((0..record.faces.len()).map(|i| surf_of(record, i)).collect(), (0..record.faces.len()).map(|i| face_edges(record, i)).collect())
    };
    let keep = b.split_keep();
    let points = |e: u32| match b.held_body() {
        Some(_) => b.edge_exact(e as usize).map(|c| crate::heal::curve_points(c.parameters(), c.interval)).unwrap_or_default(),
        None => crate::heal::edge_points(b.record(), e),
    };
    let same_pair = |i: usize, j: usize| -> bool {
        if let (Some(Some(si)), Some(Some(sj))) = (surfs.get(i), surfs.get(j)) {
            return si.same(sj, tol);
        }
        if b.held_body().is_some() {
            match (b.face_exact(i), b.face_exact(j), b.face_sense(i), b.face_sense(j)) {
                (Some(a), Some(c), Some(sa), Some(sb))
                    if matches!(
                        (&a.surface, &c.surface),
                        (
                            Surface::PlacedRevolution { .. } | Surface::RationalSpline { .. },
                            Surface::PlacedRevolution { .. } | Surface::RationalSpline { .. },
                        )
                    ) =>
                {
                    solidcore_ops::face_surface::same_revolution(&a.surface, sa, &c.surface, sb, tol).unwrap_or(false)
                }
                _ => false,
            }
        } else {
            let record = b.record();
            match (record.faces.get(i), record.faces.get(j), record_face_sense(record, i), record_face_sense(record, j)) {
                (Some(a), Some(c), Some(sa), Some(sb))
                    if matches!(
                        (&a.surface, &c.surface),
                        (
                            Surface::PlacedRevolution { .. } | Surface::RationalSpline { .. },
                            Surface::PlacedRevolution { .. } | Surface::RationalSpline { .. },
                        )
                    ) =>
                {
                    solidcore_ops::face_surface::same_revolution(&a.surface, sa, &c.surface, sb, tol).unwrap_or(false)
                }
                _ => false,
            }
        }
    };
    // Two pieces of one surface kept by its definition or as a spline (a fillet's round, the side
    // of an extruded ellipse): the very same surface, used on the same side.
    let one_surface = |i: usize, j: usize| -> bool {
        let same = match b.held_body() {
            Some(_) => matches!((b.face_exact(i), b.face_exact(j)), (Some(x), Some(y)) if x.surface == y.surface),
            None => matches!((b.record().faces.get(i), b.record().faces.get(j)), (Some(x), Some(y)) if x.surface == y.surface),
        };
        same && b.face_sense(i).is_some_and(|side| b.face_sense(j) == Some(side))
    };
    let on_split_line = |e: u32| !keep.is_empty() && crate::heal::on_split_line(&points(e), keep);
    // A split that runs along the seam of a face makes no edge there, so no line says that it did
    // (#45901). The line where it leaves the face on the other side does: a plane's two lines lie
    // in that plane. Points on one line, which have no plane of their own, count as in one.
    let in_plane_of_split_line = |e: u32| {
        let seam = points(e);
        keep.iter().any(|line| {
            let both: Vec<[f64; 3]> = seam.iter().chain(line).map(|&p| p.into()).collect();
            !matches!(solidcore_ops::datum::plane_nearest_points(&both), Ok((_, _, farthest)) if farthest > tol)
        })
    };
    let mut out: Vec<usize> = chosen.to_vec();
    let mut grew = true;
    while grew {
        grew = false;
        for i in 0..surfs.len() {
            if out.contains(&i) {
                continue;
            }
            let mine = edges.get(i).map(Vec::as_slice).unwrap_or(&[]);
            let joins = out.iter().any(|&j| {
                let shared: Vec<u32> = edges.get(j).into_iter().flatten().copied().filter(|e| mine.binary_search(e).is_ok()).collect();
                // Pieces that meet along a split line too were cut apart, whatever their other edge.
                shared.iter().any(|&e| !on_split_line(e))
                    && (same_pair(i, j) || one_surface(i, j) && !shared.iter().any(|&e| on_split_line(e) || in_plane_of_split_line(e)))
            });
            if joins {
                out.push(i);
                grew = true;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::with_same_surface;
    use crate::splitface::split_faces_where_crossed;
    use crate::{Body, BoolOp, SplitTool, boolean, box_solid, extrude, fillet};
    use cad_geom::det::DetMath;
    use solidcore_record::brep::Surface;
    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
    use solidcraft_geom::PlaneGeom as _;

    /// `rho` from the Z axis towards `angle` degrees, at height `z`.
    fn at(rho: f64, angle: f64, z: f64) -> Vec3 {
        let (sin, cos) = (angle.to_radians().det_sin(), angle.to_radians().det_cos());
        Vec3::new(rho * cos, rho * sin, z)
    }

    /// A pin of radius 10 about `x` on the X axis, 14 high, its top edge rounded 2. The seam of its
    /// round is at 0 degrees, as an extruded circle's is.
    fn pin(x: f64) -> Body {
        let circle = Region2 { outer: Loop2::circle_from(Vec2::new(x, 0.0), 10.0, 0.0), holes: vec![] };
        let pin = extrude(&Plane::XY, &[circle], 0.0, 14.0).unwrap().pop().unwrap();
        fillet(&pin, &[Vec3::new(x, 10.0, 14.0)], 2.0).unwrap()
    }

    /// The face of the round of [`pin`]`(0.0)` at `angle` degrees.
    fn round(b: &Body, angle: f64) -> usize {
        let face = b.face_at(at(8.0 + 2f64.sqrt(), angle, 12.0 + 2f64.sqrt()), 1e-6).unwrap();
        assert!(matches!(b.record().faces[face].surface, Surface::Blend { .. }), "the round keeps its definition at {angle}");
        face
    }

    /// `b` with every piece of its round split by the upright plane through the axis at `angle`.
    fn split(b: &Body, angle: f64) -> Body {
        let rounds: Vec<usize> = (0..b.face_count()).filter(|&f| matches!(b.record().faces[f].surface, Surface::Blend { .. })).collect();
        let plane = Plane::new(Vec3::ZERO, at(1.0, angle, 0.0), Vec3::Z).unwrap();
        split_faces_where_crossed(b, &rounds, &SplitTool::Plane(plane)).unwrap().0
    }

    /// The degrees, of those asked, at which the round is taken with its piece at `angle`.
    fn taken(b: &Body, angle: f64) -> Vec<u32> {
        let all = with_same_surface(b, &[round(b, angle)]);
        (0..12).map(|k| 7 + 30 * k).filter(|&a| all.contains(&round(b, f64::from(a)))).collect()
    }

    /// #46083: a slot across the round leaves it in two pieces that meet at its seam, and one of
    /// them brought only itself.
    #[test]
    fn the_pieces_a_slot_and_the_seam_leave_of_a_round_go_together() {
        let slot = box_solid(Vec3::new(-12.0, -1.0, 10.0), Vec3::new(-4.0, 1.0, 16.0)).unwrap();
        let slotted = boolean(&pin(0.0), &slot, BoolOp::Cut).unwrap().unwrap();
        let (up, down) = (round(&slotted, 90.0), round(&slotted, 270.0));
        assert_ne!(up, down, "the slot and the seam part the round");
        for (picked, other) in [(up, down), (down, up)] {
            assert_eq!(with_same_surface(&slotted, &[picked]), [picked, other]);
        }
    }

    /// #46083: each half of a split round goes with the piece its seam cuts off it, and stays
    /// apart from the other half.
    #[test]
    fn a_half_of_a_split_round_goes_with_the_piece_beyond_its_seam() {
        let whole = pin(0.0);
        for (angle, low, high) in [(20.0, 1, 7), (90.0, 3, 9), (135.0, 5, 11)] {
            let halves = split(&whole, angle);
            let side = |a: u32| (low..high).contains(&(a / 30));
            let (one, other): (Vec<u32>, Vec<u32>) = (0..12).map(|k| 7 + 30 * k).partition(|&a| side(a));
            // Asked from every piece of it.
            for &a in &one {
                assert_eq!(taken(&halves, f64::from(a)), one, "split at {angle}, asked at {a}");
            }
            for &a in &other {
                assert_eq!(taken(&halves, f64::from(a)), other, "split at {angle}, asked at {a}");
            }
        }
        let quarters = split(&split(&whole, 20.0), 110.0);
        assert_eq!(taken(&quarters, 67.0), [37, 67, 97]);
        assert_eq!(taken(&quarters, 7.0), [7, 307, 337]);
        assert_eq!(taken(&quarters, 307.0), [7, 307, 337]);
    }

    /// A split that runs along the seam keeps no line there (#45901), so only the line on the far
    /// side says that the halves were cut apart. They stay so, and their quarters too, whichever
    /// split came first.
    #[test]
    fn the_halves_of_a_round_split_along_its_seam_stay_apart() {
        let whole = pin(0.0);
        let halves = split(&whole, 0.0);
        assert_eq!(taken(&halves, 67.0), [7, 37, 67, 97, 127, 157]);
        assert_eq!(taken(&halves, 307.0), [187, 217, 247, 277, 307, 337]);
        for quarters in [split(&halves, 90.0), split(&split(&whole, 90.0), 0.0)] {
            assert_eq!(taken(&quarters, 37.0), [7, 37, 67]);
            assert_eq!(taken(&quarters, 307.0), [277, 307, 337]);
        }
        // Only the half at +Y split again: its pieces, and the half at -Y, are still three.
        let plane = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let three = split_faces_where_crossed(&halves, &[round(&halves, 37.0)], &SplitTool::Plane(plane)).unwrap().0;
        assert_eq!(taken(&three, 37.0), [7, 37, 67]);
        assert_eq!(taken(&three, 307.0), [187, 217, 247, 277, 307, 337]);
    }

    /// Two equal rounds that do not touch are two faces.
    #[test]
    fn an_equal_round_elsewhere_is_not_taken() {
        let plate = box_solid(Vec3::new(-12.0, -12.0, -3.0), Vec3::new(42.0, 12.0, 0.0)).unwrap();
        let one = boolean(&plate, &pin(0.0), BoolOp::Union).unwrap().unwrap();
        let both = boolean(&one, &pin(30.0), BoolOp::Union).unwrap().unwrap();
        let first = round(&both, 90.0);
        let second = both.face_at(Vec3::new(30.0, 8.0 + 2f64.sqrt(), 12.0 + 2f64.sqrt()), 1e-6).unwrap();
        assert_ne!(first, second);
        assert_eq!(with_same_surface(&both, &[first]), [first]);
        assert_eq!(with_same_surface(&both, &[second]), [second]);
    }
}
