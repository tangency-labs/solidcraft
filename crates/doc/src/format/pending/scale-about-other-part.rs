//! A Scale about a corner, an edge, a face or a sketch point saves `placed: true` with it, as one about
//! a construction point does (#40625): the point is taken from where its own part is placed into the
//! scaled bodies' part, so the Scale is about the point shown when the two parts are placed apart,
//! and follows it. A Scale saved without the field, so every one the last release saved, reads the
//! point's coordinates in its own part as the bodies' own, as before: a design saved before keeps
//! its shape, and an edit that keeps the point and the bodies keeps that too. Older designs need no
//! step: the field missing says it. The last release opens a design with this change with a warning
//! about the newer format and keeps the field it cannot read when saving. It builds such a Scale as
//! before; where that is another place, it says so and keeps the body as it was saved.
