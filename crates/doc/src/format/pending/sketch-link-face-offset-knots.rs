//! An offset-curve sketch link (`{"type": "face_offset", ...}`, #22414) can save
//! `"meets_knots": true`: the lines along the face that the offset is measured by meet the face's
//! knot lines also from a rounding off one (#37096). New offset curves save it, each for itself. A
//! curve without it was made up to 0.75.0 and is made as that release makes it, also when it is
//! edited, and refused where it refuses it: the sketch then keeps the curve's last shape. Nothing is
//! rewritten. The last release does not read `meets_knots` and makes the curve its own way.
