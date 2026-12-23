//! Not upstream: the edge uses of a face's loops that a walk around a point
//! ([`contains_uv_point`](super::contains_uv_point)) could do something with, found from
//! boxes made once per face instead of asked of every edge use for every point.
//!
//! A walk already steps along only the edge uses near the point's axes
//! (`far_quadrant`) and drops the point only onto the edge curves whose box reaches it
//! (`curve_box_reaches`), but it asks both of every edge use of the loop. A face split by
//! `n` crossings holds loops of about `n` edge uses, and each split classifies the
//! crossings left on it, so a face cut to a detailed outline (an imported drawing, a
//! faceted relief) asked them about `n²` times per split. [`FaceWalkIndex`] holds the same
//! two boxes of every edge use of the face in two [`SpatialIndex`]es, and a point asks
//! them once for all loops.
//!
//! **What is left out is exactly what the walk passes over.** The walk passes over an
//! edge use when its edge curve's box does not reach the point and its trim's box lies in
//! the quadrant the walk is in. The UV entry of an edge use is the box of its trim *and
//! the next one's*: when that box lies strictly in one quadrant, both trims do, and in the
//! same one. So between two edge uses the index gives, every edge use left out lies in the
//! quadrant the walk was in when it passed the last one given, by induction along the
//! loop (whose last edge use's end the walk evaluates first, and whose last entry holds
//! the first trim too). A loop of which none is given has a winding count of 0 and no drop
//! that can succeed: it is outside. The allowances here are at least the walk's own for
//! every edge use, so the index can only give more than needed, and an edge use without a
//! box is always given (with its neighbours).
//!
//! **When there is an index.** Only for a face whose every edge use has its UV trim curve:
//! a walk makes the missing ones and edits their edges, which would outdate the boxes. The
//! index is the caller's, for a run of classifications between which the face's topology
//! and geometry stay as they are.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`FaceWalkIndex`] | none (own design) |

use super::{edge_of, edge_use_hull, WalkExclusion};
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::zone_reach_3d;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3};
use crate::topology::brep::validation::spatial::SpatialIndex;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as fp2;
use crate::topology::{Brep, EdgeuseId, FaceId, LoopId};

/// The allowance of the walk's box tests over the reach asked for: `1e-6` of the box's
/// size and of the coordinates (`far_quadrant`, `boxes_apart`), doubled here so that it is
/// the larger one after rounding.
const ROUNDING: f64 = 2e-6;

struct IndexedLoop {
    id: LoopId,
    edge_uses: Vec<EdgeuseId>,
    /// The entry of its first edge use; the others follow.
    first: usize,
}

/// The loops of a face (all, or the outer one alone) with the boxes of their edge uses.
pub(crate) struct FaceWalkIndex {
    face: FaceId,
    outer_only: bool,
    outer: Option<LoopId>,
    loops: Vec<IndexedLoop>,
    /// By entry: the box of the trims of an edge use and the next one of its loop.
    trims: SpatialIndex,
    /// The box of every entry of `trims`, for a query that spans one coordinate.
    trims_lo: Point2,
    trims_hi: Point2,
    /// By entry: the box of the edge's curve over its interval.
    curves: SpatialIndex,
    /// The largest size and coordinate in either index, added.
    size: f64,
    /// The largest edge tolerance.
    tolerance: f64,
}

/// One loop of a [`FaceWalkIndex`] around one point: its edge uses, and the positions in
/// them of those the walk has to look at, in order.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NearWalk<'a> {
    pub(super) edge_uses: &'a [EdgeuseId],
    pub(super) near: &'a [usize],
}

impl<'a> NearWalk<'a> {
    /// A loop of [`FaceWalkIndex::near`].
    pub(crate) fn new(edge_uses: &'a [EdgeuseId], near: &'a [usize]) -> Self {
        Self { edge_uses, near }
    }
}

fn join(a: (Point2, Point2), b: (Point2, Point2)) -> (Point2, Point2) {
    (
        Point2::new(a.0.x.min(b.0.x), a.0.y.min(b.0.y)),
        Point2::new(a.1.x.max(b.1.x), a.1.y.max(b.1.y)),
    )
}

impl FaceWalkIndex {
    /// The index of the loops of face `f`, or of its outer loop alone (`outer_only`: a
    /// classification with `tgt_loops_only` and no loops named); `None` where a walk could
    /// edit the B-rep (a missing trim) or fail before it reaches an edge use (a loop
    /// without its uses, an edge without a curve): every loop is then walked as it is.
    pub(crate) fn new(k: &Kernel, b: &Brep, f: FaceId, outer_only: bool) -> Option<Self> {
        let outer = fp2::outer_loops(b, f).ok()?.first().copied();
        let mut loops = Vec::new();
        let mut trims = Vec::new();
        let mut curves = Vec::new();
        let (mut size, mut tolerance) = (0.0_f64, 0.0_f64);
        let mut whole: Option<(Point2, Point2)> = None;
        for id in fp2::loops(b, f, outer_only, None).ok()? {
            let lu = b.loop_(id).ok()?.loopuse?;
            let owner = b.faceuse(b.loopuse(lu).ok()?.faceuse?).ok()?.face?;
            if owner != f {
                return None;
            }
            let edge_uses = eu1::loopuse_edgeuses(b, lu).ok()?;
            let first = trims.len();
            let mut hulls = Vec::with_capacity(edge_uses.len());
            for &eu in &edge_uses {
                eu1::uv_trim_curve(b, eu).ok()?.0?;
                let edge = b.edge(edge_of(b, eu).ok()?).ok()?;
                let curve = edge.curve.as_ref()?;
                hulls.push(edge_use_hull(k, b, eu));
                let reach = edge.tolerance;
                let bbox = curve
                    .interval_hull_box(k, &edge.interval)
                    .filter(|_| reach.is_finite() && reach >= 0.0)
                    .map(|(lo, hi)| Extent3d::from_points(lo, hi));
                if let Some(bbox) = &bbox {
                    tolerance = tolerance.max(reach);
                    for axis in 0..3 {
                        let (lo, hi) = (bbox.min_at(axis), bbox.max_at(axis));
                        size = size.max((hi - lo) + lo.abs().max(hi.abs()));
                    }
                }
                curves.push(bbox);
            }
            for (i, hull) in hulls.iter().enumerate() {
                let next = hulls.get(i + 1).or_else(|| hulls.first());
                let both = hull.zip(next.copied().flatten()).map(|(a, b)| join(a, b));
                trims.push(both.map(|(lo, hi)| {
                    size = size
                        .max((hi.x - lo.x) + lo.x.abs().max(hi.x.abs()))
                        .max((hi.y - lo.y) + lo.y.abs().max(hi.y.abs()));
                    whole = Some(whole.map_or((lo, hi), |w| join(w, (lo, hi))));
                    Extent3d::from_points(
                        Point3::new(lo.x, lo.y, 0.0),
                        Point3::new(hi.x, hi.y, 0.0),
                    )
                }));
            }
            loops.push(IndexedLoop {
                id,
                edge_uses,
                first,
            });
        }
        let (trims_lo, trims_hi) = whole.unwrap_or((Point2::new(0.0, 0.0), Point2::new(0.0, 0.0)));
        size.is_finite().then(|| Self {
            face: f,
            outer_only,
            outer,
            loops,
            trims: SpatialIndex::new(trims),
            trims_lo,
            trims_hi,
            curves: SpatialIndex::new(curves),
            size,
            tolerance,
        })
    }

    /// Whether a classification of face `f` by its loops (all, or the outer one alone) can
    /// take them from this index.
    pub(crate) fn holds(&self, f: FaceId, outer_only: bool) -> bool {
        self.face == f && self.outer_only == outer_only
    }

    /// The face's outer loop.
    pub(crate) fn outer(&self) -> Option<LoopId> {
        self.outer
    }

    /// The loops in the face's order, each with the positions of the edge uses a walk
    /// around the point of `at` has to look at; a loop without any is outside. The edge
    /// uses looked at are counted ([`crate::kernel::WorkCounters::loop_walk_candidates`]
    /// by the walk).
    pub(crate) fn near(&self, at: &WalkExclusion) -> Vec<(LoopId, &[EdgeuseId], Vec<usize>)> {
        let (uv, point) = (at.uv, at.point);
        let rounding = |coordinate: f64| ROUNDING * (1.0 + self.size + coordinate.abs());
        // the trims that meet an axis through the point, with the next one of the loop
        let mut entries = Vec::new();
        let (mu, mv) = (at.tol_uv + rounding(uv.x), at.tol_uv + rounding(uv.y));
        let (lo, hi) = (self.trims_lo, self.trims_hi);
        for (lo, hi) in [
            ([uv.x - mu, lo.y], [uv.x + mu, hi.y]),
            ([lo.x, uv.y - mv], [hi.x, uv.y + mv]),
        ] {
            let band = Extent3d::from_points(
                Point3::new(lo[0], lo[1], 0.0),
                Point3::new(hi[0], hi[1], 0.0),
            );
            entries.extend(self.trims.boxes_in_box(&band, 0.0));
        }
        // each with the one after it, whose trim is in the same box
        let mut near: Vec<usize> = entries.iter().map(|&i| self.after(i)).collect();
        near.append(&mut entries);
        // the edge curves the point may be on
        let coordinate = point.max_dimension();
        let reach = zone_reach_3d(self.tolerance, coordinate) + rounding(coordinate);
        near.extend(self.curves.near_point(point, reach));
        near.sort_unstable();
        near.dedup();
        let mut rest = near.as_slice();
        self.loops
            .iter()
            .map(|l| {
                let end = l.first + l.edge_uses.len();
                let (own, others) = rest.split_at(rest.partition_point(|&i| i < end));
                rest = others;
                let positions = own.iter().map(|&i| i - l.first).collect();
                (l.id, l.edge_uses.as_slice(), positions)
            })
            .collect()
    }

    /// The entry of the edge use after entry `i`'s in its loop.
    fn after(&self, i: usize) -> usize {
        let at = self.loops.partition_point(|l| l.first <= i);
        let Some(l) = at.checked_sub(1).and_then(|at| self.loops.get(at)) else {
            return i;
        };
        if i + 1 < l.first + l.edge_uses.len() {
            i + 1
        } else {
            l.first
        }
    }
}
