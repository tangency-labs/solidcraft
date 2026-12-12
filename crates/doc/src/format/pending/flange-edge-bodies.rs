//! Edge flanges may save a body name with each edge, so edges on different sheets keep their
//! identity. Older designs have no per-edge body and keep using the feature's body or implicit
//! selection. A cached surface sheet records the bend ends mitered against another sheet.
//! The last release warns about the newer format, opens what it can and keeps the rest.
