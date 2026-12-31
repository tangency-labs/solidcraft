//! Face, shell and region bounding boxes, face point and edge-crossing classification,
//! and the checked curve evaluation API entry point.
//!
//! Upstream: `source/SMLib/src/SmFace.cpp`, `source/SMLib/src/SmShell.cpp`,
//! `source/SMLib/src/SmRegion.cpp`, `source/SM_API/src/SmApiCurves.cpp`,
//! `source/SMLib/inc/SmFace.h`, `source/SMLib/inc/SmCurveClass.h`.
//!
//! | Rust                                  | Upstream                         |
//! |---------------------------------------|----------------------------------|
//! | [`evaluate_curve`]                    | `SmApiEvaluateCurve`             |
//! | [`calculate_bounding_box`]            | `SmFace::CalculateBoundingBox`   |
//! | [`calculate_shell_bounding_box_into`], [`calculate_shell_bounding_box`] | `SmShell::CalculateBoundingBox` |
//! | [`calculate_region_bounding_box_into`], [`calculate_region_bounding_box`] | `SmRegion::CalculateBoundingBox` |
//! | [`point_3d_classify`], [`Point3dClassifyOptions`] | `SmFace::Point3DClassify` |
//! | [`edge_curve_on_classify`], [`EdgeCurveOnOptions`], [`CurveOnClassification`] | `SmFace::EdgeCurveOnClassify` |
//! | [`ClassifyProblem`]                   | `SmClassifyProblem` (CO-PORTED; re-exported by `query::face::p3`) |
//!
//! Deviations: [`point_3d_classify`] and [`edge_curve_on_classify`] first refuse a face
//! with a coordinate above `1e150` (HANG-29,
//! [`crate::query::face::p3::check_face_coordinates`]); upstream does not return there.
//! A nullable curve is `Option<&Curve>`; `SmApiEvaluateCurve`'s three
//! optional output pointers become one returned `[position, d1, d2]` (all three are
//! evaluated upstream too). The face box returns its box (upstream writes its output
//! only on success). The shell and region boxes initialise `output` first and keep
//! the union of the children that succeeded before a failing child, as upstream's
//! in/out box does; [`calculate_shell_bounding_box`] / [`calculate_region_bounding_box`]
//! return the box instead. Shell and region boxes take `&mut Kernel` because the wire
//! edge traversal claims a context mark. The surface box of a face expands by the
//! face's own tolerance (what `SmBSplineSurface::CalculateBoundingBox` reads through
//! `GetFace()`): arena surfaces hold no owning face, so the B-spline/plane/revolution
//! box is computed unexpanded and expanded here, as the override's last step does.
//! `Point3DClassify` builds the surface's trimmed surface cache first
//! (`smsurf_GetSurfaceCache`, SmFace.cpp:12792) and hands it to `PointClassify`, which
//! upstream finds again through `SmCacheMgr::GetObjectCache`: built for a face with
//! loops, its face containment is done, so `PointClassify` classifies through the
//! leaf node containing the point before the vertex and loop tests (`query.face_p1`
//! `gen0160`: C++ FACE from an inside leaf, the vertex test alone gives VERTEX). The
//! cache is obtained with the face ([`face_surface_cache`]:
//! `CreateUVTrimCurves` and the face walk change the B-rep as upstream's do). Upstream switches the cache's point test off around the point
//! solves (SmFace.cpp:12801); the Rust solves take no cache, so the global solve is
//! [`Surface::global_point_solve_point_test_off`] (its face check keeps every
//! solution without fetching a cache); the cache check-out has nothing to act on. `EdgeCurveOnClassify` lifts a 2D curve to a
//! curve on the face's surface only when an upward edge use of the face is found (upstream lifts it
//! first and ignores `SetAll`'s status). No recursion: the enclosure of an edge's gap to a
//! plane (`edge_parts`, not upstream) halves Bézier pieces on an explicit stack, at most 40
//! times each and 1024 times per edge, then leaves the gap unproved.

use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::ignored;
use crate::error::query::QueryFailure;
use crate::geom::certified::{above, gamma};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::tol::{coincidence_tol_3d, xsect_tol_3d_from_zones, zone_tol3d};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::point_class::{ClassGeometry, PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::{NOW, NOZ};
use crate::query::brep::LazyBrep;
use crate::query::face::p2::{face_surface_cache, stored_face_surface_cache, FaceSurfaceCache};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::volume::Volume;
use crate::topology::face::p2 as fp2;
use crate::topology::shell::{self, ShellType};
use crate::topology::{
    edge, edgeuse::p1 as eu1, topology_traverser, vertex, Brep, BrepEdit, EdgeId, EdgeuseId,
    FaceId, LoopId, LoopuseStart, RegionId, ShellId,
};
use crate::{EntityRef, Result, SolidError};

const OP_CURVE: &str = "query::face::p1::evaluate_curve";
const OP_FACE_BOX: &str = "query::face::p1::calculate_bounding_box";
const OP_SHELL_BOX: &str = "query::face::p1::calculate_shell_bounding_box";
const OP_REGION_BOX: &str = "query::face::p1::calculate_region_bounding_box";
const OP_POINT: &str = "query::face::p1::point_3d_classify";
const OP_EDGE_CURVE: &str = "query::face::p1::edge_curve_on_classify";

// ---- SmApiEvaluateCurve ------------------------------------------------------------------

/// `SmApiEvaluateCurve`: position, first and second derivative of `curve` at
/// `parameter`, which must lie in the curve's natural interval (inclusive). Evaluates
/// from the left with nonzero tangents (upstream's defaults).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] (`SM_ERR_INVALID_INPUT`) for a null curve or a parameter
/// outside the natural interval (NaN included); those of the curve's evaluator.
pub fn evaluate_curve(k: &Kernel, curve: Option<&Curve>, parameter: f64) -> Result<[Vec3; 3]> {
    let curve = curve.ok_or_else(|| SolidError::invalid_input(OP_CURVE, "null curve"))?;

    // Negated in-range test so a NaN parameter is rejected too.
    let domain = curve.natural_interval();
    if !(parameter >= domain.min() && parameter <= domain.max()) {
        return Err(SolidError::invalid_input(
            OP_CURVE,
            "parameter outside natural domain",
        ));
    }

    let values = curve.evaluate(k, parameter, 2, true, true)?;
    let mut iter = values.into_iter();
    let missing = || SolidError::invalid_input(OP_CURVE, "curve returned too few derivatives");
    Ok([
        iter.next().ok_or_else(missing)?,
        iter.next().ok_or_else(missing)?,
        iter.next().ok_or_else(missing)?,
    ])
}

// ---- bounding boxes ------------------------------------------------------------------------

fn tight_face_box(k: &Kernel, lb: &mut LazyBrep<'_>, f: FaceId) -> Result<Extent3d> {
    let mut face_bbox = Extent3d::new();
    crate::query::face::p3::calculate_tight_bounding_box_into(k, lb, f, &mut face_bbox)?;
    Ok(face_bbox)
}

/// Not upstream (WR-755): the tolerance and the box within which the surfaces of two faces
/// are compared by their definitions: the larger face tolerance, and the two faces
/// together (where the surfaces must agree).
///
/// # Errors
///
/// Those of the face tolerances and bounding boxes.
pub fn surface_comparison_extent(
    k: &Kernel,
    brep: &Brep,
    face: FaceId,
    other: &Brep,
    other_face: FaceId,
) -> Result<(f64, Extent3d)> {
    let tol = fp2::tolerance(brep, face)?.max(fp2::tolerance(other, other_face)?);
    let region = calculate_bounding_box(k, brep, face, false)?
        .union(&calculate_bounding_box(k, other, other_face, false)?);
    Ok((tol, region))
}

/// Not upstream (#36787): whether two faces lie on round walls that are one where the faces
/// meet: [`Surface::is_one_wall_inside`] over the box both faces reach, within the tolerance
/// the intersector meets the two faces with. Two walls whose axes lean apart by a hair part
/// beyond any tolerance far along them, where only one of the faces goes. Walls standing end to
/// end share a rim and no wall ([`Surface::axis_runs_farther_than`]). `false` throughout a
/// boolean's second try with such walls apart (`Caches::leaning_walls_apart`).
///
/// # Errors
///
/// Those of the face tolerances and bounding boxes.
pub fn faces_share_one_wall(
    k: &Kernel,
    brep: &Brep,
    face: FaceId,
    other: &Brep,
    other_face: FaceId,
) -> Result<bool> {
    if k.caches.leaning_walls_apart.get() {
        return Ok(false);
    }
    let (Some(a), Some(b)) = (fp2::surface(brep, face)?, fp2::surface(other, other_face)?) else {
        return Ok(false);
    };
    let reach = xsect_tol_3d_from_zones(
        k,
        fp2::tolerance(brep, face)?,
        fp2::tolerance(other, other_face)?,
    );
    let (box_a, box_b) = (
        calculate_bounding_box(k, brep, face, false)?,
        calculate_bounding_box(k, other, other_face, false)?,
    );
    Ok(walls_are_one(a, b, reach, &box_a, &box_b))
}

/// Not upstream (#36787): whether the surfaces of two faces with the boxes `box_a` and `box_b`
/// (grown by the faces' tolerances, whose sum is `reach`) are one round wall where both boxes
/// reach. Disjoint boxes share nothing, and walls standing end to end share a rim no thicker
/// than `reach`, not a wall.
pub(crate) fn walls_are_one(
    a: &Surface,
    b: &Surface,
    reach: f64,
    box_a: &Extent3d,
    box_b: &Extent3d,
) -> bool {
    box_a.intersect(box_b).is_ok_and(|both| {
        a.axis_runs_farther_than(2.0 * reach, &both) && a.is_one_wall_inside(b, reach, &both)
    })
}

/// Not upstream (#36787): whether faces of two of `breps` share one round wall
/// ([`faces_share_one_wall`]) that is not the same surface to within a thousandth of that
/// tolerance: the walls a boolean's second try keeps apart.
///
/// # Errors
///
/// Those of the faces' surfaces, tolerances and bounding boxes.
pub(crate) fn breps_share_a_leaning_wall(k: &Kernel, breps: &[&Brep]) -> Result<bool> {
    struct Wall<'a> {
        surface: &'a Surface,
        tolerance: f64,
        extent: Extent3d,
    }
    fn walls<'a>(k: &Kernel, brep: &'a Brep) -> Result<Vec<Wall<'a>>> {
        let mut out = Vec::new();
        for face in brep.faces().ids() {
            let Some(surface) = fp2::surface(brep, face)? else {
                continue;
            };
            if matches!(surface.kind(), SurfaceKind::Cone(_)) {
                out.push(Wall {
                    surface,
                    tolerance: fp2::tolerance(brep, face)?,
                    extent: calculate_bounding_box(k, brep, face, false)?,
                });
            }
        }
        Ok(out)
    }
    if k.caches.leaning_walls_apart.get() {
        return Ok(false);
    }
    let one_and_leaning = |a: &Wall<'_>, b: &Wall<'_>| {
        let reach = xsect_tol_3d_from_zones(k, a.tolerance, b.tolerance);
        walls_are_one(a.surface, b.surface, reach, &a.extent, &b.extent)
            && a.surface
                .same_analytic_surface(b.surface, reach * 1e-3, &a.extent.union(&b.extent))
                != Some(true)
    };
    let mut before: Vec<Wall<'_>> = Vec::new();
    for brep in breps {
        let own = walls(k, brep)?;
        if own
            .iter()
            .any(|a| before.iter().any(|b| one_and_leaning(b, a)))
        {
            return Ok(true);
        }
        before.extend(own);
    }
    Ok(false)
}

/// Not upstream: whether the definitions show the surfaces of two faces to be different
/// surfaces: two different analytic kinds ([`Surface::is_other_analytic_kind`]), two planes
/// whose faces part by more than their tolerance band ([`planes_part`]), or two quadrics of
/// one kind that [`Surface::same_analytic_surface`] tells apart within
/// [`surface_comparison_extent`]. Faces on such surfaces meet in curves and points, however
/// parallel they leave a common edge. `false` where the definitions cannot tell (a B-spline,
/// an offset, an extrusion, a revolution): the faces may be on one surface.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without surface; those of
/// [`surface_comparison_extent`].
pub fn faces_on_other_surfaces(
    k: &Kernel,
    brep: &Brep,
    face: FaceId,
    other: &Brep,
    other_face: FaceId,
) -> Result<bool> {
    fn surface(b: &Brep, f: FaceId) -> Result<&Surface> {
        fp2::surface(b, f)?
            .ok_or_else(|| SolidError::invalid_input(OP_FACE_BOX, "face without surface"))
    }
    let (a, b) = (surface(brep, face)?, surface(other, other_face)?);
    if a.is_other_analytic_kind(b) {
        return Ok(true);
    }
    if let (SurfaceKind::Plane(pa), SurfaceKind::Plane(pb)) = (a.kind(), b.kind()) {
        return planes_part(k, brep, face, pb, other, other_face, pa);
    }
    // of one kind, only quadrics have definitions that tell two surfaces apart
    let quadric = |s: &Surface| {
        matches!(
            s.kind(),
            SurfaceKind::Cone(_) | SurfaceKind::Sphere(_) | SurfaceKind::Torus(_)
        )
    };
    if !(quadric(a) && quadric(b)) {
        return Ok(false);
    }
    let (tol, region) = surface_comparison_extent(k, brep, face, other, other_face)?;
    Ok(a.same_analytic_surface(b, tol, &region) == Some(false)
        && !faces_share_one_wall(k, brep, face, other, other_face)?)
}

/// Not upstream (#37415): the direction, a unit normal of the plane of `plane_face`, in which
/// the curved face `face` leaves that plane from their common edge `from` (an edge of `face`).
///
/// A side that runs into a plane flush, its first derivatives there 0, stays within rounding of
/// the plane for some distance from the edge, whatever it does beyond, so steps off the edge
/// show the two as one. The edges of `face` that start at the ends of `from` show where it goes:
/// each is read from there on, in its Bézier pieces, until a point of it is proved past the
/// coincidence tolerance of the two faces and the edge's own tolerance ([`edge_parts`]' bounds),
/// with no point before it proved possible past that band on the other side. The side of the
/// first such point is the side `face` lies on next to `from`: nearer the edge the two are one
/// place within the tolerance.
///
/// `None`, so that the caller's own reading stands, where `plane_face` is not planar; where the
/// first piece of such an edge lies on the plane to rounding ([`EFF_ZERO`]: the wall is the
/// plane along `from` and turns away elsewhere, which says nothing of this edge); where no edge
/// is proved to leave the plane (a face within the tolerance of it throughout); and where two
/// edges leave to different sides.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; unported or cancelled calls of the B-splines'
/// cutting.
pub(crate) fn leaves_plane_towards(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    from: EdgeId,
    plane_brep: &Brep,
    plane_face: FaceId,
) -> Result<Option<Vec3>> {
    let Some(SurfaceKind::Plane(plane)) = fp2::surface(plane_brep, plane_face)?.map(Surface::kind)
    else {
        return Ok(None);
    };
    let Some(level) = PlaneLevel::of_plane(plane) else {
        return Ok(None);
    };
    let zone = zone_tol3d(k, fp2::tolerance(b, face)?);
    let plane_zone = zone_tol3d(k, fp2::tolerance(plane_brep, plane_face)?);
    let coincidence = coincidence_tol_3d(k, zone, plane_zone);
    let ends = edge::vertices(b, from, None)?;
    let mut side: Option<bool> = None;
    for e in topology_traverser::face_edges(b, face)? {
        if e == from {
            continue;
        }
        let rec = b.edge(e)?;
        let Some(curve) = rec.curve.as_ref() else {
            continue;
        };
        let (start, end) = edge::start_end_vertices(b, e)?;
        let at_start = start.is_some() && ends.contains(&start);
        let at_end = end.is_some() && ends.contains(&end);
        if at_start == at_end {
            // away from `from`, or from one of its ends to the other
            continue;
        }
        let Some(mut pieces) = gap_pieces(curve, &rec.interval, &level)? else {
            continue;
        };
        if at_end {
            pieces = pieces.into_iter().rev().map(GapPiece::reversed).collect();
        }
        let flush = pieces.first().is_none_or(GapPiece::on_plane);
        if flush {
            return Ok(None);
        }
        let band = (coincidence + zone_tol3d(k, edge::tolerance(b, e)?)) * (1.0 + gamma(4));
        match (side, first_side(pieces, band)) {
            (_, None) => {}
            (None, found) => side = found,
            (Some(known), Some(found)) if known == found => {}
            _ => return Ok(None),
        }
    }
    let [x, y, z] = level.a;
    let normal = Vec3::new(x, y, z);
    Ok(side.map(|positive| if positive { normal } else { -normal }))
}

/// The side of the first point of `pieces` proved past `band`, no point before it possibly past
/// the band on the other side ([`leaves_plane_towards`]). `None` where none is proved within the
/// halvings [`edge_parts`] takes.
fn first_side(mut pieces: Vec<GapPiece>, band: f64) -> Option<bool> {
    if !band.is_finite() {
        return None;
    }
    pieces.reverse();
    let mut halvings = 0;
    while let Some(piece) = pieces.pop() {
        if piece.hull_within(band) {
            continue;
        }
        if let Some(positive) = piece.side_beyond(band) {
            return Some(positive);
        }
        // not enclosed: which side comes first is not known
        if piece.depth >= PLANE_GAP_DEPTH || halvings >= PLANE_GAP_HALVINGS {
            return None;
        }
        halvings += 1;
        let (left, right) = piece.halves();
        pieces.push(right);
        pieces.push(left);
    }
    None
}

/// The most halvings of Bézier pieces while one edge's gap to a plane is enclosed
/// ([`edge_parts`]).
const PLANE_GAP_HALVINGS: usize = 1024;
/// The most halvings of one Bézier piece of an edge ([`edge_parts`]).
const PLANE_GAP_DEPTH: usize = 40;

/// Not upstream: whether the planar faces `face` (on `face_plane`) and `other_face` (on
/// `other_plane`) part by more than their coincidence tolerance (the coincidence rule,
/// [`coincidence_tol_3d`]: the larger of their two zone tolerances and the contact tolerance):
/// a point of either face is proved to lie farther than that band from the other's plane.
/// The band was the sum of the two zone tolerances, the intersection tolerance: an insert's
/// side 5.6e-6 rad off a chamfered block's facet, 1.1e-5 outside it at the insert's corner
/// (#21687), stood within that sum, so the sector took the two walls for one while the
/// intersector, whose plane check reads the tolerance, had made no curve where the side
/// leaves the chamfer: the intersect lost both chamfer wedges. Two planes whose gap cannot
/// change by the coincidence tolerance over the two faces (the sine of their angle times the
/// diagonal of the faces' box) stand at an offset, not an angle, and keep the sum: the edge
/// the sector turns about was placed on both faces at the intersection tolerance
/// (`edge_solutions`), and read apart within it, two boxes whose bottoms lie 1.98e-5 apart
/// lost their intersection (goldens `boolean.api_brep` `more0080`). The gap to a plane is
/// affine, so over a planar face it is largest on the face's boundary, the exact edges. An
/// exact edge lies on the face's plane, within the edge's tolerance `τ_e` of its curve (the
/// tube, validity invariant 6), not on the curve: the curve may stand `τ_e + τ_f` off the
/// plane (an edge 3e-5 off a plane two faces share, under a 3e-5 tolerance, parts nothing).
/// So each edge curve is dropped onto the face's own plane along its normal, and the gap read
/// there, on the trace the other plane leaves in it ([`PlaneLevel`]); the exact edge is
/// within `τ_e` of that point in the plane, where the gap changes by at most `τ_e sin φ` (φ
/// between the normals), which the edge's band adds. Each edge's gap is enclosed
/// ([`edge_parts`]). A gap proved past the band shows the planes part there (two walls through
/// a common edge at 3.3e-7 rad are 2.8e-5 apart 85 mm from it); faces not proved apart (a
/// coincident strip, two planes crossing at an angle within the tolerance of each other across
/// the strip, an edge whose gap is not enclosed) are left to the sector.
fn planes_part(
    k: &Kernel,
    brep: &Brep,
    face: FaceId,
    other_plane: &crate::surface::plane::Plane,
    other: &Brep,
    other_face: FaceId,
    face_plane: &crate::surface::plane::Plane,
) -> Result<bool> {
    let zone = zone_tol3d(k, fp2::tolerance(brep, face)?);
    let other_zone = zone_tol3d(k, fp2::tolerance(other, other_face)?);
    let coincidence = coincidence_tol_3d(k, zone, other_zone);
    // planes whose gap cannot change by the coincidence tolerance over the two faces stand at
    // an offset, not at an angle: their common edge was placed on both at the intersection
    // tolerance (`edge_solutions`), so they part only past it
    let region = calculate_bounding_box(k, brep, face, false)?
        .union(&calculate_bounding_box(k, other, other_face, false)?);
    let size = region.size();
    let diagonal = (size.x * size.x + size.y * size.y + size.z * size.z).sqrt();
    let offset = PlaneLevel::new(face_plane, other_plane)
        .is_some_and(|level| level.sin_phi * diagonal <= coincidence);
    let band = if offset {
        xsect_tol_3d_from_zones(k, zone, other_zone)
    } else {
        coincidence
    };
    Ok(plane_gap(k, brep, face, face_plane, other_plane, band)?
        || plane_gap(k, other, other_face, other_plane, face_plane, band)?)
}

/// Whether an edge of `face` (on `own`) is proved to leave the band about `plane`, read on
/// `own` (see [`planes_part`]): `faces_band` and `τ_e sin φ` for the edge's tolerance.
fn plane_gap(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    own: &crate::surface::plane::Plane,
    plane: &crate::surface::plane::Plane,
    faces_band: f64,
) -> Result<bool> {
    let Some(level) = PlaneLevel::new(own, plane) else {
        return Ok(false);
    };
    for e in topology_traverser::face_edges(b, face)? {
        let rec = b.edge(e)?;
        let Some(curve) = rec.curve.as_ref() else {
            continue;
        };
        let band = faces_band + zone_tol3d(k, edge::tolerance(b, e)?) * level.sin_phi;
        if edge_parts(curve, &rec.interval, &level, band)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The gap to a plane `B` of the point `x` dropped onto a plane `A` along `A`'s normal, as the
/// affine function `a . x - c`: with unit normals `n_A`, `n_B` and origins `o_A`, `o_B`,
/// `a = n_B - (n_A . n_B) n_A` and `c = n_B . o_B - (n_A . n_B) (n_A . o_A)`. `|a|` is the
/// sine of the angle between the planes; parallel planes give `a = 0` and the constant gap
/// between them. The coefficients carry bounds on their rounding (Higham's `gamma_k`, as in
/// [`crate::geom::certified`]): each normal unitised within `gamma_6` per component, their
/// products and sums each rounding once more, bounded together by `gamma_40` of the sizes.
#[derive(Debug, Clone, Copy)]
struct PlaneLevel {
    /// `a`, as computed.
    a: [f64; 3],
    /// A bound on the rounding of each component of `a`.
    a_err: f64,
    /// `c`, as computed.
    c: f64,
    /// A bound on the rounding of `c`.
    c_err: f64,
    /// An upper bound of `|a|`: the sine of the angle between the planes.
    sin_phi: f64,
}

impl PlaneLevel {
    /// `None` for a plane whose normal or origin is not finite, or whose normal is not proved
    /// non-zero.
    fn new(
        own: &crate::surface::plane::Plane,
        other: &crate::surface::plane::Plane,
    ) -> Option<Self> {
        let unit = |p: &crate::surface::plane::Plane| {
            let pos = p.position();
            let (o, z) = (pos.origin(), pos.z_axis());
            let len = (z.x * z.x + z.y * z.y + z.z * z.z).sqrt();
            let ok = above(len, 0.0) && len.is_finite();
            ok.then_some(([z.x / len, z.y / len, z.z / len], [o.x, o.y, o.z]))
        };
        let ((na, oa), (nb, ob)) = (unit(own)?, unit(other)?);
        let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
        let s = dot(na, nb);
        let a = [nb[0] - s * na[0], nb[1] - s * na[1], nb[2] - s * na[2]];
        let c = dot(nb, ob) - s * dot(na, oa);
        let norm1 = |v: [f64; 3]| v[0].abs() + v[1].abs() + v[2].abs();
        let a_err = gamma(40);
        let c_err = gamma(40) * 2.0 * (norm1(oa) + norm1(ob));
        let sin_phi = dot(a, a).sqrt() * (1.0 + gamma(4)) + 2.0 * a_err;
        let finite = a.iter().all(|v| v.is_finite()) && c.is_finite() && c_err.is_finite();
        finite.then_some(Self {
            a,
            a_err,
            c,
            c_err,
            sin_phi,
        })
    }

    /// The signed distance from `plane` itself, along its normal: `a` the unit normal and
    /// `c = a . o`. `None` as for [`Self::new`].
    fn of_plane(plane: &crate::surface::plane::Plane) -> Option<Self> {
        let pos = plane.position();
        let (o, z) = (pos.origin(), pos.z_axis());
        let len = (z.x * z.x + z.y * z.y + z.z * z.z).sqrt();
        if !(above(len, 0.0) && len.is_finite()) {
            return None;
        }
        let a = [z.x / len, z.y / len, z.z / len];
        let c = a[0] * o.x + a[1] * o.y + a[2] * o.z;
        // the unit normal within `gamma_6` per component, the product and the sum once more each
        let c_err = gamma(40) * (o.x.abs() + o.y.abs() + o.z.abs());
        (c.is_finite() && c_err.is_finite()).then_some(Self {
            a,
            a_err: gamma(40),
            c,
            c_err,
            sin_phi: 1.0 + gamma(40),
        })
    }

    /// `a . x - c w` for the homogeneous point `(x, w)` (`x` the weighted coordinates), and a
    /// bound on its rounding with the coordinates and the weight within `err` each.
    fn homogeneous(&self, x: [f64; 3], w: f64, err: f64) -> (f64, f64) {
        let [a0, a1, a2] = self.a;
        let terms = [a0 * x[0], a1 * x[1], a2 * x[2], -(self.c * w)];
        let value = terms[0] + terms[1] + terms[2] + terms[3];
        // four products and three sums; the coefficients' and the coordinates' errors
        let size = terms[0].abs() + terms[1].abs() + terms[2].abs() + terms[3].abs();
        let a1n = a0.abs() + a1.abs() + a2.abs() + 3.0 * self.a_err;
        let bound = gamma(4) * size
            + self.a_err * (x[0].abs() + x[1].abs() + x[2].abs())
            + self.c_err * w.abs()
            + (a1n + self.c.abs() + self.c_err) * err;
        (value, bound)
    }

    /// A lower bound of the gap of the point whose homogeneous gap is `num` (within `num_err`)
    /// and weight `den` (within `den_err`); 0 where nothing positive is proved.
    fn lower(num: f64, num_err: f64, den: f64, den_err: f64) -> f64 {
        let top = num.abs() - num_err;
        let bottom = den + den_err;
        if !(above(top, 0.0) && above(den - den_err, 0.0) && bottom.is_finite()) {
            return 0.0;
        }
        // the difference, the sum and the quotient each round once
        top * (1.0 - gamma(3)) / bottom
    }

    /// An upper bound of the same gap (see [`Self::lower`]); infinite where the weight is not
    /// proved positive.
    fn upper(num: f64, num_err: f64, den: f64, den_err: f64) -> f64 {
        if !above(den - den_err, 0.0) {
            return f64::INFINITY;
        }
        (num.abs() + num_err) * (1.0 + gamma(3)) / (den - den_err)
    }
}

/// Whether the edge on `curve` over `ivl` is proved to leave the band `band` of the gap
/// `level`: a point of the curve within the interval whose certified gap exceeds the band
/// (rounded up for the sum that made it). A decision on enclosures, never on
/// samples. A line's gap is affine in its parameter, so its ends decide. A curve held as a
/// B-spline (a B-spline, an ellipse or circle, a hyperbola, a parabola: their points are the
/// B-spline's) is cut to the interval and into its Bézier pieces, on which the gap is the
/// rational Bernstein function `Σ D_i B_i / Σ W_i B_i` (`D_i` the gap of the homogeneous
/// control point, `W_i` its weight). A piece's ends are points of the edge, and with positive
/// weights every value lies in the hull of the `D_i / W_i` (Piegl and Tiller, *The NURBS
/// Book*, 2nd ed., §4.4); a piece whose hull stays within the band holds no proof and is
/// dropped, the others are halved by de Casteljau (Farouki and Rajan 1987) until an end
/// proves the gap: at most [`PLANE_GAP_DEPTH`] times each and [`PLANE_GAP_HALVINGS`] times in
/// all, then not proved. `false` (not proved) for other curves, an interval outside the
/// curve's, or weights not all positive.
///
/// # Errors
///
/// Unported or cancelled calls of the B-spline's cutting.
fn edge_parts(curve: &Curve, ivl: &Extent1d, level: &PlaneLevel, band: f64) -> Result<bool> {
    // the band as summed may round below the exact sum of its terms
    let band = band * (1.0 + gamma(2));
    if !band.is_finite() {
        return Ok(false);
    }
    if let CurveKind::Line(line) = curve.kind() {
        return Ok(line_parts(line, ivl, level, band));
    }
    let Some(mut stack) = gap_pieces(curve, ivl, level)? else {
        return Ok(false);
    };
    stack.reverse();
    let mut halvings = 0;
    while let Some(piece) = stack.pop() {
        if piece.end_beyond(band) {
            return Ok(true);
        }
        if piece.hull_within(band) || piece.depth >= PLANE_GAP_DEPTH {
            continue;
        }
        if halvings >= PLANE_GAP_HALVINGS {
            break;
        }
        halvings += 1;
        let (left, right) = piece.halves();
        stack.push(right);
        stack.push(left);
    }
    Ok(false)
}

/// The gap `level` of the curve over `ivl` in its Bézier pieces, in parameter order (see
/// [`edge_parts`]). `None` for a curve not held as a B-spline, an interval outside the curve's,
/// or weights not all positive.
///
/// # Errors
///
/// Unported or cancelled calls of the B-spline's cutting.
fn gap_pieces(curve: &Curve, ivl: &Extent1d, level: &PlaneLevel) -> Result<Option<Vec<GapPiece>>> {
    let base = match curve.kind() {
        CurveKind::BSpline(c) => c,
        CurveKind::Ellipse(c) => c.base(),
        CurveKind::Hyperbola(c) => c.base(),
        CurveKind::Parabola(c) => c.base(),
        _ => return Ok(None),
    };
    let Some(nurb) = base.nurb.as_ref() else {
        return Ok(None);
    };
    let (u0, um) = nurb.param_bounds();
    let (t0, t1) = (ivl.min(), ivl.max());
    if !(u0 <= t0 && t0 < t1 && t1 <= um) {
        return Ok(None);
    }
    let mut most = 0.0_f64;
    let mut w_min = f64::INFINITY;
    for cp in nurb.cpts() {
        if cp.z == NOZ {
            return Ok(None);
        }
        let w = if cp.w == NOW { 1.0 } else { cp.w };
        most = most
            .max(cp.x.abs())
            .max(cp.y.abs())
            .max(cp.z.abs())
            .max(w.abs());
        w_min = w_min.min(w);
    }
    if !(most.is_finite() && above(w_min, 0.0)) {
        return Ok(None);
    }
    let cut;
    let held = if t0 == u0 && t1 == um {
        nurb
    } else {
        let Some(c) = ignored(nurb.extract_seg(t0, t1))? else {
            return Ok(None);
        };
        cut = c;
        &cut
    };
    let Some(beziers) = ignored(held.decompose_bez())? else {
        return Ok(None);
    };
    // the knot insertions that cut the interval out and the pieces apart: each is a convex
    // combination (three roundings in its ratio, two in its sum), at most 3 (p + 1) deep,
    // of homogeneous coordinates no larger than the curve's
    let err = gamma(5 * (3 * held.degree() + 5)) * most;
    let mut pieces = Vec::new();
    for bez in &beziers {
        let (mut d, mut w, mut d_err) = (Vec::new(), Vec::new(), 0.0_f64);
        for cp in bez.cpts() {
            let wi = if cp.w == NOW { 1.0 } else { cp.w };
            let (v, e) = level.homogeneous([cp.x, cp.y, cp.z], wi, err);
            d.push(v);
            w.push(wi);
            d_err = d_err.max(e);
        }
        pieces.push(GapPiece {
            d,
            w,
            d_err,
            w_err: err,
            depth: 0,
        });
    }
    Ok(Some(pieces))
}

/// Whether an end of the line edge over `ivl` lies past `band` from the plane `level`: the gap
/// is affine along the line, so its ends hold its largest value. The ends are evaluated as the
/// line evaluates (`P + s scale V`, `s` the STEP parameter of the NURB parameter), so their
/// rounding is bounded by `gamma_16` of the point's and the vector's sizes over the
/// parameters met (the conversion's five roundings, the evaluation's three).
fn line_parts(
    line: &crate::curve::line::Line,
    ivl: &Extent1d,
    level: &PlaneLevel,
    band: f64,
) -> bool {
    let (t0, t1) = (ivl.min(), ivl.max());
    let canon = line.canonical();
    let domain = if line.is_bounded() {
        let nat = line.natural_interval();
        if !(nat.min() <= t0 && t1 <= nat.max()) {
            return false;
        }
        canon.domain.min().abs() + canon.domain.max().abs()
    } else {
        0.0
    };
    let reach = domain + t0.abs() + t1.abs();
    let (p, v) = (canon.point, canon.vector);
    let size = p.x.abs().max(p.y.abs()).max(p.z.abs());
    let step = v.x.abs().max(v.y.abs()).max(v.z.abs());
    let p_err = gamma(16) * (size + 2.0 * reach * step);
    if !p_err.is_finite() {
        return false;
    }
    [t0, t1].into_iter().any(|t| {
        let x = line.evaluate_point(t);
        let (num, num_err) = level.homogeneous([x.x, x.y, x.z], 1.0, p_err);
        above(PlaneLevel::lower(num, num_err, 1.0, 0.0), band)
    })
}

/// A Bézier piece of an edge's gap to a plane ([`edge_parts`]): the gaps `d` of its
/// homogeneous control points and their weights `w`, each within its bound, and how often it
/// was halved.
#[derive(Debug, Clone)]
struct GapPiece {
    d: Vec<f64>,
    w: Vec<f64>,
    d_err: f64,
    w_err: f64,
    depth: usize,
}

impl GapPiece {
    /// Whether an end of the piece, a point of the edge, is proved past `band`.
    fn end_beyond(&self, band: f64) -> bool {
        [
            (self.d.first(), self.w.first()),
            (self.d.last(), self.w.last()),
        ]
        .into_iter()
        .any(|end| match end {
            (Some(&d), Some(&w)) => above(PlaneLevel::lower(d, self.d_err, w, self.w_err), band),
            _ => false,
        })
    }

    /// Whether every point of the piece is proved within `band` (the hull of its gaps).
    fn hull_within(&self, band: f64) -> bool {
        self.d
            .iter()
            .zip(&self.w)
            .all(|(&d, &w)| PlaneLevel::upper(d, self.d_err, w, self.w_err) <= band)
    }

    /// Whether the piece lies on the plane to rounding: no control point's gap is proved
    /// past [`EFF_ZERO`]. Each is read with its own weight, so weights scaled alike, which
    /// keep the curve, keep the answer.
    fn on_plane(&self) -> bool {
        self.d
            .iter()
            .zip(&self.w)
            .all(|(&d, &w)| !above(PlaneLevel::lower(d, self.d_err, w, self.w_err), EFF_ZERO))
    }

    /// The piece run the other way.
    fn reversed(mut self) -> Self {
        self.d.reverse();
        self.w.reverse();
        self
    }

    /// The side (`true` where the gap is positive) an end of the piece is proved past `band`
    /// on, when the whole piece is proved not to reach past the band on the other side.
    fn side_beyond(&self, band: f64) -> Option<bool> {
        let positive = [
            (self.d.first(), self.w.first()),
            (self.d.last(), self.w.last()),
        ]
        .into_iter()
        .find_map(|end| match end {
            (Some(&d), Some(&w))
                if above(PlaneLevel::lower(d, self.d_err, w, self.w_err), band) =>
            {
                Some(d > 0.0)
            }
            _ => None,
        })?;
        self.d
            .iter()
            .zip(&self.w)
            .all(|(&d, &w)| {
                (d > 0.0) == positive || PlaneLevel::upper(d, self.d_err, w, self.w_err) <= band
            })
            .then_some(positive)
    }

    /// Its two halves at the middle of its parameter (de Casteljau): each of the degree's
    /// levels averages once, which adds `gamma` of the degree plus one of the largest value.
    fn halves(&self) -> (Self, Self) {
        let largest = |v: &[f64], e: f64| v.iter().fold(0.0_f64, |m, x| m.max(x.abs())) + e;
        let grow = gamma(self.d.len() + 1);
        let d_err = self.d_err + grow * largest(&self.d, self.d_err);
        let w_err = self.w_err + grow * largest(&self.w, self.w_err);
        let (dl, dr) = de_casteljau_halves(&self.d);
        let (wl, wr) = de_casteljau_halves(&self.w);
        let half = |d, w| Self {
            d,
            w,
            d_err,
            w_err,
            depth: self.depth + 1,
        };
        (half(dl, wl), half(dr, wr))
    }
}

/// The Bernstein coefficients of the two halves of the polynomial with coefficients `c`.
fn de_casteljau_halves(c: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let mut work = c.to_vec();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while let (Some(&first), Some(&last)) = (work.first(), work.last()) {
        left.push(first);
        right.push(last);
        work = work
            .iter()
            .zip(work.iter().skip(1))
            .map(|(a, b)| 0.5 * (a + b))
            .collect();
    }
    right.reverse();
    (left, right)
}

const NORMAL_BOX: BoundingBoxRequest = BoundingBoxRequest {
    normal: true,
    pseudo: false,
    polar: false,
};

/// `SmFace::CalculateBoundingBox(rFaceBBox, bTight)` (`tight` defaults to `false`
/// upstream): with `tight`, `CalculateTightBoundingBox`. Otherwise, when the face's
/// surface is linear in U or V, the union of its vertex points (each expanded by the
/// vertex tolerance) and its edge curve boxes over the edge intervals (each expanded by
/// the edge tolerance), with the surface's box where the face has a crease inside that direction
/// and can bulge out of its edges (not upstream, tangency-labs/solidcraft#40382); else the
/// surface's box over the face's UV domain, expanded by the face tolerance.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without surface (upstream dereferences null)
/// or a vertex use without vertex; those of the curve and surface boxes and of the
/// face's vertex and edge lists; with `tight`, those of
/// [`crate::query::face::p3::calculate_tight_bounding_box`].
pub fn calculate_bounding_box<'a>(
    k: &Kernel,
    b: impl Into<LazyBrep<'a>>,
    f: FaceId,
    tight: bool,
) -> Result<Extent3d> {
    calculate_bounding_box_in(k, &mut b.into(), f, tight)
}

/// [`calculate_bounding_box`] on a [`LazyBrep`] the caller keeps (for the B-rep's box,
/// which runs it for every face).
///
/// # Errors
///
/// Those of [`calculate_bounding_box`].
pub fn calculate_bounding_box_in(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    tight: bool,
) -> Result<Extent3d> {
    // when asked - call expensive TightBoundingBox
    if tight {
        return tight_face_box(k, lb, f);
    }
    loose_face_box(k, lb.get(), f, EdgeBoxLookup::None)
}

/// Loose face bounding box reusing edge loose boxes already computed by
/// [`crate::query::brep::calculate_tight_bounding_box`].
pub(crate) fn calculate_bounding_box_with_edges(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edge_boxes: &std::collections::HashMap<EdgeId, Extent3d>,
) -> Result<Extent3d> {
    loose_face_box(k, b, f, EdgeBoxLookup::Map(edge_boxes))
}

/// Loose face bounding box reusing unexpanded edge boxes indexed by `EdgeId::index()`
/// (e.g., from [`crate::topology::brep_cache::BrepCache::build_trees`]).
pub(crate) fn calculate_bounding_box_with_edge_slice(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edge_boxes: &[Option<Extent3d>],
) -> Result<Extent3d> {
    loose_face_box(k, b, f, EdgeBoxLookup::Slice(edge_boxes))
}

#[derive(Clone, Copy)]
enum EdgeBoxLookup<'a> {
    None,
    Map(&'a std::collections::HashMap<EdgeId, Extent3d>),
    Slice(&'a [Option<Extent3d>]),
}

impl EdgeBoxLookup<'_> {
    fn get(self, e: EdgeId) -> Option<Extent3d> {
        match self {
            Self::None => None,
            Self::Map(map) => map.get(&e).copied(),
            Self::Slice(slice) => slice.get(e.index() as usize).copied().flatten(),
        }
    }
}

fn loose_face_box(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edge_boxes: EdgeBoxLookup<'_>,
) -> Result<Extent3d> {
    let mut face_box = Extent3d::new();

    let surface = fp2::surface(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP_FACE_BOX, "face without surface"))?;
    // (GetDegree makes a missing NURB: a lazy surface of extrusion is still linear in V)
    let u_deg = surface.degree_with_nurb(k, SurfParamType::U)?;
    let v_deg = surface.degree_with_nurb(k, SurfParamType::V)?;

    // If one of the directions of the surface is linear we can compute the bounding box
    // using the edges and vertices. Walk the upward faceuse's loopuses directly without
    // allocating intermediate vertex/edge lists (Extent3d::union is idempotent).
    if u_deg == 1 || v_deg == 1 {
        if let Some(fu) = fp2::upward_faceuse(b, f)? {
            let max_eus = b.edgeuses().len();
            let loopuses = &b.faceuse(fu)?.loopuses;

            // Vertex pass (matching `face_vertices` error order)
            for &lu in loopuses {
                match b.loopuse(lu)?.start {
                    LoopuseStart::Vertexuse(Some(vu)) => {
                        let v = b.vertexuse(vu)?.vertex.ok_or_else(|| {
                            SolidError::invalid_input(OP_FACE_BOX, "vertex use without vertex")
                        })?;
                        let mut v_box = Extent3d::from_point(vertex::point(b, v)?);
                        v_box.expand_absolute(vertex::tolerance(b, v)?);
                        face_box = face_box.union(&v_box);
                    }
                    LoopuseStart::Vertexuse(None) => {
                        return Err(SolidError::invalid_input(
                            OP_FACE_BOX,
                            "vertex loop use without vertex use",
                        ));
                    }
                    LoopuseStart::Edgeuse(Some(start)) => {
                        let mut eu = Some(start);
                        let mut steps = 0usize;
                        while let Some(cur) = eu {
                            if steps > max_eus {
                                return Err(SolidError::invalid_input(
                                    OP_FACE_BOX,
                                    "loop use CCW chain does not close",
                                ));
                            }
                            steps += 1;
                            let eu_rec = b.edgeuse(cur)?;
                            let vu = eu_rec.vertexuse.ok_or_else(|| {
                                SolidError::invalid_input(
                                    OP_FACE_BOX,
                                    "edge use without vertex use",
                                )
                            })?;
                            let v = b.vertexuse(vu)?.vertex.ok_or_else(|| {
                                SolidError::invalid_input(OP_FACE_BOX, "vertex use without vertex")
                            })?;
                            let mut v_box = Extent3d::from_point(vertex::point(b, v)?);
                            v_box.expand_absolute(vertex::tolerance(b, v)?);
                            face_box = face_box.union(&v_box);
                            eu = eu_rec.ccw;
                            if eu == Some(start) {
                                break;
                            }
                        }
                    }
                    LoopuseStart::Edgeuse(None) | LoopuseStart::Unknown => {}
                }
            }

            // Edge pass (matching `face_edges`, reusing precomputed edge boxes when available)
            for &lu in loopuses {
                if let LoopuseStart::Edgeuse(Some(start)) = b.loopuse(lu)?.start {
                    let mut eu = Some(start);
                    let mut steps = 0usize;
                    while let Some(cur) = eu {
                        if steps > max_eus {
                            return Err(SolidError::invalid_input(
                                OP_FACE_BOX,
                                "loop use CCW chain does not close",
                            ));
                        }
                        steps += 1;
                        let eu_rec = b.edgeuse(cur)?;
                        let e = eu_rec.edge.ok_or_else(|| {
                            SolidError::invalid_input(
                                OP_FACE_BOX,
                                "GetEdges: edge use without edge",
                            )
                        })?;
                        if let Some(cached) = edge_boxes.get(e) {
                            if b.edge(e)?.curve.is_some() {
                                let mut e_box = cached;
                                e_box.expand_absolute(edge::tolerance(b, e)?);
                                face_box = face_box.union(&e_box);
                            }
                        } else if let Some(curve) = edge::curve(b, e)? {
                            let mut e_box = curve
                                .calculate_bounding_box(
                                    k,
                                    &edge::interval(b, e)?,
                                    NORMAL_BOX,
                                    true,
                                )?
                                .normal
                                .ok_or_else(|| {
                                    SolidError::invalid_input(OP_FACE_BOX, "missing edge box")
                                })?;
                            e_box.expand_absolute(edge::tolerance(b, e)?);
                            face_box = face_box.union(&e_box);
                        }
                        eu = eu_rec.ccw;
                        if eu == Some(start) {
                            break;
                        }
                    }
                }
            }
        }
        // Not upstream (tangency-labs/solidcraft#40382): but where such a face has a crease
        // inside it, it can bulge out of its edges, and its surface's box is taken too. Boxed by
        // its edges alone, a boolean whose tool met only the bulge passed the face over: a cut
        // left that tool out and an interference check found nothing, without a word.
        if let Some(crease) = probe(crease_box(k, b, f))?.flatten() {
            face_box = face_box.union(&crease);
        }
    } else {
        // Get the bounding box of the surface
        face_box = surface_box(k, surface, &fp2::uv_domain(b, f)?, fp2::tolerance(b, f)?)?;
    }

    // Set output and return
    Ok(face_box)
}

/// Not upstream: for a face whose surface is linear in one direction, the box of the surface over
/// its UV domain (for a B-spline, its control net), grown by the face tolerance; `None` for any
/// other face. The control net holds every point of the surface. ([`calculate_bounding_box`] holds
/// the whole of such a face too since #40382; it boxed it by its vertices and edges alone, which a
/// surface with a crease inside that direction can bulge out of, #30729 review: a
/// quadratic-by-linear net raised at its middle control point reaches z = 1 while its edges stay at
/// z = 0.)
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without surface; those of the surface's degree, its
/// UV domain and its box.
pub fn linear_face_surface_box(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Extent3d>> {
    let surface = fp2::surface(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP_FACE_BOX, "face without surface"))?;
    let u_deg = surface.degree_with_nurb(k, SurfParamType::U)?;
    let v_deg = surface.degree_with_nurb(k, SurfParamType::V)?;
    if u_deg != 1 && v_deg != 1 {
        return Ok(None);
    }
    surface_box(k, surface, &fp2::uv_domain(b, f)?, fp2::tolerance(b, f)?).map(Some)
}

/// Not upstream (tangency-labs/solidcraft#40376, #40382): the box of the surface of a face linear in
/// one direction that its edges need not hold; `None` for every other face.
/// [`calculate_bounding_box`]'s loose box takes it in, so that it holds the whole of every face.
///
/// Such a face runs straight from edge to edge, so its edges hold it, unless the surface has a
/// crease ([`creased_inside`]) in that direction inside the face: there it can bulge. One straight
/// in either direction does not. A plane, a cone or cylinder and an extruded surface are straight
/// whatever their knots, and are answered by their kind; any other face costs its two degrees, and
/// one with a knot inside its linear direction a look at its control points.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without surface; those of the surface's degree, knots
/// and box, and of the face's UV domain.
fn crease_box(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Extent3d>> {
    let surface = fp2::surface(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP_FACE_BOX, "face without surface"))?;
    if matches!(
        surface.kind(),
        SurfaceKind::Plane(_) | SurfaceKind::Cone(_) | SurfaceKind::SurfOfExtrusion(_)
    ) {
        return Ok(None);
    }
    let domain = fp2::uv_domain(b, f)?;
    let mut creased = false;
    for (param, range) in [
        (SurfParamType::U, domain.u_interval()),
        (SurfParamType::V, domain.v_interval()),
    ] {
        if surface.degree_with_nurb(k, param)? != 1 {
            continue;
        }
        if !creased_inside(k, surface, param, &range)? {
            return Ok(None);
        }
        creased = true;
    }
    if !creased {
        return Ok(None);
    }
    surface_box(k, surface, &domain, fp2::tolerance(b, f)?).map(Some)
}

/// Whether `surface`, linear in `param`, has a crease in that direction inside `range`: a knot
/// there that cannot be taken out, the control points at it off the straight lines from the last
/// ones before `range` to the first ones past it (knots inserted in a straight stretch leave them on
/// those lines). A row that runs on straight but at another pace past the knot counts as creased
/// too: its box is only looser.
///
/// The lines run over the whole of `range`, not from knot to knot, so that what a face of many
/// creases can bulge without one being found does not add up: 1e-12 of its coordinates, 1e-7 mm at
/// 100 m from the origin, far below the tolerance the box is grown by. A rational net is held to its
/// own weights, whose common scale does not move the surface (a STEP file may give them all as
/// 1e-10), and more strictly where they differ along a row. A surface with no control net to read,
/// or whose knots do not pair with its control points, is creased at every knot.
///
/// # Errors
///
/// Those of the surface's knots and control net.
fn creased_inside(
    k: &Kernel,
    surface: &Surface,
    param: SurfParamType,
    range: &Extent1d,
) -> Result<bool> {
    let (knots, _) = surface.knots_with_nurb(k, param, None)?;
    let inside = |t: f64| range.min() < t && t < range.max();
    if !knots.iter().any(|&t| inside(t)) {
        return Ok(false);
    }
    let Some(net) = crate::blend::fillet_section::station::as_b_spline(k, surface)? else {
        return Ok(true);
    };
    let (u_count, v_count, rows) = net.control_rows()?;
    let (along, across) = if param == SurfParamType::U {
        (u_count, v_count)
    } else {
        (v_count, u_count)
    };
    if knots.len() != along {
        return Ok(true);
    }
    // one row per u
    let point = |i: usize, j: usize| {
        let (u, v) = if param == SurfParamType::U {
            (i, j)
        } else {
            (j, i)
        };
        rows.get(u)?.get(v)
    };
    // the knots that `range` lies between
    let from = knots.iter().rposition(|&t| t <= range.min()).unwrap_or(0);
    let to = knots.iter().position(|&t| range.max() <= t);
    let to = to.unwrap_or_else(|| knots.len().saturating_sub(1));
    let (Some(&before), Some(&after)) = (knots.get(from), knots.get(to)) else {
        return Ok(true);
    };
    for (i, &knot) in knots.iter().enumerate() {
        if !inside(knot) {
            continue;
        }
        let share = (knot - before) / (after - before);
        for j in 0..across {
            let (Some(p), Some(q), Some(r)) = (point(from, j), point(i, j), point(to, j)) else {
                return Ok(true);
            };
            let weight = |w: f64| if w == NOW { 1.0 } else { w.abs() };
            let (least, most) = (weight(p.w).min(weight(r.w)), weight(p.w).max(weight(r.w)));
            let straight = [
                (p.x, q.x, r.x),
                (p.y, q.y, r.y),
                (p.z, q.z, r.z),
                (p.w, q.w, r.w),
            ]
            .into_iter()
            .all(|(p, q, r)| {
                let size = (most + p.abs().max(r.abs())) * (least / most);
                (q - (p + (r - p) * share)).abs() <= EFF_ZERO * size
            });
            if !straight {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// (not upstream) The value of a step of a proof that is only ever a saving (a box that rules a
/// pair out): `Some` on success, `None` on any failure but a cancellation, which gives up the
/// proof rather than the operation ([`proved_bounding_box`], `boolean::apart`).
///
/// # Errors
/// A cancellation.
pub(crate) fn probe<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Not upstream: the largest tolerance of face `f`, its edges and its vertices.
///
/// # Errors
///
/// Those of the topology queries.
pub(crate) fn widest_tolerance(b: &Brep, f: FaceId) -> Result<f64> {
    let mut tol = fp2::tolerance(b, f)?;
    for e in topology_traverser::face_edges(b, f)? {
        tol = tol.max(edge::tolerance(b, e)?);
    }
    for v in super::p2::face_vertices(b, f, false, None)? {
        tol = tol.max(vertex::tolerance(b, v)?);
    }
    Ok(tol)
}

/// Not upstream: a box that provably holds every point of the face within its zone
/// tolerance, or `None` when none is known; for ruling out pairs of faces that cannot meet
/// (the boolean's face pairs). [`calculate_bounding_box`]'s box of a curved face is its
/// surface's whole control net whatever the face's domain, so a sliver of a whole turn of a
/// revolution is boxed as the whole ring.
///
/// The box is the certified box of the surface ([`Surface::certified_bounding_box`]) over
/// the face's UV domain R, grown by the zone tolerance of twice the largest face, edge and vertex
/// tolerance (a point within an edge's tolerance of the face is on it). R is narrowed to
/// R ∩ D, D the certified box of the face's UV trim curves
/// ([`crate::topology::face::p1::certified_uv_trim_domain`]; those missing made on the copy,
/// below), when that is proved to hold the
/// face: every loop lies in D, so whether a point is on the face cannot change across a strip
/// of R outside D (no loop crosses it), and each such strip whose centre classifies outside
/// the face ([`super::p2::point_classify_prepared`]: `Unknown`) lies outside it. A face whose
/// trims leave its UV domain or the surface's natural domain (a periodic trim past the seam),
/// or whose strip classifies any other way, keeps R. A face's missing UV trims are made on
/// `scratch`, a copy standing for `b` with its own trimmed-surface caches
/// ([`Brep::clone_for_trial`]), made at its first need; the caller keeps one `scratch` per
/// B-rep, and passes each face of that B-rep with it. Nothing is written on `b`, but the
/// surface's NURB is made where it is missing (as every evaluation of it makes it).
///
/// # Errors
///
/// Cancellation only: any other failure gives `None` or keeps R.
pub fn proved_bounding_box(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    scratch: &mut Option<Brep>,
) -> Result<Option<Extent3d>> {
    // a box is only ever a saving: every failure but a cancellation gives none
    let Some(Some(surface)) = probe(fp2::surface(b, f))? else {
        return Ok(None);
    };
    let Some((domain, zone)) = proved_domain(k, b, f, scratch)? else {
        return Ok(None);
    };
    let Some(Some(mut bx)) = probe(surface.certified_bounding_box(k, &domain))? else {
        return Ok(None);
    };
    bx.expand_absolute(zone);
    Ok(Some(bx))
}

/// The part of its surface's UV domain that holds curved face `f` of `b`, and how far from the
/// surface over it a point within the face's tolerances can lie: R narrowed, and the zone
/// tolerance, both as [`proved_bounding_box`] states them. `None` for a face on a plane, and when
/// neither is known.
///
/// # Errors
///
/// Cancellation only.
pub(super) fn proved_domain(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    scratch: &mut Option<Brep>,
) -> Result<Option<(crate::geom::extent2d::Extent2d, f64)>> {
    let Some(Some(surface)) = probe(fp2::surface(b, f))? else {
        return Ok(None);
    };
    if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        // a plane has no certified box here; its loose box is its edges' already
        return Ok(None);
    }
    let Some(stored) = probe(fp2::uv_domain(b, f))? else {
        return Ok(None);
    };
    // the face's trims as they are, or, where an edge use lacks one, on `scratch`, a copy
    // standing for `b` (same ids) on which the missing ones are made as a classification
    // makes them (`GetOrCreateUVTrimCurve`): `b` is never written
    let complete = probe(crate::topology::trimming_tools::face_uv_curves_present(
        b, f,
    ))? == Some(true);
    let trims_on: &Brep = if complete {
        b
    } else {
        if scratch.is_none() {
            // its own trimmed-surface caches, so nothing built on it reaches `b`'s faces
            *scratch = probe(b.clone_for_trial())?;
        }
        match scratch.as_mut() {
            Some(copy) => {
                make_missing_uv_trims(k, copy, f)?;
                copy
            }
            None => b,
        }
    };
    let mut domain = stored;
    if let (Some(Some(trims)), Some(natural)) = (
        probe(crate::topology::face::p1::certified_uv_trim_domain(
            k, trims_on, f,
        ))?,
        probe(surface.natural_uv_domain_with_nurb(k))?,
    ) {
        // a margin far below any face's size, so a strip a rounding wide is no strip
        let margin = 1e-9 * natural.max_dimension().max(1.0);
        let mut grown = trims;
        grown.expand_absolute(margin);
        if trims.is_contained_by(&natural, margin) && trims.is_contained_by(&stored, margin) {
            if let Ok(narrowed) = grown.intersect(&stored) {
                if trim_strips_outside(k, trims_on, f, &stored, &narrowed)? {
                    domain = narrowed;
                }
            }
        }
    }
    // the largest tolerance of the face, its edges and vertices, on `b` and where the trims
    // were read (a trim made there can have raised its edge's tolerance to cover it)
    let mut tol: f64 = 0.0;
    for on in [b, trims_on] {
        let Some(t) = probe(widest_tolerance(on, f))? else {
            return Ok(None);
        };
        tol = tol.max(t);
    }
    // twice it: the trims the intersections make on `b` later, which may differ from those
    // made on the copy by up to their own raise of that tolerance, are covered too
    Ok(Some((domain, zone_tol3d(k, 2.0 * tol))))
}

/// A box that holds every point of face `f` of `b` within the tolerances of the face, its edges
/// and its vertices, or `None` when none is proved. A face on a plane: its vertices and the
/// certified boxes ([`Curve::certified_bounding_box`]) of its edges' curves over their
/// intervals, grown by the zone tolerance of twice the largest of those tolerances (a region of
/// a plane lies in the hull of its boundary); any other face: [`proved_bounding_box`]'s.
/// `scratch` is that function's copy of `b`; where a face's UV trims are missing they are made
/// on it, and the tolerances they can raise there are covered too.
///
/// # Errors
///
/// A cancellation. Any other failure gives `None`.
pub fn proved_face_box(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    scratch: &mut Option<Brep>,
) -> Result<Option<Extent3d>> {
    let Some(Some(surface)) = probe(fp2::surface(b, f))? else {
        return Ok(None);
    };
    if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
        // the net's box, grown by how far the definition it approximates may lie from it
        let bound = surface.procedural_definition().map_or(0.0, |d| d.bound());
        if !(bound.is_finite() && bound >= 0.0) {
            return Ok(None);
        }
        return Ok(proved_bounding_box(k, b, f, scratch)?.map(|mut x| {
            x.expand_absolute(bound);
            x
        }));
    }
    let Some(boundary) = plane_face_boundary(k, b, f, scratch)? else {
        return Ok(None);
    };
    let mut held = Extent3d::new();
    for &p in &boundary.vertices {
        held.add_point(p);
    }
    for &(e, interval) in &boundary.edges {
        let Some(Some(curve)) = probe(edge::curve(b, e))? else {
            return Ok(None);
        };
        let Some(Some(x)) = probe(curve.certified_bounding_box(k, &interval))? else {
            return Ok(None);
        };
        held = held.union(&x);
    }
    // a face with no vertex and no edge leaves the box as it began, inside out: no proof
    if held.has_negative_volume() {
        return Ok(None);
    }
    held.expand_absolute(boundary.zone);
    Ok(Some(held))
}

/// What a face on a plane lies in the hull of ([`plane_face_boundary`]).
pub(super) struct PlaneFaceBoundary {
    /// Its vertices' points.
    pub(super) vertices: Vec<Point3>,
    /// Its edges, each with its interval, which lies in its curve's natural one.
    pub(super) edges: Vec<(EdgeId, Extent1d)>,
    /// How far from that hull a point within the face's tolerances can lie: the zone tolerance
    /// of twice the largest tolerance of the face, its edges and its vertices.
    pub(super) zone: f64,
}

/// The boundary of face `f` of `b`, which lies on a plane, as [`proved_face_box`] reads it (and
/// `scratch` as it does). `None` when a step fails, or an edge has no curve or runs past it.
///
/// # Errors
///
/// A cancellation.
pub(super) fn plane_face_boundary(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    scratch: &mut Option<Brep>,
) -> Result<Option<PlaneFaceBoundary>> {
    // the face's trims as they are, or, where an edge use lacks one, on `scratch` (a copy
    // standing for `b`): a classification makes the missing ones, and a trim can raise its
    // edge's tolerance, which the box must cover
    let complete = probe(crate::topology::trimming_tools::face_uv_curves_present(
        b, f,
    ))? == Some(true);
    let trims_on: &Brep = if complete {
        b
    } else {
        if scratch.is_none() {
            *scratch = probe(b.clone_for_trial())?;
        }
        match scratch.as_mut() {
            Some(copy) => {
                make_missing_uv_trims(k, copy, f)?;
                copy
            }
            None => return Ok(None),
        }
    };
    let Some(mut tol) = probe(fp2::tolerance(b, f))? else {
        return Ok(None);
    };
    let mut points = Vec::new();
    let Some(vertices) = probe(crate::query::face::p2::face_vertices(b, f, false, None))? else {
        return Ok(None);
    };
    for v in vertices {
        let Some(p) = probe(vertex::point(b, v))? else {
            return Ok(None);
        };
        points.push(p);
        for on in [b, trims_on] {
            let Some(t) = probe(vertex::tolerance(on, v))? else {
                return Ok(None);
            };
            tol = tol.max(t);
        }
    }
    let Some(edges) = probe(topology_traverser::face_edges(b, f))? else {
        return Ok(None);
    };
    let mut spans = Vec::new();
    for e in edges {
        let (Some(Some(curve)), Some(interval)) =
            (probe(edge::curve(b, e))?, probe(edge::interval(b, e))?)
        else {
            return Ok(None);
        };
        // (a box of an interval past the curve's own is of the clamped interval)
        if !interval.is_contained_by(&curve.natural_interval(), 0.0) {
            return Ok(None);
        }
        spans.push((e, interval));
        for on in [b, trims_on] {
            let Some(t) = probe(edge::tolerance(on, e))? else {
                return Ok(None);
            };
            tol = tol.max(t);
        }
    }
    Ok(Some(PlaneFaceBoundary {
        vertices: points,
        edges: spans,
        zone: zone_tol3d(k, 2.0 * tol),
    }))
}

/// Not upstream: a box of face `f`'s UV parameters that provably holds the face, or `None`
/// when none is proved; for bounds over the face read from its surface's parameters
/// ([`crate::query::face_normal_angle`]). It is D, the certified box of the face's UV trim
/// curves ([`crate::topology::face::p1::certified_uv_trim_domain`]; those missing made on
/// `scratch` as for [`proved_bounding_box`]), grown by a margin far below any face's size and
/// cut to the surface's natural domain N, when D lies in N (to the margin) and every strip of N
/// outside it classifies outside the face at its centre: every loop lies in D, so no loop
/// crosses such a strip and its centre decides it. Neither the face's stored UV domain nor
/// `CalculateUVDomainFromUVTrimCurves` is read: neither is certified. `None` for a face without
/// a surface or a loop, a trim without a certified box, a trim that leaves N (a periodic trim
/// past the seam), a strip that classifies any other way, or a step that fails. Nothing is
/// written on `b`, but the surface's NURB is made where it is missing.
///
/// # Errors
///
/// Cancellation only.
pub(crate) fn proved_uv_box(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    scratch: &mut Option<Brep>,
) -> Result<Option<crate::geom::extent2d::Extent2d>> {
    let Some(Some(surface)) = probe(fp2::surface(b, f))? else {
        return Ok(None);
    };
    // the face's trims as they are, or those missing made on `scratch` (as above)
    let complete = probe(crate::topology::trimming_tools::face_uv_curves_present(
        b, f,
    ))? == Some(true);
    let trims_on: &Brep = if complete {
        b
    } else {
        if scratch.is_none() {
            *scratch = probe(b.clone_for_trial())?;
        }
        match scratch.as_mut() {
            Some(copy) => {
                make_missing_uv_trims(k, copy, f)?;
                copy
            }
            None => return Ok(None),
        }
    };
    let (Some(Some(trims)), Some(natural)) = (
        probe(crate::topology::face::p1::certified_uv_trim_domain(
            k, trims_on, f,
        ))?,
        probe(surface.natural_uv_domain_with_nurb(k))?,
    ) else {
        return Ok(None);
    };
    let margin = 1e-9 * natural.max_dimension().max(1.0);
    if !trims.is_contained_by(&natural, margin) {
        return Ok(None);
    }
    let mut grown = trims;
    grown.expand_absolute(margin);
    let Ok(inner) = grown.intersect(&natural) else {
        return Ok(None);
    };
    Ok(trim_strips_outside(k, trims_on, f, &natural, &inner)?.then_some(inner))
}

/// The UV trim curve of every edge use of face `f` of `b` that has none (nor its mate), made
/// by `GetOrCreateUVTrimCurve` as a classification against the face makes it (`uv_space_ok`;
/// it may raise the edge's tolerance to cover the trim). A trim that cannot be made is left
/// unmade: only a cancellation fails.
fn make_missing_uv_trims(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<()> {
    fn only_cancelled<T>(r: Result<T>) -> Result<Option<T>> {
        match r {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.is_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    }
    let Some(loopuses) = only_cancelled(crate::topology::face::p4::upward_loopuses(
        b, f, false, None,
    ))?
    else {
        return Ok(());
    };
    for lu in loopuses {
        let Some(edgeuses) = only_cancelled(eu1::loopuse_edgeuses(b, lu))? else {
            continue;
        };
        for eu in edgeuses {
            let missing =
                only_cancelled(eu1::uv_trim_curve(b, eu))?.is_some_and(|(c, _)| c.is_none());
            if missing {
                only_cancelled(crate::topology::edgeuse::p3::get_or_create_uv_trim_curve(
                    k, b, eu, false, false, true,
                ))?;
            }
        }
    }
    Ok(())
}

/// Whether every strip of `stored` outside `inner` (left, right, below and above it, each a
/// rectangle no loop of face `f` crosses when every loop lies in `inner`) classifies outside
/// the face at its centre; `true` when there is no strip.
fn trim_strips_outside(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    stored: &crate::geom::extent2d::Extent2d,
    inner: &crate::geom::extent2d::Extent2d,
) -> Result<bool> {
    let (s0, s1, i0, i1) = (stored.min(), stored.max(), inner.min(), inner.max());
    let mid_v = 0.5 * (s0.y + s1.y);
    let mut centres = Vec::new();
    if i0.x > s0.x {
        centres.push(Point2::new(0.5 * (s0.x + i0.x), mid_v));
    }
    if i1.x < s1.x {
        centres.push(Point2::new(0.5 * (i1.x + s1.x), mid_v));
    }
    // below and above, across the inner box's width (the side strips cover the rest)
    let mid_u = 0.5 * (i0.x + i1.x);
    if i0.y > s0.y {
        centres.push(Point2::new(mid_u, 0.5 * (s0.y + i0.y)));
    }
    if i1.y < s1.y {
        centres.push(Point2::new(mid_u, 0.5 * (i1.y + s1.y)));
    }
    for uv in centres {
        let mut pc = PointClassification::new(0.0);
        let r = super::p2::point_classify_prepared(
            k,
            b,
            f,
            uv,
            &mut pc,
            super::p2::PointClassifyOptions::default(),
        );
        match r {
            Ok(()) if pc.point_class() == PointClassType::Unknown => {}
            Err(e) if e.is_cancelled() => return Err(e),
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// `pSurface->CalculateBoundingBox(GetUVDomain(), &box)` of a face's surface (expanded by
/// the zone tolerance, the default): the B-spline override (also that of planes, cones,
/// spheres, tori and surfaces of revolution) expands its normal box by the face tolerance as its last
/// step; the other kinds dispatch as is.
fn surface_box(
    k: &Kernel,
    surface: &Surface,
    uv_domain: &crate::geom::extent2d::Extent2d,
    face_tolerance: f64,
) -> Result<Extent3d> {
    let missing = || SolidError::invalid_input(OP_FACE_BOX, "missing surface box");
    match surface.kind() {
        SurfaceKind::BSpline(_)
        | SurfaceKind::Plane(_)
        | SurfaceKind::SurfOfRevolution(_)
        | SurfaceKind::SurfOfExtrusion(_)
        | SurfaceKind::Cone(_)
        | SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_) => {
            let mut normal = surface
                .calculate_bounding_box(k, uv_domain, [true, false, false], false)?
                .normal_box
                .ok_or_else(missing)?;
            normal.expand_absolute(face_tolerance);
            Ok(normal)
        }
        _ => surface
            .calculate_bounding_box(k, uv_domain, [true, false, false], true)?
            .normal_box
            .ok_or_else(missing),
    }
}

/// `SmShell::CalculateBoundingBox(rBBox, bTight)` (`tight` defaults to `false`): `output`
/// is initialised, then holds a vertex shell's vertex point, the union of a wire
/// shell's edge boxes ([`crate::query::edge::calculate_bounding_box`] over
/// [`shell::wire_edges`]) or the union of a face shell's face boxes
/// ([`calculate_bounding_box`] of each face use's face, in face-use list order); it
/// stays empty for any other shell type.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a vertex shell without vertex or a face use without
/// face (upstream dereferences null); those of the child boxes and lists. `output` then
/// holds the union of the children before the failing one.
pub fn calculate_shell_bounding_box_into(
    k: &mut Kernel,
    b: &Brep,
    id: ShellId,
    tight: bool,
    output: &mut Extent3d,
) -> Result<()> {
    output.init();

    let s = b.shell(id)?;
    match s.shell_type {
        ShellType::Vertex => {
            let v = s.vertex(b)?.ok_or_else(|| {
                SolidError::invalid_input(OP_SHELL_BOX, "vertex shell without vertex")
            })?;
            output.add_point(vertex::point(b, v)?);
        }
        ShellType::Wire => {
            for e in shell::wire_edges(k, b, id)? {
                let this_box =
                    crate::query::edge::calculate_bounding_box(k, b, e, NORMAL_BOX, tight)?
                        .normal
                        .ok_or_else(|| {
                            SolidError::invalid_input(OP_SHELL_BOX, "missing edge box")
                        })?;
                *output = output.union(&this_box);
            }
        }
        ShellType::Faceuse => {
            for fu in s.get_faceuses()? {
                let f = b.faceuse(fu)?.face.ok_or_else(|| {
                    SolidError::invalid_input(OP_SHELL_BOX, "face use without face")
                })?;
                let this_box = calculate_bounding_box(k, b, f, tight)?;
                *output = output.union(&this_box);
            }
        }
        ShellType::Unknown | ShellType::Other(_) => {}
    }

    Ok(())
}

/// [`calculate_shell_bounding_box_into`], returning the box.
///
/// # Errors
///
/// Those of [`calculate_shell_bounding_box_into`].
pub fn calculate_shell_bounding_box(
    k: &mut Kernel,
    b: &Brep,
    id: ShellId,
    tight: bool,
) -> Result<Extent3d> {
    let mut output = Extent3d::new();
    calculate_shell_bounding_box_into(k, b, id, tight, &mut output)?;
    Ok(output)
}

/// `SmRegion::CalculateBoundingBox(rBBox, bTight)` (`tight` defaults to `false`): `output`
/// is initialised, then holds the union of the region's shell boxes
/// ([`calculate_shell_bounding_box_into`]) in shell list order.
///
/// # Errors
///
/// `SM_ERR`
/// ([`QueryFailure::RegionWithoutShells`]) for a region without shells; those of the shell
/// boxes. `output` then holds the union of the shells before the failing one.
pub fn calculate_region_bounding_box_into(
    k: &mut Kernel,
    b: &Brep,
    id: RegionId,
    tight: bool,
    output: &mut Extent3d,
) -> Result<()> {
    output.init();

    let shells = b.region(id)?.get_shells(None, |_, _| Ok(false))?;
    if shells.is_empty() {
        return Err(SolidError::query(
            OP_REGION_BOX,
            QueryFailure::RegionWithoutShells,
        ));
    }
    let mut this_box = Extent3d::new();
    for s in shells {
        calculate_shell_bounding_box_into(k, b, s, tight, &mut this_box)?;
        *output = output.union(&this_box);
    }

    Ok(())
}

/// [`calculate_region_bounding_box_into`], returning the box.
///
/// # Errors
///
/// Those of [`calculate_region_bounding_box_into`].
pub fn calculate_region_bounding_box(
    k: &mut Kernel,
    b: &Brep,
    id: RegionId,
    tight: bool,
) -> Result<Extent3d> {
    let mut output = Extent3d::new();
    calculate_region_bounding_box_into(k, b, id, tight, &mut output)?;
    Ok(output)
}

// ---- SmFace::Point3DClassify ---------------------------------------------------------------

/// The optional arguments of [`point_3d_classify`]; [`Default`] gives upstream's
/// defaults (`pOptGuessUV = NULL`, `bTgtLoopsOnly = FALSE`, `pOptTgtLoops = NULL`,
/// `bUVSpaceOkay = TRUE`).
#[derive(Debug, Clone, Copy)]
pub struct Point3dClassifyOptions<'a> {
    /// `pOptGuessUV`: a guess for a local point drop before the global one.
    pub guess_uv: Option<Point2>,
    /// `bTgtLoopsOnly`: only classify against [`Point3dClassifyOptions::tgt_loops`].
    pub tgt_loops_only: bool,
    /// `pOptTgtLoops`: with `tgt_loops_only`, the loops to classify against (`None` or
    /// empty: the outer loop).
    pub tgt_loops: Option<&'a [LoopId]>,
    /// `bUVSpaceOkay`: UV-space classification may be tried when the 3D one is doubtful.
    pub uv_space_okay: bool,
}

impl Default for Point3dClassifyOptions<'_> {
    fn default() -> Self {
        Self {
            guess_uv: None,
            tgt_loops_only: false,
            tgt_loops: None,
            uv_space_okay: true,
        }
    }
}

/// The geometry and stored topology tolerances of one B-rep, for a classification of
/// its entities.
struct BrepGeometry<'a> {
    b: &'a Brep,
}

impl ClassGeometry<EntityRef> for BrepGeometry<'_> {
    fn curve(&self, o: EntityRef) -> Option<&Curve> {
        match o {
            EntityRef::Edge(e) => edge::curve(self.b, e).ok().flatten(),
            _ => None,
        }
    }

    fn surface(&self, o: EntityRef) -> Option<&Surface> {
        match o {
            EntityRef::Face(f) => fp2::surface(self.b, f).ok().flatten(),
            _ => None,
        }
    }

    fn volume(&self, _o: EntityRef) -> Option<&Volume> {
        None
    }

    fn point(&self, o: EntityRef) -> Option<Point3> {
        match o {
            EntityRef::Vertex(v) => vertex::point(self.b, v).ok(),
            _ => None,
        }
    }

    fn classification_vertex_point(&self, v: EntityRef) -> Option<Point3> {
        self.point(v)
    }

    fn topology_zone_tol_3d(&self, o: EntityRef) -> Option<f64> {
        match o {
            EntityRef::Vertex(v) => vertex::tolerance(self.b, v).ok(),
            EntityRef::Edge(e) => edge::tolerance(self.b, e).ok(),
            EntityRef::Face(f) => fp2::tolerance(self.b, f).ok(),
            _ => None,
        }
    }
}

/// The UV start of the first solution of a point solve.
fn solution_uv(parameters: &[f64]) -> Result<Point2> {
    let missing = || SolidError::invalid_input(OP_POINT, "point solve without parameters");
    Ok(Point2::new(
        *parameters.first().ok_or_else(missing)?,
        *parameters.get(1).ok_or_else(missing)?,
    ))
}

struct FaceSurfaceCacheGuard(Option<FaceSurfaceCache>);

impl Drop for FaceSurfaceCacheGuard {
    fn drop(&mut self) {
        if let Some(lease) = self.0.take() {
            lease.release();
        }
    }
}

/// `SmFace::Point3DClassify`: classifies the 3D point `point` against face `f` into `pc`:
/// the point is dropped onto the face's surface within `src_zone_tol_3d` (a local drop
/// from [`Point3dClassifyOptions::guess_uv`] first, else the global drop over the face's
/// UV domain); a drop outside the UV domain (by more than a thousandth of its diagonal)
/// leaves `pc` unknown; else the UV point is classified by
/// [`super::p2::point_classify`], `pc`'s gap becomes the distance from `point` to the
/// surface point, and a classification to the face, an edge or a vertex whose gap
/// exceeds the intersection tolerance of `src_zone_tol_3d` and the classified object's
/// zone tolerance is reset to unknown. `pc` starts unknown on this face with source
/// tolerance `src_zone_tol_3d`; its other members are kept unless written.
///
/// `b` is mutable because [`super::p2::point_classify`] is.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without surface (upstream dereferences null)
/// or with a coordinate above `1e150` (HANG-29); those of the point solves and of
/// [`super::p2::point_classify`]. `pc` keeps what was
/// written before the failure.
pub fn point_3d_classify(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    point: Point3,
    src_zone_tol_3d: f64,
    do_boundary_intersections: bool,
    pc: &mut PointClassification<EntityRef>,
    opts: Point3dClassifyOptions<'_>,
) -> Result<()> {
    point_3d_classify_at(
        k,
        b,
        f,
        point,
        src_zone_tol_3d,
        do_boundary_intersections,
        pc,
        opts,
    )
    .map(|_| ())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn point_3d_classify_cached(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    point: Point3,
    src_zone_tol_3d: f64,
    do_boundary_intersections: bool,
    pc: &mut PointClassification<EntityRef>,
    opts: Point3dClassifyOptions<'_>,
    point_cache: Option<&super::p2::FacePointCache>,
) -> Result<()> {
    point_3d_classify_edit_cached(
        k,
        b.into(),
        f,
        point,
        src_zone_tol_3d,
        do_boundary_intersections,
        pc,
        opts,
        point_cache,
    )
    .map(|_| ())
}

/// [`point_3d_classify`], also giving the face's (u, v) the point was dropped to and classified
/// at: `None` where the drop found none or fell outside the UV domain (`pc` stays unknown).
///
/// # Errors
///
/// Those of [`point_3d_classify`].
#[allow(clippy::too_many_arguments)]
pub fn point_3d_classify_at(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    point: Point3,
    src_zone_tol_3d: f64,
    do_boundary_intersections: bool,
    pc: &mut PointClassification<EntityRef>,
    opts: Point3dClassifyOptions<'_>,
) -> Result<Option<Point2>> {
    point_3d_classify_edit(
        k,
        b.into(),
        f,
        point,
        src_zone_tol_3d,
        do_boundary_intersections,
        pc,
        opts,
    )
}

/// [`point_3d_classify_at`] on a B-rep lent as a [`BrepEdit`] (not upstream): it is written
/// through [`BrepEdit::edit`] only where the classification makes a lazy edit, so under
/// [`Brep::with_rollback_on_write`] a classification that makes none takes no snapshot.
/// The face's trimmed surface cache the surface keeps is reused as it is without a write
/// ([`stored_face_surface_cache`], the same steps as [`face_surface_cache`]'s for it); one
/// made (with the face's missing UV trim curves) is a write, as are the UV trim curves
/// [`super::p2::point_classify`] makes, while the ones that exist are read.
///
/// # Errors
///
/// Those of [`point_3d_classify_at`], among them those of [`Brep::snapshot`] at the first
/// write.
#[allow(clippy::too_many_arguments)]
pub fn point_3d_classify_edit(
    k: &Kernel,
    b: BrepEdit<'_>,
    f: FaceId,
    point: Point3,
    src_zone_tol_3d: f64,
    do_boundary_intersections: bool,
    pc: &mut PointClassification<EntityRef>,
    opts: Point3dClassifyOptions<'_>,
) -> Result<Option<Point2>> {
    point_3d_classify_edit_cached(
        k,
        b,
        f,
        point,
        src_zone_tol_3d,
        do_boundary_intersections,
        pc,
        opts,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn point_3d_classify_edit_cached(
    k: &Kernel,
    mut b: BrepEdit<'_>,
    f: FaceId,
    point: Point3,
    src_zone_tol_3d: f64,
    do_boundary_intersections: bool,
    pc: &mut PointClassification<EntityRef>,
    opts: Point3dClassifyOptions<'_>,
    point_cache: Option<&super::p2::FacePointCache>,
) -> Result<Option<Point2>> {
    let point_cache = point_cache.filter(|c| c.face() == f);
    // HANG-29: refuse coordinates the point classification cannot handle
    // (nothing below is read before it but the face's domain, whose lookup fails first)
    fp2::uv_domain(&b, f)?;
    if !point_cache.is_some_and(|c| c.coords_verified_fresh(&b)) {
        let boundary = point_cache.is_some_and(|c| c.boundary_coords_verified(&b));
        crate::query::face::p3::check_face_coordinates_checked(k, &b, f, boundary, OP_POINT)?;
    }
    point_3d_classify_with(
        k,
        b.reborrow(),
        f,
        point,
        src_zone_tol_3d,
        do_boundary_intersections,
        pc,
        opts,
        point_cache,
        None,
    )
}

/// [`point_3d_classify_edit`] of a face whose coordinates the caller has checked
/// ([`crate::query::face::p3::check_face_coordinates`]), with the caller's `index` of the
/// loops `opts` asks for: for a run of classifications of one face, which the check and the
/// loops' walks would each go over in full at every point.
///
/// # Errors
///
/// Those of [`point_3d_classify_edit`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn point_3d_classify_checked(
    k: &Kernel,
    b: BrepEdit<'_>,
    f: FaceId,
    point: Point3,
    src_zone_tol_3d: f64,
    do_boundary_intersections: bool,
    pc: &mut PointClassification<EntityRef>,
    opts: Point3dClassifyOptions<'_>,
    index: Option<&super::p2::FaceClassifyIndex>,
) -> Result<Option<Point2>> {
    point_3d_classify_with(
        k,
        b,
        f,
        point,
        src_zone_tol_3d,
        do_boundary_intersections,
        pc,
        opts,
        None,
        index,
    )
}

/// The body of [`point_3d_classify_edit`] after its coordinate check, with what the caller
/// keeps of the face: a `point_cache` or an `index`.
#[allow(clippy::too_many_arguments)]
fn point_3d_classify_with(
    k: &Kernel,
    mut b: BrepEdit<'_>,
    f: FaceId,
    point: Point3,
    src_zone_tol_3d: f64,
    do_boundary_intersections: bool,
    pc: &mut PointClassification<EntityRef>,
    opts: Point3dClassifyOptions<'_>,
    point_cache: Option<&super::p2::FacePointCache>,
    index: Option<&super::p2::FaceClassifyIndex>,
) -> Result<Option<Point2>> {
    let uv_domain = fp2::uv_domain(&b, f)?;

    // init output - SM_PC_UNKNOWN is used for OUTSIDE the face's trim boundary
    pc.set_class_object(PointClassType::Unknown, None);
    pc.set_face(Some(EntityRef::Face(f)));
    pc.set_src_zone_tol_3d(src_zone_tol_3d);

    // SmSurfaceCache *pTSC = smsurf_GetSurfaceCache(pSurface): the surface's trimmed
    // surface cache (built with its face containment when the face has loops), else
    // its surface cache. PointClassify below finds the trimmed one again
    // (SmCacheMgr::GetObjectCache) and classifies through its leaf nodes first.
    // (the stored cache reused as it is writes nothing; a lookup that makes one writes)
    let looked_up = match stored_face_surface_cache(&b, f) {
        Ok(Some(lease)) => Ok(lease),
        Ok(None) => face_surface_cache(k, b.edit()?, f),
        Err(e) => Err(e),
    };
    let mut lease = FaceSurfaceCacheGuard(match looked_up {
        Ok(lease) => Some(lease),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(e) if e.upstream_status() == Some(crate::error::SM_ERR_NULL_POINTER) => {
            return Err(SolidError::invalid_input(OP_POINT, "face without surface"));
        }
        Err(_) => None,
    });

    let uv = {
        let surface = fp2::surface(&b, f)?
            .ok_or_else(|| SolidError::invalid_input(OP_POINT, "face without surface"))?;

        // when given a hint - use it in LocalSolve
        let mut found = None;
        if let Some(guess) = opts.guess_uv {
            // intersect 3dPoint with surface
            let r = surface.local_point_solve::<NoObject>(
                k,
                &uv_domain,
                SolverOperation::Intersect,
                point,
                guess,
            )?;
            if r.found {
                found = Some(solution_uv(&r.solution.start.parameters)?);
            }
        }

        // when Local Solve did not get an answer - try global solves
        if let Some(uv) = found {
            uv
        } else {
            // intersect 3DPoint with surface; no retries with larger tolerances
            // (the trimmed cache's point testing is off for the solves)
            let solutions = surface.global_point_solve_point_test_off::<NoObject>(
                k,
                Some(NoObject),
                &uv_domain,
                SolverOperation::Intersect,
                point,
                src_zone_tol_3d,
                None,
                SolutionRequested::Single,
            )?;
            let Some(first) = solutions.as_slice().first() else {
                // Point may not be inside of the boundary of the face.
                return Ok(None);
            };
            solution_uv(&first.start.parameters)?
        }
    };

    // low work - UVPoint not contained by Face's domain
    let size = uv_domain.size().length();
    if !uv_domain.contains_point(uv, size / 1000.0) {
        return Ok(None);
    }

    // else pass the call along to PointClassify to classify the UVPoint (`point_classify`
    // on the lent B-rep: the same call, no kept face cache)
    super::p2::point_classify_live_cached(
        k,
        b.reborrow(),
        f,
        uv,
        pc,
        super::p2::PointClassifyOptions {
            src_zone_tol_3d,
            do_boundary_intersections,
            use_uv_classification: false,
            tgt_loops_only: opts.tgt_loops_only,
            tgt_loops: opts.tgt_loops,
            uv_space_okay: opts.uv_space_okay,
            trim_cache: lease
                .0
                .as_mut()
                .and_then(|l| l.trimmed.then_some(&mut l.cache)),
        },
        None,
        point_cache,
        index,
    )?;

    // PointClassify set the gap to that of the surface point; use the distance between
    // the 3D point and its surface point instead.
    let surface = fp2::surface(&b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP_POINT, "face without surface"))?;
    if let Some(surface_point) = ignored(surface.evaluate_point(k, uv))? {
        pc.set_gap_3d(point.distance(surface_point));
    }

    // If we classified to something but not within the specified tolerance, return no
    // classification.
    if pc.point_class() != PointClassType::Unknown && pc.point_class() != PointClassType::Region {
        let geometry = BrepGeometry { b: &b };
        let xsect_tol_3d =
            xsect_tol_3d_from_zones(k, src_zone_tol_3d, pc.obj_zone_tol_3d(k, &geometry)?);
        if pc.gap_3d(k, &geometry, None)? > xsect_tol_3d {
            pc.set_class_object(PointClassType::Unknown, None);
        }
    }

    Ok(Some(uv))
}

/// The point of face `f`'s surface nearest `point`, when `point` lies on the face itself within
/// `tolerance` (on the face's trimmed area, its edges or its vertices), else `None`. The point
/// is dropped onto the surface and classified against the face's own trim loops by
/// [`point_3d_classify_at`], so a point on another face of the same surface does not pass; the
/// drop must also lie within `tolerance` of `point`.
///
/// # Errors
///
/// Those of [`point_3d_classify_at`].
pub fn point_on_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    point: Point3,
    tolerance: f64,
) -> Result<Option<Point3>> {
    point_on_face_edit(k, b.into(), f, point, tolerance)
}

/// [`point_on_face`] on a B-rep lent as a [`BrepEdit`] (not upstream): it is written only where
/// the classification makes a lazy edit ([`point_3d_classify_edit`]).
///
/// # Errors
///
/// Those of [`point_3d_classify_edit`].
pub fn point_on_face_edit(
    k: &Kernel,
    b: BrepEdit<'_>,
    f: FaceId,
    point: Point3,
    tolerance: f64,
) -> Result<Option<Point3>> {
    point_on_face_within(k, b, f, point, tolerance, Point3dClassifyOptions::default())
}

/// (not upstream) [`point_on_face`] against face `f`'s outer loop alone: the point of its
/// surface nearest `point`, when `point` lies within `tolerance` of the surface inside the face's
/// outer boundary (over an opening its inner loops cut, too) or on that boundary, else `None`.
/// The point is dropped onto the surface and classified against the outer trim loop only
/// ([`Point3dClassifyOptions::tgt_loops_only`] with no loops named), so a point past the face's
/// edge (in the notch of an L-shaped face, say) does not pass.
///
/// # Errors
///
/// Those of [`point_3d_classify_at`].
pub fn point_within_face_outline(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    point: Point3,
    tolerance: f64,
) -> Result<Option<Point3>> {
    point_within_face_outline_edit(k, b.into(), f, point, tolerance)
}

/// [`point_within_face_outline`] on a B-rep lent as a [`BrepEdit`] (not upstream): it is written
/// only where the classification makes a lazy edit ([`point_3d_classify_edit`]).
///
/// # Errors
///
/// Those of [`point_3d_classify_edit`].
pub fn point_within_face_outline_edit(
    k: &Kernel,
    b: BrepEdit<'_>,
    f: FaceId,
    point: Point3,
    tolerance: f64,
) -> Result<Option<Point3>> {
    let opts = Point3dClassifyOptions {
        tgt_loops_only: true,
        ..Point3dClassifyOptions::default()
    };
    point_on_face_within(k, b, f, point, tolerance, opts)
}

/// (not upstream) Whether `point` lies on face `f` within `tolerance` away from its edges and
/// vertices: [`point_on_face`], with the classification inside the face's trimmed area.
///
/// # Errors
///
/// Those of [`point_3d_classify_at`].
pub fn point_inside_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    point: Point3,
    tolerance: f64,
) -> Result<bool> {
    point_inside_face_edit(k, b.into(), f, point, tolerance)
}

/// [`point_inside_face`] on a B-rep lent as a [`BrepEdit`] (not upstream): it is written only where
/// the classification makes a lazy edit ([`point_3d_classify_edit`]).
///
/// # Errors
///
/// Those of [`point_3d_classify_edit`].
pub fn point_inside_face_edit(
    k: &Kernel,
    mut b: BrepEdit<'_>,
    f: FaceId,
    point: Point3,
    tolerance: f64,
) -> Result<bool> {
    let mut pc = PointClassification::new(zone_tol3d(k, tolerance));
    let opts = Point3dClassifyOptions::default();
    let Some(uv) =
        point_3d_classify_edit(k, b.reborrow(), f, point, tolerance, true, &mut pc, opts)?
    else {
        return Ok(false);
    };
    if pc.point_class() != PointClassType::Face {
        return Ok(false);
    }
    let surface = fp2::surface(&b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP_POINT, "face without surface"))?;
    let Some(nearest) = ignored(surface.evaluate_point(k, uv))? else {
        return Ok(false);
    };
    Ok(point.distance(nearest) <= tolerance)
}

/// [`point_on_face`] with the classification's loop options `opts`.
fn point_on_face_within(
    k: &Kernel,
    mut b: BrepEdit<'_>,
    f: FaceId,
    point: Point3,
    tolerance: f64,
    opts: Point3dClassifyOptions<'_>,
) -> Result<Option<Point3>> {
    let mut pc = PointClassification::new(zone_tol3d(k, tolerance));
    let Some(uv) =
        point_3d_classify_edit(k, b.reborrow(), f, point, tolerance, true, &mut pc, opts)?
    else {
        return Ok(None);
    };
    if !matches!(
        pc.point_class(),
        PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
    ) {
        return Ok(None);
    }
    let surface = fp2::surface(&b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP_POINT, "face without surface"))?;
    let Some(nearest) = ignored(surface.evaluate_point(k, uv))? else {
        return Ok(None);
    };
    Ok((point.distance(nearest) <= tolerance).then_some(nearest))
}

// ---- SmFace::EdgeCurveOnClassify -----------------------------------------------------------

/// Why a sector classification may be wrong (`SmClassifyProblem`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClassifyProblem {
    /// `SM_CP_NONE`: the classification can be trusted.
    #[default]
    None = 0,
    /// `SM_CP_VERTEX_ON_SINGULARITY`.
    VertexOnSingularity = 1,
    /// `SM_CP_TOGGLED_CLASSIFICATION`: growing step-offs changed it once.
    ToggledClassification = 2,
    /// `SM_CP_SHORT_SECTOR_EDGEUSE1`: the first edge use is shorter than the step-off.
    ShortSectorEdgeuse1 = 3,
    /// `SM_CP_SHORT_SECTOR_EDGEUSE2`: the second edge use is shorter than the step-off.
    ShortSectorEdgeuse2 = 4,
    /// `SM_CP_SHORT_INTERVAL`: the curve interval is shorter than the step-off.
    ShortInterval = 5,
    /// `SM_CP_SEESAW_CLASSIFICATION`: growing step-offs changed it more than once.
    SeesawClassification = 6,
    /// `SM_CP_UNRESOLVED_CLASSIFICATION`: the iteration limit was reached.
    UnresolvedClassification = 7,
}

/// The answers of [`edge_curve_on_classify`] (`rbIsInsideFace`, `rbPossibleProblem`,
/// `reClassifyProblem`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CurveOnClassification {
    /// Whether the classified curve segment is inside the face.
    pub inside: bool,
    /// Whether a classification reported a possible problem.
    pub possible_problem: bool,
    /// The problem of the last classification that reported one.
    pub problem: ClassifyProblem,
}

/// The arguments of [`edge_curve_on_classify`] after the edge and curve.
#[derive(Debug, Clone, Copy)]
pub struct EdgeCurveOnOptions {
    /// `dEdgeParam`: the edge parameter of the edge/curve intersection.
    pub edge_param: f64,
    /// `crCurveInterval`: the range of interest of the curve.
    pub curve_interval: Extent1d,
    /// `eCurveOrientation`: [`OrientType::Same`] for the curve segment after the
    /// intersection, [`OrientType::Opposite`] for the one before.
    pub curve_orientation: OrientType,
    /// `d3dCurveTolerance`: the zone tolerance of the curve's object.
    pub curve_tolerance: f64,
    /// `bUVSpaceOkay` (upstream default `TRUE`).
    pub uv_space_okay: bool,
    /// `lFaceIndx`, for debugging a target face (upstream default `SM_UNDEF_ULONG`).
    pub face_index: Option<u64>,
}

impl EdgeCurveOnOptions {
    /// The required arguments with upstream's defaults for the others.
    #[must_use]
    pub const fn new(
        edge_param: f64,
        curve_interval: Extent1d,
        curve_orientation: OrientType,
        curve_tolerance: f64,
    ) -> Self {
        Self {
            edge_param,
            curve_interval,
            curve_orientation,
            curve_tolerance,
            uv_space_okay: true,
            face_index: None,
        }
    }
}

/// `SmFace::SectorClassifyCurveOn` with the same edge use as both sector bounds (in
/// opposite directions), the edge's tolerance for both and no singularity.
fn sector_classify_curve_on(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    edgeuse: EdgeuseId,
    edge_tolerance: f64,
    curve: &Curve,
    opts: &EdgeCurveOnOptions,
) -> Result<CurveOnClassification> {
    use crate::query::face::p3::{SectorClassifyInput, SectorEdgeuse};
    let eu = |orientation| SectorEdgeuse {
        edgeuse,
        param: opts.edge_param,
        zone_tol_3d: edge_tolerance,
        orientation,
    };
    // `lFaceIndx` only selects debug output upstream
    let class = crate::query::face::p3::sector_classify_curve_on(
        k,
        b,
        f,
        &SectorClassifyInput {
            eu1: eu(OrientType::Same),
            eu2: eu(OrientType::Opposite),
            curve,
            curve_interval: opts.curve_interval,
            curve_orientation: opts.curve_orientation,
            curve_zone_tol_3d: opts.curve_tolerance,
            on_singularity: false,
            singularity_uv: Point2::new(0.0, 0.0),
            uv_space_okay: opts.uv_space_okay,
        },
    )?;
    Ok(CurveOnClassification {
        inside: class.inside,
        possible_problem: class.possible_problem,
        problem: class.problem,
    })
}

/// The 3D curve of a 2D `curve` on face `f`'s surface (`SmCrvOnSurf::SetAll`).
fn lift_to_face(k: &Kernel, b: &Brep, f: FaceId, curve: &Curve) -> Result<Curve> {
    let surface = fp2::surface(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP_EDGE_CURVE, "face without surface"))?;
    Ok(Curve::new(CurveKind::CrvOnSurf(Box::new(CrvOnSurf::new(
        k,
        curve.clone_for_evaluation()?,
        surface.clone_for_evaluation()?,
        None,
        0,
    )?))))
}

/// `SmFace::EdgeCurveOnClassify`: classifies the segment of `curve` that crosses the
/// face's boundary at `edge` (at [`EdgeCurveOnOptions::edge_param`]) as inside or outside
/// the face, against every upward edge use of the edge on this face (a seam edge has
/// two; an outside answer does not stop the search). A possible problem is passed on;
/// the first inside answer ends the search. A 2D `curve` is taken as a curve on the
/// face's surface.
///
/// `b` is mutable because the sector classification is.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for a null `edge`; [`SolidError::InvalidInput`] for a face with
/// a coordinate above `1e150` (HANG-29); those of the edge use list, the curve lift
/// and the sector classification
/// ([`crate::query::face::p3::sector_classify_curve_on`]).
pub fn edge_curve_on_classify(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    edge: Option<EdgeId>,
    curve: &Curve,
    opts: &EdgeCurveOnOptions,
) -> Result<CurveOnClassification> {
    let edge = edge.ok_or_else(|| SolidError::query(OP_EDGE_CURVE, QueryFailure::NoEdgeGiven))?;

    // init outputs
    let mut out = CurveOnClassification::default();

    let edgeuses = edge::edgeuses(b, edge, None, None)?;
    let upward = fp2::upward_faceuse(b, f)?;
    // HANG-29: refuse coordinates the sector classification cannot handle
    crate::query::face::p3::check_face_coordinates(k, b, f, OP_EDGE_CURVE)?;

    // work in 3d: a 2D curve is taken as an SmCrvOnSurf on this face's surface
    let mut lifted = None;

    // for every edgeuse
    for eu in edgeuses {
        // skip all but the upward edgeuses (closed curves get 2) connected to this face
        if eu1::face(b, eu)? != Some(f) || eu1::faceuse(b, eu)? != upward {
            continue;
        }

        // Have found upward edgeuse connected to this face - classify curve relative to it
        let eu_tol = edge::tolerance(b, edge)?;
        let this_curve = if curve.dim() == 2 {
            if lifted.is_none() {
                lifted = Some(lift_to_face(k, b, f, curve)?);
            }
            lifted
                .as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP_EDGE_CURVE, "missing lifted curve"))?
        } else {
            curve
        };
        let mine = sector_classify_curve_on(k, b, f, eu, eu_tol, this_curve, opts)?;

        // pass on any detected problems
        if mine.possible_problem {
            out.possible_problem = true;
            out.problem = mine.problem;
        }

        // pass on the answer
        if mine.inside {
            out.inside = true;
            return Ok(out);
        }

        // not all done: a seam edge has two upward edge uses connected to this face
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::Line;

    /// A sheet face on the net `at(i, j)`, `counts` control points of degrees `degrees` over
    /// `knots`, spanning `domain` (u and v from, u and v to), put in `b`.
    fn net_face(
        k: &mut Kernel,
        b: &mut Brep,
        counts: [u32; 2],
        at: &dyn Fn(u32, u32) -> Point3,
        degrees: [usize; 2],
        knots: [&[f64]; 2],
        domain: [f64; 4],
    ) -> FaceId {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        use crate::topology::topology_traverser::Marks;
        let rows: Vec<Vec<CPoint>> = (0..counts[0])
            .map(|i| {
                (0..counts[1])
                    .map(|j| {
                        let p = at(i, j);
                        CPoint::new(p.x, p.y, p.z, NOW)
                    })
                    .collect()
            })
            .collect();
        let net = NlSurface::new(
            rows,
            degrees[0],
            degrees[1],
            knots[0].to_vec(),
            knots[1].to_vec(),
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(net, false));
        let mut state = ArenaNotifyState::new(b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let keys = |f| arena_identity(CacheObject::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &keys,
        };
        let [u0, v0, u1, v1] = domain;
        let domain = Extent2d::from_bounds(u0, v0, u1, v1);
        create_face_from_surface(k, b, Some(surface), &domain, &mut fenv).unwrap()
    }

    const BEZIER_2: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    const CREASED_1: [f64; 5] = [0.0, 0.0, 0.5, 1.0, 1.0];
    const BEZIER_1: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

    /// tangency-labs/solidcraft#40376: a face over the unit square, quadratic one way and linear
    /// the other with a crease half way, its net flat at z = 0 but for the middle point at `2 h`.
    /// It reaches z = h at the middle (the quadratic weight 1/2 there, the crease's own 1) while
    /// its four edges stay at z = 0. Beside it a twisted sheet from -1 to 2 in x and y and from
    /// -1 to 0.5 in z, whose box holds the creased face's edges, so by them the face was passed
    /// over and the body's box ended at the sheet's 0.5 (#40376). By hand the body's box runs from -1 to 2
    /// in x and y and in z from -1 to 1 for h = 1, from -3 to 0.5 for h = -3; with the axes turned
    /// round and moved, the same box turned and moved. The face's reach box holds the bulge and a
    /// point on it is found within reach.
    #[test]
    fn a_face_that_bulges_at_a_crease_is_in_its_body_s_box() {
        use crate::geom::tol::USE_DEFAULT;
        use crate::query::api_queries::{
            brep_bounding_box, face_reach_box, faces_closest_distances_within,
        };
        use crate::topology::brep::p3::new_brep;
        use crate::topology::BrepId;
        type Place = fn(Point3) -> Point3;
        let places: [Place; 4] = [
            |p| p,
            |p| Point3::new(p.z + 100.0, p.x - 2000.0, p.y + 500.0),
            |p| Point3::new(p.y, p.z, p.x),
            |p| Point3::new(-p.x, p.y + 7.0, -p.z),
        ];
        for place in places {
            for (h, low, high) in [(1.0, -1.0, 1.0), (-3.0, -3.0, 0.5)] {
                for linear_in_u in [false, true] {
                    let mut k = Kernel::default();
                    let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
                    let z = |i: u32, j: u32| if i == 1 && j == 1 { 2.0 * h } else { 0.0 };
                    let at = |i: u32, j: u32| {
                        place(Point3::new(f64::from(i) / 2.0, f64::from(j) / 2.0, z(i, j)))
                    };
                    let (degrees, knots): ([usize; 2], [&[f64]; 2]) = if linear_in_u {
                        ([1, 2], [&CREASED_1, &BEZIER_2])
                    } else {
                        ([2, 1], [&BEZIER_2, &CREASED_1])
                    };
                    let whole = [0.0, 0.0, 1.0, 1.0];
                    let face = net_face(&mut k, &mut b, [3, 3], &at, degrees, knots, whole);
                    let sheet = |i: u32, j: u32| {
                        let z = if i == 1 && j == 1 { 0.5 } else { -1.0 };
                        place(Point3::new(
                            3.0 * f64::from(i) - 1.0,
                            3.0 * f64::from(j) - 1.0,
                            z,
                        ))
                    };
                    let linear: [&[f64]; 2] = [&BEZIER_1, &BEZIER_1];
                    net_face(&mut k, &mut b, [2, 2], &sheet, [1, 1], linear, whole);
                    let what = format!("h {h}, linear in u {linear_in_u}");

                    let (p, q) = (
                        place(Point3::new(-1.0, -1.0, low)),
                        place(Point3::new(2.0, 2.0, high)),
                    );
                    let want = Extent3d::from_points(
                        Point3::new(p.x.min(q.x), p.y.min(q.y), p.z.min(q.z)),
                        Point3::new(p.x.max(q.x), p.y.max(q.y), p.z.max(q.z)),
                    );
                    let got = brep_bounding_box(&k, &b, true).unwrap();
                    assert!(
                        got.is_contained_by(&want, 1e-6) && want.is_contained_by(&got, 1e-6),
                        "{what}: {got:?} for {want:?}"
                    );

                    let top = place(Point3::new(0.5, 0.5, h));
                    let reach = face_reach_box(&k, &b, face).unwrap();
                    assert!(reach.contains_point(top, 0.0), "{what}: {reach:?}");
                    let id = BrepId::from_index(0);
                    let near =
                        faces_closest_distances_within(&mut k, &mut b, id, &[face], &[top], 0.1)
                            .unwrap();
                    assert!(
                        near[0][0].is_some_and(|d| d < 1e-6),
                        "{what}: {near:?} from the bulge"
                    );
                }
            }
        }
    }

    /// #40376: every face without a crease inside it keeps its box to the last digit: a face
    /// quadratic both ways, a ruled one of one span, one whose knot leaves it straight (put in at
    /// 0.25 with its control points a quarter of the way), a creased one cut off before the crease,
    /// and one creased one way but of one span the other, which runs straight from edge to edge.
    #[test]
    fn a_face_without_a_crease_inside_keeps_its_box() {
        use crate::geom::tol::USE_DEFAULT;
        use crate::topology::brep::p3::new_brep;
        let bent = |i: u32, j: u32| {
            let (x, y) = (f64::from(i) / 2.0, f64::from(j) / 2.0);
            Point3::new(x, y, if i == 1 && j == 1 { 2.0 } else { x * y })
        };
        // linear in v from (x, 0, x) to (x, 4, 3 - x)
        let straight = |i: u32, share: f64| {
            let x = f64::from(i);
            Point3::new(x, 4.0 * share, x + (3.0 - 2.0 * x) * share)
        };
        let ruled = |i: u32, j: u32| straight(i, f64::from(j));
        let split = |i: u32, j: u32| straight(i, [0.0, 0.25, 1.0][j as usize]);
        let split_knots = [0.0, 0.0, 0.25, 1.0, 1.0];
        let whole = [0.0, 0.0, 1.0, 1.0];
        let mut k = Kernel::default();
        let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let faces = [
            net_face(&mut k, &mut b, [3, 3], &bent, [2, 2], [&BEZIER_2; 2], whole),
            net_face(
                &mut k,
                &mut b,
                [3, 2],
                &ruled,
                [2, 1],
                [&BEZIER_2, &BEZIER_1],
                whole,
            ),
            net_face(
                &mut k,
                &mut b,
                [3, 3],
                &split,
                [2, 1],
                [&BEZIER_2, &split_knots],
                whole,
            ),
            net_face(
                &mut k,
                &mut b,
                [3, 3],
                &bent,
                [2, 1],
                [&BEZIER_2, &CREASED_1],
                [0.0, 0.0, 1.0, 0.4],
            ),
            net_face(
                &mut k,
                &mut b,
                [3, 2],
                &bent,
                [1, 1],
                [&CREASED_1, &BEZIER_1],
                whole,
            ),
        ];
        for (i, f) in faces.into_iter().enumerate() {
            assert!(crease_box(&k, &b, f).unwrap().is_none(), "face {i}");
            let loose = calculate_bounding_box(&k, &b, f, false).unwrap();
            let mut want = Extent3d::new();
            if i == 0 {
                // linear in neither direction: its surface's box
                let whole = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
                let surface = fp2::surface(&b, f).unwrap().unwrap();
                want = surface_box(&k, surface, &whole, fp2::tolerance(&b, f).unwrap()).unwrap();
            } else {
                for v in crate::topology::face::p4::vertices(&b, f, None, false, None).unwrap() {
                    let mut at = Extent3d::from_point(vertex::point(&b, v).unwrap());
                    at.expand_absolute(vertex::tolerance(&b, v).unwrap());
                    want = want.union(&at);
                }
                for e in topology_traverser::face_edges(&b, f).unwrap() {
                    let curve = edge::curve(&b, e).unwrap().unwrap();
                    let ivl = edge::interval(&b, e).unwrap();
                    let boxes = curve.calculate_bounding_box(&k, &ivl, NORMAL_BOX, true);
                    let mut along = boxes.unwrap().normal.unwrap();
                    along.expand_absolute(edge::tolerance(&b, e).unwrap());
                    want = want.union(&along);
                }
            }
            assert!(
                loose.min() == want.min() && loose.max() == want.max(),
                "face {i}: {loose:?} for {want:?}"
            );
        }
    }

    /// #40383 review: whether a rational net has a crease inside does not turn on the common scale of
    /// its weights, down to the least the kernel takes in. The net quadratic in u and creased in v at
    /// 0.5 has one, and the ruled one with a knot put in at 0.25 has none. Held to a fixed 1e-12, the
    /// first counted as straight from weights of 1e-12 on, and its box lost the bulge.
    #[test]
    fn a_crease_is_found_whatever_the_scale_of_the_weights() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let bulging = |i: u32, j: u32| {
            let z = if i == 1 && j == 1 { 0.5 } else { 0.0 };
            [f64::from(i) / 2.0, f64::from(j) / 2.0, z]
        };
        let straight = |i: u32, j: u32| {
            let (x, share) = (f64::from(i), [0.0, 0.25, 1.0][j as usize]);
            [x, 4.0 * share, x + (3.0 - 2.0 * x) * share]
        };
        let k = Kernel::default();
        let creased = |at: &dyn Fn(u32, u32) -> [f64; 3], knots: [f64; 5], w: f64| {
            let row = |i: u32| {
                let point = |j: u32| {
                    let [x, y, z] = at(i, j);
                    CPoint::new(x * w, y * w, z * w, w)
                };
                (0..3).map(point).collect()
            };
            let rows = (0..3).map(row).collect();
            let net = NlSurface::new(rows, 2, 1, BEZIER_2.to_vec(), knots.to_vec()).unwrap();
            let surface = Surface::from(BSplineSurface::from_nurb(net, false));
            let whole = Extent1d::from_raw(0.0, 1.0);
            creased_inside(&k, &surface, SurfParamType::V, &whole).unwrap()
        };
        for w in [1e6, 1.0, 1e-6, 1e-10, 1e-12] {
            assert!(creased(&bulging, CREASED_1, w), "bulging, weights {w}");
            let split = [0.0, 0.0, 0.25, 1.0, 1.0];
            assert!(!creased(&straight, split, w), "straight, weights {w}");
        }
    }

    /// #40383 review: a crease is found in a part of 0.01 mm and in one of 100 m, and creases too
    /// slight to tell one by one still add up: 100 m from the origin, a row bent by 5e-8 mm at each of
    /// 99 knots rises by 6e-5 mm, where up to 1e-7 mm was let by at each knot. The same rows left
    /// straight have no crease.
    #[test]
    fn a_crease_is_found_whatever_the_size_of_the_part() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let k = Kernel::default();
        // `bend` is the row's second difference: its height at the middle is 50 * 50 / 2 of it
        let creased = |size: f64, off: f64, bend: f64| {
            let row = |i: u32| {
                let share = if i == 1 { 1.0 } else { 0.0 };
                let point = |j: u32| {
                    let y = f64::from(j) / 100.0;
                    let z = share * bend * f64::from(j * (100 - j)) / 2.0;
                    CPoint::new(off + size * f64::from(i) / 2.0, size * y, off + z, NOW)
                };
                (0..=100).map(point).collect()
            };
            let mut knots = vec![0.0];
            knots.extend((0..=100u32).map(|j| f64::from(j) / 100.0));
            knots.push(1.0);
            let rows = (0..3).map(row).collect();
            let net = NlSurface::new(rows, 2, 1, BEZIER_2.to_vec(), knots).unwrap();
            let surface = Surface::from(BSplineSurface::from_nurb(net, false));
            let whole = Extent1d::from_raw(0.0, 1.0);
            creased_inside(&k, &surface, SurfParamType::V, &whole).unwrap()
        };
        for (size, off, bend) in [(0.01, 0.0, 1e-8), (1e5, 0.0, 1e-3), (100.0, 1e5, 5e-8)] {
            assert!(creased(size, off, bend), "{size} mm at {off}, bent {bend}");
            assert!(!creased(size, off, 0.0), "{size} mm at {off}, straight");
        }
    }

    /// #30729 review: a face quadratic in U and linear in V with an interior V knot at 0.5, its
    /// 3 x 3 net flat at z = 0 but for the middle point at z = 2, reaches z = 1 at (0.5, 0.5)
    /// (the quadratic Bernstein weights 1/4, 1/2, 1/4 times the middle V column) while its
    /// four boundary curves stay at z = 0. The ray box holds that point through the surface's
    /// own box, and so does the loose box since #40382; made of the edges and vertices alone, it
    /// stopped at z = 0, and a pick ray at z = 0.5 was culled.
    #[test]
    fn the_ray_box_holds_a_linear_face_that_bulges_between_interior_knots() {
        use crate::geom::object::Shape;
        use crate::geom::tol::USE_DEFAULT;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::query::api_queries::{mirror_face_boxes, mirror_image_off_faces};
        use crate::query::brep::{BrepQuery, LiveBrepObjects};
        use crate::surface::surface::Surface;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        use crate::topology::topology_traverser::Marks;
        use crate::topology::BrepId;
        let point =
            |i: u32, j: u32, z: f64| CPoint::new(f64::from(i) / 2.0, f64::from(j) / 2.0, z, 1.0);
        let rows: Vec<Vec<CPoint>> = (0..3u32)
            .map(|i| {
                (0..3u32)
                    .map(|j| point(i, j, if i == 1 && j == 1 { 2.0 } else { 0.0 }))
                    .collect()
            })
            .collect();
        let net = NlSurface::new(
            rows,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(net, false));
        let mut k = Kernel::default();
        let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let keys = |f| arena_identity(CacheObject::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &keys,
        };
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let face =
            create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv).unwrap();
        let loose = calculate_bounding_box(&k, &b, face, false).unwrap();
        assert!(
            loose.max_at(2) >= 1.0,
            "the loose box holds the bulge at z = 1: {loose:?}"
        );
        let ray = crate::query::api_queries::brep_ray_box(&k, &b).unwrap();
        assert!(
            ray.max_at(2) >= 1.0,
            "the ray box holds the bulge at z = 1: {ray:?}"
        );
        // k360: a point under the bulge, over the loose box, is not clear of the body
        let query = BrepQuery::of_brep(&b);
        for (z, clear) in [(0.5, false), (3.0, true)] {
            let at = Point3::new(0.5, 0.5, z);
            assert_eq!(
                query.is_clear_of(&k, &mut b, at, 0.0).unwrap(),
                clear,
                "{z}"
            );
        }
        let bulge = [0.5, 0.5, 1.0];
        assert!(
            bulge
                .iter()
                .enumerate()
                .all(|(i, &c)| ray.min_at(i) <= c && c <= ray.max_at(i)),
            "{ray:?}"
        );
        // #34228 review: the same face in the mirror check, with a reach of 0.05. The top of the
        // bulge (0.5, 0.5, 1) is on the face: not proved off. (0.5, 0.5, 1.8) is not, 0.8 above
        // it, but in the control net's box (z to 2): proved off by the solve, whose far answer
        // counts since the loose box holds the point (#40382). (0.5, 0.5, 5) is outside both
        // boxes: proved off.
        let id = BrepId::from_index(0);
        let boxes = [mirror_face_boxes(&k, &b, face).unwrap()];
        let shapes = [Some(
            Shape::new(&mut k, &(id, &b), &[], &[(id, face)], &[], &[]).unwrap(),
        )];
        let query = BrepQuery::of_brep(&b);
        let identity = query.effective_identity();
        let objects = LiveBrepObjects::new(&mut b, &identity, None).unwrap();
        for (z, off) in [(1.0, false), (1.8, true), (5.0, true)] {
            let point = Point3::new(0.5, 0.5, z);
            let proved =
                mirror_image_off_faces(&k, &[(id, face)], &boxes, &shapes, &objects, point, 0.05);
            assert_eq!(proved.unwrap(), off, "z = {z}");
        }
    }
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector2d::Vec2;
    use crate::math::det;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW, NOZ};
    use crate::surface::plane::Plane;
    use crate::topology::Face;

    #[test]
    fn lift_to_face_preserves_borrowed_close_uv_knots_and_derivatives() {
        let k = Kernel::default();
        let mut b = Brep::default();
        let shell = b.add_shell().unwrap();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let z = 2.0;
        let plane = Plane::new(
            Point3::new(0.0, 0.0, z),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &domain,
        );
        let face = b
            .add_face_record(Face {
                surface: Some(Surface::from(plane)),
                uv_domain: domain,
                tolerance: 1e-6,
                ..Face::new(shell)
            })
            .unwrap();

        // SmBSplineCurve's constructor/Copy use SM_EFF_ZERO = 1e-12.
        // sm_FixupKnotVector collapses gaps below max(scaled_zero(0),
        // scaled_zero(1)) = 2e-12, not the surface's SM_EFF_ZERO_PARAM.
        let delta = 1e-12;
        let raw = NurbCurve::new(
            [(0.1, 0.2), (0.35, 0.2), (0.5, 0.4), (0.7, 0.6), (0.9, 0.8)]
                .into_iter()
                .map(|(x, y)| CPoint::new(x, y, NOZ, NOW))
                .collect(),
            2,
            vec![0.0, 0.0, 0.0, delta, 0.5, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let uv = Curve::from(BSplineCurve::from_nurb(raw, 2, true));
        let sample = 0.75 * delta;
        let direct = uv.evaluate(&k, sample, 1, false, false).unwrap();
        let repaired = uv.clone().evaluate(&k, sample, 1, false, false).unwrap();
        assert!((repaired[0] - direct[0]).length() > 0.01);
        assert!((repaired[1] - direct[1]).length() > 1e10);

        let lifted = lift_to_face(&k, &b, face, &uv).unwrap();
        for t in [0.0, sample, delta, 0.25] {
            let expected = uv.evaluate(&k, t, 1, false, false).unwrap();
            let actual = lifted.evaluate(&k, t, 1, false, false).unwrap();
            let point = Point3::new(expected[0].x, expected[0].y, z);
            let tangent = Vec3::new(expected[1].x, expected[1].y, 0.0);
            assert!((actual[0] - point).length() <= 1e-12);
            assert!((actual[1] - tangent).length() <= 1e-12 * tangent.length().max(1.0));
            let point_only = lifted.evaluate_point(&k, t).unwrap();
            assert!((point_only - point).length() <= 1e-12);
        }
    }

    /// Whether an edge on the plane's side by `gap` starts flush with it does not depend on the
    /// scale of its weights, which leaves the curve as it is, and an edge on a tilted plane
    /// 1e5 from the origin is flush though its points round off the plane. The points are
    /// o + t u + s v + gap n with u, v in the plane and n = u x v its unit normal.
    #[test]
    fn a_flush_edge_is_told_alike_at_any_weight_and_far_from_the_origin() {
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let flush = |o: [f64; 3], u: [f64; 3], n: [f64; 3], weight: f64, gap: f64| {
            let plane = Plane::new(
                Point3::new(o[0], o[1], o[2]),
                Vec3::new(u[0], u[1], u[2]),
                Vec3::Y,
                Vec2::new(1.0, 1.0),
                &domain,
            );
            let points = [(0.0, 0.0), (1.0, 1.0), (2.0, 3.0)]
                .into_iter()
                .map(|(t, s)| {
                    CPoint::new(
                        weight * (o[0] + t * u[0] + gap * n[0]),
                        weight * (o[1] + s + gap * n[1]),
                        weight * (o[2] + t * u[2] + gap * n[2]),
                        weight,
                    )
                })
                .collect();
            let raw = NurbCurve::new(points, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
            let curve = Curve::from(BSplineCurve::from_nurb(raw, 3, false));
            let level = PlaneLevel::of_plane(&plane).unwrap();
            let pieces = gap_pieces(&curve, &Extent1d::from_min_max(0.0, 1.0), &level)
                .unwrap()
                .unwrap();
            pieces.first().unwrap().on_plane()
        };
        let (along, tilted) = ([1.0, 0.0, 0.0], [0.8, 0.0, -0.6]);
        let (up, normal) = ([0.0, 0.0, 1.0], [0.6, 0.0, 0.8]);
        for weight in [1.0, 1e4] {
            assert!(flush([0.0; 3], along, up, weight, 0.0), "weight {weight}");
            assert!(
                !flush([0.0; 3], along, up, weight, 5e-11),
                "weight {weight}"
            );
            let far = [1e5, 0.0, 1e5];
            assert!(flush(far, tilted, normal, weight, 0.0), "weight {weight}");
            assert!(!flush(far, tilted, normal, weight, 1e-2), "weight {weight}");
        }
    }

    #[test]
    fn evaluate_curve_rejects_null_nan_and_outside() {
        let k = &Kernel::default();
        assert!(evaluate_curve(k, None, 0.0).is_err());
        let c: Curve = Line::from_points(Vec3::new(0., 0., 0.), Vec3::new(1., 2., 3.), 3).into();
        assert!(evaluate_curve(k, Some(&c), f64::NAN).is_err());
        assert!(evaluate_curve(k, Some(&c), 2.0).is_err());
        let [p, d1, _] = evaluate_curve(k, Some(&c), 0.5).unwrap();
        assert_eq!(p, Vec3::new(0.5, 1.0, 1.5));
        assert_eq!(d1, Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn region_without_shells_is_sm_err() {
        let mut k = Kernel::default();
        let mut b = Brep::default();
        let r = b
            .add_region_record(crate::topology::Region::default())
            .unwrap();
        let mut out = Extent3d::from_point(Vec3::new(1., 2., 3.));
        let e = calculate_region_bounding_box_into(&mut k, &b, r, false, &mut out).unwrap_err();
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR), "{e:?}");
        assert_eq!(e.query_failure(), Some(&QueryFailure::RegionWithoutShells));
        assert_eq!(out, Extent3d::new());
    }

    #[test]
    fn null_edge_is_null_pointer() {
        let k = Kernel::default();
        let mut b = Brep::default();
        let c: Curve = Line::from_points(Vec3::new(0., 0., 0.), Vec3::new(1., 0., 0.), 3).into();
        let opts = EdgeCurveOnOptions::new(
            0.0,
            Extent1d::from_min_max(0.0, 1.0),
            OrientType::Same,
            1e-6,
        );
        let e = edge_curve_on_classify(&k, &mut b, FaceId::from_index(0), None, &c, &opts);
        assert!(e.is_err());
    }

    /// The plane through the line along `chord` through `origin`, turned out of z = 0 by
    /// `theta` about it towards `side` (a unit vector in z = 0 across the chord): its normal is
    /// `chord x (side cos theta + Z sin theta)`, so a point `s` across the chord in z = 0 lies
    /// `s sin theta` from it.
    fn tilted_plane(origin: Point3, chord: Vec3, side: Vec3, theta: f64) -> Plane {
        let domain = Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0);
        Plane::new(
            origin,
            chord,
            side * det::cos(theta) + Vec3::Z * det::sin(theta),
            Vec2::new(1.0, 1.0),
            &domain,
        )
    }

    /// The plane z = 0, which the test curves lie in.
    fn flat() -> Plane {
        tilted_plane(Point3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y, 0.0)
    }

    /// The largest distance from `plane` read at the ten points of the sampled check this
    /// replaced (the interval's ends and eight points between, evenly in the parameter).
    fn sampled_gap(k: &Kernel, c: &Curve, ivl: &Extent1d, plane: &Plane) -> f64 {
        let pos = plane.position();
        (0..=9)
            .map(|i| {
                let p = c
                    .evaluate_point(k, ivl.evaluate(f64::from(i) / 9.0))
                    .unwrap();
                (p - pos.origin()).dot(pos.z_axis()).abs()
            })
            .fold(0.0, f64::max)
    }

    /// A curved boundary whose gap to the other plane is past the band only near its middle,
    /// between the points a sampled check reads (the reviewer's case): the quadratic
    /// `y = 4 h t (1 - t)` over the chord from (0, 0) to (2, 0), against the plane turned
    /// about the chord by `theta`, `h sin theta = 1.005 band`. Its largest gap, at `t = 1/2`,
    /// is past the band; the ten samples read at most 80/81 of it, within the band. The
    /// enclosure proves the gap at the first halving, whose end is the middle. At
    /// `h sin theta = 0.99 band` the halves' hulls stay within the band: not proved.
    #[test]
    fn a_curved_edge_parts_from_a_plane_between_samples() {
        let k = Kernel::default();
        let band = 2e-5;
        let h = 10.0;
        let bump = |h: f64| {
            let raw = NurbCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(1.0, 2.0 * h, 0.0, NOW),
                    CPoint::new(2.0, 0.0, 0.0, NOW),
                ],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap();
            Curve::from(BSplineCurve::from_nurb(raw, 3, false))
        };
        let c = bump(h);
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        for (ratio, parts) in [(1.005, true), (0.99, false)] {
            let theta = det::asin(ratio * band / h);
            let plane = tilted_plane(Point3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y, theta);
            let mid = c.evaluate_point(&k, 0.5).unwrap();
            let mid_gap = (mid - plane.position().origin())
                .dot(plane.position().z_axis())
                .abs();
            assert!((mid_gap / band - ratio).abs() < 1e-9, "{ratio}: {mid_gap}");
            // the sampled check saw no gap past the band
            assert!(sampled_gap(&k, &c, &ivl, &plane) < band, "{ratio}");
            let level = PlaneLevel::new(&flat(), &plane).unwrap();
            assert_eq!(
                edge_parts(&c, &ivl, &level, band).unwrap(),
                parts,
                "{ratio}"
            );
        }
    }

    /// The same on a rational curve: the quarter circle of radius `r` from (r, 0) to (0, r)
    /// (weights 1, sqrt 2 / 2, 1) against the plane turned by `theta` about its chord; the
    /// arc's middle is `r (1 - 1 / sqrt 2)` across the chord. And an edge on part of a curve:
    /// cut to its first quarter, which ends 0.78 as far across the chord as the middle, the
    /// edge stays within the band however far the rest of the curve leaves it.
    #[test]
    fn a_circular_edge_parts_from_a_plane_by_its_enclosure() {
        let k = Kernel::default();
        let band = 2e-5;
        let r = 50.0;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let raw = NurbCurve::new(
            vec![
                CPoint::new(r, 0.0, 0.0, 1.0),
                CPoint::new(r * w, r * w, 0.0, w),
                CPoint::new(0.0, r, 0.0, 1.0),
            ],
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let c = Curve::from(BSplineCurve::from_nurb(raw, 3, false));
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let across = r * (1.0 - w);
        let side = Vec3::new(-w, -w, 0.0);
        let chord = Vec3::new(-w, w, 0.0);
        for (ratio, parts) in [(1.005, true), (0.99, false)] {
            let theta = det::asin(ratio * band / across);
            let plane = tilted_plane(Point3::new(r, 0.0, 0.0), chord, side, theta);
            let level = PlaneLevel::new(&flat(), &plane).unwrap();
            assert_eq!(
                edge_parts(&c, &ivl, &level, band).unwrap(),
                parts,
                "{ratio}"
            );
        }
        // the first quarter of the parameter: its far end is the farthest across the chord
        let quarter = Extent1d::from_min_max(0.0, 0.25);
        let end = c.evaluate_point(&k, 0.25).unwrap();
        let end_across = (end - Point3::new(r, 0.0, 0.0)).dot(side).abs();
        let theta = det::asin(1.005 * band / across);
        let plane = tilted_plane(Point3::new(r, 0.0, 0.0), chord, side, theta);
        let level = PlaneLevel::new(&flat(), &plane).unwrap();
        assert!(end_across * det::sin(theta) < band);
        assert!(!edge_parts(&c, &quarter, &level, band).unwrap());
    }
}
