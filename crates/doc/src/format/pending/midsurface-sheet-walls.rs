//! A feature that picks a sheet of a Midsurface saves `sheet_walls` (#39192): for each such pick its
//! face name, its point and the names of the two walls the sheet lies halfway between. The sheet's
//! own name is a number that an edit can give to another sheet, so with this the pick stays on the
//! sheet between its walls. A design saved before it has none, and its picks are found by number,
//! point and the Midsurface's own picks. Nothing is rewritten. The last release warns about the
//! newer format number, keeps the field it doesn't read, and finds the sheets by number and point.
