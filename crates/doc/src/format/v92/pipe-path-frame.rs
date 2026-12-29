//! A Pipe made in a component along a path sketch of another component stores
//! `Feature::profile_frame`, as Extrude, Revolve and Sweep do for their profile sketch (#27764):
//! the placement of the pipe's component against the common ancestor of the two components when
//! the pipe was made. A later move or joint of the pipe's component then moves the pipe with it,
//! and a move of the path sketch's component still moves the path. Older designs need no
//! transformation: a pipe without the field reads its path through the live placements, as
//! before, so its result is unchanged. The last release warns about the newer format, opens the
//! design, reads such a pipe's path through the live placements, and keeps the field when saving.
