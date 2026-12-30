//! A design can save connector ports and routing clips (#32651): `ports`, each `{id, name,
//! occurrence, component, sources, point, exit_dir, kind, ..}` with its optional seating depth,
//! pins and ratings, and `route_clips`, each `{id, name, occurrence, component, sources, point,
//! axis, kind, bore_id_mm, width_mm, ..}`, both in the part's own frame and both left out while
//! empty. A route anchor made on one saves `on` (`{"port": id}` or `{"clip": {"id", "reversed"}}`)
//! beside the part and point it had then, and follows the port or clip from there on. A
//! `route_clip` feature in the top assembly makes a clip's body. Older designs have none of these
//! and behave as before; nothing is rewritten. The last release warns about the newer format
//! number, opens what it can read (an anchor on a port or clip as the plain point it was made at)
//! and keeps what it cannot read (`crates/doc/src/newer_file.rs`).
