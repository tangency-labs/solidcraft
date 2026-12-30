//! A `rib` feature's `unmet_components`, saved only on a rib or web that Paste New copied: the ids
//! of the components whose bodies its walls neither rest on nor end at, the original's among them
//! (#45002). Older designs need no transformation: without the field a rib meets every body, as
//! before. The last release warns about the newer format, opens what it can read and keeps the
//! field when saving, but builds the copied rib against every body.
