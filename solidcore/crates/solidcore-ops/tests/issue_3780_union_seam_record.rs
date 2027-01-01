//! solidcore#3780: a union that merges two pieces of one round face across its seam puts the
//! seam's missing part in as an edge. It was left as a curve on the surface, which the B-rep
//! record cannot carry, so a sound solid could not be saved or written to STEP.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test
#![allow(clippy::disallowed_methods)] // the test's closed forms, not ops geometry

mod common;

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use common::{all_fixes, kernel_copy};
use solidcore::curve::curve::CurveKind;
use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::{revolve, Curve};
use solidcore_ops::{make_box, Body, BooleanOp, CheckLevel};

type P = [f64; 3];

const O: P = [0.0; 3];

fn line(start: P, end: P) -> Curve {
    Curve::Line { start, end }
}

/// `b` turned about z, right-handed.
fn turned(b: &Body, degrees: f64) -> Body {
    let (s, c) = degrees.to_radians().sin_cos();
    let out = b.copy().unwrap();
    out.transform(&[
        [c, s, 0.0, 0.0],
        [-s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    out
}

fn op(a: &Body, b: &Body, o: BooleanOp) -> Body {
    boolean(a.copy().unwrap(), b.copy().unwrap(), o)
        .unwrap()
        .unwrap()
}

/// `b` has no edge left as a curve on a surface, and its record gives the same body back: valid,
/// with as many faces, and of volume `v` within `within` of it.
fn has_a_record(name: &str, b: &Body, v: f64, within: f64) {
    let (_, brep) = kernel_copy(b);
    for &e in brep.edge_list() {
        let on_surface = matches!(
            brep.edge(e)
                .unwrap()
                .curve
                .as_ref()
                .map(solidcore::curve::curve::Curve::kind),
            Some(CurveKind::CrvOnSurf(_))
        );
        assert!(!on_surface, "{name}: {e:?} is a curve on a surface");
    }
    assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{name}");
    let (record, _) = b.to_record().unwrap();
    let (back, _) = Body::from_record(&record, false).unwrap();
    assert!(back.check(CheckLevel::All).unwrap().is_valid(), "{name}");
    assert_eq!(back.to_record().unwrap().0.faces.len(), record.faces.len());
    for (what, body) in [("made", b), ("read back", &back)] {
        let got = body.volume(1e-10).unwrap();
        assert!((got - v).abs() <= within * v, "{name} {what}: {got} vs {v}");
    }
}

/// Two parts of one ball that overlap: the ball less its quarter from 60 to 150 degrees about
/// z, and its sector from 0 to `to`. Together they lack the wedge from `to` to 150 degrees, so
/// the volume is `4/3 π r³ (210 + to) / 360`. The ball is turned about an axis `tilt` from the
/// horizontal, its seam `from` degrees round that axis; at 90 the seam ran right across the
/// merged face, the edge there between two faces of the one sphere.
#[test]
fn two_parts_of_a_ball_joined_across_its_seam_have_a_record() {
    all_fixes();
    let r = 6.0;
    for (tilt, to) in [(30f64, 120f64), (0.0, 120.0), (30.0, 90.0), (50.0, 145.0)] {
        for from in [0f64, 90.0, 180.0, 270.0] {
            let (s, c) = tilt.to_radians().sin_cos();
            let (sf, cf) = from.to_radians().sin_cos();
            // the ball's axis, and square to it the seam's side and the profile's normal
            let w = [c, 0.0, s];
            let side = [-s * cf, sf, c * cf];
            let normal = [
                side[1] * w[2] - side[2] * w[1],
                side[2] * w[0] - side[0] * w[2],
                side[0] * w[1] - side[1] * w[0],
            ];
            let half = |axis: P, reference: P| Curve::Arc {
                center: O,
                axis,
                reference,
                radius: r,
                start: -FRAC_PI_2,
                end: FRAC_PI_2,
            };
            let ball = revolve(
                &[
                    half(normal, side),
                    line(w.map(|x| x * r), w.map(|x| -x * r)),
                ],
                O,
                w.map(|x| -x),
                TAU,
                true,
            )
            .unwrap();
            let quarter = make_box([0.0, -2.0 * r, -2.0 * r], [2.0 * r, 2.0 * r, 4.0 * r]).unwrap();
            let part = turned(&op(&ball, &quarter, BooleanOp::Subtract), 150.0);
            let sector = revolve(
                &[
                    half([0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
                    line([0.0, 0.0, r], [0.0, 0.0, -r]),
                ],
                O,
                [0.0, 0.0, 1.0],
                to.to_radians(),
                true,
            )
            .unwrap();
            let v = 4.0 / 3.0 * PI * r * r * r * (210.0 + to) / 360.0;
            has_a_record(
                &format!("tilt {tilt}, to {to}, seam at {from}"),
                &op(&sector, &part, BooleanOp::Union),
                v,
                1e-9,
            );
        }
    }
}

/// A cone (point at -2w, base at 5w, 25 degrees from its axis w, w 60 degrees from z) spun 150
/// degrees about z, as public brep-bench's `swept/cone-spun-about-a-line-through-it` builds it,
/// and ten times larger. Its volume is that case's, from two other kernels that agree to 2e-9.
#[test]
fn a_cone_spun_about_a_line_through_it_has_a_record() {
    all_fixes();
    for s in [1.0, 10.0] {
        let (s30, c30) = 30f64.to_radians().sin_cos();
        let (w, u) = ([c30, 0.0, s30], [-s30, 0.0, c30]);
        let (tip, base) = (2.0 * s, 5.0 * s);
        let rb = 7.0 * s * 25f64.to_radians().tan();
        let big = base.hypot(rb);
        let at = |along: f64, out: f64| [w[0] * along + u[0] * out, 0.0, w[2] * along + u[2] * out];
        let (a, rim_up, rim_down) = (at(-tip, 0.0), at(base, rb), at(base, -rb));
        // where the side from the point to `q` crosses the z axis
        let cross = |q: P| [0.0, 0.0, a[2] - a[0] * (q[2] - a[2]) / (q[0] - a[0])];
        let (top, bottom) = (cross(rim_up), cross(rim_down));
        let arc = |axis: P, reference: P, start: f64, end: f64| Curve::Arc {
            center: O,
            axis,
            reference,
            radius: big,
            start,
            end,
        };
        // the cone filled out to the ball through its rim
        let start = revolve(
            &[
                line(a, rim_up),
                arc([0.0, 1.0, 0.0], u, base.atan2(rb), FRAC_PI_2),
                line(at(big, 0.0), a),
            ],
            O,
            w.map(|x| -x),
            TAU,
            true,
        )
        .unwrap();
        let about_z = |section: &[Curve]| {
            revolve(section, O, [0.0, 0.0, 1.0], 150f64.to_radians(), true).unwrap()
        };
        let angle = |q: P| q[2].atan2(q[0]);
        let ahead = about_z(&[
            line(bottom, rim_down),
            arc(
                [0.0, -1.0, 0.0],
                [1.0, 0.0, 0.0],
                angle(rim_down),
                angle(rim_up),
            ),
            line(rim_up, top),
            line(top, bottom),
        ]);
        let m = [-a[0], 0.0, a[2]];
        let behind = turned(
            &about_z(&[line(m, top), line(top, bottom), line(bottom, m)]),
            180.0,
        );
        let end = turned(&start, 150.0);
        let far = 2.0 * big;
        let less_quarter = |y: f64| {
            let quarter = make_box([0.0, y, -far], [far, far, 2.0 * far]).unwrap();
            op(&start, &quarter, BooleanOp::Subtract)
        };
        let join = |a: &Body, b: &Body| op(a, b, BooleanOp::Union);
        let ahead = join(
            &join(&ahead, &less_quarter(0.0)),
            &turned(&less_quarter(-far), 150.0),
        );
        let spun = join(&join(&join(&behind, &start), &end), &ahead);
        has_a_record(&format!("size {s}"), &spun, 288.495056967 * s * s * s, 1e-8);
    }
}
