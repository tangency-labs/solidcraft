//! A fixed point's `sketch` (`weld-sketch-points`) gains `placed`: true where its part stands in a further place of its
//! component, so that the sketch, drawn in the first place, has the point on that part's own first place. Left out where
//! false. Designs without it have such points untied: they stay where they were put. The last release warns about the newer
//! format and preserves the weld data it cannot read when saving.
