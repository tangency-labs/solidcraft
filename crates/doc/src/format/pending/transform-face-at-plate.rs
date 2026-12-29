//! A Transform Face saves `at_plate`: what the flat top of a block standing on a plate does where the
//! turn takes it below the plate's face (scx PF11756, behaviour decision 248). `cut_in`, what a new one
//! gets, goes on into the plate; `stop` ends at the plate's face. An older design has none, and its steps
//! rebuild as they were: the top cut in, but stopped where the axis was on or over it and only a corner of
//! the block's foot went below the plate. Such a step is saved without the field again, whatever else is
//! edited, until someone picks one of the two. The last release warns about the newer format number, opens
//! what it can read and keeps the rest: it ignores `at_plate` and builds the older tilt.
