//! Whether a round or bevel has room along the seams a mutual trim makes by growing a surface at
//! more of its sides than the one nearest the other ([`crate::mutual_trim_to_blend`]).
//!
//! A surface grown at every short side has a seam with the other under each, and Surface Fillet
//! or Chamfer blends them all by one size. A size that fits the corner under the nearest side may
//! be too large for a sharper corner under another (a shelf in a lopsided channel). So before the
//! further sides are taken, the kernel is asked of each seam whether the lines where the ball (or
//! the bevel) would touch the two faces beside it lie on those faces from end to end, clear of
//! their other edges and of the strips the other seams' blends take
//! ([`solidcore_ops::seam_room`]). The points picked on the surfaces must stay clear of the strips
//! too: the blended surfaces are told apart by them.

use solidcore_ops::ChamferSecond;
use solidcore_ops::seam_ends::faces_running_on;
use solidcore_ops::seam_room::{SeamBlend, SeamsToBlend as Asked, first_pick_covered, seams_can_end, seams_have_room};
use solidcore_record::Vec3;
use solidcore_record::brep::Loop;

use crate::body::{Body, OpsForm, ops_failure};
use crate::distance::Members;
use crate::{ChamferSide, KernelError, Result, SeamSize, SeamsToBlend};

/// The blend a mutual trim's seams are to take, and the points picked on the two surfaces.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PickedBlend<'a> {
    pub(crate) by: SeamsToBlend,
    pub(crate) picks: &'a [Vec3],
}

/// Why `regrown` (a surface grown at more sides than `one_side`, which was grown at the side
/// nearest the other alone) and `cut` (the other, cut by it) can't be sewn and take `blend` along
/// every seam; `None` where they can, or where the further sides make no further seam. The seam
/// under the nearest side is measured too: where the blend has no room there, one of both seams
/// is refused, though that seam's alone may roll on over the next face. With `ends`, a seam may
/// end partway along an edge, where the blend must have an end it can be given and the room it
/// needs on what is kept along the seams to give it ([`crate::seam_ends::ready_to_blend`]). Nor may
/// a blend cover a point picked on the surfaces ([`covered`]): such a result is refused once it is
/// blended ([`crate::check_round_picks`]), though the nearest side's alone may leave the point clear.
/// Nor may a face beside a seam have a hole in it ([`has_a_hole`]), which no blend is made on yet.
///
/// # Errors
/// The stitch, the seams' reading, and an exact closest point or normal the kernel can't give.
pub(crate) fn no_room(one_side: &Body, regrown: &Body, cut: &Body, blend: PickedBlend<'_>) -> Result<Option<String>> {
    let PickedBlend { by: blend, picks } = blend;
    let sewn = crate::stitch(&[regrown, cut], 0.0)?;
    let seams = crate::sewn_seams(&sewn)?;
    let touch = sewn.size() * 1e-6 + 1e-9;
    let nearest: Vec<usize> = (0..one_side.face_count()).collect();
    let mut further = false;
    for seam in &seams {
        let off = crate::distance::edges_closest(&sewn, seam, one_side, Members::Faces(&nearest))?.ok_or_else(unmeasured)?.distance;
        further = further || off > touch;
    }
    if !further {
        return Ok(None);
    }
    let what = match blend.size {
        SeamSize::Round(_) => "round",
        SeamSize::Bevel { .. } => "chamfer",
    };
    let crowded = || Some(format!("grown there too, it has a seam where a {what} of this size has no room"));
    if !has_room(&sewn, &seams, blend.size, touch)? {
        return Ok(crowded());
    }
    if let Some(pick) = covered(&sewn, &seams, picks, blend.size, touch)? {
        let at = crate::surface_trim::point_words(pick);
        return Ok(Some(format!(
            "grown there too, a {what} of this size would cover the point picked at {at} (pick a point clear of the {what}s to extend this side too)"
        )));
    }
    let holed = || Some(format!("grown there too, it has a seam beside a face with a hole in it, where no {what} of a surface can be made yet"));
    let no_end = || Some(format!("grown there too, it has a seam the {what} can't end partway along"));
    if !ends(&sewn, &seams, blend.size, touch)? {
        return Ok(no_end());
    }
    if !blend.ends {
        return Ok(if has_a_hole(&sewn, &seams) { holed() } else { None });
    }
    let Some((kept, kept_seams)) = crate::seam_ends::ready_to_blend(&sewn)? else {
        return Ok(no_end());
    };
    if has_a_hole(&kept, &kept_seams) {
        return Ok(holed());
    }
    // Where seams' ends are set apart, a face may have been split between two seams: each blend
    // must lie on its own seam's piece.
    if kept.face_count() != sewn.face_count() || kept_seams != seams {
        return Ok(if has_room(&kept, &kept_seams, blend.size, touch)? { None } else { crowded() });
    }
    Ok(None)
}

/// Whether a blend of `size` along each of `seams` of `body` lies on the faces beside it, clear of
/// their other edges and of the strips the other seams' blends take ([`seams_have_room`]).
fn has_room(body: &Body, seams: &[Vec<usize>], size: SeamSize, touch: f64) -> Result<bool> {
    let form = exact(body)?;
    let (ops, order) = &*form;
    seams_have_room(ops, order, &Asked { seams, size: asked(size), touch }).map_err(|e| ops_failure(ROOM, e))
}

/// Whether a face beside one of `seams` has a hole in it: a loop after its first, the outline, that
/// no seam runs along. The fillet executive asks of each edge round it which side its material is
/// on, to keep what stands there, and refuses the edges of a surface body, which bound none.
fn has_a_hole(body: &Body, seams: &[Vec<usize>]) -> bool {
    let r = body.record();
    let on_seam = |e: usize| seams.iter().any(|seam| seam.contains(&e));
    let beside: std::collections::BTreeSet<u32> =
        seams.iter().flatten().filter_map(|&e| r.edges.get(e)).flat_map(|x| x.uses.iter().map(|u| u.face)).collect();
    beside.into_iter().filter_map(|f| r.faces.get(f as usize)).any(|face| {
        face.loops.iter().skip(1).any(|l| matches!(l, Loop::Edges { edges } if !edges.is_empty() && !edges.iter().any(|u| on_seam(u.edge as usize))))
    })
}

/// Whether a blend of `size` can end where both faces beside a seam run on past its end
/// ([`seams_can_end`]).
fn ends(sewn: &Body, seams: &[Vec<usize>], size: SeamSize, touch: f64) -> Result<bool> {
    let running_on = faces_running_on(sewn.record(), &seams.iter().flatten().copied().collect());
    let form = exact(sewn)?;
    let (ops, order) = &*form;
    seams_can_end(ops, order, &Asked { seams, size: asked(size), touch }, &running_on).map_err(|e| ops_failure(ROOM, e))
}

/// The first of `picks`, each on the face of `sewn` nearest it, that a blend of `size` along one of
/// `seams` covers ([`first_pick_covered`]).
fn covered(sewn: &Body, seams: &[Vec<usize>], picks: &[Vec3], size: SeamSize, touch: f64) -> Result<Option<Vec3>> {
    if picks.is_empty() {
        return Ok(None);
    }
    let on: Vec<(usize, [f64; 3])> = picks.iter().map(|&p| Ok((crate::surfaces::picked_face(sewn, p)?, [p.x, p.y, p.z]))).collect::<Result<_>>()?;
    let running_on = faces_running_on(sewn.record(), &seams.iter().flatten().copied().collect());
    let form = exact(sewn)?;
    let (ops, order) = &*form;
    let first = first_pick_covered(ops, order, &Asked { seams, size: asked(size), touch }, &running_on, &on);
    Ok(first.map_err(|e| ops_failure(ROOM, e))?.and_then(|i| picks.get(i).copied()))
}

/// `size` as solidcore reads it, a bevel's sides from the face that points up the most (down with
/// `flip`), as the bevel itself is made.
fn asked(size: SeamSize) -> SeamBlend {
    match size {
        SeamSize::Round(radius) => SeamBlend::Round(radius),
        SeamSize::Bevel { distance, side: None, .. } => SeamBlend::Chamfer(distance),
        SeamSize::Bevel { distance, side: Some(side), flip } => SeamBlend::ChamferSides {
            distance,
            second: match side {
                ChamferSide::Distance(d) => ChamferSecond::Distance(d),
                ChamferSide::Angle(a) => ChamferSecond::Angle(a),
            },
            facing: [0.0, 0.0, if flip { -1.0 } else { 1.0 }],
        },
    }
}

/// What a failure here was met at.
const ROOM: &str = "the room for a blend along a seam";

fn exact(body: &Body) -> Result<OpsForm> {
    body.ops_body_result(ROOM, unmeasured)
}

fn unmeasured() -> KernelError {
    KernelError::Failed("the room for a blend along a seam can't be measured".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ShortSides, extrude_sheet, patch_region, stitch};
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    use solidcraft_geom::prelude::*;

    /// A shelf z = −1 from x = −3/2 to `right`, y 2…8.
    fn shelf(right: f64) -> Body {
        let plane = Plane::new(Vec3::new(0.0, 0.0, -1.0), Vec3::X, Vec3::Y).unwrap();
        let outer = Loop2::polygon(&[(-1.5, 2.0), (right, 2.0), (right, 8.0), (-1.5, 8.0)].map(|(x, y)| Vec2::new(x, y)));
        patch_region(&plane, &Region2 { outer, holes: vec![] }).unwrap()
    }

    /// The V below it: a left leg (−3/2, −1) to (0, −5), y 2…`end`, and a right one on to (10, −1),
    /// y 2…8. The corners under the shelf are a = atan2(8, 3) ≈ 69.4° at x = −3/2, where the leg is
    /// 4.272 long, and b = atan2(8, 20) ≈ 21.8° at x = 10, where it is 10.770.
    fn vee(end: f64) -> Body {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let leg = |a: (f64, f64), b: (f64, f64), end: f64| {
            extrude_sheet(&xz, &[vec![Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }]], -end, -2.0).unwrap()
        };
        stitch(&[&leg((-1.5, -1.0), (0.0, -5.0), end), &leg((0.0, -5.0), (10.0, -1.0), 8.0)], 0.0).unwrap()
    }

    fn why(end: f64, size: SeamSize) -> Option<String> {
        why_picked(end, size, &[])
    }

    fn why_picked(end: f64, size: SeamSize, picks: &[Vec3]) -> Option<String> {
        let by = SeamsToBlend { size, ends: true, sides: ShortSides::Every };
        no_room(&shelf(8.0), &shelf(10.0), &vee(end), PickedBlend { by, picks }).unwrap()
    }

    /// A round of r takes r/tan(a/2) = 1.443r of the shelf at the left and r/tan(b/2) = 5.193r at
    /// the right, together its 11.5 at r = 1.733. A bevel takes its own sizes: 1 and 4 fit the legs
    /// and the shelf either way round, 1 and 11 don't (11 passes the leg's 10.770, and on the shelf
    /// leaves the other bevel no room). By an angle of 110° at the first face, the bevel at the left
    /// nearly never meets the other face (180 − 110 − 69.4 = 0.6° between them): 97 back along it.
    #[test]
    fn a_blend_has_room_while_its_strips_lie_on_the_faces_and_apart() {
        assert_eq!(why(8.0, SeamSize::Round(1.7)), None);
        assert!(why(8.0, SeamSize::Round(1.76)).is_some_and(|w| w.contains("a round of this size has no room")));
        let bevel = |side: ChamferSide| SeamSize::Bevel { distance: 1.0, side: Some(side), flip: false };
        assert_eq!(why(8.0, bevel(ChamferSide::Distance(4.0))), None);
        assert!(why(8.0, bevel(ChamferSide::Distance(11.0))).is_some_and(|w| w.contains("a chamfer of this size has no room")));
        assert_eq!(why(8.0, bevel(ChamferSide::Angle(90.0_f64.to_radians()))), None);
        assert!(why(8.0, bevel(ChamferSide::Angle(110.0_f64.to_radians()))).is_some());
    }

    /// With the left leg ending at y = 5, the shelf runs on past the left seam's end, so it is
    /// split between the seams, 5.75 from each, to end the round there: the right round's strip
    /// (5.193r) lies on its own piece up to r = 1.107, not at 1.5, though the two strips are clear
    /// of each other (9.95 of 11.5).
    #[test]
    fn a_blend_must_have_room_on_its_own_piece_of_a_face_split_between_two_seams() {
        assert_eq!(why(5.0, SeamSize::Round(1.0)), None);
        assert!(why(5.0, SeamSize::Round(1.5)).is_some_and(|w| w.contains("has no room")));
        assert_eq!(why(8.0, SeamSize::Round(1.5)), None);
    }

    /// The blend at the right takes r/tan(b/2) = 5.193r of the shelf and of the leg (a bevel its own
    /// size), so it covers a point picked 6 from that corner on the shelf (x = 4) from r = 1.1555,
    /// one 7√29/5 = 7.539 from it down the leg (x = 3, z = −3.8) from r = 1.4519, and one 3 from it
    /// (x = 7) from a bevel of 3. Clear of both strips (−1.5 + 2.453 = 0.953 to 10 − 8.827 = 1.173 at
    /// r = 1.7), the pick leaves both blends their room.
    #[test]
    fn a_blend_must_leave_the_points_picked_clear() {
        let on_shelf = |x: f64| Vec3::new(x, 5.0, -1.0);
        let on_leg = |x: f64| Vec3::new(x, 5.0, 0.4 * x - 5.0);
        let bevel = |distance: f64| SeamSize::Bevel { distance, side: None, flip: false };
        let cases = [
            (SeamSize::Round(1.15), on_shelf(4.0), on_leg(0.2), None),
            (SeamSize::Round(1.16), on_shelf(4.0), on_leg(0.2), Some("round of this size would cover the point picked at (4.000, 5.000, -1.000)")),
            (SeamSize::Round(1.7), on_shelf(4.0), on_leg(0.2), Some("(4.000, 5.000, -1.000)")),
            (SeamSize::Round(1.7), on_shelf(1.05), on_leg(0.2), None),
            (SeamSize::Round(1.45), on_shelf(1.05), on_leg(3.0), None),
            (SeamSize::Round(1.46), on_shelf(1.05), on_leg(3.0), Some("(3.000, 5.000, -3.800)")),
            (bevel(2.9), on_shelf(7.0), on_leg(0.2), None),
            (bevel(3.1), on_shelf(7.0), on_leg(0.2), Some("chamfer of this size would cover the point picked at (7.000, 5.000, -1.000)")),
        ];
        for (size, a, b, want) in cases {
            let said = why_picked(8.0, size, &[a, b]);
            assert!(want.map_or(said.is_none(), |w| said.as_deref().is_some_and(|s| s.contains(w))), "{size:?} {a:?} {b:?}: {said:?}");
        }
    }

    /// With the left leg ending at y = 5, the left round of 1 ends there too, square to the seam: it
    /// takes 1.443 of the shelf before y = 5 and nothing past it. So of two points picked 0.5 from
    /// that seam's line, it covers the one at y = 3 and not the one at y = 7.
    #[test]
    fn a_blend_that_ends_partway_covers_nothing_past_its_end() {
        let picked = |y: f64| why_picked(5.0, SeamSize::Round(1.0), &[Vec3::new(-1.0, y, -1.0)]);
        assert!(picked(3.0).is_some_and(|w| w.contains("(-1.000, 3.000, -1.000)")));
        assert_eq!(picked(7.0), None);
    }

    /// One flat face through `corners`, with a hole round `hole` where there is one.
    fn flat(corners: &[(f64, f64, f64)], hole: Option<&[(f64, f64, f64)]>) -> Body {
        let at = |&(x, y, z): &(f64, f64, f64)| Vec3::new(x, y, z);
        let points: Vec<Vec3> = corners.iter().map(at).collect();
        let (o, x) = (points[0], (points[1] - points[0]).normalized().unwrap());
        let n = x.cross(points[2] - points[0]).normalized().unwrap();
        let plane = Plane::new(o, x, n.cross(x)).unwrap();
        let round =
            |points: &[Vec3]| Loop2::polygon(&points.iter().map(|p| Vec2::new((*p - o).dot(x), (*p - o).dot(n.cross(x)))).collect::<Vec<_>>());
        let holes = hole.map(|h| round(&h.iter().map(at).collect::<Vec<_>>())).into_iter().collect();
        patch_region(&plane, &Region2 { outer: round(&points), holes }).unwrap()
    }

    fn why_of(one_side: &Body, regrown: &Body, below: &[&Body], size: SeamSize, picks: &[Vec3]) -> Option<String> {
        let by = SeamsToBlend { size, ends: true, sides: ShortSides::Every };
        no_room(one_side, regrown, &stitch(below, 0.0).unwrap(), PickedBlend { by, picks }).unwrap()
    }

    /// A pick 0.3 off the shelf at x = 6.9, inside the right corner: under it the shelf is clear of a
    /// bevel of 2.9 (from x = 7.1), but the bevel leaves the shelf there at 90° + b/2 = 100.9° to
    /// the shelf's part in the corner, so it leans over the pick: 0.2 before its foot and h under the
    /// shelf, the pick is 0.2 cos(b/2) + h sin(b/2) = 0.1964 + 0.1890h from it. At h = 0.3 that is
    /// 0.253, nearer than the shelf; at 0.1 it is 0.215, farther, so the pick is clear.
    #[test]
    fn a_bevel_covers_a_pick_that_it_passes_nearer_than_the_face() {
        let bevel = SeamSize::Bevel { distance: 2.9, side: None, flip: false };
        let said = |off: f64| why_picked(8.0, bevel, &[Vec3::new(6.9, 5.0, -1.0 - off)]);
        assert!(said(0.3).is_some_and(|w| w.contains("(6.900, 5.000, -1.300)")));
        assert_eq!(said(0.1), None);
        assert_eq!(said(0.0), None);
    }

    /// The shelf over the V, the two and their legs widening from y = 5 ± 2 at x = 10 to 5 ± (2 +
    /// 0.15(10 − x)) at x < 10. The right round of 1 runs out to those sides, 5.193 back from the
    /// seam, so it covers a pick at (5.5, 7.4), 4.5 back and past the seam's end at y = 7, and not
    /// one at (4.5, 7.4), 5.5 back.
    #[test]
    fn a_blend_covers_what_lies_past_the_seams_end_beside_an_oblique_side() {
        let wide = |x: f64| 2.0 + 0.15 * (10.0 - x);
        let strip = |(xa, za): (f64, f64), (xb, zb): (f64, f64)| {
            flat(&[(xa, 5.0 - wide(xa), za), (xb, 5.0 - wide(xb), zb), (xb, 5.0 + wide(xb), zb), (xa, 5.0 + wide(xa), za)], None)
        };
        let shelf = |right: f64| strip((-1.5, -1.0), (right, -1.0));
        let (left, leg) = (strip((-1.5, -1.0), (0.0, -5.0)), strip((0.0, -5.0), (10.0, -1.0)));
        let said = |x: f64| why_of(&shelf(8.0), &shelf(10.0), &[&left, &leg], SeamSize::Round(1.0), &[Vec3::new(x, 7.4, -1.0)]);
        assert!(said(5.5).is_some_and(|w| w.contains("(5.500, 7.400, -1.000)")));
        assert_eq!(said(4.5), None);
    }

    /// A right wall square to the shelf at x = 10, 2 deep at y = 2 and 1 deep at y = 8: a round of r
    /// takes r of it, so 0.95 fits all along, and 1.1 fits up to y = 7.4 but not at the end.
    #[test]
    fn a_blend_must_have_room_up_to_the_ends_of_its_seam() {
        let left = flat(&[(-1.5, 2.0, -1.0), (-1.5, 8.0, -1.0), (-1.5, 8.0, -6.0), (-1.5, 2.0, -6.0)], None);
        let right = flat(&[(10.0, 2.0, -1.0), (10.0, 8.0, -1.0), (10.0, 8.0, -2.0), (10.0, 2.0, -3.0)], None);
        let floor = flat(&[(-1.5, 2.0, -6.0), (-1.5, 8.0, -6.0), (4.0, 8.0, -6.0), (4.0, 2.0, -6.0)], None);
        let foot = flat(&[(4.0, 2.0, -6.0), (4.0, 8.0, -6.0), (10.0, 2.0, -3.0)], None);
        let slope = flat(&[(4.0, 8.0, -6.0), (10.0, 8.0, -2.0), (10.0, 2.0, -3.0)], None);
        let said = |r: f64| why_of(&shelf(8.0), &shelf(10.0), &[&left, &floor, &foot, &slope, &right], SeamSize::Round(r), &[]);
        assert_eq!(said(0.95), None);
        assert!(said(1.1).is_some_and(|w| w.contains("has no room")));
    }

    /// A hole in the V's right leg, well below the round's strip on it (5.193 of its 10.770): no blend
    /// is made on a surface's face with a hole in it yet, so the right side is left.
    #[test]
    fn a_face_with_a_hole_takes_no_blend() {
        let hole = [(2.0, 4.0, -4.2), (3.0, 4.0, -3.8), (3.0, 5.0, -3.8), (2.0, 5.0, -4.2)];
        let left = flat(&[(-1.5, 2.0, -1.0), (0.0, 2.0, -5.0), (0.0, 8.0, -5.0), (-1.5, 8.0, -1.0)], None);
        let leg = |hole| flat(&[(0.0, 2.0, -5.0), (10.0, 2.0, -1.0), (10.0, 8.0, -1.0), (0.0, 8.0, -5.0)], hole);
        let said = |hole| why_of(&shelf(8.0), &shelf(10.0), &[&left, &leg(hole)], SeamSize::Round(1.0), &[]);
        assert_eq!(said(None), None);
        assert!(said(Some(&hole[..])).is_some_and(|w| w.contains("beside a face with a hole in it")));
    }

    /// The V's left leg, y 2…8, and `right`.
    fn wide_vee(right: &Body) -> Vec<Body> {
        vec![flat(&[(-1.5, 2.0, -1.0), (0.0, 2.0, -5.0), (0.0, 8.0, -5.0), (-1.5, 8.0, -1.0)], None), right.clone()]
    }

    /// The right leg has a slot in from its side at y = 8, z = −4.2 (x = 2) to −2.6 (x = 6), whose
    /// arm, y 3.7…4.3, comes up to x = 6: 4√29/5 = 4.308 from the seam down the leg. The slot is part
    /// of the leg's outline, no hole. A round of r touches the leg 5.193r from the seam: 4.154 at
    /// 0.8, short of the slot, and 4.674 at 0.9, where the line it touches along crosses the arm,
    /// between y = 3.7 and 4.3 alone.
    #[test]
    fn a_blend_has_no_room_across_a_narrow_slot_in_a_face() {
        let at = |x: f64, y: f64| (x, y, 0.4 * x - 5.0);
        let slotted = flat(
            &[
                at(0.0, 2.0),
                at(10.0, 2.0),
                at(10.0, 8.0),
                at(3.0, 8.0),
                at(3.0, 4.3),
                at(6.0, 4.3),
                at(6.0, 3.7),
                at(2.0, 3.7),
                at(2.0, 8.0),
                at(0.0, 8.0),
            ],
            None,
        );
        let below = wide_vee(&slotted);
        let below: Vec<&Body> = below.iter().collect();
        let said = |r: f64| why_of(&shelf(8.0), &shelf(10.0), &below, SeamSize::Round(r), &[]);
        assert_eq!(said(0.8), None);
        assert!(said(0.9).is_some_and(|w| w.contains("has no room")));
    }

    /// Both legs narrow from 6 wide at the shelf to 1 at the bottom, about y = 5. A round of 1 still
    /// takes 5.193 of the shelf at the right, up to its side at y = 8, where the ball has run off the
    /// leg: a pick at y = 7.9 is covered 5.0 from the corner and clear 5.4 from it.
    #[test]
    fn a_blend_covers_a_pick_beside_a_face_that_narrows_away_from_the_seam() {
        let left = flat(&[(-1.5, 2.0, -1.0), (0.0, 4.5, -5.0), (0.0, 5.5, -5.0), (-1.5, 8.0, -1.0)], None);
        let right = flat(&[(0.0, 4.5, -5.0), (10.0, 2.0, -1.0), (10.0, 8.0, -1.0), (0.0, 5.5, -5.0)], None);
        let said = |x: f64| why_of(&shelf(8.0), &shelf(10.0), &[&left, &right], SeamSize::Round(1.0), &[Vec3::new(x, 7.9, -1.0)]);
        assert!(said(5.0).is_some_and(|w| w.contains("(5.000, 7.900, -1.000)")));
        assert_eq!(said(4.6), None);
    }

    /// A shelf z = −1 from x = −3/2 to `right`, whose side at y = 8 leans back from x = 10 by a tenth
    /// to its widest at x = `to`, and from there runs back to y = 8 at x = −3/2.
    fn leaning_shelf(right: f64, to: f64) -> Body {
        let side = |x: f64| 8.0 + 0.1 * (10.0 - x);
        flat(&[(-1.5, 2.0, -1.0), (right, 2.0, -1.0), (right, side(right), -1.0), (to, side(to), -1.0), (-1.5, 8.0, -1.0)], None)
    }

    /// The right leg from the bottom, y 2…8, up to x = 10, its side at y = 8 leaning back as the shelf's
    /// does to its widest at x = `to`; square with none.
    fn leaning_leg(to: Option<f64>) -> Body {
        let at = |x: f64, y: f64| (x, y, 0.4 * x - 5.0);
        let mut round = vec![at(0.0, 2.0), at(10.0, 2.0), at(10.0, 8.0)];
        round.extend(to.map(|x| at(x, 8.0 + 0.1 * (10.0 - x))));
        round.push(at(0.0, 8.0));
        flat(&round, None)
    }

    /// Past the right seam's end at y = 8, where the leg's side is square and the shelf's leans back, a
    /// blend runs out to the shelf's side where that leads as far back as the blend touches the shelf:
    /// 5.193 for a round of 1, so x = 4.807, and x = 6.5 for a bevel of 3.5. Then it covers a pick at
    /// (7, 8.2), 3 from the seam's line. A side that ends before is not met: the blend ends square to
    /// the seam and leaves the pick clear.
    #[test]
    fn a_blend_runs_out_to_a_side_that_leads_back_past_its_contact() {
        let said = |size: SeamSize, to: f64| {
            let below = wide_vee(&leaning_leg(None));
            let below: Vec<&Body> = below.iter().collect();
            why_of(&leaning_shelf(8.0, to), &leaning_shelf(10.0, to), &below, size, &[Vec3::new(7.0, 8.2, -1.0)])
        };
        let bevel = SeamSize::Bevel { distance: 3.5, side: None, flip: false };
        for (size, ends, on) in [(SeamSize::Round(1.0), 5.0, 4.0), (bevel, 6.6, 6.0)] {
            assert_eq!(said(size, ends), None, "{size:?}");
            assert!(said(size, on).is_some_and(|w| w.contains("(7.000, 8.200, -1.000)")), "{size:?}");
        }
    }

    /// The same with both sides leaning back: a round of 1 (x = 4.807) runs out to the two where both
    /// lead past x = 4.807, and has no end where one of them stops at x = 5.5.
    #[test]
    fn a_blend_has_no_end_between_two_leaning_sides_it_does_not_both_meet() {
        let said = |shelf: f64, leg: f64| {
            let below = wide_vee(&leaning_leg(Some(leg)));
            let below: Vec<&Body> = below.iter().collect();
            why_of(&leaning_shelf(8.0, shelf), &leaning_shelf(10.0, shelf), &below, SeamSize::Round(1.0), &[])
        };
        assert_eq!(said(4.0, 4.0), None);
        for (shelf, leg) in [(5.5, 5.5), (4.0, 5.5), (5.5, 4.0)] {
            assert!(said(shelf, leg).is_some_and(|w| w.contains("can't end partway along")), "{shelf} {leg}");
        }
    }
}
