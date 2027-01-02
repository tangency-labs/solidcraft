//! (not upstream) A curve's arc length as a certified enclosure: the exact length of the
//! curve as defined lies in the returned [`Bracket`], rounding included.
//!
//! Upstream: none (#3184). [`Curve::length`] integrates the speed with an adaptive
//! quadrature whose steps are accepted on an estimate, so it has no error bound; a caller
//! that refuses on a length compares against this bracket instead.
//!
//! | Rust                             | Kind                                              |
//! |----------------------------------|---------------------------------------------------|
//! | [`Curve::length_bound`]          | a line, a circular arc, a B-spline (rational or not) |
//! | [`Curve::proved_length_at_most`] | the enclosure above, settled rather than narrowed |
//! | [`bspline_centroid_enclosure`]   | certified arc-length centroid box of a B-spline   |
//!
//! **Settling a limit.** [`Curve::proved_length_at_most`] asks the same enclosure whether the
//! length is at most a limit, and it stops as soon as the pieces settle that: an enclosure whose
//! lower end is past the limit proves the length is more than it, and one whose upper end is
//! within it proves the length is at most. The work-limited predicate uses the chord and
//! tangent cone directly. Asking [`Curve::length_bound`] for a bracket no wider
//! than the limit instead answers the same, but a curve far longer than the limit never gets
//! there: it halves to [`MAX_PIECES`] (a piece may carry no upper end at all) and is refused.
//!
//! **A line**: the distance between its ends, each known to `gamma_3` of its size (`P0 + t D`).
//!
//! **A circular arc** (an ellipse whose radii agree): `r` times its angle, the angle summed
//! over pieces between its knots, halved, each less than a quarter turn, as `2 asin(c / 2r)`
//! of the piece's chord `c`.
//!
//! **A B-spline** (and an ellipse whose radii differ, a parabola, a hyperbola, by their
//! B-spline), piece by piece over sub-intervals of its knot spans. A piece's homogeneous
//! Bezier control points are read off the span by blossoming on the piece's own interval
//! (not subdivided from the span's, so their rounding does not grow with the subdivision).
//! Its length is at least its chord `c`, the shortest path between its ends, and at most
//! `c / cos phi`: the curve's tangent `C' = (A' W - A W') / W^2` points into the cone of the
//! Bernstein coefficients of `A' W - A W'` (`W > 0`, the basis non-negative), so every
//! element of length is at most `phi` from the chord's direction, `phi` the widest angle
//! between the chord and a coefficient, and its projection on the chord, `c` in all, is at
//! least `cos phi` of it. The cone is taken from the Bernstein coefficients of
//! `A' W - A W'`, whose direction is the tangent's since `W^2 > 0`. A piece whose cone
//! reaches a quarter turn from its chord is never bounded above: it is split. The piece whose bracket is widest is halved until the brackets'
//! widths sum to the width asked or the pieces reach their count ([`MAX_PIECES`]); the
//! bracket is then returned as it stands, wider than asked but still certified. A piece's
//! `phi` falls with its length, so `c / cos phi - c` falls with its cube and the total width
//! with the square of the piece length; each piece also carries its ends' rounding, which
//! halving does not narrow, so the halving stops where the widest piece's narrowable part
//! is no more than its rounding (measured: a bracket 4.9e-9 wide, 16384 pieces, on a
//! rational arc of length 4 at the origin; 5.6e-9 on a cubic).
//! For a piece of degree up to 16 (rational or not) with speed proved positive, Simpson's
//! rule with an interval remainder also bounds its length (`length_bound/simpson.rs`). Its
//! remainder falls with the fifth power of the piece length, the total with the fourth, so a
//! halving narrows it about 16 times where the cone's narrows 4 times: a long, winding curve
//! (a helix of many turns) reaches a narrow bracket within [`MAX_PIECES`], and many fewer
//! pieces need to carry the rounding of their control points.
//! A piece no longer than its points' rounding has neither a cone nor a speed proved positive, and
//! no halving gives it one: an interval that ends a hair past a knot leaves such a piece (#45388).
//! Its length is at most the largest Bernstein coefficient of `A' W - A W'` over the least `W^2`,
//! rounding included, which is about that rounding, and it is kept with that upper end.
//!
//! **Rounding.** The points are taken in difference form, `w_s (P_s - P_0)` on a span (to
//! `2u` relative by Kahan's products), so that their rounding scales with the span's size,
//! not with its distance from the origin. A level of the blossom is `z = (1 - a) x + a y`,
//! `a = (u - l) / (h - l)` with `u` a piece's end and `l <= u <= h` knots (#14434): a piece
//! lies within its knot span `[t_j, t_(j+1)]` (refused, named, if not), and every level's
//! knots `l <= t_j`, `h >= t_(j+1)`, so `a` lies in `[0, 1]`. `u`, `l` and `h` are doubles,
//! exact, so each of the two differences and the quotient rounds once relative to its own
//! result: the computed `a` is within `gamma_3 a` of `a`, and `1 - a`, rounded once more,
//! within `gamma_3 a (1 + u) + u (1 - a)` of `1 - a` (`u` here the unit roundoff). The two
//! products and the sum add `gamma_2` of `|x| (1 - a) + |y| a`, so with `M` at least `|x|`
//! and `|y|` a level with exact inputs is within `M (2 gamma_3 + u gamma_3) + gamma_2 M (1 +
//! gamma_7) <= gamma_9 M` of `z` (`gamma_a + gamma_b + gamma_a gamma_b <= gamma_(a+b)`). Its
//! inputs' errors `E` carry through the combination, whose coefficients are at most 1 and sum
//! to 1, unamplified: `E_r <= (1 + gamma_9) E_(r-1) + gamma_9 M`, and `M` stays the span's
//! largest point or weight (every level is a convex combination of the last). From the
//! difference form's `E_0 = gamma_3 M`, the `p` levels give `E_p <= gamma_(9p+3) M` for a
//! point, and from exact weights `gamma_(9p) w_max` for a weight, a polynomial span's
//! (weights 1) too, as its points are divided by the weights as computed. (No term in the
//! knots' size: no difference of them is formed from a rounded value.) A blossomed weight is
//! then at least `w_min`, the span's least less that rounding, and a Euclidean end is known
//! to `(e + |X| e_w) / w_min` plus `gamma_2` of it; a chord to twice that times `sqrt3` plus `gamma_4` of
//! itself, and its direction to the `asin` of that over its length. A coefficient of the
//! cone is a combination of weight 1 of products of the points' differences and weights:
//! its inputs' rounding carries in through the products, its own arithmetic to
//! `gamma_(4p + 8)` of its terms, and its direction to the `asin` of that over its length.
//! The arc's ends are the curve's evaluation, known to `gamma_(16 (p + 2)) |P|` (a few ulps
//! for each of the rational evaluation's operations), and `asin` and the
//! products to `gamma_8` of the result; the sums to `gamma_n` of their size.
//!
//! Deviations: not a port. Other kinds (offset, composite, iso, projected and
//! curve-on-surface curves, a Hermite curve) are refused `Unsupported`: no estimate stands
//! in for a bound. No recursion; the pieces are a queue bounded by [`MAX_PIECES`].

use crate::curve::curve::{Curve, CurveKind};
use crate::error::curve::CurveFailure;
use crate::error::query::QueryFailure;
use crate::error::{Failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::PI;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};
use crate::surface::side::Bracket;
use cad_geom::interval::{norm3_upper, round_up, Ivl};

mod simpson;

const OP: &str = "curve::length_bound";

/// The most pieces a B-spline's bracket is halved into before it is returned as it stands.
pub const MAX_PIECES: usize = 1 << 16;

impl Curve {
    /// The arc length over `interval`, certified: the exact length lies in the bracket.
    /// `width` is the widest bracket asked: a B-spline's pieces are halved until the
    /// bracket is that narrow, or until no halving narrows it (the widest piece is mostly
    /// its own rounding), or they reach [`MAX_PIECES`]. A bracket that cannot be as narrow
    /// as asked because of its rounding (a line's or an arc's as found, a B-spline's at
    /// that stop) is refused, naming the narrowest it proves; one still wider than asked at
    /// [`MAX_PIECES`] is refused, naming the width it reached. A returned bracket is always
    /// at most `width` wide.
    ///
    /// # Errors
    ///
    /// [`CurveFailure::LengthBelowFloor`] (a [`SolidError::Failed`]) for a width below the
    /// narrowest its rounding allows, [`CurveFailure::LengthPastPieceCap`] for one the
    /// curve would need more than [`MAX_PIECES`] for; `Unsupported` for a kind it does not
    /// enclose (module docs); `InvalidInput` for an interval or width that is not finite,
    /// or a malformed curve; those of the evaluations and the parameter conversions.
    pub fn length_bound(&self, k: &Kernel, interval: &Extent1d, width: f64) -> Result<Bracket> {
        self.length_reached(k, interval, width)?.accepted()
    }

    /// The narrowest length bracket reached for `width`, whether or not it is that narrow: the
    /// bracket [`Curve::length_bound`] would return, or the one it refuses with its reason. A
    /// caller whose own result is judged against its accuracy, not each bracket's width (the
    /// arc-length enclosure, [`Curve::enclose_parameter_at_length`]), takes the bracket as it
    /// stands: it is certified either way.
    ///
    /// # Errors
    ///
    /// As [`Curve::length_bound`], except the refusals for a width not reached.
    pub(crate) fn length_reached(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        width: f64,
    ) -> Result<Reached> {
        let (a, b) = (interval.min(), interval.max());
        if !(a.is_finite() && b.is_finite() && width.is_finite() && width >= 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "an interval or width not finite",
            ));
        }
        if b - a <= 0.0 {
            return Ok(Reached {
                bracket: Bracket {
                    lower: 0.0,
                    upper: 0.0,
                },
                refusal: None,
            });
        }
        match self.kind() {
            CurveKind::Line(_) => {
                let (p, q) = (self.evaluate_point(k, a)?, self.evaluate_point(k, b)?);
                // a line's point is `P0 + t D`: one product and one sum, so each end is within
                // gamma_3 of its size of the exact point
                let e = gamma(3) * (1.0 + p.max_dimension().max(q.max_dimension()));
                let chord = (q - p).length();
                let slack = 2.0 * 3.0_f64.sqrt() * e + gamma(4) * chord;
                Ok(at_floor(
                    Bracket {
                        lower: (chord - slack).max(0.0),
                        upper: chord + slack,
                    },
                    width,
                    1,
                ))
            }
            CurveKind::Ellipse(el) if el.is_circle() => {
                let (bracket, pieces) =
                    arc_bound(k, self, el.base(), el.x_radius().max(el.y_radius()), a, b)?;
                Ok(at_floor(bracket, width, pieces))
            }
            CurveKind::Ellipse(el) => spline_bound(k, el.base(), a, b, width),
            CurveKind::BSpline(c) => spline_bound(k, c, a, b, width),
            CurveKind::Parabola(c) => spline_bound(k, c.base(), a, b, width),
            CurveKind::Hyperbola(c) => spline_bound(k, c.base(), a, b, width),
            _ => Err(SolidError::Unsupported {
                operation: OP,
                reason: "no certified length for this curve kind",
            }),
        }
    }

    /// Not upstream: whether the arc length over `interval` is at most `limit`, certified,
    /// stopping as soon as the enclosure settles it (module docs): `Some(true)`
    /// where the length is proved at most `limit`, `Some(false)` where it is proved more.
    ///
    /// `most` bounds the work: a B-spline's pieces are halved at most that many times (and never
    /// past [`MAX_PIECES`]). `None` where neither end settles it within that: a kind it does not
    /// enclose (module docs), or a B-spline whose pieces reach `most` or whose widest piece is
    /// mostly its own rounding. Never a guess: `None` is "no bound settles it here", so a caller
    /// asks within the work it can spend and reads `None` as "not proved", never as "no".
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an interval or limit that is not finite, or a malformed curve; those
    /// of the evaluations and the parameter conversions.
    pub fn proved_length_at_most(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        limit: f64,
        most: usize,
    ) -> Result<Option<bool>> {
        let (a, b) = (interval.min(), interval.max());
        if !(a.is_finite() && b.is_finite() && limit.is_finite() && limit >= 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "an interval or limit not finite",
            ));
        }
        if b - a <= 0.0 {
            return Ok(Some(true));
        }
        let bracket = match self.kind() {
            CurveKind::Line(_) => {
                let (p, q) = (self.evaluate_point(k, a)?, self.evaluate_point(k, b)?);
                // as `length_bound`'s line: one product and one sum per end
                let e = gamma(3) * (1.0 + p.max_dimension().max(q.max_dimension()));
                let chord = (q - p).length();
                let slack = 2.0 * 3.0_f64.sqrt() * e + gamma(4) * chord;
                Bracket {
                    lower: (chord - slack).max(0.0),
                    upper: chord + slack,
                }
            }
            CurveKind::Ellipse(el) if el.is_circle() => {
                arc_bound(k, self, el.base(), el.x_radius().max(el.y_radius()), a, b)?.0
            }
            CurveKind::Ellipse(el) => return spline_at_most(k, el.base(), a, b, limit, most),
            CurveKind::BSpline(c) => return spline_at_most(k, c, a, b, limit, most),
            CurveKind::Parabola(c) => return spline_at_most(k, c.base(), a, b, limit, most),
            CurveKind::Hyperbola(c) => return spline_at_most(k, c.base(), a, b, limit, most),
            _ => return Ok(None),
        };
        Ok(settles(bracket, limit))
    }
}

impl Curve {
    /// Not upstream (#17098): whether `self` over `interval` and `other` over
    /// `other_interval` are proved within `budget` of each other: every point of each within
    /// `budget` of a point of the other (their Hausdorff distance), rounding included.
    ///
    /// A curve of length at most `L` whose ends are `c` apart lies in the ellipse with its
    /// ends as foci and major axis `L` (the sum of a point's distances to the ends is at most
    /// the length through it), every point of which is within the semi-minor axis
    /// `b = sqrt(L^2 - c^2) / 2` of the chord between the ends; and every point of the chord
    /// is within `b` of the curve, which crosses the chord's normal plane there inside that
    /// ellipse. So each curve is within its `b` of its chord, and the two chords, paired end
    /// to end either way round, within the larger end distance of each other (the triangle
    /// inequality along both segments). `L` is [`Curve::length_bound`]'s upper end, asked as
    /// narrow as the budget needs; an end is a line's [`Line::segment_over`](crate::curve::line::Line::segment_over)
    /// point, or an evaluated point within its degree's rounding (module docs). `false` when
    /// no bound fits the budget: a kind without a certified length or end, a length bracket
    /// that cannot be that narrow, or curves farther apart.
    ///
    /// # Errors
    ///
    /// Those of the evaluations; cancellation and unported callees of the length bound
    /// (its refusals and unsupported kinds are `false`).
    pub fn proved_within(
        &self,
        k: &Kernel,
        interval: &Extent1d,
        other: &Curve,
        other_interval: &Extent1d,
        budget: f64,
    ) -> Result<bool> {
        if !(budget.is_finite() && budget > 0.0) {
            return Ok(false);
        }
        let (Some(a), Some(b)) = (
            self.ends_with_rounding(k, interval)?,
            other.ends_with_rounding(k, other_interval)?,
        ) else {
            return Ok(false);
        };
        let dist = |p: Vec3, q: Vec3| {
            crate::nurbs::crv_deviation::norm_up(p.x - q.x, p.y - q.y, p.z - q.z)
                .map(|d| d * (1.0 + gamma(2)))
        };
        let (Some(a0b0), Some(a1b1), Some(a0b1), Some(a1b0)) = (
            dist(a.0, b.0),
            dist(a.1, b.1),
            dist(a.0, b.1),
            dist(a.1, b.0),
        ) else {
            return Ok(false);
        };
        let ends = a0b0.max(a1b1).min(a0b1.max(a1b0)) + 2.0 * (a.2 + b.2);
        // what is left of the budget for the two curves' distances to their chords
        let room = (budget - ends) / (2.0 * (1.0 + gamma(4)));
        if room.is_nan() || room <= 0.0 {
            return Ok(false);
        }
        for (curve, ivl, (p, q, e)) in [(self, interval, a), (other, other_interval, b)] {
            let Some(chord) = dist(p, q) else {
                return Ok(false);
            };
            // the exact chord is at least the computed one less both ends' rounding
            let chord = ((chord - 2.0 * e) * (1.0 - gamma(4))).max(0.0);
            // the longest length whose semi-minor axis is `room`
            let longest = (chord * chord + 4.0 * room * room).sqrt() * (1.0 - gamma(4));
            let width = longest - chord;
            if width.is_nan() || width <= 0.0 {
                return Ok(false);
            }
            let upper = match curve.length_bound(k, ivl, width) {
                Ok(bracket) => bracket.upper,
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Err(_) => return Ok(false),
            };
            let semi_minor =
                ((upper * upper - chord * chord).max(0.0)).sqrt() * 0.5 * (1.0 + gamma(4));
            if semi_minor.is_nan() || semi_minor > room {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The ends of `self` over `interval` and how far each can be from the exact one: a
    /// line's [`Line::segment_over`](crate::curve::line::Line::segment_over), the
    /// B-spline-based kinds' evaluated ends within their degree's rounding; `None` for
    /// another kind or a line end without a bound.
    pub(crate) fn ends_with_rounding(
        &self,
        k: &Kernel,
        interval: &Extent1d,
    ) -> Result<Option<(Vec3, Vec3, f64)>> {
        let degree = match self.kind() {
            CurveKind::Line(l) => {
                return Ok(l
                    .segment_over(interval)
                    .map(|[(p, ep), (q, eq)]| (p, q, ep.max(eq))));
            }
            CurveKind::Ellipse(el) => el.base().degree()?,
            CurveKind::BSpline(c) => c.degree()?,
            CurveKind::Parabola(c) => c.base().degree()?,
            CurveKind::Hyperbola(c) => c.base().degree()?,
            _ => return Ok(None),
        };
        let p = self.evaluate_point(k, interval.min())?;
        let q = self.evaluate_point(k, interval.max())?;
        let e = evaluation_rounding(degree, p.max_dimension().max(q.max_dimension()));
        Ok(e.is_finite().then_some((p, q, e)))
    }
}

/// How far an evaluated point of a curve of degree `p` and size `size` can be from the
/// exact one (module docs).
fn evaluation_rounding(p: usize, size: f64) -> f64 {
    gamma(16 * (p + 2)) * (1.0 + size)
}

/// The unique knots of `c` strictly inside `(a, b)`, with `a` and `b`: the pieces lie in
/// one knot span each.
fn breaks(c: &BSplineCurve, a: f64, b: f64) -> Result<Vec<f64>> {
    let (unique, _) = c.knots(None)?;
    let mut out = vec![a];
    out.extend(unique.into_iter().filter(|&t| t > a && t < b));
    out.push(b);
    Ok(out)
}

/// A circular arc of radius `r` over `[a, b]` of `curve`, whose B-spline is `base`: its
/// pieces between knots, halved, each less than a quarter turn, summed as `2 r asin(c /
/// 2r)` of their chords (module docs), with the count of those pieces.
fn arc_bound(
    k: &Kernel,
    curve: &Curve,
    base: &BSplineCurve,
    r: f64,
    a: f64,
    b: f64,
) -> Result<(Bracket, usize)> {
    if !(r.is_finite() && r > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a radius not finite and positive",
        ));
    }
    let p = base.degree()?;
    let mut ends = Vec::new();
    for w in breaks(base, a, b)?.windows(2) {
        let [lo, hi] = w else { continue };
        ends.push(*lo);
        ends.push(0.5 * (lo + hi));
    }
    ends.push(b);
    let points = ends
        .iter()
        .map(|&t| curve.evaluate_point(k, t))
        .collect::<Result<Vec<_>>>()?;
    let size = points.iter().fold(0.0_f64, |m, x| m.max(x.max_dimension()));
    let e = evaluation_rounding(p, size);
    let (mut lower, mut upper) = (0.0_f64, 0.0_f64);
    for w in points.windows(2) {
        let [x, y] = w else { continue };
        let c = (*y - *x).length();
        // the chord to its points' rounding and its own
        let slack = 2.0 * 3.0_f64.sqrt() * e + gamma(4) * c;
        let angle = |c: f64| 2.0 * det::asin((c / (2.0 * r)).clamp(0.0, 1.0));
        let (lo, hi) = (angle((c - slack).max(0.0)), angle(c + slack));
        if hi >= 0.5 * PI {
            // a piece of a quarter turn or more: the halving did not reach the knots'
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "an arc piece of a quarter turn or more",
            });
        }
        lower += r * lo;
        upper += r * hi;
    }
    let n = points.len() + 8;
    Ok((
        Bracket {
            lower: (lower * (1.0 - gamma(n))).max(0.0),
            upper: upper * (1.0 + gamma(n)),
        },
        points.len().saturating_sub(1),
    ))
}

/// One piece `[a, b]` of a knot span, with its bracket.
struct Piece {
    a: f64,
    b: f64,
    lower: f64,
    upper: f64,
    /// The part of the width halving narrows (the cone's `c / cos phi - c`, the width of the
    /// quadrature remainder or the largest coefficient of a piece that is mostly rounding). The
    /// rest is rounding, which halving does not narrow.
    geometric: f64,
}

/// A homogeneous point `(x w, y w, z w, w)` in difference form.
#[derive(Clone, Copy)]
struct H {
    x: Vec3,
    w: f64,
}

/// Maximum B-spline degree kept inline on the stack in [`Span`] (zero heap allocations for
/// degree <= 7, covering all standard linear, quadratic, cubic, and quintic CAD curves).
const SPAN_INLINE_P: usize = 7;
const SPAN_INLINE_PTS: usize = SPAN_INLINE_P + 1;
const SPAN_INLINE_KNOTS: usize = 2 * SPAN_INLINE_P;

/// Inline-or-heap storage for [`Span`]'s `p + 1` homogeneous difference control points.
#[allow(clippy::large_enum_variant)]
enum SpanPoints {
    Inline {
        len: usize,
        data: [H; SPAN_INLINE_PTS],
    },
    Heap(Vec<H>),
}

impl SpanPoints {
    fn as_slice(&self) -> &[H] {
        match self {
            Self::Inline { len, data } => data.get(..*len).unwrap_or(&[]),
            Self::Heap(v) => v.as_slice(),
        }
    }
}

/// Inline-or-heap storage for [`Span`]'s `2 * p` local knots `t_(j-p+1) ..= t_(j+p)`.
enum SpanKnots {
    Inline {
        len: usize,
        data: [f64; SPAN_INLINE_KNOTS],
    },
    Heap(Vec<f64>),
}

impl SpanKnots {
    fn as_slice(&self) -> &[f64] {
        match self {
            Self::Inline { len, data } => data.get(..*len).unwrap_or(&[]),
            Self::Heap(v) => v.as_slice(),
        }
    }
}

/// Whether `raw` is already bit-for-bit identical to expanding `(unique, mult)` from
/// `nurbs_crv::get_knots` (i.e. all knots are finite and no two distinct consecutive unique
/// knots lie within `scaled_zero()`, so `get_knots` would not snap any knot value).
pub(crate) fn raw_knots_exact(raw: &[f64]) -> bool {
    let tol = crate::geom::tol::scaled_zero();
    let mut prev_unique: Option<f64> = None;
    for &u in raw {
        if !u.is_finite() {
            return false;
        }
        match prev_unique {
            Some(last) if u == last => {}
            Some(last) if crate::geom::tol::in_tol(last - u, tol) => return false,
            None | Some(_) => prev_unique = Some(u),
        }
    }
    true
}

/// The knot span `j` of a B-spline of degree `p` (rational or not): its control points in
/// homogeneous difference form, `w_s (P_s - P_0)` and `w_s`, its local knots, and the
/// rounding of the points and weights read off it by blossoming.
pub(crate) struct Span {
    p: usize,
    /// The span's first control point `P_0`, Euclidean, which the difference form is taken
    /// from.
    origin: Vec3,
    /// Per-component rounding of `origin` (`gamma_1 |origin_k|` when `w0 != 1`, zero otherwise).
    origin_err: Vec3,
    /// The knots `t_(j-p+1) ..= t_(j+p)`.
    knots: SpanKnots,
    /// The knot span `[t_j, t_(j+1)]`: a piece within it is blossomed to the rounding bound.
    start: f64,
    end: f64,
    points: SpanPoints,
    /// The rounding of a homogeneous difference point read off the span (module docs).
    rounding: f64,
    /// The rounding of a weight read off the span.
    rounding_w: f64,
    /// A lower bound of the weights blossomed on the span: its least weight (every exact
    /// weight there is a convex combination of its weights) less their rounding.
    w_min: f64,
}

/// `a b - c d` by Kahan's algorithm: within `2u` relative of the exact value, barring
/// underflow (as `nurbs::b_spline_curve::speed` forms the span's difference points).
fn difference_of_products(a: f64, b: f64, c: f64, d: f64) -> f64 {
    let cd = c * d;
    let error = c.mul_add(d, -cd);
    a.mul_add(b, -cd) - error
}

impl Span {
    /// [`Self::of`] for a curve whose `knots` are [exact](raw_knots_exact) and do not decrease
    /// (the caller has checked both), the span found by bisection.
    pub(crate) fn of_searchable(c: &BSplineCurve, knots: &[f64], mid: f64) -> Result<Self> {
        let nurb = c.nurb_ref()?;
        let cpts = nurb.cpts();
        // the last knot not above `mid`, as `of` finds it
        let j = knots
            .partition_point(|&t| t <= mid)
            .checked_sub(1)
            .zip(cpts.len().checked_sub(1))
            .map(|(j, last)| j.min(last))
            .ok_or_else(|| SolidError::invalid_input(OP, "a malformed B-spline"))?;
        Self::from_window(nurb.degree(), cpts, knots, j)
    }

    /// The knot span of `c` that holds `[lo, hi]`, a piece between two of its [`breaks`]. The
    /// middle of two neighbouring doubles can round up to `hi`, which may be the next span's knot.
    fn over(c: &BSplineCurve, lo: f64, hi: f64) -> Result<Self> {
        let mid = 0.5 * (lo + hi);
        Self::of(c, if mid < hi { mid } else { lo })
    }

    /// The knot span of `c` that holds `mid`.
    pub(crate) fn of(c: &BSplineCurve, mid: f64) -> Result<Self> {
        let nurb = c.nurb_ref()?;
        let p = nurb.degree();
        let cpts = nurb.cpts();
        let knt = nurb.knot_vector()?;
        let raw_knots = knt.knots();
        let expanded_knots: Vec<f64>;
        let knots: &[f64] = if raw_knots_exact(raw_knots) {
            raw_knots
        } else {
            let (unique, mult) = c.knots(None)?;
            let mut v = Vec::new();
            for (t, m) in unique.iter().zip(&mult) {
                for _ in 0..*m {
                    v.push(*t);
                }
            }
            expanded_knots = v;
            &expanded_knots
        };
        let bad = || SolidError::invalid_input(OP, "a malformed B-spline");
        let last = cpts.len().checked_sub(1).ok_or_else(bad)?;
        let j = knots
            .iter()
            .rposition(|&t| t <= mid)
            .ok_or_else(bad)?
            .min(last);
        Self::from_window(p, cpts, knots, j)
    }

    /// Construct a span from its local window around knot span index `j` (`[t_j, t_(j+1)]`)
    /// in already-expanded `knots` and `cpts`.
    fn from_window(p: usize, cpts: &[CPoint], knots: &[f64], j: usize) -> Result<Self> {
        let bad = || SolidError::invalid_input(OP, "a malformed B-spline");
        let first = j.checked_sub(p).ok_or_else(bad)?;
        let span = cpts.get(first..=j).ok_or_else(bad)?;
        let c0 = *span.first().ok_or_else(bad)?;
        let rational = c0.w != NOW;
        if span.iter().any(|c| (c.w != NOW) != rational) {
            return Err(bad());
        }
        let z = |c: &CPoint| if c.z == NOZ { 0.0 } else { c.z };
        let w0 = if rational { c0.w } else { 1.0 };
        let make_h = |c: &CPoint| -> Result<H> {
            let w = if rational { c.w } else { 1.0 };
            if !(w.is_finite() && w > 0.0) {
                return Err(SolidError::invalid_input(OP, "a weight is not positive"));
            }
            // w_s (P_s - P_0) = (h_s w_0 - h_0 w_s) / w_0, to 2u relative
            let x = Vec3::new(
                difference_of_products(c.x, w0, c0.x, w) / w0,
                difference_of_products(c.y, w0, c0.y, w) / w0,
                difference_of_products(z(c), w0, z(&c0), w) / w0,
            );
            Ok(H { x, w })
        };
        let points = if span.len() <= SPAN_INLINE_PTS {
            let mut data = [H {
                x: Vec3::ZERO,
                w: 1.0,
            }; SPAN_INLINE_PTS];
            for (dst, c) in data.iter_mut().zip(span) {
                *dst = make_h(c)?;
            }
            SpanPoints::Inline {
                len: span.len(),
                data,
            }
        } else {
            let mut v = Vec::new();
            for c in span {
                v.push(make_h(c)?);
            }
            SpanPoints::Heap(v)
        };
        let local_slice = (j + 1)
            .checked_sub(p)
            .and_then(|s| knots.get(s..=j + p))
            .ok_or_else(bad)?;
        let local = if local_slice.len() <= SPAN_INLINE_KNOTS {
            let mut data = [0.0_f64; SPAN_INLINE_KNOTS];
            for (dst, &src) in data.iter_mut().zip(local_slice) {
                *dst = src;
            }
            SpanKnots::Inline {
                len: local_slice.len(),
                data,
            }
        } else {
            SpanKnots::Heap(local_slice.to_vec())
        };
        let pts_slice = points.as_slice();
        let size = pts_slice.iter().fold(0.0_f64, |m, h| m.max(h.x.length()));
        let (w_min, w_max) = pts_slice
            .iter()
            .fold((f64::INFINITY, 0.0_f64), |(lo, hi), h| {
                (lo.min(h.w), hi.max(h.w))
            });
        // the knot span [t_j, t_(j+1)]: every level's knots l <= t_j and h >= t_(j+1)
        let (Some(&start), Some(&end)) = (local_slice.get(p.wrapping_sub(1)), local_slice.get(p))
        else {
            return Err(bad());
        };
        if !(start.is_finite() && end.is_finite() && end > start) {
            return Err(bad());
        }
        // a level moves a coordinate by at most gamma_9 of the span's largest, p levels
        // gamma_(9p), from the difference form's gamma_3 (module docs, #14434)
        let levels = p.checked_mul(9).ok_or_else(bad)?;
        let rounding = gamma(levels.checked_add(3).ok_or_else(bad)?) * size;
        // (a polynomial span's weights are 1, but blossomed to the same bound: its points
        // are divided by them as computed)
        let rounding_w = gamma(levels) * w_max;
        if !(rounding.is_finite() && rounding_w.is_finite()) {
            return Err(bad());
        }
        let w_min = w_min - rounding_w;
        if !(w_min.is_finite() && w_min > 0.0) {
            return Err(bad());
        }
        let origin = Vec3::new(c0.x / w0, c0.y / w0, z(&c0) / w0);
        if !(origin.x.is_finite() && origin.y.is_finite() && origin.z.is_finite()) {
            return Err(SolidError::query(OP, QueryFailure::BoundOverflows));
        }
        let origin_err = if rational && w0 != 1.0 {
            Vec3::new(
                gamma(1) * origin.x.abs(),
                gamma(1) * origin.y.abs(),
                gamma(1) * origin.z.abs(),
            )
        } else {
            Vec3::ZERO
        };
        Ok(Self {
            p,
            origin,
            origin_err,
            knots: local,
            start,
            end,
            points,
            rounding,
            rounding_w,
            w_min,
        })
    }

    /// The blossom `b(a, ..., a, b, ..., b)` (`a_count` copies of `a` followed by `p - a_count`
    /// copies of `b`) on this span (de Boor's levels), homogeneous, operating on a stack buffer
    /// for `p <= SPAN_INLINE_P`.
    fn blossom_ab(&self, a: f64, b: f64, a_count: usize) -> H {
        let p = self.p;
        let knots = self.knots.as_slice();
        let pts = self.points.as_slice();
        let run = |d: &mut [H]| -> H {
            for r in 1..=p {
                let ur = if r - 1 < a_count { a } else { b };
                for i in (r..=p).rev() {
                    // global i is j - p + i; its knots t_(j-p+i) and t_(j+1+i-r)
                    let (Some(&lo), Some(&hi)) = (knots.get(i - 1), knots.get(i + p - r)) else {
                        continue;
                    };
                    let alpha = if hi > lo { (ur - lo) / (hi - lo) } else { 0.0 };
                    let (Some(&x), Some(&y)) = (d.get(i - 1), d.get(i)) else {
                        continue;
                    };
                    if let Some(slot) = d.get_mut(i) {
                        *slot = H {
                            x: x.x * (1.0 - alpha) + y.x * alpha,
                            w: x.w * (1.0 - alpha) + y.w * alpha,
                        };
                    }
                }
            }
            d.get(p).copied().unwrap_or(H {
                x: Vec3::ZERO,
                w: 1.0,
            })
        };
        if p <= SPAN_INLINE_P {
            let mut d = [H {
                x: Vec3::ZERO,
                w: 1.0,
            }; SPAN_INLINE_PTS];
            for (dst, &src) in d.iter_mut().zip(pts) {
                *dst = src;
            }
            run(&mut d)
        } else {
            let mut d = pts.to_vec();
            run(&mut d)
        }
    }

    /// The homogeneous Bezier control points of the curve on `[a, b]` within this span.
    fn bezier(&self, a: f64, b: f64) -> Vec<H> {
        (0..=self.p)
            .map(|i| self.blossom_ab(a, b, self.p - i))
            .collect()
    }

    /// Invokes `visit` with the Euclidean Bezier control points of `[a, b]` within this span
    /// and their coordinate rounding bound, using stack storage for `p <= SPAN_INLINE_P`
    /// (zero heap allocations). Returns `None` outside the span or if any value is non-finite.
    pub(crate) fn hull_with<R>(
        &self,
        a: f64,
        b: f64,
        visit: impl FnOnce(&[Vec3], f64) -> R,
    ) -> Option<R> {
        if !(self.start <= a && a < b && b <= self.end) {
            return None;
        }
        let (e, ew, wl) = (self.rounding, self.rounding_w, self.w_min);
        let from = self.origin;
        let origin = from.x.abs().max(from.y.abs()).max(from.z.abs());
        if self.p <= SPAN_INLINE_P {
            let count = self.p + 1;
            let mut pts = [H {
                x: Vec3::ZERO,
                w: 1.0,
            }; SPAN_INLINE_PTS];
            for (i, slot) in pts.iter_mut().take(count).enumerate() {
                *slot = self.blossom_ab(a, b, self.p - i);
            }
            let slice = pts.get(..count)?;
            let size = slice.iter().fold(0.0_f64, |m, h| m.max(h.x.length() / h.w));
            let rounding = (e + size * ew) / wl + gamma(2) * size + gamma(2) * (origin + size);
            if !rounding.is_finite() {
                return None;
            }
            let mut out = [Vec3::ZERO; SPAN_INLINE_PTS];
            for (dst, h) in out.iter_mut().zip(slice) {
                let p = from + h.x * (1.0 / h.w);
                if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                    return None;
                }
                *dst = p;
            }
            return Some(visit(out.get(..count)?, rounding));
        }
        let pts = self.bezier(a, b);
        let size = pts.iter().fold(0.0_f64, |m, h| m.max(h.x.length() / h.w));
        let rounding = (e + size * ew) / wl + gamma(2) * size + gamma(2) * (origin + size);
        let out: Vec<Vec3> = pts.iter().map(|h| from + h.x * (1.0 / h.w)).collect();
        let finite = rounding.is_finite()
            && out
                .iter()
                .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
        finite.then(|| visit(&out, rounding))
    }

    /// The Euclidean Bezier control points of the curve on `[a, b]` within this span, whose
    /// convex hull holds the curve there, and the bound of each coordinate's rounding: the
    /// blossomed difference point's and weight's through the division (as
    /// [`Span::piece`]'s ends), and `gamma_2` of the point for the origin's own division and
    /// the sum that puts it back. `None` for a piece outside the span or of no length,
    /// where the rounding bound does not hold, and for numbers not finite.
    pub(crate) fn hull(&self, a: f64, b: f64) -> Option<(Vec<Vec3>, f64)> {
        self.hull_with(a, b, |pts, rounding| (pts.to_vec(), rounding))
    }

    /// The homogeneous controls of `[a, b]`, refused outside the span where the rounding
    /// bound applies.
    fn piece_controls(&self, a: f64, b: f64) -> Result<Vec<H>> {
        if !(self.start <= a && a < b && b <= self.end) {
            return Err(Failure::new(
                OP,
                CurveFailure::PieceOutsideSpan {
                    a,
                    b,
                    span_start: self.start,
                    span_end: self.end,
                },
            )
            .into_error());
        }
        Ok(self.bezier(a, b))
    }

    /// The chord and tangent cone enclosure used by the work-limited predicate.
    fn piece(&self, a: f64, b: f64) -> Result<Piece> {
        Ok(self.cone_piece(a, b, &self.piece_controls(a, b)?))
    }

    /// Also enclose the integral of the speed (Simpson's rule) when a caller needs a narrow
    /// bracket, and close a piece that is mostly rounding (module docs).
    fn narrow_piece(&self, a: f64, b: f64) -> Result<Piece> {
        let pts = self.piece_controls(a, b)?;
        let cone = self.cone_piece(a, b, &pts);
        let Some((length, remainder_width)) = simpson::length(&pts, self.rounding, self.rounding_w)
        else {
            if cone.upper.is_infinite() {
                let (upper, geometric) = self.hodograph_length_upper(&pts);
                // (one that halving still narrows, as the callers judge it, stays open)
                if upper.is_finite() && geometric <= (upper - cone.lower) - geometric {
                    return Ok(Piece {
                        upper,
                        geometric,
                        ..cone
                    });
                }
            }
            return Ok(cone);
        };
        let lower = cone.lower.max(length.lo);
        let upper = cone.upper.min(length.hi);
        if lower > upper {
            return Err(Failure::new(
                OP,
                CurveFailure::LengthNotEnclosed {
                    why: "the speed integral and tangent cone enclosures are disjoint",
                },
            )
            .into_error());
        }
        let geometric = if length.hi - length.lo < cone.upper - cone.lower {
            remainder_width
        } else {
            cone.geometric
        };
        Ok(Piece {
            a,
            b,
            lower,
            upper,
            geometric: geometric.min(upper - lower),
        })
    }

    /// The chord and tangent cone enclosure for the given homogeneous Bezier controls.
    fn cone_piece(&self, a: f64, b: f64, pts: &[H]) -> Piece {
        self.cone_piece_with_phi(a, b, pts).0
    }

    /// [`Self::cone_piece`], also returning the certified upper bound `max_phi` (< pi/2) on the
    /// angle between any tangent on the piece and its chord (`f64::INFINITY` when open).
    fn cone_piece_with_phi(&self, a: f64, b: f64, pts: &[H]) -> (Piece, f64) {
        let open = |lower: f64| {
            (
                Piece {
                    a,
                    b,
                    lower,
                    upper: f64::INFINITY,
                    geometric: f64::INFINITY,
                },
                f64::INFINITY,
            )
        };
        let (Some(&h0), Some(&h1)) = (pts.first(), pts.last()) else {
            return open(0.0);
        };
        // the ends, Euclidean (from P_0), and their rounding
        let (e, ew, wl) = (self.rounding, self.rounding_w, self.w_min);
        let size = pts.iter().fold(0.0_f64, |m, h| m.max(h.x.length() / h.w));
        let e_point = (e + size * ew) / wl + gamma(2) * size;
        let (x0, x1) = (h0.x * (1.0 / h0.w), h1.x * (1.0 / h1.w));
        let chord = x1 - x0;
        let c = chord.length();
        let slack = 2.0 * 3.0_f64.sqrt() * e_point + gamma(4) * c;
        let lower = (c - slack).max(0.0);
        if c <= slack {
            return open(lower);
        }
        let unit = chord * (1.0 / c);
        // the chord's own direction to its rounding
        let du = det::asin((slack / c).min(1.0));
        // the hodograph's numerator N = A' W - A W', degree 2p - 1, in Bernstein form with
        // the binomials normalised (Vandermonde: each coefficient a combination of weight 1)
        let p = self.p;
        let pf = p as f64;
        let n = 2 * p - 1;
        let binom = |n: usize, k: usize| -> f64 {
            let mut v = 1.0_f64;
            for i in 0..k.min(n - k) {
                // (multiplied, then divided: each step an integer, so exact)
                v *= (n - i) as f64;
                v /= (i + 1) as f64;
            }
            v
        };
        let dh: Vec<Vec3> = pts
            .windows(2)
            .map(|w| match w {
                [x, y] => (y.x - x.x) * pf,
                _ => Vec3::ZERO,
            })
            .collect();
        let dw: Vec<f64> = pts
            .windows(2)
            .map(|w| match w {
                [x, y] => (y.w - x.w) * pf,
                _ => 0.0,
            })
            .collect();
        let dh_max = dh.iter().fold(0.0_f64, |m, v| m.max(v.length()));
        let dw_max = dw.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
        let h_max = pts.iter().fold(0.0_f64, |m, h| m.max(h.x.length()));
        let w_max = pts.iter().fold(0.0_f64, |m, h| m.max(h.w));
        // the inputs' rounding carried into a coefficient
        let input = pf * ((2.0 * e * w_max + dh_max * ew) + (e * dw_max + h_max * 2.0 * ew));
        let mut cos_phi = f64::INFINITY;
        let mut max_phi = 0.0_f64;
        for kk in 0..=n {
            let norm = binom(n, kk);
            let mut v = Vec3::ZERO;
            let mut terms = 0.0_f64;
            for i in 0..p {
                let Some(jj) = kk.checked_sub(i).filter(|&jj| jj <= p) else {
                    continue;
                };
                let (Some(d), Some(h)) = (dh.get(i), pts.get(jj)) else {
                    continue;
                };
                let lam = binom(p - 1, i) * binom(p, jj) / norm;
                v += *d * (lam * h.w);
                terms += lam * d.length() * h.w;
            }
            for i in 0..=p {
                let Some(jj) = kk.checked_sub(i).filter(|&jj| jj < p) else {
                    continue;
                };
                let (Some(h), Some(dwj)) = (pts.get(i), dw.get(jj)) else {
                    continue;
                };
                let mu = binom(p, i) * binom(p - 1, jj) / norm;
                v -= h.x * (mu * dwj);
                terms += mu * h.x.length() * dwj.abs();
            }
            let len = v.length();
            let err = input + gamma(4 * p + 8) * terms;
            if len <= err {
                return open(lower);
            }
            let along = unit.dot(v);
            if along <= 0.0 {
                return open(lower);
            }
            // the angle to the chord as atan2 of its sine and cosine parts (an acos near 1
            // knows a small angle only to sqrt(eps)), widened by the coefficient's and the
            // chord's rounding
            let phi =
                det::atan2(unit.cross(v).length(), along) + det::asin((err / len).min(1.0)) + du;
            if phi >= 0.5 * PI {
                return open(lower);
            }
            cos_phi = cos_phi.min(det::cos(phi));
            max_phi = max_phi.max(phi);
        }
        if !(cos_phi.is_finite() && cos_phi > 0.0 && max_phi.is_finite()) {
            return open(lower);
        }
        (
            Piece {
                a,
                b,
                lower,
                upper: (c + slack) / cos_phi * (1.0 + gamma(8)),
                geometric: c / cos_phi - c,
            },
            max_phi,
        )
    }

    /// Certified finite upper bound on the arc length of a piece with homogeneous Bezier controls
    /// `pts`, from the Bernstein coefficients of the hodograph numerator `N = A' W - A W'`
    /// divided by `w_min^2` (rounding included). Holds even where the tangent cone stays open
    /// (for example at a zero-derivative endpoint or a sharp turn); returns `f64::INFINITY` only
    /// on overflow or empty input. With it, the part of it that halving narrows: the rest is the
    /// coefficients' rounding.
    fn hodograph_length_upper(&self, pts: &[H]) -> (f64, f64) {
        let open = (f64::INFINITY, f64::INFINITY);
        let p = self.p;
        if p == 0 || pts.len() < 2 {
            return open;
        }
        let (e, ew) = (self.rounding, self.rounding_w);
        let pf = p as f64;
        let n = 2 * p - 1;
        let binom = |nn: usize, kk: usize| -> f64 {
            let mut v = 1.0_f64;
            for i in 0..kk.min(nn - kk) {
                v *= (nn - i) as f64;
                v /= (i + 1) as f64;
            }
            v
        };
        let dh: Vec<Vec3> = pts
            .windows(2)
            .map(|w| match w {
                [x, y] => (y.x - x.x) * pf,
                _ => Vec3::ZERO,
            })
            .collect();
        let dw: Vec<f64> = pts
            .windows(2)
            .map(|w| match w {
                [x, y] => (y.w - x.w) * pf,
                _ => 0.0,
            })
            .collect();
        let dh_max = dh.iter().fold(0.0_f64, |m, v| m.max(v.length()));
        let dw_max = dw.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
        let h_max = pts.iter().fold(0.0_f64, |m, h| m.max(h.x.length()));
        let w_max = pts.iter().fold(0.0_f64, |m, h| m.max(h.w));
        let input = pf * ((2.0 * e * w_max + dh_max * ew) + (e * dw_max + h_max * 2.0 * ew));
        let (mut max_n, mut max_len) = (0.0_f64, 0.0_f64);
        for kk in 0..=n {
            let norm = binom(n, kk);
            let mut v = Vec3::ZERO;
            let mut terms = 0.0_f64;
            for i in 0..p {
                let Some(jj) = kk.checked_sub(i).filter(|&jj| jj <= p) else {
                    continue;
                };
                let (Some(d), Some(h)) = (dh.get(i), pts.get(jj)) else {
                    continue;
                };
                let lam = binom(p - 1, i) * binom(p, jj) / norm;
                v += *d * (lam * h.w);
                terms += lam * d.length() * h.w;
            }
            for i in 0..=p {
                let Some(jj) = kk.checked_sub(i).filter(|&jj| jj < p) else {
                    continue;
                };
                let (Some(h), Some(dwj)) = (pts.get(i), dw.get(jj)) else {
                    continue;
                };
                let mu = binom(p, i) * binom(p - 1, jj) / norm;
                v -= h.x * (mu * dwj);
                terms += mu * h.x.length() * dwj.abs();
            }
            // (1e-160: what `v.length()` can lose where its squares underflow)
            let err = input + gamma(4 * p + 8) * terms + 1e-160;
            let len = v.length();
            let bound = round_up(len * (1.0 + gamma(4)) + err);
            if !bound.is_finite() {
                return open;
            }
            max_n = max_n.max(bound);
            max_len = max_len.max(len);
        }
        let denom = Ivl::from(self.w_min) * Ivl::from(self.w_min);
        if !denom.is_positive() {
            return open;
        }
        let upper = (Ivl::from(max_n) / denom).hi;
        if upper.is_finite() {
            (upper, (Ivl::from(max_len) / denom).hi)
        } else {
            open
        }
    }

    /// Certified length and first-moment intervals of `[a, b]` relative to `base` (with its
    /// per-component rounding `base_err`).
    ///
    /// On an arc-length-parameterised piece `r: [0, L] -> R^3` with chord `d = B - A`, `c = |d|`,
    /// unit chord `u = d / c`, and every tangent within angle `phi < pi/2` of `u`, let
    /// `e(s) = (r(s) - A) - (s / L) d`. Then `e(0) = e(L) = 0` and
    /// `|e'(s)| <= sqrt((1 - cos phi)^2 + sin^2 phi) = 2 sin(phi / 2) <= phi`.
    /// Integrating from both ends gives `|(1 / L) int_0^L r(s) ds - (A + B) / 2| <= (L / 4) phi`,
    /// shrinking quadratically with piece length (`O(h^2)` per piece, `O(h^3)` in moment).
    fn centroid_piece(
        &self,
        a: f64,
        b: f64,
        base: Vec3,
        base_err: Vec3,
        same_origin: bool,
    ) -> Result<CentroidPiece> {
        let open = CentroidPiece {
            a,
            b,
            len: Ivl::whole(),
            mom: [Ivl::whole(); 3],
            key: f64::INFINITY,
            narrowable: true,
        };
        let pts = self.piece_controls(a, b)?;
        let (mut piece, max_phi) = self.cone_piece_with_phi(a, b, &pts);
        if let Some((length, remainder_width)) =
            simpson::length(&pts, self.rounding, self.rounding_w)
        {
            let lower = piece.lower.max(length.lo);
            let upper = piece.upper.min(length.hi);
            if lower > upper {
                return Err(Failure::new(
                    OP,
                    CurveFailure::LengthNotEnclosed {
                        why: "the speed integral and tangent cone enclosures are disjoint",
                    },
                )
                .into_error());
            }
            let geometric = if length.hi - length.lo < piece.upper - piece.lower {
                remainder_width
            } else {
                piece.geometric
            };
            piece.lower = lower;
            piece.upper = upper;
            piece.geometric = geometric.min(upper - lower);
        }
        let size = pts.iter().fold(0.0_f64, |m, h| m.max(h.x.length() / h.w));
        let e_point = (self.rounding + size * self.rounding_w) / self.w_min + gamma(2) * size;
        if !(e_point.is_finite() && e_point >= 0.0) {
            return Ok(open);
        }
        let around = |v: f64, e: f64| {
            if e == 0.0 {
                Ivl::from(v)
            } else {
                Ivl::checked(v - e, v + e)
            }
        };
        let shift_axis = |orig: f64, orig_e: f64, b0: f64, b0_e: f64| {
            if same_origin {
                Ivl::from(0.0)
            } else {
                around(orig, orig_e) - around(b0, b0_e)
            }
        };
        let sx = shift_axis(self.origin.x, self.origin_err.x, base.x, base_err.x);
        let sy = shift_axis(self.origin.y, self.origin_err.y, base.y, base_err.y);
        let sz = shift_axis(self.origin.z, self.origin_err.z, base.z, base_err.z);
        if max_phi.is_finite() && piece.upper.is_finite() {
            let (Some(&h0), Some(&h1)) = (pts.first(), pts.last()) else {
                return Ok(open);
            };
            let (x0, x1) = (h0.x * (1.0 / h0.w), h1.x * (1.0 / h1.w));
            let ep = Ivl::checked(-e_point, e_point);
            let mid = |shift: Ivl, p0: f64, p1: f64| {
                shift + (Ivl::from(p0) + ep + Ivl::from(p1) + ep).mul_f64(0.5)
            };
            let mid_x = mid(sx, x0.x, x1.x);
            let mid_y = mid(sy, x0.y, x1.y);
            let mid_z = mid(sz, x0.z, x1.z);
            // |(1 / L) int r ds - (A + B) / 2| <= (L / 2) sin(phi / 2) <= (L / 4) phi (sin x <= x)
            let geom_rad = round_up(round_up(piece.upper * 0.25) * round_up(max_phi));
            if !geom_rad.is_finite() {
                return Ok(open);
            }
            let len = Ivl::checked(piece.lower, piece.upper);
            let dev = Ivl::checked(-geom_rad, geom_rad);
            let mom = [
                (mid_x + dev) * len,
                (mid_y + dev) * len,
                (mid_z + dev) * len,
            ];
            let mid_norm = mid_x.mag().max(mid_y.mag()).max(mid_z.mag());
            let raw_key = geom_rad * piece.upper + mid_norm * piece.geometric;
            let key = if raw_key.is_finite() {
                raw_key
            } else {
                f64::INFINITY
            };
            let narrowable = geom_rad > e_point
                || piece.geometric > (piece.upper - piece.lower) - piece.geometric;
            return Ok(CentroidPiece {
                a,
                b,
                len,
                mom,
                key,
                narrowable,
            });
        }
        // Open tangent cone (e.g. zero derivative at an endpoint or wide bend): enclose position by
        // the Euclidean control-point convex hull and arc length by the hodograph numerator bound.
        let len_hi = piece.upper.min(self.hodograph_length_upper(&pts).0);
        if !(len_hi.is_finite() && len_hi >= piece.lower) {
            return Ok(open);
        }
        let (mut lo_x, mut hi_x) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut lo_y, mut hi_y) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut lo_z, mut hi_z) = (f64::INFINITY, f64::NEG_INFINITY);
        for h in &pts {
            let q = h.x * (1.0 / h.w);
            if !(q.x.is_finite() && q.y.is_finite() && q.z.is_finite()) {
                return Ok(open);
            }
            lo_x = lo_x.min(q.x);
            hi_x = hi_x.max(q.x);
            lo_y = lo_y.min(q.y);
            hi_y = hi_y.max(q.y);
            lo_z = lo_z.min(q.z);
            hi_z = hi_z.max(q.z);
        }
        if !(lo_x <= hi_x && lo_y <= hi_y && lo_z <= hi_z) {
            return Ok(open);
        }
        let ep = Ivl::checked(-e_point, e_point);
        let hull_x = sx + Ivl::checked(lo_x, hi_x) + ep;
        let hull_y = sy + Ivl::checked(lo_y, hi_y) + ep;
        let hull_z = sz + Ivl::checked(lo_z, hi_z) + ep;
        let len = Ivl::checked(piece.lower, len_hi);
        let mom = [hull_x * len, hull_y * len, hull_z * len];
        let hull_rad = 0.5
            * (hull_x.hi - hull_x.lo)
                .max(hull_y.hi - hull_y.lo)
                .max(hull_z.hi - hull_z.lo);
        let hull_mag = hull_x.mag().max(hull_y.mag()).max(hull_z.mag());
        let len_width = len_hi - piece.lower;
        let raw_key = hull_rad * len_hi + hull_mag * len_width;
        let key = if raw_key.is_finite() {
            raw_key
        } else {
            f64::INFINITY
        };
        let narrowable = len_hi > 0.0 && (hull_rad > e_point || len_width > 2.0 * e_point);
        Ok(CentroidPiece {
            a,
            b,
            len,
            mom,
            key,
            narrowable,
        })
    }
}

/// A piece in the queue, ordered by the width of its bracket.
struct Queued(usize, Piece);

impl Queued {
    /// The order: the piece whose width halving narrows most first.
    fn key(&self) -> f64 {
        self.1.geometric
    }
}

impl PartialEq for Queued {
    fn eq(&self, other: &Self) -> bool {
        self.key().total_cmp(&other.key()).is_eq()
    }
}

impl Eq for Queued {}

impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Queued {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.key().total_cmp(&other.key())
    }
}

/// A B-spline's length over `[a, b]`, its pieces halved down to `width` (module docs).
/// The piece whose width halving narrows most is halved first, and the halving stops
/// where that part is no more than the piece's rounding, which halving does not narrow
/// (each piece carries its own): past that the bracket would widen. The result depends on
/// the widths alone.
fn spline_bound(k: &Kernel, c: &BSplineCurve, a: f64, b: f64, width: f64) -> Result<Reached> {
    if c.degree()? == 0 {
        return Err(SolidError::invalid_input(OP, "a B-spline of degree 0"));
    }
    let mut spans: Vec<Span> = Vec::new();
    let mut queue = std::collections::BinaryHeap::new();
    for w in breaks(c, a, b)?.windows(2) {
        k.check_cancelled(OP)?;
        let [lo, hi] = w else { continue };
        if hi <= lo {
            continue;
        }
        let span = Span::over(c, *lo, *hi)?;
        queue.push(Queued(spans.len(), span.narrow_piece(*lo, *hi)?));
        spans.push(span);
    }
    let mut done: Vec<Piece> = Vec::new();
    // the width of the bracket the pieces give, its sums' rounding included
    let total = |q: &std::collections::BinaryHeap<Queued>, d: &[Piece]| -> f64 {
        let pieces = q.iter().map(|x| &x.1).chain(d.iter());
        summed(pieces, q.len() + d.len()).map_or(f64::INFINITY, |b| b.upper - b.lower)
    };
    let mut pieces = queue.len();
    // (the total is summed afresh every 64 halvings: a running sum of widths that start
    // infinite cannot be kept)
    let mut halvings = 0usize;
    // whether the halving stopped because the widest piece is mostly rounding
    let mut floored = false;
    while pieces < MAX_PIECES {
        k.check_cancelled(OP)?;
        if halvings % 64 == 0 && total(&queue, &done) <= width {
            break;
        }
        let Some(Queued(s, piece)) = queue.pop() else {
            break;
        };
        // the widest piece is mostly rounding: halving it (or any other) widens the bracket
        if piece.geometric <= (piece.upper - piece.lower) - piece.geometric {
            done.push(piece);
            floored = true;
            break;
        }
        let Some(span) = spans.get(s) else {
            return Err(SolidError::invalid_input(OP, "a piece without its span"));
        };
        let m = 0.5 * (piece.a + piece.b);
        if !(m > piece.a && m < piece.b) {
            // halved to the parameter's resolution: kept as it is
            done.push(piece);
            continue;
        }
        queue.push(Queued(s, span.narrow_piece(piece.a, m)?));
        queue.push(Queued(s, span.narrow_piece(m, piece.b)?));
        pieces += 1;
        halvings += 1;
    }
    done.extend(queue.into_iter().map(|q| q.1));
    let Some(bracket) = summed(done.iter(), done.len()) else {
        return Err(SolidError::invalid_input(OP, "no piece"));
    };
    // stopped at the rounding (or every piece halved to the parameter's resolution): no
    // halving narrows it, so a narrower width is refused
    let reached = bracket.upper - bracket.lower;
    if floored || (reached > width && done.len() < MAX_PIECES) {
        return Ok(at_floor(bracket, width, done.len()));
    }
    // stopped at the cap still wider than asked: naming the width reached
    let refusal = (reached > width).then_some(CurveFailure::LengthPastPieceCap {
        asked: width,
        reached,
        pieces: done.len(),
    });
    Ok(Reached { bracket, refusal })
}

/// A length bracket and, when it is wider than asked, why it could not be narrower.
pub(crate) struct Reached {
    /// The certified bracket.
    pub(crate) bracket: Bracket,
    /// Why the width asked was not reached, `None` when it was.
    pub(crate) refusal: Option<CurveFailure>,
}

impl Reached {
    /// The bracket, or the refusal when the width asked was not reached.
    fn accepted(self) -> Result<Bracket> {
        match self.refusal {
            None => Ok(self.bracket),
            Some(why) => Err(Failure::new(OP, why).into_error()),
        }
    }
}

/// Whether a B-spline's length over `[a, b]` is at most `limit`, settling as [`spline_bound`]
/// halves but before it would narrow to the limit itself: every 64 halvings the pieces' bracket
/// is asked whether it settles it ([`settles`]). A sliver's edge is a few µm long and its limit
/// a tolerance above that, so an enclosure already settles it; an edge far longer than the limit
/// is settled the other way by its lower end long before the halving cap, where narrowing to the
/// limit would never arrive (module docs).
fn spline_at_most(
    k: &Kernel,
    c: &BSplineCurve,
    a: f64,
    b: f64,
    limit: f64,
    most: usize,
) -> Result<Option<bool>> {
    if c.degree()? == 0 {
        return Err(SolidError::invalid_input(OP, "a B-spline of degree 0"));
    }
    let mut spans: Vec<Span> = Vec::new();
    let mut queue = std::collections::BinaryHeap::new();
    for w in breaks(c, a, b)?.windows(2) {
        let [lo, hi] = w else { continue };
        if hi <= lo {
            continue;
        }
        let span = Span::over(c, *lo, *hi)?;
        queue.push(Queued(spans.len(), span.piece(*lo, *hi)?));
        spans.push(span);
    }
    let mut done: Vec<Piece> = Vec::new();
    let mut pieces = queue.len();
    let mut halvings = 0usize;
    let most = most.min(MAX_PIECES);
    loop {
        k.check_cancelled(OP)?;
        // the total is summed afresh every 64 halvings, as `spline_bound` keeps it
        if halvings % 64 == 0 {
            let all = queue.iter().map(|q| &q.1).chain(done.iter());
            if let Some(bracket) = summed(all, queue.len() + done.len()) {
                if let Some(settled) = settles(bracket, limit) {
                    return Ok(Some(settled));
                }
            }
        }
        if pieces >= most {
            return Ok(None);
        }
        let Some(Queued(s, piece)) = queue.pop() else {
            return Ok(None);
        };
        // the widest piece is mostly rounding: halving it (or any other) widens the bracket
        if piece.geometric <= (piece.upper - piece.lower) - piece.geometric {
            return Ok(None);
        }
        let Some(span) = spans.get(s) else {
            return Err(SolidError::invalid_input(OP, "a piece without its span"));
        };
        let m = 0.5 * (piece.a + piece.b);
        if !(m > piece.a && m < piece.b) {
            // halved to the parameter's resolution: kept as it is
            done.push(piece);
            continue;
        }
        queue.push(Queued(s, span.piece(piece.a, m)?));
        queue.push(Queued(s, span.piece(m, piece.b)?));
        pieces += 1;
        halvings += 1;
    }
}

/// What `bracket` settles about the length being at most `limit`, where it settles it: an upper
/// end within the limit proves the length is at most it, a lower end past the limit that it is
/// more. `None` where the limit lies strictly between them.
fn settles(bracket: Bracket, limit: f64) -> Option<bool> {
    if bracket.upper <= limit {
        Some(true)
    } else if bracket.lower > limit {
        Some(false)
    } else {
        None
    }
}

/// The bracket the `n` pieces give: their sides summed, each sum to `gamma_(n+1)` of itself.
fn summed<'p>(pieces: impl Iterator<Item = &'p Piece>, n: usize) -> Option<Bracket> {
    let (mut lower, mut upper) = (0.0_f64, 0.0_f64);
    for p in pieces {
        lower += p.lower;
        upper += p.upper;
    }
    let g = gamma(n + 1);
    (n > 0).then(|| Bracket {
        lower: (lower * (1.0 - g)).max(0.0),
        upper: upper * (1.0 + g),
    })
}

/// `bracket`, the narrowest the `pieces` it is summed over prove (each piece's derived
/// rounding bound and the sums'), with the refusal naming it when `asked` is narrower.
fn at_floor(bracket: Bracket, asked: f64, pieces: usize) -> Reached {
    let floor = bracket.upper - bracket.lower;
    let refusal = (floor > asked).then_some(CurveFailure::LengthBelowFloor {
        asked,
        floor,
        pieces,
    });
    Reached { bracket, refusal }
}

/// One piece `[a, b]` of a knot span for [`bspline_centroid_enclosure`].
struct CentroidPiece {
    a: f64,
    b: f64,
    len: Ivl,
    mom: [Ivl; 3],
    key: f64,
    narrowable: bool,
}

/// A centroid piece in the priority queue, ordered by its narrowable moment error.
struct QueuedCentroid(usize, CentroidPiece);

impl PartialEq for QueuedCentroid {
    fn eq(&self, other: &Self) -> bool {
        self.1.key.total_cmp(&other.1.key).is_eq()
    }
}

impl Eq for QueuedCentroid {}

impl PartialOrd for QueuedCentroid {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for QueuedCentroid {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.1.key.total_cmp(&other.1.key)
    }
}

/// Sums the length and moment intervals of `pieces` and divides in outward-rounded `Ivl`
/// arithmetic, returning the relative centroid box and its Euclidean radius (in the curve's own
/// frame), or `None` while any piece is still open or total length is not yet proved positive.
fn enclose_centroid_rel<'p>(
    pieces: impl Iterator<Item = &'p CentroidPiece>,
) -> Option<([Ivl; 3], f64)> {
    let mut len = Ivl::from(0.0);
    let mut mom = [Ivl::from(0.0); 3];
    let mut any = false;
    for p in pieces {
        any = true;
        len = len + p.len;
        let [mx, my, mz] = mom;
        let [px, py, pz] = p.mom;
        mom = [mx + px, my + py, mz + pz];
    }
    if !any || !len.is_positive() || !len.is_finite() {
        return None;
    }
    let [mx, my, mz] = mom;
    let rel = [mx / len, my / len, mz / len];
    if !rel.iter().all(|v| v.is_finite()) {
        return None;
    }
    let rad = |v: Ivl| {
        let m = v.mid();
        round_up((v.hi - m).max(m - v.lo))
    };
    let [cx, cy, cz] = rel;
    let r = norm3_upper([rad(cx), rad(cy), rad(cz)]);
    r.is_finite().then_some((rel, r))
}

/// Certified arc-length centroid enclosure kept relative to the curve's own origin
/// (`origin ± origin_err`) so callers can subtract origins before adding local offsets without
/// losing precision under large world translations.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CentroidEnclosure {
    /// First span's Euclidean control point.
    pub(crate) origin: Vec3,
    /// Per-component rounding of `origin` (`gamma_1 |origin_k|` when rational with `w != 1`).
    pub(crate) origin_err: Vec3,
    /// Certified 3D interval box of `centroid - origin`.
    pub(crate) rel: [Ivl; 3],
}

impl CentroidEnclosure {
    /// World-space interval box `origin + rel` (used by tests checking absolute coordinates).
    #[cfg(test)]
    pub(crate) fn world_box(&self) -> Result<[Ivl; 3]> {
        let around = |v: f64, e: f64| {
            if e == 0.0 {
                Ivl::from(v)
            } else {
                Ivl::checked(v - e, v + e)
            }
        };
        let [cx, cy, cz] = self.rel;
        let world = [
            around(self.origin.x, self.origin_err.x) + cx,
            around(self.origin.y, self.origin_err.y) + cy,
            around(self.origin.z, self.origin_err.z) + cz,
        ];
        if !world.iter().all(|v| v.is_finite()) {
            return Err(SolidError::query(OP, QueryFailure::BoundOverflows));
        }
        Ok(world)
    }
}

/// Certified 3D interval enclosure of the exact arc-length centroid
/// `int C(t) |C'(t)| dt / int |C'(t)| dt` of B-spline `c` over its natural domain, kept
/// relative to the curve's first control point (`origin`) and narrowed until the Euclidean
/// half-width is at most `target_radius` (or [`MAX_PIECES`] or the rounding floor stops it).
///
/// # Errors
///
/// `InvalidInput` for degree 0, non-finite `target_radius`, malformed curve, or zero-length
/// curve; [`CurveFailure::LengthPastPieceCap`] when the curve already has more than
/// [`MAX_PIECES`] nonempty spans; [`QueryFailure::BoundOverflows`] when finite inputs overflow
/// the enclosure; cancellation via `k.check_cancelled`.
pub(crate) fn bspline_centroid_enclosure(
    k: &Kernel,
    c: &BSplineCurve,
    target_radius: f64,
) -> Result<CentroidEnclosure> {
    if !(target_radius.is_finite() && target_radius >= 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a centroid target radius not finite",
        ));
    }
    let p = c.degree()?;
    if p == 0 {
        return Err(SolidError::invalid_input(OP, "a B-spline of degree 0"));
    }
    let domain = c.natural_interval();
    let (a, b) = (domain.min(), domain.max());
    if !(a.is_finite() && b.is_finite() && b > a) {
        return Err(SolidError::invalid_input(OP, "a malformed B-spline"));
    }
    let bad = || SolidError::invalid_input(OP, "a malformed B-spline");
    let cpts = c.control_points()?;
    let last = cpts.len().checked_sub(1).ok_or_else(bad)?;
    if last < p {
        return Err(bad());
    }
    let (unique, mult) = c.knots(None)?;
    let mut knots = Vec::new();
    for (t, m) in unique.iter().zip(&mult) {
        k.check_cancelled(OP)?;
        for _ in 0..*m {
            knots.push(*t);
        }
    }
    // Walk nonempty spans inside [a, b] once and cap the initial span count before constructing
    // spans or the refinement queue.
    let mut span_entries: Vec<(usize, f64, f64)> = Vec::new();
    for j in p..=last {
        k.check_cancelled(OP)?;
        let (Some(&lo), Some(&hi)) = (knots.get(j), knots.get(j + 1)) else {
            return Err(bad());
        };
        if !(lo.is_finite() && hi.is_finite()) {
            return Err(bad());
        }
        let s_lo = lo.max(a);
        let s_hi = hi.min(b);
        if s_hi <= s_lo {
            continue;
        }
        if span_entries.len() >= MAX_PIECES {
            return Err(Failure::new(
                OP,
                CurveFailure::LengthPastPieceCap {
                    asked: target_radius,
                    reached: f64::INFINITY,
                    pieces: span_entries.len() + 1,
                },
            )
            .into_error());
        }
        span_entries.push((j, s_lo, s_hi));
    }
    let mut spans: Vec<Span> = Vec::new();
    let mut intervals: Vec<(f64, f64)> = Vec::new();
    for &(j, s_lo, s_hi) in &span_entries {
        k.check_cancelled(OP)?;
        spans.push(Span::from_window(p, cpts, &knots, j)?);
        intervals.push((s_lo, s_hi));
    }
    let Some(first) = spans.first() else {
        return Err(SolidError::invalid_input(OP, "a curve of no spans"));
    };
    let (base, base_err) = (first.origin, first.origin_err);
    let mut queue = std::collections::BinaryHeap::new();
    for (idx, (span, &(lo, hi))) in spans.iter().zip(&intervals).enumerate() {
        k.check_cancelled(OP)?;
        queue.push(QueuedCentroid(
            idx,
            span.centroid_piece(lo, hi, base, base_err, idx == 0)?,
        ));
    }
    let mut done: Vec<CentroidPiece> = Vec::new();
    let mut pieces = queue.len();
    let mut halvings = 0usize;
    while pieces < MAX_PIECES {
        k.check_cancelled(OP)?;
        if halvings.trailing_zeros() >= 4 {
            let all = queue.iter().map(|q| &q.1).chain(done.iter());
            if enclose_centroid_rel(all).is_some_and(|(_, r)| r <= target_radius) {
                break;
            }
        }
        let Some(QueuedCentroid(s, piece)) = queue.pop() else {
            break;
        };
        if !piece.narrowable || piece.key.is_nan() || piece.key <= 0.0 {
            done.push(piece);
            break;
        }
        let Some(span) = spans.get(s) else {
            return Err(SolidError::invalid_input(OP, "a piece without its span"));
        };
        let m = 0.5 * (piece.a + piece.b);
        if !(m > piece.a && m < piece.b) {
            done.push(piece);
            continue;
        }
        queue.push(QueuedCentroid(
            s,
            span.centroid_piece(piece.a, m, base, base_err, s == 0)?,
        ));
        queue.push(QueuedCentroid(
            s,
            span.centroid_piece(m, piece.b, base, base_err, s == 0)?,
        ));
        pieces += 1;
        halvings += 1;
    }
    done.extend(queue.into_iter().map(|q| q.1));
    let Some((rel, _)) = enclose_centroid_rel(done.iter()) else {
        return Err(SolidError::query(OP, QueryFailure::BoundOverflows));
    };
    Ok(CentroidEnclosure {
        origin: base,
        origin_err: base_err,
        rel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::crv_basic::Curve as NurbCurve;

    #[test]
    fn bspline_centroid_enclosure_encloses_cubic_with_zero_start_derivative() {
        // Planar cubic (0,0,0), (0,0,0), (1,1,0), (2,0,0): zero derivative at t = 0 keeps the
        // tangent cone open at the start, so the control-hull + hodograph bound must enclose it.
        let k = Kernel::default();
        let nurb = NurbCurve::new(
            vec![
                CPoint::from_point(Vec3::new(0.0, 0.0, 0.0)),
                CPoint::from_point(Vec3::new(0.0, 0.0, 0.0)),
                CPoint::from_point(Vec3::new(1.0, 1.0, 0.0)),
                CPoint::from_point(Vec3::new(2.0, 0.0, 0.0)),
            ],
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let curve = BSplineCurve::from_nurb(nurb, 3, false);
        let [bx, by, bz] = bspline_centroid_enclosure(&k, &curve, 1e-7)
            .unwrap()
            .world_box()
            .unwrap();

        // Exact closed form via u = 10t - 8, |C'(t)| = 3t sqrt(10t^2 - 16t + 8), a = 4:
        // antiderivatives of u^k sqrt(u^2 + a^2) over [-8, 2].
        let a = 4.0_f64;
        let a2 = a * a;
        let a4 = a2 * a2;
        let a6 = a4 * a2;
        let i0 = |u: f64| {
            let r = (u * u + a2).sqrt();
            0.5 * (u * r + a2 * det::asinh(u / a))
        };
        let i1 = |u: f64| {
            let s = u * u + a2;
            s * s.sqrt() / 3.0
        };
        let i2 = |u: f64| {
            let r = (u * u + a2).sqrt();
            (u * (2.0 * u * u + a2) * r - a4 * det::asinh(u / a)) / 8.0
        };
        let i3 = |u: f64| {
            let s = u * u + a2;
            let r = s.sqrt();
            s * s * r / 5.0 - a2 * s * r / 3.0
        };
        let i4 = |u: f64| {
            let u2 = u * u;
            let r = (u2 + a2).sqrt();
            (u * (8.0 * u2 * u2 + 2.0 * a2 * u2 - 3.0 * a4) * r + 3.0 * a6 * det::asinh(u / a))
                / 48.0
        };
        let eval = |c: [f64; 5]| {
            c[0] * (i0(2.0) - i0(-8.0))
                + c[1] * (i1(2.0) - i1(-8.0))
                + c[2] * (i2(2.0) - i2(-8.0))
                + c[3] * (i3(2.0) - i3(-8.0))
                + c[4] * (i4(2.0) - i4(-8.0))
        };
        let l_raw = eval([8.0, 1.0, 0.0, 0.0, 0.0]);
        let exact_x = eval([11264.0, 3712.0, 336.0, -2.0, -1.0]) / (1000.0 * l_raw);
        let exact_y = 3.0 * eval([1024.0, -128.0, -144.0, -22.0, -1.0]) / (1000.0 * l_raw);

        assert!(
            bx.lo <= exact_x && exact_x <= bx.hi,
            "x box [{}, {}] must contain exact {exact_x}",
            bx.lo,
            bx.hi
        );
        assert!(
            by.lo <= exact_y && exact_y <= by.hi,
            "y box [{}, {}] must contain exact {exact_y}",
            by.lo,
            by.hi
        );
        assert!(
            bz.lo <= 0.0 && 0.0 <= bz.hi,
            "z box [{}, {}] must contain 0.0",
            bz.lo,
            bz.hi
        );
        assert!(bx.hi - bx.lo <= 2e-7, "x width {}", bx.hi - bx.lo);
        assert!(by.hi - by.lo <= 2e-7, "y width {}", by.hi - by.lo);
        assert!(bz.hi - bz.lo <= 2e-7, "z width {}", bz.hi - bz.lo);
    }

    #[test]
    fn bspline_centroid_enclosure_caps_initial_spans_before_queue() {
        let k = Kernel::default();
        // A linear spline with MAX_PIECES + 1 nonempty spans must be refused before building
        // spans or the refinement queue.
        let n_spans = MAX_PIECES + 1;
        let cpts: Vec<CPoint> = (0..=n_spans)
            .map(|i| CPoint::from_point(Vec3::new(i as f64, (i % 2) as f64, 0.0)))
            .collect();
        let mut knots = Vec::with_capacity(n_spans + 3);
        knots.push(0.0);
        for i in 0..=n_spans {
            knots.push(i as f64);
        }
        knots.push(n_spans as f64);
        let nurb = NurbCurve::new(cpts, 1, knots).unwrap();
        let curve = BSplineCurve::from_nurb(nurb, 3, false);
        let err = bspline_centroid_enclosure(&k, &curve, 1e-4).unwrap_err();
        assert!(
            matches!(
                err,
                SolidError::Failed(ref f)
                    if matches!(
                        f.reason,
                        crate::error::Reason::Curve(CurveFailure::LengthPastPieceCap { .. })
                    )
            ),
            "expected LengthPastPieceCap, got {err:?}"
        );
    }
}
