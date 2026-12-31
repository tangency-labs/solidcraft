//! A title block cell's value, a cell's label and a table column can sit at the side the drawing's words
//! start or end on (#22084), a left or a right by the drawing's language, so words read from the right
//! in Arabic or Hebrew. New title blocks have their labels and word cells at the start, and new parts
//! lists and revision tables their word columns; numbers keep `"left"`, `"centre"` or `"right"`. Each
//! is saved as the side it is at in English, which is all the last release reads, and as `"start"` or
//! `"end"` in `paper_words` (`paper-text-messages.rs`). An older drawing has no start: its labels and
//! words read at the left, as they did, and no step rewrites them.
