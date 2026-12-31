//! How the cost of a frame and of cheap commands grows with the number of bodies (#3044): a
//! design with many bodies must not make every frame or every click slower per body squared.

use serde_json::json;
use solidcraft_engine::geom::MeshGeom;

use crate::scenario::Harness;

/// A design of `n` boxes (ten patterns of a box each), in a headless app, settled.
fn grid(n: usize) -> Harness {
    let mut h = Harness::new();
    let per = n.div_ceil(10).max(1);
    for k in 0..n.div_ceil(per) {
        let count = per.min(n - k * per);
        h.app
            .run("solid.box", json!({"length": 4, "width": 4, "height": 4, "center": [0, 6 * k, 2], "operation": "new", "name": format!("Seed{k}")}))
            .unwrap();
        if count > 1 {
            h.app
                .run(
                    "solid.pattern.rectangular",
                    json!({"features": [format!("Seed{k}")], "dir1": [1, 0, 0], "count1": count, "spacing1": 6, "name": format!("Row{k}")}),
                )
                .unwrap();
        }
    }
    assert_eq!(h.app.session.model.state().bodies.len(), n);
    h.frames(3);
    h
}

fn ms(f: impl FnOnce()) -> f64 {
    let t = std::time::Instant::now();
    f();
    t.elapsed().as_secs_f64() * 1000.0
}

/// Times per body count; run with `--ignored --nocapture` (not a pass/fail check).
#[test]
#[ignore = "manual scaling measurement"]
fn frame_and_cheap_command_cost_by_body_count() {
    for n in [50, 500, 5000] {
        let mut h = grid(n);
        h.app.session.world_state().unwrap().warm_meshes(|| true);
        let scene_cold = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let scene_again = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let idle = ms(|| h.frames(10)) / 10.0;
        h.app.tree.expanded.insert("c0/bodies".into());
        h.frames(2);
        let expanded = ms(|| h.frames(10)) / 10.0;
        let rename = ms(|| {
            h.app.run("body.rename", json!({"body": "Body7", "name": "Renamed"})).unwrap();
            h.frame();
        });
        let scene_renamed = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let select = ms(|| {
            h.app.run("select.set", json!({"items": [{"type": "body", "name": "Renamed"}]})).unwrap();
            h.frame();
        });
        let highlight = ms(|| drop(crate::viewport::build_highlight(&h.app)));
        let hide = ms(|| {
            h.app.run("browser.visibility", json!({"visible": false, "items": ["Renamed"]})).unwrap();
            h.frame();
        });
        let undo = ms(|| {
            h.app.run("edit.undo", json!({})).unwrap();
            h.frame();
        });
        println!(
            "SCALE n={n} scene_cold_ms={scene_cold:.2} scene_again_ms={scene_again:.2} scene_renamed_ms={scene_renamed:.2} highlight_ms={highlight:.2} idle_frame_ms={idle:.2} expanded_frame_ms={expanded:.2} rename_ms={rename:.2} select_ms={select:.2} hide_ms={hide:.2} undo_ms={undo:.2}"
        );
    }
}

/// Times the model scene build after the edits that used to rebuild and upload everything:
/// selection (a revision bump with no model change), an appearance colour and an opacity class
/// change, a theme switch, and one body's geometry edit. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual palette measurement"]
fn appearance_and_selection_rebuild_cost() {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    for n in [200usize, 1000, 5000] {
        let mut h = grid(n);
        h.app.session.world_state().unwrap().warm_meshes(|| true);
        h.frames(2);
        let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
        let cold = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let again = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let proj = crate::viewport::projection(&h.app, rect);
        let key = crate::viewport::display_scene_keys(&h.app, &proj).0;
        h.app.run("select.set", json!({"items":[{"type":"body","name":body}]})).unwrap();
        let selection_key_changed = crate::viewport::display_scene_keys(&h.app, &proj).0 != key;
        let selection = ms(|| drop(crate::viewport::build_scene(&h.app)));
        h.app.run("select.clear", json!({})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":[body.clone()],"color":"#336699"})).unwrap();
        let colour = ms(|| drop(crate::viewport::build_scene(&h.app)));
        h.app.run("appearance.assign", json!({"bodies":[body.clone()],"color":"#336699","opacity":0.5})).unwrap();
        let opacity_class = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let theme_name = if solidcraft_theme::is_dark() { "light" } else { "dark" };
        let _ = h.call("ui.prefs", json!({"theme": theme_name}));
        let theme = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let geometry = match h.app.run("solid.move", json!({"bodies":[body.clone()], "translate":[1.0, 0.0, 0.0]})) {
            Ok(_) => ms(|| drop(crate::viewport::build_scene(&h.app))),
            Err(e) => {
                println!("MEASURE n={n} geometry edit refused: {e}");
                f64::NAN
            }
        };
        println!(
            "MEASURE n={n} cold_ms={cold:.1} unchanged_ms={again:.1} selection_ms={selection:.1} selection_rebuilds={selection_key_changed} colour_ms={colour:.1} opacity_class_ms={opacity_class:.1} theme_ms={theme:.1} geometry_ms={geometry:.1}"
        );
    }
}

/// The same edits on a design of few, large meshes: the case where rebuilding a block rebuilt and
/// re-uploaded a large part of the model. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual palette measurement"]
fn large_body_scene_rebuild_cost() {
    for n in [20usize, 100] {
        let mut h = Harness::new();
        for k in 0..n {
            h.app
                .run("solid.torus", json!({"major": 100, "minor": 10, "center": [k as f64 * 220.0, 0.0, 0.0], "body_name": format!("T{k}")}))
                .unwrap();
        }
        h.app.session.world_state().unwrap().warm_meshes(|| true);
        h.frames(2);
        let bodies = h.app.session.world_state().unwrap().bodies.len();
        let triangles: usize = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.mesh().triangles.len()).sum();
        let body = h.app.session.world_state().unwrap().bodies[0].name.clone();
        let cold = ms(|| drop(crate::viewport::build_scene(&h.app)));
        h.app.run("appearance.assign", json!({"bodies":[body.clone()],"color":"#336699"})).unwrap();
        let colour = ms(|| drop(crate::viewport::build_scene(&h.app)));
        h.app.run("appearance.assign", json!({"bodies":[body.clone()],"color":"#336699","opacity":0.5})).unwrap();
        let opacity_class = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let theme_name = if solidcraft_theme::is_dark() { "light" } else { "dark" };
        let _ = h.call("ui.prefs", json!({"theme": theme_name}));
        let theme = ms(|| drop(crate::viewport::build_scene(&h.app)));
        println!(
            "LARGE n={n} bodies={bodies} triangles={triangles} cold_ms={cold:.1} colour_ms={colour:.1} opacity_class_ms={opacity_class:.1} theme_ms={theme:.1}"
        );
    }
}

/// An assembly: `unique` detailed parts (a patterned torus, ~8,400 triangles each) and one
/// detailed component placed `placed` times (drawn as instances). Settled, with warm meshes.
fn assembly(unique: usize, placed: usize) -> Harness {
    let mut h = Harness::new();
    let per = |n: usize| (n as f64).sqrt().ceil().max(1.0) as usize;
    h.app.run("solid.torus", json!({"major": 40, "minor": 6, "center": [0, 0, 0], "body_name": "Part"})).unwrap();
    let (c1, c2) = (per(unique), unique.div_ceil(per(unique)));
    h.app
        .run(
            "solid.pattern.rectangular",
            json!({"bodies": ["Part"], "dir1": [1, 0, 0], "count1": c1, "spacing1": 100, "dir2": [0, 1, 0], "count2": c2, "spacing2": 100}),
        )
        .unwrap();
    h.app.run("solid.torus", json!({"major": 40, "minor": 6, "center": [0, 0, -200], "body_name": "Wheel"})).unwrap();
    h.app.run("component.from_bodies", json!({"bodies": ["Wheel"]})).unwrap();
    let (p1, p2) = (per(placed), placed.div_ceil(per(placed)));
    h.app
        .run(
            "solid.pattern.rectangular",
            json!({"components": ["Wheel"], "dir1": [1, 0, 0], "count1": p1, "spacing1": 100, "dir2": [0, 1, 0], "count2": p2, "spacing2": 100}),
        )
        .unwrap();
    h.app.session.world_state().unwrap().warm_meshes(|| true);
    h.frames(3);
    h
}

/// The edits made on an assembly, timed on the model scene build: selection, a part's colour and
/// opacity, a component's colour (every placement), a theme switch, hiding a part, and moving one
/// part. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual palette measurement"]
fn assembly_scene_rebuild_cost() {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    for (unique, placed) in [(100, 100), (300, 500)] {
        let mut h = assembly(unique, placed);
        let st = h.app.session.world_state().unwrap();
        let bodies = st.bodies.len();
        let triangles: usize = st.bodies.iter().map(|b| b.mesh().triangles.len()).sum();
        let part = st.bodies.iter().find(|b| b.component == 0).map(|b| b.name.clone()).unwrap();
        drop(st);
        let cold = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let unchanged = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let proj = crate::viewport::projection(&h.app, rect);
        let key = crate::viewport::display_scene_keys(&h.app, &proj).0;
        h.app.run("select.set", json!({"items": [{"type": "body", "name": part}]})).unwrap();
        let selection_rebuilds = crate::viewport::display_scene_keys(&h.app, &proj).0 != key;
        let selection = if selection_rebuilds { ms(|| drop(crate::viewport::build_scene(&h.app))) } else { 0.0 };
        h.app.run("select.clear", json!({})).unwrap();
        // The command itself (the engine's refresh) and then the scene build.
        let colour_command = ms(|| drop(h.app.run("appearance.assign", json!({"bodies": [part.clone()], "color": "#336699"})).unwrap()));
        let colour = ms(|| drop(crate::viewport::build_scene(&h.app)));
        h.app.run("appearance.assign", json!({"bodies": [part.clone()], "color": "#336699", "opacity": 0.5})).unwrap();
        let opacity_class = ms(|| drop(crate::viewport::build_scene(&h.app)));
        h.app.run("appearance.assign", json!({"components": ["Wheel"], "color": "#cc6633"})).unwrap();
        let component_colour = ms(|| drop(crate::viewport::build_scene(&h.app)));
        let theme_name = if solidcraft_theme::is_dark() { "light" } else { "dark" };
        let _ = h.call("ui.prefs", json!({"theme": theme_name}));
        let theme = ms(|| drop(crate::viewport::build_scene(&h.app)));
        h.app.run("browser.visibility", json!({"visible": false, "items": [part.clone()]})).unwrap();
        let hide = ms(|| drop(crate::viewport::build_scene(&h.app)));
        h.app.run("browser.visibility", json!({"visible": true, "items": [part.clone()]})).unwrap();
        let _ = crate::viewport::build_scene(&h.app);
        let geometry = match h.app.run("solid.move", json!({"bodies": [part.clone()], "translate": [1.0, 0.0, 0.0]})) {
            Ok(_) => ms(|| drop(crate::viewport::build_scene(&h.app))),
            Err(_) => f64::NAN,
        };
        println!(
            "ASSEMBLY unique={unique} placed={placed} bodies={bodies} triangles={triangles} cold_ms={cold:.1} unchanged_ms={unchanged:.1} selection_ms={selection:.1} colour_command_ms={colour_command:.1} colour_ms={colour:.1} opacity_class_ms={opacity_class:.1} component_colour_ms={component_colour:.1} theme_ms={theme:.1} hide_ms={hide:.1} geometry_ms={geometry:.1}"
        );
    }
}

/// Hovering the document tree on an assembly: the highlight scene built as the pointer moves
/// from row to row (one part, one placement of the component, the component's every placement,
/// the whole design), then back over rows it has lit before. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual highlight measurement"]
fn assembly_tree_hover_highlight_cost() {
    for (unique, placed) in [(100, 100), (300, 500)] {
        let mut h = assembly(unique, placed);
        let _ = crate::viewport::build_scene(&h.app);
        let st = h.app.session.world_state().unwrap();
        let part = st.bodies.iter().find(|b| b.component == 0).map(|b| b.name.clone()).unwrap();
        let wheels: Vec<String> = st.bodies.iter().filter(|b| b.component != 0).map(|b| b.name.clone()).collect();
        let everything: Vec<String> = st.bodies.iter().map(|b| b.name.clone()).collect();
        drop(st);
        let rows = [("part", vec![part.clone()]), ("placement", wheels[..1].to_vec()), ("component", wheels.clone()), ("design", everything.clone())];
        let mut line = format!("HOVER unique={unique} placed={placed}");
        for (name, bodies) in rows.iter() {
            h.app.viewport.hover_bodies = bodies.clone();
            let first = ms(|| drop(crate::viewport::build_highlight(&h.app)));
            line.push_str(&format!(" {name}_ms={first:.2}"));
        }
        // Moving back and forth between two rows, as the pointer runs down the tree.
        let mut again = Vec::new();
        for i in 0..20 {
            h.app.viewport.hover_bodies = if i % 2 == 0 { vec![part.clone()] } else { wheels.clone() };
            again.push(ms(|| drop(crate::viewport::build_highlight(&h.app))));
        }
        again.sort_by(f64::total_cmp);
        line.push_str(&format!(" back_and_forth_median_ms={:.2}", again[again.len() / 2]));
        h.app.viewport.hover_bodies.clear();
        let none = ms(|| drop(crate::viewport::build_highlight(&h.app)));
        line.push_str(&format!(" none_ms={none:.2}"));
        println!("{line}");
    }
}

/// `each` bolts in a row, `each` rows in a frame and `each` frames in the design, so `each` cubed
/// bolts from a few commands. Settled.
fn nested_bolts(each: usize) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Frame"})).unwrap();
    h.app.run("component.create", json!({"name": "Row", "parent": "Frame"})).unwrap();
    h.app.run("component.create", json!({"name": "Bolt", "parent": "Row"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 2, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Shank"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    for (component, parent, step) in [("Bolt", "Row", [10, 0, 0]), ("Row", "Frame", [0, 10, 0]), ("Frame", "root", [0, 0, 30])] {
        for i in 1..each {
            let translate: Vec<usize> = step.iter().map(|s| s * i).collect();
            h.app.run("occurrence.copy", json!({"component": component, "parent": parent, "translate": translate})).unwrap();
        }
    }
    h.frames(3);
    h
}

/// The browser's search on an assembly: one keystroke's search, and a whole frame with the tree
/// unfiltered, listing a few rows and listing many. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual search measurement"]
fn browser_search_cost() {
    use solidcraft_engine::browser_find::{Pattern, find};
    for each in [5, 10, 15] {
        let mut h = nested_bolts(each);
        let placements = each + each * each + each * each * each;
        let mut line = format!("SEARCH placements={placements} bodies={}", each * each * each);
        for text in ["shank", "bolt", "bolt:7", "*:1", "nothing like it"] {
            let pattern = Pattern::new(text);
            let mut times: Vec<f64> = (0..9).map(|_| ms(|| drop(find(&h.app.session, pattern.as_ref(), &[])))).collect();
            times.sort_by(f64::total_cmp);
            line.push_str(&format!(" find[{text}]_ms={:.2}", times[times.len() / 2]));
        }
        // What the bar costs with nobody searching, against the same frame without it.
        h.frames(2);
        let mut times: Vec<f64> = (0..21).map(|_| ms(|| h.frames(1))).collect();
        times.sort_by(f64::total_cmp);
        line.push_str(&format!(" no_bar_frame_ms={:.2}", times[times.len() / 2]));
        for (name, text) in [("no_search", ""), ("few_rows", "bolt:7"), ("many_rows", "bolt")] {
            if text.is_empty() {
                h.app.tree.search.clear();
            } else {
                h.app.tree.search.show();
                h.app.tree.search.text = text.to_string();
            }
            h.frames(2);
            let mut times: Vec<f64> = (0..21).map(|_| ms(|| h.frames(1))).collect();
            times.sort_by(f64::total_cmp);
            line.push_str(&format!(" {name}_frame_ms={:.2}", times[times.len() / 2]));
        }
        // A keystroke: the frame that searches again, its rows all listed.
        let mut times: Vec<f64> = (0..21)
            .map(|i| {
                h.app.tree.search.text = if i % 2 == 0 { "bol" } else { "bolt" }.to_string();
                ms(|| h.frames(1))
            })
            .collect();
        times.sort_by(f64::total_cmp);
        line.push_str(&format!(" keystroke_frame_ms={:.2}", times[times.len() / 2]));
        println!("{line}");
    }
}

/// A frame of the viewport for `app`'s camera, drawing the given model and highlight scenes.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn view_frame(
    app: &crate::SolveApp,
    size: u32,
    model: (u64, &crate::gpu::SceneSlot),
    highlight: (u64, &crate::gpu::SceneSlot),
) -> crate::gpu::Frame {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size as f32, size as f32));
    let proj = crate::viewport::projection(app, rect);
    let e = proj.cam.eye().to_f32();
    let t = solidcraft_theme::Tokens::get();
    let none = || std::sync::Arc::new(std::sync::Mutex::new(None));
    crate::gpu::Frame {
        selection_all: false,
        hover_body: None,
        product: false,
        product_lights: None,
        upload_error: None,
        key: model.0,
        slot: model.1.clone(),
        sketch_key: 0,
        sketch_slot: none(),
        grid_key: 0,
        grid_slot: Default::default(),
        hl_key: highlight.0,
        hl_slot: highlight.1.clone(),
        pv_key: 0,
        pv_slot: none(),
        pv_hide: false,
        preview_bounds: None,
        view_proj: proj.vp.to_f32(),
        turned_depth: Some(proj.vp.turned_depth_f32()),
        back: proj.cam.back().to_f32(),
        size_px: [size as f32; 2],
        clip: [[0.0; 4]; solidcraft_viewport_gpu::view::MAX_SECTION_PLANES],
        clip_hatch: [0; solidcraft_viewport_gpu::view::MAX_SECTION_PLANES],
        cap: [0.0; 4],
        images: Vec::new(),
        clouds: Vec::new(),
        analysis: [0.0; 8],
        analysis_colors: crate::gpu::analysis_colors(&t.analysis),
        access: None,
        outline: false,
        eye: [e[0], e[1], e[2], if proj.cam.fov > 0.0 { 1.0 } else { 0.0 }],
        ao_radius: 0.0,
        ao_samples: solidcraft_viewport_gpu::view::AO_SAMPLES,
        occlusion: false,
        coarse_lod_px: None,
        edge_px: solidcraft_viewport_gpu::view::EDGE_PX,
        sky: [0.0; 4],
        ssaa: 1.0,
        hover_tint: [f32::from(t.hover_face_lift) / 255.0; 3],
        selection_tint: [0.4, 0.6, 0.9],
        selection_xray: false,
        hatch: Default::default(),
        moving: None,
        motions: Default::default(),
        ground: None,
    }
}

/// Time hovering four rows of `h`'s tree (one part, one placement, every placement of the
/// component, the whole design), each hover change building, uploading and drawing the highlight.
#[cfg(not(target_arch = "wasm32"))]
fn hover_rows(h: &mut Harness, frames: &mut crate::gpu::OffscreenFrames, size: u32, model_key: u64, label: &str) -> String {
    let st = h.app.session.world_state().unwrap();
    let part = st.bodies.iter().find(|b| b.component == 0).map(|b| b.name.clone()).unwrap();
    let wheels: Vec<String> = st.bodies.iter().filter(|b| b.component != 0).map(|b| b.name.clone()).collect();
    let everything: Vec<String> = st.bodies.iter().map(|b| b.name.clone()).collect();
    drop(st);
    let model: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(Some(crate::viewport::build_scene(&h.app))));
    let highlight: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let cold = frames.frame(view_frame(&h.app, size, (model_key, &model), (model_key, &highlight)));
    let mut still = Vec::new();
    for _ in 0..5 {
        still.push(frames.frame(view_frame(&h.app, size, (model_key, &model), (model_key, &highlight))));
    }
    still.sort_by(f64::total_cmp);
    let mut line = format!("{label} cold_ms={cold:.1} still_ms={:.2} triangles={}", still[2], frames.stats().triangles);
    let rows = [("part", vec![part]), ("placement", wheels[..1].to_vec()), ("component", wheels.clone()), ("design", everything)];
    let mut key = model_key;
    for (name, bodies) in rows.iter() {
        let mut times = Vec::new();
        for _ in 0..7 {
            // Off the row and back on: each time a new highlight scene, as a sweep does.
            for hovered in [Vec::new(), bodies.clone()] {
                h.app.viewport.hover_bodies = hovered;
                key += 1;
                let built = std::time::Instant::now();
                *highlight.lock().unwrap() = Some(crate::viewport::build_highlight(&h.app));
                let build_ms = built.elapsed().as_secs_f64() * 1000.0;
                let ms = frames.frame(view_frame(&h.app, size, (model_key, &model), (key, &highlight)));
                if !h.app.viewport.hover_bodies.is_empty() {
                    times.push((build_ms + ms, build_ms));
                }
            }
        }
        times.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (total, build) = times[times.len() / 2];
        line.push_str(&format!(" {name}_ms={total:.2} {name}_build_ms={build:.2}"));
    }
    h.app.viewport.hover_bodies.clear();
    line
}

/// Hovering the document tree on an assembly, as the window draws it: each hover change builds
/// the highlight scene, uploads it and draws the frame (GPU work included), on an offscreen
/// renderer with GPU tessellation where the device has it. Then the same with the component
/// active (every other part faded, as when working in context) and with see-through parts.
/// Skipped without a GPU adapter. Run with `--ignored --nocapture`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "manual highlight measurement"]
fn assembly_tree_hover_frame_cost() {
    const SIZE: u32 = 1024;
    let Some(mut frames) = crate::gpu::OffscreenFrames::new(SIZE, true) else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    for (design, (unique, placed)) in [(100, 100), (300, 500)].into_iter().enumerate() {
        // Keys of their own for each scene: the renderer keeps a scene while its key comes back.
        let base = 1_000_000 * (3 * design as u64 + 1);
        let mut h = assembly(unique, placed);
        h.app.viewport.gpu = frames.target();
        h.app.fit_view();
        let label = format!("HOVERFRAME unique={unique} placed={placed} tess={}", frames.tessellates());
        println!("{}", hover_rows(&mut h, &mut frames, SIZE, base, &format!("{label} mode=plain")));
        h.app.run("component.activate", json!({"component": "Wheel"})).unwrap();
        println!("{}", hover_rows(&mut h, &mut frames, SIZE, base + 1_000_000, &format!("{label} mode=component_active")));
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        let parts: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().filter(|b| b.component == 0).map(|b| b.name.clone()).collect();
        h.app.run("appearance.assign", json!({"bodies": parts, "color": "#88aacc", "opacity": 0.5})).unwrap();
        println!("{}", hover_rows(&mut h, &mut frames, SIZE, base + 2_000_000, &format!("{label} mode=glass_parts")));
    }
}

/// A design from a file (`SOLIDCRAFT_SCALE_DESIGN`), every browser folder open: the time of an
/// idle frame and of the cheap commands, as [`frame_and_cheap_command_cost_by_body_count`].
#[test]
#[ignore = "manual measurement on a design file"]
fn frame_cost_of_a_design_file() {
    let Some(path) = std::env::var_os("SOLIDCRAFT_SCALE_DESIGN") else { return };
    let bytes = std::fs::read(&path).unwrap();
    let doc = solidcraft_engine::io::read_design(&bytes).unwrap();
    let mut h = Harness::new();
    h.app.session = solidcraft_engine::Session::new(doc);
    h.app.session.world_state().unwrap().warm_meshes(|| true);
    h.frames(3);
    let idle = ms(|| h.frames(5)) / 5.0;
    let keys: Vec<String> =
        h.app.session.doc.components.iter().flat_map(|c| ["bodies", "components", "occurrences"].map(|f| format!("c{}/{f}", c.id))).collect();
    h.app.tree.expanded.extend(keys);
    h.frames(2);
    let expanded = ms(|| h.frames(5)) / 5.0;
    let scene = ms(|| drop(crate::viewport::build_scene(&h.app)));
    let scene_again = ms(|| drop(crate::viewport::build_scene(&h.app)));
    let bodies = h.app.session.world_state().unwrap().bodies.len();
    let rename = ms(|| {
        h.app.run("body.rename", json!({"body": "Body1", "name": "Renamed"})).unwrap();
        h.frame();
    });
    let scene_renamed = ms(|| drop(crate::viewport::build_scene(&h.app)));
    println!(
        "DESIGN bodies={bodies} idle_frame_ms={idle:.2} expanded_frame_ms={expanded:.2} scene_ms={scene:.2} scene_again_ms={scene_again:.2} rename_ms={rename:.2} scene_renamed_ms={scene_renamed:.2}"
    );
    let t = std::time::Instant::now();
    while t.elapsed().as_secs() < std::env::var("SOLIDCRAFT_SCALE_LOOP").ok().and_then(|v| v.parse().ok()).unwrap_or(0) {
        h.frame();
    }
}

/// A design from a file (`SOLIDCRAFT_SCALE_DESIGN`) open in two tabs, both with an unsaved change
/// the comparison with the saved design finds only at its end (a favourite, as a changed
/// appearance is): the time of an idle frame, and of one unsaved-changes check
/// (`Session::is_dirty`, which the tab strip and the autosave ask every frame).
#[test]
#[ignore = "manual measurement on a design file"]
fn idle_frame_cost_of_two_unsaved_tabs() {
    let Some(path) = std::env::var_os("SOLIDCRAFT_SCALE_DESIGN") else { return };
    let path = path.to_string_lossy().to_string();
    let open = || {
        let (doc, saved) = solidcraft_engine::io::read_design_file(&path, None::<fn(solidcraft_engine::io::DesignPreview)>).unwrap();
        let mut s = solidcraft_engine::Session::opened(doc, saved.as_ref());
        s.doc_mut().favorites.insert("idle-measurement".into());
        s.revision += 1;
        s
    };
    let mut h = Harness::new();
    h.app.session = open();
    crate::documents::open_tab(&mut h.app, open()).unwrap();
    assert!(h.app.session.is_dirty());
    h.frames(5);
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[0], v[v.len() - 1])
    };
    let (frame, frame_min, frame_max) = median((0..30).map(|_| ms(|| h.frame())).collect());
    let (dirty, dirty_min, dirty_max) = median((0..30).map(|_| ms(|| assert!(std::hint::black_box(h.app.session.is_dirty())))).collect());
    let bodies = h.app.session.model.state().bodies.len();
    println!(
        "IDLE2TABS bodies={bodies} idle_frame_ms={frame:.3} ({frame_min:.3}-{frame_max:.3}) is_dirty_ms={dirty:.4} ({dirty_min:.4}-{dirty_max:.4})"
    );
}

/// A whole assembly's hover highlight: the model's own triangles (its display plans on the GPU)
/// against the copy of every triangle it used to build here. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual scaling measurement"]
fn whole_body_highlight_cost_from_the_models_own_triangles() {
    let mut h = Harness::new();
    let mut names = Vec::new();
    // Each torus holds some 8k triangles at Normal quality: twenty make a large assembly.
    for k in 0..20 {
        let name = format!("Torus{k}");
        h.app.run("solid.torus", json!({"major": 100, "minor": 10, "center": [k as f64 * 220.0, 0.0, 0.0], "body_name": name.clone()})).unwrap();
        names.push(name);
    }
    let st = crate::open_meshing::session_world(&h.app.session);
    let triangles: usize = st.bodies.iter().map(|b| b.mesh().triangles.len()).sum();
    st.warm_meshes(|| true);
    for b in &st.bodies {
        let _ = b.display_plan();
    }
    let bodies = names.len();
    h.app.viewport.hover_bodies = names;
    let copied = ms(|| drop(crate::viewport::build_highlight(&h.app)));
    h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
        format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
        depth: None,
        samples: 1,
        tess: true,
        oit: false,
        edges: false,
    });
    let planned = ms(|| drop(crate::viewport::build_highlight(&h.app)));
    println!("HIGHLIGHT bodies={bodies} triangles={triangles} cpu_copy_ms={copied:.2} model_triangles_ms={planned:.2}");
}

/// A STEP file (`SOLIDCRAFT_SCALE_STEP`), opened as the app opens one (a new design and
/// `file.insert_step`): the time of each phase of opening it, of an idle frame with its tree, of
/// the model scene and of appearance edits on it, and of hovering its bodies on an offscreen GPU
/// (skipped without an adapter). Run with `--ignored --nocapture`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "manual measurement on a STEP file"]
fn step_file_cost() {
    let Some(path) = std::env::var_os("SOLIDCRAFT_SCALE_STEP") else { return };
    let mut h = Harness::new();
    let mut line = String::from("STEP");
    let phase = |line: &mut String, name: &str, ms: f64| {
        line.push_str(&format!(" {name}_ms={ms:.1}"));
        eprintln!("{name}: {ms:.1} ms");
    };
    let import = ms(|| drop(h.app.run("file.insert_step", json!({"path": path.to_string_lossy()})).unwrap()));
    phase(&mut line, "import", import);
    let world = ms(|| drop(h.app.session.world_state().unwrap()));
    phase(&mut line, "world", world);
    let mesh = ms(|| h.app.session.world_state().unwrap().warm_meshes(|| true));
    phase(&mut line, "mesh", mesh);
    let st = h.app.session.world_state().unwrap();
    let bodies: Vec<String> = st.bodies.iter().map(|b| b.name.clone()).collect();
    let triangles: usize = st.bodies.iter().map(|b| b.mesh().triangles.len()).sum();
    let components = h.app.session.doc.components.len();
    let occurrences = h.app.session.doc.occurrences.len();
    drop(st);
    line.push_str(&format!(" bodies={} triangles={triangles} components={components} occurrences={occurrences}", bodies.len()));
    let first_frame = ms(|| h.frame());
    phase(&mut line, "first_frame", first_frame);
    let mut idle: Vec<f64> = (0..5).map(|_| ms(|| h.frame())).collect();
    idle.sort_by(f64::total_cmp);
    phase(&mut line, "idle_frame", idle[2]);
    let cold = ms(|| drop(crate::viewport::build_scene(&h.app)));
    phase(&mut line, "scene_cold", cold);
    let unchanged = ms(|| drop(crate::viewport::build_scene(&h.app)));
    phase(&mut line, "scene_unchanged", unchanged);
    let Some(part) = bodies.first().cloned() else {
        println!("{line}");
        return;
    };
    let colour_command = ms(|| drop(h.app.run("appearance.assign", json!({"bodies": [&part], "color": "#336699"})).unwrap()));
    phase(&mut line, "colour_command", colour_command);
    let colour = ms(|| drop(crate::viewport::build_scene(&h.app)));
    phase(&mut line, "colour_scene", colour);
    let opacity_command = ms(|| drop(h.app.run("appearance.assign", json!({"bodies": [&part], "color": "#336699", "opacity": 0.5})).unwrap()));
    phase(&mut line, "opacity_command", opacity_command);
    let opacity = ms(|| drop(crate::viewport::build_scene(&h.app)));
    phase(&mut line, "opacity_scene", opacity);
    let theme_name = if solidcraft_theme::is_dark() { "light" } else { "dark" };
    let _ = h.call("ui.prefs", json!({"theme": theme_name}));
    let theme = ms(|| drop(crate::viewport::build_scene(&h.app)));
    phase(&mut line, "theme_scene", theme);
    let select = ms(|| drop(h.app.run("select.set", json!({"items": [{"type": "body", "name": &part}]})).unwrap()));
    phase(&mut line, "select_command", select);
    let selected_frame = ms(|| h.frame());
    phase(&mut line, "selected_frame", selected_frame);
    let _ = h.app.run("select.clear", json!({}));
    const SIZE: u32 = 1024;
    if let Some(mut frames) = crate::gpu::OffscreenFrames::new(SIZE, true) {
        h.app.viewport.gpu = frames.target();
        h.app.fit_view();
        let model: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(Some(crate::viewport::build_scene(&h.app))));
        let highlight: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
        let gpu_cold = frames.frame(view_frame(&h.app, SIZE, (1, &model), (1, &highlight)));
        phase(&mut line, "gpu_cold_frame", gpu_cold);
        let mut still: Vec<f64> = (0..5).map(|_| frames.frame(view_frame(&h.app, SIZE, (1, &model), (1, &highlight)))).collect();
        still.sort_by(f64::total_cmp);
        phase(&mut line, "gpu_still_frame", still[2]);
        line.push_str(&format!(" gpu_triangles={}", frames.stats().triangles));
        let tenth = bodies.len().div_ceil(10);
        let mut key = 1;
        for (name, hovered) in [("hover_one", vec![part.clone()]), ("hover_tenth", bodies[..tenth].to_vec()), ("hover_all", bodies.clone())] {
            let mut times = Vec::new();
            for _ in 0..5 {
                for set in [Vec::new(), hovered.clone()] {
                    h.app.viewport.hover_bodies = set;
                    key += 1;
                    let built = std::time::Instant::now();
                    *highlight.lock().unwrap() = Some(crate::viewport::build_highlight(&h.app));
                    let build = built.elapsed().as_secs_f64() * 1000.0;
                    let frame = frames.frame(view_frame(&h.app, SIZE, (1, &model), (key, &highlight)));
                    if !h.app.viewport.hover_bodies.is_empty() {
                        times.push((build + frame, build));
                    }
                }
            }
            times.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (total, build) = times[times.len() / 2];
            phase(&mut line, name, total);
            phase(&mut line, &format!("{name}_build"), build);
        }
        h.app.viewport.hover_bodies.clear();
    }
    println!("{line}");
}

/// Zoomed onto one part of an assembly, as when editing it: the GPU frame and the triangles
/// drawn, against the whole assembly in view. Bodies out of the view are left out of their
/// blocks' draws. Skipped without a GPU adapter. Run with `--ignored --nocapture`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "manual culling measurement"]
fn zoomed_view_frame_cost() {
    const SIZE: u32 = 1024;
    let Some(mut frames) = crate::gpu::OffscreenFrames::new(SIZE, false) else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let mut h = assembly(300, 500);
    h.app.viewport.gpu = frames.target();
    h.app.fit_view();
    let model: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(Some(crate::viewport::build_scene(&h.app))));
    let none: crate::gpu::SceneSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let still = |h: &Harness, frames: &mut crate::gpu::OffscreenFrames| {
        frames.frame(view_frame(&h.app, SIZE, (7, &model), (0, &none)));
        let mut t: Vec<f64> = (0..7).map(|_| frames.frame(view_frame(&h.app, SIZE, (7, &model), (0, &none)))).collect();
        t.sort_by(f64::total_cmp);
        (t[3], frames.stats().triangles)
    };
    let (whole, whole_tris) = still(&h, &mut frames);
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.bodies.iter().find(|b| b.component == 0).unwrap().mesh().bounds();
    drop(st);
    h.app.cam.target = b.center();
    h.app.cam.distance = b.diagonal() * 1.5;
    let (zoomed, zoomed_tris) = still(&h, &mut frames);
    // Orbiting: a new view every frame, so the bodies are culled again each time.
    let mut t: Vec<f64> = (0..21)
        .map(|i| {
            h.app.cam.yaw += 0.01 * f64::from(i);
            frames.frame(view_frame(&h.app, SIZE, (7, &model), (0, &none)))
        })
        .collect();
    t.sort_by(f64::total_cmp);
    let orbit = t[10];
    println!(
        "ZOOMED whole_ms={whole:.2} whole_triangles={whole_tris} zoomed_ms={zoomed:.2} zoomed_triangles={zoomed_tris} zoomed_orbit_ms={orbit:.2}"
    );
}

/// Every body of a design selected (`SOLIDCRAFT_SCALE_DESIGN`, or a generated grid of 1,440
/// boxes), the pointer moving from face to face: the time of each hover
/// change's highlight build, headless and as the app builds it on a GPU (bodies drawn from their
/// plans, and from the model's own blocks). Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual highlight measurement"]
fn many_selected_bodies_hover_cost() {
    use cad_values::Vec3;
    let mut h = match std::env::var_os("SOLIDCRAFT_SCALE_DESIGN") {
        Some(path) => {
            let mut h = Harness::new();
            h.app.run("doc.open", json!({"path": path.to_string_lossy()})).unwrap();
            h.frames(3);
            h
        }
        None => grid(1440),
    };
    let st = h.app.session.world_state().unwrap();
    st.warm_meshes(|| true);
    for b in &st.bodies {
        let _ = b.display_plan();
    }
    let bodies: Vec<(String, usize)> = st.bodies.iter().map(|b| (b.name.clone(), b.body.face_count())).collect();
    drop(st);
    let big = (0..bodies.len()).max_by_key(|&i| bodies[i].1).unwrap_or(0);
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let modes: [(&str, Option<bool>); 3] = [("headless", None), ("gpu_plans", Some(true)), ("gpu_blocks", Some(false))];
    for (mode, tess) in modes {
        h.app.viewport.gpu = tess.map(|tess| crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess,
            oit: false,
            edges: false,
        });
        drop(crate::viewport::build_scene(&h.app));
        for (selected, biggest) in [(false, false), (true, false), (false, true), (true, true)] {
            h.app.session.selection =
                if selected { bodies.iter().map(|(name, _)| solidcraft_engine::Sel::Body { name: name.clone() }).collect() } else { Vec::new() };
            let hover = |h: &mut Harness, i: usize| {
                let (name, faces) = if biggest { &bodies[big] } else { &bodies[(i * 37) % bodies.len()] };
                h.app.viewport.hover = Some(crate::viewport::Hit::Face { body: name.clone(), index: (i * 7) % (*faces).max(1), point: Vec3::ZERO });
            };
            hover(&mut h, 0);
            drop(crate::viewport::build_highlight(&h.app));
            let loops = std::env::var("SOLIDCRAFT_SCALE_LOOP").ok().and_then(|v| v.parse().ok()).unwrap_or(31);
            let changes: Vec<f64> = (1..=loops)
                .map(|i| {
                    hover(&mut h, i);
                    ms(|| drop(crate::viewport::build_highlight(&h.app)))
                })
                .collect();
            println!(
                "MANYSEL bodies={} mode={mode} all_selected={selected} hovering_biggest_body={biggest} hover_change_median_ms={:.3} hover_change_max_ms={:.3}",
                bodies.len(),
                median(changes.clone()),
                changes.iter().copied().fold(0.0, f64::max)
            );
        }
    }
}

/// An imported drawing of `k` × `k` closed blobs, four cubic Béziers each, as SVG text.
fn blob_logo(k: usize) -> String {
    let mut d = String::new();
    for i in 0..k {
        for j in 0..k {
            let (x, y) = (i as f64 * 3.0, j as f64 * 3.0);
            d.push_str(&format!(
                "<path d=\"M{x0},{y} C{x1},{y1} {x2},{y1} {x3},{y} C{x4},{y2} {x4},{y3} {x3},{y4} C{x2},{y5} {x1},{y5} {x0},{y4} C{x5},{y3} {x5},{y2} {x0},{y} Z\"/>",
                x0 = x,
                x1 = x + 0.6,
                x2 = x + 1.4,
                x3 = x + 2.0,
                x4 = x + 2.6,
                x5 = x - 0.6,
                y1 = y - 0.5,
                y2 = y + 0.6,
                y3 = y + 1.4,
                y4 = y + 2.0,
                y5 = y + 2.5,
            ));
        }
    }
    format!("<svg width=\"{w}mm\" height=\"{w}mm\" viewBox=\"-1 -1 {w} {w}\">{d}</svg>", w = k * 3 + 2)
}

/// Times the sketch scene while the camera orbits and zooms over a large open sketch (an
/// imported drawing): the scene alone on each new view, again on the same view (its sampled
/// curves cached), and a whole headless frame after it. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual sketch scene measurement"]
fn sketch_scene_cost_while_the_camera_moves() {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    for k in [10, 20, 32] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.insert_svg", json!({"text": blob_logo(k)})).unwrap();
        h.frames(3);
        let st = h.app.session.world_state().unwrap();
        let sid = h.app.session.active_sketch.expect("the sketch is open");
        let (curves, profiles) = st.sketch(sid).map_or((0, 0), |ss| (ss.sketch.curves.len(), ss.profiles.len()));
        drop(st);
        h.app.fit_view();
        h.frames(3);
        let median = |mut t: Vec<f64>| {
            t.sort_by(f64::total_cmp);
            (t[t.len() / 2], t[0], t[t.len() - 1])
        };
        for (label, step) in [("orbit", 0usize), ("zoom", 1), ("orbit-no-fill", 0)] {
            if label == "orbit-no-fill" {
                h.app.session.visibility.hidden_profiles.push(sid);
            }
            let (mut fresh, mut again, mut frame, mut lines) = (Vec::new(), Vec::new(), Vec::new(), 0);
            for i in 0..30 {
                if step == 0 {
                    h.app.cam.yaw += 0.02;
                    h.app.cam.pitch = 0.9 + 0.01 * f64::from(i % 5);
                } else {
                    h.app.cam.distance *= if i < 15 { 0.97 } else { 1.0 / 0.97 };
                }
                let proj = crate::viewport::projection(&h.app, rect);
                let mut scene = None;
                fresh.push(ms(|| scene = Some(crate::viewport::build_sketch_scene(&h.app, &proj))));
                lines = scene.map_or(0, |s| s.merged().lines.len());
                again.push(ms(|| drop(crate::viewport::build_sketch_scene(&h.app, &proj))));
                frame.push(ms(|| h.frame()));
            }
            let (f, fmin, fmax) = median(fresh);
            let (a, amin, amax) = median(again);
            let (fr, frmin, frmax) = median(frame);
            println!(
                "SKETCHSCENE k={k} curves={curves} profiles={profiles} move={label} scene_new_view_ms={f:.2} ({fmin:.2}-{fmax:.2}) scene_same_view_ms={a:.2} ({amin:.2}-{amax:.2}) frame_ms={fr:.2} ({frmin:.2}-{frmax:.2}) line_bytes={lines}"
            );
        }
    }
}

/// Orbiting over many finished, shown sketches (#22709): the window thread's frame while the camera
/// turns, how many sketch scenes those frames built, and the frame once the view rests.
/// `SOLIDCRAFT_SCALE_SKETCHES` sketches (default 300) of 4 × 4 blobs each. Run with
/// `--ignored --nocapture`.
#[test]
#[ignore = "manual sketch scene measurement"]
fn orbit_over_many_finished_sketches() {
    let n: usize = std::env::var("SOLIDCRAFT_SCALE_SKETCHES").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let mut h = Harness::new();
    let logo = blob_logo(4);
    for i in 0..n {
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.insert_svg", json!({"text": logo, "at": [(i % 20) as f64 * 16.0, (i / 20) as f64 * 16.0]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    // The sketch scene is built only for a GPU target; this one draws nothing.
    h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
        format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
        depth: None,
        samples: 1,
        tess: true,
        oit: false,
        edges: false,
    });
    h.frames(3);
    h.app.fit_view();
    h.frames(30);
    let median = |mut t: Vec<f64>| {
        t.sort_by(f64::total_cmp);
        (t[t.len() / 2], t[0], t[t.len() - 1])
    };
    let one_scene = ms(|| drop(crate::viewport::build_sketch_scene(&h.app, &crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap()))));
    let built = h.app.viewport.sketch_scenes_built;
    let mut moving = Vec::new();
    for i in 0..30 {
        h.app.cam.yaw += 0.02;
        h.app.cam.pitch = 0.9 + 0.01 * f64::from(i % 5);
        moving.push(ms(|| h.frame()));
    }
    let built_moving = h.app.viewport.sketch_scenes_built - built;
    let (m, mmin, mmax) = median(moving);
    // The harness clock moves 1/60 s a frame: 30 frames are half a second at rest.
    let rest = ms(|| h.frames(30));
    println!(
        "MANYSKETCHES sketches={n} one_scene_ms={one_scene:.2} orbit_frame_ms={m:.2} ({mmin:.2}-{mmax:.2}) scenes_built_in_30_orbit_frames={built_moving} rest_30_frames_ms={rest:.2} scenes_built_after_rest={}",
        h.app.viewport.sketch_scenes_built - built - built_moving
    );
}

/// Orbiting a large design with the right button, as a person turns the view: per frame, the
/// window thread's frame (the model scene built, as the app builds it once a renderer is there),
/// its named steps, and the renderer's prepare, draw recording and GPU work on an offscreen device
/// (skipped without an adapter, as with `WGPU_BACKEND=metal` on Linux, to time the window thread
/// alone). The design is `SOLIDCRAFT_SCALE_STEP` (inserted as the app opens a STEP file),
/// `SOLIDCRAFT_SCALE_DESIGN` (opened), or the generated assembly of 300 parts and 500 placements.
/// `SOLIDCRAFT_SCALE_LOOP` frames (default 60). `painted` fingerprints the window's picture once
/// the view rests, to compare two builds. Run with `--ignored --nocapture`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "manual measurement on a design file"]
fn orbit_frame_cost() {
    const SIZE: u32 = 1024;
    let mut h = if let Some(path) = std::env::var_os("SOLIDCRAFT_SCALE_STEP") {
        let mut h = Harness::new();
        h.app.run("file.insert_step", json!({"path": path.to_string_lossy()})).unwrap();
        h
    } else if let Some(path) = std::env::var_os("SOLIDCRAFT_SCALE_DESIGN") {
        let mut h = Harness::new();
        h.app.run("doc.open", json!({"path": path.to_string_lossy()})).unwrap();
        h
    } else {
        assembly(300, 500)
    };
    let st = h.app.session.world_state().unwrap();
    st.warm_meshes(|| true);
    for b in &st.bodies {
        let _ = b.display_plan();
    }
    let bodies = st.bodies.len();
    let triangles: usize = st.bodies.iter().map(|b| b.mesh().triangles.len()).sum();
    drop(st);
    let mut frames = crate::gpu::OffscreenFrames::new(SIZE, true);
    h.app.viewport.gpu = match &frames {
        Some(f) => f.target(),
        None => Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: true,
            oit: false,
            edges: false,
        }),
    };
    h.app.fit_view();
    h.frames(5);
    let rect = h.app.viewport.rect.unwrap();
    let at = rect.center();
    let draw = |h: &Harness, frames: &mut Option<crate::gpu::OffscreenFrames>| -> [f64; 3] {
        let Some(f) = frames.as_mut() else { return [0.0; 3] };
        let v = &h.app.viewport;
        f.frame_parts(view_frame(&h.app, SIZE, (v.key, &v.slot), (v.hl_key, &v.hl_slot)))
    };
    let cold = draw(&h, &mut frames);
    let none = egui::Modifiers::NONE;
    h.frame_with(vec![egui::Event::PointerMoved(at)]);
    h.frame_with(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: none }]);
    let yaw = h.app.cam.yaw;
    let n = std::env::var("SOLIDCRAFT_SCALE_LOOP").ok().and_then(|v| v.parse().ok()).unwrap_or(60usize);
    let mut ui = Vec::new();
    let mut parts = Vec::new();
    let mut tess = Vec::new();
    let mut steps: std::collections::BTreeMap<&'static str, Vec<f64>> = Default::default();
    let mut scene_builds = 0;
    for i in 0..n {
        let key = h.app.viewport.key;
        let p = at + egui::vec2(4.0 * ((i % 80) as f32 - 40.0).abs(), 0.0) - egui::vec2(160.0, 0.0);
        ui.push(ms(|| h.frame_with(vec![egui::Event::PointerMoved(p)])));
        let shapes = std::mem::take(&mut h.shapes);
        tess.push(ms(|| drop(h.ctx.tessellate(shapes, 1.0))));
        scene_builds += usize::from(h.app.viewport.key != key);
        for (name, t) in h.app.frame_watch.steps() {
            steps.entry(name).or_default().push(*t);
        }
        parts.push(draw(&h, &mut frames));
    }
    h.frame_with(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: false, modifiers: none }]);
    assert_ne!(h.app.cam.yaw, yaw, "the right drag turned the view");
    // What the window painted once the view rests, tessellated: positions, colours and
    // triangles, the same between builds that only save work. Not the glyphs' places in the
    // font atlas, which follow the order the text was first drawn in.
    h.frames(3);
    let painted = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for clipped in h.ctx.tessellate(std::mem::take(&mut h.shapes), 1.0) {
            [clipped.clip_rect.min.x, clipped.clip_rect.min.y, clipped.clip_rect.max.x, clipped.clip_rect.max.y].map(f32::to_bits).hash(&mut hasher);
            if let egui::epaint::Primitive::Mesh(mesh) = clipped.primitive {
                mesh.indices.hash(&mut hasher);
                for v in &mesh.vertices {
                    [v.pos.x.to_bits(), v.pos.y.to_bits()].hash(&mut hasher);
                    v.color.to_array().hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    };
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    let mut line = format!(
        "ORBIT bodies={bodies} triangles={triangles} frames={n} scene_builds={scene_builds} ui_ms={:.2} egui_tessellate_ms={:.2} prepare_ms={:.2} paint_ms={:.2} gpu_ms={:.2} cold_prepare_ms={:.1} drawn_triangles={} painted={painted:016x}",
        median(ui),
        median(tess),
        median(parts.iter().map(|p| p[0]).collect()),
        median(parts.iter().map(|p| p[1]).collect()),
        median(parts.iter().map(|p| p[2]).collect()),
        cold[0],
        frames.as_ref().map_or(0, |f| f.stats().triangles),
    );
    for (name, t) in steps {
        line.push_str(&format!(" [{name}]={:.2}", median(t)));
    }
    println!("{line}");
}

/// The Render workspace's live product preview on an assembly: extracting the product scene
/// and building its blocks cold, again with nothing changed, and after a part's colour and
/// opacity edits, with the preview's cache kept as the live preview keeps it. Run with
/// `--ignored --nocapture`.
#[test]
#[ignore = "manual product preview measurement"]
fn product_preview_rebuild_cost() {
    for (unique, placed) in [(100, 100), (300, 500)] {
        let mut h = assembly(unique, placed);
        let part = crate::open_meshing::session_world(&h.app.session).bodies.iter().find(|b| b.component == 0).map(|b| b.name.clone()).unwrap();
        let mut cache = crate::render_workspace::ProductCache::default();
        let extract = |h: &Harness| solidcraft_engine::product_scene::extract(&h.app.session).unwrap();
        let time = |h: &Harness, cache: &mut crate::render_workspace::ProductCache| {
            let scene = extract(h);
            let placements = solidcraft_engine::product_scene::placements(&h.app.session, &scene);
            ms(|| drop(crate::render_workspace::gpu_scene_cached(&scene, &placements, u64::MAX, cache).unwrap()))
        };
        let cold = time(&h, &mut cache);
        let again = time(&h, &mut cache);
        h.app.run("appearance.assign", json!({"bodies": [&part], "color": "#336699"})).unwrap();
        let colour = time(&h, &mut cache);
        h.app.run("appearance.assign", json!({"bodies": [&part], "color": "#336699", "opacity": 0.5})).unwrap();
        let opacity = time(&h, &mut cache);
        let extract_ms = ms(|| drop(extract(&h)));
        let shown = extract(&h);
        let instanced = crate::render_workspace::gpu_scene_cached(
            &shown,
            &solidcraft_engine::product_scene::placements(&h.app.session, &shown),
            u64::MAX,
            &mut crate::render_workspace::ProductCache::default(),
        )
        .unwrap()
        .1;
        // Every body PBR, then one roughness change for all of them.
        let bodies: Vec<String> = crate::open_meshing::session_world(&h.app.session).bodies.iter().map(|b| b.name.clone()).collect();
        let pbr = |r: f64| json!({"bodies": &bodies, "color": "#b47846", "pbr": {"metallic": 1.0, "roughness": r, "dielectric_ior": 1.5}});
        h.app.run("appearance.assign", pbr(0.2)).unwrap();
        let to_pbr = time(&h, &mut cache);
        let pbr_bytes: usize = {
            let e = extract(&h);
            crate::render_workspace::gpu_scene_cached(
                &e,
                &solidcraft_engine::product_scene::placements(&h.app.session, &e),
                u64::MAX,
                &mut crate::render_workspace::ProductCache::default(),
            )
            .unwrap()
            .1
        }
        .blocks
        .iter()
        .map(|b| b.bytes.vertices.len())
        .sum();
        h.app.run("appearance.assign", pbr(0.6)).unwrap();
        let roughness = time(&h, &mut cache);
        println!(
            "PRODUCTCACHE bodies={} cold_ms={cold:.1} unchanged_ms={again:.1} colour_ms={colour:.1} opacity_ms={opacity:.1} extract_ms={extract_ms:.1} to_pbr_ms={to_pbr:.1} pbr_bytes={pbr_bytes} roughness_ms={roughness:.1} instanced_meshes={} placements={} block_bytes={}",
            unique + placed,
            instanced.instanced.len(),
            instanced.instanced.iter().map(|m| m.count()).sum::<usize>(),
            instanced.blocks.iter().map(|b| b.bytes.vertices.len()).sum::<usize>(),
        );
    }
}

/// The memory this process holds, in MB (Linux; 0 elsewhere).
fn resident_mb() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = status.lines().find_map(|l| l.strip_prefix("VmRSS:")).and_then(|l| l.split_whitespace().next()?.parse::<f64>().ok());
    kb.unwrap_or(0.0) / 1024.0
}

/// An assembly of one detailed component (~8,400 triangles) placed `placed` times, with none of
/// its placed copies meshed, as opening a design leaves it.
fn placed_wheels(placed: usize) -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.torus", json!({"major": 40, "minor": 6, "center": [0, 0, 0], "body_name": "Wheel"})).unwrap();
    h.app.run("component.from_bodies", json!({"bodies": ["Wheel"]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let across = (placed as f64).sqrt().ceil().max(1.0) as usize;
    h.app
        .run(
            "solid.pattern.rectangular",
            json!({"components": ["Wheel"], "dir1": [1, 0, 0], "count1": across, "spacing1": 100, "dir2": [0, 1, 0], "count2": placed.div_ceil(across), "spacing2": 100}),
        )
        .unwrap();
    h.app.run("solid.box", json!({"length": 4, "width": 3, "height": 5, "corner": [0, 0, 500], "body_name": "Stock"})).unwrap();
    h
}

/// What a command's preview costs on an assembly: the one a worker makes of a body added, first
/// and (the median of nine) as a value of it changes, then Extrude's own of a picked face, made
/// on the window's thread at each pick; with the memory each leaves held. Run with
/// `--ignored --nocapture`.
#[test]
#[ignore = "manual preview measurement"]
fn assembly_preview_cost() {
    for placed in [400usize, 1600] {
        let h = placed_wheels(placed);
        let bodies = h.app.session.world_state().unwrap().bodies.len();
        let colors = crate::preview::colors(&h.app);
        let preview = |length: usize| {
            let commands = vec![("solid.box".to_string(), json!({"length": length, "width": 5, "height": 5, "corner": [0, 0, 300]}))];
            ms(|| drop(crate::preview::compute(&h.app.session, &commands, colors).unwrap()))
        };
        let held = resident_mb();
        let first = preview(1);
        let first_mb = resident_mb() - held;
        let mut again: Vec<f64> = (2..11).map(preview).collect();
        again.sort_by(f64::total_cmp);
        let again = again[again.len() / 2];

        let mut h = placed_wheels(placed);
        let world = h.app.session.world_state().unwrap();
        let faces = world.body("Stock").unwrap().body.faces(0.001).unwrap();
        let top = faces.into_iter().find(|f| f.plane_normal.is_some_and(|n| n.z > 0.99)).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Face { body: "Stock".into(), index: top.index, point: top.centroid }];
        h.app.start("solid.extrude");
        if let crate::dialogs::Kind::Extrude { distance, operation, auto_op, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            *distance = "2".into();
            *operation = 0;
            *auto_op = false;
        }
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let pick = || {
            ms(|| {
                let built = crate::extrude_preview::StraightPreview::default().compute(&h.app, &commands, colors);
                assert!(matches!(built, Some(Ok(_))), "Extrude previews the face itself");
            })
        };
        let held = resident_mb();
        let extrude = pick();
        let extrude_mb = resident_mb() - held;
        let extrude_again = pick();
        println!(
            "PREVIEW bodies={bodies} first_ms={first:.1} first_mb={first_mb:.0} again_ms={again:.1} extrude_ms={extrude:.1} extrude_mb={extrude_mb:.0} extrude_again_ms={extrude_again:.1}"
        );
    }
}

/// What the joints' marks cost the frame drawn after a click on an assembly: the first one, and
/// the median of nine. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual joint mark measurement"]
fn joint_marks_cost() {
    let mut h = placed_wheels(1600);
    for (name, x) in [("Frame", 200), ("Arm", 230)] {
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [x, 0, 300]})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
    }
    h.app.run("joint.as_built", json!({"type": "rigid", "a": "Frame:1", "b": "Arm:1"})).unwrap();
    let names: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let marks = |h: &Harness| {
        let proj = crate::viewport::projection(&h.app, rect);
        ms(|| drop(crate::dialogs_assembly::joint_glyph_plan(&h.app, &proj)))
    };
    let held = resident_mb();
    let first = marks(&h);
    let first_mb = resident_mb() - held;
    let mut clicks = Vec::new();
    for name in names.iter().take(9) {
        h.app.run("select.set", json!({"items": [{"type": "body", "name": name}]})).unwrap();
        clicks.push(marks(&h));
    }
    clicks.sort_by(f64::total_cmp);
    println!("JOINTMARKS bodies={} first_ms={first:.1} first_mb={first_mb:.0} click_ms={:.2}", names.len(), clicks[clicks.len() / 2]);
}

#[test]
fn pop_out_interface_scales_only_its_own_viewport_and_pointer() {
    let ctx = egui::Context::default();
    let child = egui::ViewportId::from_hash_of("scaled pop-out");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let pointer = egui::pos2(400.0, 200.0);
    let input = |viewport_id| {
        let mut raw =
            egui::RawInput { viewport_id, screen_rect: Some(screen), events: vec![egui::Event::PointerMoved(pointer)], ..Default::default() };
        raw.viewports.entry(viewport_id).or_default().native_pixels_per_point = Some(1.0);
        raw
    };
    crate::view_window_scale::in_window(&ctx, child, 2.0, || {
        ctx.run_ui(input(child), |ui| {
            assert_eq!(ui.ctx().pixels_per_point(), 2.0);
            assert_eq!(ui.ctx().content_rect().size(), egui::vec2(400.0, 300.0));
            assert_eq!(ui.input(|i| i.pointer.hover_pos()), Some(egui::pos2(200.0, 100.0)));
        })
        .drop_without_applying_deltas();
    });
    ctx.run_ui(input(egui::ViewportId::ROOT), |ui| {
        assert_eq!(ui.ctx().pixels_per_point(), 1.0);
        assert_eq!(ui.ctx().content_rect(), screen);
        assert_eq!(ui.input(|i| i.pointer.hover_pos()), Some(pointer));
    })
    .drop_without_applying_deltas();
}

/// What the open viewport menu costs per frame for many selected bodies of an assembly (the
/// placement of each selected body is looked up for Isolate and Enable), with and without an
/// uncaptured move. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual menu measurement"]
fn viewport_menu_items_cost_by_selected_bodies() {
    for moved in [false, true] {
        let mut h = assembly(300, 500);
        if moved {
            let first = h.app.session.doc.occurrences.iter().find(|o| o.parent == 0).unwrap().clone();
            if first.grounded {
                h.app.run("occurrence.ground", json!({"occurrence": first.id, "grounded": false})).unwrap();
            }
            h.app.run("occurrence.move", json!({"occurrence": first.id, "translate": [7, 0, 0], "capture": false})).unwrap();
            assert!(!h.app.session.pending_moves.is_empty());
        }
        let st = h.app.session.world_state().unwrap();
        let placed: Vec<String> = st.bodies.iter().filter(|b| h.app.session.doc.model_body_component(b) != 0).map(|b| b.name.clone()).collect();
        drop(st);
        for n in [1, 20, 50, 200] {
            let n = n.min(placed.len());
            h.app.session.selection = placed.iter().take(n).map(|name| solidcraft_engine::Sel::Body { name: name.clone() }).collect();
            drop(crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport));
            let mut times: Vec<f64> =
                (0..5).map(|_| ms(|| drop(crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport)))).collect();
            times.sort_by(f64::total_cmp);
            println!("MENUITEMS uncaptured_move={moved} selected={n} items_median_ms={:.2} items_max_ms={:.2}", times[2], times[4]);
        }
    }
}

/// #34268: the highlight scene of a design with a large imported mesh body (a closed ball of
/// some 356,000 triangles, as the report's 356,098; the count is printed as `mesh_triangles`)
/// beside a few solids, timed for each way the mesh or a solid is hovered or picked, in each of
/// the view's drawing modes. The report saw frames held for 17 s in `highlight scene` without
/// knowing what was hovered or selected: the case that takes seconds here is the one to fix. The
/// ball is a sphere the app meshes itself, saved as STL at a 1 µm chord and inserted back, so the
/// test computes no geometry. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual highlight measurement"]
fn large_mesh_body_highlight_cost() {
    use crate::viewport::Hit;
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    // A sphere's triangles at a chord c are about 3.6 r / c: r = 100 mm at the finest chord
    // export takes (0.001 mm) gives the report's count.
    const R: i64 = 100;
    let mut h = Harness::new();
    let path = h.dir.join("ball.stl");
    h.app.run("solid.sphere", json!({"radius": R})).unwrap();
    h.app.run("file.export", json!({"path": path.to_string_lossy(), "chord": 0.001})).unwrap();
    h.app.run("file.new", json!({})).unwrap();
    h.app.run("file.insert_mesh", json!({"path": path.to_string_lossy()})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    for k in 0..3 {
        h.app
            .run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [R + 20 + 20 * k, 0, 0], "body_name": format!("Block{k}")}))
            .unwrap();
    }
    h.app.fit_view();
    h.frames(3);
    let st = h.app.session.world_state().unwrap();
    st.warm_meshes(|| true);
    for b in &st.bodies {
        let _ = b.display_plan();
    }
    let mesh_body = st.bodies.iter().find(|b| b.body.is_mesh()).unwrap();
    let (ball, mesh) = (mesh_body.name.clone(), mesh_body.mesh());
    let (triangles, edges, pickable) = (mesh.triangles.len(), mesh.edges.len(), (0..mesh.edges.len()).filter(|&e| mesh.edge_pickable(e)).count());
    let ball_edge = mesh.edges.first().map(|e| solidcraft_engine::pick_pieces::polyline_mid(e)).unwrap_or(Vec3::ZERO);
    let solid = st.bodies.iter().find(|b| !b.body.is_mesh()).map(|b| (b.name.clone(), b.body.face_count())).unwrap();
    drop(st);
    println!("MESHHL mesh_triangles={triangles} mesh_edges={edges} pickable_edges={pickable}");
    let on_ball = Vec3::new(0.0, -(R as f64), 0.0);
    let cases: Vec<(&str, Option<Hit>, Vec<String>, Vec<Sel>, bool)> = vec![
        ("nothing", None, vec![], vec![], false),
        ("hover_mesh_face", Some(Hit::Face { body: ball.clone(), index: 0, point: on_ball }), vec![], vec![], false),
        ("hover_mesh_row", None, vec![ball.clone()], vec![], false),
        ("select_mesh_face", None, vec![], vec![Sel::Face { body: ball.clone(), index: 0, point: on_ball }], false),
        ("select_mesh_body", None, vec![], vec![Sel::Body { name: ball.clone() }], false),
        (
            "select_mesh_hover_solid",
            Some(Hit::Face { body: solid.0.clone(), index: 0, point: Vec3::ZERO }),
            vec![],
            vec![Sel::Body { name: ball.clone() }],
            false,
        ),
        ("hover_solid_row", None, vec![solid.0.clone()], vec![], false),
        ("measure_hover_mesh_edge", Some(Hit::Edge { body: ball.clone(), index: 0, mid: ball_edge, point: ball_edge }), vec![], vec![], true),
        ("measure_mesh_edge_picked", None, vec![], vec![Sel::Edge { body: ball.clone(), index: 0, point: ball_edge }], true),
    ];
    let modes: [(&str, Option<bool>); 3] = [("headless", None), ("gpu_plans", Some(true)), ("gpu_blocks", Some(false))];
    for (mode, tess) in modes {
        h.app.viewport.gpu = tess.map(|tess| crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess,
            oit: false,
            edges: false,
        });
        drop(crate::viewport::build_scene(&h.app));
        let mut line = format!("MESHHL mode={mode}");
        for (name, hover, rows, selection, measure) in &cases {
            if *measure {
                h.app.start("inspect.measure");
            }
            h.app.viewport.hover = hover.clone();
            h.app.viewport.hover_bodies = rows.clone();
            h.app.session.selection = selection.clone();
            let first = ms(|| drop(crate::viewport::build_highlight(&h.app)));
            // Off and back on, as the pointer leaves and comes back (no cached block in between).
            h.app.viewport.hover = None;
            h.app.viewport.hover_bodies.clear();
            h.app.session.selection.clear();
            drop(crate::viewport::build_highlight(&h.app));
            h.app.viewport.hover = hover.clone();
            h.app.viewport.hover_bodies = rows.clone();
            h.app.session.selection = selection.clone();
            let again = ms(|| drop(crate::viewport::build_highlight(&h.app)));
            line.push_str(&format!(" {name}_ms={first:.1}/{again:.1}"));
            h.app.viewport.hover = None;
            h.app.viewport.hover_bodies.clear();
            h.app.session.selection.clear();
            if *measure {
                h.app.dialog = None;
            }
        }
        println!("{line}");
    }
}

/// #7961: an edge in several pieces, picked piece by piece, is grouped once in a pass, and going
/// past the other picks loses no piece. A slot across a pin's top cuts one arc of the rim where
/// the side's seam ends, so that arc is two pieces of one edge.
#[test]
fn an_edge_in_pieces_is_grouped_once_in_a_pass() {
    use solidcraft_engine::Sel;
    use solidcraft_engine::pick_pieces::{Grouping, polyline_mid};
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10})).unwrap();
    h.app.run("solid.box", json!({"length": 2, "width": 20, "height": 3, "corner": [-1, -10, 9], "operation": "cut"})).unwrap();
    let st = h.app.session.world_state().unwrap();
    assert_eq!(st.bodies.len(), 1, "one slotted pin");
    let b = &st.bodies[0];
    let m = b.mesh();
    let pick = |e: usize| Sel::Edge { body: b.name.clone(), index: e, point: polyline_mid(&m.edges[e]) };
    let edges: Vec<usize> = (0..m.edges.len()).filter(|&e| m.edge_pickable(e)).collect();
    let mut pass = Grouping::default();
    let (mut kept, mut skipped): (Vec<Sel>, Vec<usize>) = (Vec::new(), Vec::new());
    for &e in &edges {
        assert!(!pass.gave(&st, &Sel::Body { name: b.name.clone() }), "a body is never skipped");
        if pass.gave(&st, &pick(e)) {
            skipped.push(e);
            continue;
        }
        for piece in pass.group(&st, &pick(e)) {
            if !kept.contains(&piece) {
                kept.push(piece);
            }
        }
    }
    let mut every: Vec<Sel> = Vec::new();
    for &e in &edges {
        for piece in Grouping::default().group(&st, &pick(e)) {
            if !every.contains(&piece) {
                every.push(piece);
            }
        }
    }
    assert_eq!(kept, every, "the same pieces, in the same order");
    let pieced = edges.iter().filter(|&&e| Grouping::default().group(&st, &pick(e)).len() == 2).count();
    assert_eq!((pieced, skipped.len()), (2, 1), "the second piece of the parted arc, and no other pick, is gone past");
}

/// #34268: a selection of every edge and face of a body is drawn from one measure of the body's
/// mesh (where a picked edge's stored point must lie) and one read of its seam links, where each
/// pick read them again (a minute a frame for the 107,000 edges of a converted mesh), and every
/// pick, grouped in that one pass, lights what it lights alone.
#[test]
fn a_selection_of_every_edge_and_face_reads_the_body_once() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 20})).unwrap();
    h.frames(2);
    let st = h.app.session.world_state().unwrap();
    let b = &st.bodies[0];
    let (name, m) = (b.name.clone(), b.mesh());
    let edges: Vec<Sel> = (0..m.edges.len())
        .filter(|&e| m.edge_pickable(e))
        .map(|e| Sel::Edge { body: name.clone(), index: e, point: solidcraft_engine::pick_pieces::polyline_mid(&m.edges[e]) })
        .collect();
    let faces: Vec<Sel> = (0..b.body.face_count()).map(|f| Sel::Face { body: name.clone(), index: f, point: Vec3::ZERO }).collect();
    drop(st);
    assert!(edges.len() >= 2 && faces.len() >= 3, "a cylinder's edges and faces: {} and {}", edges.len(), faces.len());
    let mut grouping = solidcraft_engine::pick_pieces::Grouping::default();
    for item in edges.iter().chain(&faces) {
        assert_eq!(
            crate::viewport::displayed_selection_in(&h.app, item, &mut grouping),
            crate::viewport::displayed_selection(&h.app, item),
            "{item:?}"
        );
    }
    h.app.session.selection = edges.iter().chain(&faces).cloned().collect();
    crate::viewport::EDGE_TOLERANCES.with(|c| c.set(0));
    drop(crate::viewport::build_highlight(&h.app));
    assert_eq!(crate::viewport::EDGE_TOLERANCES.with(std::cell::Cell::get), 1, "the body measured once for all its picked edges");
}

/// #34268, the macOS reports: a mesh whose faces and edges are each picked on their own (face
/// indices up to some 15,000, edge indices up to some 24,000) held the window 39–43 s in each
/// `highlight scene` frame. That is a faceted solid: an STL inserted and converted (Convert Mesh,
/// one planar face per facet, an edge between each two). Built here from a ball saved as STL at the
/// chord 3.6 r / n for each n of `SOLIDCRAFT_FACETS` (a comma list, default 2000, 7500 and 15000:
/// about 15,000, 41,500 and 71,400 faces; the counts made are printed), and timed for each way its
/// faces and edges are hovered, picked, or lit by a tool or a Browser row: a case growing faster
/// than the faces is the one to fix. Run with `--ignored --nocapture`.
#[test]
#[ignore = "manual highlight measurement"]
fn faceted_mesh_highlight_cost() {
    use crate::viewport::Hit;
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    let sizes = std::env::var("SOLIDCRAFT_FACETS").unwrap_or_else(|_| "2000,7500,15000".into());
    for facets in sizes.split(',').filter_map(|n| n.trim().parse::<f64>().ok()) {
        const R: f64 = 100.0;
        let mut h = Harness::new();
        let path = h.dir.join("facets.stl");
        h.app.run("solid.sphere", json!({"radius": R})).unwrap();
        h.app.run("file.export", json!({"path": path.to_string_lossy(), "chord": 3.6 * R / facets})).unwrap();
        h.app.run("file.new", json!({})).unwrap();
        h.app.run("file.insert_mesh", json!({"path": path.to_string_lossy()})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let mesh_name = h.app.session.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap();
        let converted = ms(|| drop(h.app.run("mesh.convert", json!({"body": mesh_name})).unwrap()));
        let _ = std::fs::remove_file(&path);
        let convert_id = h.app.session.doc.features.last().map(|f| f.id).unwrap();
        h.app.fit_view();
        h.frames(3);
        let st = h.app.session.world_state().unwrap();
        st.warm_meshes(|| true);
        for b in &st.bodies {
            let _ = b.display_plan();
        }
        let b = st.bodies.iter().find(|b| !b.body.is_mesh()).unwrap();
        let (ball, m) = (b.name.clone(), b.mesh());
        let faces = b.body.face_count();
        let pickable: Vec<usize> = (0..m.edges.len()).filter(|&e| m.edge_pickable(e)).collect();
        let seams = m.seams.iter().filter(|s| **s).count();
        let edge_sel = |e: usize| Sel::Edge { body: ball.clone(), index: e, point: solidcraft_engine::pick_pieces::polyline_mid(&m.edges[e]) };
        let face_sel = |f: usize| Sel::Face { body: ball.clone(), index: f, point: Vec3::ZERO };
        let e0 = pickable[0];
        let mid = solidcraft_engine::pick_pieces::polyline_mid(&m.edges[e0]);
        let hover_face = Some(Hit::Face { body: ball.clone(), index: faces / 2, point: Vec3::ZERO });
        let hover_edge = Some(Hit::Edge { body: ball.clone(), index: e0, mid, point: mid });
        let all_faces: Vec<Sel> = (0..faces).map(face_sel).collect();
        let all_edges: Vec<Sel> = pickable.iter().map(|&e| edge_sel(e)).collect();
        let some_edges: Vec<Sel> = pickable.iter().take(2_000).map(|&e| edge_sel(e)).collect();
        println!(
            "FACETHL facets_asked={facets} triangles={} faces={faces} edges={} pickable_edges={} seams={seams} convert_ms={converted:.0}",
            m.triangles.len(),
            m.edges.len(),
            pickable.len()
        );
        drop(st);
        // (case, hover, Browser rows lit, timeline row lit, selection, setup: 0 none, 1 Measure,
        // 2 Fillet with lit edges, 3 the Features pick mode)
        type Case = (&'static str, Option<Hit>, Vec<String>, Option<u64>, Vec<Sel>, u8);
        let cases: Vec<Case> = vec![
            ("hover_face", hover_face.clone(), vec![], None, vec![], 0),
            ("hover_edge", hover_edge.clone(), vec![], None, vec![], 0),
            ("select_face", None, vec![], None, vec![face_sel(1)], 0),
            ("select_all_faces", None, vec![], None, all_faces.clone(), 0),
            ("hover_face_all_faces_selected", hover_face.clone(), vec![], None, all_faces.clone(), 0),
            ("select_body", None, vec![], None, vec![Sel::Body { name: ball.clone() }], 0),
            ("hover_body_row", None, vec![ball.clone()], None, vec![], 0),
            ("select_2000_edges", None, vec![], None, some_edges.clone(), 0),
            ("select_all_edges", None, vec![], None, all_edges.clone(), 0),
            ("hover_edge_all_edges_selected", hover_edge.clone(), vec![], None, all_edges.clone(), 0),
            ("timeline_row_convert", None, vec![], Some(convert_id), vec![], 0),
            ("measure_hover_edge", hover_edge.clone(), vec![], None, vec![], 1),
            ("measure_hover_face", hover_face.clone(), vec![], None, vec![], 1),
            ("fillet_lit_hover_face", hover_face.clone(), vec![], None, vec![], 2),
            ("fillet_lit_hover_edge", hover_edge.clone(), vec![], None, vec![], 2),
            ("features_mode_hover_face", hover_face.clone(), vec![], None, vec![], 3),
        ];
        let modes: [(&str, Option<bool>); 2] = [("headless", None), ("gpu_plans", Some(true))];
        for (mode, tess) in modes {
            h.app.viewport.gpu = tess.map(|tess| crate::gpu::GpuTarget {
                format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
                depth: None,
                samples: 1,
                tess,
                oit: false,
                edges: false,
            });
            drop(crate::viewport::build_scene(&h.app));
            for (name, hover, rows, row, selection, setup) in &cases {
                match setup {
                    1 => h.app.start("inspect.measure"),
                    2 => {
                        h.app.preferences.hover_edge_lit = true;
                        h.app.start("solid.fillet");
                    }
                    3 => h.app.ui.pick_mode = solidcraft_engine::PickMode::Features,
                    _ => {}
                }
                let set = |h: &mut Harness, on: bool| {
                    h.app.viewport.hover = if on { hover.clone() } else { None };
                    h.app.viewport.hover_bodies = if on { rows.clone() } else { vec![] };
                    h.app.viewport.hover_feature = if on { *row } else { None };
                    h.app.session.selection = if on { selection.clone() } else { vec![] };
                };
                set(&mut h, true);
                let key = ms(|| {
                    let _ = crate::viewport::highlight_key(&h.app);
                });
                let first = ms(|| drop(crate::viewport::build_highlight(&h.app)));
                set(&mut h, false);
                drop(crate::viewport::build_highlight(&h.app));
                set(&mut h, true);
                let again = ms(|| drop(crate::viewport::build_highlight(&h.app)));
                println!(
                    "FACETHL faces={faces} mode={mode} case={name} key_ms={key:.1} first_ms={first:.1} again_ms={again:.1} selected={}",
                    selection.len()
                );
                set(&mut h, false);
                h.app.dialog = None;
                h.app.preferences.hover_edge_lit = false;
                h.app.ui.pick_mode = solidcraft_engine::PickMode::Faces;
            }
        }
    }
}
