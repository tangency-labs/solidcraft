//! A render setup's stage panel may save `shadow_only: true` (#33454): seen by the camera, the panel
//! shows only the shadows that fall on it, so the background shows through it. It is left out when
//! false. Older designs need no transformation: a panel without it is drawn as before, so its
//! pictures are unchanged. The last release does not know the field: it warns about the newer
//! format and keeps the render settings it cannot read when saving.
