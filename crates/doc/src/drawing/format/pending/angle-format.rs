//! A drawing and its individual angular dimensions may save `"angle_format"`: `"decimal"` (decimal
//! degrees with `°`, the default, omitted on the drawing when default) or `"taper"` (diametral
//! taper ratio such as `1:50` or `1:10`). `drawing.set`, `drawing.dimension.add` and
//! `drawing.dimension.edit` set it. Older drawings have neither key and read as decimal degrees, so
//! nothing in them is rewritten. The last release does not know the key: it opens a drawing that
//! has it with a warning about the newer format and keeps the saved record through a save;
//! drawing-wide `angle_format` falls back to decimal degrees, while individual dimensions with an
//! explicit `angle_format` override are retained unread by the older decoder.
