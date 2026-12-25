//! A centre mark or a centre line on a flat pattern view can name round cut-outs of the flat
//! (#39212): a mark's `edge`, or a line's `a` and `b`, is `{"hole": {"at", "apart"?, "made"?}}`, the
//! hole a flat pattern dimension saves (`drawing::flat_ref`), on the body the view draws. A mark or a
//! line on a view of the model saves its edge or its points as before, and nothing is rewritten: an
//! older drawing has none on a flat pattern view and reads as it did. The last release can't read
//! them, so it warns about the newer format number, sets aside each such mark and line, keeps them
//! through a save, and opens the rest.
