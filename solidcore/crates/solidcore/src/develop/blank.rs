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
//! arcs, conics and Béziers). For curved outlines, the global minimum-area orientation across
//! `[0, π/2]` is enclosed by certified interval branch-and-bound using exact trigonometric
//! convexity of width functions and Higham rounding bounds (`crate::nurbs::math::gamma`).

use super::plane::{from_angle, Planar, X};
use crate::math::det::{cos, sin};
use crate::math::Vec2;
use crate::nurbs::math::gamma;
use crate::prism::profile::{Region2, Seg2};
use std::f64::consts::FRAC_PI_2;

/// How closely (mm) a region's reach along a candidate axis is measured (`Region2::extent_along`).
const REACH: f64 = 1e-10;

/// Initial uniform partition of `[0, π/2]` for certified curved branch-and-bound.
const CURVE_INITIAL_SLICES: usize = 16;

/// Target width (radians) of any surviving interval in curved branch-and-bound (`1e-6 rad ≈
/// 5.7e-5°`, well inside the `0.01°` reported precision of [`BlankBounds::angle_deg`]).
const REFINE_ANGLE_TOL: f64 = 1e-6;

/// Total surviving angular measure (radians) below which the global minimum orientation is
/// already enclosed tightly enough to stop (`1e-5 rad ≈ 5.7e-4°`).
const ENCLOSURE_WIDTH_TOL: f64 = 1e-5;

/// Hard cap on frame evaluations during curved branch-and-bound (prevents unbounded splitting on
/// constant-area curves such as circles, where every orientation ties `0.0°`).
const MAX_CURVE_EVALS: usize = 2048;

/// Sine/cosine tolerance below which two bend directions share the same orthogonal frame.
const BEND_AXIS_TOL: f64 = 1e-6;

/// Sine/cosine tolerance below which two candidate directions share the same orthogonal frame.
const DIR_DEDUP_TOL: f64 = 1e-9;

/// Relative tolerance below which two orthogonal spans are treated as equal (a square blank),
/// picking the axis closest to horizontal.
const SQUARE_REL_TOL: f64 = 1e-6;

/// Relative tolerance below which two polygonal/bend candidate areas are treated as equal,
/// breaking ties by bend length (for bends) and smaller turn to horizontal.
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
    if has_curves {
        enclose_curved_min_area(regions).map(|enc| BlankBounds {
            length: enc.best.length,
            width: enc.best.width,
            angle_deg: enc.best.angle_deg,
            axes: BlankAxes::MinArea,
        })
    } else {
        let min_area_frames = collect_polygon_frames(regions);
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

/// Unique candidate orthogonal frames `(unit_dir, weight)` for a purely polygonal outline:
/// the flat's own X axis, every straight outer segment direction, and every edge direction of the
/// exact convex hull (Freeman & Shapira 1975: a polygon's minimum-area enclosing rectangle is
/// flush with an edge of its convex hull).
fn collect_polygon_frames(regions: &[Region2]) -> Vec<(Vec2, f64)> {
    let mut dirs: Vec<Vec2> = vec![X];
    let mut pts: Vec<Vec2> = Vec::new();

    for r in regions {
        for seg in &r.outer.segs {
            if let Seg2::Line { a, b } = *seg {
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

    dirs.into_iter().map(|d| (d, 0.0)).collect()
}

/// Straight outer segment directions used to tighten the initial certified upper bound before
/// curved branch-and-bound starts (e.g. a stadium or rounded rectangle hits its exact minimum
/// immediately).
fn collect_straight_seed_dirs(regions: &[Region2]) -> Vec<Vec2> {
    let mut dirs: Vec<Vec2> = Vec::new();
    for r in regions {
        for seg in &r.outer.segs {
            if let Seg2::Line { a, b } = *seg {
                if let Some(d) = (b - a).normalized() {
                    push_unique_dir(&mut dirs, d);
                }
            }
        }
    }
    dirs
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

/// Exact span `max(u · p) - min(u · p)` and coordinate scale `max(|lo|, |hi|)` across all
/// regions' outer loops along unit direction `u`.
fn regions_span_with_scale(regions: &[Region2], u: Vec2) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for r in regions {
        let (l, h) = r.extent_along(u, REACH)?;
        lo = lo.min(l);
        hi = hi.max(h);
    }
    if !(lo.is_finite() && hi.is_finite()) {
        return None;
    }
    Some(((hi - lo).max(0.0), lo.abs().max(hi.abs())))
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

/// Measured orthogonal frame together with its certified span and area enclosures `[lo, hi]`
/// accounting for [`Region2::extent_along`]'s `REACH` stopping tolerance and floating-point
/// rounding (`gamma(64)`).
#[derive(Clone, Copy)]
struct Evaluated {
    length: f64,
    width: f64,
    area: f64,
    angle_deg: f64,
    weight: f64,
    wu_lo: f64,
    wu_hi: f64,
    wv_lo: f64,
    wv_hi: f64,
    area_lo: f64,
    area_hi: f64,
}

impl Evaluated {
    /// The same orthogonal frame rotated by `+π/2` (`(u, v) -> (v, -u)`): swaps the `u` and `v`
    /// span enclosures without changing the rectangle's size, area or orientation.
    fn swapped_axes(self) -> Self {
        Self {
            wu_lo: self.wv_lo,
            wu_hi: self.wv_hi,
            wv_lo: self.wu_lo,
            wv_hi: self.wu_hi,
            ..self
        }
    }
}

fn evaluate_frame(regions: &[Region2], u: Vec2, weight: f64) -> Option<Evaluated> {
    let v = u.perp();
    let (su, mu) = regions_span_with_scale(regions, u)?;
    let (sv, mv) = regions_span_with_scale(regions, v)?;
    // Every point p satisfies |p · u| <= mu and |p · v| <= mv, so ||p|| <= mu + mv.
    // `extent_along` stops within `REACH` at each end (`2 * REACH` total), and `gamma(64)`
    // conservatively encloses `from_angle`, dot-product, subdivision and subtraction rounding.
    let err = 2.0 * REACH + gamma(64) * (mu + mv + 1.0);
    let wu_lo = (su - err).max(0.0);
    let wu_hi = su + err;
    let wv_lo = (sv - err).max(0.0);
    let wv_hi = sv + err;
    let g4 = gamma(4);
    let area_lo = (wu_lo * wv_lo) * (1.0 - g4);
    let area_hi = (wu_hi * wv_hi) * (1.0 + g4);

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
        wu_lo,
        wu_hi,
        wv_lo,
        wv_hi,
        area_lo,
        area_hi,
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
            prefer_angle(cand.angle_deg, cur.angle_deg)
        }
    } else {
        false
    }
}

fn prefer_angle(cand_deg: f64, cur_deg: f64) -> bool {
    let (mc, mb) = (turn_magnitude(cand_deg), turn_magnitude(cur_deg));
    if (mc - mb).abs() > 1e-6 {
        mc < mb
    } else {
        cand_deg < cur_deg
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

/// Certified lower bound on `A(θ) = W_u(θ) · W_v(θ)` for every `θ` within `±h` radians of the
/// angle where `e` was evaluated (`0 <= h <= π/2`):
///
/// For `δ = θ - θ_0` with `|δ| <= h`, `u(θ) = cos(δ) u(θ_0) + sin(δ) v(θ_0)`, so
/// `W_u(θ) >= cos(h) W_u(θ_0) - sin(h) W_v(θ_0)` and `W_v(θ) >= cos(h) W_v(θ_0) - sin(h) W_u(θ_0)`.
fn endpoint_area_lb(e: &Evaluated, h: f64) -> f64 {
    let g8 = gamma(8);
    let g4 = gamma(4);
    let cos_lo = (cos(h) - g8).max(0.0);
    let sin_hi = sin(h) + g8;
    let lu = (cos_lo * e.wu_lo * (1.0 - g4) - sin_hi * e.wv_hi * (1.0 + g4)).max(0.0);
    let lv = (cos_lo * e.wv_lo * (1.0 - g4) - sin_hi * e.wu_hi * (1.0 + g4)).max(0.0);
    (lu * lv) * (1.0 - g4)
}

/// Certified quadratic (`O(h^2)`) lower bound on `A(θ)` over an interval of width `h_self`
/// adjacent to `m`, extrapolated from `m` and its neighbor `other` at distance `h_other` on the
/// opposite side (`0 < h_self`, `0 < h_other`, `h_self + h_other < π/2`).
///
/// Proof: for `s ∈ [0, h_self]`, `u(m) sin(s + h_other) = u(m ∓ s) sin(h_other) + u(other) sin(s)`
/// with all three sines non-negative. By sublinearity of the width function `W`,
/// `W(m ∓ s) >= f(s) = (W_lo(m) sin(s + h_other) - W_hi(other) sin(s)) / sin(h_other)`.
/// Since `f(s) = A sin(s + φ)` on `[0, h_self]` with `h_self < π`, whenever `f(0) >= 0` and
/// `f(h_self) >= 0` it is non-negative and concave on `[0, h_self]`, hence bounded below by the
/// chord `(1 - t) f(0) + t f(h_self)` (`t = s / h_self ∈ [0, 1]`). For any four non-negative
/// values `u0, u1, v0, v1`, `min_{t ∈ [0, 1]} ((1 - t) u0 + t u1)((1 - t) v0 + t v1) = min(u0 v0, u1 v1)`.
fn secant_area_lb(em: &Evaluated, e_other: &Evaluated, h_self: f64, h_other: f64) -> f64 {
    if !(h_self > 0.0 && h_other > 0.0 && h_self + h_other < FRAC_PI_2) {
        return 0.0;
    }
    let g4 = gamma(4);
    let g8 = gamma(8);
    let (u1, v1) = if h_self == h_other {
        // Exact simplification sin(2h) / sin(h) = 2 cos(h) avoids dividing by small sin(h).
        let cos_lo = (cos(h_self) - g8).max(0.0);
        let u1 = (2.0 * cos_lo * em.wu_lo) * (1.0 - g4) - e_other.wu_hi * (1.0 + g4);
        let v1 = (2.0 * cos_lo * em.wv_lo) * (1.0 - g4) - e_other.wv_hi * (1.0 + g4);
        (u1, v1)
    } else {
        let sin_sum_lo = (sin(h_self + h_other) - g8).max(0.0);
        let sin_self_hi = sin(h_self) + g8;
        let sin_other_hi = sin(h_other) + g8;
        let num_u =
            (em.wu_lo * sin_sum_lo) * (1.0 - g4) - (e_other.wu_hi * sin_self_hi) * (1.0 + g4);
        let num_v =
            (em.wv_lo * sin_sum_lo) * (1.0 - g4) - (e_other.wv_hi * sin_self_hi) * (1.0 + g4);
        if num_u < 0.0 || num_v < 0.0 {
            return 0.0;
        }
        (
            (num_u / sin_other_hi) * (1.0 - g4),
            (num_v / sin_other_hi) * (1.0 - g4),
        )
    };
    if u1 < 0.0 || v1 < 0.0 {
        return 0.0;
    }
    let a0 = (em.wu_lo * em.wv_lo) * (1.0 - g4);
    let a1 = (u1 * v1) * (1.0 - g4);
    a0.min(a1)
}

#[derive(Clone, Copy)]
struct AngleInterval {
    a: f64,
    b: f64,
    ea: Evaluated,
    eb: Evaluated,
    lb: f64,
}

struct CurvedEnclosure {
    best: Evaluated,
    #[cfg(test)]
    enclosed_width_rad: f64,
    #[cfg(test)]
    global_area_lb: f64,
}

/// Certified global minimum-area enclosing frame over all `θ ∈ [0, π/2]` for curved outlines.
///
/// Every discarded sub-interval `[a, b]` has a proved lower bound `lb > best_hi`, so every true
/// global minimum lies in the surviving intervals. Within the certified optimal area band
/// (`area_lo <= best_hi`), ties break by smaller turn to horizontal so constant-area shapes
/// (such as circles) and symmetric shapes return a canonical angle (`0.0°`).
fn enclose_curved_min_area(regions: &[Region2]) -> Option<CurvedEnclosure> {
    let mut candidates: Vec<Evaluated> = Vec::new();
    let mut best_hi = f64::INFINITY;
    let mut evals = 0usize;

    // Seed with straight outer segment directions so partly-straight curved blanks (e.g. a
    // stadium or rounded rectangle) tighten `best_hi` immediately.
    for dir in collect_straight_seed_dirs(regions) {
        if let Some(ev) = evaluate_frame(regions, dir, 0.0) {
            best_hi = best_hi.min(ev.area_hi);
            candidates.push(ev);
        }
    }

    // Initial uniform partition of [0, π/2].
    let w0 = FRAC_PI_2 / CURVE_INITIAL_SLICES as f64;
    let mut knots: Vec<Evaluated> = Vec::new();
    for i in 0..CURVE_INITIAL_SLICES {
        let ev = evaluate_frame(regions, from_angle(w0 * i as f64), 0.0)?;
        evals += 1;
        best_hi = best_hi.min(ev.area_hi);
        candidates.push(ev);
        knots.push(ev);
    }
    let first_knot = *knots.first()?;
    knots.push(first_knot.swapped_axes());

    let mut active: Vec<AngleInterval> = Vec::new();
    for i in 0..CURVE_INITIAL_SLICES {
        let (Some(&ea), Some(&eb)) = (knots.get(i), knots.get(i + 1)) else {
            return None;
        };
        let a = w0 * i as f64;
        let b = if i + 1 == CURVE_INITIAL_SLICES {
            FRAC_PI_2
        } else {
            w0 * (i + 1) as f64
        };
        let half = 0.5 * (b - a);
        // Every θ ∈ [a, b] lies within `half` of either `a` or `b`.
        let lb = endpoint_area_lb(&ea, half).min(endpoint_area_lb(&eb, half));
        if lb <= best_hi {
            active.push(AngleInterval { a, b, ea, eb, lb });
        }
    }

    while !active.is_empty() && evals < MAX_CURVE_EVALS {
        let max_w = active.iter().map(|iv| iv.b - iv.a).fold(0.0_f64, f64::max);
        let total_w: f64 = active.iter().map(|iv| iv.b - iv.a).sum();
        if max_w <= REFINE_ANGLE_TOL || total_w <= ENCLOSURE_WIDTH_TOL {
            break;
        }

        let mut next_active: Vec<AngleInterval> = Vec::new();
        for iv in active {
            if iv.lb > best_hi {
                continue;
            }
            if iv.b - iv.a <= REFINE_ANGLE_TOL || evals >= MAX_CURVE_EVALS {
                next_active.push(iv);
                continue;
            }
            let m = 0.5 * (iv.a + iv.b);
            let h_l = m - iv.a;
            let h_r = iv.b - m;
            if !(h_l > 0.0 && h_r > 0.0) {
                next_active.push(iv);
                continue;
            }
            let em = evaluate_frame(regions, from_angle(m), 0.0)?;
            evals += 1;
            best_hi = best_hi.min(em.area_hi);
            candidates.push(em);

            let lb_l = secant_area_lb(&em, &iv.eb, h_l, h_r)
                .max(endpoint_area_lb(&iv.ea, 0.5 * h_l).min(endpoint_area_lb(&em, 0.5 * h_l)));
            if lb_l <= best_hi {
                next_active.push(AngleInterval {
                    a: iv.a,
                    b: m,
                    ea: iv.ea,
                    eb: em,
                    lb: lb_l,
                });
            }

            let lb_r = secant_area_lb(&em, &iv.ea, h_r, h_l)
                .max(endpoint_area_lb(&em, 0.5 * h_r).min(endpoint_area_lb(&iv.eb, 0.5 * h_r)));
            if lb_r <= best_hi {
                next_active.push(AngleInterval {
                    a: m,
                    b: iv.b,
                    ea: em,
                    eb: iv.eb,
                    lb: lb_r,
                });
            }
        }
        next_active.retain(|iv| iv.lb <= best_hi);
        active = next_active;
    }

    let mut best: Option<Evaluated> = None;
    for cand in candidates {
        if cand.area_lo > best_hi {
            continue;
        }
        let replace = match &best {
            None => true,
            Some(cur) => {
                if (cand.angle_deg - cur.angle_deg).abs() > 1e-6 {
                    prefer_angle(cand.angle_deg, cur.angle_deg)
                } else {
                    cand.area < cur.area
                }
            }
        };
        if replace {
            best = Some(cand);
        }
    }

    #[cfg(test)]
    let enclosed_width_rad: f64 = active.iter().map(|iv| iv.b - iv.a).sum();
    #[cfg(test)]
    let global_area_lb = active.iter().map(|iv| iv.lb).fold(best_hi, f64::min);

    best.map(|best| CurvedEnclosure {
        best,
        #[cfg(test)]
        enclosed_width_rad,
        #[cfg(test)]
        global_area_lb,
    })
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
        for &(tilt_deg, want_turn) in &[
            (30.0, 330.0),
            (23.47, 336.53),
            (0.02, 359.98),
            (89.98, 270.02),
            (90.02, 89.98),
        ] {
            let e = ellipse_region(120.0, 20.0, tilt_deg);
            let b = blank_bounds(std::slice::from_ref(&e), &[]).unwrap();
            assert_eq!(b.axes, BlankAxes::MinArea);
            assert!((b.length - 120.0).abs() < 1e-6, "tilt={tilt_deg}: {b:?}");
            assert!((b.width - 20.0).abs() < 1e-6, "tilt={tilt_deg}: {b:?}");
            assert_eq!(b.angle_deg, want_turn, "tilt={tilt_deg}: {b:?}");

            let enc = enclose_curved_min_area(std::slice::from_ref(&e)).unwrap();
            assert!(
                enc.enclosed_width_rad.to_degrees() < 0.005,
                "tilt={tilt_deg}: enclosure {}° not within 0.005°",
                enc.enclosed_width_rad.to_degrees()
            );
            assert!(
                enc.global_area_lb <= enc.best.area_hi,
                "tilt={tilt_deg}: lb {} > hi {}",
                enc.global_area_lb,
                enc.best.area_hi
            );
        }

        // Near-circular 120 × 110 mm ellipse tilted off-grid (23.47°): still enclosed within 0.01°.
        let near_circle = ellipse_region(120.0, 110.0, 23.47);
        let bn = blank_bounds(std::slice::from_ref(&near_circle), &[]).unwrap();
        assert_eq!(bn.axes, BlankAxes::MinArea);
        assert!((bn.length - 120.0).abs() < 1e-6, "{bn:?}");
        assert!((bn.width - 110.0).abs() < 1e-6, "{bn:?}");
        assert_eq!(bn.angle_deg, 336.53, "{bn:?}");
        let enc_n = enclose_curved_min_area(std::slice::from_ref(&near_circle)).unwrap();
        assert!(
            enc_n.enclosed_width_rad.to_degrees() < 0.005,
            "near-circle enclosure {}°",
            enc_n.enclosed_width_rad.to_degrees()
        );

        // Multi-region crossed ellipses (non-unimodal area curve across [0, π/2]):
        // certified global lower bound beats every dense reference angle.
        let crossed = [
            ellipse_region(100.0, 20.0, 15.0),
            ellipse_region(95.0, 20.0, 65.0),
        ];
        let enc_c = enclose_curved_min_area(&crossed).unwrap();
        assert!(
            enc_c.enclosed_width_rad.to_degrees() < 0.005,
            "crossed enclosure {}°",
            enc_c.enclosed_width_rad.to_degrees()
        );
        for k in 0..360 {
            let th = FRAC_PI_2 * f64::from(k) / 360.0;
            let sample = evaluate_frame(&crossed, from_angle(th), 0.0).unwrap();
            assert!(
                enc_c.global_area_lb <= sample.area_hi,
                "global lb {} exceeded sample area_hi {} at {k}/360",
                enc_c.global_area_lb,
                sample.area_hi
            );
        }
    }
}
