//! A sphere's curved face saves as `F<feature>:side`, even after a boolean trims it.
//! Standalone spheres still answer to their old numbered names. The `F<feature>:sphere`
//! synonym identifies the sphere in a cached model. For a face trimmed by a boolean,
//! an older design's saved point identifies the face, edge, or vertex it picked.
//! The last release warns about the newer format and preserves names it cannot resolve.
