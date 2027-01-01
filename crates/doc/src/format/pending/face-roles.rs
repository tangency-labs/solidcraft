//! A design may save what faces are for (`face_roles`, #36625): each entry has its component, its
//! faces, the function (such as `support` or `bearing_seat`), and what was chosen for it: the face it
//! works with, the load, the fit with where it comes from, a tolerance budget and the annotations
//! accepted from it. It is saved only when there is one, so a design without functions saves as
//! before. The last release opens a design that has some with a warning about the newer format
//! number, leaves the section out and keeps it when saving. Suggestions are never saved.
