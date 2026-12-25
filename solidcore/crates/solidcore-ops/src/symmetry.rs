//! Whether solids are their own mirror image in a plane ([`mirror_symmetric`]).

use crate::affine::reflection;
use crate::boolean::{boolean, union_all, BooleanOp};
use crate::session::with_body;
use crate::{Body, Error, Result};
use solidcore::query::api_queries::mirrored_vertex_off_boundary;
use solidcore::topology::BrepId;
use solidcore::Point3;

/// Whether the material of `parts`, solids already placed in one frame, is its own mirror image
/// in the plane through `origin` square to `normal`: the parts joined, less their mirror image,
/// leaves nothing. Decided on the faces and edges by the boolean, so a feature of any size above
/// the kernel's tolerance counts. A reflection keeps volume, so one difference is enough.
///
/// A plane that takes a vertex of the joined parts far from all their faces is refused without
/// the mirror and the difference ([`mirrored_vertex_off_boundary`]), which take seconds on a
/// part with hundreds of faces.
///
/// # Errors
/// [`Error::Argument`] for no parts or a plane that is not one; the kernel's error where a join,
/// the mirror or the difference fails.
pub fn mirror_symmetric(parts: Vec<Body>, origin: [f64; 3], normal: [f64; 3]) -> Result<bool> {
    decide(parts, origin, normal, &mut 0)
}

/// [`mirror_symmetric`], adding to `images` each mirrored copy it makes.
fn decide(
    mut parts: Vec<Body>,
    origin: [f64; 3],
    normal: [f64; 3],
    images: &mut usize,
) -> Result<bool> {
    let matrix = reflection(origin, normal)?;
    let whole = match parts.len() {
        0 => return Err(Error::Argument),
        1 => parts.pop().ok_or(Error::Argument)?,
        _ => union_all(parts)?,
    };
    if ruled_out(&whole, origin, normal)? {
        return Ok(false);
    }
    *images += 1;
    let image = whole.copy()?;
    image.transform(&matrix)?;
    match boolean(whole, image, BooleanOp::Subtract) {
        Ok(left) => Ok(left.is_none()),
        Err(Error::EmptyRefuted { .. }) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether [`mirrored_vertex_off_boundary`] rules the plane out for `whole`, asked of a copy: the
/// solve may leave trim curves on the body it reads, and the difference must see `whole` as given.
/// A filter that cannot run rules nothing out, so the difference answers; only a stop ends the call.
fn ruled_out(whole: &Body, origin: [f64; 3], normal: [f64; 3]) -> Result<bool> {
    let [ox, oy, oz] = origin;
    let [nx, ny, nz] = normal;
    let proved = with_body("mirror_symmetric", &whole.copy()?, |k, b| {
        mirrored_vertex_off_boundary(
            k,
            b,
            BrepId::from_index(0),
            Point3::new(ox, oy, oz),
            Point3::new(nx, ny, nz),
        )
    });
    match proved {
        Ok(off) => Ok(off),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(_) => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::make_box;

    /// Whether the joined boxes (lower corner, size) are symmetric in the plane square to each
    /// axis through `centre`, and how many mirrored copies each answer took.
    fn planes(boxes: &[([f64; 3], [f64; 3])], centre: [f64; 3]) -> [(bool, usize); 3] {
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|normal| {
            let parts = boxes
                .iter()
                .map(|&(o, s)| make_box(o, s).unwrap())
                .collect();
            let mut images = 0;
            let symmetric = decide(parts, centre, normal, &mut images).unwrap();
            (symmetric, images)
        })
    }

    #[test]
    fn a_plane_that_takes_a_vertex_off_the_body_costs_no_mirrored_copy() {
        // A base x 0..40, y 0..30, z 0..5, and on it a post x 0..5, y 0..10, z 5..35: the box is
        // x 0..40, y 0..30, z 0..35, so its mid-planes are x = 20, y = 15, z = 17.5. The post's
        // corner (0, 0, 35) goes to (40, 0, 35) in the first, 30 above the base, and to
        // (0, 30, 35) in the second, 20 beside the post; the base's corner (40, 0, 5) goes to
        // (40, 0, 30) in the third, 25 above the base. No plane needs a copy.
        let step = [
            ([0.0, 0.0, 0.0], [40.0, 30.0, 5.0]),
            ([0.0, 0.0, 5.0], [5.0, 10.0, 30.0]),
        ];
        assert_eq!(planes(&step, [20.0, 15.0, 17.5]), [(false, 0); 3]);
    }

    #[test]
    fn a_part_with_two_symmetry_planes_is_found_as_before() {
        // The same base with the post in the middle, x 17.5..22.5, y 10..20: symmetric in
        // x = 20 and y = 15, not in z = 17.5.
        let boss = [
            ([0.0, 0.0, 0.0], [40.0, 30.0, 5.0]),
            ([17.5, 10.0, 5.0], [5.0, 10.0, 30.0]),
        ];
        assert_eq!(
            planes(&boss, [20.0, 15.0, 17.5]),
            [(true, 1), (true, 1), (false, 0)]
        );
    }

    #[test]
    fn a_part_that_is_only_nearly_symmetric_is_still_refused() {
        // The post 0.01 off the middle in x, x 17.51..22.51: its corner (22.51, 10, 35) goes to
        // (17.49, 10, 35), 0.02 from the post. That is too near for the filter to rule x = 20
        // out, so the difference refuses it, on one copy; y = 15 still holds.
        let boss = [
            ([0.0, 0.0, 0.0], [40.0, 30.0, 5.0]),
            ([17.51, 10.0, 5.0], [5.0, 10.0, 30.0]),
        ];
        let [x, y, _] = planes(&boss, [20.0, 15.0, 17.5]);
        assert_eq!(x, (false, 1));
        assert_eq!(y, (true, 1));
    }
}
