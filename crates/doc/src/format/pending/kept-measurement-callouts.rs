//! Kept measurements can show their name and current reading in the view (#39287).
//! Each saves only "show_callout" when visible and "callout_position" after a drag
//! (fractions of the view available to the box, retained while hidden). No reading
//! or projected geometry is saved. Older designs have no callouts and write as before.
//! The last release opens a newer design with a warning and keeps what it cannot read.
