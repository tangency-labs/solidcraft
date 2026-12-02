//! [`solidcore::open_direction`] on plain numbers: whether a boss or pocket short of some faces
//! still closes round.

use solidcore::geom::vector3d::Vec3;
use solidcore::open_direction as k;

/// How one face of the lump bounds it ([`k::Bound`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bound {
    /// A plane, with its outward normal.
    Plane {
        /// The outward normal.
        n: [f64; 3],
    },
    /// The face a boss stands on (or a pocket opens into), with its own outward normal: it
    /// bounds the lump from the other side.
    Base {
        /// The base face's outward normal.
        n: [f64; 3],
    },
    /// A cylinder, with its axis's direction.
    Axis {
        /// The axis's direction.
        a: [f64; 3],
    },
    /// Any other face: it closes every direction.
    Closed,
}

/// Whether a boss or pocket bounded by `bounds` (its faces left, each with the body's outward
/// normal, and its bases) still closes round: no direction leaves it without crossing one
/// ([`k::open_direction`]; `tol` bounds a sine).
pub fn stands(bounds: &[Bound], tol: f64) -> bool {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let bounds: Vec<k::Bound> = bounds
        .iter()
        .map(|b| match *b {
            Bound::Plane { n } => k::Bound::Plane { n: v(n) },
            Bound::Base { n } => k::Bound::Plane { n: -v(n) },
            Bound::Axis { a } => k::Bound::Axis { a: v(a) },
            Bound::Closed => k::Bound::Closed,
        })
        .collect();
    k::open_direction(&bounds, tol).is_none()
}

#[cfg(test)]
mod tests {
    use super::{stands, Bound};

    #[test]
    fn a_pin_short_of_its_top_falls_and_whole_stands() {
        let (wall, top, base) = (
            Bound::Axis { a: [0.0, 0.0, 1.0] },
            Bound::Plane { n: [0.0, 0.0, 1.0] },
            Bound::Base { n: [0.0, 0.0, 1.0] },
        );
        assert!(stands(&[wall, top, base], 1e-9));
        assert!(!stands(&[wall, base], 1e-9));
        assert!(stands(&[Bound::Closed, base], 1e-9));
    }
}
