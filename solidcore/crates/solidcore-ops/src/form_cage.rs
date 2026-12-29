//! Generate subdivision control cages through the kernel's coordinate primitives.

use solidcore::form_cage as kernel;
use solidcore_convert::{record_vec3, vec3};
use solidcore_record::Vec3;

pub mod pull;

pub use kernel::bridge::MAX_SEGMENTS as MAX_BRIDGE_SEGMENTS;
pub use kernel::extrusion::{Selection as ExtrusionSelection, Wall as ExtrusionWall};
pub use kernel::projection::Projection;
pub use kernel::slide::{SlideAmount, SlideRail, TooFar};
pub use kernel::smooth::{SmoothLevel, Smoothing};
pub use kernel::{Primitive, MAX_FACES, MAX_POINTS};
pub use solidcore::geom::regularized_fit::solve as fit_displacements;
use solidcore::geom::spline_interpolation;
pub use solidcore::geom::spline_interpolation::closed_curve as interpolate_closed_curve;
pub use solidcore::geom::spline_interpolation::curve as interpolate_curve;

/// Coordinates and oriented quad faces of a generated control cage.
pub struct CageGeometry {
    /// Control coordinates in millimetres.
    pub points: Vec<Vec3>,
    /// Faces indexing the controls, in source order.
    pub faces: Vec<Vec<usize>>,
}

/// The translated cage and the identity of its generated controls and faces.
pub struct CageExtrusion {
    /// New controls and face cycles.
    pub cage: CageGeometry,
    /// Selected source controls mapped to their cap controls.
    pub cap: std::collections::BTreeMap<usize, usize>,
    /// Appended side faces in result order.
    pub walls: Vec<ExtrusionWall>,
}

/// Construct the stable-ID extrusion of selected quad faces or free edges.
pub fn extrude(
    points: &[Vec3],
    faces: &[Vec<usize>],
    selection: ExtrusionSelection<'_>,
    delta: Vec3,
    influence: bool,
) -> solidcore::Result<CageExtrusion> {
    let points = checked_controls(points)?;
    let result = kernel::extrusion::extrude(&points, faces, selection, vec3(delta), influence)?;
    Ok(CageExtrusion {
        cage: record_cage(result.cage),
        cap: result.cap,
        walls: result.walls,
    })
}

/// Translate one control without exceeding the editable coordinate budget.
pub fn displaced(point: Vec3, delta: Vec3) -> solidcore::Result<Vec3> {
    kernel::extrusion::displaced(vec3(point), vec3(delta)).map(record_vec3)
}

/// Project selected controls onto a specified or best-fit line or plane.
pub fn project(
    points: &[Vec3],
    projection: Projection,
    direction: Option<Vec3>,
    origin: Option<Vec3>,
) -> solidcore::Result<Vec<Vec3>> {
    let points = checked_controls(points)?;
    kernel::projection::project(&points, projection, direction.map(vec3), origin.map(vec3))
        .map(|points| points.into_iter().map(record_vec3).collect())
}

/// Smooth or Even out: step the moving points of each level toward the average of their
/// neighbours along its edges; on rims and creases they slide along the given edges. Returns the
/// points that moved, each with where it ends.
pub fn smooth_points(
    points: &[Vec3],
    levels: &[SmoothLevel<'_>],
    mode: Smoothing,
    strength: f64,
    iterations: usize,
) -> solidcore::Result<Vec<(usize, Vec3)>> {
    let points = checked_controls(points)?;
    let moved = kernel::smooth::smooth_points(&points, levels, mode, strength, iterations)?;
    Ok(moved
        .into_iter()
        .map(|(id, point)| (id, record_vec3(point)))
        .collect())
}

/// Slide Edge: move each point of `rails` toward the next point on its way, along the curve
/// through the point behind it where the rail names one. Returns each point with where it ends,
/// or [`TooFar`] with the shortest edge for a distance that is not shorter than every edge.
pub fn slide_points(
    points: &[Vec3],
    rails: &[SlideRail],
    amount: SlideAmount,
) -> solidcore::Result<Result<Vec<(usize, Vec3)>, TooFar>> {
    let points = checked_controls(points)?;
    let slid = kernel::slide::slide_points(&points, rails, amount)?;
    Ok(slid.map(|moved| {
        moved
            .into_iter()
            .map(|(id, point)| (id, record_vec3(point)))
            .collect()
    }))
}

/// Where interpolated points end ([`interpolate`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Interpolated {
    /// Each target's point and where it ends, in the order of the targets.
    pub points: Vec<(usize, Vec3)>,
    /// The largest distance left between a target and its point's place on the surface, in mm.
    pub deviation: f64,
}

/// Interpolate: move the points named in `targets` so that each one's place on the limit surface
/// comes to its target; the other points stay. `limits` gives the place of every point on the
/// limit surface for the cage at the points it is handed, or nothing where it cannot; it must be
/// linear in the points (`solidcore::form_cage::interpolate::interpolate`). The reply tells how
/// far the surface is still off: the solve ends at `tolerance`, when it comes no nearer, or at
/// its limit of questions.
///
/// # Errors
/// As the kernel's.
pub fn interpolate<F>(
    points: &[Vec3],
    targets: &[(usize, Vec3)],
    tolerance: f64,
    mut limits: F,
) -> solidcore::Result<Interpolated>
where
    F: FnMut(&[Vec3]) -> Option<Vec<Vec3>>,
{
    let points = checked_controls(points)?;
    let targets: Vec<_> = targets.iter().map(|&(id, to)| (id, vec3(to))).collect();
    let mut cage = Vec::with_capacity(points.len());
    let places = |at: &[solidcore::Vec3]| {
        cage.clear();
        cage.extend(at.iter().copied().map(record_vec3));
        limits(&cage).map(|places| places.into_iter().map(vec3).collect())
    };
    let solved = kernel::interpolate::interpolate(&points, &targets, tolerance, places)?;
    Ok(Interpolated {
        points: solved
            .points
            .into_iter()
            .map(|(id, point)| (id, record_vec3(point)))
            .collect(),
        deviation: solved.deviation,
    })
}

/// Bridge: the points of the rings between two openings that `strands` join with `segments`
/// rows of faces, ring by ring from the first opening, one point per strand. Each strand's
/// points lie on a curve that leaves and arrives the way the cage's `faces` reach its two ends,
/// by the share `blend` from 0 (straight strands) to 1.
pub fn bridge_rings(
    points: &[Vec3],
    faces: &[Vec<usize>],
    strands: &[[usize; 2]],
    segments: usize,
    blend: f64,
) -> solidcore::Result<Vec<Vec3>> {
    let points = checked_controls(points)?;
    let rings = kernel::bridge::bridge_rings(&points, faces, strands, segments, blend)?;
    Ok(rings.into_iter().map(record_vec3).collect())
}

fn checked_controls(points: &[Vec3]) -> solidcore::Result<Vec<solidcore::Vec3>> {
    if points.len() > MAX_POINTS {
        return Err(solidcore::SolidError::InvalidInput {
            operation: "form cage",
            reason: "editable cage budget exceeded",
        });
    }
    Ok(points.iter().copied().map(vec3).collect())
}

pub(crate) fn record_cage(cage: kernel::CageGeometry) -> CageGeometry {
    CageGeometry {
        points: cage.points.into_iter().map(record_vec3).collect(),
        faces: cage.faces,
    }
}

/// Check authored cage dimensions and sampling metadata before construction.
pub fn validate(
    dimensions: [f64; 3],
    segments: [usize; 3],
    radii: [f64; 2],
    path: &[Vec3],
) -> solidcore::Result<()> {
    let path = checked_path(path)?;
    kernel::validate(dimensions, segments, radii, &path)
}

/// Return the control coordinates and oriented faces in their stable source order.
pub fn build(
    kind: Primitive,
    dimensions: [f64; 3],
    segments: [usize; 3],
    radii: [f64; 2],
    path: &[Vec3],
) -> solidcore::Result<CageGeometry> {
    let path = checked_path(path)?;
    kernel::build(kind, dimensions, segments, radii, &path).map(record_cage)
}

/// Preserve the legacy radial cube-grid primitive through the canonical Box layout.
pub fn radial_box(size: f64, spans: usize) -> solidcore::Result<CageGeometry> {
    kernel::radial_box(size, spans).map(record_cage)
}

/// Where Thicken aims the limit point of each of the first `count` points of a subdivided
/// cage's limit points (`solidcore::form_cage::offset_aims`): along the normal, or the mitre of
/// two sides that the fully sharp edges `sharp` part.
pub fn offset_aims(
    points: &[Vec3],
    faces: &[Vec<usize>],
    sharp: &[[usize; 2]],
    count: usize,
    distance: f64,
) -> solidcore::Result<Vec<Vec3>> {
    if points.len() > solidcore::form_subdivision::MAX_STEP_POINTS {
        return Err(solidcore::SolidError::InvalidInput {
            operation: "form cage",
            reason: "control normal budget exceeded",
        });
    }
    let points = points.iter().copied().map(vec3).collect::<Vec<_>>();
    kernel::offset_aims(&points, faces, sharp, count, distance)
        .map(|result| result.into_iter().map(record_vec3).collect())
}

/// The aims of a sheet's controls kept within what its cage allows
/// (`solidcore::form_cage::bound_aims`).
pub fn bound_aims(
    points: &[Vec3],
    faces: &[Vec<usize>],
    sharp: &[[usize; 2]],
    aims: &[Vec3],
    distance: f64,
) -> solidcore::Result<Vec<Vec3>> {
    let points = checked_controls(points)?;
    let aims = aims.iter().copied().map(vec3).collect::<Vec<_>>();
    kernel::bound_aims(&points, faces, sharp, &aims, distance)
        .map(|result| result.into_iter().map(record_vec3).collect())
}

/// A sheet's controls moved so that its limit points move by `aims`
/// (`solidcore::form_cage::offset_limit`); `rows` is its limit-point map.
pub fn offset_limit(
    points: &[Vec3],
    rows: &[Vec<(usize, f64)>],
    aims: &[Vec3],
    distance: f64,
) -> solidcore::Result<Vec<Vec3>> {
    let points = checked_controls(points)?;
    let aims = aims.iter().copied().map(vec3).collect::<Vec<_>>();
    kernel::offset_limit(&points, rows, &aims, distance)
        .map(|result| result.into_iter().map(record_vec3).collect())
}

/// Whether a face's corners lie on one line, so that it has no area (to within a millionth of
/// its size). More corners than a cage may have points are refused.
pub fn on_one_line(corners: &[Vec3]) -> solidcore::Result<bool> {
    if corners.len() > MAX_POINTS {
        return Err(solidcore::SolidError::InvalidInput {
            operation: "form cage",
            reason: "face corner budget exceeded",
        });
    }
    let corners = corners.iter().copied().map(vec3).collect::<Vec<_>>();
    Ok(kernel::on_one_line(&corners))
}

fn checked_path(path: &[Vec3]) -> solidcore::Result<Vec<solidcore::Vec3>> {
    if path.len() > kernel::MAX_PATH_POINTS {
        return Err(solidcore::SolidError::InvalidInput {
            operation: "form cage",
            reason: "primitive metadata exceeds the path point limit",
        });
    }
    Ok(path.iter().copied().map(vec3).collect())
}

/// Fit a V-fast square sample grid and return clamped knots and U-fast cubic controls.
/// `tangents` are prescribed boundary end tangents at its corners, as the kernel's
/// `cubic_tensor_with_end_tangents` takes them.
pub fn fit_cubic_tensor(
    samples: &[Vec3],
    parameters: &[f64],
    tangents: &[[Option<Vec3>; 2]; 4],
) -> solidcore::Result<spline_interpolation::Interpolated<3>> {
    if !(4..=65).contains(&parameters.len()) || samples.len() != parameters.len() * parameters.len()
    {
        return Err(solidcore::SolidError::InvalidInput {
            operation: "form cage",
            reason: "a cubic tensor fit requires a complete bounded grid",
        });
    }
    let samples = samples.iter().copied().map(vec3).collect::<Vec<_>>();
    let tangents = tangents.map(|pair| pair.map(|t| t.map(vec3)));
    spline_interpolation::cubic_tensor_with_end_tangents(&samples, parameters, &tangents)
}

/// The end tangent, at the first parameter, of the cubic interpolant of a boundary's samples.
pub fn cubic_start_tangent(parameters: &[f64], points: &[Vec3]) -> solidcore::Result<Vec3> {
    let points = points.iter().copied().map(vec3).collect::<Vec<_>>();
    spline_interpolation::cubic_start_tangent(parameters, &points).map(record_vec3)
}

/// Construct exact homogeneous controls for a ruled trim strip.
pub fn ruled_strip(seam: &[[f64; 4]], delta: Vec3) -> solidcore::Result<Vec<[f64; 4]>> {
    kernel::ruled_strip(seam, vec3(delta))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_on_one_line_are_measured_up_to_the_cage_budget() {
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let row = [at(0.0, 0.0), at(10.0, 0.0), at(20.0, 0.0)];
        let triangle = [at(0.0, 0.0), at(10.0, 0.0), at(0.0, 10.0)];
        assert!(matches!(on_one_line(&row), Ok(true)));
        assert!(matches!(on_one_line(&triangle), Ok(false)));
        // One corner more than a cage may have points is refused before anything is measured.
        let many = vec![at(0.0, 0.0); MAX_POINTS + 1];
        assert!(matches!(
            on_one_line(&many),
            Err(solidcore::SolidError::InvalidInput {
                reason: "face corner budget exceeded",
                ..
            })
        ));
    }
}
