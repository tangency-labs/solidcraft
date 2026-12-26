//! A tangent construction plane can be placed by a point (#26900): a `tangent` plane's `point`,
//! a reference to a construction point, sketch point or vertex, saved only when one is given. The
//! plane then touches where that point is, on the picked face or a face joined smoothly to it,
//! and follows the point when it moves. Older designs need no transformation: without the field
//! the plane touches at its saved `at`, as it always did. The last release warns about the newer
//! format, opens what it can read, places the plane at its saved `at` (where the face was picked,
//! not where the point is), and keeps the field it cannot read when saving.
