//! Display states and their configuration-linking metadata.
//!
//! Saves `display_states` (per-state visibility and appearance snapshots),
//! `active_display_state`, `link_display_states`, and `config_display_states`
//! row links inside the configuration table.
//!
//! Older designs without these fields load with an empty display-state list,
//! no active display state, and linking disabled. The last release sees the
//! bumped format number and asks for an update instead of dropping the new
//! fields on save.