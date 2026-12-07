//! Where two bodies meet, each whole or one face of it: the edges SMLib's imprint of the first by
//! the second makes (`capi/include/smlib.h`, "Imprint": each face the tool meets is cut along the
//! intersection). SMLib intersects the faces' surfaces and trims each curve to both faces, so an
//! edge it makes is exactly where they meet: its record curve (a B-spline SMLib fitted within its
//! tolerance, or the line, circle or ellipse it is) on its interval. Which edges are new comes from
//! the imprint's own history: an edge no edge of either operand became.

use solidcore_record::Vec3;
use solidcore_record::brep::Curve;

use crate::body::{Body, MeshTolerance};
use crate::{KernelError, Result};

/// One edge where two bodies meet.
#[derive(Clone, Debug, PartialEq)]
pub struct MeetingEdge {
    /// The edge's record curve, exactly as SMLib made it.
    pub curve: Curve,
    /// Its interval on `curve`.
    pub interval: [f64; 2],
    /// Its points at the chord tolerance asked for, from its start to its end.
    pub points: Vec<Vec3>,
}

fn failed(what: &str, e: impl crate::Cause) -> KernelError {
    KernelError::smlib(format!("SMLib intersection curve: {what}"), e)
}

/// `body` itself, or its faces `faces` (in its face order) alone as a surface body.
fn part(body: &Body, faces: Option<&[usize]>) -> Result<Body> {
    let Some(faces) = faces else { return Ok(body.clone()) };
    let count = body.record().faces.len();
    if let Some(f) = faces.iter().find(|f| **f >= count) {
        return Err(KernelError::Invalid(format!("the body has no face {f}")));
    }
    if faces.is_empty() {
        return Err(KernelError::Invalid("no face given".into()));
    }
    let taken: Vec<(usize, bool)> = faces.iter().map(|f| (*f, false)).collect();
    crate::surfaces::taken(body, body.record(), &taken)
}

/// Where `a` (or its faces `a_face`) meets `b` (or its faces `b_face`): every edge SMLib's imprint
/// of the one by the other makes, its points at `chord` mm. Empty where they do not meet.
///
/// Where they meet is the same either way round, so when the imprint of `a` by `b` makes no edge,
/// `b` is imprinted by `a` and its new edges are given: the same curves, on `b`'s faces. That
/// imprint of a face of several B-spline spans (a wall swept over a whole spline) by a B-spline
/// sheet can place no edge though the two meet, while the other way round places them all; the
/// fallback is counted (`held_kernel::fell_back`). For callers that want the curves where the
/// two meet (a sketch's intersection curve), not edges on `a`'s faces.
pub fn meeting_edges(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>, chord: f64) -> Result<Vec<MeetingEdge>> {
    let (a, b) = (part(a, a_face)?, part(b, b_face)?);
    let mut found = imprinted(&a, &b)?;
    if found.as_ref().is_none_or(|(_, edges)| edges.is_empty()) {
        // The other way round is only a second try: where it fails, they meet nowhere, as before.
        let other_way = imprinted(&b, &a).ok().flatten().filter(|(_, edges)| !edges.is_empty());
        if other_way.is_some() {
            crate::route::held_kernel::fell_back("meeting edges: no edge imprinted on the first body, imprinted the other way round");
            found = other_way;
        }
    }
    let Some((body, edges)) = found else { return Ok(Vec::new()) };
    let mesh = body.mesh(&MeshTolerance::chord(chord))?;
    let record = body.record();
    edges
        .into_iter()
        .map(|k| {
            let (Some(e), Some(points)) = (record.edges.get(k), mesh.edges.get(k)) else {
                return Err(failed("history", format!("edge {k} is not in the imprinted body")));
            };
            Ok(MeetingEdge { curve: e.parameters().clone(), interval: e.interval, points: points.clone() })
        })
        .collect()
}

/// SMLib's imprint of `a` by `b`, and the edges of it no edge of either operand became (in its
/// record's order); `None` where the imprint makes nothing.
fn imprinted(a: &Body, b: &Body) -> Result<Option<(Body, Vec<usize>)>> {
    let ta = a.smlib()?.tagged(0).map_err(|e| failed("tag", e))?;
    let tb = b.smlib()?.tagged(1).map_err(|e| failed("tag", e))?;
    let Some(cut) = ta.imprint(&tb).map_err(|e| failed("imprint", e))? else { return Ok(None) };
    let history = cut.history().map_err(|e| failed("history", e))?;
    let (body, order) = crate::native::body_from_smlib_ordered(&cut)?;
    let order = order.ok_or_else(|| failed("history", "the imprint's edges cannot be numbered"))?;
    let mut edges = Vec::new();
    for (i, edge) in history.edges.iter().enumerate() {
        if !edge.origins.is_empty() {
            continue;
        }
        let at = if order.edges.is_empty() { Some(i) } else { order.edges.get(i).copied() };
        edges.push(at.ok_or_else(|| failed("history", format!("edge {i} is not in the imprinted body")))?);
    }
    Ok(Some((body, edges)))
}
