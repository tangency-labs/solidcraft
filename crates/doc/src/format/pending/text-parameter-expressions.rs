//! A text parameter can be built from an expression (#26038): `text_params[].expression`, a words
//! expression such as `'STRIP-' + number(k, 0)`, saved only when the text is built from one; its
//! `text` is what the expression last came to. A design's or a component's properties can carry
//! `part_number_expression` the same way, and their `part_number` is what it last came to. An older
//! design has neither, and its texts and part numbers stay as typed. The last release opens a
//! design that has them with a warning about the newer format and reads each text and part number
//! as saved, without following later parameter changes; it keeps `part_number_expression`, a
//! property it doesn't read, and drops a text parameter's `expression` when it saves.
