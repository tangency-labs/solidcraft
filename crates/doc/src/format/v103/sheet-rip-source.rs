//! A rip of a converted sheet, in the sheet a design's saved results hold, keeps the edge of the
//! converted body it parts and that edge's two faces (`source`), which its walls are named from.
//! The last release kept them beside the joints, by each joint's place (`converted_rips`). They are
//! results, never part of a feature: a design saved without them has its sheets built again as it
//! opens (see `sheet-rips-keep-their-edge-34192` in `eval::fingerprint`), and is asked nothing. The
//! last release warns about the newer format number, opens the design and builds its sheets again.
