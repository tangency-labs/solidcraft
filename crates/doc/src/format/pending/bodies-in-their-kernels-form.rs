//! A body of an Import kept as B-rep records that another kernel than solidcore holds, as a linked
//! design's in a design that runs on such a kernel, is saved in that kernel's own words: `own_form`
//! (`kernel`, the kernel's `version`, and `text`) in place of `brep`. A design that runs on solidcore
//! gets none and keeps its bytes. Older designs need no transformation. Where the design does not run
//! on that kernel, the step names the body and says why it is left out, and its record stays in the
//! design. The last release warns about the newer format, can't build an Import with such a record,
//! opens the rest, and keeps that Import as it is when saving.
