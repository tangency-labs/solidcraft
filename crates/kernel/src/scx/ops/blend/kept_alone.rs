//! A Fillet saved before a round of several edges could keep a face's far edge (scx PF7336, Brett's
//! D123, behaviour decision 214): [`FilletOverflow::KeepAlone`].
//!
//! Until then scx kept an outside far edge only in a blend of one edge. In one of several it rolled
//! past, but still kept the foot of a wall (decision 179) and the rim of a groove a ball sits in.
//! `EdgeOverflow::RollPast` crosses those two as well, so it is asked for only where scx, keeping
//! edges, kept an outside edge that it rolled past then. What scx kept is read from the faces it
//! made. The edges are counted on the blend scx is asked for, with tangent chains followed. A run of
//! pieces of one line or circle that scx joins is one edge, as it was then.

use std::collections::BTreeSet;

use scx_blend::{BlendAsk, BlendOptions, Blended, EdgeOverflow, InsertError, MadeBlend};
use scx_bodyq::Convexity;
use scx_brep::op::{NotHonoured, WarningKind};
use scx_brep::{Brep, EdgeId, Entity};
use scx_num::error::ErrorKind;
use solidcraft_kernel_api::modelling::FilletOverflow;

use crate::body::Body;
use crate::failure::location::Site;

/// The feature notice of an older fillet of several edges built rolling past a far edge, as it was.
const ROLLS_PAST_AS_SAVED: &str =
    "This fillet is from before a fillet of several edges could keep the far edge of a face it is wider than, so it still rolls past that edge";
/// What the user can do about it.
const ASK_TO_KEEP: &str = "To keep the edge, turn Keep Edges off and on again in the fillet.";
/// The feature notice of an older fillet whose old shape no setting gives.
const NOT_AS_SAVED: &str = "This fillet is from before a fillet of several edges could keep the far edge of a face it is wider than. It can't be built as it was, because another of its rounds keeps a groove's rim or a wall's foot, so its shape changed: it now keeps that far edge";

/// The feature notice of a copy of an older fillet: an older build gave every copy so.
const COPY_ROLLS_PAST: &str =
    "The copied fillet is from before copies could keep the far edge of a face it is wider than, so its copy still rolls past that edge";

/// The most edges a notice names.
const NAMED: usize = 3;

/// How the blend [`chosen`] gives stands to the older rule, with the picked edges it is about.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Note {
    /// Built rolling past the far edge beside these, as it was; none are named where scx refused to
    /// keep one and did not say which.
    RolledPast(Vec<EdgeId>),
    /// Built keeping the far edge beside these, which it was not: rolling past gives up another
    /// edge that was kept.
    Changed(Vec<EdgeId>),
    /// A copy of an older fillet built rolling past the far edges beside these, as every copy was.
    CopyRolledPast(Vec<EdgeId>),
}

/// The blend of `asks` on `brep` under `opts`, by the older rule where this thread's
/// [`super::FilletOverflowScope`] holds it ([`chosen`]), which is then said on the feature.
pub(super) fn blend_by_rule(brep: &Brep, asks: &[BlendAsk], opts: &BlendOptions) -> Result<Blended, InsertError> {
    let (done, note) = chosen(brep, asks, opts)?;
    if let Some(note) = note {
        let (said, edges, then) = match &note {
            Note::RolledPast(edges) => (ROLLS_PAST_AS_SAVED, edges, ASK_TO_KEEP),
            Note::Changed(edges) => (NOT_AS_SAVED, edges, "Check it."),
            Note::CopyRolledPast(edges) => (COPY_ROLLS_PAST, edges, ASK_TO_KEEP),
        };
        let places = places(brep, None, edges);
        let beside = match edges.len() {
            0 => String::new(),
            1 => format!(" beside the edge at {places}"),
            _ => format!(" beside the edges at {places}"),
        };
        crate::validation::notice_once(format!("{said}{beside}. {then}"), Vec::new());
    }
    Ok(done)
}

/// [`blend_by_rule`], with what is to be said of it rather than saying it.
///
/// # Errors
///
/// scx's refusal: of the blend rolling past, where the older rule asks for that.
pub(super) fn chosen(brep: &Brep, asks: &[BlendAsk], opts: &BlendOptions) -> Result<(Blended, Option<Note>), InsertError> {
    let blend = |opts: &BlendOptions| crate::scx::with_cx(|cx| scx_blend::blend_with(brep, asks, opts, cx));
    if super::overflow_held() == Some(FilletOverflow::CopyRollsPast) {
        let past = blend(opts)?;
        let keeping = BlendOptions { edge_overflow: EdgeOverflow::KeepEdges, ..opts.clone() };
        let edges = match blend(&keeping) {
            Err(e) if e.kind() == ErrorKind::Cancelled => return Err(e),
            // No round keeps the edge: rolling past is what the fillet itself does there.
            Err(_) => Vec::new(),
            Ok(kept) => {
                let on_edge = kept.made.iter().filter(|m| matches!(m.blend(), MadeBlend::OnEdge(_)));
                on_edge.map(scx_blend::MadeFace::edge).collect::<BTreeSet<_>>().into_iter().collect()
            }
        };
        let note = (!edges.is_empty()).then_some(Note::CopyRolledPast(edges));
        return Ok((past, note));
    }
    let kept = blend(opts);
    let picked: BTreeSet<EdgeId> = asks.iter().flat_map(|a| a.edges.iter().copied()).collect();
    if super::overflow_held() != Some(FilletOverflow::KeepAlone) || opts.edge_overflow != EdgeOverflow::KeepEdges || picked.len() < 2 {
        return kept.map(|done| (done, None));
    }
    let outside = match &kept {
        Err(e) if e.kind() == ErrorKind::Cancelled => return kept.map(|done| (done, None)),
        // The round that keeps an edge may be the one refused: rolling past is what was asked then.
        Err(_) => Vec::new(),
        Ok(done) => {
            let (outside, others) = edges_kept(brep, done);
            if outside.is_empty() || joined(brep, &picked, done) {
                return kept.map(|done| (done, None));
            }
            if others {
                return kept.map(|done| (done, Some(Note::Changed(outside))));
            }
            outside
        }
    };
    let past = BlendOptions { edge_overflow: EdgeOverflow::RollPast, ..opts.clone() };
    blend(&past).map(|done| (done, Some(Note::RolledPast(outside))))
}

/// The picked edges of `done` whose rounds keep an outside far edge, which a blend of several edges
/// rolled past, and whether another keeps an edge it kept then too: a wall's foot (an inside edge) or
/// the rim of a groove (the picked edge is an inside one).
fn edges_kept(brep: &Brep, done: &Blended) -> (Vec<EdgeId>, bool) {
    let inside = |e: EdgeId| matches!(scx_bodyq::convex_mid(brep, e, crate::smooth_edges::ANGLE), Ok(Convexity::Concave));
    let (mut outside, mut others) = (Vec::new(), false);
    for made in &done.made {
        let MadeBlend::OnEdge(on) = made.blend() else { continue };
        if inside(on.rim()) || inside(made.edge()) {
            others = true;
        } else if !outside.contains(&made.edge()) {
            outside.push(made.edge());
        }
    }
    (outside, others)
}

/// Whether scx took all of `picked` for one edge: its faces name one of them, and the others were
/// joined to it, as pieces of its line or circle, rather than taken away by its round.
fn joined(brep: &Brep, picked: &BTreeSet<EdgeId>, done: &Blended) -> bool {
    let named: BTreeSet<EdgeId> = done.made.iter().map(scx_blend::MadeFace::edge).filter(|e| picked.contains(e)).collect();
    let taken = |e: EdgeId| {
        done.done
            .report
            .warnings
            .iter()
            .any(|w| w.entity == Entity::Edge(e) && matches!(w.kind, WarningKind::PickNotHonoured { why: NotHonoured::TakenByRound { .. } }))
    };
    let Some(&whole) = named.first().filter(|_| named.len() == 1) else { return false };
    picked.iter().all(|&e| e == whole || !taken(e) && one_curve(brep, e, whole))
}

/// Whether edges `a` and `b` of `brep` lie on one line or one circle, within its resolution.
fn one_curve(brep: &Brep, a: EdgeId, b: EdgeId) -> bool {
    use scx_brep::EdgeShape;
    use scx_curve::Curve;
    let (Some(a), Some(b)) = (brep.edge(a), brep.edge(b)) else { return false };
    let (EdgeShape::Curve { curve: ca, interval: ta }, EdgeShape::Curve { curve: cb, interval: tb }) = (a.shape(), b.shape()) else {
        return false;
    };
    let zone = brep.resolution().approx().mm();
    match (ca, cb) {
        (Curve::Circle(x), Curve::Circle(y)) => scx_curve::circle_gap::one_circle(x, *ta, y, *tb, zone),
        (Curve::Line(_), Curve::Line(_)) => {
            [ta.min(), ta.max()].into_iter().all(|t| cb.invert(ca.point(t), None).is_ok_and(|on| on.into_foot().distance <= zone))
        }
        _ => false,
    }
}

/// The middles of `edges` of `brep` in words, the first [`NAMED`] of them, with
/// their places kept for the feature, on `on`, the body it blends, where it is given.
pub(super) fn places(brep: &Brep, on: Option<&Body>, edges: &[EdgeId]) -> String {
    let mut words = Vec::new();
    for &e in edges {
        let Some(p) = scx_bodyq::edge_middle(brep, e) else { continue };
        // A coordinate that shows as zero is shown without a sign.
        let [x, y, z] = [p.x, p.y, p.z].map(|v| if v.abs() < 5e-4 { 0.0 } else { v });
        let edge = on.and_then(|b| b.edge_index(e));
        let point = Some(solidcraft_values::Vec3::new(p.x, p.y, p.z)).filter(|p| p.is_finite());
        let site = Site { point, edge, body: edge.and(on).cloned(), ..Default::default() };
        words.push(crate::validation::warned_at(format!("({x:.3}, {y:.3}, {z:.3})"), site));
    }
    let more = words.len().saturating_sub(NAMED);
    words.truncate(NAMED);
    let last = if more > 0 { Some(format!("{more} more")) } else { words.pop() };
    match (words.join(", "), last) {
        (first, Some(last)) if !first.is_empty() => format!("{first} and {last}"),
        (_, last) => last.unwrap_or_else(|| "an edge that can't be placed".to_string()),
    }
}
