//! A title block cell's value, a cell's label and a table column can sit at the side the drawing's words
//! start or end on (#22084): `"align": "start"` or `"end"`, a left or a right by the drawing's
//! language, so words read from the right in Arabic or Hebrew. A label saves `align` only when it
//! isn't `"left"`. New title blocks save their labels and word cells at the start, and new parts
//! lists and revision tables their word columns; numbers keep `"left"`, `"centre"` or `"right"`.
//! An older drawing has no start: its labels and words read at the left, as they did, and no step
//! rewrites them. The last release warns about the newer format number, opens what it can read and
//! keeps the rest.
