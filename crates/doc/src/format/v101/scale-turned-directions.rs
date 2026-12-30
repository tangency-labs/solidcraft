//! A Scale by different factors can save `turn`, the rotation of the X, Y and Z it scales along, as
//! a box saves its own. Moving or pasting the scaled bodies into a component placed turned sets it,
//! so the bodies keep their shape. It is left out when the directions are the component's own axes
//! and for a single `factor`. With three equal factors it has no effect. Older designs never have
//! it and build as they did. The last release warns about the newer format and keeps the field on
//! save, but scales along the component's axes.
