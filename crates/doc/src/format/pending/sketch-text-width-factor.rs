//! A sketch text has a width factor: how wide its letters are against the font's own. The text's
//! link source saves it as `style.width_factor` (left out when 1), and `exprs.width_factor` when
//! it follows parameters. Older designs never have these fields and open with the font's own
//! widths, so no step is needed. The last release warns about the newer format number and opens
//! the design; it does not know the fields, so it sets the text at the font's own widths if it
//! lays the text out again.
