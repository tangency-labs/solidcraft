//! Scene files other 3D programs work in, read into and written from one plain [`Scene`]:
//! meshes, shape keys, materials, textures, nodes and layers. FBX (`.fbx`) 7.x is read, binary and
//! text, and written binary.
//!
//! The reader works from public descriptions of the format and from what the files themselves say
//! of their layout; no other program's code is used. Files are untrusted: sizes, counts and
//! nesting are capped ([`limits`]) and anything wrong is an error or a note, never a panic.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod fbx;
pub mod frame;
pub mod scene;

pub use scene::{Channel, ColorLayer, Layer, Map, Material, Mesh, Node, Pick, Scene, ShapeKey, Texture, UvLayer, inside};

/// What a file may hold.
pub mod limits {
    /// Most bytes a compressed file or part expands to.
    pub const MAX_BYTES: usize = 1 << 30;
    /// Most points, over all meshes.
    pub const MAX_POINTS: usize = 20_000_000;
    /// Most face corners, over all meshes.
    pub const MAX_CORNERS: usize = 80_000_000;
    /// Most corners the texture coordinates and colours have a value at, over all meshes and layers.
    pub const MAX_LAYER_CORNERS: usize = 2 * MAX_CORNERS;
    /// Most points the shape keys say something of, over all meshes: about what a file of
    /// [`MAX_BYTES`] holds.
    pub const MAX_KEY_POINTS: usize = 90_000_000;
    /// Most objects, materials or layers.
    pub const MAX_NODES: usize = 100_000;
    /// Deepest nesting of objects.
    pub const MAX_DEPTH: usize = 512;
}

/// Why a file can't be read or written, in words for its user.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Limit(String),
    #[error("not supported yet: {0}")]
    Unsupported(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Reads a file beside the one being read that it names, by a path relative to it. The caller
/// keeps this within the folders and the size it allows.
pub type Loader<'a> = &'a mut dyn FnMut(&str) -> std::result::Result<Vec<u8>, String>;

#[cfg(test)]
mod tests;
