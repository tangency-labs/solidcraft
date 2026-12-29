//! A design saves which way the material of a body lies in it (`material_axes`, by body name), set
//! with `material.assign`'s `axes`: the material the directions were given for (`material`), and
//! unit vectors of its axes `1`, `2` and `3` in the frame the body's geometry was made in, an axis
//! that was not said left out. `inspect.measure` and the analysis snapshot give them where the body
//! is. Older designs have none, so nothing is said of a body's directions, as before. The last
//! release warns about the newer format number, opens the design and keeps the field unread.
//!
//! Component links save `material_axes` on each entry of `inherited`: the directions the linked
//! design gave the body when the link last read it, absent when it gave none, as in older designs.
//! The last release keeps it as an unknown field.
