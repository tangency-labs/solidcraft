//! The fold onto a B-spline wall that unrolls: one with a straight line through every point, along
//! one of its two parameters, the ruled developable of degree 1 there on two rows of controls (an
//! extruded spline, a loft that unrolls, a cone's or a cylinder's spline form).
//!
//! The parameter along the straight lines is taken as v; a surface with them along u is read with
//! its parameters exchanged. In the flat, `x'` runs square to the ruling through the anchor and
//! `y'` along it, as on a cylinder.
//!
//! **What the fold of a curve is.** The flat is rolled onto the wall without slipping or
//! turning (Cartan's development, the inverse of [`crate::develop::edge`]'s) along the straight flat
//! line from the anchor to the curve's start, then along the curve. On a wall of Gaussian curvature
//! `K = 0` this is the isometry of [`super::fold_curve`], whichever way a point is reached. The
//! certificate proves `K = 0` within the representation's rounding only, so nothing below uses
//! it: each bound holds for the rolled curve on the stored surface, whatever its `K`. What `K`
//! may turn the frame by on the way is counted, step by step (`twist`). Two curves drawn to meet, reached
//! by two ways, are apart by no more than that; [`super::fold_curve::fold_chain`] measures and counts
//! it. A drawing longer than the wall is high runs on along the rulings, on the same polynomial.
//!
//! **The bounds `g`.** Let `f` be the rolled curve, `E` the frame carried along it, `c` the flat curve,
//! `II` the second fundamental form, `S` the shape operator, `n` the unit normal. Then
//! `f' = E c'`, `f″ = E c″ + II(c', c') n`, `f‴ = E c‴ + (3 II(c″, c') + ∇II(c', c', c')) n −
//! II(c', c') S c'`, and once more,
//! - along `n`: `4 II(c‴, c') + 3 II(c″, c″) + 6 ∇II(c″, c', c') + ∇²II(c', c', c', c') −
//!   II(c', c') |S c'|²`;
//! - along the surface: `−5 II(c″, c') S c' − II(c', c') S c″ − 2 ∇II(c', c', c') S c' −
//!   II(c', c') ∇II(c', c', ·)`.
//!
//! With `K₀, K₁, K₂` bounds on the norms of `II`, `∇II`, `∇²II` (Codazzi: `∇II` is symmetric on any
//! surface) this is at most [`hermite::fourth`] of `g = [1, K₀, √(K₁² + K₀⁴), K₂ + K₀³ + √10 K₀ K₁]`:
//! for a unit `c' = T`, `S T = (k, τ)` and `∇II(T, T, ·) = (k', τ')`, the part along the
//! surface is `(3 k k', 2 τ k' + k τ')`, at most `√(9k² + 4τ² + k²) |(k', τ')| ≤ √10 K₀ K₁` as
//! `k² + τ² ≤ K₀²`. No step uses `K = 0` or that `f` comes from a map. The norms are read from the
//! partials of the wall up to order 4 over the step's box: a tensor's norm is at most the sum of its
//! components' sizes, each times the lengths of the dual vectors `S^u`, `S^v` it goes with.
//!
//! **Where a step stays** (its [`Tube`]). `u' = f'·S^u`, `v' = f'·S^v`, and `f″` as above, so from boxes for
//! `f'` and `(u, v)` over the step, new boxes follow: `f'(t₀) + [0, h] f″` and `(u, v)(t₀) + [0, h] (u', v')`.
//! Boxes that hold the new ones hold the step (Picard-Lindelöf). A line along a ruling has
//! `u' = 0` and `II(c', c') = 0`, so its box has next to no width and one step follows it.
//!
//! **A step's end** is sought by Newton's steps and proved once: a stand (`walk`: point, frame and
//! flat pose, all enclosed) carried to `x` from the step's start has its flat point within `e` of the
//! curve's. The flat map of the box is one-to-one: in one flat frame its differential is
//! `R(φ) [[S_u·a, 0], [S_u·e, |S_v|]]` (`e` the ruling's direction, `a` square to it, φ how far the ruling
//! turns in the flat over the box), and an interval matrix over a convex box with no singular member is one-to-one
//! (the mean value theorem by components). So the point at `x` lies within `e` of the rolled curve's,
//! along the wall, and the frame there is turned from the rolled one by at most `K₀ e`. `e` is the
//! distance of two points of the flat: it doesn't add up from step to step. What `K` turns and
//! shifts does, and the enclosures' own width, and both are counted.
//!
//! **Knot lines.** There the wall's two pieces agree in their points, by the certificate in their
//! tangent planes within its enclosures, and in nothing else. Let β bound the angle between the two
//! normals and `J` the jump of `f″`, at most the sum of the two `K₀ |c'|²`. Rolling over the line
//! turns `f'` by at most `β |c'|`, however often it is crossed, as it depends only on the side.
//! - A curve that goes through is cut where it does (found in doubles). The step then runs on the one
//!   piece but for a stretch at an end no longer than `δ`, its end's uncertainty over `|u'|`; there
//!   `f` leaves the one piece's own curve by at most `J δ²/2` and its rate by `J δ`. The cubic changes
//!   by at most `4/27 h` of a rate, so this adds `J δ² + 4/27 h J δ + 2 h β |c'|`.
//! - One that runs along the line, or touches it: the box takes both pieces. `f` and the cubic each lie
//!   within `h²/8 max|f″|` of the chord (the cubic by its end rates, whose weights add to at most
//!   `h/4`), so the piece is within `h²/4 max|f″| + 2 h β |c'|`, with
//!   `|f″| ≤ |c″| + |II(c', c')|` in the curve's own direction. The same bound is taken inside one
//!   piece where it is the smaller.
//!
//! The end of a round wall is a knot line like the others: the certificate tests it by the same rule.
//!
//! **Ends.** Across the rulings the wall ends with its first and last knot, up to a third of the
//! target past them ([`DevelopFailure::OffSurface`]): what follows there is nobody's. Along the rulings it
//! goes on, regular where each step's box proves it; where the rulings meet it isn't
//! ([`DevelopFailure::AtApex`]). A ruling that has turned by half a turn in the flat from the anchor's
//! is a cone's behind the tip ([`DevelopFailure::BehindApexCut`]): short of that, no two of the
//! wall's places have one place in the flat, whichever way round the narrow end a curve comes.
//!
//! Upstream: none (not in SMLib).
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §3-3 (the shape
//! operator), §4-4 (parallel transport); R. W. Sharpe, *Differential Geometry: Cartan's
//! Generalization of Klein's Erlangen Program* (1997), App. B (rolling without slipping or
//! turning); H. Pottmann and J. Wallner, *Computational Line Geometry* (2001), §6.1; R. E. Moore,
//! *Interval Analysis* (1966).
//!
//! | Rust       | Upstream |
//! |------------|----------|
//! | [`Wall`]   | (none)   |
//! | [`Node`]   | (none)   |
//! | [`Lift`]   | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion. Newton's steps and the boxes' are at most
//! `SEEKS` and `BOXES`; the crossing of a knot line is bisected at most `HALVINGS` times.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing comparisons, kept as written

use super::{half_width, iv, mid_rad, Flat as Read, Folded, Halve, FRAME, OP};
use crate::blend::fillet_section::certificate::nurbs_partials_over_piece_about;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::{v_add, v_hull, v_scale, V3};
use crate::blend::fillet_section::station::Partials;
use crate::develop::edge::{cross, dot, vdiv, EndFrame, Pose};
use crate::develop::flat::{certify_round, Flat};
use crate::develop::hermite::{self, Smooth, ROUNDING};
use crate::develop::walk::{carry, Carry, Join, Stand};
use crate::develop::DevelopFailure;
use crate::eval::vec::VecExt;
use crate::eval::Surface;
use crate::kernel::Kernel;
use crate::math::{det, Vec2, Vec3, PI, TWO_PI};
use crate::{Result, SolidError};

/// Most Newton steps to a step's end, those that only halve finer included.
const SEEKS: usize = 18;
/// Most halvings of the way to a step's end that a stand is carried over it with. Its place is known
/// by the fifth order of a part's length, so few are needed.
const LEVELS: u32 = 6;
/// Most boxes tried for a step.
const BOXES: usize = 8;
/// Most halvings of a step to the place where it meets a knot line: one per bit of its parameter.
const HALVINGS: usize = 64;
/// How near a step's end is sought, how near a knot line it is put on it, and the room each
/// carried stand has where halving gets it there, as shares of the target. Whatever is left is counted.
const NEAR: f64 = 1e-5;
const SNAP: f64 = 1e-3;
const ROOM: f64 = 1e-7;
/// Places tried on each knot span for the point nearest the anchor.
const PLACES: u32 = 24;
/// How near two distances are to be one, and how near a place is brought, as shares of the lengths.
const AS_NEAR: f64 = 1e-9;
/// How far beside an end of the wall a point may lie and still be on it, as a share of its size:
/// the gap an imported corner has.
const BESIDE: f64 = 1e-5;
/// Nearer to the wall's centre of bend than this share of its radius, a Newton step isn't one.
const FLAT_OUT: f64 = 1e-3;
/// An angle is at most this times the chord of it, up to half a turn.
const ARC: f64 = 1.6;

fn fail(failure: DevelopFailure) -> SolidError {
    SolidError::develop(OP, failure)
}

/// A real knot span of the wall along u: its number and its ends.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    ku: usize,
    u: [f64; 2],
}

/// A B-spline wall with its straight lines along v, certified to lie flat, and where the flat lies
/// on it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Wall {
    flat: Flat,
    spans: Vec<Span>,
    /// Whether the last span runs on into the first.
    round: bool,
    /// What the partials are taken about: near the wall, so they are narrow far from the origin.
    about: Vec3,
    /// How far it reaches, about: along its rulings, and across them from its first.
    size: f64,
    anchor: Node,
}

/// A place on the wall that the flat has been rolled to.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Node {
    /// Its span, by its place among the wall's; how often the seam has been crossed, and the parameters.
    span: usize,
    turns: f64,
    uv: [f64; 2],
    stand: Stand,
    /// How far the rolled point may lie from this one, along the wall.
    off: f64,
    /// What the wall's `K` may have turned the frame by on the way here, and shifted it.
    twist: f64,
    shift: f64,
    /// At most the wall's normal curvature about here.
    bend: f64,
    /// How far the ruling has turned in the flat from the anchor's.
    lean: f64,
}

/// A place on the wall near a point.
#[derive(Clone, Copy)]
struct Near {
    far: f64,
    /// Where it is from [`Wall::about`], and by span and parameters.
    at: Vec3,
    span: usize,
    uv: [f64; 2],
    /// How far the point lies beside the end of the wall this place is on.
    beside: f64,
}

/// A step kept on the wall.
pub(super) struct Lift {
    /// How far the cubic piece may lie from the rolled curve but for its ends' own errors.
    pub remainder: f64,
    /// The same of the chord.
    pub chord: f64,
    /// At most the normal curvature over the step.
    pub bend: f64,
    pub start: Folded,
    pub end: Folded,
    pub node: Node,
}

/// Where a step of the curve stays, proved: the box of its parameters, on the start's span, and that
/// of its rate; `|f″|` there; and the wall over it.
struct Tube {
    uv: [Ivl; 2],
    /// The parameters' rates on the first piece of `over`.
    rates: [Ivl; 2],
    second: f64,
    over: Vec<Local>,
}

/// A piece of the wall, and what to add to the parameter u of the step's own span for its own.
#[derive(Clone, Copy)]
struct Side {
    span: Span,
    shift: Ivl,
}

/// The wall over a box: its tangents and their duals, the second fundamental form, the unit normal.
#[derive(Clone, Copy)]
struct Local {
    p: V3<Ivl>,
    su: V3<Ivl>,
    sv: V3<Ivl>,
    suv: V3<Ivl>,
    dual: [V3<Ivl>; 2],
    n: V3<Ivl>,
    /// `|S_u × S_v|`.
    area: Ivl,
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
            su,
            sv,
            suv: pd.at(1, 1),
            dual: [vdiv(cross(sv, n), area), vdiv(cross(n, su), area)],
            n,
            area,
            form,
        };
        let whole = form.into_iter().all(Ivl::is_finite)
            && local.dual.into_iter().all(finite)
            && finite(local.p);
        whole.then_some(local)
    }

    /// The parameters' rates of a curve along the wall with the rate `d`.
    fn rates(&self, d: V3<Ivl>) -> [Ivl; 2] {
        self.dual.map(|s| dot(d, s))
    }

    /// `II(w, w)` of the rates `w`.
    fn form(&self, [a, b]: [Ivl; 2]) -> Ivl {
        let [l, m, n] = self.form;
        l * a.square() + iv(2.0) * m * a * b + n * b.square()
    }

    /// The dual vectors' lengths at most.
    fn reach(&self) -> [f64; 2] {
        self.dual.map(size)
    }

    /// The Gaussian curvature's size at most.
    fn gauss(&self) -> f64 {
        let [l, m, n] = self.form;
        ((l * n - m.square()) / self.area.square()).mag()
    }

    /// The direction of the ruling.
    fn ruling(&self) -> V3<Ivl> {
        vdiv(self.sv, dot(self.sv, self.sv).sqrt())
    }
}

fn finite(v: V3<Ivl>) -> bool {
    [v.x, v.y, v.z].into_iter().all(Ivl::is_finite)
}

/// At most the length of an enclosed vector.
fn size(v: V3<Ivl>) -> f64 {
    dot(v, v).sqrt().hi
}

fn mid(v: V3<Ivl>) -> Vec3 {
    Vec3::new(v.x.mid(), v.y.mid(), v.z.mid())
}

/// `[-r, r]`.
fn within(r: f64) -> Ivl {
    Ivl::new(-r, r)
}

fn cube(r: f64) -> V3<Ivl> {
    let x = within(r);
    V3 { x, y: x, z: x }
}

/// The ball of `r` about `v`, in a box.
fn ball(v: Vec3, r: f64) -> V3<Ivl> {
    v_add(V3::from_vec3(v), cube(r))
}

fn holds(outer: Ivl, inner: Ivl) -> bool {
    outer.lo <= inner.lo && inner.hi <= outer.hi
}

fn holds3(o: V3<Ivl>, i: V3<Ivl>) -> bool {
    holds(o.x, i.x) && holds(o.y, i.y) && holds(o.z, i.z)
}

/// A box a little wider, to hold the next one.
fn wider(x: Ivl) -> Ivl {
    x + within(0.1 * (x.hi - x.lo) + ROUNDING * x.mag())
}

fn wider3(v: V3<Ivl>) -> V3<Ivl> {
    V3 {
        x: wider(v.x),
        y: wider(v.y),
        z: wider(v.z),
    }
}

/// The surface with its parameters exchanged.
fn exchanged(surface: &Surface) -> Surface {
    fn turned<T: Copy>(net: &[Vec<T>]) -> Vec<Vec<T>> {
        let across = net.first().map_or(0, Vec::len);
        (0..across)
            .map(|j| net.iter().filter_map(|row| row.get(j).copied()).collect())
            .collect()
    }
    match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => Surface::Spline {
            u_knots: v_knots.clone(),
            v_knots: u_knots.clone(),
            points: turned(points),
        },
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => Surface::RationalSpline {
            u_knots: v_knots.clone(),
            v_knots: u_knots.clone(),
            homogeneous: turned(homogeneous),
        },
        other => other.clone(),
    }
}

/// The numbers of the net's rows and columns, and of the knots along each.
fn counts(surface: &Surface) -> Option<[[usize; 2]; 2]> {
    let (rows, columns, u, v) = match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (
            points.len(),
            points.first()?.len(),
            u_knots.len(),
            v_knots.len(),
        ),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (
            homogeneous.len(),
            homogeneous.first()?.len(),
            u_knots.len(),
            v_knots.len(),
        ),
        _ => return None,
    };
    Some([[rows, u], [columns, v]])
}

/// The point of the wall found for the anchor, or for the side the flat is read from.
pub(super) struct Foot {
    pub at: Vec3,
    pub normal: Vec3,
    pub ruling: Vec3,
}

impl Wall {
    /// The wall of `surface` with the flat's anchor at its point nearest `near`.
    ///
    /// # Errors
    /// `NotSpline`, `NotFinite`, `CurvatureNotZero` and `Crease` of the certificate; `NoRulings`
    /// where no parameter runs along straight lines; `AtApex` where they meet at the anchor, and those
    /// of [`Wall::nearest`].
    pub(super) fn new(k: &Kernel, surface: &Surface, near: Vec3) -> Result<(Wall, Foot)> {
        let not_spline = || fail(DevelopFailure::NotSpline);
        let [u, v] = counts(surface).ok_or_else(not_spline)?;
        // Two controls on four knots: degree 1, one piece.
        let turned;
        let surface = if v == [2, 4] {
            surface
        } else if u == [2, 4] {
            turned = exchanged(surface);
            &turned
        } else {
            return Err(fail(DevelopFailure::NoRulings));
        };
        let (flat, round) = certify_round(k, surface)?;
        let flat = flat.unbounded_in_v();
        let net = flat.nurbs();
        let spans: Vec<Span> = flat
            .cells()
            .iter()
            .filter_map(|&[ku, _]| {
                let u = [*net.u.get(ku)?, *net.u.get(ku + 1)?];
                Some(Span { ku, u })
            })
            .collect();
        let first = spans.first().copied().ok_or_else(not_spline)?;
        let nowhere = Stand {
            ctrl: [0.0, 0.0, 1.0],
            frame: EndFrame {
                tangent: cube(0.0),
                normal: cube(0.0),
            },
            slack: 0.0,
            pose: Pose {
                point: [iv(0.0); 2],
                direction: [iv(0.0), iv(1.0)],
            },
        };
        let mut wall = Wall {
            flat,
            spans,
            round,
            about: near,
            size: 0.0,
            anchor: Node {
                span: 0,
                turns: 0.0,
                uv: [first.u[0], 0.0],
                stand: nowhere,
                off: 0.0,
                twist: 0.0,
                shift: 0.0,
                bend: 0.0,
                lean: 0.0,
            },
        };
        let (span, uv, size) = wall.placed(near)?;
        wall.size = size;
        let at_apex = || fail(DevelopFailure::AtApex);
        let here = wall.at(span, uv).ok_or_else(at_apex)?;
        let slack = wall.fold_at(span, uv).ok_or_else(at_apex)?;
        let anchor = &mut wall.anchor;
        (anchor.span, anchor.uv) = (span, uv);
        anchor.stand.ctrl = [uv[0], uv[1], 1.0];
        anchor.stand.frame = EndFrame {
            tangent: here.sv,
            normal: here.n,
        };
        anchor.stand.slack = slack;
        Ok((wall, Foot::of(&here)))
    }

    pub(super) fn anchor(&self) -> &Node {
        &self.anchor
    }

    /// The wall's point nearest `near`: its place, normal and ruling.
    pub(super) fn foot(&self, near: Vec3) -> Result<Foot> {
        let (span, uv) = self.nearest(near)?;
        let here = self.at(span, uv);
        here.as_ref()
            .map(Foot::of)
            .ok_or_else(|| fail(DevelopFailure::AtApex))
    }

    /// Whether the wall runs on into itself, so that its angle u counts turns.
    pub(super) fn closes(&self) -> bool {
        self.round
    }

    fn partials(&self, span: Span, u: Ivl, v: Ivl, order: usize) -> Option<Partials<Ivl>> {
        let net = self.flat.nurbs();
        let kv = net.q;
        let boxed = u.is_finite() && v.is_finite();
        let about = self.about.to_array();
        let read = || {
            nurbs_partials_over_piece_about(net, span.ku, kv, u.lo, u.hi, v.lo, v.hi, order, about)
        };
        boxed.then(read)?.ok()
    }

    fn local(&self, span: Span, u: Ivl, v: Ivl) -> Option<Local> {
        Local::of(&self.partials(span, u, v, 2)?)
    }

    /// The wall at a place of its span `span`.
    fn at(&self, span: usize, [u, v]: [f64; 2]) -> Option<Local> {
        self.local(*self.spans.get(span)?, iv(u), iv(v))
    }

    /// The place on the wall nearest `p`, the wall as long along its rulings as need be: the nearest of
    /// [`PLACES`] rulings of each span, brought nearer by Newton's steps ([`Wall::refined`]) from each
    /// that is nearer than its neighbours.
    ///
    /// # Errors
    /// Of the nearest start, where its steps find no place; `NoUnitDirection` where two places are as
    /// near; `OffSurface` where the nearest is an end of the wall and `p` lies beside it.
    fn nearest(&self, p: Vec3) -> Result<(usize, [f64; 2])> {
        self.placed(p).map(|(span, uv, _)| (span, uv))
    }

    /// [`Wall::nearest`], and how far the wall reaches.
    fn placed(&self, p: Vec3) -> Result<(usize, [f64; 2], f64)> {
        let unread = || fail(DevelopFailure::NotSpline);
        let net = self.flat.nurbs();
        let ends = net.v.first().zip(net.v.last());
        let ends = ends.map(|(a, b)| [*a, *b]).ok_or_else(unread)?;
        let mut tried: Vec<(f64, usize, [f64; 2])> = Vec::new();
        let mut wide: f64 = 0.0;
        let mut first: Option<Vec3> = None;
        for (i, span) in self.spans.iter().enumerate() {
            for j in 0..=PLACES {
                let s = f64::from(j) / f64::from(PLACES);
                let u = span.u[0] + (span.u[1] - span.u[0]) * s;
                let on = |v: f64| {
                    let pd = self.partials(*span, iv(u), iv(v), 0);
                    let pd = pd.ok_or_else(unread)?;
                    Ok::<_, SolidError>(self.about + mid(pd.at(0, 0)))
                };
                let [a, b] = [on(ends[0])?, on(ends[1])?];
                let ab = b - a;
                let across = a - *first.get_or_insert(a);
                wide = wide.max(ab.length()).max(across.length());
                let share = ((p - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0);
                let share = if share.is_finite() { share } else { 0.0 };
                let v = ends[0] + (ends[1] - ends[0]) * share;
                tried.push(((a + ab * share - p).length(), i, [u, v]));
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
        for (_, &(far, span, uv)) in starts {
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
            uv = [(uv[0] + du).clamp(first, last), uv[1] + dv];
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

    /// The span past an end of the span `i` (`up`: its upper), what to add to a parameter there, and to
    /// the turns.
    fn beside(&self, i: usize, up: bool) -> Option<(usize, Side, f64)> {
        let from = self.spans.get(i)?;
        let next = if up {
            i.checked_add(1)
        } else {
            i.checked_sub(1)
        };
        let inner = next.and_then(|j| Some((j, *self.spans.get(j)?)));
        if let Some((j, span)) = inner {
            let shift = iv(0.0);
            return Some((j, Side { span, shift }, 0.0));
        }
        if !self.round {
            return None;
        }
        let j = if up {
            0
        } else {
            self.spans.len().checked_sub(1)?
        };
        let span = *self.spans.get(j)?;
        let (shift, turn) = if up {
            (iv(span.u[0]) - iv(from.u[1]), 1.0)
        } else {
            (iv(span.u[1]) - iv(from.u[0]), -1.0)
        };
        Some((j, Side { span, shift }, turn))
    }

    /// The angle at most between the tangent planes of the two pieces along their knot line, between
    /// the parameters `v`: the end `up` of the span `i` and the one past it. Along a ruling a piece's
    /// normal is that of one end plus a share of that of the other (both are `S_u × R`, `R` along the
    /// ruling, with `S_u` a share of the ends'), so over the range it lies in the cone of
    /// its two ends' normals; four directions within `ε` of one span a cone 2ε wide.
    fn kink(&self, i: usize, up: bool, v: Ivl) -> Option<f64> {
        let from = *self.spans.get(i)?;
        let (_, beside, _) = self.beside(i, up)?;
        let far = |s: Span, up: bool| if up { s.u[1] } else { s.u[0] };
        let normal = |s: Span, up: bool, v: f64| Some(self.local(s, iv(far(s, up)), iv(v))?.n);
        let one = normal(from, up, v.lo)?;
        let rest = [
            normal(from, up, v.hi)?,
            normal(beside.span, !up, v.lo)?,
            normal(beside.span, !up, v.hi)?,
        ];
        let apart = rest.map(|n| size(v_add(n, v_scale(one, iv(-1.0)))));
        Some(2.0 * ARC * apart.into_iter().fold(0.0, f64::max))
    }

    /// The angle between the tangent planes where a place lies on a knot line; 0 elsewhere.
    fn fold_at(&self, span: usize, [u, v]: [f64; 2]) -> Option<f64> {
        let [lo, hi] = self.spans.get(span)?.u;
        let end = [(u == lo, false), (u == hi, true)];
        let on = end.into_iter().filter(|(on, _)| *on);
        let kinks = on.map(|(_, up)| match self.beside(span, up) {
            Some(_) => self.kink(span, up, iv(v)),
            None => Some(0.0),
        });
        kinks.sum()
    }

    /// The flat rate `d` at `node`, folded: the middles, with the radii that hold the rolled curve's
    /// point and rate.
    fn fold(&self, node: &Node, d: [Ivl; 2]) -> Option<Folded> {
        let span = *self.spans.get(node.span)?;
        let [u, v] = node.uv;
        let here = self.at(node.span, node.uv)?;
        let about = V3::from_vec3(self.about);
        let V3 { x, y, z } = v_add(here.p, about);
        let (p, p_rad) = mid_rad([x, y, z]);
        let [dx, dy] = d;
        let [cx, cy] = node.stand.pose.direction;
        let (along, across) = (dx * cx + dy * cy, dy * cx - dx * cy);
        let frame = &node.stand.frame;
        let t = vdiv(frame.tangent, dot(frame.tangent, frame.tangent).sqrt());
        let s = cross(frame.normal, t);
        let rate = v_add(v_scale(t, along), v_scale(s, across));
        let (d, d_rad) = mid_rad([rate.x, rate.y, rate.z]);
        let speed = (dx.square() + dy.square()).sqrt().hi;
        let turned = node.bend * node.off + node.twist + node.stand.slack;
        let (first, last) = (self.spans.first()?.u[0], self.spans.last()?.u[1]);
        let turn = TWO_PI / (last - first);
        let folded = Folded {
            p,
            p_rad: (p_rad + node.off) * FRAME,
            d,
            d_rad: (d_rad + speed * turned) * FRAME,
            u: (u - first) * turn + node.turns * TWO_PI,
            du: dot(rate, here.dual[0]).mid() * turn,
        };
        let whole = folded.p.is_finite()
            && folded.d.is_finite()
            && folded.p_rad.is_finite()
            && folded.d_rad.is_finite();
        (whole && span.u[0] <= u && u <= span.u[1] && v.is_finite()).then_some(folded)
    }
}

impl Node {
    /// How far the rolled point may lie from this place.
    pub(super) fn off(&self) -> f64 {
        self.off
    }
}

impl Foot {
    fn of(here: &Local) -> Foot {
        Foot {
            at: mid(here.p),
            normal: mid(here.n),
            ruling: mid(here.ruling()),
        }
    }
}

/// The step asked of the wall.
pub(super) struct Ask<'a> {
    pub k: &'a Kernel,
    pub piece: &'a Smooth,
    pub t: [f64; 2],
    pub ends: [&'a Read; 2],
    pub target: f64,
    /// Whether the step only leads from the anchor to a curve: it is rolled, with no cubic.
    pub lead: bool,
    /// The flat point at a parameter.
    pub flat: &'a dyn Fn(f64) -> Option<Vec2>,
}

/// Where Newton's steps ended: at the step's end, or on a knot line the curve goes past.
enum Sought {
    End(Stand),
    Past { up: bool, stand: Stand },
}

/// The flat about a stand, in doubles: its point, the ruling's direction and the one square to it that
/// u grows along; and the wall there.
struct About {
    at: Vec2,
    ruling: Vec2,
    across: Vec2,
    /// The stand's flat heading, and the space tangent and its turn it stands for.
    head: Vec2,
    tangent: Vec3,
    side: Vec3,
    local: Local,
}

impl About {
    fn new(local: Local, stand: &Stand) -> About {
        let [px, py] = stand.pose.point.map(Ivl::mid);
        let [cx, cy] = stand.pose.direction.map(Ivl::mid);
        let tangent = mid(stand.frame.tangent);
        let tangent = tangent * (1.0 / tangent.length());
        let side = mid(stand.frame.normal).cross(tangent);
        let head = Vec2::new(cx, cy);
        let e = mid(local.ruling());
        let (a, b) = (e.dot(tangent), e.dot(side));
        let ruling = Vec2::new(a * cx - b * cy, a * cy + b * cx);
        About {
            at: Vec2::new(px, py),
            ruling,
            across: Vec2::new(ruling.y, -ruling.x),
            head,
            tangent,
            side,
            local,
        }
    }

    /// The parameters' change toward the flat point `r` from here.
    fn toward(&self, r: Vec2) -> [f64; 2] {
        let along = r.dot(self.head);
        let across = r.y * self.head.x - r.x * self.head.y;
        let to = self.tangent * along + self.side * across;
        self.local.dual.map(|s| to.dot(mid(s)))
    }
}

impl Wall {
    /// The step of the curve asked, from `from`, kept where its box is proved; its remainder is not
    /// held against the target where that alone decides ([`Halve::Over`]) before its end is
    /// sought.
    pub(super) fn step(
        &self,
        from: &Node,
        ask: &Ask<'_>,
    ) -> Result<std::result::Result<Lift, Halve>> {
        let apex = || Halve::Unclear(DevelopFailure::AtApex);
        let [f0, f1] = ask.ends;
        let Some(mut here) = self.heading(from, f1.mid, SNAP * ask.target) else {
            return Ok(Err(apex()));
        };
        here.off = off_by(&here, f0.q, ask.piece.slack());
        let Some(start) = self.fold(&here, f0.dq) else {
            return Ok(Err(apex()));
        };
        let Some(own) = self.spans.get(here.span).copied() else {
            return Ok(Err(apex()));
        };
        let sides = [Side {
            span: own,
            shift: iv(0.0),
        }];
        let Some(tube) = self.tube(&here, &sides, &start, ask, 0.0, None) else {
            return Ok(Err(apex()));
        };
        let [t0, t1] = ask.t;
        let h = t1 - t0;
        let rates @ [c1, ..] = ask.piece.rates();
        let c1 = c1 * FRAME;
        // The bounds of the fourth derivative over the box, on the one piece.
        let fourth = |tube: &Tube| {
            let bends = self
                .partials(own, tube.uv[0], tube.uv[1], 4)
                .as_ref()
                .and_then(bends);
            let [k0, k1, k2] = bends.unwrap_or([f64::INFINITY; 3]);
            let g = [
                1.0,
                k0,
                (k1 * k1 + k0 * k0 * k0 * k0).sqrt(),
                // √10, rounded up.
                k2 + k0 * k0 * k0 + 3.162_277_660_168_4 * k0 * k1,
            ];
            let by_four = hermite::remainder(h, hermite::fourth(rates, g.map(|g| g * FRAME)));
            by_four.min(0.25 * h * h * tube.second)
        };
        let mut remainder = if ask.lead { 0.0 } else { fourth(&tube) };
        if !(remainder <= ask.target) {
            return Ok(Err(Halve::Over(remainder)));
        }
        let stand = match self.seek(&here, own, ask)? {
            Some(Sought::End(stand)) => stand,
            Some(Sought::Past { up, stand }) => {
                return Ok(Err(self.past(&here, up, &stand, ask)));
            }
            None => return Ok(Err(apex())),
        };
        let [u, v, _] = stand.ctrl;
        let mut end = Node {
            uv: [u, v],
            stand,
            ..here.clone()
        };
        let Some(kink) = self.fold_at(end.span, end.uv) else {
            return Ok(Err(apex()));
        };
        end.stand.slack += kink;
        end.off = off_by(&end, f1.q, ask.piece.slack());
        // The box again, about the end too.
        let room = end.off + 0.01 * ask.target;
        let hold = Some((end.uv, room));
        let Some(mut tube) = self.tube(&here, &sides, &start, ask, 0.0, hold) else {
            return Ok(Err(apex()));
        };
        if !ask.lead {
            remainder = fourth(&tube);
        }
        // What reaches over the ends of the piece.
        let mut chord = 0.0;
        let [lo, hi] = own.u;
        let steady = tube.rates[0].lo > 0.0 || tube.rates[0].hi < 0.0;
        let far = [(lo - tube.uv[0].lo, false), (tube.uv[0].hi - hi, true)];
        let over: Vec<(f64, bool)> = far.into_iter().filter(|(by, _)| !(*by <= 0.0)).collect();
        let ends_only: Vec<(f64, bool)> = over
            .iter()
            .copied()
            .filter(|&(_, up)| self.beside(here.span, up).is_none())
            .collect();
        for &(by, _) in &ends_only {
            // A steady step reaches past only by its ends' own errors, which are counted.
            let stretch = tube.over.iter().map(|l| size(l.su)).fold(0.0, f64::max);
            if !(steady || by * stretch <= ask.target / 3.0) {
                return Ok(Err(Halve::Unclear(DevelopFailure::OffSurface { t: ask.t })));
            }
        }
        let onto: Vec<bool> = over
            .iter()
            .map(|&(_, up)| up)
            .filter(|&up| self.beside(here.span, up).is_some())
            .collect();
        // A steady step lies past a line only at its ends; where that says too little, both pieces are read.
        let spilt = steady.then(|| {
            let each = onto.iter();
            let each = each.map(|&up| self.spill(&here, &end, up, &tube, [h, c1]));
            each.sum::<Option<f64>>()
        });
        let spilt = spilt
            .flatten()
            .filter(|more| remainder + more <= ask.target);
        if let Some(more) = spilt {
            remainder += more;
            chord += more;
        } else if let Some((&up, rest)) = onto.split_first() {
            let beside = self.beside(here.span, up);
            let kink = self.kink(here.span, up, tube.uv[1]);
            let (Some((_, beside, _)), Some(kink), true) = (beside, kink, rest.is_empty()) else {
                return Ok(Err(apex()));
            };
            let [own] = sides;
            let both = self.tube(&here, &[own, beside], &start, ask, kink * c1, hold);
            let Some(both) = both else {
                return Ok(Err(apex()));
            };
            // On these two pieces only.
            let [blo, bhi] = beside.span.u;
            let there = both.uv[0] + beside.shift;
            let inside = if up {
                both.uv[0].lo >= lo && there.hi <= bhi
            } else {
                both.uv[0].hi <= hi && there.lo >= blo
            };
            if !inside {
                return Ok(Err(apex()));
            }
            let more = 2.0 * h * kink * c1;
            remainder = 0.25 * h * h * both.second + more;
            chord += more;
            tube = both;
        }
        chord += 0.125 * h * h * tube.second;
        let Some((twist, wide)) = one_to_one(&tube) else {
            return Ok(Err(apex()));
        };
        end.shift = (here.shift + here.twist * h * c1 + twist * wide) * (1.0 + ROUNDING);
        end.twist = (here.twist + twist) * (1.0 + ROUNDING);
        end.off += (end.shift - here.shift) * (1.0 + ROUNDING);
        end.bend = tube.over.iter().map(bend).fold(0.0, f64::max);
        let turned = self.at(here.span, here.uv).zip(self.at(end.span, end.uv));
        let Some((a, b)) = turned else {
            return Ok(Err(apex()));
        };
        let (a, b) = (
            About::new(a, &here.stand).ruling,
            About::new(b, &end.stand).ruling,
        );
        end.lean = here.lean + det::atan2(a.x * b.y - a.y * b.x, a.dot(b));
        if !(end.lean.abs() < PI) {
            return Ok(Err(Halve::Unclear(DevelopFailure::BehindApexCut)));
        }
        let Some(last) = self.fold(&end, f1.dq) else {
            return Ok(Err(apex()));
        };
        if !(end.off <= room) {
            return Ok(Err(Halve::Over(end.off)));
        }
        if !(remainder <= ask.target) {
            return Ok(Err(Halve::Over(remainder)));
        }
        Ok(Ok(Lift {
            remainder,
            chord,
            bend: end.bend * FRAME,
            start,
            end: last,
            node: end,
        }))
    }

    /// `from`, on the span the curve goes on along: over the knot line it stands on where the flat
    /// point `to` lies past the line's ruling by more than `snap`.
    fn heading(&self, from: &Node, to: Vec2, snap: f64) -> Option<Node> {
        let mut node = from.clone();
        let here = About::new(self.at(node.span, node.uv)?, &node.stand);
        let past = (to - here.at).dot(here.across);
        let [lo, hi] = self.spans.get(node.span)?.u;
        let [u, v] = node.uv;
        let up = past > 0.0;
        if !(past.abs() > snap && if up { u == hi } else { u == lo }) {
            return Some(node);
        }
        if let Some((span, beside, turn)) = self.beside(node.span, up) {
            let [lo, hi] = beside.span.u;
            node.span = span;
            node.turns += turn;
            node.uv = [if up { lo } else { hi }, v];
            node.stand.ctrl = [node.uv[0], v, 1.0];
        }
        Some(node)
    }

    /// Where the step from `here` stays (module docs), on the pieces `sides`, the first its own. The rate
    /// may turn by `jump` between them; `hold` is a place, and what it is off by, to keep in the box.
    fn tube(
        &self,
        here: &Node,
        sides: &[Side],
        start: &Folded,
        ask: &Ask<'_>,
        jump: f64,
        hold: Option<([f64; 2], f64)>,
    ) -> Option<Tube> {
        let [t0, t1] = ask.t;
        let whole = Ivl::new(0.0, (iv(t1) - iv(t0)).hi);
        let [_, c2, ..] = ask.piece.rates();
        let c2 = c2 * FRAME;
        let rate = ball(start.d, start.d_rad + jump);
        let over = |uv: [Ivl; 2]| -> Option<Vec<Local>> {
            let [u, v] = uv;
            let on = sides.iter().map(|s| self.local(s.span, u + s.shift, v));
            on.collect()
        };
        // One place's box, out by `off` along the wall.
        let place = |[u, v]: [f64; 2], off: f64, over: &[Local]| {
            let reach = over.iter().map(Local::reach);
            let [a, b] = reach.fold([0.0_f64; 2], |[a, b], [c, d]| [a.max(c), b.max(d)]);
            [iv(u) + within(off * a), iv(v) + within(off * b)]
        };
        // The next boxes from those of the parameters and of the rate.
        let next = |over: &[Local], d: V3<Ivl>| {
            let mut second = 0.0_f64;
            let mut more: Option<(V3<Ivl>, [Ivl; 2])> = None;
            for local in over {
                let w = local.rates(d);
                let normal = local.form(w);
                second = second.max(c2 + normal.mag());
                let bent = v_add(v_scale(local.n, normal), cube(c2));
                more = Some(match more {
                    None => (bent, w),
                    Some((b, [x, y])) => (v_hull(b, bent), [x.hull(w[0]), y.hull(w[1])]),
                });
            }
            let (bent, w) = more?;
            let d = v_add(rate, v_scale(bent, whole));
            let [u, v] = place(here.uv, here.off, over);
            let mut uv = [u + whole * w[0], v + whole * w[1]];
            if let Some((at, off)) = hold {
                let [a, b] = place(at, off, over);
                uv = [uv[0].hull(a), uv[1].hull(b)];
            }
            Some((uv, d, second * (1.0 + ROUNDING)))
        };
        let first = over(here.uv.map(iv))?;
        let (uv, d, _) = next(&first, rate)?;
        let (mut uv, mut d) = (uv.map(wider), wider3(d));
        for _ in 0..BOXES {
            let on = over(uv)?;
            let (new_uv, new_d, second) = next(&on, d)?;
            let held = holds(uv[0], new_uv[0]) && holds(uv[1], new_uv[1]) && holds3(d, new_d);
            if held {
                let rates = on.first()?.rates(new_d);
                return second.is_finite().then_some(Tube {
                    uv: new_uv,
                    rates,
                    second,
                    over: on,
                });
            }
            (uv, d) = (new_uv.map(wider), wider3(new_d));
        }
        None
    }

    /// The stand at the step's end, or on the knot line the curve goes past before; `None` where
    /// the steps don't get there.
    fn seek(&self, here: &Node, own: Span, ask: &Ask<'_>) -> Result<Option<Sought>> {
        let [_, to] = ask.ends;
        let [lo, hi] = own.u;
        // No nearer than its own numbers are to be told apart.
        let near = NEAR * ask.target + ROUNDING * to.mid.length();
        let snap = SNAP * ask.target;
        // What a carried stand is known to, its direction over the size of the wall, and that beyond the
        // start's own.
        let sum = |x: [Ivl; 2]| x.map(half_width).into_iter().sum::<f64>();
        let known = |s: &Stand| sum(s.pose.point) + self.size * sum(s.pose.direction);
        let grown = |s: &Stand| known(s) - known(&here.stand);
        // The halvings a stand is carried with, and what one fewer left it known to.
        let (mut level, mut before) = (0_u32, f64::INFINITY);
        let mut stand = here.stand;
        for _ in 0..SEEKS {
            let [u, v, _] = stand.ctrl;
            let Some(local) = self.local(own, iv(u), iv(v)) else {
                return Ok(None);
            };
            let speed = mid(local.su).length();
            let about = About::new(local, &stand);
            let r = to.mid - about.at;
            let (past, along) = (r.dot(about.across), r.dot(about.ruling));
            let top = u == hi && past >= -snap;
            let bottom = u == lo && past <= snap;
            let [mut du, mut dv] = about.toward(r);
            let mut there = r.length() <= near;
            let mut gone = None;
            if top || bottom {
                (du, dv) = (0.0, along / mid(local.sv).length());
                there = along.abs() <= near;
                let up = top && (past > 0.0 || !bottom);
                gone = ((if up { past } else { -past }) > snap).then_some(up);
            }
            let mut next = (u + du).clamp(lo, hi);
            if (hi - next) * speed <= snap {
                next = hi;
            } else if (next - lo) * speed <= snap {
                next = lo;
            }
            if !(next + v + dv).is_finite() {
                return Ok(None);
            }
            // No nearer in doubles: what is left is counted.
            let still = next == u && v + dv == v;
            if !there && still && !(r.length() <= snap) {
                return Ok(None);
            }
            let mut ctrl = [next, v + dv, 1.0];
            if there || still {
                let wide = grown(&stand);
                let finer = level < LEVELS && wide > ROOM * ask.target && wide < 0.5 * before;
                if !finer {
                    return Ok(Some(match gone {
                        Some(up) => Sought::Past { up, stand },
                        None => Sought::End(stand),
                    }));
                }
                (level, before, ctrl) = (level + 1, wide, stand.ctrl);
            }
            stand = loop {
                let room = ROOM * ask.target;
                let join = Join::Connect { level: Some(level) };
                let carried = carry(ask.k, &self.flat, 0.0, &here.stand, ctrl, room, join);
                match carried.and_then(Carry::joined) {
                    Ok(carried) => break carried.stand,
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) if level < LEVELS => level += 1,
                    Err(_) => return Ok(None),
                }
            };
        }
        Ok(None)
    }

    /// The step runs past the ruling at the end `up` of its span, where `stand` is: it is cut there, or
    /// has left the wall.
    fn past(&self, here: &Node, up: bool, stand: &Stand, ask: &Ask<'_>) -> Halve {
        let off = Halve::Unclear(DevelopFailure::OffSurface { t: ask.t });
        if self.beside(here.span, up).is_none() {
            return off;
        }
        let [u, v, _] = stand.ctrl;
        let Some(local) = self.at(here.span, [u, v]) else {
            return off;
        };
        let about = About::new(local, stand);
        let way = if up { 1.0 } else { -1.0 };
        let past = |t: f64| (ask.flat)(t).map(|q| way * (q - about.at).dot(about.across));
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

    /// What a steady step from `here` to `end` adds by the stretch at its ends that may lie past the knot
    /// line at the end `up` of its span (module docs), of length `h` and with rates at most `c1`.
    fn spill(
        &self,
        here: &Node,
        end: &Node,
        up: bool,
        tube: &Tube,
        [h, c1]: [f64; 2],
    ) -> Option<f64> {
        let own = tube.over.first()?;
        let (_, beside, _) = self.beside(here.span, up)?;
        let [reach, _] = own.reach();
        let pad = (here.off + end.off) * reach;
        let time = (pad / tube.rates[0].mig()).min(h);
        let edge = if up {
            beside.span.u[0]
        } else {
            beside.span.u[1]
        };
        let there = self.local(beside.span, iv(edge) + within(pad), tube.uv[1])?;
        let jump = (bend(own) + bend(&there)) * c1 * c1;
        let kink = self.kink(here.span, up, tube.uv[1])?;
        let more = jump * time * time + 4.0 / 27.0 * h * jump * time + 2.0 * h * kink * c1;
        Some(more * (1.0 + ROUNDING))
    }
}

/// How far the rolled point that the flat point `q` stands for may lie from `node`'s, with what `q` is
/// read within.
fn off_by(node: &Node, q: [Ivl; 2], slack: f64) -> f64 {
    let [px, py] = node.stand.pose.point;
    let [x, y] = q;
    let apart = ((x - px).square() + (y - py).square()).sqrt().hi;
    (apart + node.shift + slack) * FRAME
}

/// At most the norm of the second fundamental form.
fn bend(local: &Local) -> f64 {
    let ([l, m, n], [a, b]) = (local.form, local.reach());
    (l.mag() * a * a + 2.0 * m.mag() * a * b + n.mag() * b * b) * (1.0 + ROUNDING)
}

/// Whether the flat map of the step's box is one-to-one (module docs): then what the wall's `K` turns a
/// frame by at most round any loop in the box, and how wide the box is on the wall.
fn one_to_one(tube: &Tube) -> Option<(f64, f64)> {
    let [wu, wv] = tube.uv.map(|x| (iv(x.hi) - iv(x.lo)).hi);
    let hull = |f: &dyn Fn(&Local) -> Ivl| tube.over.iter().map(f).reduce(Ivl::hull);
    let across = |l: &Local| cross(l.ruling(), l.n);
    let ua = hull(&|l| dot(l.su, across(l)))?;
    let ue = hull(&|l| dot(l.su, l.ruling()))?;
    let ve = hull(&|l| dot(l.sv, l.sv).sqrt())?;
    let turn = hull(&|l| dot(l.suv, across(l)) / dot(l.sv, l.sv).sqrt())?;
    let turn = (iv(turn.mag()) * iv(wu)).hi;
    if !(turn < 1.0) {
        return None;
    }
    let (s, c) = (within(turn), Ivl::new(1.0 - 0.5 * turn * turn, 1.0));
    let det = (ua * c - ue * s) * (ve * c) + ve * s * (ua * s + ue * c);
    let most = |f: &dyn Fn(&Local) -> f64| tube.over.iter().map(f).fold(0.0, f64::max);
    let area = most(&|l| l.area.hi) * wu * wv;
    let twist = most(&Local::gauss) * area * (1.0 + ROUNDING);
    let wide = most(&|l| size(l.su)) * wu + most(&|l| size(l.sv)) * wv;
    (det.lo > 0.0 && twist < 0.5).then_some((twist, wide * (1.0 + ROUNDING)))
}

/// A function of the parameters with its partials to order 2, enclosed: the value, those by u and v, by uu,
/// uv and vv.
#[derive(Clone, Copy)]
struct Jet([Ivl; 6]);

impl Jet {
    fn plus(self, o: Jet) -> Jet {
        let ([a, b, c, d, e, f], [p, q, r, s, t, u]) = (self.0, o.0);
        Jet([a + p, b + q, c + r, d + s, e + t, f + u])
    }

    fn minus(self, o: Jet) -> Jet {
        self.plus(Jet(o.0.map(|x| iv(0.0) - x)))
    }

    fn times(self, o: Jet) -> Jet {
        let ([a, au, av, auu, auv, avv], [b, bu, bv, buu, buv, bvv]) = (self.0, o.0);
        let two = iv(2.0);
        Jet([
            a * b,
            au * b + a * bu,
            av * b + a * bv,
            auu * b + two * au * bu + a * buu,
            auv * b + au * bv + av * bu + a * buv,
            avv * b + two * av * bv + a * bvv,
        ])
    }

    /// `1/√self`, for a value above 0.
    fn inverse_root(self) -> Jet {
        let [a, au, av, auu, auv, avv] = self.0;
        let r = iv(1.0) / a.sqrt();
        let first = iv(-0.5) * r / a;
        let second = iv(0.75) * r / a.square();
        Jet([
            r,
            first * au,
            first * av,
            first * auu + second * au.square(),
            first * auv + second * au * av,
            first * avv + second * av.square(),
        ])
    }

    /// The partial by u (`k` 0) or v, to order 1: its own second partials aren't known.
    fn by(self, k: usize) -> Jet {
        let [_, u, v, uu, uv, vv] = self.0;
        let none = Ivl::whole();
        if k == 0 {
            Jet([u, uu, uv, none, none, none])
        } else {
            Jet([v, uv, vv, none, none, none])
        }
    }
}

fn jet_dot(a: [Jet; 3], b: [Jet; 3]) -> Jet {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    ax.times(bx).plus(ay.times(by)).plus(az.times(bz))
}

fn jet_cross(a: [Jet; 3], b: [Jet; 3]) -> [Jet; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [
        ay.times(bz).minus(az.times(by)),
        az.times(bx).minus(ax.times(bz)),
        ax.times(by).minus(ay.times(bx)),
    ]
}

/// The entry `i` of a table; an unbounded one past it.
fn entry(table: &[Jet], i: usize) -> Jet {
    table.get(i).copied().unwrap_or(Jet([Ivl::whole(); 6]))
}

/// Bounds on the norms of the second fundamental form and its first two covariant derivatives over
/// a box, from the wall's partials to order 4 there (module docs). An index is 0 for u and 1 for v;
/// the symmetric tables are read by the sum of theirs.
fn bends(pd: &Partials<Ivl>) -> Option<[f64; 3]> {
    let s = |i: usize, j: usize| {
        let six = [(0, 0), (1, 0), (0, 1), (2, 0), (1, 1), (0, 2)];
        let six = six.map(|(a, b)| pd.at(i + a, j + b));
        [
            Jet(six.map(|v| v.x)),
            Jet(six.map(|v| v.y)),
            Jet(six.map(|v| v.z)),
        ]
    };
    let (su, sv) = (s(1, 0), s(0, 1));
    let second = [s(2, 0), s(1, 1), s(0, 2)];
    let w = jet_cross(su, sv);
    let w2 = jet_dot(w, w);
    if !(w2.0[0].lo > 0.0) {
        return None;
    }
    let r = w2.inverse_root();
    let n = w.map(|x| x.times(r));
    let r2 = r.times(r);
    let (e, f, g) = (jet_dot(su, su), jet_dot(su, sv), jet_dot(sv, sv));
    let form = second.map(|s| jet_dot(s, n));
    // Christoffel's symbols: of the upper index u, and of v.
    let gamma = [
        second.map(|s| {
            let (a, b) = (jet_dot(s, su), jet_dot(s, sv));
            g.times(a).minus(f.times(b)).times(r2)
        }),
        second.map(|s| {
            let (a, b) = (jet_dot(s, su), jet_dot(s, sv));
            e.times(b).minus(f.times(a)).times(r2)
        }),
    ];
    // A table's partial by the parameter `k`, less the symbols' part for each of its indices.
    let covariant = |table: &[Jet], indices: &[usize], k: usize| {
        let sum: usize = indices.iter().sum();
        let mut out = entry(table, sum).by(k);
        for &i in indices {
            for (m, symbols) in gamma.iter().enumerate() {
                let rest = sum - i + m;
                out = out.minus(entry(symbols, k + i).times(entry(table, rest)));
            }
        }
        out
    };
    let first = [
        covariant(&form, &[0, 0], 0),
        covariant(&form, &[0, 0], 1),
        covariant(&form, &[1, 1], 0),
        covariant(&form, &[1, 1], 1),
    ];
    let (du, dv) = (g.times(r2).0[0].sqrt().hi, e.times(r2).0[0].sqrt().hi);
    let sized = |x: Jet, v: usize, of: usize| {
        let duals = (0..of).map(|i| if i < v { dv } else { du });
        duals.fold(x.0[0].mag(), |a, d| a * d)
    };
    let k0: f64 = [(0, 1.0), (1, 2.0), (2, 1.0)]
        .into_iter()
        .map(|(i, n)| n * sized(entry(&form, i), i, 2))
        .sum();
    let k1: f64 = [(0, 1.0), (1, 3.0), (2, 3.0), (3, 1.0)]
        .into_iter()
        .map(|(i, n)| n * sized(entry(&first, i), i, 3))
        .sum();
    let k2: f64 = [
        ([0, 0, 0], 1.0),
        ([1, 0, 0], 3.0),
        ([1, 1, 0], 3.0),
        ([1, 1, 1], 1.0),
    ]
    .into_iter()
    .flat_map(|(i, n)| [(i, 0, n), (i, 1, n)])
    .map(|(i, l, n)| {
        let v: usize = i.iter().sum::<usize>() + l;
        n * sized(covariant(&first, &i, l), v, 4)
    })
    .sum();
    let out = [k0, k1, k2].map(|k| k * (1.0 + ROUNDING));
    out.into_iter().all(f64::is_finite).then_some(out)
}
