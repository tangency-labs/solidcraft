//! FBX 7.x files, binary and text.
//!
//! Written from the public descriptions of the format (the FBX SDK's published help on its
//! properties and the node transform, and the binary layout published at
//! <https://code.blender.org/2013/08/fbx-binary-file-format-specification/>); the constants at a
//! binary file's end are those of the `fbxcel` crate (MIT OR Apache-2.0), see ATTRIBUTION.md.

mod ascii;
mod material;
mod preset;
mod read;
mod tree;
mod write;

pub use preset::{Options, Target};
pub use read::read;
pub use write::write;

/// Largest FBX file read.
const MAX_FBX_BYTES: usize = 1 << 30;

#[cfg(test)]
mod tests;
