//! A link that keeps its design's components saves `tree.folders`: the folders the linked
//! design keeps its placements in, each with the browser group kept for it here (#43918).
//! An older design has no record: its next Update Links reads the source again and makes the
//! folders. No step is needed. The last release warns about the newer format, opens what it
//! can read and keeps the rest.
