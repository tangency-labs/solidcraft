//! What `ui-v3` adds to the panel world before it: a `controls` tree, returned as JSON text.
use super::{PluginHost, Result, State, limit, panel_v3_ui as wit};
use craft_plugin::ui::MAX_PANEL_BYTES;

/// `ui-v3` has types only. Its worlds call the host through `ui-v2`.
impl<H: PluginHost> wit::Host for State<H> {}

/// Bounds all the `controls` text one `describe` returned, before any of it is parsed. The nodes of a
/// hostile layout can all name the same text, so its total can be far more than the guest's memory.
pub(super) fn check_size(value: &wit::Declarations) -> Result<()> {
    let nodes = value.panels.iter().flat_map(|panel| &panel.layout.nodes);
    let bytes = nodes.fold(0usize, |total, node| match &node.widget {
        wit::Widget::Controls(text) => total.saturating_add(text.len()),
        _ => total,
    });
    if bytes > MAX_PANEL_BYTES { Err(limit("ui.controls: at most 1 MiB of JSON text")) } else { Ok(()) }
}
