//! Faces of a hollow that a STEP surface model lists before another solid are named
//! `F<fid>:within:<number>` (#42564). The hollow was read as a solid of its own, in the file's
//! order; it now comes after every solid's outer shell, and the number is still its place in the
//! file. Older designs need no rewrite: such a face answers to `F<fid>:face:<number>` too, and the
//! other faces keep that name. The last release opens a design saved with this change with a
//! warning about the newer format number and reads every feature. One that picked a face by the new
//! name does not build there: it is shown as saved or left out, and the design says which.
