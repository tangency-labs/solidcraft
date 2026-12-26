//! A GPU path tracing render setup saves `see_through`: what a see-through look (opacity below 1)
//! on a body or face without glass settings renders as, `opaque` or `refuse`. Thin glass from the
//! look, the default, is not written.
//! An older design has no such field and gets thin glass from the look, where it was refused before.
//! The last release opens a design that has the field with a warning about the newer format number
//! and keeps what it cannot read.
