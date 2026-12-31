//! A tangent plane may save `through: true` beside its `point`: it passes through the point and
//! touches a cylinder elsewhere, and `other_tangent: true` takes the second of the two planes that
//! do (#36621). Older designs have neither and keep the plane they had. Nothing is rewritten. The
//! last release warns about the newer format number and reads the point as one to touch at, so it
//! reports the point off the face instead of placing the plane elsewhere; it keeps both fields.
