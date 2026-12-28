//! A constant convex round along the rim of a wall pushed straight out of a plane cap (an
//! extruded spline's side), past the tips where the wall bends tighter than the ball
//! (tangency-labs/solidcraft#37583). No ball rolls round such a tip, so the fillet sessions
//! refuse the round there (`docs/generic-blend.md` §3.3).
//!
//! **Where the ball stands still.** Write the rim's profile P(t) in the cap's plane, m(t) its
//! unit normal into the material, and O(t) = P(t) + r m(t) the ball's contact on the cap. Past
//! a radius of curvature O folds: it runs back between two cusps, and the runs either side of
//! the fold cross at one point V = O(t1) = O(t2). There one ball touches the wall on both sides
//! of the tip, at P(t1) and P(t2), and the cap at V. The round is built up to that ball from
//! either side and never past it, so nothing folded is made.
//!
//! **Flanks.** Over a run of t between two such balls the round is
//! `(O, 0), (P, 0), (P, -r)` (point in the cap's plane, height) as the three rows of a rational
//! quadratic quarter circle: two rows the profile exactly, the row on the cap its offset, fitted
//! with a proved bound ([`fit_planar_offset_down_to`], which also proves the offset regular).
//!
//! **Tips.** Over `[t1, t2]` the patch is the same net with the row on the cap collapsed to V:
//! `(V, 0), (P, 0), (P, -r)`. It has no approximation, and is tangent to all it meets:
//! - at t1 and t2, O = V, so its section is the flank's quarter circle; there the rows'
//!   derivatives along t are P' (twice) and 0, the flank's P' (twice) and O' = (1 - r k) P':
//!   both lie along P', so the tangent planes are the same;
//! - along the wall, the derivative across is from (P, -r) to (P, 0), along the push: tangent
//!   to the wall, as the flanks are;
//! - at V, every section's tangent runs from V to (P, 0), in the cap's plane.
//!
//! In the cap's plane the patch's points are `(1 - c) P + c V`, so it is regular exactly where
//! the profile turns one way about V over the tip, `m . (V - P) > 0`. That is a polynomial in t
//! and is proved by its Bernstein coefficients ([`faces_apex`]).
//!
//! It is no ball's. Its section at t is a quarter of an ellipse about the centre `(V, -r)` of the
//! ball that touches both sides, with semi-axes r and |P - V|, so it is furthest from that ball on
//! the wall, by `| |P - V| - r |` (`docs/generic-blend.md` §3.3 gives it in the bend's shape).
//!
//! **Ends.** The rim ends on planes square to the cap, at any angle to the rim. The profile is
//! carried on past its ends with its tangent and curvature, tips there included (a crest the
//! end cuts off), and the round is what those planes leave of it. A plane's section crosses
//! flanks and tips, each once ([`EndCut`]): it is solved along the quarter circle and held as a
//! cubic Hermite spline in that plane, one for each face it crosses.
//!
//! **What is proved.** A flank's net is kept with its definition, the ball rolling between the
//! cap and the wall, and proved against it ([`flank`]); an end's section and the ball's room
//! beside the rest of the wall are proved over their whole spans ([`proof`]).
//!
//! A rim with no such tip is one flank. `None` for anything else: tips whose balls pass
//! each other, ends whose sections meet, an offset the fit cannot prove.
//!
//! Not upstream. No recursion. No deviations (no upstream counterpart).

use super::{add, cross, dot, exceeds, norm, scale, sub, unit, V3};
use crate::eval::{Curve, Surface};
use crate::math::{det, Point2};
use crate::nurbs::planar_offset::{
    bezier_pieces, elevate_points, fit_planar_offset_down_to, nearest_on_pieces, profile_on_knots,
    PlanarSpline, ProfilePiece, LEAST_PROVED_SPEED,
};

mod flank;
mod proof;

pub use flank::{keep_flank, Flank};
pub use proof::Watch;
use proof::{clear_of_the_wall, Cut, Node, Way};

/// The relative tolerance the faces are recognised within (rounding of their control points).
const SHAPE_REL: f64 = 1.0e-9;

/// The share of the body's tolerance the offset fit and an end's section may each take.
const FIT_SHARE: f64 = 0.09;

/// An angle of an end's section this near another makes no span of its own.
const LEAST_ANGLE: f64 = 1.0e-6;

/// The least speed, against the profile's, a flank's contact on the cap may slow to: beside a
/// tip only just tighter than the ball it is nearly at the fold.
const LEAST_SPEED: f64 = LEAST_PROVED_SPEED;

/// The samples per polynomial piece the folds and their crossings are looked for at.
const SAMPLES: usize = 24;

/// What proving one cubic of an end's section costs, in distances ([`Watch::spend`]).
const CUBIC_WORK: usize = 1 << 14;

/// The most samples a rim may take (a rim of more pieces is not built here).
const MAX_SAMPLES: usize = 8192;

/// The Newton steps of a crossing or a section's point.
const NEWTON: usize = 40;

/// The most spans an end's section may take.
const MAX_SECTION_SPANS: usize = 256;

/// How many times a polynomial is halved while its sign is not proved.
const MAX_SIGN_SPLITS: usize = 8;

/// A rim to round.
pub struct WallRim<'a> {
    /// The cap: a plane, and whether its outward normal is its natural one.
    pub cap: &'a Surface,
    /// See `cap`.
    pub cap_outward: bool,
    /// The wall as a net.
    pub wall: &'a Surface,
    /// The rim's vertices, the way its edge runs.
    pub ends: [V3; 2],
    /// Whether the cap's loop runs the edge's way.
    pub cap_along: bool,
    /// The planes the rim ends on, at its start and end.
    pub end_planes: [&'a Surface; 2],
    /// The round's radius.
    pub radius: f64,
    /// The body's tolerance.
    pub tolerance: f64,
}

/// An edge the round makes.
#[derive(Clone, Debug)]
pub struct NewEdge {
    /// The curve.
    pub curve: Curve,
    /// Its interval.
    pub interval: [f64; 2],
    /// Its ends, among [`WallRound::vertices`].
    pub vertices: [usize; 2],
}

/// A use of a [`NewEdge`] in a face the round makes.
#[derive(Clone, Copy, Debug)]
pub struct NewUse {
    /// The edge, among [`WallRound::edges`].
    pub edge: usize,
    /// Whether the loop runs its way.
    pub forward: bool,
    /// The (u, v) line it runs along, at its interval's ends; `None` for an end's section,
    /// which is no such line.
    pub line: Option<[[f64; 2]; 2]>,
}

/// One face of the round: a flank or a tip's patch. Its u runs from 0 on the cap to 1 on the
/// wall, its v is t.
#[derive(Clone, Debug)]
pub struct Piece {
    /// The net.
    pub net: Surface,
    /// Its (u, v) box.
    pub domain: [[f64; 2]; 2],
    /// Whether the net's natural normal points out of the material.
    pub forward: bool,
    /// Its loop, counter-clockwise in (u, v).
    pub uses: Vec<NewUse>,
    /// A flank's definition; `None` for a tip's patch, which its net alone defines.
    pub flank: Option<Flank>,
}

impl Piece {
    /// Whether it is a tip's patch.
    #[must_use]
    pub const fn tip(&self) -> bool {
        self.flank.is_none()
    }
}

/// A rim's round.
#[derive(Clone, Debug)]
pub struct WallRound {
    /// The new vertices.
    pub vertices: Vec<V3>,
    /// The new edges.
    pub edges: Vec<NewEdge>,
    /// The faces.
    pub pieces: Vec<Piece>,
    /// The contact on the cap, along t: edges.
    pub on_cap: Vec<usize>,
    /// The contact on the wall, along t: edges.
    pub on_wall: Vec<usize>,
    /// The sections at the round's start and end (in t), each from the cap to the wall: edges.
    pub ends: [Vec<usize>; 2],
    /// Each section's vertices on the cap and on the wall.
    pub end_vertices: [[usize; 2]; 2],
    /// Where the round runs on past an end: the rim carried on there, and its interval.
    pub run_ons: Vec<(Curve, [f64; 2])>,
    /// The round runs against the rim's edge (its t against the edge's way).
    pub reversed: bool,
}

/// The cap's plane as a frame: a point, two unit axes and the unit normal out of the material.
struct Frame2 {
    o: V3,
    ex: V3,
    ey: V3,
    n: V3,
}

impl Frame2 {
    fn to2(&self, p: V3) -> Point2 {
        let d = sub(p, self.o);
        Point2::new(dot(d, self.ex), dot(d, self.ey))
    }
    fn at(&self, p: Point2, h: f64) -> V3 {
        add(
            add(self.o, scale(self.n, h)),
            add(scale(self.ex, p.x), scale(self.ey, p.y)),
        )
    }
    fn dir2(&self, d: V3) -> Point2 {
        Point2::new(dot(d, self.ex), dot(d, self.ey))
    }
}

/// A plane's origin and its two axes.
fn plane_axes(s: &Surface) -> Option<(V3, V3, V3)> {
    match s {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => Some((*origin, *u_axis, *v_axis)),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => Some((*origin, sub(*u_point, *origin), sub(*v_point, *origin))),
        _ => None,
    }
}

fn dot2(a: Point2, b: Point2) -> f64 {
    a.x * b.x + a.y * b.y
}

fn cross2(a: Point2, b: Point2) -> f64 {
    a.x * b.y - a.y * b.x
}

fn along2(a: Point2, d: Point2, s: f64) -> Point2 {
    Point2::new(a.x + s * d.x, a.y + s * d.y)
}

/// The control rows of a net that is linear one way (two rows), a polynomial the other: the
/// two rows, the other way's knots.
fn linear_rows(s: &Surface) -> Option<([Vec<V3>; 2], Vec<f64>)> {
    let (u_knots, v_knots, points): (&Vec<f64>, &Vec<f64>, Vec<Vec<V3>>) = match s {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (u_knots, v_knots, points.clone()),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => {
            let w0 = homogeneous.first()?.first()?[3];
            let mut points = Vec::new();
            for row in homogeneous {
                let mut out = Vec::new();
                for h in row {
                    // one weight all over: a polynomial
                    if exceeds((h[3] - w0).abs(), SHAPE_REL * w0.abs()) || h[3] == 0.0 {
                        return None;
                    }
                    out.push([h[0] / h[3], h[1] / h[3], h[2] / h[3]]);
                }
                points.push(out);
            }
            (u_knots, v_knots, points)
        }
        _ => return None,
    };
    let (nu, nv) = (points.len(), points.first()?.len());
    let linear = |knots: &[f64], n: usize| n == 2 && knots.len() == 4;
    if linear(v_knots, nv) && !linear(u_knots, nu) {
        let row = |j: usize| {
            points
                .iter()
                .map(|r| r.get(j).copied())
                .collect::<Option<Vec<V3>>>()
        };
        Some(([row(0)?, row(1)?], u_knots.clone()))
    } else if linear(u_knots, nu) && !linear(v_knots, nv) {
        let mut rows = points.into_iter();
        Some(([rows.next()?, rows.next()?], v_knots.clone()))
    } else {
        None
    }
}

/// The profile's point, first and second derivative.
type Jet = [Point2; 3];

/// The point of a Bezier at u and its derivatives in u, by de Casteljau.
fn bezier_jet(c: &[Point2], u: f64) -> Option<Jet> {
    #[allow(clippy::cast_precision_loss)]
    let p = c.len().checked_sub(1)? as f64;
    let step = |c: &[Point2]| -> Vec<Point2> {
        c.iter()
            .zip(c.iter().skip(1))
            .map(|(a, b)| Point2::new(a.x + u * (b.x - a.x), a.y + u * (b.y - a.y)))
            .collect()
    };
    let mut row = c.to_vec();
    let (mut d1, mut d2) = (Point2::new(0.0, 0.0), Point2::new(0.0, 0.0));
    while row.len() > 1 {
        if let [a, b, e] = row[..] {
            d2 = Point2::new(
                p * (p - 1.0) * (e.x - 2.0 * b.x + a.x),
                p * (p - 1.0) * (e.y - 2.0 * b.y + a.y),
            );
        }
        if let [a, b] = row[..] {
            d1 = Point2::new(p * (b.x - a.x), p * (b.y - a.y));
        }
        row = step(&row);
    }
    Some([*row.first()?, d1, d2])
}

/// The rim's profile: its pieces, carried on at both ends with their tangent and curvature,
/// and which side the material is on (`side` +1: to the left of increasing t).
struct Profile {
    pieces: Vec<ProfilePiece>,
    side: f64,
    /// The rim's own run of t.
    run: [f64; 2],
}

/// What the ball does at a t.
#[derive(Clone, Copy)]
struct Station {
    p: Point2,
    d: Point2,
    m: Point2,
    /// The curvature toward the material's side.
    k: f64,
}

impl Profile {
    fn piece(&self, t: f64) -> Option<&ProfilePiece> {
        self.pieces
            .iter()
            .find(|c| t <= c.b)
            .or_else(|| self.pieces.last())
    }

    /// The place of the piece [`Profile::piece`] gives.
    fn piece_at(&self, t: f64) -> Option<usize> {
        let last = self.pieces.len().checked_sub(1)?;
        Some(self.pieces.iter().position(|c| t <= c.b).unwrap_or(last))
    }

    fn station(&self, t: f64) -> Option<Station> {
        let c = self.piece(t)?;
        let h = c.b - c.a;
        let [p, d, dd] = bezier_jet(&c.cps, (t - c.a) / h)?;
        let (d, dd) = (
            Point2::new(d.x / h, d.y / h),
            Point2::new(dd.x / (h * h), dd.y / (h * h)),
        );
        let l = dot2(d, d).sqrt();
        if !exceeds(l, 0.0) || !l.is_finite() {
            return None;
        }
        Some(Station {
            p,
            d,
            m: Point2::new(-self.side * d.y / l, self.side * d.x / l),
            k: self.side * cross2(d, dd) / (l * l * l),
        })
    }

    /// The pieces between `a` and `b`, cut there.
    fn between(&self, a: f64, b: f64) -> Option<Vec<ProfilePiece>> {
        between(&self.pieces, a, b)
    }
}

/// The polynomials of `pieces` between `a` and `b`, cut there.
pub(super) fn between(pieces: &[ProfilePiece], a: f64, b: f64) -> Option<Vec<ProfilePiece>> {
    let mut out = Vec::new();
    for c in pieces.iter().filter(|c| c.b > a && c.a < b) {
        let (s, e) = (c.a.max(a), c.b.min(b));
        // a sliver of a piece (its end a rounding from the cut) joins its neighbour's end
        if e - s <= 1.0e-12 * (b - a) {
            continue;
        }
        out.push(ProfilePiece {
            a: s,
            b: e,
            cps: recut(c, s, e)?,
        });
    }
    // the cuts themselves, exactly
    out.first_mut()?.a = a;
    out.last_mut()?.b = b;
    Some(out)
}

/// The spline of `pieces` on the full `knots` of `degree`, over `[a, b]` alone (exact).
fn trimmed(
    pieces: &[ProfilePiece],
    degree: usize,
    knots: &[f64],
    [a, b]: [f64; 2],
) -> Option<PlanarSpline> {
    let cut = between(pieces, a, b)?;
    let mut own = vec![a; degree + 1];
    // the knots of the pieces kept: a break a rounding from the cut is not one
    let kept = |k: f64| cut.iter().skip(1).any(|c| c.a == k);
    own.extend(knots.iter().copied().filter(|&k| kept(k)));
    own.extend(vec![b; degree + 1]);
    profile_on_knots(&cut, degree, &own)
}

/// The control points of `c`'s polynomial over `[s, e]`: its blossoms there.
fn recut(c: &ProfilePiece, s: f64, e: f64) -> Option<Vec<Point2>> {
    let p = c.cps.len().checked_sub(1)?;
    let h = c.b - c.a;
    let (u0, u1) = ((s - c.a) / h, (e - c.a) / h);
    (0..=p)
        .map(|i| {
            let mut row = c.cps.clone();
            for j in 0..p {
                let u = if j < p - i { u0 } else { u1 };
                row = row
                    .iter()
                    .zip(row.iter().skip(1))
                    .map(|(a, b)| Point2::new(a.x + u * (b.x - a.x), a.y + u * (b.y - a.y)))
                    .collect();
            }
            row.first().copied()
        })
        .collect()
}

/// The profile past `t` on `[a, b]` (one of which is `t`) with the jet it has there: a
/// parabola, raised to `degree`.
fn carried_on(jet: Jet, t: f64, a: f64, b: f64, degree: usize) -> ProfilePiece {
    let [p, d, dd] = jet;
    let h = b - a;
    let at = |s: f64| along2(along2(p, d, s - t), dd, 0.5 * (s - t) * (s - t));
    let (q0, q2) = (at(a), at(b));
    // the middle point of a quadratic Bezier: its start plus half its first derivative
    let d0 = along2(d, dd, a - t);
    let q1 = along2(q0, d0, 0.5 * h);
    ProfilePiece {
        a,
        b,
        cps: elevate_points(&[q0, q1, q2], degree),
    }
}

/// What the round is over a span of t.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// The ball rolls.
    Flank,
    /// The ball does not go round this tip: its contact on the cap stands here.
    Tip(Point2),
    /// A fold whose sides do not cross: no round here.
    Bad,
}

/// A span of t and what the round is there.
#[derive(Clone, Copy, Debug)]
struct Span {
    a: f64,
    b: f64,
    kind: Kind,
}

/// The spans of `prof` for a ball of `r`: flanks, and a tip where the contact on the cap folds.
fn spans(watch: &Watch<'_>, prof: &Profile, r: f64, tol: f64) -> Option<Vec<Span>> {
    let (first, last) = (prof.pieces.first()?.a, prof.pieces.last()?.b);
    if prof.pieces.len() * SAMPLES > MAX_SAMPLES {
        return None;
    }
    let mut at: Vec<(f64, Point2, f64)> = Vec::new();
    let mut push = |t: f64| -> Option<()> {
        let s = prof.station(t)?;
        at.push((t, along2(s.p, s.m, r), 1.0 - r * s.k));
        Some(())
    };
    for c in &prof.pieces {
        // the rim carried on is one long piece
        let n = if c.a < prof.run[0] || c.b > prof.run[1] {
            8 * SAMPLES
        } else {
            SAMPLES
        };
        for i in 0..n {
            #[allow(clippy::cast_precision_loss)]
            push(c.a + (c.b - c.a) * i as f64 / n as f64)?;
        }
    }
    push(last)?;
    // the folds: runs of samples where the contact on the cap runs back
    let mut folds: Vec<[usize; 2]> = Vec::new();
    for (i, s) in at.iter().enumerate() {
        if !exceeds(s.2, 0.0) {
            match folds.last_mut() {
                Some(f) if f[1] + 1 == i => f[1] = i,
                _ => folds.push([i, i]),
            }
        }
    }
    let mut out: Vec<Span> = Vec::new();
    let mut from = first;
    for (n, f) in folds.iter().enumerate() {
        let lowest = match n.checked_sub(1).and_then(|p| folds.get(p)) {
            Some(before) => before[1] + 1,
            None => 0,
        };
        let highest = folds.get(n + 1).map_or(at.len(), |next| next[0]);
        let left = at.get(lowest..f[0])?;
        let right = at.get(f[1] + 1..highest)?;
        let cusps = [at.get(f[0])?.0, at.get(f[1])?.0];
        if let Some((t, apex)) =
            crossing(watch, prof, r, tol, [left, right], cusps).filter(|(t, _)| t[0] > from)
        {
            out.push(Span {
                a: from,
                b: t[0],
                kind: Kind::Flank,
            });
            out.push(Span {
                a: t[0],
                b: t[1],
                kind: Kind::Tip(apex),
            });
            from = t[1];
        } else {
            // no round from the last good flank's start to past the fold
            out.push(Span {
                a: from,
                b: from.max(cusps[1]),
                kind: Kind::Bad,
            });
            from = from.max(cusps[1]);
        }
    }
    out.push(Span {
        a: from,
        b: last,
        kind: Kind::Flank,
    });
    Some(out)
}

/// Where the ball touches both sides of a fold between `cusps`, the samples either side given:
/// the t's and the contact on the cap.
fn crossing(
    watch: &Watch<'_>,
    prof: &Profile,
    r: f64,
    tol: f64,
    [left, right]: [&[(f64, Point2, f64)]; 2],
    cusps: [f64; 2],
) -> Option<([f64; 2], Point2)> {
    let (mut t1, mut t2) = match first_crossing(watch, left, right) {
        Some(found) => found,
        // a fold smaller than the samples' step (or a stop, which ends this too)
        None => small_crossing(watch, prof, r, [left, right], cusps)?,
    };
    let contact = |s: &Station| along2(s.p, s.m, r);
    // Newton on O(t1) = O(t2), O' = (1 - r k) P'
    for _ in 0..NEWTON {
        let (s1, s2) = (prof.station(t1)?, prof.station(t2)?);
        let (q1, q2) = (1.0 - r * s1.k, 1.0 - r * s2.k);
        let (c1, c2) = (
            Point2::new(q1 * s1.d.x, q1 * s1.d.y),
            Point2::new(q2 * s2.d.x, q2 * s2.d.y),
        );
        let e = along2(contact(&s2), contact(&s1), -1.0);
        let det = cross2(c1, c2);
        if !exceeds(det.abs(), 0.0) {
            return None;
        }
        // c1 dt1 - c2 dt2 = e
        let (d1, d2) = (cross2(e, c2) / det, cross2(e, c1) / det);
        t1 += d1;
        t2 += d2;
        if d1.abs().max(d2.abs()) <= 1.0e-15 * (1.0 + t1.abs().max(t2.abs())) {
            break;
        }
    }
    let (o1, o2) = (contact(&prof.station(t1)?), contact(&prof.station(t2)?));
    let gap = along2(o1, o2, -1.0);
    // far under the tolerance, and well over the rounding of the contacts
    if exceeds(dot2(gap, gap).sqrt(), 1.0e-4 * tol)
        || !exceeds(cusps[0], t1)
        || !exceeds(t2, cusps[1])
        || t2 >= prof.pieces.last()?.b
    {
        return None;
    }
    let apex = Point2::new(0.5 * (o1.x + o2.x), 0.5 * (o1.y + o2.y));
    Some(([t1, t2], apex))
}

/// [`first_crossing`] of a fold too small for the samples it was found with: its cusps halved
/// down to between them, and each side sampled afresh out to a few times its width (the sides
/// of a small fold cross at about 1.7 times it).
fn small_crossing(
    watch: &Watch<'_>,
    prof: &Profile,
    r: f64,
    [left, right]: [&[(f64, Point2, f64)]; 2],
    cusps: [f64; 2],
) -> Option<(f64, f64)> {
    const STEPS: u32 = 128;
    watch.go_on()?;
    let sample = |t: f64| {
        let s = prof.station(t)?;
        Some((t, along2(s.p, s.m, r), 1.0 - r * s.k))
    };
    let cusp = |mut rolls: f64, mut folds: f64| -> Option<f64> {
        for _ in 0..NEWTON {
            let m = 0.5 * (rolls + folds);
            if exceeds(sample(m)?.2, 0.0) {
                rolls = m;
            } else {
                folds = m;
            }
        }
        Some(rolls)
    };
    let (a, b) = (left.last()?.0, right.first()?.0);
    let (c1, c2) = (cusp(a, cusps[0])?, cusp(b, cusps[1])?);
    let reach = 3.0 * (c2 - c1);
    let side = |from: f64, to: f64| {
        (0..=STEPS)
            .map(|i| sample(from + (to - from) * f64::from(i) / f64::from(STEPS)))
            .collect::<Option<Vec<_>>>()
    };
    let lowest = left.first()?.0.max(c1 - reach);
    let highest = right.last()?.0.min(c2 + reach);
    first_crossing(watch, &side(lowest, c1)?, &side(c2, highest)?)
}

/// Where the samples of a fold's left side (walked back from the fold) first meet those of its
/// right side (walked on from it): the t's at the crossing of their chords. `None` too once
/// `watch` stops.
fn first_crossing(
    watch: &Watch<'_>,
    left: &[(f64, Point2, f64)],
    right: &[(f64, Point2, f64)],
) -> Option<(f64, f64)> {
    for (c, d) in right.iter().zip(right.iter().skip(1)) {
        watch.spend(left.len())?;
        for (b, a) in left.iter().rev().zip(left.iter().rev().skip(1)) {
            let (ab, cd) = (along2(b.1, a.1, -1.0), along2(d.1, c.1, -1.0));
            let ac = along2(c.1, a.1, -1.0);
            let den = cross2(ab, cd);
            if den == 0.0 {
                continue;
            }
            let (s, t) = (cross2(ac, cd) / den, cross2(ac, ab) / den);
            if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t) {
                return Some((a.0 + s * (b.0 - a.0), c.0 + t * (d.0 - c.0)));
            }
        }
    }
    None
}

/// Whether the profile's `pieces` turn one way about `apex`, the material's: `side P' x (V - P)`
/// above zero all along, by the Bernstein coefficients of that polynomial, halved while they do
/// not say. That expression is `|P'| m . (V - P)`.
fn faces_apex(pieces: &[ProfilePiece], apex: Point2, side: f64) -> bool {
    let binom = |n: usize, k: usize| -> f64 {
        #[allow(clippy::cast_precision_loss)]
        (0..k).fold(1.0, |b, i| b * (n - i) as f64 / (i + 1) as f64)
    };
    pieces.iter().all(|c| {
        let to: Vec<Point2> = c.cps.iter().map(|&p| along2(apex, p, -1.0)).collect();
        let d: Vec<Point2> = c
            .cps
            .iter()
            .zip(c.cps.iter().skip(1))
            .map(|(&a, &b)| along2(b, a, -1.0))
            .collect();
        if d.is_empty() {
            return false;
        }
        let (n, m) = (d.len() - 1, to.len() - 1);
        let mut coeffs = vec![0.0_f64; n + m + 1];
        let mut size = 0.0_f64;
        for (i, &x) in d.iter().enumerate() {
            for (j, &y) in to.iter().enumerate() {
                let w = binom(n, i) * binom(m, j) / binom(n + m, i + j);
                if let Some(c) = coeffs.get_mut(i + j) {
                    *c += side * w * cross2(x, y);
                }
                size = size.max(dot2(x, x).sqrt() * dot2(y, y).sqrt());
            }
        }
        // rounding of the coefficients, far below this
        let floor = 1.0e-12 * size;
        let mut left = vec![(coeffs, 0usize)];
        while let Some((c, depth)) = left.pop() {
            if c.iter().all(|&x| exceeds(x, floor)) {
                continue;
            }
            let ends_hold = [c.first(), c.last()]
                .iter()
                .all(|x| x.is_some_and(|&x| exceeds(x, floor)));
            if !ends_hold || depth == MAX_SIGN_SPLITS {
                return false;
            }
            let (mut lo, mut hi, mut row) = (Vec::new(), Vec::new(), c);
            while let (Some(&f), Some(&l)) = (row.first(), row.last()) {
                lo.push(f);
                hi.push(l);
                row = row
                    .iter()
                    .zip(row.iter().skip(1))
                    .map(|(a, b)| 0.5 * (a + b))
                    .collect();
            }
            hi.reverse();
            left.push((lo, depth + 1));
            left.push((hi, depth + 1));
        }
        true
    })
}

/// The parameter of a section's rational quarter circle at the angle `phi` down from the cap.
fn arc_parameter(phi: f64) -> f64 {
    let quarter = core::f64::consts::FRAC_PI_2;
    let (a, b) = (det::sin(0.5 * phi), det::sin(0.5 * (quarter - phi)));
    a / (a + b)
}

/// How far in from the wall the round is at the angle `phi` down from the cap, as a share of
/// the way to its contact on the cap: 1 on the cap (phi 0), 0 on the wall (a quarter turn).
fn inward(phi: f64) -> f64 {
    1.0 - det::sin(phi)
}

/// A piece of an end's section, on one span.
struct Portion {
    span: usize,
    /// Its angles down from the cap, least first.
    phi: [f64; 2],
    curve: Curve,
}

/// An end's section from the cap to the wall: its pieces, and the t's it reaches.
struct EndPath {
    portions: Vec<Portion>,
    /// The seams it crosses: (the seam's place, the angle).
    crossings: Vec<(usize, f64)>,
    /// Its t on the cap.
    cap_t: f64,
    /// The least and greatest t it reaches.
    reach: [f64; 2],
    /// Its ends, on the cap and on the wall.
    ends: [V3; 2],
}

/// The section a plane square to the cap (`normal . x = level` in the cap's frame) cuts from
/// the round. In the cap's plane the round is, at a share c of the way in, `P + c r m` on a
/// flank and `P + c (V - P)` on a tip, whose derivatives along t are `(1 - c r k) P'` and
/// `(1 - c) P'`: positive multiples of P', so where the plane crosses P it crosses each once.
/// On a seam both are linear in c, so the section crosses a seam once at most.
struct EndCut<'a> {
    watch: &'a Watch<'a>,
    prof: &'a Profile,
    spans: &'a [Span],
    frame: &'a Frame2,
    r: f64,
    normal: Point2,
    level: f64,
}

impl EndCut<'_> {
    /// The way in from the wall at the station `s` of `span`, whole.
    fn way_in(&self, span: &Span, s: &Station) -> Option<Point2> {
        match span.kind {
            Kind::Flank => Some(Point2::new(self.r * s.m.x, self.r * s.m.y)),
            Kind::Tip(v) => Some(along2(v, s.p, -1.0)),
            Kind::Bad => None,
        }
    }

    /// The section's point at `phi` in the span `at`, its derivative by phi, and its t.
    fn point(&self, at: usize, phi: f64, from: f64) -> Option<(f64, V3, V3)> {
        let span = self.spans.get(at)?;
        let c = inward(phi);
        let (sin, cos) = det::sin_cos(phi);
        let (mut lo, mut hi) = (span.a, span.b);
        let mut t = from.max(lo).min(hi);
        // which way the plane's side runs along t here
        let up = dot2(self.normal, self.prof.station(t)?.d) > 0.0;
        let speed = |s: &Station| match span.kind {
            Kind::Flank => 1.0 - c * self.r * s.k,
            _ => 1.0 - c,
        };
        for _ in 0..4 * NEWTON {
            let s = self.prof.station(t)?;
            let q = along2(s.p, self.way_in(span, &s)?, c);
            let f = dot2(self.normal, q) - self.level;
            if f == 0.0 {
                break;
            }
            if (f > 0.0) == up {
                hi = t;
            } else {
                lo = t;
            }
            let newton = t - f / (dot2(self.normal, s.d) * speed(&s));
            // Newton's step, or the middle where it leaves what is left of the span
            let next = if newton >= lo && newton <= hi {
                newton
            } else {
                0.5 * (lo + hi)
            };
            let step = (next - t).abs();
            t = next;
            if step <= 1.0e-15 * (1.0 + t.abs()) {
                break;
            }
        }
        let s = self.prof.station(t)?;
        let way = self.way_in(span, &s)?;
        let q = along2(s.p, way, c);
        let slope = dot2(self.normal, s.d) * speed(&s);
        if !exceeds(slope.abs(), 0.0)
            || !exceeds(
                1.0e-9 * (1.0 + self.r),
                (dot2(self.normal, q) - self.level).abs(),
            )
        {
            return None;
        }
        // c' = -cos phi; the plane holds: n . (way c' + speed P' t') = 0
        let dt = cos * dot2(self.normal, way) / slope;
        let d = along2(Point2::new(-cos * way.x, -cos * way.y), s.d, dt * speed(&s));
        let p = self.frame.at(q, -self.r * (1.0 - cos));
        let d = add(
            add(scale(self.frame.ex, d.x), scale(self.frame.ey, d.y)),
            scale(self.frame.n, -self.r * sin),
        );
        norm(d).is_finite().then_some((t, p, d))
    }

    /// The way in, as a share, at which the section crosses the station `s` of `span`.
    fn share_at(&self, span: &Span, s: &Station) -> Option<f64> {
        let den = dot2(self.normal, self.way_in(span, s)?);
        Some((self.level - dot2(self.normal, s.p)) / den)
    }

    /// The angles between `phi` at which the section in the span `at` passes from one of the
    /// profile's polynomials to the next, least first: it is smooth between them alone.
    fn breaks(&self, at: usize, phi: [f64; 2]) -> Option<Vec<f64>> {
        let span = self.spans.get(at)?;
        let mut out = Vec::new();
        for c in self.prof.pieces.iter().skip(1) {
            if c.a <= span.a || c.a >= span.b {
                continue;
            }
            let share = self.share_at(span, &self.prof.station(c.a)?)?;
            if (0.0..=1.0).contains(&share) {
                let p = det::asin(1.0 - share);
                if p > phi[0] + LEAST_ANGLE && p < phi[1] - LEAST_ANGLE {
                    out.push(p);
                }
            }
        }
        out.sort_by(f64::total_cmp);
        out.dedup_by(|b, a| *b - *a < LEAST_ANGLE);
        Some(out)
    }

    /// The section's piece in the span `at` between the angles `phi`: a cubic Hermite spline
    /// within `tol`, knotted where the profile is; with its t's, at the angles' ends and the
    /// least and greatest.
    fn portion(&self, at: usize, phi: [f64; 2], from: f64, tol: f64) -> Option<(Curve, [f64; 4])> {
        let mut runs = vec![phi[0]];
        runs.extend(self.breaks(at, phi)?);
        runs.push(phi[1]);
        // from the wall in, each run going on from the t the one before it ended at
        let (mut t, mut spans) = (from, Vec::new());
        let mut reach: Option<[f64; 2]> = None;
        let mut last = from;
        for w in runs.windows(2).rev() {
            let [a, b] = *w else { return None };
            let (run, ts) = self.smooth_run(at, [a, b], t, tol)?;
            if reach.is_none() {
                last = ts[1];
            }
            t = ts[0];
            reach = Some(reach.map_or([ts[2], ts[3]], |[lo, hi]| [lo.min(ts[2]), hi.max(ts[3])]));
            spans.extend(run.into_iter().rev());
        }
        spans.reverse();
        let mut knots = vec![phi[0]; 4];
        let mut points: Vec<V3> = Vec::new();
        for (i, (k, p)) in spans.iter().enumerate() {
            if i == 0 {
                points.push(p[0]);
            } else {
                knots.extend([*k, *k]);
            }
            points.extend([p[1], p[2]]);
            if i + 1 == spans.len() {
                points.push(p[3]);
            }
        }
        knots.extend([phi[1]; 4]);
        let [lo, hi] = reach?;
        Some((Curve::Spline { knots, points }, [t, last, lo, hi]))
    }

    /// The section between two angles it is smooth between: its cubics' starts and control
    /// points, and its t's as [`EndCut::portion`] gives them. Each cubic is proved within `tol`
    /// of the section all along ([`Cut::cubic_error`]).
    #[allow(clippy::type_complexity)]
    fn smooth_run(
        &self,
        at: usize,
        phi: [f64; 2],
        from: f64,
        tol: f64,
    ) -> Option<(Vec<(f64, [V3; 4])>, [f64; 4])> {
        let span = self.spans.get(at)?;
        let way = match span.kind {
            Kind::Flank => Way::Rolls,
            Kind::Tip(v) => Way::To(v),
            Kind::Bad => return None,
        };
        // a point in the cap's plane and its height, as the proof reads it
        let node = |angle: f64, (t, p, d): (f64, V3, V3)| {
            let (q, e) = (self.frame.to2(p), self.frame.dir2(d));
            Node {
                phi: angle,
                t,
                p: [q.x, q.y, dot(sub(p, self.frame.o), self.frame.n)],
                d: [e.x, e.y, dot(d, self.frame.n)],
            }
        };
        let mut n = 1usize;
        'finer: while n <= MAX_SECTION_SPANS {
            #[allow(clippy::cast_precision_loss)]
            let h = (phi[1] - phi[0]) / n as f64;
            let mut t = from;
            let mut points = Vec::new();
            for i in (0..=n).rev() {
                #[allow(clippy::cast_precision_loss)]
                let angle = if i == n {
                    phi[1]
                } else {
                    phi[0] + h * i as f64
                };
                let e = self.point(at, angle, t)?;
                t = e.0;
                points.push((angle, e));
            }
            points.reverse();
            // the polynomial the run is on
            let own = self
                .prof
                .piece_at(self.point(at, 0.5 * (phi[0] + phi[1]), t)?.0)?;
            let size = points.iter().fold(self.r, |s, p| s.max(norm(p.1 .1)));
            let rounding = 64.0 * f64::EPSILON * (size + norm(self.frame.o));
            let mut out = Vec::new();
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for w in points.windows(2) {
                self.watch.spend(CUBIC_WORK)?;
                let [(pa, a), (pb, b)] = *w else { return None };
                // where a break a sliver from the run's end makes no span of its own: each
                // other polynomial from the one it starts on to the one it ends on
                let (i, j) = (self.prof.piece_at(a.0)?, self.prof.piece_at(b.0)?);
                let beyond: Vec<&ProfilePiece> = (i.min(j)..=i.max(j))
                    .filter(|&i| i != own)
                    .filter_map(|i| self.prof.pieces.get(i))
                    .collect();
                let cut = Cut {
                    piece: self.prof.pieces.get(own)?,
                    way,
                    side: self.prof.side,
                    r: self.r,
                    normal: self.normal,
                    level: self.level,
                };
                let proved = cut.cubic_error(&node(pa, a), &node(pb, b), &beyond, LEAST_ANGLE);
                let Some((_, reach)) = proved.filter(|p| exceeds(tol, p.0 + rounding)) else {
                    n *= 2;
                    continue 'finer;
                };
                lo = lo.min(reach[0]).max(span.a);
                hi = hi.max(reach[1]).min(span.b);
                let h = pb - pa;
                out.push((
                    pa,
                    [
                        a.1,
                        add(a.1, scale(a.2, h / 3.0)),
                        sub(b.1, scale(b.2, h / 3.0)),
                        b.1,
                    ],
                ));
            }
            let (first, last) = (points.first()?.1 .0, points.last()?.1 .0);
            return Some((
                out,
                [
                    first,
                    last,
                    lo.min(first).min(last),
                    hi.max(last).max(first),
                ],
            ));
        }
        None
    }

    /// The whole section, from the wall at `t` to the cap.
    fn path(&self, t: f64, tol: f64) -> Option<EndPath> {
        let quarter = core::f64::consts::FRAC_PI_2;
        let mut at = self.spans.iter().position(|s| s.a < t && t < s.b)?;
        let normal_side = |s: &Station| dot2(self.normal, s.d) > 0.0;
        let up = normal_side(&self.prof.station(t)?);
        let mut phi = quarter;
        let mut from = t;
        let mut portions = Vec::new();
        let mut crossings = Vec::new();
        let mut reach = [t, t];
        let mut came: Option<usize> = None;
        // each seam is crossed once at most
        for _ in 0..=self.spans.len() {
            let span = self.spans.get(at)?;
            // where the section next leaves the span, going in: a seam and its angle
            let mut next: Option<(usize, f64)> = None;
            for (seam, tt) in [(at.checked_sub(1), span.a), (Some(at), span.b)] {
                let Some(seam) = seam.filter(|&s| s + 1 < self.spans.len() && came != Some(s))
                else {
                    continue;
                };
                let s = self.prof.station(tt)?;
                // past where the rim turns along the plane, the plane is not this end's
                if normal_side(&s) != up {
                    continue;
                }
                let c = self.share_at(span, &s)?;
                if !(0.0..1.0).contains(&c) {
                    continue;
                }
                let p = det::asin(1.0 - c);
                if p < phi && next.is_none_or(|(_, q)| p > q) {
                    next = Some((seam, p));
                }
            }
            let low = next.map_or(0.0, |(_, p)| p);
            let (curve, ts) = self.portion(at, [low, phi], from, tol)?;
            reach = [reach[0].min(ts[2]), reach[1].max(ts[3])];
            portions.push(Portion {
                span: at,
                phi: [low, phi],
                curve,
            });
            from = ts[0];
            let Some((seam, p)) = next else {
                // on the cap: a tip's contact there is one point, which the plane misses
                if span.kind != Kind::Flank {
                    return None;
                }
                portions.reverse();
                crossings.reverse();
                let wall = self.point(portions.last()?.span, quarter, t)?.1;
                return Some(EndPath {
                    portions,
                    crossings,
                    cap_t: from,
                    reach,
                    ends: [self.point(at, 0.0, from)?.1, wall],
                });
            };
            crossings.push((seam, p));
            came = Some(seam);
            phi = p;
            at = if seam == at {
                at + 1
            } else {
                at.checked_sub(1)?
            };
        }
        None
    }
}

/// The net with the rows `cap_row` (on the cap), the profile and the profile at the contact's
/// depth, over `knots`.
fn three_rows(f: &Frame2, r: f64, knots: &[f64], cap_row: &[Point2], prof: &[Point2]) -> Surface {
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let row = |pts: &[Point2], h: f64, w: f64| -> Vec<[f64; 4]> {
        pts.iter()
            .map(|&p| {
                let x = f.at(p, h);
                [x[0] * w, x[1] * w, x[2] * w, w]
            })
            .collect()
    };
    Surface::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        v_knots: knots.to_vec(),
        homogeneous: vec![
            row(cap_row, 0.0, 1.0),
            row(prof, 0.0, w),
            row(prof, -r, 1.0),
        ],
    }
}

/// The full knots of `pieces` at `degree`: each inner break as often as its two pieces are
/// joined less smoothly than the degree allows, at least once (C2 for a cubic spline's own).
fn own_knots(pieces: &[ProfilePiece], degree: usize) -> Option<Vec<f64>> {
    let (first, last) = (pieces.first()?, pieces.last()?);
    let mut knots = vec![first.a; degree + 1];
    for (a, b) in pieces.iter().zip(pieces.iter().skip(1)) {
        let (ja, jb) = (bezier_jet(&a.cps, 1.0)?, bezier_jet(&b.cps, 0.0)?);
        let (ha, hb) = (a.b - a.a, b.b - b.a);
        let same = |x: Point2, hx: f64, y: Point2, hy: f64| {
            let d = Point2::new(x.x / hx - y.x / hy, x.y / hx - y.y / hy);
            let size = dot2(x, x).sqrt() / hx + dot2(y, y).sqrt() / hy;
            dot2(d, d).sqrt() <= 1.0e-7 * size.max(1.0e-9)
        };
        // a profile with a corner is not one wall's
        if !same(ja[1], ha, jb[1], hb) {
            return None;
        }
        let smooth = if same(ja[2], ha * ha, jb[2], hb * hb) {
            2
        } else {
            1
        };
        for _ in 0..degree.saturating_sub(smooth).max(1) {
            knots.push(a.b);
        }
    }
    knots.extend(vec![last.b; degree + 1]);
    Some(knots)
}

/// A new vertex by what it is, so that the edges that meet there share it.
#[derive(Clone, Copy, PartialEq)]
enum Key {
    /// A tip's contact on the cap, by its span.
    Apex(usize),
    /// A seam's foot on the wall.
    Foot(usize),
    /// Where an end's section crosses a seam.
    Cross(usize),
    /// An end's section on the cap and on the wall.
    EndCap(usize),
    EndWall(usize),
}

/// The round's vertices and edges as they are made.
#[derive(Default)]
struct Made {
    keys: Vec<Key>,
    vertices: Vec<V3>,
    edges: Vec<NewEdge>,
}

impl Made {
    fn vertex(&mut self, key: Key, p: V3) -> usize {
        if let Some(i) = self.keys.iter().position(|k| *k == key) {
            return i;
        }
        self.keys.push(key);
        self.vertices.push(p);
        self.vertices.len() - 1
    }

    fn edge(&mut self, curve: Curve, interval: [f64; 2], vertices: [usize; 2]) -> usize {
        self.edges.push(NewEdge {
            curve,
            interval,
            vertices,
        });
        self.edges.len() - 1
    }
}

/// A seam where it is on the round: its angles down from the cap, its edge and its vertices.
type Seam = ([f64; 2], usize, [usize; 2]);

/// A piece of a face's side: its angles down from the cap and its use along them.
type SidePiece = ([f64; 2], NewUse);

/// The round of `rim`, or `None` where it is not of this module's class, or `watch` stopped it.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn wall_round(watch: &Watch<'_>, rim: &WallRim<'_>) -> Option<WallRound> {
    let quarter = core::f64::consts::FRAC_PI_2;
    let (r, tol) = (rim.radius, rim.tolerance.max(1.0e-7));
    let Read {
        prof,
        frame,
        degree,
        reversed,
        heights,
        lean,
    } = read_rim(rim, r, tol)?;
    let (side, run) = (prof.side, prof.run);
    let spans = spans(watch, &prof, r, tol)?;
    // the ends' sections
    let planes = if reversed {
        [rim.end_planes[1], rim.end_planes[0]]
    } else {
        rim.end_planes
    };
    let fit_tol = FIT_SHARE * tol;
    let end = |plane: &Surface, t: f64| {
        let (po, pu, pv) = plane_axes(plane)?;
        let pn = unit(cross(pu, pv))?;
        // square to the cap, and through the rim's end
        if exceeds(dot(pn, frame.n).abs(), SHAPE_REL) {
            return None;
        }
        let normal = frame.dir2(pn);
        let p = prof.station(t)?.p;
        let level = dot2(normal, p);
        if exceeds((dot2(normal, frame.to2(po)) - level).abs(), 10.0 * tol) {
            return None;
        }
        EndCut {
            watch,
            prof: &prof,
            spans: &spans,
            frame: &frame,
            r,
            normal,
            // through the rim's end itself, so the section ends on its line down the wall
            level,
        }
        .path(t, fit_tol)
    };
    let paths = [end(planes[0], run[0])?, end(planes[1], run[1])?];
    let [start, stop] = &paths;
    // the two ends' sections apart: no seam and no contact is cut by both
    if !exceeds(stop.reach[0], start.reach[1]) {
        return None;
    }
    let mut made = Made::default();
    // the point of a seam at an angle
    let seam_at = |j: usize, phi: f64| -> Option<V3> {
        let s = spans.get(j)?;
        let st = prof.station(s.b)?;
        let q = along2(st.p, st.m, r * inward(phi));
        Some(frame.at(q, -r * (1.0 - det::cos(phi))))
    };
    // the ends' edges and vertices
    let mut ends: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    let mut end_vertices = [[0usize; 2]; 2];
    for (n, ((path, out), corner)) in paths
        .iter()
        .zip(&mut ends)
        .zip(&mut end_vertices)
        .enumerate()
    {
        *corner = [
            made.vertex(Key::EndCap(n), path.ends[0]),
            made.vertex(Key::EndWall(n), path.ends[1]),
        ];
        let mut from = corner[0];
        for (i, p) in path.portions.iter().enumerate() {
            let to = match path.crossings.get(i) {
                Some(&(seam, phi)) => made.vertex(Key::Cross(seam), seam_at(seam, phi)?),
                None => corner[1],
            };
            out.push(made.edge(p.curve.clone(), p.phi, [from, to]));
            from = to;
        }
    }
    // the seams, each where it is on the round: between the start's section and the stop's
    let mut seams: Vec<Option<Seam>> = Vec::new();
    for (j, s) in spans.iter().enumerate().take(spans.len() - 1) {
        let t = s.b;
        let mut on = [0.0, quarter];
        let mut whole = true;
        for (path, wall_t, before) in [(start, run[0], true), (stop, run[1], false)] {
            // on the round's side of this end, on the wall
            let inside = if before { wall_t < t } else { t < wall_t };
            match path.crossings.iter().find(|c| c.0 == j) {
                Some(&(_, phi)) if inside => on[0] = phi,
                Some(&(_, phi)) => on[1] = phi,
                None => whole = whole && inside,
            }
        }
        let next = spans.get(j + 1)?.kind;
        if !whole || on[0] >= on[1] {
            seams.push(None);
            continue;
        }
        let tip = match (s.kind, next) {
            (Kind::Tip(v), Kind::Flank) => Some((j, v)),
            (Kind::Flank, Kind::Tip(v)) => Some((j + 1, v)),
            _ => None,
        };
        let (tip, apex) = tip?;
        let p = prof.station(t)?.p;
        let (a, m, b) = (frame.at(apex, 0.0), frame.at(p, 0.0), frame.at(p, -r));
        let top = if on[0] == 0.0 {
            made.vertex(Key::Apex(tip), a)
        } else {
            made.vertex(Key::Cross(j), seam_at(j, on[0])?)
        };
        let foot = if on[1] == quarter {
            made.vertex(Key::Foot(j), b)
        } else {
            made.vertex(Key::Cross(j), seam_at(j, on[1])?)
        };
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let arc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [a[0], a[1], a[2], 1.0],
                [m[0] * w, m[1] * w, m[2] * w, w],
                [b[0], b[1], b[2], 1.0],
            ],
        };
        let e = made.edge(arc, on.map(arc_parameter), [top, foot]);
        seams.push(Some((on, e, [top, foot])));
    }
    // each span's face
    let mut pieces = Vec::new();
    let (mut on_cap, mut on_wall) = (Vec::new(), Vec::new());
    for (k, s) in spans.iter().enumerate() {
        let seam_piece = |j: Option<usize>, t: f64, forward: bool| -> Option<SidePiece> {
            let (on, edge, _) = (*seams.get(j?)?)?;
            let [u0, u1] = made.edges.get(edge)?.interval;
            Some((
                on,
                NewUse {
                    edge,
                    forward,
                    line: Some([[u0, t], [u1, t]]),
                },
            ))
        };
        let side_of = |path: &EndPath, edges: &[usize], seam, forward| -> Vec<SidePiece> {
            let mut out: Vec<SidePiece> = path
                .portions
                .iter()
                .zip(edges)
                .filter(|(p, _)| p.span == k)
                .map(|(p, &edge)| {
                    (
                        p.phi,
                        NewUse {
                            edge,
                            forward,
                            line: None,
                        },
                    )
                })
                .collect();
            out.extend(seam);
            out.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
            out
        };
        let low = side_of(
            start,
            &ends[0],
            seam_piece(k.checked_sub(1), s.a, true),
            true,
        );
        let high = side_of(stop, &ends[1], seam_piece(Some(k), s.b, false), false);
        if low.is_empty() && high.is_empty() {
            continue;
        }
        let range = [s.a.max(start.reach[0]), s.b.min(stop.reach[1])];
        let cap = [s.a.max(start.cap_t), s.b.min(stop.cap_t)];
        let wall = [s.a.max(run[0]), s.b.min(run[1])];
        if !exceeds(range[1], range[0]) {
            return None;
        }
        let cut = prof.between(range[0], range[1])?;
        let (net, row_pieces, on_cap_row, net_degree, knots) = match s.kind {
            Kind::Bad => return None,
            Kind::Flank => {
                let mut fit = fit_planar_offset_down_to(&cut, -side * r, LEAST_SPEED, fit_tol)?;
                // the fit's end knots are sums of its spans: the range itself, exactly, as the
                // face's box and its edges' intervals are held inside them
                let ends = fit.curve.degree + 1;
                for k in fit.curve.knots.iter_mut().take(ends) {
                    *k = range[0];
                }
                for k in fit.curve.knots.iter_mut().rev().take(ends) {
                    *k = range[1];
                }
                let row = profile_on_knots(&cut, fit.curve.degree, &fit.curve.knots)?;
                let contact = bezier_pieces(&fit.curve)?;
                if row.points.len() != fit.curve.points.len()
                    || !clear_of_the_wall(watch, &prof, &contact, fit.bound, r, tol)?
                {
                    return None;
                }
                (
                    three_rows(&frame, r, &fit.curve.knots, &fit.curve.points, &row.points),
                    cut,
                    Some((
                        contact,
                        Flank::new(&prof, &frame, &row, heights, r, fit.bound + lean)?,
                    )),
                    fit.curve.degree,
                    fit.curve.knots,
                )
            }
            Kind::Tip(apex) => {
                if !faces_apex(&cut, apex, side) {
                    return None;
                }
                let knots = own_knots(&cut, degree)?;
                let row = profile_on_knots(&cut, degree, &knots)?;
                let pole = vec![apex; row.points.len()];
                (
                    three_rows(&frame, r, &knots, &pole, &row.points),
                    cut,
                    None,
                    degree,
                    knots,
                )
            }
        };
        let contact = |pieces: &[ProfilePiece], h: f64, run: [f64; 2]| {
            let c = trimmed(pieces, net_degree, &knots, run)?;
            Some(Curve::Spline {
                knots: c.knots,
                points: c.points.iter().map(|&p| frame.at(p, h)).collect(),
            })
        };
        // a contact's end: an end's section, else the seam's
        let at_seam = |j: Option<usize>, top: bool| -> Option<usize> {
            let (_, _, [a, b]) = (*seams.get(j?)?)?;
            Some(if top { a } else { b })
        };
        let vertices = |span: [f64; 2], from: [f64; 2], top: bool| -> Option<[usize; 2]> {
            let [first, last] = end_vertices.map(|[cap, wall]| if top { cap } else { wall });
            Some([
                if span[0] == from[0] && from[0] > s.a {
                    first
                } else {
                    at_seam(k.checked_sub(1), top)?
                },
                if span[1] == from[1] && from[1] < s.b {
                    last
                } else {
                    at_seam(Some(k), top)?
                },
            ])
        };
        let mut uses: Vec<NewUse> = low.into_iter().map(|p| p.1).collect();
        if wall[1] > wall[0] {
            let vs = vertices(wall, run, false)?;
            let e = made.edge(contact(&row_pieces, -r, wall)?, wall, vs);
            on_wall.push(e);
            uses.push(NewUse {
                edge: e,
                forward: true,
                line: Some(wall.map(|t| [1.0, t])),
            });
        }
        uses.extend(high.into_iter().rev().map(|p| p.1));
        if let (Some((pieces, _)), true) = (&on_cap_row, cap[1] > cap[0]) {
            let vs = vertices(cap, [start.cap_t, stop.cap_t], true)?;
            let e = made.edge(contact(pieces, 0.0, cap)?, cap, vs);
            on_cap.push(e);
            uses.push(NewUse {
                edge: e,
                forward: false,
                line: Some(cap.map(|t| [0.0, t])),
            });
        }
        closed(&made.edges, &uses)?;
        pieces.push(Piece {
            net,
            domain: [[0.0, 1.0], range],
            forward: faces_out(&prof, 0.5 * (range[0] + range[1]), r)?,
            uses,
            flank: on_cap_row.map(|(_, flank)| flank),
        });
    }
    // the rim where the round runs on past its ends
    let mut run_ons = Vec::new();
    for run_on in [[start.reach[0], run[0]], [run[1], stop.reach[1]]] {
        if run_on[1] > run_on[0] {
            let cut = prof.between(run_on[0], run_on[1])?;
            let knots = own_knots(&cut, degree)?;
            let c = profile_on_knots(&cut, degree, &knots)?;
            run_ons.push((
                Curve::Spline {
                    knots,
                    points: c.points.iter().map(|&p| frame.at(p, 0.0)).collect(),
                },
                run_on,
            ));
        }
    }
    Some(WallRound {
        vertices: made.vertices,
        edges: made.edges,
        pieces,
        on_cap,
        on_wall,
        ends,
        end_vertices,
        run_ons,
        reversed,
    })
}

/// `Some` where `uses` run from each to the next, round.
fn closed(edges: &[NewEdge], uses: &[NewUse]) -> Option<()> {
    let ends = |u: &NewUse| -> Option<[usize; 2]> {
        let [a, b] = edges.get(u.edge)?.vertices;
        Some(if u.forward { [a, b] } else { [b, a] })
    };
    for (u, v) in uses.iter().zip(uses.iter().cycle().skip(1)) {
        if ends(u)?[1] != ends(v)?[0] {
            return None;
        }
    }
    (uses.len() >= 2).then_some(())
}

/// A rim read as its profile in the cap's plane.
struct Read {
    prof: Profile,
    frame: Frame2,
    degree: usize,
    reversed: bool,
    /// The wall's top and foot, off the cap along its normal.
    heights: [f64; 2],
    /// How far the wall is from its top pushed straight along the cap's normal at most.
    lean: f64,
}

/// The rim's profile, or `None` where its wall is not one pushed out of the cap.
#[allow(clippy::too_many_lines)]
fn read_rim(rim: &WallRim<'_>, r: f64, tol: f64) -> Option<Read> {
    if !(exceeds(r, 0.0) && r.is_finite() && tol.is_finite()) {
        return None;
    }
    let (o, u, v) = plane_axes(rim.cap)?;
    let natural = unit(cross(u, v))?;
    let n = if rim.cap_outward {
        natural
    } else {
        scale(natural, -1.0)
    };
    let ex = unit(u)?;
    let frame = Frame2 {
        o,
        ex,
        ey: cross(n, ex),
        n,
    };
    // the wall: a profile in the cap's plane, pushed along its normal, deeper than the round
    let (rows, knots) = linear_rows(rim.wall)?;
    let [row0, row1] = &rows;
    let height = |p: V3| dot(sub(p, o), n);
    let size = row0
        .iter()
        .chain(row1)
        .fold(1.0_f64, |s, &p| s.max(norm(p)));
    // rounding, which grows with the distance from the origin, and never past the tolerance
    let slack = (SHAPE_REL * size).min(tol);
    let push = sub(*row1.first()?, *row0.first()?);
    let mut lean = 0.0_f64;
    for (&a, &b) in row0.iter().zip(row1) {
        let down = sub(b, a);
        let aside = norm(cross(down, n));
        if exceeds(norm(sub(down, push)).max(aside), slack) {
            return None;
        }
        lean = lean.max(aside);
    }
    let (h0, h1) = (height(*row0.first()?), height(*row1.first()?));
    if row0.iter().any(|&p| exceeds((height(p) - h0).abs(), slack))
        || !exceeds(h0.max(h1), -tol)
        || !exceeds(-r - 10.0 * tol, h0.min(h1))
    {
        return None;
    }
    let degree = knots.len().checked_sub(row0.len() + 1)?;
    if !(2..=3).contains(&degree) {
        return None;
    }
    let own = bezier_pieces(&PlanarSpline {
        degree,
        knots,
        points: row0.iter().map(|&p| frame.to2(p)).collect(),
    })?;
    // the rim's run of it
    let ends = rim.ends.map(|p| frame.to2(p));
    let (ta, da) = nearest_on_pieces(&own, ends[0])?;
    let (tb, db) = nearest_on_pieces(&own, ends[1])?;
    if exceeds(da.max(db), 10.0 * tol) || ta == tb {
        return None;
    }
    let reversed = tb < ta;
    let run = [ta.min(tb), ta.max(tb)];
    // the material: to the left of the cap's loop, seen from the cap's natural normal
    let along_t = rim.cap_along != reversed;
    let side = if along_t == rim.cap_outward {
        1.0
    } else {
        -1.0
    };
    // the profile over the rim, carried on past both ends for the sections there
    let bare = Profile {
        pieces: own,
        side,
        run,
    };
    let jet = |t: f64| -> Option<Jet> {
        let c = bare.piece(t)?;
        let h = c.b - c.a;
        let [p, d, dd] = bezier_jet(&c.cps, (t - c.a) / h)?;
        Some([
            p,
            Point2::new(d.x / h, d.y / h),
            Point2::new(dd.x / (h * h), dd.y / (h * h)),
        ])
    };
    let (j0, j1) = (jet(run[0])?, jet(run[1])?);
    let reach = |j: &Jet| 4.0 * r / dot2(j[1], j[1]).sqrt();
    let (e0, e1) = (reach(&j0), reach(&j1));
    if !(e0.is_finite() && e1.is_finite()) {
        return None;
    }
    let mut pieces = vec![carried_on(j0, run[0], run[0] - e0, run[0], degree)];
    pieces.extend(bare.between(run[0], run[1])?);
    pieces.push(carried_on(j1, run[1], run[1], run[1] + e1, degree));
    Some(Read {
        prof: Profile { pieces, side, run },
        frame,
        degree,
        reversed,
        heights: [h0.max(h1), h0.min(h1)],
        lean,
    })
}

/// Whether the nets' natural normal (u from the cap to the wall, v along t) points out of the
/// material: halfway along the quarter circle `S_u` runs out from the ball's centre and down, and
/// `S_v` along P'.
fn faces_out(prof: &Profile, t: f64, r: f64) -> Option<bool> {
    let s = prof.station(t)?;
    if !exceeds(r, 0.0) {
        return None;
    }
    // in the frame (ex, ey, n): S_u = (-m, -1), S_v = (P', 0), and out = (-m, 1)
    let su = [-s.m.x, -s.m.y, -1.0];
    let sv = [s.d.x, s.d.y, 0.0];
    Some(exceeds(dot(cross(su, sv), [-s.m.x, -s.m.y, 1.0]), 0.0))
}
