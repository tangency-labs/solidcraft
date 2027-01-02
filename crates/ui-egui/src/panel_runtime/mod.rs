//! Opt-in common panel runtime and retained production content bindings.
//! Model/commands, controller state, presentation and layout have separate owners.
mod app;
mod fixtures;
mod plugin;
mod preferences;
mod production;
mod specimen;

pub use app::*;
pub use fixtures::*;
pub(crate) use plugin::instance_for as plugin_instance;
pub(crate) use plugin::queue_selection;
#[cfg(test)]
pub(crate) use plugin::{draw_with_images as draw_plugin_panel_with_images, resolve_icon as resolve_plugin_panel_icon};
pub(crate) use preferences::PanelLayoutSnapshot;
pub(crate) use preferences::panel_layout_matches;
pub(crate) use preferences::panel_layout_snapshot;
pub(crate) use preferences::persistent_preferences_from_value;
pub(crate) use preferences::preferences_pending;
pub use preferences::*;
pub(crate) use production::PanelVisibilitySnapshot;
pub(crate) use production::SizedPanel;
pub(crate) use production::apply_placement_command;
pub(crate) use production::history_at_side;
pub(crate) use production::place_assistant;
pub(crate) use production::refresh_production;
pub(crate) use production::register_content_focus;
pub(crate) use production::reopen_history_panel;
pub(crate) use production::report_content_composer_height;
pub(crate) use production::report_content_extent;
pub(crate) use production::shared_content_composer_height;
pub(crate) use production::shared_content_measurement;
pub(crate) use production::sized_panels;
pub(crate) use production::strip_height;
#[cfg(test)]
pub(crate) use production::timeline_tall;
pub use solidcraft_ui_kit::panel_runtime::*;
pub use specimen::*;

#[cfg(test)]
mod tests;
