//! New Component in the windows of Extrude, Revolve, Sweep, Loft and the primitives: the fifth Operation choice, the Component
//! row under it for the name, and the parameters OK sends for it (`new_component`).

use serde_json::{Value, json};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind, OP_LABELS};
use crate::dialogs_surface::Surf;
use crate::tool_form::Field;

/// New Component's place in [`LABELS`]: the one operation only those features offer. It has no entry
/// in [`crate::dialogs::OPS`], so everything that reads those takes it as New Body.
pub(crate) const NEW_COMPONENT: usize = OP_LABELS.len();

/// The Operation choices of the features that offer New Component.
pub(crate) const LABELS: [&str; NEW_COMPONENT + 1] = ["New Body", "Join", "Cut", "Intersect", "New Component"];

/// The icons of [`LABELS`], in the same order.
pub(crate) const ICONS: [&str; NEW_COMPONENT + 1] = ["body", "operation_join", "operation_cut", "operation_intersect", "component"];

/// The dialog's draft of the component's name, kept in [`Dialog::extra`].
pub(crate) const NAME: &str = "component_name";

/// Whether the primitive command `cmd` offers New Component: the six solids and Coil.
pub(crate) fn primitive_offers(cmd: &str) -> bool {
    matches!(cmd, "solid.box" | "solid.cylinder" | "solid.sphere" | "solid.torus" | "solid.cone" | "solid.wedge" | "solid.coil")
}

/// Whether the window is of a feature that offers New Component.
fn offers(d: &Dialog) -> bool {
    match &d.kind {
        Kind::Extrude { .. }
        | Kind::Revolve { .. }
        | Kind::Sweep { .. }
        | Kind::Loft { .. }
        | Kind::Pipe { .. }
        | Kind::BoundaryFill { .. }
        | Kind::Surface(Surf::Thicken { .. }) => true,
        Kind::Primitive { cmd, .. } => primitive_offers(cmd),
        _ => false,
    }
}

fn chosen(d: &Dialog) -> bool {
    offers(d)
        && matches!(
            d.kind,
            Kind::Extrude { operation: NEW_COMPONENT, .. }
                | Kind::Revolve { operation: NEW_COMPONENT, .. }
                | Kind::Sweep { operation: NEW_COMPONENT, .. }
                | Kind::Loft { operation: NEW_COMPONENT, .. }
                | Kind::Primitive { operation: NEW_COMPONENT, .. }
                | Kind::Pipe { operation: NEW_COMPONENT, .. }
                | Kind::BoundaryFill { operation: NEW_COMPONENT, .. }
                | Kind::Surface(Surf::Thicken { operation: NEW_COMPONENT, .. })
        )
}

/// The component the edited extrude started, when the window edits one that did.
fn edited(app: &SolveApp, d: &Dialog) -> Option<u64> {
    d.editing.and_then(|(id, _)| app.session.doc.component_started_by(id))
}

/// An edit of an extrude that started a component opens on New Component, with its name.
pub(crate) fn seed_edit(app: &SolveApp, d: &mut Dialog, feature: u64) {
    let doc = &app.session.doc;
    let Some(component) = doc.component_started_by(feature) else { return };
    let (Kind::Extrude { operation, .. }
    | Kind::Revolve { operation, .. }
    | Kind::Sweep { operation, .. }
    | Kind::Loft { operation, .. }
    | Kind::Primitive { operation, .. }
    | Kind::Pipe { operation, .. }
    | Kind::BoundaryFill { operation, .. }
    | Kind::Surface(Surf::Thicken { operation, .. })) = &mut d.kind
    else {
        return;
    };
    *operation = NEW_COMPONENT;
    if let Some(component) = doc.components.iter().find(|c| c.id == component) {
        d.extra.insert(NAME.into(), json!(component.name));
    }
}

/// The Component row (the new component's name), shown while New Component is chosen. Left empty, the component gets
/// the default name.
pub(crate) fn name_row(d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    if !chosen(d) {
        return false;
    }
    let mut name = d.extra.get(NAME).and_then(Value::as_str).unwrap_or_default().to_string();
    let enter = render(host, [Field::text(NAME, "ui.component_name", &mut name, tr!("ui.component_name_hint"))]);
    d.extra.insert(NAME.into(), json!(name));
    enter
}

/// Writes the window's component choice into its commands: `new_component` and the typed name,
/// or, for an edit that moved away from New Component, `new_component: false`.
pub(crate) fn apply(app: &SolveApp, d: &Dialog, cmds: &mut [(String, Value)]) -> Result<(), String> {
    if !offers(d) {
        return Ok(());
    }
    let new = chosen(d);
    // Some picks (profiles with faces, faces of several bodies) make several extrusions, each of
    // which would start a component of its own.
    if new && d.editing.is_none() && cmds.len() > 1 {
        return Err(tr!("ui.new_component_one_extrude").into());
    }
    let leaves = !new && edited(app, d).is_some();
    let name = d.extra.get(NAME).and_then(Value::as_str).map(str::trim).filter(|name| !name.is_empty());
    for (command, params) in cmds {
        let params = if command == "timeline.redefine" { params.get_mut("params") } else { Some(params) };
        let Some(map) = params.and_then(Value::as_object_mut) else { continue };
        if new {
            map.insert("operation".into(), json!("new_component"));
            if let Some(name) = name {
                map.insert(NAME.into(), json!(name));
            }
        } else if leaves {
            map.insert("new_component".into(), json!(false));
        }
    }
    Ok(())
}
