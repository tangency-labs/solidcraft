//! A weld's type may be saved as `interface`: a weld over the whole area where two parts lie against
//! each other (friction, flash, diffusion, explosion welding), its `area` picks naming a face of each
//! part, with no size. Older designs never have it. The last release does not know the type: it warns
//! about the newer format and preserves the weld data it cannot read when saving.
