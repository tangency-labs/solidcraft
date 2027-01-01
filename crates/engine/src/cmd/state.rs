//! Command state shared by command discovery and interactive hosts.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::Session;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CommandState {
    /// The toggle's value, or None for a command without a single check mark.
    pub checked: Option<bool>,
    /// A tool is running, a window is open, or the command's effect is active.
    pub pressed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct StateOverlay {
    /// The command with a live tool or modal dialog.
    pub running: Option<String>,
    /// Commands with independently open windows. A window may have several command IDs.
    pub open: BTreeSet<String>,
}

/// Persistent effects represented by session status items.
pub const PERSISTENT_COMMANDS: &[&str] = &[
    "inspect.accessibility",
    "inspect.continuity",
    "inspect.curvature_map",
    "inspect.draft",
    "inspect.environment_map",
    "inspect.overhang",
    "inspect.section",
    "inspect.thickness",
    "inspect.zebra",
];

pub const COMPONENT_COLORS: &str = "inspect.colored_components";

/// Surface Types: every face in the colour of the surface the kernel stores it on; a view toggle like
/// [`COMPONENT_COLORS`].
pub const SURFACE_TYPES: &str = "inspect.surface_types";

/// Weld Check: the weld beads in the colour of their weld's grade; a view toggle like [`COMPONENT_COLORS`].
pub const WELD_CHECK: &str = "inspect.weld_check";

pub fn persistent_command(id: &str) -> bool {
    id == COMPONENT_COLORS || id == SURFACE_TYPES || id == WELD_CHECK || id == super::sketch_note::HIGHLIGHTED || PERSISTENT_COMMANDS.contains(&id)
}

pub fn persistent_available(id: &str, section_status: bool) -> bool {
    persistent_command(id) && (id != "inspect.section" || section_status)
}

fn tool_window_or_analysis(session: &Session, overlay: &StateOverlay, id: &str) -> bool {
    overlay.running.as_deref() == Some(id) || overlay.open.contains(id) || session.active_analysis() == Some(id)
}

/// State of a command by its canonical registry ID.
pub fn command_state(session: &Session, overlay: &StateOverlay, id: &str) -> CommandState {
    let checked = match id {
        COMPONENT_COLORS => Some(session.colored_components.is_some()),
        SURFACE_TYPES => Some(session.surface_types),
        WELD_CHECK => Some(session.weld_check()),
        super::sketch_note::HIGHLIGHTED => Some(session.sketch_notes),
        "view.shots_strip" => Some(overlay.open.contains(id)),
        _ if PERSISTENT_COMMANDS.contains(&id) => Some(session.status_items().iter().any(|item| item.command == id)),
        _ => None,
    };
    CommandState { checked, pressed: checked == Some(true) || tool_window_or_analysis(session, overlay, id) }
}

/// The ribbon paints a persistent check separately. Its transient highlight follows only
/// the running tool for these buttons, even when the persistent presentation is disabled.
pub fn ribbon_pressed(session: &Session, overlay: &StateOverlay, id: &str, section_status: bool) -> bool {
    if persistent_available(id, section_status) { overlay.running.as_deref() == Some(id) } else { tool_window_or_analysis(session, overlay, id) }
}

/// A choice row represents one argument to a command. Display and selection modes belong
/// to the host, while the document owns its units. An unparameterised call has no such mark.
pub fn command_choice_checked(session: &Session, id: &str, params: &Value, current: &Value) -> Option<bool> {
    let key = match id {
        "document.units" => return Some(params.get("units")?.as_str()? == session.doc.units),
        "assembly.drag_scope" => "scope",
        "browser.opacity" => "percent",
        "layout.apply" => "name",
        "select.filter" | "select.mode" => "mode",
        "view.tool" => "tool",
        "body.visual_style" | "view.visual_style" => "style",
        // The row toggles the setting, so its argument is the next value.
        "view.body_styles" | "view.ribbon_tabs_only" | "select.dimensions_on_click" => return current.as_bool(),
        _ => return None,
    };
    let choice = params.get(key)?;
    Some(!choice.is_null() && choice == current)
}

/// The selected opacity for browser.opacity. Mixed or empty targets have no current choice.
pub fn common_opacity(session: &Session, bodies: &[String], paths: &[Vec<u64>]) -> Option<u8> {
    let opacity = &session.visibility.opacity;
    let mut values = bodies.iter().map(|name| opacity.body(name)).chain(paths.iter().map(|path| opacity.placement(path)));
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}
