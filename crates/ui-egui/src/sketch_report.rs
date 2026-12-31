//! The Sketch report window (#6262): what `sketch.inspect` says about the active sketch, for
//! people. The solver status and degrees of freedom left, how many curves, points and
//! constraints the sketch has, and which curves and points are not fully constrained yet.
//! A click on one of those rows selects it and brings it into view. Copy JSON puts the whole
//! `sketch.inspect` result on the clipboard. `ui.start` of `sketch.inspect` (its ribbon
//! button) opens it; `engine.execute` still only returns the JSON.
//! The report follows edits while it is open.

use std::collections::HashSet;

use serde_json::Value;

use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::ui_kit;

/// Rows of unconstrained curves and points shown before the list scrolls.
const LIST_ROWS: f32 = 8.0;

/// The open report: the last `sketch.inspect` result, or why there is none.
pub struct SketchReport {
    /// The session revision the report was read at.
    pub revision: u64,
    /// The sketch the report is about (the active one when the window opened).
    pub sketch: Option<u64>,
    pub result: Result<Value, String>,
}

fn read(app: &mut SolveApp, sketch: Option<u64>) -> Result<Value, String> {
    let params = match sketch {
        Some(id) => serde_json::json!({ "sketch": id }),
        None => serde_json::json!({}),
    };
    app.session.execute("sketch.inspect", &params).map_err(|e| e.to_string())
}

/// Open the report on the active sketch.
pub fn open(app: &mut SolveApp) {
    let sketch = app.session.active_sketch;
    let result = read(app, sketch);
    app.sketch_report = Some(SketchReport { revision: app.session.revision, sketch, result });
}

/// The stable names of entries that are not fully constrained, also used in scenario handles.
pub fn loose(v: &Value, list: &str) -> Vec<String> {
    loose_entries(v, list).into_iter().map(|(id, kind)| row_name(&id, kind)).collect()
}

fn row_name(id: &str, kind: Option<&str>) -> String {
    kind.map_or_else(|| id.to_string(), |kind| format!("{id} ({kind})"))
}

/// Translate the curve type for the cell only. The id belongs to the design.
fn shown_name(id: &str, kind: Option<&str>) -> String {
    let kind = match kind {
        Some("line") => tr!("ui.line"),
        Some("circle") => tr!("ui.circle"),
        Some("arc") => tr!("ui.arc"),
        Some("ellipse") => tr!("ui.ellipse"),
        Some("spline") => tr!("ui.spline"),
        Some("conic") => tr!("ui.conic_curve"),
        _ => return row_name(id, kind),
    };
    tr!("ui.sketch_report.curve_name", id = id, kind = kind)
}

/// Keep the id and the optional curve type separate until the report draws the row.
fn loose_entries<'a>(v: &'a Value, list: &str) -> Vec<(String, Option<&'a str>)> {
    v[list]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|e| !e["fully_constrained"].as_bool().unwrap_or(false))
                .map(|e| {
                    let id = e["id"].as_str().map(str::to_string).unwrap_or_else(|| e["id"].to_string());
                    (id, e["type"].as_str())
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What the window leaves out of the count and the list with the sketch panel's option on
/// (#28954): the freedoms to show instead, and the construction curves and the points only they
/// use, by id. None while the option is off, and for a sketch that doesn't solve: its whole count
/// is shown, so its whole list is too. Copy JSON keeps the whole report.
fn without_construction(app: &SolveApp, sketch: Option<u64>) -> Option<(usize, HashSet<String>)> {
    if !crate::sketch_freedom::without_construction(app) {
        return None;
    }
    let world = crate::open_meshing::session_world(&app.session);
    // A report opened with no sketch open reads the open one ([`read`]).
    let id = sketch.or(app.session.active_sketch)?;
    let solved = world.sketch(id).filter(|ss| ss.report.ok())?;
    let dof = crate::sketch_freedom::shown(app, &world, id)?;
    let sk = &solved.sketch;
    let parts = sk.construction_parts();
    let curves = sk.curves.iter().enumerate().filter(|(i, _)| parts.curve(*i)).map(|(_, c)| c.id.clone());
    let points = sk.points.iter().enumerate().filter(|(i, _)| parts.point(*i)).map(|(_, p)| p.id.clone());
    Some((dof, curves.chain(points).collect()))
}

/// The selection a row of the list stands for.
fn row_sel(list: &str, id: &str) -> Sel {
    if list == "points" { Sel::SketchPoint { id: id.to_string() } } else { Sel::SketchCurve { id: id.to_string(), sketch: None } }
}

/// Select a loose curve or point and bring it into view. The box framed is at least a fifth of
/// the sketch across, so a point or a short line is shown with what is around it, not alone.
fn show_in_view(app: &mut SolveApp, sel: Sel) {
    if app.run("select.set", serde_json::json!({ "items": [sel] })).is_err() {
        return;
    }
    let Some(bounds) = crate::viewport::selection_bounds(app) else { return };
    let st = crate::open_meshing::shown_world(app);
    // The sketch's box in the world, from two opposite corners: its diagonal is the sketch's.
    let mut sketch = solidcraft_engine::geom::Aabb3::EMPTY;
    if let Some(ss) = app.session.active_sketch.and_then(|id| st.sketch(id))
        && let Some((lo, hi)) = ss.sketch.bounds()
    {
        sketch.add(ss.plane.to_world(lo));
        sketch.add(ss.plane.to_world(hi));
    }
    let across = if sketch.is_empty() { 0.0 } else { sketch.diagonal() };
    let pad = ((across / 5.0 - bounds.diagonal()) / 2.0).max(0.0);
    app.frame_bounds(if pad > 0.0 { bounds.inflated(pad) } else { bounds });
}

fn count(v: &Value, list: &str) -> usize {
    v[list].as_array().map_or(0, Vec::len)
}

/// A solved sketch can still have degrees of freedom.
fn status(v: &Value) -> String {
    match &v["status"] {
        Value::String(s) if s == "solved" => tr!("ui.sketch_report.solved").to_string(),
        Value::String(s) if s == "failed" => tr!("ui.sketch_report.failed").to_string(),
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Draw the window when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut r) = app.sketch_report.take() else { return };
    if r.revision != app.session.revision {
        r.revision = app.session.revision;
        r.result = read(app, r.sketch);
    }
    let selected = app.session.selection.clone();
    let left_out = without_construction(app, r.sketch);
    let mut clicked = None;
    let title = solidcraft_ui_text::tr_label("Sketch Report");
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_sketch_report"), "inspect", title)
        .fields()
        .actions("", tr!("ui.close"), None)
        .show(ctx, true, |ui| match &r.result {
            Err(e) => {
                ui_kit::text(ui, e, ui_kit::Text::Error("error"));
            }
            Ok(v) => {
                let name = v["name"].as_str().unwrap_or_default();
                ui_kit::row(ui, solidcraft_ui_text::tr_label("Sketch"), |ui| ui_kit::text(ui, &crate::i18n::tr_name(name), ui_kit::Text::Cell));
                ui_kit::row(ui, solidcraft_ui_text::tr_label("Status"), |ui| ui_kit::text(ui, &status(v), ui_kit::Text::Cell));
                let dof = left_out.as_ref().map(|(dof, _)| *dof as u64).or_else(|| v["dof"].as_u64());
                let dof = dof.map(|d| d.to_string()).unwrap_or_else(|| v["dof"].to_string());
                ui_kit::row(ui, solidcraft_ui_text::tr_label("Degrees of freedom"), |ui| ui_kit::text(ui, &dof, ui_kit::Text::Cell));
                let construction = v["curves"].as_array().map_or(0, |a| a.iter().filter(|c| c["construction"].as_bool() == Some(true)).count());
                let total = count(v, "curves").to_string();
                let curves = if construction > 0 {
                    tr!("ui.sketch_report.construction_count", count = &total, construction = &construction.to_string())
                } else {
                    total
                };
                ui_kit::row(ui, solidcraft_ui_text::tr_label("Curves"), |ui| ui_kit::text(ui, &curves, ui_kit::Text::Cell));
                for (label, list) in [("Points", "points"), ("Constraints", "constraints"), ("Profiles", "profiles")] {
                    ui_kit::row(ui, solidcraft_ui_text::tr_label(label), |ui| ui_kit::text(ui, &count(v, list).to_string(), ui_kit::Text::Cell));
                }
                let listed = |list| {
                    let mut entries = loose_entries(v, list);
                    entries.retain(|(id, _)| left_out.as_ref().is_none_or(|(_, ids)| !ids.contains(id)));
                    entries
                };
                let (curves, points) = (listed("curves"), listed("points"));
                if curves.is_empty() && points.is_empty() {
                    ui_kit::text(ui, solidcraft_ui_text::tr_label("Everything is fully constrained."), ui_kit::Text::Note("all_constrained"));
                } else {
                    let heading = format!("{} ({})", solidcraft_ui_text::tr_label("Not fully constrained"), curves.len() + points.len());
                    ui_kit::section(ui, "sc_sketch_report_loose", &heading, true, |ui| {
                        let columns = [
                            ui_kit::Column::new(tr!("report.type"), 1.0).flex(),
                            ui_kit::Column::new(solidcraft_ui_text::tr_label("Name"), 2.0).flex(),
                        ];
                        ui_kit::report_list(ui, "sketch_loose", ui_kit::table_row_height() * LIST_ROWS, &columns, "", |ui, table| {
                            // A click on a row selects that curve or point and frames it.
                            for (label, caption, list, entries) in
                                [("Curve", tr!("ui.sketch_report.curve"), "curves", &curves), ("Point", tr!("ui.point"), "points", &points)]
                            {
                                for (id, kind) in entries {
                                    let sel = row_sel(list, id);
                                    let name = row_name(id, *kind);
                                    // The text cells take the click over the row, so each counts.
                                    let mut hit = false;
                                    let response = table.row(ui, &format!("{label}:{name}"), selected.contains(&sel), |row| {
                                        hit |= row.cell(|ui| ui_kit::text(ui, caption, ui_kit::Text::Cell)).clicked();
                                        hit |= row.cell(|ui| ui_kit::text(ui, &shown_name(id, *kind), ui_kit::Text::Cell)).clicked();
                                    });
                                    if hit || response.clicked() {
                                        clicked = Some(sel);
                                    }
                                }
                            }
                        });
                    });
                }
                if ui_kit::icon_label_button(ui, solidcraft_ui_text::tr_label("Copy JSON"), "copy", true, false).clicked() {
                    ctx.copy_text(serde_json::to_string_pretty(v).unwrap_or_default());
                }
            }
        });
    if closed || action != ui_kit::Action::None {
        return;
    }
    app.sketch_report = Some(r);
    if let Some(sel) = clicked {
        show_in_view(app, sel);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::scenario::Harness;

    #[test]
    fn french_report_translates_the_result_and_curve_types_but_keeps_the_command_data() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "fr".into();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [24, 3]], "ids": ["edge"], "construction": true})).unwrap();
        h.step(&json!({"start": "sketch.inspect"})).unwrap();
        h.frames(3);
        let report = h.app.sketch_report.as_ref().unwrap().result.as_ref().unwrap();
        assert_eq!(report["status"], "solved");
        assert_eq!(report["curves"][0]["type"], "line");
        assert_eq!(super::loose(report, "curves"), ["edge (line)"]);
        assert!(crate::scenario::rect_of("dialog:table:sketch_loose:Curve:edge (line)").is_some());
        for text in ["Esquisse1", "Résolution réussie", "1 (dont 1 de construction)", "Courbe", "edge (Ligne)"] {
            assert!(h.widget(text).is_some(), "{text}");
        }
    }

    #[test]
    fn the_ribbon_button_opens_a_report_that_follows_the_sketch() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [10, 0]]})).unwrap();
        h.step(&json!({"start": "sketch.inspect"})).unwrap();
        h.frames(2);
        let r = h.app.sketch_report.as_ref().expect("the button opens the report");
        let v = r.result.as_ref().expect("the active sketch is inspected");
        assert_eq!(v["curves"].as_array().map(Vec::len), Some(1));
        assert_eq!(super::loose(v, "curves").len(), 1, "a free line is not fully constrained");
        h.app.run("sketch.line", json!({"points": [[10, 0], [10, 10]]})).unwrap();
        h.frames(2);
        let v = h.app.sketch_report.as_ref().unwrap().result.as_ref().unwrap();
        assert_eq!(v["curves"].as_array().map(Vec::len), Some(2), "the report follows edits");
        let loose = super::loose(v, "curves");
        for id in loose {
            assert!(crate::scenario::rect_of(&format!("dialog:table:sketch_loose:Curve:{id}")).is_some(), "the live report keeps every free curve");
        }
        // Closing it changes nothing in the design.
        let undo = h.app.session.undo.len();
        h.frames(4);
        assert!(crate::scenario::handle_at("dialog:cancel").is_some(), "the window is drawn");
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        h.frames(2);
        assert!(h.app.sketch_report.is_none());
        assert_eq!(h.app.session.undo.len(), undo);
    }

    #[test]
    fn a_click_on_a_loose_row_selects_it_and_brings_it_into_view() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        // A big outline and, far from it, a short free line: the one to find.
        h.app.run("sketch.line", json!({"points": [[0, 0], [200, 0], [200, 100], [0, 100]], "closed": true})).unwrap();
        h.app.run("sketch.line", json!({"points": [[300, 300], [301, 300]], "ids": ["short"]})).unwrap();
        h.step(&json!({"start": "sketch.inspect"})).unwrap();
        h.frames(4);
        let v = h.app.sketch_report.as_ref().and_then(|r| r.result.as_ref().ok()).expect("the report is open").clone();
        let (id, kind) = super::loose_entries(&v, "curves").into_iter().find(|(id, _)| id == "short").expect("the short line is listed");
        let name = super::row_name(&id, kind);
        assert_eq!(name, "short (line)");
        let at = crate::scenario::rect_of(&format!("dialog:table:sketch_loose:Curve:{name}")).expect("its row is drawn").center();
        // The squared distance from the camera target to the short line's middle.
        let far = |c: cad_values::Vec3| (c.x - 300.5) * (c.x - 300.5) + (c.y - 300.0) * (c.y - 300.0);
        let before = far(h.app.cam.target);
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(30);
        assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::SketchCurve { id, sketch: None }], "the row selects its curve");
        assert!(far(h.app.cam.target) < before / 4.0, "the view moves to the curve: {} from {before}", far(h.app.cam.target));
        assert!(h.app.sketch_report.is_some(), "the report stays open to pick the next one");
    }

    #[test]
    fn the_command_is_on_the_sketch_tab() {
        let spec = solidcraft_engine_app::find_command("sketch.inspect").unwrap();
        assert_eq!((spec.tab, spec.panel), ("SKETCH", "INSPECT"));
        // While a sketch is open the Sketch tab shows it, not the Inspect tab's drop-down.
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.frames(3);
        let at = crate::scenario::handle_at("toolbar:sketch.inspect").expect("the button is on the ribbon");
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(2);
        assert!(h.app.sketch_report.is_some(), "clicking the ribbon button opens the report");
    }
}
