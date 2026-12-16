//! A new joint given no angle keeps the part's turn about the joint's axis: two faces that
//! already meet stay as they are instead of the part spinning a half turn about their normal.

use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use super::tests::{occ, place, run};
use crate::Session;

/// A grounded panel 80 x 30 x 3 at z 3 and a hinge plate of the same size under it, each with a
/// hole off its middle at x = 20: the two faces that meet at z = 3 have opposite normals.
fn panel_and_hinge() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Panel"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 30, "height": 3, "corner": [0, 0, 3]}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 6], "diameter": 5.5}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Hinge"}));
    run(&mut s, "solid.box", json!({"length": 80, "width": 30, "height": 3, "corner": [0, 0, 0]}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 3], "diameter": 5.5}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let panel = occ(&s, "Panel");
    run(&mut s, "occurrence.ground", json!({"occurrence": panel, "grounded": true}));
    s
}

fn stays(s: &Session) -> bool {
    [Vec3::new(20.0, 15.0, 0.0), Vec3::new(80.0, 0.0, 3.0)].iter().all(|p| place(s, "Hinge", *p).dist(*p) < 1e-6)
}

#[test]
fn joining_two_faces_that_already_meet_leaves_the_part_where_it_is() {
    // Each face's frame takes an x of its own; with opposite normals those x are opposite, and
    // the joint used to spin the hinge a half turn about the normal, its hole to x = 60.
    for kind in ["rigid", "slider", "planar"] {
        let mut s = panel_and_hinge();
        let r = run(
            &mut s,
            "joint.create",
            json!({"type": kind, "a": {"occurrence": "Panel", "face": [30, 25, 3]}, "b": {"occurrence": "Hinge", "face": [30, 25, 3]}, "name": "J"}),
        );
        assert!(stays(&s), "{kind}: the hinge moved to {:?}: {r}", place(&s, "Hinge", Vec3::new(20.0, 15.0, 0.0)));
        // Its value still moves it along the joint's axis (the faces' normal), without a turn.
        if kind == "slider" {
            run(&mut s, "joint.drive", json!({"joint": "J", "value": 5}));
            let p = place(&s, "Hinge", Vec3::new(20.0, 15.0, 0.0));
            assert!(p.dist(Vec3::new(20.0, 15.0, -5.0)) < 1e-6, "{p:?}");
        }
    }
    // An angle given is kept as given.
    let mut s = panel_and_hinge();
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "a": {"occurrence": "Panel", "face": [30, 25, 3]}, "b": {"occurrence": "Hinge", "face": [30, 25, 3]}, "angle": 0}),
    );
    assert!(!stays(&s));
    let j = s.doc.assembly.joints.last().map(|j| j.angle);
    assert_eq!(j, Some(0.0));
}

#[test]
fn an_angle_typed_as_an_expression_is_not_replaced_by_the_kept_turn() {
    // `turn` is 0 deg: the hinge takes the half turn the angle says, not the one that would
    // leave it where it is, and follows the parameter when it changes.
    let mut s = panel_and_hinge();
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "0 deg"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "a": {"occurrence": "Panel", "face": [30, 25, 3]}, "b": {"occurrence": "Hinge", "face": [30, 25, 3]}, "angle": "turn", "name": "J"}),
    );
    assert!(!stays(&s));
    let j = s.doc.assembly.joints.last().map(|j| (j.angle, j.exprs.angle.clone()));
    assert_eq!(j, Some((0.0, Some("turn".to_string()))));
    run(&mut s, "parameters.change", json!({"name": "turn", "expression": "180 deg"}));
    assert!(stays(&s), "{:?}", place(&s, "Hinge", Vec3::new(20.0, 15.0, 0.0)));
    assert!(s.doc.assembly.joints.last().is_some_and(|j| j.exprs.angle.as_deref() == Some("turn")));
}

/// Probe for #33792: which features a joint drive evaluates again, with modelled threads before
/// and after the joints.
#[test]
#[ignore = "probe"]
fn probe_33792_drive_with_threads() {
    let n: usize = std::env::var("PROBE_N").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
    let modeled = std::env::var("PROBE_MODELED").map_or(true, |v| v == "1");
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 40.0 * n as f64, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "BaseBlock"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let thread = |s: &mut Session, body: &str, x: f64, y: f64| {
        run(s, "solid.thread", json!({"faces": [{"body": body, "point": [x + 4.0, y, 15]}], "designation": "M8", "modeled": modeled}));
    };
    for i in 0..n {
        let x = 40.0 * i as f64;
        run(&mut s, "component.create", json!({"name": format!("Arm{i}")}));
        run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 10, "base": [x, 0, 10], "body_name": format!("Pin{i}")}));
        thread(&mut s, &format!("Pin{i}"), x, 0.0);
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(
            &mut s,
            "joint.create",
            json!({"type": "revolute", "name": format!("J{i}"), "a": {"occurrence": "Base", "point": [x, 0, 10], "z": [0, 0, 1]}, "b": {"occurrence": format!("Arm{i}"), "point": [x, 0, 10], "z": [0, 0, 1]}}),
        );
        // A thread made after the joint, in the same part.
        run(&mut s, "component.activate", json!({"component": format!("Arm{i}")}));
        run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 10, "base": [x, 20, 10], "body_name": format!("Late{i}")}));
        thread(&mut s, &format!("Late{i}"), x, 20.0);
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    for step in 0..4 {
        let before: Vec<_> = s.model.results.iter().map(|r| (r.id, std::sync::Arc::as_ptr(&r.state))).collect();
        let t = std::time::Instant::now();
        run(&mut s, "joint.drive", json!({"joint": "J0", "value": 10.0 * (step + 1) as f64}));
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let reran: Vec<String> = s
            .model
            .results
            .iter()
            .zip(&before)
            .filter(|(r, (id, p))| r.id != *id || std::sync::Arc::as_ptr(&r.state) != *p)
            .map(|(r, _)| s.doc.feature(r.id).map(|f| format!("{}:{}", f.name, f.component)).unwrap_or_default())
            .collect();
        eprintln!("PROBE step {step}: {ms:.0} ms, last_recomputed {}, restored {}, features {}, state changed for {}: {:?}", s.model.last_recomputed, s.model.last_restored, s.model.results.len(), reran.len(), reran);
    }
}
