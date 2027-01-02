//! A revolve can save `length` and `length_at`: how far a point moves along its arc about the
//! axis, in place of the angle, which follows from the two on every rebuild (#8785). Older designs
//! have neither and turn by their angle as before. The last release warns about the newer format,
//! keeps both fields when saving, and turns by the saved angle, 360 degrees.
