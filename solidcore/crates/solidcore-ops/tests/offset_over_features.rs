//! A face moved until the fillet that follows it rolls over a pin or a hole on the face beside
//! it: the fillet is put back round the pin or hole, which stays. Each result is compared with
//! the same shape made the other way round: moved first, filleted, and the pin joined or the
//! hole cut last. So is a face moved away from the chamfer of a hole's slanted rim that ends on it.
//! And a flat side moved along the round wall it ends on, as far as that wall goes. And a round
//! wall moved in past the corner of a pocket under a lid.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods, // closed-form volumes, not ops geometry
)]

use std::f64::consts::PI;

use solidcore::math::det;
use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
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
    moved_together(b, &[at], d)
}

/// `b` with its faces at `picks` moved `d` along their normals in one go.
fn moved_together(b: Body, picks: &[[f64; 3]], d: f64) -> Result<Body, Error> {
    let order = b.to_record().unwrap().1;
    let at = |&p| b.face_at(&order, p, 1e-3).unwrap().expect("a face there");
    let faces: Vec<_> = picks.iter().map(at).collect();
    offset_faces(&b, &order, &faces, d)?;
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
    let half_angle = det::asin(42.5 / radius);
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
        let a = det::asin(30.0 / 181.25);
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
fn line(a: [f64; 2], b: [f64; 2]) -> Curve {
    Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    }
}

/// The arc of radius `r` about `c` from `a` to `b`, anticlockwise (`turn` 1) or clockwise (-1).
fn arc(c: [f64; 2], r: f64, a: [f64; 2], b: [f64; 2], turn: f64) -> Curve {
    let angle = |p: [f64; 2]| det::atan2(turn * (p[1] - c[1]), p[0] - c[0]);
    let (start, end) = (angle(a), angle(b));
    Curve::Arc {
        center: [c[0], c[1], 0.0],
        axis: [0.0, 0.0, turn],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start,
        end: if end > start { end } else { end + 2.0 * PI },
    }
}

/// `b` read back from its record, as a design holds it: a wall swept from an arc is a cylinder.
fn stored(b: &Body) -> Body {
    Body::from_record(&b.to_record().unwrap().0, true)
        .unwrap()
        .0
}

/// The closed `outline` extruded 6 up with its walls drafted by `draft`.
fn extruded(outline: &[Curve], draft: f64) -> Body {
    let up = [0.0, 0.0, 1.0];
    stored(&extrude(outline, up, 6.0, draft, DraftCorner::default(), true).unwrap())
}

/// A plate 32 square and 6 high drawn with a disc of radius `r` about its corner (32, 32) in the
/// same outline, on it (`turn` 1) or cut from it (-1), every wall drafted by `draft`.
fn plate_with_disc(r: f64, turn: f64, draft: f64) -> Body {
    plate_moved_in(r, turn, draft, [0.0; 2])
}

/// [`plate_with_disc`] drawn with its sides at the disc at x = `32 - u` and y = `32 - v`.
fn plate_moved_in(r: f64, turn: f64, draft: f64, [u, v]: [f64; 2]) -> Body {
    let a = [32.0 - u, 32.0 - (r * r - u * u).sqrt()];
    let b = [32.0 - (r * r - v * v).sqrt(), 32.0 - v];
    let outline = [
        line([0.0, 0.0], [a[0], 0.0]),
        line([a[0], 0.0], a),
        arc([32.0, 32.0], r, a, b, turn),
        line(b, [0.0, b[1]]),
        line([0.0, b[1]], [0.0, 0.0]),
    ];
    extruded(&outline, draft)
}

/// The area between a diameter of a disc of radius `r` and the chord `u` from it, on one side of
/// the middle: the integral of √(r² - t²) from 0 to `u`, `(u √(r² - u²) + r² asin(u / r)) / 2`.
fn strip(r: f64, u: f64) -> f64 {
    0.5 * (u * (r * r - u * u).sqrt() + r * r * det::asin(u / r))
}

/// The area of a plate with a disc of radius `r` about (32, 32), its sides there at `32 - u` and
/// `32 - v` and the others at `inset`. The plate's corner lies in the disc, so the plate covers a
/// quarter of it, `π r² / 4`, less the strips the sides moved over, whose shared `u v` came off
/// twice. A disc on the plate (`turn` 1) adds the rest of it; one cut from it takes that part.
fn plate_area(r: f64, turn: f64, [u, v]: [f64; 2], inset: f64) -> f64 {
    let plate = (32.0 - u - inset) * (32.0 - v - inset);
    let covered = PI * r * r / 4.0 - strip(r, u) - strip(r, v) + u * v;
    if turn > 0.0 {
        plate + PI * r * r - covered
    } else {
        plate - covered
    }
}

/// `b` with its faces at `at` moved `d` has the volume `want`; else what came instead.
fn moves_to(what: &str, b: &Body, at: &[[f64; 3]], d: f64, want: f64) -> Option<String> {
    let order = b.to_record().unwrap().1;
    let faces: Vec<_> = at
        .iter()
        .map(|p| b.face_at(&order, *p, 1e-3).unwrap().expect("a face there"))
        .collect();
    if let Err(e) = offset_faces(b, &order, &faces, d) {
        return Some(format!("{what} by {d}: {e}"));
    }
    let (got, valid) = (
        b.volume(1e-10).unwrap(),
        b.check(CheckLevel::All).unwrap().is_valid(),
    );
    ((got - want).abs() > 1e-6 || !valid)
        .then(|| format!("{what} by {d}: {got}, not {want} (valid: {valid})"))
}

/// A point of the plate's side y = 32 and one of its side x = 32, clear of the disc.
const SIDES: [[f64; 3]; 2] = [[0.5, 32.0, 3.0], [32.0, 0.5, 3.0]];

/// A side of the plate that ends on the disc moves inward until it leaves the disc, a radius away,
/// in one step as in several (#39040): the wall it meets is turned on round its axis as far as the
/// side goes, not by a quarter of the turn it leaves open (22.5° here, 0.38 of the radius).
#[test]
fn a_plate_side_moves_along_the_disc_it_ends_on() {
    let mut failed = Vec::new();
    for (r, d) in [
        (9.0, 8.9),
        (9.0, -3.4),
        (9.0, -3.6),
        (9.0, -6.0),
        (9.0, -8.9),
        (4.0, -3.6),
        (20.0, -18.0),
    ] {
        for (side, moved) in [(SIDES[0], [0.0, -d]), (SIDES[1], [-d, 0.0])] {
            let want = 6.0 * plate_area(r, 1.0, moved, 0.0);
            let b = plate_with_disc(r, 1.0, 0.0);
            failed.extend(moves_to(&format!("disc {r}"), &b, &[side], d, want));
        }
    }
    // both sides, whose corner leaves the disc at 9 / √2 = 6.36
    for d in [3.0, -3.0, -4.0, -6.0] {
        let want = 6.0 * plate_area(9.0, 1.0, [-d; 2], 0.0);
        let b = plate_with_disc(9.0, 1.0, 0.0);
        failed.extend(moves_to("both sides", &b, &SIDES, d, want));
    }
    // a disc cut from the corner: the sides meet its wall further on outward
    for (at, d, moved) in [
        (&SIDES[..1], 8.9, [0.0, -8.9]),
        (&SIDES[..1], -5.0, [0.0, 5.0]),
        (&SIDES[..], 6.0, [-6.0; 2]),
    ] {
        let want = 6.0 * plate_area(9.0, -1.0, moved, 0.0);
        let b = plate_with_disc(9.0, -1.0, 0.0);
        failed.extend(moves_to("notch", &b, at, d, want));
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A side drawn 3 in already, whose wall leaves less than a quarter turn open, moves on and makes
/// the body that one move from the start makes.
#[test]
fn a_plate_side_drawn_further_in_moves_along_the_disc() {
    let mut failed = Vec::new();
    for d in [-1.0, -3.0, -5.9] {
        let b = plate_moved_in(9.0, 1.0, 0.0, [0.0, 3.0]);
        let want = 6.0 * plate_area(9.0, 1.0, [0.0, 3.0 - d], 0.0);
        failed.extend(moves_to("step", &b, &[[0.5, 29.0, 3.0]], d, want));
    }
    // both sides, the second after the first
    let b = plate_moved_in(9.0, 1.0, 0.0, [0.0, 5.0]);
    let want = 6.0 * plate_area(9.0, 1.0, [5.0, 5.0], 0.0);
    failed.extend(moves_to("other side", &b, &SIDES[1..], -5.0, want));
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Moved by the disc's radius, the side leaves the plate touching the disc, drawn in one outline
/// with it, along one line, which the move does not build; past it the side has no wall to end on.
/// Refused, not a body without the disc.
#[test]
fn a_plate_side_moved_off_the_disc_is_refused() {
    for r in [4.0, 9.0, 9.3] {
        for d in [-r, -r - 1e-12, -r - 1e-8, -r - 0.5] {
            for at in SIDES {
                let b = plate_with_disc(r, 1.0, 0.0);
                let order = b.to_record().unwrap().1;
                let side = b.face_at(&order, at, 1e-3).unwrap().unwrap();
                assert!(offset_faces(&b, &order, &[side], d).is_err(), "{r} by {d}");
            }
        }
    }
}

/// The flat of a D-shaped bar, 4.5 from the axis of a bar of radius 9, moves nearly to the far
/// side of the bar and nearly to the side it is on. The section under the flat at height `c` is
/// half the disc and the strip from the diameter to the flat on both sides of the middle:
/// `π r² / 2 + 2 strip(r, c)`.
#[test]
fn a_d_bars_flat_moves_across_the_bar() {
    let half = 9.0 * det::cos(PI / 6.0);
    let mut failed = Vec::new();
    for d in [4.4, 3.0, -4.0, -8.0, -13.0] {
        let (a, b) = ([-half, 4.5], [half, 4.5]);
        let outline = [arc([0.0; 2], 9.0, a, b, 1.0), line(b, a)];
        let bar = extruded(&outline, 0.0);
        let want = 6.0 * (PI * 81.0 / 2.0 + 2.0 * strip(9.0, 4.5 + d));
        failed.extend(moves_to("flat", &bar, &[[0.0, 4.5, 3.0]], d, want));
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The same with every wall drafted by 0.05: the disc's wall is a cone. At height `z` the walls
/// stand `w = z tan 0.05` further in and the disc has the radius `9 - w`; a side moved `d` along
/// its normal stands `d / cos 0.05` further along the plate. The volume is the sections' areas
/// summed over the height by Simpson's rule, exact to far less than the comparison (64 strips of
/// smooth areas).
#[test]
fn a_drafted_plate_side_moves_along_the_cone_it_ends_on() {
    let (slope, lean) = (det::tan(0.05), det::cos(0.05));
    let volume = |d: f64| {
        let area = |z: f64| {
            let w = z * slope;
            plate_area(9.0 - w, 1.0, [w, w - d / lean], w)
        };
        let n = 64;
        let h = 6.0 / f64::from(n);
        let sum: f64 = (0..n)
            .map(|i| {
                let z = f64::from(i) * h;
                area(z) + 4.0 * area(z + 0.5 * h) + area(z + h)
            })
            .sum();
        sum * h / 6.0
    };
    let mut failed = Vec::new();
    for d in [2.0, -3.0, -4.0, -6.0, -8.0] {
        let b = plate_with_disc(9.0, 1.0, 0.05);
        let drawn = b.volume(1e-10).unwrap();
        assert!(
            (drawn - volume(0.0)).abs() < 1e-6,
            "{drawn}, not {}",
            volume(0.0)
        );
        let side = [0.5, 32.0 - 3.0 * slope, 3.0];
        failed.extend(moves_to("drafted", &b, &[side], d, volume(d)));
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Moves one after the other make the body one move makes, on the disc's round wall and on its cone
/// when drafted: the first leaves that wall a spline without its label, and the next carried it on
/// straight past its end (#41816, #41831).
#[test]
fn moves_one_after_the_other_stay_on_the_round_wall() {
    let lean = det::cos(0.05);
    let mut failed = Vec::new();
    for draft in [0.0, 0.05] {
        for steps in [&[-2.0, -5.0][..], &[-1.0, -2.0, -3.0], &[-5.0, 1.0, -3.0]] {
            let (b, one) = (
                plate_with_disc(9.0, 1.0, draft),
                plate_with_disc(9.0, 1.0, draft),
            );
            let side = |b: &Body, moved: f64| {
                let order = b.to_record().unwrap().1;
                let at =
                    32.0 - 3.0 * det::tan(draft) + if draft > 0.0 { moved / lean } else { moved };
                let side = b.face_at(&order, [0.5, at, 3.0], 1e-3).unwrap();
                (order, side.expect("the side"))
            };
            let mut moved = 0.0;
            for d in steps {
                let (order, face) = side(&b, moved);
                if let Err(e) = offset_faces(&b, &order, &[face], *d) {
                    failed.push(format!("{draft} {steps:?} by {d}: {e}"));
                }
                moved += d;
            }
            let (order, face) = side(&one, 0.0);
            offset_faces(&one, &order, &[face], moved).unwrap();
            let (got, want) = (b.volume(1e-10).unwrap(), one.volume(1e-10).unwrap());
            if (got - want).abs() > 1e-6 || !b.check(CheckLevel::All).unwrap().is_valid() {
                failed.push(format!("{draft} {steps:?}: {got}, not {want}"));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The integral of `height(t)` over a circle of radius `r` whose middle is `off` from a wall, `t`
/// the distance from the wall: over the circle's chord there, summed over its half angle.
#[allow(clippy::disallowed_methods)] // the volumes by hand, not the kernel's
fn over_circle(off: f64, r: f64, height: impl Fn(f64) -> f64) -> f64 {
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let (sin, cos) = det::sin_cos(a);
            2.0 * r * r * sin * sin * height(off - r * cos) * step
        })
        .sum()
}

/// How long the walls of [`walled_boss`] are, and where they stand before they move.
const LENGTH: f64 = 24.6;
const WALL: f64 = 10.0;

/// A hole beside a boss's middle: how far along the wall, its radius, and its floor's height over
/// the plate.
type Hole = [f64; 3];

/// The plate with a wall 7 high up to `wall`, and a boss of radius `r` and height `high`, its middle
/// at `y`, with `holes` in its top.
fn walled_boss(wall: f64, y: f64, (r, high): (f64, f64), holes: &[Hole]) -> Body {
    let plate = joined(
        make_box([0.0; 3], [LENGTH, 30.0, TOP]).unwrap(),
        make_box([0.0, 0.0, TOP], [LENGTH, wall, 7.0]).unwrap(),
        BooleanOp::Union,
    );
    let boss = make_cylinder([6.346, y, TOP - 1.0], r, 1.0 + high).unwrap();
    let mut b = joined(plate, boss, BooleanOp::Union);
    for &[aside, radius, floor] in holes {
        let drill = make_cylinder([6.346 + aside, y, TOP + floor], radius, 30.0).unwrap();
        b = joined(b, drill, BooleanOp::Subtract);
    }
    b
}

/// The foot of the wall of [`walled_boss`] at `wall` rounded `r`.
fn round_foot(b: &Body, wall: f64, r: f64) -> Result<(), Error> {
    let foot = solidcore_ops::pick::edges(b, &[[1.0, wall, TOP]], 1e-6)
        .unwrap()
        .unwrap()[0];
    blend(b, Blend::Round, &[foot], &[r], &[], Corners::Filled).map(|_| ())
}

/// A wall moved until its foot's round covers a low boss with a hole in its top: the hole goes on
/// up through the round (solidcraft#40857). The round used to fill it with no message, since the
/// boss itself is still there inside it. The part of the issue, whose hole ends in the boss; one
/// whose hole ends in the floor; one whose boss stands partly out of the round; and two holes in
/// one boss. By hand: the plate, the moved wall and its round, what of the boss stands clear of the
/// round, less each hole up to the higher of the two.
#[test]
fn a_wall_moved_over_a_low_boss_keeps_the_holes_in_it_open() {
    // the round, how far the wall moves, the boss's middle from the wall it had, its radius and
    // height, and each hole's place beside the boss's middle, radius and floor
    let cases: [(&str, [f64; 5], &[Hole]); 5] = [
        (
            "the issue's part",
            [3.358, 3.402, 4.869_412, 1.054_41, 0.099],
            &[[0.0, 0.577_82, 0.036_036]],
        ),
        (
            "a boss 0.4 high well inside a round of 6",
            [6.0, 5.0, 7.7, 1.0, 0.4],
            &[[0.0, 0.5, 0.2]],
        ),
        (
            "a hole that ends in the floor",
            [2.0, 1.5, 2.45, 0.4, 0.08],
            &[[0.0, 0.2, -1.0]],
        ),
        (
            "a boss partly out of the round, its hole clear of it",
            [2.0, 1.2, 2.45, 0.4, 0.2],
            &[[0.0, 0.1, 0.05]],
        ),
        (
            "two holes",
            [3.0, 3.0, 4.2, 0.7, 0.1],
            &[[0.35, 0.2, 0.03], [-0.35, 0.15, 0.05]],
        ),
    ];
    for (what, [r, d, from_wall, boss, high], holes) in cases {
        let b = walled_boss(WALL, WALL + from_wall, (boss, high), holes);
        round_foot(&b, WALL, r).unwrap();
        let got = moved(b, [1.0, WALL, 18.5], d)
            .unwrap_or_else(|e| panic!("{what}: {e}"))
            .volume(1e-10)
            .unwrap();
        let round = |t: f64| {
            if t < r {
                r - det::sqrt(r * r - (r - t) * (r - t))
            } else {
                0.0
            }
        };
        let off = from_wall - d;
        let bare = LENGTH * (30.0 * TOP + 7.0 * (WALL + d))
            + (1.0 - std::f64::consts::FRAC_PI_4) * r * r * LENGTH;
        let clear = over_circle(off, boss, |t| (high - round(t)).max(0.0));
        let bored: f64 = holes
            .iter()
            .map(|&[_, radius, floor]| over_circle(off, radius, |t| round(t).max(high) - floor))
            .sum();
        let want = bare + clear - bored;
        assert!((got - want).abs() < 1e-5, "{what}: {got} against {want}");
    }
}

/// A round that reaches only a sliver of the hole's mouth, 0.013 of its radius of 0.679, but is still
/// 0.119 higher than the hole's floor there. It used to run on down into the hole, with no message.
/// Trimming it there isn't built yet, so the move and the fillet both refuse, naming the hole.
#[test]
fn a_round_that_grazes_a_hole_in_a_low_boss_does_not_run_down_into_it() {
    let (r, d, off) = (3.6426, 3.5692, 3.1295);
    let boss = (0.9522, 0.196_14);
    let holes = [[0.0, 0.6791, 0.077_39]];
    let b = walled_boss(WALL, WALL + d + off, boss, &holes);
    round_foot(&b, WALL, r).unwrap();
    let e = moved(b, [1.0, WALL, 18.0], d).unwrap_err().to_string();
    assert!(e.contains("would remove the hole at"), "the move: {e}");
    let b = walled_boss(WALL + d, WALL + d + off, boss, &holes);
    let e = round_foot(&b, WALL + d, r).unwrap_err().to_string();
    assert!(e.contains("would remove the hole"), "the fillet: {e}");
}

/// A block 45 by 30 whose top, at `top`, falls off at 45 degrees below x = `line`, with holes
/// through it: each `[x, y, radius, chamfer]`, the chamfer on its rim in the slope (0: none).
fn sloped_block(line: f64, top: f64, holes: &[[f64; 4]]) -> Body {
    let mut b = make_box([0.0; 3], [45.0, 30.0, top]).unwrap();
    let chamfered = |b: Body, at: [f64; 3], size: f64| {
        let edge = solidcore_ops::pick::edges(&b, &[at], 1e-3)
            .unwrap()
            .unwrap()[0];
        blend(&b, Blend::Chamfer, &[edge], &[size], &[], Corners::Filled).unwrap();
        b
    };
    b = chamfered(b, [0.0, 15.0, top], line);
    for &[x, y, r, _] in holes {
        let tool = make_cylinder([x, y, -1.0], r, top + 2.0).unwrap();
        b = joined(b, tool, BooleanOp::Subtract);
    }
    for &[x, y, r, size] in holes {
        if size > 0.0 {
            b = chamfered(b, [x - r, y, x - r + top - line], size);
        }
    }
    b
}

/// The top moved up beside a hole that opens in it and in the slope, its rim in the slope
/// chamfered: the slope grows up past the hole, and the chamfer with it, at the size it has. The
/// chamfer's surface was carried on in straight lines instead: the chamfer came out a little off,
/// and once the slope's upper edge passed the hole's widest place the move was refused. So were many
/// moves down, which trim the chamfer.
#[test]
fn a_top_moved_beside_a_chamfered_slanted_rim_takes_the_chamfer_along() {
    // (name, where the slope starts, holes, moves)
    type Case<'a> = (&'a str, f64, &'a [[f64; 4]], &'a [f64]);
    let hole = [12.0, 14.0, 3.3, 1.3];
    let small = [12.0, 24.0, 2.6, 0.6];
    let plain = [35.0, 15.0, 4.0, 0.0];
    // (up: the slope's upper edge short of the holes' widest places, and past them)
    let up: &[f64] = &[0.4, 1.0, 3.0, 3.5];
    // (down: that edge still past the hole's widest place, then short of it)
    let down: &[f64] = &[-0.5, -1.5, -2.5];
    let cases: [Case; 4] = [
        ("one hole", 10.0, &[hole], up),
        ("two sizes", 10.0, &[hole, small], up),
        ("a plain hole in the top", 10.0, &[hole, plain], up),
        ("mostly in the slope", 12.6, &[[11.75, 9.3, 3.0, 0.5]], down),
    ];
    let mut failed = Vec::new();
    for (what, line, holes, moves) in cases {
        for &d in moves {
            let what = format!("{what}, by {d}");
            // (a chamfer that is only trimmed keeps its fitted net)
            let near = if d > 0.0 { 1e-6 } else { 2e-5 };
            match moved(sloped_block(line, 15.0, holes), [43.0, 28.0, 15.0], d) {
                Ok(got) => {
                    let want = sloped_block(line + d, 15.0 + d, holes);
                    let [got, want] = [got, want].map(|b| b.volume(1e-10).unwrap());
                    let off = (got - want).abs();
                    if off.is_nan() || off > near {
                        failed.push(format!("{what}: {got} against {want}"));
                    }
                }
                Err(e) => failed.push(format!("{what}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A block 45 by 30 and `top` high whose top slopes down (30 degrees) from x = `line` to its side at
/// x = 0, with a round hole through it near that line, the hole's rim in the slope chamfered by
/// `size` (0: not at all).
fn gently_sloped_block(line: f64, top: f64, size: f64) -> Body {
    let [run, drop] = [10.840_205, 6.258_595];
    let [x, y, r] = [12.380_524, 11.720_824, 2.205_354];
    let corners = [
        [0.0, 0.0],
        [45.0, 0.0],
        [45.0, top],
        [line, top],
        [0.0, top - line * drop / run],
    ];
    let outline: Vec<Curve> = (0..5)
        .map(|i| {
            let at = |i: usize| [corners[i % 5][0], 0.0, corners[i % 5][1]];
            Curve::Line {
                start: at(i),
                end: at(i + 1),
            }
        })
        .collect();
    let along = [0.0, 1.0, 0.0];
    let block = extrude(&outline, along, 30.0, 0.0, DraftCorner::default(), true).unwrap();
    let tool = make_cylinder([x, y, -1.0], r, top + 2.0).unwrap();
    let b = joined(stored(&block), tool, BooleanOp::Subtract);
    if size > 0.0 {
        let rim = [x - r, y, top - (line - x + r) * drop / run];
        let edge = solidcore_ops::pick::edges(&b, &[rim], 1e-3)
            .unwrap()
            .unwrap()[0];
        blend(&b, Blend::Chamfer, &[edge], &[size], &[], Corners::Filled).unwrap();
    }
    b
}

/// The top moved until the slope's upper edge has passed the whole hole, up or down: the hole then
/// lies wholly in the slope or wholly in the top, and the move is refused or gives that block. Down,
/// it left a fin of the old slope standing in front of the hole, between two new upright walls, and
/// a volume above that of the block with a plain hole.
#[test]
fn a_top_moved_past_a_whole_chamfered_hole_leaves_no_fin() {
    let (line, top) = (10.840_205, 16.906_641);
    let slope = 6.258_595 / line;
    for (d, chamfer_left) in [(-2.725_763, 0.0), (3.5, 0.327_981), (5.0, 0.327_981)] {
        let b = gently_sloped_block(line, top, 0.327_981);
        let Ok(got) = moved(b, [44.3, 29.3, top], d) else {
            continue;
        };
        let want = gently_sloped_block(line + d / slope, top + d, chamfer_left);
        let [got, want] = [got, want].map(|b| b.volume(1e-10).unwrap());
        assert!((got - want).abs() < 2e-5, "by {d}: {got} against {want}");
    }
}

/// A block `long` by `wide` and `top` high whose top falls off from x = `line` to its side at x = 0,
/// by `slope` for each millimetre.
#[derive(Clone, Copy, Debug)]
struct Sloped {
    long: f64,
    wide: f64,
    top: f64,
    line: f64,
    slope: f64,
}

impl Sloped {
    /// The block of tangency-labs/solidcraft#43401: 30 degrees.
    const PART: Self = Self {
        long: 45.0,
        wide: 30.0,
        top: 16.906_641,
        line: 10.840_205,
        slope: 6.258_595 / 10.840_205,
    };

    /// The block whose top is `d` higher, on the same slope.
    fn raised(self, d: f64) -> Self {
        Self {
            top: self.top + d,
            line: self.line + d / self.slope,
            ..self
        }
    }

    fn body(self) -> Body {
        let low = self.top - self.line * self.slope;
        let at = [
            [0.0, 0.0],
            [self.long, 0.0],
            [self.long, self.top],
            [self.line, self.top],
            [0.0, low],
        ]
        .map(|[x, z]| [x, 0.0, z]);
        let outline: Vec<Curve> = (0..5)
            .map(|i| Curve::Line {
                start: at[i],
                end: at[(i + 1) % 5],
            })
            .collect();
        let along = [0.0, 1.0, 0.0];
        let corner = DraftCorner::default();
        stored(&extrude(&outline, along, self.wide, 0.0, corner, true).unwrap())
    }

    /// The block with `tools` cut out of it or joined to it.
    fn with(self, tools: &[(BooleanOp, Body)]) -> Body {
        tools.iter().fold(self.body(), |b, (op, tool)| {
            boolean(b, stored(tool), *op).unwrap().unwrap()
        })
    }

    /// The top moved by `d`, against the block made at the new height: `Ok(true)` for the same
    /// volume and number of faces, `Ok(false)` where the move is refused, else what is wrong.
    fn moved_top(self, tools: &[(BooleanOp, Body)], d: f64) -> Result<bool, String> {
        let at = [self.long - 0.5, self.wide - 0.6, self.top];
        let Ok(got) = moved(self.with(tools), at, d) else {
            return Ok(false);
        };
        same_part(&got, &self.raised(d).with(tools)).map(|()| true)
    }
}

/// Whether `got` has the volume and the number of faces of `want`, else both of each.
fn same_part(got: &Body, want: &Body) -> Result<(), String> {
    let [got, want] = [got, want].map(|b| {
        let faces = b.to_record().unwrap().0.faces.len();
        (b.volume(1e-10).unwrap(), faces)
    });
    if (got.0 - want.0).abs() < 1e-6 * want.0 && got.1 == want.1 {
        Ok(())
    } else {
        Err(format!("{got:?} against {want:?}"))
    }
}

/// A hole of radius `r` at (x, y), through the block or down to z = `floor`.
fn bore([x, y, r]: [f64; 3], floor: f64) -> (BooleanOp, Body) {
    let drill = make_cylinder([x, y, floor], r, 90.0).unwrap();
    (BooleanOp::Subtract, drill)
}

/// A pin of radius `r` at (x, y), from inside the block up to z = `top`.
fn pin([x, y, r]: [f64; 3], top: f64) -> (BooleanOp, Body) {
    let pin = make_cylinder([x, y, 2.0], r, top - 2.0).unwrap();
    (BooleanOp::Union, pin)
}

/// Where the hole of tangency-labs/solidcraft#43401 is.
const HOLE: [f64; 3] = [12.380_524, 11.720_824, 2.205_354];

/// The top moved until the slope's upper edge has passed a hole or a pin that cut it, or not so far,
/// down and up: always the block made at the new height. Past it, the move left the old slope standing
/// between the two old corners, on two upright walls (18,619.836 for 18,603.246 with the hole
/// through the block, by -2.725763), or was refused.
#[test]
fn a_top_moved_past_a_hole_or_a_pin_that_cuts_its_edge_is_the_block_made_there() {
    type Case = (&'static str, Vec<(BooleanOp, Body)>);
    let through = || bore(HOLE, -1.0);
    let cases: [Case; 5] = [
        ("a hole", vec![through()]),
        ("a blind hole", vec![bore(HOLE, 6.0)]),
        ("a pin", vec![pin(HOLE, 30.0)]),
        ("two holes", vec![through(), bore([12.0, 22.0, 2.0], -1.0)]),
        (
            "and one in the top",
            vec![through(), bore([30.0, 20.0, 3.0], -1.0)],
        ),
    ];
    let mut failed = Vec::new();
    for (what, tools) in &cases {
        for d in [-4.0, -2.725_763, -0.5, -0.3, 0.3, 1.0, 2.5, 3.5, 5.0] {
            match Sloped::PART.moved_top(tools, d) {
                Ok(true) => {}
                Ok(false) => failed.push(format!("{what} by {d}: refused")),
                Err(e) => failed.push(format!("{what} by {d}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The volume of the part of tangency-labs/solidcraft#43401 by hand: its section less the hole, which
/// is all under the flat top once the slope's upper edge has passed it.
#[test]
fn a_top_moved_down_past_the_hole_has_the_volume_worked_out_by_hand() {
    let d = -2.725_763;
    let b = Sloped::PART.with(&[bore(HOLE, -1.0)]);
    let b = moved(b, [44.3, 29.3, Sloped::PART.top], d).unwrap();
    let Sloped {
        long,
        wide,
        top,
        line,
        slope,
    } = Sloped::PART.raised(d);
    let section = long * top - 0.5 * line * line * slope;
    let want = section * wide - PI * HOLE[2] * HOLE[2] * top;
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-5, "{got} against {want}");
    assert!((want - 18_603.246_5).abs() < 1e-3, "{want}");
    assert_eq!(b.to_record().unwrap().0.faces.len(), 8);
}

/// A square pocket and a square pin across the edge: right or refused, never another part.
#[test]
fn a_top_moved_past_a_square_pocket_or_pin_is_right_or_refused() {
    let [x, y, r] = HOLE;
    let post = |z: f64, h: f64| make_box([x - r, y - r, z], [2.0 * r, 2.0 * r, h]).unwrap();
    let pocket = [(BooleanOp::Subtract, post(-1.0, 90.0))];
    let boss = [(BooleanOp::Union, post(2.0, 28.0))];
    let mut wrong = Vec::new();
    for (what, tools) in [("pocket", &pocket), ("pin", &boss)] {
        for d in [-4.0, -2.725_763, -0.5, -0.3, 1.0, 2.5, 5.0] {
            if let Err(e) = Sloped::PART.moved_top(tools, d) {
                wrong.push(format!("{what} by {d}: {e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A pin whose top the moved face passes, and a blind hole whose floor it passes: nothing of either
/// is left to put back, so the move is refused or gives the block made there.
#[test]
fn a_top_moved_past_the_end_of_a_pin_or_a_blind_hole_is_right_or_refused() {
    let low_pin = [pin(HOLE, 18.0)];
    let shallow = [bore(HOLE, 14.6)];
    for (what, tools, d) in [("pin", &low_pin, 3.5), ("hole", &shallow, -2.725_763)] {
        if let Err(e) = Sloped::PART.moved_top(tools, d) {
            panic!("{what} by {d}: {e}");
        }
    }
}

/// Blocks of many sizes and slopes with a hole or a pin somewhere across the slope's upper edge, their
/// tops moved to all sides of it. None may come out as another part than the block made at the new
/// height, and none may be refused.
#[test]
fn tops_moved_beside_holes_across_a_slopes_edge_are_the_blocks_made_there() {
    // a fixed sequence of numbers in 0..1 (Lehmer's, modulus 2^31 - 1)
    let mut state: u64 = 43_401;
    let mut next = move |from: f64, to: f64| {
        state = state * 48_271 % 2_147_483_647;
        from + (to - from) * f64::from(u32::try_from(state).unwrap()) / 2_147_483_647.0
    };
    let (mut wrong, mut refused, mut past, mut tried) = (Vec::new(), Vec::new(), 0, 0);
    while tried < 48 {
        let (long, wide, top) = (next(25.0, 80.0), next(20.0, 50.0), next(10.0, 30.0));
        let line = next(6.0, 0.55 * long);
        let slope = det::tan(next(12.0, 65.0).to_radians());
        let r = next(1.0, 4.0);
        let x = line + next(-0.95, 0.95) * r;
        let y = next(r + 2.0, wide - r - 2.0);
        let up = if tried % 2 == 0 { 1.0 } else { -1.0 };
        let d = up * next(0.02, 2.2) * r * slope;
        let block = Sloped {
            long,
            wide,
            top,
            line,
            slope,
        };
        let new = block.raised(d);
        let low = top - line * slope;
        if low < 2.5 || new.top - low < 1.0 || new.line > long - 3.0 || x - r < 1.0 {
            continue;
        }
        let tools = match tried % 4 {
            3 => [pin([x, y, r], top.max(new.top) + 8.0)],
            2 => [bore([x, y, r], 0.4 * low)],
            _ => [bore([x, y, r], -1.0)],
        };
        past += usize::from((new.line - x).abs() > r);
        let what = format!("case {tried}, {block:?}, hole {x} {y} {r}, by {d}");
        match block.moved_top(&tools, d) {
            Ok(true) => {}
            Ok(false) => refused.push(what),
            Err(e) => wrong.push(format!("{what}: {e}")),
        }
        tried += 1;
    }
    assert!(
        past >= 10,
        "only {past} of {tried} tops moved past their hole"
    );
    assert!(
        wrong.is_empty() && refused.is_empty(),
        "of {past} moved past their hole, wrong: {wrong:#?}, refused: {refused:#?}"
    );
}

/// The top moved together with the pin's own top, or with the blind hole's floor: both go, also where
/// the pin or the hole is taken off for it. Put back at its old height, the end that was picked
/// stayed behind with nothing said.
#[test]
fn a_top_moved_with_the_end_of_a_pin_or_a_hole_takes_the_end_along() {
    type Tool = fn([f64; 3], f64) -> (BooleanOp, Body);

    let [x, y, _] = HOLE;
    let part = Sloped::PART;
    let top = [part.long - 0.5, part.wide - 0.6, part.top];
    let tools: [(&str, Tool, f64); 2] = [("a pin", pin, 25.0), ("a blind hole", bore, 6.0)];
    for (what, tool, end) in tools {
        for d in [-2.725_763, -0.3, 1.0, 3.5] {
            let picks = [top, [x, y, end]];
            let got = moved_together(part.with(&[tool(HOLE, end)]), &picks, d)
                .unwrap_or_else(|e| panic!("{what} by {d}: {e}"));
            same_volume(what, &got, &part.raised(d).with(&[tool(HOLE, end + d)]));
        }
    }
}

/// The top moved up together with the side of a thin shelf that then hangs over the hole. The hole is
/// drilled again after the move, and must not go through the shelf as well.
#[test]
fn a_top_moved_with_a_shelf_over_its_hole_does_not_drill_the_shelf() {
    let (part, d) = (Sloped::PART, 3.0);
    let (long, wide, top) = (part.long, part.wide, part.top);
    let with_shelf = |block: Sloped, from: f64| {
        let post = make_box([long - 2.0, 0.0, top - 1.0], [2.0, wide, 5.4]).unwrap();
        let shelf = make_box([from, 0.0, top + 3.6], [long - from, wide, 0.8]).unwrap();
        let b = joined(block.with(&[bore(HOLE, -1.0)]), post, BooleanOp::Union);
        joined(b, shelf, BooleanOp::Union)
    };
    let side = HOLE[0] + HOLE[2] + 0.5;
    let picks = [[30.0, wide - 0.6, top], [side, 5.0, top + 4.0]];
    if let Ok(got) = moved_together(with_shelf(part, side), &picks, d) {
        same_part(&got, &with_shelf(part.raised(d), side - d)).unwrap();
    }
}

/// The top moved together with the wall of the pin: the pin gets thinner by as much, or the move is
/// refused. It is never the pin as it was.
#[test]
fn a_top_moved_with_the_wall_of_a_pin_is_right_or_refused() {
    let ([x, y, r], d) = (HOLE, -1.2);
    let part = Sloped::PART;
    let picks = [
        [part.long - 0.5, part.wide - 0.6, part.top],
        [x, y + r, 22.0],
    ];
    if let Ok(got) = moved_together(part.with(&[pin(HOLE, 25.0)]), &picks, d) {
        let thin = part.raised(d).with(&[pin([x, y, r + d], 25.0)]);
        same_volume("a thinner pin", &got, &thin);
    }
}

/// A blind hole whose floor leans by one degree, about a line through the hole's axis: the floor
/// keeps its lean, or the move is refused. A square floor there has the same volume.
#[test]
fn a_top_moved_past_a_hole_with_a_leaning_floor_keeps_the_floor() {
    let ([x, y, r], z) = (HOLE, 6.0);
    let (sin, cos) = det::sin_cos(1.0_f64.to_radians());
    let lean = make_cylinder([0.0; 3], 10.0, 60.0).unwrap();
    lean.transform(&[
        [cos, 0.0, -sin, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [sin, 0.0, cos, 0.0],
        [x, y, z, 1.0],
    ])
    .unwrap();
    let tool = joined(bore(HOLE, 3.0).1, lean, BooleanOp::Intersect);
    let b = Sloped::PART.with(&[(BooleanOp::Subtract, tool)]);
    // a point of the floor's rim, off the wall's seam
    let across = -r * det::cos(PI / 4.0);
    let rim = [x + across, y - across, z - across * sin / cos];
    let on_rim = |b: &Body| {
        solidcore_ops::pick::edges(b, &[rim], 1e-4)
            .unwrap()
            .unwrap()
            .len()
    };
    assert_eq!(on_rim(&b), 1);
    let top = [44.3, 29.3, Sloped::PART.top];
    if let Ok(got) = moved(b, top, -2.725_763) {
        assert_eq!(on_rim(&got), 1);
    }
}

/// A flight of steps along x, 50 wide.
#[derive(Clone, Debug)]
struct Steps {
    /// Where each tread starts, and where the last one ends.
    at: Vec<f64>,
    /// How high each tread is.
    treads: Vec<f64>,
}

impl Steps {
    fn body(&self) -> Body {
        let mut outline = vec![[0.0, 0.0], [*self.at.last().unwrap(), 0.0]];
        for (ends, &z) in self.at.windows(2).zip(&self.treads).rev() {
            // (two treads of one height are one face)
            if outline.last().is_some_and(|at| (at[1] - z).abs() < 1e-9) {
                outline.pop();
            } else {
                outline.push([ends[1], z]);
            }
            outline.push([ends[0], z]);
        }
        let side: Vec<Curve> = (0..outline.len())
            .map(|i| {
                let [from, to] = [outline[i], outline[(i + 1) % outline.len()]];
                Curve::Line {
                    start: [from[0], 0.0, from[1]],
                    end: [to[0], 0.0, to[1]],
                }
            })
            .collect();
        let along = [0.0, 1.0, 0.0];
        stored(&extrude(&side, along, 50.0, 0.0, DraftCorner::default(), true).unwrap())
    }

    fn with(&self, tool: &(BooleanOp, Body)) -> Body {
        boolean(self.body(), stored(&tool.1), tool.0)
            .unwrap()
            .unwrap()
    }

    /// The treads `picked` moved by `d` in one go, against the steps made at the new heights, as
    /// [`Sloped::moved_top`] says it.
    fn moved(&self, tool: &(BooleanOp, Body), picked: &[usize], d: f64) -> Result<bool, String> {
        let mut new = self.clone();
        let mut picks = Vec::new();
        for &i in picked {
            picks.push([(self.at[i] + self.at[i + 1]) / 2.0, 0.4, self.treads[i]]);
            new.treads[i] += d;
        }
        let Ok(got) = moved_together(self.with(tool), &picks, d) else {
            return Ok(false);
        };
        same_part(&got, &new.with(tool)).map(|()| true)
    }
}

/// A square slot, 12 along the steps and `2 r` across, a six-sided hole and a round one, each through
/// the steps, and a rib as large as the slot up to z = 40: with its middle at (x, y).
fn across_a_riser([x, y, r]: [f64; 3]) -> [(&'static str, (BooleanOp, Body)); 4] {
    let post = |z: f64, h: f64| make_box([x - 6.0, y - r, z], [12.0, 2.0 * r, h]).unwrap();
    let corner = |i: u32| {
        let turn = f64::from(i) * PI / 3.0;
        [x - r * det::sin(turn), y + r * det::cos(turn), -1.0]
    };
    let six: Vec<Curve> = (0..6)
        .map(|i| Curve::Line {
            start: corner(i),
            end: corner((i + 1) % 6),
        })
        .collect();
    let up = [0.0, 0.0, 1.0];
    let six = extrude(&six, up, 90.0, 0.0, DraftCorner::default(), true).unwrap();
    [
        ("a slot", (BooleanOp::Subtract, post(-1.0, 90.0))),
        ("a six-sided hole", (BooleanOp::Subtract, six)),
        ("a round hole", bore([x, y, r], -1.0)),
        ("a rib", (BooleanOp::Union, post(2.0, 38.0))),
    ]
}

/// Treads moved together by the height of their step, with a hole or a rib across the riser: each
/// corner of the lower tread lands where the upper tread's was. That is no corner left behind, and
/// the move is not refused. The same a little short of it.
#[test]
fn treads_moved_by_the_height_of_their_step_keep_what_is_across_the_riser() {
    let flights = [
        (vec![0.0, 20.0, 40.0], vec![10.0, 15.0]),
        (vec![0.0, 16.0, 30.0, 46.0], vec![10.0, 15.0, 20.0]),
    ];
    let mut failed = Vec::new();
    for (at, treads) in flights {
        let steps = Steps { at, treads };
        let all: Vec<usize> = (0..steps.treads.len()).collect();
        for (what, tool) in across_a_riser([steps.at[1], 20.0, 5.0]) {
            for d in [5.0, -5.0, 4.9, -4.9] {
                let what = format!("{what}, {} treads by {d}", all.len());
                match steps.moved(&tool, &all, d) {
                    Ok(true) => {}
                    Ok(false) => failed.push(format!("{what}: refused")),
                    Err(e) => failed.push(format!("{what}: {e}")),
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// One of two treads moved level with the other, and a tread moved together with the floor of a
/// notch across its riser, until the floor is where the tread was. A tread moved level with the other
/// one takes the riser between them away, and one moved past it turns the riser round: this call may
/// refuse both, as `SolidCraft` then makes them from the space the tread sweeps
/// (`swept_face::past_a_neighbour`), but gives no other part.
#[test]
fn a_tread_moved_level_with_the_other_or_with_a_notchs_floor_is_the_part_made_there() {
    type Tool = fn(f64) -> (BooleanOp, Body);

    let steps = Steps {
        at: vec![0.0, 20.0, 40.0],
        treads: vec![10.0, 15.0],
    };
    let [slot, _, round, _] = across_a_riser([20.0, 20.0, 5.0]);
    for (what, tool) in [slot, round] {
        assert_eq!(steps.moved(&tool, &[0], 4.9), Ok(true), "{what} by 4.9");
        for d in [5.0, 6.0, 8.0] {
            if let Err(e) = steps.moved(&tool, &[0], d) {
                panic!("{what} by {d}: {e}");
            }
        }
    }
    let tools: [(&str, Tool); 2] = [
        ("a notch", |floor| {
            let tool = make_box([14.0, 15.0, floor], [12.0, 10.0, 60.0]).unwrap();
            (BooleanOp::Subtract, tool)
        }),
        ("a blind hole", |floor| bore([20.0, 20.0, 5.0], floor)),
    ];
    for (what, tool) in tools {
        for d in [3.0, 2.9, -1.5] {
            let picks = [[30.0, 0.4, 15.0], [21.0, 20.0, 12.0]];
            let got = moved_together(steps.with(&tool(12.0)), &picks, d)
                .unwrap_or_else(|e| panic!("{what} by {d}: {e}"));
            let mut new = steps.clone();
            new.treads[1] += d;
            same_part(&got, &new.with(&tool(12.0 + d)))
                .unwrap_or_else(|e| panic!("{what} by {d}: {e}"));
        }
    }
}

/// Steps of many sizes with a hole or a rib somewhere across the first riser, all their treads moved
/// together, by the height of a step or less, or only the lowest or the highest one. None may come
/// out as another part than the steps made at the new heights, and none of those moved together may
/// be refused: before a corner left behind was looked for, all of them were right.
#[test]
fn treads_of_many_flights_moved_are_the_steps_made_there() {
    // a fixed sequence of numbers in 0..1 (Lehmer's, modulus 2^31 - 1)
    let mut state: u64 = 45_308;
    let mut next = move |from: f64, to: f64| {
        state = state * 48_271 % 2_147_483_647;
        from + (to - from) * f64::from(u32::try_from(state).unwrap()) / 2_147_483_647.0
    };
    let mut failed = Vec::new();
    for case in 0..36 {
        let (step, low) = (next(3.0, 6.0), next(9.0, 14.0));
        let steps = if case % 2 == 0 {
            Steps {
                at: vec![0.0, next(14.0, 30.0), 46.0],
                treads: vec![low, low + step],
            }
        } else {
            Steps {
                at: vec![0.0, next(14.0, 18.0), next(30.0, 34.0), 46.0],
                treads: vec![low, low + step, low + 2.0 * step],
            }
        };
        let hole = [
            steps.at[1] + next(-3.0, 3.0),
            next(16.0, 34.0),
            next(3.5, 6.0),
        ];
        let (what, tool) = across_a_riser(hole).into_iter().nth(case / 2 % 4).unwrap();
        let d = match case % 3 {
            0 => step,
            1 => -step,
            _ => next(-0.9, 0.9) * step,
        };
        let all: Vec<usize> = (0..steps.treads.len()).collect();
        let last = all.len() - 1;
        for picked in [all.as_slice(), &[0], &[last]] {
            let what = format!("case {case}, {steps:?}, {what} at {hole:?}, {picked:?} by {d}");
            match steps.moved(&tool, picked, d) {
                Ok(true) => {}
                Ok(false) if picked.len() == 1 => {}
                Ok(false) => failed.push(format!("{what}: refused")),
                Err(e) => failed.push(format!("{what}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// How deep the plates below are.
const DEEP: f64 = 10.0;

/// A plate 40 x 40 with its corner at (40, 0) rounded 10, its side at x 40 moved `d`.
fn plate(d: f64) -> Body {
    let b = make_box([0.0; 3], [40.0 + d, 40.0, DEEP]).unwrap();
    corner_rounded(b, [40.0 + d, 0.0, DEEP / 2.0], 10.0)
}

/// An angle plate with arms 20 wide and 40 long, its inside corner rounded 6, its side at y 20
/// moved `d`.
fn angle_plate(d: f64) -> Body {
    let arm = make_box([0.0; 3], [40.0, 20.0 + d, DEEP]).unwrap();
    let other = make_box([0.0; 3], [20.0, 40.0, DEEP]).unwrap();
    let b = joined(arm, other, BooleanOp::Union);
    corner_rounded(b, [20.0, 20.0 + d, DEEP / 2.0], 6.0)
}

fn corner_rounded(b: Body, at: [f64; 3], r: f64) -> Body {
    let edge = solidcore_ops::pick::edges(&b, &[at], 1e-6)
        .unwrap()
        .unwrap()[0];
    blend(&b, Blend::Round, &[edge], &[r], &[], Corners::Filled).unwrap();
    b
}

/// `b` with holes drilled through it, each at `(x, y)` with its radius.
fn drilled(b: Body, holes: &[[f64; 3]]) -> Body {
    holes.iter().fold(b, |b, &[x, y, r]| {
        let drill = make_cylinder([x, y, -1.0], r, DEEP + 2.0).unwrap();
        joined(b, drill, BooleanOp::Subtract)
    })
}

/// A side moved with the round on its corner cut in two, or cut off the side, by a hole: the round
/// goes with the side, and the hole stays (tangency-labs/solidcraft#41611).
#[test]
fn a_corner_round_that_a_hole_opens_follows_its_side() {
    let cases: [(&[[f64; 3]], &[f64]); 5] = [
        // open to both sides of the round
        (&[[36.0, 4.0, 3.0]], &[2.0, -1.0]),
        // moved until the hole is closed again
        (&[[36.0, 4.0, 3.0]], &[5.0]),
        // the line where the round meets the moved side is gone
        (&[[38.0, 8.0, 4.0]], &[2.0, -0.5]),
        // the line where it meets the other side is gone
        (&[[32.0, 2.0, 4.0]], &[2.0, -1.0]),
        // the corner opened by two holes
        (&[[33.5, 2.0, 1.2], [38.0, 6.5, 1.2]], &[1.0]),
    ];
    for (holes, moves) in cases {
        for &d in moves {
            let b = moved(drilled(plate(0.0), holes), [40.0, 34.0, 5.0], d).unwrap();
            let want = drilled(plate(d), holes);
            same_volume(&format!("{holes:?} moved {d}"), &b, &want);
        }
    }
}

/// The same in an inside corner.
#[test]
fn an_inside_corner_round_that_a_hole_opens_follows_its_side() {
    for hole in [
        [23.0, 23.0, 2.0],
        [22.0, 24.0, 3.0],
        [20.5, 20.5, 4.0],
        [25.0, 18.5, 2.0],
    ] {
        for d in [2.0, -2.0] {
            let b = moved(drilled(angle_plate(0.0), &[hole]), [36.0, 20.0, 5.0], d).unwrap();
            let want = drilled(angle_plate(d), &[hole]);
            same_volume(&format!("{hole:?} moved {d}"), &b, &want);
        }
    }
}

/// Where such a hole cannot be filled and drilled again, the move is refused and the part stays as
/// it was: the round is never left behind.
#[test]
fn a_round_that_cannot_follow_past_its_hole_refuses_the_move() {
    let rounded_top = || {
        let b = plate(0.0);
        let at = [40.0, 34.0, DEEP];
        corner_rounded(b, at, 2.0)
    };
    let hole = [36.0, 4.0, 3.0];
    let b = drilled(rounded_top(), &[hole]);
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, [40.0, 34.0, 5.0], 1e-3).unwrap().unwrap();
    let before = b.volume(1e-10).unwrap();
    let refused = offset_faces(&b, &order, &[f], 2.0).unwrap_err().to_string();
    assert!(
        refused.contains("a hole cuts through the round"),
        "{refused}"
    );
    assert!((b.volume(1e-10).unwrap() - before).abs() < 1e-9);
}

/// A round picked together with its sides moves as one of them: a hole that opens it is no reason to
/// refuse the move, as the round is not left behind.
#[test]
fn a_round_that_a_hole_opens_moves_when_it_is_picked_with_its_sides() {
    let hole = [36.0, 4.0, 3.0];
    // the two sides, and what the hole leaves of the round at either end of it
    let picks = [
        [40.0, 34.0, 5.0],
        [6.0, 0.0, 5.0],
        [39.903, 8.608, 5.0],
        [31.392, 0.097, 5.0],
    ];
    for d in [1.0, -1.0] {
        let got = moved_together(drilled(plate(0.0), &[hole]), &picks, d).unwrap();
        let grown = make_box([0.0, -d, 0.0], [40.0 + d, 40.0 + d, DEEP]).unwrap();
        let grown = corner_rounded(grown, [40.0 + d, -d, DEEP / 2.0], 10.0 + d);
        same_volume(&format!("moved {d}"), &got, &drilled(grown, &[hole]));
    }
}

/// A disc of radius 20 and height 10, a pocket of radius 3 about (0, 20) cut through its rim, a
/// round stop of radius 3 about (0, `at`) and height 8 in the pocket, and the pocket's part of
/// the disc joined back above the stop: a lid. Between the pocket's wall and the stop's, a small
/// piece of the lid's underside stays bare at each side.
fn lid_over_a_stop(at: f64) -> Body {
    let up = |outline: &[Curve], height: f64| {
        let axis = [0.0, 0.0, 1.0];
        extrude(outline, axis, height, 0.0, DraftCorner::default(), true).unwrap()
    };
    // the disc and the pocket meet where x² + y² = 400 and x² + (y - 20)² = 9
    let y = 791.0 / 40.0;
    let x = (400.0_f64 - y * y).sqrt();
    let inner = |z: f64| {
        let mut outline = [
            arc([0.0, 0.0], 20.0, [x, y], [-x, y], 1.0),
            arc([0.0, 20.0], 3.0, [-x, y], [x, y], 1.0),
        ];
        for curve in &mut outline {
            if let Curve::Arc { center, .. } = curve {
                center[2] = z;
            }
        }
        up(&outline, 10.0 - z)
    };
    let round = |c: f64, r: f64, height: f64| {
        let start = [r, c];
        up(&[arc([0.0, c], r, start, start, 1.0)], height)
    };
    let b = joined(round(0.0, 20.0, 10.0), inner(0.0), BooleanOp::Subtract);
    let b = joined(b, round(at, 3.0, 8.0), BooleanOp::Union);
    joined(b, inner(8.0), BooleanOp::Union)
}

/// The area discs of radii `a` and `b` share, their middles `d` apart.
fn shared(a: f64, b: f64, d: f64) -> f64 {
    let x = (d * d + a * a - b * b) / (2.0 * d);
    let cap = |r: f64, h: f64| r * r * (h / r).acos() - h * (r * r - h * h).sqrt();
    cap(a, x) + cap(b, d - x)
}

/// The disc's wall moved in past the corner where the pocket's wall meets the stop's
/// (tangency-labs/solidcraft#45104). The bare pieces of the lid's underside shrink to nothing at
/// that corner, 0.025 to 0.075 inside the wall, and past it the stop fills the pocket. So there
/// is the smaller disc, `10 π R²`, and 8 high what the stop has outside it. It was refused where
/// the edge that closes to a point is on a circle found in two pieces.
#[test]
fn a_round_wall_moves_in_past_the_corner_under_a_lid() {
    let mut wrong = Vec::new();
    for at in [19.4, 19.45, 19.5] {
        for d in [-0.1, -0.5, -1.0] {
            let r = 20.0 + d;
            let want = 10.0 * PI * r * r + 8.0 * (9.0 * PI - shared(r, 3.0, at));
            let what = format!("stop at {at}");
            wrong.extend(moves_to(
                &what,
                &lid_over_a_stop(at),
                &[[0.0, 20.0, 9.0]],
                d,
                want,
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
