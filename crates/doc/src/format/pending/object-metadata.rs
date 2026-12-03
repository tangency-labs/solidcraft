//! A design saves typed object metadata (`metadata` on occurrences and features, sketches and
//! construction datums, and `body_metadata` by body name on the design; #23211). Older designs
//! have none, so each object starts with an empty metadata map and existing `document.metadata`
//! and `component.metadata` stay as they are. The last release warns about the newer format
//! number, opens what it can read and keeps the rest.
