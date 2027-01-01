//! Overhang measurements from a body's trimmed CAD surfaces.

use cad_geom::det::DetMath;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

use solidcraft_kernel::{Body, FaceSurface, KernelError, Result, affine, face_surface};
use solidcraft_kernel_api::TrimmedFace;
use solidcraft_math::{Vec3, Vec3Geom};

/// The contact band, in mm, used when excluding the build plate.
const PLATE_TOLERANCE_MM: f64 = 1e-4;
/// Roundoff at an exact angle limit, separate from the requested allowance.
const ANGLE_ROUNDOFF: f64 = 32.0 * f64::EPSILON;
/// The most a cone's rounding is allowed to be (radians): 0.00006°, less than any angle asked for.
const MAX_CONE_ROUNDOFF: f64 = 1e-6;
const PANELS: usize = 16;
/// Initial panel counts along `u` and `v` for trimmed-face overhang integration, dense enough
/// to resolve multi-ripple textured faces before adaptive refinement.
const U_PANELS: usize = 16;
const V_PANELS: usize = 24;
const MAX_REFINEMENTS: u8 = 12;
/// Maximum adaptive depth along the outer `u` axis; with [`U_PANELS`] initial panels this
/// resolves down to 1/131072 of the face's `u` span near step cutoffs and trim corners.
const OUTER_MAX_REFINEMENTS: u8 = 13;
/// Maximum smooth-panel refinement depth along an inner `v` span once crossings are split.
const INNER_MAX_REFINEMENTS: u8 = 6;
/// Maximum bracketed secant/bisection iterations to locate a `v` cutoff crossing.
const MAX_CROSSING_ITERS: u8 = 16;
/// Once best-first refinement reaches this sample count, stop if the global error bound is
/// already within 1% of the integrated area so dense multi-ripple textures still report.
const SOFT_AREA_SAMPLES: usize = 120_000;
/// Hard sample ceiling on a single face.
const MAX_AREA_SAMPLES: usize = 250_000;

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
    let cut = Cut::new(settings, plate_level)?;
    let mut report = BodyReport::default();
    if cut.limit >= std::f64::consts::FRAC_PI_2 {
        return Ok(report);
    }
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
    fn new(settings: Settings, plate_level: f64) -> Result<Self> {
        let Some(direction) = settings.direction.normalized() else {
            return Err(KernelError::Invalid("overhang requires a finite nonzero build direction".into()));
        };
        if !(0.0..=90.0).contains(&settings.angle_deg) || !(0.0..=90.0).contains(&settings.angle_tolerance_deg) || !plate_level.is_finite() {
            return Err(KernelError::Invalid("overhang requires finite angles in 0…90 degrees and a finite plate level".into()));
        }
        let limit = settings.effective_angle_deg().to_radians();
        Ok(Self { direction, limit, plate_level })
    }

    fn sample(self, point: [f64; 3], normal: [f64; 3]) -> PointSample {
        let angle = self.angle(normal);
        let height = Vec3::new(point[0], point[1], point[2]).dot(self.direction);
        let angle_margin = angle - (self.limit + ANGLE_ROUNDOFF);
        let height_margin = (height - self.plate_level) - PLATE_TOLERANCE_MM;
        PointSample { angle, height, angle_margin, height_margin }
    }

    fn angle(self, normal: [f64; 3]) -> f64 {
        let n = Vec3::new(normal[0], normal[1], normal[2]);
        (-n.dot(self.direction)).det_atan2(n.cross(self.direction).len())
    }
}

/// Roundoff in the angle of a cone's wall, as an angle limit sees it. The angle comes from the rims
/// the face runs between, whose coordinates are rounded to their own size: over a narrow wall (a
/// chamfer's) the same rounding turns it further, by the rims' size over the wall's width.
fn cone_roundoff(body: &Body, face: usize, axis: Vec3, half_angle: f64) -> f64 {
    let Ok(Some([low, high])) = body.face_boundary_ends(&[face], axis) else { return ANGLE_ROUNDOFF };
    let width = affine::distance_along(low.into(), axis.into(), high.into()).abs() / half_angle.det_cos();
    let size = low.len().max(high.len());
    if width > 0.0 && size.is_finite() { (ANGLE_ROUNDOFF * (1.0 + size / width)).min(MAX_CONE_ROUNDOFF) } else { ANGLE_ROUNDOFF }
}

struct PointSample {
    angle: f64,
    height: f64,
    angle_margin: f64,
    height_margin: f64,
}

/// A surface point, classified with the same angle and plate cutoffs as the area report.
#[derive(Debug)]
pub struct PointReading {
    pub angle_deg: f64,
    pub on_build_plate: bool,
    pub overhang: bool,
}

/// Read a point and its outward unit normal on the given exact face.
///
/// # Errors
/// Invalid build settings, plate level or non-finite point or normal.
pub fn read_point(body: &Body, face: usize, point: [f64; 3], normal: [f64; 3], settings: Settings, plate_level: f64) -> Result<PointReading> {
    let cut = Cut::new(settings, plate_level)?;
    let PointSample { angle, angle_margin, height_margin, .. } = cut.sample(point, normal);
    if !(angle_margin.is_finite() && height_margin.is_finite()) {
        return Err(KernelError::Invalid("overhang requires a finite point and normal".into()));
    }
    let coverage = face_coverage(body, face, cut);
    let on_build_plate = height_margin <= 0.0 || matches!(coverage, Coverage::OnPlate);
    let overhang = !on_build_plate && angle_margin > 0.0 && !matches!(coverage, Coverage::WithinLimit);
    Ok(PointReading { angle_deg: angle.to_degrees() + 0.0, on_build_plate, overhang })
}

enum Coverage {
    WithinLimit,
    OnPlate,
    Entire,
    Sample,
}

/// A square face can touch the plate within its own tolerance even when the angle
/// limit rules it out of the area report. Point readings still need that contact.
fn face_coverage(body: &Body, face: usize, cut: Cut) -> Coverage {
    let plane = body.face_plane_normal(face).ok().flatten();
    let square = plane
        .filter(|n| {
            let [x, y, z] = n.value;
            Vec3::new(x, y, z).cross(cut.direction).len() <= ANGLE_ROUNDOFF
        })
        .and_then(|_| body.face_square_level(face, cut.direction, Vec3::ZERO).ok().flatten());
    if square.as_ref().is_some_and(|s| s.level - cut.plate_level <= PLATE_TOLERANCE_MM.max(s.tolerance)) {
        return Coverage::OnPlate;
    }

    let surface = face_surface(body, face);
    // A cone at the limit is at it all over: it is compared once, by its own angle. Its samples
    // scatter about the limit by the same rounding, so some of them would count (#41974).
    let roundoff = match surface {
        Some(FaceSurface::Cone { axis, half_angle, .. }) => cone_roundoff(body, face, axis.vec(), half_angle),
        _ => ANGLE_ROUNDOFF,
    };
    let bounds = body.face_normal_angle_interval_on_rounds(face, cut.direction).ok().flatten();
    if bounds.is_some_and(|[_, high]| high <= std::f64::consts::FRAC_PI_2 + cut.limit + roundoff) {
        return Coverage::WithinLimit;
    }
    if plane.is_some_and(|normal| cut.angle(normal.value) <= cut.limit + ANGLE_ROUNDOFF) {
        return Coverage::WithinLimit;
    }
    // A full cylinder may have no proved normal cone, yet all its normals are perpendicular
    // to its axis. The acute tilt of the axis from the build direction bounds the overhang; a
    // cone's normals lean out of that by its half angle.
    let wall = match surface {
        Some(FaceSurface::Cylinder { axis, .. }) => Some((axis.vec(), 0.0)),
        Some(FaceSurface::Cone { axis, half_angle, .. }) => Some((axis.vec(), half_angle)),
        _ => None,
    };
    if plane.is_none()
        && let Some((axis, half_angle)) = wall
    {
        let tilt = axis.cross(cut.direction).len().det_atan2(axis.dot(cut.direction).abs());
        if tilt + half_angle <= cut.limit + roundoff {
            return Coverage::WithinLimit;
        }
    }

    // A square plane past the angle limit qualifies across its whole trim.
    if square.is_some() { Coverage::Entire } else { Coverage::Sample }
}

fn report_face(body: &Body, face: usize, cut: Cut) -> std::result::Result<Option<FaceReport>, ()> {
    let full_area = match face_coverage(body, face, cut) {
        Coverage::WithinLimit | Coverage::OnPlate => return Ok(None),
        Coverage::Entire => body.face_area(face).ok().flatten(),
        Coverage::Sample => None,
    };
    let measurement = body.with_trimmed_face(face, |surface| {
        let mut samples = Samples::default();
        let area = if let Some(area) = full_area {
            let [[u0, u1], _] = surface.uv_bounds();
            for i in 0..PANELS {
                let fraction = (i as f64 + 0.5) / PANELS as f64;
                let u = u0 + (u1 - u0) * fraction;
                for [v0, v1] in surface.v_spans(u)? {
                    samples.eval(surface, cut, [u, v0.midpoint(v1)])?;
                }
                if samples.lowest.is_some() {
                    break;
                }
            }
            area
        } else {
            let [[u0, u1], _] = surface.uv_bounds();
            integrate_u(u0, u1, &mut samples, |samples, u| {
                let u = inside(u, u0, u1);
                let mut line_area = 0.0;
                for [v0, v1] in surface.v_spans(u)? {
                    line_area += integrate_v_span(surface, cut, samples, u, v0, v1)?;
                }
                Some(line_area)
            })?
        };
        // A face reaches here only when `face_normal_angle_interval_on_rounds` did not prove it
        // overhang-free. Keep a zero quadrature estimate in `unchecked_faces` rather than
        // classifying an unproved face as clean.
        if !(area.is_finite() && area > 0.0) {
            return None;
        }
        if full_area.is_none()
            && let Some(boundary) = surface.boundary_samples(PANELS as u16)
        {
            // Just inside the box too: a trim can end on a pole, where the normal is rounding alone
            // and can point the wrong way (#41971).
            let [[u0, u1], [v0, v1]] = surface.uv_bounds();
            // A point clearly outside the box, as on a trim a whole turn off, is left out.
            let near = |value: f64, lo: f64, hi: f64| (value.clamp(lo, hi) - value).abs() <= (hi - lo) * 1e-6;
            for [u, v] in boundary {
                if near(u, u0, u1) && near(v, v0, v1) {
                    let _ = samples.eval(surface, cut, [inside(u, u0, u1), inside(v, v0, v1)]);
                }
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

#[derive(Clone, Copy)]
struct Eval {
    passes: bool,
    jacobian: f64,
    /// Continuous signed distance into the qualifying region (> 0 iff `passes`).
    margin: f64,
}

impl Sample {
    fn qualified(surface: &dyn TrimmedFace, cut: Cut, uv: [f64; 2]) -> Option<(Option<Self>, Eval)> {
        let value = surface.sample(uv)?;
        let p = value.point;
        let PointSample { angle, height, angle_margin, height_margin } = cut.sample(p, value.normal);
        let passes = angle_margin > 0.0 && height_margin > 0.0;
        let margin = angle_margin.min(height_margin);
        if !(value.jacobian.is_finite() && margin.is_finite()) {
            return None;
        }
        let sample = passes.then_some(Self { uv, point: p, height, angle });
        Some((sample, Eval { passes, jacobian: value.jacobian, margin }))
    }
}

#[derive(Default)]
struct Samples {
    steepest: Option<Sample>,
    lowest: Option<Sample>,
    area_samples: usize,
}

impl Samples {
    fn eval(&mut self, surface: &dyn TrimmedFace, cut: Cut, uv: [f64; 2]) -> Option<Eval> {
        if self.area_samples >= MAX_AREA_SAMPLES {
            return None;
        }
        self.area_samples += 1;
        let (sample, eval) = Sample::qualified(surface, cut, uv)?;
        if let Some(sample) = sample {
            if self.steepest.is_none_or(|best| sample.angle > best.angle) {
                self.steepest = Some(sample);
            }
            if self.lowest.is_none_or(|best| sample.height < best.height) {
                self.lowest = Some(sample);
            }
        }
        Some(eval)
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

struct UPanel {
    left: (f64, f64),
    center: (f64, f64),
    right: (f64, f64),
    ml: f64,
    mr: f64,
    al: f64,
    ar: f64,
    err: f64,
    depth: u8,
}

impl PartialEq for UPanel {
    fn eq(&self, other: &Self) -> bool {
        self.err.total_cmp(&other.err) == Ordering::Equal
    }
}

impl Eq for UPanel {}

impl PartialOrd for UPanel {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for UPanel {
    fn cmp(&self, other: &Self) -> Ordering {
        self.err.total_cmp(&other.err)
    }
}

fn eval_u_panel(
    samples: &mut Samples,
    f: &mut impl FnMut(&mut Samples, f64) -> Option<f64>,
    left: (f64, f64),
    middle: f64,
    right: (f64, f64),
    estimate: f64,
    depth: u8,
) -> Option<UPanel> {
    let center = (left.0.midpoint(right.0), middle);
    let ml = f(samples, left.0.midpoint(center.0))?;
    let mr = f(samples, center.0.midpoint(right.0))?;
    let al = simpson(left, ml, center);
    let ar = simpson(center, mr, right);
    let err = ((al + ar) - estimate).abs();
    if !(al.is_finite() && ar.is_finite() && err.is_finite()) {
        return None;
    }
    Some(UPanel { left, center, right, ml, mr, al, ar, err, depth })
}

/// Best-first adaptive Simpson integration along `u`: always splits the panel with the
/// largest error estimate first so every region of a multi-ripple trimmed face converges
/// together instead of exhausting the sample budget on the first discontinuity.
fn integrate_u(lo: f64, hi: f64, samples: &mut Samples, mut f: impl FnMut(&mut Samples, f64) -> Option<f64>) -> Option<f64> {
    if !(lo.is_finite() && hi.is_finite()) {
        return None;
    }
    if hi <= lo {
        return Some(0.0);
    }
    let mut heap = BinaryHeap::with_capacity(U_PANELS * 2);
    let mut left = (lo, f(samples, lo)?);
    let mut total_area = 0.0;
    let mut total_err = 0.0;
    for n in 1..=U_PANELS {
        let x = lo + (hi - lo) * (n as f64 / U_PANELS as f64);
        let right = (x, f(samples, x)?);
        let middle = f(samples, left.0.midpoint(right.0))?;
        let estimate = simpson(left, middle, right);
        let panel = eval_u_panel(samples, &mut f, left, middle, right, estimate, OUTER_MAX_REFINEMENTS)?;
        total_area += panel.al + panel.ar;
        total_err += panel.err;
        if panel.err > 0.0 && panel.depth > 0 {
            heap.push(panel);
        }
        left = right;
    }
    while total_err > 1e-10 + 1e-6 * total_area.abs() {
        if samples.area_samples >= SOFT_AREA_SAMPLES {
            if total_err <= 1e-2 * total_area.abs() {
                break;
            }
            return None;
        }
        let Some(panel) = heap.pop() else { break };
        total_area -= panel.al + panel.ar;
        total_err = (total_err - panel.err).max(0.0);
        let next_depth = panel.depth - 1;
        let left_child = eval_u_panel(samples, &mut f, panel.left, panel.ml, panel.center, panel.al, next_depth)?;
        let right_child = eval_u_panel(samples, &mut f, panel.center, panel.mr, panel.right, panel.ar, next_depth)?;
        for child in [left_child, right_child] {
            total_area += child.al + child.ar;
            total_err += child.err;
            if child.err > 0.0 && child.depth > 0 {
                heap.push(child);
            }
        }
    }
    Some(total_area)
}

fn simpson(left: (f64, f64), mid: f64, right: (f64, f64)) -> f64 {
    (right.0 - left.0) * (left.1 + 4.0 * mid + right.1) / 6.0
}

/// Whether a sequence of non-qualifying (`<= 0`) margin samples shows a concave-down
/// interior quadratic peak reaching (or within tolerance of) zero, indicating an interior
/// qualifying peak worth probing further.
fn non_qualifying_may_cross(margins: &[f64]) -> bool {
    if margins.iter().any(|m| m.is_nan() || *m == f64::INFINITY) {
        return true;
    }
    for w in margins.windows(3) {
        if w.iter().any(|m| !m.is_finite()) {
            continue;
        }
        let d2 = w[0] - 2.0 * w[1] + w[2];
        if d2 < -1e-15 {
            let b = w[2] - w[0];
            let s = -b / (2.0 * d2);
            if s.abs() < 1.0 {
                let q_peak = w[1] + 0.5 * b * s + 0.5 * d2 * s * s;
                if q_peak >= -1e-4 {
                    return true;
                }
            }
        }
    }
    false
}

/// Integrate the qualifying surface Jacobian along one trimmed iso-`u` span `[v0, v1]`.
///
/// Panels that straddle the overhang or plate cutoff split at the root of `Eval::margin`
/// via bracketed secant/bisection so adaptive Simpson only integrates smooth pieces.
fn integrate_v_span(surface: &dyn TrimmedFace, cut: Cut, samples: &mut Samples, u: f64, v0: f64, v1: f64) -> Option<f64> {
    if !(v0.is_finite() && v1.is_finite()) {
        return None;
    }
    if v1 <= v0 {
        return Some(0.0);
    }
    let span = v1 - v0;
    let mut eval_at = |v: f64| samples.eval(surface, cut, [u, inside(v, v0, v1)]);
    let mut left = (v0, eval_at(v0)?);
    let mut area = 0.0;
    for n in 1..=V_PANELS {
        let v = v0 + span * (n as f64 / V_PANELS as f64);
        let right = (v, eval_at(v)?);
        let mid_v = left.0.midpoint(right.0);
        let middle = (mid_v, eval_at(mid_v)?);
        area += integrate_v_panel(&mut eval_at, left, middle, right, span, INNER_MAX_REFINEMENTS)?;
        left = right;
    }
    Some(area)
}

fn integrate_v_panel(
    eval_at: &mut impl FnMut(f64) -> Option<Eval>,
    left: (f64, Eval),
    middle: (f64, Eval),
    right: (f64, Eval),
    span: f64,
    depth: u8,
) -> Option<f64> {
    match (left.1.passes, middle.1.passes, right.1.passes) {
        (false, false, false) => {
            if depth == 0 || (depth < INNER_MAX_REFINEMENTS && !non_qualifying_may_cross(&[left.1.margin, middle.1.margin, right.1.margin])) {
                return Some(0.0);
            }
            let ml_v = left.0.midpoint(middle.0);
            let mr_v = middle.0.midpoint(right.0);
            let ml = (ml_v, eval_at(ml_v)?);
            let mr = (mr_v, eval_at(mr_v)?);
            if ml.1.passes || mr.1.passes || non_qualifying_may_cross(&[left.1.margin, ml.1.margin, middle.1.margin, mr.1.margin, right.1.margin]) {
                let a = integrate_v_panel(eval_at, left, ml, middle, span, depth - 1)?;
                let b = integrate_v_panel(eval_at, middle, mr, right, span, depth - 1)?;
                return Some(a + b);
            }
            Some(0.0)
        }
        (true, true, true) => {
            let estimate = simpson((left.0, left.1.jacobian), middle.1.jacobian, (right.0, right.1.jacobian));
            refine_v_smooth(eval_at, left, middle, right, estimate, span, depth)
        }
        _ => {
            let a = integrate_v_half(eval_at, left, middle, span, depth)?;
            let b = integrate_v_half(eval_at, middle, right, span, depth)?;
            Some(a + b)
        }
    }
}

fn integrate_v_half(eval_at: &mut impl FnMut(f64) -> Option<Eval>, left: (f64, Eval), right: (f64, Eval), span: f64, depth: u8) -> Option<f64> {
    match (left.1.passes, right.1.passes) {
        (false, false) => Some(0.0),
        (true, true) => {
            let mid_v = left.0.midpoint(right.0);
            let mid = (mid_v, eval_at(mid_v)?);
            if mid.1.passes {
                let estimate = simpson((left.0, left.1.jacobian), mid.1.jacobian, (right.0, right.1.jacobian));
                if depth == 0 { Some(estimate) } else { refine_v_smooth(eval_at, left, mid, right, estimate, span, depth - 1) }
            } else if depth == 0 {
                Some(0.0)
            } else {
                Some(integrate_v_half(eval_at, left, mid, span, depth - 1)? + integrate_v_half(eval_at, mid, right, span, depth - 1)?)
            }
        }
        (true, false) => {
            let cut_pt = find_v_crossing(eval_at, left, right, span)?;
            let cut_qual = (cut_pt.0, Eval { passes: true, ..cut_pt.1 });
            let mut area = integrate_v_piece(eval_at, left, cut_qual, span, depth)?;
            if depth > 0 && right.0 - cut_pt.0 > span * 1e-9 {
                let tail_mid_v = cut_pt.0.midpoint(right.0);
                let tail_mid = (tail_mid_v, eval_at(tail_mid_v)?);
                if tail_mid.1.passes {
                    let cut_fail = (cut_pt.0, Eval { passes: false, ..cut_pt.1 });
                    area += integrate_v_panel(eval_at, cut_fail, tail_mid, right, span, depth - 1)?;
                }
            }
            Some(area)
        }
        (false, true) => {
            let cut_pt = find_v_crossing(eval_at, left, right, span)?;
            let cut_qual = (cut_pt.0, Eval { passes: true, ..cut_pt.1 });
            let mut area = integrate_v_piece(eval_at, cut_qual, right, span, depth)?;
            if depth > 0 && cut_pt.0 - left.0 > span * 1e-9 {
                let lead_mid_v = left.0.midpoint(cut_pt.0);
                let lead_mid = (lead_mid_v, eval_at(lead_mid_v)?);
                if lead_mid.1.passes {
                    let cut_fail = (cut_pt.0, Eval { passes: false, ..cut_pt.1 });
                    area += integrate_v_panel(eval_at, left, lead_mid, cut_fail, span, depth - 1)?;
                }
            }
            Some(area)
        }
    }
}

/// Integrate a nominally qualifying sub-segment `[left, right]` bounded on one side by a
/// cutoff root (passed with `passes = true` so its Jacobian is preserved). If any interior
/// sample fails, subdivide so only qualifying sub-intervals contribute.
fn integrate_v_piece(eval_at: &mut impl FnMut(f64) -> Option<Eval>, left: (f64, Eval), right: (f64, Eval), span: f64, depth: u8) -> Option<f64> {
    if right.0 <= left.0 {
        return Some(0.0);
    }
    let mid_v = left.0.midpoint(right.0);
    let mid = (mid_v, eval_at(mid_v)?);
    if !mid.1.passes {
        if depth == 0 {
            return Some(0.0);
        }
        return Some(integrate_v_half(eval_at, left, mid, span, depth - 1)? + integrate_v_half(eval_at, mid, right, span, depth - 1)?);
    }
    if depth == 0 {
        return Some(simpson((left.0, left.1.jacobian), mid.1.jacobian, (right.0, right.1.jacobian)));
    }
    let ml_v = left.0.midpoint(mid.0);
    let mr_v = mid.0.midpoint(right.0);
    let ml = (ml_v, eval_at(ml_v)?);
    let mr = (mr_v, eval_at(mr_v)?);
    if ml.1.passes && mr.1.passes {
        let al = simpson((left.0, left.1.jacobian), ml.1.jacobian, (mid.0, mid.1.jacobian));
        let ar = simpson((mid.0, mid.1.jacobian), mr.1.jacobian, (right.0, right.1.jacobian));
        return Some(al + ar);
    }
    let a = integrate_v_panel(eval_at, left, ml, mid, span, depth - 1)?;
    let b = integrate_v_panel(eval_at, mid, mr, right, span, depth - 1)?;
    Some(a + b)
}

fn refine_v_smooth(
    eval_at: &mut impl FnMut(f64) -> Option<Eval>,
    left: (f64, Eval),
    middle: (f64, Eval),
    right: (f64, Eval),
    estimate: f64,
    span: f64,
    depth: u8,
) -> Option<f64> {
    let ml_v = left.0.midpoint(middle.0);
    let mr_v = middle.0.midpoint(right.0);
    let ml = (ml_v, eval_at(ml_v)?);
    let mr = (mr_v, eval_at(mr_v)?);
    if !ml.1.passes || !mr.1.passes {
        if depth == 0 {
            let al = if ml.1.passes { simpson((left.0, left.1.jacobian), ml.1.jacobian, (middle.0, middle.1.jacobian)) } else { 0.0 };
            let ar = if mr.1.passes { simpson((middle.0, middle.1.jacobian), mr.1.jacobian, (right.0, right.1.jacobian)) } else { 0.0 };
            return Some(al + ar);
        }
        let a = integrate_v_panel(eval_at, left, ml, middle, span, depth - 1)?;
        let b = integrate_v_panel(eval_at, middle, mr, right, span, depth - 1)?;
        return Some(a + b);
    }
    let al = simpson((left.0, left.1.jacobian), ml.1.jacobian, (middle.0, middle.1.jacobian));
    let ar = simpson((middle.0, middle.1.jacobian), mr.1.jacobian, (right.0, right.1.jacobian));
    let refined = al + ar;
    if depth == 0 || (refined - estimate).abs() <= 1e-10 + 1e-5 * refined.abs() {
        return Some(refined);
    }
    Some(refine_v_smooth(eval_at, left, ml, middle, al, span, depth - 1)? + refine_v_smooth(eval_at, middle, mr, right, ar, span, depth - 1)?)
}

/// Locate the root where `Eval::passes` flips between `left` and `right` using safeguarded
/// secant/bisection on `Eval::margin`.
fn find_v_crossing(eval_at: &mut impl FnMut(f64) -> Option<Eval>, mut a: (f64, Eval), mut b: (f64, Eval), span: f64) -> Option<(f64, Eval)> {
    let tol = span * 1e-9;
    let mut last = a;
    for iter in 0..MAX_CROSSING_ITERS {
        let width = b.0 - a.0;
        if width <= tol {
            break;
        }
        let dm = b.1.margin - a.1.margin;
        let candidate = if iter % 3 != 2 && dm.abs() > 1e-15 {
            let t = (-a.1.margin / dm).clamp(0.05, 0.95);
            a.0 + t * width
        } else {
            a.0.midpoint(b.0)
        };
        let eval = eval_at(candidate)?;
        last = (candidate, eval);
        if eval.passes == a.1.passes {
            a = last;
        } else {
            b = last;
        }
    }
    let mid_v = a.0.midpoint(b.0);
    if (last.0 - mid_v).abs() <= tol { Some(last) } else { Some((mid_v, eval_at(mid_v)?)) }
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use solidcraft_kernel::{BoolOp, boolean, box_solid, cylinder, extrude, fillet, sphere, transform_matrix};
    use solidcraft_math::{Loop2, Plane, Region2, Seg2, Vec2, Vec2Geom};

    use super::*;

    const DEFAULTS: Settings = Settings { direction: Vec3::Z, angle_deg: 45.0, angle_tolerance_deg: 0.0 };

    #[test]
    fn angle_limit_and_optional_allowance_are_inclusive() -> Result<()> {
        let base = box_solid(Vec3::ZERO, Vec3::new(12.0, 10.0, 8.0))?;
        for (slope, tolerance, expected) in [(45.0_f64, 0.0, 0), (45.01, 0.0, 1), (45.01, 0.05, 0), (45.05, 0.05, 0), (45.06, 0.05, 1)] {
            let (s, c) = slope.to_radians().det_sin_cos();
            let body = transform_matrix(&base, [[1.0, 0.0, 0.0, 0.0], [0.0, c, s, 0.0], [0.0, -s, c, 0.0], [0.0, 0.0, 5.0, 1.0]])?;
            let report = report_body(&body, Settings { angle_tolerance_deg: tolerance, ..DEFAULTS }, 0.0)?;
            assert!(report.unchecked_faces.is_empty(), "{report:?}");
            assert_eq!(report.faces.len(), expected, "slope {slope}, tolerance {tolerance}");
        }
        Ok(())
    }

    #[test]
    fn square_face_contact_survives_an_inclusive_angle_limit() -> Result<()> {
        let plate = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0))?;
        let lifted = report_body(&plate, DEFAULTS, -1.0)?;
        assert_eq!(lifted.faces.len(), 1);
        let underside = lifted.faces[0].face;
        for (angle_deg, angle_tolerance_deg) in [(45.0, 0.0), (90.0, 0.0), (89.0, 1.0)] {
            let settings = Settings { angle_deg, angle_tolerance_deg, ..DEFAULTS };
            // Check the face classification directly: the point's own height band can mask a missed contact.
            assert!(matches!(face_coverage(&plate, underside, Cut::new(settings, 0.0)?), Coverage::OnPlate));
            let off = read_point(&plate, underside, [5.0, 5.0, 0.0], [0.0, 0.0, -1.0], settings, -1.0)?;
            assert!(!off.on_build_plate);
            assert_eq!(off.overhang, angle_deg + angle_tolerance_deg < 90.0);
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
        let plate_angle = (1.0 - PLATE_TOLERANCE_MM / radius).det_acos();
        let expected = width * radius * (std::f64::consts::FRAC_PI_4 - plate_angle);
        assert!((row.area_mm2 - expected).abs() < 0.1, "{row:?}, expected {expected}");

        let up = report_body(&block, DEFAULTS, bounds.min.z)?;
        assert!(up.faces.is_empty(), "{up:?}");
        assert!(up.unchecked_faces.is_empty(), "{up:?}");
        Ok(())
    }

    /// #31821: the round on a cylinder's top rim is a whole turn of a torus, whose normals all
    /// point level or up. It is checked and clear; the same round on the bottom rim is measured.
    #[test]
    fn a_round_on_a_cylinders_top_rim_is_checked_and_the_bottom_rims_is_measured() -> Result<()> {
        let disc = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 10.0)?;
        let (up, under) = std::thread::scope(|scope| {
            let disc_ref = &disc;
            let h_top = std::thread::Builder::new()
                .stack_size(16 * 1024 * 1024)
                .spawn_scoped(scope, move || -> Result<BodyReport> {
                    let top = fillet(disc_ref, &[Vec3::new(10.0, 0.0, 10.0)], 2.0)?;
                    report_body(&top, Settings { angle_tolerance_deg: 0.05, ..DEFAULTS }, 0.0)
                })
                .unwrap();
            let bottom = fillet(&disc, &[Vec3::new(10.0, 0.0, 0.0)], 2.0);
            let under = bottom.and_then(|b| report_body(&b, Settings { angle_tolerance_deg: 0.05, ..DEFAULTS }, 0.0));
            (h_top.join().unwrap(), under)
        });
        let up = up?;
        let under = under?;
        assert!(up.unchecked_faces.is_empty(), "{up:?}");
        assert!(up.faces.is_empty(), "{up:?}");
        assert!(under.unchecked_faces.is_empty(), "{under:?}");
        let [row] = under.faces.as_slice() else { panic!("expected the round alone in {under:?}") };
        assert!((row.area_mm2 - 85.208).abs() < 0.01, "{row:?}");
        Ok(())
    }

    /// All faces of `body` are checked, and the steepest point of them all is at `angle` degrees
    /// and height `z`.
    fn steepest_is(body: &Body, plate_level: f64, angle: f64, z: f64, what: &str) -> Result<()> {
        let report = report_body(body, DEFAULTS, plate_level)?;
        assert!(report.unchecked_faces.is_empty(), "{what}: {report:?}");
        let row = report.faces.iter().max_by(|a, b| a.steepest_angle_deg.total_cmp(&b.steepest_angle_deg)).expect("an overhang");
        assert!((row.steepest_angle_deg - angle).abs() < 0.01, "{what}: {row:?}, expected {angle}");
        assert!((row.steepest_point_mm[2] - z).abs() < 0.01, "{what}: {row:?}, expected z = {z}");
        Ok(())
    }

    /// #41971: a ball sunk to its centre in a box, `offset` from the box's side: only what stands
    /// out of the side below the box's top faces down. Its lowest point is the steepest one, not
    /// the top of the ball, which faces up.
    #[test]
    fn a_ball_standing_out_of_a_boxs_side_is_steepest_at_its_lowest_point() -> Result<()> {
        let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0))?;
        for (radius, offset) in [(4.0, 1.0), (5.0, 2.0), (6.0, 4.0), (7.0, 3.0), (8.0, 5.0), (8.0, 2.0), (9.0, 1.0), (9.0, 6.0)] {
            let ball = sphere(Vec3::new(20.0 - offset, 10.0, 10.0), radius)?;
            let body = boolean(&block, &ball, BoolOp::Union)?.expect("one body");
            let angle = (offset / radius).det_acos();
            steepest_is(&body, 0.0, angle.to_degrees(), 10.0 - radius * angle.det_sin(), &format!("radius {radius}, offset {offset}"))?;
        }
        Ok(())
    }

    /// #41971: a ball at the origin with a flat base is steepest at the base's rim. A whole ball
    /// is still steepest at its bottom, which faces straight down.
    #[test]
    fn a_ball_with_a_flat_base_is_steepest_at_the_bases_rim() -> Result<()> {
        for radius in [4.0, 5.0, 6.0, 7.0, 8.0, 10.0, 12.0, 15.0] {
            let ball = sphere(Vec3::ZERO, radius)?;
            for share in [0.75_f64, 0.9] {
                let base = -share * radius;
                let below = box_solid(Vec3::new(-20.0, -20.0, -20.0), Vec3::new(20.0, 20.0, base))?;
                let body = boolean(&ball, &below, BoolOp::Cut)?.expect("a ball with a flat base");
                steepest_is(&body, base, share.det_asin().to_degrees(), base, &format!("radius {radius}, base at {base}"))?;
            }
            steepest_is(&ball, -radius - 1.0, 90.0, -radius, &format!("whole ball, radius {radius}"))?;
        }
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
        let plate_angle = (1.0 - PLATE_TOLERANCE_MM / outer_radius).det_acos();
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
        let (s, c) = 30.0_f64.to_radians().det_sin_cos();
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

    fn wavy_trimmed_solid(amplitude: f64, ripples: f64, n_spans: usize, circular: bool) -> Result<Body> {
        use solidcraft_kernel::{loft_sheet, split_body_by_sheet_where_it_cuts};

        let block =
            if circular { cylinder(Vec3::new(20.0, 20.0, 0.0), Vec3::Z, 18.0, 20.0)? } else { box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0))? };
        let n_sec = n_spans + 3;
        let mut sections = Vec::new();
        let k = ripples * std::f64::consts::PI / 40.0;
        for iy in 0..n_sec {
            let y = -5.0 + 50.0 * (iy as f64 / (n_sec - 1) as f64);
            let sy = (k * y).det_sin();
            let mut segs = Vec::new();
            let dx = 50.0 / n_spans as f64;
            for ix in 0..n_spans {
                let x0 = -5.0 + dx * ix as f64;
                let x1 = x0 + dx;
                let z0 = 12.0 + amplitude * (k * x0).det_sin() * sy;
                let z1 = 12.0 + amplitude * (k * x1).det_sin() * sy;
                let dz0 = amplitude * k * (k * x0).det_cos() * sy;
                let dz1 = amplitude * k * (k * x1).det_cos() * sy;
                segs.push(Seg2::Cubic {
                    p0: Vec2::new(x0, z0),
                    p1: Vec2::new(x0 + dx / 3.0, z0 + dz0 * dx / 3.0),
                    p2: Vec2::new(x1 - dx / 3.0, z1 - dz1 * dx / 3.0),
                    p3: Vec2::new(x1, z1),
                });
            }
            let plane = Plane { origin: Vec3::new(0.0, y, 0.0), x: Vec3::X, y: Vec3::Z };
            sections.push((plane, segs));
        }
        let sheet = loft_sheet(&sections)?;
        let pieces =
            split_body_by_sheet_where_it_cuts(&block, &sheet, 0)?.ok_or_else(|| KernelError::Failed("wavy sheet did not split the block".into()))?;
        pieces
            .into_iter()
            .min_by(|a, b| a.exact_bounds().unwrap().min.z.total_cmp(&b.exact_bounds().unwrap().min.z))
            .ok_or_else(|| KernelError::Failed("wavy split produced no pieces".into()))
    }

    /// Independent midpoint Riemann sum over the exact trimmed face for cross-checking area
    /// and steepest angle on complex wavy B-spline faces.
    fn reference_trimmed_overhang(body: &Body, face: usize, cut: Cut, grid: usize) -> (f64, f64) {
        body.with_trimmed_face(face, |surface| {
            let [[u0, u1], _] = surface.uv_bounds();
            let du = (u1 - u0) / grid as f64;
            let mut area = 0.0;
            let mut steepest = f64::NEG_INFINITY;
            for iu in 0..grid {
                let u = u0 + (iu as f64 + 0.5) * du;
                let spans = surface.v_spans(u).expect("reference v_spans");
                for [v0, v1] in spans {
                    let dv = (v1 - v0) / grid as f64;
                    for iv in 0..grid {
                        let v = v0 + (iv as f64 + 0.5) * dv;
                        let s = surface.sample([u, v]).expect("reference sample");
                        let angle = cut.angle(s.normal);
                        let height = Vec3::new(s.point[0], s.point[1], s.point[2]).dot(cut.direction);
                        if angle > cut.limit + ANGLE_ROUNDOFF && height - cut.plate_level > PLATE_TOLERANCE_MM {
                            area += s.jacobian * du * dv;
                            steepest = steepest.max(angle.to_degrees());
                        }
                    }
                }
            }
            (area, steepest)
        })
        .unwrap()
        .unwrap()
    }

    #[test]
    fn trimmed_bspline_faces_with_partial_and_multi_ripple_overhangs_are_measured() -> Result<()> {
        let cases = [
            ("steep_6_ripples", 4.0_f64, 6.0_f64, 12usize, 45.0_f64, false),
            ("steep_3_ripples", 8.0, 3.0, 6, 45.0, false),
            ("gentle_low_limit", 3.0, 3.0, 6, 20.0, false),
            ("circular_trim", 8.0, 3.0, 6, 45.0, true),
        ];
        let results: Vec<Result<()>> = std::thread::scope(|scope| {
            let handles: Vec<_> = cases
                .iter()
                .map(|&(label, amplitude, ripples, n_spans, angle_deg, circular)| {
                    std::thread::Builder::new()
                        .stack_size(16 * 1024 * 1024)
                        .spawn_scoped(scope, move || -> Result<()> {
                            let body = wavy_trimmed_solid(amplitude, ripples, n_spans, circular)?;
                            let bounds = body.exact_bounds()?;
                            let spline_face = (0..body.face_count()).find(|&f| face_surface(&body, f).is_none()).expect("trimmed B-spline face");
                            let settings = Settings { direction: Vec3::X, angle_deg, angle_tolerance_deg: 0.0 };
                            let cut = Cut { direction: Vec3::X, limit: angle_deg.to_radians(), plate_level: bounds.min.x };
                            let (report, (ref_area, ref_steepest)) = std::thread::scope(|inner| {
                                let body_ref = &body;
                                let h_ref = std::thread::Builder::new()
                                    .stack_size(16 * 1024 * 1024)
                                    .spawn_scoped(inner, move || reference_trimmed_overhang(body_ref, spline_face, cut, 192))
                                    .unwrap();
                                let report = report_body(body_ref, settings, bounds.min.x);
                                (report, h_ref.join().unwrap())
                            });
                            let report = report?;
                            assert!(report.unchecked_faces.is_empty(), "{label}: unchecked faces {:?}", report.unchecked_faces);
                            let row = report
                                .faces
                                .iter()
                                .find(|r| r.face == spline_face)
                                .unwrap_or_else(|| panic!("{label}: expected B-spline face {spline_face} in {report:?}"));
                            assert!(ref_area > 1.0, "{label}: expected substantial overhang area, got {ref_area}");
                            let rel_err = (row.area_mm2 - ref_area).abs() / ref_area;
                            assert!(rel_err < 0.01, "{label}: area {} vs reference {} (rel err {rel_err})", row.area_mm2, ref_area);
                            assert!(
                                row.steepest_angle_deg + 0.25 >= ref_steepest && row.steepest_angle_deg <= 90.0 + 1e-6,
                                "{label}: steepest {} vs reference {ref_steepest}",
                                row.steepest_angle_deg
                            );
                            Ok(())
                        })
                        .unwrap()
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for res in results {
            res?;
        }
        Ok(())
    }

    #[test]
    fn trimmed_bspline_face_with_unproved_zero_overhang_stays_unchecked() -> Result<()> {
        // When `face_normal_angle_interval` does not rule a trimmed B-spline face out and
        // numerical quadrature measures zero area, keep the face in `unchecked_faces` rather
        // than silently classifying an unproved face as clean. Once the limit exceeds the
        // proved normal bound, the face is cleanly excluded.
        let body = wavy_trimmed_solid(3.0, 3.0, 6, false)?;
        let bounds = body.exact_bounds()?;
        let spline_face = (0..body.face_count()).find(|&f| face_surface(&body, f).is_none()).expect("trimmed B-spline face");
        let iv = body.face_normal_angle_interval(spline_face, Vec3::X)?;
        if let Some([_, high]) = iv {
            let bound_overhang_deg = (high - std::f64::consts::FRAC_PI_2).to_degrees();
            assert!(bound_overhang_deg > 35.5, "expected loose B-spline normal bound, got {bound_overhang_deg}");
            let unproved = report_body(&body, Settings { direction: Vec3::X, angle_deg: 35.5, angle_tolerance_deg: 0.0 }, bounds.min.x)?;
            assert!(unproved.unchecked_faces.contains(&spline_face), "unproved zero-area trimmed B-spline must stay unchecked: {unproved:?}");
            let proved_clean =
                report_body(&body, Settings { direction: Vec3::X, angle_deg: bound_overhang_deg + 1.0, angle_tolerance_deg: 0.0 }, bounds.min.x)?;
            assert!(proved_clean.unchecked_faces.is_empty(), "proved clean B-spline must not be unchecked: {proved_clean:?}");
            assert!(proved_clean.faces.iter().all(|r| r.face != spline_face));
        }
        Ok(())
    }

    #[test]
    fn integrate_v_piece_excludes_non_qualifying_gap_before_cutoff() {
        // Passes on [0.0, 0.2) and (0.4, 0.9), fails on [0.2, 0.4] and [0.9, 1.0].
        let mut eval = |v: f64| -> Option<Eval> {
            let margin = if v < 0.3 {
                0.2 - v
            } else if v < 0.65 {
                v - 0.4
            } else {
                0.9 - v
            };
            Some(Eval { passes: margin > 0.0, jacobian: 1.0, margin })
        };
        let left = (0.0, eval(0.0).unwrap());
        let right = (1.0, eval(1.0).unwrap());
        let area = integrate_v_half(&mut eval, left, right, 1.0, INNER_MAX_REFINEMENTS).unwrap();
        assert!((area - 0.7).abs() < 1e-4, "expected qualifying measure 0.7 (excluding (0.2, 0.4)), got {area}");

        // Direct call to `integrate_v_piece` when the root finder returned 0.9 on [0.0, 0.9].
        let cut = (0.9, Eval { passes: true, jacobian: 1.0, margin: 0.0 });
        let piece = integrate_v_piece(&mut eval, left, cut, 1.0, INNER_MAX_REFINEMENTS).unwrap();
        assert!((piece - 0.7).abs() < 1e-4, "expected piece measure 0.7 (excluding (0.2, 0.4)), got {piece}");
    }

    #[test]
    fn integrate_v_panel_refines_narrow_interior_overhang() {
        // Narrow interior qualifying peak centered at v = 0.3125 (between 0, 0.5, 1.0):
        // all three initial panel points fail, yet quarter-point probing discovers and integrates it.
        let mut bump = |v: f64| -> Option<Eval> {
            let d = (v - 0.3125).abs();
            let margin = 0.06 - d;
            Some(Eval { passes: margin > 0.0, jacobian: 1.0, margin })
        };
        let (b0, b1, b2) = (bump(0.0).unwrap(), bump(0.5).unwrap(), bump(1.0).unwrap());
        let area = integrate_v_panel(&mut bump, (0.0, b0), (0.5, b1), (1.0, b2), 1.0, INNER_MAX_REFINEMENTS).unwrap();
        assert!((area - 0.12).abs() < 1e-3, "expected interior bump measure 0.12, got {area}");
    }
}
