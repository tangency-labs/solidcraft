//! Whether two of the ruled walls between an outline and the circle that follows it pass through
//! each other, decided before anything is built.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust            | Upstream |
//! |-----------------|----------|
//! | [`walls_cross`] | (none)   |
//!
//! **What crosses.** Between two sections in parallel planes the walls join the point of the first
//! at a parameter to the point of the second at the same one in a straight line, so the outline a
//! share `v` of the way up is `(1 - v) A + v B`, piece by piece. Walls `i` and `j` meet where, for
//! some `v`, a parameter `s` of the one and `t` of the other give one point: where `A_i(s) - A_j(t)`
//! and `B_i(s) - B_j(t)` point opposite ways. That does not name `v`, the planes' distance, or where
//! the circle is and how large: only the two parameters are searched.
//!
//! **The search.** A box of `(s, t)` is left out where all those differences lie on one side of a
//! line, by the pieces' chords over the box and how far each piece may be from its chord. A
//! crossing is proved where, at the share the box's middle asks for, the two pieces' chords cross
//! with each end further from the other chord's line than both pieces may be from their chords: then
//! each piece goes from one side of the other to the other side, within a strip the other crosses
//! too, and the two have a point in common. Any other box is halved. Two walls beside each other
//! share their corner: a box at that corner is given up once it is [`MIN_EDGE`] large.
//!
//! **Arcs.** The skin takes an arc of at most a quarter turn as one rational quadratic, whose
//! parameter is known in closed form ([`Piece::at`]). A wider one, up to half a turn, it takes on
//! two spans of degree 4 whose parameter is close to the share of the angle; the difference is
//! bounded ([`WIDE_ARC_SLACK`]). A wider arc still, and any curve but a line and an arc, is not
//! judged: the answer is [`Walls::Unsure`], as where the search runs out ([`PAIR_BOXES`],
//! [`ALL_BOXES`]) or the walls only touch.
//!
//! **Joined arcs.** A run of several arcs of one circle (the quarters of an ellipse, seen aslant as
//! a circle, [`super::ellipse`]) the skin takes as one curve, the arcs joined at one speed
//! ([`super::runs`]). Its parameter follows the angle's share within a bound of its own
//! ([`JOINED_SHARE`]).
//!
//! **Tangent joints.** Where two pieces of the outline meet tangent (a rounded tooth's tip), the
//! skin gives the pieces beside the joint a parameter of their own, lines too ([`super::runs`],
//! "Tangent joints"). It is not followed here, only bounded ([`Piece::beside_a_tangent`]): two walls
//! that cross by the pieces' own parameters, but by less than that bound, are [`Walls::Near`], which
//! is no proof. Walls are called apart by the pieces' own parameters.

use super::{cross2, det, dot, len, runs, tangent, wrap, Seg2, Vec2, Vec3, MIN_EDGE};

/// What [`walls_cross`] finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Walls {
    /// No two walls meet but at the corners they share.
    Apart,
    /// Two walls pass through each other: proved.
    Cross,
    /// Two walls would pass through each other if the skin left the pieces beside a tangent joint
    /// their own parameters: not proved.
    Near,
    /// Neither is proved.
    Unsure,
}

/// The most boxes two walls are searched on.
const PAIR_BOXES: usize = 4_000;
/// The most boxes all the walls of a loft are searched on.
const ALL_BOXES: usize = 1_000_000;
/// How far the share of the angle a wide arc has gone may be from its parameter, for each unit of
/// the parameter from the nearer end, where no joint beside it is tangent. The arc is two rational
/// quadratic spans of half the sweep, whose angle leaves the end `sin h / h` times as fast as the
/// parameter, `h` a quarter of the sweep: `1 - sin h / h` is at most 0.0997, at half a turn. Read
/// off the surfaces the skin makes, it is 0.026 for 91 degrees and 0.098 for 180.
const WIDE_ARC_SLACK: f64 = 0.12;
/// The parameter from an end past which [`WIDE_ARC_SLACK`] grows no further: the difference is
/// largest near an eighth of the way, 0.0122 at half a turn as measured.
const WIDE_ARC_REACH: f64 = 0.12;
/// As [`WIDE_ARC_SLACK`], for a run of joined arcs, as a share of how much the angle's rate varies
/// along one arc of the run: an arc's angle goes `2 / (1 + cos h)` times as fast at its middle as at
/// its ends, `h` half its sweep, and the arcs meet at one speed, so the variation is that factor less
/// one, for the widest arc the run can have (its whole sweep, at most a quarter turn). Measured on
/// 15,124 walls the skin made to ellipses, over one and two ends of a quarter and up to half a
/// turn, the difference is at most 0.664 of it; on 916 arcs of an outline that such a wall cuts,
/// 0.462.
const JOINED_SHARE: f64 = 0.75;
/// As [`WIDE_ARC_REACH`], for a run of joined arcs. The largest difference measured is 0.030, where
/// this and [`JOINED_SHARE`] allow 0.032.
const JOINED_REACH: f64 = 0.25;
/// How far under a quarter turn an arc must be for its one span to be relied on (radians).
const QUARTER_MARGIN: f64 = 1e-6;

/// The kind of a piece, on its own parameter from 0 to 1.
#[derive(Clone, Copy, Debug)]
enum Kind {
    Line {
        a: Vec2,
        b: Vec2,
    },
    /// At most a quarter turn, as one rational quadratic span.
    Narrow {
        radius: f64,
        start: f64,
        half: f64,
    },
    /// Wider, or joined of several, its angle taken in step with the parameter.
    Wide {
        radius: f64,
        start: f64,
        sweep: f64,
    },
}

/// A piece of an outline, about a point of its plane and in axes the two outlines share.
#[derive(Clone, Copy, Debug)]
struct Piece {
    kind: Kind,
    /// The centre an arc turns about, from that point.
    centre: Vec2,
    axes: [Vec2; 2],
    /// A bound on the length of the second derivative of [`Piece::at`].
    bend: f64,
    /// How far the skin's point may be from [`Piece::at`], for each unit of the parameter from the
    /// nearer end, as far as `reach` from it.
    loose: f64,
    reach: f64,
    /// As `loose`, up to the middle, for the parameter the skin gives a piece beside a tangent
    /// joint ([`Piece::beside_a_tangent`]).
    shift: f64,
}

impl Piece {
    /// `None` for a curve that is not judged. `joined`: the piece is a run of several of one line or
    /// circle. `axes` may shrink the plane, not stretch it: the bounds are those before.
    fn new(s: &Seg2, about: Vec2, axes: [Vec2; 2], joined: bool) -> Option<Piece> {
        use std::f64::consts::{FRAC_PI_2, PI};
        let (kind, centre, bend, loose, reach) = match *s {
            Seg2::Line { a, b } => (
                Kind::Line {
                    a: a - about,
                    b: b - about,
                },
                Vec2::new(0.0, 0.0),
                0.0,
                0.0,
                0.0,
            ),
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } if !joined && sweep.abs() <= FRAC_PI_2 - QUARTER_MARGIN => {
                // The angle gone at t is 2 arg q, q = (1 - t) + t e^(ih), h half the sweep. Its
                // first derivative is 2 sin h / |q|², with |q|² = 1 - 2 t (1 - t)(1 - cos h) at
                // least (1 + cos h) / 2, and |q|²'s derivative at most 2 (1 - cos h).
                let half = 0.5 * sweep;
                let (sin, cos) = (det::sin(half).abs(), det::cos(half));
                let first = 4.0 * sin / (1.0 + cos);
                let second = 16.0 * sin * (1.0 - cos) / ((1.0 + cos) * (1.0 + cos));
                let bend = radius.abs() * (first * first + second);
                let kind = Kind::Narrow {
                    radius,
                    start,
                    half,
                };
                (kind, center - about, bend, 0.0, 0.0)
            }
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } if sweep.abs() <= PI => {
                let (slack, reach) = if joined {
                    let varies = 2.0 / (1.0 + det::cos(0.5 * sweep.abs().min(FRAC_PI_2))) - 1.0;
                    (JOINED_SHARE * varies, JOINED_REACH)
                } else {
                    (WIDE_ARC_SLACK, WIDE_ARC_REACH)
                };
                let kind = Kind::Wide {
                    radius,
                    start,
                    sweep,
                };
                let length = radius.abs() * sweep.abs();
                let bend = length * sweep.abs();
                (kind, center - about, bend, length * slack, reach)
            }
            _ => return None,
        };
        Some(Piece {
            kind,
            centre,
            axes,
            bend,
            loose,
            reach,
            shift: 0.0,
        })
    }

    /// How fast the piece's own parameter leaves and reaches its ends, before `axes`; `None` for one
    /// of several spans.
    fn end_speed(&self) -> Option<f64> {
        match self.kind {
            Kind::Line { a, b } => Some(len(b - a)),
            Kind::Narrow { radius, half, .. } => Some(2.0 * (radius * det::sin(half)).abs()),
            Kind::Wide { .. } => None,
        }
    }

    /// Marks the piece as beside a joint tangent in both sections. The skin brings the sections'
    /// speed ratios at the joint to one between them, so it slows a piece's end there to `slope` of
    /// its speed or more, `slope` the lesser ratio over the greater ([`super::runs`]). The new
    /// parameter is a quotient of quadratics that rises from end to end: over 200,000 of them (any
    /// slopes and cuts, up to a quarter turn) it was never further from the old than
    /// `1 - slope cos h` of the way to the nearer end, `h` half the sweep.
    fn beside_a_tangent(&mut self, slope: f64) {
        let shift = match self.kind {
            Kind::Line { a, b } => len(b - a) * (1.0 - slope),
            Kind::Narrow { radius, half, .. } => {
                let (sin, cos) = (det::sin(half).abs(), det::cos(half));
                radius.abs() * 4.0 * sin / (1.0 + cos) * (1.0 - slope * cos)
            }
            Kind::Wide { .. } => f64::INFINITY,
        };
        self.shift = self.shift.max(shift);
    }

    /// The point at the parameter `t`.
    fn at(&self, t: f64) -> Vec2 {
        let on = |radius: f64, angle: f64| {
            self.centre + Vec2::new(det::cos(angle), det::sin(angle)) * radius
        };
        let p = match self.kind {
            Kind::Line { a, b } => a + (b - a) * t,
            Kind::Narrow {
                radius,
                start,
                half,
            } => {
                let gone = 2.0 * det::atan2(t * det::sin(half), (1.0 - t) + t * det::cos(half));
                on(radius, start + gone)
            }
            Kind::Wide {
                radius,
                start,
                sweep,
            } => on(radius, start + sweep * t),
        };
        let [x, y] = self.axes;
        x * p.x + y * p.y
    }

    /// How far the skin's piece may be, over the parameters `u`, from its chord there, point for
    /// point.
    fn off(&self, (u0, u1): (f64, f64)) -> f64 {
        let from_end = u1.min(1.0 - u0).min(self.reach);
        self.bend * (u1 - u0) * (u1 - u0) / 8.0 + self.loose * from_end
    }

    /// How much further it may be, over the parameters `u`, beside a tangent joint.
    fn shifted(&self, (u0, u1): (f64, f64)) -> f64 {
        self.shift * u1.min(1.0 - u0).min(0.5)
    }
}

/// Whether every one of `a` lies more than `a_off`, and of `b` more than `b_off`, ahead along `way`.
fn ahead(way: Vec2, (a, a_off): (&[Vec2; 4], f64), (b, b_off): (&[Vec2; 4], f64)) -> bool {
    let l = len(way);
    a.iter().all(|p| dot(way, *p) > a_off * l) && b.iter().all(|p| dot(way, *p) > b_off * l)
}

/// Whether the chords `p` and `q` cross with every end more than `off` from the other's line.
pub(in crate::sweep) fn chords_cross(p: [Vec2; 2], q: [Vec2; 2], off: f64) -> bool {
    let apart = |[a, b]: [Vec2; 2], [c, d]: [Vec2; 2]| {
        let way = b - a;
        let (from, to) = (cross2(way, c - a), cross2(way, d - a));
        let least = off * len(way);
        (from > least && to < -least) || (from < -least && to > least)
    };
    apart(p, q) && apart(q, p)
}

/// The middle of four points.
fn middle(p: &[Vec2; 4]) -> Vec2 {
    let [a, b, c, d] = *p;
    (a + b + c + d) * 0.25
}

/// Whether the walls over the pieces `a` of the outline and `b` of the circle, those of walls `i`
/// and `j`, cross. `shared` is the corner the two share, if any: the parameters it has on each.
/// Counts the boxes it looks at down from `left`.
fn pair(a: [&Piece; 2], b: [&Piece; 2], shared: &[(f64, f64)], left: &mut usize) -> Walls {
    let ([ai, aj], [bi, bj]) = (a, b);
    let mut boxes = vec![((0.0, 1.0), (0.0, 1.0))];
    let mut sure = true;
    let mut looked = 0;
    while let Some((s, t)) = boxes.pop() {
        looked += 1;
        if looked > PAIR_BOXES || *left == 0 {
            return Walls::Unsure;
        }
        *left -= 1;
        let ends = |p: &Piece, u: (f64, f64)| [p.at(u.0), p.at(u.1)];
        let (ai_on, aj_on, bi_on, bj_on) = (ends(ai, s), ends(aj, t), ends(bi, s), ends(bj, t));
        let apart = |[p0, p1]: [Vec2; 2], [q0, q1]: [Vec2; 2]| [p0 - q0, p0 - q1, p1 - q0, p1 - q1];
        let (da, db) = (apart(ai_on, aj_on), apart(bi_on, bj_on));
        let (a_off, b_off) = (ai.off(s) + aj.off(t), bi.off(s) + bj.off(t));
        let (ma, mb) = (middle(&da), middle(&db));
        let (la, lb) = (len(ma), len(mb));
        if la > 0.0 && lb > 0.0 {
            let clear = |way: Vec2| ahead(way, (&da, a_off), (&db, b_off));
            if clear(ma * (1.0 / la) + mb * (1.0 / lb)) {
                continue;
            }
            // Halfway between the differences furthest round either way.
            let (mut least, mut most) = (0.0f64, 0.0f64);
            for d in da.iter().chain(&db) {
                let round = det::atan2(cross2(ma, *d), dot(ma, *d));
                least = least.min(round);
                most = most.max(round);
            }
            let half = 0.5 * (least + most);
            let (sin, cos) = (det::sin(half), det::cos(half));
            if clear(Vec2::new(ma.x * cos - ma.y * sin, ma.y * cos + ma.x * sin)) {
                continue;
            }
            // `(1 - v) ma + v mb` is least for `v / (1 - v)` this:
            let ratio = -dot(ma, mb) / (lb * lb);
            if ratio > 0.0 && ratio.is_finite() {
                let v = ratio / (1.0 + ratio);
                let up = |[p0, p1]: [Vec2; 2], [q0, q1]: [Vec2; 2]| {
                    [p0 * (1.0 - v) + q0 * v, p1 * (1.0 - v) + q1 * v]
                };
                let off = a_off * (1.0 - v) + b_off * v + MIN_EDGE;
                let (on_i, on_j) = (up(ai_on, bi_on), up(aj_on, bj_on));
                if chords_cross(on_i, on_j, off) {
                    let shift = (ai.shifted(s) + aj.shifted(t)) * (1.0 - v)
                        + (bi.shifted(s) + bj.shifted(t)) * v;
                    return if chords_cross(on_i, on_j, off + shift) {
                        Walls::Cross
                    } else {
                        Walls::Near
                    };
                }
            }
        }
        let long = |[p0, p1]: [Vec2; 2]| len(p1 - p0);
        let (li, lj) = (long(ai_on) + long(bi_on), long(aj_on) + long(bj_on));
        if li.max(lj) <= MIN_EDGE {
            let corner = shared
                .iter()
                .any(|&(u, w)| (s.0..=s.1).contains(&u) && (t.0..=t.1).contains(&w));
            sure &= corner;
        } else if li >= lj {
            let mid = 0.5 * (s.0 + s.1);
            boxes.extend([((s.0, mid), t), ((mid, s.1), t)]);
        } else {
            let mid = 0.5 * (t.0 + t.1);
            boxes.extend([(s, (t.0, mid)), (s, (mid, t.1))]);
        }
    }
    if sure {
        Walls::Apart
    } else {
        Walls::Unsure
    }
}

/// Whether two of the ruled walls from the outline `a` to the circle's arcs `b`, piece `i` of the
/// one to piece `i` of the other, pass through each other (see the module notes). `a` is taken
/// about `about`, its axes along `axes` in the circle's plane. `joined` says which pieces are runs of
/// several (a missing entry is not).
pub(super) fn walls_cross(
    a: &[Seg2],
    about: Vec2,
    axes: [Vec2; 2],
    b: &[Seg2],
    joined: &[bool],
) -> Walls {
    let n = a.len();
    if n != b.len() || n.saturating_mul(n) / 2 > ALL_BOXES {
        return Walls::Unsure;
    }
    let own = [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
    let Some(Seg2::Arc { center, .. }) = b.first() else {
        return Walls::Unsure;
    };
    let pieces = |segs: &[Seg2], about: Vec2, axes: [Vec2; 2]| -> Option<Vec<Piece>> {
        segs.iter()
            .enumerate()
            .map(|(i, s)| Piece::new(s, about, axes, joined.get(i).copied().unwrap_or(false)))
            .collect()
    };
    let (outline, circle) = (pieces(a, about, axes), pieces(b, *center, own));
    let (Some(mut outline), Some(mut circle)) = (outline, circle) else {
        return Walls::Unsure;
    };
    // The joints where the outline is tangent, as the circle is at every one.
    for (i, s) in a.iter().enumerate() {
        let j = wrap(i + 1, n);
        let Some(next) = a.get(j) else {
            continue;
        };
        let (d, e) = (tangent(s, 1.0), tangent(next, 0.0));
        if !runs::smooth(Vec3::new(d.x, d.y, 0.0), Vec3::new(e.x, e.y, 0.0)) {
            continue;
        }
        let ratio = |pieces: &[Piece]| -> Option<f64> {
            Some(pieces.get(j)?.end_speed()? / pieces.get(i)?.end_speed()?)
        };
        let slope = match (ratio(&outline), ratio(&circle)) {
            (Some(x), Some(y)) if x > 0.0 && y > 0.0 => x.min(y) / x.max(y),
            _ => 0.0,
        };
        for pieces in [&mut outline, &mut circle] {
            for k in [i, j] {
                if let Some(piece) = pieces.get_mut(k) {
                    piece.beside_a_tangent(slope);
                }
            }
        }
    }
    let walls: Vec<(&Piece, &Piece)> = outline.iter().zip(&circle).collect();
    let mut left = ALL_BOXES;
    let mut found = Walls::Apart;
    for (i, &(ai, bi)) in walls.iter().enumerate() {
        for (j, &(aj, bj)) in walls.iter().enumerate().skip(i + 1) {
            // Wall i ends where the next starts, and the last where the first does.
            let mut shared = Vec::new();
            if j == i + 1 {
                shared.push((1.0, 0.0));
            }
            if i == 0 && j + 1 == n {
                shared.push((0.0, 1.0));
            }
            match pair([ai, aj], [bi, bj], &shared, &mut left) {
                Walls::Cross => return Walls::Cross,
                Walls::Near => found = Walls::Near,
                Walls::Unsure if found == Walls::Apart => found = Walls::Unsure,
                Walls::Unsure | Walls::Apart => {}
            }
        }
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const OWN: [Vec2; 2] = [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];

    fn arc(start: f64, sweep: f64) -> Seg2 {
        Seg2::Arc {
            center: Vec2::new(3.0, -2.0),
            radius: 5.0,
            start,
            sweep,
        }
    }

    /// A piece stays as near its chord, point for point, as [`Piece::off`] says, on any part of it,
    /// either way round, and ends where the arc does.
    #[test]
    fn an_arc_stays_within_its_bound_of_its_chords() {
        for degrees in [1.0f64, 30.0, 89.9, 90.0, 91.0, 150.0, 180.0, -60.0, -120.0] {
            let seg = arc(0.4, degrees.to_radians());
            let piece = Piece::new(&seg, Vec2::new(0.0, 0.0), OWN, false).unwrap();
            assert!(len(piece.at(0.0) - seg.start()) < 1e-12, "{degrees}");
            assert!(len(piece.at(1.0) - seg.end()) < 1e-12, "{degrees}");
            for parts in [1, 2, 5, 16] {
                for part in 0..parts {
                    let n = f64::from(parts);
                    let u = (f64::from(part) / n, f64::from(part + 1) / n);
                    let (from, to) = (piece.at(u.0), piece.at(u.1));
                    for k in 1..8 {
                        let t = f64::from(k) / 8.0;
                        let on = piece.at(u.0 + (u.1 - u.0) * t);
                        let off = len(on - (from + (to - from) * t));
                        assert!(off <= piece.off(u) + 1e-12, "{degrees}: {off} over {u:?}");
                    }
                }
            }
        }
        // More than half a turn is not judged.
        assert!(Piece::new(&arc(0.0, 3.2), Vec2::new(0.0, 0.0), OWN, false).is_none());
    }

    /// A comb of three teeth with pointed tips, each of two arcs that leave the tooth's sides
    /// tangent, and the angles its corners have on a circle of radius 17.5 about (13.5, 9.1) by the
    /// shares of the comb's perimeter. By the pieces' own parameters the right tooth's first arc
    /// crosses its inner side, by less than the parameter the skin gives them beside the tip's joints
    /// may take back: no proof. The surfaces 0.72.0 made of this loft, 40 high, cross at none of 301
    /// heights round that one.
    #[test]
    fn walls_beside_a_rounded_tip_that_only_seem_to_cross_are_no_proof() {
        // Each tooth's left side and width, and the height its sides end at.
        let teeth: [(f64, f64, f64); 3] = [
            (0.0, 3.38, 17.61),
            (10.43, 4.21, 17.466),
            (21.11, 3.36, 17.61),
        ];
        let (floor, right) = (3.21, 24.47);
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line {
            a: Vec2::new(a.0, a.1),
            b: Vec2::new(b.0, b.1),
        };
        let mut comb = vec![line((0.0, 0.0), (right, 0.0))];
        let mut from = (right, 0.0);
        for (k, &(x, wide, high)) in teeth.iter().enumerate().rev() {
            comb.push(line(from, (x + wide, high)));
            // Two arcs of 0.7 of the width, about points level with the sides' ends.
            let radius = 0.7 * wide;
            let sweep = det::acos((radius - 0.5 * wide) / radius);
            for (centre, start) in [
                (x + wide - radius, 0.0),
                (x + radius, std::f64::consts::PI - sweep),
            ] {
                comb.push(Seg2::Arc {
                    center: Vec2::new(centre, high),
                    radius,
                    start,
                    sweep,
                });
            }
            if k == 0 {
                comb.push(line((x, high), (0.0, 0.0)));
            } else {
                let (before, width, _) = teeth[k - 1];
                from = (before + width, floor);
                comb.push(line((x, high), (x, floor)));
                comb.push(line((x, floor), from));
            }
        }
        let angles = [
            4.7603, 5.4971, 5.6232, 5.7493, 0.0686, 0.3394, 0.9359, 1.0938, 1.2518, 1.8483, 2.1433,
            2.7459, 2.8727, 2.9995, 3.7364,
        ];
        assert_eq!(comb.len(), angles.len());
        let circle: Vec<Seg2> = (0..angles.len())
            .map(|i| Seg2::Arc {
                center: Vec2::new(13.5, 9.1),
                radius: 17.5,
                start: angles[i],
                sweep: (angles[(i + 1) % angles.len()] - angles[i])
                    .rem_euclid(2.0 * std::f64::consts::PI),
            })
            .collect();
        let found = walls_cross(&comb, Vec2::new(0.0, 0.0), OWN, &circle, &[]);
        assert_eq!(found, Walls::Near);
    }
}
