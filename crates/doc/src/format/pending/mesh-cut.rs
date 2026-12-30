//! A Cut Mesh feature (`mesh_cut`): the mesh body it cuts, the plane, whether the plane is flipped,
//! the sides kept and whether the cut is capped. The triangles are worked out again each time the
//! design is built. Older designs have none and open unchanged. The last release warns about the
//! newer format, opens what it can read and keeps this feature as it is saved.
