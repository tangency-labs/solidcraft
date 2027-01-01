//! A round at the foot of a post on a disc's narrow ledge, in designs saved by SolidCraft 0.75.0
//! (#43150).

use super::*;
use cad_geom::det;
use std::f64::consts::PI;

/// The one body's volume, with no step failed.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: f64) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["closed"] == true, "{when}: {m}");
    let got = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, want) < 1e-9, "{when}: {got} against {want}");
}

fn open(name: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/{name}-0.75.0.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The disc of radius 13 and 5 high, its top rim rounded 3, with the post of radius 7 standing 4.5
/// over it and its foot rounded `r`, wider than the flat of 3 the rim's round leaves. By hand, in the
/// plane through the axis: the rim's round takes the corner's square less its quarter circle, `9 (1 -
/// pi / 4)`, whose centroid lies `2 * 3 / (12 - 3 pi)` out from the round's centre, 10 from the axis.
/// With x from the post's wall and z from the flat, the ball's centre (r, c) is `r + 3` from the rim
/// round's centre (3, -3), so `c = sqrt((r + 3)^2 - (r - 3)^2) - 3`. The fill between the wall, the
/// flat, the rim's round and the ball has its area and its moment about the wall by Green's theorem
/// (the integrals of x dz and x^2 dz / 2 along the two arcs). Each is turned about the axis (Pappus).
fn rounded_rim(r: f64) -> f64 {
    let (a, r1, post) = (3.0, 3.0, 7.0);
    let rim = 2.0 * PI * (13.0 - r1 + 2.0 * r1 / (12.0 - 3.0 * PI)) * r1 * r1 * (1.0 - PI / 4.0);
    let x_dz = |cx: f64, rad: f64, t: f64| rad * (cx * det::sin(t) + rad * (t / 2.0 + det::sin(2.0 * t) / 4.0));
    let x2_dz = |cx: f64, rad: f64, t: f64| {
        let s = det::sin(t);
        rad * (cx * cx * s + 2.0 * cx * rad * (t / 2.0 + det::sin(2.0 * t) / 4.0) + rad * rad * (s - s * s * s / 3.0))
    };
    let c = ((r + r1) * (r + r1) - (r - a) * (r - a)).sqrt() - r1;
    // the contact on the rim's round at t1 about its centre, on the ball half a turn on
    let t1 = det::atan2(c + r1, r - a);
    let s0 = t1 - PI;
    let area = x_dz(a, r1, t1) - x_dz(a, r1, PI / 2.0) + x_dz(r, r, -PI) - x_dz(r, r, s0);
    let moment = 0.5 * (x2_dz(a, r1, t1) - x2_dz(a, r1, PI / 2.0) + x2_dz(r, r, -PI) - x2_dz(r, r, s0));
    PI * 169.0 * 5.0 + PI * 49.0 * 4.5 - rim + 2.0 * PI * (post * area + moment)
}

/// The disc of radius 12 and 9 high with the post of radius 8.5 standing 4 over it, its foot rounded
/// `r` on the disc's sharp rim, 3.5 from the wall. The ball's centre (r, z) is r from the rim: `z =
/// sqrt(r^2 - (r - 3.5)^2)`. Under it the fill is `z - sqrt(r^2 - (x - r)^2)` high at x from the
/// wall, from 0 to 3.5; its area and its moment about the wall are integrated in closed form, and
/// turned about the axis (Pappus).
fn on_sharp_rim(r: f64) -> f64 {
    let (w, post) = (3.5, 8.5);
    let z = (r * r - (r - w) * (r - w)).sqrt();
    let under = 0.5 * ((w - r) * z + r * r * det::asin((w - r) / r)) + 0.25 * PI * r * r;
    let area = w * z - under;
    let moment = 0.5 * w * w * z - r * under + z * z * z / 3.0;
    PI * 144.0 * 9.0 + PI * post * post * 4.0 + 2.0 * PI * (post * area + moment)
}

/// `post-foot-round-rounded-rim-0.75.0.sc`, saved by SolidCraft 0.75.0 (`solidcraft-cli run
/// --save`): a post's foot rounded `foot` = 4.6 on a disc whose rim is rounded 3. The ball rests on
/// the rim's round and touches the post below its top, which it reaches at 4.6875. 0.76.0 refused
/// the round: beside the flat alone the ball would touch the post a hair above its top.
///
/// The design opens as saved and builds again the same, with nothing said; at 4.68 it follows.
#[test]
fn a_post_s_foot_round_on_a_rounded_rim_0_75_0_builds_again() {
    let mut s = open("post-foot-round-rounded-rim");
    holds(&mut s, "shown as saved", rounded_rim(4.6));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty() && !s.is_dirty(), "{said}");
    holds(&mut s, "built again", rounded_rim(4.6));
    run(&mut s, "parameters.change", json!({"name": "foot", "expression": "4.68 mm"}));
    holds(&mut s, "at 4.68 mm", rounded_rim(4.68));
}

/// `post-foot-round-reduced-0.75.0.sc`, saved by SolidCraft 0.75.0: a plain post's foot rounded
/// `foot` = 4.3 with `fit: "reduce"`, which 0.75.0 reduced to 4.035. On the rim the ball touches the
/// post below its top up to `(3.5^2 + 4^2) / 7` = 4.0357.
///
/// The design opens as saved and keeps that radius. Asked for 4.8 the round is reduced to 4.035
/// again; 0.76.0 reduced it to 3.5, where the ball reaches the rim.
#[test]
fn a_post_s_foot_round_reduced_by_0_75_0_is_reduced_as_far_again() {
    let mut s = open("post-foot-round-reduced");
    holds(&mut s, "shown as saved", on_sharp_rim(4.035));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    holds(&mut s, "built again", on_sharp_rim(4.035));
    run(&mut s, "parameters.change", json!({"name": "foot", "expression": "4.8 mm"}));
    holds(&mut s, "asked for 4.8 mm", on_sharp_rim(4.035));
    let warned: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
    assert!(warned.iter().any(|w| w.contains("reduced to 4.035 mm")), "{warned:?}");
}
