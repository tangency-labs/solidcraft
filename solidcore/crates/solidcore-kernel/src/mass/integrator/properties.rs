//! Precise edge, face and B-rep properties and their `SM_API` query contracts.
//!
//! Upstream: `source/SMLib/src/SmEdge.cpp`, `source/SMLib/src/SmFace.cpp`,
//! `source/SMLib/src/SmBrep.cpp`, `source/SMLib/inc/SmTopoTypes.h`,
//! `source/SM_API/src/SmApiQueries.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`edge_properties`] | `SmEdge::ComputePreciseProperties` |
//! | [`face_properties`], [`boundary_properties`] | `SmFace::ComputePreciseProperties` |
//! | [`brep_properties`] | `SmBrep::ComputePreciseProperties` |
//! | [`MassPropertyBehavior`] | `SmMassPropertyBehavior` |
//! | [`edge_length`], [`face_area`], [`face_centroid`] | `SmApiEdgeComputeLength`, `SmApiFaceComputeArea`, `SmApiFaceComputeCentroid` |
//! | [`brep_area`], [`brep_volume`], [`brep_mass_properties`] | `SmApiBrepComputeArea`, `SmApiBrepComputeVolume`, `SmApiBrepComputeMassProperties` |
//! | [`brep_mass_properties_estimated`], [`MassPropertyRequest`], [`EstimatedMassProperties`], [`sheet_face`], [`brep_area_about`], [`estimate_accuracy`] | not upstream: the same computation with sheets' area, a no-material area centroid and centroidal moments (the SolidCraft fork's `smlib_brep_mass_properties`) |
//! | [`brep_mass_properties_estimated_prepared`], [`brep_area_about_prepared`], [`face_area_prepared`], [`face_centroid_prepared`], [`face_centroids_prepared`], [`missing_uv_trim`] | not upstream: the same computations on a B-rep read only, whose UV trim curves exist |
//!
//! Deviations: arena ids replace pointers, results replace output arguments; attribute
//! storage and object keys are supplied by the caller; the `_default` B-rep wrappers
//! use a local empty attribute store. Oriented trim construction,
//! B-rep enumeration, bounding boxes, and region classification remain calls into
//! their unported units. `boundary_properties` exposes the integration after trim
//! construction for callers already holding oriented trim curves. Nested integration
//! has a fixed two-level call structure, not input-driven recursion. Both levels split
//! at the surface's knots, as the SolidCraft fork's tangency-labs/smlib@08d9a14 does
//! (WR-494, #1435): upstream steps across them.
//! A volume-separating faceuse (WR-535) adds its volume only where it bounds a non void region and its area only
//! where the area behaviour selects it (tangency-labs/smlib@d2d9586).
//! The iso-u integrals start at the trims' lowest v, not at the face UV domain's
//! (WR-563, #1556).
//! A face whose trims span at least `MIN_BANDS` surface v knots is integrated in bands
//! between them (#14460): each trim piece's
//! iso-u integral starts at its own band's floor, and each band's full height under the
//! trims is integrated once along u between their crossings of its top line, so the cost
//! grows with the knot spans, where upstream's grows with their square.
//! Each band's full height is integrated by nested adaptive 7-point Gauss-Kronrod
//! quadrature (`kronrod_integrate`, bisection bounded at 48 levels and 100,000 pieces),
//! not by nested Runge-Kutta steps: a dense spline grid has a band cell per pair of knot
//! spans, and two Runge-Kutta steps a level cost 144 samples a cell at the least.
//! Every face's trim pieces, banded or not, are integrated the same way (#14460): the
//! outer rule runs along the trim piece and the inner one along each sample's iso-u line,
//! each level with its own bounds of 48 levels and 100,000 pieces (so the work is bounded
//! by their product), cancel polled in both, and no recursion. Neither level has a node
//! at a piece's end, so the WR-670 one-sided end evaluation (#2091) is not needed on this
//! path; every trim piece also ends at each crossing of its trim with a surface v knot
//! line, banded or not, as the outer integrand has a kink there (crossings found by sign
//! change between samples of each trim span, as `trim_curve_breaks` finds them).
//! On a plane evaluated without clamping and with no thickness, each iso-u integrand is a
//! polynomial of degree 3 at most in v, and along a straight trim the outer one of degree 4
//! at most: those levels take one 3-point Gauss piece each (`gauss3_integrate`, exact to
//! degree 5), no adaptive rule (tangency-labs/solidcore#3325).
//! An edge's tube area, volume and moments each have an error scale of their own size
//! (#2887): upstream's are `BIG_DOUBLE`, so only the edge's length was under error control.
//! Not upstream (#16735): `brep_properties` closes every volume-bounding face onto its
//! edges' curves and vertices (`gap_closure`: ruled strips from the trims' images to the
//! edge curves, and fans at the loop corners), so the faces bound one closed surface and
//! the volume and volume moments do not depend on the origin; upstream integrates each
//! face over its own trims, and the tolerant edges' gaps leak to first order in the
//! tolerance.
//! Not upstream (#40552): the area of a sphere's, cylinder's, cone's or torus's face is closed
//! onto its edges the same way ([`closes_area`]), by the strips' areas seen along the surface's
//! normal. A trim that is no straight line in the parameters is fitted, up to the edge's
//! tolerance beside the edge, and the area over the trims was off by the strip between them.
//! [`brep_mass_properties`] and [`brep_mass_properties_estimated`] (through
//! [`brep_properties_in_box`]) integrate about the middle of the body's exact box and
//! scale their errors by that box's size (#17361): the loose box upstream takes holds the
//! control points of every span of an edge's curve that the edge touches, so a short arc
//! of a circle of large radius puts it a quarter of that circle away, and the body's
//! first moments became large terms that cancel, under an error scale as large.
//! Not upstream: the `_prepared` forms read the B-rep only. They share the integration
//! with the forms that take it mutably (the trims are reached through a
//! [`QueryTopology`]: mutable, the missing ones are made as upstream; prepared, a missing
//! one is [`SolidError::PreparationRequired`] and nothing is made), so where every UV trim
//! curve exists the two give the same result, bit for bit. The surface continuation of
//! `Unclamped` is still toggled on the surface's own flags for the integration, through a
//! shared reference, and restored.
use super::{OdeIntegrator, OdeOptions};
use crate::curve::curve::Curve;
use crate::error::mass::MassFailure;
use crate::error::{ignored, Failure, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::attribute::{ids, AttributeStore, AttributeValue, ObjectKey};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::matrix::Matrix;
use crate::geom::tol::are_same;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQ, PI};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::{self as qbrep, BoundingBoxOptions, LazyBrep};
use crate::surface::procedural_blend::NetScope;
use crate::surface::surface::Surface;
use crate::topology::brep::mirror::transform_matrix;
use crate::topology::brep::p3::brep_copy;
use crate::topology::brep::p5::transform;
use crate::topology::face::p2::{
    surface_knots_inside, trim_curve_breaks, OdeIsoCurveLength, PrecisePropertyLayout, PPF_ALL,
    PPF_AREA, PPF_AREA_FIRST_MOMENTS,
};
use crate::topology::loopuse::QueryTopology;
use crate::topology::{
    edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, FaceuseId, RegionId, VertexId,
};
use crate::{EntityRef, Result, SolidError};

const OP: &str = "mass::integrator::properties";

/// A defect ([`MassFailure::Defect`]) with the status `SM_ERR` of the `SE(SM_ERR)` it
/// replaces.
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    Failure::new(OP, MassFailure::Defect { why }).into_error()
}

/// A defect ([`MassFailure::Defect`]) with the status `SM_ERR_NULL_POINTER` of the `NER` it
/// replaces.
#[track_caller]
fn null_defect(why: &'static str) -> SolidError {
    Failure::new(OP, MassFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// Why an evaluation returned fewer values than asked for.
const SHORT_EVALUATION: &str = "the curve's evaluation returned fewer values than asked for, \
                                though an evaluation that succeeds returns the point and each \
                                derivative asked for";
/// Why the closed boundary and the face's loops disagree.
const BOUNDARY_LOOPS: &str = "the face's closed boundary and its loops disagree, though the \
                              boundary is built from those loops, one edge use at a time";
/// The fewest surface v knots inside a face's trims for which the face is integrated in
/// bands between them (#14460).
const MIN_BANDS: usize = 12;

/// Surface/volume measures and the eight moment vectors of upstream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PreciseProperties {
    /// Surface area.
    pub area: f64,
    /// Enclosed/tube volume.
    pub volume: f64,
    /// Density-weighted volume (B-rep layer only).
    pub mass: f64,
    /// Area first, second, products, axial; then volume/mass equivalents.
    pub moments: [Vec3; 8],
}
/// Edge length and tube properties.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EdgeProperties {
    /// Curve length on the edge interval.
    pub length: f64,
    /// Tube properties; its last four vectors are geometric volume integrals.
    pub properties: PreciseProperties,
}
/// Controls of `SmMassPropertyBehavior`.
#[derive(Debug, Clone, Copy)]
pub struct MassPropertyBehavior {
    /// Default density, overridden by per-entity mass attributes.
    pub density: f64,
    /// Thickness of sheet faces.
    pub face_thickness: f64,
    /// Radius of wire-edge tubes.
    pub edge_radius: f64,
    /// Radius of isolated-vertex spheres.
    pub vertex_radius: f64,
    /// Area policy: exterior of solid (0), once per face (1), both uses (2).
    pub face_area: u32,
    /// Volume policy: solid regions (0), thickness only (1).
    pub face_volume: u32,
    /// Not upstream: whether each volume-bounding face is closed onto its edges' curves and
    /// vertices (#16735), as every measure is. Off only for [`brep_clearly_encloses_volume`],
    /// which still makes the UV trims the closure would, and then integrates by the 5-point
    /// rule ([`IsoLine::rough`]).
    pub close_gaps: bool,
}
impl Default for MassPropertyBehavior {
    fn default() -> Self {
        Self {
            density: 1.0,
            face_thickness: 0.0,
            edge_radius: 0.0,
            vertex_radius: 0.0,
            face_area: 0,
            face_volume: 0,
            close_gaps: true,
        }
    }
}
/// The session attribute store and the identities of topology records in it.
pub struct PropertyAttributes<'a> {
    /// Attribute storage.
    pub store: &'a AttributeStore,
    /// Converts an arena entity to its attribute identity.
    pub key_of: &'a dyn Fn(EntityRef) -> ObjectKey,
}
impl PropertyAttributes<'_> {
    fn mass_vector(&self, entity: EntityRef, default: Vec3) -> Result<Vec3> {
        let Some(h) = self
            .store
            .find_attribute((self.key_of)(entity), ids::MASS_PROPERTIES)
        else {
            return Ok(default);
        };
        match self
            .store
            .get(h)
            .map(crate::geom::attribute::Attribute::value)
        {
            Some(AttributeValue::Vector3d(v) | AttributeValue::Color(v)) => Ok(*v),
            _ => Err(SolidError::invalid_input(
                OP,
                "mass attribute is not a vector",
            )),
        }
    }
    fn has_mass(&self, entity: EntityRef) -> bool {
        self.store
            .find_attribute((self.key_of)(entity), ids::MASS_PROPERTIES)
            .is_some()
    }
}

/// `SmEdge::ComputePreciseProperties` on a live edge.
pub fn edge_properties(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    accuracy: f64,
    origin: Point3,
    radius: f64,
) -> Result<EdgeProperties> {
    let curve =
        edge::curve(b, e)?.ok_or_else(|| SolidError::mass(OP, MassFailure::EdgeWithoutCurve))?;
    curve_properties(k, curve, &edge::interval(b, e)?, accuracy, origin, radius)
}
/// The precise edge integration on an already-bound curve and interval.
///
/// Not upstream (#2887): each of the 27 components has an error scale of its own size,
/// so each is held to the accuracy asked, or the integration is refused. Upstream sets
/// the length's to a tenth of the approximate length `L` and every other to
/// `BIG_DOUBLE`: their steps were the length's and their accuracy whatever that gave.
/// Here, as the face's components (`boundary_properties`), a tenth of each measure: the
/// length `L`, the tube's area `2 pi r L` and volume `pi r^2 L`, and a moment of power
/// `n` its measure times `D^n`, where `D` is the start's distance from the origin of
/// computation plus `L`: every point is within its arc length of the start, so `D` is
/// the farthest point's distance or more, up to `L`'s estimate. A moment through zero is held to that size, not to its
/// own value. Without a cross-section (`r = 0`) the tube's integrands are zero and
/// their scales the integrator's floor.
pub fn curve_properties(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    accuracy: f64,
    origin: Point3,
    radius: f64,
) -> Result<EdgeProperties> {
    // the moment groups' powers of length: area static, second, products, axial, then
    // the same of the volume
    const POWERS: [i32; 8] = [1, 2, 2, 2, 1, 2, 2, 2];
    let eval = edge::OdeEdgeLength::new(curve, origin, radius);
    let approx = curve.approximate_length(k, interval, 10, false)?.0;
    let start = curve
        .evaluate(k, interval.min(), 0, false, false)?
        .first()
        .copied()
        .ok_or_else(|| null_defect(SHORT_EVALUATION))?;
    let reach = (start - origin).length() + approx;
    let length_scale = approx / 10.0;
    let area_scale = 2.0 * PI * radius.abs() * length_scale;
    let volume_scale = PI * radius * radius * length_scale;
    let mut y = [0.0; 27];
    let mut scale = [0.0; 27];
    let mut slots = scale.iter_mut();
    for (s, value) in slots.by_ref().zip([length_scale, area_scale, volume_scale]) {
        *s = value;
    }
    for (group, power) in POWERS.iter().enumerate() {
        let measure = if group < 4 { area_scale } else { volume_scale };
        let moment_scale = measure * det::powi(reach, *power);
        for s in slots.by_ref().take(3) {
            *s = moment_scale;
        }
    }
    let mut scratch = [0.0; 28];
    OdeIntegrator::default().integrate(
        &mut y,
        interval.min(),
        interval.max(),
        OdeOptions {
            accuracy,
            initial_step: (interval.max() - interval.min()) / 2.0,
            minimum_step: 0.0,
            scale: Some(&scale),
            quadrature: true,
            rounding: None,
            rate: None,
        },
        |t, _, dy| {
            eval.evaluate(k, t, &mut scratch)?;
            for (d, v) in dy.iter_mut().zip(scratch.iter().skip(1)) {
                *d = *v;
            }
            Ok(())
        },
    )?;
    let mut iter = y.into_iter();
    let length = iter.next().unwrap_or(0.0);
    let mut properties = PreciseProperties {
        area: iter.next().unwrap_or(0.0),
        volume: iter.next().unwrap_or(0.0),
        ..PreciseProperties::default()
    };
    for m in &mut properties.moments {
        *m = Vec3::new(
            iter.next().unwrap_or(0.0),
            iter.next().unwrap_or(0.0),
            iter.next().unwrap_or(0.0),
        );
    }
    Ok(EdgeProperties { length, properties })
}

/// `SmFace::CreateOrientedTrimBoundary(ctx, TRUE, TRUE, ..)` (unit `topology.face_p1`) on
/// the caller's B-rep: the UV trim curves it makes stay there, as upstream. The returned
/// curves' edge-use owners are not read here.
fn boundary(k: &Kernel, b: &mut QueryTopology<'_>, f: FaceId) -> Result<Vec<Curve>> {
    oriented_boundary(k, b, f).map(|t| t.curves)
}

/// [`boundary`] with the loops' curve counts and each curve's edge use (`None` for a UV
/// line filling a gap), for [`gap_closure`] (#16735).
fn oriented_boundary(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    f: FaceId,
) -> Result<crate::topology::face::p1::OrientedTrimBoundary> {
    let key_of = |e: EntityRef| crate::geom::object::ObjectRef {
        type_code: 0,
        key: ObjectKey(match e {
            EntityRef::Edgeuse(eu) => u64::from(eu.index()),
            _ => 0,
        }),
    };
    crate::topology::face::p1::oriented_trim_boundary_in(k, b, f, true, true, None, &key_of)
}

/// [`oriented_boundary`] with its loops closed ([`close_loops`]): the boundary
/// [`brep_properties`] integrates a face it closes over, and its closure starts from
/// (#16735).
fn closed_boundary(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    f: FaceId,
) -> Result<crate::topology::face::p1::OrientedTrimBoundary> {
    let mut trims = oriented_boundary(k, b, f)?;
    close_loops(k, &mut trims)?;
    Ok(trims)
}

/// Not upstream (#16735; adapted from #15946 by @bherbruck): the uv line from `a` to `z` as
/// a degree 1 B-spline on `[0, 1]`: a gap may be as short as a rounding, which a line's unit
/// direction cannot take (`Line::create_line_segment` refuses coincident ends).
fn gap_segment(a: Point3, z: Point3) -> Result<Curve> {
    use crate::nurbs::b_spline_curve::p1::{
        BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
    };
    BSplineCurve::create_canonical(&CanonicalData {
        dim: 2,
        degree: 1,
        control_points: &[a, z],
        form: BSplineCurveForm::default(),
        knot_multiplicities: &[2, 2],
        knots: &[0.0, 1.0],
        knot_type: KnotType::default(),
        weights: None,
        trim: None,
    })
    .map(Curve::from)
}

/// Not upstream (#16735; adapted from #15946 by @bherbruck): closes a trim boundary's loops
/// where `create_oriented_trim_boundary` leaves them open, in place. It fills a gap between a
/// curve's end and the next one's start with a uv line only past `|d|^2 > EFF_ZERO (1 + |p|)`
/// (a squared length against a length: gaps up to about `1e-6` stay open). An open loop
/// loses its gap's shadow down to the integration's base, an error of first order that
/// depends on the origin. Each gap within the test gets the uv line too; the loop counts
/// and the edge-use records (`None`, a gap line) take the lines in.
fn close_loops(
    k: &Kernel,
    trims: &mut crate::topology::face::p1::OrientedTrimBoundary,
) -> Result<()> {
    let recorded = trims.edgeuses.len() == trims.curves.len();
    let mut curves = Vec::new();
    let mut edgeuses = Vec::new();
    let mut loops = Vec::new();
    let mut start = 0;
    for &n in &trims.loops {
        let lp = trims.curves.get(start..start + n).ok_or_else(|| {
            defect(
                "the oriented trim boundary's loop counts add up to more curves than it \
                     holds, though it counts each loop as it adds the loop's curves",
            )
        })?;
        let mut count = n;
        for (i, c) in lp.iter().enumerate() {
            curves.push(c.clone());
            if recorded {
                edgeuses.push(trims.edgeuses.get(start + i).copied().flatten());
            }
            // (`lp` holds `c`, so it has a first curve)
            let next = lp.get(i + 1).or_else(|| lp.first()).unwrap_or(c);
            let end = c.evaluate_point(k, c.natural_interval().max())?;
            let first = next.evaluate_point(k, next.natural_interval().min())?;
            let d = first - end;
            if end != first && d.length_squared() <= EFF_ZERO * (1.0 + first.max_dimension()) {
                curves.push(gap_segment(end, first)?);
                if recorded {
                    edgeuses.push(None);
                }
                count += 1;
            }
        }
        loops.push(count);
        start += n;
    }
    trims.curves = curves;
    trims.edgeuses = if recorded { edgeuses } else { Vec::new() };
    trims.loops = loops;
    Ok(())
}

/// Not upstream (#16735; adapted from #15946 by @bherbruck): where a trim of `trims` may
/// leave the parameter box `[u0, u1] x [v0, v1]`, where its surface's evaluation clamps it:
/// `None` where every curve's control points are proved inside (their homogeneous
/// coordinates over their weights in rounded interval arithmetic), else the uv box of all
/// the curves' control points, `(u0, u1, v0, v1)`. A NURB curve with positive weights lies
/// in the convex hull of its control points, and a box is convex, so the curve lies in the
/// box when they do; the loops' closing uv lines are among the curves ([`close_loops`]). A
/// weight not proved positive, or a curve with no B-spline form, is taken as leaving, over
/// the whole parameter plane.
fn trims_past(
    trims: &[Curve],
    u: (f64, f64),
    v: (f64, f64),
) -> Result<Option<(f64, f64, f64, f64)>> {
    use crate::blend::fillet_section::certificate::NurbsCurve;
    use crate::blend::fillet_section::interval::Ivl;
    let everywhere = (
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
    );
    let mut hull = (u.0, u.1, v.0, v.1);
    let mut leaves = false;
    for c in trims {
        let Some(bs) = c.b_spline_base() else {
            return Ok(Some(everywhere));
        };
        let cn = NurbsCurve::of(bs)?;
        for p in cn.pw.chunks(4) {
            let &[xw, yw, _, w] = p else {
                return Ok(Some(everywhere));
            };
            if w.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                return Ok(Some(everywhere));
            }
            let (x, y) = (Ivl::from(xw) / Ivl::from(w), Ivl::from(yw) / Ivl::from(w));
            if x.lo < u.0 || x.hi > u.1 || y.lo < v.0 || y.hi > v.1 {
                leaves = true;
            }
            hull = (
                hull.0.min(x.lo),
                hull.1.max(x.hi),
                hull.2.min(y.lo),
                hull.3.max(y.hi),
            );
        }
    }
    Ok(leaves.then_some(hull))
}

/// Not upstream (#16735; adapted from #15946 by @bherbruck): a face's surface continued
/// past the domain its evaluation clamps to, for the face's integration and its closure
/// strips, where its trims may leave that domain and the continuation is certified;
/// restored when dropped, so on every path out (as upstream's `SmTemporaryChangeValue` on
/// `GetOutOfBoundsEnabled()`).
///
/// Clamped, a trim past the domain has the clamped point as its image but the domain
/// edge's partials as its derivative: the face's Green integral and the strips along that
/// trim then integrate different curves, and the closed surface leaks a first-order,
/// origin-dependent flux (the `stubs4-degenerate-brepForFillet2-e9-r0.5` fillet's wall, its
/// trim 3.3e-6 past `u = 1`). Continued, the trim's image is the continued surface's, the
/// one both integrate.
///
/// The flags toggled are the B-spline part's the evaluation reads: a plane's base (whose
/// `evaluate` clamps to its analytic domain unless out-of-bounds evaluation is on), a
/// B-spline, an analytic kind's NURB, a ball patch's or answering blend's net. Other kinds
/// are left clamped. The domain tested is the one the evaluation clamps to: a plane's
/// analytic domain, else the NURB's natural (knot) domain.
struct Unclamped<'a> {
    /// The surface toggled, with the two flags' values before.
    base: Option<(
        &'a crate::nurbs::b_spline_surface::BSplineSurface,
        bool,
        bool,
    )>,
}

impl<'a> Unclamped<'a> {
    /// Turns `surface`'s continuation on where `trims` may leave its domain and its
    /// continuation over the trims' box is certified: a plane, a non-rational NURB, or a
    /// rational one whose weights are proved positive over that box
    /// ([`continuation_certified`]). Otherwise nothing is toggled: the face stays clamped,
    /// as upstream integrates it.
    ///
    /// Both flags are captured and restored on their own: an out-of-bounds flag already on
    /// does not continue the face integration's evaluation, which clamps unless
    /// `continues_past_domain` is on too.
    ///
    /// Known limit: a face left clamped (a rational surface whose weights are not proved
    /// positive over the trims' box, a polynomial-form B-spline, or a kind with no
    /// B-spline part) whose trims leave its domain keeps the clamped integration's first-order,
    /// origin-dependent error, as on upstream: its trims' clamped images and the domain
    /// edge's partials describe different curves, and the strips built on the same images
    /// do not remove it. No bound for it is computed or reported.
    fn where_trims_may_leave(k: &Kernel, surface: &'a Surface, trims: &[Curve]) -> Result<Self> {
        use crate::surface::surface::SurfaceKind;
        let none = Self { base: None };
        let (base, domain) = match surface.kind() {
            SurfaceKind::Plane(plane) => (plane.base(), Some(plane.step_uv_domain())),
            SurfaceKind::BSpline(s) => (s, None),
            SurfaceKind::BallPatch(s) => (s.net(), None),
            SurfaceKind::ProceduralBlend(s) if s.net_answers(k) => (s.net(), None),
            SurfaceKind::Cone(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_) => (surface.analytic_base_with_nurb(k)?, None),
            _ => return Ok(none),
        };
        let domain = domain.unwrap_or_else(|| base.natural_uv_domain());
        let (u, v) = (
            (domain.u_min(), domain.u_max()),
            (domain.v_min(), domain.v_max()),
        );
        let Some(hull) = trims_past(trims, u, v)? else {
            return Ok(none);
        };
        // a plane is a bilinear, non-rational patch: its continuation is itself
        if !matches!(surface.kind(), SurfaceKind::Plane(_))
            && !continuation_certified(k, base, hull)?
        {
            return Ok(none);
        }
        let was = (
            base.is_out_of_bounds_enabled(),
            base.continues_past_domain(),
        );
        base.set_out_of_bounds_enabled_in_place(true);
        base.set_continues_past_domain_in_place(true);
        Ok(Self {
            base: Some((base, was.0, was.1)),
        })
    }
}

impl Drop for Unclamped<'_> {
    fn drop(&mut self) {
        if let Some((base, was_oob, was_cont)) = self.base {
            base.set_out_of_bounds_enabled_in_place(was_oob);
            base.set_continues_past_domain_in_place(was_cont);
        }
    }
}

/// The times a box is cut in halves along any path while [`continuation_certified`] proves
/// its weights, as [`crate::mass::enclosure`] cuts a trim's (2^16 parts).
const CERTIFY_CUTS: u32 = 16;

/// Not upstream (#16735; adapted from #15946 by @bherbruck): whether `base`'s continuation
/// over the uv box `hull` (`(u0, u1, v0, v1)`) is certified: non-rational (every weight 1),
/// or its weights proved positive over the box as the enclosure proves them
/// (`mass::enclosure::partials_over`), the box cut in halves where that is too coarse,
/// along the side longer against the domain's, at most [`CERTIFY_CUTS`] times along any
/// path. Cancellation is polled once per box.
///
/// # Errors
///
/// Those of the enclosure, and [`SolidError::Cancelled`] when `k` is cancelled.
fn continuation_certified(
    k: &Kernel,
    base: &crate::nurbs::b_spline_surface::BSplineSurface,
    hull: (f64, f64, f64, f64),
) -> Result<bool> {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::blend::fillet_section::station::Nurbs;
    use crate::mass::enclosure::partials_over;
    let cn = Nurbs::of(base)?;
    if cn.pw.chunks(4).all(|p| p.get(3) == Some(&1.0)) {
        return Ok(true);
    }
    let (u0, u1, v0, v1) = hull;
    if !(u0.is_finite() && u1.is_finite() && v0.is_finite() && v1.is_finite()) {
        return Ok(false);
    }
    let proved = |a: f64, b: f64, c: f64, d: f64| -> Result<bool> {
        match partials_over(&cn, Ivl::new(a, b), Ivl::new(c, d), 0) {
            Ok(p) => Ok(p.is_some()),
            Err(SolidError::Unsupported { .. }) => Ok(false),
            Err(e) => Err(e),
        }
    };
    let domain = base.natural_uv_domain();
    let (du, dv) = (
        domain.u_max() - domain.u_min(),
        domain.v_max() - domain.v_min(),
    );
    let mut stack = vec![(u0, u1, v0, v1, 0u32)];
    while let Some((a, b, c, d, cuts)) = stack.pop() {
        k.check_cancelled(OP)?;
        if proved(a, b, c, d)? {
            continue;
        }
        let (um, vm) = (0.5 * (a + b), 0.5 * (c + d));
        if cuts >= CERTIFY_CUTS || !proved(um, um, vm, vm)? {
            return Ok(false);
        }
        let (cut_u, cut_v) = (a < um && um < b, c < vm && vm < d);
        if cut_u && (!cut_v || (b - a) * dv >= (d - c) * du) {
            stack.push((um, b, c, d, cuts + 1));
            stack.push((a, um, c, d, cuts + 1));
        } else if cut_v {
            stack.push((a, b, vm, d, cuts + 1));
            stack.push((a, b, c, vm, cuts + 1));
        } else {
            return Ok(false);
        }
    }
    Ok(true)
}
/// `SmFace::ComputePreciseProperties`; the default property mask is `PPF_ALL`. Missing UV
/// trim curves of the face are made on `b`, after the arguments are checked: a non-finite
/// `accuracy` or an invalid mask is [`SolidError::InvalidInput`], as in
/// [`boundary_properties`].
pub fn face_properties(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    orientation: OrientType,
    accuracy: f64,
    origin: Point3,
    estimated_area: f64,
    thickness: f64,
    flags: u64,
) -> Result<PreciseProperties> {
    face_properties_in(
        k,
        &mut QueryTopology::Mutable(b.into()),
        f,
        orientation,
        accuracy,
        origin,
        estimated_area,
        thickness,
        flags,
        false,
        false,
    )
}

/// [`face_properties`], or with `closed` as [`brep_properties`] integrates the faces it
/// closes (#16735): over the loops closed ([`closed_boundary`]), on the surface continued
/// past the domain its evaluation clamps to where its trims leave it and the continuation
/// is certified ([`Unclamped`]). With `rough`, by [`rough_volume`]'s rule.
#[allow(clippy::too_many_arguments)] // face_properties' inputs and the scope
fn face_properties_in(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    f: FaceId,
    orientation: OrientType,
    accuracy: f64,
    origin: Point3,
    estimated_area: f64,
    thickness: f64,
    flags: u64,
    closed: bool,
    rough: bool,
) -> Result<PreciseProperties> {
    valid_flags(flags)?;
    valid_accuracy(accuracy)?;
    let mut trims = if closed {
        closed_boundary(k, b, f)?.curves
    } else {
        boundary(k, b, f)?
    };
    let shift = match b.face(f)?.surface.as_ref() {
        Some(surface) => period_shift(surface, &trims)?,
        None => None,
    };
    if let Some(shift) = shift {
        for c in &mut trims {
            shifted(k, c, &shift)?;
        }
    }
    let fbox = face_box(k, b, f)?;
    let surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceWithoutSurface))?;
    let mut domain = b.face(f)?.uv_domain;
    // a plane whose trims lie far out in its domain: integrated where they are near its
    // uv origin (#38453)
    let near = near_plane(surface, &trims)?;
    let surface = match &near {
        Some((by, plane)) => {
            for c in &mut trims {
                shifted(k, c, by)?;
            }
            let o = by.origin();
            domain = Extent2d::from_bounds(
                domain.u_min() + o.x,
                domain.v_min() + o.y,
                domain.u_max() + o.x,
                domain.v_max() + o.y,
            );
            plane
        }
        None => surface,
    };
    // set for the integration alone (after the face's box, which may fill the surface's
    // caches), and restored when the guard drops, on every path
    let _unclamped = if closed {
        Some(Unclamped::where_trims_may_leave(k, surface, &trims)?)
    } else {
        None
    };
    boundary_properties_by(
        k,
        surface,
        &trims,
        &domain,
        &fbox,
        orientation,
        accuracy,
        origin,
        estimated_area,
        thickness,
        flags,
        rough,
    )
}
/// The box `(low, high)` of the control points of `trims`, which holds every trim: `None`
/// where a trim is not a B-spline or has a weight that is not positive.
fn trims_control_box(trims: &[Curve]) -> Result<Option<([f64; 2], [f64; 2])>> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for c in trims {
        let Some(bs) = c.b_spline_base() else {
            return Ok(None);
        };
        let cn = crate::blend::fillet_section::certificate::NurbsCurve::of(bs)?;
        for p in cn.pw.chunks(4) {
            let &[xw, yw, _, w] = p else {
                return Ok(None);
            };
            if w.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                return Ok(None);
            }
            for (d, x) in [xw / w, yw / w].into_iter().enumerate() {
                if let (Some(l), Some(h)) = (lo.get_mut(d), hi.get_mut(d)) {
                    *l = l.min(x);
                    *h = h.max(x);
                }
            }
        }
    }
    Ok(Some((lo, hi)))
}

/// Not upstream: the move by whole periods that puts a face's `trims` onto its B-spline
/// surface's knot range along a direction it closes in, where their control points' box lies a
/// whole period or more off it (a face whose trims a builder left a period round); `None` where
/// none is needed or none puts them all on it. The surface is the same there, but the integral
/// over trims off the range is taken on its clamped or continued evaluation, which is not: the
/// face's integration and its closure ([`gap_closure`]) both run on the trims moved
/// ([`shifted`]).
///
/// The move is the one that puts the box's low end on the range, taken only where it puts the
/// whole box there (to a billionth of the period): a trim lies within its control points' box
/// (positive weights), so then every trim does. Trims across the seam, or a box wider than the
/// range, are left where they are. The direction must close exactly ([`closes_exactly`]).
fn period_shift(surface: &Surface, trims: &[Curve]) -> Result<Option<Axis2Placement>> {
    use crate::surface::surface::SurfaceKind;
    let SurfaceKind::BSpline(base) = surface.kind() else {
        return Ok(None);
    };
    let domain = base.natural_uv_domain();
    let Some((lo, hi)) = trims_control_box(trims)? else {
        return Ok(None);
    };
    let mut shift = Vec3::new(0.0, 0.0, 0.0);
    let ranges = [
        (domain.u_min(), domain.u_max(), SurfParamType::U),
        (domain.v_min(), domain.v_max(), SurfParamType::V),
    ];
    for (d, (a, z, dir)) in ranges.into_iter().enumerate() {
        let (Some(&l), Some(&h)) = (lo.get(d), hi.get(d)) else {
            continue;
        };
        let period = z - a;
        if !(period > 0.0 && period.is_finite() && l.is_finite() && h.is_finite()) {
            continue;
        }
        let slack = 1e-9 * period;
        let by = -((l - a + slack) / period).floor() * period;
        if by == 0.0 || !(l + by >= a - slack && h + by <= z + slack) {
            continue;
        }
        if !closes_exactly(base, dir)? {
            continue;
        }
        if d == 0 {
            shift.x = by;
        } else {
            shift.y = by;
        }
    }
    if shift.x == 0.0 && shift.y == 0.0 {
        return Ok(None);
    }
    Ok(Some(Axis2Placement::new(
        Point3::new(shift.x, shift.y, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    )))
}

/// Not upstream: whether a clamped B-spline surface closes along `dir`, decided on its control
/// data: its first and last control rows across `dir` are the same Euclidean points (to
/// `1000 ε (1 + |P|)`, the rounding of their division by a weight) with weights in one ratio, so
/// its two boundary curves there are one curve to that rounding at every parameter (each point a
/// convex combination of its row's with the same coefficients). Knots not clamped at both ends,
/// or no NURBS form, are not shown closed.
fn closes_exactly(
    base: &crate::nurbs::b_spline_surface::BSplineSurface,
    dir: SurfParamType,
) -> Result<bool> {
    let c = base.canonical()?;
    let count = |m: &[usize], p: usize| m.iter().sum::<usize>().checked_sub(p + 1);
    let (Some(nu), Some(nv)) = (
        count(&c.u_multiplicities, c.u_degree),
        count(&c.v_multiplicities, c.v_degree),
    ) else {
        return Ok(false);
    };
    let clamped = |m: &[usize], p: usize| {
        m.first().is_some_and(|x| *x == p + 1) && m.last().is_some_and(|x| *x == p + 1)
    };
    let along_u = dir == SurfParamType::U;
    let (mults, degree) = if along_u {
        (&c.u_multiplicities, c.u_degree)
    } else {
        (&c.v_multiplicities, c.v_degree)
    };
    if !clamped(mults, degree) || nu == 0 || nv == 0 || c.control_points.len() != nu * nv {
        return Ok(false);
    }
    // Control point (i along u, j along v) is `i * nv + j`; the rows across `dir` are its ends.
    let pairs: Vec<(usize, usize)> = if along_u {
        (0..nv).map(|j| (j, (nu - 1) * nv + j)).collect()
    } else {
        (0..nu).map(|i| (i * nv, i * nv + nv - 1)).collect()
    };
    let mut ratio: Option<f64> = None;
    for (s, e) in pairs {
        let (Some(p), Some(q)) = (c.control_points.get(s), c.control_points.get(e)) else {
            return Ok(false);
        };
        let size = 1.0 + p.x.abs().max(p.y.abs()).max(p.z.abs());
        let gap = (p.x - q.x)
            .abs()
            .max((p.y - q.y).abs())
            .max((p.z - q.z).abs());
        if gap.partial_cmp(&(1000.0 * f64::EPSILON * size)) != Some(core::cmp::Ordering::Less) {
            return Ok(false);
        }
        if !c.weights.is_empty() {
            let (Some(&ws), Some(&we)) = (c.weights.get(s), c.weights.get(e)) else {
                return Ok(false);
            };
            let positive = |w: f64| w.partial_cmp(&0.0) == Some(core::cmp::Ordering::Greater);
            if !(positive(ws) && positive(we)) {
                return Ok(false);
            }
            let r = we / ws;
            match ratio {
                None => ratio = Some(r),
                Some(r0) if (r - r0).abs() <= 1e-12 * r0.max(r) => {}
                Some(_) => return Ok(false),
            }
        }
    }
    Ok(true)
}

/// How far, in multiples of the size of its trims' box, a plane face's trims may lie from
/// its uv origin before [`face_properties_in`] integrates it on the plane moved to them
/// ([`near_plane`]): [`FAR_SIZES`], for the reason a body is moved to the world origin there.
///
/// A trim point at uv distance `d` from the origin is rounded to about `EPSILON * d`, and so
/// is the iso-u integral up to it, while the error each piece of the integral along the trim
/// is held to scales with the face's own size. A disc 3e-5 across in the middle of the
/// 79322-wide domain of a block's face (#38453) has trim points rounded to 7.3e-12, a
/// quarter of a millionth of the disc: the integral along its trim is no more exact than
/// that, a few hundred times what the step control asks of a piece at the finest accuracy
/// (1e-9), and the pieces are halved until there are too many of them (status 1022),
/// wherever the body is: moving it to the world origin moves no uv.
const NEAR_PLANE_SIZES: f64 = FAR_SIZES;

/// Not upstream (#38453): for a plane face whose `trims` lie more than [`NEAR_PLANE_SIZES`] of
/// their box's size from its uv origin, the move of the trims that puts their box's middle on
/// it (for [`shifted`]) and the same plane parametrised from there: its origin the point at
/// that middle, its axes and scales the same (its placement copied), its analytic domain moved
/// with the trims and its evaluation flags kept. Every trim point and iso-u integral is then as exact, relative to the
/// face, as on a face near the origin. `None` for any other surface, trims near enough, or a
/// trim that is not a B-spline with positive weights or does not move by itself
/// ([`Curve::transforms_by_itself`]).
///
/// The box is that of the trims' control points ([`trims_control_box`]). The moved trims are the same curves: their control points lie within a factor of two of
/// the middle (the box is far narrower than its distance from the origin), so each
/// subtraction of it is exact. The new origin is rounded once, to the precision of a point
/// at the middle, as every point of the face was before: the face moves by that rounding as
/// a whole, not at each sample.
fn near_plane(surface: &Surface, trims: &[Curve]) -> Result<Option<(Axis2Placement, Surface)>> {
    use crate::surface::plane::Plane;
    use crate::surface::surface::SurfaceKind;
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    if trims.is_empty() || !trims.iter().all(Curve::transforms_by_itself) {
        return Ok(None);
    }
    let Some(([u0, v0], [u1, v1])) = trims_control_box(trims)? else {
        return Ok(None);
    };
    let size = (u1 - u0).max(v1 - v0);
    let (u, v) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
    let reach = u.abs().max(v.abs());
    if !(size.is_finite() && reach.is_finite() && size > 0.0 && reach > NEAR_PLANE_SIZES * size) {
        return Ok(None);
    }
    let base = plane.base();
    let domain = plane.step_uv_domain();
    let mut position = *plane.position();
    position.set_origin(plane.evaluate_point_fast(crate::math::Point2::new(u, v)));
    let mut moved = Plane::from_stored(
        position,
        plane.uv_scale(),
        Extent2d::from_bounds(
            domain.u_min() - u,
            domain.v_min() - v,
            domain.u_max() - u,
            domain.v_max() - v,
        ),
        crate::nurbs::b_spline_surface::BSplineSurface::new(),
    );
    moved.set_out_of_bounds_enabled(base.is_out_of_bounds_enabled());
    moved
        .base()
        .set_continues_past_domain_in_place(base.continues_past_domain());
    let by = Axis2Placement::new(
        Point3::new(-u, -v, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    );
    Ok(Some((by, Surface::from(moved))))
}

/// A 2D trim moved by a [`period_shift`] or a [`near_plane`].
fn shifted(k: &Kernel, c: &mut Curve, by: &Axis2Placement) -> Result<()> {
    c.transform(k, by, None)?;
    c.convert_to_2d(k)
}

/// The lowest v of the union of the trims' bounding boxes (as
/// `CalculateUVDomainFromUVTrimCurves` builds the trim domain), no lower than the face's
/// UV domain; the domain's lowest v without trims. Also the union's highest v (the lowest
/// without trims).
fn trims_v_range(k: &Kernel, trims: &[Curve], domain: &Extent2d) -> Result<(f64, f64)> {
    use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
    let req = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let mut base = BIG_DOUBLE;
    let mut top = -BIG_DOUBLE;
    for trim in trims {
        let bbox = trim
            .calculate_bounding_box(k, &trim.natural_interval(), req, true)?
            .normal
            .ok_or_else(|| {
                defect(
                    "the trim's bounding box came back without the axis-aligned box, though \
                     that box is computed whenever it is asked for",
                )
            })?;
        let v = bbox.min().y;
        if v < base {
            base = v;
        }
        let v = bbox.max().y;
        if v > top {
            top = v;
        }
    }
    let min_v = domain.min().y;
    let base = if trims.is_empty() || base < min_v {
        min_v
    } else {
        base
    };
    Ok((base, if top > base { top } else { base }))
}
/// Whether the integrator takes no step from `a` to `b` (as [`trim_curve_breaks`] merges
/// such breaks): their ends `SM_ARE_SAME`, or the first step of half the span
/// `SM_ARE_SAME` as `SM_EFF_ZERO` or below it.
fn unsteppable(a: f64, b: f64) -> bool {
    are_same(a, b) || are_same(0.5 * (b - a), EFF_ZERO) || 0.5 * (b - a) < EFF_ZERO
}
/// The surface lines of one face's iso-u integrals and how tightly each is integrated:
/// the inner level of the trim pieces' integral.
struct IsoLine<'a> {
    surface: &'a Surface,
    origin: Point3,
    thickness: f64,
    layout: &'a PrecisePropertyLayout,
    /// the inner integrals' accuracy (`SmODEAreaIFEO::m_dIsoCurveAccuracy`)
    accuracy: f64,
    /// the components' error scales
    scale: &'a [f64],
    /// whether every iso-u integrand is a polynomial of degree 3 at most in v
    /// ([`polynomial_iso_lines`]), integrated by one 3-point Gauss piece ([`gauss3_integrate`])
    polynomial: bool,
    /// the v range over which every iso-u line is straight between the surface's v knots
    /// ([`straight_iso_lines`]), each piece then read off its two ends
    straight_v: Option<(f64, f64)>,
    /// whether both levels take the 5-point rule ([`rough_volume`]'s, whose accuracy one
    /// piece of it meets on nearly every span), its estimate held to [`ROUGH_ESTIMATE`]
    rough: bool,
}

/// [`kronrod_integrate_with`] by the 5-point rule ([`KRONROD5_NODES`]).
const KRONROD5: KronrodRule = (&KRONROD5_NODES, &KRONROD5_WEIGHTS, &GAUSS2_WEIGHTS);

impl<'a> IsoLine<'a> {
    /// The integrand up the iso-u line at `u` over its piece `v0..v1`, which has no v knot
    /// of the surface inside it.
    fn piece(&self, k: &'a Kernel, u: f64, v0: f64, v1: f64) -> Result<OdeIsoCurveLength<'a>> {
        let (surface, layout) = (self.surface, self.layout);
        let eval = OdeIsoCurveLength::new(k, surface, u, self.origin, self.thickness, layout);
        match self.straight_v {
            Some((lo, hi)) if lo <= v0 && v0 < v1 && v1 <= hi => eval.with_straight_piece(v0, v1),
            _ => Ok(eval),
        }
    }
}

/// Not upstream: the v range over which `surface`'s iso-u lines are straight between its v
/// knots, as the face integrand evaluates them, `S_u` being linear in v there too; `None`
/// where that is not known, or the face has a `thickness` (its integrand reads the offset
/// surfaces).
///
/// It is so where the surface's NURB has degree 1 in v and each row of its control net along
/// v carries one weight (cylinders, cones, extrusions, ruled thread flanks): the rational
/// form's denominator `sum N_i(u) w_i` is then a function of u alone, and the numerator,
/// linear in v, stays linear divided by it. The same holds for the u derivative of both.
///
/// The evaluation clamps a v outside the natural domain unless the surface is continued
/// past it ([`Unclamped`]), so the range is that domain, or every v when it is continued.
fn straight_iso_lines(k: &Kernel, surface: &Surface, thickness: f64) -> Result<Option<(f64, f64)>> {
    use crate::nurbs::b_spline_surface::BSplineSurfaceForm;
    use crate::surface::surface::SurfaceKind;
    // (written so a NaN thickness is not taken as none)
    if thickness.partial_cmp(&EFF_ZERO) != Some(core::cmp::Ordering::Less) {
        return Ok(None);
    }
    let base = match surface.kind() {
        SurfaceKind::BSpline(s) => s,
        SurfaceKind::Cone(_)
        | SurfaceKind::SurfOfRevolution(_)
        | SurfaceKind::SurfOfExtrusion(_) => surface.analytic_base_with_nurb(k)?,
        _ => return Ok(None),
    };
    let Some(net) = base.gw_nurb() else {
        return Ok(None);
    };
    let one_weight = |row: &[crate::nurbs::math::CPoint]| {
        row.first()
            .is_some_and(|a| row.iter().all(|c| c.w.to_bits() == a.w.to_bits()))
    };
    if net.q() != 1 || base.form() == BSplineSurfaceForm::Polynomial || !net.rows().all(one_weight)
    {
        return Ok(None);
    }
    if base.continues_past_domain() {
        return Ok(Some((f64::NEG_INFINITY, f64::INFINITY)));
    }
    let domain = base.natural_uv_domain();
    Ok(Some((domain.v_min(), domain.v_max())))
}

/// Not upstream (tangency-labs/solidcore#3325): whether every iso-u integrand of a face on
/// `surface` with `trims` (their lowest v `base_v`) and `thickness` is a polynomial of degree
/// 3 at most in v, and its integral from `base_v` one of degree 4 at most in `(u, v)`.
///
/// It is where the surface is a plane evaluated without clamping and the face has no
/// thickness. A plane's point `O + u su X + v sv Y` is affine in `(u, v)`, its partials
/// `su X` and `sv Y` constant, and so is the area element `|S_u x S_v|` and the unit normal.
/// [`OdeIsoCurveLength`]'s components without thickness are then the area element times a
/// polynomial of the point of degree 2 at most (the area and its first and second moments),
/// or the volume element `z n_z |S_u x S_v|`, of degree 1, times one of degree 2 at most (the
/// volume and its first and second moments): degree 3 at most in v, and in `(u, v)`.
///
/// The plane's evaluation clamps a point outside its analytic domain unless out-of-bounds
/// evaluation is on; clamped, the point is not affine. So either that flag is on, or every
/// point read lies in the domain: the trims' control points proved inside it
/// ([`trims_past`]; a straight or curved trim with positive weights lies in their convex
/// hull) and `base_v` in its v range, so each iso-u segment, from `(u, base_v)` or from a
/// band floor (a v knot between `base_v` and the trims' highest v) to a trim point `(u, v)`,
/// lies in it too. Trims whose control points cannot be read are not proved inside. A thick
/// face's offset surfaces and every other kind of surface keep the adaptive rules.
fn polynomial_iso_lines(surface: &Surface, trims: &[Curve], base_v: f64, thickness: f64) -> bool {
    use crate::surface::surface::SurfaceKind;
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return false;
    };
    // (written so a NaN thickness is not taken as none)
    if thickness.partial_cmp(&EFF_ZERO) != Some(core::cmp::Ordering::Less) {
        return false;
    }
    if plane.is_out_of_bounds_enabled() {
        return true;
    }
    let domain = plane.step_uv_domain();
    let (u, v) = (
        (domain.u_min(), domain.u_max()),
        (domain.v_min(), domain.v_max()),
    );
    v.0 <= base_v && base_v <= v.1 && matches!(trims_past(trims, u, v), Ok(None))
}

/// Whether `trim` is a non-rational curve of degree 1: affine in its parameter between its
/// knots, where its pieces break ([`trim_curve_breaks`]). A curve whose degree or weights
/// cannot be read is not.
fn straight(trim: &Curve) -> bool {
    matches!(trim.degree(), Ok(1)) && matches!(trim.is_rational(), Ok(false))
}

/// The trim pieces' integrand at `t` on `trim` into `dy` (`SmODEAreaIFEO::Evaluate`):
/// the iso-u integral at the trim point `(u, v)` from `v = base` to `v`, times the trim's
/// `-du/dt`. Zero, without the iso-u integral, where `du/dt` is exactly zero or the trim
/// point is on its base (`v = base`: a zero-width iso-u integral). The iso-u
/// integral is taken by [`kronrod15_integrate`] (by [`gauss3_integrate`] where
/// `iso.polynomial`) piece by piece between the surface's v knots
/// between `base` and `v` (WR-494), at `iso.accuracy`; one running down (a trim point
/// below its base) is the negated integral up. `scratch` holds the iso integrand's
/// values.
///
/// Not upstream: upstream integrates both levels by Runge-Kutta (`SmODEAreaIFEO`'s inner
/// `SmRungeKuttaODEIntegrate`), and leaves `dy` as it was where `|du/dt| <= SM_EFF_ZERO`
/// (see [`OdeArea::evaluate`](crate::topology::face::p2::OdeArea::evaluate)).
///
/// # Errors
///
/// Those of the trim's evaluation (and a non-finite trim point or tangent), of
/// [`surface_knots_inside`] and of the inner integration.
fn trim_integrand(
    k: &Kernel,
    iso: &IsoLine<'_>,
    trim: &Curve,
    base: f64,
    t: f64,
    scratch: &mut [f64],
    dy: &mut [f64],
) -> Result<()> {
    let pv = trim.evaluate(k, t, 1, true, true)?;
    let (Some(p0), Some(p1)) = (pv.first().copied(), pv.get(1).copied()) else {
        return Err(defect(SHORT_EVALUATION));
    };
    // a non-finite trim point would bisect to the depth bound and fail as step control
    if !(p0.x.is_finite() && p0.y.is_finite() && p1.x.is_finite()) {
        return Err(SolidError::mass(OP, MassFailure::TrimNotFinite));
    }
    dy.fill(0.0);
    if p1.x == 0.0 {
        return Ok(());
    }
    let (lo, hi, sign) = if p0.y >= base {
        (base, p0.y, 1.0)
    } else {
        (p0.y, base, -1.0)
    };
    // (a trim point on its base: a zero-width iso-u integral, nothing to evaluate)
    if lo == hi {
        return Ok(());
    }
    let mut v0 = lo;
    // the 15-point rule: an iso-u line up a smooth surface that is no polynomial (a sphere's
    // rational form, a cylinder's quarter turn) takes the 7-point rule's pieces about as
    // often as upstream's Runge-Kutta steps; the 15-point rule, exact to degree 22, a fifth
    // of the evaluations on a sphere at the app's accuracy. A polynomial line of degree 3 at
    // most (a plane's, `polynomial_iso_lines`), or of degree 4 up a cylinder or a cone, one
    // 3-point Gauss piece, exact to degree 5.
    for v1 in surface_knots_inside(k, iso.surface, SurfParamType::V, lo, hi)?
        .into_iter()
        .chain(core::iter::once(hi))
    {
        let line = iso.piece(k, p0.x, v0, v1)?;
        let span = line.knot_span(0.5 * (v0 + v1));
        let eval = line.with_knot_span(span.as_ref());
        let mut integrand = |v: f64, g: &mut [f64]| -> Result<()> {
            eval.evaluate(v, scratch)?;
            for (d, x) in g.iter_mut().zip(scratch.iter().skip(1)) {
                *d = *x;
            }
            Ok(())
        };
        if iso.polynomial || eval.is_polynomial() {
            gauss3_integrate(k, (v0, v1), dy, &mut integrand)?;
        } else if iso.rough {
            let ab = (v0, v1);
            let (accuracy, scale) = (iso.accuracy, iso.scale);
            kronrod_integrate_with(KRONROD5, k, ab, accuracy, scale, dy, &mut integrand)?;
        } else {
            kronrod15_integrate(k, v0, v1, iso.accuracy, iso.scale, dy, &mut integrand)?;
        }
        v0 = v1;
    }
    for d in dy.iter_mut() {
        // (* -1.0: an exact negation)
        *d = -(*d * p1.x) * sign;
    }
    Ok(())
}
/// The 7-point Gauss-Kronrod rule on `[-1, 1]` and its embedded 3-point Gauss rule: the
/// nodes `0, ±x1, ±x2, ±x3` (`x2 = sqrt(3/5)`, the Gauss nodes with `0`), the Kronrod
/// weights of each, and the Gauss weights (zero where the node is not a Gauss node).
/// The Kronrod rule integrates polynomials of degree 10 exactly, the Gauss rule degree 5.
/// [`kronrod_integrate`] reads only the off-centre weights: the centre's are what makes
/// each rule's weights sum to 2.
const KRONROD_NODES: [f64; 4] = [
    0.0,
    0.434_243_749_346_802_558_002_071_502_844_628,
    0.774_596_669_241_483_377_035_853_079_956_480,
    0.960_491_268_708_020_283_423_507_092_629_080,
];
const KRONROD_WEIGHTS: [f64; 4] = [
    0.450_916_538_658_474_142_345_110_087_045_571,
    0.401_397_414_775_962_222_905_051_818_618_432,
    0.268_488_089_868_333_440_728_569_280_666_710,
    0.104_656_226_026_467_265_193_823_857_192_073,
];
const GAUSS_WEIGHTS: [f64; 4] = [8.0 / 9.0, 0.0, 5.0 / 9.0, 0.0];
/// The 15-point Gauss-Kronrod rule on `[-1, 1]` and its embedded 7-point Gauss rule, laid
/// out as [`KRONROD_NODES`] is: the nodes `0, ±x1, ..., ±x7` (the Gauss nodes `0, ±x2, ±x4,
/// ±x6`), their Kronrod weights, and the Gauss weights (zero off the Gauss nodes). The
/// Kronrod rule integrates polynomials of degree 22 exactly, the Gauss rule degree 13.
const KRONROD15_NODES: [f64; 8] = [
    0.0,
    0.207_784_955_007_898_467_600_689_403_773_245,
    0.405_845_151_377_397_166_906_606_412_076_961,
    0.586_087_235_467_691_130_294_144_845_693_013,
    0.741_531_185_599_394_439_863_864_773_280_788,
    0.864_864_423_359_769_072_789_712_788_640_926,
    0.949_107_912_342_758_524_526_189_684_047_851,
    0.991_455_371_120_812_639_206_854_697_526_329,
];
const KRONROD15_WEIGHTS: [f64; 8] = [
    0.209_482_141_084_727_828_012_999_174_891_714,
    0.204_432_940_075_298_892_414_161_999_234_649,
    0.190_350_578_064_785_409_913_256_402_421_014,
    0.169_004_726_639_267_902_826_583_426_598_550,
    0.140_653_259_715_525_918_745_189_590_510_238,
    0.104_790_010_322_250_183_839_876_322_541_518,
    0.063_092_092_629_978_553_290_700_663_189_204,
    0.022_935_322_010_529_224_963_732_008_058_970,
];
const GAUSS7_WEIGHTS: [f64; 8] = [
    0.417_959_183_673_469_387_755_102_040_816_327,
    0.0,
    0.381_830_050_505_118_944_950_369_775_488_975,
    0.0,
    0.279_705_391_489_276_667_901_467_771_423_780,
    0.0,
    0.129_484_966_168_869_693_270_611_432_679_082,
    0.0,
];
/// The 5-point Gauss-Kronrod rule on `[-1, 1]` and its embedded 2-point Gauss rule, laid out
/// as [`KRONROD_NODES`] is: the nodes `0, ±1/sqrt(3), ±sqrt(6/7)` (the Gauss nodes the middle
/// pair), their Kronrod weights `28/45, 27/55, 98/495`, and the Gauss weights. The Kronrod
/// rule integrates polynomials of degree 7 exactly, the Gauss rule degree 3.
const KRONROD5_NODES: [f64; 3] = [
    0.0,
    0.577_350_269_189_625_764_509_148_780_501_957,
    0.925_820_099_772_551_461_566_566_776_583_999,
];
const KRONROD5_WEIGHTS: [f64; 3] = [28.0 / 45.0, 27.0 / 55.0, 98.0 / 495.0];
const GAUSS2_WEIGHTS: [f64; 3] = [0.0, 1.0, 0.0];
/// A Gauss-Kronrod rule as [`kronrod_integrate_with`] takes it: its nodes on `[0, 1]` (the
/// first `0`, each other one used at `±x`), their Kronrod weights and their Gauss weights.
type KronrodRule = (&'static [f64], &'static [f64], &'static [f64]);
/// The deepest bisection of [`kronrod_integrate`]: a piece `2^-48` of the range.
const KRONROD_MAX_DEPTH: u32 = 48;
/// The most pieces [`kronrod_integrate`] evaluates over one range.
const KRONROD_MAX_PIECES: u32 = 100_000;

/// Not upstream (#14460): the integral of `integrand` (writing `dy` at `x`) from `a` to `b`
/// into `y`, by adaptive 7-point Gauss-Kronrod quadrature. Each piece's error is taken as
/// the difference of its Kronrod and embedded Gauss values, the error of the Gauss value:
/// the Kronrod value returned is exact on polynomials of degree 10 where the Gauss value
/// is on degree 5, so on a smooth integrand its own error is far below that estimate. A
/// piece is accepted when, per component, the estimate is within `accuracy` of the larger
/// of the piece's value and the component's error `scale` (as upstream's Runge-Kutta steps
/// are held to their values or that scale); otherwise it is halved.
/// The pieces are summed left to right. No node is an end of the range, so an integrand
/// smooth inside `(a, b)` is never read on the far side of a knot at either end.
/// Each rule is summed about the centre node's value `c`, as `2 c + sum w_i (f_i - c)`
/// over the other nodes (each rule's weights sum to 2, so this is the same rule): the
/// weights' rounding (the double Kronrod weights sum to `2 + 2^-54`) then scales only the
/// integrand's variation about `c`, never its level, and a constant integrand gives
/// exactly the piece's width times it (#15021: summed weight by weight, a 100 x 100 x 2
/// box's volume came out 1 ulp over 20000).
///
/// # Errors
///
/// Those of `integrand`; a non-finite value (`MassFailure::Integrand`), and the step
/// control's failure past `KRONROD_MAX_DEPTH` bisections or `KRONROD_MAX_PIECES` pieces
/// (`MassFailure::StepControl`).
fn kronrod_integrate<F>(
    k: &Kernel,
    a: f64,
    b: f64,
    accuracy: f64,
    scale: &[f64],
    y: &mut [f64],
    integrand: F,
) -> Result<()>
where
    F: FnMut(f64, &mut [f64]) -> Result<()>,
{
    kronrod_integrate_with(
        (&KRONROD_NODES, &KRONROD_WEIGHTS, &GAUSS_WEIGHTS),
        k,
        (a, b),
        accuracy,
        scale,
        y,
        integrand,
    )
}

/// [`kronrod_integrate`] by the 15-point rule ([`KRONROD15_NODES`]): on a smooth integrand
/// that needs many 7-point pieces (an iso line up a sphere's rational form, held to a
/// billionth), its degree-22 pieces are fewer.
///
/// # Errors
///
/// Those of [`kronrod_integrate`].
fn kronrod15_integrate<F>(
    k: &Kernel,
    a: f64,
    b: f64,
    accuracy: f64,
    scale: &[f64],
    y: &mut [f64],
    integrand: F,
) -> Result<()>
where
    F: FnMut(f64, &mut [f64]) -> Result<()>,
{
    kronrod_integrate_with(
        (&KRONROD15_NODES, &KRONROD15_WEIGHTS, &GAUSS7_WEIGHTS),
        k,
        (a, b),
        accuracy,
        scale,
        y,
        integrand,
    )
}

/// [`kronrod_integrate`] by `rule`.
fn kronrod_integrate_with<F>(
    rule: KronrodRule,
    k: &Kernel,
    ab: (f64, f64),
    accuracy: f64,
    scale: &[f64],
    y: &mut [f64],
    integrand: F,
) -> Result<()>
where
    F: FnMut(f64, &mut [f64]) -> Result<()>,
{
    let n = y.len();
    kronrod_parts_with(rule, k, ab, accuracy, scale, n, integrand, &mut |part| {
        for (total, part) in y.iter_mut().zip(part) {
            *total += *part;
        }
    })
}

/// Not upstream: [`kronrod_integrate_with`]'s accepted pieces' integrals (`n` values each),
/// handed to `accept` one after another, in the order it adds them up: added up in that
/// order, they are its integral to the bit.
fn kronrod_parts_with<F>(
    (nodes, kronrod_weights, gauss_weights): KronrodRule,
    k: &Kernel,
    (a, b): (f64, f64),
    accuracy: f64,
    scale: &[f64],
    n: usize,
    mut integrand: F,
    accept: &mut dyn FnMut(&[f64]),
) -> Result<()>
where
    F: FnMut(f64, &mut [f64]) -> Result<()>,
{
    use crate::mass::integrator::{OP_INTEGRAND, OP_STEP_CONTROL};
    let mut kronrod = vec![0.0; n];
    let mut gauss = vec![0.0; n];
    // (the values at `-x` and at `x` of a node)
    let mut below = vec![0.0; n];
    let mut above = vec![0.0; n];
    let mut centre = vec![0.0; n];
    // the pieces still to integrate, the leftmost last (depth with each)
    let mut stack = vec![(a, b, 0_u32)];
    let mut pieces = 0_u32;
    while let Some((lo, hi, depth)) = stack.pop() {
        k.check_cancelled(OP)?;
        pieces += 1;
        if pieces > KRONROD_MAX_PIECES {
            return Err(SolidError::mass(OP_STEP_CONTROL, MassFailure::StepControl));
        }
        let mid = 0.5 * (lo + hi);
        let half = 0.5 * (hi - lo);
        kronrod.fill(0.0);
        gauss.fill(0.0);
        // (the centre node first, as the weights' order has it)
        centre.fill(0.0);
        integrand(mid, &mut centre)?;
        if !all_finite(&centre) {
            return Err(SolidError::mass(OP_INTEGRAND, MassFailure::Integrand));
        }
        let mut accepted = true;
        for (i, &x) in nodes.iter().enumerate().skip(1) {
            let wk = kronrod_weights.get(i).copied().unwrap_or(0.0);
            let wg = gauss_weights.get(i).copied().unwrap_or(0.0);
            for (side, dy) in [(-1.0, &mut below), (1.0, &mut above)] {
                dy.fill(0.0);
                integrand(mid + side * x * half, dy)?;
                if !all_finite(dy) {
                    return Err(SolidError::mass(OP_INTEGRAND, MassFailure::Integrand));
                }
            }
            // (values so far apart that their difference overflows meet no accuracy)
            accepted &= add_node(&mut kronrod, wk, &below, &above, &centre);
            // (off the Gauss nodes the weight is zero, and adds nothing to a finite sum)
            if wg != 0.0 {
                add_node(&mut gauss, wg, &below, &above, &centre);
            }
        }
        for (i, ((kv, gv), c)) in kronrod
            .iter_mut()
            .zip(gauss.iter_mut())
            .zip(&centre)
            .enumerate()
        {
            // Each rule's weights sum to 2, so the centre value's share is exactly `2 c`:
            // a constant integrand is integrated exactly, with no rounding of the weights.
            *kv = half * (2.0 * *c + *kv);
            *gv = half * (2.0 * *c + *gv);
            let floor = scale.get(i).copied().unwrap_or(0.0);
            let s = kv.abs().max(floor).max(EFF_ZERO);
            let estimate = (*kv - *gv).abs();
            if estimate.is_nan() || estimate > accuracy * s {
                accepted = false;
            }
        }
        if accepted {
            accept(&kronrod);
            continue;
        }
        if depth >= KRONROD_MAX_DEPTH || unsteppable(lo, mid) || unsteppable(mid, hi) {
            return Err(SolidError::mass(OP_STEP_CONTROL, MassFailure::StepControl));
        }
        stack.push((mid, hi, depth + 1));
        stack.push((lo, mid, depth + 1));
    }
    Ok(())
}

/// Whether every value is finite, without a branch at each.
fn all_finite(values: &[f64]) -> bool {
    values.iter().fold(true, |all, v| all & v.is_finite())
}

/// Adds one node `±x` of a [`kronrod_parts_with`] piece to a rule's `sums`: `weight` times
/// each component's value about the `centre` node's, first at `-x` (`below`), then at `x`
/// (`above`). Whether every one of those differences is finite.
fn add_node(sums: &mut [f64], weight: f64, below: &[f64], above: &[f64], centre: &[f64]) -> bool {
    let mut finite = true;
    let nodes = below.iter().zip(above).zip(centre);
    for (sum, ((b, a), c)) in sums.iter_mut().zip(nodes) {
        let (b, a) = (*b - *c, *a - *c);
        finite &= b.is_finite() & a.is_finite();
        *sum = (*sum + weight * b) + weight * a;
    }
    finite
}

/// Not upstream (tangency-labs/solidcore#3325): the integral of `integrand` (writing `dy` at
/// `x`) from `a` to `b` added into `y`, by one piece of the 3-point Gauss rule embedded in
/// [`KRONROD_NODES`] (nodes `0, ±sqrt(3/5)`), exact on polynomials of degree 5: no error
/// estimate and no halving, so only for an integrand shown polynomial of degree 5 at most
/// on `(a, b)`. Summed about the centre node's value as [`kronrod_integrate`] sums its
/// rules, so a constant integrand gives exactly the width times it. Cancellation is polled
/// once.
///
/// # Errors
///
/// Those of `integrand`, and a non-finite value (`MassFailure::Integrand`).
fn gauss3_integrate<F>(
    k: &Kernel,
    (a, b): (f64, f64),
    y: &mut [f64],
    mut integrand: F,
) -> Result<()>
where
    F: FnMut(f64, &mut [f64]) -> Result<()>,
{
    use crate::mass::integrator::OP_INTEGRAND;
    k.check_cancelled(OP)?;
    let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
    let ([_, _, x, _], [_, _, w, _]) = (KRONROD_NODES, GAUSS_WEIGHTS);
    let n = y.len();
    let mut centre = vec![0.0; n];
    let mut sum = vec![0.0; n];
    let mut dy = vec![0.0; n];
    integrand(mid, &mut centre)?;
    if !centre.iter().all(|v| v.is_finite()) {
        return Err(SolidError::mass(OP_INTEGRAND, MassFailure::Integrand));
    }
    for side in [-1.0, 1.0] {
        dy.fill(0.0);
        integrand(mid + side * x * half, &mut dy)?;
        if !dy.iter().all(|v| v.is_finite()) {
            return Err(SolidError::mass(OP_INTEGRAND, MassFailure::Integrand));
        }
        for ((s, d), c) in sum.iter_mut().zip(&dy).zip(&centre) {
            *s += w * (*d - *c);
        }
    }
    for ((total, s), c) in y.iter_mut().zip(&sum).zip(&centre) {
        *total += half * (2.0 * *c + *s);
    }
    Ok(())
}

/// A NaN accuracy would pass every piece's error test (`estimate > NaN` is false) and an
/// infinite one would hold no piece to any: neither asks for an accuracy.
fn valid_accuracy(accuracy: f64) -> Result<()> {
    if accuracy.is_finite() {
        Ok(())
    } else {
        Err(SolidError::invalid_input(OP, "accuracy not finite"))
    }
}
fn valid_flags(flags: u64) -> Result<()> {
    if flags == 0 || flags & !PPF_ALL != 0 {
        Err(SolidError::invalid_input(OP, "invalid property mask"))
    } else {
        Ok(())
    }
}
/// Integrates the same precise face properties after oriented trim construction.
/// `trims` must have the orientation and order returned by `CreateOrientedTrimBoundary`;
/// `face_box` is the face's bounding box (`CalculateBoundingBox`), which sets the error
/// scale of the volume and moment components.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an invalid property mask or a non-finite `accuracy`
/// (a NaN one would accept every quadrature piece unchecked); otherwise those of the
/// trims' and the surface's evaluation and of the integration.
pub fn boundary_properties(
    k: &Kernel,
    surface: &Surface,
    trims: &[Curve],
    domain: &Extent2d,
    face_box: &Extent3d,
    orientation: OrientType,
    accuracy: f64,
    origin: Point3,
    estimated_area: f64,
    thickness: f64,
    flags: u64,
) -> Result<PreciseProperties> {
    boundary_properties_by(
        k,
        surface,
        trims,
        domain,
        face_box,
        orientation,
        accuracy,
        origin,
        estimated_area,
        thickness,
        flags,
        false,
    )
}

/// [`boundary_properties`], by [`rough_volume`]'s rule with `rough` ([`IsoLine::rough`]).
#[allow(clippy::too_many_arguments)] // boundary_properties' inputs and the rule
fn boundary_properties_by(
    k: &Kernel,
    surface: &Surface,
    trims: &[Curve],
    domain: &Extent2d,
    face_box: &Extent3d,
    orientation: OrientType,
    mut accuracy: f64,
    origin: Point3,
    estimated_area: f64,
    thickness: f64,
    flags: u64,
    rough: bool,
) -> Result<PreciseProperties> {
    // the moment groups' extra length dimensions
    const POWERS: [u32; 8] = [1, 2, 2, 2, 2, 3, 3, 3];
    valid_flags(flags)?;
    valid_accuracy(accuracy)?;
    if accuracy < EFF_ZERO {
        accuracy = EFF_ZERO_SQ;
    }
    let layout = PrecisePropertyLayout::new(flags);
    let mut scale = vec![BIG_DOUBLE; layout.num_components];
    let origin_distance = face_box.min_distance(&Extent3d::from_point(origin));
    let sign = if orientation == OrientType::Same && thickness < EFF_ZERO {
        -1.0
    } else {
        1.0
    };
    // The base of every iso-u integral: the trims' lowest v. Any base gives the same loop
    // integral (a different base adds a function of u alone, whose integral round a
    // closed loop is zero), but one far below the trims, such as upstream's
    // `GetUVDomain().GetMin().y` on a face whose domain is unbounded in v, makes each
    // integral long and the area a small difference of large terms (WR-563, #1556).
    let (base_v, top_v) = trims_v_range(k, trims, domain)?;
    // The face's bands: from `base_v` and each of the surface's v knots up to the next
    // (#14460). Upstream's iso-u integral at each trim point runs from the base up to
    // the point, across every knot span below it (span by span, WR-494), so a face long
    // in v, a thread flank over every turn, cost the trim points times the spans below
    // them: the square of its spans. Here a trim piece in band j integrates from the
    // band's floor `floors[j]` only, and the rest of its iso-u line, the full height of
    // each band i below j, is a function `G_i(u)` of u alone: its integral against the
    // piece's du depends on the piece's ends' u only. Summed over the loops, each band's
    // full-height part is `G_i` integrated once along u between where the trims cross
    // the band's top line: the area of that band under the trims, once per band.
    // The same Green's-theorem integral, regrouped by band; linear in the spans.
    // A face crossing fewer than `MIN_BANDS` knot lines keeps the one base: its iso-u
    // integrals are short already, and a band's own integral along u would cost more
    // than it saves.
    let mut floors = vec![base_v];
    let lines = surface_knots_inside(k, surface, SurfParamType::V, base_v, top_v)?;
    if lines.len() >= MIN_BANDS {
        floors.extend(lines.iter().copied());
    }
    // Every trim piece ends at each crossing, found by sign change between samples, of its
    // trim with a surface v knot line, banded or not:
    // across one the iso-u integrand's v derivatives jump, so the outer integrand along
    // the trim is not smooth there and a piece's error estimate, the leading term of an
    // expansion that holds only where it is smooth, may not bound the piece's error.
    let v_lines = lines.as_slice();

    let area_scale = estimated_area / 10.0;
    if let Some(s) = scale.first_mut() {
        *s = area_scale;
    }
    // Scale volume and moment errors by a length per extra dimension (WR-472; the
    // SolidCraft fork's tangency-labs/smlib@073d4740): the body size, ten times
    // sqrt(area), or the origin's distance when larger. Each component is then held
    // to the area's share of its own size, where 1.0.1's tenth (sqrt(area), or a
    // tenth of the origin's distance) holds each extra power ten times tighter, below
    // roundoff at tight accuracies.
    let length = {
        let a = 10.0 * estimated_area.sqrt();
        let b = origin_distance;
        if a > b {
            a
        } else {
            b
        }
    };
    if layout.volume != 0 {
        if let Some(s) = scale.get_mut(layout.volume - 1) {
            *s = area_scale * length;
        }
    }
    for (&index, &power) in layout.moments.iter().zip(POWERS.iter()) {
        if index == 0 {
            continue;
        }
        let moment_scale = area_scale * det::powf(length, f64::from(power));
        for cc in 0..3 {
            if let Some(s) = scale.get_mut(index - 1 + cc) {
                *s = moment_scale;
            }
        }
    }
    // (no trims: nothing to integrate)
    if trims.is_empty() {
        return Ok(PreciseProperties::default());
    }
    let iso = IsoLine {
        surface,
        origin,
        thickness,
        layout: &layout,
        accuracy: if rough {
            ROUGH_ESTIMATE
        } else {
            accuracy / 10.0
        },
        scale: &scale,
        polynomial: polynomial_iso_lines(surface, trims, base_v, thickness),
        straight_v: straight_iso_lines(k, surface, thickness)?,
        rough,
    };

    let bands = Bands {
        floors: &floors,
        v_lines,
        base_v,
    };
    // Not upstream: the pieces' integrals worked out beside each other (`pieces_beside`),
    // taken here in order, each only for the very piece it was listed for; else (a piece
    // that differs, an answer of another length, or more pieces than were listed) worked out
    // here as it comes, as is every piece where nothing was worked out ahead. Either way each
    // piece's integral is the same, and they are added in the same order.
    let mut ahead = pieces_beside(k, &iso, trims, &bands).map(Vec::into_iter);
    let y = sum_pieces(k, &iso, trims, &bands, &mut |piece, out| {
        match ahead.as_mut().and_then(Iterator::next) {
            Some((listed, integral, counted))
                if listed == *piece && integral.len() == out.len() =>
            {
                for (o, x) in out.iter_mut().zip(&integral) {
                    *o = *x;
                }
                k.work_counters.add_counted(&counted);
                Ok(())
            }
            // (the listing and the sum parted: what is left of the list is not taken)
            Some(_) => {
                ahead = None;
                integrate_piece(k, &iso, trims, piece, out)
            }
            None => integrate_piece(k, &iso, trims, piece, out),
        }
    })?;
    // (the listing is the sum's own walk, so every listed piece has been taken here; were an
    // answer left over, it would be work not taken: neither added nor counted)
    let value = |index: usize| y.get(index.wrapping_sub(1)).copied().unwrap_or(0.0);
    let mut result = PreciseProperties::default();
    if layout.area != 0 {
        result.area += value(layout.area);
    }
    if layout.volume != 0 {
        result.volume += value(layout.volume) * sign;
    }
    for (kk, (m, &index)) in result
        .moments
        .iter_mut()
        .zip(layout.moments.iter())
        .enumerate()
    {
        if index == 0 {
            continue;
        }
        let moment_sign = if kk < 4 { 1.0 } else { sign };
        m.x += value(index) * moment_sign;
        m.y += value(index + 1) * moment_sign;
        m.z += value(index + 2) * moment_sign;
    }
    Ok(result)
}

/// Where [`boundary_properties`]' trim pieces are integrated from: the floors of its bands
/// (the trims' lowest v, then each surface v knot line inside them where the face is banded),
/// the surface's v knot lines inside the trims, and the trims' lowest v.
struct Bands<'a> {
    floors: &'a [f64],
    v_lines: &'a [f64],
    base_v: f64,
}

/// One integral of [`boundary_properties`]: a trim piece's (the trim's index, its parameters'
/// ends and the floor its iso-u integrals start from), or a band's full height under the
/// pieces above it between two u (the band's floor and top, and the v knots inside it).
/// Two pieces are equal when they are the same kind with the same numbers, bit for bit.
#[derive(Clone, Debug)]
enum Piece {
    Trim {
        index: usize,
        a: f64,
        b: f64,
        base: f64,
    },
    Band {
        a: f64,
        b: f64,
        lo: f64,
        hi: f64,
        v_knots: Vec<f64>,
    },
}

impl PartialEq for Piece {
    fn eq(&self, other: &Self) -> bool {
        let bits = |xs: &[f64], ys: &[f64]| {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| x.to_bits() == y.to_bits())
        };
        match (self, other) {
            (
                &Self::Trim { index, a, b, base },
                &Self::Trim {
                    index: index2,
                    a: a2,
                    b: b2,
                    base: base2,
                },
            ) => index == index2 && bits(&[a, b, base], &[a2, b2, base2]),
            (
                Self::Band {
                    a,
                    b,
                    lo,
                    hi,
                    v_knots,
                },
                Self::Band {
                    a: a2,
                    b: b2,
                    lo: lo2,
                    hi: hi2,
                    v_knots: v_knots2,
                },
            ) => bits(&[*a, *b, *lo, *hi], &[*a2, *b2, *lo2, *hi2]) && bits(v_knots, v_knots2),
            _ => false,
        }
    }
}

/// [`boundary_properties`]' integral over `piece` into `out` (zeroed).
///
/// # Errors
///
/// Those of the integrations ([`kronrod_integrate`], [`gauss3_integrate`]).
fn integrate_piece(
    k: &Kernel,
    iso: &IsoLine<'_>,
    trims: &[Curve],
    piece: &Piece,
    out: &mut [f64],
) -> Result<()> {
    let mut scratch = vec![0.0; iso.layout.num_components + 1];
    match piece {
        &Piece::Trim { index, a, b, base } => {
            let trim = trims
                .get(index)
                .ok_or_else(|| defect("a trim piece names no trim"))?;
            // Gauss-Kronrod at both levels, as the bands are (#14460): a Runge-Kutta step
            // pair a level cost at least 144 samples a piece, and an iso-u line long in v
            // (a cylinder's quarter turns) hundreds a sample; the 7-point rule takes 49 a
            // piece when no piece is halved. Neither level's nodes reach a piece's ends,
            // so no sample is read at a knot of the trim, or at a piece's end on a surface
            // knot line.
            // Where the iso integral is a polynomial of degree 4 at most in `(u, v)`
            // (`polynomial_iso_lines`) and the trim straight, `(u, v)` affine along the
            // piece, the integrand (that integral times the constant `-du/dt`) is one of
            // degree 4 at most in `t`: one 3-point Gauss piece, exact to degree 5
            // (tangency-labs/solidcore#3325; 9 iso evaluations, not 7 x 15 at the least).
            let mut integrand =
                |t: f64, dy: &mut [f64]| trim_integrand(k, iso, trim, base, t, &mut scratch, dy);
            if iso.polynomial && straight(trim) {
                gauss3_integrate(k, (a, b), out, &mut integrand)
            } else if iso.rough {
                let (accuracy, scale) = (iso.accuracy, iso.scale);
                kronrod_integrate_with(KRONROD5, k, (a, b), accuracy, scale, out, &mut integrand)
            } else {
                kronrod_integrate(k, a, b, iso.accuracy, iso.scale, out, &mut integrand)
            }
        }
        Piece::Band {
            a,
            b,
            lo,
            hi,
            v_knots,
        } => {
            // Gauss-Kronrod at both levels: a dense grid (a G2 corner patch) has a band cell
            // per u span, and a Runge-Kutta step pair a level cost at least 144 samples a
            // cell, the 7-point rule 49 (#14460). Its nodes are inside each piece, so neither
            // level reads an integrand on the far side of a knot.
            kronrod_integrate(k, *a, *b, iso.accuracy, iso.scale, out, |u, dy| {
                // (the band's height, piece by piece between any v knots inside it)
                let mut v0 = *lo;
                for v1 in v_knots.iter().copied().chain(core::iter::once(*hi)) {
                    let line = iso.piece(k, u, v0, v1)?;
                    let span = line.knot_span(0.5 * (v0 + v1));
                    let eval = line.with_knot_span(span.as_ref());
                    let integrand = |v: f64, g: &mut [f64]| {
                        eval.evaluate(v, &mut scratch)?;
                        for (d, x) in g.iter_mut().zip(scratch.iter().skip(1)) {
                            *d = *x;
                        }
                        Ok(())
                    };
                    if eval.is_polynomial() {
                        gauss3_integrate(k, (v0, v1), dy, integrand)?;
                    } else {
                        kronrod_integrate(k, v0, v1, iso.accuracy, iso.scale, dy, integrand)?;
                    }
                    v0 = v1;
                }
                Ok(())
            })
        }
    }
}

/// [`boundary_properties`]' sum, before its signs: every piece of every trim in order (each
/// trim's pieces summed, then added), then each band's full height under the pieces above it,
/// each piece's integral taken from `integral`.
///
/// # Errors
///
/// Those of the trims' breaks and points, the surface's knots, and `integral`.
fn sum_pieces(
    k: &Kernel,
    iso: &IsoLine<'_>,
    trims: &[Curve],
    bands: &Bands<'_>,
    integral: &mut dyn FnMut(&Piece, &mut [f64]) -> Result<()>,
) -> Result<Vec<f64>> {
    let (floors, v_lines, base_v) = (bands.floors, bands.v_lines, bands.base_v);
    let banded = floors.len() > 1;
    let band_of = |v: f64| floors.partition_point(|&f| f <= v).saturating_sub(1);
    let floor = |band: usize| floors.get(band).copied().unwrap_or(base_v);
    let mut y = vec![0.0; iso.layout.num_components];
    let mut span_y = vec![0.0; iso.layout.num_components];
    // every piece of every trim: its ends' u and its band
    let mut pieces: Vec<(f64, f64, usize)> = Vec::new();
    for (index, trim) in trims.iter().enumerate() {
        // Integrate piece by piece between the trim curve's knots and its crossings of the
        // surface's knot lines u = k (WR-494; the SolidCraft fork's
        // tangency-labs/smlib@08d9a14): at either the integrand's derivatives jump, and
        // at a knot of multiplicity reaching the degree (a rational circle's double knot)
        // the integrand itself does. A step's error estimate is the leading term of an
        // expansion that holds only where the integrand is smooth across the step.
        // Also at its crossings of the bands' floors, where its iso-u base changes.
        let mut knots = trim_curve_breaks(k, trim, iso.surface, v_lines)?;
        // (a straight trim of a plane is taken by one 3-point Gauss piece between its knots,
        // `integrate_piece`: exact there, with no estimate that would halve a piece across a
        // corner, so it keeps every knot)
        if iso.rough && !banded && !(iso.polynomial && straight(trim)) {
            knots = fewer_breaks(&knots);
        }
        let mut u_at = Vec::new();
        if banded {
            for &t in &knots {
                u_at.push(trim.evaluate_point(k, t)?.x);
            }
        }
        let mut trim_y = vec![0.0; iso.layout.num_components];
        for (i, pair) in knots.windows(2).enumerate() {
            let &[a, b] = pair else {
                continue;
            };
            let mut band = 0;
            if banded {
                band = band_of(trim.evaluate_point(k, 0.5 * (a + b))?.y);
                if let (Some(&ua), Some(&ub)) = (u_at.get(i), u_at.get(i + 1)) {
                    pieces.push((ua, ub, band));
                }
            }
            // (`!(dB > dA)`: also an unordered pair)
            if b.partial_cmp(&a) != Some(std::cmp::Ordering::Greater) {
                continue; // a crossing at a knot
            }
            span_y.fill(0.0);
            integral(
                &Piece::Trim {
                    index,
                    a,
                    b,
                    base: floor(band),
                },
                &mut span_y,
            )?;
            for (total, part) in trim_y.iter_mut().zip(span_y.iter()) {
                *total += *part;
            }
        }
        for (total, part) in y.iter_mut().zip(trim_y.iter()) {
            *total += *part;
        }
    }
    // Each band's full height under the pieces above it: the pieces' `-∫ G_i du`, as
    // `Σ c ∫ G_i du` over u, `c` the signed count of the pieces' ends at or left of u
    // (each piece's end +1, its start -1). Consecutive pieces' shared ends cancel, so `c`
    // changes only where the loops cross the band's top line, and a loop wholly above
    // it adds nothing.
    let mut ends: Vec<(f64, i32)> = Vec::new();
    let mut steps: Vec<(f64, i32)> = Vec::new();
    for (band, pair) in floors.windows(2).enumerate() {
        let &[lo, hi] = pair else {
            continue;
        };
        ends.clear();
        for &(ua, ub, _) in pieces.iter().filter(|p| p.2 > band) {
            ends.push((ub, 1));
            ends.push((ua, -1));
        }
        ends.sort_by(|p, q| p.0.total_cmp(&q.0));
        // (where the count changes, and its value from there: an interval is split only
        // where its weight changes, not at every piece end inside it)
        steps.clear();
        let mut count = 0_i32;
        let mut i = 0;
        while let Some(&(u0, _)) = ends.get(i) {
            // (every end at u0)
            let before = count;
            while let Some(&(u, sign)) = ends.get(i) {
                if u != u0 {
                    break;
                }
                count += sign;
                i += 1;
            }
            if count != before {
                steps.push((u0, count));
            }
        }
        for pair in steps.windows(2) {
            let &[(u0, count), (u1, _)] = pair else {
                continue;
            };
            if count == 0 {
                continue;
            }
            // (`G_i` is smooth within the surface's u knot spans.)
            let mut a = u0;
            let v_knots = surface_knots_inside(k, iso.surface, SurfParamType::V, lo, hi)?;
            let u_knots = surface_knots_inside(k, iso.surface, SurfParamType::U, u0, u1)?;
            for b in u_knots.into_iter().chain(core::iter::once(u1)) {
                if unsteppable(a, b) {
                    continue;
                }
                span_y.fill(0.0);
                integral(
                    &Piece::Band {
                        a,
                        b,
                        lo,
                        hi,
                        v_knots: v_knots.clone(),
                    },
                    &mut span_y,
                )?;
                let c = f64::from(count);
                for (total, part) in y.iter_mut().zip(span_y.iter()) {
                    *total += c * *part;
                }
                a = b;
            }
        }
    }
    Ok(y)
}

/// The estimate, as a share of a piece's value or its error scale, at which [`rough_volume`]
/// takes a piece. The estimate is the 2-point rule's error, not the 5-point value's: over a
/// quarter turn of a round (half a period of the cosine) the first is 3e-2 and the second
/// 1e-4, far within [`ROUGH_ACCURACY`].
const ROUGH_ESTIMATE: f64 = 5e-2;

/// The most pieces [`rough_volume`] starts a trim with.
const ROUGH_PIECES: usize = 4;

/// The breaks [`rough_volume`] starts a trim's pieces at, of all its `breaks`: evenly many
/// between each two, the ends included. Only for a trim whose pieces are halved by their
/// estimate, never for one a fixed rule takes knot by knot. A fitted trim has a knot every few degrees, across
/// which it is smooth, and a piece whose estimate is over the accuracy, at a break left out or
/// anywhere else, is halved as any other.
fn fewer_breaks(breaks: &[f64]) -> Vec<f64> {
    let last = breaks.len().saturating_sub(1);
    // the fewest breaks to a piece that cover them all in `ROUGH_PIECES`
    let every = (1..=last)
        .find(|n| n.saturating_mul(ROUGH_PIECES) >= last)
        .unwrap_or(1);
    let mut next = 0_usize;
    let mut few = Vec::new();
    for (i, &t) in breaks.iter().enumerate() {
        if i == next || i == last {
            few.push(t);
            next = i.saturating_add(every);
        }
    }
    few
}

/// The fewest pieces [`pieces_beside`] integrates beside each other.
const PIECES_BESIDE: usize = 4;

/// Every piece of [`boundary_properties`]' sum (`sum_pieces`) integrated on worker threads
/// beside each other ([`crate::beside::work_beside`]), with the work each counted, in the
/// order the sum takes them: listed by the sum itself on a kernel of its own (its counts not
/// kept), each integrated by [`integrate_piece`] as the sum would. A piece's integral reads
/// the surface, the trims and the iso line's inputs only, so it is the same on any thread.
/// A face integrated on a worker as one of a body's faces beside each other
/// ([`summands_beside`]) shares its pieces over the same workers, taken by those with no face
/// left ([`crate::beside::work_beside_within`]): a body's one long face no longer integrates
/// on one thread while the others wait.
/// `None`, before anything is listed, where the helper declines
/// ([`crate::beside::declines_within`]: a face integrated on a worker already other than as
/// one of those faces, a cancel token that counts its polls, one core); for fewer than
/// [`PIECES_BESIDE`] pieces or a face whose trim pieces are all one 3-point Gauss
/// piece each (a plane's: cheaper than a worker's start), where nothing is worked out beside
/// each other, or where the listing or any piece fails: the caller then integrates every
/// piece itself, one after another, and fails where it fails.
fn pieces_beside(
    k: &Kernel,
    iso: &IsoLine<'_>,
    trims: &[Curve],
    bands: &Bands<'_>,
) -> Option<Vec<(Piece, Vec<f64>, crate::kernel::Counted)>> {
    if crate::beside::declines_within(k)
        || (iso.polynomial && trims.iter().all(straight) && bands.floors.len() <= 1)
    {
        return None;
    }
    let mut pieces = Vec::new();
    let listing = k.metadata_view(&k.context);
    sum_pieces(&listing, iso, trims, bands, &mut |piece, _| {
        pieces.push(piece.clone());
        Ok(())
    })
    .ok()?;
    if pieces.len() < PIECES_BESIDE {
        return None;
    }
    let n = iso.layout.num_components;
    let made = crate::beside::work_beside_within(k, pieces.len(), |wk, i| {
        let mut out = vec![0.0; n];
        integrate_piece(wk, iso, trims, pieces.get(i)?, &mut out).ok()?;
        Some(out)
    })?;
    pieces
        .into_iter()
        .zip(made)
        .map(|(piece, (out, counted))| out.map(|out| (piece, out, counted)))
        .collect()
}

fn face_box(k: &Kernel, b: &Brep, f: FaceId) -> Result<Extent3d> {
    crate::query::face::p1::calculate_bounding_box(k, b, f, false)
}
fn faces(b: &Brep) -> Result<Vec<FaceId>> {
    crate::topology::brep::p1::faces(b, None)
}
fn edges(b: &Brep) -> Result<Vec<EdgeId>> {
    crate::topology::brep::p1::edges(b, None)
}
fn vertices(b: &Brep) -> Result<Vec<VertexId>> {
    crate::topology::brep::p1::vertices(b, None)
}
/// The region on the side of face use `fu` (`SmFaceuse::GetRegion`); a use with no shell or
/// no region is upstream's null pointer.
fn faceuse_region(b: &Brep, fu: FaceuseId) -> Result<RegionId> {
    crate::topology::edgeuse::p1::faceuse_region(b, fu)?
        .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceuseWithoutRegion))
}
/// `SmRegion::IsVoid` as a C truth value (`UNSURE`, 2, counts as void).
fn region_void(b: &Brep, r: RegionId) -> Result<bool> {
    Ok(!upstream_region_is_material(b, r)?)
}

/// Upstream's reading of whether region `r` is material, kept for parity on the API's
/// paths (`brep_properties`, `SmApiBrepComputeMassProperties`, `SmApiBrepComputeVolume`):
/// `IsVoid` is FALSE, so its `UNSURE` reads as void, as upstream's `TRUE` test of `IsVoid`
/// reads it in every mass property. Every other caller uses [`region_material`], which
/// refuses `UNSURE`.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub(crate) fn upstream_region_is_material(b: &Brep, r: RegionId) -> Result<bool> {
    Ok(b.region(r)?.is_void() == 0)
}

/// Whether region `r` is material, refusing where the kernel is unsure: `IsVoid` FALSE is
/// material, TRUE is void, and `UNSURE` (or any other value) is
/// [`SolidError::UnsureRegion`] naming `r`, never read as either. Not upstream: the rule
/// of every measure and point class that must not decide on a region it cannot classify
/// ([`brep_mass_properties_estimated`]).
///
/// # Errors
///
/// [`SolidError::UnsureRegion`]; [`SolidError::NotFound`] for a dangling id.
pub fn region_material(b: &Brep, r: RegionId) -> Result<bool> {
    match b.region(r)?.is_void() {
        0 => Ok(true),
        1 => Ok(false),
        _ => Err(SolidError::UnsureRegion {
            operation: OP_REGION,
            region: r,
        }),
    }
}

const OP_REGION: &str = "mass::integrator::properties::region_material";

/// Refuses a body with a region the kernel is unsure of ([`region_material`]): the guard
/// of every measure that must not read `UNSURE` as void, in front of the API's
/// computations (the estimated mass properties; ops' volume and orientation test).
///
/// # Errors
///
/// [`SolidError::UnsureRegion`] naming the first such region; [`SolidError::NotFound`].
pub fn no_unsure_region(b: &Brep) -> Result<()> {
    for r in crate::topology::brep::p1::regions(b, None)? {
        region_material(b, r)?;
    }
    Ok(())
}

/// Whether face `f` is a partition: its two sides are two distinct material regions
/// ([`region_material`]).
///
/// # Errors
///
/// [`SolidError::UnsureRegion`] for a side the kernel is unsure of;
/// [`SolidError::NotFound`] for a dangling id.
pub fn partition_face(b: &Brep, f: FaceId) -> Result<bool> {
    Ok(match crate::topology::face::p2::face_side_regions(b, f)? {
        [Some(a), Some(c)] => a != c && region_material(b, a)? && region_material(b, c)?,
        _ => false,
    })
}
fn manifold_solid(b: &Brep) -> Result<bool> {
    crate::topology::brep::p2::is_manifold_solid(b)
}
fn add(total: &mut PreciseProperties, delta: &PreciseProperties, density: f64) {
    total.area += delta.area;
    total.volume += delta.volume;
    total.mass += delta.volume * density;
    for (i, (t, d)) in total
        .moments
        .iter_mut()
        .zip(delta.moments.iter())
        .enumerate()
    {
        *t += if i > 3 { *d * density } else { *d };
    }
}
/// [`add`] of a volume-separating faceuse with WR-535: its volume, mass and volume
/// moments (`4..`) only with `volume`, its area and area moments (`..4`) only with
/// `area`.
fn add_selected(
    total: &mut PreciseProperties,
    delta: &PreciseProperties,
    density: f64,
    volume: bool,
    area: bool,
) {
    if volume {
        total.volume += delta.volume;
        total.mass += delta.volume * density;
        for (t, d) in total.moments.iter_mut().zip(delta.moments.iter()).skip(4) {
            *t += *d * density;
        }
    }
    if area {
        total.area += delta.area;
        for (t, d) in total.moments.iter_mut().zip(delta.moments.iter()).take(4) {
            *t += *d;
        }
    }
}
// ---- #16735: closing tolerant edges ------------------------------------------------------
//
// A face is integrated over its own UV trims, whose images run within the edge tolerance
// of the edge curve, not on it. Two faces of an edge therefore leave a gap between them,
// and the integrand's fields (`(0, 0, z - o_z)` times polynomials) leak through it: the
// volume is wrong to first order in the tolerance, and differently for every origin.
// Each face is closed onto its edges' own curves instead. Along every edge use a ruled
// strip joins the trim's image P to the edge curve E at the nearest point, and at every
// loop corner a fan of triangles joins the two trims' ends, the two edge curves' ends and
// the vertex. The faces with their strips and corners then share the edge curves and the
// vertices exactly, so they bound one closed surface, and the divergence theorem makes
// every volume integral that of the region it bounds whatever the origin. That region
// differs from the solid only within each edge's tolerance tube and each vertex's
// tolerance ball, where the strips and corners lie, so the volume is right to
// sum(pi tol_e^2 L_e) + sum(4/3 pi tol_v^3), where it was right to O(tol L).

/// The volume group's integrands at `x` (relative to the origin) for the area vector
/// `n` (per unit parameter area): the volume and the volume moments `4..8`, in the
/// layout of [`PrecisePropertyLayout`]'s volume terms (see `OdeIsoCurveLength`).
fn closure_integrands(x: Vec3, n: Vec3, out: &mut [f64; 13]) {
    let vd = x.z * n.z;
    let vals = [
        vd,
        x.x * vd,
        x.y * vd,
        x.z * vd / 2.0,
        (x.x * x.x) * vd,
        (x.y * x.y) * vd,
        (x.z * x.z / 3.0) * vd,
        (x.y * x.z) * vd / 2.0,
        (x.z * x.x) * vd / 2.0,
        (x.x * x.y) * vd,
        (x.y * x.y + x.z * x.z / 3.0) * vd,
        (x.x * x.x + x.z * x.z / 3.0) * vd,
        (x.x * x.x + x.y * x.y) * vd,
    ];
    for (o, v) in out.iter_mut().zip(vals) {
        *o += v;
    }
}

/// The volume group over `w` in `[0, 1]` of the ruled patch `X = (1 - w) a + w c` at one
/// value of its other parameter, `da` and `dc` the rails' derivatives in it, the area
/// vector `X_t x X_w`, into `out` (with `weight`). The integrands are polynomials of
/// degree 4 in `w`, which the 3-point Gauss rule integrates exactly.
fn ruled_column(a: Vec3, da: Vec3, c: Vec3, dc: Vec3, weight: f64, out: &mut [f64; 13]) {
    let xw = c - a;
    for (i, &node) in KRONROD_NODES.iter().enumerate() {
        let wg = GAUSS_WEIGHTS.get(i).copied().unwrap_or(0.0);
        if wg == 0.0 {
            continue;
        }
        let sides: &[f64] = if i == 0 { &[0.0] } else { &[-1.0, 1.0] };
        for &side in sides {
            let w = 0.5 + 0.5 * side * node;
            let x = a * (1.0 - w) + c * w;
            let xt = da * (1.0 - w) + dc * w;
            let mut col = [0.0; 13];
            closure_integrands(x, xt.cross(xw), &mut col);
            for (o, v) in out.iter_mut().zip(col) {
                *o += 0.5 * wg * weight * v;
            }
        }
    }
}

/// The volume group of the polygon `points` (relative to the origin), its area vector by
/// the right-hand rule round them: a fan of triangles from their centroid, each the
/// ruled patch from the centroid to its side, whose integrands are polynomials of
/// degree 4 in both parameters (3-point Gauss rules, exact).
fn polygon_closure(points: &[Vec3], out: &mut [f64; 13]) {
    if points.is_empty() {
        return;
    }
    let (mut centre, mut count) = (Vec3::new(0.0, 0.0, 0.0), 0.0);
    for p in points {
        centre += *p;
        count += 1.0;
    }
    let centre = centre * (1.0 / count);
    let zero = Vec3::new(0.0, 0.0, 0.0);
    for (i, &p) in points.iter().enumerate() {
        let q = points
            .get(i + 1)
            .or_else(|| points.first())
            .copied()
            .unwrap_or(p);
        let side = q - p;
        let mut tri = [0.0; 13];
        for (j, &node) in KRONROD_NODES.iter().enumerate() {
            let wg = GAUSS_WEIGHTS.get(j).copied().unwrap_or(0.0);
            if wg == 0.0 {
                continue;
            }
            let sides: &[f64] = if j == 0 { &[0.0] } else { &[-1.0, 1.0] };
            for &s in sides {
                let t = 0.5 + 0.5 * s * node;
                ruled_column(centre, zero, p + side * t, side, 0.5 * wg, &mut tri);
            }
        }
        // the ruled patch's area vector is minus the triangle's right-hand one
        for (o, v) in out.iter_mut().zip(tri) {
            *o -= v;
        }
    }
}

/// What a closure strip integrates: the volume group's 13 values, then the area's and its
/// first moments' ([`area_column`]).
const STRIP_VALUES: usize = 17;

/// Not upstream (#40552): the area over `w` in `[0, 1]` of the ruled patch of
/// [`ruled_column`], seen along the unit `normal`, and its first moments: the integrals of
/// `n . (X_t x X_w)` and of `X` times it, polynomials of degree 1 and 2 in `w` (Simpson's rule,
/// exact). The part of the patch along the normal, an edge off its surface, counts nothing; what
/// is left out is of second order in the patch's width, by the surface's curvature.
fn area_column(a: Vec3, da: Vec3, c: Vec3, dc: Vec3, normal: Vec3) -> [f64; 4] {
    let xw = c - a;
    let mut out = [0.0; 4];
    for (w, weight) in [(0.0, 1.0 / 6.0), (0.5, 2.0 / 3.0), (1.0, 1.0 / 6.0)] {
        let x = a * (1.0 - w) + c * w;
        let area = weight * normal.dot((da * (1.0 - w) + dc * w).cross(xw));
        for (o, v) in out
            .iter_mut()
            .zip([area, x.x * area, x.y * area, x.z * area])
        {
            *o += v;
        }
    }
    out
}

/// Not upstream (#40552): [`area_column`]'s four values of the polygon `points`, round which its
/// area vector is right-handed, seen along the unit `normal`; the moments by the points' mean, as
/// it is a corner of the size of a tolerance.
fn polygon_area(points: &[Vec3; 5], normal: Vec3) -> [f64; 4] {
    let (mut vector, mut sum) = (Vec3::ZERO, Vec3::ZERO);
    let [first, ..] = *points;
    for (p, q) in points.iter().zip(points.iter().skip(1)) {
        vector += (*p - first).cross(*q - first) * 0.5;
    }
    for p in points {
        sum += *p;
    }
    let (area, mean) = (normal.dot(vector), sum * 0.2);
    [area, mean.x * area, mean.y * area, mean.z * area]
}

/// The unit normal of a surface with the derivatives `su` and `sv`; none, zero, where they span
/// no plane (at a pole, where a strip has no width along the surface either).
fn unit_normal(su: Vec3, sv: Vec3) -> Vec3 {
    su.cross(sv).unitize().unwrap_or(Vec3::ZERO)
}

/// The greatest tolerance of an edge that a face's area is closed onto ([`closes_area`]): ten
/// times a new edge's. The kernel raises an edge's tolerance to hold the trims it fits to it, to
/// a few times a new edge's (up to 4.4e-5 round the corners of a prism grown with rounded edges).
/// One far above that says that the edge itself is loose, as in an imported part, and then the
/// trims may be the truer of the two.
const CLOSED_AREA_TOLERANCE: f64 = 10.0 * crate::geom::tol::ZONE_TOL_3D;

/// Whether `p`, an end of a trim or of an edge, is at the corner of `vertex` for a face's area to be
/// closed there ([`gap_closure`]): no farther from it than an edge's tolerance may be. A loose
/// vertex, as in an imported part, would add a corner of its own size.
fn at_corner(p: Vec3, vertex: Vec3) -> bool {
    (p - vertex).length() <= CLOSED_AREA_TOLERANCE
}

/// How far off its face's surface an edge may lie at a point for the face's area to be closed onto
/// it ([`gap_closure`]): a thousandth of a new edge's tolerance. An exact edge (a circle on a
/// sphere, an ellipse on a cylinder) is on the surface to rounding, and its trim is the one that is
/// fitted. An edge that is fitted itself, as where a hole crosses a pin (3e-6 off the pin), is as
/// far beside its true place along the surface as off it, so its own strip would be no better: the
/// pin's side, 1.1e-5 mm² off at each mouth over its trims, was 1.6e-5 off on the edge.
const EDGE_OFF_SURFACE: f64 = 1e-3 * crate::geom::tol::ZONE_TOL_3D;

/// Not upstream (#40552): whether face `f`'s area is closed onto its edges as its volume is
/// ([`gap_closure`]): a face of a sphere, a cylinder, a cone or a torus (a plane's trims are its
/// edges' own images), one of whose trims at least is no straight line in the parameters (on
/// these surfaces such a line is a ruling or a circle, the edge itself), and all of whose edges
/// are no looser than [`CLOSED_AREA_TOLERANCE`]. Its trims exist.
///
/// # Errors
///
/// Those of the topology walks.
fn closes_area(b: &Brep, f: FaceId) -> Result<bool> {
    use crate::topology::edgeuse::p1 as eu1;
    if !is_quadric_or_torus(b, f)? {
        return Ok(false);
    }
    let Some(fu) = crate::topology::face::p2::upward_faceuse(b, f)? else {
        return Ok(false);
    };
    let mut fitted = false;
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        if crate::topology::loopuse::is_vertex_loopuse(b, lu)? {
            continue;
        }
        for eu in eu1::loopuse_edgeuses(b, lu)? {
            let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
                return Ok(false);
            };
            fitted |= !straight(trim);
            if let Some(e) = eu1::edge(b, eu)? {
                let tolerance = b.edge(e)?.tolerance;
                if tolerance.is_nan() || tolerance > CLOSED_AREA_TOLERANCE {
                    return Ok(false);
                }
            }
        }
    }
    Ok(fitted)
}

/// Whether face `f` lies on a sphere, a cylinder, a cone or a torus.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn is_quadric_or_torus(b: &Brep, f: FaceId) -> Result<bool> {
    use crate::surface::surface::SurfaceKind;
    let surface = b.face(f)?.surface.as_ref();
    // (a cylinder is a cone's kind)
    Ok(surface.is_some_and(|s| {
        matches!(
            s.kind(),
            SurfaceKind::Sphere(_) | SurfaceKind::Cone(_) | SurfaceKind::Torus(_)
        )
    }))
}

/// The parameter of the point of `curve` on `[t0, t1]` nearest `p`, and that point, by
/// Gauss-Newton steps on `(E - p) . E'` from `guess` (each step `(p - E) . E' / |E'|^2`, along
/// the tangent: Newton's own denominator `|E'|^2 + (E - p) . E''` can vanish or turn negative on a
/// short, sharply curved knot span, where Gauss-Newton still moves toward `p`).
///
/// `Ok(None)` where the solve cannot move from an iterate: the derivative there is zero or
/// not finite (a parametric singularity, as at the end of an edge parametrised by `sqrt s`).
/// The caller then solves again from another seed, or refuses; the guess is never returned
/// as if it were the nearest point.
///
/// # Errors
///
/// The curve's evaluation errors, and [`SolidError::Mass`] when the evaluation returns no
/// derivative.
fn nearest_on_edge(
    k: &Kernel,
    curve: &Curve,
    t0: f64,
    t1: f64,
    p: Vec3,
    guess: f64,
) -> Result<Option<(f64, Vec3)>> {
    // (max then min: no panic on an inverted or NaN range)
    let mut t = guess.max(t0).min(t1);
    let mut nearest = p;
    for _ in 0..64 {
        let e = curve.evaluate(k, t, 1, true, false)?;
        let (Some(&ep), Some(&d1)) = (e.first(), e.get(1)) else {
            return Err(defect(SHORT_EVALUATION));
        };
        let df = d1.dot(d1);
        let f = (ep - p).dot(d1);
        // written so a NaN stops the solve
        if !(df > 0.0 && df.is_finite() && f.is_finite()) {
            return Ok(None);
        }
        let next = (t - f / df).max(t0).min(t1);
        let step = (next - t).abs();
        t = next;
        // (the step from it is the last one, of a rounding, or the solve ran out of steps)
        nearest = ep;
        if step <= 1e-15 * (1.0 + t.abs()) {
            break;
        }
    }
    Ok(Some((t, nearest)))
}

/// The grid of nearest points along each strip (see [`gap_closure`]).
const CLOSURE_GRID: u32 = 64;

/// Whether the strip from `trim` on a face of `surface` to the edge curve `curve` on
/// `[e0, e1]` is polynomial of degree at most 2 along the trim between its breaks, for any
/// correspondence linear there: the face a plane (a bilinear, non-rational patch), the
/// trim a non-rational line in its uv (polynomial between its knots, which break the
/// strip), so the trim's image is of degree 2 at most, and the edge non-rational of degree
/// 1 or 2 with no knot inside `[e0, e1]`. A curve whose degree, weights or knots cannot be
/// read is not shown polynomial, and its strip keeps the grid.
fn polynomial_strip(
    k: &Kernel,
    surface: &Surface,
    trim: &Curve,
    curve: &Curve,
    (e0, e1): (f64, f64),
) -> bool {
    use crate::surface::surface::SurfaceKind;
    let straight_trim = straight(trim);
    let polynomial_edge =
        matches!(curve.degree(), Ok(1 | 2)) && matches!(curve.is_rational(), Ok(false));
    let one_span = curve
        .knots(k, Some(&Extent1d::from_min_max(e0, e1)))
        .is_ok_and(|(knots, _)| !knots.iter().any(|&t| t > e0.min(e1) && t < e0.max(e1)));
    matches!(surface.kind(), SurfaceKind::Plane(_)) && straight_trim && polynomial_edge && one_span
}

/// The points of a polynomial strip's ([`polynomial_strip`]) correspondence `table`
/// (trim parameter, edge parameter; the grid of [`gap_closure`], ascending in the first)
/// where it bends: its ends, and each point off the chord of the points kept either side
/// of it by more than `EFF_ZERO` of the edge's parameter `span`. A run of points on its
/// chord is one piece of the correspondence, not one per grid step: on a plane's straight
/// edge, whose trim runs along it at its rate, the whole strip.
///
/// The closure the strip adds is then that of the grid to rounding. Its integrand (the
/// volume group's `x . (X_tau x X_w)` up to the second moments' `x^2 x . (X_tau x X_w)`,
/// `X = (1 - w) P + w E(S(tau))`) is a polynomial in `tau` of degree `5 m - 1 = 9` where
/// the trim's image `P` and the edge's `E(S(tau))` are of degree `m = 2`, which the 7-point
/// Kronrod rule (exact to degree 10) integrates exactly on every piece, so the run's
/// integral is the same in one piece or in many. And the kept correspondence `S` is the
/// table's `T` to within `d = EFF_ZERO span` (linear between their points, each dropped
/// point within `d` of `S`'s chord through it; the ends the same): their strips share
/// the trim's image, the edge and the end rulings, so the difference of their integrals of
/// a field is the integral of its divergence over the region
/// `H(tau, w, s) = (1 - w) P + w E(T + s (S - T))` between them (Stokes), with
/// `|H_s| <= w |E'| d` and `|H_w| <= W + |E'| d` for a strip `W` wide: at most about
/// `(L_P + L_E) (W + |E'| d) |E'| d / 2`, the `L` the lengths of the trim's image and of the
/// edge, where `|E'| d` is about `EFF_ZERO` of the edge's length and `W` at most the edge's
/// tolerance: `1e-12 tol R^2` on a body of size `R`, below the volume's rounding. (No width
/// at the grid's points is no such certificate: a fitted edge and its fitted trim can
/// meet at the grid's points and part between them, and an integrand that is not
/// polynomial integrates to another value in one piece than in 64, within the
/// integration's accuracy, not its rounding.)
fn correspondence_bends(table: &[(f64, f64)], span: f64) -> Vec<(f64, f64)> {
    let tol = EFF_ZERO * span.abs();
    // whether every point strictly between `a` and `z` lies within `tol` of their chord
    // (a chord of no width in the trim's parameter keeps its points)
    let on_chord = |a: usize, z: usize| -> bool {
        let (Some(&(ta, sa)), Some(&(tz, sz))) = (table.get(a), table.get(z)) else {
            return false;
        };
        let width = tz - ta;
        if width.is_nan() || width <= 0.0 {
            return false;
        }
        table.get(a + 1..z).is_some_and(|inner| {
            inner.iter().all(|&(t, s)| {
                let chord = sa + (sz - sa) * ((t - ta) / width);
                (s - chord).abs() <= tol
            })
        })
    };
    let mut kept: Vec<(f64, f64)> = table.first().copied().into_iter().collect();
    let mut anchor = 0usize;
    // the run from `anchor` reaches `end` while its points lie on the chord to `end`
    for end in 2..table.len() {
        if !on_chord(anchor, end) {
            anchor = end - 1;
            kept.extend(table.get(anchor).copied());
        }
    }
    if table.len() > 1 {
        kept.extend(table.last().copied());
    }
    kept
}

/// One edge use of a loop, in the direction of its edge: its UV trim, its edge's curve
/// on the edge's interval (`None` for an edge without a curve: the vertex), and the
/// points at the loop's start and end of it.
struct ClosureSide {
    trim: Curve,
    edge: Option<(Curve, f64, f64)>,
    vertex: Vec3,
    same: bool,
    trim_ends: [Vec3; 2],
    edge_ends: [Vec3; 2],
    /// The surface's unit normals at `trim_ends`.
    normal_ends: [Vec3; 2],
    /// The edge's tolerance.
    tolerance: f64,
}

/// The side of a UV line the face's boundary fills a gap with (#16735): no edge, so it
/// closes as a cone onto `vertex`, the corner's; the line runs the loop's way.
fn gap_side(trim: Curve, vertex: Vec3) -> ClosureSide {
    ClosureSide {
        trim,
        edge: None,
        vertex,
        same: true,
        trim_ends: [vertex; 2],
        edge_ends: [vertex; 2],
        normal_ends: [Vec3::ZERO; 2],
        tolerance: 0.0,
    }
}

/// Not upstream: [`kronrod_integrate`]'s accepted pieces of the integral of `integrand`
/// ([`STRIP_VALUES`]: a closure strip's column) from `a` to `b`, handed to `accept` in the order it
/// adds them up ([`kronrod_parts_with`]).
fn kronrod_parts<F>(
    k: &Kernel,
    a: f64,
    b: f64,
    accuracy: f64,
    scale: &[f64],
    accept: &mut dyn FnMut(&[f64]),
    integrand: F,
) -> Result<()>
where
    F: FnMut(f64, &mut [f64]) -> Result<()>,
{
    kronrod_parts_with(
        (&KRONROD_NODES, &KRONROD_WEIGHTS, &GAUSS_WEIGHTS),
        k,
        (a, b),
        accuracy,
        scale,
        STRIP_VALUES,
        integrand,
        accept,
    )
}

/// Not upstream: a closure strip's `pieces`, each integrated by `piece` (its accepted parts
/// handed on in order, [`kronrod_parts`]), added into `strip` part after part, piece after
/// piece. With [`PIECES_BESIDE`] pieces or more, from an item of a nesting call (a face of
/// [`summands_beside`]), the pieces are worked out beside each other
/// ([`crate::beside::work_beside_within`]) and their parts and counts then taken here in
/// order; else, or where a piece fails there, each is worked out here as it comes. Either
/// way the strip is added up from the same parts in the same order, so it is the same to the
/// bit, and so is every count.
fn strip_pieces<P: Sync>(
    k: &Kernel,
    pieces: &[P],
    strip: &mut [f64; STRIP_VALUES],
    piece: impl Fn(&Kernel, &P, &mut dyn FnMut(&[f64])) -> Result<()> + Sync,
) -> Result<()> {
    let mut add = |part: &[f64]| {
        for (o, x) in strip.iter_mut().zip(part) {
            *o += *x;
        }
    };
    if pieces.len() >= PIECES_BESIDE && !crate::beside::declines_within(k) {
        let made = crate::beside::work_beside_within(k, pieces.len(), |wk, i| {
            let mut parts: Vec<f64> = Vec::new();
            piece(wk, pieces.get(i)?, &mut |part| {
                parts.extend_from_slice(part);
            })
            .ok()?;
            Some(parts)
        });
        if let Some(made) = made.filter(|made| made.iter().all(|(parts, _)| parts.is_some())) {
            for (parts, counted) in made {
                k.work_counters.add_counted(&counted);
                for part in parts.unwrap_or_default().chunks_exact(STRIP_VALUES) {
                    add(part);
                }
            }
            return Ok(());
        }
    }
    for p in pieces {
        piece(k, p, &mut add)?;
    }
    Ok(())
}

/// What [`gap_closure`] closes.
#[derive(Clone, Copy)]
struct Closes {
    volume: bool,
    area: bool,
}

/// Not upstream (#16735): the volume group of the strips and corners closing face `f`'s
/// trims onto its edges' curves and vertices (see above), its area vectors the face's
/// surface normal's way round, relative to `origin`; the strips integrated along the
/// trims by [`kronrod_integrate`] to `accuracy` with the error scales of the face's own
/// integration (`estimated_area`, see [`boundary_properties`]).
///
/// Not upstream (#40552): with `closes.area`, also the strips' and corners' area on the surface and
/// its first moments ([`area_column`]; no other area moment), and whether they stand: the area is
/// left out, and `false` returned, where a strip is wider than its edge's tolerance at one of the
/// grid's points, as the edge is then not the trim's, or the edge lies more than
/// [`EDGE_OFF_SURFACE`] off the surface there, or a corner's ends are not [`at_corner`]. The strips
/// along straight trims add no area ([`closes_area`]). They never split a strip's pieces, so the volume group is the same to the bit
/// with them and without. Without `closes.volume` the volume group is not worked out, nor any strip
/// along a straight trim.
///
/// # Errors
///
/// Those of the evaluations; [`SolidError::Mass`] for a missing surface, UV trim or
/// vertex.
#[allow(clippy::too_many_arguments)] // the face's integration's inputs and what to close
fn gap_closure(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    f: FaceId,
    origin: Point3,
    accuracy: f64,
    estimated_area: f64,
    closes: Closes,
) -> Result<(PreciseProperties, bool)> {
    use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    use crate::nurbs::knots::Side;
    use crate::topology::edgeuse::{p1 as eu1, p3 as eu3};
    let fu = crate::topology::face::p2::upward_faceuse(b, f)?
        .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceWithoutFaceuse))?;
    let mut pools = Vec::new();
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        if crate::topology::loopuse::is_vertex_loopuse(b, lu)? {
            continue;
        }
        let mut sides = Vec::new();
        for eu in eu1::loopuse_edgeuses(b, lu)? {
            let same = eu1::orientation(b, eu)? == OrientType::Same;
            if eu1::uv_trim_curve(b, eu)?.0.is_none() {
                match b {
                    QueryTopology::Mutable(b) => {
                        eu3::get_or_create_uv_trim_curve(k, b.edit()?, eu, false, false, true)?
                            .status?;
                    }
                    QueryTopology::Prepared(_) | QueryTopology::Requested(..) => {
                        return Err(SolidError::PreparationRequired { operation: OP });
                    }
                }
            }
            let trim = eu1::uv_trim_curve(b, eu)?.0.cloned().ok_or_else(|| {
                null_defect(
                    "the edge use has no UV trim just after it was made where it was \
                         missing",
                )
            })?;
            let vu = b
                .edgeuse(eu)?
                .vertexuse
                .ok_or_else(|| SolidError::mass(OP, MassFailure::EdgeuseWithoutVertexuse))?;
            let v = b
                .vertexuse(vu)?
                .vertex
                .ok_or_else(|| SolidError::mass(OP, MassFailure::VertexuseWithoutVertex))?;
            let vertex = b.vertex(v)?.point;
            let e = eu1::edge(b, eu)?
                .ok_or_else(|| SolidError::mass(OP, MassFailure::EdgeuseWithoutEdge))?;
            let (ivl, tolerance) = (b.edge(e)?.interval, b.edge(e)?.tolerance);
            let edge = edge::curve(b, e)?.map(|c| (c.clone(), ivl.min(), ivl.max()));
            sides.push((
                eu,
                Some(ClosureSide {
                    trim,
                    edge,
                    vertex,
                    same,
                    trim_ends: [vertex; 2],
                    edge_ends: [vertex; 2],
                    normal_ends: [Vec3::ZERO; 2],
                    tolerance,
                }),
            ));
        }
        pools.push(sides);
    }
    // The face is integrated over its oriented trim boundary ([`boundary`]), which fills a
    // UV gap between consecutive trims (a surface singularity, or a trim ending short of the
    // next) with a UV line. Such a line's image is part of the face's boundary but of no
    // edge use: it closes as a cone onto the corner's vertex, as a side without an edge
    // curve does, so every piece of the boundary the face integral runs along is closed.
    let mut integrated = closed_boundary(k, b, f)?;
    // on trims moved onto a closed surface's range, as the face's integral is
    // ([`period_shift`])
    let shift = match b.face(f)?.surface.as_ref() {
        Some(surface) => period_shift(surface, &integrated.curves)?,
        None => None,
    };
    if let Some(shift) = shift {
        for c in &mut integrated.curves {
            shifted(k, c, &shift)?;
        }
        for (_, side) in pools.iter_mut().flatten() {
            if let Some(side) = side {
                shifted(k, &mut side.trim, &shift)?;
            }
        }
    }
    let mut at_curve = 0usize;
    let mut counts = integrated.loops.iter();
    let mut loops: Vec<Vec<ClosureSide>> = Vec::new();
    for mut pool in pools {
        let Some(&count) = counts.next() else {
            // a loop the boundary does not integrate keeps its edge uses' order
            loops.push(pool.into_iter().filter_map(|(_, side)| side).collect());
            continue;
        };
        let curves = at_curve..at_curve + count;
        at_curve += count;
        let mut closed = Vec::new();
        let mut gaps = Vec::new();
        for j in curves {
            match integrated.edgeuses.get(j) {
                Some(Some(eu)) => {
                    // the side of this boundary curve's own edge use, whatever its place
                    // in the loop; the gap lines before it end at its vertex
                    // (taken once: a second curve of the same edge use finds it gone)
                    let Some(side) = pool
                        .iter_mut()
                        .find(|(id, _)| id == eu)
                        .and_then(|(_, side)| side.take())
                    else {
                        return Err(defect(BOUNDARY_LOOPS));
                    };
                    for trim in core::mem::take(&mut gaps) {
                        closed.push(gap_side(trim, side.vertex));
                    }
                    closed.push(side);
                }
                Some(None) => {
                    let trim = integrated
                        .curves
                        .get(j)
                        .cloned()
                        .ok_or_else(|| defect(BOUNDARY_LOOPS))?;
                    gaps.push(trim);
                }
                None => {
                    return Err(defect(BOUNDARY_LOOPS));
                }
            }
        }
        // gap lines after the last trim close the loop at its first side's vertex
        if let Some(first) = closed.first().map(|s: &ClosureSide| s.vertex) {
            for trim in core::mem::take(&mut gaps) {
                closed.push(gap_side(trim, first));
            }
        }
        if pool.iter().any(|(_, side)| side.is_some()) {
            return Err(defect(BOUNDARY_LOOPS));
        }
        loops.push(closed);
    }
    let surface = b
        .face(f)?
        .surface
        .clone()
        .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceWithoutSurface))?;
    // continued past its domain where the face's integration continues it, so the strips
    // start on the curves the face's Green integral runs along
    let _unclamped = Unclamped::where_trims_may_leave(k, &surface, &integrated.curves)?;
    // The surface's v knot lines: a strip, like the face's own trim pieces
    // ([`boundary_properties`]), ends where its trim crosses a surface knot line in either
    // direction, as the trim image's derivative `su u' + sv v'` need not be smooth there.
    // Taken over the whole real line, end knots included: `trim_curve_breaks` keeps only
    // the lines strictly inside each trim's box, and a trim that leaves a clamped domain
    // still breaks at a line it crosses there.
    let v_lines = surface_knots_inside(
        k,
        &surface,
        SurfParamType::V,
        f64::NEG_INFINITY,
        f64::INFINITY,
    )?;
    // the surface as the face's integrand evaluates it (`OdeIsoCurveLength`): the point,
    // then the u and v derivatives
    // (on the kernel given: a strip's pieces may be worked out beside each other)
    let at = |k: &Kernel, uv: Vec3| -> Result<(Vec3, Vec3, Vec3)> {
        let flags = EvaluateFlags {
            u_side: Side::Left,
            v_side: Side::Left,
            only_upper_half: true,
            non_zero_tangents: true,
        };
        let mut pv = [[Vec3::ZERO; 2]; 2];
        surface.evaluate_simple_first_into(
            k,
            crate::geom::vector2d::Point2::new(uv.x, uv.y),
            flags,
            &mut pv,
        )?;
        let [[p, sv], [su, _]] = pv;
        Ok((p, su, sv))
    };
    let missing = || null_defect(SHORT_EVALUATION);
    // the face integration's error scales: a length per extra dimension
    let length = (10.0 * estimated_area.sqrt())
        .max(face_box(k, b, f)?.min_distance(&Extent3d::from_point(origin)));
    let area_scale = estimated_area / 10.0;
    let mut scale = [area_scale * length; STRIP_VALUES];
    for (i, s) in scale.iter_mut().enumerate().skip(1) {
        *s = match i {
            1..=3 => area_scale * det::powi(length, 2),
            4..=12 => area_scale * det::powi(length, 3),
            // the area's never split a piece (#40552)
            _ => BIG_DOUBLE,
        };
    }
    let accuracy = if accuracy < EFF_ZERO {
        EFF_ZERO_SQ
    } else {
        accuracy
    };
    let mut sum = [0.0_f64; 13];
    let mut area_sum = [0.0_f64; 4];
    // whether every strip lies along the surface, within its edge's tolerance
    let mut within = true;
    for sides in &mut loops {
        // the strips, each along its edge's direction
        for side in sides.iter_mut() {
            let ivl = side.trim.natural_interval();
            let (c0, c1) = (ivl.min(), ivl.max());
            let (p0, su0, sv0) = at(k, side.trim.evaluate_point(k, c0)?)?;
            let (p1, su1, sv1) = at(k, side.trim.evaluate_point(k, c1)?)?;
            let (n0, n1) = if closes.area {
                (unit_normal(su0, sv0), unit_normal(su1, sv1))
            } else {
                (Vec3::ZERO, Vec3::ZERO)
            };
            side.normal_ends = if side.same { [n0, n1] } else { [n1, n0] };
            let Some((curve, e0, e1)) = &side.edge else {
                // no edge curve: the strip is the cone from the trim to the vertex
                let v = side.vertex;
                side.trim_ends = if side.same { [p0, p1] } else { [p1, p0] };
                if closes.area {
                    // (a cone wider than a corner is no strip along the surface)
                    let middle = at(k, side.trim.evaluate_point(k, 0.5 * (c0 + c1))?)?.0;
                    within &= [p0, middle, p1].iter().all(|p| at_corner(*p, v));
                }
                let mut strip = [0.0; STRIP_VALUES];
                let breaks = trim_curve_breaks(k, &side.trim, &surface, &v_lines)?;
                let pieces: Vec<(f64, f64)> = breaks
                    .windows(2)
                    .filter_map(|piece| match piece {
                        [lo, hi] if hi.partial_cmp(lo) == Some(std::cmp::Ordering::Greater) => {
                            Some((*lo, *hi))
                        }
                        _ => None,
                    })
                    .collect();
                let trim = &side.trim;
                strip_pieces(k, &pieces, &mut strip, |k, &(lo, hi), accept| {
                    kronrod_parts(k, lo, hi, accuracy, &scale, accept, |t, dy| {
                        k.work_counters.add_mass_closure_evaluation();
                        let d = trim.evaluate(k, t, 1, true, false)?;
                        let (Some(&uv), Some(&duv)) = (d.first(), d.get(1)) else {
                            return Err(missing());
                        };
                        let (p, su, sv) = at(k, uv)?;
                        let zero = Vec3::new(0.0, 0.0, 0.0);
                        let rails = (p - origin, su * duv.x + sv * duv.y, v - origin, zero);
                        strip_column(rails, closes, unit_normal(su, sv), dy);
                        Ok(())
                    })
                })?;
                let sigma = if side.same { 1.0 } else { -1.0 };
                for (o, v) in sum.iter_mut().chain(area_sum.iter_mut()).zip(strip) {
                    *o -= sigma * v;
                }
                continue;
            };
            let (e0, e1) = (*e0, *e1);
            let ea = curve.evaluate_point(k, e0)?;
            let eb = curve.evaluate_point(k, e1)?;
            side.trim_ends = if side.same { [p0, p1] } else { [p1, p0] };
            side.edge_ends = if side.same { [ea, eb] } else { [eb, ea] };
            // a straight trim is its edge: it closes no area
            let area = closes.area && !straight(&side.trim);
            if !(closes.volume || area) {
                continue;
            }
            // The strip's correspondence t(tau) from the trim's parameter to the edge's:
            // the ends to the ends, and between them on a grid the nearest points,
            // marched from one to the next; linear between the grid's points, so the
            // strip is one continuous ruled surface whose derivative is exact, joined to
            // the edge curve end to end, whatever the nearest points' accuracy.
            let grid = CLOSURE_GRID;
            let mut table = vec![(c0, e0)];
            let mut last = e0;
            for i in 1..grid {
                let tau = c0 + (c1 - c0) * f64::from(i) / f64::from(grid);
                let (p, su, sv) = at(k, side.trim.evaluate_point(k, tau)?)?;
                // marched from the last point; where that seed is singular (the edge's
                // end, for the first), from the grid point's share of the edge's interval;
                // singular from both, the strip is refused
                let share = e0 + (e1 - e0) * f64::from(i) / f64::from(grid);
                let nearest;
                (last, nearest) = match nearest_on_edge(k, curve, e0, e1, p, last)? {
                    Some(found) => found,
                    None => nearest_on_edge(k, curve, e0, e1, p, share)?
                        .ok_or_else(|| SolidError::mass(OP, MassFailure::EdgeCurveSingular))?,
                };
                if area {
                    let off = nearest - p;
                    within &= off.length() <= side.tolerance
                        && unit_normal(su, sv).dot(off).abs() <= EDGE_OFF_SURFACE;
                    if !(within || closes.volume) {
                        return Ok((PreciseProperties::default(), false));
                    }
                }
                table.push((tau, last));
            }
            table.push((c1, e1));
            // a polynomial strip is one piece where its correspondence does not bend
            let table = if polynomial_strip(k, &surface, &side.trim, curve, (e0, e1)) {
                correspondence_bends(&table, e1 - e0)
            } else {
                table
            };
            // pieces between the grid's points, the trim's knots and its crossings of the
            // surface's knot lines; a trim without knots (a B-spline missing its NURB) is
            // malformed: its error is the volume's
            let mut breaks: Vec<f64> = trim_curve_breaks(k, &side.trim, &surface, &v_lines)?
                .into_iter()
                .filter(|&t| t > c0 && t < c1)
                .collect();
            breaks.extend(table.iter().map(|&(tau, _)| tau));
            breaks.sort_by(f64::total_cmp);
            breaks.dedup();
            let mut strip = [0.0; STRIP_VALUES];
            let closes = Closes { area, ..closes };
            // each piece with the grid segment holding it: its start, the edge's parameter
            // there and the segment's slope
            let pieces: Vec<[f64; 5]> = breaks
                .windows(2)
                .filter_map(|piece| {
                    let [lo, hi] = piece else { return None };
                    let mid = 0.5 * (lo + hi);
                    let j = table
                        .partition_point(|&(tau, _)| tau <= mid)
                        .saturating_sub(1);
                    let (Some(&(ta, sa)), Some(&(tb, sb))) = (table.get(j), table.get(j + 1))
                    else {
                        return None;
                    };
                    let slope = if tb > ta { (sb - sa) / (tb - ta) } else { 0.0 };
                    Some([*lo, *hi, ta, sa, slope])
                })
                .collect();
            let trim = &side.trim;
            strip_pieces(
                k,
                &pieces,
                &mut strip,
                |k, &[lo, hi, ta, sa, slope], accept| {
                    kronrod_parts(k, lo, hi, accuracy, &scale, accept, |tau, dy| {
                        k.work_counters.add_mass_closure_evaluation();
                        let d = trim.evaluate(k, tau, 1, true, false)?;
                        let (Some(&uv), Some(&duv)) = (d.first(), d.get(1)) else {
                            return Err(missing());
                        };
                        let (p, su, sv) = at(k, uv)?;
                        let dp = su * duv.x + sv * duv.y;
                        let t = sa + (tau - ta) * slope;
                        let e = curve.evaluate(k, t, 1, true, false)?;
                        let (Some(&ep), Some(&de)) = (e.first(), e.get(1)) else {
                            return Err(missing());
                        };
                        let rails = (p - origin, dp, ep - origin, de * slope);
                        strip_column(rails, closes, unit_normal(su, sv), dy);
                        Ok(())
                    })
                },
            )?;
            // the strip's area vector X_tau x X_w runs against the face's along the trim
            let sigma = if side.same { 1.0 } else { -1.0 };
            for (o, v) in sum.iter_mut().chain(area_sum.iter_mut()).zip(strip) {
                *o -= sigma * v;
            }
        }
        // the corners: from the end of one trim to the start of the next
        for (side, next) in sides.iter().zip(sides.iter().cycle().skip(1)) {
            let [_, q_end] = side.trim_ends;
            let [_, e_end] = side.edge_ends;
            let [q_start, _] = next.trim_ends;
            let [e_start, _] = next.edge_ends;
            let polygon = [q_end, e_end, next.vertex, e_start, q_start];
            within &= polygon.iter().all(|p| at_corner(*p, next.vertex));
            let polygon = polygon.map(|p| p - origin);
            if closes.volume {
                polygon_closure(&polygon, &mut sum);
            }
            if closes.area {
                let ([_, n_end], [n_start, _]) = (side.normal_ends, next.normal_ends);
                let normal = if n_end == Vec3::ZERO { n_start } else { n_end };
                for (o, v) in area_sum.iter_mut().zip(polygon_area(&polygon, normal)) {
                    *o += v;
                }
            }
        }
    }
    let mut out = PreciseProperties::default();
    let [vol, m4x, m4y, m4z, m5x, m5y, m5z, m6x, m6y, m6z, m7x, m7y, m7z] = sum;
    out.volume = vol;
    let closed = closes.area && within;
    let [m0, _, _, _, m4, m5, m6, m7] = &mut out.moments;
    if closed {
        let [area, x, y, z] = area_sum;
        out.area = area;
        *m0 = Vec3::new(x, y, z);
    }
    *m4 = Vec3::new(m4x, m4y, m4z);
    *m5 = Vec3::new(m5x, m5y, m5z);
    *m6 = Vec3::new(m6x, m6y, m6z);
    *m7 = Vec3::new(m7x, m7y, m7z);
    Ok((out, closed))
}

/// [`gap_closure`]'s strip column over the rails `(a, da, c, dc)` into `dy`: the volume group
/// ([`ruled_column`]) and the area seen along `normal` ([`area_column`]), each where `closes` has
/// it; what is not worked out stays as it is, zero.
fn strip_column(
    (a, da, c, dc): (Vec3, Vec3, Vec3, Vec3),
    closes: Closes,
    normal: Vec3,
    dy: &mut [f64],
) {
    if closes.volume {
        let mut col = [0.0; 13];
        ruled_column(a, da, c, dc, 1.0, &mut col);
        for (o, v) in dy.iter_mut().zip(col) {
            *o = v;
        }
    }
    if closes.area {
        let col = area_column(a, da, c, dc, normal);
        for (o, v) in dy.iter_mut().skip(13).zip(col) {
            *o = v;
        }
    }
}
/// `SmBrep::ComputePreciseProperties`, including density attributes and wire/point solids.
/// Missing UV trim curves of the integrated faces are made on `b`.
///
/// Not upstream (#16735): each volume-bounding face is closed onto its edges' curves and
/// vertices, and integrated on its surface continued past its domain where its trims leave
/// it and the continuation is certified. Known limit: a face whose trims leave its domain
/// but whose continuation is not certified is integrated clamped, as upstream does, and
/// keeps that integration's first-order, origin-dependent volume error; no bound for it is
/// reported (see `Unclamped::where_trims_may_leave`).
pub fn brep_properties(
    k: &Kernel,
    b: &mut Brep,
    accuracy: f64,
    origin: Point3,
    behavior: MassPropertyBehavior,
    attributes: &PropertyAttributes<'_>,
) -> Result<PreciseProperties> {
    let bbox = qbrep::calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?;
    brep_properties_in_box(k, b, accuracy, origin, behavior, attributes, &bbox)
}
/// [`brep_properties`] with the body's box given: its largest side sets every face's
/// error scale (not upstream: [`brep_properties`] takes the loose box, whose arc of a large
/// circle reaches a quarter of that circle away, #17361).
pub fn brep_properties_in_box(
    k: &Kernel,
    b: &mut Brep,
    accuracy: f64,
    origin: Point3,
    behavior: MassPropertyBehavior,
    attributes: &PropertyAttributes<'_>,
    bbox: &Extent3d,
) -> Result<PreciseProperties> {
    properties_in_box(
        k,
        &mut QueryTopology::Mutable(b.into()),
        accuracy,
        origin,
        behavior,
        attributes,
        bbox,
        None,
    )
}

/// [`brep_properties_in_box`] and its summands: each face use's, closure's and wire
/// edge's contribution as it is added to the total, in order (the rounding of the total is at most `gamma_(n-1)` times the sum of the
/// summands' magnitudes, per component). The total is the same, bit for bit.
///
/// # Errors
///
/// Those of [`brep_properties_in_box`]; [`SolidError::Unsupported`] for a body with a
/// shell vertex, whose ball is not recorded as a summand.
#[doc(hidden)] // (for the goldens' rounding bounds; the kernel itself does not call it)
pub fn brep_properties_in_box_terms(
    k: &Kernel,
    b: &mut Brep,
    accuracy: f64,
    origin: Point3,
    behavior: MassPropertyBehavior,
    attributes: &PropertyAttributes<'_>,
    bbox: &Extent3d,
) -> Result<(PreciseProperties, Vec<PreciseProperties>)> {
    let mut terms = Vec::new();
    let total = properties_in_box(
        k,
        &mut QueryTopology::Mutable(b.into()),
        accuracy,
        origin,
        behavior,
        attributes,
        bbox,
        Some(&mut terms),
    )?;
    Ok((total, terms))
}

/// Pushes on `terms`, when recording, the summand `add` adds to a zero total.
fn record(
    terms: &mut Option<&mut Vec<PreciseProperties>>,
    add: impl FnOnce(&mut PreciseProperties),
) {
    if let Some(terms) = terms.as_deref_mut() {
        let mut term = PreciseProperties::default();
        add(&mut term);
        terms.push(term);
    }
}

/// One of a face's summands in [`properties_in_box`]'s total, as it is added: all of a face
/// use's properties, or of a volume-separating one only those [`add_selected`] selects;
/// with the density its mass is taken at.
enum Summand {
    /// [`add`] of the properties at the density.
    All(PreciseProperties, f64),
    /// [`add_selected`] of the properties at the density, its volume and its area.
    Selected(PreciseProperties, f64, bool, bool),
}

impl Summand {
    fn add_to(&self, total: &mut PreciseProperties) {
        match self {
            Self::All(delta, density) => add(total, delta, *density),
            Self::Selected(delta, density, volume, area) => {
                add_selected(total, delta, *density, *volume, *area);
            }
        }
    }
}

/// One use of a face that [`properties_in_box`] integrates, as [`face_uses`] decides it.
struct FaceUse {
    orientation: OrientType,
    /// whether its volume enters (of a volume-separating face's use)
    volume: bool,
    /// whether its area enters (of a volume-separating face's use)
    area: bool,
    /// whether the face's closure onto its edges (#16735) is made after its integration
    closure: bool,
}

/// Which uses of face `f` [`properties_in_box`] integrates, in order, at `mass` (density,
/// thickness), and whether the face separates two regions: both uses of a separating face
/// whose volume or area enters, the first one that enters else; read from the body alone.
fn face_uses(
    b: &QueryTopology<'_>,
    f: FaceId,
    mass: Vec3,
    behavior: MassPropertyBehavior,
) -> Result<(bool, Vec<FaceUse>)> {
    let up = b
        .face(f)?
        .faceuse
        .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceWithoutFaceuse))?;
    let mate = b
        .faceuse(up)?
        .mate
        .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceuseWithoutMate))?;
    let mut separating = faceuse_region(b, up)? != faceuse_region(b, mate)?;
    let mut uses = Vec::new();
    // the face's closure onto its edges (#16735), made once for both its uses
    let mut closure = false;
    for (j, fu) in [up, mate].into_iter().enumerate() {
        let mut do_area = false;
        let mut do_volume = false;
        if behavior.face_volume == 1 {
            separating = false;
        }
        if !separating && mass.y > EFF_ZERO && j == 0 {
            do_area = true;
        }
        match behavior.face_area {
            0 => {
                let other = b
                    .faceuse(fu)?
                    .mate
                    .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceuseWithoutMate))?;
                if !region_void(b, faceuse_region(b, fu)?)?
                    && region_void(b, faceuse_region(b, other)?)?
                {
                    do_area = true;
                }
            }
            1 => {
                if j == 0 {
                    do_area = true;
                }
            }
            2 => do_area = true,
            _ => {}
        }
        if behavior.face_volume == 0 && !region_void(b, faceuse_region(b, fu)?)? {
            do_volume = true;
        }
        if !(do_area || do_volume) {
            continue;
        }
        if separating || mass.y > EFF_ZERO {
            let made_here = separating && do_volume && !closure;
            closure |= made_here;
            uses.push(FaceUse {
                orientation: b.faceuse(fu)?.orientation,
                volume: do_volume,
                area: do_area,
                closure: made_here,
            });
            if !separating {
                break;
            }
        }
    }
    Ok((separating, uses))
}

/// Face `f`'s summands in [`properties_in_box`]'s total, in the order they are added: each
/// use's properties ([`face_uses`]) and a separating face's closure onto its edges
/// (#16735), at `mass` (density, thickness).
#[allow(clippy::too_many_arguments)] // properties_in_box's inputs, the face and its mass
fn face_summands(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    f: FaceId,
    mass: Vec3,
    behavior: MassPropertyBehavior,
    accuracy: f64,
    origin: Point3,
    estimated: f64,
) -> Result<Vec<Summand>> {
    let (separating, uses) = face_uses(b, f, mass, behavior)?;
    let mut summands = Vec::new();
    let mut closure: Option<PreciseProperties> = None;
    for u in uses {
        // on the surface continued where the trims leave its domain, as its closure
        // strips are built (#16735)
        let delta = face_properties_in(
            k,
            b,
            f,
            u.orientation,
            accuracy,
            origin,
            estimated,
            if separating { 0.0 } else { mass.y },
            PPF_ALL,
            true,
            !behavior.close_gaps,
        )?;
        if !separating {
            summands.push(Summand::All(delta, mass.x));
            continue;
        }
        // Not upstream (WR-535, the fork's tangency-labs/smlib@d2d9586): the faceuse's
        // volume and mass enter only when it bounds a non void region, its area and area
        // moments only when the area behaviour selects it: a face between two solid
        // regions bounds both volumes but is no part of the area
        summands.push(Summand::Selected(delta, mass.x, u.volume, u.area));
        // Not upstream (#16735): the strips and corners closing the face onto its edges,
        // the use's way round as its volume
        if u.closure && behavior.close_gaps {
            // (#40552) the area too, where a solid's outside is counted once, by the use that is
            // closed: the closure of a face counted otherwise adds none
            let closes = Closes {
                volume: true,
                area: behavior.face_area == 0 && u.area && closes_area(b, f)?,
            };
            closure = Some(gap_closure(k, b, f, origin, accuracy, estimated, closes)?.0);
        } else if u.closure {
            make_closure_trims(k, b, f)?;
        }
        if let (true, Some(c)) = (u.volume, &closure) {
            let sign = if u.orientation == OrientType::Same {
                -1.0
            } else {
                1.0
            };
            let mut c = c.clone();
            c.volume *= sign;
            for m in c.moments.iter_mut().skip(4) {
                *m *= sign;
            }
            summands.push(Summand::Selected(c, mass.x, true, u.area));
        }
    }
    Ok(summands)
}

/// The UV trims [`properties_in_box`]'s face loop makes on a body taken mutably (where a
/// face's integration or closure finds one missing), made before any face is integrated, by
/// the same calls in the same order: face by face, each integrated use's trim boundary
/// ([`closed_boundary`]) and, after the use that makes it, the closure's ([`gap_closure`]'s
/// edge uses, then its boundary). The body is then as the loop leaves it. What a face's
/// integration reads of it (its own trims, surface, edge curves and vertices) a trim made
/// for another face does not change: a new trim writes its own edge use and raises its
/// edge's tolerance, which the integration does not read (a face's box only bounds its
/// distance from the origin, never past the body's size: `boundary_properties`' length).
fn make_trims_in_face_order(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    faces: &[FaceId],
    mass: Vec3,
    behavior: MassPropertyBehavior,
) -> Result<()> {
    for &f in faces {
        k.check_cancelled(OP)?;
        for u in face_uses(b, f, mass, behavior)?.1 {
            closed_boundary(k, b, f)?;
            if !u.closure {
                continue;
            }
            make_closure_trims(k, b, f)?;
        }
    }
    Ok(())
}

/// The UV trims [`gap_closure`] makes of face `f` on a body taken mutably, where they are
/// missing: its edge uses', then its boundary's.
fn make_closure_trims(k: &Kernel, b: &mut QueryTopology<'_>, f: FaceId) -> Result<()> {
    use crate::topology::edgeuse::{p1 as eu1, p3 as eu3};
    let fu = crate::topology::face::p2::upward_faceuse(b, f)?
        .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceWithoutFaceuse))?;
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        if crate::topology::loopuse::is_vertex_loopuse(b, lu)? {
            continue;
        }
        for eu in eu1::loopuse_edgeuses(b, lu)? {
            if eu1::uv_trim_curve(b, eu)?.0.is_some() {
                continue;
            }
            if let QueryTopology::Mutable(b) = b {
                eu3::get_or_create_uv_trim_curve(k, b.edit()?, eu, false, false, true)?.status?;
            }
        }
    }
    closed_boundary(k, b, f)?;
    Ok(())
}

/// The fewest faces [`summands_beside`] integrates on worker threads: below it a thread's
/// start costs about what a face's integration does.
const FACES_BESIDE: usize = 4;

/// Every face's [`face_summands`], in `faces`' order, worked out on worker threads beside
/// each other, where that is the same work as one face after another: on the body read only
/// (taken mutably, its missing UV trims made first, as the face loop makes them:
/// [`make_trims_in_face_order`]), so no face makes anything on it; no attribute of its own
/// on any face; and a helper that does not decline ([`crate::beside::declines`]: a cancel
/// token whose polls are counted, one thread: the browser build without its worker pool), asked before any trim is
/// made. A face's integration reads
/// the body and writes only its own surface's continuation flags ([`Unclamped`], each face
/// owning its surface, and its closure a copy of it) and the kernel's caches, whose hits are
/// what working them out gives; each worker has its own kernel ([`Kernel::metadata_view`]).
/// Each face's summands are then what [`face_summands`] makes of it alone, and
/// [`properties_in_box`] adds them in face order, so the total is the same, bit for bit. A
/// face's trim pieces are shared over the same workers once more ([`pieces_beside`],
/// [`crate::beside::work_beside_nesting`]), each piece's integral the same on any thread.
/// `None` where any of that does not hold, or making the trims or any face fails (a
/// cancellation, a failure of its own): the caller then integrates every face itself, one
/// after another, and fails where it fails.
#[allow(clippy::too_many_arguments)] // properties_in_box's inputs
fn summands_beside(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    faces: &[FaceId],
    attributes: &PropertyAttributes<'_>,
    behavior: MassPropertyBehavior,
    accuracy: f64,
    origin: Point3,
    estimated: f64,
) -> Option<Vec<Vec<Summand>>> {
    if faces.len() < FACES_BESIDE
        || crate::beside::declines(k)
        || faces
            .iter()
            .any(|&f| attributes.has_mass(EntityRef::Face(f)))
    {
        return None;
    }
    // (no face has a mass attribute: each face's is the behaviour's)
    let mass = {
        let mut m = Vec3::new(behavior.density, behavior.face_thickness, 0.0);
        if m.x < EFF_ZERO {
            m.x = 1.0;
        }
        m
    };
    if let QueryTopology::Mutable(_) = b {
        if !matches!(missing_uv_trim(b, None), Ok(None))
            && make_trims_in_face_order(k, b, faces, mass, behavior).is_err()
        {
            return None;
        }
    }
    let read: &Brep = b;
    let made = crate::beside::work_beside_nesting(k, faces.len(), |wk, i| {
        let &f = faces.get(i)?;
        face_summands(
            wk,
            &mut QueryTopology::Prepared(read),
            f,
            mass,
            behavior,
            accuracy,
            origin,
            estimated,
        )
        .ok()
    })?;
    let made: Vec<_> = made
        .into_iter()
        .map(|(summands, counted)| summands.map(|s| (s, counted)))
        .collect::<Option<_>>()?;
    // (the workers' work is the integration's: counted where it was made)
    Some(
        made.into_iter()
            .map(|(summands, counted)| {
                k.work_counters.add_counted(&counted);
                summands
            })
            .collect(),
    )
}

/// [`brep_properties_in_box`], recording its summands on `terms` when given.
/// Not upstream (#33013): how many times the volume the face summands' volumes may add up to,
/// by magnitude, before [`properties_in_box`] measures the body again turned
/// ([`cancelling_turn`]). Each summand is integrated to a share of its own size, so a volume
/// that is a small difference of large summands keeps their error: a body thin along a
/// direction off z, a ring 0.001 wide and 30000 across turned off its axis, came out 5%
/// small, and thinner ones negative.
const CANCELLING: f64 = 100.0;

/// The most the area's least spread may be, against its middle one, for a cancelling body to
/// be measured turned ([`cancelling_turn`]): the body is thin along that one direction. A
/// thin ring 30000 across and 0.001 thick has about (0.001 / 30000)^2; a shelled box about 1.
const THIN_ALONG_ONE: f64 = 1e-2;

/// Not upstream (#33013): a rotation, by its rows, that a body is measured turned by.
/// Upstream integrates the volume along z (the integrand `z n_z`), whose summands on a body
/// thin along another direction are its extent times its area, far above its volume, which
/// is their small difference; along the direction it is thin in they are of the size of the
/// volume. The body itself is turned, not each point the integrals evaluate: a point of a
/// body 30000 across carries a rounding of about 3e-12 in every coordinate, which along a
/// ring 0.001 deep is noise the faces' large Green's-theorem terms magnify a millionfold;
/// turned control points are one fixed perturbation of the body, which they do not.
/// Rotations keep the volume and the area; the moments come back by [`Turn::back`].
#[derive(Debug, Clone, Copy)]
struct Turn([Vec3; 3]);

impl Turn {
    /// The world's vector of `v`, a vector of this frame.
    fn vector_back(self, v: Vec3) -> Vec3 {
        let [r0, r1, r2] = self.0;
        r0 * v.x + r1 * v.y + r2 * v.z
    }

    /// The world's second moments of the frame's, given as their `(xx, yy, zz)` and
    /// `(yz, zx, xy)`: `R^T T R` for the rows `r_k` of `R`, the sum of `r_k (T r)_k^T`.
    fn tensor_back(self, diag: Vec3, off: Vec3) -> (Vec3, Vec3) {
        let [r0, r1, r2] = self.0;
        let u0 = r0 * diag.x + r1 * off.z + r2 * off.y;
        let u1 = r0 * off.z + r1 * diag.y + r2 * off.x;
        let u2 = r0 * off.y + r1 * off.x + r2 * diag.z;
        let diag = Vec3::new(
            r0.x * u0.x + r1.x * u1.x + r2.x * u2.x,
            r0.y * u0.y + r1.y * u1.y + r2.y * u2.y,
            r0.z * u0.z + r1.z * u1.z + r2.z * u2.z,
        );
        let off = Vec3::new(
            r0.y * u0.z + r1.y * u1.z + r2.y * u2.z,
            r0.z * u0.x + r1.z * u1.x + r2.z * u2.x,
            r0.x * u0.y + r1.x * u1.y + r2.x * u2.y,
        );
        (diag, off)
    }

    /// `p`, measured on the body turned about the origin, in the world's frame: its area
    /// and volume groups' first moments, second moments, products and axial moments
    /// turned back.
    fn back(self, p: &PreciseProperties) -> PreciseProperties {
        let mut out = p.clone();
        let [m0, m1, m2, m3, m4, m5, m6, m7] = &mut out.moments;
        for (first, diag, off, axial) in [(m0, m1, m2, m3), (m4, m5, m6, m7)] {
            *first = self.vector_back(*first);
            let (d, o) = self.tensor_back(*diag, *off);
            *diag = d;
            *off = o;
            *axial = Vec3::new(d.y + d.z, d.x + d.z, d.x + d.y);
        }
        out
    }

    /// The affine matrix ([`transform_matrix`]'s rows: the images of x, y and z, then the
    /// translation) of this rotation about `origin`.
    fn about(self, origin: Point3) -> [[f64; 4]; 4] {
        let [r0, r1, r2] = self.0;
        let o = origin - Point3::ZERO;
        let t = o - Vec3::new(r0.dot(o), r1.dot(o), r2.dot(o));
        [
            [r0.x, r1.x, r2.x, 0.0],
            [r0.y, r1.y, r2.y, 0.0],
            [r0.z, r1.z, r2.z, 0.0],
            [t.x, t.y, t.z, 1.0],
        ]
    }
}

/// Not upstream (#33013): the rotation [`properties_in_box`] measures the body again turned
/// by, for a `total` whose face summands' volumes add up, by magnitude, to `spread`: `None`
/// unless that is over [`CANCELLING`] times the volume and the body is thin along one
/// direction ([`THIN_ALONG_ONE`]). It turns to z the direction the
/// faces' area is least spread along (the smallest principal axis of the area's second
/// moments about its centroid, which no cancellation spoils), the one a thin body is thin
/// in, taken as the face direction in `axes` it is closest to where one is within `SNAP`:
/// the moments, integrated to a share of the box's size, leave that direction off by about
/// 1e-10 on a ring 30000 across, and its summands turned by it the size of that times its
/// extent. `None` where that direction is z already, or where it cannot be found.
fn cancelling_turn(total: &PreciseProperties, spread: f64, axes: &[Vec3]) -> Option<Turn> {
    // (1 - cos of the angle, about 1.4e-3 rad, within which a face direction is taken)
    const SNAP: f64 = 1e-6;
    let cancels = spread > CANCELLING * total.volume.abs();
    if !cancels || total.area.is_nan() || total.area <= 0.0 {
        return None;
    }
    let [m0, m1, m2, ..] = total.moments;
    let a = total.area;
    let c = m0 * (1.0 / a);
    let (xx, yy, zz) = (
        m1.x / a - c.x * c.x,
        m1.y / a - c.y * c.y,
        m1.z / a - c.z * c.z,
    );
    let (yz, zx, xy) = (
        m2.x / a - c.y * c.z,
        m2.y / a - c.z * c.x,
        m2.z / a - c.x * c.y,
    );
    let mut spread_of_area =
        Matrix::from_row_major(3, 3, vec![xx, xy, zx, xy, yy, yz, zx, yz, zz]).ok()?;
    // (eigenvalues ascending)
    let ([least_spread, middle_spread, _], [least, ..]) =
        spread_of_area.compute_3x3_eigen_vectors().ok()?;
    // Only a body thin along one direction is helped by the turn. One thin in every
    // direction (a shelled box, sheet metal) cancels as much along any direction, and its
    // area spreads about as far every way, so it keeps the single pass.
    // (a NaN spread is not thin)
    let thin_along_one = least_spread < THIN_ALONG_ONE * middle_spread;
    if !thin_along_one {
        return None;
    }
    let mut thin = least.unitize().ok()?;
    if let Some(exact) = axes
        .iter()
        .filter_map(|a| a.unitize().ok())
        .map(|a| if a.dot(thin) < 0.0 { -a } else { a })
        .max_by(|a, b| a.dot(thin).total_cmp(&b.dot(thin)))
    {
        if exact.dot(thin) > 1.0 - SNAP {
            thin = exact;
        }
    }
    if !(thin.x.is_finite() && thin.y.is_finite() && thin.z.is_finite())
        || thin.z.abs() > 1.0 - EFF_ZERO
    {
        return None;
    }
    // (a world axis well off `thin`: the one it has least of)
    let (ax, ay, az) = (thin.x.abs(), thin.y.abs(), thin.z.abs());
    let off = if ax <= ay && ax <= az {
        Vec3::new(1.0, 0.0, 0.0)
    } else if ay <= az {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let e0 = off.cross(thin).unitize().ok()?;
    Some(Turn([e0, thin.cross(e0), thin]))
}

/// The exact directions of the faces' surfaces: planes' normals, and the axes of cones,
/// cylinders and surfaces of revolution ([`cancelling_turn`]).
fn face_axes(b: &Brep) -> Result<Vec<Vec3>> {
    use crate::surface::surface::SurfaceKind;
    let mut axes = Vec::new();
    for f in faces(b)? {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        match surface.kind() {
            SurfaceKind::Plane(p) => axes.push(p.position().z_axis()),
            SurfaceKind::Cone(c) => axes.push(c.rev().position().z_axis()),
            SurfaceKind::SurfOfRevolution(r) => axes.push(r.position().z_axis()),
            _ => {}
        }
    }
    Ok(axes)
}

/// Whether `b` can be measured turned ([`turned_pass`]): no face, edge or vertex has a mass
/// attribute (its copy's entities are new, and the attributes are taken by entity), and no
/// vertex is a shell vertex (whose ball is taken about the world's origin).
fn turnable(b: &Brep, attributes: &PropertyAttributes<'_>) -> Result<bool> {
    for f in faces(b)? {
        if attributes.has_mass(EntityRef::Face(f)) {
            return Ok(false);
        }
    }
    for e in edges(b)? {
        if attributes.has_mass(EntityRef::Edge(e)) {
            return Ok(false);
        }
    }
    for v in vertices(b)? {
        if attributes.has_mass(EntityRef::Vertex(v)) || vertex::is_shell_vertex(b, v)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The properties of the body in `bbox` about `origin` ([`brep_properties_in_box`]), its
/// summands recorded on `terms`. Not upstream (#33013): where its face summands' volumes
/// cancel ([`cancelling_turn`]), the body is measured on a copy turned so it is thin along z
/// ([`turned_pass`]), and that measure, turned back, is the body's: the first pass only
/// decides that the body is measured turned. Where the turned measure fails (other than a
/// cancel or a spent work budget, which stop the measure), the first pass's is kept.
#[allow(clippy::too_many_arguments)] // brep_properties_in_box's inputs and the record
fn properties_in_box(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    accuracy: f64,
    origin: Point3,
    behavior: MassPropertyBehavior,
    attributes: &PropertyAttributes<'_>,
    bbox: &Extent3d,
    terms: Option<&mut Vec<PreciseProperties>>,
) -> Result<PreciseProperties> {
    let mut first = terms.as_ref().map(|_| Vec::new());
    let (total, spread) = properties_pass(
        k,
        b,
        accuracy,
        origin,
        behavior,
        attributes,
        bbox,
        first.as_mut(),
    )?;
    let turn = if spread > CANCELLING * total.volume.abs() && turnable(b, attributes)? {
        cancelling_turn(&total, spread, &face_axes(b)?)
    } else {
        None
    };
    let (total, recorded) = match turn {
        Some(turn) => {
            k.work_counters.add_mass_turned_pass();
            let mut second = terms.as_ref().map(|_| Vec::new());
            match turned_pass(
                k,
                b,
                turn,
                accuracy,
                origin,
                behavior,
                attributes,
                bbox,
                second.as_mut(),
            ) {
                Ok(turned) => (turned, second),
                // A stop the caller asked for stops the measure; any other failure of the
                // turned copy leaves the body its first pass's measure, as before the turn.
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => (total, first),
            }
        }
        None => (total, first),
    };
    if let (Some(terms), Some(recorded)) = (terms, recorded) {
        terms.extend(recorded);
    }
    Ok(total)
}

/// [`properties_pass`] on a copy of `b` turned by `turn` about `origin` (on a kernel of its
/// own, [`Kernel::metadata_view`]), the total and each summand turned back.
#[allow(clippy::too_many_arguments)] // properties_pass' inputs and the turn
fn turned_pass(
    k: &Kernel,
    b: &Brep,
    turn: Turn,
    accuracy: f64,
    origin: Point3,
    behavior: MassPropertyBehavior,
    attributes: &PropertyAttributes<'_>,
    bbox: &Extent3d,
    terms: Option<&mut Vec<PreciseProperties>>,
) -> Result<PreciseProperties> {
    let mut wk = k.metadata_view(&k.context);
    let mut copy = brep_copy(&mut wk, b)?;
    transform_matrix(&mut wk, &mut copy, &turn.about(origin), false)?;
    let mut recorded = terms.as_ref().map(|_| Vec::new());
    // (the box sets only the error scales, by its size, which the turn keeps)
    let (total, _) = properties_pass(
        k,
        &mut QueryTopology::Mutable((&mut copy).into()),
        accuracy,
        origin,
        behavior,
        attributes,
        bbox,
        recorded.as_mut(),
    )?;
    if let (Some(terms), Some(recorded)) = (terms, recorded) {
        terms.extend(recorded.iter().map(|t| turn.back(t)));
    }
    Ok(turn.back(&total))
}

/// One measure of the body ([`properties_in_box`]): the total and its face summands'
/// volumes added by magnitude.
#[allow(clippy::too_many_arguments)] // brep_properties_in_box's inputs and the record
fn properties_pass(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    accuracy: f64,
    origin: Point3,
    behavior: MassPropertyBehavior,
    attributes: &PropertyAttributes<'_>,
    bbox: &Extent3d,
    mut terms: Option<&mut Vec<PreciseProperties>>,
) -> Result<(PreciseProperties, f64)> {
    let mut spread = 0.0;
    let size = bbox.size();
    let estimated = size.z.max(size.x.max(size.y));
    let estimated = estimated * estimated / 100.0;
    let mut total = PreciseProperties::default();
    let faces = faces(b)?;
    // every face's summands worked out beside each other where that is the same work
    // (`summands_beside`), else one face after another here, as they are added
    let mut beside = summands_beside(
        k, &mut *b, &faces, attributes, behavior, accuracy, origin, estimated,
    )
    .map(Vec::into_iter);
    for f in faces {
        k.check_cancelled(OP)?;
        let summands = if let Some(made) = beside.as_mut().and_then(Iterator::next) {
            made
        } else {
            let mut mass = attributes.mass_vector(
                EntityRef::Face(f),
                Vec3::new(behavior.density, behavior.face_thickness, 0.0),
            )?;
            if mass.x < EFF_ZERO {
                mass.x = 1.0;
            }
            face_summands(k, b, f, mass, behavior, accuracy, origin, estimated)?
        };
        for summand in &summands {
            let mut alone = PreciseProperties::default();
            summand.add_to(&mut alone);
            spread += alone.volume.abs();
            summand.add_to(&mut total);
            record(&mut terms, |t| summand.add_to(t));
        }
    }
    for e in edges(b)? {
        if !edge::is_wire(b, e)? {
            continue;
        }
        let mut mass = attributes.mass_vector(
            EntityRef::Edge(e),
            Vec3::new(behavior.density, behavior.edge_radius, 0.0),
        )?;
        let delta = edge_properties(k, b, e, accuracy, origin, mass.y)?;
        if mass.x < EFF_ZERO {
            mass.x = 1.0;
        }
        add(&mut total, &delta.properties, mass.x);
        record(&mut terms, |t| add(t, &delta.properties, mass.x));
    }
    for v in vertices(b)? {
        if !vertex::is_shell_vertex(b, v)? {
            continue;
        }
        if terms.is_some() {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "a shell vertex's ball is not recorded as a summand",
            });
        }
        let mut mass = attributes.mass_vector(
            EntityRef::Vertex(v),
            Vec3::new(behavior.density, behavior.vertex_radius, 0.0),
        )?;
        if mass.x < EFF_ZERO {
            mass.x = 1.0;
        }
        let volume = 4.0 * PI * det::powf(mass.y, 3.0) / 3.0;
        let area = 4.0 * PI * mass.y * mass.y;
        total.volume += volume;
        total.area += area;
        total.mass += volume * mass.x;
        // Upstream uses world coordinates here even when the computation origin differs.
        let p = b.vertex(v)?.point;
        let [m0, m1, m2, m3, m4, m5, m6, m7] = &mut total.moments;
        *m0 += area * p;
        *m1 += area * Vec3::new(p.x * p.x, p.y * p.y, p.z * p.z);
        m2.x += area * p.y * p.z;
        m2.y += area * p.z * p.x;
        m2.z += area * p.x * p.y;
        m3.x += area * (p.y * p.y + p.z * p.z);
        m3.y += area * (p.x * p.x + p.z * p.z);
        m3.z += area * (p.x * p.x + p.y * p.y);
        *m4 += volume * p * mass.x;
        *m5 += volume * mass.x * Vec3::new(p.x * p.x, p.y * p.y, p.z * p.z);
        m6.x += volume * mass.x * p.y * p.z;
        m6.y += volume * mass.x * p.z * p.x;
        m6.z += volume * mass.x * p.x * p.y;
        m7.x += volume * mass.x * (p.y * p.y + p.z * p.z);
        m7.y += volume * mass.x * (p.x * p.x + p.z * p.z);
        m7.z += volume * mass.x * (p.x * p.x + p.y * p.y);
    }
    Ok((total, spread))
}
/// `SmApiEdgeComputeLength` (the curve's virtual Length). The edge's curve is owned by
/// the edge, so its zone tolerance (`SmTol::GetZoneTol3d(pCurve)`) is the edge's.
pub fn edge_length(k: &Kernel, b: &Brep, e: EdgeId, accuracy: f64) -> Result<f64> {
    let c = edge::curve(b, e)?.ok_or_else(|| {
        Failure::new(OP, MassFailure::EdgeWithoutCurve)
            .with_status(SM_ERR)
            .into_error()
    })?;
    let owner_zone_tol_3d = if c.owner().is_some() {
        Some(edge::tolerance(b, e)?)
    } else {
        None
    };
    c.length_with_zone_tol(k, &edge::interval(b, e)?, accuracy, owner_zone_tol_3d)
}
fn area_estimate(bbox: &Extent3d) -> f64 {
    let s = bbox.size();
    let d = s.x.max(s.y).max(s.z);
    d * d / 100.0
}
/// `SmApiFaceComputeArea`: rejects a non-finite accuracy and integrates only area.
pub fn face_area(k: &Kernel, b: &mut Brep, f: FaceId, accuracy: f64) -> Result<f64> {
    face_area_in(k, &mut QueryTopology::Mutable(b.into()), f, accuracy)
}

/// [`face_area`] of a B-rep read only, whose UV trim curves exist: the same area, bit for
/// bit, and nothing is made on `b`.
///
/// # Errors
///
/// Those of [`face_area`]; [`SolidError::PreparationRequired`] where an edge use of the
/// face has no UV trim curve ([`missing_uv_trim`] names the first).
pub fn face_area_prepared(k: &Kernel, b: &Brep, f: FaceId, accuracy: f64) -> Result<f64> {
    require_uv_trims(b, Some(f))?;
    face_area_in(k, &mut QueryTopology::Prepared(b), f, accuracy)
}

/// Not upstream (#40552): face `f`'s area (and, with that flag, its first moments) on its own,
/// closed onto its edges where [`closes_area`] says so and [`gap_closure`] finds every edge on the
/// surface and every strip within its tolerance; else over its trims as they are, which is every
/// other face's measure as before. A closure that fails (an edge's curve it cannot follow) is
/// none: the face is measured over its trims.
///
/// # Errors
///
/// Those of [`face_properties`]; [`SolidError::Unported`], a cancellation and a trim to be made
/// ([`SolidError::PreparationRequired`]) from the closure.
#[allow(clippy::too_many_arguments)] // face_properties' inputs
fn closed_area(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    f: FaceId,
    accuracy: f64,
    origin: Point3,
    estimated_area: f64,
    flags: u64,
) -> Result<PreciseProperties> {
    let over_trims = |b: &mut QueryTopology<'_>, closed: bool| {
        face_properties_in(
            k,
            b,
            f,
            OrientType::Same,
            accuracy,
            origin,
            estimated_area,
            0.0,
            flags,
            closed,
            false,
        )
    };
    if is_quadric_or_torus(b, f)? {
        if matches!(b, QueryTopology::Mutable(_)) {
            // makes the face's missing trims, as its integration does
            boundary(k, b, f)?;
        }
        if closes_area(b, f)? {
            let closes = Closes {
                volume: false,
                area: true,
            };
            let closure = gap_closure(k, b, f, origin, accuracy, estimated_area, closes);
            if let Some((closure, true)) = ignored(closure)? {
                // on the loops the closure starts from
                if let Some(mut p) = ignored(over_trims(b, true))? {
                    p.area += closure.area;
                    let ([first, ..], [closing, ..]) = (&mut p.moments, &closure.moments);
                    *first += *closing;
                    return Ok(p);
                }
            }
        }
    }
    over_trims(b, false)
}

/// [`face_area`] through `b` (one implementation of both forms).
fn face_area_in(k: &Kernel, b: &mut QueryTopology<'_>, f: FaceId, accuracy: f64) -> Result<f64> {
    valid_api_number(accuracy)?;
    let bbox = face_box(k, b, f)?;
    let estimated = area_estimate(&bbox);
    Ok(
        closed_area(k, b, f, accuracy, bbox.mid(), estimated, PPF_AREA)?
            .area
            .abs(),
    )
}
/// `SmApiFaceComputeCentroid`: rejects a non-finite accuracy; one area/first-moment
/// integration.
pub fn face_centroid(k: &Kernel, b: &mut Brep, f: FaceId, accuracy: f64) -> Result<(f64, Point3)> {
    face_centroid_in(k, &mut QueryTopology::Mutable(b.into()), f, accuracy, true)
}

/// [`face_centroid`] over the face's trims as they are, never closed onto its edges (#40552): the
/// measure of the builds up to 0.72.0, for a value one of them stored to be compared with.
///
/// # Errors
///
/// As [`face_centroid`].
pub fn face_centroid_over_trims(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    accuracy: f64,
) -> Result<(f64, Point3)> {
    face_centroid_in(k, &mut QueryTopology::Mutable(b.into()), f, accuracy, false)
}

/// [`face_centroid_over_trims`] of a B-rep read only, whose UV trim curves exist.
///
/// # Errors
///
/// As [`face_centroid_prepared`].
pub fn face_centroid_over_trims_prepared(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    accuracy: f64,
) -> Result<(f64, Point3)> {
    require_uv_trims(b, Some(f))?;
    face_centroid_in(k, &mut QueryTopology::Prepared(b), f, accuracy, false)
}

/// [`face_centroid`] of a B-rep read only, whose UV trim curves exist: the same area and
/// centroid, bit for bit, and nothing is made on `b`.
///
/// # Errors
///
/// As [`face_area_prepared`].
pub fn face_centroid_prepared(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    accuracy: f64,
) -> Result<(f64, Point3)> {
    require_uv_trims(b, Some(f))?;
    face_centroid_in(k, &mut QueryTopology::Prepared(b), f, accuracy, true)
}

/// [`face_centroid_prepared`] of each of `faces`, in their order: the same answers, bit for
/// bit, and the same errors, each face's own. The faces are worked out on worker threads
/// beside each other where that is the same work ([`crate::beside::declines`] says where it
/// is not), as [`brep_properties`] works out a body's faces, else one after another.
pub fn face_centroids_prepared(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    accuracy: f64,
) -> Vec<Result<(f64, Point3)>> {
    let beside = if faces.len() < FACES_BESIDE {
        None
    } else {
        crate::beside::work_beside_nesting(k, faces.len(), |wk, i| {
            faces
                .get(i)
                .map(|&f| face_centroid_prepared(wk, b, f, accuracy))
        })
    };
    match beside {
        Some(made) => made
            .into_iter()
            .filter_map(|(found, counted)| {
                k.work_counters.add_counted(&counted);
                found
            })
            .collect(),
        None => faces
            .iter()
            .map(|&f| face_centroid_prepared(k, b, f, accuracy))
            .collect(),
    }
}

/// [`face_centroid`] through `b` (one implementation of its forms), `closed` onto the edges
/// ([`closed_area`]) or over the trims.
fn face_centroid_in(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    f: FaceId,
    accuracy: f64,
    closed: bool,
) -> Result<(f64, Point3)> {
    valid_api_number(accuracy)?;
    let bbox = face_box(k, b, f)?;
    let origin = bbox.mid();
    let (estimated, flags) = (area_estimate(&bbox), PPF_AREA | PPF_AREA_FIRST_MOMENTS);
    let p = if closed {
        closed_area(k, b, f, accuracy, origin, estimated, flags)?
    } else {
        face_properties_in(
            k,
            b,
            f,
            OrientType::Same,
            accuracy,
            origin,
            estimated,
            0.0,
            flags,
            false,
            false,
        )?
    };
    if p.area.abs() < EFF_ZERO {
        return Err(SolidError::invalid_input(OP, "zero area"));
    }
    let [first_moments, ..] = p.moments;
    Ok((p.area.abs(), origin + first_moments / p.area))
}
/// `SmApiBrepComputeArea`, including open shells and sheets: [`brep_area_about`] each
/// face's own box middle.
pub fn brep_area(k: &Kernel, b: &mut Brep, accuracy: f64) -> Result<f64> {
    area_about(
        k,
        &mut QueryTopology::Mutable(b.into()),
        accuracy,
        AreaAbout::FaceMiddle,
    )
}

/// The point each face's area integral is taken about: it changes no exact area, only
/// the integrator's error scale (and so its estimate's rounding).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AreaAbout {
    /// Each face's own bounding-box middle (`SmApiFaceComputeArea`).
    FaceMiddle,
    /// One point for every face.
    Point(Point3),
}

/// Every face's area counted once, open shells and sheets included, each face integrated
/// on its own about `about` (one implementation with [`brep_area`]), at `accuracy`
/// clamped by [`estimate_accuracy`]. **Requested accuracy, estimated, not proved**
/// ([`EstimatedMassProperties`]).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an accuracy that is not finite and positive, or a
/// point that is not finite; those of [`face_properties`].
pub fn brep_area_about(k: &Kernel, b: &mut Brep, accuracy: f64, about: AreaAbout) -> Result<f64> {
    area_about(
        k,
        &mut QueryTopology::Mutable(b.into()),
        estimate_accuracy(accuracy)?,
        about,
    )
}

/// [`brep_area_about`] of a B-rep read only, whose UV trim curves exist: the same area,
/// bit for bit, and nothing is made on `b`.
///
/// # Errors
///
/// Those of [`brep_area_about`]; [`SolidError::PreparationRequired`] where an edge use of
/// a face has no UV trim curve ([`missing_uv_trim`] names the first).
pub fn brep_area_about_prepared(
    k: &Kernel,
    b: &Brep,
    accuracy: f64,
    about: AreaAbout,
) -> Result<f64> {
    require_uv_trims(b, None)?;
    area_about(
        k,
        &mut QueryTopology::Prepared(b),
        estimate_accuracy(accuracy)?,
        about,
    )
}

/// The first edge use, of face `f` or (`None`) of every face in the B-rep's order, loop by
/// loop as [`crate::topology::trimming_tools::face_uv_curves_present`] walks them, that
/// has no UV trim curve, its own or its mate's: the trim a `_prepared` form needs and
/// does not make. `None` when every one exists.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the loop lists.
pub fn missing_uv_trim(b: &Brep, f: Option<FaceId>) -> Result<Option<EdgeuseId>> {
    use crate::topology::edgeuse::p1 as eu1;
    use crate::topology::loopuse as lu1;
    let faces = match f {
        Some(f) => vec![f],
        None => faces(b)?,
    };
    for f in faces {
        for l in crate::topology::face::p2::loops(b, f, false, None)? {
            let (lu, _) = lu1::loop_loopuses(b, l)?;
            for eu in lu1::edgeuses(b, lu, None, None)? {
                if eu1::uv_trim_curve(b, eu)?.0.is_none() {
                    return Ok(Some(eu));
                }
            }
        }
    }
    Ok(None)
}

/// [`SolidError::PreparationRequired`] unless every UV trim curve [`missing_uv_trim`]
/// looks for exists. A failure of the walk is the same signal: the form that takes the
/// B-rep mutably then reports it as it does.
fn require_uv_trims(b: &Brep, f: Option<FaceId>) -> Result<()> {
    match missing_uv_trim(b, f) {
        Ok(None) => Ok(()),
        Ok(Some(_)) | Err(_) => Err(SolidError::PreparationRequired { operation: OP }),
    }
}

/// [`SolidError::PreparationRequired`] when the tight box of the estimated entry could
/// classify a point on a face whose surface's trimmed cache would have its tree built
/// there ([`crate::query::face::p2::classification_builds_tree`]), which the read-only
/// form does not do: decided before any work, so the form that takes the B-rep mutably
/// then runs alone. A failure of the scan is the same signal.
fn require_classification_trees(b: &Brep) -> Result<()> {
    let builds = |f| crate::query::face::p2::classification_builds_tree(b, f).unwrap_or(true);
    match faces(b) {
        Ok(faces) if !faces.iter().copied().any(builds) => Ok(()),
        _ => Err(SolidError::PreparationRequired { operation: OP }),
    }
}

/// The accuracy an estimated property is asked at: finite and positive, clamped to
/// [[`ESTIMATE_ACCURACY_FINEST`], [`ESTIMATE_ACCURACY_COARSEST`]].
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an accuracy that is not finite, or not positive.
pub fn estimate_accuracy(accuracy: f64) -> Result<f64> {
    if !accuracy.is_finite() || accuracy.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(
            OP,
            "accuracy not finite and positive",
        ));
    }
    // `f64::clamp` is on the panic-site list (a reversed range panics); the bounds are
    // constants in order.
    #[allow(clippy::manual_clamp)]
    Ok(accuracy
        .max(ESTIMATE_ACCURACY_FINEST)
        .min(ESTIMATE_ACCURACY_COARSEST))
}

/// The finest accuracy an estimated property is asked at: finer, the integrator's step
/// control works below the rounding of its sums.
pub const ESTIMATE_ACCURACY_FINEST: f64 = 1e-8;
/// The coarsest accuracy an estimated property is asked at.
pub const ESTIMATE_ACCURACY_COARSEST: f64 = 1e-1;

/// [`brep_area_about`] at an accuracy as given (`SmApiBrepComputeArea`'s rules).
fn area_about(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    accuracy: f64,
    about: AreaAbout,
) -> Result<f64> {
    valid_api_number(accuracy)?;
    if let AreaAbout::Point(p) = about {
        for v in [p.x, p.y, p.z] {
            valid_api_number(v)?;
        }
    }
    Ok(faces_area_about(k, b, accuracy, about, false, false)?.0)
}
/// `SmApiBrepComputeVolume`, computed about the bounding-box midpoint.
///
/// Use [`brep_volume_default`] when per-entity attributes are not needed.
pub fn brep_volume(
    k: &Kernel,
    b: &mut Brep,
    accuracy: f64,
    attributes: &PropertyAttributes<'_>,
) -> Result<f64> {
    valid_api_number(accuracy)?;
    let bbox = qbrep::calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?;
    Ok(brep_properties(
        k,
        b,
        accuracy,
        bbox.mid(),
        MassPropertyBehavior::default(),
        attributes,
    )?
    .volume)
}

/// The accuracy [`rough_volume`] asks for; its faces' pieces are held to [`ROUGH_ESTIMATE`].
const ROUGH_ACCURACY: f64 = 1e-2;

/// How far [`rough_volume`] lets a round's net be from its surface, as a share of the body's
/// box's shortest side. The faces then move by that much at most, and the volume by it times
/// their area: for a body whose faces cover its box's sides a few times over, a share of the
/// box's volume of about a thousandth, a tenth of what [`CLEARLY_ENCLOSES`] asks.
const ROUGH_NET: f64 = 1e-4;

/// Not upstream: about how much volume `b` encloses, integrated about the middle of `bbox`. Each
/// face is integrated to its own trims, not closed onto its edges
/// ([`MassPropertyBehavior::close_gaps`]): that is most of a measure's work on rounds. What lies
/// between the faces and their edges is missing, so the error grows with the edges' tolerances
/// and has no bound here: a value near zero, of either sign, decides nothing.
///
/// A round's exact surface solves a section of the round for every line the integration reads
/// it along, most of the time this took; its spline net, within its certified bound of that
/// surface, answers instead ([`NetScope`]) where the bound is at most [`ROUGH_NET`] of the
/// box's shortest side. The body's UV trims are made before that, on the exact surfaces, as
/// every measure makes them.
fn rough_volume(k: &Kernel, b: &mut QueryTopology<'_>, bbox: &Extent3d) -> Result<f64> {
    let store = AttributeStore::default();
    let behavior = MassPropertyBehavior {
        close_gaps: false,
        ..MassPropertyBehavior::default()
    };
    let size = bbox.size();
    let mut nets = ROUGH_NET * size.x.min(size.y).min(size.z);
    if let QueryTopology::Mutable(_) = b {
        if !matches!(missing_uv_trim(b, None), Ok(None)) {
            let mass = Vec3::new(behavior.density, behavior.face_thickness, 0.0);
            let faces = faces(b)?;
            if make_trims_in_face_order(k, b, &faces, mass, behavior).is_err() {
                // (the integration then makes them face by face, and fails where that fails)
                nets = 0.0;
            }
        }
    }
    let _nets = NetScope::within(k, nets);
    let properties = properties_in_box(
        k,
        b,
        ROUGH_ACCURACY,
        bbox.mid(),
        behavior,
        &PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        },
        bbox,
        None,
    )?;
    Ok(properties.volume)
}

/// The share of its box a body's rough volume must pass for [`brep_clearly_encloses_volume`].
const CLEARLY_ENCLOSES: f64 = 1e-2;

/// [`brep_clearly_encloses_volume`], in the box the kernel's queries take (never smaller than the
/// body's own).
fn clearly_encloses(k: &Kernel, b: &mut QueryTopology<'_>) -> Result<bool> {
    no_unsure_region(b)?;
    let bbox = match b {
        QueryTopology::Mutable(b) => {
            qbrep::calculate_bounding_box(k, b.edit()?, BoundingBoxOptions::default())?
        }
        QueryTopology::Prepared(b) | QueryTopology::Requested(b, _) => {
            qbrep::calculate_bounding_box(k, LazyBrep::Prepared(b), BoundingBoxOptions::default())?
        }
    };
    // A measure integrates a moved copy of such a body and makes nothing on the body itself.
    if far_from_origin(&bbox) {
        return Ok(false);
    }
    let volume = rough_volume(k, b, &bbox)?;
    let size = bbox.size();
    let around = size.x * size.y * size.z;
    Ok(volume.is_finite() && around > 0.0 && volume > CLEARLY_ENCLOSES * around)
}

/// Not upstream: whether `b` surely encloses a positive volume, decided cheaply: its volume to
/// its faces' own trims is more than a hundredth of its box, far more than the gaps between
/// faces and edges that leaves out. `false` says nothing (a thin shell, a body turned inside
/// out, one with loose edges or far from the origin): [`brep_mass_properties_estimated`] then
/// decides. It makes the UV trim curves on `b` that measure makes, so what is built on `b` next
/// is the same after either.
///
/// # Errors
/// [`SolidError::UnsureRegion`] for a body with a region the kernel is unsure of; those of the
/// integration.
pub fn brep_clearly_encloses_volume(k: &Kernel, b: &mut Brep) -> Result<bool> {
    clearly_encloses(k, &mut QueryTopology::Mutable(b.into()))
}

/// [`brep_clearly_encloses_volume`] of a B-rep read only, whose UV trim curves exist: the same
/// answer, and nothing is made on `b`.
///
/// # Errors
/// Those of [`brep_clearly_encloses_volume`]; [`SolidError::PreparationRequired`] where an edge
/// use of a face has no UV trim curve.
pub fn brep_clearly_encloses_volume_prepared(k: &Kernel, b: &Brep) -> Result<bool> {
    require_uv_trims(b, None)?;
    clearly_encloses(k, &mut QueryTopology::Prepared(b))
}

/// [`brep_volume`] without per-entity mass attributes. Attributes on `b` are
/// neither read nor modified; UV trim construction has the same effects as
/// [`brep_volume`].
///
/// # Errors
/// Those of [`brep_volume`].
pub fn brep_volume_default(k: &Kernel, b: &mut Brep, accuracy: f64) -> Result<f64> {
    let store = AttributeStore::default();
    brep_volume(
        k,
        b,
        accuracy,
        &PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        },
    )
}

/// [`brep_mass_properties`] without per-entity mass attributes. Uses `density`
/// uniformly, ignoring attributes attached to `b` and leaving them intact.
/// Missing UV trims may be created as in [`brep_mass_properties`].
///
/// # Errors
/// Those of [`brep_mass_properties`].
pub fn brep_mass_properties_default(
    k: &Kernel,
    b: &mut Brep,
    accuracy: f64,
    density: f64,
    origin: Point3,
) -> Result<MassProperties> {
    let store = AttributeStore::default();
    brep_mass_properties(
        k,
        b,
        accuracy,
        density,
        origin,
        &PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        },
    )
}
/// Result of `SmApiBrepComputeMassProperties`.
#[derive(Debug, Clone, PartialEq)]
pub struct MassProperties {
    /// Precise measures and density-weighted moment vectors.
    pub properties: PreciseProperties,
    /// Center of mass in world coordinates.
    pub centroid: Point3,
    /// Mass axial inertia about the caller's origin.
    pub inertia: Vec3,
    /// Raw positive products yz, zx, xy about that origin.
    pub products: Vec3,
}
fn valid_api_number(value: f64) -> Result<()> {
    if !value.is_finite() || value.abs() > BIG_DOUBLE / 100.0 {
        Err(SolidError::invalid_input(OP, "invalid numeric argument"))
    } else {
        Ok(())
    }
}
/// `SmApiBrepComputeMassProperties`, with upstream validation: integrated once about the
/// exact bounding box's midpoint (#17361), the moments then shifted to `origin` (which
/// avoids cancellation for a distant origin).
///
/// The accuracy is the integrator's requested accuracy: its error ESTIMATE is held under
/// it, which is not a proved bound (see [`EstimatedMassProperties`]).
///
/// [`brep_mass_properties_estimated`]'s computation with [`MassPropertyRequest::api`],
/// with upstream's statuses (an integration that does not converge is `SM_ERR`).
pub fn brep_mass_properties(
    k: &Kernel,
    b: &mut Brep,
    accuracy: f64,
    density: f64,
    origin: Point3,
    attributes: &PropertyAttributes<'_>,
) -> Result<MassProperties> {
    let r = estimate(
        k,
        &mut QueryTopology::Mutable(b.into()),
        accuracy,
        &MassPropertyRequest::api(density, origin),
        attributes,
        true,
    )?;
    Ok(MassProperties {
        properties: r.properties,
        centroid: r.centroid,
        inertia: r.inertia,
        products: r.products,
    })
}

/// Where [`brep_mass_properties_estimated`] takes the second moments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MomentsAbout {
    /// About this point, by the parallel-axis shift from the box's middle through the
    /// static moment (`SmApiBrepComputeMassProperties`).
    Point(Point3),
    /// About the centroid: the moments about the box's middle less the mass times the
    /// squared offsets of the centroid.
    Centroid,
}

/// What [`brep_mass_properties_estimated`] measures, and what it refuses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MassPropertyRequest {
    /// The density of every material region (per-entity mass attributes are refused).
    pub density: f64,
    /// Where the second moments are taken.
    pub moments_about: MomentsAbout,
    /// Refuse a body that is not a manifold solid (`SmApiBrepComputeMassProperties`);
    /// otherwise the sum over the body's material regions, so several lumps, or lumps
    /// touching along edges or at points, measure too.
    pub manifold_solid_only: bool,
    /// Add the area of the [`sheet_face`]s (void on both sides, or one material region on
    /// both sides) to the solid boundary's: the area then counts every face once but the
    /// partitions between two material regions, which are no part of it (WR-535;
    /// upstream's boundary counts a partition once from each side).
    pub sheet_faces_area: bool,
    /// For a body with no material region: its faces' area, volume and mass 0, the
    /// centroid of the area, no moments (otherwise refused as no mass).
    pub area_centroid_without_material: bool,
}

impl MassPropertyRequest {
    /// `SmApiBrepComputeMassProperties`' request: `density`, moments about `origin`,
    /// manifold solids only, no sheets, no material refused.
    #[must_use]
    pub const fn api(density: f64, origin: Point3) -> Self {
        Self {
            density,
            moments_about: MomentsAbout::Point(origin),
            manifold_solid_only: true,
            sheet_faces_area: false,
            area_centroid_without_material: false,
        }
    }

    /// Every body at unit density: moments about the centroid, the sum over material
    /// regions, sheet faces' area counted, and a body with no material measured by its
    /// area and the area's centroid.
    #[must_use]
    pub const fn centroidal() -> Self {
        Self {
            density: 1.0,
            moments_about: MomentsAbout::Centroid,
            manifold_solid_only: false,
            sheet_faces_area: true,
            area_centroid_without_material: true,
        }
    }
}

/// [`brep_mass_properties_estimated`]'s result.
///
/// **Requested accuracy, estimated, not proved.** Every number comes from an adaptive
/// integration (Gauss-Kronrod over faces, Runge-Kutta along edges) whose error estimate
/// per piece or step is held under
/// `requested_accuracy` times a per-property scale. That estimate is not a bound: the
/// error is not proved to be below the requested accuracy, and no caller may treat it
/// as one (decide a tolerance on these numbers only with that in mind). A certified
/// quadrature is a separate, later entry.
#[derive(Debug, Clone, PartialEq)]
pub struct EstimatedMassProperties {
    /// The accuracy asked of the integrator's error estimate (not a proved bound).
    pub requested_accuracy: f64,
    /// The B-rep's precise measures about the bounding box's middle (all zero but the
    /// area for a body with no material).
    pub properties: PreciseProperties,
    /// Surface area (with the sheet faces' when asked).
    pub area: f64,
    /// Volume of the material regions.
    pub volume: f64,
    /// Density-weighted volume.
    pub mass: f64,
    /// Centre of mass in world coordinates; of the area for a body with no material.
    pub centroid: Point3,
    /// Mass axial inertia (y^2+z^2, z^2+x^2, x^2+y^2) about [`MassPropertyRequest::moments_about`].
    pub inertia: Vec3,
    /// Raw positive products (yz, zx, xy) about the same point.
    pub products: Vec3,
}

impl EstimatedMassProperties {
    /// The inertia tensor about the point the moments are taken about (row-major): the axial
    /// inertias on the diagonal, the negated products off it.
    #[must_use]
    pub fn inertia_tensor(&self) -> [[f64; 3]; 3] {
        let (i, p) = (self.inertia, self.products);
        [[i.x, -p.z, -p.y], [-p.z, i.y, -p.x], [-p.y, -p.x, i.z]]
    }
}

/// Mass properties as `request` asks (one implementation:
/// [`brep_mass_properties`] is its `SmApiBrepComputeMassProperties` request). Integrated
/// once about the exact bounding box's middle (#17361): volume and moments over the
/// material regions (`SmBrep::ComputePreciseProperties`), the area of the faces between a
/// solid and a void, then the moments moved to the point asked, or to the centroid. **The
/// accuracy is requested and estimated, not proved** ([`EstimatedMassProperties`]).
///
/// `accuracy` must be finite and positive; it is clamped to
/// [[`ESTIMATE_ACCURACY_FINEST`], [`ESTIMATE_ACCURACY_COARSEST`]] ([`estimate_accuracy`]),
/// and the result's `requested_accuracy` is the clamped value.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an accuracy that is not finite and positive, an
/// invalid number (density, point), a density below epsilon, per-entity mass attributes, a body that is not a manifold
/// solid when `manifold_solid_only`, no mass or volume (or, for a body with no material
/// measured by its area, no area, or a non-finite area or centroid);
/// a non-finite result (the centroidal moments too); [`SolidError::NotConverged`] where the
/// integrator's step control fails (it cannot meet the requested accuracy's estimate:
/// #2545, WR-472's error scale off; the step count is not reported, `iterations` is 0);
/// [`SolidError::Degenerate`] for a non-finite integrand; [`SolidError::Unsupported`]
/// for a span the integrator took no step over; [`SolidError::UnsureRegion`]
/// for a body with a region the kernel is unsure of (its volume and its faces' area depend
/// on whether it is material: refused, not read as void); those of the integration.
pub fn brep_mass_properties_estimated(
    k: &Kernel,
    b: &mut Brep,
    accuracy: f64,
    request: &MassPropertyRequest,
    attributes: &PropertyAttributes<'_>,
) -> Result<EstimatedMassProperties> {
    let accuracy = estimate_accuracy(accuracy)?;
    no_unsure_region(b)?;
    estimate(
        k,
        &mut QueryTopology::Mutable(b.into()),
        accuracy,
        request,
        attributes,
        true,
    )
    .map_err(typed_failure)
}

/// [`brep_mass_properties_estimated`] of a B-rep read only, whose UV trim curves exist:
/// the same result, bit for bit, and nothing is made on `b`.
///
/// # Errors
///
/// Those of [`brep_mass_properties_estimated`]; [`SolidError::PreparationRequired`] where
/// an edge use of a face has no UV trim curve ([`missing_uv_trim`] names the first), or
/// the body's exact box would build a face's classification tree.
pub fn brep_mass_properties_estimated_prepared(
    k: &Kernel,
    b: &Brep,
    accuracy: f64,
    request: &MassPropertyRequest,
    attributes: &PropertyAttributes<'_>,
) -> Result<EstimatedMassProperties> {
    require_uv_trims(b, None)?;
    require_classification_trees(b)?;
    let accuracy = estimate_accuracy(accuracy)?;
    no_unsure_region(b)?;
    estimate(
        k,
        &mut QueryTopology::Prepared(b),
        accuracy,
        request,
        attributes,
        true,
    )
    .map_err(typed_failure)
}

/// The integration's failures as their own errors (upstream's `SM_ERR` for each): its step
/// control failing is [`SolidError::NotConverged`]; a non-finite integrand (a surface
/// evaluated to no number) is [`SolidError::Degenerate`]; a span it took no step over is
/// [`SolidError::Unsupported`]. Every other error is as it came.
fn typed_failure(e: SolidError) -> SolidError {
    use super::OP_INTEGRAND;
    match e.mass_failure() {
        Some(MassFailure::StepControl) => SolidError::NotConverged {
            operation: OP,
            iterations: 0,
        },
        Some(MassFailure::Integrand) => SolidError::Degenerate {
            operation: OP_INTEGRAND,
            entity: e.entity(),
        },
        Some(MassFailure::SkippedSpan) => SolidError::Unsupported {
            operation: OP,
            reason: "the integrator took no step over a span of a face",
        },
        _ => e,
    }
}

/// The one computation of [`brep_mass_properties`] and
/// [`brep_mass_properties_estimated`], with upstream's statuses.
fn estimate(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    accuracy: f64,
    request: &MassPropertyRequest,
    attributes: &PropertyAttributes<'_>,
    may_move: bool,
) -> Result<EstimatedMassProperties> {
    let density = request.density;
    valid_api_number(accuracy)?;
    valid_api_number(density)?;
    if density < EFF_ZERO {
        return Err(SolidError::invalid_input(OP, "density below epsilon"));
    }
    if let MomentsAbout::Point(origin) = request.moments_about {
        for v in [origin.x, origin.y, origin.z] {
            valid_api_number(v)?;
        }
    }
    if faces(b)?
        .into_iter()
        .any(|f| attributes.has_mass(EntityRef::Face(f)))
        || edges(b)?
            .into_iter()
            .any(|e| attributes.has_mass(EntityRef::Edge(e)))
        || vertices(b)?
            .into_iter()
            .any(|v| attributes.has_mass(EntityRef::Vertex(v)))
    {
        return Err(SolidError::invalid_input(
            OP,
            "per-entity mass attributes override density",
        ));
    }
    if request.manifold_solid_only && !manifold_solid(b)? {
        return Err(SolidError::invalid_input(OP, "not a manifold solid"));
    }
    let bbox = match b {
        QueryTopology::Mutable(b) => qbrep::calculate_tight_bounding_box(k, b.edit()?)?,
        QueryTopology::Prepared(b) | QueryTopology::Requested(b, _) => {
            qbrep::calculate_tight_bounding_box(k, LazyBrep::Prepared(b))?
        }
    };
    let mid = bbox.mid();
    if may_move && far_from_origin(&bbox) && moves_by_itself(b)? {
        return estimate_moved(k, b, accuracy, request, mid);
    }
    if request.area_centroid_without_material && !has_material(b)? {
        return area_centroid(k, b, accuracy, mid);
    }
    let properties = properties_in_box(
        k,
        b,
        accuracy,
        mid,
        MassPropertyBehavior {
            density,
            ..MassPropertyBehavior::default()
        },
        attributes,
        &bbox,
        None,
    )?;
    valid_api_number(properties.mass)?;
    valid_api_number(properties.volume)?;
    // The floor under which a mass or volume counts as nonpositive scales with the body below
    // a millimetre: the cube of its box's diagonal, capped at 1 mm³, times `EFF_ZERO`. A true
    // solid smaller than a millimetre has a volume far under 1e-12 mm³ (the tip a block leaves
    // of a cone, 0.00002 mm high: 4.7e-15 mm³, #29866) and is measured; a body of a millimetre
    // or more keeps the absolute floor, and an inverted or empty one is still refused.
    let size = bbox.size();
    let diagonal_sq = size.x * size.x + size.y * size.y + size.z * size.z;
    let floor = EFF_ZERO * (diagonal_sq * diagonal_sq.sqrt()).min(1.0);
    if !(properties.mass >= floor && properties.volume >= floor && properties.volume > 0.0) {
        return Err(SolidError::invalid_input(OP, "nonpositive mass or volume"));
    }
    // [4] = static moment S about the midpoint; [7] = moments of inertia
    // (y^2+z^2, ...); [6] = products (yz, zx, xy) as raw positive integrals.
    let [_, _, _, _, static_moment, _, m6, m7] = properties.moments;
    let mass = properties.mass;
    let (inertia, products) = match request.moments_about {
        MomentsAbout::Point(origin) => {
            // Shift to origin: with d = mid - origin, the integral of (a+d_a)(b+d_b) dm
            // gains d_a S_b + d_b S_a + d_a d_b m.
            let d = mid - origin;
            let comp = |v: Vec3, i: usize| match i {
                0 => v.x,
                1 => v.y,
                _ => v.z,
            };
            let shift = |a: usize, b: usize| {
                comp(d, a) * comp(static_moment, b)
                    + comp(d, b) * comp(static_moment, a)
                    + comp(d, a) * comp(d, b) * mass
            };
            (
                m7 + Vec3::new(
                    shift(1, 1) + shift(2, 2),
                    shift(0, 0) + shift(2, 2),
                    shift(0, 0) + shift(1, 1),
                ),
                m6 + Vec3::new(shift(1, 2), shift(2, 0), shift(0, 1)),
            )
        }
        MomentsAbout::Centroid => {
            // the centroid's offset d = S / m from the midpoint; about the centroid the
            // integral of a b dm loses m d_a d_b
            let d = static_moment / mass;
            (
                Vec3::new(
                    m7.x - mass * (d.y * d.y + d.z * d.z),
                    m7.y - mass * (d.x * d.x + d.z * d.z),
                    m7.z - mass * (d.x * d.x + d.y * d.y),
                ),
                Vec3::new(
                    m6.x - mass * d.y * d.z,
                    m6.y - mass * d.z * d.x,
                    m6.z - mass * d.x * d.y,
                ),
            )
        }
    };
    let centroid = mid + static_moment / mass;
    let area = if request.sheet_faces_area {
        properties.area + faces_area_about(k, b, accuracy, AreaAbout::Point(mid), false, true)?.0
    } else {
        properties.area
    };
    let r = EstimatedMassProperties {
        requested_accuracy: accuracy,
        area,
        volume: properties.volume,
        mass,
        properties,
        centroid,
        inertia,
        products,
    };
    // the API's request keeps `SmApiBrepComputeMassProperties`' contract (no finiteness
    // test); the centroidal one refuses a number that is not finite
    if request.moments_about == MomentsAbout::Centroid {
        finite_result(&r)?;
    }
    Ok(r)
}

/// How far, in multiples of its box's longest side, a body's box middle may lie from the
/// world origin before [`estimate`] integrates a copy of it moved there (#27205).
///
/// The integrands are evaluated at world points, whose rounding is about `EPSILON` times
/// their distance from the origin, while the error each piece is held to scales with the
/// body's own size. A body of size `s` at distance `d` has integrands only `EPSILON * d / s`
/// exact, relative to its size: at `d / s = 1e3` that is 2e-13, below what the requested
/// accuracy asks of any piece (the finest, 1e-8, holds a piece's volume to about 1e-12 of
/// it), so every body nearer than that integrates where it is, as before. A Ø0.015 ball at
/// (1e5, -2e5, 5e4) is 1.5e7 sizes out: its integrands are 3e-9 exact, step control halves
/// pieces for minutes chasing the rounding, and a cylinder there fails as not converging.
const FAR_SIZES: f64 = 1.0e3;

/// Whether `bbox`'s middle lies more than [`FAR_SIZES`] of its longest side from the origin.
fn far_from_origin(bbox: &Extent3d) -> bool {
    let size = bbox.size();
    let size = size.x.max(size.y).max(size.z);
    let mid = bbox.mid();
    let reach = mid.x.abs().max(mid.y.abs()).max(mid.z.abs());
    size.is_finite() && reach.is_finite() && size > 0.0 && reach > FAR_SIZES * size
}

/// Whether moving a copy of `b` is the move of its own curves and surfaces alone: every
/// edge's curve and every face's surface is of a kind whose transform edits its own data
/// ([`Curve::transforms_by_itself`], [`Surface::transforms_by_itself`]). Decided from the
/// geometry before anything is copied: a body holding a kind with no transform (a Hermite or
/// offset curve, on a wire edge too) or one that moves through other geometry (a revolution,
/// a round's definition) is integrated where it stands, as every body was before #27205, so
/// no body that measured starts to fail and no error of a move is caught to decide it.
fn moves_by_itself(b: &QueryTopology<'_>) -> Result<bool> {
    for f in faces(b)? {
        if !b
            .face(f)?
            .surface
            .as_ref()
            .is_some_and(Surface::transforms_by_itself)
        {
            return Ok(false);
        }
    }
    for e in edges(b)? {
        if !b
            .edge(e)?
            .curve
            .as_ref()
            .is_some_and(Curve::transforms_by_itself)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// [`estimate`] of a body far from the origin ([`far_from_origin`]), integrated on a copy
/// moved by `-mid` (its box's middle to the origin), where the integrands are as exact,
/// relative to the body, as they are for a body at the origin (#27205). A translation is
/// rigid: volume, area and the moments about the centroid are the body's own; the centroid
/// is moved back by `mid`, and a point to take the moments about is moved with the copy.
/// The source is read, never changed, on both the mutable and the read-only path, so the
/// two give the same result. No entity has a mass of its own ([`estimate`] refused that
/// before the move), so the copy is measured at the request's density alone.
/// Only for a body that [`moves_by_itself`]: an error of the copy or of the move is then a
/// failure of its own and is returned.
fn estimate_moved(
    k: &Kernel,
    b: &QueryTopology<'_>,
    accuracy: f64,
    request: &MassPropertyRequest,
    mid: Point3,
) -> Result<EstimatedMassProperties> {
    let mut work = Kernel {
        tolerances: k.tolerances,
        seed: k.seed,
        fixes: k.fixes,
        memoize_curve_caches: k.memoize_curve_caches,
        certify_geometry: k.certify_geometry,
        cancel: k.cancel.clone(),
        ..Kernel::default()
    };
    let to_origin = Axis2Placement::new(Point3::ZERO - mid, Vec3::X, Vec3::Y);
    let mut copy = b.clone_standing_for_self_keeping_definitions()?;
    transform(&mut work, &mut copy, &to_origin, None, false)?;
    let moved = MassPropertyRequest {
        moments_about: match request.moments_about {
            MomentsAbout::Point(origin) => MomentsAbout::Point(origin - mid),
            MomentsAbout::Centroid => MomentsAbout::Centroid,
        },
        ..*request
    };
    let store = AttributeStore::default();
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    let mut r = estimate(
        &work,
        &mut QueryTopology::Mutable((&mut copy).into()),
        accuracy,
        &moved,
        &attributes,
        false,
    )?;
    r.centroid += mid;
    Ok(r)
}

/// A body with no material: its faces' area and the area's centroid.
fn area_centroid(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    accuracy: f64,
    mid: Point3,
) -> Result<EstimatedMassProperties> {
    let (area, first) = faces_area_about(k, b, accuracy, AreaAbout::Point(mid), true, false)?;
    if area.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(OP, "no area"));
    }
    let r = EstimatedMassProperties {
        requested_accuracy: accuracy,
        properties: PreciseProperties {
            area,
            ..PreciseProperties::default()
        },
        area,
        volume: 0.0,
        mass: 0.0,
        centroid: Point3::new(
            mid.x + first.x / area,
            mid.y + first.y / area,
            mid.z + first.z / area,
        ),
        inertia: Vec3::ZERO,
        products: Vec3::ZERO,
    };
    finite_result(&r)?;
    Ok(r)
}

fn finite_result(r: &EstimatedMassProperties) -> Result<()> {
    let v = |x: Vec3| x.x.is_finite() && x.y.is_finite() && x.z.is_finite();
    if r.area.is_finite()
        && r.volume.is_finite()
        && r.mass.is_finite()
        && v(r.centroid)
        && v(r.inertia)
        && v(r.products)
    {
        Ok(())
    } else {
        Err(SolidError::invalid_input(OP, "non-finite result"))
    }
}

/// Whether a region of `b` is material ([`region_material`]; reached only behind
/// [`no_unsure_region`], on the centroidal request).
fn has_material(b: &Brep) -> Result<bool> {
    for r in crate::topology::brep::p1::regions(b, None)? {
        if region_material(b, r)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether face `f` is outside the solid boundary's area: the boundary counts a face with
/// material on one side and void on the other, so these are the faces whose two sides are
/// both void (a sheet, standing free or hung on a solid) or are one material region (a
/// fin inside the material, the same region on both sides). A face between two distinct
/// material regions (a partition) is in neither: it bounds no part of the area
/// (WR-535). A side with no faceuse, no shell or no
/// region is void; a region the kernel is unsure of is refused ([`region_material`]).
///
/// # Errors
///
/// [`SolidError::UnsureRegion`]; [`SolidError::NotFound`] for a dangling id.
pub fn sheet_face(b: &Brep, f: FaceId) -> Result<bool> {
    // the side's region when it is material, `None` when void
    let material = |r: Option<RegionId>| -> Result<Option<RegionId>> {
        match r {
            Some(r) => Ok(region_material(b, r)?.then_some(r)),
            None => Ok(None),
        }
    };
    let [x, y] = crate::topology::face::p2::face_side_regions(b, f)?;
    Ok(match (material(x)?, material(y)?) {
        (None, None) => true,
        (Some(a), Some(c)) => a == c,
        _ => false,
    })
}

/// Every face's area counted once (or only the [`sheet_face`]s), each integrated on its
/// own about `about` with an area estimate from its loose box, and with `first` the
/// area's first moments about that point (meant with one point for every face). A trim
/// boundary integrated the other way round flips both.
fn faces_area_about(
    k: &Kernel,
    b: &mut QueryTopology<'_>,
    accuracy: f64,
    about: AreaAbout,
    first: bool,
    only_sheets: bool,
) -> Result<(f64, Vec3)> {
    let flags = if first {
        PPF_AREA | PPF_AREA_FIRST_MOMENTS
    } else {
        PPF_AREA
    };
    let mut area = 0.0;
    let mut sum = Vec3::ZERO;
    for f in faces(b)? {
        if only_sheets && !sheet_face(b, f)? {
            continue;
        }
        let fbox = face_box(k, b, f)?;
        let origin = match about {
            AreaAbout::FaceMiddle => fbox.mid(),
            AreaAbout::Point(p) => p,
        };
        let p = closed_area(k, b, f, accuracy, origin, area_estimate(&fbox), flags)?;
        // |area|, as `SmApiFaceComputeArea` takes it; the first moments flip with it
        area += p.area.abs();
        if first {
            let sign = if p.area < 0.0 { -1.0 } else { 1.0 };
            let [first_moments, ..] = p.moments;
            sum += first_moments * sign;
        }
    }
    Ok((area, sum))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 15-point Gauss-Kronrod rule integrates `x^n` on `[-1, 1]` exactly up to degree 22
    /// and its embedded 7-point Gauss rule up to degree 13; and the 7-point rule's to 10 and 5.
    #[test]
    fn kronrod_rules_are_exact_to_their_degrees() {
        let rule = |nodes: &[f64], weights: &[f64], n: i32| -> f64 {
            nodes
                .iter()
                .zip(weights)
                .map(|(&x, &w)| {
                    if x == 0.0 {
                        w * if n == 0 { 1.0 } else { 0.0 }
                    } else {
                        w * (det::powi(x, n) + det::powi(-x, n))
                    }
                })
                .sum()
        };
        let exact = |n: i32| {
            if n % 2 == 1 {
                0.0
            } else {
                2.0 / f64::from(n + 1)
            }
        };
        for (nodes, kronrod, gauss, dk, dg) in [
            (
                &KRONROD_NODES[..],
                &KRONROD_WEIGHTS[..],
                &GAUSS_WEIGHTS[..],
                10,
                5,
            ),
            (
                &KRONROD15_NODES[..],
                &KRONROD15_WEIGHTS[..],
                &GAUSS7_WEIGHTS[..],
                22,
                13,
            ),
        ] {
            for n in 0..=dk {
                let got = rule(nodes, kronrod, n);
                assert!((got - exact(n)).abs() <= 1e-15, "Kronrod degree {n}: {got}");
            }
            for n in 0..=dg {
                let got = rule(nodes, gauss, n);
                assert!((got - exact(n)).abs() <= 1e-15, "Gauss degree {n}: {got}");
            }
            // and no further: the Gauss rule misses the next even power
            assert!((rule(nodes, gauss, dg + 1) - exact(dg + 1)).abs() > 1e-15);
        }
    }
    /// `gauss3_integrate`'s single piece integrates `x^n` exactly to degree 5 (to rounding:
    /// three terms summing to at most `(b - a) M^n` in size, `M` the larger end's size,
    /// through fewer than 16 roundings each, as is the closed form) and a constant
    /// exactly, and misses degree 6 by its error term `(b - a)^7 f^(6) / 2016000`
    /// (about 0.22 here): it is kept to integrands shown of degree 5 at most.
    #[test]
    fn the_fixed_gauss_piece_is_exact_to_degree_five() {
        let k = Kernel::default();
        let (a, b) = (-0.5_f64, 2.0_f64);
        for n in 0..=6 {
            let mut y = [0.0];
            gauss3_integrate(&k, (a, b), &mut y, |x, dy| {
                dy[0] = det::powi(x, n);
                Ok(())
            })
            .unwrap();
            let exact = (det::powi(b, n + 1) - det::powi(a, n + 1)) / f64::from(n + 1);
            let err = (y[0] - exact).abs();
            let bound =
                crate::mass::integrator::gamma(32) * (b - a) * det::powi(b.abs().max(a.abs()), n);
            if n <= 5 {
                assert!(err <= bound, "degree {n}: {} vs {exact}", y[0]);
            } else {
                assert!(err > 0.1, "degree {n}: {} vs {exact}", y[0]);
            }
        }
        for c in [1.0, 100.0, 20_000.0, -50.0, 1.0 / 3.0] {
            let mut y = [0.0];
            gauss3_integrate(&k, (a, b), &mut y, |_, dy| {
                dy[0] = c;
                Ok(())
            })
            .unwrap();
            assert_eq!(y[0], (b - a) * c, "{c}");
        }
    }
    /// The closure polygons' volume group against closed forms. A planar polygon at height
    /// `h` (normal +z) has `∫ z n_z dA = h A`, `∫ x z n_z dA = h A x̄` and `∫ x² z n_z dA =
    /// h ∫ x² dA`; the fan of ruled triangles integrates these degree-2 integrands exactly
    /// (3-point Gauss rules, exact to degree 5), so each agrees to rounding: a few dozen
    /// operations of relative error `EPSILON` each. A changed rule weight or node moves them
    /// by its own size.
    #[test]
    fn polygon_closure_meets_the_closed_forms() {
        let tol = 64.0 * f64::EPSILON;
        // (points, area, x̄, ȳ, ∫x² dA, ∫xy dA)
        let square = [
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::new(1.0, 0.0, 2.0),
            Vec3::new(1.0, 1.0, 2.0),
            Vec3::new(0.0, 1.0, 2.0),
        ];
        let triangle = [
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::new(2.0, 0.0, 2.0),
            Vec3::new(0.0, 3.0, 2.0),
        ];
        // the triangle x/2 + y/3 <= 1: ∫x² dA = ∫0..2 3 x² (1 - x/2) dx = 2 and
        // ∫xy dA = ∫0..2 x (9/2) (1 - x/2)² dx = 2² 3² / 24 = 1.5
        for (points, area, cx, cy, xx, xy) in [
            (&square[..], 1.0, 0.5, 0.5, 1.0 / 3.0, 0.25),
            (&triangle[..], 3.0, 2.0 / 3.0, 1.0, 2.0, 1.5),
        ] {
            let mut out = [0.0; 13];
            polygon_closure(points, &mut out);
            let h = 2.0;
            // the closure's orientation is the caller's; read it from the volume term
            let sign = out[0].signum();
            let want = [
                (0, h * area),
                (1, h * area * cx),
                (2, h * area * cy),
                (3, h * h * area / 2.0),
                (4, h * xx),
                (9, h * xy),
            ];
            for (i, w) in want {
                let got = sign * out[i];
                assert!(
                    (got - w).abs() <= tol * w.abs(),
                    "term {i}: {got} against the closed form {w} ({points:?})"
                );
            }
        }
    }

    /// The fixed rule takes only what its degree argument covers
    /// (tangency-labs/solidcore#3325): a plane's trims proved inside its analytic domain
    /// over a base inside it, or any trims with its out-of-bounds evaluation on; not trims
    /// past the domain with it off, a trim with no control points to read, a base below the
    /// domain, a thickness (or a NaN one), or a surface that is no plane. A cylinder cap's circle is no straight trim: its outer
    /// level stays adaptive over the cap's fixed inner one, and its area is still `pi r^2`
    /// to the accuracy asked.
    #[test]
    fn the_fixed_rule_takes_only_planes_it_is_proved_on() {
        use crate::surface::surface::SurfaceKind;
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let f = *faces(&b).unwrap().first().unwrap();
        let surface = crate::topology::face::p2::surface(&b, f).unwrap().unwrap();
        let SurfaceKind::Plane(plane) = surface.kind() else {
            panic!("a box face is a plane");
        };
        let d = plane.step_uv_domain();
        let (u0, u1, v0, v1) = (d.u_min(), d.u_max(), d.v_min(), d.v_max());
        assert!([u0, u1, v0, v1].iter().all(|x| x.is_finite()) && u0 < u1 && v0 < v1);
        // (degree 1 B-splines, whose control points `trims_past` reads; a `Line` with no
        // NURB form is not proved inside, and is taken as leaving)
        let line = |a: (f64, f64), z: (f64, f64)| {
            gap_segment(Point3::new(a.0, a.1, 0.0), Point3::new(z.0, z.1, 0.0)).unwrap()
        };
        // (strictly inside: `trims_past` proves a control point inside by an interval
        // quotient, rounded outward, so one on the domain's edge is not proved)
        let at = |s: f64, t: f64| (u0 + s * (u1 - u0), v0 + t * (v1 - v0));
        let (a, b, c, far) = (at(0.25, 0.25), at(0.75, 0.25), at(0.5, 0.75), at(2.0, 0.25));
        let inside = [line(a, b), line(b, c), line(c, a)];
        let past = [line(a, far), line(far, c), line(c, a)];
        assert!(inside.iter().chain(&past).all(straight));
        let unproved = [crate::curve::line::Line::from_points(
            Point3::new(a.0, a.1, 0.0),
            Point3::new(c.0, c.1, 0.0),
            2,
        )]
        .map(Curve::from);
        let base = a.1;
        assert!(!polynomial_iso_lines(surface, &unproved, base, 0.0));
        assert!(polynomial_iso_lines(surface, &inside, base, 0.0), "{d:?}");
        assert!(!polynomial_iso_lines(surface, &past, base, 0.0));
        assert!(!polynomial_iso_lines(surface, &inside, v0 - (v1 - v0), 0.0));
        for thickness in [0.1, f64::NAN] {
            assert!(!polynomial_iso_lines(surface, &inside, base, thickness));
        }
        let was = plane.is_out_of_bounds_enabled();
        plane.base().set_out_of_bounds_enabled_in_place(true);
        let continued = polynomial_iso_lines(surface, &past, base, 0.0);
        plane.base().set_out_of_bounds_enabled_in_place(was);
        assert!(
            continued,
            "with out-of-bounds evaluation on, a plane is affine everywhere"
        );

        let r = 2.0;
        let mut cylinder =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, r, 3.0)
                .unwrap();
        let mut caps = 0;
        for f in faces(&cylinder).unwrap() {
            let surface = crate::topology::face::p2::surface(&cylinder, f)
                .unwrap()
                .unwrap()
                .clone();
            let trims =
                boundary(&k, &mut QueryTopology::Mutable((&mut cylinder).into()), f).unwrap();
            if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
                assert!(!polynomial_iso_lines(&surface, &trims, 0.0, 0.0));
                continue;
            }
            caps += 1;
            assert!(
                !trims.iter().any(straight),
                "a cap's circle is no straight trim"
            );
            let accuracy = 1e-10;
            let area = face_area(&k, &mut cylinder, f, accuracy).unwrap();
            let exact = PI * r * r;
            assert!(
                (area.abs() - exact).abs() <= accuracy * exact,
                "{area} vs {exact}"
            );
        }
        assert_eq!(caps, 2);
    }
    /// A surface of degree 2 in u and 1 in v over `[0, 1] x [0, 2]` with a v knot at 1, its
    /// rulings twisted; `weights` along u, times `end` on the last v row.
    fn twisted(weights: [f64; 3], end: f64) -> Surface {
        use crate::nurbs::b_spline_curve::p1::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        let mut points = Vec::new();
        let mut w = Vec::new();
        for (i, wi) in weights.into_iter().enumerate() {
            let x = i as f64;
            for (j, wj) in [1.0, 1.0, end].into_iter().enumerate() {
                let v = j as f64;
                points.push(Point3::new(
                    x + 0.3 * v,
                    x * x * (1.0 - v),
                    2.0 * v + 0.4 * x * v * v,
                ));
                w.push(wi * wj);
            }
        }
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::default(),
            u_multiplicities: &[3, 3],
            v_multiplicities: &[2, 1, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0, 2.0],
            knot_type: KnotType::default(),
            weights: Some(&w),
            uv_domain: None,
        })
        .unwrap()
        .into()
    }

    /// An iso-u line read off its piece's two ends has the integrand the surface's own
    /// evaluation gives, to rounding, all along the piece and in every component: on a
    /// cylinder, a cone and a ruled surface that twists, up to a v knot from below and on
    /// from it. Lines that are not straight, or run past the domain the evaluation clamps
    /// to, or belong to a thick face, are not read so.
    #[test]
    fn a_straight_iso_line_is_read_off_its_ends() {
        let mut k = Kernel::default();
        let mut surfaces = vec![twisted([1.0, 0.6, 1.7], 1.0)];
        for b in curved_bodies(&mut k) {
            for f in faces(&b).unwrap() {
                surfaces.push(
                    crate::topology::face::p2::surface(&b, f)
                        .unwrap()
                        .unwrap()
                        .clone(),
                );
            }
        }
        let layout = PrecisePropertyLayout::new(PPF_ALL);
        let mut straight_surfaces = 0;
        let mut polynomial_pieces = 0;
        for surface in &surfaces {
            let Some((lo, hi)) = straight_iso_lines(&k, surface, 0.0).unwrap() else {
                continue;
            };
            straight_surfaces += 1;
            assert_eq!(straight_iso_lines(&k, surface, 0.1).unwrap(), None);
            assert_eq!(straight_iso_lines(&k, surface, f64::NAN).unwrap(), None);
            let iso = IsoLine {
                surface,
                origin: Point3::new(0.2, -0.7, 0.4),
                thickness: 0.0,
                layout: &layout,
                accuracy: 1e-10,
                scale: &[],
                polynomial: false,
                straight_v: Some((lo, hi)),
                rough: false,
            };
            let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
            let mut breaks = vec![lo];
            breaks.extend(surface_knots_inside(&k, surface, SurfParamType::V, lo, hi).unwrap());
            breaks.push(hi);
            for iu in 0..=8 {
                let u = domain.u_min() + (domain.u_max() - domain.u_min()) * f64::from(iu) / 8.0;
                let plain =
                    OdeIsoCurveLength::new(&k, surface, u, iso.origin, iso.thickness, &layout);
                for ends in breaks.windows(2) {
                    let (v0, v1) = (ends[0], ends[1]);
                    let line = iso.piece(&k, u, v0, v1).unwrap();
                    if line.is_polynomial() {
                        polynomial_pieces += 1;
                        // one 3-point Gauss piece of it is the surface's own integral
                        let n = layout.num_components;
                        let mut one = vec![0.0; n];
                        let mut many = vec![0.0; n];
                        let mut row = vec![0.0; n + 1];
                        gauss3_integrate(&k, (v0, v1), &mut one, |v, g| {
                            line.evaluate(v, &mut row)?;
                            g.copy_from_slice(&row[1..]);
                            Ok(())
                        })
                        .unwrap();
                        let scale = vec![1.0; n];
                        kronrod15_integrate(&k, v0, v1, 1e-12, &scale, &mut many, |v, g| {
                            plain.evaluate(v, &mut row)?;
                            g.copy_from_slice(&row[1..]);
                            Ok(())
                        })
                        .unwrap();
                        let size = many.iter().fold(1.0_f64, |m, x| m.max(x.abs()));
                        for (a, b) in one.iter().zip(&many) {
                            assert!((a - b).abs() <= 1e-13 * size, "u {u}: {a} vs {b}");
                        }
                    }
                    for iv in 1..8 {
                        let v = v0 + (v1 - v0) * f64::from(iv) / 8.0;
                        let mut want = vec![0.0; layout.num_components + 1];
                        let mut got = want.clone();
                        plain.evaluate(v, &mut want).unwrap();
                        line.evaluate(v, &mut got).unwrap();
                        let size = want.iter().fold(1.0_f64, |m, x| m.max(x.abs()));
                        for (g, w) in got.iter().zip(&want) {
                            assert!((g - w).abs() <= 1e-13 * size, "u {u} v {v}: {g} vs {w}");
                        }
                    }
                }
            }
            // a piece that leaves the range is evaluated on the surface, clamped
            let past = iso.piece(&k, domain.u_min(), lo, hi + 1.0).unwrap();
            let plain = OdeIsoCurveLength::new(
                &k,
                surface,
                domain.u_min(),
                iso.origin,
                iso.thickness,
                &layout,
            );
            let mut want = vec![0.0; layout.num_components + 1];
            let mut got = want.clone();
            plain.evaluate(hi + 0.5, &mut want).unwrap();
            past.evaluate(hi + 0.5, &mut got).unwrap();
            assert_eq!(got, want);
        }
        // the ruled surface, the cylinder's wall and the cone's
        assert_eq!(straight_surfaces, 3);
        // the last two at each of the nine u, and nowhere on the twisted one
        assert_eq!(polynomial_pieces, 18);
        // weights that change along v bend the parameter along the ruling
        let uneven = twisted([1.0, 0.6, 1.7], 2.0);
        assert_eq!(straight_iso_lines(&k, &uneven, 0.0).unwrap(), None);
    }
    /// A strip's correspondence keeps its ends and the points where it bends: a line keeps
    /// only its ends, one kink only it, a curve every point, and a table of no width in the
    /// trim's parameter every point.
    #[test]
    fn a_correspondence_keeps_only_its_bends() {
        let grid = |f: &dyn Fn(f64) -> f64| -> Vec<(f64, f64)> {
            (0..=64)
                .map(|i| {
                    let tau = 2.0 + 3.0 * f64::from(i) / 64.0;
                    (tau, f(tau))
                })
                .collect()
        };
        let line = grid(&|tau| 7.0 - 4.0 * tau);
        let ends = [line[0], line[64]];
        assert_eq!(correspondence_bends(&line, 12.0), ends);
        // a kink at the grid's 40th point (tau = 3.875)
        let kink = grid(&|tau| if tau <= 3.875 { tau } else { 3.0 * tau - 7.75 });
        assert_eq!(
            correspondence_bends(&kink, 7.0),
            [kink[0], kink[40], kink[64]]
        );
        // the inverse of x(t) = 0.6 t + 0.4 t^2 on the grid of tau in [0, 1]: bent everywhere
        let curve: Vec<(f64, f64)> = (0..=64)
            .map(|i| {
                let x = f64::from(i) / 64.0;
                (x, (-0.6 + (0.36 + 1.6 * x).sqrt()) / 0.8)
            })
            .collect();
        assert_eq!(correspondence_bends(&curve, 1.0), curve);
        // a bend under EFF_ZERO of the span is no bend; one well over it is, and the points
        // either side of it are off their chords through it
        let mut nudged = line.clone();
        nudged[20].1 += 0.5 * EFF_ZERO * 12.0;
        assert_eq!(correspondence_bends(&nudged, 12.0), ends);
        nudged[20].1 += 10.0 * EFF_ZERO * 12.0;
        assert_eq!(
            correspondence_bends(&nudged, 12.0),
            [line[0], line[19], nudged[20], line[21], line[64]]
        );
        let flat = vec![(1.0, 0.0), (1.0, 0.5), (1.0, 1.0)];
        assert_eq!(correspondence_bends(&flat, 1.0), flat);
    }

    use crate::geom::attribute::{Attribute, Behavior};

    #[test]
    fn vector_attribute_subclasses_supply_mass_values() {
        let value = Vec3::new(2.0, 0.3, 0.0);
        for attribute in [
            Attribute::vector3d(ids::MASS_PROPERTIES, value, Behavior::Copy),
            Attribute::color(ids::MASS_PROPERTIES, value, Behavior::Copy),
        ] {
            let mut store = AttributeStore::default();
            let key = ObjectKey(7);
            let handle = store.insert(attribute).unwrap();
            store.add_attribute(key, handle).unwrap();
            let attrs = PropertyAttributes {
                store: &store,
                key_of: &|_| key,
            };
            assert_eq!(
                attrs
                    .mass_vector(EntityRef::Edge(EdgeId::from_index(0)), Vec3::ZERO)
                    .unwrap(),
                value
            );
        }
    }
    /// A tube of triangular section, z from 0 to 1, closed along u (its first and last rows
    /// one) where `closed`, else its last row moved off the first.
    fn triangle_tube(closed: bool) -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        let last = if closed { [1.0, 0.0] } else { [1.0, 0.5] };
        let ring = [[1.0, 0.0], [-0.5, 0.8], [-0.5, -0.8], last];
        let pw: Vec<Vec<CPoint>> = ring
            .iter()
            .map(|&[x, y]| vec![CPoint::new(x, y, 0.0, 1.0), CPoint::new(x, y, 1.0, 1.0)])
            .collect();
        let u = [0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0];
        let v = [0.0, 0.0, 1.0, 1.0];
        Surface::from(BSplineSurface::from_data(3, 1, 1, 1, 5, 3, &pw, &u, &v).unwrap())
    }

    /// The four sides of the uv box `[u0, u1] × [v0, v1]`.
    fn uv_box(u0: f64, u1: f64, v0: f64, v1: f64) -> Vec<Curve> {
        let corners = [(u0, v0), (u1, v0), (u1, v1), (u0, v1), (u0, v0)];
        corners
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                Curve::from(
                    crate::nurbs::b_spline_curve::BSplineCurve::create_line_segment(
                        2,
                        Vec3::new(a.0, a.1, 0.0),
                        Vec3::new(b.0, b.1, 0.0),
                    )
                    .unwrap(),
                )
            })
            .collect()
    }

    /// Trims a whole period off a closed spline's knot range are moved back onto it before a
    /// face is integrated (a builder left them there; continued or clamped, the surface is
    /// another there), and only then: on the range, or on a surface that does not close.
    #[test]
    fn trims_a_period_round_a_closed_spline_are_moved_onto_its_range() {
        let k = Kernel::default();
        let tube = triangle_tube(true);
        let mut trims = uv_box(1.1, 1.4, 0.2, 0.8);
        let shift = period_shift(&tube, &trims).unwrap().expect("moved");
        for c in &mut trims {
            shifted(&k, c, &shift).unwrap();
        }
        let start = trims[0]
            .evaluate_point(&k, trims[0].natural_interval().min())
            .unwrap();
        assert!(
            (start.x - 0.1).abs() < 1e-12 && (start.y - 0.2).abs() < 1e-12,
            "{start:?}"
        );
        // A period below the range: moved up.
        let below = uv_box(-0.9, -0.6, 0.2, 0.8);
        assert!(period_shift(&tube, &below).unwrap().is_some());
        // On the range: nothing to move.
        assert!(period_shift(&tube, &uv_box(0.1, 0.4, 0.2, 0.8))
            .unwrap()
            .is_none());
        // A surface that does not close: trims off its range are not a period round.
        assert!(
            period_shift(&triangle_tube(false), &uv_box(1.1, 1.4, 0.2, 0.8))
                .unwrap()
                .is_none()
        );
        // Trims across the seam (no one move puts them all on the range), and trims whose control
        // box starts on the range but reaches past it (a rational trim's control points may lie
        // off the range while the trim does not), are left where they are.
        for (u0, u1) in [(0.9, 1.2), (0.1, 2.1), (1.1, 2.3)] {
            assert!(
                period_shift(&tube, &uv_box(u0, u1, 0.2, 0.8))
                    .unwrap()
                    .is_none(),
                "[{u0}, {u1}]"
            );
        }
    }

    /// A ball of radius 6 about the origin cut at x = 2 (its pole is up z, so the cut's circle is no
    /// line in its parameters): the face of the ball that is left, and the B-rep.
    fn cut_ball(k: &mut Kernel) -> (Brep, FaceId) {
        use crate::primitive::api_primitives as p;
        let ball = p::create_sphere(k, Point3::ZERO, 6.0).unwrap();
        let half = p::create_box(k, Point3::new(2.0, -10.0, -10.0), 20.0, 20.0, 20.0).unwrap();
        let mut b = crate::boolean::api_brep::boolean_difference(k, ball, half).unwrap();
        // the trims made once, as on any measured body
        brep_area(k, &mut b, 1e-8).unwrap();
        let on_ball: Vec<FaceId> = faces(&b)
            .unwrap()
            .into_iter()
            .filter(|&f| is_quadric_or_torus(&b, f).unwrap())
            .collect();
        let [f] = on_ball[..] else {
            panic!("the ball's face is one: {on_ball:?}");
        };
        (b, f)
    }

    /// #40552: the ball's zone from x = -6 to 2 is 2 pi R h = 96 pi, its centroid the middle of its
    /// height (a zone's area is even along its axis). Over the trim fitted to the cut's circle it
    /// was 1.3e-5 off (as SolidCraft 0.72.0 measures it); closed onto the circle, on its own, in the
    /// body's area and in the solid's properties, it is right, the volume too, and the same read
    /// only.
    #[test]
    fn a_cut_balls_area_is_closed_onto_the_cuts_circle() {
        let mut k = Kernel::default();
        let (mut b, f) = cut_ball(&mut k);
        let (zone, disk) = (96.0 * PI, 32.0 * PI);
        let (area, centre) = face_centroid(&k, &mut b, f, 1e-9).unwrap();
        let over_trims = face_centroid_over_trims(&k, &mut b, f, 1e-9).unwrap().0;
        assert!(
            near(area, zone, 1e-10),
            "{area} for {zone}, {over_trims} over the trims"
        );
        assert!(
            (over_trims - zone).abs() > 100.0 * (area - zone).abs(),
            "the trim is fitted: {over_trims}, {area} for {zone}"
        );
        assert!(
            centre.distance(Point3::new(-2.0, 0.0, 0.0)) < 1e-8,
            "{centre:?}"
        );
        assert!(near(face_area(&k, &mut b, f, 1e-9).unwrap(), zone, 1e-10));
        assert!(near(
            brep_area(&k, &mut b, 1e-9).unwrap(),
            zone + disk,
            1e-10
        ));
        let read = face_centroid_prepared(&k, &b, f, 1e-9).unwrap();
        assert_eq!((area.to_bits(), centre), (read.0.to_bits(), read.1));
        let whole = estimated(&k, &mut b, &MassPropertyRequest::centroidal()).unwrap();
        assert!(near(whole.area, zone + disk, 1e-9), "{}", whole.area);
        // the ball less the cap 4 high: pi h^2 (R - h / 3)
        let volume = 288.0 * PI - 16.0 * PI * (6.0 - 4.0 / 3.0);
        assert!(
            near(whole.volume, volume, 1e-9),
            "{} for {volume}",
            whole.volume
        );
    }

    /// #40552: where the edge is not to be trusted more than the trim, the area is the one over the
    /// trims, to the bit: an edge looser than ten times a new one's tolerance, as in an imported
    /// part; one farther from its trim than its tolerance; one off the surface, here by 1e-5 at
    /// the most, as where it is fitted itself; and one whose vertex is loose.
    #[test]
    fn a_loose_edge_leaves_the_area_over_the_trims() {
        let mut k = Kernel::default();
        let (mut b, f) = cut_ball(&mut k);
        let cut: Vec<EdgeId> = crate::topology::face::p4::edges(&b, f, None, false, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                let edge = b.edge(e).unwrap();
                let middle = edge.interval.evaluate(0.5);
                let at = edge.curve.as_ref().unwrap().evaluate_point(&k, middle);
                (at.unwrap().x - 2.0).abs() < 1e-6
            })
            .collect();
        assert!(!cut.is_empty(), "the cut's circle");
        let bits = |b: &mut Brep| {
            let measure = |(area, centre): (f64, Point3)| (area.to_bits(), centre);
            (
                measure(face_centroid(&k, b, f, 1e-9).unwrap()),
                measure(face_centroid_over_trims(&k, b, f, 1e-9).unwrap()),
            )
        };
        let (closed, over_trims) = bits(&mut b);
        assert_ne!(closed, over_trims, "the exact edge is closed onto");
        for (what, tolerance, shift) in [
            ("a loose edge", Some(2e-4), 0.0),
            ("a strip wider than its edge's tolerance", Some(1e-9), 0.0),
            ("an edge off the ball", Some(5e-5), 3e-5),
        ] {
            let was: Vec<(Option<Curve>, f64)> = cut
                .iter()
                .map(|&e| {
                    let edge = b.edge_mut(e).unwrap();
                    let was = (edge.curve.clone(), edge.tolerance);
                    if let Some(t) = tolerance {
                        edge.tolerance = t;
                    }
                    if shift != 0.0 {
                        let by = Vec3::new(1.0, 0.0, 0.0) * shift;
                        let moved = shifted_curve(&k, edge.curve.as_ref().unwrap(), by);
                        edge.curve = Some(moved);
                    }
                    was
                })
                .collect();
            let (measured, trims) = bits(&mut b);
            assert_eq!(measured, trims, "{what}");
            for (&e, (curve, tolerance)) in cut.iter().zip(was) {
                let edge = b.edge_mut(e).unwrap();
                (edge.curve, edge.tolerance) = (curve, tolerance);
            }
        }
        assert_eq!(bits(&mut b).0, closed, "as it was");
        // and a vertex that far from its edges' ends
        let ends: Vec<(VertexId, Point3)> = cut
            .iter()
            .flat_map(|&e| b.edge(e).unwrap().vertices)
            .map(|v| (v, b.vertex(v).unwrap().point))
            .collect();
        for &(v, p) in &ends {
            b.vertex_mut(v).unwrap().point = p + Vec3::new(0.0, 2e-4, 0.0);
        }
        let (measured, trims) = bits(&mut b);
        assert_eq!(measured, trims, "a loose vertex");
        for &(v, p) in &ends {
            b.vertex_mut(v).unwrap().point = p;
        }
        assert_eq!(bits(&mut b).0, closed, "as it was");
    }

    /// `curve` moved by `by`.
    fn shifted_curve(k: &Kernel, curve: &Curve, by: Vec3) -> Curve {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let mut moved = curve.clone();
        moved
            .transform(k, &Axis2Placement::new(by, x, y), None)
            .unwrap();
        moved
    }

    /// #40552: a face whose trims are straight lines in its parameters is its edges' own: the box's,
    /// the cylinder's, the cone's, the ball's and the torus's faces run no closure and measure as over
    /// their trims, to the bit.
    #[test]
    fn a_face_with_straight_trims_runs_no_closure_for_its_area() {
        let mut k = Kernel::default();
        for mut b in curved_bodies(&mut k) {
            for f in faces(&b).unwrap() {
                k.work_counters.reset();
                let (area, centre) = face_centroid(&k, &mut b, f, 1e-8).unwrap();
                assert_eq!(k.work_counters.mass_closure_evaluations(), 0, "{f:?}");
                let over = face_centroid_over_trims(&k, &mut b, f, 1e-8).unwrap();
                assert_eq!(
                    (area.to_bits(), centre),
                    (over.0.to_bits(), over.1),
                    "{f:?}"
                );
            }
        }
    }

    #[test]
    fn face_area_makes_missing_uv_trims_on_the_callers_brep() {
        // Upstream's `SmFace::ComputePreciseProperties` builds its oriented trim boundary on
        // the face itself, so the UV trims it makes stay on the B-rep.
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        let uses: Vec<_> = b.edgeuses().ids().collect();
        for u in uses {
            b.edgeuse_mut(u).unwrap().uv_trim_curve = None;
        }
        let f = *faces(&b).unwrap().first().unwrap();
        let area = face_area(&k, &mut b, f, 1e-6).unwrap();
        assert!((area - 1.0).abs() <= 1e-9, "{area}");
        assert!(
            b.edgeuses().iter().any(|(_, u)| u.uv_trim_curve.is_some()),
            "the trims are made on the box itself"
        );
    }
    /// A body whose topology links the caller left out (the B-rep's links are public) is
    /// the caller's: a named invalid-input cause with `SM_ERR_NULL_POINTER`, not a defect.
    #[test]
    fn a_missing_link_of_the_callers_body_is_refused_by_name() {
        let mut k = Kernel::default();
        let boxed = |k: &mut Kernel| {
            crate::primitive::api_primitives::create_box(k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap()
        };
        // a face use without its mate
        let mut b = boxed(&mut k);
        let f = *faces(&b).unwrap().first().unwrap();
        let fu = b.face(f).unwrap().faceuse.unwrap();
        b.faceuse_mut(fu).unwrap().mate = None;
        let err = brep_volume_default(&k, &mut b, 1e-6).unwrap_err();
        assert_eq!(
            err.mass_failure(),
            Some(&MassFailure::FaceuseWithoutMate),
            "{err}"
        );
        assert_eq!(err.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(err.kind(), crate::error::ErrorKind::InvalidInput);
        assert!(!err.is_defect(), "{err}");
        // (`face_area` on a face without its face use, or with an edge use without its
        // edge, is refused earlier as invalid input, by `topology::face::p1` and `p4`)
    }
    /// A trim whose point is not finite is refused as such at once, not bisected to the
    /// depth bound and reported as step control.
    #[test]
    fn a_non_finite_trim_point_is_refused_by_name() {
        let k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(
            &mut Kernel::default(),
            Point3::ZERO,
            1.0,
            1.0,
            1.0,
        )
        .unwrap();
        let f = *faces(&b).unwrap().first().unwrap();
        let surface = crate::topology::face::p2::surface(&b, f).unwrap().unwrap();
        let layout = PrecisePropertyLayout::new(PPF_AREA);
        let scale = vec![1.0; layout.num_components];
        let iso = IsoLine {
            surface,
            origin: Point3::ZERO,
            thickness: 0.0,
            layout: &layout,
            accuracy: 1e-10,
            scale: &scale,
            polynomial: false,
            straight_v: None,
            rough: false,
        };
        let trim = Curve::from(crate::curve::line::Line::from_points(
            Point3::new(0.5, f64::NAN, 0.0),
            Point3::new(0.5, 1.0, 0.0),
            2,
        ));
        let mut scratch = vec![0.0; layout.num_components + 1];
        let mut dy = vec![0.0; layout.num_components];
        let err = trim_integrand(&k, &iso, &trim, 0.0, 0.5, &mut scratch, &mut dy).unwrap_err();
        assert!(err.to_string().contains("not finite"), "{err}");
        assert_eq!(err.mass_failure(), Some(&MassFailure::TrimNotFinite));
        assert_eq!(err.upstream_status(), Some(SM_ERR));
    }
    /// A constant integrand is integrated exactly: the piece's width times it, whatever its
    /// size (summed weight by weight, the rounded Kronrod weights' sum `2 + 2^-54` put
    /// 10^4 over `[0, 100]` 1 ulp over 10^6).
    #[test]
    fn a_constant_is_integrated_exactly() {
        let k = Kernel::default();
        for c in [1.0, 100.0, 10_000.0, 20_000.0, -50.0, 1.0 / 3.0] {
            for (a, b) in [(0.0, 100.0), (-1.0, 1.0), (0.0, 2.0), (-35.0, 65.0)] {
                let mut y = [0.0];
                kronrod_integrate(&k, a, b, 1e-10, &[1.0], &mut y, |_, dy| {
                    dy[0] = c;
                    Ok(())
                })
                .unwrap();
                assert_eq!(y[0], (b - a) * c, "{c} over [{a}, {b}]");
            }
        }
    }
    /// #15021: a 100 x 100 x 2 box away from the origin, about the middle of its box (as the
    /// app measures a body), has volume exactly 20000 and area exactly 20800: every face's
    /// integrand is constant.
    #[test]
    fn a_plate_box_is_measured_exactly() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-30.0, -35.0, 10.0),
            100.0,
            100.0,
            2.0,
        )
        .unwrap();
        let bbox = crate::query::api_queries::brep_bounding_box(&k, &b, true).unwrap();
        let store = no_attributes();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let p = brep_properties_in_box(
            &k,
            &mut b,
            1e-8,
            bbox.mid(),
            MassPropertyBehavior::default(),
            &attrs,
            &bbox,
        )
        .unwrap();
        assert_eq!(p.volume, 20_000.0, "{p:?}");
        assert_eq!(p.area, 20_800.0, "{p:?}");
    }

    /// #33013's turn is only for a body thin along one direction. A box 200 x 400 x 300
    /// shelled to a 0.5 wall is thin in every direction: about the middle of its box its face
    /// summands add up, by magnitude, to about 185 times its volume, as a thin ring's do, but
    /// its area spreads about as far every way. It is measured in one pass, as before the
    /// turn, both square (its least spread is along x, which the turn would take to z) and
    /// turned about x by the 3-4-5 rotation, and its volume is `200 400 300 - 199 399 299`.
    #[test]
    fn a_shelled_box_is_measured_in_one_pass_square_or_turned() {
        let exact = 200.0 * 400.0 * 300.0 - 199.0 * 399.0 * 299.0;
        for turned in [false, true] {
            let mut k = Kernel::default();
            let corner = Point3::new(-30.0, -35.0, 10.0);
            let outer =
                crate::primitive::api_primitives::create_box(&mut k, corner, 200.0, 400.0, 300.0)
                    .unwrap();
            let inner = crate::primitive::api_primitives::create_box(
                &mut k,
                corner + Vec3::new(0.5, 0.5, 0.5),
                199.0,
                399.0,
                299.0,
            )
            .unwrap();
            let mut b = crate::boolean::api_brep::boolean_difference(&mut k, outer, inner).unwrap();
            if turned {
                let about_x = [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 0.6, -0.8, 0.0],
                    [0.0, 0.8, 0.6, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ];
                transform_matrix(&mut k, &mut b, &about_x, false).unwrap();
            }
            let bbox = crate::query::api_queries::brep_bounding_box(&k, &b, true).unwrap();
            let store = no_attributes();
            let attrs = PropertyAttributes {
                store: &store,
                key_of: &|_| ObjectKey(0),
            };
            k.work_counters.reset();
            let p = brep_properties_in_box(
                &k,
                &mut b,
                1e-8,
                bbox.mid(),
                MassPropertyBehavior::default(),
                &attrs,
                &bbox,
            )
            .unwrap();
            assert_eq!(k.work_counters.mass_turned_passes(), 0, "turned {turned}");
            assert!(
                (p.volume - exact).abs() <= 1e-6 * exact,
                "turned {turned}: volume {} where it is {exact}",
                p.volume
            );
        }
    }

    /// A tube 2000 across, 10 long and 0.01 thick in its wall, turned about x by the 3-4-5
    /// rotation: its two side faces' summands cancel about 6e4-fold, and its area spreads least
    /// along its axis, so it is measured again turned with its axis along z. A work budget spent
    /// in that second pass stops the measure as out of fuel: only failures other than a stop
    /// keep the first pass's measure.
    #[test]
    fn a_work_budget_spent_in_the_turned_pass_stops_the_measure() {
        let about_x = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.6, -0.8, 0.0],
            [0.0, 0.8, 0.6, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let measure = |cancel: crate::kernel::CancelToken| {
            let mut k = Kernel::default();
            let base = Point3::new(5.0, -3.0, 2.0);
            let outer =
                crate::primitive::api_primitives::create_cylinder(&mut k, base, 1000.0, 10.0)
                    .unwrap();
            let inner = crate::primitive::api_primitives::create_cylinder(
                &mut k,
                base + Vec3::new(0.0, 0.0, -1.0),
                999.99,
                12.0,
            )
            .unwrap();
            let mut b = crate::boolean::api_brep::boolean_difference(&mut k, outer, inner).unwrap();
            transform_matrix(&mut k, &mut b, &about_x, false).unwrap();
            let bbox = crate::query::api_queries::brep_bounding_box(&k, &b, true).unwrap();
            let store = no_attributes();
            let attrs = PropertyAttributes {
                store: &store,
                key_of: &|_| ObjectKey(0),
            };
            k.work_counters.reset();
            k.cancel = Some(cancel.clone());
            let p = brep_properties_in_box(
                &k,
                &mut b,
                1e-8,
                bbox.mid(),
                MassPropertyBehavior::default(),
                &attrs,
                &bbox,
            );
            (
                p,
                k.work_counters.mass_turned_passes(),
                cancel.polls().unwrap(),
            )
        };
        let (whole, turned, polls) = measure(crate::kernel::CancelToken::after_polls(u64::MAX));
        let exact = std::f64::consts::PI * (1000.0 * 1000.0 - 999.99 * 999.99) * 10.0;
        let whole = whole.unwrap();
        assert_eq!(turned, 1);
        assert!(
            (whole.volume - exact).abs() <= 1e-6 * exact,
            "volume {} where it is {exact}",
            whole.volume
        );
        // the last poll is the turned pass's
        let (spent, turned, _) = measure(crate::kernel::CancelToken::with_fuel(polls - 1));
        assert_eq!(turned, 1);
        assert!(
            spent.as_ref().is_err_and(SolidError::is_out_of_fuel),
            "{spent:?}"
        );
    }

    /// #27205: a cylinder of radius 0.0075 and height 0.015 based at (1e5, -2e5, 5e4), 1.5e7
    /// of its sizes from the origin, measures (it failed as not converging: its integrands,
    /// evaluated at world points, are only about 3e-9 exact relative to its size, and step
    /// control could not hold a piece to the 1e-8 asked) around the closed forms: volume
    /// `pi r^2 h`, the centroid half way up the axis, `m (3 r^2 + h^2) / 12` across the axis
    /// and `m r^2 / 2` along it about the centroid; and about its base centre, the same
    /// moments moved by the parallel-axis rule. The bounds: the body was built at world
    /// points, so each of its lengths is off by a few rounding units of 2.3e5 (3e-11 each,
    /// 4e-9 of the radius), at most 2e-8 of a volume and 4e-8 of a second moment, beside
    /// the 1e-8 the integration is asked for: 1e-7 and 1e-6 hold both with room.
    #[test]
    fn a_small_cylinder_far_from_the_origin_is_measured() {
        let (r, h) = (0.0075, 0.015);
        let base = Point3::new(1.0e5, -2.0e5, 5.0e4);
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylinder(&mut k, base, r, h).unwrap();
        let store = no_attributes();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let c = brep_mass_properties_estimated(
            &k,
            &mut b,
            1e-8,
            &MassPropertyRequest::centroidal(),
            &attrs,
        )
        .unwrap();
        let near = |got: f64, want: f64, rel: f64| (got - want).abs() <= rel * want.abs();
        let volume = PI * r * r * h;
        assert!(near(c.volume, volume, 1e-7), "{c:?}");
        let centre = base + Vec3::new(0.0, 0.0, h / 2.0);
        assert!((c.centroid - centre).length() <= 1e-7 * r, "{c:?}");
        let across = volume * (3.0 * r * r + h * h) / 12.0;
        let along = volume * r * r / 2.0;
        assert!(near(c.inertia.x, across, 1e-6), "{c:?}");
        assert!(near(c.inertia.y, across, 1e-6), "{c:?}");
        assert!(near(c.inertia.z, along, 1e-6), "{c:?}");
        // about the base centre: across the axis gains m (h/2)^2, along it nothing
        let p = brep_mass_properties_estimated(
            &k,
            &mut b,
            1e-8,
            &MassPropertyRequest::api(1.0, base),
            &attrs,
        )
        .unwrap();
        let shifted = across + volume * h * h / 4.0;
        assert!(near(p.inertia.x, shifted, 1e-6), "{p:?}");
        assert!(near(p.inertia.y, shifted, 1e-6), "{p:?}");
        assert!(near(p.inertia.z, along, 1e-6), "{p:?}");
    }

    /// #29866: a solid far smaller than a millimetre is measured, not refused as having no
    /// volume: a cylinder of radius 0.000015 and height 0.00002 (the size of the tip a block
    /// leaves of a cone) has volume `pi r^2 h` = 1.4e-14, under the 1e-12 a body of a
    /// millimetre or more must have, at the origin and 0.3 away from it. Its lengths are exact
    /// to a few rounding units of 0.3 (6e-17, 4e-12 of the radius), so 1e-7 of the volume
    /// holds with room beside the 1e-8 asked for.
    #[test]
    fn a_solid_smaller_than_a_micrometre_is_measured() {
        let (r, h) = (0.000_015, 0.000_02);
        for base in [Point3::new(0.0, 0.0, 0.0), Point3::new(0.3, 0.2, 0.19998)] {
            let mut k = Kernel::default();
            let mut b =
                crate::primitive::api_primitives::create_cylinder(&mut k, base, r, h).unwrap();
            let store = no_attributes();
            let attrs = PropertyAttributes {
                store: &store,
                key_of: &|_| ObjectKey(0),
            };
            let c = brep_mass_properties_estimated(
                &k,
                &mut b,
                1e-8,
                &MassPropertyRequest::centroidal(),
                &attrs,
            )
            .unwrap_or_else(|e| panic!("{base:?}: {e}"));
            let volume = PI * r * r * h;
            assert!(
                (c.volume - volume).abs() <= 1e-7 * volume,
                "{base:?}: {c:?}"
            );
            let centre = base + Vec3::new(0.0, 0.0, h / 2.0);
            assert!(
                (c.centroid - centre).length() <= 1e-6 * r,
                "{base:?}: {c:?}"
            );
        }
    }

    /// #38455: a trim that rises off `v = 0` by less than `1 / f64::MAX` makes iso-u pieces so
    /// short that one over their length is not finite: they are measured as any other. A
    /// cylinder of radius 2 and height 3, turned about x by the 3-4-5 rotation so its side has
    /// volume moments, its bottom circle's trim on the side drawn from `v = 0` to `v = rise`:
    /// its volume is still `pi r^2 h` and its area `2 pi r (r + h)`.
    #[test]
    fn a_trim_that_rises_by_next_to_nothing_is_measured() {
        use crate::surface::surface::SurfaceKind;
        let (r, h) = (2.0, 3.0);
        for rise in [f64::from_bits(1), 1e-309, 1e-300, 1e-24] {
            let mut k = Kernel::default();
            let mut b =
                crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, r, h)
                    .unwrap();
            let about_x = [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.6, -0.8, 0.0],
                [0.0, 0.8, 0.6, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            transform_matrix(&mut k, &mut b, &about_x, false).unwrap();
            let mut raised = 0;
            for f in faces(&b).unwrap() {
                let surface = crate::topology::face::p2::surface(&b, f).unwrap().unwrap();
                if matches!(surface.kind(), SurfaceKind::Plane(_)) {
                    continue;
                }
                boundary(&k, &mut QueryTopology::Mutable((&mut b).into()), f).unwrap();
            }
            let uses: Vec<_> = b.edgeuses().ids().collect();
            for u in uses {
                let Some(trim) = b.edgeuse(u).unwrap().uv_trim_curve.as_ref() else {
                    continue;
                };
                let ivl = trim.natural_interval();
                let from = trim.evaluate_point(&k, ivl.min()).unwrap();
                let to = trim.evaluate_point(&k, ivl.max()).unwrap();
                let mid = trim
                    .evaluate_point(&k, 0.5 * (ivl.min() + ivl.max()))
                    .unwrap();
                if [from, mid, to].iter().any(|p| p.y != 0.0) {
                    continue;
                }
                let line = crate::nurbs::b_spline_curve::BSplineCurve::create_line_segment(
                    2,
                    Vec3::new(from.x, 0.0, 0.0),
                    Vec3::new(to.x, rise, 0.0),
                )
                .unwrap();
                b.edgeuse_mut(u).unwrap().uv_trim_curve = Some(line.into());
                raised += 1;
            }
            assert!(raised > 0, "a trim along v = 0 on the side");
            let store = no_attributes();
            let attrs = PropertyAttributes {
                store: &store,
                key_of: &|_| ObjectKey(0),
            };
            let c = brep_mass_properties_estimated(
                &k,
                &mut b,
                1e-8,
                &MassPropertyRequest::centroidal(),
                &attrs,
            )
            .unwrap_or_else(|e| panic!("rise {rise:e}: {e}"));
            let volume = PI * r * r * h;
            assert!(
                (c.volume - volume).abs() <= 1e-7 * volume,
                "rise {rise:e}: {c:?}"
            );
            let area = 2.0 * PI * r * (r + h);
            assert!((c.area - area).abs() <= 1e-7 * area, "rise {rise:e}: {c:?}");
        }
    }

    /// #27205: a body far from the origin holding a curve of a kind with no transform is not
    /// moved to be measured: it is measured where it stands, as it was before far bodies were
    /// moved. A 2 mm cube at (1e5, -2e5, 5e4), 1e5 of its sizes out, with one edge's curve
    /// replaced by a Hermite curve along the same segment: a move of it refuses, the body is
    /// told apart before any move is tried ([`moves_by_itself`]), and the cube still has
    /// volume 8 and area 24, exactly, its faces' integrands being constant, as the #15021
    /// plate's. The plain cube beside it is moved.
    #[test]
    fn a_far_body_that_cannot_be_moved_is_measured_where_it_stands() {
        use crate::curve::hermite_curve::HermiteCurve;
        let corner = Point3::new(1.0e5, -2.0e5, 5.0e4);
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, corner, 2.0, 2.0, 2.0).unwrap();
        let plain = b.clone_standing_for_self_keeping_definitions().unwrap();
        let e = edges(&b).unwrap()[0];
        let [v0, v1] = b.edge(e).unwrap().vertices;
        let (p0, p1) = (b.vertex(v0).unwrap().point, b.vertex(v1).unwrap().point);
        let owner = b.edge(e).unwrap().curve.as_ref().unwrap().owner();
        let mut hermite = Curve::from(HermiteCurve::new(p0, p1 - p0, p1, p1 - p0, 3));
        let _ = hermite.set_owner(owner, None);
        b.edge_mut(e).unwrap().curve = Some(hermite);
        assert!(moves_by_itself(&QueryTopology::Prepared(&plain)).unwrap());
        assert!(!moves_by_itself(&QueryTopology::Prepared(&b)).unwrap());
        // a move of this body refuses
        let to_origin = Axis2Placement::new(Point3::ZERO - corner, Vec3::X, Vec3::Y);
        let mut copy = b.clone_standing_for_self_keeping_definitions().unwrap();
        assert!(transform(&mut k, &mut copy, &to_origin, None, false).is_err());
        let store = no_attributes();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let m = brep_mass_properties_estimated(
            &k,
            &mut b,
            1e-8,
            &MassPropertyRequest::centroidal(),
            &attrs,
        )
        .unwrap();
        assert_eq!(m.volume, 8.0, "{m:?}");
        assert_eq!(m.area, 24.0, "{m:?}");
        assert!(
            (m.centroid - (corner + Vec3::new(1.0, 1.0, 1.0))).length() <= 1e-9,
            "{m:?}"
        );
    }

    /// [`brep_properties_in_box_terms`] returns [`brep_properties_in_box`]'s total bit for
    /// bit with two summands per face use of a box, and refuses a body with a shell vertex,
    /// whose ball it does not record.
    #[test]
    fn properties_terms_match_the_total_and_refuse_a_shell_vertex() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-3.0, 5.0, 1.0),
            7.0,
            2.0,
            3.0,
        )
        .unwrap();
        let bbox = crate::query::api_queries::brep_bounding_box(&k, &b, true).unwrap();
        let store = no_attributes();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let behavior = MassPropertyBehavior::default();
        let p =
            brep_properties_in_box(&k, &mut b, 1e-8, bbox.mid(), behavior, &attrs, &bbox).unwrap();
        let (total, terms) =
            brep_properties_in_box_terms(&k, &mut b, 1e-8, bbox.mid(), behavior, &attrs, &bbox)
                .unwrap();
        assert_eq!(total.volume.to_bits(), p.volume.to_bits());
        assert_eq!(total.area.to_bits(), p.area.to_bits());
        // (each of the 6 face uses, then its closure strips and corners)
        assert_eq!(terms.len(), 12, "{terms:?}");
        let mut sum = PreciseProperties::default();
        for t in &terms {
            add(&mut sum, t, 1.0);
        }
        assert_eq!(sum.volume.to_bits(), p.volume.to_bits());
        assert_eq!(sum.area.to_bits(), p.area.to_bits());

        crate::topology::brep::p2::make_shell_vertex_topology(&mut b, None).unwrap();
        let refused =
            brep_properties_in_box_terms(&k, &mut b, 1e-8, bbox.mid(), behavior, &attrs, &bbox);
        assert!(
            matches!(refused, Err(SolidError::Unsupported { .. })),
            "{refused:?}"
        );
        // (the total alone still measures it)
        brep_properties_in_box(&k, &mut b, 1e-8, bbox.mid(), behavior, &attrs, &bbox).unwrap();
    }
    fn no_attributes() -> AttributeStore {
        AttributeStore::default()
    }

    fn estimated(
        k: &Kernel,
        b: &mut Brep,
        request: &MassPropertyRequest,
    ) -> Result<EstimatedMassProperties> {
        let store = no_attributes();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        brep_mass_properties_estimated(k, b, 1e-8, request, &attrs)
    }

    fn near(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol * b.abs().max(1.0)
    }

    /// A 1 x 2 x 3 box: volume 6, area 22, centroid its middle, centroidal inertia
    /// m (b^2 + c^2) / 12 and its turns, no products.
    #[test]
    fn centroidal_mass_properties_of_a_box() {
        let mut k = Kernel::default();
        let o = Point3::new(10.0, -20.0, 30.0);
        let mut b = crate::primitive::api_primitives::create_box(&mut k, o, 1.0, 2.0, 3.0).unwrap();
        let r = estimated(&k, &mut b, &MassPropertyRequest::centroidal()).unwrap();
        assert_eq!(r.requested_accuracy, 1e-8);
        assert!(
            near(r.volume, 6.0, 1e-9) && near(r.mass, 6.0, 1e-9),
            "{r:?}"
        );
        assert!(near(r.area, 22.0, 1e-9), "{r:?}");
        let c = o + Vec3::new(0.5, 1.0, 1.5);
        assert!((r.centroid - c).length() <= 1e-9, "{r:?}");
        let (ixx, iyy, izz) = (6.0 * 13.0 / 12.0, 6.0 * 10.0 / 12.0, 6.0 * 5.0 / 12.0);
        assert!(near(r.inertia.x, ixx, 1e-8), "{r:?}");
        assert!(near(r.inertia.y, iyy, 1e-8), "{r:?}");
        assert!(near(r.inertia.z, izz, 1e-8), "{r:?}");
        for p in [r.products.x, r.products.y, r.products.z] {
            assert!(p.abs() <= 1e-8, "{r:?}");
        }
        // the API request about the centroid agrees with the centroidal moments
        let api = estimated(&k, &mut b, &MassPropertyRequest::api(1.0, r.centroid)).unwrap();
        assert!((api.inertia - r.inertia).length() <= 1e-8, "{api:?}");
        assert!((api.products - r.products).length() <= 1e-8, "{api:?}");
    }

    /// A sphere of radius 2: volume 4/3 pi r^3, area 4 pi r^2, inertia 2/5 m r^2.
    #[test]
    fn centroidal_mass_properties_of_a_sphere() {
        let mut k = Kernel::default();
        let c = Point3::new(1.0, 2.0, -3.0);
        let mut b = crate::primitive::api_primitives::create_sphere(&mut k, c, 2.0).unwrap();
        let r = estimated(&k, &mut b, &MassPropertyRequest::centroidal()).unwrap();
        let v = 4.0 / 3.0 * PI * 8.0;
        assert!(near(r.volume, v, 1e-6), "{r:?}");
        assert!(near(r.area, 16.0 * PI, 1e-6), "{r:?}");
        assert!((r.centroid - c).length() <= 1e-6, "{r:?}");
        let i = 0.4 * v * 4.0;
        for m in [r.inertia.x, r.inertia.y, r.inertia.z] {
            assert!(near(m, i, 1e-6), "{r:?}");
        }
    }

    /// The estimated entry types each integration failure by its cause, and only step
    /// control as not converging.
    #[test]
    fn integration_failures_are_typed_by_cause() {
        use super::super::{OP_INTEGRAND, OP_STEP_CONTROL};
        const OP_SKIPPED_SPAN: &str = "mass::integrator::properties::skipped_span";
        assert!(matches!(
            typed_failure(SolidError::mass(OP_STEP_CONTROL, MassFailure::StepControl)),
            SolidError::NotConverged { .. }
        ));
        assert!(matches!(
            typed_failure(SolidError::mass(OP_INTEGRAND, MassFailure::Integrand)),
            SolidError::Degenerate { .. }
        ));
        assert!(matches!(
            typed_failure(SolidError::mass(OP_SKIPPED_SPAN, MassFailure::SkippedSpan)),
            SolidError::Unsupported { .. }
        ));
        // any other status stays as it came
        let other = SolidError::sm_err(OP);
        assert_eq!(typed_failure(other.clone()), other);
    }

    /// A box whose region is made void has no material: its area is its faces' (22) and
    /// its centroid the area's (the middle, by symmetry); the API request refuses it.
    #[test]
    fn a_body_with_no_material_measures_its_area_and_its_centroid() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let regions = crate::topology::brep::p1::regions(&b, None).unwrap();
        for r in regions {
            b.region_mut(r).unwrap().set_is_void(1);
        }
        assert!(!has_material(&b).unwrap());
        let r = estimated(&k, &mut b, &MassPropertyRequest::centroidal()).unwrap();
        assert!(near(r.area, 22.0, 1e-9), "{r:?}");
        assert_eq!((r.volume, r.mass), (0.0, 0.0));
        assert!(
            (r.centroid - Point3::new(0.5, 1.0, 1.5)).length() <= 1e-9,
            "{r:?}"
        );
        assert_eq!((r.inertia, r.products), (Vec3::ZERO, Vec3::ZERO));
        // every face is a sheet face now
        for f in faces(&b).unwrap() {
            assert!(sheet_face(&b, f).unwrap());
        }
        let refuse = MassPropertyRequest {
            area_centroid_without_material: false,
            ..MassPropertyRequest::centroidal()
        };
        assert!(estimated(&k, &mut b, &refuse).is_err());
        assert!(estimated(&k, &mut b, &MassPropertyRequest::api(1.0, Point3::ZERO)).is_err());
    }

    /// A torus's area 4 pi^2 R r about each face's middle (the API's) and about one point:
    /// the same area to the estimate's rounding, the API's bit for bit.
    #[test]
    fn brep_area_about_a_point_or_each_face() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_torus(
            &mut k,
            Point3::new(3.0, 0.0, -1.0),
            4.0,
            1.0,
        )
        .unwrap();
        let exact = 4.0 * PI * PI * 4.0;
        let api = brep_area(&k, &mut b, 1e-8).unwrap();
        let mid = brep_area_about(&k, &mut b, 1e-8, AreaAbout::FaceMiddle).unwrap();
        assert_eq!(api.to_bits(), mid.to_bits());
        // `SmApiBrepComputeArea` as upstream sums it, `SmApiFaceComputeArea` face by face:
        // the one implementation gives its numbers bit for bit
        let mut upstream = 0.0;
        for f in faces(&b).unwrap() {
            upstream += face_area(&k, &mut b, f, 1e-8).unwrap();
        }
        assert_eq!(api.to_bits(), upstream.to_bits());
        let at = brep_area_about(&k, &mut b, 1e-8, AreaAbout::Point(Point3::ZERO)).unwrap();
        assert!(
            near(api, exact, 1e-7) && near(at, exact, 1e-7),
            "{api} {at} {exact}"
        );
        let bad = AreaAbout::Point(Point3::new(f64::NAN, 0.0, 0.0));
        assert!(brep_area_about(&k, &mut b, 1e-8, bad).is_err());
    }

    /// The estimated entries own their accuracy: not finite or not positive refused, the rest
    /// clamped to [1e-8, 1e-1] and reported as clamped.
    #[test]
    fn an_estimate_refuses_or_clamps_its_accuracy() {
        for bad in [0.0, -1e-6, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(estimate_accuracy(bad).is_err(), "{bad}");
        }
        assert_eq!(estimate_accuracy(1e-15).unwrap(), 1e-8);
        assert_eq!(estimate_accuracy(0.5).unwrap(), 1e-1);
        assert_eq!(estimate_accuracy(1e-5).unwrap(), 1e-5);
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let store = no_attributes();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let request = MassPropertyRequest::centroidal();
        for bad in [0.0, -1.0, f64::NAN] {
            assert!(brep_mass_properties_estimated(&k, &mut b, bad, &request, &attrs).is_err());
            assert!(brep_area_about(&k, &mut b, bad, AreaAbout::FaceMiddle).is_err());
        }
        let r = brep_mass_properties_estimated(&k, &mut b, 1e-12, &request, &attrs).unwrap();
        assert_eq!(r.requested_accuracy, 1e-8);
        let r = brep_mass_properties_estimated(&k, &mut b, 2.0, &request, &attrs).unwrap();
        assert_eq!(r.requested_accuracy, 1e-1);
    }

    /// A solid's faces are not sheet faces, so asking for the sheets' area adds none.
    #[test]
    fn a_solid_has_no_sheet_faces() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        for f in faces(&b).unwrap() {
            assert!(!sheet_face(&b, f).unwrap());
        }
        let with = estimated(&k, &mut b, &MassPropertyRequest::centroidal()).unwrap();
        let without = MassPropertyRequest {
            sheet_faces_area: false,
            ..MassPropertyRequest::centroidal()
        };
        let without = estimated(&k, &mut b, &without).unwrap();
        assert_eq!(with, without);
    }

    /// A sheet inside a box, merged into it, lies in the box's material region on both
    /// sides (a fin): it is neither a boundary face nor void on both sides, and the area
    /// that counts every face once counts it (6 x 1 x 2 + 2 x 1 x 3 + 2 x 2 x 3 = 22, and
    /// the fin's 0.5 x 0.5).
    #[test]
    fn a_fin_inside_the_material_is_counted_once() {
        use crate::primitive::api_primitives::{create_box, create_plane};
        let mut k = Kernel::default();
        let a = create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0).unwrap();
        let fin = create_plane(&mut k, Point3::new(0.25, 0.5, 1.5), 0.5, 0.5).unwrap();
        let mut b = crate::boolean::api_brep::boolean_merge(&mut k, a, fin).unwrap();
        let fins: Vec<FaceId> = faces(&b)
            .unwrap()
            .into_iter()
            .filter(|&f| {
                let (x, y) = crate::topology::face::p2::faceuses(&b, f).unwrap();
                let region = |u: Option<FaceuseId>| {
                    let sh = b.faceuse(u.unwrap()).unwrap().shell.unwrap();
                    b.shell(sh).unwrap().region.unwrap()
                };
                region(x) == region(y)
            })
            .collect();
        assert_eq!(fins.len(), 1, "one face with one region on both sides");
        assert!(sheet_face(&b, fins[0]).unwrap());
        let r = estimated(&k, &mut b, &MassPropertyRequest::centroidal()).unwrap();
        assert!(near(r.area, 22.25, 1e-9), "{r:?}");
        assert!(near(r.volume, 6.0, 1e-9), "{r:?}");
    }

    /// WR-535 (the fork's tangency-labs/smlib@d2d9586): the merge of two overlapping 10
    /// mm cubes has three solid regions; its area counts only the faces between solid
    /// and void (800, not 1200 with the two inner faces counted from both sides), and
    /// its volume is the union's.
    #[test]
    fn merged_cubes_area_counts_solid_void_faces_only() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let a = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let b = create_box(&mut k, Point3::new(5.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let mut merged = crate::boolean::api_brep::boolean_merge(&mut k, a, b).unwrap();
        let store = AttributeStore::default();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let p = brep_properties(
            &k,
            &mut merged,
            1e-6,
            Point3::ZERO,
            MassPropertyBehavior::default(),
            &attrs,
        )
        .unwrap();
        assert!((p.area - 800.0).abs() <= 1e-6, "area {}", p.area);
        assert!((p.volume - 1500.0).abs() <= 1e-6, "volume {}", p.volume);
    }

    /// A region the kernel is unsure of is refused by name, never read as void (which
    /// would give a box volume 0) or as material.
    #[test]
    fn an_unsure_region_is_refused_by_name() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let infinite = b.infinite_region();
        let inner: Vec<RegionId> = crate::topology::brep::p1::regions(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&r| Some(r) != infinite)
            .collect();
        assert_eq!(inner.len(), 1);
        b.region_mut(inner[0]).unwrap().set_is_void(2);
        assert_eq!(
            estimated(&k, &mut b, &MassPropertyRequest::centroidal()),
            Err(SolidError::UnsureRegion {
                operation: OP_REGION,
                region: inner[0],
            })
        );
        assert!(region_material(&b, inner[0]).is_err());
        // upstream's reading, kept for the API's request: UNSURE is void
        assert!(!upstream_region_is_material(&b, inner[0]).unwrap());
    }

    /// Upstream's boundary adds a partition's area from each side, so an area counting every
    /// face once would count it twice; with WR-535 the partitions are no part of the area (800).
    #[test]
    fn a_partition_is_no_part_of_the_area() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let a = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let b = create_box(&mut k, Point3::new(5.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let mut merged = crate::boolean::api_brep::boolean_merge(&mut k, a, b).unwrap();
        let partitions = faces(&merged)
            .unwrap()
            .into_iter()
            .filter(|&f| partition_face(&merged, f).unwrap())
            .count();
        assert_eq!(partitions, 2);
        let r = estimated(&k, &mut merged, &MassPropertyRequest::centroidal()).unwrap();
        assert!(near(r.area, 800.0, 1e-9), "{r:?}");
        assert!(near(r.volume, 1500.0, 1e-9), "{r:?}");
    }

    /// What a measure could change on a B-rep through a shared reference or by making a
    /// trim: each edge use's UV trim and gap cache, each edge's and face's tolerance, each
    /// face surface's trim cache slot.
    fn trims_and_caches(b: &Brep) -> String {
        use crate::topology::edgeuse::p1 as eu1;
        let mut out = Vec::new();
        for (u, r) in b.edgeuses().iter() {
            let gap = eu1::is_max_edge_face_gap_init(b, u).unwrap();
            out.push(format!("{u:?} {} {gap}", r.uv_trim_curve.is_some()));
        }
        for e in edges(b).unwrap() {
            out.push(format!("{e:?} {:?}", edge::tolerance(b, e).unwrap()));
        }
        for f in faces(b).unwrap() {
            let s = crate::topology::face::p2::surface(b, f).unwrap().unwrap();
            let face = b.face(f).unwrap();
            out.push(format!(
                "{f:?} {:?} {} {}",
                face.tolerance,
                s.has_trim_cache(),
                s.trim_cache_in_use()
            ));
        }
        out.join("\n")
    }

    /// Primitives with plane, cylinder, cone, sphere and torus faces.
    fn curved_bodies(k: &mut Kernel) -> Vec<Brep> {
        use crate::primitive::api_primitives as p;
        vec![
            p::create_box(k, Point3::new(1.0, -2.0, 3.0), 1.0, 2.0, 3.0).unwrap(),
            p::create_cylinder(k, Point3::new(0.5, 0.0, -1.0), 2.0, 3.0).unwrap(),
            p::create_cone(k, Point3::ZERO, 2.0, 1.0, 3.0).unwrap(),
            p::create_sphere(k, Point3::new(1.0, 2.0, -3.0), 2.0).unwrap(),
            p::create_torus(k, Point3::new(3.0, 0.0, -1.0), 4.0, 1.0).unwrap(),
        ]
    }

    /// The 5-point rule's one piece is exact to degree 7, and its 2-point rule to degree 3: on
    /// `x^3` over `[0, 2]` it takes one piece at any accuracy, on `x^7` one at a loose one, and
    /// it halves where the 2-point rule is off by more than the accuracy.
    #[test]
    fn the_five_point_rule_is_exact_to_degree_seven() {
        let k = Kernel::default();
        let take = |power: i32, accuracy: f64| {
            let (mut y, mut reads) = ([0.0], 0);
            let f = |x: f64, d: &mut [f64]| {
                reads += 1;
                d[0] = det::powf(x, f64::from(power));
                Ok(())
            };
            kronrod_integrate_with(KRONROD5, &k, (0.0, 2.0), accuracy, &[1.0], &mut y, f).unwrap();
            (y[0], reads)
        };
        for (power, accuracy) in [(0, 1e-12), (3, 1e-12), (7, 1.0)] {
            let (value, reads) = take(power, accuracy);
            let want = f64::from(2 << power) / f64::from(power + 1);
            assert!((value - want).abs() <= 1e-13 * want, "{power}: {value}");
            assert_eq!(reads, 5, "{power}");
        }
        assert!(take(7, 1e-6).1 > 5);
        // half a period of the cosine, as over a quarter turn of a round
        let (mut y, mut reads) = ([0.0], 0);
        let f = |x: f64, d: &mut [f64]| {
            reads += 1;
            d[0] = det::cos(x);
            Ok(())
        };
        let turn = (-0.5 * PI, 0.5 * PI);
        kronrod_integrate_with(KRONROD5, &k, turn, ROUGH_ESTIMATE, &[0.0], &mut y, f).unwrap();
        assert_eq!(reads, 5);
        assert!((y[0] - 2.0).abs() < 2e-4, "{}", y[0]);
    }

    /// At most four pieces, ends kept, and no break moved or made.
    #[test]
    fn a_rough_volume_starts_a_trim_with_few_pieces() {
        for n in 0..60_usize {
            let breaks: Vec<f64> = (0..n).map(|i| (i * i) as f64).collect();
            let few = fewer_breaks(&breaks);
            assert_eq!((few.first(), few.last()), (breaks.first(), breaks.last()));
            assert!(few.windows(2).all(|p| p[0] < p[1]) && few.iter().all(|t| breaks.contains(t)));
            assert!(few.len() <= ROUGH_PIECES + 1, "{n} breaks: {few:?}");
            if n <= ROUGH_PIECES + 1 {
                assert_eq!(few, breaks);
            }
        }
    }

    /// A flat face whose one trim, of degree 1, goes round the whole outline: an L of six corners
    /// and a comb of twenty. By [`rough_volume`]'s rule too, the area is the outline's (the
    /// shoelace formula's), and so is the volume below the plane `z = 1`: a piece across a
    /// corner would be read by a rule exact only between two knots (28 for the L's 51).
    #[test]
    fn a_rough_volume_keeps_every_corner_of_a_flat_faces_trim() {
        use crate::nurbs::b_spline_curve::p1::{
            BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
        };
        use crate::surface::plane::p1::Plane;
        let k = Kernel::default();
        let mut plane = Plane::from_normal(Point3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 1.0));
        plane.set_out_of_bounds_enabled(true);
        let surface = Surface::from(plane);
        let l = [
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 3.0),
            (3.0, 3.0),
            (3.0, 10.0),
            (0.0, 10.0),
        ];
        let mut comb = vec![(0.0, 0.0), (9.0, 0.0)];
        for tooth in (0..5).rev() {
            let x = 2.0 * f64::from(tooth);
            comb.extend([(x + 1.0, 8.0), (x, 8.0)]);
            if tooth > 0 {
                comb.extend([(x, 1.0), (x - 1.0, 1.0)]);
            }
        }
        for (outline, area) in [(l.to_vec(), 51.0), (comb, 44.0)] {
            let mut points: Vec<Point3> = outline
                .iter()
                .map(|&(x, y)| Point3::new(x, y, 0.0))
                .collect();
            points.push(points[0]);
            let shoelace: f64 = points
                .windows(2)
                .map(|p| 0.5 * (p[0].x * p[1].y - p[1].x * p[0].y))
                .sum();
            assert!((shoelace - area).abs() < 1e-12, "{shoelace}");
            let knots: Vec<f64> = (0..points.len()).map(|i| i as f64).collect();
            let mut multiplicities = vec![1; points.len()];
            multiplicities[0] = 2;
            multiplicities[points.len() - 1] = 2;
            let trim = Curve::from(
                BSplineCurve::create_canonical(&CanonicalData {
                    dim: 2,
                    degree: 1,
                    control_points: &points,
                    form: BSplineCurveForm::default(),
                    knot_multiplicities: &multiplicities,
                    knots: &knots,
                    knot_type: KnotType::default(),
                    weights: None,
                    trim: None,
                })
                .unwrap(),
            );
            for rough in [false, true] {
                let m = boundary_properties_by(
                    &k,
                    &surface,
                    std::slice::from_ref(&trim),
                    &Extent2d::from_bounds(0.0, 0.0, 10.0, 10.0),
                    &Extent3d::from_points(
                        Point3::new(0.0, 0.0, 1.0),
                        Point3::new(10.0, 10.0, 1.0),
                    ),
                    OrientType::Same,
                    ROUGH_ACCURACY,
                    Point3::ZERO,
                    100.0,
                    0.0,
                    PPF_AREA | crate::topology::face::p2::PPF_VOLUME,
                    rough,
                )
                .unwrap();
                assert!((m.area.abs() - area).abs() < 1e-9, "{rough}: {}", m.area);
                assert!(
                    (m.volume.abs() - area).abs() < 1e-9,
                    "{rough}: {}",
                    m.volume
                );
            }
        }
    }

    /// [`rough_volume`] of the primitives, whose faces meet their edges exactly, is their volume
    /// (box 6, cylinder 12π, cone 7π, ball 32π/3, torus 8π²), more than a hundredth of their box;
    /// every other measure still closes the faces ([`MassPropertyBehavior`]). On a body without
    /// UV trims the test makes the trims a measure makes, and then answers the same read only.
    #[test]
    fn a_rough_volume_is_near_the_volume_and_makes_a_measures_trims() {
        use std::f64::consts::PI;
        assert!(MassPropertyBehavior::default().close_gaps);
        let mut k = Kernel::default();
        let volumes = [6.0, 12.0 * PI, 7.0 * PI, 32.0 * PI / 3.0, 8.0 * PI * PI];
        let bodies = curved_bodies(&mut k);
        assert_eq!(bodies.len(), volumes.len());
        let twins = curved_bodies(&mut k);
        for ((mut b, mut measured), want) in bodies.into_iter().zip(twins).zip(volumes) {
            brep_mass_properties_estimated(
                &k,
                &mut measured,
                1e-8,
                &MassPropertyRequest::centroidal(),
                &PropertyAttributes {
                    store: &no_attributes(),
                    key_of: &|_| ObjectKey(0),
                },
            )
            .unwrap();
            assert!(brep_clearly_encloses_volume(&k, &mut b).unwrap());
            assert_eq!(trims_and_caches(&b), trims_and_caches(&measured));
            assert!(brep_clearly_encloses_volume_prepared(&k, &b).unwrap());
            let bbox =
                qbrep::calculate_bounding_box(&k, &mut b, BoundingBoxOptions::default()).unwrap();
            let rough =
                rough_volume(&k, &mut QueryTopology::Mutable((&mut b).into()), &bbox).unwrap();
            assert!((rough - want).abs() < 1e-3 * want, "{rough} for {want}");
        }
    }

    /// A plate with four holes, all of it turned to splines (ten curved faces, curved edges),
    /// a sphere and a torus: what a measure works out beside each other (the box's edges and
    /// faces, a body's faces, a face's pieces within its body's faces or alone:
    /// `crate::beside`) is what it works out one
    /// after another with a cancel token that counts its polls, which works nothing out
    /// beside each other. The box and every mass property are the same bit for bit, and so is
    /// every work count.
    #[test]
    fn measures_worked_out_side_by_side_are_the_serial_ones_bit_for_bit() {
        use crate::primitive::api_primitives as p;
        let bodies = |k: &mut Kernel| {
            let mut plate = p::create_box(k, Point3::new(-1.0, 2.0, 0.5), 60.0, 40.0, 8.0).unwrap();
            for (i, x) in [10.0, 22.0, 34.0, 46.0].into_iter().enumerate() {
                let r = 2.0 + 0.5 * i as f64;
                let hole = p::create_cylinder(k, Point3::new(x, 20.0, -1.0), r, 12.0).unwrap();
                plate = crate::boolean::api_brep::boolean_difference(k, plate, hole).unwrap();
            }
            crate::topology::brep::p5::turn_to_nurbs_plain(k, &mut plate).unwrap();
            vec![
                plate,
                p::create_sphere(k, Point3::new(1.0, 2.0, -3.0), 2.0).unwrap(),
                p::create_torus(k, Point3::new(3.0, 0.0, -1.0), 4.0, 1.0).unwrap(),
            ]
        };
        let measure = |serial: bool| {
            let mut k = Kernel::default();
            let made = bodies(&mut k);
            k.work_counters.reset();
            if serial {
                k.cancel = Some(crate::kernel::CancelToken::after_polls(u64::MAX));
            }
            let mut out = Vec::new();
            for mut b in made {
                let bbox = crate::query::brep::calculate_tight_bounding_box(&k, &mut b).unwrap();
                let corners = [bbox.min(), bbox.max()].map(|c| [c.x, c.y, c.z].map(f64::to_bits));
                let m = estimated(&k, &mut b, &MassPropertyRequest::centroidal()).unwrap();
                out.push(format!("{corners:?} {m:?}"));
            }
            (out, format!("{:?}", k.work_counters))
        };
        let plate_faces = {
            let mut k = Kernel::default();
            faces(&bodies(&mut k)[0]).unwrap().len()
        };
        assert!(plate_faces >= 8, "{plate_faces} faces");
        assert_eq!(measure(false), measure(true));
    }

    /// A cube whose top front edge is moved off its faces' trims (#16735): a quadratic
    /// bowed 1e-5 out at its middle control point, run along the trims at a changing rate,
    /// so both of its uses' strips keep their grid's 64 pieces and have width all along.
    /// Measured with the pool (the faces beside each other, each strip's pieces beside each
    /// other within its face) and with a cancel token that counts its polls (which declines
    /// all sharing), the mass properties and every work count are equal bit for bit.
    #[test]
    fn strips_worked_out_side_by_side_are_the_serial_ones_bit_for_bit() {
        use crate::nurbs::b_spline_curve::p1::{
            BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
        };
        let measure = |serial: bool| {
            let mut k = Kernel::default();
            let mut b = crate::primitive::api_primitives::create_box(
                &mut k,
                Point3::ZERO,
                20.0,
                20.0,
                20.0,
            )
            .unwrap();
            // measured once first, which makes the edge uses' trims on the straight edges
            estimated(&k, &mut b, &MassPropertyRequest::centroidal()).unwrap();
            let e = edges(&b)
                .unwrap()
                .into_iter()
                .find(|&e| {
                    crate::query::api_queries::edge_closest_point(
                        &k,
                        &b,
                        e,
                        Point3::new(10.0, 0.0, 20.0),
                    )
                    .unwrap()
                    .closest
                    .distance
                        < 1e-9
                })
                .unwrap();
            let interval = b.edge(e).unwrap().interval;
            let line = b.edge(e).unwrap().curve.clone().unwrap();
            let a0 = line.evaluate_point(&k, interval.min()).unwrap();
            let a1 = line.evaluate_point(&k, interval.max()).unwrap();
            let out = Vec3::new(0.0, -1.0, 1.0) * (2e-5 / 2f64.sqrt());
            let curve = BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &[a0, a0 + (a1 - a0) * 0.3 + out, a1],
                form: BSplineCurveForm::default(),
                knot_multiplicities: &[3, 3],
                knots: &[0.0, 1.0],
                knot_type: KnotType::default(),
                weights: None,
                trim: None,
            })
            .unwrap();
            let edge = b.edge_mut(e).unwrap();
            edge.curve = Some(curve.into());
            edge.interval = Extent1d::from_min_max(0.0, 1.0);
            edge.tolerance = 2e-5;
            k.work_counters.reset();
            if serial {
                k.cancel = Some(crate::kernel::CancelToken::after_polls(u64::MAX));
            }
            let m = estimated(&k, &mut b, &MassPropertyRequest::centroidal()).unwrap();
            // and each face's closure on its own, whose low bits the whole's sums would hide
            let closures: Vec<String> = faces(&b)
                .unwrap()
                .into_iter()
                .map(|f| {
                    let mut q = QueryTopology::Prepared(&b);
                    let closes = Closes {
                        volume: true,
                        area: true,
                    };
                    let origin = Point3::new(1.0, 2.0, 3.0);
                    let (c, _) = gap_closure(&k, &mut q, f, origin, 1e-9, 400.0, closes).unwrap();
                    format!("{:?} {:?}", c.volume.to_bits(), c.moments)
                })
                .collect();
            (
                format!("{m:?}"),
                closures,
                k.work_counters.mass_closure_evaluations(),
                format!("{:?}", k.work_counters),
            )
        };
        let (pooled, serial) = (measure(false), measure(true));
        // (both of the bowed edge's uses keep their 64 pieces, so at least 4 x 64 x 7 with
        // the closures measured again face by face)
        assert!(pooled.2 >= 4 * 64 * 7, "{} closure evaluations", pooled.2);
        assert_eq!(pooled, serial);
    }

    /// On a body whose UV trims exist, each `_prepared` form gives the `&mut` form's
    /// answer bit for bit (one implementation) and changes nothing on the body.
    #[test]
    fn prepared_measures_match_the_mutable_ones_bit_for_bit() {
        let mut k = Kernel::default();
        let store = no_attributes();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let requests = [
            MassPropertyRequest::centroidal(),
            MassPropertyRequest::api(2.0, Point3::new(0.5, -1.0, 2.0)),
        ];
        let abouts = [AreaAbout::FaceMiddle, AreaAbout::Point(Point3::ZERO)];
        for mut b in curved_bodies(&mut k) {
            // the trims (and what else a measure makes) made once, as on any measured body
            estimated(&k, &mut b, &requests[0]).unwrap();
            crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut b).unwrap();
            assert_eq!(missing_uv_trim(&b, None).unwrap(), None);
            let before = trims_and_caches(&b);
            for request in &requests {
                let read =
                    brep_mass_properties_estimated_prepared(&k, &b, 1e-8, request, &attrs).unwrap();
                let mut copy = b.clone_standing_for_self().unwrap();
                let made =
                    brep_mass_properties_estimated(&k, &mut copy, 1e-8, request, &attrs).unwrap();
                assert_eq!(format!("{read:?}"), format!("{made:?}"));
            }
            for about in abouts {
                let read = brep_area_about_prepared(&k, &b, 1e-8, about).unwrap();
                let mut copy = b.clone_standing_for_self().unwrap();
                let made = brep_area_about(&k, &mut copy, 1e-8, about).unwrap();
                assert_eq!(read.to_bits(), made.to_bits());
            }
            for f in faces(&b).unwrap() {
                let mut copy = b.clone_standing_for_self().unwrap();
                let read = face_area_prepared(&k, &b, f, 1e-8).unwrap();
                let made = face_area(&k, &mut copy, f, 1e-8).unwrap();
                assert_eq!(read.to_bits(), made.to_bits());
                let read = face_centroid_prepared(&k, &b, f, 1e-8).unwrap();
                let made = face_centroid(&k, &mut copy, f, 1e-8).unwrap();
                assert_eq!(format!("{read:?}"), format!("{made:?}"));
            }
            let all = faces(&b).unwrap();
            let one_by_one: Vec<_> = all
                .iter()
                .map(|&f| face_centroid_prepared(&k, &b, f, 1e-8).unwrap())
                .collect();
            let together: Vec<_> = face_centroids_prepared(&k, &b, &all, 1e-8)
                .into_iter()
                .map(|r| r.unwrap())
                .collect();
            assert_eq!(format!("{together:?}"), format!("{one_by_one:?}"));
            assert_eq!(trims_and_caches(&b), before, "the body is unchanged");
        }
    }

    /// On a body with an edge whose uses have no UV trim, each `_prepared` form makes
    /// nothing and asks for preparation; [`missing_uv_trim`] names a use of that edge.
    #[test]
    fn prepared_measures_ask_for_a_missing_trim() {
        let mut k = Kernel::default();
        let store = no_attributes();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        for mut b in curved_bodies(&mut k) {
            crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut b).unwrap();
            let e = *edges(&b).unwrap().first().unwrap();
            let uses = edge::edgeuses(&b, e, None, None).unwrap();
            for &u in &uses {
                b.edgeuse_mut(u).unwrap().uv_trim_curve = None;
            }
            let missing = missing_uv_trim(&b, None).unwrap();
            assert!(missing.is_some_and(|u| uses.contains(&u)), "{missing:?}");
            let before = trims_and_caches(&b);
            let request = MassPropertyRequest::centroidal();
            let asks = |r: Result<()>| matches!(r, Err(SolidError::PreparationRequired { .. }));
            assert!(asks(
                brep_mass_properties_estimated_prepared(&k, &b, 1e-8, &request, &attrs).map(|_| ())
            ));
            assert!(asks(
                brep_area_about_prepared(&k, &b, 1e-8, AreaAbout::FaceMiddle).map(|_| ())
            ));
            for f in faces(&b).unwrap() {
                if missing_uv_trim(&b, Some(f)).unwrap().is_none() {
                    continue;
                }
                assert!(asks(face_area_prepared(&k, &b, f, 1e-8).map(|_| ())));
                assert!(asks(face_centroid_prepared(&k, &b, f, 1e-8).map(|_| ())));
            }
            // asked together, exactly the faces that miss a trim ask for it
            let all = faces(&b).unwrap();
            let together = face_centroids_prepared(&k, &b, &all, 1e-8);
            assert_eq!(together.len(), all.len());
            for (&f, found) in all.iter().zip(together) {
                let misses = missing_uv_trim(&b, Some(f)).unwrap().is_some();
                assert_eq!(asks(found.map(|_| ())), misses);
            }
            assert_eq!(trims_and_caches(&b), before, "nothing is made");
            // the `&mut` form still makes the trim and measures
            estimated(&k, &mut b, &request).unwrap();
            assert_eq!(missing_uv_trim(&b, None).unwrap(), None);
        }
    }
}
