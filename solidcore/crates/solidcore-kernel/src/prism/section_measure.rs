//! A planar region measured: its area, the length of its loops and its centroid, each with a
//! proved bound; and a body's section by a plane measured region by region.
//!
//! Not upstream: SolidCraft's section measures (docs/layers.md §1). The area is
//! [`Region2::signed_area`], a free-form segment's length is [`Curve::length_bound`]'s bracket,
//! and the centroid combines closed-form interval Green's integrals for loops of lines and
//! circular arcs with [`enclose_loop_moments`] over Bézier spans ([`Seg2::spans`]) for loops
//! containing free-form segments.
//!
//! Deviations: none (no upstream counterpart). No recursion.
//!
//! [`Curve::length_bound`]: crate::curve::curve::Curve::length_bound

use super::profile::{gamma, rational_curve, to_world, Area, Loop2, Region2, Seg2, H2};
use super::section::plane_section_regions;
use crate::blend::fillet_section::interval::{sin_cos_certified, Ivl};
use crate::error::{Result, SolidError};
use crate::eval::Frame;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::mass::loop_moments::{
    enclose_loop_moments, CoordinatePlane, LoopMoments, LoopPiece, CELL_BUDGET, ORDER,
};
use crate::math::{det, Point2};
use crate::nurbs::curve_enclosure::NurbsCurve;
use crate::topology::Brep;
use std::f64::consts::{FRAC_PI_2, SQRT_2, TAU};

const OP: &str = "prism::section_measure::region_measure";

/// The share of a free-form segment's size its length's bracket is narrowed to.
const LENGTH_SHARE: f64 = 1e-9;
/// The share of the region's size its centroid's enclosure is narrowed to.
const CENTROID_SHARE: f64 = 1e-9;

fn refused(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// A length with a proved bound on its error: the exact length is in
/// `[value - bound, value + bound]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Length {
    /// The length as computed.
    pub value: f64,
    /// The bound on its error.
    pub bound: f64,
}

/// A planar region, measured ([`region_measure`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegionMeasure {
    /// Its area, its holes taken away: positive.
    pub area: Area,
    /// The length of its loops, the outer one and every hole's.
    pub perimeter: Length,
    /// Its centroid, in the region's coordinates.
    pub centroid: Point2,
    /// How far from [`RegionMeasure::centroid`] the exact centroid may lie.
    pub centroid_bound: f64,
}

/// One region of a body's section, measured ([`section_measure`]). Its bounds are on the measuring
/// of the region as [`plane_section_regions`] reads it, not on the reading: a section curve within
/// the tolerance of a line is read as that line, and what that moves is in no bound.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionRegion {
    /// The region itself, in the plane's coordinates.
    pub region: Region2,
    /// Its measures, in the plane's coordinates.
    pub measure: RegionMeasure,
    /// Its centroid in the world: [`RegionMeasure::centroid_bound`] does not hold the rounding of
    /// placing it there, which grows with the frame's distance from the origin.
    pub centroid: Point3,
    /// How many holes it has.
    pub holes: usize,
}

/// `region`'s area, the length of its loops and its centroid. A join left open within its
/// tolerance counts as the straight chord across it in the area and the centroid
/// ([`super::profile::Loop2::signed_area`]), and not in the length.
///
/// # Errors
///
/// `InvalidInput` for a malformed segment; `Unsupported` for a region whose area is not proved
/// positive, or whose centroid's enclosure does not narrow to a billionth of its size within its budget;
/// [`SolidError::Cancelled`]; those of the length's bracket.
pub fn region_measure(k: &Kernel, region: &Region2) -> Result<RegionMeasure> {
    k.check_cancelled(OP)?;
    let area = region.signed_area()?;
    if area.sign() != Some(true) {
        return Err(refused("a region whose area is not proved positive"));
    }
    let malformed = || SolidError::invalid_input(OP, "a malformed segment");
    let mut lengths = Vec::new();
    let mut free_lengths = Vec::new();
    let mut free_loops: Vec<Vec<NurbsCurve>> = Vec::new();
    let mut exact_loops: Vec<&Loop2> = Vec::new();
    // the box of the loops' exact bounds or control points, and the free-form spans' reach
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let mut free_reach = 0.0_f64;
    let mut seen = 0_usize;
    for lp in region.loops() {
        let all_exact = lp.segs.iter().all(Seg2::is_line_or_arc);
        let mut curves = Vec::new();
        for seg in &lp.segs {
            if seen % 64 == 0 {
                k.check_cancelled(OP)?;
            }
            seen = seen.saturating_add(1);
            let len = if all_exact {
                let (slo, shi) = exact_seg_bounds(seg).ok_or_else(malformed)?;
                lo = [lo[0].min(slo[0]), lo[1].min(slo[1])];
                hi = [hi[0].max(shi[0]), hi[1].max(shi[1])];
                seg_length(k, seg, &[])?
            } else {
                let spans = seg.spans().ok_or_else(malformed)?;
                for span in &spans {
                    for &[x, y, w] in span {
                        let (x, y) = (x / w, y / w);
                        if !(x.is_finite() && y.is_finite() && w > 0.0) {
                            return Err(malformed());
                        }
                        lo = [lo[0].min(x), lo[1].min(y)];
                        hi = [hi[0].max(x), hi[1].max(y)];
                        free_reach = free_reach.max(x.abs()).max(y.abs());
                    }
                }
                if let Seg2::Arc { center, radius, .. } = seg {
                    free_reach = free_reach
                        .max(center.x.abs() + radius)
                        .max(center.y.abs() + radius);
                }
                let len = seg_length(k, seg, &spans)?;
                curves.extend(spans.iter().map(|s| bezier(s)));
                len
            };
            lengths.push(len);
            if !all_exact {
                free_lengths.push(len);
            }
        }
        if all_exact {
            exact_loops.push(lp);
        } else {
            free_loops.push(curves);
        }
    }
    if exact_loops.iter().any(|lp| lp.segs.is_empty()) {
        return Err(refused("a region whose centroid is not enclosed"));
    }
    let perimeter = sum(&lengths);
    let size = det::hypot(hi[0] - lo[0], hi[1] - lo[1]);
    let about = [0.5 * lo[0] + 0.5 * hi[0], 0.5 * lo[1] + 0.5 * hi[1]];
    if !(size.is_finite() && about[0].is_finite() && about[1].is_finite()) {
        return Err(malformed());
    }
    let width = CENTROID_SHARE * size;
    let (exact, exact_strip, exact_max_err) = exact_loops_moments(k, &exact_loops, about)?;
    let ([x, y], within) = if free_loops.is_empty() {
        enclose_centroid(exact, about, width)
            .ok_or_else(|| refused("a region whose centroid is not enclosed"))?
    } else {
        let pieces: Vec<Vec<LoopPiece<'_>>> = free_loops
            .iter()
            .map(|curves| {
                let whole = |curve| LoopPiece {
                    curve,
                    forwards: true,
                    range: [0.0, 1.0],
                };
                curves.iter().map(whole).collect()
            })
            .collect();
        // Shift the free-form loops' first moments from their anchor to `about` before adding
        // the closed-form loops' exact enclosure (parallel-axis theorem for first moments).
        let combined = |m: &LoopMoments| {
            let shift = [
                Ivl::from(m.about[0]) - Ivl::from(about[0]),
                Ivl::from(m.about[1]) - Ivl::from(about[1]),
            ];
            [
                exact[0] + m.area,
                exact[1] + m.first[0] + m.area * shift[0],
                exact[2] + m.first[1] + m.area * shift[1],
            ]
        };
        let Some(moments) = enclose_loop_moments(
            k,
            &pieces,
            CoordinatePlane::Xy,
            (true, ORDER),
            |_| CELL_BUDGET,
            |m| centroid_within(combined(m), width).is_some(),
        )?
        else {
            return Err(refused("a region whose centroid is not enclosed"));
        };
        enclose_centroid(combined(&moments), about, width)
            .ok_or_else(|| refused("a region whose centroid is not enclosed"))?
    };
    // The free-form spans' points are within `off` of their segments (an arc's in a mixed loop
    // are rounded: its angle, its sine and cosine, the product and the sum), so the region they
    // bound differs from the exact one by a strip of area at most `free_perimeter off`, no point
    // of it farther than `size` from the centroid: the centroid moves by at most the strip's
    // moment over the area, taken twice for the second order. Pure line/arc loops use certified
    // interval evaluation directly and contribute no span-approximation error here.
    let free_perimeter = sum(&free_lengths);
    let off = gamma(32) * free_reach;
    let free_strip = free_perimeter.value * off;
    if exact_strip > 0.0
        && !(exact_strip.is_finite()
            && exact_max_err.is_finite()
            && free_strip + exact_strip < 0.5 * area.value)
    {
        return Err(refused("a region whose centroid is not enclosed"));
    }
    let moved_free = 2.0 * free_strip * size / area.value;
    let moved_exact = 2.0 * exact_strip * (size + exact_max_err) / area.value;
    let centroid_bound = within + moved_free + moved_exact;
    if !(perimeter.value.is_finite() && perimeter.bound.is_finite() && centroid_bound.is_finite()) {
        return Err(refused("a region whose measures are not finite"));
    }
    Ok(RegionMeasure {
        area,
        perimeter,
        centroid: Point2::new(x, y),
        centroid_bound,
    })
}

/// Exact axis-aligned bounds of a line or circular arc, refusing non-finite parameters,
/// negative radii, and sweeps beyond two full turns.
fn exact_seg_bounds(seg: &Seg2) -> Option<([f64; 2], [f64; 2])> {
    match *seg {
        Seg2::Line { a, b } => {
            if !(a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite()) {
                return None;
            }
            Some(([a.x.min(b.x), a.y.min(b.y)], [a.x.max(b.x), a.y.max(b.y)]))
        }
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            if !(center.x.is_finite()
                && center.y.is_finite()
                && radius.is_finite()
                && radius >= 0.0
                && start.is_finite()
                && sweep.is_finite()
                && sweep.abs() <= 2.0 * TAU)
            {
                return None;
            }
            let a = seg.start();
            let b = seg.end();
            let mut lo = [a.x.min(b.x), a.y.min(b.y)];
            let mut hi = [a.x.max(b.x), a.y.max(b.y)];
            let hits = |ang: f64| {
                sweep != 0.0 && ((ang - start) * sweep.signum()).rem_euclid(TAU) <= sweep.abs()
            };
            if hits(std::f64::consts::PI) {
                lo[0] = lo[0].min(center.x - radius);
            }
            if hits(0.0) {
                hi[0] = hi[0].max(center.x + radius);
            }
            if hits(-FRAC_PI_2) {
                lo[1] = lo[1].min(center.y - radius);
            }
            if hits(FRAC_PI_2) {
                hi[1] = hi[1].max(center.y + radius);
            }
            (lo.iter().all(|v| v.is_finite()) && hi.iter().all(|v| v.is_finite()))
                .then_some((lo, hi))
        }
        _ => None,
    }
}

/// `θ - sin θ` enclosed rigorously: on `|θ| <= 0.5` by its alternating Taylor series (whose
/// derivative `1 - cos θ >= 0` makes endpoint evaluation free of interval dependency); outside
/// that range directly with [`sin_cos_certified`].
fn theta_less_sine(angle: Ivl) -> Ivl {
    if !angle.is_finite() {
        return Ivl::whole();
    }
    if angle.mag() > 0.5 {
        let (s, _) = sin_cos_certified(angle);
        return angle - s;
    }
    let at = |x: f64| {
        let t = Ivl::from(x);
        let sq = t.square();
        let mut term = t * sq / Ivl::from(6.0);
        let mut sum = term;
        for d in [
            4.0 * 5.0,
            6.0 * 7.0,
            8.0 * 9.0,
            10.0 * 11.0,
            12.0 * 13.0,
            14.0 * 15.0,
        ] {
            term = term * sq / Ivl::from(-d);
            sum = sum + term;
        }
        // alternating series with shrinking terms (|x|^2 / (16 * 17) < 1)
        let rem = (term * sq / Ivl::from(16.0 * 17.0)).mag();
        sum + Ivl::new(-rem, rem)
    };
    Ivl::new(at(angle.lo).lo, at(angle.hi).hi)
}

/// Exact signed area and first moments `(A, ∫X dA, ∫Y dA)` along the straight segment from `p` to
/// `q` (relative to the loop's anchor), under the 1-forms `(-Y dX + X dY) / 2`, `X² dY / 2` and
/// `-Y² dX / 2`.
fn line_moments(p: [Ivl; 2], q: [Ivl; 2]) -> [Ivl; 3] {
    let [px, py] = p;
    let [qx, qy] = q;
    let half = Ivl::from(0.5);
    let sixth = Ivl::from(1.0) / Ivl::from(6.0);
    [
        (px * qy - py * qx) * half,
        (px.square() + px * qx + qx.square()) * (qy - py) * sixth,
        (py.square() + py * qy + qy.square()) * (px - qx) * sixth,
    ]
}

/// Exact signed area and first moments of the circular segment between an arc's chord and the arc
/// itself, relative to `c = center - anchor`: area `r² (θ - sin θ) / 2`, and first moment
/// `area * c + (2 / 3) r³ sin³(θ / 2) (cos(start + θ / 2), sin(start + θ / 2))`. For shallow arcs
/// (`|θ| <= 0.5`), the moment is anchored at the arc midpoint to avoid cancellation between
/// `area * c` and `(2 / 3) r³ sin³(θ / 2) m`.
fn arc_segment_moments(c: [Ivl; 2], radius: f64, start: f64, sweep: f64) -> [Ivl; 3] {
    let r = Ivl::from(radius);
    let t0 = Ivl::from(start);
    let th = Ivl::from(sweep);
    let half = th.mul_f64(0.5);
    let (sm, cm) = sin_cos_certified(t0 + half);
    let r2 = r.square();
    let seg_area = (r2 * theta_less_sine(th)).mul_f64(0.5);
    if sweep.abs() <= 0.5 {
        let p_mid = [c[0].add_ulp(r.mul_ulp(cm)), c[1].add_ulp(r.mul_ulp(sm))];
        let offset = r2 * r * seg_moment_from_midpoint(half);
        [
            seg_area,
            seg_area * p_mid[0] - offset * cm,
            seg_area * p_mid[1] - offset * sm,
        ]
    } else {
        let (sh, _) = sin_cos_certified(half);
        let seg_moment = r2 * r * (Ivl::from(2.0) / Ivl::from(3.0)) * (sh * sh * sh);
        [
            seg_area,
            seg_area * c[0] + seg_moment * cm,
            seg_area * c[1] + seg_moment * sm,
        ]
    }
}

/// `g(u) = (2u - sin 2u) / 2 - (2 / 3) sin³ u` for `|u| <= 0.25`, the circular segment's inward
/// first-moment factor from the arc midpoint (`area * r - (2 / 3) r³ sin³ u = r³ g(u)`). Expanding
/// `sin³ u = (3 sin u - sin 3u) / 4` cancels the `u` and `u³` terms identically; `g'(u) =
/// 2 sin² u (1 - cos u) >= 0`, so endpoint evaluation avoids interval dependency.
fn seg_moment_from_midpoint(half: Ivl) -> Ivl {
    if !(half.is_finite() && half.mag() <= 0.25) {
        return Ivl::whole();
    }
    let at = |x: f64| {
        let t = Ivl::from(x);
        let sq = t.square();
        let mut power = t * sq * sq; // x^5 at n = 2
        let mut p2 = Ivl::from(4.0); // 2^2, becomes 2^(2n)
        let mut p3 = Ivl::from(9.0); // 3^2, becomes 3^(2n)
        let mut fact = Ivl::from(6.0); // 3!, becomes (2n + 1)!
        let mut sum = Ivl::from(0.0);
        for n in 2..=10_u32 {
            p2 = p2.mul_f64(4.0);
            p3 = p3.mul_f64(9.0);
            fact = fact * Ivl::from(f64::from(2 * n)) * Ivl::from(f64::from(2 * n + 1));
            let num = p3.mul_f64(0.5) - Ivl::from(0.5) - p2;
            let term = num * power / fact;
            if n % 2 == 0 {
                sum = sum + term;
            } else {
                sum = sum - term;
            }
            power = power * sq;
        }
        // For n >= 11, |coeff_n| < 0.5 * 3^(2n) / (2n+1)! and adjacent terms shrink by < 0.001 < 1/2.
        let rem = (p3.mul_f64(9.0) * power / (fact * Ivl::from(22.0) * Ivl::from(23.0))).mag();
        sum + Ivl::new(-rem, rem)
    };
    Ivl::new(at(half.lo).lo, at(half.hi).hi)
}

struct SegEnds {
    p: [Ivl; 2],
    q: [Ivl; 2],
    pf: Point2,
    qf: Point2,
    dp: f64,
    dq: f64,
}

/// Exact signed area and first moments of closed loops of lines and circular arcs, taken about
/// each loop's own anchor and then shifted to `about`. Multi-segment loops use the rounded
/// `seg.start()`/`seg.end()` points for chords and closing joins so large-radius arc widths do
/// not widen the centroid check; the returned `(strip_area, max_endpoint_err)` bounds the area
/// swept by that endpoint perturbation (matching [`super::profile::Seg2::area_term`]).
fn exact_loops_moments(
    k: &Kernel,
    loops: &[&Loop2],
    about: [f64; 2],
) -> Result<([Ivl; 3], f64, f64)> {
    let zero = Ivl::from(0.0);
    let mut total = [zero; 3];
    let mut exact_strip = 0.0_f64;
    let mut exact_max_err = 0.0_f64;
    let mut seen = 0_usize;
    for lp in loops {
        if seen % 64 == 0 {
            k.check_cancelled(OP)?;
        }
        seen = seen.saturating_add(1);
        let Some(first) = lp.segs.first() else {
            continue;
        };
        if lp.segs.len() == 1 {
            if let Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } = *first
            {
                let c = [
                    Ivl::from(center.x).sub_ulp(Ivl::from(about[0])),
                    Ivl::from(center.y).sub_ulp(Ivl::from(about[1])),
                ];
                let m = arc_segment_moments(c, radius, start, sweep);
                for (t, v) in total.iter_mut().zip(m) {
                    *t = *t + v;
                }
            }
            // a single line closed back onto itself contributes zero area and zero moment
            continue;
        }
        // Anchor each multi-segment loop on its own boundary so rounding scales with the loop's
        // size rather than its distance from the region's centre.
        let lp_pt = first.start();
        let lp_about = [lp_pt.x, lp_pt.y];
        let mut local = [zero; 3];
        let mut ends: Vec<SegEnds> = Vec::new();
        for seg in &lp.segs {
            if seen % 64 == 0 {
                k.check_cancelled(OP)?;
            }
            seen = seen.saturating_add(1);
            let (m, end) = match *seg {
                Seg2::Line { a, b } => {
                    let p = [
                        Ivl::from(a.x).sub_ulp(Ivl::from(lp_about[0])),
                        Ivl::from(a.y).sub_ulp(Ivl::from(lp_about[1])),
                    ];
                    let q = [
                        Ivl::from(b.x).sub_ulp(Ivl::from(lp_about[0])),
                        Ivl::from(b.y).sub_ulp(Ivl::from(lp_about[1])),
                    ];
                    (
                        line_moments(p, q),
                        SegEnds {
                            p,
                            q,
                            pf: a,
                            qf: b,
                            dp: 0.0,
                            dq: 0.0,
                        },
                    )
                }
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => {
                    let c = [
                        Ivl::from(center.x).sub_ulp(Ivl::from(lp_about[0])),
                        Ivl::from(center.y).sub_ulp(Ivl::from(lp_about[1])),
                    ];
                    // Endpoint rounding bounds matching `profile.rs` (`Seg2::area_term`).
                    let sx = gamma(4) * (center.x.abs() + radius);
                    let sy = gamma(4) * (center.y.abs() + radius);
                    let turn = gamma(1) * radius * (start + sweep).abs();
                    let dp = det::hypot(sx, sy);
                    let dq = det::hypot(sx + turn, sy + turn);
                    let p_f64 = seg.start();
                    let q_f64 = seg.end();
                    let p = [
                        Ivl::from(p_f64.x).sub_ulp(Ivl::from(lp_about[0])),
                        Ivl::from(p_f64.y).sub_ulp(Ivl::from(lp_about[1])),
                    ];
                    let q = [
                        Ivl::from(q_f64.x).sub_ulp(Ivl::from(lp_about[0])),
                        Ivl::from(q_f64.y).sub_ulp(Ivl::from(lp_about[1])),
                    ];
                    let chord_len = p_f64.distance(q_f64) + dp + dq;
                    exact_strip += 0.5 * chord_len * (dp + dq) + 0.5 * dp * dq;
                    exact_max_err = exact_max_err.max(dp).max(dq);
                    let chord = line_moments(p, q);
                    let seg_m = arc_segment_moments(c, radius, start, sweep);
                    (
                        [
                            chord[0] + seg_m[0],
                            chord[1] + seg_m[1],
                            chord[2] + seg_m[2],
                        ],
                        SegEnds {
                            p,
                            q,
                            pf: p_f64,
                            qf: q_f64,
                            dp,
                            dq,
                        },
                    )
                }
                _ => return Ok(([Ivl::whole(); 3], 0.0, 0.0)),
            };
            for (t, v) in local.iter_mut().zip(m) {
                *t = *t + v;
            }
            ends.push(end);
        }
        // straight closing chords for joins left open within tolerance
        for (cur, next) in ends.iter().zip(ends.iter().cycle().skip(1)) {
            for (t, v) in local.iter_mut().zip(line_moments(cur.q, next.p)) {
                *t = *t + v;
            }
            if cur.dq > 0.0 || next.dp > 0.0 {
                let join_len = cur.qf.distance(next.pf) + cur.dq + next.dp;
                exact_strip += 0.5 * join_len * (cur.dq + next.dp) + 0.5 * cur.dq * next.dp;
            }
        }
        let shift = [
            Ivl::from(lp_about[0]) - Ivl::from(about[0]),
            Ivl::from(lp_about[1]) - Ivl::from(about[1]),
        ];
        total[0] = total[0] + local[0];
        total[1] = total[1] + local[1] + local[0] * shift[0];
        total[2] = total[2] + local[2] + local[0] * shift[1];
    }
    Ok((total, exact_strip, exact_max_err))
}

/// The centroid interval `[mx / area, my / area]` when `total` is finite, `area` excludes zero,
/// and each coordinate's enclosure is at most `width` wide.
fn centroid_within(total: [Ivl; 3], width: f64) -> Option<[Ivl; 2]> {
    if !total.iter().all(|v| v.is_finite()) {
        return None;
    }
    let [area, mx, my] = total;
    if !(area.lo > 0.0 || area.hi < 0.0) {
        return None;
    }
    let c = [mx / area, my / area];
    c.iter()
        .all(|v| v.is_finite() && v.hi - v.lo <= width)
        .then_some(c)
}

/// The centroid midpoint shifted back from `about`, and its proved distance bound.
fn enclose_centroid(total: [Ivl; 3], about: [f64; 2], width: f64) -> Option<([f64; 2], f64)> {
    let [cx, cy] = centroid_within(total, width)?;
    let [x0, y0] = about;
    let c = [x0 + cx.mid(), y0 + cy.mid()];
    let half = 0.5 * (cx.hi - cx.lo).max(cy.hi - cy.lo);
    let slack = 4.0 * f64::EPSILON * (c[0].abs() + c[1].abs());
    let radius = SQRT_2 * half + slack;
    (c.iter().all(|v| v.is_finite()) && radius.is_finite()).then_some((c, radius))
}

/// `b`'s section by the plane of `frame` ([`plane_section_regions`], loops joined within `tol`),
/// each region measured, in the section's order. None where the plane does not cut the body.
///
/// # Errors
///
/// Those of [`plane_section_regions`] and of [`region_measure`].
pub fn section_measure(
    k: &Kernel,
    b: &Brep,
    frame: &Frame,
    tol: f64,
) -> Result<Vec<SectionRegion>> {
    plane_section_regions(k, b, frame, tol)?
        .into_iter()
        .map(|region| {
            let measure = region_measure(k, &region)?;
            Ok(SectionRegion {
                measure,
                centroid: to_world(frame, measure.centroid, 0.0),
                holes: region.holes.len(),
                region,
            })
        })
        .collect()
}

/// `seg`'s length: a line's and an arc's in closed form, any other's the middle of its curve's
/// certified bracket, narrowed to [`LENGTH_SHARE`] of its control polygon or as far as its
/// rounding lets it.
fn seg_length(k: &Kernel, seg: &Seg2, spans: &[Vec<H2>]) -> Result<Length> {
    let closed = |value: f64| Length {
        value,
        bound: gamma(4) * value,
    };
    match *seg {
        Seg2::Line { a, b } => Ok(closed(det::hypot(b.x - a.x, b.y - a.y))),
        Seg2::Arc { radius, sweep, .. } => Ok(closed((radius * sweep).abs())),
        _ => {
            let mut parts = Vec::new();
            for span in spans {
                let points: Vec<[f64; 4]> = span.iter().map(|&[x, y, w]| [x, y, 0.0, w]).collect();
                let curve = rational_curve(&clamped(span.len()), &points)?;
                let polygon: f64 = span
                    .iter()
                    .zip(span.iter().skip(1))
                    .map(|(&[ax, ay, aw], &[bx, by, bw])| {
                        det::hypot(bx / bw - ax / aw, by / bw - ay / aw)
                    })
                    .sum();
                let whole = Extent1d::from_min_max(0.0, 1.0);
                let bracket = curve
                    .length_reached(k, &whole, LENGTH_SHARE * polygon)?
                    .bracket;
                let value = bracket.mid();
                parts.push(Length {
                    value,
                    bound: (bracket.upper - value).max(value - bracket.lower),
                });
            }
            Ok(sum(&parts))
        }
    }
}

/// The lengths summed, their bounds with the sum's own rounding.
fn sum(parts: &[Length]) -> Length {
    let value: f64 = parts.iter().map(|p| p.value).sum();
    let bound: f64 = parts.iter().map(|p| p.bound).sum();
    Length {
        value,
        bound: bound * (1.0 + gamma(parts.len() + 1)) + gamma(parts.len() + 1) * value,
    }
}

/// The clamped knots on `[0, 1]` of a Bézier of `n` control points.
fn clamped(n: usize) -> Vec<f64> {
    let mut knots = vec![0.0; n];
    knots.extend(std::iter::repeat_n(1.0, n));
    knots
}

/// The Bézier span `span` as a curve on `[0, 1]` in the plane `z = 0`.
fn bezier(span: &[H2]) -> NurbsCurve {
    NurbsCurve {
        p: span.len().saturating_sub(1),
        n: span.len(),
        u: clamped(span.len()),
        pw: span.iter().flat_map(|&[x, y, w]| [x, y, 0.0, w]).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::profile::Loop2;
    use super::*;
    use crate::kernel::KernelOptions;
    use crate::math::Vec2;
    use std::f64::consts::PI;

    fn p(x: f64, y: f64) -> Point2 {
        Point2::new(x, y)
    }

    fn line(a: Point2, b: Point2) -> Seg2 {
        Seg2::Line { a, b }
    }

    fn region(segs: Vec<Seg2>) -> Region2 {
        Region2 {
            outer: Loop2 { segs },
            holes: Vec::new(),
        }
    }

    /// The measures hold the exact values within their bounds, and the bounds are `tight`.
    fn holds(m: &RegionMeasure, area: f64, perimeter: f64, centroid: Point2, tight: f64) {
        let ulp = |x: f64| 4.0 * f64::EPSILON * x.abs();
        assert!((m.area.value - area).abs() <= m.area.bound + ulp(area));
        assert!((m.perimeter.value - perimeter).abs() <= m.perimeter.bound + ulp(perimeter));
        let off = (m.centroid - centroid).length_squared().sqrt();
        assert!(off <= m.centroid_bound + ulp(centroid.x) + ulp(centroid.y));
        let widest = m.area.bound.max(m.perimeter.bound).max(m.centroid_bound);
        assert!(widest <= tight, "{widest}");
    }

    /// The half disc of radius 3 above y = 0: area 9π/2, boundary 3π + 6, centroid at
    /// 4r / 3π = 4/π above the diameter's middle.
    #[test]
    fn a_half_disc_has_its_closed_form_measures() {
        let k = Kernel::new(&KernelOptions::default());
        let half = region(vec![
            Seg2::Arc {
                center: p(0.0, 0.0),
                radius: 3.0,
                start: 0.0,
                sweep: PI,
            },
            line(p(-3.0, 0.0), p(3.0, 0.0)),
        ]);
        let m = region_measure(&k, &half).unwrap();
        holds(&m, 4.5 * PI, 3.0 * PI + 6.0, p(0.0, 4.0 / PI), 1e-7);
        // a million millimetres off, the same measures about the moved centroid
        let far = half.translated(Vec2::new(1e6, -1e6));
        let m = region_measure(&k, &far).unwrap();
        holds(&m, 4.5 * PI, 3.0 * PI + 6.0, p(1e6, 4.0 / PI - 1e6), 1e-3);
    }

    /// Under the parabola y = 1 - x² from x = 1 to x = -1 (the conic of weight 1 with its apex
    /// at (0, 2)): area 4/3, arc √5 + asinh(2)/2, chord 2, centroid 2/5 above the chord.
    #[test]
    fn a_parabola_segment_has_its_closed_form_measures() {
        let k = Kernel::new(&KernelOptions::default());
        let r = region(vec![
            Seg2::Conic {
                a: p(1.0, 0.0),
                apex: p(0.0, 2.0),
                b: p(-1.0, 0.0),
                w: 1.0,
            },
            line(p(-1.0, 0.0), p(1.0, 0.0)),
        ]);
        let m = region_measure(&k, &r).unwrap();
        let arc = 5.0_f64.sqrt() + det::asinh(2.0) / 2.0;
        holds(&m, 4.0 / 3.0, arc + 2.0, p(0.0, 0.4), 1e-7);
    }

    /// The 4 x 4 square with its lower left corner at the origin less the 1 x 1 square at
    /// (0.5, 0.5) .. (1.5, 1.5): area 15, boundary 20, centroid (16·2 - 1·1) / 15 = 31/15 each way.
    #[test]
    fn a_hole_takes_its_moment_away() {
        let k = Kernel::new(&KernelOptions::default());
        let ring = |q: [Point2; 4]| Loop2 {
            segs: vec![
                line(q[0], q[1]),
                line(q[1], q[2]),
                line(q[2], q[3]),
                line(q[3], q[0]),
            ],
        };
        let r = Region2 {
            outer: ring([p(0.0, 0.0), p(4.0, 0.0), p(4.0, 4.0), p(0.0, 4.0)]),
            holes: vec![ring([p(0.5, 0.5), p(0.5, 1.5), p(1.5, 1.5), p(1.5, 0.5)])],
        };
        let m = region_measure(&k, &r).unwrap();
        holds(&m, 15.0, 20.0, p(31.0 / 15.0, 31.0 / 15.0), 1e-7);
    }

    /// A region run clockwise, one of no area, one of no segments and one with a coordinate that
    /// is no number are refused.
    #[test]
    fn a_region_without_a_proved_area_is_refused() {
        let k = Kernel::new(&KernelOptions::default());
        let tri = |a, b, c| region(vec![line(a, b), line(b, c), line(c, a)]);
        for r in [
            tri(p(0.0, 0.0), p(0.0, 1.0), p(1.0, 0.0)),
            tri(p(0.0, 0.0), p(1.0, 1.0), p(2.0, 2.0)),
            tri(p(0.0, 0.0), p(f64::NAN, 1.0), p(1.0, 0.0)),
            Region2::default(),
        ] {
            assert!(region_measure(&k, &r).is_err(), "{r:?}");
        }
    }

    /// A rectangular plate with `cols` by `rows` round holes of `radius` spaced `pitch` apart,
    /// centered at `(cols * pitch / 2, rows * pitch / 2)`, each hole stored as `arcs` equal arcs.
    fn perforated_plate(cols: usize, rows: usize, pitch: f64, radius: f64, arcs: usize) -> Region2 {
        let w = cols as f64 * pitch;
        let h = rows as f64 * pitch;
        let outer = Loop2 {
            segs: vec![
                line(p(0.0, 0.0), p(w, 0.0)),
                line(p(w, 0.0), p(w, h)),
                line(p(w, h), p(0.0, h)),
                line(p(0.0, h), p(0.0, 0.0)),
            ],
        };
        let sweep = -TAU / arcs as f64;
        let mut holes = Vec::new();
        for iy in 0..rows {
            for ix in 0..cols {
                let c = p((ix as f64 + 0.5) * pitch, (iy as f64 + 0.5) * pitch);
                let segs = (0..arcs)
                    .map(|i| Seg2::Arc {
                        center: c,
                        radius,
                        start: i as f64 * sweep,
                        sweep,
                    })
                    .collect();
                holes.push(Loop2 { segs });
            }
        }
        Region2 { outer, holes }
    }

    /// #46173: a plate with 39 holes in a row or 100, 400 and 900 round holes in a square grid
    /// keeps its exact area, perimeter and centroid within proved bounds.
    #[test]
    fn a_plate_with_many_round_holes_is_measured() {
        let k = Kernel::new(&KernelOptions::default());
        for (cols, rows, pitch, radius, arcs) in [
            (39, 1, 9.0, 2.5, 1),
            (48, 1, 9.0, 2.5, 1),
            (10, 10, 10.0, 3.0, 1),
            (10, 10, 10.0, 3.0, 4),
            (20, 20, 10.0, 3.0, 1),
            (30, 30, 10.0, 3.0, 1),
        ] {
            let plate = perforated_plate(cols, rows, pitch, radius, arcs);
            let n = (cols * rows) as f64;
            let w = cols as f64 * pitch;
            let h = rows as f64 * pitch;
            let area = w * h - n * PI * radius * radius;
            let perimeter = 2.0 * (w + h) + n * 2.0 * PI * radius;
            let m = region_measure(&k, &plate)
                .unwrap_or_else(|e| panic!("{cols}x{rows} ({arcs} arcs): {e}"));
            holds(&m, area, perimeter, p(0.5 * w, 0.5 * h), 1e-4);
        }
    }

    /// Major arcs, tiny-sweep large-radius arcs, single-arc full circles, mixed exact/free-form
    /// regions, open joins within tolerance, and malformed arcs all behave soundly.
    #[test]
    fn exact_arc_moments_cover_edge_cases_and_mixed_loops() {
        let k = Kernel::new(&KernelOptions::default());
        // Single-arc full disc centered at (5, -2) with radius 3.
        let disc = region(vec![Seg2::Arc {
            center: p(5.0, -2.0),
            radius: 3.0,
            start: 0.7,
            sweep: 2.0 * PI,
        }]);
        let m = region_measure(&k, &disc).unwrap();
        holds(&m, 9.0 * PI, 6.0 * PI, p(5.0, -2.0), 1e-10);

        // Major arc (3/4 disc plus right triangle of legs 1, 1) closed by its chord.
        let major = region(vec![Seg2::Arc {
            center: p(0.0, 0.0),
            radius: 1.0,
            start: 0.0,
            sweep: 1.5 * PI,
        }]);
        let m = region_measure(&k, &major).unwrap();
        let major_area = 0.75 * PI + 0.5;
        let major_c = p((-1.0 / 6.0) / major_area, (1.0 / 6.0) / major_area);
        holds(&m, major_area, 1.5 * PI, major_c, 1e-10);

        // Tiny-sweep circular segment (radius 1e4, sweep 1e-4: chord ≈ 1, height ≈ 1.25e-5).
        let r = 1e4_f64;
        let theta = 1e-4_f64;
        let shallow = region(vec![Seg2::Arc {
            center: p(0.0, 0.0),
            radius: r,
            start: -0.5 * theta,
            sweep: theta,
        }]);
        let m = region_measure(&k, &shallow).unwrap();
        // Use the Taylor series for the reference too so f64 cancellation in `theta - sin(theta)`
        // does not corrupt the test expectation: r^2/2 * (t^3/6 - t^5/120).
        let t2 = theta * theta;
        let seg_area = 0.5 * r * r * theta * t2 / 6.0 * (1.0 - t2 / 20.0);
        let seg_cx = (2.0 / 3.0) * r * r * r * det::powi(det::sin(0.5 * theta), 3) / seg_area;
        holds(&m, seg_area, r * theta, p(seg_cx, 0.0), 1e-6);

        // Parabolic outer loop (free-form) with 100 round holes (exact closed form).
        let mut holes = Vec::new();
        let mut holes_area = 0.0;
        let mut holes_mx = 0.0;
        let mut holes_my = 0.0;
        let mut holes_perim = 0.0;
        let hr = 0.02;
        for iy in 0..10 {
            for ix in 0..10 {
                let cx = -0.45 + 0.1 * f64::from(ix);
                let cy = 0.05 + 0.05 * f64::from(iy);
                holes.push(Loop2 {
                    segs: vec![Seg2::Arc {
                        center: p(cx, cy),
                        radius: hr,
                        start: 0.0,
                        sweep: -2.0 * PI,
                    }],
                });
                let ha = PI * hr * hr;
                holes_area += ha;
                holes_mx += ha * cx;
                holes_my += ha * cy;
                holes_perim += 2.0 * PI * hr;
            }
        }
        let mixed = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Conic {
                        a: p(1.0, 0.0),
                        apex: p(0.0, 2.0),
                        b: p(-1.0, 0.0),
                        w: 1.0,
                    },
                    line(p(-1.0, 0.0), p(1.0, 0.0)),
                ],
            },
            holes,
        };
        let m = region_measure(&k, &mixed).unwrap();
        let outer_area = 4.0 / 3.0;
        let outer_arc = 5.0_f64.sqrt() + det::asinh(2.0) / 2.0;
        let net_area = outer_area - holes_area;
        let expected_c = p(
            -holes_mx / net_area,
            (outer_area * 0.4 - holes_my) / net_area,
        );
        holds(
            &m,
            net_area,
            outer_arc + 2.0 + holes_perim,
            expected_c,
            1e-7,
        );

        // Malformed arcs return an error cleanly without panicking.
        for bad in [
            region(vec![Seg2::Arc {
                center: p(0.0, 0.0),
                radius: -1.0,
                start: 0.0,
                sweep: 2.0 * PI,
            }]),
            region(vec![Seg2::Arc {
                center: p(0.0, 0.0),
                radius: 1.0,
                start: 0.0,
                sweep: 5.0 * PI,
            }]),
            region(vec![Seg2::Arc {
                center: p(0.0, 0.0),
                radius: 1.0,
                start: 1e20,
                sweep: 2.0 * PI,
            }]),
            region(vec![Seg2::Arc {
                center: p(f64::INFINITY, 0.0),
                radius: 1.0,
                start: 0.0,
                sweep: 2.0 * PI,
            }]),
            Region2 {
                outer: Loop2 {
                    segs: vec![Seg2::Arc {
                        center: p(0.0, 0.0),
                        radius: 2.0,
                        start: 0.0,
                        sweep: 2.0 * PI,
                    }],
                },
                holes: vec![Loop2 { segs: Vec::new() }],
            },
        ] {
            assert!(region_measure(&k, &bad).is_err(), "{bad:?}");
        }

        // 100 x 5 strip with a nearly flat top arc (radii 4e5 and 1e6), exercising the
        // multi-segment arc endpoint path and its radius-scaled strip bound.
        for radius in [4e5_f64, 1e6_f64] {
            let half = det::asin(50.0 / radius);
            let y_end = 5.0 - 2500.0 / (radius + (radius * radius - 2500.0).sqrt());
            let strip = region(vec![
                line(p(-50.0, 0.0), p(50.0, 0.0)),
                line(p(50.0, 0.0), p(50.0, y_end)),
                Seg2::Arc {
                    center: p(0.0, 5.0 - radius),
                    radius,
                    start: FRAC_PI_2 - half,
                    sweep: 2.0 * half,
                },
                line(p(-50.0, y_end), p(-50.0, 0.0)),
            ]);
            let m = region_measure(&k, &strip).unwrap_or_else(|e| panic!("radius {radius}: {e}"));
            let rect_area = 100.0 * y_end;
            let t = 2.0 * half;
            let t2 = t * t;
            let seg_area = 0.5 * radius * radius * t * t2 / 6.0 * (1.0 - t2 / 20.0);
            let strip_area = rect_area + seg_area;
            let seg_my = seg_area * 5.0
                - radius * radius * radius * seg_moment_from_midpoint(Ivl::from(half)).mid();
            let strip_cy = (rect_area * 0.5 * y_end + seg_my) / strip_area;
            holds(
                &m,
                strip_area,
                100.0 + 2.0 * y_end + radius * t,
                p(0.0, strip_cy),
                1e-4,
            );
        }

        // Cancelled kernel stops the exact line/arc path and propagates `Cancelled`.
        let mut cancelled = Kernel::new(&KernelOptions::default());
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        cancelled.set_cancel_token(token);
        assert!(matches!(
            region_measure(&cancelled, &disc),
            Err(SolidError::Cancelled { .. })
        ));
    }
}
