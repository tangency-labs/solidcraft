//! A Patch of 3D sketch loops saves the curves each of its faces is named after (`facets`), those the
//! loop had when it was picked, so faces stitched together are told apart by their own curves and not
//! by a number (#45098). Older designs have none: their faces are all `face:0`, as before, also once
//! the patch is edited. The last release warns about the newer format number, names the faces
//! `face:0`, and keeps the field when it saves.
