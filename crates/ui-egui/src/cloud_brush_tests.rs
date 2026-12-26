use serde_json::{Value, json};

use crate::scenario::Harness;
use solidcraft_engine::doc::ids::ObjectId;

/// A 21×21 grid a millimetre apart at z = 0 (samples 0..441) over the same grid at z = -20
/// (samples 441..882), seen from the top with the card's brush on.
fn scan(name: &str) -> (Harness, ObjectId, std::path::PathBuf) {
    let mut h = Harness::new();
    h.app.home.open = false;
    let dir = std::env::temp_dir().join(format!("solidcraft-cloud-brush-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("two_layers.xyz");
    let mut text = String::new();
    for z in [0, -20] {
        for y in -10..=10 {
            for x in -10..=10 {
                text.push_str(&format!("{x} {y} {z}\n"));
            }
        }
    }
    std::fs::write(&path, text).unwrap();
    let id = ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": path.to_string_lossy()})).unwrap()["cloud"]).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.app.tree.cloud_panel = Some(crate::browser::CloudPanel::new(&h.app, id));
    if let Some(p) = h.app.tree.cloud_panel.as_mut() {
        p.brush.on = true;
    }
    h.settle();
    (h, id, dir)
}

fn screen(h: &mut Harness, world: [f64; 3]) -> [f64; 2] {
    let r = h.call("ui.worldToScreen", json!({"points": [world]}))["result"][0].clone();
    [r[0].as_f64().unwrap(), r[1].as_f64().unwrap()]
}

fn selection(h: &mut Harness, params: Value) -> Value {
    let r = h.call("ui.cloudSelection", params);
    assert_eq!(r["ok"], json!(true), "{r}");
    r["result"].clone()
}

fn all_indices(h: &mut Harness) -> Vec<u64> {
    let mut out = Vec::new();
    let mut offset = Some(0);
    while let Some(o) = offset {
        let page = selection(h, json!({"action": "indices", "offset": o, "limit": 50}));
        out.extend(page["indices"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()));
        offset = page["next"].as_u64();
    }
    out
}

#[test]
fn a_stroke_takes_the_front_layer_and_a_subtract_stroke_and_clear_take_it_back() {
    let (mut h, id, dir) = scan("stroke");
    assert_eq!(selection(&mut h, json!({}))["count"], json!(0));
    let centre = screen(&mut h, [0.0, 0.0, 0.0]);
    let r = selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [centre], "radius": 30}));
    assert_eq!((ObjectId::from_json(&r["cloud"]), r["sample_count"].as_u64()), (Some(id), Some(882)));
    let taken = all_indices(&mut h);
    assert_eq!(taken.len() as u64, r["count"].as_u64().unwrap());
    assert!(taken.len() > 4, "the brush covers several samples: {taken:?}");
    assert!(taken.iter().all(|i| *i < 441), "only the front layer, not the one behind it: {taken:?}");
    assert!(taken.contains(&220), "the sample at the centre (0, 0, 0)");
    assert!(taken.windows(2).all(|w| w[0] < w[1]), "ascending, without repeats");
    // The same stroke again adds nothing; taken out, it leaves nothing.
    let again = selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [centre], "radius": 30}));
    assert_eq!(again["count"], r["count"]);
    let out = selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [centre], "radius": 30, "mode": "subtract"}));
    assert_eq!(out["count"], json!(0));
    selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [centre], "radius": 30}));
    assert_eq!(selection(&mut h, json!({"action": "clear"}))["count"], json!(0));
    // Nothing of it reaches the design, nor the selection of the view.
    assert!(h.app.session.selection.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_drag_in_the_view_paints_without_selecting_or_boxing() {
    let (mut h, _, dir) = scan("drag");
    let [x0, y0] = screen(&mut h, [-6.0, 0.0, 0.0]);
    let [x1, y1] = screen(&mut h, [6.0, 0.0, 0.0]);
    h.call("ui.drag", json!({"x0": x0, "y0": y0, "x1": x1, "y1": y1, "steps": 8}));
    h.settle();
    let taken = all_indices(&mut h);
    assert!(taken.contains(&(10 * 21 + 4)) && taken.contains(&(10 * 21 + 16)), "both ends of the drag: {taken:?}");
    assert!(taken.iter().all(|i| *i < 441), "{taken:?}");
    assert!(h.app.session.selection.is_empty() && h.app.viewport.boxsel.is_none(), "the drag painted, it did not select");
    // With the brush off, the same drag paints nothing more.
    let count = taken.len();
    if let Some(p) = h.app.tree.cloud_panel.as_mut() {
        p.brush.on = false;
    }
    let [x2, y2] = screen(&mut h, [0.0, 6.0, 0.0]);
    h.call("ui.drag", json!({"x0": x2, "y0": y2, "x1": x2 + 1.0, "y1": y2 - 40.0, "steps": 4}));
    h.settle();
    assert_eq!(all_indices(&mut h).len(), count);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn samples_under_a_body_are_not_taken() {
    let (mut h, id, dir) = scan("body");
    // A plate over the right half of the scan hides it from the top.
    h.app.run("solid.box", json!({"corner": [0.5, -12, 2], "length": 12, "width": 24, "height": 2})).unwrap();
    h.settle();
    let right = screen(&mut h, [5.0, 0.0, 0.0]);
    let r = selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [right], "radius": 20}));
    assert_eq!(r["count"], json!(0), "{r}");
    let left = screen(&mut h, [-5.0, 0.0, 0.0]);
    selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [left], "radius": 20}));
    let taken = all_indices(&mut h);
    assert!(!taken.is_empty() && taken.iter().all(|i| *i < 441 && i % 21 <= 10), "only the open left half: {taken:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_filter_a_hidden_cloud_and_bad_requests_are_respected() {
    let (mut h, id, dir) = scan("refuse");
    // The filter keeps x ≥ 1 only: a stroke over the middle takes none of x < 1.
    h.app.run("pointcloud.edit", json!({"cloud": id, "filters": [{"property": "x", "range": [1, 20]}]})).unwrap();
    h.settle();
    let centre = screen(&mut h, [0.0, 0.0, 0.0]);
    selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [centre], "radius": 30}));
    let taken = all_indices(&mut h);
    assert!(!taken.is_empty() && taken.iter().all(|i| i % 21 >= 11), "{taken:?}");
    // The selection outlives a style edit: the cloud's samples are the same.
    h.app.run("pointcloud.edit", json!({"cloud": id, "point_size": 5})).unwrap();
    assert_eq!(all_indices(&mut h), taken);
    for bad in [
        json!({"action": "paint"}),
        json!({"action": "stroke", "pixels": [centre]}),
        json!({"action": "stroke", "cloud": id}),
        json!({"action": "stroke", "cloud": id, "pixels": [centre], "radius": 0}),
        json!({"action": "stroke", "cloud": id, "pixels": [centre], "mode": "xor"}),
        json!({"action": "indices", "limit": 0}),
        json!({"action": "stroke", "cloud": id, "pixels": [[-50.0, -50.0]]}),
    ] {
        assert_eq!(h.call("ui.cloudSelection", bad.clone())["ok"], json!(false), "{bad}");
    }
    h.app.run("pointcloud.edit", json!({"cloud": id, "visible": false})).unwrap();
    let r = h.call("ui.cloudSelection", json!({"action": "stroke", "cloud": id, "pixels": [centre]}));
    assert_eq!(r["ok"], json!(false), "a hidden cloud is not painted: {r}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn deleting_the_cloud_drops_its_selection_and_undo_finds_it_again() {
    let (mut h, id, dir) = scan("undo");
    let centre = screen(&mut h, [0.0, 0.0, 0.0]);
    let count = selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [centre], "radius": 30}))["count"].clone();
    assert!(count.as_u64().unwrap() > 0);
    h.app.run("pointcloud.delete", json!({"cloud": id})).unwrap();
    h.settle();
    assert_eq!(selection(&mut h, json!({}))["count"], json!(0));
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert_eq!(selection(&mut h, json!({}))["count"], count, "the same samples are back");
    // Moving the cloud keeps its samples, and so the selection; reloading its file drops it.
    h.app.run("pointcloud.edit", json!({"cloud": id, "matrix": [1, 0, 0, 5, 0, 1, 0, 0, 0, 0, 1, 0]})).unwrap();
    assert_eq!(selection(&mut h, json!({}))["count"], count);
    h.app.run("pointcloud.reload", json!({"cloud": id})).unwrap();
    h.settle();
    assert_eq!(selection(&mut h, json!({}))["count"], json!(0), "the reloaded samples are new ones");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_cut_face_hides_the_samples_behind_it() {
    let (mut h, id, dir) = scan("cap");
    // A block around both layers, cut at z = 5: from the top the cut face at z = 5 is what shows.
    h.app.run("solid.box", json!({"corner": [-15, -15, -30], "length": 30, "width": 30, "height": 40})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XY", "at": 5})).unwrap();
    h.settle();
    let centre = screen(&mut h, [0.0, 0.0, 0.0]);
    let r = selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [centre], "radius": 30}));
    assert_eq!(r["count"], json!(0), "inside the block, under its cut face: {r}");
    // Without the block, the cut alone hides nothing below it.
    h.app.run("edit.undo", json!({})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XY", "at": 5})).unwrap();
    h.settle();
    let r = selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [centre], "radius": 30}));
    assert!(r["count"].as_u64().unwrap() > 4, "{r}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_long_thin_stroke_leaves_no_gaps_and_a_new_unit_keeps_the_selection() {
    let (mut h, id, dir) = scan("thin");
    let (a, b) = (screen(&mut h, [-10.0, 0.0, 0.0]), screen(&mut h, [10.0, 0.0, 0.0]));
    selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [a, b], "radius": 2}));
    let taken = all_indices(&mut h);
    let row: Vec<u64> = (210..231).collect();
    assert!(row.iter().all(|i| taken.contains(i)), "every sample along the stroke's line: {taken:?}");
    // The file read in centimetres: the same samples, ten times as far apart.
    h.app.run("pointcloud.edit", json!({"cloud": id, "units": "cm"})).unwrap();
    h.settle();
    assert_eq!(all_indices(&mut h), taken);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_highlight_shows_only_selected_samples_the_view_shows() {
    let (mut h, id, dir) = scan("highlight");
    let centre = screen(&mut h, [0.0, 0.0, 0.0]);
    let count = selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [centre], "radius": 30}))["count"].as_u64().unwrap() as usize;
    let ctx = egui::Context::default();
    let shown = |h: &Harness| {
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let raw = h.app.session.doc.point_clouds.iter().find(|c| c.id == id).unwrap();
        super::visible_selected(&h.app, &proj, super::selection(&h.app).unwrap(), raw, &ctx).unwrap().len()
    };
    assert_eq!(shown(&h), count);
    // Filtered out, the selected samples stay selected but are not drawn.
    h.app.run("pointcloud.edit", json!({"cloud": id, "filters": [{"property": "x", "range": [11, 20]}]})).unwrap();
    h.settle();
    assert_eq!(shown(&h), 0);
    assert_eq!(selection(&mut h, json!({}))["count"], json!(count));
    // Under a plate, neither.
    h.app.run("pointcloud.edit", json!({"cloud": id, "filters": []})).unwrap();
    h.app.run("solid.box", json!({"corner": [-15, -15, 2], "length": 30, "width": 30, "height": 2})).unwrap();
    h.settle();
    assert_eq!(shown(&h), 0);
    let _ = std::fs::remove_dir_all(dir);
}

/// How many selected samples the highlight draws in the view as it is now.
fn highlighted(h: &Harness, id: ObjectId) -> usize {
    let ctx = egui::Context::default();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let raw = h.app.session.doc.point_clouds.iter().find(|c| c.id == id).unwrap();
    super::visible_selected(&h.app, &proj, super::selection(&h.app).unwrap(), raw, &ctx).unwrap().len()
}

#[test]
fn the_highlight_leaves_out_selected_samples_behind_the_front_of_the_scan() {
    let (mut h, id, dir) = scan("behind");
    // From the front the layer at z = -20 shows: a stroke along it takes some of its samples.
    h.call("ui.view", json!({"view": "front"}));
    h.settle();
    let (a, b) = (screen(&mut h, [-8.0, 0.0, -20.0]), screen(&mut h, [8.0, 0.0, -20.0]));
    selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [a, b], "radius": 4}));
    let taken = all_indices(&mut h);
    assert!(taken.iter().any(|i| *i >= 441), "the back layer, seen from the front: {taken:?}");
    assert_eq!(highlighted(&h, id), taken.len());
    // From the top the layer at z = 0 lies in front of it: those samples are not highlighted.
    h.call("ui.view", json!({"view": "top"}));
    h.settle();
    assert_eq!(highlighted(&h, id), taken.iter().filter(|i| **i < 441).count());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_drag_out_far_beyond_the_view_still_paints_its_whole_path_in_it() {
    let (mut h, _, dir) = scan("far");
    if let Some(p) = h.app.tree.cloud_panel.as_mut() {
        p.brush.radius = 2.0;
    }
    let [x0, y0] = screen(&mut h, [-10.0, 0.0, 0.0]);
    // One move a million points long: spread over it, the dabs would miss most samples.
    h.call("ui.drag", json!({"x0": x0, "y0": y0, "x1": x0 + 1.0e6, "y1": y0, "steps": 1}));
    h.settle();
    let taken = all_indices(&mut h);
    assert!((210..231).all(|i| taken.contains(&i)), "every sample along the drag's line in the view: {taken:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_waiting_stroke_keeps_every_place_it_went_in_order() {
    use egui::Pos2;
    // Small turns near the brush's edge, many times over: every place waits, none is let go, so
    // the stroke is painted exactly as drawn once the index is ready.
    let path: Vec<Pos2> = (0..10_000).map(|k| Pos2::new((k / 2) as f32, if k % 2 == 0 { 0.0 } else { 6.0 })).collect();
    let mut w = None;
    for (k, at) in path.iter().enumerate() {
        w = Some(super::Waiting::then(w, None, *at, k > 0).unwrap());
    }
    let w = w.unwrap();
    assert_eq!(w.steps.iter().map(|s| s.0).collect::<Vec<_>>(), path);
    assert!(!w.steps[0].1 && w.steps.iter().skip(1).all(|s| s.1), "the first starts the stroke, the rest join it");
}

#[test]
fn a_waiting_stroke_paints_as_drawn_and_stops_where_its_queue_is_full() {
    use egui::Pos2;
    let (mut h, id, dir) = scan("waiting");
    if let Some(p) = h.app.tree.cloud_panel.as_mut() {
        p.brush.radius = 2.0;
    }
    // A zig-zag across the middle row whose turns lie at the brush's edge.
    let mut pixels = Vec::new();
    for k in 0..=20 {
        let [x, y] = screen(&mut h, [f64::from(k) - 10.0, 0.0, 0.0]);
        pixels.push([x, y + if k % 2 == 0 { -1.5 } else { 1.5 }]);
    }
    let drawn = {
        selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": pixels, "radius": 2}));
        let drawn = all_indices(&mut h);
        selection(&mut h, json!({"action": "clear"}));
        drawn
    };
    assert!((210..231).all(|i| drawn.contains(&i)), "{drawn:?}");
    // The same places waiting for an index, then as many more as may wait: another stroke, far
    // out of the view, which paints nothing.
    let mut w = None;
    for (k, [x, y]) in pixels.iter().enumerate() {
        w = Some(super::Waiting::then(w, None, Pos2::new(*x as f32, *y as f32), k > 0).unwrap());
    }
    let mut w = w.unwrap();
    let mut joined = false;
    while !w.full() {
        w = super::Waiting::then(Some(w), None, Pos2::new(-1.0e5, -1.0e5), joined).unwrap();
        joined = true;
    }
    // Full: a place over the top row is refused, and the queue is left as it was.
    let top = screen(&mut h, [0.0, 10.0, 0.0]);
    let before = w.clone();
    let w = super::Waiting::then(Some(w), None, Pos2::new(top[0] as f32, top[1] as f32), true).unwrap_err();
    assert_eq!(w, before);
    // Painted once the index is ready: exactly what the stroke drawn at once takes.
    let rect = h.app.viewport.rect.unwrap();
    let proj = crate::viewport::projection(&h.app, rect);
    assert!(super::paint_waiting(&mut h.app, &proj, id, w, 2.0, false, None).is_none(), "nothing still waits");
    assert_eq!(all_indices(&mut h), drawn);
    let _ = std::fs::remove_dir_all(dir);
}

/// How many dots the highlight drew in the last frame.
fn drawn_highlight() -> Option<usize> {
    super::HIGHLIGHT.with_borrow(|h| h.as_ref().map(|h| h.dots.len()))
}

#[test]
fn hiding_or_showing_a_body_redraws_the_highlight_without_moving_the_view() {
    let (mut h, id, dir) = scan("reveal");
    // The right half selected, then covered by a plate: its highlight is hidden.
    let right = screen(&mut h, [5.0, 0.0, 0.0]);
    let count = selection(&mut h, json!({"action": "stroke", "cloud": id, "pixels": [right], "radius": 20}))["count"].as_u64().unwrap() as usize;
    assert!(count > 4);
    h.app.run("solid.box", json!({"corner": [0.5, -12, 2], "length": 12, "width": 24, "height": 2})).unwrap();
    h.settle();
    assert_eq!(drawn_highlight(), Some(0), "under the plate");
    let plate = crate::open_meshing::shown_world(&h.app).bodies.last().unwrap().name.clone();
    // Hidden in the Browser, with the camera where it was: the dots behind it show.
    h.app.run("browser.visibility", json!({"visible": false, "items": [plate]})).unwrap();
    h.settle();
    assert_eq!(drawn_highlight(), Some(count), "the plate hidden");
    h.app.run("browser.visibility", json!({"visible": true, "items": [plate]})).unwrap();
    h.settle();
    assert_eq!(drawn_highlight(), Some(0), "the plate shown again");
    let _ = std::fs::remove_dir_all(dir);
}
