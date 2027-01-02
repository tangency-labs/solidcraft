//! The fold onto a B-spline wall that unrolls: one with a straight line through every point, along
//! one of its two parameters (an extruded spline, a loft that unrolls, a cone's or a cylinder's spline
//! form). It is read on its first and last row of controls there; rows between them, from a higher degree or
//! more knots, must lie on their straight lines.
//!
//! The parameter along the straight lines is taken as v; a surface with them along u is read with
//! its parameters exchanged. In the flat, `x'` runs square to the ruling through the anchor and
//! `y'` along it, as on a cylinder.
//!
//! **What the fold is.** The wall is unrolled once ([`rail`]): the flat `ψ(u, s)` of every place is known
//! with its error, and the fold of a flat point is the wall's place there. It keeps lengths but for a
//! share of `½ (s δ / J)²`, which each step proves next to nothing: where that isn't 0 no image is exact, and the
//! bounds are to the fold by the wall's rail. No place depends on another, so no error
//! adds up along a curve, and the curves of a chain meet where they are drawn to. A drawing longer than the
//! wall is high runs on along the rulings, on the same straight lines.
//!
//! **Where a step stays** (its [`Tube`]). In the flat the rate is `d = d_e E + d_a E⊥`, so `u' = d_a / J`,
//! `s' = d_e − α u'`, `φ' = ω u'`; boxes that hold the ones these give hold the step (Picard-Lindelöf),
//! `J > 0` proved over them. A flat may cover itself, so which of its places a curve is on is followed
//! from the anchor, along a straight line to the curve's start: with boxes only. The end of a step is solved
//! for and enclosed ([`Cell::find`], [`Cell::place`]); it is the step's own where it lies in the box, over
//! which `ψ` is one-to-one: with the ruling turned by at most `θ` from the box's middle direction,
//! `(J cos θ − |α| sin θ) cos θ > sin θ (|α| cos θ + J sin θ)`, and an interval matrix over a convex box with no
//! singular member is one-to-one (the mean value theorem by components).
//!
//! **The bounds.** The fold's derivatives are taken in the frame `(e, a, n)` with the frame's own
//! equations, `δ` and all, so they are the stored wall's: with the flat's part `V` and `m` along `n`,
//! `(V, m)' = (V' − m (δ, τ) u', m' + V·(δ, τ) u')`, from `V = d`, `m = s δ u'`. Every size is a bound of the
//! function's over the step, and its derivatives come by Leibniz' rule from those of `α, β, ω, τ, δ` by u.
//!
//! **Knot lines.** The rail, the rulings and the flat run on over them, the curvature doesn't.
//! - A curve that goes through is cut where it does (found in doubles). The step then runs on the one
//!   piece but for a stretch at an end no longer than `t`, its end's uncertainty over its speed across; there
//!   `f` leaves the one piece's own curve by at most `B t²/2` and its rate by `B t`, `B` the sum of the two
//!   `|f″|`. The cubic changes by at most `4/27 h` of a rate, so this adds `B t² + 4/27 h B t + 2 h β |c'|`, β
//!   the angle between the two pieces. The chord of the one piece's own curve is left by `B t²` more.
//! - One that runs along the line, or touches it: the box takes both pieces. `f` and the cubic each lie
//!   within `h²/8 max|f″|` of the chord (the cubic by its end rates, whose weights add to at most
//!   `h/4`), so the piece is within `h²/4 max|f″| + 2 h β |c'|`. The same bound is taken inside one
//!   piece where it is the smaller.
//!
//! The end of a round wall is a knot line like the others, where it closes without a crease.
//!
//! **Nearly flat.** A wall read from a file has rounded coordinates, and is then curved both ways by a hair. It is
//! held against what that does, not against none, and each is added to the bound: `½ (s δ / J)²` of the
//! whole way from the anchor, refused above [`PART`] of the target ([`DevelopFailure::Stretches`] with the
//! share); the creases' `2 h β |c'|`, refused above [`CREASE`] ([`DevelopFailure::Crease`]); how far its rows
//! lie from their straight lines; and how far apart a seam is where a step meets it, `|Δc| + |s| |Δe|`.
//!
//! **Ends.** Across the rulings the wall ends with its first and last knot, up to [`PAST_END`] of the
//! fold's own target past them ([`DevelopFailure::OffSurface`]): what follows there is nobody's. Along the rulings it
//! goes on, regular where each step's box proves it; where the rulings meet it isn't
//! ([`DevelopFailure::AtApex`]). A ruling that has turned by half a turn in the flat from the anchor's
//! is a cone's behind the tip ([`DevelopFailure::BehindApexCut`]).
//!
//! Upstream: none (not in SMLib).
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §3-5 (ruled
//! surfaces), §4-2 (isometries); H. Pottmann and J. Wallner, *Computational Line Geometry* (2001), §6.1;
//! R. E. Moore, *Interval Analysis* (1966).
//!
//! | Rust       | Upstream |
//! |------------|----------|
//! | [`Wall`]   | (none)   |
//! | [`Node`]   | (none)   |
//! | [`Lift`]   | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion. Newton's steps to the nearest place and the
//! boxes tried for a step are at most `SEEKS` and `BOXES`; the crossing of a knot line is bisected at
//! most `HALVINGS` times.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing comparisons, kept as written

use super::{iv, mid_rad, Flat as Read, Folded, Halve, FRAME, OP};
use crate::blend::fillet_section::certificate::nurbs_partials_over_piece_about;
use crate::blend::fillet_section::interval::{sin_cos_certified, Ivl};
use crate::blend::fillet_section::series::{v_add, v_scale, V3};
use crate::blend::fillet_section::station::{Nurbs, Partials};
use crate::develop::edge::{cross, dot, vdiv};
use crate::develop::flat;
use crate::develop::hermite::{self, Smooth, ROUNDING};
use crate::develop::DevelopFailure;
use crate::eval::vec::VecExt;
use crate::eval::Surface;
use crate::kernel::Kernel;
use crate::math::{det, Vec2, Vec3, PI, TWO_PI};
use crate::{Result, SolidError};

#[path = "fold_rail.rs"]
mod rail;

use rail::{Cell, Found, Kink, Place, Pose, Ranges};

/// Most Newton steps to the place nearest a point.
const SEEKS: usize = 12;
/// Most boxes tried for a step.
const BOXES: usize = 8;
/// Most halvings of a step to the place where it meets a knot line: one per bit of its parameter.
const HALVINGS: usize = 64;
/// How near a knot line a step's end is put on it, as a share of the target. What it is off is counted.
const SNAP: f64 = 1e-3;
/// Places tried on each knot span for the point nearest the anchor.
const PLACES: u32 = 24;
/// How near two distances are to be one, and how near a place is brought, as shares of the lengths.
const AS_NEAR: f64 = 1e-9;
/// How far beside an end of the wall a point may lie and still be on it, as a share of its size:
/// the gap an imported corner has.
const BESIDE: f64 = 1e-5;
/// Nearer to the wall's centre of bend than this share of its radius, a Newton step isn't one.
const FLAT_OUT: f64 = 1e-3;
/// How much of the target the wall's stretch may use up.
const PART: f64 = 0.25;
/// How near to its straight lines a wall of more than two rows must run, and its seam to closing, as shares of
/// its size. What it is off is counted.
const STRAIGHT: f64 = 5e-8;
/// The target a wall is held against where none is given, as a share of its size.
const AS_FLAT: f64 = 3e-7;
/// The sharpest crease of a wall, as an angle: a file's rounded coordinates give as much. Each step counts
/// what it crosses.
const CREASE: f64 = 1e-5;
/// How far past an end of the wall a curve may end, as a share of the target its own fold has (in a chain
/// that is a third of the chain's). It is counted.
const PAST_END: f64 = 0.2;
/// The rounding of a sum of a few products in doubles, as a share of its size.
const FRAME_ROOM: f64 = 1e-12;
/// A surface that stretches less than this share, and still has no straight lines to read, isn't
/// refused for stretching.
const NO_STRETCH: f64 = 1e-9;
/// About how many places along each parameter a surface's curvature is read at.
const PLACED: usize = 24;

fn fail(failure: DevelopFailure) -> SolidError {
    SolidError::develop(OP, failure)
}

/// A real knot span of the wall along u: its number and its ends.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    ku: usize,
    u: [f64; 2],
}

/// Shorter than this, the mean of a wall's unit rulings is no direction.
const NO_MEAN: f64 = 1e-6;

/// A B-spline wall on two rows of controls, its straight lines along v.
#[derive(Clone, Debug, PartialEq)]
struct Read3 {
    net: Nurbs,
    spans: Vec<Span>,
    /// Whether the last span ends where the first begins.
    meets: bool,
    /// At most how far the surface given lies from these two rows' wall.
    beside: f64,
    /// At most how far two of its points are from each other.
    long: f64,
    /// What its places are taken about: near the wall, so they are narrow far from the origin.
    about: Vec3,
}

/// A wall unrolled, and where the flat's own origin lies on it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Wall {
    about: Vec3,
    cells: Vec<Cell>,
    ranges: Vec<Ranges>,
    /// How the wall's pieces turn from each other at the end of each cell.
    kinks: Vec<Kink>,
    /// The pose of the flat one turn on, on a round wall.
    round: Option<Pose>,
    /// The parameters of its first and last ruling.
    ends: [f64; 2],
    /// At most what the flat's places on it are known to.
    known: f64,
    /// [`Read3::beside`].
    beside: f64,
    anchor: Node,
}

/// A place on the wall that a flat curve has been followed to.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Node {
    /// Its cell, how often the seam has been crossed, and the pose of the flat there.
    cell: usize,
    turns: f64,
    base: Pose,
    /// How far it is along u from the cell's middle, whether on one of its ends, and how far along the ruling.
    x: f64,
    end: Option<bool>,
    s: f64,
    /// How far the fold may lie from this place, along the wall.
    off: f64,
    /// At most the wall's normal curvature about here.
    bend: f64,
}

/// A place on the wall near a point.
#[derive(Clone, Copy)]
struct Near {
    far: f64,
    /// Where it is from [`Read3::about`], and by span and parameters.
    at: Vec3,
    span: usize,
    uv: [f64; 2],
    /// How far the point lies beside the end of the wall this place is on.
    beside: f64,
}

/// A step kept on the wall.
pub(super) struct Lift {
    /// How far the cubic piece may lie from the fold but for its ends' own errors.
    pub remainder: f64,
    /// The same of the chord.
    pub chord: f64,
    /// At most the normal curvature over the step.
    pub bend: f64,
    /// At most the share of a length the wall stretches by on the way so far.
    pub stretch: f64,
    pub start: Folded,
    pub end: Folded,
    pub node: Node,
}

/// Where a step of the curve stays, proved: by u from the start on its own piece, along the ruling, and by
/// the ruling's turn; the rate along and across it; and the wall over it, piece by piece.
struct Tube {
    u: Ivl,
    s: Ivl,
    phi: Ivl,
    along: Ivl,
    across: Ivl,
    own: Ranges,
    beside: Option<Ranges>,
    /// At most the share of a length the wall stretches by there.
    stretch: f64,
}

/// The wall over a box: its tangents and their duals, the second fundamental form, the unit normal.
#[derive(Clone, Copy)]
struct Local {
    p: V3<Ivl>,
    sv: V3<Ivl>,
    dual: [V3<Ivl>; 2],
    n: V3<Ivl>,
    form: [Ivl; 3],
}

impl Local {
    fn of(pd: &Partials<Ivl>) -> Option<Local> {
        let (su, sv) = (pd.at(1, 0), pd.at(0, 1));
        let w = cross(su, sv);
        let area = dot(w, w).sqrt();
        if !(area.lo > 0.0 && area.hi.is_finite()) {
            return None;
        }
        let n = vdiv(w, area);
        let form = [pd.at(2, 0), pd.at(1, 1), pd.at(0, 2)].map(|s| dot(s, n));
        let local = Local {
            p: pd.at(0, 0),
            sv,
            dual: [vdiv(cross(sv, n), area), vdiv(cross(n, su), area)],
            n,
            form,
        };
        let whole = form.into_iter().all(Ivl::is_finite)
            && local.dual.into_iter().all(finite)
            && finite(local.p);
        whole.then_some(local)
    }

    /// `II(w, w)` of the rates `w`.
    fn form(&self, [a, b]: [Ivl; 2]) -> Ivl {
        let [l, m, n] = self.form;
        l * a.square() + iv(2.0) * m * a * b + n * b.square()
    }

    /// The direction of the ruling.
    fn ruling(&self) -> V3<Ivl> {
        vdiv(self.sv, dot(self.sv, self.sv).sqrt())
    }
}

fn finite(v: V3<Ivl>) -> bool {
    [v.x, v.y, v.z].into_iter().all(Ivl::is_finite)
}

fn mid(v: V3<Ivl>) -> Vec3 {
    Vec3::new(v.x.mid(), v.y.mid(), v.z.mid())
}

/// `[-r, r]`.
fn within(r: f64) -> Ivl {
    Ivl::new(-r, r)
}

fn holds(outer: Ivl, inner: Ivl) -> bool {
    outer.lo <= inner.lo && inner.hi <= outer.hi
}

/// A box a little wider, to hold the next one.
fn wider(x: Ivl) -> Ivl {
    x + within(0.1 * (x.hi - x.lo) + ROUNDING * x.mag())
}

/// The control `[x w, y w, z w, w]` in row `i` along u and `j` along v.
fn control(net: &Nurbs, i: usize, j: usize) -> Option<[f64; 4]> {
    let from = i.checked_mul(net.nv)?.checked_add(j)?.checked_mul(4)?;
    net.pw.get(from..)?.first_chunk::<4>().copied()
}

/// The net with its parameters exchanged.
fn exchanged(net: &Nurbs) -> Option<Nurbs> {
    let mut pw = Vec::new();
    for j in 0..net.nv {
        for i in 0..net.nu {
            pw.extend(control(net, i, j)?);
        }
    }
    Some(Nurbs {
        p: net.q,
        q: net.p,
        nu: net.nv,
        nv: net.nu,
        u: net.v.clone(),
        v: net.u.clone(),
        pw,
    })
}

/// Whether `knots` of degree `p` begin and end with `p + 1` equal ones, so that the net ends on its
/// first and last control.
fn clamped(knots: &[f64], p: usize) -> bool {
    let same = |w: &[f64]| w.windows(2).all(|w| matches!(w, [a, b] if a == b));
    let last = knots.len().checked_sub(p + 1);
    let (first, last) = (knots.get(..=p), last.and_then(|i| knots.get(i..)));
    first.zip(last).is_some_and(|(a, b)| same(a) && same(b))
}

/// The net on its first and its last row along v alone, and at most how far `net` lies from it. Rows
/// that are raised from two (to a higher degree, or cut at more knots) each lie between them by the mean of
/// their knots, and a surface is no further from another with its knots than their controls are.
/// `far` is at most how far the wall is from `about`, `long` how long it is.
fn two_rows(net: &Nurbs, about: Vec3, [far, long]: [f64; 2]) -> Option<(Nurbs, f64)> {
    let last = net.nv.checked_sub(1).filter(|last| *last > 0)?;
    if !clamped(&net.v, net.q) {
        return None;
    }
    let (from, to) = (*net.v.first()?, *net.v.last()?);
    let mut pw = Vec::new();
    let mut off: f64 = 0.0;
    for i in 0..net.nu {
        let (a, b) = (control(net, i, 0)?, control(net, i, last)?);
        pw.extend(a.into_iter().chain(b));
        for j in 1..last {
            let knots = net.v.get(j + 1..=j + net.q)?;
            let mean = knots.iter().sum::<f64>() / net.q as f64;
            let share = (mean - from) / (to - from);
            let [x, y, z, w] = control(net, i, j)?;
            let mut apart = [0.0; 4];
            for (d, (h, (p, q))) in apart
                .iter_mut()
                .zip([x, y, z, w].iter().zip(a.iter().zip(&b)))
            {
                *d = h - (p + (q - p) * share);
            }
            let [dx, dy, dz, dw] = apart;
            let beside = (Vec3::new(dx, dy, dz) - about * dw).length() + far * dw.abs();
            // Over the least weight of the two rows here.
            let least = a[3].min(b[3]);
            off = off.max(beside / least);
        }
    }
    let rows = Nurbs {
        q: 1,
        nv: 2,
        v: vec![0.0, 0.0, 1.0, 1.0],
        pw,
        ..net.clone()
    };
    (off <= STRAIGHT * long).then_some((rows, off * (1.0 + FRAME_ROOM)))
}

/// The surface's own stretch where no straight lines are read off it: how far a disc as strongly curved
/// in all, `Ω = ∫ |K| dA`, falls short of closing when it is laid flat with its radii kept, `Ω / 6π` of its
/// length round (Bertrand, Diguet and Puiseux). In doubles, by the middles of about
/// [`PLACED`]² cells.
fn curved(net: &Nurbs, about: Vec3) -> f64 {
    let cells = |knots: &[f64], p: usize, n: usize| {
        let spans = flat::spans(knots, p, n);
        // (rounded up)
        let each = (PLACED - 1)
            .checked_div(spans.len())
            .map_or(1, |whole| whole + 1);
        let cut = move |(k, [lo, hi]): (usize, [f64; 2])| {
            let step = (hi - lo) / each as f64;
            (0..each).map(move |i| (k, lo + step * (i as f64 + 0.5), step))
        };
        spans.into_iter().flat_map(cut).collect::<Vec<_>>()
    };
    let (us, vs) = (cells(&net.u, net.p, net.nu), cells(&net.v, net.q, net.nv));
    let mut sum = 0.0;
    for &(ku, u, du) in &us {
        for &(kv, v, dv) in &vs {
            let about = about.to_array();
            let pd = nurbs_partials_over_piece_about(net, ku, kv, u, u, v, v, 2, about);
            let Some(here) = pd.ok().as_ref().and_then(Local::of) else {
                continue;
            };
            let [l, m, n] = here.form.map(Ivl::mid);
            let [a, b] = here.dual.map(mid);
            // The duals' parallelogram is the tangents' turned inside out.
            let area = a.cross(b).length();
            sum += (l * n - m * m).abs() * area * du * dv;
        }
    }
    sum / (6.0 * PI)
}

/// The point of the wall found for the anchor, or for the side the flat is read from.
#[derive(Clone, Copy)]
pub(super) struct Foot {
    pub at: Vec3,
    pub normal: Vec3,
    pub ruling: Vec3,
}

/// A B-spline wall unrolled from its first ruling on, for any number of flats to be laid on it
/// ([`FlatAnchor::on_wall`](super::FlatAnchor::on_wall)).
#[derive(Clone, Debug, PartialEq)]
pub struct UnrolledWall {
    read: Read3,
    cells: Vec<Cell>,
    kinks: Vec<Kink>,
    /// The pose one turn on, where the last ruling runs on into the first.
    round: Option<Pose>,
}

impl UnrolledWall {
    /// The wall of `surface` unrolled, what it may be off being flat held against [`AS_FLAT`] of its size.
    /// It is proved here, once for all that is asked of it.
    ///
    /// # Errors
    /// `NotSpline`; `Stretches`, `Crease` and `NoRulings` where it doesn't unroll; `AtApex` where no part of
    /// it is proved regular; `Cancelled`.
    pub fn new(k: &Kernel, surface: &Surface) -> Result<UnrolledWall> {
        let read = Read3::new(k, surface)?;
        let target = AS_FLAT * read.long;
        read.unrolled(k, target)
    }

    /// The mean direction of the wall's straight lines over its way round, unit, in the sense that all of them
    /// have as [`UnrolledWall::ruling_at`] gives them: that runs on from each to the next. It is the wall's
    /// alone, whatever place on it is asked for, so what agrees with it at one line does at every other. Where
    /// the lines turn so far that they have no mean, it is the first one's.
    #[must_use]
    pub fn lean(&self) -> Vec3 {
        let sum = self.cells.iter().fold(Vec3::ZERO, |sum, c| sum + c.leans());
        let all: f64 = self.cells.iter().map(Cell::across).sum();
        let first = self.cells.first().map(|c| c.along_at(c.end(false)));
        let lean = if sum.length() > NO_MEAN * all {
            sum
        } else {
            first.unwrap_or(sum)
        };
        lean * (1.0 / lean.length())
    }

    /// The wall's point nearest `near`, and the unit direction of the straight line through it. The wall
    /// goes on along its straight lines past its ends.
    ///
    /// # Errors
    /// `NotFinite`; `AtApex` where the rulings meet there; `NoUnitDirection` where two places are as near;
    /// `OffSurface` for a point beside an end of the wall; `Cancelled`.
    pub fn ruling_at(&self, k: &Kernel, near: Vec3) -> Result<(Vec3, Vec3)> {
        if !near.is_finite() {
            return Err(fail(DevelopFailure::NotFinite));
        }
        let foot = self.foot(k, near)?;
        let length = foot.ruling.length();
        Ok((foot.at, foot.ruling * (1.0 / length)))
    }

    /// [`UnrolledWall::ruling_at`] with the wall's own normal.
    pub(super) fn foot(&self, k: &Kernel, near: Vec3) -> Result<Foot> {
        self.read.foot(k, near)
    }
}

impl Read3 {
    fn new(k: &Kernel, surface: &Surface) -> Result<Read3> {
        k.check_cancelled(OP)?;
        let not_spline = || fail(DevelopFailure::NotSpline);
        let net = flat::net(surface)?;
        let mut long: f64 = 0.0;
        let mut first: Option<Vec3> = None;
        for c in net.pw.chunks_exact(4) {
            let &[x, y, z, w] = c else { continue };
            let p = Vec3::new(x, y, z) * (1.0 / w);
            long = long.max((p - *first.get_or_insert(p)).length());
        }
        let near = first.ok_or_else(not_spline)?;
        let (far, long) = (long, 2.0 * long);
        let rows = two_rows(&net, near, [far, long]);
        let rows = rows.or_else(|| two_rows(&exchanged(&net)?, near, [far, long]));
        let Some((net, beside)) = rows else {
            let share = curved(&net, near);
            return Err(fail(if share > NO_STRETCH {
                DevelopFailure::Stretches { share }
            } else {
                DevelopFailure::NoRulings
            }));
        };
        let spans = flat::spans(&net.u, net.p, net.nu);
        let spans: Vec<Span> = spans.into_iter().map(|(ku, u)| Span { ku, u }).collect();
        let last = net.nu.checked_sub(1).filter(|_| !spans.is_empty());
        let last = last.ok_or_else(not_spline)?;
        let apart = |j: usize| {
            let point =
                |i: usize| control(&net, i, j).map(|[x, y, z, w]| Vec3::new(x, y, z) * (1.0 / w));
            let apart = point(0).zip(point(last));
            apart.map_or(f64::INFINITY, |(a, b)| (a - b).length())
        };
        let gap = apart(0).max(apart(1));
        let meets = clamped(&net.u, net.p) && gap <= STRAIGHT * long;
        Ok(Read3 {
            net,
            spans,
            meets,
            beside,
            long,
            about: near,
        })
    }

    /// The wall unrolled, flat so far that its stretch uses up no more than a [`PART`] of `target`, and
    /// without a crease.
    ///
    /// # Errors
    /// `Stretches`, `Crease`; `AtApex` where no rail is proved regular; `Cancelled`.
    fn unrolled(self, k: &Kernel, target: f64) -> Result<UnrolledWall> {
        let made = rail::unroll(k, &self.net, &self.spans, self.long, self.about)?;
        let Some((cells, turn)) = made else {
            let share = curved(&self.net, self.about);
            return Err(fail(if share * self.long > target {
                DevelopFailure::Stretches { share }
            } else {
                DevelopFailure::AtApex
            }));
        };
        let share = cells.iter().map(Cell::stretch).fold(0.0, f64::max);
        if !(share * self.long <= PART * target) {
            return Err(fail(DevelopFailure::Stretches { share }));
        }
        let after = cells.iter().skip(1).chain(cells.first());
        let kinks: Vec<Kink> = cells
            .iter()
            .zip(after)
            .map(|(a, b)| Kink::between(a, b))
            .collect();
        // At the rail and both rows; where the rulings meet there is no tangent plane.
        let smooth = |(kink, cell): (&Kink, &Cell)| {
            let rows = cell.rows(cell.end(true)).chain([0.0]);
            let at = rows.map(|s| kink.at(iv(s)).unwrap_or(f64::INFINITY));
            at.fold(0.0, f64::max) <= CREASE
        };
        let inner = cells.len().saturating_sub(1);
        let creased = kinks
            .iter()
            .zip(&cells)
            .take(inner)
            .find(|one| !smooth(*one));
        if let Some((_, cell)) = creased {
            let knot = cell.mid + cell.end(true);
            return Err(fail(DevelopFailure::Crease { direction: 0, knot }));
        }
        let round = self.meets && kinks.iter().zip(&cells).skip(inner).all(smooth);
        Ok(UnrolledWall {
            read: self,
            cells,
            kinks,
            round: round.then_some(turn),
        })
    }

    fn foot(&self, k: &Kernel, near: Vec3) -> Result<Foot> {
        let (span, uv, _) = self.nearest(k, near)?;
        let here = self.at(span, uv);
        here.as_ref()
            .map(|here| self.foot_of(here))
            .ok_or_else(|| fail(DevelopFailure::AtApex))
    }

    fn foot_of(&self, here: &Local) -> Foot {
        Foot {
            at: self.about + mid(here.p),
            normal: mid(here.n),
            ruling: mid(here.ruling()),
        }
    }

    /// The wall at a place of its span `span`.
    fn at(&self, span: usize, [u, v]: [f64; 2]) -> Option<Local> {
        Local::of(&self.partials(*self.spans.get(span)?, [u, v], 2)?)
    }

    fn partials(&self, span: Span, [u, v]: [f64; 2], order: usize) -> Option<Partials<Ivl>> {
        let net = &self.net;
        let about = self.about.to_array();
        let read =
            || nurbs_partials_over_piece_about(net, span.ku, net.q, u, u, v, v, order, about);
        (u.is_finite() && v.is_finite()).then(read)?.ok()
    }

    /// The place on the wall nearest `p` and how far the wall reaches, the wall as long along its rulings as need be: the nearest of
    /// [`PLACES`] rulings of each span, brought nearer by Newton's steps ([`Read3::refined`]) from each
    /// that is nearer than its neighbours.
    ///
    /// # Errors
    /// Of the nearest start, where its steps find no place; `NoUnitDirection` where two places are as
    /// near; `OffSurface` where the nearest is an end of the wall and `p` lies beside it; `Cancelled`.
    fn nearest(&self, k: &Kernel, p: Vec3) -> Result<(usize, [f64; 2], f64)> {
        let unread = || fail(DevelopFailure::NotSpline);
        let net = &self.net;
        let ends = net.v.first().zip(net.v.last());
        let ends = ends.map(|(a, b)| [*a, *b]).ok_or_else(unread)?;
        // How far each is from `p`, its span, its u and the share of the ruling's length.
        let mut tried: Vec<(f64, usize, [f64; 2])> = Vec::new();
        let mut wide: f64 = 0.0;
        let mut first: Option<Vec3> = None;
        for (i, span) in self.spans.iter().enumerate() {
            k.check_cancelled(OP)?;
            for j in 0..=PLACES {
                let s = f64::from(j) / f64::from(PLACES);
                let u = span.u[0] + (span.u[1] - span.u[0]) * s;
                let on = |v: f64| {
                    let pd = self.partials(*span, [u, v], 0);
                    let pd = pd.ok_or_else(unread)?;
                    Ok::<_, SolidError>(self.about + mid(pd.at(0, 0)))
                };
                let [a, b] = [on(ends[0])?, on(ends[1])?];
                let ab = b - a;
                let across = a - *first.get_or_insert(a);
                wide = wide.max(ab.length()).max(across.length());
                let share = ((p - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0);
                let share = if share.is_finite() { share } else { 0.0 };
                tried.push(((a + ab * share - p).length(), i, [u, share]));
            }
        }
        let around = |i: usize| {
            let before = i.checked_sub(1).and_then(|i| tried.get(i));
            [before, tried.get(i + 1)]
        };
        let starts = tried.iter().enumerate().filter(|(i, one)| {
            let mut sides = around(*i).into_iter().flatten();
            sides.all(|other| one.0 <= other.0)
        });
        let mut found: Vec<Near> = Vec::new();
        let mut lost: Option<(f64, DevelopFailure)> = None;
        for (_, &(far, span, [u, share])) in starts {
            k.check_cancelled(OP)?;
            let uv = [u, self.down(span, u, ends, share).ok_or_else(unread)?];
            match self.refined(p, span, uv, wide) {
                Ok(near) => found.push(near),
                Err(why) if lost.is_none_or(|(least, _)| far < least) => lost = Some((far, why)),
                Err(_) => {}
            }
        }
        let best = found.iter().min_by(|a, b| a.far.total_cmp(&b.far));
        let best = match (best, lost) {
            (Some(best), Some((far, why))) if far < best.far => return Err(fail(why)),
            (Some(best), _) => *best,
            (None, lost) => {
                let why = lost.map_or(DevelopFailure::NoUnitDirection, |(_, why)| why);
                return Err(fail(why));
            }
        };
        let level = (1.0 + AS_NEAR) * best.far + AS_NEAR * wide;
        let twice = |one: &Near| one.far <= level && (one.at - best.at).length() > BESIDE * wide;
        if found.iter().any(twice) {
            return Err(fail(DevelopFailure::NoUnitDirection));
        }
        if best.beside > BESIDE * wide {
            return Err(fail(DevelopFailure::OffSurface { t: [0.0; 2] }));
        }
        Ok((best.span, best.uv, wide))
    }

    /// The parameter v a `share` of the ruling's length on from `ends[0]` to `ends[1]`. By the weights of the
    /// two, `v = share w₀ / (share w₀ + (1 − share) w₁)` of the way; the point half way in v lies
    /// `w₁ / (w₀ + w₁)` of the length on, which gives them.
    fn down(&self, span: usize, u: f64, [lo, hi]: [f64; 2], share: f64) -> Option<f64> {
        let span = *self.spans.get(span)?;
        let on = |v: f64| Some(mid(self.partials(span, [u, v], 0)?.at(0, 0)));
        let (a, m, b) = (on(lo)?, on(0.5 * (lo + hi))?, on(hi)?);
        let ab = b - a;
        let w1 = (m - a).dot(ab) / ab.dot(ab);
        let (first, second) = (share * (1.0 - w1), (1.0 - share) * w1);
        let way = first / (first + second);
        // Two rows that meet here have no length to share: any parameter is the place.
        let way = if way.is_finite() { way } else { share };
        Some(lo + (hi - lo) * way)
    }

    /// Newton's steps from a place to the one nearest `p` about it, on the rulings of the wall. What is left
    /// of the way to `p` along the tangent plane is brought to nothing: along the ruling at once, as that
    /// is straight, and across it with the wall's bend `k` there, by `1/(1 − d k)` with `d` how far `p`
    /// is off the plane.
    fn refined(
        &self,
        p: Vec3,
        mut span: usize,
        mut uv: [f64; 2],
        wide: f64,
    ) -> std::result::Result<Near, DevelopFailure> {
        let lost = DevelopFailure::NoUnitDirection;
        let ends = self.spans.first().zip(self.spans.last());
        let (first, last) = ends.map(|(a, b)| (a.u[0], b.u[1])).ok_or(lost)?;
        let start = self.at(span, uv).ok_or(DevelopFailure::AtApex)?;
        let faced = mid(start.n);
        let mut best: Option<(f64, Near)> = None;
        for _ in 0..SEEKS {
            // Where the rulings meet there is no wall, and past that it looks the other way.
            let here = self
                .at(span, uv)
                .filter(|here| mid(here.n).dot(faced) > 0.0);
            let here = here.ok_or(DevelopFailure::AtApex)?;
            let on = mid(here.p);
            let (normal, ruling) = (mid(here.n), mid(here.ruling()));
            let across = ruling.cross(normal);
            let to = p - self.about - on;
            let [off, along, aside] = [normal, ruling, across].map(|d| to.dot(d));
            let rates = |w: Vec3| here.dual.map(|s| w.dot(mid(s)));
            let grows = rates(across)[0] * aside;
            // Beside an end of the wall, what is left across it stays.
            let held = (uv[0] <= first && grows < 0.0) || (uv[0] >= last && grows > 0.0);
            let left = along.abs() + if held { 0.0 } else { aside.abs() };
            let near = Near {
                far: to.length(),
                at: on,
                span,
                uv,
                beside: if held { aside.abs() } else { 0.0 },
            };
            if best.is_some_and(|(least, _)| !(left < least)) {
                break;
            }
            best = Some((left, near));
            let bend = here.form(rates(across).map(iv)).mid();
            let room = 1.0 - off * bend;
            let step = if held {
                0.0
            } else if room > FLAT_OUT {
                aside / room
            } else {
                aside
            };
            let [du, dv] = rates(across * step + ruling * along);
            uv = [(uv[0] + du).max(first).min(last), uv[1] + dv];
            let holding = |s: &Span| s.u[0] <= uv[0] && uv[0] <= s.u[1];
            span = self.spans.iter().position(holding).ok_or(lost)?;
        }
        let (left, near) = best.ok_or(lost)?;
        let there = left <= AS_NEAR * (wide + near.far);
        if there {
            Ok(near)
        } else {
            Err(lost)
        }
    }
}

/// The step asked of the wall.
pub(super) struct Ask<'a> {
    pub piece: &'a Smooth,
    pub t: [f64; 2],
    pub ends: [&'a Read; 2],
    pub target: f64,
    /// At most how far along the flat the whole curve gets from the anchor.
    pub reach: f64,
    /// At most the share of a length the wall stretches by on the way to the step.
    pub stretch: f64,
    /// Whether the step only leads from the anchor to a curve: it is followed, with no cubic.
    pub lead: bool,
    /// The flat point at a parameter.
    pub flat: &'a dyn Fn(f64) -> Option<Vec2>,
}

/// Where a step's end lies: on the wall, or past the knot line at the end of a cell.
enum Sought {
    End(Node),
    Past { up: bool, cell: usize },
}

impl Wall {
    /// The wall `of` with the flat's origin at its point nearest `near`; and where the wall lies nearest
    /// `on`.
    ///
    /// # Errors
    /// Those of [`UnrolledWall::ruling_at`].
    pub(super) fn new(
        k: &Kernel,
        of: &UnrolledWall,
        near: Vec3,
        on: Vec3,
    ) -> Result<(Wall, [Foot; 2])> {
        let UnrolledWall {
            read,
            cells,
            kinks,
            round,
        } = of;
        let at_apex = || fail(DevelopFailure::AtApex);
        let (span, uv, size) = read.nearest(k, near)?;
        let foot = read.foot_of(&read.at(span, uv).ok_or_else(at_apex)?);
        let side = if on == near { foot } else { read.foot(k, on)? };
        let ranges = cells.iter().map(Cell::ranges).collect();
        let [u, _] = uv;
        // The nearest: an end from the middle may be a rounding short of the wall's own.
        let beside = |c: &Cell| {
            let [lo, hi] = c.ends.map(|x| c.mid + x);
            (lo - u).max(u - hi).max(0.0)
        };
        let these = cells.iter().enumerate().filter(|(_, c)| c.span == span);
        let nearest = these.min_by(|(_, a), (_, b)| beside(a).total_cmp(&beside(b)));
        let (at, cell) = nearest.ok_or_else(at_apex)?;
        let x = (u - cell.mid).max(cell.end(false)).min(cell.end(true));
        let s = cell.along(foot.at - read.about, x);
        let first = cell.place(&Pose::HOME, x, s);
        let base = Pose {
            phi: first.phi,
            o: first.flat,
        }
        .back();
        let ends = cells.first().zip(cells.last());
        let ends = ends.map(|(a, b)| [a.mid + a.end(false), b.mid + b.end(true)]);
        let known = cells.iter().map(|c| c.known(size)).fold(0.0, f64::max);
        let anchor = Node {
            cell: at,
            turns: 0.0,
            base,
            x,
            end: [false, true].into_iter().find(|&up| x == cell.end(up)),
            s,
            off: 0.0,
            bend: 0.0,
        };
        let wall = Wall {
            about: read.about,
            ranges,
            kinks: kinks.clone(),
            known,
            round: *round,
            beside: read.beside,
            ends: ends.ok_or_else(at_apex)?,
            cells: cells.clone(),
            anchor,
        };
        Ok((wall, [foot, side]))
    }

    pub(super) fn anchor(&self) -> &Node {
        &self.anchor
    }

    /// Whether the wall runs on into itself, so that its angle u counts turns.
    pub(super) fn closes(&self) -> bool {
        self.round.is_some()
    }

    /// The cell past an end of the cell `i` (`up`: its upper), and the pose and the turns there.
    fn next(&self, i: usize, up: bool, base: &Pose, turns: f64) -> Option<(usize, Pose, f64)> {
        let next = if up {
            i.checked_add(1).filter(|j| *j < self.cells.len())
        } else {
            i.checked_sub(1)
        };
        if let Some(j) = next {
            return Some((j, *base, turns));
        }
        let turn = self.round.as_ref()?;
        if up {
            return Some((0, base.then(turn), turns + 1.0));
        }
        let last = self.cells.len().checked_sub(1)?;
        Some((last, base.then(&turn.back()), turns - 1.0))
    }

    /// Whether the end `up` of the cell `i` is a knot line, or the wall's own end.
    fn knot(&self, i: usize, up: bool) -> bool {
        let next = if up {
            i.checked_add(1)
        } else {
            i.checked_sub(1)
        };
        let span = |i: usize| self.cells.get(i).map(|c| c.span);
        next.and_then(span) != span(i)
    }

    /// How the pieces differ at the end `up` of the cell `i`.
    fn kink(&self, i: usize, up: bool) -> Option<Kink> {
        let before = if up {
            i
        } else {
            i.checked_sub(1)
                .or_else(|| self.cells.len().checked_sub(1))?
        };
        self.kinks.get(before).copied()
    }

    fn place(&self, node: &Node) -> Option<Place> {
        let cell = self.cells.get(node.cell)?;
        Some(cell.place(&node.base, node.x, node.s))
    }

    /// The flat rate `d` at `node`, folded: the middles, with the radii that hold the fold's point and rate.
    fn fold(&self, node: &Node, d: [Ivl; 2]) -> Option<Folded> {
        let cell = self.cells.get(node.cell)?;
        let here = self.place(node)?;
        let V3 { x, y, z } = v_add(V3::from_vec3(self.about), here.p);
        let (p, p_rad) = mid_rad([x, y, z]);
        let [along, across] = by_ruling(d, here.phi);
        let up = across / here.wide;
        let flat = v_add(v_scale(here.e, along), v_scale(here.a, across));
        let rate = v_add(flat, v_scale(here.n, here.off * up));
        let (d, d_rad) = mid_rad([rate.x, rate.y, rate.z]);
        let speed = dot(rate, rate).sqrt().hi;
        let [first, last] = self.ends;
        let turn = TWO_PI / (last - first);
        let folded = Folded {
            p,
            p_rad: (p_rad + node.off + self.beside) * FRAME,
            d,
            d_rad: (d_rad + speed * node.bend * node.off) * FRAME,
            u: (cell.mid + node.x - first) * turn + node.turns * TWO_PI,
            du: up.mid() * turn,
        };
        let whole = folded.p.is_finite()
            && folded.d.is_finite()
            && folded.p_rad.is_finite()
            && folded.d_rad.is_finite()
            && here.wide.lo > 0.0;
        whole.then_some(folded)
    }

    /// The step of the curve asked, from `from`, kept where its box is proved; its remainder is not
    /// held against the target where that alone decides ([`Halve::Over`]) before its end is
    /// sought.
    pub(super) fn step(&self, from: &Node, ask: &Ask<'_>) -> std::result::Result<Lift, Halve> {
        let apex = || Halve::Unclear(DevelopFailure::AtApex);
        let [f0, f1] = ask.ends;
        let snap = SNAP * ask.target;
        let mut here = self.heading(from, f1.mid, snap).ok_or_else(apex)?;
        here.off = self.off_by(&here, f0.q, ask).ok_or_else(apex)?;
        let [t0, t1] = ask.t;
        let h = (iv(t1) - iv(t0)).hi;
        let c = ask.piece.rates().map(|c| c * FRAME);
        let [c1, ..] = c;
        let tube = self.tube(&here, ask, None)?;
        let lean = (tube.phi).mag();
        if !(lean < PI) {
            return Err(Halve::Unclear(DevelopFailure::BehindApexCut));
        }
        let [mut second, fourth] = sizes(&tube.own, &tube, c).ok_or_else(apex)?;
        // What the wall's stretch makes of the whole way from the anchor.
        let mut stretch = tube.stretch.max(ask.stretch);
        let stretched = stretch * ask.reach;
        let mut remainder = hermite::remainder(h, fourth).min(0.25 * h * h * second) + stretched;
        if ask.lead {
            remainder = 0.0;
        }
        if !(remainder <= ask.target) {
            return Err(Halve::Over(remainder));
        }
        let mut end = match self.seek(&here, f1.mid, ask.target).ok_or_else(apex)? {
            Sought::End(end) => end,
            Sought::Past { up, cell } => return Err(self.past(&here, up, cell, ask)),
        };
        end.off = self.off_by(&end, f1.q, ask).ok_or_else(apex)?;
        if !(end.off <= 0.25 * ask.target) {
            return Err(Halve::Over(end.off));
        }
        // The end is in the box, and the only place there with its flat point.
        let (a, b) = (
            self.cells.get(here.cell).ok_or_else(apex)?,
            self.cells.get(end.cell).ok_or_else(apex)?,
        );
        let gone = (iv(b.mid) - iv(a.mid)) + (iv(end.x) - iv(here.x));
        let within = |x: Ivl, all: Ivl| all.lo <= x.lo && x.hi <= all.hi;
        if !(within(gone, tube.u) && within(iv(end.s), tube.s) && tube.one_to_one()) {
            return Err(apex());
        }
        // What reaches over the knot lines at the ends of the piece.
        let steady = tube.across.lo > 0.0 || tube.across.hi < 0.0;
        let mut chord = stretched;
        let mut bend = tube.own.bend(tube.s).ok_or_else(apex)?;
        // The bend of the piece's own curve, and what the curve leaves it by past the knot lines.
        let (mut alone, mut spills) = (second, 0.0);
        let mut creased = 0.0;
        let mut over = false;
        for (up, by) in self.reaches(&here, &tube).ok_or_else(apex)? {
            let Some(kink) = self
                .next_over(&here, up)
                .and_then(|(i, up)| self.kink(i, up))
            else {
                // A steady step reaches past only by its ends' own errors, which are counted.
                if steady || by <= ask.target / 3.0 {
                    continue;
                }
                let off = DevelopFailure::OffSurface { t: ask.t };
                return Err(Halve::Unclear(off));
            };
            // A box over both ends of a narrow piece is read by neither of the two below.
            if over && !steady {
                return Err(Halve::Over(2.0 * ask.target));
            }
            over = true;
            let both = self.tube(&here, ask, Some(up))?;
            if !both.one_to_one() {
                return Err(apex());
            }
            let angle = kink.at(both.s).ok_or_else(apex)?;
            let beside = both.beside.as_ref().ok_or_else(apex)?;
            let [there, _] = sizes(beside, &both, c).ok_or_else(apex)?;
            let [mine, _] = sizes(&both.own, &both, c).ok_or_else(apex)?;
            bend = bend.max(beside.bend(both.s).ok_or_else(apex)?);
            let turned = 2.0 * h * angle * c1 + kink.gap(both.s);
            creased += turned;
            stretch = stretch.max(both.stretch);
            let stretched = stretch * ask.reach;
            let jump = mine + there;
            let pad = here.off + end.off + 2.0 * snap + self.known;
            let time = (pad / both.across.mig()).min(h);
            let spilt = jump * time * time + 4.0 / 27.0 * h * jump * time + turned;
            second = second.max(mine).max(there);
            alone = alone.max(mine);
            spills += jump * time * time;
            let by_chord = 0.25 * h * h * second + creased + stretched;
            chord += turned;
            if ask.lead {
                continue;
            }
            // Read as both pieces, or as the one and a little of the other.
            remainder = if steady && remainder + spilt <= by_chord {
                remainder + spilt
            } else if by_chord > remainder {
                by_chord
            } else {
                remainder + turned
            };
        }
        let bowed = 0.125 * h * h * second;
        chord += if steady {
            bowed.min(0.125 * h * h * alone + spills)
        } else {
            bowed
        };
        here.bend = bend * FRAME;
        end.bend = here.bend;
        let start = self.fold(&here, f0.dq).ok_or_else(apex)?;
        let last = self.fold(&end, f1.dq).ok_or_else(apex)?;
        if !(remainder <= ask.target) {
            return Err(Halve::Over(remainder));
        }
        Ok(Lift {
            remainder: remainder * (1.0 + ROUNDING),
            chord: chord * (1.0 + ROUNDING),
            bend: here.bend,
            stretch,
            start,
            end: last,
            node: end,
        })
    }

    /// How far the fold of the flat point `q` may lie from `node`, with what `q` is read within.
    fn off_by(&self, node: &Node, q: [Ivl; 2], ask: &Ask<'_>) -> Option<f64> {
        let ([px, py], [x, y]) = (self.place(node)?.flat, q);
        let apart = ((x - px).square() + (y - py).square()).sqrt().hi;
        let off = (apart + ask.piece.slack()) * FRAME;
        off.is_finite().then_some(off)
    }

    /// `from`, on the cell the curve goes on along: over the knot line it stands on where the flat
    /// point `to` lies past the line's ruling by more than `snap`.
    fn heading(&self, from: &Node, to: Vec2, snap: f64) -> Option<Node> {
        let mut node = from.clone();
        let Some(up) = node.end else {
            return Some(node);
        };
        let cell = self.cells.get(node.cell)?;
        let past = cell.past(&node.base, up, to.to_array());
        if !(if up { past > snap } else { past < -snap }) {
            return Some(node);
        }
        if let Some((i, base, turns)) = self.next(node.cell, up, &node.base, node.turns) {
            node.x = self.cells.get(i)?.end(!up);
            (node.cell, node.base, node.turns, node.end) = (i, base, turns, Some(!up));
        }
        Some(node)
    }

    /// The place of the flat point `to`, sought from `here` on its own piece; one past an end of the wall by
    /// less than [`PAST_END`] of `target` is on that end.
    fn seek(&self, here: &Node, to: Vec2, target: f64) -> Option<Sought> {
        let snap = SNAP * target;
        let mut node = here.clone();
        let mut came: Option<bool> = None;
        for _ in 0..=self.cells.len() {
            let cell = self.cells.get(node.cell)?;
            match cell.find(&node.base, to.to_array()) {
                Found::On { x, s } => {
                    (node.x, node.s, node.end) = (x, s, None);
                    for up in [false, true] {
                        let far = cell.past(&node.base, up, to.to_array()).abs();
                        if self.knot(node.cell, up) && far <= snap {
                            (node.x, node.end) = (cell.end(up), Some(up));
                        }
                    }
                    return Some(Sought::End(node));
                }
                Found::Past { up, by, s } => {
                    let knot = self.knot(node.cell, up);
                    let goes_on = self.next(node.cell, up, &node.base, node.turns).is_some();
                    let room = if goes_on { snap } else { PAST_END * target };
                    if knot && by > room {
                        return Some(Sought::Past {
                            up,
                            cell: node.cell,
                        });
                    }
                    if knot || came == Some(!up) {
                        (node.x, node.s) = (cell.end(up), s);
                        node.end = knot.then_some(up);
                        return Some(Sought::End(node));
                    }
                    came = Some(up);
                    let (i, base, turns) = self.next(node.cell, up, &node.base, node.turns)?;
                    (node.cell, node.base, node.turns) = (i, base, turns);
                }
            }
        }
        None
    }

    /// The step runs past the ruling at the end `up` of the cell `at`: it is cut there, or has left the wall.
    fn past(&self, here: &Node, up: bool, at: usize, ask: &Ask<'_>) -> Halve {
        let off = Halve::Unclear(DevelopFailure::OffSurface { t: ask.t });
        let (Some(cell), Some(_)) = (
            self.cells.get(at),
            self.next(at, up, &here.base, here.turns),
        ) else {
            return off;
        };
        let way = if up { 1.0 } else { -1.0 };
        let past = |t: f64| (ask.flat)(t).map(|q| way * cell.past(&here.base, up, q.to_array()));
        let [mut a, mut b] = ask.t;
        if !past(a).is_some_and(|x| x < 0.0) {
            return Halve::Unclear(DevelopFailure::AtApex);
        }
        for _ in 0..HALVINGS {
            let m = 0.5 * (a + b);
            if !(a < m && m < b) {
                break;
            }
            if past(m).is_some_and(|x| x < 0.0) {
                a = m;
            } else {
                b = m;
            }
        }
        Halve::At(b)
    }

    /// The last cell of `here`'s own piece toward `up`, where another piece follows it.
    fn next_over(&self, here: &Node, up: bool) -> Option<(usize, bool)> {
        let mut i = here.cell;
        while !self.knot(i, up) {
            i = if up {
                i.checked_add(1)?
            } else {
                i.checked_sub(1)?
            };
        }
        self.next(i, up, &here.base, here.turns).map(|_| (i, up))
    }

    /// The ends of `here`'s own piece that the box reaches past, and at most how far.
    fn reaches(&self, here: &Node, tube: &Tube) -> Option<Vec<(bool, f64)>> {
        let own = self.cells.get(here.cell)?;
        let these = self.cells.iter().filter(|c| c.span == own.span);
        let (first, last) = (these.clone().next()?, these.clone().next_back()?);
        let start = iv(own.mid) + iv(here.x);
        let below = iv(first.mid) + iv(first.end(false)) - (start + iv(tube.u.lo));
        let above = start + iv(tube.u.hi) - (iv(last.mid) + iv(last.end(true)));
        let wide = tube.own.wide(tube.s).hi;
        let both = [(false, below.hi * wide), (true, above.hi * wide)];
        Some(both.into_iter().filter(|(_, by)| !(*by <= 0.0)).collect())
    }

    /// Where the step from `here` stays (module docs), on its own piece and, with `beside`, on the one past
    /// that end of it too. Refused where the wall isn't proved regular there, or stretches by more than a
    /// [`PART`] of the target.
    fn tube(
        &self,
        here: &Node,
        ask: &Ask<'_>,
        beside: Option<bool>,
    ) -> std::result::Result<Tube, Halve> {
        let tube = self.boxed(here, ask, beside);
        let tube = tube.ok_or(Halve::Unclear(DevelopFailure::AtApex))?;
        let share = tube.stretch;
        if share * ask.reach <= PART * ask.target {
            Ok(tube)
        } else {
            Err(Halve::Unclear(DevelopFailure::Stretches { share }))
        }
    }

    fn boxed(&self, here: &Node, ask: &Ask<'_>, beside: Option<bool>) -> Option<Tube> {
        let ([f0, _], [t0, t1]) = (ask.ends, ask.t);
        let whole = Ivl::new(0.0, (iv(t1) - iv(t0)).hi);
        let [_, c2, ..] = ask.piece.rates();
        let turned = within(c2 * whole.hi * FRAME);
        let d = f0.dq.map(|d| d + turned);
        let own = self.cells.get(here.cell)?;
        let place = self.place(here)?;
        let pad = here.off + 2.0 * SNAP * ask.target + 2.0 * self.known;
        // The ranges of the own piece over `u` from the start, and of the one past its end `up` as far.
        let mine = |u: Ivl| {
            let (lo, hi) = (here.x + u.lo, here.x + u.hi);
            let near = self.cells.iter().zip(&self.ranges).filter(|(c, _)| {
                let [a, b] = c.ends.map(|e| c.mid + e - own.mid);
                c.span == own.span && a <= hi + ROUNDING && lo <= b + ROUNDING
            });
            rail::ranges(near.map(|(_, r)| r))
        };
        let over = |up: bool, far: f64| {
            let (last, _) = self.next_over(here, up)?;
            let (mut i, ..) = self.next(last, up, &here.base, here.turns)?;
            let (span, mut left, mut all) = (self.cells.get(i)?.span, far, None);
            loop {
                let (cell, one) = (self.cells.get(i)?, self.ranges.get(i)?);
                all = rail::ranges(all.iter().chain([one]));
                left -= cell.end(true) - cell.end(false);
                if left < 0.0 {
                    return all;
                }
                (i, ..) = self.next(i, up, &here.base, here.turns)?;
                // Past a whole piece: more than two are not read together.
                if self.cells.get(i)?.span != span {
                    return None;
                }
            }
        };
        let mut u = ZERO;
        let mut s = iv(here.s) + within(pad);
        let mut phi = place.phi;
        let mut far = 0.0;
        for _ in 0..BOXES {
            let r = mine(u)?;
            let other = match beside {
                Some(up) => Some(over(up, far)?),
                None => None,
            };
            let [along, across] = by_ruling(d, phi);
            let goes = |r: &Ranges| {
                let [[alpha, ..], _, [omega, ..], ..] = r.0;
                let wide = r.wide(s);
                let near = within(pad) / wide;
                let up = across / wide;
                let on = [
                    near + whole * up,
                    near * alpha + whole * (along - alpha * up),
                    near * omega + whole * (omega * up),
                ];
                (wide.lo > 0.0).then_some(on)
            };
            let [mut du, mut ds, mut turn] = goes(&r)?;
            let mut reach = 0.0;
            if let Some(other) = &other {
                let [a, b, c] = goes(other)?;
                (ds, turn, reach) = (ds.hull(b), turn.hull(c), a.mag());
                du = du.hull(ZERO);
            }
            let to = (du, iv(here.s) + within(pad) + ds, place.phi + turn);
            let held = holds(u, to.0) && holds(s, to.1) && holds(phi, to.2) && reach <= far;
            if held {
                let share = |r: &Ranges| 0.5 * (r.off(s) / r.wide(s)).square().hi;
                let stretch = other.iter().map(share).fold(share(&r), f64::max);
                return Some(Tube {
                    u,
                    s,
                    phi,
                    along,
                    across,
                    own: r,
                    beside: other,
                    stretch: stretch * (1.0 + ROUNDING),
                });
            }
            (u, s, phi, far) = (wider(to.0), wider(to.1), wider(to.2), 1.1 * reach);
        }
        None
    }
}

const ZERO: Ivl = Ivl::new(0.0, 0.0);

/// The flat vector `d` along the ruling turned by `phi`, and across it the way u grows.
fn by_ruling([x, y]: [Ivl; 2], phi: Ivl) -> [Ivl; 2] {
    let (s, c) = sin_cos_certified(phi);
    [x * s + y * c, x * c - y * s]
}

impl Ranges {
    /// `β + s ω`.
    fn wide(&self, s: Ivl) -> Ivl {
        let [_, [beta, ..], [omega, ..], ..] = self.0;
        beta + s * omega
    }

    /// `s δ`.
    fn off(&self, s: Ivl) -> Ivl {
        let [.., [delta, ..]] = self.0;
        s * delta
    }

    /// At most the normal curvature over it: `II(w, w)` of `w = d_e E + d_a E⊥` is `2 δ d_e u'` and
    /// `(τ J + s δ' − α δ) u'²` with `u' = d_a / J`, over the normal's own length, which is more than 1; a unit
    /// of the flat is longer on the wall by less than its tilt.
    fn bend(&self, s: Ivl) -> Option<f64> {
        let [[alpha, ..], _, _, [tau, ..], [delta, rate, ..]] = self.0;
        let wide = self.wide(s).lo;
        let tilt = self.off(s).mag() / wide;
        let along = s.mag() * rate.mag() + alpha.mag() * delta.mag();
        let all = (tau.mag() + 2.0 * delta.mag() + along / wide) / wide;
        (wide > 0.0).then_some(all * (1.0 + tilt * tilt) * (1.0 + ROUNDING))
    }
}

impl Tube {
    /// Whether the flat is one-to-one over the box (module docs).
    fn one_to_one(&self) -> bool {
        let all = self.beside.iter().fold(self.own, |all, one| all.hull(one));
        let [[alpha, ..], ..] = all.0;
        let wide = all.wide(self.s);
        let turn = 0.5 * (self.phi.hi - self.phi.lo) * (1.0 + ROUNDING);
        let (s, c) = (turn, 1.0 - 0.5 * turn * turn);
        let a = alpha.mag();
        turn < 1.0 && (wide.lo * c - a * s) * c > s * (a + wide.hi * s) * (1.0 + ROUNDING)
    }
}

/// A size and those of its first three derivatives.
type Sizes = [f64; 4];

/// Those of a product, by Leibniz' rule.
fn product([a0, a1, a2, a3]: Sizes, [b0, b1, b2, b3]: Sizes) -> Sizes {
    [
        a0 * b0,
        a1 * b0 + a0 * b1,
        a2 * b0 + 2.0 * a1 * b1 + a0 * b2,
        a3 * b0 + 3.0 * (a2 * b1 + a1 * b2) + a0 * b3,
    ]
}

fn sum([a0, a1, a2, a3]: Sizes, [b0, b1, b2, b3]: Sizes) -> Sizes {
    [a0 + b0, a1 + b1, a2 + b2, a3 + b3]
}

/// Those of the derivative; its third isn't known, and isn't asked for.
fn next([_, a1, a2, a3]: Sizes) -> Sizes {
    [a1, a2, a3, 0.0]
}

/// Those of a function of u along a curve whose `u'` has the sizes `p`.
fn along([g0, g1, g2, g3]: Sizes, [p0, p1, p2, _]: Sizes) -> Sizes {
    [
        g0,
        g1 * p0,
        g2 * p0 * p0 + g1 * p1,
        g3 * p0 * p0 * p0 + 3.0 * g2 * p0 * p1 + g1 * p2,
    ]
}

/// At most `|f″|` and `|f⁗|` of the fold over a step (module docs): on the piece `r`, of a flat curve whose
/// derivatives are at most `c`.
fn sizes(r: &Ranges, tube: &Tube, c: [f64; 4]) -> Option<[f64; 2]> {
    let least = r.wide(tube.s).lo;
    let [_, c2, c3, c4] = c;
    let [alpha, beta, omega, tau, delta] = r.0.map(|f| f.map(Ivl::mag));
    let (e0, a0, s0) = (tube.along.mag(), tube.across.mag(), tube.s.mag());
    // `u'`, `s` and `φ'`; the rate along and across; the later flat derivatives. Each round knows one
    // derivative more.
    let mut p = [a0 / least, 0.0, 0.0, 0.0];
    let mut s = [s0, 0.0, 0.0, 0.0];
    let mut w = [omega[0] * p[0], 0.0, 0.0, 0.0];
    let (mut e, mut a) = ([e0, 0.0, 0.0, 0.0], [a0, 0.0, 0.0, 0.0]);
    let (mut y, mut z) = ([c2, 0.0, 0.0, 0.0], [c3, 0.0, 0.0, 0.0]);
    for _ in 0..3 {
        let [w0, w1, w2, _] = w;
        z[1] = c4 + w0 * c3;
        y[1] = c3 + w0 * y[0];
        y[2] = z[1] + w1 * y[0] + w0 * y[1];
        let (b, d) = (e, a);
        let grown = |b: Sizes, d: Sizes| {
            [
                b[0],
                y[0] + w0 * d[0],
                y[1] + w1 * d[0] + w0 * d[1],
                y[2] + w2 * d[0] + 2.0 * w1 * d[1] + w0 * d[2],
            ]
        };
        (e, a) = (grown(b, d), grown(d, b));
        let ds = sum(e, product(along(alpha, p), p));
        s = [s0, ds[0], ds[1], ds[2]];
        let wide = sum(along(beta, p), product(s, along(omega, p)));
        p[1] = (a[1] + wide[1] * p[0]) / least;
        p[2] = (a[2] + 2.0 * wide[1] * p[1] + wide[2] * p[0]) / least;
        p[3] = (a[3] + 3.0 * (wide[1] * p[2] + wide[2] * p[1]) + wide[3] * p[0]) / least;
        w = product(along(omega, p), p);
    }
    let t = product(along(tau, p), p);
    let d = product(along(delta, p), p);
    // `m`, and the flat's part less the flat curve's own derivative: along and across.
    let mut m = product(s, d);
    let (mut pe, mut pa) = ([0.0; 4], [0.0; 4]);
    let mut second = 0.0;
    for (i, (ve, va)) in [(e, a), (y, y), (z, z)].into_iter().enumerate() {
        let to = (
            sum(sum(next(pe), product(w, pa)), product(m, d)),
            sum(sum(next(pa), product(w, pe)), product(m, t)),
        );
        m = sum(
            next(m),
            sum(product(sum(ve, pe), d), product(sum(va, pa), t)),
        );
        (pe, pa) = to;
        if i == 0 {
            second = det::hypot(c2 + pe[0] + pa[0], m[0]);
        }
    }
    let fourth = det::hypot(c4 + pe[0] + pa[0], m[0]);
    let out = [second, fourth].map(|x| x * (1.0 + 8.0 * ROUNDING));
    (least > 0.0 && out.iter().all(|x| x.is_finite())).then_some(out)
}
