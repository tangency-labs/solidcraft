//! A Prism feature (#15967) saves its centre, number of sides, radius, height, taper, twist, tilt,
//! tilt direction, operation and turn; an angle of 0 is left out. Older designs have no such
//! feature, so nothing changes for them. The last release warns about the newer format number,
//! shows a design's prism as a feature it does not know, builds the rest, and keeps the prism in
//! the file when it saves.
