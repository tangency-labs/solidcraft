//! A relief: a rectangle of a flat or cylindrical face raised (or sunk) by heights given at its
//! points, as one smooth spline face, the body still an exact solid.
//!
//! Two steps, each on a copy. [`cut`] draws the rectangle on the face and cuts it out as a face of
//! its own ([`split_face_into`]); the rest of the face stays on its own surface.
//! [`raise`] fits the heights as an offset field and puts the raised surface in that face's place
//! ([`solidcore::surface::relief_field`]). Its four edges and every other face stay as they are, and
//! the relief leaves them with the face's own tangent plane and curvature. Ops sequences the
//! kernel's calls; the outline, the fit and what each is checked against are the kernel's.

use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::query::moved_face::moved_face_meets;
use solidcore::surface::cylinder_circle::Cylinder;
pub use solidcore::surface::relief_field::MIN_SPANS;
use solidcore::surface::relief_field::{
    outline, relief, Ground, Laid, Outline, OutlineSide, Relief, ReliefBase, ReliefFit,
};
use solidcore::surface::side::BoxSide;
use solidcore::topology::brep::seam_turn::turn_seam_away;
use solidcore::topology::brep::sheet::cylinder_patch;
use solidcore::topology::FaceId;
use solidcore::Vec3;
use solidcore_record::brep::{Brep, Curve as Edge, Face, Loop, Surface};

use super::{control_net, face_sheet, kernel_surface, splice, untrimmed, Edit};
use crate::body::Body;
use crate::error::status;
use crate::order::Order;
use crate::session::{read_body, run, with_body, Answer};
use crate::surface::{record, sheet_starting};
use crate::sweep::Curve;
use crate::trim::split_face_into;
use crate::Error;

/// Where a relief lies on its face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// Its centre, a point of the face.
    pub centre: [f64; 3],
    /// The way its width runs there.
    pub x: [f64; 3],
    /// Its width and height, measured along the face.
    pub size: [f64; 2],
}

/// How finely a relief is made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fineness {
    /// The longest span of the spline asked at first.
    pub cell: f64,
    /// How far from the heights the spline may be; the spans are made finer until it is.
    pub tolerance: f64,
    /// The most spans either way.
    pub max_spans: usize,
}

/// A relief made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raised {
    /// The spline's spans each way.
    pub spans: [usize; 2],
    /// The largest difference found between the spline and the heights.
    pub deviation: f64,
}

/// Why a relief is not made.
#[derive(Clone, Debug, PartialEq)]
pub enum ReliefRefused {
    /// The face is neither flat nor cylindrical.
    Surface,
    /// The rectangle goes all the way round the cylinder.
    AllRound,
    /// The rectangle does not lie wholly inside the face, clear of its holes; on a cylinder, clear of
    /// its round edges too.
    PastFace,
    /// The heights have more detail than the most spans follow within the tolerance.
    TooFine {
        /// How far the finest spline is from them.
        deviation: f64,
    },
    /// The raised face would turn over: more than the face's curvature lets through.
    Folds,
    /// The raised face would meet another side of the body.
    NotSolid,
    /// The kernel's own error.
    Kernel(Error),
}

impl From<Error> for ReliefRefused {
    fn from(e: Error) -> Self {
        ReliefRefused::Kernel(e)
    }
}

/// What is not raised is an answer, told apart by [`raise`].
impl Answer for Relief {}

fn v3([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn a3(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// The surface of `face` as a rectangle is drawn on it: a plane or a cylinder.
fn ground(face: &Face) -> Option<Ground> {
    match &face.surface {
        Surface::Plane { u_axis, v_axis, .. } => Ground::plane(v3(*u_axis), v3(*v_axis)),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let o = v3(*origin);
            Ground::plane(v3(*u_point) - o, v3(*v_point) - o)
        }
        Surface::Cylinder { frame, radius } => Ground::cylinder(
            v3(frame.origin),
            v3(frame.x_axis),
            v3(frame.y_axis),
            *radius,
        ),
        _ => None,
    }
}

/// The outline of `rect` on face `face` of `body`.
fn drawn(body: &Brep, face: usize, rect: &Rect) -> Result<Outline, ReliefRefused> {
    let f = body.faces.get(face).ok_or(Error::Argument)?;
    let ground = ground(f).ok_or(ReliefRefused::Surface)?;
    if !(rect.size.iter().all(|l| l.is_finite() && *l > 0.0)
        && rect.centre.iter().chain(&rect.x).all(|c| c.is_finite()))
    {
        return Err(Error::Argument.into());
    }
    outline(&ground, v3(rect.centre), v3(rect.x), rect.size).ok_or(match ground {
        Ground::Plane { .. } => ReliefRefused::Kernel(Error::Argument),
        Ground::Cylinder { .. } => ReliefRefused::AllRound,
    })
}

/// The surface face `face` of `body`, `id` in `whole`, is raised from: a cylinder's rectangle its
/// own patch ([`cylinder_patch`]), a flat one the spline Edit Face takes it as.
fn base(body: &Brep, face: usize, whole: &Body, id: FaceId) -> Result<ReliefBase, ReliefRefused> {
    let f = body.faces.get(face).ok_or(Error::Argument)?;
    match ground(f).ok_or(ReliefRefused::Surface)? {
        Ground::Plane { .. } => {
            let sheet = face_sheet(body, face)?;
            let ((u, v), points) = untrimmed(&sheet)?;
            Ok(ReliefBase::Surface(kernel_surface(u, v, points)?))
        }
        Ground::Cylinder {
            origin,
            axis,
            radius,
        } => {
            let on = Cylinder {
                origin,
                axis,
                radius,
            };
            read_body("relief::raise", whole, |k, b| cylinder_patch(k, b, id, &on))?
                .map(ReliefBase::Cylinder)
                .ok_or(ReliefRefused::Kernel(Error::Unsupported(
                    "a cylinder's face not between two circles and two rulings",
                )))
        }
    }
}

/// Whether face `face` of `body` is `drawn` already: one loop of four edges between its corners.
fn is_whole(body: &Brep, face: usize, drawn: &Outline) -> bool {
    let Some([Loop::Edges { edges }]) = body.faces.get(face).map(|f| f.loops.as_slice()) else {
        return false;
    };
    edges.len() == 4
        && edges.iter().all(|u| {
            let at = usize::try_from(u.edge).ok().and_then(|e| body.edges.get(e));
            at.is_some_and(|e| {
                e.vertices.iter().all(|&v| {
                    let p = usize::try_from(v).ok().and_then(|v| body.vertices.get(v));
                    p.is_some_and(|p| {
                        drawn.has_corner(v3(p.point), body.tolerance.max(p.tolerance))
                    })
                })
            })
        })
}

/// Whether every edge round face `face` of `body`, a rectangle of a cylinder, is a line or a polynomial
/// spline, as [`cut`] draws them. An arc the body had already (the rectangle reaches the face's end)
/// runs at another pace than the raised face's side, which then does not lie on it.
fn runs_evenly(body: &Brep, face: usize) -> Result<bool, Error> {
    let f = body.faces.get(face).ok_or(Error::Argument)?;
    Ok(f.loops.iter().all(|l| match l {
        Loop::Edges { edges } => edges.iter().all(|u| {
            let e = usize::try_from(u.edge).ok().and_then(|e| body.edges.get(e));
            e.is_some_and(|e| matches!(e.curve, Edge::Line { .. } | Edge::Spline { .. }))
        }),
        Loop::Vertex { .. } => false,
    }))
}

/// A side of an outline as the curve it is cut along: an arc as a spline that runs evenly round.
fn side(s: &OutlineSide, tolerance: f64) -> Result<Curve, Error> {
    if let OutlineSide::Line([a, b]) = s {
        return Ok(Curve::Line {
            start: a3(*a),
            end: a3(*b),
        });
    }
    let (points, knots) = s
        .spline(tolerance)
        .map_err(status)?
        .ok_or(Error::Exception)?;
    Ok(Curve::Nurbs {
        degree: 3,
        points: points.iter().map(|p| [p.x, p.y, p.z, 1.0]).collect(),
        knots,
    })
}

/// A copy of `body` with `rect` cut out of face `face` (an index into `order`) as a face of its own,
/// and that face's index in the copy's record. A face that is the rectangle already is not cut.
///
/// # Errors
/// [`ReliefRefused::Surface`] for a face neither flat nor cylindrical, [`ReliefRefused::AllRound`]
/// and [`ReliefRefused::PastFace`] for a rectangle that does not fit it; the kernel's errors.
pub fn cut(
    body: &Body,
    order: &Order,
    face: usize,
    rect: &Rect,
) -> Result<(Body, usize), ReliefRefused> {
    let (before, own) = body.to_record()?;
    let id = crate::order::face(order, face)?;
    let at = own
        .faces
        .iter()
        .position(|&f| f == id)
        .ok_or(Error::Argument)?;
    let drawn = drawn(&before, at, rect)?;
    if is_whole(&before, at, &drawn) {
        let (copy, copied) = body.copy_with_order(&own)?;
        let (_, now) = copy.to_record()?;
        let id = crate::order::face(&copied, at)?;
        let at = now.faces.iter().position(|&f| f == id);
        return Ok((copy, at.ok_or(Error::Exception)?));
    }
    let curves = drawn
        .sides
        .iter()
        .map(|s| side(s, before.tolerance))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(done) = cut_out(body, order, face, &curves, &drawn, before.tolerance)? {
        return Ok(done);
    }
    // a cylinder's seam is no feature of it: turned away from the rectangle, it is asked again
    let (turned, turned_order) = body.copy_with_order(&own)?;
    let id = crate::order::face(&turned_order, at)?;
    if !with_body("relief::cut", &turned, |k, b| {
        turn_seam_away(k, b, id, v3(rect.centre))
    })? {
        return Err(ReliefRefused::PastFace);
    }
    let (_, now) = turned.to_record()?;
    let at = now.faces.iter().position(|&f| f == id);
    let at = at.ok_or(Error::Exception)?;
    cut_out(&turned, &now, at, &curves, &drawn, before.tolerance)?.ok_or(ReliefRefused::PastFace)
}

/// Face `face` of `body` cut along `curves`, and the face `drawn` it left; `None` where they do not
/// cut it out whole.
fn cut_out(
    body: &Body,
    order: &Order,
    face: usize,
    curves: &[Curve],
    drawn: &Outline,
    tolerance: f64,
) -> Result<Option<(Body, usize)>, Error> {
    let (made, regions) = match split_face_into(body, order, face, curves, tolerance) {
        Ok(cut) => cut,
        Err(Error::CurveDoesNotCut) => return Ok(None),
        Err(e) => return Err(e),
    };
    let (after, _) = made.to_record()?;
    Ok(regions
        .into_iter()
        .find(|&f| is_whole(&after, f, drawn))
        .map(|f| (made, f)))
}

/// The body record `body` with face `face` (what [`cut`] cut out for `rect`) raised along its outward
/// normal by `height`, asked at points of the face and below 0 where it sinks: the same faces,
/// edges and vertices, that face on the raised surface. Over about three spans inside each of
/// `rect`'s sides it slopes down to the face's own surface, turned or not.
///
/// # Errors
/// [`ReliefRefused::PastFace`] for a cylinder's rectangle that reaches a round edge of its face,
/// [`ReliefRefused::TooFine`], [`ReliefRefused::Folds`] and [`ReliefRefused::NotSolid`]; the kernel's
/// errors.
pub fn raise(
    body: &Brep,
    face: usize,
    rect: &Rect,
    fine: &Fineness,
    height: &dyn Fn([f64; 3]) -> f64,
) -> Result<(Brep, Raised), ReliefRefused> {
    let (whole, order) = Body::from_record(body, true)?;
    let id = crate::order::face(&order, face)?;
    let surface = base(body, face, &whole, id)?;
    if matches!(surface, ReliefBase::Cylinder(_)) && !runs_evenly(body, face)? {
        return Err(ReliefRefused::PastFace);
    }
    let (at, _) = surface.frame(0.5, 0.5).map_err(status)?;
    let outward = whole
        .probe(&order, "relief::raise", |p| p.outward_normal(face, a3(at)))?
        .ok_or(Error::NotSolid)?;
    let fit = ReliefFit {
        cell: fine.cell,
        tolerance: fine.tolerance,
        max_spans: fine.max_spans,
        base_tolerance: body.tolerance,
        outward: v3(outward),
        laid: Some(Laid {
            centre: v3(rect.centre),
            x: v3(rect.x),
            size: rect.size,
        }),
    };
    let made = run("relief::raise", |k| {
        relief(k, &surface, &fit, &|p| height(a3(p)))
    })?;
    let (from, raised, spans, deviation) = match made {
        Relief::Made {
            base,
            surface,
            spans,
            deviation,
        } => (base, surface, spans, deviation),
        Relief::TooFine { deviation } => return Err(ReliefRefused::TooFine { deviation }),
        Relief::Folds => return Err(ReliefRefused::Folds),
    };
    if with_body("relief::raise", &whole, |k, b| {
        moved_face_meets(k, b, id, &from, &raised)
    })? {
        return Err(ReliefRefused::NotSolid);
    }
    // the sheet lists its edges in the face's order: from v min, the loop's first edge
    let sheet = record(run("relief::raise", |k| {
        let raised = BSplineSurface::from_gw_nurb(&raised);
        sheet_starting(k, raised, Some(BoxSide::VMin))
    }))?;
    let net = control_net(&sheet)?;
    let edit = Edit::in_loop_order(face, sheet, (net.rows, net.cols));
    match splice(body, &[edit], false) {
        Ok(out) => Ok((out, Raised { spans, deviation })),
        Err(e) if e.not_solid_test().is_some() => Err(ReliefRefused::NotSolid),
        Err(e) => Err(e.into()),
    }
}
