//! The frame of a render setup's surface (`surfaces[].local_frame`) can save `mirrored`, which says
//! its `v` runs clockwise from `u` seen from the side the pattern was laid on, and `space`, which is
//! `design` for a pattern that stays in the design while the part moves (#45633). Each is saved only
//! when set: a frame that is not mirrored and follows its part is written as before.
//!
//! An older design is not rewritten: its frames are not mirrored and follow their parts. The last
//! release opens a design that has either with a warning about the newer format, leaves out the
//! surfaces it cannot read and keeps them in the file.
