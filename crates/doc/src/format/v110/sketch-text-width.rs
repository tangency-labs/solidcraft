//! A sketch text can be laid out in a box: its style's `width` (mm) breaks the lines between words
//! and `align` sets them inside it. An expression behind it is saved as the text's `exprs.width`,
//! and a sketch group keeps the width of a text it carries (`width`, in units of the group's
//! length). Each is left out for a text without a box, as every older text is, so older designs
//! need no rewrite. The last release opens a design that carries it with a warning, keeps what it
//! can't read, and draws such a text on the lines it was typed in.
