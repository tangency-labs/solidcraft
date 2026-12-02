//! Save what a component's mass values say beyond the numbers: `physical_note` on the component,
//! with `addition` (mass values that add to those worked out from its bodies instead of replacing
//! them: mode `add`), `source` (`catalogue`, `weighed` or `computed`) and `reference` (free text,
//! at most 200 characters). Older designs have none: their `physical_override` replaces, from no
//! recorded source, as it always did; a component without a note saves none. `source` is a closed
//! set, as `collision_shapes` are: a release that reads a word it does not know cannot read that
//! note. Robot exports take an addition from the note (its mass on top of the bodies', by the
//! parallel-axis rule) and a replacement from `physical_override`. The last release warns about
//! the newer format and preserves the note it cannot read when saving.
