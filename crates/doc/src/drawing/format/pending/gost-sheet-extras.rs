//! Saves `gost_2_104` on a drawing border profile and `middle` on cell fit rules (GOST 2.104's
//! additional columns on the left and format under the frame, and vertically centred wrapped
//! title-block values). Older drawings lack both and read as before: no additional columns or
//! format label, and wrapped values run down from the top. The last release warns about the newer
//! drawing format, opens what it can read, and keeps the rest.
