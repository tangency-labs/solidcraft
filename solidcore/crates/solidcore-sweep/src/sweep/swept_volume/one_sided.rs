//! The certificate that a face cut along its characteristic is sorted right: that the motion
//! crosses each piece of it one way, over the whole piece, whatever found the cuts.
//!
//! A piece is sorted as leaving the solid or not from one point inside it ([`super::Side`]),
//! which is right only if `n · v` keeps its sign over it. Here that is proved from the result, the
//! pieces and their trims, not from how the characteristic was found.
//!
//! **The polynomial.** On a rational Bézier patch `S = X / w` of the face's surface (`X` and `w`
//! its homogeneous coordinates), with `x` for the vector product,
//! `S_u x S_v = M / w³`, `M = w X_u x X_v + w_v X x X_u + w_u X_v x X`, and the velocity of a point is
//! `V / w`, `V` linear in `X` and `w`; so `N = M · V` is a polynomial with the sign of `n · v`. Where a
//! side of the patch is a pole (`M` vanishes along it), `M` is divided by the distance from that
//! side, which leaves its sign and gives the pole a normal.
//!
//! **What is proved.** For each piece, with `s` the sign it is sorted by, `s N ≥ -e` over the whole
//! piece, `e` the tolerance as below. A least value of `s N` over the part of a piece in one
//! patch is taken (it is compact) at one of three places, and each is shown to hold none below
//! `-e`:
//! 1. inside the patch and the piece. There the gradient of `N` vanishes. The patch is cut into
//!    boxes until each has `N_u` or `N_v` of one sign (no such point), or `N` within `e` of nought, or
//!    `N` of one sign and every piece that reaches into the box sorted by that sign;
//! 2. on a side of the patch inside the piece. The same, along the side, with the derivative
//!    along it, and at the patch's corners. (A side of the surface's own domain is a trim of
//!    the piece, unless it is a pole.)
//! 3. on the piece's trims. `s N ≥ -e` is shown along each of them from its value at the ends of short
//!    parts and a bound of its second derivative ([`super::super::bounds::above_chord`]), so a
//!    trim that lies within the tolerance of the characteristic is proved to in steps far longer
//!    than the tolerance.
//!
//! **The tolerance** `e` at a point is the larger of two, for a length `d` given: `N` that the
//! motion's whole length turns into a step of at most `d` out of the solid (`n · v ≤ d`, `v` the
//! motion's whole velocity), and `N` whose nought lies within `d` along the surface, by its
//! derivative there. It is measured at the point asked about, and what it bounds is `N` there. So a
//! piece sorted wrongly somewhere has its least `N` within `d`, of width or of motion, at that point.
//! That is no bound on the whole strip about it: where `|M|` or the slope of `N` varies over the
//! patch, as beside a pole, the strip can be wider than `d` and `n · v` in it past `-d` (1.3e-3 wide
//! and -2.2e-5 were measured for `d` = 2e-6).
//!
//! What is not shown is refused: a characteristic no cut follows, a cut that strays from it, a
//! piece sorted by a point on the wrong side of either. Nothing is taken from a sample, and no
//! step here depends on how the cuts were made.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use super::super::bounds::{above_chord, one_signed, patches, Net2, Part2, Patch, Quick, Tensor};
use super::{Motion, V};
use crate::blend::fillet_section::interval::Ivl;
use crate::eval::geometry::{Curve2, Surface};

/// The most boxes, sides' parts and trims' parts looked at for one surface.
pub const BUDGET: usize = 1 << 20;
/// `locate` is asked with no point once in two to this many of them.
const POLL: u32 = 10;
/// The most halvings of one of them.
const MOST_HALVINGS: u32 = 40;
/// The narrowest box (in a patch's `[0, 1]²`) `N`'s derivatives are read off its own
/// coefficients over.
const NARROW: f64 = 1e-3;
/// A patch's `[0, 1]` with a hair of slack, so that a trim along its side is looked at from both
/// sides, and one along the surface's own side is not lost to rounding.
const UNIT: [f64; 2] = [-1e-9, 1.0 + 1e-9];
/// How large the coefficients of the normal along a pole's side may be against its largest
/// anywhere: rounding, no more. They are dropped, which is felt only within this share of the
/// patch from the pole.
const POLE: f64 = 1e-12;

/// The length [`one_sided`] proves to for characteristics fitted within `tolerance`: twice it, as
/// the split carries a fitted curve onto the face within the tolerance again.
#[must_use]
pub fn length(tolerance: f64) -> f64 {
    2.0 * tolerance
}

/// A piece of a cut face.
#[derive(Clone, Debug)]
pub struct Piece {
    /// Whether it is sorted as moving along the surface's own normal (`S_u x S_v`); otherwise as
    /// moving against it, or along the surface.
    pub along_normal: bool,
    /// Its trims in the surface's parameters.
    pub trims: Vec<Curve2>,
}

/// Why a face is not proved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unproved {
    /// Its surface or a trim has no form here.
    Kind,
    /// A trim of the piece strays from the characteristic, or off the surface.
    Trim(usize),
    /// Part of a piece moves the other way than it is sorted by.
    Inside(usize),
    /// More work than [`BUDGET`].
    Budget,
}

/// A failure: not proved, or the caller's own error, passed up.
#[derive(Debug)]
pub enum Failed<E> {
    /// Not proved.
    Unproved(Unproved),
    /// What `locate` answered.
    Caller(E),
}

fn ivl(x: f64) -> Ivl {
    Ivl::from(x)
}

fn cross(a: &[Tensor; 3], b: &[Tensor; 3]) -> Option<[Tensor; 3]> {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    let of = |p: &Tensor, q: &Tensor, r: &Tensor, s: &Tensor| p.product(q).minus(&r.product(s));
    Some([
        of(a1, b2, a2, b1)?,
        of(a2, b0, a0, b2)?,
        of(a0, b1, a1, b0)?,
    ])
}

fn plus(a: &[Tensor; 3], b: &[Tensor; 3]) -> Option<[Tensor; 3]> {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    Some([a0.plus(b0)?, a1.plus(b1)?, a2.plus(b2)?])
}

/// The numerator of `n · v` on one patch, and what its tolerance is measured by.
struct Field {
    domain: [[f64; 2]; 2],
    /// `N`, the poles divided out.
    n: Quick,
    /// `N_u`, `N_v`, `N_uu`, `N_uv` and `N_vv`.
    slopes: [Quick; 5],
    /// `M`, the poles divided out.
    m: [Quick; 3],
    /// The homogeneous coordinates, and their derivatives along u and along v.
    h: [[Quick; 4]; 3],
    /// Which sides (u = 0, u = 1, v = 0, v = 1) are poles.
    poles: [bool; 4],
}

/// `N` over a box of a patch.
struct Over {
    n: Ivl,
    nu: Ivl,
    nv: Ivl,
}

impl Field {
    fn new(patch: &Patch, motion: &Motion, origin: V) -> Option<Self> {
        // about `origin`, near the face: smaller numbers, less rounding
        let [x, y, z, w] = &patch.h;
        let [ox, oy, oz] = origin;
        let x = x.minus(&w.times(ox))?;
        let y = y.minus(&w.times(oy))?;
        let z = z.minus(&w.times(oz))?;
        let p = [x, y, z];
        let (pu, pv) = (p.each_ref().map(Tensor::du), p.each_ref().map(Tensor::dv));
        let (wu, wv) = (w.du(), w.dv());
        let by = |t: &[Tensor; 3], s: &Tensor| t.each_ref().map(|c| c.product(s));
        let mut m = plus(
            &plus(&by(&cross(&pu, &pv)?, w), &by(&cross(&p, &pu)?, &wv))?,
            &by(&cross(&pv, &p)?, &wu),
        )?;
        let mut poles = [false; 4];
        let largest = m.iter().map(Tensor::size).fold(0.0, f64::max);
        for (side, pole) in poles.iter_mut().enumerate() {
            if m.iter().all(|c| c.side_size(side) <= POLE * largest) {
                let [a, b, c] = &m;
                m = [
                    a.without_side(side)?,
                    b.without_side(side)?,
                    c.without_side(side)?,
                ];
                *pole = true;
            }
        }
        // the velocity is affine: its value at `origin` and its change along each axis
        let v0 = motion.velocity(origin);
        let unit = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let [gx, gy, gz] = unit.map(|e| motion.velocity_change(e));
        let component = |pick: fn(V) -> f64| -> Option<Tensor> {
            let [px, py, pz] = &p;
            px.times(pick(gx))
                .plus(&py.times(pick(gy)))?
                .plus(&pz.times(pick(gz)))?
                .plus(&w.times(pick(v0)))
        };
        let v = [
            component(|[x, _, _]| x)?,
            component(|[_, y, _]| y)?,
            component(|[_, _, z]| z)?,
        ];
        let ([m0, m1, m2], [v0, v1, v2]) = (&m, &v);
        let n = m0
            .product(v0)
            .plus(&m1.product(v1))?
            .plus(&m2.product(v2))?;
        let [x, y, z] = p;
        let h = [x, y, z, w.clone()];
        let (nu, nv) = (n.du(), n.dv());
        let slopes = [&nu, &nv, &nu.du(), &nu.dv(), &nv.dv()];
        Some(Self {
            domain: patch.domain,
            slopes: slopes.map(Quick::of),
            n: Quick::of(&n),
            m: m.each_ref().map(Quick::of),
            h: [
                h.each_ref().map(Quick::of),
                h.each_ref().map(|c| Quick::of(&c.du())),
                h.each_ref().map(|c| Quick::of(&c.dv())),
            ],
            poles,
        })
    }

    /// `N` and its first derivatives over `b` (in the patch's `[0, 1]²`).
    fn over(&self, b: [[f64; 2]; 2]) -> Over {
        let Some(n) = self.n.over(b) else {
            return Over {
                n: Ivl::whole(),
                nu: Ivl::whole(),
                nv: Ivl::whole(),
            };
        };
        // the derivatives are along the box's own [0, 1]: back to the patch's. On a narrow box
        // the difference of its coefficients is their rounding, and the derivatives' own
        // polynomials are taken over it
        let [[u0, u1], [v0, v1]] = b;
        let (du, dv) = (ivl(u1) - ivl(u0), ivl(v1) - ivl(v0));
        let [nu, nv, ..] = &self.slopes;
        Over {
            n: n.range(),
            nu: if du.lo >= NARROW {
                n.slope(false) / du
            } else {
                nu.range_over(b)
            },
            nv: if dv.lo >= NARROW {
                n.slope(true) / dv
            } else {
                nv.range_over(b)
            },
        }
    }

    /// The least tolerance of `N` over `b` for the length `d` (see the module's notes).
    fn tolerance(&self, b: [[f64; 2]; 2], over: &Over, d: f64) -> f64 {
        let [h, hu, hv] = &self.h;
        let r = |t: &Quick| t.range_over(b);
        let [x, y, z, w] = h.each_ref().map(r);
        let square = |[a, b, c]: [Ivl; 3]| a.square() + b.square() + c.square();
        // n · v = N / (|M| w)
        let out = square(self.m.each_ref().map(r)).sqrt() * w * ivl(d);
        let mut best = out.lo;
        // along u, a nought within |N| / |N_u| of the parameter, |S_u| times that along the surface
        for (slope, t) in [(over.nu, hu), (over.nv, hv)] {
            if !one_signed(slope) {
                continue;
            }
            let [a, b, c, tw] = t.each_ref().map(r);
            let of = |t: Ivl, x: Ivl| (t - tw * (x / w)) / w;
            let speed = square([of(a, x), of(b, y), of(c, z)]).sqrt();
            if speed.hi > 0.0 && speed.hi.is_finite() {
                best = best.max((ivl(slope.mig()) * ivl(d) / ivl(speed.hi)).lo);
            }
        }
        if best.is_finite() {
            best.max(0.0)
        } else {
            0.0
        }
    }

    /// `p` (in the surface's parameters) in the patch's, held.
    fn local(&self, k: usize, x: Ivl) -> Ivl {
        let [a, b] = self.domain.get(k).copied().unwrap_or([0.0, 1.0]);
        (x - ivl(a)) / (ivl(b) - ivl(a))
    }

    /// Whether a box in the surface's parameters meets the patch, with [`UNIT`]'s slack.
    fn near(&self, [u, v]: [Ivl; 2]) -> bool {
        meets(self.local(0, u), UNIT) && meets(self.local(1, v), UNIT)
    }

    /// The box `b` of the patch in the surface's parameters.
    fn global(&self, b: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
        let [[u0, u1], [v0, v1]] = self.domain;
        let [u, v] = b;
        [u.map(|t| u0 + (u1 - u0) * t), v.map(|t| v0 + (v1 - v0) * t)]
    }
}

/// One Bézier piece of a trim: the face piece it bounds, itself, and a box holding it.
struct Trim {
    piece: usize,
    net: Net2,
    held: [Ivl; 2],
}

fn meets(a: Ivl, [lo, hi]: [f64; 2]) -> bool {
    a.lo <= hi && lo <= a.hi
}

struct Proof<'a> {
    pieces: &'a [Piece],
    trims: &'a [Trim],
    length: f64,
    work: usize,
}

type Step<E> = Result<(), Failed<E>>;

fn unproved<E>(why: Unproved) -> Failed<E> {
    Failed::Unproved(why)
}

impl Proof<'_> {
    fn count<E>(
        &mut self,
        locate: &mut impl FnMut(Option<[f64; 2]>) -> Result<Option<usize>, E>,
    ) -> Step<E> {
        self.work += 1;
        if self.work > BUDGET {
            return Err(unproved(Unproved::Budget));
        }
        if self.work.trailing_zeros() >= POLL {
            locate(None).map_err(Failed::Caller)?;
        }
        Ok(())
    }

    /// The pieces with a trim that may run through `b` (in the surface's parameters), shown by
    /// halving each trim until it is clear of the box or short against it.
    fn through(&self, b: [[f64; 2]; 2]) -> Vec<usize> {
        let [u, v] = b;
        let wide = (u[1] - u[0]).max(v[1] - v[0]);
        let mut out: Vec<usize> = Vec::new();
        for t in self.trims {
            if out.contains(&t.piece) {
                continue;
            }
            let near = |[p, q]: [Ivl; 2]| meets(p, u) && meets(q, v);
            if !near(t.held) {
                continue;
            }
            let mut parts = vec![[0.0, 1.0]];
            while let Some([a, b]) = parts.pop() {
                let held = t.net.over([a, b]).point;
                if !near(held) {
                    continue;
                }
                let [p, q] = held;
                let short = (p.hi - p.lo).max(q.hi - q.lo) <= 0.25 * wide;
                if short || b - a <= 1e-9 {
                    out.push(t.piece);
                    break;
                }
                let m = 0.5 * (a + b);
                parts.extend([[a, m], [m, b]]);
            }
        }
        out
    }

    /// The first piece that may reach into `b` (in the surface's parameters) and is not sorted by
    /// the sign `positive`; `None` where there is none. A piece reaches in with a trim, or holds
    /// the whole of `b`: then no trim runs through it, and `middle`, its middle, tells the piece.
    /// Both are asked, as a trim that only runs close may be taken as running through.
    fn sorted_otherwise<E>(
        &self,
        b: [[f64; 2]; 2],
        middle: [f64; 2],
        positive: bool,
        locate: &mut impl FnMut(Option<[f64; 2]>) -> Result<Option<usize>, E>,
    ) -> Result<Option<usize>, Failed<E>> {
        let wrong = |i: &usize| {
            self.pieces
                .get(*i)
                .is_none_or(|p| p.along_normal != positive)
        };
        if let Some(i) = self.through(b).into_iter().find(wrong) {
            return Ok(Some(i));
        }
        Ok(locate(Some(middle)).map_err(Failed::Caller)?.filter(wrong))
    }

    /// The box `b` of `f` holds no least value past the tolerance (1 of the module's notes; 2, for
    /// a box that is part of a side).
    fn boxed<E>(
        &mut self,
        f: &Field,
        b: [[f64; 2]; 2],
        halvings: u32,
        locate: &mut impl FnMut(Option<[f64; 2]>) -> Result<Option<usize>, E>,
    ) -> Step<E> {
        self.count(locate)?;
        let [[u0, u1], [v0, v1]] = b;
        let (flat_u, flat_v) = (u1 <= u0, v1 <= v0);
        let over = f.over(b);
        if (!flat_u && one_signed(over.nu)) || (!flat_v && one_signed(over.nv)) {
            return Ok(());
        }
        if over.n.mag() <= f.tolerance(b, &over, self.length) {
            return Ok(());
        }
        let mut wrong = None;
        if one_signed(over.n) {
            // on a pole's side, the pieces are told apart just inside the patch
            let [gu, gv] = f.global(b);
            let [du, dv] = f.domain;
            let [lp, rp, bp, tp] = f.poles;
            let inward = |[lo, hi]: [f64; 2], low: bool, [oa, ob]: [f64; 2], [ol, oh]: [f64; 2]| {
                let h = (hi - lo) * (1e-6 + 1e-3 * (ob - oa) / (oh - ol));
                if low {
                    [lo, lo + h]
                } else {
                    [hi - h, hi]
                }
            };
            let gu2 = if flat_u && ((lp && u0 <= 0.0) || (rp && u1 >= 1.0)) {
                inward(du, u0 <= 0.0, gv, dv)
            } else {
                gu
            };
            let gv2 = if flat_v && ((bp && v0 <= 0.0) || (tp && v1 >= 1.0)) {
                inward(dv, v0 <= 0.0, gu, du)
            } else {
                gv
            };
            let middle = [0.5 * (gu2[0] + gu2[1]), 0.5 * (gv2[0] + gv2[1])];
            wrong = self.sorted_otherwise([gu2, gv2], middle, over.n.lo > 0.0, locate)?;
            if wrong.is_none() {
                return Ok(());
            }
        }
        if halvings >= MOST_HALVINGS || (flat_u && flat_v) {
            return Err(unproved(Unproved::Inside(wrong.unwrap_or(0))));
        }
        let (um, vm) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
        let us = if flat_u {
            vec![[u0, u1]]
        } else {
            vec![[u0, um], [um, u1]]
        };
        let vs = if flat_v {
            vec![[v0, v1]]
        } else {
            vec![[v0, vm], [vm, v1]]
        };
        for u in &us {
            for v in &vs {
                self.boxed(f, [*u, *v], halvings + 1, locate)?;
            }
        }
        Ok(())
    }

    /// `s N` is above the tolerance's negative along the part `[a, b]` of `t`, in the patch of `f`
    /// (3 of the module's notes).
    fn along<E>(
        &mut self,
        f: &Field,
        t: &Trim,
        [a, b]: [f64; 2],
        halvings: u32,
        locate: &mut impl FnMut(Option<[f64; 2]>) -> Result<Option<usize>, E>,
    ) -> Step<E> {
        self.count(locate)?;
        let positive = self.pieces.get(t.piece).is_some_and(|p| p.along_normal);
        let signed = |x: Ivl| if positive { x } else { ivl(0.0) - x };
        let Part2 {
            point: [u, v],
            first: [u1, v1],
            second: [u2, v2],
        } = t.net.over([a, b]);
        if !f.near([u, v]) {
            return Ok(());
        }
        let (lu, lv) = (f.local(0, u), f.local(1, v));
        let held = [[lu.lo, lu.hi], [lv.lo, lv.hi]];
        let small = lu.hi - lu.lo <= 0.5 && lv.hi - lv.lo <= 0.5;
        if small {
            let over = f.over(held);
            let n = signed(over.n);
            if n.lo >= 0.0 {
                return Ok(());
            }
            let allowed = f.tolerance(held, &over, self.length);
            if n.lo >= -allowed {
                return Ok(());
            }
            let at = |s: f64| {
                let [u, v] = t.net.over([s, s]).point;
                let (u, v) = (f.local(0, u), f.local(1, v));
                signed(f.n.range_over([[u.lo, u.hi], [v.lo, v.hi]]))
            };
            let (na, nb) = (at(a), at(b));
            // (N o p)'' = N_uu u'² + 2 N_uv u' v' + N_vv v'² + N_u u'' + N_v v''
            let scale = |k: usize| {
                let [lo, hi] = f.domain.get(k).copied().unwrap_or([0.0, 1.0]);
                ivl(1.0) / (ivl(hi) - ivl(lo))
            };
            let (su, sv) = (scale(0), scale(1));
            let (u1, v1, u2, v2) = (u1 * su, v1 * sv, u2 * su, v2 * sv);
            let [_, _, nuu, nuv, nvv] = &f.slopes;
            let second = nuu.range_over(held) * u1.square()
                + ivl(2.0) * nuv.range_over(held) * u1 * v1
                + nvv.range_over(held) * v1.square()
                + over.nu * u2
                + over.nv * v2;
            if above_chord(na, nb, b - a, signed(second)) >= -allowed {
                return Ok(());
            }
        }
        if halvings >= MOST_HALVINGS {
            return Err(unproved(Unproved::Trim(t.piece)));
        }
        let m = 0.5 * (a + b);
        self.along(f, t, [a, m], halvings + 1, locate)?;
        self.along(f, t, [m, b], halvings + 1, locate)
    }
}

/// Proves that the motion (checked) crosses each of `pieces`, the pieces of one face of `surface`
/// (a spline surface, the trims in its parameters), the way the piece is sorted by, but for what
/// the tolerance taken from `length` leaves (see the module's notes). `locate` tells the piece a point of the parameters lies inside
/// (`None` outside them all, or on
/// a trim); it is also asked with no point now and then, so that it can stop the proof (a cancel).
///
/// Returns the boxes and parts looked at.
///
/// # Errors
/// [`Failed::Unproved`] with why; [`Failed::Caller`] with an error `locate` returned.
pub fn one_sided<E>(
    surface: &Surface,
    motion: &Motion,
    pieces: &[Piece],
    length: f64,
    mut locate: impl FnMut(Option<[f64; 2]>) -> Result<Option<usize>, E>,
) -> Result<usize, Failed<E>> {
    let kind = || unproved(Unproved::Kind);
    let patches = patches(surface).ok_or_else(kind)?;
    let mut trims = Vec::new();
    for (piece, p) in pieces.iter().enumerate() {
        for c in &p.trims {
            for net in Net2::of(c).ok_or_else(kind)? {
                let held = net.over([0.0, 1.0]).point;
                trims.push(Trim { piece, net, held });
            }
        }
    }
    let origin = patches
        .first()
        .and_then(|p| {
            let [x, y, z, w] = p.h.each_ref().map(|c| c.over([[0.0; 2]; 2]).range());
            let o = [x / w, y / w, z / w].map(Ivl::mid);
            o.iter().all(|x| x.is_finite()).then_some(o)
        })
        .ok_or_else(kind)?;
    let fields = patches
        .iter()
        .map(|p| Field::new(p, motion, origin))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(kind)?;
    let ends = |k: usize| {
        let of = |f: &Field| f.domain.get(k).copied().unwrap_or([0.0, 1.0]);
        fields
            .iter()
            .map(of)
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], [a, b]| {
                [lo.min(a), hi.max(b)]
            })
    };
    let (eu, ev) = (ends(0), ends(1));
    let mut proof = Proof {
        pieces,
        trims: &trims,
        length,
        work: 0,
    };
    // a trim off every patch would be looked at from none
    if let Some(t) = trims
        .iter()
        .find(|t| !fields.iter().any(|f| f.near(t.held)))
    {
        return Err(unproved(Unproved::Trim(t.piece)));
    }
    for f in &fields {
        // the trims first: one past the patch's side by rounding belongs to a piece that need not
        // reach the patch
        for t in &trims {
            if f.near(t.held) {
                proof.along(f, t, [0.0, 1.0], 0, &mut locate)?;
            }
        }
        // the patch itself only where some piece reaches: every piece lies in the box of its trims
        let [du, dv] = f.domain;
        let reaches = (0..pieces.len()).any(|i| {
            let held = trims
                .iter()
                .filter(|t| t.piece == i)
                .map(|t| t.held)
                .reduce(|[a, b], [c, d]| [a.hull(c), b.hull(d)]);
            held.is_none_or(|[u, v]| meets(u, du) && meets(v, dv))
        });
        if !reaches {
            continue;
        }
        proof.boxed(f, [[0.0, 1.0]; 2], 0, &mut locate)?;
        // the sides that are inside the surface's domain, or poles; and their ends
        let [pl, pr, pb, pt] = f.poles;
        let sides = [
            (du[0] > eu[0] || pl, [[0.0, 0.0], [0.0, 1.0]]),
            (du[1] < eu[1] || pr, [[1.0, 1.0], [0.0, 1.0]]),
            (dv[0] > ev[0] || pb, [[0.0, 1.0], [0.0, 0.0]]),
            (dv[1] < ev[1] || pt, [[0.0, 1.0], [1.0, 1.0]]),
        ];
        let mut corners = [false; 4];
        for (inner, side) in sides {
            if !inner {
                continue;
            }
            proof.boxed(f, side, 0, &mut locate)?;
            let [[u0, u1], [v0, v1]] = side;
            for (c, met) in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]
                .iter()
                .zip(corners.iter_mut())
            {
                let [u, v] = *c;
                *met |= u >= u0 && u <= u1 && v >= v0 && v <= v1;
            }
        }
        for ([u, v], met) in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]]
            .into_iter()
            .zip(corners)
        {
            if met {
                proof.boxed(f, [[u, u], [v, v]], 0, &mut locate)?;
            }
        }
    }
    Ok(proof.work)
}

#[cfg(test)]
mod tests {
    use super::super::{traced, Reach};
    use super::*;
    use crate::eval::geometry::Curve;

    /// Where the ridge below has its crest, and the bump beside it: in one cell of the trace's
    /// grid (96 across), the bump's four knot spans 0.004 wide.
    const CREST: f64 = 48.2 / 96.0;
    const BUMP: [f64; 2] = [48.65 / 96.0, 48.5 / 96.0];
    const SPAN: f64 = 0.0008;

    /// The ridge `z = -(x - CREST)²` over the unit square as a cubic spline with its knots crowded
    /// about [`BUMP`], the control point there raised by `height`: a bump four spans wide. The
    /// ridge's control heights are the blossom of its square.
    fn ridge(height: f64) -> Surface {
        let knots = BUMP.map(|c| {
            let mut k = vec![0.0; 4];
            k.extend((-3..=3).map(|i| c + f64::from(i) * SPAN));
            k.extend([1.0; 4]);
            k
        });
        let three = |k: &[f64], i: usize| [k[i + 1], k[i + 2], k[i + 3]];
        let mean = |[a, b, c]: [f64; 3]| (a + b + c) / 3.0;
        let points = (0..11)
            .map(|i| {
                let t = three(&knots[0], i);
                let [a, b, c] = t.map(|x| x - CREST);
                (0..11)
                    .map(|j| {
                        let bump = if i == 5 && j == 5 { height } else { 0.0 };
                        let z = bump - (a * b + a * c + b * c) / 3.0;
                        [mean(t), mean(three(&knots[1], j)), z]
                    })
                    .collect()
            })
            .collect();
        Surface::Spline {
            u_knots: knots[0].clone(),
            v_knots: knots[1].clone(),
            points,
        }
    }

    /// The rectangle `u` by `v`'s boundary as four straight trims.
    fn rectangle([u0, u1]: [f64; 2], [v0, v1]: [f64; 2]) -> Vec<Curve2> {
        let c = [[u0, v0], [u1, v0], [u1, v1], [u0, v1], [u0, v0]];
        c.windows(2)
            .map(|w| Curve2::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: w.to_vec(),
            })
            .collect()
    }

    /// The unit square's face cut at `u = cut`, slid along x: right of the crest the slide leaves
    /// the surface's side the normal points to, left of it it does not.
    fn cut_at(surface: &Surface, cut: f64) -> Result<usize, Unproved> {
        let slide = Motion::Slide {
            by: [1.0, 0.0, 0.0],
        };
        let pieces = [(false, [0.0, cut]), (true, [cut, 1.0])].map(|(along_normal, u)| Piece {
            along_normal,
            trims: rectangle(u, [0.0, 1.0]),
        });
        let locate = |at: Option<[f64; 2]>| -> Result<Option<usize>, ()> {
            let Some([u, v]) = at else { return Ok(None) };
            let within = u > 0.0 && u < 1.0 && v > 0.0 && v < 1.0;
            Ok((within && u != cut).then_some(usize::from(u > cut)))
        };
        one_sided(surface, &slide, &pieces, 2e-6, locate).map_err(|e| match e {
            Failed::Unproved(u) => u,
            Failed::Caller(()) => unreachable!(),
        })
    }

    /// A ridge cut at its crest is proved; cut a hair off it, within the length allowed, too; and
    /// cut 1e-5 off it, refused for the trim.
    #[test]
    fn a_ridge_cut_at_its_crest_is_proved_and_beside_it_is_not() {
        let plain = ridge(0.0);
        let work = cut_at(&plain, CREST).unwrap();
        assert!(work < 20_000, "{work}");
        assert!(cut_at(&plain, CREST + 1e-6).is_ok());
        assert!(matches!(
            cut_at(&plain, CREST + 1e-5),
            Err(Unproved::Trim(_))
        ));
        // sorted the wrong way round it is no proof either
        assert!(cut_at(&plain, 0.25).is_err());
    }

    /// A piece with a trim off the surface is not proved, whether the others lie on it or not.
    #[test]
    fn a_trim_off_the_surface_is_refused() {
        let slide = Motion::Slide {
            by: [1.0, 0.0, 0.0],
        };
        let prove = |u: [f64; 2]| {
            let pieces = [Piece {
                along_normal: true,
                trims: rectangle(u, [0.0, 1.0]),
            }];
            one_sided(&ridge(0.0), &slide, &pieces, 2e-6, |_| Ok::<_, ()>(None))
        };
        assert!(prove([0.6, 1.0]).is_ok());
        // a side of the surface missed by rounding is still that side
        assert!(prove([0.6, 1.0 + 1e-12]).is_ok());
        // a piece wholly past the side, by rounding: its trims are looked at all the same
        let sliver = prove([1.0 + 1e-12, 1.0 + 5e-10]);
        assert!(!matches!(sliver, Ok(0)), "{sliver:?}");
        for u in [[0.6, 3.0], [2.0, 3.0]] {
            let r = prove(u);
            assert!(
                matches!(r, Err(Failed::Unproved(Unproved::Trim(0)))),
                "{u:?} {r:?}"
            );
        }
    }

    /// The bump beside the crest has a closed characteristic of its own, inside the very grid cell
    /// the crest runs through. The trace finds the crest alone and says nothing: a cell it traces a
    /// curve through is not looked at for a second one. The proof refuses the pieces, at every height at
    /// which the bump's flank outruns the ridge's slope there (0.0094 at its middle).
    #[test]
    fn a_second_characteristic_in_a_traced_cell_is_refused() {
        let slide = Motion::Slide {
            by: [1.0, 0.0, 0.0],
        };
        let points = [[0.0; 3], [1.0, 1.0, 0.0]];
        let reach = Reach {
            points: &points,
            bulge: 1.0,
        };
        for height in [3e-5, 1e-4, 1e-3] {
            let bumped = ridge(height);
            let found = traced::traced(&bumped, &slide, reach, 1e-6, None).unwrap();
            for c in &found.curves {
                let Curve::Spline { points, .. } = c else {
                    unreachable!()
                };
                assert!(points.iter().all(|p| (p[0] - CREST).abs() < 1e-4), "{c:?}");
            }
            let proof = cut_at(&bumped, CREST);
            assert!(
                matches!(proof, Err(Unproved::Inside(_))),
                "{height}: {proof:?}"
            );
        }
    }
}
