//! A `move` feature that makes a copy turned about an edge or round face can carry `turn_line`: `own_part`
//! when the edge was the copied body's own part's, so the turn's line is where that part has it, and
//! `copied_at` when it was in the component the copy is made in, so the line is the edge's as seen from
//! where the body was copied. Older designs have none and take the line into the frame of the body's
//! first placement, so nothing in them is rewritten and their copies stay where they are. The last
//! release warns about the newer format number, opens what it can read and keeps the rest: it turns such
//! a copy as an older one.
