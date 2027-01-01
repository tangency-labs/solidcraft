//! Where each reading of the design runs. A command that only reads
//! ([`solidcraft_engine::control_pending::command_reads_only`]) and runs on the window thread
//! holds the window until it is done: `inspect.where_used` froze it for 14 to 21 s a call because
//! nobody had put it on a copy. Every reading is now classed: read on a copy off the window thread
//! ([`crate::control_job::copy_read_for`], the list `READ_ON_A_COPY` in `control_job.rs`), or kept
//! on the window thread in [`ON_THE_WINDOW`] with the reason. A new reading classed nowhere fails
//! here.

use std::time::Duration;

use serde_json::{Value, json};

use crate::control::ControlRequest;
use crate::control_job::{JobTarget, copy_read_for};
use crate::scenario::Harness;

/// Readings that stay on the window thread, each with why. Reading on a copy suits a command
/// that reads the session and nothing else and can take long; these change what the window
/// shows, read what a copy has not (the view, the file, the render jobs, the open drawing), or
/// only list records.
const ON_THE_WINDOW: &[(&str, &str)] = &[
    // What the viewport shows: the window's own state, which a copy would set for nobody.
    ("inspect.accessibility", "turns a surface analysis on in the view"),
    ("inspect.analysis", "turns the surface analysis on or off in the view"),
    ("inspect.colored_components", "turns component colours on or off in the view"),
    ("inspect.continuity", "shows the continuity analysis in the view"),
    ("inspect.control_net", "shows control nets in the view"),
    ("inspect.curvature_comb", "shows a curvature comb in the view"),
    ("inspect.curvature_map", "turns a surface analysis on in the view"),
    ("inspect.draft", "turns a surface analysis on in the view"),
    ("inspect.environment_map", "turns a surface analysis on in the view"),
    ("inspect.isocurve", "shows isocurves in the view"),
    ("inspect.overhang", "turns a surface analysis on in the view"),
    ("inspect.section", "cuts the view with a section"),
    ("inspect.section.delete", "deletes a saved section view"),
    ("inspect.section.rename", "renames a saved section view"),
    ("inspect.section.save", "saves the section shown"),
    ("inspect.section.show", "shows a saved section view"),
    ("inspect.surface_types", "turns surface type colours on or off in the view"),
    ("inspect.thickness", "turns the thickness analysis on in the view, measured by the app's own worker"),
    ("inspect.weld_check", "turns the weld check colours on or off in the view"),
    ("inspect.zebra", "turns a surface analysis on in the view"),
    // What a copy has not.
    ("component.links", "resolves linked files against the design's file path, which a copy has not"),
    ("doc.info", "reads the design's file, which a copy has not"),
    ("inspect.section.list", "lists the section views shown, which a copy has not"),
    ("view.camera", "reads the window camera, which a copy has not"),
    ("view.status_items", "reads the status bar's items, which a copy has not"),
    ("inspect.overhang.report", "at most 64 bodies and 10 000 faces; fills the build plate cache the overhang view reuses"),
    ("inspect.compare_picture", "writes an overlay picture when given `overlay`"),
    ("render.backends", "reads the app's renderers, not the design"),
    ("render.hdr.inspect", "reads a render resource, not the design's geometry"),
    ("render.library.list", "lists the render library"),
    ("render.lights.list", "lists the render lights"),
    ("render.settings.get", "reads the render settings"),
    ("render.status", "reads the window's render jobs, which a copy has not"),
    ("render.texture.list", "lists the render textures"),
    // Bounded readings of one item, or of what the evaluation already holds (an `engine.execute`
    // of a `model.*` command has its evaluation computed ahead on a copy).
    ("inspect.control_net_check", "one face's control net"),
    ("inspect.face_kernel_info", "one face"),
    ("inspect.tolerance_stack", "arithmetic over the given contributors"),
    ("model.body_features", "walks the evaluated timeline's bodies, no geometry computed"),
    ("model.control_net", "one face's control net"),
    ("model.threads", "lists the threads the evaluation holds"),
    ("frame.end_plate.inspect", "one end plate's record"),
    ("material.inspect", "one material's record"),
    ("timeline.inspect", "one feature's definition"),
    ("sketch.inspect", "one sketch's records"),
    ("annotation.datum.inspect", "one annotation's record"),
    ("annotation.frame.inspect", "one annotation's record"),
    ("form.prototype.inspect", "the form prototype's record"),
    // Lists of records, catalogs and settings: nothing computed.
    ("annotation.datum_system.list", "groups saved datum references and lists their frames without reading geometry"),
    ("annotation.list", "lists records"),
    ("annotation.plane.list", "lists records"),
    ("appearance.list", "lists records"),
    ("assembly.clash_review.list", "lists records"),
    ("assembly.intended_contact.list", "lists records"),
    ("bend_note.list", "lists records"),
    ("browser.find", "searches browser item names in document records, bounded with no geometry computed"),
    ("component.list", "lists records"),
    ("contact.list", "lists records"),
    ("design_notes.list", "lists records"),
    ("document.list", "lists the open designs, which a copy has not"),
    ("document.revision", "reads a counter"),
    ("engine.commands", "lists the commands"),
    ("engine.describe", "describes one command and its schemas"),
    ("explode.list", "lists records"),
    ("file.apps", "asks the system, not the design"),
    ("file.list", "lists a folder on disk, not the design"),
    ("file.slicers", "asks the system, not the design"),
    ("frame.profile.list", "lists a catalog"),
    ("generator.list", "lists records"),
    ("library.entry.list", "lists a library"),
    ("library.inspect", "reads a library"),
    ("library.places.list", "lists the library places"),
    ("markup.list", "lists records"),
    ("material.list", "lists a catalog"),
    ("motion.list", "lists records"),
    ("named_selection.list", "lists records"),
    ("note.list", "lists records"),
    ("panel.list", "lists the design's panels and their kinds"),
    ("parameters.list", "lists records"),
    ("plugin.list", "lists the plugins"),
    ("pointcloud.list", "lists records"),
    ("route.list", "lists records"),
    ("settings.profile.list", "lists the settings profiles"),
    ("storage.list", "lists a plugin's storage"),
    ("tab.layout.list", "lists the window's layouts"),
    ("tab.view.list", "lists the window's views"),
    ("tab.window.list", "lists the window's windows"),
    ("view.list", "lists records"),
    ("weld.library.list", "lists the weld library"),
    ("weld.procedure.list", "lists records"),
    // The open drawing's records: nothing drawn.
    ("drawing.auto_center_mark.inspect", "one drawing record"),
    ("drawing.balloon.inspect", "one drawing record"),
    ("drawing.center_circle.inspect", "one drawing record"),
    ("drawing.center_line.inspect", "one drawing record"),
    ("drawing.center_mark.inspect", "one drawing record"),
    ("drawing.dimension.inspect", "one drawing record"),
    ("drawing.fill.inspect", "one drawing record"),
    ("drawing.gdt.datum.inspect", "one drawing record"),
    ("drawing.gdt.frame.inspect", "one drawing record"),
    ("drawing.inspect", "the drawing's records"),
    ("drawing.list", "lists the drawings"),
    ("drawing.manual_weld.inspect", "one drawing record"),
    ("drawing.note.inspect", "one drawing record"),
    ("drawing.pattern.inspect", "one drawing record"),
    ("drawing.sketch.inspect", "one drawing record"),
    ("drawing.symbol.placed.inspect", "one drawing record"),
    ("drawing.table.inspect", "one drawing record"),
    ("drawing.template.list", "lists the drawing templates"),
    ("drawing.view.inspect", "one drawing record"),
];

fn read_on_a_copy(session: &solidcraft_engine::Session, id: &str) -> bool {
    let (req, _reply) = ControlRequest::new("engine.execute", json!({"command": id, "params": {}}));
    copy_read_for(session, &req).is_some()
}

#[test]
fn every_reading_runs_on_a_copy_or_says_why_it_stays_on_the_window() {
    let session = solidcraft_engine_app::session();
    let mut readings: Vec<&str> =
        solidcraft_engine_app::command_specs().iter().map(|c| c.id).filter(|id| solidcraft_engine::control_pending::command_reads_only(id)).collect();
    readings.sort_unstable();
    readings.dedup();
    assert!(readings.len() > 100, "the registry's readings: {readings:?}");
    let kept = |id: &str| ON_THE_WINDOW.iter().any(|(k, _)| *k == id);

    let unclassed: Vec<&str> = readings.iter().copied().filter(|id| !read_on_a_copy(&session, id) && !kept(id)).collect();
    assert!(
        unclassed.is_empty(),
        "these commands only read the design and run on the window thread, which they hold until done: add each to READ_ON_A_COPY \
         (control_job.rs) when it reads the session and nothing else, or to ON_THE_WINDOW here with the reason it stays: {unclassed:?}"
    );
    let both: Vec<&str> = ON_THE_WINDOW.iter().map(|(id, _)| *id).filter(|id| read_on_a_copy(&session, id)).collect();
    assert!(both.is_empty(), "read on a copy now: take them out of ON_THE_WINDOW: {both:?}");
    let stale: Vec<&str> = ON_THE_WINDOW.iter().map(|(id, _)| *id).filter(|id| !readings.contains(id)).collect();
    assert!(stale.is_empty(), "not a registered reading any more (renamed, gone, or no longer read-only): {stale:?}");
    let mut ids: Vec<&str> = ON_THE_WINDOW.iter().map(|(id, _)| *id).collect();
    ids.sort_unstable();
    let listed = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), listed, "a command listed twice in ON_THE_WINDOW");
    assert!(ON_THE_WINDOW.iter().all(|(_, why)| !why.trim().is_empty()), "each reading kept on the window says why");
}

/// A reply without its times (`ms`, `*_ms`), which differ from one run to the next.
fn untimed(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            Value::Object(o.iter().filter(|(k, _)| *k != "ms" && !k.ends_with("_ms")).map(|(k, v)| (k.clone(), untimed(v))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(untimed).collect()),
        _ => v.clone(),
    }
}

/// Two parts, the second turning on the first, in a design whose history is short and that no
/// view placed yet: a design just opened.
fn a_hinge_just_opened() -> solidcraft_engine::Session {
    let mut s = solidcraft_engine_app::session();
    for (id, params) in [
        ("component.create", json!({"name": "Base", "grounded": true})),
        ("solid.box", json!({"length": 10, "width": 10, "height": 10})),
        ("component.activate", json!({"component": "root"})),
        ("component.create", json!({"name": "Door"})),
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]})),
        ("component.activate", json!({"component": "root"})),
        ("joint.as_built", json!({"type": "revolute", "name": "Hinge", "a": "Base", "b": "Door"})),
    ] {
        s.execute(id, &params).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let opened = solidcraft_engine::Session::opened((*s.doc).clone(), None);
    assert!(opened.undo.is_empty() && opened.cached_world_state().is_none(), "not placed yet");
    opened
}

/// `joint.list` and `joint.inspect` solve every joint of the design: 22 s on the window thread
/// for a large assembly just opened. They are answered from a copy, as on the window.
#[test]
fn joints_are_listed_and_inspected_from_a_copy_as_on_the_window() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = false;
    h.app.session = a_hinge_just_opened();
    let hinge = h.app.session.doc.assembly.joints.first().map(|j| j.id).unwrap();
    h.app.session.visibility.hidden_joints.push(hinge);
    for (id, params) in [
        ("joint.list", json!({})),
        ("joint.list", json!({"quiet": true, "summary": true})),
        ("joint.inspect", json!({})),
        ("joint.inspect", json!({"joint": "Hinge"})),
    ] {
        let here = h.app.session.execute(id, &params).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(here["joints"][0]["visible"], false, "{here}");
        let doc = h.app.session.doc.clone();
        let (req, reply) = ControlRequest::new("engine.execute", json!({"command": id, "params": params}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none(), "{id} left the window thread");
        let mut beside = None;
        for _ in 0..3000 {
            h.app.poll_control_jobs(&h.ctx);
            beside = reply.try_recv().ok();
            if beside.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let beside = beside.unwrap_or_else(|| panic!("{id} answered"));
        assert_eq!(beside["ok"], true, "{id}: {beside}");
        assert_eq!(untimed(&beside["result"]), untimed(&here), "{id}");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "{id} left the design as it was");
    }
}

/// A reading left on the window thread does not place the parts of a design no view placed yet,
/// only to know whether the view has a first body to fit.
#[test]
fn a_reading_behind_another_tab_places_no_part() {
    let mut s = a_hinge_just_opened();
    let feature = s.doc.features.first().map(|f| f.id).unwrap();
    for (id, params) in [("component.list", json!({})), ("timeline.inspect", json!({"feature": feature})), ("joint.list", json!({}))] {
        crate::control::tests::run_behind(&mut s, id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(s.cached_world_state().is_none(), "{id} placed the parts");
    }
}

/// A pick is compared with a checkpoint on a copy that has that checkpoint, and answers as on the
/// window.
#[test]
fn a_pick_read_at_a_checkpoint_is_answered_from_a_copy_as_on_the_window() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = false;
    for (id, params) in [
        ("sketch.create", json!({"plane": "XY", "name": "Outline"})),
        ("sketch.line", json!({"points": [[0, 0], [100, 0], [100, 40], [60, 40], [60, 70], [0, 70]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "Outline", "distance": 15, "operation": "new_body"})),
        ("solid.fillet", json!({"edges": [[100, 40, 7]], "radius": 5, "name": "Round"})),
    ] {
        h.app.run(id, params).unwrap();
    }
    let checkpoint = h.app.session.checkpoint();
    // The step whose corner was rounded goes, so the fillet fails.
    for (id, params) in [
        ("sketch.edit", json!({"sketch": "Outline"})),
        ("sketch.delete", json!({"entities": ["l2", "l3", "l4", "l5"]})),
        ("sketch.line", json!({"points": ["l1.end", [100, 70], "l6.start"]})),
        ("sketch.finish", json!({})),
    ] {
        h.app.run(id, params).unwrap();
    }
    let id = "timeline.inspect_pick";
    let params = json!({"feature": "Round", "index": 0, "checkpoint": checkpoint});
    let here = h.app.run(id, params.clone()).unwrap();
    assert_eq!(here["checkpoint"], checkpoint);
    let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());
    let (req, reply) = ControlRequest::new("engine.execute", json!({"command": id, "params": params}));
    assert!(copy_read_for(&h.app.session, &req).is_some(), "read on a copy");
    assert!(req.ticket.take());
    assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none(), "left the window thread");
    let beside = (0..3000)
        .find_map(|_| {
            h.app.poll_control_jobs(&h.ctx);
            let answer = reply.try_recv().ok();
            if answer.is_none() {
                std::thread::sleep(Duration::from_millis(10));
            }
            answer
        })
        .expect("answered");
    assert_eq!(beside["ok"], true, "{beside}");
    assert_eq!(untimed(&beside["result"]), untimed(&here));
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    assert_eq!(history, h.app.session.undo.len());
}

/// The long readings an agent sent alone ran on the window thread (`inspect.compare` cuts two
/// bodies one from the other, `inspect.classify_points` is called for points by the thousand):
/// they are read on a copy now, the window's design untouched, and answer as on the window. A
/// comparison asked to colour its faces changes the design, and still runs here.
#[test]
fn long_readings_sent_alone_are_answered_from_a_copy_as_on_the_window() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    // Off: only a reading on a copy leaves the window thread.
    h.app.preferences.agent_off_thread = false;
    for (id, params) in [
        ("solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "A"})),
        ("solid.move", json!({"bodies": ["A"], "translate": [0, 0, 0], "copy": true})),
        ("solid.box", json!({"length": 10, "width": 8, "height": 0.5, "corner": [10, 10, 9.5], "operation": "cut", "targets": ["A (2)"]})),
        ("measurement.add", json!({"value": "area", "items": [{"type": "face", "body": "A (2)", "at": [5, 5, 10]}]})),
        ("measurement.add", json!({"value": "volume", "items": [{"type": "body", "body": "A (2)"}]})),
    ] {
        h.app.run(id, params).unwrap();
    }
    let readings = [
        ("inspect.check_body", json!({"tiny_mm": 1})),
        ("inspect.compare", json!({"a": "A", "b": "A (2)"})),
        ("inspect.classify_points", json!({"body": "A", "points": [[20, 15, 5], [100, 100, 100]]})),
        ("inspect.hole_stacks", json!({})),
        ("inspect.fastener_rationalize", json!({})),
        ("inspect.installation_steps", json!({"supports": [{"name": "jack"}], "steps": [{"action": "place_support", "supports": ["jack"]}]})),
        ("inspect.minimum_radius", json!({})),
        ("inspect.silhouette", json!({"rows": 32})),
        ("inspect.section.curves", json!({"bodies": ["A", "A (2)"], "planes": [{"plane": "XY", "at": 5}]})),
        ("inspect.section.measure", json!({"plane": "XY", "at": 5})),
        ("measurement.list", json!({})),
    ];
    for (id, params) in readings {
        let here = h.app.run(id, params.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
        let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());
        let (req, reply) = ControlRequest::new("engine.execute", json!({"command": id, "params": params}));
        assert!(copy_read_for(&h.app.session, &req).is_some(), "{id} is read on a copy");
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none(), "{id} left the window thread");
        let mut beside = None;
        for _ in 0..3000 {
            h.app.poll_control_jobs(&h.ctx);
            beside = reply.try_recv().ok();
            if beside.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let beside = beside.unwrap_or_else(|| panic!("{id} answered"));
        assert_eq!(beside["ok"], true, "{id}: {beside}");
        assert_eq!(untimed(&beside["result"]), untimed(&here), "{id}");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "{id} left the design as it was");
        assert_eq!(history, h.app.session.undo.len(), "{id}");
    }
    let (coloured, _reply) =
        ControlRequest::new("engine.execute", json!({"command": "inspect.compare", "params": {"a": "A", "b": "A (2)", "color": true}}));
    assert!(copy_read_for(&h.app.session, &coloured).is_none(), "colouring the faces is a change of the design: it runs here");
}

/// `pointcloud.deviation` finds the closest point on a body's exact faces for up to two million
/// scanned points, and an agent's call held the window until it was done. A scan mesh and a cloud
/// are measured on a copy, as on the window: with the points a filter leaves out, with the Point
/// Clouds folder hidden, and where a drag shows the body meanwhile.
#[test]
fn a_scan_is_measured_against_a_body_on_a_copy_as_on_the_window() {
    let mut h = Harness::new();
    let dir = h.dir.clone();
    let file = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_string_lossy().to_string()
    };
    let scan = file("scan.obj", "v 2 2 10.5\nv 8 2 9.75\nv 2 8 10\nf 1 2 3\n");
    let cloud = file(
        "cloud.ply",
        "ply\nformat ascii 1.0\nelement vertex 2\nproperty float x\nproperty float y\nproperty float z\nend_header\n5 5 10.5\n5 5 12\n",
    );
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    // Off: only a reading on a copy leaves the window thread.
    h.app.preferences.agent_off_thread = false;
    let s = &mut h.app.session;
    s.execute("component.create", &json!({"name": "Part"})).unwrap();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Box"})).unwrap();
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    let part = s.doc.occurrences.first().map(|o| (o.id, o.transform)).unwrap();
    let mesh = s.execute("file.insert_mesh", &json!({"path": scan, "units": "mm"})).unwrap()["bodies"][0].clone();
    s.execute("pointcloud.insert", &json!({"path": cloud, "name": "Cloud", "units": "mm"})).unwrap();
    s.execute("pointcloud.edit", &json!({"cloud": "Cloud", "filters": [{"property": "z", "range": [0, 11]}]})).unwrap();
    let folder = solidcraft_engine::view::POINT_CLOUDS_FOLDER.to_string();
    for (params, hidden, dragged, sampled, max) in [
        (json!({"mesh": mesh, "body": "Box", "per_point": true}), false, false, 3, Some(0.5)),
        (json!({"cloud": "Cloud", "body": "Box"}), false, false, 2, Some(2.0)),
        (json!({"cloud": "Cloud", "body": "Box", "shown_only": true}), false, false, 1, Some(0.5)),
        (json!({"cloud": "Cloud", "body": "Box", "shown_only": true}), true, false, 0, None),
        // The box is shown 10 mm lower: the scan's highest vertex is 10.5 mm above it.
        (json!({"mesh": mesh, "body": "Box"}), false, true, 3, Some(10.5)),
    ] {
        let s = &mut h.app.session;
        s.visibility.hidden_folders.retain(|f| *f != folder);
        if hidden {
            s.visibility.hidden_folders.push(folder.clone());
        }
        s.drag_preview = dragged.then(|| {
            let (id, mut pose) = part;
            pose[3][2] -= 10.0;
            solidcraft_engine::DragPreview { design: s.doc.clone(), moves: [(id, pose)].into() }
        });
        let here = s.execute("pointcloud.deviation", &params).unwrap_or_else(|e| panic!("{params}: {e}"));
        assert_eq!(here["sampled"], sampled, "{params}: {here}");
        assert_eq!(here["max_abs_mm"].as_f64().map(|d| (d * 1e6).round() / 1e6), max, "{params}: {here}");
        let (doc, history) = (s.doc.clone(), s.undo.len());
        let (req, reply) = ControlRequest::new("engine.execute", json!({"command": "pointcloud.deviation", "params": params}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none(), "{params} left the window thread");
        let mut beside = None;
        for _ in 0..3000 {
            h.app.poll_control_jobs(&h.ctx);
            beside = reply.try_recv().ok();
            if beside.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let beside = beside.unwrap_or_else(|| panic!("{params} answered"));
        assert_eq!(beside["ok"], true, "{params}: {beside}");
        assert_eq!(untimed(&beside["result"]), untimed(&here), "{params}");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "the design is as it was");
        assert_eq!(history, h.app.session.undo.len(), "{params}");
    }
}
