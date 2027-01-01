//! A `move` feature that makes a copy turned about an edge or round face can carry `turn_seen_from`:
//! a component the copied body and that edge were seen in together (none named: the body's own), and
//! its frame as the body saw it when it was copied. `closest` is the closest component that held both
//! then; once another one does, the copy turns as an older one. Otherwise the turn's line is found as that
//! placement of the body has it. Older designs have none and take the line into the frame of the body's first
//! placement, so nothing in them is rewritten and their copies stay where they are. The last release
//! warns about the newer format number, opens what it can read and keeps the rest: it turns such a
//! copy as an older one.
