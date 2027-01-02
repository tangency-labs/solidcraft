//! Feature windows choose Join, New Body or Cut from what their material does (#6901).

use std::time::{Duration, Instant};

use cad_values::Vec3;
use serde_json::json;

use super::{CUT, JOIN, NEW, cut_ahead};
use crate::dialogs::Kind;
use crate::scenario::Harness;

/// A 10 mm cube at the origin, named `Base`.
fn cube() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"})).unwrap();
    h
}

fn rect_sketch(h: &mut Harness, p0: [f64; 2], p1: [f64; 2]) {
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": p0, "p1": p1})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
}

/// Frames until the window's check for its current inputs is in. A test sets the window's fields
/// directly, so one frame runs first: until the window has drawn a frame with them, `pending` and
/// `busy` still describe the inputs before (as `extrude_auto_to_object_tests` does).
fn checked(h: &mut Harness) {
    h.frames(1);
    let began = Instant::now();
    while (h.app.op_check.busy() || h.app.dialog.as_ref().is_some_and(|d| d.op_auto.pending)) && began.elapsed() < Duration::from_secs(60) {
        h.frames(1);
        std::thread::sleep(Duration::from_millis(1));
    }
    h.frames(2);
}

fn op(h: &mut Harness) -> usize {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(
            Kind::Extrude { operation, .. }
            | Kind::Revolve { operation, .. }
            | Kind::Sweep { operation, .. }
            | Kind::Primitive { operation, .. }
            | Kind::Loft { operation, .. },
        ) => *operation,
        other => panic!("a feature window: {other:?}"),
    }
}

/// Select the operation through its bound field, including reselecting the displayed option.
fn pick(h: &mut Harness, to: usize) {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use solidcraft_ui_intent::form::{Element, Field};

    struct Select(usize);
    impl ToolBody for Select {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            assert_eq!(fields.len(), 1);
            let field = fields.into_iter().next().unwrap();
            let Element::Choice { selected, picked: Some(picked), options, .. } = field.element else { panic!("operation choice") };
            assert!(self.0 < options.len());
            *selected = self.0;
            *picked = true;
        }
    }

    let d = h.app.dialog.as_mut().unwrap();
    let value = match &mut d.kind {
        Kind::Pipe { operation, .. } | Kind::Surface(crate::dialogs_surface::Surf::Thicken { operation, .. }) => operation,
        kind => super::operation(kind).unwrap(),
    };
    assert!(super::op_row(&mut Select(to), "operation", value, &mut d.op_auto));
}

fn bodies(h: &Harness) -> Vec<String> {
    h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

fn ok(h: &mut Harness) {
    h.step(&json!({"key": "Enter"})).unwrap();
    checked(h);
    let began = Instant::now();
    while h.app.dialog.is_some() && began.elapsed() < Duration::from_secs(60) {
        h.frames(1);
    }
    assert!(h.app.dialog.is_none(), "OK closes the window");
}

#[test]
fn an_extrude_apart_is_a_new_body_and_one_touching_joins() {
    for (p0, p1, want) in [([30.0, 0.0], [40.0, 10.0], NEW), ([10.0, 0.0], [20.0, 10.0], JOIN), ([10.0, 5.0], [20.0, 15.0], JOIN)] {
        let mut h = cube();
        rect_sketch(&mut h, p0, p1);
        h.step(&json!({"start": "solid.extrude"})).unwrap();
        checked(&mut h);
        assert_eq!(op(&mut h), want, "{p0:?}–{p1:?}");
        // A Join the check evaluated is OK's: it isn't computed again.
        let cmds = h.app.dialog.as_ref().and_then(|d| crate::dialogs::apply_commands(&h.app, d).ok()).unwrap_or_default();
        assert_eq!(h.app.op_check.joined_for(&cmds, h.app.session.revision).is_some(), want == JOIN, "{p0:?}–{p1:?}");
        ok(&mut h);
        assert_eq!(bodies(&h).len(), if want == NEW { 2 } else { 1 }, "{p0:?}–{p1:?}");
    }
}

#[test]
fn with_the_preference_off_the_window_keeps_its_operation() {
    assert!(serde_json::from_value::<crate::prefs::Prefs>(json!({})).unwrap().auto_operation, "on for saved settings without it");
    let mut h = cube();
    h.app.preferences.auto_operation = false;
    rect_sketch(&mut h, [30.0, 0.0], [40.0, 10.0]);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    checked(&mut h);
    assert_eq!(op(&mut h), JOIN, "Extrude keeps its own Join, as before");
    // The Join it keeps is evaluated ahead all the same, for OK to take (T-4536).
    let cmds = h.app.dialog.as_ref().and_then(|d| crate::dialogs::apply_commands(&h.app, d).ok()).unwrap_or_default();
    assert!(h.app.op_check.joined_for(&cmds, h.app.session.revision).is_some());
    ok(&mut h);
    assert_eq!(bodies(&h).len(), 1, "the Join apart makes one body in two pieces");
}

/// #29393: a Cut that keeps the material it removes, from a circle on the side of a cube. The
/// window first joins outward; Reverse Direction, Cut and Keep Removed Material follow, as a
/// person sets them. Every check and preview runs the cut as a Join or a New Body, which keeps
/// nothing: they drop Keep Removed Material instead of showing its refusal. The 2 mm circle,
/// 4 deep, takes π × 2² × 4 = 50.27 mm³ out of the cube as a body of its own.
#[test]
fn a_cut_that_keeps_what_it_removes_is_checked_without_an_error() {
    let mut h = cube();
    h.app.run("sketch.create", json!({"plane": {"face": [10, 5, 5]}, "project_edges": false})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [5, 5], "diameter": 4})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    checked(&mut h);
    // The window's error, and the preview's once it has finished.
    let errors = |h: &mut Harness, step: &str| {
        h.frames_after_preview(2);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!((&d.error, &h.app.preview.error), (&None, &None), "{step}");
    };
    errors(&mut h, "open");
    if let Some(Kind::Extrude { distance, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *distance = "4 mm".into();
    }
    checked(&mut h);
    h.step(&json!({"widget": "Reverse direction"})).unwrap();
    checked(&mut h);
    errors(&mut h, "reversed");
    pick_extrude(&mut h, CUT);
    checked(&mut h);
    errors(&mut h, "cut");
    h.step(&json!({"widget": tr!("ui.cut_keep_removed")})).unwrap();
    checked(&mut h);
    errors(&mut h, "keep");
    assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("keep_removed"), Some(&json!(true)));
    ok(&mut h);
    assert_eq!(bodies(&h).len(), 2, "{:?}", bodies(&h));
    let state = h.app.session.model.state();
    let kept = state.bodies.iter().find(|b| b.name != "Base").unwrap();
    let volume = kept.measure().unwrap().volume;
    assert!((volume - std::f64::consts::PI * 16.0).abs() < 1e-3, "{volume}");
}

/// #29393: every window whose feature cuts with a tool of its own offers Keep Removed Material in
/// its Options while the operation is Cut, below the Name and Body Name rows, reopens with it
/// ticked, and drops it once switched to Join. A Box, Revolve, Pipe, Coil, Sweep and Thicken, each a
/// cut named Tool into the cube.
#[test]
fn cut_windows_offer_keep_removed_material_in_their_options() {
    use serde_json::Value;
    let checkbox = |h: &Harness| {
        let label = tr!("ui.cut_keep_removed");
        h.output.accesskit_update.as_ref().unwrap().nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::CheckBox && n.label() == Some(label))
    };
    let keep = json!({"operation": "cut", "targets": ["Base"], "keep_removed": true, "name": "Tool"});
    let with = |p: Value| {
        let mut p = p;
        p.as_object_mut().unwrap().extend(keep.as_object().unwrap().clone());
        p
    };
    let cases: Vec<(&str, Vec<(&str, Value)>)> = vec![
        ("box", vec![("solid.box", with(json!({"corner": [5, 5, 5], "length": 10, "width": 10, "height": 10})))]),
        (
            "revolve",
            vec![
                ("sketch.create", json!({"plane": "XZ", "name": "Ring"})),
                ("sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [4, 4]})),
                ("sketch.finish", json!({})),
                ("solid.revolve", with(json!({"sketch": "Ring", "axis": "Z"}))),
            ],
        ),
        (
            "pipe",
            vec![
                ("sketch.create", json!({"plane": "XY", "name": "Path"})),
                ("sketch.line", json!({"points": [[-5, 5], [15, 5]], "ids": ["l1"]})),
                ("sketch.finish", json!({})),
                ("solid.pipe", with(json!({"path_sketch": "Path", "path": ["l1"], "diameter": 4}))),
            ],
        ),
        ("coil", vec![("solid.coil", with(json!({"diameter": 8, "revolutions": 1, "pitch": 4, "section_size": 1})))]),
        (
            "sweep",
            vec![
                ("sketch.create", json!({"plane": "XY", "name": "Profile"})),
                ("sketch.circle.center", json!({"center": [5, 5], "radius": 2})),
                ("sketch.finish", json!({})),
                ("sketch.create", json!({"plane": "XZ", "offset": "5 mm", "name": "Path"})),
                ("sketch.line", json!({"points": [[5, 0], [5, -15]], "ids": ["l1"]})),
                ("sketch.finish", json!({})),
                ("solid.sweep", with(json!({"sketch": "Profile", "path_sketch": "Path", "path": ["l1"]}))),
            ],
        ),
        (
            "thicken",
            vec![
                ("sketch.create", json!({"plane": "XY", "name": "S"})),
                ("sketch.line", json!({"points": [[5, -5], [5, 15]], "ids": ["l1"]})),
                ("sketch.finish", json!({})),
                ("surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 10, "body_name": "Sheet"})),
                ("surface.thicken", with(json!({"bodies": ["Sheet"], "thickness": 1}))),
            ],
        ),
    ];
    for (what, commands) in cases {
        let mut h = cube();
        for (command, p) in commands {
            h.app.run(command, p).unwrap_or_else(|e| panic!("{what}: {command}: {e}"));
        }
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Tool"}})).unwrap();
        h.frames(4);
        assert!(checkbox(&h), "{what}: Keep Removed Material in its Options");
        // The Options section ends the form: the Name and Body Name rows stay above it, not in it,
        // a coil's too, whose own options share the section (#29701).
        let y = |row: &str| crate::scenario::rect_of(&format!("dialog:row:{row}")).map(|r| r.min.y);
        let keep = y("ui.cut_keep_removed").unwrap();
        for row in ["Name", "ui.body_name"] {
            assert!(y(row).is_none_or(|above| above < keep), "{what}: {row} above the Options");
        }
        assert!(y("Name").is_some(), "{what}: the feature's Name row");
        assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("keep_removed"), Some(&json!(true)), "{what}");
        match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(
                Kind::Primitive { operation, .. }
                | Kind::Revolve { operation, .. }
                | Kind::Sweep { operation, .. }
                | Kind::Pipe { operation, .. }
                | Kind::Surface(crate::dialogs_surface::Surf::Thicken { operation, .. }),
            ) => *operation = JOIN,
            other => panic!("{what}: {other:?}"),
        }
        h.frames(3);
        assert!(!checkbox(&h), "{what}: only a cut offers it");
        let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert!(cmds.iter().all(|(_, p)| p.get("keep_removed").is_none() && p["params"].get("keep_removed").is_none()), "{what}: {cmds:?}");
    }
}

/// #29701: in Extrude, Sweep and Coil the Name and Body Name rows stand above the Options and
/// Advanced sections, not under the last of them, where they looked part of it (and of nothing
/// when it was closed). Each is a New Body named Tool beside the cube, opened for editing; a
/// coil's Operation row stands above its Options too.
#[test]
fn name_rows_stand_above_options_and_advanced() {
    let cases: Vec<(&str, Vec<(&str, serde_json::Value)>, &[&str])> = vec![
        (
            "extrude",
            vec![
                ("sketch.create", json!({"plane": "XY", "name": "Square"})),
                ("sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [30, 10]})),
                ("sketch.finish", json!({})),
                ("solid.extrude", json!({"sketch": "Square", "distance": 5, "operation": "new", "name": "Tool", "body_name": "Slab"})),
            ],
            &["Options", "Advanced"],
        ),
        (
            "sweep",
            vec![
                ("sketch.create", json!({"plane": "XY", "name": "Profile"})),
                ("sketch.circle.center", json!({"center": [30, 0], "radius": 2})),
                ("sketch.finish", json!({})),
                ("sketch.create", json!({"plane": "XZ", "name": "Path"})),
                ("sketch.line", json!({"points": [[30, 0], [30, -20]], "ids": ["l1"]})),
                ("sketch.finish", json!({})),
                (
                    "solid.sweep",
                    json!({"sketch": "Profile", "path_sketch": "Path", "path": ["l1"], "operation": "new", "name": "Tool", "body_name": "Rod"}),
                ),
            ],
            &["Advanced"],
        ),
        (
            "coil",
            vec![(
                "solid.coil",
                json!({"diameter": 8, "revolutions": 2, "pitch": 4, "section_size": 1, "base": [-30, 0, 0], "operation": "new", "name": "Tool", "body_name": "Spring"}),
            )],
            &["Options"],
        ),
    ];
    for (what, commands, sections) in cases {
        let mut h = cube();
        for (command, p) in commands {
            h.app.run(command, p).unwrap_or_else(|e| panic!("{what}: {command}: {e}"));
        }
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Tool"}})).unwrap();
        h.frames(4);
        let y = |target: &str| crate::scenario::rect_of(target).map(|r| r.min.y);
        let first =
            sections.iter().map(|title| y(&format!("dialog:section:{title}")).unwrap_or_else(|| panic!("{what}: {title}"))).fold(f32::MAX, f32::min);
        let mut rows = vec!["Name", "ui.body_name"];
        if what == "coil" {
            rows.push("Operation");
        }
        for row in rows {
            let at = y(&format!("dialog:row:{row}")).unwrap_or_else(|| panic!("{what}: the {row} row"));
            assert!(at < first, "{what}: {row} at {at} above the first section at {first}");
        }
    }
}

/// Pick Extrude's operation as its form does: by hand, so Extrude's own choice stops too.
fn pick_extrude(h: &mut Harness, to: usize) {
    pick(h, to);
    if let Some(Kind::Extrude { auto_op, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *auto_op = false;
    }
}

/// A Join picked by hand is evaluated ahead, off the window thread, and OK takes that evaluation
/// rather than running the boolean again; New Body picked by hand runs nothing ahead (T-4536).
#[test]
fn a_join_picked_by_hand_is_evaluated_ahead_for_ok() {
    let mut h = cube();
    rect_sketch(&mut h, [10.0, 0.0], [20.0, 10.0]);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    if let Some(Kind::Extrude { distance, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *distance = "5 mm".into();
    }
    checked(&mut h);
    assert_eq!(op(&mut h), JOIN, "the window chooses Join for the block touching the cube");
    pick_extrude(&mut h, NEW);
    checked(&mut h);
    assert_eq!(op(&mut h), NEW);
    assert!(!h.app.op_check.busy() && h.app.op_check.joined.is_none(), "nothing runs ahead for New Body");
    pick_extrude(&mut h, JOIN);
    // The pick is taken in, and the Join started, on the next frame.
    h.frames(1);
    checked(&mut h);
    assert_eq!(op(&mut h), JOIN);
    let cmds = h.app.dialog.as_ref().and_then(|d| crate::dialogs::apply_commands(&h.app, d).ok()).unwrap_or_default();
    let joined = h.app.op_check.joined_for(&cmds, h.app.session.revision);
    assert!(
        joined.is_some(),
        "the Join is evaluated ahead: {cmds:?} vs {:?}, running {}, done {:?}",
        h.app.op_check.joined.as_ref().map(|(c, r, _)| (c, r)),
        h.app.op_check.running.is_some(),
        h.app.op_check.done
    );
    // Its preview is the joined body, from that evaluation.
    let began = Instant::now();
    while (h.app.preview.busy || !h.app.preview.replaced.iter().any(|b| b == "Base")) && began.elapsed() < Duration::from_secs(60) {
        h.frames(1);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(h.app.preview.replaced, ["Base"], "the joined body stands in for the cube");
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
    ok(&mut h);
    assert_eq!(bodies(&h), ["Base"]);
    let volume = h.app.session.model.state().body("Base").map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume).unwrap_or(0.0);
    // The 10 mm cube and the 10 × 10 × 5 mm block beside it.
    assert!((volume - 1500.0).abs() < 1e-6, "{volume}");
}

/// A check for inputs since changed is asked to stop and left behind, and the latest inputs are
/// checked once they stand still (T-4536); it no longer runs to its end first.
#[test]
fn a_check_for_inputs_since_changed_is_stopped() {
    // The first check is held before it evaluates (a test latch), so it is still running when
    // the distance changes however fast the kernel is; it is let go once it was told to stop.
    struct Opens(std::sync::Arc<super::Latch>);
    impl Drop for Opens {
        fn drop(&mut self) {
            self.0.open();
        }
    }
    let latch = std::sync::Arc::new(super::Latch::default());
    let _opens = Opens(latch.clone());
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Base"})).unwrap();
    for (x, y) in [(-10, -10), (10, -10), (-10, 10), (10, 10)] {
        h.app.run("solid.cylinder", json!({"radius": 3, "height": 10, "base": [x, y, 0], "operation": "cut"})).unwrap();
    }
    rect_sketch(&mut h, [20.0, -5.0], [30.0, 5.0]);
    h.app.op_check.held = Some(latch.clone());
    h.app.start("solid.extrude");
    h.frames(1);
    let first = h.app.op_check.progress.clone();
    assert!(first.is_some(), "the window's first inputs are checked at once");
    if let Some(Kind::Extrude { distance, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *distance = "7 mm".into();
    }
    h.frames(1);
    assert!(first.is_some_and(|p| p.is_cancelled()), "the check of the old distance is told to stop");
    assert!(h.app.op_check.busy(), "the new distance waits to stand still, then is checked");
    latch.open();
    checked(&mut h);
    assert_eq!(op(&mut h), JOIN);
    let cmds = h.app.dialog.as_ref().and_then(|d| crate::dialogs::apply_commands(&h.app, d).ok()).unwrap_or_default();
    assert!(h.app.op_check.joined_for(&cmds, h.app.session.revision).is_some(), "the Join of the latest inputs is OK's");
}

/// Extruding from a face, the body the sketch is on (the Join's target) is not lit: drawn whole in
/// the selected colour it hid the sketch being extruded (owner, 0.67). The view leaves it as it
/// is, and the joined body that stands in for it keeps the body's own colour, with only the
/// material the extrude adds tinted, on every frame while a distance is typed or dragged.
#[test]
fn a_join_shown_in_the_preview_tints_only_what_it_adds() {
    let mut h = cube();
    h.app.run("sketch.create", json!({"plane": {"face": [5, 5, 10]}})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    let started = h.call("ui.start", json!({"command": "solid.extrude", "params": {"sketch": "Sketch1"}}));
    assert_eq!(started["ok"], true, "{started}");
    let drawn_in = |h: &Harness, colour: [u8; 4]| -> usize {
        let Some(scene) = h.app.preview.slot.lock().ok().and_then(|s| s.clone()) else { return 0 };
        let scene = scene.merged();
        scene
            .tris
            .chunks(crate::gpu::TRI_SIZE)
            .filter(|v| {
                v.get(24..28).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes).and_then(|i| scene.palette.get(crate::gpu::PaletteIndex(i)))
                    == Some(colour)
            })
            .count()
    };
    let joined = |h: &Harness| h.app.preview.replaced.iter().any(|b| b == "Base");
    let settle = |h: &mut Harness| {
        let began = Instant::now();
        while (h.app.preview.busy || h.app.op_check.busy() || !joined(h)) && began.elapsed() < Duration::from_secs(60) {
            h.frames(1);
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    settle(&mut h);
    assert!(joined(&h), "the joined body stands in for the cube: {:?}", h.app.preview.error);
    assert!(!h.app.highlighted().iter().any(|s| matches!(s, solidcraft_engine::Sel::Body { name } if name == "Base")), "the cube is not lit");
    let colors = crate::preview::colors(&h.app);
    for distance in ["12 mm", "14 mm", "6 mm"] {
        if let Some(Kind::Extrude { distance: d, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *d = distance.into();
        }
        let began = Instant::now();
        loop {
            h.frames(1);
            let pv = &h.app.preview;
            assert!(pv.active && pv.error.is_none(), "{distance}: a preview is drawn on every frame ({:?})", pv.error);
            assert_eq!(drawn_in(&h, colors.selected), 0, "{distance}: nothing is drawn in the selected colour");
            if joined(&h) {
                assert!(drawn_in(&h, colors.added) > 0, "{distance}: the joined body tints the material the extrude adds");
            }
            if !h.app.preview.busy && !h.app.op_check.busy() && joined(&h) || began.elapsed() > Duration::from_secs(60) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(joined(&h), "{distance}: the Join of the new distance comes in");
    }
}

#[test]
fn with_new_body_by_default_the_window_opens_and_stays_in_new_body() {
    assert!(!serde_json::from_value::<crate::prefs::Prefs>(json!({})).unwrap().new_body_default, "off for saved settings without it");
    // An extrude touching the cube would join, and a sphere inside it would cut.
    let mut h = cube();
    h.app.preferences.new_body_default = true;
    rect_sketch(&mut h, [10.0, 0.0], [20.0, 10.0]);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    h.frames(3);
    assert!(!h.app.op_check.busy(), "no check runs");
    assert_eq!(op(&mut h), NEW);
    ok(&mut h);
    assert_eq!(bodies(&h).len(), 2, "the touching extrude is a body of its own");
    let mut h = cube();
    h.app.preferences.new_body_default = true;
    h.step(&json!({"start": "solid.sphere"})).unwrap();
    if let Some(Kind::Primitive { fields, at, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        fields.iter_mut().for_each(|(_, v)| *v = "4 mm".into());
        *at = Some((Vec3::new(5.0, 5.0, 5.0), Some(Vec3::Z)));
    }
    h.frames(3);
    assert_eq!(op(&mut h), NEW, "the sphere inside the cube stays a new body");
    // Picked by hand, another operation is the window's.
    pick(&mut h, JOIN);
    h.frames(2);
    assert_eq!(op(&mut h), JOIN);
}

#[test]
fn closing_the_window_stops_its_check() {
    // The check is held before it evaluates (a test latch), so it is still running when the
    // window closes however fast the kernel is; it is let go once it was told to stop.
    struct Opens(std::sync::Arc<super::Latch>);
    impl Drop for Opens {
        fn drop(&mut self) {
            self.0.open();
        }
    }
    let latch = std::sync::Arc::new(super::Latch::default());
    let _opens = Opens(latch.clone());
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Base"})).unwrap();
    for (x, y) in [(-10, -10), (10, -10), (-10, 10), (10, 10)] {
        h.app.run("solid.cylinder", json!({"radius": 3, "height": 10, "base": [x, y, 0], "operation": "cut"})).unwrap();
    }
    rect_sketch(&mut h, [20.0, -5.0], [30.0, 5.0]);
    h.app.op_check.held = Some(latch.clone());
    h.app.start("solid.extrude");
    h.frames(1);
    let progress = h.app.op_check.progress.clone();
    assert!(progress.is_some(), "the held check is running when the window closes");
    h.app.dialog = None;
    h.frames(1);
    assert!(!h.app.op_check.busy(), "nothing waits for a window that is gone");
    assert!(h.app.op_check.done.is_none() && h.app.op_check.joined.is_none(), "what it found is forgotten");
    assert!(progress.is_some_and(|p| p.is_cancelled()), "the running check was told to stop");
    latch.open();
}

#[test]
fn a_ring_round_a_hole_joins() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Base"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 10, "operation": "cut"})).unwrap();
    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    checked(&mut h);
    if let Some(d) = h.app.dialog.as_mut() {
        // The ring alone, not the disc inside it.
        d.inputs[0].items.retain(|s| {
            matches!(s, solidcraft_engine::Sel::Profile { index, .. } if *index == 1) || !matches!(s, solidcraft_engine::Sel::Profile { .. })
        });
    }
    checked(&mut h);
    assert_eq!(op(&mut h), JOIN);
}

#[test]
fn primitives_and_revolves_join_cut_or_stand_apart() {
    let at = |h: &mut Harness, point: [f64; 3]| {
        if let Some(Kind::Primitive { at, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *at = Some((Vec3::new(point[0], point[1], point[2]), Some(Vec3::Z)));
        }
    };
    for (point, want) in [([50.0, 0.0, 0.0], NEW), ([5.0, 5.0, 10.0], JOIN), ([5.0, 5.0, 5.0], CUT)] {
        let mut h = cube();
        h.step(&json!({"start": "solid.sphere"})).unwrap();
        if let Some(Kind::Primitive { fields, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            fields.iter_mut().for_each(|(_, v)| *v = "4 mm".into());
        }
        at(&mut h, point);
        checked(&mut h);
        assert_eq!(op(&mut h), want, "sphere at {point:?}");
    }
}

#[test]
fn a_hand_picked_operation_stays_even_while_the_check_runs() {
    // Picked before the first check is in: that check doesn't undo it.
    let mut h = cube();
    rect_sketch(&mut h, [30.0, 0.0], [40.0, 10.0]);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    pick(&mut h, JOIN);
    checked(&mut h);
    assert_eq!(op(&mut h), JOIN, "Join picked by hand stays, apart or not");
    // The same in a window without Extrude's own choice.
    let mut h = cube();
    h.step(&json!({"start": "solid.sphere"})).unwrap();
    h.frames(1);
    pick(&mut h, NEW);
    checked(&mut h);
    assert_eq!(op(&mut h), NEW, "New Body picked by hand on a body stays");
}

#[test]
fn ok_runs_what_the_check_chose() {
    // Enter at once: OK waits for the check, then makes a new body for the block apart.
    let mut h = cube();
    rect_sketch(&mut h, [30.0, 0.0], [40.0, 10.0]);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    ok(&mut h);
    assert_eq!(bodies(&h).len(), 2, "{:?}", bodies(&h));
}

#[test]
fn hidden_bodies_take_no_part() {
    let mut h = cube();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Other"})).unwrap();
    h.app.run("browser.visibility", json!({"items": ["Base"], "visible": false})).unwrap();
    // A block on the hidden cube: apart from what is shown.
    rect_sketch(&mut h, [10.0, 0.0], [20.0, 10.0]);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    checked(&mut h);
    assert_eq!(op(&mut h), NEW, "the hidden cube is not joined");
    // Join picked by hand, its Target Bodies left at All, joins every body it touches: the
    // hidden cube too. The automatic choice alone goes by what is shown.
    pick(&mut h, JOIN);
    ok(&mut h);
    let st = h.app.session.model.state();
    let volume = st.body("Base").map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume);
    assert!(volume.is_some_and(|v| (v - 2000.0).abs() < 1e-6), "the hidden cube took the block: {volume:?}");
    // Nothing shown: New Body at once.
    let mut h = cube();
    h.app.run("browser.visibility", json!({"items": ["Base"], "visible": false})).unwrap();
    rect_sketch(&mut h, [10.0, 0.0], [20.0, 10.0]);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    h.frames(2);
    assert_eq!(op(&mut h), NEW);
}

#[test]
fn extrude_cut_at_all_leaves_a_mesh_as_it_is() {
    let mut h = Harness::new();
    let path = h.dir.join("scan.obj");
    std::fs::write(&path, "v 0 0 0\nv 4 0 0\nv 0 4 0\nf 1 2 3\n").unwrap();
    let scan = h.app.run("file.insert_mesh", json!({"path": path})).unwrap();
    h.app.run("component.activate", json!({"component": scan["component"]})).unwrap();
    for (name, x) in [("Block", 10), ("Hidden", 30)] {
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
    }
    h.app.run("browser.visibility", json!({"items": ["Hidden"], "visible": false})).unwrap();
    rect_sketch(&mut h, [0.0, 0.0], [15.0, 5.0]);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    pick(&mut h, CUT);
    // Cut stays: chosen by hand.
    if let Some(d) = h.app.dialog.as_mut() {
        d.op_auto.manual = true;
        if let Kind::Extrude { auto_op, .. } = &mut d.kind {
            *auto_op = false;
        }
    }
    // Target Bodies at All: every body the cut touches, hidden or not, and a cut that touches a
    // solid leaves a mesh as it is.
    let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].1["all_bodies_touched"], json!(true));
    ok(&mut h);
    let st = h.app.session.model.state();
    let volume = |name: &str| st.body(name).and_then(|b| solidcraft_engine::doc::kernel::measure(&b.body).ok()).map(|m| m.volume);
    assert!(volume("Block").is_some_and(|v| v < 999.0), "the block is cut: {:?}", volume("Block"));
    assert!(volume("Hidden").is_some_and(|v| (v - 1000.0).abs() < 1e-6), "the hidden box is clear of it");
    assert!(st.bodies.iter().any(|b| b.body.is_mesh()), "the scan stays a mesh");
}

/// A Deboss with a body hidden names the shown solid as its target, not the mesh body shown beside
/// it, which a cut that names it is refused for (#33717).
#[test]
fn a_deboss_beside_a_mesh_names_only_the_solid() {
    let mut h = Harness::new();
    let path = h.dir.join("scan.obj");
    std::fs::write(&path, "v 0 0 0\nv 4 0 0\nv 0 4 0\nf 1 2 3\n").unwrap();
    let scan = h.app.run("file.insert_mesh", json!({"path": path})).unwrap();
    h.app.run("component.activate", json!({"component": scan["component"]})).unwrap();
    for (name, x) in [("Block", 10), ("Hidden", 30)] {
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
    }
    h.app.run("browser.visibility", json!({"items": ["Hidden"], "visible": false})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap_or_default();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [12, 2], "p1": [18, 8]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.emboss");
    let mut d = h.app.dialog.clone().expect("the Emboss window");
    let Kind::Emboss { deboss, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *deboss = true;
    let cmds = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].1["targets"], json!(["Block"]));
}

/// Pipe and Thicken have Target Bodies too: two 20 mm boxes, the second hidden, a path through
/// both at half height. At All a Cut cuts both, the hidden one too, as an Extrude's does; with
/// the shown box picked there it cuts that one alone, and an edit keeps it as the one target.
#[test]
fn a_pipe_or_thicken_cut_cuts_the_bodies_in_target_bodies() {
    let volume = |h: &Harness, name: &str| {
        let st = crate::open_meshing::session_world(&h.app.session);
        st.body(name).and_then(|b| solidcraft_engine::doc::kernel::measure(&b.body).ok()).map(|m| m.volume)
    };
    let mut found = Vec::new();
    for tool in ["solid.pipe", "surface.thicken"] {
        for picked in [&[][..], &["A"][..]] {
            let mut h = Harness::new();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"})).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [40, 0, 0], "body_name": "B"})).unwrap();
            h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"})).unwrap();
            h.app.run("sketch.create", json!({"plane": "Mid"})).unwrap();
            h.app.run("sketch.line", json!({"points": [[-10, 10], [70, 10]], "ids": ["path"]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            let mut sels = vec![solidcraft_engine::Sel::SketchCurve { id: "path".into(), sketch: None }];
            if tool == "surface.thicken" {
                h.app.run("surface.extrude", json!({"curves": ["path"], "distance": 4, "body_name": "Sheet"})).unwrap();
                sels = vec![solidcraft_engine::Sel::Body { name: "Sheet".into() }];
            }
            h.app.run("browser.visibility", json!({"items": ["B"], "visible": false})).unwrap();
            h.app.session.selection = sels;
            h.app.start(tool);
            match h.app.dialog.as_mut().map(|d| &mut d.kind) {
                Some(Kind::Pipe { diameter, operation, .. }) => (*diameter, *operation) = ("6 mm".into(), CUT),
                Some(Kind::Surface(crate::dialogs_surface::Surf::Thicken { thickness, operation, .. })) => {
                    (*thickness, *operation) = ("2 mm".into(), CUT)
                }
                other => panic!("{tool}: {other:?}"),
            }
            h.frames(2);
            let shown = h.app.dialog.as_ref().and_then(crate::dialogs::targets::bodies);
            assert_eq!(shown, Some(vec![]), "{tool}: Target Bodies start at All");
            crate::dialogs::targets::pick(h.app.dialog.as_mut().unwrap(), &h.app.session, picked);
            h.frames(2);
            ok(&mut h);
            // Editing it keeps what it was made with.
            let id = h.app.session.doc.features.last().map(|f| f.id);
            let edit = id.and_then(|id| crate::dialogs::for_feature(&h.app, id, None)).and_then(|d| crate::dialogs::apply_commands(&h.app, &d).ok());
            let kept = edit.as_ref().and_then(|c| c.first()).map(|(_, p)| p["params"].get("targets").cloned());
            found.push((tool, picked.len(), volume(&h, "A").unwrap_or_default(), volume(&h, "B").unwrap_or_default(), kept));
        }
    }
    // Pipe: 6 mm across 20 mm takes 180π (565.49 mm3); Thicken: 20 x 4 x 2 takes 160 mm3.
    for (tool, picked, a, b, kept) in &found {
        let cut = if *tool == "solid.pipe" { 180.0 * std::f64::consts::PI } else { 160.0 };
        let (b_want, kept_want) = if *picked == 0 { (8000.0 - cut, None) } else { (8000.0, Some(json!(["A"]))) };
        assert!(
            (a - (8000.0 - cut)).abs() < 1.0 && (b - b_want).abs() < 1.0 && *kept == Some(kept_want),
            "at All both boxes are cut; with A picked, A alone, and an edit keeps it: {found:?}"
        );
    }
}

/// An Emboss or Deboss with no Target Face joins or cuts every body its profile reaches; from its
/// window it leaves a hidden body alone too: two 20 mm boxes, the second hidden, a 10 mm square
/// over each on the plane of their tops. With every body hidden it is refused. An Emboss with a
/// Target Face keeps that face's body as its one target.
#[test]
fn an_emboss_with_no_target_face_from_its_window_leaves_hidden_bodies_alone() {
    let volume = |h: &Harness, name: &str| {
        let st = crate::open_meshing::session_world(&h.app.session);
        st.body(name).and_then(|b| solidcraft_engine::doc::kernel::measure(&b.body).ok()).map(|m| m.volume)
    };
    let setup = |hide: &[&str]| {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [40, 0, 0], "body_name": "B"})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [80, 0, 0], "body_name": "C"})).unwrap();
        h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Lid"})).unwrap();
        let sketch = h.app.run("sketch.create", json!({"plane": "Lid"})).unwrap()["sketch"].as_u64().unwrap_or_default();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [45, 5], "p1": [55, 15]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("browser.visibility", json!({"items": hide, "visible": false})).unwrap();
        h.app.session.selection = (0..2).map(|index| solidcraft_engine::Sel::Profile { sketch, index }).collect();
        h.app.start("solid.emboss");
        h
    };
    let mut found = Vec::new();
    for (deboss, hide) in [(false, &["B"][..]), (true, &["B"][..]), (false, &["A", "B", "C"][..])] {
        let mut h = setup(hide);
        let Some(mut d) = h.app.dialog.clone() else { panic!("no Emboss window") };
        let Kind::Emboss { deboss: mode, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
        *mode = deboss;
        let cmds = match crate::dialogs::apply_commands(&h.app, &d) {
            Ok(cmds) => cmds,
            Err(e) => {
                found.push((deboss, hide.len(), volume(&h, "B").unwrap_or_default(), Some(json!(e)), None));
                continue;
            }
        };
        let sent = cmds.first().map(|(_, p)| p["targets"].clone());
        let mut refused = None;
        for (cmd, p) in cmds {
            if let Err(e) = h.app.run(&cmd, p) {
                refused = Some(e.to_string());
            }
        }
        // The square over the hidden B meets no shown body: raised, it would stand apart from A,
        // so the Emboss is refused (#34357) and adds no feature to edit.
        if let Some(e) = refused {
            assert!(!deboss && e.contains("the raised profile doesn't touch `A`"), "deboss={deboss}: {e}");
            found.push((deboss, hide.len(), volume(&h, "B").unwrap_or_default(), sent, None));
            continue;
        }
        // Editing it keeps the shown boxes as its targets.
        let id = h.app.session.doc.features.last().map(|f| f.id);
        let edit = id.and_then(|id| crate::dialogs::for_feature(&h.app, id, None)).and_then(|d| crate::dialogs::apply_commands(&h.app, &d).ok());
        let kept = edit.as_ref().and_then(|c| c.first()).map(|(_, p)| p["params"]["targets"].clone());
        found.push((deboss, hide.len(), volume(&h, "B").unwrap_or_default(), sent, kept));
    }
    // The square over the hidden B meets no shown body. Cut, it changes nothing; raised, it is
    // refused above. Either way B is untouched and the shown boxes are the targets.
    let refusal = json!(tr!("dialog.no_shown_body_show_one").to_string());
    for (deboss, hidden, b, sent, kept) in &found {
        let ok = if *hidden == 1 {
            let shown = Some(json!(["A", "C"]));
            // A refused Emboss leaves no feature to edit.
            (b - 8000.0).abs() < 1e-6 && *sent == shown && (*kept == shown || (!deboss && kept.is_none()))
        } else {
            (b - 8000.0).abs() < 1e-6 && *sent == Some(refusal.clone())
        };
        assert!(ok, "deboss={deboss}: the hidden B untouched, the shown boxes are the targets and stay so, nothing shown is refused: {found:?}");
    }
    // A Target Face on A, with B hidden: A stays the one target, not every shown box.
    let mut h = setup(&["B"]);
    if let Some(d) = h.app.dialog.as_mut()
        && let Some(input) = d.inputs.get_mut(1)
    {
        input.items = vec![solidcraft_engine::Sel::Face { body: "A".into(), index: 0, point: Vec3::new(10.0, 10.0, 20.0) }];
    }
    let cmds = h.app.dialog.as_ref().map(|d| crate::dialogs::apply_commands(&h.app, d));
    let targets = cmds.as_ref().and_then(|c| c.as_ref().ok()).and_then(|c| c.first()).map(|(_, p)| p["targets"].clone());
    assert_eq!(targets, Some(json!(["A"])), "a Target Face keeps its body as the one target: {cmds:?}");
}

/// With every body hidden, a new Emboss or Deboss with no Target Face has nothing to change, and
/// its window says so above the greyed-out OK (#26199). Before a profile is picked it says
/// nothing, and showing a body takes the message away.
#[test]
fn an_emboss_with_every_body_hidden_says_why_ok_is_greyed_out() {
    let said = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.error.clone());
    for deboss in [false, true] {
        let mut h = cube();
        let refusal = tr!("dialog.no_shown_body_show_one").to_string();
        h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Lid"})).unwrap();
        let sketch = h.app.run("sketch.create", json!({"plane": "Lid"})).unwrap()["sketch"].as_u64().unwrap_or_default();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.app.run("browser.visibility", json!({"items": ["Base"], "visible": false})).unwrap();
        h.app.start("solid.emboss");
        if let Some(Kind::Emboss { deboss: mode, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *mode = deboss;
        }
        h.frames(3);
        assert_eq!(said(&h), None, "deboss={deboss}: no profile yet, so nothing is refused");
        if let Some(input) = h.app.dialog.as_mut().and_then(|d| d.inputs.first_mut()) {
            input.items = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
        }
        h.frames(3);
        assert_eq!(said(&h).as_deref(), Some(refusal.as_str()), "deboss={deboss}: the window says why OK is greyed out");
        h.app.run("browser.visibility", json!({"items": ["Base"], "visible": true})).unwrap();
        h.frames(3);
        assert_eq!(said(&h), None, "deboss={deboss}: with the body shown there is nothing left to say");
    }
}

/// A saved New Body feature changed to Cut in its edit window shows Target Bodies at All, as a
/// new Cut does, and cuts only the body picked there: two 20 mm boxes, the second hidden, and a
/// tool body that runs through both.
#[test]
fn a_new_body_edited_to_cut_cuts_the_bodies_in_target_bodies() {
    let volume = |h: &Harness, name: &str| {
        let st = crate::open_meshing::session_world(&h.app.session);
        st.body(name).and_then(|b| solidcraft_engine::doc::kernel::measure(&b.body).ok()).map(|m| m.volume)
    };
    let mut found = Vec::new();
    for tool in ["solid.box", "solid.revolve", "solid.pipe", "surface.thicken"] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [40, 0, 0], "body_name": "B"})).unwrap();
        h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"})).unwrap();
        h.app.run("sketch.create", json!({"plane": "Mid", "name": "S"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[-10, 10], [70, 10]], "ids": ["path"]})).unwrap();
        if tool == "solid.revolve" {
            h.app.run("sketch.rectangle.two_point", json!({"p0": [5, 12], "p1": [55, 14]})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        let mut made = match tool {
            "solid.box" => json!({"length": 40, "width": 10, "height": 10, "corner": [10, 5, 5]}),
            "solid.revolve" => json!({"sketch": "S", "axis": "path"}),
            "solid.pipe" => json!({"path_sketch": "S", "path": ["path"], "diameter": 6}),
            _ => {
                h.app.run("surface.extrude", json!({"curves": ["path"], "distance": 4, "body_name": "Sheet"})).unwrap();
                json!({"bodies": ["Sheet"], "thickness": 2})
            }
        };
        made["operation"] = json!("new");
        made["name"] = json!("Tool");
        h.app.run(tool, made).unwrap_or_else(|e| panic!("{tool}: {e}"));
        h.app.run("browser.visibility", json!({"items": ["B"], "visible": false})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Tool"}})).unwrap();
        h.frames(2);
        pick(&mut h, CUT);
        h.frames(2);
        let shown = h.app.dialog.as_ref().and_then(crate::dialogs::targets::bodies);
        assert_eq!(shown, Some(vec![]), "{tool}: a New Body had no bodies of its own: All");
        crate::dialogs::targets::pick(h.app.dialog.as_mut().unwrap(), &h.app.session, &["A"]);
        h.frames(2);
        ok(&mut h);
        found.push((tool, volume(&h, "A").unwrap_or_default(), volume(&h, "B").unwrap_or_default()));
    }
    // Box: 10 x 10 x 10 of each box. Revolve: a ring of radii 2 and 4 over 15 mm, 180π
    // (565.49 mm3). Pipe: 6 mm across 20 mm, 180π. Thicken: 20 x 4 x 2.
    for (tool, a, b) in &found {
        let cut = match *tool {
            "solid.box" => 1000.0,
            "surface.thicken" => 160.0,
            _ => 180.0 * std::f64::consts::PI,
        };
        assert!((a - (8000.0 - cut)).abs() < 1.0 && (b - 8000.0).abs() < 1e-6, "{tool}: the picked box A is cut, B untouched: {found:?}");
    }
}

/// The same edit to Join with Target Bodies at All joins both boxes, the hidden one too; with every
/// body hidden, a Cut at All cuts them both; a saved Cut that named no bodies keeps naming none
/// when edited after a body is hidden.
#[test]
fn a_new_body_edited_to_join_or_cut_at_all_takes_hidden_bodies_too() {
    let volume = |h: &Harness, name: &str| {
        let st = crate::open_meshing::session_world(&h.app.session);
        st.body(name).and_then(|b| solidcraft_engine::doc::kernel::measure(&b.body).ok()).map(|m| m.volume)
    };
    // Two 20 mm boxes and a 40 x 10 x 10 tool box through both, made as `operation`.
    let design = |operation: &str| {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [40, 0, 0], "body_name": "B"})).unwrap();
        let tool = json!({"length": 40, "width": 10, "height": 10, "corner": [10, 5, 5], "operation": operation, "name": "Tool", "body_name": "T"});
        h.app.run("solid.box", tool).unwrap();
        h
    };
    let edit = |h: &mut Harness, to: Option<usize>| {
        h.app.run("select.clear", json!({})).unwrap();
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Tool"}})).unwrap();
        h.frames(2);
        if let Some(to) = to {
            pick(h, to);
        }
    };
    // Join: one body of both boxes and the tool (8000 + 8000 + 4000 - 1000 - 1000).
    let mut h = design("new");
    h.app.run("browser.visibility", json!({"items": ["B"], "visible": false})).unwrap();
    edit(&mut h, Some(JOIN));
    ok(&mut h);
    let st = crate::open_meshing::session_world(&h.app.session);
    let total: f64 = st.bodies.iter().filter_map(|b| solidcraft_engine::doc::kernel::measure(&b.body).ok()).map(|m| m.volume).sum();
    assert!(st.bodies.len() == 1 && (total - 18000.0).abs() < 1e-6, "A and the hidden B joined: {} bodies, {total}", st.bodies.len());
    // Every body hidden: the Cut at All cuts both (8000 - 1000 each), and the tool is gone.
    let mut h = design("new");
    h.app.run("browser.visibility", json!({"items": ["A", "B"], "visible": false})).unwrap();
    edit(&mut h, Some(CUT));
    ok(&mut h);
    let kept = [volume(&h, "A"), volume(&h, "B"), volume(&h, "T")];
    assert!(kept[..2].iter().all(|v| v.is_some_and(|v| (v - 7000.0).abs() < 1e-6)) && kept[2].is_none(), "{kept:?}");
    // A saved Cut that named no bodies (both were shown) keeps naming none when edited with B hidden.
    let mut h = design("cut");
    h.app.run("browser.visibility", json!({"items": ["B"], "visible": false})).unwrap();
    edit(&mut h, None);
    let sent = h.app.dialog.as_ref().and_then(|d| crate::dialogs::apply_commands(&h.app, d).ok());
    let targets = sent.as_ref().and_then(|c| c.first()).map(|(_, p)| p["params"].get("targets").cloned());
    assert_eq!(targets, Some(None), "the saved Cut keeps its saved targets: {sent:?}");
}

#[test]
fn into_a_hidden_body_with_nothing_shown_is_a_new_body_until_it_is_shown() {
    // The profile on the hidden cube's base, extruded into it (#9919).
    let mut h = cube();
    h.app.run("browser.visibility", json!({"items": ["Base"], "visible": false})).unwrap();
    rect_sketch(&mut h, [0.0, 0.0], [10.0, 10.0]);
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    checked(&mut h);
    assert_eq!(op(&mut h), NEW, "nothing shown to cut");
    let preview = h.app.dialog.as_ref().map(|d| crate::dialogs::apply_commands(&h.app, d));
    assert!(preview.is_some_and(|c| c.is_ok_and(|c| !c.is_empty())), "the extrude runs");
    // Shown while the window is open: the extrude goes into it, a Cut.
    h.app.run("browser.visibility", json!({"items": ["Base"], "visible": true})).unwrap();
    checked(&mut h);
    assert_eq!(op(&mut h), CUT, "the shown cube is cut");
    // Hidden again: New Body again.
    h.app.run("browser.visibility", json!({"items": ["Base"], "visible": false})).unwrap();
    checked(&mut h);
    assert_eq!(op(&mut h), NEW);
    ok(&mut h);
    assert_eq!(bodies(&h).len(), 2, "{:?}", bodies(&h));
}

#[test]
fn an_edited_feature_keeps_its_operation() {
    let mut h = cube();
    rect_sketch(&mut h, [30.0, 0.0], [40.0, 10.0]);
    h.app.run("solid.extrude", json!({"distance": 5, "operation": "join", "name": "Apart"})).unwrap();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Apart"}})).unwrap();
    checked(&mut h);
    assert_eq!(op(&mut h), JOIN, "the saved Join stays");
}

/// Two 10 mm cubes that a 4 mm box window set to Cut reaches: `A` in the root component and `B` in
/// `Plate` (#20647).
fn two_cubes() -> Harness {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Plate"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [1, 1, -5], "body_name": "B", "operation": "new"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [1, 1, 1], "body_name": "A", "operation": "new"})).unwrap();
    h.app.start("solid.box");
    h.frames(2);
    if let Some(d) = h.app.dialog.as_mut()
        && let Kind::Primitive { fields, operation, .. } = &mut d.kind
    {
        for (_, value) in fields.iter_mut() {
            *value = "4".into();
        }
        *operation = CUT;
        d.op_auto.manual = true;
    }
    h.frames(2);
    h
}

fn cut_volume(h: &Harness, body: &str) -> f64 {
    h.app.session.world_state().unwrap().body(body).unwrap().measure().unwrap().volume
}

/// A Cut made from the root while it had no body of its own takes part in every body (`*`).
/// Edited later, with a body of the root's own, it shows All, and OK unchanged keeps `*`: it
/// still cuts the part's body, not only the root's.
#[test]
fn an_unchanged_ok_keeps_a_cut_that_takes_every_body() {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Plate"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [1, 1, -5], "body_name": "B", "operation": "new"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [4, 4]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance": 3, "operation": "cut"})).unwrap();
    let cut = h.app.session.doc.features.last().unwrap().name.clone();
    assert_eq!(h.app.session.doc.features.last().unwrap().participants, ["*"]);
    // The root now has a body of its own, away from the cut.
    h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [30, 30, 0], "body_name": "A", "operation": "new"})).unwrap();
    assert!((cut_volume(&h, "B") - 988.0).abs() < 0.5, "B lost the 2x2x3 cut: {}", cut_volume(&h, "B"));
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": cut}})).unwrap();
    h.frames(8);
    assert_eq!(h.app.dialog.as_ref().and_then(crate::dialogs::targets::bodies), Some(vec![]), "All");
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let f = h.app.session.doc.find_feature(&cut).unwrap();
    assert_eq!(f.participants, ["*"], "still every body");
    assert!((cut_volume(&h, "B") - 988.0).abs() < 0.5, "B is still cut: {}", cut_volume(&h, "B"));
}

/// A Cut's Target Bodies take bodies of any component: picking both cubes cuts both, picking `A`
/// leaves `B` in its other component alone (#20647).
#[test]
fn a_cut_cuts_the_bodies_of_any_component_in_its_target_bodies() {
    for picked in [&["A", "B"][..], &["A"][..]] {
        let mut h = two_cubes();
        crate::dialogs::targets::pick(h.app.dialog.as_mut().unwrap(), &h.app.session, picked);
        h.frames(2);
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let (cmd, p) = commands.first().cloned().unwrap();
        assert_eq!(p["targets"], json!(picked), "{p}");
        h.app.run(&cmd, p).unwrap();
        assert!((cut_volume(&h, "A") - 973.0).abs() < 0.5, "A lost the 3x3x3 the box reaches: {}", cut_volume(&h, "A"));
        let b = if picked.len() == 2 { 964.0 } else { 1000.0 };
        assert!((cut_volume(&h, "B") - b).abs() < 0.5, "B lost the 3x3x4 the box reaches only when picked: {}", cut_volume(&h, "B"));
    }
}

/// A shown sketch is drawn on top of everything, x-rayed through the bodies, as the open sketch
/// is (owner, 0.67): finished, while an Extrude grows from it (drawn depth-tested its curves
/// fought with the preview's faces on its plane and went under the preview), after Cancel, and
/// after the extrude is made, when it lies inside the joined body and its eye is turned on.
#[test]
fn a_shown_sketch_is_drawn_through_the_model_before_during_and_after_an_extrude() {
    let mut h = cube();
    h.app.run("sketch.create", json!({"plane": {"face": [5, 5, 10]}})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [6, 6]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    assert!(!h.app.preferences.reference_geometry_through_bodies, "the default preference");
    // The sketch scene's lines: depth-tested, and drawn on top.
    let lines = |h: &Harness| {
        let proj = crate::viewport::projection(&h.app, egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)));
        let scene = crate::viewport::build_sketch_scene(&h.app, &proj);
        (scene.lines.len() / crate::gpu::LINE_SIZE, scene.overlay.len() / crate::gpu::LINE_SIZE)
    };
    h.frames(2);
    let (tested, on_top) = lines(&h);
    assert!(tested == 0 && on_top > 0, "a finished sketch is drawn on top: {tested} tested, {on_top} on top");
    let started = h.call("ui.start", json!({"command": "solid.extrude", "params": {"sketch": "Sketch1"}}));
    assert_eq!(started["ok"], true, "{started}");
    let began = Instant::now();
    loop {
        h.frames(1);
        assert_eq!(lines(&h), (0, on_top), "every frame of the window draws the whole sketch on top");
        if !h.app.preview.busy && !h.app.op_check.busy() && h.app.preview.active || began.elapsed() > Duration::from_secs(60) {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(h.app.preview.active && h.app.preview.error.is_none(), "the extrude is previewed: {:?}", h.app.preview.error);
    assert!(
        crate::viewport::visible_sketches(&h.app).contains(&h.app.session.feature_edit_sketch.expect("the window's sketch")),
        "the sketch is shown"
    );
    // The window's preview of the profile x-rayed and the preview drawn over it: the sketch drawn
    // on top stays over both (`a_sketch_drawn_on_top_stays_over_the_preview_of_its_x_rayed_profile`).
    assert!(!crate::viewport::build_highlight(&h.app).xray.is_empty(), "the picked profile is x-rayed");
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);
    assert_eq!(lines(&h), (0, on_top), "closed, the window leaves the sketch on top");
    // Made: the sketch now lies inside the joined body. Its eye on, it is drawn through it.
    h.app.run("solid.extrude", json!({"sketch": "Sketch1", "distance": 3, "operation": "join"})).unwrap();
    h.app.run("browser.visibility", json!({"items": ["Sketch1"], "visible": true})).unwrap();
    h.frames(2);
    assert!(crate::viewport::visible_sketches(&h.app).len() == 1, "the sketch is shown");
    let (tested, on_top) = lines(&h);
    assert!(tested == 0 && on_top > 0, "the shown sketch inside the body is drawn through it: {tested} tested, {on_top} on top");
}

/// #35310: automatic operation choice must use the same target scope regardless of whether the
/// dialog currently stands in New Body, Join or Cut. Otherwise Revolve, Sweep and sketch-on-face
/// features alternate between New Body and Join/Cut as Target Bodies appears and disappears.
#[test]
fn revolve_and_sweep_auto_operation_settles_without_oscillating() {
    use solidcraft_engine::Sel;
    let assert_settled = |h: &mut Harness, what: &str, expected: usize| {
        checked(h);
        let settled = op(h);
        assert_eq!(settled, expected, "{what}: expected operation {expected}, got {settled}");
        for step in 0..6 {
            h.frames(1);
            assert!(!h.app.op_check.busy(), "{what} step {step}: settled dialog must not restart op_check (would oscillate operation & height)");
            assert_eq!(op(h), settled, "{what} step {step}: operation must not oscillate");
        }
    };

    // 1. Revolve touching a hidden body while another body is shown: must settle in New Body
    // rather than oscillating New Body <-> Join/Cut as `all_bodies_touched` appears and vanishes.
    let mut h = cube();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Other"})).unwrap();
    h.app.run("browser.visibility", json!({"items": ["Base"], "visible": false})).unwrap();
    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]})).unwrap();
    let axis_line = h.app.run("sketch.line", json!({"points": [[0, 0], [0, 10]]})).unwrap()["created"]["curves"][0].as_str().unwrap().to_string();
    let sk = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.step(&json!({"start": "solid.revolve"})).unwrap();
    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[0].items = vec![Sel::Profile { sketch: sk, index: 0 }];
        d.inputs[1].items = vec![Sel::SketchCurve { id: axis_line, sketch: Some(sk) }];
    }
    assert_settled(&mut h, "hidden-body revolve", NEW);

    // 2. Sweep touching a hidden body while another body is shown: must also settle in New Body.
    let mut h = cube();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Other"})).unwrap();
    h.app.run("browser.visibility", json!({"items": ["Base"], "visible": false})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]})).unwrap();
    let prof_sk = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}})).unwrap();
    let path_curve = h.app.run("sketch.line", json!({"points": [[5, 0], [5, 10]]})).unwrap()["created"]["curves"][0].as_str().unwrap().to_string();
    let path_sk = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.step(&json!({"start": "solid.sweep"})).unwrap();
    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[0].items = vec![Sel::Profile { sketch: prof_sk, index: 0 }];
        d.inputs[1].items = vec![Sel::SketchCurve { id: path_curve, sketch: Some(path_sk) }];
    }
    assert_settled(&mut h, "hidden-body sweep", NEW);

    // 3. Sketch on Base's face whose Extrude touches Other's side face (not Base) with all bodies
    // visible: Target Bodies defaults to Base on Join, so checking All on New Body and only Base
    // on Join would oscillate New Body <-> Join forever.
    let mut h = cube();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 20, "corner": [20, 0, 0], "body_name": "Other"})).unwrap();
    h.app.run("sketch.create", json!({"plane": {"face": [5, 5, 10]}, "project_edges": false})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [30, 2], "p1": [38, 8]})).unwrap();
    let sk = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[0].items = vec![Sel::Profile { sketch: sk, index: 0 }];
        if let Kind::Extrude { distance, .. } = &mut d.kind {
            *distance = "5 mm".into();
        }
    }
    assert_settled(&mut h, "sketch-on-face extrude touching other body", NEW);

    // 4. Revolve touching a visible body with a typed Body Name: must settle in Join without
    // restarting op_check when `body_name` is dropped on Join, and OK takes the cached Join.
    let mut h = cube();
    h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [8, 8]})).unwrap();
    let axis_line = h.app.run("sketch.line", json!({"points": [[0, 0], [0, 10]]})).unwrap()["created"]["curves"][0].as_str().unwrap().to_string();
    let sk = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.step(&json!({"start": "solid.revolve"})).unwrap();
    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[0].items = vec![Sel::Profile { sketch: sk, index: 0 }];
        d.inputs[1].items = vec![Sel::SketchCurve { id: axis_line, sketch: Some(sk) }];
        d.extra.insert("body_name".into(), json!("CustomName"));
    }
    assert_settled(&mut h, "visible-body revolve with body_name", JOIN);
    let cmds = h.app.dialog.as_ref().and_then(|d| crate::dialogs::apply_commands(&h.app, d).ok()).unwrap_or_default();
    assert!(h.app.op_check.joined_for(&cmds, h.app.session.revision).is_some(), "revolve Join should be cached for OK");

    // 5. A by-hand Target Bodies edit on Revolve stops automatic choice (same as Extrude).
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Other"})).unwrap();
    if let Some(d) = h.app.dialog.as_mut()
        && let Some(targets) = d.inputs.iter_mut().find(|i| i.label == crate::dialogs::targets::TARGETS)
    {
        targets.items = vec![Sel::Body { name: "Other".into() }];
    }
    checked(&mut h);
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.op_auto.manual), "by-hand Target Bodies edit must set op_auto.manual");
    assert_eq!(op(&mut h), JOIN, "by-hand Target Bodies edit must keep Join instead of auto-switching to New Body");
}

/// #28150: Target Bodies at All joins a hidden body too. Once the Join is previewed the Extrude
/// window names the hidden bodies it takes in, and after OK the joined body is shown. A Join that
/// reaches only shown bodies says nothing.
#[test]
fn an_extrude_join_names_the_hidden_bodies_it_takes_in() {
    let notes = |h: &Harness| -> Vec<String> {
        let nodes = &h.output.accesskit_update.as_ref().unwrap().nodes;
        let texts = nodes.iter().flat_map(|(_, n)| [n.label(), n.value()]).flatten();
        texts.filter(|t| t.contains("hidden") && t.contains("Plate")).map(str::to_string).collect()
    };
    for (distance, reaches) in [("4 mm", false), ("30 mm", true)] {
        // Plate, made first, under Base (z 0..10) and touching it: a Join of both keeps its name.
        let mut h = Harness::new();
        for (name, size, height, z) in [("Plate", 30, 5, -5), ("Base", 10, 10, 0)] {
            let params = json!({"length": size, "width": size, "height": height, "corner": [0, 0, z], "operation": "new", "body_name": name});
            h.app.run("solid.box", params).unwrap();
        }
        h.app.run("browser.visibility", json!({"items": ["Plate"], "visible": false})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "offset": 5})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.step(&json!({"start": "solid.extrude"})).unwrap();
        pick(&mut h, JOIN);
        if let Some(Kind::Extrude { distance: d, direction, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *d = distance.into();
            *direction = 2;
        }
        // The pick is taken in, and the Join started, on the next frame; once it is evaluated the
        // preview shows the joined body. The block sticks out of Base, so Base changes either way.
        h.frames(1);
        checked(&mut h);
        let began = Instant::now();
        while (h.app.preview.busy || !h.app.preview.replaced.iter().any(|b| b == "Base")) && began.elapsed() < Duration::from_secs(60) {
            h.frames(1);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(h.app.preview.replaced.iter().any(|b| b == "Base"), "{distance}: the joined body is previewed: {:?}", h.app.preview.replaced);
        h.frames(2);
        assert_eq!(!notes(&h).is_empty(), reaches, "{distance}: {:?}", notes(&h));
        ok(&mut h);
        assert_eq!(h.app.session.body_visible("Plate"), reaches, "{distance}");
        assert_eq!(bodies(&h).len(), if reaches { 1 } else { 2 }, "{distance}: {:?}", bodies(&h));
    }
}

/// The block of #35111, 60 x 60 x 20 mm, with a 6 mm circle for a magnet at (15, 15), half way up.
fn magnet_block() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 60, "width": 60, "height": 20, "body_name": "Block"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 10, "name": "MagnetSketch"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [15, 15], "radius": 3})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h
}

/// Whether the window says that its cut leaves a closed cavity.
fn says_sealed() -> bool {
    crate::scenario::handle_at("dialog:sealed_cavity").is_some()
}

/// [`says_sealed`] once the window's cut and its preview are worked out for its current inputs.
fn sealed_once_settled(h: &mut Harness) -> bool {
    h.frames(1);
    let began = Instant::now();
    while (h.app.op_check.busy() || h.app.cut_check.busy() || h.app.preview.busy) && began.elapsed() < Duration::from_secs(60) {
        h.frames(1);
        std::thread::sleep(Duration::from_millis(1));
    }
    // A note under the fold scrolls into view over up to 0.3 s.
    h.frames(24);
    assert!(!(h.app.op_check.busy() || h.app.cut_check.busy() || h.app.preview.busy), "the cut and its preview are worked out");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((&d.error, &h.app.preview.error), (&None, &None));
    says_sealed()
}

fn set_distance(h: &mut Harness, to: &str) {
    let Some(Kind::Extrude { distance, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("an Extrude window") };
    *distance = to.into();
}

/// #36955 review: the web works a preview out at once, before the window's cut is first asked about.
/// What that preview found belongs to this window, so it stays; what one of another window, or of
/// the design as it was before, found goes before the next preview runs.
#[test]
fn what_a_preview_found_before_the_first_check_of_its_window_stays() {
    let mut h = magnet_block();
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    pick_extrude(&mut h, CUT);
    h.app.cut_check.cut_of = None;
    h.app.preview.sealed = vec!["Older".into()];
    let ctx = h.ctx.clone();
    crate::preview::update(&mut h.app, &ctx);
    assert!(h.app.preview.sealed.is_empty(), "what another window found is gone");
    // What the web's preview writes before it returns.
    h.app.preview.sealed = vec!["Block".into()];
    let d = h.app.dialog.take().unwrap();
    cut_ahead(&mut h.app, &d);
    assert_eq!(h.app.preview.sealed, ["Block"]);
    h.app.session.revision += 1;
    cut_ahead(&mut h.app, &d);
    assert!(h.app.preview.sealed.is_empty(), "the design changed");
}

/// #35111: the window of a new pocket says that it leaves a closed cavity while it can still be
/// changed, which its preview (the tool alone) cannot know. The note goes when the pocket breaks
/// through the top (12 mm up from half way in the 20 mm block) or cuts nothing (New Body), stays
/// while a newer depth is worked out, and OK takes the cut already worked out for it. The pocket is
/// 36 pi mm3, and its feature keeps its warning in the timeline.
#[test]
fn a_new_cut_says_that_it_leaves_a_closed_cavity() {
    let mut h = magnet_block();
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    pick_extrude(&mut h, CUT);
    set_distance(&mut h, "4 mm");
    assert!(sealed_once_settled(&mut h), "a pocket inside the block");
    assert_eq!(h.app.cut_check.sealed(), ["Block"]);
    set_distance(&mut h, "5 mm");
    h.frames(1);
    assert!(h.app.cut_check.busy() && says_sealed(), "the note stays while the new depth is worked out");
    assert!(sealed_once_settled(&mut h));
    set_distance(&mut h, "12 mm");
    assert!(!sealed_once_settled(&mut h), "the pocket opens on the top face");
    set_distance(&mut h, "4 mm");
    assert!(sealed_once_settled(&mut h));
    pick_extrude(&mut h, NEW);
    assert!(!sealed_once_settled(&mut h), "a new body cuts nothing");
    pick_extrude(&mut h, CUT);
    assert!(sealed_once_settled(&mut h));
    let d = h.app.dialog.as_ref().unwrap();
    let cmds = crate::dialogs::apply_commands(&h.app, d).unwrap();
    assert!(h.app.evaluated_beside(d, &cmds).is_some(), "OK takes the cut worked out beside the window");
    ok(&mut h);
    let volume = h.app.session.model.state().body("Block").map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume).unwrap();
    assert!((volume - (72_000.0 - 36.0 * std::f64::consts::PI)).abs() < 1e-3, "{volume}");
    let id = h.app.session.doc.features.last().unwrap().id;
    let warning = h.app.session.model.result(id).unwrap().warning.clone().unwrap_or_default();
    assert!(warning.contains("closed cavity inside `Block`"), "{warning}");
}

/// #35111: the note goes with its window. A second Extrude started over the first, in the same
/// frame, cuts a pocket that opens on the top face: while its cut is worked out it must not say
/// what was found for the first one, 4 mm deep. The second check is held before it evaluates (a
/// test latch), so what the window shows meanwhile doesn't depend on how fast the kernel is.
#[test]
fn a_note_does_not_stay_for_the_next_window() {
    struct Opens(std::sync::Arc<super::Latch>);
    impl Drop for Opens {
        fn drop(&mut self) {
            self.0.open();
        }
    }
    let mut h = magnet_block();
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    pick_extrude(&mut h, CUT);
    set_distance(&mut h, "4 mm");
    assert!(sealed_once_settled(&mut h), "a pocket inside the block");
    let first = h.app.dialog.as_ref().map(|d| d.opened);
    let latch = std::sync::Arc::new(super::Latch::default());
    let _opens = Opens(latch.clone());
    h.app.cut_check.held = Some(latch.clone());
    h.app.start("solid.extrude");
    assert_ne!(h.app.dialog.as_ref().map(|d| d.opened), first, "another window");
    pick_extrude(&mut h, CUT);
    set_distance(&mut h, "12 mm");
    h.frames(3);
    assert!(h.app.cut_check.busy(), "the second window's cut is being worked out");
    assert!(!says_sealed(), "the first window's note");
    latch.open();
    assert!(!sealed_once_settled(&mut h), "the pocket opens on the top face");
}

/// #35111: the same where the preview runs the cut itself. A Combine that seals a cavity in is open for
/// editing, and one that opens on the top face is opened after it: at no frame does its window say
/// what was found for the first.
#[test]
fn a_note_of_a_combine_does_not_stay_for_the_next_window() {
    let mut h = magnet_block();
    for (name, tool, x, z) in [("Take", "Magnet", 45, 8), ("Open", "Plug", 15, 16)] {
        h.app.run("solid.cylinder", json!({"radius": 4, "height": 4, "base": [x, 15, z], "body_name": tool})).unwrap();
        h.app.run("solid.combine", json!({"name": name, "target": "Block", "tools": [tool], "operation": "cut"})).unwrap();
    }
    h.app.run("select.clear", json!({})).unwrap();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Take"}})).unwrap();
    assert!(sealed_once_settled(&mut h), "a hole inside the block");
    assert_eq!(h.app.preview.sealed, ["Block"]);
    let first = h.app.dialog.as_ref().map(|d| d.opened);
    h.app.dialog = None;
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Open"}})).unwrap();
    assert_ne!(h.app.dialog.as_ref().map(|d| d.opened), first, "another window");
    assert!(!says_sealed(), "the first window's note");
    h.frames(1);
    assert!(!says_sealed(), "the first window's note, a frame later");
    assert!(!sealed_once_settled(&mut h), "the hole opens on the top face");
}

/// #35111: every window that can leave a closed cavity says so when its feature is edited, and none
/// says it of a cut that opens on a face: an Extrude, a sphere and a Revolve, whose previews draw
/// their tool alone, and a Combine, a Pattern and a Mirror, whose previews run the cut. More of the
/// block is cut before each and after it, so the note is about the edited feature's own cut: the
/// sealed slot made first is never named by an open one. The note counts only where the window
/// shows it: a Pattern's rows reach below the fold, so its note has to scroll into view.
#[test]
fn every_window_with_a_cut_says_when_it_is_sealed_in() {
    let pocket = |depth: i32| json!({"name": "Pocket", "sketch": "MagnetSketch", "operation": "cut", "distance": depth});
    let sphere = |z: i32| json!({"name": "Ball", "radius": 3, "center": [30, 15, z], "operation": "cut"});
    let ring = |z: i32| json!({"plane": {"origin": [30, 30, z], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Ring"});
    let cases = |open: bool| {
        let (depth, z) = if open { (12, 19) } else { (4, 10) };
        [
            ("Pocket", vec![("solid.extrude", pocket(depth))]),
            ("Ball", vec![("solid.sphere", sphere(z))]),
            (
                "Groove",
                vec![
                    ("sketch.create", ring(z)),
                    ("sketch.rectangle.two_point", json!({"p0": [4, -2], "p1": [8, 2]})),
                    ("sketch.finish", json!({})),
                    (
                        "solid.revolve",
                        json!({"name": "Groove", "sketch": "Ring", "axis": {"origin": [30, 30, 0], "dir": [0, 0, 1]}, "angle": "360 deg", "operation": "cut"}),
                    ),
                ],
            ),
            (
                "Take",
                vec![
                    ("solid.cylinder", json!({"radius": 4, "height": 4, "base": [45, 15, z - 2], "body_name": "Magnet"})),
                    ("solid.combine", json!({"name": "Take", "target": "Block", "tools": ["Magnet"], "operation": "cut"})),
                ],
            ),
            (
                "Row",
                vec![
                    ("solid.extrude", pocket(depth)),
                    ("solid.pattern.rectangular", json!({"name": "Row", "features": ["Pocket"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 12})),
                ],
            ),
            (
                "Other",
                vec![
                    ("solid.extrude", pocket(depth)),
                    ("solid.mirror", json!({"name": "Other", "features": ["Pocket"], "plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}})),
                ],
            ),
        ]
    };
    for open in [false, true] {
        for (name, made) in cases(open) {
            let mut h = magnet_block();
            h.app
                .run("solid.box", json!({"name": "Slot", "length": 40, "width": 3, "height": 3, "corner": [10, 52, 8], "operation": "cut"}))
                .unwrap();
            for (command, params) in made {
                h.app.run(command, params.clone()).unwrap_or_else(|e| panic!("{name}: {command} {params}: {e}"));
            }
            h.app.run("solid.cylinder", json!({"name": "Bore", "radius": 2, "height": 20, "base": [55, 5, 0], "operation": "cut"})).unwrap();
            h.app.run("select.clear", json!({})).unwrap();
            h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
            assert_eq!(sealed_once_settled(&mut h), !open, "{name}, open: {open}");
        }
    }
}

/// #35111: the window of an edited Pattern draws the copies it leaves out as well, for them to be
/// picked again, but its note is about the ones OK makes. Three balls in a row, 20 mm apart: the
/// first two open into the step cut out above them, and the third is sealed in the higher part.
#[test]
fn a_copy_left_out_of_a_pattern_is_not_said_to_be_sealed_in() {
    for (skip, want) in [(json!([]), true), (json!([3]), false), (json!([2]), true)] {
        let mut h = Harness::new();
        for (command, params) in [
            ("solid.box", json!({"length": 60, "width": 20, "height": 20, "body_name": "Block"})),
            ("solid.box", json!({"length": 40, "width": 20, "height": 8, "corner": [0, 0, 12], "operation": "cut"})),
            ("solid.sphere", json!({"name": "Ball", "radius": 3, "center": [10, 10, 11], "operation": "cut"})),
            ("solid.pattern.rectangular", json!({"name": "Row", "features": ["Ball"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "skip": skip})),
            ("select.clear", json!({})),
        ] {
            h.app.run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Row"}})).unwrap();
        let sealed = sealed_once_settled(&mut h);
        let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(crate::dialogs::pattern_edit_all_copies(&cmds).is_some(), skip != json!([]), "{cmds:?}");
        assert_eq!(sealed, want, "left out: {skip}");
    }
}

/// #35111: a Combine and a Pattern in a design with a part placed away from its component's frame,
/// whose previews draw the placed design, say so too, and not of a cut that opens. Changed to Join,
/// the Combine's window drops the note at once, while its last preview is still the Cut's.
#[test]
fn a_placed_design_says_when_a_cut_is_sealed_in_and_a_join_never_does() {
    for open in [false, true] {
        let mut h = magnet_block();
        let part = h.app.run("component.create", json!({"name": "Aside", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "body_name": "Peg"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.copy", json!({"component": part["component"], "translate": [30, 0, 0]})).unwrap();
        assert!(solidcraft_engine::frames::placed(&h.app.session));
        let (depth, z) = if open { (12, 17) } else { (4, 8) };
        for (command, params) in [
            ("solid.extrude", json!({"name": "Pocket", "sketch": "MagnetSketch", "operation": "cut", "distance": depth})),
            ("solid.pattern.rectangular", json!({"name": "Row", "features": ["Pocket"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 12})),
            ("solid.cylinder", json!({"radius": 4, "height": 4, "base": [45, 15, z], "body_name": "Magnet"})),
            ("solid.combine", json!({"name": "Take", "target": "Block", "tools": ["Magnet"], "operation": "cut"})),
        ] {
            h.app.run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        for name in ["Row", "Take"] {
            h.app.run("select.clear", json!({})).unwrap();
            h.step(&json!({"call": "ui.editFeature", "params": {"feature": name}})).unwrap();
            assert_eq!(sealed_once_settled(&mut h), !open, "{name}, open: {open}");
            if name == "Take" && !open {
                let Some(Kind::Combine { operation, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("a Combine window") };
                *operation = 1;
                h.frames(1);
                assert!(!says_sealed(), "a Join seals nothing, whatever the last preview was");
                assert!(!sealed_once_settled(&mut h));
            }
            h.app.dialog = None;
            h.frames(2);
        }
    }
}

/// #35111: an edited pocket follows its depth too, and its OK works the edit out itself, on the
/// design as it was before the window opened. Made 4 mm deep and then 12 mm, it opens on the top
/// and its feature no longer warns.
#[test]
fn an_edited_cut_says_so_until_it_opens() {
    let mut h = magnet_block();
    h.app.run("solid.extrude", json!({"name": "Pocket", "sketch": "MagnetSketch", "operation": "cut", "distance": 4})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "body_name": "Later"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Pocket"}})).unwrap();
    assert!(sealed_once_settled(&mut h));
    let d = h.app.dialog.as_ref().unwrap();
    let cmds = crate::dialogs::apply_commands(&h.app, d).unwrap();
    assert!(h.app.cut_check.joined_for(&cmds, h.app.session.revision).is_some() && h.app.evaluated_beside(d, &cmds).is_none());
    set_distance(&mut h, "12 mm");
    assert!(!sealed_once_settled(&mut h));
    ok(&mut h);
    let pocket = h.app.session.doc.find_feature("Pocket").unwrap().id;
    let result = h.app.session.model.result(pocket).unwrap();
    assert_eq!((&result.warning, &result.error), (&None, &None));
    let volume = h.app.session.model.state().body("Block").map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume).unwrap();
    assert!((volume - (72_000.0 - 90.0 * std::f64::consts::PI)).abs() < 1e-3, "{volume}");
}
