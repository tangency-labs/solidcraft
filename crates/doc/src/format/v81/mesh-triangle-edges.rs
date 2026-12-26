//! A design saves the mesh bodies drawn with their triangles' sides as faint lines
//! (`triangle_edge_bodies`, by body name), set with `body.triangle_edges`: a mesh being inspected
//! shows its triangles while the other bodies keep their look. Older designs list none, so every
//! mesh body draws only its outlines, as before. The last release opens a design that has it
//! with a warning about the newer format and draws those meshes without their triangle lines; it
//! keeps the list it cannot read and saves it back unchanged.
