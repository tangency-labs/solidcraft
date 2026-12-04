//! Beads laid along joints, a body of their own per part (#15130): the bead an application's
//! welds, sealant and glue share. The kernel builds them through its one entry point
//! ([`bead_body`]), which picks the build from the geometry (the exact planar bead for a
//! straight edge between two planes, the foot blend otherwise); ops picks the joints'
//! entities, makes one kernel call per body, on a copy of it, and gives the refusals as
//! [`Error`]s. The parts are never changed or merged into.
//!
//! A joint is an edge of one body, sized by its two legs, on a solid or a sheet; one sagitta
//! gives every bead of a call its profile (one call, one weld). [`weld_body`] lays one weld's
//! beads along edges of one body as one body, each sized by its legs or its throat, along spans
//! of its edge with square, tapered or rounded ends, the faces and edges named by their record
//! indices; [`inside_corners`] and [`pair_angle`] read the corners an edge has and the angle of
//! one.

use solidcore::blend::weld_bead::{bead_body, span_lengths as span_lengths_on, BeadEnd};
use solidcore::error::{FitMeasure, TargetEdge};
use solidcore::surface::procedural_blend::bead::{equal_legs_for_throat, BeadSpan};
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
use solidcore::{Brep, Kernel, SolidError};

use crate::blend::{sized_on, MAX_SIZE};
use crate::body::{finish_under, Body, Contract, Expect};
use crate::session::{measure_body, with_body};
use crate::{Error, FitKind, Order, Result};

/// A joint a bead is laid along, on one of the bodies of a [`beads`] call.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Joint {
    /// Edge `edge` (its index in the body's native edge list) of `bodies[body]`. The bead lies between the two faces `faces`
    /// (their indices in the body's native face list, two different faces of the edge) when
    /// given, else between the edge's two faces, in the angle under 180 degrees between them
    /// (on a sheet as on a solid). `legs` run from the edge to the bead's toes, the first
    /// along the first face (with no `faces`, along the face the kernel takes first). An edge
    /// with more than two faces (a T of sheets) needs `faces`. Each joint's `faces` are its
    /// own: they never order another joint's legs.
    Edge {
        /// The body's index in the call's `bodies`.
        body: usize,
        /// The edge's index in the body's native edge list.
        edge: usize,
        /// The legs, each finite, positive and at most [`MAX_SIZE`].
        legs: [f64; 2],
        /// The two faces the bead lies between, the first leg's first.
        faces: Option<[usize; 2]>,
    },
}

/// The beads along `joints`, one body per body that has joints, in the order of `bodies`
/// (beads that meet at a vertex joined there, the others lumps of that body), every one with
/// the profile `sagitta` (the arc's height over the chord between the toes: `> 0` convex, `< 0`
/// concave, `0` flat). The beads are built on a copy of each body, so `bodies` are left as they
/// were, their proofs and caches included, whether the beads are built or refused. Each body
/// is a distinct body; the joints refer to them by index.
///
/// # Errors
/// [`Error::Argument`] for no joints, a sagitta not finite, a body listed twice, a body,
/// edge or face index past its list, or a leg not finite, positive and at most
/// [`MAX_SIZE`]; [`Error::TooLarge`] with the largest leg that builds ([`FitKind::Leg`]: `at`
/// the middle of its edge, `face` a point on the face its toe runs off, so the leg to shrink
/// is the one along that face) or the largest sagitta that builds ([`FitKind::Sagitta`], a
/// magnitude: the smallest over all the joints of the call, `at` the middle of the edge that
/// sets it, so a retry at it builds on every joint); [`Error::NoRoom`] where no leg builds
/// (none at or above the body's resolution, eight times its tolerance);
/// [`Error::BlendFailed`] with the kernel's statement for joints it does not build yet (a
/// corner of beads it does not join yet, a sagitta whose bound it does not prove on a face)
/// and a leg below the body's resolution; [`Error::BlendNotCertified`] for a foot blend bead
/// not certified within its tolerance; [`Error::Refused`] for an edge listed twice, `faces` that
/// are not two different faces of the edge, no `faces` on an edge with more than two, an edge
/// not in an inside corner between its two faces and another face standing in their corner;
/// the kernel's other errors.
pub fn beads(bodies: &[&Body], joints: &[Joint], sagitta: f64) -> Result<Vec<Body>> {
    let leg_ok = |l: f64| l.is_finite() && l > 0.0 && l <= MAX_SIZE;
    let distinct = bodies
        .iter()
        .enumerate()
        .all(|(i, a)| !bodies.iter().skip(i + 1).any(|b| std::ptr::eq(*a, *b)));
    if joints.is_empty() || !sagitta.is_finite() || !distinct {
        return Err(Error::Argument);
    }
    for &Joint::Edge { body, legs, .. } in joints {
        if body >= bodies.len() || !legs.into_iter().all(leg_ok) {
            return Err(Error::Argument);
        }
    }
    let mut made: Vec<Body> = Vec::with_capacity(bodies.len());
    // a sagitta too large is refused with the smallest fit over every body's joints, so a
    // retry at it builds on all of them
    let mut sagitta_refusal: Option<(f64, Error)> = None;
    for (i, body) in bodies.iter().enumerate() {
        let on: Vec<(usize, Joint)> = joints
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, Joint::Edge { body: of, .. })| *of == i)
            .collect();
        if on.is_empty() {
            continue;
        }
        match measure_body("beads", body, |k, b| on_body(k, b, &on, sagitta))? {
            Ok(bead) => made.push(bead),
            Err(e) => {
                let Error::TooLarge {
                    size,
                    kind: FitKind::Sagitta,
                    ..
                } = e
                else {
                    return Err(e);
                };
                if sagitta_refusal
                    .as_ref()
                    .is_none_or(|(kept, _)| size < *kept)
                {
                    sagitta_refusal = Some((size, e));
                }
            }
        }
    }
    if let Some((_, e)) = sagitta_refusal {
        return Err(e);
    }
    Ok(made)
}

/// The length of the bead along edge `edge` (its index in the body's native edge list) of
/// `body` in each of `spans` (`(from, to)`, fractions of the edge's length from its start), in
/// their order.
///
/// # Errors
/// [`Error::Argument`] for an edge past the list or spans out of order, overlapping or outside
/// `0..=1`; the kernel's other errors.
pub fn span_lengths(body: &Body, edge: usize, spans: &[(f64, f64)]) -> Result<Vec<f64>> {
    let spans: Vec<BeadSpan> = spans
        .iter()
        .map(|&(from, to)| BeadSpan { from, to })
        .collect();
    measure_body("span_lengths", body, |k, b| match b.edge_list().get(edge) {
        Some(&e) => span_lengths_on(k, b, e, &spans).map(Ok),
        None => Ok(Err(Error::Argument)),
    })?
}

/// The beads along `on` (each joint with its place in the call), all on `b`, in one body.
fn on_body(
    k: &mut Kernel,
    b: &mut Brep,
    on: &[(usize, Joint)],
    sagitta: f64,
) -> solidcore::Result<Result<Body>> {
    let (mut edges, mut sizes, mut pairs) = (Vec::new(), Vec::new(), Vec::new());
    for &(
        _,
        Joint::Edge {
            edge, legs, faces, ..
        },
    ) in on
    {
        let Some(&e) = b.edge_list().get(edge) else {
            return Ok(Err(Error::Argument));
        };
        edges.push(e);
        sizes.push(ChamferSize::Distances(legs));
        pairs.push(match faces {
            Some([f, g]) => match (b.face_list().get(f), b.face_list().get(g)) {
                (Some(&f), Some(&g)) => Some([f, g]),
                _ => return Ok(Err(Error::Argument)),
            },
            None => None,
        });
    }
    let square = [BeadEnd::Square; 2];
    let bead = match bead_body(k, b, &edges, &sizes, sagitta, &pairs, &[], square) {
        Ok(bead) => bead,
        Err(e) => return refused(k, b, e).map(Err),
    };
    Ok(finish_under(k, bead, Expect::SOLID, Contract::Closed)?
        .map(|(bead, proof)| Body::held(bead, proof)))
}

/// A bead's size on its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Size {
    /// The legs from the edge to the toes, the first along the first face.
    Legs([f64; 2]),
    /// The throat, from the root to the bead's face along the bisector, with equal legs: the
    /// kernel's `equal_legs_for_throat` at the angle between the two faces at the middle of the
    /// edge ([`pair_angle`]): `throat / cos(angle / 2)`, plus the dip of a concave face.
    Throat(f64),
}

/// The shape of a span's end ([`weld_body`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum End {
    /// Cut off square to the edge.
    #[default]
    Square,
    /// A 45-degree ramp down to the edge, as long as the bead is high.
    Taper,
    /// Rounded down to the edge within one bead reach.
    Round,
}

/// One edge of a [`weld_body`] call, by record indices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    /// The edge's index in the body's record.
    pub edge: usize,
    /// The two faces the bead lies between (record indices, the first leg's first), else the
    /// edge's two faces; an edge with more than two faces needs them ([`inside_corners`]).
    pub faces: Option<[usize; 2]>,
    /// The bead's size on this edge.
    pub size: Size,
}

/// One weld's beads along `runs` of `body` (its record order `order`), as one body: each with
/// the profile `sagitta` (the arc's height over the chord between the toes: `> 0` convex, `< 0`
/// concave, `0` flat), along the spans `spans` of each edge (fractions of its length from the
/// start of its curve, in order; none: the whole edge) with `ends` at each span's start and
/// end. The one entry point ([`bead_body`]) builds it, on a copy, so `body` is left as it was,
/// built or refused.
///
/// # Errors
/// [`Error::Argument`] for no runs, a sagitta or a span end not finite, an edge or face index
/// past the record, a leg or a throat not finite, positive and at most [`MAX_SIZE`] (a throat's
/// legs too); the kernel's refusals as [`beads`] gives them ([`Error::TooLarge`] with the size
/// that builds, [`Error::NoRoom`], [`Error::BlendFailed`], [`Error::Refused`]).
pub fn weld_body(
    body: &Body,
    order: &Order,
    runs: &[Run],
    sagitta: f64,
    spans: &[[f64; 2]],
    ends: [End; 2],
) -> Result<Body> {
    let ok = |l: f64| l.is_finite() && l > 0.0 && l <= MAX_SIZE;
    let sized = |r: &Run| match r.size {
        Size::Legs(legs) => legs.into_iter().all(ok),
        Size::Throat(a) => ok(a),
    };
    if runs.is_empty()
        || !sagitta.is_finite()
        || !runs.iter().all(sized)
        || !spans.iter().flatten().all(|v| v.is_finite())
    {
        return Err(Error::Argument);
    }
    // the order's ids name the faces and edges of the copy it maps to, not of `body` itself
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("weld_body", &copy, |k, b| {
        let (mut edges, mut sizes, mut pairs) = (Vec::new(), Vec::new(), Vec::new());
        for r in runs {
            let Some(&e) = mapped.edges.get(r.edge) else {
                return Ok(Err(Error::Argument));
            };
            let pair = match r.faces {
                Some([f, g]) => match (mapped.faces.get(f), mapped.faces.get(g)) {
                    (Some(&f), Some(&g)) => Some([f, g]),
                    _ => return Ok(Err(Error::Argument)),
                },
                None => None,
            };
            let legs = match r.size {
                Size::Legs(legs) => legs,
                Size::Throat(a) => {
                    let angle = match solidcore::blend::weld_bead::pair_angle(k, b, e, pair) {
                        Ok(angle) => angle,
                        Err(e) => return refused(k, b, e).map(Err),
                    };
                    let leg = equal_legs_for_throat(a, angle, sagitta);
                    if !ok(leg) {
                        return Ok(Err(Error::Argument));
                    }
                    [leg; 2]
                }
            };
            edges.push(e);
            sizes.push(ChamferSize::Distances(legs));
            pairs.push(pair);
        }
        let mut along = Vec::new();
        for &[from, to] in spans {
            match BeadSpan::new(from, to) {
                Ok(span) => along.push(span),
                Err(_) => return Ok(Err(Error::Argument)),
            }
        }
        let end = |e: End| match e {
            End::Square => BeadEnd::Square,
            End::Taper => BeadEnd::Taper,
            End::Round => BeadEnd::Round,
        };
        let bead = match bead_body(k, b, &edges, &sizes, sagitta, &pairs, &along, ends.map(end)) {
            Ok(bead) => bead,
            Err(e) => return refused(k, b, e).map(Err),
        };
        Ok(finish_under(k, bead, Expect::SOLID, Contract::Closed)?
            .map(|(bead, proof)| Body::held(bead, proof)))
    })?
}

/// The inside corners a bead can lie in at record edge `edge` of `body` (record order `order`):
/// pairs of record face indices, as [`solidcore::blend::weld_bead::inside_corners`] gives them (each pair
/// in the record's face order, the corners in the order of their first face): one on an edge
/// between two faces in an inside corner, none on an outside or tangent edge, two on a T of
/// sheets.
///
/// # Errors
/// [`Error::Argument`] for an edge index past the record; the kernel's other errors, a failed
/// read of the edge or of one of its faces among them.
pub fn inside_corners(body: &Body, order: &Order, edge: usize) -> Result<Vec<[usize; 2]>> {
    // the order's ids name the faces and edges of the copy it maps to, not of `body` itself
    let (copy, mapped) = body.copy_with_order(order)?;
    let e = mapped.edges.get(edge).copied().ok_or(Error::Argument)?;
    with_body("inside_corners", &copy, |k, b| {
        let corners = solidcore::blend::weld_bead::inside_corners(k, b, e)?;
        let mut indexed = Vec::new();
        for [f, g] in corners {
            match (
                mapped.faces.iter().position(|x| *x == f),
                mapped.faces.iter().position(|x| *x == g),
            ) {
                (Some(f), Some(g)) => indexed.push([f, g]),
                _ => return Ok(Err(Error::Argument)),
            }
        }
        Ok(Ok(indexed))
    })?
}

/// The angle (radians) between the two faces a bead on record edge `edge` of `body` (record
/// order `order`) lies between, `faces` (record indices) when given, else the edge's two, at the
/// middle of the edge ([`solidcore::blend::weld_bead::pair_angle`]).
///
/// # Errors
/// [`Error::Argument`] for an index past the record; [`Error::Refused`] for faces that bound no
/// inside corner of the edge ([`beads`]); the kernel's other errors.
pub fn pair_angle(
    body: &Body,
    order: &Order,
    edge: usize,
    faces: Option<[usize; 2]>,
) -> Result<f64> {
    let (copy, mapped) = body.copy_with_order(order)?;
    let e = mapped.edges.get(edge).copied().ok_or(Error::Argument)?;
    let pair = match faces {
        Some([f, g]) => match (mapped.faces.get(f), mapped.faces.get(g)) {
            (Some(&f), Some(&g)) => Some([f, g]),
            _ => return Err(Error::Argument),
        },
        None => None,
    };
    with_body("pair_angle", &copy, |k, b| {
        Ok(
            match solidcore::blend::weld_bead::pair_angle(k, b, e, pair) {
                Ok(angle) => Ok(angle),
                Err(e) => Err(refused(k, b, e)?),
            },
        )
    })?
}

/// The kernel's refusal `e` of the beads on `b` as ops': a leg or a sagitta too large with
/// the size that builds, its edge's middle and the point the kernel names on the limiting
/// face; a failure the kernel states in words with its statement ([`crate::blend::failure`]);
/// any other error as it is.
fn refused(k: &Kernel, b: &Brep, e: SolidError) -> solidcore::Result<Error> {
    if let Some(fit) = e.fit() {
        let kind = match fit.measure {
            FitMeasure::Leg => Some(FitKind::Leg),
            FitMeasure::Sagitta => Some(FitKind::Sagitta),
            _ => None,
        };
        if let Some(kind) = kind {
            // no size builds: nothing to retry with
            if !fit.size.is_finite() || fit.size <= 0.0 {
                return Ok(Error::NoRoom);
            }
            let site = e.site();
            let edge = fit.edge.or_else(|| site.and_then(|s| s.edge));
            let too_large = Error::TooLarge {
                size: fit.size,
                kind,
                at: None,
                face: site.and_then(|s| s.face.and(s.at)).map(|p| [p.x, p.y, p.z]),
                why: None,
            };
            return sized_on(k, b, edge.map(TargetEdge::id), too_large);
        }
    }
    crate::blend::failure(&e).ok_or(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::blend::fillet_executive::NoRoomReason;
    use solidcore::error::blend::BlendFailure;
    use solidcore::error::{Failure, Fit};
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::Point3;

    /// A fit of 0 (the kernel's "no size builds") is no room, not a size to retry with: a
    /// face narrower than its own tolerance is not a part a test can build, so the refusal is
    /// made as the kernel makes it.
    #[test]
    fn a_fit_of_zero_is_no_room() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        for (reason, measure) in [
            (NoRoomReason::LegPastFace, FitMeasure::Leg),
            (NoRoomReason::BeadCutsFace, FitMeasure::Sagitta),
        ] {
            for size in [0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let e = Failure::new("test", BlendFailure::NoRoom(reason))
                    .with_fit(Fit::new(size, measure, None))
                    .into_error();
                assert!(
                    matches!(refused(&k, &b, e), Ok(Error::NoRoom)),
                    "{measure:?} {size}"
                );
            }
        }
    }
}
