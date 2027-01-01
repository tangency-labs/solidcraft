//! A loft section that is a sketch point (`point`) saves `tip` when it is `tangent`: the loft
//! closes there in a dome, its walls leaving the profile square to its sketch plane and reaching
//! the point tangent to the plane through it parallel to the profile's. Without `tip` it is
//! `pointed`, the apex a loft to a point has always had, so older designs read and loft
//! unchanged; no migration.
//! The last release warns that a design with a tangent tip comes from a newer format and asks
//! for an update. It does not know `tip`, so it lofts that section to a point (a pyramid's
//! apex) instead of a dome.
