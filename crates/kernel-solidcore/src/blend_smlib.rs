//! Fillets and chamfers through SMLib.
//!
//! Each kernel entry point ([`crate::fillet`], [`crate::chamfer`], …) hands its arguments here
//! unchanged: the body goes into SMLib as its schema 4 record (healed where SMLib's check refuses
//! it as given), tagged as operand 0; each point picks the body's nearest edge in its own edge
//! order, and SMLib is given that edge's midpoint, which no other edge is as near to (a point at
//! a vertex between two edges would leave SMLib to choose); SMLib blends exactly those edges and
//! the corners where they meet (a pick's tangent chain is the caller's to ask for,
//! [`crate::tangent_chain`]), its check must pass, and the result comes
//! back decoded with its geometry checked. An option SMLib has no construction for is refused as
//! "not supported yet".
//!
//! The history is SMLib's tags, renumbered into the body's orders; a blend face, which SMLib
//! leaves untagged, comes from the edge it replaces ([`solidcraft_smlib::history::blends`]).

use solidcore_record::Vec3;

use crate::blend_variable::RadiusSpline;
use crate::body::Body;
use crate::{FilletTurn, KernelError, Result};

/// What SMLib cannot build yet.
pub(crate) fn unsupported(what: &str) -> KernelError {
    KernelError::Invalid(format!("not supported yet: {what} with the SMLib kernel"))
}

/// A constant-radius round of the edges nearest `edges` ([`crate::fillet`]).
/// The rounds turn at side edges as `turn` says.
pub(crate) fn fillet(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<Body> {
    imp::blend(body, "fillet", Kind::Round(turn), edges, &vec![radius; edges.len()])
}

/// [`fillet`], with the picks whose edges a larger, overflowing round removed whole.
pub(crate) fn fillet_removing(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    let (b, dropped) = imp::blend_dropping(body, "fillet", Kind::Round(turn), edges, &vec![radius; edges.len()], false)?;
    Ok((b, gone(edges, dropped)))
}

/// The picks a blend's `dropped` flags mark: those whose edges a larger, overflowing round
/// removed whole.
fn gone(edges: &[Vec3], dropped: Vec<bool>) -> Vec<Vec3> {
    edges.iter().zip(dropped).filter(|(_, d)| *d).map(|(p, _)| *p).collect()
}

/// [`fillet_removing`] as the caller's last try (solidcore#3466): a round refused as running into
/// an open run of walls square to its face, that its edge runs into at its end, built cut off by
/// those walls carried on.
pub(crate) fn fillet_removing_into_square_walls(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    let (b, dropped) = imp::blend_dropping(body, "fillet", Kind::Round(turn), edges, &vec![radius; edges.len()], true)?;
    Ok((b, gone(edges, dropped)))
}

/// [`chamfer`] as the caller's last try, as [`fillet_removing_into_square_walls`].
pub(crate) fn chamfer_into_square_walls(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    imp::blend_dropping(body, "chamfer", Kind::Chamfer, edges, &vec![distance; edges.len()], true).map(|(b, _)| b)
}

/// Each edge rounded at its own radius ([`crate::fillet_each`]), turning at side edges as `turn`
/// says.
pub(crate) fn fillet_each(body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<Body> {
    if radii.len() != edges.len() {
        return Err(KernelError::Invalid("one radius per edge".into()));
    }
    imp::blend(body, "fillet", Kind::Round(turn), edges, radii)
}

/// A constant-radius round whose corners at `setbacks` (a point at each corner's vertex, and the
/// distance its patch starts along each edge there) are set back ([`crate::fillet_setback`]).
pub(crate) fn fillet_setback(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
    imp::blend_setback(body, edges, &vec![radius; edges.len()], setbacks)
}

/// Where the rounds' contact lines meet at the corner nearest `corner` with rounds of `radius`
/// on `edges` (its edges), as solidcore names it refusing a setback short of that
/// ([`crate::fillet_least_setback`]). `None` where solidcore names none.
pub(crate) fn least_setback(body: &Body, edges: &[Vec3], radius: f64, corner: Vec3) -> Result<Option<f64>> {
    imp::least_setback(body, edges, radius, corner)
}

/// A set-back blend whose corners SMLib leaves open ([`fillet_setback_open`]): the sheet, its
/// history over the body it was made from, and per corner the edges round its hole in order,
/// each its index in the sheet's edge order with whether the face beside it runs it forwards
/// (counter-clockwise about the solid's outward normal).
pub(crate) struct OpenCorners {
    pub(crate) sheet: Body,
    pub(crate) holes: Vec<Vec<(usize, bool)>>,
}

/// [`fillet_setback`] with each set-back corner left open: SMLib builds the rounds up to the
/// corners' setback sections and the curves on the faces between them, and leaves out the patch
/// that would fill each corner, for the caller to fill.
/// `curvature`: the rounds' sections are curvature-continuous ([`fillet_g2`]), else circular.
pub(crate) fn fillet_setback_open(body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)], curvature: bool) -> Result<OpenCorners> {
    let kind = if curvature { Kind::Curvature } else { Kind::Round(FilletTurn::Mitre) };
    imp::blend_setback_open(body, kind, edges, &vec![radius; edges.len()], setbacks)
}

/// Curvature-continuous rounds with the setback of a round of `radius` ([`crate::fillet_g2`]).
pub(crate) fn fillet_g2(body: &Body, edges: &[Vec3], radius: f64) -> Result<Body> {
    fillet_g2_removing(body, edges, radius).map(|(b, _)| b)
}

/// [`fillet_g2`], with the picks whose edges a larger, overflowing round removed whole.
pub(crate) fn fillet_g2_removing(body: &Body, edges: &[Vec3], radius: f64) -> Result<(Body, Vec<Vec3>)> {
    let (b, dropped) = imp::blend_dropping(body, "G2 fillet", Kind::Curvature, edges, &vec![radius; edges.len()], false)?;
    Ok((b, gone(edges, dropped)))
}

/// Rounds `chord` wide from contact to contact ([`crate::fillet_chord`]).
pub(crate) fn fillet_chord(body: &Body, edges: &[Vec3], chord: f64) -> Result<Body> {
    fillet_chord_removing(body, edges, chord).map(|(b, _)| b)
}

/// [`fillet_chord`], with the picks whose edges a larger, overflowing round removed whole.
pub(crate) fn fillet_chord_removing(body: &Body, edges: &[Vec3], chord: f64) -> Result<(Body, Vec<Vec3>)> {
    let (b, dropped) = imp::blend_dropping(body, "chord fillet", Kind::Chord, edges, &vec![chord; edges.len()], false)?;
    Ok((b, gone(edges, dropped)))
}

/// An equal-distance chamfer ([`crate::chamfer`]).
pub(crate) fn chamfer(body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
    imp::blend(body, "chamfer", Kind::Chamfer, edges, &vec![distance; edges.len()])
}

/// A thread's end chamfered by its cone ([`crate::chamfer_end`]).
pub(crate) fn chamfer_end(body: &Body, end: &solidcraft_kernel_api::EndChamfer) -> Result<Body> {
    imp::end(body, end)
}

/// A chamfer `d1` back along the face facing up most (down most with `flip`), the other side by
/// `side` ([`crate::chamfer_sides`]).
pub(crate) fn chamfer_sides(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, flip: bool) -> Result<Body> {
    imp::sides(body, edges, d1, side, flip)
}

/// [`chamfer_sides`] with `d1` back along the face whose outward normal at the middle of its edge
/// leans most along `first` (the first of the edge's two faces where they lean alike).
pub(crate) fn chamfer_sides_along(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, first: Vec3) -> Result<Body> {
    imp::sides_along(body, edges, d1, side, &[first])
}

/// [`chamfer_sides_along`] with each edge's own direction, `firsts[i]` for `edges[i]`, kept for
/// each edge through every turn the edges are built in.
pub(crate) fn chamfer_sides_each_along(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, firsts: &[Vec3]) -> Result<Body> {
    if firsts.len() != edges.len() {
        return Err(KernelError::Invalid("a two-sided chamfer needs one first direction per edge".into()));
    }
    imp::sides_along(body, edges, d1, side, firsts)
}

pub(crate) fn fillet_two_distances(body: &Body, edges: &[Vec3], distances: [f64; 2], flip: bool) -> Result<Body> {
    imp::two_distances(body, edges, distances, flip)
}

/// One edge rounded with the radius `spline` (checked by the caller) along it from the end
/// nearest `start` ([`crate::fillet_variable_spline`]).
pub(crate) fn fillet_variable(body: &Body, edge_at: Vec3, start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    imp::variable(body, edge_at, start, spline)
}

/// The edges at `edges`, one tangent chain, rounded with the radius `spline` (checked by the
/// caller) along the whole chain from its end nearest `start`
/// ([`crate::fillet_variable_spline_chain`]).
pub(crate) fn fillet_variable_chain(body: &Body, edges: &[Vec3], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
    imp::variable_chain(body, edges, start, spline)
}

/// How a pick near no edge is refused ([`picked_edges`]): the start of its message, for a caller
/// that takes that miss as "not on this body" ([`crate::bead::edge_near`]).
pub(crate) const NO_EDGE_NEAR: &str = "no edge near the pick";

/// The edges `picks` select, in the body's edge order, as a blend resolves them, and per edge
/// whether a pick passes it over (a seam or a smooth join: never a blend's edge) where the picks
/// needed that worked out, else empty.
pub(crate) fn picked_edges(body: &Body, picks: &[Vec3]) -> Result<(Vec<usize>, Vec<bool>)> {
    let picked = imp::resolve(body, picks)?;
    Ok((picked.edges.clone(), picked.hidden.get().cloned().unwrap_or_default()))
}

/// Per edge of `body`, whether a pick passes it over: a seam or a smooth join.
#[cfg(test)]
pub(crate) fn passed_over(body: &Body) -> Result<Vec<bool>> {
    imp::resolve(body, &[])?.hidden(body)
}

/// The edges `picks` select, each once, then the other edges of their tangent chain
/// ([`crate::blend::chain_of`], whose angles are fixed), and how many the picks took. Walked once
/// for the same picks on the same body, as those are resolved once ([`imp::resolve`]): it is
/// kept with them, as indices alone. A walk that fails or is stopped is not kept, and stopped work
/// and work on a budget of its own walk again, which then ends as it always has.
pub(crate) fn chain_of_picks(body: &Body, picks: &[Vec3]) -> Result<(Vec<usize>, usize)> {
    let picked = imp::resolve(body, picks)?;
    if let Some(kept) = picked.chain.get()
        && !crate::blend::cancelled()
        && solidcore_ops::fuel::current() == solidcore_ops::fuel::Fuel::Default
    {
        picked.note_asked();
        return Ok(kept.clone());
    }
    let mut seeds: Vec<usize> = Vec::new();
    for &e in &picked.edges {
        if !seeds.contains(&e) {
            seeds.push(e);
        }
    }
    #[cfg(test)]
    imp::WALKS.with(|n| n.set(n.get() + 1));
    // Not walked under a lock: two threads that ask at once both walk, to the same chain.
    let watch = solidcore_ops::session::proofs_watch();
    let chain = crate::blend::chain_of_picked(body, &seeds, || picked.hidden(body))?;
    if solidcore_ops::session::proofs_asked_since(watch) {
        picked.asked.store(true, std::sync::atomic::Ordering::Release);
    }
    Ok(picked.chain.get_or_init(|| (chain, seeds.len())).clone())
}

/// The edges within a pick's reach of a point ([`edges_near`]).
#[derive(Default)]
pub(crate) struct EdgesNear {
    /// Those a blend can take.
    pub sharp: Vec<usize>,
    /// The seams and smooth joins.
    pub hidden: Vec<usize>,
}

/// The edges that lie within a pick's reach of each of `points`, measured on their curves.
pub(crate) fn edges_near(body: &Body, points: &[Vec3]) -> Result<Vec<EdgesNear>> {
    imp::edges_near(body, points)
}

/// The edges `picks` select, as [`picked_edges`], and the point halfway along each, on its curve:
/// the point a blend picks it by.
pub(crate) fn picked_middles(body: &Body, picks: &[Vec3]) -> Result<(Vec<usize>, Vec<Vec3>)> {
    let picked = imp::resolve(body, picks)?;
    Ok((picked.edges.clone(), picked.points.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect()))
}

/// Whether the edge a pick at `at` selects on `body` runs through `at`, within a millionth of
/// the body's size: an edge picked by its middle on an earlier body is still there, where it was.
pub(crate) fn edge_still_at(body: &Body, at: Vec3) -> bool {
    imp::resolve(body, &[at]).is_ok_and(|picked| imp::still_at(body, &picked, &[at]))
}

#[derive(Clone, Copy)]
enum Kind {
    /// Constant-radius rounds, turning at side edges as the [`FilletTurn`] says.
    Round(FilletTurn),
    Curvature,
    Chord,
    Chamfer,
}

mod imp {
    use solidcraft_geom::prelude::*;
    use std::collections::{BTreeSet, HashMap, VecDeque};
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};

    use solidcore_record::Vec3;
    use solidcraft_smlib::{Blend, Brep, ChamferSecond, Error as SmError, Turn};

    use super::Kind;
    use crate::blend_variable::RadiusSpline;
    use crate::body::{Body, WeakBodyIdentity};
    use crate::history::{BodyHistory, Change, EdgeOrigin, FaceOrigin, History};
    use crate::native::{body_from_smlib_ordered, smlib_operand_ordered, smlib_round_shaft_copy_ordered};
    use crate::{KernelError, Result, guard, record};

    fn failed(what: &str, step: &str, e: impl crate::Cause) -> KernelError {
        crate::smlib_error(format!("SMLib {what}: {step}"), e)
    }

    /// How far a pick may lie from its edge.
    fn pick_tolerance(body: &Body) -> f64 {
        body.size() * 0.05 + 1e-3
    }

    /// Picks resolved lately ([`resolve`]), kept with all that decides them.
    struct Resolved {
        body: WeakBodyIdentity,
        size: u64,
        /// "Certify geometry", and the faces built without it: how a smooth join is told reads both.
        certified: bool,
        unchecked: Vec<usize>,
        picks: Vec<[u64; 3]>,
        picked: Arc<Picked>,
    }

    static RESOLVED: Mutex<VecDeque<Resolved>> = Mutex::new(VecDeque::new());
    /// Resolved picks kept at most, the oldest going first. Room for all in the tests, whose
    /// threads share the list: one must not push out what another counts on.
    const MOST_RESOLVED: usize = if cfg!(test) { 4096 } else { 16 };

    #[cfg(test)]
    thread_local! {
        /// The picks this thread resolved afresh, for the tests.
        pub(super) static AFRESH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The tangent chains this thread walked for picks ([`super::chain_of_picks`]), for the tests.
        pub(super) static WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// [`resolve_afresh`], once for the same picks on the same body: the command, its feature, the
    /// blend and its checks each ask, and so does every step of a dragged size. What it gives is
    /// a pure function of what [`Resolved`] holds, matched to the bit. Only for a body whose mesh
    /// is its own ([`Body::mesh_flagged_for_itself`]): a placed copy's comes from its original.
    pub(super) fn resolve(body: &Body, picks: &[Vec3]) -> Result<Arc<Picked>> {
        if !body.mesh_flagged_for_itself() {
            return resolve_afresh(body, picks).map(Arc::new);
        }
        let size = body.size().to_bits();
        let certified = solidcore_ops::session::certifies();
        let bits: Vec<[u64; 3]> = picks.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect();
        let recent = || RESOLVED.lock().unwrap_or_else(PoisonError::into_inner);
        let same =
            |r: &Resolved| r.size == size && r.certified == certified && r.picks == bits && r.body.matches(body) && r.unchecked == body.placing.fast;
        let found = recent().iter().find(|&r| same(r)).map(|r| r.picked.clone());
        if let Some(picked) = found {
            picked.note_asked();
            return Ok(picked);
        }
        let watch = solidcore_ops::session::proofs_watch();
        let mut picked = resolve_afresh(body, picks)?;
        *picked.asked.get_mut() = solidcore_ops::session::proofs_asked_since(watch);
        let picked = Arc::new(picked);
        // Stopped work can leave an edge's smoothness undecided.
        if crate::blend::cancelled() {
            return Ok(picked);
        }
        let mut kept = recent();
        kept.retain(|r| r.body.is_alive());
        if kept.len() >= MOST_RESOLVED {
            kept.pop_front();
        }
        kept.push_back(Resolved {
            body: body.weak_identity(),
            size,
            certified,
            unchecked: body.unchecked_faces(),
            picks: bits,
            picked: picked.clone(),
        });
        Ok(picked)
    }

    /// `body`'s mesh for picks, and per edge whether a pick passes it over (a seam or a smooth join).
    fn mesh_and_hidden(body: &Body) -> Result<(Arc<solidcraft_geom::Mesh>, Vec<bool>)> {
        let tolerance = crate::MeshTolerance::chord(pick_chord(body));
        // A body another kernel holds and meshes: its edges are flagged as its kernel flags them,
        // and no record of it is made to measure them again.
        let held = body.held_mesh(&tolerance);
        let flagged = held.is_some() || body.mesh_flagged_for_itself();
        let mesh = match held {
            Some(mesh) => Arc::new(mesh?),
            None => body.mesh_shared(&tolerance)?,
        };
        // A B-rep body's mesh comes with its edges flagged for this body ([`Body::flag_mesh_edges`]):
        // the same seams and smooth joins, not measured again.
        let measured = (!flagged).then(|| (crate::topo::seam_flags(body, &mesh), crate::smooth_edges::flags(body, &mesh).0));
        let (seams, smooth) = measured.as_ref().map_or((&mesh.seams, &mesh.smooth_edges), |(seams, smooth)| (seams, smooth));
        let hidden = (0..mesh.edges.len()).map(|i| seams.get(i).copied().unwrap_or(false) || smooth.get(i).copied().unwrap_or(false)).collect();
        Ok((mesh, hidden))
    }

    /// The chord of the polylines picks are first measured to.
    fn pick_chord(body: &Body) -> f64 {
        (body.size() * 2e-3).max(1e-3)
    }

    /// A box that holds the curve edge `i` is measured on ([`edge_curve`]). `None` for a curve no such box is known of.
    fn curve_box(e: &solidcore_record::brep::Edge) -> Option<LineBox> {
        use solidcore_record::brep::Curve;
        let conic = |frame: &solidcore_record::brep::Frame, [a, b]: [f64; 2]| {
            let mut held = LineBox(frame.origin, frame.origin);
            for (((lo, hi), x), y) in held.0.iter_mut().zip(held.1.iter_mut()).zip(frame.x_axis).zip(frame.y_axis) {
                let out = (a * x * a * x + b * y * b * y).sqrt();
                *lo -= out;
                *hi += out;
            }
            held
        };
        let curve = e.parameters();
        let held = match curve {
            Curve::Circle { frame, radius } => conic(frame, [*radius, *radius]),
            Curve::Ellipse { frame, radii } => conic(frame, *radii),
            // (the hull of its control points, which holds it where every weight is positive)
            Curve::RationalSpline { homogeneous, .. } if !homogeneous.iter().all(|h| h[3] > 0.0) => return None,
            Curve::SurfaceIntersection { .. } => return None,
            _ => {
                let mut hull = solidcraft_geom::Aabb3::EMPTY;
                crate::body::curve_hull(curve, e.interval, &mut hull);
                LineBox([hull.min.x, hull.min.y, hull.min.z], [hull.max.x, hull.max.y, hull.max.z])
            }
        };
        held.0.iter().zip(&held.1).all(|(lo, hi)| lo.is_finite() && hi.is_finite() && lo <= hi).then_some(held)
    }

    /// [`resolve_afresh`] without a mesh: each pick's nearest edge by the curves alone, the
    /// farther edges ruled out by boxes that hold theirs. `None` for the whole of it to be done with the
    /// mesh: where an edge has no such box or no curve, where another edge is as near as the
    /// nearest (which of them a pick takes depends on the edges it passes over), and where a pick
    /// is near none.
    fn nearest_on_curves(body: &Body, picks: &[Vec3]) -> Option<Picked> {
        let (reach, tie) = (pick_tolerance(body), pick_tie(body));
        let boxes: Vec<LineBox> = body.kernel_record().edges.iter().map(curve_box).collect::<Option<_>>()?;
        let one = |p: &Vec3| -> Option<(usize, Vec3)> {
            let far: Vec<f64> = boxes.iter().map(|b| b.distance(*p)).collect();
            let (first, _) = far.iter().enumerate().min_by(|(_, a), (_, b)| a.total_cmp(b))?;
            let mut best = (exact_distance(body, first, *p)?, first);
            // The next nearest edge: no nearer than its curve, or its box where that is not measured.
            let mut next = f64::INFINITY;
            let within = best.0 + 2.0 * tie;
            let mut near: Vec<(f64, usize)> = far.into_iter().enumerate().filter(|&(i, d)| i != first && d <= within).map(|(i, d)| (d, i)).collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (d, i) in near {
                if d > best.0 + 2.0 * tie {
                    break;
                }
                let d = exact_distance(body, i, *p)?;
                if d < best.0 {
                    next = best.0;
                    best = (d, i);
                } else {
                    next = next.min(d);
                }
            }
            (best.0 <= reach && next > best.0 + 2.0 * tie).then_some(())?;
            Some((best.1, exact_middle(body, best.1)?))
        };
        let found: Vec<(usize, Vec3)> = if picks.len() > 8 {
            crate::par::map_on_threads(picks, 16, one).into_iter().map(Option::flatten).collect::<Option<_>>()?
        } else {
            picks.iter().map(one).collect::<Option<_>>()?
        };
        Some(Picked {
            edges: found.iter().map(|(i, _)| *i).collect(),
            points: found.iter().map(|(_, mid)| [mid.x, mid.y, mid.z]).collect(),
            hidden: OnceLock::new(),
            chain: OnceLock::new(),
            asked: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Edges nearer a pick than this to its nearest are as near.
    fn pick_tie(body: &Body) -> f64 {
        (body.size() * 1e-6).max(1e-6)
    }

    /// The edges `picks` select: each one's index in the body's edge order and the point halfway
    /// along it, on its curve ([`exact_middle`]), for SMLib to pick. A pick as near to a smooth
    /// join (a seam where a face meets itself, or faces meeting tangentially: never a blend's
    /// edge) as to a sharp edge, such as one at the vertex where a cylinder's seam meets its rim,
    /// takes the sharp edge.
    fn resolve_afresh(body: &Body, picks: &[Vec3]) -> Result<Picked> {
        #[cfg(test)]
        AFRESH.with(|n| n.set(n.get() + 1));
        let _span = solidcraft_profile::span("kernel", "resolve_picks");
        if picks.iter().any(|p| !p.is_finite()) {
            return Err(KernelError::Invalid("edge picks must be finite points".into()));
        }
        if !picks.is_empty()
            && body.mesh_flagged_for_itself()
            && let Some(picked) = nearest_on_curves(body, picks)
        {
            return Ok(picked);
        }
        let chord = pick_chord(body);
        let (mesh, hidden) = mesh_and_hidden(body)?;
        let reach = pick_tolerance(body);
        let tie = pick_tie(body);
        let mut out = Picked {
            edges: Vec::with_capacity(picks.len()),
            points: Vec::with_capacity(picks.len()),
            hidden: OnceLock::new(),
            chain: OnceLock::new(),
            asked: std::sync::atomic::AtomicBool::new(false),
        };
        let boxes: Vec<LineBox> = if picks.is_empty() { Vec::new() } else { mesh.edges.iter().map(|line| LineBox::of(line)).collect() };
        // How far a pick is from each edge's polyline, and from the nearest. A polyline is up to
        // `chord` off its edge, which may be more than the edges are apart: those that close are
        // measured on their curves. An edge whose box is clearly past those is left at an infinite
        // distance, unless `all`.
        let near_polylines = |p: Vec3, all: bool| {
            let polyline = |i: usize| mesh.edges.get(i).map_or(f64::INFINITY, |line| along(line, p));
            let far: Vec<f64> = boxes.iter().map(|b| b.distance(p)).collect();
            let mut nearest = far.iter().enumerate().min_by(|(_, a), (_, b)| a.total_cmp(b)).map_or(f64::INFINITY, |(i, _)| polyline(i));
            let mut near = Vec::with_capacity(far.len());
            for (i, far) in far.iter().enumerate() {
                let d = if !all && *far > nearest + 2.1 * chord { f64::INFINITY } else { polyline(i) };
                nearest = nearest.min(d);
                near.push(d);
            }
            (near, nearest)
        };
        // The curves sampled so far: picks beside each other measure the same edges.
        let mut sampled: HashMap<usize, Option<Vec<Vec3>>> = HashMap::new();
        // Many picks: the curves they will measure are sampled beside each other first.
        if picks.len() > 8 && body.held_body().is_none() {
            let mut wanted: BTreeSet<usize> = BTreeSet::new();
            for p in picks {
                let (near, nearest) = near_polylines(*p, false);
                wanted.extend(near.iter().enumerate().filter(|(_, d)| **d <= nearest + 2.0 * chord).map(|(i, _)| i));
            }
            let wanted: Vec<usize> = wanted.into_iter().take(MOST_SAMPLED).collect();
            let lines = crate::par::map_on_threads(&wanted, 16, |&i| curve_points(body, i));
            // (one whose thread failed is sampled in its turn)
            sampled.extend(wanted.into_iter().zip(lines).filter_map(|(i, line)| Some((i, line?))));
        }
        for p in picks {
            let mut measure = |all: bool| {
                let (near, nearest) = near_polylines(*p, all);
                // The nearest edge, and the nearest that is no seam.
                let (mut any, mut edge): (Option<(f64, usize)>, Option<(f64, usize)>) = (None, None);
                for (i, d) in near.iter().copied().enumerate() {
                    let d = if d <= nearest + 2.0 * chord {
                        if sampled.len() >= MOST_SAMPLED && !sampled.contains_key(&i) {
                            sampled.clear();
                        }
                        let line = sampled.entry(i).or_insert_with(|| curve_points(body, i));
                        line.as_ref().map_or(d, |line| along(line, *p))
                    } else {
                        d
                    };
                    let seam = hidden.get(i).copied().unwrap_or(false);
                    for (slot, take) in [(&mut any, true), (&mut edge, !seam)] {
                        if take && slot.is_none_or(|(bd, _)| d < bd) {
                            *slot = Some((d, i));
                        }
                    }
                }
                (any, edge, nearest + 2.0 * chord)
            };
            let (mut any, mut edge, reach_of_near) = measure(false);
            // The edges left out are all farther than that, so neither the nearest nor as near.
            if any.is_none_or(|(d, _)| d + tie > reach_of_near) {
                (any, edge, _) = measure(true);
            }
            let chosen = match (any, edge) {
                (Some((d, _)), Some(e)) if e.0 <= d + tie => Some(e),
                (a, _) => a,
            };
            let Some((_, i)) = chosen.filter(|(d, _)| *d <= reach) else {
                return Err(KernelError::Invalid(format!("{} at ({:.3}, {:.3}, {:.3})", super::NO_EDGE_NEAR, p.x, p.y, p.z)));
            };
            let mid = exact_middle(body, i).unwrap_or_else(|| crate::body::polyline_mid(mesh.edges.get(i).map(Vec::as_slice).unwrap_or(&[])).0);
            out.edges.push(i);
            out.points.push([mid.x, mid.y, mid.z]);
        }
        out.hidden = OnceLock::from(hidden);
        Ok(out)
    }

    /// [`super::edges_near`].
    pub(super) fn edges_near(body: &Body, points: &[Vec3]) -> Result<Vec<super::EdgesNear>> {
        let passed_over = resolve(body, &[])?.hidden(body)?;
        let reach = pick_tolerance(body);
        let near = |p: &Vec3| {
            let mut found = super::EdgesNear::default();
            for (i, &hidden) in passed_over.iter().enumerate() {
                if exact_distance(body, i, *p).is_some_and(|d| d <= reach) {
                    if hidden { found.hidden.push(i) } else { found.sharp.push(i) }
                }
            }
            found
        };
        Ok(points.iter().map(near).collect())
    }

    /// Whether each edge `picked` at the points `at` runs through its point
    /// ([`super::edge_still_at`]).
    pub(super) fn still_at(body: &Body, picked: &Picked, at: &[Vec3]) -> bool {
        let tol = (body.size() * 1e-6).max(1e-6);
        picked.edges.iter().zip(at).all(|(&i, p)| exact_distance(body, i, *p).is_some_and(|d| d <= tol))
    }

    /// How far `p` is from edge `i` itself, sampled along its curve; `None` for an edge with no
    /// curve to sample.
    pub(super) fn exact_distance(body: &Body, i: usize, p: Vec3) -> Option<f64> {
        curve_points(body, i).map(|line| along(&line, p))
    }

    /// Points along edge `i` on its curve, close enough together to measure to; `None` for an
    /// edge with no curve to sample.
    fn curve_points(body: &Body, i: usize) -> Option<Vec<Vec3>> {
        const SAMPLES: usize = 512;
        let (eval, [t0, t1]) = edge_curve(body, i)?;
        (0..=SAMPLES).map(|k| eval.point(t0 + (t1 - t0) * k as f64 / SAMPLES as f64)).collect()
    }

    /// How far `p` is from the polyline `line`; infinite for one with no segment.
    fn along(line: &[Vec3], p: Vec3) -> f64 {
        line.windows(2).filter_map(|w| if let [a, b] = w { Some(p.dist_to_segment(*a, *b)) } else { None }).fold(f64::INFINITY, f64::min)
    }

    /// The most edges whose points [`resolve_afresh`] keeps at once, some 12 kB each.
    const MOST_SAMPLED: usize = 2048;

    /// The box of a polyline's points, least and greatest coordinates.
    struct LineBox([f64; 3], [f64; 3]);

    impl LineBox {
        fn of(line: &[Vec3]) -> Self {
            let mut b = Self([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
            for p in line {
                for ((lo, hi), x) in b.0.iter_mut().zip(b.1.iter_mut()).zip([p.x, p.y, p.z]) {
                    *lo = lo.min(x);
                    *hi = hi.max(x);
                }
            }
            b
        }

        /// How far `p` is from the box: no point of the polyline is nearer. Infinite for no points.
        fn distance(&self, p: Vec3) -> f64 {
            let off = self.0.iter().zip(&self.1).zip([p.x, p.y, p.z]).map(|((lo, hi), x)| (lo - x).max(x - hi).max(0.0));
            off.map(|d| d * d).sum::<f64>().sqrt()
        }
    }

    /// The point of edge `i` halfway through its parameter interval, on its curve: the point
    /// SMLib picks the edge by (its nearest edge). The middle of the edge's polyline in a mesh
    /// stands off the edge by up to the mesh's chord, and can lie nearer another edge than its
    /// own: on a 1000 mm plate hollowed to a 0.24 mm wall (#24999), the 2 mm chord's middle of the
    /// top rim at the plate's tip lay nearer the rim of the cavity 0.24 mm in and down, and SMLib
    /// chamfered that. `None` for an edge with no curve to evaluate: [`resolve`] keeps the
    /// polyline's middle, [`reblend`] the middle of its kernel's points ([`sampled_middle`]).
    pub(super) fn exact_middle(body: &Body, i: usize) -> Option<Vec3> {
        let (eval, [t0, t1]) = edge_curve(body, i)?;
        eval.point(t0 + (t1 - t0) * 0.5)
    }

    /// The middle of the points the kernel holding `body` samples along edge `i` within `chord`
    /// ([`crate::held_query::HeldQuery::edge_points`]), for an edge with no curve to evaluate
    /// ([`exact_middle`]): a polyline's middle, as [`reblend`] took from the body's mesh before,
    /// read from its kernel without meshing the body. `None` for a body no other kernel holds:
    /// its polylines ([`Body::edge_polylines`]) and its mesh's edges are sampled on the same curve
    /// [`exact_middle`] reads, so an edge with no curve has none. `None` too for an edge its
    /// kernel gives no points for.
    pub(super) fn sampled_middle(body: &Body, i: usize, chord: f64) -> Option<Vec3> {
        let points: Vec<Vec3> = body.held_query()?.edge_points(i, chord)?.into_iter().map(|(_, p)| p).collect();
        (!points.is_empty()).then(|| crate::body::polyline_mid(&points).0)
    }

    /// Edge `i`'s curve to evaluate (its B-spline form where it has one) and its interval in that
    /// curve's parameter: from the record SMLib blends, or for a body another kernel holds, the
    /// exact curve its kernel gives ([`Body::edge_exact`]), so no record of it is made.
    fn edge_curve(body: &Body, i: usize) -> Option<(solidcore_ops::eval_curve::ExactCurve, [f64; 2])> {
        if body.held_body().is_some() {
            let e = body.edge_exact(i)?;
            let eval = solidcore_ops::eval_curve::ExactCurve::read(e.form.as_ref().unwrap_or(&e.curve)).ok()?;
            return Some((eval, e.interval));
        }
        let record = body.kernel_record();
        let e = record.edges.get(i)?;
        let eval = solidcore_ops::eval_curve::ExactCurve::read(e.nurbs.as_ref().unwrap_or(&e.curve)).ok()?;
        Some((eval, e.interval))
    }

    pub(super) struct Picked {
        /// Each pick's edge in the body's edge order.
        pub(super) edges: Vec<usize>,
        /// A point halfway along each, on its curve ([`exact_middle`]).
        pub(super) points: Vec<[f64; 3]>,
        /// Per edge of the body: does a pick pass it over (a seam or a smooth join)? Once it is
        /// asked for ([`Picked::hidden`]).
        pub(super) hidden: OnceLock<Vec<bool>>,
        /// The picks' tangent chain, once one is walked ([`super::chain_of_picks`]).
        pub(super) chain: OnceLock<(Vec<usize>, usize)>,
        /// Whether the picks or their chain asked for "Certify geometry": who takes them kept asks
        /// for it too ([`solidcore_ops::session::proofs_asked_since`]).
        pub(super) asked: std::sync::atomic::AtomicBool,
    }

    impl Picked {
        /// Per edge of `body`, the body of the picks: does a pick pass it over (a seam or a smooth
        /// join)? Meshes the body where the picks did not need it.
        pub(super) fn hidden(&self, body: &Body) -> Result<Vec<bool>> {
            if let Some(kept) = self.hidden.get() {
                return Ok(kept.clone());
            }
            let (_, hidden) = mesh_and_hidden(body)?;
            Ok(self.hidden.get_or_init(|| hidden).clone())
        }

        /// Notes that a step depends on "Certify geometry" where these picks, kept, did.
        pub(super) fn note_asked(&self) {
            if self.asked.load(std::sync::atomic::Ordering::Acquire) {
                solidcore_ops::session::note_proofs_asked();
            }
        }
    }

    fn sizes_ok(what: &str, sizes: &[f64]) -> Result<()> {
        if sizes.is_empty() || sizes.len() > solidcraft_smlib::MAX_POINTS {
            return Err(KernelError::Invalid(format!("{what}: select 1…{} edges", solidcraft_smlib::MAX_POINTS)));
        }
        if let Some(bad) = sizes.iter().find(|s| !crate::checks::blend_size_ok(**s)) {
            return Err(crate::checks::blend_size_refusal(
                *bad,
                &format!("{what}: the size"),
                &format!("{what}: the size must be positive and finite"),
            ));
        }
        Ok(())
    }

    /// SMLib's blend of each kind.
    fn blend_kind(kind: Kind) -> Blend {
        match kind {
            Kind::Round(_) => Blend::Round,
            Kind::Curvature => Blend::Curvature,
            Kind::Chord => Blend::Chord,
            Kind::Chamfer => Blend::Chamfer,
        }
    }

    /// SMLib's turn of each kind of turn.
    fn smlib_turn(turn: crate::FilletTurn) -> Turn {
        match turn {
            crate::FilletTurn::Mitre => Turn::Mitre,
            crate::FilletTurn::Swept => Turn::Swept,
            crate::FilletTurn::Auto => Turn::Auto,
            crate::FilletTurn::MitreFirst => Turn::MitreFirst,
        }
    }

    pub(super) fn blend(body: &Body, what: &str, kind: Kind, edges: &[Vec3], sizes: &[f64]) -> Result<Body> {
        blend_dropping(body, what, kind, edges, sizes, false).map(|(b, _)| b)
    }

    /// [`blend`], with whether each of `edges` picked an edge a larger round removed whole: a
    /// round overflowing its faces is built first, and an edge it takes away is gone.
    /// `square_walls`: the caller's last try, a blend refused as running into an open run of
    /// walls square to its face built cut off by them (solidcore#3466).
    pub(super) fn blend_dropping(
        body: &Body,
        what: &str,
        kind: Kind,
        edges: &[Vec3],
        sizes: &[f64],
        square_walls: bool,
    ) -> Result<(Body, Vec<bool>)> {
        body.require_brep(what)?;
        sizes_ok(what, sizes)?;
        let picked = resolve(body, edges)?;
        let sizes_of = |group: &[usize]| -> Vec<f64> { group.iter().filter_map(|&i| sizes.get(i).copied()).collect() };
        let closing = crate::blend::closing_groups(body, &picked.edges)?;
        let turns = in_turns(body, &picked, closing, |b, group, at| blend_dropping(b, what, kind, at, &sizes_of(group), square_walls))?;
        if let Some(done) = turns {
            return Ok(done);
        }
        let out = match blend_at_once(body, what, kind, &picked, sizes, square_walls) {
            // A corner no blend builds in one: where it is two edges running on into each other
            // past a step, their blends build one after the other.
            Err(e @ KernelError::Invalid(_)) if edges.len() > 1 && !crate::blend::cancelled() => {
                crate::blend::or_refused(e, || run_on_in_turns(body, what, kind, &picked, sizes_of, square_walls))
            }
            out => out,
        };
        out.map_err(|e| crate::blend::noting_continuation(e, body, &picked.edges, || picked.hidden(body)))
    }

    /// The blend of picks where two run on into each other past a step
    /// ([`crate::blend::run_on_groups`]), each group in turn on the body the one before it made.
    /// `None` where no two do, or where a turn does not build: the caller keeps its refusal. A
    /// turn too large for its faces is refused as that, since a smaller size builds.
    fn run_on_in_turns(
        body: &Body,
        what: &str,
        kind: Kind,
        picked: &Picked,
        sizes_of: impl Fn(&[usize]) -> Vec<f64>,
        square_walls: bool,
    ) -> Result<Option<(Body, Vec<bool>)>> {
        let groups = crate::blend::run_on_groups(body, &picked.edges)?;
        let built = in_turns(body, picked, groups, |b, group, at| {
            // each edge is picked by its middle, which the turn before must have left on it
            let Some(now) = resolve(b, at).ok().filter(|now| still_at(b, now, at)) else {
                return Err(KernelError::Invalid(format!("an earlier turn of the {what} took an edge picked for a later one")));
            };
            blend_at_once(b, what, kind, &now, &sizes_of(group), square_walls)
        });
        match built {
            Err(e) if crate::blend::cancelled() || matches!(e, KernelError::TooLarge(_)) => Err(e),
            Err(_) => Ok(None),
            built => built,
        }
    }

    /// The blend of `picked` at `sizes` in one, every corner where they meet built with them.
    /// `square_walls` as [`blend_dropping`] takes it.
    fn blend_at_once(body: &Body, what: &str, kind: Kind, picked: &Picked, sizes: &[f64], square_walls: bool) -> Result<(Body, Vec<bool>)> {
        let tol = pick_tolerance(body);
        let Kind::Round(turn) = kind else {
            let kind = blend_kind(kind);
            return run_with(body, what, &picked.edges, BlendInput::Edges, |b, edge_ids| match (edge_ids, square_walls) {
                (Some(edge_ids), false) => b.blend_dropping_edges(kind, Turn::Mitre, edge_ids, sizes),
                (Some(edge_ids), true) => b.blend_dropping_edges_into_square_walls(kind, Turn::Mitre, edge_ids, sizes),
                (None, false) => b.blend_dropping(kind, Turn::Mitre, &picked.points, sizes, tol),
                (None, true) => b.blend_dropping_into_square_walls(kind, Turn::Mitre, &picked.points, sizes, tol),
            })
            .map(|(out, dropped, _)| (out, dropped));
        };
        // Constant-radius rounds: the body keeps what they were made on, and a later round at a
        // corner where they meet blends them again with it (crate::blend_corner).
        let fillet_turn = turn;
        let turn = smlib_turn(fillet_turn);
        match crate::blend_corner::later_corners(body, &picked.edges, sizes, fillet_turn)? {
            Some((later, new)) => reblend(body, what, &later, turn).map(|(b, dropped_new)| {
                // A picked seam has no round of its own: only the new edges can be removed.
                let dropped = picked
                    .edges
                    .iter()
                    .map(|e| new.iter().position(|(n, _)| n == e).is_some_and(|j| dropped_new.get(j).copied().unwrap_or(false)))
                    .collect();
                (b.with_rounds(body, new, fillet_turn), dropped)
            }),
            None => run_with(body, what, &picked.edges, BlendInput::Round, |b, edge_ids| match (edge_ids, square_walls) {
                (Some(edge_ids), false) => b.blend_dropping_edges(Blend::Round, turn, edge_ids, sizes),
                (Some(edge_ids), true) => b.blend_dropping_edges_into_square_walls(Blend::Round, turn, edge_ids, sizes),
                (None, false) => b.blend_dropping(Blend::Round, turn, &picked.points, sizes, tol),
                (None, true) => b.blend_dropping_into_square_walls(Blend::Round, turn, &picked.points, sizes, tol),
            })
            .map(|(out, dropped, _)| {
                (out.with_rounds(body, picked.edges.iter().copied().zip(sizes.iter().copied()).collect(), fillet_turn), dropped)
            }),
        }
    }

    /// Where picked edges meet at a vertex SMLib builds no corner for (both their creases close
    /// up there, the halves of a mitre's ellipse where its tubes are tangent:
    /// [`crate::blend::closing_groups`]; or they run on into each other past a step:
    /// [`crate::blend::run_on_groups`]), `groups` keeps them apart: `op` on each group in turn,
    /// each on the body the one before it made, its edges picked by their middles on `body` (`op`
    /// gets the group, each pick by its place in `picked`, and those points), with the history
    /// composed over `body`, and whether `op` said each pick's edge was removed whole. Each
    /// group's blends end at the vertex that parts them, so a later group's edges are still
    /// there, unmoved. The result keeps no [`crate::blend_corner::Rounds`]: no one blend made it.
    /// `None` where one blend takes every pick (no `groups`).
    fn in_turns(
        body: &Body,
        picked: &Picked,
        groups: Option<Vec<Vec<usize>>>,
        mut op: impl FnMut(&Body, &[usize], &[Vec3]) -> Result<(Body, Vec<bool>)>,
    ) -> Result<Option<(Body, Vec<bool>)>> {
        let Some(groups) = groups else { return Ok(None) };
        let mut out = body.clone();
        let mut history: Option<History> = None;
        let mut dropped = vec![false; picked.edges.len()];
        for (k, group) in groups.iter().enumerate() {
            let mut group = group.clone();
            let mut at: Vec<Vec3> = group.iter().filter_map(|&i| picked.points.get(i)).map(|p| Vec3::new(p[0], p[1], p[2])).collect();
            // an earlier blend may have joined pieces of a later group's edge (taking the seam
            // that cut them off its chain): each edge is picked once
            if k > 0
                && let Ok(now) = resolve(&out, &at)
            {
                let mut seen = Vec::new();
                let keep: Vec<usize> = now
                    .edges
                    .iter()
                    .enumerate()
                    .filter(|&(_, e)| {
                        let first = !seen.contains(e);
                        seen.push(*e);
                        first
                    })
                    .map(|(n, _)| n)
                    .collect();
                group = keep.iter().filter_map(|&n| group.get(n).copied()).collect();
                at = keep.iter().filter_map(|&n| at.get(n).copied()).collect();
            }
            let group = group.as_slice();
            let (next, gone) = op(&out, group, &at)?;
            for (&i, d) in group.iter().zip(gone) {
                if let Some(slot) = dropped.get_mut(i) {
                    *slot = d;
                }
            }
            history = match (k, next.history(), history) {
                (0, Some(h), _) => Some(h.clone()),
                (_, Some(outer), Some(inner)) => outer.clone().substituted(0, &inner).ok(),
                _ => None,
            };
            out = next;
        }
        Ok(Some((out.with_checked_history(history, &record::counts(&[body])), dropped)))
    }

    /// The blend `later` makes of its base, every round from the earliest meeting the new edges'
    /// corners on and the new edges in one, with its history over `body`, the body the later
    /// round was given ([`crate::blend_corner::rebase`]), and whether each new edge (in
    /// `later`'s order) was removed whole by a larger, overflowing round. Each Turn corner keeps
    /// the turn choice of the feature that formed or completed it. The edges are `base`'s by
    /// index; where SMLib's edges are not numbered as `base`'s, each is picked by the point
    /// halfway along its curve ([`exact_middle`]), or for an edge with no curve to evaluate, the
    /// middle of its kernel's points ([`sampled_middle`]); an edge with neither is refused.
    fn reblend(body: &Body, what: &str, later: &crate::blend_corner::Later, turn: Turn) -> Result<(Body, Vec<bool>)> {
        let base = &later.base;
        let count = base.edge_count();
        let mut indices = Vec::with_capacity(later.edges.len());
        let mut radii = Vec::with_capacity(later.edges.len());
        let mut edge_turns = Vec::with_capacity(later.edges.len());
        for (e, r, edge_turn, group) in &later.edges {
            if *e >= count {
                return Err(failed(what, "corner", "an earlier round's edge is not in the body it was made on"));
            }
            indices.push(*e);
            radii.push(*r);
            edge_turns.push(solidcraft_smlib::EdgeTurn { turn: smlib_turn(*edge_turn), group: *group });
        }
        sizes_ok(what, &radii)?;
        let tol = pick_tolerance(base);
        let chord = (base.size() * 2e-3).max(1e-3);
        let mut no_point = false;
        let (out, dropped, _) = run_with(base, what, &indices, BlendInput::Edges, |b, edge_ids| match edge_ids {
            Some(edge_ids) => b.blend_dropping_turns_edges(Blend::Round, turn, &edge_turns, edge_ids, &radii),
            // The points only where SMLib's edges are not numbered as `base`'s.
            None => {
                let mut points = Vec::with_capacity(indices.len());
                for (point, &e) in indices.iter().enumerate() {
                    let Some(mid) = exact_middle(base, e).or_else(|| sampled_middle(base, e, chord)) else {
                        no_point = true;
                        return Err(SmError::NoMatch { point });
                    };
                    points.push([mid.x, mid.y, mid.z]);
                }
                b.blend_dropping_turns(Blend::Round, turn, &edge_turns, &points, &radii, tol)
            }
        })
        .map_err(|e| if no_point { failed(what, "corner", "an earlier round's edge has no curve or points to pick it by") } else { e })?;
        // The new edges are the last of `later.edges`.
        let dropped_new = dropped.get(dropped.len().saturating_sub(later.new_count())..).map(<[bool]>::to_vec).unwrap_or_default();
        let history = out.history().and_then(|h| crate::blend_corner::rebase(h, later, body));
        Ok((out.with_checked_history(history, &record::counts(&[body])).inherit_regularization_protection(body), dropped_new))
    }

    /// Rounds with corner setbacks: each corner point picks the body's nearest vertex (within
    /// the pick tolerance), handed to SMLib at that vertex's own position.
    pub(super) fn blend_setback(body: &Body, edges: &[Vec3], sizes: &[f64], setbacks: &[(Vec3, f64)]) -> Result<Body> {
        let what = "fillet with corner setbacks";
        body.require_brep(what)?;
        sizes_ok(what, sizes)?;
        if setbacks.is_empty() || setbacks.len() > solidcraft_smlib::MAX_POINTS {
            return Err(KernelError::Invalid(format!("{what}: give 1…{} corners", solidcraft_smlib::MAX_POINTS)));
        }
        if setbacks.iter().any(|(p, d)| !p.is_finite() || !(d.is_finite() && *d > 1e-6 && *d < 1e6)) {
            return Err(KernelError::Invalid(format!("{what}: each corner is a finite point with a positive, finite setback")));
        }
        let picked = resolve(body, edges)?;
        let corners = corner_vertices(body, setbacks.iter().map(|(p, _)| *p))?;
        let distances: Vec<f64> = setbacks.iter().map(|(_, d)| *d).collect();
        let tol = pick_tolerance(body);
        let at: Vec<Vec3> = setbacks.iter().map(|(p, _)| *p).collect();
        run_with(body, what, &picked.edges, BlendInput::Corners(&at), |b, edge_ids| {
            match edge_ids {
                Some(edge_ids) => b.blend_setback_edges(Blend::Round, edge_ids, sizes, &corners, &distances, tol),
                None => b.blend_setback(Blend::Round, &picked.points, sizes, &corners, &distances, tol),
            }
            .map(|r| (r, ()))
        })
        .map(|(out, (), _)| out)
        .map_err(|e| crate::blend::noting_continuation(e, body, &picked.edges, || picked.hidden(body)))
    }

    /// [`super::least_setback`]: the set-back blend asked with a setback of a thousandth of the
    /// radius, which stops short of where any corner's rounds meet; its refusal names where they
    /// do, before any fill is made.
    pub(super) fn least_setback(body: &Body, edges: &[Vec3], radius: f64, corner: Vec3) -> Result<Option<f64>> {
        let what = "fillet with corner setbacks";
        body.require_brep(what)?;
        sizes_ok(what, &[radius])?;
        let picked = resolve(body, edges)?;
        let corners = corner_vertices(body, std::iter::once(corner))?;
        let tol = pick_tolerance(body);
        let sizes = vec![radius; picked.points.len()];
        let distances = [radius * 1e-3];
        let (sb, order) = smlib_operand_ordered(body)?;
        let edge_ids = smlib_edges_for_blend(&picked.edges, order.as_ref());
        let made = match edge_ids {
            Some(edge_ids) => sb.blend_setback_edges(Blend::Round, &edge_ids, &sizes, &corners, &distances, tol),
            None => sb.blend_setback(Blend::Round, &picked.points, &sizes, &corners, &distances, tol),
        };
        Ok(match made {
            Err(SmError::SetbackTooShort { rails_cross, .. }) => rails_cross,
            _ => None,
        })
    }

    /// [`blend_setback`] with the set-back corners left open (`super::OpenCorners`).
    pub(super) fn blend_setback_open(body: &Body, kind: Kind, edges: &[Vec3], sizes: &[f64], setbacks: &[(Vec3, f64)]) -> Result<super::OpenCorners> {
        let what = "fillet with open setback corners";
        body.require_brep(what)?;
        sizes_ok(what, sizes)?;
        if setbacks.is_empty() || setbacks.len() > solidcraft_smlib::MAX_POINTS {
            return Err(KernelError::Invalid(format!("{what}: give 1…{} corners", solidcraft_smlib::MAX_POINTS)));
        }
        if setbacks.iter().any(|(p, d)| !p.is_finite() || !(d.is_finite() && *d > 1e-6 && *d < 1e6)) {
            return Err(KernelError::Invalid(format!("{what}: each corner is a finite point with a positive, finite setback")));
        }
        let picked = resolve(body, edges)?;
        let corners = corner_vertices(body, setbacks.iter().map(|(p, _)| *p))?;
        let distances: Vec<f64> = setbacks.iter().map(|(_, d)| *d).collect();
        let at: Vec<Vec3> = setbacks.iter().map(|(p, _)| *p).collect();
        let tol = pick_tolerance(body);
        let (sheet, holes, order) = run_with(body, what, &picked.edges, BlendInput::Corners(&at), |b, edge_ids| match edge_ids {
            Some(edge_ids) => b.blend_setback_open_edges(blend_kind(kind), edge_ids, sizes, &corners, &distances, tol),
            None => b.blend_setback_open(blend_kind(kind), &picked.points, sizes, &corners, &distances, tol),
        })
        .map_err(|e| crate::blend::noting_continuation(e, body, &picked.edges, || picked.hidden(body)))?;
        // SMLib's indices in the sheet's own orders.
        let place = |list: &[usize], i: usize| if list.is_empty() { Some(i) } else { list.get(i).copied() };
        let renumber = |hole: &solidcraft_smlib::Hole| -> Result<Vec<(usize, bool)>> {
            hole.edges
                .iter()
                .map(|h| {
                    let edge = match &order {
                        Some(o) => place(&o.edges, h.edge),
                        None => Some(h.edge),
                    };
                    edge.filter(|e| *e < sheet.edge_count())
                        .map(|e| (e, h.forward))
                        .ok_or_else(|| failed(what, "hole", "an edge SMLib names is not in the sheet"))
                })
                .collect()
        };
        let holes = holes.iter().map(renumber).collect::<Result<Vec<_>>>()?;
        Ok(super::OpenCorners { sheet, holes })
    }

    /// The body's vertex nearest each point, within the pick tolerance: of the vertices that end
    /// its edges (one held alone in a face's one-vertex loop names no corner), at its own
    /// position in the B-rep ([`Body::vertex_point`], which asks the kernel holding a held body).
    /// These are the points solidcore's mesh puts at its edges' ends; no mesh is made to find
    /// them.
    pub(super) fn corner_vertices(body: &Body, picks: impl Iterator<Item = Vec3>) -> Result<Vec<[f64; 3]>> {
        let topology = body.topology();
        let ends: BTreeSet<usize> = (0..topology.edge_count()).filter_map(|e| topology.edge_vertices(e)).flatten().map(|v| v as usize).collect();
        let vertices: Vec<Vec3> = ends.into_iter().filter_map(|v| body.vertex_point(v)).collect();
        let reach = pick_tolerance(body);
        picks
            .map(|p| {
                vertices
                    .iter()
                    .map(|v| (v.dist(p), *v))
                    .filter(|(d, _)| *d <= reach)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, v)| [v.x, v.y, v.z])
                    .ok_or_else(|| KernelError::Invalid(format!("no corner near the setback point ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)))
            })
            .collect()
    }

    pub(super) fn sides(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, flip: bool) -> Result<Body> {
        sides_along(body, edges, d1, side, &[Vec3::new(0.0, 0.0, if flip { -1.0 } else { 1.0 })])
    }

    /// The chamfer with `d1` along the face of each edge leaning most along its `firsts`
    /// direction: one for every edge, or one per edge in `edges`' order. Built in turns, each
    /// turn keeps its own edges' directions.
    pub(super) fn sides_along(body: &Body, edges: &[Vec3], d1: f64, side: crate::ChamferSide, firsts: &[Vec3]) -> Result<Body> {
        body.require_brep("chamfer")?;
        sizes_ok("chamfer", &vec![d1; edges.len()])?;
        let picked = resolve(body, edges)?;
        let turn = |b: &Body, group: &[usize], at: &[Vec3]| {
            let each: Vec<Vec3>;
            let firsts = match firsts {
                [_] => firsts,
                _ => {
                    each = group.iter().filter_map(|&i| firsts.get(i).copied()).collect();
                    each.as_slice()
                }
            };
            sides_along(b, at, d1, side, firsts).map(|b| (b, Vec::new()))
        };
        if let Some((done, _)) = in_turns(body, &picked, crate::blend::closing_groups(body, &picked.edges)?, turn)? {
            return Ok(done);
        }
        let second = match side {
            crate::ChamferSide::Distance(d) => ChamferSecond::Distance(d),
            crate::ChamferSide::Angle(a) => ChamferSecond::Angle(a),
        };
        let tol = pick_tolerance(body);
        let dirs: Vec<[f64; 3]> = firsts.iter().map(|f| [f.x, f.y, f.z]).collect();
        run(body, "chamfer", &picked.edges, |b, edge_ids| match (edge_ids, dirs.as_slice()) {
            (Some(edge_ids), [first]) => b.chamfer_sides_edges(edge_ids, d1, second, *first),
            (None, [first]) => b.chamfer_sides(&picked.points, tol, d1, second, *first),
            (Some(edge_ids), each) => b.chamfer_sides_firsts_edges(edge_ids, d1, second, each),
            (None, each) => b.chamfer_sides_firsts(&picked.points, tol, d1, second, each),
        })
        .map_err(|e| crate::blend::noting_continuation(e, body, &picked.edges, || picked.hidden(body)))
    }

    pub(super) fn end(body: &Body, end: &solidcraft_kernel_api::EndChamfer) -> Result<Body> {
        let (c, a) = (end.centre, end.axis);
        run(body, "chamfer", &[], |b, _| b.chamfer_end([c.x, c.y, c.z], [a.x, a.y, a.z], end.radius, end.distance, end.depth, end.bore, end.wall))
    }

    pub(super) fn two_distances(body: &Body, edges: &[Vec3], distances: [f64; 2], flip: bool) -> Result<Body> {
        let picked = resolve(body, edges)?;
        let closing = crate::blend::closing_groups(body, &picked.edges)?;
        if let Some((done, _)) = in_turns(body, &picked, closing, |b, _, at| two_distances(b, at, distances, flip).map(|b| (b, Vec::new())))? {
            return Ok(done);
        }
        let tol = pick_tolerance(body);
        run(body, "two-distance fillet", &picked.edges, |b, _| b.fillet_two_distances(&picked.points, tol, distances, flip))
    }

    pub(super) fn variable(body: &Body, edge_at: Vec3, start: Vec3, spline: &RadiusSpline) -> Result<Body> {
        body.require_brep("fillet")?;
        if !start.is_finite() {
            return Err(KernelError::Invalid("the start point must be finite".into()));
        }
        let picked = resolve(body, &[edge_at])?;
        let [at] = picked.points[..] else { return Err(KernelError::Invalid("one edge".into())) };
        let tol = pick_tolerance(body);
        run(body, "variable fillet", &picked.edges, |b, edge_ids| match edge_ids {
            Some([edge]) => b.fillet_variable_edge(*edge, [start.x, start.y, start.z], spline.degree, &spline.knots, &spline.radii),
            _ => b.fillet_variable(at, tol, [start.x, start.y, start.z], spline.degree, &spline.knots, &spline.radii),
        })
        .map_err(|e| crate::blend::noting_continuation(e, body, &picked.edges, || picked.hidden(body)))
    }

    pub(super) fn variable_chain(body: &Body, edges: &[Vec3], start: Vec3, spline: &RadiusSpline) -> Result<Body> {
        body.require_brep("fillet")?;
        if !start.is_finite() {
            return Err(KernelError::Invalid("the start point must be finite".into()));
        }
        let picked = resolve(body, edges)?;
        let tol = pick_tolerance(body);
        run(body, "variable fillet", &picked.edges, |b, edge_ids| match edge_ids {
            Some(edge_ids) => b.fillet_variable_chain_edges(edge_ids, [start.x, start.y, start.z], spline.degree, &spline.knots, &spline.radii),
            None => b.fillet_variable_chain(&picked.points, tol, [start.x, start.y, start.z], spline.degree, &spline.knots, &spline.radii),
        })
    }

    /// Maps `edges` (in `body`'s record edge order) into SMLib's edge order for `op` when
    /// `order` is known; `None` falls back to midpoint spatial picking.
    pub(super) fn smlib_edges_for_blend(edges: &[usize], order: Option<&solidcraft_smlib::history::Order>) -> Option<Vec<usize>> {
        let order = order?;
        if order.edges.is_empty() && order.pieces.is_empty() {
            return Some(edges.to_vec());
        }
        edges
            .iter()
            .map(|&rec_edge| {
                order.pieces.iter().find(|p| p.canonical == rec_edge).map(|p| p.edge).or_else(|| order.edges.iter().position(|&e| e == rec_edge))
            })
            .collect()
    }

    /// `(x, y, z)`, the middle of the record edge of `body` that SMLib's edge `edge` is (`order`
    /// maps SMLib's edges to the record's), or `edge N` where it is none.
    fn edge_at(body: &Body, order: Option<&solidcraft_smlib::history::Order>, edge: usize) -> String {
        let record = match order {
            Some(o) if !(o.edges.is_empty() && o.pieces.is_empty()) => {
                o.pieces.iter().find(|p| p.edge == edge).map(|p| p.canonical).or_else(|| o.edges.get(edge).copied())
            }
            _ => Some(edge),
        };
        match record.and_then(|e| crate::blend::edge_point(body, e)) {
            Some(p) => format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z),
            None => format!("edge {edge}"),
        }
    }

    /// `op` on `body` in SMLib, tagged as operand 0, checked, decoded, with its history.
    fn run(body: &Body, what: &str, edges: &[usize], op: impl FnOnce(&Brep, Option<&[usize]>) -> solidcraft_smlib::Result<Brep>) -> Result<Body> {
        run_with(body, what, edges, BlendInput::Edges, |b, edge_ids| op(b, edge_ids).map(|r| (r, ()))).map(|(out, (), _)| out)
    }

    enum BlendInput<'a> {
        Edges,
        Round,
        Corners(&'a [Vec3]),
    }

    /// The full circular rims of a native cylinder. Keep the written cylinder
    /// through the round so a later screw cut uses the same axis as its support.
    fn native_cylinder_rims(body: &Body, edges: &[usize]) -> bool {
        use solidcore_record::brep::Curve;

        let record = body.kernel_record();
        record.faces.len() == 3
            && body
                .face_sources()
                .is_some_and(|sources| sources.iter().any(|source| matches!(source, Some(crate::FaceSource::ExtrudeSide { plane: None, .. }))))
            && !edges.is_empty()
            && edges.iter().all(|&index| {
                record.edges.get(index).is_some_and(|edge| {
                    let [start, end] = edge.vertices;
                    start == end && matches!(edge.curve, Curve::Circle { .. })
                })
            })
    }

    /// [`run`] for an `op` that also gives something of its own, with where SMLib's faces and
    /// edges of the result are in the body's orders.
    fn run_with<T>(
        body: &Body,
        what: &str,
        edges: &[usize],
        input: BlendInput<'_>,
        op: impl FnOnce(&Brep, Option<&[usize]>) -> solidcraft_smlib::Result<(Brep, T)>,
    ) -> Result<(Body, T, Option<solidcraft_smlib::history::Order>)> {
        guard(what, || {
            let shaft =
                if matches!(input, BlendInput::Round) && native_cylinder_rims(body, edges) { smlib_round_shaft_copy_ordered(body)? } else { None };
            let own_form = shaft.is_none();
            let (sb, order) = match shaft {
                Some((shaft, order)) => (std::sync::Arc::new(shaft), order),
                None => smlib_operand_ordered(body)?,
            };
            let corners = match input {
                BlendInput::Corners(corners) => corners,
                _ => &[],
            };
            let edge_ids = smlib_edges_for_blend(edges, order.as_ref());
            // The body's own SMLib form passed its whole check (its feature's end check, kept with
            // its record), or is valid by construction (a straight prism over a region proven
            // simple, whose step skipped the check): the blend takes it as checked rather than
            // checking it again. Only a pass is told, and only of the form the check was of (not a
            // shaft's copy).
            let checked = own_form && (crate::validation::known_now(body).is_some_and(|c| c.is_valid()) || crate::validation::constructed_now(body));
            // A failure is told too, of a run that proves nothing: made again, the check of an
            // imported body that fails it cost each blend as much as the blend, and asked for the
            // rigor, so that a refusal that never came to a result was built a second time. (A
            // certified run checks for itself: the check known may be a fast run's.)
            let fails = own_form && !solidcore_ops::session::certifies() && crate::validation::known_now(body).is_some_and(|c| !c.is_valid());
            let blended = sb.blending_tagged(0, |b| {
                let edge_ids = edge_ids.as_deref();
                if checked {
                    b.with_input_checked(|| op(b, edge_ids))
                } else if fails {
                    b.with_input_failing(|| op(b, edge_ids))
                } else {
                    op(b, edge_ids)
                }
            });
            let (r, extra) = blended.map_err(|e| crate::failure::translated(e, |e| match e {
                SmError::Unsupported => super::unsupported(&format!("this {what}, which SMLib cannot build exactly")),
                SmError::Refused(solidcore_ops::Error::EdgeNotBlendable { reason: solidcore_ops::Unblendable::NotTwoFaces, .. }) => {
                    KernelError::Invalid("This open rim belongs to only one face. Pick an edge shared by two faces, or thicken the surface first.".into())
                }
                // solidcore's refusals of an edge, named by a point on it (its record edge, by `order`).
                SmError::Refused(solidcore_ops::Error::EdgeNotBlendable { edge, reason: solidcore_ops::Unblendable::Smooth }) => KernelError::Invalid(format!(
                    "the edge at {} is smooth: its faces meet tangentially, so there is nothing to round",
                    edge_at(body, order.as_ref(), edge)
                )),
                SmError::Refused(solidcore_ops::Error::ContinuesInto { edge, continues_into }) => KernelError::Invalid(format!(
                    "the {what} cannot end on the edge at {}: it continues tangentially into the edge at {}, which is not blended with it (with \
                     tangent propagation on, tangent_chain: true, its tangent chain is blended as one)",
                    edge_at(body, order.as_ref(), edge),
                    edge_at(body, order.as_ref(), continues_into)
                )),
                // #24765: a round that failed on a closed edge whose law has a corner where the edge
                // closes, named by a point on the edge, the round's own failure after it
                SmError::Refused(solidcore_ops::Error::LawCornerWhereItCloses { edge, cause }) => KernelError::Invalid(format!(
                    "the {what} on the closed edge at {} did not build; its radius law changes slope where the closed edge \
                     meets itself, which this blend cannot build except when the two ends nearly coincide; give the law the same \
                     slope at both ends (the {what}'s failure: {cause})",
                    edge_at(body, order.as_ref(), edge)
                )),
                SmError::Refused(solidcore_ops::Error::RoundTooSmall { edge, turn, tolerance, smallest }) => KernelError::Invalid(format!(
                    "the round on the edge at {} is too small: its faces turn only {:.2}° across the edge, so the round stays within the \
                     model's tolerance ({tolerance} mm) of it and changes nothing; the smallest radius that rounds this edge is {:.3} mm",
                    edge_at(body, order.as_ref(), edge),
                    turn.to_degrees(),
                    (smallest * 1e3).ceil() / 1e3
                )),
                SmError::Refused(e @ (solidcore_ops::Error::StripEdgeLeftSharp { .. } | solidcore_ops::Error::ChamferUnderBoss { .. })) => KernelError::Invalid(e.to_string()),
                SmError::CornerRefused { corner } => match corners.get(corner) {
                    // The same words as `super::unsupported`, the reason after them.
                    Some(p) => KernelError::Invalid(format!(
                        "not supported yet: setting back the corner at ({:.3}, {:.3}, {:.3}) with the SMLib kernel (a G2 corner is set \
                         back): SMLib sets back a corner only where every edge meeting it is rounded and they are all convex or all concave",
                        p.x, p.y, p.z
                    )),
                    None => failed(what, "operation", SmError::CornerRefused { corner }),
                },
                SmError::NoEffect => KernelError::Failed(format!("SMLib made no change: the {what} reported success but built no face")),
                SmError::CornerUnsupported { why, at } => {
                    let at = at.map(|[x, y, z]| format!(" at ({x:.3}, {y:.3}, {z:.3})")).unwrap_or_default();
                    let why = why.map(|why| format!(": {why}")).unwrap_or_default();
                    KernelError::Invalid(format!(
                        "not supported yet: the {what} meets a corner of this kind{at}, which SMLib's blends do not handle yet (where its edges \
                         run on tangentially into each other, or meet in a way no blend corner builds){why}"
                    ))
                }
                // Not a size a smaller radius fixes: the face has no width there at all.
                // Two walls touching along a line pinch the face: the remedy is in the model,
                // with the face's width beside the edge to say how near they are.
                SmError::FaceClosesToPoint { at, walls_gap: Some(gap) } => {
                    let at = at.map(|[x, y, z]| format!(" through ({x:.3}, {y:.3}, {z:.3})")).unwrap_or_default();
                    KernelError::Invalid(format!(
                        "the {what} cannot be built: the walls on either side of a face beside its edge touch only along a line{at}, \
                         so that face narrows to a point there (it is at most {gap:.3} mm wide beside the edge) and no {what} of any size \
                         fits there; make the walls overlap there, or move them apart by more than twice the {what}'s size"
                    ))
                }
                SmError::FaceClosesToPoint { at, walls_gap: None } => {
                    let at = at.map(|[x, y, z]| format!(" at ({x:.3}, {y:.3}, {z:.3})")).unwrap_or_default();
                    KernelError::Invalid(format!(
                        "the {what} cannot be built: a face beside its edge narrows to a point{at}, where the edge touches another edge \
                         of that face tangentially, so no {what} of any size fits there"
                    ))
                }
                SmError::NoRoom => KernelError::TooLarge(format!("the {what} is larger than the faces beside its edges allow")),
                // Not a size a smaller radius fixes: solidcore builds no swept turn there.
                SmError::TurnRefused { why, at, .. } => {
                    let at = at.map(|[x, y, z]| format!(" at ({x:.3}, {y:.3}, {z:.3})")).unwrap_or_default();
                    KernelError::Invalid(format!("the {what}'s swept corner{at} is not built: {why}"))
                }
                SmError::TooLarge { size, kind, at, face, why, builds, below } => {
                    let mut beside = match at {
                        Some([x, y, z]) => format!(", at the edge at ({x:.3}, {y:.3}, {z:.3})"),
                        None => String::new(),
                    };
                    if let Some([x, y, z]) = face {
                        beside = format!("{beside}, limited by the face containing ({x:.3}, {y:.3}, {z:.3})");
                    }
                    if let Some(why) = why {
                        beside = format!("{beside}: {}", why.words_for(kind));
                    }
                    // A refused estimate is only a geometric bound. Keep it out of the fit
                    // wording parsed by the app, which offers named fits as usable sizes.
                    let fits = match kind {
                        _ if !(size > 0.0) => below.filter(|v| v.is_finite() && *v > 0.0).map(|limit| format!(
                            "; the geometry limits the {} to {} mm; a smaller size may still fail at corners",
                            kind.word(), crate::blend::trimmed_mm(limit)
                        )).unwrap_or_default(),
                        solidcraft_smlib::FitKind::Scale => format!("; {}", crate::blend::scale_fit_note(size)),
                        kind if builds => format!("; {}", crate::blend::built_fit_note(kind.word(), size)),
                        kind => format!("; {}", crate::blend::largest_fit_note(kind.word(), size)),
                    };
                    KernelError::TooLarge(format!("the {what} is larger than the faces beside its edges allow{beside}{fits}"))
                }
                SmError::Unported(why) => KernelError::Invalid(format!("not supported yet: {why}")),
                // Not too large: a longer setback. Named as building only where solidcore's fill
                // is the corner; where another patch replaces it (a G2 corner) it is what
                // solidcore's corner needs, which that patch may not fit.
                // Short of where the rounds' contact lines meet (solidcore's `RailsCross`): that
                // point (solidcore names no setback that builds there).
                SmError::SetbackTooShort { at, rails_cross: Some(cross), .. } => {
                    let corner = at.map(|[x, y, z]| format!(" at the corner ({x:.3}, {y:.3}, {z:.3})")).unwrap_or_default();
                    let cross = crate::blend::trimmed_mm(cross);
                    KernelError::Invalid(format!(
                        "the setback must be more than {cross} mm{corner}: the rounds' contact lines meet {cross} mm from it along its edges, \
                         and the corner's patch starts past that"
                    ))
                }
                SmError::SetbackTooShort { least, at, builds, rails_cross: None } => {
                    let at = at.map(|[x, y, z]| format!(" at ({x:.3}, {y:.3}, {z:.3})")).unwrap_or_default();
                    let shown = crate::blend::trimmed_mm(least);
                    KernelError::Invalid(if builds {
                        format!("the setback{at} of the {what} is too short for its corner's fill; {}{shown} mm", crate::blend::SETBACK_AT_LEAST)
                    } else {
                        format!("the setback{at} of the {what} is too short for its corner's fill: solidcore's corner needs a setback of at least {shown} mm")
                    })
                }
                e => failed(what, "operation", e),
            }))?;
            let step = crate::validation::step();
            let (out, result_order) = body_from_smlib_ordered(&r)?;
            // The form and the check the blend's judge made of this very record, its unchecked faces
            // the same, are the ones this body would get: neither is made again.
            if out.held_body().is_none()
                && let Some((form, unchecked, check)) = Brep::judged(out.record())
                && unchecked == out.placing.fast
            {
                out.smlib.keep(form, out.smlib.releases());
                crate::validation::know(&out, |k| k.check = Some(check));
            }
            let history = match (order, &result_order) {
                (Some(o), Some(ro)) => match r.history().map_err(|e| failed(what, "history", e))?.history(&[o], ro) {
                    Ok(mut h) => {
                        let operand = History::identity(body).edges;
                        let taken_up = taken_up(body, edges, &h);
                        solidcraft_smlib::history::blends(&mut h, &operand, edges, &taken_up);
                        Some(with_corners(h))
                    }
                    Err(e) => {
                        log::debug!(target: "smlib", "{what} history: {e}");
                        None
                    }
                },
                _ => None,
            };
            let out = out.with_checked_history(history, &record::counts(&[body])).inherit_regularization_protection(body);
            // Checked here when the evaluation's validation mode checks each step
            // (`crate::validation`), on the decoded record every later operation imports (#22138),
            // with its history: what the blend carried over untouched may keep the warnings its
            // input came with (solidcore#3653). The judge's pass is this check where it is the same one.
            if step == crate::validation::Step::Check
                && !crate::validation::passed_as_decoded(&out)
                && let crate::validation::DecodedCheck::Refused(detail) = crate::validation::check_decoded(&format!("SMLib {what}"), out.record())?
            {
                // as the boolean checks its operands: `sb` may be the body's kept form, which later operations share
                let input = [crate::validation::operand_check(crate::validation::Judged::Open(&sb), &detail)];
                if !crate::validation::accepts_inherited(Some(&out), &detail, &input, &[body]) {
                    return Err(failed(what, &crate::validation::refuses(input.into_iter()), detail));
                }
            }
            let out = if step == crate::validation::Step::Defer { out.left_unchecked(&format!("SMLib {what}"), &[body]) } else { out };
            Ok((out, extra, result_order))
        })
    }

    /// `h` with each blend face still without origin (a corner patch where blends meet) made in
    /// place of all the edges of the blend faces next to it, and every edge of a face new to the
    /// blend recorded as where its faces meet (two chamfers' mitre is where the two chamfers
    /// meet). Multi-face setback corners ([`solidcore::blend::blend_setback`]) share one edge-origin
    /// set across their interior quadrilateral component and each adjacent setback ramp face, so
    /// the ramps are corner patches rather than split pieces of their round strips.
    fn with_corners(mut h: History) -> History {
        let n = h.faces.len();
        let adj = crate::blend_corner::face_adjacency(&h.edges, n);
        let is_empty_gen = |i: usize| h.faces.get(i).is_some_and(|f| f.change == Change::Generated && f.origins.is_empty());
        let mut seen = vec![false; n];
        let mut corners: Vec<(usize, BTreeSet<FaceOrigin>)> = Vec::new();
        for start in 0..n {
            if seen.get(start).copied().unwrap_or(true) || !is_empty_gen(start) {
                continue;
            }
            let mut comp = Vec::new();
            let mut stack = vec![start];
            if let Some(s) = seen.get_mut(start) {
                *s = true;
            }
            while let Some(u) = stack.pop() {
                comp.push(u);
                for &v in adj.get(u).into_iter().flatten() {
                    if !seen.get(v).copied().unwrap_or(true) && is_empty_gen(v) {
                        if let Some(s) = seen.get_mut(v) {
                            *s = true;
                        }
                        stack.push(v);
                    }
                }
            }
            let comp_set: BTreeSet<usize> = comp.iter().copied().collect();
            let mut around: BTreeSet<FaceOrigin> = BTreeSet::new();
            let mut border: BTreeSet<usize> = BTreeSet::new();
            for &u in &comp {
                for &v in adj.get(u).into_iter().flatten() {
                    if comp_set.contains(&v) {
                        continue;
                    }
                    border.insert(v);
                    if let Some(g) = h.faces.get(v) {
                        around.extend(g.origins.iter().copied().filter(|o| matches!(o, FaceOrigin::Edge { .. })));
                    }
                }
            }
            if around.is_empty() {
                continue;
            }
            for &u in &comp {
                corners.push((u, around.clone()));
            }
            if comp.len() >= 2 {
                for &t in &border {
                    let Some(tf) = h.faces.get(t) else { continue };
                    if tf.change != Change::Generated || tf.origins.len() != 1 || !matches!(tf.origins.first(), Some(FaceOrigin::Edge { .. })) {
                        continue;
                    }
                    let borders_strip = adj.get(t).into_iter().flatten().any(|&r| {
                        !comp_set.contains(&r)
                            && !border.contains(&r)
                            && h.faces.get(r).is_some_and(|rf| rf.change == Change::Generated && rf.origins == tf.origins)
                    });
                    if borders_strip {
                        corners.push((t, around.clone()));
                    }
                }
            }
        }
        for (i, origins) in corners {
            if let Some(f) = h.faces.get_mut(i) {
                *f = record::generated(origins.into_iter().collect());
            }
        }
        let faces = h.faces.clone();
        for e in &mut h.edges {
            if e.faces.iter().any(|f| faces.get(*f).is_some_and(|f| f.change == Change::Generated)) {
                e.origins = record::meeting(&e.faces, &faces);
            }
        }
        h
    }

    /// The operand's edges the blend took up besides the picked ones: every edge no result edge
    /// comes from (one the blend's corners took up, or one it ran over), in the operand's edge
    /// order.
    fn taken_up(body: &Body, picked: &[usize], h: &History) -> Vec<usize> {
        let kept: BTreeSet<usize> = h
            .edges
            .iter()
            .flat_map(|e| e.origins.iter())
            .filter_map(|o| match o {
                EdgeOrigin::Edge { operand: 0, edge } => Some(*edge),
                _ => None,
            })
            .collect();
        (0..body.edge_count()).filter(|e| !kept.contains(e) && !picked.contains(e)).collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use cad_geom::det::DetMath;
    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

    use super::*;
    use crate::history::{Change, FaceOrigin};
    use crate::{box_solid, measure};

    const QUARTER: f64 = 1.0 - std::f64::consts::FRAC_PI_4;

    fn cube() -> Body {
        box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap()
    }

    /// An earlier round's edge with no curve to evaluate is picked, where SMLib's edges are not
    /// numbered as the body's, by the middle of the points its kernel samples along it
    /// (`sampled_middle`), without a mesh. No kernel here holds an edge without a curve, so this
    /// reads the points the loopback kernel gives for the 20 mm cube's 12 edges: each runs
    /// between two corners along one axis, so its middle has that coordinate 10 and the other two
    /// 0 or 20, and the 12 middles are the 12 such points. A body no other kernel holds samples
    /// its edges on the same curve the exact middle reads, so it gives none.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn an_edge_without_a_curve_is_picked_by_its_kernels_points() {
        use solidcraft_geom::prelude::*;
        let held = crate::loopback::hold(cube());
        assert!(held.held_body().is_some(), "the loopback kernel holds the cube");
        assert_eq!(held.edge_count(), 12);
        let mut middles: Vec<[f64; 3]> = (0..12)
            .map(|e| {
                let m = imp::sampled_middle(&held, e, 0.04).expect("the loopback kernel gives the edge's points");
                assert!(imp::exact_middle(&held, e).is_some_and(|x| x.dist(m) < 1e-12), "edge {e}: its curve's middle is the same point");
                [m.x, m.y, m.z]
            })
            .collect();
        for m in &middles {
            let tens = m.iter().filter(|c| (*c - 10.0).abs() < 1e-12).count();
            let ends = m.iter().filter(|c| c.abs() < 1e-12 || (*c - 20.0).abs() < 1e-12).count();
            assert_eq!((tens, ends), (1, 2), "{m:?} is the middle of a cube edge");
        }
        middles.sort_by(|a, b| a.partial_cmp(b).unwrap());
        middles.dedup_by(|a, b| a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() < 1e-9));
        assert_eq!(middles.len(), 12, "each edge its own middle");
        assert_eq!(imp::sampled_middle(&cube(), 0, 0.04), None, "a body no other kernel holds");
    }

    fn volume(b: &Body) -> f64 {
        measure(b).unwrap().volume
    }

    /// Within the kernel measure's accuracy on a curved face (a few 1e-6 of the volume; SMLib's
    /// own exact volumes match to 1e-3 mm³ in the C API's tests).
    fn near(got: f64, want: f64) -> bool {
        (got - want).abs() <= 5e-6 * want.abs()
    }

    /// The edge of `b` nearest `p`, in its edge order.
    fn edge_at(b: &Body, p: Vec3) -> usize {
        b.nearest_edge(p, 1e-3).unwrap().unwrap().0
    }

    #[test]
    fn a_round_loses_its_corner_and_its_face_comes_from_the_edge() {
        let b = cube();
        let at = Vec3::new(10.0, 20.0, 20.0);
        let r = imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[at], &[2.0]).unwrap();
        assert!(near(volume(&r), 8000.0 - QUARTER * 4.0 * 20.0), "{}", volume(&r));
        assert_eq!(r.face_count(), 7);
        let h = r.history().expect("a history");
        let blends: Vec<_> = h.faces.iter().filter(|f| f.change == Change::Generated).collect();
        assert_eq!(blends.len(), 1);
        assert_eq!(blends[0].origins, vec![FaceOrigin::Edge { operand: 0, edge: edge_at(&b, at) }]);
    }

    #[test]
    fn a_pick_at_a_vertex_takes_the_nearest_edge_by_its_midpoint() {
        // (20, 20, 10) is on the vertical edge only; (20, 20, 20) is a corner of three edges, which
        // the body's own order resolves, never left to SMLib.
        let b = cube();
        assert!(imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(20.0, 20.0, 20.0)], &[1.0]).is_ok());
        assert!(imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(60.0, 60.0, 60.0)], &[1.0]).is_err());
    }

    /// A ball's rim on a block's back face, tangent to the back face's bottom edge at (2.5, 22.5, 0).
    /// Near there the two are closer than the mesh's chord, which can't tell them apart.
    #[test]
    fn a_pick_on_a_rim_tangent_to_a_straight_edge_takes_the_rim() {
        let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(30.0, 22.5, 17.5)).unwrap();
        let ball = crate::sphere(Vec3::new(2.5, 22.5, 5.0), 5.0).unwrap();
        let b = crate::boolean(&block, &ball, crate::BoolOp::Cut).unwrap().unwrap();
        let on_rim = |[x, y, z]: [f64; 3]| (y - 22.5).abs() < 1e-6 && ((x - 2.5).det_hypot(z - 5.0) - 5.0).abs() < 1e-3;
        for degrees in [2.0f64, 5.0, 10.0, 20.0, 45.0] {
            let a = degrees.to_radians();
            let pick = Vec3::new(2.5 + 5.0 * a.det_sin(), 22.5, 5.0 - 5.0 * a.det_cos());
            let picked = imp::resolve(&b, &[pick]).unwrap();
            assert!(on_rim(picked.points[0]), "{degrees} degrees from the tangent point: took the edge through {:?}", picked.points[0]);
            let beside = imp::resolve(&b, &[Vec3::new(pick.x, 22.5, 0.0)]).unwrap();
            assert!(beside.points[0][2].abs() < 1e-9, "the straight edge under it: took the edge through {:?}", beside.points[0]);
        }
    }

    /// Many picks at once take the edges measuring every edge gives: along each edge of a cube with
    /// a round hole, beside it, and at its corners.
    #[test]
    fn picks_together_take_the_edges_that_measuring_all_of_them_gives() {
        let pin = crate::cylinder(Vec3::new(10.0, 10.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 4.0, 22.0).unwrap();
        let b = crate::boolean(&cube(), &pin, crate::BoolOp::Cut).unwrap().unwrap();
        let steps = [0.0, 0.3, 7.0, 10.0, 14.0, 20.0];
        let mut picks = Vec::new();
        for x in steps {
            for y in steps {
                picks.extend([0.0, 0.2, 20.0].map(|z| Vec3::new(x, y, z)));
            }
        }
        let hidden = passed_over(&b).unwrap();
        let brute = |p: &Vec3| {
            let far = |i: usize| imp::exact_distance(&b, i, *p).unwrap();
            let least =
                |seams: bool| (0..hidden.len()).filter(|&i| seams || !hidden[i]).map(|i| (far(i), i)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            let (any, edge) = (least(true), least(false));
            if edge.0 <= any.0 + b.size() * 1e-6 { edge } else { any }
        };
        picks.retain(|p| brute(p).0 <= b.size() * 0.05);
        assert!(picks.len() > 20);
        let picked = imp::resolve(&b, &picks).unwrap();
        for (p, &i) in picks.iter().zip(&picked.edges) {
            assert_eq!(i, brute(p).1, "{p:?}");
            // (alone, a pick clear of the other edges is not measured with the mesh)
            assert_eq!(imp::resolve(&b, &[*p]).unwrap().edges, [i], "{p:?} alone");
        }
        let beside = imp::resolve(&b, &[Vec3::new(7.0, 0.0, 20.2)]).unwrap();
        assert!(beside.hidden.get().is_none(), "a pick beside one edge asks for no mesh");
    }

    /// The same picks on the same body are resolved once, a clone being the same body, and what
    /// is kept is what resolving afresh gives; other picks, another body and split lines of its own
    /// are resolved for themselves, and a pick near no edge is refused each time.
    #[test]
    fn the_same_picks_on_the_same_body_are_resolved_once() {
        let afresh = |f: &dyn Fn()| {
            let before = imp::AFRESH.with(std::cell::Cell::get);
            f();
            imp::AFRESH.with(std::cell::Cell::get) - before
        };
        let b = cube();
        let picks = [Vec3::new(20.0, 20.0, 10.0), Vec3::new(10.0, 0.0, 20.0)];
        let whole = |b: &Body, picks: &[Vec3]| {
            let p = imp::resolve(b, picks).unwrap();
            (p.edges.clone(), p.points.clone(), p.hidden(b).unwrap())
        };
        assert_eq!(afresh(&|| drop(whole(&b, &picks))), 1);
        assert_eq!(afresh(&|| drop((whole(&b.clone(), &picks), picked_edges(&b, &picks).unwrap()))), 0);
        assert_eq!(whole(&b, &picks), whole(&cube(), &picks));
        assert_eq!(afresh(&|| drop(whole(&b, &picks[..1]))), 1, "other picks");
        let split = b.clone().with_split_lines(Some(std::sync::Arc::new(vec![vec![picks[0], Vec3::new(20.0, 20.0, 20.0)]])));
        assert_eq!(afresh(&|| drop(whole(&split, &picks))), 1, "split lines of its own");
        let far = Vec3::new(60.0, 60.0, 60.0);
        assert_eq!(afresh(&|| assert!((0..2).all(|_| imp::resolve(&b, &[far]).is_err()))), 2, "a refusal is not kept");
    }

    /// The tangent chains walked for picks on this thread while `f` runs.
    fn walks(f: impl FnOnce()) -> usize {
        let before = imp::WALKS.with(std::cell::Cell::get);
        f();
        imp::WALKS.with(std::cell::Cell::get) - before
    }

    /// A 20 mm cube with one upright edge rounded 5, and a pick on a top edge that runs on
    /// tangentially round it: two straight edges and the arc between them.
    fn chained_cube() -> (Body, [Vec3; 1]) {
        (crate::blend::fillet(&cube(), &[Vec3::new(20.0, 20.0, 10.0)], 5.0).unwrap(), [Vec3::new(8.0, 20.0, 20.0)])
    }

    /// Two steps of a dragged radius on one body walk its picks' tangent chain once, and a body
    /// whose kernel forms were let go does not make one again for it.
    #[test]
    fn two_steps_on_the_same_body_walk_its_tangent_chain_once() {
        let (b, picks) = chained_cube();
        let step = |radius: f64| {
            let edges = crate::blend::tangent_chain(&b, &picks).unwrap();
            assert_eq!(edges.len(), 3);
            measure(&crate::blend::fillet(&b, &edges, radius).unwrap()).unwrap().volume
        };
        let mut volumes = Vec::new();
        assert_eq!(walks(|| volumes.extend([step(1.0), step(1.5)])), 1);
        assert!(volumes[1] < volumes[0], "{volumes:?}");
        b.release_kernel_form();
        assert_eq!(walks(|| assert_eq!(crate::blend::tangent_chain_edges(&b, &picks).unwrap().len(), 3)), 0);
        assert!(!b.ops_settled(), "the kept chain made the kernel's form again");
    }

    /// Other picks, another body of the same shape and split lines of its own are walked for
    /// themselves; a pick near no edge has no chain to keep; and a kept chain holds no body.
    #[test]
    fn a_kept_tangent_chain_is_for_its_own_body_and_picks() {
        let chain = |b: &Body, picks: &[Vec3]| crate::blend::tangent_chain_edges(b, picks).unwrap();
        let (b, picks) = chained_cube();
        let mut kept = Vec::new();
        assert_eq!(walks(|| kept = chain(&b, &picks)), 1);
        let upright = [Vec3::new(0.0, 0.0, 10.0)];
        assert_eq!(walks(|| assert_eq!(chain(&b, &upright).len(), 1)), 1, "other picks");
        let (again, _) = chained_cube();
        assert_eq!(walks(|| assert_eq!(chain(&again, &picks), kept)), 1, "another body");
        let split = b.clone().with_split_lines(Some(std::sync::Arc::new(vec![vec![picks[0], Vec3::new(8.0, 0.0, 20.0)]])));
        assert_eq!(walks(|| drop(chain(&split, &picks))), 1, "split lines of its own");
        let fast = || crate::rigor::with_rigor(crate::rigor::Rigor::Fast, || drop(chain(&b, &picks)));
        assert_eq!(walks(fast), 1, "another rigor");
        assert_eq!(walks(|| assert_eq!(chain(&b, &picks), kept)), 0, "its own is still kept");
        assert_eq!(walks(|| assert!(crate::blend::tangent_chain_edges(&b, &[Vec3::new(60.0, 60.0, 60.0)]).is_err())), 0);

        let lone = cube();
        let id = lone.weak_identity();
        drop(chain(&lone, &upright));
        drop(lone);
        assert!(!id.is_alive(), "a kept chain keeps its body");
    }

    #[test]
    fn a_pick_where_a_seam_meets_a_rim_takes_the_rim() {
        // Every point of the top rim's circle, the seam's top end among them, is on the rim.
        let c = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 8.0, 10.0).unwrap();
        assert!(c.edge_count() > 2, "the cylinder has a seam");
        for k in 0..8 {
            let a = k as f64 * std::f64::consts::FRAC_PI_4;
            let picked = imp::resolve(&c, &[Vec3::new(8.0 * a.det_cos(), 8.0 * a.det_sin(), 10.0)]).unwrap();
            let [_, _, z] = picked.points[0];
            assert!((z - 10.0).abs() < 1e-9, "the pick at {a} took an edge through z = {z}");
        }
    }

    #[test]
    fn a_pick_where_a_bosss_seam_meets_its_base_takes_the_base_circle() {
        // A boss joined onto a block, as the ladder's running part has (07-fillets/017 picks
        // its base circle where the seam starts): its side lies on both sides of its seam.
        let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let boss = crate::cylinder(Vec3::new(15.0, 15.0, 20.0), Vec3::new(0.0, 0.0, 1.0), 8.0, 10.0).unwrap();
        let b = crate::boolean(&block, &boss, crate::BoolOp::Union).unwrap().unwrap();
        let mesh = b.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
        let seams = crate::topo::seam_flags(&b, &mesh);
        let record = b.record();
        let one_face: Vec<usize> = crate::history::edge_faces(record)
            .iter()
            .zip(&record.edges)
            .enumerate()
            .filter(|(_, (faces, e))| faces.len() == 1 && e.uses.len() == 2)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(one_face.len(), 1, "the boss's side meets itself along its seam");
        for &i in &one_face {
            assert!(seams[i], "edge {i}, the boss's side on both of its sides, is a seam");
            assert!(!mesh.edge_pickable(i), "edge {i} is drawn and picked as a seam");
            // Its end on the base circle, where a pick takes the circle.
            let line = &mesh.edges[i];
            let foot = [line[0], line[line.len() - 1]].into_iter().find(|p| (p.z - 20.0).abs() < 1e-6).unwrap();
            let picked = imp::resolve(&b, &[foot]).unwrap();
            let [_, _, z] = picked.points[0];
            assert!((z - 20.0).abs() < 1e-9, "the pick at {foot:?} took an edge through z = {z}");
        }
    }

    /// #12128: a chamfer too large for a block's top edge is refused in a chamfer's words, with
    /// no rolling ball, which a chamfer does not have, and names a distance that builds. The
    /// reporter's 3 mm on the 2.5 mm rounds was the refused case until #12127 made a chamfer
    /// past its corner rounds build (a sharp inner corner, with a cone at each round). So 3 mm
    /// now builds, and the refusal is checked at 12 mm, more than the 10 mm sides of the block.
    ///
    /// The 3 mm volume in closed form, as in #12127's tests: the 60 x 30 x 10 block, less
    /// 10 r^2 (1 - pi/4) at each of the four rounds (r = 2.5), less the chamfer past r:
    /// L d^2/2 + (2/3) pi r^2 d - (4/3) d (d - r)(d - 2r) with L = 160, the four straight runs.
    /// At d = 3 that is 18000 - 250 + 62.5 pi - (720 + 12.5 pi + 4) = 17026 + 50 pi.
    #[test]
    fn a_chamfer_past_the_rounded_corners_builds_and_one_taller_than_the_block_is_refused_in_its_own_words() {
        let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 30.0, 10.0)).unwrap();
        let uprights = [Vec3::new(0.0, 0.0, 5.0), Vec3::new(60.0, 0.0, 5.0), Vec3::new(60.0, 30.0, 5.0), Vec3::new(0.0, 30.0, 5.0)];
        let rounded = crate::fillet(&block, &uprights, 2.5).unwrap();
        // The top edge all round: the four straight edges and the four quarter circles.
        let c = 2.5 - 2.5 * std::f64::consts::FRAC_1_SQRT_2;
        let top = [
            Vec3::new(30.0, 0.0, 10.0),
            Vec3::new(60.0, 15.0, 10.0),
            Vec3::new(30.0, 30.0, 10.0),
            Vec3::new(0.0, 15.0, 10.0),
            Vec3::new(c, c, 10.0),
            Vec3::new(60.0 - c, c, 10.0),
            Vec3::new(60.0 - c, 30.0 - c, 10.0),
            Vec3::new(c, 30.0 - c, 10.0),
        ];
        assert!(imp::blend(&rounded, "chamfer", Kind::Chamfer, &top, &[2.0; 8]).is_ok(), "a 2 mm chamfer fits the 2.5 mm rounds");
        // #12127: past the rounds' radius the chamfer builds.
        let past = imp::blend(&rounded, "chamfer", Kind::Chamfer, &top, &[3.0; 8]).unwrap();
        let v = crate::validity(&past);
        assert!(v.record.is_ok(), "{:?}", v.record);
        assert!(matches!(v.smlib, Some(crate::SmlibCheck::Valid)), "{:?}", v.smlib);
        assert_eq!(past.face_count(), 18);
        let expected = 17026.0 + 50.0 * std::f64::consts::PI;
        let volume = past.volume_at(1e-6).unwrap();
        assert!((volume - expected).abs() <= 1e-9 * expected, "3 mm: {volume} mm^3, closed form {expected} mm^3");
        // Wider than the block's 10 mm sides: still too large, in a chamfer's words.
        let e = imp::blend(&rounded, "chamfer", Kind::Chamfer, &top, &[12.0; 8]).unwrap_err();
        let KernelError::TooLarge(text) = &e else { panic!("{e:?}") };
        assert!(text.starts_with("the chamfer is larger than the faces beside its edges allow"), "{text}");
        assert!(text.contains("the chamfer's offset does not fit a face it runs along; it builds at a distance of "), "{text}");
        assert!(!text.contains("ball") && !text.contains("roll"), "{text}");
        // The distance it names builds and is below the one asked. Which distance (today 2.5, the
        // rounds' radius) is #12127's known limit, so it is not pinned here.
        let Some(crate::BlendFit::Distance(fits)) = crate::named_blend_fit(text) else { panic!("{text}") };
        assert!(fits < 12.0, "{text}");
        assert!(imp::blend(&rounded, "chamfer", Kind::Chamfer, &top, &[fits; 8]).is_ok(), "{text}");
    }

    /// #16404: a 35 mm boss on a 50 mm base, 7.5 mm off its centre, so the boss's base circle
    /// touches the base's rim at (0, -25, 15) and the top face between them narrows to a point
    /// there. This was refused at any radius, naming that point; since
    /// tangency-labs/solidcore#3466 (T-7053) it builds, as the boss 1 mm clear of the rim does
    /// (#31695): the round keeps its radius and the base's cylindrical wall, continued up past
    /// the rim, trims it, so it dies out at the touch. Both are measured against the same slice
    /// integral: at the height `w` of the round's section above the top face the round reaches
    /// out to the circle of radius `17.5 + w` about the boss's axis, kept within the disc's
    /// circle of radius 25 (`circle_inter_area`), with `w = r (1 - cos(theta))` so the
    /// integrand has no endpoint singularity (Simpson, 128 intervals, within 1e-3).
    #[test]
    fn a_round_beside_a_face_that_narrows_to_a_point_builds_trimmed_by_the_rim() {
        let on_base = |offset: f64| {
            let base = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 25.0, 15.0).unwrap();
            let boss = crate::cylinder(Vec3::new(0.0, -offset, 15.0), Vec3::new(0.0, 0.0, 1.0), 17.5, 25.0).unwrap();
            crate::boolean(&base, &boss, crate::BoolOp::Union).unwrap().unwrap()
        };
        let circle_inter_area = |r1: f64, r2: f64, d: f64| -> f64 {
            if d >= r1 + r2 {
                return 0.0;
            }
            if d <= (r1 - r2).abs() {
                let small = r1.min(r2);
                return std::f64::consts::PI * small * small;
            }
            let a1 = cad_geom::det::acos(((d * d + r1 * r1 - r2 * r2) / (2.0 * d * r1)).clamp(-1.0, 1.0));
            let a2 = cad_geom::det::acos(((d * d + r2 * r2 - r1 * r1) / (2.0 * d * r2)).clamp(-1.0, 1.0));
            let t = ((-d + r1 + r2) * (d + r1 - r2) * (d - r1 + r2) * (d + r1 + r2)).max(0.0).sqrt();
            r1 * r1 * a1 + r2 * r2 * a2 - 0.5 * t
        };
        let expected_added = |offset: f64, r: f64| {
            let (r_disc, r_boss) = (25.0, 17.5);
            let boss_area = std::f64::consts::PI * r_boss * r_boss;
            let n = 128_u32;
            let dth = std::f64::consts::FRAC_PI_2 / f64::from(n);
            let mut sum = 0.0;
            for i in 0..=n {
                let th = f64::from(i) * dth;
                let w = r * (1.0 - cad_geom::det::cos(th));
                let extra = circle_inter_area(r_disc, r_boss + w, offset) - boss_area;
                let wt = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                sum += wt * extra * r * cad_geom::det::cos(th);
            }
            sum * dth / 3.0
        };
        for (offset, radius) in [(7.5, 2.0), (7.5, 0.5), (6.5, 2.0)] {
            let part = on_base(offset);
            let before = volume(&part);
            let joint = Vec3::new(17.5, -offset, 15.0);
            let built = imp::blend(&part, "fillet", Kind::Round(FilletTurn::Mitre), &[joint], &[radius])
                .unwrap_or_else(|e| panic!("offset {offset} r{radius}: {e:?}"));
            assert!(built.validity().is_empty(), "offset {offset} r{radius}: {:?}", built.validity());
            let added = volume(&built) - before;
            let expected = expected_added(offset, radius);
            assert!((added - expected).abs() < 1e-3, "offset {offset} r{radius}: added={added:.6} vs expected={expected:.6}");
            // past the rim, over the trimmed round: outside
            assert_eq!(built.classify_point(Vec3::new(0.0, -25.05, 15.0 + 0.5 * radius)).unwrap(), crate::PointClass::Outside);
        }
    }

    /// #31899: the same boss on a truncated cone, top radius 25, base radius 30 (its wall leans in
    /// over the top) or 22 (out). A blend of its foot wider than the 1 mm to the rim is trimmed by
    /// the cone continued past the rim. Each volume is the cone's and the boss's plus, over the
    /// height `u`, the integral of the circle the blend reaches to as far as it lies over the
    /// continued cone, less the boss's circle (by quadrature).
    #[test]
    fn a_boss_foot_blend_wider_than_the_room_to_a_cones_rim_is_trimmed_by_the_cone() {
        let on_cone = |radius: f64| {
            let section = [Vec2::ZERO, Vec2::new(radius, 0.0), Vec2::new(25.0, 15.0), Vec2::new(0.0, 15.0)];
            let region = Region2 { outer: Loop2::polygon(&section), holes: vec![] };
            let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
            let cone = crate::revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap();
            let boss = crate::cylinder(Vec3::new(0.0, -6.5, 15.0), Vec3::new(0.0, 0.0, 1.0), 17.5, 25.0).unwrap();
            crate::boolean(&cone, &boss, crate::BoolOp::Union).unwrap().unwrap()
        };
        let foot = [Vec3::new(17.5, -6.5, 15.0)];
        // the cone's base radius, the size, the volume with a chamfer and with a round (none: the
        // round that passes this cone's rim by so little is still refused)
        let rows = [
            (30.0, 1.2, 59869.2416, None),
            (30.0, 1.5, 59913.9686, None),
            (30.0, 2.0, 60007.0212, Some(59884.1369)),
            (30.0, 3.0, 60255.7005, Some(59999.5833)),
            (22.0, 1.2, 50193.2122, Some(50146.8242)),
            (22.0, 1.5, 50238.6151, Some(50166.3340)),
            (22.0, 2.0, 50335.1806, Some(50208.2325)),
            (22.0, 3.0, 50603.8585, Some(50325.9537)),
        ];
        for (radius, size, chamfered, rounded) in rows {
            let body = on_cone(radius);
            let kinds = [("chamfer", Kind::Chamfer, Some(chamfered)), ("fillet", Kind::Round(FilletTurn::Mitre), rounded)];
            for (name, kind, want) in kinds {
                let Some(want) = want else { continue };
                let built = imp::blend(&body, name, kind, &foot, &[size]).unwrap_or_else(|e| panic!("{name} {size} on {radius}: {e:?}"));
                assert!(built.validity().is_empty(), "{name} {size} on {radius}: {:?}", built.validity());
                let got = volume(&built);
                assert!((got - want).abs() < 1e-3, "{name} {size} on {radius}: {got} vs {want}");
            }
        }
    }

    /// A fixed-angle chamfer's refusal identifies the edge, limiting top face and first
    /// distance. Two explicit setbacks retain the common scale of both inputs.
    #[test]
    fn a_distance_angle_refusal_names_the_limiting_face_and_first_distance() {
        let body = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(30.0, 0.6, 10.0)).unwrap();
        let picks = [Vec3::new(15.0, 0.0, 10.0), Vec3::new(15.0, 0.6, 10.0)];
        let angle = 80.0_f64.to_radians();
        for second in [crate::ChamferSide::Angle(angle), crate::ChamferSide::Distance(angle.det_tan())] {
            let e = imp::sides(&body, &picks, 1.0, second, false).unwrap_err();
            let KernelError::TooLarge(text) = e else { panic!("{e:?}") };
            assert!(text.contains("at the edge at ("), "{text}");
            assert!(text.contains("limited by the face containing ("), "{text}");
            match second {
                crate::ChamferSide::Angle(_) => {
                    assert!(text.contains("the largest distance that fits is "), "{text}");
                    let named = crate::named_fit(&text).unwrap();
                    assert!(named > 0.29 && named <= 0.3, "{text}");
                }
                crate::ChamferSide::Distance(_) => assert!(text.contains("times the distances given"), "{text}"),
            }
        }
    }

    #[test]
    fn each_edge_takes_its_own_size() {
        let b = cube();
        let picks = [Vec3::new(10.0, 20.0, 20.0), Vec3::new(10.0, 0.0, 20.0)];
        let r = imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &picks, &[2.0, 3.0]).unwrap();
        assert!(near(volume(&r), 8000.0 - QUARTER * 13.0 * 20.0), "{}", volume(&r));
        let c = imp::blend(&b, "chamfer", Kind::Chamfer, &picks, &[2.0, 3.0]).unwrap();
        assert!(near(volume(&c), 8000.0 - 0.5 * 13.0 * 20.0), "{}", volume(&c));
        assert_eq!(c.history().map(|h| h.faces.iter().filter(|f| matches!(f.origins[..], [FaceOrigin::Edge { .. }])).count()), Some(2));
    }

    #[test]
    fn a_linear_radius_runs_from_the_start_end() {
        // 3 at x = 0 to 1 at x = 20: the balls' union, a cone, takes 18.5377834 (their great
        // circles, (1 - pi/4) L (r0^2 + r0 r1 + r1^2) / 3, would take 18.5988), from either end
        // given as the start with the law reversed.
        let b = cube();
        let at = Vec3::new(10.0, 20.0, 20.0);
        let law = RadiusSpline { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], radii: vec![3.0, 1.0] };
        let r = imp::variable(&b, at, Vec3::new(0.0, 20.0, 20.0), &law).unwrap();
        let want = 8000.0 - 18.5377834;
        assert!((volume(&r) - want).abs() < 0.01, "{}", volume(&r));
        let back = imp::variable(&b, at, Vec3::new(20.0, 20.0, 20.0), &law.reversed()).unwrap();
        assert!((volume(&back) - volume(&r)).abs() < 1e-6 * 8000.0);
    }

    /// A chamfer 5 back along the top and 2 down the side of the cube's edge y = 20, z = 20 (or
    /// 2 along the top and 5 down with `flip`): a 5 × 2 / 2 triangle along the 20 mm edge, its
    /// face coming from the edge.
    #[test]
    fn a_chamfer_takes_its_two_setbacks() {
        let b = cube();
        let at = Vec3::new(10.0, 20.0, 20.0);
        for flip in [false, true] {
            let r = imp::sides(&b, &[at], 5.0, crate::ChamferSide::Distance(2.0), flip).unwrap();
            assert!(near(volume(&r), 8000.0 - 100.0), "{}", volume(&r));
            let top = if flip { 18.0 } else { 15.0 };
            assert!(
                r.edges(0.01).unwrap().iter().any(|e| e.points.iter().all(|p| (p.y - top).abs() < 1e-6 && (p.z - 20.0).abs() < 1e-6)),
                "flip {flip}"
            );
            let h = r.history().unwrap();
            assert!(h.faces.iter().any(|f| f.origins == [crate::history::FaceOrigin::Edge { operand: 0, edge: edge_at(&b, at) }]));
        }
        let r = imp::sides(&b, &[at], 5.0, crate::ChamferSide::Angle(45f64.to_radians()), false).unwrap();
        assert!(near(volume(&r), 8000.0 - 12.5 * 20.0), "{}", volume(&r));
    }

    /// The setback corner a point names ([`imp::corner_vertices`]) is the body's vertex nearest
    /// it, within the pick tolerance, handed on at the vertex's own position in the B-rep; a
    /// point near no vertex is refused. On a 60 × 40 × 20 box as it is and turned (by the
    /// rotation of the quaternion (1, 2, 3, 4), whose matrix is 1/30 of integers) and moved, and
    /// on both held by a kernel that cannot mesh them: the corners come from the B-rep, which
    /// that kernel's bodies have, not from a mesh, which they do not.
    #[test]
    fn a_setback_corner_is_the_nearest_vertex_of_the_brep_at_its_own_position() {
        use solidcraft_geom::prelude::*;
        use solidcraft_kernel_api::{BackendError, BackendId, Exported, HeldBody, HeldMesh};
        #[derive(Debug)]
        struct Unmeshed(solidcore_record::brep::Brep);
        impl HeldBody for Unmeshed {
            fn backend(&self) -> BackendId {
                BackendId("unmeshed")
            }
            fn export(&self) -> std::result::Result<Exported, BackendError> {
                Ok(Exported { record: self.0.clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn tessellate(&self, _chord: f64, _angle: Option<f64>) -> Option<std::result::Result<HeldMesh, BackendError>> {
                Some(Err(BackendError::Invalid("this kernel makes no meshes".into())))
            }
        }
        let r = [[-20.0, 4.0, 22.0], [20.0, -10.0, 20.0], [10.0, 28.0, 4.0]].map(|row| row.map(|x| x / 30.0));
        let t = Vec3::new(5.0, -7.0, 11.0);
        let turn = |p: Vec3| {
            let row = |k: usize| r[k][0] * p.x + r[k][1] * p.y + r[k][2] * p.z;
            Vec3::new(row(0), row(1), row(2)) + t
        };
        // Column-major, as `transform_matrix` takes it.
        let m = [[r[0][0], r[1][0], r[2][0], 0.0], [r[0][1], r[1][1], r[2][1], 0.0], [r[0][2], r[1][2], r[2][2], 0.0], [t.x, t.y, t.z, 1.0]];
        let plain = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 20.0)).unwrap();
        let turned = crate::transform_matrix(&plain, m).unwrap();
        let held = |b: &Body| Body::held(std::sync::Arc::new(Unmeshed(b.record().clone())));
        let unmeshed = held(&plain);
        assert!(unmeshed.mesh(&crate::MeshTolerance::chord(0.1)).is_err(), "the held box has no mesh");
        let corners: Vec<Vec3> =
            [0.0, 60.0].into_iter().flat_map(|x| [0.0, 40.0].into_iter().flat_map(move |y| [0.0, 20.0].map(move |z| Vec3::new(x, y, z)))).collect();
        let middle = Vec3::new(30.0, 20.0, 10.0);
        for (what, body, turned) in [
            ("as it is", plain.clone(), false),
            ("turned", turned.clone(), true),
            ("held, as it is", unmeshed, false),
            ("held, turned", held(&turned), true),
        ] {
            let place = |p: Vec3| if turned { turn(p) } else { p };
            assert_eq!((body.face_count(), body.edge_count(), body.vertex_count()), (6, 12, 8), "{what}");
            let vertices: Vec<Vec3> = (0..8).map(|v| body.vertex_point(v).unwrap()).collect();
            // Each corner's own vertex, where the box puts it, and a pick 0.935 mm in from it
            // (a fortieth of the way to the middle).
            let want: Vec<[f64; 3]> = corners
                .iter()
                .map(|c| {
                    let v = vertices.iter().copied().min_by(|a, b| a.dist(place(*c)).total_cmp(&b.dist(place(*c)))).unwrap();
                    assert!(v.dist(place(*c)) < 1e-9, "{what}: the vertex at {c:?} is at {v:?}");
                    [v.x, v.y, v.z]
                })
                .collect();
            let picks = corners.iter().map(|c| place(*c + (middle - *c) * 0.025));
            let got = imp::corner_vertices(&body, picks).unwrap_or_else(|e| panic!("{what}: {e}"));
            let bits = |ps: &[[f64; 3]]| ps.iter().map(|p| p.map(f64::to_bits)).collect::<Vec<_>>();
            assert_eq!(bits(&got), bits(&want), "{what}: each corner at its vertex's own position");
            let far = imp::corner_vertices(&body, std::iter::once(place(middle)));
            assert!(far.as_ref().is_err_and(|e| e.to_string().contains("no corner near the setback point")), "{what}: {far:?}");
        }
    }

    /// A vertex that ends no edge names no setback corner ([`imp::corner_vertices`] takes the
    /// vertices its edges end at, as the mesh it replaced had nodes only there): a box whose top
    /// face holds a one-vertex loop (as a pole is held) at its middle, (30, 20, 20). A pick there
    /// is refused, as no edge ends within the pick tolerance; a pick by a corner names it.
    #[test]
    fn a_vertex_that_ends_no_edge_names_no_setback_corner() {
        use solidcore_record::brep::{Loop, Vertex};
        let mut record = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 20.0)).unwrap().record().clone();
        let on_top = |e: u32| {
            record
                .edges
                .get(e as usize)
                .is_some_and(|e| e.vertices.iter().all(|&v| record.vertices.get(v as usize).is_some_and(|v| v.point[2] == 20.0)))
        };
        let top = (0..record.faces.len())
            .find(|&f| {
                record.faces[f].loops.iter().all(|l| match l {
                    Loop::Edges { edges } => edges.iter().all(|u| on_top(u.edge)),
                    Loop::Vertex { .. } => false,
                })
            })
            .unwrap();
        let lone = u32::try_from(record.vertices.len()).unwrap();
        record.vertices.push(Vertex { point: [30.0, 20.0, 20.0], tolerance: 1e-7 });
        record.faces[top].loops.push(Loop::Vertex { vertex: lone });
        let body = Body::from_record(record).unwrap();
        assert_eq!((body.face_count(), body.edge_count(), body.vertex_count()), (6, 12, 9));
        assert_eq!(body.vertex_point(lone as usize), Some(Vec3::new(30.0, 20.0, 20.0)));
        let middle = imp::corner_vertices(&body, std::iter::once(Vec3::new(30.0, 20.0, 20.5)));
        assert!(middle.as_ref().is_err_and(|e| e.to_string().contains("no corner near the setback point")), "{middle:?}");
        let corner = imp::corner_vertices(&body, std::iter::once(Vec3::new(59.5, 39.5, 19.5))).unwrap();
        assert_eq!(corner, [[60.0, 40.0, 20.0]]);
    }

    /// The ladder's 08/006: a 2 mm chamfer of a cylinder's top rim. SMLib's cone and rail lie some
    /// 2e-5 mm off the faces they bound, more than the kernel's working tolerance; the body keeps
    /// the tolerances SMLib's record gave them, so its own record (and the saved body's) is valid
    /// and SMLib's check takes it back.
    #[test]
    fn an_smlib_blend_keeps_its_record_valid() {
        let c = crate::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
        let r = imp::blend(&c, "chamfer", Kind::Chamfer, &[Vec3::new(10.0, 0.0, 20.0)], &[2.0]).unwrap();
        let v = crate::validity(&r);
        assert!(v.record.is_ok(), "{:?}", v.record);
        assert!(matches!(v.smlib, Some(crate::SmlibCheck::Valid)), "{:?}", v.smlib);
        let saved = crate::decode_native_body(&crate::encode_native_body(&r).unwrap()).unwrap();
        assert!(crate::validity(&saved).record.is_ok());
        assert!(
            crate::validity(
                &crate::transform_matrix(&saved, [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [5.0, 0.0, 0.0, 1.0]]).unwrap()
            )
            .record
            .is_ok()
        );
    }

    /// #18204: a round beside a 0.8 mm chamfer on the neighbouring top edge, with a radius 1.5e-5 to
    /// 2.5e-5 mm over the chamfer's size, is built and passes SMLib's check, like the radii just
    /// under and just over that band; it failed with "Unable to map new Fillet Edge back to Edge
    /// in Target Brep". Its volume is measured in solidcore's blend tests.
    #[test]
    fn a_round_a_hair_larger_than_the_chamfer_beside_it_is_built() {
        let b = box_solid(Vec3::new(0.0, -4.15, 0.0), Vec3::new(33.0, 4.15, 9.7)).unwrap();
        let c = imp::blend(&b, "chamfer", Kind::Chamfer, &[Vec3::new(33.0, 0.0, 9.7)], &[0.8]).unwrap();
        for g in [1.3e-5, 1.5e-5, 1.8e-5, 2.0e-5, 2.5e-5, 3.0e-5] {
            let r = imp::blend(&c, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(16.5, 4.15, 9.7)], &[0.8 + g]);
            let r = match r {
                Ok(r) => r,
                Err(e) => panic!("g {g}: {e}"),
            };
            assert_eq!(r.face_count(), 8, "g {g}");
            assert!(matches!(crate::validity(&r).smlib, Some(crate::SmlibCheck::Valid)), "g {g}");
        }
    }

    #[test]
    fn options_smlib_cannot_build_are_refused() {
        assert!(unsupported("x").to_string().contains("not supported yet"));
        let b = cube();
        // A radius law down to zero inside the edge would pinch the round to a point.
        let pinch = RadiusSpline { degree: 1, knots: vec![0.0, 0.0, 0.5, 1.0, 1.0], radii: vec![4.0, 0.0, 4.0] };
        assert!(imp::variable(&b, Vec3::new(10.0, 20.0, 20.0), Vec3::new(0.0, 20.0, 20.0), &pinch).is_err());
        assert!(imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(10.0, 20.0, 20.0)], &[f64::NAN]).is_err());
        assert!(imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(f64::NAN, 20.0, 20.0)], &[1.0]).is_err());
        assert!(imp::blend(&b, "fillet", Kind::Round(FilletTurn::Mitre), &[], &[]).is_err());
    }

    /// A convex and a concave round that meet at a vertex of four edges: the slab [0, 10] x
    /// [-10, 10] x [-10, 0] with the riser [-5, 10] x [0, 10] x [0, 10] on it, rounded along
    /// the slab's convex top edge on its wall x = 0 and the concave edge under the riser's front
    /// y = 0. Each round alone builds; together they are refused with the kernel's own reason,
    /// not a refusal that says only that SMLib cannot build them.
    #[test]
    fn a_convex_and_a_concave_round_at_a_vertex_of_four_edges_are_refused_saying_why() {
        let slab = box_solid(Vec3::new(0.0, -10.0, -10.0), Vec3::new(10.0, 10.0, 0.0)).unwrap();
        let riser = box_solid(Vec3::new(-5.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let b = crate::boolean(&slab, &riser, crate::BoolOp::Union).unwrap().unwrap();
        let picks = [Vec3::new(0.0, -5.0, 0.0), Vec3::new(5.0, 0.0, 0.0)];
        for p in picks {
            let alone = fillet(&b, &[p], 1.0, FilletTurn::Mitre).unwrap();
            assert!(volume(&alone) != volume(&b), "{p:?}");
        }
        let e = fillet(&b, &picks, 1.0, FilletTurn::Mitre).unwrap_err();
        let KernelError::Invalid(text) = &e else { panic!("{e:?}") };
        assert!(text.contains("not supported yet: a convex and a concave round meeting at a vertex of four edges"), "{text}");
        assert!(text.contains("at any size (#10876)"), "{text}");
    }

    /// A smooth edge (a round's seam with the face it runs into) has nothing to round: refused
    /// before SMLib, saying so. An edge that runs on tangentially into one left out is SMLib's to
    /// end: the end face's top edge into the round's end arc builds, its round run on through the
    /// arc's round until it leaves the material (rig fillets/1207-fillet-box-end-edge-into-
    /// unblended-round), and with its tangent chain the edge builds too; a vertical edge run on
    /// up a top round's end arc into the corner (ladder 07-fillets/018) builds.
    #[test]
    fn smooth_edges_and_unfinished_tangent_chains_are_refused_saying_why() {
        let b = cube();
        let rounded = fillet(&b, &[Vec3::new(10.0, 20.0, 20.0)], 3.0, FilletTurn::Mitre).unwrap();
        // the seam where the r3 round meets the top, 3 in from the old edge
        let seam = imp::blend(&rounded, "fillet", Kind::Round(FilletTurn::Mitre), &[Vec3::new(10.0, 17.0, 20.0)], &[1.0]).unwrap_err().to_string();
        assert!(seam.contains("is smooth: its faces meet tangentially, so there is nothing to round"), "{seam}");
        // the end face's top edge runs on tangentially into the round's end arc: its r1 round
        // goes on along y through the r3 round until that drops below it, at y = 17 + sqrt(5)
        // (the rig case's closed form: 8000 - 20 (9 - 9 pi/4) - 17 (1 - pi/4) - 0.218236)
        let top = Vec3::new(0.0, 8.0, 20.0);
        let alone = fillet(&rounded, &[top], 1.0, FilletTurn::Mitre).unwrap();
        assert!((volume(&alone) - 7957.505202).abs() < 1e-3, "{}", volume(&alone));
        let chain = crate::tangent_chain(&rounded, &[top]).unwrap();
        assert!(chain.len() > 1, "{chain:?}");
        let whole = fillet(&rounded, &chain, 1.0, FilletTurn::Mitre).unwrap();
        assert!(volume(&whole) < volume(&rounded));

        // r5 and r3 on two top edges at a corner, then r2 on the vertical edge under them: it
        // runs on up the r5 round's end arc, and SMLib ends it there
        let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 20.0)).unwrap();
        let b = fillet(&b, &[Vec3::new(30.0, 40.0, 20.0)], 5.0, FilletTurn::Mitre).unwrap();
        let b = fillet(&b, &[Vec3::new(60.0, 20.0, 20.0)], 3.0, FilletTurn::Mitre).unwrap();
        let vertical = Vec3::new(60.0, 40.0, 8.0);
        let chain = crate::tangent_chain(&b, &[vertical]).unwrap();
        assert!(chain.len() > 1, "{chain:?}");
        let run_on = fillet(&b, &[vertical], 2.0, FilletTurn::Mitre).unwrap();
        assert!(volume(&run_on) < volume(&b));
    }

    /// Issue #22190: a 3x45° profile chamfer meeting an obliquely sloped outer wall (~168°
    /// corner) joined with a rectangular boss flush under the bottom flat, then R1 filleted
    /// on the chamfer's end edges. At the sloped corner the top-face rail end projects
    /// `cot(theta) = 61/13 ≈ 4.69 mm` past the chamfer vertex — farther than the chamfer's
    /// 4.24 mm span — so both base-surface trace extension and cylinder axial extension must
    /// account for oblique end reach along the filleted edge.
    #[test]
    fn oblique_chamfer_end_fillet_after_joined_boss_succeeds() {
        use crate::BoolOp;
        use solidcore_record::{Loop2, Plane, Region2, Vec2};

        let make_bar = |len: f64| -> Body {
            let pts = [Vec2::new(-24.0, 40.0), Vec2::new(0.0, 3.0), Vec2::new(3.0, 0.0), Vec2::new(45.0, 0.0), Vec2::new(45.0, 40.0)];
            crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, len).unwrap().remove(0)
        };
        let make_boss = |y_top: f64, bevel45: bool, len: f64| -> Body {
            let h = 1.5;
            let pts = if bevel45 {
                [Vec2::new(3.0, y_top), Vec2::new(3.0 + h, y_top - h), Vec2::new(11.6, y_top - h), Vec2::new(11.6, y_top)]
            } else {
                [Vec2::new(3.0, y_top), Vec2::new(3.0, y_top - h), Vec2::new(11.6, y_top - h), Vec2::new(11.6, y_top)]
            };
            crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&pts), holes: vec![] }], 0.0, len).unwrap().remove(0)
        };

        // Exact cross-section area of bar + rectangular boss:
        // bar = 45*40 + 0.5*24*37 - 0.5*3*3 = 2239.5; boss = 8.6*1.5 = 12.9; total = 2252.4.
        // One R1 end fillet along the 3*sqrt(2) chamfer removes:
        //   3*sqrt(2)*(1 - pi/4) + (cot(theta_top) - cot(45°))*(5/6 - pi/4)
        // where cot(theta_top) = 61/13 and cot(45°) = 1 (vertical boss wall at x = 3).
        let one_end_removal = 3.0 * 2.0_f64.sqrt() * QUARTER + (48.0 / 13.0) * (5.0 / 6.0 - std::f64::consts::FRAC_PI_4);

        // Short bar (len = 50), flush rectangular boss, single end edge.
        let joined_50 = crate::boolean(&make_bar(50.0), &make_boss(0.0, false, 50.0), BoolOp::Union).unwrap().unwrap();
        let r50 = fillet(&joined_50, &[Vec3::new(1.5, 1.5, 50.0)], 1.0, FilletTurn::Mitre).unwrap();
        let v50 = crate::validity(&r50);
        assert!(v50.record.is_ok(), "{:?}", v50.record);
        assert!(matches!(v50.smlib, Some(crate::SmlibCheck::Valid)), "{:?}", v50.smlib);
        let want_50 = 2252.4 * 50.0 - one_end_removal;
        assert!((volume(&r50) - want_50).abs() < 1e-3, "got {}, want {want_50}", volume(&r50));

        // Full-length bar (len = 300), flush rectangular boss, both chamfer end edges.
        let joined_300 = crate::boolean(&make_bar(300.0), &make_boss(0.0, false, 300.0), BoolOp::Union).unwrap().unwrap();
        let r300 = fillet(&joined_300, &[Vec3::new(1.5, 1.5, 300.0), Vec3::new(1.5, 1.5, 0.0)], 1.0, FilletTurn::Mitre).unwrap();
        let v300 = crate::validity(&r300);
        assert!(v300.record.is_ok(), "{:?}", v300.record);
        assert!(matches!(v300.smlib, Some(crate::SmlibCheck::Valid)), "{:?}", v300.smlib);
        let want_300 = 2252.4 * 300.0 - 2.0 * one_end_removal;
        assert!((volume(&r300) - want_300).abs() < 1e-2, "got {}, want {want_300}", volume(&r300));

        // 45° beveled boss shifted by -5e-7 under the flat (single edge and tangent chain).
        let joined_bevel = crate::boolean(&make_bar(50.0), &make_boss(-5e-7, true, 50.0), BoolOp::Union).unwrap().unwrap();
        let seed = Vec3::new(1.5, 1.5, 50.0);
        let single = fillet(&joined_bevel, &[seed], 1.0, FilletTurn::Mitre).unwrap();
        let vs = crate::validity(&single);
        assert!(vs.record.is_ok(), "{:?}", vs.record);
        assert!(matches!(vs.smlib, Some(crate::SmlibCheck::Valid)), "{:?}", vs.smlib);
        assert!(volume(&single) < volume(&joined_bevel));
        let chain = crate::tangent_chain(&joined_bevel, &[seed]).unwrap();
        assert!(chain.len() > 1, "{chain:?}");
        let chained = fillet(&joined_bevel, &chain, 1.0, FilletTurn::Mitre).unwrap();
        let vc = crate::validity(&chained);
        assert!(vc.record.is_ok(), "{:?}", vc.record);
        assert!(matches!(vc.smlib, Some(crate::SmlibCheck::Valid)), "{:?}", vc.smlib);
        assert!(volume(&chained) < volume(&joined_bevel));
    }

    /// A plate with a shallow bottom pocket whose straight side edges are clipped symmetrically
    /// on -X and +X by through-bores: a 0.5 mm chamfer on the clipped pocket edge overflows
    /// across the bore's cylindrical wall and must sew cleanly on both sides regardless of the
    /// bore cylinder's seam orientation.
    #[test]
    fn a_pocket_edge_clipped_by_symmetric_through_bores_chamfers_both_sides() {
        let plate = box_solid(Vec3::new(-100.0, -40.0, 0.0), Vec3::new(100.0, 40.0, 12.0)).unwrap();
        let pocket = box_solid(Vec3::new(-60.0, -20.0, -1.0), Vec3::new(60.0, 20.0, 4.0)).unwrap();
        let body = crate::boolean(&plate, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
        let bore_neg = crate::cylinder(Vec3::new(-68.0, -18.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 14.0).unwrap();
        let body = crate::boolean(&body, &bore_neg, crate::BoolOp::Cut).unwrap().unwrap();
        let bore_pos = crate::cylinder(Vec3::new(68.0, -18.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 14.0).unwrap();
        let body = crate::boolean(&body, &bore_pos, crate::BoolOp::Cut).unwrap().unwrap();

        let before = volume(&body);
        let neg_pick = Vec3::new(-60.0, 4.0, 0.0);
        let pos_pick = Vec3::new(60.0, 4.0, 0.0);

        let neg = chamfer(&body, &[neg_pick], 0.5).unwrap();
        let pos = chamfer(&body, &[pos_pick], 0.5).unwrap();
        let both = chamfer(&body, &[neg_pick, pos_pick], 0.5).unwrap();

        for (label, out) in [("neg", &neg), ("pos", &pos), ("both", &both)] {
            let v = crate::validity(out);
            assert!(v.record.is_ok(), "{label}: {:?}", v.record);
            assert!(matches!(v.smlib, Some(crate::SmlibCheck::Valid)), "{label}: {:?}", v.smlib);
        }

        let removed_neg = before - volume(&neg);
        let removed_pos = before - volume(&pos);
        let removed_both = before - volume(&both);
        assert!(removed_neg > 3.5 && removed_neg < 4.5, "removed_neg={removed_neg}");
        assert!((removed_neg - removed_pos).abs() < 1e-4, "neg={removed_neg}, pos={removed_pos}");
        assert!((removed_both - 2.0 * removed_neg).abs() < 1e-3, "both={removed_both}, 2*neg={}", 2.0 * removed_neg);
    }

    /// The plate of #24999 in z 0..1, 1000 x 200: its outline the closed fit spline through 8
    /// points (one curve, so its side is one face and each rim one closed edge), hollowed to a
    /// closed cavity 0.24 inside; and the outline's area and length. Area by Green's theorem,
    /// (1/2) the integral of x y' - y x' over the cubic pieces, a polynomial of degree 5 that
    /// 5-point Gauss-Legendre integrates exactly; length the integral of the speed by the same
    /// rule on 200 steps of each piece, to rounding.
    fn hollowed_fit_point_plate() -> (Body, f64, f64) {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let fit =
            [[500.0, 0.0], [379.0, 75.7], [0.0, 90.0], [-379.0, 75.7], [-500.0, 0.0], [-329.0, -65.7], [0.0, -110.0], [329.0, -65.7], [500.0, 0.0]];
        let fit: Vec<Vec2> = fit.iter().map(|&[x, y]| Vec2::new(x, y)).collect();
        let pieces = solidcore_ops::fit_projection::fit_beziers(&fit, true).unwrap();
        const X: [f64; 5] = [0.0, -0.538_469_310_105_683_1, 0.538_469_310_105_683_1, -0.906_179_845_938_664, 0.906_179_845_938_664];
        const W: [f64; 5] =
            [0.568_888_888_888_888_9, 0.478_628_670_499_366_5, 0.478_628_670_499_366_5, 0.236_926_885_056_189_1, 0.236_926_885_056_189_1];
        let (mut area, mut length) = (0.0, 0.0);
        for [p0, p1, p2, p3] in &pieces {
            for i in 0..200 {
                let (a, b) = (f64::from(i) / 200.0, f64::from(i + 1) / 200.0);
                for (x, w) in X.iter().zip(W) {
                    let t = 0.5 * (a + b) + 0.5 * (b - a) * x;
                    let u = 1.0 - t;
                    let at = |c: fn(&Vec2) -> f64| c(p0) * u * u * u + c(p1) * 3.0 * u * u * t + c(p2) * 3.0 * u * t * t + c(p3) * t * t * t;
                    let rate = |c: fn(&Vec2) -> f64| 3.0 * (u * u * (c(p1) - c(p0)) + 2.0 * u * t * (c(p2) - c(p1)) + t * t * (c(p3) - c(p2)));
                    let (dx, dy) = (rate(|v| v.x), rate(|v| v.y));
                    let weight = 0.5 * (b - a) * w;
                    length += weight * (dx * dx + dy * dy).sqrt();
                    area += weight * 0.5 * (at(|v| v.x) * dy - at(|v| v.y) * dx);
                }
            }
        }
        let segs = pieces.iter().map(|&[p0, p1, p2, p3]| Seg2::Cubic { p0, p1, p2, p3 }).collect();
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let plate = crate::extrude_whole_sides(&Plane::XY, &[region], 0.0, 1.0, &|_, _| true).unwrap().remove(0);
        (crate::shell(&plate, &[], 0.24).unwrap(), area, length)
    }

    /// #24999: the top outer rim of a 1000 x 200 x 1 plate hollowed to a 0.24 wall, chamfered
    /// 0.2. SMLib picks an edge by a point, its nearest edge; the point was the middle of the
    /// rim's polyline in a mesh of chord 2 mm, which at the plate's tip stood inside the outline,
    /// nearer the cavity's rim 0.24 in and 0.24 down, and SMLib chamfered that rim: on 0.53 a
    /// stitching failure, later no result. The point is now on the rim itself, every other edge
    /// at least the wall away. Expected by hand from the outline's area A and length L (the
    /// issue's own quadrature: A = 160562.2438, L = 2104.5501): the cavity is the outline offset
    /// 0.24 inward, A - 0.24 L + pi 0.24^2 (a closed outline turning once, its least radius of
    /// curvature far above 0.24), over 1 - 2 (0.24); the chamfer takes a triangle of legs 0.2,
    /// area 0.02, whose centroid runs 0.2/3 in from the outline, so by Pappus 0.02 (L - 2 pi 0.2/3).
    #[test]
    fn a_chamfer_picks_the_rim_it_is_given_not_a_cavity_rim_the_mesh_chord_lies_nearer() {
        use std::f64::consts::PI;
        let (body, area, length) = hollowed_fit_point_plate();
        assert!((area - 160_562.243_8).abs() < 5e-5 && (length - 2_104.550_1).abs() < 5e-5, "A {area}, L {length}");
        let rim = Vec3::new(0.0, -110.0, 1.0);
        let picked = imp::resolve(&body, &[rim]).unwrap();
        let ([e], [[x, y, z]]) = (picked.edges.as_slice(), picked.points.as_slice()) else { panic!("one edge picked") };
        let point = Vec3::new(*x, *y, *z);
        let own = imp::exact_distance(&body, *e, point).unwrap();
        assert!(own < 1e-9, "the point SMLib picks by is {own} off its edge");
        for other in (0..body.edge_count()).filter(|i| i != e) {
            let d = imp::exact_distance(&body, other, point).unwrap();
            assert!(d > 0.3, "edge {other} is {d} from the point that picks edge {e}");
        }
        let wall = 0.24;
        let hollowed = area - (area - wall * length + PI * wall * wall) * (1.0 - 2.0 * wall);
        let want = hollowed - 0.02 * (length - 2.0 * PI * 0.2 / 3.0);
        let out = chamfer(&body, &[rim], 0.2).unwrap();
        let v = crate::validity(&out);
        assert!(v.record.is_ok(), "{:?}", v.record);
        assert!((volume(&out) - want).abs() < 1e-7 * want, "{} against {want}", volume(&out));
    }

    #[test]
    fn smlib_edges_for_blend_maps_identity_permuted_pieces_and_missing() {
        use solidcraft_smlib::history::{Order, Piece};
        assert_eq!(imp::smlib_edges_for_blend(&[2, 5], None), None);
        assert_eq!(imp::smlib_edges_for_blend(&[2, 5], Some(&Order::default())), Some(vec![2, 5]));
        let permuted = Order { faces: Vec::new(), edges: vec![3, 0, 2, 1], pieces: Vec::new() };
        assert_eq!(imp::smlib_edges_for_blend(&[2, 0], Some(&permuted)), Some(vec![2, 1]));
        assert_eq!(imp::smlib_edges_for_blend(&[9], Some(&permuted)), None);
        let with_pieces = Order {
            faces: Vec::new(),
            edges: vec![0, 1, 2],
            pieces: vec![Piece { edge: 2, canonical: 2, faces: vec![0, 1] }, Piece { edge: 2, canonical: 3, faces: vec![2, 3] }],
        };
        assert_eq!(imp::smlib_edges_for_blend(&[3, 0], Some(&with_pieces)), Some(vec![2, 0]));
    }

    /// Issue #18376: cutting a Ø3.8 mm notch 2.0e-5 mm from a periodic spline's seam at (30, 0)
    /// leaves a ~2.0e-5 mm edge on the top loop whose midpoint is within body tolerance of the
    /// adjacent edge. Tangent propagation picks both top edges; passing their resolved edge
    /// indices directly avoids SMLib's spatial midpoint re-pick refusal ("selection point 2 is
    /// equally near to two edges or faces").
    #[test]
    fn notched_spline_micro_edge_does_not_fail_with_ambiguous_edge_pick() {
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

        let pts = [
            Vec2::new(30.0, 0.0),
            Vec2::new(22.7, 15.1),
            Vec2::new(0.0, 18.0),
            Vec2::new(-22.7, 15.1),
            Vec2::new(-30.0, 0.0),
            Vec2::new(-19.7, -13.1),
            Vec2::new(0.0, -22.0),
            Vec2::new(19.7, -13.1),
            Vec2::new(30.0, 0.0),
        ];
        let pieces = solidcore_ops::fit_projection::fit_beziers(&pts, true).unwrap();
        let segs = pieces.iter().map(|&[p0, p1, p2, p3]| Seg2::Cubic { p0, p1, p2, p3 }).collect();
        let base =
            crate::extrude_whole_sides(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 25.0, &|_, _| true).unwrap().remove(0);
        let notch = crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(Vec2::new(30.0, 1.90002), 1.9), holes: vec![] }], 12.5, 25.0)
            .unwrap()
            .remove(0);
        let notched = crate::boolean(&base, &notch, crate::BoolOp::Cut).unwrap().unwrap();
        let chain = crate::tangent_chain(&notched, &[Vec3::new(-30.0, 0.0, 25.0)]).unwrap();
        assert_eq!(chain.len(), 2, "expected long spline rim and micro-edge in chain: {chain:?}");
        if let Err(e) = crate::fillet_removing(&notched, &chain, 1.0, FilletTurn::Mitre) {
            let text = e.to_string();
            assert!(!text.contains("equally near to two edges"), "spatial midpoint re-pick refusal: {text}");
            assert!(!text.contains("selection point"), "spatial midpoint re-pick refusal: {text}");
        }
    }
}
