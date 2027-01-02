//! Context-menu actions for rows in the Browser object tree.

use crate::SolveApp;
use crate::context_menu::{RenameWhat, Target, id_of, open_for, remove_history_report, start_rename};
use crate::ui_kit::Item;
use egui::Pos2;
use serde_json::{Value, json};
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::doc::ids::ObjectId;

pub(crate) fn run(app: &mut SolveApp, item: &Item, p: &Value, bodies: &[String], at: Pos2) -> bool {
    match item.id.as_str() {
        "component.update_links" => {
            if let Some(component) = id_of(p, "component") {
                crate::network_prompt::update_links_for(app, Some(vec![component]));
            } else {
                crate::network_prompt::update_links(app);
            }
        }
        "parts.resize" => {
            if let Some(component) = id_of(p, "component") {
                crate::dialogs_part_size::open(app, component);
            } else {
                app.start("parts.resize");
            }
        }
        "gear.edit" => {
            if let Some(component) = id_of(p, "component") {
                crate::dialogs_gear::open(app, component);
            } else {
                app.start("gear.edit");
            }
        }
        "ui.delete" if item.params.is_some() => crate::delete::request(app, p.clone()),
        "ui.relinkSource" | "ui.relinkPlacement" => {
            if let Some(component) = id_of(p, "component") {
                crate::linked_source::start(app, component, id_of(p, "occurrence"));
            }
        }
        "ui.useFileBeside" => {
            if let (Some(component), Some(path)) = (id_of(p, "component"), p.get("path").and_then(Value::as_str)) {
                crate::linked_source::relink(app, component, None, false, path);
            }
        }
        "ui.relinkSourceNames" => {
            if let Some(component) = id_of(p, "component") {
                crate::linked_source::start_with(app, component, None, true);
            }
        }
        "ui.changeConfiguration" => {
            if let (Some(component), Some(occurrence)) = (id_of(p, "component"), id_of(p, "occurrence")) {
                crate::linked_source::start_configuration(app, component, occurrence);
            }
        }
        "ui.extractComponent" => {
            if let Some(component) = id_of(p, "component") {
                crate::linked_source::extract(app, component);
            }
        }
        "ui.extractComponentKeep" => {
            if let Some(component) = id_of(p, "component") {
                crate::linked_source::extract_with(app, component, true);
            }
        }
        "ui.savePartFile" => {
            if let Some(component) = id_of(p, "component") {
                crate::linked_source::save_part(app, component);
            }
        }
        "ui.splitPartFiles" => crate::linked_source::split_all(app),
        "ui.copy" => drop(crate::edit_clipboard::copy(app)),
        "ui.copyDesign" => drop(crate::edit_clipboard::copy_design(app)),
        "ui.cut" => drop(crate::edit_clipboard::cut(app)),
        "ui.paste" | "ui.pasteNew" => {
            // A component's menu pastes into it (that placement); the others into the active one.
            let into = id_of(p, "component").map(|c| {
                let path = p.get("path").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect());
                (c, path.unwrap_or_else(|| app.session.doc.first_path(c)))
            });
            match p.get("group").and_then(ObjectId::from_json) {
                // A Bodies group's menu: into the group too.
                Some(group) => {
                    let folder = p.get("folder").and_then(Value::as_str).unwrap_or("bodies");
                    let _ = crate::edit_clipboard::paste_into_group(app, Some(at), into, Some(group), folder);
                }
                None => drop(crate::edit_clipboard::paste_into(app, Some(at), item.id == "ui.pasteNew", into)),
            }
        }
        "ui.groupProperties" => {
            if let (Some(sketch), Some(group)) = (p.get("sketch").and_then(Value::as_u64), p.get("group").and_then(Value::as_str)) {
                if app.session.active_sketch != Some(sketch) {
                    app.edit_sketch(sketch);
                }
                if app.session.active_sketch == Some(sketch) {
                    crate::sketch_modify_ui::edit_group(app, group);
                }
            }
        }
        "ui.editContents" => {
            if let (Some(sketch), Some(group)) = (p.get("sketch").and_then(Value::as_u64), p.get("group").and_then(Value::as_str)) {
                if app.session.active_sketch != Some(sketch) {
                    app.edit_sketch(sketch);
                }
                if app.session.active_sketch == Some(sketch) {
                    crate::sketch_group_tree::edit_contents(app, group);
                }
            }
        }
        "ui.closeGroup" => {
            if let Some(group) = p.get("group").and_then(Value::as_str) {
                crate::sketch_group_tree::close_contents(app, group);
            }
        }
        "ui.selectGroup" => {
            if let Some(group) = p.get("group").and_then(Value::as_str) {
                crate::sketch_group_tree::select_members(app, group);
            }
        }
        "ui.lock" => {
            let locked = bodies.iter().all(|b| app.session.visibility.locked_bodies.contains(b));
            if locked {
                app.session.visibility.locked_bodies.retain(|b| !bodies.contains(b));
            } else {
                app.session
                    .visibility
                    .locked_bodies
                    .extend(bodies.iter().filter(|b| !app.session.visibility.locked_bodies.contains(*b)).cloned().collect::<Vec<_>>());
            }
        }
        "ui.moveBodies" => {
            if !select_bodies(app, bodies) {
                return true;
            }
            // Move/Copy adds the bodies of the components picked in the Browser. A group's menu
            // moves the group alone, so an earlier pick lets go (#36443). A body's menu keeps it:
            // a body and a component picked together move together.
            if p.get("only").and_then(Value::as_bool) == Some(true) {
                app.tree.picked_components.clear();
            }
            app.start("solid.move");
            crate::dialogs_move::start_at_menu_point(app);
        }
        "ui.rename" => {
            let several: Option<Vec<String>> =
                p.get("bodies").and_then(Value::as_array).and_then(|a| a.iter().map(|b| b.as_str().map(str::to_string)).collect());
            let what = if let Some(mut list) = several.filter(|l| !l.is_empty()) {
                if list.len() == 1 { RenameWhat::Body(list.remove(0)) } else { RenameWhat::Bodies(list) }
            } else if let Some(b) = p.get("body").and_then(Value::as_str) {
                RenameWhat::Body(b.to_string())
            } else if let Some(f) = id_of(p, "feature") {
                // The History bar renames in a dialog.
                if p.get("dialog").and_then(Value::as_bool) == Some(true) {
                    if let Some(name) = app.session.doc.feature(f).map(|f| f.name.clone()) {
                        app.dialog = Some(crate::dialogs::Dialog::rename(f, &name));
                    }
                    return true;
                }
                RenameWhat::Feature(f)
            } else if let Some(o) = id_of(p, "occurrence") {
                RenameWhat::Occurrence(o)
            } else if let Some(c) = id_of(p, "component") {
                RenameWhat::Component(c)
            } else if let Some(g) = p.get("group").and_then(ObjectId::from_json) {
                RenameWhat::Group(g)
            } else if let Some(c) = p.get("canvas").and_then(ObjectId::from_json) {
                RenameWhat::Canvas(c)
            } else if let Some(v) = p.get("view").and_then(Value::as_str) {
                RenameWhat::View(v.to_string())
            } else if let Some(v) = p.get("selection").and_then(Value::as_str) {
                RenameWhat::Selection(v.to_string())
            } else if let Some(j) = id_of(p, "joint") {
                RenameWhat::Joint(j)
            } else if let Some(w) = id_of(p, "weld") {
                RenameWhat::Weld(w)
            } else if let Some(s) = p.get("section").and_then(Value::as_str) {
                RenameWhat::SavedSection(s.to_string())
            } else {
                return true;
            };
            start_rename(app, what, at);
        }
        "ui.properties" => {
            // On one of several selected placements: all of them, measured together (#32005).
            if p.get("occurrence").is_some() && crate::design_properties::open_selected_placements(app, p.get("path")) {
                return true;
            }
            let command = if p.get("occurrence").is_some() {
                "occurrence.properties"
            } else if p.get("component").is_some() {
                "component.properties"
            } else {
                "inspect.measure"
            };
            let params = if command == "inspect.measure" { json!({ "bodies": bodies }) } else { p.clone() };
            let fallback = if bodies.len() == 1 { bodies.join("") } else { format!("{} bodies", bodies.len()) };
            crate::design_properties::open_object(app, command, &params, fallback);
        }
        "ui.partProperties" => {
            if let Some(component) = id_of(p, "component") {
                crate::design_properties::open_component(app, component);
            }
        }
        "ui.designProperties" => app.start("document.metadata"),
        "ui.export" => {
            let body = bodies.first().map(String::as_str);
            let default_name = crate::export_name::default_for_bodies(app, bodies);
            let name = crate::export_name::offered_for_component(app, body, id_of(p, "component"), &default_name);
            // cadmpeg's Rhino writer needs a temporary file, which the browser has not.
            let formats: Vec<&str> = ["step", "stp", "igs", "stl", "3mf", "obj", "osd", "glb", "usd", "usda", "usdc", "usdz", "3dm"]
                .into_iter()
                .filter(|f| *f != "3dm" || !cfg!(target_arch = "wasm32"))
                .collect();
            let bodies = bodies.to_vec();
            app.pick_save(&format!("{name}.step"), &formats, move |app, path| {
                let Some(path) = path else { return };
                let mut params = json!({
                    "bodies": bodies,
                    "path": path,
                    "hierarchy": app.preferences.glb_export_hierarchy,
                    "instance_suffix": app.preferences.step_export_instance_suffix,
                });
                crate::toolbar::with_export_writer(app, &path, &mut params);
                // Written on the file worker, as File › Export is.
                crate::file_load::export(app, &path, params, false);
            });
        }
        "ui.groupFeatures" => {
            let list = |key: &str| p.get(key).and_then(Value::as_array).into_iter().flatten();
            let ids: Vec<u64> = list("features").filter_map(Value::as_u64).collect();
            let groups: Vec<ObjectId> = list("groups").filter_map(ObjectId::from_json).collect();
            if !ids.is_empty() || !groups.is_empty() {
                crate::timeline_folders::group(app, &ids, &groups, p.get("parent").and_then(ObjectId::from_json), at);
            }
        }
        "ui.repairLink" => {
            if let Some(link) = p.get("link").and_then(Value::as_str) {
                crate::sketch_tools::start_repair(app, link);
            }
        }
        "ui.editSketch" => {
            if let Some(id) = id_of(p, "sketch") {
                app.edit_sketch(id);
            }
        }
        "ui.editSketchInPlace" => {
            if let Some(id) = id_of(p, "sketch") {
                app.open_sketch(id, None, None, crate::SketchOpen::InPlace);
            }
        }
        "ui.enterBrush3d" => {
            if let Some(id) = id_of(p, "sketch") {
                app.open_sketch(id, None, None, crate::SketchOpen::KeepView);
                if app.session.active_sketch == Some(id) {
                    app.start(crate::brush_3d::COMMAND);
                }
            }
        }
        "ui.redefineSketch" => {
            if let Some(id) = id_of(p, "sketch") {
                crate::browser::redefine_sketch(app, id);
            }
        }
        // Their entries are in their submenus.
        "ui.replaceSketch" | "ui.sketchUsedBy" => {}
        "ui.replaceSketchFromFile" => {
            if let Some(id) = id_of(p, "sketch") {
                replace_sketch_from_file(app, id, at);
            }
        }
        "ui.editDimensions" => {
            app.viewport.edit_dimensions = id_of(p, "sketch");
            app.viewport.edit_feature = id_of(p, "feature");
            crate::feature_dims::cancel();
        }
        "ui.activate" => {
            if id_of(p, "component").is_some() {
                let _ = app.run("component.activate", p.clone());
            }
        }
        "ui.editInPlace" => {
            if let Some(component) = id_of(p, "component") {
                let path = p["path"].as_array().map(|path| path.iter().filter_map(Value::as_u64).collect());
                crate::edit_in_place::open(app, component, path);
            }
        }
        "ui.openLinkedDesign" => {
            let Some(component) = id_of(p, "component") else { return true };
            let links = match app.session.execute("component.links", &json!({})) {
                Ok(links) => links,
                Err(e) => {
                    app.set_status(e.to_string(), true);
                    return true;
                }
            };
            let Some(link) = links["links"].as_array().and_then(|links| links.iter().find(|link| link["component"] == component)) else {
                app.set_status(tr!(app, "link.gone"), true);
                return true;
            };
            // A link on a network server not allowed yet asks first.
            crate::network_prompt::open_linked(app, link);
        }
        // The file a component inside a linked design is made in, found through that design.
        "ui.openComponentDesign" => {
            let Some(component) = id_of(p, "component") else { return true };
            match app.session.execute("component.links", &json!({ "component": component })) {
                Ok(found) => match found["links"].get(0) {
                    Some(link) => crate::network_prompt::open_linked(app, link),
                    None => app.set_status("This component is no longer linked to a design", true),
                },
                Err(e) => app.set_status(e.to_string(), true),
            }
        }
        "ui.moveOccurrence" => {
            if let Some(o) = id_of(p, "occurrence") {
                // Move/Copy on the components: the panel, on a jointed part too (its Joint Handles
                // button shows the handles for one move).
                let path: Vec<u64> =
                    p.get("path").and_then(Value::as_array).map(|p| p.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
                let path = if path.last() == Some(&o) { path } else { crate::dialogs_move::first_path(app, o) };
                let paths = crate::browser::selected_occurrence_paths(app, &path);
                crate::joint_handles::close(app);
                crate::dialogs_move::open_on_occurrences(app, paths, false);
            }
        }
        "ui.canvasVisible" | "ui.canvasLocked" => {
            // One `canvas.edit` for each canvas, merged into one undo step.
            let (doc, mark) = (app.session.doc.clone(), crate::undo_merge::UndoMark::of(&app.session.undo));
            for canvas in p.get("canvases").and_then(Value::as_array).into_iter().flatten() {
                let mut params = p.clone();
                if let Some(params) = params.as_object_mut() {
                    params.remove("canvases");
                    params.insert("canvas".into(), canvas.clone());
                }
                let _ = app.run("canvas.edit", params);
            }
            crate::undo_merge::merge_undo(&mut app.session.undo, &doc, &mark, "Edit Canvas");
        }
        key if key.starts_with("ui.editJointLimits:") => {
            if let Some(id) = key.strip_prefix("ui.editJointLimits:").and_then(|id| id.parse().ok())
                && let Some(dialog) = crate::dialogs_assembly::edit_joint_limits(app, id)
            {
                app.view_windows.start_tool_panel(app.docs.current_tab());
                app.tool = None;
                app.dialog = Some(dialog);
            }
        }
        "ui.editJoint" | "ui.editJointLimits" | "ui.driveJoint" | "ui.animateJoint" => {
            if let Some(id) = id_of(p, "joint") {
                let d = match item.id.as_str() {
                    "ui.editJoint" => crate::dialogs_assembly::open_joint(app, id),
                    "ui.editJointLimits" => crate::dialogs_assembly::edit_joint_limits(app, id),
                    "ui.animateJoint" => crate::dialogs_assembly::animate_joint(app, id),
                    _ => crate::dialogs_assembly::drive_joint(app, id),
                };
                if let Some(d) = d {
                    app.tool = None;
                    app.dialog = Some(d);
                }
            }
        }
        "ui.editLink" => {
            if let Some(index) = p.get("link").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok())
                && let Some(d) = crate::dialogs_assembly::edit_link(app, index)
            {
                app.tool = None;
                app.dialog = Some(d);
            }
        }
        "ui.editFeature" => {
            // `at`: the point of a fillet's or chamfer's face right-clicked in the view, which the
            // arrow and value box open beside (#32697).
            let at = p.get("at").and_then(|v| serde_json::from_value::<[f64; 3]>(v.clone()).ok()).map(|[x, y, z]| cad_values::Vec3::new(x, y, z));
            if let Some(f) = id_of(p, "feature") {
                app.edit_feature_at(f, at);
            }
        }
        "ui.appearance" => {
            if item.params.is_some() && !select_bodies(app, bodies) {
                return true;
            }
            app.start("appearance.assign");
            if let Some(name) = id_of(p, "component").and_then(|id| app.session.doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()))
                && let Some(d) = app.dialog.as_mut()
                && let crate::dialogs::Kind::Appearance(k) = &mut d.kind
            {
                if let Some(id) = id_of(p, "component")
                    && let Some(look) = app.session.doc.appearances.components.get(&id)
                {
                    k.color = look.color;
                    k.opacity = look.opacity;
                    k.pbr = look.pbr;
                    k.emissive = look.emissive;
                    k.look = Some(look.name.clone());
                }
                k.component = Some(name);
            }
        }
        "ui.material" => {
            if !select_bodies(app, bodies) {
                return true;
            }
            app.start("material.assign");
        }
        "ui.saveMesh" | "ui.sendToSlicer" => {
            let items: Vec<Value> = bodies.iter().map(|b| json!({"type": "body", "name": b})).collect();
            let _ = app.run("select.set", json!({ "items": items }));
            app.start(if item.id == "ui.saveMesh" { "file.save_mesh" } else { "file.send_to_slicer" });
        }
        "ui.exportDxf" => {
            if let Some(id) = id_of(p, "sketch") {
                let name = app.session.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
                app.pick_save_command(&format!("{name}.dxf"), &["dxf"], "sketch.export_dxf", json!({"sketch": id}));
            }
        }
        "ui.exportFaceDxf" => {
            let name = p["body"].as_str().unwrap_or_default();
            app.pick_save_command(&format!("{name}.dxf"), &["dxf"], "file.export_face_dxf", json!({"body": name, "point": p["point"]}));
        }
        "ui.exportSvg" => {
            if let Some(id) = id_of(p, "sketch") {
                let name = app.session.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
                app.pick_save_command(&format!("{name}.svg"), &["svg"], "sketch.export_svg", json!({"sketch": id}));
            }
        }
        "ui.exportSketchCurves" => {
            if let Some(id) = id_of(p, "sketch") {
                crate::toolbar::export_sketch(app, id);
            }
        }
        "ui.extrudeSketch" | "ui.revolveSketch" => {
            if let Some(id) = id_of(p, "sketch") {
                let command = if item.id == "ui.revolveSketch" { "solid.revolve" } else { "solid.extrude" };
                crate::dialogs::start_from_sketch(app, command, id);
            }
        }
        "ui.editPointCloud" => {
            if let Some(c) = p.get("cloud").and_then(ObjectId::from_json) {
                app.tree.cloud_panel = Some(crate::browser::CloudPanel::new(app, c));
            }
        }
        "scan.align" if item.params.is_some() => {
            if let Some(c) = p.get("cloud").and_then(ObjectId::from_json) {
                app.dialog = Some(crate::dialogs_scan_align::start_for_cloud(&app.session, c));
            } else {
                app.start("scan.align");
            }
        }
        "ui.editCanvas" | "ui.calibrateCanvas" => {
            if let Some(c) = p.get("canvas").and_then(ObjectId::from_json) {
                let calibrate = item.id == "ui.calibrateCanvas";
                app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(app, c, calibrate));
                if calibrate {
                    app.set_status(tr!("browser.calibrate_click_a"), false);
                }
            }
        }
        "ui.traceCanvasRegion" => {
            if let Some(c) = p.get("canvas").and_then(ObjectId::from_json) {
                let panel = crate::browser::CanvasPanel::trace(app, c);
                app.set_status(crate::browser_canvas::hint_text(&panel), false);
                app.tree.canvas_panel = Some(panel);
            }
        }
        "ui.straightenCanvas" => {
            if let Some(c) = p.get("canvas").and_then(ObjectId::from_json) {
                app.tree.canvas_panel = Some(crate::browser::CanvasPanel::straighten(app, c));
                app.set_status(tr!("browser.straighten_click_a"), false);
            }
        }
        "ui.newGroup" | "ui.ungroup" | "ui.groupSelected" => crate::browser::group_action(app, &item.id, p),
        "mesh.convert" | "mesh.reduce" if item.params.is_some() => {
            if let Some(body) = p.get("body").and_then(Value::as_str) {
                crate::mesh_refusal::open_on(app, &item.id, body);
            }
        }
        // A plane's Create Sketch is the toolbar's with that plane picked first: it replaces a
        // dialog in progress, and the dialog starts the sketch at once, facing the plane.
        "sketch.create" if item.params.is_some() => {
            if app.run("select.set", json!({ "items": [{"type": "plane", "name": p.get("plane")}] })).is_ok() {
                app.start("sketch.create");
            }
        }
        // They recompute the history from the changed feature on: off the frame, as the timeline does.
        "timeline.suppress" | "timeline.roll_to" if item.params.is_some() => drop(app.run_heavy(&item.id, p.clone())),
        "component.move_sketches.to_parts" => sketches_to_parts(app, p.clone()),
        // What the command says of the linked design (no components to keep, no joints to
        // carry) goes to the status line: nothing else would show why the menu changed nothing.
        "component.link_mode" if item.params.is_some() => crate::linked_source::change_mode(app, p.clone()),
        "body.remove_history" => remove_history(app, p.clone()),
        // Repair Part checks and heals the whole part: off the window thread when it takes a while.
        crate::refused_part::REPAIR if item.params.is_some() => match p.get("body").and_then(Value::as_str) {
            Some(body) => crate::refused_part::repair(app, body),
            None => return false,
        },
        _ => return false,
    }
    true
}

/// Select a row's bodies for the window it opens. False when they can't be selected (more bodies
/// than a selection holds, a save under way, a model that can't be placed): the reason is shown,
/// and the window must not open, since what was selected before stays selected and it would take
/// that instead.
fn select_bodies(app: &mut SolveApp, bodies: &[String]) -> bool {
    let world = match app.session.world_state() {
        Ok(world) => world,
        Err(error) => {
            app.set_status(error.to_string(), true);
            return false;
        }
    };
    // A component's menu names bodies as the part does. Where a configuration leaves out the part's
    // first placement no body shown has that name: the next placement stands for it, and a body
    // with no placement left has nothing to select.
    let mut shown = world.bodies_by_name();
    for body in &world.bodies {
        shown.entry(body.definition_name()).or_insert(body);
    }
    let items: Vec<Value> = bodies.iter().filter_map(|b| shown.get(b.as_str())).map(|b| json!({"type": "body", "name": b.name})).collect();
    let said = app.notice_frame.status_revision;
    let result = app.run("select.set", json!({ "items": items }));
    // `run` shows what the command refuses, in the app's own words, but not that a file operation
    // is in progress, which it says before the command runs.
    if let Err(error) = &result
        && app.notice_frame.status_revision == said
    {
        app.set_status(error.as_str(), true);
    }
    result.is_ok()
}

/// Replace Sketch from a file: the design file's sketches to choose from, in a menu at `at`;
/// a file with one sketch replaces at once.
fn replace_sketch_from_file(app: &mut SolveApp, sketch: u64, at: Pos2) {
    app.pick_open_for(&solidcraft_engine::io::DESIGN_EXTS, move |app, path| {
        let Some(path) = path else { return };
        let sketches: Vec<(u64, String)> = match solidcraft_engine::io::read_design_file(&path, None::<fn(solidcraft_engine::io::DesignPreview)>) {
            Ok((doc, _)) => doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).map(|f| (f.id, f.name.clone())).collect(),
            Err(e) => {
                app.set_localized_status(format!("{}: {}", crate::display_user_path(&path), crate::i18n::tr_diagnostic(&e.to_string())), true);
                return;
            }
        };
        match sketches.as_slice() {
            [] => app.set_status(tr!(app, "ui.replace_sketch.no_sketches").to_string(), true),
            [(from, _)] => drop(app.run("sketch.replace", json!({ "sketch": sketch, "from": from, "file": path }))),
            _ => open_for(app, at, Target::ReplaceSketchFile { sketch, path, sketches }),
        }
    });
}

/// Move Sketches to the Part They're On, and say in the status bar how many moved and why the
/// others stayed (#10218).
fn sketches_to_parts(app: &mut SolveApp, p: Value) {
    let out = match app.run("component.move_sketches.to_parts", p) {
        Ok(out) => out,
        Err(error) => return app.set_status(crate::friendly_error("component.move_sketches.to_parts", &error), true),
    };
    let count = |key: &str| out.get(key).and_then(Value::as_u64).unwrap_or(0).to_string();
    let mut why: Vec<String> = Vec::new();
    for kept in out.get("kept").and_then(Value::as_array).into_iter().flatten() {
        let code = kept.get("code").and_then(Value::as_str).unwrap_or_default();
        let reason = solidcraft_ui_text::tr_by_id(&format!("browser.sketches_to_parts_{code}")).to_string();
        if !why.contains(&reason) {
            why.push(reason);
        }
    }
    let message = if why.is_empty() {
        tr!("browser.sketches_to_parts_moved", moved = &count("moved"))
    } else {
        tr!("browser.sketches_to_parts_result", moved = &count("moved"), stayed = &count("stayed"), why = &why.join("; "))
    };
    app.set_status(message, false);
}

/// Remove History on a body, saying what went, what stayed and any feature that now fails.
/// Remove History on a body, off the window thread when it takes a while (it builds the design
/// again); [`remove_history_report`] says how it went.
fn remove_history(app: &mut SolveApp, p: Value) {
    match app.run_heavy("body.remove_history", p) {
        // Still computing: the report follows when it is done.
        Ok(Value::Null) => {}
        Ok(out) => remove_history_report(app, &out),
        Err(error) => app.set_status(crate::friendly_error("body.remove_history", &error), true),
    }
}
