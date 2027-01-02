//! Measures and queries: mass properties, area, the exact box, where a point lies, the samples of
//! the edge/face gap, the manifold test and the solid count, the distances and normals an
//! application's picks compare, and each face's area, centroid and plane normal and each edge's
//! length and middle. Every number is the kernel's; ops converts and compares.

// ops' own checks here still report a kernel status (`Error::Status`, RFC 0024 §6.2: each
// becomes `Argument` or a named cause when the status goes)
#![allow(deprecated)]

use solidcore::curve::curve::Curve;
use solidcore::curve::from_parameters;
use solidcore::error::query::QueryFailure;
use solidcore::error::{EntityRef, Failure, Site, TargetEdge};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::extent1d::Extent1d;
use solidcore::geom::extent3d::Extent3d;
use solidcore::geom::object::Shape;
use solidcore::geom::tol::{
    brep_zone_tol_3d, context_xsect_tol_3d, tol_mul, xsect_tol_3d_from_zones, zone_tol3d,
    SmallTopoType,
};
use solidcore::heal::gap::GapFunction;
use solidcore::intersect::api_intersectors::curve_contacts;
use solidcore::intersect::point_class::{PointClassType, PointClassification};
use solidcore::mass::integrator::properties::{
    brep_area_about, brep_area_about_prepared, brep_clearly_encloses_volume,
    brep_clearly_encloses_volume_prepared, brep_mass_properties_estimated,
    brep_mass_properties_estimated_prepared, edge_length, face_area, face_area_prepared,
    face_centroid, face_centroid_prepared, face_centroids_prepared, region_material, AreaAbout,
    EstimatedMassProperties, MassPropertyRequest, PropertyAttributes,
};
pub use solidcore::prism::measure::FaceRun;
pub use solidcore::prism::measure::StraightBy;
use solidcore::query::api_queries::{
    self as q, brep_bounding_box, brep_is_manifold_solid, brep_material_census,
    edge_face_gap_samples, edge_trim_gap_bound, face_internal_point, face_normal_at_edge,
};
pub use solidcore::query::api_queries::{AreaPart, AreaPlace};
use solidcore::query::brep::{
    face_hits_lent, BrepClassifier, BrepQuery, ClassifierState, KeptRays, LazyBrep,
    LiveBrepObjects, Ray,
};
use solidcore::query::circle_edge;
use solidcore::query::face::p1 as face_p1;
use solidcore::query::face_normal_angle::{
    normal_angle_interval, normal_angle_interval_on_arcs, normal_angle_interval_on_rounds,
};
use solidcore::query::farthest_point::farthest_point;
use solidcore::surface::implicit::plane_of_net;
use solidcore::surface::surface::SurfaceKind;
use solidcore::topology::brep::mirror::transform_matrix;
use solidcore::topology::brep::p3::{
    brep_copy_mapped, merge_brep, notify_serial, topology_ref, with_kernel_callbacks,
};
use solidcore::topology::brep::{
    outward_solid_failure, solid_allowing_kinks_failure, validity_allowing_kinks, KinkedValidity,
};
use solidcore::topology::edgeuse::p1 as eu1;
use solidcore::topology::face::p2::{self as face_p2, face_side_regions};
use solidcore::topology::face::p4 as face_p4;
use solidcore::topology::loopuse::loop_edges;
use solidcore::topology::proto_topology::p1::CopyBrepMap;
use solidcore::topology::{edge, face, vertex};
use solidcore::topology::{
    Brep, BrepId, EdgeId, FaceId, FaceuseId, RegionId, VertexId, WriteStamps,
};
use solidcore::{Kernel, Point3, Vec3};

use crate::blend::middle;
use crate::body::{Body, RayCache, Settings};
use crate::error::status;
use crate::order::{self, Order};
use crate::session::{
    answer, measure_body, note, note_back, read_body, read_else_edit, run_on, with_body,
    with_body_rays, Answer, Note,
};
use crate::split::copies_of;
use crate::{Error, Result};

impl Answer for Vec<q::EdgeFaceGapSample> {}
impl Answer for Distance {}
impl Answer for Extent3d {}
impl Answer for [f64; 3] {}
impl Answer for Vec<[f64; 3]> {}
impl Answer for Vec<Option<f64>> {}
impl Answer for Vec<Option<bool>> {}
impl Answer for Vec<Option<DistanceAndSide>> {}
impl Answer for Vec<Option<Result<FaceCentroid>>> {}
impl Answer for Vec<Vec<Option<f64>>> {}
impl Answer for Vec<Option<(f64, usize)>> {}
impl Answer for Vec<Result<PointClass>> {}
impl Answer for Vec<Result<PointLocation>> {}
impl Answer for Vec<f64> {}
impl Answer for Vec<EdgePoint> {}
impl Answer for Vec<(usize, [f64; 3])> {}
impl Answer for Vec<[[f64; 3]; 2]> {}
impl Answer for Vec<solidcore::query::FaceLineHit> {}

/// A kernel measure that has a read-only form, under one lock of the body
/// ([`read_else_edit`]): `read`, which leaves the body (and its proof) as it is; where the
/// body lacks what the read needs (a UV trim curve, a trimmed cache's tree), which the kernel's
/// read form finds before any work and answers `PreparationRequired`, `make` as [`with_body`]
/// runs it, which makes them on the body as before. The two forms give the same answer where
/// the body has them; the kernel's error is the measure's refusal ([`status`]) either way.
///
/// # Errors
/// As [`with_body`].
fn read_else_make<T>(
    call: &'static str,
    body: &Body,
    read: impl FnOnce(&mut Kernel, &Brep) -> solidcore::Result<T>,
    make: impl FnOnce(&mut Kernel, &mut Brep) -> solidcore::Result<T>,
) -> Result<Result<T>> {
    read_else_edit(
        call,
        body,
        |k, b| match read(k, b) {
            Err(solidcore::SolidError::PreparationRequired { .. }) => Ok(None),
            r => Ok(Some(r.map_err(status))),
        },
        |k, b| Ok(make(k, b).map_err(status)),
    )
}

/// Unit density over every material region, with no per-entity mass attribute (the attribute
/// store is empty): the request [`Body::mass_properties`] measures.
pub(crate) fn centroidal_properties(
    measure: impl FnOnce(&PropertyAttributes<'_>) -> solidcore::Result<EstimatedMassProperties>,
) -> solidcore::Result<EstimatedMassProperties> {
    let store = AttributeStore::default();
    measure(&PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    })
}

/// A circular edge with its axis out of the body ([`Body::rim_circle`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimCircle {
    /// The circle's centre.
    pub center: [f64; 3],
    /// The unit axis of the circle, pointing out of the body the edge bounds.
    pub axis: [f64; 3],
    /// The circle's radius.
    pub radius: f64,
}

/// A planar face square to a direction ([`Body::face_square_level`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SquareFaceLevel {
    /// The signed distance from the origin to the face's plane, along the direction.
    pub level: f64,
    /// The face's own tolerance: levels closer than this are the same level on the face.
    pub tolerance: f64,
}

/// A face's surface and trims for the duration of a single measure.
pub struct TrimmedFace<'a>(face_p4::TrimmedFace<'a>);

/// One point and outward normal, with the area scale in the face's parameters.
pub struct FaceSurfaceSample {
    /// The point on the surface.
    pub point: [f64; 3],
    /// The outward unit normal.
    pub normal: [f64; 3],
    /// The surface area scale.
    pub jacobian: f64,
}

impl TrimmedFace<'_> {
    /// Parameter ranges in u, v order.
    pub fn uv_bounds(&self) -> [[f64; 2]; 2] {
        self.0.uv_bounds()
    }

    /// The spans of this iso-u line inside the face, when the kernel can classify them.
    pub fn v_spans(&mut self, u: f64) -> Option<Vec<[f64; 2]>> {
        self.0.v_spans(u).ok()
    }

    /// The position, normal, and area scale where the kernel can evaluate the parameters.
    pub fn sample(&self, uv: [f64; 2]) -> Option<FaceSurfaceSample> {
        let sample = self.0.sample(uv).ok()?;
        Some(FaceSurfaceSample {
            point: array(sample.point),
            normal: array(sample.normal),
            jacobian: sample.jacobian,
        })
    }

    /// Points on the face's trims, in its parameters, when the kernel can evaluate them.
    pub fn boundary_samples(&mut self, samples_per_curve: u16) -> Option<Vec<[f64; 2]>> {
        self.0.boundary_samples(samples_per_curve).ok()
    }
}

/// The curve of edge `e` of the caller's body `b`; without one, `operation`'s refusal of that
/// input, naming the edge.
fn curve_of<'b>(b: &'b Brep, e: EdgeId, operation: &'static str) -> solidcore::Result<&'b Curve> {
    edge::curve(b, e)?.ok_or_else(|| {
        Failure::new(operation, QueryFailure::EdgeWithoutCurve)
            .at(EntityRef::Edge(e))
            .or_at(Site::edge(TargetEdge::of_target(e)))
            .into_error()
    })
}

fn array(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn point(p: [f64; 3]) -> Result<Point3> {
    if !p.iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    Ok(Point3::new(p[0], p[1], p[2]))
}

fn point2(p: [f64; 2]) -> Result<solidcore::Point2> {
    if !p.iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    Ok(solidcore::Point2::new(p[0], p[1]))
}

/// Mass properties of a body at unit density (mm, mm², mm³, mm⁵), and what they are worth.
///
/// **Requested accuracy, estimated, not proved.** The kernel's integrator holds its error
/// ESTIMATE under `requested_accuracy`; that is not a bound, and nothing may treat it as one.
/// For a density ρ the mass is ρ·`volume` and the inertia scales by ρ.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MassPropertiesEstimate {
    /// The accuracy the integrator's error estimate was held to (not a proved bound).
    pub requested_accuracy: f64,
    /// The area of the faces between material and void (the solid's boundary) and of the
    /// sheet faces (void on both sides, or one material region on both sides), each once. A
    /// partition between two material regions is no part of it, so it differs from
    /// [`Body::area`], which counts every face once, partitions too.
    pub area: f64,
    /// The material regions' volume; 0 for a body with no material.
    pub volume: f64,
    /// The centre of mass; of the area for a body with no material.
    pub centroid: [f64; 3],
    /// Ixx, Iyy, Izz about axes through the centroid parallel to the world axes:
    /// ∫(y²+z²), ∫(z²+x²), ∫(x²+y²) dV.
    pub moments: [f64; 3],
    /// Iyz, Izx, Ixy about the centroid: ∫yz, ∫zx, ∫xy dV relative to it.
    pub products: [f64; 3],
    /// The inertia tensor about the centroid (row-major), the kernel's: whose off-diagonal
    /// terms are the negated products.
    pub tensor: [[f64; 3]; 3],
}

impl MassPropertiesEstimate {
    /// The inertia tensor about the centroid (row-major), whose off-diagonal terms are the
    /// negated products.
    #[must_use]
    pub fn inertia_tensor(&self) -> [[f64; 3]; 3] {
        self.tensor
    }
}

/// Where a point lies against a body ([`Body::classify_point`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointClass {
    /// In a void region: outside the material, or in a cavity.
    Outside,
    /// In a material region.
    Inside,
    /// Within the body's tolerance of a face, an edge or a vertex.
    OnBoundary,
}

/// Whether a run supported just inside a curve leaves the part at its tip. Both starts
/// must lie on the same solid's boundary. A curve approaching a wall through air thus
/// keeps its run. A second solid supporting the full run at the tip always wins.
/// `classify` asks the kernel holding each solid for its exact point classification.
///
/// # Errors
/// Propagates a failed classification.
pub fn leaves_support_edge<B: Copy, E>(
    solids: impl IntoIterator<Item = B>,
    probes: cad_geom::plane_geom::EdgeRunProbes,
    classify: impl Fn(B, solidcore_record::Vec3) -> std::result::Result<PointClass, E>,
) -> std::result::Result<bool, E> {
    use PointClass::{OnBoundary, Outside};
    let mut leaves = false;
    for solid in solids {
        if classify(solid, probes.tip_end)? != Outside {
            return Ok(false);
        }
        if classify(solid, probes.tip)? == OnBoundary
            && classify(solid, probes.inset)? == OnBoundary
            && classify(solid, probes.inset_end)? != Outside
            && classify(solid, probes.first_step)? == Outside
        {
            leaves = true;
        }
    }
    Ok(leaves)
}

/// Where a point lies against a body ([`Body::locate_points`]), a region the kernel is unsure
/// of named as that, for the caller's own rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointLocation {
    /// Within the body's tolerance of a face, an edge or a vertex.
    OnBoundary,
    /// In a material region.
    Inside,
    /// In a void region: outside the material, or in a cavity.
    Outside,
    /// In a region the kernel is unsure is material (its `IsVoid` `UNSURE`).
    Unsure {
        /// The kernel region's id index, as [`Error::UnsureRegion`] names it.
        region: u32,
    },
}

/// Which face supplies normals in [`Body::classify_points_with_normals`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointNormalFace {
    /// A record face index.
    Index(usize),
    /// A point on the face; the first containing face in record order is chosen.
    Point([f64; 3]),
}

/// A point's material class and, on the boundary, its named-by-index face and normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClassifiedPoint {
    /// Inside a material region.
    Inside,
    /// Outside material, including holes and cavities.
    Outside,
    /// A face, edge or vertex hit. A vertex hit can be farther from the reported face
    /// than the combined body and face tolerances because it is tested per axis.
    On {
        /// Face index in the supplied record order.
        face: usize,
        /// Unit normal facing out of material.
        normal: Normal,
    },
}

/// Which sides of the plane through a point with a given normal immediately enter material of a
/// body ([`Body::material_sides_at`]): `negative` for `-normal`, `positive` for `+normal`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MaterialSides {
    /// Material lies immediately on the `-normal` side.
    pub negative: bool,
    /// Material lies immediately on the `+normal` side.
    pub positive: bool,
}

/// Where the kernel's classification put a point ([`locate_points`]), before any rule for a
/// region it is unsure of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Located {
    /// Within the body's zone tolerance of a face, an edge or a vertex.
    OnBoundary,
    /// In `region`: material (`Some(true)`), void (`Some(false)`), or a region the kernel is
    /// unsure of (`None`, its `IsVoid` `UNSURE`).
    InRegion {
        /// The region the point lies in.
        region: RegionId,
        /// Whether the region is material, `None` when the kernel is unsure.
        material: Option<bool>,
    },
}

/// Why [`locate_points`] could not place a point.
#[derive(Clone, Debug, PartialEq)]
pub enum LocateFailure {
    /// A coordinate is not finite; the point was not classified.
    NotFinite,
    /// The kernel's classification refused the point.
    Classify(solidcore::SolidError),
    /// The region the point lies in could not be read.
    Region(solidcore::SolidError),
    /// The classification succeeded with a class other than a vertex, an edge, a face or a
    /// region (`SM_ERR` upstream).
    Unclassified,
}

/// Where each of `points` lies against `b`, in order: `SmBrep::Point3DClassify` at the body's
/// own zone tolerance (`SmTol::GetZoneTol3d`), with boundary intersections. The point carries
/// the body's zone tolerance. The intersection test adds the vertex, edge or face's own zone
/// tolerance to it. For a vertex the sum applies separately to each coordinate, so
/// the distance to the vertex can exceed the sum. A boundary hit needs no ray.
/// The tolerance and one `BrepClassifier` (its private copy of `b`, which a solve may give UV
/// trim curves, and its search structures) are made once for all the points. The kernel's own
/// answer, before any rule for a region it is unsure of: [`Body::classify_points`] refuses such
/// a region, a caller holding a raw B-rep (SolidCraft's smlib) chooses its own rule.
#[must_use]
pub fn locate_points(
    k: &Kernel,
    b: &Brep,
    points: &[[f64; 3]],
) -> Vec<std::result::Result<Located, LocateFailure>> {
    let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let mut classifier = BrepClassifier::of_brep(b);
    points
        .iter()
        .map(|&p| locate(k, &mut classifier, tol, p))
        .collect()
}

/// Like [`locate_points`], with each point carrying its own 3D zone tolerance (for example, a
/// witness vertex of another operand whose vertex tolerance may be coarser than `b`'s). Each
/// point is classified at the larger of its own tolerance and `b`'s zone tolerance, matching
/// the intersection band between a vertex and `b`'s boundary.
#[must_use]
pub(crate) fn locate_points_with_tolerances(
    k: &Kernel,
    b: &Brep,
    points: &[([f64; 3], f64)],
) -> Vec<std::result::Result<Located, LocateFailure>> {
    let body_tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let mut classifier = BrepClassifier::of_brep(b);
    points
        .iter()
        .map(|&(p, tol)| {
            let tol = if tol.is_finite() && tol > body_tol {
                tol
            } else {
                body_tol
            };
            locate(k, &mut classifier, tol, p)
        })
        .collect()
}

/// How many points one classifier of [`locate_points_beside`] takes. Fixed, never made from the
/// number of threads: a classifier can give its copy of the body UV trim curves for one point and
/// read them for the next, so which points share one must not depend on the machine.
const POINTS_BESIDE: usize = 64;

/// [`locate_points_with_tolerances`] for a check of many points: [`POINTS_BESIDE`] at a time,
/// beside each other ([`crate::session::run_parallel`]), each lot through a classifier of its own.
///
/// # Errors
/// [`solidcore::SolidError::Cancelled`] or `OutOfFuel` where the call was stopped or its work
/// budget was spent.
pub(crate) fn locate_points_beside(
    k: &mut Kernel,
    b: &Brep,
    points: &[([f64; 3], f64)],
) -> solidcore::Result<Vec<std::result::Result<Located, LocateFailure>>> {
    if points.len() <= POINTS_BESIDE {
        return unless_stopped(locate_points_with_tolerances(k, b, points));
    }
    let lots = points.chunks(POINTS_BESIDE).collect();
    let located = crate::session::run_parallel(k, lots, |wk, lot| {
        unless_stopped(locate_points_with_tolerances(wk, b, lot))
    })?;
    Ok(located.into_iter().flatten().collect())
}

/// `located`, or the stop (a cancel, a spent work budget) that one of its points met. Every other
/// failure stays its point's own.
fn unless_stopped(
    located: Vec<std::result::Result<Located, LocateFailure>>,
) -> solidcore::Result<Vec<std::result::Result<Located, LocateFailure>>> {
    let stop = located.iter().find_map(|l| match l {
        Err(LocateFailure::Classify(e) | LocateFailure::Region(e)) if e.is_cancelled() => {
            Some(e.clone())
        }
        _ => None,
    });
    stop.map_or(Ok(located), Err)
}

/// One point of [`locate_points`] through `classifier` at zone tolerance `tol`.
fn locate(
    k: &Kernel,
    classifier: &mut BrepClassifier<'_, '_>,
    tol: f64,
    p: [f64; 3],
) -> std::result::Result<Located, LocateFailure> {
    let p = point(p).map_err(|_| LocateFailure::NotFinite)?;
    let pc = classifier
        .point_3d_classify(k, p, tol, true)
        .map_err(LocateFailure::Classify)?;
    located(classifier.brep(), &pc)
}

/// A body's B-rep and the kernel's settings as a [`BodyQueries`] found them: what it made is
/// kept only while both are the same.
#[derive(Debug, PartialEq)]
struct Stood {
    stamps: WriteStamps,
    settings: Settings,
}

impl Stood {
    fn of(k: &Kernel, b: &Brep) -> Self {
        Self {
            stamps: b.write_stamps(),
            settings: Settings::of(k),
        }
    }
}

/// The classifier a [`BodyQueries`] keeps, with the zone tolerance it classifies at.
#[derive(Debug)]
struct KeptClassifier {
    stood: Stood,
    tolerance: f64,
    state: ClassifierState<'static>,
}

/// [`locate_points`] for the one point `p`, through the classifier in `kept` while it is of `b`
/// as it is now, else through one made here. It is left in `kept` for the next point, unless
/// this one fails: a failed solve may leave the classifier's copy half edited.
fn locate_kept(
    k: &Kernel,
    b: &Brep,
    kept: &mut Option<KeptClassifier>,
    p: [f64; 3],
) -> std::result::Result<Located, LocateFailure> {
    let stood = Stood::of(k, b);
    let (tolerance, mut classifier) = match kept.take().filter(|kept| kept.stood == stood) {
        Some(kept) => (kept.tolerance, BrepClassifier::resume(b, kept.state)),
        None => (
            brep_zone_tol_3d(k, b, SmallTopoType::NormalSize),
            BrepClassifier::of_brep(b),
        ),
    };
    let located = locate(k, &mut classifier, tolerance, p)?;
    *kept = Some(KeptClassifier {
        stood,
        tolerance,
        state: classifier.into_state(),
    });
    Ok(located)
}

/// One body asked many questions in a row, where each may depend on the last answer: where rays
/// meet its faces and where points lie. Each answer is the one the body's own call gives
/// ([`Body::face_hits_by_ray`], [`Body::classify_point`]), which is this with nothing kept, and
/// each question is a kernel call of its own, so one that fails, is cancelled or panics fails
/// alone, and other bodies may be asked in between (where a [`Body::probe`] is one call on one
/// body). What the questions share is the work before the answer: the rays' search structures and
/// face caches ([`KeptRays`]), and the classifier with its private copy of the body. A question
/// that finds the body changed since, by another caller or by the UV trims the last ray made, or
/// that follows a failed one, makes them again.
///
/// The body is not locked between questions; `B` is a borrow of it or a handle that keeps it.
#[derive(Debug)]
pub struct BodyQueries<B> {
    body: B,
    rays: Option<(Stood, KeptRays)>,
    classifier: Option<KeptClassifier>,
}

impl<B: std::borrow::Borrow<Body>> BodyQueries<B> {
    /// The queries of `body`; nothing is made until the first question.
    #[must_use]
    pub const fn new(body: B) -> Self {
        Self {
            body,
            rays: None,
            classifier: None,
        }
    }

    /// [`Body::face_hits_by_ray`].
    ///
    /// # Errors
    /// Those of [`Body::face_hits_by_ray`].
    pub fn face_hits_by_ray(
        &mut self,
        order: &Order,
        origin: [f64; 3],
        direction: [f64; 3],
    ) -> Result<Vec<FaceHit>> {
        let ray = Ray::new(point(origin)?, point(direction)?).map_err(|_| Error::Argument)?;
        let rays = &mut self.rays;
        // (the B-rep lent copy on write: a ray whose solves make no trim copies nothing)
        let hits = with_body_rays("face_hits_by_ray", self.body.borrow(), |k, mut b, _| {
            let stood = Stood::of(k, &b);
            let (_, kept) = match rays {
                Some(kept) if kept.0 == stood => kept,
                stale => stale.insert((stood, KeptRays::default())),
            };
            face_hits_lent(k, &mut b, ray, kept)
        });
        if hits.is_err() {
            self.rays = None;
        }
        let hits = hits?;
        let mut hits = hits
            .into_iter()
            .map(|hit| {
                let face = order
                    .faces
                    .iter()
                    .position(|&f| f == hit.face)
                    .ok_or(Error::Exception)?;
                Ok(FaceHit {
                    face,
                    point: array(hit.point),
                    distance: hit.distance,
                    enters: hit.enters,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // ties (one point, one distance) in the record's face order
        hits.sort_by(|p, q| p.distance.total_cmp(&q.distance).then(p.face.cmp(&q.face)));
        Ok(hits)
    }

    /// [`Body::classify_point`].
    ///
    /// # Errors
    /// Those of [`Body::classify_point`].
    pub fn classify_point(&mut self, p: [f64; 3]) -> Result<PointClass> {
        point(p)?;
        self.locate("classify_point", |k, b, kept| {
            Ok(point_class(locate_kept(k, b, kept, p)))
        })?
    }

    /// [`Body::locate_points`] for one point: the call's own failure, or the point's location or
    /// its error.
    ///
    /// # Errors
    /// Those of [`Body::locate_points`].
    pub fn locate_point(&mut self, p: [f64; 3]) -> Result<Result<PointLocation>> {
        if let Err(e) = point(p) {
            return Ok(Err(e));
        }
        // (in an `Option`: the point's own error is no failure of the call, as in a batch)
        self.locate("locate_points", |k, b, kept| {
            Ok(Some(point_location(locate_kept(k, b, kept, p))))
        })?
        .ok_or(Error::Exception)
    }

    /// The call `call` that reads the body with the kept classifier, which a failed call drops.
    fn locate<T: Answer>(
        &mut self,
        call: &'static str,
        read: impl FnOnce(&Kernel, &Brep, &mut Option<KeptClassifier>) -> solidcore::Result<T>,
    ) -> Result<T> {
        let kept = &mut self.classifier;
        let answer = read_body(call, self.body.borrow(), |k, b| read(k, b, &mut *kept));
        if answer.is_err() {
            self.classifier = None;
        }
        answer
    }
}

/// Read a classification against the body that supplied its region ids.
fn located(
    b: &Brep,
    pc: &PointClassification<EntityRef>,
) -> std::result::Result<Located, LocateFailure> {
    match (pc.point_class(), pc.object()) {
        (PointClassType::Vertex | PointClassType::Edge | PointClassType::Face, _) => {
            Ok(Located::OnBoundary)
        }
        (PointClassType::Region, Some(EntityRef::Region(region))) => {
            match region_material(b, region) {
                Ok(m) => Ok(Located::InRegion {
                    region,
                    material: Some(m),
                }),
                Err(solidcore::SolidError::UnsureRegion { .. }) => Ok(Located::InRegion {
                    region,
                    material: None,
                }),
                Err(e) => Err(LocateFailure::Region(e)),
            }
        }
        _ => Err(LocateFailure::Unclassified),
    }
}

/// [`Body::locate_points`]'s location of a point [`locate_points`] placed.
fn point_location(l: std::result::Result<Located, LocateFailure>) -> Result<PointLocation> {
    match l {
        Ok(Located::OnBoundary) => Ok(PointLocation::OnBoundary),
        Ok(Located::InRegion {
            material: Some(true),
            ..
        }) => Ok(PointLocation::Inside),
        Ok(Located::InRegion {
            material: Some(false),
            ..
        }) => Ok(PointLocation::Outside),
        Ok(Located::InRegion {
            region,
            material: None,
        }) => Ok(PointLocation::Unsure {
            region: region.index(),
        }),
        Err(LocateFailure::NotFinite) => Err(Error::Argument),
        Err(LocateFailure::Classify(e) | LocateFailure::Region(e)) => Err(status(e)),
        // Point3DClassify reports only the four classes on success: SM_ERR.
        Err(LocateFailure::Unclassified) => Err(Error::Status(solidcore::error::SM_ERR)),
    }
}

/// [`Body::classify_point`]'s class of a point [`locate_points`] placed: a region the kernel
/// is unsure of is refused by name, never read as outside or inside.
fn point_class(l: std::result::Result<Located, LocateFailure>) -> Result<PointClass> {
    match l {
        Ok(Located::OnBoundary) => Ok(PointClass::OnBoundary),
        Ok(Located::InRegion {
            material: Some(true),
            ..
        }) => Ok(PointClass::Inside),
        Ok(Located::InRegion {
            material: Some(false),
            ..
        }) => Ok(PointClass::Outside),
        Ok(Located::InRegion {
            region,
            material: None,
        }) => Err(Error::UnsureRegion {
            region: region.index(),
        }),
        Err(LocateFailure::NotFinite) => Err(Error::Argument),
        Err(LocateFailure::Classify(e) | LocateFailure::Region(e)) => Err(status(e)),
        // Point3DClassify reports only the four classes above on success: SM_ERR.
        Err(LocateFailure::Unclassified) => Err(Error::Status(solidcore::error::SM_ERR)),
    }
}

/// A distance with its proved rounding bound: the exact distance between the points it was
/// measured between is within `bound` of `value`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distance {
    /// The distance.
    pub value: f64,
    /// The proved bound on its rounding.
    pub bound: f64,
}

impl From<q::Distance> for Distance {
    fn from(d: q::Distance) -> Self {
        Distance {
            value: d.value,
            bound: d.bound,
        }
    }
}

/// One sample of the edge/face gap ([`Body::edge_face_gap_samples`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GapSample {
    /// The edge curve's parameter.
    pub edge_parameter: f64,
    /// The curve's point there.
    pub edge_point: [f64; 3],
    /// The face surface's (u, v) the kernel's drop found.
    pub face_uv: [f64; 2],
    /// The surface's point there.
    pub face_point: [f64; 3],
    /// The distance between the two points as evaluated, with its proved rounding bound (the face
    /// point is the evaluator's, rounded: alone it bounds nothing about the surface).
    pub distance: Distance,
    /// A proved upper bound on the edge point's distance to the surface, from the enclosure of
    /// the exact surface point at `face_uv`; `None` where the kernel does not enclose the
    /// surface (the sample is then a sample only). Not the nearest point's distance: the drop
    /// may not have found the nearest point.
    pub surface_bound: Option<f64>,
}

/// An edge as [`Body::curve_on_edges`] reads it: its curve, its interval and whether it is closed
/// (one vertex at both ends).
type EdgeSpan<'a> = (&'a Curve, &'a Extent1d, bool);

/// The point of an edge nearest a point ([`Body::edge_closest_point`]), or where it meets a curve
/// ([`Body::edge_meets_curve`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgePoint {
    /// The point on the edge.
    pub point: [f64; 3],
    /// The edge curve's parameter there.
    pub parameter: f64,
    /// The kernel solve's distance (not certified: a local solve's) from the point, or to the
    /// curve's point there.
    pub distance: f64,
}

/// The point of an edge nearest a ray ([`Body::edge_closest_to_ray`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeRayPoint {
    /// The point on the edge.
    pub point: [f64; 3],
    /// The edge curve's parameter there.
    pub parameter: f64,
    /// The ray's point nearest it.
    pub on_ray: [f64; 3],
    /// The kernel solve's distance between the two (not certified: a solve's).
    pub distance: f64,
}

/// Distance to the first solid on the ray. A point on or inside any support
/// already meets it. Both queries run on the kernel holding each solid.
///
/// # Errors
/// Propagates a failed classification or ray query.
pub fn first_support_distance<B: Copy, E, H: IntoIterator<Item = f64>>(
    solids: impl IntoIterator<Item = B>,
    origin: solidcore_record::Vec3,
    direction: solidcore_record::Vec3,
    outside: impl Fn(B, solidcore_record::Vec3) -> std::result::Result<bool, E>,
    hits: impl Fn(B, [f64; 3], [f64; 3]) -> std::result::Result<H, E>,
) -> std::result::Result<Option<f64>, E> {
    let mut nearest = None;
    for body in solids {
        if !outside(body, origin)? {
            return Ok(Some(0.));
        }
        for distance in hits(body, origin.into(), direction.into())? {
            if distance.is_finite() && distance > 0. && nearest.is_none_or(|d| distance < d) {
                nearest = Some(distance);
            }
        }
    }
    Ok(nearest)
}

/// A point where a ray meets a face ([`Body::face_hits_by_ray`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceHit {
    /// The record face.
    pub face: usize,
    /// The point on the ray where it meets the face.
    pub point: [f64; 3],
    /// The distance from the ray's origin to the point, along the ray.
    pub distance: f64,
    /// Whether the ray goes into the material there (`true`) or out of it
    /// ([`solidcore::query::brep::FaceHit::enters`]); `None` where it is not told.
    pub enters: Option<bool>,
}

/// The first face a ray meets ([`Body::face_hit_by_ray`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceRayHit {
    /// The record face.
    pub face: usize,
    /// The point where the ray meets it, on the face's surface.
    pub point: [f64; 3],
    /// The face's (u, v) there, as [`crate::face_surface::FaceSurface`] evaluates them.
    pub uv: [f64; 2],
    /// The distance from the ray's origin to the point, along the ray.
    pub distance: f64,
}

/// A place where a line meets a face ([`Body::face_line_hits`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceLineHit {
    /// The point on the line, at `parameter`.
    pub point: [f64; 3],
    /// The face's (u, v) there, as [`crate::face_surface::FaceSurface`] evaluates them.
    pub uv: [f64; 2],
    /// The signed distance along the line's unit direction from its given point.
    pub parameter: f64,
}

/// An edge's curve over the edge's own interval, copied out of its body ([`Body::edge_curve`]) to
/// be measured against faces and edges of any body ([`Body::closest_to_curve`]).
#[derive(Debug)]
pub struct EdgeCurve {
    curve: Curve,
    interval: Extent1d,
}

impl Answer for EdgeCurve {}
impl Answer for MembersClosest {}

/// The answer of [`Body::closest_to_points`] and [`Body::closest_on_faces`] inside their kernel
/// call: no refusal, whatever each point found.
struct Measured(Vec<Option<MembersClosest>>);
impl Answer for Measured {}

/// What each point of a many-point solve found: `None` for one that could not be measured.
fn each_measured(found: Vec<solidcore::Result<q::MembersClosest>>) -> solidcore::Result<Measured> {
    let mut measured = Vec::new();
    for c in found {
        measured.push(match c {
            Ok(c) => Some(MembersClosest {
                distance: c.distance,
                from: array(c.on_probe),
                to: array(c.on_members),
                unproved: c.unproved,
            }),
            // (the kernel ends its call on a stop, so no point brings one here today.
            // Kept on purpose: a point's error can be a stop by its type, and a stop is
            // never mapped to a point that could not be measured)
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => None,
        });
    }
    Ok(Measured(measured))
}

/// The closest points of selected exact geometry ([`Body::closest_to_curve`],
/// [`Body::closest_to_point`], [`Body::closest_faces`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MembersClosest {
    /// The kernel solve's distance between the two points (not certified: a solve's).
    pub distance: f64,
    /// On the first selection: its curve, point or trimmed faces.
    pub from: [f64; 3],
    /// On the faces (as they are trimmed) or edges (over their intervals).
    pub to: [f64; 3],
    /// How much nearer than `distance` a curve and edges could still be, where the search stopped
    /// before it proved the distance ([`Body::closest_to_curve`]): infinite where nothing is known,
    /// 0 where it is proved to 1e-6, for a point and where faces are measured.
    pub unproved: f64,
}

/// The entity a ray meets first ([`Body::fire_ray`]), by its index in the body's record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RayEntity {
    /// Record face `i`.
    Face(usize),
    /// Record edge `i`.
    Edge(usize),
    /// Record vertex `i`.
    Vertex(usize),
}

/// Where a ray first meets a body ([`Body::fire_ray`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RayHit {
    /// The face, edge or vertex it meets.
    pub entity: RayEntity,
    /// The distance from the ray's origin along its unit direction: the hit point is
    /// `origin + distance · direction / |direction|`.
    pub distance: f64,
}

/// The record entity the kernel's `entity` a ray met stands for in `order`
/// ([`Body::fire_ray`], [`Body::fire_rays`]).
///
/// # Errors
/// [`Error::Argument`] for an entity `order` does not hold, or one that is no face, edge or
/// vertex.
fn ray_entity(order: &Order, entity: EntityRef) -> Result<RayEntity> {
    /// Where kernel entity `id` stands in the record's `list`.
    fn at<T: PartialEq>(list: &[T], id: &T) -> Result<usize> {
        list.iter().position(|x| x == id).ok_or(Error::Argument)
    }
    match entity {
        EntityRef::Face(f) => Ok(RayEntity::Face(at(&order.faces, &f)?)),
        EntityRef::Edge(e) => Ok(RayEntity::Edge(at(&order.edges, &e)?)),
        EntityRef::Vertex(v) => Ok(RayEntity::Vertex(at(&order.vertices, &v)?)),
        _ => Err(Error::Argument),
    }
}

/// A face's area and the centroid of that area ([`Body::face_centroid`]), from one
/// integration. **Estimated, not proved** ([`MassPropertiesEstimate`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceCentroid {
    /// The face's area.
    pub area: f64,
    /// The centroid of its area.
    pub centroid: [f64; 3],
}

impl FaceCentroid {
    /// The kernel's answer, refused where it is not finite.
    fn finite((area, centroid): (f64, Point3)) -> Result<Self> {
        let c = FaceCentroid {
            area,
            centroid: array(centroid),
        };
        if !c.area.is_finite() || !c.centroid.iter().all(|x| x.is_finite()) {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok(c)
    }
}

/// A record face of a body: one side of [`Body::faces_cross_at`].
#[derive(Clone, Copy, Debug)]
pub struct FaceIn<'a> {
    /// The body.
    pub body: &'a Body,
    /// The order numbering the body's record.
    pub order: &'a Order,
    /// The record face.
    pub face: usize,
}

/// A unit normal with its proved bound: the exact unit normal is within `bound` of `value`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Normal {
    /// The unit normal.
    pub value: [f64; 3],
    /// The proved bound on its distance from the exact one.
    pub bound: f64,
}

/// What [`Body::faces_in_balls`] is asked: a face, one of its points, and a ball about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceBall {
    /// The record face.
    pub face: usize,
    /// A point on it, in the ball.
    pub on: [f64; 3],
    /// The middle of the ball.
    pub centre: [f64; 3],
    /// Its radius; 0 to ask for the normal alone.
    pub radius: f64,
    /// A line through its middle, as how far it runs either way of it ([`FaceInBall::beside`]).
    pub line: [f64; 3],
}

/// What a face is like in a ball ([`Body::faces_in_balls`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceInBall {
    /// Its outward unit normal at the ball's [`FaceBall::on`], as [`Body::face_normal_at_point`]
    /// gives it.
    pub normal: Normal,
    /// No border of the face is nearer the ball's middle than this; infinite for a face without
    /// one (a seam is none), and 0 where that is not known.
    pub room: f64,
    /// No point of the ball's line ([`FaceBall::line`]) is further from the face's borders than
    /// this; infinite where they do not run beside it within the ball's radius.
    pub beside: f64,
    /// A proved bound of how much the normal turns (radians) between any two points of the face's
    /// surface in the ball that are joined to [`FaceBall::on`] inside it; `None` where the kernel
    /// has none (a blend's surface and offsets of one, a pole).
    pub turn: Option<f64>,
}

/// The distance between two points, with its proved rounding bound
/// (`query::api_queries::point_distance`).
///
/// # Errors
/// [`Error::Argument`] for a coordinate that is not finite; the kernel's refusal of a distance
/// that overflows.
pub fn point_distance(a: [f64; 3], b: [f64; 3]) -> Result<Distance> {
    let (a, b) = (point(a)?, point(b)?);
    q::point_distance(a, b).map(Distance::from).map_err(status)
}

/// The centre of the tight 3D box around the finite input points.
pub fn point_bounds_center(points: impl IntoIterator<Item = [f64; 3]>) -> Option<[f64; 3]> {
    Extent3d::point_bounds_center(points.into_iter().map(Vec3::from_array)).map(Vec3::to_array)
}

/// The least-squares plane through `points` within `tol`: a point on it and its normal, `None`
/// for a set that is a point or a line.
///
/// # Errors
/// The kernel's refusal of the point set.
pub fn best_fit_plane(points: &[[f64; 3]], tol: f64) -> Result<Option<([f64; 3], [f64; 3])>> {
    use solidcore::geom::geom_utility::p1::PointSetType;
    let kernel: Vec<Point3> = points
        .iter()
        .map(|p| Point3::new(p[0], p[1], p[2]))
        .collect();
    let raw = solidcore::geom::geom_utility::p2::best_fit_plane_to_points(&kernel, tol)
        .map_err(status)?;
    Ok(
        matches!(raw.set_type, PointSetType::Planar | PointSetType::Scattered)
            .then(|| (raw.point.to_array(), raw.normal.to_array())),
    )
}

/// The finite point where the line meets a plane.
pub fn line_plane_point(
    plane: &solidcore_record::Plane,
    origin: solidcore_record::Vec3,
    direction: solidcore_record::Vec3,
) -> Option<solidcore_record::Vec3> {
    use solidcore_convert::{record_vec3, vec3};
    solidcore::geom::geom_utility::line_plane_point(
        vec3(origin),
        vec3(direction),
        vec3(plane.origin),
        vec3(plane.x),
        vec3(plane.y),
    )
    .map(record_vec3)
}

/// Approximate a polyline within the given tolerance and merge points closer than `min_step`.
pub fn simplify_polyline(
    points: &[solidcore_record::Vec3],
    tolerance: f64,
    min_step: f64,
) -> Vec<solidcore_record::Vec3> {
    use solidcore_convert::{record_vec3, vec3};
    let points: Vec<_> = points.iter().copied().map(vec3).collect();
    solidcore::geom::polyline::simplify(&points, tolerance, min_step)
        .into_iter()
        .map(record_vec3)
        .collect()
}

/// A 2D point set's centroid and mean distance from that centroid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointSetSummary {
    /// The arithmetic mean of the input points.
    pub centroid: [f64; 2],
    /// The arithmetic mean of each point's distance from `centroid`.
    pub mean_distance: f64,
}

/// The arithmetic centroid and mean radial distance of a non-empty point set.
pub fn centroid_and_mean_radius(points: &[[f64; 2]]) -> Result<PointSetSummary> {
    let points = points
        .iter()
        .copied()
        .map(point2)
        .collect::<Result<Vec<_>>>()?;
    let summary = solidcore::math::centroid_and_mean_radius(&points).map_err(status)?;
    Ok(PointSetSummary {
        centroid: summary.centroid.to_array(),
        mean_distance: summary.mean_distance,
    })
}

/// The vector from point `from` to point `to`.
pub fn point_displacement(from: [f64; 2], to: [f64; 2]) -> Result<[f64; 2]> {
    let (from, to) = (point2(from)?, point2(to)?);
    q::point_displacement(from, to)
        .map(solidcore::Vec2::to_array)
        .map_err(status)
}

/// Axis-aligned bounding box `(min, max)` of a 2D polyline.
pub fn polyline_2d_bounds(points: &[[f64; 2]]) -> Result<Option<([f64; 2], [f64; 2])>> {
    let pts: Vec<_> = points
        .iter()
        .copied()
        .map(point2)
        .collect::<Result<Vec<_>>>()?;
    Ok(q::polyline_2d_bounds(&pts)
        .map_err(status)?
        .map(|(lo, hi)| (lo.to_array(), hi.to_array())))
}

/// Distance and closest point from `point` to a 2D polyline.
pub fn polyline_2d_closest_point(
    point: [f64; 2],
    points: &[[f64; 2]],
) -> Result<Option<(f64, [f64; 2])>> {
    let p = point2(point)?;
    let pts: Vec<_> = points
        .iter()
        .copied()
        .map(point2)
        .collect::<Result<Vec<_>>>()?;
    Ok(q::polyline_2d_closest_point(p, &pts)
        .map_err(status)?
        .map(|(d, q)| (d, q.to_array())))
}

/// Intersection point of two 2D segments within tolerance `tol`.
pub fn segment_2d_intersection(
    a1: [f64; 2],
    a2: [f64; 2],
    b1: [f64; 2],
    b2: [f64; 2],
    tol: f64,
) -> Result<Option<[f64; 2]>> {
    Ok(
        q::segment_2d_intersection(point2(a1)?, point2(a2)?, point2(b1)?, point2(b2)?, tol)
            .map_err(status)?
            .map(solidcore::Point2::to_array),
    )
}

/// A point of the trace inside the axis's linearly varying radius, including its round caps.
pub fn segment_band_contact(
    trace: [[f64; 2]; 2],
    axis: [[f64; 2]; 2],
    radii: [f64; 2],
) -> Option<[f64; 2]> {
    solidcore::geom::segment_band::contact(
        trace.map(solidcore::Vec2::from_array),
        axis.map(solidcore::Vec2::from_array),
        radii,
    )
    .map(solidcore::Vec2::to_array)
}

/// All segment-segment intersections between two 2D polylines within tolerance `tol`.
pub fn polyline_2d_crossings(a: &[[f64; 2]], b: &[[f64; 2]], tol: f64) -> Result<Vec<[f64; 2]>> {
    let pa: Vec<_> = a.iter().copied().map(point2).collect::<Result<Vec<_>>>()?;
    let pb: Vec<_> = b.iter().copied().map(point2).collect::<Result<Vec<_>>>()?;
    Ok(q::polyline_2d_crossings(&pa, &pb, tol)
        .map_err(status)?
        .into_iter()
        .map(solidcore::Point2::to_array)
        .collect())
}

/// Analytic 2D tangent contact point between segment `[a, b]` and circle `(center, radius)`.
pub fn tangent_contact_line_circle_2d(
    a: [f64; 2],
    b: [f64; 2],
    center: [f64; 2],
    radius: f64,
    tol: f64,
) -> Result<Option<[f64; 2]>> {
    Ok(
        q::tangent_contact_line_circle_2d(point2(a)?, point2(b)?, point2(center)?, radius, tol)
            .map_err(status)?
            .map(solidcore::Point2::to_array),
    )
}

/// Analytic 2D tangent contact point between two circles `(c1, r1)` and `(c2, r2)`.
pub fn tangent_contact_circle_circle_2d(
    c1: [f64; 2],
    r1: f64,
    c2: [f64; 2],
    r2: f64,
    tol: f64,
) -> Result<Option<[f64; 2]>> {
    Ok(
        q::tangent_contact_circle_circle_2d(point2(c1)?, r1, point2(c2)?, r2, tol)
            .map_err(status)?
            .map(solidcore::Point2::to_array),
    )
}

/// The largest distance from `p` to a point of the box `[lo, hi]`: to its farthest corner
/// (`query::api_queries::box_max_distance_to_point`).
///
/// # Errors
/// [`Error::Argument`] for a coordinate that is not finite.
pub fn box_max_distance_to_point(lo: [f64; 3], hi: [f64; 3], p: [f64; 3]) -> Result<f64> {
    q::box_max_distance_to_point(point(lo)?, point(hi)?, point(p)?).map_err(status)
}

/// What an extension's least length is measured to ([`reach_to`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Toward {
    /// The plane through `origin` square to `normal` (any length).
    Plane {
        /// A point of the plane.
        origin: [f64; 3],
        /// Its normal.
        normal: [f64; 3],
    },
    /// What lies within the box `[lo, hi]` (a target's bounds).
    Box {
        /// The box's least corner.
        lo: [f64; 3],
        /// Its greatest corner.
        hi: [f64; 3],
    },
}

/// The least length an extension from the points `from` (on the edges it grows past) runs to
/// reach `toward` from each: the farthest of them from it, a path on a surface being never
/// shorter than the straight distance (`query::api_queries::farthest_from_plane`,
/// `farthest_from_box`). 0 for no points, or a point already within the box.
///
/// # Errors
/// [`Error::Argument`] for a coordinate that is not finite; the kernel's refusal of a normal of
/// no length ([`Error::Refused`]).
pub fn reach_to(from: &[[f64; 3]], toward: Toward) -> Result<f64> {
    let from = from.iter().map(|p| point(*p)).collect::<Result<Vec<_>>>()?;
    match toward {
        Toward::Plane { origin, normal } => {
            q::farthest_from_plane(&from, point(origin)?, point(normal)?).map_err(status)
        }
        Toward::Box { lo, hi } => {
            q::farthest_from_box(&from, point(lo)?, point(hi)?).map_err(status)
        }
    }
}

/// Whether two points meet: their distance is within `tol` (the rounded distance of
/// [`point_distance`], not more than `tol`).
///
/// # Errors
/// Those of [`point_distance`].
pub fn points_meet(a: [f64; 3], b: [f64; 3], tol: f64) -> Result<bool> {
    Ok(point_distance(a, b)?.value <= tol)
}

/// Why [`turn_to_parallel`] cannot answer a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParallelTurnError {
    /// The given normal is not square to the axis.
    NotASide,
    /// The axis, normal or line is a zero or non-finite vector.
    NotALine,
    /// The line runs along the axis: turning about the axis never makes a perpendicular direction
    /// parallel to it.
    AlongAxis,
}

/// A normal is square to the axis within this (a dot product of unit vectors).
const SQUARE_NORMAL_TOL: f64 = 1e-6;
/// A line this close to the axis (radians) is along it.
const ALONG_AXIS_TOL: f64 = 1e-9;

/// The turn (radians, in (-PI/2, PI/2]) about `axis` that makes a direction square to `axis`
/// (with normal `face_normal`) parallel to `line`.
///
/// # Errors
///
/// [`ParallelTurnError`], see its variants.
pub fn turn_to_parallel(
    axis: [f64; 3],
    face_normal: [f64; 3],
    line: [f64; 3],
) -> std::result::Result<f64, ParallelTurnError> {
    let m = solidcore::query::edge_turn::turn_to_parallel(
        Vec3::from(axis),
        Vec3::from(face_normal),
        Vec3::from(line),
    )
    .map_err(|_| ParallelTurnError::NotALine)?;
    if m.normal_along_axis > SQUARE_NORMAL_TOL {
        return Err(ParallelTurnError::NotASide);
    }
    if m.line_off_axis < ALONG_AXIS_TOL {
        return Err(ParallelTurnError::AlongAxis);
    }
    Ok(m.turn)
}

/// Whether two 3D directions agree within cosine threshold `min_cos` (`a·b >= min_cos`, or
/// `|a·b| >= min_cos` when `unsigned` is true).
#[must_use]
pub fn directions_aligned(a: [f64; 3], b: [f64; 3], min_cos: f64, unsigned: bool) -> bool {
    solidcore::query::edge_turn::directions_aligned(Vec3::from(a), Vec3::from(b), min_cos, unsigned)
}

/// The cosine of the angle between two unit directions (`query::edge_turn::cosine_between`).
#[must_use]
pub fn cosine_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    solidcore::query::edge_turn::cosine_between(Vec3::from(a), Vec3::from(b))
}

/// How far `to` lies from `from` along the unit direction `dir`, either way
/// (`query::edge_turn::distance_along`).
#[must_use]
pub fn distance_along(from: [f64; 3], dir: [f64; 3], to: [f64; 3]) -> f64 {
    solidcore::query::edge_turn::distance_along(Vec3::from(from), Vec3::from(dir), Vec3::from(to))
}

/// How far point `p` lies from the line where two planes meet, each given by a point and a unit
/// normal; `None` for parallel planes (`query::edge_turn::distance_to_meeting_line`).
#[must_use]
pub fn distance_to_meeting_line(
    p: [f64; 3],
    one: ([f64; 3], [f64; 3]),
    two: ([f64; 3], [f64; 3]),
) -> Option<f64> {
    let plane = |(on, normal): ([f64; 3], [f64; 3])| (Vec3::from(on), Vec3::from(normal));
    solidcore::query::edge_turn::distance_to_meeting_line(Vec3::from(p), plane(one), plane(two))
}

/// The four points `off` from both of two lines crossing at `at` along `u` and `v`, one in each
/// angle between them; `None` where a direction has no length or the sine between the two is below
/// `least_sine` (`query::edge_turn::points_beside_crossing`).
#[must_use]
pub fn points_beside_crossing(
    at: [f64; 3],
    [u, v]: [[f64; 3]; 2],
    off: f64,
    least_sine: f64,
) -> Option<[[f64; 3]; 4]> {
    let [at, u, v] = [at, u, v].map(Vec3::from);
    solidcore::query::edge_turn::points_beside_crossing(at, u, v, off, least_sine)
        .map(|points| points.map(array))
}

/// How far two stretches of one line overlap: each of `a` and `b` is an axis (origin, direction)
/// and a span along it from its origin; 0 unless the axes are one line within `dist_tol` and
/// `turn_tol` (`query::edge_turn::coaxial_overlap`).
#[must_use]
pub fn coaxial_overlap(
    a: ([f64; 3], [f64; 3], (f64, f64)),
    b: ([f64; 3], [f64; 3], (f64, f64)),
    dist_tol: f64,
    turn_tol: f64,
) -> f64 {
    let axis =
        |(o, d, span): ([f64; 3], [f64; 3], (f64, f64))| (Vec3::from(o), Vec3::from(d), span);
    solidcore::query::edge_turn::coaxial_overlap(axis(a), axis(b), dist_tol, turn_tol)
}

/// The angle in degrees, from 0 to 180, between two directions (their lengths do not matter),
/// exact for the tiny angles a leaning hole's axis makes with its face's normal
/// (`query::edge_turn::angle_between_deg`).
#[must_use]
pub fn angle_between_deg(a: [f64; 3], b: [f64; 3]) -> f64 {
    solidcore::query::edge_turn::angle_between_deg(Vec3::from(a), Vec3::from(b))
}

/// How far two round bars that join have to be lengthened, both by as much, for their flat ends to
/// stand a wall apart, where the edge the ends share lies in a hollow's `wall` alone; `None` for any
/// other two ends. Each end is its centre, the unit axis out of the bar and the bar's radius
/// (`query::edge_turn::bar_ends_part_after`).
#[must_use]
pub fn bar_ends_part_after(ends: [([f64; 3], [f64; 3], f64); 2], wall: f64) -> Option<f64> {
    let end = |(centre, axis, radius): ([f64; 3], [f64; 3], f64)| {
        (Vec3::from(centre), Vec3::from(axis), radius)
    };
    solidcore::query::edge_turn::bar_ends_part_after(ends.map(end), wall)
}

/// How far point `p` lies from the line through `origin` along the direction `dir`
/// (`query::edge_turn::distance_to_line`).
#[must_use]
pub fn distance_to_line(origin: [f64; 3], dir: [f64; 3], p: [f64; 3]) -> f64 {
    solidcore::query::edge_turn::distance_to_line(
        Vec3::from(origin),
        Vec3::from(dir),
        Vec3::from(p),
    )
}

/// The radius of a cone of half angle `half_angle` (radians) at `from_apex` along its axis from
/// the apex (`query::edge_turn::cone_radius`).
#[must_use]
pub fn cone_radius(from_apex: f64, half_angle: f64) -> f64 {
    solidcore::query::edge_turn::cone_radius(from_apex, half_angle)
}

/// How far a frame's origin and Z axis moved between two column-major 4×4 transforms:
/// `(origin_shift_mm, z_angle_deg)`.
#[must_use]
pub fn frame_z_deviation(before: &[[f64; 4]; 4], after: &[[f64; 4]; 4]) -> (f64, f64) {
    solidcore::query::edge_turn::frame_z_deviation(before, after)
}

/// How far two rigid column-major 4×4 transforms differ: `(translation_mm, rotation_deg)`.
#[must_use]
pub fn rigid_pose_delta(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> (f64, f64) {
    solidcore::query::edge_turn::rigid_pose_delta(a, b)
}

/// Whether the endless line through `origin` along `dir` meets the box with corners `min` and
/// `max`, each side counting `share` of the box's size beyond it
/// (`query::api_queries::line_meets_box`). Never for a zero `dir`.
///
/// # Errors
/// [`Error::Argument`] for a coordinate, or a `share`, that is not finite.
pub fn line_meets_box(
    min: [f64; 3],
    max: [f64; 3],
    origin: [f64; 3],
    dir: [f64; 3],
    share: f64,
) -> Result<bool> {
    if !share.is_finite() {
        return Err(Error::Argument);
    }
    let (min, max, origin, dir) = (point(min)?, point(max)?, point(origin)?, point(dir)?);
    q::line_meets_box(min, max, origin, dir, share).map_err(status)
}

impl Body {
    /// Mass properties at `relative_accuracy` (the kernel's rule: finite and positive, clamped
    /// to [1e-8, 1e-1]): the sum over the body's material regions, so several lumps, or lumps
    /// touching along edges or at points, measure too, with the area of sheet faces counted
    /// ([`MassPropertiesEstimate::area`]). A body with no material (a sheet, an open shell)
    /// has volume 0 and no inertia, its faces' area and the centroid of that area.
    /// **Estimated, not proved** ([`MassPropertiesEstimate`]).
    ///
    /// # Errors
    /// [`Error::Refused`], in the kernel's words, for an accuracy it refuses, no mass or no area,
    /// or a result that is not finite; [`Error::Status`] `SM_ERR_NOT_CONVERGING` when the
    /// integration does not converge (the kernel's `NotConverged`); [`Error::Degenerate`] for
    /// an integrand that is not finite; [`Error::Unsupported`] for a span the integrator took
    /// no step over; [`Error::UnsureRegion`] for a region the kernel is unsure is material.
    pub fn mass_properties(&self, relative_accuracy: f64) -> Result<MassPropertiesEstimate> {
        let request = MassPropertyRequest::centroidal();
        let r = read_else_make(
            "mass_properties",
            self,
            |k, b| {
                centroidal_properties(|attrs| {
                    brep_mass_properties_estimated_prepared(
                        k,
                        b,
                        relative_accuracy,
                        &request,
                        attrs,
                    )
                })
            },
            |k, b| {
                centroidal_properties(|attrs| {
                    brep_mass_properties_estimated(k, b, relative_accuracy, &request, attrs)
                })
            },
        )??;
        Ok(MassPropertiesEstimate {
            requested_accuracy: r.requested_accuracy,
            area: r.area,
            volume: r.volume,
            centroid: array(r.centroid),
            moments: array(r.inertia),
            products: array(r.products),
            tensor: r.inertia_tensor(),
        })
    }

    /// Whether the body surely encloses a positive volume, decided at a fraction of
    /// [`Body::mass_properties`]' work ([`brep_clearly_encloses_volume`]) and leaving on the body
    /// what that leaves. `false` says nothing (a thin shell, a body turned inside out, one with
    /// loose edges): [`Body::mass_properties`] then decides.
    ///
    /// # Errors
    /// [`Error::UnsureRegion`] for a region the kernel is unsure is material; the kernel's error.
    pub fn clearly_encloses_volume(&self) -> Result<bool> {
        read_else_make(
            "clearly_encloses_volume",
            self,
            |k, b| brep_clearly_encloses_volume_prepared(k, b),
            |k, b| brep_clearly_encloses_volume(k, b),
        )?
    }

    /// Every face's area, each counted once (sheets, open shells and partitions between two
    /// material regions too: unlike [`MassPropertiesEstimate::area`], which leaves the
    /// partitions out), at `relative_accuracy` (the kernel's rule: finite and positive,
    /// clamped to [1e-8, 1e-1]), integrated about the world origin. **Estimated, not proved**
    /// ([`MassPropertiesEstimate`]).
    ///
    /// # Errors
    /// [`Error::Refused`] for an accuracy the kernel refuses, in its words; [`Error::Status`]
    /// `SM_ERR_INVALID_INPUT` for an area that is not finite; the kernel's error.
    pub fn area(&self, relative_accuracy: f64) -> Result<f64> {
        let about = AreaAbout::Point(Point3::ZERO);
        let a = read_else_make(
            "area",
            self,
            |k, b| brep_area_about_prepared(k, b, relative_accuracy, about),
            |k, b| brep_area_about(k, b, relative_accuracy, about),
        )??;
        if !a.is_finite() {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok(a)
    }

    /// The exact axis-aligned box, least corner then greatest (`SmBrep::CalculateTightBoundingBox`):
    /// the extrema of every vertex, edge and face on its exact curve or surface.
    ///
    /// # Errors
    /// The kernel's error; [`Error::Status`] `SM_ERR_INVALID_INPUT` for no box (not finite, or
    /// its corners out of order).
    pub fn bounds(&self) -> Result<([f64; 3], [f64; 3])> {
        let x = read_body("bounds", self, |k, b| brep_bounding_box(k, b, true))?;
        let (lo, hi) = (array(x.min()), array(x.max()));
        let finite = lo.iter().chain(&hi).all(|v| v.is_finite());
        if !finite || lo.iter().zip(&hi).any(|(a, b)| a > b) {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok((lo, hi))
    }

    /// A box around the whole body, not tight (`SmBrep::CalculateBoundingBox`): the union of its
    /// vertices and of its edges' and faces' own enclosing boxes, each grown by the entity's
    /// tolerance, the box the ray tracer's grid is built on. No extremum is solved for it, so it
    /// costs far less than [`Body::bounds`]; every point of the body lies inside it.
    ///
    /// # Errors
    /// As [`Body::bounds`].
    pub fn loose_bounds(&self) -> Result<([f64; 3], [f64; 3])> {
        let x = read_body("loose_bounds", self, |k, b| brep_bounding_box(k, b, false))?;
        let (lo, hi) = (array(x.min()), array(x.max()));
        let finite = lo.iter().chain(&hi).all(|v| v.is_finite());
        if !finite || lo.iter().zip(&hi).any(|(a, b)| a > b) {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok((lo, hi))
    }

    /// A box around the whole body for culling rays, with no extremum solved: [`Body::loose_bounds`]
    /// widened by the surface box of each face that is linear in one direction
    /// (`solidcore::query::api_queries::brep_ray_box`), so it also holds such a face where it
    /// bulges between interior knots, however the loose box is made.
    ///
    /// # Errors
    /// As [`Body::bounds`].
    pub fn ray_bounds(&self) -> Result<([f64; 3], [f64; 3])> {
        let x = read_body("ray_bounds", self, |k, b| {
            solidcore::query::api_queries::brep_ray_box(k, b)
        })?;
        let (lo, hi) = (array(x.min()), array(x.max()));
        let finite = lo.iter().chain(&hi).all(|v| v.is_finite());
        if !finite || lo.iter().zip(&hi).any(|(a, b)| a > b) {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok((lo, hi))
    }

    /// Which way a closed shell faces, told by a ray: `Some(true)` where the first face a ray
    /// from outside [`Body::loose_bounds`] meets, inside the face (not at an edge or a vertex)
    /// and clear of grazing it (`|n . d|` above `1e-3` past the normal's bound), faces against
    /// the ray, so out of what the shell encloses; `Some(false)` where it faces along it. Up to
    /// three skew rays at the box's middle; `None` where none tells. For a closed shell that
    /// its faces use each edge of once each way round (so it faces out everywhere or nowhere),
    /// the sign of the volume it encloses.
    ///
    /// # Errors
    /// Those of [`Body::loose_bounds`] and [`Body::face_normal_at_point`]; a ray the kernel
    /// cannot fire tells nothing.
    pub fn faces_out_by_ray(&self, order: &Order) -> Result<Option<bool>> {
        let (lo, hi) = self.loose_bounds()?;
        let (lo, hi) = (point(lo)?, point(hi)?);
        for i in 0..3 {
            let Some((origin, dir)) = solidcore::math::skew_ray_at_box(lo, hi, i) else {
                continue;
            };
            let Ok(Some(hit)) = self.fire_ray(order, array(origin), array(dir)) else {
                continue;
            };
            let RayEntity::Face(face) = hit.entity else {
                continue;
            };
            let at = solidcore::math::ray_point(origin, dir, hit.distance);
            let Some(n) = self.face_normal_at_point(order, face, array(at))? else {
                continue;
            };
            if let Some(out) = solidcore::math::faces_against_ray(point(n.value)?, n.bound, dir) {
                return Ok(Some(out));
            }
        }
        Ok(None)
    }

    /// How far the body reaches along the normal of the plane through `origin` with axes `x`
    /// and `y` (`x × y` made unit), measured from that plane: the least and the greatest level
    /// of its points, `[low, high]`. A copy of the body is moved rigidly into the plane's own
    /// frame ([`solidcore::Transform::into_plane_frame`]: the normal becomes Z) and its exact box
    /// read there ([`Body::bounds`]'s), so the span is the body's own, not the shadow of its
    /// world box. The body is unchanged.
    ///
    /// # Errors
    /// [`Error::Argument`] for an entry that is not finite, an axis of no length or axes along
    /// one line (the kernel's refusal); [`Error::Status`] `SM_ERR_INVALID_INPUT` for no box;
    /// the kernel's error.
    pub fn levels_along(&self, origin: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Result<[f64; 2]> {
        let to_plane = solidcore::Transform::into_plane_frame(point(origin)?, point(x)?, point(y)?)
            .map_err(|_| Error::Argument)?
            .m;
        let span = measure_body("levels_along", self, |k, b| {
            transform_matrix(k, b, &to_plane, true)?;
            brep_bounding_box(k, b, true)
        })?;
        let (lo, hi) = (span.min().z, span.max().z);
        if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok([lo, hi])
    }

    /// Outer radii of exact sections normal to the axis, in runs of `[height, radius]`.
    /// `None` if a tilted body exceeds the exact section budget.
    ///
    /// # Errors
    /// An invalid axis or a failed section or distance query.
    pub fn radial_profile(
        &self,
        origin: [f64; 3],
        direction: [f64; 3],
        intervals: u16,
        tolerance: f64,
    ) -> Result<Option<Vec<Vec<[f64; 2]>>>> {
        let origin = point(origin)?;
        let direction = point(direction)?;
        measure_body("radial_profile", self, |k, b| {
            let axis = solidcore::geom::datum::Line::new(origin, direction)?;
            solidcore::topology::brep::planar_section::radial_profile(
                k, b, axis, intervals, tolerance,
            )
        })
    }

    /// The samples of the kernel's edge/face gap for record edge `edge` and record face `face`
    /// (`order`): the edge's curve over its interval against the face's surface over that
    /// surface's own domain. Each sample gives its points, their distance and, where the kernel
    /// encloses the surface, a proved upper bound on the curve point's distance to it; the
    /// largest sample is NOT the edge's largest gap (the curve is not bounded between samples).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges or faces; the kernel's error.
    pub fn edge_face_gap_samples(
        &self,
        order: &Order,
        edge: usize,
        face: usize,
    ) -> Result<Vec<GapSample>> {
        let (e, f) = (order::edge(order, edge)?, order::face(order, face)?);
        let samples = read_body("edge_face_gap_samples", self, |k, b| {
            edge_face_gap_samples(k, b, e, f)
        })?;
        Ok(samples
            .into_iter()
            .map(|s| GapSample {
                edge_parameter: s.edge_parameter,
                edge_point: array(s.edge_point),
                face_uv: [s.face_uv.x, s.face_uv.y],
                face_point: array(s.face_point),
                distance: s.distance.into(),
                surface_bound: s.surface_bound,
            })
            .collect())
    }

    /// The largest of the kernel's gap samples between record edge `edge` and record face
    /// `face` (`order`): `SmEdgeuse::CalcMaxEdgeFaceGap`'s `SmCrvSrfGapFunction`, 20 samples of
    /// the edge's curve over its interval against the face's surface, the longest one's length.
    /// The largest sample, not a bound on the edge's largest gap (the curve is not bounded
    /// between samples: [`Body::edge_face_gap_samples`] gives each sample with its bounds).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges or faces; [`Error::Refused`] with the
    /// reason for an edge without a curve or a face without a surface, an empty edge interval or
    /// a gap that is not finite; the kernel's error.
    pub fn edge_face_largest_gap(&self, order: &Order, edge: usize, face: usize) -> Result<f64> {
        const OP: &str = "edge_face_largest_gap";
        let refused = |reason: &'static str| Error::Refused {
            operation: OP,
            reason,
        };
        let (e, f) = (order::edge(order, edge)?, order::face(order, face)?);
        let gap = read_body(OP, self, |k, b| {
            let interval = b.edge(e)?.interval;
            let (Some(curve), Some(surface)) =
                (b.edge(e)?.curve.as_ref(), b.face(f)?.surface.as_ref())
            else {
                return Ok(Err(refused("edge without curve or face without surface")));
            };
            if interval.max().partial_cmp(&interval.min()) != Some(std::cmp::Ordering::Greater) {
                return Ok(Err(refused("empty edge interval")));
            }
            // SmTol::GetXSectTol3d of the process context: it only classifies the samples
            let tol = context_xsect_tol_3d(k, None, SmallTopoType::NormalSize);
            let mut gaps = GapFunction::crv_srf(tol, curve, &interval, surface, 20);
            Ok(Ok(gaps.max_gap_sample(k, false)?.length()))
        })??;
        if gap.is_finite() {
            Ok(gap)
        } else {
            Err(refused("non-finite gap"))
        }
    }

    /// A proved bound on how far the trims of record edge `edge` (`order`) stand from it: for
    /// every use of the edge that stores a trim, the use's face at the trim is within the
    /// returned distance of the edge's curve at the same parameter, over the edge's whole
    /// interval (enclosed, not sampled). `None` where a trim is not proved within `within` mm;
    /// 0 for an edge whose uses store no trim.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges; the kernel's error.
    pub fn edge_trim_gap_bound(
        &self,
        order: &Order,
        edge: usize,
        within: f64,
    ) -> Result<Option<f64>> {
        let e = order::edge(order, edge)?;
        read_body("edge_trim_gap_bound", self, |k, b| {
            edge_trim_gap_bound(k, b, e, within)
        })
    }

    /// Where `p` lies against this body (`SmBrep::Point3DClassify` at the body's own zone
    /// tolerance, with boundary intersections). The boundary test combines the body's zone
    /// tolerance with the face, edge or vertex tolerance (sheet faces too). At a vertex
    /// the combined tolerance applies per axis, as in [`locate_points`].
    /// Other points lie inside a material region or outside. A body with no material has no
    /// inside. The kernel's classification may add UV trim curves to the body.
    ///
    /// # Errors
    /// [`Error::Argument`] for a coordinate that is not finite; [`Error::UnsureRegion`] for a
    /// point in a region the kernel is unsure is material (never read as outside or inside,
    /// the rule of the mass properties too); the kernel's status.
    pub fn classify_point(&self, p: [f64; 3]) -> Result<PointClass> {
        BodyQueries::new(self).classify_point(p)
    }

    /// Where each of `points` lies against this body, in order, through one classification of
    /// the body ([`locate_points`]: the body's own zone tolerance, with boundary intersections,
    /// made once for all the points): as [`Body::classify_points`], except that a point in a
    /// region the kernel is unsure is material is [`PointLocation::Unsure`] rather than refused,
    /// so the caller applies its own rule. Each point's location, or its own error. The
    /// kernel's classification may add UV trim curves to the body.
    ///
    /// # Errors
    /// Per point: [`Error::Argument`] for a coordinate that is not finite; the kernel's status.
    /// The call: those of the session's call.
    pub fn locate_points(&self, points: &[[f64; 3]]) -> Result<Vec<Result<PointLocation>>> {
        read_body("locate_points", self, |k, b| {
            Ok(locate_points(k, b, points)
                .into_iter()
                .map(point_location)
                .collect())
        })
    }

    /// [`Body::classify_point`] for each of `points`, in order, through one classification of
    /// the body ([`locate_points`]): its zone tolerance, its private copy and its search
    /// structures are made once for all of them, not once a point (on a large body they cost
    /// far more than a point's own solve). Each point's class, or its own error.
    ///
    /// # Errors
    /// The kernel's error from the call itself; each point's own error is in its place, as
    /// [`Body::classify_point`] gives it.
    pub fn classify_points(&self, points: &[[f64; 3]]) -> Result<Vec<Result<PointClass>>> {
        if points.iter().all(|&p| point(p).is_err()) {
            return Ok(points.iter().map(|_| Err(Error::Argument)).collect());
        }
        read_body("classify_points", self, |k, b| {
            Ok(locate_points(k, b, points)
                .into_iter()
                .map(point_class)
                .collect())
        })
    }

    /// Whether the body is one closed manifold solid (`SmApiBrepIsManifoldSolid`).
    ///
    /// # Errors
    /// The kernel's error.
    pub fn is_manifold_solid(&self) -> Result<bool> {
        read_body("is_manifold_solid", self, |_, b| brep_is_manifold_solid(b))
    }

    /// Whether the body is a closed solid facing out, as an operation's result must be when its
    /// input is one (one closed manifold solid, valid, its volume proved positive): `Ok` where
    /// it is, else [`Error::NotSolidBecause`] with the first test it fails
    /// (`solidcore::topology::brep::outward_solid_failure`). The tests run on a copy, so the
    /// body is unchanged.
    ///
    /// # Errors
    /// [`Error::NotSolidBecause`]; the kernel's error from the tests.
    pub fn check_solid(&self) -> Result<()> {
        measure_body("check_solid", self, |k, b| {
            Ok(match outward_solid_failure(k, b)? {
                None => Ok(()),
                Some(test) => Err(Error::NotSolidBecause(test, None)),
            })
        })?
    }

    /// [`Body::check_solid`] with kinks allowed: a face or edge kinked at a knot of its spline
    /// passes, as a control-point edit makes one
    /// (`solidcore::topology::brep::solid_allowing_kinks_failure`, by the checks' typed codes);
    /// every other test, `AssertValid`'s other findings among them, is the same.
    ///
    /// # Errors
    /// [`Error::NotSolidBecause`]; the kernel's error from the tests.
    pub fn check_solid_allowing_kinks(&self) -> Result<()> {
        measure_body("check_solid_allowing_kinks", self, |k, b| {
            Ok(match solid_allowing_kinks_failure(k, b)? {
                None => Ok(()),
                Some(test) => Err(Error::NotSolidBecause(test, None)),
            })
        })?
    }

    /// The body check of the body with kinks allowed, for a sheet as for a solid: valid but for
    /// the kink findings it lists, invalid with the findings that are not kinks, or its pointers
    /// invalid (`solidcore::topology::brep::validity_allowing_kinks`, by the checks' typed
    /// codes). The check runs on a copy, so the body is unchanged.
    ///
    /// # Errors
    /// The kernel's error from the check.
    pub fn validity_allowing_kinks(&self) -> Result<KinkedValidity> {
        measure_body("validity_allowing_kinks", self, |k, b| {
            Ok(Ok(validity_allowing_kinks(k, b)?))
        })?
    }

    /// How many solids the body has (`SmApiBrepMaterialCensus`, its voids dropped).
    ///
    /// # Errors
    /// The kernel's error.
    pub fn solid_count(&self) -> Result<usize> {
        read_body("solid_count", self, |_, b| {
            brep_material_census(b).map(|(solids, _voids)| solids)
        })
    }

    /// The point of record edge `edge` nearest `p` (`SmApiEdgeClosestPoint`), or `None` where the
    /// kernel's solve answers with a status (no point found).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges or a coordinate that is not finite; any
    /// other kernel error.
    pub fn edge_closest_point(
        &self,
        order: &Order,
        edge: usize,
        p: [f64; 3],
    ) -> Result<Option<EdgePoint>> {
        let (e, p) = (order::edge(order, edge)?, point(p)?);
        let c = read_body("edge_closest_point", self, |k, b| {
            answer(q::edge_closest_point(k, b, e, p))
        })?;
        Ok(c.map(|c| EdgePoint {
            point: array(c.closest.point),
            parameter: c.parameter,
            distance: c.closest.distance,
        }))
    }

    /// Every place where record edge `edge` meets `curve` (over its edge's interval) within `tol`:
    /// each crossing and touch, and both ends of each stretch they share, in order along the edge
    /// (`intersect::api_intersectors::curve_contacts`). A curve that crosses the edge twice is
    /// met at both places, where a closest-point solve ([`Body::closest_to_curve`]) gives one.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges or a tolerance not finite and positive; the
    /// kernel's refusal of an edge without a curve; any other kernel error.
    pub fn edge_meets_curve(
        &self,
        order: &Order,
        edge: usize,
        curve: &EdgeCurve,
        tol: f64,
    ) -> Result<Vec<EdgePoint>> {
        if !(tol.is_finite() && tol > 0.0) {
            return Err(Error::Argument);
        }
        let e = order::edge(order, edge)?;
        read_body("edge_meets_curve", self, |k, b| {
            let interval = edge::interval(b, e)?;
            let own = curve_of(b, e, "ops::edge_meets_curve")?;
            let met = curve_contacts(k, own, &interval, &curve.curve, &curve.interval, tol)?;
            let mut at = met.points;
            at.extend(met.stretches.into_iter().flatten());
            at.sort_by(|a, b| a.0.total_cmp(&b.0));
            at.into_iter()
                .map(|(t, s)| {
                    let point = own.evaluate_point(k, t)?;
                    let there = curve.curve.evaluate_point(k, s)?;
                    Ok(EdgePoint {
                        point: array(point),
                        parameter: t,
                        distance: q::point_distance(point, there)?.value,
                    })
                })
                .collect()
        })
    }

    /// Whether a trimmed curve lies within `tol` of one of the given record edges. The kernel
    /// proves coverage of the curve's whole interval, even when a short piece drops onto a
    /// single point of an open edge.
    ///
    /// # Errors
    ///
    /// An invalid edge index, curve, interval or tolerance, or an error from the kernel query.
    pub fn curve_on_edges(
        &self,
        order: &Order,
        edges: &[usize],
        curve: &solidcore_record::brep::Curve,
        interval: [f64; 2],
        tol: f64,
    ) -> Result<bool> {
        use solidcore::intersect::curve_class::p3::curve_within_edge;

        self.curve_against_edges(
            "curve_on_edges",
            (order, edges),
            (curve, interval),
            tol,
            |k, curve, edges| {
                for &(target, span, closed) in edges {
                    k.check_cancelled("curve_on_edges")?;
                    if curve_within_edge(k, curve, (target, span), closed, tol)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            },
        )
    }

    /// Whether a trimmed curve lies within `tol` of the given record edges taken together: each
    /// stretch of it between two of the edges' ends on one of them, so that edges end to end
    /// cover a curve none of them covers alone, and a gap between them is found.
    ///
    /// # Errors
    ///
    /// As [`Body::curve_on_edges`].
    pub fn curve_on_edges_together(
        &self,
        order: &Order,
        edges: &[usize],
        curve: &solidcore_record::brep::Curve,
        interval: [f64; 2],
        tol: f64,
    ) -> Result<bool> {
        use solidcore::intersect::curve_class::p3::curve_within_edges;

        self.curve_against_edges(
            "curve_on_edges_together",
            (order, edges),
            (curve, interval),
            tol,
            |k, curve, edges| curve_within_edges(k, curve, edges, tol),
        )
    }

    /// The kernel's answer `on` for a trimmed record curve and record edges.
    fn curve_against_edges(
        &self,
        call: &'static str,
        (order, edges): (&Order, &[usize]),
        (curve, interval): (&solidcore_record::brep::Curve, [f64; 2]),
        tol: f64,
        on: impl FnOnce(&Kernel, (&Curve, &Extent1d), &[EdgeSpan<'_>]) -> solidcore::Result<bool>,
    ) -> Result<bool> {
        use solidcore::curve::from_parameters::from_parameters;
        use solidcore_record::brep::{check_curve, check_interval, Budget};

        if !(tol.is_finite() && tol > 0.0)
            || check_curve(curve, &mut Budget::input()).is_err()
            || check_interval(&interval, curve.natural()).is_err()
        {
            return Err(Error::Argument);
        }
        let curve = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
        let ids = edges
            .iter()
            .map(|&i| order::edge(order, i))
            .collect::<Result<Vec<_>>>()?;
        read_body(call, self, |k, b| {
            let curve = from_parameters(k, &curve, interval)?;
            let mut targets = Vec::new();
            for id in ids {
                let e = b.edge(id)?;
                let Some(target) = e.curve.as_ref() else {
                    continue;
                };
                let start = edge::start_vertex(b, id)?;
                let closed = start.is_some() && start == edge::end_vertex(b, id)?;
                targets.push((target, &e.interval, closed));
            }
            on(k, (&curve.curve, &curve.interval), &targets)
        })
    }

    /// The point of record edge `edge` nearest the ray from `origin` along `direction` (the
    /// kernel's `query::edge::closest_point_to_ray`), with the ray's point nearest it: a pick
    /// through the view lands on the edge drawn under the pointer in any view, where the edge
    /// point nearest one point of the ray ([`Body::edge_closest_point`]) does so only when that
    /// point is the nearest. `None` where the kernel's solve finds no point.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges or a coordinate that is not finite; the
    /// kernel's refusal of a direction of no length; any other kernel error.
    pub fn edge_closest_to_ray(
        &self,
        order: &Order,
        edge: usize,
        origin: [f64; 3],
        direction: [f64; 3],
    ) -> Result<Option<EdgeRayPoint>> {
        let (e, o, d) = (order::edge(order, edge)?, point(origin)?, point(direction)?);
        let c = read_body("edge_closest_to_ray", self, |k, b| {
            solidcore::query::edge::closest_point_to_ray(k, b, e, o, d)
        })?;
        Ok(c.map(|c| EdgeRayPoint {
            point: array(c.point),
            parameter: c.parameter,
            on_ray: array(c.on_ray),
            distance: c.distance,
        }))
    }

    /// The first face the ray from `origin` along `direction` meets (the kernel's
    /// `query::brep::BrepQuery::first_face_hit`): a pick on a sheet or a solid lands on the face
    /// drawn under the pointer, at the point there, with the face's (u, v) at it. A sheet is hit
    /// from either side; `None` where the ray meets no face. The kernel's solve may add UV trim
    /// curves to the body.
    ///
    /// # Errors
    /// [`Error::Argument`] for a coordinate that is not finite or a direction of no length;
    /// [`Error::Exception`] for a hit face `order` does not list (an order of another body); any
    /// other kernel error.
    pub fn face_hit_by_ray(
        &self,
        order: &Order,
        origin: [f64; 3],
        direction: [f64; 3],
    ) -> Result<Option<FaceRayHit>> {
        let ray = Ray::new(point(origin)?, point(direction)?).map_err(|_| Error::Argument)?;
        // the B-rep cache the body keeps for its rays (#24499), shared with `fire_ray`, and
        // the face caches its solves made: made once, not once a ray, while the body is as
        // they were made from
        // the B-rep lent copy on write: a ray whose solve makes no lazy edit (the trims and
        // face caches already made) copies nothing
        let hit = with_body_rays("face_hit_by_ray", self, |k, mut b, kept| {
            let query = BrepQuery::of_brep(&b);
            let (cache, faces) =
                RayCache::kept_with_faces(kept, k, &b, query.effective_identity().keys)?;
            query.first_face_hit_in(k, &mut b, cache, faces, ray)
        })?;
        let Some(hit) = hit else {
            return Ok(None);
        };
        let face = order
            .faces
            .iter()
            .position(|&f| f == hit.face)
            .ok_or(Error::Exception)?;
        Ok(Some(FaceRayHit {
            face,
            point: array(hit.point),
            uv: [hit.uv.x, hit.uv.y],
            distance: hit.distance,
        }))
    }

    /// Every point where the ray from `origin` along `direction` meets a face, nearest first
    /// (the kernel's `query::brep::face_hits`): the face, the point and the distance. A hit is a
    /// point on the body within its zone tolerance, as for [`Body::face_hit_by_ray`]. A face the
    /// ray crosses twice gives two hits, a crossing on its seam or pole one; a ray through an
    /// edge or a vertex meets each face there at one point and distance, those hits in `order`'s
    /// face order, of which [`Body::face_hit_by_ray`] names one. A hit at the origin is at
    /// distance 0; a stretch along a face is no hit. Empty where the ray meets no face. The
    /// kernel's solves may add UV trim curves to the body.
    ///
    /// # Errors
    /// [`Error::Argument`] for a coordinate that is not finite or a direction of no length;
    /// [`Error::Exception`] for a hit face `order` does not list (an order of another body); any
    /// other kernel error.
    pub fn face_hits_by_ray(
        &self,
        order: &Order,
        origin: [f64; 3],
        direction: [f64; 3],
    ) -> Result<Vec<FaceHit>> {
        BodyQueries::new(self).face_hits_by_ray(order, origin, direction)
    }

    /// Where the whole line through `through` along `direction` (both ways) meets record face
    /// `face` within its trim, ordered along the line: the kernel's
    /// (`solidcore::query::face_line_hits`) on the face's exact surface, whatever its kind
    /// (plane, cylinder, cone, sphere, torus, B-spline), each place once (a place on a periodic
    /// surface's seam too). A stretch of the line lying on the face is no single place and is
    /// left out. The kernel's solve may add UV trim curves to the body, as a point
    /// classification does.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces, a coordinate that is not finite or a
    /// direction of no length; the kernel's refusal of a face without a surface; any other
    /// kernel error.
    pub fn face_line_hits(
        &self,
        order: &Order,
        face: usize,
        through: [f64; 3],
        direction: [f64; 3],
    ) -> Result<Vec<FaceLineHit>> {
        let f = order::face(order, face)?;
        let (through, direction) = (point(through)?, point(direction)?);
        // A direction the ray refuses is the caller's, not the kernel's.
        Ray::new(through, direction).map_err(|_| Error::Argument)?;
        let hits = with_body("face_line_hits", self, |k, b| {
            solidcore::query::face_line_hits(k, b, f, through, direction)
        })?;
        Ok(hits
            .into_iter()
            .map(|h| FaceLineHit {
                point: array(h.point),
                uv: [h.uv.x, h.uv.y],
                parameter: h.parameter,
            })
            .collect())
    }

    /// Where the line through `through` along `direction` meets record face `face`, of its
    /// meetings ([`Body::face_line_hits`]) the nearest `through` on either side. Meetings as near
    /// as each other within `tie` are a tie, which goes to the one furthest along `direction`:
    /// ahead of `through` rather than behind it (a line through a cylinder's axis meets its side
    /// ahead). `None` where the line misses the face or only runs along it.
    ///
    /// # Errors
    /// As [`Body::face_line_hits`].
    pub fn face_line_nearest(
        &self,
        order: &Order,
        face: usize,
        through: [f64; 3],
        direction: [f64; 3],
        tie: f64,
    ) -> Result<Option<[f64; 3]>> {
        let f = order::face(order, face)?;
        let (through, direction) = (point(through)?, point(direction)?);
        Ray::new(through, direction).map_err(|_| Error::Argument)?;
        let hits = with_body("face_line_nearest", self, |k, b| {
            solidcore::query::face_line_hits(k, b, f, through, direction)
        })?;
        Ok(solidcore::query::nearest_line_hit(&hits, tie).map(|h| array(h.point)))
    }

    /// Record edge `edge`'s curve over the edge's own interval, copied out of the body to measure
    /// against faces and edges of this or another body ([`Body::closest_to_curve`]).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges; the kernel's refusal of an edge without
    /// a curve; any other kernel error.
    pub fn edge_curve(&self, order: &Order, edge: usize) -> Result<EdgeCurve> {
        let e = order::edge(order, edge)?;
        read_body("edge_curve", self, |k, b| {
            let (curve, interval) = q::edge_curve_copy(k, b, e)?;
            Ok(EdgeCurve { curve, interval })
        })
    }

    /// The closest points of `curve` (over its edge's interval) and record faces `faces` (as
    /// they are trimmed, their edges and vertices included) and record edges `edges` (over their
    /// intervals): the kernel's minimum-distance solve on the exact curves and surfaces
    /// (`query::api_queries::closest_to_members`), never on a tessellation. `None` where the
    /// kernel's solve answers with a status (no points found).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or edges; any other kernel error.
    pub fn closest_to_curve(
        &self,
        order: &Order,
        faces: &[usize],
        edges: &[usize],
        curve: &EdgeCurve,
    ) -> Result<Option<MembersClosest>> {
        let probe = q::Probe::Curve {
            curve: &curve.curve,
            interval: curve.interval,
        };
        self.closest_to(order, faces, edges, probe, "closest_to_curve")
    }

    /// The closest points of `p` and record faces `faces` and edges `edges`, as
    /// [`Body::closest_to_curve`] measures them; `from` is `p`.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or edges or a coordinate that is not
    /// finite; any other kernel error.
    pub fn closest_to_point(
        &self,
        order: &Order,
        faces: &[usize],
        edges: &[usize],
        p: [f64; 3],
    ) -> Result<Option<MembersClosest>> {
        let probe = q::Probe::Point(point(p)?);
        self.closest_to(order, faces, edges, probe, "closest_to_point")
    }

    /// The point of this body farthest from `p`, on its exact vertices, edges and trimmed faces
    /// (`query::farthest_point`): found by bounds on their rational pieces, never on a
    /// tessellation. `from` is `p`. `None` where the body has an edge or a face the search can't
    /// bound (an offset surface).
    ///
    /// # Errors
    /// [`Error::Argument`] for a coordinate that is not finite; any other kernel error.
    pub fn farthest_from_point(&self, p: [f64; 3]) -> Result<Option<MembersClosest>> {
        let at = point(p)?;
        let found = with_body("farthest_from_point", self, |k, b| {
            match farthest_point(k, b, at) {
                Err(solidcore::SolidError::Unsupported { .. }) => Ok(None),
                found => found.map(Some),
            }
        })?;
        Ok(found.map(|f| MembersClosest {
            distance: f.distance,
            from: p,
            to: array(f.point),
            unproved: 0.0,
        }))
    }

    /// [`Body::closest_to_point`] of each of `points`, in order, in one kernel call: the faces'
    /// shape and the solve's search objects are made once for all the points, where a call a
    /// point makes them again each time (`query::api_queries::closest_to_points`). `None` for a
    /// point whose solve finds no closest points or fails on its own; the others are measured.
    /// A stop is never a point's `None`: it is the call's error.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or a coordinate that is not finite; the
    /// kernel's error making the shape or the search objects; [`Error::Cancelled`] when the
    /// token over the call stops it, before or while a point is measured.
    pub fn closest_to_points(
        &self,
        order: &Order,
        faces: &[usize],
        points: &[[f64; 3]],
    ) -> Result<Vec<Option<MembersClosest>>> {
        let faces = faces
            .iter()
            .map(|f| order::face(order, *f))
            .collect::<Result<Vec<_>>>()?;
        let points = points
            .iter()
            .map(|p| point(*p))
            .collect::<Result<Vec<_>>>()?;
        with_body("closest_to_points", self, |k, b| {
            each_measured(q::closest_to_points(
                k,
                b,
                BrepId::from_index(0),
                &faces,
                &points,
            )?)
        })
        .map(|Measured(found)| found)
    }

    /// [`Body::closest_to_point`] of each pair of `pairs`, its point against its one face, in
    /// order, in one kernel call: the search objects, which read the whole body, are made once
    /// for all the pairs (`query::api_queries::closest_on_faces`). `None` for a pair whose solve
    /// finds no closest points or fails on its own, and a stop is the call's error, as in
    /// [`Body::closest_to_points`].
    ///
    /// # Errors
    /// As [`Body::closest_to_points`].
    pub fn closest_on_faces(
        &self,
        order: &Order,
        pairs: &[(usize, [f64; 3])],
    ) -> Result<Vec<Option<MembersClosest>>> {
        let pairs = pairs
            .iter()
            .map(|&(f, p)| Ok((order::face(order, f)?, point(p)?)))
            .collect::<Result<Vec<_>>>()?;
        with_body("closest_on_faces", self, |k, b| {
            each_measured(q::closest_on_faces(k, b, BrepId::from_index(0), &pairs)?)
        })
        .map(|Measured(found)| found)
    }

    /// The closest points of the segment from `start` to `end` and the selected faces or edges.
    /// When the ends coincide the segment is a point.
    ///
    /// # Errors
    /// [`Error::Argument`] for a non-finite coordinate or an index past the faces or edges;
    /// any error from constructing or measuring the segment.
    pub fn closest_to_segment(
        &self,
        order: &Order,
        faces: &[usize],
        edges: &[usize],
        start: [f64; 3],
        end: [f64; 3],
    ) -> Result<Option<MembersClosest>> {
        if start == end {
            return self.closest_to_point(order, faces, edges, start);
        }
        let line =
            solidcore::primitive::api_curves::create_line_segment(point(start)?, point(end)?)
                .map_err(status)?;
        let curve = Curve::from(line);
        let segment = EdgeCurve {
            interval: curve.natural_interval(),
            curve,
        };
        self.closest_to_curve(order, faces, edges, &segment)
    }

    /// The closest points between selected trimmed faces of two bodies. The kernel solves
    /// both faces' interiors, edges and vertices on their exact geometry. The bodies may be
    /// the same body; their geometry and record orders are left unchanged.
    ///
    /// # Errors
    /// [`Error::Argument`] for an empty selection or an index past the faces; the kernel's
    /// error when copying, solving or evaluating either witness fails.
    pub fn closest_faces(
        &self,
        order: &Order,
        faces: &[usize],
        other: &Body,
        other_order: &Order,
        other_faces: &[usize],
    ) -> Result<MembersClosest> {
        let (selected, others) = ((order, faces), (other_order, other_faces));
        self.with_faces_merged("closest_faces", selected, other, others, |k, b, x, y| {
            let c = q::closest_between_faces(k, b, BrepId::from_index(0), x, y)?;
            Ok(MembersClosest {
                distance: c.distance,
                from: array(c.on_probe),
                to: array(c.on_members),
                unproved: c.unproved,
            })
        })
    }

    /// Whether selected trimmed faces of two bodies come within `reach` (mm) of each other:
    /// whether [`closest_faces`](Self::closest_faces) is at most `reach`, on the same exact
    /// geometry. The kernel looks for any two points that near rather than for the nearest two,
    /// so it answers where the nearest distance takes long to find, such as between faces that
    /// run beside each other at an almost even gap.
    ///
    /// # Errors
    /// [`Error::Argument`] for an empty selection or an index past the faces; the kernel's
    /// error for a `reach` that is negative or not finite, and when copying or solving fails.
    pub fn faces_within(
        &self,
        order: &Order,
        faces: &[usize],
        other: &Body,
        other_order: &Order,
        other_faces: &[usize],
        reach: f64,
    ) -> Result<bool> {
        let (selected, others) = ((order, faces), (other_order, other_faces));
        self.with_faces_merged("faces_within", selected, other, others, |k, b, x, y| {
            q::faces_within(k, b, BrepId::from_index(0), x, y, reach)
        })
    }

    /// Runs `solve` on one measurement-only B-rep holding copies of this body and `other`, with
    /// the copies of the selected faces of each. The bodies and their record orders are left
    /// unchanged.
    fn with_faces_merged<T: Answer>(
        &self,
        op: &'static str,
        (order, faces): (&Order, &[usize]),
        other: &Body,
        (other_order, other_faces): (&Order, &[usize]),
        solve: impl FnOnce(&mut Kernel, &mut Brep, &[FaceId], &[FaceId]) -> solidcore::Result<T>,
    ) -> Result<T> {
        if faces.is_empty() || other_faces.is_empty() {
            return Err(Error::Argument);
        }
        let first = faces
            .iter()
            .map(|f| order::face(order, *f))
            .collect::<Result<Vec<_>>>()?;
        let second = other_faces
            .iter()
            .map(|f| order::face(other_order, *f))
            .collect::<Result<Vec<_>>>()?;
        if self.is_poisoned() || other.is_poisoned() {
            return Err(Error::Internal(format!(
                "{op}: a body was left unfinished by an earlier panic"
            )));
        }
        run_on(op, &[("first", self), ("second", other)], |k| {
            // A single measurement-only B-rep lets the existing live face services handle
            // both selections, even when the original bodies overlap. Each copy has its own
            // topology identities; compose the maps rather than assuming matching indices.
            let (mut combined, first_map) = {
                let b = self.lock();
                brep_copy_mapped(k, &b)?
            };
            let (mut second_body, second_map) = {
                let b = other.lock();
                brep_copy_mapped(k, &b)?
            };
            let mapped = |map: &CopyBrepMap<EntityRef>, faces: &[FaceId]| {
                copies_of(map, faces, EntityRef::Face, |e| match e {
                    EntityRef::Face(f) => Some(f),
                    _ => None,
                })
                .ok_or_else(|| {
                    solidcore::SolidError::invalid_input(op, "a selected face has no copy")
                })
            };
            let first = mapped(&first_map, &first)?;
            let second = mapped(&second_map, &second)?;
            let serial = notify_serial(&mut k.context, &mut second_body)?;
            let source_key = move |e| topology_ref(serial, e);
            let mut merged_map = CopyBrepMap::default();
            with_kernel_callbacks(k, &mut combined, |k, b, env| {
                merge_brep(
                    k,
                    env,
                    b,
                    &second_body,
                    &source_key,
                    None,
                    Some(&mut merged_map),
                    false,
                )
            })?;
            let second = mapped(&merged_map, &second)?;
            combined.refresh_cached_topology();
            solve(k, &mut combined, &first, &second)
        })
    }

    fn closest_to(
        &self,
        order: &Order,
        faces: &[usize],
        edges: &[usize],
        probe: q::Probe<'_>,
        call: &'static str,
    ) -> Result<Option<MembersClosest>> {
        let faces = faces
            .iter()
            .map(|f| order::face(order, *f))
            .collect::<Result<Vec<_>>>()?;
        let edges = edges
            .iter()
            .map(|e| order::edge(order, *e))
            .collect::<Result<Vec<_>>>()?;
        let c = with_body(call, self, |k, b| {
            answer(q::closest_to_members(
                k,
                b,
                BrepId::from_index(0),
                &faces,
                &edges,
                probe,
            ))
        })?;
        Ok(c.map(|c| MembersClosest {
            distance: c.distance,
            from: array(c.on_probe),
            to: array(c.on_members),
            unproved: c.unproved,
        }))
    }

    /// Where the ray from `origin` along `direction` first meets this body, on its exact faces,
    /// edges and vertices (the kernel's ray fire, `topology::brep::p2::ray_fire`, at the body's
    /// own zone tolerance): the entity it meets, by record index, and the distance along the
    /// unit ray. `None` where the ray meets nothing. At a tie the lowest-dimensional entity is
    /// the answer, so a ray through an edge names the edge, not one of its faces. A ray through
    /// a vertex names the vertex also where the vertex's edges and faces put the ray's start in
    /// different regions, and a ray that reaches an edge along one of the edge's faces, or tangent
    /// to the edge, names the edge. The point classification refuses those rays: the start's
    /// region is not read here. A ray that runs along a face it starts on is answered with what it
    /// meets next, not with that face. The kernel's solve may add UV trim curves to the body, as a point
    /// classification does.
    ///
    /// [`Body::face_hit_by_ray`] answers the first face alone, with the point and its (u, v);
    /// this names the edge or vertex a ray passes through, as a pick needs. Both take the ray
    /// as [`Ray::new`] makes it.
    ///
    /// The search structure the solve walks (the B-rep cache) is made by the first ray fired at
    /// the body and kept with it for the next (#24499): a pick of one ray a call
    /// no longer makes it again each call. It is used again only while the body is as it was
    /// made from: a ray whose solve made UV trims or raised tolerances has the next ray make it
    /// again, and any other change of the body drops it. The body is lent copy on write
    /// ([`Brep::with_rollback_on_write`](solidcore::Brep::with_rollback_on_write)): its
    /// snapshot is taken at the solve's first lazy edit and put back when the ray fails, so a
    /// ray whose solve and sectoring write nothing (a face hit once the face's trims and caches
    /// are made) copies nothing; a failure is reported as any call's is.
    ///
    /// # Errors
    /// [`Error::Argument`] for a coordinate that is not finite, a direction of no length (both
    /// as [`Ray::new`] refuses them) or a hit the conversion's [`Order`] does not hold; the
    /// kernel's refusal of a ray that starts on the body (its nearest hit at the start) and runs
    /// along none of the faces there; any other kernel error.
    pub fn fire_ray(
        &self,
        order: &Order,
        origin: [f64; 3],
        direction: [f64; 3],
    ) -> Result<Option<RayHit>> {
        let ray = Ray::new(point(origin)?, point(direction)?).map_err(|_| Error::Argument)?;
        let hit = with_body_rays("fire_ray", self, |k, b, kept| {
            // the B-rep lent copy on write, as `face_hit_by_ray` lends it: a ray whose solve and
            // sectoring make no lazy edit copies nothing
            let tol = brep_zone_tol_3d(k, &b, SmallTopoType::NormalSize);
            let query = BrepQuery::of_brep(&b);
            let identity = query.effective_identity();
            // the face caches its solves make kept with the B-rep cache, for the next ray (as
            // `face_hit_by_ray` keeps them)
            let (cache, faces) = RayCache::kept_with_faces(kept, k, &b, identity.keys)?;
            let fired = solidcore::topology::brep::p2::ray_fire_kept(
                k,
                b,
                identity.brep_id,
                cache,
                faces,
                identity.keys,
                identity.owner_of,
                ray.origin(),
                ray.direction(),
                tol,
                None,
            )?;
            let pc = &fired.intersection;
            Ok(match (pc.point_class(), pc.object()) {
                (PointClassType::Unknown, _) | (_, None) => None,
                (_, Some(entity)) => Some((entity, pc.deviation())),
            })
        })?;
        let Some((entity, distance)) = hit else {
            return Ok(None);
        };
        Ok(Some(RayHit {
            entity: ray_entity(order, entity)?,
            distance,
        }))
    }

    /// [`Body::fire_ray`] for each of `rays` (`(origin, direction)`), in order: each ray is fired
    /// as [`Body::fire_ray`] fires it alone, one call a ray, so each answer, each rollback of a
    /// ray that fails and each report of its failure are that call's. The search structure the
    /// rays' solves walk is the one the body keeps: made by the first ray fired at the body, and
    /// again only after a ray's solve changed what it reads, not once a ray (#24499).
    ///
    /// # Errors
    /// [`Error::Cancelled`] once a ray's call is cancelled: the rays after it are not fired.
    pub fn fire_rays(
        &self,
        order: &Order,
        rays: &[([f64; 3], [f64; 3])],
    ) -> Result<Vec<Result<Option<RayHit>>>> {
        let mut fired = Vec::new();
        for &(origin, direction) in rays {
            match self.fire_ray(order, origin, direction) {
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                one => fired.push(one),
            }
        }
        Ok(fired)
    }

    /// The distance from each of `points` to record face `face` as it is trimmed
    /// (`SmApiFaceClosestPoint`), or `None` for a point the kernel's solve answers with a status
    /// (no point found). The face's shape is made once for all the points.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or a coordinate that is not finite; any
    /// other kernel error.
    pub fn face_distances(
        &self,
        order: &Order,
        face: usize,
        points: &[[f64; 3]],
    ) -> Result<Vec<Option<f64>>> {
        let f = order::face(order, face)?;
        let points = points
            .iter()
            .map(|p| point(*p))
            .collect::<Result<Vec<_>>>()?;
        with_body("face_distances", self, |k, b| {
            let id = BrepId::from_index(0);
            let Some(shape) = answer(Shape::new(k, &(id, &*b), &[], &[(id, f)], &[], &[]))? else {
                return Ok(points.iter().map(|_| None).collect());
            };
            let query = BrepQuery::of_brep(b);
            let identity = query.effective_identity();
            let objects = LiveBrepObjects::new(b, &identity, None)?;
            points
                .iter()
                .map(|p| {
                    let c = answer(q::face_closest_point_in_shape(
                        k,
                        &shape,
                        &objects,
                        (id, f),
                        *p,
                    ))?;
                    Ok(c.map(|c| c.distance))
                })
                .collect()
        })
    }

    /// The distance from each of `points` to record face `face`'s surface untrimmed, where the
    /// point lies over it: the kernel's global solve for the surface's nearest point, a periodic
    /// seam wrapped, the surface by its definition (a B-spline over its domain, a plane,
    /// cylinder, cone, sphere or torus continued as that analytic surface;
    /// `query::face_surface_feet`). `None` for a point beside the surface, whose nearest point
    /// is held on a side of its domain. Where
    /// [`Body::face_distances`] reads a point past the face's edge as its distance to that edge,
    /// this reads its distance to the surface the face lies on.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or a coordinate that is not finite; any
    /// other kernel error.
    pub fn face_surface_gaps(
        &self,
        order: &Order,
        face: usize,
        points: &[[f64; 3]],
    ) -> Result<Vec<Option<f64>>> {
        let f = order::face(order, face)?;
        let points = points
            .iter()
            .map(|p| point(*p))
            .collect::<Result<Vec<_>>>()?;
        read_body("face_surface_gaps", self, |k, b| {
            let feet = solidcore::query::face_surface_feet(k, b, f, &points)?;
            Ok(feet.into_iter().map(|f| f.map(|f| f.distance)).collect())
        })
    }

    /// The distance from each of `points` to every record face as it is trimmed, face by face in
    /// record order: row `f` holds one entry per point, `None` where the kernel's solve answers
    /// with a status, and `None` where no point of face `f` comes within `reach` of that point.
    ///
    /// The kernel skips a face no point comes within `reach` of, because a face lies inside its
    /// own box: such a point is further than `reach` from the face. A caller that keeps only
    /// distances within `reach` therefore reads what [`Body::face_distances`] gives face by face,
    /// including each point's nearest face whenever that distance is within `reach`.
    ///
    /// The whole pass is one kernel call, where [`Body::face_distances`] is one call per face.
    ///
    /// # Errors
    /// [`Error::Argument`] for a coordinate that is not finite; the kernel's refusal of a `reach`
    /// that is not finite and at least zero; any other kernel error.
    pub fn face_distances_within(
        &self,
        order: &Order,
        points: &[[f64; 3]],
        reach: f64,
    ) -> Result<Vec<Vec<Option<f64>>>> {
        let faces = (0..order.faces.len())
            .map(|f| order::face(order, f))
            .collect::<Result<Vec<_>>>()?;
        let points = points
            .iter()
            .map(|p| point(*p))
            .collect::<Result<Vec<_>>>()?;
        with_body("face_distances_within", self, |k, b| {
            q::faces_closest_distances_within(k, b, BrepId::from_index(0), &faces, &points, reach)
        })
    }

    /// For each of `points`, the record face nearest it and its distance (the first face of
    /// equals), by the exact distance to each face as it is trimmed, looked for as far as
    /// `farthest`, or however far the point is with `None`. `None` for a point no face answers.
    /// Only the faces near a point are measured
    /// ([`solidcore::query::api_queries::nearest_faces`]).
    ///
    /// # Errors
    /// [`Error::Argument`] for a coordinate that is not finite; the kernel's refusal of a
    /// `farthest` that is not finite and at least zero; any other kernel error. One point the
    /// kernel fails on fails the call.
    pub fn nearest_faces(
        &self,
        order: &Order,
        points: &[[f64; 3]],
        farthest: Option<f64>,
    ) -> Result<Vec<Option<(f64, usize)>>> {
        let faces = (0..order.faces.len())
            .map(|f| order::face(order, f))
            .collect::<Result<Vec<_>>>()?;
        let points = points
            .iter()
            .map(|p| point(*p))
            .collect::<Result<Vec<_>>>()?;
        with_body("nearest_faces", self, |k, b| {
            q::nearest_faces(k, b, BrepId::from_index(0), &faces, &points, farthest)
        })
    }

    /// The distance from each of `points` to the nearest of the faces `order` names (every face of
    /// the body, in the order made with it), as the faces are trimmed, at most
    /// `slack` more than the least the kernel's closest-point solve measures to any of them
    /// ([`solidcore::query::api_queries::nearest_face_distances`]):
    /// for many points at once, neighbours one after the other (a face's samples,
    /// [`Body::area_samples`]), each solved on the few faces that can be the nearest. `None` for a
    /// point whose nearest face is not known, as no face answers or one that may be nearer does
    /// not. With each distance, whether the point lies in the material, where its nearest face
    /// tells it (not off an edge, say). One kernel call.
    ///
    /// # Errors
    /// [`Error::Argument`] for a coordinate that is not finite or a `slack` that is not finite and
    /// at least zero; [`Error::Cancelled`] when the token over the call stops it; any other kernel
    /// error.
    pub fn surface_distances(
        &self,
        order: &Order,
        points: &[[f64; 3]],
        slack: f64,
    ) -> Result<Vec<Option<DistanceAndSide>>> {
        if !(slack.is_finite() && slack >= 0.0) {
            return Err(Error::Argument);
        }
        let faces = (0..order.faces.len())
            .map(|f| order::face(order, f))
            .collect::<Result<Vec<_>>>()?;
        let points = points
            .iter()
            .map(|p| point(*p))
            .collect::<Result<Vec<_>>>()?;
        with_body("surface_distances", self, |k, b| {
            let id = BrepId::from_index(0);
            let near = q::nearest_face_distances(k, b, id, &faces, &points, slack)?;
            Ok(near
                .into_iter()
                .map(|n| n.map(|n| (n.distance, n.material)))
                .collect())
        })
    }

    /// Each record face's box, least corner then greatest, in record order
    /// ([`solidcore::query::api_queries::face_reach_box`]): the kernel's loose face box (the one
    /// [`Body::face_distances_within`] skips faces by), grown by the face's tolerance and at least
    /// the zone tolerance the closest-point solve works to. A point further than `r` from a face's
    /// box is further than `r` from the face, by any distance the kernel measures to it
    /// ([`Body::closest_to_point`]). The body is only read.
    ///
    /// # Errors
    /// The kernel's error for a face it cannot box.
    pub fn face_boxes(&self, order: &Order) -> Result<Vec<[[f64; 3]; 2]>> {
        let faces = (0..order.faces.len())
            .map(|f| order::face(order, f))
            .collect::<Result<Vec<_>>>()?;
        read_body("face_boxes", self, |k, b| {
            faces
                .iter()
                .map(|&f| {
                    let x = q::face_reach_box(k, b, f)?;
                    Ok([array(x.min()), array(x.max())])
                })
                .collect::<solidcore::Result<Vec<_>>>()
        })
    }

    /// The kernel's face tolerance, floored at the reach-box zone tolerance.
    /// This is the margin used by [`Body::face_boxes`].
    ///
    /// # Errors
    /// An invalid record face index or the kernel's error reading its tolerance.
    pub fn face_reach_tolerance(&self, order: &Order, face: usize) -> Result<f64> {
        let f = order::face(order, face)?;
        read_body("face_reach_tolerance", self, |_k, b| {
            q::face_reach_tolerance(b, f)
        })
    }

    /// Certified cylinder band of the built face, including boundary deviations.
    ///
    /// # Errors
    /// An invalid face index or a kernel query error.
    pub fn face_cylinder_band(
        &self,
        order: &Order,
        face: usize,
        tol: f64,
    ) -> Result<Option<cad_geom::cylinder::RadiusBand>> {
        let f = order::face(order, face)?;
        read_body("face_cylinder_band", self, |_k, b| {
            q::face_cylinder_band(b, f, tol)
        })
    }

    /// Record face `face`'s tight box, least corner then greatest
    /// ([`solidcore::query::api_queries::face_tight_reach_box`]): [`Body::face_boxes`]' box of one
    /// face, made from its tight box. The body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces; the kernel's error for a face it cannot
    /// box.
    pub fn face_tight_box(&self, order: &Order, face: usize) -> Result<[[f64; 3]; 2]> {
        let f = order::face(order, face)?;
        let x = read_body("face_tight_box", self, |k, b| {
            q::face_tight_reach_box(k, b, f)
        })?;
        Ok([array(x.min()), array(x.max())])
    }

    /// The rim of record faces `faces`: the record edges with a face of the set on one side only,
    /// in record order. A seam (its face on both sides) and an edge between two faces of the set
    /// are not on it, whether the faces meet smoothly there or not. Empty when the faces close up
    /// on their own, as a whole sphere's do. [`Body::outline_cuts`] cuts with this rim.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or a face with no side that faces out;
    /// [`Error::Unsupported`] for a face with material on both sides; any other kernel error.
    pub fn rim_edges(&self, order: &Order, faces: &[usize]) -> Result<Vec<usize>> {
        let set = faces
            .iter()
            .map(|&i| order::face(order, i))
            .collect::<Result<Vec<_>>>()?;
        read_body("rim_edges", self, |_, b| {
            let rims = match rim_edges(b, &set)? {
                Ok(rims) => rims,
                Err(e) => return Ok(Err(e)),
            };
            let indices = (0..order.edges.len())
                .filter(|&i| order.edges.get(i).is_some_and(|e| rims.contains(e)));
            Ok(Ok(indices.collect()))
        })?
    }

    /// The body's topology in `order`'s indices ([`Adjacency`]): each face's edges, each edge's
    /// faces and end vertices, each vertex's point, read in one pass. For an application that
    /// reads what its operations did face by face and edge by edge (its construction history)
    /// without a call per entity. The body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for an entity of the body that `order` does not hold; any other
    /// kernel error.
    pub fn adjacency(&self, order: &Order) -> Result<Adjacency> {
        // where each kernel entity stands in `order`, its first place there, as a search of
        // the list finds it: looked up once per use instead of searching the list each time
        let faces_at = first_places(&order.faces);
        let edges_at = first_places(&order.edges);
        let vertices_at = first_places(&order.vertices);
        read_body("adjacency", self, |_, b| {
            let mut face_edges = Vec::with_capacity(order.faces.len());
            for &f in &order.faces {
                let mut edges = Vec::new();
                for e in face_p4::edges(b, f, None, false, None)? {
                    let Some(&i) = edges_at.get(&e) else {
                        return Ok(Err(Error::Argument));
                    };
                    edges.push(i);
                }
                face_edges.push(edges);
            }
            let mut edge_faces = Vec::with_capacity(order.edges.len());
            let mut edge_vertices = Vec::with_capacity(order.edges.len());
            for &e in &order.edges {
                let mut faces = Vec::new();
                for f in edge::faces(b, e, None)? {
                    let Some(&i) = faces_at.get(&f) else {
                        return Ok(Err(Error::Argument));
                    };
                    faces.push(i);
                }
                edge_faces.push(faces);
                let ends = match edge::start_end_vertices(b, e)? {
                    (Some(s), Some(t)) => {
                        let (Some(&s), Some(&t)) = (vertices_at.get(&s), vertices_at.get(&t))
                        else {
                            return Ok(Err(Error::Argument));
                        };
                        Some([s, t])
                    }
                    _ => None,
                };
                edge_vertices.push(ends);
            }
            let mut vertex_points = Vec::with_capacity(order.vertices.len());
            for &v in &order.vertices {
                vertex_points.push(array(b.vertex(v)?.point));
            }
            Ok(Ok(Adjacency {
                face_edges,
                edge_faces,
                edge_vertices,
                vertex_points,
            }))
        })?
    }

    /// Points along each edge of `order`, at each of `fractions` of the way along its parameter
    /// interval (`lo + t (hi - lo)` for `t` in `fractions`, in their order: 0 is the start and 1
    /// the end), the kernel's evaluation of its curve there. An edge with no curve, or whose
    /// curve the kernel answers with a status at any of them, has none (an empty list). For an
    /// application that records where an edge lay, to tell later whether an edit moved it. The
    /// body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for a fraction that is not finite; any other kernel error.
    pub fn edge_samples(&self, order: &Order, fractions: &[f64]) -> Result<Vec<Vec<[f64; 3]>>> {
        if !fractions.iter().all(|t| t.is_finite()) {
            return Err(Error::Argument);
        }
        read_body("edge_samples", self, |k, b| {
            let mut out = Vec::with_capacity(order.edges.len());
            for &e in &order.edges {
                let ed = b.edge(e)?;
                let Some(curve) = ed.curve.as_ref() else {
                    out.push(Vec::new());
                    continue;
                };
                let (lo, hi) = (ed.interval.min(), ed.interval.max());
                let mut points = Vec::with_capacity(fractions.len());
                for &t in fractions {
                    let Some(v) = answer(curve.evaluate(k, along(lo, hi, t), 0, true, false))?
                    else {
                        points.clear();
                        break;
                    };
                    let Some(v) = v.first() else {
                        points.clear();
                        break;
                    };
                    points.push([v.x, v.y, v.z]);
                }
                out.push(points);
            }
            Ok(out)
        })
    }

    /// The faces among `among` (record indices) flush with record face `face`: on one plane with
    /// it within the larger of the body's and the kernel's zone tolerance inside the body's loose
    /// box, their outward sides the same way round
    /// (`solidcore::query::faces_continue::planes_flush`), with or without an edge between them.
    /// `face` itself and a face that is not flat are never among them. The pieces of a plate's
    /// face that a notch or a slot splits apart (#24180 W19).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces; the kernel's error.
    pub fn faces_flush_with(
        &self,
        order: &Order,
        face: usize,
        among: &[usize],
    ) -> Result<Vec<usize>> {
        use solidcore::query::faces_continue::{planes_flush, Continues};
        let f = order::face(order, face)?;
        let ids = among
            .iter()
            .map(|&g| order::face(order, g).map(|id| (g, id)))
            .collect::<Result<Vec<_>>>()?;
        read_body("faces_flush_with", self, |k, b| {
            let region = brep_bounding_box(k, b, false)?;
            let tol = zone_tol3d(k, solidcore::geom::tol::USE_DEFAULT).max(b.tolerance());
            let mut flush = Vec::new();
            for &(g, id) in &ids {
                if id != f && planes_flush(b, f, id, tol, &region)? == Continues::Proved {
                    flush.push(g);
                }
            }
            Ok(flush)
        })
    }

    /// The loops of record face `face`, each as the record edges it runs along (through `order`),
    /// in the order the loop runs: the loops as the kernel lists them on the face's primary use,
    /// the outer loop first and then the holes. An edge a loop runs along twice (a seam) is
    /// listed once, where the loop first meets it. A loop of a lone vertex has no edges. An
    /// application that names a hole by a pick reads the hole's edges here, and measures them
    /// with [`Body::edge_closest_point`].
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces, or an edge of the face that `order` does
    /// not hold; any other kernel error.
    pub fn face_loops(&self, order: &Order, face: usize) -> Result<Vec<Vec<usize>>> {
        let f = order::face(order, face)?;
        read_body("face_loops", self, |_, b| {
            let mut loops = Vec::new();
            for l in face_p2::loops(b, f, false, None)? {
                let mut edges = Vec::new();
                for e in loop_edges(b, l)?.into_iter().flatten() {
                    let Some(i) = order.edges.iter().position(|&x| x == e) else {
                        return Ok(Err(Error::Argument));
                    };
                    edges.push(i);
                }
                loops.push(edges);
            }
            Ok(Ok(loops))
        })?
    }

    /// Points of the selected faces' trim curves that reach farthest in either direction along
    /// `axis`. For a planar face and an in-plane direction the boundary contains both extrema.
    ///
    /// # Errors
    /// An invalid face or axis, a missing trim curve, or a refused extrema solve.
    pub fn face_boundary_ends(
        &self,
        order: &Order,
        faces: &[usize],
        axis: [f64; 3],
    ) -> Result<Option<[[f64; 3]; 2]>> {
        let axis = cad_geom::affine::directed_unit(axis).ok_or(Error::Argument)?;
        let way = point(axis)?;
        let faces = faces
            .iter()
            .map(|&f| order::face(order, f))
            .collect::<Result<Vec<_>>>()?;
        read_body("face_boundary_ends", self, |k, b| {
            let mut edges = std::collections::BTreeSet::new();
            for f in faces {
                k.check_cancelled("face_boundary_ends")?;
                edges.extend(q::face_get_boundary_loops(b, f)?.edges);
            }
            let mut span: Option<[Point3; 2]> = None;
            for e in edges {
                k.check_cancelled("face_boundary_ends")?;
                let edge = b.edge(e)?;
                let Some(curve) = edge.curve.as_ref() else {
                    return Ok(Err(Error::Unsupported("a face trim has no curve")));
                };
                let [lo, hi] = curve.directional_ends(k, &edge.interval, way)?;
                let [low, high] = span.get_or_insert([lo, hi]);
                if cad_geom::affine::distance_along(array(*low), axis, array(lo)) < 0.0 {
                    *low = lo;
                }
                if cad_geom::affine::distance_along(array(*high), axis, array(hi)) > 0.0 {
                    *high = hi;
                }
            }
            Ok(Ok(span.map(|ends| ends.map(array))))
        })?
    }

    /// Whether a generator on the common cylinder of `faces` reaches their trimmed area.
    /// The generator runs through `through` along `axis`; the plane normal to `plane_normal`
    /// contains both the generator and the cylinder's axis, so it meets the cylinder in two
    /// parallel generators. Any rim stretch in that plane is on one of those two generators.
    /// Intersect the rims before classifying each interval, so short or disconnected stretches
    /// are included without looking for them at regular sample points.
    ///
    /// # Errors
    /// Invalid line or plane geometry, or a refused trim intersection or classification.
    pub fn cylinder_generator_meets_faces(
        &self,
        order: &Order,
        faces: &[usize],
        through: [f64; 3],
        axis: [f64; 3],
        plane_normal: [f64; 3],
        tolerance: f64,
    ) -> Result<bool> {
        let (min, max) = self.loose_bounds()?;
        let [start, reference_point, end] =
            cad_geom::affine::line_covering_box(through, axis, min, max).ok_or(Error::Argument)?;
        let line = solidcore_record::brep::Curve::Line { start, end };
        let segment =
            solidcore::curve::line::Line::create_line_segment(3, point(start)?, point(end)?, None)
                .map_err(status)?;
        let mut cuts = self.outline_cuts_in_plane(
            order,
            faces,
            &line,
            [0.0, 1.0],
            [reference_point, plane_normal],
            true,
        )?;
        cuts.dedup();
        let on_trim = |t| {
            let p = array(segment.evaluate_point(t));
            for &f in faces {
                if self.point_on_face(order, f, p, tolerance)?.is_some() {
                    return Ok(true);
                }
            }
            Ok::<_, Error>(false)
        };
        for (&a, &b) in cuts.iter().zip(cuts.iter().skip(1)) {
            if on_trim(middle(a, b))? {
                return Ok(true);
            }
        }
        // A generator can just touch a trim where its angle is an extremum of the face.
        for t in cuts {
            if on_trim(t)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Where the rim of record faces `faces` cuts `outline`, a curve over `interval` (the record's
    /// parameter) that lies in the plane through `point` with normal `normal`: the outline's
    /// parameters, in order. The rim is [`Body::rim_edges`]: the edges with a face of the set on
    /// one side only, so not a seam or an edge between two faces of the set, smooth or not. A
    /// crossing of a rim edge with the plane (`edge_plane_crossings`; a stretch gives its two ends)
    /// is a cut when the kernel's closest point of the outline to it is within the edge's tolerance
    /// and inside `interval`; a crossing at a vertex already cut is not cut again. So an outline
    /// that is one line of the plane keeps only the crossings on that line, and two edges meeting
    /// at a vertex on it cut it once.
    ///
    /// A crossing inside an edge is cut where the outline meets the surface of the face across the
    /// edge (`edge_crossing_on_face`): the edge's curve holds the rim only to its tolerance (a
    /// traced curve's), the face's surface exactly. So the cut is exact when the outline lies on
    /// the set's own surface, as a contour lies on a sphere and a silhouette on a cone. A crossing
    /// at a vertex is the vertex's, and a stretch's ends are where the edge leaves the plane within
    /// its tolerance.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces, a face with no side that faces out, a
    /// coordinate that is not finite or an outline the kernel can't hold; [`Error::Unsupported`]
    /// for a rim edge without exactly one face across it (a sheet's free edge, an edge of three
    /// faces); the kernel's refusal of a normal of no direction or an interval that doesn't
    /// increase, and of a cut its solve doesn't reach within the edge's tolerance
    /// ([`Error::Status`]); any other kernel error.
    pub fn outline_cuts(
        &self,
        order: &Order,
        faces: &[usize],
        outline: &solidcore_record::brep::Curve,
        interval: [f64; 2],
        point_on: [f64; 3],
        normal: [f64; 3],
    ) -> Result<Vec<f64>> {
        self.outline_cuts_in_plane(order, faces, outline, interval, [point_on, normal], false)
    }

    fn outline_cuts_in_plane(
        &self,
        order: &Order,
        faces: &[usize],
        outline: &solidcore_record::brep::Curve,
        interval: [f64; 2],
        [point_on, normal]: [[f64; 3]; 2],
        allow_free_edges: bool,
    ) -> Result<Vec<f64>> {
        let set = faces
            .iter()
            .map(|&i| order::face(order, i))
            .collect::<Result<Vec<_>>>()?;
        let (on, normal) = (point(point_on)?, point(normal)?);
        let record = solidcore_convert::curve(outline).map_err(|_| Error::Argument)?;
        read_body("outline_cuts", self, |k, b| {
            let made = from_parameters::from_parameters(k, &record, interval)?;
            let rims = match rim_edges(b, &set)? {
                Ok(rims) => rims,
                Err(e) => return Ok(Err(e)),
            };
            let (mut cuts, mut cut_vertices) = (Vec::new(), Vec::new());
            for e in rims {
                let tolerance = b.edge(e)?.tolerance;
                for crossing in q::edge_plane_crossings(k, b, e, on, normal)? {
                    let (ends, stretch) = match crossing {
                        q::PlaneCrossing::Point(p) => (vec![p], false),
                        q::PlaneCrossing::Along { start, end } => (vec![start, end], true),
                    };
                    for end in ends {
                        if end.vertex.is_some_and(|v| cut_vertices.contains(&v)) {
                            continue;
                        }
                        // a cut only within the edge's tolerance of the outline (written to
                        // accept: a distance that isn't a number is no cut)
                        let near = q::curve_closest_point(k, &made.curve, end.point)?;
                        let within = near.closest.distance <= tolerance;
                        if !within {
                            continue;
                        }
                        // Inside the edge, its curve holds the rim only to its tolerance: the cut
                        // is where the outline meets the face across the edge. A vertex is its own
                        // point, and a stretch ends where the edge leaves the plane's tolerance.
                        let at = if stretch || end.vertex.is_some() {
                            near.parameter
                        } else {
                            match across(b, e, &set, allow_free_edges)? {
                                Ok(Some(face)) => q::edge_crossing_on_face(
                                    k,
                                    b,
                                    e,
                                    face,
                                    &made.curve,
                                    &made.interval,
                                    near.parameter,
                                )?,
                                // On a free rim the trim curve itself bounds the sheet.
                                Ok(None) => near.parameter,
                                Err(refusal) => return Ok(Err(refusal)),
                            }
                        };
                        let t = from_parameters::record_parameter(
                            &record,
                            interval,
                            at,
                            made.curve.evaluate_point(k, at)?,
                        );
                        // on its interval as the kernel classifies it: a cut a solve rounds just
                        // past an end is on that end
                        if let Some(t) = from_parameters::on_interval(interval, t) {
                            cuts.push(t);
                            cut_vertices.extend(end.vertex);
                        }
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            Ok(Ok(cuts))
        })?
    }

    /// The distance from record vertex `vertex`'s point to `p`, with its proved rounding bound.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the vertices or a coordinate that is not finite; the
    /// kernel's refusal of a distance that overflows.
    pub fn vertex_distance(&self, order: &Order, vertex: usize, p: [f64; 3]) -> Result<Distance> {
        let (v, p) = (order::vertex(order, vertex)?, point(p)?);
        read_body("vertex_distance", self, |_, b| {
            q::vertex_distance(b, v, p).map(Distance::from)
        })
    }

    /// The outward unit normal of record face `face` at the middle of its record edge `edge`'s
    /// interval (the edge use's point on the face; `query::api_queries::face_normal_at_edge`),
    /// with its proved bound, in the sense of the face's use that faces out of its material
    /// (chosen by its two sides' regions, whatever way its surface is parameterised: at a
    /// cavity, into the cavity): or, for a face with material on neither side, of its upward
    /// face use (its surface normal's side). The sense is that use's orientation, proved.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges or faces, or an edge that does not bound
    /// the face; [`Error::Unsupported`] for a face with material on both sides (a partition
    /// between two material regions, or a fin inside one): no side of it faces out;
    /// [`Error::UnsureRegion`] for a side the kernel is unsure is material;
    /// [`Error::Degenerate`] at a point where the surface has no normal (a pole, an apex); the
    /// kernel's error (a refused certification too).
    pub fn face_normal_at_edge(&self, order: &Order, edge: usize, face: usize) -> Result<Normal> {
        let (e, f) = (order::edge(order, edge)?, order::face(order, face)?);
        let n = with_body("face_normal_at_edge", self, |k, b| {
            if edge::edgeuse_of_face(b, e, Some(f))?.is_none() {
                return Ok(Err(Error::Argument));
            }
            let fu = match outer_faceuse(b, f)? {
                Ok(fu) => fu,
                Err(e) => return Ok(Err(e)),
            };
            face_normal_at_edge(k, b, e, f, fu).map(Ok)
        })??;
        Ok(Normal {
            value: array(n.normal.value),
            bound: n.normal.bound,
        })
    }

    /// The outward unit normal at `p` on trimmed record face `face`, or `None` off that face.
    /// A point is on the face within the body's zone tolerance and the face's own (their
    /// intersection tolerance), the band in which [`Body::classify_points`] puts a point on
    /// that face; the normal has the material-side sense of [`Body::face_normal_at_edge`].
    ///
    /// # Errors
    /// [`Error::Argument`] for an invalid face index or non-finite point; those of
    /// [`Body::face_normal_at_edge`] for an undefined normal or material side.
    pub fn face_normal_at_point(
        &self,
        order: &Order,
        face: usize,
        p: [f64; 3],
    ) -> Result<Option<Normal>> {
        let (f, p) = (order::face(order, face)?, point(p)?);
        with_body("face_normal_at_point", self, |k, b| {
            let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
            Ok(face_normal_in_body(k, b, f, p, tol))
        })?
    }

    /// [`Body::face_normal_at_point`] for each `(face, point)` of `queries`, in their order,
    /// under one lock and one rollback snapshot of the body. A query whose normal the kernel
    /// cannot give (a singular normal, no material side there) is `None`, as one off its face
    /// is, and the others are still answered.
    ///
    /// # Errors
    /// [`Error::Argument`] for an invalid face index or non-finite point; a cancel, or the work
    /// budget spent (the body is rolled back).
    pub fn face_normals_at_points(
        &self,
        order: &Order,
        queries: &[(usize, [f64; 3])],
    ) -> Result<Vec<Option<Normal>>> {
        let queries = queries
            .iter()
            .map(|&(face, p)| Ok((order::face(order, face)?, point(p)?)))
            .collect::<Result<Vec<_>>>()?;
        with_body("face_normals_at_points", self, |k, b| {
            let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
            let mut out = Vec::with_capacity(queries.len());
            for &(f, p) in &queries {
                k.check_cancelled("face_normals_at_points")?;
                match face_normal_in_body(k, b, f, p, tol) {
                    Ok(n) => out.push(n),
                    Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Ok(Err(e)),
                    Err(_) => out.push(None),
                }
            }
            Ok(Ok(out))
        })?
    }

    /// What the face of each of `balls` is like in it ([`FaceInBall`]), in their order, under one
    /// lock and one rollback snapshot of the body: the kernel's `query::face_ball`, with each
    /// face's borders and net made once for all its balls. `None` where the point is off its face
    /// or has no normal, as in [`Body::face_normals_at_points`].
    ///
    /// # Errors
    /// [`Error::Argument`] for an invalid face index, a coordinate that is not finite or a radius
    /// that is not finite or negative; the kernel's error reading a face; a cancel, or the work
    /// budget spent (the body is rolled back).
    pub fn faces_in_balls(
        &self,
        order: &Order,
        balls: &[FaceBall],
    ) -> Result<Vec<Option<FaceInBall>>> {
        let asked = balls
            .iter()
            .map(|b| {
                if !(b.radius.is_finite() && b.radius >= 0.0) {
                    return Err(Error::Argument);
                }
                let line = point(b.line)? - Point3::ZERO;
                Ok((
                    order::face(order, b.face)?,
                    point(b.on)?,
                    point(b.centre)?,
                    line,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        with_body("faces_in_balls", self, |k, b| {
            let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
            let mut faces = std::collections::BTreeMap::new();
            let mut out = Vec::with_capacity(balls.len());
            for (ball, &(f, on, centre, line)) in balls.iter().zip(&asked) {
                k.check_cancelled("faces_in_balls")?;
                let (uv, normal) = match face_uv_normal_in_body(k, b, f, on, tol) {
                    Ok(Some(found)) => found,
                    Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Ok(Err(e)),
                    Ok(None) | Err(_) => {
                        out.push(None);
                        continue;
                    }
                };
                let (mut room, mut beside, mut turn) = (f64::INFINITY, f64::INFINITY, Some(0.0));
                if ball.radius > 0.0 {
                    let face = match faces.entry(ball.face) {
                        std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::btree_map::Entry::Vacant(e) => {
                            e.insert(solidcore::query::face_ball::FaceBall::of(k, b, f)?)
                        }
                    };
                    room = face.room(k, centre)?;
                    beside = face.beside(k, centre, line, ball.radius)?;
                    turn = face.turn(centre, uv, ball.radius)?;
                }
                out.push(Some(FaceInBall {
                    normal,
                    room,
                    beside,
                    turn,
                }));
            }
            Ok(Ok(out))
        })?
    }

    /// Where faces `a` and `b` cross at `p` (a point where they meet, as an imprint of one by the
    /// other finds it): `p` lies on both faces within `tolerance` ([`Body::point_on_face`]) and
    /// their unit normals there ([`Body::face_normal_at_point`]) are apart by more than the angle
    /// whose cosine is `max_cos`, either way round (|n · m| < `max_cos`), so the faces pass
    /// through each other there rather than touch or lie on one another. The point of `a` nearest
    /// `p` where they cross; `None` where `p` is off either face, where the normals are nearer
    /// parallel than that, and where either face has no normal there (a pole, an apex, no side
    /// that faces out).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past either body's faces, a coordinate that is not
    /// finite, a tolerance that is not finite and positive or a cosine outside 0 to 1; the
    /// kernel's error, a stop among them.
    pub fn faces_cross_at(
        a: FaceIn<'_>,
        b: FaceIn<'_>,
        p: [f64; 3],
        tolerance: f64,
        max_cos: f64,
    ) -> Result<Option<[f64; 3]>> {
        if !(max_cos.is_finite() && (0.0..=1.0).contains(&max_cos)) {
            return Err(Error::Argument);
        }
        let Some(on_a) = a.body.point_on_face(a.order, a.face, p, tolerance)? else {
            return Ok(None);
        };
        let Some(on_b) = b.body.point_on_face(b.order, b.face, p, tolerance)? else {
            return Ok(None);
        };
        let (Some(n), Some(m)) = (normal_or_none(a, on_a)?, normal_or_none(b, on_b)?) else {
            return Ok(None);
        };
        let crossing = q::normals_cross(Vec3::from_array(n), Vec3::from_array(m), max_cos);
        Ok(crossing.then_some(on_a))
    }

    /// Where sheet face `a` crosses face `b`, read on `a`'s own surface with no imprint and no
    /// split (for where those refuse): `surface` is `a`'s record surface, sampled over the
    /// parameter box `domain` on a `grid` x `grid` grid ([`cad_geom::sheet_crossing`]). A sample
    /// is inside `a` within `tolerance` ([`Body::point_on_face`]); it is measured against `b`'s
    /// nearest point where that point is clear of `b`'s body's record edges `b_edges` by `clear`
    /// (a nearest point on an edge has no side). It is a crossing where the normals are apart by
    /// more than the angle whose cosine is `max_cos`. The point of `b` at each crossing.
    ///
    /// # Errors
    /// [`Error::Argument`] for a `grid` under 2 or over 257, a box or tolerances that are not
    /// finite, a tolerance that is not positive or a cosine outside 0 to 1; those of the
    /// queries it makes, a stop among them.
    #[allow(clippy::too_many_arguments)]
    pub fn crossings_on_grid(
        a: FaceIn<'_>,
        surface: &solidcore_record::brep::Surface,
        domain: [[f64; 2]; 2],
        b: FaceIn<'_>,
        b_edges: &[usize],
        clear: f64,
        tolerance: f64,
        max_cos: f64,
        grid: usize,
    ) -> Result<Vec<[f64; 3]>> {
        let [[u0, u1], [v0, v1]] = domain;
        let finite = [u0, u1, v0, v1, clear, tolerance]
            .iter()
            .all(|x| x.is_finite());
        let cosine = max_cos.is_finite() && (0.0..=1.0).contains(&max_cos);
        if !((2..=257).contains(&grid) && finite && tolerance > 0.0 && cosine) {
            return Err(Error::Argument);
        }
        let Ok(surf) = crate::eval_surface::ExactSurface::new(surface) else {
            return Ok(Vec::new());
        };
        let mut read = GridRead {
            surf,
            a,
            b,
            b_edges,
            clear,
            tolerance,
        };
        cad_geom::sheet_crossing::crossings_on_grid(&mut read, domain, grid, tolerance, max_cos)
    }

    /// [`Body::faces_cross_at`] at the middle of record edge `edge` of `a`'s body, an edge that
    /// bounds face `a` (a curve where `a` was cut along face `b`, by an imprint or a split): `a`'s
    /// normal there is read along the edge's own trim curve on `a`
    /// ([`Body::face_normal_at_edge`]), not by dropping the point onto `a`'s surface. Where that
    /// surface passes through the point more than once (a continuation that curls back through
    /// the face it continues, both on one surface), the drop can land outside `a` and find the
    /// point off it although the edge lies on it. The point of `b` nearest the edge's middle
    /// ([`Body::edge_middle`]) where they cross; `None` where it is off `b`, where the normals are
    /// nearer parallel than `max_cos` says, and where either face has no normal there.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges or either body's faces, an edge that does
    /// not bound `a`, a tolerance that is not finite and positive or a cosine outside 0 to 1; the
    /// kernel's error, a stop among them.
    pub fn edge_crosses_face_at_middle(
        a: FaceIn<'_>,
        edge: usize,
        b: FaceIn<'_>,
        tolerance: f64,
        max_cos: f64,
    ) -> Result<Option<[f64; 3]>> {
        if !(max_cos.is_finite() && (0.0..=1.0).contains(&max_cos)) {
            return Err(Error::Argument);
        }
        // The normal first: it refuses an edge that does not bound `a`, wherever its middle lies.
        let n = match a.body.face_normal_at_edge(a.order, edge, a.face) {
            Ok(n) => n.value,
            Err(Error::Degenerate | Error::Unsupported(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let p = a.body.edge_middle(a.order, edge)?;
        let Some(on_b) = b.body.point_on_face(b.order, b.face, p, tolerance)? else {
            return Ok(None);
        };
        let Some(m) = normal_or_none(b, on_b)? else {
            return Ok(None);
        };
        let crossing = q::normals_cross(Vec3::from_array(n), Vec3::from_array(m), max_cos);
        Ok(crossing.then_some(on_b))
    }

    /// The least side of record face `face`'s box, the one [`Body::face_boxes`] gives it
    /// ([`solidcore::query::api_queries::face_reach_box_least_side`]): a measure of the face that
    /// a long side does not raise (a tall narrow face's width, not its height).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces; the kernel's error for a face it cannot
    /// box.
    pub fn face_box_least_side(&self, order: &Order, face: usize) -> Result<f64> {
        let f = order::face(order, face)?;
        read_body("face_box_least_side", self, |k, b| {
            Ok(q::face_reach_box_least_side(k, b, f).map_err(status))
        })?
    }

    /// Where each of record edges `edges` has its crease turn over, from convex to concave, its
    /// faces parting by more than `smooth` radians on either side (the kernel's
    /// [`solidcore::query::tangent_edge::crease_turns`]): two tubes mitred, tangent at two points
    /// of the mitre's ellipse. Each turn as its record edge's index and its point, in the order
    /// of `edges`. An edge the kernel cannot decide gives none, and stays whole for the caller.
    /// Only `edges` are looked at: each costs its samples' enclosures, so a caller passes the
    /// edges whose crease can turn over, not every edge of a large body.
    ///
    /// # Errors
    /// A cancel, or the work budget spent; [`Error::Argument`] for an order that does not
    /// number this body or an edge index past it.
    pub fn crease_turns(
        &self,
        order: &Order,
        edges: &[usize],
        smooth: f64,
    ) -> Result<Vec<(usize, [f64; 3])>> {
        let edges = edges
            .iter()
            .map(|&i| order::edge(order, i).map(|e| (i, e)))
            .collect::<Result<Vec<_>>>()?;
        with_body("crease_turns", self, |k, b| {
            let mut out = Vec::new();
            for (i, e) in edges {
                match solidcore::query::tangent_edge::crease_turns(k, b, e, smooth) {
                    Ok(turns) => out.extend(turns.into_iter().map(|(_, p)| (i, [p.x, p.y, p.z]))),
                    Err(err) if err.is_cancelled() => return Err(err),
                    Err(_) => {}
                }
            }
            Ok(out)
        })
    }

    /// The record vertices where a crease closes (the kernel's
    /// [`solidcore::query::edge_turn::crease_closings`], faces within `angle` radians of tangent
    /// there): two edges between faces that touch at the vertex but cross along the edges, as
    /// the halves of a mitre's ellipse between two tubes meet where the tubes are tangent.
    /// Sorted.
    ///
    /// # Errors
    /// The kernel's, for an `angle` not in `(0, pi / 2)`; a cancel.
    pub fn crease_closings(&self, order: &Order, angle: f64) -> Result<Vec<usize>> {
        with_body("crease_closings", self, |k, b| {
            let found = solidcore::query::edge_turn::crease_closings(k, b, angle)?;
            Ok(order
                .vertices
                .iter()
                .enumerate()
                .filter(|(_, v)| found.contains(v))
                .map(|(i, _)| i)
                .collect())
        })
    }

    /// The principal curvatures of trimmed record face `face` at `p`, or `None` off that face
    /// (the band of [`Body::face_normal_at_point`]) and where the kernel has none there (a
    /// pole, an apex, a degenerate point): the kernel's
    /// [`solidcore::query::continuity::principal_curvatures_on_use`] on the face's outer use,
    /// signed convex positive against its outward normal, the material-side sense of
    /// [`Body::face_normal_at_point`]
    /// (`k1 >= k2`, 1/mm). A solid cylinder's side of radius `r` reads `(1/r, 0)`, a bore's
    /// `(0, -1/r)`, the inner side of a torus one of each sign.
    ///
    /// # Errors
    /// [`Error::Argument`] for an invalid face index or non-finite point;
    /// [`Error::Unsupported`] for a face with material on both sides; the kernel's error.
    pub fn face_principal_curvatures_at(
        &self,
        order: &Order,
        face: usize,
        p: [f64; 3],
    ) -> Result<Option<crate::continuity::Principal>> {
        let (f, p) = (order::face(order, face)?, point(p)?);
        with_body("face_principal_curvatures_at", self, |k, b| {
            let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
            let within = match face_point_tol(k, b, f, tol) {
                Ok(within) => within,
                Err(e) => return Ok(Err(e)),
            };
            if q::face_parameters_at_point(k, b, f, p, within)?.is_none() {
                return Ok(Ok(None));
            }
            let outer = match outer_faceuse(b, f)? {
                Ok(fu) => fu,
                Err(e) => return Ok(Err(e)),
            };
            let Some(pr) =
                solidcore::query::continuity::principal_curvatures_on_use(k, b, f, outer, p)?
            else {
                return Ok(Ok(None));
            };
            Ok(Ok(Some(crate::continuity::Principal {
                k1: pr.k1,
                k2: pr.k2,
                gaussian: pr.gaussian,
                mean: pr.mean,
                d1: array(pr.d1),
                d2: array(pr.d2),
            })))
        })?
    }

    /// Classify all `points` and resolve boundary faces and outward normals in one
    /// rollback scope. A single mutable B-rep query classifies the whole batch without
    /// another body copy. Face boxes are built once and exclude distant faces before
    /// exact trimmed-face membership is tested, in record order.
    ///
    /// `face` selects one normal's face for all boundary points; without it the first
    /// containing face is chosen per point. Classes remain relative to the whole body.
    ///
    /// # Errors
    /// [`Error::Argument`] for non-finite coordinates, an invalid face index, or a
    /// point that has no containing selected face; [`Error::Unsupported`] when
    /// a point lies only on material/material partitions (never merely when a candidate
    /// face, or a face sharing the point's edge or vertex, is a partition); those of
    /// classification, face boxes and [`Body::face_normal_at_point`].
    pub fn classify_points_with_normals(
        &self,
        order: &Order,
        points: &[[f64; 3]],
        face: Option<PointNormalFace>,
    ) -> Result<Vec<ClassifiedPoint>> {
        for &p in points {
            point(p)?;
        }
        match face {
            Some(PointNormalFace::Index(i)) => {
                order::face(order, i)?;
            }
            Some(PointNormalFace::Point(p)) => {
                point(p)?;
            }
            None => {}
        }
        with_body("classify_points_with_normals", self, |k, b| {
            Ok(classify_with_normals(k, b, order, points, face))
        })?
    }

    /// Which sides of the plane through `p` with `normal` immediately enter material of this
    /// body: `negative` for `-normal`, `positive` for `+normal`. Decided on exact B-rep
    /// classification and outward face normals (no mesh, and no body-size-scaled probe step).
    ///
    /// A point strictly inside material enters both sides; a point outside enters neither; a
    /// point on the boundary enters the side opposite the outward normals of the solid faces
    /// holding it, falling back to an exact probe just outside the boundary tolerance band only
    /// at an ambiguous boundary (a grazing side wall, sharp ridge/groove, or face without an
    /// outward material side).
    ///
    /// # Errors
    /// [`Error::Argument`] for a non-finite coordinate or a zero normal; those of point
    /// classification and face boxes.
    pub fn material_sides_at(
        &self,
        order: &Order,
        p: [f64; 3],
        normal: [f64; 3],
    ) -> Result<MaterialSides> {
        let p = point(p)?;
        let n = solidcore::query::line_unit_direction(point(normal)?).ok_or(Error::Argument)?;
        with_body("material_sides_at", self, |k, b| {
            Ok(material_sides_in_body(k, b, order, p, n))
        })?
    }

    /// The area of record face `face` (`SmApiFaceComputeArea`) at `relative_accuracy`, as the
    /// kernel's contract takes it (ops passes it on as given). **Estimated, not proved**
    /// ([`MassPropertiesEstimate`]).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces; [`Error::Refused`] for an accuracy the
    /// kernel refuses, in its words; [`Error::Status`] `SM_ERR_INVALID_INPUT` for an area that
    /// is not finite; the kernel's error.
    pub fn face_area(&self, order: &Order, face: usize, relative_accuracy: f64) -> Result<f64> {
        let f = order::face(order, face)?;
        let a = read_else_make(
            "face_area",
            self,
            |k, b| face_area_prepared(k, b, f, relative_accuracy),
            |k, b| face_area(k, b, f, relative_accuracy),
        )??;
        if !a.is_finite() {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok(a)
    }

    /// The point of record face `face`'s surface nearest `p`, when `p` lies on that face itself
    /// within `tolerance` (on its trimmed area, an edge or a vertex of it), else `None`: the
    /// kernel drops `p` onto the surface and classifies it against the face's own trim loops
    /// (`query::face::p1::point_on_face`), so a point on another face of the same surface is
    /// not on this one.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces, a coordinate that is not finite or a
    /// tolerance that is not finite and positive; the kernel's error.
    pub fn point_on_face(
        &self,
        order: &Order,
        face: usize,
        p: [f64; 3],
        tolerance: f64,
    ) -> Result<Option<[f64; 3]>> {
        let f = order::face(order, face)?;
        let p = point(p)?;
        if !(tolerance.is_finite() && tolerance > 0.0) {
            return Err(Error::Argument);
        }
        with_body_rays("point_on_face", self, |k, b, _| {
            face_p1::point_on_face_edit(k, b, f, p, tolerance)
                .map(|n| Ok(n.map(|n| [n.x, n.y, n.z])))
        })?
    }

    /// The point of record face `face`'s surface nearest `p`, when `p` lies within `tolerance` of
    /// that surface inside the face's outer boundary or on it, else `None`: [`Body::point_on_face`]
    /// against the outer trim loop alone (`query::face::p1::point_within_face_outline`), so a point
    /// over an opening in the face (the mouth of a bore) passes and one past the face's edge does
    /// not.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces, a coordinate that is not finite or a
    /// tolerance that is not finite and positive; the kernel's error.
    pub fn point_within_face_outline(
        &self,
        order: &Order,
        face: usize,
        p: [f64; 3],
        tolerance: f64,
    ) -> Result<Option<[f64; 3]>> {
        let f = order::face(order, face)?;
        let p = point(p)?;
        if !(tolerance.is_finite() && tolerance > 0.0) {
            return Err(Error::Argument);
        }
        with_body_rays("point_within_face_outline", self, |k, b, _| {
            face_p1::point_within_face_outline_edit(k, b, f, p, tolerance)
                .map(|n| Ok(n.map(|n| [n.x, n.y, n.z])))
        })?
    }

    /// A point of record face `face` near `near` that keeps clear of the face's edges, so a pick
    /// there finds the face alone (the nearest such point past an edge or a square corner): at
    /// least `reach` from every edge but its seams, capped at half the room its roomiest interior
    /// sample has
    /// (`query::api_queries::face_point_clear_of_edges`), on the exact surface, trims and edges.
    /// `None` when no point of the face is clear of its edges or the kernel finds no closest
    /// point. The face's line classifications run on the body in place, so lazy UV trim curves
    /// stay on it.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces, a coordinate that is not finite or a
    /// `reach` that is not finite and positive; the kernel's error.
    pub fn face_point_clear_of_edges(
        &self,
        order: &Order,
        face: usize,
        near: [f64; 3],
        reach: f64,
    ) -> Result<Option<[f64; 3]>> {
        let f = order::face(order, face)?;
        let near = point(near)?;
        if !(reach.is_finite() && reach > 0.0) {
            return Err(Error::Argument);
        }
        let found = with_body("face_point_clear_of_edges", self, |k, b| {
            answer(q::face_point_clear_of_edges(
                k,
                b,
                BrepId::from_index(0),
                f,
                near,
                reach,
            ))
        })?;
        Ok(found.flatten().map(array))
    }

    /// The area of record face `face` and the centroid of that area
    /// (`SmApiFaceComputeCentroid`, one integration of the area and its first moments) at
    /// `relative_accuracy`, as the kernel's contract takes it (ops passes it on as given).
    /// **Estimated, not proved** ([`MassPropertiesEstimate`]).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces; [`Error::Refused`] for an accuracy the
    /// kernel refuses or a face of no area, in its words; [`Error::Status`]
    /// `SM_ERR_INVALID_INPUT` for a result that is not finite; the kernel's error.
    pub fn face_centroid(
        &self,
        order: &Order,
        face: usize,
        relative_accuracy: f64,
    ) -> Result<FaceCentroid> {
        let f = order::face(order, face)?;
        FaceCentroid::finite(read_else_make(
            "face_centroid",
            self,
            |k, b| face_centroid_prepared(k, b, f, relative_accuracy),
            |k, b| face_centroid(k, b, f, relative_accuracy),
        )??)
    }

    /// [`Body::face_centroid`] of each of the record faces `faces`, in their order: the same
    /// answers, bit for bit, each face with its own error. The body is read once and its faces
    /// are measured side by side on the kernel's worker threads.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces; the error of a call that could not run
    /// (a cancellation before it started, a body left unfinished).
    pub fn face_centroids(
        &self,
        order: &Order,
        faces: &[usize],
        relative_accuracy: f64,
    ) -> Result<Vec<Result<FaceCentroid>>> {
        let ids = faces
            .iter()
            .map(|&face| order::face(order, face))
            .collect::<Result<Vec<_>>>()?;
        let read = read_body("face_centroids", self, |k, b| {
            Ok(face_centroids_prepared(k, b, &ids, relative_accuracy)
                .into_iter()
                .map(|found| match found {
                    Err(solidcore::SolidError::PreparationRequired { .. }) => None,
                    found => Some(found.map_err(status).and_then(FaceCentroid::finite)),
                })
                .collect::<Vec<_>>())
        })?;
        // A face whose trims are still to be made is measured by the call that makes them.
        Ok(faces
            .iter()
            .zip(read)
            .map(|(&face, found)| {
                found.unwrap_or_else(|| self.face_centroid(order, face, relative_accuracy))
            })
            .collect())
    }

    /// The outward unit normal of record face `face` if the face is planar, with its proved
    /// bound; `None` for a face that is not. Planar is the kernel's test of the face's surface
    /// at the face's own tolerance (`SmSurface::IsPlanar`: a plane always is; another surface
    /// when its control net's box is that flat). The normal is the one
    /// [`Body::face_normal_at_edge`] gives at the first edge the kernel lists for the face: the
    /// sense of its use that faces out of its material, or for a sheet its upward use.
    /// An existing trim can be read directly. If evaluating the edge needs to prepare the
    /// B-rep, that edit runs under rollback.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces; [`Error::Unsupported`] for a planar face
    /// with no edge, or one with material on both sides (no side of it faces out);
    /// [`Error::UnsureRegion`] for a side the kernel is unsure is material; the kernel's error
    /// (a face without a surface, a refused certification).
    pub fn face_plane_normal(&self, order: &Order, face: usize) -> Result<Option<Normal>> {
        let f = order::face(order, face)?;
        read_else_edit(
            "face_plane_normal",
            self,
            |k, b| match plane_normal(k, LazyBrep::Prepared(b), f) {
                Err(solidcore::SolidError::PreparationRequired { .. }) => Ok(None),
                answer => answer.map(Some),
            },
            |k, b| plane_normal(k, b.into(), f),
        )?
    }

    /// Outward normals and estimated areas of this body's planar faces, in record-face order.
    /// Curved faces are omitted. The area estimate uses the kernel integrator at `1e-8` relative
    /// accuracy; planar classification and normals use the face's own tolerance.
    ///
    /// # Errors
    /// The errors of [`Body::face_plane_normal`] and [`Body::face_area`].
    pub fn planar_face_areas(&self, order: &Order) -> Result<Vec<([f64; 3], f64)>> {
        let [face_count, _, _] = self.counts()?;
        let mut faces = Vec::new();
        for face in 0..face_count {
            if let Some(normal) = self.face_plane_normal(order, face)? {
                let area = self.face_area(order, face, 1e-8)?;
                faces.push((normal.value, area));
            }
        }
        Ok(faces)
    }

    /// Where record face `face` lies along `direction`, when it is a plane square to it: the
    /// signed distance from `origin` to the face's plane measured along `direction` (a point of
    /// the face, its centroid, dotted with the unit `direction`), and the face's own tolerance
    /// (`SmFace::GetTolerance`), the distance within which the kernel takes a point for being on
    /// the face. `None` for a face that is not planar ([`Body::face_plane_normal`]) or whose
    /// normal is not parallel to `direction`: the normal's cross with the unit `direction` is
    /// longer than the normal's proved bound plus the kernel's model tolerance
    /// (`NL_MTOL`, `nurbs::math::MODEL_TOL`), the tilt below which the kernel takes two
    /// directions for the same.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces, a `direction` or `origin` that is not
    /// finite, or input the kernel's query refuses (a `direction` of no length); the errors of
    /// [`Body::face_plane_normal`] and [`Body::face_centroid`].
    pub fn face_square_level(
        &self,
        order: &Order,
        face: usize,
        direction: [f64; 3],
        origin: [f64; 3],
    ) -> Result<Option<SquareFaceLevel>> {
        let f = order::face(order, face)?;
        let direction = point(direction)?;
        let origin = point(origin)?;
        let Some(n) = self.face_plane_normal(order, face)? else {
            return Ok(None);
        };
        let on_face = point(self.face_centroid(order, face, 1e-8)?.centroid)?;
        let Some(level) =
            q::face_square_level(point(n.value)?, n.bound, on_face, direction, origin).map_err(
                |e| match e {
                    solidcore::SolidError::InvalidInput { .. } => Error::Argument,
                    e => status(e),
                },
            )?
        else {
            return Ok(None);
        };
        let tolerance = read_body("face_tolerance", self, |_k, b| {
            Ok(Ok::<f64, Error>(face::tolerance(b, f)?))
        })??;
        Ok(Some(SquareFaceLevel { level, tolerance }))
    }

    /// How far record face `face` strays across `direction`, when the kernel proves a bound
    /// ([`solidcore::prism::measure::face_straying`]): the face lies within it of a surface swept
    /// along `direction`, taken over the face's own size. Within the zone tolerance
    /// ([`crate::sweep::zone_tolerance`]) the face runs straight along `direction`. `None` where
    /// no bound is proved (see the kernel's list), or for a `direction` of no length.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or a `direction` that is not finite; the
    /// errors of the session.
    pub fn face_straying(
        &self,
        order: &Order,
        face: usize,
        direction: [f64; 3],
    ) -> Result<Option<f64>> {
        let f = order::face(order, face)?;
        let d = point(direction)?;
        read_body("face_straying", self, |k, b| {
            Ok(solidcore::prism::measure::face_straying(k, b, f, d))
        })
    }

    /// A proved interval `[lo, hi]` (radians, within `0..=pi`) of the angle between `direction`
    /// and record face `face`'s outward normal at every point of the face
    /// ([`solidcore::query::face_normal_angle::normal_angle_interval`]: plane, cylinder, cone,
    /// sphere, ring torus and ball patch over a ball that holds the face; B-spline nets,
    /// surfaces of revolution and extrusions of B-spline generators over the face's proved UV
    /// box). An upper end below a quarter turn makes the face's projection along `direction` a
    /// local diffeomorphism, not a one-to-one one (the kernel's docs). `None` where nothing is proved (another surface
    /// kind, a fitted net, a pole, a cone a quarter turn or wider, ...), or for a `direction`
    /// of no length.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces, a `direction` that is not finite, or a
    /// face without two uses; [`Error::Unsupported`] for a face with material on both sides;
    /// the errors of the session.
    pub fn face_normal_angle_interval(
        &self,
        order: &Order,
        face: usize,
        direction: [f64; 3],
    ) -> Result<Option<[f64; 2]>> {
        let f = order::face(order, face)?;
        let d = point(direction)?;
        read_body("face_normal_angle_interval", self, |k, b| {
            let fu = match outer_faceuse(b, f)? {
                Ok(fu) => fu,
                Err(e) => return Ok(Err(e)),
            };
            Ok(Ok(normal_angle_interval(k, b, f, fu, d)?))
        })?
    }

    /// [`Body::face_normal_angle_interval`] that also bounds a face on a ring torus by the
    /// heights of its points over the torus's major circle
    /// ([`solidcore::query::face_normal_angle::normal_angle_interval_on_rounds`]): a round that
    /// runs a whole turn, on which the other proves nothing. Its own entry, so what reads the
    /// other (a weld's footprint, an extrude to the next face) does not change.
    ///
    /// # Errors
    /// Those of [`Body::face_normal_angle_interval`].
    pub fn face_normal_angle_interval_on_rounds(
        &self,
        order: &Order,
        face: usize,
        direction: [f64; 3],
    ) -> Result<Option<[f64; 2]>> {
        let f = order::face(order, face)?;
        let d = point(direction)?;
        read_body("face_normal_angle_interval_on_rounds", self, |k, b| {
            let fu = match outer_faceuse(b, f)? {
                Ok(fu) => fu,
                Err(e) => return Ok(Err(e)),
            };
            Ok(Ok(normal_angle_interval_on_rounds(k, b, f, fu, d)?))
        })?
    }

    /// [`Body::face_normal_angle_interval`] narrowed by exact arc bounds on cylinders and ring
    /// tori ([`solidcore::query::face_normal_angle::normal_angle_interval_on_arcs`]). Used by
    /// extrude To Next so a torus fillet whose bounding ball reaches its minor circle's spine
    /// is still proved against the extrude direction.
    ///
    /// # Errors
    /// Those of [`Body::face_normal_angle_interval`].
    pub(crate) fn face_normal_angle_interval_on_arcs(
        &self,
        order: &Order,
        face: usize,
        direction: [f64; 3],
    ) -> Result<Option<[f64; 2]>> {
        let f = order::face(order, face)?;
        let d = point(direction)?;
        read_body("face_normal_angle_interval_on_arcs", self, |k, b| {
            let fu = match outer_faceuse(b, f)? {
                Ok(fu) => fu,
                Err(e) => return Ok(Err(e)),
            };
            Ok(Ok(normal_angle_interval_on_arcs(k, b, f, fu, d)?))
        })?
    }

    /// The circular record edge (through `order`) point `p` picks, of the edges listed in
    /// `among` (every edge when it is empty), with its distance: the edge whose circle
    /// ([`circle_edge::edge_circle`]) is nearest `p` within `tolerance`, measured to the edge
    /// (`edge_closest_point`) or to the circle's centre (`point_distance`), whichever is nearer,
    /// so a pick on a rim or at its centre takes it. The first of equally near edges; `None`
    /// when no circular edge is within `tolerance`.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges, or a coordinate or a tolerance that is
    /// not finite; the kernel's error.
    pub fn circle_edge_at(
        &self,
        order: &Order,
        p: [f64; 3],
        tolerance: f64,
        among: &[usize],
    ) -> Result<Option<(usize, f64)>> {
        let at = point(p)?;
        if !tolerance.is_finite() {
            return Err(Error::Argument);
        }
        let all: Vec<usize> = (0..order.edges.len()).collect();
        let among = if among.is_empty() { &all[..] } else { among };
        let edges = among
            .iter()
            .map(|&i| order::edge(order, i).map(|e| (i, e)))
            .collect::<Result<Vec<_>>>()?;
        read_body("circle_edge_at", self, |k, b| {
            let mut best: Option<(usize, f64)> = None;
            for (i, e) in edges {
                let Some(c) = circle_edge::edge_circle(k, b, e)? else {
                    continue;
                };
                let to_centre = q::point_distance(at, c.center)?.value;
                let d = match answer(q::edge_closest_point(k, b, e, at))? {
                    Some(on) if on.closest.distance < to_centre => on.closest.distance,
                    _ => to_centre,
                };
                if d <= tolerance && best.is_none_or(|(_, x)| d < x) {
                    best = Some((i, d));
                }
            }
            Ok(best)
        })
    }

    /// Record edge `edge`'s circle ([`circle_edge::edge_circle`]) with its axis pointing out of
    /// the body ([`circle_edge::axis_out_of_material`], from the outward normals of the faces
    /// along the edge at its middle, [`Body::face_normal_at_edge`]): out of a hole's or a
    /// boss's cap. `None` for an edge that is no circle, and for a circle between two faces
    /// that lean neither way along its axis (two walls).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges; those of
    /// [`Body::face_normal_at_edge`]; the kernel's error.
    pub fn rim_circle(&self, order: &Order, edge: usize) -> Result<Option<RimCircle>> {
        let e = order::edge(order, edge)?;
        with_body("rim_circle", self, |k, b| {
            let Some(c) = circle_edge::edge_circle(k, b, e)? else {
                return Ok(Ok(None));
            };
            let mut normals = Vec::new();
            for f in edge::faces(b, e, None)? {
                let fu = match outer_faceuse(b, f)? {
                    Ok(fu) => fu,
                    Err(e) => return Ok(Err(e)),
                };
                let n = face_normal_at_edge(k, b, e, f, fu)?;
                normals.push((n.normal.value, n.normal.bound));
            }
            let axis = circle_edge::axis_out_of_material(c.axis, &normals)?;
            Ok(Ok(axis.map(|axis| RimCircle {
                center: array(c.center),
                axis: array(axis),
                radius: c.radius,
            })))
        })?
    }

    /// What record face `face` gives towards the direction a set of faces runs straight along
    /// ([`straight_direction`]), with its band for the zone tolerance `zone`: its plane's normal,
    /// its cylinder's axis, or neither ([`solidcore::prism::measure::face_run`]). A unit `d`
    /// inside the band is one along which [`Body::face_straying`] is within `zone`.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces; the errors of the session.
    pub fn face_run(&self, order: &Order, face: usize, zone: f64) -> Result<FaceRun> {
        self.face_run_with(order, face, zone, false)
    }

    /// [`Body::face_run`]; with `nets`, a flat B-spline face gives its plane as well.
    fn face_run_with(&self, order: &Order, face: usize, zone: f64, nets: bool) -> Result<FaceRun> {
        let f = order::face(order, face)?;
        read_body("face_run", self, |k, b| {
            Ok(Ok::<FaceRun, Error>(solidcore::prism::measure::face_run(
                k, b, f, zone, nets,
            )))
        })?
    }

    /// The unit direction into record face `face` from the middle of its record edge `edge`'s
    /// interval: in the face's tangent plane there, square to the edge, pointing into the face.
    /// It is the binormal of the face's use of the edge
    /// ([`solidcore::query::api_queries::edge_inward`]: the face use's normal crossed with the
    /// edge use's tangent), so which side is "into" comes from the face's loop and its
    /// normal, not from where the face's points lie: a face that is not convex is read as a
    /// convex one is. The vector is rounded, not certified; its side is the topology's.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges or faces, or an edge that does not bound
    /// the face; the kernel's error for a seam of the face (an edge it lies on both sides of, as
    /// a cylinder's), an edge use in no loop, no usable tangent or binormal, or an edge interval
    /// that is not finite.
    pub fn edge_inward(&self, order: &Order, edge: usize, face: usize) -> Result<[f64; 3]> {
        let [v] = self.edges_inward(order, &[(edge, [face])])?[..] else {
            return Err(Error::Internal("edge_inward: no direction".into()));
        };
        Ok(v[0])
    }

    /// [`Body::edge_inward`] for each edge of `pairs` into each of the faces beside it, read
    /// under one lock: one by one, each reading costs as much as the whole body is large.
    ///
    /// # Errors
    /// As [`Body::edge_inward`], for the first edge and face that has no direction.
    pub fn edges_inward<const N: usize>(
        &self,
        order: &Order,
        pairs: &[(usize, [usize; N])],
    ) -> Result<Vec<[[f64; 3]; N]>> {
        let mut asked = Vec::with_capacity(pairs.len() * N);
        for (edge, faces) in pairs {
            for face in faces {
                asked.push((order::edge(order, *edge)?, order::face(order, *face)?));
            }
        }
        let read = with_body("edge_inward", self, |k, b| {
            let mut out = Vec::with_capacity(asked.len());
            for &(e, f) in &asked {
                k.check_cancelled("edge_inward")?;
                if edge::edgeuse_of_face(b, e, Some(f))?.is_none() {
                    return Ok(Err(Error::Argument));
                }
                out.push(array(q::edge_inward(k, b, e, f)?));
            }
            Ok(Ok(out))
        })??;
        let mut read = read.into_iter();
        Ok(pairs
            .iter()
            .map(|_| std::array::from_fn(|_| read.next().unwrap_or_default()))
            .collect())
    }

    /// Points beside the rim of record face `face` ([`Body::rim_edges`] of the face alone, so no
    /// seam), on the face's side of it: at the middles of `stations` equal parts of each rim
    /// edge's interval, `widths` times the edge's band in from the edge
    /// ([`solidcore::query::api_queries::points_beside_edge`]). The band is the edge's own
    /// tolerance, or `tolerance` where that is larger; it is given with each point. A point can
    /// lie past another edge of the face, near a sharp corner or where the face is narrow:
    /// [`Body::point_on_face`] tells.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or a tolerance that is not finite and
    /// positive; as [`Body::rim_edges`]; the kernel's error for an edge with no usable tangent or
    /// binormal, a stop among them.
    pub fn points_beside_rim(
        &self,
        order: &Order,
        face: usize,
        stations: u32,
        widths: f64,
        tolerance: f64,
    ) -> Result<Vec<([f64; 3], f64)>> {
        if !(tolerance.is_finite() && tolerance > 0.0) {
            return Err(Error::Argument);
        }
        let f = order::face(order, face)?;
        with_body("points_beside_rim", self, |k, b| {
            let rims = match rim_edges(b, &[f])? {
                Ok(rims) => rims,
                Err(e) => return Ok(Err(e)),
            };
            let mut out = Vec::new();
            for e in rims {
                k.check_cancelled("points_beside_rim")?;
                let band = b.edge(e)?.tolerance.max(tolerance);
                let points = q::points_beside_edge(k, b, e, f, stations, widths, band)?;
                out.extend(points.into_iter().map(|p| (array(p), band)));
            }
            Ok(Ok(out))
        })?
    }

    /// Read a single record face's surface and trims under one lock of the B-rep. The callback
    /// must make its queries through the supplied face and must not reenter the kernel. Missing
    /// UV trims needed for the measure are made on the B-rep under the same lock.
    ///
    /// # Errors
    /// An invalid face index, inability to prepare the face, or the kernel's failure.
    pub fn with_trimmed_face<R>(
        &self,
        order: &Order,
        face: usize,
        measure: impl FnOnce(&mut TrimmedFace<'_>) -> R,
    ) -> Result<Option<R>> {
        let f = order::face(order, face)?;
        with_body("trimmed_face", self, |k, b| {
            let Ok(outward) = outer_faceuse(b, f)? else {
                return Ok(None);
            };
            let mut face = TrimmedFace(face_p4::TrimmedFace::new(k, b, f, outward)?);
            let measured = measure(&mut face);
            k.check_cancelled("trimmed_face")?;
            Ok(Some(measured))
        })
    }

    /// The length of record edge `edge` (`SmApiEdgeComputeLength`) at `relative_accuracy`, as
    /// the kernel's contract takes it (ops passes it on as given).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges; [`Error::Status`]
    /// `SM_ERR_INVALID_INPUT` for a length that is not finite; the kernel's error (an edge
    /// without a curve, an accuracy it refuses).
    pub fn edge_length(&self, order: &Order, edge: usize, relative_accuracy: f64) -> Result<f64> {
        let e = order::edge(order, edge)?;
        let l = read_body("edge_length", self, |k, b| {
            Ok(edge_length(k, b, e, relative_accuracy).map_err(status))
        })??;
        if !l.is_finite() {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok(l)
    }

    /// The point of record edge `edge`'s curve at the middle of the edge's parameter interval
    /// (the parameter ops chooses; the point is the kernel's evaluation of the curve there).
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the edges; [`Error::Status`]
    /// `SM_ERR_INVALID_INPUT` for a point that is not finite; the kernel's error (an edge
    /// without a curve, an evaluation it refuses).
    pub fn edge_middle(&self, order: &Order, edge: usize) -> Result<[f64; 3]> {
        let e = order::edge(order, edge)?;
        let p = read_body("edge_middle", self, |k, b| {
            let interval = edge::interval(b, e)?;
            let curve = edge::curve(b, e)?
                .ok_or_else(|| solidcore::SolidError::null_pointer("ops::edge_middle"))?;
            curve
                .evaluate_point(k, middle(interval.min(), interval.max()))
                .map(array)
        })?;
        if !p.iter().all(|x| x.is_finite()) {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok(p)
    }

    /// How far the middle of record edge `edge` ([`Body::edge_middle`]) lies from `other`: the
    /// least distance from that point to `other`'s record faces as they are trimmed
    /// ([`Body::face_distances_within`]). `None` where no face of `other` comes within `reach` of
    /// it. For a caller that tells edges apart by how near they lie to another body. Both bodies
    /// are only read.
    ///
    /// # Errors
    /// As [`Body::edge_middle`] on `self` and [`Body::face_distances_within`] on `other`.
    pub fn edge_middle_distance(
        &self,
        order: &Order,
        edge: usize,
        other: &Body,
        other_order: &Order,
        reach: f64,
    ) -> Result<Option<f64>> {
        let middle = self.edge_middle(order, edge)?;
        let nearest = other.least_face_distance(other_order, middle, reach)?;
        Ok(nearest.filter(|d| *d <= reach))
    }

    /// [`Body::edge_middle_distance`] with no reach: the distance from the middle of record edge
    /// `edge` to `other`'s nearest face, however far it lies: every face of `other` is solved on
    /// ([`Body::face_distances`], one kernel call per face). `None` only where the kernel answers
    /// no face. Both bodies are only read.
    ///
    /// # Errors
    /// As [`Body::edge_middle`] on `self` and [`Body::face_distances`] on `other`.
    pub fn edge_middle_nearest_distance(
        &self,
        order: &Order,
        edge: usize,
        other: &Body,
        other_order: &Order,
    ) -> Result<Option<f64>> {
        let middle = self.edge_middle(order, edge)?;
        let mut least: Option<f64> = None;
        for face in 0..other_order.faces.len() {
            let row = other.face_distances(other_order, face, &[middle])?;
            let here = row.first().copied().flatten();
            least = least.into_iter().chain(here).min_by(f64::total_cmp);
        }
        Ok(least)
    }

    /// The least distance from `point` to the record faces the kernel answers within `reach`
    /// ([`Body::face_distances_within`]): a face whose box comes within `reach` may answer from
    /// past it.
    fn least_face_distance(
        &self,
        order: &Order,
        point: [f64; 3],
        reach: f64,
    ) -> Result<Option<f64>> {
        let rows = self.face_distances_within(order, &[point], reach)?;
        let least = rows
            .iter()
            .filter_map(|row| row.first().copied().flatten())
            .min_by(f64::total_cmp);
        Ok(least)
    }

    /// `count` points of record edge `edge`'s curve inside the edge, never at its ends: the
    /// kernel's evaluation of the curve at the fractions k / (count + 1), k = 1 … count, of the
    /// edge's parameter interval. They are spaced evenly in parameter, not in length: on a
    /// line they are evenly spaced along it, on a rational arc or a spline they need not be. One
    /// point is [`Body::edge_middle`]'s. For a caller that checks what happened along an edge,
    /// not only at its middle: a blend that runs on past the end of its edge takes part of the
    /// next one. The body is only read, never copied for a rollback.
    ///
    /// # Errors
    /// [`Error::Argument`] for a `count` of 0 or past [`EDGE_POINTS_MAX`]; otherwise as
    /// [`Body::edge_middle`].
    pub fn edge_points(&self, order: &Order, edge: usize, count: usize) -> Result<Vec<[f64; 3]>> {
        let n = match u32::try_from(count) {
            Ok(n) if (1..=EDGE_POINTS_MAX).contains(&n) => n,
            _ => return Err(Error::Argument),
        };
        let e = order::edge(order, edge)?;
        let points = read_body("edge_points", self, |k, b| {
            let interval = edge::interval(b, e)?;
            let curve = edge::curve(b, e)?
                .ok_or_else(|| solidcore::SolidError::null_pointer("ops::edge_points"))?;
            let (lo, hi) = (interval.min(), interval.max());
            (1..=n)
                .map(|i| curve.evaluate_point(k, inside(lo, hi, i, n)).map(array))
                .collect::<solidcore::Result<Vec<_>>>()
        })?;
        if !points.iter().flatten().all(|x| x.is_finite()) {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok(points)
    }

    /// The points of record edge `edge`'s curve at the parameters `at` (one past an end of the
    /// edge's interval is taken at that end), at the edge's two ends, and at the middle, in
    /// parameter, between each two neighbours of all these, in order along the edge. For a caller
    /// that knows where something may change along an edge ([`Body::edge_meets_curve`]) and asks
    /// about each stretch between.
    ///
    /// # Errors
    /// [`Error::Argument`] for a parameter that is not finite; otherwise as [`Body::edge_middle`].
    pub fn edge_points_between(
        &self,
        order: &Order,
        edge: usize,
        at: &[f64],
    ) -> Result<Vec<[f64; 3]>> {
        if !at.iter().all(|t| t.is_finite()) {
            return Err(Error::Argument);
        }
        let e = order::edge(order, edge)?;
        let points = read_body("edge_points_between", self, |k, b| {
            let interval = edge::interval(b, e)?;
            let curve = curve_of(b, e, "ops::edge_points_between")?;
            let (lo, hi) = (interval.min(), interval.max());
            let mut at: Vec<f64> = at
                .iter()
                .map(|t| t.max(lo).min(hi))
                .chain([lo, hi])
                .collect();
            at.sort_by(f64::total_cmp);
            at.dedup();
            let between: Vec<f64> = at
                .iter()
                .zip(at.iter().skip(1))
                .map(|(a, b)| inside(*a, *b, 1, 1))
                .collect();
            at.extend(between);
            at.sort_by(f64::total_cmp);
            at.into_iter()
                .map(|t| curve.evaluate_point(k, t).map(array))
                .collect::<solidcore::Result<Vec<_>>>()
        })?;
        if !points.iter().flatten().all(|x| x.is_finite()) {
            return Err(Error::Status(crate::error::INVALID_INPUT));
        }
        Ok(points)
    }

    /// An interior point of record face `face` (`SmFace::CalculateAnInternalPoint`): on the
    /// face's surface and inside its trims. The line classifications run on the body in place
    /// so lazy UV trim curves and caches stay on it (rolled back on error, refusal, cancel or
    /// panic).
    ///
    /// # Errors
    /// [`Error::Argument`] for a `face` index past `order.faces`; [`Error::Status`]
    /// `SM_ERR_INVALID_INPUT` for a point that is not finite; the kernel's error (a face
    /// without a surface, a face where no isoparameter line meets the interior, a dangling
    /// face in `order`, unported steps, cancellation or fuel exhaustion).
    pub fn face_internal_point(&self, order: &Order, face: usize) -> Result<[f64; 3]> {
        let f = order::face(order, face)?;
        with_body("face_internal_point", self, |k, b| {
            let p = array(face_internal_point(k, b, f)?);
            if !p.iter().all(|x| x.is_finite()) {
                return Ok(Err(Error::Status(crate::error::INVALID_INPUT)));
            }
            Ok(Ok(p))
        })?
    }

    /// An interior point of every face in `order.faces`, in `order`'s face order
    /// ([`Body::face_internal_point`] for each, under one lock and one rollback snapshot of the
    /// body).
    ///
    /// # Errors
    /// [`Error::Status`] `SM_ERR_INVALID_INPUT` for a point that is not finite; the kernel's
    /// error for the first face that fails (the body is rolled back on error, refusal, cancel
    /// or panic).
    pub fn face_internal_points(&self, order: &Order) -> Result<Vec<[f64; 3]>> {
        with_body("face_internal_points", self, |k, b| {
            let mut out = Vec::new();
            for &f in &order.faces {
                k.check_cancelled("face_internal_points")?;
                let p = array(face_internal_point(k, b, f)?);
                if !p.iter().all(|x| x.is_finite()) {
                    return Ok(Err(Error::Status(crate::error::INVALID_INPUT)));
                }
                out.push(p);
            }
            Ok(Ok(out))
        })?
    }

    /// [`Body::face_internal_point`] for each of `faces`, in their order, under one lock and one
    /// rollback snapshot of the body. A face the kernel finds no point in is `None`, and the
    /// others are still answered.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past `order.faces`; a cancel, or the work budget spent
    /// (the body is rolled back).
    pub fn internal_points_of_faces(
        &self,
        order: &Order,
        faces: &[usize],
    ) -> Result<Vec<Option<[f64; 3]>>> {
        let faces = faces
            .iter()
            .map(|&face| order::face(order, face))
            .collect::<Result<Vec<_>>>()?;
        with_body("internal_points_of_faces", self, |k, b| {
            let mut out = Vec::new();
            for &f in &faces {
                k.check_cancelled("internal_points_of_faces")?;
                match face_internal_point(k, b, f).map_err(status) {
                    Ok(p) => out.push(Some(array(p)).filter(|p| p.iter().all(|x| x.is_finite()))),
                    Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Ok(Err(e)),
                    Err(_) => out.push(None),
                }
            }
            Ok(Ok(out))
        })?
    }

    /// [`Body::face_internal_point`] of each of the record faces `faces`, in their order, under
    /// one lock and one rollback snapshot of the body. A face the kernel can give no point of is
    /// `None`, and the others are still answered.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces; a cancel, or the work budget spent (the
    /// body is rolled back).
    pub fn face_internal_points_of(
        &self,
        order: &Order,
        faces: &[usize],
    ) -> Result<Vec<Option<[f64; 3]>>> {
        let ids = faces
            .iter()
            .map(|&face| order::face(order, face))
            .collect::<Result<Vec<_>>>()?;
        with_body("face_internal_points_of", self, |k, b| {
            let mut out = Vec::new();
            for &f in &ids {
                k.check_cancelled("face_internal_points_of")?;
                out.push(match face_internal_point(k, b, f) {
                    Ok(p) => Some(array(p)).filter(|p| p.iter().all(|x| x.is_finite())),
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) => None,
                });
            }
            Ok(Ok(out))
        })?
    }

    /// Points strictly inside this solid's material, at most one under each face, from at most
    /// `max` faces spread over its face list (the kernel's
    /// [`solidcore::query::api_queries::material_points`]). They lie in the walls of a hollow
    /// body too, where points from its box fall in the hole.
    ///
    /// # Errors
    /// The kernel's error (a body without faces, cancellation, an unported step); the body is
    /// rolled back on error, refusal, cancel or panic.
    pub fn material_points(&self, max: usize) -> Result<Vec<[f64; 3]>> {
        with_body("material_points", self, |k, b| {
            let points = q::material_points(k, b, max)?;
            Ok(Ok(points.into_iter().map(array).collect()))
        })?
    }

    /// Points on every face, about `spacing` apart, each with the area of its face it stands
    /// for, the spacing coarsened so that about `max` at most stand for an area (the points of the
    /// trims, which stand for none, come on top; the kernel's
    /// [`solidcore::query::api_queries::area_samples`]): points of the faces' own surfaces
    /// inside their trims, no mesh. Faces are record indices through `order`. The points of
    /// `part` of the body, with where the next part starts.
    ///
    /// # Errors
    /// [`Error::Argument`] for a spacing that is not a length above zero, a `max` of zero or an
    /// `order` that does not list one of the body's faces; the kernel's error (a body without
    /// faces, cancellation, an unported step); the body is rolled back on error, refusal, cancel
    /// or panic.
    pub fn area_samples(
        &self,
        order: &Order,
        spacing: f64,
        max: usize,
        part: AreaPart,
    ) -> Result<AreaSamples> {
        if !(spacing.is_finite() && spacing > 0.0) || max == 0 {
            return Err(Error::Argument);
        }
        let index = |f: FaceId| {
            order
                .faces
                .iter()
                .position(|x| *x == f)
                .ok_or(Error::Argument)
        };
        let made = with_body("area_samples", self, |k, b| {
            Ok(Ok(q::area_samples(k, b, spacing, max, part)?))
        })??;
        let mut unsampled = made
            .unsampled
            .into_iter()
            .map(index)
            .collect::<Result<Vec<usize>>>()?;
        unsampled.sort_unstable();
        let mut points = Vec::new();
        let mut last: Option<(FaceId, usize)> = None;
        for (f, p, area) in made.points {
            // the points come face by face: each face is looked up once
            let face = match last {
                Some((g, i)) if g == f => i,
                _ => index(f)?,
            };
            last = Some((f, face));
            points.push(AreaSample {
                face,
                point: array(p),
                area,
            });
        }
        // face by face in record order, each face's points in the kernel's order
        points.sort_by_key(|p| p.face);
        Ok(AreaSamples {
            spacing: made.spacing,
            points,
            unsampled,
            next: made.next,
        })
    }
}

/// A point's distance to the nearest face, and whether it lies in the material where that face
/// tells it ([`Body::surface_distances`]).
pub type DistanceAndSide = (f64, Option<bool>);

/// A point of a face with the area of the face it stands for ([`Body::area_samples`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AreaSample {
    /// The record face.
    pub face: usize,
    /// The point, on the face's surface inside its trims.
    pub point: [f64; 3],
    /// The area of the face it stands for (mm²); 0 for a point of the face's trims.
    pub area: f64,
}

/// [`Body::area_samples`]' answer.
#[derive(Clone, Debug, PartialEq)]
pub struct AreaSamples {
    /// The spacing the points were placed at: the one asked for, or coarser.
    pub spacing: f64,
    /// The points, a part's face by face in record order.
    pub points: Vec<AreaSample>,
    /// The record faces that gave no point (the kernel could not open, cut or evaluate them).
    pub unsampled: Vec<usize>,
    /// Where the next part starts ([`AreaPart::from`]); `None` after the last one.
    pub next: Option<AreaPlace>,
}

/// A body's topology in an [`Order`]'s indices ([`Body::adjacency`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Adjacency {
    /// Per face, its edges loop by loop as the kernel lists them on the face's upward use, each
    /// once within a loop (an edge two of its loops share, as a seam, twice).
    pub face_edges: Vec<Vec<usize>>,
    /// Per edge, the distinct faces its uses lie on, in the kernel's order of its uses.
    pub edge_faces: Vec<Vec<usize>>,
    /// Per edge, its start and end vertices; `None` for an edge without both.
    pub edge_vertices: Vec<Option<[usize; 2]>>,
    /// Per vertex, its point.
    pub vertex_points: Vec<[f64; 3]>,
}

/// The parameter `t` of the way along `[lo, hi]`, as `lo + t (hi - lo)`: a sample position the
/// application chose ([`Body::edge_samples`]).
#[allow(
    clippy::float_arithmetic,
    reason = "a sample parameter the caller chooses, not a geometric quantity (docs/layers.md)"
)]
fn along(lo: f64, hi: f64, t: f64) -> f64 {
    lo + t * (hi - lo)
}

/// The most points [`Body::edge_points`] gives along one edge.
pub const EDGE_POINTS_MAX: u32 = 64;

/// The parameter `i / (n + 1)` of the way along `[lo, hi]`: the `i`-th of `n` sample positions
/// ops chooses inside the interval, as [`middle`] is the one position for `n` = 1.
#[allow(
    clippy::float_arithmetic,
    reason = "a sample parameter ops chooses, not a geometric quantity (docs/layers.md)"
)]
fn inside(lo: f64, hi: f64, i: u32, n: u32) -> f64 {
    lo + (hi - lo) * (f64::from(i) / (f64::from(n) + 1.0))
}

/// The use of face `f` that faces out of its material, chosen by the materiality of the
/// regions on its two sides (`face_side_regions`, `region_material`), never by how its
/// surface is parameterised (a face use points into its shell's region):
/// - material on one side only: the use on the other side (a side with no region is void);
/// - material on neither side (a sheet): the upward use, its surface normal's side;
/// - material on both sides (a partition, a fin): refused, [`Error::Unsupported`];
/// - a face without its two uses: [`Error::Argument`].
///
/// # Errors
/// The kernel's `UnsureRegion` for a side it is unsure is material; `NotFound` for a dangling
/// id.
/// The rim of the faces `set` ([`Body::outline_cuts`]): each of their edges that lies once on the
/// set's outward uses ([`outer_faceuse`]), so with a face of the set on one side only, in the
/// faces' edge order. A seam lies twice on its face's use and an edge between two faces of the
/// set once on each, so neither is a rim; whether the faces meet smoothly there does not matter.
///
/// # Errors
/// [`Error::Argument`] or [`Error::Unsupported`] (inner) for a face with no side that faces out;
/// the kernel's errors (outer).
fn rim_edges(b: &Brep, set: &[FaceId]) -> solidcore::Result<Result<Vec<EdgeId>>> {
    let mut outward = Vec::with_capacity(set.len());
    for &f in set {
        match outer_faceuse(b, f)? {
            Ok(fu) => outward.push(fu),
            Err(e) => return Ok(Err(e)),
        }
    }
    let (mut seen, mut rims) = (Vec::new(), Vec::new());
    for &f in set {
        for e in face::edges(b, f, None, false, None)? {
            if seen.contains(&e) {
                continue;
            }
            seen.push(e);
            let mut on_set = 0;
            for u in edge::edgeuses(b, e, None, None)? {
                if eu1::faceuse(b, u)?.is_some_and(|fu| outward.contains(&fu)) {
                    on_set += 1;
                }
            }
            if on_set == 1 {
                rims.push(e);
            }
        }
    }
    Ok(Ok(rims))
}

fn plane_normal(
    k: &Kernel,
    mut brep: LazyBrep<'_>,
    f: FaceId,
) -> solidcore::Result<Result<Option<Normal>>> {
    let b = brep.get();
    let surface = face::surface(b, f)?
        .ok_or_else(|| solidcore::SolidError::null_pointer("ops::face_plane_normal"))?;
    // `is_planar` boxes the control points along a few of the surface's own directions: a flat
    // closed ring askew to the axes fits no thin box, though its net lies on one plane (#43497).
    if !surface.is_planar(k, face::tolerance(b, f)?)?.is_planar
        && !match surface.kind() {
            SurfaceKind::BSpline(net) => plane_of_net(net)?.is_some(),
            _ => false,
        }
    {
        return Ok(Ok(None));
    }
    let Some(&e) = face::edges(b, f, None, false, None)?.first() else {
        return Ok(Err(Error::Unsupported("a planar face with no edge")));
    };
    let fu = match outer_faceuse(b, f)? {
        Ok(fu) => fu,
        Err(e) => return Ok(Err(e)),
    };
    let n = q::face_normal_at_edge_in(k, &mut brep, e, f, fu)?.normal;
    Ok(Ok(Some(Normal {
        value: array(n.value),
        bound: n.bound,
    })))
}

pub(crate) fn outer_faceuse(b: &Brep, f: FaceId) -> solidcore::Result<Result<FaceuseId>> {
    let (Some(x), Some(y)) = face_p2::faceuses(b, f)? else {
        return Ok(Err(Error::Argument));
    };
    let material = |r: Option<RegionId>| match r {
        Some(r) => region_material(b, r),
        None => Ok(false),
    };
    let [rx, ry] = face_side_regions(b, f)?;
    Ok(match (material(rx)?, material(ry)?) {
        (true, false) => Ok(y),
        // x on the void side of a material y; for a sheet, x is the upward use (its surface
        // normal's side)
        (false, _) => Ok(x),
        (true, true) => Err(Error::Unsupported(
            "a face with material on both sides has no side that faces out",
        )),
    })
}

/// The tolerance a point lies on face `f` within: the intersection tolerance of the body's
/// zone tolerance `tol` and the face's own (`SmTol::GetXSectTol3d`), the band in which
/// `BrepQuery::point_3d_classify` solves a point onto a face. `tol` itself for a face
/// tolerance that would make it smaller or not finite.
fn face_point_tol(k: &Kernel, b: &Brep, f: FaceId, tol: f64) -> Result<f64> {
    let face_tol = zone_tol3d(k, b.face(f).map_err(status)?.tolerance);
    let within = xsect_tol_3d_from_zones(k, tol, face_tol);
    Ok(if within.is_finite() && within >= tol {
        within
    } else {
        tol
    })
}

/// Membership precedes material-side selection: an unrelated partition has no normal
/// to request and must not refuse a query on another face. Membership is tested at
/// [`face_point_tol`], so a point classification puts on `f` is found on `f`.
pub(crate) fn face_normal_in_body(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    p: Point3,
    tol: f64,
) -> Result<Option<Normal>> {
    Ok(face_uv_normal_in_body(k, b, f, p, tol)?.map(|(_, normal)| normal))
}

/// [`face_normal_in_body`] with the point's surface parameters.
fn face_uv_normal_in_body(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    p: Point3,
    tol: f64,
) -> Result<Option<(solidcore::Point2, Normal)>> {
    let within = face_point_tol(k, b, f, tol)?;
    let Some(uv) = q::face_parameters_at_point(k, b, f, p, within).map_err(status)? else {
        return Ok(None);
    };
    let fu = outer_faceuse(b, f).map_err(status)??;
    let n = q::face_normal_at_uv(k, b, f, uv, fu).map_err(status)?;
    let normal = Normal {
        value: array(n.value),
        bound: n.bound,
    };
    Ok(Some((uv, normal)))
}

/// First exact containing face, after rejecting points outside the faces' kernel boxes
/// (which already include each face's own tolerance band, so padding them by `tol`
/// covers [`face_point_tol`]). A containing face without an outward normal (a
/// material/material partition, a singular normal) does not end the search: its error
/// is returned only when no later face resolves the point.
fn find_point_normal(
    k: &Kernel,
    b: &mut Brep,
    candidates: &q::FacePointCandidates,
    p: Point3,
    tol: f64,
    selected: Option<usize>,
) -> Result<Option<(usize, Normal)>> {
    let mut deferred = Deferred::start();
    for (index, f) in candidates.at_point(p, tol, selected).map_err(status)? {
        match face_normal_in_body(k, b, f, p, tol) {
            Ok(Some(normal)) => return Ok(Some(deferred.resolved((index, normal)))),
            Ok(None) => {}
            Err(e) => deferred.keep(e),
        }
    }
    deferred.finish()
}

/// The first refusal of a search that goes on to try other faces, with what the call had
/// noted for it ([`note`]): a refusal returned has its own note put back ([`note_back`]),
/// a search that resolves or finds nothing the note from before it.
struct Deferred {
    before: Note,
    kept: Option<(Error, Note)>,
}

impl Deferred {
    /// A search starting now, nothing refused yet.
    fn start() -> Self {
        Self {
            before: note(),
            kept: None,
        }
    }

    /// Keeps `e` unless an earlier refusal is kept already.
    fn keep(&mut self, e: Error) {
        if self.kept.is_none() {
            self.kept = Some((e, note()));
        }
    }

    /// The search resolved with `found`: what it refused on the way is forgotten.
    fn resolved<T>(self, found: T) -> T {
        note_back(self.before);
        found
    }

    /// The search ended unresolved: the kept refusal, or `Ok(None)` when nothing refused.
    fn finish<T>(self) -> Result<Option<T>> {
        if let Some((e, n)) = self.kept {
            note_back(n);
            Err(e)
        } else {
            note_back(self.before);
            Ok(None)
        }
    }
}

/// The boundary entity already located by `BrepQuery::point_3d_classify`.
#[derive(Clone, Copy, Debug)]
enum BoundaryHit {
    Face { face: FaceId, uv: solidcore::Point2 },
    Edge { edge: EdgeId, parameter: f64 },
    Vertex(VertexId),
    None,
}

/// Whole-body classification keeping the boundary entity for `OnBoundary` hits.
#[derive(Clone, Copy, Debug)]
enum LocatedPoint {
    Inside,
    Outside,
    OnBoundary(BoundaryHit),
}

fn boundary_hit(pc: &PointClassification<EntityRef>) -> BoundaryHit {
    match (pc.point_class(), pc.object()) {
        (PointClassType::Face, Some(EntityRef::Face(face))) => BoundaryHit::Face {
            face,
            uv: pc.uv_param(),
        },
        (PointClassType::Edge, Some(EntityRef::Edge(edge))) => BoundaryHit::Edge {
            edge,
            parameter: pc.t_param(),
        },
        (PointClassType::Vertex, Some(EntityRef::Vertex(vertex))) => BoundaryHit::Vertex(vertex),
        _ => BoundaryHit::None,
    }
}

/// Outward normal from the boundary entity `BrepQuery::point_3d_classify` already
/// located, used when [`find_point_normal`] misses an `OnBoundary` point (for example a
/// per-axis vertex box hit farther than [`face_point_tol`] from every face). Respects
/// record order and `selected`. Each record face that is or bounds the entity is tried in
/// turn: one without an outward normal there (a material/material partition, a singular
/// normal) refuses only when no other such face resolves the point.
fn normal_from_boundary_hit(
    k: &Kernel,
    b: &mut Brep,
    order: &Order,
    hit: BoundaryHit,
    p: Point3,
    tol: f64,
    selected: Option<usize>,
) -> Result<Option<(usize, Normal)>> {
    let incident = match hit {
        BoundaryHit::Face { face, .. } => vec![face],
        BoundaryHit::Edge { edge, .. } => edge::faces(b, edge, None).map_err(status)?,
        BoundaryHit::Vertex(vertex) => vertex::faces(b, vertex).map_err(status)?,
        BoundaryHit::None => return Ok(None),
    };
    let mut deferred = Deferred::start();
    for (index, &f) in order.faces.iter().enumerate() {
        if selected.is_some_and(|sel| sel != index) || !incident.contains(&f) {
            continue;
        }
        match normal_at_hit(k, b, hit, f, p, tol) {
            Ok(Some(normal)) => return Ok(Some(deferred.resolved((index, normal)))),
            Ok(None) => {}
            Err(e) => deferred.keep(e),
        }
    }
    deferred.finish()
}

/// Face `f`'s outward normal at the entity `hit` located (`f` itself, or an edge or a
/// vertex of `f`): at the classification's surface parameter clamped to the surface's
/// domain, at the edge parameter, or at the vertex. Where the entity gives no normal (an
/// unset parameter, an edge without a use on `f`, a degenerate edge without a curve), `f`'s
/// own membership at [`face_point_tol`] decides, and the entity's refusal stands when that
/// finds no normal either.
fn normal_at_hit(
    k: &Kernel,
    b: &mut Brep,
    hit: BoundaryHit,
    f: FaceId,
    p: Point3,
    tol: f64,
) -> Result<Option<Normal>> {
    let fu = outer_faceuse(b, f).map_err(status)??;
    let at_entity = match hit {
        BoundaryHit::Face { uv, .. } if uv.is_initialized() => {
            q::face_normal_at_clamped_uv(k, b, f, uv, fu)
        }
        BoundaryHit::Edge { edge, parameter } if parameter.is_finite() => {
            match edge::edgeuse_of_face(b, edge, Some(f)).map_err(status)? {
                Some(eu) => {
                    q::edgeuse_face_frame(k, b, eu, parameter, fu).map(|frame| frame.normal)
                }
                None => return face_normal_in_body(k, b, f, p, tol),
            }
        }
        BoundaryHit::Vertex(vertex) => q::face_normal_at_vertex(k, b, vertex, f, fu),
        _ => return face_normal_in_body(k, b, f, p, tol),
    };
    match at_entity {
        Ok(n) => Ok(Some(Normal {
            value: array(n.value),
            bound: n.bound,
        })),
        Err(e) => match face_normal_in_body(k, b, f, p, tol) {
            Ok(Some(normal)) => Ok(Some(normal)),
            _ => Err(status(e)),
        },
    }
}

/// What resolving boundary points' faces and normals reads: the record order, its cached
/// face boxes and the body's zone tolerance.
struct PointFaces<'a> {
    order: &'a Order,
    candidates: &'a q::FacePointCandidates,
    tol: f64,
}

/// The face and outward normal at boundary point `p`: [`find_point_normal`], then
/// [`normal_from_boundary_hit`] on the entity classification located (`hit`). A refusal
/// of either stands only when neither resolves the point; `None` when neither finds a
/// face (the `selected` one, when given).
fn resolve_point_normal(
    k: &Kernel,
    b: &mut Brep,
    faces: &PointFaces<'_>,
    p: Point3,
    hit: BoundaryHit,
    selected: Option<usize>,
) -> Result<Option<(usize, Normal)>> {
    let mut deferred = Deferred::start();
    match find_point_normal(k, b, faces.candidates, p, faces.tol, selected) {
        Ok(Some(found)) => return Ok(Some(deferred.resolved(found))),
        Ok(None) => {}
        Err(e) => deferred.keep(e),
    }
    match normal_from_boundary_hit(k, b, faces.order, hit, p, faces.tol, selected) {
        Ok(Some(found)) => Ok(Some(deferred.resolved(found))),
        Ok(None) => deferred.finish(),
        Err(e) => {
            deferred.keep(e);
            deferred.finish()
        }
    }
}

/// The whole classification workflow, on the one body already protected by `with_body`.
fn classify_with_normals(
    k: &Kernel,
    b: &mut Brep,
    order: &Order,
    points: &[[f64; 3]],
    face: Option<PointNormalFace>,
) -> Result<Vec<ClassifiedPoint>> {
    let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let query = BrepQuery::of_brep(b);
    let mut locations = Vec::with_capacity(points.len());
    for &p in points {
        let pc = query
            .point_3d_classify(k, b, point(p)?, tol, true)
            .map_err(status)?;
        let location = match point_class(located(b, &pc))? {
            PointClass::Inside => LocatedPoint::Inside,
            PointClass::Outside => LocatedPoint::Outside,
            PointClass::OnBoundary => LocatedPoint::OnBoundary(boundary_hit(&pc)),
        };
        locations.push(location);
    }
    let needs_faces = matches!(face, Some(PointNormalFace::Point(_)))
        || locations
            .iter()
            .any(|loc| matches!(loc, LocatedPoint::OnBoundary(_)));
    let candidates = if needs_faces {
        let selected = match face {
            Some(PointNormalFace::Index(i)) => Some(i),
            _ => None,
        };
        q::FacePointCandidates::new(k, b, &order.faces, selected).map_err(status)?
    } else {
        q::FacePointCandidates::default()
    };
    let faces = PointFaces {
        order,
        candidates: &candidates,
        tol,
    };
    let selected = match face {
        Some(PointNormalFace::Index(i)) => Some(i),
        Some(PointNormalFace::Point(p)) => {
            let p = point(p)?;
            let pc = query
                .point_3d_classify(k, b, p, tol, true)
                .map_err(status)?;
            let (index, _) = resolve_point_normal(k, b, &faces, p, boundary_hit(&pc), None)?
                .ok_or(Error::Argument)?;
            Some(index)
        }
        None => None,
    };
    points
        .iter()
        .zip(locations)
        .map(|(&p, location)| match location {
            LocatedPoint::Inside => Ok(ClassifiedPoint::Inside),
            LocatedPoint::Outside => Ok(ClassifiedPoint::Outside),
            LocatedPoint::OnBoundary(hit) => {
                let (face, normal) = resolve_point_normal(k, b, &faces, point(p)?, hit, selected)?
                    .ok_or(Error::Argument)?;
                Ok(ClassifiedPoint::On { face, normal })
            }
        })
        .collect()
}

/// Outward faceuse of `f` when `f` separates a material region from void; `Ok(None)` for a
/// sheet face (void on both sides) or an internal partition (material on both sides).
fn solid_outer_faceuse(b: &Brep, f: FaceId) -> solidcore::Result<Option<FaceuseId>> {
    let (Some(x), Some(y)) = face_p2::faceuses(b, f)? else {
        return Ok(None);
    };
    let material = |r: Option<RegionId>| match r {
        Some(r) => region_material(b, r),
        None => Ok(false),
    };
    let [rx, ry] = face_side_regions(b, f)?;
    Ok(match (material(rx)?, material(ry)?) {
        (true, false) => Some(y),
        (false, true) => Some(x),
        (false, false) | (true, true) => None,
    })
}

/// Outward unit normal of solid boundary face `f` at `p` within `face_point_tol(k, b, f, tol)`,
/// together with that membership band. Returns `Ok(None)` when `p` is off `f` or `f` does not
/// separate material from void.
fn solid_face_normal_in_body(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    p: Point3,
    tol: f64,
) -> Result<Option<(Normal, f64)>> {
    let within = face_point_tol(k, b, f, tol)?;
    let Some(uv) = q::face_parameters_at_point(k, b, f, p, within).map_err(status)? else {
        return Ok(None);
    };
    let Some(fu) = solid_outer_faceuse(b, f).map_err(status)? else {
        return Ok(None);
    };
    let n = q::face_normal_at_uv(k, b, f, uv, fu).map_err(status)?;
    Ok(Some((
        Normal {
            value: array(n.value),
            bound: n.bound,
        },
        within,
    )))
}

/// Exact material-entry sides across the plane through `p` with unit normal `n`, in one
/// `with_body` rollback scope.
fn material_sides_in_body(
    k: &Kernel,
    b: &mut Brep,
    order: &Order,
    p: Point3,
    n: Vec3,
) -> Result<MaterialSides> {
    let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let query = BrepQuery::of_brep(b);
    let pc = query
        .point_3d_classify(k, b, p, tol, true)
        .map_err(status)?;
    match point_class(located(b, &pc))? {
        PointClass::Inside => Ok(MaterialSides {
            negative: true,
            positive: true,
        }),
        PointClass::Outside => Ok(MaterialSides::default()),
        PointClass::OnBoundary => {
            let hit = boundary_hit(&pc);
            let candidates =
                q::FacePointCandidates::new(k, b, &order.faces, None).map_err(status)?;
            let n_arr = array(n);
            let mut any_pos = false;
            let mut any_neg = false;
            let mut found_normal = false;
            let mut band = tol_mul(tol, 2.0);
            let mut visited = Vec::new();
            let mut record = |normal: Normal, within: f64| {
                found_normal = true;
                if within.is_finite() && within > band {
                    band = within;
                }
                let along = crate::affine::distance_along([0.0; 3], n_arr, normal.value);
                if along > SQUARE_NORMAL_TOL {
                    any_pos = true;
                } else if along.is_sign_negative() && along.abs() > SQUARE_NORMAL_TOL {
                    any_neg = true;
                }
            };
            for (_, f) in candidates.at_point(p, tol, None).map_err(status)? {
                if let Ok(Some((normal, within))) = solid_face_normal_in_body(k, b, f, p, tol) {
                    visited.push(f);
                    record(normal, within);
                }
            }
            // Also consult incident faces of the boundary entity located by classification
            // (for example a per-axis vertex box hit slightly outside `face_point_tol`).
            let incident = match hit {
                BoundaryHit::Face { face, .. } => vec![face],
                BoundaryHit::Edge { edge, .. } => edge::faces(b, edge, None).map_err(status)?,
                BoundaryHit::Vertex(vertex) => vertex::faces(b, vertex).map_err(status)?,
                BoundaryHit::None => Vec::new(),
            };
            for f in incident {
                if visited.contains(&f) {
                    continue;
                }
                if solid_outer_faceuse(b, f).map_err(status)?.is_none() {
                    continue;
                }
                let within = face_point_tol(k, b, f, tol).unwrap_or(tol);
                if let Ok(Some(normal)) = normal_at_hit(k, b, hit, f, p, tol) {
                    record(normal, within);
                }
            }
            if found_normal {
                match (any_pos, any_neg) {
                    // Outward normals point along +n: material lies in -n (negative).
                    (true, false) => {
                        return Ok(MaterialSides {
                            negative: true,
                            positive: false,
                        });
                    }
                    // Outward normals point along -n: material lies in +n (positive).
                    (false, true) => {
                        return Ok(MaterialSides {
                            negative: false,
                            positive: true,
                        });
                    }
                    _ => {}
                }
            }
            // Ambiguous boundary (grazing side wall, sharp ridge/groove, or no solid face
            // normal): probe strictly outside the boundary tolerance band without scaling by
            // body size so thin walls on large parts are not overshot.
            let mut classify_step = |step: f64| -> Option<PointClass> {
                let q = solidcore::query::point_along_line(p, n, step);
                let pc = query.point_3d_classify(k, b, q, tol, true).ok()?;
                point_class(located(b, &pc)).ok()
            };
            let neg_class = classify_step(tol_mul(band, -8.0));
            let pos_class = classify_step(tol_mul(band, 8.0));
            let accepts_boundary = found_normal && !any_pos && !any_neg;
            let enters = |class: Option<PointClass>| match class {
                Some(PointClass::Inside) => true,
                Some(PointClass::OnBoundary) => accepts_boundary,
                _ => false,
            };
            Ok(MaterialSides {
                negative: enters(neg_class),
                positive: enters(pos_class),
            })
        }
    }
}

/// The face across rim edge `e` from the faces `set` ([`Body::outline_cuts`]): the one face of
/// the edge's uses that is not in the set.
///
/// # Errors
/// [`Error::Unsupported`] (inner) for an edge with no face across it (a sheet's free edge) or
/// more than one (an edge of three faces or more); the kernel's errors (outer).
fn across(
    b: &Brep,
    e: EdgeId,
    set: &[FaceId],
    allow_free_edges: bool,
) -> solidcore::Result<Result<Option<FaceId>>> {
    let mut faces = Vec::new();
    for u in edge::edgeuses(b, e, None, None)? {
        let face = match eu1::faceuse(b, u)? {
            Some(fu) => b.faceuse(fu)?.face,
            None => None,
        };
        if let Some(f) = face.filter(|f| !set.contains(f) && !faces.contains(f)) {
            faces.push(f);
        }
    }
    Ok(match faces.as_slice() {
        [f] => Ok(Some(*f)),
        [] if allow_free_edges => Ok(None),
        _ => Err(Error::Unsupported(
            "a rim edge without exactly one face across it",
        )),
    })
}

/// The direction a set of faces runs straight along, as [`straight_direction`] finds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Straight {
    /// Every face runs straight along the unit `direction` within the zone tolerance
    /// ([`Body::face_straying`]). `direction` is in a canonical sense (its largest component
    /// positive); `by` says which faces gave it (indices into the faces passed).
    Along {
        /// The unit direction, in its canonical sense.
        direction: [f64; 3],
        /// Which faces gave it.
        by: StraightBy,
    },
    /// The faces give no direction: no two planes among them are proved apart (two that could
    /// be parallel within the zone tolerance are not), and none is a cylinder.
    Undetermined,
    /// Face `face` (an index into the faces passed) strays across the first direction tried by
    /// more than the zone tolerance, and no other candidate proves every face straight: no
    /// direction is one [`Body::face_straying`] accepts for every plane and cylinder among the
    /// faces ([`solidcore::prism::measure::straight_candidates`] proved it). A face with no band
    /// (a ruled spline net) that strays while some candidate is inside every band proves nothing,
    /// and gives [`Straight::Undecided`] instead.
    NotStraight {
        /// The face, as an index into the faces passed.
        face: usize,
    },
    /// No bound is proved for face `face` (an index into the faces passed) along the first
    /// direction tried (a surface kind [`Body::face_straying`] does not cover), and no other
    /// candidate proves every face straight.
    Unproved {
        /// The face, as an index into the faces passed.
        face: usize,
    },
    /// No candidate proves every face straight, and the search for a direction inside every
    /// plane's and cylinder's band was not decided (past its budget of constraints, or a band
    /// that may lie out of its reach): there may be a direction that does. Not a refusal of the
    /// faces; the caller reports it as its own.
    Undecided,
}

/// The direction a set of `faces` (record faces, each with its body and order: the faces may be
/// of several bodies) runs straight along, proved.
///
/// The candidates are the kernel's ([`solidcore::prism::measure::straight_candidates`]): first the
/// cross product of the two plane normals furthest from parallel, when they are proved apart (a
/// plane pair wins); when that one is outside a plane's or cylinder's band (how far a direction
/// may lean for the face to stay within the zone), a direction inside every band; then each
/// cylinder axis. The order of the faces and the senses of their normals change neither the
/// candidates nor their order; the faces named are positions in `faces`, and of faces with one
/// plane normal or axis in either sense the first passed is named. Each candidate is tried in
/// turn: the first along which every face strays by no more than the zone tolerance
/// ([`crate::sweep::zone_tolerance`]) is the answer. Faces of other kinds give no candidate and
/// no band but are proved along one when [`Body::face_straying`] covers them (a ruled spline net);
/// an extruded surface gives none, so faces of extrusions and parallel planes alone are
/// [`Straight::Undetermined`]. When no candidate proves every face and the kernel's search for a
/// direction inside every band was not decided, the answer is [`Straight::Undecided`], never
/// [`Straight::NotStraight`]; so is it when the first face to stray has no band and a candidate
/// is inside every band, since the bands then prove no refusal.
///
/// Only when that gives no direction are the B-spline faces that are flat read by their planes too,
/// and the search made once more: a direction it finds is the answer, and what it does not find
/// changes nothing (a net's plane proves no refusal, its rows may still prove it straight).
///
/// # Errors
/// [`Error::Argument`] for an index past a body's faces; the errors of the session and the zone
/// tolerance.
pub fn straight_direction(faces: &[(&Body, &Order, usize)]) -> Result<Straight> {
    let zone = crate::sweep::zone_tolerance()?;
    let runs = |nets: bool| {
        faces
            .iter()
            .map(|&(body, order, face)| body.face_run_with(order, face, zone, nets))
            .collect::<Result<Vec<_>>>()
    };
    let labelled = runs(false)?;
    let first = straight_among(faces, &labelled, zone)?;
    if matches!(first, Straight::Along { .. }) || !labelled.contains(&FaceRun::Other) {
        return Ok(first);
    }
    match straight_among(faces, &runs(true)?, zone)? {
        along @ Straight::Along { .. } => Ok(along),
        _ => Ok(first),
    }
}

/// [`straight_direction`] by the candidates `runs` (one for each of `faces`) give, each tried on
/// every face.
fn straight_among(
    faces: &[(&Body, &Order, usize)],
    runs: &[FaceRun],
    zone: f64,
) -> Result<Straight> {
    let mut first = None;
    let candidates = solidcore::prism::measure::straight_candidates(runs);
    for &(d, by) in &candidates.directions {
        let d = array(d);
        let mut failed = None;
        for (i, &(body, order, face)) in faces.iter().enumerate() {
            match body.face_straying(order, face, d)? {
                None => failed = Some(Straight::Unproved { face: i }),
                Some(e) if e > zone => failed = Some(Straight::NotStraight { face: i }),
                Some(_) => {}
            }
            if failed.is_some() {
                break;
            }
        }
        match failed {
            None => return Ok(Straight::Along { direction: d, by }),
            Some(f) => {
                first.get_or_insert(f);
            }
        }
    }
    if !candidates.complete {
        return Ok(Straight::Undecided);
    }
    // a face with no band proves no refusal while a candidate is inside every band (CodeRabbit
    // on #22066)
    if let Some(Straight::NotStraight { face }) = first {
        let unbanded = matches!(runs.get(face), Some(FaceRun::Other));
        if unbanded
            && candidates
                .directions
                .iter()
                .any(|&(d, _)| solidcore::prism::measure::inside(d, runs))
        {
            return Ok(Straight::Undecided);
        }
    }
    Ok(first.unwrap_or(Straight::Undetermined))
}

/// `direction` made unit at any finite length, `None` for a coordinate that is not finite or a
/// direction of no length (`solidcore::query::line_unit_direction`).
#[must_use]
pub fn unit_direction(direction: [f64; 3]) -> Option<[f64; 3]> {
    let direction = point(direction).ok()?;
    solidcore::query::line_unit_direction(direction).map(array)
}

/// Of a line's two nearest meetings with something, `ahead` along its unit direction and `behind`
/// it (each a distance, not negative), the nearer as a signed distance along the direction
/// (behind negative); the one ahead on a tie (`solidcore::query::nearer_line_meeting`).
#[must_use]
pub fn nearer_line_meeting(ahead: Option<f64>, behind: Option<f64>) -> Option<f64> {
    solidcore::query::nearer_line_meeting(ahead, behind)
}

/// The point `parameter` along the line from `through` along its unit `direction`
/// (`solidcore::query::point_along_line`); `None` for a coordinate that is not finite.
#[must_use]
pub fn point_along_line(
    through: [f64; 3],
    direction: [f64; 3],
    parameter: f64,
) -> Option<[f64; 3]> {
    let (through, direction) = (point(through).ok()?, point(direction).ok()?);
    Some(array(solidcore::query::point_along_line(
        through, direction, parameter,
    )))
}

/// How far `q` lies from `point`, measured across a surface whose nearest point to `point` is
/// `foot` (`solidcore::query::distance_across_surface`); `None` for a coordinate that is not
/// finite.
#[must_use]
pub fn distance_across_surface(point_: [f64; 3], foot: [f64; 3], q: [f64; 3]) -> Option<f64> {
    let (p, f, q) = (point(point_).ok()?, point(foot).ok()?, point(q).ok()?);
    Some(solidcore::query::distance_across_surface(p, f, q))
}

/// Whether two record cylinders can touch: have parallel normals at a common point (the
/// kernel's [`solidcore::query::edge_turn::cylinders_touch`]). Where they cannot, no crease
/// between them turns over ([`Body::crease_turns`]). `None` where either surface is not a
/// cylinder, or its frame or radius is not usable.
#[must_use]
pub fn cylinders_touch(
    a: &solidcore_record::brep::Surface,
    b: &solidcore_record::brep::Surface,
) -> Option<bool> {
    use solidcore_record::brep::Surface;
    let cylinder = |s: &Surface| match s {
        Surface::Cylinder { frame, radius } => Some((
            Vec3::from_array(frame.origin),
            Vec3::from_array(frame.x_axis),
            Vec3::from_array(frame.y_axis),
            *radius,
        )),
        _ => None,
    };
    solidcore::query::edge_turn::cylinders_touch(cylinder(a)?, cylinder(b)?)
}

/// Each entry of `list` with its first place in it: the index a search of the list from the
/// start finds for it.
fn first_places<T: Copy + Eq + std::hash::Hash>(list: &[T]) -> std::collections::HashMap<T, usize> {
    let mut at = std::collections::HashMap::new();
    for (i, &x) in list.iter().enumerate() {
        at.entry(x).or_insert(i);
    }
    at
}

/// The unit normal of face `f` at `p` ([`Body::face_normal_at_point`]), `None` off the face and
/// where the face has none there (a pole, an apex, no side that faces out).
/// The queries [`Body::crossings_on_grid`] answers for [`cad_geom::sheet_crossing`].
struct GridRead<'a> {
    surf: crate::eval_surface::ExactSurface,
    a: FaceIn<'a>,
    b: FaceIn<'a>,
    b_edges: &'a [usize],
    clear: f64,
    tolerance: f64,
}

impl cad_geom::sheet_crossing::SheetQueries for GridRead<'_> {
    type Error = Error;

    fn point(&self, uv: [f64; 2]) -> Option<[f64; 3]> {
        self.surf.point(uv).map(|p| [p.x, p.y, p.z])
    }

    fn partials(&self, [u, v]: [f64; 2]) -> Option<([f64; 3], [f64; 3])> {
        self.surf
            .derivs(u, v)
            .map(|(_, du, dv)| ([du.x, du.y, du.z], [dv.x, dv.y, dv.z]))
    }

    fn inside(&mut self, p: [f64; 3]) -> Result<bool> {
        Ok(self
            .a
            .body
            .point_on_face(self.a.order, self.a.face, p, self.tolerance)?
            .is_some())
    }

    fn nearest(&mut self, p: [f64; 3]) -> Result<cad_geom::sheet_crossing::Nearest> {
        let b = self.b;
        let Some(near) = b.body.closest_to_point(b.order, &[b.face], &[], p)? else {
            return Ok(None);
        };
        let c = near.to;
        let clear = self.clear;
        if b.body
            .closest_to_point(b.order, &[], self.b_edges, c)?
            .is_none_or(|e| e.distance <= clear)
        {
            return Ok(None);
        }
        Ok(normal_or_none(b, c)?.map(|n| (c, n)))
    }
}

fn normal_or_none(f: FaceIn<'_>, p: [f64; 3]) -> Result<Option<[f64; 3]>> {
    match f.body.face_normal_at_point(f.order, f.face, p) {
        Ok(n) => Ok(n.map(|n| n.value)),
        Err(Error::Degenerate | Error::Unsupported(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{make_box, session};
    use solidcore::surface::surface::SurfaceKind;

    /// Forty 8 x 8 tiles on z = 0, 10 apart along x, answered as measuring every face answers:
    /// 0.5 above each tile's middle that tile is 0.5 away. In the middle of the 2 mm gap two tiles
    /// are 1 away and the first is taken. Far past the last tile's edge at x = 398, at x = 100398,
    /// that tile is 100000 away, unless the farthest reach stops short of it.
    #[test]
    fn the_nearest_faces_are_those_every_face_measured_gives() {
        use crate::sweep::{planar_faces, Curve};
        let tiles: Vec<Curve> = (0..40)
            .flat_map(|i| {
                let x = 10.0 * f64::from(i);
                let c = [
                    [x, 0.0, 0.0],
                    [x + 8.0, 0.0, 0.0],
                    [x + 8.0, 8.0, 0.0],
                    [x, 8.0, 0.0],
                ];
                (0..4).map(move |k| Curve::Line {
                    start: c[k],
                    end: c[(k + 1) % 4],
                })
            })
            .collect();
        let b = planar_faces(&tiles).unwrap();
        let (_, order) = b.to_record().unwrap();
        assert_eq!(order.faces.len(), 40);
        let every = |points: &[[f64; 3]]| -> Vec<Option<(f64, usize)>> {
            let rows = b.face_distances_within(&order, points, 1e6).unwrap();
            (0..points.len())
                .map(|j| {
                    let of = |(f, r): (usize, &Vec<Option<f64>>)| Some((r[j]?, f));
                    rows.iter()
                        .enumerate()
                        .filter_map(of)
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                })
                .collect()
        };
        let above: Vec<[f64; 3]> = (0..40)
            .map(|i| [10.0 * f64::from(i) + 4.0, 4.0, 0.5])
            .collect();
        let found = b.nearest_faces(&order, &above, None).unwrap();
        assert_eq!(found, every(&above));
        assert!(
            found
                .iter()
                .all(|f| f.is_some_and(|(d, _)| (d - 0.5).abs() < 1e-9)),
            "{found:?}"
        );
        let odd = [[9.0, 4.0, 0.0], [100_398.0, 4.0, 0.0], [4.0, 4.0, 30.0]];
        let found = b.nearest_faces(&order, &odd, None).unwrap();
        assert_eq!(found, every(&odd));
        for (f, want) in found.iter().zip([1.0, 100_000.0, 30.0]) {
            assert!(
                f.is_some_and(|(d, _)| (d - want).abs() < 1e-6),
                "{f:?} vs {want}"
            );
        }
        assert_eq!(
            b.nearest_faces(&order, &odd[1..2], Some(50.0)).unwrap(),
            [None]
        );
        assert_eq!(b.nearest_faces(&order, &[], None).unwrap(), []);
        assert_eq!(
            b.nearest_faces(&order, &[[f64::NAN, 0.0, 0.0]], None),
            Err(Error::Argument)
        );
        assert!(b.nearest_faces(&order, &odd, Some(f64::INFINITY)).is_err());
    }

    /// Many points, located in lots beside each other: each has the answer it has in one pass, in
    /// the points' order, whether it is inside, outside or on the boundary.
    #[test]
    fn points_located_beside_each_other_have_their_answers_in_order() {
        let block = make_box([0.0; 3], [8.0, 8.0, 8.0]).unwrap();
        let points: Vec<([f64; 3], f64)> = (0..5 * POINTS_BESIDE)
            .map(|i| {
                let at = |n: usize| (i * n % 13) as f64 - 2.0;
                ([at(1), at(5), at(7)], 0.0)
            })
            .collect();
        let brep = block.lock();
        let (one_pass, beside) = session::run("test", |k| {
            let one_pass = locate_points_with_tolerances(k, &brep, &points);
            Ok(Some((one_pass, locate_points_beside(k, &brep, &points)?)))
        })
        .unwrap()
        .unwrap();
        assert_eq!(beside, one_pass);
        let count =
            |on: &dyn Fn(&Located) -> bool| beside.iter().flatten().filter(|l| on(l)).count();
        assert!(count(&|l| *l == Located::OnBoundary) > 0);
        for side in [true, false] {
            let there = |l: &Located| matches!(l, Located::InRegion { material: Some(m), .. } if *m == side);
            assert!(count(&there) > 0, "material: {side}");
        }
    }

    /// A stopped call is an error of the whole check, for one lot of points and for many, never
    /// an answer about a point.
    #[test]
    fn points_located_beside_each_other_stop_with_the_call() {
        let block = make_box([0.0; 3], [8.0, 8.0, 8.0]).unwrap();
        let brep = block.lock();
        for count in [3, 5 * POINTS_BESIDE] {
            let points = vec![([4.0, 4.0, 4.0], 0.0); count];
            let stopped = session::run("test", |k| {
                let token = solidcore::kernel::CancelToken::new();
                token.cancel();
                let before = k.cancel.replace(token);
                let answer = locate_points_beside(k, &brep, &points);
                k.cancel = before;
                Ok(Some(answer.is_err_and(|e| e.is_cancelled())))
            })
            .unwrap();
            assert_eq!(stopped, Some(true), "{count} points");
        }
    }

    /// A wide witness zone still reaches a nearby wall at the origin. It must not
    /// alter the region of a point well inside or well outside the box.
    #[test]
    fn witness_tolerances_apply_at_the_point_and_preserve_its_boundary_band() {
        let b = make_box([0.0; 3], [4.0; 3]).unwrap();
        let points = [
            ([2.0; 3], 5e-4),
            ([-1.0, 2.0, 2.0], 5e-4),
            ([-2e-4, 2.0, 2.0], 5e-4),
            ([-2e-4, 2.0, 2.0], 2e-5),
        ];
        let locations = session::run("locate", |k| {
            Ok(Some(locate_points_with_tolerances(k, &b.lock(), &points)))
        })
        .unwrap()
        .unwrap();
        assert!(matches!(
            locations[0],
            Ok(Located::InRegion {
                material: Some(true),
                ..
            })
        ));
        for i in [1, 3] {
            assert!(matches!(
                locations[i],
                Ok(Located::InRegion {
                    material: Some(false),
                    ..
                })
            ));
        }
        assert_eq!(locations[2], Ok(Located::OnBoundary));
    }

    /// A diagonal starts at the top corner. Its perpendicular run goes toward
    /// negative X, where a second plate can support the end of the run.
    #[test]
    fn a_run_leaves_a_plate_corner_unless_another_solid_supports_it() {
        use cad_geom::plane_geom::EdgeRunProbes;
        use solidcore_record::{Plane, Vec2, Vec3 as Point};

        let plate = make_box([0.0; 3], [8.0, 8.0, 1.0]).unwrap();
        let beside = make_box([-1.0, 0.0, 0.0], [1.0, 8.0, 1.0]).unwrap();
        let plane = Plane {
            origin: Point::Z,
            x: Point::Y,
            y: -Point::X,
        };
        let probes = EdgeRunProbes::new(
            &plane,
            Vec2::ZERO,
            Vec2::new(3.0, -4.0),
            Vec2::new(0.8, 0.6),
            0.5,
            0.125,
        );
        let class = |body: &Body, p: Point| body.classify_point(p.into());
        assert!(leaves_support_edge([&plate], probes, class).unwrap());
        for solids in [[&plate, &beside], [&beside, &plate]] {
            assert!(!leaves_support_edge(solids, probes, class).unwrap());
        }
    }

    /// The points' farthest reach to the plane x = 2 (normal 3 long) and to the box [0, 1]³
    /// reaches the kernel: 5 each; a normal of no length or a coordinate not finite is refused.
    #[test]
    fn reach_to_a_plane_or_a_box_is_the_farthest_point() {
        let pts = [[0.0, 0.0, 0.0], [7.0, 1.0, 1.0], [3.0, 9.0, -9.0]];
        let plane = Toward::Plane {
            origin: [2.0, 4.0, 4.0],
            normal: [3.0, 0.0, 0.0],
        };
        assert_eq!(reach_to(&pts, plane), Ok(5.0));
        let cube = Toward::Box {
            lo: [0.0; 3],
            hi: [1.0; 3],
        };
        assert_eq!(reach_to(&[[0.5; 3], [4.0, 5.0, 1.0]], cube), Ok(5.0));
        assert!(reach_to(
            &pts,
            Toward::Plane {
                origin: [0.0; 3],
                normal: [0.0; 3]
            }
        )
        .is_err());
        assert_eq!(
            reach_to(&[[f64::NAN, 0.0, 0.0]], cube),
            Err(Error::Argument)
        );
    }

    fn all_fixes() {
        session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    }

    #[test]
    fn short_curve_is_on_a_trimmed_open_edge() {
        use solidcore_record::brep::Curve;

        all_fixes();
        let body = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let order = kernel_order(&body);
        let edge = (0..order.edges.len())
            .find(|&i| body.edge_middle(&order, i).unwrap() == [0.5, 0.0, 1.0])
            .expect("open unit edge along x at y = 0, z = 1");
        let tol = 1e-5;
        let interval = [0.25, 0.250_005];
        for (start, end) in [
            ([0.0, 2e-5, 1.0], [1.0, 2e-5, 1.0]),
            ([1.0, 0.0, 1.0], [2.0, 0.0, 1.0]),
        ] {
            let curve = Curve::Line { start, end };
            assert_eq!(
                body.curve_on_edges(&order, &[edge], &curve, interval, tol),
                Ok(false)
            );
        }
        // The quadratic's ends lie on the edge, but at t = 0.5 its y is 2e-5 mm.
        let bowed = Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![
                [interval[0], 0.0, 1.0],
                [0.250_002_5, 4e-5, 1.0],
                [interval[1], 0.0, 1.0],
            ],
        };
        assert_eq!(
            body.curve_on_edges(&order, &[edge], &bowed, [0.0, 1.0], tol),
            Ok(false)
        );
        let on_edge = Curve::Line {
            start: [0.0, 0.0, 1.0],
            end: [1.0, 0.0, 1.0],
        };
        // Every point of the 5e-6 mm trim lies on the box edge, with both ends inside it.
        assert_eq!(
            body.curve_on_edges(&order, &[edge], &on_edge, interval, tol),
            Ok(true)
        );

        // Both ends drop onto x = 0, and the farthest point is 8e-6 mm from it.
        let start = [-8e-6, 0.0, 1.0];
        let end = [-3e-6, 0.0, 1.0];
        let near_vertex = Curve::Line { start, end };
        assert_eq!(
            body.curve_on_edges(&order, &[edge], &near_vertex, [0.0, 1.0], tol),
            Ok(true)
        );
        // The same ends do not cover the quadratic, whose midpoint is 2e-5 mm off the line.
        let bowed_away = Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![start, [-5.5e-6, 4e-5, 1.0], end],
        };
        assert_eq!(
            body.curve_on_edges(&order, &[edge], &bowed_away, [0.0, 1.0], tol),
            Ok(false)
        );
    }

    /// A line along a unit box's edge at y = 0, z = 1 is on that edge from x = 0 to 1, and past
    /// it on neither the edge nor the edge taken together with those it ends at, which stand
    /// square to it; an edge the body has not is refused.
    #[test]
    fn a_curve_past_the_edges_is_not_on_them_together() {
        use solidcore_record::brep::Curve;

        all_fixes();
        let body = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let order = kernel_order(&body);
        let all: Vec<usize> = (0..order.edges.len()).collect();
        let line = |to: f64| Curve::Line {
            start: [0.0, 0.0, 1.0],
            end: [to, 0.0, 1.0],
        };
        for (to, on) in [(1.0, true), (0.5, true), (1.5, false)] {
            assert_eq!(
                body.curve_on_edges(&order, &all, &line(to), [0.0, 1.0], 1e-5),
                Ok(on),
                "to {to}"
            );
            assert_eq!(
                body.curve_on_edges_together(&order, &all, &line(to), [0.0, 1.0], 1e-5),
                Ok(on),
                "to {to}"
            );
        }
        assert_eq!(
            body.curve_on_edges_together(&order, &[all.len()], &line(1.0), [0.0, 1.0], 1e-5),
            Err(Error::Argument)
        );
    }

    /// The top rim of a cylinder of radius 5 about z, 4 high, and a box over x 3…20, y −10…10,
    /// z 0…4: the box's top edge along x = 3 crosses the rim at y = ±√(25 − 9) = ±4, 6 and 14
    /// along the 20 long edge, both found from either side. Between them, its ends and the middles
    /// of the three stretches the edge has the points y = −10, −7, −4, 0, 4, 7, 10. The box's top
    /// edge along x = 20 meets the rim nowhere. A second box, moved by 3 along y, shares the edge
    /// from y = −7 on: the two ends of that stretch, y = −7 and 10.
    #[test]
    fn an_edge_meets_a_curve_at_every_crossing() {
        all_fixes();
        let rod = crate::make_cylinder([0.0; 3], 5.0, 4.0).unwrap();
        let block = make_box([3.0, -10.0, 0.0], [17.0, 20.0, 4.0]).unwrap();
        let (ro, bo) = (kernel_order(&rod), kernel_order(&block));
        let edge_at = |middle: [f64; 3]| {
            (0..bo.edges.len())
                .find(|&i| close(&block.edge_middle(&bo, i).unwrap(), &middle))
                .unwrap()
        };
        let (near, far) = (edge_at([3.0, 0.0, 4.0]), edge_at([20.0, 0.0, 4.0]));
        let rims: Vec<usize> = (0..ro.edges.len())
            .filter(|&i| {
                let around = rod.edge_points(&ro, i, 7).unwrap();
                around.iter().all(|p| (p[2] - 4.0).abs() < 1e-9)
            })
            .collect();
        assert!(!rims.is_empty());
        let sorted = |mut y: Vec<f64>| {
            y.sort_by(f64::total_cmp);
            y
        };
        let (mut on_edge, mut on_rim) = (Vec::new(), Vec::new());
        let along = block.edge_curve(&bo, near).unwrap();
        for &rim in &rims {
            let round = rod.edge_curve(&ro, rim).unwrap();
            on_edge.extend(block.edge_meets_curve(&bo, near, &round, 1e-6).unwrap());
            on_rim.extend(rod.edge_meets_curve(&ro, rim, &along, 1e-6).unwrap());
            assert_eq!(block.edge_meets_curve(&bo, far, &round, 1e-6), Ok(vec![]));
        }
        for met in [&on_edge, &on_rim] {
            let y = sorted(met.iter().map(|m| m.point[1]).collect());
            assert!(
                y.len() == 2 && (y[0] + 4.0).abs() < 1e-6 && (y[1] - 4.0).abs() < 1e-6,
                "{met:?}"
            );
        }
        let at: Vec<f64> = on_edge.iter().map(|m| m.parameter).collect();
        let points = block.edge_points_between(&bo, near, &at).unwrap();
        let y = sorted(points.iter().map(|p| p[1]).collect());
        let expected = [-10.0, -7.0, -4.0, 0.0, 4.0, 7.0, 10.0];
        assert!(
            y.len() == 7 && y.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6),
            "{y:?}"
        );
        let moved = make_box([3.0, -7.0, 0.0], [17.0, 20.0, 4.0]).unwrap();
        let mo = kernel_order(&moved);
        let same_line = (0..mo.edges.len())
            .find(|&i| close(&moved.edge_middle(&mo, i).unwrap(), &[3.0, 3.0, 4.0]))
            .unwrap();
        let shared = moved.edge_curve(&mo, same_line).unwrap();
        let ends = block.edge_meets_curve(&bo, near, &shared, 1e-6).unwrap();
        let y = sorted(ends.iter().map(|m| m.point[1]).collect());
        assert!(
            y.len() == 2 && (y[0] + 7.0).abs() < 1e-6 && (y[1] - 10.0).abs() < 1e-6,
            "{ends:?}"
        );
        assert_eq!(
            block.edge_meets_curve(&bo, near, &along, 0.0),
            Err(Error::Argument)
        );
        assert_eq!(
            block.edge_points_between(&bo, near, &[f64::NAN]),
            Err(Error::Argument)
        );
    }

    /// An edge without a curve is refused as the caller's input, by the edge it is.
    #[test]
    fn an_edge_without_a_curve_is_named() {
        let body = make_box([0.0; 3], [1.0; 3]).unwrap();
        let e = kernel_order(&body).edges[3];
        let mut b = body.lock();
        assert!(curve_of(&b, e, "ops::test").is_ok());
        b.edge_mut(e).unwrap().curve = None;
        let refused = curve_of(&b, e, "ops::test").unwrap_err();
        assert_eq!(refused.kind(), solidcore::error::ErrorKind::InvalidInput);
        assert_eq!(
            refused.site().and_then(|s| s.edge).map(TargetEdge::id),
            Some(e)
        );
    }

    /// Two stretches of one line overlap by their common length, whichever way each axis runs;
    /// off the line, tilted or apart, by nothing.
    #[test]
    fn coaxial_stretches_overlap_by_their_common_length() {
        let a = ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], (-10.0, 0.0));
        let b = ([0.0, 0.0, 5.0], [0.0, 0.0, -1.0], (2.0, 12.0));
        assert!((coaxial_overlap(a, b, 1e-6, 1e-9) - 7.0).abs() < 1e-9);
        let off = ([1.0, 0.0, 5.0], [0.0, 0.0, -1.0], (2.0, 12.0));
        let tilted = ([0.0, 0.0, 5.0], [0.01, 0.0, -1.0], (2.0, 12.0));
        let apart = ([0.0, 0.0, 5.0], [0.0, 0.0, -1.0], (2.0, 4.0));
        for other in [off, tilted, apart] {
            assert_eq!(coaxial_overlap(a, other, 1e-6, 1e-9), 0.0);
        }
    }

    /// The selected walls of nested cylinders are 35 - 20 = 15 apart, even though their
    /// solids overlap. Preparing their common measurement B-rep must preserve both orders.
    #[test]
    fn closest_faces_of_nested_cylinders_are_their_radii_apart() {
        all_fixes();
        let a = crate::make_cylinder([0.0, 0.0, 0.0], 20.0, 5.0).unwrap();
        let b = crate::make_cylinder([0.0, 0.0, 0.0], 35.0, 5.0).unwrap();
        let (ao, bo) = (kernel_order(&a), kernel_order(&b));
        let af = faces_on(&a, &ao, |s| matches!(s, SurfaceKind::Cone(_)));
        let bf = faces_on(&b, &bo, |s| matches!(s, SurfaceKind::Cone(_)));
        assert!(!af.is_empty() && !bf.is_empty());
        for (a, ao, af, b, bo, bf, ra, rb) in [
            (&a, &ao, &af, &b, &bo, &bf, 20.0, 35.0),
            (&b, &bo, &bf, &a, &ao, &af, 35.0, 20.0),
        ] {
            let c = a.closest_faces(ao, af, b, bo, bf).unwrap();
            assert!((c.distance - 15.0).abs() <= 1e-9, "{c:?}");
            for (p, r) in [(c.from, ra), (c.to, rb)] {
                assert!(
                    (p[0] * p[0] + p[1] * p[1] - r * r).abs() <= 1e-9
                        && p[2] >= -1e-9
                        && p[2] <= 5.0 + 1e-9,
                    "{c:?}"
                );
            }
        }
        assert_eq!(
            a.closest_faces(&ao, &[], &b, &bo, &bf),
            Err(Error::Argument)
        );
        assert_eq!(
            a.closest_faces(&ao, &[usize::MAX], &b, &bo, &bf),
            Err(Error::Argument)
        );
        assert_eq!(kernel_order(&a).faces, ao.faces);
        assert_eq!(kernel_order(&b).faces, bo.faces);
    }

    /// Sphere centres (0, 0, 0) and (12, 16, 0) are 20 apart. Radii 5 and 8 leave
    /// a gap of 7, at (3, 4, 0) and (7.2, 9.6, 0), inside the surfaces, away from the seams.
    #[test]
    fn closest_faces_include_surface_interior_minima() {
        all_fixes();
        let a = crate::make_sphere([0.0, 0.0, 0.0], 5.0).unwrap();
        let b = crate::make_sphere([12.0, 16.0, 0.0], 8.0).unwrap();
        let (ao, bo) = (kernel_order(&a), kernel_order(&b));
        let af = faces_on(&a, &ao, |s| matches!(s, SurfaceKind::Sphere(_)));
        let bf = faces_on(&b, &bo, |s| matches!(s, SurfaceKind::Sphere(_)));
        let c = a.closest_faces(&ao, &af, &b, &bo, &bf).unwrap();
        assert!((c.distance - 7.0).abs() <= 1e-9, "{c:?}");
        assert!(
            close(&c.from, &[3.0, 4.0, 0.0]) && close(&c.to, &[7.2, 9.6, 0.0]),
            "{c:?}"
        );
    }

    /// Two balls 0.001 apart: their centres are r + s + 0.001 apart, so the nearest points lie on
    /// the line between the centres, r and r + 0.001 from the first. The search reached them to a
    /// double's rounding, and the check that they are square to both balls, which allowed for
    /// none, refused them: the distance came out as 3.24.
    #[test]
    fn closest_faces_of_two_balls_almost_touching_are_their_gap_apart() {
        all_fixes();
        let (r, s, gap) = (11.432489043601, 5.470367417648, 0.001);
        let centre = [8.345775510472, 11.48114707818, 9.179959485777];
        let a = crate::make_sphere([0.0, 0.0, 0.0], r).unwrap();
        let b = crate::make_sphere(centre, s).unwrap();
        let (ao, bo) = (kernel_order(&a), kernel_order(&b));
        let af = faces_on(&a, &ao, |s| matches!(s, SurfaceKind::Sphere(_)));
        let bf = faces_on(&b, &bo, |s| matches!(s, SurfaceKind::Sphere(_)));
        let on_a = centre.map(|x| x * r / (r + s + gap));
        let on_b = centre.map(|x| x * (r + gap) / (r + s + gap));
        for (c, from, to) in [
            (a.closest_faces(&ao, &af, &b, &bo, &bf), on_a, on_b),
            (b.closest_faces(&bo, &bf, &a, &ao, &af), on_b, on_a),
        ] {
            let c = c.unwrap();
            assert!((c.distance - gap).abs() <= 1e-9, "{c:?}");
            for (got, want) in c.from.iter().chain(&c.to).zip(from.iter().chain(&to)) {
                assert!((got - want).abs() <= 1e-6, "{c:?}");
            }
        }
    }

    /// The side of a cylinder of radius 10 from z = 0 to 40, in a ball of radius 2 about (10, 0, 15):
    /// its borders are the circles, the lower 15 away, and its seam is none. The normals in the
    /// ball are at most asin(2 / 10) round the axis from the middle's, so 2 asin 0.2 =
    /// 0.40271584158 apart, which they are at the ball's rim. Off the face there is no answer, and
    /// a hostile ball is refused.
    #[test]
    fn a_face_in_a_ball_tells_its_borders_and_its_turn() {
        all_fixes();
        let drum = crate::make_cylinder([0.0; 3], 10.0, 40.0).unwrap();
        let order = kernel_order(&drum);
        let side = faces_at(&drum, &order, |p| p[2] > 1.0 && p[2] < 39.0);
        let [side] = side[..] else { panic!("{side:?}") };
        for on in [[10.0, 0.0, 15.0], [-10.0, 0.0, 15.0], [0.0, 10.0, 15.0]] {
            let ball = FaceBall {
                face: side,
                on,
                centre: on,
                radius: 2.0,
                line: [0.0; 3],
            };
            let point = FaceBall {
                radius: 0.0,
                ..ball
            };
            let off = FaceBall {
                on: [on[0], on[1], 45.0],
                ..ball
            };
            let found = drum.faces_in_balls(&order, &[ball, point, off]).unwrap();
            let [Some(ball), Some(point), None] = found[..] else {
                panic!("{found:?}")
            };
            assert!(ball.room <= 15.0 && ball.room > 14.99, "{ball:?} at {on:?}");
            let turn = ball.turn.unwrap();
            assert!((turn - 0.402_715_841_580_661_5).abs() < 1e-9, "{turn}");
            for i in 0..3 {
                assert!((ball.normal.value[i] - [on[0] / 10.0, on[1] / 10.0, 0.0][i]).abs() < 1e-9);
            }
            assert_eq!((point.normal, point.turn), (ball.normal, Some(0.0)));
        }
        // Along the lower circle, 0.1 either way: the tangent's ends are 0.1² / 20 off it.
        let rim = FaceBall {
            face: side,
            on: [10.0, 0.0, 0.0],
            centre: [10.0, 0.0, 0.0],
            radius: 0.11,
            line: [0.0, 0.1, 0.0],
        };
        let across = FaceBall {
            line: [0.0, 0.0, 0.1],
            radius: 0.05,
            ..rim
        };
        let found = drum.faces_in_balls(&order, &[rim, across]).unwrap();
        let [Some(rim), Some(across)] = found[..] else {
            panic!("{found:?}")
        };
        assert!(
            rim.room == 0.0 && rim.beside >= 0.0005 && rim.beside < 0.0025,
            "{rim:?}"
        );
        assert_eq!(across.beside, f64::INFINITY);
        let bad = |face: usize, on: [f64; 3], radius: f64| {
            drum.faces_in_balls(
                &order,
                &[FaceBall {
                    face,
                    on,
                    centre: on,
                    radius,
                    line: [0.0; 3],
                }],
            )
        };
        for refused in [
            bad(9, [0.0; 3], 1.0),
            bad(side, [f64::NAN; 3], 1.0),
            bad(side, [0.0; 3], -1.0),
            bad(side, [0.0; 3], f64::INFINITY),
        ] {
            assert!(matches!(refused, Err(Error::Argument)), "{refused:?}");
        }
    }

    /// Separated unit boxes: the selected top at z = 1 and bottom at z = 4 come nearest
    /// at corners (1, 1, 1) and (3, 4, 4), sqrt(2² + 3² + 3²) = sqrt(22) apart.
    #[test]
    fn closest_faces_keep_their_trimmed_boundaries() {
        all_fixes();
        let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let b = make_box([3.0, 4.0, 4.0], [1.0, 1.0, 1.0]).unwrap();
        let (ao, bo) = (kernel_order(&a), kernel_order(&b));
        let af = faces_at(&a, &ao, |p| (p[2] - 1.0).abs() < 1e-9);
        let bf = faces_at(&b, &bo, |p| (p[2] - 4.0).abs() < 1e-9);
        let c = a.closest_faces(&ao, &af, &b, &bo, &bf).unwrap();
        assert!((c.distance * c.distance - 22.0).abs() <= 1e-9, "{c:?}");
        assert_eq!(c.from, [1.0, 1.0, 1.0]);
        assert_eq!(c.to, [3.0, 4.0, 4.0]);
        let c = a.closest_faces(&ao, &af, &a, &ao, &af).unwrap();
        assert!(c.distance <= 1e-9, "{c:?}");
    }

    /// Whether faces come within a reach is whether their nearest distance is at most it: on
    /// interior minima (spheres 7 apart), on trimmed boundaries (box faces sqrt(22) apart, whose
    /// planes are 3 apart), and on faces that touch.
    #[test]
    fn faces_are_within_a_reach_from_their_nearest_distance_on() {
        all_fixes();
        let ball = crate::make_sphere([0.0, 0.0, 0.0], 5.0).unwrap();
        let far = crate::make_sphere([12.0, 16.0, 0.0], 8.0).unwrap();
        let low = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let high = make_box([3.0, 4.0, 4.0], [1.0, 1.0, 1.0]).unwrap();
        let sphere =
            |b: &Body| faces_on(b, &kernel_order(b), |s| matches!(s, SurfaceKind::Sphere(_)));
        let at = |b: &Body, z: f64| faces_at(b, &kernel_order(b), |p| (p[2] - z).abs() < 1e-9);
        let within = |a: &Body, af: &[usize], b: &Body, bf: &[usize], reach: f64| {
            let there = a.faces_within(&kernel_order(a), af, b, &kernel_order(b), bf, reach);
            let back = b.faces_within(&kernel_order(b), bf, a, &kernel_order(a), af, reach);
            assert_eq!(there, back);
            there
        };
        let cases = [
            (&ball, sphere(&ball), &far, sphere(&far), 7.0),
            (
                &low,
                at(&low, 1.0),
                &high,
                at(&high, 4.0),
                4.690_415_759_823_43,
            ),
        ];
        for (a, af, b, bf, apart) in &cases {
            for (reach, near) in [
                (0.0, false),
                (0.7 * apart, false),
                (apart - 1e-6, false),
                (apart + 1e-6, true),
                (3.0 * apart, true),
            ] {
                assert_eq!(
                    within(a, af, b, bf, reach),
                    Ok(near),
                    "{apart} apart, within {reach}"
                );
            }
        }
        let top = at(&low, 1.0);
        assert_eq!(within(&low, &top, &low, &top, 1e-9), Ok(true));
        assert!(within(&low, &top, &high, &at(&high, 4.0), f64::NAN).is_err());
        assert!(within(&low, &top, &high, &at(&high, 4.0), -1.0).is_err());
        assert_eq!(within(&low, &[], &high, &[0], 1.0), Err(Error::Argument));
    }

    /// Faces nearest each other on their rims come within every reach from their nearest distance
    /// on, just past it too: ends of the rims' pieces that lie nearer than the reach, but not
    /// nearest, answer the question and do not hide the nearest points.
    #[test]
    fn faces_nearest_on_their_rims_are_within_every_reach_past_their_distance() {
        type Pick = fn(&SurfaceKind) -> bool;
        all_fixes();
        let moved = |b: Body, by: [f64; 3]| {
            b.transform(&[
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [by[0], by[1], by[2], 1.0],
            ])
            .unwrap();
            b
        };
        let o = [0.0, 0.0, 0.0];
        let cylinders = (
            crate::make_cylinder(o, 2.0, 5.0).unwrap(),
            moved(crate::make_cylinder(o, 4.0, 5.0).unwrap(), [0.0, 8.0, 11.0]),
            6.324_555_320_336_759, // sqrt(2^2 + 6^2)
        );
        let cones = (
            crate::make_cone(o, 2.0, 4.0, 9.0).unwrap(),
            moved(
                crate::make_cone(o, 7.0, 0.0, 3.0).unwrap(),
                [0.0, 12.0, -10.0],
            ),
            10.440_306_508_910_55, // sqrt(3^2 + 10^2)
        );
        let all: Pick = |_| true;
        let cone: Pick = |s| matches!(s, SurfaceKind::Cone(_));
        let plane: Pick = |s| matches!(s, SurfaceKind::Plane(_));
        for ((a, b, apart), of_a, of_b) in [(cylinders, all, all), (cones, cone, plane)] {
            let (ao, bo) = (kernel_order(&a), kernel_order(&b));
            let (af, bf) = (faces_on(&a, &ao, of_a), faces_on(&b, &bo, of_b));
            let nearest = a.closest_faces(&ao, &af, &b, &bo, &bf).unwrap().distance;
            assert!((nearest - apart).abs() <= 1e-6, "{nearest} for {apart}");
            for (reach, near) in [
                (0.5 * apart, false),
                (apart - 1e-6, false),
                (apart + 1e-6, true),
                (1.001 * apart, true),
                (1.03 * apart, true),
                (1.07 * apart, true),
                (2.0 * apart, true),
            ] {
                let there = a.faces_within(&ao, &af, &b, &bo, &bf, reach);
                let back = b.faces_within(&bo, &bf, &a, &ao, &af, reach);
                assert_eq!(
                    (there, back),
                    (Ok(near), Ok(near)),
                    "{apart} apart, within {reach}"
                );
            }
        }
    }

    /// Two rings on one circle, 1 mm apart all along it: that they come within 2 mm is found in
    /// a small share of the work their nearest distance takes, as any place along them shows it.
    #[test]
    fn faces_beside_each_other_are_within_a_reach_in_little_work() {
        all_fixes();
        let a = crate::make_torus([0.0, 0.0, 0.0], 20.0, 3.0).unwrap();
        let b = crate::make_torus([0.0, 0.0, 0.0], 20.0, 2.0).unwrap();
        let (ao, bo) = (kernel_order(&a), kernel_order(&b));
        let ring = |b: &Body, o: &Order| faces_on(b, o, |s| matches!(s, SurfaceKind::Torus(_)));
        let (af, bf) = (ring(&a, &ao), ring(&b, &bo));
        let (near, asked) =
            crate::fuel::counting(|| a.faces_within(&ao, &af, &b, &bo, &bf, 2.0).unwrap());
        let (nearest, measured) =
            crate::fuel::counting(|| a.closest_faces(&ao, &af, &b, &bo, &bf).unwrap());
        assert!(
            near && (nearest.distance - 1.0).abs() <= 1e-6,
            "{nearest:?}"
        );
        assert!(20 * asked < measured, "{asked} against {measured}");
        assert!(!a.faces_within(&ao, &af, &b, &bo, &bf, 0.99).unwrap());
    }

    /// The order of a body made in the kernel with no record between: the kernel's own lists.
    pub(crate) fn kernel_order(b: &Body) -> Order {
        let k = b.lock();
        Order {
            split_edges: 0,
            faces: k.face_list().to_vec(),
            edges: k.edge_list().to_vec(),
            vertices: k.vertex_list().to_vec(),
        }
    }

    #[test]
    fn first_support_distance_uses_the_nearest_forward_body() {
        use solidcore_record::Vec3 as Point;

        let support = |x| make_box([x, -1.0, -1.0], [1.0, 2.0, 2.0]).unwrap();
        let (near, far, behind, touching) =
            (support(3.0), support(6.0), support(-3.0), support(0.0));
        let distance = |solids: &[&Body]| {
            first_support_distance(
                solids.iter().copied(),
                Point::ZERO,
                Point::X,
                |body, p| {
                    body.classify_point(p.into())
                        .map(|class| class == PointClass::Outside)
                },
                |body, at, along| {
                    body.face_hits_by_ray(&kernel_order(body), at, along)
                        .map(|hits| hits.into_iter().map(|hit| hit.distance))
                },
            )
            .unwrap()
        };
        assert_eq!(distance(&[&far, &near]), Some(3.0));
        assert_eq!(distance(&[&near, &far]), Some(3.0));
        assert_eq!(distance(&[&near, &touching]), Some(0.0));
        assert_eq!(distance(&[&behind]), None);
    }

    #[test]
    fn centroid_and_mean_radius_and_displacement_adapt_kernel_results() {
        let summary = centroid_and_mean_radius(&[[0.0, 0.0], [6.0, 0.0], [0.0, 6.0]]).unwrap();
        assert_eq!(summary.centroid, [2.0, 2.0]);
        // (2√2 + 4√5) / 3, evaluated independently.
        let expected = 3.924_233_011_581_783;
        assert!((summary.mean_distance - expected).abs() <= 2.0 * f64::EPSILON * expected);
        assert_eq!(
            point_displacement([2.0, 2.0], [5.0, 6.0]).unwrap(),
            [3.0, 4.0]
        );
        assert_eq!(
            centroid_and_mean_radius(&[[f64::NAN, 0.0]]),
            Err(Error::Argument)
        );
        assert_eq!(
            point_displacement([0.0, 0.0], [f64::INFINITY, 0.0]),
            Err(Error::Argument)
        );
        assert!(centroid_and_mean_radius(&[]).is_err());
    }

    #[test]
    fn a_box_edge_gap_samples_distances_and_normals() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
        let index = kernel_order(&b);
        // every edge against every face: each sample's distance at most the box's diagonal (3.74), and an
        // edge on a face's plane sampled at 0
        let mut on = 0;
        for e in 0..index.edges.len() {
            for f in 0..index.faces.len() {
                let samples = b.edge_face_gap_samples(&index, e, f).unwrap();
                assert!(!samples.is_empty());
                for s in &samples {
                    assert!(
                        s.distance.value <= 3.75 && s.distance.bound < 1e-13,
                        "{s:?}"
                    );
                }
                on += usize::from(samples.iter().all(|s| s.distance.value <= 1e-12));
            }
        }
        // each edge lies on the planes of its two faces (and of no other)
        assert_eq!(on, 24);
        assert!(b
            .edge_face_gap_samples(&index, index.edges.len(), 0)
            .is_err());
        // the nearest point of each edge to a far point, and the vertex distances
        for e in 0..index.edges.len() {
            let c = b
                .edge_closest_point(&index, e, [0.5, 1.0, 10.0])
                .unwrap()
                .unwrap();
            assert!(c.distance >= 7.0 - 1e-12, "{c:?}");
        }
        for v in 0..index.vertices.len() {
            let d = b.vertex_distance(&index, v, [4.0, 6.0, 15.0]).unwrap();
            assert!(d.value >= 12.0 && d.bound < 1e-13, "{d:?}");
        }
        let d = point_distance([1.0, 2.0, 3.0], [4.0, 6.0, 15.0]).unwrap();
        assert_eq!(d.value, 13.0);
        assert!(points_meet([1.0, 2.0, 3.0], [4.0, 6.0, 15.0], 13.0).unwrap());
        assert!(!points_meet([1.0, 2.0, 3.0], [4.0, 6.0, 15.0], 12.9).unwrap());
        assert!(points_meet([f64::NAN, 0.0, 0.0], [0.0; 3], 1.0).is_err());
        // A line through the box, along its side or a share of its size off meets it; a line
        // farther off does not, and a coordinate that is not finite is refused.
        let (lo, hi, up) = ([0.0, 0.0, 0.0], [20.0, 20.0, 10.0], [0.0, 0.0, 1.0]);
        assert!(line_meets_box(lo, hi, [10.0, 10.0, -5.0], up, 1e-6).unwrap());
        assert!(line_meets_box(lo, hi, [20.0, 10.0, 0.0], up, 1e-6).unwrap());
        assert!(!line_meets_box(lo, hi, [20.1, 10.0, 0.0], up, 1e-6).unwrap());
        assert!(line_meets_box(lo, hi, [f64::NAN, 10.0, 0.0], up, 1e-6).is_err());
        // the outward normal of each face at each of its edges is an axis, pointing away from the
        // box's middle
        let mut normals = 0;
        for e in 0..index.edges.len() {
            for f in 0..index.faces.len() {
                let Ok(n) = b.face_normal_at_edge(&index, e, f) else {
                    continue;
                };
                let c = b
                    .edge_closest_point(&index, e, [0.5, 1.0, 1.5])
                    .unwrap()
                    .unwrap();
                let out = [c.point[0] - 0.5, c.point[1] - 1.0, c.point[2] - 1.5];
                let along: f64 = n.value.iter().zip(out).map(|(a, b)| a * b).sum();
                assert!(along > 0.0 && n.bound < 1e-12, "{n:?}");
                assert_eq!(
                    n.value.iter().filter(|v| v.abs() == 1.0).count(),
                    1,
                    "{n:?}"
                );
                normals += 1;
            }
        }
        assert_eq!(normals, 24);
    }

    /// A face's distance is to the face as trimmed, not to its whole surface: from above the
    /// middle of a 1 x 2 x 3 box's top, the top is 7 away and each side face reaches only to the
    /// top's edge.
    #[test]
    fn a_face_distance_is_to_the_trimmed_face() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
        let index = kernel_order(&b);
        let above = [0.5, 1.0, 10.0];
        let mut got: Vec<f64> = (0..index.faces.len())
            .map(|f| b.face_distances(&index, f, &[above]).unwrap()[0].unwrap())
            .collect();
        got.sort_by(f64::total_cmp);
        // squared: 7 x 7, then 0.5 or 1 across with 7 up, then 10 x 10
        let want = [49.0, 49.25, 49.25, 50.0, 50.0, 100.0];
        for (g, w) in got.iter().zip(want) {
            assert!((g * g - w).abs() <= 1e-9 * w, "{got:?}");
        }
        assert!(b
            .face_distances(&index, index.faces.len(), &[above])
            .is_err());
        assert!(b
            .face_distances(&index, 0, &[[f64::NAN, 0.0, 0.0]])
            .is_err());
    }

    /// Picks are record indices: the same face and edge named through an order that is not the
    /// kernel's give the same answer, and the kernel's index of another entity a different one.
    #[test]
    fn a_pick_names_the_record_s_entity() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
        let kernel = kernel_order(&b);
        let mut record = kernel.clone();
        record.faces.reverse();
        record.edges.reverse();
        let (nf, ne) = (record.faces.len(), record.edges.len());
        let mut same = 0;
        for e in 0..ne {
            for f in 0..nf {
                let k = b.face_normal_at_edge(&kernel, e, f);
                let r = b.face_normal_at_edge(&record, ne - 1 - e, nf - 1 - f);
                assert_eq!(k.is_ok(), r.is_ok());
                if let (Ok(k), Ok(r)) = (k, r) {
                    assert_eq!(k, r);
                    same += 1;
                }
            }
        }
        assert_eq!(same, 24);
        let first = b.vertex_distance(&kernel, 0, [9.0, 9.0, 9.0]).unwrap();
        let mut reversed = kernel.clone();
        reversed.vertices.reverse();
        let last = b.vertex_distance(&reversed, 0, [9.0, 9.0, 9.0]).unwrap();
        assert_ne!(first, last);
    }

    /// A region the kernel is unsure of is refused by name, for the point class as for the
    /// mass properties: never read as outside, nor as a box of volume 0.
    #[test]
    fn an_unsure_region_is_refused_by_name() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
        let inner = {
            let mut k = b.lock();
            let infinite = k.infinite_region();
            let inner: Vec<_> = solidcore::topology::brep::p1::regions(&k, None)
                .unwrap()
                .into_iter()
                .filter(|&r| Some(r) != infinite)
                .collect();
            assert_eq!(inner.len(), 1);
            k.region_mut(inner[0]).unwrap().set_is_void(2);
            inner[0].index()
        };
        let unsure = Error::UnsureRegion { region: inner };
        assert_eq!(b.classify_point([0.5, 1.0, 1.5]), Err(unsure.clone()));
        assert_eq!(b.mass_properties(1e-8), Err(unsure.clone()));
        // the volume, and the result contract's solid test (through an operation that
        // derives its expectation from its input), refuse it too: not 0, not NotSolid
        assert_eq!(b.volume(1e-8), Err(unsure.clone()));
        let order = kernel_order(&b);
        assert_eq!(
            crate::stitch::merge_faces(b, &order, &[]).map(|_| ()),
            Err(unsure)
        );
    }

    /// A batch reads an unsure region as the one-point call does: `classify_points` refuses that
    /// point by name and classifies the others; `locate_points` hands the kernel's answer on as
    /// it is, for a caller with a rule of its own.
    #[test]
    fn a_batch_refuses_an_unsure_region_point_by_point() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
        let inner = {
            let mut k = b.lock();
            let infinite = k.infinite_region();
            let inner: Vec<_> = solidcore::topology::brep::p1::regions(&k, None)
                .unwrap()
                .into_iter()
                .filter(|&r| Some(r) != infinite)
                .collect();
            assert_eq!(inner.len(), 1);
            k.region_mut(inner[0]).unwrap().set_is_void(2);
            inner[0]
        };
        let points = [
            [0.5, 1.0, 1.5],
            [5.0, 1.0, 1.5],
            [1.0, 1.0, 1.5],
            [f64::NAN, 0.0, 0.0],
        ];
        let unsure = Error::UnsureRegion {
            region: inner.index(),
        };
        assert_eq!(
            b.classify_points(&points).unwrap(),
            vec![
                Err(unsure.clone()),
                Ok(PointClass::Outside),
                Ok(PointClass::OnBoundary),
                Err(Error::Argument)
            ]
        );
        assert_eq!(b.classify_point(points[0]), Err(unsure));
        let located = session::run("locate", |k| Ok(Some(locate_points(k, &b.lock(), &points))))
            .unwrap()
            .unwrap();
        assert_eq!(
            located[0],
            Ok(Located::InRegion {
                region: inner,
                material: None
            })
        );
        assert!(matches!(
            located[1],
            Ok(Located::InRegion {
                material: Some(false),
                ..
            })
        ));
        assert_eq!(located[2], Ok(Located::OnBoundary));
        assert_eq!(located[3], Err(LocateFailure::NotFinite));
    }

    /// A 20 x 20 x 10 block with a hole r 3 through it at (6, 6) and a boss r 2, 5 high, on its
    /// top at (14, 14): a pick on a rim or at its centre takes that rim, and its axis points out
    /// of the block's top or bottom there (up at the hole's top and on the boss's top, down at
    /// the hole's bottom); a point far from every circle, or a box's edge, takes none.
    #[test]
    fn a_rim_is_picked_on_it_or_at_its_centre_and_points_out_of_its_cap() {
        all_fixes();
        let block = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 10.0]).unwrap();
        let hole = crate::make_cylinder([6.0, 6.0, -1.0], 3.0, 12.0).unwrap();
        let boss = crate::make_cylinder([14.0, 14.0, 10.0], 2.0, 5.0).unwrap();
        let b = crate::boolean::boolean(block, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let b = crate::boolean::boolean(b, boss, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let o = kernel_order(&b);
        let rim = |p: [f64; 3]| {
            let (e, d) = b.circle_edge_at(&o, p, 0.1, &[]).unwrap().expect("a rim");
            (b.rim_circle(&o, e).unwrap().expect("faces a way"), d)
        };
        let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-7);
        for (pick, centre, up, gap) in [
            ([9.0, 6.0, 10.0], [6.0, 6.0, 10.0], 1.0, 0.0),
            ([6.0, 6.0, 10.05], [6.0, 6.0, 10.0], 1.0, 0.05),
            ([6.0, 3.0, 0.0], [6.0, 6.0, 0.0], -1.0, 0.0),
            ([14.0, 14.0, 15.0], [14.0, 14.0, 15.0], 1.0, 0.0),
            ([14.0, 16.0, 10.0], [14.0, 14.0, 10.0], 1.0, 0.0),
        ] {
            let (c, d) = rim(pick);
            assert!(near(c.center, centre), "{pick:?}: {c:?}");
            assert!(near(c.axis, [0.0, 0.0, up]), "{pick:?}: {c:?}");
            assert!((d - gap).abs() < 1e-7, "{pick:?}: {d}");
        }
        assert_eq!(
            b.circle_edge_at(&o, [10.0, 0.0, 0.0], 0.1, &[]).unwrap(),
            None
        );
        assert_eq!(
            b.circle_edge_at(&o, [6.0, 6.0, 5.0], 0.1, &[]).unwrap(),
            None
        );
        // among some edges only: the nearer of the hole's two rims to a point on its wall
        let rims: Vec<usize> = [[9.0, 6.0, 10.0], [9.0, 6.0, 0.0]]
            .iter()
            .map(|&p| b.circle_edge_at(&o, p, 0.1, &[]).unwrap().unwrap().0)
            .collect();
        let (e, d) = b
            .circle_edge_at(&o, [9.0, 6.0, 2.0], 100.0, &rims)
            .unwrap()
            .unwrap();
        assert_eq!((e, (d - 2.0).abs() < 1e-7), (rims[1], true));
        assert_eq!(
            b.circle_edge_at(&o, [0.0; 3], 0.1, &[o.edges.len()]),
            Err(Error::Argument)
        );
    }

    /// Two 10 mm cubes and the cube [3, 7]^3 inside the first, its faces turned
    /// (`SwapUV`: each surface's normal reversed, the face's other use made upward) so that
    /// they point into the cavity, as an import or `OrientTrimmedSurfaces` may leave them.
    fn cavity(turned: bool) -> Body {
        let b = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let c = make_box([3.0, 3.0, 3.0], [4.0, 4.0, 4.0]).unwrap();
        let b = crate::boolean::boolean(b, c, crate::boolean::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        if turned {
            session::run("turn", |k| {
                let mut g = b.lock();
                for f in g.face_list().to_vec() {
                    let x = solidcore::query::api_queries::face_bounding_box(k, &g, f, true)?;
                    if x.min().x > 2.0 && x.max().x < 8.0 {
                        face::p1::swap_uv(k, &mut g, f)?;
                    }
                }
                g.refresh_cached_topology();
                Ok(())
            })
            .unwrap();
        }
        b
    }

    /// The outward normal at a cavity's face points into the cavity (out of the material),
    /// whichever way the cavity's surfaces are parameterised; at the outer faces, away from
    /// the middle.
    #[test]
    fn a_cavity_s_normals_point_into_the_cavity_whatever_its_surfaces() {
        all_fixes();
        for turned in [false, true] {
            let b = cavity(turned);
            let o = kernel_order(&b);
            let (mut inner, mut outer) = (0, 0);
            for e in 0..o.edges.len() {
                for f in 0..o.faces.len() {
                    let Ok(n) = b.face_normal_at_edge(&o, e, f) else {
                        continue;
                    };
                    let p = b
                        .edge_closest_point(&o, e, [5.0, 5.0, 5.0])
                        .unwrap()
                        .unwrap()
                        .point;
                    let to_middle = [5.0 - p[0], 5.0 - p[1], 5.0 - p[2]];
                    let d: f64 = n.value.iter().zip(to_middle).map(|(a, b)| a * b).sum();
                    if p.iter().all(|x| (2.9..=7.1).contains(x)) {
                        assert!(
                            d > 0.0,
                            "turned {turned}: a cavity normal into the material"
                        );
                        inner += 1;
                    } else {
                        assert!(d < 0.0, "turned {turned}: an outer normal inwards");
                        outer += 1;
                    }
                }
            }
            assert_eq!((inner, outer), (24, 24), "turned {turned}");
        }
    }

    /// The cavity wall at x=3 faces +X into void; the outside wall at x=0 faces -X.
    /// This is independent of the surfaces' parameterisation and record face order.
    #[test]
    fn point_normals_face_out_of_material_in_record_order() {
        all_fixes();
        for turned in [false, true] {
            let b = cavity(turned);
            let mut order = kernel_order(&b);
            order.faces.reverse();
            for (p, want) in [([3., 5., 5.], [1., 0., 0.]), ([0., 5., 5.], [-1., 0., 0.])] {
                let normals: Vec<_> = (0..order.faces.len())
                    .filter_map(|f| b.face_normal_at_point(&order, f, p).unwrap())
                    .collect();
                assert_eq!(normals.len(), 1);
                for n in normals {
                    for (value, expected) in n.value.into_iter().zip(want) {
                        assert!((value - expected).abs() < 1e-12, "{n:?}");
                    }
                }
            }
            assert!(b
                .face_normal_at_point(&order, usize::MAX, [0., 0., 0.])
                .is_err());
            assert!(b
                .face_normal_at_point(&order, 0, [f64::NAN, 0., 0.])
                .is_err());
        }
    }

    /// [`Body::faces_cross_at`]: the top of the cube [0, 10]^3 (z = 10, normal +Z) and the side
    /// x = 5 of the box [5, 15] x [0, 10] x [5, 15] (normal -X) meet along x = 5, z = 10 at a
    /// right angle: at (5, 5, 10) they cross, the cube's point being that one. The bottom of the
    /// box [0, 10] x [0, 10] x [10, 20] (z = 10, normal -Z) lies on the cube's top: there they
    /// touch, no crossing. A point off either face is no crossing, a cosine past 1 a refused
    /// argument. A flat face's box has a least side of about nothing.
    #[test]
    fn faces_cross_where_they_meet_at_an_angle_not_where_they_touch() {
        all_fixes();
        let face_with = |b: &Body, o: &Order, p: [f64; 3], want: [f64; 3]| {
            (0..o.faces.len())
                .find(|f| {
                    b.face_normal_at_point(o, *f, p)
                        .ok()
                        .flatten()
                        .is_some_and(|n| {
                            n.value.iter().zip(want).all(|(v, w)| (v - w).abs() < 1e-9)
                        })
                })
                .unwrap()
        };
        let cube = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let wall = make_box([5.0, 0.0, 5.0], [10.0, 10.0, 10.0]).unwrap();
        let lid = make_box([0.0, 0.0, 10.0], [10.0, 10.0, 10.0]).unwrap();
        let (co, wo, lo) = (kernel_order(&cube), kernel_order(&wall), kernel_order(&lid));
        let p = [5.0, 5.0, 10.0];
        let top = FaceIn {
            body: &cube,
            order: &co,
            face: face_with(&cube, &co, p, [0.0, 0.0, 1.0]),
        };
        let side = FaceIn {
            body: &wall,
            order: &wo,
            face: face_with(&wall, &wo, p, [-1.0, 0.0, 0.0]),
        };
        let under = FaceIn {
            body: &lid,
            order: &lo,
            face: face_with(&lid, &lo, p, [0.0, 0.0, -1.0]),
        };
        let cos = 0.999_847_695_156_391;
        let at = Body::faces_cross_at(top, side, p, 1e-6, cos)
            .unwrap()
            .unwrap();
        assert!(
            at.iter().zip(p).all(|(a, b)| (a - b).abs() < 1e-9),
            "{at:?}"
        );
        assert_eq!(
            Body::faces_cross_at(top, under, p, 1e-6, cos).unwrap(),
            None
        );
        assert_eq!(
            Body::faces_cross_at(top, side, [5.0, 5.0, 12.0], 1e-6, cos).unwrap(),
            None
        );
        assert!(Body::faces_cross_at(top, side, p, 1e-6, 1.5).is_err());
        // The top's loose box is flat but for the tolerance it is grown by; the side's is 10 x 10.
        let least = cube.face_box_least_side(&co, top.face).unwrap();
        assert!(
            (0.0..1e-3).contains(&least),
            "a flat face's least side: {least}"
        );
        let least = wall.face_box_least_side(&wo, side.face).unwrap();
        assert!(least < 1e-3, "the side x = 5 is flat in x: {least}");
        assert!(cube.face_box_least_side(&co, usize::MAX).is_err());
    }

    /// [`Body::edge_crosses_face_at_middle`]: the cube [0, 10]^3's top (normal +Z) along its
    /// edge x = 10, z = 10 (middle (10, 5, 10)). The side x = 10 of the box [10, 20] x [0, 10] x
    /// [5, 15] (normal -X) passes through that middle at a right angle: a crossing, at the
    /// middle. The bottom of the box [0, 10] x [0, 10] x [10, 20] lies on the top there: no
    /// crossing. An edge that does not bound the top, and a cosine past 1, are refused arguments.
    #[test]
    fn an_edge_crosses_a_face_at_its_middle_read_along_the_edge() {
        all_fixes();
        let face_with = |b: &Body, o: &Order, p: [f64; 3], want: [f64; 3]| {
            (0..o.faces.len())
                .find(|f| {
                    b.face_normal_at_point(o, *f, p)
                        .ok()
                        .flatten()
                        .is_some_and(|n| {
                            n.value.iter().zip(want).all(|(v, w)| (v - w).abs() < 1e-9)
                        })
                })
                .unwrap()
        };
        let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9);
        let cube = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let wall = make_box([10.0, 0.0, 5.0], [10.0, 10.0, 10.0]).unwrap();
        let lid = make_box([0.0, 0.0, 10.0], [10.0, 10.0, 10.0]).unwrap();
        let (co, wo, lo) = (kernel_order(&cube), kernel_order(&wall), kernel_order(&lid));
        let p = [10.0, 5.0, 10.0];
        let top = FaceIn {
            body: &cube,
            order: &co,
            face: face_with(&cube, &co, [5.0, 5.0, 10.0], [0.0, 0.0, 1.0]),
        };
        let side = FaceIn {
            body: &wall,
            order: &wo,
            face: face_with(&wall, &wo, p, [-1.0, 0.0, 0.0]),
        };
        let under = FaceIn {
            body: &lid,
            order: &lo,
            face: face_with(&lid, &lo, [5.0, 5.0, 10.0], [0.0, 0.0, -1.0]),
        };
        let edge = (0..co.edges.len())
            .find(|e| cube.edge_middle(&co, *e).is_ok_and(|m| near(m, p)))
            .unwrap();
        let other = (0..co.edges.len())
            .find(|e| {
                cube.edge_middle(&co, *e)
                    .is_ok_and(|m| near(m, [10.0, 5.0, 0.0]))
            })
            .unwrap();
        let cos = 0.999_847_695_156_391;
        let at = Body::edge_crosses_face_at_middle(top, edge, side, 1e-6, cos)
            .unwrap()
            .unwrap();
        assert!(near(at, p), "{at:?}");
        assert_eq!(
            Body::edge_crosses_face_at_middle(top, edge, under, 1e-6, cos).unwrap(),
            None
        );
        assert!(Body::edge_crosses_face_at_middle(top, other, side, 1e-6, cos).is_err());
        assert!(Body::edge_crosses_face_at_middle(top, edge, side, 1e-6, 1.5).is_err());
    }

    /// Principal curvatures are signed convex positive against the outward normal: a
    /// cylinder of radius 5 reads (1/5, 0) on its side, a bore of radius 5 through a block
    /// (0, -1/5), a torus R20 r5 (1/5, 1/25) on its outer side and the saddle (1/5, -1/15) on
    /// its inner side; a plane (0, 0). Off every face, none.
    #[test]
    fn principal_curvatures_are_convex_positive_against_the_outward_normal() {
        all_fixes();
        let at = |b: &Body, p: [f64; 3]| -> Vec<[f64; 2]> {
            let order = kernel_order(b);
            (0..order.faces.len())
                .filter_map(|f| b.face_principal_curvatures_at(&order, f, p).unwrap())
                .map(|pr| [pr.k1, pr.k2])
                .collect()
        };
        let near = |got: Vec<[f64; 2]>, want: [f64; 2]| {
            assert_eq!(got.len(), 1, "{got:?} for {want:?}");
            for (g, w) in got[0].into_iter().zip(want) {
                assert!((g - w).abs() < 1e-12, "{got:?} for {want:?}");
            }
        };
        let rod = || crate::make_cylinder([0.0, 0.0, -20.0], 5.0, 40.0).unwrap();
        near(at(&rod(), [5.0, 0.0, 0.0]), [0.2, 0.0]);
        let block = make_box([-10.0, -10.0, -10.0], [20.0, 20.0, 20.0]).unwrap();
        let bored = crate::boolean::boolean(block, rod(), crate::boolean::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        near(at(&bored, [0.0, 5.0, 0.0]), [0.0, -0.2]);
        near(at(&bored, [7.0, 7.0, 10.0]), [0.0, 0.0]);
        let ring = crate::make_torus([0.0, 0.0, 0.0], 20.0, 5.0).unwrap();
        near(at(&ring, [25.0, 0.0, 0.0]), [0.2, 1.0 / 25.0]);
        near(at(&ring, [-15.0, 0.0, 0.0]), [0.2, -1.0 / 15.0]);
        assert!(at(&ring, [26.0, 0.0, 0.0]).is_empty());
    }

    /// A merged inner cube leaves six material/material partitions. Put them first in
    /// record order: off-partition points must still reach the two outer x faces,
    /// while a point actually on a partition still has no outward normal.
    #[test]
    fn batched_point_normals_skip_unrelated_partitions() {
        all_fixes();
        let b = make_box([0., 0., 0.], [10., 10., 10.]).unwrap();
        let inner = make_box([3., 3., 3.], [4., 4., 4.]).unwrap();
        session::run("merge", |k| {
            let mut g = b.lock();
            let outer = std::mem::replace(&mut *g, Brep::new());
            *g = solidcore::boolean::api_brep::boolean_merge(k, outer, inner.into_inner())?;
            Ok(())
        })
        .unwrap();
        let mut order = kernel_order(&b);
        let partitions: Vec<_> = {
            let g = b.lock();
            order
                .faces
                .iter()
                .copied()
                .filter(|&f| matches!(outer_faceuse(&g, f), Ok(Err(Error::Unsupported(_)))))
                .collect()
        };
        assert_eq!(partitions.len(), 6);
        order.faces.sort_by_key(|f| !partitions.contains(f));
        let mut refused = 0;
        for i in 0..6 {
            assert_eq!(
                b.face_normal_at_point(&order, i, [0., 5., 5.]).unwrap(),
                None
            );
            match b.face_normal_at_point(&order, i, [3., 5., 5.]) {
                Ok(None) => {}
                Err(Error::Unsupported(_)) => refused += 1,
                other => panic!("unexpected partition normal: {other:?}"),
            }
        }
        assert_eq!(refused, 1, "only the x=3 partition contains this point");

        let points = [[0., 5., 5.], [10., 5., 5.], [1., 1., 1.], [20., 5., 5.]];
        let results = b
            .classify_points_with_normals(&order, &points, None)
            .unwrap();
        #[cfg(feature = "profile")]
        {
            let many = vec![points[0]; 256];
            let (batch, calls) =
                session::profiled(|| b.classify_points_with_normals(&order, &many, None).unwrap());
            assert_eq!(batch.len(), many.len());
            assert_eq!(
                calls.iter().map(|c| c.call).collect::<Vec<_>>(),
                ["classify_points_with_normals"]
            );
        }
        assert_eq!(results.len(), points.len());
        for (result, want) in results.iter().zip([[-1., 0., 0.], [1., 0., 0.]]) {
            let ClassifiedPoint::On { face, normal } = result else {
                panic!("expected an exterior face: {result:?}");
            };
            assert!(*face >= 6, "the first six faces are internal partitions");
            for (value, expected) in normal.value.into_iter().zip(want) {
                assert!((value - expected).abs() < 1e-12, "{normal:?}");
            }
        }
        assert_eq!(results[2], ClassifiedPoint::Inside);
        assert_eq!(results[3], ClassifiedPoint::Outside);
        let ClassifiedPoint::On { face, .. } = results[0] else {
            panic!("the x=0 point is on the exterior");
        };
        for selected in [
            PointNormalFace::Index(face),
            PointNormalFace::Point([0., 4., 5.]),
        ] {
            assert_eq!(
                b.classify_points_with_normals(&order, &points[..1], Some(selected))
                    .unwrap(),
                results[..1]
            );
        }
        assert!(matches!(
            b.classify_points_with_normals(&order, &[[3., 5., 5.]], None),
            Err(Error::Unsupported(_))
        ));
        assert_eq!(
            b.classify_points_with_normals(&order, &points[..1], Some(PointNormalFace::Index(0))),
            Err(Error::Argument)
        );
        assert_eq!(
            b.classify_points_with_normals(&order, &[[f64::NAN, 0., 0.]], None),
            Err(Error::Argument)
        );
    }

    /// `BrepQuery::point_3d_classify` classifies a point as `OnBoundary` up to
    /// `tol + entity_tol` (and up to `tol + vertex.tolerance` per axis near a vertex),
    /// where membership at strict `tol` misses it. Face membership is tested in the same
    /// band (`face_point_tol`), so a batch resolves the face, edge or vertex point on the
    /// face it lies on (including a selected face adjacent to the entity classification
    /// located), while preserving `Error::Argument` when an unrelated `face` is selected.
    #[test]
    fn classify_points_with_normals_resolves_boundary_hits_beyond_strict_zone_tol() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let order = kernel_order(&b);
        let tol = read_body("zone_tol", &b, |k, g| {
            Ok(brep_zone_tol_3d(k, g, SmallTopoType::NormalSize))
        })
        .unwrap();

        // Each point lies inside `tol + entity_tol` (so B-rep classification reports it on
        // the boundary) yet outside strict `tol` from every face.
        let face_pt = [-1.5 * tol, 5.0, 5.0];
        let edge_pt = [-1.2 * tol, -1.2 * tol, 5.0];
        let vertex_pt = [-1.2 * tol, -1.2 * tol, -1.2 * tol];
        let strict_hits = with_body("strict_tol", &b, |k, g| {
            let mut hits = 0usize;
            for p in [face_pt, edge_pt, vertex_pt] {
                let p = Point3::new(p[0], p[1], p[2]);
                for &f in &order.faces {
                    if q::face_parameters_at_point(k, g, f, p, tol)?.is_some() {
                        hits += 1;
                    }
                }
            }
            Ok(hits)
        })
        .unwrap();
        assert_eq!(strict_hits, 0);

        let batch = [
            face_pt,
            edge_pt,
            vertex_pt,
            [5.0, 5.0, 5.0],
            [20.0, 5.0, 5.0],
        ];
        let results = b
            .classify_points_with_normals(&order, &batch, None)
            .unwrap();
        assert_eq!(results.len(), batch.len());

        let ClassifiedPoint::On {
            face: x0_face,
            normal: face_normal,
        } = results[0]
        else {
            panic!("expected face boundary hit: {:?}", results[0]);
        };
        for (value, expected) in face_normal.value.into_iter().zip([-1.0, 0.0, 0.0]) {
            assert!((value - expected).abs() < 1e-12, "{face_normal:?}");
        }

        // `Body::face_normal_at_point` tests membership in the Euclidean `face_point_tol` band
        // (2 * tol here): `face_pt` (1.5 * tol) and `edge_pt` (sqrt(2) * 1.2 * tol ≈ 1.70 * tol)
        // lie within it, whereas `vertex_pt` (sqrt(3) * 1.2 * tol ≈ 2.08 * tol) lies outside it
        // and proves `classify_points_with_normals` falls back to the located vertex hit.
        for p in [face_pt, edge_pt] {
            let Some(normal) = b.face_normal_at_point(&order, x0_face, p).unwrap() else {
                panic!("expected {p:?} on the x=0 face");
            };
            for (value, expected) in normal.value.into_iter().zip([-1.0, 0.0, 0.0]) {
                assert!((value - expected).abs() < 1e-12, "{normal:?}");
            }
        }
        assert_eq!(
            b.face_normal_at_point(&order, x0_face, vertex_pt).unwrap(),
            None
        );

        for (result, allowed) in [
            (results[1], [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]].as_slice()),
            (
                results[2],
                [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]].as_slice(),
            ),
        ] {
            let ClassifiedPoint::On { normal, .. } = result else {
                panic!("expected boundary hit: {result:?}");
            };
            let matches_any = allowed.iter().any(|want| {
                normal
                    .value
                    .into_iter()
                    .zip(*want)
                    .all(|(v, e)| (v - e).abs() < 1e-12)
            });
            assert!(matches_any, "unexpected normal {normal:?}");
        }
        assert_eq!(results[3], ClassifiedPoint::Inside);
        assert_eq!(results[4], ClassifiedPoint::Outside);

        // Selecting the incident face (by index or by a point in the tolerance band)
        // resolves cleanly for the face, edge and vertex hits.
        for selected in [
            PointNormalFace::Index(x0_face),
            PointNormalFace::Point(face_pt),
        ] {
            let on_x0 = b
                .classify_points_with_normals(
                    &order,
                    &[face_pt, edge_pt, vertex_pt],
                    Some(selected),
                )
                .unwrap();
            for item in on_x0 {
                let ClassifiedPoint::On { face, normal } = item else {
                    panic!("expected on x=0 face: {item:?}");
                };
                assert_eq!(face, x0_face);
                for (value, expected) in normal.value.into_iter().zip([-1.0, 0.0, 0.0]) {
                    assert!((value - expected).abs() < 1e-12, "{normal:?}");
                }
            }
        }

        // Selecting an unrelated face (x = 10) still rejects boundary points off that face.
        let ClassifiedPoint::On { face: x10_face, .. } = b
            .classify_points_with_normals(&order, &[[10.0, 5.0, 5.0]], None)
            .unwrap()[0]
        else {
            panic!("expected x=10 face");
        };
        assert_ne!(x10_face, x0_face);
        for p in [face_pt, edge_pt, vertex_pt] {
            assert_eq!(b.face_normal_at_point(&order, x10_face, p).unwrap(), None);
            assert_eq!(
                b.classify_points_with_normals(
                    &order,
                    &[p],
                    Some(PointNormalFace::Index(x10_face))
                ),
                Err(Error::Argument)
            );
        }
    }

    #[test]
    fn material_sides_at_uses_exact_boundary_normals_and_probes() {
        all_fixes();
        let b = make_box([0., 0., 0.], [10., 10., 10.]).unwrap();
        let order = kernel_order(&b);
        let tol = read_body("zone_tol", &b, |k, g| {
            Ok(brep_zone_tol_3d(k, g, SmallTopoType::NormalSize))
        })
        .unwrap();

        // Interior enters both sides; exterior enters neither.
        assert_eq!(
            b.material_sides_at(&order, [5.0, 5.0, 5.0], [1.0, 0.0, 0.0])
                .unwrap(),
            MaterialSides {
                negative: true,
                positive: true,
            }
        );
        assert_eq!(
            b.material_sides_at(&order, [20.0, 5.0, 5.0], [1.0, 0.0, 0.0])
                .unwrap(),
            MaterialSides {
                negative: false,
                positive: false,
            }
        );

        // Opposite planar faces with the same plane normal +X enter opposite sides.
        assert_eq!(
            b.material_sides_at(&order, [0.0, 5.0, 5.0], [1.0, 0.0, 0.0])
                .unwrap(),
            MaterialSides {
                negative: false,
                positive: true,
            }
        );
        assert_eq!(
            b.material_sides_at(&order, [10.0, 5.0, 5.0], [1.0, 0.0, 0.0])
                .unwrap(),
            MaterialSides {
                negative: true,
                positive: false,
            }
        );

        // Face, edge, and vertex points in the boundary tolerance band resolve via exact normals.
        for p in [
            [-1.5 * tol, 5.0, 5.0],
            [-1.2 * tol, -1.2 * tol, 5.0],
            [-1.2 * tol, -1.2 * tol, -1.2 * tol],
        ] {
            assert_eq!(
                b.material_sides_at(&order, p, [1.0, 0.0, 0.0]).unwrap(),
                MaterialSides {
                    negative: false,
                    positive: true,
                },
                "boundary point {p:?}"
            );
        }

        // Grazing side wall (face normal perpendicular to plane normal +Z) enters both sides.
        assert_eq!(
            b.material_sides_at(&order, [0.0, 5.0, 5.0], [0.0, 0.0, 1.0])
                .unwrap(),
            MaterialSides {
                negative: true,
                positive: true,
            }
        );

        // Non-finite inputs and zero normals are rejected with Error::Argument.
        assert_eq!(
            b.material_sides_at(&order, [f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]),
            Err(Error::Argument)
        );
        assert_eq!(
            b.material_sides_at(&order, [5.0, 5.0, 5.0], [0.0, 0.0, 0.0]),
            Err(Error::Argument)
        );
    }

    /// A partition meeting the exterior along an edge, first in record order, does not
    /// refuse a point on that edge: the exterior face sharing the edge answers it. A point
    /// on the partition alone is still refused.
    #[test]
    fn boundary_points_on_a_partition_edge_reach_the_exterior_face() {
        all_fixes();
        let b = make_box([0., 0., 0.], [10., 10., 10.]).unwrap();
        let corner = make_box([0., 0., 0.], [4., 4., 4.]).unwrap();
        session::run("merge", |k| {
            let mut g = b.lock();
            let outer = std::mem::replace(&mut *g, Brep::new());
            *g = solidcore::boolean::api_brep::boolean_merge(k, outer, corner.into_inner())?;
            Ok(())
        })
        .unwrap();
        let mut order = kernel_order(&b);
        let partitions: Vec<_> = {
            let g = b.lock();
            order
                .faces
                .iter()
                .copied()
                .filter(|&f| matches!(outer_faceuse(&g, f), Ok(Err(Error::Unsupported(_)))))
                .collect()
        };
        assert!(!partitions.is_empty());
        order.faces.sort_by_key(|f| !partitions.contains(f));

        // On the edge x = 4, y = 0 where the x = 4 partition meets the y = 0 exterior.
        let results = b
            .classify_points_with_normals(&order, &[[4., 0., 2.]], None)
            .unwrap();
        let ClassifiedPoint::On { face, normal } = results[0] else {
            panic!("expected the y=0 exterior face: {:?}", results[0]);
        };
        assert!(face >= partitions.len(), "a partition answered: {face}");
        for (value, expected) in normal.value.into_iter().zip([0., -1., 0.]) {
            assert!((value - expected).abs() < 1e-12, "{normal:?}");
        }
        assert!(matches!(
            b.classify_points_with_normals(&order, &[[4., 2., 2.]], None),
            Err(Error::Unsupported(_))
        ));
    }

    /// The kernel's `Degenerate` (a normal at a pole or an apex) and `UnsureRegion` are typed
    /// at the ops boundary, not a plain status.
    #[test]
    fn degenerate_and_unsure_are_typed() {
        use solidcore::SolidError;
        let d = SolidError::Degenerate {
            operation: "x",
            entity: None,
        };
        assert_eq!(status(d), Error::Degenerate);
        let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let r = solidcore::topology::brep::p1::regions(&b.lock(), None).unwrap()[0];
        let u = SolidError::UnsureRegion {
            operation: "x",
            region: r,
        };
        assert_eq!(status(u), Error::UnsureRegion { region: r.index() });
    }

    /// A face with material on both sides (the partition of two merged boxes) has no side
    /// that faces out: refused, not given a sense.
    #[test]
    fn a_partition_has_no_outward_normal() {
        all_fixes();
        let a = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let c = make_box([3.0, 3.0, 3.0], [4.0, 4.0, 4.0]).unwrap();
        session::run("merge", |k| {
            let mut g = a.lock();
            let x = std::mem::replace(&mut *g, Brep::new());
            *g = solidcore::boolean::api_brep::boolean_merge(k, x, c.into_inner())?;
            Ok(())
        })
        .unwrap();
        let o = kernel_order(&a);
        let mut refused = 0;
        for e in 0..o.edges.len() {
            for f in 0..o.faces.len() {
                if let Err(Error::Unsupported(_)) = a.face_normal_at_edge(&o, e, f) {
                    refused += 1;
                }
            }
        }
        // the inner cube's 6 faces at their 4 edges each
        assert_eq!(refused, 24);
    }

    /// A box's faces and edges against their closed forms: each face's area is the product of
    /// the box's other two sizes, its centroid the middle of those two and 0 or the size along
    /// its own axis, its normal that axis, pointing away from the box; each edge's length is
    /// one size, its middle half way along it.
    #[test]
    fn a_box_faces_and_edges_measure_their_closed_forms() {
        all_fixes();
        let size = [1.0, 2.0, 3.0];
        let b = make_box([0.0, 0.0, 0.0], size).unwrap();
        let o = kernel_order(&b);
        assert_eq!(o.faces.len(), 6);
        let mut total = 0.0;
        for f in 0..o.faces.len() {
            let a = b.face_area(&o, f, 1e-8).unwrap();
            let c = b.face_centroid(&o, f, 1e-8).unwrap();
            assert!((c.area - a).abs() <= 1e-12 * a, "{a} {c:?}");
            let n = b
                .face_plane_normal(&o, f)
                .unwrap()
                .expect("a box face is planar");
            let axis = n.value.iter().position(|x| x.abs() > 0.5).unwrap();
            assert!(
                (n.value[axis].abs() - 1.0).abs() <= n.bound + 1e-15,
                "{n:?}"
            );
            let [u, v] = [(axis + 1) % 3, (axis + 2) % 3];
            assert!(
                n.value[u].abs() <= n.bound && n.value[v].abs() <= n.bound,
                "{n:?}"
            );
            assert!((a - size[u] * size[v]).abs() < 1e-12, "face {f}: {a}");
            assert!((c.centroid[u] - 0.5 * size[u]).abs() < 1e-12, "{c:?}");
            assert!((c.centroid[v] - 0.5 * size[v]).abs() < 1e-12, "{c:?}");
            let at = c.centroid[axis];
            let far = (at - size[axis]).abs() < 1e-12;
            assert!(far || at.abs() < 1e-12, "{c:?}");
            // outward: along +axis on the far face, -axis on the near one
            assert_eq!(n.value[axis] > 0.0, far, "face {f}: {n:?} {c:?}");
            total += a;
        }
        assert!((total - 22.0).abs() < 1e-12, "{total}");
        let mut lengths = [0usize; 3];
        for e in 0..o.edges.len() {
            let l = b.edge_length(&o, e, 1e-8).unwrap();
            let axis = size.iter().position(|s| (l - s).abs() < 1e-12).unwrap();
            lengths[axis] += 1;
            let m = b.edge_middle(&o, e).unwrap();
            assert!(
                (m[axis] - 0.5 * size[axis]).abs() < 1e-12,
                "edge {e}: {m:?}"
            );
            for i in [(axis + 1) % 3, (axis + 2) % 3] {
                assert!(
                    m[i].abs() < 1e-12 || (m[i] - size[i]).abs() < 1e-12,
                    "{m:?}"
                );
            }
        }
        assert_eq!(lengths, [4, 4, 4]);
    }

    #[test]
    fn a_prepared_flat_spline_face_normal_does_not_snapshot_the_body() {
        use solidcore_record::brep::Surface;

        all_fixes();
        let (mut record, _) = make_box([0.0; 3], [1.0, 2.0, 3.0])
            .unwrap()
            .to_record()
            .unwrap();
        let top = record
            .faces
            .iter()
            .position(|f| {
                matches!(f.surface, Surface::Plane { origin, u_axis, v_axis }
                    if origin[2] == 3.0 && u_axis[2] == 0.0 && v_axis[2] == 0.0)
            })
            .unwrap();
        let face = &mut record.faces[top];
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = face.surface
        else {
            panic!("the box top is a plane");
        };
        let [[u0, u1], [v0, v1]] = face.domain;
        let at = |u: f64, v: f64| [0, 1, 2].map(|i| origin[i] + u * u_axis[i] + v * v_axis[i]);
        face.surface = Surface::Spline {
            u_knots: vec![u0, u0, u1, u1],
            v_knots: vec![v0, v0, v1, v1],
            points: vec![vec![at(u0, v0), at(u0, v1)], vec![at(u1, v0), at(u1, v1)]],
        };
        face.nurbs = None;
        let (b, order) = Body::from_record(&record, true).unwrap();

        // A snapshot is refused while any surface owner is cleared. Use another face so
        // the queried face, including its existing UV trims, is exactly as imported.
        let other = order.faces[usize::from(top == 0)];
        b.lock().begin_surface_owner_cleared(other);
        let normal = b.face_plane_normal(&order, top);
        b.lock().end_surface_owner_cleared(other);

        let n = normal.unwrap().expect("the bilinear box top is planar");
        for (actual, expected) in n.value.into_iter().zip([0.0, 0.0, 1.0]) {
            assert!((actual - expected).abs() <= n.bound + 1e-15, "{n:?}");
        }
    }

    /// A cylinder r 2, h 5 and a ball r 3: the side's area 2πrh and centroid on the axis at mid
    /// height, a cap's area πr² and its normal ∓z, the rims' length 2πr with their middles on
    /// the rim circles, a seam's length h; the ball's area 4πr², not planar.
    #[test]
    fn curved_faces_and_edges_measure_their_closed_forms() {
        use std::f64::consts::PI;
        all_fixes();
        let (r, h) = (2.0, 5.0);
        let b = crate::make_cylinder([0.0, 0.0, 0.0], r, h).unwrap();
        let o = kernel_order(&b);
        let rel = |x: f64, y: f64| (x - y).abs() <= 1e-7 * y.abs().max(1.0);
        let (mut side, mut caps, mut sides) = (0.0, 0.0, 0);
        for f in 0..o.faces.len() {
            let c = b.face_centroid(&o, f, 1e-8).unwrap();
            assert!(rel(b.face_area(&o, f, 1e-8).unwrap(), c.area), "{c:?}");
            if let Some(n) = b.face_plane_normal(&o, f).unwrap() {
                // a cap: on the axis at z = 0 (normal -z) or z = h (normal +z)
                assert!(rel(c.area, PI * r * r), "{c:?}");
                assert!(
                    c.centroid[0].abs() < 1e-9 && c.centroid[1].abs() < 1e-9,
                    "{c:?}"
                );
                let top = (c.centroid[2] - h).abs() < 1e-9;
                assert!(top || c.centroid[2].abs() < 1e-9, "{c:?}");
                let want = if top { 1.0 } else { -1.0 };
                assert!((n.value[2] - want).abs() <= n.bound + 1e-15, "{n:?}");
                caps += c.area;
            } else {
                sides += 1;
                side += c.area;
                if o.faces.len() == 3 {
                    assert!(
                        c.centroid[0].abs() < 1e-7 && c.centroid[1].abs() < 1e-7,
                        "{c:?}"
                    );
                    assert!(rel(c.centroid[2], 0.5 * h), "{c:?}");
                }
            }
        }
        assert!(sides >= 1);
        assert!(rel(side, 2.0 * PI * r * h), "{side}");
        assert!(rel(caps, 2.0 * PI * r * r), "{caps}");
        for e in 0..o.edges.len() {
            let l = b.edge_length(&o, e, 1e-8).unwrap();
            let m = b.edge_middle(&o, e).unwrap();
            // every edge of the cylinder lies on its side: r from the axis
            assert!(rel(m[0] * m[0] + m[1] * m[1], r * r), "edge {e}: {m:?}");
            if rel(l, h) {
                assert!(rel(m[2], 0.5 * h), "seam {e}: {m:?}");
            } else {
                assert!(l <= 2.0 * PI * r * (1.0 + 1e-7), "edge {e}: {l}");
                assert!(
                    m[2].abs() < 1e-9 || (m[2] - h).abs() < 1e-9,
                    "rim {e}: {m:?}"
                );
            }
        }
        let ball = crate::make_sphere([0.0, 0.0, 0.0], 3.0).unwrap();
        let o = kernel_order(&ball);
        let mut area = 0.0;
        for f in 0..o.faces.len() {
            assert_eq!(ball.face_plane_normal(&o, f).unwrap(), None);
            area += ball.face_area(&o, f, 1e-8).unwrap();
        }
        assert!(rel(area, 36.0 * PI), "{area}");
    }

    /// A box's reach along a plane's normal, from the plane: away from the origin, and on a
    /// plane whose normal is not a world axis's direction (its world box would overstate it).
    /// The box itself does not move; axes that make no plane are refused.
    /// A box faces out by a ray from outside its loose box, which holds it.
    #[test]
    fn a_box_faces_out_by_a_ray() {
        all_fixes();
        let b = make_box([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
        let (lo, hi) = b.loose_bounds().unwrap();
        assert!(
            lo.iter().zip([1.0, 2.0, 3.0]).all(|(l, c)| *l <= c),
            "{lo:?}"
        );
        assert!(
            hi.iter().zip([11.0, 22.0, 33.0]).all(|(h, c)| *h >= c),
            "{hi:?}"
        );
        assert_eq!(b.faces_out_by_ray(&b.own_order()).unwrap(), Some(true));
    }

    #[test]
    fn levels_along_a_plane_are_the_bodys_own() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let [lo, hi] = b
            .levels_along([3.0, 4.0, 5.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
            .unwrap();
        assert!(
            (lo + 5.0).abs() < 1e-9 && (hi - 5.0).abs() < 1e-9,
            "{lo} {hi}"
        );
        // x = Z and y = (1, -1, 0)/√2 make the normal x × y = (1, 1, 0)/√2: the box's corners
        // reach from 0 to 20/√2 along it.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let [lo, hi] = b
            .levels_along([0.0; 3], [0.0, 0.0, 1.0], [s, -s, 0.0])
            .unwrap();
        assert!(lo.abs() < 1e-9 && (hi - 20.0 * s).abs() < 1e-9, "{lo} {hi}");
        let (min, max) = b.bounds().unwrap();
        assert!(
            min.iter().all(|v| v.abs() < 1e-9) && max.iter().all(|v| (v - 10.0).abs() < 1e-9),
            "{min:?} {max:?}"
        );
        for (x, y) in [
            ([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([1.0, 0.0, 0.0], [-2.0, 0.0, 0.0]),
            ([f64::NAN, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ] {
            assert_eq!(b.levels_along([0.0; 3], x, y), Err(Error::Argument));
        }
    }

    /// A box's faces square to +Z: the top and the bottom, at their closed-form levels measured
    /// from an origin off the box; the four sides are not square to it, and nor is a direction
    /// tilted past the model tolerance; a sphere has no planar face.
    #[test]
    fn a_box_face_square_to_a_direction_is_found_at_its_level() {
        all_fixes();
        let b = make_box([0.0, 0.0, 1.0], [2.0, 3.0, 4.0]).unwrap();
        let o = kernel_order(&b);
        let mut levels = Vec::new();
        for f in 0..o.faces.len() {
            if let Some(s) = b
                .face_square_level(&o, f, [0.0, 0.0, 2.0], [5.0, 5.0, 0.5])
                .unwrap()
            {
                assert!(s.tolerance > 0.0 && s.tolerance < 1e-3, "{s:?}");
                levels.push(s.level);
            }
        }
        levels.sort_by(f64::total_cmp);
        assert_eq!(levels.len(), 2, "{levels:?}");
        assert!(
            (levels[0] - 0.5).abs() < 1e-9 && (levels[1] - 4.5).abs() < 1e-9,
            "{levels:?}"
        );
        for f in 0..o.faces.len() {
            assert_eq!(
                b.face_square_level(&o, f, [0.0, 0.01, 1.0], [0.0; 3])
                    .unwrap(),
                None
            );
        }
        let ball = crate::make_sphere([0.0, 0.0, 0.0], 3.0).unwrap();
        let ob = kernel_order(&ball);
        assert_eq!(
            ball.face_square_level(&ob, 0, [0.0, 0.0, 1.0], [0.0; 3])
                .unwrap(),
            None
        );
        assert!(matches!(
            b.face_square_level(&o, 0, [0.0; 3], [0.0; 3]),
            Err(Error::Argument)
        ));
    }

    #[test]
    fn trimmed_face_spans_keep_both_sides_of_a_round_hole() {
        all_fixes();
        let plate = make_box([-5.0, -5.0, 0.0], [10.0, 10.0, 1.0]).unwrap();
        let hole = crate::make_cylinder([0.0, 0.0, -1.0], 2.0, 3.0).unwrap();
        let body = crate::boolean::boolean(plate, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let order = kernel_order(&body);
        let top = (0..order.faces.len())
            .find(|&i| {
                body.face_square_level(&order, i, [0.0, 0.0, 1.0], [0.0; 3])
                    .unwrap()
                    .is_some_and(|level| (level.level - 1.0).abs() < 1e-10)
            })
            .unwrap();
        body.with_trimmed_face(&order, top, |face| {
            let [[umin, umax], _] = face.uv_bounds();
            let u = umin.midpoint(umax);
            let spans = face.v_spans(u).unwrap();
            let [[low, near_hole], [far_hole, high]] = spans.as_slice() else {
                panic!("expected two spans, got {spans:?}");
            };
            for v in [*near_hole, *far_hole] {
                let s = face.sample([u, v]).unwrap();
                assert!((s.point[0] * s.point[0] + s.point[1] * s.point[1] - 4.0).abs() < 4e-6);
                assert!((s.point[2] - 1.0).abs() < 1e-9);
                assert!((s.jacobian - 1.0).abs() < 1e-9);
                assert!(s.normal[2] > 1.0 - 1e-9);
            }
            assert!((*near_hole - *low - 3.0).abs() < 1e-6);
            assert!((*high - *far_hole - 3.0).abs() < 1e-6);
            assert!(!face.boundary_samples(3).unwrap().is_empty());
        })
        .unwrap()
        .unwrap();
    }

    /// The boxes are the kernel's (`face_reach_box`, tested there), one per record face in record
    /// order: each holds the point the kernel finds nearest on its own face, and the hole's wall
    /// is boxed on its own, not as the plate (#28826).
    #[test]
    fn face_boxes_forward_the_kernels_box_of_each_record_face() {
        all_fixes();
        let plate = make_box([-5.0, -5.0, 0.0], [10.0, 10.0, 1.0]).unwrap();
        let hole = crate::make_cylinder([0.0, 0.0, -1.0], 2.0, 3.0).unwrap();
        let body = crate::boolean::boolean(plate, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let order = kernel_order(&body);
        let boxes = body.face_boxes(&order).unwrap();
        assert_eq!(boxes.len(), order.faces.len());
        let holds =
            |[lo, hi]: [[f64; 3]; 2], p: [f64; 3]| (0..3).all(|i| lo[i] <= p[i] && p[i] <= hi[i]);
        let mut walls = 0;
        for (f, &b) in boxes.iter().enumerate() {
            for p in [
                [0.0, 0.0, 0.5],
                [3.0, 1.0, 1.0],
                [-7.0, 2.0, 4.0],
                [0.5, -9.0, -2.0],
            ] {
                let d = body
                    .closest_to_point(&order, &[f], &[], p)
                    .unwrap()
                    .unwrap();
                assert!(holds(b, d.to), "face {f} {b:?} {p:?}: {d:?}");
            }
            if body.face_plane_normal(&order, f).unwrap().is_none() {
                walls += 1;
                assert!(b[0][0] > -2.001 && b[1][0] < 2.001, "{b:?}");
            }
        }
        assert!(walls > 0);
    }

    #[test]
    fn trimmed_face_samples_curvature_and_outward_normal_on_a_cylinder() {
        all_fixes();
        let body = crate::make_cylinder([0.0; 3], 6.0, 4.0).unwrap();
        let order = kernel_order(&body);
        let side = (0..order.faces.len())
            .find(|&i| body.face_plane_normal(&order, i).unwrap().is_none())
            .unwrap();
        body.with_trimmed_face(&order, side, |face| {
            let [[umin, umax], _] = face.uv_bounds();
            for fraction in [0.2, 0.4, 0.6] {
                let u = umin + fraction * (umax - umin);
                let spans = face.v_spans(u).unwrap();
                let [[lo, hi]] = spans.as_slice() else {
                    panic!("expected a single span, got {spans:?}");
                };
                let s = face.sample([u, lo.midpoint(*hi)]).unwrap();
                assert!((s.point[0] * s.point[0] + s.point[1] * s.point[1] - 36.0).abs() < 1.2e-8);
                assert!((s.point[2] - 2.0).abs() < 1e-9);
                assert!((s.normal[0] - s.point[0] / 6.0).abs() < 1e-9);
                assert!((s.normal[1] - s.point[1] / 6.0).abs() < 1e-9);
                assert!(s.normal[2].abs() < 1e-9);
                assert!(s.jacobian > 0.0);
            }
        })
        .unwrap()
        .unwrap();
    }

    /// Each face's points of a 2 × 3 × 4 box, 0.45 apart: a face a × b is cut into
    /// ⌈a / 0.45⌉ × ⌈b / 0.45⌉ pieces (the sides 2, 3 and 4 into 5, 7 and 9), so the box has
    /// 2 (5·7 + 5·9 + 7·9) = 286 points with an area, face by face in record order. Each lies
    /// inside its face, a side of the box (one coordinate at 0 or at the box's size, the other two
    /// strictly between), and a face's points stand for its area a·b and centre exactly: the
    /// midpoint rule on a plane (constant area element) with equal pieces gives both. The points
    /// of its edges stand for no area, lie on the face's sides and take in its four corners.
    #[test]
    fn area_samples_cover_each_face_of_a_box_with_its_area() {
        all_fixes();
        let size = [2.0, 3.0, 4.0];
        let b = make_box([0.0; 3], size).unwrap();
        let o = kernel_order(&b);
        let s = b.area_samples(&o, 0.45, 1_000_000, AreaPart::ALL).unwrap();
        assert_eq!(s.spacing, 0.45);
        assert!(s.unsampled.is_empty(), "{:?}", s.unsampled);
        assert_eq!(s.points.iter().filter(|p| p.area > 0.0).count(), 286);
        assert!(s.points.windows(2).all(|w| w[0].face <= w[1].face));
        for f in 0..o.faces.len() {
            let (on, edge): (Vec<&AreaSample>, Vec<&AreaSample>) = s
                .points
                .iter()
                .filter(|p| p.face == f)
                .partition(|p| p.area > 0.0);
            let first = on[0].point;
            let k = (0..3)
                .find(|&i| first[i].abs() < 1e-12 || (first[i] - size[i]).abs() < 1e-12)
                .unwrap();
            let (side, level) = (k, first[k]);
            let [i, j] = [(k + 1) % 3, (k + 2) % 3];
            for p in &on {
                assert!((p.point[side] - level).abs() < 1e-12, "face {f}: {p:?}");
                for m in [i, j] {
                    assert!(p.point[m] > 0.0 && p.point[m] < size[m], "face {f}: {p:?}");
                }
            }
            for p in &edge {
                assert!((p.point[side] - level).abs() < 1e-12, "face {f}: {p:?}");
                let at_side =
                    |m: usize| p.point[m].abs() < 1e-12 || (p.point[m] - size[m]).abs() < 1e-12;
                assert!(at_side(i) || at_side(j), "face {f}: {p:?}");
            }
            for corner in [
                [0.0, 0.0],
                [size[i], 0.0],
                [0.0, size[j]],
                [size[i], size[j]],
            ] {
                let found = edge.iter().any(|p| {
                    (p.point[i] - corner[0]).abs() < 1e-12 && (p.point[j] - corner[1]).abs() < 1e-12
                });
                assert!(found, "face {f}: no point at its corner {corner:?}");
            }
            let area: f64 = on.iter().map(|p| p.area).sum();
            let want = size[i] * size[j];
            assert!(
                (area - want).abs() <= 1e-12 * want,
                "face {f}: {area} against {want}"
            );
            for m in [i, j] {
                let moment: f64 = on.iter().map(|p| p.area * p.point[m]).sum();
                let centre = moment / area;
                assert!((centre - size[m] / 2.0).abs() < 1e-12, "face {f}: {centre}");
            }
        }
    }

    /// A spacing that is not a length above zero, or room for no point, is refused.
    #[test]
    fn area_samples_refuse_a_spacing_or_count_that_is_no_size() {
        all_fixes();
        let b = make_box([0.0; 3], [2.0, 3.0, 4.0]).unwrap();
        let o = kernel_order(&b);
        for spacing in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                b.area_samples(&o, spacing, 1000, AreaPart::ALL).is_err(),
                "{spacing}"
            );
        }
        assert!(b.area_samples(&o, 0.5, 0, AreaPart::ALL).is_err());
        // The smallest spacing there is starts at the one the points asked for allow.
        let s = b
            .area_samples(&o, f64::MIN_POSITIVE, 1000, AreaPart::ALL)
            .unwrap();
        assert!(
            s.points.iter().filter(|p| p.area > 0.0).count() <= 1000 && s.spacing > 0.1,
            "{} at {}",
            s.points.len(),
            s.spacing
        );
    }

    /// The points of a 2 × 3 × 4 box and of a cylinder come in parts as they come at once, in the
    /// same order: a part of about 40 ends at the first strip after 40 points, so it holds less
    /// than 40, a strip's (9 pieces at most, the box's 4 at 0.45) and the trims' of a face more.
    #[test]
    fn area_samples_in_parts_are_those_given_at_once() {
        all_fixes();
        let parts_of = |b: &Body, about: usize| -> Vec<AreaSamples> {
            let (o, mut from, mut parts) = (kernel_order(b), AreaPlace::default(), Vec::new());
            loop {
                let made = b
                    .area_samples(&o, 0.45, 1_000_000, AreaPart { from, about })
                    .unwrap();
                let next = made.next;
                parts.push(made);
                match next {
                    Some(place) => from = place,
                    None => return parts,
                }
            }
        };
        let cube = make_box([0.0; 3], [2.0, 3.0, 4.0]).unwrap();
        let round = crate::make_cylinder([0.0; 3], 6.0, 4.0).unwrap();
        for b in [&cube, &round] {
            let whole = b
                .area_samples(&kernel_order(b), 0.45, 1_000_000, AreaPart::ALL)
                .unwrap();
            assert_eq!(whole.next, None);
            // a part of no points still goes on, a strip at a time
            for about in [0, 40, 300] {
                let parts = parts_of(b, about);
                assert!(parts.len() > 1, "{about}: {} part(s)", parts.len());
                let points: Vec<AreaSample> = parts.iter().flat_map(|p| p.points.clone()).collect();
                assert_eq!(points, whole.points, "parts of about {about}");
                assert!(parts
                    .iter()
                    .all(|p| p.spacing == whole.spacing && p.unsampled.is_empty()));
            }
        }
        for part in parts_of(&cube, 40) {
            let inside = part.points.iter().filter(|p| p.area > 0.0).count();
            assert!(inside < 40 + 9, "{inside}");
        }
    }

    /// An order that does not list one of the body's faces is refused: the answer would leave
    /// that face out without saying so.
    #[test]
    fn area_samples_refuse_an_order_that_misses_a_face() {
        all_fixes();
        let b = make_box([0.0; 3], [2.0, 3.0, 4.0]).unwrap();
        let mut o = kernel_order(&b);
        o.faces.pop();
        assert!(matches!(
            b.area_samples(&o, 0.5, 1000, AreaPart::ALL),
            Err(Error::Argument)
        ));
    }

    /// The sampling asks whether it is cancelled at least once a point, so a stop is heard
    /// within one point's work however long a line across a face is.
    #[test]
    fn area_samples_poll_for_a_stop_at_every_point() {
        all_fixes();
        let b = make_box([0.0; 3], [2.0, 3.0, 4.0]).unwrap();
        let o = kernel_order(&b);
        let token = crate::cancel::CancelToken::after_polls(u64::MAX);
        let s = crate::cancel::within(&token, || b.area_samples(&o, 0.1, 1_000_000, AreaPart::ALL))
            .unwrap();
        // a × b into ⌈a / 0.1⌉ × ⌈b / 0.1⌉ pieces, give or take one a side by rounding
        let inside = s.points.iter().filter(|p| p.area > 0.0).count();
        assert!(inside >= 2 * (20 * 30 + 20 * 40 + 30 * 40), "{inside}");
        let polls = token.polls().unwrap();
        assert!(
            polls >= s.points.len() as u64,
            "{polls} polls for {} points",
            s.points.len()
        );
    }

    /// A cylinder of radius 6 and height 4: its wall's points lie on it and stand for its
    /// area 2π·6·4 = 48π up to the midpoint rule's error, which is of second order in the
    /// spacing (its wall's area element varies along the arcs of its rational parametrisation): at
    /// half the spacing the error is at most half the error at the spacing (a quarter, by the
    /// rule's order). Each end's points lie in its disc and stand for its area 36π up to what the
    /// midpoint rule across the strips misses, at most a strip's width (the spacing) times the
    /// total change of the chord's length across the disc (twice the diameter, 24).
    #[test]
    fn area_samples_of_a_cylinder_lie_on_its_wall_and_ends() {
        all_fixes();
        let body = crate::make_cylinder([0.0; 3], 6.0, 4.0).unwrap();
        let o = kernel_order(&body);
        let pi = std::f64::consts::PI;
        let wall_at = |h: f64| -> f64 {
            let s = body.area_samples(&o, h, 1_000_000, AreaPart::ALL).unwrap();
            s.points
                .iter()
                .filter(|p| body.face_plane_normal(&o, p.face).unwrap().is_none())
                .map(|p| p.area)
                .sum()
        };
        let (coarse, fine) = (
            (wall_at(0.9) - 48.0 * pi).abs(),
            (wall_at(0.45) - 48.0 * pi).abs(),
        );
        assert!(fine <= 0.5 * coarse, "{coarse} at 0.9, {fine} at 0.45");
        let h = 0.45;
        let s = body.area_samples(&o, h, 1_000_000, AreaPart::ALL).unwrap();
        assert!(s.unsampled.is_empty(), "{:?}", s.unsampled);
        let mut ends = [0.0; 2];
        for p in &s.points {
            let [x, y, z] = p.point;
            let r2 = x * x + y * y;
            if body.face_plane_normal(&o, p.face).unwrap().is_none() {
                assert!(
                    (r2 - 36.0).abs() < 1e-9 && (0.0..=4.0).contains(&z),
                    "{p:?}"
                );
            } else {
                assert!(
                    r2 < 36.0 + 1e-9 && (z.abs() < 1e-12 || (z - 4.0).abs() < 1e-12),
                    "{p:?}"
                );
                ends[usize::from(z > 2.0)] += p.area;
            }
        }
        for end in ends {
            assert!((end - 36.0 * pi).abs() <= h * 24.0, "{end}");
        }
    }

    /// A 10 × 10 plate 1 thick with a hole of radius 2 through it: no point of its top lies in the
    /// hole, and the top's points stand for 100 − 4π up to the midpoint rule's miss across the
    /// strips (the spacing times the hole's chord's total change, 8). Asked for at most 60 points,
    /// the spacing grows until the faces' pieces number 60 at most; a line gives at most one
    /// piece more than its share for each span it has, two where it crosses the hole, so there
    /// are at most twice 60 points. They still stand for each flat side's area.
    #[test]
    fn area_samples_skip_a_hole_and_coarsen_to_the_most_asked_for() {
        all_fixes();
        let plate = make_box([-5.0, -5.0, 0.0], [10.0, 10.0, 1.0]).unwrap();
        let hole = crate::make_cylinder([0.0, 0.0, -1.0], 2.0, 3.0).unwrap();
        let body = crate::boolean::boolean(plate, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let o = kernel_order(&body);
        let h = 0.3;
        let s = body.area_samples(&o, h, 1_000_000, AreaPart::ALL).unwrap();
        assert!(s.unsampled.is_empty(), "{:?}", s.unsampled);
        let top: Vec<_> = s
            .points
            .iter()
            .filter(|p| (p.point[2] - 1.0).abs() < 1e-12)
            .collect();
        assert!(
            top.iter()
                .all(|p| p.point[0] * p.point[0] + p.point[1] * p.point[1] > 4.0 - 1e-9),
            "{top:?}"
        );
        let area: f64 = top.iter().map(|p| p.area).sum();
        let want = 100.0 - 4.0 * std::f64::consts::PI;
        assert!((area - want).abs() <= h * 8.0, "{area} against {want}");

        let few = body.area_samples(&o, h, 60, AreaPart::ALL).unwrap();
        assert!(few.spacing > h, "{}", few.spacing);
        let pieces = few.points.iter().filter(|p| p.area > 0.0).count();
        assert!(pieces <= 120, "{pieces}");
        let sides: Vec<usize> = (0..o.faces.len())
            .filter(|&f| {
                body.face_plane_normal(&o, f)
                    .unwrap()
                    .is_some_and(|n| n.value[2].abs() < 1e-12)
            })
            .collect();
        assert_eq!(sides.len(), 4);
        for f in sides {
            let area: f64 = few
                .points
                .iter()
                .filter(|p| p.face == f)
                .map(|p| p.area)
                .sum();
            assert!((area - 10.0).abs() < 1e-12, "face {f}: {area}");
        }
    }

    /// The partition of two merged boxes: its plane normal refused (no side faces out), as
    /// [`Body::face_normal_at_edge`] refuses it, while the outer box's faces have theirs.
    #[test]
    fn a_partition_has_no_plane_normal() {
        all_fixes();
        let a = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let c = make_box([3.0, 3.0, 3.0], [4.0, 4.0, 4.0]).unwrap();
        session::run("merge", |k| {
            let mut g = a.lock();
            let x = std::mem::replace(&mut *g, Brep::new());
            *g = solidcore::boolean::api_brep::boolean_merge(k, x, c.into_inner())?;
            Ok(())
        })
        .unwrap();
        let o = kernel_order(&a);
        let (mut refused, mut normals) = (0, 0);
        for f in 0..o.faces.len() {
            match a.face_plane_normal(&o, f) {
                Err(Error::Unsupported(_)) => refused += 1,
                Ok(Some(_)) => normals += 1,
                other => panic!("face {f}: {other:?}"),
            }
        }
        assert_eq!((refused, normals), (6, 6));
    }

    /// Indices past the lists are the caller's error, not the kernel's.
    #[test]
    fn face_and_edge_measures_refuse_an_index_past_the_lists() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let o = kernel_order(&b);
        assert_eq!(b.face_area(&o, 6, 1e-8), Err(Error::Argument));
        assert_eq!(b.face_centroid(&o, 6, 1e-8), Err(Error::Argument));
        assert_eq!(b.face_plane_normal(&o, 6), Err(Error::Argument));
        assert_eq!(b.edge_length(&o, 12, 1e-8), Err(Error::Argument));
        assert_eq!(b.edge_middle(&o, 12), Err(Error::Argument));
    }

    /// Each edge of a box is as far from a box beside it as its middle is: the gap, plus the box's
    /// width for the edges on its far side. Nothing within a reach shorter than the gap; an edge
    /// past the list is the caller's error.
    #[test]
    fn an_edge_middle_distance_is_the_exact_distance_from_its_middle() {
        all_fixes();
        let near = make_box([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let beside = make_box([20.0, 0.0, 0.0], [30.0, 10.0, 10.0]).unwrap();
        let (o, bo) = (kernel_order(&near), kernel_order(&beside));
        assert_eq!(o.edges.len(), 12);
        let mut distances = Vec::new();
        for e in 0..12 {
            let m = near.edge_middle(&o, e).unwrap();
            let d = near
                .edge_middle_distance(&o, e, &beside, &bo, 100.0)
                .unwrap()
                .unwrap();
            assert!((d - (20.0 - m[0])).abs() < 1e-9, "edge {e}: {d} from {m:?}");
            distances.push(d);
        }
        distances.sort_by(f64::total_cmp);
        assert!((distances[0] - 10.0).abs() < 1e-9, "{distances:?}");
        assert!((distances[11] - 20.0).abs() < 1e-9, "{distances:?}");
        for e in 0..12 {
            assert_eq!(
                near.edge_middle_distance(&o, e, &beside, &bo, 5.0),
                Ok(None)
            );
        }
        let past = near.edge_middle_distance(&o, 12, &beside, &bo, 100.0);
        assert_eq!(past, Err(Error::Argument));
    }

    /// With no reach, an edge far from a unit box still has its nearest face's distance: a box
    /// 1000 mm along x is 999 to 1000 mm from it, where a reach of 100 times the box finds none.
    #[test]
    fn an_edge_middle_nearest_distance_answers_however_far_the_edge_lies() {
        all_fixes();
        let unit = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let far = make_box([1000.0, 0.0, 0.0], [1001.0, 1.0, 1.0]).unwrap();
        let (uo, fo) = (kernel_order(&unit), kernel_order(&far));
        // a unit box's reach as the kernel's nearest_face takes it: its diagonal times 100
        let reach = 173.2;
        for e in 0..12 {
            let m = far.edge_middle(&fo, e).unwrap();
            let d = far
                .edge_middle_nearest_distance(&fo, e, &unit, &uo)
                .unwrap()
                .unwrap();
            assert!((d - (m[0] - 1.0)).abs() < 1e-9, "edge {e}: {d} from {m:?}");
            assert_eq!(
                far.edge_middle_distance(&fo, e, &unit, &uo, reach),
                Ok(None)
            );
        }
        let past = far.edge_middle_nearest_distance(&fo, 12, &unit, &uo);
        assert_eq!(past, Err(Error::Argument));
    }

    /// An L-block (the boxes [0,2]×[0,1]×[0,1] and [0,1]×[1,2]×[0,1]): volume 3, centroid
    /// (5/6, 5/6, 1/2), ∫xy dV about it 7/4 − 3·(5/6)² = −1/3 and the other products 0, so
    /// its tensor's xy terms are +1/3 (the negated product) and the rest of it off the diagonal 0.
    #[test]
    fn an_l_block_tensor_holds_its_negated_product() {
        all_fixes();
        let a = make_box([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]).unwrap();
        let c = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 1.0]).unwrap();
        let l = crate::boolean::boolean(a, c, crate::BooleanOp::Union)
            .unwrap()
            .unwrap();
        let m = l.mass_properties(1e-8).unwrap();
        assert!((m.volume - 3.0).abs() < 1e-9, "{m:?}");
        assert!((m.products[2] + 1.0 / 3.0).abs() < 1e-8, "{m:?}");
        let t = m.inertia_tensor();
        assert!(
            (t[0][1] - 1.0 / 3.0).abs() < 1e-8 && (t[1][0] - 1.0 / 3.0).abs() < 1e-8,
            "{t:?}"
        );
        for (i, j) in [(0, 2), (2, 0), (1, 2), (2, 1)] {
            assert!(t[i][j].abs() < 1e-8, "{t:?}");
        }
        for (i, row) in t.iter().enumerate() {
            assert_eq!(row[i], m.moments[i], "{t:?}");
        }
    }

    /// The faces of `b` (in its kernel order `o`) whose surface `is` picks.
    fn faces_on(b: &Body, o: &Order, is: fn(&SurfaceKind) -> bool) -> Vec<usize> {
        let brep = b.lock();
        (0..o.faces.len())
            .filter(|&i| is(face::surface(&brep, o.faces[i]).unwrap().unwrap().kind()))
            .collect()
    }

    /// The faces of `b` (in its kernel order `o`) whose area centroid `at` picks.
    fn faces_at(b: &Body, o: &Order, at: impl Fn([f64; 3]) -> bool) -> Vec<usize> {
        (0..o.faces.len())
            .filter(|&i| at(b.face_centroid(o, i, 1e-8).unwrap().centroid))
            .collect()
    }

    fn close(cuts: &[f64], want: &[f64]) -> bool {
        cuts.len() == want.len() && cuts.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1e-9)
    }

    #[test]
    fn outline_cuts_of_a_sphere_with_a_hole_are_the_contour_s_closed_form_angles() {
        // a sphere of radius 5 less a cylinder of radius 1 about x = 3, y = 0: seen along y, its
        // contour is the circle x^2 + z^2 = 25 in y = 0, which the hole's rims cross where
        // x = 2 (z = +-sqrt 21) and x = 4 (z = +-3). The face set is the sphere's: its rim is the
        // hole's two rims; its seam, which lies on the contour, is on the sphere on both sides
        all_fixes();
        let sphere = crate::make_sphere([0.0, 0.0, 0.0], 5.0).unwrap();
        let hole = crate::make_cylinder([3.0, 0.0, -10.0], 1.0, 20.0).unwrap();
        let b = crate::boolean::boolean(sphere, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let o = kernel_order(&b);
        let contour = solidcore_record::brep::Curve::Circle {
            frame: solidcore_record::brep::Frame {
                origin: [0.0, 0.0, 0.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 0.0, 1.0],
            },
            radius: 5.0,
        };
        let turn = std::f64::consts::TAU;
        let cuts = b
            .outline_cuts(
                &o,
                &faces_on(&b, &o, |s| matches!(s, SurfaceKind::Sphere(_))),
                &contour,
                [0.0, turn],
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
            )
            .unwrap();
        // atan2(3, 4) and atan2(sqrt 21, 2)
        let (near, far) = (0.643_501_108_793_284_4, 1.159_279_480_727_408_5);
        assert!(
            close(&cuts, &[near, far, turn - far, turn - near]),
            "{cuts:?}"
        );
    }

    #[test]
    fn outline_cuts_of_a_hole_seen_off_axis_are_exact_inside_its_rims() {
        // the sphere with the hole above, seen along (7, -24, 0) / 25: its contour is the circle of
        // radius 5 in the plane of the z axis and d = (24, 7, 0) / 25, at angle t from d towards
        // +z. A point s along d is on the hole where s^2 - 6 s (24 / 25) + 8 = 0, so at
        // s = (72 -+ sqrt 184) / 25, and the hole's rims cut the contour at acos(s / 5) and at
        // their mirrors. They cross the contour's plane at the hole's angles 73.4 and 139.1
        // degrees, away from its seam and the sphere's (in y = 0): inside the rim edges, whose
        // curves the boolean traced
        all_fixes();
        let sphere = crate::make_sphere([0.0, 0.0, 0.0], 5.0).unwrap();
        let hole = crate::make_cylinder([3.0, 0.0, -10.0], 1.0, 20.0).unwrap();
        let b = crate::boolean::boolean(sphere, hole, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let o = kernel_order(&b);
        let contour = solidcore_record::brep::Curve::Circle {
            frame: solidcore_record::brep::Frame {
                origin: [0.0, 0.0, 0.0],
                x_axis: [0.96, 0.28, 0.0],
                y_axis: [0.0, 0.0, 1.0],
            },
            radius: 5.0,
        };
        let turn = std::f64::consts::TAU;
        let cuts = b
            .outline_cuts(
                &o,
                &faces_on(&b, &o, |s| matches!(s, SurfaceKind::Sphere(_))),
                &contour,
                [0.0, turn],
                [0.0, 0.0, 0.0],
                [0.28, -0.96, 0.0],
            )
            .unwrap();
        // acos((72 + sqrt 184) / 125) and acos((72 - sqrt 184) / 125)
        let (near, far) = (0.816_855_004_760_949_2, 1.084_355_294_332_124_4);
        assert!(
            close(&cuts, &[near, far, turn - far, turn - near]),
            "{cuts:?}"
        );
    }

    #[test]
    fn outline_cuts_of_a_cut_cone_keep_only_its_own_silhouette() {
        // a frustum of base radius 4 and top radius 1, 6 high: its apex would be at z = 8, and its
        // right silhouette seen along y runs from the apex to (4, 0, 0), x = 4 - z / 2. Less the
        // part past x = 2, its cut edge (a hyperbola) crosses that silhouette at (2, 0, 4), a
        // half of the way; the top circle meets it at (1, 0, 6), a quarter of the way. The face set
        // is the cone's; its seam lies on that silhouette and is on the cone on both sides
        all_fixes();
        let silhouette = solidcore_record::brep::Curve::Line {
            start: [0.0, 0.0, 8.0],
            end: [4.0, 0.0, 0.0],
        };
        // less the box from x = from_x, 10 wide
        let cut = |from_x: f64| {
            let cone = crate::make_cone([0.0, 0.0, 0.0], 4.0, 1.0, 6.0).unwrap();
            let past = make_box([from_x, -10.0, -1.0], [10.0, 20.0, 10.0]).unwrap();
            let b = crate::boolean::boolean(cone, past, crate::BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let o = kernel_order(&b);
            b.outline_cuts(
                &o,
                &faces_on(&b, &o, |s| matches!(s, SurfaceKind::Cone(_))),
                &silhouette,
                [0.0, 1.0],
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
            )
            .unwrap()
        };
        let cuts = cut(2.0);
        assert!(close(&cuts, &[0.25, 0.5]), "{cuts:?}");
        // less the part where x < -2 instead: its hyperbola crosses the mirror silhouette at
        // (-2, 0, 4), which is no cut of this one; the base circle's (4, 0, 0) is its end
        let other = cut(-12.0);
        assert!(close(&other, &[0.25, 1.0]), "{other:?}");
    }

    #[test]
    fn outline_cuts_at_a_vertex_cut_once() {
        // the unit box's front face, y = 0, and the line through (-1, 0, 0) and (2, 0, 0) in z = 0:
        // the face's bottom edge lies on it from (0, 0, 0) to (1, 0, 0), and its two upright edges
        // end at those corners; each corner is one cut, a third and two thirds along
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let o = kernel_order(&b);
        let line = solidcore_record::brep::Curve::Line {
            start: [-1.0, 0.0, 0.0],
            end: [2.0, 0.0, 0.0],
        };
        let cuts = b
            .outline_cuts(
                &o,
                &faces_at(&b, &o, |c| c[1].abs() <= 1e-9),
                &line,
                [0.0, 1.0],
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
            )
            .unwrap();
        assert!(close(&cuts, &[1.0 / 3.0, 2.0 / 3.0]), "{cuts:?}");
    }

    #[test]
    fn outline_cuts_keep_a_rim_where_the_faces_meet_smoothly() {
        // a hemisphere of radius 5 below z = 0 and a cylinder of radius 5 from z = 0 to 5 above it,
        // one revolved solid: they meet smoothly on the circle of radius 5 in z = 0. Seen along y,
        // the hemisphere's contour is the circle of radius 5 in y = 0, at angle t from -z towards
        // +x; that rim crosses it at (5, 0, 0) and (-5, 0, 0), t = pi / 2 and -pi / 2
        all_fixes();
        let arc = crate::sweep::Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, 1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: 0.0,
            end: std::f64::consts::FRAC_PI_2,
        };
        let line = |start: [f64; 3], end: [f64; 3]| crate::sweep::Curve::Line { start, end };
        let profile = [
            arc,
            line([0.0, 0.0, -5.0], [0.0, 0.0, 5.0]),
            line([0.0, 0.0, 5.0], [5.0, 0.0, 5.0]),
            line([5.0, 0.0, 5.0], [5.0, 0.0, 0.0]),
        ];
        let turn = std::f64::consts::TAU;
        let b = crate::sweep::revolve(&profile, [0.0; 3], [0.0, 0.0, 1.0], turn, true).unwrap();
        let o = kernel_order(&b);
        let below = faces_at(&b, &o, |c| c[2] < 0.0);
        assert_eq!(below.len(), 1, "{below:?}");
        let contour = solidcore_record::brep::Curve::Circle {
            frame: solidcore_record::brep::Frame {
                origin: [0.0, 0.0, 0.0],
                x_axis: [0.0, 0.0, -1.0],
                y_axis: [1.0, 0.0, 0.0],
            },
            radius: 5.0,
        };
        let half = std::f64::consts::PI;
        let cuts = b
            .outline_cuts(
                &o,
                &below,
                &contour,
                [-half, half],
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
            )
            .unwrap();
        let quarter = std::f64::consts::FRAC_PI_2;
        assert!(close(&cuts, &[-quarter, quarter]), "{cuts:?}");
    }

    #[test]
    fn outline_cuts_refuse_what_they_cannot_read() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let o = kernel_order(&b);
        let line = solidcore_record::brep::Curve::Line {
            start: [-1.0, 0.0, 0.0],
            end: [2.0, 0.0, 0.0],
        };
        let past = b.outline_cuts(
            &o,
            &[o.faces.len()],
            &line,
            [0.0, 1.0],
            [0.0; 3],
            [0.0, 0.0, 1.0],
        );
        assert!(matches!(past, Err(Error::Argument)), "{past:?}");
        for bad in [f64::NAN, f64::INFINITY] {
            let point = b.outline_cuts(
                &o,
                &[0],
                &line,
                [0.0, 1.0],
                [bad, 0.0, 0.0],
                [0.0, 0.0, 1.0],
            );
            assert!(matches!(point, Err(Error::Argument)), "{point:?}");
            let normal = b.outline_cuts(&o, &[0], &line, [0.0, 1.0], [0.0; 3], [0.0, bad, 1.0]);
            assert!(matches!(normal, Err(Error::Argument)), "{normal:?}");
        }
        // a normal of no direction is the kernel's refusal
        assert!(b
            .outline_cuts(&o, &[0], &line, [0.0, 1.0], [0.0; 3], [0.0; 3])
            .is_err());
    }

    #[test]
    fn adjacency_is_a_boxs_topology() {
        // a box: six faces of four edges, each edge between two faces and two corners
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
        let o = kernel_order(&b);
        let a = b.adjacency(&o).unwrap();
        assert_eq!(
            (
                a.face_edges.len(),
                a.edge_faces.len(),
                a.vertex_points.len()
            ),
            (6, 12, 8)
        );
        for (f, edges) in a.face_edges.iter().enumerate() {
            assert_eq!(edges.len(), 4, "face {f}");
            for &e in edges {
                assert!(a.edge_faces[e].contains(&f), "edge {e} of face {f}");
            }
        }
        for (e, faces) in a.edge_faces.iter().enumerate() {
            assert_eq!(faces.len(), 2, "edge {e}");
            let [s, t] = a.edge_vertices[e].unwrap();
            assert_ne!(s, t);
            // the corners are the box's
            for p in [a.vertex_points[s], a.vertex_points[t]] {
                assert!(
                    p.iter()
                        .zip([1.0, 2.0, 3.0])
                        .all(|(x, m)| *x == 0.0 || *x == m),
                    "{p:?}"
                );
            }
        }
        // an order that does not hold the body's edges
        let short = Order {
            edges: Vec::new(),
            ..o.clone()
        };
        assert_eq!(b.adjacency(&short), Err(Error::Argument));
    }

    /// An order with its lists reversed numbers every face, edge and vertex from the other
    /// end: the adjacency in it is the adjacency in the first order, renumbered.
    #[test]
    fn adjacency_follows_the_orders_numbering() {
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
        let o = kernel_order(&b);
        let a = b.adjacency(&o).unwrap();
        let mut r = o.clone();
        r.faces.reverse();
        r.edges.reverse();
        r.vertices.reverse();
        let ar = b.adjacency(&r).unwrap();
        let (nf, ne, nv) = (o.faces.len(), o.edges.len(), o.vertices.len());
        for f in 0..nf {
            let want: Vec<usize> = a.face_edges[nf - 1 - f]
                .iter()
                .map(|e| ne - 1 - e)
                .collect();
            assert_eq!(ar.face_edges[f], want, "face {f}");
        }
        for e in 0..ne {
            let want: Vec<usize> = a.edge_faces[ne - 1 - e]
                .iter()
                .map(|f| nf - 1 - f)
                .collect();
            assert_eq!(ar.edge_faces[e], want, "edge {e}");
            let want = a.edge_vertices[ne - 1 - e].map(|[s, t]| [nv - 1 - s, nv - 1 - t]);
            assert_eq!(ar.edge_vertices[e], want, "edge {e}");
        }
        for v in 0..nv {
            assert_eq!(
                ar.vertex_points[v],
                a.vertex_points[nv - 1 - v],
                "vertex {v}"
            );
        }
    }

    #[test]
    fn edge_samples_run_from_start_to_end() {
        // a box's edges are lines: the samples at 0 and 1 are its corners, the one at a half
        // its middle
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
        let o = kernel_order(&b);
        let a = b.adjacency(&o).unwrap();
        let samples = b.edge_samples(&o, &[0.0, 1.0, 0.5]).unwrap();
        assert_eq!(samples.len(), 12);
        let near = |p: [f64; 3], q: [f64; 3]| p.iter().zip(q).all(|(x, y)| (x - y).abs() <= 1e-12);
        for (e, s) in samples.iter().enumerate() {
            let [v0, v1] = a.edge_vertices[e].unwrap();
            assert_eq!(s.len(), 3, "edge {e}");
            assert!(near(s[0], a.vertex_points[v0]), "edge {e} start {:?}", s[0]);
            assert!(near(s[1], a.vertex_points[v1]), "edge {e} end {:?}", s[1]);
            assert!(near(s[2], b.edge_middle(&o, e).unwrap()), "edge {e} middle");
        }
        assert_eq!(b.edge_samples(&o, &[f64::NAN]), Err(Error::Argument));
        assert_eq!(
            b.edge_samples(&o, &[]).unwrap(),
            vec![Vec::<[f64; 3]>::new(); 12]
        );
    }

    #[test]
    fn face_loops_are_the_outer_loop_then_the_holes() {
        // the corpus's block 20 x 20 x 10 with a round hole through it: record face 0 (the top)
        // has an outer loop of edges 0-3 and a hole of edge 4; a box's top face has its four
        // edges and no hole
        let (b, o) =
            crate::test_corpus::operand("surfaces/cov-untrim-solid-top-face-copied-out", "b12");
        let loops = b.face_loops(&o, 0).unwrap();
        assert_eq!(loops.len(), 2, "{loops:?}");
        let mut outer = loops[0].clone();
        outer.sort_unstable();
        assert_eq!(outer, vec![0, 1, 2, 3]);
        assert_eq!(loops[1], vec![4]);
        assert_eq!(b.face_loops(&o, o.faces.len()), Err(Error::Argument));
        // each loop of the block's faces runs edge to edge: consecutive edges, the last and the
        // first included, share a vertex (a loop with a closed edge, a circle or a seam's
        // neighbours, is left out)
        let (record, ro) = b.to_record().unwrap();
        let ends = |e: usize| record.edges[e].vertices;
        for f in 0..ro.faces.len() {
            for l in b.face_loops(&ro, f).unwrap() {
                if l.len() < 2 || l.iter().any(|&e| ends(e)[0] == ends(e)[1]) {
                    continue;
                }
                for (i, &e) in l.iter().enumerate() {
                    let next = l[(i + 1) % l.len()];
                    let shared = ends(e).iter().any(|v| ends(next).contains(v));
                    assert!(
                        shared,
                        "face {f}: edges {e} and {next} of {l:?} do not meet"
                    );
                }
            }
        }
        all_fixes();
        let bx = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let bo = kernel_order(&bx);
        let top = faces_at(&bx, &bo, |c| (c[2] - 1.0).abs() <= 1e-9);
        let [top] = top.as_slice() else {
            panic!("{top:?}")
        };
        let loops = bx.face_loops(&bo, *top).unwrap();
        assert_eq!(loops.len(), 1, "{loops:?}");
        let mut edges = loops[0].clone();
        edges.sort_unstable();
        assert_eq!(edges, bx.rim_edges(&bo, &[*top]).unwrap());
        // an order that does not hold the face's edges
        let short = Order {
            edges: Vec::new(),
            ..bo.clone()
        };
        assert_eq!(bx.face_loops(&short, *top), Err(Error::Argument));
    }

    #[test]
    fn rim_edges_are_the_edges_with_the_set_on_one_side() {
        // a box's top face: its four edges, in record order; all six faces, and a whole sphere's
        // faces (whose seam has the sphere on both sides), close up and have none
        all_fixes();
        let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let o = kernel_order(&b);
        let top = faces_at(&b, &o, |c| (c[2] - 1.0).abs() <= 1e-9);
        let on_top: Vec<usize> = (0..o.edges.len())
            .filter(|&i| (b.edge_middle(&o, i).unwrap()[2] - 1.0).abs() <= 1e-9)
            .collect();
        assert_eq!(on_top.len(), 4, "{on_top:?}");
        assert_eq!(b.rim_edges(&o, &top), Ok(on_top));
        let all: Vec<usize> = (0..o.faces.len()).collect();
        assert_eq!(b.rim_edges(&o, &all), Ok(Vec::new()));
        assert_eq!(b.rim_edges(&o, &[o.faces.len()]), Err(Error::Argument));
        let ball = crate::make_sphere([0.0, 0.0, 0.0], 5.0).unwrap();
        let ball_order = kernel_order(&ball);
        let whole = faces_on(&ball, &ball_order, |s| matches!(s, SurfaceKind::Sphere(_)));
        assert_eq!(ball.rim_edges(&ball_order, &whole), Ok(Vec::new()));
    }

    #[test]
    fn curve_arc_length_and_2d_polyline_ops_wrappers_round_trip() {
        let line = solidcore_record::brep::Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [6.0, 8.0, 0.0],
        };
        let len = crate::curve::arc_length(&line, None).unwrap();
        assert!((len - 10.0).abs() < 1e-9, "{len}");
        let mid = crate::curve::point_at_arc_length(&line, None, false, 5.0).unwrap();
        assert!((mid.point[0] - 3.0).abs() < 1e-9 && (mid.point[1] - 4.0).abs() < 1e-9);
        let from_end = crate::curve::point_at_arc_length(&line, None, true, 2.0).unwrap();
        assert!((from_end.point[0] - 4.8).abs() < 1e-9 && (from_end.point[1] - 6.4).abs() < 1e-9);

        let poly = solidcore_record::brep::Curve::Polyline {
            points: vec![[0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 4.0, 0.0]],
        };
        let (total, samples) =
            crate::curve::samples_at_fractions(&poly, None, &[0.0, 0.5, 1.0]).unwrap();
        assert!((total - 7.0).abs() < 1e-9);
        assert_eq!(samples.len(), 3);
        assert!(
            (samples[1].point[0] - 3.0).abs() < 1e-6 && (samples[1].point[1] - 0.5).abs() < 1e-6
        );

        let b = polyline_2d_bounds(&[[1.0, 2.0], [4.0, -1.0]])
            .unwrap()
            .unwrap();
        assert_eq!(b, ([1.0, -1.0], [4.0, 2.0]));
        let (d, p) = polyline_2d_closest_point([2.0, 3.0], &[[0.0, 0.0], [4.0, 0.0]])
            .unwrap()
            .unwrap();
        assert!((d - 3.0).abs() < 1e-9 && (p[0] - 2.0).abs() < 1e-9);
        let cross =
            polyline_2d_crossings(&[[0.0, 0.0], [10.0, 0.0]], &[[5.0, -2.0], [5.0, 2.0]], 1e-6)
                .unwrap();
        assert_eq!(cross.len(), 1);
        assert!((cross[0][0] - 5.0).abs() < 1e-9 && cross[0][1].abs() < 1e-9);
        let lc = tangent_contact_line_circle_2d([0.0, 0.0], [10.0, 0.0], [4.0, 3.0], 3.0, 1e-6)
            .unwrap()
            .unwrap();
        assert!((lc[0] - 4.0).abs() < 1e-9 && lc[1].abs() < 1e-9);
        let cc = tangent_contact_circle_circle_2d([0.0, 0.0], 2.0, [5.0, 0.0], 3.0, 1e-6)
            .unwrap()
            .unwrap();
        assert!((cc[0] - 2.0).abs() < 1e-9 && cc[1].abs() < 1e-9);
    }

    #[test]
    fn turn_to_parallel_cases() {
        use core::f64::consts::PI;
        let z = [0.0, 0.0, 1.0];
        let x = [1.0, 0.0, 0.0];
        let ok = |l: [f64; 3], want: f64| {
            let got = turn_to_parallel(z, x, l).unwrap();
            assert!((got - want).abs() < 1e-12, "{l:?}: {got} vs {want}");
        };
        ok([0.0, 1.0, 0.0], 0.0);
        ok([1.0, 1.0, 0.0], -PI / 4.0);
        ok([1.0, 1.0, 5.0], -PI / 4.0);
        ok([1.0, 0.0, 0.0], PI / 2.0);
        assert_eq!(turn_to_parallel(z, x, z), Err(ParallelTurnError::AlongAxis));
        assert_eq!(
            turn_to_parallel(z, z, [0.0, 1.0, 0.0]),
            Err(ParallelTurnError::NotASide)
        );
        assert_eq!(
            turn_to_parallel(z, x, [f64::NAN, 0.0, 0.0]),
            Err(ParallelTurnError::NotALine)
        );
        assert_eq!(
            turn_to_parallel(z, x, [0.0; 3]),
            Err(ParallelTurnError::NotALine)
        );
    }
}
