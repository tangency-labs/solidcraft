//! A loft can keep each section circle's start point where it was drawn from (Keep circle start
//! points): a `loft` feature's `keep_circle_starts: true`, saved only when it is on. Off, as every
//! loft saved before it: a section loop that is one full circle, after a full circle on a
//! parallel section, starts at the angle the circle before starts at, so where a circle was drawn
//! from does not twist the walls. On, each circle keeps its own start, so a ruled loft between
//! circles drawn a quarter turn apart is a hyperboloid of one sheet. Older designs need no
//! transformation: without the field the loft is built as it always was. The last release warns
//! about the newer format, opens what it can read, builds the loft with the circles lined up, and
//! keeps the field it cannot read when saving.
