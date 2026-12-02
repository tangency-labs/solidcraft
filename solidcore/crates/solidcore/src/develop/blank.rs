//! The blank's own size and alignment in a sheet's flat frame: its length and width along its own
//! axes (`length >= width`), the counter-clockwise turn in degrees `[0, 360)` (kept to 0.01°) that
//! brings its length horizontal, and whether those axes came from its bend lines or from the
//! minimum-area enclosing rectangle of its outer contour.
//!
//! Not upstream (SolidCraft's flat-pattern blank measurement, #25204, placed in the kernel so the
//! layers above compute no geometry, docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion. Every span along a candidate axis is
//! read off the regions' own curves (`Region2::extent_along` to [`REACH`], covering lines, circular
//! arcs, conics and Béziers).

use super::plane::{from_angle, Planar, X};
use super::seg::SegMeasure;
use crate::math::Vec2;
use crate::prism::profile::{Region2, Seg2};
use std::f64::consts::FRAC_PI_2;

/// How closely (mm) a region's reach along a candidate axis is measured (`Region2::extent_along`).
const REACH: f64 = 1e-9;

/// Chord tolerance (mm) used only to sample curved outer segments when building the convex hull
/// that seeds candidate directions for `BlankAxes::MinArea`; every candidate's actual width and
/// length are measured off the exact curves by [`Region2::extent_along`].
const HULL_TOL: f64 = 1e-2;

/// Uniform angular samples across `[0, π/2)` used when any outer segment is curved so every smooth
/// local minimum of the enclosing rectangle's area is bracketed within `±1°` before golden-section
/// refinement.
const CURVE_GRID_STEPS: usize = 90;

/// Angular bracket width (radians) at which golden-section refinement stops (`1e-7 rad ≈ 5.7e-6°`,
/// well inside the `0.01°` reported precision of [`BlankBounds::angle_deg`]).
const REFINE_ANGLE_TOL: f64 = 1e-7;

/// Maximum golden-section steps per bracket (hard cap; `0.618^48 * (π/45) < 7e-12`).
const MAX_REFINE_STEPS: usize = 48;

/// Reciprocal golden ratio `(√5 - 1) / 2` for golden-section search.
const INV_PHI: f64 = 0.618_033_988_749_894_9;

/// Sine/cosine tolerance below which two bend directions share the same orthogonal frame.
const BEND_AXIS_TOL: f64 = 1e-6;

/// Sine/cosine tolerance below which two candidate directions share the same orthogonal frame.
const DIR_DEDUP_TOL: f64 = 1e-9;

/// Relative tolerance below which two orthogonal spans are treated as equal (a square blank),
/// picking the axis closest to horizontal.
const SQUARE_REL_TOL: f64 = 1e-6;

/// Relative tolerance below which two candidate areas are treated as equal, breaking ties by
/// bend length (for bends) and smaller turn to horizontal.
const AREA_REL_TOL: f64 = 1e-7;

/// How the blank's own axes were chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlankAxes {
    /// Aligned to the flat's bend lines.
    Bends,
    /// Minimum-area enclosing rectangle around the flat's outer contours (used when there are no
    /// bend lines).
    MinArea,
}

/// The blank's own length, width and horizontal-alignment angle in the flat frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlankBounds {
    /// Length along the blank's longer own axis (mm), `length >= width >= 0`.
    pub length: f64,
    /// Width along the blank's shorter own axis (mm).
    pub width: f64,
    /// Counter-clockwise turn in degrees `[0, 360)`, kept to 0.01°, that brings the blank's length
    /// axis horizontal.
    pub angle_deg: f64,
    /// How the axes were chosen.
    pub axes: BlankAxes,
}

/// Compute the blank's own length, width and horizontal-alignment angle from the flat pattern's
/// outer `regions` and `bends` (each bend's `[start, end]` line in the flat frame).
///
/// Returns `None` if `regions` is empty or any region's extent cannot be measured.
#[must_use]
pub fn blank_bounds(regions: &[Region2], bends: &[[Vec2; 2]]) -> Option<BlankBounds> {
    if regions.is_empty() {
        return None;
    }

    let bend_frames = collect_bend_frames(bends);
    if !bend_frames.is_empty() {
        return best_frame(regions, &bend_frames, BlankAxes::Bends);
    }

    let has_curves = regions
        .iter()
        .any(|r| r.outer.segs.iter().any(|s| !matches!(s, Seg2::Line { .. })));
    let min_area_frames = collect_min_area_frames(regions, has_curves);
    if has_curves {
        best_curved_frame(regions, &min_area_frames)
    } else {
        best_frame(regions, &min_area_frames, BlankAxes::MinArea)
    }
}

/// Unique orthogonal bend frames `(unit_dir, total_bend_length)` deduplicated modulo 90°.
fn collect_bend_frames(bends: &[[Vec2; 2]]) -> Vec<(Vec2, f64)> {
    let mut frames: Vec<(Vec2, f64)> = Vec::new();
    for &[a, b] in bends {
        let delta = b - a;
        let len = delta.len();
        let Some(dir) = delta.normalized() else {
            continue;
        };
        if let Some((_, total)) = frames
            .iter_mut()
            .find(|(u, _)| u.cross(dir).abs() < BEND_AXIS_TOL || u.dot(dir).abs() < BEND_AXIS_TOL)
        {
            *total += len;
        } else {
            frames.push((dir, len));
        }
    }
    frames
}

/// Unique candidate orthogonal frames `(unit_dir, weight)` for the minimum-area enclosing
/// rectangle: starts with the flat's own X axis, every straight outer segment direction, every
/// edge direction of the outer contours' convex hull, and (when any outer segment is curved) a
/// uniform grid across `[0, π/2)` so smooth minima are tightly bracketed before refinement.
fn collect_min_area_frames(regions: &[Region2], has_curves: bool) -> Vec<(Vec2, f64)> {
    let mut dirs: Vec<Vec2> = vec![X];
    let mut pts: Vec<Vec2> = Vec::new();

    for r in regions {
        for seg in &r.outer.segs {
            match *seg {
                Seg2::Line { a, b } => {
                    if a.is_finite() {
                        pts.push(a);
                    }
                    if b.is_finite() {
                        pts.push(b);
                    }
                    if let Some(d) = (b - a).normalized() {
                        push_unique_dir(&mut dirs, d);
                    }
                }
                _ => {
                    for p in seg.polyline(HULL_TOL) {
                        if p.is_finite() {
                            pts.push(p);
                        }
                    }
                }
            }
        }
    }

    let hull = convex_hull(pts);
    if hull.len() >= 2 {
        for pair in hull.windows(2) {
            if let [a, b] = *pair {
                if let Some(d) = (b - a).normalized() {
                    push_unique_dir(&mut dirs, d);
                }
            }
        }
        if let (Some(&last), Some(&first)) = (hull.last(), hull.first()) {
            if let Some(d) = (first - last).normalized() {
                push_unique_dir(&mut dirs, d);
            }
        }
    }

    if has_curves {
        let step = FRAC_PI_2 / CURVE_GRID_STEPS as f64;
        for i in 1..CURVE_GRID_STEPS {
            push_unique_dir(&mut dirs, from_angle(step * i as f64));
        }
    }

    dirs.into_iter().map(|d| (d, 0.0)).collect()
}

fn push_unique_dir(dirs: &mut Vec<Vec2>, d: Vec2) {
    if !dirs
        .iter()
        .any(|u| u.cross(d).abs() < DIR_DEDUP_TOL || u.dot(d).abs() < DIR_DEDUP_TOL)
    {
        dirs.push(d);
    }
}

/// Iterative Andrew's monotone-chain 2D convex hull (counter-clockwise, no duplicate endpoints).
fn convex_hull(mut pts: Vec<Vec2>) -> Vec<Vec2> {
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    pts.dedup_by(|a, b| a.x == b.x && a.y == b.y);
    if pts.len() <= 2 {
        return pts;
    }

    let mut lower: Vec<Vec2> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 {
            let Some(&o) = lower.get(lower.len() - 2) else {
                break;
            };
            let Some(&a) = lower.last() else {
                break;
            };
            if (a - o).cross(p - o) <= 0.0 {
                lower.pop();
            } else {
                break;
            }
        }
        lower.push(p);
    }

    let mut upper: Vec<Vec2> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 {
            let Some(&o) = upper.get(upper.len() - 2) else {
                break;
            };
            let Some(&a) = upper.last() else {
                break;
            };
            if (a - o).cross(p - o) <= 0.0 {
                upper.pop();
            } else {
                break;
            }
        }
        upper.push(p);
    }

    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Exact span `max(u · p) - min(u · p)` across all regions' outer loops along unit direction `u`.
fn regions_span(regions: &[Region2], u: Vec2) -> Option<f64> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for r in regions {
        let (l, h) = r.extent_along(u, REACH)?;
        lo = lo.min(l);
        hi = hi.max(h);
    }
    (lo.is_finite() && hi.is_finite()).then(|| (hi - lo).max(0.0))
}

/// Counter-clockwise turn in degrees `[0, 360)` (kept to 0.01°) that brings unoriented axis `d`
/// horizontal, taking the smaller turn (at most 90°).
fn turn_to_horizontal_deg(d: Vec2) -> f64 {
    let raw = d.angle().to_degrees().rem_euclid(180.0);
    let turn = if raw < 90.0 {
        (-raw).rem_euclid(360.0)
    } else {
        180.0 - raw
    };
    kept_turn_deg(turn)
}

/// Kept to 0.01° in `[0, 360)`, collapsing values that round to 0° or 360° to `0.0`.
fn kept_turn_deg(deg: f64) -> f64 {
    let mut a = deg.rem_euclid(360.0);
    a = (a * 100.0).round() / 100.0;
    if a >= 360.0 || a == 0.0 {
        0.0
    } else {
        a
    }
}

/// Distance of a turn in `[0, 360)` from 0° (at most 180°).
fn turn_magnitude(deg: f64) -> f64 {
    deg.min(360.0 - deg)
}

/// Choose the better angle between two orthogonal axes when a blank is square (`length ≈ width`):
/// smaller turn from horizontal first, then smaller positive CCW angle.
fn prefer_turn(a: f64, b: f64) -> f64 {
    let (ma, mb) = (turn_magnitude(a), turn_magnitude(b));
    if (ma - mb).abs() > 1e-6 {
        if ma < mb {
            a
        } else {
            b
        }
    } else if a <= b {
        a
    } else {
        b
    }
}

#[derive(Clone, Copy)]
struct Evaluated {
    length: f64,
    width: f64,
    area: f64,
    angle_deg: f64,
    weight: f64,
}

fn evaluate_frame(regions: &[Region2], u: Vec2, weight: f64) -> Option<Evaluated> {
    let v = u.perp();
    let su = regions_span(regions, u)?;
    let sv = regions_span(regions, v)?;
    let tol = SQUARE_REL_TOL * su.max(sv).max(1.0);
    let (length, width, angle_deg) = if su > sv + tol {
        (su, sv, turn_to_horizontal_deg(u))
    } else if sv > su + tol {
        (sv, su, turn_to_horizontal_deg(v))
    } else {
        let au = turn_to_horizontal_deg(u);
        let av = turn_to_horizontal_deg(v);
        (su.max(sv), su.min(sv), prefer_turn(au, av))
    };
    Some(Evaluated {
        length,
        width,
        area: length * width,
        angle_deg,
        weight,
    })
}

fn is_better(cand: &Evaluated, cur: &Evaluated) -> bool {
    let area_tol = AREA_REL_TOL * cur.area.max(1.0);
    if cand.area + area_tol < cur.area {
        true
    } else if (cand.area - cur.area).abs() <= area_tol {
        if (cand.weight - cur.weight).abs() > 1e-6 {
            cand.weight > cur.weight
        } else {
            let (mc, mb) = (
                turn_magnitude(cand.angle_deg),
                turn_magnitude(cur.angle_deg),
            );
            if (mc - mb).abs() > 1e-6 {
                mc < mb
            } else {
                cand.angle_deg < cur.angle_deg
            }
        }
    } else {
        false
    }
}

fn best_frame(regions: &[Region2], frames: &[(Vec2, f64)], axes: BlankAxes) -> Option<BlankBounds> {
    let mut best: Option<Evaluated> = None;
    for &(u, weight) in frames {
        let Some(cand) = evaluate_frame(regions, u, weight) else {
            continue;
        };
        let replace = match &best {
            None => true,
            Some(cur) => is_better(&cand, cur),
        };
        if replace {
            best = Some(cand);
        }
    }
    best.map(|b| BlankBounds {
        length: b.length,
        width: b.width,
        angle_deg: b.angle_deg,
        axes,
    })
}

/// Minimum-area enclosing frame when at least one outer segment is curved: evaluate every seed
/// direction across `[0, π/2)` and refine each local-minimum bracket with golden-section search so
/// smooth curved outlines (such as tilted ellipses) converge well within `0.01°`.
fn best_curved_frame(regions: &[Region2], frames: &[(Vec2, f64)]) -> Option<BlankBounds> {
    let mut samples: Vec<(f64, Evaluated)> = Vec::new();
    let mut min_area = f64::INFINITY;
    let mut max_area = f64::NEG_INFINITY;
    for &(u, weight) in frames {
        let Some(cand) = evaluate_frame(regions, u, weight) else {
            continue;
        };
        let mut theta = u.angle().rem_euclid(FRAC_PI_2);
        if theta >= FRAC_PI_2 {
            theta = 0.0;
        }
        min_area = min_area.min(cand.area);
        max_area = max_area.max(cand.area);
        samples.push((theta, cand));
    }
    if samples.is_empty() {
        return None;
    }

    // Constant-area outlines (e.g. a circle) need no refinement: every orientation ties and the
    // standard tie-breaker keeps the flat's own axes (`0.0°`).
    if samples.len() < 3 || (max_area - min_area) <= AREA_REL_TOL * min_area.max(1.0) {
        let mut best: Option<Evaluated> = None;
        for &(_, cand) in &samples {
            let replace = match &best {
                None => true,
                Some(cur) => is_better(&cand, cur),
            };
            if replace {
                best = Some(cand);
            }
        }
        return best.map(|b| BlankBounds {
            length: b.length,
            width: b.width,
            angle_deg: b.angle_deg,
            axes: BlankAxes::MinArea,
        });
    }

    samples.sort_by(|a, b| a.0.total_cmp(&b.0));

    let n = samples.len();
    let mut best: Option<Evaluated> = None;
    for i in 0..n {
        let prev_i = if i == 0 { n - 1 } else { i - 1 };
        let next_i = if i + 1 == n { 0 } else { i + 1 };
        let (Some(&(theta_prev, prev)), Some(&(_, cur)), Some(&(theta_next, next))) =
            (samples.get(prev_i), samples.get(i), samples.get(next_i))
        else {
            continue;
        };
        if cur.area > prev.area || cur.area > next.area {
            continue;
        }
        let lo = if i == 0 {
            theta_prev - FRAC_PI_2
        } else {
            theta_prev
        };
        let hi = if i + 1 == n {
            theta_next + FRAC_PI_2
        } else {
            theta_next
        };
        let cand = match golden_section_min(regions, lo, hi) {
            Some(refined) if refined.area < cur.area => refined,
            _ => cur,
        };
        let replace = match &best {
            None => true,
            Some(cur_best) => is_better(&cand, cur_best),
        };
        if replace {
            best = Some(cand);
        }
    }

    best.map(|b| BlankBounds {
        length: b.length,
        width: b.width,
        angle_deg: b.angle_deg,
        axes: BlankAxes::MinArea,
    })
}

/// Golden-section minimization of the enclosing rectangle's area over `theta ∈ [lo, hi]` (radians).
fn golden_section_min(regions: &[Region2], mut lo: f64, mut hi: f64) -> Option<Evaluated> {
    if !(lo.is_finite() && hi.is_finite() && hi > lo) {
        return None;
    }
    let mut c = hi - INV_PHI * (hi - lo);
    let mut d = lo + INV_PHI * (hi - lo);
    let mut fc = evaluate_frame(regions, from_angle(c), 0.0)?;
    let mut fd = evaluate_frame(regions, from_angle(d), 0.0)?;

    for _ in 0..MAX_REFINE_STEPS {
        if hi - lo <= REFINE_ANGLE_TOL {
            break;
        }
        if fc.area <= fd.area {
            hi = d;
            d = c;
            fd = fc;
            c = hi - INV_PHI * (hi - lo);
            fc = evaluate_frame(regions, from_angle(c), 0.0)?;
        } else {
            lo = c;
            c = d;
            fc = fd;
            d = lo + INV_PHI * (hi - lo);
            fd = evaluate_frame(regions, from_angle(d), 0.0)?;
        }
    }

    let mid = evaluate_frame(regions, from_angle(0.5 * (lo + hi)), 0.0)?;
    let mut best = if fc.area <= fd.area { fc } else { fd };
    if mid.area < best.area {
        best = mid;
    }
    Some(best)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prism::profile::Loop2;

    fn rect_region(length: f64, width: f64, angle_deg: f64) -> Region2 {
        let u = from_angle(angle_deg.to_radians());
        let v = u.perp();
        let p0 = Vec2::ZERO;
        let p1 = u * length;
        let p2 = u * length + v * width;
        let p3 = v * width;
        Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: p0, b: p1 },
                    Seg2::Line { a: p1, b: p2 },
                    Seg2::Line { a: p2, b: p3 },
                    Seg2::Line { a: p3, b: p0 },
                ],
            },
            holes: Vec::new(),
        }
    }

    #[test]
    fn strip_at_30_deg_reports_exact_blank_size_and_330_deg_turn() {
        let r = rect_region(120.0, 20.0, 30.0);
        let b = blank_bounds(&[r], &[]).unwrap();
        assert_eq!(b.axes, BlankAxes::MinArea);
        assert!((b.length - 120.0).abs() < 1e-9, "{b:?}");
        assert!((b.width - 20.0).abs() < 1e-9, "{b:?}");
        assert_eq!(b.angle_deg, 330.0);
    }

    #[test]
    fn strip_at_negative_30_deg_reports_30_deg_turn() {
        let r = rect_region(120.0, 20.0, -30.0);
        let b = blank_bounds(&[r], &[]).unwrap();
        assert_eq!(b.axes, BlankAxes::MinArea);
        assert!((b.length - 120.0).abs() < 1e-9, "{b:?}");
        assert!((b.width - 20.0).abs() < 1e-9, "{b:?}");
        assert_eq!(b.angle_deg, 30.0);
    }

    #[test]
    fn vertical_strip_turns_90_deg_to_horizontal() {
        let r = rect_region(120.0, 20.0, 90.0);
        let b = blank_bounds(&[r], &[]).unwrap();
        assert!((b.length - 120.0).abs() < 1e-9, "{b:?}");
        assert!((b.width - 20.0).abs() < 1e-9, "{b:?}");
        assert_eq!(b.angle_deg, 90.0);
    }

    #[test]
    fn axis_aligned_square_and_circle_report_zero_angle() {
        let sq = rect_region(50.0, 50.0, 0.0);
        let bs = blank_bounds(&[sq], &[]).unwrap();
        assert!((bs.length - 50.0).abs() < 1e-9 && (bs.width - 50.0).abs() < 1e-9);
        assert_eq!(bs.angle_deg, 0.0);

        let circle = Region2 {
            outer: Loop2 {
                segs: vec![Seg2::Arc {
                    center: Vec2::new(10.0, 20.0),
                    radius: 15.0,
                    start: 0.0,
                    sweep: std::f64::consts::TAU,
                }],
            },
            holes: Vec::new(),
        };
        let bc = blank_bounds(&[circle], &[]).unwrap();
        assert_eq!(bc.axes, BlankAxes::MinArea);
        assert!(
            (bc.length - 30.0).abs() < 1e-9 && (bc.width - 30.0).abs() < 1e-9,
            "{bc:?}"
        );
        assert_eq!(bc.angle_deg, 0.0);
    }

    #[test]
    fn bends_define_blank_axes_even_on_skewed_outline() {
        // A 120 x 20 strip tilted by 30 deg, with a bend line running across its width (at 120 deg).
        let r = rect_region(120.0, 20.0, 30.0);
        let u = from_angle(30.0_f64.to_radians());
        let v = u.perp();
        let bend = [u * 60.0, u * 60.0 + v * 20.0];
        let b = blank_bounds(&[r], &[bend]).unwrap();
        assert_eq!(b.axes, BlankAxes::Bends);
        assert!((b.length - 120.0).abs() < 1e-9, "{b:?}");
        assert!((b.width - 20.0).abs() < 1e-9, "{b:?}");
        assert_eq!(b.angle_deg, 330.0);
    }

    #[test]
    fn angle_is_kept_to_hundredth_of_a_degree_and_wraps_360_to_0() {
        assert_eq!(kept_turn_deg(359.996), 0.0);
        assert_eq!(kept_turn_deg(359.994), 359.99);
        assert_eq!(kept_turn_deg(-0.001), 0.0);
        assert_eq!(kept_turn_deg(14.634), 14.63);
        assert_eq!(kept_turn_deg(14.636), 14.64);
    }

    /// Exact rational-quadratic ellipse (`rx = length / 2`, `ry = width / 2`) tilted by
    /// `angle_deg` counter-clockwise (four quarter-conic arcs, weight `cos(π/4)`).
    fn ellipse_region(length: f64, width: f64, angle_deg: f64) -> Region2 {
        let u = from_angle(angle_deg.to_radians());
        let v = u.perp();
        let (rx, ry) = (length * 0.5, width * 0.5);
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let e = u * rx;
        let n = v * ry;
        let wpt = u * (-rx);
        let s = v * (-ry);
        Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Conic {
                        a: e,
                        apex: e + n,
                        b: n,
                        w,
                    },
                    Seg2::Conic {
                        a: n,
                        apex: wpt + n,
                        b: wpt,
                        w,
                    },
                    Seg2::Conic {
                        a: wpt,
                        apex: wpt + s,
                        b: s,
                        w,
                    },
                    Seg2::Conic {
                        a: s,
                        apex: e + s,
                        b: e,
                        w,
                    },
                ],
            },
            holes: Vec::new(),
        }
    }

    #[test]
    fn rotated_ellipse_reports_exact_blank_size_and_angle() {
        // 120 × 20 mm ellipse tilted by 30°: exact [120, 20] and 330° CCW turn.
        let e30 = ellipse_region(120.0, 20.0, 30.0);
        let b30 = blank_bounds(&[e30], &[]).unwrap();
        assert_eq!(b30.axes, BlankAxes::MinArea);
        assert!((b30.length - 120.0).abs() < 1e-6, "{b30:?}");
        assert!((b30.width - 20.0).abs() < 1e-6, "{b30:?}");
        assert_eq!(b30.angle_deg, 330.0, "{b30:?}");

        // Off-grid angle (23.47°): must still refine past the 1° grid to the exact 0.01° turn.
        let e_off = ellipse_region(120.0, 20.0, 23.47);
        let b_off = blank_bounds(&[e_off], &[]).unwrap();
        assert_eq!(b_off.axes, BlankAxes::MinArea);
        assert!((b_off.length - 120.0).abs() < 1e-6, "{b_off:?}");
        assert!((b_off.width - 20.0).abs() < 1e-6, "{b_off:?}");
        assert_eq!(b_off.angle_deg, 336.53, "{b_off:?}");
    }
}
