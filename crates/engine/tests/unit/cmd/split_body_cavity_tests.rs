//! Split Body on a body with a closed cavity the cut passes by (tangency-labs/solidcraft#40732).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// The volumes of the bodies whose name starts with `Two`, ascending, each a valid solid.
fn volumes(s: &Session) -> Vec<f64> {
    let state = s.world_state().unwrap();
    let mut v = Vec::new();
    for b in state.bodies.iter().filter(|b| b.name.starts_with("Two")) {
        let check = solidcraft_kernel::validity(&b.body);
        assert!(check.ok(), "{}: {check:?}", b.name);
        v.push(solidcraft_kernel::measure(&b.body).unwrap().volume);
    }
    v.sort_by(f64::total_cmp);
    v
}

fn same(got: &[f64], want: &[f64]) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-8 * b)
}

const PI: f64 = std::f64::consts::PI;
/// The core a tool of radius 2 cuts out of a block 10 high.
const CORE: f64 = 40.0 * PI;

/// A block of 20 x 10 x 10 with a cavity at one end, split at the other: two bodies, with the
/// cavity in the one round it. By a circle, a line that is not extended and the round face of
/// another body, with a ball and with a box for the cavity.
#[test]
fn a_cavity_beside_the_cut_stays_in_its_piece() {
    let ball = 32.0 / 3.0 * PI;
    let cases =
        [("ball", ball, "ring"), ("ball", ball, "line"), ("ball", ball, "pin"), ("box", 27.0, "ring"), ("box", 27.0, "line"), ("box", 27.0, "pin")];
    crate::run_parallel(cases.len(), |i| {
        let (cavity, hollow, tool) = cases[i];
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Two"}));
        if cavity == "ball" {
            run(&mut s, "solid.sphere", json!({"center": [4, 5, 5], "radius": 2, "operation": "cut", "targets": ["Two"]}));
        } else {
            let p = json!({"length": 3, "width": 3, "height": 3, "corner": [3, 3, 3], "operation": "cut", "targets": ["Two"]});
            run(&mut s, "solid.box", p);
        }
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.circle.center", json!({"center": [15, 5], "radius": 2, "id": "ring"}));
        run(&mut s, "sketch.line", json!({"points": [[12, -5], [12, 15]], "ids": ["line"]}));
        run(&mut s, "sketch.finish", json!({}));
        if tool == "pin" {
            run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 30, "base": [15, 5, -10], "body_name": "Pin"}));
            run(&mut s, "solid.split_body", json!({"body": "Two", "tool": {"body": "Pin", "point": [17, 5, 15]}}));
        } else {
            run(&mut s, "solid.split_body", json!({"body": "Two", "sketch": sk, "curves": [tool], "extend": false}));
        }
        let off = if tool == "line" { 800.0 } else { CORE };
        let (got, want) = (volumes(&s), [off, 2000.0 - hollow - off]);
        assert!(same(&got, &want), "{cavity}, {tool}: {got:?} for {want:?}");
    });
}

/// A ball loose in the cavity comes out once, with the piece the cavity is in.
#[test]
fn a_solid_in_the_cavity_comes_out_once() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Two"}));
    run(&mut s, "solid.sphere", json!({"center": [4, 5, 5], "radius": 3, "operation": "cut", "targets": ["Two"]}));
    run(&mut s, "solid.sphere", json!({"center": [4, 5, 5], "radius": 1, "operation": "join", "targets": ["Two"]}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [15, 5], "radius": 2, "id": "ring"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "Two", "sketch": sk, "curves": ["ring"]}));
    let (got, want) = (volumes(&s), [4.0 / 3.0 * PI, CORE, 2000.0 - 36.0 * PI - CORE]);
    assert!(same(&got, &want), "{got:?} for {want:?}");
}

/// A block apart from the hollow one that is cut comes out once.
#[test]
fn a_block_apart_comes_out_once_beside_a_cavity() {
    let tools = ["ring", "line"];
    crate::run_parallel(tools.len(), |i| {
        let tool = tools[i];
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Two"}));
        run(&mut s, "solid.sphere", json!({"center": [4, 5, 5], "radius": 2, "operation": "cut", "targets": ["Two"]}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 10, "height": 10, "corner": [0, 30, 0], "operation": "join", "targets": ["Two"]}));
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.circle.center", json!({"center": [13, 5], "radius": 2, "id": "ring"}));
        run(&mut s, "sketch.line", json!({"points": [[12, -5], [12, 15]], "ids": ["line"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.split_body", json!({"body": "Two", "sketch": sk, "curves": [tool], "extend": false}));
        let off = if tool == "line" { 800.0 } else { CORE };
        let mut want = [off, 500.0, 2000.0 - 32.0 / 3.0 * PI - off];
        want.sort_by(f64::total_cmp);
        let got = volumes(&s);
        assert!(same(&got, &want), "{tool}: {got:?} for {want:?}");
    });
}

/// A cut through one cavity that misses the ball loose in it, with a second cavity beside the cut:
/// the ball comes out once. The line x = 2 cuts 2 off the block, with a cap 1 high of the first
/// cavity's ball of radius 3; the loose ball is at x > 3.
#[test]
fn a_ball_loose_in_a_cut_cavity_comes_out_once_beside_another() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Two"}));
    run(&mut s, "solid.sphere", json!({"center": [4, 5, 5], "radius": 3, "operation": "cut", "targets": ["Two"]}));
    run(&mut s, "solid.sphere", json!({"center": [4, 5, 5], "radius": 1, "operation": "join", "targets": ["Two"]}));
    run(&mut s, "solid.sphere", json!({"center": [15, 5, 5], "radius": 2, "operation": "cut", "targets": ["Two"]}));
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points": [[2, -5], [2, 15]], "ids": ["line"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "Two", "sketch": sk, "curves": ["line"], "extend": false}));
    // a cap h high of a ball of radius r: pi h^2 (3r - h) / 3
    let cap = 8.0 / 3.0 * PI;
    let (got, want) = (volumes(&s), [4.0 / 3.0 * PI, 200.0 - cap, 1800.0 - (36.0 * PI - cap) - 32.0 / 3.0 * PI]);
    assert!(same(&got, &want), "{got:?} for {want:?}");
}

/// `split-beside-a-cavity-refused-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI: a ball
/// of radius 2 half sunk in the top of a block of 20 x 10 x 10, the block split by a circle, then
/// made 14 high, which closes the dent to a cavity and had the split refused. It opens split, the
/// note naming the step that builds now, and Undo shows it as it was saved.
#[test]
fn a_split_refused_by_0_72_0_builds_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-beside-a-cavity-refused-0.72.0.sc");
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    let (block, core) = (2800.0 - 32.0 / 3.0 * PI, 56.0 * PI);
    crate::tests::rebuilt_then_undone(&mut s, &said, "Two");
    let got = volumes(&s);
    assert!(same(&got, &[block]), "as saved: {got:?} for {block}");
    run(&mut s, "edit.redo", json!({}));
    let got = volumes(&s);
    assert!(same(&got, &[core, block - core]), "rebuilt: {got:?} for {core} and {}", block - core);
}
