//! A design can save tolerance studies (#36587): `tolerance_studies`, each `{id, name, variables,
//! measures}`, in the order the user gave them. The two lists are the definition
//! `tolerance.study.evaluate` takes.
//!
//! - A variable is `{id, name?, nominal, limits}`. `nominal` is `{expression: length}` or
//!   `{drawing_dimension: {drawing, dimension, member?}}`. `limits` is `"exact"`, `{deviations: {lower,
//!   upper}}` or `{sizes: {lower, upper}}`.
//! - A measure is `{id, name?, equation, requirement?, reading?}`. `equation` is `{linear: [{variable:
//!   id, factor}], constant?}`, `requirement` is `{lower?, upper?, target?}`, `reading` is `diametral`
//!   or `radial`.
//! - A length is text: a value with its unit (`-0.3 mm`), a parameter or a formula. A number without a
//!   unit is in mm, whatever unit the design is in.
//! - Row ids are text, unique in their list. They never change, and equations name variables by them.
//!
//! What a length or a drawing dimension came to is not saved, and no result is. Older designs have no
//! studies, so nothing is rewritten. The last release does not know the key: it opens a design that has
//! it with a warning about the newer format, and keeps the studies when it saves. There a parameter that
//! a study reads can be renamed or deleted without the study following; this version then names the row
//! whose source is lost. What is added later is an optional field or a new kind, each with a note of its
//! own, so a saved study never needs rewriting.
