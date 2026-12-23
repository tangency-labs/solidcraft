//! Plain text typed over a title block's cell may break its lines inside Japanese and Chinese text, which
//! has no spaces between words (#19010): `title_block_breaks` at the top of the drawing, a list of
//! `{"sheet": id, "cell": name, "text": the text it is for}`, only for cells whose text has such characters.
//! The text itself still saves in its sheet's `title_block_overrides`. Older drawings have no list: their
//! cells break at spaces only, as they did, and print the same until their text is edited, so nothing in them
//! is rewritten. The last release doesn't know the field: it warns about the newer format, opens every sheet,
//! shows the text broken at spaces, and writes the list back when it saves. Text it types over the cell isn't
//! the text the list names, so that breaks at spaces here too.
