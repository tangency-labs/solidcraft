//! The round on the inside edge along the start wall of a shelled, revolved ring.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath as _;
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// The volume of the one body, which is valid.
fn volume(s: &mut Session) -> f64 {
    let check = solidcraft_kernel::validity(&s.world_state().unwrap().body("Ring").unwrap().body);
    assert!(check.ok(), "{check:?}");
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1);
    m["total"]["volume_mm3"].as_f64().unwrap()
}

/// A ring from radius 20 to 40, 10 high, turned `angle` degrees and shelled 1 mm from below, with
/// the inside edge along its end wall rounded 1 mm. The ring is its own mirror image, so this is
/// also the volume with the edge along the start wall rounded instead.
fn mirror_image(angle: f64) -> f64 {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [40, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"angle": format!("{angle} deg"), "axis": "Z", "body_name": "Ring"}));
    let (sin, cos) = (0.5 * angle).to_radians().det_sin_cos();
    run(&mut s, "solid.shell", json!({"faces": [[30.0 * cos, 30.0 * sin, -10]], "thickness": 1}));
    let (sin, cos) = angle.to_radians().det_sin_cos();
    run(&mut s, "solid.fillet", json!({"edges": [[30.0 * cos + sin, 30.0 * sin - cos, -1]], "radius": 1}));
    volume(&mut s)
}

fn open(file: &str) -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    (s, said)
}

/// `shelled-ring-start-wall-round-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI: the
/// ring turned 120 degrees, whose start-wall round 0.72.0 builds. It rebuilds as it was saved.
#[test]
fn a_start_wall_round_saved_by_0_72_0_rebuilds_as_saved() {
    let (got, want) = std::thread::scope(|sc| {
        let h = sc.spawn(|| mirror_image(120.0));
        let (mut s, said) = open("shelled-ring-start-wall-round-0.72.0.sc");
        assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
        (volume(&mut s), h.join().unwrap())
    });
    assert!((got - want).abs() < 1e-3, "{got}, its mirror image {want}");
}

/// `shelled-ring-start-wall-round-refused-0.72.0.sc` is that design turned 90 degrees instead, by
/// the same CLI, which then refused the round (tangency-labs/solidcraft#36044) and saved the ring
/// without it. The round builds now (#41032): opening shows the ring rounded, at the volume of its
/// mirror image, naming the round that builds now; Undo shows it as it was saved, and Redo rounded.
///
/// The ring without the round: a quarter of `pi (40^2 - 20^2) 10`, less the room inside. That is 9
/// high, from radius 21 to 39 and 1 mm off both end walls: with `F(r)` the area of the quarter
/// disc of radius `r` where `x > 1` and `y > 1`, its area is `F(39) - F(21)`.
#[test]
fn a_start_wall_round_refused_by_0_72_0_builds_when_opened() {
    let (mut s, said) = open("shelled-ring-start-wall-round-refused-0.72.0.sc");
    let (got, want) = (volume(&mut s), mirror_image(90.0));
    assert!((got - want).abs() < 1e-3, "rebuilt: {got}, its mirror image {want}");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Ring");
    // the integral of `sqrt(r^2 - x^2) - 1` over `1 < x < sqrt(r^2 - 1)`
    let f = |r: f64| {
        let b = (r * r - 1.0).sqrt();
        let half = |x: f64| 0.5 * (x * (r * r - x * x).sqrt() + r * r * (x / r).det_asin());
        half(b) - half(1.0) - (b - 1.0)
    };
    let sharp = std::f64::consts::PI * 1200.0 * 10.0 / 4.0 - 9.0 * (f(39.0) - f(21.0));
    let got = volume(&mut s);
    assert!((got - sharp).abs() < 1e-3, "as saved after Undo: {got} for {sharp}");
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "the round builds now");
    let (got, want) = (volume(&mut s), mirror_image(90.0));
    assert!((got - want).abs() < 1e-3, "{got}, its mirror image {want}");
}
