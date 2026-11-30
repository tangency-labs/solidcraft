//! Trim/Extend (`FrameTrim`) can trim or extend a member to a point or a straight line: its `to`
//! list takes `{type: "point", point: <reference>}` and `{type: "line", line: <reference>}`, each
//! reference saved as a construction reference is (a vertex, a sketch point or line, a model edge,
//! a construction point or axis…). Older designs have no such targets. The last release warns
//! about the newer format number and refuses the trim feature it can't read, keeping the rest of
//! the design. No step: nothing older is rewritten.
