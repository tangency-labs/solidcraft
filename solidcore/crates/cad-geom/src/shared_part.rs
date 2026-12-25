//! Whether the part two bodies share is more than how exactly the bodies are known accounts for.
//!
//! A face lies where its body has it only to the body's tolerance. Two bodies that touch can
//! therefore share a thin layer along the contact, no thicker than what the two tolerances come
//! to together, the error `e`. The shared part tells the two cases apart, each connected piece of
//! it for itself:
//!
//! - A piece that lies between two parallel planes no more than `e` apart is such a layer. A line
//!   square to the planes leaves it within `e`, whichever point it goes through, so it is nowhere
//!   deeper than a touch may be: a touch, as far as the bodies are known.
//! - Where bodies that do not overlap share a part, each of its points lies within `e` of its
//!   surface: a point deeper than its tolerance in each of the two is in both for certain. The
//!   lines straight into a piece from its surface, `e` long, then fill it. They do not spread
//!   where the surface is flat or bulges outwards, and elsewhere by next to nothing, `e` being
//!   far smaller than the bodies: its volume `V` is at most `e A`, `A` being the area of its whole
//!   surface. More volume than that is a real overlap.
//!
//! What is neither is left open. Volume and surface alone never show a touch: a layer 0.00003 mm
//! thin over a square metre has so much surface that a cube of 1 mm beside it, or on it, hardly
//! changes how the two compare. The cube in a piece of its own is an overlap by its own surface;
//! one that hangs on the layer makes the piece wide in every direction.
//!
//! Nothing here reads a body: a caller measures the pieces and says how exactly the bodies are
//! known.

use cad_values::Vec3;

use crate::det;
use crate::values::Aabb3;
use crate::vec_geom::Vec3Geom as _;

/// One connected piece of the part two bodies share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SharedPiece {
    /// Its volume.
    pub volume: f64,
    /// The area of its whole surface.
    pub area: f64,
    /// How far apart two parallel planes are that hold it, the nearest found ([`narrowest`]).
    /// Infinite where none were looked for.
    pub width: f64,
}

/// What a part shared by two bodies says of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedPart {
    /// They touch at most, as far as they are known.
    Touch,
    /// They may overlap or only touch.
    Open,
    /// They overlap.
    Overlap,
}

/// What the shared part made up of `pieces` says of two bodies whose faces are known to `error`
/// together (see the module): an overlap where one piece shows one, a touch only where every
/// piece is one. `Open` without a piece, and for one with a number that is not known.
#[must_use]
pub fn shared_part(pieces: &[SharedPiece], error: f64) -> SharedPart {
    let of = |piece: &SharedPiece| {
        let most = error * piece.area;
        if !(piece.volume.is_finite() && most.is_finite() && piece.area > 0.0 && error >= 0.0) {
            SharedPart::Open
        } else if piece.volume > most {
            SharedPart::Overlap
        } else if piece.width <= error {
            SharedPart::Touch
        } else {
            SharedPart::Open
        }
    };
    if pieces.iter().any(|piece| of(piece) == SharedPart::Overlap) {
        SharedPart::Overlap
    } else if !pieces.is_empty() && pieces.iter().all(|piece| of(piece) == SharedPart::Touch) {
        SharedPart::Touch
    } else {
        SharedPart::Open
    }
}

/// Whether `pieces` are all of a part of the volume `volume`: theirs come to it, but for the
/// rounding of a volume added up from faces far larger than it.
#[must_use]
pub fn make_up(pieces: &[SharedPiece], volume: f64) -> bool {
    let sum: f64 = pieces.iter().map(|piece| piece.volume).sum();
    (sum - volume).abs() <= 1e-6 * volume.abs()
}

/// How far apart the nearest two of the box's opposite sides are: planes that hold all the box
/// does. Infinite for an empty box, or one with a number that is not known.
#[must_use]
pub fn narrowest(b: &Aabb3) -> f64 {
    let size = b.size();
    if b.is_empty() || !size.is_finite() {
        return f64::INFINITY;
    }
    size.x.min(size.y).min(size.z)
}

/// The turn (an axis, and an angle in radians, right-handed about it) that takes the direction
/// `n` onto z, so that the box of a body turned by it has two sides square to `n`. `None` for a
/// direction along z, whose sides the box has as it is, and for none at all.
#[must_use]
pub fn turn_onto_z(n: Vec3) -> Option<(Vec3, f64)> {
    let axis = n.cross(Vec3::Z);
    let sine = axis.len();
    (sine.is_finite() && sine > 1e-12 * n.len()).then(|| (axis, det::atan2(sine, n.z)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::affine::{apply_point, rotation};

    /// A box as a piece, held between its own nearest sides.
    fn of_box(x: f64, y: f64, z: f64) -> SharedPiece {
        SharedPiece {
            volume: x * y * z,
            area: 2.0 * (x * y + y * z + z * x),
            width: x.min(y).min(z),
        }
    }

    /// Faces of 10 by 10 mm known to 0.01 mm together. A layer up to 0.01 thick is a touch. One
    /// 0.015 thick has 1.5 mm³ and 200.6 mm², which make 2.006 at 0.01: open. One 0.03 thick has
    /// 3 mm³ and 201.2 mm², more than 2.012.
    #[test]
    fn a_layer_no_thicker_than_the_faces_are_known_is_a_touch() {
        for (thick, says) in [
            (0.0001, SharedPart::Touch),
            (0.01, SharedPart::Touch),
            (0.015, SharedPart::Open),
            (0.03, SharedPart::Overlap),
        ] {
            let layer = of_box(10.0, 10.0, thick);
            assert_eq!(shared_part(&[layer], 0.01), says, "{thick} thick");
        }
    }

    /// It is the thickness that tells, not the volume: a cube of 0.1 mm, 0.001 mm³ with a surface
    /// of 0.06 mm², is an overlap of bodies known to 0.0001 mm (0.000006 mm³ at most). A layer
    /// 0.00001 thick over a square metre has 10 mm³ and is a touch.
    #[test]
    fn a_small_cube_overlaps_and_a_wide_layer_touches() {
        let (cube, layer) = (of_box(0.1, 0.1, 0.1), of_box(1000.0, 1000.0, 1e-5));
        assert_eq!(shared_part(&[cube], 1e-4), SharedPart::Overlap);
        assert_eq!(shared_part(&[layer], 1e-4), SharedPart::Touch);
    }

    /// A layer of 1000 by 1000 by 0.00003 mm with a cube of 1 mm, of bodies known to 0.000042 mm
    /// together: 30 + 1 mm³ with a surface of 2 000 000.12 + 6 mm², no more than half of what
    /// 0.000042 makes of it, 42. In one piece, 1 mm wide at least, it is not shown to be a touch.
    /// In two pieces the layer is one and the cube is not: its 1 mm³ is more than 0.000042 · 6.
    #[test]
    fn a_wide_layer_does_not_hide_a_cube() {
        let (layer, cube) = (of_box(1000.0, 1000.0, 0.00003), of_box(1.0, 1.0, 1.0));
        let whole = SharedPiece {
            volume: 31.0,
            area: 2_000_006.12,
            width: 1.0,
        };
        assert!((layer.volume + cube.volume - whole.volume).abs() < 1e-9);
        assert!((layer.area + cube.area - whole.area).abs() < 1e-6);
        assert!(whole.volume <= 0.000042 * whole.area / 2.0);
        assert_eq!(shared_part(&[whole], 0.000042), SharedPart::Open);
        assert_eq!(shared_part(&[layer], 0.000042), SharedPart::Touch);
        for pieces in [[layer, cube], [cube, layer]] {
            assert_eq!(shared_part(&pieces, 0.000042), SharedPart::Overlap);
        }
        // A touch and a piece left open leave the whole open.
        assert_eq!(shared_part(&[layer, whole], 0.000042), SharedPart::Open);
    }

    /// Bodies known exactly overlap where they share anything at all. What was not measured says
    /// nothing, nor does a part without a piece.
    #[test]
    fn a_part_that_is_not_known_is_left_open() {
        let piece = |volume, area, width| SharedPiece {
            volume,
            area,
            width,
        };
        assert_eq!(
            shared_part(&[piece(1e-9, 1.0, 1e-9)], 0.0),
            SharedPart::Overlap
        );
        for (volume, area, width, error) in [
            (f64::NAN, 1.0, 0.0, 1e-4),
            (1.0, f64::NAN, 0.0, 1e-4),
            (1.0, 0.0, 0.0, 1e-4),
            (1e-5, 1.0, f64::NAN, 1e-4),
            (1e-5, 1.0, f64::INFINITY, 1e-4),
            (1.0, 1.0, 0.0, f64::NAN),
            (1.0, 1.0, 0.0, f64::INFINITY),
        ] {
            let says = shared_part(&[piece(volume, area, width)], error);
            assert_eq!(says, SharedPart::Open, "{volume}, {area}, {width}, {error}");
        }
        assert_eq!(shared_part(&[], 1e-4), SharedPart::Open);
    }

    /// 30 and 1 make 31. Without the cube a part is missing.
    #[test]
    fn pieces_make_up_the_whole_or_not() {
        let (layer, cube) = (of_box(1000.0, 1000.0, 0.00003), of_box(1.0, 1.0, 1.0));
        assert!(make_up(&[layer, cube], 31.0));
        assert!(!make_up(&[layer], 31.0));
        assert!(!make_up(&[], 31.0));
        assert!(!make_up(&[layer], f64::NAN));
    }

    /// A slab of 6 by 8 by 0.5 that stands square to (0.6, 0, 0.8) has a box 0.6 · 0.5 + 0.8 · 6 =
    /// 5.1 wide along x, 8 along y and 0.8 · 0.5 + 0.6 · 6 = 4 along z. Turned so that this
    /// direction is z it is 0.5 wide.
    #[test]
    fn a_slab_that_leans_is_as_thin_as_one_that_lies() {
        let slab = Aabb3 {
            min: Vec3::ZERO,
            max: Vec3::new(6.0, 8.0, 0.5),
        };
        let leaning = |p: Vec3| Vec3::new(0.8 * p.x + 0.6 * p.z, p.y, 0.8 * p.z - 0.6 * p.x);
        assert!((narrowest(&slab.image_bounds(leaning)) - 4.0).abs() < 1e-12);
        let (axis, angle) = turn_onto_z(Vec3::new(0.6, 0.0, 0.8)).unwrap();
        let m = rotation([0.0; 3], [axis.x, axis.y, axis.z], angle).unwrap();
        let turned = slab.image_bounds(|p| {
            let p = leaning(p);
            let [x, y, z] = apply_point(&m, [p.x, p.y, p.z]);
            Vec3::new(x, y, z)
        });
        assert!((narrowest(&turned) - 0.5).abs() < 1e-12, "{turned:?}");
        // Straight down is along z as well; a quarter turn takes x there.
        assert_eq!(turn_onto_z(Vec3::new(0.0, 0.0, -2.0)), None);
        assert_eq!(turn_onto_z(Vec3::ZERO), None);
        assert_eq!(turn_onto_z(Vec3::new(f64::NAN, 0.0, 1.0)), None);
        let (_, quarter) = turn_onto_z(Vec3::new(3.0, 0.0, 0.0)).unwrap();
        assert!((quarter - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert_eq!(narrowest(&Aabb3::EMPTY), f64::INFINITY);
    }
}
