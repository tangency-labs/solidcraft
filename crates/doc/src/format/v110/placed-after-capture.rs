//! A design saves `placed_after`: for a component that was put somewhere without a timeline entry after a
//! `capture_position` feature had moved it, the id of the last such feature before it (#42112). Deleting that feature
//! then leaves the component where it was put. Older designs have none, and there a component goes back by the deleted
//! move as before. The last release warns about the newer format number, opens the design and keeps the field.
