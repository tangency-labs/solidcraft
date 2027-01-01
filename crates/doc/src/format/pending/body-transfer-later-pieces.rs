//! A Body Transfer (Create Components from Bodies, Move Bodies to Component, Combine with New
//! Component) keeps the pieces of its bodies that were there when it was made and that it leaves
//! where they are (`pieces_left`, a list of body names). With an empty list it moved its bodies
//! whole, and a piece split off them since goes along with them (#46122). With names in the list,
//! or in an older design without one, pieces stay where they were, and the step's timeline row says
//! which ones. The last release warns about the newer format number, opens the design, keeps the
//! list and moves only the bodies the step names.
