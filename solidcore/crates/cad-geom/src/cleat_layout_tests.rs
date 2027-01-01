//! Unit tests for [`crate::cleat_layout`]: analytic reference values (IPE 300 / HEB 300 /
//! RSA 90x90x10 / M20), single-cleat asymmetry, 3D bolt clash boundaries, rotated 3D frames, and
//! degenerate inputs that return `None` without panicking.

use cad_values::{Plane, Vec2, Vec3};

use crate::cleat_layout::{
    BoltClashInput, CleatFrame, CleatSide, CleatSides, MAX_ROWS, bolt_clash, bolt_clash_at_heights,
    bolt_row_offsets, cleat_extents, cleat_length, root_bearing_clearance, root_heel_clearance,
    support_gauge, support_leg_holes, web_leg_holes, wrench_clearance,
};
use crate::plane_geom::PlaneGeom as _;
use crate::vec_geom::Vec3Geom as _;

const M20_HEAD_R: f64 = 17.320_508_075_688_775;
const M20_NUT_R: f64 = 18.5;
const M20_HEAD_X: f64 = 12.5;
const M20_NUT_Y: f64 = 27.9;

fn nominal_clash_input(g_web: f64, g_sup: f64) -> BoltClashInput {
    BoltClashInput {
        angle_thickness: 10.0,
        g_web,
        g_sup,
        web_bolt_radius: M20_NUT_R,
        sup_bolt_radius: M20_HEAD_R,
        web_bolt_protrusion: M20_NUT_Y,
        sup_bolt_protrusion: M20_HEAD_X,
    }
}

#[test]
fn cleat_length_and_symmetrical_bolt_rows() {
    assert_eq!(cleat_length(3, 60.0, 35.0), Some(190.0));
    assert_eq!(cleat_length(1, 0.0, 35.0), Some(70.0));
    assert_eq!(cleat_length(1, 60.0, 35.0), Some(70.0));
    assert_eq!(cleat_length(5, 60.0, 35.0), Some(310.0));

    assert_eq!(bolt_row_offsets(1, 60.0), Some(vec![0.0]));
    assert_eq!(bolt_row_offsets(1, 0.0), Some(vec![0.0]));
    assert_eq!(bolt_row_offsets(2, 60.0), Some(vec![30.0, -30.0]));
    assert_eq!(bolt_row_offsets(3, 60.0), Some(vec![60.0, 0.0, -60.0]));
    assert_eq!(
        bolt_row_offsets(4, 60.0),
        Some(vec![90.0, 30.0, -30.0, -90.0])
    );

    // Degenerate inputs.
    assert_eq!(cleat_length(0, 60.0, 35.0), None);
    assert_eq!(cleat_length(2, 0.0, 35.0), None);
    assert_eq!(cleat_length(2, -10.0, 35.0), None);
    assert_eq!(cleat_length(3, 60.0, 0.0), None);
    assert_eq!(cleat_length(3, f64::NAN, 35.0), None);
    assert_eq!(cleat_length(3, 60.0, f64::INFINITY), None);

    assert_eq!(bolt_row_offsets(0, 60.0), None);
    assert_eq!(bolt_row_offsets(MAX_ROWS + 1, 60.0), None);
    assert_eq!(bolt_row_offsets(2, 0.0), None);
    assert_eq!(bolt_row_offsets(2, -5.0), None);
    assert_eq!(bolt_row_offsets(3, f64::NAN), None);
}

#[test]
fn support_gauge_and_extents_for_pair_and_single_cleat() {
    let w = support_gauge(7.1, 55.0).unwrap();
    assert!((w - 117.1).abs() < 1e-12, "{w}");
    assert_eq!(support_gauge(0.0, 55.0), None);
    assert_eq!(support_gauge(7.1, -5.0), None);
    assert_eq!(support_gauge(f64::NAN, 55.0), None);

    // Pair of RSA 90x90x10 cleats on IPE 300 (t_w = 7.1), L = 190.
    let pair = cleat_extents(CleatSides::Both, 7.1, 90.0, 90.0, 190.0).unwrap();
    assert!(pair.positive.is_some() && pair.negative.is_some());
    let overall = pair.overall;
    assert!(
        overall.min.distance(Vec3::new(0.0, -93.55, -95.0)) < 1e-12,
        "{overall:?}"
    );
    assert!(
        overall.max.distance(Vec3::new(90.0, 93.55, 95.0)) < 1e-12,
        "{overall:?}"
    );
    assert!((pair.overall_width - 187.1).abs() < 1e-12);
    assert!((pair.lateral_reach - 93.55).abs() < 1e-12);

    // Single cleat on +y only.
    let single_pos = cleat_extents(CleatSides::Positive, 7.1, 90.0, 90.0, 190.0).unwrap();
    assert!(single_pos.positive.is_some() && single_pos.negative.is_none());
    assert!(single_pos.overall.min.distance(Vec3::new(0.0, 3.55, -95.0)) < 1e-12);
    assert!(
        single_pos
            .overall
            .max
            .distance(Vec3::new(90.0, 93.55, 95.0))
            < 1e-12
    );
    assert!((single_pos.overall_width - 90.0).abs() < 1e-12);
    assert!((single_pos.lateral_reach - 93.55).abs() < 1e-12);

    // Single cleat on -y only (unequal angle: leg_web = 100, leg_sup = 75).
    let single_neg = cleat_extents(CleatSides::Negative, 7.1, 100.0, 75.0, 190.0).unwrap();
    assert!(single_neg.positive.is_none() && single_neg.negative.is_some());
    assert!(
        single_neg
            .overall
            .min
            .distance(Vec3::new(0.0, -78.55, -95.0))
            < 1e-12
    );
    assert!(
        single_neg
            .overall
            .max
            .distance(Vec3::new(100.0, -3.55, 95.0))
            < 1e-12
    );
    assert!((single_neg.overall_width - 75.0).abs() < 1e-12);
    assert!((single_neg.lateral_reach - 78.55).abs() < 1e-12);

    assert_eq!(
        cleat_extents(CleatSides::Both, 0.0, 90.0, 90.0, 190.0),
        None
    );
    assert_eq!(
        cleat_extents(CleatSides::Both, 7.1, f64::NAN, 90.0, 190.0),
        None
    );
}

#[test]
fn hole_centres_on_web_and_support_legs() {
    let rows = bolt_row_offsets(3, 60.0).unwrap();
    let web = web_leg_holes(CleatSides::Both, 7.1, 55.0, &rows).unwrap();
    assert_eq!(web.len(), 3);
    assert_eq!(web[0].row, 0);
    assert_eq!(web[0].leg_2d, Vec2::new(55.0, 60.0));
    assert_eq!(web[0].web_mid, Vec3::new(55.0, 0.0, 60.0));
    assert_eq!(web[0].positive_face, Some(Vec3::new(55.0, 3.55, 60.0)));
    assert_eq!(web[0].negative_face, Some(Vec3::new(55.0, -3.55, 60.0)));
    assert_eq!(web[1].web_mid, Vec3::new(55.0, 0.0, 0.0));
    assert_eq!(web[2].web_mid, Vec3::new(55.0, 0.0, -60.0));

    let sup = support_leg_holes(CleatSides::Both, 7.1, 10.0, 55.0, &rows).unwrap();
    assert_eq!(sup.len(), 6);
    assert_eq!(sup[0].side, CleatSide::Positive);
    assert!((sup[0].support_2d.x - 58.55).abs() < 1e-12);
    assert!((sup[0].support_2d.y - 60.0).abs() < 1e-12);
    assert!(sup[0].support_face.distance(Vec3::new(0.0, 58.55, 60.0)) < 1e-12);
    assert!(sup[0].inner_face.distance(Vec3::new(10.0, 58.55, 60.0)) < 1e-12);
    assert_eq!(sup[3].side, CleatSide::Negative);
    assert!(sup[3].support_face.distance(Vec3::new(0.0, -58.55, 60.0)) < 1e-12);
    assert!(sup[3].inner_face.distance(Vec3::new(10.0, -58.55, 60.0)) < 1e-12);
    // Distance across the two support bolt lines equals support_gauge.
    let across = sup[0].support_face.distance(sup[3].support_face);
    assert!((across - 117.1).abs() < 1e-12, "{across}");

    // Single cleat on +y produces 3 support holes and only positive_face on web holes.
    let web_one = web_leg_holes(CleatSides::Positive, 7.1, 55.0, &rows).unwrap();
    assert!(
        web_one
            .iter()
            .all(|h| h.positive_face.is_some() && h.negative_face.is_none())
    );
    let sup_one = support_leg_holes(CleatSides::Positive, 7.1, 10.0, 55.0, &rows).unwrap();
    assert_eq!(sup_one.len(), 3);
    assert!(sup_one.iter().all(|h| h.side == CleatSide::Positive));

    // Degenerate inputs.
    assert_eq!(web_leg_holes(CleatSides::Both, 7.1, 55.0, &[]), None);
    assert_eq!(
        web_leg_holes(CleatSides::Both, 7.1, 55.0, &[f64::NAN]),
        None
    );
    assert_eq!(
        support_leg_holes(CleatSides::Both, 7.1, 0.0, 55.0, &rows),
        None
    );
    assert_eq!(
        support_leg_holes(CleatSides::Both, 7.1, 10.0, 55.0, &[]),
        None
    );
}

#[test]
fn root_fillet_clearances_nominal_and_interference() {
    assert_eq!(root_heel_clearance(55.0, 10.0, 11.0), Some(34.0));
    assert_eq!(root_heel_clearance(55.0, 10.0, 0.0), Some(45.0));

    let clear_web = root_bearing_clearance(55.0, 10.0, 11.0, M20_NUT_R).unwrap();
    assert!((clear_web - 15.5).abs() < 1e-12, "{clear_web}");
    let clear_sup = root_bearing_clearance(55.0, 10.0, 11.0, M20_HEAD_R).unwrap();
    assert!(
        (clear_sup - (55.0 - 21.0 - M20_HEAD_R)).abs() < 1e-12,
        "{clear_sup}"
    );
    // R2: g_web = 35 bites 4.5 mm into the root fillet.
    let bite = root_bearing_clearance(35.0, 10.0, 11.0, M20_NUT_R).unwrap();
    assert!((bite + 4.5).abs() < 1e-12, "{bite}");

    assert_eq!(root_heel_clearance(0.0, 10.0, 11.0), None);
    assert_eq!(root_heel_clearance(55.0, 10.0, -1.0), None);
    assert_eq!(root_bearing_clearance(55.0, 10.0, 11.0, -0.5), None);
    assert_eq!(root_bearing_clearance(f64::NAN, 10.0, 11.0, 18.5), None);
}

#[test]
fn bolt_clash_3d_clear_boundary_clash_and_staggered() {
    // Nominal WC-A: y_clearance is -0.2205 mm while x_clearance is +14.0 mm -> clear.
    let nom = bolt_clash(&nominal_clash_input(55.0, 55.0)).unwrap();
    assert!(!nom.clashes, "{nom:?}");
    assert!((nom.x_clearance - 14.0).abs() < 1e-12);
    assert!((nom.y_clearance - (55.0 - M20_HEAD_R - 37.9)).abs() < 1e-12);
    assert!((nom.z_clearance + (M20_NUT_R + M20_HEAD_R)).abs() < 1e-12);

    // Exact touching boundary along x: g_web = 41.0 gives x_clearance = 0.0 -> not a clash.
    let touch = bolt_clash(&nominal_clash_input(41.0, 45.0)).unwrap();
    assert!(!touch.clashes, "{touch:?}");
    assert!(touch.x_clearance.abs() < 1e-12);
    assert!(touch.y_clearance < -10.0);

    // R3: g_web = 40.0, g_sup = 45.0 -> both clear root fillet, yet collide in 3D.
    let hit = bolt_clash(&nominal_clash_input(40.0, 45.0)).unwrap();
    assert!(hit.clashes, "{hit:?}");
    assert!((hit.x_clearance + 1.0).abs() < 1e-12);
    assert!((hit.y_clearance - (45.0 - M20_HEAD_R - 37.9)).abs() < 1e-12);

    // Same colliding gauges, staggered vertically by 40 mm -> z_clearance > 0 -> no clash.
    let stag = bolt_clash_at_heights(&nominal_clash_input(40.0, 45.0), 0.0, 40.0).unwrap();
    assert!(!stag.clashes, "{stag:?}");
    assert!((stag.z_clearance - (40.0 - M20_NUT_R - M20_HEAD_R)).abs() < 1e-12);

    // Wrench clearance: nominal clears (required 43.5 web, 42.0 sup); g_web = 42.0 is tight.
    let wc_ok = wrench_clearance(&nominal_clash_input(55.0, 55.0), 11.0, 21.0).unwrap();
    assert!(!wc_ok.tight, "{wc_ok:?}");
    assert!((wc_ok.required_web_gauge - 43.5).abs() < 1e-12);
    assert!((wc_ok.required_sup_gauge - 42.0).abs() < 1e-12);
    assert!((wc_ok.web_clearance - 11.5).abs() < 1e-12);
    assert!((wc_ok.sup_clearance - 13.0).abs() < 1e-12);

    let wc_tight = wrench_clearance(&nominal_clash_input(42.0, 55.0), 11.0, 21.0).unwrap();
    assert!(wc_tight.tight, "{wc_tight:?}");
    assert!((wc_tight.web_clearance + 1.5).abs() < 1e-12);

    // Degenerate inputs.
    let mut bad = nominal_clash_input(55.0, 55.0);
    bad.web_bolt_radius = 0.0;
    assert_eq!(bolt_clash(&bad), None);
    let mut neg_prot = nominal_clash_input(55.0, 55.0);
    neg_prot.sup_bolt_protrusion = -1.0;
    assert_eq!(bolt_clash(&neg_prot), None);
    assert_eq!(
        bolt_clash_at_heights(&nominal_clash_input(55.0, 55.0), f64::NAN, 0.0),
        None
    );
    assert_eq!(
        wrench_clearance(&nominal_clash_input(55.0, 55.0), 11.0, 0.0),
        None
    );
}

#[test]
fn cleat_frame_orthogonal_rotated_and_angle_planes() {
    // Axis-aligned connection at (100, 200, 300), beam along +X, web in XZ plane.
    let support = Plane {
        origin: Vec3::new(100.0, 50.0, 0.0),
        x: Vec3::Y,
        y: Vec3::Z,
    };
    let web = Plane {
        origin: Vec3::new(500.0, 200.0, 300.0),
        x: Vec3::X,
        y: Vec3::new(0.0, 0.0, -1.0),
    };
    let frame = CleatFrame::from_planes(&web, &support, Some(Vec3::X), Some(Vec3::Z)).unwrap();
    assert!(frame.is_orthonormal());
    assert!(frame.origin.distance(Vec3::new(100.0, 200.0, 300.0)) < 1e-12);
    assert!(frame.beam_x.distance(Vec3::X) < 1e-12);
    assert!(frame.lateral_y.distance(Vec3::Y) < 1e-12);
    assert!(frame.up_z.distance(Vec3::Z) < 1e-12);

    // Round-trip point and direction transforms.
    let local = Vec3::new(55.0, -58.55, 60.0);
    let world = frame.to_world_point(local);
    assert!(world.distance(Vec3::new(155.0, 141.45, 360.0)) < 1e-12);
    assert!(frame.to_local_point(world).distance(local) < 1e-12);
    let dir = Vec3::new(1.0, -2.0, 3.0);
    assert!(frame.to_local_dir(frame.to_world_dir(dir)).distance(dir) < 1e-12);

    // Angle placement planes: +y normal is +Z, -y normal is -Z, first quadrant maps into cleat.
    let pos_plane = frame.angle_plane(CleatSide::Positive, 7.1).unwrap();
    let neg_plane = frame.angle_plane(CleatSide::Negative, 7.1).unwrap();
    assert!(pos_plane.origin.distance(Vec3::new(100.0, 203.55, 300.0)) < 1e-12);
    assert!(pos_plane.normal().distance(Vec3::Z) < 1e-12);
    assert!(neg_plane.origin.distance(Vec3::new(100.0, 196.45, 300.0)) < 1e-12);
    assert!(neg_plane.normal().distance(-Vec3::Z) < 1e-12);
    // Point (u=90, v=90) in negative cleat plane lands at (190, 200 - 93.55, 300).
    let neg_tip = neg_plane.to_world(Vec2::new(90.0, 90.0));
    assert!(neg_tip.distance(Vec3::new(190.0, 106.45, 300.0)) < 1e-12);

    // Rotated 45 degrees about Z, with flipped support normal corrected by beam_dir_hint.
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let beam_dir = Vec3::new(s, s, 0.0);
    let lat_dir = Vec3::new(-s, s, 0.0);
    let rot_support = Plane {
        origin: Vec3::new(10.0, 10.0, 0.0),
        x: lat_dir,
        y: -Vec3::Z, // normal = -beam_dir
    };
    let rot_web = Plane {
        origin: Vec3::new(50.0, 50.0, 25.0),
        x: beam_dir,
        y: Vec3::Z, // normal = -lat_dir
    };
    let rot =
        CleatFrame::from_planes(&rot_web, &rot_support, Some(beam_dir), Some(Vec3::Z)).unwrap();
    assert!(rot.is_orthonormal());
    assert!(rot.beam_x.distance(beam_dir) < 1e-12);
    assert!(rot.lateral_y.distance(lat_dir) < 1e-12);
    assert!(rot.up_z.distance(Vec3::Z) < 1e-12);
    assert!(rot.origin.distance(Vec3::new(10.0, 10.0, 25.0)) < 1e-12);

    // World bounds and world hole centres on the rotated frame.
    let ext = cleat_extents(CleatSides::Both, 7.1, 90.0, 90.0, 190.0).unwrap();
    let wb = rot.world_bounds(&ext.overall).unwrap();
    assert!((wb.min.z - (25.0 - 95.0)).abs() < 1e-12);
    assert!((wb.max.z - (25.0 + 95.0)).abs() < 1e-12);
    let rows = bolt_row_offsets(3, 60.0).unwrap();
    let web_holes = web_leg_holes(CleatSides::Both, 7.1, 55.0, &rows).unwrap();
    let sup_holes = support_leg_holes(CleatSides::Both, 7.1, 10.0, 55.0, &rows).unwrap();
    let w_web = rot.web_hole_world_centres(&web_holes).unwrap();
    let w_sup = rot.support_hole_world_centres(&sup_holes).unwrap();
    assert_eq!(w_web.len(), 3);
    assert_eq!(w_sup.len(), 6);
    assert!(w_web[1].distance(Vec3::new(10.0 + 55.0 * s, 10.0 + 55.0 * s, 25.0)) < 1e-12);
    assert!(w_sup[1].distance(Vec3::new(10.0 - 58.55 * s, 10.0 + 58.55 * s, 25.0)) < 1e-12);
}

#[test]
fn cleat_frame_refuses_parallel_skew_and_degenerate_planes() {
    // Parallel planes (both XY).
    assert_eq!(
        CleatFrame::from_planes(&Plane::XY, &Plane::XY, None, None),
        None
    );
    // Skew planes (30 degrees off perpendicular).
    let skewed = Plane {
        origin: Vec3::ZERO,
        x: Vec3::new(0.5, 0.75_f64.sqrt(), 0.0),
        y: Vec3::Z,
    };
    assert_eq!(
        CleatFrame::from_planes(&skewed, &Plane::YZ, None, None),
        None
    );
    // Non-orthonormal plane.
    let stretched = Plane {
        origin: Vec3::ZERO,
        x: Vec3::new(2.0, 0.0, 0.0),
        y: Vec3::Y,
    };
    assert_eq!(
        CleatFrame::from_planes(&stretched, &Plane::YZ, None, None),
        None
    );
    // Orientation hint perpendicular to target axis or NaN.
    assert_eq!(
        CleatFrame::from_planes(&Plane::XZ, &Plane::YZ, Some(Vec3::Z), None),
        None
    );
    assert_eq!(
        CleatFrame::from_planes(&Plane::XZ, &Plane::YZ, None, Some(Vec3::X)),
        None
    );
    assert_eq!(
        CleatFrame::from_planes(
            &Plane::XZ,
            &Plane::YZ,
            Some(Vec3::new(f64::NAN, 0.0, 0.0)),
            None,
        ),
        None
    );

    // Non-finite transformed corner in world_bounds must be rejected, not silently dropped.
    let overflow_box = crate::Aabb3 {
        min: Vec3::ZERO,
        max: Vec3::new(f64::MAX, 1.0, 1.0),
    };
    let shifted = CleatFrame {
        origin: Vec3::new(f64::MAX, 0.0, 0.0),
        ..CleatFrame::STANDARD
    };
    assert_eq!(shifted.world_bounds(&overflow_box), None);
}
