//! The pieces a feature splits a body into take its body names in the order of their face names.
//! Since format 104 (`names-past-400-features`) a body with 400 features or more before it has
//! those from its history, where they were its faces' numbers, so a design saved before gave its
//! names to other pieces when it was opened. Its features from the 400th on, sketches aside, are now marked
//! `numbered_piece_order` as the design is read, and keep the pieces they were saved with; no step
//! is needed. The last release warns about the newer format number, opens the design and gives the
//! names to the other pieces, as it does with the design as it was. Designs it has saved itself are
//! left as they are: nothing in them says which piece had the name.
