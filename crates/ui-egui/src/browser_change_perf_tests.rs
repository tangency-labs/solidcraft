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
