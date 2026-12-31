//! A design can save a general tolerance for each component, in `annotations.general`: a table of
//! deviations by ranges of length, what it applies to (sizes, distances, angles), the standard it
//! names, a surface profile with the faces it isn't for, and a line of text. What a dimension or a
//! face takes from it is worked out when asked for and never saved. An older design has none, opens
//! as before and none is made for it, so no step is needed. The last release warns about the newer
//! format, opens what it can read and keeps the rest.
