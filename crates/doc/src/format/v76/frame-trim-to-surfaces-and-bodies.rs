//! Trim/Extend (`FrameTrim`) can cope a member's end to a face or a body: its `to` list takes
//! `{type: "surface", surface: <face reference>}` (the end cut by the face's surface, extended)
//! and `{type: "body", body: <name>}` (the end coped to the whole body). Older designs have no
//! such targets. The last release warns about the newer format number and refuses the trim
//! feature it can't read, keeping the rest of the design. No step: nothing older is rewritten.
