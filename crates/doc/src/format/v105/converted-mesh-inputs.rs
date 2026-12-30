//! Convert Mesh saves `named_by_inputs`: the faces of a mesh made by Reduce Mesh, or repaired first,
//! are named with a digest of what they were made from too (`F7:mesh:<digest>:from:<inputs>:face:<k>`),
//! and the saved model keeps `mesh_inputs` with a reduced mesh. A build that reduces the same mesh to
//! other triangles then tells its own change from an edit, and finds the picked faces, edges and
//! points again (#37134). Older designs have no such field, keep the names they have and need no
//! step. The last release warns about the newer format number, opens the design and asks for picks
//! saved with the new names to be made again.
