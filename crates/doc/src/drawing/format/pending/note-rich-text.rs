//! A note's content may be styled (#27221): `content` is then a list of paragraphs, each
//! `{"runs": [{"content": part, "style"?: {...}}], "align"?, "list"?, "indent"?, "line_spacing"?}`,
//! where a part is a text or a field as before and a style sets only what differs from plain:
//! `bold`, `italic`, `underline`, `strike`, `baseline` (`super` or `sub`), `colour` (`#rrggbb`) and
//! `size_mm`. A note with no style still saves `content` as its list of parts, the same as before.
//! An older drawing gets nothing new and needs no step. The last release reads `content` as parts only: it warns about the newer format number,
//! opens what it can read and keeps the rest, a styled note among it, unchanged through a save.
