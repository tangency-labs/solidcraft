//! A Ruled Surface whose `edges` list has been edited since #43662 saves `chain_side` (a point on
//! one edge that stayed and the chain's traversal direction along it before the edit) so adding,
//! removing or reordering edges does not turn the ruled sheet over and flip downstream Offset
//! Surface or Thicken features.
//! Older designs and unedited Ruled Surfaces omit `chain_side` and continue to build with the
//! natural chain direction, so no existing design changes side and no migration step is needed.
//! The last release opens a design with `chain_side` with a warning about the newer format,
//! builds the ruled surface with the natural chain direction, and keeps the unread field when
//! saving, but not in a copy it pastes.
