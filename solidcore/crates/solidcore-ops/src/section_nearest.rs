//! The nearest points of two faces held to a section plane, for an application that bridges two
//! faces across a gap at one place along a path: the kernel's
//! [`solidcore::math::nearest_in_plane`] reading each face through its exact nearest point
//! ([`Body::closest_to_point`]) and outward normal ([`Body::face_normal_at_point`]). Ops picks
//! the faces and converts the arrays; the kernel decides.

use solidcore::math::{nearest_in_plane, NearestInPlane};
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

/// What [`faces_nearest_in_section`] finds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SectionNearest {
    /// Each face's point in the section, within `tol` of its plane, and their distance, settled
    /// to `tol` (what the points still have to go, at the rate they slow, is no more than `tol`).
    Found {
        /// The first face's point, then the second's.
        points: [[f64; 3]; 2],
        /// Their distance.
        gap: f64,
    },
    /// A face with no nearest point, or no normal at one (a point off the face).
    NoAnswer,
    /// A face that does not reach the section: parallel to it off it, or trimmed short of it.
    OffSection,
    /// The points not settled when the kernel's turns ran out: the distance is not established.
    Unsettled,
}

/// The nearest points of the two `faces` held to the plane through `origin` square to `along`
/// (any length but zero), and their distance, as [`nearest_in_plane`] takes them at tolerance
/// `tol`.
///
/// # Errors
/// [`Error::Argument`] for an `origin` or `along` that is not finite, a zero `along`, a `tol`
/// that is not finite and positive (all read before any face), an index past a body's faces;
/// those of [`Body::closest_to_point`]; the kernel's refusal of a normal where the face has one
/// in no direction (a pole, an apex: [`Error::Degenerate`]) or no side that faces out.
pub fn faces_nearest_in_section(
    faces: [SectionFace<'_>; 2],
    origin: [f64; 3],
    along: [f64; 3],
    tol: f64,
) -> Result<SectionNearest> {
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
            // a pole or an apex (`Degenerate`), no side out: the caller's error, as the face's own
            Err(e) => Err(e),
        }
    };
    Ok(
        match nearest_in_plane(Vec3::from(origin), Vec3::from(along), tol, nearest, normal)? {
            NearestInPlane::Found {
                points: [a, b],
                gap,
            } => SectionNearest::Found {
                points: [a.to_array(), b.to_array()],
                gap,
            },
            NearestInPlane::NoAnswer => SectionNearest::NoAnswer,
            NearestInPlane::OffPlane => SectionNearest::OffSection,
            NearestInPlane::Unsettled => SectionNearest::Unsettled,
            NearestInPlane::Invalid => return Err(Error::Argument),
        },
    )
}
