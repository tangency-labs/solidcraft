//! A sketch saves Equal between a line and a circular arc as `equal_line_arc`, with
//! the line in `a` and the arc in `b`. Older designs have no such constraint. Existing
//! `equal` constraints keep their meaning. The last release opens the design with a
//! warning and preserves the sketch it cannot read.
