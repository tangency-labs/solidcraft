//! Keep a route's rounded-edge support on the saved route (#3719): `cable_routes`'s entries
//! gain `support`, `{occurrence, component, point, along, normal, radius, sources}` — the
//! rounded guide `route.create` was given, in the occurrence's own frame, with the linked
//! sources it was made against. Solving, `route.accept` and the Cable body lean the cable on
//! it where that keeps it out of the material, and leave it free where the parts have moved
//! so far that the corner no longer binds. Older designs have none: their routes solve free
//! of supports, and nothing changes for them. The last release opens a design carrying the
//! field with a warning about the newer format and keeps the field it cannot read when
//! saving (`crates/doc/src/newer_file.rs`).
