//! A sketch offset saves the ids of the arcs its distance used up (`left_out`), so that only they
//! can stop it from following its outline once they have room for a copy again. Older designs have
//! none: an arc between two of their offset's lines was drawn after the offset. The last release
//! opens a newer design with a warning and keeps the field it can't read.
