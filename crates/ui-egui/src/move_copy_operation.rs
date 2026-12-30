//! What Move/Copy's Create Copy does with the copies (#24379): new bodies, as ever, or joined to,
//! cut from or intersected with one Target Body. OK makes the copies and then one Combine of all
//! of them with the target, together one Undo. The timeline holds both, so the Combine is edited
//! as any other.

use serde_json::{Value, json};
use solidcraft_engine::{ComputedCommands, Sel};

use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind, OP_LABELS, OPS};
use crate::selection::{BODIES, SelInput, SelectionExt as _};
use crate::tool_form::Field;

/// The label of the pick the Operation row reveals.
pub(crate) const TARGET: &str = "Target Body";
/// The operation chosen (one of [`OPS`]). Dialog state, never a parameter of `solid.move`.
pub(crate) const OPERATION: &str = "copy_operation";

/// Whether the dialog makes copies of bodies. Copies of components stay components, and an
/// edited move leaves the operation to the Combine after it.
fn offered(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Move { .. })
        && d.editing.is_none()
        && crate::dialogs_move::copies(d)
        && !crate::selection::items(&d.inputs, 0).iter().any(|pick| matches!(pick, Sel::Occurrence { .. }))
}

fn chosen(d: &Dialog) -> usize {
    let saved = d.extra.get(OPERATION).and_then(Value::as_str);
    OPS.iter().position(|op| Some(*op) == saved).unwrap_or(0)
}

/// The Operation row, and the Target Body under it for all but New Body.
pub(crate) fn rows(host: &mut impl ToolBody, d: &mut Dialog) {
    let mut operation = 0;
    if offered(d) {
        let current = chosen(d);
        operation = current;
        render(host, [Field::choice("move_operation", "Operation", &mut operation, &OP_LABELS).reveals(&[TARGET])]);
        if operation != current {
            d.extra.insert(OPERATION.into(), json!(OPS.get(operation)));
            d.error = None;
        }
    }
    let at = d.inputs.iter().position(|input| input.label == TARGET);
    match at {
        None if operation != 0 => {
            // The next click is the target's, once the move has all its other picks.
            let free = matches!(d.kind, Kind::Move { mode: crate::dialogs_move::FREE, .. });
            let optional = |i: usize| (free && i == 1) || crate::dialogs_move::optional_pivot(&d.kind, i);
            let picked = |(i, input): (usize, &SelInput)| !input.items.is_empty() || optional(i);
            if d.inputs.iter().enumerate().all(picked) {
                d.active = d.inputs.len();
            }
            d.inputs.push(SelInput::new(TARGET, BODIES, false).follows_control());
        }
        Some(at) if operation == 0 => {
            d.inputs.remove(at);
            if d.active >= at {
                d.active = 0;
            }
        }
        _ => {}
    }
}

/// Take the Target Body out of the inputs while the move's own are replaced, to go back last.
pub(crate) fn take_target(d: &mut Dialog) -> Option<SelInput> {
    let at = d.inputs.iter().position(|input| input.label == TARGET)?;
    Some(d.inputs.remove(at))
}

/// The Combine that follows the copies.
pub(crate) struct Combine {
    target: String,
    operation: &'static str,
}

/// The Combine OK runs after the copies: none for New Body, and a refusal while no target is
/// picked.
pub(crate) fn combine(d: &Dialog) -> Result<Option<Combine>, String> {
    let operation = chosen(d);
    if operation == 0 || !offered(d) {
        return Ok(None);
    }
    let picks = d.inputs.iter().find(|input| input.label == TARGET).map(|input| input.items.body_names()).unwrap_or_default();
    let target = picks.into_iter().next().ok_or("select the target body first")?;
    Ok(OPS.get(operation).map(|operation| Combine { target, operation }))
}

impl Combine {
    /// Combine the bodies the computed copies made with the target.
    pub(crate) fn run(&self, computed: &mut ComputedCommands) -> Result<(), String> {
        let copies: Vec<Value> = computed
            .replies()
            .filter(|(command, _)| *command == "solid.move")
            .filter_map(|(_, reply)| reply.get("created_bodies")?.as_array())
            .flatten()
            .cloned()
            .collect();
        computed
            .execute_after("solid.combine", &json!({ "target": self.target, "tools": copies, "operation": self.operation }))
            .map_err(|e| e.to_string())
    }
}
