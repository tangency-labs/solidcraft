//! Where two bodies meet, each whole or one face of it: the edges SMLib's imprint of the first by
//! the second makes (`capi/include/smlib.h`, "Imprint": each face the tool meets is cut along the
//! intersection). SMLib intersects the faces' surfaces and trims each curve to both faces, so an
//! edge it makes is exactly where they meet: its record curve (a B-spline SMLib fitted within its
//! tolerance, or the line, circle or ellipse it is) on its interval. Which edges are new comes from
//! the imprint's own history: an edge no edge of either operand became.

use crate::body::{Body, MeshTolerance};
use crate::{KernelError, Result};

pub use solidcraft_kernel_api::op_values::MeetingEdge;

fn failed(what: &str, e: impl crate::Cause) -> KernelError {
    crate::smlib_error(format!("SMLib intersection curve: {what}"), e)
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
/// of the one by the other makes, with points read from that edge at `chord` mm. Empty where
/// they do not meet.
///
/// An edge the imprint places inside a face without cutting it counts (`imprint_edges`): where
/// `b` stops inside a face of `a` (a wall swept from a spline meeting a face wider than it), the
/// curve where they meet cuts no face, and the imprint's face-cut flag alone said they met
/// nowhere (solidcore#3563).
pub fn meeting_edges(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>, chord: f64) -> Result<Vec<MeetingEdge>> {
    let (a, b) = (part(a, a_face)?, part(b, b_face)?);
    let ta = a.smlib()?.tagged(0).map_err(|e| failed("tag", e))?;
    let tb = b.smlib()?.tagged(1).map_err(|e| failed("tag", e))?;
    let Some(cut) = ta.imprint_edges(&tb).map_err(|e| failed("imprint", e))? else { return Ok(Vec::new()) };
    let history = cut.history().map_err(|e| failed("history", e))?;
    let (body, order) = crate::native::body_from_smlib_ordered(&cut)?;
    let order = order.ok_or_else(|| failed("history", "the imprint's edges cannot be numbered"))?;
    let record = body.record();
    let tolerance = MeshTolerance::chord(chord);
    let size = body.size();
    let mut out = Vec::new();
    for (i, edge) in history.edges.iter().enumerate() {
        if !edge.origins.is_empty() {
            continue;
        }
        let at = if order.edges.is_empty() { Some(i) } else { order.edges.get(i).copied() };
        let absent = || failed("history", format!("edge {i} is not in the imprinted body"));
        let at = at.ok_or_else(absent)?;
        let e = record.edges.get(at).ok_or_else(absent)?;
        let points = solidcore_tess::edge_curve_points(record, at, tolerance, size).map_err(crate::tess_error)?.into_iter().map(Into::into).collect();
        out.push(MeetingEdge { curve: e.parameters().clone(), interval: e.interval, points });
    }
    Ok(out)
}
