//! Image relief maths: an image laid on a surface and raised from it, as a triangle mesh. The
//! application decides what the image asks (how far each point moves, how fine the triangles go);
//! this module does the geometry: where a point of a face lies in the image ([`image_map`]), the
//! patch of a mesh body the image lies on ([`patch`]), the triangle sides a border asks for
//! ([`border`]), whether a raised mesh folds ([`fold`]), its sides turned along its walls
//! ([`align`]), the points its shape does not need taken out ([`thin`]) and the shading a mesh body
//! keeps ([`shading`]).

pub mod align;
pub mod border;
pub mod fold;
pub mod image_map;
pub mod patch;
pub mod shading;
pub mod thin;

/// A triangle's corners in each of its three turns: `(a, b, c)`, `(b, c, a)`, `(c, a, b)`. Its
/// sides, each with the corner across it, run from the first of each to the second.
fn turns([a, b, c]: [u32; 3]) -> [(u32, u32, u32); 3] {
    [(a, b, c), (b, c, a), (c, a, b)]
}
