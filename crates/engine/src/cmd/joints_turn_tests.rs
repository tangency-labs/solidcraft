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
    // (label, face joints, reopened from a file, chain (a foot joint under each arm), contact sets, capture)
    let variants: [(&str, bool, bool, bool, bool, bool); 2] = [
        ("points contact", false, false, false, true, false),
        ("faces chain contact CAP reopened", true, true, true, true, true),
    ];

    for (label, faces, reopen, chain, contact, cap, cosmetic) in variants.into_iter().flat_map(|v| [(v.0, v.1, v.2, v.3, v.4, v.5, false), (v.0, v.1, v.2, v.3, v.4, v.5, true)]) {
        eprintln!("PROBE === {label} cosmetic={cosmetic}");
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
        run(&mut s, "solid.box", json!({"length": 40.0 * n as f64, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "BaseBlock"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let thread = |s: &mut Session, tag: &str, x: f64, y: f64, z: f64| {
            run(s, "solid.cylinder", json!({"radius": 4, "height": 10, "base": [x, y, z], "body_name": format!("P{tag}")}));
            let r = s.execute("solid.thread", &json!({"faces": [{"body": format!("P{tag}"), "point": [x + 4.0, y, z + 5.0]}], "designation": "M8", "modeled": !cosmetic}));
            if let Err(e) = r {
                eprintln!("PROBE thread failed {e}");
            }
        };
        for i in 0..n {
            let x = 40.0 * i as f64;
            run(&mut s, "component.create", json!({"name": format!("Arm{i}")}));
            thread(&mut s, &format!("{i}a"), x, 0.0, 10.0);
            thread(&mut s, &format!("{i}c"), x, 20.0, 10.0);
            run(&mut s, "component.activate", json!({"component": "root"}));
            let (a, b) = if faces {
                (json!({"occurrence": "Base", "face": [x, 0, 10]}), json!({"occurrence": format!("Arm{i}"), "face": [x, 0, 10]}))
            } else {
                (json!({"occurrence": "Base", "point": [x, 0, 10], "z": [0, 0, 1]}), json!({"occurrence": format!("Arm{i}"), "point": [x, 0, 10], "z": [0, 0, 1]}))
            };
            let r = s.execute("joint.create", &json!({"type": "revolute", "flip": !faces, "name": format!("J{i}"), "a": a, "b": b}));
            if let Err(e) = r {
                eprintln!("PROBE joint failed {e}");
            }
            if chain {
                run(&mut s, "component.create", json!({"name": format!("Foot{i}")}));
                thread(&mut s, &format!("{i}f"), x, 0.0, 20.0);
                run(&mut s, "component.activate", json!({"component": "root"}));
                let r = s.execute(
                    "joint.create",
                    &json!({"type": "revolute", "flip": true, "name": format!("K{i}"), "a": {"occurrence": format!("Arm{i}"), "point": [x, 0, 20], "z": [0, 1, 0]}, "b": {"occurrence": format!("Foot{i}"), "point": [x, 0, 20], "z": [0, 1, 0]}}),
                );
                if let Err(e) = r {
                    eprintln!("PROBE chain joint failed {e}");
                }
            }
        }
        if contact {
            let r = s.execute("contact.enable_all", &json!({}));
            eprintln!("PROBE {label}: contact {:?}", r.map(|_| ()).map_err(|e| e.to_string()));
        }
        if cap {
            let r = s.execute("joint.drive", &json!({"joint": "J0", "value": 5}));
            let c = s.execute("component.capture_position", &json!({}));
            eprintln!("PROBE {label}: capture {:?} {:?}", r.is_ok(), c.map(|_| ()).map_err(|e| e.to_string()));
        }
        if reopen {
            let dir = std::env::temp_dir().join(format!("probe33792-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("d.sc");
            run(&mut s, "file.save_as", json!({"path": path.to_string_lossy()}));
            s = Session::default();
            run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
        }
        let errs = s.model.results.iter().filter(|r| r.error.is_some()).count();
        let joints: Vec<String> = s.doc.assembly.joints.iter().map(|j| j.name.clone()).collect();
        for step in 0..3 {
            for joint in if chain { vec!["J1", "K0"] } else { vec!["J1"] } {
                let before_ptrs: Vec<_> = s.model.results.iter().map(|r| (r.id, Arc::as_ptr(&r.state))).collect();
                let tj = std::time::Instant::now();
                let _ = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
                let solve_ms = tj.elapsed().as_secs_f64() * 1e3;
                let t = std::time::Instant::now();
                let r = s.execute("joint.drive", &json!({"joint": joint, "value": 10.0 * (step + 1) as f64}));
                let ms = t.elapsed().as_secs_f64() * 1e3;
                let (mut reran, mut reran_ms, mut threads) = (0, 0.0, 0);
                for (r, (id, p)) in s.model.results.iter().zip(&before_ptrs) {
                    if r.id != *id || Arc::as_ptr(&r.state) != *p {
                        reran += 1;
                        reran_ms += r.ms;
                        if s.doc.feature(r.id).is_some_and(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Thread { .. })) {
                            threads += 1;
                        }
                    }
                }
                eprintln!(
                    "PROBE {label} {joint} step {step}: ok={} total {ms:.0} ms (a bare joints::solve {solve_ms:.0} ms), features {} errs {errs} joints {}, states changed {reran} (threads {threads}, ms {reran_ms:.0}), recomputed {}, restored {}, evals {}",
                    r.as_ref().map(|_| true).unwrap_or_else(|e| {
                        eprintln!("PROBE drive error {e}");
                        false
                    }),
                    s.model.results.len(),
                    joints.len(),
                    s.model.last_recomputed,
                    s.model.last_restored,
                    s.evaluation_count()
                );
            }
        }
    }
}

/// Probe for #33792: features authored in the root part on bodies of other parts.
#[test]
#[ignore = "probe"]
fn probe_33792_root_features() {
    use std::sync::Arc;
    for mid in ["none", "cyl_join", "cyl_cut", "fillet", "box_new", "chamfer", "cyl_new_cut_all"] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
        run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "body_name": "BaseBox"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": "Arm"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 10], "body_name": "ArmBox"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": "Fix"}));
        for i in 0..6 {
            run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 10, "base": [200.0 + 30.0 * i as f64, 0, 0], "body_name": format!("S{i}")}));
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(
            &mut s,
            "joint.create",
            json!({"type": "revolute", "flip": true, "name": "J", "a": {"occurrence": "Base", "point": [10, 10, 10], "z": [0, 0, 1]}, "b": {"occurrence": "Arm", "point": [10, 10, 10], "z": [0, 0, 1]}}),
        );
        // The one feature that depends on where the arm is.
        run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [5, 5, 12], "operation": "cut", "targets": ["ArmBox"]}));
        let r = match mid {
            "cyl_join" => s.execute("solid.cylinder", &json!({"radius": 1, "height": 3, "base": [230, 0, 10], "operation": "join", "targets": ["S1"]})),
            "cyl_cut" => s.execute("solid.cylinder", &json!({"radius": 1, "height": 5, "base": [230, 0, 7], "operation": "cut", "targets": ["S1"]})),
            "fillet" => s.execute("solid.fillet", &json!({"edges": [[234, 0, 10]], "radius": 0.5, "body": "S1"})),
            "chamfer" => s.execute("solid.chamfer", &json!({"edges": [[234, 0, 10]], "distance": 0.5, "body": "S1"})),
            "box_new" => s.execute("solid.box", &json!({"length": 3, "width": 3, "height": 3, "corner": [400, 0, 0], "body_name": "Extra"})),
            "cyl_new_cut_all" => s.execute("solid.cylinder", &json!({"radius": 1, "height": 5, "base": [230, 0, 7], "operation": "cut"})),
            _ => Ok(json!({})),
        };
        if let Err(e) = r {
            eprintln!("PROBE mid {mid} failed {e}");
        }
        for i in 0..6 {
            let r = s.execute(
                "solid.thread",
                &json!({"faces": [{"body": format!("S{i}"), "point": [204.0 + 30.0 * i as f64, 0, 5]}], "designation": "M8", "modeled": true}),
            );
            if let Err(e) = r {
                eprintln!("PROBE thread failed {e}");
            }
        }
        let errs = s.model.results.iter().filter(|r| r.error.is_some()).count();
        for step in 0..2 {
            let before: Vec<_> = s.model.results.iter().map(|r| (r.id, Arc::as_ptr(&r.state))).collect();
            run(&mut s, "joint.drive", json!({"joint": "J", "value": 10.0 * (step + 1) as f64}));
            let ran: Vec<String> = s
                .model
                .results
                .iter()
                .zip(&before)
                .filter(|(r, (id, p))| r.id != *id || Arc::as_ptr(&r.state) != *p)
                .map(|(r, _)| s.doc.feature(r.id).map(|f| format!("{:?}", f.kind).split([' ', '{']).next().unwrap_or("").to_string()).unwrap_or_default())
                .collect();
            eprintln!(
                "PROBE root mid={mid} step {step}: errs {errs} features {} recomputed {} restored {} changed {:?}",
                s.model.results.len(),
                s.model.last_recomputed,
                s.model.last_restored,
                ran
            );
        }
    }
}
