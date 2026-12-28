//! Stitching coincident topology, part 2: the general stitch driver (`DoStitching`),
//! the goal-directed solid and shell stitches, the one-list vertex pairing and the
//! splitting of edges at nearby vertices.
//!
//! Upstream: `source/SMLib/src/SmStitch.cpp`, `source/SMLib/inc/SmStitch.h`.
//!
//! | Rust                                          | Upstream                                      |
//! |-----------------------------------------------|-----------------------------------------------|
//! | [`Stitch::do_stitching`], [`Stitching`], [`MinGapRequest`] | `SmStitch::DoStitching`          |
//! | [`stitch_into_solid`]                         | `SmStitch::StitchIntoSolid` (static)          |
//! | [`solid_stitch_start`]                        | `SmStitch::StitchIntoSolid` (its first lines) |
//! | [`stitch_into_shell`]                         | `SmStitch::StitchIntoShell` (static)          |
//! | [`Stitch::stitch_vertex_list`], [`VertexList`] | `SmStitch::StitchVertexPairs` (one-list overload) |
//! | [`Stitch::split_edges_with_vertices`], [`SplitEdges`] | `SmStitch::SplitEdgesWithVertices`    |
//!
//! Deviations:
//! - Out-params become return values. `DoStitching`'s optional `pdMinUnstitched*Gap`
//!   pointers are the [`MinGapRequest`] flags (a requested edge gap also widens the
//!   drop tolerance, as upstream); the gaps come back as `Some` when requested.
//!   Vertex and edge lists hold `Option` ids (upstream null entries). The one-list
//!   `StitchVertexPairs` is [`Stitch::stitch_vertex_list`] (Rust has no overloads; the
//!   two-list one is [`Stitch::stitch_vertex_pairs`]); its "added to, not reset"
//!   deleted-vertex and deleted-edge lists are returned fresh.
//! - `SmTemporaryChangeValue` on the B-rep's editing flag and the context's
//!   doing-Boolean flag is a save/restore around the body that also runs on errors.
//! - Bounds on input-driven loops (upstream has none): `DoStitching`'s per-vertex edge
//!   gluing rescans a vertex at most `edges + 2` times (each successful glue removes an
//!   edge); `StitchIntoSolid` / `StitchIntoShell` double the tolerance at most
//!   [`MAX_TOL_DOUBLINGS`] times (upstream never terminates from a zero tolerance,
//!   HANG-33/HANG-24);
//!   `SplitEdgesWithVertices` splits at most as many edges per vertex as the edge list
//!   held when that vertex started (a split puts the vertex at both new edge ends).
//!   Coupled fan orientation search (`balance`) explores at most [`MAX_BALANCE_STEPS`]
//!   search nodes once a full assignment has been recorded and checks cancellation.
//!   Past a bound the port returns [`SolidError::InvalidInput`].
//! - `DoStitching`'s edge gluing skips a lamina pair that crosses another lamina edge on
//!   the same curve round it, where each face there meets that curve once (`RadialGlue`;
//!   #2506, not upstream).
//! - On an edge shared by several sheets the manifold stitch
//!   takes the unambiguous joins first, then pairs the remaining edges consistently
//!   with the sides already connected and the balance of the other stretches (`Fan`).
//! - `DoStitching`'s edge gluing glues the pairs the caller asks for first
//!   ([`Stitch::join_first`], #38412, not upstream): none by default.
//! - `DoStitching`'s region nesting sets the void flags by nesting
//!   (`SM_VS_NESTEDSOLID`) where the faces came in loose (no region but the infinite
//!   one), no lamina edge is left, every shell is closed and there are more than two
//!   regions, so a cavity sewn from loose faces is a void; upstream only swaps the
//!   infinite region's flag (`SM_VS_INFINITEREGION_SWAP`) and leaves it solid (not
//!   upstream, WR-21540, as WR-569 for `StitchIntoSolid`).
//! - `DoStitching` collects the modified faces (`sModifiedFaces`) as upstream, though
//!   only commented-out code reads them; its `dMinEdgeLength` is dropped for the same
//!   reason (the lengths are still computed).
//! - `SmBrep::Notify(SM_NO_PRE_EDIT)` is `super::p1::brep_notify_pre_edit`
//!   (`topology::brep::p2::notify`), which still defers inside `topology.brep_p2`.
//!   This file's own stub returns [`SolidError::Unported`]: `CalculateBoundingBox`
//!   (`query.brep`). `FindAndSetInfiniteRegion` is `topology.brep_p5`'s.
//!   `DeleteFace` and `SqueezeEdge` are `topology.brep_p3`'s, notifying through the
//!   kernel context's callbacks; `GlueVertices`, `GlueEdgesGeneral` and
//!   `MakeVertexSplitEdge` (through [`super::p1::test_and_split_edge`]) defer only where their own
//!   units still do.

use std::collections::{BTreeMap, BTreeSet};

use super::p1::{
    sort_by_param, AdvancedStitch, DefaultStitchCallback, EdgeGlues, SplitReason, Stitch,
};
use super::parted::{face_pair, parameter_at};
use crate::curve::curve::Curve;
use crate::error::heal::HealFailure;
use crate::error::{ignore_status, ignored, EntityRef, Failure};
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::object::NotifyOperation;
use crate::geom::tol::{update_object_tolerance, within_contact_tol, zone_tol3d, TopologyToUpdate};
use crate::geom::tree::{NodeGeomType, Tree};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Vec3, BIG_DOUBLE, PI};
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::{self as qbrep, BoundingBoxOptions};
use crate::topology::brep::p1::{self as bp1, SetRegionVoidType};
use crate::topology::brep::p6::{every_shell_closed, InfiniteHalf};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p2::{evaluate_binormal_step_off, StepOffOptions};
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, FaceuseId, RegionId, ShellId, VertexId};
use crate::{Result, SolidError};

const OP: &str = "heal::stitch::p2";

/// How often `StitchIntoSolid` / `StitchIntoShell` may double the stitch tolerance
/// (doubling the smallest positive double reaches the largest in about 2100 steps).
pub const MAX_TOL_DOUBLINGS: u32 = 2200;

/// `smos_Max` of two doubles (`a > b ? a : b`).
fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `smos_Min` of two doubles (`a < b ? a : b`).
fn smos_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// A null pointer upstream dereferences (undefined behaviour there).
fn deref(what: &'static str) -> SolidError {
    SolidError::invalid_input(OP, what)
}

/// A defect ([`HealFailure::Defect`]) with the status `SM_ERR` of the `SE(SM_ERR)` it
/// replaces.
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    Failure::new(OP, HealFailure::Defect { why }).into_error()
}

/// The edge's curve; upstream dereferences a null curve pointer.
fn curve_of(b: &Brep, e: EdgeId) -> Result<&Curve> {
    edge::curve(b, e)?.ok_or_else(|| deref("edge without curve"))
}

/// The tangent of an `Evaluate(t, 1, ..)` result.
fn tangent(pv: &[Vec3]) -> Result<Vec3> {
    pv.get(1).copied().ok_or_else(|| {
        defect(
            "the curve's evaluation returned no first derivative, though an evaluation \
             that succeeds returns the point and each derivative asked for",
        )
    })
}

fn set_none<T>(list: &mut [Option<T>], i: usize) -> Result<()> {
    *list
        .get_mut(i)
        .ok_or_else(|| SolidError::invalid_input(OP, "index outside the list"))? = None;
    Ok(())
}

fn at<T: Copy>(list: &[T], i: usize) -> Result<T> {
    list.get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP, "index outside the list"))
}

/// (not upstream, #2506) A lamina edge pair the edge gluing is about to glue, seen round
/// the curve they share: more than two lamina edges lie on one curve where several faces
/// end on a common line, such as the side faces of a sweep at a corner its profile passes
/// twice. Upstream glues the first pair that matches in the vertex's edge order, so the
/// input order decided whether the glued edges cross. Each face leaves the line
/// in its own direction (its binormal into the face), so the faces have an order round
/// the line. Gluing two faces with another face between them on both sides makes the
/// glued edge cross the edge the others are glued into: each face's outer side then
/// carries on into the next face's inner side, and the closed shell bounds no region.
/// Gluing faces next to each other round the line never crosses. The order holds only
/// for faces that each meet the line once: a face meeting it twice (a periodic face's
/// seam, or a sliver whose two sides lie within the tolerance) leaves it in two
/// directions, and gluing its two edges closes or collapses that face rather than
/// joining two faces across the line. Where any face there meets it twice, the radial
/// order says nothing about the pairing, and the gluing is upstream's. Faces tangent at the
/// line are put in order where they have parted ([`Self::parted_ways`]).
///
/// Where walls that touch along the line are all cut there, two ways to glue them cross nothing,
/// and [`Self::other_way_is_right`] tells which one is taken.
pub(super) struct RadialGlue {
    /// The point of the first edge where the pair was compared (its mid point).
    point: crate::math::Point3,
    /// The first edge's tangent there.
    axis: Vec3,
    /// The stitch tolerance (`Stitch::stitch_tol_3d`), the floor of every pair's gluing
    /// tolerance.
    tolerance: f64,
    /// Whether to ignore the individual edge tolerances.
    strict: bool,
    /// `Stitch::fast_edge_compare`: whether the coincidence test stops at five samples.
    fast: bool,
}

/// The sine up to which [`RadialGlue`] takes two faces as tangent at the line.
const TANGENT: f64 = 1e-3;

impl RadialGlue {
    /// The seam of edge `e`, seen at its curve parameter `t`, for [`Self::coincident`].
    pub(super) fn at(k: &Kernel, b: &Brep, e: EdgeId, t: f64, tolerance: f64) -> Result<Self> {
        let pv = curve_of(b, e)?.evaluate(k, t, 1, true, true)?;
        let point = curve_of(b, e)?.evaluate_point(k, t)?;
        Ok(Self {
            point,
            axis: tangent(&pv)?,
            tolerance,
            strict: false,
            fast: true,
        })
    }

    /// Whether two faces on `edge` continue to another common vertex, where
    /// joins across split stretches have to agree.
    fn continues(b: &Brep, edge: EdgeId, faces: &[FaceId]) -> Result<bool> {
        let (Some(a), Some(z)) = edge::start_end_vertices(b, edge)? else {
            return Ok(false);
        };
        if a == z {
            return Ok(false);
        }
        for v in [a, z] {
            let mut seen = BTreeMap::new();
            for &face in faces {
                for e in vertex::edges(b, v, Some(face))? {
                    if let Some(next) = edge::other_vertex(b, e, Some(v))? {
                        if next != a && next != z && *seen.entry(next).or_insert(face) != face {
                            return Ok(true);
                        }
                    }
                }
            }
        }
        Ok(false)
    }

    /// Four or more rims can close separate shells or pair independent
    /// sheets even on an unsplit edge. Three rims allow just one join.
    /// Leave that choice to the ordinary radial pass unless two faces
    /// continue to another common vertex, where the joins have to agree
    /// across stretches.
    fn needs_pairing(b: &Brep, edge: EdgeId, faces: &[FaceId]) -> Result<(bool, bool)> {
        let (Some(a), Some(z)) = edge::start_end_vertices(b, edge)? else {
            return Ok((false, false));
        };
        if a == z {
            return Ok((false, false));
        }
        let continues = Self::continues(b, edge, faces)?;
        Ok((continues || faces.len() >= 4, continues))
    }

    /// The other coincident lamina edges, excluding seams and slivers where
    /// a face occurs twice and there is no radial order.
    fn neighbors(
        &self,
        k: &mut Kernel,
        b: &Brep,
        first: (EdgeId, f64),
        second: EdgeId,
        others: &[EdgeId],
    ) -> Result<Vec<(EdgeId, f64)>> {
        let mut on_curve = Vec::new();
        for &o in others {
            if let Some(t) = self.coincident(k, b, first, o)? {
                on_curve.push((o, t));
            }
        }
        if on_curve.is_empty() {
            return Ok(Vec::new());
        }
        let mut faces = Vec::new();
        for e in [first.0, second]
            .into_iter()
            .chain(on_curve.iter().map(|&(o, _)| o))
        {
            for f in edge::faces(b, e, None)? {
                if faces.contains(&f) {
                    return Ok(Vec::new());
                }
                faces.push(f);
            }
        }
        Ok(on_curve)
    }

    /// Whether gluing `first` to `second` is the wrong one of two ways
    /// ([`Self::other_way_is_right`]) or (each edge with its curve parameter at
    /// [`Self::point`]) leaves one of the `others` lamina edges on the same curve
    /// between their faces on each side round the curve. Edges in `others` that are not
    /// coincident with `first` ([`Self::coincident`]) are not on it and are left out;
    /// with none left the pair is the only one there and does not cross. Nor does it
    /// when two of the edges on the curve belong to one face (see [`RadialGlue`]).
    fn crosses(
        &self,
        k: &mut Kernel,
        b: &mut Brep,
        first: (EdgeId, f64),
        second: (EdgeId, f64),
        others: &[EdgeId],
    ) -> Result<bool> {
        let on_curve = self.neighbors(k, b, first, second.0, others)?;
        if on_curve.is_empty() {
            return Ok(false);
        }
        let axis = self.axis.unitize()?;
        let mut edges = vec![first, second];
        edges.extend(on_curve);
        let mut ways = Vec::new();
        for &at in &edges {
            ways.push(Self::into_face(k, b, at)?.project_to_plane(axis));
        }
        let parted = self.parted_ways(k, b, axis, &edges, &ways)?;
        if Self::other_way_is_right(axis, &ways, parted.as_deref()) {
            return Ok(true);
        }
        if let Some(parted) = parted {
            ways = parted;
        }
        let Some((&start, others)) = ways.split_first() else {
            return Ok(false);
        };
        let side = axis.cross(start);
        // the angle round the axis from the first face to each other, the second's first
        let mut angles = others.iter().map(|w| {
            let a = det::atan2(w.dot(side), w.dot(start));
            if a < 0.0 {
                a + 2.0 * PI
            } else {
                a
            }
        });
        let to_second = angles.next().unwrap_or(0.0);
        let (mut inside, mut outside) = (false, false);
        for a in angles {
            inside |= a > 0.0 && a < to_second;
            outside |= a > to_second;
        }
        Ok(inside && outside)
    }

    /// Whether the pair, the first two of `ways` (the directions from the edges into their faces),
    /// is not to be glued because its faces belong with others there. `parted` are the ways read
    /// where tangent faces have parted ([`Self::parted_ways`]).
    ///
    /// Two round walls that touch along a line, each cut there, leave it in two directions, one of
    /// each wall in either. Gluing each wall to its own other half crosses nothing, and nor does
    /// gluing one wall to the other, round the wedge of no angle between them:
    ///
    /// - The walls of two holes side by side bend apart. Each goes on as itself: a hole glued to
    ///   the next one has no wall of its own, and a shell cannot offset the wedge.
    /// - The walls of a disc and a bore that touches it from inside bend the same way, one inside
    ///   the other. They are glued to each other, which makes the ring's outline one loop, open
    ///   there: with each glued to itself its end faces can't be moved.
    ///
    /// A flat wall counts as bending apart from a round one.
    fn other_way_is_right(axis: Vec3, ways: &[Vec3], parted: Option<&[Vec3]>) -> bool {
        let [first, second, others @ ..] = ways else {
            return false;
        };
        let in_line =
            |a: &Vec3, c: &Vec3| a.cross(*c).length() <= TANGENT * a.length() * c.length();
        // how far each face has bent from its direction at the line, to one side of the first's
        let across = axis.cross(*first);
        let bent = |i: usize| parted.and_then(|p| p.get(i)).map_or(0.0, |p| p.dot(across));
        let nested = |i: usize, j: usize| {
            let (a, c) = (bent(i), bent(j));
            a * c > 0.0 && a.abs().min(c.abs()) > crate::math::EFF_ZERO_SQRT * a.abs().max(c.abs())
        };
        if !in_line(first, second) {
            return false;
        }
        if first.dot(*second) > 0.0 {
            let goes_on = |w: &Vec3| others.iter().any(|o| w.dot(*o) < 0.0 && in_line(w, o));
            return !nested(0, 1) && goes_on(first) && goes_on(second);
        }
        let has_another_round_it = |i: usize, w: &Vec3| {
            (2..)
                .zip(others)
                .any(|(j, o)| w.dot(*o) > 0.0 && in_line(w, o) && nested(i, j))
        };
        has_another_round_it(0, first) && has_another_round_it(1, second)
    }

    /// The directions from the edges into their faces, read where faces tangent at the edges have
    /// parted; `None` where none of `ways`, the directions at the edges, are tangent, or no step
    /// shows the tangent ones apart.
    ///
    /// The walls of two round holes that touch leave their common line in one direction, and
    /// rounding alone puts one before the other there. They bend apart: a step `h` into them they
    /// are `k h^2 / 2` apart, `k` how much more the one bends than the other, and the points there
    /// give the order. The step grows from the tolerance until each such pair is further apart
    /// than the edges may be, and stops where it leaves a face.
    fn parted_ways(
        &self,
        k: &mut Kernel,
        b: &mut Brep,
        axis: Vec3,
        edges: &[(EdgeId, f64)],
        ways: &[Vec3],
    ) -> Result<Option<Vec<Vec3>>> {
        const ROUNDS: u32 = 40;
        let mut tangent = Vec::new();
        for (i, a) in ways.iter().enumerate() {
            for (j, c) in ways.iter().enumerate().skip(i + 1) {
                if a.dot(*c) > 0.0 && a.cross(*c).length() <= TANGENT * a.length() * c.length() {
                    tangent.push((i, j));
                }
            }
        }
        if tangent.is_empty() {
            return Ok(None);
        }
        let mut step = 2.0 * self.tolerance;
        for _ in 0..ROUNDS {
            let mut stepped = Vec::new();
            for &(e, t) in edges {
                let eu = edge::edgeuses(b, e, None, None)?
                    .first()
                    .copied()
                    .ok_or_else(|| deref("lamina edge without edge use"))?;
                let from = curve_of(b, e)?.evaluate_point(k, t)?;
                match evaluate_binormal_step_off(k, b, eu, t, step, &StepOffOptions::default()) {
                    Ok(at) => stepped.push((at.point - from).project_to_plane(axis)),
                    Err(err) if err.is_unported_or_cancelled() => return Err(err),
                    Err(_) => return Ok(None),
                }
            }
            let parted = tangent.iter().all(|&(i, j)| {
                stepped
                    .get(i)
                    .zip(stepped.get(j))
                    .is_some_and(|(a, c)| (*a - *c).length() > 2.0 * self.tolerance)
            });
            if parted {
                return Ok(Some(stepped));
            }
            step *= 2.0;
        }
        Ok(None)
    }

    /// The parameter of `o`'s curve at [`Self::point`] when `o` is coincident with the
    /// first edge `e` (curve parameter `t` there) by the edge gluing's own test, at the
    /// tolerance the gluing takes for `e` and `o` (the larger of [`Self::tolerance`] and
    /// their edges' summed tolerances): its curve passes the point within that tolerance
    /// and, unless both are lines between the same vertices, stays within it over the
    /// whole edge (five samples, then the precise distance unless [`Self::fast`]). A
    /// curve that only touches `e`'s at the point is not on it.
    pub(super) fn coincident(
        &self,
        k: &Kernel,
        b: &Brep,
        (e, t): (EdgeId, f64),
        o: EdgeId,
    ) -> Result<Option<f64>> {
        let tol = if self.strict {
            self.tolerance
        } else {
            smos_max(
                self.tolerance,
                edge::tolerance(b, o)? + edge::tolerance(b, e)?,
            )
        };
        let o_ivl = edge::interval(b, o)?;
        let o_curve = curve_of(b, o)?;
        let dropped = match o_curve.drop_point(
            k,
            &o_ivl,
            self.point,
            None,
            tol,
            Some(o_ivl.mid()),
            SolverOperation::Minimize,
        ) {
            Ok(d) if d.success && d.distance <= tol => d,
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            // no drop point within the tolerance: not on the curve
            Ok(_) | Err(_) => return Ok(None),
        };
        let e_ivl = edge::interval(b, e)?;
        let e_curve = curve_of(b, e)?;
        if e_curve.degree()? == 1
            && e_curve.number_natural_knots(k)? == 4
            && o_curve.degree()? == 1
            && o_curve.number_natural_knots(k)? == 4
        {
            return Ok(Some(dropped.parameter));
        }
        let (mut o_start, mut o_end) = (o_ivl.min(), o_ivl.max());
        let pv = e_curve.evaluate(k, t, 1, true, true)?;
        let pv_o = o_curve.evaluate(k, dropped.parameter, 1, true, true)?;
        if tangent(&pv)?.dot(tangent(&pv_o)?) < 0.0 {
            core::mem::swap(&mut o_start, &mut o_end);
        }
        let samples: &[u64] = if self.fast { &[5] } else { &[5, 0] };
        for &n in samples {
            let d = e_curve
                .curve_max_distance_between(k, &e_ivl, o_curve, o_start, o_end, n, Some(tol))?
                .distance;
            if d > tol {
                return Ok(None);
            }
        }
        Ok(Some(dropped.parameter))
    }

    /// The direction a lamina edge's face leaves the edge at a curve parameter: the
    /// binormal of the edge's first edge use, which points into the face whichever face
    /// use it is in. Not the direction an edge leaves a vertex in
    /// ([`crate::query::edge_turn::leaving`]): this one is across the edge, into its face.
    fn into_face(k: &Kernel, b: &mut Brep, (e, t): (EdgeId, f64)) -> Result<Vec3> {
        let eu = edge::edgeuses(b, e, None, None)?
            .first()
            .copied()
            .ok_or_else(|| deref("lamina edge without edge use"))?;
        Ok(evaluate_binormal(k, b, eu, t, true, &BinormalOptions::default())?.binormal)
    }
}

/// Stitch's coincidence test for sewn edges with common end vertices.
/// Different arcs can share both vertices without sharing a seam.
pub(crate) fn same_seam(k: &Kernel, b: &Brep, e: EdgeId, other: EdgeId) -> Result<bool> {
    let t = edge::interval(b, e)?.mid();
    let pv = curve_of(b, e)?.evaluate(k, t, 1, true, true)?;
    let probe = RadialGlue {
        point: *pv.first().ok_or_else(|| deref("missing point"))?,
        axis: tangent(&pv)?,
        tolerance: b.tolerance(),
        strict: false,
        fast: true,
    };
    Ok(probe.coincident(k, b, (e, t), other)?.is_some())
}

/// Whether two of `faces` meeting along `edge` continue past one of its
/// endpoints to another common vertex, coupling stretches across a split.
pub(crate) fn seam_continues(b: &Brep, edge: EdgeId, faces: &[FaceId]) -> Result<bool> {
    RadialGlue::continues(b, edge, faces)
}

/// A connected component of the pairwise coincidence graph. Its members
/// share endpoints but need not all be within tolerance of one another.
struct Fan {
    vertex: VertexId,
    point: Vec3,
    continues: bool,
    members: Vec<Member>,
}

struct Member {
    inward: Vec3,
    edge: EdgeId,
    /// Face use traversing the boundary from the common vertex.
    side: FaceuseId,
    partners: Vec<EdgeId>,
}

/// A rim in the section normal to the seam. The transverse chord
/// records how far a curved wall turns away from its initial direction.
#[derive(Clone, Copy)]
struct SectionRay {
    inward: Vec3,
    chord: Vec3,
    span: f64,
}

impl SectionRay {
    /// Stitch has no requested thickness. Compare offsets as fractions
    /// of the shorter transverse span. A tangent mitre at angle θ reaches
    /// d/sin(θ/2) from the seam. Stop distinguishing ranges when the
    /// summed reaches of all sectors would exhaust a unit span. This
    /// gives every pairing the same budget, in either radial order.
    fn fan_range(rays: &[Self]) -> f64 {
        let reach: f64 = rays
            .iter()
            .zip(rays.iter().cycle().skip(1))
            .map(|(a, b)| {
                2.0 / (a.inward - b.inward)
                    .length()
                    .max(crate::math::EFF_ZERO_RAD)
            })
            .sum();
        1.0 / reach
    }

    // Both offsets per unit span and chords of unit directions are
    // dimensionless. Resolve them to the same angular precision.
    fn range_key(fraction: f64) -> i64 {
        (fraction / crate::math::EFF_ZERO_RAD).round() as i64
    }

    fn bends(self) -> bool {
        (self.inward - self.chord).length() > crate::math::EFF_ZERO_RAD
    }

    /// For circular sections the offset radii are 1/x - d and 1/y - d
    /// with signed curvatures x and y into the sector. At tangency,
    /// 2xy d² - 2(x+y)d + 1-cos θ = 0. Reversing the offset negates
    /// x+y. Rationalising the nearer root on either side gives the
    /// larger denominator |x+y| + |x a + y b| for unit tangents a,b.
    fn mitre_range(self, other: Self, full: f64) -> f64 {
        let (a, b) = (self, other);
        let tol = crate::math::EFF_ZERO_RAD;
        let cross = a.inward.cross(b.inward);
        let sin = cross.length();
        let span = a.span.min(b.span);
        // Parallel rays in the same direction enclose no sector.
        // Opposite rays continue smoothly through the seam.
        if sin <= tol && a.inward.dot(b.inward) > 0.0 {
            return 0.0;
        }
        if sin <= tol || span <= 0.0 || (!a.bends() && !b.bends()) {
            return full;
        }
        let axis = cross * (1.0 / sin);
        let na = axis.cross(a.inward);
        let nb = b.inward.cross(axis);
        // With endpoint p and unit normal n, curvature is 2 n·p/|p|².
        // Measure lengths in units of the shorter chord throughout.
        let x = 2.0 * na.dot(a.chord) * (span / a.span);
        let y = 2.0 * nb.dot(b.chord) * (span / b.span);
        let rate = (x + y).abs() + (a.inward * x + b.inward * y).length();
        let range = if rate > 0.0 {
            (a.inward - b.inward).length_squared() / (2.0 * rate)
        } else {
            full
        };
        // Substitute the offset tip p + d(n - kp) in the other circle.
        // The quadratic terms cancel. A negative derivative along the
        // tip tangent selects the returning intersection. It enters the
        // common trim at the later of the two tip events.
        let entry = |r: Self, n: Vec3, m: Vec3, k: f64, l: f64| {
            let p = r.chord * (r.span / span);
            let tangent = r.chord * (2.0 * r.inward.dot(r.chord)) - r.inward;
            let gap = m.dot(p) - l * p.length_squared() / 2.0;
            let rate = 1.0 - m.dot(n - p * k) - k * l * p.length_squared() / 2.0;
            if (m - p * l).dot(tangent) < -tol && rate > 0.0 {
                gap.max(0.0) / rate
            } else {
                full
            }
        };
        let second = entry(a, na, nb, x, y).max(entry(b, nb, na, y, x));
        full.min(range).min(second)
    }

    /// For unit binormals the chord is 2 sin(theta/2). The mitre
    /// travels two offsets divided by that chord. Opposite directions
    /// are a flat continuation, with no extra reach.
    fn opening(self, other: Self) -> f64 {
        let (a, b) = (self.inward, other.inward);
        let bisector = (a + b).length();
        let tol = crate::math::EFF_ZERO_RAD;
        if bisector <= tol {
            return 2.0;
        }
        let gap = (a - b).length();
        // When both walls bend into the gap, budget half the angle
        // for each, up to the bisector. Its chord is 2 sin(theta/4).
        // Using the gap between the far chords instead would let a
        // change of trim length close or reopen the same corner.
        let cross = a.cross(b);
        let turn = tol * cross.length();
        if a.cross(self.chord).dot(cross) > turn && other.chord.cross(b).dot(cross) > turn {
            gap / crate::geom::vector3d::sqrt(2.0 + bisector)
        } else {
            gap
        }
    }
}

fn compare_xyz(a: Vec3, b: Vec3) -> core::cmp::Ordering {
    a.x.total_cmp(&b.x)
        .then(a.y.total_cmp(&b.y))
        .then(a.z.total_cmp(&b.z))
}

impl Fan {
    /// At an end of this stretch a seam can run on with fewer faces.
    /// Its two faces already belong to the same sheet. Joining either to
    /// a different rim here would bring that sheet back onto itself.
    /// If only one rim continues, prefer a smooth continuation across it.
    fn continuation(&self, k: &Kernel, b: &Brep) -> Result<Option<[EdgeId; 2]>> {
        let mut smooth = None;
        for m in &self.members {
            let face = eu1::faceuse_face(b, m.side)?.ok_or_else(|| deref("missing face"))?;
            for v in edge::vertices(b, m.edge, None)?.into_iter().flatten() {
                for next in vertex::edges(b, v, Some(face))? {
                    if next == m.edge
                        || !crate::query::edge_turn::turn_at(k, b, m.edge, next, v)?
                            .is_some_and(|turn| turn <= crate::math::EFF_ZERO_RAD)
                    {
                        continue;
                    }
                    let faces = edge::faces(b, next, None)?;
                    for other in self.members.iter().filter(|o| o.edge != m.edge) {
                        if edge::is_manifold(b, next)?
                            && eu1::faceuse_face(b, other.side)?.is_some_and(|f| faces.contains(&f))
                        {
                            return Ok(Some([m.edge, other.edge]));
                        }
                        if edge::is_lamina(b, next)?
                            && (m.inward + other.inward).length() <= crate::math::EFF_ZERO_RAD
                        {
                            smooth = Some([m.edge, other.edge]);
                        }
                    }
                }
            }
        }
        Ok(smooth)
    }

    /// A single projecting rim fixes the end of the common stretch.
    /// Otherwise any rim can serve as the angular origin, since the
    /// score visits every cyclic pairing. Coupled sheets and multiple
    /// projections still need the general orientation pass.
    fn radial_start(
        &self,
        k: &Kernel,
        b: &Brep,
        independent: bool,
    ) -> Result<Option<(EdgeId, Option<VertexId>)>> {
        let mut projection = None;
        for m in &self.members {
            let face = eu1::faceuse_face(b, m.side)?.ok_or_else(|| deref("missing face"))?;
            if !face_is_lamina(b, face)? {
                return Ok(None);
            }
            for v in edge::vertices(b, m.edge, None)?.into_iter().flatten() {
                for next in vertex::edges(b, v, Some(face))? {
                    if next != m.edge
                        && crate::query::edge_turn::turn_at(k, b, m.edge, next, v)?
                            .is_some_and(|turn| turn <= crate::math::EFF_ZERO_RAD)
                        && projection.replace((m.edge, Some(v))).is_some()
                    {
                        return Ok(None);
                    }
                }
            }
        }
        if projection.is_some() || !independent {
            return Ok(projection);
        }
        Ok(self.members.first().map(|m| (m.edge, None)))
    }

    /// On a straight seam take the transverse chord at the common end.
    /// On a turn the section rotates with the seam, so use the inward
    /// direction at the common station and only the length at the end.
    fn section_ray(b: &Brep, m: &Member, v: VertexId, axis: Option<Vec3>) -> Result<SectionRay> {
        let inward = m.inward;
        let face = eu1::faceuse_face(b, m.side)?.ok_or_else(|| deref("missing face"))?;
        for e in vertex::edges(b, v, Some(face))? {
            if e == m.edge {
                continue;
            }
            if let Some(w) = edge::other_vertex(b, e, Some(v))? {
                let delta = vertex::point(b, w)? - vertex::point(b, v)?;
                let chord = axis.map_or(delta, |a| delta.project_to_plane(a));
                let span = chord.length();
                if span > b.tolerance() {
                    let chord = if axis.is_some() {
                        chord.unitize()?
                    } else {
                        inward
                    };
                    return Ok(SectionRay {
                        inward,
                        chord,
                        span,
                    });
                }
            }
        }
        Ok(SectionRay {
            inward,
            chord: inward,
            span: 0.0,
        })
    }

    /// Pair consecutive rims on either side of the projecting rim's
    /// partner. The first and last choices give the two cyclic pairings.
    /// An interior partner can avoid tight corners in both of them, and
    /// leaves no crossing if both sides contain an even number of rims.
    ///
    /// A mitre reaches 2d/opening. If an interior choice reaches
    /// beyond two offsets, require it to improve the two-sided range
    /// of both end choices before letting it span other rims. Among
    /// eligible choices maximise the least range within two fan
    /// offsets of the seam, then the opening and finally proximity.
    fn step_partner(start: SectionRay, rest: &[SectionRay], full: f64) -> usize {
        let room = |a: SectionRay, b: SectionRay| (a.opening(b).min(1.0), a.mitre_range(b, full));
        let gaps = rest
            .iter()
            .zip(rest.iter().skip(1))
            .map(|(&a, &b)| room(a, b));
        // Before the partner take gaps 0, 2, ... and after it take
        // gaps ..., 3, 1 from the other end. Each gap is read once.
        let mut scores: Vec<_> = rest.iter().step_by(2).map(|&m| room(start, m)).collect();
        let combine = |(a, u): (f64, f64), (b, v): (f64, f64)| (a.min(b), u.min(v));
        let mut left = (1.0, full);
        for (score, gap) in scores.iter_mut().skip(1).zip(gaps.clone().step_by(2)) {
            left = combine(left, gap);
            *score = combine(*score, left);
        }
        let mut right = (1.0, full);
        for (score, gap) in scores.iter_mut().rev().skip(1).zip(gaps.rev().step_by(2)) {
            right = combine(right, gap);
            *score = combine(*score, right);
        }

        let end_range = scores
            .first()
            .zip(scores.last())
            .map_or(0, |(a, b)| SectionRay::range_key(a.1.max(b.1)));
        let last = rest.len().saturating_sub(1);
        rest.iter()
            .enumerate()
            .step_by(2)
            .zip(scores)
            .filter(|&((i, _), (opening, range))| {
                i == 0
                    || i == last
                    || opening + crate::math::EFF_ZERO_RAD >= 1.0
                    || SectionRay::range_key(range) > end_range
            })
            .max_by_key(|&((i, m), (opening, range))| {
                let gap = (start.inward - m.inward).length();
                (
                    SectionRay::range_key(range.min(full * opening)),
                    SectionRay::range_key(opening),
                    core::cmp::Reverse(SectionRay::range_key(gap)),
                    core::cmp::Reverse(i),
                )
            })
            .map_or(0, |((i, _), _)| i)
    }

    /// Start at each rim in turn. On an odd fan the preceding rim
    /// stays free. On an even fan this visits the two alternating
    /// pairings with every possible cyclic origin.
    ///
    /// Maximise the least range before tangency on either side or a
    /// second meeting in both trims. Prefer disjoint sectors, then
    /// consecutive pairs over a nested join. Compare the least opening
    /// next, with straight pairs exempt if the projecting rim stays
    /// whole. The final shape key is independent of traversal order.
    fn cyclic_start(
        rays: &[SectionRay],
        axis: Vec3,
        stepped: bool,
        linear_tol: f64,
        full: f64,
    ) -> (usize, bool) {
        let n = rays.len();
        let angle = SectionRay::range_key;
        let even_curved = !stepped && n & 1 == 0 && rays.iter().any(|r| r.bends());
        let corner = |a: SectionRay, b: SectionRay| {
            let key = |r: SectionRay| {
                (
                    angle((r.inward - r.chord).length()),
                    (r.span / linear_tol).round() as i64,
                )
            };
            let (u, v) = (key(a), key(b));
            let shape = (angle((a.inward - b.inward).length()), u.min(v), u.max(v));
            let reflex = axis.dot(a.inward.cross(b.inward)) < -crate::math::EFF_ZERO_RAD;
            let mitre = angle(a.mitre_range(b, full));
            (a.opening(b), a.bends() || b.bends(), shape, !reflex, mitre)
        };
        // In addition to consecutive pairs AB CD consider AD BC.
        // This leaves every remaining sector untouched. The outer
        // join can carry a returning arc past a tight neighbour.
        let gaps = |skip| {
            rays.iter()
                .zip(rays.iter().cycle().skip(skip))
                .map(|(&a, &b)| corner(a, b))
                .collect::<Vec<_>>()
        };
        let adjacent = gaps(1);
        let budget = angle(full);
        let nested = if even_curved && n >= 6 && adjacent.iter().any(|g| g.4 != budget) {
            gaps(3)
        } else {
            Vec::new()
        };
        let choices = adjacent
            .iter()
            .enumerate()
            .map(|(i, _)| (i, None))
            .chain(nested.iter().enumerate().map(|(i, g)| (i, Some(g))));
        let cycle = |(start, outer): (usize, Option<_>)| {
            let skip = if outer.is_some() { 4 } else { 0 };
            let around = adjacent.iter().enumerate().cycle().skip(start);
            outer
                .into_iter()
                .map(move |g| (start, g))
                .chain(around.clone().skip(1).take(usize::from(skip > 0)))
                .chain(
                    around
                        .skip(skip)
                        .take(n.saturating_sub(skip + 1))
                        .step_by(2),
                )
        };
        let score = |choice: (usize, Option<_>)| {
            let (start, outer) = choice;
            // Leaving the projecting rim whole avoids terminating a
            // mitre partway along it. Straight rims cannot bend back.
            let whole = stepped && start == 1;
            let mut least = if stepped || outer.is_some() {
                1.0_f64
            } else {
                2.0
            };
            let mut partner = 0;
            let mut disjoint = outer.is_none();
            let mut mitre = budget;
            for (i, &(opening, bends, shape, separate, room)) in cycle(choice) {
                disjoint &= separate;
                mitre = mitre.min(room);
                if !whole || bends {
                    least = least.min(opening);
                }
                if stepped && (i == 0 || i + 1 == n) {
                    partner = shape.0;
                }
            }
            // For equally open nested choices prefer the straighter
            // outer join, which reaches less far into the inner sector.
            let bridge = outer.map_or(0, |g| (g.2).0);
            (
                mitre,
                disjoint,
                outer.is_none(),
                angle(least),
                bridge,
                whole,
                core::cmp::Reverse(partner),
            )
        };
        // Each pair is unordered, as is the set of pairs. Reversing
        // the walk changes neither, even with mixed boundary senses.
        let shape = |choice| {
            let mut pairs: Vec<_> = cycle(choice).map(|(_, g)| g.2).collect();
            pairs.sort_unstable();
            pairs
        };
        choices
            .max_by(|&a, &b| {
                score(a)
                    .cmp(&score(b))
                    .then_with(|| shape(a).cmp(&shape(b)))
            })
            .map_or((0, false), |(i, outer)| (i, outer.is_some()))
    }

    fn pair_around(
        mut self,
        k: &Kernel,
        b: &Brep,
        (rim, end): (EdgeId, Option<VertexId>),
        out: &mut Vec<Self>,
    ) -> Result<()> {
        let start = self
            .members
            .iter()
            .find(|m| m.edge == rim)
            .ok_or_else(|| deref("missing fan rim"))?
            .inward;
        let curve = curve_of(b, rim)?;
        let axis = tangent(&curve.evaluate(k, edge::interval(b, rim)?.mid(), 1, true, true)?)?
            .unitize()?;
        // The step fixes the walk. Without a step either direction
        // gives the same unordered pair keys.
        let to = end.or(edge::end_vertex(b, rim)?);
        let axis = if edge::start_vertex(b, rim)? == to {
            -axis
        } else {
            axis
        };
        let side = axis.cross(start);
        let angle =
            |m: &Member| det::atan2(m.inward.dot(side), m.inward.dot(start)).rem_euclid(2.0 * PI);
        self.members.sort_by(|a, b| {
            (a.edge != rim)
                .cmp(&(b.edge != rim))
                .then_with(|| angle(a).total_cmp(&angle(b)))
        });
        let straight = curve.is_linear(k, b.tolerance(), false)?.linear;
        let v = edge::other_vertex(b, rim, to)?.ok_or_else(|| deref("missing fan vertex"))?;
        let rays = self
            .members
            .iter()
            .map(|m| Self::section_ray(b, m, v, straight.then_some(axis)))
            .collect::<Result<Vec<_>>>()?;
        let full = SectionRay::fan_range(&rays);
        let (first, nested) = if end.is_some() && self.members.len() & 1 == 0 {
            let (first, rest) = rays.split_first().ok_or_else(|| deref("missing fan rim"))?;
            let partner = if straight {
                Self::step_partner(*first, rest, full)
            } else {
                // Keep the projecting rim with its nearer radial
                // neighbour. The other mitres end before the step.
                let a = rest.first().ok_or_else(|| deref("missing fan neighbour"))?;
                let z = rest.last().ok_or_else(|| deref("missing fan neighbour"))?;
                if (a.inward - start).length()
                    <= (z.inward - start).length() + crate::math::EFF_ZERO_RAD
                {
                    0
                } else {
                    rest.len().saturating_sub(1)
                }
            };
            // The partner has an even number of rims on either side.
            self.members
                .get_mut(1..=partner + 1)
                .ok_or_else(|| deref("missing fan partner"))?
                .reverse();
            (0, false)
        } else {
            Self::cyclic_start(&rays, axis, end.is_some(), b.tolerance(), full)
        };
        let mut members = self.members.into_iter();
        let head: Vec<_> = members.by_ref().take(first).collect();
        let mut ordered: Vec<_> = members.chain(head).collect();
        if nested {
            ordered
                .get_mut(1..4)
                .ok_or_else(|| deref("missing nested pair"))?
                .reverse();
        }
        let mut iter = ordered.into_iter();
        while let (Some(mut a), Some(mut b)) = (iter.next(), iter.next()) {
            a.partners = vec![b.edge];
            b.partners = vec![a.edge];
            out.push(Self {
                vertex: self.vertex,
                point: self.point,
                continues: self.continues,
                members: vec![a, b],
            });
        }
        Ok(())
    }

    fn has_curved_face(&self, k: &Kernel, b: &Brep) -> Result<bool> {
        for m in &self.members {
            let face = eu1::faceuse_face(b, m.side)?.ok_or_else(|| deref("missing face"))?;
            if let Some(surface) = crate::topology::face::p2::surface(b, face)? {
                if !surface.is_planar(k, b.tolerance())?.is_planar {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Across a curved seam, Cartesian order of the binormals can reverse
    /// as the seam turns. Start with the closest radial neighbours instead.
    /// Only independent sheets have this freedom.
    fn curved_pair(&self, k: &Kernel, b: &Brep) -> Result<Option<[EdgeId; 2]>> {
        let Some(first) = self.members.first() else {
            return Ok(None);
        };
        if curve_of(b, first.edge)?
            .is_linear(k, b.tolerance(), false)?
            .linear
        {
            return Ok(None);
        }
        let mut closest = None;
        for (i, m) in self.members.iter().enumerate() {
            let f = eu1::faceuse_face(b, m.side)?.ok_or_else(|| deref("missing face"))?;
            if !face_is_lamina(b, f)? {
                return Ok(None);
            }
            for other in self.members.iter().take(i) {
                let cosine = m.inward.dot(other.inward);
                if closest.is_none_or(|(best, _)| cosine > best) {
                    closest = Some((cosine, [m.edge, other.edge]));
                }
            }
        }
        Ok(closest.map(|(_, pair)| pair))
    }

    /// Keep the continued pair together. Pair the rims on either side
    /// separately where parity permits, so no join crosses the continuation.
    /// Two odd sides need one join between them to use all the rims.
    fn partition(self, k: &Kernel, b: &Brep, out: &mut Vec<Self>) -> Result<()> {
        let n = self.members.len();
        if self.members.iter().any(|m| m.partners.len() + 1 != n) {
            out.push(self);
            return Ok(());
        }
        // Keep the established planar cross and smooth continuations.
        // Independent rims ending together have the same freedom on
        // straight and curved seams.
        let continuation = self.continuation(k, b)?;
        if n >= 4 {
            let independent = continuation.is_none() && (n > 4 || self.has_curved_face(k, b)?);
            if n % 2 == 1 || independent {
                if let Some(rim) = self.radial_start(k, b, independent)? {
                    return self.pair_around(k, b, rim, out);
                }
            }
        }
        let pair = match continuation {
            Some(pair) => Some(pair),
            None => self.curved_pair(k, b)?,
        };
        let Some(pair) = pair else {
            out.push(self);
            return Ok(());
        };
        let (seam, rest): (Vec<_>, Vec<_>) = self
            .members
            .into_iter()
            .partition(|m| pair.contains(&m.edge));
        let [a, z] = seam.as_slice() else {
            return Err(deref("missing seam pair"));
        };
        let axis = tangent(&curve_of(b, a.edge)?.evaluate(
            k,
            edge::interval(b, a.edge)?.mid(),
            1,
            true,
            true,
        )?)?
        .unitize()?;
        let side = axis.cross(a.inward);
        let angle = |m: &Member| {
            let t = det::atan2(m.inward.dot(side), m.inward.dot(a.inward));
            if t < 0.0 {
                t + 2.0 * PI
            } else {
                t
            }
        };
        let end = angle(z);
        let (mut inside, outside): (Vec<_>, Vec<_>) =
            rest.into_iter().partition(|m| angle(m) < end);
        let mut add = |mut members: Vec<Member>| {
            if members.len() < 2 {
                return;
            }
            let edges: BTreeSet<_> = members.iter().map(|m| m.edge).collect();
            for m in &mut members {
                m.partners.retain(|e| edges.contains(e));
            }
            out.push(Self {
                vertex: self.vertex,
                point: self.point,
                continues: self.continues,
                members,
            });
        };
        add(seam);
        if inside.len() & outside.len() & 1 == 1 {
            inside.extend(outside);
        } else {
            add(outside);
        }
        add(inside);
        Ok(())
    }

    /// Grow from both ends of the first eligible pair. In particular a
    /// neighbor of the second edge need not be a neighbor of the first.
    fn collect(
        k: &mut Kernel,
        b: &mut Brep,
        vertex: VertexId,
        glue: &RadialGlue,
        pair: [EdgeId; 2],
        others: &[EdgeId],
        candidates: Option<&[EdgeId]>,
    ) -> Result<Option<Self>> {
        let [first, second] = pair;
        let mut graph = BTreeMap::from([(first, vec![second]), (second, vec![first])]);
        let mut queue = std::collections::VecDeque::from(pair);
        let mut remaining: BTreeSet<_> = others.iter().copied().collect();
        let mut faces = Vec::new();
        while let Some(e) = queue.pop_front() {
            remaining.remove(&e);
            for f in edge::faces(b, e, None)? {
                // Seams and slivers have no unique radial order.
                if faces.contains(&f) {
                    return Ok(None);
                }
                faces.push(f);
            }
            let t = edge::interval(b, e)?.mid();
            let point = curve_of(b, e)?.evaluate_point(k, t)?;
            let probe = RadialGlue { point, ..*glue };
            for &other in &remaining {
                if candidates.is_some_and(|c| !c.contains(&e) && !c.contains(&other)) {
                    continue;
                }
                if probe.coincident(k, b, (e, t), other)?.is_some() {
                    if !graph.contains_key(&other) {
                        queue.push_back(other);
                    }
                    graph.entry(e).or_default().push(other);
                    graph.entry(other).or_default().push(e);
                }
            }
        }
        let (needed, continues) = RadialGlue::needs_pairing(b, first, &faces)?;
        if graph.len() < 3 || !needed {
            return Ok(None);
        }
        // Canonicalize the fan vertex to the lexicographically smaller endpoint so
        // member traversal senses and coupled-fan tie-breaking do not depend on
        // B-rep vertex arena order.
        let vertex = match edge::other_vertex(b, first, Some(vertex))? {
            Some(other)
                if compare_xyz(vertex::point(b, other)?, vertex::point(b, vertex)?)
                    == core::cmp::Ordering::Less =>
            {
                other
            }
            _ => vertex,
        };
        let mut members = Vec::new();
        for (e, partners) in graph {
            let t = if e == first {
                edge::interval(b, e)?.mid()
            } else {
                glue.coincident(k, b, (first, edge::interval(b, first)?.mid()), e)?
                    .unwrap_or(edge::interval(b, e)?.mid())
            };
            let point = curve_of(b, e)?.evaluate_point(k, t)?;
            let mut eu =
                edge::same_oriented_edgeuse(b, e)?.ok_or_else(|| deref("missing edge use"))?;
            if edge::start_end_vertices(b, e)?.0 != Some(vertex) {
                eu = eu1::mate(b, eu)?.ok_or_else(|| deref("missing mate"))?;
            }
            let side = eu1::faceuse(b, eu)?.ok_or_else(|| deref("missing face use"))?;
            let inward = RadialGlue::into_face(k, b, (e, t))?;
            let member = Member {
                inward,
                edge: e,
                side,
                partners,
            };
            members.push((point, member));
        }
        // Two coincident skins have repeated inward directions. They
        // bound no distinct sectors there. Keep the original edge order
        // for the ordinary glue, which can remove the duplicate skin.
        if members.iter().enumerate().all(|(i, (_, m))| {
            members.iter().enumerate().any(|(j, (_, other))| {
                i != j && (m.inward - other.inward).length() <= crate::math::EFF_ZERO_RAD
            })
        }) {
            return Ok(None);
        }
        // A boundary with just one possible partner must take it before a
        // more flexible boundary consumes it. Break ties by geometry.
        members.sort_by(|a, b| {
            a.1.partners
                .len()
                .cmp(&b.1.partners.len())
                .then_with(|| compare_xyz(a.1.inward, b.1.inward))
                .then_with(|| compare_xyz(a.0, b.0))
        });
        let point = members.first().ok_or_else(|| deref("empty fan"))?.0;
        Ok(Some(Self {
            vertex,
            point,
            continues,
            members: members.into_iter().map(|(_, m)| m).collect(),
        }))
    }
}

#[derive(Default)]
struct PendingFans {
    edges: BTreeSet<EdgeId>,
    fans: Vec<Fan>,
}

/// Each connected sheet has one free flip. The bit on each boundary
/// records which side of the sheet traverses it from the fan vertex.
#[derive(Default)]
struct Sheet {
    fans: Vec<usize>,
    boundaries: Vec<(EdgeId, bool)>,
}

impl PendingFans {
    /// Leave an isolated unsplit complete seam between already-joined open
    /// sheets to the ordinary radial pass when none of its sheets would close
    /// into a shell. Independent loose-sheet fans, split or coupled stretches,
    /// incomplete coincidence chains, and rims that close a shell stay in the
    /// fan pass.
    fn release_open_crosses(&mut self, k: &Kernel, b: &mut Brep) -> Result<Vec<VertexId>> {
        if self.fans.is_empty() {
            return Ok(Vec::new());
        }
        let mut sheet_of = BTreeMap::new();
        let mut sheet_fans = BTreeMap::<FaceuseId, BTreeSet<usize>>::new();
        let mut sheet_faces = BTreeMap::<FaceuseId, usize>::new();
        let mut sheet_closes = BTreeMap::<FaceuseId, bool>::new();
        for (i, fan) in self.fans.iter().enumerate() {
            for m in &fan.members {
                if !sheet_of.contains_key(&m.side) {
                    let mut adjacent = vec![m.side];
                    eu1::faceuse_collect_adjacent(k, b, m.side, &mut adjacent, None)?;
                    let mut closes = true;
                    'edges: for &fu in &adjacent {
                        let face =
                            eu1::faceuse_face(b, fu)?.ok_or_else(|| deref("missing face"))?;
                        for e in crate::topology::face::p4::edges(b, face, None, false, None)? {
                            if edge::is_lamina(b, e)? && !self.edges.contains(&e) {
                                closes = false;
                                break 'edges;
                            }
                        }
                    }
                    sheet_faces.insert(m.side, adjacent.len());
                    sheet_closes.insert(m.side, closes);
                    for side in adjacent {
                        let mate = eu1::faceuse_mate(b, side)?
                            .ok_or_else(|| deref("missing face mate"))?;
                        sheet_of.insert(side, m.side);
                        sheet_of.insert(mate, m.side);
                    }
                }
                let &sheet = sheet_of
                    .get(&m.side)
                    .ok_or_else(|| deref("missing sheet"))?;
                sheet_fans.entry(sheet).or_default().insert(i);
            }
        }
        let mut kept = Vec::with_capacity(self.fans.len());
        let mut released = Vec::new();
        for fan in core::mem::take(&mut self.fans) {
            let n = fan.members.len();
            let incomplete = fan.members.iter().any(|m| m.partners.len() + 1 != n);
            let mut coupled = false;
            let mut all_lamina = true;
            let mut closes_any = false;
            for m in &fan.members {
                let &sheet = sheet_of
                    .get(&m.side)
                    .ok_or_else(|| deref("missing sheet"))?;
                coupled |= sheet_fans.get(&sheet).is_some_and(|fs| fs.len() > 1);
                all_lamina &= sheet_faces.get(&sheet).copied().unwrap_or(0) == 1;
                closes_any |= sheet_closes.get(&sheet).copied().unwrap_or(false);
            }
            if fan.continues || incomplete || coupled || all_lamina || closes_any {
                kept.push(fan);
            } else {
                for m in &fan.members {
                    self.edges.remove(&m.edge);
                }
                released.push(fan.vertex);
            }
        }
        self.fans = kept;
        Ok(released)
    }

    /// Follow the same radial links as `OrientTrimmedSurfaces` after the
    /// unambiguous joins. All the face uses reached together must flip together.
    fn orientations(&mut self, k: &Kernel, b: &mut Brep) -> Result<BTreeMap<EdgeId, bool>> {
        let mut sides = BTreeMap::new();
        let mut sheets = BTreeMap::<_, Sheet>::new();
        for (i, fan) in self.fans.iter().enumerate() {
            for m in &fan.members {
                if !sides.contains_key(&m.side) {
                    let mut adjacent = vec![m.side];
                    eu1::faceuse_collect_adjacent(k, b, m.side, &mut adjacent, None)?;
                    for side in adjacent {
                        let mate = eu1::faceuse_mate(b, side)?
                            .ok_or_else(|| deref("missing face mate"))?;
                        sides.insert(side, (m.side, false));
                        sides.insert(mate, (m.side, true));
                    }
                }
                let &(sheet, reversed) =
                    sides.get(&m.side).ok_or_else(|| deref("missing sheet"))?;
                let sheet = sheets.entry(sheet).or_default();
                sheet.fans.push(i);
                sheet.boundaries.push((m.edge, reversed));
            }
        }

        // Independent sets of stretches have independent choices. Visit
        // sheets in geometric order, never in arena allocation order.
        let mut seen = BTreeSet::new();
        let mut directions = BTreeMap::new();
        for i in 0..self.fans.len() {
            if !seen.insert(i) {
                continue;
            }
            let mut stack = vec![i];
            let mut fans = Vec::new();
            let mut variables = Vec::new();
            while let Some(j) = stack.pop() {
                let fan = self.fans.get(j).ok_or_else(|| deref("missing fan"))?;
                fans.push(fan);
                for m in &fan.members {
                    let &(side, _) = sides.get(&m.side).ok_or_else(|| deref("missing sheet"))?;
                    if let Some(sheet) = sheets.remove(&side) {
                        stack.extend(sheet.fans.iter().copied().filter(|&idx| seen.insert(idx)));
                        variables.push(sheet);
                    }
                }
            }
            // Decide the sheets constraining the most stretches first.
            variables.sort_by_key(|s| core::cmp::Reverse(s.fans.len()));
            directions.extend(balance(k, &fans, &variables)?);
        }
        // Opposite traversals alone can sew one shell to the inside of a
        // touching shell. In a complete fan try the two rims of the same
        // sheet first. They already oppose each other across the ordinary
        // seams, so closing them leaves the remaining balance unchanged.
        // Keep geometric order between sheets and the scarce partners first
        // in incomplete fans. The radial crossing test still applies.
        for fan in &mut self.fans {
            let n = fan.members.len();
            if fan.members.iter().all(|m| m.partners.len() + 1 == n) {
                let mut first = BTreeMap::new();
                for (i, m) in fan.members.iter().enumerate() {
                    let &(sheet, _) = sides.get(&m.side).ok_or_else(|| deref("missing sheet"))?;
                    first.entry(sheet).or_insert(i);
                }
                fan.members
                    .sort_by_key(|m| sides.get(&m.side).and_then(|(sheet, _)| first.get(sheet)));
            }
        }
        Ok(directions)
    }
}

/// Cap on search nodes explored by [`balance`] after at least one complete
/// assignment has been recorded, so coupled fans never blow up exponentially.
const MAX_BALANCE_STEPS: usize = 65_536;

/// Each join consumes one traversal in each direction. Count the edges
/// already stranded by a partial assignment, either by an excess on one
/// side or because all their possible partners run the same way. In a
/// complete fan, balance suffices: there is always an adjacent opposite
/// pair, and removing it preserves balance. Odd fans may leave one free.
fn stranded(fans: &[&Fan], directions: &BTreeMap<EdgeId, bool>) -> (usize, usize) {
    let mut loss = (0, 0);
    for fan in fans {
        let (mut up, mut down, mut isolated) = (0_usize, 0_usize, 0_usize);
        for m in &fan.members {
            if let Some(&sense) = directions.get(&m.edge) {
                if sense {
                    up += 1;
                } else {
                    down += 1;
                }
                if m.partners.len() + 1 < fan.members.len()
                    && m.partners.iter().all(|e| directions.get(e) == Some(&sense))
                {
                    isolated += 1;
                }
            }
        }
        let n = fan.members.len();
        let excess = up.max(down).saturating_sub(n - up.max(down));
        let unmatched = excess.max(isolated);
        if n & 1 == 0 {
            loss.0 += unmatched;
        } else {
            loss.1 += unmatched.saturating_sub(1);
        }
    }
    loss
}

/// Search sheet flips before making any topology edits. A partial loss
/// cannot decrease, so prune it as soon as it cannot improve the best
/// assignment. Prefer complete even stretches, then the odd stretches.
/// Fix the first sheet by symmetry. The explicit stack holds at most one
/// decision per sheet, including on wasm.
fn balance(k: &Kernel, fans: &[&Fan], sheets: &[Sheet]) -> Result<BTreeMap<EdgeId, bool>> {
    let mut best = BTreeMap::new();
    let mut least = (usize::MAX, usize::MAX);
    let mut directions = BTreeMap::new();
    let mut stack = Vec::new();
    let mut steps = 0_usize;
    loop {
        steps = steps.saturating_add(1);
        if steps.trailing_zeros() >= 8 {
            k.check_cancelled(OP)?;
        }
        if !best.is_empty() && steps >= MAX_BALANCE_STEPS {
            return Ok(best);
        }
        let loss = stranded(fans, &directions);
        if loss < least {
            if let Some(sheet) = sheets.get(stack.len()) {
                directions.extend(sheet.boundaries.iter().copied());
                stack.push((sheet, false));
                continue;
            }
            if loss == (0, 0) {
                return Ok(directions);
            }
            least = loss;
            best.clone_from(&directions);
        }
        while let Some((sheet, flipped)) = stack.pop() {
            if !flipped && !stack.is_empty() {
                directions.extend(sheet.boundaries.iter().map(|&(e, sense)| (e, !sense)));
                stack.push((sheet, true));
                break;
            }
            for (e, _) in &sheet.boundaries {
                directions.remove(e);
            }
        }
        if stack.is_empty() {
            return Ok(best);
        }
    }
}

enum Pairing<'a> {
    Collect(&'a mut PendingFans),
    Fan(&'a Fan, &'a BTreeMap<EdgeId, bool>),
    Plain,
}

/// `SmCurve::CalculateBoundingBox(ivl, &box)` of the edge's curve over its interval.
fn edge_box(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Extent3d> {
    curve_of(b, e)?
        .calculate_bounding_box(
            k,
            &edge::interval(b, e)?,
            BoundingBoxRequest {
                normal: true,
                ..BoundingBoxRequest::default()
            },
            true,
        )?
        .normal
        .ok_or_else(|| {
            defect(
                "the edge curve's bounding box came back without the axis-aligned box, \
                 though that box is computed whenever it is asked for",
            )
        })
}

/// `SmCurve::ApproximateLength(edge interval, samples)` of the edge's curve.
fn edge_length(k: &Kernel, b: &Brep, e: EdgeId, samples: usize) -> Result<f64> {
    Ok(curve_of(b, e)?
        .approximate_length(k, &edge::interval(b, e)?, samples, false)?
        .0)
}

fn add_unique<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// Which of `DoStitching`'s optional min-gap outputs the caller asks for
/// (`pdMinUnstitchedVertGap` / `pdMinUnstitchedEdgeGap` non-null).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MinGapRequest {
    /// Report the smallest gap between vertices that were not glued.
    pub vertex: bool,
    /// Report the smallest gap between edges that were not glued (also makes the
    /// midpoint drop collect every solution).
    pub edge: bool,
}

/// The result of [`Stitch::do_stitching`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stitching {
    /// Number of edge glue attempts (`rlStitchedEdges`).
    pub stitched_edges: u64,
    /// Number of lamina edges left (`rlLaminaEdges`).
    pub lamina_edges: u64,
    /// Max gap between coincident vertices considered for gluing (`rdMaxVertexGap`).
    pub max_vertex_gap: f64,
    /// Max gap between coincident edges considered for gluing (`rdMaxEdgeGap`).
    pub max_edge_gap: f64,
    /// Min gap between vertices that were not glued, when requested.
    pub min_unstitched_vert_gap: Option<f64>,
    /// Min gap between edges that were not glued, when requested.
    pub min_unstitched_edge_gap: Option<f64>,
}

/// The result of [`Stitch::stitch_vertex_list`].
#[derive(Debug, Clone, PartialEq)]
pub struct VertexList {
    /// The surviving vertex of each visited set (`rSurvivingVerts`).
    pub surviving: Vec<VertexId>,
    /// The deleted vertex of each glued pair (`rDeletedVerts`; stale ids).
    pub deleted: Vec<VertexId>,
    /// The squeezed-out edges (`rDeletedEdges`; stale ids).
    pub deleted_edges: Vec<EdgeId>,
    /// Largest gap between paired vertices (`rdMaxVertexGap`).
    pub max_vertex_gap: f64,
    /// Smallest gap between unpaired vertices (`rdMinUnstitchedVertGap`).
    pub min_unstitched_vert_gap: f64,
}

/// What the stitcher closed, as the entities it glued (solidcore#2975).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClosedGapKind {
    /// A vertex pair glued into the kept vertex.
    Vertex {
        /// The vertex the glue kept.
        kept: VertexId,
        /// The vertex the glue deleted.
        deleted: VertexId,
    },
    /// An edge pair glued into the kept edge.
    Edge {
        /// The edge the glue kept.
        kept: EdgeId,
        /// The edge the glue deleted.
        deleted: EdgeId,
    },
    /// A vertex pair one edge was squeezed into (the kept vertex stays).
    Squeezed {
        /// The vertex the squeeze kept.
        kept: VertexId,
        /// The vertex the squeeze closed over.
        deleted: VertexId,
    },
    /// A vertex dropped onto an edge and split there, with the vertex its split created.
    Split {
        /// The edge the vertex was dropped onto and split.
        edge: EdgeId,
        /// The vertex the split created.
        created: VertexId,
    },
}

/// A closure's certified geometry bound and tolerance accounting (solidcore#2975).
/// The bound includes floating-point rounding. For edges it bounds both directed
/// Hausdorff distances via an endpoint-to-endpoint parameter correspondence; it
/// need not be the tightest Hausdorff bound. Unsupported enclosures return an
/// error from the reporting operation, never a sampled estimate as a certificate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClosedGap {
    /// What the stitcher closed.
    pub kind: ClosedGapKind,
    /// Certified upper bound on the gap, in model units. A squeeze bounds the
    /// whole removed curve's distance to the kept point; a split bounds the source
    /// point's distance to the original curve at the split parameter.
    pub gap: f64,
    /// Upper bound on `max(tolerance_after - tolerance_before, 0)`, rounded up.
    /// Exactly zero when the surviving entity's stored tolerance did not grow.
    pub growth: f64,
    /// The surviving entity's own stored tolerance before this closure. For a
    /// split this is the new vertex's tolerance before its explicit adjustment.
    pub tolerance_before: f64,
    /// The surviving entity's stored tolerance after this closure.
    pub tolerance_after: f64,
}

/// The result of [`Stitch::split_edges_with_vertices`].
#[derive(Debug, Clone, PartialEq)]
pub struct SplitEdges {
    /// The vertices that split an edge, once per split (`rProcessedVerts`).
    pub processed: Vec<VertexId>,
    /// The edges that were split (`rSplitEdges`).
    pub split: Vec<EdgeId>,
    /// The edges the splits created (`rNewEdges`).
    pub new_edges: Vec<EdgeId>,
    /// Largest vertex-to-edge gap of a split (`rdMaxVertexGap`).
    pub max_vertex_gap: f64,
    /// Smallest gap of a vertex too far from an edge (`rdMinUnstitchedVertGap`).
    pub min_unstitched_vert_gap: f64,
}

/// Not upstream: whether an edge of the body runs from `v`, or from a vertex standing on it,
/// to `other` or a vertex standing on it, the edge as long as its own tolerance or longer; or two edges
/// meeting at a vertex between the two, at least one of them that long (#32548).
/// Between them is no farther from either than they are from each other. `gap` is the
/// distance from `v` to `other`, and `near` the vertices the stitch found within its tolerance
/// of `v` with their distances from it; a vertex stands on `v` (on `other`) within a quarter of
/// `gap`. A stitch keeping edge ends ([`Stitch::keep_edge_ends`], the offset executive's) asks
/// it of a pair within the two vertices' tolerances added and not within its own tolerance,
/// when it does not squeeze small edges: glued, `v` and `other` would close that edge up to
/// nothing, though nothing but their own tolerances puts them together, and the edge says they
/// are its two ends. Each is glued to the vertices standing on it on its own turn; a pair
/// within the stitch's own tolerance is glued as asked. Glued together, four sides
/// drafted until the top face is two tolerances wide had a corner across the face glued to the
/// one on this side, the face's short edges joining their copies as long as the tolerances
/// added, to rounding (a top face 0.00002 wide). A square top's opposite corners are two edges
/// apart: with its sides past the tolerance and its diagonal within the two corners' added,
/// they were glued and the sides left open. Where one of the two edges is within its
/// tolerance, its ends are one vertex and the other edge still parts that one from the third
/// corner. An edge as long as its tolerance, to rounding ([`within_contact_tol`]), counts as
/// longer: the offset has already dropped a face whose sides are under it, and one that came
/// this far has four sides that rounding alone would read differently.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn edge_joins(
    b: &Brep,
    v: VertexId,
    other: VertexId,
    gap: f64,
    near: &[(usize, VertexId, f64)],
) -> Result<bool> {
    let stands = gap / 4.0;
    let there = vertex::point(b, other)?;
    let ends = std::iter::once(v).chain(
        near.iter()
            .filter(|&&(_, u, d)| u != other && d < stands)
            .map(|&(_, u, _)| u),
    );
    for a in ends {
        let here = vertex::point(b, a)?;
        let size = here.max_dimension().max(there.max_dimension());
        for e in vertex::edges(b, a, None)? {
            let Some(c) = edge::other_vertex(b, e, Some(a))? else {
                continue;
            };
            if c == a {
                continue;
            }
            let p = vertex::point(b, c)?;
            let step = here.distance(p);
            let parts = within_contact_tol(edge::tolerance(b, e)?, step, size);
            if p.distance(there) < stands {
                if parts {
                    return Ok(true);
                }
                continue;
            }
            // the second edge of two, from a vertex between `v` and `other`
            if !within_contact_tol(step, gap, size) {
                continue;
            }
            for next in vertex::edges(b, c, None)? {
                let Some(d) = edge::other_vertex(b, next, Some(c))? else {
                    continue;
                };
                if next == e || d == c {
                    continue;
                }
                let q = vertex::point(b, d)?;
                let step = p.distance(q);
                if q.distance(there) < stands
                    && within_contact_tol(step, gap, size)
                    && (parts || within_contact_tol(edge::tolerance(b, next)?, step, size))
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

impl Stitch<'_> {
    /// `DoStitching`: glues coincident vertex and edge pairs of the B-rep. Optionally
    /// first removes lamina sliver faces and squeezes out open edges shorter than the
    /// stitch tolerance; then, up to ten times while edges were split, splits edges at
    /// nearby vertices (when asked), glues (or squeezes) coincident vertices found
    /// along the unit `(1,1,1)` direction, and glues coincident edge pairs sharing both
    /// vertices. Candidate lists restrict which vertices and edges may be glued. Then
    /// counts the lamina edges and, with region nesting, sets the infinite region.
    ///
    /// # Errors
    ///
    /// Those of the callees upstream checks (`SER`); `SM_ERR` for a failing edge glue
    /// unless [`Stitch::ignore_problems`]; [`SolidError::InvalidInput`] past the
    /// per-vertex rescan bound.
    pub fn do_stitching(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        candidate_vertices: Option<&[VertexId]>,
        candidate_edges: Option<&[EdgeId]>,
        min_gaps: MinGapRequest,
    ) -> Result<Stitching> {
        // init output
        let mut out = Stitching {
            stitched_edges: 0,
            lamina_edges: 0,
            max_vertex_gap: 0.0,
            max_edge_gap: 0.0,
            min_unstitched_vert_gap: min_gaps.vertex.then_some(BIG_DOUBLE),
            min_unstitched_edge_gap: min_gaps.edge.then_some(BIG_DOUBLE),
        };

        // set Brep to allow modifications (SmTemporaryChangeValue x2)
        let old_editing = b.editing_enabled();
        b.set_editing_enabled(true);
        let old_doing_boolean = k.context.doing_boolean();
        k.context.set_doing_boolean(true);
        let r = self.do_stitching_body(k, b, candidate_vertices, candidate_edges, &mut out);
        // (not upstream, #18166: the joins' covers, on the final trims and faces, while
        // editing is still enabled)
        let r = self.finish_joins(k, b, r);
        k.context.set_doing_boolean(old_doing_boolean);
        b.set_editing_enabled(old_editing);
        r.map(|()| out)
    }

    /// Not upstream: the infinite region of a B-rep that is the one closed solid whose
    /// maker named a face use on its outside ([`Stitch::outside`]), read off that face use
    /// instead of found by a ray. It is the region of the face use's shell where:
    /// - every shell of the B-rep is a closed face-use shell (the caller has seen two
    ///   regions and no lamina edge): one closed shell, whose two sides bound the two
    ///   regions, the inside bounded and the outside the infinite one;
    /// - the face use is still in the B-rep, in one of the two regions;
    /// - that region is already the infinite one: the glue that closed the shell made it so
    ///   from the same face use ([`InfiniteHalf::Of`]), and nothing since has moved it.
    ///
    /// `None` otherwise, and the stitch's end searches as upstream's does.
    fn known_outside_region(&self, b: &Brep) -> Result<Option<RegionId>> {
        let Some(outside) = self.outside else {
            return Ok(None);
        };
        if !every_shell_closed(b)? {
            return Ok(None);
        }
        let region = b
            .faceuse(outside)
            .ok()
            .and_then(|faceuse| faceuse.shell)
            .and_then(|shell| b.shell(shell).ok())
            .and_then(|shell| shell.region);
        let Some(region) = region else {
            return Ok(None);
        };
        let regions = bp1::regions(b, None)?;
        Ok(
            (regions.len() == 2
                && regions.contains(&region)
                && b.infinite_region() == Some(region))
            .then_some(region),
        )
    }

    #[allow(clippy::too_many_lines)] // one upstream routine
    fn do_stitching_body(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        candidate_vertices: Option<&[VertexId]>,
        candidate_edges: Option<&[EdgeId]>,
        out: &mut Stitching,
    ) -> Result<()> {
        let tol_3d = self.stitch_tol_3d();
        k.check_cancelled("heal::stitch::p2::Stitch::do_stitching")?;
        // (not upstream, WR-21540) loose faces: no region but the infinite one, so every
        // region after the gluing is one the gluing made
        let loose = bp1::regions(b, None)?.len() <= 1;
        // (status not checked)
        ignore_status(self.edit_brep_pre_edit(k, b))?;

        // when asked find and remove sliver laminar faces
        if self.remove_laminar_slivers {
            let zone_tol = zone_tol3d(k, tol_3d / 2.0);
            for f in bp1::faces(b, None)? {
                // when face is a lamina sliver
                if face_is_lamina(b, f)? && face_is_degenerate(k, b, f, true, Some(zone_tol))? {
                    // delete Face and its boundary edges and vertices from the Brep
                    self.edit_delete_face(k, b, f, true, true, None, None)?;
                }
            }
        }

        // (the candidate marking upstream is commented out)
        let mut cand_edges: Vec<EdgeId> =
            candidate_edges.map(<[EdgeId]>::to_vec).unwrap_or_default();
        let mut cand_vertices: Vec<VertexId> = candidate_vertices
            .map(<[VertexId]>::to_vec)
            .unwrap_or_default();
        let mut modified_faces: Vec<FaceId> = Vec::new();
        let mut has_wire_vertex = false;

        // when asked - squeeze out edges shorter than m_dStitchTol3d
        if self.squeeze_small_edges {
            for e in bp1::edges(b, None)? {
                // only check lamina edges when making a ManifoldSolid
                if self.making_manifold_solid && !edge::is_lamina(b, e)? {
                    continue;
                }

                // get edge->curve approximate length
                let length = edge_length(k, b, e, 5)?;

                // when edge is shorter than stitching tolerance and open (else upstream
                // only tightens dMinEdgeLength, which nothing reads)
                if length < tol_3d && !edge::is_closed(b, e)? {
                    // add every face connected to this edge to the sModifiedFaces list
                    for f in edge::faces(b, e, None)? {
                        add_unique(&mut modified_faces, f);
                    }

                    // get edge's vertices
                    let surv_v = edge::vertex(b, e)?;
                    let del_v = edge::other_vertex(b, e, surv_v)?;

                    // skip vertices if neither is on the optCandidateVertex list
                    if candidate_vertices.is_some()
                        && !surv_v.is_some_and(|v| cand_vertices.contains(&v))
                        && !del_v.is_some_and(|v| cand_vertices.contains(&v))
                    {
                        continue;
                    }

                    let surv_v = surv_v.ok_or_else(|| deref("edge without vertex"))?;
                    let deleted_report = del_v.unwrap_or(surv_v);
                    // Bound all the removed geometry, not its sampled length or
                    // merely the distance between its endpoints.
                    let squeeze_report = if self.report_gaps.is_some() {
                        Some((
                            vertex::tolerance(b, surv_v)?,
                            super::bounds::curve_to_point(
                                curve_of(b, e)?,
                                &edge::interval(b, e)?,
                                vertex::point(b, surv_v)?,
                            )?,
                        ))
                    } else {
                        None
                    };
                    // remove and delete edge from topology graph by squeezing
                    // [vertex-edge-vertex] into [vertex]
                    self.edit_squeeze_edge(k, b, Some(e), surv_v, None)?;
                    if let Some((pre, gap)) = squeeze_report {
                        let after = vertex::tolerance(b, surv_v)?;
                        self.record_gap(
                            ClosedGapKind::Squeezed {
                                kept: surv_v,
                                deleted: deleted_report,
                            },
                            gap,
                            pre,
                            after,
                        )?;
                    }

                    if candidate_vertices.is_some() {
                        add_unique(&mut cand_vertices, surv_v); // This becomes a candidate.
                    }
                }
            }
        }

        // for 10 iterations or until all work is done
        let mut count = 0u32;
        let mut more_work_needed = true;
        while more_work_needed && count < 10 {
            k.check_cancelled("heal::stitch::p2::Stitch::do_stitching")?;
            count += 1;
            more_work_needed = false;

            // Check for Vertices coincident with Edges if asked.
            if self.split_edges_with_vertices {
                // get modified Brep Bounding box (status not checked upstream; passed on
                // here, WR-658)
                let brep_bbox =
                    qbrep::calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?;

                // build modified Brep Edge spatial tree (lNumPerNode only sizes the
                // memory blocks)
                let edges = bp1::edges(b, None)?;
                let mut edge_tree: Tree<EdgeId> = Tree::new_spatial(&brep_bbox);
                for &e in &edges {
                    let mut ebox = edge_box(k, b, e)?;
                    if self.per_entity_candidate_split {
                        ebox.expand_absolute(edge::tolerance(b, e)?);
                    }
                    edge_tree.add_to_spatial_tree(&ebox, Some(e), NodeGeomType::default())?;
                }

                let vertices = bp1::vertices(b, None)?;

                // Check only if either vertex or edge is on candidate list (upstream
                // never resets these two flags; callers that opt into
                // `per_entity_candidate_split` evaluate them per vertex and per edge).
                let mut candidate_vtx = true;
                let mut candidate_edge = true;

                for &v in &vertices {
                    // If we are making a manifold solid only stitch lamina and wire
                    // topology. [B311]
                    if self.making_manifold_solid
                        && !(vertex::is_lamina_vertex(b, v)? || vertex::is_wire_vertex(b, v)?)
                    {
                        continue;
                    }

                    if self.per_entity_candidate_split {
                        candidate_vtx = candidate_vertices.is_none() || cand_vertices.contains(&v);
                    } else if candidate_vertices.is_some() && !cand_vertices.contains(&v) {
                        candidate_vtx = false;
                    }

                    // for every edge near this vertex
                    let mut vbox = Extent3d::from_point(vertex::point(b, v)?);
                    let query_tol = if self.per_entity_candidate_split {
                        smos_max(tol_3d, vertex::tolerance(b, v)?)
                    } else {
                        tol_3d
                    };
                    // (not upstream) and by the rounding of the coordinates: at a tolerance of 0 the
                    // box is a point, and an edge through it one unit in the last place aside,
                    // which the test below takes, was not found
                    let size = brep_bbox.min().length().max(brep_bbox.max().length());
                    vbox.expand_absolute(query_tol + 16.0 * f64::EPSILON * size);
                    for object in edge_tree.objects_in_box(&vbox)? {
                        let e = object.ok_or_else(|| deref("tree object"))?;

                        // If we are making a manifold solid only stitch lamina and wire
                        // topology. [B311]
                        if self.making_manifold_solid
                            && !(edge::is_lamina(b, e)? || edge::is_wire(b, e)?)
                        {
                            continue;
                        }

                        if self.per_entity_candidate_split {
                            candidate_edge = candidate_edges.is_none() || cand_edges.contains(&e);
                        } else if candidate_edges.is_some() && !cand_edges.contains(&e) {
                            candidate_edge = false;
                        }

                        if !candidate_vtx && !candidate_edge {
                            continue;
                        }

                        // split edges when vertex is within tolerance
                        let this_tol = if self.strict_tolerance {
                            tol_3d
                        } else {
                            smos_max(tol_3d, vertex::tolerance(b, v)? + edge::tolerance(b, e)?)
                        };
                        let split =
                            self.edit_test_and_split_edge(k, b, e, vertex::point(b, v)?, this_tol)?;

                        // when split created a new vertex
                        if let Some(new_v) = split.new_vertex {
                            // set new vertex tolerance (SM_USE_OLDTOL) and add it to the
                            // candidates
                            let new_tol =
                                smos_max(vertex::tolerance(b, v)?, vertex::tolerance(b, new_v)?);
                            let split_report = if self.report_gaps.is_some() {
                                let range = edge::interval(b, e)?;
                                let parameter = if edge::start_vertex(b, e)? == Some(new_v) {
                                    range.min()
                                } else if edge::end_vertex(b, e)? == Some(new_v) {
                                    range.max()
                                } else {
                                    return Err(SolidError::invalid_input(
                                        "heal::stitch::bounds",
                                        "split vertex is not on either resulting edge end",
                                    ));
                                };
                                Some((
                                    vertex::tolerance(b, new_v)?,
                                    super::bounds::point_at_curve(
                                        vertex::point(b, v)?,
                                        curve_of(b, e)?,
                                        parameter,
                                    )?,
                                ))
                            } else {
                                None
                            };
                            vertex::set_tolerance(b, new_v, zone_tol3d(k, new_tol), true, true)?;
                            if let Some((pre, bound)) = split_report {
                                let after = vertex::tolerance(b, new_v)?;
                                self.record_gap(
                                    ClosedGapKind::Split {
                                        edge: e,
                                        created: new_v,
                                    },
                                    bound,
                                    pre,
                                    after,
                                )?;
                            }
                            more_work_needed = true;

                            cand_vertices.push(new_v);
                            if !candidate_vtx {
                                cand_vertices.push(v);
                                if self.per_entity_candidate_split {
                                    candidate_vtx = true;
                                }
                            }
                        }

                        // when split created a new edge
                        if let Some(new_e) = split.new_edge {
                            // add new edge->curve to edge spatial tree
                            let mut ebox = edge_box(k, b, new_e)?;
                            if self.per_entity_candidate_split {
                                ebox.expand_absolute(edge::tolerance(b, new_e)?);
                            }
                            edge_tree.add_to_spatial_tree(
                                &ebox,
                                Some(new_e),
                                NodeGeomType::default(),
                            )?;

                            cand_edges.push(new_e);
                            if !candidate_edge {
                                cand_edges.push(e);
                            }
                        }
                    }
                }
            }

            // Now glue coincident vertices, including those created in the Vertex/Edge
            // intersections, sorted along the unit (1,1,1) vector so that the parameter
            // corresponds to 3d distance.
            let s_vec = Vec3::new(1.0, 1.0, 1.0).unitize()?;

            let wire_edges = bp1::wire_edges(b, None)?;

            // for every vertex - label lamina vertices and store common line
            // projection parameter for later sorting
            let mut vertices: Vec<Option<VertexId>> =
                bp1::vertices(b, None)?.into_iter().map(Some).collect();
            let mut is_lamina_vertex: Vec<bool> = Vec::new();
            let mut sort_param: Vec<f64> = Vec::new();
            for &v in vertices.iter().flatten() {
                // lamina vertex := a vertex with one or more lamina edges
                is_lamina_vertex.push(vertex::is_lamina_vertex(b, v)?);
                // wire vertex := a vertex with only wire edges
                if vertex::is_wire_vertex(b, v)? {
                    has_wire_vertex = true;
                }
                sort_param.push(s_vec.dot(vertex::point(b, v)?));
            }

            // sorted index of the vertices by projection parameter; sort only lamina
            // vertices when making manifold solids, unless there's a wire vertex
            let skip_non_lamina = !has_wire_vertex && self.making_manifold_solid;
            let sorted = sort_by_param(
                vertices.len(),
                |ii| skip_non_lamina && !is_lamina_vertex.get(ii).copied().unwrap_or(false),
                &sort_param,
            )?;

            // for every vertex - build list of coincident vertices, then stitch (glue
            // or squeeze) them
            let mut coin_vertices: Vec<VertexId> = Vec::new();
            // (not upstream) every glue of the pass in one edit scope, where the caller gave no
            // edit context: a scope takes and gives back every attribute of the B-rep, which a
            // sew of tagged sheets has on every face and edge.
            let own_scope = self.edits.is_none() && !k.context.notify_is_lent();
            let mut glue_vertices = |k: &mut Kernel,
                                     b: &mut Brep,
                                     mut env: Option<&mut edge::NotifyEnv<'_>>|
             -> Result<()> {
                for ii in 0..sorted.len() {
                    let s_ii = at(&sorted, ii)?;
                    // skip vertices already processed
                    let Some(mut v) = at(&vertices, s_ii)? else {
                        continue;
                    };
                    // mark this vertex
                    set_none(&mut vertices, s_ii)?;

                    let v_param = at(&sort_param, s_ii)?;

                    // load sCoinVertices with all vertices coincident with pV
                    coin_vertices.clear();
                    let mut near: Vec<(usize, VertexId, f64)> = Vec::new();
                    for jj in ii + 1..sorted.len() {
                        let s_jj = at(&sorted, jj)?;
                        let tv_param = at(&sort_param, s_jj)?;
                        // skip vertices already tested
                        let Some(test_v) = at(&vertices, s_jj)? else {
                            continue;
                        };

                        let test_tol = if self.strict_tolerance {
                            tol_3d
                        } else {
                            smos_max(
                                tol_3d,
                                vertex::tolerance(b, test_v)? + vertex::tolerance(b, v)?,
                            )
                        };

                        // done looking when pTestV is too far along the vector
                        if tv_param - v_param > test_tol {
                            break;
                        }

                        let dist = vertex::point(b, v)?.distance(vertex::point(b, test_v)?);

                        // when vertices are within tolerance
                        if dist < test_tol {
                            near.push((s_jj, test_v, dist));
                        } else if let Some(min_gap) = out.min_unstitched_vert_gap.as_mut() {
                            if dist < *min_gap {
                                *min_gap = dist;
                            }
                        }
                    }
                    for &(s_jj, test_v, dist) in &near {
                        // Not upstream: a vertex an edge of the body joins pV to, nearer than the two
                        // vertices' tolerances added but not within the stitch's own, is not glued to it
                        // ([`edge_joins`]); it is left for its own turn
                        if self.keep_edge_ends
                            && !self.squeeze_small_edges
                            && dist >= tol_3d
                            && edge_joins(b, v, test_v, dist, &near)?
                        {
                            if let Some(min_gap) = out.min_unstitched_vert_gap.as_mut() {
                                if dist < *min_gap {
                                    *min_gap = dist;
                                }
                            }
                            continue;
                        }
                        coin_vertices.push(test_v);
                        set_none(&mut vertices, s_jj)?;
                        if dist > out.max_vertex_gap {
                            out.max_vertex_gap = dist;
                        }
                    }

                    // when stitching is restricted to a candidate list and pV is not on it,
                    // keep only the coincident vertices on the list
                    if candidate_vertices.is_some()
                        && !coin_vertices.is_empty()
                        && !cand_vertices.contains(&v)
                    {
                        coin_vertices.retain(|cv| cand_vertices.contains(cv));
                    }

                    // Now glue (or squeeze) every vertex that is coincident with pV.
                    for jj in 0..coin_vertices.len() {
                        let cv = at(&coin_vertices, jj)?;

                        // when m_bMakingManifoldSolid - only glue pairs of Lamina vertices or
                        // wire vertices; else glue all pairs of coincident vertices
                        if self.making_manifold_solid
                            && !((vertex::is_lamina_vertex(b, v)?
                                && vertex::is_lamina_vertex(b, cv)?)
                                || (vertex::is_wire_vertex(b, v)?
                                    || vertex::is_wire_vertex(b, cv)?))
                        {
                            continue;
                        }

                        let dist_to_v = vertex::point(b, v)?.distance(vertex::point(b, cv)?);

                        // select the vertex to keep
                        let choice = self.callback().select_topology_to_keep(
                            k,
                            b,
                            EntityRef::Vertex(v),
                            EntityRef::Vertex(cv),
                            dist_to_v,
                        )?;

                        // skip vertices farther apart than allowed stitching tolerance +
                        // vertex tolerances
                        let this_tol = if self.strict_tolerance {
                            tol_3d
                        } else {
                            smos_max(tol_3d, vertex::tolerance(b, v)? + vertex::tolerance(b, cv)?)
                        };
                        if choice.max_distance > this_tol {
                            if let Some(min_gap) = out.min_unstitched_vert_gap.as_mut() {
                                if dist_to_v < *min_gap {
                                    *min_gap = dist_to_v;
                                }
                            }
                            continue; // Don't stitch it if distance gets too big.
                        }

                        let (do_glue, do_squeeze, squeeze_edge) =
                            glue_or_squeeze(k, b, v, cv, dist_to_v)?;

                        // skip squeezing vertices when m_bSqueezeSmallEdges is FALSE
                        if do_squeeze && !self.squeeze_small_edges {
                            continue;
                        }

                        // (not upstream, #2975) capture the closure record's operands
                        // before nothing else deflects them, and read the surviving
                        // entity's tolerance after.
                        let kept = if choice.keep_first { v } else { cv };
                        let deleted = if choice.keep_first { cv } else { v };
                        let pair_report = if self.report_gaps.is_some() && (do_glue || do_squeeze) {
                            Some((
                                vertex::tolerance(b, kept)?,
                                if do_squeeze {
                                    if let Some(e) = squeeze_edge {
                                        super::bounds::curve_to_point(
                                            curve_of(b, e)?,
                                            &edge::interval(b, e)?,
                                            vertex::point(b, kept)?,
                                        )?
                                    } else {
                                        super::bounds::points(
                                            vertex::point(b, kept)?,
                                            vertex::point(b, deleted)?,
                                        )?
                                    }
                                } else {
                                    super::bounds::points(
                                        vertex::point(b, kept)?,
                                        vertex::point(b, deleted)?,
                                    )?
                                },
                                if do_glue {
                                    ClosedGapKind::Vertex { kept, deleted }
                                } else {
                                    ClosedGapKind::Squeezed { kept, deleted }
                                },
                            ))
                        } else {
                            None
                        };

                        // squeeze or glue vertices together (make pV the retained vertex)
                        if choice.keep_first {
                            if do_squeeze {
                                self.edit_squeeze_edge(k, b, squeeze_edge, v, env.as_deref_mut())?;
                            } else if do_glue {
                                self.edit_glue_vertices(
                                    k,
                                    b,
                                    v,
                                    cv,
                                    Some(&wire_edges),
                                    env.as_deref_mut(),
                                )?;
                            }
                        } else {
                            if do_squeeze {
                                self.edit_squeeze_edge(k, b, squeeze_edge, cv, env.as_deref_mut())?;
                            } else if do_glue {
                                self.edit_glue_vertices(
                                    k,
                                    b,
                                    cv,
                                    v,
                                    Some(&wire_edges),
                                    env.as_deref_mut(),
                                )?;
                            }
                            v = cv;
                        }
                        if let Some((pre, bound, kind)) = pair_report {
                            let after = vertex::tolerance(b, v)?;
                            self.record_gap(kind, bound, pre, after)?;
                        }

                        // The surviving vertex (which is pV) should be a candidate.
                        if candidate_vertices.is_some() {
                            add_unique(&mut cand_vertices, v);
                        }
                    }
                }
                Ok(())
            };
            if own_scope {
                crate::topology::brep::p3::with_kernel_callbacks(k, b, |k, b, env| {
                    glue_vertices(k, b, Some(env))
                })?;
            } else {
                glue_vertices(k, b, None)?;
            }

            // next: glue edges; because vertices have been glued, all edge pairs to be
            // glued are connected to common vertices at both their ends. (not upstream,
            // #38412) The pairs asked for first go first, at every vertex, so that no
            // other pair takes one of their edges.
            let rounds: &[bool] = if self.join_first.is_empty() {
                &[false]
            } else {
                &[true, false]
            };
            // (not upstream) all rounds in one run, as the vertices' (`EdgeGlues`): each glue
            // reads the B-rep as the one before left it, and the run ends whatever they return
            let mut run = self.edits.is_none().then(|| EdgeGlues::begin(k, b));
            let mut glue =
                |k: &mut Kernel, b: &mut Brep, v, asked_only: bool, pairing: Pairing<'_>| {
                    self.glue_edges_at_vertex(
                        k,
                        b,
                        v,
                        asked_only,
                        pairing,
                        candidate_edges.is_some(),
                        &mut cand_edges,
                        &mut modified_faces,
                        out,
                        run.as_mut(),
                    )
                };
            let glued = (|| {
                for &asked_only in rounds {
                    let vertices = bp1::vertices(b, None)?;
                    let mut pending = PendingFans::default();
                    for v in vertices {
                        glue(k, b, v, asked_only, Pairing::Collect(&mut pending))?;
                    }
                    if !asked_only {
                        let released = pending.release_open_crosses(k, b)?;
                        pending.fans.sort_by(|a, b| compare_xyz(a.point, b.point));
                        for fan in core::mem::take(&mut pending.fans) {
                            fan.partition(k, b, &mut pending.fans)?;
                        }
                        let directions = pending.orientations(k, b)?;
                        for fan in &pending.fans {
                            glue(k, b, fan.vertex, false, Pairing::Fan(fan, &directions))?;
                        }
                        for v in released {
                            glue(k, b, v, false, Pairing::Plain)?;
                        }
                    }
                }
                Ok::<_, SolidError>(())
            })();
            let restored = run.map_or(Ok(()), |run| run.end(k, b));
            glued?;
            restored?;
        }

        // count the number of lamina edges in modified Brep
        for e in bp1::edges(b, None)? {
            if edge::is_lamina(b, e)? {
                out.lamina_edges += 1;
            }
        }

        // if edges were stitched - notify all modified Brep faces of impending change
        if out.stitched_edges > 0 {
            ignore_status(self.edit_brep_pre_edit(k, b))?;
            for f in bp1::faces(b, None)? {
                ignore_status(self.edit_face_notify(
                    b,
                    f,
                    NotifyOperation::PreEdit,
                    Some(EntityRef::Face(f)),
                    None,
                ))?;
            }
        }

        // when asked - find and set the infinite region by classifying a ray from a
        // point outside the Brep
        let regions = bp1::regions(b, None)?.len();
        if self.do_region_nesting && regions > 1 {
            // Not upstream (WR-21540, as WR-569 for `stitch_into_solid`): each closed shell
            // the glue closed split off a new region, solid, and upstream only finds the
            // infinite region, so the region inside a shell nested in another (a cavity)
            // stays solid. When the faces came in loose and no lamina edge is left and
            // every shell is closed, the regions are a nested solid model: material inside
            // the outer shell, a void inside a shell within it, and so on. The flags are
            // set once the gluing is done, from the nesting alone: a split cannot tell
            // them, as a cavity's shell may close before the shell around it. A B-rep that
            // came in with regions keeps their flags (a solid enclosed in material stays a
            // solid, which a defeature then refuses). With two regions both settings give
            // the same flags.
            let nested = loose && regions > 2 && out.lamina_edges == 0 && every_shell_closed(b)?;
            let void_setting = if nested {
                SetRegionVoidType::NestedSolid
            } else {
                SetRegionVoidType::InfiniteRegionSwap
            };
            let old = b.editing_enabled();
            b.set_editing_enabled(false);
            // (not upstream) one closed solid whose maker named a face use on its outside
            // (`outside`): the region that face use bounds is the infinite one, and no ray
            // is fired to find it again
            let known = if regions == 2 && out.lamina_edges == 0 {
                self.known_outside_region(b)
            } else {
                Ok(None)
            };
            let r = known.and_then(|known| match known {
                Some(region) => {
                    bp1::reset_infinite_region(k, b, Some(region), void_setting)?;
                    seam_trims(k, b)
                }
                None => find_and_set_infinite_region_with_identity(
                    k,
                    b,
                    self.query_identity,
                    None,
                    void_setting,
                    None,
                ),
            });
            b.set_editing_enabled(old);
            r?;
        }

        // (removing the modified faces' UV trim curves is commented out upstream)
        let _ = modified_faces;
        Ok(())
    }

    /// `DoStitching`'s edge gluing at one vertex: while a glue succeeded, rescans the
    /// vertex's edges for pairs sharing the other vertex too, within
    /// `max(stitch tol, summed edge tolerances)`. With `asked_only` (not upstream) only
    /// the pairs of [`Stitch::join_first`], whatever other edge lies between them round
    /// the curve: the caller asked for them.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream loop
    fn glue_edges_at_vertex(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        v: VertexId,
        asked_only: bool,
        mut pairing: Pairing<'_>,
        restricted: bool,
        cand_edges: &mut Vec<EdgeId>,
        modified_faces: &mut Vec<FaceId>,
        out: &mut Stitching,
        mut run: Option<&mut EdgeGlues>,
    ) -> Result<()> {
        let tol_3d = self.stitch_tol_3d();
        let bound = b.edge_list().len().saturating_add(2);
        let mut passes = 0usize;
        let mut done_with_vertex = false;

        // while using this vertex to find glueable edge pairs
        while !done_with_vertex {
            passes += 1;
            if passes > bound {
                return Err(SolidError::invalid_input(
                    OP,
                    "edge glue rescan bound exceeded",
                ));
            }
            done_with_vertex = true;

            let mut edges = vertex::edges(b, v, None)?;
            match &pairing {
                Pairing::Collect(pending) => edges.retain(|e| !pending.edges.contains(e)),
                Pairing::Fan(fan, _) => {
                    let mut active = Vec::new();
                    for m in &fan.members {
                        if edges.contains(&m.edge) && edge::is_lamina(b, m.edge)? {
                            active.push(m.edge);
                        }
                    }
                    edges = active;
                }
                Pairing::Plain => {}
            }
            let mut v_edges: Vec<Option<EdgeId>> = edges.into_iter().map(Some).collect();

            // for every vertex->edge[jj]
            for jj in 0..v_edges.len() {
                // skip edges already processed
                let Some(mut e) = at(&v_edges, jj)? else {
                    continue;
                };

                // If we are making a manifold solid only stitch lamina and wire edges
                if self.making_manifold_solid && !(edge::is_lamina(b, e)? || edge::is_wire(b, e)?) {
                    continue;
                }

                // iter every other vertex->edge[kk]
                for kk in jj + 1..v_edges.len() {
                    // skip edges already processed
                    let Some(test_e) = at(&v_edges, kk)? else {
                        continue;
                    };

                    if self.making_manifold_solid
                        && !(edge::is_lamina(b, test_e)? || edge::is_wire(b, test_e)?)
                    {
                        continue;
                    }

                    if let Pairing::Fan(_, sides) = &pairing {
                        if sides.get(&e) == sides.get(&test_e) {
                            continue;
                        }
                    }

                    // skip edges that don't share common vertices on both ends
                    if edge::other_vertex(b, e, Some(v))? != edge::other_vertex(b, test_e, Some(v))?
                    {
                        continue;
                    }

                    if asked_only && !self.asks_for(k, b, e, test_e)? {
                        continue;
                    }

                    // Skip this one if there is a Candidate list and neither the edge
                    // nor its mate is on it.
                    if restricted && !cand_edges.contains(&test_e) && !cand_edges.contains(&e) {
                        continue;
                    }

                    let e_ivl = edge::interval(b, e)?;
                    let te_ivl = edge::interval(b, test_e)?;
                    let e_curve = curve_of(b, e)?;
                    let te_curve = curve_of(b, test_e)?;

                    // select new tolerance
                    let this_tol = if self.strict_tolerance {
                        tol_3d
                    } else {
                        smos_max(tol_3d, edge::tolerance(b, test_e)? + edge::tolerance(b, e)?)
                    };

                    let mid_pnt = e_curve.evaluate_point(k, e_ivl.evaluate(0.5))?;

                    // If we're finding pdMinUnstitchedEdgeGap, collect every solution.
                    let guess = te_ivl.mid();
                    let drop_tol = if out.min_unstitched_edge_gap.is_none() {
                        this_tol
                    } else {
                        BIG_DOUBLE
                    };

                    // skip edge pair if pE->midPoint is not within tolerance of pTestE
                    let dropped = match te_curve.drop_point(
                        k,
                        &te_ivl,
                        mid_pnt,
                        None,
                        drop_tol,
                        Some(guess),
                        SolverOperation::Minimize,
                    ) {
                        Ok(d) if d.success => d,
                        Err(err) if err.is_unported_or_cancelled() => return Err(err),
                        // no drop point, or a failing status
                        Ok(_) | Err(_) => continue,
                    };
                    let mut dist_to_curve = dropped.distance;

                    if dist_to_curve > this_tol {
                        if let Some(min_gap) = out.min_unstitched_edge_gap.as_mut() {
                            if dist_to_curve < *min_gap {
                                *min_gap = dist_to_curve;
                            }
                        }
                        continue;
                    }

                    // Check relative orientation of the edge curves.
                    let pv = e_curve.evaluate(k, e_ivl.evaluate(0.5), 1, true, true)?;
                    let pv_test = te_curve.evaluate(k, dropped.parameter, 1, true, true)?;

                    let mut orientation = OrientType::Same;
                    let mut t_start = te_ivl.min();
                    let mut t_end = te_ivl.max();
                    if tangent(&pv)?.dot(tangent(&pv_test)?) < 0.0 {
                        orientation = OrientType::Opposite;
                        core::mem::swap(&mut t_start, &mut t_end);
                    }

                    // skip edge pairs not within tolerance of one another
                    let edges_are_lines = (e_curve.degree()? == 1
                        && e_curve.number_natural_knots(k)? == 4)
                        && (te_curve.degree()? == 1 && te_curve.number_natural_knots(k)? == 4);
                    dist_to_curve = 0.0;
                    if !edges_are_lines {
                        // do a quick 5 point distance check
                        dist_to_curve = e_curve
                            .curve_max_distance_between(
                                k,
                                &e_ivl,
                                te_curve,
                                t_start,
                                t_end,
                                5,
                                Some(this_tol),
                            )?
                            .distance;
                        if dist_to_curve > this_tol {
                            if let Some(min_gap) = out.min_unstitched_edge_gap.as_mut() {
                                if dist_to_curve < *min_gap {
                                    *min_gap = dist_to_curve;
                                }
                            }
                            continue;
                        }

                        // when asked - do a precise distance check
                        if !self.fast_edge_compare {
                            dist_to_curve = e_curve
                                .curve_max_distance_between(
                                    k,
                                    &e_ivl,
                                    te_curve,
                                    t_start,
                                    t_end,
                                    0,
                                    Some(this_tol),
                                )?
                                .distance;
                            if dist_to_curve > this_tol {
                                if let Some(min_gap) = out.min_unstitched_edge_gap.as_mut() {
                                    if dist_to_curve < *min_gap {
                                        *min_gap = dist_to_curve;
                                    }
                                }
                                continue;
                            }
                        }
                    }

                    // (not upstream) skip a pair that another lamina edge on the same
                    // curve lies between on both sides round it
                    if !asked_only && edge::is_lamina(b, e)? && edge::is_lamina(b, test_e)? {
                        let mut others = Vec::new();
                        for o in v_edges.iter().flatten().copied() {
                            if o != e
                                && o != test_e
                                && edge::is_lamina(b, o)?
                                && edge::other_vertex(b, o, Some(v))?
                                    == edge::other_vertex(b, e, Some(v))?
                            {
                                others.push(o);
                            }
                        }
                        let glue = RadialGlue {
                            point: mid_pnt,
                            axis: tangent(&pv)?,
                            tolerance: tol_3d,
                            strict: self.strict_tolerance,
                            fast: self.fast_edge_compare,
                        };
                        if self.making_manifold_solid && !others.is_empty() {
                            if let Pairing::Collect(pending) = &mut pairing {
                                if let Some(fan) = Fan::collect(
                                    k,
                                    b,
                                    v,
                                    &glue,
                                    [e, test_e],
                                    &others,
                                    restricted.then_some(cand_edges.as_slice()),
                                )? {
                                    pending.edges.extend(fan.members.iter().map(|m| m.edge));
                                    pending.fans.push(fan);
                                    for slot in &mut v_edges {
                                        if slot.is_some_and(|id| pending.edges.contains(&id)) {
                                            *slot = None;
                                        }
                                    }
                                    break;
                                }
                            }
                        }
                        if glue.crosses(
                            k,
                            b,
                            (e, e_ivl.evaluate(0.5)),
                            (test_e, dropped.parameter),
                            &others,
                        )? {
                            continue;
                        }
                    }

                    // If make it here then we need to glue edges; save the maxEdgeGap
                    if dist_to_curve > out.max_edge_gap {
                        out.max_edge_gap = dist_to_curve;
                    }

                    // skip edges farther apart than the dMaxDistance
                    let choice = self.callback().select_topology_to_keep(
                        k,
                        b,
                        EntityRef::Edge(e),
                        EntityRef::Edge(test_e),
                        this_tol,
                    )?;
                    if choice.max_distance > this_tol {
                        if let Some(min_gap) = out.min_unstitched_edge_gap.as_mut() {
                            if choice.max_distance < *min_gap {
                                *min_gap = choice.max_distance;
                            }
                        }
                        continue;
                    }

                    // branch on which edge to keep
                    let (keep, delete, deleted_slot) = if choice.keep_first {
                        (e, test_e, kk)
                    } else {
                        (test_e, e, jj)
                    };
                    // place every deleted edge's face on ModifiedFaces list
                    for f in edge::faces(b, delete, None)? {
                        add_unique(modified_faces, f);
                    }
                    // (not upstream, #2975) capture the closure's operands before the
                    // glue, and the kept edge's tolerance after.
                    let edge_report = if self.report_gaps.is_some() {
                        Some((
                            edge::tolerance(b, keep)?,
                            super::bounds::curves(
                                curve_of(b, e)?,
                                [e_ivl.min(), e_ivl.max()],
                                curve_of(b, test_e)?,
                                [t_start, t_end],
                            )?,
                        ))
                    } else {
                        None
                    };
                    match self.edit_glue_edges(
                        k,
                        b,
                        keep,
                        orientation,
                        dist_to_curve,
                        self.do_region_nesting,
                        // (one solid with a known outside: no ray at its closing glue)
                        self.outside
                            .map_or(InfiniteHalf::Searched, InfiniteHalf::Of),
                        delete,
                        None, // header default pInsideFaceuses = NULL
                        run.as_deref_mut(),
                    ) {
                        Ok(()) => {
                            if !choice.keep_first {
                                *v_edges
                                    .get_mut(jj)
                                    .ok_or_else(|| deref("index outside the list"))? = Some(test_e);
                                e = test_e;
                            }
                            set_none(&mut v_edges, kk)?;
                            done_with_vertex = false;
                            if let Some((pre, bound)) = edge_report {
                                let after = edge::tolerance(b, e)?;
                                self.record_gap(
                                    ClosedGapKind::Edge {
                                        kept: e,
                                        deleted: delete,
                                    },
                                    bound,
                                    pre,
                                    after,
                                )?;
                            }
                        }
                        Err(err) if err.is_unported_or_cancelled() => return Err(err),
                        Err(err) if !self.ignore_problems => {
                            return Err(Failure::new(OP, HealFailure::EdgesNotGlued)
                                .caused_by(err)
                                .into_error())
                        }
                        Err(_) => {
                            // forget the deleted edge when the failed glue removed it
                            if let Some(slot) = at(&v_edges, deleted_slot)? {
                                if !bp1::edges(b, None)?.contains(&slot) {
                                    set_none(&mut v_edges, deleted_slot)?;
                                }
                            }
                        }
                    }

                    // add the surviving edge, pE, to list of candidate edges
                    if restricted {
                        cand_edges.push(e);
                    }

                    // increment the number of glue edge attempts
                    out.stitched_edges += 1;

                    if !done_with_vertex {
                        break;
                    }
                }

                if !done_with_vertex {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Whether [`Stitch::join_first`] asks for the edges `e` and `other` to be glued: each
    /// bounds one face, the two are a pair of the list, and `e` runs through its point.
    fn asks_for(&self, k: &mut Kernel, b: &Brep, e: EdgeId, other: EdgeId) -> Result<bool> {
        let (on_e, on_other) = (edge::faces(b, e, None)?, edge::faces(b, other, None)?);
        let (&[x], &[y]) = (on_e.as_slice(), on_other.as_slice()) else {
            return Ok(false);
        };
        let pair = face_pair(x, y);
        for join in &self.join_first {
            let [a, c] = join.faces;
            if face_pair(a, c) == pair
                && parameter_at(k, b, e, join.at, self.stitch_tol_3d())?.is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `StitchVertexPairs` (one-list overload): glues (or, with
    /// [`Stitch::squeeze_small_edges`], squeezes) each vertex of `list` to the later
    /// ones within `max(stitch tol, summed vertex tolerances)` along the unit `(1,2,3)`
    /// direction, as `DoStitching` does; when making a manifold solid only lamina pairs
    /// and pairs with a wire vertex. Glued entries become `None`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `list` holds no vertex with a B-rep; those of the callback and
    /// the gluing (`SER`).
    pub fn stitch_vertex_list(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        list: &mut [Option<VertexId>],
    ) -> Result<VertexList> {
        // Init outputs.
        let mut out = VertexList {
            surviving: Vec::new(),
            deleted: Vec::new(),
            deleted_edges: Vec::new(),
            max_vertex_gap: 0.0,
            min_unstitched_vert_gap: BIG_DOUBLE,
        };
        let tol_3d = self.stitch_tol_3d();

        let n = list.len();
        if n < 1 {
            return Ok(out);
        }

        // Get Brep pointer from the first non-null entry.
        let mut has_brep = false;
        if let Some(&v) = list.iter().flatten().next() {
            has_brep = vertex::brep(b, v)?.is_some();
        }
        if !has_brep {
            return Err(SolidError::heal(OP, HealFailure::NotInBrep)); // we'll flag this as an error.
        }

        // Sort on (1,2,3), unitized so that parameter differences are 3d distances.
        // (upstream ignores Unitize's status here)
        let s_vec =
            ignored(Vec3::new(1.0, 2.0, 3.0).unitize())?.unwrap_or(Vec3::new(1.0, 2.0, 3.0));

        // Precompute lamina flag (read by nothing) and sort value; the min/max
        // parameters upstream keeps for boxing are never read either.
        let mut sort_param: Vec<f64> = Vec::new();
        for v in list.iter() {
            let Some(v) = *v else {
                sort_param.push(0.0);
                continue;
            };
            vertex::is_lamina_vertex(b, v)?;
            sort_param.push(s_vec.dot(vertex::point(b, v)?));
        }

        // Now sort the list by projection param.
        let sorted = sort_by_param(
            n,
            |ii| list.get(ii).copied().flatten().is_none(),
            &sort_param,
        )?;

        let mut coin_vertices: Vec<VertexId> = Vec::new();
        for ii in 0..sorted.len() {
            let s_ii = at(&sorted, ii)?;
            // skip vertices already processed
            let Some(mut v) = at(list, s_ii)? else {
                continue;
            };
            let v_param = at(&sort_param, s_ii)?;

            // load sCoinVertices with all vertices coincident with pV
            coin_vertices.clear();
            let mut near: Vec<(usize, VertexId, f64)> = Vec::new();
            for jj in ii + 1..sorted.len() {
                let s_jj = at(&sorted, jj)?;
                let Some(test_v) = at(list, s_jj)? else {
                    continue;
                };
                let tv_param = at(&sort_param, s_jj)?;

                let test_tol = smos_max(
                    tol_3d,
                    vertex::tolerance(b, test_v)? + vertex::tolerance(b, v)?,
                );

                // done looking when pTestV is too far along the vector; since the
                // params are projected to (1,2,3), need 3x tol to ensure no coincidence
                if tv_param - v_param > test_tol * 3.0 {
                    break;
                }

                let dist = vertex::point(b, v)?.distance(vertex::point(b, test_v)?);

                // when vertices are within tolerance
                if dist < test_tol {
                    near.push((s_jj, test_v, dist));
                } else if dist < out.min_unstitched_vert_gap {
                    out.min_unstitched_vert_gap = dist;
                }
            }
            for &(s_jj, test_v, dist) in &near {
                // Not upstream: a vertex an edge of the body joins pV to, nearer than the two
                // vertices' tolerances added but not within the stitch's own, is not glued to it
                // ([`edge_joins`]); it is left for its own turn
                if self.keep_edge_ends
                    && !self.squeeze_small_edges
                    && dist >= tol_3d
                    && edge_joins(b, v, test_v, dist, &near)?
                {
                    if dist < out.min_unstitched_vert_gap {
                        out.min_unstitched_vert_gap = dist;
                    }
                    continue;
                }
                coin_vertices.push(test_v);
                set_none(list, s_jj)?;
                if dist > out.max_vertex_gap {
                    out.max_vertex_gap = dist;
                }
            }

            // Now glue (or squeeze) every vertex that is coincident with pV.
            for jj in 0..coin_vertices.len() {
                let cv = at(&coin_vertices, jj)?;

                if v == cv {
                    set_none(list, s_ii)?;
                    continue;
                }

                // when m_bMakingManifoldSolid - only glue pairs of Lamina vertices or
                // wire vertices; else glue all pairs of coincident vertices
                if self.making_manifold_solid
                    && !((vertex::is_lamina_vertex(b, v)? && vertex::is_lamina_vertex(b, cv)?)
                        || (vertex::is_wire_vertex(b, v)? || vertex::is_wire_vertex(b, cv)?))
                {
                    continue;
                }

                // select the vertex to keep
                let dist_to_v = vertex::point(b, v)?.distance(vertex::point(b, cv)?);
                let choice = self.callback().select_topology_to_keep(
                    k,
                    b,
                    EntityRef::Vertex(v),
                    EntityRef::Vertex(cv),
                    dist_to_v,
                )?;

                // skip vertices farther apart than allowed stitching tolerance + vertex
                // tolerances
                let this_tol =
                    smos_max(tol_3d, vertex::tolerance(b, v)? + vertex::tolerance(b, cv)?);
                if choice.max_distance > this_tol {
                    if dist_to_v < out.min_unstitched_vert_gap {
                        out.min_unstitched_vert_gap = dist_to_v;
                    }
                    continue; // Don't stitch it if distance gets too big.
                }

                let (do_glue, do_squeeze, squeeze_edge) = glue_or_squeeze(k, b, v, cv, dist_to_v)?;

                // skip squeezing vertices when m_bSqueezeSmallEdges is set to FALSE
                if do_squeeze && !self.squeeze_small_edges {
                    continue;
                }

                // squeeze or glue vertices together (make pV the retained vertex)
                if choice.keep_first {
                    if do_squeeze {
                        self.edit_squeeze_edge(k, b, squeeze_edge, v, None)?;
                    } else if do_glue {
                        self.edit_glue_vertices(k, b, v, cv, None, None)?;
                    }
                    out.deleted.push(cv);
                } else {
                    if do_squeeze {
                        self.edit_squeeze_edge(k, b, squeeze_edge, cv, None)?;
                    } else if do_glue {
                        self.edit_glue_vertices(k, b, cv, v, None, None)?;
                    }
                    out.deleted.push(v);
                    v = cv;
                }

                // update output (the first short edge is reported even when a second
                // one cancelled the squeeze)
                if let Some(se) = squeeze_edge {
                    out.deleted_edges.push(se);
                }
                set_none(list, s_ii)?;
            }

            out.surviving.push(v);
        }
        Ok(out)
    }

    /// `SplitEdgesWithVertices`: splits each edge of `edges` that passes within
    /// `max(stitch tol, vertex + edge tolerance)` of a vertex of `verts` in its
    /// interior, moves the vertex to the midpoint of itself and the split vertex and
    /// glues the two, raising the vertex's and edges' tolerances to the gap. New edges
    /// are appended to `edges` (and tested by the later vertices); vertices that split
    /// an edge become `None`. Making a manifold solid only uses lamina or wire vertices
    /// and edges.
    ///
    /// # Errors
    ///
    /// Those of [`super::p1::test_and_split_edge`] unless [`Stitch::ignore_problems`];
    /// [`SolidError::InvalidInput`] past the per-vertex split bound.
    pub fn split_edges_with_vertices(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        verts: &mut [Option<VertexId>],
        edges: &mut Vec<Option<EdgeId>>,
    ) -> Result<SplitEdges> {
        // Init outputs.
        let mut out = SplitEdges {
            processed: Vec::new(),
            split: Vec::new(),
            new_edges: Vec::new(),
            max_vertex_gap: 0.0,
            min_unstitched_vert_gap: BIG_DOUBLE,
        };
        let tol_3d = self.stitch_tol_3d();

        let n_verts = verts.len();
        if n_verts < 1 {
            return Ok(out);
        }
        if edges.is_empty() {
            return Ok(out);
        }

        // For each vertex in the list, look for close edges.
        for ii in 0..n_verts {
            let Some(v) = at(verts, ii)? else {
                continue;
            };

            // Do not do Manifold vertices if indicated. We do allow Wire vertices though.
            if self.making_manifold_solid
                && !vertex::is_lamina_vertex(b, v)?
                && !vertex::is_wire_vertex(b, v)?
            {
                continue;
            }

            let pv_point = vertex::point(b, v)?;
            // (upstream builds a box around the vertex that nothing reads)

            let split_bound = edges.len();
            let mut splits = 0usize;
            let mut jj = 0usize;
            while jj < edges.len() {
                let Some(e) = at(edges, jj)? else {
                    jj += 1;
                    continue;
                };
                jj += 1;

                // Again, do only Lamina edges if indicated.
                if self.making_manifold_solid && !edge::is_lamina(b, e)? && !edge::is_wire(b, e)? {
                    continue;
                }

                let this_tol = smos_max(tol_3d, vertex::tolerance(b, v)? + edge::tolerance(b, e)?);

                let split = match self.edit_test_and_split_edge(k, b, e, pv_point, this_tol) {
                    Ok(s) => s,
                    Err(err) if err.is_unported_or_cancelled() => return Err(err),
                    Err(_) if self.ignore_problems => continue,
                    Err(err) => return Err(err),
                };
                let dist_to_edge = split.dist_to_edge;

                // when split created a new vertex
                if let Some(new_v) = split.new_vertex {
                    splits += 1;
                    if splits > split_bound {
                        return Err(SolidError::invalid_input(OP, "edge split bound exceeded"));
                    }

                    // Glue the new vertex to pV, and switch lists.
                    if vertex::brep(b, v)?.is_none() {
                        if self.ignore_problems {
                            continue;
                        }
                        // upstream SER(SM_SUCCESS) falls through to a null B-rep
                        return Err(deref("vertex without B-rep"));
                    }

                    // First set the position of the surviving vertex to the midpoint
                    // of the two, to keep tolerances from growing excessively — unless
                    // exactly one sits on a closed face's singular pole, in which case
                    // keep the pole position so gluing does not expose an unedged seam stub.
                    let p_v = vertex::point(b, v)?;
                    let p_new = vertex::point(b, new_v)?;
                    let v_pole = !vertex::poles_at(k, b, v, p_v)?.is_empty();
                    let new_pole = !vertex::poles_at(k, b, new_v, p_new)?.is_empty();
                    if new_pole && !v_pole {
                        self.edit_set_point(k, b, v, p_new)?;
                    } else if !v_pole || new_pole {
                        let mid = (p_v + p_new) * 0.5;
                        self.edit_set_point(k, b, v, mid)?;
                    }

                    // (status not checked upstream; passed on here, WR-658)
                    self.edit_glue_vertices(k, b, v, new_v, None, None)?;
                    out.processed.push(v);
                    set_none(verts, ii)?;

                    // Set max distance.
                    out.max_vertex_gap = smos_max(out.max_vertex_gap, dist_to_edge);

                    // (statuses not checked upstream; passed on here, WR-658)
                    update_object_tolerance(
                        k,
                        b,
                        Some(TopologyToUpdate::Vertex(v)),
                        dist_to_edge,
                        0.0,
                        v_pole != new_pole,
                    )?;
                    update_object_tolerance(
                        k,
                        b,
                        Some(TopologyToUpdate::Edge(e)),
                        dist_to_edge,
                        0.0,
                        false,
                    )?;
                } else if split.reason == SplitReason::FarFromGeom {
                    // Set min distance, if it didn't split due to being too far away
                    // (as opposed to being at a vertex).
                    out.min_unstitched_vert_gap =
                        smos_min(out.min_unstitched_vert_gap, dist_to_edge);
                }

                // Add the split edge and the new edge to the output lists.
                if let Some(new_e) = split.new_edge {
                    out.split.push(e);
                    out.new_edges.push(new_e);

                    let e_tol = edge::tolerance(b, e)?;
                    update_object_tolerance(
                        k,
                        b,
                        Some(TopologyToUpdate::Edge(new_e)),
                        dist_to_edge,
                        e_tol,
                        false,
                    )?;

                    // Also add to main Edges list: might still need processing here.
                    edges.push(Some(new_e));
                }
            }
        }
        Ok(out)
    }
}

/// The squeeze/glue decision of `DoStitching` and `StitchVertexPairs` for two
/// coincident vertices `dist` apart: glue unless they share a short (shorter than
/// `2 * dist`) edge; squeeze that edge when it is the only short one and lamina or
/// wire; neither when it is manifold or a second short edge exists. Returns
/// `(glue, squeeze, first short lamina/wire edge)`.
fn glue_or_squeeze(
    k: &Kernel,
    b: &Brep,
    v: VertexId,
    other: VertexId,
    dist: f64,
) -> Result<(bool, bool, Option<EdgeId>)> {
    let mut do_glue = true;
    let mut do_squeeze = false;
    let mut squeeze_edge = None;

    // for every common edge between the vertices
    for e in vertex::common_edges(b, v, Some(other), None)? {
        let edge_length = edge_length(k, b, e, 10)?;

        // if edge is short
        if edge_length < 2.0 * dist {
            // A second short edge connecting the two vertices: don't squeeze or glue.
            if do_squeeze {
                do_squeeze = false;
                do_glue = false;
                break;
            }

            // squeeze lamina and wire edges - don't squeeze manifold edges
            if edge::is_lamina(b, e)? || edge::is_wire(b, e)? {
                do_squeeze = true;
                do_glue = false;
                squeeze_edge = Some(e);
            } else {
                do_squeeze = false;
                do_glue = false;
            }
        }
    }
    Ok((do_glue, do_squeeze, squeeze_edge))
}

/// The start of `StitchIntoSolid`: its first stitch tolerance (a tenth of the B-rep
/// tolerance) and the bounding-box diagonal the doubling runs up to (`1/200` of it).
/// The doubling never ends when the tolerance starts at or below zero under that
/// bound (HANG-24).
///
/// # Errors
///
/// Those of `CalculateBoundingBox`.
pub fn solid_stitch_start(k: &Kernel, b: &Brep) -> Result<(f64, f64)> {
    let bbox = qbrep::calculate_bounding_box(
        k,
        b,
        BoundingBoxOptions {
            approx: true,
            ..BoundingBoxOptions::default()
        },
    )?; // TRUE: Approx is fine [B259]
    let dist = bbox.size().length();
    // This tol will be iteratively increased:
    Ok((b.tolerance() / 10.0, dist))
}

/// `SmStitch::StitchIntoSolid`: stitches with the default callback, a fast edge
/// compare, no edge splitting and manifold gluing, from a tenth of the B-rep tolerance,
/// doubling it while lamina edges remain and it is below 1/200 of the bounding box
/// diagonal. The result is a solid when no lamina edge is left and the B-rep has more
/// than one region. Such a solid is then made a nested solid model, so a closed shell
/// inside another bounds a void (WR-569; upstream leaves it solid).
///
/// # Errors
///
/// Those of `CalculateBoundingBox` and [`Stitch::do_stitching`];
/// [`SolidError::InvalidInput`] past [`MAX_TOL_DOUBLINGS`]; those of
/// `FindAndSetInfiniteRegion`.
pub fn stitch_into_solid(k: &mut Kernel, b: &mut Brep) -> Result<AdvancedStitch> {
    stitch_into_solid_with(k, b, None, false)
}

/// [`stitch_into_solid`] whose edits notify through `edits` (the caller's stores and
/// identities of `b`'s objects, as upstream's notify the objects themselves) instead
/// of the default call-local records. Not upstream: `keep_edge_ends` keeps two vertices an
/// edge joins apart where only their own tolerances put them together (`Stitch::keep_edge_ends`).
///
/// # Errors
///
/// Those of [`stitch_into_solid`].
pub fn stitch_into_solid_with(
    k: &mut Kernel,
    b: &mut Brep,
    mut edits: Option<&mut dyn super::p1::StitchEditContext>,
    keep_edge_ends: bool,
) -> Result<AdvancedStitch> {
    let mut out = AdvancedStitch {
        produces_a_solid: false,
        stitched_edges: 0,
        lamina_edges: 0,
        max_vertex_gap: 0.0,
        max_edge_gap: 0.0,
    };

    let (mut stitch_tol_3d, dist) = solid_stitch_start(k, b)?;

    // First try stitching down to 1/10000 of the size of the part.
    let mut num_lamina = 0u64;
    let mut doublings = 0u32;
    while stitch_tol_3d < dist / 200.0 {
        doublings += 1;
        if doublings > MAX_TOL_DOUBLINGS {
            return Err(SolidError::invalid_input(
                OP,
                "stitch tolerance doubling bound exceeded",
            ));
        }
        let mut callback = DefaultStitchCallback::new();
        let mut stitch = Stitch::new(&mut callback, stitch_tol_3d, true, false);
        stitch.fast_edge_compare = true;
        stitch.split_edges_with_vertices = false;
        stitch.making_manifold_solid = true;
        stitch.keep_edge_ends = keep_edge_ends;
        stitch.edits = edits
            .as_mut()
            .map(|e| &mut **e as &mut dyn super::p1::StitchEditContext);
        let r = stitch.do_stitching(k, b, None, None, MinGapRequest::default())?;
        if r.max_vertex_gap > out.max_vertex_gap {
            out.max_vertex_gap = r.max_vertex_gap;
        }
        if r.max_edge_gap > out.max_edge_gap {
            out.max_edge_gap = r.max_edge_gap;
        }
        out.stitched_edges += r.stitched_edges;
        num_lamina = r.lamina_edges;
        if num_lamina == 0 {
            break;
        }
        stitch_tol_3d *= 2.0;
    }

    if num_lamina == 0 && bp1::regions(b, None)?.len() > 1 {
        // Not upstream (WR-569; the fork's tangency-labs/smlib@351c57c): the stitching
        // found the infinite region but left the regions inside nested closed shells
        // solid, each shell where the glue put it. A solid is a nested solid model: inside
        // the outer shell is material, inside a shell within it a void, and so on, each
        // region's outer shell first.
        let old = b.editing_enabled();
        b.set_editing_enabled(false);
        let r = finalize_stitched_regions(k, b);
        b.set_editing_enabled(old);
        r?;
        out.produces_a_solid = true;
    }
    Ok(out)
}

/// The stitch's last pass classifies the outside before covering the joined edges.
/// On the two sides of one closed shell, continue with the same classified region:
/// covering the edges establishes their tolerances, which cannot change the outside.
fn finalize_stitched_regions(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    k.check_cancelled(OP)?;
    let regions = bp1::regions(b, None)?;
    if regions.len() == 2 && b.infinite_region() == regions.first().copied() {
        let shells = bp1::shells(k, b, None)?;
        match shells.as_slice() {
            [a, c]
                if b.shell(*a)?.is_faceuse_shell()
                    && b.shell(*c)?.is_faceuse_shell()
                    && b.shell(*a)?.is_closed(b, *a)?
                    && b.shell(*c)?.is_closed(b, *c)? =>
            {
                return bp1::set_region_is_void_flags_for_nested_solids(k, b);
            }
            _ => {}
        }
    }
    find_and_set_infinite_region(k, b, None, SetRegionVoidType::NestedSolid, None)
}

/// `SmStitch::StitchIntoShell`: stitches with the default callback, no region nesting,
/// a fast edge compare and small-edge squeezing (ignoring glue problems unless
/// `shell_is_well_formed`), from 1/100 of `max_stitch_tol_3d`, doubling it while
/// lamina edges remain (the last pass uses `max_stitch_tol_3d` itself).
///
/// # Errors
///
/// Those of [`Stitch::do_stitching`]; [`SolidError::InvalidInput`] past
/// [`MAX_TOL_DOUBLINGS`].
pub fn stitch_into_shell(
    k: &mut Kernel,
    b: &mut Brep,
    shell_is_well_formed: bool,
    max_stitch_tol_3d: f64,
) -> Result<AdvancedStitch> {
    stitch_into_shell_with(k, b, shell_is_well_formed, max_stitch_tol_3d, None)
}

/// [`stitch_into_shell`] whose edits notify through `edits`, as
/// [`stitch_into_solid_with`].
///
/// # Errors
///
/// Those of [`stitch_into_shell`].
pub fn stitch_into_shell_with(
    k: &mut Kernel,
    b: &mut Brep,
    shell_is_well_formed: bool,
    max_stitch_tol_3d: f64,
    mut edits: Option<&mut dyn super::p1::StitchEditContext>,
) -> Result<AdvancedStitch> {
    // init output
    let mut out = AdvancedStitch {
        produces_a_solid: false,
        stitched_edges: 0,
        lamina_edges: 0,
        max_vertex_gap: 0.0,
        max_edge_gap: 0.0,
    };

    // First stitch with tighter tolerances: start with 1/100 and double each time.
    let mut stitch_tol_3d = max_stitch_tol_3d / 100.0;

    let mut callback = DefaultStitchCallback::new();
    let mut stitch = Stitch::new(&mut callback, stitch_tol_3d, true, false);
    stitch.do_region_nesting = false;
    stitch.fast_edge_compare = true;
    stitch.ignore_problems = !shell_is_well_formed;
    stitch.validate_result = false;
    stitch.squeeze_small_edges = true;
    stitch.edits = edits
        .as_mut()
        .map(|e| &mut **e as &mut dyn super::p1::StitchEditContext);

    let mut doublings = 0u32;
    while stitch_tol_3d < max_stitch_tol_3d {
        doublings += 1;
        if doublings > MAX_TOL_DOUBLINGS {
            return Err(SolidError::invalid_input(
                OP,
                "stitch tolerance doubling bound exceeded",
            ));
        }
        if stitch_tol_3d > max_stitch_tol_3d / 2.0 {
            stitch_tol_3d = max_stitch_tol_3d;
        }

        let r = stitch.do_stitching(k, b, None, None, MinGapRequest::default())?;

        if r.max_vertex_gap > out.max_vertex_gap {
            out.max_vertex_gap = r.max_vertex_gap;
        }
        if r.max_edge_gap > out.max_edge_gap {
            out.max_edge_gap = r.max_edge_gap;
        }
        out.stitched_edges += r.stitched_edges;

        if r.lamina_edges == 0 {
            break;
        }

        stitch_tol_3d *= 2.0;
        stitch.set_stitch_tol_3d(stitch_tol_3d);
    }
    Ok(out)
}

// ---- unported callees ----------------------------------------------------------------

/// `SmBrep::DeleteFace(face, bDeleteEdgesVertices, bDoRegionNesting,
/// pOptDeletedEdgesVertices, pOptRegionToKeep)` ([`crate::topology::brep::p3::delete_face`];
/// upstream defaults `FALSE`, `TRUE`, `NULL`, `NULL`), notifying through the kernel
/// context's callbacks ([`crate::topology::brep::p3::with_kernel_callbacks`], as
/// `super::p1::squeeze_edge_to`). `deleted_edges_vertices` is reset first, as upstream,
/// and gets the deleted edges and vertices when the deletion succeeds.
pub(super) fn delete_face(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    delete_edges_vertices: bool,
    do_region_nesting: bool,
    deleted_edges_vertices: Option<&mut Vec<EntityRef>>,
    region_to_keep: Option<RegionId>,
) -> Result<()> {
    use crate::topology::brep::p3 as brep_p3;
    let options = brep_p3::DeleteFaceOptions {
        delete_edges_vertices,
        do_region_nesting,
        region_to_keep,
    };
    let mut out = deleted_edges_vertices;
    if let Some(out) = out.as_deref_mut() {
        out.clear();
    }
    let deleted = brep_p3::with_kernel_callbacks(k, b, |k, b, env| {
        let mut marks = crate::topology::topology_traverser::Marks::default();
        brep_p3::delete_face(k, b, env, &mut marks, f, options)
    })?;
    if let Some(out) = out {
        *out = deleted;
    }
    Ok(())
}

/// `SmBrep::FindAndSetInfiniteRegion(pOptShellToTest, eVoidSettingFlag, pOptBrepBBox)`
/// (upstream defaults `NULL`, `SM_VS_INFINITEREGION_SWAP`, `NULL`), on a fresh
/// [`crate::query::brep::BrepQuery`] of the B-rep.
pub fn find_and_set_infinite_region(
    k: &mut Kernel,
    b: &mut Brep,
    shell_to_test: Option<ShellId>,
    void_setting: SetRegionVoidType,
    brep_bbox: Option<&Extent3d>,
) -> Result<()> {
    find_and_set_infinite_region_with_identity(k, b, None, shell_to_test, void_setting, brep_bbox)
}

fn find_and_set_infinite_region_with_identity(
    k: &mut Kernel,
    b: &mut Brep,
    identity: Option<crate::query::brep::BrepIdentity<'_>>,
    shell_to_test: Option<ShellId>,
    void_setting: SetRegionVoidType,
    brep_bbox: Option<&Extent3d>,
) -> Result<()> {
    let query = match identity {
        Some(identity) => crate::query::brep::BrepQuery::with_proven_owners(identity, b),
        None => crate::query::brep::BrepQuery::of_brep(b),
    };
    crate::topology::brep::p5::find_and_set_infinite_region(
        k,
        b,
        &query,
        shell_to_test,
        void_setting,
        brep_bbox,
    )
}

/// Not upstream: the UV trims of the seam edges of `b` (an edge two of whose edge uses,
/// one of each mated pair, lie on one face), each made where it is missing, as the ray
/// search for the infinite region makes them when it asks each edge whether it is a seam
/// (`SmEdge::IsSeam`, which evaluates both uses' trims). A stitch, or the maker of a whole
/// sphere or torus, that takes its infinite region from a known outside face use fires no
/// such search, and its seams keep the trims it would have left: a Boolean takes an
/// operand face's exact trims over whole (tangency-labs/solidcore#488), and a seam check
/// reads them. A trim that cannot be made stays missing, as the search's own failure
/// leaves it.
pub(crate) fn seam_trims(k: &mut Kernel, b: &mut Brep) -> Result<()> {
    for e in bp1::edges(b, None)? {
        // (every other edge use, one of each mated pair, as `IsSeam` counts them)
        let uses: Vec<_> = edge::edgeuses(b, e, None, None)?
            .into_iter()
            .step_by(2)
            .collect();
        let mut faces = Vec::new();
        for &eu in &uses {
            faces.push(crate::topology::edgeuse::p1::face(b, eu)?);
        }
        for (i, &eu) in uses.iter().enumerate() {
            let face = faces.get(i).copied().flatten();
            let seam = face.is_some()
                && faces
                    .iter()
                    .enumerate()
                    .any(|(j, other)| j != i && *other == face);
            if !seam {
                continue;
            }
            let made = crate::topology::edgeuse::p3::get_or_create_uv_trim_curve(
                k, b, eu, false, false, true,
            );
            match made {
                Ok(fetch) => match fetch.status {
                    Err(e) if !e.is_failed_routine() => return Err(e),
                    _ => {}
                },
                Err(e) if !e.is_failed_routine() => return Err(e),
                Err(_) => {}
            }
        }
    }
    Ok(())
}

/// `SmFace::IsLamina` (unit `topology.face_p3`).
fn face_is_lamina(b: &Brep, f: FaceId) -> Result<bool> {
    crate::topology::face::p3::is_lamina(b, f)
}

/// `SmFace::IsDegenerate(bSkipQuickCheck, pOptZoneTol3d)` (unit `topology.face_p3`;
/// upstream defaults `FALSE`, `NULL`).
fn face_is_degenerate(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    skip_quick_check: bool,
    zone_tol_3d: Option<f64>,
) -> Result<bool> {
    crate::topology::face::p3::is_degenerate(k, b, f, skip_quick_check, zone_tol_3d)
}

/// `SmFace::Notify(eNotifyOperation, pData1, pData2, pData3)` (unit
/// `topology.face_p3`) with `pData2 = SM_NO_GET_BREP(pF)` (null), the only form used
/// here.
pub(super) fn face_notify(
    b: &mut Brep,
    f: FaceId,
    operation: NotifyOperation,
    data1: Option<EntityRef>,
    data3: Option<EntityRef>,
) -> Result<()> {
    crate::topology::loopuse::face_notify_data(b, f, operation, [data1, None, data3])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glue_or_squeeze_defaults_to_glue() {
        let k = &Kernel::default();
        // no common edge: glue
        let mut b = Brep::new();
        let v1 = b
            .add_vertex(crate::math::Point3::new(0.0, 0.0, 0.0))
            .unwrap();
        let v2 = b
            .add_vertex(crate::math::Point3::new(1.0, 0.0, 0.0))
            .unwrap();
        let (glue, squeeze, e) = glue_or_squeeze(k, &b, v1, v2, 1.0).unwrap();
        assert!(glue && !squeeze && e.is_none());
    }

    #[test]
    fn empty_lists_return_at_once() {
        let mut k = Kernel::default();
        let mut b = Brep::new();
        let mut cb = DefaultStitchCallback::new();
        let mut s = Stitch::new(&mut cb, 0.01, true, true);
        let r = s.stitch_vertex_list(&mut k, &mut b, &mut []).unwrap();
        assert!(r.surviving.is_empty() && r.min_unstitched_vert_gap == BIG_DOUBLE);
        let r = s
            .split_edges_with_vertices(&mut k, &mut b, &mut [], &mut Vec::new())
            .unwrap();
        assert!(r.processed.is_empty() && r.max_vertex_gap == 0.0);
    }

    /// A loose planar face of `b` bounded by `curves` (one loop, in order).
    fn add_planar_face(k: &mut Kernel, b: &mut Brep, curves: &[Curve]) {
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p8::{create_planar_faces_with_3d_curves, FaceBuildEnv};
        use crate::topology::loopuse::notify_ref;
        use crate::topology::topology_traverser::Marks;

        let mut state = ArenaNotifyState::new(b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let this_face = |f: FaceId| notify_ref(EntityRef::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        let region = b.infinite_region();
        create_planar_faces_with_3d_curves(k, b, region, curves, 0.01, &mut fenv).unwrap();
    }

    /// The line segments from each of `corners` to the next, round to the first.
    fn polygon(corners: &[crate::math::Point3]) -> Vec<Curve> {
        use crate::primitive::api_curves::create_line_segment;
        (0..corners.len())
            .map(|i| {
                let line = create_line_segment(corners[i], corners[(i + 1) % corners.len()]);
                Curve::from(line.unwrap())
            })
            .collect()
    }

    /// The faces of the cube `[lo, hi]^3` as loose planar faces of `b`, each loop
    /// counterclockwise about the outward normal (`inward`: about the inward one, the
    /// faces of a cavity).
    fn add_cube_faces(k: &mut Kernel, b: &mut Brep, lo: f64, hi: f64, inward: bool) {
        use crate::math::Point3;

        let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        let (a, c) = (lo, hi);
        // each face counterclockwise seen from outside the cube
        let faces = [
            [p(a, a, a), p(a, c, a), p(c, c, a), p(c, a, a)], // z = lo
            [p(a, a, c), p(c, a, c), p(c, c, c), p(a, c, c)], // z = hi
            [p(a, a, a), p(c, a, a), p(c, a, c), p(a, a, c)], // y = lo
            [p(a, c, a), p(a, c, c), p(c, c, c), p(c, c, a)], // y = hi
            [p(a, a, a), p(a, a, c), p(a, c, c), p(a, c, a)], // x = lo
            [p(c, a, a), p(c, c, a), p(c, c, c), p(c, a, c)], // x = hi
        ];
        for mut corners in faces {
            if inward {
                corners.reverse();
            }
            add_planar_face(k, b, &polygon(&corners));
        }
    }

    /// The number of `b`'s regions that are voids (`is_void == 1`).
    fn void_count(b: &Brep) -> usize {
        bp1::regions(b, None)
            .unwrap()
            .into_iter()
            .filter(|&r| b.region(r).unwrap().is_void == 1)
            .count()
    }

    /// A cube of side 10 with a cube cavity of side 4, as twelve loose faces: the stitch
    /// closes both shells. The region inside the inner shell is a void (WR-569, the fork's
    /// tangency-labs/smlib@351c57c), as is the infinite region; upstream leaves it solid.
    #[test]
    fn stitched_solid_cavity_is_a_void() {
        let build = || {
            let mut k = Kernel::default();
            let mut b = crate::topology::brep::p3::new_brep(
                &mut k,
                crate::geom::tol::USE_DEFAULT,
                crate::geom::tol::USE_DEFAULT,
            )
            .unwrap();
            add_cube_faces(&mut k, &mut b, 0.0, 10.0, false);
            add_cube_faces(&mut k, &mut b, 3.0, 7.0, true);
            let r = stitch_into_solid(&mut k, &mut b).unwrap();
            assert!(r.produces_a_solid, "{r:?}");
            assert_eq!(r.lamina_edges, 0);
            assert_eq!(bp1::regions(&b, None).unwrap().len(), 3);
            b
        };
        // the infinite region and the cavity are voids, between them the material
        assert_eq!(void_count(&build()), 2);
    }

    /// (#21540) The same twelve loose faces sewn by `SmBrep::StitchFaces`, the cavity's
    /// faces turned either way and given before or after the cube's: both shells close
    /// (twelve edges glued on each cube), and the region inside the inner shell is a void,
    /// so every face lies between material and a void. The infinite region holds the outer
    /// shell, the material region the outer shell's other side first, then the inner
    /// shell, the cavity the inner shell's other side.
    #[test]
    fn stitch_faces_leaves_a_closed_cavity_void() {
        for (inward, cavity_first) in [(true, false), (false, false), (true, true), (false, true)] {
            let case = format!("inward {inward}, cavity first {cavity_first}");
            let mut k = Kernel::default();
            let mut b = crate::topology::brep::p3::new_brep(
                &mut k,
                crate::geom::tol::USE_DEFAULT,
                crate::geom::tol::USE_DEFAULT,
            )
            .unwrap();
            if cavity_first {
                add_cube_faces(&mut k, &mut b, 3.0, 7.0, inward);
            }
            add_cube_faces(&mut k, &mut b, 0.0, 10.0, false);
            if !cavity_first {
                add_cube_faces(&mut k, &mut b, 3.0, 7.0, inward);
            }
            let r =
                crate::topology::brep::p4::stitch_faces(&mut k, &mut b, 0.01, None, false).unwrap();
            assert_eq!((r.stitched_edges, r.lamina_edges), (24, 0), "{case}");
            assert_eq!(bp1::faces(&b, None).unwrap().len(), 12, "{case}");
            let infinite = b.infinite_region().unwrap();
            let mut regions: Vec<(bool, i32, usize)> = bp1::regions(&b, None)
                .unwrap()
                .into_iter()
                .map(|r| {
                    let region = b.region(r).unwrap();
                    (r == infinite, region.is_void, region.shells.len())
                })
                .collect();
            regions.sort_unstable();
            // (infinite, void flag, shells): the material, the cavity, the infinite region
            assert_eq!(
                regions,
                vec![(false, 0, 2), (false, 1, 1), (true, 1, 1)],
                "{case}"
            );
            // the material region's first shell is its outer one, across from the infinite
            // region's shell
            let material = bp1::regions(&b, None)
                .unwrap()
                .into_iter()
                .find(|&r| b.region(r).unwrap().is_void == 0)
                .unwrap();
            let outer = b.region(material).unwrap().shells[0];
            let outside = b.region(infinite).unwrap().shells[0];
            let mated = b.shell(outer).unwrap().mated_shells(&mut k, &b).unwrap();
            assert_eq!(mated, vec![outside], "{case}");
        }
    }

    /// A sheet of n x n loose unit squares, every face and edge tagged as an operation's history
    /// tags them, sews with its attributes gone through once for the vertices and once for the
    /// edges, however many squares there are, and each face keeps its own tag. Once per glue, as
    /// before, a sew of 2,086 patches spent 7 of its 9 seconds on it.
    #[test]
    fn a_sew_goes_through_the_attributes_once_per_pass() {
        use crate::geom::attribute::{Attribute, Behavior};
        use crate::math::Point3;

        const TAG: u64 = 0x7000_0761;
        for n in [2_i32, 6] {
            let mut k = Kernel::default();
            let mut b = crate::topology::brep::p3::new_brep(
                &mut k,
                crate::geom::tol::USE_DEFAULT,
                crate::geom::tol::USE_DEFAULT,
            )
            .unwrap();
            for i in 0..n * n {
                let (x, y) = (f64::from(i % n), f64::from(i / n));
                let corners = [
                    Point3::new(x, y, 0.0),
                    Point3::new(x + 1.0, y, 0.0),
                    Point3::new(x + 1.0, y + 1.0, 0.0),
                    Point3::new(x, y + 1.0, 0.0),
                ];
                add_planar_face(&mut k, &mut b, &polygon(&corners));
            }
            let faces = b.face_list().to_vec();
            let edges = b.edge_list().to_vec();
            let tagged = faces.iter().map(|&f| EntityRef::Face(f));
            let tagged = tagged.chain(edges.iter().map(|&e| EntityRef::Edge(e)));
            for (i, e) in (0_i64..).zip(tagged) {
                b.add_attribute(e, Attribute::long(TAG, i, Behavior::Copy))
                    .unwrap();
            }
            let _ = crate::topology::brep::p2::restored::take();
            let r =
                crate::topology::brep::p4::stitch_faces(&mut k, &mut b, 0.01, None, false).unwrap();
            let times = crate::topology::brep::p2::restored::take();

            let (inner, rim) = (2 * n * (n - 1), 4 * n);
            assert_eq!(i64::from(inner), i64::from(r.stitched_edges));
            assert_eq!(i64::from(rim), i64::from(r.lamina_edges));
            assert_eq!(times, 2, "{n} x {n} squares");
            for (i, &f) in (0_i64..).zip(&faces) {
                let tags: Vec<_> = b
                    .entity_attributes(EntityRef::Face(f))
                    .into_iter()
                    .map(|(_, a)| a.long_value())
                    .collect();
                assert_eq!(tags, [Some(i)], "{n} x {n} squares, face {i}");
            }
        }
    }

    /// A quadratic with middle control point at twice the bulge has displacement
    /// 4 h t (1 - t). Only consecutive curves are within tolerance. All four
    /// continue up the same straight edge, so both stretches need two joins.
    #[test]
    fn stitch_keeps_both_pairs_in_a_chain_of_coincident_curves() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let tol = 0.01;
        let mut order = [1, 0, 2, 3];
        for _ in 0..4 {
            for _ in 0..3 {
                for _ in 0..2 {
                    let mut k = Kernel::default();
                    let mut b = crate::topology::brep::p3::new_brep(
                        &mut k,
                        crate::geom::tol::USE_DEFAULT,
                        crate::geom::tol::USE_DEFAULT,
                    )
                    .unwrap();
                    let mut labels = BTreeMap::new();
                    for i in order {
                        let h = [-0.6, 0., 0.6, 1.2][i] * tol;
                        let (x, y, inset) =
                            [(-2., 0., 0.), (0., 2., 0.), (1., 0., 0.3), (2., 0., 0.)][i];
                        let mut curves = polygon(&[
                            Vec3::new(0., 0., 0.),
                            Vec3::new(0., 0., 1.),
                            Vec3::new(0., 0., 2.),
                            Vec3::new(x, y, 2. - inset),
                            Vec3::new(x, y, inset),
                        ]);
                        let pw = vec![
                            CPoint::new(0., 0., 0., NOW),
                            CPoint::new(2. * h, 0., 0.5, NOW),
                            CPoint::new(0., 0., 1., NOW),
                        ];
                        let curve = NurbCurve::new(pw, 2, vec![0., 0., 0., 1., 1., 1.]).unwrap();
                        curves[0] = Curve::from(BSplineCurve::from_nurb(curve, 3, false));
                        add_planar_face(&mut k, &mut b, &curves);
                        for f in bp1::faces(&b, None).unwrap() {
                            labels.entry(f).or_insert(i);
                        }
                    }
                    let mut callback = DefaultStitchCallback::new();
                    let mut stitch = Stitch::new(&mut callback, tol, false, false);
                    let result = stitch
                        .do_stitching(&mut k, &mut b, None, None, MinGapRequest::default())
                        .unwrap();
                    let mut pairs = Vec::new();
                    for e in bp1::edges(&b, None).unwrap() {
                        if curve_of(&b, e).unwrap().degree().unwrap() == 2 {
                            let mut pair: Vec<_> = edge::faces(&b, e, None)
                                .unwrap()
                                .iter()
                                .map(|f| labels[f])
                                .collect();
                            pair.sort_unstable();
                            pairs.push(pair);
                        }
                    }
                    pairs.sort();
                    assert_eq!(pairs, [[0, 1], [2, 3]], "{order:?}");
                    assert_eq!(
                        (result.stitched_edges, result.lamina_edges),
                        (4, 12),
                        "{order:?}"
                    );
                    order.swap(2, 3);
                }
                order[1..].rotate_left(1);
            }
            order.rotate_left(1);
        }
    }

    /// (#2506) Four loose faces end on the z axis from the origin to (0, 0, 1): two half
    /// squares in y = 0, leaving it along +x and -x, and two half squares in x = 0
    /// bounded there by the bumps (0, ±8 t (1 - t) (t - 1/2)^2, t), leaving it along +y
    /// and -y. The bumps have the axis's end points and touch it at its mid point, but
    /// lie 0.094 off it at t = 1/4: they are not on it, so they are neither glued nor
    /// between the two faces in y = 0 round it, and those two are glued. Judging the
    /// bumps by the mid point alone counts them as on the axis, one on each side of the
    /// pair, and leaves all 16 edges lamina.
    #[test]
    fn stitch_glues_a_pair_past_curves_that_only_touch_its_mid_point() {
        use crate::math::Point3;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::primitive::api_curves::create_line_segment;

        let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        let mut k = Kernel::default();
        let mut b = crate::topology::brep::p3::new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        let (o, top) = (p(0.0, 0.0, 0.0), p(0.0, 0.0, 1.0));
        add_planar_face(
            &mut k,
            &mut b,
            &polygon(&[o, p(1.0, 0.0, 0.0), p(1.0, 0.0, 1.0), top]),
        );
        add_planar_face(
            &mut k,
            &mut b,
            &polygon(&[o, top, p(-1.0, 0.0, 1.0), p(-1.0, 0.0, 0.0)]),
        );
        for side in [1.0, -1.0] {
            // 8 t (1 - t) (t - 1/2)^2 in the Bernstein basis of degree 4, z = t
            let y = [0.0, 0.5, -2.0 / 3.0, 0.5, 0.0];
            let pw = (0..5)
                .map(|i| CPoint::new(0.0, side * y[i], i as f64 / 4.0, NOW))
                .collect();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
            let bump = BSplineCurve::from_nurb(NurbCurve::new(pw, 4, knots).unwrap(), 3, false);
            let line = |a: Point3, c: Point3| Curve::from(create_line_segment(a, c).unwrap());
            let curves = [
                Curve::from(bump),
                line(top, p(0.0, side, 1.0)),
                line(p(0.0, side, 1.0), p(0.0, side, 0.0)),
                line(p(0.0, side, 0.0), o),
            ];
            add_planar_face(&mut k, &mut b, &curves);
        }
        let r = stitch_into_shell(&mut k, &mut b, true, 0.01).unwrap();
        // 16 edges, the two in y = 0 on the axis glued into one
        let edges = bp1::edges(&b, None).unwrap();
        let mut lamina = 0;
        for &e in &edges {
            lamina += usize::from(edge::is_lamina(&b, e).unwrap());
        }
        assert_eq!((edges.len(), lamina), (15, 14), "{r:?}");
    }

    /// (#2506) A strip 0.02 wide in y = 0, from x = 0 to 0.02, and two faces leaving its
    /// long sides almost in its plane, one 0.01 above it and one 0.01 below (the
    /// T-junction sliver of the difftest case `cov_tjunc11`). At a stitch tolerance of
    /// 0.1 the strip's two long sides are one curve, and gluing them collapses the strip.
    /// Round that curve the strip leaves it in both directions, so it has no place in a
    /// radial order: the radial check must not hold the pair apart, though the faces'
    /// angles alone would put one neighbour on each side of it.
    #[test]
    fn radial_glue_leaves_a_face_meeting_the_curve_twice_to_the_gluing() {
        use crate::math::Point3;

        let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        let mut k = Kernel::default();
        let mut b = crate::topology::brep::p3::new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        let faces = [
            [
                p(0.0, 0.0, 0.0),
                p(0.02, 0.0, 0.0),
                p(0.02, 0.0, 1.0),
                p(0.0, 0.0, 1.0),
            ],
            [
                p(0.0, 0.0, 0.0),
                p(0.0, 0.0, 1.0),
                p(-1.0, 0.01, 1.0),
                p(-1.0, 0.01, 0.0),
            ],
            [
                p(0.02, 0.0, 0.0),
                p(1.02, -0.01, 0.0),
                p(1.02, -0.01, 1.0),
                p(0.02, 0.0, 1.0),
            ],
        ];
        for corners in &faces {
            add_planar_face(&mut k, &mut b, &polygon(corners));
        }
        // the edges from z = 0 to z = 1 at x = 0 or 0.02 in y = 0, by face
        let on_line = |k: &Kernel, b: &Brep, f: FaceId| -> Vec<EdgeId> {
            bp1::edges(b, None)
                .unwrap()
                .into_iter()
                .filter(|&e| {
                    let ivl = edge::interval(b, e).unwrap();
                    let c = curve_of(b, e).unwrap();
                    let (s, t) = (
                        c.evaluate_point(k, ivl.min()).unwrap(),
                        c.evaluate_point(k, ivl.max()).unwrap(),
                    );
                    edge::faces(b, e, None).unwrap() == [f]
                        && s.y == 0.0
                        && t.y == 0.0
                        && s.x == t.x
                        && s.z != t.z
                })
                .collect()
        };
        let all = bp1::faces(&b, None).unwrap();
        let strip = on_line(&k, &b, all[0]);
        let others: Vec<EdgeId> = all[1..].iter().flat_map(|&f| on_line(&k, &b, f)).collect();
        assert_eq!((strip.len(), others.len()), (2, 2));
        let ivl = edge::interval(&b, strip[0]).unwrap();
        let pv = curve_of(&b, strip[0])
            .unwrap()
            .evaluate(&k, ivl.mid(), 1, true, true)
            .unwrap();
        let second = edge::interval(&b, strip[1]).unwrap().mid();
        let glue = RadialGlue {
            point: pv[0],
            axis: pv[1],
            tolerance: 0.1,
            strict: false,
            fast: true,
        };
        let crosses = glue
            .crosses(
                &mut k,
                &mut b,
                (strip[0], ivl.mid()),
                (strip[1], second),
                &others,
            )
            .unwrap();
        assert!(!crosses);
    }

    /// (#2506) Four half squares end on the z axis from the origin to (0, 0, 1) or near
    /// it, leaving it along +x, +y, -x and -y; the one along -y ends on the line x = 0.05,
    /// and its edge there has tolerance 0.1. At a stitch tolerance of 0.01 the gluing
    /// would glue that edge to the edge along +x, since their own tolerance (the sum of
    /// their edges') covers the 0.05 gap, so it is on the curve, and it lies between the
    /// faces along +x and -x on the side the face along +y does not: the pair crosses.
    /// Taking the pair's own tolerance (0.01) for every edge leaves the edge at 0.05 off
    /// the curve.
    #[test]
    fn radial_glue_takes_each_edge_on_the_curve_at_its_own_tolerance() {
        use crate::math::Point3;

        let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        let mut k = Kernel::default();
        let mut b = crate::topology::brep::p3::new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        let (o, top) = (p(0.0, 0.0, 0.0), p(0.0, 0.0, 1.0));
        let faces = [
            [o, p(1.0, 0.0, 0.0), p(1.0, 0.0, 1.0), top],
            [o, top, p(0.0, 1.0, 1.0), p(0.0, 1.0, 0.0)],
            [o, top, p(-1.0, 0.0, 1.0), p(-1.0, 0.0, 0.0)],
            [
                p(0.05, 0.0, 0.0),
                p(0.05, -1.0, 0.0),
                p(0.05, -1.0, 1.0),
                p(0.05, 0.0, 1.0),
            ],
        ];
        for corners in &faces {
            add_planar_face(&mut k, &mut b, &polygon(corners));
        }
        // each face's edge from z = 0 to z = 1 at y = 0 and x = 0 or 0.05, in the order of
        // `faces`
        let all = bp1::faces(&b, None).unwrap();
        let on_line: Vec<EdgeId> = all
            .iter()
            .map(|&f| {
                let found: Vec<EdgeId> = bp1::edges(&b, None)
                    .unwrap()
                    .into_iter()
                    .filter(|&e| {
                        let ivl = edge::interval(&b, e).unwrap();
                        let c = curve_of(&b, e).unwrap();
                        let (s, t) = (
                            c.evaluate_point(&k, ivl.min()).unwrap(),
                            c.evaluate_point(&k, ivl.max()).unwrap(),
                        );
                        edge::faces(&b, e, None).unwrap() == [f]
                            && s.y == 0.0
                            && t.y == 0.0
                            && s.x == t.x
                            && s.x.abs() < 0.1
                            && s.z != t.z
                    })
                    .collect();
                assert_eq!(found.len(), 1);
                found[0]
            })
            .collect();
        edge::set_tolerance(&mut b, on_line[3], 0.1, false, false).unwrap();
        let pair_tolerance =
            edge::tolerance(&b, on_line[0]).unwrap() + edge::tolerance(&b, on_line[2]).unwrap();
        assert!(pair_tolerance < 0.01, "{pair_tolerance}");
        let ivl = edge::interval(&b, on_line[0]).unwrap();
        let pv = curve_of(&b, on_line[0])
            .unwrap()
            .evaluate(&k, ivl.mid(), 1, true, true)
            .unwrap();
        let second = edge::interval(&b, on_line[2]).unwrap().mid();
        let glue = RadialGlue {
            point: pv[0],
            axis: pv[1],
            tolerance: 0.01,
            strict: false,
            fast: true,
        };
        let crosses = glue
            .crosses(
                &mut k,
                &mut b,
                (on_line[0], ivl.mid()),
                (on_line[2], second),
                &[on_line[1], on_line[3]],
            )
            .unwrap();
        assert!(crosses);
    }

    #[test]
    fn shell_without_tolerance_range_is_a_no_op() {
        let mut k = Kernel::default();
        let mut b = Brep::new();
        let r = stitch_into_shell(&mut k, &mut b, true, 0.0).unwrap();
        assert_eq!(r.stitched_edges, 0);
        let r = stitch_into_shell(&mut k, &mut b, false, f64::NAN).unwrap();
        assert_eq!(r.max_edge_gap, 0.0);
    }

    /// When `per_entity_candidate_split` is enabled, a candidate face whose lamina edge meets
    /// a T-junction vertex on pre-existing non-candidate faces still splits and sews along both
    /// halves even though the non-candidate vertices and edges appear earlier in traversal order.
    #[test]
    fn per_entity_candidate_split_splits_candidate_edge_after_non_candidate_entities() {
        use crate::math::Point3;
        use crate::topology::face::p4 as face4;

        let run = |per_entity: bool| -> (u64, u64) {
            let p = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
            let mut k = Kernel::default();
            let mut b = crate::topology::brep::p3::new_brep(
                &mut k,
                crate::geom::tol::USE_DEFAULT,
                crate::geom::tol::USE_DEFAULT,
            )
            .unwrap();
            // Two non-candidate squares sharing the T-junction vertex (1, 0, 0) along y = 0,
            // created first so their vertices and edges precede the candidate face in the B-rep.
            add_planar_face(
                &mut k,
                &mut b,
                &polygon(&[
                    p(0.0, 0.0, 0.0),
                    p(1.0, 0.0, 0.0),
                    p(1.0, 1.0, 0.0),
                    p(0.0, 1.0, 0.0),
                ]),
            );
            add_planar_face(
                &mut k,
                &mut b,
                &polygon(&[
                    p(1.0, 0.0, 0.0),
                    p(2.0, 0.0, 0.0),
                    p(2.0, 1.0, 0.0),
                    p(1.0, 1.0, 0.0),
                ]),
            );
            // Candidate face whose top edge runs straight from (0, 0, 0) to (2, 0, 0) without a
            // vertex at (1, 0, 0).
            add_planar_face(
                &mut k,
                &mut b,
                &polygon(&[
                    p(0.0, -1.0, 0.0),
                    p(2.0, -1.0, 0.0),
                    p(2.0, 0.0, 0.0),
                    p(0.0, 0.0, 0.0),
                ]),
            );
            let faces = bp1::faces(&b, None).unwrap();
            let candidate = faces[2];
            let cand_verts = face4::vertices(&b, candidate, None, false, None).unwrap();
            let cand_edges = face4::edges(&b, candidate, None, false, None).unwrap();

            let mut cb = DefaultStitchCallback::new();
            let mut stitch = Stitch::new(&mut cb, 1e-4, false, true);
            stitch.making_manifold_solid = true;
            stitch.split_edges_with_vertices = true;
            stitch.per_entity_candidate_split = per_entity;
            let r = stitch
                .do_stitching(
                    &mut k,
                    &mut b,
                    Some(&cand_verts),
                    Some(&cand_edges),
                    MinGapRequest::default(),
                )
                .unwrap();
            (r.stitched_edges, r.lamina_edges)
        };

        // Upstream behavior latches both flags to false on the first non-candidate entities,
        // so the candidate edge is never split at (1, 0, 0) and neither half sews.
        assert_eq!(run(false).0, 0);
        // With per-entity candidate splitting, (1, 0, 0) splits the candidate edge and both
        // halves sew cleanly.
        assert_eq!(run(true).0, 2);
    }
}
