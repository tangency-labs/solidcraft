//! Whether a convex blend would take all of the part between its rails somewhere along its
//! edge, cutting it into pieces, and the largest size that keeps it whole.
//!
//! Upstream: not in SMLib at the pinned commit. SolidCraft's fork (tangency-labs/smlib#79,
//! merged at 5e8c9c1) adds `SmFilletSolver::BandCutsThePart` with `sm_EdgesCrossingPlane`
//! and `sm_KeepsMaterialBehind` (`SmFilletSolver.cpp`, `SmFilletSolver.h`) in commits
//! 862971f, e568e45 (the section intersected with every face, not sampled) and aac4288 (a
//! run of cutting sections reaching an end of the edge is no cut).
//!
//! | Rust                          | Upstream (fork)                          |
//! |-------------------------------|------------------------------------------|
//! | [`band_cuts_the_part`]        | `SmFilletSolver::BandCutsThePart`        |
//! | [`BandCut`]                   | its outputs `rbCuts`, `rdRadius`, `rdSetback` |
//! | `edges_crossing_plane` (private) | `sm_EdgesCrossingPlane`               |
//! | `keeps_material_behind` (private) | `sm_KeepsMaterialBehind`             |
//! | `keeps` (private)             | the `Keeps` lambda of `BandCutsThePart`  |
//!
//! Not the fork's: [`band_breaks_through_the_part`] (WR-707, #2299), the same sections
//! judged for breaking through the part into a hollow behind a wall, less the hollows a
//! concave round of the same blend fills ([`ConcaveFill`]); and the faces a section's ball
//! rests on ([`station_section`], [`resting_bands_cut`],
//! tangency-labs/solidcraft#37708): where a contact lies past a
//! smooth edge of its face, the section both checks judge is the one on the face beyond.
//!
//! Deviations: the fork's out-params are returned (`None` for no cut). The solutions of
//! `SmSurface::GlobalCurveIntersect` carry no object handles (the fork reads only their
//! parameters). Every loop is bounded by fixed counts (32 steps, 40 bisections, halvings
//! down to a millionth of the radius) or by the part's edges and faces (the stretches
//! between a band's events); there is no recursion.

// the fork's NaN-safe tests (`!(a > b)`) are kept as written
#![allow(clippy::neg_cmp_op_on_partial_ord)]
use crate::blend::fillet_custom_solver::SurfaceId;
use crate::blend::fillet_executive::session::ball_regular::{
    ball_law, ball_section_at, ball_section_from, judge_ball_at, rolls_a_ball, section_symmetry,
    set_ball_radius, BallCheck, SectionSymmetry, SymmetryDomains,
};
use crate::blend::fillet_executive::session::tangent_rollover::{
    is_ball_at, off, probe, roll_solver_surface, side_of, smooth_edges, Tangency,
};
use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_solver::p1::{FilletSurfaceGeneratorType, SeamDomain};
use crate::blend::fillet_tangent_rollover::Rollover;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::p2::EllipseOptions;
use crate::curve::ellipse::Ellipse;
use crate::curve::line::Line;
use crate::error::blend::BlendFailure;
use crate::error::EntityRef;
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::solution_array::{ObjectKind, SolutionObject, SolutionType};
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::intersect::topology_solver::p2::face_box_holds_surface;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{rad_to_deg, Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::query::brep::BrepQuery;
use crate::surface::plane::p1::Plane;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep_cache::CacheObject;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{face, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};
use std::collections::{BTreeMap, BTreeSet};

const OP: &str = "blend::fillet_executive::session::band_cuts";

/// A reviewed defect for something the band cut reads that the kernel built and should be
/// there, `why` saying why (status `SM_ERR_NULL_POINTER`, the fork's `NER`).
fn null_defect(why: &'static str) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// The solver's first edge use, `edgeuse`, has no edge. The caller passes both the body and
/// the solver (whose edge uses are public), so this is the caller's input:
/// [`BlendFailure::EdgeUseWithoutEdge`] at the edge use, status `SM_ERR_NULL_POINTER`.
fn edge_use_without_edge(edgeuse: EdgeuseId) -> SolidError {
    SolidError::blend_at(
        OP,
        BlendFailure::EdgeUseWithoutEdge,
        EntityRef::Edgeuse(edgeuse),
    )
}

/// Why a ball section's solver has both offset surfaces: the section was found on them
/// ([`ball_section_at`] reads both), and nothing between takes one away.
const BALL_OFFSETS: &str = "a ball section's solver has no offset surface on a side: the section \
     was just found on both offset surfaces, and nothing since removes one";

/// The curve of `edge`, the filleted edge of the caller's body.
fn filleted_edge_curve(target: &Brep, edge: EdgeId) -> Result<Curve> {
    edge::evaluation_curve(target, edge)?.ok_or_else(|| {
        SolidError::blend_at(OP, BlendFailure::EdgeWithoutCurve, EntityRef::Edge(edge))
    })
}

/// `lSteps`: the sections along the edge.
const STEPS: usize = 32;

/// `lBisections`: the bisection steps on the ball's radius.
const BISECTIONS: usize = 40;

/// `smos_Max` of two doubles.
fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// Where a convex blend would cut the part ([`band_cuts_the_part`]): the largest ball
/// radius that keeps it whole, least over the cutting sections (`rdRadius`), and that
/// radius's setback from the edge to the first rail (`rdSetback`, a chamfer's size).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandCut {
    /// `rdRadius`.
    pub radius: f64,
    /// `rdSetback`.
    pub setback: f64,
}

#[derive(Debug)]
struct CachedEdge {
    curve: Curve,
    natural_interval: Extent1d,
    interval: Extent1d,
    bbox: Option<Extent3d>,
}

#[derive(Debug)]
struct CachedFace {
    id: FaceId,
    surface: Surface,
    domain: Extent2d,
    bbox: Option<Extent3d>,
}

impl CachedFace {
    /// Whether the segment between two points stays off this face by more than `clear`: outside
    /// its box, or on one side of its plane. `false` where neither is proved.
    fn is_clear_of(&self, segment: [Point3; 2], clear: f64) -> bool {
        let [p, q] = segment;
        // a spline's box is by its edges, which a bulge between them may leave
        if face_box_holds_surface(&self.surface)
            && self
                .bbox
                .as_ref()
                .is_some_and(|bx| bx.are_disjoint(&Extent3d::from_points(p, q), clear))
        {
            return true;
        }
        let SurfaceKind::Plane(plane) = self.surface.kind() else {
            return false;
        };
        let (at, normal, _) = plane.is_planar();
        let (dp, dq) = ((p - at).dot(normal), (q - at).dot(normal));
        (dp > clear && dq > clear) || (dp < -clear && dq < -clear)
    }
}

/// Precomputed target-body topology, bounding boxes, and [`BrepQuery`] (with its kept
/// `BrepCache`, `Extent3d`, and `KeptFaceCaches`) shared across all station and solver
/// checks in [`band_cuts_the_part_cached`] and [`band_breaks_through_the_part_cached`].
#[derive(Debug)]
pub(crate) struct BandCutCache {
    edges: Vec<CachedEdge>,
    faces: Vec<CachedFace>,
    /// Whether some edge has no curve or some face no surface: those are not in `edges`
    /// or `faces`, so nothing about the band is known in closed form ([`Band::events`]).
    unseen: bool,
    query: BrepQuery<'static>,
    /// The sections [`keeps`] found at a solver's own radius (#21435): the cut check and the
    /// break-through check judge the same stations, and a section solved from the same inputs
    /// is the same section.
    sections: BTreeMap<SectionInputs, Option<OwnSection>>,
    /// The same stations' sections on the faces their balls rest on ([`station_section`]).
    settled: BTreeMap<SectionInputs, Option<StationSection>>,
    /// Each face's smooth edges, as found so far.
    smooth: Tangency,
}

/// Where the band checks of a blend keep the body's [`BandCutCache`], made at the first check
/// that needs it, with the tangency tests the roll-over pass made of the body's edges.
#[derive(Debug, Default)]
pub(crate) struct BandCutSlot {
    cache: Option<BandCutCache>,
    smooth: Tangency,
}

impl BandCutSlot {
    /// No cache yet, the tangency tests `smooth` made.
    pub(super) fn knowing(smooth: Tangency) -> Self {
        Self {
            cache: None,
            smooth,
        }
    }

    /// The cache of `body`, made if there is none.
    ///
    /// # Errors
    /// Those of [`BandCutCache::new`].
    fn ready(&mut self, k: &Kernel, body: &mut Brep) -> Result<&mut BandCutCache> {
        match &mut self.cache {
            Some(cache) => Ok(cache),
            slot @ None => {
                let smooth = std::mem::take(&mut self.smooth);
                Ok(slot.insert(BandCutCache::new(k, body, smooth)?))
            }
        }
    }
}

/// A section solved on the solver's own two surfaces: the solve, the ball's centre and its rails.
type OwnSection = (TsectPnt, [Point3; 3]);

/// The section a station is judged at ([`station_section`]).
#[derive(Debug, Clone)]
struct StationSection {
    /// The ball's centre and its two rails.
    at: [Point3; 3],
    /// The faces beyond a smooth edge that the ball rests on, and every face sharing an edge
    /// with one: there the blend reaches these as it reaches those of the blended faces
    /// ([`ThroughFaces::reached`]). Empty where it rests on the solver's own faces.
    beyond: BTreeSet<FaceId>,
    /// The two faces it rests on, where one of them lies beyond a smooth edge.
    rests: Option<[FaceId; 2]>,
}

/// What a section at a solver's own radius is solved from: the solver's edge use and its two
/// offset surfaces (their keys: a rolled rail's new surface has a new one), the edge's `t`,
/// the radius and the guess's contacts, as bits.
type SectionInputs = (
    Option<EdgeuseId>,
    [Option<u64>; 2],
    u64,
    u64,
    Option<[u64; 4]>,
);

impl BandCutCache {
    fn new(k: &Kernel, body: &mut Brep, smooth: Tangency) -> Result<Self> {
        let mut edges = Vec::new();
        let mut unseen = false;
        for e in crate::topology::brep::p1::edges(body, None)? {
            let Some(curve) = edge::evaluation_curve(body, e)? else {
                unseen = true;
                continue;
            };
            let interval = edge::interval(body, e)?;
            let natural_interval = curve.natural_interval();
            let bbox = curve
                .calculate_bounding_box(
                    k,
                    &interval,
                    BoundingBoxRequest {
                        normal: true,
                        pseudo: false,
                        polar: false,
                    },
                    false,
                )
                .ok()
                .and_then(|b| b.normal);
            edges.push(CachedEdge {
                curve,
                natural_interval,
                interval,
                bbox,
            });
        }
        let mut faces = Vec::new();
        for f in crate::topology::brep::p1::faces(body, None)? {
            let Some(surface) = face::p2::surface(body, f)? else {
                unseen = true;
                continue;
            };
            let surface = surface.clone_for_evaluation()?;
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let bbox = crate::query::face::p1::calculate_bounding_box(k, &mut *body, f, false).ok();
            faces.push(CachedFace {
                id: f,
                surface,
                domain,
                bbox,
            });
        }
        let query = BrepQuery::of_brep(body);
        Ok(Self {
            edges,
            faces,
            unseen,
            query,
            sections: BTreeMap::new(),
            settled: BTreeMap::new(),
            smooth,
        })
    }
}

/// The operands of the plane's intersections: an edge's curve and the plane, named as
/// upstream's solutions name them (the caches they build own their trees).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Operand {
    /// The edge's curve, with its natural interval.
    Curve(Extent1d),
    /// The plane, with its natural domain.
    Plane(Extent2d),
}

impl SolutionObject for Operand {
    fn kind(&self) -> ObjectKind {
        match self {
            Self::Curve(_) => ObjectKind::Curve,
            Self::Plane(_) => ObjectKind::Surface,
        }
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        match self {
            Self::Curve(ivl) => Some(*ivl),
            Self::Plane(_) => None,
        }
    }

    fn natural_uv_domain(&self) -> Option<Extent2d> {
        match self {
            Self::Plane(domain) => Some(*domain),
            Self::Curve(_) => None,
        }
    }
}

/// `sm_EdgesCrossingPlane`: the points where `body`'s edges cross the plane through
/// `origin` square to the unit `normal`, each edge's curve intersected with the plane; an
/// edge lying in the plane gives its ends there.
fn edges_crossing_plane(
    k: &Kernel,
    body: &Brep,
    cache: &BandCutCache,
    origin: Point3,
    normal: Vec3,
) -> Result<Vec<Point3>> {
    let mut crossings = Vec::new();
    let x = if normal.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0).cross(normal)
    } else {
        Vec3::new(0.0, 1.0, 0.0).cross(normal)
    };
    let x = x.unitize()?;
    let y = normal.cross(x);
    let plane = Surface::from(Plane::create_canonical(&Axis2Placement::new(origin, x, y))?);
    let domain = plane.natural_uv_domain_with_nurb(k)?;
    let tol = body.tolerance();
    let plane_tol = smos_max(tol, 1.0e-4);
    for edge in &cache.edges {
        if let Some(bbox) = &edge.bbox {
            if bbox.distance_to_plane(origin, normal).abs() > plane_tol {
                continue;
            }
        }
        k.work_counters.add_band_edge_solve();
        let solutions = plane.global_curve_intersect(
            k,
            [
                Operand::Curve(edge.natural_interval),
                Operand::Plane(domain),
            ],
            &domain,
            &edge.curve,
            &edge.interval,
            tol,
        )?;
        for sol in solutions.as_slice() {
            let [t, ..] = sol.start.parameters;
            crossings.push(edge.curve.evaluate_point(k, t)?);
            if sol.solution_type == SolutionType::RangeOfValues {
                let [t, ..] = sol.end.parameters;
                crossings.push(edge.curve.evaluate_point(k, t)?);
            }
        }
    }
    Ok(crossings)
}

/// Where the body's edges cross a station's plane ([`edges_crossing_plane`]), found the
/// first time they are asked for and kept for the station's other radii: a section whose
/// middle lies in the part is judged without them.
#[derive(Debug)]
struct PlaneCrossings {
    /// The station's point on the blended edge.
    origin: Point3,
    /// The edge's unit direction there.
    normal: Vec3,
    /// The crossings, once found.
    found: Option<Vec<Point3>>,
}

impl PlaneCrossings {
    /// The crossings of the plane through `origin` square to `normal`, not found yet.
    fn new(origin: Point3, normal: Vec3) -> Self {
        Self {
            origin,
            normal,
            found: None,
        }
    }

    /// The crossings.
    ///
    /// # Errors
    /// Those of [`edges_crossing_plane`].
    fn points(&mut self, k: &Kernel, body: &Brep, cache: &BandCutCache) -> Result<&[Point3]> {
        let found = match self.found.take() {
            Some(found) => found,
            None => edges_crossing_plane(k, body, cache, self.origin, self.normal)?,
        };
        Ok(self.found.insert(found))
    }
}

/// The arc of a round's section from its first rail `a` to its second `b`, both from the ball's
/// centre: its radius, the unit directions of its start and of a quarter turn on, and its angle.
///
/// # Errors
/// That of a zero direction between the rails.
fn section_arc(a: Vec3, b: Vec3) -> Result<(f64, Vec3, Vec3, f64)> {
    let aa = a.dot(a);
    let rho = aa.sqrt();
    let e1 = a / rho;
    let e2 = (b - a * (a.dot(b) / aa)).unitize()?;
    Ok((rho, e1, e2, det::atan2(b.dot(e2), b.dot(e1))))
}

/// The middle of a convex blend's section, by the ball's `centre` and the `rails`: of the arc
/// between the rails, or of a chamfer's `chord`. `None` where the rails are opposite or together.
///
/// # Errors
/// That of a zero direction between the rails.
fn section_middle(
    centre: Point3,
    [rail1, rail2]: [Point3; 2],
    chord: bool,
) -> Result<Option<Point3>> {
    let a = rail1 - centre;
    let b = rail2 - centre;
    let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
    if !(aa * bb - ab * ab > EFF_ZERO * aa * bb) {
        return Ok(None);
    }
    if chord {
        return Ok(Some((rail1 + rail2) * 0.5));
    }
    let (rho, e1, e2, phi) = section_arc(a, b)?;
    Ok(Some(
        centre + e1 * (rho * det::cos(0.5 * phi)) + e2 * (rho * det::sin(0.5 * phi)),
    ))
}

/// Whether `middle` lies in the part's material, off its boundary or on it, by one ray: `false`
/// where the ray finds a void or none is found, which leaves the boundary to be asked.
///
/// # Errors
/// [`SolidError::Unported`](crate::error::SolidError::Unported) and a cancellation from the ray.
fn middle_in_material(
    k: &Kernel,
    body: &mut Brep,
    cache: &BandCutCache,
    middle: Point3,
    zone: f64,
) -> Result<bool> {
    k.work_counters.add_band_middle_classified();
    match cache.query.point_3d_classify(k, body, middle, zone, false) {
        Ok(fast) => {
            if fast.point_class() == PointClassType::Region {
                if let Some(EntityRef::Region(region)) = fast.object() {
                    return Ok(body.region(region)?.is_void() == 0);
                }
            }
            Ok(false)
        }
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// `sm_KeepsMaterialBehind`: whether the part keeps material behind the section of a
/// convex blend at a station, the region between the section and the ball's centre
/// `centre` (the ball's sector between the rails for a round, the triangle of the centre
/// and the rails for a chamfer's `chord`).
///
/// Kept where the section's middle lies in the part or on its boundary, a body edge
/// crosses the station's plane inside that region (`crossings`), or the section (as an
/// exact curve) crosses a face's surface inside the face. With none of these the section is
/// wholly outside the part: the blend takes all of the part between its rails there.
///
/// Any one of the three answers alone, so the order is only of cost (the fork classifies
/// the middle last). The middle is one classification and answers wherever the blend does
/// not reach through the part; the other two intersect the body's edges and faces, so they
/// run only where the middle is in a void.
fn keeps_material_behind(
    k: &Kernel,
    body: &mut Brep,
    cache: &BandCutCache,
    centre: Point3,
    rails: [Point3; 2],
    chord: bool,
    crossings: &mut PlaneCrossings,
) -> Result<bool> {
    let [rail1, rail2] = rails;
    let a = rail1 - centre;
    let b = rail2 - centre;
    let r2 = smos_max(a.length_squared(), b.length_squared());
    let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
    let det = aa * bb - ab * ab;
    if !(det > EFF_ZERO * aa * bb) {
        return Ok(true); // rails opposite or together: no region to judge
    }

    // Compute only the section's midpoint first: classifying `middle` answers wherever the
    // blend stays inside the part, avoiding Line/Ellipse NURB construction on safe stations.
    let Some(middle) = section_middle(centre, rails, chord)? else {
        return Ok(true);
    };
    let zone = brep_zone_tol_3d(k, body, SmallTopoType::default());
    // The middle in the part's material keeps material, and so does a middle on the part's
    // boundary. The full classification first solves the point against every vertex, edge and
    // face for the boundary (nearly all of this check's time on curved parts), and only off
    // the boundary fires a ray for the region; that ray, fired alone, gives the same region.
    // So a region in the material answers as the full classification would, on or off the
    // boundary; any other answer (a void, a failed ray) is judged by the full classification.
    if middle_in_material(k, body, cache, middle, zone)? {
        return Ok(true);
    }
    let class = cache.query.point_3d_classify(k, body, middle, zone, true)?;
    if class.point_class() != PointClassType::Region {
        return Ok(true);
    }
    if let Some(EntityRef::Region(region)) = class.object() {
        if body.region(region)?.is_void() == 0 {
            return Ok(true);
        }
    }

    // the middle is outside the part: it keeps material only where the section, or the region
    // behind it, meets the part elsewhere
    let tol = 1.0e-9 * r2.sqrt();
    for &crossing in crossings.points(k, body, cache)? {
        let x = crossing - centre;
        let (xa, xb) = (x.dot(a), x.dot(b));
        let alpha = (xa * bb - xb * ab) / det;
        let beta = (xb * aa - xa * ab) / det;
        if alpha < -1.0e-12 || beta < -1.0e-12 {
            continue;
        }
        let inside = if chord {
            alpha + beta <= 1.0 + 1.0e-12
        } else {
            x.length() <= r2.sqrt() + tol
        };
        if inside {
            return Ok(true);
        }
    }
    // Build the exact section curve only when both the middle classification and plane
    // crossings leave the station undecided and face intersections must run.
    let section = if chord {
        let line = Line::create_line_segment(3, rail1, rail2, None)?;
        Curve::from(line)
    } else {
        let (rho, e1, e2, phi) = section_arc(a, b)?;
        let circle = Ellipse::new_circle(
            k,
            centre,
            e1,
            e2,
            Extent1d::from_min_max(0.0, rad_to_deg(phi)),
            rho,
            &EllipseOptions {
                dim: 3,
                ..EllipseOptions::default()
            },
        )?;
        Curve::from(circle)
    };
    let interval = section.natural_interval();
    let ends = body.tolerance();
    let sec_box = section
        .calculate_bounding_box(
            k,
            &interval,
            BoundingBoxRequest {
                normal: true,
                pseudo: false,
                polar: false,
            },
            false,
        )
        .ok()
        .and_then(|b| b.normal);
    for face in &cache.faces {
        if let (Some(f_box), Some(s_box)) = (&face.bbox, &sec_box) {
            if f_box.are_disjoint(s_box, ends) {
                continue;
            }
        }
        let f = face.id;
        k.work_counters.add_band_face_solve();
        // the crossings inside the face's surface's domain, judged after the borrow ends
        let mut on_face: Vec<Point2> = Vec::new();
        {
            // the face's surface solves through its face (its trimmed cache), as upstream's
            // `GlobalCurveIntersect` reaches the owner's cache
            let solutions = cache
                .query
                .face_caches()
                .with_services(k, &mut *body, |services| {
                    face.surface
                        .global_curve_intersect_with_context::<CacheObject>(
                            k,
                            [None, Some(CacheObject::Surface(f))],
                            None,
                            services,
                            &face.domain,
                            &section,
                            &interval,
                            ends,
                        )
                })?;
            for sol in solutions.as_slice() {
                if sol.solution_type == SolutionType::RangeOfValues {
                    return Ok(true); // the section runs along the face's surface
                }
                let [t, u, v, ..] = sol.start.parameters;
                let at = section.evaluate_point(k, t)?;
                if at.distance(rail1) <= ends || at.distance(rail2) <= ends {
                    continue; // the section's own ends, on the blended faces
                }
                on_face.push(Point2::new(u, v));
            }
        }
        for uv in on_face {
            let mut class = PointClassification::<EntityRef>::new(zone);
            cache.query.face_caches().point_classify(
                k,
                body,
                f,
                uv,
                &mut class,
                crate::query::face::p2::PointClassifyOptions {
                    src_zone_tol_3d: zone,
                    do_boundary_intersections: true,
                    use_uv_classification: true,
                    ..crate::query::face::p2::PointClassifyOptions::default()
                },
            )?;
            if class.point_class() == PointClassType::Face {
                return Ok(true); // the section crosses the part's boundary inside a face
            }
        }
    }
    // no crossing, and its middle outside the part: the section is wholly outside it
    Ok(false)
}

/// One section judged by `keeps`.
#[derive(Debug, Clone, Copy, Default)]
struct Section {
    /// `rbJudged`: the section was found.
    found: bool,
    /// `rbKeeps`: material is kept behind it.
    keeps: bool,
    /// `rdSetbackHere`: the distance from the edge to the first rail.
    setback: f64,
    /// The distance from the edge's point to the ball's centre (not the fork's): which of two
    /// sections in the station's plane is the band's own ([`keeps_material_nearest`]).
    reach: f64,
    /// The ball's centre and its rails (not the fork's), where the section was found.
    at: Option<[Point3; 3]>,
    /// The two faces the ball rests on, where one lies past a smooth edge ([`station_section`]).
    rests: Option<[FaceId; 2]>,
}

/// The ball's section at the edge's `t` (`near` the guess): the solve, and the ball's
/// centre and its two rails (on the base surfaces, or on their extensions past their
/// domains, as the offsets evaluate them). `None` where the solve finds no section.
/// `from_near`: solved from `near` alone ([`ball_section_from`]), not from the edge's point
/// first ([`ball_section_at`]).
fn section_points(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    near: Option<&TsectPnt>,
    from_near: bool,
) -> Result<Option<(TsectPnt, [Point3; 3])>> {
    let solved = match (from_near, near) {
        (false, _) => ball_section_at(k, target, solver, edge_curve, t, near, SeamDomain::Wrapped)?,
        (true, Some(g)) => {
            ball_section_from(k, target, solver, edge_curve, t, g, SeamDomain::Wrapped)?
        }
        (true, None) => None,
    };
    let Some(pnt) = solved else {
        return Ok(None);
    };
    let uvs = [pnt.uv_pos(SrfIndex::First), pnt.uv_pos(SrfIndex::Second)];
    let base = solver.base_mut();
    let mut at = [Point3::UNDEF; 3];
    for (rail, uv) in uvs.into_iter().enumerate() {
        let slot = base
            .surface_mut(rail)?
            .ok_or_else(|| null_defect(BALL_OFFSETS))?;
        let offset = &mut slot.surface.surface;
        let q = offset.evaluate_point_extending(k, uv)?;
        if rail == 0 {
            at[0] = q;
        }
        // Read each rail point where its offset read its base — wrapped across any periodic
        // seam (`evaluated_uv`, #19679) and on the extension just made — so `|rail - centre| == R`
        // holds instead of clamping raw wrapped UV onto the base domain boundary.
        let at_uv = offset.evaluated_uv(k, uv)?;
        let base_srf = offset.base_surface();
        let p = offset
            .with_extended_base_surface(|ext| ext.unwrap_or(base_srf).evaluate_point(k, at_uv))?;
        if let Some(dst) = at.get_mut(rail + 1) {
            *dst = p;
        }
    }
    Ok(Some((pnt, at)))
}

/// [`keeps`] judging material kept behind the section (`sm_KeepsMaterialBehind`), at a
/// section that is the band's own (not the fork's, T-4812). The solve from the edge's point
/// can converge on another section in the station's plane, a ball touching the faces' far
/// extensions well away from the edge, which lies wholly outside the part and so reads as a
/// cut. So where the section found takes all of the part between its rails, the section is
/// solved again from `near` (the neighbouring station's section, or this station's at the
/// last radius tried), and of the two the one whose centre lies nearer the edge's point is
/// judged: the band's own section is the one continued along the edge from its neighbours,
/// and a ball touching both faces near their common edge lies nearer it than one touching
/// them far away. A section that cuts the part from either start keeps its verdict when the
/// other is not nearer, so a real cut (the bridge over a slot, where every section near the
/// edge lies outside the part) still cuts.
#[allow(clippy::too_many_arguments)]
fn keeps_material_nearest(
    k: &Kernel,
    target: &mut Brep,
    cache: &mut BandCutCache,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    chord: bool,
    own: f64,
    t: f64,
    trial: f64,
    crossings: &mut PlaneCrossings,
    near: &mut Option<TsectPnt>,
) -> Result<Section> {
    let previous = near.clone();
    let first = keeps(
        k,
        target,
        cache,
        solver,
        edge_curve,
        chord,
        own,
        t,
        trial,
        Judge::KeepsMaterial(&mut *crossings),
        near,
        false,
    )?;
    if !first.found || first.keeps || previous.is_none() {
        return Ok(first);
    }
    let mut continued = previous;
    let other = keeps(
        k,
        target,
        cache,
        solver,
        edge_curve,
        chord,
        own,
        t,
        trial,
        Judge::KeepsMaterial(crossings),
        &mut continued,
        true,
    )?;
    if other.found && other.reach < first.reach {
        *near = continued;
        return Ok(other);
    }
    Ok(first)
}

/// The `Keeps` lambda of `BandCutsThePart`: at the edge's `t` with the ball's radius
/// `trial` (0: the solver's own, restored to `own` after), whether material is kept behind
/// the section; `near` is the guess, then this section if found. `from_near`: the section
/// solved from `near` alone ([`section_points`]).
#[allow(clippy::too_many_arguments)]
fn keeps(
    k: &Kernel,
    target: &mut Brep,
    cache: &mut BandCutCache,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    chord: bool,
    own: f64,
    t: f64,
    trial: f64,
    judge: Judge<'_>,
    near: &mut Option<TsectPnt>,
    from_near: bool,
) -> Result<Section> {
    let mut out = Section {
        found: false,
        keeps: true,
        setback: 0.0,
        reach: 0.0,
        at: None,
        rests: None,
    };
    if trial > 0.0 && !set_ball_radius(solver, trial)? {
        return Ok(out);
    }
    // a solve from `near` alone is asked only where a section seems to cut: not kept
    let inputs: Option<SectionInputs> = if trial > 0.0 || from_near {
        None
    } else {
        let guess = near.as_ref().map(|g| {
            let [a, b] = [g.uv_pos(SrfIndex::First), g.uv_pos(SrfIndex::Second)];
            [a.x.to_bits(), a.y.to_bits(), b.x.to_bits(), b.y.to_bits()]
        });
        let base = solver.base();
        let surfaces = [
            base.surface(0)?.map(|s| s.key),
            base.surface(1)?.map(|s| s.key),
        ];
        Some((
            base.edgeuse(0)?,
            surfaces,
            t.to_bits(),
            own.to_bits(),
            guess,
        ))
    };
    let cached = inputs.and_then(|key| cache.sections.get(&key).cloned());
    let solved = if let Some(found) = cached {
        Ok(found)
    } else {
        let solved = section_points(k, target, solver, edge_curve, t, near.as_ref(), from_near);
        if let (Some(key), Ok(found)) = (inputs, &solved) {
            cache.sections.insert(key, found.clone());
        }
        solved
    };
    // on the faces the ball rests on there, at the radius tried
    let evaluated = solved.and_then(|own_section| {
        let known = inputs.and_then(|key| cache.settled.get(&key).cloned());
        let section = if let Some(section) = known {
            section
        } else {
            let own_section = own_section.as_ref();
            let section = station_section(k, target, cache, solver, edge_curve, t, own_section)?;
            if let Some(key) = inputs {
                cache.settled.insert(key, section.clone());
            }
            section
        };
        Ok((own_section, section))
    });
    if trial > 0.0 {
        // the solver's own radius back, whatever the solve did
        let _ = set_ball_radius(solver, own);
    }
    let (own_section, section) = evaluated?;
    if let Some((pnt, _)) = own_section {
        *near = Some(pnt);
    }
    let Some(StationSection {
        at: [centre, rail1, rail2],
        beyond,
        rests,
    }) = section
    else {
        return Ok(out);
    };
    out.found = true;
    out.at = Some([centre, rail1, rail2]);
    out.rests = rests;
    let p = edge_curve.evaluate_point(k, t)?;
    out.setback = p.distance(rail1);
    out.reach = p.distance(centre);
    out.keeps = match judge {
        Judge::KeepsMaterial(crossings) => {
            keeps_material_behind(k, target, &*cache, centre, [rail1, rail2], chord, crossings)?
        }
        Judge::StaysInside(faces) => {
            let rails = [rail1, rail2];
            !section_breaks_through(k, target, &*cache, centre, rails, chord, faces, &beyond)?
        }
    };
    Ok(out)
}

/// How many smooth edges a contact is followed over from the solver's own face
/// ([`station_section`]): as many as the roll-over's candidates look over
/// (`tangent_rollover::sides_wholly_off`), a face beyond that is itself a sliver among them.
const SMOOTH_EDGES_OVER: usize = 2;

/// A pair of supports [`station_section`] tries: on each side the face beyond the solver's own,
/// with whether its normal is opposite the own face's, and how many smooth edges it lies over;
/// `None` for the own face.
type Supports = [Option<(Rollover, usize)>; 2];

/// Not the fork's (tangency-labs/solidcraft#37708): the section the band has at the edge's `t`,
/// from `own`, the one solved there on the solver's own two surfaces.
///
/// The solver's surfaces run on past their faces, so a ball solved on them can touch one where
/// its face is no more: past a smooth edge, where the part's boundary goes on as the face
/// beyond. The round has no such ball. Along the mitre of two rounds of a drafted box's top
/// edges a smaller ball rests on the two flat walls near the mitre's lower end, while the ball
/// on the two rounds' cylinders lies under them, down to below the part's foot. So where a
/// contact leaves its face over a smooth edge ([`leaves_over`]), the ball is solved on the face
/// beyond, over up to [`SMOOTH_EDGES_OVER`] smooth edges, nearest first, and the section is the
/// one whose two contacts both lie on the faces it is solved on. The same where the solver's
/// own surfaces have no ball there at all.
///
/// A contact past a sharp edge has no face beyond: the blend runs off its face there and is
/// built on the face's extension, so the section on it stays the band's; where only one side has
/// such a contact, the other one's is still followed over its smooth edge. With no ball whose
/// contacts lie better than `own`'s, the section is `own`'s.
///
/// A chamfer keeps the section on its own faces: past a smooth edge it is held by its setbacks along
/// the faces, not by a ball.
///
/// The solver is as before after.
///
/// # Errors
/// Those of the topology queries; [`SolidError::Unported`] and a cancellation from the solves.
fn station_section(
    k: &Kernel,
    target: &mut Brep,
    cache: &mut BandCutCache,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    own: Option<&OwnSection>,
) -> Result<Option<StationSection>> {
    let on_own_faces = own.map(|&(_, at)| StationSection {
        at,
        beyond: BTreeSet::new(),
        rests: None,
    });
    if !rolls_a_round(solver) {
        return Ok(on_own_faces);
    }
    let mut faces = [None; 2];
    let mut over: [Vec<Rollover>; 2] = [Vec::new(), Vec::new()];
    for (rail, (face, over)) in faces.iter_mut().zip(over.iter_mut()).enumerate() {
        *face = support_face(solver, rail)?;
        if let Some(face) = *face {
            *over = beyond_smooth_edges(k, target, cache, solver, face)?;
        }
    }
    if over.iter().all(Vec::is_empty) {
        return Ok(on_own_faces);
    }
    // the contacts on their faces: a side whose support is no face's surface is taken as it is
    let mut on = [false; 2];
    if let Some((pnt, _)) = own {
        on = contacts_on_faces(k, target, cache, solver, faces, pnt)?;
        let mut offsets = [f64::NAN; 2];
        for (rail, offset) in offsets.iter_mut().enumerate() {
            if let Some(slot) = solver.base().surface(rail)? {
                *offset = slot.surface.offset_distance();
            }
        }
        // a solve that stopped short of a ball (the surfaces have none there) has no contacts to
        // follow: any smooth edge may be the one
        if is_ball_at(k, target, solver, &offsets, [true; 2], edge_curve, t, pnt)? {
            for (rail, over) in over.iter_mut().enumerate() {
                if let (Some(false), Some(Some(face))) = (on.get(rail), faces.get(rail)) {
                    let left =
                        leaves_over(k, target, cache, solver, edge_curve, t, rail, *face, pnt)?;
                    over.retain(|roll| left.contains(&roll.edge));
                }
            }
        }
        if on
            .iter()
            .zip(&over)
            .all(|(&on, over)| on || over.is_empty())
        {
            return Ok(on_own_faces);
        }
    }
    // the solves set the solver's trace state and its surfaces: put back after
    let saved = solver.base().clone();
    let found = section_beyond(
        k, target, cache, solver, edge_curve, t, own, faces, &over, on, &saved,
    );
    *solver.base_mut() = saved;
    Ok(found?.or(on_own_faces))
}

/// [`station_section`]'s search over the faces beyond: `faces` the solver's own faces, `over`
/// the faces beyond their smooth edges, `on` whether `own`'s contacts lie on `faces`, `saved` the
/// solver as it was. It leaves the solver on the last supports tried.
///
/// # Errors
/// As [`station_section`].
#[allow(clippy::too_many_arguments)]
fn section_beyond(
    k: &Kernel,
    target: &mut Brep,
    cache: &mut BandCutCache,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    own: Option<&OwnSection>,
    faces: [Option<FaceId>; 2],
    over: &[Vec<Rollover>; 2],
    on: [bool; 2],
    saved: &crate::blend::fillet_solver::p1::FilletSolver,
) -> Result<Option<StationSection>> {
    let pv = edge_curve.evaluate(k, t, 1, true, false)?;
    let (Some(&point), Some(&tangent)) = (pv.first(), pv.get(1)) else {
        return Ok(None);
    };
    if !(tangent.length() > EFF_ZERO) {
        return Ok(None);
    }
    let normal = tangent.unitize()?;
    let offsets = [0_usize, 1].map(|rail| {
        let slot = saved.surface(rail).ok().flatten();
        slot.map_or(f64::NAN, |s| s.surface.offset_distance())
    });
    // the ball's centre is on the station's plane, so its contact is within the radius of it: a
    // face farther from the plane holds none
    let reach = offsets.iter().fold(0.0, |m, o| smos_max(m, o.abs())) + target.tolerance();
    let near_plane = |cache: &BandCutCache, face: FaceId| {
        let bbox = cache.faces.iter().find(|f| f.id == face);
        bbox.and_then(|f| f.bbox.as_ref())
            .is_none_or(|b| b.distance_to_plane(point, normal).abs() <= reach)
    };
    let face_of = |supports: &Supports, rail: usize| -> Option<FaceId> {
        let beyond = supports.get(rail).copied().flatten();
        beyond.map_or_else(
            || faces.get(rail).copied().flatten(),
            |(roll, _)| Some(roll.face),
        )
    };
    // each side's own face and those over one smooth edge, where its contact may be past one
    let one_over: [Vec<Option<(Rollover, usize)>>; 2] = [0_usize, 1].map(|rail| {
        let mut out = vec![None];
        if on.get(rail) == Some(&false) {
            let over = over.get(rail).map_or(&[][..], Vec::as_slice);
            let near = over.iter().filter(|r| near_plane(cache, r.face));
            out.extend(near.map(|&r| Some((r, 1))));
        }
        out
    });
    let [first, second] = &one_over;
    let mut tries: Vec<Supports> = Vec::new();
    for &a in first {
        tries.extend(second.iter().map(|&b| [a, b]));
    }
    // fewest smooth edges first; the first is the own faces, solved already
    let edges_over = |s: &Supports| s.iter().flatten().map(|(_, n)| n).sum::<usize>();
    tries.sort_by_key(edges_over);
    let mut tried: BTreeSet<[Option<FaceId>; 2]> = BTreeSet::new();
    tried.insert(faces);
    // how many contacts lie on their faces: a section must better `own`'s, and with no `own`
    // have both
    let mut most = if own.is_some() {
        on.iter().filter(|&&on| on).count()
    } else {
        1
    };
    let mut best = None;
    let mut next = 1;
    while let Some(supports) = tries.get(next).copied() {
        next += 1;
        k.check_cancelled(OP)?;
        let pair = [face_of(&supports, 0), face_of(&supports, 1)];
        if !tried.insert(pair) {
            continue;
        }
        let solved = probe(rolled_section(
            k, target, cache, solver, edge_curve, t, &offsets, supports, pair, saved,
        ))?;
        let Some((at, on)) = solved.flatten() else {
            continue;
        };
        let rolled = supports.each_ref().map(Option::is_some);
        let count = on.iter().filter(|&&on| on).count();
        if count > most && on.iter().zip(&rolled).all(|(&on, &rolled)| on || !rolled) {
            most = count;
            let mut beyond = pair;
            for (face, rolled) in beyond.iter_mut().zip(rolled) {
                *face = face.filter(|_| rolled);
            }
            let rests = match pair {
                [Some(a), Some(b)] => Some([a, b]),
                _ => None,
            };
            best = Some((at, beyond, rests));
            if count == 2 {
                break;
            }
        }
        // a contact past a smooth edge of the face it is solved on now
        for rail in 0..2 {
            if on.get(rail) == Some(&true) {
                continue;
            }
            let support = supports.get(rail).copied().flatten();
            let (further, turned, n) = match support {
                None => (over.get(rail).cloned().unwrap_or_default(), false, 0),
                Some((_, n)) if n >= SMOOTH_EDGES_OVER => continue,
                Some((roll, n)) => (
                    beyond_smooth_edges(k, target, cache, solver, roll.face)?,
                    roll.opposite_normals,
                    n,
                ),
            };
            for roll in further {
                if !near_plane(cache, roll.face) {
                    continue;
                }
                let mut to = supports;
                if let Some(side) = to.get_mut(rail) {
                    let opposite_normals = roll.opposite_normals != turned;
                    let roll = Rollover {
                        opposite_normals,
                        ..roll
                    };
                    *side = Some((roll, n + 1));
                }
                tries.push(to);
            }
        }
    }
    let Some((at, faces, rests)) = best else {
        return Ok(None);
    };
    let beyond = faces_reached(target, faces.into_iter().flatten())?;
    Ok(Some(StationSection { at, beyond, rests }))
}

/// `faces` and every face sharing an edge with one.
///
/// # Errors
/// Those of the topology queries.
fn faces_reached(
    target: &Brep,
    faces: impl IntoIterator<Item = FaceId>,
) -> Result<BTreeSet<FaceId>> {
    let mut out = BTreeSet::new();
    for f in faces {
        out.insert(f);
        for e in face::p4::edges(target, f, None, false, None)? {
            out.extend(edge::faces(target, e, None)?);
        }
    }
    Ok(out)
}

/// The even steps from the edge to a contact in which [`leaves_over`] looks for where it leaves
/// the face, and the bisection steps then.
const LEAVING_STEPS: usize = 16;

/// The edges of `face` over which rail `rail`'s contact of `section`, off the face, left it: the
/// nearest to where the way from the edge's point at `t` to the contact, straight in the surface's
/// parameters, first goes off the face (more than one where it does so at a vertex). None where the
/// edge's point is not found on the surface.
///
/// # Errors
/// Those of the drop, the evaluations, the classifications and the distances.
#[allow(clippy::too_many_arguments)]
fn leaves_over(
    k: &Kernel,
    target: &mut Brep,
    cache: &BandCutCache,
    solver: &SolverObject,
    edge_curve: &Curve,
    t: f64,
    rail: usize,
    face: FaceId,
    section: &TsectPnt,
) -> Result<Vec<EdgeId>> {
    let (Some(slot), Some(on)) = (
        solver.base().surface(rail)?,
        cache.faces.iter().find(|f| f.id == face),
    ) else {
        return Ok(Vec::new());
    };
    let point = edge_curve.evaluate_point(k, t)?;
    let dropped =
        on.surface
            .drop_point::<NoObject>(k, point, &on.domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(Vec::new());
    }
    let offset = &slot.surface.surface;
    let start = dropped.result_uv;
    let end = offset.evaluated_uv(k, section.uv_pos(side_of(rail)))?;
    // round a closed surface the short way
    let [periodic_u, periodic_v] = offset.is_periodic();
    let (min, max) = (on.domain.min(), on.domain.max());
    let step = |from: f64, to: f64, turn: f64, periodic: bool| {
        let d = to - from;
        if periodic && d.abs() > 0.5 * turn {
            d - turn * d.signum()
        } else {
            d
        }
    };
    let du = step(start.x, end.x, max.x - min.x, periodic_u != 0);
    let dv = step(start.y, end.y, max.y - min.y, periodic_v != 0);
    let wrapped = |v: f64, lo: f64, hi: f64, periodic: bool| {
        if periodic && v < lo {
            v + (hi - lo)
        } else if periodic && v > hi {
            v - (hi - lo)
        } else {
            v
        }
    };
    let way = |s: f64| {
        Point2::new(
            wrapped(start.x + s * du, min.x, max.x, periodic_u != 0),
            wrapped(start.y + s * dv, min.y, max.y, periodic_v != 0),
        )
    };
    let (mut inside, mut outside) = (0.0, 1.0);
    for i in 1..LEAVING_STEPS {
        let s = i as f64 / LEAVING_STEPS as f64;
        if uv_on_face(k, target, cache, face, way(s))? {
            inside = s;
        } else {
            outside = s;
            break;
        }
    }
    for _ in 0..BISECTIONS {
        let s = 0.5 * (inside + outside);
        if uv_on_face(k, target, cache, face, way(s))? {
            inside = s;
        } else {
            outside = s;
        }
    }
    let left = on.surface.evaluate_point(k, way(inside))?;
    let own = match solver.base().edgeuse(0)? {
        Some(u) => eu::edge(target, u)?,
        None => None,
    };
    let mut away: Vec<(EdgeId, f64)> = Vec::new();
    for e in face::p4::edges(target, face, None, false, None)? {
        if Some(e) == own {
            continue;
        }
        if let Some(c) = crate::query::edge::closest_point(k, target, e, left)? {
            away.push((e, c.distance));
        }
    }
    let nearest = away.iter().fold(f64::INFINITY, |m, &(_, d)| m.min(d));
    let zone = brep_zone_tol_3d(k, target, SmallTopoType::default());
    away.retain(|&(_, d)| d <= nearest + zone);
    Ok(away.into_iter().map(|(e, _)| e).collect())
}

/// A section found at a station.
#[derive(Debug, Clone, Copy)]
struct FoundSection {
    /// The edge's parameter.
    t: f64,
    /// The ball's centre and its rails.
    at: [Point3; 3],
    /// The two faces the ball rests on: one past a smooth edge ([`station_section`]), or both of
    /// the edge's own where they are planes and the band's events are not known.
    rests: Option<[FaceId; 2]>,
}

/// How small a step of the section, against the ball's radius, [`thin_stations`] follows a face
/// down to: a hollow behind the wall that the band crosses for longer than two of them is met.
const THIN: f64 = 5.0e-4;

/// Not the fork's (tangency-labs/solidcraft#37708): the first station between those of `found`
/// (in the parameter's order) whose section breaks through a face that none of them meets: a slot
/// behind the wall can be thinner than the way the ball goes from one station to the next.
///
/// For each face that could be broken through (`faces.decides`) and each two neighbouring stations,
/// the stretch between them is halved until the face is certainly clear of all of its sections, or
/// one breaks through, or the sections at its ends and in its middle all meet the face (they meet
/// it alike, and are judged), or the ball rests on the face at all three (it touches the band all along
/// there, and the blend reaches it), or it moves the section by no more than [`THIN`] of the ball's
/// radius.
/// The face is clear of a stretch where no piece of the middle section's arc comes nearer to it than
/// half the piece and the farthest the section moves in the stretch ([`face_beyond`]); a piece not
/// clear is halved down to that movement.
///
/// A middle section more than [`FOREIGN_REACH`] times as far from those at the ends as they are from
/// each other, and a radius more, is another solution of the station's plane, not the band's ([`leave_foreign_sections_unjudged`]), and is not judged.
///
/// # Errors
/// Those of the sections' judgements; [`SolidError::Unported`] and a cancellation from the solves.
#[allow(clippy::too_many_arguments)]
fn thin_stations(
    k: &Kernel,
    target: &mut Brep,
    cache: &mut BandCutCache,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    chord: bool,
    own: f64,
    faces: &ThroughFaces,
    found: &[FoundSection],
) -> Result<Option<f64>> {
    let tol = target.tolerance();
    let thin = smos_max(THIN * own, tol);
    let moved = |a: &[Point3; 3], b: &[Point3; 3]| {
        a.iter()
            .zip(b)
            .fold(0.0, |m, (&p, &q)| smos_max(m, p.distance(q)))
    };
    // the faces a section's ball rests on: the solver's own where it names no others
    let supports = [support_face(solver, 0)?, support_face(solver, 1)?];
    let rests_on = |s: &FoundSection, face: FaceId| {
        s.rests
            .map_or(supports, |on| on.map(Some))
            .contains(&Some(face))
    };
    let mut solved: BTreeMap<u64, Option<StationSection>> = BTreeMap::new();
    let mut broken: BTreeMap<u64, bool> = BTreeMap::new();
    let deciding: Vec<usize> = cache
        .faces
        .iter()
        .enumerate()
        .filter(|(_, f)| faces.decides(f.id))
        .map(|(i, _)| i)
        .collect();
    for pair in found.windows(2) {
        let [first, last] = pair else {
            continue;
        };
        let hull = box_of_balls([first, last], own);
        for &index in &deciding {
            let Some(face) = cache.faces.get(index) else {
                continue;
            };
            let id = face.id;
            if face
                .bbox
                .as_ref()
                .is_some_and(|b| b.are_disjoint(&hull, tol))
            {
                continue;
            }
            // clear of the whole stretch as seen from its end: no section to solve
            let far = 1.25 * moved(&first.at, &last.at);
            if clear_of_face(k, target, cache, index, &first.at, chord, far, thin)? {
                continue;
            }
            let mut stretches = vec![(*first, *last)];
            while let Some((from, to)) = stretches.pop() {
                k.check_cancelled(OP)?;
                let t = 0.5 * (from.t + to.t);
                if !(t > from.t && t < to.t) {
                    continue;
                }
                let known = solved.get(&t.to_bits()).cloned();
                let section = if let Some(section) = known {
                    section
                } else {
                    // (a solve that fails here finds nothing, and refuses nothing)
                    let here = probe(section_points(
                        k, target, solver, edge_curve, t, None, false,
                    ))?
                    .flatten();
                    let here = here.as_ref();
                    let section = station_section(k, target, cache, solver, edge_curve, t, here)?;
                    solved.insert(t.to_bits(), section.clone());
                    section
                };
                let Some(section) = section else {
                    continue;
                };
                let at = section.at;
                let (before, after) = (moved(&at, &from.at), moved(&at, &to.at));
                if smos_max(before, after) > FOREIGN_REACH * moved(&from.at, &to.at) + own {
                    continue;
                }
                let middle = FoundSection {
                    t,
                    at,
                    rests: section.rests,
                };
                if [&from, &middle, &to].iter().all(|s| rests_on(s, id)) {
                    continue;
                }
                // a quarter more than to the stretch's ends, as the section turns on the way
                let step = 1.25 * smos_max(before, after);
                if clear_of_face(k, target, cache, index, &at, chord, step, thin)? {
                    continue;
                }
                let [centre, rail1, rail2] = at;
                let rails = [rail1, rail2];
                let known = broken.get(&t.to_bits()).copied();
                let breaks = if let Some(breaks) = known {
                    breaks
                } else {
                    let beyond = &section.beyond;
                    let breaks = section_breaks_through(
                        k, target, cache, centre, rails, chord, faces, beyond,
                    )?;
                    broken.insert(t.to_bits(), breaks);
                    breaks
                };
                if breaks {
                    return Ok(Some(t));
                }
                if step <= thin {
                    continue;
                }
                let mut alike = true;
                for at in [&at, &from.at, &to.at] {
                    alike = alike && meets_face(k, target, cache, faces, id, at, chord)?;
                }
                if !alike {
                    stretches.push((from, middle));
                    stretches.push((middle, to));
                }
            }
        }
    }
    Ok(None)
}

/// The box of the balls of radius `own` of `sections`, which holds their arcs.
fn box_of_balls<'a>(sections: impl IntoIterator<Item = &'a FoundSection>, own: f64) -> Extent3d {
    let (lo, hi) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut out = Extent3d {
        min: Point3::new(hi, hi, hi),
        max: Point3::new(lo, lo, lo),
    };
    for section in sections {
        let [c, _, _] = section.at;
        let (min, max) = (out.min, out.max);
        out.min = Point3::new(
            min.x.min(c.x - own),
            min.y.min(c.y - own),
            min.z.min(c.z - own),
        );
        out.max = Point3::new(
            max.x.max(c.x + own),
            max.y.max(c.y + own),
            max.z.max(c.z + own),
        );
    }
    out
}

/// A lower bound of the distance from `p` to the face at `index` of the cache, exact enough to
/// tell a face farther than `want`: the distance to its box; where that is no more than `want`, for
/// a plane face the distance to the face itself (to its plane where the foot lies on the face, else
/// to its nearest edge), for any other the certified bound over its surface.
///
/// # Errors
/// Those of the classification and the edges' distances.
fn face_beyond(
    k: &Kernel,
    target: &mut Brep,
    cache: &BandCutCache,
    index: usize,
    p: Point3,
    want: f64,
) -> Result<f64> {
    let Some(face) = cache.faces.get(index) else {
        return Ok(0.0);
    };
    let mut least = 0.0;
    if let Some(b) = &face.bbox {
        let out = |x: f64, lo: f64, hi: f64| smos_max(0.0, smos_max(lo - x, x - hi));
        least = Vec3::new(
            out(p.x, b.min.x, b.max.x),
            out(p.y, b.min.y, b.max.y),
            out(p.z, b.min.z, b.max.z),
        )
        .length();
    }
    if least > want {
        return Ok(least);
    }
    let SurfaceKind::Plane(plane) = face.surface.kind() else {
        // a bound that fails tells nothing
        let bound =
            crate::query::distance_bound::face_distance_lower_bound(k, target, face.id, p, want);
        return Ok(bound.map_or(least, |bound| smos_max(least, bound)));
    };
    let (origin, normal, _) = plane.is_planar();
    let Some((_, normal)) = normal.length_and_unit() else {
        return Ok(least);
    };
    let off_plane = normal.dot(p - origin).abs();
    if off_plane > want
        || uv_on_face(
            k,
            target,
            cache,
            face.id,
            plane.project_point_to_uv_domain(p),
        )?
    {
        return Ok(smos_max(least, off_plane));
    }
    let mut nearest = f64::INFINITY;
    for e in face::p4::edges(target, face.id, None, false, None)? {
        match crate::query::edge::closest_point(k, target, e, p)? {
            Some(c) => nearest = nearest.min(c.distance),
            None => return Ok(smos_max(least, off_plane)),
        }
    }
    Ok(if nearest.is_finite() {
        nearest
    } else {
        off_plane
    })
}

/// Whether the face at `index` of the cache is clear of the section `at` (the ball's arc, or its
/// `chord`) and of every section within `step` of it. A piece of the section no longer than `step`
/// or `thin` that is not clear leaves it undecided: `false`.
///
/// # Errors
/// Those of [`face_beyond`] and a cancellation.
#[allow(clippy::too_many_arguments)]
fn clear_of_face(
    k: &Kernel,
    target: &mut Brep,
    cache: &BandCutCache,
    index: usize,
    at: &[Point3; 3],
    chord: bool,
    step: f64,
    thin: f64,
) -> Result<bool> {
    let [centre, rail1, rail2] = *at;
    let (a, b) = (rail1 - centre, rail2 - centre);
    let rho = a.length();
    let across = b - a * (a.dot(b) / a.dot(a));
    let Some((_, e2)) = across.length_and_unit() else {
        return Ok(true); // rails opposite or together: no section
    };
    let e1 = a / rho;
    let turn = det::atan2(b.dot(e2), b.dot(e1));
    let long = if chord {
        rail1.distance(rail2)
    } else {
        rho * turn
    };
    let point = |s: f64| {
        if chord {
            rail1 + (rail2 - rail1) * s
        } else {
            centre + (e1 * det::cos(turn * s) + e2 * det::sin(turn * s)) * rho
        }
    };
    let least = smos_max(step, thin);
    let mut pieces = vec![(0.0_f64, 1.0_f64)];
    while let Some((lo, hi)) = pieces.pop() {
        k.check_cancelled(OP)?;
        let middle = 0.5 * (lo + hi);
        let half = 0.5 * (hi - lo) * long;
        let want = half + step;
        if face_beyond(k, target, cache, index, point(middle), want)? > want {
            continue;
        }
        if half <= least {
            return Ok(false);
        }
        pieces.push((lo, middle));
        pieces.push((middle, hi));
    }
    Ok(true)
}

/// Whether the section `at` meets `face`.
///
/// # Errors
/// Those of the intersection and the classification.
fn meets_face(
    k: &Kernel,
    target: &mut Brep,
    cache: &BandCutCache,
    faces: &ThroughFaces,
    face: FaceId,
    at: &[Point3; 3],
    chord: bool,
) -> Result<bool> {
    let [centre, rail1, rail2] = *at;
    let Some((section, _)) = section_curve(k, centre, [rail1, rail2], chord)? else {
        return Ok(false);
    };
    let zone = brep_zone_tol_3d(k, target, SmallTopoType::default());
    let Some((order, face)) = cache.faces.iter().enumerate().find(|(_, f)| f.id == face) else {
        return Ok(false);
    };
    let mut meets = Vec::new();
    section_meets(
        k,
        target,
        cache,
        &section,
        [rail1, rail2],
        zone,
        faces,
        &BTreeSet::new(),
        order,
        face,
        &mut meets,
    )?;
    Ok(!meets.is_empty())
}

/// Not the fork's (tangency-labs/solidcraft#37708): [`band_breaks_through_the_part_cached`]'s
/// judgement of the runs of `found` (each station's parameter, its section and the faces its ball
/// rests on past a smooth edge) that rest on two planes.
///
/// There the ball rolls straight on along the line the two planes meet in: the band is one section
/// moved along it, whatever the edge does. The edge's own stations fall on it unevenly, and a slot
/// behind the corner can lie between two of them. So the run is judged as the band of a straight
/// edge is, along that line, at as many even steps and inside each stretch between the places where
/// it crosses the edges of the part's that are lines, or meets or leaves a face that could be
/// broken through ([`Band::extra_stations`]): from the farthest of its balls either way, and on
/// to where the ball's contacts leave the two faces toward the station next to the run. The limit
/// at a crossing section is found as at an edge's station; a smaller ball at the same place on
/// the line is this one shrunk toward the line.
///
/// # Errors
/// Those of the topology queries, the classifications and the intersections.
fn resting_bands_cut(
    k: &Kernel,
    target: &mut Brep,
    cache: &BandCutCache,
    faces: &mut ThroughFaces,
    chord: bool,
    found: &[FoundSection],
) -> Result<Option<BandCut>> {
    // the fills are known along the edge's own band only
    faces.usable.clear();
    faces.usable.resize(faces.fills.len(), false);
    let tol = target.tolerance();
    let mut out: Option<BandCut> = None;
    let mut next = 0;
    while let Some(&FoundSection {
        at: [centre, rail1, rail2],
        rests,
        ..
    }) = found.get(next)
    {
        let from = next;
        while found.get(next).is_some_and(|s| s.rests == rests) {
            next += 1;
        }
        let Some(on) = rests else {
            continue;
        };
        let planar = |f: &FaceId| {
            let face = cache.faces.iter().find(|c| c.id == *f);
            face.is_some_and(|c| matches!(c.surface.kind(), SurfaceKind::Plane(_)))
        };
        let own = centre.distance(rail1);
        let Some((_, dir)) = (rail1 - centre).cross(rail2 - centre).length_and_unit() else {
            continue;
        };
        if !(on.iter().all(planar) && own > tol) {
            continue;
        }
        let along = |s: &FoundSection| {
            let [c, _, _] = s.at;
            (c - centre).dot(dir)
        };
        let run = found.get(from..next).unwrap_or_default();
        let (mut lo, mut hi) = (0.0_f64, 0.0_f64);
        for s in run.iter().map(along) {
            (lo, hi) = (lo.min(s), hi.max(s));
        }
        let before = from.checked_sub(1).and_then(|i| found.get(i));
        for (last, beside) in [(run.first(), before), (run.last(), found.get(next))] {
            let (Some(last), Some(beside)) = (last, beside) else {
                continue;
            };
            let (mut inside, mut outside) = (along(last), along(beside));
            for _ in 0..BISECTIONS {
                let s = 0.5 * (inside + outside);
                let mut rests_there = true;
                for (&face, rail) in on.iter().zip([rail1, rail2]) {
                    rests_there = rests_there && point_on(k, target, cache, face, rail + dir * s)?;
                }
                if rests_there {
                    inside = s;
                } else {
                    outside = s;
                }
            }
            (lo, hi) = (lo.min(inside), hi.max(inside));
        }
        let Some(band) = Band::new(centre, [rail1, rail2], chord, centre, dir, [lo, hi]) else {
            continue;
        };
        let reached = faces_reached(target, on)?;
        let met = cache.faces.iter().any(|f| {
            faces.decides(f.id)
                && !reached.contains(&f.id)
                && !f.bbox.as_ref().is_some_and(|b| band.misses(b, tol))
        });
        if !met {
            continue;
        }
        let (u1, u2) = ((rail1 - centre) / own, (rail2 - centre) / own);
        let crease = centre + (u1 + u2) * (own / (1.0 + u1.dot(u2)));
        for s in band.stretch_stations(k, cache, faces, tol)? {
            k.check_cancelled(OP)?;
            let mut stays = |radius: f64| -> Result<bool> {
                let at = |p: Point3| crease + (p - crease) * (radius / own) + dir * s;
                let rails = [at(rail1), at(rail2)];
                let broken = section_breaks_through(
                    k,
                    target,
                    cache,
                    at(centre),
                    rails,
                    chord,
                    faces,
                    &reached,
                )?;
                Ok(!broken)
            };
            // a section that stays inside at the least radius so far cannot lower it
            if stays(own)? || out.is_some_and(|c| c.radius <= 0.0) {
                continue;
            }
            if let Some(least) = out {
                if stays(least.radius)? {
                    continue;
                }
            }
            let (mut fits, mut breaks) = (0.0, own);
            let mut radius = 0.5 * own;
            while radius > 1.0e-6 * own {
                if stays(radius)? {
                    fits = radius;
                    break;
                }
                breaks = radius;
                radius *= 0.5;
            }
            if fits > 0.0 {
                for _ in 0..BISECTIONS {
                    let radius = 0.5 * (fits + breaks);
                    if stays(radius)? {
                        fits = radius;
                    } else {
                        breaks = radius;
                    }
                }
            }
            if out.is_none_or(|c| fits < c.radius) {
                out = Some(BandCut {
                    radius: fits,
                    setback: crease.distance(rail1) * (fits / own),
                });
            }
        }
    }
    Ok(out)
}

/// The ball's section at the edge's `t` on `supports` (their faces `pair`), from the solver as
/// `saved`: its centre and rails, and whether each contact lies on its face. `None` where the
/// solve finds none, what it finds is not the ball there ([`is_ball_at`]), or a face beyond
/// curves tighter than the ball, which cannot rest on it ([`BallCheck::NotEnclosed`]).
///
/// # Errors
/// Those of the surfaces, the solve and the classifications.
#[allow(clippy::too_many_arguments)]
fn rolled_section(
    k: &Kernel,
    target: &mut Brep,
    cache: &BandCutCache,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    offsets: &[f64; 2],
    supports: Supports,
    pair: [Option<FaceId>; 2],
    saved: &crate::blend::fillet_solver::p1::FilletSolver,
) -> Result<Option<([Point3; 3], [bool; 2])>> {
    *solver.base_mut() = saved.clone();
    for (rail, support) in supports.into_iter().enumerate() {
        let Some((roll, _)) = support else {
            continue;
        };
        let Some(surface) = face::p2::surface(target, roll.face)? else {
            return Ok(None);
        };
        let surface = surface.clone_for_evaluation()?;
        roll_solver_surface(k, solver.base_mut(), rail, &surface, roll, None)?;
    }
    let Some((pnt, at)) = section_points(k, target, solver, edge_curve, t, None, false)? else {
        return Ok(None);
    };
    if !is_ball_at(k, target, solver, offsets, [true; 2], edge_curve, t, &pnt)?
        || judge_ball_at(k, solver, &pnt)?.check == BallCheck::NotEnclosed
    {
        return Ok(None);
    }
    let on = contacts_on_faces(k, target, cache, solver, pair, &pnt)?;
    Ok(Some((at, on)))
}

/// The faces the solver's ball rolls on where both are planes.
///
/// # Errors
/// Those of the solver's and the faces' surface lookups.
fn own_planes(target: &Brep, solver: &SolverObject) -> Result<Option<[FaceId; 2]>> {
    let (Some(a), Some(b)) = (support_face(solver, 0)?, support_face(solver, 1)?) else {
        return Ok(None);
    };
    for f in [a, b] {
        let planar = face::p2::surface(target, f)?
            .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
        if !planar {
            return Ok(None);
        }
    }
    Ok(Some([a, b]))
}

/// The sections at the ends of the edge (the stations are the middles of its steps), each taken
/// only where its ball lies near that of the station of `found` nearest it, as in [`thin_stations`]:
/// a solve at a corner of the part can find another ball.
///
/// # Errors
/// Those of the solves.
fn edge_end_sections(
    k: &Kernel,
    target: &mut Brep,
    cache: &mut BandCutCache,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    ivl: &Extent1d,
    found: &[FoundSection],
) -> Result<Vec<FoundSection>> {
    let mut out = Vec::new();
    let (first, second) = (found.first(), found.get(1));
    let (last, before) = (found.last(), found.iter().rev().nth(1));
    for (t, near, next) in [(ivl.min(), first, second), (ivl.max(), last, before)] {
        let (Some(near), Some(next)) = (near, next) else {
            continue;
        };
        let here = probe(section_points(
            k, target, solver, edge_curve, t, None, false,
        ))?
        .flatten();
        let section = station_section(k, target, cache, solver, edge_curve, t, here.as_ref())?;
        let Some(section) = section else {
            continue;
        };
        let [c, _, _] = section.at;
        let ([n, rail, _], [m, _, _]) = (near.at, next.at);
        if c.distance(n) <= FOREIGN_REACH * n.distance(m) + n.distance(rail) {
            out.push(FoundSection {
                t,
                at: section.at,
                rests: section.rests,
            });
        }
    }
    Ok(out)
}

/// Whether the solver's section is the ball's arc, not a chamfer's chord.
fn rolls_a_round(solver: &SolverObject) -> bool {
    solver.base().fsg.as_ref().is_some_and(|fsg| {
        fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular
    })
}

/// The face whose surface the solver's rail `rail` rolls on; `None` where it rolls on another
/// surface (a sharp edge's pipe, [`FilletSolver::rolled_edges`], or a free one).
///
/// [`FilletSolver::rolled_edges`]: crate::blend::fillet_solver::p1::FilletSolver::rolled_edges
///
/// # Errors
/// Those of the solver's surface lookup.
fn support_face(solver: &SolverObject, rail: usize) -> Result<Option<FaceId>> {
    let base = solver.base();
    if base.rolled_edges.get(rail).copied().flatten().is_some() {
        return Ok(None);
    }
    Ok(match base.surface(rail)?.map(|s| s.surface.base_id) {
        Some(SurfaceId::Face(face)) => Some(face),
        _ => None,
    })
}

/// The faces beyond the smooth edges of `face` but the solver's filleted edge.
///
/// # Errors
/// Those of the topology queries and of [`smooth_edges`].
fn beyond_smooth_edges(
    k: &Kernel,
    target: &mut Brep,
    cache: &mut BandCutCache,
    solver: &SolverObject,
    face: FaceId,
) -> Result<Vec<Rollover>> {
    let base = solver.base();
    let own = match base.edgeuse(0)? {
        Some(u) => eu::edge(target, u)?,
        None => None,
    };
    let Some(own) = own else {
        return Ok(Vec::new());
    };
    let tol = base.tangency_tolerance;
    let mut out = Vec::new();
    for &(e, opposite_normals) in smooth_edges(k, target, face, tol, own, &mut cache.smooth)?.iter()
    {
        if e == own {
            continue;
        }
        let beyond = edge::faces(target, e, None)?;
        if let Some(&beyond) = beyond.iter().find(|&&f| f != face) {
            out.push(Rollover {
                edge: e,
                face: beyond,
                opposite_normals,
                prismatic_beyond: false,
                onto_edge: false,
            });
        }
    }
    Ok(out)
}

/// Whether each contact of `section`, solved on the surfaces of `faces`, lies on its face or its
/// boundary; `true` on a side without a face.
///
/// # Errors
/// Those of the evaluations and the classifications.
fn contacts_on_faces(
    k: &Kernel,
    target: &mut Brep,
    cache: &BandCutCache,
    solver: &SolverObject,
    faces: [Option<FaceId>; 2],
    section: &TsectPnt,
) -> Result<[bool; 2]> {
    let mut on = [true; 2];
    for (rail, (on, face)) in on.iter_mut().zip(faces).enumerate() {
        let (Some(face), Some(slot)) = (face, solver.base().surface(rail)?) else {
            continue;
        };
        let uv = slot
            .surface
            .surface
            .evaluated_uv(k, section.uv_pos(side_of(rail)))?;
        *on = uv_on_face(k, target, cache, face, uv)?;
    }
    Ok(on)
}

/// Whether the point `uv` of `face`'s surface lies on the face or its boundary.
///
/// # Errors
/// Those of the classification.
fn uv_on_face(
    k: &Kernel,
    target: &mut Brep,
    cache: &BandCutCache,
    face: FaceId,
    uv: Point2,
) -> Result<bool> {
    let zone = brep_zone_tol_3d(k, target, SmallTopoType::default());
    let mut class = PointClassification::<EntityRef>::new(zone);
    cache.query.face_caches().point_classify(
        k,
        target,
        face,
        uv,
        &mut class,
        crate::query::face::p2::PointClassifyOptions {
            src_zone_tol_3d: zone,
            do_boundary_intersections: true,
            use_uv_classification: true,
            ..crate::query::face::p2::PointClassifyOptions::default()
        },
    )?;
    Ok(!off(class.point_class()))
}

/// What `keeps` judges at a section: material kept behind it (`sm_KeepsMaterialBehind`,
/// with the body's edges crossing the station's plane), or (WR-707, not the fork's) the
/// section not breaking through the part (`section_breaks_through`).
enum Judge<'a> {
    /// `sm_KeepsMaterialBehind` with these plane crossings.
    KeepsMaterial(&'a mut PlaneCrossings),
    /// `section_breaks_through` false, with these faces.
    StaysInside(&'a ThroughFaces),
}

/// The faces `section_breaks_through` tells apart (WR-707, not the fork's).
struct ThroughFaces {
    /// The faces at the blended edge's ends, which the corners trim: not judged.
    skip: BTreeSet<FaceId>,
    /// The blended faces and every face sharing an edge with one: the faces the blend
    /// reaches over the blended faces' boundaries, which it is trimmed to.
    reached: BTreeSet<FaceId>,
    /// The material the concave rounds of the same blend add ([`ConcaveFill`]).
    fills: Vec<ConcaveFill>,
    /// Which of `fills` count at the station being judged: those whose edge runs along the
    /// blended edge and whose span holds every stretch of the blended edge the station
    /// lies in where the section meets the part alike ([`Band::events`]).
    usable: Vec<bool>,
}

impl ThroughFaces {
    /// Whether a meet with face `f` can be what makes a section break through: a face that is
    /// judged and that the blend does not reach. A piece breaks through only between two
    /// judged meets that are not both on faces the blend reaches, so one of the two is on
    /// such a face.
    fn decides(&self, f: FaceId) -> bool {
        !self.skip.contains(&f) && !self.reached.contains(&f)
    }
}

/// A section's shape between its rails (`section_breaks_through`).
#[derive(Clone, Copy)]
enum SectionShape {
    /// The ball's arc: `centre + rho (cos θ e1 + sin θ e2)`, θ from 0 at the first rail
    /// up to the second (less than a half turn).
    Arc {
        /// The ball's centre.
        centre: Point3,
        /// Unit, towards the first rail.
        e1: Vec3,
        /// Unit, square to `e1` in the section's plane, towards the second rail.
        e2: Vec3,
        /// The ball's radius.
        rho: f64,
    },
    /// The chamfer's chord, straight between the rails.
    Chord,
}

/// Not the fork's (WR-707, #2299; the rig's `1668-fillet-both-sides-of-thin-wall-r7`): the
/// material a concave constant round of the same blend adds, along a straight edge between
/// two planes. Across the edge it is the round's section region: bounded by the two faces
/// from the edge out to the rails and by the ball's arc between them, so the points in the
/// hollow's corner (`(x - edge)·n_i >= 0`, `n_i` the face's normal out of the material,
/// from the rail to the ball's centre), on the edge's side of the lines from the centre
/// through the rails (`(x - centre)·u_i <= 0`, `u_i` from the edge to the rail along the
/// face), and outside the ball (at least its radius from the line of centres). Along the
/// edge it is that region swept between the edge's ends (a prism: both planes, and the
/// line of centres, run along the edge).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ConcaveFill {
    /// A point of the round's edge, where its section was solved.
    edge: Point3,
    /// The ball's centre in that section.
    centre: Point3,
    /// The ball's rails in that section, on the edge's two faces.
    rails: [Point3; 2],
    /// The edge's unit direction.
    dir: Vec3,
    /// The ball's radius.
    radius: f64,
    /// The edge's ends along `dir`, measured from `edge`.
    span: [f64; 2],
    /// The edge's two faces, which bound the hollow's corner the round fills.
    faces: [FaceId; 2],
}

/// The least of `a + b cos θ + c sin θ` over `θ` in `[t0, t1]` (`t1 - t0` under a turn):
/// at an end, or at the one angle where `b cos θ + c sin θ` is least, `-sqrt(b² + c²)`.
/// NaN where any of these is (so a comparison `least >= m` fails).
fn least_on_arc(a: f64, b: f64, c: f64, t0: f64, t1: f64) -> f64 {
    // the lesser, NaN where either is (`f64::min` drops a NaN operand)
    let lesser = |x: f64, y: f64| {
        if x.is_nan() || y.is_nan() {
            f64::NAN
        } else {
            x.min(y)
        }
    };
    let f = |t: f64| a + b * det::cos(t) + c * det::sin(t);
    let mut least = lesser(f(t0), f(t1));
    let at = det::atan2(-c, -b);
    let turn = 2.0 * std::f64::consts::PI;
    for t in [at - turn, at, at + turn] {
        if t > t0 && t < t1 {
            least = lesser(least, a - (b * b + c * c).sqrt());
        }
    }
    least
}

/// Not the fork's (WR-707): whether the hollow's corner a concave round fills is closed at
/// the round's end vertex `v`: the one face at `v` besides the round's two `blended` faces is
/// a plane square to the edge (`dir`, within `tol` over the section's size) that holds the
/// whole corner triangle, from `v` out along the two faces by the section's `legs`. Then the
/// round is trimmed square there, so it adds its whole section right up to `v`, and the face
/// bounds the part's material over the whole triangle, so the hollow's corner does not run on
/// past `v`. The triangle lies in the face where no edge of the face runs into its inside
/// (`tol` in from its sides) and its centroid classifies on the face; an edge that is not a
/// line, or a face that is not a plane, is no closure.
///
/// # Errors
/// Those of the topology queries, the evaluations and the classification.
fn capped(
    k: &Kernel,
    target: &mut Brep,
    v: VertexId,
    blended: [FaceId; 2],
    legs: [Vec3; 2],
    dir: Vec3,
    tol: f64,
) -> Result<bool> {
    let corner = vertex::point(target, v)?;
    let others: BTreeSet<FaceId> = vertex::faces(target, v)?
        .into_iter()
        .filter(|f| !blended.contains(f))
        .collect();
    let mut others = others.into_iter();
    let (Some(end), None) = (others.next(), others.next()) else {
        return Ok(false);
    };
    let [leg0, leg1] = legs;
    let triangle = [corner, corner + leg0, corner + leg1];
    let centroid = corner + (leg0 + leg1) / 3.0;
    let Some((normal, uv)) = face::p2::surface(target, end)?.and_then(|s| match s.kind() {
        SurfaceKind::Plane(plane) => Some((
            plane.evaluate_normal(),
            plane.project_point_to_uv_domain(centroid),
        )),
        _ => None,
    }) else {
        return Ok(false);
    };
    let Some((_, normal)) = normal.length_and_unit() else {
        return Ok(false);
    };
    let cos = normal.dot(dir);
    let off = (1.0 - cos * cos).max(0.0).sqrt();
    if !(off * (leg0.length() + leg1.length()) <= tol) {
        return Ok(false);
    }
    for e in face::p4::edges(target, end, None, false, None)? {
        let Some(curve) = edge::evaluation_curve(target, e)? else {
            return Ok(false);
        };
        if !matches!(curve.kind(), CurveKind::Line(_)) {
            return Ok(false);
        }
        let ivl = edge::interval(target, e)?;
        let (p, q) = (
            curve.evaluate_point(k, ivl.min())?,
            curve.evaluate_point(k, ivl.max())?,
        );
        if segment_enters_triangle(p, q, triangle, tol) {
            return Ok(false);
        }
    }
    let zone = brep_zone_tol_3d(k, target, SmallTopoType::default());
    let mut class = PointClassification::<EntityRef>::new(zone);
    crate::query::face::p2::point_classify(
        k,
        target,
        end,
        uv,
        &mut class,
        crate::query::face::p2::PointClassifyOptions {
            src_zone_tol_3d: zone,
            do_boundary_intersections: true,
            use_uv_classification: true,
            ..crate::query::face::p2::PointClassifyOptions::default()
        },
    )?;
    Ok(class.point_class() == PointClassType::Face)
}

/// Whether the segment from `p` to `q` runs into the inside of `triangle`, `tol` in from each
/// of its sides (the segment and the triangle in one plane): what is left of the segment
/// after clipping it to the three half-planes has length. A degenerate triangle, or a value
/// that is not finite, counts as entering (the side that refuses a closure).
fn segment_enters_triangle(p: Point3, q: Point3, triangle: [Point3; 3], tol: f64) -> bool {
    let [a, b, c] = triangle;
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for (from, to, opposite) in [(a, b, c), (b, c, a), (c, a, b)] {
        let Some((_, along)) = (to - from).length_and_unit() else {
            return true;
        };
        let reach = opposite - from;
        let Some((_, inward)) = (reach - along * reach.dot(along)).length_and_unit() else {
            return true;
        };
        // the clearance inside this side, less `tol`, at each end: `f0 + t (f1 - f0) > 0`
        let (f0, f1) = (inward.dot(p - from) - tol, inward.dot(q - from) - tol);
        if !(f0.is_finite() && f1.is_finite()) {
            return true;
        }
        if f0 <= 0.0 && f1 <= 0.0 {
            return false;
        }
        if f0 < 0.0 {
            lo = lo.max(f0 / (f0 - f1));
        } else if f1 < 0.0 {
            hi = hi.min(f0 / (f0 - f1));
        }
    }
    hi > lo
}

impl ConcaveFill {
    /// The concave round `solver`'s fill, where it is one: a constant ball of circular
    /// section along a straight edge between two planes, its section solved at the edge's
    /// middle. `None` for any other round (its material is not counted: the section
    /// through it is judged against the part alone, which refuses).
    ///
    /// # Errors
    /// Those of the topology queries and of the section's solve.
    pub(crate) fn of_round(
        k: &Kernel,
        target: &mut Brep,
        solver: &mut SolverObject,
    ) -> Result<Option<Self>> {
        let base = solver.base();
        if base.surface(0)?.is_none() || base.surface(1)?.is_none() {
            return Ok(None);
        }
        let circular = base.fsg.as_ref().is_some_and(|fsg| {
            fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular
        });
        let Some(edgeuse) = base.edgeuse(0)? else {
            return Ok(None);
        };
        let (rolls, on_edge) = rolls_a_ball(solver);
        if !circular || !rolls || on_edge {
            return Ok(None);
        }
        let Some(edge_id) = eu::edge(target, edgeuse)? else {
            return Ok(None);
        };
        let Some(curve) = edge::evaluation_curve(target, edge_id)? else {
            return Ok(None);
        };
        if !matches!(curve.kind(), CurveKind::Line(_)) {
            return Ok(None);
        }
        let faces = edge::faces(target, edge_id, None)?;
        let [f0, f1] = faces.as_slice() else {
            return Ok(None);
        };
        let faces = [*f0, *f1];
        if f0 == f1 {
            return Ok(None);
        }
        for f in faces {
            let planar = face::p2::surface(target, f)?
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
            if !planar {
                return Ok(None);
            }
        }
        let ivl = edge::interval(target, edge_id)?;
        let t = ivl.evaluate(0.5);
        let Some((_, [centre, rail0, rail1])) =
            section_points(k, target, solver, &curve, t, None, false)?
        else {
            return Ok(None);
        };
        let at = curve.evaluate_point(k, t)?;
        let (p0, p1) = (
            curve.evaluate_point(k, ivl.min())?,
            curve.evaluate_point(k, ivl.max())?,
        );
        let Some((_, dir)) = (p1 - p0).length_and_unit() else {
            return Ok(None);
        };
        let tol = target.tolerance();
        let radius = centre.distance(rail0);
        if !(radius > tol) || !((centre.distance(rail1) - radius).abs() <= tol) {
            return Ok(None);
        }
        let (s0, s1) = ((p0 - at).dot(dir), (p1 - at).dot(dir));
        // the hollow's corner closed at both ends of the edge (`capped`): the round runs its
        // whole section from end to end, and the hollow does not run on past either end
        let legs = [rail0 - at, rail1 - at];
        let (start, end) = edge::start_end_vertices(target, edge_id)?;
        let (Some(start), Some(end)) = (start, end) else {
            return Ok(None);
        };
        for v in [start, end] {
            if !capped(k, target, v, faces, legs, dir, tol)? {
                return Ok(None);
            }
        }
        Ok(Some(Self {
            edge: at,
            centre,
            rails: [rail0, rail1],
            dir,
            radius,
            span: [s0.min(s1), s0.max(s1)],
            faces,
        }))
    }

    /// Whether this fill counts at the station `s` of `band` (with its `events`): its edge
    /// runs along the band's (within `tol` over the band's length), and its span holds
    /// every stretch between events that the station lies in (`tol` beyond its ends), so
    /// the section meets the part alike all along a stretch inside the round.
    fn covers(&self, band: &Band, events: &[f64], s: f64, tol: f64) -> bool {
        // the sine of the angle between the edges, from the cross product of the two unit
        // directions: exact to a few units of rounding however near parallel they are (not
        // `sqrt(1 - cos²)`, which turns the dot product's last-bit rounding into ~2e-8 for
        // two equal directions), counted at 8 u (each unit direction is off unit length by
        // at most a few u, and each component of the cross product rounds twice)
        let off = self.dir.cross(band.dir).length() + 8.0 * f64::EPSILON;
        if !(off * (band.span[1] - band.span[0]) <= tol) {
            return false;
        }
        let sigma = |e: f64| (band.at + band.dir * e - self.edge).dot(self.dir);
        let [lo, hi] = self.span;
        let mut any = false;
        for pair in events.windows(2) {
            let [e0, e1] = pair else {
                continue;
            };
            if !(s >= e0 - tol && s <= e1 + tol) {
                continue;
            }
            any = true;
            let (a, b) = (sigma(*e0), sigma(*e1));
            if !(a.is_finite() && b.is_finite() && a.min(b) >= lo - tol && a.max(b) <= hi + tol) {
                return false;
            }
        }
        any
    }

    /// Whether the piece between meets on `faces` is bounded by this fill's two faces, one
    /// at each end: the hollow's corner the round fills.
    fn bounds(&self, faces: [FaceId; 2]) -> bool {
        let [a, b] = faces;
        let [f0, f1] = self.faces;
        (a == f0 && b == f1) || (a == f1 && b == f0)
    }

    /// Whether the piece of a section from `ends[0]` to `ends[1]` (along `shape`) lies in
    /// this fill, `tol` inside it where it leaves the part: at least `tol` inside the
    /// edge's ends and `tol` outside the ball, within `tol` of the hollow's corner and of
    /// the lines through the rails. Each condition is a bound over the whole piece, in
    /// closed form: a linear function along an arc is `a + b cos θ + c sin θ`, least at an
    /// end or at one angle ([`least_on_arc`]); along a chord, at an end. The distance from
    /// the line of centres is bounded below by the distance from the centre less the most
    /// the piece runs along the edge.
    fn holds(&self, shape: &SectionShape, ends: [Point3; 2], tol: f64) -> bool {
        let [q0, q1] = ends;
        // `n_i` (out of the material, from the rail to the centre) and `u_i` (from the
        // edge to the rail): the hollow's corner `(x - edge)·n_i >= -tol` and the edge's
        // side `(x - centre)·u_i <= tol`, as `w·(x - p) >= m`
        let [rail0, rail1] = self.rails;
        let unit = |v: Vec3| v.length_and_unit().map(|(_, u)| u);
        let (Some(n0), Some(n1), Some(u0), Some(u1)) = (
            unit(self.centre - rail0),
            unit(self.centre - rail1),
            unit(rail0 - self.edge),
            unit(rail1 - self.edge),
        ) else {
            return false;
        };
        let [span0, span1] = self.span;
        let linear = [
            (n0, self.edge, -tol),
            (n1, self.edge, -tol),
            (u0 * -1.0, self.centre, -tol),
            (u1 * -1.0, self.centre, -tol),
            // inside the edge's ends: `(x - edge)·dir` in `(span0 + tol, span1 - tol)`
            (self.dir, self.edge, span0 + tol),
            (self.dir * -1.0, self.edge, tol - span1),
        ];
        let clear = self.radius + tol;
        match *shape {
            SectionShape::Arc {
                centre,
                e1,
                e2,
                rho,
            } => {
                let angle = |q: Point3| {
                    let v = q - centre;
                    det::atan2(v.dot(e2), v.dot(e1))
                };
                let (a0, a1) = (angle(q0), angle(q1));
                let (t0, t1) = (a0.min(a1), a0.max(a1));
                for (w, p, m) in linear {
                    let least =
                        least_on_arc(w.dot(centre - p), rho * w.dot(e1), rho * w.dot(e2), t0, t1);
                    if !(least >= m) {
                        return false;
                    }
                }
                // |x - c|² = |cs - c|² + rho² + 2 rho ((cs - c)·e1 cos θ + (cs - c)·e2 sin θ),
                // and |(x - c)·dir| <= |(cs - c)·dir| + rho (|e1·dir| + |e2·dir|)
                let d = centre - self.centre;
                let near = least_on_arc(
                    d.dot(d) + rho * rho,
                    2.0 * rho * d.dot(e1),
                    2.0 * rho * d.dot(e2),
                    t0,
                    t1,
                );
                let along =
                    d.dot(self.dir).abs() + rho * (e1.dot(self.dir).abs() + e2.dot(self.dir).abs());
                near - along * along >= clear * clear
            }
            SectionShape::Chord => {
                for (w, p, m) in linear {
                    if !(w.dot(q0 - p) >= m && w.dot(q1 - p) >= m) {
                        return false;
                    }
                }
                // the distance from the line of centres, square to it: least on the chord
                // where its projection is nearest
                let across = |v: Vec3| v - self.dir * v.dot(self.dir);
                let w0 = across(q0 - self.centre);
                let v = across(q1 - q0);
                let vv = v.dot(v);
                let s = if vv > 0.0 {
                    (-w0.dot(v) / vv).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let x = w0 + v * s;
                x.dot(x) >= clear * clear
            }
        }
    }
}

/// Not the fork's (WR-707): a convex blend's band, where it is a constant section swept along
/// a straight edge between two planes. The section (the ball's arc, or the chamfer's chord)
/// is the same at every station, moved along the edge, so the band is a piece of a circular
/// cylinder (or a strip of a plane) and the faces and edges of the part meet it in closed
/// form ([`Band::events`]).
struct Band {
    /// The section's shape at the edge's middle.
    shape: SectionShape,
    /// The section's rails there.
    rails: [Point3; 2],
    /// The edge's middle, from where the band runs along `dir`.
    at: Point3,
    /// The edge's unit direction.
    dir: Vec3,
    /// The edge's ends along `dir`, measured from `at`.
    span: [f64; 2],
    /// The arc's turn from its first rail to its second (0 for a chord).
    phi: f64,
}

impl Band {
    /// The band of the section `centre`, `rails` at the edge's point `at` (`chord` for a
    /// chamfer), along `dir` over `span`. `None` where the rails are opposite or together
    /// (no section, as `section_breaks_through`). The section is taken square to `dir`
    /// (`e1`, `e2` and the rails' chord across the edge), as a section of a straight edge
    /// between two planes is to the solver's tolerance; a tilt `eps` moves `misses`' and
    /// `line_crossings`' bounds by about `eps` times the span, below `tol`.
    fn new(
        centre: Point3,
        rails: [Point3; 2],
        chord: bool,
        at: Point3,
        dir: Vec3,
        span: [f64; 2],
    ) -> Option<Self> {
        let [rail1, rail2] = rails;
        let a = rail1 - centre;
        let b = rail2 - centre;
        let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
        let det = aa * bb - ab * ab;
        if !(det > EFF_ZERO * aa * bb) {
            return None;
        }
        if chord {
            return Some(Self {
                shape: SectionShape::Chord,
                rails,
                at,
                dir,
                span,
                phi: 0.0,
            });
        }
        let rho = aa.sqrt();
        let e1 = a / rho;
        let e2 = (b - a * (ab / aa)).unitize().ok()?;
        let phi = det::atan2(b.dot(e2), b.dot(e1));
        Some(Self {
            shape: SectionShape::Arc {
                centre,
                e1,
                e2,
                rho,
            },
            rails,
            at,
            dir,
            span,
            phi,
        })
    }

    /// Where along the edge the station through `x` lies.
    fn along(&self, x: Point3) -> f64 {
        (x - self.at).dot(self.dir)
    }

    /// `v` square to the edge.
    fn across(&self, v: Vec3) -> Vec3 {
        v - self.dir * v.dot(self.dir)
    }

    /// Whether the box `b` is certainly clear of the band by more than `tol`: all of it
    /// beyond an end of the span; or, for an arc, all of it farther from the line of centres
    /// than the radius, all of it nearer, or all of it on the line of centres' side of the
    /// chord between the rails (the arc, less than a half turn, lies beyond that chord); or,
    /// for a chord, all of it on one side of the strip's plane or beyond one of its rails.
    /// Every bound is over the box's corners (the least distance from the line of centres
    /// by the box's centre less its half-diagonal across the edge), so a box that meets the
    /// band is never clear. A NaN is never clear.
    fn misses(&self, b: &Extent3d, tol: f64) -> bool {
        let corners: Vec<Point3> = (0..8_u8)
            .map(|i| {
                Point3::new(
                    if i & 1 == 0 { b.min.x } else { b.max.x },
                    if i & 2 == 0 { b.min.y } else { b.max.y },
                    if i & 4 == 0 { b.min.z } else { b.max.z },
                )
            })
            .collect();
        if !corners
            .iter()
            .all(|c| c.x.is_finite() && c.y.is_finite() && c.z.is_finite())
        {
            return false;
        }
        // every corner's value of `f` above `limit`, or every one below `-limit`
        let all_above =
            |f: &dyn Fn(Point3) -> f64, limit: f64| corners.iter().all(|&c| f(c) > limit);
        let [lo, hi] = self.span;
        if all_above(&|c| lo - self.along(c), tol) || all_above(&|c| self.along(c) - hi, tol) {
            return true;
        }
        match self.shape {
            SectionShape::Arc {
                centre,
                e1,
                e2,
                rho,
            } => {
                let radial = |c: Point3| self.across(c - centre).length();
                if all_above(&|c| rho - radial(c), tol) {
                    return true;
                }
                let middle = (b.min + b.max) * 0.5;
                let mut reach = 0.0_f64;
                for c in &corners {
                    let h = self.across(*c - middle);
                    reach = reach.max(h.length());
                }
                if radial(middle) - reach - rho > tol {
                    return true;
                }
                let m = e1 * det::cos(0.5 * self.phi) + e2 * det::sin(0.5 * self.phi);
                let floor = rho * det::cos(0.5 * self.phi);
                all_above(&|c| floor - self.across(c - centre).dot(m), tol)
            }
            SectionShape::Chord => {
                let [r1, r2] = self.rails;
                let Some((width, w)) = (r2 - r1).length_and_unit() else {
                    return false;
                };
                let Some((_, n)) = w.cross(self.dir).length_and_unit() else {
                    return false;
                };
                all_above(&|c| n.dot(c - r1), tol)
                    || all_above(&|c| -n.dot(c - r1), tol)
                    || all_above(&|c| -(c - r1).dot(w), tol)
                    || all_above(&|c| (c - r1).dot(w) - width, tol)
            }
        }
    }

    /// Whether the section's point `x` (on the band's cylinder) lies on the arc between its
    /// rails, `tol` past them (`-tol`: `tol` short of them).
    fn on_arc(&self, x: Point3, tol: f64) -> bool {
        let SectionShape::Arc {
            centre,
            e1,
            e2,
            rho,
        } = self.shape
        else {
            return false;
        };
        let v = self.across(x - centre);
        let theta = det::atan2(v.dot(e2), v.dot(e1));
        let slack = tol / rho;
        theta >= -slack && theta <= self.phi + slack
    }

    /// Not the fork's (WR-707): the stations along the edge, measured from `at`, where the
    /// way the section meets the part can change. Between two of them the section meets the
    /// same faces, inside them or at the same edges, in the same order, so what
    /// `section_breaks_through` decides at one station of the stretch holds for all of it:
    /// a section's meet with a face moves onto or off the face only where the band crosses
    /// one of the face's edges, and a meet is made or lost on a plane only where the band's
    /// curve along the plane turns back along the edge (a fold, at the extremes of a
    /// `a + b cos θ + c sin θ`) or reaches a rail. Both ends of the edge are stations.
    ///
    /// `None` where this is not known in closed form: an edge that is not a line, or a face
    /// that is not a plane, not certainly clear of the band ([`Band::misses`]); a line or a
    /// plane lying on it; an edge with no curve or a face with no surface; or a NaN.
    /// Events within `tol` of each other are one: a stretch of `2 tol` or less gets no
    /// station of its own (a change of the section's meets within the body's tolerance).
    ///
    /// # Errors
    /// Those of the evaluations.
    fn events(&self, k: &Kernel, cache: &BandCutCache, tol: f64) -> Result<Option<Vec<f64>>> {
        if cache.unseen {
            return Ok(None);
        }
        let mut out = vec![self.span[0], self.span[1]];
        for e in &cache.edges {
            k.check_cancelled(OP)?;
            if e.bbox.as_ref().is_some_and(|b| self.misses(b, tol)) {
                continue;
            }
            if !matches!(e.curve.kind(), CurveKind::Line(_)) {
                return Ok(None);
            }
            let p = e.curve.evaluate_point(k, e.interval.min())?;
            let q = e.curve.evaluate_point(k, e.interval.max())?;
            if !self.line_crossings(p, q, tol, &mut out) {
                return Ok(None);
            }
        }
        for f in &cache.faces {
            k.check_cancelled(OP)?;
            if f.bbox.as_ref().is_some_and(|b| self.misses(b, tol)) {
                continue;
            }
            let SurfaceKind::Plane(plane) = f.surface.kind() else {
                return Ok(None);
            };
            let (origin, normal, _) = plane.is_planar();
            let Some((_, normal)) = normal.length_and_unit() else {
                return Ok(None);
            };
            if !self.plane_folds(origin, normal, tol, &mut out) {
                return Ok(None);
            }
        }
        let [lo, hi] = self.span;
        let mut out: Vec<f64> = out
            .into_iter()
            .filter(|s| *s >= lo - tol && *s <= hi + tol)
            .map(|s| s.max(lo).min(hi))
            .collect();
        if out.iter().any(|s| !s.is_finite()) {
            return Ok(None);
        }
        out.sort_by(f64::total_cmp);
        out.dedup_by(|b, a| *b - *a <= tol);
        Ok(Some(out))
    }

    /// The stations where the segment `p`-`q` crosses the band (onto `out`); `false` where
    /// it lies on the band.
    fn line_crossings(&self, p: Point3, q: Point3, tol: f64, out: &mut Vec<f64>) -> bool {
        if ![p.x, p.y, p.z, q.x, q.y, q.z].iter().all(|v| v.is_finite()) {
            return false;
        }
        let [lo, hi] = self.span;
        let in_span = |s: f64| s >= lo - tol && s <= hi + tol;
        let overlaps = |a: f64, b: f64| a.min(b) <= hi + tol && a.max(b) >= lo - tol;
        let length = p.distance(q);
        match self.shape {
            SectionShape::Arc { centre, rho, .. } => {
                let a = self.across(p - centre);
                let d = self.across(q - p);
                let dd = d.dot(d);
                if !(dd.sqrt() > tol) {
                    // along the edge: on the band, or a crossing of no extent along it
                    if (a.length() - rho).abs() <= 2.0 * tol && self.on_arc(p, tol) {
                        let (sp, sq) = (self.along(p), self.along(q));
                        if (sq - sp).abs() > 2.0 * tol && overlaps(sp, sq) {
                            return false;
                        }
                        out.push(sp);
                    }
                    return true;
                }
                // |a + t d| = rho, and the closest approach where it grazes the cylinder
                let (aa, ad) = (a.dot(a), a.dot(d));
                let closest = -ad / dd;
                let mut ts = vec![closest];
                let disc = ad * ad - dd * (aa - rho * rho);
                if !disc.is_finite() || !closest.is_finite() {
                    return false;
                }
                if disc >= 0.0 {
                    let root = disc.sqrt();
                    ts.push((-ad - root) / dd);
                    ts.push((-ad + root) / dd);
                }
                let slack = if length > 0.0 { tol / length } else { 0.0 };
                for t in ts {
                    if !(t >= -slack && t <= 1.0 + slack) {
                        continue;
                    }
                    let x = p + (q - p) * t.clamp(0.0, 1.0);
                    let r = self.across(x - centre).length();
                    if (r - rho).abs() <= 2.0 * tol && self.on_arc(x, tol) && in_span(self.along(x))
                    {
                        out.push(self.along(x));
                    }
                }
                true
            }
            SectionShape::Chord => {
                let [r1, r2] = self.rails;
                let Some((width, w)) = (r2 - r1).length_and_unit() else {
                    return false;
                };
                let Some((_, m)) = w.cross(self.dir).length_and_unit() else {
                    return false;
                };
                let (dp, dq) = (m.dot(p - r1), m.dot(q - r1));
                let on_strip = |x: Point3| {
                    let u = (x - r1).dot(w);
                    u >= -tol && u <= width + tol
                };
                if dp.abs() <= tol && dq.abs() <= tol {
                    // in the strip's plane
                    let (up, uq) = ((p - r1).dot(w), (q - r1).dot(w));
                    let meets = up.min(uq) <= width + tol && up.max(uq) >= -tol;
                    return !(meets && overlaps(self.along(p), self.along(q)));
                }
                if dp * dq > 0.0 && dp.abs() > tol && dq.abs() > tol {
                    return true;
                }
                let t = if dp == dq { 0.0 } else { dp / (dp - dq) };
                let x = p + (q - p) * t.clamp(0.0, 1.0);
                if on_strip(x) && in_span(self.along(x)) {
                    out.push(self.along(x));
                }
                true
            }
        }
    }

    /// The stations where the meets of the section with the plane through `origin` with unit
    /// `normal` can be made or lost (onto `out`): where its curve along the band turns back
    /// along the edge, or reaches a rail. `false` where the plane lies on the band.
    fn plane_folds(&self, origin: Point3, normal: Vec3, tol: f64, out: &mut Vec<f64>) -> bool {
        let nd = normal.dot(self.dir);
        // the station of the section's point `x` moved along the edge onto the plane
        let onto = |x: Point3| self.along(x) + normal.dot(origin - x) / nd;
        match self.shape {
            SectionShape::Arc {
                centre,
                e1,
                e2,
                rho,
            } => {
                let (b, c) = (normal.dot(e1), normal.dot(e2));
                if nd.abs() <= EFF_ZERO {
                    // along the edge: it meets each section alike, unless it touches the
                    // cylinder along a line of the arc between its rails (touching it at a
                    // rail, as each blended face does, meets each section alike there)
                    let gap = normal.dot(centre - origin);
                    if (gap.abs() - rho).abs() <= tol {
                        let touch = centre - normal * (gap.signum() * rho);
                        if self.on_arc(touch, -tol) {
                            return false;
                        }
                    }
                    return true;
                }
                let at_angle =
                    |theta: f64| centre + (e1 * det::cos(theta) + e2 * det::sin(theta)) * rho;
                let pi = std::f64::consts::PI;
                let turn = det::atan2(c, b);
                for theta in [0.0, self.phi, turn - pi, turn, turn + pi] {
                    if theta >= 0.0 && theta <= self.phi {
                        out.push(onto(at_angle(theta)));
                    }
                }
                true
            }
            SectionShape::Chord => {
                let [r1, r2] = self.rails;
                if nd.abs() <= EFF_ZERO {
                    let Some((_, w)) = (r2 - r1).length_and_unit() else {
                        return false;
                    };
                    // the strip's own plane
                    return !(normal.dot(w).abs() <= EFF_ZERO
                        && normal.dot(r1 - origin).abs() <= tol);
                }
                out.push(onto(r1));
                out.push(onto(r2));
                true
            }
        }
    }

    /// Extra stations along a straight edge where deciding faces (`faces.decides`) whose
    /// bounding boxes overlap the band reach deepest into it: the sphere centre, closest
    /// approach to a cone/cylinder axis, torus centre/spine extrema, plane folds, and clipped bbox
    /// midpoints for general curved faces.
    /// These stations only run the existing exact `section_breaks_through` test, so they can
    /// catch narrow voids falling between the 32 uniform stations without ever causing a false
    /// refusal (#34666).
    fn extra_stations(
        &self,
        k: &Kernel,
        cache: &BandCutCache,
        faces: &ThroughFaces,
        tol: f64,
    ) -> Result<Vec<f64>> {
        let [sa, sb] = self.span;
        let mut out = Vec::new();
        let mut push_clamped = |s: f64| {
            if s.is_finite() && s > sa + tol && s < sb - tol {
                out.push(s);
            }
        };
        let bbox_mid = |b: &Extent3d| -> Option<f64> {
            let (mut s_lo, mut s_hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for i in 0..8_u8 {
                let c = Point3::new(
                    if i & 1 == 0 { b.min.x } else { b.max.x },
                    if i & 2 == 0 { b.min.y } else { b.max.y },
                    if i & 4 == 0 { b.min.z } else { b.max.z },
                );
                let s = self.along(c);
                if !s.is_finite() {
                    return None;
                }
                s_lo = s_lo.min(s);
                s_hi = s_hi.max(s);
            }
            let (c_lo, c_hi) = (s_lo.max(sa), s_hi.min(sb));
            (c_hi >= c_lo).then_some(0.5 * (c_lo + c_hi))
        };
        let band_ref = match self.shape {
            SectionShape::Arc { centre, .. } => centre,
            SectionShape::Chord => (self.rails[0] + self.rails[1]) * 0.5,
        };
        for f in &cache.faces {
            k.check_cancelled(OP)?;
            if !faces.decides(f.id) {
                continue;
            }
            if f.bbox.as_ref().is_some_and(|b| self.misses(b, tol)) {
                continue;
            }
            match f.surface.kind() {
                SurfaceKind::Sphere(s) => {
                    push_clamped(self.along(s.base().position.origin()));
                }
                SurfaceKind::Cone(c) => {
                    let origin = c.rev().position.origin();
                    if let Ok(a) = c.rev().position.z_axis().unitize() {
                        let b = self.dir.dot(a);
                        let denom = 1.0 - b * b;
                        if denom > 1.0e-12 {
                            let w = band_ref - origin;
                            let u = (b * a.dot(w) - self.dir.dot(w)) / denom;
                            push_clamped(self.along(band_ref) + u);
                        }
                    }
                    if let Some(mid) = f.bbox.as_ref().and_then(bbox_mid) {
                        push_clamped(mid);
                    }
                }
                SurfaceKind::Torus(t) => {
                    let centre = t.base().position.origin();
                    let s0 = self.along(centre);
                    push_clamped(s0);
                    let major = t.major_radius();
                    if let Ok(a) = t.base().position.z_axis().unitize() {
                        if let Ok(u) = (self.dir - a * self.dir.dot(a)).unitize() {
                            let step = major * u.dot(self.dir);
                            push_clamped(s0 - step);
                            push_clamped(s0 + step);
                        }
                    }
                    if let Some(mid) = f.bbox.as_ref().and_then(bbox_mid) {
                        push_clamped(mid);
                    }
                }
                SurfaceKind::Plane(plane) => {
                    let (origin, normal, _) = plane.is_planar();
                    if let Some((_, normal)) = normal.length_and_unit() {
                        let mut raw = Vec::new();
                        self.plane_folds(origin, normal, tol, &mut raw);
                        for s in raw {
                            push_clamped(s);
                        }
                    }
                    if let Some(mid) = f.bbox.as_ref().and_then(bbox_mid) {
                        push_clamped(mid);
                    }
                }
                _ => {
                    if let Some(mid) = f.bbox.as_ref().and_then(bbox_mid) {
                        push_clamped(mid);
                    }
                }
            }
        }
        Ok(out)
    }

    /// The stations a band is judged at where not every way it can change is known
    /// ([`Self::events`]): where a face that could be broken through (`faces.decides`) is near it,
    /// as many even steps as along an edge, the [`Self::extra_stations`], and the middle of each
    /// stretch between two neighbours of those and of the crossings of the part's straight edges, so
    /// that a slot with straight edges is met however thin it is.
    ///
    /// # Errors
    /// Those of the evaluations.
    fn stretch_stations(
        &self,
        k: &Kernel,
        cache: &BandCutCache,
        faces: &ThroughFaces,
        tol: f64,
    ) -> Result<Vec<f64>> {
        let [lo, hi] = self.span;
        let near = cache
            .faces
            .iter()
            .any(|f| faces.decides(f.id) && !f.bbox.as_ref().is_some_and(|b| self.misses(b, tol)));
        if !near {
            return Ok(Vec::new());
        }
        let mut events = self.extra_stations(k, cache, faces, tol)?;
        for e in &cache.edges {
            let clear = e.bbox.as_ref().is_some_and(|b| self.misses(b, tol));
            if clear || !matches!(e.curve.kind(), CurveKind::Line(_)) {
                continue;
            }
            let p = e.curve.evaluate_point(k, e.interval.min())?;
            let q = e.curve.evaluate_point(k, e.interval.max())?;
            self.line_crossings(p, q, tol, &mut events);
        }
        events.retain(|s| *s > lo && *s < hi);
        events.extend([lo, hi]);
        events.sort_by(f64::total_cmp);
        let mut out: Vec<f64> = (0..STEPS)
            .map(|j| lo + (hi - lo) * (j as f64 + 0.5) / STEPS as f64)
            .collect();
        for pair in events.windows(2) {
            if let [a, b] = pair {
                out.push(0.5 * (a + b));
            }
        }
        out.extend(events);
        Ok(out)
    }
}

/// Extra stations along a curved (or non-planar-wall) edge where deciding faces whose bounding
/// boxes lie near the edge approach closest to the edge curve (#34666).
#[allow(clippy::too_many_arguments)]
fn curved_edge_extra_stations(
    k: &Kernel,
    curve: &Curve,
    ivl: &Extent1d,
    base_stations: &[f64],
    cache: &BandCutCache,
    faces: &ThroughFaces,
    own: f64,
    tol: f64,
) -> Result<Vec<f64>> {
    let mut samples: Vec<(f64, Point3)> = Vec::new();
    let (mut bmin, mut bmax) = (
        Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    let mut max_step = 0.0_f64;
    let mut prev: Option<Point3> = None;
    for &t in base_stations {
        let p = curve.evaluate_point(k, t)?;
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            continue;
        }
        bmin = Point3::new(bmin.x.min(p.x), bmin.y.min(p.y), bmin.z.min(p.z));
        bmax = Point3::new(bmax.x.max(p.x), bmax.y.max(p.y), bmax.z.max(p.z));
        if let Some(q) = prev {
            max_step = max_step.max(p.distance(q));
        }
        prev = Some(p);
        samples.push((t, p));
    }
    if samples.is_empty() {
        return Ok(Vec::new());
    }
    // Expand the sample hull by twice the requested radius plus half the maximum sample chord so
    // any face within reach of the rolling ball overlaps it.
    let pad = 2.0 * own + 0.5 * max_step + tol;
    let emin = Point3::new(bmin.x - pad, bmin.y - pad, bmin.z - pad);
    let emax = Point3::new(bmax.x + pad, bmax.y + pad, bmax.z + pad);
    let (t_min, t_max) = (ivl.min(), ivl.max());
    let span_t = (t_max - t_min).max(0.0);
    let t_eps = 1.0e-9 * span_t.max(1.0);
    let mut out = Vec::new();
    for f in &cache.faces {
        k.check_cancelled(OP)?;
        if !faces.decides(f.id) {
            continue;
        }
        if let Some(fb) = &f.bbox {
            if fb.max.x < emin.x
                || fb.min.x > emax.x
                || fb.max.y < emin.y
                || fb.min.y > emax.y
                || fb.max.z < emin.z
                || fb.min.z > emax.z
            {
                continue;
            }
        }
        let target_pt = match f.surface.kind() {
            SurfaceKind::Sphere(s) => s.base().position.origin(),
            SurfaceKind::Torus(t) => t.base().position.origin(),
            SurfaceKind::Cone(c) => f
                .bbox
                .as_ref()
                .map_or_else(|| c.rev().position.origin(), |b| (b.min + b.max) * 0.5),
            _ => {
                let Some(b) = &f.bbox else {
                    continue;
                };
                (b.min + b.max) * 0.5
            }
        };
        if !(target_pt.x.is_finite() && target_pt.y.is_finite() && target_pt.z.is_finite()) {
            continue;
        }
        if let Ok(t) = curve.step_inversion(k, target_pt) {
            if t.is_finite() && t > t_min + t_eps && t < t_max - t_eps {
                out.push(t);
            }
        }
        let dist2 = |p: Point3| {
            let d = p - target_pt;
            d.dot(d)
        };
        // Refine the nearest uniform sample by golden-section search so non-analytic curves also
        // place a station at their closest approach to the deciding face.
        let mut best_idx = 0usize;
        let mut best_d2 = f64::INFINITY;
        for (idx, &(_, p)) in samples.iter().enumerate() {
            let d2 = dist2(p);
            if d2 < best_d2 {
                best_d2 = d2;
                best_idx = idx;
            }
        }
        let mut lo = if best_idx > 0 {
            samples.get(best_idx - 1).map_or(t_min, |&(t, _)| t)
        } else {
            t_min
        };
        let mut hi = samples.get(best_idx + 1).map_or(t_max, |&(t, _)| t);
        if hi > lo + t_eps {
            const INV_PHI: f64 = 0.618_033_988_749_894_9;
            let mut c = hi - INV_PHI * (hi - lo);
            let mut d = lo + INV_PHI * (hi - lo);
            let mut fc = dist2(curve.evaluate_point(k, c)?);
            let mut fd = dist2(curve.evaluate_point(k, d)?);
            for _ in 0..24 {
                if fc <= fd {
                    hi = d;
                    d = c;
                    fd = fc;
                    c = hi - INV_PHI * (hi - lo);
                    fc = dist2(curve.evaluate_point(k, c)?);
                } else {
                    lo = c;
                    c = d;
                    fc = fd;
                    d = lo + INV_PHI * (hi - lo);
                    fd = dist2(curve.evaluate_point(k, d)?);
                }
            }
            let mid = 0.5 * (lo + hi);
            if mid.is_finite() && mid > t_min + t_eps && mid < t_max - t_eps {
                out.push(mid);
            }
        }
    }
    Ok(out)
}

/// Not the fork's (WR-707): the band of the convex `solver` along its edge `edge_id` (curve
/// `curve` over `ivl`), with its events ([`Band::events`]), where it is known in closed form:
/// a straight edge between two planes, its section solved at the edge's middle. `None`
/// otherwise. That solve runs before the events are known, so it also runs when the band
/// turns out uncertified: it makes the same solver calls every station's `keeps` makes
/// (with no `near` to carry), so the stations read nothing it leaves behind.
///
/// # Errors
/// Those of the topology queries, the section's solve and the evaluations.
/// Looks up or solves the solver's section at `t` (at its own radius `own`, with no `near`
/// guess), sharing `cache.sections` across [`SymmetricSection::try_new`] and
/// [`band_with_events`] so the break-through check reuses the cut check's midpoint solve.
#[allow(clippy::too_many_arguments)]
fn cached_section_at_own_radius(
    k: &Kernel,
    target: &mut Brep,
    cache: &mut BandCutCache,
    solver: &mut SolverObject,
    edge_curve: &Curve,
    t: f64,
    own: f64,
) -> Result<Option<(TsectPnt, [Point3; 3])>> {
    let base = solver.base();
    let key: SectionInputs = (
        base.edgeuse(0)?,
        [
            base.surface(0)?.map(|s| s.key),
            base.surface(1)?.map(|s| s.key),
        ],
        t.to_bits(),
        own.to_bits(),
        None,
    );
    if let Some(found) = cache.sections.get(&key).cloned() {
        return Ok(found);
    }
    let solved = section_points(k, target, solver, edge_curve, t, None, false)?;
    cache.sections.insert(key, solved.clone());
    Ok(solved)
}

#[allow(clippy::too_many_arguments)]
fn band_of_edge(
    k: &Kernel,
    target: &mut Brep,
    cache: &mut BandCutCache,
    solver: &mut SolverObject,
    curve: &Curve,
    ivl: &Extent1d,
    chord: bool,
    edge_id: EdgeId,
    own: f64,
) -> Result<Option<Band>> {
    if !matches!(curve.kind(), CurveKind::Line(_)) {
        return Ok(None);
    }
    for f in edge::faces(target, edge_id, None)? {
        let planar = face::p2::surface(target, f)?
            .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
        if !planar {
            return Ok(None);
        }
    }
    let t = ivl.evaluate(0.5);
    let Some((_, [centre, rail1, rail2])) =
        cached_section_at_own_radius(k, target, cache, solver, curve, t, own)?
    else {
        return Ok(None);
    };
    let at = curve.evaluate_point(k, t)?;
    let (p0, p1) = (
        curve.evaluate_point(k, ivl.min())?,
        curve.evaluate_point(k, ivl.max())?,
    );
    let Some((_, dir)) = (p1 - p0).length_and_unit() else {
        return Ok(None);
    };
    let span = [(p0 - at).dot(dir), (p1 - at).dot(dir)];
    Ok(Band::new(centre, [rail1, rail2], chord, at, dir, span))
}

/// The section of a blend between its `rails` as an exact curve (the ball's arc about `centre`, or
/// the chamfer's `chord`), and its shape; `None` where the rails are opposite or together.
///
/// # Errors
/// Those of making the curve.
fn section_curve(
    k: &Kernel,
    centre: Point3,
    rails: [Point3; 2],
    chord: bool,
) -> Result<Option<(Curve, SectionShape)>> {
    let [rail1, rail2] = rails;
    let a = rail1 - centre;
    let b = rail2 - centre;
    let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
    let det = aa * bb - ab * ab;
    if !(det > EFF_ZERO * aa * bb) {
        return Ok(None);
    }
    if chord {
        let line = Line::create_line_segment(3, rail1, rail2, None)?;
        return Ok(Some((Curve::from(line), SectionShape::Chord)));
    }
    let rho = aa.sqrt();
    let e1 = a / rho;
    let e2 = (b - a * (ab / aa)).unitize()?;
    let phi = det::atan2(b.dot(e2), b.dot(e1));
    let circle = Ellipse::new_circle(
        k,
        centre,
        e1,
        e2,
        Extent1d::from_min_max(0.0, rad_to_deg(phi)),
        rho,
        &EllipseOptions {
            dim: 3,
            ..EllipseOptions::default()
        },
    )?;
    let shape = SectionShape::Arc {
        centre,
        e1,
        e2,
        rho,
    };
    Ok(Some((Curve::from(circle), shape)))
}

/// Not the fork's (WR-707, #2299): whether the section of a convex blend at a station,
/// between its rails (the ball's arc, or the chamfer's chord, as an exact curve), breaks
/// through the part's boundary: it leaves the part through a face and comes back into it
/// through another (or the same) face, so the part between those crossings is a hollow
/// behind a wall that the blend opens (a round on a wall thinner than it reaches into the
/// hollow behind, #2299).
///
/// The section is split at every point where it meets the body's boundary (crossings
/// within the body's tolerance of its own ends are its rails), and each piece between two
/// such points is classified by its middle. The section breaks through where a piece
/// lies outside the part's material, one of its ends crosses a face inside the face (not
/// at an edge), neither end is on a face at the blended edge's ends (which the corners
/// trim), and one end is on a face that shares no edge with the blended faces: an inner
/// face of the part, bounding material behind a wall, that the blend does not reach over
/// the blended faces' boundaries; and the material beside the piece runs to a rail on one
/// side (WR-707 addendum, 2026-11-03, #2328). That material is the wall, part of what the
/// blend rounds. A piece between islands of material, with void on either side of each
/// along the section (a thin rib across a slot), is not behind a wall: the blend runs past
/// the islands and is trimmed to their faces.
///
/// Only a meet with a judged face the blend does not reach can end such a piece
/// ([`ThroughFaces::decides`]), so those faces are intersected first, and the others (the
/// two blended faces, which the section is tangent to, among them) only where one of those
/// is met.
///
/// So a piece outside the part that reaches a rail is not a break-through: there the
/// blend runs off its face (over a cliff, into a hole or an opening) and is trimmed to the
/// faces it runs onto. Nor is a piece through a hole or an opening in a blended face: its
/// walls bound that face. The construction builds both to their closed-form volumes
/// (SolidCraft rig cases the fork builds). It builds a blind pocket or a cavity under a
/// blended face wrong, and those are refused (WR-707 addendum, 2026-11-02).
///
/// `beyond`: the faces reached at this station besides those of `faces`, where the ball rests
/// past a smooth edge of a blended face ([`StationSection::beyond`]).
#[allow(clippy::too_many_arguments)]
fn section_breaks_through(
    k: &Kernel,
    body: &mut Brep,
    cache: &BandCutCache,
    centre: Point3,
    rails: [Point3; 2],
    chord: bool,
    faces: &ThroughFaces,
    beyond: &BTreeSet<FaceId>,
) -> Result<bool> {
    let Some((section, shape)) = section_curve(k, centre, rails, chord)? else {
        return Ok(false); // rails opposite or together: no section to judge
    };
    let interval = section.natural_interval();
    let ends = body.tolerance();
    let zone = brep_zone_tol_3d(k, body, SmallTopoType::default());
    let sec_box = section
        .calculate_bounding_box(
            k,
            &interval,
            BoundingBoxRequest {
                normal: true,
                pseudo: false,
                polar: false,
            },
            false,
        )
        .ok()
        .and_then(|b| b.normal);
    let near = cache.faces.iter().enumerate().filter(|(_, face)| {
        !matches!((&face.bbox, &sec_box), (Some(f_box), Some(s_box)) if f_box.are_disjoint(s_box, ends))
    });
    let (deciding, others): (Vec<_>, Vec<_>) =
        near.partition(|(_, face)| faces.decides(face.id) && !beyond.contains(&face.id));
    // where the section meets the boundary of a face
    let mut meets: Vec<Meet> = Vec::new();
    for faces_met in [deciding, others] {
        for (order, face) in faces_met {
            section_meets(
                k, body, cache, &section, rails, zone, faces, beyond, order, face, &mut meets,
            )?;
        }
        if meets.is_empty() {
            return Ok(false); // no face that decides is met
        }
    }
    // along the section, and at one parameter in the order of the faces
    meets.sort_by(|x, y| x.t.total_cmp(&y.t).then(x.order.cmp(&y.order)));
    // the bounds of the section's pieces: its rails and the meets between them; piece `i`
    // runs from `at[i]` to `at[i + 1]`, so meet `j` ends piece `j` and starts piece `j + 1`
    let mut at = Vec::with_capacity(meets.len() + 2);
    at.push(interval.min());
    at.extend(meets.iter().map(|m| m.t));
    at.push(interval.max());
    let mut pieces = Pieces {
        section: &section,
        at: &at,
        classes: vec![None; at.len() - 1],
        zone,
        query: &cache.query,
    };
    for (j, pair) in meets.windows(2).enumerate() {
        let [m0, m1] = pair else {
            continue;
        };
        if !(m0.judged && m1.judged) || !(m0.inside || m1.inside) || (m0.reached && m1.reached) {
            continue;
        }
        let piece = j + 1;
        if pieces.class(k, body, piece)? != Piece::Void {
            continue;
        }
        // the wall: the material beside the piece runs to a rail
        if pieces.material_to_rail(k, body, (0..piece).rev())?
            || pieces.material_to_rail(k, body, piece + 1..at.len() - 1)?
        {
            // the hollow there filled by a concave round of the same blend: the piece runs
            // between that round's two faces and stays in the material it adds (piece
            // `j + 1` runs from meet `j` to meet `j + 1`)
            let piece_ends = [
                section.evaluate_point(k, m0.t)?,
                section.evaluate_point(k, m1.t)?,
            ];
            if faces.fills.iter().zip(&faces.usable).any(|(f, &usable)| {
                usable && f.bounds([m0.face, m1.face]) && f.holds(&shape, piece_ends, ends)
            }) {
                continue;
            }
            return Ok(true); // a hollow behind a wall: the section breaks through
        }
    }
    Ok(false)
}

/// Where `section`, between its `rails`, meets the boundary of `face` (the `order`-th of the
/// part), onto `meets` (`section_breaks_through`): each crossing of the face's surface that
/// is not at a rail and not outside the face, with whether it is inside the face (not on its
/// boundary).
///
/// # Errors
/// Those of the intersection, the evaluations and the classification.
#[allow(clippy::too_many_arguments)]
fn section_meets(
    k: &Kernel,
    body: &mut Brep,
    cache: &BandCutCache,
    section: &Curve,
    rails: [Point3; 2],
    zone: f64,
    faces: &ThroughFaces,
    beyond: &BTreeSet<FaceId>,
    order: usize,
    face: &CachedFace,
    meets: &mut Vec<Meet>,
) -> Result<()> {
    let [rail1, rail2] = rails;
    let interval = section.natural_interval();
    let ends = body.tolerance();
    let f = face.id;
    k.work_counters.add_band_face_solve();
    let mut on_face: Vec<(f64, Point2)> = Vec::new();
    {
        let solutions = cache
            .query
            .face_caches()
            .with_services(k, &mut *body, |services| {
                face.surface
                    .global_curve_intersect_with_context::<CacheObject>(
                        k,
                        [None, Some(CacheObject::Surface(f))],
                        None,
                        services,
                        &face.domain,
                        section,
                        &interval,
                        ends,
                    )
            })?;
        for sol in solutions.as_slice() {
            let [t, u, v, ..] = sol.start.parameters;
            let at = section.evaluate_point(k, t)?;
            if at.distance(rail1) <= ends || at.distance(rail2) <= ends {
                continue; // the section's own ends, on the blended faces
            }
            on_face.push((t, Point2::new(u, v)));
        }
    }
    for (t, uv) in on_face {
        let mut class = PointClassification::<EntityRef>::new(zone);
        cache.query.face_caches().point_classify(
            k,
            body,
            f,
            uv,
            &mut class,
            crate::query::face::p2::PointClassifyOptions {
                src_zone_tol_3d: zone,
                do_boundary_intersections: true,
                use_uv_classification: true,
                ..crate::query::face::p2::PointClassifyOptions::default()
            },
        )?;
        let inside = match class.point_class() {
            PointClassType::Unknown => continue, // outside the face
            PointClassType::Face => true,
            _ => false, // on the face's boundary
        };
        meets.push(Meet {
            t,
            order,
            face: f,
            inside,
            judged: !faces.skip.contains(&f),
            reached: faces.reached.contains(&f) || beyond.contains(&f),
        });
    }
    Ok(())
}

/// The pieces of a section between the points where it meets the part's boundary
/// (`section_breaks_through`), each classified once, by its middle.
struct Pieces<'a> {
    /// The section.
    section: &'a Curve,
    /// The pieces' bounds, in the section's parameter.
    at: &'a [f64],
    /// Each piece's class, once classified.
    classes: Vec<Option<Piece>>,
    /// The body's zone tolerance.
    zone: f64,
    /// Shared B-rep query for point classifications.
    query: &'a BrepQuery<'static>,
}

impl Pieces<'_> {
    /// The class of piece `i`.
    fn class(&mut self, k: &Kernel, body: &mut Brep, i: usize) -> Result<Piece> {
        if let Some(Some(known)) = self.classes.get(i) {
            return Ok(*known);
        }
        let (Some(&t0), Some(&t1)) = (self.at.get(i), self.at.get(i + 1)) else {
            return Err(null_defect(
                "a band piece has no end parameters: each piece runs between two \
                 consecutive cut parameters, which hold one more than the pieces",
            ));
        };
        let class = if !(t1 - t0 > 0.0) {
            Piece::Point
        } else if point_in_material(
            k,
            body,
            self.query,
            self.section.evaluate_point(k, 0.5 * (t0 + t1))?,
            self.zone,
        )? {
            Piece::Material
        } else {
            Piece::Void
        };
        if let Some(slot) = self.classes.get_mut(i) {
            *slot = Some(class);
        }
        Ok(class)
    }

    /// Whether the pieces `run`, taken from a void piece out to a rail, all lie in the
    /// material (a piece of no length does not interrupt them): the material beside the
    /// void piece is the part the blend rounds, reaching the blended face at its rail, not
    /// an island with void on both sides that the blend runs past and is trimmed to.
    fn material_to_rail(
        &mut self,
        k: &Kernel,
        body: &mut Brep,
        run: impl Iterator<Item = usize>,
    ) -> Result<bool> {
        for i in run {
            if self.class(k, body, i)? == Piece::Void {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// What a piece of a section between two meets is (`section_breaks_through`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Piece {
    /// In the part's material.
    Material,
    /// Outside it.
    Void,
    /// Of no length: one point, met on two faces.
    Point,
}

/// Where a section meets the boundary of a face (`section_breaks_through`).
#[derive(Clone, Copy)]
struct Meet {
    /// The section's parameter there.
    t: f64,
    /// The face's place among the part's faces.
    order: usize,
    /// The face.
    face: FaceId,
    /// Inside the face, not on its boundary.
    inside: bool,
    /// The face is judged: not one at the blended edge's ends.
    judged: bool,
    /// The face is one the blend reaches ([`ThroughFaces::reached`]).
    reached: bool,
}

/// Whether `point` lies in the part's material, inside a region that is not void (the
/// final classification of `sm_KeepsMaterialBehind`, with a point on the boundary, within
/// the zone tolerance of a face, edge or vertex, not counted in: a piece of a section
/// between two crossings of faces that lies within the tolerance of the boundary is too
/// shallow to keep material).
fn point_in_material(
    k: &Kernel,
    body: &mut Brep,
    query: &BrepQuery<'_>,
    point: Point3,
    zone: f64,
) -> Result<bool> {
    let class = query.point_3d_classify(k, body, point, zone, true)?;
    if class.point_class() != PointClassType::Region {
        return Ok(false);
    }
    if let Some(EntityRef::Region(region)) = class.object() {
        return Ok(body.region(region)?.is_void() == 0);
    }
    Ok(false)
}

/// `SmFilletSolver::BandCutsThePart`: whether this convex blend (one that removes
/// material) would take all of the part between its rails somewhere along its edge,
/// cutting it into pieces (a round or chamfer through the bridge over a slot); and where it
/// would, the largest size that keeps the part whole. `None` where it does not cut.
///
/// At the middles of 32 equal steps of the edge (as [`super::ball_regular::ball_is_regular`]),
/// with the body's edges crossing a section's plane found at most once. A section where no
/// material lies behind the blend's section is a cut where sections either side of its run
/// along the edge keep material. The limit is then found at each cutting section by
/// bisection on the ball's radius, least over the sections. A constant ball only.
///
/// `target` is the body blended; it holds the solver's edge use.
///
/// # Errors
///
/// Those of the section solves, the intersections, the classifications and the
/// evaluations; `SM_ERR_NULL_POINTER` for an edge without a curve.
pub fn band_cuts_the_part(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
) -> Result<Option<BandCut>> {
    band_cuts_the_part_cached(k, target, solver, &mut BandCutSlot::default())
}

/// A constant-ball blend's midpoint section lifted along the edge by exact [`SectionSymmetry`],
/// avoiding redundant per-station nonlinear `ball_section_at` solves on safe stations.
struct SymmetricSection {
    sym: SectionSymmetry,
    p_mid: Point3,
    pts_mid: [Point3; 3],
    domains: SymmetryDomains,
    /// On each side, the blended face where a smooth edge bounds it: a contact there may lie past
    /// that edge, on the face beyond, and then the section is not this one ([`station_section`]).
    smooth: [Option<FaceId>; 2],
}

impl SymmetricSection {
    #[allow(clippy::too_many_arguments)]
    fn try_new(
        k: &Kernel,
        target: &mut Brep,
        cache: &mut BandCutCache,
        solver: &mut SolverObject,
        curve: &Curve,
        ivl: &Extent1d,
        own: f64,
    ) -> Result<Option<Self>> {
        let Some(sym) = section_symmetry(solver, curve, ivl)? else {
            return Ok(None);
        };
        let t_mid = ivl.evaluate(0.5);
        let Some((pnt_mid, pts_mid)) =
            cached_section_at_own_radius(k, target, cache, solver, curve, t_mid, own)?
        else {
            return Ok(None);
        };
        let p_mid = curve.evaluate_point(k, t_mid)?;
        let uvs_mid = [
            pnt_mid.uv_pos(SrfIndex::First),
            pnt_mid.uv_pos(SrfIndex::Second),
        ];
        let Some(domains) =
            SymmetryDomains::try_new(k, solver, sym, p_mid, uvs_mid, [pts_mid[1], pts_mid[2]])?
        else {
            return Ok(None);
        };
        let mut smooth = [None; 2];
        for (rail, smooth) in smooth.iter_mut().enumerate() {
            if let Some(face) = support_face(solver, rail)?.filter(|_| rolls_a_round(solver)) {
                if !beyond_smooth_edges(k, target, cache, solver, face)?.is_empty() {
                    *smooth = Some(face);
                }
            }
        }
        Ok(Some(Self {
            sym,
            p_mid,
            pts_mid,
            domains,
            smooth,
        }))
    }

    /// The section at the edge's point `p`, where it is the mid one moved there: `None` where a
    /// contact leaves the surfaces' domains, or lies off a blended face that a smooth edge
    /// bounds.
    ///
    /// # Errors
    /// Those of the drop and the classification.
    fn at(
        &self,
        k: &Kernel,
        target: &mut Brep,
        cache: &BandCutCache,
        p: Point3,
    ) -> Result<Option<[Point3; 3]>> {
        let Some(pts) = self.sym.transform_section(self.p_mid, p, self.pts_mid) else {
            return Ok(None);
        };
        let [_, rail1, rail2] = pts;
        if !self.domains.contains([rail1, rail2]) {
            return Ok(None);
        }
        for (face, rail) in self.smooth.into_iter().zip([rail1, rail2]) {
            if let Some(face) = face {
                if !point_on(k, target, cache, face, rail)? {
                    return Ok(None);
                }
            }
        }
        Ok(Some(pts))
    }

    /// The run between the edge's points `from` and `to` where every section keeps material, by
    /// one of them: along a straight edge between flat faces the sections are one section moved,
    /// so their middles lie on one segment, and where that meets none of the part's faces all of
    /// it lies where one end does. `None` where that is not proved: each section is judged alone.
    ///
    /// # Errors
    /// As [`middle_in_material`].
    fn kept_run(
        &self,
        k: &Kernel,
        body: &mut Brep,
        cache: &BandCutCache,
        [from, to]: [Point3; 2],
        chord: bool,
    ) -> Result<Option<KeptRun>> {
        if !matches!(self.sym, SectionSymmetry::Translational) || cache.unseen {
            return Ok(None);
        }
        let mut middles = [Point3::default(); 2];
        for (middle, p) in middles.iter_mut().zip([from, to]) {
            let Some([centre, rail1, rail2]) = self.at(k, body, cache, p)? else {
                return Ok(None);
            };
            let Some(at) = section_middle(centre, [rail1, rail2], chord)? else {
                return Ok(None);
            };
            *middle = at;
        }
        let zone = brep_zone_tol_3d(k, body, SmallTopoType::default());
        // off a face by this much, the middle is not on it by any tolerance the ray would ask
        let clear = 2.0 * zone.max(body.tolerance());
        if !cache
            .faces
            .iter()
            .all(|face| face.is_clear_of(middles, clear))
        {
            return Ok(None);
        }
        let [middle, _] = middles;
        Ok(middle_in_material(k, body, cache, middle, zone)?.then_some(KeptRun { from, to }))
    }
}

/// A run of a straight edge whose sections all keep material ([`SymmetricSection::kept_run`]).
struct KeptRun {
    from: Point3,
    to: Point3,
}

impl KeptRun {
    /// Whether the edge's point `p` lies in the run.
    fn holds(&self, p: Point3) -> bool {
        let run = self.to - self.from;
        let s = (p - self.from).dot(run);
        s >= 0.0 && s <= run.dot(run)
    }
}

/// Whether `p`, a point of `face`'s surface, lies on the face or its boundary.
///
/// # Errors
/// Those of the drop and the classification.
fn point_on(
    k: &Kernel,
    target: &mut Brep,
    cache: &BandCutCache,
    face: FaceId,
    p: Point3,
) -> Result<bool> {
    let Some(on) = cache.faces.iter().find(|f| f.id == face) else {
        return Ok(false);
    };
    let dropped =
        on.surface
            .drop_point::<NoObject>(k, p, &on.domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(false);
    }
    uv_on_face(k, target, cache, face, dropped.result_uv)
}

pub(crate) fn band_cuts_the_part_cached(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    cache_slot: &mut BandCutSlot,
) -> Result<Option<BandCut>> {
    let Some(mut sections) = band_sections(k, target, solver, cache_slot)? else {
        return Ok(None);
    };
    band_cut_of(k, target, solver, cache_slot, &mut sections, [false; 2])
}

/// The sections [`band_cuts_the_part`] judges along a convex blend's edge: at the middles of
/// its 32 equal steps, each section's parameter, the body's edges crossing its plane, the
/// section found near it, and whether it keeps material behind it (`0`), takes all of the part
/// between the rails (`1`) or is not judged (`2`). In the edge's curve's direction: the first
/// section lies nearest the curve's start.
pub(crate) struct BandSections {
    curve: Curve,
    /// The edge's curve's start and end.
    ends: [Point3; 2],
    own: f64,
    chord: bool,
    ts: Vec<f64>,
    crossings: Vec<PlaneCrossings>,
    nears: Vec<Option<TsectPnt>>,
    states: Vec<u8>,
}

impl BandSections {
    /// Whether a run of sections that take all of the part reaches the edge's curve's start
    /// (`[0]`) or end (`[1]`) with no section between it and that end keeping material.
    pub(crate) fn open_ends(&self) -> [bool; 2] {
        let first_cut = self.states.iter().position(|&s| s == 1);
        let last_cut = self.states.iter().rposition(|&s| s == 1);
        let before = first_cut.is_some_and(|f| !self.states.iter().take(f).any(|&s| s == 0));
        let after = last_cut.is_some_and(|l| !self.states.iter().skip(l + 1).any(|&s| s == 0));
        [before, after]
    }

    /// Whether any of the sections keeps material behind it.
    pub(crate) fn keeps_somewhere(&self) -> bool {
        self.states.contains(&0)
    }

    /// Which end of the edge's curve lies at `point` (`0` its start, `1` its end): the nearer.
    pub(crate) fn end_at(&self, point: Point3) -> usize {
        let [start, end] = self.ends;
        usize::from((end - point).length() < (start - point).length())
    }
}

/// The least cosine between edge `from`'s direction into a vertex and edge `to`'s direction
/// out of it for [`runs_on_smoothly`]: within about half a degree.
const RUNS_ON: f64 = 0.99996;

/// The unit tangent of `e` at its end at `point`, pointing away from it (the nearer end of
/// its curve), or `None` where the curve's derivative vanishes there.
fn leaving(k: &Kernel, target: &Brep, e: EdgeId, point: Point3) -> Result<Option<Vec3>> {
    let curve = filleted_edge_curve(target, e)?;
    let ivl = edge::interval(target, e)?;
    let mut nearest: Option<(f64, Vec3)> = None;
    for (t, sign) in [(ivl.min(), 1.0), (ivl.max(), -1.0)] {
        let pv = curve.evaluate(k, t, 1, true, false)?;
        let (Some(&p), Some(&d)) = (pv.first(), pv.get(1)) else {
            return Ok(None);
        };
        let off = (p - point).length();
        if nearest.is_none_or(|(o, _)| off < o) {
            nearest = Some((off, d * sign));
        }
    }
    let Some((_, d)) = nearest else {
        return Ok(None);
    };
    let len = d.length();
    if !(len > EFF_ZERO && len.is_finite()) {
        return Ok(None);
    }
    Ok(Some(d * (1.0 / len)))
}

/// Whether edge `to` goes on smoothly from edge `from` at vertex `at` (#21937): `from`'s
/// direction into `at` and `to`'s out of it agree within about half a degree.
///
/// # Errors
/// Those of the vertex's point and the curves' evaluations.
pub(crate) fn runs_on_smoothly(
    k: &Kernel,
    target: &Brep,
    from: EdgeId,
    to: EdgeId,
    at: VertexId,
) -> Result<bool> {
    let point = vertex::point(target, at)?;
    let (Some(a), Some(b)) = (
        leaving(k, target, from, point)?,
        leaving(k, target, to, point)?,
    ) else {
        return Ok(false);
    };
    // `from` leaves the vertex against the way it comes in
    Ok(-a.dot(b) >= RUNS_ON)
}

/// The sections of `solver`'s blend along its edge ([`BandSections`]), `None` where the
/// blend has not both its surfaces, an edge use or a constant ball.
///
/// # Errors
/// As [`band_cuts_the_part`].
pub(crate) fn band_sections(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    cache_slot: &mut BandCutSlot,
) -> Result<Option<BandSections>> {
    let base = solver.base();
    if base.surface(0)?.is_none() || base.surface(1)?.is_none() {
        return Ok(None);
    }
    let Some(edgeuse) = base.edgeuse(0)? else {
        return Ok(None);
    };
    let edge_id = eu::edge(target, edgeuse)?.ok_or_else(|| edge_use_without_edge(edgeuse))?;
    let curve = filleted_edge_curve(target, edge_id)?;
    let ivl = edge::interval(target, edge_id)?;
    let (rolls, on_edge) = rolls_a_ball(solver);
    if !rolls || on_edge {
        return Ok(None); // a constant ball only
    }
    let probe = TsectPnt::new();
    let own = ball_law(k, solver, &probe)?.r[0];
    let chord = solver.base().fsg.as_ref().is_some_and(|fsg| {
        fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Linear
    });
    let cache = cache_slot.ready(k, target)?;
    let sym_sec = SymmetricSection::try_new(k, target, cache, solver, &curve, &ivl, own)?;

    let station = |j: usize| ivl.evaluate((j as f64 + 0.5) / STEPS as f64);
    let kept_run = match &sym_sec {
        Some(section) => {
            let ends = [
                curve.evaluate_point(k, station(0))?,
                curve.evaluate_point(k, station(STEPS - 1))?,
            ];
            section.kept_run(k, target, cache, ends, chord)?
        }
        None => None,
    };

    // each section: its parameter, plane crossings and section found near, and whether it keeps
    // material behind it (0), takes all of the part between the rails (1), or is not judged (2)
    let mut ts: Vec<f64> = Vec::new();
    let mut all_crossings: Vec<PlaneCrossings> = Vec::new();
    let mut nears: Vec<Option<TsectPnt>> = Vec::new();
    let mut states: Vec<u8> = Vec::new();
    let mut reaches: Vec<f64> = Vec::new();
    let mut near: Option<TsectPnt> = None;
    for j in 0..STEPS {
        let t = station(j);
        ts.push(t);
        let pv = curve.evaluate(k, t, 1, true, false)?;
        let (Some(&point), Some(&tangent)) = (pv.first(), pv.get(1)) else {
            return Err(null_defect(
                "the filleted edge's curve evaluated with its first derivative gives no point \
                 or tangent: the evaluation returns the point and each derivative asked",
            ));
        };
        if !(tangent.length() > EFF_ZERO) {
            all_crossings.push(PlaneCrossings::new(point, tangent));
            nears.push(None);
            states.push(2);
            reaches.push(0.0);
            continue;
        }
        let normal = tangent.unitize()?;
        let mut crossings = PlaneCrossings::new(point, normal);
        let moved = match &sym_sec {
            Some(sym) => sym.at(k, target, cache, point)?,
            None => None,
        };
        if let Some([centre, rail1, rail2]) = moved {
            let keeps_mat = kept_run.as_ref().is_some_and(|run| run.holds(point))
                || keeps_material_behind(
                    k,
                    target,
                    cache,
                    centre,
                    [rail1, rail2],
                    chord,
                    &mut crossings,
                )?;
            all_crossings.push(crossings);
            nears.push(None);
            states.push(u8::from(!keeps_mat));
            reaches.push(point.distance(centre));
            continue;
        }
        let judged = keeps_material_nearest(
            k,
            target,
            cache,
            solver,
            &curve,
            chord,
            own,
            t,
            0.0,
            &mut crossings,
            &mut near,
        )?;
        all_crossings.push(crossings);
        nears.push(near.clone());
        states.push(if judged.found {
            u8::from(!judged.keeps)
        } else {
            2
        });
        reaches.push(judged.reach);
    }
    leave_foreign_sections_unjudged(&mut states, &reaches);
    let mut ends = [Point3::default(); 2];
    for (end, t) in ends.iter_mut().zip([ivl.min(), ivl.max()]) {
        *end = curve
            .evaluate(k, t, 0, true, false)?
            .first()
            .copied()
            .ok_or_else(|| {
                null_defect(
                    "the filleted edge's curve evaluated at an end of its interval gives no \
                     point: the evaluation returns the point asked",
                )
            })?;
    }
    Ok(Some(BandSections {
        curve,
        ends,
        own,
        chord,
        ts,
        crossings: all_crossings,
        nears,
        states,
    }))
}

/// How many times farther from the edge's point than the band's sections either side of it a
/// section's ball centre may lie and still be the band's own ([`leave_foreign_sections_unjudged`]).
///
/// Measured basis (T-4812's sliver rim, r 2 along an r 10 round over a spline wall, 32
/// stations, 2026-12-07): along the edge the band's centres lie 4.75 to 7.47 from the edge,
/// the largest step between neighbouring stations 1.19 times (6.27 next to 5.27); the
/// foreign solutions lay 31.78 (Certify geometry on, station 26, neighbours 6.49 and 5.86)
/// and 31.32 (the closed form, station 27, neighbours 6.17 and 5.57) out, 4.9 and 5.1 times
/// the larger neighbour. A run through a bridge (`wr696_band_cuts`) is the band's
/// own and lies as far out as the sections either side (ratio 1). Twice the larger neighbour
/// sits between the two with room on both sides: a centre that moves continuously with the
/// edge does not double its distance between stations 1/32 of the edge apart past both
/// neighbours, unless the faces' angle closes to near tangent there, where the band's
/// section is no cut to judge anyway (its rails run together).
const FOREIGN_REACH: f64 = 2.0;

/// Not the fork's (T-4812): a section that takes all of the part between its rails, but whose
/// ball centre lies more than [`FOREIGN_REACH`] times as far from the edge's point as the
/// centres of the nearest sections either side of it that keep material, is not the band's
/// section there: it is a ball touching the faces' extensions far from the edge, another
/// solution of the station's plane solve, which [`keeps_material_nearest`] could not leave by
/// solving again from the neighbouring section. The band's section moves continuously along
/// the edge (the ball rolls on both faces), so between stations 1/32 of the edge apart its
/// centre's distance from the edge does not double past both neighbours; the station is left
/// unjudged (`2`), as one whose section is not found. Its neighbours are those that keep
/// material, so a run of such sections side by side is judged against the band either side
/// of the run. A real cut keeps its run: a section that cuts through a bridge is the band's
/// own, as far from the edge as the sections that keep material either side of it.
fn leave_foreign_sections_unjudged(states: &mut [u8], reaches: &[f64]) {
    let kept = |i: usize| states.get(i) == Some(&0);
    let mut foreign: Vec<usize> = Vec::new();
    for (i, (&state, &reach)) in states.iter().zip(reaches).enumerate() {
        if state != 1 {
            continue;
        }
        let before = (0..i).rev().find(|&j| kept(j)).and_then(|j| reaches.get(j));
        let after = (i + 1..states.len())
            .find(|&j| kept(j))
            .and_then(|j| reaches.get(j));
        let near = match (before, after) {
            (Some(&a), Some(&b)) => smos_max(a, b),
            (Some(&a), None) | (None, Some(&a)) => a,
            (None, None) => continue,
        };
        if near > 0.0 && reach > FOREIGN_REACH * near {
            foreign.push(i);
        }
    }
    for i in foreign {
        if let Some(s) = states.get_mut(i) {
            *s = 2;
        }
    }
}

/// [`band_cuts_the_part`] from the blend's sections `s` ([`band_sections`]): the largest
/// size that keeps the part whole where a run of sections takes all of the part between the
/// rails with material kept either side of it. Kept beyond the edge's curve's start (`beyond[0]`)
/// or end (`beyond[1]`) counts as kept on that side: the band runs on there, along a blended
/// edge the edge goes on into smoothly, onto sections that keep material (#21937).
///
/// # Errors
/// As [`band_cuts_the_part`].
pub(crate) fn band_cut_of(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    cache_slot: &mut BandCutSlot,
    s: &mut BandSections,
    beyond: [bool; 2],
) -> Result<Option<BandCut>> {
    let cache = cache_slot.ready(k, target)?;
    let (curve, own, chord) = (&s.curve, s.own, s.chord);
    let (ts, all_crossings, nears, states) = (&s.ts, &mut s.crossings, &s.nears, &s.states);
    // a run of sections that take all of the part cuts it in two only where sections either side
    // of the run along the edge keep material: a run that reaches an end of the edge (a tip, where
    // the part runs out thinner than the band) blends that end away and leaves the part whole,
    // unless the band runs on past that end onto sections that keep material (`beyond`)
    let state = |i: usize| states.get(i).copied().unwrap_or(2);
    let mut cut: Option<BandCut> = None;
    let mut j = 0;
    while j < STEPS {
        if state(j) != 1 {
            j += 1;
            continue;
        }
        let first = j;
        let mut last = j;
        while last + 1 < STEPS && state(last + 1) != 0 {
            last += 1;
        }
        j = last + 1;
        let kept_before = beyond[0] || (0..first).any(|i| state(i) == 0);
        let kept_after = beyond[1] || (last + 1..STEPS).any(|i| state(i) == 0);
        if !kept_before || !kept_after {
            continue;
        }
        for m in first..=last {
            if state(m) != 1 {
                continue;
            }
            let t = ts.get(m).copied().unwrap_or(0.0);
            let Some(crossings) = all_crossings.get_mut(m) else {
                continue;
            };
            // the largest radius that keeps material behind its section here
            let mut at = nears.get(m).cloned().flatten();
            let radius = own;
            let (mut lo, mut hi, mut lo_setback) = (0.0_f64, radius, 0.0);
            let mut tr = 0.5 * radius;
            while tr > 1.0e-6 * radius {
                let judged = keeps_material_nearest(
                    k, target, cache, solver, curve, chord, own, t, tr, crossings, &mut at,
                )?;
                if judged.found && judged.keeps {
                    lo = tr;
                    lo_setback = judged.setback;
                    break;
                }
                hi = tr;
                tr *= 0.5;
            }
            let mut i = 0;
            while i < BISECTIONS && lo > 0.0 {
                let mid = 0.5 * (lo + hi);
                let judged = keeps_material_nearest(
                    k, target, cache, solver, curve, chord, own, t, mid, crossings, &mut at,
                )?;
                if judged.found && judged.keeps {
                    lo = mid;
                    lo_setback = judged.setback;
                } else {
                    hi = mid;
                }
                i += 1;
            }
            if cut.is_none_or(|c| lo < c.radius) {
                cut = Some(BandCut {
                    radius: lo,
                    setback: lo_setback,
                });
            }
        }
    }
    Ok(cut)
}

/// Not the fork's (WR-707, #2299): whether this convex blend's section breaks
/// through the part somewhere along its edge (it leaves the part and comes back into it
/// through an inner face, one sharing no edge with the blended faces: a hollow behind a
/// wall, `section_breaks_through`), and where it would, the largest size that keeps every
/// section from breaking through. At the same 32 sections as [`band_cuts_the_part`] and,
/// where the band is known in closed form (a straight edge between two planes, with only
/// lines and planes near it: [`Band::events`]), at one more inside each stretch of the edge
/// between the stations where the way the section meets the part can change, so that every
/// stretch is judged and the judgement is exact there; faces at the blended edge's ends (the
/// corners trim the blend there) are not judged. The limit at each crossing section is found
/// as the cut's is (halving from the ball's radius, then 40 bisections), least over the
/// sections. A constant ball only. `None` where no section breaks through, which needs no
/// section where the part has no face to break through ([`ThroughFaces::decides`]).
///
/// # Errors
///
/// As [`band_cuts_the_part`].
pub fn band_breaks_through_the_part(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
) -> Result<Option<BandCut>> {
    band_breaks_through_the_part_cached(k, target, solver, Vec::new(), &mut BandCutSlot::default())
}

pub(crate) fn band_breaks_through_the_part_cached(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    fills: Vec<ConcaveFill>,
    cache_slot: &mut BandCutSlot,
) -> Result<Option<BandCut>> {
    let base = solver.base();
    if base.surface(0)?.is_none() || base.surface(1)?.is_none() {
        return Ok(None);
    }
    let Some(edgeuse) = base.edgeuse(0)? else {
        return Ok(None);
    };
    let edge_id = eu::edge(target, edgeuse)?.ok_or_else(|| edge_use_without_edge(edgeuse))?;
    let curve = filleted_edge_curve(target, edge_id)?;
    let ivl = edge::interval(target, edge_id)?;
    let (rolls, on_edge) = rolls_a_ball(solver);
    if !rolls || on_edge {
        return Ok(None); // a constant ball only
    }
    let probe = TsectPnt::new();
    let own = ball_law(k, solver, &probe)?.r[0];
    let chord = solver.base().fsg.as_ref().is_some_and(|fsg| {
        fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Linear
    });
    // the faces at the edge's ends
    let mut skip = BTreeSet::new();
    let v0 = edge::vertex(target, edge_id)?;
    for v in [v0, edge::other_vertex(target, edge_id, v0)?]
        .into_iter()
        .flatten()
    {
        skip.extend(vertex::faces(target, v)?);
    }
    // the blended faces and the faces sharing an edge with them
    let mut reached = BTreeSet::new();
    for f in edge::faces(target, edge_id, None)? {
        reached.insert(f);
        for e in face::p4::edges(target, f, None, false, None)? {
            reached.extend(edge::faces(target, e, None)?);
        }
    }
    let mut faces = ThroughFaces {
        skip,
        reached,
        usable: vec![false; fills.len()],
        fills,
    };
    let cache = cache_slot.ready(k, target)?;
    // no face a break-through could be through: no section needs judging
    if !cache.faces.iter().any(|face| faces.decides(face.id)) {
        return Ok(None);
    }
    // the 32 steps; and where the band is known in closed form, one station inside each
    // stretch between its events, where the section meets the part alike all along, so
    // that every stretch is judged (a fill counts only there)
    let mut stations: Vec<f64> = (0..STEPS)
        .map(|j| ivl.evaluate((j as f64 + 0.5) / STEPS as f64))
        .collect();
    let tol = target.tolerance();
    let edge_band = band_of_edge(k, target, cache, solver, &curve, &ivl, chord, edge_id, own)?;
    let band = if let Some(b) = edge_band {
        let events = b.events(k, cache, tol)?;
        let [sa, sb] = b.span;
        let s_to_t = |s: f64| ivl.min() + (s - sa) / (sb - sa) * (ivl.max() - ivl.min());
        if let Some(ev) = events {
            if sb > sa {
                for pair in ev.windows(2) {
                    let [e0, e1] = pair else {
                        continue;
                    };
                    if e1 - e0 > 2.0 * tol {
                        stations.push(s_to_t(0.5 * (e0 + e1)));
                    }
                }
            }
            Some((b, ev))
        } else {
            // no fill counts where a stretch may go unjudged
            faces.fills.clear();
            if sb > sa {
                let t_eps = 1.0e-9 * (ivl.max() - ivl.min()).max(1.0);
                for s in b.extra_stations(k, cache, &faces, tol)? {
                    let t = s_to_t(s);
                    if !stations.iter().any(|&u| (u - t).abs() <= t_eps) {
                        stations.push(t);
                    }
                }
            }
            None
        }
    } else {
        // no fill counts where a stretch may go unjudged
        faces.fills.clear();
        let extra =
            curved_edge_extra_stations(k, &curve, &ivl, &stations, cache, &faces, own, tol)?;
        let t_eps = 1.0e-9 * (ivl.max() - ivl.min()).max(1.0);
        for t in extra {
            if !stations.iter().any(|&u| (u - t).abs() <= t_eps) {
                stations.push(t);
            }
        }
        None
    };
    let mut out: Option<BandCut> = None;
    let mut near: Option<TsectPnt> = None;
    let sym_sec = SymmetricSection::try_new(k, target, cache, solver, &curve, &ivl, own)?;
    // the sections solved, for the runs of them that rest past a smooth edge
    let mut found: Vec<FoundSection> = Vec::new();
    // the edge's own faces, where they are planes and the band's events are not known
    let own_planes = if band.is_none() {
        own_planes(target, solver)?
    } else {
        None
    };
    let mut next = 0;
    let mut searched = band.is_some();
    loop {
        let Some(&t) = stations.get(next) else {
            // no station breaks through: whether one between them does
            if searched || out.is_some() {
                break;
            }
            searched = true;
            found.sort_by(|a, b| a.t.total_cmp(&b.t));
            let balls = box_of_balls(&found, own);
            let close = cache.faces.iter().any(|f| {
                faces.decides(f.id) && !f.bbox.as_ref().is_some_and(|b| b.are_disjoint(&balls, tol))
            });
            if !close {
                break;
            }
            let ends = edge_end_sections(k, target, cache, solver, &curve, &ivl, &found)?;
            found.extend(ends.into_iter().map(|end| FoundSection {
                rests: end.rests.or(own_planes),
                ..end
            }));
            found.sort_by(|a, b| a.t.total_cmp(&b.t));
            let thin = thin_stations(k, target, cache, solver, &curve, chord, own, &faces, &found)?;
            if let Some(t) = thin {
                // solved as the search solved it, from no neighbour
                near = None;
                stations.push(t);
            }
            continue;
        };
        next += 1;
        k.check_cancelled(OP)?;
        faces.usable.clear();
        let at_pt = if band.is_some() || sym_sec.is_some() {
            Some(curve.evaluate_point(k, t)?)
        } else {
            None
        };
        if let (Some((band, events)), Some(pt)) = (&band, at_pt) {
            let s = band.along(pt);
            for fill in &faces.fills {
                faces.usable.push(fill.covers(band, events, s, tol));
            }
        }
        faces.usable.resize(faces.fills.len(), false);
        // Judge each station at requested radius `own` at most once: when symmetry yields the
        // exact section inside the solver domains, run `section_breaks_through` directly and
        // proceed straight to bisection on breakthrough rather than falling through to `keeps`.
        let moved = match sym_sec.as_ref().zip(at_pt) {
            Some((sym, pt)) => sym.at(k, target, cache, pt)?,
            None => None,
        };
        let breaks_through = if let Some([centre, rail1, rail2]) = moved {
            found.push(FoundSection {
                t,
                at: [centre, rail1, rail2],
                rests: own_planes,
            });
            let (rails, none) = ([rail1, rail2], BTreeSet::new());
            section_breaks_through(k, target, cache, centre, rails, chord, &faces, &none)?
        } else {
            let judged = keeps(
                k,
                target,
                cache,
                solver,
                &curve,
                chord,
                own,
                t,
                0.0,
                Judge::StaysInside(&faces),
                &mut near,
                false,
            )?;
            if let Some(at) = judged.at {
                found.push(FoundSection {
                    t,
                    at,
                    rests: judged.rests.or(own_planes),
                });
            }
            judged.found && !judged.keeps
        };
        if !breaks_through {
            continue;
        }
        // a station whose section at the least radius found so far stays inside the part has
        // its own largest no less (the radii that stay inside run from 0 up to it), so it
        // cannot lower that least: its search is skipped
        if let Some(least) = out.filter(|c| c.radius > 0.0) {
            let mut probe = near.clone();
            let s = keeps(
                k,
                target,
                cache,
                solver,
                &curve,
                chord,
                own,
                t,
                least.radius,
                Judge::StaysInside(&faces),
                &mut probe,
                false,
            )?;
            if s.found && s.keeps {
                continue;
            }
        }
        // the largest radius whose section here stays inside the part
        let mut at = near.clone();
        let (mut lo, mut hi, mut lo_setback) = (0.0_f64, own, 0.0);
        let mut tr = 0.5 * own;
        while tr > 1.0e-6 * own {
            let s = keeps(
                k,
                target,
                cache,
                solver,
                &curve,
                chord,
                own,
                t,
                tr,
                Judge::StaysInside(&faces),
                &mut at,
                false,
            )?;
            if s.found && s.keeps {
                lo = tr;
                lo_setback = s.setback;
                break;
            }
            hi = tr;
            tr *= 0.5;
        }
        let mut i = 0;
        while i < BISECTIONS && lo > 0.0 {
            let mid = 0.5 * (lo + hi);
            let s = keeps(
                k,
                target,
                cache,
                solver,
                &curve,
                chord,
                own,
                t,
                mid,
                Judge::StaysInside(&faces),
                &mut at,
                false,
            )?;
            if s.found && s.keeps {
                lo = mid;
                lo_setback = s.setback;
            } else {
                hi = mid;
            }
            i += 1;
        }
        if out.is_none_or(|c| lo < c.radius) {
            out = Some(BandCut {
                radius: lo,
                setback: lo_setback,
            });
        }
    }
    found.sort_by(|a, b| a.t.total_cmp(&b.t));
    if let Some(cut) = resting_bands_cut(k, target, cache, &mut faces, chord, &found)? {
        if out.is_none_or(|c| cut.radius < c.radius) {
            out = Some(cut);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        least_on_arc, leave_foreign_sections_unjudged, segment_enters_triangle, Band, ConcaveFill,
        SectionShape,
    };
    use crate::math::det;
    use crate::math::{Point3, Vec3};
    use crate::topology::FaceId;

    /// A fill along an edge parallel to the band's covers it however the two run: along
    /// (1, 1, 0) / sqrt2 stored as the same rounded unit vector, whose dot product with
    /// itself rounds to 1 - 2u (`sqrt(1 - cos²)` read 2.1e-8 there, 2.1e-6 over the
    /// 100 mm band, past the 1e-6 tolerance). A fill turned 1e-6 rad off the band's edge
    /// (1e-4 over its length) does not.
    #[test]
    fn a_parallel_fill_covers_whatever_its_direction_and_a_skew_one_does_not() {
        let dir = Vec3::new(1.0, 1.0, 0.0).unitize().unwrap();
        assert!(dir.dot(dir) < 1.0, "the rounding this test is about");
        let o = Point3::new(0.0, 0.0, 0.0);
        let band = Band {
            shape: SectionShape::Chord,
            rails: [o, o],
            at: o,
            dir,
            span: [-50.0, 50.0],
            phi: 0.0,
        };
        let fill = |dir: Vec3| ConcaveFill {
            edge: o,
            centre: o,
            rails: [o, o],
            dir,
            radius: 1.0,
            span: [-60.0, 60.0],
            faces: [FaceId::from_index(0), FaceId::from_index(1)],
        };
        let tol = 1e-6;
        assert!(fill(dir).covers(&band, &[-50.0, 50.0], 0.0, tol));
        let (c, s) = (det::cos(1e-6_f64), det::sin(1e-6_f64));
        let skew = Vec3::new(c * dir.x - s * dir.y, s * dir.x + c * dir.y, 0.0);
        assert!(!fill(skew).covers(&band, &[-50.0, 50.0], 0.0, tol));
    }

    /// `least_on_arc` is the least of `a + b cos θ + c sin θ`: inside the arc at the angle
    /// of `-(b, c)`, `a - sqrt(b² + c²)`; at an end otherwise; and NaN where an input is.
    /// `segment_enters_triangle`: a segment along a side, or outside, does not enter; one
    /// across the inside, or wholly inside, does; a degenerate triangle counts as entered.
    #[test]
    fn a_segment_enters_a_triangle_only_through_its_inside() {
        let tri = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(0.0, 4.0, 0.0),
        ];
        let p = |x: f64, y: f64| Point3::new(x, y, 0.0);
        let tol = 1e-6;
        // along a side, and past it
        assert!(!segment_enters_triangle(
            p(-1.0, 0.0),
            p(9.0, 0.0),
            tri,
            tol
        ));
        // outside, beyond the long side
        assert!(!segment_enters_triangle(p(5.0, 0.0), p(0.0, 5.0), tri, tol));
        // across the inside, and wholly inside
        assert!(segment_enters_triangle(p(-1.0, 1.0), p(5.0, 1.0), tri, tol));
        assert!(segment_enters_triangle(p(0.5, 0.5), p(1.0, 1.0), tri, tol));
        // a degenerate triangle
        assert!(segment_enters_triangle(
            p(9.0, 9.0),
            p(10.0, 9.0),
            [tri[0]; 3],
            tol
        ));
    }

    #[test]
    fn least_on_arc_is_the_closed_form_minimum_and_keeps_nan() {
        let pi = std::f64::consts::PI;
        // 1 + cos θ is least, 0, at θ = π
        assert_eq!(least_on_arc(1.0, 1.0, 0.0, 0.5 * pi, 1.5 * pi), 0.0);
        // not reached on [0, π/2]: least at the end π/2, 1
        assert!((least_on_arc(1.0, 1.0, 0.0, 0.0, 0.5 * pi) - 1.0).abs() < 1e-15);
        assert!(least_on_arc(f64::NAN, 1.0, 0.0, 0.0, 1.0).is_nan());
        assert!(least_on_arc(1.0, 1.0, 0.0, f64::NAN, 1.0).is_nan());
        assert!(least_on_arc(1.0, 1.0, 0.0, 0.0, f64::NAN).is_nan());
        assert!(!(least_on_arc(1.0, f64::NAN, 0.0, 0.0, 1.0) >= 0.0));
    }

    /// #19824 review: the caller passes both the body and the solver, so a solver whose
    /// first edge use has no edge in the body is the caller's input
    /// (`BlendFailure::EdgeUseWithoutEdge` at the edge use, `SM_ERR_NULL_POINTER`), not a
    /// defect, for both entries.
    #[test]
    fn a_solver_edge_use_without_an_edge_is_the_callers_input() {
        use crate::blend::fillet_executive::session::SolverObject;
        use crate::blend::fillet_geom::p1::{FilletBrep, FilletSolverId};
        use crate::blend::fillet_standard_solver::p1::constant_radius_from_edgeuse;
        use crate::error::{EntityRef, ErrorKind, SM_ERR_NULL_POINTER};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::edgeuse::p1 as eu;
        use crate::Kernel;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let e = b.edges().ids().next().unwrap();
        let edgeuse = eu::primary_edgeuse(&b, e).unwrap().unwrap();
        let mut pseudo = FilletBrep::new();
        let solver = constant_radius_from_edgeuse(
            &k,
            &mut b,
            &mut pseudo,
            FilletSolverId(0),
            1e-6,
            0.5,
            0.03,
            1.0,
            edgeuse,
            None,
        )
        .unwrap();
        let mut solver = SolverObject::ConstantRadius(Box::new(solver));
        b.edgeuse_mut(edgeuse).unwrap().edge = None;
        for breaks in [false, true] {
            let error = if breaks {
                super::band_breaks_through_the_part(&k, &mut b, &mut solver)
            } else {
                super::band_cuts_the_part(&k, &mut b, &mut solver)
            }
            .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{error:?}");
            assert!(!error.is_defect(), "{error:?}");
            assert_eq!(
                error.entity(),
                Some(EntityRef::Edgeuse(edgeuse)),
                "{error:?}"
            );
            assert_eq!(
                error.upstream_status(),
                Some(SM_ERR_NULL_POINTER),
                "{error:?}"
            );
        }
    }

    /// T-4812's sliver rim, rounded 2 on its edge along a round 10 (the reaches measured there,
    /// to 0.01): 32 sections whose ball centres lie 4.75 to 7.47 from the edge, but the one at
    /// station 26 solved to a ball touching the faces' extensions 31.8 away, wholly outside the
    /// part. It is not the band's section: left unjudged, the band does not cut the part there.
    #[test]
    fn a_section_far_past_both_neighbours_is_not_judged_a_cut() {
        let mut reaches = vec![
            4.81, 4.87, 4.94, 5.03, 5.12, 5.21, 5.27, 5.29, 5.30, 5.28, 5.21, 5.10, 5.00, 4.94,
            4.95, 5.05, 5.27, 5.66, 6.41, 6.05, 6.33, 6.59, 7.12, 6.78, 7.47, 6.49, 6.27, 5.86,
            5.57, 6.27, 5.27, 4.75,
        ];
        reaches[26] = 31.78;
        let mut states = vec![0_u8; 32];
        states[26] = 1;
        leave_foreign_sections_unjudged(&mut states, &reaches);
        assert_eq!(states[26], 2);
        assert!(states.iter().enumerate().all(|(i, &s)| i == 26 || s == 0));
    }

    /// Two foreign sections side by side are each judged against the sections that keep
    /// material either side of the pair, not against each other.
    #[test]
    fn foreign_sections_side_by_side_are_judged_against_the_band_around_them() {
        let mut reaches = vec![5.0; 8];
        reaches[3] = 30.0;
        reaches[4] = 29.0;
        let mut states = vec![0_u8; 8];
        states[3] = 1;
        states[4] = 1;
        leave_foreign_sections_unjudged(&mut states, &reaches);
        assert_eq!(states, vec![0, 0, 0, 2, 2, 0, 0, 0]);
    }

    /// A real cut stays a cut: the run of sections through a bridge (the round r 9 of
    /// `wr696_band_cuts`) is the band's own, its ball centres as far from the edge as those of
    /// the sections that keep material either side; so is a section whose centre is somewhat
    /// farther (under twice), and one at an end with no section kept beyond it.
    #[test]
    fn a_cutting_run_as_far_out_as_its_neighbours_stays_a_cut() {
        let reaches = vec![12.7; 8];
        let mut states = vec![0, 0, 1, 1, 1, 0, 0, 1];
        let before = states.clone();
        leave_foreign_sections_unjudged(&mut states, &reaches);
        assert_eq!(states, before);
        let mut reaches = vec![5.0; 6];
        reaches[2] = 9.9;
        let mut states = vec![0, 0, 1, 0, 0, 0];
        leave_foreign_sections_unjudged(&mut states, &reaches);
        assert_eq!(states[2], 1);
        // no section keeps material: nothing to judge the run against
        let mut states = vec![1_u8; 4];
        leave_foreign_sections_unjudged(&mut states, &[5.0, 50.0, 5.0, 5.0]);
        assert_eq!(states, vec![1; 4]);
    }
}
