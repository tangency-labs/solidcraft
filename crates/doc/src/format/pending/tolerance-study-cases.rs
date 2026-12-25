//! A saved tolerance study can have cases (#36587): `cases` in an entry of `tolerance_studies`, in the
//! order the user gave them. A case is `{id, name, configuration?, pose?, changes?}` and saves only
//! what differs from its study:
//!
//! - `configuration`: the id of a row of the configuration table.
//! - `pose`: a position of the joints as a drawing view saves one, `{joints: [{joint, values}]}` in
//!   radians and mm, or `{study: {id, step}}` for a step of a motion study.
//! - `changes`: `[{variable: id, nominal?, limits?}]`, each at most once a variable, in the study's own
//!   form.
//!
//! Older studies have no cases, and the study itself is the base case, so nothing is rewritten. The
//! last release does not know tolerance studies: it opens the design with a warning about the newer
//! format, and keeps them when it saves.
