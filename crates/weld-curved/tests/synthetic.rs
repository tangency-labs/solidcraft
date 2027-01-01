//! The curved-face bead builder on joints made here from the kernel's own solids (no model file):
//! a post on a plate, a leaning brace on a plate, and a post coped over a tube with rounded
//! corners, where a leg crosses from the flat onto the corner and on down the side. Every line
//! of the report starts with CURVED.
//!
//! Run: `cargo test -p solidcraft-weld-curved --test synthetic -- --nocapture`

use std::f64::consts::{PI, SQRT_2};

use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{Body, BoolOp, FaceSurface, PointClass};
use solidcraft_weld_curved::{
    Bead, Cover, EndShape, Ends, Finish, Joint, Length, Refusal, Size, fillet, fillet_length_sewn, fillet_sewn_ended, shaped_end,
};

/// Where the joints stand: as far from the origin as Test_Frame's upper joint.
const AT: Vec3 = Vec3::new(212.0, -137.5, 418.25);

fn made(body: solidcraft_kernel::Result<Option<Body>>) -> Body {
    body.expect("a boolean").expect("a solid left")
}

/// The roots of `wall` on `seat`: each edge of `wall` round a cylinder face of `radius` whose
/// middle lies on `seat`, with the face of `seat` under it.
fn roots(wall: &Body, radius: f64, seat: &Body) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    for edge in 0..wall.edge_count() {
        let Some(curve) = wall.edge_curve(edge) else { continue };
        let [a, b] = curve.interval();
        let Some(middle) = curve.point(0.5 * (a + b)) else { continue };
        let on_wall = |f: &usize| matches!(solidcraft_kernel::face_surface(wall, *f), Some(FaceSurface::Cylinder { radius: r, .. }) if (r - radius).abs() < 1e-6);
        let Some(wall_face) = wall.topology().edge_faces(edge).into_iter().find(on_wall) else { continue };
        let Some((_, seat_face)) = seat.face_and_dist_at(middle, 1e-3) else { continue };
        out.push((edge, wall_face, seat_face));
    }
    out
}

/// Every root of `wall` on `seat` welded on its own; one CURVED line each.
fn weld(label: &str, wall: &Body, radius: f64, seat: &Body, size: Size) -> Vec<Result<Bead, Refusal>> {
    let found = roots(wall, radius, seat);
    println!("CURVED {label}: {} roots", found.len());
    found
        .into_iter()
        .map(|(edge, wall_face, seat_face)| {
            let got = fillet(&Joint { wall, wall_face, edge, seat, seat_face, others: &[] }, size);
            match &got {
                Ok(bead) => {
                    let s = bead.stats;
                    println!(
                        "CURVED   {label} edge {edge}: {} solids, {} faces, {} segments, {} pieces, {:.1} of {:.1} mm, open {:.0}..{:.0} deg, {:.1} mm3 | read {:.2} ms ({} sections), sew {:.2} ms | {:?}",
                        bead.bodies.len(),
                        s.faces,
                        s.segments,
                        s.pieces,
                        s.covered,
                        s.length,
                        s.open[0],
                        s.open[1],
                        volume(bead),
                        s.trace * 1e3,
                        s.sections,
                        s.sew * 1e3,
                        bead.notices
                    );
                }
                Err(e) => println!("CURVED   {label} edge {edge}: REFUSED: {e}"),
            }
            got
        })
        .collect()
}

fn volume(bead: &Bead) -> f64 {
    bead.bodies.iter().map(|b| b.volume_at(1e-6).unwrap_or(f64::NAN)).sum()
}

/// Every bead built, each solid one sound lump; their volume in all.
fn sound(label: &str, beads: &[Result<Bead, Refusal>]) -> f64 {
    assert!(!beads.is_empty(), "{label}: no root found");
    let mut total = 0.0;
    for bead in beads {
        let bead = bead.as_ref().unwrap_or_else(|e| panic!("{label}: {e}"));
        for body in &bead.bodies {
            solidcraft_kernel::check_kept(body).unwrap_or_else(|e| panic!("{label}: {e}"));
            assert_eq!(body.lumps().map(|l| l.len()).unwrap_or(0), 1, "{label}: lumps");
        }
        total += volume(bead);
    }
    println!("CURVED {label}: {total:.2} mm3 in all");
    total
}

fn post_on_plate() -> (Body, Body) {
    let plate = solidcraft_kernel::box_solid(AT + Vec3::new(-60.0, -60.0, -12.0), AT + Vec3::new(60.0, 60.0, 0.0)).expect("a plate");
    let post = solidcraft_kernel::cylinder(AT, Vec3::Z, 19.0, 50.0).expect("a post");
    (post, plate)
}

/// A flat fillet round a post on a plate is a ring of triangle section: its volume is the
/// triangle's area times the way its centre goes round (legs z: 2 pi (r + z/3) z^2 / 2).
#[test]
fn a_post_on_a_plate_gets_its_ring() {
    let (post, plate) = post_on_plate();
    let beads = weld("post on plate, flat", &post, 19.0, &plate, Size { legs: [4.0, 4.0], finish: Finish::Flat });
    let total = sound("post on plate, flat", &beads);
    let want = 2.0 * PI * (19.0 + 4.0 / 3.0) * 8.0;
    assert!((total - want).abs() < 1e-3 * want, "{total} against {want}");
    let faces: usize = beads.iter().flatten().map(|b| b.stats.faces).sum();
    assert!(faces <= 60, "{faces} faces");
    assert!(beads.iter().flatten().all(|b| b.notices.is_empty()), "notices");
    // The bead is in the corner outside the post, not in the post.
    let inside = |p: Vec3| beads.iter().flatten().flat_map(|b| &b.bodies).any(|b| matches!(b.classify_point(p), Ok(PointClass::Inside)));
    assert!(inside(AT + Vec3::new(20.0, 0.0, 1.0)) && inside(AT + Vec3::new(0.0, -20.5, 0.5)));
    assert!(!inside(AT + Vec3::new(18.5, 0.0, 1.0)) && !inside(AT + Vec3::new(20.0, 0.0, -0.5)) && !inside(AT + Vec3::new(22.5, 0.0, 2.5)));
}

/// The same ring with a throat with penetration of 4 (W106). Its section is the circle through both toes and the
/// point 4 from the line between them: legs 4 put them 4 √2 apart, so its radius is (4² + 8) / (2 · 4) = 3 and its
/// middle 1 from that line, towards the corner. The arc turns 2 (π - acos(1/3)) = 3.82127 and is laid in 12 strips of
/// 0.31844 each: 12 · ½ · 3² · sin 0.31844 = 16.907 and the triangle to the line, ½ · 4 √2 · 1 = 2.828: 19.735 mm².
/// The centroid of its 12 corners' polygon lies 1.7428 from the line, whose middle is 2 out from the post: 19 + 2 -
/// 1.7428 / √2 = 19.7677 from the axis, and once round that is 2451.2 mm³. It has no leg on either part, a face and
/// 12 strips a segment.
#[test]
fn a_ring_with_a_penetration_is_one_arc_from_toe_to_toe_w106() {
    let (post, plate) = post_on_plate();
    let size = Size { legs: [4.0, 4.0], finish: Finish::Flat };
    let ends = Ends { deep: Some(4.0), ..Ends::both(End::Square) };
    let bead = |(edge, wall_face, seat_face): (usize, usize, usize)| {
        let joint = Joint { wall: &post, wall_face, edge, seat: &plate, seat_face, others: &[] };
        fillet_sewn_ended(&joint, size, &ends).map(|sewn| sewn.bead)
    };
    let beads: Vec<_> = roots(&post, 19.0, &plate).into_iter().map(bead).collect();
    let total = sound("post on plate, fused", &beads);
    assert!((total - 2451.2).abs() < 1e-3 * 2451.2, "{total}");
    for bead in beads.iter().flatten() {
        let caps = bead.stats.faces - 13 * bead.stats.segments;
        assert!(caps == 0 || caps == 2, "{} faces in {} segments", bead.stats.faces, bead.stats.segments);
    }
    let inside = |p: Vec3| beads.iter().flatten().flat_map(|b| &b.bodies).any(|b| matches!(b.classify_point(p), Ok(PointClass::Inside)));
    // under the corner, the circle's far side is at 21 - 4 / √2 = 18.17 and 0.83 under the plate's face
    assert!(inside(AT + Vec3::new(18.4, 0.0, -0.6)) && inside(AT + Vec3::new(20.0, 0.0, 1.0)) && !inside(AT + Vec3::new(18.0, 0.0, -1.0)));

    // no deeper than the bead is thick (2.83): the arc through the corner, the half circle on the line in 12 strips of
    // 15 degrees, 12 · ½ · 8 · sin 15° = 12.42 mm² where the legs' triangle is 8; its middle runs farther out than the
    // root does, so more than that for each mm of root
    let ends = Ends { deep: Some(1.0), ..ends };
    let (edge, wall_face, seat_face) = roots(&post, 19.0, &plate)[0];
    let joint = Joint { wall: &post, wall_face, edge, seat: &plate, seat_face, others: &[] };
    let bead = fillet_sewn_ended(&joint, size, &ends).unwrap_or_else(|e| panic!("{e}")).bead;
    let each = volume(&bead) / bead.stats.length;
    assert!(each > 12.42 && each < 14.0 && !bead.stats.unfused, "{each}");
}

/// A penetration that reaches in farther than a post is round folds its root over itself: the bead stays, without it.
/// Legs 4 and a depth of 5 on a post of radius 2: the root's circle has the radius (25 + 8) / 10 = 3.3 and its middle
/// 2 - 1.7 / √2 = 0.80 out from the post's side, so it goes 2.50 in, past the post's axis.
#[test]
fn a_root_that_folds_over_itself_leaves_the_bead_w106() {
    let post = solidcraft_kernel::cylinder(AT, Vec3::Z, 2.0, 30.0).unwrap();
    let plate = solidcraft_kernel::box_solid(AT + Vec3::new(-20.0, -20.0, -8.0), AT + Vec3::new(20.0, 20.0, 0.0)).unwrap();
    let sewn = |deep: Option<f64>| {
        let bead = |(edge, wall_face, seat_face): (usize, usize, usize)| {
            let joint = Joint { wall: &post, wall_face, edge, seat: &plate, seat_face, others: &[] };
            let ends = Ends { deep, ..Ends::both(End::Square) };
            fillet_sewn_ended(&joint, Size { legs: [4.0, 4.0], finish: Finish::Flat }, &ends).unwrap_or_else(|e| panic!("{e}")).bead
        };
        let beads: Vec<Bead> = roots(&post, 2.0, &plate).into_iter().map(bead).collect();
        (beads.iter().map(volume).sum::<f64>(), beads.iter().any(|bead| bead.stats.unfused))
    };
    let (bare, told) = sewn(None);
    assert!(!told);
    let (kept, told) = sewn(Some(5.0));
    assert!(told && (kept - bare).abs() < 1e-6 * bare, "{kept} for {bare}");
}

/// A slot 8 mm wide in the plate, from under the post out past the ring (B14-7): the ring stops at
/// the slot's two walls. It was laid on in the air over the slot. Round the post the slot takes
/// 2 asin(4 / 19) of the turn.
#[test]
fn a_ring_stops_at_a_slot_under_it() {
    let (post, plate) = post_on_plate();
    let slot = solidcraft_kernel::box_solid(AT + Vec3::new(10.0, -4.0, -20.0), AT + Vec3::new(40.0, 4.0, 5.0)).expect("a slot");
    let plate = made(solidcraft_kernel::boolean(&plate, &slot, BoolOp::Cut));
    let beads = weld("post over a slot", &post, 19.0, &plate, Size { legs: [4.0, 4.0], finish: Finish::Flat });
    let total = sound("post over a slot", &beads);
    let open = 2.0 * cad_geom::det::asin(4.0 / 19.0);
    let want = (2.0 * PI - open) * (19.0 + 4.0 / 3.0) * 8.0;
    assert!((total - want).abs() < 1e-3 * want, "{total} against {want}");
    let bare: f64 = beads.iter().flatten().map(|b| b.stats.bare).sum();
    assert!((bare - 19.0 * open).abs() < 0.01, "{bare} mm of root over the slot");
    let inside = |p: Vec3| beads.iter().flatten().flat_map(|b| &b.bodies).any(|b| matches!(b.classify_point(p), Ok(PointClass::Inside)));
    assert!(!inside(AT + Vec3::new(20.0, 0.0, 1.0)) && inside(AT + Vec3::new(-20.0, 0.0, 1.0)));
}

/// W586: a hole of radius 8 in the plate, its near side 2 from the post, lies under the ring's toe (radius 23) for 11.8
/// degrees each way: cos = (23² + 29² - 8²) / (2 · 23 · 29). The joint is whole, so a length of the ring has its legs
/// over it: 10 degrees wholly over the hole, and 40 that start and that end over its middle, each 8 mm2 by its angle
/// by 19 + 4/3. The leg on the plate was cut to 2 there.
#[test]
fn a_length_over_a_hole_under_its_toe_keeps_its_legs_w586() {
    let (post, plate) = post_on_plate();
    let found = roots(&post, 19.0, &plate);
    let (edge, wall_face, _) = *found.first().expect("a root");
    let curve = post.edge_curve(edge).expect("the root's curve");
    let [a, b] = curve.interval();
    let point = |t: f64| curve.point(t).expect("a point of the root");
    let out = (point(0.5 * (a + b)) - AT).normalized().expect("a way out");
    let hole = solidcraft_kernel::cylinder(AT + out * 29.0 - Vec3::Z * 20.0, Vec3::Z, 8.0, 30.0).expect("a hole");
    let plate = made(solidcraft_kernel::boolean(&plate, &hole, BoolOp::Cut));
    let (_, seat_face) = plate.face_and_dist_at(AT - out * 25.0, 1e-3).expect("the plate's top");
    let joint = Joint { wall: &post, wall_face, edge, seat: &plate, seat_face, others: &[] };
    let turn = 360.0 / found.len() as f64;
    for on in [[-5.0, 5.0], [0.0, 40.0], [-40.0, 0.0]] {
        let on = on.map(|degrees: f64| 0.5 * (a + b) + (b - a) * degrees / turn);
        let length = Length { on, shapes: [None, None] };
        let size = Size { legs: [4.0, 4.0], finish: Finish::Flat };
        let sewn = fillet_length_sewn(&joint, size, &Ends::both(End::Square), &length).unwrap_or_else(|e| panic!("{on:?}: {e}"));
        let total = sound("a length over a hole", &[Ok(sewn.bead)]);
        let angle = 2.0 * cad_geom::det::asin((point(on[1]) - point(on[0])).len() / 38.0);
        let want = 8.0 * angle * (19.0 + 4.0 / 3.0);
        assert!((total - want).abs() < 2e-3 * want, "{on:?}: {total} against {want}");
    }
}

/// W586: a web 40 mm long, legs 4, an opening under the toe over its last 10 mm: a notch in the plate 2 mm from the
/// web, or the web itself cut down to 2 mm. The bead keeps its legs to its end, 8 x 40 = 320 mm3 (it was cut to 2 there).
/// The web's top falling at 45 degrees to a nose 1 high is no opening but its shape: the leg up it follows the slope
/// from 3 mm before the end, 8 x 37 + 15 = 311 mm3 (the triangle 4 wide and 4 to 1 high, 2 x 7.5).
#[test]
fn an_opening_that_runs_out_at_a_root_s_end_keeps_the_legs_and_a_nose_does_not_w586() {
    let solid = |lo: [f64; 3], hi: [f64; 3]| solidcraft_kernel::box_solid(AT + Vec3::from(lo), AT + Vec3::from(hi)).expect("a box");
    let less = |a: &Body, b: &Body| made(solidcraft_kernel::boolean(a, b, BoolOp::Cut));
    let (plate, web) = (solid([-60.0, -60.0, -12.0], [60.0, 60.0, 0.0]), solid([-20.0, -4.0, 0.0], [20.0, 4.0, 30.0]));
    let nose = AT + Vec3::new(20.0, 0.0, 1.0);
    let turn = solidcraft_kernel::affine::rotation(nose.into(), [0.0, 1.0, 0.0], 0.25 * PI).expect("a turn");
    let over = solidcraft_kernel::transform_matrix(&solid([-30.0, -10.0, 1.0], [70.0, 10.0, 51.0]), turn).expect("what the slope cuts off");
    for (what, web, plate, want) in [
        ("a notch in the plate", web.clone(), less(&plate, &solid([10.0, -61.0, -13.0], [61.0, -6.0, 1.0])), 320.0),
        ("a step in the web", less(&web, &solid([10.0, -5.0, 2.0], [21.0, 5.0, 31.0])), plate.clone(), 320.0),
        ("a nose", less(&web, &over), plate.clone(), 311.0),
    ] {
        let toe = AT + Vec3::new(0.0, -4.0, 0.0);
        let middle = |e: usize| {
            let curve = web.edge_curve(e)?;
            let [a, b] = curve.interval();
            curve.point(0.5 * (a + b))
        };
        let edge = (0..web.edge_count()).find(|&e| middle(e).is_some_and(|p| (p - toe).len() < 1e-6)).expect("the web's lower edge");
        let upright =
            |f: &usize| matches!(solidcraft_kernel::face_surface(&web, *f), Some(FaceSurface::Plane { normal, .. }) if normal.vec().z.abs() < 0.5);
        let wall_face = web.topology().edge_faces(edge).into_iter().find(upright).expect("the web's side");
        let (_, seat_face) = plate.face_and_dist_at(toe - Vec3::Y, 1e-3).expect("the plate's top");
        let joint = Joint { wall: &web, wall_face, edge, seat: &plate, seat_face, others: &[] };
        let bead = fillet(&joint, Size { legs: [4.0, 4.0], finish: Finish::Flat }).unwrap_or_else(|e| panic!("{what}: {e}"));
        let total = sound(what, &[Ok(bead)]);
        assert!((total - want).abs() < 0.5, "{what}: {total} mm3, not {want}");
    }
}

/// A 40 mm tube with a 3 mm wall laid across the ring cuts it off at its outer skin: the bead
/// under its wall goes, and so does the bead in its hollow. Two stretches are left.
#[test]
fn a_tube_across_the_ring_cuts_it_at_its_outer_skin() {
    let (post, plate) = post_on_plate();
    let outer = solidcraft_kernel::cylinder(AT + Vec3::new(-60.0, 1.3, 18.0), Vec3::X, 20.0, 120.0).expect("a tube's outside");
    let bore = solidcraft_kernel::cylinder(AT + Vec3::new(-70.0, 1.3, 18.0), Vec3::X, 17.0, 140.0).expect("a tube's bore");
    let tube = made(solidcraft_kernel::boolean(&outer, &bore, BoolOp::Cut));
    let cover = Cover::new(&tube);
    let size = Size { legs: [4.0, 4.0], finish: Finish::Flat };
    let mut bodies = Vec::new();
    for (edge, wall_face, seat_face) in roots(&post, 19.0, &plate) {
        let bead =
            fillet(&Joint { wall: &post, wall_face, edge, seat: &plate, seat_face, others: &[&cover] }, size).unwrap_or_else(|e| panic!("{e}"));
        println!("CURVED   ring under a tube, edge {edge}: {} solids, cut {:.2} ms | {:?}", bead.bodies.len(), bead.stats.trim * 1e3, bead.notices);
        bodies.extend(bead.bodies);
    }
    let volume: f64 = bodies.iter().map(|b| b.volume_at(1e-6).unwrap_or(f64::NAN)).sum();
    let whole = 2.0 * PI * (19.0 + 4.0 / 3.0) * 8.0;
    println!("CURVED ring under a tube: {} solids, {volume:.1} of the whole ring's {whole:.1} mm3", bodies.len());
    for body in &bodies {
        solidcraft_kernel::check_kept(body).unwrap_or_else(|e| panic!("{e}"));
    }
    assert!(volume > 0.4 * whole && volume < 0.8 * whole, "{volume} of {whole}");
    let inside = |p: Vec3| bodies.iter().any(|b| matches!(b.classify_point(p), Ok(PointClass::Inside)));
    // Away from the tube the ring is whole; in the tube's hollow and under its wall there is none.
    assert!(inside(AT + Vec3::new(0.0, 20.0, 1.0)) && inside(AT + Vec3::new(0.0, -20.0, 1.0)));
    assert!(!inside(AT + Vec3::new(20.0, 1.3, 2.5)) && !inside(AT + Vec3::new(-20.0, 1.3, 2.5)), "bead left in the tube's hollow");
    assert!(!inside(AT + Vec3::new(19.5, 1.3, 0.3)), "bead left under the tube's wall");
}

/// A web 40 mm long, legs 4, runs 15 mm into a block that stands on the same plate (W205): the bead is
/// sewn no further into the block than the first section wholly in it, and is cut to the same solid
/// as one sewn all along: 25 mm of 8 mm2, two legs, a face and two ends.
#[test]
fn a_bead_that_runs_into_a_block_is_sewn_short_of_it_w205() {
    let plate = solidcraft_kernel::box_solid(AT + Vec3::new(-60.0, -60.0, -12.0), AT + Vec3::new(60.0, 60.0, 0.0)).expect("a plate");
    let web = solidcraft_kernel::box_solid(AT + Vec3::new(-20.0, -4.0, 0.0), AT + Vec3::new(20.0, 4.0, 30.0)).expect("a web");
    let block = solidcraft_kernel::box_solid(AT + Vec3::new(5.0, -25.0, 0.0), AT + Vec3::new(50.0, 25.0, 20.0)).expect("a block");
    let toe = AT + Vec3::new(0.0, -4.0, 0.0);
    let middle = |e: usize| {
        let curve = web.edge_curve(e)?;
        let [a, b] = curve.interval();
        curve.point(0.5 * (a + b))
    };
    let edge = (0..web.edge_count()).find(|&e| middle(e).is_some_and(|p| (p - toe).len() < 1e-6)).expect("the web's lower edge");
    let upright =
        |f: &usize| matches!(solidcraft_kernel::face_surface(&web, *f), Some(FaceSurface::Plane { normal, .. }) if normal.vec().z.abs() < 0.5);
    let wall_face = web.topology().edge_faces(edge).into_iter().find(upright).expect("the web's side");
    let (_, seat_face) = plate.face_and_dist_at(toe, 1e-3).expect("the plate's top");
    let (cover, size) = (Cover::new(&block), Size { legs: [4.0, 4.0], finish: Finish::Flat });
    let sew = |others: &[&Cover]| {
        fillet_sewn_ended(&Joint { wall: &web, wall_face, edge, seat: &plate, seat_face, others }, size, &Ends::both(End::Square)).expect("a bead")
    };
    let mm3 = |body: &Body| body.volume_at(1e-6).expect("a volume");
    let (short, long) = (sew(&[&cover]), sew(&[]));
    assert!((mm3(&long.bead.bodies[0]) - 320.0).abs() < 0.1);
    let sewn = mm3(&short.bead.bodies[0]);
    assert!(sewn > 200.0 && sewn < 8.0 * 27.0, "{sewn} mm3 sewn");
    let cut = short.trimmed(&[&cover]);
    let slow = made(solidcraft_kernel::boolean(&long.bead.bodies[0], &block, BoolOp::Cut));
    assert_eq!((cut.bodies.len(), cut.cut.as_slice()), (1, &[0_usize][..]), "{:?}", cut.notices);
    assert_eq!((cut.bodies[0].face_count(), slow.face_count()), (5, 5));
    assert!((mm3(&cut.bodies[0]) - 200.0).abs() < 0.1 && (mm3(&slow) - 200.0).abs() < 0.1, "{} and {}", mm3(&cut.bodies[0]), mm3(&slow));
}

/// The same ring with a concave face (throat 3, dipped 1, as Run 27 welded the frame): about two
/// thirds of the flat ring of the same legs, in a few strips.
#[test]
fn a_concave_ring_is_strips_between_its_toes() {
    let (post, plate) = post_on_plate();
    let leg = 4.0 * SQRT_2;
    let beads = weld("post on plate, concave", &post, 19.0, &plate, Size { legs: [leg, leg], finish: Finish::Concave { depth: 1.0 } });
    let total = sound("post on plate, concave", &beads);
    let flat = 2.0 * PI * (19.0 + leg / 3.0) * 0.5 * leg * leg;
    assert!(total > 0.62 * flat && total < 0.70 * flat, "{total} against the flat ring's {flat}");
    // The face's middle is dipped: a point between the flat face and the concave one is outside.
    let inside = |p: Vec3| beads.iter().flatten().flat_map(|b| &b.bodies).any(|b| matches!(b.classify_point(p), Ok(PointClass::Inside)));
    let half = 0.5 * leg;
    assert!(inside(AT + Vec3::new(19.0 + 0.5 * half, 0.0, 0.5 * half)));
    assert!(!inside(AT + Vec3::new(19.0 + half - 0.2, 0.0, half - 0.2)));
}

/// A brace leaning 30 degrees on a plate: its root is an ellipse, its wall leg runs along
/// ellipse arcs on the brace's own cylinder, and the two faces open from 60 to 120 degrees.
#[test]
fn a_leaning_brace_on_a_plate_gets_its_bead() {
    let plate = solidcraft_kernel::box_solid(AT + Vec3::new(-80.0, -60.0, -12.0), AT + Vec3::new(80.0, 60.0, 0.0)).expect("a plate");
    let axis = Vec3::new(0.5, 0.0, 0.75_f64.sqrt());
    let rod = solidcraft_kernel::cylinder(AT - axis * 40.0, axis, 19.0, 120.0).expect("a rod");
    let below = solidcraft_kernel::box_solid(AT + Vec3::new(-200.0, -200.0, -200.0), AT + Vec3::new(200.0, 200.0, 0.0)).expect("a block");
    let brace = made(solidcraft_kernel::boolean(&rod, &below, BoolOp::Cut));
    let beads = weld("leaning brace, flat", &brace, 19.0, &plate, Size { legs: [4.0, 4.0], finish: Finish::Flat });
    let total = sound("leaning brace, flat", &beads);
    assert!(total > 850.0 && total < 1200.0, "{total}");
    let (least, most) = beads.iter().flatten().fold((f64::INFINITY, 0.0_f64), |(lo, hi), b| (lo.min(b.stats.open[0]), hi.max(b.stats.open[1])));
    assert!((least - 60.0).abs() < 2.0 && (most - 120.0).abs() < 2.0, "open {least}..{most}");
    let covered: f64 = beads.iter().flatten().map(|b| b.stats.covered / b.stats.length).fold(1.0, f64::min);
    assert!(covered > 0.999, "covered {covered}");
}

/// A 40 mm web on a plate, legs 4: its bead with square, tapered and rounded ends. A rounded end is
/// 1.4 legs long, a tapered one four and a half, and both are 0.3 mm high at the tip, so the volumes are known: the triangle's area (8 mm2)
/// times the length, with the mean square of the end's share over each end.
#[test]
fn free_ends_are_tapered_and_rounded() {
    let plate = solidcraft_kernel::box_solid(AT + Vec3::new(-60.0, -60.0, -12.0), AT + Vec3::new(60.0, 60.0, 0.0)).expect("a plate");
    let web = solidcraft_kernel::box_solid(AT + Vec3::new(-20.0, -4.0, 0.0), AT + Vec3::new(20.0, 4.0, 30.0)).expect("a web");
    let toe = AT + Vec3::new(0.0, -4.0, 0.0);
    let edge = (0..web.edge_count())
        .find(|&e| {
            web.edge_curve(e).is_some_and(|c| {
                let [a, b] = c.interval();
                c.point(0.5 * (a + b)).is_some_and(|p| (p - toe).len() < 1e-6)
            })
        })
        .expect("the web's lower edge");
    let upright =
        |f: &usize| matches!(solidcraft_kernel::face_surface(&web, *f), Some(FaceSurface::Plane { normal, .. }) if normal.vec().z.abs() < 0.5);
    let wall_face = web.topology().edge_faces(edge).into_iter().find(upright).expect("the web's side");
    let (_, seat_face) = plate.face_and_dist_at(toe, 1e-3).expect("the plate's top");
    let floor = 0.3 / 4.0;
    let rest = 1.0 - floor;
    for (end, length) in [
        (End::Square, 40.0),
        // the mean square of floor + rest * sin, over a quarter turn
        (End::Taper, 4.0 + 36.0 * (floor * floor + 4.0 * floor * rest / PI + 0.5 * rest * rest)),
        (End::Round, 28.8 + 11.2 * (1.0 - (1.0 - floor * floor) / 3.0)),
    ] {
        let joint = Joint { wall: &web, wall_face, edge, seat: &plate, seat_face, others: &[] };
        let sewn =
            fillet_sewn_ended(&joint, Size { legs: [4.0, 4.0], finish: Finish::Flat }, &Ends::both(end)).unwrap_or_else(|e| panic!("{end:?}: {e}"));
        let total = sound(&format!("web with {end:?} ends"), &[Ok(sewn.bead)]);
        assert!((total - 8.0 * length).abs() < 1.0, "{end:?}: {total} mm3, not {}", 8.0 * length);
    }

    // W463: 30 mm of it from 5 mm on, square, and tapered: both ends reach to its middle, 15 of their 18 mm;
    // and the last 10 mm of a tapered end whose tip lies 8 mm back on a root before this one
    let joint = Joint { wall: &web, wall_face, edge, seat: &plate, seat_face, others: &[] };
    let size = Size { legs: [4.0, 4.0], finish: Finish::Flat };
    let curve = web.edge_curve(edge).expect("the edge's curve");
    let [a, b] = curve.interval();
    let t = |mm: f64| a + (b - a) * mm / 40.0;
    let (long, least) = shaped_end(&joint, t(5.0), size.legs, End::Taper).expect("a tapered end");
    assert!((long - 18.0).abs() < 1e-9 && (least - floor).abs() < 1e-9, "{long} mm, {least} at the tip");
    let taper = |tip: Vec3, until: f64, reach: f64| Some(EndShape { end: End::Taper, tip, until: t(until), reach, floor });
    let point = |mm: f64| curve.point(t(mm)).expect("a point of the edge");
    let before = point(0.0) + (point(0.0) - point(8.0));
    let mean = floor * floor + 4.0 * floor * rest / PI + 0.5 * rest * rest;
    // the same over the share from u = 8/18 to 1: the sine's mean there, and its square's
    let (u, q) = (8.0 / 18.0, PI / 2.0);
    let sine = cad_geom::det::cos(u * q) / q / (1.0 - u);
    let square = 0.5 * (1.0 + cad_geom::det::sin(2.0 * u * q) / (2.0 * q) / (1.0 - u));
    let late = floor * floor + 2.0 * floor * rest * sine + rest * rest * square;
    for (label, on, shapes, length) in [
        ("30 mm, square", [5.0, 35.0], [None, None], 30.0),
        ("30 mm, tapered", [5.0, 35.0], [taper(point(5.0), 20.0, 15.0), taper(point(35.0), 20.0, 15.0)], 30.0 * mean),
        ("10 mm of a taper", [0.0, 10.0], [taper(before, 10.0, 18.0), None], 10.0 * late),
    ] {
        let length_of = Length { on: on.map(t), shapes };
        let sewn = fillet_length_sewn(&joint, size, &Ends::both(End::Square), &length_of).unwrap_or_else(|e| panic!("{label}: {e}"));
        let total = sound(label, &[Ok(sewn.bead)]);
        assert!((total - 8.0 * length).abs() < 1.0, "{label}: {total} mm3, not {}", 8.0 * length);
    }
}

/// A 40 mm tube with 6 mm corners along x, its top at z = 0: two blocks and four rods joined.
fn rounded_tube() -> Body {
    let block = |lo: [f64; 3], hi: [f64; 3]| solidcraft_kernel::box_solid(AT + Vec3::from(lo), AT + Vec3::from(hi)).expect("a block");
    let mut tube = made(solidcraft_kernel::boolean(
        &block([-80.0, -20.0, -34.0], [80.0, 20.0, -6.0]),
        &block([-80.0, -14.0, -40.0], [80.0, 14.0, 0.0]),
        BoolOp::Union,
    ));
    for (y, z) in [(14.0, -6.0), (-14.0, -6.0), (14.0, -34.0), (-14.0, -34.0)] {
        let rod = solidcraft_kernel::cylinder(AT + Vec3::new(-80.0, y, z), Vec3::X, 6.0, 160.0).expect("a corner");
        tube = made(solidcraft_kernel::boolean(&tube, &rod, BoolOp::Union));
    }
    tube
}

/// A round post on a ball and on the side of a pipe elbow (a ring's skin), z 5 flat: refused as "not a
/// plane or a cylinder" (B44-1). The volumes were worked out apart from this builder, by 240 sections
/// of the corner between the two formulas: 1292.3 mm3 on the ball and 876.6 on the elbow. The legs'
/// rows lie up to 0.01 mm under the skin, which adds 0.2 %.
#[test]
fn a_post_on_a_ball_and_on_an_elbow_gets_its_ring_w382() {
    let ball = solidcraft_kernel::sphere(AT, 50.0).expect("a ball");
    let elbow = solidcraft_kernel::torus(AT, 90.0, 30.0).expect("a ring");
    for (label, seat, off, radius, want) in [("post on a ball", &ball, 20.0, 17.0, 1292.3), ("post on an elbow", &elbow, 90.0, 10.0, 876.6)] {
        let rod = solidcraft_kernel::cylinder(AT + Vec3::new(off, 0.0, 0.0), Vec3::Z, radius, 80.0).expect("a rod");
        let post = made(solidcraft_kernel::boolean(&rod, seat, BoolOp::Cut));
        let beads = weld(label, &post, radius, seat, Size { legs: [5.0, 5.0], finish: Finish::Flat });
        let total = sound(label, &beads);
        assert!((total - want).abs() < 5e-3 * want, "{label}: {total} against {want}");
        assert!(beads.iter().flatten().all(|b| b.notices.is_empty() && b.stats.covered > 0.999 * b.stats.length), "{label}: not whole");
        // under the 1 % of a bead from which the weld builder cuts a part out of it
        let shared = |b: &Body| solidcraft_kernel::boolean(b, seat, BoolOp::Intersect).ok().flatten().and_then(|s| s.volume_at(1e-6)).unwrap_or(0.0);
        let inside: f64 = beads.iter().flatten().flat_map(|b| &b.bodies).map(shared).sum();
        assert!(inside < 0.01 * total, "{label}: {inside} mm3 in the part");
    }
}

/// A 38 mm post coped over that tube: its foot runs over the flat and down both rounded
/// corners, so the legs on the tube cross from the flat onto a corner and from a corner onto the
/// side. Each root builds on its own.
#[test]
fn a_post_coped_over_a_rounded_tube_gets_its_beads() {
    let tube = rounded_tube();
    let rod = solidcraft_kernel::cylinder(AT + Vec3::new(0.0, 0.0, -20.0), Vec3::Z, 19.0, 70.0).expect("a rod");
    let post = made(solidcraft_kernel::boolean(&rod, &tube, BoolOp::Cut));
    let beads = weld("post over a rounded tube, flat", &post, 19.0, &tube, Size { legs: [4.0, 4.0], finish: Finish::Flat });
    let total = sound("post over a rounded tube, flat", &beads);
    assert!(total > 600.0 && total < 1500.0, "{total}");
    let covered: f64 = beads.iter().flatten().map(|b| b.stats.covered).sum();
    let length: f64 = beads.iter().flatten().map(|b| b.stats.length).sum();
    println!("CURVED post over a rounded tube: {covered:.1} of {length:.1} mm of root carries bead");
    // The foot is as long as the post is round, to within its dips over the corners.
    assert!(length > 2.0 * PI * 19.0 && length < 2.0 * PI * 19.0 + 12.0, "{length}");
    assert!(covered > 0.98 * length, "{covered} of {length}");
    let concave = weld(
        "post over a rounded tube, concave",
        &post,
        19.0,
        &tube,
        Size { legs: [4.0 * SQRT_2, 4.0 * SQRT_2], finish: Finish::Concave { depth: 1.0 } },
    );
    sound("post over a rounded tube, concave", &concave);
}
