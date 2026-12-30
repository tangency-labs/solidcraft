//! A one-face sheet on a surface's whole natural box ([`sheet_on`]), the kernel's one
//! arena-notify `CreateFaceFromSurface` wrapper, a face on a box of a surface's parameters
//! ([`face_on`]), an analytic surface made whole where it closes ([`closed_whole`]), a sheet
//! with its faces merged where they are one face ([`merged_faces`]),
//! a sheet turned over ([`turn_over_shell`], [`turn_over_sheet`]), a sheet of several faces
//! taken as the pieces of one surface and made again from it ([`one_surface`], [`sheet_of`]),
//! a planar face rebuilt as the Coons spline of its edges ([`face_spline_sheet`]), and any face
//! made a sheet with a control net ([`editable_sheet`]: an analytic face as its exact NURBS form),
//! and a sheet's loop started at a side of its box ([`start_at_side`], [`first_side`]), so a sheet
//! made again on an edited surface lists its edges as before.
//!
//! Not upstream: the composition an operation that rebuilds a face on a new surface (a sheet
//! extended past a side) makes of `new_brep` and `SmBrep::CreateFaceFromSurface`, kept in the
//! kernel so the modelling layer holds no notification plumbing; the turn-over of every
//! face of an open shell ([`crate::topology::face::p1::turn_over`]); the pieces a split
//! leaves joined back into their surface, so an operation on the surface (an extension past a
//! side) can make the pieces again, cut where they were; a planar face's spline sheet, so the
//! control-net edits of the modelling layer have a net on a flat face; and an analytic face's
//! exact-form sheet, so they have one on a cylinder, a sphere or a torus.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::BTreeSet;

use crate::curve::curve::CurveKind;
use crate::error::topology::TopologyFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::USE_DEFAULT;
use crate::geom::tol::{context_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{det, Point3};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::CPoint;
use crate::nurbs::srf_basic::{Direction, Surface as NurbSurface};
use crate::nurbs::srf_tool::p3::join;
use crate::primitive::api_curve_ops::make_curves_compatible;
use crate::surface::cylinder_circle::Cylinder;
use crate::surface::relief_field::CylinderPatch;
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1::faces;
use crate::topology::brep::p2::ArenaNotifyState;
use crate::topology::brep::p3::new_brep;
use crate::topology::brep::p4::stitch_faces;
use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
use crate::topology::edge::create_trimmed_nurbs_curve;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p1::turn_over;
use crate::topology::face::p2 as fp2;
use crate::topology::face::p2::{loops, surface as face_surface, uv_domain};
use crate::topology::loopuse;
use crate::topology::topology_traverser::Marks;
use crate::topology::{Brep, FaceId, ShellId};
use crate::EntityRef;

/// A new body of one face on `surface` over its whole natural box, at `tolerance`, and that
/// face.
///
/// # Errors
///
/// Those of the box query, `new_brep` and `CreateFaceFromSurface`.
pub fn sheet_on(k: &mut Kernel, surface: Surface, tolerance: f64) -> Result<(Brep, FaceId)> {
    let bx = surface.natural_uv_domain_with_nurb(k)?;
    sheet_on_box(k, surface, &bx, tolerance)
}

/// A one-face sheet over the rectangle `bx` on `surface`, retaining the support outside
/// the face's trims. Its parameters are those of `surface`.
///
/// # Errors
///
/// Those of `new_brep` and [`face_on`].
pub fn sheet_on_box(
    k: &mut Kernel,
    surface: Surface,
    bx: &Extent2d,
    tolerance: f64,
) -> Result<(Brep, FaceId)> {
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    b.set_tolerance(tolerance);
    let f = face_on(k, &mut b, surface, bx)?;
    b.refresh_cached_topology();
    Ok((b, f))
}

/// `SmBrep::CreateFaceFromSurface(surface, bx, face)`: a new face of `b` on `surface` over the
/// box `bx` of its parameters, bounded by one loop of the box's sides, notifying through an
/// arena-only store (default records, no attributes, no context), the new face owning its
/// surface under its arena identity. The kernel's one such wrapper; the caller refreshes `b`'s
/// cached topology when it reads it next.
///
/// # Errors
///
/// Those of `CreateFaceFromSurface`.
pub fn face_on(k: &mut Kernel, b: &mut Brep, surface: Surface, bx: &Extent2d) -> Result<FaceId> {
    let mut state = ArenaNotifyState::new(b);
    let mut env = state.env(None);
    let key_of = env.key_of;
    let this_face = |f: FaceId| key_of(EntityRef::Face(f));
    let mut marks = Marks::default();
    let mut fenv = FaceBuildEnv {
        env: &mut env,
        marks: &mut marks,
        this_face: &this_face,
    };
    create_face_from_surface(k, b, Some(surface), bx, &mut fenv)
}

/// `surface`, of which a face spans the box `span` of its NURBS parameters, made whole in each
/// direction in which it closes, for Untrim's full outer boundary (tangency-labs/solidcraft#34053).
/// Only a cylinder, cone, sphere or torus (an analytic surface of revolution, whose analytic
/// domain is a sweep angle by a generator parameter and whose largest analytic domain is its own
/// natural bounds) is grown; any other kind is `None`.
///
/// Each direction of the span's analytic (STEP) box is tried, on a copy, at the surface's largest
/// analytic domain there ([`Surface::max_analytic_domain`], `AdjustSTEPUVDomain` making the NURB
/// over it). It is kept so where the copy closes on itself ([`Surface::is_closed`]: a full turn,
/// which then starts where the span starts, so the seam lies on the face's own boundary) or where
/// both its sides are proved points within `tol` ([`Surface::side_diameter`]'s upper bound: a
/// sphere's poles); every other direction keeps the span (a cylinder's or cone's height: an apex
/// is a point on one side only). A spindle torus (major radius not above its minor one) keeps
/// its tube's span: its whole tube crosses the axis and the surface would run through itself.
/// The result is the same analytic surface, its placement and radii unchanged, over that box: a
/// face on its whole natural box ([`face_on`]) closes on its seam. `None` where no direction
/// grows.
///
/// # Errors
///
/// Those of the conversions, the domain queries, `AdjustSTEPUVDomain` and the closure and
/// diameter queries.
pub fn closed_whole(
    k: &Kernel,
    surface: &Surface,
    span: &Extent2d,
    tol: f64,
) -> Result<Option<Surface>> {
    use crate::math::INFINITE_PARAMETER;
    use crate::surface::extend::round_the_axis;
    use crate::surface::implicit::AnalyticSupport;
    let tube_too = match AnalyticSupport::of(surface) {
        Some(
            AnalyticSupport::Cylinder { .. }
            | AnalyticSupport::Cone { .. }
            | AnalyticSupport::Sphere { .. },
        ) => true,
        Some(AnalyticSupport::Torus {
            major_radius,
            minor_radius,
            ..
        }) => major_radius > minor_radius,
        Some(AnalyticSupport::Plane { .. }) | None => return Ok(None),
    };
    // the sweep's NURBS direction: u unless the surface swaps them
    let Some(sweep_is_u) = round_the_axis(surface, BoxSide::UMin) else {
        return Ok(None);
    };
    // the span in the analytic parameters (angle, generator), each converted monotonically
    let mut step = Extent2d::new();
    for (i, j) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        step.add_point(surface.convert_uv_from_nurbs_to_step(k, span.evaluate(i, j))?);
    }
    let most = surface.max_analytic_domain(k)?;
    let mut whole = step;
    let mut grew = false;
    // the analytic u is the sweep, v the generator; each one's NURBS direction and sides
    for analytic_u in [true, false] {
        if !analytic_u && !tube_too {
            continue;
        }
        let (from, to) = interval(&most, analytic_u);
        let (a, b) = interval(&step, analytic_u);
        let bounded = from.abs() < INFINITE_PARAMETER && to.abs() < INFINITE_PARAMETER;
        if !bounded || (from >= a && to <= b) {
            continue;
        }
        let asked = with_interval(&step, analytic_u, from, to);
        let mut grown = surface.copy(k)?;
        grown.adjust_step_uv_domain(k, &asked)?;
        let dom = grown.natural_uv_domain_with_nurb(k)?;
        let nurbs_u = analytic_u == sweep_is_u;
        let (param, lo, hi) = if nurbs_u {
            (SurfParamType::U, BoxSide::UMin, BoxSide::UMax)
        } else {
            (SurfParamType::V, BoxSide::VMin, BoxSide::VMax)
        };
        if grown.is_closed(k, &dom, param, None, false)?.0 {
            // the full turn from where the span starts
            whole = with_interval(&whole, analytic_u, a, a + (to - from));
            grew = true;
        } else if grown.side_diameter(k, &dom, lo)?.upper <= tol
            && grown.side_diameter(k, &dom, hi)?.upper <= tol
        {
            whole = with_interval(&whole, analytic_u, from, to);
            grew = true;
        }
    }
    if !grew {
        return Ok(None);
    }
    let mut grown = surface.copy(k)?;
    grown.adjust_step_uv_domain(k, &whole)?;
    Ok(Some(grown))
}

/// `bx`'s interval in u (`u`) or v.
fn interval(bx: &Extent2d, u: bool) -> (f64, f64) {
    let i = if u { bx.u_interval() } else { bx.v_interval() };
    (i.min(), i.max())
}

/// `bx` with its interval in u (`u`) or v made `from..to`.
fn with_interval(bx: &Extent2d, u: bool, from: f64, to: f64) -> Extent2d {
    let (lo, hi) = (bx.min(), bx.max());
    if u {
        Extent2d::from_bounds(from, lo.y, to, hi.y)
    } else {
        Extent2d::from_bounds(lo.x, from, hi.x, to)
    }
}

const OP_SIDE: &str = "topology::brep::sheet::first_side";

/// [`sheet_on`] with its face's loop starting at the side `first` of the box
/// ([`start_at_side`]).
///
/// # Errors
///
/// Those of [`sheet_on`] and [`start_at_side`].
pub fn sheet_on_from(
    k: &mut Kernel,
    surface: Surface,
    tolerance: f64,
    first: BoxSide,
) -> Result<(Brep, FaceId)> {
    let (mut b, f) = sheet_on(k, surface, tolerance)?;
    start_at_side(k, &mut b, f, first)?;
    Ok((b, f))
}

/// Face `f`'s loop made to start at the edge on side `first` of its box, the others following
/// round the loop as before (its upward use's first loop use, and its mate from the mate of
/// that edge use): a sheet made again on an edited surface then lists its edges in the order the
/// sheet it replaces did ([`first_side`]). Unchanged where no edge lies on `first` (a side
/// collapsed to a point).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without its upward use, loop or surface; those of
/// the UV ends and of `SetEdgeuse`.
pub fn start_at_side(k: &Kernel, b: &mut Brep, f: FaceId, first: BoxSide) -> Result<()> {
    let (lu, uses) = outer_loop_uses(b, f)?;
    for eu in uses {
        if side_of_use(k, b, f, eu)? == Some(first) {
            loopuse::set_edgeuse(b, lu, Some(eu))?;
            if let (Some(mate_eu), Some(mate_lu)) = (eu1::mate(b, eu)?, b.loopuse(lu)?.mate) {
                loopuse::set_edgeuse(b, mate_lu, Some(mate_eu))?;
            }
            b.refresh_cached_topology();
            break;
        }
    }
    Ok(())
}

/// The side of face `f`'s parameter box its loop's first edge use runs along (its upward use's
/// first loop, as the loop is listed), the side both its UV ends lie on; `None` where they lie
/// on no one side (an edge inside the box).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without its upward use, loop or surface; those of the
/// UV ends.
pub fn first_side(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<BoxSide>> {
    let (_, uses) = outer_loop_uses(b, f)?;
    let Some(&eu) = uses.first() else {
        return Ok(None);
    };
    side_of_use(k, b, f, eu)
}

/// Splits edges of the newly built single-face sheet `r` (face `nf`) at every interior split
/// vertex of the original face `f` of `b` that lay on an ungrown box side (any vertex of `f`
/// other than the endpoints of `picked` where two distinct non-`picked` edges of `f` met along
/// the same ungrown edge of `r`).
///
/// Rebuilding an extended face with [`sheet_on`] produces one unsplit edge per uncollapsed box
/// side, which would otherwise drop vertices that split an opposite rim or seam (for example, an
/// imported STEP full-turn cylinder whose seam split the opposite rim, or a face meeting multiple
/// neighbours along an ungrown edge). Splitting the matching ungrown edge of `r` at each such
/// vertex preserves the boundary topology needed to sew `r` back into a multi-face surface body.
///
/// Returns `(new_edge, original_edge)` pairs for the split pieces so callers can carry edge
/// attributes from each original edge onto its matching piece.
///
/// # Errors
///
/// Those of the topology/geometry queries and [`crate::topology::brep::p9::make_vertex_split_edge`].
pub fn preserve_side_splits(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    picked: crate::topology::EdgeId,
    r: &mut Brep,
    nf: FaceId,
    grown_side: BoxSide,
) -> Result<Vec<(crate::topology::EdgeId, crate::topology::EdgeId)>> {
    use crate::query::edge::closest_point;
    use crate::topology::brep::p3::with_kernel_callbacks;
    use crate::topology::brep::p9::make_vertex_split_edge;
    use crate::topology::face::p4 as fp4;
    use crate::topology::{edge, vertex, EdgeId, VertexId};
    use std::collections::BTreeMap;

    let (ps, pe) = edge::start_end_vertices(b, picked)?;
    let mut old_edges: Vec<(EdgeId, Point3)> = Vec::new();
    let mut vertex_edges: BTreeMap<VertexId, Vec<(EdgeId, Point3)>> = BTreeMap::new();
    for e in fp4::edges(b, f, None, false, None)? {
        if e == picked {
            continue;
        }
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let ivl = edge::interval(b, e)?;
        let mid = curve.evaluate_point(k, ivl.mid())?;
        old_edges.push((e, mid));
        let (sv, ev) = edge::start_end_vertices(b, e)?;
        for v in [sv, ev].into_iter().flatten() {
            if Some(v) == ps || Some(v) == pe {
                continue;
            }
            let list = vertex_edges.entry(v).or_default();
            if !list.iter().any(|&(existing, _)| existing == e) {
                list.push((e, mid));
            }
        }
    }
    if !vertex_edges.values().any(|list| list.len() >= 2) {
        return Ok(Vec::new());
    }

    let (_, uses) = outer_loop_uses(r, nf)?;
    let mut ungrown: Vec<EdgeId> = Vec::new();
    for eu in uses {
        if side_of_use(k, r, nf, eu)? == Some(grown_side) {
            continue;
        }
        if let Some(ne) = eu1::edge(r, eu)? {
            if !ungrown.contains(&ne) {
                ungrown.push(ne);
            }
        }
    }
    if ungrown.is_empty() {
        return Ok(Vec::new());
    }

    let on = 10.0 * b.tolerance().max(r.tolerance()).max(1e-9);
    let mut cuts: Vec<(EdgeId, Point3)> = Vec::new();
    for (v, incident) in &vertex_edges {
        if incident.len() < 2 {
            continue;
        }
        let p = vertex::point(b, *v)?;
        for &ne in &ungrown {
            let mut on_ne = 0usize;
            for &(_, mid) in incident {
                if closest_point(k, r, ne, mid)?.is_some_and(|c| c.distance <= on) {
                    on_ne += 1;
                }
            }
            if on_ne >= 2 && closest_point(k, r, ne, p)?.is_some_and(|c| c.distance <= on) {
                cuts.push((ne, p));
                break;
            }
        }
    }
    if cuts.is_empty() {
        return Ok(Vec::new());
    }

    let mut pieces: BTreeMap<EdgeId, Vec<EdgeId>> = BTreeMap::new();
    let mut split_origins: BTreeSet<EdgeId> = BTreeSet::new();
    let editing = r.editing_enabled();
    r.set_editing_enabled(true);
    let split_res = (|| -> Result<()> {
        for &(ne, p) in &cuts {
            let candidates = pieces.entry(ne).or_insert_with(|| vec![ne]).clone();
            let mut best: Option<(EdgeId, f64, f64)> = None;
            for x in candidates {
                let Some(c) = closest_point(k, r, x, p)? else {
                    continue;
                };
                let tol = r.edge(x)?.tolerance.max(r.tolerance()).max(on);
                if c.distance <= tol && best.is_none_or(|(_, _, d)| c.distance < d) {
                    best = Some((x, c.parameter, c.distance));
                }
            }
            let Some((x, t, _)) = best else {
                continue;
            };
            let out = with_kernel_callbacks(k, r, |k, b, env| {
                make_vertex_split_edge(k, b, x, t, env, &|e, _| {
                    loopuse::notify_ref(EntityRef::Edge(e))
                })
            })?;
            r.refresh_cached_topology();
            if let (true, Some(two)) = (out.split, out.edges) {
                if let Some(list) = pieces.get_mut(&ne) {
                    for n in two {
                        if !list.contains(&n) {
                            list.push(n);
                        }
                    }
                }
                split_origins.insert(ne);
            }
        }
        Ok(())
    })();
    r.set_editing_enabled(editing);
    split_res?;

    if split_origins.is_empty() {
        return Ok(Vec::new());
    }
    let current_edges: BTreeSet<EdgeId> =
        fp4::edges(r, nf, None, false, None)?.into_iter().collect();
    let mut mapped = Vec::new();
    for ne in split_origins {
        let Some(list) = pieces.get(&ne) else {
            continue;
        };
        for &pe in list {
            if !current_edges.contains(&pe) {
                continue;
            }
            let Some(curve) = edge::curve(r, pe)? else {
                continue;
            };
            let ivl = edge::interval(r, pe)?;
            let mid = curve.evaluate_point(k, ivl.mid())?;
            let mut best_old: Option<(f64, EdgeId)> = None;
            for &(oe, _) in &old_edges {
                if let Some(c) = closest_point(k, b, oe, mid)? {
                    if c.distance <= on && best_old.is_none_or(|(d, _)| c.distance < d) {
                        best_old = Some((c.distance, oe));
                    }
                }
            }
            if let Some((_, oe)) = best_old {
                mapped.push((pe, oe));
            }
        }
    }
    Ok(mapped)
}

/// The face's upward use's first loop use and its edge uses, as it lists them.
fn outer_loop_uses(
    b: &Brep,
    f: FaceId,
) -> Result<(crate::topology::LoopuseId, Vec<crate::topology::EdgeuseId>)> {
    let fu = fp2::upward_faceuse(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP_SIDE, "a face without its upward use"))?;
    let lu = eu1::faceuse_loopuses(b, fu, false, None)?
        .first()
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP_SIDE, "a face without its loop"))?;
    Ok((lu, loopuse::edgeuses(b, lu, None, None)?))
}

/// The side of face `f`'s box edge use `eu` runs along: the one side both its UV ends lie on,
/// within a millionth of the box's size.
fn side_of_use(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    eu: crate::topology::EdgeuseId,
) -> Result<Option<BoxSide>> {
    use crate::geom::extent2d::{SS_UMAX, SS_UMIN, SS_VMAX, SS_VMIN};
    let dom = face_surface(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP_SIDE, "a face without a surface"))?
        .natural_uv_domain_with_nurb(k)?;
    let (start, end) = crate::topology::trimming_tools::edge_uv_ends(k, b, eu)?;
    let size = dom.x_length().max(dom.y_length());
    let tol = crate::math::EFF_ZERO_SQRT * (1.0 + size);
    let on = dom.point_boundaries(start, tol) & dom.point_boundaries(end, tol);
    Ok(match on {
        SS_UMIN => Some(BoxSide::UMin),
        SS_UMAX => Some(BoxSide::UMax),
        SS_VMIN => Some(BoxSide::VMin),
        SS_VMAX => Some(BoxSide::VMax),
        _ => None,
    })
}

const OP_MERGED: &str = "topology::brep::sheet::merged_faces";

/// A sheet with its faces merged where they are one face ([`merged_faces`]), and where each of
/// the sheet's faces and edges went.
#[derive(Debug)]
pub struct Merged {
    /// The merged copy.
    pub brep: Brep,
    /// Each face of the sheet and the face of `brep` it is now part of.
    pub faces: Vec<(FaceId, FaceId)>,
    /// Each edge of the sheet and the edge of `brep` it is now part of, or `None` for an edge
    /// that is gone (between two faces merged into one).
    pub edges: Vec<(crate::topology::EdgeId, Option<crate::topology::EdgeId>)>,
}

/// A copy of `b` with its faces merged across every edge between two faces of one surface and
/// its edges joined at every vertex between two tangent edges
/// (`SmBrep::RemoveTopologicalEdgesAndVertices`, which keeps geometry and merges the merged
/// entities' attributes): a flat sheet the skin split into plane faces becomes one plane face.
/// Each of `b`'s edges maps to the edge it is still part of: itself where it survives, else the
/// edge through its middle (within ten of the body's tolerance; a joined piece), else `None`
/// (an edge removed between two merged faces). Each face maps to the face it was merged into:
/// the one surviving face of the faces joined across removed edges. `b` is unchanged.
///
/// # Errors
///
/// Those of the copy, the merge and the edge queries;
/// [`TopologyFailure::MergedGroupNotOneFace`] for a group of merged faces that does not
/// leave exactly one face.
pub fn merged_faces(k: &mut Kernel, b: &Brep) -> Result<Merged> {
    use crate::topology::brep::p1::{edges, faces};
    use crate::topology::EdgeId;
    use std::collections::BTreeMap;

    let (mut c, map) = crate::topology::brep::p3::brep_copy_mapped(k, b)?;
    // the map holds each of `b`'s entities and its copy (source to copy)
    let copy_of = |r: EntityRef| -> Result<Option<EntityRef>> { map.get_at(Some(r)) };
    // before the merge: each edge of `b`, its copy, the copy's middle and its faces
    let mut copied_edges = Vec::new();
    for oe in edges(b, None)? {
        let Some(EntityRef::Edge(ce)) = copy_of(EntityRef::Edge(oe))? else {
            return Err(SolidError::topology(
                OP_MERGED,
                TopologyFailure::Defect {
                    why: "an edge has no copy in the copy's map, though the copy maps every \
                          entity it copies",
                },
            ));
        };
        let record = c.edge(ce)?;
        let curve = record
            .curve
            .as_ref()
            .ok_or_else(|| SolidError::topology(OP_MERGED, TopologyFailure::EdgeWithoutCurve))?;
        let middle = curve.evaluate_point(k, record.interval.mid())?;
        let mut on = Vec::new();
        for eu in crate::topology::edge::edgeuses(&c, ce, None, None)? {
            if let Some(f) = crate::topology::edgeuse::p1::face(&c, eu)? {
                if !on.contains(&f) {
                    on.push(f);
                }
            }
        }
        copied_edges.push((oe, ce, middle, on));
    }
    let mut copied_faces = Vec::new();
    for of in faces(b, None)? {
        let Some(EntityRef::Face(cf)) = copy_of(EntityRef::Face(of))? else {
            return Err(SolidError::topology(
                OP_MERGED,
                TopologyFailure::Defect {
                    why: "a face has no copy in the copy's map, though the copy maps every \
                          entity it copies",
                },
            ));
        };
        copied_faces.push((of, cf));
    }

    crate::topology::brep::p5::remove_topological_edges_and_vertices(k, &mut c, None, None)?;
    c.refresh_cached_topology();

    let live_edges = edges(&c, None)?;
    let live_faces = faces(&c, None)?;
    // A removed edge is the live edge it was joined to only within the body's tolerance. A seam
    // between two faces can lie inside the old ten-tolerance window and is not that edge (#16634).
    let near = c.tolerance().max(1e-9);
    // each edge: itself, else the edge through its middle, else gone
    let mut edge_map = Vec::new();
    let mut removed: Vec<&[FaceId]> = Vec::new();
    for (oe, ce, middle, on) in &copied_edges {
        let now = if live_edges.contains(ce) {
            Some(*ce)
        } else {
            let mut best: Option<(f64, EdgeId)> = None;
            for &e in &live_edges {
                let Ok(at) = crate::query::api_queries::edge_closest_point(k, &c, e, *middle)
                else {
                    continue;
                };
                let d = at.closest.distance;
                if d <= near && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, e));
                }
            }
            best.map(|(_, e)| e)
        };
        if now.is_none() {
            removed.push(on.as_slice());
        }
        edge_map.push((*oe, now));
    }
    // the faces joined across removed edges, each group one label
    let mut label: BTreeMap<FaceId, usize> = copied_faces
        .iter()
        .enumerate()
        .map(|(i, &(_, cf))| (cf, i))
        .collect();
    for on in removed {
        let mut groups: Vec<usize> = on.iter().filter_map(|f| label.get(f).copied()).collect();
        groups.sort_unstable();
        groups.dedup();
        if let Some((&keep, rest)) = groups.split_first() {
            for v in label.values_mut() {
                if rest.contains(v) {
                    *v = keep;
                }
            }
        }
    }
    let mut face_map = Vec::new();
    for &(of, cf) in &copied_faces {
        let group = label.get(&cf).copied();
        let mut survivors = live_faces
            .iter()
            .filter(|&f| label.get(f).copied() == group);
        let (Some(&now), None) = (survivors.next(), survivors.next()) else {
            return Err(SolidError::topology(
                OP_MERGED,
                TopologyFailure::MergedGroupNotOneFace,
            ));
        };
        face_map.push((of, now));
    }
    Ok(Merged {
        brep: c,
        faces: face_map,
        edges: edge_map,
    })
}

const OP_TURN: &str = "topology::brep::sheet::turn_over_shell";

/// Turns the open shell `s` over: each of its faces ([`turn_over`], `SmFace::SwapUV`), so each
/// face's side is the other one, its edges as they were; the body stays valid. Turning a shell
/// over twice gives it back.
///
/// A loop of [`turn_over`], not `SmBrep::SwapUV` or `OrientSheetSurfaces(same = false)`: those
/// ignore a face's failed swap (upstream's `sm_SwapFaceUV` is void), and a turn-over that stops
/// part way must say so and leave the shell as it was to the caller's rollback.
///
/// # Errors
///
/// [`SolidError::Unsupported`] for a closed shell (one whose faces' other uses lie in another
/// shell: turned over, the body would be inside out), before anything changes;
/// [`SolidError::InvalidInput`] for a shell of no faces; those of [`turn_over`].
pub fn turn_over_shell(k: &Kernel, b: &mut Brep, s: ShellId) -> Result<()> {
    let faces = open_shell_faces(b, s)?;
    for f in faces {
        turn_over(k, b, f)?;
    }
    b.refresh_cached_topology();
    Ok(())
}

/// Turns every shell of faces of `b` over ([`turn_over_shell`]): a sheet turned over.
///
/// # Errors
///
/// [`SolidError::Unsupported`] for a body with a closed shell (a solid), before anything
/// changes; those of [`turn_over`].
pub fn turn_over_sheet(k: &Kernel, b: &mut Brep) -> Result<()> {
    let mut faces = Vec::new();
    let shells: Vec<ShellId> = b.shells().ids().collect();
    for s in shells {
        if b.shell(s)?.is_faceuse_shell() {
            faces.extend(open_shell_faces(b, s)?);
        }
    }
    for f in faces {
        turn_over(k, b, f)?;
    }
    b.refresh_cached_topology();
    Ok(())
}

/// The faces of the open shell `s`, each once, in the order of their uses.
fn open_shell_faces(b: &Brep, s: ShellId) -> Result<Vec<FaceId>> {
    let shell = b.shell(s)?;
    if !shell.is_faceuse_shell() {
        return Err(SolidError::invalid_input(OP_TURN, "a shell of no faces"));
    }
    if shell.is_closed(b, s)? {
        return Err(SolidError::Unsupported {
            operation: OP_TURN,
            reason: "a closed shell: turned over, the body would be inside out",
        });
    }
    let mut seen = BTreeSet::new();
    let mut faces = Vec::new();
    for fu in shell.get_faceuses()? {
        if let Some(f) = b.faceuse(fu)?.face {
            if seen.insert(f) {
                faces.push(f);
            }
        }
    }
    Ok(faces)
}

const OP_SPLINE: &str = "topology::brep::sheet::face_spline_sheet";

fn not_rebuilt(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP_SPLINE,
        reason,
    }
}

/// The curve that stays at `p`: degree 1 on `[0, 1]`, both control points `p` (a Coons side
/// collapsed to a corner).
fn at_point(p: Point3) -> Result<BSplineCurve> {
    let points = [p, p];
    BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree: 1,
        control_points: &points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &[2, 2],
        knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })
}

/// `c` running the other way.
fn reversed(mut c: BSplineCurve) -> Result<BSplineCurve> {
    let interval = c.natural_interval();
    c.reverse_parameterization(&interval)?;
    Ok(c)
}

/// `a` and `b` made compatible, exactly (one degree, parameter range and knot vector).
fn compatible(a: BSplineCurve, b: BSplineCurve) -> Result<[BSplineCurve; 2]> {
    let mut pair = [a, b];
    make_curves_compatible(&mut pair)?;
    Ok(pair)
}

/// The bilinear Coons patch bounded by `sides`, three or four B-spline curves running end to end
/// round one loop in their order (`c0` from `P0` to `P1`, `c1` on to `P2`, `c2` on to `P3` and
/// `c3` back to `P0`; with three, `c2` runs back to `P0` and the fourth side stays at `P0`, a
/// degenerate patch). Its sides in the patch's order are `P0` to `P1` and `P3` to `P2` (in u, at
/// v min and max) and `P0` to `P3` and `P1` to `P2` (in v, at u min and max); opposite sides are
/// made compatible first, exactly (one degree, parameter range and knot vector each pair), so
/// the patch's sides are the curves themselves (`create_coons_patch` with `tol`). Not upstream:
/// the one sequence the modelling layer's boundary patch and [`face_spline_sheet`] share.
///
/// # Errors
///
/// `InvalidInput` for other than three or four curves; those of the reversal, the
/// compatibility and the patch.
pub fn coons_patch_of_loop(sides: Vec<BSplineCurve>, tol: f64) -> Result<BSplineSurface> {
    let mut sides = sides.into_iter();
    let (Some(c0), Some(c1), Some(c2)) = (sides.next(), sides.next(), sides.next()) else {
        return Err(SolidError::invalid_input(
            OP_SPLINE,
            "a Coons patch of other than three or four sides",
        ));
    };
    let c3 = match sides.next() {
        Some(c3) => c3,
        None => at_point(c0.ends()?.start)?,
    };
    if sides.next().is_some() {
        return Err(SolidError::invalid_input(
            OP_SPLINE,
            "a Coons patch of other than three or four sides",
        ));
    }
    let [u0, u1] = compatible(c0, reversed(c2)?)?;
    let [v0, v1] = compatible(reversed(c3)?, c1)?;
    let mut quad = [u0, u1, v0, v1];
    BSplineSurface::create_coons_patch(tol, true, &mut quad, &mut [])
}

/// `patch`, the Coons patch of a loop of three curves ([`coons_patch_of_loop`]), with every control
/// point of its collapsed side (u min) at that side's first, each keeping its weight: one point. A face's edges meet at a corner only within their tolerance, so the third curve can
/// end a hair (1e-9 mm in a sketch's outline, up to that tolerance in an import) from where the first starts and the side's two ends with it: a side nearly
/// a point and not one, which the B-rep check refuses (`SmSurface::Test #5`, close to singular,
/// should be tightened to exactly singular). The side moves by no more than that gap.
///
/// # Errors
///
/// `InvalidInput` for a patch with no net; those of the net's points.
fn corner_side(patch: &BSplineSurface) -> Result<BSplineSurface> {
    let mut net = patch
        .gw_nurb()
        .ok_or_else(|| SolidError::invalid_input(OP_SPLINE, "a Coons patch without its net"))?
        .clone();
    let corner = net.cpt(0, 0)?.to_euclid();
    for j in 0..=net.m() {
        let point = net.cpt_mut(0, j)?;
        *point = CPoint::weighted(corner, point.w);
    }
    Ok(BSplineSurface::from_gw_nurb(&net))
}

/// How far in from each corner of a Coons patch's box (a fraction of each side) its normal is
/// read for a fold ([`face_spline_sheet`]).
const CORNER_IN: f64 = 1e-4;

/// The edges round the first loop of face `f` of `b` as its upward use runs it, each as a B-spline
/// copy of its curve over its interval (`CreateTrimmedNURBSCurve`), end to end.
fn loop_sides(k: &mut Kernel, b: &Brep, f: FaceId) -> Result<Vec<BSplineCurve>> {
    let fu = fp2::upward_faceuse(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP_SPLINE, "a face without its upward use"))?;
    let lu = eu1::faceuse_loopuses(b, fu, false, None)?
        .first()
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP_SPLINE, "a face without its loop"))?;
    let mut sides = Vec::new();
    for eu in loopuse::edgeuses(b, lu, None, None)? {
        let e = eu1::edge(b, eu)?
            .ok_or_else(|| SolidError::invalid_input(OP_SPLINE, "an edge use without its edge"))?;
        let c = create_trimmed_nurbs_curve(k, b, e)?
            .ok_or_else(|| not_rebuilt("an edge with no B-spline form"))?;
        let CurveKind::BSpline(c) = c.into_kind() else {
            return Err(not_rebuilt("an edge with no B-spline form"));
        };
        // as the loop runs
        sides.push(if eu1::orientation(b, eu)? == OrientType::Same {
            c
        } else {
            reversed(c)?
        });
    }
    Ok(sides)
}

/// Face `f` of `b`, bounded by two circles and two rulings of the cylinder `on`, as its patch: the
/// first parameter along the loop's first edge and the second along the next, as its upward use
/// runs it, so the natural normal is the face's and the sheet of it that starts at v min lists its
/// edges in the face's order (as [`face_spline_sheet`]'s does). `None` for a face with holes, of
/// other than four edges, or not between two circles and two rulings within `b`'s tolerance.
///
/// # Errors
///
/// `Unsupported` for an edge with no B-spline form; those of the curves.
pub fn cylinder_patch(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    on: &Cylinder,
) -> Result<Option<CylinderPatch>> {
    /// The points looked at along an edge: an arc between two of them is under half a turn.
    const POINTS: u32 = 16;
    if loops(b, f, false, None)?.len() != 1 {
        return Ok(None);
    }
    let sides = loop_sides(k, b, f)?;
    if sides.len() != 4 {
        return Ok(None);
    }
    let tol = b.tolerance();
    let mut round = Vec::new();
    let mut along = Vec::new();
    let mut corner = None;
    for side in &sides {
        let net = side
            .gw_nurb()
            .ok_or_else(|| not_rebuilt("an edge with no B-spline form"))?;
        let (lo, hi) = net.param_bounds();
        let mut points = Vec::new();
        for i in 0..=POINTS {
            let t = f64::from(i) / f64::from(POINTS);
            points.push(net.eval(lo + (hi - lo) * t, Side::Left)?);
        }
        let (Some(&start), Some(&end)) = (points.first(), points.last()) else {
            return Ok(None);
        };
        corner = corner.or(Some(start));
        let height = on.height(start);
        if points.iter().all(|&p| on.on_circle(p, height, tol)) {
            let turn = |(&p, &q): (&Point3, &Point3)| {
                let (x, y) = on.frame_at(p);
                det::atan2(
                    q.dot(y) - on.centre_at(q).dot(y),
                    q.dot(x) - on.centre_at(q).dot(x),
                )
            };
            along.push(None);
            round.push(Some(
                points
                    .iter()
                    .zip(points.iter().skip(1))
                    .map(turn)
                    .sum::<f64>(),
            ));
        } else if on.is_ruling(start, end, tol)
            && points
                .iter()
                .all(|&p| on.on_circle(p, on.height(p), tol) && on.is_ruling(start, p, tol))
        {
            round.push(None);
            along.push(Some(on.height(end) - height));
        } else {
            return Ok(None);
        }
    }
    let (Some(corner), [r0, r1, r2, r3], [a0, a1, a2, a3]) =
        (corner, round.as_slice(), along.as_slice())
    else {
        return Ok(None);
    };
    let (sweep, rise, round_first) = match ((r0, a1, r2, a3), (a0, r1, a2, r3)) {
        ((Some(sweep), Some(rise), Some(_), Some(_)), _) => (*sweep, *rise, true),
        (_, (Some(rise), Some(sweep), Some(_), Some(_))) => (*sweep, *rise, false),
        _ => return Ok(None),
    };
    Ok(Some(CylinderPatch {
        on: *on,
        corner,
        sweep,
        rise,
        round_first,
    }))
}

/// Face `f` of `b`, when its surface is a plane, rebuilt as a one-face sheet on the bilinear
/// Coons patch of its edges: a spline surface whose whole box is the face. The edges are taken
/// round the face's one loop as its upward use runs it, each as a B-spline copy of its curve
/// over its interval (`CreateTrimmedNURBSCurve`), and bound the patch [`coons_patch_of_loop`]
/// makes (three edges: its fourth side collapsed to the corner where the third meets the
/// first, one point: [`corner_side`]). The patch's sides are the edges themselves,
/// and each of its points is an affine combination of points of the edges, so it lies in their
/// plane; its degrees are the edges' own (a skin of two cubic sections gives (3, 1), its wall).
/// `None` for a face that is not on a plane.
///
/// # Errors
///
/// `Unsupported` for a planar face with holes or with fewer than three or more than four edges,
/// an edge with no B-spline form, or a patch that folds (its normal not the face's at every
/// point of a 5 by 5 grid inside its box and next to each of its corners: a dart-shaped
/// outline); those of the curves, the compatibility, the patch and the sheet.
pub fn face_spline_sheet(k: &mut Kernel, b: &Brep, f: FaceId) -> Result<Option<Brep>> {
    let face = b.face(f)?;
    let surface = face
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP_SPLINE, "a face without a surface"))?;
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    let normal = plane.position().z_axis();
    if loops(b, f, false, None)?.len() != 1 {
        return Err(not_rebuilt("a planar face with holes"));
    }
    let sides = loop_sides(k, b, f)?;
    if !(3..=4).contains(&sides.len()) {
        return Err(not_rebuilt(
            "a planar face of other than three or four edges",
        ));
    }
    let tol = context_zone_tol_3d(k, None, SmallTopoType::NormalSize);
    let three = sides.len() == 3;
    let mut patch = coons_patch_of_loop(sides, tol)?;
    if three {
        patch = corner_side(&patch)?;
    }
    let patch = Surface::from(patch);
    // no fold: the patch faces the face's way inside its box, on a 5 by 5 grid and next to
    // each corner (not upstream: a dart's Coons patch folds only near its reflex corner, where
    // the bilinear Jacobian of the outline (0, 0), (4, 0), (t, t), (0, 4) is 8t - 16, and the
    // grid missed it at t = 1.95, found by SCX's truth catalogue; a corner itself, where a
    // three-sided patch collapses, has no normal to read)
    let bx = patch.natural_uv_domain_with_nurb(k)?;
    let steps = (1..=5).map(|i| f64::from(i) / 6.0);
    let grid = steps
        .clone()
        .flat_map(|fu| steps.clone().map(move |fv| (fu, fv)));
    let corners = [
        (CORNER_IN, CORNER_IN),
        (1.0 - CORNER_IN, CORNER_IN),
        (CORNER_IN, 1.0 - CORNER_IN),
        (1.0 - CORNER_IN, 1.0 - CORNER_IN),
    ];
    for (fu, fv) in grid.chain(corners) {
        let uv = bx.evaluate(fu, fv);
        let n = patch.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(n.dot(normal) > 0.0) {
            return Err(not_rebuilt(
                "a planar face whose Coons patch folds (its outline is not convex enough)",
            ));
        }
    }
    // the patch's v min side is the loop's first edge (`coons_patch_of_loop`): the sheet lists
    // its edges in the face's order
    let (sheet, _) = sheet_on_from(k, patch, b.tolerance(), BoxSide::VMin)?;
    Ok(Some(sheet))
}

const OP_EDITABLE: &str = "topology::brep::sheet::editable_sheet";

/// Face `f` of `b` as a one-face sheet whose surface has a control net to edit, its whole box
/// the face; `None` for a face on a B-spline surface (it has one already).
/// - A plane: [`face_spline_sheet`], the Coons spline of its edges.
/// - A cone (a cylinder too), a sphere, a torus, a surface of revolution or of extrusion: its
///   surface's exact NURBS form, the B-spline the kernel keeps for it (its circles rational
///   quadratics), on a sheet over its whole box. Only for a face that is its surface's whole box,
///   bounded by the box's sides (the natural trim of
///   [`crate::topology::face::p1::trim_boundary_rectangle`], a pole a point or an edge): a face
///   trimmed inside it would lose its trims to a whole-box sheet. A closed surface's two seam
///   sides are one edge used twice and a pole is a point (`CreateFaceFromSurface` shares
///   coincident sides and drops degenerate ones).
///
/// `b` is unchanged.
///
/// # Errors
///
/// `Unsupported` for a surface of another kind (an offset, a blend, a ball patch: no exact
/// NURBS form here) and for a face that is not its surface's whole box; those of
/// [`face_spline_sheet`], the copy, the trim query and the sheet.
pub fn editable_sheet(k: &mut Kernel, b: &Brep, f: FaceId) -> Result<Option<Brep>> {
    let surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP_EDITABLE, "a face without a surface"))?;
    match surface.kind() {
        SurfaceKind::BSpline(_) => Ok(None),
        SurfaceKind::Plane(_) => face_spline_sheet(k, b, f),
        SurfaceKind::Cone(_)
        | SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_)
        | SurfaceKind::SurfOfRevolution(_)
        | SurfaceKind::SurfOfExtrusion(_) => exact_form_sheet(k, b, f, surface).map(Some),
        _ => Err(SolidError::Unsupported {
            operation: OP_EDITABLE,
            reason: "a face with no exact NURBS form",
        }),
    }
}

/// The sheet on `surface`'s exact NURBS form over its whole box, when face `f` of `b` is that
/// whole box ([`editable_sheet`]).
fn exact_form_sheet(k: &mut Kernel, b: &Brep, f: FaceId, surface: &Surface) -> Result<Brep> {
    use crate::geom::attribute::ObjectKey;
    use crate::geom::object::ObjectRef;
    use crate::topology::brep::p3::{brep_copy_mapped, with_nurb};
    use crate::topology::face::p1::trim_boundary_rectangle;

    // the trim query builds the face's trim boundary: on a copy, so `b` is only read
    let (mut c, map) = brep_copy_mapped(k, b)?;
    let Some(EntityRef::Face(cf)) = map.get_at(Some(EntityRef::Face(f)))? else {
        return Err(SolidError::invalid_input(
            OP_EDITABLE,
            "a face without its copy",
        ));
    };
    let key_of = |e: EntityRef| ObjectRef {
        type_code: 0,
        key: ObjectKey(match e {
            EntityRef::Edgeuse(eu) => u64::from(eu.index()),
            _ => 0,
        }),
    };
    if !trim_boundary_rectangle(k, &mut c, cf, &key_of)?.natural {
        return Err(SolidError::Unsupported {
            operation: OP_EDITABLE,
            reason: "a face that is not its surface's whole box",
        });
    }
    let form = with_nurb(k, surface)?
        .ok_or_else(|| SolidError::invalid_input(OP_EDITABLE, "a surface with no NURBS form"))?;
    let nurb = form
        .gw_nurb()
        .ok_or_else(|| SolidError::invalid_input(OP_EDITABLE, "a surface with no NURBS form"))?;
    let (sheet, _) = sheet_on(
        k,
        Surface::from(BSplineSurface::from_gw_nurb(nurb)),
        b.tolerance(),
    )?;
    Ok(sheet)
}

const OP_PIECES: &str = "topology::brep::sheet::one_surface";

/// A sheet's faces as the pieces of one surface ([`one_surface`]): the surface, its whole box,
/// each face with its box on the surface, and the parameters the pieces are cut at.
#[derive(Debug, Clone)]
pub struct Pieces {
    /// The surface the faces are the pieces of: a B-spline surface on their parameters.
    pub surface: Surface,
    /// The surface's whole box: the faces' boxes together.
    pub whole: Extent2d,
    /// Each face and its box, by u interval, then by v interval within it: the order
    /// [`sheet_of`] makes its faces in.
    pub faces: Vec<(FaceId, Extent2d)>,
    /// The u parameters between the pieces, increasing.
    pub u_cuts: Vec<f64>,
    /// The v parameters between the pieces, increasing.
    pub v_cuts: Vec<f64>,
}

impl Pieces {
    /// Whether side `side` of a face's box `bx` is on the same side of the whole box.
    #[must_use]
    pub fn on_side(&self, bx: &Extent2d, side: BoxSide) -> bool {
        side.at(bx) == side.at(&self.whole)
    }
}

/// The one surface `b`'s faces are the pieces of, as a split (`SmBrep::CreateFacesFromSurface`,
/// [`sheet_of`]) leaves them, or `None` where they are not: each face a B-spline surface's whole
/// box bounded by one loop, the boxes tiling one box on one grid of parameters, and each piece
/// continuing its neighbour exactly (the same degrees, rationality and knots across the cut, the
/// row they share the same bit for bit, their parameters meeting). The pieces are joined back
/// ([`join`], in v within each u interval, then in u), the shared row once; a knot at a cut is
/// kept where removing it would move the net at all.
///
/// # Errors
///
/// Those of the face queries and the join.
pub fn one_surface(k: &Kernel, b: &Brep) -> Result<Option<Pieces>> {
    let mut cells: Vec<(FaceId, Extent2d, NurbSurface)> = Vec::new();
    for f in faces(b, None)? {
        let Some(s) = face_surface(b, f)? else {
            return Ok(None);
        };
        let SurfaceKind::BSpline(spline) = s.kind() else {
            return Ok(None);
        };
        let Some(net) = spline.gw_nurb() else {
            return Ok(None);
        };
        let bx = uv_domain(b, f)?;
        if !s.is_whole_box(k, &bx)? || loops(b, f, false, None)?.len() != 1 {
            return Ok(None);
        }
        cells.push((f, bx, net.clone()));
    }
    // the grid: every face's box one cell of it, each cell one face's
    let breaks = |of: &dyn Fn(&Extent2d) -> [f64; 2]| -> Vec<f64> {
        let mut x: Vec<f64> = cells.iter().flat_map(|(_, bx, _)| of(bx)).collect();
        x.sort_by(f64::total_cmp);
        x.dedup();
        x
    };
    let us = breaks(&|bx: &Extent2d| [bx.min().x, bx.max().x]);
    let vs = breaks(&|bx: &Extent2d| [bx.min().y, bx.max().y]);
    let (columns, rows) = (us.len().saturating_sub(1), vs.len().saturating_sub(1));
    if columns.checked_mul(rows) != Some(cells.len()) || cells.is_empty() {
        return Ok(None);
    }
    let interval = |x: &[f64], a: f64, b: f64| {
        x.windows(2)
            .position(|w| matches!(w, [p, q] if *p == a && *q == b))
    };
    let mut grid: Vec<Option<(FaceId, Extent2d, NurbSurface)>> = vec![None; cells.len()];
    for cell in cells {
        let bx = &cell.1;
        let (Some(i), Some(j)) = (
            interval(&us, bx.min().x, bx.max().x),
            interval(&vs, bx.min().y, bx.max().y),
        ) else {
            return Ok(None);
        };
        let Some(slot) = i
            .checked_mul(rows)
            .and_then(|x| x.checked_add(j))
            .and_then(|x| grid.get_mut(x))
        else {
            return Ok(None);
        };
        if slot.is_some() {
            return Ok(None);
        }
        *slot = Some(cell);
    }
    let grid: Vec<(FaceId, Extent2d, NurbSurface)> = grid.into_iter().flatten().collect();
    // each u interval's pieces joined in v, then the columns in u
    let mut joined_columns: Vec<NurbSurface> = Vec::new();
    for i in 0..columns {
        let column = i
            .checked_mul(rows)
            .and_then(|a| Some(a..a.checked_add(rows)?))
            .and_then(|r| grid.get(r))
            .ok_or_else(|| SolidError::invalid_input(OP_PIECES, "a column past the grid"))?;
        let Some(c) = joined(column.iter().map(|(_, _, s)| s), Direction::V)? else {
            return Ok(None);
        };
        joined_columns.push(c);
    }
    let Some(whole_net) = joined(joined_columns.iter(), Direction::U)? else {
        return Ok(None);
    };
    let surface = Surface::from(BSplineSurface::from_gw_nurb(&whole_net));
    let whole = surface.natural_uv_domain_with_nurb(k)?;
    let inner = |x: &[f64]| -> Vec<f64> {
        x.iter()
            .skip(1)
            .take(x.len().saturating_sub(2))
            .copied()
            .collect()
    };
    Ok(Some(Pieces {
        surface,
        whole,
        faces: grid.into_iter().map(|(f, bx, _)| (f, bx)).collect(),
        u_cuts: inner(&us),
        v_cuts: inner(&vs),
    }))
}

/// The pieces of `pieces` joined in `dir`, each continuing the one before exactly, or `None`
/// where one does not.
fn joined<'a>(
    mut pieces: impl Iterator<Item = &'a NurbSurface>,
    dir: Direction,
) -> Result<Option<NurbSurface>> {
    let Some(first) = pieces.next() else {
        return Err(SolidError::invalid_input(OP_PIECES, "no pieces to join"));
    };
    let mut out = first.clone();
    for next in pieces {
        if !continues(&out, next, dir)? {
            return Ok(None);
        }
        // a knot removed only where the net does not move at all
        out = join(&out, next, dir, 0.0)?;
    }
    Ok(Some(out))
}

/// Whether `b` continues `a` past its end in `dir` exactly: the same degrees and rationality,
/// the same knots and net size the other way, `b`'s parameters starting where `a`'s end, and
/// `a`'s last row `b`'s first, bit for bit.
fn continues(a: &NurbSurface, b: &NurbSurface, dir: Direction) -> Result<bool> {
    let same = |x: &[f64], y: &[f64]| {
        x.len() == y.len() && x.iter().zip(y).all(|(p, q)| p.to_bits() == q.to_bits())
    };
    let bits = |c: &CPoint| [c.x.to_bits(), c.y.to_bits(), c.z.to_bits(), c.w.to_bits()];
    if a.degrees() != b.degrees() || a.is_rational() != b.is_rational() {
        return Ok(false);
    }
    let (across, along) = if dir == Direction::U {
        ((a.v_knots(), b.v_knots()), (a.u_knots(), b.u_knots()))
    } else {
        ((a.u_knots(), b.u_knots()), (a.v_knots(), b.v_knots()))
    };
    let meet = matches!(
        (along.0.last(), along.1.first()),
        (Some(x), Some(y)) if x.to_bits() == y.to_bits()
    );
    if !same(across.0, across.1) || !meet {
        return Ok(false);
    }
    let (count, a_end) = if dir == Direction::U {
        (a.m(), a.n())
    } else {
        (a.n(), a.m())
    };
    for i in 0..=count {
        let (p, q) = if dir == Direction::U {
            (a.cpt(a_end, i)?, b.cpt(0, i)?)
        } else {
            (a.cpt(i, a_end)?, b.cpt(i, 0)?)
        };
        if bits(&p) != bits(&q) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A new sheet of `surface` cut at the u parameters `u_cuts`, then each piece at the v
/// parameters `v_cuts` (each increasing, inside the surface's box), one face a piece on its
/// whole box, stitched at `tolerance`; and each face with its box, by u interval, then by v
/// interval within it (the order [`one_surface`] gives its faces in). The pieces are cut where
/// asked and nowhere else: a knot of low continuity elsewhere (an extension's joint) stays
/// inside its face, as on a sheet of one face ([`sheet_on`]).
///
/// # Errors
///
/// `InvalidInput` for cuts not increasing or not inside the box; those of the split, the face
/// construction and the stitch.
pub fn sheet_of(
    k: &mut Kernel,
    surface: Surface,
    u_cuts: &[f64],
    v_cuts: &[f64],
    tolerance: f64,
) -> Result<(Brep, Vec<(FaceId, Extent2d)>)> {
    let bx = surface.natural_uv_domain_with_nurb(k)?;
    let inside = |cuts: &[f64], lo: f64, hi: f64| {
        cuts.iter().all(|&c| lo < c && c < hi)
            && cuts.windows(2).all(|w| matches!(w, [a, b] if a < b))
    };
    if !inside(u_cuts, bx.min().x, bx.max().x) || !inside(v_cuts, bx.min().y, bx.max().y) {
        return Err(SolidError::invalid_input(
            OP_SHEET_OF,
            "cuts not increasing inside the surface's box",
        ));
    }
    let mut columns = Vec::new();
    let mut rest = surface;
    for &u in u_cuts {
        let (left, right) = rest.split_at(k, u, SurfParamType::U)?;
        columns.push(left);
        rest = right;
    }
    columns.push(rest);
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    b.set_tolerance(tolerance);
    let mut made = Vec::new();
    let mut place = |k: &mut Kernel, b: &mut Brep, s: Surface| -> Result<()> {
        let bx = s.natural_uv_domain_with_nurb(k)?;
        made.push((face_on(k, b, s, &bx)?, bx));
        Ok(())
    };
    for column in columns {
        let mut rest = column;
        for &v in v_cuts {
            let (low, high) = rest.split_at(k, v, SurfParamType::V)?;
            place(k, &mut b, low)?;
            rest = high;
        }
        place(k, &mut b, rest)?;
    }
    b.refresh_cached_topology();
    if made.len() > 1 {
        stitch_faces(k, &mut b, tolerance, None, false)?;
        b.refresh_cached_topology();
    }
    Ok((b, made))
}

const OP_SHEET_OF: &str = "topology::brep::sheet::sheet_of";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::NOW;
    use crate::topology::EdgeId;

    /// Independently constructed exact spline surfaces S(u,v) = (u,v,uv) have
    /// trims overlapping on [1/4,3/4] x [1/8,7/8]. The intersection curves form
    /// the rim of this region. If an overlap verdict is treated as a measured
    /// whole-surface distance, `FaceIntersect` takes both faces' edges and
    /// returns two copies of each shared side.
    #[test]
    fn overlapping_spline_faces_return_each_boundary_once() {
        use crate::intersect::api_intersectors::{intersect_faces, FaceBodies};

        const TOL: f64 = 1e-6;

        let mut k = Kernel::default();
        let make_face = |k: &mut Kernel, u_min, u_max| {
            let net = NurbSurface::new(
                vec![
                    vec![
                        CPoint::new(0.0, 0.0, 0.0, NOW),
                        CPoint::new(0.0, 1.0, 0.0, NOW),
                    ],
                    vec![
                        CPoint::new(1.0, 0.0, 0.0, NOW),
                        CPoint::new(1.0, 1.0, 1.0, NOW),
                    ],
                ],
                1,
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap();
            let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
            b.set_tolerance(TOL);
            let trim = Extent2d::from_bounds(u_min, 0.125, u_max, 0.875);
            let f = face_on(k, &mut b, of(&net), &trim).unwrap();
            b.refresh_cached_topology();
            (b, f)
        };
        let (mut a, fa) = make_face(&mut k, 0.0, 0.75);
        let (mut b, fb) = make_face(&mut k, 0.25, 1.0);
        let hit = intersect_faces(&k, FaceBodies::Two(&mut a, &mut b), fa, fb, true).unwrap();

        assert_eq!(hit.curves.len(), 4, "one curve for each overlap side");
        assert!(hit.points.unwrap().is_empty());
        let sides = [
            (true, 0.25, 0.125, 0.875),
            (true, 0.75, 0.125, 0.875),
            (false, 0.125, 0.25, 0.75),
            (false, 0.875, 0.25, 0.75),
        ];
        let mut seen = [false; 4];
        for curve in &hit.curves {
            let ivl = curve.natural_interval();
            let samples = [0.0, 0.25, 0.5, 0.75, 1.0]
                .map(|t| curve.evaluate_point(&k, ivl.evaluate(t)).unwrap());
            assert!(samples.iter().all(|p| (p.z - p.x * p.y).abs() < TOL));
            let side = sides
                .iter()
                .position(|&(fixed_x, level, lo, hi)| {
                    let axes = |p: Point3| if fixed_x { (p.x, p.y) } else { (p.y, p.x) };
                    let (_, start) = axes(samples[0]);
                    let (_, end) = axes(samples[4]);
                    (start.min(end) - lo).abs() < TOL
                        && (start.max(end) - hi).abs() < TOL
                        && samples.iter().all(|&p| {
                            let (fixed, along) = axes(p);
                            (fixed - level).abs() < TOL && (lo - TOL..=hi + TOL).contains(&along)
                        })
                })
                .expect("each curve spans one complete, expected overlap side");
            assert!(!seen[side], "duplicate overlap side {side}");
            seen[side] = true;
        }
        assert!(seen.into_iter().all(|matched| matched));
    }

    /// A row of the crease's net at `x`, `z`: y from 0 to 4.
    fn row(x: f64, z: f64) -> Vec<CPoint> {
        vec![CPoint::new(x, 0.0, z, NOW), CPoint::new(x, 4.0, z, NOW)]
    }

    /// A surface of degree 1 both ways on the rows at `(x, z)`, over u knots `u`.
    fn spline(rows: &[(f64, f64)], u: &[f64]) -> NurbSurface {
        NurbSurface::new(
            rows.iter().map(|&(x, z)| row(x, z)).collect(),
            1,
            1,
            u.to_vec(),
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap()
    }

    /// The crease: flat from x = 0 to 5, then up to z = 5; its knot u = 0.5 the crease.
    fn crease() -> NurbSurface {
        spline(
            &[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)],
            &[0.0, 0.0, 0.5, 1.0, 1.0],
        )
    }

    fn of(n: &NurbSurface) -> Surface {
        Surface::from(BSplineSurface::from_gw_nurb(n))
    }

    /// The net and knots, bit for bit.
    fn bits(s: &NurbSurface) -> (Vec<u64>, Vec<u64>, Vec<[u64; 4]>) {
        let knots = |x: &[f64]| x.iter().map(|t| t.to_bits()).collect();
        let net = s
            .rows()
            .flatten()
            .map(|c| [c.x.to_bits(), c.y.to_bits(), c.z.to_bits(), c.w.to_bits()])
            .collect();
        (knots(s.u_knots()), knots(s.v_knots()), net)
    }

    #[test]
    fn a_sheet_cut_from_a_surface_gives_the_surface_back() {
        let mut k = Kernel::default();
        let s = crease();
        let (b, made) = sheet_of(&mut k, of(&s), &[0.5], &[], 1e-6).unwrap();
        assert_eq!(made.len(), 2);
        let pieces = one_surface(&k, &b).unwrap().unwrap();
        assert_eq!(pieces.u_cuts, [0.5]);
        assert!(pieces.v_cuts.is_empty());
        // the faces in the order the sheet made them
        let ids = |x: &[(FaceId, Extent2d)]| x.iter().map(|(f, _)| *f).collect::<Vec<_>>();
        assert_eq!(ids(&pieces.faces), ids(&made));
        let SurfaceKind::BSpline(back) = pieces.surface.kind() else {
            panic!("not a B-spline: {:?}", pieces.surface.kind());
        };
        assert_eq!(bits(back.gw_nurb().unwrap()), bits(&s));
        // the first piece is on the whole box's u min side and both v sides, not its u max
        let (_, first) = made[0];
        assert!(pieces.on_side(&first, BoxSide::UMin));
        assert!(!pieces.on_side(&first, BoxSide::UMax));
        assert!(pieces.on_side(&first, BoxSide::VMin) && pieces.on_side(&first, BoxSide::VMax));
    }

    #[test]
    fn faces_that_do_not_continue_each_other_are_not_one_surface() {
        let mut k = Kernel::default();
        let left = spline(&[(0.0, 0.0), (5.0, 0.0)], &[0.0, 0.0, 0.5, 0.5]);
        let sheet = |k: &mut Kernel, right: &NurbSurface| {
            let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
            for n in [&left, right] {
                let s = of(n);
                let bx = s.natural_uv_domain_with_nurb(k).unwrap();
                face_on(k, &mut b, s, &bx).unwrap();
            }
            b.refresh_cached_topology();
            b
        };
        // the right piece where the left one ends: one surface
        let meets = spline(&[(5.0, 0.0), (5.0, 5.0)], &[0.5, 0.5, 1.0, 1.0]);
        let b = sheet(&mut k, &meets);
        assert!(one_surface(&k, &b).unwrap().is_some());
        // lifted off it by 1: not
        let lifted = spline(&[(5.0, 1.0), (5.0, 6.0)], &[0.5, 0.5, 1.0, 1.0]);
        let b = sheet(&mut k, &lifted);
        assert!(one_surface(&k, &b).unwrap().is_none());
    }

    /// The edge of `b` through `p`.
    fn edge_through(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
        let p = Point3::new(p[0], p[1], p[2]);
        crate::topology::brep::p1::edges(b, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                crate::query::api_queries::edge_closest_point(k, b, e, p)
                    .is_ok_and(|c| c.closest.distance < 1e-9)
            })
            .unwrap_or_else(|| panic!("no edge through {p:?}"))
    }

    fn mapped(m: &Merged, e: EdgeId) -> Option<EdgeId> {
        m.edges.iter().find(|(o, _)| *o == e).unwrap().1
    }

    /// tangency-labs/solidcraft#16634: a seam 5e-6 mm from the sheet's boundary, on a body with a
    /// 1e-6 tolerance, is not the boundary edge. It is gone, so the two faces it joined merge.
    #[test]
    fn a_seam_within_ten_tolerances_of_a_boundary_edge_is_gone_and_its_faces_merge() {
        let mut k = Kernel::default();
        let s = spline(&[(0.0, 0.0), (10.0, 0.0)], &[0.0, 0.0, 1.0, 1.0]);
        let (b, _) = sheet_of(&mut k, of(&s), &[5e-7], &[], 1e-6).unwrap();
        assert_eq!(b.face_list().len(), 2);
        let m = merged_faces(&mut k, &b).expect("the seam is gone, so the two faces merge");
        assert_eq!(faces(&m.brep, None).unwrap().len(), 1);
    }

    /// A real join still maps after the ten-tolerance window is narrowed (#16634). The tiny
    /// boundary pieces of a sheet cut ten tolerances from its edge are five tolerances from that
    /// edge's start; they lie on the joined edge, so they map to it. Only the parallel seam, ten
    /// tolerances from the boundary, is gone.
    #[test]
    fn a_joined_boundary_piece_at_five_tolerances_still_maps_to_its_joined_edge() {
        let mut k = Kernel::default();
        let s = spline(&[(0.0, 0.0), (10.0, 0.0)], &[0.0, 0.0, 1.0, 1.0]);
        let (b, _) = sheet_of(&mut k, of(&s), &[1e-6], &[], 1e-6).unwrap();
        let tiny_bottom = edge_through(&k, &b, [5e-6, 0.0, 0.0]);
        let tiny_top = edge_through(&k, &b, [5e-6, 4.0, 0.0]);
        let seam = edge_through(&k, &b, [1e-5, 2.0, 0.0]);
        let m = merged_faces(&mut k, &b).unwrap();
        let bottom = edge_through(&k, &m.brep, [5.0, 0.0, 0.0]);
        let top = edge_through(&k, &m.brep, [5.0, 4.0, 0.0]);
        assert_eq!(mapped(&m, tiny_bottom), Some(bottom));
        assert_eq!(mapped(&m, tiny_top), Some(top));
        assert_eq!(mapped(&m, seam), None);
    }

    #[test]
    fn preserve_side_splits_keeps_split_opposite_rim_on_full_turn_cylinder() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::math::Vec3;
        use crate::surface::cone::Cone;
        use crate::topology::brep::p3::with_kernel_callbacks;
        use crate::topology::brep::p9::make_vertex_split_edge;

        let mut k = Kernel::default();
        let pl = Axis2Placement::new(Point3::ZERO, Vec3::X, Vec3::Y);
        let cyl = Cone::create_canonical(&k, &pl, 5.0, 5.0, 10.0, false, false).unwrap();
        let (mut orig, orig_f) = sheet_on(&mut k, Surface::from(cyl), 1e-6).unwrap();
        assert_eq!(orig.edge_list().len(), 3);

        // Split the top rim at (-5, 0, 10) (halfway round the closed circle) so orig has 4 edges.
        let top_edge = edge_through(&k, &orig, [0.0, 5.0, 10.0]);
        let hit =
            crate::query::edge::closest_point(&k, &orig, top_edge, Point3::new(-5.0, 0.0, 10.0))
                .unwrap()
                .unwrap();
        orig.set_editing_enabled(true);
        let split = with_kernel_callbacks(&mut k, &mut orig, |k, b, env| {
            make_vertex_split_edge(k, b, top_edge, hit.parameter, env, &|e, _| {
                loopuse::notify_ref(EntityRef::Edge(e))
            })
        })
        .unwrap();
        assert!(split.split);
        orig.refresh_cached_topology();
        assert_eq!(orig.edge_list().len(), 4);

        // Rebuild on an extended cylinder (z in [-1, 10]) via sheet_on (3 edges), then preserve splits.
        let pl_ext = Axis2Placement::new(Point3::new(0.0, 0.0, -1.0), Vec3::X, Vec3::Y);
        let cyl_ext = Cone::create_canonical(&k, &pl_ext, 5.0, 5.0, 11.0, false, false).unwrap();
        let (mut grown, grown_f) = sheet_on(&mut k, Surface::from(cyl_ext), 1e-6).unwrap();
        assert_eq!(grown.edge_list().len(), 3);

        let bot_picked = edge_through(&k, &orig, [0.0, 5.0, 0.0]);
        let mapped_splits = preserve_side_splits(
            &mut k,
            &orig,
            orig_f,
            bot_picked,
            &mut grown,
            grown_f,
            BoxSide::VMin,
        )
        .unwrap();
        assert_eq!(grown.edge_list().len(), 4);
        assert_eq!(mapped_splits.len(), 2);

        // Plain unsplit cylinder stays at 3 edges (no spurious split).
        let cyl_plain = Cone::create_canonical(&k, &pl, 5.0, 5.0, 10.0, false, false).unwrap();
        let (plain, plain_f) = sheet_on(&mut k, Surface::from(cyl_plain), 1e-6).unwrap();
        let cyl_plain_ext =
            Cone::create_canonical(&k, &pl_ext, 5.0, 5.0, 11.0, false, false).unwrap();
        let (mut grown_plain, grown_plain_f) =
            sheet_on(&mut k, Surface::from(cyl_plain_ext), 1e-6).unwrap();
        let plain_bot = edge_through(&k, &plain, [0.0, 5.0, 0.0]);
        let none = preserve_side_splits(
            &mut k,
            &plain,
            plain_f,
            plain_bot,
            &mut grown_plain,
            grown_plain_f,
            BoxSide::VMin,
        )
        .unwrap();
        assert!(none.is_empty());
        assert_eq!(grown_plain.edge_list().len(), 3);
    }

    /// solidcraft#13619: a least-squares fit of a smooth grid (`lst_sq_approx` of
    /// z = 3 sin(x/12) cos(y/9) on 30 × 20 points 2 mm apart, a 7 × 6 bicubic net) makes a sheet
    /// of one face on its whole box, four edges round it, and the body check passes it with no
    /// finding at all, as `surface.from_net` and every net edit build their sheets.
    #[test]
    fn a_least_squares_fit_makes_a_valid_one_face_sheet() {
        use crate::math::det;
        use crate::nurbs::crv_fit::p1::ParamMethod;
        use crate::topology::brep::{validity_allowing_kinks, KinkedValidity};
        let grid: Vec<Vec<crate::math::Vec3>> = (0..30)
            .map(|i| {
                (0..20)
                    .map(|j| {
                        let (x, y) = (2.0 * f64::from(i), 2.0 * f64::from(j));
                        crate::math::Vec3::new(x, y, 3.0 * det::sin(x / 12.0) * det::cos(y / 9.0))
                    })
                    .collect()
            })
            .collect();
        let fit = crate::nurbs::srf_fit::lst_sq_approx(&grid, 6, 5, 3, 3, ParamMethod::ChordLength)
            .expect("the fit");
        let mut k = Kernel::default();
        let (mut b, _) =
            sheet_on(&mut k, of(&fit), 1e-6).expect("a sheet on the fit (#13619: 1001)");
        assert_eq!((b.face_list().len(), b.edge_list().len()), (1, 4));
        assert_eq!(
            validity_allowing_kinks(&mut k, &mut b).unwrap(),
            KinkedValidity::Valid(Vec::new())
        );
    }

    /// A net with a crease (degree 1, an interior knot) makes a valid sheet but for kink
    /// findings, which the check allows by their typed codes; nothing else is found.
    #[test]
    fn a_creased_sheet_is_valid_but_for_its_kinks() {
        use crate::topology::brep::{validity_allowing_kinks, KinkedValidity};
        let mut k = Kernel::default();
        let (mut b, _) = sheet_on(&mut k, of(&crease()), 1e-6).expect("a creased sheet");
        match validity_allowing_kinks(&mut k, &mut b).unwrap() {
            KinkedValidity::Valid(kinks) => {
                // the crease is found (a check that dropped kink findings would pass an empty
                // list), and every finding is a kink
                assert!(!kinks.is_empty(), "the crease makes no kink finding");
                assert!(
                    kinks
                        .iter()
                        .all(|f| crate::geom::assert_array::labels::KINKS.contains(&f.code)),
                    "{kinks:?}"
                );
            }
            other => panic!("{other:?}"),
        }
    }
}
