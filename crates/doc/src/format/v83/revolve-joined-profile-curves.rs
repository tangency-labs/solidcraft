//! A solid Revolve can turn the pieces of one spline or ellipse in its profile as one face named
//! by that curve (#27291): a `revolve` feature's `join_profile_curves`, saved only when true,
//! which new Revolves are (a fit spline through 96 points made 95 faces, each ring between two of
//! them an edge; it now makes one). Older designs need no transformation: without the field a face
//! is made per span, as before, so their faces and the names features after them stored are
//! unchanged. The last release warns about the newer format, opens what it can read, makes a face
//! per span, and keeps the field it cannot read when saving.
