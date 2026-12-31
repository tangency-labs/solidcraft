//! The curves on faces along which the outward normal keeps one angle to the planes square to a
//! pull: a draft angle's border, and for the angle 0 a parting line.
//!
//! The angle at a point is `asin(n . pull)`, `n` the outward unit normal: 90 degrees where the
//! face looks along the pull, 0 where its wall runs along it, less where it hangs over.
//!
//! [`isoclines`] works face by face:
//! 1. the surface's Bezier patches give the normal as polynomials ([`field`]);
//! 2. the box of the face's trims is searched for every curve ([`search`]): nothing is sampled for,
//!    so a small loop or a second branch is found or its place is named;
//! 3. each curve is cut to the face's trims, the face's edges counting as the face;
//! 4. the parts are joined where they go on over a seam or a pole ([`shape`]) and made: a line or a
//!    circle where they are one, else a cubic spline whose distance from the exact curve is
//!    measured at five places between each two of its knots.
//!
//! Ends that meet on an edge two faces share are made one point, and a curve that runs along
//! such an edge, found on both, is given once. Curves that go on into one another so are one wire.
//!
//! Upstream: none (not in SMLib).

mod field;
mod search;
mod shape;

use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{det, Point2, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::srf_basic::{Direction, Surface as Nurb};
use crate::topology::brep::p3::with_nurb;
use crate::topology::face::{p1 as fp1, p2 as fp2};
use crate::topology::{Brep, FaceId, FaceuseId};

pub use shape::{Shape, Spline};

const OP: &str = "query::isocline::isoclines";

/// The faces to look on and the angle to look for.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    /// Each face with its use whose normal points out.
    pub faces: &'a [(FaceId, FaceuseId)],
    /// The pull, of any length above 0.
    pub pull: Vec3,
    /// The angle in radians, between a right angle down and up.
    pub angle: f64,
    /// The largest distance of a spline from the exact curve, measured at five places between each
    /// two of its knots and not proved between them. An end on an edge that two faces share is taken to
    /// where the curves of both meet, ten times as far at most.
    pub tol: f64,
}

/// What one face has of the angle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnFace {
    /// Curves; the angle may hold all over a part of the face besides.
    Curves,
    /// The angle holds all over the face.
    Everywhere,
    /// It is reached nowhere on it.
    Nowhere,
    /// Nothing was found, but some place could not be told ([`Isoclines::unclear`]).
    Unclear,
}

/// One curve.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    /// The faces it is on: indices into [`Request::faces`], more than one for a curve along an
    /// edge they share.
    pub faces: Vec<usize>,
    /// The curve.
    pub shape: Shape,
}

/// [`isoclines`]'s answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Isoclines {
    /// The curves, in the order of the faces.
    pub curves: Vec<Curve>,
    /// The curves that go on into one another, end to end: indices into [`Isoclines::curves`],
    /// each with whether the curve is gone through forward. Every curve is in one of them. Where
    /// more than two ends meet, as where curves cross on an edge, those go on that run straight on.
    pub wires: Vec<Vec<(usize, bool)>>,
    /// What each face has, in [`Request::faces`]' order.
    pub faces: Vec<OnFace>,
    /// Points, with the face's index, near which more of a curve may be: the search could not
    /// prove that there is none.
    pub unclear: Vec<(usize, Vec3)>,
}

/// Every curve of the angle on the faces of `request`, exact to rounding for lines and circles and
/// within [`Request::tol`] else. A crease inside a face counts as an edge between two: where the angle
/// jumps over the one asked for along it, there is no curve. A face's missing trims in its parameters are made on `b`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a pull without a direction, an angle of a right angle or more, a
/// tolerance not above 0, or a surface without a normal; [`SolidError::Unsupported`] for a
/// surface with no spline form; a cancelled call; those of the trims' construction and
/// classification.
pub fn isoclines(k: &Kernel, b: &mut Brep, request: &Request<'_>) -> Result<Isoclines> {
    let bad = |why| Err(SolidError::invalid_input(OP, why));
    let Some(pull) = unit(request.pull) else {
        return bad("the pull has no direction");
    };
    if request.angle.is_nan() || request.angle.abs() >= std::f64::consts::FRAC_PI_2 {
        return bad("the angle is not between -90 and 90 degrees");
    }
    let (sine, _) = det::sin_cos(request.angle);
    if !(request.tol > 0.0 && request.tol.is_finite()) {
        return bad("the tolerance is not above zero");
    }
    let mut out = Isoclines::default();
    let mut parts = Vec::new();
    for (i, &(f, fu)) in request.faces.iter().enumerate() {
        k.check_cancelled(OP)?;
        let found = on_face(k, b, (f, fu), (pull, sine), request.tol)?;
        let any = !found.parts.is_empty();
        parts.extend(found.parts.into_iter().map(|p| (i, p)));
        out.faces.push(if any {
            OnFace::Curves
        } else if found.everywhere {
            OnFace::Everywhere
        } else if found.unclear.is_empty() {
            OnFace::Nowhere
        } else {
            OnFace::Unclear
        });
        out.unclear
            .extend(found.unclear.into_iter().map(|p| (i, p)));
    }
    shape::meet(&mut parts, request.tol);
    for (i, part) in parts {
        let known = (out.curves.iter_mut()).find_map(|c| {
            (!c.faces.contains(&i) && shape::same(&mut c.shape, &part, 10.0 * request.tol))
                .then_some(c)
        });
        if let Some(known) = known {
            known.faces.push(i);
        } else {
            let shape = part.shape();
            out.curves.push(Curve {
                faces: vec![i],
                shape,
            });
        }
    }
    let shapes: Vec<&Shape> = out.curves.iter().map(|c| &c.shape).collect();
    out.wires = shape::wires(&shapes, 10.0 * request.tol);
    Ok(out)
}

fn unit(v: Vec3) -> Option<Vec3> {
    v.length_and_unit()
        .map(|(_, u)| u)
        .filter(|u| u.dot(*u).is_finite())
}

struct Found {
    parts: Vec<shape::Part>,
    everywhere: bool,
    unclear: Vec<Vec3>,
}

fn on_face(
    k: &Kernel,
    b: &mut Brep,
    (f, fu): (FaceId, FaceuseId),
    (pull, sine): (Vec3, f64),
    tol: f64,
) -> Result<Found> {
    let sign = match b.faceuse(fu)? {
        u if u.face != Some(f) => return Err(SolidError::invalid_input(OP, "another face's use")),
        u => match u.orientation {
            OrientType::Same => 1.0,
            OrientType::Opposite => -1.0,
            OrientType::Unknown => {
                return Err(SolidError::Unsupported {
                    operation: OP,
                    reason: "a face use of unknown orientation",
                });
            }
        },
    };
    // the trims in the parameters, made where the face has none yet
    let loops = fp2::create_curves_from_face(k, b, f, OrientType::Same, false, true)?;
    let trimmed = loops.uv_curves.is_some_and(|c| !c.is_empty());
    let surface = (b.face(f)?.surface.as_ref())
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?;
    let whole = surface.natural_uv_domain_with_nurb(k)?;
    let trims = fp1::certified_uv_trim_domain(k, b, f)?.unwrap_or_else(|| fp2_domain(b, f, whole));
    let rect = widened(&trims, &whole);
    let net = with_nurb(k, surface)?;
    let net = net
        .as_ref()
        .and_then(|n| n.gw_nurb())
        .ok_or(SolidError::Unsupported {
            operation: OP,
            reason: "a surface with no spline form",
        })?;
    let rect = off_the_seams(net, rect);
    let field = field::Field::new(k, net, rect, pull * sign, sine)?;
    let mut found = Found {
        parts: Vec::new(),
        everywhere: field.everywhere(),
        unclear: Vec::new(),
    };
    if found.everywhere {
        return Ok(found);
    }
    let mut arcs = Vec::new();
    for part in field.parts().iter().copied().enumerate() {
        let got = search::curves(k, &field, part, 0.1 * tol)?;
        for chain in &got.chains {
            let sides = shape::Traced::new(k, &field, chain, 0.1 * tol, &mut found.unclear)?;
            for traced in &sides {
                let intervals = if trimmed {
                    on_the_face(k, b, f, traced.uv_curve(&field)?, tol)?
                } else {
                    vec![traced.range()]
                };
                for t in intervals {
                    arcs.extend(traced.arc(&field, t));
                }
            }
        }
        for uv in got.unclear {
            let own = field.own(uv, uv);
            if field.is_everywhere_at(uv) || (trimmed && !is_on_face(k, b, f, own, tol)?) {
                continue;
            }
            found.unclear.extend(field.here(uv, uv).map(|h| h.point));
        }
    }
    found.parts = shape::joined(arcs, tol);
    let mut made: Vec<shape::Part> = Vec::new();
    for mut part in std::mem::take(&mut found.parts) {
        if !part.make(k, &field, tol)? {
            found.unclear.push(part.first());
        } else if field.parts().len() == 1
            || !(made.iter_mut()).any(|known| known.takes(&part, tol))
        {
            // (a curve along the line between two parts of the search is found in both)
            made.push(part);
        }
    }
    found.parts = made;
    Ok(found)
}

fn fp2_domain(b: &Brep, f: FaceId, whole: Extent2d) -> Extent2d {
    fp2::uv_domain(b, f).ok().filter(is_a_box).unwrap_or(whole)
}

fn is_a_box(d: &Extent2d) -> bool {
    let size = d.max - d.min;
    size.x > 0.0 && size.y > 0.0 && size.x.is_finite() && size.y.is_finite()
}

/// `trims` a little larger, within `whole`: so a curve along the edge of the face is found inside.
fn widened(trims: &Extent2d, whole: &Extent2d) -> field::Rect {
    let side = |a: f64, b: f64, lo: f64, hi: f64| {
        let more = 1e-3 * (b - a);
        let near = 1e-3 * (hi - lo).min(b - a);
        let (a, b) = (a - more, b + more);
        [
            if a - lo <= near { lo } else { a },
            if hi - b <= near { hi } else { b },
        ]
    };
    let [u0, u1] = side(trims.min.x, trims.max.x, whole.min.x, whole.max.x);
    let [v0, v1] = side(trims.min.y, trims.max.y, whole.min.y, whole.max.y);
    [u0, u1, v0, v1]
}

/// `rect` begun a little past the seam of a surface that closes on itself smoothly, where it takes
/// in the whole turn: a design's lines like to lie on the seam, and a curve along it, or a crossing
/// of two on it, is then found inside.
fn off_the_seams(net: &Nurb, rect: field::Rect) -> field::Rect {
    const PAST: f64 = 0.0731;
    let ends = |k: &[f64]| k.first().copied().zip(k.last().copied());
    let [u0, u1, v0, v1] = rect;
    let side = |dir: Direction, knots: &[f64], a: f64, b: f64| {
        let whole = ends(knots) == Some((a, b));
        if whole && net.is_closed(dir) && is_smooth_over_the_seam(net, dir) {
            [a + PAST * (b - a), b + PAST * (b - a)]
        } else {
            [a, b]
        }
    };
    let [u0, u1] = side(Direction::U, net.u_knots(), u0, u1);
    let [v0, v1] = side(Direction::V, net.v_knots(), v0, v1);
    [u0, u1, v0, v1]
}

/// Whether the control net goes on straight over the seam.
fn is_smooth_over_the_seam(net: &Nurb, dir: Direction) -> bool {
    let rows = net.cpts();
    let lines: Vec<Vec<Vec3>> = if dir == Direction::V {
        rows.iter()
            .map(|r| r.iter().map(|c| c.to_euclid()).collect())
            .collect()
    } else {
        (0..rows.first().map_or(0, Vec::len))
            .map(|j| {
                (rows.iter().filter_map(|r| r.get(j)))
                    .map(|c| c.to_euclid())
                    .collect()
            })
            .collect()
    };
    lines.iter().all(|l| match l.as_slice() {
        [a, b, .., c, d] => {
            let (x, y) = (*b - *a, *d - *c);
            // a line of the net that is a point has no side
            x.length() + y.length() < 1e-9
                || x.cross(y).length() <= 1e-9 * x.length() * y.length() && x.dot(y) > 0.0
        }
        _ => false,
    })
}

/// The intervals of `curve`, in the surface's parameters, on the face or along its edges.
fn on_the_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    curve: crate::curve::curve::Curve,
    tol: f64,
) -> Result<Vec<[f64; 2]>> {
    let uv = [Some(curve)];
    let cut = fp2::create_curves_by_trimming(k, b, f, Some(tol), None, Some(&uv), false, true)?;
    let mut out: Vec<[f64; 2]> = (cut.uv_curves.into_iter().flatten().flatten())
        .map(|c| c.natural_interval())
        .map(|i| [i.min(), i.max()])
        .collect();
    out.sort_by(|a, b| a[0].total_cmp(&b[0]));
    Ok(out)
}

fn is_on_face(k: &Kernel, b: &mut Brep, f: FaceId, uv: [f64; 2], tol: f64) -> Result<bool> {
    let mut class = PointClassification::new(tol);
    let at = Point2::new(uv[0], uv[1]);
    let options = crate::query::face::p2::PointClassifyOptions::default();
    match crate::query::face::p2::point_classify(k, b, f, at, &mut class, options) {
        Ok(()) => Ok(matches!(
            class.point_class(),
            PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
        )),
        // a place the face's loops cannot tell is kept
        Err(e) if e.geom_failure().is_some() => Ok(true),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
#[path = "isocline/tests.rs"]
mod tests;
