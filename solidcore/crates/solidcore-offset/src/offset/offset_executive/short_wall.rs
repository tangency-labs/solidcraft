//! Not upstream: a short wall between a corner of the void and a corner of the material, whose
//! inset is empty (solidcraft#37004).
//!
//! Upstream: none (solidcore-native).
//!
//! **The event.** A wall P (a plane or a cylinder) stands between two walls N1 and N2, each a
//! plane or a cylinder, all three ruled along one direction, so that the section across it is
//! made of lines and circles. Inset by `d`, each moves into the material by `d` and P' runs
//! from N1' to N2'. Where one of its two corners is reentrant (the void's own corner, such as
//! that of a rectangular pocket) and the other is convex (such as where the pocket runs into a
//! round hole), the first corner carries P' on by the wall and the second takes it back, and
//! past one distance the second has overtaken the first: P' has shrunk to nothing, and N1' and
//! N2' meet each other. This is the edge event of the straight skeleton (`eliminated_strip`),
//! with one of the strip's corners reentrant.
//!
//! Trimmed all the same, P' runs backwards and N2' is cut where P' crosses it instead of where
//! N1' does. Unlike with two convex corners, the floor's outline does not cross itself then, so
//! `crossing_loops` has nothing to see, and the wall round N2 is left thinner than asked.
//!
//! **How it is decided**, in the section alone. The two corners are followed from the face's
//! own: two curves, each moving along its normals, cross at one point (two lines) or at two (a
//! circle and another curve), told apart by the sign of the turn from one normal to the other,
//! which cannot change while they stay transversal. The wall is out where the corners have
//! changed places along P'. N1' and N2' then meet on the branch they meet on at the distance
//! where the three curves pass through one point.
//!
//! **A hole that comes back out** (solidcraft#37123). With some of P' left, the hole's wall,
//! moved in, can still cross the line or circle of the side beyond P's reentrant corner twice
//! past that corner: a second piece of the hole's wall belongs to the outline there. Where the hole
//! and that side do not meet, no edge of the body leads to it: a shell takes it out of the cavity
//! once that is made where it can (`past_side`), and any other offset is refused. Where the side
//! meets the hole's cylinder, if only with a piece of the hole's wall apart from the one across P
//! (a hole through two neighbouring sides, the corner between them left standing), that edge
//! leads to it.
//!
//! **Where that piece is wall already**, it is no part of the outline and leaving it out loses
//! nothing: its arc can lie past the inset of a side on the body's outside, within `d` of a flat
//! side, or inside a round hole grown by `d`, or in several of these together ([`covered`]). Nor
//! is it lost where a part of the arc that nothing holds ends where the hole meets another wall
//! in an edge: the offset reaches it from there. Only past a straight side of the pocket is this
//! judged; anything else stays refused.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::f64::consts::PI;

use super::eliminated_strip::neighbour;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::surface::implicit::AnalyticSupport;
use crate::topology::edge;
use crate::topology::face::p2 as face2;
use crate::topology::topology_traverser::face_edges;
use crate::topology::vertex;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId};

/// Steps of the bisection for the distance at which the wall shrinks to nothing: as many as
/// halve an interval of doubles down to its rounding.
const EVENT_STEPS: usize = 60;

type P2 = [f64; 2];

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// A wall's section: a line or a circle with its normal out of the material.
#[derive(Clone, Copy, Debug)]
pub(super) enum Section {
    /// The points `x` with `n . x = c`.
    Line { n: P2, c: f64 },
    /// `out` is 1 for a boss (the material inside) and -1 for a hole.
    Circle { at: P2, r: f64, out: f64 },
}

impl Section {
    /// Whether both are the same line or circle within `tol`, the material on the same side: a
    /// line's direction within the sine `slack`.
    fn same(self, other: Self, tol: f64, slack: f64) -> bool {
        match (self, other) {
            (Self::Line { n: a, c: p }, Self::Line { n: b, c: q }) => {
                dot(a, b) > 0.0 && cross(a, b).abs() <= slack && (p - q).abs() <= tol
            }
            (
                Self::Circle { at, r, out },
                Self::Circle {
                    at: at2,
                    r: r2,
                    out: out2,
                },
            ) => {
                let apart = sub(at, at2);
                out * out2 > 0.0 && (r - r2).abs() <= tol && dot(apart, apart).sqrt() <= tol
            }
            _ => false,
        }
    }

    /// The section moved `d` into the material; `None` where a boss has shrunk to its axis.
    fn inset(self, d: f64, tol: f64) -> Option<Self> {
        match self {
            Self::Line { n, c } => Some(Self::Line { n, c: c - d }),
            Self::Circle { at, r, out } => {
                let r = r - out * d;
                (r > tol).then_some(Self::Circle { at, r, out })
            }
        }
    }

    /// How far `x` stands off it, out of the material.
    fn height(self, x: P2) -> f64 {
        match self {
            Self::Line { n, c } => dot(n, x) - c,
            Self::Circle { at, r, out } => {
                let from = sub(x, at);
                out * (dot(from, from).sqrt() - r)
            }
        }
    }

    fn normal(self, x: P2) -> P2 {
        match self {
            Self::Line { n, .. } => n,
            Self::Circle { at, r, out } => sub(x, at).map(|v| v * out / r),
        }
    }

    /// How far `x` lies past a side's line, out of the material, or inside a hole's circle: into
    /// the wall of a section already inset.
    fn past(self, x: P2) -> f64 {
        match self {
            Self::Line { n, c } => dot(n, x) - c,
            Self::Circle { at, r, .. } => {
                let apart = sub(x, at);
                r - dot(apart, apart).sqrt()
            }
        }
    }

    /// The middle of each piece the crossings with `others` cut it into; of a line, only of the
    /// pieces between two crossings, and of a circle that crosses nothing, one of its points.
    fn middles(self, others: &[Self]) -> Vec<P2> {
        let found = others
            .iter()
            .filter_map(|&o| self.crossings(o))
            .flatten()
            .filter(|x| x[0].is_finite() && x[1].is_finite());
        match self {
            Self::Line { n, c } => {
                let t = [-n[1], n[0]];
                let mut along: Vec<f64> = found.map(|x| dot(x, t)).collect();
                along.sort_by(f64::total_cmp);
                along
                    .iter()
                    .zip(along.iter().skip(1))
                    .map(|(a, b)| {
                        let s = 0.5 * (a + b);
                        [c * n[0] + s * t[0], c * n[1] + s * t[1]]
                    })
                    .collect()
            }
            Self::Circle { at, r, .. } => {
                let mut angles: Vec<f64> = found
                    .map(|x| det::atan2(x[1] - at[1], x[0] - at[0]))
                    .collect();
                angles.sort_by(f64::total_cmp);
                let Some(&first) = angles.first() else {
                    return vec![[at[0] + r, at[1]]];
                };
                let ends = angles.iter().skip(1).copied().chain([first + 2.0 * PI]);
                angles
                    .iter()
                    .zip(ends)
                    .map(|(&a, b)| {
                        let (sin, cos) = det::sin_cos(0.5 * (a + b));
                        [at[0] + r * cos, at[1] + r * sin]
                    })
                    .collect()
            }
        }
    }

    /// The points where it meets `other`, one of each turn from its normal to `other`'s (the
    /// same one twice for two lines); `None` where they do not cross.
    fn crossings(self, other: Self) -> Option<[P2; 2]> {
        Some(match (self, other) {
            (Self::Line { n: a, c: p }, Self::Line { n: b, c: q }) => {
                let det = cross(a, b);
                let x = [(p * b[1] - q * a[1]) / det, (a[0] * q - b[0] * p) / det];
                [x, x]
            }
            (Self::Line { n, c }, Self::Circle { at, r, .. })
            | (Self::Circle { at, r, .. }, Self::Line { n, c }) => {
                on_circle(at, r, n, c - dot(n, at))?
            }
            (Self::Circle { at, r, .. }, Self::Circle { at: at2, r: r2, .. }) => {
                let between = sub(at2, at);
                let apart = dot(between, between).sqrt();
                let n = between.map(|v| v / apart);
                on_circle(at, r, n, (apart + (r - r2) * (r + r2) / apart) / 2.0)?
            }
        })
    }

    /// The point where it meets `other` with the turn from its normal to `other`'s of sign
    /// `turn`; `None` where they do not cross.
    fn meet(self, other: Self, turn: f64) -> Option<P2> {
        self.crossings(other)?.into_iter().find(|&x| {
            let sine = cross(self.normal(x), other.normal(x));
            x[0].is_finite() && x[1].is_finite() && sine * turn > 0.0
        })
    }
}

/// Whether the shell loses nothing by leaving out the piece of the hole's circle (radius `r`
/// about `at`) beyond the line `n . x = c`, on the side `n . x <= c`. Each of `covers` is a
/// convex region of wall, the points past all its sections ([`Section::past`]).
///
/// The arc is cut at every line and circle of the covers. A run of it that no cover holds has
/// to end at one of `leads`, where the offset builds the hole's wall from another wall. With no
/// such run, the whole piece between the arc and the line has to be held, alone or together:
/// what no cover holds would be bounded by pieces of the arc, of the line and of the covers' own
/// lines and circles, so each such piece has to lie more than `tol` inside a cover.
fn covered(at: P2, r: f64, n: P2, c: f64, covers: &[Vec<Section>], leads: &[P2], tol: f64) -> bool {
    let arc = Section::Circle { at, r, out: -1.0 };
    let chord = Section::Line { n, c };
    let Some([end, _]) = arc.crossings(chord) else {
        return false;
    };
    let holds = |m: P2| {
        covers
            .iter()
            .any(|cover| cover.iter().all(|s| s.past(m) > tol))
    };
    let curves: Vec<Section> = [arc, chord]
        .into_iter()
        .chain(covers.iter().flatten().copied())
        .collect();

    // angles along the piece, from one of its ends on the line: it is even about `-n`
    let mid = det::atan2(-n[1], -n[0]);
    let from_mid = |x: P2| {
        let turn = det::atan2(x[1] - at[1], x[0] - at[0]) - mid;
        if turn > PI {
            turn - 2.0 * PI
        } else if turn < -PI {
            turn + 2.0 * PI
        } else {
            turn
        }
    };
    let half = from_mid(end).abs();
    let on_arc = |along: f64| {
        let (sin, cos) = det::sin_cos(mid - half + along);
        [at[0] + r * cos, at[1] + r * sin]
    };
    let led = |along: f64| {
        let x = on_arc(along);
        leads.iter().any(|&lead| {
            let apart = sub(x, lead);
            dot(apart, apart).sqrt() <= tol
        })
    };
    let mut cuts: Vec<f64> = curves
        .iter()
        .filter_map(|&s| arc.crossings(s))
        .flatten()
        .filter(|x| x[0].is_finite() && x[1].is_finite())
        .map(|x| from_mid(x) + half)
        .filter(|&along| along > 0.0 && along < 2.0 * half)
        .chain([0.0, 2.0 * half])
        .collect();
    cuts.sort_by(f64::total_cmp);

    // the run that nothing holds, from its start to as far as it has got
    let mut run: Option<[f64; 2]> = None;
    let mut open = false;
    for (&a, &b) in cuts.iter().zip(cuts.iter().skip(1)) {
        if (b - a) * r <= tol {
            continue;
        }
        if holds(on_arc(0.5 * (a + b))) {
            if run.take().is_some_and(|[from, to]| !led(from) && !led(to)) {
                return false;
            }
        } else {
            open = true;
            run = Some([run.map_or(a, |[from, _]| from), b]);
        }
    }
    if run.is_some_and(|[from, to]| !led(from) && !led(to)) {
        return false;
    }
    open || curves.iter().enumerate().all(|(i, &curve)| {
        curve.middles(&curves).into_iter().all(|m| {
            let apart = sub(m, at);
            let far = dot(apart, apart).sqrt();
            // whether this piece bounds the part, or lies inside it
            let bounds = match i {
                0 => dot(n, m) <= c + tol,
                1 => far <= r + tol,
                _ => far < r - tol && dot(n, m) < c - tol,
            };
            !bounds || holds(m)
        })
    })
}

/// The two points of the circle at the height `h` along the unit direction `n` from its centre.
fn on_circle(at: P2, r: f64, n: P2, h: f64) -> Option<[P2; 2]> {
    let half = ((r - h) * (r + h)).sqrt();
    if half.is_nan() || half <= 0.0 {
        return None;
    }
    let foot = [at[0] + h * n[0], at[1] + h * n[1]];
    Some([half, -half].map(|s| [foot[0] - s * n[1], foot[1] + s * n[0]]))
}

/// The wall's section between its two corners.
struct Wall {
    p: Section,
    beside: [Section; 2],
    /// The turns from the wall's normal to each neighbour's at their corner.
    turns: [f64; 2],
    /// Which corner is reentrant.
    reentrant: usize,
    /// The middle of the wall, and the direction there from the first corner to the second.
    middle: P2,
    along: P2,
}

impl Wall {
    /// Reads the wall between the corners `q`; `None` where the corners are not one reentrant
    /// and one convex, or one of them is no crossing beyond the sine `parallel`.
    fn new(p: Section, beside: [Section; 2], q: [P2; 2], parallel: f64) -> Option<Self> {
        let chord = sub(q[1], q[0]);
        let length = dot(chord, chord).sqrt();
        let middle = match p {
            Section::Line { .. } => [(q[0][0] + q[1][0]) / 2.0, (q[0][1] + q[1][1]) / 2.0],
            Section::Circle { at, r, .. } => {
                let m = sub([(q[0][0] + q[1][0]) / 2.0, (q[0][1] + q[1][1]) / 2.0], at);
                let far = dot(m, m).sqrt();
                [at[0] + m[0] * r / far, at[1] + m[1] * r / far]
            }
        };
        let along = chord.map(|v| v / length);
        if ![middle[0], middle[1], along[0], along[1]]
            .into_iter()
            .all(f64::is_finite)
        {
            return None;
        }
        let mut turns = [0.0; 2];
        let mut reentrant = [false; 2];
        for i in 0..2 {
            let (Some(&x), Some(side)) = (q.get(i), beside.get(i)) else {
                return None;
            };
            let (np, ns) = (p.normal(x), side.normal(x));
            let turn = cross(np, ns);
            if turn.is_nan() || turn.abs() <= parallel {
                return None;
            }
            // into the wall from this corner, along it
            let t = [-np[1], np[0]];
            let inward = if i == 0 { 1.0 } else { -1.0 };
            let sense = if dot(t, along) * inward > 0.0 {
                1.0
            } else {
                -1.0
            };
            if let (Some(slot), Some(flag)) = (turns.get_mut(i), reentrant.get_mut(i)) {
                *slot = turn;
                *flag = dot(ns, t) * sense > 0.0;
            }
        }
        (reentrant[0] != reentrant[1]).then_some(Self {
            p,
            beside,
            turns,
            reentrant: usize::from(reentrant[1]),
            middle,
            along,
        })
    }

    /// How far the second corner stands past the first along the wall inset by `d`, negative
    /// where they have changed places, and the first corner.
    fn length(&self, d: f64, tol: f64) -> Option<(f64, P2)> {
        let p = self.p.inset(d, tol)?;
        let a = p.meet(self.beside[0].inset(d, tol)?, self.turns[0])?;
        let b = p.meet(self.beside[1].inset(d, tol)?, self.turns[1])?;
        let length = match p {
            Section::Line { .. } => dot(sub(b, a), self.along),
            Section::Circle { at, r, .. } => {
                // angles from the middle of the wall, which stays on its ray
                let m = sub(self.middle, at);
                let sense = cross(m, self.along).signum();
                let angle = |x: P2| {
                    let y = sub(x, at);
                    sense * det::atan2(cross(m, y), dot(m, y))
                };
                (angle(b) - angle(a)) * r
            }
        };
        length.is_finite().then_some((length, a))
    }

    /// Whether, some of the wall left at the inset `d`, its neighbours' insets cross again past
    /// its reentrant corner: a hole whose wall comes back out beyond the pocket's next side.
    /// The hole's wall is trimmed where it meets this one, so that part of it is not made.
    fn comes_back_out(&self, d: f64, tol: f64) -> bool {
        let (Some(p), Some((length, first))) = (self.p.inset(d, tol), self.length(d, tol)) else {
            return false;
        };
        let (next, hole) = if self.reentrant == 0 {
            (self.beside[0], self.beside[1])
        } else {
            (self.beside[1], self.beside[0])
        };
        let (Some(next), Some(hole)) = (next.inset(d, tol), hole.inset(d, tol)) else {
            return false;
        };
        let corner = if self.reentrant == 0 {
            Some(first)
        } else {
            p.meet(next, self.turns[1])
        };
        let (true, Some(corner), Some(found)) = (length > 0.0, corner, next.crossings(hole)) else {
            return false;
        };
        // along the next side away from the corner: into the void side of this wall
        let (np, ns) = (p.normal(corner), next.normal(corner));
        let t = [-ns[1], ns[0]];
        let away = if dot(np, t) > 0.0 { 1.0 } else { -1.0 };
        found
            .into_iter()
            .all(|m| dot(sub(m, corner), t) * away > tol)
    }

    /// How far the hole inset by `d` reaches into the material past the line or circle of the
    /// side beyond the reentrant corner; `None` unless the other neighbour is a hole.
    fn passes(&self, d: f64, tol: f64) -> Option<f64> {
        let [first, second] = self.beside;
        let (next, hole) = if self.reentrant == 0 {
            (first, second)
        } else {
            (second, first)
        };
        let (next, Section::Circle { at, r, out }) = (next.inset(d, tol)?, hole.inset(d, tol)?)
        else {
            return None;
        };
        if out > 0.0 {
            return None;
        }
        Some(match next {
            Section::Line { n, c } => r + c - dot(n, at),
            // the material is inside a boss's circle and outside a hole's
            Section::Circle {
                at: centre,
                r: radius,
                out: side,
            } => {
                let apart = sub(at, centre);
                r + side * (radius - dot(apart, apart).sqrt())
            }
        })
    }

    /// The hole's inset by `d` and the next side's, that one moved back into the void by half
    /// the depth at which the hole's inset meets this wall's; `None` where they do not meet.
    fn past_side(&self, d: f64, tol: f64) -> Option<[Section; 2]> {
        let ([first, second], [_, turn]) = (self.beside, self.turns);
        let (next, hole, turn) = if self.reentrant == 0 {
            (first, second, turn)
        } else {
            (second, first, self.turns[0])
        };
        let (round, side) = (hole.inset(d, tol)?, next.inset(d, tol)?);
        let depth = side.height(self.p.inset(d, tol)?.meet(round, turn)?);
        Some([round, next.inset(d - 0.5 * depth, tol)?])
    }

    /// Whether nothing of the wall is left at the inset `d` and its neighbours meet there.
    fn closes(&self, d: f64, tol: f64, parallel: f64) -> bool {
        let (Some((open, _)), Some((shut, _))) = (self.length(0.0, tol), self.length(d, tol))
        else {
            return false;
        };
        if open <= tol || shut > -tol {
            return false;
        }
        let (mut lo, mut hi) = (0.0, d);
        for _ in 0..EVENT_STEPS {
            let mid = 0.5 * (lo + hi);
            match self.length(mid, tol) {
                Some((l, _)) if l > 0.0 => lo = mid,
                Some(_) => hi = mid,
                None => return false,
            }
        }
        let Some((_, x)) = self.length(hi, tol) else {
            return false;
        };
        let at = |d| Some((self.beside[0].inset(d, tol)?, self.beside[1].inset(d, tol)?));
        let (Some((a, b)), Some((a1, b1))) = (at(hi), at(d)) else {
            return false;
        };
        let turn = cross(a.normal(x), b.normal(x));
        turn.abs() > parallel
            && a1.meet(b1, turn).is_some_and(|m| {
                let sine = cross(a1.normal(m), b1.normal(m));
                sine.abs() > parallel
            })
    }
}

/// The straight line of edge `e`: its first point, its unit direction and its length.
fn ruling(b: &Brep, e: EdgeId) -> Result<Option<(Point3, Vec3, f64)>> {
    let Some(CurveKind::Line(line)) = edge::curve(b, e)?.map(Curve::kind) else {
        return Ok(None);
    };
    let Some([(from, _), (to, _)]) = line.segment_over(&edge::interval(b, e)?) else {
        return Ok(None);
    };
    let length = from.distance(to);
    Ok((to - from).unitize().ok().map(|v| (from, v, length)))
}

/// The section of face `f` across the unit direction `v`, in the axes `x` and `y` from
/// `origin`; `None` where it is no plane or cylinder ruled along `v` within the sine `slack`.
fn section(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    [x, y, v]: [Vec3; 3],
    origin: Point3,
    slack: f64,
) -> Result<Option<Section>> {
    let flat = |w: Vec3| [w.dot(x), w.dot(y)];
    let (Some(surface), Some(fu)) = (face2::surface(b, f)?, face2::outer_faceuse(b, f)?) else {
        return Ok(None);
    };
    let sense = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let normal = surface.evaluate_normal(k, uv, Side::Left, Side::Left)? * sense;
    Ok(match AnalyticSupport::of(surface) {
        Some(AnalyticSupport::Plane { .. }) if normal.dot(v).abs() <= slack => {
            let n = flat(normal);
            Some(Section::Line {
                n,
                c: dot(n, flat(at - origin)),
            })
        }
        Some(AnalyticSupport::Cylinder { placement, radius })
            if placement.z_axis().cross(v).length() <= slack =>
        {
            let centre = flat(placement.origin() - origin);
            let out = dot(flat(normal), sub(flat(at - origin), centre)).signum();
            Some(Section::Circle {
                at: centre,
                r: radius,
                out,
            })
        }
        _ => None,
    })
}

/// A wall with the two neighbours beyond a pair of its opposite edges, read in the section
/// across their shared direction.
struct Across {
    edges: [EdgeId; 2],
    faces: [FaceId; 2],
    wall: Wall,
    /// The section's axes `x`, `y` and the direction across it, from `origin`.
    axes: [Vec3; 3],
    origin: Point3,
    slack: f64,
}

/// Reads wall `p` between the neighbours beyond its edge uses `ua` and `ub`; `None` where the
/// three are not ruled along one direction with one reentrant and one convex corner.
fn across(
    k: &Kernel,
    b: &Brep,
    p: FaceId,
    [ua, ub]: [EdgeuseId; 2],
    parallel: f64,
) -> Result<Option<Across>> {
    let (Some((e1, f1)), Some((e2, f2))) = (neighbour(b, p, ua)?, neighbour(b, p, ub)?) else {
        return Ok(None);
    };
    let (Some((q1, v, l1)), Some((q2, v2, l2))) = (ruling(b, e1)?, ruling(b, e2)?) else {
        return Ok(None);
    };
    let tol = b.tolerance();
    // over the wall's own length the rulings drift apart by the tolerance at most
    let slack = tol / l1.max(l2);
    if !slack.is_finite() || v.cross(v2).length() > slack {
        return Ok(None);
    }
    let Ok(x) = (q2 - q1 - v * (q2 - q1).dot(v)).unitize() else {
        return Ok(None);
    };
    let axes = [x, v.cross(x), v];
    let of = |f| section(k, b, f, axes, q1, slack);
    let (Some(wall), Some(n1), Some(n2)) = (of(p)?, of(f1)?, of(f2)?) else {
        return Ok(None);
    };
    let second = [(q2 - q1).dot(axes[0]), (q2 - q1).dot(axes[1])];
    Ok(
        Wall::new(wall, [n1, n2], [[0.0, 0.0], second], parallel).map(|wall| Across {
            edges: [e1, e2],
            faces: [f1, f2],
            wall,
            axes,
            origin: q1,
            slack,
        }),
    )
}

/// Where a hole's inset wall comes back out past the side next to the one it runs into.
pub(super) struct PastSide {
    /// That side, and the hole's wall.
    pub(super) side: FaceId,
    pub(super) hole: FaceId,
    /// The hole's inset circle.
    pub(super) round: Section,
    /// The side's inset moved back into the void by half the depth at which the hole's inset
    /// meets the wall between them.
    pub(super) back: Section,
    /// The section's axes `x`, `y` and the direction across it, from `origin`, and the sine
    /// within which a face runs along that direction.
    pub(super) axes: [Vec3; 3],
    pub(super) origin: Point3,
    pub(super) slack: f64,
}

impl PastSide {
    /// Whether face `f` of `b` lies on the hole's inset cylinder, the material inside.
    ///
    /// # Errors
    ///
    /// Those of the surface evaluations.
    pub(super) fn is_round(&self, k: &Kernel, b: &Brep, f: FaceId) -> Result<bool> {
        let Section::Circle { at, r, .. } = self.round else {
            return Ok(false);
        };
        let round = Section::Circle { at, r, out: 1.0 };
        Ok(section(k, b, f, self.axes, self.origin, self.slack)?
            .is_some_and(|s| s.same(round, b.tolerance(), self.slack)))
    }
}

/// The side beyond the reentrant corner of wall `p` that the hole across `p` comes back out
/// past, some of `p` left at the inset `d` (the module notes); `None` where there is none. A
/// hole that already meets that side has an edge with it, and its wall is trimmed there: an edge
/// of the piece of its wall across `p`, or of another piece on the same cylinder. Nor is there
/// one where the piece of the hole's circle past a straight side is wall already, or reached
/// from another wall the hole meets (the module notes); the faces of `unmoved` are the openings, which are wall of nothing.
///
/// # Errors
///
/// Those of the topology queries and the surface evaluations.
pub(super) fn cut_open(
    k: &Kernel,
    b: &Brep,
    p: FaceId,
    uses: [EdgeuseId; 2],
    d: f64,
    parallel: f64,
    unmoved: &[FaceId],
) -> Result<Option<PastSide>> {
    let Some(Across {
        edges: [e1, e2],
        faces: [f1, f2],
        wall,
        axes,
        origin,
        slack,
    }) = across(k, b, p, uses, parallel)?
    else {
        return Ok(None);
    };
    let tol = b.tolerance();
    if !wall.comes_back_out(d, tol) || !wall.passes(d, tol).is_some_and(|past| past > tol) {
        return Ok(None);
    }
    let [first, second] = wall.beside;
    let (side, next, hole_edge, hole_face, hole) = if wall.reentrant == 0 {
        (f1, first, e2, f2, second)
    } else {
        (f2, second, e1, f1, first)
    };
    let of = |f| section(k, b, f, axes, origin, slack);
    let [_, _, v] = axes;
    for (_, _, face) in round_wall(k, b, hole_face, hole, &of, v, slack)? {
        if of(face)?.is_some_and(|s| s.same(next, tol, slack)) {
            return Ok(None);
        }
    }
    if meets_along(b, side, hole, &of, hole_edge, v, slack)? {
        return Ok(None);
    }
    let cut = wall.past_side(d, tol).map(|[round, back]| PastSide {
        side,
        hole: hole_face,
        round,
        back,
        axes,
        origin,
        slack,
    });
    // only a straight side is judged so far: past a round one the hole stays refused
    let (Some(Section::Line { n, c }), Some(Section::Circle { at, r, .. })) =
        (next.inset(d, tol), hole.inset(d, tol))
    else {
        return Ok(cut);
    };
    let Some((base, along, length)) = ruling(b, hole_edge)? else {
        return Ok(cut);
    };
    let end = along.dot(v) * length;
    let reach = [end.min(0.0), end.max(0.0)];
    let walls = Walls {
        k,
        b,
        of: &of,
        axes,
        origin,
        slack,
        unmoved,
        base,
        reach,
    };
    let covers = walls.covers(hole, d, at, r)?;
    let leads = walls.leads(hole, d, parallel)?;
    Ok(cut.filter(|_| !covered(at, r, n, c, &covers, &leads, tol)))
}

/// What it takes to read the walls round a piece of a hole's circle, over the heights `reach`
/// above `base`.
struct Walls<'a, F> {
    k: &'a Kernel,
    b: &'a Brep,
    of: &'a F,
    axes: [Vec3; 3],
    origin: Point3,
    slack: f64,
    unmoved: &'a [FaceId],
    base: Point3,
    reach: [f64; 2],
}

impl<F: Fn(FaceId) -> Result<Option<Section>>> Walls<'_, F> {
    fn flat(&self, q: Point3) -> P2 {
        let [x, y, _] = self.axes;
        [(q - self.origin).dot(x), (q - self.origin).dot(y)]
    }

    /// The regions that are wall once inset by `d`, of those that reach the disc of radius `r`
    /// about `at`: what lies past a side on the body's outside or in a round hole other than
    /// `own`, grown, and what is within `d` of a flat side.
    fn covers(&self, own: Section, d: f64, at: P2, r: f64) -> Result<Vec<Vec<Section>>> {
        let tol = self.b.tolerance();
        let faces: Vec<FaceId> = self.b.faces().ids().collect();
        let mut sections = Vec::new();
        // a side is judged to be on the outside by planes and cylinders along `v` alone
        let mut prismatic = true;
        for &f in &faces {
            self.k
                .check_cancelled("offset::offset_executive::short_wall")?;
            if let Some(s) = (self.of)(f)? {
                sections.push((f, s));
            } else {
                let surface = face2::surface(self.b, f)?;
                prismatic &= matches!(
                    surface.and_then(AnalyticSupport::of),
                    Some(AnalyticSupport::Plane { .. })
                );
            }
        }
        let mut points = Vec::new();
        for id in self.b.vertices().ids() {
            points.push(self.flat(vertex::point(self.b, id)?));
        }
        let mut found = Vec::new();
        let mut add = |cover: Vec<Section>| {
            if cover.iter().all(|s| s.past(at) > -r) {
                found.push(cover);
            }
        };
        for &(f, s) in &sections {
            let open = sections
                .iter()
                .any(|&(g, t)| self.unmoved.contains(&g) && t.same(s, tol, self.slack));
            if open || s.same(own, tol, self.slack) {
                continue;
            }
            match s {
                Section::Line { n, c } => {
                    let outside = prismatic
                        && points.iter().all(|&p| dot(n, p) <= c + tol)
                        && sections.iter().all(|&(_, t)| match t {
                            Section::Line { .. } => true,
                            Section::Circle { at, r, .. } => dot(n, at) + r <= c + tol,
                        });
                    if outside {
                        add(vec![Section::Line { n, c: c - d }]);
                    }
                    // within `d` of the face on either side, over its own width
                    if let Some(ends) = self.ends(f, s)? {
                        let t = [-n[1], n[0]];
                        let low = ends
                            .iter()
                            .map(|&q| dot(t, q))
                            .fold(f64::INFINITY, f64::min);
                        let high = ends
                            .iter()
                            .map(|&q| dot(t, q))
                            .fold(f64::NEG_INFINITY, f64::max);
                        let between = ends.iter().any(|&q| {
                            let u = dot(t, q);
                            u > low + tol && u < high - tol
                        });
                        if high - low > tol && !between {
                            add(vec![
                                Section::Line { n, c: c - d },
                                Section::Line {
                                    n: n.map(|v| -v),
                                    c: -(c + d),
                                },
                                Section::Line { n: t, c: low },
                                Section::Line {
                                    n: t.map(|v| -v),
                                    c: -high,
                                },
                            ]);
                        }
                    }
                }
                Section::Circle {
                    at: centre,
                    r: radius,
                    out,
                } => {
                    // a post standing in the hole would have a vertex inside the circle
                    let empty = out < 0.0
                        && points.iter().all(|&p| {
                            let apart = sub(p, centre);
                            dot(apart, apart).sqrt() >= radius - tol
                        });
                    if empty && self.ends(f, s)?.is_some_and(|ends| ends.is_empty()) {
                        if let Some(grown) = s.inset(d, tol) {
                            add(vec![grown]);
                        }
                    }
                }
            }
        }
        Ok(found)
    }

    /// The points of the edges along `v` where the wall of face `f`, of section `wall`, ends
    /// sideways; none for a cylinder that goes all the way round. `None` where it does not stand
    /// whole over the heights `reach`: each other edge has to lie on a plane across `v`, at or
    /// beyond one of them.
    fn ends(&self, f: FaceId, wall: Section) -> Result<Option<Vec<P2>>> {
        let (b, tol) = (self.b, self.b.tolerance());
        let [_, _, v] = self.axes;
        let [from, to] = self.reach;
        let mut faces = vec![f];
        let mut ends = Vec::new();
        let [mut low, mut high] = [f64::INFINITY, f64::NEG_INFINITY];
        let mut at = 0;
        while let Some(&face) = faces.get(at) {
            self.k
                .check_cancelled("offset::offset_executive::short_wall")?;
            at += 1;
            for e in face_edges(b, face)? {
                let on = edge::faces(b, e, None)?;
                if on.len() > 2 {
                    return Ok(None);
                }
                let Some(&other) = on.iter().find(|&&g| g != face) else {
                    continue;
                };
                if faces.contains(&other) {
                    continue;
                }
                if (self.of)(other)?.is_some_and(|s| s.same(wall, tol, self.slack)) {
                    faces.push(other);
                    continue;
                }
                let surface = face2::surface(b, other)?;
                match surface.and_then(AnalyticSupport::of) {
                    Some(AnalyticSupport::Plane { placement, .. })
                        if placement.z_axis().cross(v).length() <= self.slack =>
                    {
                        let height = (placement.origin() - self.base).dot(v);
                        if height > from + tol && height < to - tol {
                            return Ok(None);
                        }
                        low = low.min(height);
                        high = high.max(height);
                    }
                    _ => match ruling(b, e)? {
                        Some((q, along, _)) if along.cross(v).length() <= self.slack => {
                            ends.push(self.flat(q));
                        }
                        _ => return Ok(None),
                    },
                }
            }
        }
        Ok((low <= from + tol && high >= to - tol).then_some(ends))
    }

    /// The points where the offset of the hole `own` meets another moved wall it has an edge
    /// with, on any piece of its wall, the edges at that point reaching over `reach`.
    fn leads(&self, own: Section, d: f64, parallel: f64) -> Result<Vec<P2>> {
        let (b, tol) = (self.b, self.b.tolerance());
        let [_, _, v] = self.axes;
        let Some(grown) = own.inset(d, tol) else {
            return Ok(Vec::new());
        };
        let mut met: Vec<(P2, [f64; 2])> = Vec::new();
        for f in b.faces().ids() {
            self.k
                .check_cancelled("offset::offset_executive::short_wall")?;
            if !(self.of)(f)?.is_some_and(|s| s.same(own, tol, self.slack)) {
                continue;
            }
            for e in face_edges(b, f)? {
                let Some((q, along, length)) = ruling(b, e)? else {
                    continue;
                };
                if along.cross(v).length() > self.slack {
                    continue;
                }
                let on = edge::faces(b, e, None)?;
                let Some(&other) = on.iter().find(|&&g| g != f) else {
                    continue;
                };
                let Some(wall) = (self.of)(other)? else {
                    continue;
                };
                if wall.same(own, tol, self.slack) || self.unmoved.contains(&other) {
                    continue;
                }
                let x = self.flat(q);
                let turn = cross(own.normal(x), wall.normal(x));
                if turn.is_nan() || turn.abs() <= parallel {
                    continue;
                }
                let Some(m) = wall.inset(d, tol).and_then(|w| grown.meet(w, turn)) else {
                    continue;
                };
                let start = (q - self.base).dot(v);
                let end = start + along.dot(v) * length;
                met.push((m, [start.min(end), start.max(end)]));
            }
        }
        met.sort_by(|a, c| a.1[0].total_cmp(&c.1[0]));
        let [from, to] = self.reach;
        Ok(met
            .iter()
            .filter(|&&(m, _)| {
                let reached = met.iter().fold(from, |reached, &(other, [start, end])| {
                    let apart = sub(m, other);
                    if dot(apart, apart).sqrt() <= tol && start <= reached + tol {
                        reached.max(end)
                    } else {
                        reached
                    }
                });
                reached >= to - tol
            })
            .map(|&(m, _)| m)
            .collect())
    }
}

/// Whether face `f` has edges with faces of section `wall`, connected to each other or not, that
/// together reach over the whole length of edge `over` along `v`. A separate hole on the same
/// cylinder, further along `v`, does not.
fn meets_along(
    b: &Brep,
    f: FaceId,
    wall: Section,
    of: &impl Fn(FaceId) -> Result<Option<Section>>,
    over: EdgeId,
    v: Vec3,
    slack: f64,
) -> Result<bool> {
    let tol = b.tolerance();
    let Some((base, _, _)) = ruling(b, over)? else {
        return Ok(false);
    };
    // where an edge along `v` starts and ends, measured along it from `base`
    let heights = |e: EdgeId| -> Result<Option<[f64; 2]>> {
        Ok(ruling(b, e)?.map(|(from, along, length)| {
            let start = (from - base).dot(v);
            let end = start + along.dot(v) * length;
            [start.min(end), start.max(end)]
        }))
    };
    let Some([low, high]) = heights(over)? else {
        return Ok(false);
    };
    let mut met = Vec::new();
    for e in face_edges(b, f)? {
        let Some((_, other)) = beyond(b, f, e, v, slack)? else {
            continue;
        };
        if of(other)?.is_some_and(|s| s.same(wall, tol, slack)) {
            met.extend(heights(e)?);
        }
    }
    met.sort_by(|a, c| a[0].total_cmp(&c[0]));
    let reached = met.into_iter().fold(low, |reached, [from, to]| {
        if from <= reached + tol {
            reached.max(to)
        } else {
            reached
        }
    });
    Ok(reached >= high - tol)
}

/// Whether the inset by `d` of wall `p` is empty between the neighbours beyond its opposite
/// edge uses `ua` and `ub` (the module notes), `parallel` the sine of the tangency tolerance.
///
/// # Errors
///
/// Those of the topology queries and the surface evaluations.
pub(super) fn closes(
    k: &Kernel,
    b: &Brep,
    p: FaceId,
    uses: [EdgeuseId; 2],
    d: f64,
    parallel: f64,
) -> Result<bool> {
    let Some(Across {
        edges: [e1, e2],
        faces: [f1, f2],
        wall,
        axes,
        origin,
        slack,
    }) = across(k, b, p, uses, parallel)?
    else {
        return Ok(false);
    };
    let tol = b.tolerance();
    if !wall.closes(d, tol, parallel) {
        return Ok(false);
    }
    let [n1, n2] = wall.beside;
    let [_, _, v] = axes;
    let of = |f| section(k, b, f, axes, origin, slack);
    let flat = |q: Point3| [(q - origin).dot(axes[0]), (q - origin).dot(axes[1])];
    // The walls beyond the two neighbours: where one of them comes back out past the pocket's
    // other end, the outline is not made right with this wall left out either, so the offset is
    // left to the refusal it has.
    for (e, f, hole) in [(e1, f1, n1), (e2, f2, n2)] {
        if !matches!(hole, Section::Circle { .. }) {
            continue;
        }
        for (near, q, w) in round_wall(k, b, f, hole, &of, v, slack)? {
            if near == e {
                continue;
            }
            let Some(short) = of(w)? else { continue };
            for (next, r, n) in round_wall(k, b, w, short, &of, v, slack)? {
                if next == near {
                    continue;
                }
                let Some(side) = of(n)? else { continue };
                if Wall::new(short, [hole, side], [flat(q), flat(r)], parallel)
                    .is_some_and(|w| w.comes_back_out(d, tol))
                {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// The edges along `v` round the whole wall that face `f`, of section `wall`, is part of, each
/// with a point of it and the face beyond. One wall can be several faces: a round hole is cut in
/// two along its seam where the seam is on the part of it that is left.
fn round_wall(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    wall: Section,
    of: &impl Fn(FaceId) -> Result<Option<Section>>,
    v: Vec3,
    slack: f64,
) -> Result<Vec<(EdgeId, Point3, FaceId)>> {
    let tol = b.tolerance();
    let mut faces = vec![f];
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&face) = faces.get(at) {
        k.check_cancelled("offset::offset_executive::short_wall")?;
        at += 1;
        for e in face_edges(b, face)? {
            let Some((q, other)) = beyond(b, face, e, v, slack)? else {
                continue;
            };
            if faces.contains(&other) {
                continue;
            }
            if of(other)?.is_some_and(|s| s.same(wall, tol, slack)) {
                faces.push(other);
            } else {
                out.push((e, q, other));
            }
        }
    }
    Ok(out)
}

/// A point of edge `e` of face `f` and the face across it, where the edge runs along `v`
/// within the sine `slack` and lies on one other face.
fn beyond(b: &Brep, f: FaceId, e: EdgeId, v: Vec3, slack: f64) -> Result<Option<(Point3, FaceId)>> {
    let Some((q, along, _)) = ruling(b, e)? else {
        return Ok(None);
    };
    let faces = edge::faces(b, e, None)?;
    let [a, c] = faces.as_slice() else {
        return Ok(None);
    };
    let other = if *a == f { *c } else { *a };
    Ok((other != f && along.cross(v).length() <= slack).then_some((q, other)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The issue's wall: the pocket's side x = 7.1 from its corner at y = 0 to the hole of
    /// radius 8 about (-0.3, 3.7). Inset by `d`, its ends are at y = -d and at
    /// 3.7 - sqrt((8 + d)^2 - (7.4 - d)^2), so it is empty from the `d` with
    /// (8 + d)^2 - (7.4 - d)^2 = (3.7 + d)^2, that is d^2 - 23.4 d + 4.45 = 0.
    #[test]
    fn a_pockets_short_side_beside_a_hole_closes_at_its_distance() {
        let corner = 3.7 - (64.0_f64 - 7.4 * 7.4).sqrt();
        let wall = |swap: bool| {
            let side = Section::Line {
                n: [1.0, 0.0],
                c: 7.1,
            };
            let bottom = Section::Line {
                n: [0.0, 1.0],
                c: 0.0,
            };
            let hole = Section::Circle {
                at: [-0.3, 3.7],
                r: 8.0,
                out: -1.0,
            };
            let q = [[7.1, 0.0], [7.1, corner]];
            if swap {
                Wall::new(side, [hole, bottom], [q[1], q[0]], 1e-3).unwrap()
            } else {
                Wall::new(side, [bottom, hole], q, 1e-3).unwrap()
            }
        };
        let event = (23.4 - (23.4_f64 * 23.4 - 4.0 * 4.45).sqrt()) / 2.0;
        for w in [wall(false), wall(true)] {
            assert!(!w.closes(event - 1e-4, 1e-6, 1e-3));
            assert!(w.closes(event + 1e-4, 1e-6, 1e-3));
            assert!(w.closes(3.6, 1e-6, 1e-3));
            let (length, _) = w.length(3.6, 1e-6).unwrap();
            let want = 3.7 - (11.6_f64 * 11.6 - 3.8 * 3.8).sqrt() + 3.6;
            assert!((length - want).abs() < 1e-9, "{length} not {want}");
        }
    }

    /// A hole of radius 6.4 about (-3.28, 6.3256) across the side x = 0 of a pocket whose
    /// bottom is y = 0. It reaches 0.0744 below the bottom, outside the pocket. Inset 4.6 its
    /// wall, 11 round, meets the side's at y = 6.3256 - sqrt(121 - 1.32^2) = -4.5949, above the
    /// corner at -4.6, and passes the bottom's at x = -3.28 - 1.277 and -3.28 + 1.277, both past
    /// the corner at -4.6. Inset 1, it meets the side's at -0.714 and stays above the bottom's
    /// beyond it: 6.3256 - 7.4 is -1.0744, at x = -3.28, before the corner at -1.
    #[test]
    fn a_hole_that_comes_back_out_past_the_corner_is_seen() {
        let side = Section::Line {
            n: [1.0, 0.0],
            c: 0.0,
        };
        let bottom = Section::Line {
            n: [0.0, 1.0],
            c: 0.0,
        };
        let hole = Section::Circle {
            at: [-3.28, 6.3256],
            r: 6.4,
            out: -1.0,
        };
        let corner = 6.3256 - (6.4_f64 * 6.4 - 3.28 * 3.28).sqrt();
        let up = Wall::new(side, [bottom, hole], [[0.0, 0.0], [0.0, corner]], 1e-3).unwrap();
        let down = Wall::new(side, [hole, bottom], [[0.0, corner], [0.0, 0.0]], 1e-3).unwrap();
        for w in [up, down] {
            assert!(w.comes_back_out(4.6, 1e-6));
            assert!(!w.comes_back_out(1.0, 1e-6));
            assert!(!w.closes(4.6, 1e-6, 1e-3));
            assert!(w.closes(3.0, 1e-6, 1e-3));
        }
    }

    /// The part of the disc of radius 2 about (0, 1) below y = 0 is 1 deep and reaches
    /// x = +-sqrt(3). Two discs of radius 1.5 about (+-1, -0.3) hold it only together: each
    /// misses the far end, and they cross at (0, -0.3 +- 1.118), above the line and below the
    /// part's lowest point y = -1, so the sliver under their lower crossing is inside neither
    /// only where y < -1.418. A side whose wall is y <= -0.5 holds the bottom alone.
    #[test]
    fn a_piece_of_a_hole_is_covered_by_two_walls_together() {
        let disc = |x: f64| {
            vec![Section::Circle {
                at: [x, -0.3],
                r: 1.5,
                out: -1.0,
            }]
        };
        let part = |covers: &[Vec<Section>], leads: &[P2]| {
            covered([0.0, 1.0], 2.0, [0.0, 1.0], 0.0, covers, leads, 1e-6)
        };
        assert!(part(&[disc(-1.0), disc(1.0)], &[]));
        assert!(!part(&[disc(-1.0)], &[]));
        assert!(!part(&[disc(1.0)], &[]));
        let below = |y: f64| {
            vec![Section::Line {
                n: [0.0, -1.0],
                c: -y,
            }]
        };
        assert!(!part(&[below(-0.5)], &[]));
        assert!(part(&[below(0.5)], &[]));
        assert!(!part(&[], &[]));
        // below y = -0.5 is held, which leaves a run down each side of the arc; each is led to
        // from its lower end, at x = +-sqrt(4 - 1.5^2)
        let x = 1.75_f64.sqrt();
        assert!(!part(&[below(-0.5)], &[[-x, -0.5]]));
        assert!(part(&[below(-0.5)], &[[-x, -0.5], [x, -0.5]]));
    }

    /// Two convex corners are a strip of the neighbours' wedge, two reentrant ones the end of a
    /// slot, which grows: neither is this event.
    #[test]
    fn a_wall_between_two_corners_of_one_kind_is_left_alone() {
        let side = Section::Line {
            n: [1.0, 0.0],
            c: 0.0,
        };
        let q = [[0.0, 0.0], [0.0, 1.0]];
        for s in [1.0, -1.0] {
            let below = Section::Line {
                n: [0.0, -s],
                c: 0.0,
            };
            let above = Section::Line { n: [0.0, s], c: s };
            assert!(Wall::new(side, [below, above], q, 1e-3).is_none());
        }
    }

    /// The short piece of a second hole's wall between a pocket's side and the first hole.
    #[test]
    fn a_short_round_wall_closes_too() {
        // the round wall of radius 5 about the origin, from the line y = 0 (the void above
        // it) to a hole of radius 3 that meets it 0.1 rad further on at a turn of 0.4 rad.
        // Inset by d, the ends are at the angles -asin(d / R) and, by the triangle of the two
        // centres, a - acos((D^2 + R^2 - r^2) / (2 D R)), with R = 5 + d and r = 3 + d
        let round = Section::Circle {
            at: [0.0, 0.0],
            r: 5.0,
            out: -1.0,
        };
        let line = Section::Line {
            n: [0.0, 1.0],
            c: 0.0,
        };
        let end = [5.0 * det::cos(0.1), 5.0 * det::sin(0.1)];
        let at = [end[0] + 3.0 * det::cos(0.5), end[1] + 3.0 * det::sin(0.5)];
        let hole = Section::Circle {
            at,
            r: 3.0,
            out: -1.0,
        };
        let w = Wall::new(round, [line, hole], [[5.0, 0.0], end], 1e-3).unwrap();
        let apart = dot(at, at).sqrt();
        for d in [0.0_f64, 0.1, 0.5, 2.0] {
            let (big, small) = (5.0 + d, 3.0 + d);
            let second = det::atan2(at[1], at[0])
                - det::acos((apart * apart + big * big - small * small) / (2.0 * apart * big));
            let want = big * (second + det::asin(d / big));
            let (length, _) = w.length(d, 1e-6).unwrap();
            assert!((length - want).abs() < 1e-9, "{d}: {length} not {want}");
            assert_eq!(w.closes(d, 1e-6, 1e-3), want < 0.0, "{d}");
        }
    }
}
