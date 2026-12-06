//! Record-facing viewport queries for the Form editor.

/// Raw topology and stored trims for native face selection.
pub mod native_face;

use solidcore::eval::forms_view_queries as kernel;
use solidcore_convert::{record_vec3, vec3};
use solidcore_record::Vec3;

pub use kernel::{Projection, MAX_CURVES};

pub use kernel::{pixel_component, pixel_distance, pixel_segment_distance};

/// A section-bounded forward picking ray with depths reported from the camera.
pub struct SectionRay(kernel::SectionRay);
impl SectionRay {
    /// Use the same retained depth interval as the renderer.
    pub fn new(origin: Vec3, direction: Vec3, span: [f64; 2]) -> Option<Self> {
        kernel::SectionRay::new(vec3(origin), vec3(direction), span).map(Self)
    }
    /// Start a mesh-intersection query here.
    pub fn origin(&self) -> Vec3 {
        record_vec3(self.0.origin)
    }
    /// Report a surviving local hit in the original ray's coordinates.
    pub fn depth(&self, local: f64) -> Option<f64> {
        self.0.depth(local)
    }
}

/// The surviving endpoints of a display segment using the renderer's shared ray interval.
pub fn section_segment(
    segment: [Vec3; 2],
    span: impl FnOnce(Vec3, Vec3) -> Option<[f64; 2]>,
) -> Option<[Vec3; 2]> {
    kernel::section_segment(segment.map(vec3), |o, d| {
        span(record_vec3(o), record_vec3(d))
    })
    .map(|s| s.map(record_vec3))
}

/// Whether the entire rational control hull is on a plane's discarded side.
pub fn section_excludes_hull(
    origin: Vec3,
    normal: Vec3,
    slack: f64,
    controls: impl ExactSizeIterator<Item = [f64; 4]>,
) -> bool {
    kernel::section_excludes_hull(vec3(origin), vec3(normal), slack, controls)
}

/// Whether every point of the enclosed rational control hull is on the discarded side.
pub fn section_excludes_enclosed_hull(
    origin: Vec3,
    normal: Vec3,
    slack: f64,
    controls: impl ExactSizeIterator<Item = [[f64; 2]; 4]>,
) -> bool {
    kernel::section_excludes_enclosed_hull(vec3(origin), vec3(normal), slack, controls)
}

/// Wound polygon left by sectioning one display triangle. Each plane is an
/// origin and a normal pointing towards the side to remove.
pub fn section_triangle(
    triangle: [Vec3; 3],
    planes: impl IntoIterator<Item = (Vec3, Vec3)>,
    plane_limit: usize,
) -> Vec<Vec3> {
    kernel::section_triangle(
        triangle.map(vec3),
        planes.into_iter().map(|(o, n)| (vec3(o), vec3(n))),
        plane_limit,
    )
    .into_iter()
    .map(record_vec3)
    .collect()
}

/// Native UV Bernstein restrictions retaining the source coefficient enclosures.
pub use kernel::native_face::TrimPiece;

/// Restrict the original UV trim over its stored edge interval for native selection.
pub fn pcurve_pieces(
    curve: &solidcore_record::brep::Curve2,
    range: [f64; 2],
    remaining: &mut usize,
) -> Result<Vec<TrimPiece>, native_face::QueryError> {
    use solidcore::eval::{form_guide_curves, ray_spline::clamp_trim_range};
    use solidcore_record::brep::Curve2;
    let (knots, count) = match curve {
        Curve2::Spline { knots, points } => (knots, points.len()),
        Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.len()),
    };
    if count > form_guide_curves::MAX_CONTROLS || knots.len() > form_guide_curves::MAX_CONTROLS {
        return Err("raw Form pcurve exceeds its borrowed-size budget".into());
    }
    let degree = knots
        .len()
        .checked_sub(count + 1)
        .ok_or("invalid raw Form pcurve degree")?;
    if degree == 0 || degree > form_guide_curves::MAX_DEGREE || count <= degree {
        return Err("invalid raw Form pcurve coefficient shape".into());
    }
    *remaining = remaining
        .checked_sub(4 * count + knots.len())
        .ok_or(native_face::QueryError::Budget)?;
    let domain = [
        *knots.get(degree).ok_or("missing pcurve start knot")?,
        *knots.get(count).ok_or("missing pcurve end knot")?,
    ];
    let range = clamp_trim_range(range, domain).ok_or("invalid raw Form pcurve domain")?;
    let controls: Vec<_> = match curve {
        Curve2::Spline { points, .. } => points.iter().map(|&[u, v]| [u, v, 0.0, 1.0]).collect(),
        Curve2::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .map(|&[u, v, w]| [u, v, 0.0, w])
            .collect(),
    };
    kernel::native_face::restrict_trim(knots, &controls, range, remaining)
}

/// Angle around an oriented manipulation ring.
pub fn ring_angle(delta: Vec3, x: Vec3, y: Vec3) -> f64 {
    kernel::ring_angle(vec3(delta), vec3(x), vec3(y))
}

/// Precomputed ray for watertight triangle picking on a display mesh.
pub struct RayFrame(kernel::RayFrame);
impl RayFrame {
    /// Prepare a ray with a finite nonzero dominant direction.
    pub fn new(origin: Vec3, direction: Vec3) -> Option<Self> {
        kernel::RayFrame::new(vec3(origin), vec3(direction)).map(Self)
    }
    /// The foremost hit in buffer order, ignoring absent triangles. The first wins a tie.
    pub fn nearest(
        &self,
        triangles: impl Iterator<Item = Option<[Vec3; 3]>>,
    ) -> Option<(f64, usize)> {
        triangles
            .enumerate()
            .filter_map(|(i, triangle)| Some((self.hit(triangle?)?, i)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Nearest positive parameter where the ray crosses this triangle.
    pub fn hit(&self, points: [Vec3; 3]) -> Option<f64> {
        self.0.hit(points.map(vec3))
    }
}

/// Curve bounds, in source order, for a projected pick query.
pub struct BoundsIndex(kernel::BoundsIndex);

impl BoundsIndex {
    /// Build a projected query index from the lower and upper bounds of each source.
    pub fn new(bounds: impl IntoIterator<Item = [Vec3; 2]>) -> Option<Self> {
        let bounds = bounds
            .into_iter()
            .take(MAX_CURVES + 1)
            .map(|[min, max]| kernel::Bounds {
                min: vec3(min),
                max: vec3(max),
            })
            .collect();
        kernel::BoundsIndex::new(bounds).map(Self)
    }

    /// Indices whose projected bounds lie within the pointer's pick radius.
    pub fn candidates(
        &self,
        projection: Projection,
        pixel: [f32; 2],
        radius: f32,
        limit: usize,
    ) -> Option<Vec<usize>> {
        self.0.candidates(projection, pixel, radius, limit)
    }
}

/// Projected hits in distance order, as (squared screen distance, fraction, source point).
pub fn curve_hits(
    projection: Projection,
    pixel: [f32; 2],
    radius: f32,
    evaluate: impl Fn(f64) -> Option<Vec3>,
) -> impl Iterator<Item = (f32, f64, Vec3)> {
    kernel::curve_hits(projection, pixel, radius, |fraction| {
        evaluate(fraction).map(vec3)
    })
    .into_iter()
    .map(|hit| (hit.distance2, hit.fraction, record_vec3(hit.point)))
}

/// Squared screen distance and the world witness for the projected segment's nearest point.
pub fn segment_hit(
    projection: Projection,
    pixel: [f32; 2],
    segment: [Vec3; 2],
) -> Option<(f32, Vec3)> {
    kernel::segment_hit(projection, pixel, segment.map(vec3))
        .map(|hit| (hit.distance2, record_vec3(hit.point)))
}

/// Depth and ray geometry for occlusion of an exact source point.
pub struct Visibility(kernel::Visibility);

impl Visibility {
    /// Test a hit against the point's own display surface.
    pub fn own_surface_visible(&self, hit: Option<f64>) -> bool {
        kernel::own_surface_visible(self.0.depth, self.0.tolerance, hit)
    }

    /// Exact-point ray and depth, used with independently displayed context bodies.
    pub fn context_ray(&self) -> (Vec3, Vec3, f64) {
        (
            record_vec3(self.0.origin),
            record_vec3(self.0.direction),
            self.0.context_depth,
        )
    }
}

/// Prepare visibility tests using the original ray and the origin of a nearby screen ray.
pub fn visibility(
    point: Vec3,
    origin: Vec3,
    direction: Vec3,
    nearby: Vec3,
    fit: f64,
    perspective: bool,
) -> Option<Visibility> {
    kernel::visibility(
        vec3(point),
        vec3(origin),
        vec3(direction),
        vec3(nearby),
        fit,
        perspective,
    )
    .map(Visibility)
}

/// Whether a context hit precedes the point by more than arithmetic roundoff.
pub fn occludes(origin: Vec3, depth: f64, hit: f64) -> bool {
    kernel::occludes(vec3(origin), depth, hit)
}

/// Squared eye distance used to sort overlapping projected Form points.
pub fn distance2(point: Vec3, eye: Vec3) -> f64 {
    kernel::distance2(vec3(point), vec3(eye))
}
