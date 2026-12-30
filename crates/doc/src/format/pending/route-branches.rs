//! A saved cable route can branch from an anchor of another saved route (#32650): `from:
//! {route, anchor}` on the route (omitted when `None`), naming the parent route's id and the
//! anchor index on it where the branch starts. The branch's own `anchors` then list the anchors
//! after the split, and its start anchor follows the parent's anchor whenever the parent or
//! assembly moves. Older designs have no `from` field and behave as before; nothing is rewritten.
//! The last release warns about the newer format number, opens what it can read and keeps what it
//! cannot read (`crates/doc/src/newer_file.rs`).
