//! A face moved until the fillet that follows it rolls over a pin or a hole on the face beside
//! it: the fillet is put back round the pin or hole, which stays. Each result is compared with
//! the same shape made the other way round: moved first, filleted, and the pin joined or the
//! hole cut last.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::{
    boolean::boolean, make_box, make_cone, make_cylinder, offset_faces, Body, BooleanOp,
    CheckLevel, Error,
};

/// The top of the plate every case stands on.
const TOP: f64 = 12.0;

fn joined(a: Body, b: Body, op: BooleanOp) -> Body {
    boolean(a, b, op).unwrap().unwrap()
}

/// `b` with the edge at `at` rounded 2.
fn rounded(b: Body, at: [f64; 3]) -> Body {
    let edge = solidcore_ops::pick::edges(&b, &[at], 1e-6)
        .unwrap()
        .unwrap()[0];
    blend(&b, Blend::Round, &[edge], &[2.0], &[], Corners::Filled).unwrap();
    b
}

/// `b` with its face at `at` moved `d` along its normal.
fn moved(b: Body, at: [f64; 3], d: f64) -> Result<Body, Error> {
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, at, 1e-3).unwrap().expect("a face there");
    offset_faces(&b, &order, &[f], d)?;
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    Ok(b)
}

/// A feature with its middle at `(x, y)` on the plate's top: the tool, how it goes on, and the
/// tool that makes it last, once the fillet stands over its place.
type Feature = (&'static str, BooleanOp, fn(f64, f64) -> [Body; 2]);

const FEATURES: [Feature; 6] = [
    ("round pin", BooleanOp::Union, |x, y| {
        [10.0; 2].map(|z| make_cylinder([x, y, z], 0.4, 8.0).unwrap())
    }),
    ("low square pin", BooleanOp::Union, |x, y| {
        [0.3; 2].map(|h| square(x, y, 10.0, 2.0 + h))
    }),
    ("blind hole", BooleanOp::Subtract, |x, y| {
        [4.0, 8.0].map(|h| make_cylinder([x, y, 8.0], 0.4, h + 1.0).unwrap())
    }),
    ("square pocket", BooleanOp::Subtract, |x, y| {
        [4.0, 8.0].map(|h| square(x, y, 8.0, h + 1.0))
    }),
    ("countersink", BooleanOp::Subtract, |x, y| {
        [1.0, 5.0].map(|h| {
            joined(
                make_cone([x, y, TOP - 0.3], 0.1, 0.4, 0.3).unwrap(),
                make_cylinder([x, y, TOP], 0.4, h).unwrap(),
                BooleanOp::Union,
            )
        })
    }),
    ("through hole", BooleanOp::Subtract, |x, y| {
        [13.0, 17.0].map(|h| make_cylinder([x, y, -1.0], 0.4, h + 1.0).unwrap())
    }),
];

/// A post 0.8 square and `h` tall from `z`, its middle at `(x, y)`.
fn square(x: f64, y: f64, z: f64, h: f64) -> Body {
    make_box([x - 0.4, y - 0.4, z], [0.8, 0.8, h]).unwrap()
}

fn same_volume(what: &str, got: &Body, want: &Body) {
    let (got, want) = (got.volume(1e-10).unwrap(), want.volume(1e-10).unwrap());
    assert!((got - want).abs() < 1e-4, "{what}: {got} against {want}");
}

/// A straight wall on the plate, its foot along y 10 rounded, moved toward a feature 2.45 in
/// front of it.
#[test]
fn a_wall_moved_over_a_feature_keeps_it() {
    let wall = |y: f64| {
        let b = joined(
            make_box([0.0; 3], [20.0, 30.0, TOP]).unwrap(),
            make_box([0.0, 0.0, TOP], [20.0, y, 9.0]).unwrap(),
            BooleanOp::Union,
        );
        rounded(b, [1.0, y, TOP])
    };
    for (what, op, tools) in FEATURES {
        for d in [1.0, 1.5] {
            let [before, after] = tools(10.0, 12.45);
            let got = moved(joined(wall(10.0), before, op), [1.0, 10.0, 18.0], d)
                .unwrap_or_else(|e| panic!("{what} at {d}: {e}"));
            same_volume(what, &got, &joined(wall(10.0 + d), after, op));
        }
    }
}

/// A round boss on the plate, its foot rounded, grown toward a feature 2.45 from it: the same
/// for a round that goes the whole way about.
#[test]
fn a_round_boss_grown_over_a_feature_keeps_it() {
    let boss = |r: f64| {
        let b = joined(
            make_box([-20.0, -20.0, 0.0], [40.0, 40.0, TOP]).unwrap(),
            make_cylinder([0.0, 0.0, 10.0], r, 12.0).unwrap(),
            BooleanOp::Union,
        );
        rounded(b, [-r, 0.0, TOP])
    };
    let mut failed = Vec::new();
    // on the seam of the boss and its round (along x), beside it, and well clear of it
    for (x, y) in [(7.45, 0.0), (7.446, 0.25), (0.0, 7.45)] {
        for (what, op, tools) in FEATURES {
            let what = format!("{what} at {x}, {y}");
            let [before, after] = tools(x, y);
            match moved(joined(boss(5.0), before, op), [-5.0, 0.0, 18.0], 1.0) {
                Ok(got) => same_volume(&what, &got, &joined(boss(6.0), after, op)),
                Err(e) => failed.push(format!("{what}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The top of the base is an arc with half chord 42.5 and rise 4.
/// Translate the whole part by `y_shift` to vary the rounding of the offsets.
fn curved_base(y_shift: f64) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use std::f64::consts::FRAC_PI_2;

    solidcore_ops::session::set_thread_fixes(
        solidcore::kernel::UpstreamFixes::NAMES.iter().copied(),
    )
    .unwrap();
    let line = |start, end| Curve::Line { start, end };
    let x = [1.0, 0.0, 0.0];
    let radius: f64 = (42.5 * 42.5 + 4.0 * 4.0) / 8.0;
    #[allow(clippy::disallowed_methods)] // the sketch arc from its half chord
    let half_angle = solidcore::math::det::asin(42.5 / radius);
    let yz = |y, z| [-40.0, y + y_shift, z];
    let base = [
        line(yz(-45.0, 0.0), yz(40.0, 0.0)),
        line(yz(40.0, 0.0), yz(40.0, 20.0)),
        Curve::Arc {
            center: yz(-2.5, 24.0 - radius),
            axis: x,
            reference: [0.0, 1.0, 0.0],
            radius,
            start: FRAC_PI_2 - half_angle,
            end: FRAC_PI_2 + half_angle,
        },
        line(yz(-45.0, 20.0), yz(-45.0, 0.0)),
    ];
    extrude(&base, x, 140.0, 0.0, DraftCorner::default(), true).unwrap()
}

/// An optional bow in the front follows the arc through the end centres,
/// offset outwards by the end radius. For a 60 chord and 2.5 rise the
/// centres lie on a circle of radius 181.25, centred at (30, 183.75).
fn round_ended_boss(y_shift: f64, bowed: bool) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use std::f64::consts::{FRAC_PI_2, PI};

    let base = curved_base(y_shift);
    let xy = |x, y| [x, y + y_shift, 10.0];
    let z = [0.0, 0.0, 1.0];
    let arc = |cx, cy, radius, start, end| Curve::Arc {
        center: xy(cx, cy),
        axis: z,
        reference: [1.0, 0.0, 0.0],
        radius,
        start,
        end,
    };
    let line = |start, end| Curve::Line { start, end };
    let (front, angle) = if bowed {
        #[allow(clippy::disallowed_methods)] // half the angle subtended by the chord
        let a = solidcore::math::det::asin(30.0 / 181.25);
        (arc(30.0, 183.75, 186.25, -FRAC_PI_2 - a, -FRAC_PI_2 + a), a)
    } else {
        (line(xy(0.0, 0.0), xy(60.0, 0.0)), 0.0)
    };
    let boss = [
        front,
        arc(60.0, 5.0, 5.0, -FRAC_PI_2 + angle, FRAC_PI_2),
        line(xy(60.0, 10.0), xy(0.0, 10.0)),
        arc(0.0, 5.0, 5.0, FRAC_PI_2, PI + FRAC_PI_2 - angle),
    ];
    let post = extrude(&boss, z, 25.0, 0.0, DraftCorner::default(), true).unwrap();
    joined(base, post, BooleanOp::Union)
}

/// Independent volume calculation for all three profiles. At y (before translation)
/// the post above the base is H(y) = 11 + R - sqrt(R² - (y + 2.5)²) high.
/// By Green's theorem integrate (x - 30) H(y) dy around the outline, then subtract
/// the integral at d = 0. On each arc use (x, y) = centre + (r + d)(cos t, sin t)
/// with unchanged end angles. Values below use Simpson's rule with 4096 panels.
fn check_boss(b: &Body, picks: &[[f64; 2]], d: f64, want: f64) {
    let before = b.volume(1e-10).unwrap();
    let order = b.to_record().unwrap().1;
    let walls: Vec<_> = picks
        .iter()
        .map(|&[x, y]| b.face_at(&order, [x, y, 30.0], 1e-6).unwrap().unwrap())
        .collect();
    let result = offset_faces(b, &order, &walls, d);
    assert!(result.is_ok(), "{d}: {result:?}");
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{d}: {}", report.text);
    let got = b.volume(1e-10).unwrap() - before;
    assert!((got - want).abs() < 1e-6, "{d}: {got} against {want}");
}

#[test]
fn rounded_boss_walls_move_together_on_a_curved_base() {
    let picks = [[30.0, 0.0], [65.0, 5.0], [30.0, 10.0], [-5.0, 5.0]];
    for (d, want) in [
        (-0.5, -836.752_399_508),
        (-0.05, -84.495_526_596),
        (0.5, 855.014_671_114),
    ] {
        check_boss(&round_ended_boss(0.0, false), &picks, d, want);
    }
}

#[test]
fn translated_boss_on_a_curved_base() {
    let picks = [[30.0, 95.0], [65.0, 100.0], [30.0, 105.0], [-5.0, 100.0]];
    for (d, want) in [
        (-0.1, -168.808_524_411),
        (0.1, 169.539_006_948),
        (-0.3, -504.237_054_511),
    ] {
        check_boss(&round_ended_boss(95.0, false), &picks, d, want);
    }
}

#[test]
fn arc_front_and_round_ends_on_a_curved_base() {
    let picks = [[30.0, -2.5], [65.0, 5.0], [30.0, 10.0], [-5.0, 5.0]];
    for (d, want) in [
        (-0.5, -837.889_518_926),
        (-0.05, -84.614_204_372),
        (0.5, 856.262_307_620),
    ] {
        check_boss(&round_ended_boss(0.0, true), &picks, d, want);
    }
}

#[test]
fn filleted_rectangle_on_a_curved_base() {
    // Four quarter circles centred at x = -3 or 63, y = 2 or 8.
    let s = std::f64::consts::SQRT_2;
    let picks = [
        [30.0, 0.0],
        [63.0 + s, 2.0 - s],
        [65.0, 5.0],
        [63.0 + s, 8.0 + s],
        [30.0, 10.0],
        [-3.0 - s, 8.0 + s],
        [-5.0, 5.0],
        [-3.0 - s, 2.0 - s],
    ];
    for (d, want) in [
        (-0.5, -865.573_285_103),
        (-0.05, -87.379_391_458),
        (0.5, 883.876_588_397),
    ] {
        let base = curved_base(0.0);
        let post = make_box([-5.0, 0.0, 10.0], [70.0, 10.0, 25.0]).unwrap();
        let b = joined(base, post, BooleanOp::Union);
        let corners = [
            [-5.0, 0.0, 30.0],
            [65.0, 0.0, 30.0],
            [65.0, 10.0, 30.0],
            [-5.0, 10.0, 30.0],
        ];
        let edges = solidcore_ops::pick::edges(&b, &corners, 1e-6)
            .unwrap()
            .unwrap();
        blend(&b, Blend::Round, &edges, &[2.0; 4], &[], Corners::Filled).unwrap();
        check_boss(&b, &picks, d, want);
    }
}

/// Each arc rises 0.004 mm more than its half chord. Its two intersections with
/// the side wall are distinct even though the crown is within tolerance.
#[test]
fn nearly_tangent_round_ended_boss_on_cylinder_keeps_direct_meeting() {
    use solidcore::math::det;
    use solidcore::offset::offset_executive::reach::{local_extension_reach, EdgeBounds};
    use solidcore::primitive::api_surface_ops::create_offset_surface;
    use solidcore::surface::{cone::Cone, surface::SurfaceKind};
    use solidcore::topology::face::p2::upward_faceuse;
    use solidcore_ops::session::with_body;
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use std::f64::consts::{PI, TAU};

    solidcore_ops::session::set_thread_fixes(
        solidcore::kernel::UpstreamFixes::NAMES.iter().copied(),
    )
    .unwrap();
    let x = [1.0, 0.0, 0.0];
    let z = [0.0, 0.0, 1.0];
    let seam = 0.6131;
    let circle = Curve::Arc {
        center: [-83.625, 0.0, 0.0],
        axis: x,
        reference: [0.0, 1.0, 0.0],
        radius: 55.75,
        start: seam,
        end: seam + TAU,
    };
    let base = extrude(&[circle], x, 167.25, 0.0, DraftCorner::default(), true).unwrap();

    // Equate the distances of (cx, 0) from (tip, 0) and (a, h).
    let (a, h, tip) = (7.68, 7.7, 15.383_999_999_999_999);
    let cx = (tip * tip - a * a - h * h) / (2.0 * (tip - a));
    let radius = det::sqrt((cx - a) * (cx - a) + h * h);
    #[allow(clippy::disallowed_methods)] // half-angle of the sketch arc from its chord endpoints
    let angle = det::atan2(h, a - cx);
    let arc = |center, start, end| Curve::Arc {
        center: [center, 0.0, 0.0],
        axis: z,
        reference: x,
        radius,
        start,
        end,
    };
    let side = |x, y| Curve::Line {
        start: [x, y, 0.0],
        end: [-x, y, 0.0],
    };
    let profile = [
        arc(cx, -angle, angle),
        side(a, h),
        arc(-cx, PI - angle, PI + angle),
        side(-a, -h),
    ];
    let post = extrude(&profile, z, 40.45, 0.0, DraftCorner::default(), true).unwrap();
    post.transform(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 22.3, 1.0],
    ])
    .unwrap();

    // Read the post and the join as the command does. Recognising the
    // cylinders on their rational forms changes the rounding at the trim.
    let read = |body: &Body| {
        let (b, order) = Body::from_record(&body.to_record().unwrap().0, true).unwrap();
        with_body("recognise cylinders", &b, |k, brep| {
            for &id in &order.faces {
                let surface = brep.face_mut(id)?.surface.as_mut().unwrap();
                if let SurfaceKind::Cone(c) = surface.kind_with_nurb(k)? {
                    *surface = Cone::is_nurb_surface_cylinder(k, c.rev().base(), 1.0)?
                        .unwrap()
                        .into();
                }
            }
            Ok(())
        })
        .unwrap();
        b
    };
    let joined = joined(base, read(&post), BooleanOp::Union);
    let order = joined.to_record().unwrap().1;
    let picks = [
        [tip, 0.0, 61.75],
        [-tip, 0.0, 61.75],
        [0.0, h, 61.75],
        [0.0, -h, 61.75],
    ];
    let walls = picks.map(|p| joined.face_at(&order, p, 1e-5).unwrap().unwrap());

    let b = read(&joined);
    let order = b.own_order();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let before = b.volume(1e-10).unwrap();
    // The nearer root at y = 7.5 is cx - sqrt((r - 0.2)² - 7.5²).
    // From (a, h) this moves x by 0.0000523 and z by the difference of
    // sqrt(55.75² - y²) at the two heights. Check the reach even when
    // the trim happens to succeed with the farther root in its bound.
    let reach = with_body("wall reach", &b, |k, brep| {
        let mut offsets = Vec::new();
        for wall in walls {
            let id = order.faces[wall];
            let surface = brep.face(id)?.surface.as_ref().unwrap();
            offsets.push((id, create_offset_surface(k, surface, -0.2)?));
        }
        let moved: Vec<_> = offsets.iter().map(|(id, s)| (*id, s)).collect();
        let side = upward_faceuse(brep, order.faces[walls[2]])?.unwrap();
        Ok(
            local_extension_reach(k, brep, side, &moved, &[], 1e-3, &mut EdgeBounds::default())?
                .unwrap()
                .reach,
        )
    })
    .unwrap();
    solidcore_ops::offset::offset_faces_with(
        &b,
        &order,
        &walls,
        -0.2,
        solidcore_ops::Contract::Closed,
    )
    .unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);

    // As in check_boss, integrate x H(y) dy, with H = 62.75 - sqrt(55.75² - y²).
    // At distance d the right arc ends at cos(t) = -sqrt(1 - ((h+d)/(r+d))²).
    // Subtracting the integrals at d = -0.2 and 0 gives -115.565846591 mm³.
    let change = b.volume(1e-10).unwrap() - before;
    assert!((change + 115.565_847).abs() < 5e-7, "{change}");
    assert!(
        (reach - 0.201_884_715).abs() < b.tolerance().unwrap(),
        "{reach}"
    );
}
