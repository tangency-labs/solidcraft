//! Save a weld's intermittent lengths on its own other side: `spans` in `other_side`, that side's
//! count, length and pitch, or `null` where it is continuous beside an intermittent arrow side. A
//! side laid as the arrow side saves none, and older designs have none: their other side keeps the
//! arrow side's lengths, as before. The last release warns about the newer format and preserves the
//! weld data it cannot read when saving.
