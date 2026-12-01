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

use super::plane::{Planar, X};
use super::seg::SegMeasure;
use crate::math::Vec2;
use crate::prism::profile::{Region2, Seg2};

/// How closely (mm) a region's reach along a candidate axis is measured (`Region2::extent_along`).
const REACH: f64 = 1e-9;

/// Chord tolerance (mm) used only to sample curved outer segments when building the convex hull
/// that seeds candidate directions for `BlankAxes::MinArea`; every candidate's actual width and
/// length are measured off the exact curves by [`Region2::extent_along`].
const HULL_TOL: f64 = 1e-2;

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

    let min_area_frames = collect_min_area_frames(regions);
    best_frame(regions, &min_area_frames, BlankAxes::MinArea)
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
/// rectangle: starts with the flat's own X axis, every straight outer segment direction, and every
/// edge direction of the outer contours' convex hull.
fn collect_min_area_frames(regions: &[Region2]) -> Vec<(Vec2, f64)> {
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

fn best_frame(regions: &[Region2], frames: &[(Vec2, f64)], axes: BlankAxes) -> Option<BlankBounds> {
    let mut best: Option<Evaluated> = None;
    for &(u, weight) in frames {
        let Some(cand) = evaluate_frame(regions, u, weight) else {
            continue;
        };
        let replace = match &best {
            None => true,
            Some(cur) => {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::plane::from_angle;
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
}
