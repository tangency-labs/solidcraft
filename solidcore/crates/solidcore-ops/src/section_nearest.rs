//! The nearest points of two faces held to a section plane, for an application that bridges two
//! faces across a gap at one place along a path: the kernel's
//! [`solidcore::math::nearest_in_plane`] reading each face through its exact nearest point
//! ([`Body::closest_to_point`]) and outward normal ([`Body::face_normal_at_point`]). Ops picks
//! the faces and converts the arrays; the kernel decides.

use solidcore::math::nearest_in_plane;
use solidcore::Vec3;

use crate::body::Body;
use crate::order::Order;
use crate::{Error, Result};

/// One face to measure: record face `face` of `body`.
#[derive(Clone, Copy)]
pub struct SectionFace<'a> {
    /// The body the face belongs to.
    pub body: &'a Body,
    /// The body's record order.
    pub order: &'a Order,
    /// The face, by record index.
    pub face: usize,
}

/// The nearest points of the two `faces` held to the plane through `origin` square to `along`,
/// and their distance, as [`nearest_in_plane`] takes them at tolerance `tol`. `None` where a
/// face has no nearest point, or no normal at one (a point off the face, a pole, an apex).
///
/// # Errors
/// Those of [`Body::closest_to_point`]: [`Error::Argument`] for an index past a body's faces or
/// a coordinate that is not finite; the kernel's refusal of a normal ([`Error::Degenerate`], a
/// face with no side that faces out).
pub fn faces_nearest_in_section(
    faces: [SectionFace<'_>; 2],
    origin: [f64; 3],
    along: [f64; 3],
    tol: f64,
) -> Result<Option<([[f64; 3]; 2], f64)>> {
    let [first, second] = faces;
    let face = |k: usize| if k == 0 { first } else { second };
    let nearest = |k: usize, p: Vec3| -> Result<Option<Vec3>> {
        let f = face(k);
        let c = f
            .body
            .closest_to_point(f.order, &[f.face], &[], p.to_array())?;
        Ok(c.map(|c| Vec3::from(c.to)))
    };
    let normal = |k: usize, p: Vec3| -> Result<Option<Vec3>> {
        let f = face(k);
        match f.body.face_normal_at_point(f.order, f.face, p.to_array()) {
            Ok(n) => Ok(n.map(|n| Vec3::from(n.value))),
            // an index past the faces or a point that is not finite: no normal there
            Err(Error::Argument) => Ok(None),
            Err(e) => Err(e),
        }
    };
    let found = nearest_in_plane(Vec3::from(origin), Vec3::from(along), tol, nearest, normal)?;
    Ok(found.map(|([a, b], gap)| ([a.to_array(), b.to_array()], gap)))
}
