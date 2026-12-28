//! Save a surfacing weld whose bead rows only touch: `overlap` 0. Before, an overlap was over 0 or left
//! out (the rows lap half); older designs keep what they saved. The last release refuses a weld with an
//! overlap of 0, warns about the newer format and preserves the weld data it cannot read when saving.
