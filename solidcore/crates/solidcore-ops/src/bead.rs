//! Beads laid along joints, a body of their own per part (#15130): the bead an application's
//! welds, sealant and glue share. The kernel builds them through its one entry point
//! ([`bead_body`](solidcore::blend::weld_bead::bead_body)), which picks the build from the
//! geometry (the exact planar bead for a straight edge between two planes, the foot blend
//! otherwise); ops picks the joints' entities, makes one kernel call per body, on a copy of
//! it, and gives the refusals as [`Error`]s. The parts are never changed or merged into.
//!
//! A joint is an edge of one body, sized by its two legs, on a solid or a sheet; one sagitta
//! gives every bead of a call its profile (one call, one weld). [`weld_body`] lays one weld's
//! beads along edges of one body as one body, each sized by its legs or its throat, along spans
//! of its edge with square, tapered or rounded ends, the faces and edges named by their record
//! indices; [`inside_corners`] and [`pair_angle`] read the corners an edge has and the angle of
//! one.

use solidcore::blend::foot_blend::{foot_end, FootBlend};
/// How two beads round an outside corner meet ([`beads_with`]): the kernel's.
pub use solidcore::blend::weld_bead::OutsideCorner;
/// How each outside corner meets, single corners picked ([`weld_body_within`]): the kernel's.
pub use solidcore::blend::weld_bead::OutsideCorners;
use solidcore::blend::weld_bead::{
    angle_at_share, bead_body_with, bead_body_within, bead_stretches, beads_among_within,
    built_middle_angle, joint_stretches, joints_found_between, longest_middle,
    span_lengths as span_lengths_on, BeadEnd, BeadJoint, BeadNotice,
};

/// An outside corner of two beads as built, read when asked ([`OutsideCorners::read`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerRead {
    /// The corner's point.
    pub at: [f64; 3],
    /// Mitred; else wrapped.
    pub mitred: bool,
    /// A mitre builds here (a wrap builds wherever a mitre does).
    pub mitre_builds: bool,
}

/// The outside corners the kernel read back among its `notices`.
fn corner_reads(notices: &[BeadNotice]) -> Vec<CornerRead> {
    notices
        .iter()
        .filter_map(|n| match *n {
            BeadNotice::OutsideCorner {
                at,
                mitred,
                mitre_builds,
            } => Some(CornerRead {
                at: [at.x, at.y, at.z],
                mitred,
                mitre_builds,
            }),
            BeadNotice::WrapOnLeaningWalls { .. } | BeadNotice::ToeNotProved { .. } => None,
        })
        .collect()
}

/// What [`weld_among_within`] gives: the weld's body, where its beads stop, its outside corners
/// read back and its toes not proved on their faces.
pub type BuiltAmong = (Body, Vec<PlacedStop>, Vec<CornerRead>, Vec<ToeUnproved>);

/// The toes among the kernel's `notices` not proved on their faces, each with the call's index of
/// its joint, which `joint` gives for the kernel's.
fn toes_unproved(notices: &[BeadNotice], joint: impl Fn(usize) -> usize) -> Vec<ToeUnproved> {
    notices
        .iter()
        .filter_map(|n| match *n {
            BeadNotice::ToeNotProved { joint: own, at } => Some(ToeUnproved {
                joint: joint(own),
                at: at.map(|p| [p.x, p.y, p.z]),
            }),
            BeadNotice::OutsideCorner { .. } | BeadNotice::WrapOnLeaningWalls { .. } => None,
        })
        .collect()
}
/// Where a bead builds along its edge and how it stops ([`run_stretches`]): the kernel's.
pub use solidcore::blend::weld_bead::{BeadStop, BeadStretch, StopCause};
use solidcore::curve::curve::Curve;
use solidcore::curve::line::Line;
use solidcore::error::{FitMeasure, TargetEdge};
use solidcore::surface::procedural_blend::bead::{
    half_fit_at_throats, legs_for_throat, planar_half_bound, throat_of, BeadDefinition,
    BeadFaceExt, BeadSpan,
};
use solidcore::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use solidcore::topology::face::p2 as face_p2;
use solidcore::topology::FaceId;
use solidcore::{Brep, Kernel, Point3, SolidError};
/// A bead's face: one arc at a sagitta, or two halves meeting at the chord's middle, each at
/// its own sagitta ([`weld_body`], [`weld_among`], [`legs_and_throat`]): the kernel's.
pub use solidcore_weld_values::BeadFace;
/// A bead's plain values (`solidcore-weld-values`), named here as before.
pub use solidcore_weld_values::{
    AngleRange, Between, CutShort, End, HoleUnder, JointRead, Meet, MeetRead, Placed, PlacedStop,
    Run, Size, ToeUnproved,
};

use crate::blend::{sized_on, MAX_SIZE};
use crate::body::{finish_under, Body, Contract, Expect};
use crate::session::{measure_body, run_on, with_body};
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
    beads_with(bodies, joints, sagitta, OutsideCorner::default())
}

/// [`beads`] with two beads round an outside corner meeting as `corner` asks: wrapped round it
/// (the default) or mitred to a sharp point ([`OutsideCorner`]).
///
/// # Errors
/// Those of [`beads`].
pub fn beads_with(
    bodies: &[&Body],
    joints: &[Joint],
    sagitta: f64,
    corner: OutsideCorner,
) -> Result<Vec<Body>> {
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
        match measure_body("beads", body, |k, b| on_body(k, b, &on, sagitta, corner))? {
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
    corner: OutsideCorner,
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
    let bead = match bead_body_with(k, b, &edges, &sizes, sagitta, &pairs, &[], square, corner) {
        Ok(bead) => bead,
        Err(e) => return refused(k, b, e).map(Err),
    };
    Ok(finish_under(k, bead, Expect::SOLID, Contract::Closed)?
        .map(|(bead, proof)| Body::held(bead, proof)))
}

/// One weld's beads along `runs` of `body` (its record order `order`), as one body: each with
/// the face `face` (one arc at its height over the chord between the toes, a sagitta: `> 0`
/// convex, `< 0` concave, `0` flat; or two halves, each its own sagitta over its half of the
/// chord, the first half at the first leg's toe: [`BeadFace`]), along the spans `spans` of each
/// edge (fractions of its length from the
/// start of its curve, in order; none: the whole edge) with `ends` at each span's start and
/// end. The one entry point ([`bead_body`](solidcore::blend::weld_bead::bead_body)) builds it,
/// on a copy, so `body` is left as it was, built or refused.
///
/// # Errors
/// [`Error::Argument`] for no runs, a sagitta or a span end not finite, an edge or face index
/// past the record, a leg or a throat not finite, positive and at most [`MAX_SIZE`] (a throat's
/// legs too); the kernel's refusals as [`beads`] gives them ([`Error::TooLarge`] with the size
/// that builds, a half's naming that half, [`Error::NoRoom`], [`Error::BlendFailed`],
/// [`Error::Refused`]).
pub fn weld_body(
    body: &Body,
    order: &Order,
    runs: &[Run],
    face: impl Into<BeadFace>,
    spans: &[[f64; 2]],
    ends: [End; 2],
) -> Result<Body> {
    weld_body_within(
        body,
        order,
        runs,
        face,
        spans,
        &[],
        ends,
        OutsideCorner::default(),
    )
    .map(|(bead, ..)| bead)
}

/// [`weld_body`] with each run's bead only within stretches of its edge (#24180 W20: a fillet
/// weld round a tube on a tube stops where the angle between the faces passes its limit,
/// [`run_stretches`]): `within` is one per run, or empty; each the run's stretches,
/// fractions of its edge's length as `spans` are (`None`: the whole edge). The weld's spans are
/// cut to them, a span cut ending in `ends` as any span's end does; a run whose stretches hold
/// none of the weld builds nothing. Two beads round an outside corner meet as `corner` asks
/// ([`beads_with`]), each corner as asked for it; with the bead, its outside corners of two
/// beads where `corner` asks to read them ([`CornerRead`]), and each place where a run's toe
/// is not proved on its face, the bead built all the same ([`ToeUnproved`]).
///
/// # Errors
/// Those of [`weld_body`]; [`Error::Argument`] for `within` neither empty nor one per run, or a
/// stretch's end not finite; the kernel's refusal of stretches out of order or outside the edge,
/// or that leave no run any of the weld ([`Error::Refused`]).
pub fn weld_body_within(
    body: &Body,
    order: &Order,
    runs: &[Run],
    face: impl Into<BeadFace>,
    spans: &[[f64; 2]],
    within: &[Option<Vec<[f64; 2]>>],
    ends: [End; 2],
    corner: impl Into<OutsideCorners>,
) -> Result<(Body, Vec<CornerRead>, Vec<ToeUnproved>)> {
    let corner = corner.into();
    let face = face.into();
    let ok = |l: f64| l.is_finite() && l > 0.0 && l <= MAX_SIZE;
    let sized = |r: &Run| match r.size {
        Size::Legs(legs) => legs.into_iter().all(ok),
        Size::Throat(a) => ok(a),
        // A size this version does not know.
        _ => false,
    };
    if runs.is_empty()
        || face.check().is_err()
        || !runs.iter().all(sized)
        || !spans.iter().flatten().all(|v| v.is_finite())
        || !(within.is_empty() || within.len() == runs.len())
        || !within
            .iter()
            .flatten()
            .flatten()
            .flatten()
            .all(|v| v.is_finite())
    {
        return Err(Error::Argument);
    }
    // the order's ids name the faces and edges of the copy it maps to, not of `body` itself
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("weld_body", &copy, |k, b| {
        let (mut edges, mut sizes, mut pairs) = (Vec::new(), Vec::new(), Vec::new());
        let mut throats = Vec::new();
        for (i, r) in runs.iter().enumerate() {
            let Some(&e) = mapped.edges.get(r.edge) else {
                return Ok(Err(Error::Argument));
            };
            // a throat's legs where its bead is built: its longest stretch (#28999 review)
            let at = within
                .get(i)
                .and_then(Option::as_deref)
                .and_then(longest_middle);
            let pair = match r.faces {
                Some([f, g]) => match (mapped.faces.get(f), mapped.faces.get(g)) {
                    (Some(&f), Some(&g)) => Some([f, g]),
                    _ => return Ok(Err(Error::Argument)),
                },
                None => None,
            };
            let (legs, throat) = match run_legs(k, b, e, pair, r.size, face, at)? {
                Ok(found) => found,
                Err(e) => return Ok(Err(e)),
            };
            throats.push(throat);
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
        let [Some(e0), Some(e1)] = ends.map(bead_end) else {
            return Ok(Err(Error::Argument));
        };
        let bead_ends = [e0, e1];
        let (bead, notices) = match bead_body_within(
            k,
            b,
            &edges,
            &sizes,
            face,
            &pairs,
            &along,
            within,
            bead_ends,
            corner.clone(),
        ) {
            Ok(built) => built,
            Err(e) => {
                // the throat that fits, within the same stretches
                let fit = throat_fit(face, &sizes, &throats, &e, |face, sizes| {
                    bead_body_within(
                        k,
                        b,
                        &edges,
                        sizes,
                        face,
                        &pairs,
                        &along,
                        within,
                        bead_ends,
                        corner.clone(),
                    )
                    .map(drop)
                });
                return refused_at_throat(k, b, e, fit).map(Err);
            }
        };
        let reads = corner_reads(&notices);
        let toes = toes_unproved(&notices, |joint| joint);
        Ok(finish_under(k, bead, Expect::SOLID, Contract::Closed)?
            .map(|(bead, proof)| (Body::held(bead, proof), reads, toes)))
    })?
}

/// One weld's beads along `joints` among the separate parts `parts` (each with its record order),
/// as one body: edges of one part ([`Placed::Run`]) and joints between two parts
/// ([`Placed::Between`]), joined where their ends meet, with the face `face`, the spans and the
/// ends of [`weld_body`] (the kernel's `beads_among`). It is built on copies, so every part is
/// left as it was, built or refused.
///
/// # Errors
/// [`Error::Argument`] for no joints, a part listed twice, a part, edge or face index past its
/// list, and the numbers [`weld_body`] refuses; the kernel's refusals as [`weld_body`] gives them
/// (a joint whose line does not lie on both its faces, or whose faces do not meet in an inside
/// corner along it, among them).
pub fn weld_among(
    parts: &[(&Body, &Order)],
    joints: &[Placed],
    face: impl Into<BeadFace>,
    spans: &[[f64; 2]],
    ends: [End; 2],
) -> Result<Body> {
    Ok(weld_among_within(
        parts,
        joints,
        face,
        spans,
        ends,
        &[],
        OutsideCorner::default(),
    )?
    .0)
}

/// [`weld_among`] with the beads of chosen joints stopping where a fillet weld does (#24180 W20:
/// round a branch tube on a main tube, two parts): `stops` is one per placed joint, or empty;
/// `Some(max_angle)` (radians) has each of that joint's joints of the kernel's built only where
/// the angle between its faces is at most `max_angle` and both toes at the legs it is built with
/// (a throat's as [`weld_among`] reads it) lie on their faces, as [`run_stretches`] says for one
/// part (the kernel's `joint_stretches`), with the stops, in the joints' order. A joint past the
/// angle all along is left out; one whose toes are off all along is built whole, so refused as
/// the build refuses a leg past its face, with the size that fits. Two beads round an outside
/// corner meet as `corner` asks ([`beads_with`]), each corner as asked for it, and the outside
/// corners of two beads come back too where `corner` asks to read them ([`CornerRead`]), and each
/// place where a toe of a joint along a part's edge is not proved on its face ([`ToeUnproved`]).
///
/// # Errors
/// Those of [`weld_among`]; [`Error::Argument`] for `stops` neither empty nor one per placed
/// joint, or a limit that is not finite; the kernel's refusal of a weld whose joints are all past
/// the angle ([`Error::Refused`]).
pub fn weld_among_within(
    parts: &[(&Body, &Order)],
    joints: &[Placed],
    face: impl Into<BeadFace>,
    spans: &[[f64; 2]],
    ends: [End; 2],
    stops: &[Option<f64>],
    corner: impl Into<OutsideCorners>,
) -> Result<BuiltAmong> {
    weld_among_along(parts, joints, face, spans, ends, stops, &[], corner)
}

/// [`weld_among_within`] with each placed joint's bead only within stretches of its own
/// (#24180 W10: a row of lengths laid over several joints meeting end to end, [`chain`]):
/// `own_stretches` is one per placed joint, or empty; each its stretches, fractions of each of its
/// kernel joints alike as `spans` are, in order and not overlapping (`None`: the whole joint;
/// empty: none of it). Where a joint also stops, it is built where both allow.
///
/// # Errors
/// Those of [`weld_among_within`]; [`Error::Argument`] for `own_stretches` neither empty nor one per
/// placed joint, or a stretch's end not finite.
pub fn weld_among_along(
    parts: &[(&Body, &Order)],
    joints: &[Placed],
    face: impl Into<BeadFace>,
    spans: &[[f64; 2]],
    ends: [End; 2],
    stops: &[Option<f64>],
    own_stretches: &[Option<Vec<[f64; 2]>>],
    corner: impl Into<OutsideCorners>,
) -> Result<BuiltAmong> {
    let corner = corner.into();
    if !(stops.is_empty() || stops.len() == joints.len())
        || !stops.iter().flatten().all(|a| a.is_finite())
        || !(own_stretches.is_empty() || own_stretches.len() == joints.len())
        || !own_stretches
            .iter()
            .flatten()
            .flatten()
            .flatten()
            .all(|v| v.is_finite())
    {
        return Err(Error::Argument);
    }
    let face = face.into();
    if !(stops.is_empty() || stops.len() == joints.len())
        || !stops.iter().flatten().all(|a| a.is_finite())
    {
        return Err(Error::Argument);
    }
    let ok = |l: f64| l.is_finite() && l > 0.0 && l <= MAX_SIZE;
    let sized = |s: Size| match s {
        Size::Legs(legs) => legs.into_iter().all(ok),
        Size::Throat(a) => ok(a),
        // A size this version does not know.
        _ => false,
    };
    let distinct = parts
        .iter()
        .enumerate()
        .all(|(i, (a, _))| !parts.iter().skip(i + 1).any(|(b, _)| std::ptr::eq(*a, *b)));
    let valid = |j: &Placed| match *j {
        Placed::Run { part, run } => part < parts.len() && sized(run.size),
        Placed::Between(b) => {
            b.parts.iter().all(|&p| p < parts.len())
                && sized(b.size)
                && b.line.iter().flatten().all(|v| v.is_finite())
        }
        Placed::Meet(m) => m.parts.iter().all(|&p| p < parts.len()) && sized(m.size),
        // A joint this version does not know.
        _ => false,
    };
    if joints.is_empty()
        || !distinct
        || face.check().is_err()
        || !joints.iter().all(valid)
        || !spans.iter().flatten().all(|v| v.is_finite())
    {
        return Err(Error::Argument);
    }
    // the orders' ids name the faces and edges of the copies they map to
    let mut copies = Vec::with_capacity(parts.len());
    for &(body, order) in parts {
        copies.push(body.copy_with_order(order)?);
    }
    let inputs: Vec<(&'static str, &Body)> = copies.iter().map(|(c, _)| ("part", c)).collect();
    run_on("weld_among", &inputs, |k| {
        let mut guards: Vec<_> = copies.iter().map(|(c, _)| c.lock()).collect();
        let mut refs: Vec<&mut Brep> = guards.iter_mut().map(|g| &mut **g).collect();
        // each kernel joint's placed joint
        let (placed, sizes, throats, origin) = match place(k, &copies, &refs, joints, face, stops)?
        {
            Ok(placed) => placed,
            Err(e) => return Ok(Err(e)),
        };
        let mut along = Vec::new();
        for &[from, to] in spans {
            match BeadSpan::new(from, to) {
                Ok(span) => along.push(span),
                Err(_) => return Ok(Err(Error::Argument)),
            }
        }
        // each kernel joint's stretches where its placed joint asks for stops
        let (mut within, mut told) = (Vec::new(), Vec::new());
        if !stops.is_empty() {
            for ((joint, size), &index) in placed.iter().zip(&sizes).zip(&origin) {
                let (Some(max_angle), ChamferSize::Distances(legs)) =
                    (stops.get(index).copied().flatten(), *size)
                else {
                    within.push(None);
                    continue;
                };
                // a refusal on an edge names its own part's edge
                let refuse = |e: SolidError| match joint {
                    BeadJoint::Edge { body, .. } => match refs.get(*body) {
                        Some(b) => refused(k, b, e).map(Err),
                        None => Ok(Err(Error::Argument)),
                    },
                    BeadJoint::Faces { .. } => first_refused(k, &refs, e),
                };
                let found = match joint_stretches(k, &refs, joint, max_angle, Some(legs)) {
                    Ok(found) => found,
                    Err(e) => return refuse(e),
                };
                if found.is_empty() {
                    // past the angle all along: left out; toes off all along: built whole, so
                    // refused with the size that fits
                    match joint_stretches(k, &refs, joint, max_angle, None) {
                        Ok(by_angle) if by_angle.is_empty() => {
                            told.push(PlacedStop {
                                placed: index,
                                at: None,
                                stop: BeadStop {
                                    angle: max_angle,
                                    cause: StopCause::Angle,
                                },
                            });
                            within.push(Some(Vec::new()));
                        }
                        Ok(_) => within.push(None),
                        Err(e) => return refuse(e),
                    }
                    continue;
                }
                for s in &found {
                    for (&at, stop) in s.span.iter().zip(s.stops) {
                        if let Some(stop) = stop {
                            told.push(PlacedStop {
                                placed: index,
                                at: Some(at),
                                stop,
                            });
                        }
                    }
                }
                within.push(Some(found.iter().map(|s| s.span).collect()));
            }
        }
        // each kernel joint's own stretches, its placed joint's, within its stops' where both
        if !own_stretches.is_empty() {
            within = origin
                .iter()
                .enumerate()
                .map(|(i, &index)| {
                    let own = own_stretches.get(index).cloned().flatten();
                    match (within.get(i).cloned().flatten(), own) {
                        (Some(stop), Some(own)) => Some(overlap(&stop, &own)),
                        (stop, own) => stop.or(own),
                    }
                })
                .collect();
        }
        let [Some(e0), Some(e1)] = ends.map(bead_end) else {
            return Ok(Err(Error::Argument));
        };
        let bead_ends = [e0, e1];
        let (bead, notices) = match beads_among_within(
            k,
            &mut refs,
            &placed,
            &sizes,
            face,
            &along,
            &within,
            bead_ends,
            corner.clone(),
        ) {
            Ok(built) => built,
            Err(e) => {
                // the retries keep the stretches found at the legs asked
                let fit = throat_fit(face, &sizes, &throats, &e, |face, sizes| {
                    beads_among_within(
                        k,
                        &mut refs,
                        &placed,
                        sizes,
                        face,
                        &along,
                        &within,
                        bead_ends,
                        corner.clone(),
                    )
                    .map(drop)
                });
                return match refs.first() {
                    Some(b) => refused_at_throat(k, b, e, fit).map(Err),
                    None => Ok(Err(Error::Argument)),
                };
            }
        };
        let reads = corner_reads(&notices);
        let toes = toes_unproved(&notices, |i| origin.get(i).copied().unwrap_or(i));
        Ok(finish_under(k, bead, Expect::SOLID, Contract::Closed)?
            .map(|(bead, proof)| (Body::held(bead, proof), told, reads, toes)))
    })?
}

/// The piece round an outside corner between two beads laid apart ([`weld_among`]), each a joint
/// with its own size and face: its section grows round the corner from the first bead's end to the
/// second's, and its two flat ends are the beads' own (the kernel's `corner_between`). `round`
/// is the face that rounds the corner off, a cylinder (its part's place in `parts`, its record
/// index), or none where the joints meet in a sharp corner; each bead ends where its wall does.
/// The beads are not built or read, and every part is left as it was.
///
/// # Errors
/// [`Error::Argument`] for a part listed twice, a part, edge or face index past its list, and the
/// numbers [`weld_body`] refuses; [`Error::Refused`] for beads with no one end each at the corner,
/// a `round` that is not a cylinder and an arc that turns near a half circle;
/// [`Error::BlendFailed`] for a corner not built: not an outside corner of two beads on one plane,
/// a leaning wall at a rounded one, a face of two halves beside an arc, a concave face that would
/// cut into the parts ([`weld_among`] names the size that fits); the kernel's other errors.
pub fn corner_between(
    parts: &[(&Body, &Order)],
    beads: [(Placed, BeadFace); 2],
    round: Option<[usize; 2]>,
) -> Result<Body> {
    use solidcore::blend::weld_bead::{corner_between as corner_piece, CornerBead};
    let distinct = parts
        .iter()
        .enumerate()
        .all(|(i, (a, _))| !parts.iter().skip(i + 1).any(|(b, _)| std::ptr::eq(*a, *b)));
    if !distinct || beads.iter().any(|(_, face)| face.check().is_err()) {
        return Err(Error::Argument);
    }
    // the orders' ids name the faces and edges of the copies they map to
    let mut copies = Vec::with_capacity(parts.len());
    for &(body, order) in parts {
        copies.push(body.copy_with_order(order)?);
    }
    let round = match round {
        None => None,
        Some([part, face]) => {
            let found = copies.get(part).and_then(|(_, o)| o.faces.get(face));
            Some((part, *found.ok_or(Error::Argument)?))
        }
    };
    let inputs: Vec<(&'static str, &Body)> = copies.iter().map(|(c, _)| ("part", c)).collect();
    run_on("corner_between", &inputs, |k| {
        let mut guards: Vec<_> = copies.iter().map(|(c, _)| c.lock()).collect();
        let refs: Vec<&mut Brep> = guards.iter_mut().map(|g| &mut **g).collect();
        let mut found = Vec::with_capacity(beads.len());
        for (joint, face) in beads {
            match place(k, &copies, &refs, &[joint], face, &[])? {
                Ok((joints, sizes, ..)) => found.push((joints, sizes, face)),
                Err(e) => return Ok(Err(e)),
            }
        }
        let [(joints_a, sizes_a, face_a), (joints_b, sizes_b, face_b)] = &found[..] else {
            return Ok(Err(Error::Argument));
        };
        let (Some(&ChamferSize::Distances(legs_a)), Some(&ChamferSize::Distances(legs_b))) =
            (sizes_a.first(), sizes_b.first())
        else {
            return Ok(Err(Error::Argument));
        };
        let ends = [
            CornerBead {
                joints: joints_a,
                legs: legs_a,
                face: *face_a,
            },
            CornerBead {
                joints: joints_b,
                legs: legs_b,
                face: *face_b,
            },
        ];
        let piece = match corner_piece(k, &refs, ends, round) {
            Ok(piece) => piece,
            Err(e) => return first_refused(k, &refs, e),
        };
        Ok(finish_under(k, piece, Expect::SOLID, Contract::Closed)?
            .map(|(piece, proof)| Body::held(piece, proof)))
    })?
}

/// Where two lists of stretches, each in order and not overlapping, both lie, in order.
fn overlap(a: &[[f64; 2]], b: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for &[a0, a1] in a {
        for &[b0, b1] in b {
            let (from, to) = (a0.max(b0), a1.min(b1));
            if from < to {
                out.push([from, to]);
            }
        }
    }
    out.sort_by(|x, y| x[0].total_cmp(&y[0]));
    out
}

/// Joints meeting end to end as one path ([`chain`], #24180 W10).
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    /// Each joint's index in the call's lists, in the path's order, and whether the path runs
    /// against the joint's own direction (from its end to its start).
    pub order: Vec<(usize, bool)>,
    /// The path's length, its joints' together.
    pub length: f64,
    /// The path's start and end; the same point where it closes.
    pub ends: [[f64; 3]; 2],
}

/// The path joints with ends `ends` (each its start first) and lengths `lengths` make, each
/// meeting the next end to end within `reach`, through the first joint in its own direction.
/// `None` where they make no one path (a gap, a branch) or a length is not finite and positive.
pub fn chain(ends: &[[[f64; 3]; 2]], lengths: &[f64], reach: f64) -> Option<Chain> {
    if ends.is_empty()
        || ends.len() != lengths.len()
        || !lengths.iter().all(|l| l.is_finite() && *l > 0.0)
    {
        return None;
    }
    let near = |p: [f64; 3], q: [f64; 3]| {
        let d = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= reach * reach
    };
    // a joint's end where the path leaves it (`out`), else where it enters it
    let tip =
        |(j, back): (usize, bool), out: bool| ends.get(j).map(|e| e[usize::from(back != out)]);
    let mut order = vec![(0, false)];
    loop {
        let used: Vec<usize> = order.iter().map(|o| o.0).collect();
        // on from the path's end, then back from its start (a closed path has come round)
        let end = tip(*order.last()?, true)?;
        let start = tip(*order.first()?, false)?;
        let free = |p: [f64; 3]| {
            (0..ends.len()).filter(|j| !used.contains(j)).find_map(|j| {
                let e = ends.get(j)?;
                (near(e[0], p) || near(e[1], p)).then_some((j, e))
            })
        };
        if let Some((j, e)) = free(end) {
            order.push((j, !near(e[0], end)));
        } else if let Some((j, e)) = free(start) {
            order.insert(0, (j, !near(e[1], start)));
        } else {
            break;
        }
    }
    let ends = [tip(*order.first()?, false)?, tip(*order.last()?, true)?];
    (order.len() == lengths.len()).then(|| Chain {
        length: lengths.iter().sum(),
        ends,
        order,
    })
}

/// The shortest piece of a joint [`chain_stretches`] keeps (mm): a length ending at a corner
/// reaches the next joint by no more than rounding.
const LEAST_PIECE: f64 = 1e-3;

/// Each joint's share of `spans`, fractions of `chain`'s path from its start, in order: as
/// fractions of the joint from its own start, in order, one list per joint in the call's order
/// (empty where no span reaches it), for [`weld_among_along`]'s `along`; `lengths` as
/// [`chain`]'s.
pub fn chain_stretches(
    chain: &Chain,
    lengths: &[f64],
    spans: &[[f64; 2]],
) -> Vec<Option<Vec<[f64; 2]>>> {
    let mut out = vec![Some(Vec::new()); lengths.len()];
    let mut from = 0.0;
    for &(i, back) in &chain.order {
        let Some(&l) = lengths.get(i) else { continue };
        let mut mine: Vec<[f64; 2]> = spans
            .iter()
            .filter_map(|&[a, b]| {
                let a = (a * chain.length - from).max(0.0);
                let b = (b * chain.length - from).min(l);
                let own = if back {
                    [1.0 - b / l, 1.0 - a / l]
                } else {
                    [a / l, b / l]
                };
                (b - a > LEAST_PIECE).then_some(own)
            })
            .collect();
        if back {
            mine.reverse();
        }
        if let Some(slot) = out.get_mut(i) {
            *slot = Some(mine);
        }
        from += l;
    }
    out
}

/// Joint `i`'s points from where `chain`'s path enters it (`paths`: each joint's points from its
/// own start, [`MeetRead::points`]) with each point's share of the way along them (0 to 1).
fn chain_piece(paths: &[Vec<[f64; 3]>], i: usize, back: bool) -> Vec<([f64; 3], f64)> {
    let mut points = paths.get(i).cloned().unwrap_or_default();
    if back {
        points.reverse();
    }
    let mut run = vec![0.0];
    for w in points.windows(2) {
        let last = run.last().copied().unwrap_or(0.0);
        run.push(last + distance(w[0], w[1]));
    }
    let total = run.last().copied().unwrap_or(0.0);
    points
        .into_iter()
        .zip(run)
        .map(|(p, r)| (p, if total > 0.0 { r / total } else { 0.0 }))
        .collect()
}

fn distance(p: [f64; 3], q: [f64; 3]) -> f64 {
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
}

fn lerp(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// The point `at` (a fraction of `chain`'s path from its start) on the path, `paths` each
/// joint's points from its own start ([`MeetRead::points`]; its two ends at least) and `lengths`
/// as [`chain`]'s: on the line through the points of the joint it falls on, each joint's share
/// of the path its exact length.
pub fn chain_point(chain: &Chain, paths: &[Vec<[f64; 3]>], lengths: &[f64], at: f64) -> [f64; 3] {
    let mut left = at * chain.length;
    for &(i, back) in &chain.order {
        let Some(&l) = lengths.get(i) else {
            continue;
        };
        if left <= l {
            let t = (left / l).clamp(0.0, 1.0);
            let piece = chain_piece(paths, i, back);
            for w in piece.windows(2) {
                let ((a, ta), (b, tb)) = (w[0], w[1]);
                if t <= tb && tb > ta {
                    return lerp(a, b, ((t - ta) / (tb - ta)).clamp(0.0, 1.0));
                }
            }
            return piece.last().map_or(chain.ends[1], |&(p, _)| p);
        }
        left -= l;
    }
    chain.ends[1]
}

/// Where on `chain`'s path the point nearest `p` lies, as a fraction of the path from its start
/// (`paths` and `lengths` as [`chain_point`]'s): a saved point a closed path's lengths start
/// from (#24180 W10; a closed path has no end to start from).
pub fn chain_place(chain: &Chain, paths: &[Vec<[f64; 3]>], lengths: &[f64], p: [f64; 3]) -> f64 {
    let (mut best, mut place, mut from) = (f64::INFINITY, 0.0, 0.0);
    for &(i, back) in &chain.order {
        let Some(&l) = lengths.get(i) else {
            continue;
        };
        for w in chain_piece(paths, i, back).windows(2) {
            let ((a, ta), (b, tb)) = (w[0], w[1]);
            let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            let s = if dd > 0.0 {
                (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1] + (p[2] - a[2]) * d[2]) / dd)
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            let gap = distance(lerp(a, b, s), p);
            if gap < best {
                (best, place) = (gap, from + (ta + (tb - ta) * s) * l);
            }
        }
        from += l;
    }
    if chain.length > 0.0 {
        (place / chain.length).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The kernel's beads for `joints` among `copies` (`refs`, their B-reps), as [`weld_among`] builds
/// them: each joint's beads (a meet's every joint found), each bead's legs (a throat's from the
/// faces' angle at the bead's `face`), and each bead's index in `joints`.
fn place(
    k: &Kernel,
    copies: &[(Body, Order)],
    refs: &[&mut Brep],
    joints: &[Placed],
    face: BeadFace,
    stops: &[Option<f64>],
) -> solidcore::Result<Result<Placement>> {
    let ok = |l: f64| l.is_finite() && l > 0.0 && l <= MAX_SIZE;
    let mut from = Vec::with_capacity(joints.len());
    let mut placed = Vec::with_capacity(joints.len());
    let mut sizes = Vec::with_capacity(joints.len());
    let mut throats = Vec::with_capacity(joints.len());
    for (at, joint) in joints.iter().enumerate() {
        if let Placed::Meet(meet) = *joint {
            let found = match meet_joints(k, copies, refs, &meet) {
                Ok(found) => found,
                Err(e) => return first_refused(k, refs, e),
            };
            let Some((first, _)) = found.first() else {
                return first_refused(k, refs, no_meeting());
            };
            // where the bead stops, a throat's legs are read where it is built (#28999 review)
            let built = match stops.get(at).copied().flatten() {
                Some(limit) if matches!(meet.size, Size::Throat(_)) => {
                    let joints: Vec<BeadJoint> = found.iter().map(|(j, _)| j.clone()).collect();
                    match built_middle_angle(k, refs, &joints, limit) {
                        Ok(angle) => angle,
                        Err(e) => return first_refused(k, refs, e),
                    }
                }
                _ => None,
            };
            let (legs, throat) = match meet.size {
                Size::Legs(legs) => (legs, None),
                Size::Throat(a) => match built.map_or_else(|| angle_of(k, refs, first), Ok) {
                    Ok(angle) => (
                        [legs_for_throat(a, angle, face).unwrap_or(f64::NAN); 2],
                        Some((a, angle)),
                    ),
                    Err(e) => return first_refused(k, refs, e),
                },
                // A size this version does not know.
                _ => return Ok(Err(Error::Argument)),
            };
            if !legs.into_iter().all(ok) {
                return Ok(Err(Error::Argument));
            }
            sizes.extend(found.iter().map(|_| ChamferSize::Distances(legs)));
            throats.extend(found.iter().map(|_| throat));
            from.extend(found.iter().map(|_| at));
            placed.extend(found.into_iter().map(|(joint, _)| joint));
            continue;
        }
        let (bead_joint, size, throat) = match *joint {
            Placed::Run { part, run } => {
                let (Some((_, mapped)), Some(b)) = (copies.get(part), refs.get(part)) else {
                    return Ok(Err(Error::Argument));
                };
                let Some(&e) = mapped.edges.get(run.edge) else {
                    return Ok(Err(Error::Argument));
                };
                let pair = match run.faces {
                    Some([f, g]) => match (mapped.faces.get(f), mapped.faces.get(g)) {
                        (Some(&f), Some(&g)) => Some([f, g]),
                        _ => return Ok(Err(Error::Argument)),
                    },
                    None => None,
                };
                let (size, throat) = match run.size {
                    Size::Legs(legs) => (Size::Legs(legs), None),
                    Size::Throat(a) => {
                        // where the bead stops, the legs are read where it is built
                        let share = match stops.get(at).copied().flatten() {
                            Some(limit) => match built_share(k, b, e, pair, limit) {
                                Ok(share) => share,
                                Err(e) => return refused(k, b, e).map(Err),
                            },
                            None => None,
                        };
                        let read = match share {
                            Some(share) => FootBlend::of_edge(k, b, e, pair)
                                .and_then(|blend| angle_at_share(k, &blend, share)),
                            None => solidcore::blend::weld_bead::pair_angle(k, b, e, pair),
                        };
                        match read {
                            Ok(angle) => (
                                Size::Legs(
                                    [legs_for_throat(a, angle, face).unwrap_or(f64::NAN); 2],
                                ),
                                Some((a, angle)),
                            ),
                            Err(e) => return refused(k, b, e).map(Err),
                        }
                    }
                    // A size this version does not know.
                    _ => return Ok(Err(Error::Argument)),
                };
                (
                    BeadJoint::Edge {
                        body: part,
                        edge: e,
                        pair,
                    },
                    size,
                    throat,
                )
            }
            Placed::Between(between) => {
                let joint = match between_joint(copies, &between) {
                    Ok(j) => j,
                    Err(e) => return Ok(Err(e)),
                };
                let (size, throat) = match between.size {
                    Size::Legs(legs) => (Size::Legs(legs), None),
                    Size::Throat(a) => match angle_of(k, refs, &joint) {
                        Ok(angle) => (
                            Size::Legs([legs_for_throat(a, angle, face).unwrap_or(f64::NAN); 2]),
                            Some((a, angle)),
                        ),
                        Err(e) => return first_refused(k, refs, e),
                    },
                    // A size this version does not know.
                    _ => return Ok(Err(Error::Argument)),
                };
                (joint, size, throat)
            }
            Placed::Meet(_) => continue,
            // A joint this version does not know.
            _ => return Ok(Err(Error::Argument)),
        };
        let Size::Legs(legs) = size else {
            return Ok(Err(Error::Argument));
        };
        if !legs.into_iter().all(ok) {
            return Ok(Err(Error::Argument));
        }
        placed.push(bead_joint);
        sizes.push(ChamferSize::Distances(legs));
        throats.push(throat);
        from.push(at);
    }
    Ok(Ok((placed, sizes, throats, from)))
}

/// What [`place`] gives: the beads, their legs, each one's throat and the angle it was read at
/// (a throat given), and each one's index in the joints.
type Placement = (
    Vec<BeadJoint>,
    Vec<ChamferSize>,
    Vec<Option<(f64, f64)>>,
    Vec<usize>,
);

/// Which toes of the beads [`weld_among`] would build for `joints` among `parts` over `spans`
/// lie over a hole of their face (#24180 W19 item 2): one [`HoleUnder`] for each joint and part.
/// Parts with no face of more than one loop answer none at once, their joints not checked. The
/// parts are only read.
///
/// # Errors
/// [`Error::Argument`] for no joints, a span not usable (or out of order, or overlapping the
/// next), a size not usable, or an index past its list; the kernel's other errors. On parts with
/// no face of more than one loop the joints are not placed, so a joint's index or size is not
/// checked there: the spans always are.
pub fn holes_under(
    parts: &[(&Body, &Order)],
    joints: &[Placed],
    face: impl Into<BeadFace>,
    spans: &[[f64; 2]],
) -> Result<Vec<HoleUnder>> {
    let face = face.into();
    if joints.is_empty() || face.check().is_err() || !spans.iter().flatten().all(|v| v.is_finite())
    {
        return Err(Error::Argument);
    }
    // the spans checked as the build checks them (each usable, in order, none overlapping),
    // before any answer, so they are refused on any part; none is the whole joint
    let pairs: Vec<(f64, f64)> = spans.iter().map(|&[from, to]| (from, to)).collect();
    let along = if pairs.is_empty() {
        Vec::new()
    } else {
        BeadSpan::along(&pairs).map_err(|_| Error::Argument)?
    };
    // parts with no face of more than one loop have no hole: none, without finding the joints
    // (every fillet weld asks this); a face whose loops aren't read counts as one that may have
    let holed = parts.iter().any(|&(body, _)| {
        let b = body.lock();
        let any = b
            .faces()
            .ids()
            .any(|f| face_p2::loops(&b, f, false, None).map_or(true, |l| l.len() > 1));
        any
    });
    if !holed {
        return Ok(Vec::new());
    }
    let mut copies = Vec::with_capacity(parts.len());
    for &(body, order) in parts {
        copies.push(body.copy_with_order(order)?);
    }
    let inputs: Vec<(&'static str, &Body)> = copies.iter().map(|(c, _)| ("part", c)).collect();
    run_on("holes_under", &inputs, |k| {
        let mut guards: Vec<_> = copies.iter().map(|(c, _)| c.lock()).collect();
        let refs: Vec<&mut Brep> = guards.iter_mut().map(|g| &mut **g).collect();
        let (placed, sizes, _, from) = match place(k, &copies, &refs, joints, face, &[])? {
            Ok(placed) => placed,
            Err(e) => return Ok(Err(e)),
        };
        match solidcore::blend::weld_bead::holes_under(k, &refs, &placed, &sizes, &along) {
            Ok(found) => {
                let mut told: Vec<HoleUnder> = Vec::new();
                for (bead, part) in found {
                    let Some(&joint) = from.get(bead) else {
                        continue;
                    };
                    let hole = HoleUnder { joint, part };
                    if !told.contains(&hole) {
                        told.push(hole);
                    }
                }
                Ok(Ok(told))
            }
            Err(e) => first_refused(k, &refs, e),
        }
    })?
}

/// The angle (radians) between the two faces of `between` (record indices of `parts`), at the
/// middle of its line: the angle a throat's legs are read at, and a fillet face's width.
///
/// # Errors
/// [`Error::Argument`] for an index past its list or a line not finite; the kernel's refusal of a
/// line that does not lie on both faces or of faces that do not meet in an inside corner along it.
pub fn between_angle(parts: &[(&Body, &Order)], between: &Between) -> Result<f64> {
    if !between.line.iter().flatten().all(|v| v.is_finite()) {
        return Err(Error::Argument);
    }
    let mut copies = Vec::with_capacity(parts.len());
    for &(body, order) in parts {
        copies.push(body.copy_with_order(order)?);
    }
    let inputs: Vec<(&'static str, &Body)> = copies.iter().map(|(c, _)| ("part", c)).collect();
    run_on("between_angle", &inputs, |k| {
        let mut guards: Vec<_> = copies.iter().map(|(c, _)| c.lock()).collect();
        let refs: Vec<&mut Brep> = guards.iter_mut().map(|g| &mut **g).collect();
        let joint = match between_joint(&copies, between) {
            Ok(j) => j,
            Err(e) => return Ok(Err(e)),
        };
        match angle_of(k, &refs, &joint) {
            Ok(angle) => Ok(Ok(angle)),
            Err(e) => first_refused(k, &refs, e),
        }
    })?
}

/// The angle (radians) between the two faces of `meet` at the middle of the first joint found
/// between them ([`Meet`]), or `None` where they meet along no edge of either.
///
/// # Errors
/// [`Error::Argument`] for an index past its list; the kernel's other errors.
pub fn meet_angle(parts: &[(&Body, &Order)], meet: &Meet) -> Result<Option<f64>> {
    Ok(meet_read(parts, meet)?.map(|read| read.angle))
}

/// How many stretches the joints `each` make, joints whose ends meet within `reach` one stretch
/// (a ring of arcs, or an edge split by a vertex, is one), and their length in all: a joint in
/// more than one stretch stops at a gap and restarts past it (#24180 W19).
pub fn stretches(each: &[JointRead], reach: f64) -> (usize, f64) {
    let ends: Vec<[[f64; 3]; 2]> = each.iter().map(|j| j.ends).collect();
    let lengths: Vec<f64> = each.iter().map(|j| j.length).collect();
    cad_geom::chain::stretches(&ends, &lengths, reach)
}

/// The kernel's `FootBlend::angle_range` as an [`AngleRange`].
fn angle_range_of([(least, at_least), (most, at_most)]: [(f64, Point3); 2]) -> AngleRange {
    AngleRange {
        least: (least, array_of(at_least)),
        most: (most, array_of(at_most)),
    }
}

/// Both ranges in one.
fn joined_range(a: AngleRange, b: AngleRange) -> AngleRange {
    AngleRange {
        least: if b.least.0 < a.least.0 {
            b.least
        } else {
            a.least
        },
        most: if b.most.0 > a.most.0 { b.most } else { a.most },
    }
}

/// The angle of `meet` ([`meet_angle`]), its first joint's ends and length, and the joints of it
/// cut short where a part ends, or `None` where the faces meet along no edge of either.
///
/// # Errors
/// [`Error::Argument`] for an index past its list; the kernel's other errors.
pub fn meet_read(parts: &[(&Body, &Order)], meet: &Meet) -> Result<Option<MeetRead>> {
    if !meet.parts.iter().all(|&p| p < parts.len()) {
        return Err(Error::Argument);
    }
    let mut copies = Vec::with_capacity(parts.len());
    for &(body, order) in parts {
        copies.push(body.copy_with_order(order)?);
    }
    let inputs: Vec<(&'static str, &Body)> = copies.iter().map(|(c, _)| ("part", c)).collect();
    run_on("meet_read", &inputs, |k| {
        let mut guards: Vec<_> = copies.iter().map(|(c, _)| c.lock()).collect();
        let refs: Vec<&mut Brep> = guards.iter_mut().map(|g| &mut **g).collect();
        let found = match meet_joints(k, &copies, &refs, meet) {
            Ok(found) => found,
            Err(e) => return first_refused(k, &refs, e),
        };
        let Some((first, _)) = found.first() else {
            return Ok(Ok(None));
        };
        let cut_short = found.iter().filter_map(|(_, cut)| *cut).collect();
        let each: solidcore::Result<Vec<JointRead>> = found
            .iter()
            .map(|(joint, _)| joint_ends(k, joint).map(|(ends, length)| JointRead { ends, length }))
            .collect();
        let read = each.and_then(|each| {
            let points = joint_points(k, first)?;
            angle_and_middle(k, &refs, first)
                .map(|(angle, middle, first_range)| (angle, middle, each, points, first_range))
        });
        // each joint's range where it is read at every station; one that is not adds nothing
        // (the build reads those places itself), the first joint's middle angle the range's
        // least where none is read
        let read = read.and_then(|r| {
            let at_middle = AngleRange {
                least: (r.0, r.1),
                most: (r.0, r.1),
            };
            // (the first joint's range read off its angle's blend)
            let range =
                r.4.into_iter()
                    .chain(
                        found
                            .iter()
                            .skip(1)
                            .filter_map(|(joint, _)| range_of(k, &refs, joint).ok()),
                    )
                    .fold(at_middle, joined_range);
            // a read cut short by a cancel is not a joint that is not read
            k.check_cancelled("meet_read")?;
            Ok((r, range))
        });
        match read {
            Ok(((angle, middle, each, points, _), range)) => {
                let Some(&JointRead { ends, length }) = each.first() else {
                    return Ok(Ok(None));
                };
                Ok(Ok(Some(MeetRead {
                    angle,
                    middle,
                    cut_short,
                    ends,
                    length,
                    points,
                    joints: found.len(),
                    each,
                    range,
                })))
            }
            Err(e) => first_refused(k, &refs, e),
        }
    })?
}

/// How closely [`meet_read`] reads a joint's length, as the kernel's joints are measured.
const JOINT_LENGTH_ACCURACY: f64 = 1e-12;

/// The start and the end of the kernel's joint `joint` (a [`BeadJoint::Faces`]) over its own
/// interval, and its length between them along its curve.
fn joint_ends(k: &Kernel, joint: &BeadJoint) -> solidcore::Result<([[f64; 3]; 2], f64)> {
    let BeadJoint::Faces { joint, .. } = joint else {
        return Err(SolidError::invalid_input(
            "meet_read",
            "a joint between two parts",
        ));
    };
    let interval = joint.natural_interval();
    let a = joint.evaluate_point(k, interval.min())?;
    let b = joint.evaluate_point(k, interval.max())?;
    let length = joint.length(k, &interval, JOINT_LENGTH_ACCURACY)?;
    Ok(([[a.x, a.y, a.z], [b.x, b.y, b.z]], length))
}

/// How many equal steps of its parameter a joint's points take ([`MeetRead::points`]).
pub const JOINT_STEPS: usize = 64;

/// The points of the kernel's joint `joint` (a [`BeadJoint::Faces`]) from its start to its end,
/// at [`JOINT_STEPS`] equal steps of its parameter, as [`joint_ends`] reads its ends.
fn joint_points(k: &Kernel, joint: &BeadJoint) -> solidcore::Result<Vec<[f64; 3]>> {
    let BeadJoint::Faces { joint, .. } = joint else {
        return Err(SolidError::invalid_input(
            "meet_read",
            "a joint between two parts",
        ));
    };
    let interval = joint.natural_interval();
    let (a, b) = (interval.min(), interval.max());
    (0..=JOINT_STEPS)
        .map(|i| {
            let p = joint.evaluate_point(k, a + (b - a) * i as f64 / JOINT_STEPS as f64)?;
            Ok([p.x, p.y, p.z])
        })
        .collect()
}

/// How far the T check's probe points stand off the joint's faces at least (mm): well inside any
/// plate a joint joins, and ten times the bodies' tolerance where that is more ([`is_tee`]).
pub const TEE_PROBE: f64 = 0.01;

/// Whether face `faces[0]` of `parts[bodies[0]]` and face `faces[1]` of `parts[bodies[1]]` (record
/// indices; the parts with their record orders, one part twice for a joint of one body) meet at
/// `at`, a point of both, as a T joint: one body's foot ends inside the other body's face, either
/// way round. Past the first body's far side, just under the other face, lies the other body's
/// material; at a corner joint that body ends there. Read on the bodies' exact faces and
/// material, no mesh: each face's point at `at` (within `reach`) and its outward normal there, a
/// probe point in the foot [`TEE_PROBE`] off both faces, the ray from it across the foot to the
/// far face, and the point just past that face's foot. A point on neither face, faces that meet
/// flat, or a read with no answer (no material at the probe, no far face) is no T.
///
/// # Errors
/// [`Error::Argument`] for an index past its list or a reach that is not finite and positive;
/// the kernel's other errors.
pub fn is_tee(
    parts: &[(&Body, &Order)],
    bodies: [usize; 2],
    faces: [usize; 2],
    at: [f64; 3],
    reach: f64,
) -> Result<bool> {
    if !(reach.is_finite() && reach > 0.0) {
        return Err(Error::Argument);
    }
    let [ia, ib] = bodies;
    let [f, g] = faces;
    let (Some(&(a, oa)), Some(&(b, ob))) = (parts.get(ia), parts.get(ib)) else {
        return Err(Error::Argument);
    };
    let (Some(on_f), Some(on_g)) = (
        a.point_on_face(oa, f, at, reach)?,
        b.point_on_face(ob, g, at, reach)?,
    ) else {
        return Ok(false);
    };
    let (Some(nf), Some(ng)) = (
        a.face_normal_at_point(oa, f, on_f)?,
        b.face_normal_at_point(ob, g, on_g)?,
    ) else {
        return Ok(false);
    };
    let probe = foot_end::probe_distance([a.tolerance()?, b.tolerance()?], TEE_PROBE);
    Ok(
        other_past_foot((a, oa), nf.value, b, ng.value, on_g, probe)?
            || other_past_foot((b, ob), ng.value, a, nf.value, on_g, probe)?,
    )
}

/// Whether `other`'s material lies past the far side of `foot`'s body, `probe` under `other`'s
/// face ([`is_tee`]), `nf` and `no` the faces' outward normals at `p`: the kernel places a point
/// in the foot `probe` off both faces and the way across it
/// ([`solidcore::blend::foot_blend::foot_end`]); the ray from it finds the foot's far face, and
/// the kernel places the point `probe` past that face's foot, under `other`'s face.
fn other_past_foot(
    foot: (&Body, &Order),
    nf: [f64; 3],
    other: &Body,
    no: [f64; 3],
    p: [f64; 3],
    probe: f64,
) -> Result<bool> {
    let (body, order) = foot;
    let no = vector(no);
    let Some(across) = foot_end::foot_probe(vector(nf), no, vector(p), probe) else {
        return Ok(false);
    };
    let inside = array_of(across.inside);
    if !material_at(body, inside)? {
        return Ok(false);
    }
    let Some(hit) = body.face_hit_by_ray(order, inside, array_of(across.away))? else {
        return Ok(false);
    };
    let Some(n) = body.face_normal_at_point(order, hit.face, hit.point)? else {
        return Ok(false);
    };
    let Some(past) = foot_end::past_far_side(across, vector(hit.point), vector(n.value), no, probe)
    else {
        return Ok(false);
    };
    material_at(other, array_of(past))
}

/// Whether `p` lies in `body`'s material, off its boundary.
fn material_at(body: &Body, p: [f64; 3]) -> Result<bool> {
    let mut class = body.classify_points(&[p])?;
    Ok(matches!(class.pop(), Some(Ok(crate::PointClass::Inside))))
}

fn vector([x, y, z]: [f64; 3]) -> Point3 {
    Point3::new(x, y, z)
}

fn array_of(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// The kernel's joints for `meet` on `parts` (the copies `copies`, with their orders), each with
/// how it was cut short where a part ends.
fn meet_joints(
    k: &Kernel,
    copies: &[(Body, Order)],
    parts: &[&mut Brep],
    meet: &Meet,
) -> solidcore::Result<Vec<(BeadJoint, Option<CutShort>)>> {
    let face = |i: usize| -> Option<(usize, FaceId)> {
        let part = *meet.parts.get(i)?;
        let face = *meet.faces.get(i)?;
        Some((part, *copies.get(part)?.1.faces.get(face)?))
    };
    let (Some((i, f)), Some((j, g))) = (face(0), face(1)) else {
        return Err(SolidError::invalid_input(
            "weld_among",
            "a face index past its record",
        ));
    };
    let (Some(a), Some(b)) = (parts.get(i), parts.get(j)) else {
        return Err(SolidError::invalid_input(
            "weld_among",
            "a joint names a part that is not given",
        ));
    };
    Ok(joints_found_between(k, a, f, b, g)?
        .into_iter()
        .map(|found| {
            let cut = found.cut_short.map(|c| CutShort {
                length: c.length,
                edge_length: c.edge_length,
                ends: c.ends,
                gaps: c.gaps,
            });
            let joint = BeadJoint::Faces {
                bodies: meet.parts,
                faces: [f, g],
                joint: Box::new(found.curve),
            };
            (joint, cut)
        })
        .collect())
}

/// The refusal of two faces of two parts that meet along no edge of either.
fn no_meeting() -> SolidError {
    SolidError::invalid_input(
        "weld_among",
        "two faces of two parts that meet along no edge of either in an inside corner",
    )
}

/// `between` as the kernel's joint on the copies `copies` (each with the order of its ids).
fn between_joint(copies: &[(Body, Order)], between: &Between) -> Result<BeadJoint> {
    let face = |i: usize| -> Option<FaceId> {
        let part = *between.parts.get(i)?;
        let face = *between.faces.get(i)?;
        copies.get(part)?.1.faces.get(face).copied()
    };
    let (Some(f), Some(g)) = (face(0), face(1)) else {
        return Err(Error::Argument);
    };
    let [a, b] = between.line.map(|[x, y, z]| Point3::new(x, y, z));
    let line = Line::create_line_segment(3, a, b, None).map_err(|_| Error::Argument)?;
    Ok(BeadJoint::Faces {
        bodies: between.parts,
        faces: [f, g],
        joint: Box::new(Curve::from(line)),
    })
}

/// The angle between the two faces of the kernel's joint `joint` (a [`BeadJoint::Faces`]) at the
/// middle of its line, on `parts`.
fn angle_of(k: &Kernel, parts: &[&mut Brep], joint: &BeadJoint) -> solidcore::Result<f64> {
    let BeadJoint::Faces {
        bodies: [i, j],
        faces: [f, g],
        joint,
    } = joint
    else {
        return Err(SolidError::invalid_input(
            "between_angle",
            "a joint between two parts",
        ));
    };
    let (Some(a), Some(b)) = (parts.get(*i), parts.get(*j)) else {
        return Err(SolidError::invalid_input(
            "between_angle",
            "a joint names a part that is not given",
        ));
    };
    FootBlend::of_faces(k, a, *f, b, *g, joint)?.middle_angle(k)
}

/// The angle of the kernel's joint `joint` ([`angle_of`]) and its point at the middle, where the
/// angle is read, and its angle range ([`range_of`]) where it is read at every station: from one
/// blend (each built its own, item 20).
fn angle_and_middle(
    k: &Kernel,
    parts: &[&mut Brep],
    joint: &BeadJoint,
) -> solidcore::Result<(f64, [f64; 3], Option<AngleRange>)> {
    let BeadJoint::Faces {
        bodies: [i, j],
        faces: [f, g],
        joint,
    } = joint
    else {
        return Err(SolidError::invalid_input(
            "meet_read",
            "a joint between two parts",
        ));
    };
    let (Some(a), Some(b)) = (parts.get(*i), parts.get(*j)) else {
        return Err(SolidError::invalid_input(
            "meet_read",
            "a joint names a part that is not given",
        ));
    };
    let blend = FootBlend::of_faces(k, a, *f, b, *g, joint)?;
    let (angle, middle) = (blend.middle_angle(k)?, array_of(blend.middle_root(k)?));
    Ok((angle, middle, blend.angle_range(k).ok().map(angle_range_of)))
}

/// The angle range of the kernel's joint `joint` ([`angle_and_middle`]'s blend), on `parts`.
fn range_of(k: &Kernel, parts: &[&mut Brep], joint: &BeadJoint) -> solidcore::Result<AngleRange> {
    let BeadJoint::Faces {
        bodies: [i, j],
        faces: [f, g],
        joint,
    } = joint
    else {
        return Err(SolidError::invalid_input(
            "meet_read",
            "a joint between two parts",
        ));
    };
    let (Some(a), Some(b)) = (parts.get(*i), parts.get(*j)) else {
        return Err(SolidError::invalid_input(
            "meet_read",
            "a joint names a part that is not given",
        ));
    };
    let blend = FootBlend::of_faces(k, a, *f, b, *g, joint)?;
    Ok(angle_range_of(blend.angle_range(k)?))
}

/// A bead's legs and its effective throat (the height of the largest triangle inside its
/// section) for `size` between faces at `angle` (radians), with the face `face` (an arc's
/// sagitta `> 0` convex, `< 0` concave; or two halves, [`BeadFace`]), as the kernel builds the
/// bead: a throat gives the kernel's equal legs for it, legs the kernel's throat of them. `None`
/// where the kernel has no bead for them (an angle it cannot fill, a size or a sagitta that is
/// not finite, a size that is not positive, an arc's sagitta past its bound at given legs, a
/// half past its bound between two planes at its legs, [`planar_half_bound`]: the build refuses
/// it there, and this has no body to read another joint's bound on).
#[must_use]
pub fn legs_and_throat(
    size: Size,
    angle: f64,
    face: impl Into<BeadFace>,
) -> Option<([f64; 2], f64)> {
    let face = face.into();
    let positive = |l: f64| l.is_finite() && l > 0.0;
    // each half below its bound between two planes at the legs, as the build bounds it there
    let halves_fit = |legs: [f64; 2]| -> Option<()> {
        let BeadFace::Halves(sagittas) = face else {
            return Some(());
        };
        let chamfer = ChamferDefinition::new(ChamferSize::Distances(legs), angle).ok()?;
        let fits = |(i, &s): (usize, &f64)| s.abs() < planar_half_bound(&chamfer, i, s);
        sagittas.iter().enumerate().all(fits).then_some(())
    };
    match size {
        Size::Throat(a) => {
            let leg = legs_for_throat(a, angle, face).ok()?;
            halves_fit([leg; 2])?;
            (positive(a) && positive(leg)).then_some(([leg; 2], a))
        }
        Size::Legs(legs) => {
            let chamfer = ChamferDefinition::new(ChamferSize::Distances(legs), angle).ok()?;
            let throat = match face {
                BeadFace::Arc(sagitta) => BeadDefinition::new(chamfer, sagitta).ok()?.throat(),
                BeadFace::Halves(_) => {
                    face.check().ok()?;
                    halves_fit(legs)?;
                    throat_of(&chamfer, face)
                }
            };
            positive(throat).then_some((legs, throat))
        }
        _ => None,
    }
}

/// How many retries [`throat_fit`] builds at most.
const THROAT_FIT_ROUNDS: usize = 4;

/// The fit of a half refused on a bead sized by throats, as [`throat_fit`] found it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum AtThroat {
    /// The throats do not move the kernel's fit: it holds as named.
    AsNamed,
    /// The half's fit at the throats.
    Fit(f64),
    /// None was kept within [`THROAT_FIT_ROUNDS`]: no size is named.
    Unsized,
}

/// A fit that holds at the same throats, for a concave half the kernel refused (`refused`) on a
/// bead with the face `face`, its joints built at `sizes`, each sized by its throat where
/// `throats` gives that throat and the joint's angle. A concave half's dip grows a throat's legs
/// ([`legs_for_throat`]), so the fit the kernel names at the legs it built is too deep once it
/// is applied at the same throat: the legs shrink with the dip, and the bound with them.
///
/// The kernel's [`half_fit_at_throats`] gives the half's height at the throats from the fit
/// named; `build` retries at it, each joint at its legs for it. A refusal of the retry naming
/// the same half's smaller fit starts the next round from that fit, up to
/// [`THROAT_FIT_ROUNDS`]; a retry that builds, or is refused for anything else, keeps it.
///
/// [`AtThroat::AsNamed`] where the throats do not move the fit: no joint sized by its throat,
/// an arc, a convex half, a refusal naming no half's fit.
fn throat_fit(
    face: BeadFace,
    sizes: &[ChamferSize],
    throats: &[Option<(f64, f64)>],
    refused: &SolidError,
    mut build: impl FnMut(BeadFace, &[ChamferSize]) -> solidcore::Result<()>,
) -> AtThroat {
    let half_of = |e: &SolidError| match e.fit().map(|f| f.measure) {
        Some(FitMeasure::SagittaFirstHalf) => Some(0),
        Some(FitMeasure::SagittaSecondHalf) => Some(1),
        _ => None,
    };
    let (BeadFace::Halves(mut at), Some(half), Some(named)) =
        (face, half_of(refused), refused.fit())
    else {
        return AtThroat::AsNamed;
    };
    let sized: Vec<(f64, f64)> = throats.iter().flatten().copied().collect();
    if sized.is_empty() || at.get(half).is_none_or(|&s| s >= 0.0) {
        return AtThroat::AsNamed;
    }
    // each joint's legs with a face: its own, or the equal legs for its throat
    let legs_at = |face: BeadFace| -> Option<Vec<ChamferSize>> {
        sizes
            .iter()
            .zip(throats)
            .map(|(&size, throat)| match *throat {
                None => Some(size),
                Some((a, angle)) => legs_for_throat(a, angle, face)
                    .ok()
                    .filter(|z| z.is_finite() && *z > 0.0)
                    .map(|z| ChamferSize::Distances([z; 2])),
            })
            .collect()
    };
    let mut fit = named.size;
    for _ in 0..THROAT_FIT_ROUNDS {
        let Some(h) = half_fit_at_throats(at, half, fit, &sized) else {
            return AtThroat::Unsized;
        };
        let mut next = at;
        if let Some(s) = next.get_mut(half) {
            *s = h.copysign(*s);
        }
        let Some(sizes) = legs_at(BeadFace::Halves(next)) else {
            return AtThroat::Unsized;
        };
        match build(BeadFace::Halves(next), &sizes) {
            Err(e) if half_of(&e) == Some(half) => match e.fit() {
                Some(f) if f.size > 0.0 && f.size < h => {
                    fit = f.size;
                    at = next;
                }
                _ => return AtThroat::Fit(h),
            },
            _ => return AtThroat::Fit(h),
        }
    }
    AtThroat::Unsized
}

/// The kernel's refusal `e` of the beads on `b` as [`refused`] gives it, with the fit
/// [`throat_fit`] found: its size where it kept one, no size named where it kept none, the
/// kernel's where the throats do not move it.
fn refused_at_throat(
    k: &Kernel,
    b: &Brep,
    mut e: SolidError,
    fit: AtThroat,
) -> solidcore::Result<Error> {
    if let (AtThroat::Fit(h), Some(mut kept)) = (fit, e.fit()) {
        if let SolidError::Failed(f) = &mut e {
            kept.size = h;
            f.set_fit(kept);
        }
    }
    Ok(match (fit, refused(k, b, e)?) {
        (
            AtThroat::Unsized,
            Error::TooLarge {
                kind,
                at,
                face,
                why,
                ..
            },
        ) => Error::TooLarge {
            size: 0.0,
            kind,
            at,
            face,
            why,
            builds: false,
            below: None,
        },
        (_, out) => out,
    })
}

/// The kernel's refusal `e` of a weld among parts, as [`refused`] gives it on the first part
/// (where it names an edge, an edge of a joint's part).
fn first_refused<T>(
    k: &Kernel,
    parts: &[&mut Brep],
    e: SolidError,
) -> solidcore::Result<Result<T>> {
    match parts.first() {
        Some(b) => refused(k, b, e).map(Err),
        None => Ok(Err(Error::Argument)),
    }
}

/// The kernel's end for `e`; `None` for an end this version does not know.
fn bead_end(e: End) -> Option<BeadEnd> {
    match e {
        End::Square => Some(BeadEnd::Square),
        End::Taper => Some(BeadEnd::Taper),
        End::Round => Some(BeadEnd::Round),
        _ => None,
    }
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

/// The least and the greatest angle between the two faces a bead on record edge `edge` of
/// `body` lies between, along the whole edge ([`AngleRange`]); faces as [`pair_angle`]'s.
///
/// # Errors
/// As [`pair_angle`]'s; the kernel's refusal of an edge whose faces do not meet in an inside
/// corner all along it.
pub fn pair_angle_range(
    body: &Body,
    order: &Order,
    edge: usize,
    faces: Option<[usize; 2]>,
) -> Result<AngleRange> {
    let (copy, mapped) = body.copy_with_order(order)?;
    let e = mapped.edges.get(edge).copied().ok_or(Error::Argument)?;
    let pair = match faces {
        Some([f, g]) => match (mapped.faces.get(f), mapped.faces.get(g)) {
            (Some(&f), Some(&g)) => Some([f, g]),
            _ => return Err(Error::Argument),
        },
        None => None,
    };
    with_body("pair_angle_range", &copy, |k, b| {
        let range = FootBlend::of_edge(k, b, e, pair).and_then(|blend| blend.angle_range(k));
        Ok(match range {
            Ok(range) => Ok(angle_range_of(range)),
            Err(e) => Err(refused(k, b, e)?),
        })
    })?
}

/// [`run_legs`]' answer: a bead's two legs, and its throat with the angle it was read at (a
/// throat given).
type RunLegs = ([f64; 2], Option<(f64, f64)>);

/// The legs of a bead of `size` on edge `e` of `b` between `pair`, face `face`, as
/// [`weld_body`] builds it: a throat's equal legs at the angle at the middle of the edge
/// ([`Size::Throat`]), or at `at` (a share of the edge's length, as a span's) where given: the
/// middle of the stretch the bead is built on round a tube on a tube (#28999 review), with the
/// throat and that angle; [`Error::Argument`] for a throat whose legs are not finite, positive
/// and at most [`MAX_SIZE`], the kernel's refusal of the angle as ops' ([`refused`]).
fn run_legs(
    k: &Kernel,
    b: &Brep,
    e: solidcore::topology::EdgeId,
    pair: Option<[FaceId; 2]>,
    size: Size,
    face: BeadFace,
    at: Option<f64>,
) -> solidcore::Result<Result<RunLegs>> {
    match size {
        Size::Legs(legs) => Ok(Ok((legs, None))),
        Size::Throat(a) => {
            let read = match at {
                Some(share) => FootBlend::of_edge(k, b, e, pair)
                    .and_then(|blend| angle_at_share(k, &blend, share)),
                None => solidcore::blend::weld_bead::pair_angle(k, b, e, pair),
            };
            let angle = match read {
                Ok(angle) => angle,
                Err(e) => return refused(k, b, e).map(Err),
            };
            let leg = legs_for_throat(a, angle, face).unwrap_or(f64::NAN);
            Ok(if leg.is_finite() && leg > 0.0 && leg <= MAX_SIZE {
                Ok(([leg; 2], Some((a, angle))))
            } else {
                Err(Error::Argument)
            })
        }
        // A size this version does not know.
        _ => Ok(Err(Error::Argument)),
    }
}

/// Where along edge `e` of `b` between `pair` a bead stopping past `max_angle` (radians) has a
/// throat's legs read ([`run_legs`]' `at`): the middle of the edge's longest stretch within the
/// angle; none where no stretch is within it (#28999 review).
fn built_share(
    k: &Kernel,
    b: &Brep,
    e: solidcore::topology::EdgeId,
    pair: Option<[FaceId; 2]>,
    max_angle: f64,
) -> solidcore::Result<Option<f64>> {
    let found = bead_stretches(k, b, e, pair, max_angle, None)?;
    let spans: Vec<[f64; 2]> = found.iter().map(|s| s.span).collect();
    Ok(longest_middle(&spans))
}

/// The stretches of `run`'s edge of `body` a bead of the run's size and face `face`
/// builds along when it stops where the angle between its faces passes `max_angle` (radians)
/// or a toe runs off its face (#24180 W20: a fillet weld round a tube on a tube), in order,
/// each with its ends as fractions of the edge's length from the start of its curve, as
/// [`weld_body`]'s spans, and how each end stops ([`BeadStretch`],
/// [`solidcore::blend::weld_bead::bead_stretches`]). The legs are [`weld_body`]'s, a throat's
/// read at the middle of the edge's longest stretch within the angle, where its bead is built.
///
/// # Errors
/// [`Error::Argument`] for a limit or a sagitta that is not finite, an index past the record and
/// a size [`weld_body`] refuses; as [`pair_angle`]'s.
pub fn run_stretches(
    body: &Body,
    order: &Order,
    run: &Run,
    face: impl Into<BeadFace>,
    max_angle: f64,
) -> Result<Vec<BeadStretch>> {
    let face = face.into();
    let ok = |l: f64| l.is_finite() && l > 0.0 && l <= MAX_SIZE;
    let sized = match run.size {
        Size::Legs(legs) => legs.into_iter().all(ok),
        Size::Throat(a) => ok(a),
        // A size this version does not know.
        _ => false,
    };
    if !max_angle.is_finite() || face.check().is_err() || !sized {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    let e = mapped.edges.get(run.edge).copied().ok_or(Error::Argument)?;
    let pair = match run.faces {
        Some([f, g]) => match (mapped.faces.get(f), mapped.faces.get(g)) {
            (Some(&f), Some(&g)) => Some([f, g]),
            _ => return Err(Error::Argument),
        },
        None => None,
    };
    with_body("run_stretches", &copy, |k, b| {
        let at = match run.size {
            Size::Throat(_) => match built_share(k, b, e, pair, max_angle) {
                Ok(at) => at,
                Err(e) => return Ok(Err(refused(k, b, e)?)),
            },
            // Legs, or a size refused above.
            _ => None,
        };
        let legs = match run_legs(k, b, e, pair, run.size, face, at)? {
            Ok((legs, _)) => legs,
            Err(e) => return Ok(Err(e)),
        };
        Ok(match bead_stretches(k, b, e, pair, max_angle, Some(legs)) {
            Ok(found) => Ok(found),
            Err(e) => Err(refused(k, b, e)?),
        })
    })?
}

/// The kernel's refusal `e` of the beads on `b` as ops': a leg or a sagitta too large with
/// the size that builds, its edge's middle and the point the kernel names on the limiting
/// face; no room where the kernel found that no leg or sagitta builds
/// ([`SolidError::none_builds`]); a failure the kernel states in words with its statement
/// ([`crate::blend::failure`]); any other error as it is.
fn refused(k: &Kernel, b: &Brep, e: SolidError) -> solidcore::Result<Error> {
    // no leg or sagitta builds: nothing to retry with
    if matches!(
        e.none_builds(),
        Some(
            FitMeasure::Leg
                | FitMeasure::Sagitta
                | FitMeasure::SagittaFirstHalf
                | FitMeasure::SagittaSecondHalf
        )
    ) {
        return Ok(Error::NoRoom);
    }
    if let Some(fit) = e.fit() {
        let kind = match fit.measure {
            FitMeasure::Leg => Some(FitKind::Leg),
            FitMeasure::Sagitta => Some(FitKind::Sagitta),
            FitMeasure::SagittaFirstHalf => Some(FitKind::SagittaFirstHalf),
            FitMeasure::SagittaSecondHalf => Some(FitKind::SagittaSecondHalf),
            _ => None,
        };
        if let Some(kind) = kind {
            let site = e.site();
            let edge = fit.edge.or_else(|| site.and_then(|s| s.edge));
            let too_large = Error::TooLarge {
                size: fit.size,
                kind,
                at: None,
                face: site.and_then(|s| s.face.and(s.at)).map(|p| [p.x, p.y, p.z]),
                why: None,
                builds: false,
                below: None,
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
    use solidcore::error::{Bound, Failure, Fit};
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
                    .with_fit(Fit::closed(size, measure, Bound::AtMost, None))
                    .into_error();
                assert!(
                    matches!(refused(&k, &b, e), Ok(Error::NoRoom)),
                    "{measure:?} {size}"
                );
            }
        }
    }
}
