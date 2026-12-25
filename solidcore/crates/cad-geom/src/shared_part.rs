//! Whether the part two bodies share is more than how exactly the bodies are known accounts for.
//!
//! A face lies where its body has it only to the body's tolerance. Two bodies that touch can
//! therefore share a thin layer along the contact, no thicker than what the two tolerances come
//! to together, the error `e`. Its volume `V` and the area `A` of its whole surface tell it:
//!
//! - A layer of the thickness `h` over a contact of the area `F` has the volume `h F` and a
//!   surface of at least its two sides, `2 F`. So `V <= e A / 2` for every layer no thicker than
//!   `e`: a shared part of no more volume is a touch as far as the bodies are known. What a touch
//!   hides is as thin: a convex part of the volume `V` holds no ball wider across than
//!   `6 V / A`, so none wider than `3 e`.
//! - Where bodies that do not overlap share a part, each of its points lies within `e` of its
//!   surface: a point deeper than its tolerance in each of the two is in both for certain. The
//!   lines straight into the part from its surface, `e` long, then fill it. They do not spread
//!   where the surface is flat or bulges outwards, and elsewhere by next to nothing, `e` being
//!   far smaller than the bodies: `V <= e A`. More volume than that is a real overlap.
//!
//! What lies between the two may be either.
//!
//! Nothing here reads a body: a caller measures the shared part and says how exactly the bodies
//! are known.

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

/// What the shared part of the volume `volume` and the surface area `area` says of two bodies
/// whose faces are known to `error` together (see the module). `Open` where a number given is
/// not one or a part with a volume has no surface.
#[must_use]
pub fn shared_part(volume: f64, area: f64, error: f64) -> SharedPart {
    let most = error * area;
    if !(volume.is_finite() && most.is_finite() && area > 0.0 && error >= 0.0) {
        SharedPart::Open
    } else if volume > most {
        SharedPart::Overlap
    } else if volume > most / 2.0 {
        SharedPart::Open
    } else {
        SharedPart::Touch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The volume and the surface of a box.
    fn of_box(x: f64, y: f64, z: f64) -> (f64, f64) {
        (x * y * z, 2.0 * (x * y + y * z + z * x))
    }

    /// Faces of 10 by 10 mm known to 0.01 mm together. A layer 0.01 thick has 1 mm³ and a surface
    /// of 200.4 mm²: 0.01 * 200.4 / 2 = 1.002, a touch. One 0.015 thick has 1.5 mm³ and 200.6 mm²,
    /// between 1.003 and 2.006. One 0.03 thick has 3 mm³ and 201.2 mm², more than 2.012.
    #[test]
    fn a_layer_no_thicker_than_the_faces_are_known_is_a_touch() {
        for (thick, says) in [
            (0.0001, SharedPart::Touch),
            (0.01, SharedPart::Touch),
            (0.015, SharedPart::Open),
            (0.03, SharedPart::Overlap),
        ] {
            let (volume, area) = of_box(10.0, 10.0, thick);
            assert_eq!(shared_part(volume, area, 0.01), says, "{thick} thick");
        }
    }

    /// It is the thickness that tells, not the volume: a cube of 0.1 mm, 0.001 mm³ with a surface
    /// of 0.06 mm², is an overlap of bodies known to 0.0001 mm (0.000006 mm³ at most). A layer
    /// 0.00001 thick over a square metre has 10 mm³ and is a touch (100 mm³ at most).
    #[test]
    fn a_small_cube_overlaps_and_a_wide_layer_touches() {
        let (volume, area) = of_box(0.1, 0.1, 0.1);
        assert_eq!(shared_part(volume, area, 1e-4), SharedPart::Overlap);
        let (volume, area) = of_box(1000.0, 1000.0, 1e-5);
        assert_eq!(shared_part(volume, area, 1e-4), SharedPart::Touch);
    }

    /// Bodies known exactly overlap where they share anything at all. What was not measured says
    /// nothing.
    #[test]
    fn a_part_that_is_not_known_is_left_open() {
        assert_eq!(shared_part(1e-9, 1.0, 0.0), SharedPart::Overlap);
        assert_eq!(shared_part(0.0, 1.0, 0.0), SharedPart::Touch);
        for (volume, area, error) in [
            (f64::NAN, 1.0, 1e-4),
            (1.0, f64::NAN, 1e-4),
            (1.0, 0.0, 1e-4),
            (1.0, 1.0, f64::NAN),
            (1.0, 1.0, f64::INFINITY),
        ] {
            let says = shared_part(volume, area, error);
            assert_eq!(says, SharedPart::Open, "{volume}, {area}, {error}");
        }
    }
}
