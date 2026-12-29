//! A Boundary Fill made in a component from a tool body or plane of another component stores
//! `Feature::profile_frame`, as Extrude, Sweep and Pipe do for a sketch of another component
//! (#27764): the placement of the fill's component against the common ancestor of the two
//! components when the fill was made. A later move or joint of the fill's component then moves
//! the fill with it, and a move of the tool's component still moves the tool. Older designs need
//! no transformation: a fill without the field is placed through the live placements, as before,
//! so its result is unchanged. The last release warns about the newer format, opens the design,
//! places such a fill through the live placements, and keeps the field when saving.
