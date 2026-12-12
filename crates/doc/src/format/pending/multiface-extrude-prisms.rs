//! Non-coplanar face Joins now save separate prism Extrudes followed by a Combine,
//! so all linked profiles read the input body before any prism is joined to it.
//! Older designs retain their recorded sequential Extrudes; there is no reliable
//! grouping information with which to rewrite separate historical commands.
//! The last release opens these designs with a newer-format warning and keeps
//! anything it cannot read, although these feature kinds are already supported.
