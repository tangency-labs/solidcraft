//! Legacy sheet panel face references retain their saved plane, axes and pick. On opening,
//! a unique history-verified exact planar face may now recover the attachment; missing,
//! ambiguous or geometrically mismatched attachments remain lost. No JSON rewrite is needed.
//! Older designs without such references are unchanged. The last release warns about the
//! newer format, opens what it understands and preserves data it cannot read when saving.
