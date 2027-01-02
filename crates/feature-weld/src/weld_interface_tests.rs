//! The weld over a whole contact area against volumes worked out by hand: the layer is the area times
//! 0.4 mm (0.2 into each part), the line round it stands 0.2 mm off the parts.

use std::f64::consts::PI;

use solidcraft_kernel::{SmlibCheck, box_solid, cylinder, validity};

use super::*;

fn block(a: [f64; 3], b: [f64; 3]) -> Body {
    box_solid(a.into(), b.into()).unwrap()
}

/// The weld between `a` and `b`, every body of it sound, with its volume.
fn weld(a: &Body, b: &Body) -> (Interface, f64) {
    let got = interface(a, b, &contacts(a, b, 0.05), &[a, b]).unwrap();
    assert_eq!(got.no_rim, None);
    for body in &got.bodies {
        let v = validity(body);
        assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{v:?}");
    }
    let volume = got.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum();
    (got, volume)
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() <= 1e-6 * want, "{got} against {want}");
}

/// A 20 x 20 post on a plate: 400 mm2 x 0.4 = 160 mm3, and round its foot, on the plate, the line 0.2
/// wide and high: (20.4^2 - 20^2) x 0.2 = 3.232 mm3. Nothing of it below the plate's top.
#[test]
fn a_post_on_a_plate_is_welded_over_its_whole_foot() {
    let plate = block([-50.0, -50.0, -10.0], [50.0, 50.0, 0.0]);
    let post = block([-10.0, -10.0, 0.0], [10.0, 10.0, 60.0]);
    let (got, volume) = weld(&post, &plate);
    assert_eq!(got.bodies.len(), 1);
    close(volume, 160.0 + 3.232);
    assert!(got.left_out.is_empty() && !got.hidden && !got.proud, "{got:?}");
    let b = got.bodies[0].exact_bounds().unwrap();
    assert!((b.max.x - 10.2).abs() < 1e-6 && (b.max.z - 0.2).abs() < 1e-6 && (b.min.z + 0.2).abs() < 1e-6, "{b:?}");
    // (the same picked the other way round)
    close(weld(&plate, &post).1, volume);
}

/// Over a hole of 10 mm in the plate: (400 - 25 pi) x 0.4, and a second line in the hole, under the
/// post: pi (5^2 - 4.8^2) x 0.2.
#[test]
fn a_hole_under_the_post_is_left_out() {
    let plate = block([-50.0, -50.0, -10.0], [50.0, 50.0, 0.0]);
    let drill = cylinder(Vec3::new(0.0, 0.0, -20.0), Vec3::new(0.0, 0.0, 1.0), 5.0, 40.0).unwrap();
    let plate = solidcraft_kernel::boolean(&plate, &drill, BoolOp::Cut).unwrap().unwrap();
    let post = block([-10.0, -10.0, 0.0], [10.0, 10.0, 60.0]);
    close(weld(&post, &plate).1, (400.0 - 25.0 * PI) * 0.4 + 3.232 + PI * (25.0 - 4.8 * 4.8) * 0.2);
}

/// Two feet of one part: a layer each, 2 x (160 + 3.232).
#[test]
fn two_feet_are_two_bodies() {
    let plate = block([-50.0, -50.0, -10.0], [50.0, 50.0, 0.0]);
    let feet = [-40.0, 20.0].map(|x| block([x, -10.0, 0.0], [x + 20.0, 10.0, 60.0]));
    let frame = solidcraft_kernel::union_all(&[&feet[0], &feet[1], &block([-40.0, -10.0, 40.0], [40.0, 10.0, 60.0])]).unwrap();
    let (got, volume) = weld(&frame, &plate);
    assert_eq!(got.bodies.len(), 2);
    close(volume, 2.0 * 163.232);
}

/// Plates 50 wide lapped 30: 1500 mm2 x 0.4 = 600 mm3. The line on each plate's side of the contact is
/// the grown area less that plate's own: 30.4 x 50.4 - 30.2 x 50 = 22.16 mm2, 0.2 high.
#[test]
fn lapped_plates_are_welded_where_they_overlap() {
    let upper = block([0.0, -25.0, 0.0], [100.0, 25.0, 8.0]);
    let lower = block([-70.0, -25.0, -8.0], [30.0, 25.0, 0.0]);
    close(weld(&upper, &lower).1, 600.0 + 2.0 * 22.16 * 0.2);
}

/// Two round bars of radius 10 end to end: 100 pi x 0.4, the line a ring round them 0.2 off their skin
/// and 0.4 wide: pi (10.2^2 - 10^2) x 0.4.
#[test]
fn round_bars_end_to_end_have_a_ring_round_the_joint() {
    let z = Vec3::new(0.0, 0.0, 1.0);
    let bars = [-50.0, 0.0].map(|at| cylinder(Vec3::new(0.0, 0.0, at), z, 10.0, 50.0).unwrap());
    // (their ends alone: their skins lie on one cylinder too, but share only its edge)
    assert_eq!(contacts(&bars[0], &bars[1], 0.05).len(), 1);
    let (got, volume) = weld(&bars[0], &bars[1]);
    close(volume, PI * 10.2 * 10.2 * 0.4);
    assert_eq!(got.bodies.len(), 1);
}

/// A shaft of radius 10 through a bore of the same radius, 20 long: the ring pi (10.2^2 - 9.8^2) x 20 =
/// 160 pi, and at each end a line round the shaft, pi (10.2^2 - 10^2) x 0.2.
#[test]
fn a_shaft_in_its_bore_is_welded_round() {
    let z = Vec3::new(0.0, 0.0, 1.0);
    let shaft = cylinder(Vec3::new(0.0, 0.0, -30.0), z, 10.0, 80.0).unwrap();
    let plate = block([-40.0, -40.0, 0.0], [40.0, 40.0, 20.0]);
    let bored = solidcraft_kernel::boolean(&plate, &shaft, BoolOp::Cut).unwrap().unwrap();
    close(weld(&shaft, &bored).1, 160.0 * PI + 2.0 * PI * (10.2 * 10.2 - 100.0) * 0.2);
}

/// W213: a whole disc or ring is drawn with its sides moved out as the kernel's offset of faces makes it, and nothing else is:
/// a quarter of the disc, the disc with a hole off its middle.
#[test]
fn a_round_layer_s_sides_move_out_as_the_kernel_moves_them_w213() {
    let way = Vec3::new(1.0, 2.0, 2.0);
    let at = |along: f64| Vec3::new(3.0, -4.0, 5.0) + way * (along / 3.0);
    let cut = |a: &Body, b: &Body| solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap();
    let disc = cylinder(at(0.0), way, 10.0, 0.4).unwrap();
    let ring = cut(&cylinder(at(0.0), way, 10.2, 20.0).unwrap(), &cylinder(at(-1.0), way, 9.8, 22.0).unwrap());
    for (what, layer, round) in [("disc", &disc, true), ("ring", &ring, false)] {
        let side = |f: &usize| matches!(face_surface(layer, *f), Some(FaceSurface::Cylinder { .. })) == round;
        let sides: Vec<Vec3> = (0..layer.face_count()).filter(side).map(|f| layer.point_inside_face(f).unwrap()).collect();
        let (ours, kernels) = (grown_round(layer, &sides).unwrap().unwrap(), solidcraft_kernel::offset_faces(layer, &sides, MARK_HEIGHT).unwrap());
        close(ours.volume_at(1e-9).unwrap(), kernels.volume_at(1e-9).unwrap());
        let (p, q) = (ours.exact_bounds().unwrap(), kernels.exact_bounds().unwrap());
        assert!((p.min - q.min).len() < 1e-6 && (p.max - q.max).len() < 1e-6, "{what}: {p:?} {q:?}");
    }
    let upright = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 0.4).unwrap();
    let quarter = solidcraft_kernel::boolean(&upright, &block([0.0, 0.0, -1.0], [20.0, 20.0, 1.0]), BoolOp::Intersect).unwrap().unwrap();
    let holed = cut(&upright, &cylinder(Vec3::new(4.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 2.0, 3.0).unwrap());
    for layer in [&quarter, &holed] {
        assert!(grown_round(layer, &[layer.point_inside_face(0).unwrap()]).unwrap().is_none());
    }
}

/// The same shaft in a bore 0.045 larger in radius, its axis 0.04 off: 0.085 of room on the far side, 0.005 on the near.
/// The layer is the shaft's own ring all round, 160 pi, and the line is there at both ends. A pin of radius 0.3 through a
/// plate of 10 is too thin for the wider layer: its ring pi (0.5^2 - 0.1^2) x 10, and two lines, pi (0.5^2 - 0.3^2) x 0.2.
#[test]
fn a_loose_shaft_and_a_thin_pin_are_welded_round_w623() {
    let z = Vec3::new(0.0, 0.0, 1.0);
    let bored = |half: f64, high: f64, by: &Body| {
        solidcraft_kernel::boolean(&block([-half, -half, 0.0], [half, half, high]), by, BoolOp::Cut).unwrap().unwrap()
    };
    let shaft = cylinder(Vec3::new(0.0, 0.0, -30.0), z, 10.0, 80.0).unwrap();
    let drill = cylinder(Vec3::new(0.04, 0.0, -30.0), z, 10.045, 80.0).unwrap();
    close(weld(&shaft, &bored(40.0, 20.0, &drill)).1, 160.0 * PI + 2.0 * PI * (10.2 * 10.2 - 100.0) * 0.2);

    let pin = cylinder(Vec3::new(0.0, 0.0, -20.0), z, 0.3, 50.0).unwrap();
    close(weld(&pin, &bored(20.0, 10.0, &pin)).1, PI * 0.24 * 10.0 + 2.0 * PI * 0.16 * 0.2);
}

/// The post on a locating pin of radius 0.25, 5 deep in the plate. The pin's skin is too tight to be welded
/// over: left out and told. Its end, pi 0.25^2 x 0.4, is as large as the hole it leaves in the foot's layer,
/// so the whole is that of the post alone, in two bodies. A pin of radius 0.15 alone in a bore through the
/// plate has nothing else to weld: refused.
#[test]
fn a_face_too_tight_to_weld_over_is_left_out_and_told() {
    let z = Vec3::new(0.0, 0.0, 1.0);
    let plate = block([-50.0, -50.0, -10.0], [50.0, 50.0, 0.0]);
    let bored = |by: &Body| solidcraft_kernel::boolean(&plate, by, BoolOp::Cut).unwrap().unwrap();
    let pin = cylinder(Vec3::new(0.0, 0.0, -5.0), z, 0.25, 10.0).unwrap();
    let post = solidcraft_kernel::union_all(&[&block([-10.0, -10.0, 0.0], [10.0, 10.0, 60.0]), &pin]).unwrap();
    let (got, volume) = weld(&post, &bored(&post));
    assert_eq!(got.bodies.len(), 2);
    close(volume, 160.0 + 3.232);
    let skin = |[f, _]: &[usize; 2]| matches!(face_surface(&post, *f), Some(FaceSurface::Cylinder { .. }));
    assert!(!got.left_out.is_empty() && got.left_out.iter().all(skin), "{:?}", got.left_out);

    let pin = cylinder(Vec3::new(0.0, 0.0, -20.0), z, 0.15, 40.0).unwrap();
    let plate = bored(&pin);
    let alone = interface(&pin, &plate, &contacts(&pin, &plate, 0.05), &[&pin, &plate]);
    assert!(matches!(alone, Err(InterfaceRefusal::Kernel(_))), "{alone:?}");
}

/// A foil 0.1 thick, 20 x 20, on a plate: the layer, 0.2 to each side as ever, stands 0.1 out of its back.
/// A block of 10 closed in by its casing: nothing of the weld outside, six layers of 10 x 10 x 0.2 round the
/// block (120) and 0.2 of its own skin (10^3 - 9.6^3 = 115.264).
#[test]
fn a_foil_and_a_weld_that_shows_nowhere_are_told() {
    let foil = block([-10.0, -10.0, 0.0], [10.0, 10.0, 0.1]);
    let (got, volume) = weld(&foil, &block([-50.0, -50.0, -10.0], [50.0, 50.0, 0.0]));
    close(volume, 160.0 + 3.232);
    assert!(got.proud && !got.hidden, "{got:?}");

    let core = block([-5.0, -5.0, -5.0], [5.0, 5.0, 5.0]);
    let casing = solidcraft_kernel::boolean(&block([-15.0, -15.0, -15.0], [15.0, 15.0, 15.0]), &core, BoolOp::Cut).unwrap().unwrap();
    let (got, volume) = weld(&core, &casing);
    close(volume, 120.0 + 115.264);
    assert!(got.hidden && !got.proud, "{got:?}");
}

/// Parts 1 mm apart, one above the plate and one beside it, its top level with the plate's: nothing touches.
#[test]
fn parts_that_do_not_lie_on_each_other_are_refused() {
    let plate = block([-50.0, -50.0, -10.0], [50.0, 50.0, 0.0]);
    let raised = block([-10.0, -10.0, 1.0], [10.0, 10.0, 60.0]);
    let beside = block([51.0, -50.0, -10.0], [100.0, 50.0, 0.0]);
    for other in [raised, beside] {
        let found = contacts(&plate, &other, 0.05);
        assert!(found.is_empty(), "{found:?}");
        assert!(matches!(interface(&plate, &other, &found, &[&plate, &other]), Err(InterfaceRefusal::Apart)));
    }
}
