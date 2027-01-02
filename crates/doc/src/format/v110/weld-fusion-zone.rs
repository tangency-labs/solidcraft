//! Save the melted zone of a fusion spot or seam weld: `fusion_depth`, the fraction of the last sheet it
//! reaches into (over 0, at most 1), and `fusion_shape`, `straight` or `tapered`. A weld with neither, and
//! every older design, reaches half into that sheet in its process's own shape, as before. The last
//! release warns about the newer format and preserves the weld data it cannot read when saving.
