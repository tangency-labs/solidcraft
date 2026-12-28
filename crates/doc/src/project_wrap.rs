//! A flat sketch wrapped round a cylindrical or conical face at its true size
//! ([`LinkSource::WrappedOnFace`]). Which curves are wrapped, onto which face and where on it is
//! read here; the curves are the kernel's ([`crate::kernel::developables::wrap_curves`]).
//!
//! Every rebuild finds the face again by the link's point, as the other links on a face do. Where
//! the sketch lies on it comes from the link's place, which only the command writes: a radius
//! changed and changed back gives the first curves again.

use super::round_face;
use crate::eval::{CurveChain, ModelState, SolvedSketch};
use crate::kernel::FaceSurface;
use crate::kernel::developables::{DevelopRefused, FlatPlace, WrapRefused, Wrapped, wrap_curves};
use crate::kernel::query::Query;
use crate::{DocError, Result};
use cad_values::{Plane, Vec3};
use solidcraft_kernel::api::record::brep::Surface;
use solidcraft_sketch::{CurveKind, LinkSource, WireCurve};

/// Most sketch curves one wrap takes: a long text's outlines.
const MAX_WRAPPED_CURVES: usize = 5000;

/// How far short of a whole turn still counts as one (radians).
const MET: f64 = 1e-6;

/// A sketch wrapped round a face, as its link resolves it.
#[derive(Clone, Debug)]
pub struct FaceWrap {
    /// The link's source as found again: the body named, the face's point on it, and the sketch
    /// curves each 3D curve comes from.
    pub source: LinkSource,
    /// Each 3D curve's points, for display.
    pub wires: Vec<Vec<Vec3>>,
    /// Each 3D curve's exact pieces, end to end.
    pub exact: Vec<Vec<WireCurve>>,
    /// How far round the face's axis the curves reach together, in turns.
    pub turns: f64,
    /// At most how far a curve lies from the exact image of the sketch's, mm.
    pub bound: f64,
    /// The curves of the sketch that were not wrapped: construction and 3D curves.
    pub left_out: Vec<String>,
    /// What to say of the curves: that they reach a whole turn or more, and can lie over each other.
    pub notes: Vec<String>,
    face: usize,
}

impl FaceWrap {
    /// Whether the curves run past the face's edges, on the same cylinder or cone, at a point they
    /// are drawn through.
    pub fn past_face(&self, st: &ModelState) -> bool {
        let LinkSource::WrappedOnFace { body, .. } = &self.source else { return false };
        let Some(target) = st.body(body) else { return false };
        let accept = (target.body.size() * 1e-5).max(1e-5);
        let query = Query::of(&target.body);
        self.wires.iter().flatten().any(|p| !query.face_contains(self.face, *p, accept))
    }
}

/// The curves a [`LinkSource::WrappedOnFace`] gives in `st`.
///
/// # Errors
/// [`DocError::Unknown`] and [`DocError::Invalid`] for a sketch, curve or face that is gone, a face
/// that is not a cylinder or a cone, a mesh body, a curve with no exact form, and what the kernel
/// refuses, naming the curve.
pub fn wrap_on_face(st: &ModelState, src: &LinkSource) -> Result<FaceWrap> {
    let LinkSource::WrappedOnFace { sketch, curves, body, at, place, .. } = src else {
        return Err(DocError::Invalid("not a wrapped sketch".into()));
    };
    let ss = st.sketch(*sketch).ok_or_else(|| lost(&format!("sketch {sketch}")))?;
    let (ids, left_out) = wrapped_ids(ss, curves)?;
    let (target, face, size) = round_face(st, body, *at, "a wrap")?;
    let on = match crate::kernel::face_surface(&target.body, face) {
        Some(surface @ (FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. })) => surface.nearest(*at).unwrap_or(*at),
        Some(FaceSurface::Plane { .. }) => {
            return Err(DocError::Invalid("the face is flat: draw the sketch on it, or project it".into()));
        }
        _ => return Err(not_round()),
    };
    let query = Query::of(&target.body);
    let surface = match query.record().faces.get(face).map(|f| &f.surface) {
        Some(surface @ (Surface::Cylinder { .. } | Surface::Cone { .. })) => surface,
        _ => return Err(not_round()),
    };
    let accept = (size * 1e-6).max(1e-6);
    let outward = query.face_uv(face, on, accept).and_then(|uv| query.face_normal(face, uv)).ok_or_else(|| lost("the face"))?;
    let flat = FlatPlace {
        at: place.anchor.into(),
        outward: (on.into(), outward.into()),
        from: [place.from.x, place.from.y],
        angle: place.angle.to_radians(),
        flip: place.flip,
    };
    let mut wrap = FaceWrap { source: src.clone(), wires: Vec::new(), exact: Vec::new(), turns: 0.0, bound: 0.0, left_out, notes: Vec::new(), face };
    let mut made = Vec::new();
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    // One open curve can wind any number of turns, as a helix does, and never meet itself.
    let mut can_overlap = false;
    for CurveChain { ids, segs, of, closed } in crate::eval::named_curve_chains(ss, &ids, MAX_WRAPPED_CURVES)? {
        // The sketch curve the piece `i` of the chain is of.
        let which = |i: usize| of.get(i).and_then(|k| ids.get(*k)).cloned().unwrap_or_default();
        let pieces = segs
            .iter()
            .enumerate()
            .map(|(i, seg)| {
                let piece = crate::kernel::sketch_record_curve(&Plane::XY, seg);
                piece.ok_or_else(|| DocError::Invalid(format!("curve `{}` has no exact form to wrap", which(i))))
            })
            .collect::<Result<Vec<_>>>()?;
        let Wrapped { curves, bound, u: [a, b] } =
            wrap_curves(surface, &flat, &pieces, closed, accept).map_err(|e| DocError::Invalid(refusal(e, which)))?;
        // Drawn with no length, so there is nothing to wrap.
        if curves.is_empty() {
            continue;
        }
        can_overlap |= closed || !made.is_empty();
        (lo, hi) = (lo.min(a), hi.max(b));
        wrap.bound = wrap.bound.max(bound);
        let mut points: Vec<Vec3> = Vec::new();
        let mut exact = Vec::with_capacity(curves.len());
        for (curve, interval) in curves {
            let drawn = crate::kernel::piece_points(&crate::kernel::PointPiece::Spans(crate::kernel::curve_path(&curve, interval)?));
            points.extend(drawn.into_iter().skip(usize::from(!points.is_empty())));
            exact.push(WireCurve { curve, interval });
        }
        wrap.wires.push(points);
        wrap.exact.push(exact);
        made.push(ids);
    }
    if made.is_empty() {
        return Err(DocError::Invalid(format!("sketch {sketch} has no curves to wrap")));
    }
    wrap.turns = (hi - lo) / std::f64::consts::TAU;
    if can_overlap && hi - lo > std::f64::consts::TAU - MET {
        wrap.notes.push(format!("the curves reach {:.2} turns round the face: from a whole turn on they can lie over each other", wrap.turns));
    }
    if let LinkSource::WrappedOnFace { body, at, made: kept, .. } = &mut wrap.source {
        body.clone_from(&target.name);
        *at = on;
        *kept = made;
    }
    Ok(wrap)
}

fn lost(what: &str) -> DocError {
    DocError::Invalid(format!("{what} no longer exists"))
}

fn not_round() -> DocError {
    DocError::Invalid("a sketch wraps round a cylindrical or conical face, which unrolls without stretching: pick one".into())
}

/// The curves to wrap: those listed, or all but the construction curves; and the ones left out.
fn wrapped_ids(ss: &SolvedSketch, listed: &[String]) -> Result<(Vec<String>, Vec<String>)> {
    let sk = &ss.sketch;
    let (ids, left_out): (Vec<String>, Vec<String>) = if listed.is_empty() {
        let (taken, construction): (Vec<_>, Vec<_>) = sk.curves.iter().partition(|c| !c.construction);
        let ids = |curves: Vec<&solidcraft_sketch::Curve>| -> Vec<String> { curves.into_iter().map(|c| c.id.clone()).collect() };
        let mut left_out = ids(construction);
        left_out.extend(sk.wires.iter().map(|w| w.id.clone()));
        (ids(taken), left_out)
    } else {
        (listed.to_vec(), Vec::new())
    };
    // A curve listed twice is wrapped once.
    let mut seen = std::collections::BTreeSet::new();
    let ids: Vec<String> = ids.into_iter().filter(|id| seen.insert(id.clone())).collect();
    for id in &ids {
        if sk.wire_index(id).is_some() {
            return Err(DocError::Invalid(format!("`{id}` is a 3D curve: only the sketch's flat curves wrap")));
        }
        let ci = sk.curve_index(id).ok_or_else(|| lost(&format!("sketch curve {id}")))?;
        // A spline the sketch can only give as a polyline would be wrapped as its chords.
        let spline = sk.curves.get(ci).is_some_and(|c| matches!(c.kind, CurveKind::Spline { .. }));
        if spline && sk.exact_segs(ci).is_none() {
            return Err(DocError::Invalid(format!("spline `{id}` has no exact form to wrap: lower its degree, or draw it as a fit spline")));
        }
    }
    Ok((ids, left_out))
}

/// What the kernel's refusal means for the sketch; `which` names the sketch curve a piece is of.
fn refusal(e: WrapRefused, which: impl Fn(usize) -> String) -> String {
    let Some(curve) = e.curve.map(which) else {
        return match e.why {
            DevelopRefused::Apex => "the anchor is at the cone's tip or past it: pick a point on the face".into(),
            DevelopRefused::NoDirection => "the anchor is on the face's axis: pick a point on the face".into(),
            DevelopRefused::NoKernel => "this build has no kernel to wrap curves with".into(),
            DevelopRefused::NotFinite => "the sketch can't be laid there: a number of its place is out of range".into(),
            DevelopRefused::Radius
            | DevelopRefused::HalfAngle
            | DevelopRefused::BehindApex
            | DevelopRefused::NotCertified
            | DevelopRefused::Unreadable => "the face's cylinder or cone can't be read".into(),
        };
    };
    match e.why {
        DevelopRefused::Apex => format!("curve `{curve}` reaches the cone's tip: move the sketch away from it"),
        DevelopRefused::BehindApex => {
            format!("curve `{curve}` runs behind the cone's tip, seen from the anchor: move the anchor or the sketch, or draw it smaller")
        }
        DevelopRefused::NotCertified => format!("curve `{curve}` can't be followed closely enough round this face"),
        DevelopRefused::NotFinite
        | DevelopRefused::Unreadable
        | DevelopRefused::Radius
        | DevelopRefused::HalfAngle
        | DevelopRefused::NoDirection
        | DevelopRefused::NoKernel => format!("curve `{curve}` can't be wrapped round this face"),
    }
}
