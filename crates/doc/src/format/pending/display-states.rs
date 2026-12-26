//! A design can save display states (`display_states`): named snapshots of what is shown
//! (the `visibility` lists as they were) and how it looks, for switching the view with
//! one command without changing the model. Older designs need no transformation: they have none.
//! The last release asks for an update instead of opening a design with this format number.
//! A configuration can have display states of its own (`config_display_states`, by the id of its
//! row): they are offered while it is active, and go with it when it is deleted. Each
//! configuration also keeps which state it shows (`config_display_state_choice`).
