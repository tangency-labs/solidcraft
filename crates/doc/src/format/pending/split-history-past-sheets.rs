//! Split Body saves `history_past_sheets`: where a solid cuts across the cut of a surface body before it
//! in the same split, the pieces keep their face history (#45423). An older design has no such field, and
//! the faces of such pieces go on being named from geometry, as they were saved, so a feature that picks
//! one still finds it. The last release warns about the newer format number, opens what it can read and
//! keeps the rest: it ignores `history_past_sheets` and names the faces from geometry.
