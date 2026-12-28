//! What the round past a wall's tips proves of its fitted parts, over whole spans, and the stop
//! its loops watch for. Nothing here is decided by samples: a point that is off refuses at once,
//! but only an enclosure accepts.
//!
//! **An end's section** ([`Cut::cubic_error`]). The section at the angle phi is S(phi), with t
//! given by the end's plane: `n . (P(t) + c way(t)) = level`. For a span of angles, an interval
//! T is proved to hold t (the plane's sides differ at its two ends, and the section's slope along
//! t has one sign over it), the Taylor coefficients of S are enclosed over it by interval
//! arithmetic, and a cubic Hermite piece on `h` is within `h^4 / 384 max |S''''|` of S, plus what
//! its end values and slopes are off by.
//!
//! **The ball clear of the wall** ([`clear_of_the_wall`]). A stretch of the ball's centre (its
//! fitted net's control points, within the fit's bound) and a stretch of the wall are apart where
//! their control points are along one direction. Beside its own contact the ball touches the wall
//! and no such direction exists: there the wall runs within a quarter turn of its direction at
//! the contact and nowhere bends tighter than the ball. Then it is a graph over the tangent at
//! the contact, the sine of whose slope grows no faster than the ball's, so it stays outside.

use super::{between, bezier_jet, cross2, dot2, Profile};
use crate::blend::fillet_section::interval::{sin_cos_certified, Ivl};
use crate::math::{det, Point2};
use crate::nurbs::planar_offset::ProfilePiece;
use crate::{Kernel, SolidError};
use core::cell::{Cell, RefCell};

/// The kernel's cancel token as the construction polls it: a stop ends it with `None`, and
/// [`Watch::finish`] tells that stop from a round that is not built. One that is limited
/// ([`Watch::limited`]) ends it with `None` too once so much work is done, which is no stop.
pub struct Watch<'k> {
    kernel: &'k Kernel,
    stop: RefCell<Option<SolidError>>,
    left: Cell<usize>,
}

impl<'k> Watch<'k> {
    /// A watch on `kernel`'s token.
    #[must_use]
    pub const fn new(kernel: &'k Kernel) -> Self {
        Self {
            kernel,
            stop: RefCell::new(None),
            left: Cell::new(usize::MAX),
        }
    }

    /// A watch on `kernel`'s token that gives up after `work` ([`Watch::spend`]): counted, not
    /// timed, so the same body gets the same answer everywhere.
    #[must_use]
    pub const fn limited(kernel: &'k Kernel, work: usize) -> Self {
        Self {
            kernel,
            stop: RefCell::new(None),
            left: Cell::new(work),
        }
    }

    /// [`Watch::go_on`] after `work` more, in distances between two points taken: `None` too
    /// once more is done than the watch allows, then and from there on.
    #[must_use]
    pub fn spend(&self, work: usize) -> Option<()> {
        // (a watch with no limit never runs out)
        if self.left.get() != usize::MAX {
            self.left.set(self.left.get().saturating_sub(work));
        }
        self.go_on()
    }

    /// `None` once the kernel is to stop, or a limited watch has no work left.
    #[must_use]
    pub fn go_on(&self) -> Option<()> {
        if self.left.get() == 0 || self.stop.borrow().is_some() {
            return None;
        }
        match self.kernel.check_cancelled("blend::exact_round::wall_tips") {
            Ok(()) => Some(()),
            Err(e) => {
                *self.stop.borrow_mut() = Some(e);
                None
            }
        }
    }

    /// `made`, or the stop that came while it was made.
    ///
    /// # Errors
    /// The stop.
    pub fn finish<T>(self, made: T) -> crate::Result<T> {
        match self.stop.into_inner() {
            Some(e) => Err(e),
            None => Ok(made),
        }
    }
}

/// A function's Taylor coefficients to the fourth, each enclosed.
type Series = [Ivl; 5];

const ZERO: Ivl = Ivl::new(0.0, 0.0);

fn at(a: &[Ivl], i: usize) -> Ivl {
    a.get(i).copied().unwrap_or(ZERO)
}

fn iv(x: f64) -> Ivl {
    Ivl::from(x)
}

fn plus(a: &Series, b: &Series) -> Series {
    core::array::from_fn(|i| at(a, i) + at(b, i))
}

fn times(a: &Series, b: &Series) -> Series {
    core::array::from_fn(|k| (0..=k).fold(ZERO, |s, i| s + at(a, i) * at(b, k - i)))
}

fn by(a: &Series, s: Ivl) -> Series {
    a.map(|x| x * s)
}

/// `1 / sqrt(s)`.
fn inverse_root(s: &Series) -> Series {
    let (mut root, mut out) = ([ZERO; 5], [ZERO; 5]);
    let r0 = at(s, 0).sqrt();
    for k in 0..5 {
        let v = if k == 0 {
            r0
        } else {
            let inner = (1..k).fold(at(s, k), |x, i| x - at(&root, i) * at(&root, k - i));
            inner / (iv(2.0) * r0)
        };
        if let Some(x) = root.get_mut(k) {
            *x = v;
        }
        let one = if k == 0 { iv(1.0) } else { ZERO };
        let q = (0..k).fold(one, |x, i| x - at(&out, i) * at(&root, k - i)) / r0;
        if let Some(x) = out.get_mut(k) {
            *x = q;
        }
    }
    out
}

/// `f(t(phi))` from f's coefficients in t and t's in phi (its first, t itself, not used).
fn compose(f: &Series, t: &Series) -> Series {
    let mut step = *t;
    step[0] = ZERO;
    let mut power = [iv(1.0), ZERO, ZERO, ZERO, ZERO];
    let mut out = [ZERO; 5];
    for k in 0..5 {
        out = plus(&out, &by(&power, at(f, k)));
        power = times(&power, &step);
    }
    out
}

fn binom(n: usize, k: usize) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    (0..k).fold(1.0, |b, i| b * (n - i) as f64 / (i + 1) as f64)
}

/// One coordinate of the polynomial `c` at any t of `t`: its first six Taylor coefficients.
fn taylor(c: &ProfilePiece, t: Ivl, of: impl Fn(&Point2) -> f64) -> [Ivl; 6] {
    let span = iv(c.b) - iv(c.a);
    let mid = t.mid();
    let u = (iv(mid) - iv(c.a)) / span;
    let mut row: Vec<Ivl> = c.cps.iter().map(|p| iv(of(p))).collect();
    let degree = row.len().saturating_sub(1);
    // at the middle, by its differences
    let mut here = Vec::new();
    let mut over = iv(1.0);
    for j in 0..=degree {
        let mut cast = row.clone();
        while cast.len() > 1 {
            cast = cast
                .iter()
                .zip(cast.iter().skip(1))
                .map(|(&a, &b)| a + u * (b - a))
                .collect();
        }
        here.push(at(&cast, 0) * iv(binom(degree, j)) / over);
        over = over * span;
        row = row
            .iter()
            .zip(row.iter().skip(1))
            .map(|(&a, &b)| b - a)
            .collect();
    }
    // and from there over the whole of `t`
    let off = t - iv(mid);
    core::array::from_fn(|j| {
        (j..here.len())
            .rev()
            .fold(ZERO, |s, i| s * off + at(&here, i) * iv(binom(i, j)))
    })
}

/// How the way in from the wall is given over a span.
#[derive(Clone, Copy)]
pub(super) enum Way {
    /// The ball rolls: `r m`.
    Rolls,
    /// Toward the tip's contact.
    To(Point2),
}

/// An end's plane cutting the round over one polynomial of the profile, in the cap's plane.
pub(super) struct Cut<'a> {
    pub piece: &'a ProfilePiece,
    pub way: Way,
    pub side: f64,
    pub r: f64,
    pub normal: Point2,
    pub level: f64,
}

/// A point of the section in the cap's plane and its height, with its derivative by the angle.
#[derive(Clone, Copy)]
pub(super) struct Node {
    pub phi: f64,
    pub t: f64,
    pub p: [f64; 3],
    pub d: [f64; 3],
}

/// The section over a span of angles.
struct Over {
    s: [Series; 3],
    /// Its t: the interval proved to hold it, its derivative by the angle, and whether that has
    /// one sign (it is `cos(phi)` times the way in along the plane's normal, over the slope).
    t: Ivl,
    dt: Ivl,
    one_way: bool,
}

impl Cut<'_> {
    /// The profile's and the way's coefficients in t, and the way's own share of the slope:
    /// what `P'` is times along t is `1 - c` of it.
    fn along(&self, t: Ivl) -> ([Series; 2], [Series; 2], Ivl) {
        let (x, y) = (
            taylor(self.piece, t, |p| p.x),
            taylor(self.piece, t, |p| p.y),
        );
        let low = |a: &[Ivl; 6]| -> Series { core::array::from_fn(|i| at(a, i)) };
        #[allow(clippy::cast_precision_loss)]
        let slope = |a: &[Ivl; 6]| -> Series {
            core::array::from_fn(|i| at(a, i + 1) * iv((i + 1) as f64))
        };
        let p = [low(&x), low(&y)];
        match self.way {
            Way::To(v) => {
                let to = |s: &Series, v: f64| -> Series {
                    core::array::from_fn(|i| if i == 0 { iv(v) } else { ZERO } - at(s, i))
                };
                ([p[0], p[1]], [to(&p[0], v.x), to(&p[1], v.y)], iv(1.0))
            }
            Way::Rolls => {
                let (dx, dy) = (slope(&x), slope(&y));
                let over = inverse_root(&plus(&times(&dx, &dx), &times(&dy, &dy)));
                let reach = iv(self.side) * iv(self.r);
                let way = [
                    by(&times(&dy, &over), iv(-1.0) * reach),
                    by(&times(&dx, &over), reach),
                ];
                // r k = r side (P' x P'') / |P'|^3
                let turn = at(&dx, 0) * at(&dy, 1) - at(&dy, 0) * at(&dx, 1);
                let o = at(&over, 0);
                (p, way, reach * turn * o * o * o)
            }
        }
    }

    /// The plane's side of the round's point at `t` and the shares in `c`.
    fn beside(&self, t: f64, c: Ivl) -> Ivl {
        let (p, w, _) = self.along(iv(t));
        let on =
            |a: &[Series; 2]| iv(self.normal.x) * at(&a[0], 0) + iv(self.normal.y) * at(&a[1], 0);
        on(&p) + c * on(&w) - iv(self.level)
    }

    /// The section over the angles `phi`, its t near `near`.
    fn over(&self, phi: Ivl, near: Ivl) -> Option<Over> {
        let (sin, cos) = sin_cos_certified(phi);
        let sixth = iv(1.0) / iv(6.0);
        let c: Series = [
            iv(1.0) - sin,
            iv(-1.0) * cos,
            sin * iv(0.5),
            cos * sixth,
            iv(-1.0) * sin / iv(24.0),
        ];
        // an interval the section's t does not leave: the plane passes between its ends
        let mut more = 0.05 * (near.hi - near.lo) + 1.0e-12 * (1.0 + near.mag());
        let mut held = None;
        for _ in 0..8 {
            let t = Ivl::new(near.lo - more, near.hi + more);
            let (lo, hi) = (self.beside(t.lo, at(&c, 0)), self.beside(t.hi, at(&c, 0)));
            if (lo.hi < 0.0 && hi.lo > 0.0) || (lo.lo > 0.0 && hi.hi < 0.0) {
                held = Some(t);
                break;
            }
            more *= 4.0;
        }
        let t = held?;
        let (p, w, share) = self.along(t);
        let n = [iv(self.normal.x), iv(self.normal.y)];
        let on = |a: &[Series; 2]| plus(&by(&a[0], n[0]), &by(&a[1], n[1]));
        let (np, nw) = (on(&p), on(&w));
        let slope = at(&np, 1) * (iv(1.0) - at(&c, 0) * share);
        if !(slope.is_finite() && slope.mig() > 0.0) {
            return None;
        }
        // t's own coefficients, each from the plane's equation at its order
        let mut ts = [t, ZERO, ZERO, ZERO, ZERO];
        for k in 1..5 {
            let f = plus(&compose(&np, &ts), &times(&c, &compose(&nw, &ts)));
            if let Some(x) = ts.get_mut(k) {
                *x = iv(-1.0) * at(&f, k) / slope;
            }
        }
        let across = |i: &Series, w: &Series| plus(&compose(i, &ts), &times(&c, &compose(w, &ts)));
        let r = iv(self.r);
        Some(Over {
            s: [
                across(&p[0], &w[0]),
                across(&p[1], &w[1]),
                [
                    r * (cos - iv(1.0)),
                    iv(-1.0) * r * sin,
                    iv(-0.5) * r * cos,
                    r * sin * sixth,
                    r * cos / iv(24.0),
                ],
            ],
            t,
            dt: at(&ts, 1),
            one_way: at(&nw, 0).mig() > 0.0,
        })
    }

    /// A proved bound of how far the cubic Hermite piece through `a` and `b` is from the
    /// section anywhere between them, and the t's the section reaches there. `beyond`: the
    /// profile's other polynomials, those the section passes into within `sliver` of an end.
    pub(super) fn cubic_error(
        &self,
        a: &Node,
        b: &Node,
        beyond: &[&ProfilePiece],
        sliver: f64,
    ) -> Option<(f64, [f64; 2])> {
        let near = Ivl::new(a.t.min(b.t), a.t.max(b.t));
        let phi = Ivl::new(a.phi, b.phi);
        let whole = self.over(phi, near)?;
        let h = (iv(b.phi) - iv(a.phi)).mag();
        let size = |f: &dyn Fn(usize, &Series) -> f64| {
            let sq = (0..).zip(&whole.s).fold(iv(0.0), |s, (i, c)| {
                let x = iv(f(i, c));
                s + x * x
            });
            sq.sqrt().hi
        };
        // h^4 / 384 of the fourth derivative, 24 times its coefficient
        let mut worst = size(&|_, c| at(c, 4).mag()) * h * h * h * h / 16.0;
        let (mut value, mut slope) = (0.0_f64, 0.0_f64);
        for end in [a, b] {
            let exact = self.over(iv(end.phi), iv(end.t))?;
            let apart = |k: usize, is: &[f64; 3]| {
                exact
                    .s
                    .iter()
                    .zip(is)
                    .fold(iv(0.0), |s, (c, &x)| {
                        let d = iv((at(c, k) - iv(x)).mag());
                        s + d * d
                    })
                    .sqrt()
                    .hi
            };
            value = value.max(apart(0, &end.p));
            slope += apart(1, &end.d);
        }
        worst += value + h * slope * (4.0 / 27.0);
        for &next in beyond {
            // both polynomials' sections leave the break with one value and one slope: over the
            // sliver they part by half their second derivatives' sum
            let other = Cut {
                piece: next,
                ..*self
            }
            .over(phi, near)?;
            let bend = size(&|i, c| {
                at(c, 2).mag() + other.s.get(i).map_or(f64::INFINITY, |o| at(o, 2).mag())
            });
            // (the profile's own slopes agree to 1e-7 of them there)
            let run = size(&|_, c| at(c, 1).mag());
            worst += sliver * (sliver * bend + 1.0e-6 * run);
        }
        // the t's: the ends' own where the section runs one way between them, or strays past
        // them by no more than rounding
        let still = whole.dt.mag() * h <= 1.0e-9 * (1.0 + near.mag());
        let reach = if whole.one_way || still {
            near
        } else {
            whole.t
        };
        worst
            .is_finite()
            .then_some((worst * (1.0 + 1.0e-12), [reach.lo, reach.hi]))
    }
}

/// What 256 pairs of stretches cost, in distances ([`Watch::spend`]).
const PAIRS_WORK: usize = 1 << 16;

/// The most pairs of stretches the clearance is proved on.
const MAX_PAIRS: usize = 200_000;

/// The most halvings of one polynomial its bend is proved within.
const MAX_BEND_SPLITS: usize = 10;

fn less(a: Point2, b: Point2) -> Point2 {
    Point2::new(a.x - b.x, a.y - b.y)
}

fn halves(c: &ProfilePiece) -> Option<[ProfilePiece; 2]> {
    let (mut lo, mut hi, mut row) = (Vec::new(), Vec::new(), c.cps.clone());
    while let (Some(&f), Some(&l)) = (row.first(), row.last()) {
        lo.push(f);
        hi.push(l);
        row = row
            .iter()
            .zip(row.iter().skip(1))
            .map(|(a, b)| Point2::new(0.5 * (a.x + b.x), 0.5 * (a.y + b.y)))
            .collect();
    }
    hi.reverse();
    let mid = 0.5 * (c.a + c.b);
    (mid > c.a && mid < c.b).then_some([
        ProfilePiece {
            a: c.a,
            b: mid,
            cps: lo,
        },
        ProfilePiece {
            a: mid,
            b: c.b,
            cps: hi,
        },
    ])
}

fn hodograph(c: &[Point2]) -> Vec<Point2> {
    #[allow(clippy::cast_precision_loss)]
    let p = c.len().saturating_sub(1) as f64;
    c.iter()
        .zip(c.iter().skip(1))
        .map(|(&a, &b)| {
            let d = less(b, a);
            Point2::new(p * d.x, p * d.y)
        })
        .collect()
}

/// Whether the wall over `[a, b]` is proved to run within a quarter turn of itself, nowhere
/// bending toward the ball tighter than it: `r (P' x P'') <= |P'|^3`.
fn gentle(prof: &Profile, r: f64, a: f64, b: f64) -> Option<bool> {
    let cut = between(&prof.pieces, a, b)?;
    let along = *hodograph(&cut.get(cut.len() / 2)?.cps).first()?;
    // every direction's slope against that one
    let (mut least, mut most) = (0.0_f64, 0.0_f64);
    for d in cut.iter().flat_map(|c| hodograph(&c.cps)) {
        let x = dot2(along, d);
        if x.is_nan() || x <= 0.0 {
            return Some(false);
        }
        let s = cross2(along, d) / x;
        (least, most) = (least.min(s), most.max(s));
    }
    if 1.0 + least * most <= 1.0e-9 {
        return Some(false);
    }
    let long = dot2(along, along).sqrt();
    let mut left: Vec<(ProfilePiece, usize)> = cut.into_iter().map(|c| (c, 0)).collect();
    while let Some((c, depth)) = left.pop() {
        let d = hodograph(&c.cps);
        let dd = hodograph(&d);
        let (n, m) = (d.len().checked_sub(1)?, dd.len().checked_sub(1)?);
        let mut turn = vec![0.0_f64; n + m + 1];
        for (i, &x) in d.iter().enumerate() {
            for (j, &y) in dd.iter().enumerate() {
                if let Some(t) = turn.get_mut(i + j) {
                    *t +=
                        prof.side * cross2(x, y) * binom(n, i) * binom(m, j) / binom(n + m, i + j);
                }
            }
        }
        // (rounding, far under this)
        let fastest = d.iter().fold(0.0_f64, |s, &x| s.max(dot2(x, x).sqrt()));
        let slack = 1.0e-12 * fastest * fastest * fastest;
        let slowest = d
            .iter()
            .fold(f64::INFINITY, |s, &x| s.min(dot2(along, x) / long));
        let tightest = turn.iter().fold(0.0_f64, |s, &x| s.max(x));
        if r * tightest + slack <= slowest * slowest * slowest {
            continue;
        }
        let over = |t: Option<&f64>, d: Option<&Point2>| {
            t.zip(d).is_none_or(|(&t, &d)| {
                let l = dot2(d, d).sqrt();
                r * t >= l * l * l
            })
        };
        if depth == MAX_BEND_SPLITS || over(turn.first(), d.first()) || over(turn.last(), d.last())
        {
            return Some(false);
        }
        left.extend(halves(&c)?.map(|c| (c, depth + 1)));
    }
    Some(true)
}

/// Whether the ball stays clear of the whole rim while its centre runs over `centre` (the
/// offset's fitted pieces, within `off` of the exact ones): nowhere nearer the profile than `r`
/// less `tol`. `None` where that is not proved.
pub(super) fn clear_of_the_wall(
    watch: &Watch<'_>,
    prof: &Profile,
    centre: &[ProfilePiece],
    off: f64,
    r: f64,
    tol: f64,
) -> Option<bool> {
    let size = prof
        .pieces
        .iter()
        .flat_map(|c| &c.cps)
        .fold(r, |s, p| s.max(p.x.abs()).max(p.y.abs()));
    // the fit's bound, and rounding
    let off = off + 64.0 * f64::EPSILON * size;
    let need = r - tol + off;
    // the pairs one at a time, so no more are held than one of them is halved into
    let mut pairs = centre
        .iter()
        .flat_map(|c| prof.pieces.iter().map(move |w| (c, w)));
    let mut left: Vec<(ProfilePiece, ProfilePiece)> = Vec::new();
    let mut looked = 0usize;
    while let Some((c, w)) = left
        .pop()
        .or_else(|| pairs.next().map(|(c, w)| (c.clone(), w.clone())))
    {
        if looked.trailing_zeros() >= 8 {
            watch.spend(PAIRS_WORK)?;
        }
        looked += 1;
        if looked > MAX_PAIRS {
            return None;
        }
        let ends = |c: &ProfilePiece| Some([*c.cps.first()?, *c.cps.last()?]);
        let ([c0, c1], [w0, w1]) = (ends(&c)?, ends(&w)?);
        let middle = |a: Point2, b: Point2| Point2::new(0.5 * (a.x + b.x), 0.5 * (a.y + b.y));
        let to = less(middle(w0, w1), middle(c0, c1));
        let long = det::hypot(to.x, to.y);
        if long > 0.0 {
            let from = c
                .cps
                .iter()
                .fold(f64::NEG_INFINITY, |s, &p| s.max(dot2(to, p)));
            let near = w.cps.iter().fold(f64::INFINITY, |s, &p| s.min(dot2(to, p)));
            if (near - from) / long >= need {
                continue;
            }
        }
        if gentle(prof, r, c.a.min(w.a), c.b.max(w.b))? {
            continue;
        }
        // a point too near is no question of proof
        let mid = |c: &ProfilePiece| Some(bezier_jet(&c.cps, 0.5)?[0]);
        let d = less(mid(&w)?, mid(&c)?);
        if det::hypot(d.x, d.y) < r - tol - off {
            return Some(false);
        }
        let length = |c: &ProfilePiece| {
            c.cps.windows(2).fold(0.0, |s, p| match p {
                [a, b] => {
                    let d = less(*b, *a);
                    s + det::hypot(d.x, d.y)
                }
                _ => s,
            })
        };
        if length(&c) > length(&w) {
            left.extend(halves(&c)?.map(|c| (c, w.clone())));
        } else {
            left.extend(halves(&w)?.map(|w| (c.clone(), w)));
        }
    }
    Some(true)
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // a test measures by hand
mod tests {
    use super::*;
    use crate::kernel::KernelOptions;

    fn piece(a: f64, b: f64, cps: &[[f64; 2]]) -> ProfilePiece {
        ProfilePiece {
            a,
            b,
            cps: cps.iter().map(|p| Point2::new(p[0], p[1])).collect(),
        }
    }

    /// The bound of an end's section holds at a thousand points of it, and is no more than
    /// a few times what the cubic is off by; an end moved off the section is in it.
    #[test]
    fn a_section_s_cubic_is_within_its_bound_all_along() {
        let own = piece(
            0.0,
            2.0,
            &[[-6.0, 0.4], [-2.0, 2.2], [2.5, 1.9], [6.0, -0.7]],
        );
        let (r, normal) = (2.0, Point2::new(det::cos(0.3), det::sin(0.3)));
        let cut = Cut {
            piece: &own,
            way: Way::Rolls,
            side: -1.0,
            r,
            normal,
            level: 0.2,
        };
        // the section by bisection along t
        let at = |phi: f64| {
            let (sin, cos) = det::sin_cos(phi);
            let point = |t: f64| {
                let [p, d, _] = bezier_jet(&own.cps, t / 2.0).unwrap();
                let l = det::hypot(d.x, d.y);
                let c = (1.0 - sin) * r;
                Point2::new(p.x + c * d.y / l, p.y - c * d.x / l)
            };
            let (mut lo, mut hi) = (0.0, 2.0);
            for _ in 0..80 {
                let t = 0.5 * (lo + hi);
                if dot2(normal, point(t)) < 0.2 {
                    lo = t;
                } else {
                    hi = t;
                }
            }
            let q = point(lo);
            (lo, [q.x, q.y, -r * (1.0 - cos)])
        };
        let node = |phi: f64| {
            let (t, p) = at(phi);
            let (a, b) = (at(phi - 1.0e-5).1, at(phi + 1.0e-5).1);
            let d = core::array::from_fn(|i| (b[i] - a[i]) / 2.0e-5);
            Node { phi, t, p, d }
        };
        for (from, to) in [(0.2, 0.5), (0.7, 1.1), (1.2, 1.5)] {
            let (a, b) = (node(from), node(to));
            let (bound, reach) = cut.cubic_error(&a, &b, &[], 0.0).unwrap();
            let h = to - from;
            let mut worst = 0.0_f64;
            for i in 0..=1000 {
                let u = f64::from(i) / 1000.0;
                let v = 1.0 - u;
                let (t, p) = at(from + h * u);
                assert!(reach[0] - 1e-12 <= t && t <= reach[1] + 1e-12);
                let off = (0..3)
                    .map(|k| {
                        let c = [
                            a.p[k],
                            a.p[k] + h / 3.0 * a.d[k],
                            b.p[k] - h / 3.0 * b.d[k],
                            b.p[k],
                        ];
                        let x = v * v * v * c[0]
                            + 3.0 * u * v * v * c[1]
                            + 3.0 * u * u * v * c[2]
                            + u * u * u * c[3];
                        (x - p[k]) * (x - p[k])
                    })
                    .sum::<f64>()
                    .sqrt();
                worst = worst.max(off);
            }
            assert!(worst <= bound, "{from}..{to}: {worst} over {bound}");
            assert!(
                bound < 20.0 * worst + 1e-8,
                "{from}..{to}: {bound}, {worst}"
            );
            let mut moved = b;
            moved.p[1] += 1e-3;
            assert!(cut.cubic_error(&a, &moved, &[], 0.0).unwrap().0 >= 1e-3);
        }
    }

    /// The search for where a fold's two sides cross is stopped while it runs, and ends within a
    /// limited watch's work: two sides of 4000 samples that never meet are 16 million pairs.
    #[test]
    fn the_crossing_search_stops_when_its_watch_does() {
        use super::super::first_crossing;
        use crate::kernel::CancelToken;
        let side = |y: f64| -> Vec<(f64, Point2, f64)> {
            (0..4000)
                .map(|i| (f64::from(i), Point2::new(f64::from(i), y), 1.0))
                .collect()
        };
        let (left, right) = (side(0.0), side(1.0));
        let token = CancelToken::after_polls(10);
        let mut kernel = Kernel::new(&KernelOptions::default());
        kernel.set_cancel_token(token.clone());
        let watch = Watch::new(&kernel);
        assert!(first_crossing(&watch, &left, &right).is_none());
        assert_eq!(token.polls(), Some(10), "no poll after the stop");
        assert!(
            watch.finish(()).is_err(),
            "a stop, not a fold without a crossing"
        );
        // out of work after 3 of the 3999 rows, which is no stop
        let token = CancelToken::after_polls(u64::MAX);
        kernel.set_cancel_token(token.clone());
        let watch = Watch::limited(&kernel, 10_000);
        assert!(first_crossing(&watch, &left, &right).is_none());
        assert_eq!(token.polls(), Some(2));
        assert!(watch.go_on().is_none(), "and nothing is done after it");
        assert!(watch.finish(()).is_ok());
    }

    /// A needle of the wall that reaches the ball only between two of its evenly spaced centres
    /// is met; one that stops short of the ball is not.
    #[test]
    fn a_needle_between_two_centres_is_met() {
        let kernel = Kernel::new(&KernelOptions::default());
        for (short, clear) in [(-0.01, false), (0.01, true)] {
            for x in [3.4375, 4.6875, 5.123] {
                // a straight run with the ball rolling on it, and the needle from high above
                let low = 2.0 + short;
                // (a cubic's middle is three quarters of the way to its inner points)
                let inner = (low - 0.25 * 9.0) / 0.75;
                let prof = Profile {
                    pieces: vec![
                        piece(
                            0.0,
                            1.0,
                            &[
                                [0.0, 0.0],
                                [10.0 / 3.0, 0.0],
                                [20.0 / 3.0, 0.0],
                                [10.0, 0.0],
                            ],
                        ),
                        piece(
                            1.0,
                            2.0,
                            &[[10.0, 9.0], [9.0, 9.0], [8.0, 9.0], [x + 0.01, 9.0]],
                        ),
                        piece(
                            2.0,
                            3.0,
                            &[
                                [x + 0.01, 9.0],
                                [x + 0.01, inner],
                                [x - 0.01, inner],
                                [x - 0.01, 9.0],
                            ],
                        ),
                    ],
                    side: 1.0,
                    run: [0.0, 1.0],
                };
                let centre = [piece(0.0, 1.0, &[[0.0, 1.0], [10.0, 1.0]])];
                let watch = Watch::new(&kernel);
                let found = clear_of_the_wall(&watch, &prof, &centre, 0.0, 1.0, 1e-7);
                assert_eq!(found == Some(true), clear, "{short} short, at {x}");
            }
        }
    }
}
