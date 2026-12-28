//! What a left drag on a part moves (`assembly.drag_scope`, the Navigation Bar's Drag menu), in
//! any workspace: a jointed part moves its whole chain (the default), only the joints inside the
//! subassembly it sits in, or only its own joint (`joint.reach`'s `scope`). In Assemble mode the
//! active component's parts can be the choice: what sits directly in the active component moves, a
//! subassembly there as one group. With Nothing no part moves, free or jointed, and the drag draws a selection box as a drag from empty space does.
//! The window keeps the choice for the session, as it keeps the selection mode.

use solidcraft_engine::doc::joints::ReachScope;
use solidcraft_engine::schema::drag_scope::DragScope;

use crate::SolveApp;

/// The command that sets the choice.
pub(crate) const COMMAND: &str = "assembly.drag_scope";

/// Whether a left drag on a part may move it: not with Drag set to Nothing.
pub(crate) fn moves_parts(app: &SolveApp) -> bool {
    app.ui.drag_scope != DragScope::Nothing
}

/// Whether a drag in Assemble mode moves only what sits directly in the active component.
pub(crate) fn follows_active(app: &SolveApp) -> bool {
    app.ui.drag_scope == DragScope::Active && app.session.assembling()
}

/// The joints a drag of a jointed part moves, as `joint.reach` takes them.
pub(crate) fn reach_scope(app: &SolveApp) -> ReachScope {
    match app.ui.drag_scope {
        DragScope::Subassembly => ReachScope::Subassembly,
        DragScope::Joint => ReachScope::Joint,
        DragScope::Assembly | DragScope::Active | DragScope::Nothing => ReachScope::Chain,
    }
}

/// `joint.reach`'s name for `scope`.
pub(crate) fn reach_scope_name(scope: ReachScope) -> &'static str {
    match scope {
        ReachScope::Chain => "chain",
        ReachScope::Subassembly => "subassembly",
        ReachScope::Joint => "joint",
    }
}

/// A choice's icon on the Assemble Mode tab and in command search's menu: a robot arm with the
/// parts that move shaded, in [`DragScope::ALL`] order.
const RIBBON_ICONS: [&str; 5] = ["drag_scope_assembly", "drag_scope_subassembly", "drag_scope_joint", "drag_scope_active", "drag_scope_none"];

/// The place of `scope` in [`DragScope::ALL`].
fn index(scope: DragScope) -> usize {
    DragScope::ALL.iter().position(|s| *s == scope).unwrap_or(0)
}

/// A choice's icon on the Assemble Mode tab and in command search's menu.
pub(crate) fn icon(scope: DragScope) -> &'static str {
    RIBBON_ICONS.get(index(scope)).copied().unwrap_or(RIBBON_ICONS[0])
}

/// A choice's icon on the Navigation Bar, the slot's and its menu's: the bar's flat family.
pub(crate) fn bar_icon(scope: DragScope) -> &'static str {
    let icons = crate::navigation_slots::DRAG_SCOPE_ICONS;
    icons.get(index(scope)).copied().unwrap_or(icons[0])
}

/// The message id of a choice's label in the Drag menu.
pub(crate) fn label_id(scope: DragScope) -> &'static str {
    match scope {
        DragScope::Assembly => "navbar.drag_scope.assembly",
        DragScope::Subassembly => "navbar.drag_scope.subassembly",
        DragScope::Joint => "navbar.drag_scope.joint",
        DragScope::Active => "navbar.drag_scope.active",
        DragScope::Nothing => "navbar.drag_scope.none",
    }
}

/// Takes `assembly.drag_scope`'s answer.
pub(crate) fn applied(app: &mut SolveApp, reply: &serde_json::Value) {
    if let Some(scope) = reply.get("scope").and_then(serde_json::Value::as_str).and_then(DragScope::parse) {
        app.ui.drag_scope = scope;
    }
}
