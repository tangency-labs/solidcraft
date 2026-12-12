//! Save the stretch of its joint a weld runs along: `stretch`, the start and end as fractions of
//! the joint's run between its two parts, set when another part stands on the joint and cuts it.
//! A weld on a whole joint saves no `stretch`, and older designs have none: their welds run the
//! whole joint, as before. The last release warns about the newer format and preserves the weld
//! data it cannot read when saving.
