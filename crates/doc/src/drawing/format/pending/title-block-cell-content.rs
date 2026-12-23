//! What is typed over a title block's cell may have styles and fields (#19010): `title_block_content` at
//! the top of the drawing, a list of `{"sheet": id, "cell": name, "content": …}`, where the content is a
//! note's: its parts, or paragraphs of styled runs (`{"runs": [{"content": part, "style"?: {…}}], "align"?,
//! "list"?, "indent"?, "line_spacing"?}`). Plain text typed over a cell still saves in its sheet's
//! `title_block_overrides`, the same as before, so an older drawing gets nothing new and needs no step.
//! The last release doesn't know the field: it warns about the newer format, opens every sheet, shows the
//! block's own value in such a cell, and writes the content back when it saves. Text it types over the
//! cell wins when this version reads the drawing again.
