//! A modelled tapped Hole can save `"thread_clearance"`, a length expression (#32585): its hole is
//! drilled and its thread cut that far further into the material, radially, as a modelled Thread's
//! `"clearance"` moves a Thread (#4087), so a printed bolt fits. An older design has none and needs
//! no step: its holes keep their size and save the same bytes. The last release opens such a
//! design with the newer-file warning and builds the hole without the clearance, because its typed
//! reading leaves the field out; saving there keeps the field, as `newer_file` does.
