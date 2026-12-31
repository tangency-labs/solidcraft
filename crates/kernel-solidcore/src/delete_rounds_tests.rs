use solidcore_record::Vec3;

use super::{RoundSet, delete_rounds, rounds_up_to};
use crate::delete_face::TRIED;
use crate::{Body, BoolOp, boolean, box_solid, chamfer, cylinder, delete_faces, fillet, fillet_variable};

const PI: f64 = std::f64::consts::PI;

std::thread_local! {
    /// How often this thread asked for a pick to be taken off ([`delete_rounds`]).
    pub(super) static ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn volume(b: &Body) -> f64 {
    b.measured_volume().unwrap()
}

fn near(b: &Body, want: f64) {
    let got = volume(b);
    assert!((got - want).abs() < 1e-6 * want, "{got}, not {want}");
}

fn join(a: &Body, b: &Body) -> Body {
    boolean(a, b, BoolOp::Union).unwrap().unwrap()
}

fn cut(a: &Body, b: &Body) -> Body {
    boolean(a, b, BoolOp::Cut).unwrap().unwrap()
}

/// Every set's faces, rounds and radii to a thousandth.
fn found(b: &Body, limit: f64) -> Vec<(usize, usize, [f64; 2])> {
    let round = |r: f64| (r * 1000.0).round() / 1000.0;
    rounds_up_to(b, limit).unwrap().sets.iter().map(|s: &RoundSet| (s.faces.len(), s.rounds, s.radii.map(round))).collect()
}

/// A 100 x 60 x 20 block, its upright edges rounded `upright`, then its top edge `rim`.
fn block(upright: f64, rim: f64) -> Body {
    let b = box_solid(Vec3::ZERO, v(100.0, 60.0, 20.0)).unwrap();
    let b = fillet(&b, &[v(0.0, 0.0, 10.0), v(100.0, 0.0, 10.0), v(0.0, 60.0, 10.0), v(100.0, 60.0, 10.0)], upright).unwrap();
    // The top edge's middles: of its four lines, and of the four arcs `upright` from its corners.
    let (near, far) = (upright * (1.0 - 0.5f64.sqrt()), |side: f64| side - upright * (1.0 - 0.5f64.sqrt()));
    let lines = [v(50.0, 0.0, 20.0), v(100.0, 30.0, 20.0), v(50.0, 60.0, 20.0), v(0.0, 30.0, 20.0)];
    let arcs = [v(near, near, 20.0), v(far(100.0), near, 20.0), v(far(100.0), far(60.0), 20.0), v(near, far(60.0), 20.0)];
    fillet(&b, &[lines, arcs].concat(), rim).unwrap()
}

/// The rim is four straight rounds and four round the corners, 8 faces; the uprights are 4 more.
/// Without the rim the block is `(100 * 60 - (4 - pi) * 8^2) * 20`; without any, 120000.
#[test]
fn the_rim_up_to_its_radius_comes_off_and_the_larger_uprights_stay() {
    let b = block(8.0, 2.0);
    assert_eq!(found(&b, 1.9), []);
    assert_eq!(found(&b, 3.0), [(8, 8, [2.0, 2.0])]);
    // the limit itself counts
    assert_eq!(found(&b, 2.0), [(8, 8, [2.0, 2.0])]);
    assert_eq!(found(&b, 8.0), [(12, 12, [2.0, 8.0])]);

    let off = delete_rounds(&b, 3.0, Vec::new()).unwrap();
    assert!(off.kept.is_empty(), "{:?}", off.kept);
    assert_eq!((off.steps.len(), off.taken.len()), (1, 1));
    near(&off.steps[0], (100.0 * 60.0 - (4.0 - PI) * 64.0) * 20.0);
    assert_eq!(off.steps[0].face_count(), 10);

    let off = delete_rounds(&b, 8.0, Vec::new()).unwrap();
    near(off.steps.last().unwrap(), 120_000.0);
    // none up to the limit: no step and nothing kept
    let off = delete_rounds(&b, 1.0, Vec::new()).unwrap();
    assert!(off.steps.is_empty() && off.taken.is_empty() && off.kept.is_empty());
}

/// Three rounds of 3 that meet at a corner of a block, and the ball patch between them: one set
/// of 4 faces and 3 rounds, and the sharp block without them.
#[test]
fn a_corner_patch_goes_with_its_rounds() {
    let b = box_solid(Vec3::ZERO, v(40.0, 30.0, 20.0)).unwrap();
    let b = fillet(&b, &[v(40.0, 30.0, 10.0), v(40.0, 15.0, 20.0), v(20.0, 30.0, 20.0)], 3.0).unwrap();
    assert_eq!(found(&b, 3.0), [(4, 3, [3.0, 3.0])]);
    let off = delete_rounds(&b, 3.0, Vec::new()).unwrap();
    near(off.steps.last().unwrap(), 24_000.0);
}

/// Rounds apart from each other are sets of their own: one of 2 and one of 4 on opposite edges.
#[test]
fn rounds_apart_are_sets_of_their_own() {
    let b = box_solid(Vec3::ZERO, v(40.0, 30.0, 20.0)).unwrap();
    let b = fillet(&b, &[v(20.0, 0.0, 20.0)], 2.0).unwrap();
    let b = fillet(&b, &[v(20.0, 30.0, 20.0)], 4.0).unwrap();
    assert_eq!(found(&b, 3.0), [(1, 1, [2.0, 2.0])]);
    assert_eq!(found(&b, 4.0).len(), 2);
    near(delete_rounds(&b, 3.0, Vec::new()).unwrap().steps.last().unwrap(), 24_000.0 - (1.0 - PI / 4.0) * 16.0 * 40.0);
}

/// A 2 mm hole, a 3 mm post, a slot 4 wide with half-round ends and a chamfer are no rounds; the
/// 1 mm round at the post's foot, inside a corner, is one.
#[test]
fn holes_posts_slot_ends_and_chamfers_are_no_rounds() {
    let b = box_solid(Vec3::ZERO, v(60.0, 40.0, 10.0)).unwrap();
    let up = v(0.0, 0.0, 1.0);
    let b = cut(&b, &cylinder(v(10.0, 10.0, -1.0), up, 2.0, 12.0).unwrap());
    let slot = join(&box_solid(v(20.0, 28.0, -1.0), v(30.0, 32.0, 11.0)).unwrap(), &cylinder(v(20.0, 30.0, -1.0), up, 2.0, 12.0).unwrap());
    let slot = join(&slot, &cylinder(v(30.0, 30.0, -1.0), up, 2.0, 12.0).unwrap());
    let b = cut(&b, &slot);
    let b = chamfer(&b, &[v(30.0, 0.0, 10.0)], 1.0).unwrap();
    let b = join(&b, &cylinder(v(45.0, 15.0, 10.0), up, 3.0, 8.0).unwrap());
    assert_eq!(found(&b, 5.0), []);
    let plain = volume(&b);
    let b = fillet(&b, &[v(48.0, 15.0, 10.0)], 1.0).unwrap();
    assert_eq!(found(&b, 5.0), [(1, 1, [1.0, 1.0])]);
    near(delete_rounds(&b, 5.0, Vec::new()).unwrap().steps.last().unwrap(), plain);
}

/// A round that runs from 2 to 4 counts by its largest radius.
#[test]
fn a_round_of_changing_radius_counts_by_its_largest() {
    let b = box_solid(Vec3::ZERO, v(40.0, 30.0, 20.0)).unwrap();
    let b = fillet_variable(&b, v(20.0, 30.0, 20.0), v(0.0, 30.0, 20.0), 2.0, 4.0).unwrap();
    assert_eq!(found(&b, 3.0), []);
    let sets = rounds_up_to(&b, 4.0).unwrap().sets;
    assert_eq!((sets.len(), sets[0].rounds), (1, 1), "{sets:?}");
    assert!((sets[0].radii[1] - 4.0).abs() < 5e-3, "{sets:?}");
}

/// A round that runs straight from 2 to 6 along 60 mm, cut off 15 mm along, where it is 3: the
/// face left counts by its own largest radius, not by the 6 of the edge it was made on.
#[test]
fn a_varying_round_cut_short_counts_by_what_is_left_of_it() {
    let b = box_solid(Vec3::ZERO, v(60.0, 30.0, 20.0)).unwrap();
    let b = fillet_variable(&b, v(30.0, 30.0, 20.0), v(0.0, 30.0, 20.0), 2.0, 6.0).unwrap();
    assert_eq!(found(&b, 5.9), []);
    let b = cut(&b, &box_solid(v(15.0, -1.0, -1.0), v(61.0, 31.0, 21.0)).unwrap());
    assert_eq!(found(&b, 2.9), []);
    let sets = rounds_up_to(&b, 3.1).unwrap().sets;
    let [set] = sets.as_slice() else { panic!("up to 3.1: {sets:?}; up to 6: {:?}", rounds_up_to(&b, 6.0)) };
    assert_eq!(set.rounds, 1, "{sets:?}");
    assert!((set.radii[1] - 3.0).abs() < 5e-3, "{sets:?}");
    near(delete_rounds(&b, 3.1, Vec::new()).unwrap().steps.last().unwrap(), 15.0 * 30.0 * 20.0);
}

/// Two posts of radius `r` from `foot` up to `top`, `1.2 r` each side of `foot` along x, and a web
/// between them that ends in an arc of `0.3 r` tangent to both. The arc is a round that turns 135
/// degrees. It can never come off: carried on, the posts' walls stay `0.4 r` apart and meet nowhere.
fn bridged(b: &Body, foot: Vec3, top: f64, r: f64) -> Body {
    let (up, height) = (v(0.0, 0.0, 1.0), top - foot.z);
    let mut b = b.clone();
    for side in [-1.2, 1.2] {
        b = join(&b, &cylinder(v(foot.x + side * r, foot.y, foot.z), up, r, height).unwrap());
    }
    // The arc's centre is 1.3 r from each post's axis, 0.5 r in front of the line through both; it
    // meets a post r of the way there.
    let (half, front) = (1.2 * r * (1.0 - 1.0 / 1.3), 0.5 * r / 1.3);
    let web = box_solid(v(foot.x - half, foot.y - 0.2 * r, foot.z), v(foot.x + half, foot.y + front, top)).unwrap();
    cut(&join(&b, &web), &cylinder(v(foot.x, foot.y + 0.5 * r, foot.z), up, 0.3 * r, height).unwrap())
}

/// A block 60 x 60 x 20 with two bridged posts on it ([`bridged`]): the arc between them, of 1.5,
/// cannot be taken off; the block's edge round of 2 can. So one comes off and the other is named,
/// with a point on it and the kernel's reason.
#[test]
fn a_round_that_cannot_come_off_is_named_and_the_others_go() {
    let b = box_solid(Vec3::ZERO, v(60.0, 60.0, 20.0)).unwrap();
    let b = bridged(&b, v(30.0, 30.0, 20.0), 50.0, 5.0);
    let b = fillet(&b, &[v(0.0, 30.0, 20.0)], 2.0).unwrap();
    let before = volume(&b);
    let off = delete_rounds(&b, 3.0, Vec::new()).unwrap();
    let taken: Vec<[f64; 2]> = off.taken.iter().map(|s| s.radii).collect();
    assert_eq!(taken, [[2.0, 2.0]]);
    let [kept] = off.kept.as_slice() else { panic!("{:?}", off.kept) };
    assert!((kept.set.radii[1] - 1.5).abs() < 5e-3 && !kept.why.is_empty() && kept.at.is_some(), "{kept:?}");
    near(off.steps.last().unwrap(), before + (1.0 - PI / 4.0) * 4.0 * 60.0);
}

/// A post of radius 10 and an arm of radius 6 out of it: the round of 1 where they meet, a ring of
/// free-form faces, comes off, and the part is what it was before it was rounded.
#[test]
fn a_free_form_round_between_an_arm_and_a_post_comes_off() {
    let b = box_solid(Vec3::ZERO, v(60.0, 60.0, 20.0)).unwrap();
    let b = join(&b, &cylinder(v(30.0, 30.0, 20.0), v(0.0, 0.0, 1.0), 10.0, 30.0).unwrap());
    let sharp = join(&b, &cylinder(v(30.0, 30.0, 38.0), v(1.0, 0.0, 0.0), 6.0, 30.0).unwrap());
    let b = fillet(&sharp, &[v(40.0, 30.0, 44.0)], 1.0).unwrap();
    let off = delete_rounds(&b, 1.5, Vec::new()).unwrap();
    assert!(off.kept.is_empty(), "{:?}", off.kept);
    let last = off.steps.last().unwrap();
    near(last, volume(&sharp));
    assert_eq!(last.face_count(), sharp.face_count());
}

/// 25 posts of radius 6 on a plate, each with a round of 1 at its foot, and beside `stuck` of them
/// two bridged posts, whose arc of 0.75 cannot be taken off ([`bridged`]).
fn posts(stuck: usize) -> Body {
    let up = v(0.0, 0.0, 1.0);
    let at: Vec<(f64, f64)> = (0..25).map(|i| (20.0 + 40.0 * f64::from(i / 5), 20.0 + 40.0 * f64::from(i % 5))).collect();
    let mut b = box_solid(Vec3::ZERO, v(200.0, 200.0, 10.0)).unwrap();
    for &(x, y) in &at {
        b = join(&b, &cylinder(v(x, y, 10.0), up, 6.0, 24.0).unwrap());
    }
    for &(x, y) in &at[..stuck] {
        b = bridged(&b, v(x + 20.0, y, 10.0), 34.0, 2.5);
    }
    let feet: Vec<Vec3> = at.iter().map(|&(x, y)| v(x, y + 6.0, 10.0)).collect();
    fillet(&b, &feet, 1.0).unwrap()
}

/// The work with 1, 5 and 20 refused rounds among 25 that come off, counted, so it cannot grow back
/// (a pick in several pieces had the body copied for every try). Halving asks at most two picks a
/// level for each refused set, and one for all at first. Only a set asked on its own has its gap
/// tried, once, by its neighbours: its edges are not proved smooth, so it is not tried as a ring.
/// What giving up that proof costs is counted in solidcore-ops' tests
/// (`an_unproved_edge_is_given_up_at_once`). Each foot's round holds `2 pi (7 (1 - pi/4) - 1/6)`:
/// the corner `1 - sqrt(1 - u^2)` high at `7 - u` from the axis, for `u` from 0 to 1.
#[test]
fn refused_rounds_cost_a_few_asks_and_one_try_each() {
    let foot = 2.0 * PI * (7.0 * (1.0 - PI / 4.0) - 1.0 / 6.0);
    for stuck in [1_usize, 5, 20] {
        let b = posts(stuck);
        let before = volume(&b);
        for count in [&ASKED, &TRIED] {
            count.with(|n| n.set(0));
        }
        let off = delete_rounds(&b, 1.0, Vec::new()).unwrap();
        let [asked, tried] = [&ASKED, &TRIED].map(|count| count.with(std::cell::Cell::get));
        assert_eq!((off.taken.len(), off.kept.len()), (25, stuck));
        near(off.steps.last().unwrap(), before - 25.0 * foot);
        let levels = (25 + stuck).next_power_of_two().ilog2() as usize;
        assert!(asked <= 1 + 2 * levels * stuck, "{stuck} refused: {asked} asks");
        assert_eq!(tried, stuck, "{stuck} refused");
        // each is told the reason it is refused for when it is picked by itself
        for kept in off.kept.iter().take(1) {
            assert_eq!(kept.why, delete_faces(&b, &kept.set.faces).unwrap_err().to_string());
        }
    }
}

/// A limit that is no radius is refused.
#[test]
fn a_limit_of_nothing_is_refused() {
    let b = box_solid(Vec3::ZERO, v(4.0, 3.0, 2.0)).unwrap();
    for limit in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(rounds_up_to(&b, limit).is_err(), "{limit}");
    }
}
