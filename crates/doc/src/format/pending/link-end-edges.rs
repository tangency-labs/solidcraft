//! A link of one face's section by the sketch plane (`Intersect`) saves `end_edges`: for each end
//! of its curves that lies on one model edge, the stable id of the link's point there, the edge's
//! name, and the end's rank among the ends on edges of that name. A tie made to such a point
//! follows its edge when the section is read again. A design without the field has no such
//! ends: its links are matched by their geometry, as before. The last release warns about the
//! newer format number, opens what it understands and keeps the field it did not read when the
//! design is saved.
