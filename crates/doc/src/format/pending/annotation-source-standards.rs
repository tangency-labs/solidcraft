//! An annotation plane made from a STEP file's PMI saves `source_standards`: the dimensioning
//! standards the file names for it, as text, or an empty list when it names none. Older designs
//! have planes without it, which say nothing of where they came from. The last release opens a
//! design that has it with a newer-format warning, leaves the design's annotations out and keeps
//! them in the file (`crate::newer_file`).
