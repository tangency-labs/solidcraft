//! `assembly.drag_scope`: what a left drag on a part moves, in any workspace (the Navigation
//! Bar's Drag menu): every joint on its chain, only those inside its subassembly, only its own
//! joint, or nothing, so the drag selects. The window keeps the choice for the session and passes
//! it to the drag's `joint.reach` as its `scope`; the design doesn't change.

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
        .params("scope: assembly|subassembly|joint|none → scope. What a left drag on a part does, in any workspace: assembly moves every joint on its chain (the default); subassembly only the joints inside the subassembly it sits in, which stays put; joint only its own joint; none moves no part, and the drag selects with a rectangle. The Navigation Bar's Drag menu; kept by the window for the session; the design doesn't change."),
];

fn drag_scope(_s: &mut Session, p: &Value) -> Result<Value> {
    let asked = crate::schema::read::<DragScopeParams>(DRAG_SCOPE, p)?;
    Ok(json!(DragScopeResult { scope: asked.scope }))
}
