//! Save the offset of one open, smooth free-form sketch curve (a spline or a conic) as one compact
//! control point spline, kept with its source as a chain offset (`freeform_chain_offsets`, one
//! source), where it was saved as a linked offset (`freeform_offsets`): a fit point spline holding
//! one point for every subdivided span (65 points for a 4-span spline). Older designs keep their
//! linked offsets, which rebuild as before; nothing is rewritten. The last release warns about the
//! newer format number and opens the design: it rebuilds such an offset with its own chain offset
//! code (0.56 and later have it), so the offset still follows its source and its distance there.
