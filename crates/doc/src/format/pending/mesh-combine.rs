//! Combine Meshes (`mesh.combine`): a feature of type `mesh_combine` with the `target` mesh, the
//! `tools`, the `operation` (`join`, `cut` or `intersect`), `keep_tools` where they stay and
//! `allow_long` where the user let it take as long as it needs. The result is worked out on each
//! rebuild, so no triangles are saved with it.
//!
//! Designs from before have no such feature and open unchanged. The last release warns about the
//! newer format, shows the meshes apart and keeps the feature when it saves.
