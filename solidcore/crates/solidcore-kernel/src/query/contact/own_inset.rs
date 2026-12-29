//! Not upstream (solidcraft#39522): a face told from its own inset by large pieces.
//!
//! An inset lies the wall from its own face all over. So the bounds of [`super::clearance`], which
//! know nothing of that, have no more room than a caller gives away, and tell the two only by pieces
//! of a size `h` with `h^2 / 8r` below it: 0.5 mm for a wall of 3 mm to a thousandth, 200,000 pairs
//! of them for one side of a dome. Here it is told by why it is so.
//!
//! **The condition.** Take a point `x` of the inset over the face's point `p = S(u0, v0)`, so
//! `x = p + d n` with `n` the unit normal there, and over the parameters the function
//!
//! `f(u, v) = W^2 (|S - x|^2 - d^2) = |X - W x|^2 - d^2 W^2`
//!
//! for the surface `S = X / W`. It is 0 at `(u0, v0)`, and so are its first derivatives, as `x - p`
//! is square to both tangents. Let `R` be a rectangle that holds `(u0, v0)`, and let the matrix of
//! the second derivatives of `f` be positive definite all over `R`. Then `f` is convex along every
//! straight line in `R`, and one that starts at `(u0, v0)` starts at 0 and level: `f >= 0` in `R`, and
//! no point of the surface over `R` is nearer to `x` than `d`.
//!
//! For a plain net (`W = 1`) half the matrix is `S_i . S_j - (x - S) . S_ij`: it is positive where the
//! surface bends less towards `x` than a sphere about `x` does. So a wall thinner than the surface's
//! radius is told by pieces about as large as that radius, however thin the margin asked for.
//!
//! **What it needs.**
//! - `f` has a continuous first derivative in `R`: no line inside `R` is a knot as many times as the
//!   degree. By the knots themselves, so no jump is estimated.
//! - The face is a part of the inset's base over the same parameters. The two nets are compared
//!   ([`apart_at_most`]), and what they differ by is taken off the wall.
//! - `x` is any point `d` along a normal within the cone of a piece's normals over a point of that
//!   piece, which holds all of the inset over it.
//!
//! The second derivatives are bounded by the coefficients of their Bernstein forms, with the error
//! each carries.

use super::parts::{cos_of_sum, Cone, Leaf, Part};
use crate::geom::certified::gamma;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::offset::construction::bernstein::{
    deriv_u3_bounded, deriv_v3_bounded, dot_bounded, mul3_bounded, Binomials, Bounded, Bounded3,
};
use crate::query::distance_bound::Piece;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::Result;
use cad_geom::interval::{round_down, round_up};
use std::rc::Rc;

/// Two nets are one surface where they lie no farther apart than this, in millimetres: a surface cut
/// down or run on differs from itself by rounding alone.
const SAME: f64 = 1e-6;

/// How many parts of a base [`keeps_off`] looks at for one pair of pieces: past that nothing is
/// told of the pair, and it is cut. Only those over the rectangle of the pair are opened.
const MAX_PARTS: usize = 1 << 12;

/// The least and the largest value of something.
type Range = (f64, f64);

/// The control vectors of a vector polynomial, and the most a coordinate of one is off.
type Vectors = (Vec<Vec3>, f64);

/// The second derivatives a piece of a surface gives `f`, by `uu`, `uv` and `vv`, each as far as it
/// does not depend on `x`: with `c` the piece's centre, `Y = X - W c` and `y = x - c`, half of one is
/// `(Y_i . Y_j + Y . Y_ij) - y . (W Y)_ij + (|y|^2 - d^2) (W^2)_ij / 2`.
pub(super) struct Bends {
    centre: Vec3,
    /// Of `Y_i . Y_j + Y . Y_ij`.
    squares: [Range; 3],
    /// Of `(W Y)_ij`.
    along: [Vectors; 3],
    /// Of `(W^2)_ij / 2`; `None` where all weights are one.
    weights: Option<[Range; 3]>,
}

/// The second derivatives by `uu`, `uv` and `vv`.
fn second(f: &Bounded) -> [Bounded; 3] {
    let (u, v) = (f.deriv_u(), f.deriv_v());
    [u.deriv_u(), u.deriv_v(), v.deriv_v()]
}

fn range(f: &Bounded) -> Range {
    let (least, most) = (f.f.min_coefficient(), f.f.max_coefficient());
    (round_down(least - f.err), round_up(most + f.err))
}

fn vectors([x, y, z]: &Bounded3) -> Vectors {
    let each = x.f.coefficients().iter().zip(y.f.coefficients());
    let each = each.zip(z.f.coefficients());
    let error = x.err.max(y.err).max(z.err);
    (
        each.map(|((&x, &y), &z)| Vec3::new(x, y, z)).collect(),
        error,
    )
}

const fn coordinates(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

impl Bends {
    /// Those of `p`, its weights within `weight_err`: all of them one where that is 0.
    pub(super) fn of(p: &Piece, weight_err: f64, binomials: &Binomials) -> Result<Self> {
        let ([cx, cy, cz], _) = p.centre();
        let [x, y, z, w] = p.h.clone();
        let w = Bounded {
            f: w,
            err: weight_err,
        };
        let about = |f, c: f64| Bounded { f, err: p.err }.add_scaled(&w, -c, binomials);
        let y = [about(x, cx)?, about(y, cy)?, about(z, cz)?];
        let (y_u, y_v) = (deriv_u3_bounded(&y), deriv_v3_bounded(&y));
        let (y_uu, y_uv) = (deriv_u3_bounded(&y_u), deriv_v3_bounded(&y_u));
        let y_vv = deriv_v3_bounded(&y_v);
        let square = |i: &Bounded3, j: &Bounded3, ij: &Bounded3| -> Result<Range> {
            let first = dot_bounded(i, j, binomials)?;
            Ok(range(
                &first.add(&dot_bounded(&y, ij, binomials)?, binomials)?,
            ))
        };
        let squares = [
            square(&y_u, &y_u, &y_uu)?,
            square(&y_u, &y_v, &y_uv)?,
            square(&y_v, &y_v, &y_vv)?,
        ];
        let (along, weights) = if weight_err > 0.0 {
            let [x, y, z] = mul3_bounded(&y, &w, binomials)?;
            let ([xuu, xuv, xvv], [yuu, yuv, yvv], [zuu, zuv, zvv]) =
                (second(&x), second(&y), second(&z));
            let along = [[xuu, yuu, zuu], [xuv, yuv, zuv], [xvv, yvv, zvv]];
            let half = second(&w.mul(&w, binomials)?).map(|f| range(&f.scale(0.5)));
            (along, Some(half))
        } else {
            ([y_uu, y_uv, y_vv], None)
        };
        Ok(Self {
            centre: Vec3::new(cx, cy, cz),
            squares,
            along: along.each_ref().map(vectors),
            weights,
        })
    }

    /// Whether the matrix is positive definite all over the piece for every `x` of `over`.
    fn is_convex(&self, over: &Over<'_>) -> bool {
        let [cx, cy, cz] = coordinates(self.centre);
        // how far each coordinate of `x` lies from the centre's
        let (lo, hi) = over.part.around;
        let from = |lo: f64, hi: f64, c: f64| {
            (
                round_down(round_down(lo - over.above) - c),
                round_up(round_up(hi + over.above) - c),
            )
        };
        let ([x0, y0, z0], [x1, y1, z1]) = (lo, hi);
        let [a, b, c] = [from(x0, x1, cx), from(y0, y1, cy), from(z0, z1, cz)];
        let size = |(lo, hi): Range| lo.abs().max(hi.abs());
        let reach = size(a) + size(b) + size(c);
        let (mut near, mut far) = (0.0_f64, 0.0_f64);
        for (lo, hi) in [a, b, c] {
            let inside = if lo > 0.0 {
                lo
            } else if hi < 0.0 {
                -hi
            } else {
                0.0
            };
            near += inside * inside;
            far += size((lo, hi)) * size((lo, hi));
        }
        let square = over.above * over.above;
        let past = (
            near * (1.0 - gamma(8)) - square * (1.0 + gamma(2)),
            far * (1.0 + gamma(8)) - square * (1.0 - gamma(2)),
        );
        let mut each = self.squares;
        for (i, ((least, most), (along, error))) in each.iter_mut().zip(&self.along).enumerate() {
            let (mut down, mut up) = (f64::INFINITY, f64::NEG_INFINITY);
            for &way in along {
                let (lo, hi) = over.along(way);
                let at = way.dot(self.centre);
                let turn = (way.x * cx).abs() + (way.y * cy).abs() + (way.z * cz).abs();
                let off = gamma(8) * turn + error * reach * (1.0 + gamma(8));
                down = down.min(lo - at - off);
                up = up.max(hi - at + off);
            }
            let (mut less, mut more) = (*least - up, *most - down);
            if let Some((lo, hi)) = self.weights.as_ref().and_then(|w| w.get(i)) {
                let ends = [lo * past.0, lo * past.1, hi * past.0, hi * past.1];
                less += ends.into_iter().fold(f64::INFINITY, f64::min);
                more += ends.into_iter().fold(f64::NEG_INFINITY, f64::max);
            }
            let sum = least.abs() + most.abs() + up.abs() + down.abs() + less.abs() + more.abs();
            (*least, *most) = (less - gamma(16) * sum, more + gamma(16) * sum);
        }
        let [(uu, _), uv, (vv, _)] = each;
        let across = size(uv);
        // (a NaN is no proof)
        uu > 0.0 && vv > 0.0 && uu * vv * (1.0 - gamma(4)) > across * across
    }
}

/// The inset over a part of its base.
struct Over<'a> {
    part: &'a Part,
    cone: Cone,
    side: f64,
    above: f64,
}

impl Over<'_> {
    /// The certified range of `x . way` over it.
    fn along(&self, way: Vec3) -> Range {
        let (lo, hi) = self.part.extent_along(way);
        let long = way.length() * (1.0 + gamma(4));
        let Ok(unit) = way.unitize() else {
            // (a zero vector, or one too short to have a direction: any normal at all)
            return (
                round_down(lo - self.above * long),
                round_up(hi + self.above * long),
            );
        };
        let up = unit.dot(self.cone.axis) * self.side;
        let least = cos_of_sum(up, self.cone.cos);
        let most = -cos_of_sum(-up, self.cone.cos);
        let reach = |cos: f64| self.above * long * cos;
        let off = gamma(16) * self.above * long;
        (
            round_down(lo + reach(least) - off),
            round_up(hi + reach(most) + off),
        )
    }
}

fn meets([a, b, c, d]: [f64; 4], [e, f, g, h]: [f64; 4]) -> bool {
    a < f && e < b && c < h && g < d
}

/// The lines across which a surface's first derivatives may jump: the knots inside its net that
/// stand there as many times as the degree, by `u` and by `v`.
#[derive(Debug, Default)]
pub(super) struct Lines([Vec<f64>; 2]);

impl Lines {
    /// Those of a net; `None` for one without knots.
    pub(super) fn of(net: &crate::nurbs::srf_basic::Surface) -> Option<Self> {
        let of = |knots: &[f64], degree: usize| {
            let (&first, &last) = (knots.first()?, knots.last()?);
            // (equal knots stand together)
            let runs = knots.chunk_by(|a, b| a == b);
            let runs = runs
                .filter(|run| run.len() >= degree)
                .filter_map(<[f64]>::first);
            Some(runs.copied().filter(|&t| first < t && t < last).collect())
        };
        Some(Self([
            of(net.u_knots(), net.p())?,
            of(net.v_knots(), net.q())?,
        ]))
    }

    fn cross(&self, [u0, u1, v0, v1]: [f64; 4]) -> bool {
        let Self([by_u, by_v]) = self;
        by_u.iter().any(|&t| u0 < t && t < u1) || by_v.iter().any(|&t| v0 < t && t < v1)
    }
}

/// The condition of the module docs: whether no point the base `all` has over the parameters of `s` is
/// nearer to the inset over `a`, `above` it on its `side`, than `above`.
///
/// # Errors
///
/// Those of the arithmetic; a cancellation.
pub(super) fn keeps_off(
    k: &Kernel,
    all: &Rc<Part>,
    lines: &Lines,
    (a, above, side): (&Part, f64, f64),
    s: &Part,
    binomials: &Binomials,
) -> Result<bool> {
    let ([a0, a1, a2, a3], [s0, s1, s2, s3]) = (a.uv, s.uv);
    let [r0, r1, r2, r3] = [a0.min(s0), a1.max(s1), a2.min(s2), a3.max(s3)];
    let rect = [r0, r1, r2, r3];
    let [u0, u1, v0, v1] = all.uv;
    let holds = u0 <= r0 && r1 <= u1 && v0 <= r2 && r3 <= v1;
    if !holds || lines.cross(rect) {
        return Ok(false);
    }
    // (a normal that may turn by more than a third of a right angle leaves nothing to tell)
    let Some(cone) = a.cone(k, binomials)?.filter(|c| c.cos > 0.5) else {
        return Ok(false);
    };
    let over = Over {
        part: a,
        cone,
        side,
        above,
    };
    let mut work = vec![Rc::clone(all)];
    for _ in 0..MAX_PARTS {
        let Some(part) = work.pop() else {
            return Ok(true);
        };
        k.check_cancelled(super::clearance::OP)?;
        // (by the parameters its points stand for: a cut lies beside the middle its rectangle ends at,
        // and a rectangle that starts there has points of both halves, #35649 review)
        if !meets(part.around(), rect) {
            continue;
        }
        let along_u = if let [leaf] = part.leaves.as_slice() {
            if leaf.bends(binomials)?.is_convex(&over) {
                continue;
            }
            // (one no larger than the rectangle is not told by its halves either: the pair is cut)
            let [p0, p1, p2, p3] = part.uv;
            let wide = (p1 - p0) / (r1 - r0);
            let high = (p3 - p2) / (r3 - r2);
            if wide.max(high).is_nan() || wide.max(high) <= 1.5 {
                return Ok(false);
            }
            wide > high
        } else {
            part.has_lines_across_u()
        };
        let Some(halves) = part.halves(k, along_u)? else {
            return Ok(false);
        };
        work.extend(halves);
    }
    Ok(false)
}

/// Whether `base` is a plane, or a part of one: by its kind, or by a net all of whose points lie in one
/// plane beyond doubt, three points at most or a coordinate they share to the last digit. A net with a
/// side drawn to a point has no normal there, so nothing else tells that of a flat triangle.
///
/// Pinned by `a_plane_is_told_by_its_points_and_a_nearly_flat_net_is_none`.
pub(super) fn is_plane(base: &Surface, net: Option<&crate::nurbs::srf_basic::Surface>) -> bool {
    if matches!(base.kind(), SurfaceKind::Plane(_)) {
        return true;
    }
    let Some(net) = net else {
        return false;
    };
    // (homogeneous, `X / W`: those of one weight are told by `X`)
    let mut points = net.rows().flatten();
    let Some(first) = points.next() else {
        return false;
    };
    let mut shared = [true; 3];
    let mut others: Vec<[f64; 3]> = Vec::new();
    for p in points {
        if p.w != first.w {
            return false;
        }
        let (at, from) = ([p.x, p.y, p.z], [first.x, first.y, first.z]);
        for (same, (a, b)) in shared.iter_mut().zip(at.iter().zip(from)) {
            *same &= *a == b;
        }
        if others.len() < 3 && at != from && !others.contains(&at) {
            others.push(at);
        }
    }
    others.len() < 3 || shared.contains(&true)
}

/// Whether the inset over the piece `leaf`, alone in the part `a`, `above` it on its `side`, is told to
/// be regular: at each of its points it has a tangent plane, the one of the base below.
///
/// An inset by more than the radius the base bends with folds back on itself in cusps. A cusp has no
/// tangent plane, so it can be nearest to a face without the line between them being square to
/// anything. The inset's derivative along a direction of the base is the base's own, changed by the
/// matrix `S_i . S_j - (x - S) . S_ij` with `x` the inset's point over `S`: where that is positive
/// definite the inset runs on as the base does. It is the matrix of the module docs at the one point
/// `S`, so [`Bends::is_convex`] over the piece itself tells it.
///
/// It is not asked of a plane, whose inset is a plane ([`is_plane`]). That a net is nearly flat says
/// little of how it bends: one that hardly moves along `u` at a place can turn there within a
/// millionth of a millionth of a millimetre (#39522 review,
/// `a_flat_piece_that_all_but_stops_is_not_told_to_have_a_regular_inset`).
///
/// Pinned by `a_face_that_bends_more_than_its_wall_is_not_told_clear_of_its_inset`: without it a cusp
/// 5.76 from its face passes for one farther than 5.93.
pub(super) fn is_regular(
    k: &Kernel,
    (a, leaf): (&Part, &Leaf),
    (above, side): (f64, f64),
    binomials: &Binomials,
) -> Result<bool> {
    let Some(cone) = a.cone(k, binomials)?.filter(|c| c.cos > 0.5) else {
        return Ok(false);
    };
    let over = Over {
        part: a,
        cone,
        side,
        above,
    };
    Ok(leaf.bends(binomials)?.is_convex(&over))
}

/// How far two pieces lie apart at most where they count alike: with `X / W` and `Y / V` for them,
/// `(X V - Y W) / (W V)`.
///
/// What a cut of the one moves it by counts along the way it was cut, and by how far it moves a
/// coordinate or a weight, each on its own. Counted along both, and by the largest coordinate, the
/// narrowest strips of a dome (`5e-6` of a parameter near 1, 182 mm from the origin) came out 0.0001
/// mm from themselves, and the arch did not pass for the face its own inset is made from (#39522).
///
/// Pinned by `a_net_cut_down_along_u_is_the_same_surface_over_its_narrowest_strip`.
fn apart(a: &Leaf, b: &Leaf, binomials: &Binomials) -> Result<f64> {
    let ([a0, a1, a2, a3], [b0, b1, b2, b3]) = (a.piece.uv, b.piece.uv);
    let both = [a0.max(b0), a1.min(b1), a2.max(b2), a3.min(b3)];
    let part = |of: &Leaf| -> [Bounded; 4] {
        let form = of.bounded();
        let ([u0, u1, v0, v1], [from_u, to_u, from_v, to_v]) = (of.piece.uv, both);
        // how far the sides of the piece itself may be off, against its length (#40645 review)
        let [own_u, own_v] = of.piece.off;
        let (own_u, own_v) = (own_u / (u1 - u0), own_v / (v1 - v0));
        if of.piece.uv == both && own_u == 0.0 && own_v == 0.0 {
            return form;
        }
        let within = |t: f64| if t > 0.0 { t.min(1.0) } else { 0.0 };
        let (at_u, at_v) = (
            |t: f64| within((t - u0) / (u1 - u0)),
            |t: f64| within((t - v0) / (v1 - v0)),
        );
        // how far the ends of such a part may be off, against the piece's own length: not at all
        // across the way it is not cut
        let off = |own: [f64; 2], kept: [f64; 2]| {
            let [from, to] = own;
            if own == kept {
                0.0
            } else {
                8.0 * f64::EPSILON * (1.0 + (from.abs() + to.abs()) / (to - from))
            }
        };
        let (off_u, off_v) = (
            own_u + off([u0, u1], [from_u, to_u]),
            own_v + off([v0, v1], [from_v, to_v]),
        );
        form.map(|f| {
            let slope = |f: &Bounded| f.f.max_abs_coefficient();
            let moved = 2.0 * (slope(&f.deriv_u()) * off_u + slope(&f.deriv_v()) * off_v);
            let mut part = f.restrict(at_u(from_u), at_u(to_u), at_v(from_v), at_v(to_v));
            // (a product and a difference carry what a function is off by as what a coefficient is)
            part.err = round_up(part.err + moved);
            part
        })
    };
    let ([x, y, z, w], [p, q, r, v]) = (part(a), part(b));
    let (least_w, least_v) = (range(&w).0, range(&v).0);
    if !(least_w > 0.0 && least_v > 0.0) {
        return Ok(f64::INFINITY);
    }
    let mut sum = 0.0;
    for (f, g) in [(&x, &p), (&y, &q), (&z, &r)] {
        let by = f
            .mul(&v, binomials)?
            .sub(&g.mul(&w, binomials)?, binomials)?;
        let (lo, hi) = range(&by);
        sum += lo.abs().max(hi.abs());
    }
    Ok(round_up(sum / (least_w * least_v) * (1.0 + gamma(16))))
}

/// How far the parts of the surfaces `all` and `face` over the same parameters lie apart at most;
/// `None` where they are not one surface, share no parameters, or are in so many patches that
/// `budget` comparisons do not reach over them all (two nets cut into strips across each other have
/// one for every pair of strips; #39522 review). Pinned by
/// `a_net_cut_down_along_u_is_the_same_surface_over_its_narrowest_strip`.
pub(super) fn apart_at_most(
    k: &Kernel,
    all: &Rc<Part>,
    face: &Part,
    binomials: &Binomials,
    budget: usize,
) -> Result<Option<f64>> {
    let (mut most, mut compared) = (None, 0_usize);
    for leaf in &face.leaves {
        let mut work = vec![Rc::clone(all)];
        while let Some(part) = work.pop() {
            k.check_cancelled("query::contact::apart_at_most")?;
            if !meets(part.around(), leaf.piece.around()) {
                continue;
            }
            if let [other] = part.leaves.as_slice() {
                if compared == budget {
                    return Ok(None);
                }
                compared += 1;
                let by = apart(leaf, other, binomials)?;
                if by.is_nan() || by > SAME {
                    return Ok(None);
                }
                most = Some(by.max(most.unwrap_or(0.0)));
            } else if let Some(halves) = part.halves(k, part.has_lines_across_u())? {
                work.extend(halves);
            } else {
                return Ok(None);
            }
        }
    }
    Ok(most)
}
