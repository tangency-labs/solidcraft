//! Where two bodies meet, each whole or one face of it: the edges SMLib's imprint of each by the
//! other makes (`capi/include/smlib.h`, "Imprint": each face the tool meets is cut along the
//! intersection). SMLib intersects the faces' surfaces and trims each curve to both faces, so an
//! edge it makes is exactly where they meet: its record curve (a B-spline SMLib fitted within its
//! tolerance, or the line, circle or ellipse it is) on its interval. Which edges are new comes from
//! the imprint's own history: an edge no edge of either operand became.

use solidcore_record::brep::Edge;
use solidcraft_geom::Aabb3;

use crate::body::{Body, MeshTolerance};
use crate::{KernelError, Result};

pub use solidcraft_kernel_api::op_values::MeetingEdge;

fn failed(what: &str, e: impl crate::Cause) -> KernelError {
    crate::smlib_error(format!("SMLib intersection curve: {what}"), e)
}

/// `body` itself, or its faces `faces` (in its face order) alone as a surface body.
pub(crate) fn part(body: &Body, faces: Option<&[usize]>) -> Result<Body> {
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
/// do not meet, or only along edges both already have.
///
/// The imprint of `a` makes no edge where `a` ends inside a face of `b`, as they meet along `a`'s
/// own edge there; in `b`'s face the same line is new. So the edges `a`'s imprint makes come first,
/// in its order, then those only `b`'s shows ([`along_own_edges`]): either order of the two bodies
/// gives every edge that is new to one of them (#37151). A line both have an edge on is new to
/// neither, so no order gives it. Where only the second imprint fails, the first's edges are the
/// answer.
pub fn meeting_edges(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>, chord: f64) -> Result<Vec<MeetingEdge>> {
    let mut out = Vec::new();
    for met in met(a, a_face, b, b_face)? {
        let more = drawn(&met.cut, &met.edges, chord, met.on_own_edge);
        out.extend(if_found(more, !out.is_empty())?.unwrap_or_default());
    }
    Ok(out)
}

/// What the second imprint adds (`more`); `None`, and a warning, where it failed and the first already
/// `found` edges, which are the answer then. A stop is passed on.
fn if_found<T>(more: Result<T>, found: bool) -> Result<Option<T>> {
    match more {
        Err(e) if found && !stopped(&e) => {
            log::warn!("intersection curve: parts along the first body's own edges are not looked for: {e}");
            Ok(None)
        }
        more => more.map(Some),
    }
}

/// Edges two bodies meet along ([`met`]), as an imprint made them: the imprinted body and the edges'
/// indices in it.
pub(crate) struct Met {
    pub(crate) cut: Body,
    pub(crate) edges: Vec<usize>,
    /// [`MeetingEdge::on_own_edge`].
    pub(crate) on_own_edge: bool,
}

/// The edges [`meeting_edges`] draws, by the imprint that shows them: `a`'s first, then those only
/// `b`'s shows. None is empty.
pub(crate) fn met(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>) -> Result<Vec<Met>> {
    let first = imprinted_edges(a, a_face, b, b_face)?;
    let more = if_found(along_own_edges(a, a_face, b, b_face, first.as_ref()), first.is_some())?.flatten();
    let first = first.map(|(cut, edges)| Met { cut, edges, on_own_edge: false });
    let more = more.map(|(cut, edges)| Met { cut, edges, on_own_edge: true });
    Ok(first.into_iter().chain(more).filter(|met| !met.edges.is_empty()).collect())
}

/// The edges `b`'s imprint by `a` makes that `first` (`a`'s imprint by `b` and its new edges)
/// can't show: those on one of `a`'s own edges. An ordinary crossing is new in both, so it is left
/// out here, as is an edge that one of `first`'s covers or lies on. All of them where `first` has
/// none.
fn along_own_edges(
    a: &Body,
    a_face: Option<&[usize]>,
    b: &Body,
    b_face: Option<&[usize]>,
    first: Option<&(Body, Vec<usize>)>,
) -> Result<Option<(Body, Vec<usize>)>> {
    let Some((cut, indices)) = imprinted_edges(b, b_face, a, a_face)? else { return Ok(None) };
    let Some((body, new)) = first else { return Ok(Some((cut, indices))) };
    let own = part(a, a_face)?;
    let edges: Vec<usize> = (0..own.record().edges.len()).collect();
    let tol = crate::surface_extend::on_tolerance(a, b);
    let mut kept = Vec::new();
    for at in indices {
        // An ordinary crossing is one of the first's edges, so those are asked first.
        if lies_on(&cut, at, body, new, tol)? || !lies_on(&cut, at, &own, &edges, tol)? {
            continue;
        }
        let mut shown = false;
        for n in new {
            shown = shown || lies_on(body, *n, &cut, &[at], tol)?;
        }
        if !shown {
            kept.push(at);
        }
    }
    Ok(Some((cut, kept)))
}

/// Whether edge `at` of `cut` lies within `tol` of one of the edges `edges` of `body` over its whole
/// interval. Edges whose box is out of reach of its own are not asked: the kernel cuts a pair it
/// can't prove into many pieces before it gives up, as it does for two parallel lines far apart.
pub(crate) fn lies_on(cut: &Body, at: usize, body: &Body, edges: &[usize], tol: f64) -> Result<bool> {
    part_lies_on(cut, at, None, body, edges, tol)
}

/// [`lies_on`] of the part `over` of the edge, in its curve's parameter; all of it with `None`.
pub(crate) fn part_lies_on(cut: &Body, at: usize, over: Option<[f64; 2]>, body: &Body, edges: &[usize], tol: f64) -> Result<bool> {
    let e = cut.record().edges.get(at).ok_or_else(|| failed("history", format!("edge {at} is not in the imprinted body")))?;
    let hold = edge_box(e);
    // Twice the tolerance: room for rounding, so no edge the kernel would accept is left out.
    let apart = |other: &Edge| hold.zip(edge_box(other)).is_some_and(|(x, y)| crate::body::shell_groups::boxes_separate(x, y, 2.0 * tol));
    let near: Vec<usize> = edges.iter().copied().filter(|&i| !body.record().edges.get(i).is_some_and(apart)).collect();
    if near.is_empty() {
        return Ok(false);
    }
    let form = body.ops_body_result("SMLib intersection curve", || failed("edges", "the body has no solidcore form"))?;
    let (ops, order) = &*form;
    ops.curve_on_edges(order, &near, e.parameters(), over.unwrap_or(e.interval), tol)
        .map_err(|e| crate::body::ops_failure("SMLib intersection curve: edges", e))
}

/// A box holding edge `e`; `None` where none is proved (an intersection curve, solved off its
/// leader).
pub(crate) fn edge_box(e: &Edge) -> Option<Aabb3> {
    let mut b = Aabb3::EMPTY;
    crate::body::edge_curve_bounds(e.parameters(), e.interval, &mut b)?;
    Some(b)
}

/// Whether `e` is work that was stopped, or came while it was being stopped: no answer.
fn stopped(e: &KernelError) -> bool {
    matches!(e, KernelError::Stopped(_)) || crate::watch::cancelled() || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped())
}

/// The edges `indices` of the imprinted `body`, each with its polyline at `chord`.
pub(crate) fn drawn(body: &Body, indices: &[usize], chord: f64, on_own_edge: bool) -> Result<Vec<MeetingEdge>> {
    let record = body.record();
    let tolerance = MeshTolerance::chord(chord);
    let size = body.size();
    let mut out = Vec::new();
    for &at in indices {
        let e = record.edges.get(at).ok_or_else(|| failed("history", format!("edge {at} is not in the imprinted body")))?;
        let points = solidcore_tess::edge_curve_points(record, at, tolerance, size).map_err(crate::tess_error)?.into_iter().map(Into::into).collect();
        out.push(MeetingEdge { curve: e.parameters().clone(), interval: e.interval, points, on_own_edge });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What only the second imprint shows and can't be drawn is left out where the first gave a curve, as
    /// before the two were drawn alike; with nothing found it is the refusal.
    #[test]
    fn a_failed_second_imprint_leaves_the_first_ones_edges() {
        let failed = || Err::<usize, _>(KernelError::Failed("not drawn".into()));
        assert!(matches!(if_found(failed(), true), Ok(None)));
        assert!(matches!(if_found(failed(), false), Err(KernelError::Failed(_))));
        assert!(matches!(if_found(Err::<usize, _>(KernelError::Stopped("stopped".into())), true), Err(KernelError::Stopped(_))));
        assert!(matches!(if_found(Ok(3), true), Ok(Some(3))));
    }
}
