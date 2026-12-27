//! The least scale of a corner's setbacks at which its G1 fill is certified convex (the
//! fork's `SmBlendSetback::CertifiedScale`, `sm_SbModelRounds`; tangency-labs/smlib
//! 250cb3f, f1d81f4; smlib#104; 20b1c01, smlib#106(a)).
//!
//! Upstream: `source/SMLib/src/SmBlendSetback.cpp`, `source/SMLib/inc/SmBlendSetback.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`certified_scale`] | `SmBlendSetback::CertifiedScale` |
//! | `model_rounds` (private) | `sm_SbModelRounds` |
//!
//! The corner's rounds are made from its geometry: edge i's round, of radius r between its
//! faces f and g (normals n out of the material), has its ball's centre C at
//! `V + t a + s r (n_f + n_g) / (1 + n_f . n_g)` at t along the edge from the vertex V
//! (`s = -1` at a convex edge, the ball in the material; `+1` at a concave one), its section
//! the arc from `C - s r n_f` to `C - s r n_g` about C, the rational quadratic through the
//! edge's point with the weight cos of half the arc, `(1 + n_f . n_g) / 2` under the root. A
//! round runs from its end section away from the vertex, linear along.
//!
//! Deviations: the fork's status, `rdScale`, `*plSolves` and `*ppReason` are one return
//! value ([`CertifiedScale`]) or a [`Refusal`]; the solves of a refused search are not
//! returned.

use super::graph::faces_common_point;
use super::{
    el, fill_hole_probe, smax, smin, with_attempt_stop, Edge, Face, FillStats, Probe, Refusal,
    Round,
};
use crate::error::Result;
use crate::geom::vector3d::sqrt;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::KnotType;
use crate::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData, SurfParamType,
};
use crate::surface::surface::Surface;
use cad_geom::sort::SliceSort as _;
use core::cmp::Ordering;
use core::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, PoisonError};

/// What [`certified_scale`] finds.
#[derive(Debug, Clone, PartialEq)]
pub struct CertifiedScale {
    /// `rdScale`: the locally least certifying scale on a grid of `1e-3`, 1 where
    /// the setbacks themselves do; 0 where none up to 2 does.
    pub scale: f64,
    /// `*plSolves`: the quadratic programmes solved.
    pub solves: usize,
    /// `*plAttempts`: fills built by the search, at most 12.
    pub attempts: usize,
    /// Exact sector-row materialization attempts across every fill in the search.
    pub qp_rows_built: usize,
    /// Maximum constraint working-set size across the search's quadratic programmes.
    pub qp_peak_rows_held: usize,
    /// Dual active-set iterations across every fill in the search.
    pub qp_steps: usize,
    /// `*ppReason`: why none certifies, with a scale of 0.
    pub reason: Option<&'static str>,
}

/// The modeled round and its source edge index before ordering by geometry.
pub struct ModelRound {
    pub index: usize,
    pub(crate) surface: Surface,
    pub(crate) end: f64,
}

impl ModelRound {
    pub fn round(&self) -> Round<'_> {
        Round {
            surface: &self.surface,
            along: SurfParamType::U,
            end: self.end,
            corner_above: false,
        }
    }
}

fn compare_direction(a: Vec3, b: Vec3) -> Ordering {
    let compare = |a: f64, b: f64| {
        let canonical = |value: f64| if value == 0.0 { 0.0 } else { value };
        canonical(a).total_cmp(&canonical(b))
    };
    compare(a.x, b.x)
        .then_with(|| compare(a.y, b.y))
        .then_with(|| compare(a.z, b.z))
}

/// Whether the corner has distinct nominal radii.
pub fn unequal_radii(edges: &[Edge]) -> bool {
    edges.first().is_some_and(|first| {
        edges
            .iter()
            .any(|edge| edge.radius.to_bits() != first.radius.to_bits())
    })
}

/// `sm_SbModelRounds`: the corner's constant circular rounds, one per edge, each ending at
/// its setback (module docs).
pub fn model_rounds(
    faces: &[Face],
    edges: &[Edge],
    setbacks: &[f64],
) -> core::result::Result<Vec<ModelRound>, Refusal> {
    let n = edges.len();
    if n < 3 || faces.len() != n || setbacks.len() != n {
        return Err(Refusal::invalid(
            "SmBlendSetback: a corner needs three or more edges, as many faces and setbacks",
        ));
    }
    // the vertex: the faces' planes' common point (least squares)
    let v = faces_common_point(faces).ok_or_else(|| {
        Refusal::invalid("SmBlendSetback: the corner's faces meet in no one point")
    })?;
    let mut surfaces = Vec::with_capacity(n);
    // The graph starts on the first round and follows its section direction.
    // Neither should depend on the order in which edges were picked.
    let mut ordered: Vec<_> = edges.iter().enumerate().collect();
    let unequal = unequal_radii(edges);
    if unequal {
        ordered.sort_by_erased(|(_, a), (_, b)| compare_direction(b.away, a.away));
    }
    for (i, edge) in ordered {
        let [mut f, mut g] = edge.faces;
        let setback = el(setbacks, i)?;
        if f >= n || g >= n || !(edge.radius > 0.0) || !(setback > 0.0) {
            return Err(Refusal::invalid(
                "SmBlendSetback: an edge needs a positive radius, a positive setback and two of the faces given",
            ));
        }
        if unequal && compare_direction(el(faces, f)?.normal, el(faces, g)?.normal).is_gt() {
            core::mem::swap(&mut f, &mut g);
        }
        let nf = el(faces, f)?.normal;
        let ng = el(faces, g)?.normal;
        // convex where the other edge on face g runs into face f's material
        let mut side = 0.0;
        for (j, other) in edges.iter().enumerate() {
            if j != i && (other.faces[0] == g || other.faces[1] == g) {
                side = other.away.dot(nf);
            }
        }
        if side == 0.0 {
            return Err(Refusal::invalid(
                "SmBlendSetback: an edge's face holds no other edge of the corner",
            ));
        }
        let s = if side < 0.0 { -1.0 } else { 1.0 };
        let r = edge.radius;
        let c = nf.dot(ng);
        if !(1.0 + c > 1.0e-9) {
            return Err(Refusal::invalid(
                "SmBlendSetback: an edge's faces fold onto each other",
            ));
        }
        let sw = (nf + ng) * (s * r / (1.0 + c));
        let w = sqrt(0.5 * (1.0 + c));
        let len = 2.0 * r;
        let mut pts: Vec<Point3> = Vec::with_capacity(6);
        let mut wts: Vec<f64> = Vec::with_capacity(6);
        for k in 0..2 {
            let se = v + edge.away * (setback + f64::from(k) * len);
            let sc = se + sw;
            pts.push(sc - nf * (s * r));
            pts.push(se);
            pts.push(sc - ng * (s * r));
            wts.push(1.0);
            wts.push(w);
            wts.push(1.0);
        }
        let um = [2, 2];
        let vm = [3, 3];
        let uk = [setback, setback + len];
        let vk = [0.0, 1.0];
        let surface = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 2,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &um,
            v_multiplicities: &vm,
            u_knots: &uk,
            v_knots: &vk,
            knot_type: KnotType::Unspecified,
            weights: Some(&wts),
            uv_domain: None,
        })?;
        surfaces.push(ModelRound {
            index: i,
            surface: Surface::from(surface),
            end: setback,
        });
    }
    Ok(surfaces)
}

/// The corner whose model is filled (`CertifiedScale`'s arguments, for its `at` and
/// `model`).
struct Model<'a> {
    kernel: &'a Kernel,
    faces: &'a [Face],
    edges: &'a [Edge],
    setbacks: &'a [f64],
    most: Option<&'a [f64]>,
    size: f64,
}

impl Model<'_> {
    /// `at`: the setbacks at scale k, each k times its own, held at its most.
    fn at(&self, k: f64) -> Result<Vec<f64>> {
        let mut out = self.setbacks.to_vec();
        for (i, x) in out.iter_mut().enumerate() {
            *x *= k;
            if let Some(m) = self.most {
                *x = smin(*x, el(m, i)?);
            }
        }
        Ok(out)
    }

    /// `model`: the model's fill at scale k, its probe at degree 9 (`probe`), or whether the
    /// fill itself is certified at some degree (`true`; [`Probe::certify_only`]).
    fn run(
        &self,
        k: f64,
        probe: Option<&mut Probe>,
        work: &mut FillStats,
    ) -> core::result::Result<bool, Refusal> {
        let ks = self.at(k)?;
        let surfaces = model_rounds(self.faces, self.edges, &ks)?;
        let rounds: Vec<_> = surfaces.iter().map(ModelRound::round).collect();
        let tol = 1.0e-9 * (1.0 + k * self.size);
        let mut as_fill = Probe {
            fill: true,
            certify_only: true,
            ..Probe::default()
        };
        let is_probe = probe.is_some();
        let mut stats = FillStats::default();
        let result = fill_hole_probe(
            self.kernel,
            self.faces,
            &rounds,
            tol,
            probe.unwrap_or(&mut as_fill),
            &mut stats,
        );
        work.solves = work.solves.saturating_add(stats.solves);
        work.qp_rows_built = work.qp_rows_built.saturating_add(stats.qp_rows_built);
        work.qp_peak_rows_held = work.qp_peak_rows_held.max(stats.qp_peak_rows_held);
        work.qp_steps = work.qp_steps.saturating_add(stats.qp_steps);
        match result {
            Err(_) if !is_probe && stats.uncertified => Ok(false),
            Err(refusal) => Err(refusal),
            Ok(_) => Ok(!is_probe),
        }
    }
}

/// `SmBlendSetback::CertifiedScale`: the smallest certifying scale on the grid whose neighbour below fails; monotonicity checked, not proved.
///
/// The grid is thousandths in `[1, 2]`. Each setback is multiplied by the scale before
/// being held at its `most`. The search returns 1 if the original fill certifies, 0 with
/// its reason if the fill at 2 does not, otherwise bisects integer grid indices. At most
/// 12 fills are built. Certification is of the QP's least-energy solution at fixed
/// subdivision depth; neither that verdict nor the room-limited feasible sets are proved
/// monotone. The result is certified at its own scale and its immediate predecessor fails.
///
/// # Errors
/// [`Refusal`] with `SM_ERR_INVALID_INPUT` and its reason where the corner is not one of
/// planes and straight edges, or `most` is not one per edge; a failing fill's refusal.
pub fn certified_scale(
    kernel: &Kernel,
    faces: &[Face],
    edges: &[Edge],
    setbacks: &[f64],
    most: Option<&[f64]>,
) -> core::result::Result<CertifiedScale, Refusal> {
    certified_scale_on(kernel, faces, edges, setbacks, most, round_depth())
}

/// How many steps of the search a round looks ahead: 1 (one attempt at a time) with fewer
/// than three threads ([`solidcore_par::threads`]; the browser build without its worker pool), else the most whose attempts (`2^depth - 1`) the threads
/// hold, at most [`MOST_ROUND_DEPTH`].
fn round_depth() -> usize {
    let threads = solidcore_par::threads();
    let mut depth = 1;
    while depth < MOST_ROUND_DEPTH && (1_usize << (depth + 1)) - 1 <= threads {
        depth += 1;
    }
    depth
}

/// [`certified_scale`], its rounds looking `depth` steps ahead (the same result for any).
fn certified_scale_on(
    kernel: &Kernel,
    faces: &[Face],
    edges: &[Edge],
    setbacks: &[f64],
    most: Option<&[f64]>,
    depth: usize,
) -> core::result::Result<CertifiedScale, Refusal> {
    let mut work = FillStats::default();
    let mut size = 0.0;
    for &x in setbacks {
        size = smax(size, x.abs());
    }
    if most.is_some_and(|m| m.len() != setbacks.len()) {
        return Err(Refusal::invalid(
            "SmBlendSetback: one most setback per edge",
        ));
    }
    let ctx = Model {
        kernel,
        faces,
        edges,
        setbacks,
        most,
        size,
    };
    // The search's attempts in rounds of `depth` steps: every index the next steps could ask,
    // whatever the verdicts, side by side, then the path the verdicts take (solidcore#3574).
    // An attempt reads only its index, so the path's attempts are the same on any number of
    // threads, and only theirs are counted.
    let mut search = Search::First;
    let mut attempts = 0;
    while search.index().is_some() {
        let (path, next) = ctx.round(search, depth)?;
        for attempt in &path {
            attempts += 1;
            work.add(&attempt.work);
        }
        search = next;
    }
    let (scale, reason) = match search {
        Search::Done(1000) => (1.0, None),
        Search::Done(0) => (
            0.0,
            Some(
                "SmBlendSetback: no G1 fill is certified convex at the corner's setbacks up to twice them",
            ),
        ),
        Search::Done(hi) => (f64::from(hi) / 1000.0, None),
        _ => return Err(scale_search_ended()),
    };
    Ok(CertifiedScale {
        scale,
        solves: work.solves,
        attempts,
        qp_rows_built: work.qp_rows_built,
        qp_peak_rows_held: work.qp_peak_rows_held,
        qp_steps: work.qp_steps,
        reason,
    })
}

/// Where [`certified_scale`]'s search stands: the grid index it asks next, or its answer.
/// From the setbacks themselves (1000) it returns 1 if they certify; else from twice them
/// (2000) 0 if that fails; else it bisects as [`bisect_thousandths`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Search {
    /// At the setbacks themselves.
    First,
    /// At twice them, the setbacks having failed.
    Second,
    /// Between `lo`, which fails, and `hi`, which certifies.
    Bisect { lo: i32, hi: i32 },
    /// The answer's index: 1000, 0 (none up to twice), or the bisection's `hi`.
    Done(i32),
}

impl Search {
    /// The index asked next; `None` once done.
    fn index(self) -> Option<i32> {
        match self {
            Search::First => Some(1000),
            Search::Second => Some(2000),
            Search::Bisect { lo, hi } => Some((lo + hi) / 2),
            Search::Done(_) => None,
        }
    }

    /// The search after the index asked gave `certified`.
    fn next(self, certified: bool) -> Search {
        let (lo, hi) = match (self, certified) {
            (Search::First, true) => return Search::Done(1000),
            (Search::First, false) => return Search::Second,
            (Search::Second, false) => return Search::Done(0),
            (Search::Second, true) => (1000, 2000),
            (Search::Bisect { lo, hi }, true) => (lo, (lo + hi) / 2),
            (Search::Bisect { lo, hi }, false) => ((lo + hi) / 2, hi),
            (Search::Done(i), _) => return Search::Done(i),
        };
        if hi - lo > 1 {
            Search::Bisect { lo, hi }
        } else {
            Search::Done(hi)
        }
    }
}

/// One fill of the search: its verdict and its work.
struct Attempt {
    certified: bool,
    work: FillStats,
}

impl FillStats {
    /// Adds an attempt's work to the search's.
    fn add(&mut self, other: &FillStats) {
        self.solves = self.solves.saturating_add(other.solves);
        self.qp_rows_built = self.qp_rows_built.saturating_add(other.qp_rows_built);
        self.qp_peak_rows_held = self.qp_peak_rows_held.max(other.qp_peak_rows_held);
        self.qp_steps = self.qp_steps.saturating_add(other.qp_steps);
    }
}

/// The most steps a round of the search looks ahead: 15 attempts side by side.
const MOST_ROUND_DEPTH: usize = 4;

impl Model<'_> {
    /// The fill at index `i` of the grid.
    fn attempt(&self, i: i32) -> core::result::Result<Attempt, Refusal> {
        let mut work = FillStats::default();
        let certified = self.run(f64::from(i) / 1000.0, None, &mut work)?;
        Ok(Attempt { certified, work })
    }

    /// A round of the search from `search`: up to `depth` steps of it, and where it stands
    /// after them. With `depth` above 1 (never on wasm), every index the steps could ask is
    /// tried side by side first, each on its own thread with its own kernel
    /// ([`Kernel::metadata_view`]) but the first, and the verdicts pick the path; the rest are
    /// dropped. Each attempt reads only its index, so the path is the same as one step at a
    /// time.
    fn round(
        &self,
        search: Search,
        depth: usize,
    ) -> core::result::Result<(Vec<Attempt>, Search), Refusal> {
        // the steps' tree, breadth first: node k's verdicts lead to 2k + 1 (fails) and
        // 2k + 2 (certifies)
        let nodes = (1_usize << depth.max(1)) - 1;
        let mut tree: Vec<Search> = Vec::new();
        tree.push(search);
        while tree.len() < nodes {
            let parent = *tree
                .get((tree.len() - 1) / 2)
                .ok_or_else(scale_search_ended)?;
            tree.push(parent.next(tree.len() % 2 == 0));
        }
        let mut done: Vec<Option<core::result::Result<Attempt, Refusal>>> =
            (0..nodes).map(|_| None).collect();
        if nodes > 1 {
            self.try_beside(&tree, &mut done);
        }
        // the path, its attempts made here where no worker made them
        let mut path = Vec::new();
        let mut k = 0;
        let mut at = search;
        while let (Some(i), Some(slot)) = (at.index(), done.get_mut(k)) {
            let attempt = match slot.take() {
                Some(made) => made?,
                None => self.attempt(i)?,
            };
            at = at.next(attempt.certified);
            k = 2 * k + 1 + usize::from(attempt.certified);
            path.push(attempt);
        }
        Ok((path, at))
    }

    /// The attempts of `tree` (but its first, made on the path) on worker threads, into
    /// `done`; a worker that did not start or finish leaves its slot empty.
    fn try_beside(
        &self,
        tree: &[Search],
        done: &mut [Option<core::result::Result<Attempt, Refusal>>],
    ) {
        let (faces, edges, setbacks, most, size) =
            (self.faces, self.edges, self.setbacks, self.most, self.size);
        let rest = tree.get(1..).unwrap_or(&[]);
        let slots: Vec<Mutex<Option<core::result::Result<Attempt, Refusal>>>> =
            rest.iter().map(|_| Mutex::new(None)).collect();
        let kernels: Vec<Mutex<Option<Kernel>>> = rest
            .iter()
            .map(|_| Mutex::new(Some(self.kernel.metadata_view(&self.kernel.context))))
            .collect();
        // Each node's verdict as it comes in, and its stop flag: a node whose ancestors'
        // verdicts turn the path away from it is told to stop (`with_attempt_stop`). Its
        // answer, if any, is never read: the path reads only the nodes the verdicts lead to,
        // and those are never stopped.
        let verdicts: Vec<Mutex<Option<bool>>> = tree.iter().map(|_| Mutex::new(None)).collect();
        let stops: Vec<Arc<AtomicBool>> = tree
            .iter()
            .map(|_| Arc::new(AtomicBool::new(false)))
            .collect();
        let off_path = |node: usize| -> bool {
            let mut c = node;
            while c > 0 {
                let p = (c - 1) / 2;
                let certifies_child = c == 2 * p + 2;
                let verdict = verdicts
                    .get(p)
                    .and_then(|v| *v.lock().unwrap_or_else(PoisonError::into_inner));
                if verdict.is_some_and(|v| v != certifies_child) {
                    return true;
                }
                c = p;
            }
            false
        };
        let settle = |node: usize, answer: &core::result::Result<Attempt, Refusal>| {
            let Ok(attempt) = answer else { return };
            if let Some(v) = verdicts.get(node) {
                *v.lock().unwrap_or_else(PoisonError::into_inner) = Some(attempt.certified);
            }
            for (j, stop) in stops.iter().enumerate().skip(1) {
                if off_path(j) {
                    stop.store(true, AtomicOrdering::Relaxed);
                }
            }
        };
        // (each attempt but the first a copy of solidcore_par: a thread of its own where there
        // are threads, the browser's worker pool included)
        let one = |copy: usize| {
            let Some(i) = rest.get(copy).copied().and_then(Search::index) else {
                return;
            };
            let Some(stop) = stops.get(copy + 1) else {
                return;
            };
            if stop.load(AtomicOrdering::Relaxed) {
                return;
            }
            let Some(kernel) = kernels
                .get(copy)
                .and_then(|k| k.lock().unwrap_or_else(PoisonError::into_inner).take())
            else {
                return;
            };
            let model = Model {
                kernel: &kernel,
                faces,
                edges,
                setbacks,
                most,
                size,
            };
            let answer = with_attempt_stop(Arc::clone(stop), || model.attempt(i));
            settle(copy + 1, &answer);
            if let Some(slot) = slots.get(copy) {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
            }
        };
        // the first on this thread meanwhile
        let (first, _) = solidcore_par::run_beside("solidcore-setback", rest.len(), &one, || {
            tree.first().and_then(|s| s.index()).map(|i| {
                let answer = self.attempt(i);
                settle(0, &answer);
                answer
            })
        });
        if let (Some(first), Some(slot)) = (first, done.first_mut()) {
            *slot = Some(first);
        }
        // every copy finished here (a panic in one stays its own: its slot left empty)
        for (slot, made) in done.iter_mut().skip(1).zip(slots) {
            *slot = made.into_inner().unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The search left in a state it cannot be in.
fn scale_search_ended() -> Refusal {
    Refusal::invalid("SmBlendSetback: the scale search did not end")
}

/// The bisection of [`certified_scale`]'s search on the grid of thousandths, shared by the
/// curved Setback's growth (`grow_curved`, solidcore#2343): from `lo`, an index known to
/// fail, and `hi`, one known to certify, the integer bracket is halved (`certified` asked at
/// each midpoint) until its ends are adjacent. Returns `hi`: the smallest certifying index on
/// the grid whose neighbour below fails; monotonicity checked, not proved. From 1000 and
/// 2000 it asks at most 10 times.
pub fn bisect_thousandths<E>(
    mut lo: i32,
    mut hi: i32,
    mut certified: impl FnMut(i32) -> core::result::Result<bool, E>,
) -> core::result::Result<i32, E> {
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if certified(mid)? {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Ok(hi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::blend_setback::fill_hole_counted;
    use crate::math::Vec3;

    fn corner(radii: [f64; 3], frame: usize, concave: bool) -> (Vec<Face>, Vec<Edge>) {
        let unit = |i: usize| {
            let mut xyz = [0.0; 3];
            xyz[(i + frame) % 3] = 1.0;
            Vec3::new(xyz[0], xyz[1], xyz[2])
        };
        let faces = (0..3)
            .map(|i| Face {
                point: Point3::default(),
                normal: unit(i) * if concave { 1.0 } else { -1.0 },
                ..Face::default()
            })
            .collect();
        let edges = (0..3)
            .map(|i| Edge {
                away: unit(i),
                radius: radii[i],
                faces: [(i + 1) % 3, (i + 2) % 3],
            })
            .collect();
        (faces, edges)
    }

    /// The search's rounds looking ahead on threads give what one step at a time gives:
    /// every field, the work counts too (solidcore#3574), on corners that certify at once,
    /// bisect, and certify nowhere.
    #[test]
    fn a_search_on_threads_is_the_search_on_one() {
        let kernel = Kernel::default();
        for (radii, setbacks, most) in [
            ([2.0, 3.0, 4.0], [4.5, 4.75, 6.0], None),
            ([2.0, 3.0, 4.0], [4.5, 4.75, 4.5], Some([20.0, 20.0, 4.5])),
            ([2.0, 3.0, 4.0], [4.25; 3], None),
            ([5.0; 3], [8.0; 3], None),
            ([2.0, 3.0, 4.0], [4.5, 4.75, 6.0], Some([4.5, 4.75, 6.0])),
        ] {
            let (faces, edges) = corner(radii, 0, false);
            let most = most.as_ref().map(<[_; 3]>::as_slice);
            let one = certified_scale_on(&kernel, &faces, &edges, &setbacks, most, 1).unwrap();
            for depth in 2..=MOST_ROUND_DEPTH {
                let ahead =
                    certified_scale_on(&kernel, &faces, &edges, &setbacks, most, depth).unwrap();
                assert_eq!(one, ahead, "{radii:?} {setbacks:?} depth {depth}");
                assert_eq!(one.scale.to_bits(), ahead.scale.to_bits());
            }
        }
    }

    /// An attempt told to stop (`with_attempt_stop`, as the look-ahead tells a node its
    /// ancestors' verdicts turned the path away from) gives up with `Cancelled`, at a scale
    /// that certifies and at one that fails; with its flag clear it is the attempt made
    /// without one: the same verdict and the same work.
    #[test]
    fn an_attempt_told_to_stop_gives_up_and_one_left_alone_is_unchanged() {
        let kernel = Kernel::default();
        let (faces, edges) = corner([2.0, 3.0, 4.0], 0, false);
        let setbacks = [4.5, 4.75, 6.0];
        let model = Model {
            kernel: &kernel,
            faces: &faces,
            edges: &edges,
            setbacks: &setbacks,
            most: None,
            size: 6.0,
        };
        for i in [1000, 1056] {
            let plain = model.attempt(i).unwrap();
            let left =
                with_attempt_stop(Arc::new(AtomicBool::new(false)), || model.attempt(i)).unwrap();
            assert_eq!(plain.certified, left.certified, "{i}");
            assert_eq!(plain.work, left.work, "{i}");
            let stopped = with_attempt_stop(Arc::new(AtomicBool::new(true)), || model.attempt(i));
            assert!(
                matches!(&stopped, Err(r) if matches!(r.error, crate::error::SolidError::Cancelled { .. })),
                "{i}: {:?}",
                stopped.map(|a| a.certified)
            );
            // the flag is this thread's only while the attempt runs
            assert_eq!(model.attempt(i).unwrap().certified, plain.certified);
        }
    }

    /// A stopped attempt that panics leaves no flag behind: the thread's next fill runs whole.
    #[test]
    fn a_panic_out_of_a_stopped_attempt_leaves_no_flag() {
        let stopped = std::panic::catch_unwind(|| {
            with_attempt_stop(Arc::new(AtomicBool::new(true)), || {
                assert!(super::super::attempt_stopped());
                panic!("an attempt that panics");
            });
        });
        assert!(stopped.is_err());
        assert!(!super::super::attempt_stopped());
        // nested: the outer flag is back after the inner one panics
        with_attempt_stop(Arc::new(AtomicBool::new(true)), || {
            let inner = std::panic::catch_unwind(|| {
                with_attempt_stop(Arc::new(AtomicBool::new(false)), || panic!("inner"));
            });
            assert!(inner.is_err());
            assert!(super::super::attempt_stopped());
        });
        assert!(!super::super::attempt_stopped());
    }

    /// A fill whose degrees below 9 run beside 9 (`Probe::lower_beside`) is the fill with its
    /// degrees one at a time: the same fill or refusal, built or certify only, on corners
    /// whose fills certify at 9, below 9 only, or nowhere. One at a time, the cheap degrees go
    /// first (`CHEAP_DEGREE`): where one of them certifies, 9 is not solved, so a built fill
    /// is the same with no more programmes solved.
    #[test]
    fn lower_degrees_beside_nine_are_the_degrees_one_at_a_time() {
        let kernel = Kernel::default();
        // fills a cheap degree certified, 9 not solved
        let mut cheaper = 0;
        for (radii, setbacks) in [
            ([2.0, 3.0, 4.0], [4.5, 4.75, 6.0]),
            ([2.0, 3.0, 4.0], [4.25; 3]),
            ([5.0; 3], [8.0; 3]),
            ([5.0; 3], [5.5; 3]),
        ] {
            let (faces, edges) = corner(radii, 0, false);
            for k in [1.0, 1.03, 1.06, 1.11, 1.3, 2.0] {
                let ks: Vec<f64> = setbacks.iter().map(|s| s * k).collect();
                let surfaces = model_rounds(&faces, &edges, &ks).unwrap();
                let rounds: Vec<_> = surfaces.iter().map(ModelRound::round).collect();
                for certify_only in [false, true] {
                    let run = |lower_beside| {
                        let mut probe = Probe {
                            fill: true,
                            certify_only,
                            lower_beside,
                            ..Probe::default()
                        };
                        let mut stats = FillStats::default();
                        let made =
                            fill_hole_probe(&kernel, &faces, &rounds, 1e-9, &mut probe, &mut stats);
                        (format!("{made:?}"), stats)
                    };
                    let ((one, one_work), (beside, beside_work)) = (run(false), run(true));
                    let at = format!("{radii:?} {setbacks:?} at {k}, certify only {certify_only}");
                    assert_eq!(one, beside, "{at}");
                    assert_eq!(one_work.uncertified, beside_work.uncertified, "{at}");
                    // certify only, one at a time stops at the first cheap degree that certifies
                    // or goes on to 9 after the cheap ones: its work is not the 9-first order's
                    // either way, only its verdict is
                    if !certify_only {
                        assert!(one_work.solves <= beside_work.solves, "{at}");
                        if one_work.solves < beside_work.solves {
                            cheaper += 1;
                        }
                    }
                }
            }
        }
        assert!(
            cheaper > 0 || solidcore_par::threads() < 3,
            "no fill took a cheap degree"
        );
    }

    #[test]
    fn thousandth_scales_and_attempt_budget() {
        let kernel = Kernel::default();
        // The last column: the QPs the search solved with each attempt's degrees least first,
        // the order before degree 9 first (the same counts on Linux and Windows x86-64). The
        // search must now solve fewer.
        for (radii, setbacks, most, want, least_first) in [
            ([2.0, 3.0, 4.0], [4.5, 4.75, 6.0], None, 1.056, Some(35)),
            ([1.0, 1.5, 2.0], [2.25, 2.375, 3.0], None, 1.056, Some(35)),
            (
                [2.0, 3.0, 4.0],
                [4.5, 4.75, 4.5],
                Some([20.0, 20.0, 4.5]),
                1.046,
                Some(39),
            ),
            // Eight of its twelve attempts certify below degree 9, each solving degree 9 first,
            // one QP more: it solves fewer than least first's 34 only where degree 9 decides
            // at least three of its four failing attempts, so no bound.
            ([2.0, 3.0, 4.0], [4.25; 3], None, 1.110, None),
            // One certifying attempt, one QP more than least first's 2 (its budget further on).
            ([5.0; 3], [8.0; 3], None, 1.0, None),
            // Every edge held at its original setback: no scale can certify.
            (
                [2.0, 3.0, 4.0],
                [4.5, 4.75, 6.0],
                Some([4.5, 4.75, 6.0]),
                0.0,
                Some(10),
            ),
        ] {
            let (faces, edges) = corner(radii, 0, false);
            let result = certified_scale(
                &kernel,
                &faces,
                &edges,
                &setbacks,
                most.as_ref().map(<[_; 3]>::as_slice),
            )
            .unwrap();
            println!(
                "scale {} attempts {} solves {} rows {} held {} steps {}",
                result.scale,
                result.attempts,
                result.solves,
                result.qp_rows_built,
                result.qp_peak_rows_held,
                result.qp_steps
            );
            assert_eq!(result.scale, want);
            assert!(result.attempts <= 12);
            // Degree 9 first, as the corner's own fill: a failing attempt that degree 9 proves
            // unmet solves that one programme, where least first solved five. Which failing
            // attempts' degree 9 is not proven infeasible, and so still solve five, differs
            // between targets and machines, so the count is held below least first's, not
            // pinned. Every attempt solves degree 9 at least.
            if let Some(least_first) = least_first {
                assert!(result.solves < least_first, "QP count {}", result.solves);
            }
            assert!(result.solves >= result.attempts);
            assert!(result.qp_rows_built > 0);
            assert!(result.qp_peak_rows_held <= result.qp_rows_built);
            assert!(result.qp_steps >= result.solves);
            // Work budgets leave room for floating-point branch differences while
            // rejecting the former full matrices (up to 693,051 retained rows) and, on
            // aarch64, the degrees below 9 a failing attempt tried (the fork's 20b1c01 took
            // 120,513 steps in one degree-7 programme of the first corner). The QP bounds
            // above reject that order; a long programme below 9 in an attempt whose degree 9
            // is not proven infeasible is caught by the step budget only.
            assert!(result.qp_rows_built <= 12_000_000);
            assert!(result.qp_peak_rows_held <= 16_000);
            assert!(result.qp_steps <= 25_000);
            if want == 1.0 {
                // The r=5, setback=8 corner needs no scale search. Its dense
                // programme built 430,962 rows and retained 254,037 at peak. Its one
                // attempt solves degree 9 before the least degree that certifies: three
                // programmes, 22 steps on x86-64.
                assert!(result.solves <= 3);
                assert!(result.qp_rows_built <= 10_000);
                assert!(result.qp_peak_rows_held <= 2_000);
                assert!(result.qp_steps <= 32);
            }
            assert_eq!(
                result.attempts,
                if want == 1.0 {
                    1
                } else if want == 0.0 {
                    2
                } else {
                    12
                }
            );
            assert_eq!(result.reason.is_some(), want == 0.0);
        }
    }

    /// A search attempt fills its model as the corner's own fill does (`fill_hole_counted`,
    /// which tries its cheap degrees before 9): degree 9 first, then up from the least
    /// degree, and gives the same verdict; one that
    /// certifies stops at its first certified degree. An attempt whose degree 9 proves the
    /// sector conditions unmet stops there with that one programme, its verdict that of every
    /// degree by degree raising (from the least degree up, each failing attempt of the first
    /// corner solved five, and on aarch64 one of degree 7 took 120,513 steps).
    #[test]
    fn search_attempts_fill_as_the_corner_does() {
        let kernel = Kernel::default();
        let (faces, edges) = corner([2.0, 3.0, 4.0], 0, false);
        let setbacks = [4.5, 4.75, 6.0];
        let model = Model {
            kernel: &kernel,
            faces: &faces,
            edges: &edges,
            setbacks: &setbacks,
            most: None,
            size: setbacks.iter().copied().fold(0.0, f64::max),
        };
        // 1 fails (the search's first attempt), 1.056 is the least scale that certifies
        for (k, certifies) in [(1.0, false), (1.056, true)] {
            let mut search = FillStats::default();
            assert_eq!(model.run(k, None, &mut search).unwrap(), certifies);
            let ks = model.at(k).unwrap();
            let surfaces = model_rounds(&faces, &edges, &ks).unwrap();
            let rounds: Vec<_> = surfaces.iter().map(ModelRound::round).collect();
            let tol = 1.0e-9 * (1.0 + k * model.size);
            let mut own = FillStats::default();
            let fill = fill_hole_counted(&kernel, &faces, &rounds, 1, tol, true, &mut own);
            println!(
                "scale {k} search solves {} steps {} own solves {} steps {}",
                search.solves, search.qp_steps, own.solves, own.qp_steps
            );
            assert_eq!(fill.is_ok(), certifies, "scale {k}");
            if certifies {
                // the attempt asks only whether a degree certifies (`Probe::certify_only`):
                // it stops at the first that does, degree 9 where it is, and the corner's
                // own fill goes on to its least certified degree, so the attempt does the
                // same programmes up to there and none after
                assert!(search.solves <= own.solves, "scale {k}");
                assert!(search.qp_steps <= own.qp_steps, "scale {k}");
            } else {
                // the corner's own fill tries its cheap degrees (up to CHEAP_DEGREE) before
                // 9, whose proof then ends it as it ends the attempt: the attempt's
                // programme, and at most one more per cheap degree
                let cheap = super::super::graph::CHEAP_DEGREE - 2;
                assert!(own.solves >= search.solves, "scale {k}");
                assert!(own.solves <= search.solves + cheap, "scale {k}");
                assert!(own.qp_steps >= search.qp_steps, "scale {k}");
            }
            if !certifies {
                assert_eq!(search.solves, 1, "degree 9's proof ends the attempt");
            }
        }
    }

    /// Separate expensive run mode, as requested by the handoff. Seventeen descriptions
    /// cover axis permutations, concavity, scale changes and room-limited growth.
    /// The smallest certifying scale on the grid whose neighbour below fails;
    /// monotonicity checked, not proved.
    #[test]
    #[ignore = "explicit setback monotonicity gate: many full QP fills"]
    fn setback_monotone_grid() {
        let kernel = Kernel::default();
        let mut corners = 0;
        for frame in 0..3 {
            for (radii, setbacks, most, want, concave) in [
                ([2.0, 3.0, 4.0], [4.5, 4.75, 6.0], None, 1056, false),
                ([1.0, 1.5, 2.0], [2.25, 2.375, 3.0], None, 1056, true),
                (
                    [2.0, 3.0, 4.0],
                    [4.5, 4.75, 4.5],
                    Some([20.0, 20.0, 4.5]),
                    1046,
                    false,
                ),
                ([2.0, 3.0, 4.0], [4.25; 3], None, 1110, false),
                ([5.0; 3], [8.0; 3], None, 1000, false),
                ([3.0; 3], [4.5; 3], None, 1000, false),
            ] {
                // Two equal-radius permutations suffice, keeping seventeen corners.
                if frame == 2 && radii == [3.0; 3] {
                    continue;
                }
                let (faces, edges) = corner(radii, frame, concave);
                let most = most.as_ref().map(<[_; 3]>::as_slice);
                let result = certified_scale(&kernel, &faces, &edges, &setbacks, most).unwrap();
                assert_eq!(result.scale, f64::from(want) / 1000.0);
                let model = Model {
                    kernel: &kernel,
                    faces: &faces,
                    edges: &edges,
                    setbacks: &setbacks,
                    most,
                    size: setbacks.iter().copied().fold(0.0, f64::max),
                };
                let mut grid = vec![1000, want + 20, want + 100, 1500, 2000];
                grid.extend((want - 3..=want + 3).filter(|i| *i >= 1000));
                grid.sort_unstable();
                grid.dedup();
                for i in grid {
                    let mut solves = FillStats::default();
                    assert_eq!(
                        model.run(f64::from(i) / 1000.0, None, &mut solves).unwrap(),
                        i >= want,
                        "corner {corners} grid {i}"
                    );
                }
                corners += 1;
            }
        }
        assert_eq!(corners, 17);
    }
}
