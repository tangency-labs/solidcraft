//! A face developed: its loops' pcurves laid flat by its chart (the exact class), or walked on a
//! B-spline surface certified flat (the certified class, [`develop_certified_face`]).
//!
//! Each pcurve is decided from its data: a straight parameter segment (a degree-1 B-spline with
//! two control points) maps to the chart's exact segment ([`Chart::segment`]), a line or a
//! circular arc; any other pcurve maps by the chart's exact curve map ([`Chart::curve2`]), exact
//! on a plane and a cylinder. Loops and edges keep their order.
//!
//! Two images of one edge are one curve where they lie ([`same_image`]): lines by their ends, arcs
//! by their data, splines by their control points on one knot vector, spans
//! by their Bézier points, and a spline or spans against a line by the distance of every control
//! point from it, each within the images' bounds and the faces' placement uncertainties. Two
//! developable faces lie edge to edge along a shared edge only where its geodesic curvature
//! agrees on both (D. Fuchs and S. Tabachnikov, *More on paperfolding*, Amer. Math. Monthly 106
//! (1999)); images that differ there are the faces' disagreeing.
//!
//! Upstream: none (not in SMLib).
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §4-2
//! (isometries and developable surfaces).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`FlatEdge`]         | (none)   |
//! | [`FlatFace`]         | (none)   |
//! | [`develop_face`]     | (none)   |
//! | [`develop_certified_face`] | (none) |
//! | [`same_image`]       | (none)   |
//! | [`along`]            | (none)   |
//! | [`FlatEdge::moved`]  | (none)   |
//! | [`FlatEdge::mirrored`] | (none) |
//! | [`FlatFace::moved`]  | (none)   |
//! | [`FlatFace::mirrored`] | (none) |
//!
//! Deviations: no upstream counterpart. No recursion.
#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing comparisons, kept as written

use crate::blend::fillet_section::interval::Ivl;
use crate::develop::chart::Chart;
use crate::develop::edge::{FlatSpan, Pose};
use crate::develop::flat::Flat;
use crate::develop::rigid::{l1, Rigid2, Uncertainty};
use crate::develop::spiral;
use crate::develop::walk::walk_face;
use crate::develop::DevelopFailure;
use crate::eval::Curve2;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Vec2};
use crate::nurbs::math::gamma;
use crate::prism::profile::Seg2;
use crate::{Result, SolidError};

const OP: &str = "develop::face";

/// A flat edge of the exact class: a line or a circular arc (`Seg2`), or a pcurve's image by a
/// linear chart (`Curve2` in the flat's (x, y)). Each exact kind carries the proved bound of its
/// two ends' rounding, `[start, end]`.
#[derive(Clone, Debug, PartialEq)]
pub enum FlatEdge {
    /// A line or an arc of the cone's exact class.
    Seg {
        /// The segment.
        seg: Seg2,
        /// The bound of each end's rounding, `[start, end]`. For an arc it also bounds the
        /// rounding of its data: the centre, the radius and `radius` times each angle.
        ends: [f64; 2],
    },
    /// The image of a pcurve by a linear chart.
    Curve {
        /// The image curve.
        curve: Curve2,
        /// The bound of each end's rounding, `[start, end]`.
        ends: [f64; 2],
        /// The largest bound of any control point's rounding.
        points: f64,
    },
    /// Cubic Hermite spans of the certified class, each within its own `bound` of the developed
    /// edge; `bound` the largest.
    Spans {
        /// The spans in parameter order.
        spans: Vec<FlatSpan>,
        /// The largest span bound.
        bound: f64,
    },
}

/// A developed face: for each loop, its edges' images in order, in the chart's flat frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatFace {
    /// The loops, in the face's order.
    pub loops: Vec<Vec<FlatEdge>>,
}

/// The pcurve run with its loop: itself for a forward use; for a backward one its control points
/// reversed and its knots negated and reversed, the same curve bit for bit.
#[must_use]
pub fn along(c: &Curve2, forward: bool) -> Curve2 {
    if forward {
        return c.clone();
    }
    match c {
        Curve2::Spline { knots, points } => Curve2::Spline {
            knots: knots.iter().rev().map(|k| -k).collect(),
            points: points.iter().rev().copied().collect(),
        },
        Curve2::RationalSpline { knots, homogeneous } => Curve2::RationalSpline {
            knots: knots.iter().rev().map(|k| -k).collect(),
            homogeneous: homogeneous.iter().rev().copied().collect(),
        },
    }
}

/// The reflection `(x, y) -> (x, -y)` of a point.
fn flip(p: Point2) -> Point2 {
    Vec2::new(p.x, -p.y)
}

/// The reflection of a vector.
fn flip_vec(v: Vec2) -> Vec2 {
    Vec2::new(v.x, -v.y)
}

/// The rounding a point gains under a rigid motion: two products, a sum and the shift per coordinate.
fn grow(m: &Rigid2, p: Point2) -> f64 {
    let s = m.shift();
    gamma(4) * (p.x.abs() + p.y.abs() + s.x.abs() + s.y.abs())
}

/// The largest rounding a rigid motion adds to a control point of `c`; a rational one's also
/// carries the division by its weight.
fn control_growth(m: &Rigid2, c: &Curve2) -> f64 {
    match c {
        Curve2::Spline { points, .. } => points
            .iter()
            .map(|p| grow(m, Vec2::from_array(*p)))
            .fold(0.0, f64::max),
        Curve2::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .map(|&[x, y, w]| {
                let p = Vec2::new(x / w, y / w);
                grow(m, p) + gamma(1) * l1(m.point(p))
            })
            .fold(0.0, f64::max),
    }
}

/// The rounding a rigid motion adds to the rate `d`, gamma(4) of its components' magnitudes.
fn grow_vector(d: Vec2) -> f64 {
    gamma(4) * (d.x.abs() + d.y.abs())
}

impl FlatEdge {
    /// The two ends' images and their proved rounding bounds.
    ///
    /// # Errors
    ///
    /// `NoExactImage` for an edge the chart does not make a line, arc or spline of.
    pub fn ends(&self) -> Result<([Point2; 2], [f64; 2])> {
        let f = flat_ends(self)?;
        Ok(([f.start, f.end], [f.start_bound, f.end_bound]))
    }

    /// The largest proved rounding bound of the edge's ends, or its largest span bound.
    #[must_use]
    pub fn bound(&self) -> f64 {
        match self {
            FlatEdge::Seg { ends: [a, b], .. } | FlatEdge::Curve { ends: [a, b], .. } => {
                (*a).max(*b)
            }
            FlatEdge::Spans { bound, .. } => *bound,
        }
    }

    /// The edge carried by a rigid motion, its ends' bounds grown by the rounding the motion adds.
    ///
    /// # Errors
    ///
    /// `NoExactImage` for an edge with no ends ([`FlatEdge::ends`]).
    pub fn moved(&self, m: &Rigid2) -> Result<FlatEdge> {
        let ([a, b], _) = self.ends()?;
        Ok(match self {
            FlatEdge::Seg {
                seg,
                ends: [ea, eb],
            } => {
                let turn = match seg {
                    Seg2::Arc {
                        center,
                        radius,
                        start,
                        sweep,
                    } => {
                        *radius * gamma(2) * (start.abs() + sweep.abs() + m.angle().abs())
                            + grow(m, *center)
                    }
                    _ => 0.0,
                };
                FlatEdge::Seg {
                    seg: m.seg(seg),
                    ends: [*ea + grow(m, a) + turn, *eb + grow(m, b) + turn],
                }
            }
            FlatEdge::Curve {
                curve,
                ends: [ea, eb],
                points,
            } => FlatEdge::Curve {
                curve: m.curve2(curve),
                ends: [*ea + grow(m, a), *eb + grow(m, b)],
                points: *points + control_growth(m, curve),
            },
            FlatEdge::Spans { spans, .. } => {
                let spans: Vec<FlatSpan> = spans
                    .iter()
                    .map(|sp| {
                        let FlatSpan {
                            t,
                            p: [p0, p1],
                            d: [d0, d1],
                            bound,
                        } = *sp;
                        FlatSpan {
                            t,
                            p: [m.point(p0), m.point(p1)],
                            d: [m.vector(d0), m.vector(d1)],
                            bound: bound
                                + grow(m, p0).max(grow(m, p1))
                                + (t[1] - t[0]) * grow_vector(d0).max(grow_vector(d1)),
                        }
                    })
                    .collect();
                let bound = spans.iter().map(|s| s.bound).fold(0.0, f64::max);
                FlatEdge::Spans { spans, bound }
            }
        })
    }

    /// The edge's image under the reflection `(x, y) -> (x, -y)`; its bounds and parameters kept.
    #[must_use]
    pub fn mirrored(&self) -> FlatEdge {
        match self {
            FlatEdge::Seg { seg, ends } => FlatEdge::Seg {
                seg: mirror_seg(seg),
                ends: *ends,
            },
            FlatEdge::Curve {
                curve,
                ends,
                points,
            } => FlatEdge::Curve {
                curve: mirror_curve(curve),
                ends: *ends,
                points: *points,
            },
            FlatEdge::Spans { spans, bound } => FlatEdge::Spans {
                spans: spans
                    .iter()
                    .map(|sp| {
                        let FlatSpan {
                            t,
                            p: [p0, p1],
                            d: [d0, d1],
                            bound,
                        } = *sp;
                        FlatSpan {
                            t,
                            p: [flip(p0), flip(p1)],
                            d: [flip_vec(d0), flip_vec(d1)],
                            bound,
                        }
                    })
                    .collect(),
                bound: *bound,
            },
        }
    }
}

/// A segment under the reflection `(x, y) -> (x, -y)`; an arc turns the other way.
fn mirror_seg(s: &Seg2) -> Seg2 {
    match s {
        Seg2::Line { a, b } => Seg2::Line {
            a: flip(*a),
            b: flip(*b),
        },
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => Seg2::Arc {
            center: flip(*center),
            radius: *radius,
            start: -*start,
            sweep: -*sweep,
        },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
            p0: flip(*p0),
            p1: flip(*p1),
            p2: flip(*p2),
            p3: flip(*p3),
        },
        Seg2::Conic { a, apex, b, w } => Seg2::Conic {
            a: flip(*a),
            apex: flip(*apex),
            b: flip(*b),
            w: *w,
        },
        Seg2::Bezier { n, p } => {
            let mut q = *p;
            for x in q.iter_mut().take(usize::from(*n) + 1) {
                *x = flip(*x);
            }
            Seg2::Bezier { n: *n, p: q }
        }
    }
}

/// A pcurve under the reflection `(u, v) -> (u, -v)`; the knots are kept.
fn mirror_curve(c: &Curve2) -> Curve2 {
    match c {
        Curve2::Spline { knots, points } => Curve2::Spline {
            knots: knots.clone(),
            points: points.iter().map(|&[x, y]| [x, -y]).collect(),
        },
        Curve2::RationalSpline { knots, homogeneous } => Curve2::RationalSpline {
            knots: knots.clone(),
            homogeneous: homogeneous
                .iter()
                .map(|&[h0, h1, h2]| [h0, -h1, h2])
                .collect(),
        },
    }
}

impl FlatFace {
    /// The face carried by a rigid motion, edge by edge; loops and their order kept.
    ///
    /// # Errors
    ///
    /// As [`FlatEdge::moved`].
    pub fn moved(&self, m: &Rigid2) -> Result<FlatFace> {
        Ok(FlatFace {
            loops: self
                .loops
                .iter()
                .map(|lp| lp.iter().map(|e| e.moved(m)).collect::<Result<Vec<_>>>())
                .collect::<Result<Vec<_>>>()?,
        })
    }

    /// The face's image under the reflection `(x, y) -> (x, -y)`, edge by edge.
    #[must_use]
    pub fn mirrored(&self) -> FlatFace {
        FlatFace {
            loops: self
                .loops
                .iter()
                .map(|lp| lp.iter().map(FlatEdge::mirrored).collect())
                .collect(),
        }
    }

    /// The largest rounding bound over every edge; `0` for a face with no edge.
    #[must_use]
    pub fn bound(&self) -> f64 {
        self.loops
            .iter()
            .flatten()
            .map(FlatEdge::bound)
            .fold(0.0, f64::max)
    }
}

/// Every loop of a face developed by its chart. Each pcurve is an event of its data: a straight
/// parameter segment maps to the chart's segment; on a cone, any other pcurve develops as spans
/// of the certified class, within `target` (read only there); on a plane or a cylinder, any other
/// pcurve maps by the chart's curve map.
///
/// # Errors
///
/// `NoLoops` for a face with no loop, or a loop with no edge; the chart's refusal for an edge
/// it does not keep (the cone's apex and behind-apex refusals); the spans' refusals on a cone.
pub fn develop_face(
    k: &Kernel,
    chart: &Chart,
    loops: &[Vec<Curve2>],
    target: f64,
) -> Result<FlatFace> {
    develop_face_within(k, chart, loops, target, 0.0)
}

/// [`develop_face`] of loops whose edges may miss each other by `reach` where they meet, beyond the
/// proved rounding of their ends: as far as the edges of a modelled face do, each within its own
/// tolerance of the true corner.
///
/// # Errors
///
/// As [`develop_face`].
pub fn develop_face_within(
    k: &Kernel,
    chart: &Chart,
    loops: &[Vec<Curve2>],
    target: f64,
    reach: f64,
) -> Result<FlatFace> {
    if loops.is_empty() || loops.iter().any(Vec::is_empty) {
        return Err(SolidError::develop(OP, DevelopFailure::NoLoops));
    }
    let loops = loops
        .iter()
        .map(|lp| {
            lp.iter()
                .map(|c| flat_edge(k, chart, c, target))
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    for (index, lp) in loops.iter().enumerate() {
        closed(index, lp, reach)?;
    }
    Ok(FlatFace { loops })
}

/// Every loop of a face on `flat`, a B-spline surface certified to lie flat, developed at `depth`
/// (the certified class): each edge as spans within `target`, walked from the first loop's first
/// edge, whose start is the flat's origin and whose heading is `+x`.
///
/// # Errors
///
/// The walk's refusals ([`walk_face`]): `NoLoops`, `NotFinite`, `OffSurface` for a pcurve off the
/// certified cells, `LoopOpen`, `VertexGap`, `NotCertified`, `Singular`.
pub fn develop_certified_face(
    k: &Kernel,
    flat: &Flat,
    depth: f64,
    loops: &[Vec<Curve2>],
    target: f64,
) -> Result<FlatFace> {
    let start = Pose {
        point: [Ivl::from(0.0), Ivl::from(0.0)],
        direction: [Ivl::from(1.0), Ivl::from(0.0)],
    };
    let walked = walk_face(k, flat, depth, loops, &start, target)?;
    Ok(FlatFace {
        loops: walked
            .loops
            .into_iter()
            .map(|l| {
                l.edges
                    .into_iter()
                    .map(|e| FlatEdge::Spans {
                        spans: e.spans,
                        bound: e.bound,
                    })
                    .collect()
            })
            .collect(),
    })
}

/// A point of an image and the proved bound of its own rounding.
type Sample = (Point2, f64);

fn no_image() -> SolidError {
    SolidError::develop(OP, DevelopFailure::NoExactImage)
}

fn apart(gap: f64, allowed: f64) -> SolidError {
    SolidError::develop(OP, DevelopFailure::ImagesApart { gap, allowed })
}

/// The edge run the other way, bit for bit (negation is exact, so no rounding is added).
fn reversed_edge(e: &FlatEdge) -> FlatEdge {
    match e {
        FlatEdge::Seg { seg, ends: [a, b] } => FlatEdge::Seg {
            seg: match seg {
                Seg2::Line { a, b } => Seg2::Line { a: *b, b: *a },
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                } => Seg2::Arc {
                    center: *center,
                    radius: *radius,
                    start: *start + *sweep,
                    sweep: -*sweep,
                },
                other => *other,
            },
            ends: [*b, *a],
        },
        FlatEdge::Curve {
            curve,
            ends: [a, b],
            points,
        } => FlatEdge::Curve {
            curve: along(curve, false),
            ends: [*b, *a],
            points: *points,
        },
        FlatEdge::Spans { spans, bound } => FlatEdge::Spans {
            spans: spans
                .iter()
                .rev()
                .map(|sp| FlatSpan {
                    t: [-sp.t[1], -sp.t[0]],
                    p: [sp.p[1], sp.p[0]],
                    d: [-sp.d[1], -sp.d[0]],
                    bound: sp.bound,
                })
                .collect(),
            bound: *bound,
        },
    }
}

/// The two ends of an image with their bounds.
fn end_samples(e: &FlatEdge) -> Result<Vec<Sample>> {
    let ([a, b], [ea, eb]) = e.ends()?;
    Ok(vec![(a, ea), (b, eb)])
}

/// The most a placement uncertainty moves any point of the disc about `center` of `radius`.
fn over_disc(u: &Uncertainty, center: Point2, radius: f64) -> f64 {
    // The lever's product with the radius and the sum.
    u.at(center) + u.lever * radius * (1.0 + gamma(2))
}

/// Two arcs one curve: at one parameter `s` in [0, 1] their points are
/// `ca + ra e(θa(s))` and `cb + rb e(θb(s))`, at most `|Δc| + |Δr| + rb |Δθ(s)|` apart
/// (`|e(α) − e(β)| ≤ |α − β|`), with `Δθ` linear in `s`, so largest at an end. The start angles are
/// compared modulo a turn; each arc's data is within its largest end bound (the ends are its data
/// evaluated).
fn arcs_agree(a: &FlatEdge, ua: &Uncertainty, b: &FlatEdge, ub: &Uncertainty) -> Result<()> {
    let (
        FlatEdge::Seg {
            seg:
                Seg2::Arc {
                    center: ca,
                    radius: ra,
                    start: sa,
                    sweep: wa,
                },
            ends: ea,
        },
        FlatEdge::Seg {
            seg:
                Seg2::Arc {
                    center: cb,
                    radius: rb,
                    start: sb,
                    sweep: wb,
                },
            ends: eb,
        },
    ) = (a, b)
    else {
        return Err(no_image());
    };
    let turn = std::f64::consts::TAU;
    let k = ((sa - sb) / turn).round();
    let d0 = sa - sb - k * turn;
    let d1 = d0 + (wa - wb);
    let gap = (*ca - *cb).length() + (ra - rb).abs() + rb * d0.abs().max(d1.abs());
    // The centres' difference and length (three), the radii's difference (one), the angles':
    // two differences, the turn's division, product and difference, the sum and the product.
    let rounding = gamma(3) * (l1(*ca) + l1(*cb))
        + gamma(1) * (ra + rb)
        + gamma(8) * rb * (sa.abs() + sb.abs() + wa.abs() + wb.abs() + (k * turn).abs())
        + gamma(3) * gap;
    let allowed = ea[0].max(ea[1])
        + eb[0].max(eb[1])
        + over_disc(ua, *ca, *ra)
        + over_disc(ub, *cb, *rb)
        + rounding;
    if !(gap <= allowed) {
        return Err(apart(gap, allowed));
    }
    Ok(())
}

/// An arc and a line one curve: the ends matched, and the arc within its sagitta
/// `2 r sin²(sweep/4)` of its chord (a minor arc; a major one lies within `2r`), which the arc's
/// data error (twice its largest end bound: the chord's ends and its points each move) must cover,
/// since the true curve is the line.
fn arc_against_line(
    arc: &FlatEdge,
    ua: &Uncertainty,
    line: &FlatEdge,
    ul: &Uncertainty,
) -> Result<()> {
    let FlatEdge::Seg {
        seg: Seg2::Arc { radius, sweep, .. },
        ends,
    } = arc
    else {
        return Err(no_image());
    };
    let sagitta = if sweep.abs() <= std::f64::consts::PI {
        let s = det::sin(*sweep / 4.0);
        2.0 * *radius * s * s
    } else {
        2.0 * *radius
    };
    // Each end within its own allowance, and the sagitta within the arc's data error: both hold
    // when the true curve is the line, and together bound the images' distance by their sum.
    compare(&end_samples(arc)?, ua, &end_samples(line)?, ul)?;
    // The quarter, the libm sine (two, as chart.rs counts it), its square and the two products.
    let allowed = 2.0 * ends[0].max(ends[1]) + gamma(6) * sagitta;
    if !(sagitta <= allowed) {
        return Err(apart(sagitta, allowed));
    }
    Ok(())
}

/// The control points of a spline or the Bézier points of spans, each with its bound.
fn control_samples(e: &FlatEdge) -> Result<Vec<Sample>> {
    match e {
        FlatEdge::Curve {
            curve: Curve2::Spline { points, .. },
            points: bound,
            ..
        } => Ok(points
            .iter()
            .map(|p| (Vec2::from_array(*p), *bound))
            .collect()),
        FlatEdge::Curve {
            curve: Curve2::RationalSpline { homogeneous, .. },
            points: bound,
            ..
        } => homogeneous
            .iter()
            .map(|&[x, y, w]| {
                if !(w > 0.0) {
                    return Err(no_image());
                }
                let p = Vec2::new(x / w, y / w);
                Ok((p, *bound + gamma(1) * l1(p)))
            })
            .collect(),
        FlatEdge::Spans { spans, .. } => {
            let mut out = Vec::new();
            for sp in spans {
                let Seg2::Cubic { p0, p1, p2, p3 } = sp.seg() else {
                    return Err(no_image());
                };
                let h = (sp.t[1] - sp.t[0]).abs();
                // The difference, the division by 3, the product and the sum.
                let hull = |p: Point2, d: Vec2| gamma(4) * (l1(p) + l1(d) * h);
                out.push((p0, sp.bound));
                out.push((p1, sp.bound + hull(p0, sp.d[0])));
                out.push((p2, sp.bound + hull(p3, sp.d[1])));
                out.push((p3, sp.bound));
            }
            Ok(out)
        }
        FlatEdge::Seg { .. } => Err(no_image()),
    }
}

/// The samples of `a` against those of `b`, pairwise: each within both bounds, both placement
/// uncertainties and the difference's rounding.
fn compare(a: &[Sample], ua: &Uncertainty, b: &[Sample], ub: &Uncertainty) -> Result<()> {
    if a.len() != b.len() {
        return Err(no_image());
    }
    for (&(p, ep), &(q, eq)) in a.iter().zip(b) {
        let gap = (p - q).length();
        let allowed = ep + eq + ua.at(p) + ub.at(q) + gamma(3) * (l1(p) + l1(q));
        if !(gap <= allowed) {
            return Err(apart(gap, allowed));
        }
    }
    Ok(())
}

/// The distance of `q` from the segment `[a, b]`, and the segment's point nearest it.
fn dist_to_segment(q: Point2, a: Point2, b: Point2) -> (f64, Point2) {
    let d = b - a;
    let l2 = d.dot(d);
    if !(l2 > 0.0) {
        return ((q - a).length(), a);
    }
    let s = ((q - a).dot(d) / l2).clamp(0.0, 1.0);
    let foot = a + d * s;
    ((q - foot).length(), foot)
}

/// Whether a spline's ends are its first and last control points: each end knot repeated
/// degree + 1 times.
fn clamped(c: &Curve2) -> bool {
    let (knots, count) = match c {
        Curve2::Spline { knots, points } => (knots, points.len()),
        Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.len()),
    };
    let Some(order) = knots.len().checked_sub(count) else {
        return false;
    };
    order > 0
        && knots.len() >= 2 * order
        && knots.iter().take(order).all(|k| Some(k) == knots.first())
        && knots
            .iter()
            .rev()
            .take(order)
            .all(|k| Some(k) == knots.last())
}

/// Two splines lie on one knot vector (and, rational, on equal positive weights).
fn same_knots(a: &Curve2, b: &Curve2) -> Result<()> {
    let bits = |k: &[f64]| k.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    let same = match (a, b) {
        (
            Curve2::Spline {
                knots: ka,
                points: pa,
            },
            Curve2::Spline {
                knots: kb,
                points: pb,
            },
        ) => bits(ka) == bits(kb) && pa.len() == pb.len(),
        (
            Curve2::RationalSpline {
                knots: ka,
                homogeneous: ha,
            },
            Curve2::RationalSpline {
                knots: kb,
                homogeneous: hb,
            },
        ) => {
            bits(ka) == bits(kb)
                && ha.len() == hb.len()
                && ha
                    .iter()
                    .zip(hb)
                    .all(|(x, y)| x[2].to_bits() == y[2].to_bits() && x[2] > 0.0)
        }
        _ => false,
    };
    if same {
        Ok(())
    } else {
        Err(no_image())
    }
}

/// A spline's or spans' control points against a line: every one within the allowance of the
/// segment, and the ends matched.
fn against_line(c: &FlatEdge, uc: &Uncertainty, line: &FlatEdge, ul: &Uncertainty) -> Result<()> {
    compare(&end_samples(c)?, uc, &end_samples(line)?, ul)?;
    let ([a, b], [ea, eb]) = line.ends()?;
    let line_bound = ea.max(eb);
    for (q, own) in control_samples(c)? {
        let (gap, foot) = dist_to_segment(q, a, b);
        // The projection's five roundings, the foot's two and the distance's two.
        let allowed =
            own + line_bound + uc.at(q) + ul.at(foot) + gamma(9) * (l1(q) + 2.0 * (l1(a) + l1(b)));
        if !(gap <= allowed) {
            return Err(apart(gap, allowed));
        }
    }
    Ok(())
}

/// Whether the image is a line.
fn is_line(e: &FlatEdge) -> bool {
    matches!(
        e,
        FlatEdge::Seg {
            seg: Seg2::Line { .. },
            ..
        }
    )
}

/// Proves two images of one edge one curve where they lie: `b` runs along `a`, or against it
/// when `reversed`; `ua` and `ub` are the placement uncertainties of the faces they belong to.
/// By the kinds of the two images:
/// - line against line: the two ends (the difference of two segments is largest at an end);
/// - arc against arc: their data, centre, radius and angles (see `arcs_agree`);
/// - arc against line: the ends, and the arc's sagitta within the arc's own data error;
/// - spline against spline on one knot vector (equal positive weights if rational): the control
///   points pairwise, whose largest distance bounds the curves' (the difference is the spline of
///   the differences, and a convex combination is no longer than its longest term);
/// - spans against spans on the same parameter ranges: their Bézier points pairwise;
/// - spline or spans against a line: every control point within the allowance of the
///   segment (the curve lies in the hull of its control points), and the ends matched.
///
/// # Errors
///
/// `NoExactImage` for any other pair, splines on different knots or weights, or an unclamped
/// spline (its ends are not its end control points); `ImagesApart`
/// at the first compared point past what the bounds, the uncertainties and the rounding allow.
pub fn same_image(
    a: &FlatEdge,
    ua: &Uncertainty,
    b: &FlatEdge,
    ub: &Uncertainty,
    reversed: bool,
) -> Result<()> {
    let b = if reversed {
        reversed_edge(b)
    } else {
        b.clone()
    };
    match (a, &b) {
        (
            FlatEdge::Seg {
                seg: Seg2::Line { .. },
                ..
            },
            FlatEdge::Seg {
                seg: Seg2::Line { .. },
                ..
            },
        ) => compare(&end_samples(a)?, ua, &end_samples(&b)?, ub),
        (
            FlatEdge::Seg {
                seg: Seg2::Arc { .. },
                ..
            },
            FlatEdge::Seg {
                seg: Seg2::Arc { .. },
                ..
            },
        ) => arcs_agree(a, ua, &b, ub),
        (
            FlatEdge::Seg {
                seg: Seg2::Arc { .. },
                ..
            },
            line,
        ) if is_line(line) => arc_against_line(a, ua, line, ub),
        (
            line,
            FlatEdge::Seg {
                seg: Seg2::Arc { .. },
                ..
            },
        ) if is_line(line) => arc_against_line(&b, ub, line, ua),
        (FlatEdge::Curve { curve: ca, .. }, FlatEdge::Curve { curve: cb, .. }) => {
            same_knots(ca, cb)?;
            compare(&end_samples(a)?, ua, &end_samples(&b)?, ub)?;
            compare(&control_samples(a)?, ua, &control_samples(&b)?, ub)
        }
        (FlatEdge::Spans { spans: sa, .. }, FlatEdge::Spans { spans: sb, .. }) => {
            let same = sa.len() == sb.len()
                && sa.iter().zip(sb).all(|(x, y)| {
                    x.t[0].to_bits() == y.t[0].to_bits() && x.t[1].to_bits() == y.t[1].to_bits()
                });
            if !same {
                return Err(no_image());
            }
            compare(&control_samples(a)?, ua, &control_samples(&b)?, ub)
        }
        (FlatEdge::Curve { .. } | FlatEdge::Spans { .. }, line) if is_line(line) => {
            against_line(a, ua, line, ub)
        }
        (line, FlatEdge::Curve { .. } | FlatEdge::Spans { .. }) if is_line(line) => {
            against_line(&b, ub, line, ua)
        }
        _ => Err(no_image()),
    }
}

/// The loop closes in the flat: each edge's end is the next edge's start (the loop's last edge to
/// its first), to within the two ends' proved bounds: each end's own rounding for a line, arc or
/// curve, and the spans' bounds for developed spans. The gap refuses it `LoopOpen`; the turn is not
/// measured here, so it is 0.
fn closed(index: usize, lp: &[FlatEdge], reach: f64) -> Result<()> {
    let ends = lp.iter().map(flat_ends).collect::<Result<Vec<_>>>()?;
    for (edge, next) in ends.iter().zip(ends.iter().cycle().skip(1)) {
        let gap = (edge.end - next.start).length();
        if gap > edge.end_bound + next.start_bound + reach {
            return Err(SolidError::develop(
                OP,
                DevelopFailure::LoopOpen {
                    index,
                    gap,
                    turn: 0.0,
                },
            ));
        }
    }
    Ok(())
}

/// The start and the end of a flat edge, each with the proved bound on its rounding. A flat edge
/// the chart does not make a line, arc or spline of is refused as no exact image.
struct FlatEnds {
    start: Point2,
    end: Point2,
    start_bound: f64,
    end_bound: f64,
}

fn flat_ends(e: &FlatEdge) -> Result<FlatEnds> {
    let no_image = || SolidError::develop(OP, DevelopFailure::NoExactImage);
    let exact = |(start, end): (Point2, Point2), [start_bound, end_bound]: [f64; 2]| FlatEnds {
        start,
        end,
        start_bound,
        end_bound,
    };
    // A spline's ends are its end control points only on clamped knots.
    if let FlatEdge::Curve { curve, .. } = e {
        if !clamped(curve) {
            return Err(no_image());
        }
    }
    Ok(match e {
        FlatEdge::Seg {
            seg: Seg2::Line { a, b },
            ends,
        } => exact((*a, *b), *ends),
        FlatEdge::Seg {
            seg:
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                },
            ends,
        } => {
            let at = |t: f64| {
                let (s, c) = det::sin_cos(t);
                *center + Vec2::new(c, s) * *radius
            };
            exact((at(*start), at(*start + *sweep)), *ends)
        }
        FlatEdge::Seg { .. } => return Err(no_image()),
        FlatEdge::Curve {
            curve: Curve2::Spline { points, .. },
            ends,
            ..
        } => match (points.first(), points.last()) {
            (Some(&[x0, y0]), Some(&[x1, y1])) => {
                exact((Vec2::new(x0, y0), Vec2::new(x1, y1)), *ends)
            }
            _ => return Err(no_image()),
        },
        FlatEdge::Curve {
            curve: Curve2::RationalSpline { homogeneous, .. },
            ends,
            ..
        } => match (homogeneous.first(), homogeneous.last()) {
            (Some(&[x0, y0, w0]), Some(&[x1, y1, w1])) if w0 != 0.0 && w1 != 0.0 => exact(
                (Vec2::new(x0 / w0, y0 / w0), Vec2::new(x1 / w1, y1 / w1)),
                *ends,
            ),
            _ => return Err(no_image()),
        },
        FlatEdge::Spans { spans, bound } => match (spans.first(), spans.last()) {
            (Some(first), Some(last)) => {
                let [a, _] = first.p;
                let [_, b] = last.p;
                exact((a, b), [*bound, *bound])
            }
            _ => return Err(no_image()),
        },
    })
}

/// The flat image of one pcurve: a segment when it is straight and the chart keeps it exact,
/// else the curve's image: its curve map off a cone, its spans within `target` on one.
///
/// # Errors
///
/// The chart's refusal for a curve it does not keep (the cone's apex and behind-apex refusals);
/// the spans' refusals on a cone.
pub fn flat_edge(k: &Kernel, chart: &Chart, c: &Curve2, target: f64) -> Result<FlatEdge> {
    match (chart.cone(), straight(c)) {
        (None, Some([a, b])) => {
            let (seg, ends) = chart.segment(a, b)?;
            Ok(FlatEdge::Seg { seg, ends })
        }
        (None, None) => Ok(FlatEdge::Curve {
            curve: chart.curve2(c)?,
            ends: chart.curve_end_bounds(c)?,
            points: chart.curve_points_bound(c)?,
        }),
        (Some(_), Some([a, b])) if a[0] == b[0] || a[1] == b[1] => {
            let (seg, ends) = chart.segment(a, b)?;
            Ok(FlatEdge::Seg { seg, ends })
        }
        (Some(_), _) => {
            let (spans, bound) = spiral::develop_cone_edge(k, chart, c, target)?;
            Ok(FlatEdge::Spans { spans, bound })
        }
    }
}

/// The two end points of a straight parameter segment, a degree-1 B-spline with two control
/// points (four knots); `None` for any other pcurve.
fn straight(c: &Curve2) -> Option<[[f64; 2]; 2]> {
    match c {
        Curve2::Spline { knots, points } if knots.len() == 4 => match points.as_slice() {
            [a, b] => Some([*a, *b]),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::{Frame, Surface};
    use crate::math::{det, Vec2, HALF_PI};
    use crate::nurbs::math::gamma;
    use crate::prism::profile::Loop2;
    use std::f64::consts::PI;

    fn std_frame() -> Frame {
        Frame {
            origin: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        }
    }

    fn cyl(radius: f64) -> Surface {
        Surface::Cylinder {
            frame: std_frame(),
            radius,
        }
    }

    fn cone(radius_at_origin: f64, half_angle: f64) -> Surface {
        Surface::Cone {
            frame: std_frame(),
            radius_at_origin,
            half_angle,
        }
    }

    fn seg(a: [f64; 2], b: [f64; 2]) -> Curve2 {
        Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![a, b],
        }
    }

    /// The four straight pcurves of the parameter rectangle, in order.
    fn rect(u0: f64, u1: f64, v0: f64, v1: f64) -> Vec<Curve2> {
        vec![
            seg([u0, v0], [u1, v0]),
            seg([u1, v0], [u1, v1]),
            seg([u1, v1], [u0, v1]),
            seg([u0, v1], [u0, v0]),
        ]
    }

    fn line_of(e: &FlatEdge) -> (Vec2, Vec2) {
        match e {
            FlatEdge::Seg {
                seg: Seg2::Line { a, b },
                ..
            } => (*a, *b),
            other => panic!("not a line: {other:?}"),
        }
    }

    fn segs_of(edges: &[FlatEdge]) -> Vec<Seg2> {
        edges
            .iter()
            .map(|e| match e {
                FlatEdge::Seg { seg, .. } => *seg,
                FlatEdge::Curve { .. } | FlatEdge::Spans { .. } => panic!("not a segment"),
            })
            .collect()
    }

    /// The start and the end of a flat segment.
    fn ends(s: &Seg2) -> (Vec2, Vec2) {
        match *s {
            Seg2::Line { a, b } => (a, b),
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let (s0, c0) = det::sin_cos(start);
                let (s1, c1) = det::sin_cos(start + sweep);
                (
                    center + Vec2::new(c0, s0) * radius,
                    center + Vec2::new(c1, s1) * radius,
                )
            }
            ref other => panic!("not a line or an arc: {other:?}"),
        }
    }

    /// Each segment's end is the next one's start, within 1e-12 of their size.
    fn assert_closed(segs: &[Seg2]) {
        for (i, s) in segs.iter().enumerate() {
            let next = &segs[(i + 1) % segs.len()];
            let (_, end) = ends(s);
            let (start, _) = ends(next);
            let tol = 1e-12 * end.length().max(1.0);
            assert!(
                (end - start).length() <= tol,
                "segment {i} ends at {end:?}, next starts at {start:?}"
            );
        }
    }

    /// A face of a cylinder: its rectangle lies flat as the unrolled rectangle, with its four
    /// lines meeting end to end (the same doubles).
    #[test]
    fn a_cylinders_rectangle_lies_flat_as_its_unrolled_rectangle() {
        let chart = Chart::of(&cyl(10.0), 0.0).unwrap();
        let flat = develop_face(
            &Kernel::default(),
            &chart,
            &[rect(0.0, HALF_PI, 0.0, 5.0)],
            1e-6,
        )
        .unwrap();
        let [edges] = flat.loops.as_slice() else {
            panic!("not one loop");
        };
        assert_eq!(line_of(&edges[0]).0, Vec2::ZERO);
        for pair in edges.windows(2) {
            assert_eq!(line_of(&pair[0]).1, line_of(&pair[1]).0);
        }
        let area = Loop2 {
            segs: segs_of(edges),
        }
        .signed_area()
        .unwrap();
        let want = 5.0 * PI * 5.0;
        assert!((area.value - want).abs() <= area.bound + 1e-12 * want);

        let deep = Chart::of(&cyl(10.0), 1.0).unwrap();
        let flat = develop_face(
            &Kernel::default(),
            &deep,
            &[rect(0.0, HALF_PI, 0.0, 5.0)],
            1e-6,
        )
        .unwrap();
        let area = Loop2 {
            segs: segs_of(&flat.loops[0]),
        }
        .signed_area()
        .unwrap();
        let want = 11.0 / 2.0 * PI * 5.0;
        assert!((area.value - want).abs() <= area.bound + 1e-12 * want);
    }

    /// A cone's band lies flat as a sector of an annulus: its two parallels are arcs, its two
    /// rulings lines, and the loop is closed with the sector's signed area.
    #[test]
    fn a_cones_band_lies_flat_as_a_sector_of_an_annulus() {
        let chart = Chart::of(&cone(1.0, 0.4), 0.0).unwrap();
        let flat = develop_face(
            &Kernel::default(),
            &chart,
            &[rect(0.0, HALF_PI, 0.0, 2.0)],
            1e-6,
        )
        .unwrap();
        let segs = segs_of(&flat.loops[0]);
        let kinds: Vec<bool> = segs.iter().map(|s| matches!(s, Seg2::Arc { .. })).collect();
        assert_eq!(kinds, vec![true, false, true, false]);
        assert_closed(&segs);

        let sin = det::sin(0.4);
        let phi = HALF_PI * sin;
        let rho0 = 1.0 / sin;
        let rho1 = (1.0 + 2.0 * det::tan(0.4)) / sin;
        let want = phi / 2.0 * (rho1 * rho1 - rho0 * rho0);
        let area = Loop2 { segs }.signed_area().unwrap();
        assert!((area.value - want).abs() <= area.bound + 1e-12 * want);
    }

    /// A cone's band at parameters that are not dyadic closes in the flat: its arcs' rounded ends
    /// are within their proved bounds of the rulings' starts.
    #[test]
    fn a_cones_band_at_inexact_parameters_closes_in_the_flat() {
        let chart = Chart::of(&cone(1.0, 0.4), 0.0).unwrap();
        let flat = develop_face(
            &Kernel::default(),
            &chart,
            &[rect(0.1, 0.9, 0.2, 0.8)],
            1e-6,
        )
        .unwrap();
        assert_eq!(flat.loops.len(), 1);
    }

    /// A ruling to the apex ends at the flat's origin exactly, and a depth that puts the
    /// apex's far end behind the neutral surface's apex is refused.
    #[test]
    fn a_ruling_to_the_apex_ends_at_the_flat_origin() {
        let chart = Chart::of(&cone(0.0, 0.4), 0.0).unwrap();
        let flat = develop_face(
            &Kernel::default(),
            &chart,
            &[vec![
                seg([0.3, 2.0], [0.3, 0.0]),
                seg([0.3, 0.0], [0.3, 2.0]),
            ]],
            1e-6,
        )
        .unwrap();
        let (_, b) = line_of(&flat.loops[0][0]);
        assert_eq!(b, Vec2::ZERO);

        let past = Chart::of(&cone(0.0, 0.4), -0.1).unwrap();
        match develop_face(
            &Kernel::default(),
            &past,
            &[vec![seg([0.3, 2.0], [0.3, 0.0])]],
            1e-6,
        ) {
            Err(e) => assert!(matches!(
                e.develop_failure(),
                Some(DevelopFailure::PastApex { .. })
            )),
            Ok(_) => panic!("a point past the apex was laid flat"),
        }
    }

    /// A planar face's quadratic spline edge maps by its control points, and its straight
    /// edge stays a line.
    #[test]
    fn a_planes_spline_edge_maps_by_its_controls() {
        let plane = Surface::Plane {
            origin: [0.0, 0.0, 0.0],
            u_axis: [2.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        };
        let chart = Chart::of(&plane, 0.0).unwrap();
        let spline = Curve2::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![[0.0, 0.0], [1.0, 1.0], [2.0, 0.0]],
        };
        let flat = develop_face(
            &Kernel::default(),
            &chart,
            &[vec![spline, seg([2.0, 0.0], [0.0, 0.0])]],
            1e-6,
        )
        .unwrap();
        let [e0, e1] = flat.loops[0].as_slice() else {
            panic!("not two edges");
        };
        match e0 {
            FlatEdge::Curve {
                curve: Curve2::Spline { points, .. },
                ..
            } => {
                assert_eq!(points, &vec![[0.0, 0.0], [2.0, 1.0], [4.0, 0.0]]);
            }
            other => panic!("not a polynomial curve: {other:?}"),
        }
        assert_eq!(line_of(e1), (Vec2::new(4.0, 0.0), Vec2::new(0.0, 0.0)));
    }

    /// A cone's face with a spiral edge lies flat: its parallel is an arc, its ruling a line, and
    /// the spiral's spans start and end at the line's end and the arc's start.
    #[test]
    fn a_cones_face_with_a_spiral_edge_lies_flat() {
        let k = Kernel::default();
        let chart = Chart::of(&cone(1.0, 0.4), 0.0).unwrap();
        let spiral = seg([1.0, 1.0], [0.0, 0.0]);
        let boundary = vec![
            seg([0.0, 0.0], [1.0, 0.0]),
            seg([1.0, 0.0], [1.0, 1.0]),
            spiral,
        ];
        let flat = develop_face(&k, &chart, &[boundary], 1e-6).unwrap();
        let [edges] = flat.loops.as_slice() else {
            panic!("not one loop");
        };
        let [arc, line, FlatEdge::Spans { spans, bound }] = edges.as_slice() else {
            panic!("not an arc, a line and spans: {edges:?}");
        };
        let FlatEdge::Seg {
            seg: arc_seg @ Seg2::Arc { .. },
            ..
        } = arc
        else {
            panic!("the parallel is not an arc: {arc:?}");
        };
        let (arc_start, _) = ends(arc_seg);
        let (_, line_end) = line_of(line);
        let first = spans.first().expect("a span");
        let last = spans.last().expect("a span");
        let slack = bound + gamma(64) * (1.0 + det::tan(0.4)) / det::sin(0.4);
        assert!((first.point(first.t[0]) - line_end).length() <= slack);
        assert!((last.point(last.t[1]) - arc_start).length() <= slack);
    }

    /// A face with no loop, and a loop with no edge, have no boundary to lay flat: both are refused.
    #[test]
    fn a_face_with_no_boundary_is_refused_no_loop() {
        let chart = Chart::of(&cyl(10.0), 0.0).unwrap();
        match develop_face(&Kernel::default(), &chart, &[], 1e-6) {
            Err(e) => assert_eq!(e.develop_failure(), Some(&DevelopFailure::NoLoops)),
            Ok(_) => panic!("a face with no loop was laid flat"),
        }
    }

    #[test]
    fn a_face_with_no_boundary_is_refused_empty_loop() {
        let chart = Chart::of(&cyl(10.0), 0.0).unwrap();
        match develop_face(
            &Kernel::default(),
            &chart,
            &[rect(0.0, HALF_PI, 0.0, 5.0), vec![]],
            1e-6,
        ) {
            Err(e) => assert_eq!(e.develop_failure(), Some(&DevelopFailure::NoLoops)),
            Ok(_) => panic!("a loop with no edge was laid flat"),
        }
    }

    /// The two circles of a cylinder's band, each one edge round the seam, are refused open.
    #[test]
    fn a_cylinders_band_round_its_seam_is_refused_open() {
        let chart = Chart::of(&cyl(10.0), 0.0).unwrap();
        let seam = vec![
            vec![seg([0.0, 0.0], [2.0 * PI, 0.0])],
            vec![seg([2.0 * PI, 5.0], [0.0, 5.0])],
        ];
        match develop_face(&Kernel::default(), &chart, &seam, 1e-6) {
            Err(e) => assert!(matches!(
                e.develop_failure(),
                Some(DevelopFailure::LoopOpen { index: 0, .. })
            )),
            Ok(_) => panic!("a band's loop round its seam was laid flat"),
        }
    }

    /// A backward use's pcurve runs the other way as the same curve: points reversed, knots negated.
    #[test]
    fn a_backward_use_runs_its_pcurve_the_other_way() {
        let c = Curve2::Spline {
            knots: vec![0.0, 0.0, 2.0, 2.0],
            points: vec![[1.0, 0.0], [1.0, 5.0]],
        };
        assert_eq!(along(&c, true), c);
        assert_eq!(
            along(&c, false),
            Curve2::Spline {
                knots: vec![-2.0, -2.0, -0.0, -0.0],
                points: vec![[1.0, 5.0], [1.0, 0.0]],
            }
        );
        let r = Curve2::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![[1.0, 0.0, 1.0], [0.5, 0.5, 0.5], [0.0, 1.0, 1.0]],
        };
        assert_eq!(along(&along(&r, false), false), r);
    }

    /// A moved span's bound grows by the rounding of its rotated end rates, though its end points
    /// are the origin.
    #[test]
    fn a_moved_span_bound_carries_the_rate_rounding() {
        use crate::develop::rigid::Rigid2;
        let span = FlatSpan {
            t: [0.0, 1.0],
            p: [Vec2::ZERO, Vec2::ZERO],
            d: [Vec2::new(1.0, 0.0), Vec2::new(0.0, 2.0)],
            bound: 0.0,
        };
        let e = FlatEdge::Spans {
            spans: vec![span],
            bound: 0.0,
        };
        let FlatEdge::Spans { bound, .. } = e.moved(&Rigid2::turn(0.3)).unwrap() else {
            panic!("not spans");
        };
        assert!(bound > 0.0, "{bound}");
    }

    /// A flat edge moved by a quarter turn and a shift ends where its ends move to, within its bounds.
    #[test]
    fn a_flat_edge_moves_with_its_ends() {
        use crate::develop::rigid::Rigid2;
        let m = Rigid2::turn(HALF_PI).then(&Rigid2::shifted(Vec2::new(10.0, 0.0)));
        let e = FlatEdge::Seg {
            seg: Seg2::Line {
                a: Vec2::new(0.0, 0.0),
                b: Vec2::new(4.0, 0.0),
            },
            ends: [0.0, 0.0],
        };
        let ([a, b], [ea, eb]) = e.moved(&m).unwrap().ends().unwrap();
        assert!((a - Vec2::new(10.0, 0.0)).length() <= ea + 1e-15);
        assert!((b - Vec2::new(10.0, 4.0)).length() <= eb);
        assert!(eb > 0.0 && eb < 1e-13);
        let face = FlatFace {
            loops: vec![vec![e.clone()]],
        };
        assert_eq!(
            face.moved(&Rigid2::IDENTITY).unwrap().loops[0][0]
                .ends()
                .unwrap()
                .0,
            e.ends().unwrap().0
        );
        assert_eq!(face.bound(), 0.0);
    }

    /// Images with one chord are one curve only as one arc: a line is not the arc over it (its
    /// sagitta 1), an arc is not its mirror image (a turn apart), and an arc run back is itself.
    #[test]
    fn images_with_one_chord_are_one_curve_only_as_one_arc() {
        let n = &Uncertainty::NONE;
        // An arc's ends carry their sine's and cosine's rounding.
        let seg = |seg| FlatEdge::Seg {
            seg,
            ends: [1e-15, 1e-15],
        };
        let line = seg(Seg2::Line {
            a: Vec2::new(0.0, 0.0),
            b: Vec2::new(2.0, 0.0),
        });
        let arc = |start: f64, sweep: f64| {
            seg(Seg2::Arc {
                center: Vec2::new(1.0, 0.0),
                radius: 1.0,
                start,
                sweep,
            })
        };
        let over = arc(PI, -PI);
        let under = arc(PI, PI);
        let back = arc(0.0, PI);
        let apart = |r: Result<()>| match r.unwrap_err().develop_failure() {
            Some(DevelopFailure::ImagesApart { gap, .. }) => *gap,
            other => panic!("{other:?}"),
        };
        assert!((apart(same_image(&line, n, &over, n, false)) - 1.0).abs() <= 1e-12);
        assert!((apart(same_image(&over, n, &under, n, false)) - 2.0 * PI).abs() <= 1e-12);
        same_image(&over, n, &back, n, true).unwrap();
        same_image(&line, n, &line, n, false).unwrap();
        let shifted = seg(Seg2::Line {
            a: Vec2::new(0.0, 0.0),
            b: Vec2::new(2.0, 1e-3),
        });
        assert!(apart(same_image(&line, n, &shifted, n, false)) >= 1e-3);
        let curve = FlatEdge::Curve {
            curve: Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![[0.0, 0.0], [2.0, 0.0]],
            },
            ends: [0.0, 0.0],
            points: 0.0,
        };
        same_image(&line, n, &curve, n, false).unwrap();
        same_image(&curve, n, &line, n, false).unwrap();
        assert_eq!(
            same_image(&over, n, &curve, n, false)
                .unwrap_err()
                .develop_failure(),
            Some(&DevelopFailure::NoExactImage)
        );
    }

    /// Splines on one knot vector are one curve by their control points, run either way.
    #[test]
    fn curves_on_one_knot_vector_are_one_curve_by_their_control_points() {
        let n = &Uncertainty::NONE;
        let make = |knots: Vec<f64>, mid: f64| FlatEdge::Curve {
            curve: Curve2::Spline {
                knots,
                points: vec![[0.0, 0.0], [1.0, 1.0 + mid], [2.0, -1.0], [3.0, 0.0]],
            },
            ends: [1e-15; 2],
            points: 1e-15,
        };
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let a = make(knots.clone(), 0.0);
        same_image(&a, n, &a, n, false).unwrap();
        match same_image(&a, n, &make(knots.clone(), 1e-3), n, false)
            .unwrap_err()
            .develop_failure()
        {
            Some(DevelopFailure::ImagesApart { gap, .. }) => assert!((gap - 1e-3).abs() <= 1e-12),
            other => panic!("{other:?}"),
        }
        let FlatEdge::Curve {
            curve,
            ends,
            points,
        } = &a
        else {
            panic!("not a curve");
        };
        let back = FlatEdge::Curve {
            curve: along(curve, false),
            ends: [ends[1], ends[0]],
            points: *points,
        };
        same_image(&a, n, &back, n, true).unwrap();
        assert_eq!(
            same_image(
                &a,
                n,
                &make(vec![0.0, 0.0, 0.0, 0.0, 2.0, 2.0, 2.0, 2.0], 0.0),
                n,
                false
            )
            .unwrap_err()
            .develop_failure(),
            Some(&DevelopFailure::NoExactImage)
        );
    }

    /// Spans on one node set are one curve by their Bézier points, and a line by its hull.
    #[test]
    fn spans_on_one_node_set_are_one_curve_by_their_hull() {
        let n = &Uncertainty::NONE;
        let one = Vec2::new(1.0, 0.0);
        let spans = |t: [[f64; 2]; 2], d0: Vec2| FlatEdge::Spans {
            spans: vec![
                FlatSpan {
                    t: t[0],
                    p: [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)],
                    d: [d0, one],
                    bound: 1e-12,
                },
                FlatSpan {
                    t: t[1],
                    p: [Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)],
                    d: [one, one],
                    bound: 1e-12,
                },
            ],
            bound: 1e-12,
        };
        let a = spans([[0.0, 1.0], [1.0, 2.0]], one);
        let line = FlatEdge::Seg {
            seg: Seg2::Line {
                a: Vec2::new(0.0, 0.0),
                b: Vec2::new(2.0, 0.0),
            },
            ends: [0.0, 0.0],
        };
        same_image(&a, n, &a, n, false).unwrap();
        same_image(&a, n, &reversed_edge(&a), n, true).unwrap();
        same_image(&a, n, &line, n, false).unwrap();
        same_image(&line, n, &a, n, false).unwrap();
        let bent = spans([[0.0, 1.0], [1.0, 2.0]], Vec2::new(1.0, 0.3));
        match same_image(&bent, n, &line, n, false)
            .unwrap_err()
            .develop_failure()
        {
            Some(DevelopFailure::ImagesApart { gap, .. }) => assert!((gap - 0.1).abs() <= 1e-12),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            same_image(&a, n, &spans([[0.0, 0.5], [0.5, 2.0]], one), n, false)
                .unwrap_err()
                .develop_failure(),
            Some(&DevelopFailure::NoExactImage)
        );
    }

    /// An unclamped spline's ends are not its end control points: it has no ends to compare, and
    /// against a line it is refused though its control points lie on the line.
    #[test]
    fn an_unclamped_spline_against_a_line_is_refused() {
        let n = &Uncertainty::NONE;
        let line = FlatEdge::Seg {
            seg: Seg2::Line {
                a: Vec2::new(0.0, 0.0),
                b: Vec2::new(3.0, 0.0),
            },
            ends: [0.0; 2],
        };
        let uniform = FlatEdge::Curve {
            curve: Curve2::Spline {
                knots: (0..8).map(f64::from).collect(),
                points: vec![[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [3.0, 0.0]],
            },
            ends: [0.0; 2],
            points: 0.0,
        };
        assert_eq!(
            same_image(&uniform, n, &line, n, false)
                .unwrap_err()
                .develop_failure(),
            Some(&DevelopFailure::NoExactImage)
        );
        assert_eq!(
            uniform.ends().unwrap_err().develop_failure(),
            Some(&DevelopFailure::NoExactImage)
        );
        assert_eq!(
            uniform
                .moved(&Rigid2::IDENTITY)
                .unwrap_err()
                .develop_failure(),
            Some(&DevelopFailure::NoExactImage)
        );
    }

    /// An arc on its line's ends whose sagitta passes twice its ends' bound is apart, though the
    /// sagitta is within the sum of that bound and the ends' own allowances.
    #[test]
    fn an_arc_against_a_line_meets_each_allowance_on_its_own() {
        let n = &Uncertainty::NONE;
        let (e, sagitta) = (1e-3, 3e-3);
        let radius = (1.0 + sagitta * sagitta) / (2.0 * sagitta);
        let below = radius - sagitta;
        let phi = det::atan2(below, 1.0);
        let arc = FlatEdge::Seg {
            seg: Seg2::Arc {
                center: Vec2::new(1.0, -below),
                radius,
                start: PI - phi,
                sweep: -(PI - 2.0 * phi),
            },
            ends: [e, e],
        };
        let line = FlatEdge::Seg {
            seg: Seg2::Line {
                a: Vec2::new(0.0, 0.0),
                b: Vec2::new(2.0, 0.0),
            },
            ends: [e, e],
        };
        match same_image(&arc, n, &line, n, false)
            .unwrap_err()
            .develop_failure()
        {
            Some(DevelopFailure::ImagesApart { gap, .. }) => {
                assert!((gap - sagitta).abs() <= 1e-12, "{gap}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// Two arcs are compared by their data: the two ways round between one pair of ends differ by
    /// a whole turn of angle, and an arc with two more turns, whose ends and middle are the
    /// same points, is apart.
    #[test]
    fn arcs_are_compared_by_their_data() {
        let n = &Uncertainty::NONE;
        let arc = |center: Vec2, radius: f64, start: f64, sweep: f64| FlatEdge::Seg {
            seg: Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            },
            ends: [1e-9; 2],
        };
        let gap = |r: Result<()>| match r.unwrap_err().develop_failure() {
            Some(DevelopFailure::ImagesApart { gap, .. }) => *gap,
            other => panic!("{other:?}"),
        };
        let a = arc(Vec2::ZERO, 1.0, -0.75 * PI, 1.5 * PI);
        let b = arc(Vec2::ZERO, 1.0, -0.75 * PI, -0.5 * PI);
        assert!((gap(same_image(&a, n, &b, n, false)) - 2.0 * PI).abs() <= 1e-12);
        same_image(&a, n, &a, n, false).unwrap();
        // The same arc with two more turns: its ends and its middle are the same points, its
        // quarter points opposite, so no comparison of the three samples tells them apart.
        let once = arc(Vec2::ZERO, 1.0, 0.3, 1.0);
        let thrice = arc(Vec2::ZERO, 1.0, 0.3, 1.0 + 4.0 * PI);
        assert!((gap(same_image(&once, n, &thrice, n, false)) - 4.0 * PI).abs() <= 1e-12);
    }

    /// Mirroring twice is the identity, and an arc mirrored turns the other way about its mirrored centre.
    #[test]
    fn a_flat_face_mirrored_twice_is_itself() {
        let arc = FlatEdge::Seg {
            seg: Seg2::Arc {
                center: Vec2::new(1.0, 2.0),
                radius: 3.0,
                start: 0.5,
                sweep: 1.0,
            },
            ends: [1e-15, 2e-15],
        };
        let line = FlatEdge::Seg {
            seg: Seg2::Line {
                a: Vec2::new(0.0, 1.0),
                b: Vec2::new(2.0, -1.0),
            },
            ends: [0.0, 0.0],
        };
        let face = FlatFace {
            loops: vec![vec![arc, line]],
        };
        let once = face.mirrored();
        assert_eq!(
            once.loops[0][0],
            FlatEdge::Seg {
                seg: Seg2::Arc {
                    center: Vec2::new(1.0, -2.0),
                    radius: 3.0,
                    start: -0.5,
                    sweep: -1.0,
                },
                ends: [1e-15, 2e-15],
            }
        );
        assert_eq!(once.mirrored(), face);
    }
}
