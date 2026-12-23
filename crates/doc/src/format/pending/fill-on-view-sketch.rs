//! A drawing's fill can be on a view's sketch: it saves `on_view`, and its region is in the
//! model's millimetres. An older drawing has none, and a fill on a sheet's own sketch is saved as
//! before. The last release warns about the newer format number, keeps such a fill aside unread and
//! opens the rest of the drawing.
