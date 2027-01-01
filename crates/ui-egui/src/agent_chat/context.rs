//! What the user had selected in the model, as context for a message ("Attach selection", #2286).
//! The describing lives in `solidcraft_engine::selection_context`, shared with the MCP server's
//! `selection` block; this is the chat's view of it.

pub use solidcraft_engine::selection_context::{
    Context, Entry, Kind, MAX_ITEMS, NameCache, clicked, current_sels, cut_is_gone, describe, describe_groups, describe_selection, is_gone,
    selection_count,
};

pub(super) fn historical_vertex(context: &Context, gone: &[bool], group: Option<u32>) -> bool {
    context.items.iter().zip(gone).any(|(item, &gone)| {
        gone && group.is_none_or(|id| id == item.group) && matches!(item.sels.first(), Some(solidcraft_engine::Sel::Vertex { .. }))
    })
}

/// Resolve again at dispatch: a cut can land while a message is in the queue.
/// Keep the transcript and its original coordinates untouched.
pub fn with_context(session: &solidcraft_engine::Session, text: &str, mut context: Context) -> String {
    for item in &mut context.items {
        item.resolve_vertex_for_agent(session);
    }
    let block = context.prompt_block();
    if block.is_empty() { text.to_string() } else { format!("{text}\n\n{block}") }
}
