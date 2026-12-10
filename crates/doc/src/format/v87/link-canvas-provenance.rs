//! A component link saves `canvases` on its design link: the canvases and decals the link brought
//! into the component, as the image's id in the linked design and its id here, so Update Links takes
//! away the ones the linked design no longer has and leaves every other canvas of the component
//! alone (#29582). Older designs need no transformation: without the field a link records no images,
//! so Update Links leaves every canvas of its component as it is, as it always did. The last release
//! opens such a design with a notice that it comes from a newer format and asks for an update; it
//! cannot read `canvases`, which it keeps when it saves the design.
