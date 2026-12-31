//! Context-menu actions for the selection, model geometry, sketches, notes and drawings.

use crate::SolveApp;
use crate::context_menu::{
    ALIGN_MARKS, COPY_TO_SHEET, HIDE_AUTO_MARK, MOVE_TO_SHEET, SHOW_HIDDEN_AUTO_MARKS, TITLE_LOGO, TITLE_LOGO_REMOVE, id_of, restore_picked, strs,
    title_logo, to_sheet,
};
use crate::ui_kit::Item;
use egui::Pos2;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::geom::MeshGeom;

pub(crate) fn run(app: &mut SolveApp, item: &Item, p: &Value, _bodies: &[String], at: Pos2) -> bool {
    match item.id.as_str() {
        "ui.addNoteHere" => {
            let at = p.get("anchor").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<_>>());
            if let Some([x, y, z]) = at.as_deref() {
                crate::model_notes::start_at(app, [*x, *y, *z]);
            }
        }
        "ui.editNote" => {
            if let Some(note) = p.get("note").and_then(ObjectId::from_json) {
                crate::model_notes::edit(app, note);
            }
        }
        "ui.hideNote" => {
            if let Some(note) = p.get("note").and_then(ObjectId::from_json) {
                crate::model_notes::hide(app, note);
            }
        }
        "ui.deleteNote" => {
            if let Some(note) = p.get("note").and_then(ObjectId::from_json) {
                crate::model_notes::delete(app, note);
            }
        }
        "ui.editAnnotation" => {
            if let Some(id) = id_of(p, "annotation") {
                crate::model_gdt::edit(app, id);
            }
        }
        "ui.deleteAnnotation" => {
            if let Some(id) = id_of(p, "annotation") {
                crate::model_gdt::delete(app, id);
            }
        }
        // On a plane, a saved view, or one frame, datum feature or plane dimension.
        "ui.arrangeAnnotations" => {
            let annotation = id_of(p, "annotation");
            let datum = annotation.is_some_and(|id| app.session.doc.annotations.datum(id).is_some());
            let params = match (p.get("view"), annotation, p.get("dimension")) {
                (Some(view), ..) => json!({ "view": view }),
                (_, Some(id), _) if datum => json!({ "items": [{ "datum": id }] }),
                (_, Some(id), _) => json!({ "items": [{ "frame": id }] }),
                (.., Some(dimension)) => json!({ "items": [{ "plane": p.get("plane"), "dimension": dimension }] }),
                _ => json!({ "plane": p.get("plane") }),
            };
            crate::model_arrange::start(app, params);
        }
        "ui.annotateOnPlane" => {
            if let Some(plane) = id_of(p, "plane") {
                crate::model_gdt::annotate_on(app, plane);
            }
        }
        "ui.deleteAnnotationPlane" => {
            if let Some(plane) = id_of(p, "plane")
                && let Err(why) = app.run("annotation.plane.delete", json!({ "plane": plane }))
            {
                app.set_status(why, true);
            }
        }
        "ui.deletePlaneDimension" => {
            if let (Some(plane), Some(dimension)) = (id_of(p, "plane"), p.get("dimension").and_then(|d| d.as_str()))
                && let Err(why) = app.run("sketch.delete", json!({ "sketch": plane, "entities": [dimension] }))
            {
                app.set_status(why, true);
            }
        }
        "ui.selectOther" => {
            // The list picks instead of the right-click.
            restore_picked(app, at);
            let held = app.menu.opened.filter(|(opened, _)| *opened == at).map(|(_, held)| held).unwrap_or_default();
            crate::select_other::open(app, at, held);
        }
        "ui.delete" => delete(app),
        "ui.removeTubes" => {
            crate::dialogs_frame::remove_picked(app);
        }
        "ui.loftAddConnector" => crate::loft_handles::add_from_menu(app),
        "ui.tsplineSplit" => crate::tspline_edit::split(app),
        "ui.tsplineSplitLengthwise" => crate::tspline_edit::split_lengthwise(app),
        "ui.tsplineSplitCrosswise" => crate::tspline_edit::split_crosswise(app),
        "ui.tsplineMerge" => crate::tspline_edit::merge(app),
        "ui.tsplineSplitStar" => crate::tspline_edit::split_star(app),
        "ui.tsplineMergeStar" => crate::tspline_edit::merge_star(app),
        "ui.tsplineFinish" => crate::tspline_edit::finish(app),
        "ui.tsplineCancel" => crate::tspline_edit::cancel(app),
        "ui.tsplineAttachG0" | "ui.tsplineAttachG1" | "ui.tsplineAttachG2" => crate::tspline_edit::begin_attach(app, p),
        "ui.tsplineContinuityG0" | "ui.tsplineContinuityG1" | "ui.tsplineContinuityG2" | "ui.tsplineContinuityAsFace" => {
            crate::tspline_edit::reattach(app, p)
        }
        "ui.tsplineAllG0" | "ui.tsplineAllG1" | "ui.tsplineAllG2" | "ui.tsplineAllAsFace" => crate::tspline_edit::set_all_sides(app, p),
        "ui.tsplineDetach" => crate::tspline_edit::detach(app),
        "ui.tsplineBandThin50" | "ui.tsplineBandThin25" | "ui.tsplineBandThin10" | "ui.tsplineBandSpread" => crate::tspline_edit::set_band(app, p),
        "ui.tsplineAutomatic" => crate::tspline_edit::automatic(app),
        "ui.tsplineEdgeG0" | "ui.tsplineEdgeG1" | "ui.tsplineEdgeG2" | "ui.tsplineEdgeAsFace" => crate::tspline_edit::set_edge_order(app, p),
        "ui.tsplineRimMarkHere" => crate::tspline_edit::mark_here(app),
        "ui.tsplineRimCorner" | "ui.tsplineRimStraight" | "ui.tsplineRimRemove" => crate::tspline_rim::menu_act(app, item.id.as_str()),
        "ui.togglePlacementDiameter" => {
            if !crate::dim_view::toggle_radial_placement(app)
                && let Some(t) = app.tool.as_mut()
            {
                crate::sketch_dims::toggle_radial(t);
            }
        }
        // As Esc: the shape goes, the tool stays for the next one.
        "ui.cancelShape" => {
            if app.tool.as_ref().is_some_and(|t| crate::sketch_dims::radial_shape_is_arc(t).is_some()) {
                crate::tools::finish(app);
            }
        }
        "ui.horizontalConstraint" | "ui.verticalConstraint" => {
            let selection = app.session.selection.clone();
            let keep_midpoints = selection.iter().any(|s| matches!(s, Sel::SketchMidpoint { .. }));
            if app.run("sketch.constraint.horizontal_vertical", p.clone()).is_ok() && keep_midpoints {
                let _ = app.run("select.set", json!({"items": selection}));
            }
        }
        "ui.drawingEdit" => {
            if let Some(object) = p.get("object").and_then(Value::as_str).and_then(solidcraft_engine::doc::ids::decode) {
                crate::drawing_workspace::edit(app, object, at);
            }
        }
        "ui.drawingRenameView" => {
            if let Some(view) = p.get("object").and_then(Value::as_str).and_then(solidcraft_engine::doc::ids::decode) {
                crate::drawing_workspace::rename_view(app, view);
            }
        }
        "ui.drawingHideBody" => {
            if let Some(view) = p.get("view").and_then(Value::as_str).and_then(solidcraft_engine::doc::ids::decode)
                && let Ok(body) =
                    serde_json::from_value::<solidcraft_engine::doc::drawing_view::HiddenBody>(json!({"path": p["path"], "body": p["body"]}))
                && let Err(error) = crate::drawing_workspace::hide_body_in_view(app, view, body)
            {
                app.set_status(error, true);
            }
        }
        ALIGN_MARKS => {
            let marks = strs(p, "marks").iter().filter_map(|mark| solidcraft_engine::doc::ids::decode(mark)).collect();
            crate::drawing_workspace::start_aligning_marks(app, marks);
        }
        HIDE_AUTO_MARK => {
            if let Some(view) = p.get("view").and_then(Value::as_str).and_then(solidcraft_engine::doc::ids::decode) {
                crate::drawing_sheet_page::auto_marks::hide(app, view, p["reference"].clone());
            }
        }
        SHOW_HIDDEN_AUTO_MARKS => {
            if let Some(view) = p.get("view").and_then(Value::as_str).and_then(solidcraft_engine::doc::ids::decode) {
                crate::drawing_sheet_page::auto_marks::show_hidden(app, view);
            }
        }
        TITLE_LOGO | TITLE_LOGO_REMOVE => title_logo(app, item.id == TITLE_LOGO_REMOVE, p.clone()),
        MOVE_TO_SHEET | COPY_TO_SHEET if item.params.is_some() => to_sheet(app, &item.id, p.clone()),
        "drawing.view.projected.planned" if item.params.is_some() => {
            if let Some(parent) = p.get("parent").and_then(Value::as_str).and_then(solidcraft_engine::doc::ids::decode) {
                crate::drawing_workspace::start_projected(app, parent);
            }
        }
        "drawing.view.section.planned" if item.params.is_some() => {
            if let Some(parent) = p.get("parent").and_then(Value::as_str).and_then(solidcraft_engine::doc::ids::decode) {
                crate::drawing_workspace::start_section(app, parent);
            }
        }
        "ui.finishSketch" => app.finish_sketch(),
        "ui.cancelSketch" => app.cancel_sketch(),
        "ui.pasteInPlace" => drop(crate::edit_clipboard::paste_sketch(app, None, crate::edit_clipboard::SketchPaste::InPlace)),
        "ui.editOffsetCurve" => {
            if let Some(link) = p.get("link").and_then(Value::as_str) {
                crate::dialogs_offset_curve::edit(app, link);
            }
        }
        "ui.editHelix" => {
            if let Some(link) = p.get("link").and_then(Value::as_str) {
                crate::dialogs_helix::edit(app, link);
            }
        }
        "ui.editEquationCurve" => {
            if let Some(id) = p.get("curve").and_then(Value::as_str) {
                crate::sketch_modify_ui::edit_equation(app, id);
            }
        }
        "ui.editSketchPattern" => {
            if let Some(id) = p.get("pattern").and_then(Value::as_str) {
                crate::sketch_modify_ui::edit_pattern(app, id);
            }
        }
        "ui.deleteFeatures" | "ui.deleteAfterMarker" => {
            let ids: Vec<u64> = p.get("features").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).collect();
            if !ids.is_empty() {
                crate::timeline::delete_features(app, ids);
            }
        }
        "ui.tangentChain" => tangent_chain(app),
        "ui.clear" => drop(app.run("select.clear", json!({}))),
        // One command for the whole selection: all fixed unless all already are.
        "ui.fix" => drop(app.run("sketch.constraint.fix", json!({ "entities": strs(p, "entities") }))),
        "form.refined_weld.remove" if item.params.is_some() => drop(app.run_heavy(&item.id, p.clone())),
        _ => return false,
    }
    true
}

/// Delete what is selected: sketch entities, features, and bodies (a Remove feature).
pub fn delete(app: &mut SolveApp) {
    crate::delete::delete_selection(app);
}

/// Add the edges that continue the selected edges smoothly to the selection.
fn tangent_chain(app: &mut SolveApp) {
    let st = crate::open_meshing::session_world(&app.session);
    let mut out: Vec<Sel> = Vec::new();
    for s in &app.session.selection {
        let Sel::Edge { body, index, .. } = s else { continue };
        let Some(b) = st.body(body) else { continue };
        let m = b.mesh();
        for i in m.tangent_chain(*index, solidcraft_engine::geom::TANGENT_CHAIN) {
            let Some(e) = m.edges.get(i) else { continue };
            let Some(mid) = e.get(e.len() / 2).copied() else { continue };
            let x = Sel::Edge { body: body.clone(), index: i, point: mid };
            if !out.iter().any(|y| matches!(y, Sel::Edge { body: bb, index: ii, .. } if bb == body && *ii == i)) {
                out.push(x);
            }
        }
    }
    if !out.is_empty() {
        let _ = app.run("select.set", json!({ "items": out }));
    }
}
