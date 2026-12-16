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

/// Probe for #33792: which features a joint drive evaluates again, by variant.
#[test]
#[ignore = "probe"]
fn probe_33792_drive_with_threads() {
    use std::sync::Arc;
    let n: usize = std::env::var("PROBE_N").ok().and_then(|v| v.parse().ok()).unwrap_or(4);
    // (label, captured position, hole instead of shaft, thread before joints, thread after joints, modelled)
    let variants: [(&str, bool, bool, bool, bool, bool); 10] = [
        ("shaft before  modelled", false, false, true, false, true),
        ("shaft after   modelled", false, false, false, true, true),
        ("shaft both    modelled", false, false, true, true, true),
        ("hole  both    modelled", false, true, true, true, true),
        ("shaft both    cosmetic", false, false, true, true, false),
        ("CAP shaft before modelled", true, false, true, false, true),
        ("CAP shaft after  modelled", true, false, false, true, true),
        ("CAP shaft both   modelled", true, false, true, true, true),
        ("CAP hole both    modelled", true, true, true, true, true),
        ("CAP shaft both   cosmetic", true, false, true, true, false),
    ];
    for (label, cap, hole, before, after, modeled) in variants {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
        run(&mut s, "solid.box", json!({"length": 40.0 * n as f64, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "BaseBlock"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let part = |s: &mut Session, tag: &str, x: f64, y: f64| {
            if hole {
                run(s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x - 10.0, y - 10.0, 10], "body_name": format!("P{tag}")}));
                let r = s.execute("solid.hole", &json!({"position": [x, y, 20], "diameter": 6.8, "depth": 8, "thread": "M8", "modeled": modeled}));
                if let Err(e) = r {
                    eprintln!("PROBE hole failed {e}");
                }
            } else {
                run(s, "solid.cylinder", json!({"radius": 4, "height": 10, "base": [x, y, 10], "body_name": format!("P{tag}")}));
                let r = s.execute("solid.thread", &json!({"faces": [{"body": format!("P{tag}"), "point": [x + 4.0, y, 15]}], "designation": "M8", "modeled": modeled}));
                if let Err(e) = r {
                    eprintln!("PROBE thread failed {e}");
                }
            }
        };
        for i in 0..n {
            let x = 40.0 * i as f64;
            run(&mut s, "component.create", json!({"name": format!("Arm{i}")}));
            if before {
                part(&mut s, &format!("{i}a"), x, 0.0);
            } else {
                run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 4, "corner": [x - 5.0, -30, 10], "body_name": format!("Stub{i}")}));
            }
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(
                &mut s,
                "joint.create",
                json!({"type": "revolute", "flip": true, "name": format!("J{i}"), "a": {"occurrence": "Base", "point": [x, 0, 10], "z": [0, 0, 1]}, "b": {"occurrence": format!("Arm{i}"), "point": [x, 0, 10], "z": [0, 0, 1]}}),
            );
        }
        if cap {
            let r = s.execute("joint.drive", &json!({"joint": "J0", "value": 5}));
            let c = s.execute("component.capture_position", &json!({}));
            eprintln!("PROBE {label}: capture {:?} {:?}", r.is_ok(), c.map(|_| ()).map_err(|e| e.to_string()));
        }
        if after {
            for i in 0..n {
                let x = 40.0 * i as f64;
                run(&mut s, "component.activate", json!({"component": format!("Arm{i}")}));
                part(&mut s, &format!("{i}b"), x, 20.0);
                run(&mut s, "component.activate", json!({"component": "root"}));
            }
        }
        let errs = s.model.results.iter().filter(|r| r.error.is_some()).count();
        for step in 0..3 {
            let before_ptrs: Vec<_> = s.model.results.iter().map(|r| (r.id, Arc::as_ptr(&r.state))).collect();
            let t = std::time::Instant::now();
            let r = s.execute("joint.drive", &json!({"joint": "J1", "value": 10.0 * (step + 1) as f64}));
            let ms = t.elapsed().as_secs_f64() * 1e3;
            let (mut reran, mut reran_ms, mut threads) = (0, 0.0, 0);
            for (r, (id, p)) in s.model.results.iter().zip(&before_ptrs) {
                if r.id != *id || Arc::as_ptr(&r.state) != *p {
                    reran += 1;
                    reran_ms += r.ms;
                    if s.doc.feature(r.id).is_some_and(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Thread { .. } | solidcraft_doc::FeatureKind::Hole { .. })) {
                        threads += 1;
                    }
                }
            }
            eprintln!(
                "PROBE {label} step {step}: ok={} total {ms:.0} ms, features {} errs {errs}, states changed {reran} (thread/hole {threads}, their ms {reran_ms:.0}), last_recomputed {}, last_restored {}, evals {}",
                r.is_ok(),
                s.model.results.len(),
                s.model.last_recomputed,
                s.model.last_restored,
                s.evaluation_count()
            );
        }
    }
}
