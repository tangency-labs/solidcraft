//! Partial copies and recovery snapshots save omitted plugin filenames, reasons and original
//! source paths, so work can be recovered without overwriting unread original data.
//! Older designs have no saved omission evidence. The last release warns about the newer format,
//! opens what it understands and keeps unknown fields (crate::newer_file).
