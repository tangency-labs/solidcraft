//! The curves on a body's faces along which they have one draft angle to a pull: the border Draft
//! Analysis colours, as curves to split a face along. The kernel finds and makes them
//! ([`solidcore::query::isocline`]); ops chooses each face's side that looks out and gives the
//! curves as the record's.

use solidcore::query::isocline::{isoclines, OnFace, Request, Shape};
use solidcore::{Point3, Vec3};
use solidcore_record::brep::{Curve, Frame};

use crate::body::Body;
use crate::measure::outer_faceuse;
use crate::order::{self, Order};
use crate::session::{with_body, Answer};
use crate::{Error, Result};

/// What one face has of the angle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceDraft {
    /// Curves.
    Curves,
    /// The angle all over: a wall, a cone.
    Everywhere,
    /// It nowhere.
    Nowhere,
    /// No curve, and a place that could not be told ([`DraftCurves::unclear`]).
    Unclear,
}

/// A curve over its range.
pub type Piece = (Curve, [f64; 2]);

/// [`draft_curves`]' answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DraftCurves {
    /// The curves, those that go on into one another one after the other, each starting where the
    /// one before it ends.
    pub wires: Vec<Vec<Piece>>,
    /// What each face has, in the order asked.
    pub faces: Vec<FaceDraft>,
    /// Points near which more of a curve may be, each with the index of its face among those
    /// asked: the kernel could not prove that there is none.
    pub unclear: Vec<(usize, [f64; 3])>,
}

impl Answer for DraftCurves {}

/// The curves on record faces `faces` of `body` (indices into `order`) along which the face makes
/// the angle `angle` (radians) with the pull `pull`: 0 where a wall runs along the pull, positive
/// where the face looks along it, negative where it hangs over. Lines and circles are exact, any
/// other curve is a cubic spline fitted to `tolerance` of the face's own curve,
/// measured at five places between each two of its knots.
///
/// # Errors
/// - [`Error::Argument`]: no face, or an index past the faces;
/// - [`Error::Refused`]: a pull without a direction, an angle of a right angle or more, a tolerance
///   not above 0;
/// - [`Error::Unsupported`]: a face with material on both sides, which has no side that looks out;
/// - the kernel's errors.
pub fn draft_curves(
    body: &Body,
    order: &Order,
    faces: &[usize],
    pull: [f64; 3],
    angle: f64,
    tolerance: f64,
) -> Result<DraftCurves> {
    let [x, y, z] = pull;
    let pull = Vec3::new(x, y, z);
    if faces.is_empty() {
        return Err(Error::Argument);
    }
    let faces = faces
        .iter()
        .map(|&f| order::face(order, f))
        .collect::<Result<Vec<_>>>()?;
    with_body("draft_curves", body, |k, b| {
        let mut sided = Vec::with_capacity(faces.len());
        for &f in &faces {
            match outer_faceuse(b, f)? {
                Ok(fu) => sided.push((f, fu)),
                Err(e) => return Ok(Err(e)),
            }
        }
        let found = isoclines(
            k,
            b,
            &Request {
                faces: &sided,
                pull,
                angle,
                tol: tolerance,
            },
        )?;
        let wire = |wire: &Vec<(usize, bool)>| {
            wire.iter()
                .filter_map(|&(i, forward)| {
                    let shape = &found.curves.get(i)?.shape;
                    piece(&if forward {
                        shape.clone()
                    } else {
                        shape.reversed()
                    })
                })
                .collect::<Vec<_>>()
        };
        let state = |s: &OnFace| match s {
            OnFace::Curves => FaceDraft::Curves,
            OnFace::Everywhere => FaceDraft::Everywhere,
            OnFace::Nowhere => FaceDraft::Nowhere,
            OnFace::Unclear => FaceDraft::Unclear,
        };
        Ok(Ok(DraftCurves {
            wires: found.wires.iter().map(wire).collect(),
            faces: found.faces.iter().map(state).collect(),
            unclear: (found.unclear.iter())
                .map(|&(i, p)| (i, array(p)))
                .collect(),
        }))
    })?
}

/// `shape` as a record curve over its range.
fn piece(shape: &Shape) -> Option<Piece> {
    Some(match shape {
        Shape::Line { start, end } => (
            Curve::Line {
                start: array(*start),
                end: array(*end),
            },
            [0.0, 1.0],
        ),
        Shape::Arc { sweep, .. } => {
            let ([origin, x, y], radius) = shape.frame()?;
            (
                Curve::Circle {
                    frame: Frame {
                        origin: array(origin),
                        x_axis: array(x),
                        y_axis: array(y),
                    },
                    radius,
                },
                [0.0, *sweep],
            )
        }
        Shape::Spline(s) => (
            Curve::Spline {
                knots: s.knots.clone(),
                points: s.points.iter().map(|p| array(*p)).collect(),
            },
            [*s.knots.first()?, *s.knots.last()?],
        ),
    })
}

fn array(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}
