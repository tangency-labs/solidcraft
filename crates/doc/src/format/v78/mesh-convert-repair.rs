//! Convert Mesh saves `repair: true` when its Repair mesh first option is on: the feature repairs
//! the mesh body (holes filled over their own corners, doubled, flipped and stray facets put
//! right, edges of more than two triangles left with two) before it rebuilds it as a solid. The
//! field is left out when the option is off, so designs from before this change, which have no
//! such field, convert their meshes as they are, as before. The last release asks for an update
//! instead of meeting `repair`: it warns that a newer SolidCraft saved the design, opens what it
//! can read and keeps the rest, and converts the mesh unrepaired. A mesh that needs the repair is
//! refused there, as it was, never converted to a wrong solid.
