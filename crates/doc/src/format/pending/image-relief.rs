//! A design saves `image_relief` features (Image Relief, #26741): the body, the face pick, the
//! image's record (`format`, `pixels`, and `hash`, FNV-1a 64 of its bytes in hex), the width,
//! angle, height and resolution expressions, and `mapping` (`project`; omitted for `wrap`),
//! `engrave`, `invert` and `tile` (omitted when off). `base` and `blur` (lengths), `black`, `white`
//! and `threshold` (percent) are omitted when they change nothing. The image is a PNG or a JPEG. A design container keeps the image's bytes in a part
//! of their own, named by the feature's `image_blob`, as a canvas's are. `mode` is `spline`
//! where the face is raised as a smooth spline and the solid itself is changed (omitted for a mesh,
//! as every relief was before the choice). As a mesh, on a solid the feature adds
//! a mesh body, "<body> Relief"; on a mesh body (a relief's own among them) it changes that body.
//! There `facing` is the way the image faced when its centre was picked, a unit vector, along which the
//! centre is found again when the body changes (omitted on a solid). `along` (omitted when none) is
//! the sketch line the image is placed by: the `sketch`'s id and the `line`'s in it. An older design has no
//! such feature and opens unchanged. The last release opens a design with one with a warning
//! about the newer format, keeps the feature it cannot read as it was saved, and builds the rest.
