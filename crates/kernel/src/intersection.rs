//! Where two bodies meet, each whole or some faces of it: the edges of scx's intersection of the
//! two (`scx_boolean::intersect`, a wire body of the sections where their faces cross and of the
//! edges of each that lie on a face of the other). An edge that lies on an edge of both is new to
//! neither and is left out; with faces given, only the edges that lie on those faces are kept.

use std::collections::BTreeSet;

use scx_brep::{Entity, FaceId, Origin};
use solidcraft_geom::Vec3Geom;
use solidcraft_values::Vec3;

use crate::body::Body;
use crate::{KernelError, Result};

/// One edge where two bodies meet.
#[derive(Clone, Debug, PartialEq)]
pub struct MeetingEdge {
    /// The edge's curve, exactly as scx made it.
    pub curve: scx_curve::Curve,
    /// Its interval on `curve`.
    pub interval: [f64; 2],
    /// Its points at the chord tolerance asked for, from its start to its end.
    pub points: Vec<Vec3>,
    /// It lies on one of the first body's own edges, so it is new to the second body alone: a web
    /// that ends on a base sheet meets it along the web's foot (#37151).
    pub on_own_edge: bool,
}

/// Most points one edge is sampled into.
const MAX_POINTS: usize = 1 << 14;

/// The faces `faces` (indices in `body`'s face order) by scx id, or `None` for every face.
fn face_ids(body: &Body, faces: Option<&[usize]>) -> Result<Option<BTreeSet<FaceId>>> {
    let Some(faces) = faces else { return Ok(None) };
    if faces.is_empty() {
        return Err(KernelError::Invalid("no face given".into()));
    }
    let mut out = BTreeSet::new();
    for &f in faces {
        out.insert(body.face_id(f).map_err(|_| KernelError::Invalid(format!("the body has no face {f}")))?);
    }
    Ok(Some(out))
}

/// The points of `curve` over `[t0, t1]`, each chord within `chord` of the curve at its middle: a
/// line's two ends.
fn sampled(curve: &scx_curve::Curve, [t0, t1]: [f64; 2], chord: f64) -> Vec<Vec3> {
    let at = |t: f64| {
        let p = curve.point(t);
        Vec3::new(p.x, p.y, p.z)
    };
    let mut out = vec![at(t0)];
    if let scx_curve::Curve::Line(_) = curve {
        out.push(at(t1));
        return out;
    }
    // Spans still to split, last first.
    let first = 8;
    let mut stack: Vec<(f64, f64)> =
        (0..first).rev().map(|k| (t0 + (t1 - t0) * k as f64 / first as f64, t0 + (t1 - t0) * (k + 1) as f64 / first as f64)).collect();
    while let Some((a, b)) = stack.pop() {
        let (pa, pb) = (at(a), at(b));
        let m = 0.5 * (a + b);
        let pm = at(m);
        let off = (pm - (pa + pb) * 0.5).len();
        if off > chord && out.len() + stack.len() < MAX_POINTS && b - a > (t1 - t0).abs() * 1e-9 {
            stack.push((m, b));
            stack.push((a, m));
        } else {
            out.push(pb);
        }
    }
    out
}

/// Whether the piece of `curve` over `[t0, t1]` lies along edges of `body`: its points a quarter, half and three
/// quarters of the way are on them, within a billionth of the body's size.
fn along_edges(body: &Body, curve: &scx_curve::Curve, [t0, t1]: [f64; 2]) -> Result<bool> {
    let edges: Vec<usize> = (0..body.edge_count()).collect();
    let near = body.size() * 1e-9 + 1e-9;
    for f in [0.25, 0.5, 0.75] {
        let p = curve.point(t0 + (t1 - t0) * f);
        match body.closest_to_point(&[], &edges, p.to_array())? {
            Some(at) if at.distance <= near => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// Where `a` (or its faces `a_face`) meets `b` (or its faces `b_face`): every edge scx's
/// intersection of the two makes that is new to one of them, its points at `chord` mm. Empty where
/// they do not meet, or only along edges both already have.
///
/// The edges new to `a` come first, then those along `a`'s own edges
/// ([`MeetingEdge::on_own_edge`]): either order of the two bodies gives every edge that is new to
/// one of them (#37151).
pub fn meeting_edges(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>, chord: f64) -> Result<Vec<MeetingEdge>> {
    a.require_brep("an intersection curve")?;
    b.require_brep("an intersection curve")?;
    if !(chord.is_finite() && chord > 0.0) {
        return Err(KernelError::Invalid("the chord tolerance must be a positive number".into()));
    }
    let (fa, fb) = (face_ids(a, a_face)?, face_ids(b, b_face)?);
    let (sa, sb) = (a.scx()?, b.scx()?);
    let done = crate::scx::with_cx(|cx| {
        let (sa, sb) =
            crate::scx::squeezed_operands(sa, sb, cx).map_err(|e| KernelError::Failed(format!("intersection: squeezing the operands: {e}")))?;
        scx_boolean::intersect(&sa, &sb, cx).map_err(|e| crate::scx::ops::boolean::boolean_error("intersection", &e))
    })?;
    // A piece on an operand's own edge names that edge, not the faces beside it.
    let beside = |body: &scx_brep::Brep, edge: scx_brep::EdgeId, set: &BTreeSet<FaceId>| {
        body.edge(edge).is_some_and(|e| e.fins().any(|f| set.contains(&f.face)))
    };
    let on = |set: &Option<BTreeSet<FaceId>>, operand: usize, origins: &[Origin]| -> bool {
        let Some(set) = set else { return true };
        let body = if operand == 0 { sa } else { sb };
        origins.iter().any(|o| match *o {
            Origin::Operand(op, Entity::Face(f)) => op.index() == operand && set.contains(&f),
            Origin::Operand(op, Entity::Edge(e)) => op.index() == operand && beside(body, e, set),
            Origin::Face(f) => operand == 0 && set.contains(&f),
            Origin::Edge(e) => operand == 0 && beside(body, e, set),
            _ => false,
        })
    };
    let (mut out, mut along_own) = (Vec::new(), Vec::new());
    for e in done.body.edges() {
        let origins: Vec<Origin> = done.changes.edges.origins(e.id()).map(|o| o.iter().copied().collect()).unwrap_or_default();
        let on_edge_of = |operand: usize| {
            origins.iter().any(|o| match *o {
                Origin::Edge(_) => operand == 0,
                Origin::Operand(op, Entity::Edge(_)) => op.index() == operand,
                _ => false,
            })
        };
        let on_own_edge = on_edge_of(0);
        if !on(&fa, 0, &origins) || !on(&fb, 1, &origins) {
            continue;
        }
        let scx_brep::EdgeShape::Curve { curve, interval } = e.shape() else { continue };
        let iv = [interval.min(), interval.max()];
        // A line both have an edge on is not where they meet anew. The result names one of the two
        // edges there, so the other body's is looked for along the piece.
        let on_other_edge = on_edge_of(1);
        if (on_own_edge && on_other_edge) || (on_own_edge && along_edges(b, curve, iv)?) || (on_other_edge && along_edges(a, curve, iv)?) {
            continue;
        }
        let points = sampled(curve, iv, chord);
        let into = if on_own_edge { &mut along_own } else { &mut out };
        into.push(MeetingEdge { curve: curve.clone(), interval: iv, points, on_own_edge });
    }
    out.append(&mut along_own);
    Ok(out)
}
