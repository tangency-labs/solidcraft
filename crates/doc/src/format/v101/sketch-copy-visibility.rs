//! A design saves the paths of hidden sketch copies in the optional top-level field
//! `hidden_sketch_copies`. Older designs have no exceptions. The last release warns and
//! uses the shared sketch eye, preserving the field even when it omits an empty visibility record.
