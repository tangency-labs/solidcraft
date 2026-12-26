//! Fillet and Chamfer save a sharp corner's turn (`step_convex`) and the hashes of
//! its STEP sources (`step_source`) at the last matching revision. Local edits can
//! change the turn. If the STEP edge changes direction, they keep its original
//! direction for a warning. Older picks with only a turn must match before adopting
//! the source. Picks without a turn learn it from the old body on Update Links.
//! The last release warns about the newer format, opens what it can and keeps the rest.
