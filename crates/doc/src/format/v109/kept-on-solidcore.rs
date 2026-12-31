//! A design that the kernel designs run on can't build as it was saved, and that runs on solidcore
//! for that, records it in a top-level `kept_on_solidcore` field: `kernel` (the kernel's name),
//! `kernel_version` and `app_version` (which versions tried it), `steps` (the feature of each step it
//! can't build) and `bodies` (each body it gives another shape: its `feature` and `name`). One that
//! can't be read is taken as left out. The same versions open the design on solidcore at once; others try the kernel again. Every other design
//! leaves the field out and keeps its bytes. Older designs need no transformation: without the field
//! the kernel is tried. The last release warns about the newer format, opens what it can read, and
//! keeps the field it cannot read when saving.
