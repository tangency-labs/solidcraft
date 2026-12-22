//! Tests of a match on a sheet of several faces (#36287): the other faces stay, joined to the
//! rebuilt one where its boundary still meets them, and nothing is lost without a word.

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use super::*;
use crate::bridge::Continuity;
use crate::matchsurf::match_surface_with_warning;

const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
    Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)])
}

/// A `w` × `h` plane face, its corner at `origin`, `w` along `x` and `h` along `y`.
fn face(origin: Vec3, x: Vec3, y: Vec3, w: f64, h: f64) -> Body {
    crate::patch_region(&Plane { origin, x, y }, &Region2 { outer: rect(0.0, 0.0, w, h), holes: vec![] }).unwrap()
}

/// The 10 × 10 face in XY from (0, 0) that the matches rebuild: its edge x = 10 moves.
fn floor() -> Body {
    face(Vec3::ZERO, X, Y, 10.0, 10.0)
}

/// The target of most tests: the plane face over x ∈ [`x`, 30], y ∈ [0, 10] of XY.
fn target_from(x: f64) -> Body {
    face(v(x, 0.0, 0.0), X, Y, 30.0 - x, 10.0)
}

/// `bodies` sewn into one sheet that shares `shared` edges.
fn sewn_up(bodies: &[&Body], shared: usize) -> Body {
    let out = crate::stitch(bodies, 1e-6).unwrap();
    assert_eq!(shared_count(&out), shared, "the sheet as sewn");
    out
}

/// How many edges two faces of `b` share.
fn shared_count(b: &Body) -> usize {
    b.record().edges.iter().filter(|e| e.uses.len() == 2 && e.uses[0].face != e.uses[1].face).count()
}

fn area(b: &Body) -> f64 {
    crate::measure(b).unwrap().area
}

/// Face `f` of `b` as a body of its own.
fn alone(b: &Body, f: usize) -> Body {
    crate::surfaces::taken(b, b.record(), &[(f, false)]).unwrap()
}

/// `sheet` matched G1 at the face under `pick` to `target`'s edge at `edge`, checked for what holds
/// of every match: each face of the sheet is a face of the result once, the picked one modified
/// and every other kept with its own area (1e-9 relative); the sewn edges are held within the
/// tolerance of a record check. Gives the result, the rebuilt face's area and the warning.
fn matched(sheet: &Body, pick: Vec3, target: &Body, edge: Vec3) -> (Body, f64, Option<String>) {
    let picked = sheet.face_at(pick, 1e-6).expect("the pick is on a face");
    let (out, warning) = match_surface_with_warning(sheet, &[pick], target, &[edge], Continuity::G1).unwrap();
    println!("{} faces, {} edges, {} shared, {} mm², warning {warning:?}", out.face_count(), out.edge_count(), shared_count(&out), area(&out));
    let of = origins(&out).unwrap();
    let mut sorted = of.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..sheet.face_count()).collect::<Vec<_>>(), "every face once");
    let history = out.history().unwrap();
    assert_eq!(history.operands, 2, "over the body and the target");
    let mut rebuilt = 0.0;
    for (i, (&f, prov)) in of.iter().zip(&history.faces).enumerate() {
        let now = area(&alone(&out, i));
        if f == picked {
            assert_eq!(prov.change, Change::Modified);
            rebuilt = now;
        } else {
            assert_eq!(prov.change, Change::Kept);
            let was = area(&alone(sheet, f));
            assert!((now - was).abs() <= 1e-9 * was, "face {f} kept its shape: {now} vs {was}");
        }
    }
    (out, rebuilt, warning)
}

/// #36287, the issue's sheet: the floor and an upright 10 × 10 face on its edge x = 0, 200 mm², the
/// floor's edge x = 10 matched to x = 15. The rebuilt surface between two coplanar boundaries that
/// leave along the plane is that plane over x ∈ [0, 15]: 150 mm². The upright face stays, still
/// joined at x = 0: 2 faces, 4 + 4 − 1 = 7 edges, one shared. 0.69.0 gave one face of 150 mm².
#[test]
fn a_match_keeps_the_face_at_the_side_it_keeps() {
    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 10.0, 10.0)], 1);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, None);
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (7, 1));
}

/// The upright face on the floor's edge y = 0, a side the match rebuilds, now y = 0 from x = 0 to
/// 15. It is split where the upright's edge ends, joined to all of that edge and free over
/// x ∈ [10, 15]: the floor's 4 sides and 1 more piece, and the upright's 3 others, 8 edges, one
/// shared. Nothing came apart, so no warning.
#[test]
fn a_longer_side_stays_joined_along_the_whole_old_edge() {
    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, X, Z, 10.0, 10.0)], 1);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, None);
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (8, 1));
}

/// The same sheet with the floor's edge x = 10 pulled in to x = 9 (90 mm²): the side y = 0 now ends
/// at x = 9, so the upright's edge is split there, joined over x ∈ [0, 9] and open over
/// x ∈ [9, 10]: the floor's 4 sides, and the upright's 3 others and that piece, 8 edges, one
/// shared; and the warning names the face.
#[test]
fn a_shorter_side_stays_joined_as_far_as_it_runs_and_says_so() {
    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, X, Z, 10.0, 10.0)], 1);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(9.0), v(9.0, 5.0, 0.0));
    assert_eq!(warning, Some(came_apart(1)));
    assert!((rebuilt - 90.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (8, 1));
}

/// The upright face on the matched edge x = 10 itself: that edge moves to x = 15 by request, so the
/// upright can't stay joined. It is kept where it was, a part of its own in the body (4 + 4 edges,
/// none shared), and the warning says so, once: the floor now passes along the edge it left, which
/// is no crossing of its own.
#[test]
fn a_face_on_the_matched_edge_is_kept_apart_and_said() {
    let sheet = sewn_up(&[&floor(), &face(v(10.0, 0.0, 0.0), Y, Z, 10.0, 10.0)], 1);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, Some(came_apart(1)));
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (8, 0));
}

/// A ring of four 10 × 10 walls (12 edges: 4 at the bottom, 4 at the top, 4 uprights, those shared),
/// the top of the wall y = 0 matched to the coplanar edge z = 15. Both sides the match rebuilds are
/// joined to the walls beside them, over z ∈ [0, 10], and free above: 150 + 3·100 mm² and 12 + 2
/// edges, 4 shared.
#[test]
fn a_wall_of_a_closed_ring_stays_joined_on_both_sides() {
    let segs = rect(0.0, 0.0, 10.0, 10.0).segs;
    let ring = crate::extrude_sheet(&Plane::XY, &[segs], 0.0, 10.0).unwrap();
    assert_eq!((ring.face_count(), ring.edge_count(), shared_count(&ring)), (4, 12, 4));
    let target = face(v(0.0, 0.0, 15.0), X, Z, 10.0, 10.0);
    let (out, rebuilt, warning) = matched(&ring, v(5.0, 0.0, 5.0), &target, v(5.0, 0.0, 15.0));
    assert_eq!(warning, None);
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (14, 4));
}

/// The floor's kept side x = 0 in two edges, each shared with an upright 5 × 10 face, the uprights
/// joined to each other. The match builds that side as one edge, split again where the uprights
/// meet: as many edges as before (5 + 3 + 3 − 1 = 10), 3 shared.
#[test]
fn a_kept_side_shared_with_two_faces_stays_joined_to_both() {
    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 5.0, 10.0), &face(v(0.0, 5.0, 0.0), Y, Z, 5.0, 10.0)], 3);
    assert_eq!(sheet.edge_count(), 10);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, None);
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (10, 3));
}

/// A tube (closed, with a seam) standing on the rim of a Ø4 hole in the floor. The hole is cut again
/// where it was on the rebuilt plane, 150 − 4π mm² (its rim within the cut's tolerance, a millionth
/// of the ~20 mm size, so the area within 4π·2e-5 < 1e-3), and the tube stays joined all round it:
/// as many edges as before.
#[test]
fn a_tube_on_a_holes_rim_stays_joined() {
    let hole = Loop2::circle(Vec2::new(5.0, 5.0), 2.0);
    let tube = crate::extrude_sheet(&Plane::XY, &[hole.segs.clone()], 0.0, 10.0).unwrap();
    let plate = crate::patch_region(&Plane::XY, &Region2 { outer: rect(0.0, 0.0, 10.0, 10.0), holes: vec![hole] }).unwrap();
    let sheet = crate::stitch(&[&plate, &tube], 1e-6).unwrap();
    let shared = shared_count(&sheet);
    assert!(shared > 0, "the tube is sewn to the rim");
    let (out, rebuilt, warning) = matched(&sheet, v(1.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, None);
    assert!((rebuilt - (150.0 - 4.0 * std::f64::consts::PI)).abs() < 1e-3, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (sheet.edge_count(), shared));
}

/// `sheet` whose wall under `pick` stands on the disc or floor beside it and whose top at z = 10 is
/// matched to `target`'s edge at z = 15 straight above: the wall is rebuilt to 1.5 times its height
/// and area. Its kept side is built within the sewing distance of the edge it stands on, ten times
/// the sheet's tolerance, so its area is within that distance times the top's and the bottom's
/// length, `rim` each; and it is still sewn to what it stands on, nothing said.
fn stands_on_its_curved_side(sheet: &Body, pick: Vec3, target: &Body, edge: Vec3, rim: f64) {
    let was = area(&alone(sheet, sheet.face_at(pick, 1e-6).unwrap()));
    let shared = shared_count(sheet);
    assert_eq!(shared, 1, "the wall is sewn to what it stands on");
    let (out, rebuilt, warning) = matched(sheet, pick, target, edge);
    assert_eq!(warning, None);
    assert!((rebuilt - 1.5 * was).abs() < 2.0 * rim * 10.0 * sheet.tolerance(), "{rebuilt} for {was}");
    assert_eq!(shared_count(&out), shared);
}

/// A full round kept side: a tube of radius 10 standing on a disc. Through 33 stations the side is
/// up to 4e-4 mm off the circle beside its ends, more than the sewing takes; it is built through
/// more until it is near enough.
#[test]
fn a_full_round_kept_side_stays_joined() {
    let circle = Loop2::circle(Vec2::new(0.0, 0.0), 10.0);
    let wall = |z0: f64, z1: f64| crate::extrude_sheet(&Plane::XY, &[circle.segs.clone()], z0, z1).unwrap();
    let disc = crate::patch_region(&Plane::XY, &Region2 { outer: circle.clone(), holes: vec![] }).unwrap();
    let sheet = crate::stitch(&[&disc, &wall(0.0, 10.0)], 1e-6).unwrap();
    stands_on_its_curved_side(&sheet, v(-10.0, 0.0, 5.0), &wall(15.0, 25.0), v(-10.0, 0.0, 15.0), 20.0 * std::f64::consts::PI);
}

/// A wavy kept side: a wall swept from the cubic (0, 0), (5, 25), (15, −25), (20, 0) (an S about the
/// line y = 0) standing on a floor cut along it. The cubic is under 40 mm long.
#[test]
fn a_wavy_kept_side_stays_joined() {
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let wave = Seg2::Cubic { p0: p(0.0, 0.0), p1: p(5.0, 25.0), p2: p(15.0, -25.0), p3: p(20.0, 0.0) };
    let back = Seg2::Cubic { p0: p(20.0, 0.0), p1: p(15.0, -25.0), p2: p(5.0, 25.0), p3: p(0.0, 0.0) };
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let outer = Loop2 { segs: vec![line(p(0.0, -20.0), p(20.0, -20.0)), line(p(20.0, -20.0), p(20.0, 0.0)), back, line(p(0.0, 0.0), p(0.0, -20.0))] };
    let floor = crate::patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    let wall = |z0: f64, z1: f64| crate::extrude_sheet(&Plane::XY, &[vec![wave]], z0, z1).unwrap();
    let sheet = crate::stitch(&[&floor, &wall(0.0, 10.0)], 1e-6).unwrap();
    // the cubic at its middle parameter is (10, 0)
    stands_on_its_curved_side(&sheet, v(10.0, 0.0, 5.0), &wall(15.0, 25.0), v(10.0, 0.0, 15.0), 40.0);
}

/// A side the match makes longer runs along the free edge of a face it did not share an edge with:
/// the wall on y = 0 is two faces, over x ∈ [0, 10] and [10, 20], and the floor, rebuilt to x = 15,
/// meets the second over x ∈ [10, 15]. It is sewn there too, the second face's edge split at 15:
/// 3 shared edges (the floor's two and the one between the walls), and nothing is crossed.
#[test]
fn a_longer_side_is_sewn_to_the_next_face_it_runs_along() {
    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, X, Z, 10.0, 10.0), &face(v(10.0, 0.0, 0.0), X, Z, 10.0, 10.0)], 2);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, None);
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!(shared_count(&out), 3);
}

/// Picks on both of two coplanar faces have one nearest surface, as 0.69.0 read them: they still
/// build, on that surface's face (the first), rather than being refused as two faces.
#[test]
fn picks_across_coplanar_faces_still_build() {
    let sheet = sewn_up(&[&floor(), &face(v(-10.0, 0.0, 0.0), X, Y, 10.0, 10.0)], 1);
    let first = sheet.face_at(v(5.0, 5.0, 0.0), 1e-6).unwrap();
    assert_eq!(first, 0, "the floor is the first face");
    let picks = [v(5.0, 5.0, 0.0), v(-5.0, 5.0, 0.0)];
    let (out, _) = match_surface_with_warning(&sheet, &picks, &target_from(15.0), &[v(15.0, 5.0, 0.0)], Continuity::G1).unwrap();
    assert!((area(&out) - 250.0).abs() < 1e-6, "{}", area(&out));
    // but on faces of two surfaces they name two faces
    let bent = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 10.0, 10.0)], 1);
    let refused = match_surface_with_warning(&bent, &[v(5.0, 5.0, 0.0), v(0.0, 5.0, 5.0)], &target_from(15.0), &[v(15.0, 5.0, 0.0)], Continuity::G1);
    assert!(refused.unwrap_err().to_string().contains("different faces"));
}

/// A sheet the sewing refuses: here the "rebuilt" face is the upright neighbour's own copy, which
/// cannot be sewn to it. Every face is still there, side by side, and the note gives the reason.
#[test]
fn a_face_that_cannot_be_sewn_back_is_kept_beside_and_said() {
    let upright = face(Vec3::ZERO, Y, Z, 10.0, 10.0);
    let sheet = sewn_up(&[&floor(), &upright], 1);
    let f = sheet.face_at(v(5.0, 5.0, 0.0), 1e-6).unwrap();
    let (out, notes) = put_back(&sheet, &target_from(15.0), f, &upright, false).unwrap();
    println!("{} faces, {} shared, {notes:?}", out.face_count(), shared_count(&out));
    assert_eq!((out.face_count(), shared_count(&out)), (2, 0));
    assert!(notes.first().is_some_and(|n| n.starts_with("the rebuilt face could not be joined to the faces next to it (")), "{notes:?}");
}

/// Two faces apart in one body (as Surface Offset keeps them): the one the match does not touch
/// stays, still apart, with no warning, since they shared no edge.
#[test]
fn a_face_apart_from_the_rebuilt_one_stays_apart() {
    let pieces = [floor(), face(v(0.0, 0.0, 20.0), X, Y, 10.0, 10.0)].map(|b| (b.record().clone(), vec![crate::record::generated(Vec::new())]));
    let sheet = sheet_of(pieces.to_vec(), false, &[]).unwrap();
    assert_eq!((sheet.face_count(), shared_count(&sheet)), (2, 0));
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, None);
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (8, 0));
}

/// Two faces on one plane, over x ∈ [−10, 0] and [0, 10], in either order: the pick at (5, 5) is on
/// the second, though the first's plane passes through it as well. That one is rebuilt, 150 mm², and
/// the other stays joined at x = 0. 0.69.0 took whichever face came first and gave 250 mm².
#[test]
fn a_pick_on_one_of_two_coplanar_faces_rebuilds_that_one() {
    let other = face(v(-10.0, 0.0, 0.0), X, Y, 10.0, 10.0);
    for sheet in [sewn_up(&[&floor(), &other], 1), sewn_up(&[&other, &floor()], 1)] {
        let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
        assert_eq!(warning, None);
        assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
        assert_eq!((out.edge_count(), shared_count(&out)), (7, 1));
    }
}

/// A target that faces down. Alone, the rebuilt face takes the target's sense; in a sheet it keeps
/// the sheet's, so all its faces face one way (Thicken and Offset read that): the normal of the
/// floor, up before, is up after, and no two faces of the result face apart.
#[test]
fn a_rebuilt_face_faces_as_its_sheet_does() {
    let down = face(v(15.0, 10.0, 0.0), X, v(0.0, -1.0, 0.0), 15.0, 10.0);
    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 10.0, 10.0)], 1);
    let up = |b: &Body, f: usize| {
        let r = b.record();
        let s = solidcore_ops::eval_surface::ExactSurface::new(r.faces[f].parameters()).unwrap();
        let uv = s.project(v(5.0, 5.0, 0.0), None, f64::INFINITY).unwrap();
        let (_, su, sv) = s.derivs(uv[0], uv[1]).unwrap();
        (su.cross(sv).z > 0.0) == crate::surfaces::face_sides(r)[f]
    };
    let before = up(&sheet, sheet.face_at(v(5.0, 5.0, 0.0), 1e-6).unwrap());
    let (out, _, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &down, v(15.0, 5.0, 0.0));
    assert_eq!(warning, None);
    assert_eq!(solidcore_ops::record_check::faces_facing_apart(out.kernel_record()), None);
    assert_eq!(up(&out, out.face_at(v(5.0, 5.0, 0.0), 1e-6).unwrap()), before);
}

/// An upright face across the way, at x = 12 from z = −5 to 5, in the body but joined to nothing:
/// the floor rebuilt to x = 15 passes through it. The match is made (0.69.0 made it), all three
/// faces kept, and the warning says the two cross.
#[test]
fn a_rebuilt_face_that_crosses_another_says_so() {
    let sewn = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 10.0, 10.0)], 1);
    let across = face(v(12.0, 0.0, -5.0), Y, Z, 10.0, 10.0);
    let pieces = [sewn, across].map(|b| {
        let faces = vec![crate::record::generated(Vec::new()); b.face_count()];
        (b.record().clone(), faces)
    });
    let sheet = sheet_of(pieces.to_vec(), false, &[]).unwrap();
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning.as_deref(), Some("the rebuilt face crosses or ends on another face of the body"));
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (11, 1));
}

/// Two faces sewn 5e-5 mm apart: their shared edge's own tolerance is that wide, more than the
/// sheet's sewing distance, and the rebuilt face is sewn back within it.
#[test]
fn faces_sewn_within_a_wide_edge_stay_joined() {
    let gap = 5e-5;
    let sheet = crate::stitch(&[&floor(), &face(v(-gap, 0.0, 0.0), Y, Z, 10.0, 10.0)], 1e-4).unwrap();
    assert_eq!(shared_count(&sheet), 1);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, None);
    assert!((rebuilt - 150.0).abs() < 10.0 * 2.0 * gap, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (7, 1));
}

/// A long strip of 200 faces, each 1 mm wide, the last matched: 201 mm² with every face kept and the
/// 199 edges between them shared. Printed: the time the sheet's other faces take.
#[test]
fn a_strip_of_many_faces_keeps_them_all() {
    let strips: Vec<Body> = (0..200).map(|i| face(v(i as f64, 0.0, 0.0), X, v(0.0, 0.6, 0.8), 1.0, 1.0)).collect();
    let sheet = sewn_up(&strips.iter().collect::<Vec<_>>(), 199);
    let target = face(v(201.0, 0.0, 0.0), X, v(0.0, 0.6, 0.8), 1.0, 1.0);
    let t = std::time::Instant::now();
    let (out, rebuilt, warning) = matched(&sheet, v(199.5, 0.3, 0.4), &target, v(201.0, 0.3, 0.4));
    println!("200 faces: matched and checked in {:?}", t.elapsed());
    assert_eq!(warning, None);
    assert!((rebuilt - 2.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!(shared_count(&out), 199);
}

/// A match on a sheet of several faces cancelled at any of its polls either ends in the cancellation
/// or was past its last poll and is the whole answer: a stop is never read as "could not be
/// checked", nor as a sewing refused. The polls tried are spread over the run, the last ones each.
#[test]
fn a_cancelled_match_is_an_error_not_a_warning() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CancelAt {
        polls: AtomicUsize,
        limit: usize,
    }
    impl crate::watch::Watch for CancelAt {
        fn cancelled(&self) -> bool {
            self.polls.fetch_add(1, Ordering::Relaxed) >= self.limit
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }

    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 10.0, 10.0)], 1);
    let run = |limit: usize| {
        let watch = Arc::new(CancelAt { polls: AtomicUsize::new(0), limit });
        let out = crate::watch::watching(watch.clone(), || {
            match_surface_with_warning(&sheet, &[v(5.0, 5.0, 0.0)], &target_from(15.0), &[v(15.0, 5.0, 0.0)], Continuity::G1)
        });
        (out, watch.polls.load(Ordering::Relaxed))
    };
    let (whole, polls) = run(usize::MAX);
    assert_eq!(whole.unwrap().1, None);
    assert!(polls > 0, "the match polls its watch");
    let tried = (0..16).map(|k| polls * k / 16).chain(polls.saturating_sub(8)..polls);
    for limit in tried {
        match run(limit).0 {
            Err(e) => assert!(stops(&e) || e.to_string().contains("cancelled"), "poll {limit} of {polls}: {e}"),
            Ok((out, warning)) => {
                assert_eq!((out.face_count(), warning), (2, None), "poll {limit} of {polls}");
            }
        }
    }
}
