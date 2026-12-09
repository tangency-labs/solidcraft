//! A rectangular sketch pattern can keep `row` and `row2` in its `kind`: how its first and
//! second directions are set when not by count and spacing (#23878). Each has the `distance`
//! type (`count_extent`, `spacing_extent`, `count_list`, as a solid Rectangular Pattern's
//! `distance1`), the `extent` expression, the `spacing_list` expressions, `copy_at_end`, and
//! `offsets`: where each slot stands along the direction when the gaps differ. The pattern's
//! `count` and `spacing` still hold what the direction came to.
//!
//! An older design is not rewritten: without `row` a direction is set by its count and spacing,
//! as before, and such a pattern saves as it always did. The last release opens a design that
//! has them with a warning about the newer format and keeps what it cannot read; it places the
//! copies by the saved count and spacing, so those of a spacing list or with a copy at the end
//! stand evenly spaced there.
