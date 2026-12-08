//! Overhang measurements from a body's trimmed CAD surfaces.

use solidcraft_kernel::{Body, FaceSurface, KernelError, Result, face_surface};
use solidcraft_kernel_api::TrimmedFace;
use solidcraft_math::{Vec3, Vec3Geom};

/// The contact band, in mm, used when excluding the build plate.
const PLATE_TOLERANCE_MM: f64 = 1e-4;
/// Roundoff at an exact angle limit, separate from the requested allowance.
const ANGLE_ROUNDOFF: f64 = 32.0 * f64::EPSILON;
const PANELS: usize = 16;
const MAX_REFINEMENTS: u8 = 12;
/// Stops area refinement on a face when the cutoff remains expensive to resolve.
const MAX_AREA_SAMPLES: usize = 100_000;

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub direction: Vec3,
    pub angle_deg: f64,
    pub angle_tolerance_deg: f64,
}

impl Settings {
    #[must_use]
    pub fn effective_angle_deg(self) -> f64 {
        (self.angle_deg + self.angle_tolerance_deg).min(90.0)
    }
}

#[derive(Debug, Default)]
pub struct BodyReport {
    pub faces: Vec<FaceReport>,
    /// Faces for which the kernel or numerical search could not provide a measurement or rule out an overhang.
    pub unchecked_faces: Vec<usize>,
}

#[derive(Debug)]
pub struct FaceReport {
    pub face: usize,
    pub area_mm2: f64,
    pub steepest_angle_deg: f64,
    pub steepest_point_mm: [f64; 3],
    pub lowest_point_mm: [f64; 3],
}

/// Estimate the area and extrema past the angle limit on every affected face. An analytic
/// plane parallel to the plate has one angle and height, and uses the full trimmed area.
/// Other faces use adaptive quadrature of the actual surface Jacobian inside its trim, with
/// extrema refined on the surface. Results on these faces are numerical estimates.
///
/// # Errors
/// A mesh body or an invalid build direction, angle, tolerance or plate level.
pub fn report_body(body: &Body, settings: Settings, plate_level: f64) -> Result<BodyReport> {
    body.require_brep("overhang measurement")?;
    let Some(direction) = settings.direction.normalized() else {
        return Err(KernelError::Invalid("overhang requires a finite nonzero build direction".into()));
    };
    if !(0.0..=90.0).contains(&settings.angle_deg) || !(0.0..=90.0).contains(&settings.angle_tolerance_deg) || !plate_level.is_finite() {
        return Err(KernelError::Invalid("overhang requires finite angles in 0…90 degrees and a finite plate level".into()));
    }
    let limit = settings.effective_angle_deg().to_radians();
    let mut report = BodyReport::default();
    if limit >= std::f64::consts::FRAC_PI_2 {
        return Ok(report);
    }
    let cut = Cut { direction, limit, plate_level };
    for face in 0..body.face_count() {
        match report_face(body, face, cut) {
            Ok(Some(row)) => report.faces.push(row),
            Ok(None) => {}
            Err(()) => report.unchecked_faces.push(face),
        }
    }
    Ok(report)
}

#[derive(Clone, Copy)]
struct Cut {
    direction: Vec3,
    limit: f64,
    plate_level: f64,
}

impl Cut {
    fn angle(self, normal: [f64; 3]) -> f64 {
        let n = Vec3::new(normal[0], normal[1], normal[2]);
        (-n.dot(self.direction)).atan2(n.cross(self.direction).len())
    }

    fn above_plate(self, height: f64) -> bool {
        height - self.plate_level > PLATE_TOLERANCE_MM
    }
}

fn report_face(body: &Body, face: usize, cut: Cut) -> std::result::Result<Option<FaceReport>, ()> {
    let bounds = body.face_normal_angle_interval(face, cut.direction).ok().flatten();
    if bounds.is_some_and(|[_, high]| high <= std::f64::consts::FRAC_PI_2 + cut.limit + ANGLE_ROUNDOFF) {
        return Ok(None);
    }
    let plane = body.face_plane_normal(face).ok().flatten();
    if plane.is_some_and(|normal| cut.angle(normal.value) <= cut.limit + ANGLE_ROUNDOFF) {
        return Ok(None);
    }
    if plane.is_none() {
        // The wall's half-angle plus its acute axial tilt bounds the overhang in either
        // sense. Apply the report's angle roundoff directly to this bound.
        let wall = match face_surface(body, face) {
            Some(FaceSurface::Cylinder { axis, .. }) => Some((axis, 0.0)),
            Some(FaceSurface::Cone { axis, half_angle, .. }) if (0.0..std::f64::consts::FRAC_PI_2).contains(&half_angle) => Some((axis, half_angle)),
            _ => None,
        };
        if let Some((axis, half_angle)) = wall {
            let axis = axis.vec();
            let tilt = axis.cross(cut.direction).len().atan2(axis.dot(cut.direction).abs());
            if half_angle + tilt <= cut.limit + ANGLE_ROUNDOFF {
                return Ok(None);
            }
        }
    }

    // A downward plane square to the build direction is either on the plate or qualifies
    // across its whole trim, including small lips with holes.
    let square = plane
        .filter(|n| {
            let [x, y, z] = n.value;
            Vec3::new(x, y, z).cross(cut.direction).len() <= ANGLE_ROUNDOFF
        })
        .and_then(|_| body.face_square_level(face, cut.direction, Vec3::ZERO).ok().flatten());
    if let Some(square) = square
        && square.level - cut.plate_level <= PLATE_TOLERANCE_MM.max(square.tolerance)
    {
        return Ok(None);
    }
    let full_area = square.and_then(|_| body.face_area(face).ok().flatten());
    let measurement = body.with_trimmed_face(face, |surface| {
        let mut samples = Samples::default();
        let area = if let Some(area) = full_area {
            let [[u0, u1], _] = surface.uv_bounds();
            for i in 0..PANELS {
                let fraction = (i as f64 + 0.5) / PANELS as f64;
                let u = u0 + (u1 - u0) * fraction;
                for [v0, v1] in surface.v_spans(u)? {
                    samples.measure(surface, cut, [u, v0.midpoint(v1)])?;
                }
                if samples.lowest.is_some() {
                    break;
                }
            }
            area
        } else {
            let [[u0, u1], _] = surface.uv_bounds();
            integrate(u0, u1, |u| {
                let u = inside(u, u0, u1);
                let mut area = 0.0;
                for [v0, v1] in surface.v_spans(u)? {
                    area += integrate(v0, v1, |v| samples.measure(surface, cut, [u, inside(v, v0, v1)]))?;
                }
                Some(area)
            })?
        };
        if !(area.is_finite() && area > 0.0) {
            return None;
        }
        if full_area.is_none()
            && let Some(boundary) = surface.boundary_samples(PANELS as u16)
        {
            for uv in boundary {
                let _ = samples.measure(surface, cut, uv);
            }
        }
        let mut steepest = samples.steepest?;
        let mut lowest = samples.lowest?;
        if full_area.is_none() {
            steepest = refine(surface, cut, steepest, |s| s.angle);
            lowest = refine(surface, cut, lowest, |s| -s.height);
        }
        Some(FaceReport {
            face,
            area_mm2: area,
            steepest_angle_deg: steepest.angle.to_degrees(),
            steepest_point_mm: steepest.point,
            lowest_point_mm: lowest.point,
        })
    });
    match measurement {
        Ok(Some(Some(row))) => Ok(Some(row)),
        _ => Err(()),
    }
}

// Evaluate just inside the trim at a line endpoint so UV seams and singular poles are
// approached from the face. This offset is relative to the parameter span.
fn inside(value: f64, lo: f64, hi: f64) -> f64 {
    let margin = (hi - lo) * 1e-10;
    value.clamp(lo + margin, hi - margin)
}

#[derive(Clone, Copy)]
struct Sample {
    uv: [f64; 2],
    point: [f64; 3],
    height: f64,
    angle: f64,
}

impl Sample {
    fn qualified(surface: &dyn TrimmedFace, cut: Cut, uv: [f64; 2]) -> Option<(Option<Self>, f64)> {
        let value = surface.sample(uv)?;
        let angle = cut.angle(value.normal);
        let p = value.point;
        let height = Vec3::new(p[0], p[1], p[2]).dot(cut.direction);
        let passes = angle > cut.limit + ANGLE_ROUNDOFF && cut.above_plate(height);
        Some((passes.then_some(Self { uv, point: p, height, angle }), value.jacobian))
    }
}

#[derive(Default)]
struct Samples {
    steepest: Option<Sample>,
    lowest: Option<Sample>,
    area_samples: usize,
}

impl Samples {
    fn measure(&mut self, surface: &dyn TrimmedFace, cut: Cut, uv: [f64; 2]) -> Option<f64> {
        if self.area_samples >= MAX_AREA_SAMPLES {
            return None;
        }
        self.area_samples += 1;
        let (sample, jacobian) = Sample::qualified(surface, cut, uv)?;
        let Some(sample) = sample else {
            return Some(0.0);
        };
        if self.steepest.is_none_or(|best| sample.angle > best.angle) {
            self.steepest = Some(sample);
        }
        if self.lowest.is_none_or(|best| sample.height < best.height) {
            self.lowest = Some(sample);
        }
        Some(jacobian)
    }
}

fn refine(surface: &mut dyn TrimmedFace, cut: Cut, mut best: Sample, score: impl Fn(Sample) -> f64) -> Sample {
    let [[u0, u1], [v0, v1]] = surface.uv_bounds();
    let mut step = [(u1 - u0) / PANELS as f64, (v1 - v0) / PANELS as f64];
    for _ in 0..MAX_REFINEMENTS {
        let [u, v] = best.uv;
        for du in [-step[0], 0.0, step[0]] {
            let u = inside((u + du).clamp(u0, u1), u0, u1);
            let Some(spans) = surface.v_spans(u) else { continue };
            for [lo, hi] in spans {
                for dv in [-step[1], 0.0, step[1]] {
                    let uv = [u, inside((v + dv).clamp(lo, hi), lo, hi)];
                    if let Some((Some(sample), _)) = Sample::qualified(surface, cut, uv)
                        && score(sample) > score(best)
                    {
                        best = sample;
                    }
                }
            }
        }
        step = step.map(|s| s * 0.5);
    }
    best
}

/// Sample a set of initial panels before refinement so a single coincident set of
/// quadrature nodes does not decide the whole line. Split near the trim and angle cuts.
fn integrate(lo: f64, hi: f64, mut f: impl FnMut(f64) -> Option<f64>) -> Option<f64> {
    let mut left = (lo, f(lo)?);
    let mut area = 0.0;
    for n in 1..=PANELS {
        let x = lo + (hi - lo) * (n as f64 / PANELS as f64);
        let right = (x, f(x)?);
        let middle = f(left.0.midpoint(right.0))?;
        let panel = simpson(left, middle, right);
        area += refine_panel(&mut f, left, middle, right, panel, MAX_REFINEMENTS)?;
        left = right;
    }
    Some(area)
}

fn simpson(left: (f64, f64), mid: f64, right: (f64, f64)) -> f64 {
    (right.0 - left.0) * (left.1 + 4.0 * mid + right.1) / 6.0
}

fn refine_panel(f: &mut impl FnMut(f64) -> Option<f64>, left: (f64, f64), middle: f64, right: (f64, f64), estimate: f64, depth: u8) -> Option<f64> {
    let center = (left.0.midpoint(right.0), middle);
    let ml = f(left.0.midpoint(center.0))?;
    let mr = f(center.0.midpoint(right.0))?;
    let al = simpson(left, ml, center);
    let ar = simpson(center, mr, right);
    let refined = al + ar;
    if depth == 0 || (refined - estimate).abs() <= 1e-10 + 1e-5 * refined.abs() {
        return Some(refined);
    }
    Some(refine_panel(f, left, ml, center, al, depth - 1)? + refine_panel(f, center, mr, right, ar, depth - 1)?)
}

#[cfg(test)]
mod tests {
    use solidcraft_kernel::{BoolOp, boolean, box_solid, cylinder, extrude, fillet, transform_matrix};
    use solidcraft_math::{Loop2, Plane, Region2, Seg2, Vec2, Vec2Geom};

    use super::*;

    const DEFAULTS: Settings = Settings { direction: Vec3::Z, angle_deg: 45.0, angle_tolerance_deg: 0.0 };

    #[test]
    fn angle_limit_and_optional_allowance_are_inclusive() -> Result<()> {
        let base = box_solid(Vec3::ZERO, Vec3::new(12.0, 10.0, 8.0))?;
        for (slope, tolerance, expected) in [(45.0_f64, 0.0, 0), (45.01, 0.0, 1), (45.01, 0.05, 0), (45.05, 0.05, 0), (45.06, 0.05, 1)] {
            let (s, c) = slope.to_radians().sin_cos();
            let body = transform_matrix(&base, [[1.0, 0.0, 0.0, 0.0], [0.0, c, s, 0.0], [0.0, -s, c, 0.0], [0.0, 0.0, 5.0, 1.0]])?;
            let report = report_body(&body, Settings { angle_tolerance_deg: tolerance, ..DEFAULTS }, 0.0)?;
            assert!(report.unchecked_faces.is_empty(), "{report:?}");
            assert_eq!(report.faces.len(), expected, "slope {slope}, tolerance {tolerance}");
        }
        Ok(())
    }

    #[test]
    fn offset_lip_has_its_own_face_metric_and_plate_contact_does_not() -> Result<()> {
        let lip = box_solid(Vec3::new(0.0, 0.0, 3.0), Vec3::new(540.0, 0.2, 4.0))?;
        let report = report_body(&lip, DEFAULTS, 0.0)?;
        assert!(report.unchecked_faces.is_empty(), "{report:?}");
        assert_eq!(report.faces.len(), 1);
        let row = &report.faces[0];
        assert!((row.area_mm2 - 108.0).abs() < 1e-7, "{row:?}");
        assert_eq!(row.steepest_angle_deg, 90.0);
        assert!((row.lowest_point_mm[2] - 3.0).abs() < 1e-8);
        assert!(report_body(&lip, DEFAULTS, 3.0)?.faces.is_empty());
        Ok(())
    }

    #[test]
    fn upward_top_fillet_is_checked_and_the_flipped_fillet_is_measured() -> Result<()> {
        let width = 40.0;
        let radius = 5.0;
        let block = box_solid(Vec3::ZERO, Vec3::new(60.0, width, 20.0))?;
        let block = fillet(&block, &[Vec3::new(0.0, width / 2.0, 20.0)], radius)?;
        let bounds = block.exact_bounds()?;

        let down = report_body(&block, Settings { direction: -Vec3::Z, ..DEFAULTS }, -bounds.max.z)?;
        assert!(down.unchecked_faces.is_empty(), "{down:?}");
        let [row] = down.faces.as_slice() else { panic!("expected just the curved overhang in {down:?}") };
        assert!(block.face_plane_normal(row.face)?.is_none(), "expected a curved face: {row:?}");
        // Half the quarter-round is steeper than 45°. The plate band removes the arc
        // within radius * (1 - cos(angle)) of the contact point.
        let plate_angle = (1.0 - PLATE_TOLERANCE_MM / radius).acos();
        let expected = width * radius * (std::f64::consts::FRAC_PI_4 - plate_angle);
        assert!((row.area_mm2 - expected).abs() < 0.1, "{row:?}, expected {expected}");

        let up = report_body(&block, DEFAULTS, bounds.min.z)?;
        assert!(up.faces.is_empty(), "{up:?}");
        assert!(up.unchecked_faces.is_empty(), "{up:?}");
        Ok(())
    }

    #[test]
    fn quarter_tube_checks_both_walls_and_measures_the_overhang_in_each_direction() -> Result<()> {
        let length = 200.0;
        let outer_radius = 120.0;
        let inner_radius = 117.6;
        let outer = cylinder(Vec3::ZERO, Vec3::X, outer_radius, length)?;
        let inner = cylinder(Vec3::ZERO, Vec3::X, inner_radius, length)?;
        let tube = boolean(&outer, &inner, BoolOp::Cut)?.expect("hollow tube");
        let quadrant = box_solid(Vec3::ZERO, Vec3::new(length, 130.0, 130.0))?;
        let bend = boolean(&tube, &quadrant, BoolOp::Intersect)?.expect("quarter tube");

        let inner_area = inner_radius * length * std::f64::consts::FRAC_PI_4;
        let plate_angle = (1.0 - PLATE_TOLERANCE_MM / outer_radius).acos();
        let outer_area = outer_radius * length * (std::f64::consts::FRAC_PI_4 - plate_angle);
        for (direction, plate_level, count, expected_area) in
            [(Vec3::Z, 0.0, 1, inner_area), (Vec3::Y, 0.0, 2, inner_area), (-Vec3::Z, -outer_radius, 1, outer_area)]
        {
            let report = report_body(&bend, Settings { direction, ..DEFAULTS }, plate_level)?;
            assert!(report.unchecked_faces.is_empty(), "{direction:?}: {report:?}");
            assert_eq!(report.faces.len(), count, "{direction:?}: {report:?}");
            let area = report.faces.iter().map(|face| face.area_mm2).sum::<f64>();
            assert!((area - expected_area).abs() < 0.1, "{direction:?}: {area}, expected {expected_area}");
        }
        Ok(())
    }

    #[test]
    fn area_integration_excludes_a_hole_in_a_tilted_face() -> Result<()> {
        let (s, c) = 30.0_f64.to_radians().sin_cos();
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 5.0), x: Vec3::X, y: Vec3::new(0.0, c, s) };
        let corners = [Vec2::new(-5.0, -5.0), Vec2::new(5.0, -5.0), Vec2::new(5.0, 5.0), Vec2::new(-5.0, 5.0)];
        let region = Region2 {
            outer: Loop2 { segs: corners.into_iter().zip(corners.into_iter().cycle().skip(1)).map(|(a, b)| Seg2::Line { a, b }).collect() },
            holes: vec![Loop2::circle(Vec2::ZERO, 2.0)],
        };
        let bodies = extrude(&plane, &[region], 0.0, 1.0)?;
        let Some(body) = bodies.first() else { return Err(KernelError::Failed("perforated plate extrusion yielded no body".into())) };
        let report = report_body(body, DEFAULTS, 0.0)?;
        assert!(report.unchecked_faces.is_empty(), "{report:?}");
        let [bottom] = report.faces.as_slice() else {
            return Err(KernelError::Failed(format!("expected just the plate underside in {report:?}")));
        };
        let expected = 100.0 - 4.0 * std::f64::consts::PI;
        assert!((bottom.area_mm2 - expected).abs() < 1e-3, "{bottom:?}, expected {expected}");
        assert!((bottom.lowest_point_mm[2] - 2.5).abs() < 1e-7, "{bottom:?}");
        Ok(())
    }

    #[test]
    fn trimmed_curved_roof_returns_only_the_area_past_the_limit() -> Result<()> {
        // An extruded circular sector. The outward arc's angle from vertical rises
        // from 30° to 59°. Put its lowest point above the plate, as on a duct roof.
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 200.0), x: Vec3::X, y: Vec3::Z };
        let radius = 100.0;
        let length = 385.0;
        let start = (-59.0_f64).to_radians();
        let end = (-30.0_f64).to_radians();
        let a = Vec2::from_angle(start) * radius;
        let b = Vec2::from_angle(end) * radius;
        let region = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::ZERO, b: a },
                    Seg2::Arc { center: Vec2::ZERO, radius, start, sweep: end - start },
                    Seg2::Line { a: b, b: Vec2::ZERO },
                ],
            },
            holes: Vec::new(),
        };
        let bodies = extrude(&plane, &[region], 0.0, length)?;
        let Some(body) = bodies.first() else { return Err(KernelError::Failed("roof extrusion yielded no body".into())) };
        let report = report_body(body, Settings { angle_tolerance_deg: 0.05, ..DEFAULTS }, 0.0)?;
        assert!(report.unchecked_faces.is_empty(), "{report:?}");
        let Some(roof) = report.faces.iter().find(|face| (face.steepest_angle_deg - 59.0).abs() < 1e-4) else {
            return Err(KernelError::Failed(format!("no 59 degree roof in {report:?}")));
        };
        let expected = radius * length * (59.0_f64 - 45.05).to_radians();
        assert!((roof.area_mm2 - expected).abs() < 1.0, "{roof:?}, expected {expected}");
        for p in [roof.steepest_point_mm, roof.lowest_point_mm] {
            assert!((p[0] - a.x).abs() < 1e-5 && (p[2] - 200.0 - a.y).abs() < 1e-5, "{roof:?}");
        }
        Ok(())
    }
}
