//! A Body Transfer (Create Components from Bodies, Move Bodies to Component, Combine with New
//! Component) keeps the pieces of its bodies that were there when it was made and that it leaves
//! where they are (`pieces_left`, a list of body names). A piece split off its bodies since goes
//! along with them (#46122). An older design has no list: its pieces stay where they were, and the
//! step says which ones it leaves. The last release warns about the newer format number, opens the
//! design, keeps the list and moves only the bodies the step names.
