//! A dimension on an annotation plane can save `size_form`, `envelope` or `independent`: whether its
//! size limits the form of its feature too, where it says so itself. Older designs have none, and
//! leave it to the standard as before. The last release opens a design that has it with a
//! newer-format warning and reads the dimension without it (`crate::newer_file`).
