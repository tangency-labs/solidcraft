//! A design can save tolerance studies (#36587): `tolerance_studies`, each `{id, name, variables,
//! closing_dimensions}`. A variable has a `name`, its allowed deviations `lower` and `upper` (mm, with
//! their signs) and where its `nominal` value comes from: `{value: mm}`, `{parameter: name}` or
//! `{drawing_dimension: {drawing, dimension, member?}}`. A closing dimension has a `name`, an
//! `equation` (`{kind: linear, terms: [{variable, coefficient}]}`, naming variables of the same study)
//! and perhaps a `requirement` (`{min?, max?}`, mm). A linked nominal value is not saved: it is read
//! from its source each time. Older designs have no studies, so nothing is rewritten. The last release
//! does not know the key: it opens a design that has it with a warning about the newer format, and
//! keeps the studies when it saves. There a parameter that a study reads can be renamed or deleted
//! without the study following; this version then names the row whose source is lost.
