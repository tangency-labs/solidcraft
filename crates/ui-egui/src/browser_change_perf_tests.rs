//! The frame after a design change on a large assembly (PERF, ignored): every Browser row asks
//! for its placement again, and each asked one made the design's name index on its own.

use std::time::Instant;

use serde_json::{Value, json};

use crate::scenario::Harness;

fn exec(h: &mut Harness, id: &str, p: Value) {
    if let Err(e) = h.app.session.execute(id, &p) {
        panic!("{id} {p}: {e}");
    }
}

/// A grounded base and an arm on a hinge, `n / 4` parts of their own and eight parts placed
/// many times, all at the top of the design: about `n` bodies, each its own Browser row.
fn assembly(n: usize) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    let root = |h: &mut Harness| exec(h, "component.activate", json!({"component": "root"}));
    root(&mut h);
    exec(&mut h, "component.create", json!({"name": "Base"}));
    exec(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-5, -5, 0]}));
    root(&mut h);
    exec(&mut h, "component.create", json!({"name": "Arm"}));
    exec(&mut h, "solid.box", json!({"length": 400, "width": 10, "height": 5, "corner": [-5, -5, 5]}));
    let unique = n / 4;
    for i in 0..unique {
        root(&mut h);
        let (x, y) = ((i % 25) as f64 * 30.0, -100.0 - (i / 25) as f64 * 30.0);
        exec(&mut h, "component.create", json!({"name": format!("U{i}")}));
        exec(&mut h, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, y, 0]}));
    }
    let defs = 8;
    let copies = n.saturating_sub(unique + 2) / defs;
    for k in 0..defs {
        root(&mut h);
        exec(&mut h, "component.create", json!({"name": format!("D{k}")}));
        exec(&mut h, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [k as f64 * 30.0, 1000.0, 0]}));
    }
    root(&mut h);
    for k in 0..defs {
        for j in 1..copies {
            let (dx, dy) = ((j % 25) as f64 * 30.0 - k as f64 * 30.0, ((k * copies + j) / 25) as f64 * 30.0 - 900.0);
            exec(&mut h, "occurrence.copy", json!({"component": format!("D{k}"), "translate": [dx, dy, 0]}));
        }
    }
    let base = h.app.session.doc.find_component("Base").and_then(|c| h.app.session.doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
    exec(&mut h, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 5], "z": [0, 0, 1]});
    exec(&mut h, "joint.create", json!({"type": "revolute", "a": at("Base"), "b": at("Arm"), "flip": true, "name": "Hinge"}));
    h
}

/// The frame after each of a few drives of the hinge: the fastest whole frame and the fastest
/// rest of it after the viewport (ms).
fn after_changes(n: usize) -> (usize, f64, f64) {
    let mut h = assembly(n);
    h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
        format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
        depth: None,
        samples: 1,
        tess: true,
        oit: true,
        edges: true,
    });
    h.app.viewport.suspend_refinement = true;
    h.frames(3);
    h.settle();
    h.frames(2);
    let bodies = h.app.session.world_state().map(|w| w.bodies.len()).unwrap_or(0);
    let (mut frame, mut rest) = (f64::INFINITY, f64::INFINITY);
    for value in [20.0, 35.0, 50.0, 65.0, 80.0] {
        h.app.run("joint.drive", json!({"joint": "Hinge", "value": value})).expect("drive");
        let t = Instant::now();
        h.frame();
        frame = frame.min(t.elapsed().as_secs_f64() * 1e3);
        // What came after the viewport's scene: "the rest of the frame" used to be all of it, and
        // is now cut in three (the view's overlays, the panels, the rest), so add them up.
        let after = h
            .app
            .frame_watch
            .steps()
            .iter()
            .filter(|(name, _)| ["viewport overlays", "panels", "the rest of the frame"].contains(name))
            .map(|(_, ms)| *ms)
            .sum::<f64>();
        rest = rest.min(after);
        h.frames(2);
    }
    (bodies, frame, rest)
}

#[test]
#[ignore = "PERF: cargo test --profile profiling -p solidcraft-ui-egui --lib browser::change_perf_tests -- --ignored --nocapture --test-threads 1"]
fn frame_after_a_change_on_large_assemblies() {
    for n in [250, 500, 1000] {
        let (bodies, frame, rest) = after_changes(n);
        println!("RESTFRAME bodies={bodies} frame_ms={frame:.1} rest_ms={rest:.1}");
    }
}

#[test]
#[ignore = "PERF: cargo test --release -p solidcraft-ui-egui --lib browser::change_perf_tests::bench_batch_sketch_off_window -- --exact --ignored --nocapture --test-threads 1"]
fn bench_batch_sketch_off_window() {
    // A large assembly held by many joints: what the window thread had to work through again.
    let mut h = assembly(1000);
    for i in 0..150 {
        exec(
            &mut h,
            "joint.create",
            json!({
                "type": "rigid",
                "a": {"occurrence": "Base", "point": [i * 30, 200, 5], "z": [0, 0, 1]},
                "b": {"occurrence": format!("U{i}"), "point": [0, 0, 5], "z": [0, 0, 1]},
                "flip": true
            }),
        );
    }
    exec(&mut h, "component.activate", json!({"component": "root"}));
    exec(&mut h, "solid.box", json!({"corner": [0, 0, 0], "length": 160, "width": 160, "height": 12, "operation": "new_body", "body_name": "Plate"}));
    exec(&mut h, "sketch.create", json!({"plane": "XY", "offset": 12, "name": "Profile"}));
    exec(
        &mut h,
        "sketch.line",
        json!({"points": [[20, 20], [100, 20], [100, 100], [20, 100]], "closed": true, "ids": ["s1", "s2", "s3", "s4"], "infer": false}),
    );
    exec(&mut h, "sketch.finish", json!({}));
    exec(&mut h, "solid.extrude", json!({"sketch": "Profile", "distance": 20, "operation": "join"}));
    // Heavy downstream solid features that rebuild when `Profile` is edited and finished.
    for row in 0..4 {
        for col in 0..6 {
            let x = 15.0 + f64::from(col) * 24.0;
            let y = 120.0 + f64::from(row) * 9.0;
            exec(&mut h, "solid.cylinder", json!({"base": [x, y, -1], "axis": [0, 0, 1], "radius": 2.5, "height": 14, "operation": "cut"}));
        }
    }
    exec(&mut h, "solid.box", json!({"corner": [0, 0, 32], "length": 12, "width": 12, "height": 8, "operation": "new_body", "body_name": "Tag"}));
    h.app.session.settle_feature_checks(true);
    h.frames(2);

    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let bg_tab = h.app.docs.current_tab();
    crate::documents::new_tab(&mut h.app);
    exec(&mut h, "solid.sphere", json!({"diameter": 12}));
    h.app.session.settle_feature_checks(true);
    h.frames(2);

    let payload = json!({
        "commands": [
            {"command": "sketch.edit", "params": {"sketch": "Profile"}},
            {"command": "sketch.delete", "params": {"entities": ["s1", "s2", "s3", "s4"]}},
            {"command": "sketch.line", "params": {"points": [[20, 20], [120, 20], [120, 110], [20, 110]], "closed": true, "ids": ["n1", "n2", "n3", "n4"], "infer": false}},
            {"command": "sketch.fillet", "params": {"point": "n1.end", "radius": 5}},
            {"command": "sketch.finish", "params": {}}
        ]
    });
    let (req, reply) = crate::control::ControlRequest::new("engine.batch", payload);
    h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req);

    let mut longest_ms = 0.0_f64;
    let start = Instant::now();
    loop {
        let t = Instant::now();
        h.frame();
        longest_ms = longest_ms.max(t.elapsed().as_secs_f64() * 1e3);
        if let Ok(got) = reply.try_recv() {
            assert_eq!(got["ok"], true, "{got}");
            assert_eq!(got["result"]["completed"], 5, "{got}");
            break;
        }
        assert!(start.elapsed().as_secs() < 120, "background sketch batch bench timed out");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    println!("BENCH batch_sketch_off_window {longest_ms:.2}");
}
