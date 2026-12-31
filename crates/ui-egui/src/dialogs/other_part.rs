//! The note at the top of a feature's form when everything picked is in one component and the feature
//! would go into another: the active one, which clicks on a part leave as it is (#24153). A
//! button beside it makes the picked component active, with the picks kept.

use super::{Dialog, Sel, Session, body_placement_path};
use crate::SolveApp;
use crate::tool_form::{Content, Field, render};
use serde_json::json;

/// The commands whose feature works on the bodies picked, or builds from the profiles picked. A
/// feature that takes bodies of several components as a rule (Combine, Align, Move) and one that
/// finds its component itself (a pattern or mirror) say nothing.
const PART_FEATURES: &[&str] = &[
    "solid.fillet",
    "solid.chamfer",
    "solid.hole",
    "solid.extrude",
    "solid.revolve",
    "solid.shell",
    "solid.draft",
    "solid.offset_face",
    "solid.replace_face",
    "solid.transform_face",
    "solid.thread",
    "solid.split_face",
    "solid.split_body",
    "face.delete",
];

/// The component everything picked in `d` is in, where a new feature of `d` would go into another
/// one. `None` while editing (the feature stays where it is), with New Component (it makes its
/// own), with picks in several components or none, and for a component that can't be made active:
/// one that a link keeps.
pub(super) fn picked_component(s: &Session, d: &Dialog) -> Option<u64> {
    if d.editing.is_some() || s.active_sketch.is_some() || !d.command().is_some_and(|c| PART_FEATURES.contains(&c)) {
        return None;
    }
    if crate::dialogs_new_component::chosen(d) {
        return None;
    }
    let mut picked = None;
    for item in d.inputs.iter().flat_map(|input| &input.items) {
        let Some(component) = component_of(s, item) else { continue };
        if *picked.get_or_insert(component) != component {
            return None;
        }
    }
    picked.filter(|&c| c != 0 && c != s.active_component && s.doc.link_keeping_component(c).is_none())
}

/// The component of the body or sketch `item` is on; `None` for anything else (a plane, an axis).
fn component_of(s: &Session, item: &Sel) -> Option<u64> {
    match item {
        Sel::Body { name: body } | Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => {
            let own = s.model.state();
            // a further placement's body has its name in the world only
            let component = own.body(body).map(|b| s.doc.model_body_component(b));
            component.or_else(|| {
                let world = crate::open_meshing::session_world(s);
                world.body(body).map(|b| s.doc.model_body_component(b))
            })
        }
        Sel::Profile { sketch: id, .. }
        | Sel::Feature { id }
        | Sel::ExternalSketchPoint { sketch: id, .. }
        | Sel::PlacedSketchPoint { sketch: id, .. } => s.doc.feature(*id).map(|f| f.component),
        // a finished sketch's point, as Hole takes it: `<sketch id>:<point id>`
        Sel::SketchPoint { id } => {
            let sketch = id.split_once(':')?.0.parse().ok()?;
            s.doc.feature(sketch).map(|f| f.component)
        }
        _ => None,
    }
}

/// The note and its button, where they apply ([`picked_component`]).
pub(super) fn rows(app: &mut SolveApp, d: &Dialog, ui: &mut egui::Ui) {
    let Some(component) = picked_component(&app.session, d) else { return };
    let name = |id: u64| app.session.doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone());
    let Some(part) = name(component) else { return };
    let note = match name(app.session.active_component).filter(|_| app.session.active_component != 0) {
        Some(active) => tr!("ui.other_part_component", part = &part, active = &active).to_string(),
        None => tr!("ui.other_part_design", part = &part).to_string(),
    };
    let label = tr!("ui.other_part_activate", part = &part).to_string();
    let mut activate = false;
    render(
        ui,
        [
            Field::content("other_part", Content::Note(&note)),
            Field::action("other_part_activate", &label, true, &mut activate).target("dialog:other_part_activate"),
        ],
    );
    if activate {
        // the placement the first pick that has one is in: the one the user is looking at
        let path = d.inputs.iter().flat_map(|input| &input.items).find_map(|item| match item {
            Sel::Body { name: body } | Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => {
                body_placement_path(&app.session, body)
            }
            Sel::PlacedSketchPoint { path, .. } if !path.is_empty() => Some(path.clone()),
            _ => None,
        });
        let params = match path {
            Some(path) => json!({"component": component, "occurrence": path.last(), "path": path}),
            None => json!({"component": component}),
        };
        // refused while a file is being saved, say
        if let Err(why) = app.run("component.activate", params) {
            app.set_status(why, true);
        }
    }
}
