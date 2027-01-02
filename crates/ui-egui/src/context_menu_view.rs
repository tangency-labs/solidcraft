//! Context-menu actions for camera navigation, visibility, and section views.

use crate::SolveApp;
use crate::context_menu::{RenameWhat, body_feature, id_of, start_rename};
use crate::ui_kit::Item;
use egui::Pos2;
use serde_json::{Value, json};
use solidcraft_engine::{Sel, doc::FeatureKind, geom::PlaneGeom};

pub(crate) fn run(app: &mut SolveApp, item: &Item, p: &Value, bodies: &[String], at: Pos2) -> bool {
    match item.id.as_str() {
        "ui.hide" => {
            // Through the command, so hiding is one undo step (#2219).
            let _ = app.run("browser.visibility", json!({ "items": bodies, "visible": false }));
        }
        "ui.show" => {
            let _ = app.run("browser.visibility", json!({ "items": bodies, "visible": true }));
        }
        "ui.showAll" => {
            // One command and so one undo step: everything shown, folders and placements included.
            let _ = app.run("browser.visibility", json!({ "folder": "all", "visible": true }));
        }
        "ui.showAllBodies" => {
            // Bodies, placements and the Bodies folders and groups only, in one step: hidden
            // sketches, construction items and joints stay hidden (#22707). On components, those in them
            // alone (#42087).
            let mut shown = json!({ "folder": "bodies", "visible": true });
            if let Some(paths) = p.get("paths") {
                shown["paths"] = paths.clone();
            }
            let _ = app.run("browser.visibility", shown);
        }
        "ui.isolate" if p.get("welds").is_some() => crate::browser::isolate_welds(app, &ids_of(p, "welds").unwrap_or_default()),
        "ui.isolate" => {
            // The picked bodies stay (shown if they were hidden) and everything else goes, other
            // components as components (#7896), in one step.
            if !bodies.is_empty() {
                let _ = app.run("browser.visibility", json!({ "items": bodies, "visible": true, "isolate": true }));
            }
        }
        "ui.unisolate" => {
            // What the Isolates hid comes back, or every body when none is in effect (#8120,
            // #22707); one undo step, as Isolate is.
            let _ = app.run("browser.visibility", json!({ "visible": true, "unisolate": true }));
        }
        "ui.findBrowser" => {
            if let Some(b) = p.get("body").and_then(Value::as_str) {
                // Selected first: the rows above the body stay marked until the selection changes.
                let _ = app.run("select.set", json!({"items": [{"type": "body", "name": b}]}));
                crate::browser::reveal_body(app, b);
            } else if let Some(component) = id_of(p, "component") {
                // A component, at its first placement (a body transfer's source, #26732):
                // selected, so its row stands out also when it was already in view.
                let path = app.session.doc.first_path(component);
                if !path.is_empty() {
                    let _ = app.run("select.set", json!({"items": [{"type": "occurrence", "path": &path}]}));
                    crate::browser::reveal_occurrence(app, &path);
                }
            } else if let Some(id) = id_of(p, "construction") {
                crate::browser::reveal_construction(app, id);
            } else if let Some(features) = ids_of(p, "features") {
                crate::timeline::find_in_browser(app, &features);
            } else if let Some(f) = id_of(p, "feature") {
                crate::timeline::find_in_browser(app, &[f]);
            }
        }
        "ui.findTimeline" => {
            let body = p.get("body").and_then(Value::as_str);
            // A body transfer's bodies: the features that built them, the first one shown. Worked
            // out on the click, not while the menu is drawn: it walks the whole history.
            let built = id_of(p, "transfer").map(|t| transfer_sources(app, t));
            let f = match &built {
                Some(built) => built.first().copied(),
                None => id_of(p, "feature").or_else(|| body.and_then(|b| body_feature(app, b))),
            };
            if let Some(f) = f.filter(|f| app.session.doc.feature(*f).is_some()) {
                // Every selected feature stays selected and has its folders opened. An id that
                // names no feature is left out. `f`, the row the menu was opened on, is revealed
                // last: the Browser has one reveal slot, and the timeline scrolls to `f`.
                let listed = built.unwrap_or_else(|| ids_of(p, "features").unwrap_or_default());
                let others: Vec<u64> = listed.into_iter().filter(|id| *id != f && app.session.doc.feature(*id).is_some()).collect();
                let mut all = others.clone();
                all.push(f);
                all.sort_by_key(|id| app.session.doc.feature_index(*id));
                for other in &others {
                    if app.preferences.history_in_browser {
                        crate::browser::reveal_in_history(app, *other);
                    } else {
                        crate::timeline_left::reveal_feature(app, *other);
                    }
                }
                if app.preferences.history_in_browser {
                    crate::browser::reveal_in_history(app, f);
                } else {
                    app.ui.show_timeline = true;
                    crate::timeline_left::reveal_feature(app, f);
                    // From a face or body, the Browser shows the feature in that body's copy. From a
                    // sketch, plane or feature row there is no body: that row is the Browser's view.
                    if let Some(body) = body {
                        crate::browser::reveal_feature(app, f, body);
                    }
                }
                let items: Vec<Value> = all.iter().map(|id| json!({"type": "feature", "id": id})).collect();
                let _ = app.run("select.set", json!({ "items": items }));
                crate::browser::request_timeline_reveal(app, f);
                let panel = if app.preferences.history_in_browser { "browser" } else { "history" };
                crate::browser::reveal_shared_panel(app, panel);
            }
        }
        "ui.origin" => app.set_origin_shown(!app.origin_shown()),
        "ui.unsection" => drop(app.run("inspect.section", json!({"clear": true}))),
        "ui.analysisVisible" => crate::browser::set_analysis_shown(app, app.session.section_folder.is_some()),
        "ui.nameDimension" => {
            if let Some(constraint) = p.get("constraint").and_then(Value::as_str) {
                crate::dim_view::name_driven(app, constraint);
            }
        }
        "ui.sectionView" => {
            // A face, or an origin or construction plane by its name (#28448).
            let face = p.get("face").and_then(|f| serde_json::from_value::<Sel>(f.clone()).ok());
            let plane = p.get("plane").and_then(Value::as_str).map(|name| Sel::Plane { name: name.to_string(), feature: None });
            if let Some(on) = face.or(plane) {
                section_view(app, on);
            }
        }
        // Removing a section's last plane turns it off.
        "ui.sectionViewOff" | "ui.removeSectionPlane" => {
            if let Some(id) = p.get("plane").and_then(Value::as_u64) {
                drop(app.run("inspect.section", json!({ "remove": id })));
            }
        }
        "ui.editSection" | "ui.editSectionView" => crate::dialogs::edit_section_plane(app, p.get("plane").and_then(Value::as_u64)),
        "ui.sectionVisible" => {
            if let Some(id) = p.get("plane").and_then(Value::as_u64) {
                crate::browser::set_section_shown(app, id, p.get("visible").and_then(Value::as_bool).unwrap_or(true));
            }
        }
        "ui.fit" => app.animate_view("fit"),
        // Only the row right-clicked is framed unless it is one of several selected rows.
        "ui.zoomTo" => {
            let items: Vec<Sel> = p.get("items").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
            if !items.is_empty()
                && !items.iter().all(|i| app.session.selection.contains(i))
                && app.run("select.set", json!({ "items": items })).is_err()
            {
                // The selection stays as it was (select.set takes at most 10,000 items): framing
                // it would frame something the row is not.
                return true;
            }
            app.animate_view("fit");
        }
        "ui.home" => app.animate_view("home"),
        "ui.hideSketch" | "ui.showSketch" => {
            if let Some(id) = id_of(p, "sketch") {
                crate::browser::set_sketch_visible(app, id, item.id == "ui.showSketch");
            }
        }
        "ui.sketchDims" => {
            if let Some(id) = id_of(p, "sketch") {
                if app.session.visibility.shown_dimensions.contains(&id) {
                    app.session.visibility.shown_dimensions.retain(|x| *x != id);
                } else {
                    app.session.visibility.shown_dimensions.push(id);
                }
            }
        }
        "ui.sketchProfile" => {
            if let Some(id) = id_of(p, "sketch") {
                if app.session.visibility.hidden_profiles.contains(&id) {
                    app.session.visibility.hidden_profiles.retain(|x| *x != id);
                } else {
                    app.session.visibility.hidden_profiles.push(id);
                }
            }
        }
        "ui.isolateOccurrence" => {
            let paths: Vec<Value> = if let Some(list) = p.get("paths").and_then(Value::as_array) {
                list.clone()
            } else if let Some(path) = p.get("path").filter(|v| !v.is_null()) {
                vec![path.clone()]
            } else {
                Vec::new()
            };
            if !paths.is_empty() {
                let _ = app.run("browser.visibility", json!({ "visible": true, "paths": paths, "isolate": true }));
            }
        }
        "ui.setHome" => crate::view_gizmo::set_home(app),
        "ui.navigatorStyle" => {
            if let Some(style) = p.get("style").and_then(|s| serde_json::from_value(s.clone()).ok()) {
                crate::view_gizmo::pick_style(app, style);
            }
        }
        "ui.navigatorPosition" => {
            if let Some(position) = p.get("position").and_then(|v| serde_json::from_value(v.clone()).ok()) {
                app.preferences.navigator_position = position;
            }
        }
        "ui.navigatorSize" => {
            if let Some(size) = p.get("size").and_then(|v| serde_json::from_value(v.clone()).ok()) {
                app.preferences.navigator_size = size;
            }
        }
        "ui.navPreset" => {
            // Picked here, a preset sets what Preferences › Navigation sets for it.
            if let Some(preset) = crate::prefs::NAV_PRESETS.iter().find(|preset| p.get("preset").and_then(Value::as_str) == Some(preset.id)) {
                app.preferences.navigation.choose_preset(preset);
            }
        }
        "ui.findJoint" => {
            if let Some(id) = id_of(p, "joint") {
                crate::dialogs_assembly::find_joint(app, id);
            }
        }
        "ui.newView" => drop(crate::browser::save_view(app, None)),
        // Saved sections (the browser's Analysis folder): a plane kept as one is named, then
        // renamed in place.
        "ui.saveSection" => {
            if let Some(plane) = p.get("plane").and_then(Value::as_u64)
                && let Some(name) = crate::browser::save_section_plane(app, plane)
            {
                start_rename(app, RenameWhat::SavedSection(name), at);
            }
        }
        "ui.editSavedSection" => {
            if let Some(name) = p.get("section").and_then(Value::as_str) {
                crate::dialogs::edit_saved_section(app, name);
            }
        }
        "ui.savedSectionVisible" => {
            if let Some(name) = p.get("section").and_then(Value::as_str) {
                crate::browser::set_saved_section_shown(app, name, p.get("visible").and_then(Value::as_bool).unwrap_or(true));
            }
        }
        "ui.deleteSavedSection" => {
            if let Some(name) = p.get("section").and_then(Value::as_str) {
                crate::browser::delete_saved_section(app, name);
            }
        }
        "ui.restoreView" => {
            if let Some(v) = p.get("standard").and_then(Value::as_str) {
                app.animate_view(v);
            } else if let Some(v) = p.get("view").and_then(Value::as_str) {
                if p.get("saved").and_then(Value::as_bool) == Some(true) {
                    crate::browser::restore_saved_view(app, v);
                } else {
                    crate::browser::restore_view(app, v);
                }
            }
        }
        "ui.updateView" => {
            if let Some(v) = p.get("view").and_then(Value::as_str) {
                crate::browser::save_view(app, Some(v));
            }
        }
        "ui.folderVisible" => {
            if let Some(key) = p.get("key").and_then(Value::as_str) {
                crate::browser::toggle_folder(app, key);
            }
        }
        "ui.groupContentsVisible" => {
            if let (Some(group), Some(scope)) =
                (p.get("group").and_then(solidcraft_engine::doc::ids::ObjectId::from_json), p.get("scope").and_then(Value::as_str))
            {
                crate::browser::toggle_group_contents(app, group, scope);
            }
        }
        "ui.bodiesFolderVisible" => {
            if let (Some(component), Some(scope)) = (id_of(p, "component"), p.get("scope").and_then(Value::as_str)) {
                crate::browser::toggle_bodies_folder(app, component, scope);
            }
        }
        "ui.sketchesFolderVisible" => {
            if let (Some(component), Some(scope)) = (id_of(p, "component"), p.get("scope").and_then(Value::as_str)) {
                crate::browser::toggle_sketches_folder(app, component, scope);
            }
        }
        "ui.canvasesFolderVisible" => crate::browser::toggle_canvases_folder(app),
        "ui.originAll" => {
            app.set_origin_shown(true);
            let _ = app.run("browser.visibility", json!({ "items": ["O", "X", "Y", "Z", "XY", "XZ", "YZ"], "visible": true }));
        }
        "ui.originPart" => {
            let show = p.get("show").and_then(Value::as_bool).unwrap_or(true);
            // A construction item goes by its feature id (a number), an origin item by its name:
            // a name may also be a body's (#28152).
            let keys: Vec<&Value> =
                p.get("keys").and_then(Value::as_array).map(|a| a.iter().filter(|k| k.is_string() || k.is_u64()).collect()).unwrap_or_default();
            if !keys.is_empty() {
                let _ = app.run("browser.visibility", json!({ "items": keys, "visible": show }));
            }
        }
        "ui.lookAtSection" => {
            if let Some(section) = p.get("section") {
                crate::section_look_at::look_at(app, section);
            }
        }
        "ui.lookAt" => {
            let st = crate::open_meshing::session_world(&app.session);
            if let Some(section) = p.get("section") {
                crate::section_look_at::look_at(app, section);
            } else if let Some(ss) = id_of(p, "sketch").and_then(|id| st.sketch(id)) {
                let to = crate::dialogs::onto_sketch(app.cam.looking_from(ss.plane.normal()), ss);
                app.animate_to(to);
            } else if let Some(plane) = p.get("plane").and_then(Value::as_str).and_then(|name| crate::dialogs::plane_by_name(&app.session, name)) {
                let mut to = app.cam.looking_from(crate::dialogs::facing(app, plane.normal(), true));
                to.target = plane.origin;
                app.animate_to(to);
            } else if p.get("sketch").is_none() {
                crate::viewport::look_at_selection(app);
            }
        }
        "ui.nav" => {
            app.viewport.nav = match p.get("mode").and_then(Value::as_str) {
                Some("pan") => Some(crate::viewport::NavMode::Pan),
                Some("zoom") => Some(crate::viewport::NavMode::Zoom),
                Some("orbit") => Some(crate::viewport::NavMode::Orbit),
                _ => None,
            };
        }
        "ui.customOpacity" => crate::opacity_menu::ask(app, p),
        _ => return false,
    }
    true
}

/// The features that built the bodies a body transfer moves (#26732), in timeline order and
/// without the transfers themselves: where those bodies are changed, which is in the history of
/// the component they came from. Empty when the feature is not a transfer.
fn transfer_sources(app: &SolveApp, transfer: u64) -> Vec<u64> {
    let doc = &app.session.doc;
    let Some(FeatureKind::BodyTransfer { bodies, .. }) = doc.feature(transfer).map(|f| &f.kind) else { return Vec::new() };
    let built = app.session.body_features();
    let mut out: Vec<u64> = bodies
        .iter()
        .filter_map(|b| built.get(&b.0))
        .flatten()
        .copied()
        .filter(|id| !matches!(doc.feature(*id).map(|f| &f.kind), Some(FeatureKind::BodyTransfer { .. })))
        .collect();
    out.sort_by_key(|id| doc.feature_index(*id));
    out.dedup();
    out
}

/// The ids in the list `k` of a menu item's parameters; `None` without a list or with an empty
/// one.
fn ids_of(p: &Value, k: &str) -> Option<Vec<u64>> {
    let ids: Vec<u64> = p.get(k)?.as_array()?.iter().filter_map(Value::as_u64).collect();
    (!ids.is_empty()).then_some(ids)
}

/// Section View on a face, or on an origin or construction plane: the Section Analysis dialog
/// on the face's plane (its outward normal, unflipped, so a positive distance cuts into the
/// part) or on the plane itself. With a section on (its planes shown or
/// hidden) the plane joins it, keeping the section's hatch: at 0 it hides nothing more, and moved in it cuts away its
/// own side as well, the other planes' cuts staying.
fn section_view(app: &mut SolveApp, on: Sel) {
    let adding = !app.session.section.is_empty() || !app.session.section_hidden.is_empty();
    let section_hatch = app.session.section_hatch;
    app.start_section_edit();
    if let Some(d) = app.dialog.as_mut() {
        // It may have opened on the box on show, whose picks are parts.
        crate::dialogs::section_box::choose(&app.session, d, false);
    }
    if let Some(d) = app.dialog.as_mut()
        && let crate::dialogs::Kind::Section { add, flip, hatch, edit, .. } = &mut d.kind
    {
        // A new section, beside any on show; it starts with their hatch. It replaces no plane:
        // a recalled dialog may still hold the plane it edited last.
        (*add, *flip, *edit) = (true, false, None);
        if adding {
            *hatch = section_hatch;
        }
        if let Some(plane) = d.inputs.first_mut() {
            plane.items = vec![on];
        }
    }
}
