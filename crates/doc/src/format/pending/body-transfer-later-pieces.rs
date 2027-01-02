//! A Body Transfer (Create Components from Bodies, Move Bodies to Component, Combine with New
//! Component) keeps what had been taken off its bodies when it was made, that stays where it is
//! (`pieces_left`), and of a body that is a piece itself also the one it was taken off, with the
//! other pieces of that one: each by its name and the step that made it, and whether a later step
//! had used it up. With an empty list it moved its bodies whole, and a piece split off them since
//! goes along with them (#46122). With pieces in the list, one that may be a part of those stays
//! where it was, as all do in an older design without a list, and the step's timeline row says which
//! ones.
//! `timeline.edit` also takes the pieces to leave by their names alone. The last release warns about
//! the newer format number, opens the design, keeps the list and moves only the bodies the step
//! names.
