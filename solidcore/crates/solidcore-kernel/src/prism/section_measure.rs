//! A planar region measured: its area, the length of its loops and its centroid, each with a
//! proved bound; and a body's section by a plane measured region by region.
//!
//! Not upstream: SolidCraft's section measures (docs/layers.md §1). Nothing here integrates: the
//! area is [`Region2::signed_area`], a free-form segment's length is [`Curve::length_bound`]'s
//! bracket and the centroid is [`projected_centroid`]'s enclosure, over the region's own Bézier
//! spans ([`Seg2::spans`]).
//!
//! Deviations: none (no upstream counterpart). No recursion.
//!
//! [`Curve::length_bound`]: crate::curve::curve::Curve::length_bound

use super::profile::{gamma, rational_curve, to_world, Area, Region2, Seg2, H2};
use super::section::plane_section_regions;
use crate::error::{Result, SolidError};
use crate::eval::Frame;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::mass::loop_moments::{projected_centroid, CoordinatePlane, LoopPiece};
use crate::math::{det, Point2};
use crate::nurbs::curve_enclosure::NurbsCurve;
use crate::topology::Brep;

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
    let area = region.signed_area()?;
    if area.sign() != Some(true) {
        return Err(refused("a region whose area is not proved positive"));
    }
    let malformed = || SolidError::invalid_input(OP, "a malformed segment");
    let mut lengths = Vec::new();
    let mut loops: Vec<Vec<NurbsCurve>> = Vec::new();
    // the box of the control points, which holds the region, and their largest coordinate
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let mut reach = 0.0_f64;
    for lp in region.loops() {
        let mut curves = Vec::new();
        for seg in &lp.segs {
            let spans = seg.spans().ok_or_else(malformed)?;
            for span in &spans {
                for &[x, y, w] in span {
                    let (x, y) = (x / w, y / w);
                    if !(x.is_finite() && y.is_finite() && w > 0.0) {
                        return Err(malformed());
                    }
                    lo = [lo[0].min(x), lo[1].min(y)];
                    hi = [hi[0].max(x), hi[1].max(y)];
                    reach = reach.max(x.abs()).max(y.abs());
                }
            }
            if let Seg2::Arc { center, radius, .. } = seg {
                reach = reach
                    .max(center.x.abs() + radius)
                    .max(center.y.abs() + radius);
            }
            lengths.push(seg_length(k, seg, &spans)?);
            curves.extend(spans.iter().map(|s| bezier(s)));
        }
        loops.push(curves);
    }
    let perimeter = sum(&lengths);
    let size = det::hypot(hi[0] - lo[0], hi[1] - lo[1]);
    let pieces: Vec<Vec<LoopPiece<'_>>> = loops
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
    let width = CENTROID_SHARE * size;
    let Some(([x, y], within)) = projected_centroid(k, &pieces, CoordinatePlane::Xy, width)? else {
        return Err(refused("a region whose centroid is not enclosed"));
    };
    // The spans' points are within `off` of the segments' (an arc's are rounded: its angle, its
    // sine and cosine, the product and the sum), so the region they bound differs from the exact
    // one by a strip of area at most `perimeter off`, no point of it farther than `size` from the
    // centroid: the centroid moves by at most the strip's moment over the area, taken twice for
    // the second order.
    let off = gamma(32) * reach;
    let moved = 2.0 * perimeter.value * off * size / area.value;
    let centroid_bound = within + moved;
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
}
