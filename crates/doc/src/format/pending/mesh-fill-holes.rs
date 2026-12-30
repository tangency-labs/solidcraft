//! A Fill Holes feature (`mesh_fill_holes`): the mesh body it copies, a point near the middle of each
//! hole to close or none for every flat hole, how far a rim may be from flat and how many edges it
//! may have. The triangles are worked out again each time the design is built. Older designs have
//! none and open unchanged. The last release warns about the newer format, opens what it can read
//! and keeps this feature as it is saved.
