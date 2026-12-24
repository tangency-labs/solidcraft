//! Whether a blend of some edges can reach another part of the body, told from boxes.
//!
//! Not upstream (solidcore's). A blend that reaches a closed void inside the part is built another
//! way (tangency-labs/solidcraft#36428), which costs a second build. Most voids lie far from the
//! blend, and boxes tell so at once: across its edge, a blend takes or adds nothing farther from
//! the edge than the longer of its two legs along the faces.

use super::chamfer_side::{narrowest_wedge_station, wedge_at, wedge_at_middle};
use crate::math::det;
use crate::query::api_queries::edge_bounding_box;
use crate::topology::EdgeId;
use crate::{Brep, Kernel, Point3, Result};

/// How many of its legs a blend is taken to reach: one across its edge, and more past the edge's
/// end, where a slanted face carries it on, or on faces that curve away from it. At eight, an end
/// face may lean to 7 degrees from the edge.
const LEGS: f64 = 8.0;

/// Whether every box of `boxes` (its least and its greatest corner) lies out of reach of a blend of
/// `edges` whose size is at most `size`: the radius of a round, the chord of a chord-length one,
/// or a chamfer's longer distance along a face. Its legs are then at most `size` over the sine of
/// half the angle between the edge's faces, `r / tan` for a round, half the chord over the sine
/// for a chord, taken where that angle is narrowest. `false` says only that the boxes do not tell.
///
/// # Errors
/// [`crate::SolidError::InvalidInput`] for an edge that is not between two faces, or whose faces'
/// normals cannot be read; a cancellation.
pub fn out_of_reach(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    size: f64,
    boxes: &[[[f64; 3]; 2]],
) -> Result<bool> {
    for &e in edges {
        // (makes the binormals the search reads)
        wedge_at_middle(k, b, e)?;
        let narrowest = narrowest_wedge_station(k, b, e, 1e-3)?;
        // the angle between the normals is pi less the one between the faces
        let half = det::cos(0.5 * wedge_at(k, b, e, narrowest)?);
        if half <= 0.0 {
            return Ok(false);
        }
        let reach = LEGS * size / half;
        let around = edge_bounding_box(k, b, e, false)?;
        let clear = |&[low, high]: &[[f64; 3]; 2]| {
            let corner = |p: [f64; 3]| Point3::new(p[0], p[1], p[2]);
            let (below, above) = (corner(low) - around.max(), around.min() - corner(high));
            let gap = |low: f64, high: f64| low.max(high).max(0.0);
            let apart = [
                gap(below.x, above.x),
                gap(below.y, above.y),
                gap(below.z, above.z),
            ];
            apart.iter().map(|g| g * g).sum::<f64>() > reach * reach
        };
        if !boxes.iter().all(clear) {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::out_of_reach;
    use crate::primitive::api_primitives::create_box;
    use crate::{Kernel, Point3};

    /// On a box's edges, at right angles, a blend of size 1 is taken to reach `8 / sin(45°)` =
    /// 11.3137 from the edge. The edge from (0, 0, 0) to (30, 0, 0), and boxes off it sideways,
    /// slanted (8 and 8 are 11.3137 apart too) and past its end.
    #[test]
    fn a_box_is_out_of_reach_past_eight_legs_of_the_blend() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 40.0, 50.0).unwrap();
        let e = b
            .edge_list()
            .to_vec()
            .into_iter()
            .find(|&e| {
                let x = super::edge_bounding_box(&k, &b, e, false).unwrap();
                x.max().y < 1.0 && x.max().z < 1.0
            })
            .unwrap();
        for (corner, clear) in [
            ([10.0, 11.4, 0.0], true),
            ([10.0, 11.2, 0.0], false),
            ([10.0, 8.1, 8.1], true),
            ([10.0, 7.9, 7.9], false),
            ([41.4, 0.0, 0.0], true),
            ([41.2, 0.0, 0.0], false),
        ] {
            let far = [corner, corner.map(|c| c + 2.0)];
            let got = out_of_reach(&k, &mut b, &[e], 1.0, &[far]).unwrap();
            assert_eq!(got, clear, "{corner:?}");
        }
        // one box in reach is enough, and with none there is nothing to reach
        let (far, near) = ([[10.0, 30.0, 30.0]; 2], [[10.0, 2.0, 2.0]; 2]);
        assert!(!out_of_reach(&k, &mut b, &[e], 1.0, &[far, near]).unwrap());
        assert!(out_of_reach(&k, &mut b, &[e], 1.0, &[]).unwrap());
    }
}
