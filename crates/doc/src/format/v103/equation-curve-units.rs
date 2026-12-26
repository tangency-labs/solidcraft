//! An equation curve copied or inserted from a design in another unit saves `units`, the length
//! unit its plain numbers were typed in, so that it keeps its size. A curve without it, as every
//! older design's, reads them in the design's unit. The last release opens a design that has it
//! with a newer-format warning (`crate::newer_file`).
