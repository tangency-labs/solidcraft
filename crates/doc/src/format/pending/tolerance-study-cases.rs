//! A saved tolerance study can list the states of the design it is checked in (#36587): `cases` in an
//! entry of `tolerance_studies`, each a `name` with a `configuration` (the id of a row of the
//! configuration table), a `pose` (as a drawing view saves one: `{joints: [{joint, values}]}` in
//! radians and mm, or `{study: {id, step}}`), or both. Older studies have none and are checked in the
//! design as it is, as before, so nothing is rewritten. The last release does not know tolerance
//! studies: it opens the design with a warning about the newer format, and keeps them when it saves.
