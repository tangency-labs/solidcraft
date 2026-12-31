//! Reduce Mesh saves `replace_source` when the reduced mesh takes the source body's place, and
//! Convert Mesh saves `keep_mesh` when the mesh stays beside the solid. Older designs have neither
//! and build as before: a reduced copy beside the source, and a solid in the mesh's place. The last
//! release warns about the newer format, opens what it can read and keeps the unknown fields on save.
