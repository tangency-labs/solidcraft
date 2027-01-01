//! `assembly.drag_scope`: what a left drag on a part moves, in any workspace (the Navigation
//! Bar's Drag menu): every joint on its chain, only those inside its subassembly, only its own
//! joint, only what sits directly in the active component, or nothing, so the drag selects. The
//! window keeps the choice for the session and passes it to the drag's `joint.reach` as its
//! `scope`; the design doesn't change.

use serde_json::{Value, json};

use super::CommandSpec;
use crate::schema::drag_scope::{DragScopeParams, DragScopeResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const DRAG_SCOPE: &str = "assembly.drag_scope";

const DRAG_SCOPE_CONTRACT: TypedContract<DragScopeParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(DRAG_SCOPE, "Drag Scope", crate::checked!("assembly.drag_scope", drag_scope))
        .icon("drag_scope_assembly").noundo().doc_only().contract(&DRAG_SCOPE_CONTRACT).output(output_schema_for::<DragScopeResult>)
        .params("scope: assembly|subassembly|joint|active|none → scope. What a left drag on a part does: assembly moves every joint on its chain (the default); subassembly only the joints inside the subassembly it sits in, which stays put; joint only its own joint; active, in Assemble mode, what sits directly in the active component, a subassembly there as one group, and nothing outside it; none moves no part, and the drag selects with a rectangle. The Navigation Bar's Drag menu; kept by the window for the session; the design doesn't change. A part that no joint, rigid group or ground holds is only dragged in Assemble mode."),
];

fn drag_scope(_s: &mut Session, p: &Value) -> Result<Value> {
    let asked = crate::schema::read::<DragScopeParams>(DRAG_SCOPE, p)?;
    Ok(json!(DragScopeResult { scope: asked.scope }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    /// Each scope comes back as asked, a missing or unknown one is refused, and the design and its
    /// history are left as they were.
    #[test]
    fn the_scope_comes_back_and_nothing_else_changes() {
        let mut s = Session::default();
        let (doc, steps) = (s.doc.clone(), s.undo.len());
        for scope in ["assembly", "subassembly", "joint", "active", "none"] {
            assert_eq!(s.execute(super::DRAG_SCOPE, &json!({ "scope": scope })).ok(), Some(json!({ "scope": scope })));
        }
        for bad in [json!({}), json!({"scope": "everything"}), json!({"scope": "none", "also": 1})] {
            assert!(s.execute(super::DRAG_SCOPE, &bad).is_err(), "{bad}");
        }
        assert!(std::sync::Arc::ptr_eq(&s.doc, &doc) && s.undo.len() == steps);
    }
}
