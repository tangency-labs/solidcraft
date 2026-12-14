//! A dimension's text (`override_text`) may name a field of its sheet as `{source.key}` beside
//! `{value}` and `{qty}` (#32090): the drawing's, its sheet's, its component's or its newest
//! revision's, read as a note on that sheet reads it (`{sheet.number}`, `{drawing.number}`,
//! `{component.material}`), so the text follows them. Only a text that names one changes; an older
//! drawing's text can't name one (its braces were doubled when templates came in), so nothing in it
//! is rewritten. A drawing using a field name in a dimension's text needs this release or newer:
//! older releases refuse the drawing, saying to update. From this build on, a dimension whose text
//! names something only a newer build knows is set aside on its own, kept through a save, and the
//! rest of the drawing opens.
