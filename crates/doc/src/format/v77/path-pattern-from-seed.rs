//! A Pattern on Path made now saves `from_seed: true` (#22097). With no start point, its copies
//! are measured from where the patterned bodies sit on the path, so they follow the path. A
//! design saved before has no such field and keeps what it built for bodies: those copies are
//! measured from the path's start. A pattern of features is measured from where those features
//! sit even when the field is absent: the field only recorded the body rule (#18476). On a
//! closed path, copies continue past the end onto the start; on an open one, copies measured
//! from the bodies or the features carry on straight past its ends. A pattern that already
//! fitted on the path is unchanged by that; one that was refused for running past the end of a
//! closed path now builds. The last release warns that the file is newer, opens
//! what it can read, and keeps the rest.
