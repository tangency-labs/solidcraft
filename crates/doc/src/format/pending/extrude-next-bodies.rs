//! A solid extrude To Next can save `next_bodies` in its extent: the names of the only bodies that
//! end it (#24404). Older designs have none, so nothing in them is rewritten and any solid body
//! still ends their extrudes. The last release opens a design that has them with a warning about
//! the newer format, ends such an extrude at the first body of any name, and keeps the field when
//! the design is saved.
