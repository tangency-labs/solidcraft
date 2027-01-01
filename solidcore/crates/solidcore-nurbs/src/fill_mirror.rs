//! A patch's edge in a mirror plane (solidcraft#40202): the patch leaves the plane square there,
//! so that it and its mirror image meet along the edge with one tangent plane.
//!
//! To the fill the plane is a neighbour like a face with G1 ([`Across`]): one that runs from the
//! edge straight out of the plane, on the image's side. `solidcore::nurbs::network::mirror` asks
//! the same of a curve network, and derives why the halves then meet with one curvature too.

#![warn(missing_docs)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use crate::fill_general::Across;
use cad_geom::det::DetMath;
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// What a mirror plane asks of a patch at a point of its edge, where the edge runs along `tangent`
/// and the patch leaves the plane in the unit direction `toward`, square to it. `None` where the
/// edge has no direction in the plane.
pub fn square_to(toward: Vec3, tangent: Vec3) -> Option<Across> {
    let along = (tangent - toward * tangent.dot(toward)).normalized()?;
    let normal = along.cross(toward).normalized()?;
    Some(Across {
        leave: toward,
        normal,
        bend: None,
        jet: None,
    })
}

/// How far the two edges that meet at a corner are from both getting what they ask there
/// ([`corner_clash`]), in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerClash {
    /// How far each edge, the one before the corner and the one after, leaves the tangent plane the
    /// other asks for.
    pub leans: [f64; 2],
    /// The angle between the tangent planes the two ask for.
    pub apart: f64,
}

/// How far the two edges at a corner are from both getting what they ask there. `sides` are the
/// edge before the corner and the one after, each with its unit direction there (either way) and
/// what it asks (`None`: position only). A surface holds both edges, so its tangent plane at the
/// corner holds both directions, and more than a rounding here leaves one of the conditions unmet.
pub fn corner_clash(sides: [(Vec3, Option<Across>); 2]) -> CornerClash {
    let [(d0, a0), (d1, a1)] = sides;
    let lean =
        |d: Vec3, a: Option<Across>| a.map_or(0.0, |a| d.dot(a.normal).abs().min(1.0).det_asin());
    let apart = match (a0, a1) {
        (Some(x), Some(y)) => x.normal.cross(y.normal).length().min(1.0).det_asin(),
        _ => 0.0,
    };
    CornerClash {
        leans: [lean(d0, a1), lean(d1, a0)],
        apart,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: Vec3 = Vec3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    const Y: Vec3 = Vec3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    const Z: Vec3 = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    /// An edge along y in the plane x = 0: the patch leaves along x with its normal along z,
    /// also where the edge's direction is a little out of the plane. An edge along x has no
    /// direction in the plane.
    #[test]
    fn a_patch_leaves_a_mirror_plane_along_its_normal() {
        for tangent in [Y, Y * -3.0, Y + X * 1e-3] {
            let a = square_to(X, tangent).unwrap();
            assert_eq!(a.leave, X);
            assert!(
                (a.normal.dot(Z).abs() - 1.0).abs() < 1e-12,
                "{tangent:?}: {:?}",
                a.normal
            );
        }
        assert!(square_to(X, X).is_none());
        assert!(square_to(X, Vec3::ZERO).is_none());
    }

    /// At the corner of an edge along y in the plane x = 0: an edge that reaches it along x, or at
    /// 30° to it within the patch's tangent plane, clashes with nothing; one 10° out of that
    /// tangent plane does by 10°, and so does a second condition whose plane is turned by 10°.
    #[test]
    fn a_corner_clashes_by_the_angle_out_of_the_tangent_plane() {
        let mirror = square_to(X, Y);
        let (s, c) = 10.0_f64.to_radians().det_sin_cos();
        let (s3, c3) = 30.0_f64.to_radians().det_sin_cos();
        let near = |c: CornerClash, leans: [f64; 2], apart: f64| {
            let off = [
                c.leans[0] - leans[0],
                c.leans[1] - leans[1],
                c.apart - apart,
            ];
            assert!(off.iter().all(|d| d.abs() < 1e-12), "{c:?}");
        };
        let ten = 10.0_f64.to_radians();
        near(corner_clash([(Y, mirror), (X, None)]), [0.0; 2], 0.0);
        let within = X * c3 + Y * s3;
        near(corner_clash([(Y, mirror), (within, None)]), [0.0; 2], 0.0);
        let out = X * c + Z * s;
        near(corner_clash([(Y, mirror), (out, None)]), [0.0, ten], 0.0);
        near(corner_clash([(out, None), (Y, mirror)]), [ten, 0.0], 0.0);
        // turned about x: it holds the edge along x, not the one along y
        let turned = Some(Across {
            leave: Y,
            normal: Z * c + Y * s,
            bend: None,
            jet: None,
        });
        near(corner_clash([(Y, mirror), (X, turned)]), [ten, 0.0], ten);
    }
}
