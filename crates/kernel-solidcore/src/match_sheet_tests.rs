//! Tests of a match on a sheet of several faces (#36287): the other faces stay, joined to the
//! rebuilt one where its boundary still meets them, and nothing is lost without a word.

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::Vec3Geom;

use super::*;
use crate::bridge::Continuity;
use crate::matchsurf::{CurveMeets, match_surface_to_curve, match_surface_with_warning};
use crate::rigor::{Rigor, with_rigor};
use crate::surfaces::sheet_of;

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
/// tolerance of a record check; and the warning says that the faces joined to the rebuilt one were
/// turned over exactly where their normals did ([`TURNED`]). Gives the result, the rebuilt face's
/// area and the warning without that.
fn matched(sheet: &Body, pick: Vec3, target: &Body, edge: Vec3) -> (Body, f64, Option<String>) {
    matched_within(sheet, pick, target, edge, 0.0)
}

/// [`matched`], a kept face's area allowed to differ by `slack` mm² too: sewn along a curved edge,
/// it may take the rebuilt side's curve for its own, within the sewing distance.
fn matched_within(sheet: &Body, pick: Vec3, target: &Body, edge: Vec3, slack: f64) -> (Body, f64, Option<String>) {
    let picked = sheet.face_at(pick, 1e-6).expect("the pick is on a face");
    let (out, warning) = match_surface_with_warning(sheet, &[pick], target, &[edge], Continuity::G1, true, true).unwrap();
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
            assert!((now - was).abs() <= (1e-9 * was).max(slack), "face {f} kept its shape: {now} vs {was}");
        }
    }
    let said: Vec<&str> = warning.iter().flat_map(|w| w.split("; ")).collect();
    let now = of.iter().position(|f| *f == picked).unwrap();
    for g in neighbours(out.record(), now) {
        let e = &out.record().edges[shared_edges(out.record(), now, g)[0]];
        let c = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).unwrap();
        let p = c.point(0.4 * e.interval[0] + 0.6 * e.interval[1]).unwrap();
        let over = normal(&out, g, p).dot(normal(sheet, of[g], p)) < 0.0;
        assert_eq!(said.contains(&TURNED), over, "face {} turned over: {warning:?}", of[g]);
    }
    let rest: Vec<&str> = said.into_iter().filter(|s| *s != TURNED).collect();
    (out, rebuilt, (!rest.is_empty()).then(|| rest.join("; ")))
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
/// upright can't stay joined. It is kept where it was, a part of its own in the body, none of its
/// edges shared, and the warning says so, once: the floor now passes along the edge it left, which
/// is no crossing of its own. The upright's two corners there, (10, 0) and (10, 10), lie on the
/// floor's sides y = 0 and y = 10, now 15 long, and the sewing splits an edge where another piece's
/// corner lies on it: 4 + 2 edges of the floor and the upright's 4.
#[test]
fn a_face_on_the_matched_edge_is_kept_apart_and_said() {
    let sheet = sewn_up(&[&floor(), &face(v(10.0, 0.0, 0.0), Y, Z, 10.0, 10.0)], 1);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, Some(came_apart(1)));
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (10, 0));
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
    let tube = crate::extrude_sheet(&Plane::XY, std::slice::from_ref(&hole.segs), 0.0, 10.0).unwrap();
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
/// and area. Its kept side is built within the sewing distance d of the edge it stands on, ten
/// times the sheet's tolerance. A curve within d of another that turns through `turn` radians in all
/// is as long to d·`turn` (the first variation of length), so the wall, 15 high, has its area to
/// 15·d·`turn`; and the face it stands on, sewn along that edge of length `rim`, has its own to
/// d·`rim`. The wall is still sewn to it, nothing said.
fn stands_on_its_curved_side(sheet: &Body, pick: Vec3, target: &Body, edge: Vec3, rim: f64, turn: f64) {
    let d = 10.0 * sheet.tolerance();
    let was = area(&alone(sheet, sheet.face_at(pick, 1e-6).unwrap()));
    let shared = shared_count(sheet);
    assert_eq!(shared, 1, "the wall is sewn to what it stands on");
    let (out, rebuilt, warning) = matched_within(sheet, pick, target, edge, d * rim);
    assert_eq!(warning, None);
    assert!((rebuilt - 1.5 * was).abs() < 15.0 * d * turn, "{rebuilt} for {was}");
    assert_eq!(shared_count(&out), shared);
}

/// A full round kept side: a tube of radius 10 standing on a disc. Through 33 stations the side is
/// up to 4e-4 mm off the circle beside its ends, more than the sewing takes; it is built through
/// more until it is near enough.
#[test]
fn a_full_round_kept_side_stays_joined() {
    let circle = Loop2::circle(Vec2::new(0.0, 0.0), 10.0);
    let wall = |z0: f64, z1: f64| crate::extrude_sheet(&Plane::XY, std::slice::from_ref(&circle.segs), z0, z1).unwrap();
    let disc = crate::patch_region(&Plane::XY, &Region2 { outer: circle.clone(), holes: vec![] }).unwrap();
    let sheet = crate::stitch(&[&disc, &wall(0.0, 10.0)], 1e-6).unwrap();
    let turn = 2.0 * std::f64::consts::PI;
    stands_on_its_curved_side(&sheet, v(-10.0, 0.0, 5.0), &wall(15.0, 25.0), v(-10.0, 0.0, 15.0), 10.0 * turn, turn);
}

/// The cubic (0, 0), (5, h), (15, −h), (20, 0), an S about the line y = 0 through (10, 0), `k` times
/// as large.
fn wave(k: f64, h: f64) -> [Vec2; 4] {
    [(0.0, 0.0), (5.0, h), (15.0, -h), (20.0, 0.0)].map(|(x, y)| Vec2::new(k * x, k * y))
}

/// The wall standing on [`wave`] from `z0` to `z1`.
fn wavy_wall(k: f64, h: f64, z0: f64, z1: f64) -> Body {
    let [p0, p1, p2, p3] = wave(k, h);
    crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Cubic { p0, p1, p2, p3 }]], z0, z1).unwrap()
}

/// A floor from y = −20 `k` up to [`wave`], and the wall standing on that side from z = 0 to 10.
fn wall_on_a_wavy_floor(k: f64, h: f64) -> Body {
    let [p0, p1, p2, p3] = wave(k, h);
    let (left, right) = (Vec2::new(0.0, k * -20.0), Vec2::new(k * 20.0, k * -20.0));
    let back = Seg2::Cubic { p0: p3, p1: p2, p2: p1, p3: p0 };
    let outer = Loop2 { segs: vec![Seg2::Line { a: left, b: right }, Seg2::Line { a: right, b: p3 }, back, Seg2::Line { a: p0, b: left }] };
    let floor = crate::patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    crate::stitch(&[&floor, &wavy_wall(k, h, 0.0, 10.0)], 1e-6).unwrap()
}

/// Wavy kept sides, each a wall on a floor cut along [`wave`]. Their length and the angle they turn
/// through are ∫|c′| and ∫|c′ × c″|/|c′|² of the cubic, integrated (h = 25: 36.8 mm and 4.81
/// radians). Each rebuilt side runs beside its edge, within the distance it is sewn at. Read apart
/// like that, wall and floor may not be checked for crossing: 0.69.2 matches the wall alone, its
/// side through 33 stations, and its Intersection Curve of that wall and the floor refuses one way
/// or both for each h here ("empty parameter interval", ...), and finds nothing once they are sewn.
#[test]
fn a_wavy_kept_side_stays_joined() {
    for (h, rim, turn) in [(25.0, 36.81, 4.81), (10.0, 23.97, 3.4), (12.0, 25.4, 3.71), (16.0, 28.58, 4.18), (22.0, 33.95, 4.64), (30.0, 41.76, 5.03)]
    {
        println!("h = {h}");
        // the cubic at its middle parameter is (10, 0)
        stands_on_its_curved_side(&wall_on_a_wavy_floor(1.0, h), v(10.0, 0.0, 5.0), &wavy_wall(1.0, h, 15.0, 25.0), v(10.0, 0.0, 15.0), rim, turn);
    }
}

/// The cylinder face over the arc of radius `r` about (`x`, 0) in XZ that starts at angle 180° and
/// turns by `sweep`, y from 0 to 10.
fn bent(x: f64, r: f64, sweep: f64) -> Body {
    let arc = Seg2::Arc { center: Vec2::new(x, 0.0), radius: r, start: std::f64::consts::PI, sweep };
    // the normal of (x, z) is −y
    crate::extrude_sheet(&Plane { origin: Vec3::ZERO, x: X, y: Z }, &[vec![arc]], -10.0, 0.0).unwrap()
}

/// A neighbour that curls back into the rebuilt face's way: a cylinder face of radius 10 about
/// x = 10 from the floor's side x = 0 over the top and down to (10, −10), so through z = 0 again at
/// x = 20. The floor rebuilt to x = 25 (250 mm²) stays sewn at x = 0 and passes through it there:
/// said, though it is a face the floor is sewn to.
#[test]
fn a_face_that_crosses_the_one_it_is_sewn_to_says_so() {
    let sheet = sewn_up(&[&floor(), &bent(10.0, 10.0, -1.5 * std::f64::consts::PI)], 1);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(25.0), v(25.0, 5.0, 0.0));
    assert_eq!(warning.as_deref(), Some("the rebuilt face crosses or ends on another face of the body"));
    assert!((rebuilt - 250.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (7, 1));
}

/// One neighbour on two sides: a half cylinder standing on x = 0 and on x = 10, the matched edge. The
/// floor rebuilt to x = 15 stays sewn to it at x = 0 and runs on under its other foot, where they came
/// apart: that is said, once, and is no crossing of its own. The foot's two corners lie on the
/// floor's longer sides, which are split there: 4 + 4 − 1 + 2 = 9 edges.
#[test]
fn a_neighbour_joined_on_one_side_and_left_on_another_is_said_once() {
    let sheet = sewn_up(&[&floor(), &bent(5.0, 5.0, -std::f64::consts::PI)], 2);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, Some(came_apart(1)));
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    assert_eq!((out.edge_count(), shared_count(&out)), (9, 1));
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
/// build, on that surface's face (the first), rather than being refused as two faces. The stitch
/// numbers the faces of the last body it is given first.
#[test]
fn picks_across_coplanar_faces_still_build() {
    let sheet = sewn_up(&[&face(v(-10.0, 0.0, 0.0), X, Y, 10.0, 10.0), &floor()], 1);
    let first = sheet.face_at(v(5.0, 5.0, 0.0), 1e-6).unwrap();
    assert_eq!(first, 0, "the floor is the first face");
    let picks = [v(5.0, 5.0, 0.0), v(-5.0, 5.0, 0.0)];
    let (out, _) = match_surface_with_warning(&sheet, &picks, &target_from(15.0), &[v(15.0, 5.0, 0.0)], Continuity::G1, true, true).unwrap();
    assert!((area(&out) - 250.0).abs() < 1e-6, "{}", area(&out));
    // but on faces of two surfaces they name two faces
    let bent = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 10.0, 10.0)], 1);
    let refused = match_surface_with_warning(
        &bent,
        &[v(5.0, 5.0, 0.0), v(0.0, 5.0, 5.0)],
        &target_from(15.0),
        &[v(15.0, 5.0, 0.0)],
        Continuity::G1,
        true,
        true,
    );
    assert!(refused.unwrap_err().to_string().contains("different faces"));
}

/// The floor and its upright on x = 0, matched to a target that Reverse Normal turned over: the
/// rebuilt floor faces down as the target does (#42459), and the upright is turned with it, which
/// the warning says. A match saved before `turned_side` leaves both facing as they did, and says
/// that the floor faces the other way than the target.
#[test]
fn a_turned_target_turns_the_joined_faces_too() {
    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 10.0, 10.0)], 1);
    let target = crate::reverse_faces(&target_from(15.0), &[]).unwrap();
    let (on_floor, on_upright) = (v(5.0, 5.0, 0.0), v(0.0, 5.0, 5.0));
    let facing = |b: &Body, p: Vec3| normal(b, b.face_at(p, 1e-6).expect("a face there"), p);
    assert!(facing(&sheet, on_floor).z > 0.0 && facing(&target, v(20.0, 5.0, 0.0)).z < 0.0);
    for (turned_side, side, said) in [(true, -1.0, TURNED), (false, 1.0, AGAINST)] {
        let (out, warning) =
            match_surface_with_warning(&sheet, &[on_floor], &target, &[v(15.0, 5.0, 0.0)], Continuity::G1, turned_side, true).unwrap();
        assert_eq!(warning.as_deref(), Some(said), "turned_side {turned_side}");
        assert!(facing(&out, on_floor).z * side > 0.0, "turned_side {turned_side}: the floor");
        assert!(facing(&out, on_upright).dot(facing(&sheet, on_upright)) * side > 0.0, "turned_side {turned_side}: the upright");
        assert!((area(&out) - 250.0).abs() < 1e-6 && shared_count(&out) == 1, "turned_side {turned_side}");
    }
}

/// A sheet the sewing refuses: here the "rebuilt" face is the upright neighbour's own copy, which
/// cannot be sewn to it. Every face is still there, side by side, and the note gives the reason.
#[test]
fn a_face_that_cannot_be_sewn_back_is_kept_beside_and_said() {
    let upright = face(Vec3::ZERO, Y, Z, 10.0, 10.0);
    let sheet = sewn_up(&[&floor(), &upright], 1);
    let f = sheet.face_at(v(5.0, 5.0, 0.0), 1e-6).unwrap();
    let (out, notes) = put_back(&sheet, Some(&target_from(15.0)), f, &upright, false).unwrap();
    println!("{} faces, {} shared, {notes:?}", out.face_count(), shared_count(&out));
    assert_eq!((out.face_count(), shared_count(&out)), (2, 0));
    assert!(notes.first().is_some_and(|n| n.starts_with("the rebuilt face could not be joined to the faces next to it (")), "{notes:?}");
}

/// A match to a sketch's curve (#34058) keeps the other faces as one to a body's edges does, nothing
/// said: the floor out to the line x = 15, met in position or tangent to X, is 150 mm² and its upright
/// 100, joined on x = 0; without `keep_others` the floor is alone. The round wall on its disc, matched
/// to the circle of radius 10 at z = 15, is 2π·10·15 and stays joined to the disc, π·10², its kept
/// side built through as many stations as that takes, within the sewing distance d: to d of the
/// wall's and the disc's area for each mm of the edge between them, 2π·10, and d·15 for each radian
/// the edge turns, 2π.
#[test]
fn a_match_to_a_curve_keeps_the_other_faces_too() {
    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 10.0, 10.0)], 1);
    let line = || crate::CurveSource::Sketch { plane: Plane::XY, segs: vec![Seg2::Line { a: Vec2::new(15.0, 0.0), b: Vec2::new(15.0, 10.0) }] };
    let on_floor = v(5.0, 5.0, 0.0);
    for meets in [CurveMeets::Position, CurveMeets::Direction(X)] {
        let (out, warning) = match_surface_to_curve(&sheet, &[on_floor], line(), meets, true).unwrap();
        assert_eq!((out.face_count(), shared_count(&out), warning), (2, 1, None));
        assert!((area(&out) - 250.0).abs() < 1e-6, "{}", area(&out));
        let history = out.history().unwrap();
        assert_eq!((history.operands, history.faces.iter().filter(|f| f.change == Change::Kept).count()), (1, 1));
        let (lone, _) = match_surface_to_curve(&sheet, &[on_floor], line(), meets, false).unwrap();
        assert!(lone.face_count() == 1 && (area(&lone) - 150.0).abs() < 1e-6, "{}", area(&lone));
    }

    let circle = Loop2::circle(Vec2::new(0.0, 0.0), 10.0);
    let wall = crate::extrude_sheet(&Plane::XY, std::slice::from_ref(&circle.segs), 0.0, 10.0).unwrap();
    let disc = crate::patch_region(&Plane::XY, &Region2 { outer: circle.clone(), holes: vec![] }).unwrap();
    let sheet = crate::stitch(&[&disc, &wall], 1e-6).unwrap();
    let d = 10.0 * sheet.tolerance();
    let rim = crate::CurveSource::Sketch { plane: Plane { origin: v(0.0, 0.0, 15.0), x: X, y: Y }, segs: circle.segs };
    let (out, warning) = match_surface_to_curve(&sheet, &[v(-10.0, 0.0, 5.0)], rim, CurveMeets::Position, true).unwrap();
    assert_eq!((out.face_count(), warning), (2, None));
    assert_eq!(shared_count(&out), shared_count(&sheet), "still joined");
    let (want, turn) = (400.0 * std::f64::consts::PI, std::f64::consts::TAU);
    assert!((area(&out) - want).abs() < d * (2.0 * 10.0 + 15.0) * turn, "{} for {want}", area(&out));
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

/// The wall over the cubic (0, y0), (10, y0), (20, y0 + 6), (30, y0 + 6) from z = 0 to 10, thickened
/// by 2 with "Certify geometry" off: its second face, 2 off the first, is a net fitted within a
/// sampled bound, not proved. The cubic starts along X, so the end there is the plane face x = 0,
/// 2 wide and 10 high, from y = y0 to y0 + 2·side. Gives the solid, those two faces and `side` (±1).
fn fast_wall(y0: f64) -> (Body, usize, usize, f64) {
    let [p0, p1, p2, p3] = [(0.0, 0.0), (10.0, 0.0), (20.0, 6.0), (30.0, 6.0)].map(|(x, y)| Vec2::new(x, y + y0));
    let sheet = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Cubic { p0, p1, p2, p3 }]], 0.0, 10.0).unwrap();
    let wall = with_rigor(Rigor::Fast, || crate::thicken(&sheet, 2.0, false)).unwrap();
    let side = if wall.face_at(v(0.0, y0 + 1.0, 5.0), 1e-6).is_some() { 1.0 } else { -1.0 };
    let end = wall.face_at(v(0.0, y0 + side, 5.0), 1e-6).expect("the end x = 0");
    // The cubic at 1/2 is (15, y0 + 3), its tangent there along (10, 3).
    let along = cad_geom::det::hypot(10.0, 3.0);
    let second = wall.face_at(v(15.0 - 6.0 * side / along, y0 + 3.0 + 20.0 * side / along, 5.0), 1e-3).expect("the second face");
    assert!(wall.unchecked_faces().contains(&second), "fitted, not proved: {:?}", wall.unchecked_faces());
    (wall, second, end, side)
}

/// A kept face that is not proved ([`fast_wall`]'s second face, its end x = 0 sewn to it) is as
/// unproved in the match's result, so a certified thread takes it with its stated bound. The end's
/// free side is matched to a face 3 further out in its plane: 3 + 2 wide, 10 high, 50 mm², still
/// joined to the wall. So is the wall unproved that stands apart from the rebuilt face (the floor,
/// 150 mm² as above), and no other face is marked.
#[test]
fn a_kept_face_that_is_not_proved_stays_so() {
    let (wall, second, end, side) = fast_wall(0.0);
    let sheet = crate::surfaces::taken(&wall, wall.record(), &[(second, false), (end, false)]).unwrap();
    assert_eq!((sheet.unchecked_faces().len(), shared_count(&sheet)), (1, 1));
    let target = face(v(0.0, -3.0 * side, 0.0), Y * -side, Z, 20.0, 10.0);
    let d = 10.0 * sheet.tolerance();
    let (out, rebuilt, warning) = matched_within(&sheet, v(0.0, side, 5.0), &target, v(0.0, -3.0 * side, 5.0), 10.0 * d);
    assert_eq!(warning, None);
    assert!((rebuilt - 50.0).abs() < 1e-6 + 10.0 * d, "{rebuilt}");
    assert_eq!(shared_count(&out), 1);
    let kept = |out: &Body, was: &Body| {
        let of = origins(out).unwrap();
        let marked: Vec<usize> = out.unchecked_faces().iter().map(|f| of[*f]).collect();
        assert_eq!(marked, was.unchecked_faces(), "the same face is unproved");
        assert!(out.smlib().is_ok(), "{:?}", out.smlib_refusal());
    };
    kept(&out, &sheet);

    let (wall, second, ..) = fast_wall(40.0);
    let wall = alone(&wall, second);
    let pieces = [&floor(), &wall].map(|b| (b.record().clone(), vec![crate::record::generated(Vec::new())]));
    let sheet = sheet_unsewn(&pieces, &[vec![], vec![0]], &[]).unwrap();
    assert_eq!(sheet.unchecked_faces().len(), 1);
    let (out, rebuilt, warning) = matched(&sheet, v(5.0, 5.0, 0.0), &target_from(15.0), v(15.0, 5.0, 0.0));
    assert_eq!(warning, None);
    assert!((rebuilt - 150.0).abs() < 1e-6, "{rebuilt}");
    kept(&out, &sheet);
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

/// The normal of face `f` of `b` at `p` on it, not of unit length, by the side the body uses it on.
fn normal(b: &Body, f: usize, p: Vec3) -> Vec3 {
    let r = b.record();
    let s = solidcore_ops::eval_surface::ExactSurface::new(r.faces[f].parameters()).unwrap();
    let uv = s.project(p, None, f64::INFINITY).unwrap();
    let (_, su, sv) = s.derivs(uv[0], uv[1]).unwrap();
    su.cross(sv) * if face_sides(r)[f] { 1.0 } else { -1.0 }
}

/// Whether face `f` of `b` faces up at `p` on it.
fn faces_up(b: &Body, f: usize, p: Vec3) -> bool {
    normal(b, f, p).z > 0.0
}

/// The rebuilt face of a sheet is the one the match makes of that face alone (which is what releases
/// up to 0.74.0 gave): the same surface, its control points numbered alike, used on the same side,
/// so an Edit Face or an Offset saved on it still fits. Over the floor facing up and down, the target
/// facing up and down, the upright on the kept side x = 0 and on the side y = 0 the match rebuilds,
/// and either stitched first: 16 sheets. The face faces as the target does, and the upright faces
/// one way with it, turned over where the target faces against the floor as sewn, which the warning says
/// ([`matched`] checks it). In 0.74.0 (measured with
/// its CLI) the face is used against its surface in 8 of the 16, which SMLib's sewing swaps.
#[test]
fn a_rebuilt_face_is_as_the_match_alone_makes_it() {
    let down = Vec3::new(0.0, -1.0, 0.0);
    let floors = [(true, floor()), (false, face(v(0.0, 10.0, 0.0), X, down, 10.0, 10.0))];
    let targets = [(true, target_from(15.0)), (false, face(v(15.0, 10.0, 0.0), X, down, 15.0, 10.0))];
    let uprights = [("kept", face(Vec3::ZERO, Y, Z, 10.0, 10.0)), ("side", face(Vec3::ZERO, X, Z, 10.0, 10.0))];
    let (pick, edge) = (v(5.0, 5.0, 0.0), v(15.0, 5.0, 0.0));
    let mut against = 0;
    for (floor_up, floor) in &floors {
        for (target_up, target) in &targets {
            for (at, upright) in &uprights {
                for bodies in [[floor, upright], [upright, floor]] {
                    let sheet = sewn_up(&bodies, 1);
                    let f = sheet.face_at(pick, 1e-6).unwrap();
                    let (single, warning) =
                        match_surface_with_warning(&alone(&sheet, f), &[pick], target, &[edge], Continuity::G1, true, true).unwrap();
                    assert_eq!(warning, None);
                    let (out, rebuilt, warning) = matched(&sheet, pick, target, edge);
                    let case = format!("floor up {floor_up}, target up {target_up}, upright on the {at} side");
                    assert_eq!(warning, None, "{case}");
                    assert!((rebuilt - 150.0).abs() < 1e-6, "{case}: {rebuilt}");
                    assert_eq!(shared_count(&out), 1, "{case}");
                    let now = origins(&out).unwrap().iter().position(|g| *g == f).unwrap();
                    assert_eq!(out.record().faces[now].parameters(), single.record().faces[0].parameters(), "{case}: the surface");
                    assert_eq!(face_sides(out.record())[now], face_sides(single.record())[0], "{case}: the side");
                    assert_eq!(faces_up(&out, now, pick), *target_up, "{case}: faces as the target does");
                    assert_eq!(solidcore_ops::record_check::faces_facing_apart(out.kernel_record()), None, "{case}");
                    against += usize::from(!face_sides(out.record())[now]);
                }
            }
        }
    }
    assert!((1..16).contains(&against), "both kinds are among them: {against} of 16 used against their surface");
}

/// A match saved before the other faces were kept (`keep_others` off) gives what releases up to 0.74.0
/// gave: the rebuilt face alone, no word of the others, on the very surface the match of that face
/// alone makes.
/// - #36287's sheet: 150 mm².
/// - The full round wall of [`a_full_round_kept_side_stays_joined`]: its kept side has the 33 stations
///   it had, though the disc shares it, where a match that keeps the disc builds it through more. An
///   Edit Face saved on it names control points of that net.
/// - Two coplanar faces, over x ∈ [0, 10], where the pick is, and [−10, 0], numbered first: the first
///   is rebuilt, to x = 15 from −10, 250 mm², not the picked one, 150.
#[test]
fn a_match_saved_before_gives_the_rebuilt_face_alone() {
    let before = |sheet: &Body, pick: Vec3, target: &Body, edge: Vec3| {
        let (out, warning) = match_surface_with_warning(sheet, &[pick], target, &[edge], Continuity::G1, true, false).unwrap();
        assert_eq!((out.face_count(), warning), (1, None));
        assert_eq!(out.history().unwrap().faces[0].change, Change::Modified);
        out
    };
    let as_alone = |sheet: &Body, pick: Vec3, target: &Body, edge: Vec3| {
        let out = before(sheet, pick, target, edge);
        let f = sheet.face_at(pick, 1e-6).unwrap();
        let (single, _) = match_surface_with_warning(&alone(sheet, f), &[pick], target, &[edge], Continuity::G1, true, true).unwrap();
        assert_eq!(out.record().faces[0].parameters(), single.record().faces[0].parameters(), "the surface");
        assert_eq!(face_sides(out.record()), face_sides(single.record()), "the side");
        out
    };
    let (pick, edge) = (v(5.0, 5.0, 0.0), v(15.0, 5.0, 0.0));
    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 10.0, 10.0)], 1);
    let out = as_alone(&sheet, pick, &target_from(15.0), edge);
    assert!((area(&out) - 150.0).abs() < 1e-6, "{}", area(&out));

    let circle = Loop2::circle(Vec2::new(0.0, 0.0), 10.0);
    let wall = |z0: f64, z1: f64| crate::extrude_sheet(&Plane::XY, std::slice::from_ref(&circle.segs), z0, z1).unwrap();
    let disc = crate::patch_region(&Plane::XY, &Region2 { outer: circle.clone(), holes: vec![] }).unwrap();
    let sheet = crate::stitch(&[&disc, &wall(0.0, 10.0)], 1e-6).unwrap();
    let (on, top) = (v(-10.0, 0.0, 5.0), v(-10.0, 0.0, 15.0));
    let out = as_alone(&sheet, on, &wall(15.0, 25.0), top);
    let (kept, _, _) = matched_within(&sheet, on, &wall(15.0, 25.0), top, f64::INFINITY);
    let now = origins(&kept).unwrap().iter().position(|f| *f == sheet.face_at(on, 1e-6).unwrap()).unwrap();
    assert_ne!(out.record().faces[0].parameters(), kept.record().faces[now].parameters(), "built closer where the disc is kept");

    let other = face(v(-10.0, 0.0, 0.0), X, Y, 10.0, 10.0);
    let sheet = sewn_up(&[&floor(), &other], 1);
    assert_eq!(sheet.face_at(pick, 1e-6).unwrap(), 1, "the picked face is the second");
    let out = before(&sheet, pick, &target_from(15.0), edge);
    assert!((area(&out) - 250.0).abs() < 1e-6, "{}", area(&out));
}

/// The quarter (300, 0) to (0, 180) of an ellipse about the origin: a conic with its apex at (300, 180)
/// and weight cos 45°. solidcore needs about 1910 halvings (counted by its rule) to prove it to lie on
/// itself within 2e-4 mm, ten times the tolerance a sheet with an extruded curved wall has, and allows
/// itself 1024.
const QUARTER: Seg2 =
    Seg2::Conic { a: Vec2::new(300.0, 0.0), apex: Vec2::new(300.0, 180.0), b: Vec2::new(0.0, 180.0), w: std::f64::consts::FRAC_1_SQRT_2 };

/// The wall over [`QUARTER`] from `z0` to `z1`.
fn quarter_wall(z0: f64, z1: f64) -> Body {
    crate::extrude_sheet(&Plane::XY, &[vec![QUARTER]], z0, z1).unwrap()
}

/// The floor inside [`QUARTER`], and the wall standing on that arc from z = 0 to 25.
fn wall_on_a_quarter() -> Body {
    let (o, a, b) = (Vec2::new(0.0, 0.0), Vec2::new(300.0, 0.0), Vec2::new(0.0, 180.0));
    let outer = Loop2 { segs: vec![Seg2::Line { a: o, b: a }, QUARTER, Seg2::Line { a: b, b: o }] };
    let floor = crate::patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    let sheet = crate::stitch(&[&floor, &quarter_wall(0.0, 25.0)], 1e-6).unwrap();
    assert_eq!(shared_count(&sheet), 1);
    sheet
}

/// The wall of [`wall_on_a_wavy_floor`] at four times its width (80 mm), matched at its foot to an edge
/// 4 mm higher: it is rebuilt over z ∈ [4, 10], 6 · 147.2067 = 883.240 mm² (the cubic's length,
/// integrated; the new foot, through 33 stations, takes 0.108 mm² off that in 0.74.0, measured), and
/// leaves the floor, which is said. solidcore can't prove so long a curve to lie on itself within the
/// sewing distance, 2e-4 mm, in the 1024 halvings it allows (about 1340 are needed, counted by its
/// rule; at half the size 841 are enough): told by that proof alone, nothing would be said.
#[test]
fn a_face_left_along_a_long_curved_edge_is_said() {
    let sheet = wall_on_a_wavy_floor(4.0, 25.0);
    assert_eq!(shared_count(&sheet), 1);
    let (out, rebuilt, warning) = matched(&sheet, v(40.0, 0.0, 7.0), &wavy_wall(4.0, 25.0, -10.0, 4.0), v(40.0, 0.0, 4.0));
    assert_eq!(warning, Some(came_apart(1)));
    assert!((rebuilt - 883.240).abs() < 0.2, "{rebuilt}");
    assert_eq!(shared_count(&out), 0);
}

/// How an edge runs against the long arc of [`wall_on_a_quarter`]: on it for the arc itself and for
/// a part of it; off it for the arcs 1 and 2 mm higher, no point of them nearer than that, and for the
/// floor's straight sides, which only end on it. The same arc with its parameter doubled is another
/// record of the same curve, too long to prove: that is not said to be off, but left open.
#[test]
fn an_edge_on_a_long_arc_is_told_from_one_off_it() {
    let sheet = wall_on_a_quarter();
    let r = sheet.record();
    let arc = r.edges.iter().position(|e| e.uses.len() == 2).unwrap();
    let tol = 10.0 * sheet.tolerance();
    let on = |e: &b::Edge| runs_on(&sheet, &[arc], e, tol).unwrap();
    let whole = r.edges[arc].clone();
    let [t0, t1] = whole.interval;
    assert_eq!(on(&whole), RunsOn::On);
    assert_eq!(on(&b::Edge { interval: [t0 + 0.25 * (t1 - t0), t0 + 0.75 * (t1 - t0)], ..whole.clone() }), RunsOn::On);

    let higher = quarter_wall(1.0, 2.0);
    let curved = |b: &Body| b.record().edges.iter().filter(|e| edge_ends(e)[0].dist(edge_ends(e)[1]) > 100.0).cloned().collect::<Vec<_>>();
    let arcs = curved(&higher);
    assert_eq!(arcs.len(), 2, "its foot and its top");
    for e in &arcs {
        assert_eq!(on(e), RunsOn::Off);
    }
    let straight = r.edges.iter().filter(|e| edge_ends(e).iter().any(|p| p.length() < 1e-9)).collect::<Vec<_>>();
    assert_eq!(straight.len(), 2, "the floor's sides from the origin");
    for e in straight {
        assert_eq!(on(e), RunsOn::Off);
    }

    let mut curve = whole.parameters().clone();
    match &mut curve {
        b::Curve::Spline { knots, .. } | b::Curve::RationalSpline { knots, .. } => knots.iter_mut().for_each(|k| *k *= 2.0),
        other => panic!("the arc is a spline: {other:?}"),
    }
    let again = b::Edge { curve, nurbs: None, interval: [2.0 * t0, 2.0 * t1], ..whole };
    assert_eq!(on(&again), RunsOn::Unproved);
}

/// An edge of many waves: the foot of a strip 10 high whose foot and top run through 161 stations 1 mm
/// apart, 5 mm to either side by turns. The same curve with its parameter doubled is another record of
/// it, which no proof has to settle: it is not said to be off, though 64 even samples along the edge
/// settled on another wave than the point's. Raised by 1 mm it is off.
#[test]
fn an_edge_of_many_waves_is_not_off_itself() {
    let row = |z: f64, leave: Vec3| -> Vec<crate::bridge::Frame> {
        let at = |i: i32| v(f64::from(i), if i % 2 == 0 { 5.0 } else { -5.0 }, z);
        (0..=160).map(|i| crate::bridge::Frame { p: at(i), leave, bend: Vec3::ZERO, bend_change: Vec3::ZERO }).collect()
    };
    let strip = crate::bridge::bridge(&row(0.0, Z), &row(10.0, Z * -1.0), [Continuity::G1, Continuity::G1], [0.0, 0.0]).unwrap();
    let r = strip.record();
    let at_foot = |e: &b::Edge| edge_ends(e).iter().all(|p| p.z.abs() < 1e-9);
    let foot = r.edges.iter().position(at_foot).unwrap();
    let edge = r.edges[foot].clone();
    let [t0, t1] = edge.interval;
    let moved = |up: f64| {
        let mut curve = edge.parameters().clone();
        match &mut curve {
            b::Curve::Spline { knots, points } => {
                knots.iter_mut().for_each(|k| *k *= 2.0);
                points.iter_mut().for_each(|p| p[2] += up);
            }
            b::Curve::RationalSpline { knots, homogeneous } => {
                knots.iter_mut().for_each(|k| *k *= 2.0);
                homogeneous.iter_mut().for_each(|p| p[2] += up * p[3]);
            }
            other => panic!("the foot is a spline: {other:?}"),
        }
        b::Edge { curve, nurbs: None, interval: [2.0 * t0, 2.0 * t1], ..edge.clone() }
    };
    let tol = 10.0 * strip.tolerance();
    assert_ne!(runs_on(&strip, &[foot], &moved(0.0), tol).unwrap(), RunsOn::Off);
    assert_eq!(runs_on(&strip, &[foot], &moved(1.0), tol).unwrap(), RunsOn::Off);
}

/// The two ends of an edge.
fn edge_ends(e: &b::Edge) -> [Vec3; 2] {
    let c = solidcore_ops::eval_curve::ExactCurve::read(e.parameters()).unwrap();
    e.interval.map(|t| c.point(t).unwrap())
}

/// Three matches in a row on the round tube of [`a_full_round_kept_side_stays_joined`], its top to
/// z = 15, 20 and 25: it stays on its disc, and the edge they share is never held wider than the
/// first match sews (ten times the sheet's tolerance), so the distance does not grow match by match.
///
/// The disc is stitched first and faces up, so the wall sewn to it faces the axis: up over the disc
/// and in from the wall are one side of the sheet. The target, a wall extruded alone round the same
/// circle, faces out (0.74.0 offsets the three to those sides). The first match gives the wall the target's side,
/// out, which turns the disc down, and says so. The next two find the wall facing out as their target
/// does: the disc stays down, and there is nothing to say.
#[test]
fn matches_in_a_row_do_not_widen_the_kept_edge() {
    let circle = Loop2::circle(Vec2::new(0.0, 0.0), 10.0);
    let wall = |z0: f64, z1: f64| crate::extrude_sheet(&Plane::XY, std::slice::from_ref(&circle.segs), z0, z1).unwrap();
    let disc = crate::patch_region(&Plane::XY, &Region2 { outer: circle.clone(), holes: vec![] }).unwrap();
    let mut sheet = crate::stitch(&[&disc, &wall(0.0, 10.0)], 1e-6).unwrap();
    let d = 10.0 * sheet.tolerance();
    for top in [15.0, 20.0, 25.0] {
        let (out, warning) =
            match_surface_with_warning(&sheet, &[v(-10.0, 0.0, 5.0)], &wall(top, top + 10.0), &[v(-10.0, 0.0, top)], Continuity::G1, true, true)
                .unwrap();
        let widest = out.record().edges.iter().filter(|e| e.uses.len() == 2 && e.uses[0].face != e.uses[1].face).map(|e| e.tolerance);
        let widest = widest.fold(0.0, f64::max);
        println!("top {top}: the shared edge is held within {widest:e}, the sheet within {:e}", out.tolerance());
        let first = top == 15.0;
        assert_eq!(warning.as_deref(), first.then_some(TURNED), "top {top}");
        let disc_up = |b: &Body| faces_up(b, b.face_at(v(3.0, 1.0, 0.0), 1e-6).expect("the disc"), v(3.0, 1.0, 0.0));
        assert_eq!([disc_up(&sheet), disc_up(&out)], [first, false], "top {top}: the disc faces up before and after");
        assert_eq!(shared_count(&out), 1, "top {top}");
        assert!(widest <= d, "top {top}: {widest:e} over {d:e}");
        // 2π·10·top and the disc, the tube's curve within d of the circle (a turn of 2π)
        let whole = 100.0 * std::f64::consts::PI + 20.0 * std::f64::consts::PI * top;
        assert!((area(&out) - whole).abs() < 3.0 * 2.0 * std::f64::consts::PI * d * (top + 10.0), "top {top}: {} for {whole}", area(&out));
        sheet = out;
    }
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

/// Two faces sewn 5e-5 mm apart, the upright standing that far inside the floor's edge: their
/// shared edge's own tolerance covers the gap, and the rebuilt face is sewn back within it.
#[test]
fn faces_sewn_within_a_wide_edge_stay_joined() {
    let gap = 5e-5;
    let sheet = crate::stitch(&[&floor(), &face(v(gap, 0.0, 0.0), Y, Z, 10.0, 10.0)], 1e-4).unwrap();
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

/// A match on a sheet of several faces stopped at any of its kernel's checks for a stop (what a
/// closed design or a cancelled dialog sets, `stop::Stop`) either ends in an error that is no
/// refusal of the match, or was past what needs the kernel and is the whole answer: a stop is never
/// read as "could not be checked", nor as a sewing refused. The checks are counted by doubling a
/// limit until it stops nothing, then halving down to the last one that does; each of those runs
/// is a try, and fifteen more are spread over the whole.
#[test]
fn a_cancelled_match_is_an_error_not_a_warning() {
    let sheet = sewn_up(&[&floor(), &face(Vec3::ZERO, Y, Z, 10.0, 10.0)], 1);
    let target = target_from(15.0);
    // Whether the `limit`-th check stopped the match, its answer looked at.
    let stopped = |limit: u64| {
        let (answer, stopped) = crate::within_polls(limit, || {
            match_surface_with_warning(&sheet, &[v(5.0, 5.0, 0.0)], &target, &[v(15.0, 5.0, 0.0)], Continuity::G1, true, true)
        });
        match answer {
            Err(e) => assert!(stopped && !matches!(e, KernelError::Invalid(_)), "check {limit}: {e}"),
            Ok((out, warning)) => assert_eq!((out.face_count(), warning), (2, None), "check {limit}"),
        }
        stopped
    };
    let (mut stops, mut runs) = (0, 1);
    while stopped(runs) {
        (stops, runs) = (runs, 2 * runs);
    }
    while runs - stops > 1 {
        let middle = stops + (runs - stops) / 2;
        if stopped(middle) { stops = middle } else { runs = middle }
    }
    println!("stopped at each of {stops} checks");
    assert!(stops > 16, "the match checks for a stop");
    for k in 1..16 {
        assert!(stopped(stops * k / 16), "check {k}/16 of {stops}");
    }
}
