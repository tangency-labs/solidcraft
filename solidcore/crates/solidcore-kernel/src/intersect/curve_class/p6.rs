//! Interval insertion, homogenization and endpoint repair for curve classifications.
//!
//! Upstream: `source/SMLib/src/SmCurveClass.cpp`, `source/SMLib/inc/SmCurveClass.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`CurveClassification::homogenize`], [`CurveClassification::homogenize_mut`] | `SmCurveClassification::Homogenize` |
//! | [`CurveClassification::insert_curve_interval`], [`CurveClassification::insert_curve_interval_mut`] | `SmCurveClassification::InsertCurveInterval` |
//! | [`CurveClassification::fix_end_point_class`] | `SmCurveClassification::FixEndPointClass` |
//! | [`CurveClassification::merge_interval`], [`CurveClassification::merge_interval_mut`] | `SmCurveClassification::MergeInterval` |
//! | [`MergeIntervalBrep`], [`MergeContext`] | the non-const `SmVertex`, `SmEdge`, `SmFace`, `SmRegion` and `SmBrep` objects behind the classification's pointers |
//!
//! Deviations: handles and caller-provided geometry replace pointers, as in p1/p3.
//! Status/out-parameters become Results. The optional classify-curve parameter passed
//! to `ComputePointParameters` is explicitly unused upstream and is omitted here.
//! Undefined indices return an error. Debug-only
//! diagnostics are omitted. Insertion restarts after a squeeze in a loop, in upstream
//! order, bounded by the initial interval count plus three (every restart removes one,
//! or splits an interval at one of the input's two ends). Not upstream (WR-647): an
//! E-E-E or F-F-F input that ends inside an interval it spans splits that interval at
//! its end before it is combined, so it labels only its own extent. Not upstream:
//! `FixEndPointClass` leaves a fillet end at its solved surface/surface/surface point on
//! the edge when that point lies outside the own zone of both of the edge's vertices.
//! Homogenization's final squeezes must reduce the count. Nonempty boundary lookups
//! await p2, as does interval splicing/squeezing.
//!
//! **`MergeInterval` edits the B-rep.** [`CurveClassification::merge_interval_mut`]
//! makes the edits (`MergePointClass`, `GlueVertices`, `MakeWireEdge`,
//! `FindVertexSector`, `MakeEdgeInFaceWithVU`, the edge and vertex tolerances) on the
//! arena a [`MergeIntervalBrep`] hands out for each topology handle, through the ported
//! `topology` functions. [`CurveClassification::merge_interval`] runs the same code over
//! a read-only adapter, which defers at the first edit (`SmBrep mutable owning
//! context`, unit `topology.brep_p1`, as part 5's read-only entry points do). The
//! vertex uses of the face branch stay arena ids of the face's B-rep (upstream's
//! `SmVertexuse*` locals). A classification object upstream casts to a face, edge or
//! vertex that is missing or of another kind, a face without surface or B-rep, and an
//! edge without vertices are dereferenced upstream: errors here. `FindVertexSector`
//! of a vertex of another B-rep finds no sector, as upstream (the vertex has no use on
//! the face). `GlueVertices` gets no notification environment (as the B-rep
//! entry point `topology::brep::p5::glue_vertices`). `SetExact` is the no-op of the
//! reference build (no `SM_TOLERANT_WATCH`). The reference build is `SM_USE_OLDTOL`, so
//! the coincident-edge branch raises the edge's tolerance to the source tolerance and
//! refreshes the edge's first vertex, as upstream's `SM_OLDTOL_LINE` code.
//!
//! **`Combine` moves a vertex.** A surf/surf/surf point `Combine` propagates to a vertex
//! classification moves that vertex (`SmVertex::SetPoint`, which notifies
//! `ChangeGeometry` and sets the point; no tolerance or cache side effect).
//! [`CurveClassification::insert_curve_interval_mut`] (and part 3's
//! `insert_point_class_mut`) make the move on the arena a [`MergeIntervalBrep`] hands
//! out for the vertex, at the moment upstream makes it; the read-only entry points defer
//! there (`Unported(topology.vertex)`).

use super::p1::{
    compute_face_point_class, compute_face_point_class_in, missing_defect, src_zone_tol_3d_of,
    MutableParams, PointParams, ReadOnlyParams, EDGE_NO_VERTEX, EVAL_1ST, PC_NO_OBJECT,
};
use super::p3::{
    are_coincident_maybe, classify_crv_loc_by_index, connect_intervals, point_class_loc_by_index,
    Coincident,
};
use super::p5::ClassGeometryMut;
use super::{
    curve_is_degenerate, fix_problems_by_squeezing, squeeze_out_smallest_interval,
    CurveClassification, CurveInterval, IntervalPosition,
};
use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::p2::{Curve, CurveKind};
use crate::error::boolean::BooleanFailure;
use crate::error::intersect::IntersectFailure;
use crate::error::{ignore_status, ignored, EntityRef, Failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::object::ObjectRef;
use crate::geom::tol::{gap_past_bound, xsect_tol_3d_from_zones, zone_tol3d, ScaledZero};
use crate::intersect::point_class::{
    object_zone_tol_3d, BrepMergeWithIdentity, ClassGeometry, ClassObject, ClassObjectKind,
    MergeOutputs, PointClassType as Pc, PointClassification, Precedence,
};
use crate::kernel::Kernel;
use crate::math::{Point3, BIG_DOUBLE};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p9::EdgeInFaceInput;
use crate::topology::face::p4::FindVertexSectorArgs;
use crate::topology::{
    edge, edge as topo_edge, vertex as topo_vertex, Brep, EdgeId, VertexId, VertexuseId,
};

/// Topology created by [`CurveClassification::merge_interval`].
/// These replace the three optional output arrays, which upstream clears on entry.
#[derive(Debug, Clone, PartialEq)]
pub struct MergeIntervalOutput<O> {
    /// Faces created by splitting an existing face.
    pub new_faces: Vec<O>,
    /// Edges created or reused by splitting or merging.
    pub new_edges: Vec<O>,
    /// Vertices created by merging the interval's boundaries.
    pub new_vertices: Vec<O>,
}

impl<O> Default for MergeIntervalOutput<O> {
    fn default() -> Self {
        Self {
            new_faces: Vec::new(),
            new_edges: Vec::new(),
            new_vertices: Vec::new(),
        }
    }
}

const OP: &str = "intersect::curve_class::p6";

/// `target = target.Combine(other)` through adapter `a` (which makes or defers the
/// vertex move of the propagated surf/surf/surf point).
fn combine_in<O: ClassObject>(
    a: &mut impl Imprint<O>,
    target: &mut PointClassification<O>,
    other: &PointClassification<O>,
) -> Result<()> {
    if a.combine(target, other)? == Precedence::Other {
        *target = *other;
    }
    Ok(())
}

enum RailEnds {
    Ordinary,
    Separate,
    Shared(Point3),
}

/// Refuse only a proved violation of invariant 7. An undecided enclosure is not
/// evidence that an edge is covered. Equality covers the edge too: its length
/// must be strictly greater than its tolerance.
fn refuse_covered_edge(k: &Kernel, curve: &Curve, interval: &Extent1d, tol: f64) -> Result<()> {
    if !tol.is_finite() || tol < 0.0 {
        return Err(SolidError::invalid_input(
            OP,
            "edge tolerance is not finite and nonnegative",
        ));
    }
    if curve.proved_length_at_most(k, interval, tol, crate::curve::length_bound::MAX_PIECES)?
        == Some(true)
    {
        return Err(SolidError::boolean(
            OP,
            BooleanFailure::EdgeMergeOverreaches {
                needed: tol,
                limit: tol,
            },
        ));
    }
    Ok(())
}

/// The refusal a measured merge gap earns: a construction's tolerances come from its two
/// inputs' certificates, so a gap past their sum, or one with no certificate (a NaN),
/// refutes one of them (validity §8); imported data and a read-only adapter keep upstream's
/// growth. Equality is within the bound.
fn gap_past_merge_bound(bounds_growth: bool, gap: f64, bound: f64) -> Option<BooleanFailure> {
    (bounds_growth && gap_past_bound(gap, bound)).then_some(BooleanFailure::EdgeMergeOverreaches {
        needed: gap,
        limit: bound,
    })
}

/// Whether topology handle `edge` is a seam of its surface (`SmEdge::IsSeam`,
/// [`crate::topology::vertex::is_seam_edge`]). A seam edge stands for the surface's own
/// parameter seam, not for an intersection S1 ∩ S2, so a curve the merge runs along it is
/// not a second representation of the edge's exact curve: their distance is the merge's
/// own identification of the two, not a gap between two certificates (validity §8). An
/// adapter that cannot resolve topology keeps the bounded rule.
fn edge_is_seam<O: ClassObject>(geometry: &impl ClassGeometry<O>, edge: O) -> bool {
    let Some((b, EntityRef::Edge(e))) = geometry.topology_entity(edge) else {
        return false;
    };
    crate::topology::vertex::is_seam_edge(b, e).unwrap_or(false)
}

/// Peer supplied through legacy handle metadata or an explicitly linked local pair.
#[derive(Clone, Copy)]
pub(super) enum FilletPeer<'a, O> {
    Metadata(Option<&'a CurveClassification<O>>),
    Linked(&'a CurveClassification<O>),
}

impl<O: ClassObject> CurveClassification<O> {
    /// Inserts each distinct boundary into the paired classification (`Homogenize`).
    /// Near boundaries retain upstream's sliding/squeezing heuristics.
    ///
    /// # Errors
    /// Propagates classification/geometry failures and unported p2/p4/p7 calls.
    pub fn homogenize(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        other: &mut Self,
    ) -> Result<()> {
        self.homogenize_in(k, &mut ReadOnlyParams(geometry), other)
    }

    /// [`CurveClassification::homogenize`] over topology the boundary point drops may
    /// change: a drop onto a face makes the face's trimmed surface cache on the B-rep
    /// [`ClassGeometryMut::topology_entity_mut`] resolves it to and keeps it, as
    /// upstream (see [`PointClassification::compute_point_parameters_mut`]).
    ///
    /// # Errors
    /// Those of [`CurveClassification::homogenize`].
    pub fn homogenize_mut(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ClassGeometryMut<O>,
        other: &mut Self,
    ) -> Result<()> {
        self.homogenize_in(k, &mut MutableParams(geometry), other)
    }

    /// `Homogenize` over either kind of access.
    pub(super) fn homogenize_in(
        &mut self,
        k: &Kernel,
        access: &mut impl PointParams<O>,
        other: &mut Self,
    ) -> Result<()> {
        homogenize_boundaries(k, access, self, other)?;
        homogenize_boundaries(k, access, other, self)?;
        fix_problems_by_squeezing(k, access.geometry(), self, other)?;
        fix_problems_by_squeezing(k, access.geometry(), other, self)?;
        while self.size() > other.size() {
            squeeze_one(self)?;
        }
        while other.size() > self.size() {
            squeeze_one(other)?;
        }
        Ok(())
    }

    /// Integrates a homogeneous interval, combining classifications in upstream order.
    ///
    /// # Errors
    /// Propagates tolerance, geometry and unported p2/p7 failures. Invalid indices and
    /// a restart without progress return an error instead of recursing indefinitely.
    /// A surf/surf/surf point propagated to a vertex classification defers
    /// (`SmVertex::SetPoint`; [`Self::insert_curve_interval_mut`] makes the move).
    pub fn insert_curve_interval(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        input: &CurveInterval<O>,
    ) -> Result<()> {
        self.insert_curve_interval_in(&mut ReadOnly { k, g: geometry }, input)
    }

    /// [`CurveClassification::insert_curve_interval`] moving the vertex of a vertex
    /// classification a combined surf/surf/surf point propagates to
    /// (`SmVertex::SetPoint`) in the B-rep a [`MergeIntervalBrep`] hands out.
    ///
    /// # Errors
    /// Those of [`CurveClassification::insert_curve_interval`], without the deferral of
    /// the move; [`SolidError::InvalidInput`] for a vertex the adapter cannot resolve
    /// mutably.
    pub fn insert_curve_interval_mut(
        &mut self,
        k: &mut Kernel,
        geometry: &mut impl MergeIntervalBrep<O>,
        input: &CurveInterval<O>,
    ) -> Result<()> {
        self.insert_curve_interval_in(&mut Mutable { k, g: geometry }, input)
    }

    /// `InsertCurveInterval` over either kind of adapter.
    fn insert_curve_interval_in(
        &mut self,
        a: &mut impl Imprint<O>,
        input: &CurveInterval<O>,
    ) -> Result<()> {
        // every restart removes one interval, or splits an interval the input ends inside
        // of, which happens at most once at each of the input's two ends. Starting from n
        // intervals, the two splits add at most two, and a removal (`connect_intervals`
        // joins two into one) needs at least two left, so there are at most n + 1
        // removals and two splits: n + 3 restarts, with no slack. A split that is refused
        // (`insert_point_class_in` false) still sets its flag; that end is then never
        // retried, which only leaves the part beyond it unlabelled (below).
        let allowed = self.size().saturating_add(3);
        let mut restarts = allowed;
        let mut split = [false; 2];
        loop {
            if !self.insert_curve_interval_step(a, input, &mut split)? {
                return Ok(());
            }
            restarts = match restarts.checked_sub(1) {
                Some(left) => left,
                None => {
                    return Err(SolidError::intersect(
                        OP,
                        IntersectFailure::RepairDidNotSettle { restarts: allowed },
                    ))
                }
            };
        }
    }

    /// Whether this classification's curve over `[lo, hi]` lies on the edge or face that
    /// `on` is classified to (not upstream, WR-647), as far as the curve's midpoint and its
    /// point at the far end `far` (`lo` or `hi`) show: each drops onto the edge's curve
    /// over the edge's interval (the face's surface) within the intersection tolerance of
    /// the two zones, as the coincident-edge branch of `MergeInterval` tests an interval's
    /// midpoint against its edge, and, for a face, also classifies inside the face's trims
    /// (`sm_ComputeFacePointClass`: Face, or an Edge or Vertex of its boundary).
    ///
    /// The test is sampled (two points), not a certificate. It is used only to narrow
    /// upstream's label, never to widen it: upstream labels the whole part with the input
    /// unconditionally, and a part this test finds off is split away instead. The default is
    /// the split, because the input (a range solution) claims only its own extent; the
    /// part beyond keeps upstream's label only when the samples agree with it. So any
    /// other class, an edge without a curve, an object the adapter does not resolve to
    /// topology (a stand-in adapter without B-reps), and a failed drop or classification
    /// are "not on" (the split), except a defect (`is_defect`, `InvalidInput`,
    /// `PortInvariant`) and an unported, cancelled or uncertified call, which propagate.
    /// Residual risk: a drop that fails on a part that does lie on the object splits it, as
    /// upstream never does, and a split there can still fail a later stage.
    fn part_lies_on(
        &self,
        a: &mut impl Imprint<O>,
        on: &PointClassification<O>,
        lo: f64,
        hi: f64,
        far: f64,
    ) -> Result<bool> {
        let r: Result<bool> = (|| {
            let part = Extent1d::from_min_max(lo, hi);
            for t in [part.evaluate(0.5), far] {
                if !self.point_lies_on(a, on, t)? {
                    return Ok(false);
                }
            }
            Ok(true)
        })();
        match r {
            Ok(on) => Ok(on),
            Err(e)
                if e.is_unported_or_cancelled()
                    || e.is_defect()
                    || matches!(
                        e,
                        SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. }
                    ) =>
            {
                Err(e)
            }
            Err(_) => Ok(false),
        }
    }

    /// One point of [`Self::part_lies_on`]: the curve's point at parameter `t`.
    fn point_lies_on(
        &self,
        a: &mut impl Imprint<O>,
        on: &PointClassification<O>,
        t: f64,
    ) -> Result<bool> {
        let (k, g) = (a.kernel(), a.geometry());
        if on.object().and_then(|o| g.topology_entity(o)).is_none() {
            return Ok(false);
        }
        let src_zone_tol_3d = src_zone_tol_3d_of(k, Some(self));
        let point = self.curve_geometry(g)?.evaluate_point(k, t)?;
        match on.point_class() {
            Pc::Edge => {
                let e = edge_object(on)?;
                let Some(curve) = super::p3::edge_curve(g, e)? else {
                    return Ok(false);
                };
                let xsect_tol_3d =
                    xsect_tol_3d_from_zones(k, src_zone_tol_3d, object_zone_tol_3d(k, g, Some(e))?);
                let drop = curve.drop_point(
                    k,
                    &super::p3::edge_interval(g, e)?,
                    point,
                    None,
                    xsect_tol_3d,
                    None,
                    SolverOperation::Normalize,
                )?;
                Ok(drop.success && drop.distance < xsect_tol_3d)
            }
            Pc::Face => {
                let f = face_object(on)?;
                let surface = face_surface(g, f)?;
                let xsect_tol_3d =
                    xsect_tol_3d_from_zones(k, object_zone_tol_3d(k, g, Some(f))?, src_zone_tol_3d);
                let opts = DropPointOptions {
                    guess_uv: None,
                    operation: SolverOperation::Minimize,
                    tgt_seam_side: None,
                    want_solutions: false,
                };
                let drop = surface.drop_point::<crate::surface::surface::p4::NoObject>(
                    k,
                    point,
                    &surface.natural_uv_domain_with_nurb(k)?,
                    &opts,
                )?;
                if !(drop.success && drop.gap < xsect_tol_3d) {
                    return Ok(false);
                }
                // inside the face's trims, not only on its surface
                let mut pc = PointClassification::new(src_zone_tol_3d);
                let r = a.compute_face_point_class(point, src_zone_tol_3d, f, &mut pc);
                Ok(face_point_classified(r)?
                    && matches!(pc.point_class(), Pc::Face | Pc::Edge | Pc::Vertex))
            }
            _ => Ok(false),
        }
    }

    // true means upstream's tail-recursive restart after removal of an interval, or (not
    // upstream) after splitting an interval an E-E-E or F-F-F input ends inside of;
    // `split` records the splits made at the input's start and end.
    fn insert_curve_interval_step(
        &mut self,
        a: &mut impl Imprint<O>,
        input: &CurveInterval<O>,
        split: &mut [bool; 2],
    ) -> Result<bool> {
        let tol = input.mid.obj_zone_tol_3d(a.kernel(), a.geometry())?;
        let fa = self.find_interval(a.kernel(), a.geometry(), input.min(), BIG_DOUBLE, tol)?;
        let fb = self.find_interval(a.kernel(), a.geometry(), input.max(), BIG_DOUBLE, tol)?;
        let (mut i, mut j, mut pa, mut pb) = (fa.index, fb.index, fa.position, fb.position);
        if pb == IntervalPosition::Start && j > i {
            pb = IntervalPosition::End;
            j -= 1;
        }
        if pa == IntervalPosition::End && i < j {
            pa = IntervalPosition::Start;
            i += 1;
        }
        if i != j {
            for index in [i, j] {
                let (coin, end) =
                    are_coincident_maybe(a.kernel(), a.geometry(), self, self, index, None)?;
                match coin {
                    // unsure only for an end classified to an edge whose object is not an
                    // edge (`are_coincident_maybe`): the classification's object (rule 9)
                    Coincident::Unsure => {
                        return Err(Failure::new(OP, IntersectFailure::NoClassObject)
                            .with_status(crate::error::SM_ERR)
                            .into_error())
                    }
                    Coincident::Yes => {
                        connect_intervals(self, index, end, false)?;
                        return Ok(true);
                    }
                    Coincident::No => {}
                }
            }
            if (input.start.point_class() == Pc::Face
                && input.mid.point_class() == Pc::Face
                && input.end.point_class() == Pc::Face)
                || (input.start.point_class() == Pc::Edge
                    && input.mid.point_class() == Pc::Edge
                    && input.end.point_class() == Pc::Edge)
            {
                // Not upstream (WR-647): upstream combines the input into the whole of
                // every interval from i to j, which is the input's extent only when the
                // input starts and ends on those intervals' boundaries (its [B53] and
                // big-cube cases). An input that ends inside interval j (or starts inside
                // interval i) would label the rest of that interval, where the curve may
                // have left the edge or face, as on it. Such an interval is split at the
                // input's end first (once per end), so the combined intervals are the
                // input's extent, unless the part beyond the end lies on the input's edge
                // or face at its midpoint and far end (`part_lies_on`): that part is then
                // labelled with the input, as upstream labels it. An end whose split is
                // refused (an interior classification there conflicts) was tested off, so
                // its interval gets the input only at its other end, if that end is a
                // boundary; its middle stays as it was, over the input's part too.
                for (at, inside, done, end, param) in [
                    (
                        1,
                        pb == IntervalPosition::Inside,
                        split[1],
                        &input.end,
                        input.max(),
                    ),
                    (
                        0,
                        pa == IntervalPosition::Inside,
                        split[0],
                        &input.start,
                        input.min(),
                    ),
                ] {
                    if inside && !done {
                        if let Some(flag) = split.get_mut(at) {
                            *flag = true;
                        }
                        // the part of the interval beyond the input's end
                        let (lo, hi) = if at == 1 {
                            (param, self.at(j)?.interval.max())
                        } else {
                            (self.at(i)?.interval.min(), param)
                        };
                        let far = if at == 1 { hi } else { lo };
                        if !self.part_lies_on(a, &input.mid, lo, hi, far)?
                            && self.insert_point_class_in(a, end, param, BIG_DOUBLE, false)?
                        {
                            return Ok(true);
                        }
                    }
                }
                // An end left inside its interval (its part beyond the input lies on the
                // input's edge or face, or its split was refused) leaves the part of
                // interval i before the input's start (of interval j after its end) not
                // covered by the input. That part is labelled with the input, as upstream
                // labels it, only when the samples of `part_lies_on` (its midpoint and far
                // end) lie on the input's edge or face.
                let beyond_start = pa == IntervalPosition::Inside && {
                    let lo = self.at(i)?.interval.min();
                    self.part_lies_on(a, &input.mid, lo, input.min(), lo)?
                };
                let beyond_end = pb == IntervalPosition::Inside && {
                    let hi = self.at(j)?.interval.max();
                    self.part_lies_on(a, &input.mid, input.max(), hi, hi)?
                };
                for index in i..=j {
                    let reaches_start = index > i || pa != IntervalPosition::Inside || beyond_start;
                    let reaches_end = index < j || pb != IntervalPosition::Inside || beyond_end;
                    let ivl = self.at_mut(index)?;
                    if reaches_start {
                        combine_in(a, &mut ivl.start, &input.start)?;
                    }
                    if reaches_start && reaches_end {
                        combine_in(a, &mut ivl.mid, &input.mid)?;
                    }
                    if reaches_end {
                        combine_in(a, &mut ivl.end, &input.end)?;
                    }
                }
                return Ok(false);
            }
            while i < j {
                let first = *self.at(i)?;
                let last = *self.at(j)?;
                if interval_degenerate(a.kernel(), a.geometry(), self, &first)? {
                    i += 1;
                } else if interval_degenerate(a.kernel(), a.geometry(), self, &last)? {
                    j -= 1;
                } else {
                    break;
                }
            }
            if j == i + 1 {
                let first = *self.at(i)?;
                let last = *self.at(j)?;
                if first.start.point_class() != Pc::Vertex {
                    if first.interval.length() < last.interval.length() * 10.0 {
                        connect_intervals(self, i, IntervalPosition::End, false)?;
                        return Ok(true);
                    }
                    if last.interval.length() < first.interval.length() * 10.0 {
                        connect_intervals(self, j, IntervalPosition::Start, false)?;
                        return Ok(true);
                    }
                }
                for (index, ivl) in [(i, first), (j, last)] {
                    if ivl.start.point_class() == Pc::Vertex
                        && ivl.end.point_class() == Pc::Vertex
                        && ivl.interval.length() < self.interval().length() / 1000.0
                    {
                        if ivl.start.deviation() < ivl.end.deviation() / 1000.0 {
                            // RemovePointClass's status is ignored upstream.
                            ignore_status(self.remove_point_class(index, IntervalPosition::End))?;
                            return Ok(true);
                        } else if ivl.end.deviation() < ivl.start.deviation() / 1000.0 {
                            ignore_status(self.remove_point_class(index, IntervalPosition::Start))?;
                            return Ok(true);
                        }
                    }
                }
            }
            if i != j && input.mid.point_class() == Pc::Edge {
                return Ok(false);
            }
        }
        if pa == pb && matches!(pa, IntervalPosition::Start | IntervalPosition::End) {
            let ivl = self.at_mut(i)?;
            let end = if pa == IntervalPosition::Start {
                &mut ivl.start
            } else {
                &mut ivl.end
            };
            combine_in(a, end, &input.start)?;
            combine_in(a, end, &input.end)?;
            return Ok(false);
        }
        if pa == IntervalPosition::Start {
            combine_in(a, &mut self.at_mut(i)?.start, &input.start)?;
        } else if pa == IntervalPosition::Inside {
            if !self.insert_point_class_in(a, &input.start, input.min(), BIG_DOUBLE, false)? {
                return Ok(false);
            }
            i += 1;
        } else {
            return Err(SolidError::intersect(
                OP,
                IntersectFailure::IntervalEndMisplaced,
            ));
        }
        if pb == IntervalPosition::End {
            combine_in(a, &mut self.at_mut(i)?.end, &input.end)?;
        } else if pb == IntervalPosition::Inside {
            let found =
                self.find_interval(a.kernel(), a.geometry(), input.max(), BIG_DOUBLE, tol)?;
            if found.position != IntervalPosition::Inside {
                return Ok(false);
            }
            self.insert_point_class_in(a, &input.end, input.max(), BIG_DOUBLE, false)?;
        } else {
            return Err(SolidError::intersect(
                OP,
                IntersectFailure::IntervalEndMisplaced,
            ));
        }
        combine_in(a, &mut self.at_mut(i)?.mid, &input.mid)?;
        Ok(false)
    }

    /// Repairs an endpoint classified to an edge (`FixEndPointClass`).
    /// Returns whether the classification changed.
    ///
    /// # Errors
    /// Propagates p7 boundary lookup, p2 splicing and geometry failures.
    pub fn fix_end_point_class(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        index: usize,
        point: Point3,
    ) -> Result<bool> {
        if self.size() == 0 || index > self.size() {
            return Err(SolidError::invalid_input(OP, "invalid boundary index"));
        }
        let loc = point_class_loc_by_index(self, index)?;
        let pc = *self.pc_at(loc)?;
        if pc.point_class() != Pc::Edge {
            return Ok(false);
        }
        let mut open = true;
        if index > 0 && self.at(index - 1)?.mid.point_class() == Pc::Edge {
            open = false;
        }
        if index < self.size() && self.at(index)?.mid.point_class() == Pc::Edge {
            open = false;
        }
        let grid_rail = self.doing_fillets()
            && geometry
                .grid_rail()
                .is_some_and(|rail| Some(rail) == self.curve());
        // A fillet rail between two solved surface/surface/surface
        // contacts already has a split on each edge. Snapping either
        // to a nearby vertex would lose the span across the face.
        if grid_rail
            && matches!(self.intervals(), [span] if span.mid.point_class() == Pc::Face
                && span.start.point_class() == Pc::Edge
                && span.end.point_class() == Pc::Edge
                && span.start.object() != span.end.object()
                && span.start.sss_point_flag() && span.end.sss_point_flag())
            && pc.sss_point().distance(point) <= point.scaled_zero()
        {
            return Ok(false);
        }
        // A fillet end at its solved surface/surface/surface point is a
        // vertex of the edge only inside that vertex's own zone, the rule
        // the edge's split applies (`split_at_contact`). The near-vertex
        // snap sums the curve's zone with the vertex's. Only an open end
        // can take that snap, so only there are the edge's vertices read.
        let solved_apart = open
            && grid_rail
            && pc.sss_point_flag()
            && pc.sss_point().distance(point) <= point.scaled_zero()
            && outside_end_vertices(k, geometry, &pc, point)?;
        if open
            && !solved_apart
            && super::change_edge_point_class_to_near_vertex(k, geometry, index, self, point)?
        {
            return Ok(true);
        }
        if index > 0 && index < self.size() {
            let prev = &self.at(index - 1)?.mid;
            let next = &self.at(index)?.mid;
            if prev.point_class() == Pc::Edge
                && next.point_class() == Pc::Edge
                && prev.object() == next.object()
                && prev.object() != pc.object()
            {
                connect_intervals(self, index, IntervalPosition::Start, true)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Merges an interval's classifications into topology (`MergeInterval`), over a
    /// read-only adapter: the code runs as upstream until the first B-rep edit, which
    /// defers (`SmBrep mutable owning context`, see [`MergeIntervalBrep`]);
    /// [`Self::merge_interval_mut`] makes the edits.
    ///
    /// # Errors
    /// Invalid interval indices, or [`SolidError::Unported`] for topology tolerances of
    /// opaque handles, p7 fillet handling or the first B-rep edit.
    pub fn merge_interval(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        index: usize,
        vertices_only: bool,
    ) -> Result<MergeIntervalOutput<O>> {
        self.merge_interval_with(k, geometry, index, vertices_only, None)
    }

    /// [`Self::merge_interval`] with the classification that
    /// [`Self::other_classification`] names (`GetOtherClassification()`), which the
    /// fillet geometry step (`sm_SetDoFilletingGeometry`) reads. Without it, a
    /// classification doing fillets with an other classification defers that step.
    ///
    /// # Errors
    /// Those of [`Self::merge_interval`]; [`SolidError::Unported`] from the fillet
    /// geometry step, or a failed whole-rail endpoint check.
    pub fn merge_interval_with(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        index: usize,
        vertices_only: bool,
        other: Option<&CurveClassification<O>>,
    ) -> Result<MergeIntervalOutput<O>> {
        self.merge_interval_in(
            &mut ReadOnly { k, g: geometry },
            index,
            vertices_only,
            other,
        )
    }

    /// [`Self::merge_interval_with`] editing the B-reps behind the classification's
    /// topology handles through [`MergeIntervalBrep`]: the end vertices are merged
    /// (`MergePointClass`), and the interval becomes a wire edge in a region, an edge
    /// in a face (splitting it when both ends lie on one loop) or updates the
    /// tolerance of the coincident edge.
    ///
    /// # Errors
    /// Those of [`Self::merge_interval_with`] and of the B-rep operations;
    /// [`SolidError::InvalidInput`] for a topology handle the adapter cannot resolve
    /// mutably and for the inputs upstream dereferences as null or as an object of
    /// another kind (an interval whose ends are not vertices after merging them).
    pub fn merge_interval_mut(
        &mut self,
        k: &mut Kernel,
        geometry: &mut impl MergeIntervalBrep<O>,
        index: usize,
        vertices_only: bool,
        other: Option<&CurveClassification<O>>,
    ) -> Result<MergeIntervalOutput<O>> {
        self.merge_interval_in(&mut Mutable { k, g: geometry }, index, vertices_only, other)
    }

    pub(super) fn merge_interval_in(
        &mut self,
        a: &mut impl Imprint<O>,
        index: usize,
        vertices_only: bool,
        other: Option<&CurveClassification<O>>,
    ) -> Result<MergeIntervalOutput<O>> {
        self.merge_interval_using_peer(a, index, vertices_only, FilletPeer::Metadata(other))
    }

    #[allow(clippy::too_many_lines)] // upstream's MergeInterval, in one piece
    pub(super) fn merge_interval_using_peer(
        &mut self,
        a: &mut impl Imprint<O>,
        index: usize,
        vertices_only: bool,
        peer: FilletPeer<'_, O>,
    ) -> Result<MergeIntervalOutput<O>> {
        // init outputs
        let mut out = MergeIntervalOutput::default();

        // locals
        let src_zone_tol_3d = src_zone_tol_3d_of(a.kernel(), Some(&*self));
        let ivl = *self.at(index)?;

        // no work - skip intervals not classified inside
        if ivl.mid.point_class() == Pc::Unknown && !vertices_only {
            return Ok(out);
        }

        // low work - skip intervals already merged
        if ivl.start.point_class() == Pc::Vertex
            && ivl.mid.point_class() == Pc::Edge
            && ivl.end.point_class() == Pc::Vertex
        {
            // When DoingFillets with FilletData: make sure to use the FilletGeometry and
            // not the OriginalBrep Geometry (1 | 2 | 4: start vertex, end vertex and mid
            // edge)
            self.fillet_geometry(a, index, peer, 7)?;
            return Ok(out);
        }

        // Get the interval start and stop points and tols.
        let start_obj_zone_tol_3d = self.point_obj_zone_tol_3d(a.kernel(), a.geometry(), index)?;
        let end_obj_zone_tol_3d =
            self.point_obj_zone_tol_3d(a.kernel(), a.geometry(), index + 1)?;
        // Get SSSPoint when available, else Get SrcCurve(Ivl->EndPtParam)
        let start_pt = self
            .classify_crv_loc_by_index(a.kernel(), a.geometry(), index)?
            .0;
        let end_pt = self
            .classify_crv_loc_by_index(a.kernel(), a.geometry(), index + 1)?
            .0;
        let end_end_dist = start_pt.distance(end_pt);
        let closed_xsect_tol_3d =
            xsect_tol_3d_from_zones(a.kernel(), start_obj_zone_tol_3d, end_obj_zone_tol_3d);

        // A rail that cuts off a corner has two independently solved
        // seam contacts. Combining them would undo the certified split.
        let cut = self.doing_fillets()
            && ivl.mid.point_class() == Pc::Face
            && ivl.start.point_class() == Pc::Edge
            && ivl.end.point_class() == Pc::Edge
            && ivl.start.object() != ivl.end.object()
            && (ivl.start.cuts_corner() || ivl.end.cuts_corner());
        let near = end_end_dist < closed_xsect_tol_3d && !cut;
        let rail = if near {
            self.rail_ends(a, peer, start_pt, end_pt, end_end_dist)?
        } else {
            RailEnds::Ordinary
        };
        let ends_meet = near && !matches!(rail, RailEnds::Separate);
        let mut closed = false;
        if ends_meet {
            // find out if interval is closed or degenerate
            closed = !self.is_degenerate_interval(a, index, closed_xsect_tol_3d)?;
        }

        // add end vertices when needed
        if ivl.start.point_class() != Pc::Vertex || ivl.end.point_class() != Pc::Vertex {
            // Update unclassified startPoint of interval using the mid point classification
            if self.at(index)?.start.point_class() == Pc::Unknown {
                let mid = self.at(index)?.mid;
                if mid.point_class() == Pc::Region {
                    // set StartPoint to classify to that region (don't lose SSSPoint data)
                    self.at_mut(index)?.start.copy_classification_only(&mid);
                    // set next interval's mating endPointClassification to be the same
                    let start = self.at(index)?.start;
                    self.set_mate(a, index, &start)?;
                } else if mid.point_class() == Pc::Face {
                    // Check whether StartPoint also classifies to that face
                    let face = face_object(&mid)?;
                    let mut pc = self.at(index)?.start;
                    let r = a.compute_face_point_class(start_pt, src_zone_tol_3d, face, &mut pc);
                    self.at_mut(index)?.start = pc;
                    if face_point_classified(r)? && pc.point_class() == Pc::Face {
                        // set next interval's mating endPointClassification to be the same
                        self.set_mate(a, index, &pc)?;
                    }
                    // else: point failed to project to face when it should have
                }
                // a mid EDGE with an UNKNOWN end is a classify error upstream only
                // warns about; nothing to do for an UNKNOWN interval
            }

            // Update unclassified endPoint of interval using the mid point classification
            if self.at(index)?.end.point_class() == Pc::Unknown {
                let mid = self.at(index)?.mid;
                if mid.point_class() == Pc::Region {
                    // set endPoint to classify to that region (don't lose SSSPoint data)
                    self.at_mut(index)?.end.copy_classification_only(&mid);
                    // set next interval's mating endPointClassification to be the same
                    let end = self.at(index)?.end;
                    self.set_mate(a, index + 1, &end)?;
                } else if mid.point_class() == Pc::Face {
                    // Check whether endPoint also classifies to that face
                    let face = face_object(&mid)?;
                    let mut pc = self.at(index)?.end;
                    let r = a.compute_face_point_class(end_pt, src_zone_tol_3d, face, &mut pc);
                    self.at_mut(index)?.end = pc;
                    if face_point_classified(r)? && pc.point_class() == Pc::Face {
                        // set next interval's mating endPointClassification to be the
                        // same (upstream names the mate of the interval's start here)
                        self.set_mate(a, index, &pc)?;
                    }
                }
            }

            // When StartPt and EndPt are close together -
            //  - handle closed curves so that ends share a vertex (use start vertex)
            //  - handle short edges - add only start vertex to topology graph
            if ends_meet {
                // find out if interval is closed or degenerate
                let degenerate = self.is_degenerate_interval(a, index, closed_xsect_tol_3d)?;
                closed = !degenerate;

                // Work from the lowest-dimensional topology: Vertex -> Edge -> Face, by
                // setting both the start and end to the same topology.
                let start_classif = self.point_class_by_index(index)?.0.point_class();
                let end_classif = self.point_class_by_index(index + 1)?.0.point_class();

                // Only do this for closed, degenerate curves.  [Fillet 2:202]
                if degenerate {
                    let start_pc = *self.point_class_by_index(index)?.0;
                    let end_pc = *self.point_class_by_index(index + 1)?.0;
                    if start_classif == Pc::Vertex && end_classif != Pc::Vertex {
                        self.update_point_class(a.kernel(), a.geometry(), index + 1, &start_pc)?;
                    } else if end_classif == Pc::Vertex && start_classif != Pc::Vertex {
                        self.update_point_class(a.kernel(), a.geometry(), index, &end_pc)?;
                    } else if start_classif == Pc::Edge && end_classif != Pc::Edge {
                        self.update_point_class(a.kernel(), a.geometry(), index + 1, &start_pc)?;
                    } else if end_classif == Pc::Edge && start_classif != Pc::Edge {
                        self.update_point_class(a.kernel(), a.geometry(), index, &end_pc)?;
                    }
                }

                // Save the original Edge.
                let orig_start_edge = edge_cast(self.point_class_by_index(index)?.0);

                // for closed or short curves - create just one vertex (the start vertex)
                // and insert it into the topology graph
                // A collapsed rail has one point for two sections. Use the
                // centre of the chord to minimize the larger endpoint gap.
                let shared = match rail {
                    RailEnds::Shared(point) if degenerate => Some(point),
                    _ => None,
                };
                self.merge_point_class_at(
                    a,
                    index,
                    shared,
                    Some(&mut out.new_edges),
                    Some(&mut out.new_vertices),
                )?;

                // remember when vertex represents two distinct points within tolerance
                let start_pc = *self.point_class_by_index(index)?.0;
                if start_pc.point_class() == Pc::Vertex {
                    let v = vertex_object(&start_pc)?;
                    let scaled_zero = vertex_point(a.geometry(), v)?.scaled_zero();
                    if end_end_dist > scaled_zero {
                        a.set_vertex_exact(v, false)?;
                    }
                }

                // For degenerate curves whose end is on a different Edge: split the
                // ending Edge (a new Vertex), then combine the two Vertices.
                if degenerate && end_classif == Pc::Edge {
                    let orig_end_edge = edge_cast(self.point_class_by_index(index + 1)?.0);
                    if orig_end_edge.is_some() && orig_end_edge != orig_start_edge {
                        // Don't want this in pOptNewVertices.
                        let mut temp_new_verts = Vec::new();
                        self.merge_point_class_in(
                            a,
                            index + 1,
                            Some(&mut out.new_edges),
                            Some(&mut temp_new_verts),
                        )?;
                        let end_v = vertex_cast(self.point_class_by_index(index + 1)?.0);
                        let start_v = vertex_cast(self.point_class_by_index(index)?.0);
                        if let (Some(start_v), Some(end_v)) = (start_v, end_v) {
                            if end_v != start_v {
                                // SE: the status is ignored
                                ignore_status(a.glue_vertices(start_v, end_v))?;
                                self.point_class_by_index_mut(index + 1)?
                                    .0
                                    .set_class_object(Pc::Vertex, Some(start_v));
                            }
                        }
                    }
                }

                // When DoingFillets with FilletData (1: start vertex)
                if shared.is_none() {
                    self.fillet_geometry(a, index, peer, 1)?;
                }

                // make nextPointClassification = thisPointClassification (cleans up
                // tolerances)
                let start_pc = *self.point_class_by_index(index)?.0;
                self.update_point_class(a.kernel(), a.geometry(), index + 1, &start_pc)?;

                // for degenerate curves - we're done: the curve segment is too small to
                // bother with
                if degenerate {
                    return Ok(out);
                }
            } else {
                // Merge StartPt into Topology graph possibly creating a new Vertex and
                // Splitting an Edge if needed.
                if matches!(
                    self.at(index)?.start.point_class(),
                    Pc::Region | Pc::Face | Pc::Edge
                ) {
                    self.merge_point_class_in(
                        a,
                        index,
                        Some(&mut out.new_edges),
                        Some(&mut out.new_vertices),
                    )?;
                }

                // Merge EndPt into Topology graph
                if matches!(
                    self.at(index)?.end.point_class(),
                    Pc::Region | Pc::Face | Pc::Edge
                ) {
                    self.merge_point_class_in(
                        a,
                        index + 1,
                        Some(&mut out.new_edges),
                        Some(&mut out.new_vertices),
                    )?;
                }

                // When doing a fillet - use FilletGeometry and not OriginalBrep Geometry
                // for tighter tols (1 | 2: start and end vertices)
                self.fillet_geometry(a, index, peer, 3)?;
            }
        }

        // State: we just merged the Start and End, so they should be Vertices.
        // Next:  merge Mid intervals as edges - may split faces

        // low work - asked to insert vertices only
        if vertices_only {
            return Ok(out);
        }

        // Get the vertices from the modified classification
        let ivl = *self.at(index)?;
        let start_v = ivl.start.object();
        let end_v = ivl.end.object();

        if start_v == end_v && !closed {
            // Curve segment is too small to bother with
            let v = vertex_object(&ivl.start)?;
            let scaled_zero = vertex_point(a.geometry(), v)?.scaled_zero();
            if end_end_dist > scaled_zero {
                a.set_vertex_exact(v, false)?;
            }
            return Ok(out);
        }

        // State: either Start and End are distinct and far enough apart, or the curve
        // is closed.  Make an Edge between them.
        let start_v = vertex_object(&ivl.start)?;
        let end_v = vertex_object(&ivl.end)?;

        // when the interval is within a region - make a wire edge
        if ivl.mid.point_class() == Pc::Region {
            let region = ivl.mid.object().ok_or_else(|| null_object("region"))?;
            // copy and trim classification->Curve (may snap the interval by tol to
            // existing knots; the status is ignored)
            let mut curve = self.curve_geometry(a.geometry())?.copy(a.kernel())?;
            let mut interval = ivl.interval;
            ignore_status(curve.trim(a.kernel(), &mut interval, TrimMode::default()))?;
            self.at_mut(index)?.interval = interval;

            // create a new wire edge in region using the new curve
            let new_e = a.make_wire_edge(region, start_v, end_v, curve, &interval)?;

            // set output
            out.new_edges.push(new_e);

            // set the edge's tolerance - never let new tolerances be less than
            // BrepZoneTol3d
            let edge_tol = vertex_brep_tolerance(a.geometry(), start_v)?.max(src_zone_tol_3d);
            a.set_edge_tolerance(new_e, edge_tol)?;

            // update the classification object
            self.at_mut(index)?
                .mid
                .set_class_object(Pc::Edge, Some(new_e));

            // When DoingFillets with FilletData (4: mid edge)
            self.fillet_geometry(a, index, peer, 4)?;
            return Ok(out);
        }

        // when merging an interval that classifies to a face
        if ivl.mid.point_class() == Pc::Face {
            return self.merge_face_interval(a, index, start_v, end_v, peer, out);
        }

        // when merging an interval that classifies to a coincident edge
        if ivl.mid.point_class() == Pc::Edge {
            self.merge_edge_interval(a, index, peer)?;
            return Ok(out);
        }

        // merge error: Interval not merged by any handled case
        Ok(out)
    }

    /// The face branch of `MergeInterval`: a trimmed copy of the interval (and of the
    /// UV curve) becomes an edge between the face's vertex sectors at its ends; a bounded
    /// merge refuses a surface gap past the two entities' tolerances (validity §8).
    #[allow(clippy::too_many_lines)] // upstream's branch, in one piece
    fn merge_face_interval(
        &mut self,
        a: &mut impl Imprint<O>,
        index: usize,
        start_v: O,
        end_v: O,
        peer: FilletPeer<'_, O>,
        mut out: MergeIntervalOutput<O>,
    ) -> Result<MergeIntervalOutput<O>> {
        let src_zone_tol_3d = src_zone_tol_3d_of(a.kernel(), Some(&*self));
        let face = face_object(&self.at(index)?.mid)?;

        // Create a trimmed Curve3d copy of the interval (may snap the interval by tol
        // to existing knots; the status is ignored)
        let mut curve_3d = self.curve_geometry(a.geometry())?.copy(a.kernel())?;
        let mut interval = self.at(index)?.interval;
        ignore_status(curve_3d.trim(a.kernel(), &mut interval, TrimMode::default()))?;
        self.at_mut(index)?.interval = interval;

        // when interval has a UVTrimCurve - Create trimmed CurveUV copy of the Interval
        let uv_curve = match self.uv_curve1() {
            Some(h) => {
                let uv = a
                    .geometry()
                    .curve(h)
                    .ok_or_else(|| SolidError::invalid_input(OP, "unresolved UV curve"))?;
                let mut uv = uv.copy(a.kernel())?;
                // SM_CAST_PTR(SmBSplineCurve, ...) then NER
                if !is_bspline_curve(&uv) {
                    return Err(SolidError::intersect(OP, IntersectFailure::CurveNotBSpline));
                }
                uv.trim(a.kernel(), &mut interval, TrimMode::default())?;
                self.at_mut(index)?.interval = interval;
                Some(uv)
            }
            None => None,
        };

        // locals
        let face_zone_tol_3d = object_zone_tol_3d(a.kernel(), a.geometry(), Some(face))?;
        let brep_zone_tol_3d = face_brep_tolerance(a.geometry(), face)?;
        let face_src_curve_xsect_tol_3d =
            xsect_tol_3d_from_zones(a.kernel(), face_zone_tol_3d, src_zone_tol_3d);
        let mut with_gap_zone_tol_3d = src_zone_tol_3d;

        // Compute tolerance based on distance to surface of UV curve.
        if let Some(uv) = &uv_curve {
            let surface = face_surface(a.geometry(), face)?;
            let crv_on_surf = Curve::from(CrvOnSurf::new(
                a.kernel(),
                uv.clone_for_evaluation()?,
                surface.clone_for_evaluation()?,
                None,
                0,
            )?);
            let natural = crv_on_surf.natural_interval();

            // get max dist estimate from 3DCurve to projected of UVTrimCurve
            let mut max_dist_to_surf = curve_3d
                .curve_max_distance_between(
                    a.kernel(),
                    &interval,
                    &crv_on_surf,
                    natural.min(),
                    natural.max(),
                    20,
                    None,
                )?
                .distance;

            // if estimate is large - get precise max dist measure
            if max_dist_to_surf > face_zone_tol_3d / 2.0 {
                max_dist_to_surf = curve_3d
                    .curve_max_distance_between(
                        a.kernel(),
                        &interval,
                        &crv_on_surf,
                        natural.min(),
                        natural.max(),
                        0,
                        None,
                    )?
                    .distance;

                // Validity §8: the curve and the face's surface stand for the same exact
                // intersection, so their distance is at most the sum of their tolerances.
                // A precise gap past it refutes one certificate; the edge is not grown.
                if let Some(failure) = gap_past_merge_bound(
                    a.growth_is_bounded(),
                    max_dist_to_surf,
                    face_src_curve_xsect_tol_3d,
                ) {
                    return Err(SolidError::boolean(OP, failure));
                }
                if max_dist_to_surf > face_src_curve_xsect_tol_3d {
                    with_gap_zone_tol_3d = zone_tol3d(
                        a.kernel(),
                        src_zone_tol_3d + (max_dist_to_surf - face_src_curve_xsect_tol_3d),
                    );
                }
            }
        }

        // locals
        let t_start = interval.min();
        let t_end = interval.max();

        // classify the curve against the face at the start and end vertices
        let mut start_vu = a.find_vertex_sector(
            face,
            SectorQuery {
                vertex: start_v,
                curve: &curve_3d,
                uv_curve: uv_curve.as_ref(),
                param_at_vertex: t_start,
                param_ivl_end: t_end,
                orientation: OrientType::Same,
                zone_tol_3d: brep_zone_tol_3d,
            },
        )?;
        let mut end_vu = a.find_vertex_sector(
            face,
            SectorQuery {
                vertex: end_v,
                curve: &curve_3d,
                uv_curve: uv_curve.as_ref(),
                param_at_vertex: t_end,
                param_ivl_end: t_start,
                orientation: OrientType::Opposite,
                zone_tol_3d: brep_zone_tol_3d,
            },
        )?;

        // if either classification failed to find a sector on this face, try to find
        // another face that contains the curve at both the start and end vertices.
        //   note: When previous MergeIvl split Face, subsequent ClassifIvl Face
        //   pointer values may be stale
        if start_vu.is_none() || end_vu.is_none() {
            // get all the faces attached to the start and end vertices through the Brep
            let end_faces = vertex_faces(a.geometry(), end_v)?;
            let start_faces = vertex_faces(a.geometry(), start_v)?;

            // for every start vertex face
            'start: for &start_f in &start_faces {
                // for every end vertex face
                for &end_f in &end_faces {
                    // when the endVertex face and the startVertex face are the same
                    if start_f == end_f {
                        // classify the curve to the face at both endPoints
                        start_vu = a.find_vertex_sector(
                            start_f,
                            SectorQuery {
                                vertex: start_v,
                                curve: &curve_3d,
                                uv_curve: uv_curve.as_ref(),
                                param_at_vertex: t_start,
                                param_ivl_end: t_end,
                                orientation: OrientType::Same,
                                zone_tol_3d: brep_zone_tol_3d,
                            },
                        )?;
                        end_vu = a.find_vertex_sector(
                            start_f,
                            SectorQuery {
                                vertex: end_v,
                                curve: &curve_3d,
                                uv_curve: uv_curve.as_ref(),
                                param_at_vertex: t_end,
                                param_ivl_end: t_start,
                                orientation: OrientType::Opposite,
                                zone_tol_3d: brep_zone_tol_3d,
                            },
                        )?;

                        // when both ends classified to sectors in this face: found a
                        // keeper, exit both face iterations
                        if start_vu.is_some() && end_vu.is_some() {
                            break 'start;
                        }
                    }
                }
            }
            // when the curve does not consistently classify to some face sector:
            // upstream warns (SE_MSG) and presses on
        }

        // check state
        let (Some(start_vu), Some(end_vu)) = (start_vu, end_vu) else {
            return Err(SolidError::intersect(OP, IntersectFailure::NoEndSector));
        };

        // insert the interval into the face
        let (new_e, new_f) = a.make_edge_in_face_with_vu(
            face,
            [start_vu, end_vu],
            curve_3d,
            uv_curve,
            interval,
            with_gap_zone_tol_3d,
        )?;

        // update the outputs
        if let Some(f) = new_f {
            out.new_faces.push(f);
        }
        out.new_edges.push(new_e);

        // update the edge tolerance
        a.set_edge_tolerance(new_e, with_gap_zone_tol_3d)?;

        // update the classification object
        self.at_mut(index)?
            .mid
            .set_class_object(Pc::Edge, Some(new_e));

        // When DoingFillets with FilletData (4: mid edge)
        self.fillet_geometry(a, index, peer, 4)?;

        // Update interval Mids that classify to pFace to see if they now classify to
        // pNewF
        if let Some(new_f) = new_f {
            for k in 0..self.size() {
                a.classify_face_interval(self, k, new_f, face)?;
            }
        }

        // update the newEdge's vertex tolerances as needed (FALSE: don't pass along
        // RefreshTolerance() call to connected Edges and Faces)
        let (v1, v2) = edge_vertices(a.geometry(), new_e)?;
        a.refresh_vertex_tolerance(v1)?;
        a.refresh_vertex_tolerance(v2)?;

        Ok(out)
    }

    /// The coincident-edge branch of `MergeInterval`: the edge tolerance grows to the
    /// largest gap between the interval and the edge; a bounded merge refuses a gap past the
    /// two curves' tolerances instead (validity §8). A curve merged along a seam edge is not
    /// the edge's second representation, so that edge keeps upstream's growth.
    fn merge_edge_interval(
        &mut self,
        a: &mut impl Imprint<O>,
        index: usize,
        peer: FilletPeer<'_, O>,
    ) -> Result<()> {
        // When DoingFillets with FilletData (4: mid edge)
        self.fillet_geometry(a, index, peer, 4)?;

        // edge locals
        let ivl = *self.at(index)?;
        let src_zone_tol_3d = src_zone_tol_3d_of(a.kernel(), Some(&*self));
        let e = edge_object(&ivl.mid)?;
        let edge_interval = super::p3::edge_interval(a.geometry(), e)?;
        let mut d_start = edge_interval.min();
        let mut d_end = edge_interval.max();
        let edge_zone_tol_3d = object_zone_tol_3d(a.kernel(), a.geometry(), Some(e))?;
        let xsect_tol_3d = xsect_tol_3d_from_zones(a.kernel(), src_zone_tol_3d, edge_zone_tol_3d);
        // A seam edge stands for the surface's seam, not for S1 ∩ S2: the merge's distance
        // to it is its own identification, so it keeps upstream's growth (validity §8).
        let bounds_growth = a.growth_is_bounded() && !edge_is_seam(a.geometry(), e);

        let new_tolerance = {
            let k = a.kernel();
            let g = a.geometry();
            let curve = super::p3::edge_curve(g, e)?
                .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::EdgeWithoutCurve))?;
            let this_curve = self.curve_geometry(g)?;

            // Drop classificationInterval MidPoint to Edge->curve
            let pv = this_curve.evaluate(k, ivl.interval.evaluate(0.5), 1, true, true)?;
            let (Some(&p0), Some(&t0)) = (pv.first(), pv.get(1)) else {
                return Err(SolidError::intersect(
                    OP,
                    IntersectFailure::Defect { why: EVAL_1ST },
                ));
            };
            let drop = curve.drop_point(
                k,
                &edge_interval,
                p0,
                None,
                xsect_tol_3d,
                None,
                SolverOperation::Minimize,
            )?;

            if drop.success {
                // we have a candidate - approximate max interval/Edge->Curve distance
                let pv2 = curve.evaluate(k, drop.parameter, 1, true, true)?;
                let t2 = *pv2.get(1).ok_or_else(|| {
                    SolidError::intersect(OP, IntersectFailure::Defect { why: EVAL_1ST })
                })?;
                if t0.dot(t2) < 0.0 {
                    core::mem::swap(&mut d_start, &mut d_end);
                }
                let mut max_dist_to_edge = this_curve
                    .curve_max_distance_between(k, &ivl.interval, curve, d_start, d_end, 20, None)?
                    .distance;

                // when approxMaxDist is greater than XSectTol3d
                if max_dist_to_edge > xsect_tol_3d {
                    // get precise max interval/Edge->Curve distance
                    max_dist_to_edge = this_curve
                        .curve_max_distance_between(
                            k,
                            &ivl.interval,
                            curve,
                            d_start,
                            d_end,
                            0,
                            None,
                        )?
                        .distance;
                    // Validity §8: the two curves stand for the same exact intersection, so
                    // their distance is at most the sum of their tolerances. A precise gap
                    // past it refutes one certificate; the edge is not grown to cover it.
                    if let Some(failure) =
                        gap_past_merge_bound(bounds_growth, max_dist_to_edge, xsect_tol_3d)
                    {
                        return Err(SolidError::boolean(OP, failure));
                    }
                    Some(zone_tol3d(
                        k,
                        src_zone_tol_3d + (max_dist_to_edge - xsect_tol_3d),
                    ))
                } else {
                    None
                }
            } else {
                // merge error: midPoint of merge edge classified to an EDGE failed to
                // drop to that EDGE
                None
            }
        };
        // Check the final proposed tolerance before either write, including tolerance
        // inherited from the source. Use the entire edge interval, not the imprint span.
        let proposed = new_tolerance
            .unwrap_or(edge_zone_tol_3d)
            .max(src_zone_tol_3d);
        if proposed > edge_zone_tol_3d {
            let curve = super::p3::edge_curve(a.geometry(), e)?
                .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::EdgeWithoutCurve))?;
            refuse_covered_edge(a.kernel(), curve, &edge_interval, proposed)?;
        }
        // set the new edge tolerance, which the merge's gap refusal has already bounded; a
        // tolerance the source or the edge already carries is inherited, not grown (the rule
        // for inherited tolerances is #23891).
        if let Some(tol) = new_tolerance {
            a.set_edge_tolerance(e, tol)?;
        }

        // (SM_USE_OLDTOL) increase coincident edge->Tol to this interval's tolerance
        let src_zone_tol_3d = src_zone_tol_3d_of(a.kernel(), Some(&*self));
        if src_zone_tol_3d > edge_zone_tol_3d {
            a.set_edge_tolerance(e, src_zone_tol_3d)?;
        }

        // update the edge's vertex tolerances as needed (SM_USE_OLDTOL: the edge's
        // vertex; FALSE: don't pass along RefreshTolerance() to connected objects)
        let v1 = edge_vertex(a.geometry(), e)?;
        a.refresh_vertex_tolerance(v1)
    }

    /// `sm_SetDoFilletingGeometry(index, *this, todo)` when doing fillets with fillet
    /// data. A whole rail must fit before the merge can succeed.
    fn fillet_geometry(
        &self,
        a: &mut impl Imprint<O>,
        index: usize,
        peer: FilletPeer<'_, O>,
        todo: u64,
    ) -> Result<()> {
        if !self.doing_fillets() {
            return Ok(());
        }
        let result = match peer {
            FilletPeer::Linked(other) => {
                a.set_do_filleting_geometry_linked(self, index, other, todo)
            }
            FilletPeer::Metadata(other) => {
                if self.other_classification().is_none() {
                    return Ok(());
                }
                let Some(other) = other else {
                    return Err(SolidError::unported(
                        "SmCurveClassification::GetOtherClassification",
                        "intersect.curve_class_p7",
                    ));
                };
                a.set_do_filleting_geometry(self, index, Some(other), todo)
            }
        };
        match result {
            Err(e) if super::p7::refused_rail(&e) => Err(e),
            other => ignore_status(other),
        }
    }

    /// Both ends of a rail can lie inside the same face. Counting its
    /// tolerance twice can turn an open rail into a single vertex.
    /// The matching edge on the fillet already
    /// has two ends. When their zones are disjoint, keep the edge if it
    /// clears the face and curve zones. Otherwise one vertex must serve
    /// both sections, without favouring the first in traversal order.
    fn rail_ends(
        &self,
        a: &impl Imprint<O>,
        peer: FilletPeer<'_, O>,
        start: Point3,
        end: Point3,
        distance: f64,
    ) -> Result<RailEnds> {
        let FilletPeer::Linked(other) = peer else {
            return Ok(RailEnds::Ordinary);
        };
        let ([here], [there]) = (self.intervals(), other.intervals()) else {
            return Ok(RailEnds::Ordinary);
        };
        let Some(face) = here.mid.face_object() else {
            return Ok(RailEnds::Ordinary);
        };
        if !self.doing_fillets()
            || !a
                .geometry()
                .grid_rail()
                .is_some_and(|rail| Some(rail) == self.curve())
            || other.curve() != self.curve()
            || here.interval != there.interval
            || here.start.face_object() != Some(face)
            || here.end.face_object() != Some(face)
            || there.mid.edge_object().is_none()
        {
            return Ok(RailEnds::Ordinary);
        }
        let (Some(first), Some(last)) = (there.start.vertex_object(), there.end.vertex_object())
        else {
            return Ok(RailEnds::Ordinary);
        };
        let p = vertex_point(a.geometry(), first)?;
        let q = vertex_point(a.geometry(), last)?;
        let left = there.start.obj_zone_tol_3d(a.kernel(), a.geometry())?;
        let right = there.end.obj_zone_tol_3d(a.kernel(), a.geometry())?;
        let reach = xsect_tol_3d_from_zones(a.kernel(), left, right);
        // Keep the face and the source curve's own coincidence test.
        // A shorter edge can disappear on rebuilding the trims.
        let face_zone = here.mid.obj_zone_tol_3d(a.kernel(), a.geometry())?;
        let source = src_zone_tol_3d_of(a.kernel(), Some(self));
        let size = start.max_dimension().max(end.max_dimension());
        let minimum = crate::geom::tol::coincidence_reach_3d(a.kernel(), face_zone, source, size);
        let span = p.distance(q);
        if !(span > reach
            && distance > reach
            && p.distance(start) <= left
            && q.distance(end) <= right)
        {
            return Ok(RailEnds::Ordinary);
        }
        // A separate edge needs room both at its original contacts
        // and after the vertices are snapped to the matching rail.
        if distance.min(span) > minimum {
            return Ok(RailEnds::Separate);
        }
        Ok(RailEnds::Shared(Point3::new(
            p.x.midpoint(q.x),
            p.y.midpoint(q.y),
            p.z.midpoint(q.z),
        )))
    }

    /// `SmTol::IsDegenerate(m_cpCurve, rIvl.m_vInterval, &tol)`.
    fn is_degenerate_interval(&self, a: &impl Imprint<O>, index: usize, tol: f64) -> Result<bool> {
        let curve = match self.curve() {
            Some(c) => Some(
                a.geometry()
                    .curve(c)
                    .ok_or_else(|| SolidError::invalid_input(OP, "unresolved curve handle"))?,
            ),
            None => None,
        };
        curve_is_degenerate(a.kernel(), curve, &self.at(index)?.interval, tol)
    }

    /// `if (pMate) (*pMate) = value` for `GetPointClassMateByIndex(boundary)`.
    fn set_mate(
        &mut self,
        a: &impl Imprint<O>,
        boundary: usize,
        value: &PointClassification<O>,
    ) -> Result<()> {
        if let Some(m) = self.point_class_mate_interval(a.kernel(), a.geometry(), boundary)? {
            self.at_mut(m)?.end = *value;
        }
        Ok(())
    }
}

/// `SmCurveClassification::MergePointClass`'s and `MergeInterval`'s view of the B-rep
/// behind a topology handle: the arena, the entity the handle names in it, the map from
/// its ids to the caller's handles (new vertices, edges and faces included) and the
/// notification state of its edits.
pub struct MergeContext<'a, O> {
    /// The arena holding the entity.
    pub brep: &'a mut Brep,
    /// The entity the handle names.
    pub target: EntityRef,
    /// The caller's handle of an entity of this arena.
    pub handle: Box<dyn Fn(EntityRef) -> O + 'a>,
    /// The notification records, attributes and identities of the arena's edits.
    pub notifications: edge::NotifyEnv<'a>,
    /// The identity of an edge's curve from its id and native type code (a split
    /// edge's new curve included).
    pub curve_ref: &'a dyn Fn(EdgeId, i64) -> ObjectRef,
}

/// The actual mutable merge view with checked curve-construction identity.
pub struct MergeContextWithIdentity<'a, O> {
    /// Actual arena.
    pub brep: &'a mut Brep,
    /// Target in that arena.
    pub target: EntityRef,
    /// Caller handle for each arena entity.
    pub handle: Box<dyn Fn(EntityRef) -> O + 'a>,
    /// Retained notification records, attributes and context.
    pub notifications: edge::NotifyEnv<'a>,
    /// Authority for the actual original or newly constructed Curve.
    pub curve_identity: crate::topology::brep::p9::CurveIdentity<'a>,
}
impl<'a, O> From<MergeContext<'a, O>> for MergeContextWithIdentity<'a, O> {
    fn from(context: MergeContext<'a, O>) -> Self {
        Self {
            brep: context.brep,
            target: context.target,
            handle: context.handle,
            notifications: context.notifications,
            curve_identity: crate::topology::brep::p9::CurveIdentity::Legacy(context.curve_ref),
        }
    }
}

/// Mutable access to the B-reps of a classification's topology handles, for the
/// edits of [`CurveClassification::merge_interval_mut`] and
/// [`CurveClassification::merge_point_class_mut`] (upstream edits the objects behind
/// its `SmVertex*`, `SmEdge*`, `SmFace*` and `SmRegion*` pointers).
pub trait MergeIntervalBrep<O>: ClassGeometryMut<O> {
    /// The mutable context of topology handle `object` (a vertex, edge, face or
    /// region); `None` for a handle the adapter cannot resolve (an invalid-input error
    /// for the caller).
    fn merge_context(&mut self, object: O) -> Option<MergeContext<'_, O>>;
    /// Actual-curve identity successor. Existing providers keep their old context;
    /// actual issuers override this method without manufacturing a legacy callback.
    fn merge_context_with_curve_identity(
        &mut self,
        object: O,
    ) -> Option<MergeContextWithIdentity<'_, O>> {
        self.merge_context(object).map(Into::into)
    }
    /// Not upstream (#23891): whether the merge's tolerance growth is bounded by the two
    /// inputs' certificates (validity §8). `true` for a construction, whose curves and
    /// surfaces stand for the same exact entities within their stored tolerances; `false`
    /// for the seam merge, the curve imprint (which also serves read-time healing of
    /// imported data), the self-merge of a body's own self-intersection curves, and a
    /// read-only adapter, which keep upstream's growth (`BrepSeamObjects`,
    /// `MergeCurvesWorld`, `SelfMergeObjects`). A bounded merge refuses a gap past the
    /// sum.
    fn growth_is_bounded(&self) -> bool {
        true
    }
}

/// `pc.MergeIntoObject(srcPoint)` on the B-rep a [`MergeIntervalBrep`] hands out for the
/// classification's object ([`PointClassification::merge_into_brep`]); a classification
/// without object or of an object that is not a vertex, edge, face or region returns
/// [`PointClassification::merge_into_object`]'s error, as upstream.
///
/// # Errors
/// Those of [`PointClassification::merge_into_brep`]; [`SolidError::InvalidInput`] for
/// an object the adapter cannot resolve mutably.
pub fn merge_into_object_mut<O: ClassObject>(
    k: &mut Kernel,
    geometry: &mut impl MergeIntervalBrep<O>,
    pc: &mut PointClassification<O>,
    src_point: Point3,
) -> Result<MergeOutputs<O>> {
    Mutable { k, g: geometry }.merge_into_object(pc, src_point)
}

/// A `FindVertexSector` call of `MergeInterval` (its other arguments are constant:
/// `bValidateSector = FALSE`, `bUVSpaceOkay` at its default `TRUE`).
pub(super) struct SectorQuery<'c, O> {
    pub(super) vertex: O,
    pub(super) curve: &'c Curve,
    pub(super) uv_curve: Option<&'c Curve>,
    pub(super) param_at_vertex: f64,
    pub(super) param_ivl_end: f64,
    pub(super) orientation: OrientType,
    pub(super) zone_tol_3d: f64,
}

/// The B-rep edits of `MergeInterval` and `MergePointClass` over either kind of
/// adapter: a read-only one defers each edit, a [`MergeIntervalBrep`] makes it.
pub(super) trait Imprint<O: ClassObject> {
    type Geometry: ClassGeometry<O>;
    fn kernel(&self) -> &Kernel;
    fn geometry(&self) -> &Self::Geometry;
    /// `SmPointClassification::MergeIntoObject(srcPoint, pOptNewEdges, pOptNewVertices)`.
    fn merge_into_object(
        &mut self,
        pc: &mut PointClassification<O>,
        src_point: Point3,
    ) -> Result<MergeOutputs<O>>;
    /// `sm_ComputeFacePointClass(point, srcZoneTol3d, pFace, rPointClass)`.
    fn compute_face_point_class(
        &mut self,
        point: Point3,
        src_zone_tol_3d: f64,
        face: O,
        pc: &mut PointClassification<O>,
    ) -> Result<()>;
    /// `sm_SetDoFilletingGeometry(index, this, todo)`.
    fn set_do_filleting_geometry(
        &mut self,
        this: &CurveClassification<O>,
        index: usize,
        other: Option<&CurveClassification<O>>,
        todo: u64,
    ) -> Result<()>;
    /// Explicitly linked actual local peer, without an opaque classification handle.
    fn set_do_filleting_geometry_linked(
        &mut self,
        _this: &CurveClassification<O>,
        _index: usize,
        _other: &CurveClassification<O>,
        _todo: u64,
    ) -> Result<()> {
        Err(SolidError::unported(
            "sm_SetDoFilletingGeometry (linked peer context)",
            "intersect.curve_class_p7",
        ))
    }
    /// `ClassifyFaceInterval(index, TRUE, pNewF, pFace)` (other arguments at their
    /// defaults).
    fn classify_face_interval(
        &mut self,
        cc: &mut CurveClassification<O>,
        index: usize,
        face: O,
        old_face: O,
    ) -> Result<()>;
    /// `pBrep->GlueVertices(pSurvivor, pToDelete)`.
    fn glue_vertices(&mut self, survivor: O, deleted: O) -> Result<()>;
    /// `pBrep->MakeWireEdge(pRegion, pStartV, pEndV, curve, interval, SM_OT_SAME)`.
    fn make_wire_edge(
        &mut self,
        region: O,
        start: O,
        end: O,
        curve: Curve,
        interval: &Extent1d,
    ) -> Result<O>;
    /// `pFace->FindVertexSector(...)`: the vertex use (of the face's B-rep) whose
    /// sector holds the curve.
    fn find_vertex_sector(
        &mut self,
        face: O,
        query: SectorQuery<'_, O>,
    ) -> Result<Option<VertexuseId>>;
    /// `pBrep->MakeEdgeInFaceWithVU(pFace, vus, curve, uv, interval, SM_OT_SAME, tol)`:
    /// the new edge and the new face of a split.
    fn make_edge_in_face_with_vu(
        &mut self,
        face: O,
        vertexuses: [VertexuseId; 2],
        curve: Curve,
        uv_curve: Option<Curve>,
        interval: Extent1d,
        curve_zone_tol_3d: f64,
    ) -> Result<(O, Option<O>)>;
    /// `pEdge->SetTolerance(tol)` (defaults: only if larger, cascade to boundaries).
    fn set_edge_tolerance(&mut self, edge: O, tolerance: f64) -> Result<()>;
    /// Not upstream (#23891): whether the merge's tolerance growth is bounded by the two
    /// inputs' certificates (validity §8). If it is, the merge refuses a measured gap past
    /// the sum of the two entities' tolerances (`EdgeMergeOverreaches`) instead of growing
    /// an edge to cover it. Imported data, a self-merge of the body's own
    /// self-intersection curves, a read-only adapter and an adapter whose construction
    /// does not carry its own approximation error keep upstream's growth
    /// ([`MergeIntervalBrep::growth_is_bounded`]).
    fn growth_is_bounded(&self) -> bool;
    /// `pVertex->SetExact(exact)`.
    fn set_vertex_exact(&mut self, vertex: O, exact: bool) -> Result<()>;
    /// `pVertex->RefreshTolerance(FALSE)`.
    fn refresh_vertex_tolerance(&mut self, vertex: O) -> Result<()>;
    /// `target.Combine(other)`, whose propagated surf/surf/surf point moves the
    /// vertex of a vertex classification (`SmVertex::SetPoint`).
    fn combine(
        &mut self,
        target: &mut PointClassification<O>,
        other: &PointClassification<O>,
    ) -> Result<Precedence>;
}

/// A read-only adapter: every B-rep edit defers.
pub(super) struct ReadOnly<'a, G> {
    pub(super) k: &'a Kernel,
    pub(super) g: &'a G,
}

/// `Unported` for an edit a read-only adapter cannot make.
fn read_only(upstream: &'static str) -> SolidError {
    // DISPATCH GAP: SmBrep mutable owning context (read-only adapter without a Brep)
    SolidError::unported(upstream, "topology.brep_p1")
}

impl<O: ClassObject, G: ClassGeometry<O>> Imprint<O> for ReadOnly<'_, G> {
    type Geometry = G;
    fn kernel(&self) -> &Kernel {
        self.k
    }
    fn geometry(&self) -> &G {
        self.g
    }
    fn merge_into_object(
        &mut self,
        pc: &mut PointClassification<O>,
        src_point: Point3,
    ) -> Result<MergeOutputs<O>> {
        pc.merge_into_object(self.k, src_point)
    }
    /// Not upstream (#25013): a face the adapter resolves to its B-rep is classified on a
    /// scratch copy that stands for that B-rep ([`Brep::clone_standing_for_self`]: the same
    /// ids), since the classification builds the face's trimmed-surface cache, an edit a
    /// read-only adapter does not make; the model is not touched. The offset's piecewise merge
    /// classifies the ends of its lamina edges this way. A face it cannot resolve stays the
    /// unported `SmFace::GetSurface`.
    fn compute_face_point_class(
        &mut self,
        point: Point3,
        src_zone_tol_3d: f64,
        face: O,
        pc: &mut PointClassification<O>,
    ) -> Result<()> {
        let g = self.g;
        let Some((brep, EntityRef::Face(f))) = g.topology_entity(face) else {
            return compute_face_point_class(point, src_zone_tol_3d, face, pc);
        };
        let mut ids = pc.map_objects(&mut |o| {
            g.topology_entity(o)
                .map(|(_, e)| e)
                .ok_or_else(unresolved_mut)
        })?;
        let mut scratch = brep.clone_standing_for_self()?;
        compute_face_point_class_in(self.k, &mut scratch, f, point, src_zone_tol_3d, &mut ids)?;
        *pc = ids.map_objects(&mut |e| g.topology_handle_in(brep, e).ok_or_else(unresolved_mut))?;
        Ok(())
    }
    fn set_do_filleting_geometry(
        &mut self,
        this: &CurveClassification<O>,
        index: usize,
        other: Option<&CurveClassification<O>>,
        todo: u64,
    ) -> Result<()> {
        super::p7::set_do_filleting_geometry(self.k, self.g, index, this, other, todo)
    }
    fn set_do_filleting_geometry_linked(
        &mut self,
        this: &CurveClassification<O>,
        index: usize,
        other: &CurveClassification<O>,
        todo: u64,
    ) -> Result<()> {
        super::p7::set_do_filleting_geometry_linked(self.k, self.g, index, this, other, todo)
    }
    fn classify_face_interval(
        &mut self,
        cc: &mut CurveClassification<O>,
        index: usize,
        face: O,
        old_face: O,
    ) -> Result<()> {
        cc.classify_face_interval(
            self.k,
            self.g,
            index,
            true,
            face,
            Some(old_face),
            true,
            None,
        )
    }
    fn glue_vertices(&mut self, _survivor: O, _deleted: O) -> Result<()> {
        Err(read_only(
            "SmBrep mutable owning context (SmBrep::GlueVertices)",
        ))
    }
    fn make_wire_edge(
        &mut self,
        _region: O,
        _start: O,
        _end: O,
        _curve: Curve,
        _interval: &Extent1d,
    ) -> Result<O> {
        Err(read_only(
            "SmBrep mutable owning context (SmBrep::MakeWireEdge)",
        ))
    }
    fn find_vertex_sector(
        &mut self,
        _face: O,
        _query: SectorQuery<'_, O>,
    ) -> Result<Option<VertexuseId>> {
        Err(read_only(
            "SmBrep mutable owning context (SmFace::FindVertexSector)",
        ))
    }
    fn make_edge_in_face_with_vu(
        &mut self,
        _face: O,
        _vertexuses: [VertexuseId; 2],
        _curve: Curve,
        _uv_curve: Option<Curve>,
        _interval: Extent1d,
        _curve_zone_tol_3d: f64,
    ) -> Result<(O, Option<O>)> {
        Err(read_only(
            "SmBrep mutable owning context (SmBrep::MakeEdgeInFaceWithVU)",
        ))
    }
    fn set_edge_tolerance(&mut self, _edge: O, _tolerance: f64) -> Result<()> {
        Err(read_only(
            "SmBrep mutable owning context (SmEdge::SetTolerance)",
        ))
    }
    fn growth_is_bounded(&self) -> bool {
        // nothing is written, so there is no growth to bound
        false
    }
    fn set_vertex_exact(&mut self, _vertex: O, _exact: bool) -> Result<()> {
        Err(read_only(
            "SmBrep mutable owning context (SmVertex::SetExact)",
        ))
    }
    fn refresh_vertex_tolerance(&mut self, _vertex: O) -> Result<()> {
        Err(read_only(
            "SmBrep mutable owning context (SmVertex::RefreshTolerance)",
        ))
    }
    fn combine(
        &mut self,
        target: &mut PointClassification<O>,
        other: &PointClassification<O>,
    ) -> Result<Precedence> {
        target.combine(other)
    }
}

/// A mutable adapter: the B-rep edits are made.
pub(super) struct Mutable<'a, G> {
    pub(super) k: &'a mut Kernel,
    pub(super) g: &'a mut G,
}

fn unresolved_mut() -> SolidError {
    SolidError::invalid_input(OP, "topology handle does not resolve mutably")
}

/// The context of `object`, and the arena entity of each of `members` that belongs to
/// the same B-rep (`None` for one of another B-rep).
fn context_with<'g, O: ClassObject, G: MergeIntervalBrep<O>>(
    g: &'g mut G,
    object: O,
    members: &[O],
) -> Result<(MergeContextWithIdentity<'g, O>, Vec<Option<EntityRef>>)> {
    let mut ids = Vec::new();
    for &m in members {
        let (_, e) = g.topology_entity(m).ok_or_else(unresolved_mut)?;
        ids.push(e);
    }
    let ctx = g
        .merge_context_with_curve_identity(object)
        .ok_or_else(unresolved_mut)?;
    let ids = members
        .iter()
        .zip(ids)
        .map(|(&m, e)| ((ctx.handle)(e) == m).then_some(e))
        .collect();
    Ok((ctx, ids))
}

/// The vertex of a member [`context_with`] resolved in the same B-rep.
fn member_vertex(e: Option<&Option<EntityRef>>) -> Result<VertexId> {
    match e {
        Some(Some(EntityRef::Vertex(v))) => Ok(*v),
        Some(None) => Err(SolidError::invalid_input(
            OP,
            "topology handles of different B-reps",
        )),
        _ => Err(SolidError::invalid_input(
            OP,
            "handle does not name a vertex",
        )),
    }
}

fn wrong_target(kind: &'static str) -> SolidError {
    SolidError::invalid_input(OP, kind)
}

impl<O: ClassObject, G: MergeIntervalBrep<O>> Imprint<O> for Mutable<'_, G> {
    type Geometry = G;
    fn kernel(&self) -> &Kernel {
        self.k
    }
    fn geometry(&self) -> &G {
        self.g
    }
    fn merge_into_object(
        &mut self,
        pc: &mut PointClassification<O>,
        src_point: Point3,
    ) -> Result<MergeOutputs<O>> {
        let topology = pc.object().filter(|o| {
            matches!(
                o.class_kind(),
                ClassObjectKind::Region
                    | ClassObjectKind::Face
                    | ClassObjectKind::Edge
                    | ClassObjectKind::Vertex
            )
        });
        let Some(object) = topology else {
            // no object, or not topology: upstream's error returns, before any edit
            return pc.merge_into_object(self.k, src_point);
        };
        let MergeContextWithIdentity {
            brep,
            target,
            handle,
            mut notifications,
            curve_identity,
        } = self
            .g
            .merge_context_with_curve_identity(object)
            .ok_or_else(unresolved_mut)?;
        pc.merge_into_brep_with_curve_identity(
            self.k,
            src_point,
            BrepMergeWithIdentity {
                brep,
                target,
                handle: &*handle,
                notifications: &mut notifications,
                curve_identity,
            },
        )
    }
    fn compute_face_point_class(
        &mut self,
        point: Point3,
        src_zone_tol_3d: f64,
        face: O,
        pc: &mut PointClassification<O>,
    ) -> Result<()> {
        let g = &*self.g;
        let mut ids = pc.map_objects(&mut |o| {
            g.topology_entity(o)
                .map(|(_, e)| e)
                .ok_or_else(unresolved_mut)
        })?;
        let (ctx, _) = context_with(&mut *self.g, face, &[])?;
        let EntityRef::Face(f) = ctx.target else {
            return Err(wrong_target("handle does not name a face"));
        };
        compute_face_point_class_in(self.k, ctx.brep, f, point, src_zone_tol_3d, &mut ids)?;
        *pc = ids.map_objects(&mut |e| Ok((ctx.handle)(e)))?;
        Ok(())
    }
    fn set_do_filleting_geometry(
        &mut self,
        this: &CurveClassification<O>,
        index: usize,
        other: Option<&CurveClassification<O>>,
        todo: u64,
    ) -> Result<()> {
        super::p7::set_do_filleting_geometry_mut(self.k, self.g, index, this, other, todo)
    }
    fn set_do_filleting_geometry_linked(
        &mut self,
        this: &CurveClassification<O>,
        index: usize,
        other: &CurveClassification<O>,
        todo: u64,
    ) -> Result<()> {
        super::p7::set_do_filleting_geometry_mut_linked(self.k, self.g, index, this, other, todo)
    }
    fn classify_face_interval(
        &mut self,
        cc: &mut CurveClassification<O>,
        index: usize,
        face: O,
        old_face: O,
    ) -> Result<()> {
        cc.classify_face_interval_mut(
            self.k,
            self.g,
            index,
            true,
            face,
            Some(old_face),
            true,
            None,
        )
    }
    fn glue_vertices(&mut self, survivor: O, deleted: O) -> Result<()> {
        // the B-rep of the vertex to delete (pEndPntClass->GetBrep())
        let (ctx, ids) = context_with(&mut *self.g, deleted, &[survivor])?;
        let EntityRef::Vertex(d) = ctx.target else {
            return Err(wrong_target("handle does not name a vertex"));
        };
        let s = member_vertex(ids.first())?;
        crate::topology::brep::p5::glue_vertices(self.k, ctx.brep, Some(s), Some(d), None)
    }
    fn make_wire_edge(
        &mut self,
        region: O,
        start: O,
        end: O,
        curve: Curve,
        interval: &Extent1d,
    ) -> Result<O> {
        let (mut ctx, ids) = context_with(&mut *self.g, region, &[start, end])?;
        let EntityRef::Region(r) = ctx.target else {
            return Err(wrong_target("handle does not name a region"));
        };
        let s = member_vertex(ids.first())?;
        let e = member_vertex(ids.get(1))?;
        let new_e = crate::topology::brep::p3::make_wire_edge(
            self.k,
            ctx.brep,
            &mut ctx.notifications,
            Some(r),
            s,
            e,
            curve,
            interval,
            OrientType::Same,
        )?;
        Ok((ctx.handle)(EntityRef::Edge(new_e)))
    }
    fn find_vertex_sector(
        &mut self,
        face: O,
        query: SectorQuery<'_, O>,
    ) -> Result<Option<VertexuseId>> {
        let (ctx, ids) = context_with(&mut *self.g, face, &[query.vertex])?;
        let EntityRef::Face(f) = ctx.target else {
            return Err(wrong_target("handle does not name a face"));
        };
        let v = match ids.first() {
            // a vertex of another B-rep has no vertex use on this face
            Some(None) => return Ok(None),
            e => member_vertex(e)?,
        };
        let sector = crate::topology::face::p4::find_vertex_sector(
            self.k,
            ctx.brep,
            f,
            FindVertexSectorArgs {
                vertex: v,
                curve: query.curve,
                uv_curve: query.uv_curve,
                param_at_vertex: query.param_at_vertex,
                param_ivl_end: query.param_ivl_end,
                orientation: query.orientation,
                zone_tol_3d: query.zone_tol_3d,
                validate_sector: false,
                uv_space_okay: true,
            },
        )?;
        Ok(sector.vertexuse)
    }
    fn make_edge_in_face_with_vu(
        &mut self,
        face: O,
        vertexuses: [VertexuseId; 2],
        curve: Curve,
        uv_curve: Option<Curve>,
        interval: Extent1d,
        curve_zone_tol_3d: f64,
    ) -> Result<(O, Option<O>)> {
        let (mut ctx, _) = context_with(&mut *self.g, face, &[])?;
        let EntityRef::Face(f) = ctx.target else {
            return Err(wrong_target("handle does not name a face"));
        };
        let [start, end] = vertexuses;
        let made = crate::topology::brep::p9::make_edge_in_face_with_vu_with_curve_identity(
            self.k,
            ctx.brep,
            EdgeInFaceInput {
                face: Some(f),
                vertices: [Some(start), Some(end)],
                curve: Some(curve),
                uv_trim: uv_curve,
                drop_fail: None,
                interval,
                orientation: OrientType::Same,
                curve_zone_tol_3d,
            },
            &mut ctx.notifications,
            ctx.curve_identity,
        )?;
        Ok((
            (ctx.handle)(EntityRef::Edge(made.edge)),
            made.face.map(|f| (ctx.handle)(EntityRef::Face(f))),
        ))
    }
    fn set_edge_tolerance(&mut self, edge: O, tolerance: f64) -> Result<()> {
        let (ctx, _) = context_with(&mut *self.g, edge, &[])?;
        let EntityRef::Edge(e) = ctx.target else {
            return Err(wrong_target("handle does not name an edge"));
        };
        topo_edge::set_tolerance(ctx.brep, e, tolerance, true, true)
    }
    fn growth_is_bounded(&self) -> bool {
        self.g.growth_is_bounded()
    }
    fn set_vertex_exact(&mut self, vertex: O, exact: bool) -> Result<()> {
        let (ctx, _) = context_with(&mut *self.g, vertex, &[])?;
        let EntityRef::Vertex(v) = ctx.target else {
            return Err(wrong_target("handle does not name a vertex"));
        };
        topo_vertex::set_exact(ctx.brep, v, exact)
    }
    fn refresh_vertex_tolerance(&mut self, vertex: O) -> Result<()> {
        let (ctx, _) = context_with(&mut *self.g, vertex, &[])?;
        let EntityRef::Vertex(v) = ctx.target else {
            return Err(wrong_target("handle does not name a vertex"));
        };
        topo_vertex::refresh_tolerance(ctx.brep, v, false)
    }
    fn combine(
        &mut self,
        target: &mut PointClassification<O>,
        other: &PointClassification<O>,
    ) -> Result<Precedence> {
        let g = &mut *self.g;
        target.combine_setting_vertex_point(other, &mut |object, point| {
            // `(SmVertex *)m_pObject`: no vertex is undefined behaviour upstream
            let object = object.ok_or_else(|| null_object("classification has no vertex"))?;
            let ctx = g.merge_context(object).ok_or_else(unresolved_mut)?;
            let EntityRef::Vertex(v) = ctx.target else {
                return Err(wrong_target("handle does not name a vertex"));
            };
            let env = ctx.notifications;
            let key_of = env.key_of;
            topo_vertex::set_point(
                ctx.brep,
                v,
                point,
                env.records,
                env.attributes,
                env.context,
                key_of(EntityRef::Vertex(v)),
                &|vu| key_of(EntityRef::Vertexuse(vu)),
            )
        })
    }
}

// ---- the objects MergeInterval casts its classification objects to ------------------------

fn null_object(what: &'static str) -> SolidError {
    SolidError::invalid_input(OP, what)
}

/// The object of a classification `MergeInterval` casts to `kind` (`(SmFace*)`,
/// `(SmVertex*)`, `(SmEdge*)`): a missing object or one of another kind is undefined
/// behaviour upstream.
fn object_of<O: ClassObject>(
    pc: &PointClassification<O>,
    kind: ClassObjectKind,
    what: &'static str,
) -> Result<O> {
    pc.object()
        .filter(|o| o.class_kind() == kind)
        .ok_or_else(|| null_object(what))
}

fn face_object<O: ClassObject>(pc: &PointClassification<O>) -> Result<O> {
    object_of(
        pc,
        ClassObjectKind::Face,
        "classification object is not a face",
    )
}

fn edge_object<O: ClassObject>(pc: &PointClassification<O>) -> Result<O> {
    object_of(
        pc,
        ClassObjectKind::Edge,
        "classification object is not an edge",
    )
}

fn vertex_object<O: ClassObject>(pc: &PointClassification<O>) -> Result<O> {
    object_of(
        pc,
        ClassObjectKind::Vertex,
        "classification object is not a vertex",
    )
}

/// `SM_CAST_PTR(SmEdge, pc->GetObject())`: `None` unless the object is an edge.
fn edge_cast<O: ClassObject>(pc: &PointClassification<O>) -> Option<O> {
    pc.object()
        .filter(|o| o.class_kind() == ClassObjectKind::Edge)
}

/// `SM_CAST_PTR(SmVertex, pc->GetObject())`: `None` unless the object is a vertex.
fn vertex_cast<O: ClassObject>(pc: &PointClassification<O>) -> Option<O> {
    pc.object()
        .filter(|o| o.class_kind() == ClassObjectKind::Vertex)
}

/// `SM_CAST_PTR(SmBSplineCurve, ...)` of a curve copy (the B-spline curve and the
/// analytic curves derived from it).
fn is_bspline_curve(curve: &Curve) -> bool {
    matches!(
        curve.kind(),
        CurveKind::BSpline(_)
            | CurveKind::Line(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Hyperbola(_)
            | CurveKind::Parabola(_)
    )
}

fn entity_of<'g, O: ClassObject>(
    g: &'g impl ClassGeometry<O>,
    o: O,
    upstream: &'static str,
) -> Result<(&'g Brep, EntityRef)> {
    g.topology_entity(o)
        .ok_or_else(|| SolidError::invalid_input(OP, upstream))
}

fn handle_in<O: ClassObject>(g: &impl ClassGeometry<O>, b: &Brep, e: EntityRef) -> Result<O> {
    g.topology_handle_in(b, e)
        .ok_or_else(|| SolidError::invalid_input(OP, "topology entity has no handle"))
}

/// `SmVertex::GetPoint`.
fn vertex_point<O: ClassObject>(g: &impl ClassGeometry<O>, v: O) -> Result<Point3> {
    match entity_of(g, v, "unresolved vertex (SmVertex::GetPoint)")? {
        (b, EntityRef::Vertex(v)) => topo_vertex::point(b, v),
        _ => Err(wrong_target("handle does not name a vertex")),
    }
}

/// `SmTol::GetZoneTol3d(pVertex->GetBrep())` (a null B-rep is dereferenced upstream).
fn vertex_brep_tolerance<O: ClassObject>(g: &impl ClassGeometry<O>, v: O) -> Result<f64> {
    match entity_of(g, v, "unresolved vertex (SmVertex::GetBrep)")? {
        (b, EntityRef::Vertex(v)) => Ok(topo_vertex::brep(b, v)?
            .ok_or_else(|| {
                missing_defect(
                    OP,
                    "the vertex is in no B-rep, though classification reads the vertices of \
                     finished B-reps",
                )
            })?
            .tolerance()),
        _ => Err(wrong_target("handle does not name a vertex")),
    }
}

/// `SmTol::GetZoneTol3d(pFace->GetBrep())` (a null B-rep is dereferenced upstream).
fn face_brep_tolerance<O: ClassObject>(g: &impl ClassGeometry<O>, f: O) -> Result<f64> {
    match entity_of(g, f, "unresolved face (SmFace::GetBrep)")? {
        (b, EntityRef::Face(f)) => Ok(crate::topology::face::p4::brep(b, f)?
            .ok_or_else(|| {
                missing_defect(
                    OP,
                    "the face is in no B-rep, though classification reads the faces of \
                     finished B-reps",
                )
            })?
            .tolerance()),
        _ => Err(wrong_target("handle does not name a face")),
    }
}

/// `pFace->GetSurface()` (dereferenced upstream).
fn face_surface<O: ClassObject>(g: &impl ClassGeometry<O>, f: O) -> Result<&Surface> {
    match entity_of(g, f, "unresolved face (SmFace::GetSurface)")? {
        (b, EntityRef::Face(f)) => crate::topology::face::p2::surface(b, f)?
            .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::FaceWithoutSurface)),
        _ => Err(wrong_target("handle does not name a face")),
    }
}

/// `pVertex->GetFaces(rFaces)`.
fn vertex_faces<O: ClassObject>(g: &impl ClassGeometry<O>, v: O) -> Result<Vec<O>> {
    match entity_of(g, v, "unresolved vertex (SmVertex::GetFaces)")? {
        (b, EntityRef::Vertex(v)) => topo_vertex::faces(b, v)?
            .into_iter()
            .map(|f| handle_in(g, b, EntityRef::Face(f)))
            .collect(),
        _ => Err(wrong_target("handle does not name a vertex")),
    }
}

/// `SM_SUCCESS == sm_ComputeFacePointClass(...)`: a failed projection is a classify
/// error upstream only warns about; unported callees and undefined behaviour
/// (invalid input) still propagate.
fn face_point_classified(r: Result<()>) -> Result<bool> {
    match r {
        Ok(()) => Ok(true),
        Err(e)
            if matches!(
                e,
                SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. }
            ) =>
        {
            Err(e)
        }
        Err(e) => Ok(ignored(Err::<(), _>(e))?.is_some()),
    }
}

/// `pEdge->GetVertex()` (dereferenced upstream).
fn edge_vertex<O: ClassObject>(g: &impl ClassGeometry<O>, e: O) -> Result<O> {
    match entity_of(g, e, "unresolved edge (SmEdge::GetVertex)")? {
        (b, EntityRef::Edge(e)) => {
            let v = topo_edge::vertex(b, e)?.ok_or_else(|| missing_defect(OP, EDGE_NO_VERTEX))?;
            handle_in(g, b, EntityRef::Vertex(v))
        }
        _ => Err(wrong_target("handle does not name an edge")),
    }
}

/// `pEdge->GetVertex()` and `pEdge->GetOtherVertex(that)` (both dereferenced
/// upstream).
fn edge_vertices<O: ClassObject>(g: &impl ClassGeometry<O>, e: O) -> Result<(O, O)> {
    match entity_of(g, e, "unresolved edge (SmEdge::GetVertex)")? {
        (b, EntityRef::Edge(e)) => {
            let v1 = topo_edge::vertex(b, e)?.ok_or_else(|| missing_defect(OP, EDGE_NO_VERTEX))?;
            let v2 = topo_edge::other_vertex(b, e, Some(v1))?
                .ok_or_else(|| missing_defect(OP, EDGE_NO_VERTEX))?;
            Ok((
                handle_in(g, b, EntityRef::Vertex(v1))?,
                handle_in(g, b, EntityRef::Vertex(v2))?,
            ))
        }
        _ => Err(wrong_target("handle does not name an edge")),
    }
}

/// Whether `point` lies outside the own zone of both end vertices of the
/// edge `pc` classifies to.
fn outside_end_vertices<O: ClassObject>(
    k: &Kernel,
    g: &impl ClassGeometry<O>,
    pc: &PointClassification<O>,
    point: Point3,
) -> Result<bool> {
    let edge = pc
        .object()
        .ok_or_else(|| missing_defect(OP, PC_NO_OBJECT))?;
    let (first, second) = edge_vertices(g, edge)?;
    for v in [first, second] {
        if vertex_point(g, v)?.distance(point) <= object_zone_tol_3d(k, g, Some(v))? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn interval_degenerate<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    ivl: &CurveInterval<O>,
) -> Result<bool> {
    let curve = cc
        .curve()
        .and_then(|o| geometry.curve(o))
        .ok_or_else(|| SolidError::intersect(OP, IntersectFailure::NoSourceCurve))?;
    let surface = cc
        .surface1()
        .map(|o| {
            geometry
                .surface(o)
                .ok_or_else(|| SolidError::invalid_input(OP, "surface handle does not resolve"))
        })
        .transpose()?;
    let tol = super::xsect_tol_2d_or_3d_for_classify_pair(
        k,
        curve,
        surface,
        ivl.min(),
        ivl.start.obj_zone_tol_3d(k, geometry)?,
        ivl.max(),
        ivl.end.obj_zone_tol_3d(k, geometry)?,
    )?;
    curve_is_degenerate(k, Some(curve), &ivl.interval, tol)
}

/// Squeezes out the smallest interval of `cc`, its status ignored as upstream; a squeeze that
/// leaves the number of intervals unchanged ends the homogenizing, with the squeeze's error
/// as its cause where it gave one.
fn squeeze_one<O: ClassObject>(cc: &mut CurveClassification<O>) -> Result<()> {
    let count = cc.size();
    let error = squeeze_out_smallest_interval(cc).err();
    if let Some(e) = &error {
        ignore_status(Err::<(), _>(e.clone()))?;
    }
    if cc.size() < count {
        return Ok(());
    }
    let failure = Failure::new(OP, IntersectFailure::SqueezeStalled);
    Err(match error {
        Some(e) => failure.caused_by(e),
        None => failure,
    }
    .into_error())
}

fn homogenize_boundaries<O: ClassObject>(
    k: &Kernel,
    access: &mut impl PointParams<O>,
    src: &CurveClassification<O>,
    dst: &mut CurveClassification<O>,
) -> Result<()> {
    let count = src.size();
    let mut last = BIG_DOUBLE;
    for index in 0..=count {
        if count == 0 {
            break;
        }
        let loc = point_class_loc_by_index(src, index)?;
        let pc = src.pc_at(loc)?;
        let ivl = src.at(loc.interval)?;
        let param = if loc.end == IntervalPosition::Start {
            ivl.min()
        } else {
            ivl.max()
        };
        let geometry = access.geometry();
        let point = classify_crv_loc_by_index(k, geometry, src, index)?;
        let tol = pc.obj_zone_tol_3d(k, geometry)?;
        let found = dst.find_interval(k, geometry, param, last, tol)?;
        // a found parameter is at an interval's start or end or inside one; find_interval
        // fails otherwise, so no `Outside` reaches here (rule 11)
        let mut pos = found.position;
        let mut force = false;
        if pos != IntervalPosition::Inside && found.end_dist_3d.abs() > point.scaled_zero() {
            let ivl = dst.at(found.index)?;
            let end = if pos == IntervalPosition::Start {
                &ivl.start
            } else {
                &ivl.end
            };
            let lower = if index > 0 {
                src.at(index - 1)?.mid.point_class()
            } else {
                Pc::Unknown
            };
            let upper = if index < count {
                src.at(index)?.mid.point_class()
            } else {
                Pc::Unknown
            };
            let up = (pos == IntervalPosition::Start && param < ivl.min())
                || (pos == IntervalPosition::End && param < ivl.max());
            // the source's piece between its boundary and the end it was found at
            let piece = if up { upper } else { lower };
            let same_class = ivl.mid.point_class() == end.point_class();
            // Not upstream (tangency-labs/solidcore#3700): a piece the source has inside its
            // object is kept too when its two ends are two points, farther apart than the
            // larger of their tolerances ("One point or two", docs/booleans.md), and the
            // boundary lies inside the interval found (so the forced insertion splits that
            // interval). The snap takes the boundary onto the end within the sum of the
            // tolerances, the squeeze that follows then drops the shortest interval, that
            // piece, and a crossing of a sliver face 7e-7 long between two of its edges
            // became a point at one end, while the faces beside it kept their curves' ends at
            // the other: the loop was left open between them.
            let inside_found = (pos == IntervalPosition::Start && param > ivl.min())
                || (pos == IntervalPosition::End && param < ivl.max());
            let two_points = same_class
                && inside_found
                && matches!(piece, Pc::Face | Pc::Edge)
                && found.end_dist_3d.abs() > tol.max(end.obj_zone_tol_3d(k, geometry)?);
            if same_class && (piece == Pc::Unknown || two_points) {
                pos = IntervalPosition::Inside;
                force = true;
            }
        }
        if pos == IntervalPosition::Inside {
            let mut new_pc = dst.at(found.index)?.mid;
            new_pc.set_pre_snap_param(param);
            new_pc.copy_sss_point(pc);
            if matches!(new_pc.point_class(), Pc::Face | Pc::Edge) {
                let point = classify_crv_loc_by_index(k, access.geometry(), src, index)?;
                // Ordinary projection failures turn the classification into UNKNOWN.
                match access.compute(k, &mut new_pc, point) {
                    Ok(()) => {}
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => new_pc.set_class_object(Pc::Unknown, None),
                }
            }
            if !dst.insert_point_class(k, access.geometry(), &new_pc, param, last, force)? {
                return Err(SolidError::intersect(
                    OP,
                    IntersectFailure::PointClassNotInserted,
                ));
            }
        }
        last = param;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::p2::Curve;
    use crate::curve::line::{BoundedLineOptions, Line};
    use crate::geom::extent1d::Extent1d;
    use crate::intersect::point_class::ClassObjectKind;
    use crate::math::Vec3;
    use crate::surface::surface::Surface;
    use crate::surface::volume::Volume;

    #[derive(Clone, Copy, PartialEq)]
    struct H;
    impl ClassObject for H {
        fn class_kind(&self) -> ClassObjectKind {
            ClassObjectKind::Curve
        }
    }
    struct G(Curve);
    impl ClassGeometry<H> for G {
        fn curve(&self, _: H) -> Option<&Curve> {
            Some(&self.0)
        }
        fn surface(&self, _: H) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: H) -> Option<&Volume> {
            None
        }
        fn point(&self, _: H) -> Option<Point3> {
            None
        }
    }
    fn setup() -> (Kernel, G, CurveClassification<H>) {
        let k = Kernel::default();
        let range = Extent1d::from_min_max(0.0, 1.0);
        let g = G(Curve::from(Line::bounded(
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            &range,
            &BoundedLineOptions::default(),
        )));
        let mut cc = CurveClassification::new(&k);
        cc.set_curve(Some(H), false);
        cc.set_size(&k, 1).unwrap();
        cc.at_mut(0).unwrap().set_interval(&range);
        (k, g, cc)
    }
    #[test]
    fn merge_tolerance_cannot_cover_the_full_edge() {
        let (k, g, _) = setup();
        let range = Extent1d::from_min_max(0.0, 1.0);
        // The line has exact length one. A tolerance of two provably covers
        // it; a tolerance of one quarter provably does not.
        assert!(refuse_covered_edge(&k, &g.0, &range, 0.25).is_ok());
        assert!(refuse_covered_edge(&k, &g.0, &range, 2.0)
            .unwrap_err()
            .is_edge_merge_overreach());
        assert!(refuse_covered_edge(&k, &g.0, &range, f64::NAN).is_err());
        // At zero length equality is exactly decidable, with no rounding band.
        let point = Extent1d::from_min_max(0.0, 0.0);
        assert!(refuse_covered_edge(&k, &g.0, &point, 0.0)
            .unwrap_err()
            .is_edge_merge_overreach());
    }

    /// Validity §8: a construction bounds its merge's growth, a gap at the bound is within
    /// it, and a gap with no certificate (a NaN) is past every bound. Imported data and a
    /// read-only adapter keep upstream's growth.
    #[test]
    fn a_bounded_merge_refuses_only_a_gap_past_its_bound() {
        assert!(gap_past_merge_bound(true, 2.0, 2.0).is_none());
        let over = gap_past_merge_bound(true, 2.5, 2.0).expect("a gap past the bound");
        assert!(matches!(
            over,
            BooleanFailure::EdgeMergeOverreaches { needed, limit }
                if needed == 2.5 && limit == 2.0
        ));
        assert!(gap_past_merge_bound(true, f64::NAN, 2.0).is_some());
        assert!(gap_past_merge_bound(false, 2.5, 2.0).is_none());
        assert!(gap_past_merge_bound(false, f64::NAN, 2.0).is_none());
    }

    #[test]
    fn full_interval_combines_all_three_classifications() {
        let (k, g, mut cc) = setup();
        let mut input = CurveInterval::with_interval(&k, &Extent1d::from_min_max(0.0, 1.0), None);
        input.start.set_class_object(Pc::Curve, Some(H));
        input.mid = input.start;
        input.end = input.start;
        input.start.set_t_param(0.125, false);
        input.mid.set_t_param(0.5, false);
        input.end.set_t_param(0.875, false);
        cc.insert_curve_interval(&k, &g, &input).unwrap();
        let got = cc.at(0).unwrap();
        assert_eq!(got.start.t_param(), 0.125);
        assert_eq!(got.mid.t_param(), 0.5);
        assert_eq!(got.end.t_param(), 0.875);
        assert_eq!(cc.size(), 1);
    }
    #[test]
    fn collapsed_interval_combines_start_then_end_and_preserves_sss() {
        let (k, g, mut cc) = setup();
        let mut input = CurveInterval::with_interval(&k, &Extent1d::from_min_max(0.0, 0.0), None);
        input.start.set_class_object(Pc::Curve, Some(H));
        input.start.set_t_param(0.25, false);
        input.end = input.start;
        input.end.set_t_param(0.75, false);
        input.end.set_sss_point(Vec3::new(2.0, 3.0, 4.0));
        cc.insert_curve_interval(&k, &g, &input).unwrap();
        let got = cc.at(0).unwrap();
        assert_eq!(got.start.t_param(), 0.25);
        assert_eq!(got.start.sss_point(), Vec3::new(2.0, 3.0, 4.0));
        assert_eq!(got.mid.point_class(), Pc::Unknown);
    }
    #[test]
    fn missing_curve_and_extreme_indices_return_errors() {
        let (k, g, mut cc) = setup();
        cc.set_curve(None, false);
        let input = CurveInterval::with_interval(&k, &Extent1d::from_min_max(0.25, 0.75), None);
        assert!(cc.insert_curve_interval(&k, &g, &input).is_err());
        assert!(cc.merge_interval(&k, &g, usize::MAX, false).is_err());
        assert!(matches!(
            cc.fix_end_point_class(&k, &g, usize::MAX, Vec3::ZERO),
            Err(SolidError::InvalidInput { .. })
        ));
    }
    /// An edge classification object that no adapter resolves to topology.
    #[derive(Clone, Copy, PartialEq, Debug)]
    struct Ed;
    impl ClassObject for Ed {
        fn class_kind(&self) -> ClassObjectKind {
            ClassObjectKind::Edge
        }
    }
    struct Ge(Curve);
    impl ClassGeometry<Ed> for Ge {
        fn grid_rail(&self) -> Option<Ed> {
            Some(Ed)
        }
        fn curve(&self, _: Ed) -> Option<&Curve> {
            Some(&self.0)
        }
        fn surface(&self, _: Ed) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: Ed) -> Option<&Volume> {
            None
        }
        fn point(&self, _: Ed) -> Option<Point3> {
            None
        }
    }

    /// A fillet end at its solved surface/surface/surface point, beside an interval that
    /// runs along an edge, is not open: the near-vertex snap never applies there, so the
    /// end's own edge is not asked for its vertices. Its edge resolves to no topology
    /// here, so reading them would fail the repair, as it did before the end's own-zone
    /// rule was limited to open ends.
    #[test]
    fn a_solved_fillet_end_beside_an_edge_run_reads_no_vertices() {
        let k = Kernel::default();
        let range = Extent1d::from_min_max(0.0, 1.0);
        let g = Ge(Curve::from(Line::bounded(
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            &range,
            &BoundedLineOptions::default(),
        )));
        let mut cc = CurveClassification::new(&k);
        cc.set_curve(Some(Ed), false);
        cc.set_fillet_data(None, true);
        cc.set_size(&k, 2).unwrap();
        cc.at_mut(0)
            .unwrap()
            .set_interval(&Extent1d::from_min_max(0.0, 0.5));
        cc.at_mut(1)
            .unwrap()
            .set_interval(&Extent1d::from_min_max(0.5, 1.0));
        cc.at_mut(0)
            .unwrap()
            .mid
            .set_class_object(Pc::Edge, Some(Ed));
        let point = Vec3::new(0.5, 0.0, 0.0);
        let end = &mut cc.at_mut(1).unwrap().start;
        end.set_class_object(Pc::Edge, Some(Ed));
        end.set_sss_point(point);
        assert!(cc.doing_fillets());
        let fixed = cc.fix_end_point_class(&k, &g, 1, point);
        assert!(matches!(fixed, Ok(false)));
        // the classification is as it was
        assert_eq!(cc.size(), 2);
        assert_eq!(cc.at(1).unwrap().start.point_class(), Pc::Edge);
    }

    /// A face classification object, for the WR-647 split of an F-F-F input.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Fc {
        A,
        B,
    }
    impl ClassObject for Fc {
        fn class_kind(&self) -> ClassObjectKind {
            ClassObjectKind::Face
        }
    }
    struct Gf(Curve);
    impl ClassGeometry<Fc> for Gf {
        fn curve(&self, _: Fc) -> Option<&Curve> {
            Some(&self.0)
        }
        fn surface(&self, _: Fc) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: Fc) -> Option<&Volume> {
            None
        }
        fn point(&self, _: Fc) -> Option<Point3> {
            None
        }
        fn topology_zone_tol_3d(&self, _: Fc) -> Option<f64> {
            Some(1e-6)
        }
    }

    /// WR-647: an F-F-F input over [0.25, 0.75] across [0, 0.5] and [0.5, 1], where the
    /// second interval's middle is already classified to another face. The split at the
    /// input's start is made; the split at its end is refused (the conflicting middle),
    /// so the part of [0.5, 1] beyond the input keeps its middle and end, and only its
    /// start (the shared boundary, which the input covers) takes the input's face.
    /// Upstream's combine labelled all of [0.5, 1], its end included, as on face A.
    #[test]
    fn fff_input_ending_inside_a_classified_interval_keeps_its_far_end() {
        let k = Kernel::default();
        let range = Extent1d::from_min_max(0.0, 1.0);
        let g = Gf(Curve::from(Line::bounded(
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            &range,
            &BoundedLineOptions::default(),
        )));
        let mut cc = CurveClassification::new(&k);
        cc.set_curve(Some(Fc::A), false);
        cc.set_size(&k, 2).unwrap();
        cc.at_mut(0)
            .unwrap()
            .set_interval(&Extent1d::from_min_max(0.0, 0.5));
        cc.at_mut(1)
            .unwrap()
            .set_interval(&Extent1d::from_min_max(0.5, 1.0));
        cc.at_mut(1)
            .unwrap()
            .mid
            .set_class_object(Pc::Face, Some(Fc::B));
        let mut input = CurveInterval::with_interval(&k, &Extent1d::from_min_max(0.25, 0.75), None);
        input.start.set_class_object(Pc::Face, Some(Fc::A));
        input.mid = input.start;
        input.end = input.start;
        cc.insert_curve_interval(&k, &g, &input).unwrap();
        assert_eq!(cc.size(), 3);
        let (first, run, rest) = (*cc.at(0).unwrap(), *cc.at(1).unwrap(), *cc.at(2).unwrap());
        assert_eq!(first.interval.max(), 0.25);
        assert_eq!(first.mid.point_class(), Pc::Unknown);
        assert_eq!((run.interval.min(), run.interval.max()), (0.25, 0.5));
        assert_eq!(run.start.object(), Some(Fc::A));
        assert_eq!(run.mid.object(), Some(Fc::A));
        assert_eq!(run.end.object(), Some(Fc::A));
        assert_eq!((rest.interval.min(), rest.interval.max()), (0.5, 1.0));
        assert_eq!(rest.start.object(), Some(Fc::A));
        assert_eq!(rest.mid.object(), Some(Fc::B));
        assert_eq!(rest.end.point_class(), Pc::Unknown);
    }

    /// WR-647: an F-F-F input over [0.25, 0.75] across the unclassified [0, 0.5] and
    /// [0.5, 1] splits both at the input's ends and labels exactly [0.25, 0.75]; the outer
    /// pieces keep their unknown middles and far ends. Upstream's combine labelled all of
    /// [0, 1] as on face A.
    #[test]
    fn fff_input_inside_two_intervals_labels_only_its_extent() {
        let k = Kernel::default();
        let range = Extent1d::from_min_max(0.0, 1.0);
        let g = Gf(Curve::from(Line::bounded(
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            &range,
            &BoundedLineOptions::default(),
        )));
        let mut cc = CurveClassification::new(&k);
        cc.set_curve(Some(Fc::A), false);
        cc.set_size(&k, 2).unwrap();
        cc.at_mut(0)
            .unwrap()
            .set_interval(&Extent1d::from_min_max(0.0, 0.5));
        cc.at_mut(1)
            .unwrap()
            .set_interval(&Extent1d::from_min_max(0.5, 1.0));
        let mut input = CurveInterval::with_interval(&k, &Extent1d::from_min_max(0.25, 0.75), None);
        input.start.set_class_object(Pc::Face, Some(Fc::A));
        input.mid = input.start;
        input.end = input.start;
        cc.insert_curve_interval(&k, &g, &input).unwrap();
        assert_eq!(cc.size(), 4);
        let got: Vec<_> = (0..4).map(|n| *cc.at(n).unwrap()).collect();
        let bounds: Vec<_> = got
            .iter()
            .map(|c| (c.interval.min(), c.interval.max()))
            .collect();
        assert_eq!(bounds, [(0.0, 0.25), (0.25, 0.5), (0.5, 0.75), (0.75, 1.0)]);
        assert_eq!(got[0].start.point_class(), Pc::Unknown);
        assert_eq!(got[0].mid.point_class(), Pc::Unknown);
        for inner in &got[1..3] {
            assert_eq!(inner.start.object(), Some(Fc::A));
            assert_eq!(inner.mid.object(), Some(Fc::A));
            assert_eq!(inner.end.object(), Some(Fc::A));
        }
        assert_eq!(got[3].mid.point_class(), Pc::Unknown);
        assert_eq!(got[3].end.point_class(), Pc::Unknown);
    }

    #[test]
    fn unclassified_merge_and_empty_homogenization_use_real_api() {
        let (k, g, mut cc) = setup();
        assert!(cc.merge_interval(&k, &g, 0, false).is_ok());
        let mut a = CurveClassification::<H>::new(&k);
        let mut b = CurveClassification::<H>::new(&k);
        assert!(a.homogenize(&k, &g, &mut b).is_ok());
    }
}
