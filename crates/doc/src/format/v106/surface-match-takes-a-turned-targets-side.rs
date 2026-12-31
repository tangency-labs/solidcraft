//! `surface_match` saves `turned_side`: the rebuilt face takes the side of a target turned over by
//! Reverse Normal (#42459). A design saved before has none and rebuilds as it did, on the side of
//! the target's surface. The last release drops the field and rebuilds the match that way too.
