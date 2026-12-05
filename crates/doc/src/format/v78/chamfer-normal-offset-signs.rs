//! A stored constant-offset chamfer keeps the sign of each normal offset in its reference
//! wedge. Older designs already have the positive offsets their chamfers used and need no
//! migration. The last release warns about the newer design and preserves unread data on save.
