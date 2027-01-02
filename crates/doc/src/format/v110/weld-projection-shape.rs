//! Save the shape of a projection weld's projections where they are not round (W15): `projection` in a weld's settings,
//! {"shape": "long", "length", "angle"} or {"shape": "ring", "inner"}, mm and degrees; the size `d` is then the long
//! one's width or the ring's outer diameter. A weld with round ones saves none, and older designs have none: theirs stay
//! round. The last release warns about the newer format and preserves the weld data it cannot read when saving.
