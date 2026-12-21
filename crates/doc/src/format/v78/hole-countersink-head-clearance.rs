//! A `countersink` hole can save an optional `head_clearance` length: a cylindrical access pocket
//! of the countersink's diameter above the cone, from the entry face down to the cone's rim.
//! Older designs have no `head_clearance`: their countersinks keep starting at the entry face and
//! nothing in them is rewritten. The last release opens a design that has this with a warning
//! about the newer format, builds the countersink without head clearance, and puts
//! `head_clearance` back in the file when saving.
