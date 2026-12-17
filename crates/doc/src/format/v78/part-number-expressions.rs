//! A design's and a component's properties can carry `part_number_expression` (#26038): a words
//! expression, as a sketch text's (`'STRIP-' + number(k, 0)`), that the `part_number` beside it
//! follows. It is saved only when set, and `part_number` holds what it last came to. An older
//! design has none, and its part numbers stay as typed. The last release opens a design that has
//! it with a warning about the newer format, reads each part number as saved without following
//! later parameter changes, and keeps the key, which it doesn't read, when it saves.
