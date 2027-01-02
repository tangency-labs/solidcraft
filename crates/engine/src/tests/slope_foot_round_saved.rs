//! Rounds at a foot beside a sharp edge, in designs saved by SolidCraft 0.75.0 and 0.76.0 (#43614).

use super::*;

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
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/{name}.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// `slope-foot-round-0.75.0.sc`, saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`): the foot
/// of a plate's 45 degree slope on a bar with a round top, rounded `foot` = 1 mm; the slope thins out
/// where the plate's top meets the bar. 0.76.0 refused the round. The part has 6883.896415 mm3 before
/// it, and the round adds 3.214723 at 1 mm and 4.619384 at 1.2 mm: integrated by hand over the space
/// between the bar, the slope and the ball, as told at solidcore-ops'
/// `a_foot_round_on_a_slope_that_thins_out_stays_on_the_slope`.
///
/// The design opens as saved and builds again the same, with nothing said; at 1.2 mm it follows.
#[test]
fn a_slope_s_foot_round_saved_by_0_75_0_builds_again() {
    let before = 6_883.896_415_329;
    let mut s = open("slope-foot-round-0.75.0");
    holds(&mut s, "shown as saved", before + 3.214_722_88);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty() && !s.is_dirty(), "{said}");
    holds(&mut s, "built again", before + 3.214_722_88);
    run(&mut s, "parameters.change", json!({"name": "foot", "expression": "1.2 mm"}));
    holds(&mut s, "at 1.2 mm", before + 4.619_384_28);
}

/// `ledge-corner-foot-round-0.76.0.sc`, saved by SolidCraft 0.76.0: a tower 30 square, its corner
/// rounded 2, on a plate 4 wider, its corner rounded 6 (#41649). The tower's foot is rounded `foot` =
/// 4.5 mm, wider than the ledge, and rolls on the plate's sharp rim; 0.75.0 refused it. That rim runs
/// on beside the foot, so the round stays as 0.76.0 built it.
///
/// By hand: the ball touches the wall and the rim, `w` = 4 from it, so its centre stands `z =
/// sqrt(r^2 - (r - w)^2)` over the ledge. The fill under it has its area and its moment about the wall
/// in closed form, 28 long on each side and turned a quarter about the corner's axis (Pappus).
#[test]
fn a_foot_round_on_a_ledge_s_rim_saved_by_0_76_0_stays() {
    use cad_geom::det;
    use std::f64::consts::PI;
    let part = |r: f64| {
        let (w, corner) = (4.0, 2.0);
        let z = (r * r - (r - w) * (r - w)).sqrt();
        let under = 0.5 * ((w - r) * z + r * r * det::asin((w - r) / r)) + 0.25 * PI * r * r;
        let area = w * z - under;
        let moment = 0.5 * w * w * z - r * under + z * z * z / 3.0;
        let plate = (34.0 * 34.0 - 36.0 * (1.0 - PI / 4.0)) * 10.0;
        let tower = (30.0 * 30.0 - 4.0 * (1.0 - PI / 4.0)) * 20.0;
        plate + tower + 2.0 * 28.0 * area + 0.5 * PI * (corner * area + moment)
    };
    let mut s = open("ledge-corner-foot-round-0.76.0");
    holds(&mut s, "shown as saved", part(4.5));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty() && !s.is_dirty(), "{said}");
    holds(&mut s, "built again", part(4.5));
    run(&mut s, "parameters.change", json!({"name": "foot", "expression": "4.1 mm"}));
    holds(&mut s, "at 4.1 mm", part(4.1));
}
