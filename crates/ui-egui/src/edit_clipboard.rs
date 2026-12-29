//! Copy, Cut and Paste from the keyboard (Ctrl+C / Ctrl+X / Ctrl+V, ⌘C / ⌘X / ⌘V) and the context
//! menu (#1480).
//!
//! In a sketch they copy the selected sketch geometry (`sketch.copy`) and paste it at the cursor
//! (`sketch.paste` with `at`), or offset from the original when the cursor is not over the
//! viewport; Cut copies the sketch geometry and deletes it (`sketch.cut`). Ctrl+V into another
//! sketch or design pastes at the copied sketch coordinates instead, where the cursor means
//! nothing; a menu's Paste still goes to the point the menu was opened, and Paste in Place
//! (Ctrl+Shift+V) always pastes at the copied coordinates (#21646). Outside a sketch they copy the selected timeline features and paste them at the
//! history marker (`timeline.copy` / `timeline.paste`), the selected bodies and paste copies of
//! them into the active component, where the bodies are (`component.copy_bodies`), or the
//! selected components and paste new instances of them there (`occurrence.copy`), or with
//! Ctrl+Shift+V new independent copies (`component.paste_new`), where they are too. Paste pastes
//! whichever was copied last. Cut on components, bodies or timeline features only marks them (a
//! [`CutSet`]): Paste moves them into the component in one step (`browser.reparent`, where
//! they are), and a copy or Esc before that leaves them be. A component placed more than once (an
//! instance) isn't cut.
//!
//! Copied bodies paste into another design (tab) too, as imported bodies without their history,
//! and copied components as independent copies with their history (Paste and Paste New alike),
//! where they were in the world (`component.paste_from_design`; components at the target's
//! origin with the `paste_components_at_origin` preference, #17621); completed sketches paste as
//! independent features with their parameters (`timeline.paste`); cut ones paste there as copies,
//! the originals staying. Sketch geometry copied or cut in a sketch pastes into a sketch of
//! another design (`sketch.paste`), at the copied coordinates or a menu's point, with the
//! constraints and dimensions among it; a dimension that named the copied design's parameters
//! keeps its value instead (#9258). The last copy or cut in any design is what pastes: a design's own
//! clipboard empties when another design copied after it.
//!
//! The window system turns Ctrl+C / Ctrl+V into clipboard events, not key presses, and only sends
//! the paste event while the system clipboard holds text. So a copy also puts a short line of
//! text on the system clipboard (a menu's Copy leaves it for the next frame, which has the
//! context to write it).

use egui::Pos2;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;

/// What Cut marked: components (by placement path), timeline features (by id, sketches included)
/// and bodies (by name). They stay where they are, shown faded, until Paste moves them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CutSet {
    pub placements: Vec<Vec<u64>>,
    pub features: Vec<u64>,
    pub bodies: Vec<String>,
}

impl CutSet {
    pub fn is_empty(&self) -> bool {
        self.placements.is_empty() && self.features.is_empty() && self.bodies.is_empty()
    }
}

/// Whether Cut has marked the body: named itself, or moving with a feature that is marked.
pub fn body_is_cut(app: &SolveApp, name: &str) -> bool {
    app.cut.bodies.iter().any(|b| b == name)
}

/// Leave text for the system clipboard: this app's next frame writes it ([`flush`]).
pub(crate) fn leave_text(app: &mut SolveApp, text: String) {
    app.clipboard_text = Some(text);
}

/// The selected sketch geometry of the active sketch.
fn sketch_selection(app: &SolveApp) -> Vec<String> {
    app.session
        .selection
        .iter()
        .filter_map(|s| match s {
            Sel::SketchCurve { id, .. } | Sel::SketchPoint { id } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

/// The selected component placements (by path).
fn placement_selection(app: &SolveApp) -> Vec<Vec<u64>> {
    app.session.selection.iter().filter_map(|s| if let Sel::Occurrence { path } = s { Some(path.clone()) } else { None }).collect()
}

/// The selected bodies (every shown one after Select All).
fn body_selection(app: &SolveApp) -> Vec<String> {
    app.session.selected_items().unwrap_or_default().into_iter().filter_map(|s| if let Sel::Body { name } = s { Some(name) } else { None }).collect()
}

/// Does Copy copy the whole design (its row picked in the browser)? Features, bodies or
/// components selected since then are what was meant, so the design gives way to them.
fn copying_design(app: &SolveApp) -> bool {
    app.session.active_sketch.is_none()
        && app.tree.picked_components == [0]
        && crate::timeline::selected_feature_ids(app).is_empty()
        && body_selection(app).is_empty()
        && placement_selection(app).is_empty()
}

/// Is there something Copy would copy?
pub fn something_to_copy(app: &SolveApp) -> bool {
    if crate::brush_3d::can_copy_strokes(app) {
        return true;
    }
    if app.session.active_sketch.is_some() {
        !sketch_selection(app).is_empty()
    } else {
        copying_design(app)
            || !crate::timeline::selected_feature_ids(app).is_empty()
            || !body_selection(app).is_empty()
            || !placement_selection(app).is_empty()
    }
}

/// Is a face selected outside a sketch? Copy doesn't take one, but its message names the tool
/// that does, so the Edit menu offers Copy for it too (#37194).
fn face_selected(app: &SolveApp) -> bool {
    app.session.active_sketch.is_none() && app.session.selection.iter().any(|s| matches!(s, Sel::Face { .. }))
}

/// What another design copied or cut last, when that is what pastes here (this design's own
/// clipboard is older).
fn foreign(app: &SolveApp) -> Option<&std::sync::Arc<solidcraft_engine::ForeignCopy>> {
    app.foreign_copy.as_ref().filter(|_| app.own_clipboard_stamp != app.clipboard_stamp)
}

/// Sketch geometry another design copied or cut last, when that is what pastes here.
fn foreign_sketch(app: &SolveApp) -> Option<&solidcraft_engine::cmd::sketch_clipboard::SketchClip> {
    app.foreign_sketch_clip.as_ref().filter(|_| app.own_clipboard_stamp != app.clipboard_stamp)
}

/// Is there sketch geometry to paste into the active sketch: this design's, or another's copied
/// last?
pub fn can_paste_sketch(app: &SolveApp) -> bool {
    !app.copied_ink.is_empty() || app.session.sketch_clipboard.is_some() || foreign_sketch(app).is_some()
}

/// Bodies another design copied or cut last: they paste here as imported bodies.
fn foreign_bodies(app: &SolveApp) -> bool {
    foreign(app).is_some_and(|c| !c.bodies.is_empty())
}

/// This design's clipboard, when another design has copied or cut since (switching to this
/// design): it empties, so the last copy is what pastes.
pub(crate) fn drop_stale(app: &mut SolveApp) {
    if app.own_clipboard_stamp != app.clipboard_stamp {
        app.session.clipboard.clear();
        app.session.sketch_clipboard = None;
        app.copied_bodies.clear();
        app.copied_placements.clear();
        app.cut = CutSet::default();
    }
}

/// Is there something Paste would paste here?
pub fn can_paste(app: &SolveApp) -> bool {
    if !app.copied_ink.is_empty() {
        return true;
    }
    if app.session.active_sketch.is_some() {
        can_paste_sketch(app)
    } else if app.linked_design_clipboard.is_some() {
        // A copied design is what pastes, and never into itself.
        !design_copied_here(app)
    } else {
        foreign(app).is_some()
            || !app.session.clipboard.is_empty()
            || !app.cut.is_empty()
            || !app.copied_bodies.is_empty()
            || !app.copied_placements.is_empty()
    }
}

/// The design copied (to paste as a linked component) is the one open: it can't go into itself.
fn design_copied_here(app: &SolveApp) -> bool {
    app.linked_design_clipboard.is_some() && app.linked_design_clipboard == app.session.path
}

/// Whether copied components are what Paste pastes now (not features, nor a design to link).
pub fn pasting_components(app: &SolveApp) -> bool {
    app.session.active_sketch.is_none()
        && app.session.clipboard.is_empty()
        && app.linked_design_clipboard.is_none()
        && (!app.copied_placements.is_empty() || foreign(app).is_some_and(|c| !c.placed.is_empty()))
}

/// Whether copied features (sketches, …) are what Paste pastes now (a Sketches folder's menu
/// offers them).
pub fn pasting_features(app: &SolveApp) -> bool {
    app.session.active_sketch.is_none()
        && app.linked_design_clipboard.is_none()
        && (!app.session.clipboard.is_empty() || foreign(app).is_some_and(|c| !c.features.is_empty()))
}

/// The same engine paste serves the keyboard and the Sketches folder/group menus.
fn paste_features(app: &mut SolveApp, component: u64, path: Vec<u64>) -> Result<Value, String> {
    let copy = foreign(app).filter(|c| !c.features.is_empty()).cloned();
    let from_design = copy.is_some();
    if let Some(copy) = copy {
        app.session.foreign_copy = Some(copy);
    }
    app.run("timeline.paste", json!({ "component": component, "component_path": path, "from_design": from_design }))
}

/// Whether copied or cut bodies are what Paste pastes now (a Bodies folder's menu offers them).
pub fn pasting_bodies(app: &SolveApp) -> bool {
    app.session.active_sketch.is_none()
        && app.session.clipboard.is_empty()
        && app.linked_design_clipboard.is_none()
        && (!app.copied_bodies.is_empty() || !app.cut.bodies.is_empty() || foreign_bodies(app))
}

/// [`paste_into`], then what was pasted into `group` of the component's `folder`: a group's menu
/// pastes into the group (the pasted bodies, which a body paste leaves selected, or the pasted
/// sketches).
pub fn paste_into_group(
    app: &mut SolveApp,
    at: Option<Pos2>,
    into: Option<(u64, Vec<u64>)>,
    group: Option<solidcraft_engine::doc::ids::ObjectId>,
    folder: &str,
) -> bool {
    let (Some(group), Some((component, path))) = (group, into.clone()) else { return paste_into(app, at, false, into) };
    if folder == "sketches" && pasting_features(app) {
        let Ok(out) = paste_features(app, component, path) else { return false };
        let items: Vec<String> = out
            .get("pasted")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|m| m.get("id").and_then(Value::as_u64))
            .filter(|id| app.session.doc.feature(*id).is_some_and(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. })))
            .map(|id| id.to_string())
            .collect();
        if !items.is_empty() {
            let _ = app.run("browser.move", json!({ "component": component, "folder": "sketches", "items": items, "group": group }));
        }
        return true;
    }
    if !paste_into(app, at, false, into) {
        return false;
    }
    let items: Vec<String> =
        app.session.selection.iter().filter_map(|s| if let Sel::Body { name } = s { Some(name.clone()) } else { None }).collect();
    if !items.is_empty() {
        let _ = app.run("browser.move", json!({ "component": component, "folder": "bodies", "items": items, "group": group }));
    }
    true
}

/// Is there something Paste would paste into `component` (a component's menu)? Copied components
/// never go inside themselves or what they hold.
pub fn can_paste_into(app: &SolveApp, component: u64) -> bool {
    if !app.copied_ink.is_empty() {
        return false;
    }
    let placements = if pasting_components(app) {
        &app.copied_placements
    } else if app.session.clipboard.is_empty() && app.linked_design_clipboard.is_none() && !app.cut.placements.is_empty() {
        &app.cut.placements
    } else {
        return can_paste(app);
    };
    placements
        .iter()
        .filter_map(|path| app.session.occurrence_placement(path).ok())
        .all(|p| !app.session.doc.inside_component(component, p.component))
}

/// Empty every clipboard (features, sketch geometry, bodies, components, a design): a copy that
/// fails leaves nothing behind it, so Paste never pastes what was copied before.
fn clear_clipboard(app: &mut SolveApp) {
    app.session.clipboard.clear();
    app.session.sketch_clipboard = None;
    replace_clipboard(app);
}

/// A new copy or cut replaces the copied bodies, components, the cut and design (copied
/// features and sketch geometry are replaced by the commands that copy them), in this design and
/// for the others: it is the last one.
fn replace_clipboard(app: &mut SolveApp) {
    app.clipboard_stamp += 1;
    app.own_clipboard_stamp = app.clipboard_stamp;
    app.foreign_copy = None;
    app.foreign_sketch_clip = None;
    app.copied_ink.clear();
    app.copied_bodies.clear();
    app.copied_placements.clear();
    app.cut = CutSet::default();
    app.linked_design_clipboard = None;
}

/// Leave what was cut where it is (Esc, or another copy): another design has nothing of it to paste
/// either.
pub fn drop_cut(app: &mut SolveApp) {
    if !app.cut.is_empty() {
        app.foreign_copy = None;
    }
    app.cut = CutSet::default();
}

/// A copy (or cut) that can't be done: it says why, and the clipboard is left empty.
fn copy_failed(app: &mut SolveApp, why: Option<&str>) -> bool {
    clear_clipboard(app);
    if let Some(why) = why {
        app.set_status(why, true);
    }
    false
}

/// Copy the saved root design. The path stays in this app, outside per-document sessions.
pub fn copy_design(app: &mut SolveApp) -> bool {
    let Some(path) = app.session.path.clone().filter(|_| !app.session.is_dirty()) else {
        let why = tr!(app, "clipboard.save_before_link").to_string();
        return copy_failed(app, Some(&why));
    };
    replace_clipboard(app);
    app.linked_design_clipboard = Some(path);
    leave_text(app, format!("SolidCraft linked design: {}", app.session.doc.name));
    app.set_status(tr!(app, "clipboard.design_copied").to_string(), false);
    true
}

/// Copy the selection: sketch geometry in a sketch, otherwise timeline features.
pub fn copy(app: &mut SolveApp) -> bool {
    if let Some(strokes) = crate::brush_3d::copy_strokes(app) {
        clear_clipboard(app);
        app.copied_ink = strokes;
        let text = tr!(app, "sketch.brush_3d.clipboard").into();
        leave_text(app, text);
        return true;
    }
    if copying_design(app) {
        return copy_design(app);
    }
    if app.session.active_sketch.is_some() {
        let entities = sketch_selection(app);
        if entities.is_empty() {
            let why = tr!(app, "clipboard.select_sketch_to_copy").to_string();
            return copy_failed(app, Some(&why));
        }
        // The command says why when it fails.
        let Ok(out) = app.run("sketch.copy", json!({ "entities": entities })) else { return copy_failed(app, None) };
        replace_clipboard(app);
        app.foreign_sketch_clip = app.session.sketch_clipboard.clone();
        let n = out.get("curves").and_then(Value::as_u64).unwrap_or(0) + out.get("points").and_then(Value::as_u64).unwrap_or(0);
        let k = out.get("constraints").and_then(Value::as_u64).unwrap_or(0);
        let text = format!("SolidCraft sketch geometry: {n} entities, {k} constraints and dimensions");
        app.set_status(format!("Copied {n} sketch entities with {k} constraints and dimensions"), false);
        leave_text(app, text);
        return true;
    }
    let features = crate::timeline::selected_feature_ids(app);
    let bodies = body_selection(app);
    let placements = placement_selection(app);
    // Components picked (in the browser): instances or copies of them paste.
    if features.is_empty() && !placements.is_empty() {
        // The last copy is what Paste pastes: what was copied before gives way.
        app.session.clipboard.clear();
        replace_clipboard(app);
        let names: Vec<String> = placements.iter().filter_map(|p| app.session.occurrence_placement(p).ok()).map(|p| p.name).collect();
        app.set_status(
            format!(
                "Copied {} ({} pastes an instance, {} a new copy)",
                names.join(", "),
                crate::ui_kit::chord_label("Ctrl+V"),
                crate::ui_kit::chord_label("Ctrl+Shift+V")
            ),
            false,
        );
        leave_text(app, format!("SolidCraft components: {}", names.join(", ")));
        app.foreign_copy = solidcraft_engine::ForeignCopy::of(&app.session, Vec::new(), placements.clone()).ok().map(std::sync::Arc::new);
        app.copied_placements = placements;
        return true;
    }
    // Bodies picked (in the browser or the view) with no features: copies of them paste.
    if features.is_empty() && !bodies.is_empty() {
        app.session.clipboard.clear();
        replace_clipboard(app);
        app.set_status(format!("Copied {}", bodies.join(", ")), false);
        leave_text(app, format!("SolidCraft bodies: {}", bodies.join(", ")));
        app.foreign_copy = solidcraft_engine::ForeignCopy::of(&app.session, bodies.clone(), Vec::new()).ok().map(std::sync::Arc::new);
        app.copied_bodies = bodies;
        return true;
    }
    if features.is_empty() {
        // Copy takes whole bodies; a face is copied by offsetting it by nothing (#37194).
        let why = if face_selected(app) { tr!(app, "clipboard.copy_face") } else { tr!(app, "clipboard.select_to_copy") }.to_string();
        return copy_failed(app, Some(&why));
    }
    let Ok(out) = app.run("timeline.copy", json!({ "features": features })) else { return copy_failed(app, None) };
    replace_clipboard(app);
    app.foreign_copy = app.session.foreign_copy.clone();
    let names: Vec<&str> = out.get("copied").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    app.set_status(format!("Copied {}", names.join(", ")), false);
    leave_text(app, format!("SolidCraft features: {}", names.join(", ")));
    true
}

/// Why the selected bodies can't be cut (`None`: they can): none selected, a locked one, or one
/// that is a placed copy's (it is moved through its component).
fn body_cut_refused(app: &SolveApp, bodies: &[String]) -> Option<String> {
    if bodies.is_empty() {
        return Some(tr!(app, "clipboard.select_bodies_to_cut").into());
    }
    let state = app.session.model.state();
    if let Some(b) = bodies.iter().find(|b| state.body(b).is_none()) {
        return Some(format!("{b} is a placed copy's body: cut it from its component's first placement"));
    }
    bodies.iter().find(|b| app.session.visibility.locked_bodies.contains(b)).map(|b| format!("{b} is locked"))
}

/// Why the selected components can't be cut (`None`: they can): one placed more than once (an
/// instance: cutting it would take every instance along), or held by a rigid group.
fn placement_cut_refused(app: &SolveApp, placements: &[Vec<u64>]) -> Option<String> {
    for path in placements {
        let Ok(p) = app.session.occurrence_placement(path) else { return Some("that component is gone".into()) };
        if app.session.doc.occurrences.iter().filter(|o| o.component == p.component).count() > 1 {
            return Some(format!("{} is placed more than once: an instance can't be cut (copy it instead)", p.name));
        }
        if app.session.doc.link_keeping_occurrence(p.occurrence).is_some() {
            return Some(format!("{} is inside a linked subassembly, which places it: change it in that design", p.name));
        }
        if app.session.held_by_rigid_group(p.occurrence).is_some() {
            return Some(format!("{} is held by a rigid group: Unlock Contents first", p.name));
        }
    }
    None
}

/// What Cut marks for the selection, or why it can't. A selected component takes what it holds
/// with it, and a selected feature takes the body it is the origin of, so those are left out of the
/// set (and so are not marked, nor moved on their own): components, features and bodies chosen
/// together are one move.
fn cut_set(app: &SolveApp) -> Result<CutSet, String> {
    let mut set = CutSet { placements: placement_selection(app), features: crate::timeline::selected_feature_ids(app), bodies: body_selection(app) };
    if set.is_empty() {
        return Err(tr!(app, "clipboard.select_to_cut").into());
    }
    if !set.placements.is_empty()
        && let Some(why) = placement_cut_refused(app, &set.placements)
    {
        return Err(why);
    }
    if !set.bodies.is_empty()
        && let Some(why) = body_cut_refused(app, &set.bodies)
    {
        return Err(why);
    }
    let doc = &app.session.doc;
    // A placement inside another selected one moves with it.
    let all = set.placements.clone();
    set.placements.retain(|p| !all.iter().any(|q| q.len() < p.len() && p.starts_with(q)));
    let held: Vec<u64> = set.placements.iter().filter_map(|p| app.session.occurrence_placement(p).ok()).map(|p| p.component).collect();
    let inside = |component: u64| held.iter().any(|c| doc.inside_component(component, *c));
    set.features.retain(|id| doc.feature(*id).is_some_and(|f| !inside(f.component)));
    let features = set.features.clone();
    // A body belongs to the feature it depends on first, and moves with it.
    let origins = app.session.body_origins();
    let state = app.session.model.state();
    set.bodies.retain(|b| {
        state.body(b).is_some_and(|body| {
            let origin = origins.get(&body.name).copied().unwrap_or(body.feature);
            !inside(doc.model_body_component(body)) && !features.contains(&origin)
        })
    });
    Ok(set)
}

/// What Cut says it marked, and how to leave it: "Cut 1 component, 3 features, 1 body (Esc to Cancel)".
fn cut_summary(set: &CutSet) -> String {
    let count = |n: usize, one: &str, many: &str| (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }));
    let parts: Vec<String> = [
        count(set.placements.len(), "component", "components"),
        count(set.features.len(), "feature", "features"),
        count(set.bodies.len(), "body", "bodies"),
    ]
    .into_iter()
    .flatten()
    .collect();
    format!("Cut {} (Esc to Cancel)", parts.join(", "))
}

/// The names of what `set` marks, for the system clipboard text.
fn cut_names(app: &SolveApp, set: &CutSet) -> Vec<String> {
    let placements = set.placements.iter().filter_map(|p| app.session.occurrence_placement(p).ok()).map(|p| p.name);
    let features = set.features.iter().filter_map(|id| app.session.doc.feature(*id)).map(|f| f.name.clone());
    placements.chain(features).chain(set.bodies.iter().cloned()).collect()
}

/// Is there something Cut would cut: sketch geometry in a sketch, otherwise components, bodies or
/// timeline features that may move.
pub fn can_cut(app: &SolveApp) -> bool {
    if app.session.active_sketch.is_some() {
        return !sketch_selection(app).is_empty();
    }
    cut_set(app).is_ok()
}

/// Cut: in a sketch, the selected sketch geometry (copied, then deleted: one undo step); otherwise
/// the selected components, bodies and timeline features, which stay until Paste moves them.
pub fn cut(app: &mut SolveApp) -> bool {
    if app.session.active_sketch.is_none() {
        let set = match cut_set(app) {
            Ok(set) => set,
            Err(why) => return copy_failed(app, Some(&why)),
        };
        clear_clipboard(app);
        let names = cut_names(app, &set);
        app.set_status(cut_summary(&set), false);
        leave_text(app, format!("SolidCraft cut: {}", names.join(", ")));
        // Another design pastes copies of the bodies and components cut, but features never leave their
        // design: a cut that holds any feature leaves another design nothing to paste.
        if set.features.is_empty() {
            app.foreign_copy =
                solidcraft_engine::ForeignCopy::of(&app.session, set.bodies.clone(), set.placements.clone()).ok().map(std::sync::Arc::new);
        }
        app.cut = set;
        // What is cut is the faded set; the selection that chose it would only muddy which that is.
        let _ = app.run("select.clear", json!({}));
        return true;
    }
    let entities = sketch_selection(app);
    if entities.is_empty() {
        let why = tr!(app, "clipboard.select_sketch_to_cut").to_string();
        return copy_failed(app, Some(&why));
    }
    let Ok(out) = app.run("sketch.cut", json!({ "entities": entities })) else { return copy_failed(app, None) };
    replace_clipboard(app);
    app.foreign_sketch_clip = app.session.sketch_clipboard.clone();
    let n = out.get("curves").and_then(Value::as_u64).unwrap_or(0) + out.get("points").and_then(Value::as_u64).unwrap_or(0);
    app.set_status(format!("Cut {n} sketch entities"), false);
    leave_text(app, format!("SolidCraft sketch geometry: {n} entities"));
    true
}

/// The point of the active sketch under `at` (screen), when `at` is over the viewport.
fn sketch_point(app: &SolveApp, at: Option<Pos2>) -> Option<[f64; 2]> {
    let at = at?;
    let rect = app.viewport.rect?;
    // Under a card or panel floating over the viewport is not over the sketch.
    if !rect.contains(at) || crate::shell::covered(app, at) {
        return None;
    }
    let proj = crate::viewport::projection(app, rect);
    // Paste goes where the cursor is, not to a point-cloud sample's projection (#14352).
    let (p, _) = crate::sketch_tools::without_cloud_snap(|| crate::viewport::sketch_point_at(app, &proj, at))?;
    Some([p.x, p.y])
}

/// How a paste in a sketch places the copied geometry (#21646).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SketchPaste {
    /// Ctrl+V: centred at the pointer in the sketch it was copied from; at the copied sketch
    /// coordinates in another sketch or design, where the pointer has nothing to do with it.
    Key,
    /// A menu's Paste: centred at the point the menu was opened, in any sketch.
    Menu,
    /// Paste in Place (Ctrl+Shift+V or the menu): at the copied sketch coordinates, in the
    /// sketch it was copied from too.
    InPlace,
}

/// Paste the copied sketch geometry into the active sketch, placed as `how` says (`at`: the
/// pointer or the menu's point on screen). Without a point over the sketch, a paste into the
/// sketch it was copied from lands offset from the original.
pub fn paste_sketch(app: &mut SolveApp, at: Option<Pos2>, how: SketchPaste) -> bool {
    let Some(active) = app.session.active_sketch else { return false };
    if !app.copied_ink.is_empty() {
        return crate::brush_3d::paste_strokes(app, at, how == SketchPaste::InPlace);
    }
    // Another design copied sketch geometry last: it pastes here at the same sketch
    // coordinates, its dimensions keeping their values rather than that design's parameters.
    if let Some(clip) = foreign_sketch(app).map(|c| c.for_another_design()) {
        app.session.sketch_clipboard = Some(clip);
    }
    let Some(clip) = app.session.sketch_clipboard.as_ref() else {
        app.set_status(tr!(app, "clipboard.nothing_sketch").to_string(), true);
        return false;
    };
    // `sketch` is cleared by a cut; `source_sketch` stays.
    let same_sketch = clip.sketch == active || clip.source_sketch == Some(active);
    let in_place = how == SketchPaste::InPlace || (how == SketchPaste::Key && !same_sketch);
    let params = match (in_place, sketch_point(app, at)) {
        (true, _) => json!({ "translate": [0.0, 0.0] }),
        (false, Some(p)) => json!({ "at": p }),
        (false, None) => json!({}),
    };
    let Ok(out) = app.run("sketch.paste", params) else { return false };
    let n = out.get("curves").and_then(Value::as_array).map_or(0, Vec::len) + out.get("points").and_then(Value::as_array).map_or(0, Vec::len);
    app.set_status(format!("Pasted {n} sketch entities (selected: drag them, or press M to move them)"), false);
    true
}

/// Paste: in a sketch, the copied sketch geometry as a menu's Paste places it
/// ([`SketchPaste::Menu`]); otherwise the copied features at the history marker, or
/// the copied bodies or components into the active component (components as new instances, or
/// with `new_copy` as independent copies).
pub fn paste(app: &mut SolveApp, at: Option<Pos2>) -> bool {
    paste_as(app, at, false)
}

/// [`paste`]; `new_copy`: copied components paste as independent copies (Ctrl+Shift+V).
pub fn paste_as(app: &mut SolveApp, at: Option<Pos2>, new_copy: bool) -> bool {
    paste_into(app, at, new_copy, None)
}

/// [`paste_as`], copied bodies and components going into `into` (a component and the placement
/// of it to place them by: a component's menu) instead of the active component.
pub fn paste_into(app: &mut SolveApp, at: Option<Pos2>, new_copy: bool, into: Option<(u64, Vec<u64>)>) -> bool {
    if app.session.active_sketch.is_some() {
        return paste_sketch(app, at, if new_copy { SketchPaste::InPlace } else { SketchPaste::Menu });
    }
    if !app.copied_ink.is_empty() && into.is_none() {
        return crate::brush_3d::paste_strokes(app, at, false);
    }
    let into = into.unwrap_or_else(|| {
        let active = app.session.active_component;
        (active, app.session.active_occurrence_path.clone().unwrap_or_else(|| app.session.doc.first_path(active)))
    });
    if design_copied_here(app) {
        app.set_status(tr!(app, "clipboard.design_into_itself").to_string(), true);
        return false;
    }
    if let Some(path) = app.linked_design_clipboard.clone() {
        // At the target component's origin when asked, not at the pointer (#17621).
        let at_origin = app.preferences.paste_components_at_origin;
        let (parent_path, translate) = if at_origin { (into.1.clone(), [0.0; 3]) } else { paste_placement(app, at) };
        let mut params = json!({"path": path, "reuse": true, "translate": translate});
        if at_origin {
            params["parent"] = json!(into.0);
        }
        // The copied design is one the user opened: its server is the user's choice.
        let hosts: Vec<String> = solidcraft_engine::io::vfs::network_host(&path).into_iter().collect();
        // Whether a design with components comes in as a subassembly is as last chosen in Insert
        // Design's panel: one component is what the command does untold, and a link to the
        // design that is there already stays as it is. A pasted occurrence is rigid.
        if app.insert_design_keeps_components {
            params["structure"] = json!(true);
        }
        let pasted = solidcraft_engine::io::vfs::allowing_hosts(&hosts, || app.run("component.insert_design", params));
        let Ok(out) = pasted else { return false };
        // Move/Copy opens on it, to place it.
        if let Some(id) = out.get("occurrence").and_then(Value::as_u64) {
            let mut path = parent_path;
            path.push(id);
            crate::dialogs_move::open_on_occurrence(app, path, true);
        }
        app.set_status(tr!(app, "clipboard.linked_pasted").to_string(), false);
        return true;
    }
    if let Some(copy) = foreign(app).cloned() {
        return paste_from_design(app, copy, into);
    }
    // Features copied later replace bodies and components (copying those empties the features).
    if app.session.clipboard.is_empty() && !app.cut.is_empty() {
        return paste_cut(app, into);
    }
    if app.session.clipboard.is_empty() && !app.copied_placements.is_empty() {
        return paste_placements(app, new_copy, into);
    }
    if app.session.clipboard.is_empty() && !app.copied_bodies.is_empty() {
        let bodies = app.copied_bodies.clone();
        // Placed by that placement: a component placed more than once gets them in each.
        let (component, path) = into;
        let Ok(out) = app.run("component.copy_bodies", json!({ "bodies": bodies, "component": component, "component_path": path })) else {
            return false;
        };
        let made: Vec<&str> = out.get("bodies").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        app.set_status(format!("Pasted {}", made.join(", ")), false);
        return true;
    }
    if app.session.clipboard.is_empty() {
        app.set_status(tr!(app, "clipboard.nothing_features").to_string(), true);
        return false;
    }
    // Into that component (that placement), each where its original is in the world.
    let (component, path) = into;
    app.run("timeline.paste", json!({ "component": component, "component_path": path })).is_ok()
}

/// Place the copied design's origin on the pointed solid surface, otherwise its parent's
/// XY plane. With no viewport point or a parallel/behind-camera ray, use the parent origin.
fn paste_placement(app: &SolveApp, at: Option<Pos2>) -> (Vec<u64>, [f64; 3]) {
    use cad_values::Vec3;
    use solidcraft_engine::doc;
    let path = app.session.active_occurrence_path.clone().unwrap_or_else(|| app.session.doc.first_path(app.session.active_component));
    let frame = app.session.occurrence_placement(&path).map(|p| p.world).unwrap_or(doc::IDENTITY);
    let origin = doc::apply_point(&frame, Vec3::ZERO);
    let at = at.zip(app.viewport.rect).filter(|(point, rect)| rect.contains(*point));
    let point = at
        .and_then(|(at, rect)| {
            let projection = crate::viewport::projection(app, rect);
            if let Some(point) = crate::viewport::pick_all(app, &projection, at).into_iter().find_map(|hit| match hit {
                crate::viewport::Hit::Face { point, .. } => Some(point),
                _ => None,
            }) {
                return point.is_finite().then_some(point);
            }
            let (ray_origin, ray_direction) = projection.ray(at);
            let normal = doc::apply_vector(&frame, Vec3::Z);
            let denominator = ray_direction.dot(normal);
            if denominator.abs() < 1e-9 {
                return None;
            }
            let distance = (origin - ray_origin).dot(normal) / denominator;
            let point = ray_origin + ray_direction * distance;
            (distance >= 0.0 && point.is_finite()).then_some(point)
        })
        .unwrap_or(origin);
    let local = doc::mat_inverse(&frame).map(|inverse| doc::apply_point(&inverse, point)).filter(|p| p.is_finite()).unwrap_or(Vec3::ZERO);
    (path, [local.x, local.y, local.z])
}

/// The bodies another design copied or cut, into `into` (a component, placed by its placement)
/// as imported bodies where they were in the world, or its components as independent copies,
/// where they were in the world or, with `paste_components_at_origin`, at that component's
/// origin; they are selected.
fn paste_from_design(app: &mut SolveApp, copy: std::sync::Arc<solidcraft_engine::ForeignCopy>, (component, path): (u64, Vec<u64>)) -> bool {
    if !copy.features.is_empty() {
        return paste_features(app, component, path).is_ok();
    }
    let design = copy.design.clone();
    app.session.foreign_copy = Some(copy);
    // Components go to the target's origin, or where they were in the world (#17621).
    let placement = if app.preferences.paste_components_at_origin { "origin" } else { "world" };
    let Ok(out) = app.run("component.paste_from_design", json!({ "component": component, "component_path": path, "placement": placement })) else {
        return false;
    };
    if let Some(paths) = out.get("paths").and_then(Value::as_array) {
        // Pasted components arrive folded.
        for path in paths {
            let path: Vec<u64> = path.as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
            crate::browser::close_placement(app, &path);
        }
        app.set_status(format!("Pasted independent copies of the components copied in {design}"), false);
        return true;
    }
    let made: Vec<&str> = out.get("bodies").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    app.set_status(format!("Pasted {} as imported bodies (without their history)", made.join(", ")), false);
    true
}

/// Move what was cut into `into` (a component, placed by its placement), where it is, in one
/// step (`browser.reparent`); what moved is selected and the cut is spent. What is gone, or
/// already there, is skipped. A move that can't be done says why and keeps the cut, to paste
/// somewhere else.
fn paste_cut(app: &mut SolveApp, (component, path): (u64, Vec<u64>)) -> bool {
    let cut = std::mem::take(&mut app.cut);
    let foreign = app.foreign_copy.take();
    let (placements, features, bodies) = {
        let doc = &app.session.doc;
        let state = app.session.model.state();
        let placements: Vec<Vec<u64>> = cut
            .placements
            .iter()
            .filter(|p| {
                app.session.occurrence_placement(p).is_ok()
                    && p.last().is_some_and(|id| doc.occurrences.iter().any(|o| o.id == *id && o.parent != component))
            })
            .cloned()
            .collect();
        let features: Vec<u64> = cut.features.iter().copied().filter(|id| doc.feature(*id).is_some_and(|f| f.component != component)).collect();
        let bodies: Vec<String> =
            cut.bodies.iter().filter(|b| state.body(b).is_some_and(|body| doc.model_body_component(body) != component)).cloned().collect();
        (placements, features, bodies)
    };
    if placements.is_empty() && features.is_empty() && bodies.is_empty() {
        app.set_status(tr!(app, "clipboard.already_there").to_string(), false);
        return true;
    }
    let params = json!({ "occurrences": placements, "features": features, "bodies": bodies, "component": component, "component_path": path });
    let Ok(out) = app.run("browser.reparent", params) else {
        app.cut = cut;
        app.foreign_copy = foreign;
        return false;
    };
    let ids = |key: &str| -> Vec<Value> { out.get(key).and_then(Value::as_array).cloned().unwrap_or_default() };
    let mut moved: Vec<Sel> = Vec::new();
    for id in ids("occurrences").iter().filter_map(Value::as_u64) {
        let to: Vec<u64> = path.iter().copied().chain([id]).collect();
        // Moved components arrive folded.
        crate::browser::close_placement(app, &to);
        moved.push(Sel::Occurrence { path: to });
    }
    for name in ids("features").iter().filter_map(Value::as_str) {
        if let Some(f) = app.session.doc.find_feature(name) {
            moved.push(Sel::Feature { id: f.id });
        }
    }
    for name in ids("bodies").iter().filter_map(Value::as_str) {
        moved.push(Sel::Body { name: name.to_string() });
    }
    let count = moved.len();
    let _ = app.run("select.set", json!({ "items": moved }));
    app.set_status(format!("Moved {count} {}", if count == 1 { "item" } else { "items" }), false);
    true
}

/// New instances (or with `new_copy`, independent copies) of the copied components in `into` (a
/// component, placed by its placement), where the components are; they are selected. A component
/// never goes inside itself or what it holds: that is refused and says so.
fn paste_placements(app: &mut SolveApp, new_copy: bool, (active, base): (u64, Vec<u64>)) -> bool {
    let mut made = Vec::new();
    let mut names = Vec::new();
    // What a new copy leaves behind (a joint to a part not copied, an image): said with the paste.
    let mut notices: Vec<String> = Vec::new();
    for path in app.copied_placements.clone() {
        let Some(placement) = app.session.occurrence_placement(&path).ok() else { continue };
        // Placed by that placement: a component placed more than once gets it in each.
        let source = json!({ "occurrence": placement.occurrence, "path": path, "parent": active, "parent_path": base, "in_place": true });
        let out = if new_copy {
            let mut p = source;
            p["component"] = json!(placement.component);
            app.run("component.paste_new", p)
        } else {
            app.run("occurrence.copy", source)
        };
        // A paste that can't be done (into itself) has said why.
        let Ok(out) = out else { return false };
        for notice in out["notices"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !notices.iter().any(|n| n == notice) {
                notices.push(notice.to_string());
            }
        }
        if let Some(id) = out.get("occurrence").and_then(Value::as_u64) {
            let path: Vec<u64> = base.iter().copied().chain([id]).collect();
            // Pasted components arrive folded.
            crate::browser::close_placement(app, &path);
            made.push(Sel::Occurrence { path });
        }
        names.push(placement.name);
    }
    if made.is_empty() {
        app.set_status(tr!(app, "clipboard.components_gone").to_string(), true);
        return false;
    }
    let _ = app.run("select.set", json!({ "items": made }));
    let how = if new_copy { "a new copy" } else { "a new instance" };
    let done = format!("Pasted {how} of {}", names.join(", "));
    if notices.is_empty() {
        app.set_status(done, false);
    } else {
        app.set_status(format!("{done}. {}", notices.join("; ")), false);
    }
    true
}

/// Which of the window's Edit actions would do something now, for a menu bar that greys the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditMenu {
    pub cut: bool,
    pub copy: bool,
    pub paste: bool,
    /// Paste would take text from the clipboard, when it holds some (a text field has the keyboard).
    pub paste_text: bool,
    pub select_all: bool,
}

/// What the Edit actions would do to the widget with the keyboard in the window `ctx` draws; `None`
/// while none has it.
fn keyboard_menu(ctx: &egui::Context) -> Option<EditMenu> {
    let id = ctx.memory(|m| m.focused())?;
    Some(if let Some(state) = egui::text_edit::TextEditState::load(ctx, id) {
        let selected = state.cursor.char_range().is_some_and(|r| !r.is_empty());
        EditMenu { cut: selected, copy: selected, paste: false, paste_text: true, select_all: true }
    } else if crate::ui_kit::grid_has_keyboard(ctx) {
        EditMenu { cut: true, copy: true, paste: false, paste_text: true, select_all: true }
    } else {
        EditMenu::default()
    })
}

/// What the Edit actions would do in a dialog's own window that has the keyboard, `ctx` drawing it: Cut,
/// Copy and Paste are sent there ([`menu_edit`]). Select All is not, so its key is left to the field.
pub(crate) fn window_menu(ctx: &egui::Context) -> EditMenu {
    let menu = keyboard_menu(ctx).unwrap_or_else(|| EditMenu { copy: labels_selected(ctx), ..EditMenu::default() });
    EditMenu { select_all: false, ..menu }
}

/// What Cut, Copy, Paste and Select All would act on now: the text field with the keyboard (its
/// selection), a table with it (which takes them all), selected label text, or the design (as the
/// global shortcuts handle them). Another widget with the keyboard (a button) takes none of them.
pub fn edit_menu(app: &SolveApp, ctx: &egui::Context) -> EditMenu {
    if app.file_picker_busy() || app.file_load_holds() {
        return EditMenu::default();
    }
    if let Some(menu) = crate::dialog_window::edit_menu(app, ctx).or_else(|| keyboard_menu(ctx)) {
        return menu;
    }
    let design = crate::toolbar::design_clipboard(app);
    EditMenu {
        cut: design && can_cut(app),
        copy: labels_selected(ctx) || (design && (something_to_copy(app) || face_selected(app))),
        paste: design && can_paste(app),
        paste_text: false,
        select_all: crate::toolbar::design_shown(app),
    }
}

/// Whether a text field or a table has the keyboard, in the dialog's own window while that has it and else in
/// the main one: the menu bar's Undo and Redo are its own then ([`menu_edit`]).
pub fn widget_has_keyboard(app: &SolveApp, ctx: &egui::Context) -> bool {
    crate::dialog_window::edit_menu(app, ctx).map_or_else(|| ctx.egui_wants_keyboard_input(), |menu| menu.paste_text)
}

/// An Edit menu item chosen with the mouse (the macOS menu bar's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuEdit {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// Does what an Edit menu item says, as its key does, with no key press made up where there is
/// another way: Cut, Copy and Paste are egui's requests for them (the window then sends its Cut,
/// Copy and Paste events, with the clipboard's text, which a text field, a table, selected label
/// text and the design all take); Undo, Redo and Select All run the design's own actions, whatever
/// keys they are on. A widget with the keyboard (a text field, a table) takes Undo, Redo and
/// Select All only as its shortcut keys, as egui has no event for them, so it gets those.
pub fn menu_edit(app: &mut SolveApp, ctx: &egui::Context, raw: &mut egui::RawInput, edit: MenuEdit) {
    let shortcut = |key: egui::Key, shift: bool| {
        let modifiers = egui::Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), shift, ..Default::default() };
        [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers })
    };
    // The window with the keyboard: a dialog in a window of its own has its fields there.
    let window = raw.viewports.iter().find(|(_, v)| v.focused == Some(true)).map_or(raw.viewport_id, |(id, _)| *id);
    let own = window == crate::dialog_window::viewport();
    let widget = if own { crate::dialog_window::field_has_keyboard(app) } else { ctx.egui_wants_keyboard_input() };
    let mut press = |app: &mut SolveApp, key: egui::Key, shift: bool| {
        if own {
            crate::dialog_window::press_there(app, shortcut(key, shift));
        } else {
            raw.events.extend(shortcut(key, shift));
        }
    };
    match edit {
        MenuEdit::Cut => ctx.send_viewport_cmd_to(window, egui::ViewportCommand::RequestCut),
        MenuEdit::Copy => ctx.send_viewport_cmd_to(window, egui::ViewportCommand::RequestCopy),
        MenuEdit::Paste => ctx.send_viewport_cmd_to(window, egui::ViewportCommand::RequestPaste),
        MenuEdit::Undo if widget => press(app, egui::Key::Z, false),
        MenuEdit::Redo if widget => press(app, egui::Key::Z, true),
        MenuEdit::SelectAll if widget => press(app, egui::Key::A, false),
        MenuEdit::Undo => crate::toolbar::FileAction::Undo.run(app),
        MenuEdit::Redo => crate::toolbar::FileAction::Redo.run(app),
        MenuEdit::SelectAll => app.start("select.all"),
    }
}

/// Is label text selected (in a message, say)? Copy copies it, not the design's selection (#32953).
fn labels_selected(ctx: &egui::Context) -> bool {
    ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection()
}

/// How long after a middle release a plain Paste still counts as the browser's PRIMARY paste.
const MIDDLE_PASTE_WINDOW: f64 = 0.3;

/// The frame's Copy, Cut and Paste events (and Ctrl+C / Ctrl+X / Ctrl+V sent as key presses), plus any
/// clipboard text a menu's Copy left. Called by the global shortcuts when no text field has the
/// keyboard. Returns the sorted indices in the remaining pressed-key stream where a handled clipboard
/// event occurred, so the shortcut loop resets `app.last_escape` in exact event order.
pub fn handle(app: &mut SolveApp, ctx: &egui::Context) -> Vec<usize> {
    let release_id = egui::Id::unique("edit_clipboard_middle_release");
    let last_release = ctx.data(|d| d.get_temp::<f64>(release_id));
    // Text highlighted in a menu or panel label is copied by egui itself from the Copy event,
    // so a copy then must not be taken for a copy of the model (#32953).
    let label_selected = labels_selected(ctx);
    let (copies, cuts, pastes, shift, pointer, release, escape_reset_at) = ctx.input_mut(|i| {
        let mut copies = 0;
        let mut cuts = 0;
        let mut pastes = 0;
        // Firefox on Linux sends primary-selection Paste events during middle-click navigation.
        // Include release frames and clicks completed within one frame; explicit Ctrl/Cmd+V still works.
        // The web runner paints a frame on pointerup, so the browser's paste that follows mouseup
        // arrives in a later frame: a plain Paste just after a middle release is navigation too.
        let after_release = !i.modifiers.command && last_release.is_some_and(|t| (0.0..MIDDLE_PASTE_WINDOW).contains(&(i.time - t)));
        let middle_navigation = i.pointer.button_down(egui::PointerButton::Middle)
            || i.pointer.button_pressed(egui::PointerButton::Middle)
            || i.pointer.button_released(egui::PointerButton::Middle)
            || after_release;
        let released = i.pointer.button_released(egui::PointerButton::Middle);
        let pasted = i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)));
        // One click sends one PRIMARY paste: forget the release once it is used or too old.
        let release = if released && !pasted {
            Some(i.time)
        } else if pasted || !after_release {
            None
        } else {
            last_release
        };
        let keep = |e: &egui::Event| match e {
            egui::Event::Copy if label_selected => true,
            egui::Event::Key { key: egui::Key::C, pressed: true, modifiers, .. }
                if label_selected && modifiers.command && !modifiers.shift && !modifiers.alt =>
            {
                true
            }
            egui::Event::Copy | egui::Event::Cut => false,
            egui::Event::Paste(_) if !middle_navigation => false,
            egui::Event::Key { key: egui::Key::C | egui::Key::X, pressed: true, modifiers, .. }
                if modifiers.command && !modifiers.shift && !modifiers.alt =>
            {
                false
            }
            egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. } if modifiers.command && !modifiers.alt => false,
            _ => true,
        };
        let mut kept_pressed = 0usize;
        let mut escape_reset_at = Vec::new();
        for e in &i.events {
            let handled = match e {
                egui::Event::Copy if label_selected => false,
                egui::Event::Key { key: egui::Key::C, pressed: true, modifiers, .. }
                    if label_selected && modifiers.command && !modifiers.shift && !modifiers.alt =>
                {
                    false
                }
                egui::Event::Copy => {
                    copies += 1;
                    true
                }
                egui::Event::Cut => {
                    cuts += 1;
                    true
                }
                egui::Event::Paste(_) if !middle_navigation => {
                    pastes += 1;
                    true
                }
                egui::Event::Key { key: egui::Key::C, pressed: true, modifiers, .. } if modifiers.command && !modifiers.shift && !modifiers.alt => {
                    copies += 1;
                    true
                }
                egui::Event::Key { key: egui::Key::X, pressed: true, modifiers, .. } if modifiers.command && !modifiers.shift && !modifiers.alt => {
                    cuts += 1;
                    true
                }
                egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. } if modifiers.command && !modifiers.alt => {
                    pastes += 1;
                    true
                }
                _ => false,
            };
            if handled {
                if escape_reset_at.last().copied() != Some(kept_pressed) {
                    escape_reset_at.push(kept_pressed);
                }
            } else if matches!(e, egui::Event::Key { pressed: true, .. }) {
                kept_pressed += 1;
            }
        }
        if copies > 0 || cuts > 0 || pastes > 0 {
            i.events.retain(keep);
            i.raw.events.retain(keep);
        }
        // The window system's paste event carries no keys: Shift held makes it Ctrl+Shift+V.
        (copies, cuts, pastes, i.modifiers.shift, i.pointer.latest_pos(), release, escape_reset_at)
    });
    ctx.data_mut(|d| {
        if let Some(t) = release {
            d.insert_temp(release_id, t);
        } else {
            d.remove::<f64>(release_id);
        }
    });
    if copies > 0 {
        copy(app);
    }
    if cuts > 0 {
        cut(app);
    }
    if pastes > 0 {
        if app.session.active_sketch.is_some() {
            paste_sketch(app, pointer, if shift { SketchPaste::InPlace } else { SketchPaste::Key });
        } else {
            paste_as(app, pointer, shift);
        }
    }
    flush(app, ctx);
    escape_reset_at
}

/// Write clipboard text a copy left.
pub fn flush(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(text) = app.clipboard_text.take() {
        ctx.copy_text(text);
    }
}

#[cfg(test)]
#[path = "edit_clipboard_tests.rs"]
mod tests;
