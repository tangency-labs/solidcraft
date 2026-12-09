//! Overhang measurements from a body's trimmed CAD surfaces.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use solidcraft_kernel::{Body, FaceSurface, KernelError, Result, face_surface};
use solidcraft_kernel_api::TrimmedFace;
use solidcraft_math::{Vec3, Vec3Geom};

/// The contact band, in mm, used when excluding the build plate.
const PLATE_TOLERANCE_MM: f64 = 1e-4;
/// Roundoff at an exact angle limit, separate from the requested allowance.
const ANGLE_ROUNDOFF: f64 = 32.0 * f64::EPSILON;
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
    // A full cylinder may have no proved normal cone, yet all its normals are perpendicular
    // to its axis. The acute tilt of the axis from the build direction bounds the overhang.
    if plane.is_none()
        && let Some(FaceSurface::Cylinder { axis, .. }) = face_surface(body, face)
    {
        let axis = axis.vec();
        let tilt = axis.cross(cut.direction).len().atan2(axis.dot(cut.direction).abs());
        if tilt <= cut.limit + ANGLE_ROUNDOFF {
            return Ok(None);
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
    let measurement = body.with_trimmed_face(face, |surface| -> Measured {
        let mut samples = Samples::default();
        let area = if let Some(area) = full_area {
            let [[u0, u1], _] = surface.uv_bounds();
            for i in 0..PANELS {
                let fraction = (i as f64 + 0.5) / PANELS as f64;
                let u = u0 + (u1 - u0) * fraction;
                let Some(spans) = surface.v_spans(u) else { return Measured::Failed };
                for [v0, v1] in spans {
                    if samples.eval(surface, cut, [u, v0.midpoint(v1)]).is_none() {
                        return Measured::Failed;
                    }
                }
                if samples.lowest.is_some() {
                    break;
                }
            }
            area
        } else {
            let [[u0, u1], _] = surface.uv_bounds();
            let Some(area) = integrate_u(u0, u1, &mut samples, |samples, u| {
                let u = inside(u, u0, u1);
                let mut line_area = 0.0;
                let mut line_max_margin = f64::NEG_INFINITY;
                for [v0, v1] in surface.v_spans(u)? {
                    let (span_area, span_max_margin) = integrate_v_span(surface, cut, samples, u, v0, v1)?;
                    line_area += span_area;
                    line_max_margin = line_max_margin.max(span_max_margin);
                }
                Some((line_area, line_max_margin))
            }) else {
                return Measured::Failed;
            };
            area
        };
        if !area.is_finite() || area < 0.0 {
            return Measured::Failed;
        }
        if full_area.is_none()
            && let Some(boundary) = surface.boundary_samples(PANELS as u16)
        {
            for uv in boundary {
                let _ = samples.eval(surface, cut, uv);
            }
        }
        if area == 0.0 {
            // Every sample and span succeeded with zero overhang area; accept as clean only
            // when no boundary point qualified and no zero region stayed unresolved near the
            // overhang or plate cutoff.
            return if samples.steepest.is_none() && !samples.unresolved_zero { Measured::None } else { Measured::Failed };
        }
        let (Some(mut steepest), Some(mut lowest)) = (samples.steepest, samples.lowest) else {
            return Measured::Failed;
        };
        if full_area.is_none() {
            steepest = refine(surface, cut, steepest, |s| s.angle);
            lowest = refine(surface, cut, lowest, |s| -s.height);
        }
        Measured::Overhang(FaceReport {
            face,
            area_mm2: area,
            steepest_angle_deg: steepest.angle.to_degrees(),
            steepest_point_mm: steepest.point,
            lowest_point_mm: lowest.point,
        })
    });
    match measurement {
        Ok(Some(Measured::Overhang(row))) => Ok(Some(row)),
        Ok(Some(Measured::None)) => Ok(None),
        _ => Err(()),
    }
}

enum Measured {
    Overhang(FaceReport),
    None,
    Failed,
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
        let angle = cut.angle(value.normal);
        let p = value.point;
        let height = Vec3::new(p[0], p[1], p[2]).dot(cut.direction);
        let angle_margin = angle - (cut.limit + ANGLE_ROUNDOFF);
        let height_margin = (height - cut.plate_level) - PLATE_TOLERANCE_MM;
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
    unresolved_zero: bool,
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
    margins: [f64; 5],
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
    f: &mut impl FnMut(&mut Samples, f64) -> Option<(f64, f64)>,
    left: (f64, f64, f64),
    middle: (f64, f64),
    right: (f64, f64, f64),
    estimate: f64,
    depth: u8,
) -> Option<UPanel> {
    let center_u = left.0.midpoint(right.0);
    let center = (center_u, middle.0);
    let (ml, ml_m) = f(samples, left.0.midpoint(center_u))?;
    let (mr, mr_m) = f(samples, center_u.midpoint(right.0))?;
    let al = simpson((left.0, left.1), ml, center);
    let ar = simpson(center, mr, (right.0, right.1));
    let err = ((al + ar) - estimate).abs();
    if !(al.is_finite() && ar.is_finite() && err.is_finite()) {
        return None;
    }
    Some(UPanel {
        left: (left.0, left.1),
        center,
        right: (right.0, right.1),
        ml,
        mr,
        margins: [left.2, ml_m, middle.1, mr_m, right.2],
        al,
        ar,
        err,
        depth,
    })
}

/// Best-first adaptive Simpson integration along `u`: always splits the panel with the
/// largest error estimate first so every region of a multi-ripple trimmed face converges
/// together instead of exhausting the sample budget on the first discontinuity.
fn integrate_u(lo: f64, hi: f64, samples: &mut Samples, mut f: impl FnMut(&mut Samples, f64) -> Option<(f64, f64)>) -> Option<f64> {
    if !(lo.is_finite() && hi.is_finite()) {
        return None;
    }
    if hi <= lo {
        return Some(0.0);
    }
    let mut heap = BinaryHeap::with_capacity(U_PANELS * 2);
    let mut suspicious_zero = Vec::new();
    let (l0, m0) = f(samples, lo)?;
    let mut left = (lo, l0, m0);
    let mut total_area = 0.0;
    let mut total_err = 0.0;
    for n in 1..=U_PANELS {
        let x = lo + (hi - lo) * (n as f64 / U_PANELS as f64);
        let (rx, rm) = f(samples, x)?;
        let right = (x, rx, rm);
        let middle = f(samples, left.0.midpoint(right.0))?;
        let estimate = simpson((left.0, left.1), middle.0, (right.0, right.1));
        let panel = eval_u_panel(samples, &mut f, left, middle, right, estimate, OUTER_MAX_REFINEMENTS)?;
        total_area += panel.al + panel.ar;
        total_err += panel.err;
        if panel.err > 0.0 && panel.depth > 0 {
            heap.push(panel);
        } else if panel.al + panel.ar == 0.0 && non_qualifying_may_cross(&panel.margins) {
            suspicious_zero.push(panel);
        }
        left = right;
    }
    // If the initial coarse `u` sweep measured zero area while some `u` panel's margins
    // approached the cutoff, refine those suspicious panels (up to 3 levels) so a narrow
    // interior qualifying island is either discovered or left marked unresolved.
    let mut zero_refine_depth = 0_u8;
    while total_area == 0.0 && !suspicious_zero.is_empty() && zero_refine_depth < 3 {
        let batch = std::mem::take(&mut suspicious_zero);
        for panel in batch {
            if samples.area_samples >= SOFT_AREA_SAMPLES {
                samples.unresolved_zero = true;
                break;
            }
            let next_depth = panel.depth.saturating_sub(1);
            let left_child = eval_u_panel(
                samples,
                &mut f,
                (panel.left.0, panel.left.1, panel.margins[0]),
                (panel.ml, panel.margins[1]),
                (panel.center.0, panel.center.1, panel.margins[2]),
                panel.al,
                next_depth,
            )?;
            let right_child = eval_u_panel(
                samples,
                &mut f,
                (panel.center.0, panel.center.1, panel.margins[2]),
                (panel.mr, panel.margins[3]),
                (panel.right.0, panel.right.1, panel.margins[4]),
                panel.ar,
                next_depth,
            )?;
            for child in [left_child, right_child] {
                total_area += child.al + child.ar;
                total_err += child.err;
                if child.err > 0.0 && child.depth > 0 {
                    heap.push(child);
                } else if child.al + child.ar == 0.0 && non_qualifying_may_cross(&child.margins) {
                    suspicious_zero.push(child);
                }
            }
        }
        zero_refine_depth += 1;
    }
    if total_area == 0.0 && !suspicious_zero.is_empty() {
        samples.unresolved_zero = true;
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
        let left_child = eval_u_panel(
            samples,
            &mut f,
            (panel.left.0, panel.left.1, panel.margins[0]),
            (panel.ml, panel.margins[1]),
            (panel.center.0, panel.center.1, panel.margins[2]),
            panel.al,
            next_depth,
        )?;
        let right_child = eval_u_panel(
            samples,
            &mut f,
            (panel.center.0, panel.center.1, panel.margins[2]),
            (panel.mr, panel.margins[3]),
            (panel.right.0, panel.right.1, panel.margins[4]),
            panel.ar,
            next_depth,
        )?;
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
/// interior quadratic peak reaching (or within tolerance of) zero, indicating that an
/// interior qualifying region cannot be ruled out without further subdivision.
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

/// Integrate the qualifying surface Jacobian along one trimmed iso-`u` span `[v0, v1]`,
/// returning `(line_area, max_margin_seen)`.
///
/// Panels that straddle the overhang or plate cutoff split at the root of `Eval::margin`
/// via bracketed secant/bisection so adaptive Simpson only integrates smooth pieces.
fn integrate_v_span(surface: &dyn TrimmedFace, cut: Cut, samples: &mut Samples, u: f64, v0: f64, v1: f64) -> Option<(f64, f64)> {
    if !(v0.is_finite() && v1.is_finite()) {
        return None;
    }
    if v1 <= v0 {
        return Some((0.0, f64::NEG_INFINITY));
    }
    let span = v1 - v0;
    let mut max_margin = f64::NEG_INFINITY;
    let mut unresolved = false;
    let mut eval_at = |v: f64| -> Option<Eval> {
        let eval = samples.eval(surface, cut, [u, inside(v, v0, v1)])?;
        max_margin = max_margin.max(eval.margin);
        Some(eval)
    };
    let mut left = (v0, eval_at(v0)?);
    let mut area = 0.0;
    for n in 1..=V_PANELS {
        let v = v0 + span * (n as f64 / V_PANELS as f64);
        let right = (v, eval_at(v)?);
        let mid_v = left.0.midpoint(right.0);
        let middle = (mid_v, eval_at(mid_v)?);
        area += integrate_v_panel(&mut eval_at, left, middle, right, span, INNER_MAX_REFINEMENTS, &mut unresolved)?;
        left = right;
    }
    samples.unresolved_zero |= unresolved;
    Some((area, max_margin))
}

fn integrate_v_panel(
    eval_at: &mut impl FnMut(f64) -> Option<Eval>,
    left: (f64, Eval),
    middle: (f64, Eval),
    right: (f64, Eval),
    span: f64,
    depth: u8,
    unresolved_zero: &mut bool,
) -> Option<f64> {
    match (left.1.passes, middle.1.passes, right.1.passes) {
        (false, false, false) => {
            if depth < INNER_MAX_REFINEMENTS && !non_qualifying_may_cross(&[left.1.margin, middle.1.margin, right.1.margin]) {
                return Some(0.0);
            }
            let ml_v = left.0.midpoint(middle.0);
            let mr_v = middle.0.midpoint(right.0);
            let ml = (ml_v, eval_at(ml_v)?);
            let mr = (mr_v, eval_at(mr_v)?);
            if ml.1.passes || mr.1.passes {
                if depth == 0 {
                    *unresolved_zero = true;
                    return Some(0.0);
                }
                let a = integrate_v_panel(eval_at, left, ml, middle, span, depth - 1, unresolved_zero)?;
                let b = integrate_v_panel(eval_at, middle, mr, right, span, depth - 1, unresolved_zero)?;
                return Some(a + b);
            }
            if non_qualifying_may_cross(&[left.1.margin, ml.1.margin, middle.1.margin, mr.1.margin, right.1.margin]) {
                if depth == 0 {
                    *unresolved_zero = true;
                    return Some(0.0);
                }
                let a = integrate_v_panel(eval_at, left, ml, middle, span, depth - 1, unresolved_zero)?;
                let b = integrate_v_panel(eval_at, middle, mr, right, span, depth - 1, unresolved_zero)?;
                return Some(a + b);
            }
            Some(0.0)
        }
        (true, true, true) => {
            let estimate = simpson((left.0, left.1.jacobian), middle.1.jacobian, (right.0, right.1.jacobian));
            refine_v_smooth(eval_at, left, middle, right, estimate, span, depth, unresolved_zero)
        }
        _ => {
            let a = integrate_v_half(eval_at, left, middle, span, depth, unresolved_zero)?;
            let b = integrate_v_half(eval_at, middle, right, span, depth, unresolved_zero)?;
            Some(a + b)
        }
    }
}

fn integrate_v_half(
    eval_at: &mut impl FnMut(f64) -> Option<Eval>,
    left: (f64, Eval),
    right: (f64, Eval),
    span: f64,
    depth: u8,
    unresolved_zero: &mut bool,
) -> Option<f64> {
    match (left.1.passes, right.1.passes) {
        (false, false) => Some(0.0),
        (true, true) => {
            let mid_v = left.0.midpoint(right.0);
            let mid = (mid_v, eval_at(mid_v)?);
            if mid.1.passes {
                let estimate = simpson((left.0, left.1.jacobian), mid.1.jacobian, (right.0, right.1.jacobian));
                if depth == 0 { Some(estimate) } else { refine_v_smooth(eval_at, left, mid, right, estimate, span, depth - 1, unresolved_zero) }
            } else if depth == 0 {
                Some(0.0)
            } else {
                Some(
                    integrate_v_half(eval_at, left, mid, span, depth - 1, unresolved_zero)?
                        + integrate_v_half(eval_at, mid, right, span, depth - 1, unresolved_zero)?,
                )
            }
        }
        (true, false) => {
            let cut_pt = find_v_crossing(eval_at, left, right, span)?;
            let cut_qual = (cut_pt.0, Eval { passes: true, ..cut_pt.1 });
            let mut area = integrate_v_piece(eval_at, left, cut_qual, span, depth, unresolved_zero)?;
            if depth > 0 && right.0 - cut_pt.0 > span * 1e-9 {
                let tail_mid_v = cut_pt.0.midpoint(right.0);
                let tail_mid = (tail_mid_v, eval_at(tail_mid_v)?);
                if tail_mid.1.passes {
                    let cut_fail = (cut_pt.0, Eval { passes: false, ..cut_pt.1 });
                    area += integrate_v_panel(eval_at, cut_fail, tail_mid, right, span, depth - 1, unresolved_zero)?;
                }
            }
            Some(area)
        }
        (false, true) => {
            let cut_pt = find_v_crossing(eval_at, left, right, span)?;
            let cut_qual = (cut_pt.0, Eval { passes: true, ..cut_pt.1 });
            let mut area = integrate_v_piece(eval_at, cut_qual, right, span, depth, unresolved_zero)?;
            if depth > 0 && cut_pt.0 - left.0 > span * 1e-9 {
                let lead_mid_v = left.0.midpoint(cut_pt.0);
                let lead_mid = (lead_mid_v, eval_at(lead_mid_v)?);
                if lead_mid.1.passes {
                    let cut_fail = (cut_pt.0, Eval { passes: false, ..cut_pt.1 });
                    area += integrate_v_panel(eval_at, left, lead_mid, cut_fail, span, depth - 1, unresolved_zero)?;
                }
            }
            Some(area)
        }
    }
}

/// Integrate a nominally qualifying sub-segment `[left, right]` bounded on one side by a
/// cutoff root (passed with `passes = true` so its Jacobian is preserved). If any interior
/// sample fails, subdivide so only qualifying sub-intervals contribute.
fn integrate_v_piece(
    eval_at: &mut impl FnMut(f64) -> Option<Eval>,
    left: (f64, Eval),
    right: (f64, Eval),
    span: f64,
    depth: u8,
    unresolved_zero: &mut bool,
) -> Option<f64> {
    if right.0 <= left.0 {
        return Some(0.0);
    }
    let mid_v = left.0.midpoint(right.0);
    let mid = (mid_v, eval_at(mid_v)?);
    if !mid.1.passes {
        if depth == 0 {
            return Some(0.0);
        }
        return Some(
            integrate_v_half(eval_at, left, mid, span, depth - 1, unresolved_zero)?
                + integrate_v_half(eval_at, mid, right, span, depth - 1, unresolved_zero)?,
        );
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
    let a = integrate_v_panel(eval_at, left, ml, mid, span, depth - 1, unresolved_zero)?;
    let b = integrate_v_panel(eval_at, mid, mr, right, span, depth - 1, unresolved_zero)?;
    Some(a + b)
}

#[allow(clippy::too_many_arguments)]
fn refine_v_smooth(
    eval_at: &mut impl FnMut(f64) -> Option<Eval>,
    left: (f64, Eval),
    middle: (f64, Eval),
    right: (f64, Eval),
    estimate: f64,
    span: f64,
    depth: u8,
    unresolved_zero: &mut bool,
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
        let a = integrate_v_panel(eval_at, left, ml, middle, span, depth - 1, unresolved_zero)?;
        let b = integrate_v_panel(eval_at, middle, mr, right, span, depth - 1, unresolved_zero)?;
        return Some(a + b);
    }
    let al = simpson((left.0, left.1.jacobian), ml.1.jacobian, (middle.0, middle.1.jacobian));
    let ar = simpson((middle.0, middle.1.jacobian), mr.1.jacobian, (right.0, right.1.jacobian));
    let refined = al + ar;
    if depth == 0 || (refined - estimate).abs() <= 1e-10 + 1e-5 * refined.abs() {
        return Some(refined);
    }
    Some(
        refine_v_smooth(eval_at, left, ml, middle, al, span, depth - 1, unresolved_zero)?
            + refine_v_smooth(eval_at, middle, mr, right, ar, span, depth - 1, unresolved_zero)?,
    )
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

    fn wavy_trimmed_solid(amplitude: f64, ripples: f64, n_spans: usize, circular: bool) -> Result<Body> {
        use solidcraft_kernel::{loft_sheet, split_body_by_sheet_where_it_cuts};

        let block =
            if circular { cylinder(Vec3::new(20.0, 20.0, 0.0), Vec3::Z, 18.0, 20.0)? } else { box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 20.0))? };
        let n_sec = n_spans + 3;
        let mut sections = Vec::new();
        let k = ripples * std::f64::consts::PI / 40.0;
        for iy in 0..n_sec {
            let y = -5.0 + 50.0 * (iy as f64 / (n_sec - 1) as f64);
            let sy = (k * y).sin();
            let mut segs = Vec::new();
            let dx = 50.0 / n_spans as f64;
            for ix in 0..n_spans {
                let x0 = -5.0 + dx * ix as f64;
                let x1 = x0 + dx;
                let z0 = 12.0 + amplitude * (k * x0).sin() * sy;
                let z1 = 12.0 + amplitude * (k * x1).sin() * sy;
                let dz0 = amplitude * k * (k * x0).cos() * sy;
                let dz1 = amplitude * k * (k * x1).cos() * sy;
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
        for (label, amplitude, ripples, n_spans, angle_deg, circular) in [
            ("steep_3_ripples", 8.0_f64, 3.0_f64, 6usize, 45.0_f64, false),
            ("steep_6_ripples", 4.0, 6.0, 12, 45.0, false),
            ("gentle_low_limit", 3.0, 3.0, 6, 20.0, false),
            ("circular_trim", 8.0, 3.0, 6, 45.0, true),
        ] {
            let body = wavy_trimmed_solid(amplitude, ripples, n_spans, circular)?;
            let bounds = body.exact_bounds()?;
            let settings = Settings { direction: Vec3::X, angle_deg, angle_tolerance_deg: 0.0 };
            let report = report_body(&body, settings, bounds.min.x)?;
            assert!(report.unchecked_faces.is_empty(), "{label}: unchecked faces {:?}", report.unchecked_faces);
            let spline_face = (0..body.face_count()).find(|&f| face_surface(&body, f).is_none()).expect("trimmed B-spline face");
            let row = report
                .faces
                .iter()
                .find(|r| r.face == spline_face)
                .unwrap_or_else(|| panic!("{label}: expected B-spline face {spline_face} in {report:?}"));
            let cut = Cut { direction: Vec3::X, limit: angle_deg.to_radians(), plate_level: bounds.min.x };
            let (ref_area, ref_steepest) = reference_trimmed_overhang(&body, spline_face, cut, 192);
            assert!(ref_area > 1.0, "{label}: expected substantial overhang area, got {ref_area}");
            let rel_err = (row.area_mm2 - ref_area).abs() / ref_area;
            assert!(rel_err < 0.01, "{label}: area {} vs reference {} (rel err {rel_err})", row.area_mm2, ref_area);
            assert!(
                row.steepest_angle_deg + 0.25 >= ref_steepest && row.steepest_angle_deg <= 90.0 + 1e-6,
                "{label}: steepest {} vs reference {ref_steepest}",
                row.steepest_angle_deg
            );
        }
        Ok(())
    }

    #[test]
    fn trimmed_bspline_face_without_overhang_is_not_marked_unchecked() -> Result<()> {
        // A trimmed wavy B-spline face whose control-net normal cone can exceed a limit just
        // above its true steepest slope (about 34.7° in +X), so the face reaches trimmed-face
        // integration and measures zero overhang rather than failing as unchecked.
        let body = wavy_trimmed_solid(3.0, 3.0, 6, false)?;
        let bounds = body.exact_bounds()?;
        let spline_face = (0..body.face_count()).find(|&f| face_surface(&body, f).is_none()).expect("trimmed B-spline face");
        let iv = body.face_normal_angle_interval(spline_face, Vec3::X)?;
        // Pick a limit strictly above the true maximum (~34.7°) yet below the proved upper
        // bound (if one exists) so `report_face` actually enters `with_trimmed_face`.
        let limit_deg = match iv {
            Some([_, high]) => {
                let bound_overhang_deg = (high - std::f64::consts::FRAC_PI_2).to_degrees();
                assert!(bound_overhang_deg > 35.5, "expected loose B-spline normal bound, got {bound_overhang_deg}");
                35.5
            }
            None => 45.0,
        };
        let report = report_body(&body, Settings { direction: Vec3::X, angle_deg: limit_deg, angle_tolerance_deg: 0.0 }, bounds.min.x)?;
        assert!(report.unchecked_faces.is_empty(), "clean trimmed B-spline must not be unchecked: {report:?}");
        assert!(report.faces.iter().all(|r| r.face != spline_face), "clean trimmed B-spline must report no overhang: {report:?}");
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
        let mut unresolved = false;
        let area = integrate_v_half(&mut eval, left, right, 1.0, INNER_MAX_REFINEMENTS, &mut unresolved).unwrap();
        assert!((area - 0.7).abs() < 1e-4, "expected qualifying measure 0.7 (excluding (0.2, 0.4)), got {area}");

        // Direct call to `integrate_v_piece` when the root finder returned 0.9 on [0.0, 0.9].
        let cut = (0.9, Eval { passes: true, jacobian: 1.0, margin: 0.0 });
        let piece = integrate_v_piece(&mut eval, left, cut, 1.0, INNER_MAX_REFINEMENTS, &mut unresolved).unwrap();
        assert!((piece - 0.7).abs() < 1e-4, "expected piece measure 0.7 (excluding (0.2, 0.4)), got {piece}");
    }

    #[test]
    fn integrate_v_panel_refines_narrow_interior_overhang_and_flags_unresolved() {
        // Narrow interior qualifying peak centered at v = 0.3125 (between 0, 0.5, 1.0):
        // all three initial panel points fail, yet subdivision discovers and integrates it.
        let mut bump = |v: f64| -> Option<Eval> {
            let d = (v - 0.3125).abs();
            let margin = 0.06 - d;
            Some(Eval { passes: margin > 0.0, jacobian: 1.0, margin })
        };
        let mut unresolved = false;
        let (b0, b1, b2) = (bump(0.0).unwrap(), bump(0.5).unwrap(), bump(1.0).unwrap());
        let area = integrate_v_panel(&mut bump, (0.0, b0), (0.5, b1), (1.0, b2), 1.0, INNER_MAX_REFINEMENTS, &mut unresolved).unwrap();
        assert!((area - 0.12).abs() < 1e-3, "expected interior bump measure 0.12, got {area}");

        // Margin that grazes zero without crossing at depth 0 stays flagged unresolved so a
        // zero area cannot be silently classified as clean.
        let mut grazing = |v: f64| -> Option<Eval> {
            let margin = -1e-6 - (v - 0.5).powi(2);
            Some(Eval { passes: false, jacobian: 1.0, margin })
        };
        let mut unresolved_graze = false;
        let (g0, g1, g2) = (grazing(0.0).unwrap(), grazing(0.5).unwrap(), grazing(1.0).unwrap());
        let zero = integrate_v_panel(&mut grazing, (0.0, g0), (0.5, g1), (1.0, g2), 1.0, 0, &mut unresolved_graze).unwrap();
        assert_eq!(zero, 0.0);
        assert!(unresolved_graze, "grazing zero-area panel at depth 0 must be marked unresolved");
    }
}
