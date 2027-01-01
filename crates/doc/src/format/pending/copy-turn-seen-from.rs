//! A `move` feature that makes a copy turned about an edge or round face can carry `turn_seen_from`:
//! the closest component around both the copied body and that edge (none named: the body's own), and
//! its frame as the body saw it when it was copied. `other_placement` says that a closer component
//! holds both, with the edge picked at another placement of it. The turn's line is then found as that placement of the body has it. Older
//! designs have none and take the line into the frame of the body's first placement, so nothing in
//! them is rewritten and their copies stay where they are. The last release warns about the newer
//! format number, opens what it can read and keeps the rest: it turns such a copy as an older one.
