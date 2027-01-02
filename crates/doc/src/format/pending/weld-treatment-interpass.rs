//! Save a weld's interpass temperature in `treatment.interpass` (one plain line of at most 64 UTF-8
//! bytes), separately from `treatment.preheat`, omitted when unset. Older designs have no `interpass`
//! and need no step: existing `preheat` values (including combined strings written by earlier
//! procedures) open and save unchanged, and designs that do not set `interpass` save the same bytes.
//! The last release (v0.80.0) does not know `interpass`: it opens a design that sets it with the
//! newer-file warning, hides the weld list, and writes it back when saving unless welds are added
//! there (which replace it, and it says so). Their places in the Browser's groups and order are not
//! written back. A design whose welding procedures hold `preheat` and `interpass` longer than the
//! earlier combined 64-byte limit can also have its procedures list set aside on opening in v0.80.0
//! with the same warning.
