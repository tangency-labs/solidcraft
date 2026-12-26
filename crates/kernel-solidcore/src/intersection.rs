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

/// An edge the imprint places inside a face without cutting it counts (`imprint_edges`): where
/// `b` stops inside a face of `a` (a wall swept from a spline meeting a face wider than it), the
/// curve where they meet cuts no face, and the imprint's face-cut flag alone said they met
/// nowhere (solidcore#3563).
fn imprint(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>) -> Result<Option<solidcraft_smlib::Brep>> {
    let (a, b) = (part(a, a_face)?, part(b, b_face)?);
    let ta = a.smlib()?.tagged(0).map_err(|e| failed("tag", e))?;
    let tb = b.smlib()?.tagged(1).map_err(|e| failed("tag", e))?;
    ta.imprint_edges(&tb).map_err(|e| failed("imprint", e))
}

fn new_edges(cut: &solidcraft_smlib::Brep) -> Result<impl Iterator<Item = usize>> {
    let history = cut.history().map_err(|e| failed("history", e))?;
    Ok(history.edges.into_iter().enumerate().filter_map(|(i, e)| e.origins.is_empty().then_some(i)))
}

/// Whether the imprint makes an edge that neither operand already had.
pub(crate) fn has_meeting_edges(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>) -> Result<bool> {
    let Some(cut) = imprint(a, a_face, b, b_face)? else { return Ok(false) };
    let has_edge = new_edges(&cut)?.next().is_some();
    Ok(has_edge)
}

/// The imprint's body and the indices of its new edges in record order numbering.
pub(crate) fn imprinted_edges(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>) -> Result<Option<(Body, Vec<usize>)>> {
    let Some(cut) = imprint(a, a_face, b, b_face)? else { return Ok(None) };
    let indices: Vec<_> = new_edges(&cut)?.collect();
    if indices.is_empty() {
        return Ok(None);
    }
    let (body, order) = crate::native::body_from_smlib_ordered(&cut)?;
    let order = order.ok_or_else(|| failed("history", "the imprint's edges cannot be numbered"))?;
    let indices = indices
        .into_iter()
        .map(|i| {
            let at = if order.edges.is_empty() { Some(i) } else { order.edges.get(i).copied() };
            at.filter(|&at| at < body.record().edges.len()).ok_or_else(|| failed("history", format!("edge {i} is not in the imprinted body")))
        })
        .collect::<Result<_>>()?;
    Ok(Some((body, indices)))
}

/// What [`imprinted_edges`] gives for one body cut by the other.
pub(crate) type Imprinted = Result<Option<(Body, Vec<usize>)>>;

/// [`imprinted_edges`] of `piece` by face `face` of `body`, and of that face by `piece`: two
/// booleans that share nothing, made beside each other ([`beside`]).
pub(crate) fn imprinted_both_ways(piece: &Body, body: &Body, face: usize) -> [Imprinted; 2] {
    beside(|first| if first { imprinted_edges(piece, None, body, Some(&[face])) } else { imprinted_edges(body, Some(&[face]), piece, None) })
}

/// `of(true)` and `of(false)`, two pieces of kernel work that share nothing, made beside each
/// other ([`crate::par::map_on_threads`]): each has the answer it has alone. The code of a refusal
/// ([`crate::failure`]) comes with it; one is kept, so where both refuse it is the first's, which
/// a caller that stops at a refusal gives. In turn where the kernel counts its work
/// ([`solidcraft_smlib::stop::within_polls`]), so that the count stays the same.
pub(crate) fn beside<R: Send>(of: impl Fn(bool) -> Result<R> + Sync) -> [Result<R>; 2] {
    let coded = |first: bool| {
        of(first).map_err(|e| {
            let code = crate::failure::code_for(&e);
            Box::new((e, code))
        })
    };
    let [first, second] = if solidcraft_smlib::stop::token().is_some_and(|t| t.counts_polls()) {
        [true, false].map(coded)
    } else {
        let mut made = crate::par::map_on_threads(&[true, false], 2, |&first| coded(first)).into_iter();
        // (`None` where the item panicked: made again here, where the panic is this caller's)
        [true, false].map(|first| made.next().flatten().unwrap_or_else(|| coded(first)))
    };
    let keep = |refusal: Box<(KernelError, Option<crate::ErrorCode>)>| crate::failure::remember(refusal.0, refusal.1);
    let second = second.map_err(keep);
    [first.map_err(keep), second]
}

/// Where `a` (or its faces `a_face`) meets `b` (or its faces `b_face`): every edge SMLib's imprint
/// makes, with a polyline for drawing it at the requested `chord` tolerance. Empty where they
/// do not meet.
pub fn meeting_edges(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>, chord: f64) -> Result<Vec<MeetingEdge>> {
    let Some((body, indices)) = imprinted_edges(a, a_face, b, b_face)? else { return Ok(Vec::new()) };
    let record = body.record();
    let tolerance = MeshTolerance::chord(chord);
    let size = body.size();
    let mut out = Vec::new();
    for at in indices {
        let e = record.edges.get(at).ok_or_else(|| failed("history", format!("edge {at} is not in the imprinted body")))?;
        let points = solidcore_tess::edge_curve_points(record, at, tolerance, size).map_err(crate::tess_error)?.into_iter().map(Into::into).collect();
        out.push(MeetingEdge { curve: e.parameters().clone(), interval: e.interval, points });
    }
    Ok(out)
}
