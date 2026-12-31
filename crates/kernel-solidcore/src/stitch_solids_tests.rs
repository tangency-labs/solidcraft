use super::stitch_joining_solids;
use crate::history::FaceOrigin;
use crate::validation::{Validation, check_kept, failing_check, validating};
use crate::{Body, BoolOp, boolean, box_solid, cylinder};
use solidcore_record::Vec3;

fn at(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn volume(body: &Body) -> f64 {
    body.volume_at(1e-6).unwrap()
}

/// One closed skin holding `expected` within `off`, whose every face came from an operand.
fn one_solid(made: &Body, expected: f64, off: f64) {
    assert!(!made.is_surface());
    assert_eq!((made.shell_count(), made.open_edge_count().unwrap()), (1, 0));
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    assert!(failing_check(made).unwrap().passed(), "the join passes the full check");
    assert!((volume(made) - expected).abs() <= off, "{} for {expected}", volume(made));
    let history = made.history().expect("the join keeps its history");
    assert!(history.faces.iter().all(|f| f.origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. }))));
}

fn refusal(bodies: &[&Body], tol: f64) -> String {
    stitch_joining_solids(bodies, tol, false, true).expect_err("refused").to_string()
}

/// A tube along x from `x0` to `x1`, 10 mm across with a hole of radius `bore`.
fn tube(x0: f64, x1: f64, bore: f64) -> Body {
    let rod = cylinder(at(x0, 0.0, 0.0), Vec3::X, 5.0, x1 - x0).unwrap();
    let hole = cylinder(at(x0 - 1.0, 0.0, 0.0), Vec3::X, bore, x1 - x0 + 2.0).unwrap();
    boolean(&rod, &hole, BoolOp::Cut).unwrap().unwrap()
}

/// Two blocks that touch over their whole end faces: a plain stitch keeps two skins, each with
/// its own end; joined, they are one block's skin with no wall inside.
#[test]
fn two_halves_of_a_block_join_at_their_cut() {
    let (a, b) = (box_solid(at(-10.0, 0.0, 0.0), at(0.0, 10.0, 10.0)).unwrap(), box_solid(at(0.0, 0.0, 0.0), at(10.0, 10.0, 10.0)).unwrap());
    let apart = crate::surfaces::stitch(&[&a, &b], 0.0).unwrap();
    assert_eq!((apart.shell_count(), apart.face_count()), (2, 12));
    for tol in [0.0, 1e-3] {
        let made = stitch_joining_solids(&[&a, &b], tol, false, true).unwrap();
        one_solid(&made, 2000.0, 1e-6);
        assert_eq!(made.face_count(), 10);
    }
}

/// The halves stand 1 µm apart: a boolean leaves two solids, the join closes the gap.
#[test]
fn halves_a_small_gap_apart_join() {
    let (a, b) = (box_solid(at(-10.0, 0.0, 0.0), at(0.0, 10.0, 10.0)).unwrap(), box_solid(at(1e-3, 0.0, 0.0), at(10.0, 10.0, 10.0)).unwrap());
    let made = stitch_joining_solids(&[&a, &b], 2e-3, false, true).unwrap();
    one_solid(&made, 2000.0, 0.1);
    assert_eq!(made.face_count(), 10);
    let said = refusal(&[&a, &b], 5e-4);
    assert!(said.contains("no whole flat face in common"), "{said}");
}

/// A pipe cut across: the ends are rings, and both their edges are sewn.
#[test]
fn two_halves_of_a_pipe_join_round_the_bore() {
    let made = stitch_joining_solids(&[&tube(-20.0, 0.0, 3.0), &tube(0.0, 30.0, 3.0)], 0.0, false, true).unwrap();
    one_solid(&made, std::f64::consts::PI * 16.0 * 50.0, 1e-3);
    assert_eq!(made.face_count(), 6);
}

/// Three blocks in a row join, and a block's end already in two faces meets one whole face.
#[test]
fn a_cut_in_two_faces_meets_one_whole_face() {
    let low = box_solid(at(-10.0, 0.0, 0.0), at(0.0, 10.0, 5.0)).unwrap();
    let high = box_solid(at(-10.0, 0.0, 5.0), at(0.0, 10.0, 10.0)).unwrap();
    let left = stitch_joining_solids(&[&low, &high], 0.0, false, true).unwrap();
    let right = box_solid(at(0.0, 0.0, 0.0), at(10.0, 10.0, 10.0)).unwrap();
    for pair in [[&left, &right], [&right, &left]] {
        one_solid(&stitch_joining_solids(&pair, 0.0, false, true).unwrap(), 2000.0, 1e-6);
    }
    let end = box_solid(at(10.0, 0.0, 0.0), at(15.0, 10.0, 10.0)).unwrap();
    one_solid(&stitch_joining_solids(&[&left, &end, &right], 0.0, false, true).unwrap(), 2500.0, 1e-6);
}

/// Solids that share no whole face are refused, and told why.
#[test]
fn solids_that_share_no_whole_face_are_refused() {
    let base = box_solid(at(0.0, 0.0, 0.0), at(10.0, 10.0, 10.0)).unwrap();
    for (a, b) in [(at(10.0, 5.0, 0.0), at(20.0, 15.0, 10.0)), (at(10.0, 2.0, 2.0), at(20.0, 8.0, 8.0)), (at(10.0, 9.0, 9.0), at(20.0, 19.0, 19.0))] {
        let said = refusal(&[&base, &box_solid(a, b).unwrap()], 1e-3);
        assert!(said.contains("only a part of a face"), "{said}");
    }
    // Along an edge, and well apart.
    for b in [at(10.0, 10.0, 0.0), at(30.0, 0.0, 0.0)] {
        let said = refusal(&[&base, &box_solid(b, b + at(10.0, 10.0, 10.0)).unwrap()], 1e-3);
        assert!(said.contains("no whole flat face in common"), "{said}");
    }
    // The same outline, another hole.
    let said = refusal(&[&tube(-20.0, 0.0, 3.0), &tube(0.0, 20.0, 2.0)], 1e-3);
    assert!(said.contains("only a part of a face"), "{said}");
}

/// A rod that fills a blind hole meets its floor over a whole face, but its side lies on the
/// hole's: joined at the floor alone, the body would keep both sides.
#[test]
fn a_rod_in_a_blind_hole_is_refused() {
    let block = box_solid(at(-10.0, -10.0, 0.0), at(10.0, 10.0, 10.0)).unwrap();
    let hole = cylinder(at(0.0, 0.0, 4.0), Vec3::Z, 3.0, 10.0).unwrap();
    let block = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
    let rod = cylinder(at(0.0, 0.0, 4.0), Vec3::Z, 3.0, 12.0).unwrap();
    let said = refusal(&[&block, &rod], 1e-3);
    assert!(said.contains("inside a pocket"), "{said}");
}

/// The two parts of a ring cut by a tool with a flat side and a round one meet over a flat face
/// and, elsewhere, over a round one: joined at the flat face alone, the body would keep both round
/// walls inside it.
#[test]
fn solids_that_also_meet_over_a_round_face_are_refused() {
    let rod = |r| cylinder(at(0.0, 0.0, 0.0), Vec3::Z, r, 12.0).unwrap();
    let ring = boolean(&rod(9.0), &rod(4.0), BoolOp::Cut).unwrap().unwrap();
    let round = cylinder(at(0.0, 7.0, -1.0), Vec3::Z, 9.5, 14.0).unwrap();
    let tool = boolean(&round, &box_solid(at(0.0, -20.0, -2.0), at(20.0, 20.0, 20.0)).unwrap(), BoolOp::Intersect).unwrap().unwrap();
    let part = |op| boolean(&ring, &tool, op).unwrap().unwrap();
    let (inside, outside) = (part(BoolOp::Intersect), part(BoolOp::Cut));
    for pair in [[&inside, &outside], [&outside, &inside]] {
        let said = refusal(&pair, 1e-3);
        assert!(said.contains("not flat"), "{said}");
    }
}

/// Rods hardly wider than the tolerance join at their ends as wider ones do.
#[test]
fn rods_as_narrow_as_twice_the_tolerance_join() {
    let rod = |x0, x1| box_solid(at(x0, 0.0, 0.0), at(x1, 0.024, 0.024)).unwrap();
    let made = stitch_joining_solids(&[&rod(-7.0, 0.0), &rod(0.0, 6.0)], 0.01, false, true).unwrap();
    one_solid(&made, 13.0 * 0.024 * 0.024, 1e-9);
    assert_eq!(made.face_count(), 10);
}

/// A stepped cut: two wide faces with a ledge between them hardly wider than twice the tolerance.
/// The ledge is taken out with the wide ones, so no doubled wall stays inside the joined block.
#[test]
fn a_narrow_shared_face_between_wide_ones_is_joined_too() {
    let (tol, step) = (0.01, 0.024);
    let block = |x0, x1, z0, z1| box_solid(at(x0, 0.0, z0), at(x1, 8.0, z1)).unwrap();
    let whole = |low: Body, high: Body| boolean(&low, &high, BoolOp::Union).unwrap().unwrap();
    let left = whole(block(-7.0, 0.0, 0.0, 5.0), block(-7.0, step, 5.0, 11.0));
    let right = whole(block(0.0, 6.0, 0.0, 5.0), block(step, 6.0, 5.0, 11.0));
    for pair in [[&left, &right], [&right, &left]] {
        one_solid(&stitch_joining_solids(&pair, tol, false, true).unwrap(), 13.0 * 8.0 * 11.0, 1e-6);
    }
}

/// The parts of [`solids_that_also_meet_over_a_round_face_are_refused`], each cleared away from the
/// round wall but for a corner region, so that the two touch there over a patch 0.05 mm high and
/// wide only, far less than the distance between two of the points compared along an edge.
#[test]
fn solids_that_also_meet_over_a_small_patch_of_a_round_face_are_refused() {
    let rod = |y, r| cylinder(at(0.0, y, -1.0), Vec3::Z, r, 14.0).unwrap();
    let cut = |a: &Body, b: &Body| boolean(a, b, BoolOp::Cut).unwrap().unwrap();
    let common = |a: &Body, b: &Body| boolean(a, b, BoolOp::Intersect).unwrap().unwrap();
    let slab = |y0, y1, z0, z1| box_solid(at(1.0, y0, z0), at(20.0, y1, z1)).unwrap();
    let ring = common(&cut(&rod(0.0, 9.0), &rod(0.0, 4.0)), &box_solid(at(-20.0, -20.0, 0.0), at(20.0, 20.0, 12.0)).unwrap());
    let tool = common(&rod(7.0, 9.5), &box_solid(at(0.0, -20.0, -2.0), at(20.0, 20.0, 20.0)).unwrap());
    let (within, beyond) = (cut(&rod(7.0, 9.5), &rod(7.0, 9.3)), cut(&rod(7.0, 9.7), &rod(7.0, 9.5)));
    let cleared = |part: Body, skin: &Body, slabs: [Body; 2]| slabs.iter().fold(part, |part, slab| cut(&part, &common(skin, slab)));
    let inside = cleared(common(&ring, &tool), &within, [slab(-20.0, 20.0, -2.0, 5.975), slab(0.525, 7.0, -2.0, 20.0)]);
    let outside = cleared(cut(&ring, &tool), &beyond, [slab(-20.0, 20.0, 6.025, 20.0), slab(-20.0, 0.475, -2.0, 20.0)]);
    for pair in [[&inside, &outside], [&outside, &inside]] {
        let said = refusal(&pair, 1e-3);
        assert!(said.contains("not flat"), "{said}");
    }
}

/// A joined result kept a surface body is joined on as the solid it closes: no wall stays inside.
#[test]
fn a_closed_surface_body_is_joined_on() {
    let block = |x0, x1| box_solid(at(x0, 0.0, 0.0), at(x1, 7.0, 6.0)).unwrap();
    let kept = stitch_joining_solids(&[&block(-8.0, 0.0), &block(0.0, 9.0)], 0.0, true, true).unwrap();
    assert!(kept.is_surface() && kept.face_count() == 10);
    let made = stitch_joining_solids(&[&kept, &block(9.0, 14.0)], 0.0, true, true).unwrap();
    assert!(made.is_surface());
    assert_eq!((made.shell_count(), made.open_edge_count().unwrap(), made.face_count()), (1, 0, 14));
}

/// A 10 mm block with a blind slot 0.001 mm wide in its far side, whose edges are held twice as
/// loosely as the slot is wide: a fault a file's part comes in with.
fn half_with_loose_edges() -> Body {
    let block = box_solid(at(0.0, 0.0, 0.0), at(10.0, 10.0, 10.0)).unwrap();
    let slot = box_solid(at(-1.0, 5.0, 3.0), at(3.0, 5.001, 7.0)).unwrap();
    let mut rec = boolean(&block, &slot, BoolOp::Cut).unwrap().unwrap().record().clone();
    let wall = |v: u32| {
        let p = rec.vertices[v as usize].point;
        p[0] < 3.5 && (p[1] - 5.0005).abs() < 1e-3
    };
    let loose: Vec<usize> = (0..rec.edges.len()).filter(|e| rec.edges[*e].vertices.iter().all(|v| wall(*v))).collect();
    assert_eq!(loose.len(), 12);
    for e in loose {
        rec.edges[e].tolerance = 2e-3;
        for v in rec.edges[e].vertices {
            rec.vertices[v as usize].tolerance = 2e-3;
        }
    }
    Body::from_record(rec).unwrap()
}

/// A half with a fault of its own away from the cut is refused. Where the check runs at the
/// feature's end, as in the app, the refusal says that the half came with the fault: the join is
/// not blamed for it. A stitch checked at each step names no operand, whatever it sews.
#[test]
fn a_half_with_a_fault_of_its_own_is_refused_as_faulty() {
    let half = &half_with_loose_edges();
    assert!(failing_check(half).unwrap().failure().is_some(), "the half is faulty");
    let other = box_solid(at(10.0, 0.0, 0.0), at(20.0, 10.0, 10.0)).unwrap();
    let join = || stitch_joining_solids(&[half, &other], 1e-6, false, true).and_then(|joined| check_kept(&joined));
    for (checks, said) in [(Validation::default(), "the first operand already fails it"), (Validation::EachStep, "SMLib's check refuses the result")]
    {
        let e = validating(checks, join).0.unwrap_err().to_string();
        assert!(e.contains(said), "{checks:?}: {e}");
    }
}

/// With no two solids the join is the stitch it adds to: an open box and its lid.
#[test]
fn surfaces_alone_are_stitched_as_before() {
    let block = box_solid(at(0.0, 0.0, 0.0), at(10.0, 10.0, 10.0)).unwrap();
    let open = crate::remove_faces(&block, &[0]).unwrap();
    let lid = crate::remove_faces(&block, &[1, 2, 3, 4, 5]).unwrap();
    one_solid(&stitch_joining_solids(&[&open, &lid], 0.0, false, true).unwrap(), 1000.0, 1e-9);
    assert!(stitch_joining_solids(&[&open, &lid], 0.0, true, true).unwrap().is_surface());
}
