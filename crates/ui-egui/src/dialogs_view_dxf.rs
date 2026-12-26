//! Export the camera at the instant Export is pressed, with a remembered hidden-edge choice
//! and a remembered zero point (the camera target or the model's origin). Tangent edges are
//! exported unless the dialog is told to leave them out, each time it opens.
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Accessory, Field, Numeric};
use crate::{SolveApp, dialogs::Kind, selection::SelInput};
use serde_json::json;

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "file.export_view_dxf").then(|| {
        let tolerance = app.preferences.view_dxf_tolerance;
        let tolerance = if tolerance.is_finite() && (0.0001..=1.0).contains(&tolerance) { tolerance } else { 0.01 };
        let zero_origin = app.preferences.view_dxf_zero == "origin";
        (Kind::ViewDxf { dashed: app.preferences.view_dxf_dashed, tolerance, zero_origin, omit_tangent: false }, Vec::new())
    })
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, dashed: &mut bool, tolerance: &mut f64, zero_origin: &mut bool, omit_tangent: &mut bool) {
    let (mut edges, mut zero) = (usize::from(*dashed), usize::from(*zero_origin));
    let mut tangent = usize::from(*omit_tangent);
    let managed = |id, locked, fields| Field::accessory(id, Accessory::Managed { locked, children: fields });
    let edge_choices = [("Do not export hidden edges", "dialog:dxf:omit"), ("Export hidden edges as dashed lines", "dialog:dxf:dashed")];
    let tangent_choices = [("dxf.tangent_keep", "dialog:dxf:tangent_keep"), ("dxf.tangent_omit", "dialog:dxf:tangent_omit")];
    let zero_choices = [("dxf.zero_target", "dialog:dxf:zero_target"), ("dxf.zero_origin", "dialog:dxf:zero_origin")];
    host.show([
        managed(
            "edges_policy",
            app.policy.locks("view_dxf_dashed"),
            vec![Field::accessory("hidden", Accessory::PickList { label: "Hidden edges", selected: &mut edges, choices: &edge_choices })],
        ),
        Field::accessory("tangent", Accessory::PickList { label: "ui.drawing_panel.tangent", selected: &mut tangent, choices: &tangent_choices }),
        managed(
            "zero_policy",
            app.policy.locks("view_dxf_zero"),
            vec![Field::accessory("zero", Accessory::PickList { label: "dxf.zero", selected: &mut zero, choices: &zero_choices })],
        ),
        Field::hint("zero_help", tr!(app, "dxf.zero_help")),
        managed(
            "tolerance_policy",
            app.policy.locks("view_dxf_tolerance"),
            vec![
                Field::numeric(
                    "tolerance",
                    Numeric::BoundedLength(tr!(app, "dxf.tolerance"), tolerance, &app.session.doc.units, 8, 0.0001..=1.0, 0.001),
                )
                .target("dialog:dxf:tolerance"),
            ],
        ),
    ]);
    *dashed = edges == 1;
    *zero_origin = zero == 1;
    *omit_tangent = tangent == 1;
    let projection = app.tr_label(if export_camera(app).fov > 0.0 { "Current perspective view" } else { "Current orthographic view (1:1 mm)" });
    let mut fields = vec![Field::hint("projection", projection), Field::hint("tolerance_help", app.tr_label("dxf.tolerance_help"))];
    if !crate::viewport::section_planes(app).is_empty() {
        fields.push(Field::hint("sectioned", tr!(app, "dxf.sectioned")));
    }
    host.show(fields);
}

/// The camera as the window draws it (#30975): `app.cam.fov` is only the stored angle, so the
/// Perspective view switch decides whether the drawing is perspective or orthographic.
fn export_camera(app: &SolveApp) -> solidcraft_viewport::Camera {
    crate::control::drawn(app)
}

pub fn run(app: &mut SolveApp, dashed: bool, tolerance: f64, zero_origin: bool, omit_tangent: bool) -> Result<(), String> {
    let tolerance_locked = app.policy.locks("view_dxf_tolerance");
    let tolerance = if tolerance_locked { app.preferences.view_dxf_tolerance } else { tolerance };
    if !solidcraft_engine::cmd::view_dxf_exportable(&app.session) {
        return Err(app.tr_label("No visible bodies or sketches to export.").into());
    }
    if !tolerance.is_finite() || !(0.0001..=1.0).contains(&tolerance) {
        return Err(app.tr_label("dxf.invalid_tolerance").into());
    }
    // A locked choice stays the organization's; the person's own one is kept by the policy.
    if !app.policy.locks("view_dxf_dashed") {
        app.preferences.view_dxf_dashed = dashed;
    }
    if !tolerance_locked {
        app.preferences.view_dxf_tolerance = tolerance;
    }
    if !app.policy.locks("view_dxf_zero") {
        app.preferences.view_dxf_zero = if zero_origin { "origin" } else { "target" }.into();
    }
    let camera = export_camera(app);
    // The view as it is shown (#22913). A Section Analysis is the design's own: the export reads it
    // there, with what it shows of the model (#40154). A sketch's Slice stands in for it in the window alone.
    let slice = crate::viewport::slice_plane(app)
        .map(|(origin, normal)| json!([{"origin": [origin.x, origin.y, origin.z], "normal": [normal.x, normal.y, normal.z]}]));
    app.pick_save(&format!("{}-view.dxf", app.session.doc.name), &["dxf"], move |app, path| {
        if let Some(path) = path {
            let mut params = json!({"camera":camera,"hidden":if dashed {"dashed"} else {"omit"},"tolerance":tolerance,"zero":if zero_origin {"origin"} else {"target"},"curves":"arcs","tangent_edges":!omit_tangent,"path":path});
            if let Some(slice) = slice {
                params["section"] = slice;
            }
            let mut request = crate::file_load::Request::new(&path, crate::file_load::Kind::ExportDxf);
            request.options = params.as_object().cloned().unwrap_or_default();
            let _ = crate::file_load::begin_request(app, request);
        }
    });
    Ok(())
}

pub(crate) fn progress_text(work: Option<(&str, usize, usize)>) -> String {
    let (stage, done, total) = work.unwrap_or(("dxf_meshes", 0, 1));
    let label = match stage {
        "dxf_index" => "dxf.progress.index",
        "dxf_projection" => "dxf.progress.projection",
        "dxf_occlusion" => "dxf.progress.occlusion",
        "dxf_write" => "dxf.progress.write",
        _ => "dxf.progress.meshes",
    };
    format!("{}: {done}/{total}", solidcraft_ui_text::tr_label(label))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;
    use solidcraft_viewport::StandardView;

    #[test]
    fn view_dxf_file_menu_exports_with_the_current_camera_and_remembers_hidden_choice() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10})).unwrap();
        h.app.run("solid.cylinder", json!({"radius":3,"height":4,"base":[10,10,0],"operation":"cut"})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.cam.set_view(StandardView::Top);
        h.frames(3);
        h.step(&json!({"click":{"handle":"appbar:folder"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:Export"}})).unwrap();
        h.step(&json!({"click":{"handle":"menu:CAD & 2D"}})).unwrap();
        h.step(&json!({"widget":"Current View as DXF…"})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::ViewDxf { dashed: false, .. })));
        h.step(&json!({"click":{"handle":"dialog:dxf:tolerance"},"double":true})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"0.1"})).unwrap();
        h.step(&json!({"key":"Tab"})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:dxf:dashed"}})).unwrap();
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            assert!(name.ends_with("-view.dxf"));
            assert_eq!(extensions, &["dxf"]);
            Box::pin(std::future::ready(Some(dir.join("view.dxf").to_string_lossy().into_owned())))
        }));
        h.step(&json!({"click":{"handle":"dialog:Export DXF…"}})).unwrap();
        wait_for_export(&mut h);
        let text = std::fs::read_to_string(h.dir.join("view.dxf")).unwrap();
        assert!(text.contains("LWPOLYLINE") && text.contains("HIDDEN"));
        assert!(h.app.dialog.is_none() && h.app.preferences.view_dxf_dashed);
        let saved = h.app.prefs();
        let mut restored = SolveApp::new(Default::default(), Default::default());
        restored.load_prefs(&saved);
        assert!(restored.preferences.view_dxf_dashed);
        assert_eq!(restored.preferences.view_dxf_tolerance, 0.1);
        h.app.start("file.export_view_dxf");
        h.frames(3);
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::ViewDxf { dashed: true, tolerance: 0.1, .. })));
        h.step(&json!({"click":{"handle":"dialog:dxf:omit"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Export DXF…"}})).unwrap();
        wait_for_export(&mut h);
        let text = std::fs::read_to_string(h.dir.join("view.dxf")).unwrap();
        assert!(!text.contains("LWPOLYLINE") && !text.contains("HIDDEN"));
        assert!(!h.app.preferences.view_dxf_dashed);
    }

    #[test]
    fn view_dxf_follows_the_perspective_view_switch_not_the_stored_angle() {
        let mut h = crate::scenario::Harness::new();
        h.app.ui.auto_ortho_faces = false;
        h.app.cam.fov = 0.0;
        h.app.ui.perspective = true;
        assert!(export_camera(&h.app).fov > 0.0, "a perspective view exports in perspective");
        h.app.cam.fov = 0.6;
        h.app.ui.perspective = false;
        assert_eq!(export_camera(&h.app).fov, 0.0, "a parallel view exports orthographic");
    }

    #[test]
    fn inch_dxf_tolerance_is_edited_in_inches_and_kept_in_millimetres() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("document.units", json!({"units":"in"})).unwrap();
        h.app.start("file.export_view_dxf");
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:dxf:tolerance"},"double":true})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"0.001"})).unwrap();
        h.step(&json!({"key":"Tab"})).unwrap();
        let Some(Kind::ViewDxf { tolerance, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no DXF dialog") };
        assert!((*tolerance - 0.0254).abs() < 1e-10, "{tolerance}");
    }

    #[test]
    fn view_dxf_zero_point_choice_puts_the_model_origin_at_the_drawing_zero() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10})).unwrap();
        // The camera looks at the middle of the plate, so the two zero points differ.
        h.app.cam.fov = 0.0;
        h.app.cam.distance = 150.;
        h.app.cam.target = Vec3::new(20., 15., 5.);
        h.app.cam.set_view(StandardView::Top);
        h.frames(3);
        h.app.start("file.export_view_dxf");
        h.frames(3);
        // By default the drawing is centred on the camera target.
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::ViewDxf { zero_origin: false, .. })));
        export_to(&mut h, "target.dxf");
        let (lo, hi) = entity_bounds(&std::fs::read_to_string(h.dir.join("target.dxf")).unwrap());
        assert!(near(lo, -20., -15.) && near(hi, 20., 15.), "{lo:?} {hi:?}");
        // Choosing the model's origin puts the plate's corner at 0,0.
        h.app.start("file.export_view_dxf");
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:dxf:zero_origin"}})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::ViewDxf { zero_origin: true, .. })));
        export_to(&mut h, "origin.dxf");
        let (lo, hi) = entity_bounds(&std::fs::read_to_string(h.dir.join("origin.dxf")).unwrap());
        assert!(near(lo, 0., 0.) && near(hi, 40., 30.), "{lo:?} {hi:?}");
        // The choice is remembered, and the dialog opens on it next time.
        assert_eq!(h.app.preferences.view_dxf_zero, "origin");
        let saved = h.app.prefs();
        let mut restored = SolveApp::new(Default::default(), Default::default());
        restored.load_prefs(&saved);
        assert_eq!(restored.preferences.view_dxf_zero, "origin");
        h.app.start("file.export_view_dxf");
        h.frames(3);
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::ViewDxf { zero_origin: true, .. })));
    }

    /// #22913: with Section Analysis on, the dialog says the view is exported cut and exports it as the
    /// section shows it, instead of refusing.
    #[test]
    fn view_dxf_exports_the_view_cut_by_section_analysis() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10})).unwrap();
        h.app.run("inspect.section", json!({"plane":"YZ","at":20})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.cam.distance = 150.;
        h.app.cam.target = Vec3::new(20., 15., 5.);
        h.app.cam.set_view(StandardView::Top);
        h.frames(3);
        h.app.start("file.export_view_dxf");
        h.frames(3);
        let note = tr!(h.app, "dxf.sectioned").to_string();
        assert!(h.widget(&note).is_some(), "the dialog says the view is exported cut");
        export_to(&mut h, "cut.dxf");
        let (lo, hi) = entity_bounds(&std::fs::read_to_string(h.dir.join("cut.dxf")).unwrap());
        assert!(near(lo, -20., -15.) && near(hi, 0., 15.), "half the plate: {lo:?} {hi:?}");
        // A script's export with no planes of its own runs on the export worker, cut the same way.
        let path = h.dir.join("script.dxf").to_string_lossy().into_owned();
        let mut request = crate::file_load::Request::new(&path, crate::file_load::Kind::ExportDxf);
        request.options = json!({"camera": h.app.cam, "path": path}).as_object().cloned().unwrap_or_default();
        let _ = crate::file_load::begin_request(&mut h.app, request);
        wait_for_export(&mut h);
        let (lo, hi) = entity_bounds(&std::fs::read_to_string(h.dir.join("script.dxf")).unwrap());
        assert!(near(lo, -20., -15.) && near(hi, 0., 15.), "half the plate: {lo:?} {hi:?}");
    }

    /// #40154: while the section shows only its cut faces, the dialog exports those, not the model
    /// behind them: for two planes, and for a slice.
    #[test]
    fn view_dxf_exports_the_cut_faces_alone_while_the_section_shows_only_those() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.cam.distance = 150.;
        h.app.cam.target = Vec3::new(20., 15., 5.);
        h.app.cam.set_view(StandardView::Top);
        h.frames(3);
        // The lines the dialog exports, in the model's x and y.
        let mut exported = |section: &[serde_json::Value], file: &str| -> Vec<[(f64, f64); 2]> {
            for plane in section {
                h.app.run("inspect.section", plane.clone()).unwrap();
            }
            h.app.start("file.export_view_dxf");
            h.frames(3);
            export_to(&mut h, file);
            let drawn = solidcraft_engine::io::read_dxf(&std::fs::read_to_string(h.dir.join(file)).unwrap()).unwrap();
            let line = |g| if let solidcraft_engine::io::Geom2::Line(a, b) = g { Some([a, b].map(|p| (p.x + 20., p.y + 15.))) } else { None };
            drawn.into_iter().filter_map(line).collect()
        };
        let thin = solidcraft_engine::SLICE_MIN_MM + 1e-3;
        let reaches = |lines: &[[(f64, f64); 2]], x: f64, y: f64| lines.iter().flatten().any(|e| (e.0 - x).abs() < thin && (e.1 - y).abs() < thin);
        let across = json!({"origin":[20,0,0],"normal":[1,0,0]});

        // The cuts at x = 20 and y = 12 are there, the corner of the plate they keep is not.
        let planes = [json!({"plane":across,"show_as":"face"}), json!({"plane":{"origin":[0,12,0],"normal":[0,-1,0]},"add":true})];
        let two = exported(&planes, "two.dxf");
        assert!(reaches(&two, 20., 30.) && reaches(&two, 0., 12.) && !reaches(&two, 0., 30.), "{two:?}");
        // The two walls of a slice, and no line across the slab between them.
        let slab = exported(&[json!({"plane":across,"slice":10,"show_as":"face"})], "slice.dxf");
        assert!(reaches(&slab, 15., 30.) && reaches(&slab, 25., 30.), "{slab:?}");
        assert!(slab.iter().all(|[a, b]| (a.0 - b.0).abs() < thin), "{slab:?}");
        // With the model shown again the slab is whole.
        let open = exported(&[json!({"show_as":"model"})], "model.dxf");
        assert!(open.iter().any(|[a, b]| (a.0 - b.0).abs() > 9.), "{open:?}");
    }

    /// #17917: the dialog writes a round hole as one `CIRCLE`, not as a ring of line chords, and has
    /// no setting for it.
    #[test]
    fn view_dxf_writes_round_holes_as_circles() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10})).unwrap();
        h.app.run("solid.cylinder", json!({"radius":5,"height":10,"base":[20,15,0],"operation":"cut"})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.cam.set_view(StandardView::Top);
        h.frames(3);
        h.app.start("file.export_view_dxf");
        h.frames(3);
        assert!(crate::scenario::handle_at("dialog:dxf:curves").is_none(), "no setting for it");
        export_to(&mut h, "circles.dxf");
        let circles = std::fs::read_to_string(h.dir.join("circles.dxf")).unwrap();
        assert!(circles.lines().any(|l| l.trim() == "CIRCLE"), "the hole is one circle");
    }

    /// #37109: the dialog can leave out the edges where a flat face runs into a rounded one. It
    /// starts with them exported each time.
    #[test]
    fn view_dxf_leaves_out_tangent_edges_when_told_to() {
        let mut h = crate::scenario::Harness::new();
        // Also with the last dialog's values remembered, each export starts with every edge.
        h.app.preferences.remember_dialog_values = true;
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10})).unwrap();
        h.app.run("solid.fillet", json!({"edges":[[0,0,5]],"radius":5})).unwrap();
        h.app.cam.fov = 0.0;
        h.app.cam.set_view(StandardView::Front);
        h.frames(3);
        let mut lines = |choice: Option<&str>, name: &str| {
            h.app.start("file.export_view_dxf");
            h.frames(3);
            assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::ViewDxf { omit_tangent: false, .. })));
            if let Some(choice) = choice {
                h.step(&json!({"click":{"handle":choice}})).unwrap();
            }
            export_to(&mut h, name);
            let text = std::fs::read_to_string(h.dir.join(name)).unwrap();
            text.lines().filter(|l| l.trim() == "LINE").count()
        };
        // The outline, and the line where the front face runs into the rounded corner.
        assert_eq!(lines(None, "all.dxf"), 5);
        assert_eq!(lines(Some("dialog:dxf:tangent_omit"), "outline.dxf"), 4);
        assert_eq!(lines(None, "again.dxf"), 5);
    }

    /// Export the open dialog's drawing into the scenario's folder under this name.
    fn export_to(h: &mut crate::scenario::Harness, name: &str) {
        let dir = h.dir.clone();
        let file = name.to_string();
        h.app.services.pick_save = Some(Box::new(move |_name, extensions| {
            assert_eq!(extensions, &["dxf"]);
            Box::pin(std::future::ready(Some(dir.join(&file).to_string_lossy().into_owned())))
        }));
        h.step(&json!({"click":{"handle":"dialog:Export DXF…"}})).unwrap();
        wait_for_export(h);
    }

    /// The drawing's extents: the smallest and the largest x and y of every point the ENTITIES
    /// section draws.
    fn entity_bounds(text: &str) -> ((f64, f64), (f64, f64)) {
        let lines: Vec<&str> = text.lines().collect();
        // The section being read: "pending" is a marker waiting for its name.
        let mut section = "";
        let mut lo = (f64::MAX, f64::MAX);
        let mut hi = (f64::MIN, f64::MIN);
        let mut i = 0;
        while i + 1 < lines.len() {
            let code: i32 = lines[i].trim().parse().unwrap_or(-1);
            let value = lines[i + 1].trim();
            i += 2;
            if code == 0 {
                // A section marker, the end of one, or an entity's type: only the first two
                // change the section being read.
                if value == "SECTION" {
                    section = "pending";
                } else if value == "ENDSEC" {
                    section = "";
                }
                continue;
            }
            if code == 2 && section == "pending" {
                // The name that follows the section marker.
                section = value;
                continue;
            }
            if section != "ENTITIES" {
                continue;
            }
            let (x, y) = match code {
                10 | 11 => (value.parse::<f64>().ok(), None),
                20 | 21 => (None, value.parse::<f64>().ok()),
                _ => continue,
            };
            if let Some(x) = x {
                lo.0 = lo.0.min(x);
                hi.0 = hi.0.max(x);
            }
            if let Some(y) = y {
                lo.1 = lo.1.min(y);
                hi.1 = hi.1.max(y);
            }
        }
        (lo, hi)
    }

    fn near(p: (f64, f64), x: f64, y: f64) -> bool {
        (p.0 - x).abs() < 1e-3 && (p.1 - y).abs() < 1e-3
    }

    fn wait_for_export(h: &mut crate::scenario::Harness) {
        let began = std::time::Instant::now();
        loop {
            h.frames(1);
            if h.app.file_load.idle() && !h.app.file_picker_busy() {
                break;
            }
            assert!(began.elapsed().as_secs() < 10, "export did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}
