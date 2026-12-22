//! A sketch text link can carry `color`, an RGB triplet (0–255) defining that text's
//! sketch colour. The property is omitted when the text uses the current theme colour.
//! Older designs have no `color` property, and their text continues to use the theme
//! colour. The last release opens a design that has it with a warning about the newer
//! format and keeps the key, which it doesn't read, when it saves.
