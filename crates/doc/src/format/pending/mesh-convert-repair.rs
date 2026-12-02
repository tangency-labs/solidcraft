//! Convert Mesh saves `repair: true` when its Repair mesh first option is on: the feature repairs
//! the mesh body (holes filled over their own corners, doubled, flipped and stray facets put
//! right, edges of more than two triangles left with two) before it rebuilds it as a solid. The
//! field is left out when the option is off, so designs from before this change, which have no
//! such field, convert their meshes as they are, as before. The last release opens a design that
//! has it with its notice that a newer SolidCraft saved it, ignores the field it does not know,
//! and converts the mesh unrepaired: a mesh that needs the repair is refused there, as it was.
