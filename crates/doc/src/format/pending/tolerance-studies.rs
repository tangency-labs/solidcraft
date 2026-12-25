//! A design can save tolerance studies (#36587): `tolerance_studies`, each `{id, name, variables,
//! measures}`, in the order the user gave them.
//!
//! - A variable is `{id, name, nominal, limits}`. `nominal` is `{expression: text}` (a length with its
//!   unit, a parameter or a formula) or `{drawing_dimension: {drawing, dimension, member?}}`. `limits`
//!   is `"exact"` or `{deviations: {lower, upper}}`, each a length with its unit and sign.
//! - A measure is `{id, name, equation, requirement?}`. `equation` is `{linear: [{variable: id,
//!   factor}]}`, `requirement` is `{lower?, upper?}`, each a length with its unit.
//! - Row ids are text and unique in their study. They never change, and equations name variables by them.
//!
//! What a nominal size came to is not saved: it is read from its source each time. No result is saved.
//! Older designs have no studies, so nothing is rewritten. The last release does not know the key: it
//! opens a design that has it with a warning about the newer format, and keeps the studies when it
//! saves. There a parameter that a study reads can be renamed or deleted without the study following;
//! this version then names the row whose source is lost. What is added later is an optional field or a
//! new kind, each with a note of its own, so a saved study never needs rewriting.
