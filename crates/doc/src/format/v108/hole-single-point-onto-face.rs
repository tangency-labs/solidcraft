//! A Single hole at a sketch point that lies off the face it was placed on, such as a point of a
//! sketch on another plane or a projected circle centre, saves `onto_face` in its `points`
//! (#34771). Its `position` is then a pick on that face: the point moves along the hole's
//! `direction` onto the face's plane, and both the point and the face are followed. A Single hole
//! saved before has no `onto_face` and is drilled at its point as before. The last release opens a
//! design saved by this build with a warning about its newer format number, ignores `onto_face`,
//! and drills such a hole from the point along its direction into the first face ahead of it.
