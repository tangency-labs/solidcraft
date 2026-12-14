//! A construction point can be an extremum (#32752): a `ConstructionPoint` whose `def` is
//! `{type: extremum, of, measure, then}`. `of` lists a body (the new `{type: body, body}`
//! reference, a body by name) or faces and edges of one; `measure` is the first criterion, one of
//! `{type: along, dir, end, sense}` (a linear extremum), `{type: from_axis, axis, end}`
//! (cylindrical), `{type: from_point, centre, end}` (spherical) or `{type: nearest, to}`
//! (proximity), `end` being `"max"` or `"min"`; `then` lists up to three further directions
//! `{dir, end, sense}` that narrow a tie to one point. `sense` keeps which way a body edge's or
//! face's direction pointed when it was picked. Older designs need no transformation: none of
//! them holds these. The last release warns about the newer format number; it can't read the
//! new point definition, so it keeps what it can't read and the point fails there.
