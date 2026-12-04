//! A sketch constraint or dimension may be suppressed (`suppressed`, #26053): it stays in the
//! design with its id, kind, entities, value, parameter and text place, but every solve leaves
//! it out, as if it were deleted, and it is drawn greyed. The field is saved only when true, so
//! an absent field means false: older designs load as they were and save byte for byte the same.
//! The last release warns about the newer format number and opens the design. It reads a
//! suppressed constraint as driving, since it ignores the unknown field, and the newer-file
//! handling puts the field back when the design is saved again. A suppressed constraint that
//! conflicts with the others therefore makes its sketch fail to solve in the last release, until
//! the design is opened in a newer build.
//!
//! A driven dimension cannot be suppressed (it constrains nothing). A hand-edited file that
//! marks one both driven and suppressed opens with `suppressed` cleared: the dimension is driven
//! only and measured again, and it saves without the field.
