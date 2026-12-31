//! Surface-sheet caches retain the unfold's fixed point in the flat's frame, so coplanar
//! panels do not compete for the hold. Older caches have no held point and keep their maker's
//! anchors until an affected unfold is rebuilt. The last release warns about the newer format
//! and preserves what it cannot read when saving.
