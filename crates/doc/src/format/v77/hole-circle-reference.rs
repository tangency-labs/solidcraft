//! A Single hole's (or a cylinder's) reference can be a circle or arc edge (#18047): it saves
//! `circle: {"x": expr, "y": expr}`, the offset of the centre from the circle's centre on the face,
//! next to `edge` (a point on the circle) and a `distance` of "0" that is not used. Absent, the
//! reference is a straight edge, as in designs before this change, so no step is needed. The last
//! release refuses a design with this change (the newer format number).
