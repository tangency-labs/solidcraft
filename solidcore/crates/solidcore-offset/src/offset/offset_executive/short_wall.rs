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
//! **In the order they go** (solidcraft#37404). A wall can stand beside another one that closes
//! first: past that distance it runs to the wall beyond, at another corner, and what its old
//! corner does no longer counts. Two slots that cross at a small angle leave a short side whose
//! corner runs along the next side so fast that this one, read against it, would be gone long
//! before it is. So a wall found to close is asked again beside its neighbours that close too,
//! taking out the first one each time ([`outlives`]), and stays where it is left at `d`.
//!
//! **A body that grows** (solidcraft#37404), such as a closed cavity taken as a solid of its own
//! (`by_shell`): with the void and the material changed over it is a cavity in a block, and its
//! walls close as that one's do ([`Section::flipped`]).
//!
//! **A hole that comes back out** (solidcraft#37123). With some of P' left, the hole's wall,
//! moved in, can still cross the line or circle of the side beyond P's reentrant corner twice
//! past that corner: a second piece of the hole's wall belongs to the outline there. Where the hole
//! and that side do not meet, no edge of the body leads to it, so it is not made and the offset is
//! refused. Where the side meets the hole's cylinder, if only with a piece of the hole's wall apart
//! from the one across P (a hole through two neighbouring sides, the corner between them left
//! standing), that edge leads to it.
//!
//! **Where that piece is wall already**, it is no part of the outline and leaving it out loses
//! nothing: its arc can lie past the inset of a side on the body's outside, within `d` of a flat
//! or round wall, inside a round hole grown by `d`, inside a pocket, or at a pocket's corner, or
//! in several of these together ([`covered`]). At a corner of the void between two flat sides the
//! moved sides meet in a point, so what lies between the ends of their two strips is wall up to
//! there: a kite, the `d` by `d` square where the corner is square ([`kite`]). At a rounded
//! corner the round wall's own strip lies between the two. At a corner of the material the two
//! strips overlap, and nothing is added.
//!
//! **Over which heights.** The piece stands between the caps of the hole's wall, moved: from
//! `d` above the underside of a closed plate, from the opening itself where that side is open,
//! and from `d` below its floor where the hole is blind. It is missing only as high as the side
//! beyond the corner stands, moved too: under the moved floor of a blind pocket the hole's circle
//! is whole. A wall covers it if it stands over those heights, and it goes on for `d` below its
//! own floor (or above its own ceiling), where the
//! moved floor is ([`stretches`]). Which end is up plays no part: a cap moves against its normal.
//!
//! Nor is the piece lost where a part of the arc that nothing holds ends where the hole meets another wall
//! in an edge: the offset reaches it from there. Only past a straight side of the pocket is this
//! judged; anything else stays refused.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::collections::BTreeSet;
use std::f64::consts::PI;

use super::consumed::plane;
use super::eliminated_strip::neighbour;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::surface::implicit::AnalyticSupport;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu;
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
enum Section {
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

    /// The same line or circle with the void and the material changed over.
    fn flipped(self) -> Self {
        match self {
            Self::Line { n, c } => Self::Line {
                n: n.map(|v| -v),
                c: -c,
            },
            Self::Circle { at, r, out } => Self::Circle { at, r, out: -out },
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

    fn normal(self, x: P2) -> P2 {
        match self {
            Self::Line { n, .. } => n,
            Self::Circle { at, r, out } => sub(x, at).map(|v| v * out / r),
        }
    }

    /// How far `x` lies past a side's line, out of the material, inside a hole's circle or
    /// outside a boss's: into the wall of a section already inset.
    fn past(self, x: P2) -> f64 {
        match self {
            Self::Line { n, c } => dot(n, x) - c,
            Self::Circle { at, r, out } => {
                let apart = sub(x, at);
                let inside = r - dot(apart, apart).sqrt();
                if out > 0.0 {
                    -inside
                } else {
                    inside
                }
            }
        }
    }

    /// Where `x` stands along it: the length along the line, a quarter turn on from its normal,
    /// or the angle round the circle.
    fn along(self, x: P2) -> f64 {
        match self {
            Self::Line { n, .. } => dot([-n[1], n[0]], x),
            Self::Circle { at, .. } => det::atan2(x[1] - at[1], x[0] - at[0]),
        }
    }

    /// The point of it at `along` ([`Self::along`]).
    fn point(self, along: f64) -> P2 {
        match self {
            Self::Line { n, c } => [c * n[0] - along * n[1], c * n[1] + along * n[0]],
            Self::Circle { at, r, .. } => {
                let (sin, cos) = det::sin_cos(along);
                [at[0] + r * cos, at[1] + r * sin]
            }
        }
    }

    /// The length `tol` as a step of [`Self::along`].
    fn step(self, tol: f64) -> f64 {
        match self {
            Self::Line { .. } => tol,
            Self::Circle { r, .. } => tol / r,
        }
    }

    /// Whether the span `[from, to]` of [`Self::along`], widened by `slack`, holds `along`: on a
    /// circle in any turn of it.
    fn spans(self, [from, to]: [f64; 2], along: f64, slack: f64) -> bool {
        match self {
            Self::Line { .. } => along >= from - slack && along <= to + slack,
            Self::Circle { .. } => {
                (along - (from - slack)).rem_euclid(2.0 * PI) <= to - from + 2.0 * slack
            }
        }
    }

    /// The span from the point `a` over `mid` to `b`, in either order; `None` where it is no
    /// longer than `tol`.
    fn span(self, a: P2, mid: P2, b: P2, tol: f64) -> Option<[f64; 2]> {
        let (from, to) = (self.along(a), self.along(b));
        let span = match self {
            Self::Line { .. } => [from.min(to), from.max(to)],
            Self::Circle { .. } => {
                let (ends, half) = (sub(a, b), sub(a, mid));
                if dot(ends, ends).sqrt() <= tol && dot(half, half).sqrt() > tol {
                    // all the way round
                    [from, from + 2.0 * PI]
                } else {
                    let sweep = (to - from).rem_euclid(2.0 * PI);
                    if (self.along(mid) - from).rem_euclid(2.0 * PI) < sweep {
                        [from, from + sweep]
                    } else {
                        [to, to + 2.0 * PI - sweep]
                    }
                }
            }
        };
        (span[1] - span[0] > self.step(tol)).then_some(span)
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
/// region of wall, the points past all its sections ([`Section::past`]); what is void in
/// `outline` already is held as well.
///
/// The arc is cut at every line and circle of the covers. A run of it that no cover holds has
/// to end at one of `leads`, where the offset builds the hole's wall from another wall. With no
/// such run, the whole piece between the arc and the line has to be held, alone or together:
/// what no cover holds would be bounded by pieces of the arc, of the line and of the covers' own
/// lines and circles, so each such piece has to lie more than `tol` inside a cover.
fn covered(
    at: P2,
    r: f64,
    n: P2,
    c: f64,
    covers: &[Vec<Section>],
    outline: Option<&Outline>,
    leads: &[P2],
    tol: f64,
) -> bool {
    let arc = Section::Circle { at, r, out: -1.0 };
    let chord = Section::Line { n, c };
    let Some([end, _]) = arc.crossings(chord) else {
        return false;
    };
    let holds = |m: P2| {
        covers
            .iter()
            .any(|cover| cover.iter().all(|s| s.past(m) > tol))
            || outline.is_some_and(|o| o.void(m, tol))
    };
    // where a wall stands the void ends, so the pieces are cut there too
    let walls = outline.map_or(&[][..], |o| o.walls.as_slice());
    let curves: Vec<Section> = [arc, chord]
        .into_iter()
        .chain(covers.iter().flatten().copied())
        .chain(
            walls
                .iter()
                .map(|w| w.section)
                .filter(|s| s.past(at).abs() < r),
        )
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

/// An edge of a wall on a flat cap across it: where the wall starts or ends in height.
#[derive(Clone, Copy, Debug)]
struct Rim {
    /// The part of the wall's section it runs over ([`Section::along`]).
    span: [f64; 2],
    height: f64,
    /// The height the cap is at once moved into the material.
    moved: f64,
}

/// An edge along the walls where one of them ends sideways.
#[derive(Clone, Copy, Debug)]
struct Corner {
    at: P2,
    /// The wall beyond it, as it is and moved; `None` where that is no plane or cylinder.
    beyond: Option<[Section; 2]>,
}

/// A wall of the body, all the connected faces on one plane or cylinder.
struct Standing {
    section: Section,
    rims: Vec<Rim>,
    corners: Vec<Corner>,
    /// The parts of its section over which it covers the piece ([`stretches`]).
    stretches: Vec<[f64; 2]>,
}

/// A part of a wall between two neighbouring ends of its rims, and the pairs of rims it stands
/// between there, from the lowest up: none in a gap of the wall, and `None` where the rims don't
/// pair up or two are at one height.
struct Storeys {
    part: [f64; 2],
    pairs: Option<Vec<[Rim; 2]>>,
}

/// The wall of `section` read along it: seen up the wall, its `rims` start it and end it in turn.
fn storeys(section: Section, rims: &[Rim], tol: f64) -> Vec<Storeys> {
    let step = section.step(tol);
    let round = matches!(section, Section::Circle { .. });
    let mut cuts: Vec<f64> = rims
        .iter()
        .flat_map(|rim| rim.span)
        .map(|u| if round { u.rem_euclid(2.0 * PI) } else { u })
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|b, a| *b - *a <= step);
    let turn = cuts.first().filter(|_| round).map(|a| a + 2.0 * PI);
    let ends = cuts.iter().skip(1).copied().chain(turn);
    cuts.iter()
        .zip(ends)
        .filter(|&(&a, b)| b - a > step)
        .map(|(&a, b)| {
            let mid = 0.5 * (a + b);
            let mut here: Vec<Rim> = rims
                .iter()
                .copied()
                .filter(|rim| section.spans(rim.span, mid, 0.0))
                .collect();
            here.sort_by(|p, q| p.height.total_cmp(&q.height));
            let apart = here
                .iter()
                .zip(here.iter().skip(1))
                .all(|(p, q)| q.height - p.height > tol);
            let floors = here.iter().step_by(2);
            let tops = here.iter().skip(1).step_by(2);
            let pairs = (apart && floors.len() == tops.len())
                .then(|| floors.zip(tops).map(|(&low, &high)| [low, high]).collect());
            Storeys {
                part: [a, b],
                pairs,
            }
        })
        .collect()
}

/// The parts of the wall of `section` that are wall over all the heights `[from, to]`, once the
/// caps it ends at in `rims` are moved: past a floor or a ceiling it goes on as far as that
/// moves, and an edge at the underside or the top of the body is where it ends.
fn stretches(section: Section, rims: &[Rim], [from, to]: [f64; 2], tol: f64) -> Vec<[f64; 2]> {
    let step = section.step(tol);
    let mut out: Vec<[f64; 2]> = Vec::new();
    for Storeys { part, pairs } in storeys(section, rims, tol) {
        let [a, b] = part;
        if !pairs.iter().flatten().any(|[low, high]| {
            low.height.min(low.moved) <= from + tol && high.height.max(high.moved) >= to - tol
        }) {
            continue;
        }
        match out.last_mut() {
            Some(last) if a - last[1] <= step => last[1] = b,
            _ => out.push([a, b]),
        }
    }
    // the one that ends where the first starts, a turn on, is one with it
    if let (Section::Circle { .. }, [first, .., last]) = (section, out.as_slice()) {
        if first[0] + 2.0 * PI - last[1] <= step {
            let joined = [last[0], first[1] + 2.0 * PI];
            out.pop();
            if let Some(start) = out.first_mut() {
                *start = joined;
            }
        }
    }
    out
}

/// What lies within `d` of the part `[low, high]` of a flat wall, on either side of it.
fn strip(n: P2, c: f64, [low, high]: [f64; 2], d: f64) -> Vec<Section> {
    let t = [-n[1], n[0]];
    vec![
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
    ]
}

/// What lies within `d` of the part `[from, to]` of a round wall, on either side of it, between
/// the rays from its axis through its ends. More than half a turn is given in three pieces that
/// overlap, since two rays only bound less.
fn bands(at: P2, r: f64, [from, to]: [f64; 2], d: f64, tol: f64) -> Vec<Vec<Section>> {
    let mut ring = vec![Section::Circle {
        at,
        r: r + d,
        out: -1.0,
    }];
    if r - d > tol {
        ring.push(Section::Circle {
            at,
            r: r - d,
            out: 1.0,
        });
    }
    let sweep = to - from;
    if sweep >= 2.0 * PI - tol / r {
        return vec![ring];
    }
    let parts = if sweep <= 0.9 * PI {
        vec![[from, to]]
    } else {
        [0.0, 0.25, 0.5]
            .map(|s| [from + s * sweep, from + (s + 0.5) * sweep])
            .to_vec()
    };
    parts
        .into_iter()
        .map(|[a, b]| {
            let ((sa, ca), (sb, cb)) = (det::sin_cos(a), det::sin_cos(b));
            let rays = [[-sa, ca], [sb, -cb]].map(|n| Section::Line { n, c: dot(n, at) });
            ring.iter().copied().chain(rays).collect()
        })
        .collect()
}

/// The end `q` of a flat wall on the line `n . x = c`, the unit direction `into` the wall from
/// there, and all the corners of that wall.
struct End<'a> {
    n: P2,
    c: f64,
    q: P2,
    into: P2,
    corners: &'a [Corner],
}

/// The wall beyond the strips of two flat sides at the corner of the void they share: the kite
/// between the ends of the strips and the moved sides, which meet in a point. `None` where they
/// share no such corner, or where one of the moved sides ends before it reaches that point.
fn kite(a: &End<'_>, b: &End<'_>, d: f64, tol: f64, parallel: f64) -> Option<Vec<Section>> {
    let apart = sub(a.q, b.q);
    if dot(apart, apart).sqrt() > tol
        || cross(a.n, b.n).abs() <= parallel
        || dot(a.n, b.into) <= 0.0
        || dot(b.n, a.into) <= 0.0
    {
        return None;
    }
    let [first, second] = [a, b].map(|e| Section::Line { n: e.n, c: e.c - d });
    let [tip, _] = first.crossings(second)?;
    for (end, line) in [(a, first), (b, second)] {
        for corner in end.corners {
            let away = sub(corner.at, end.q);
            if dot(away, away).sqrt() <= tol {
                continue;
            }
            let [beyond, moved] = corner.beyond?;
            let turn = cross(end.n, beyond.normal(corner.at));
            let reached = if turn.abs() <= parallel {
                // tangent there: that end moves along the normal
                corner.at
            } else {
                line.meet(moved, turn)?
            };
            let left = dot(sub(reached, tip), end.into);
            if left.is_nan() || left <= tol {
                return None;
            }
        }
    }
    let beyond = |e: &End<'_>| Section::Line {
        n: e.into.map(|v| -v),
        c: -dot(e.into, e.q),
    };
    Some(vec![first, second, beyond(a), beyond(b)])
}

/// Every wall of a body whose other faces are all flat and across the walls: its section at any
/// height is bounded by these walls alone.
struct Outline {
    walls: Vec<Standing>,
}

impl Outline {
    /// Whether `m` is void over all the heights of the piece: seen from it in some direction,
    /// the first wall stands over those heights and has its void on this side, or there is
    /// none. Nothing at any height crosses the way there.
    fn void(&self, m: P2, tol: f64) -> bool {
        (0..8).any(|i| {
            let (sin, cos) = det::sin_cos(0.3 + 0.25 * PI * f64::from(i));
            self.sees_void(m, [cos, sin], tol)
        })
    }

    /// [`Self::void`] along the unit direction `dir`; `false` where the way passes the end of a
    /// wall, or grazes a round one, so close that it isn't clear what it meets.
    fn sees_void(&self, m: P2, dir: P2, tol: f64) -> bool {
        let across = [-dir[1], dir[0]];
        let ray = Section::Line {
            n: across,
            c: dot(across, m),
        };
        // how far along the way an end is passed, and a wall met
        let mut passed = f64::INFINITY;
        let mut met: Vec<(f64, bool, bool)> = Vec::new();
        for wall in &self.walls {
            let s = wall.section;
            let step = s.step(tol);
            if let Section::Circle { at, r, .. } = s {
                if (ray.past(at).abs() - r).abs() <= tol {
                    return false;
                }
            }
            for x in wall.rims.iter().flat_map(|rim| rim.span) {
                let v = sub(s.point(x), m);
                let ahead = dot(v, dir);
                if cross(dir, v).abs() <= tol && ahead >= -tol {
                    passed = passed.min(ahead);
                }
            }
            for x in ray.crossings(s).into_iter().flatten() {
                let ahead = dot(sub(x, m), dir);
                if !ahead.is_finite() || ahead < -tol {
                    continue;
                }
                let u = s.along(x);
                if wall.rims.iter().any(|rim| s.spans(rim.span, u, step)) {
                    let stands = wall.stretches.iter().any(|&part| s.spans(part, u, 0.0));
                    met.push((ahead, dot(s.normal(x), dir) < 0.0, stands));
                }
            }
        }
        let first = met.iter().map(|w| w.0).fold(f64::INFINITY, f64::min);
        if first <= tol || (passed.is_finite() && passed <= first + tol) {
            return false;
        }
        met.retain(|w| w.0 <= first + tol);
        met.is_empty() || (met.iter().all(|w| w.1) && met.iter().any(|w| w.2))
    }
}

/// The wall's section between its two corners.
struct Wall {
    p: Section,
    beside: [Section; 2],
    /// The turns from the wall's normal to each neighbour's at their corner.
    turns: [f64; 2],
    /// Which corner is reentrant.
    reentrant: usize,
    /// Whether the other one is convex.
    mixed: bool,
    /// The middle of the wall, and the direction there from the first corner to the second.
    middle: P2,
    along: P2,
}

impl Wall {
    /// Reads the wall between the corners `q`; `None` where the corners are not one reentrant
    /// and one convex, or one of them is no crossing beyond the sine `parallel`.
    fn new(p: Section, beside: [Section; 2], q: [P2; 2], parallel: f64) -> Option<Self> {
        Self::between(p, beside, q, parallel).filter(|w| w.mixed)
    }

    /// Reads the wall between the corners `q`, of whatever kind they are; `None` where one of
    /// them is no crossing beyond the sine `parallel`.
    fn between(p: Section, beside: [Section; 2], q: [P2; 2], parallel: f64) -> Option<Self> {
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
        Some(Self {
            p,
            beside,
            turns,
            reentrant: usize::from(reentrant[1]),
            mixed: reentrant[0] != reentrant[1],
            middle,
            along,
        })
    }

    /// The same wall with the void and the material changed over ([`Section::flipped`]).
    fn flipped(self) -> Self {
        Self {
            p: self.p.flipped(),
            beside: self.beside.map(Section::flipped),
            reentrant: 1 - self.reentrant,
            ..self
        }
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

    /// The inset up to `d` at which the wall has shrunk to a point, and that point; `None`
    /// where some of it is left at `d`.
    fn event(&self, d: f64, tol: f64) -> Option<(f64, P2)> {
        let ((open, _), (shut, _)) = (self.length(0.0, tol)?, self.length(d, tol)?);
        if open <= tol || shut > -tol {
            return None;
        }
        let (mut lo, mut hi) = (0.0, d);
        for _ in 0..EVENT_STEPS {
            let mid = 0.5 * (lo + hi);
            match self.length(mid, tol)? {
                (l, _) if l > 0.0 => lo = mid,
                _ => hi = mid,
            }
        }
        let (_, x) = self.length(hi, tol)?;
        Some((hi, x))
    }

    /// Whether nothing of the wall is left at the inset `d` and its neighbours meet there.
    fn closes(&self, d: f64, tol: f64, parallel: f64) -> bool {
        self.meeting(d, tol, parallel).is_some()
    }

    /// Where the neighbours' insets by `d` meet once nothing of the wall is left between them,
    /// and the turn from the first's normal to the second's there; `None` where some is left.
    fn meeting(&self, d: f64, tol: f64, parallel: f64) -> Option<(P2, f64)> {
        let (hi, x) = self.event(d, tol)?;
        let at = |d| Some((self.beside[0].inset(d, tol)?, self.beside[1].inset(d, tol)?));
        let ((a, b), (a1, b1)) = (at(hi)?, at(d)?);
        let turn = cross(a.normal(x), b.normal(x));
        if turn.is_nan() || turn.abs() <= parallel {
            return None;
        }
        let m = a1.meet(b1, turn)?;
        let sine = cross(a1.normal(m), b1.normal(m));
        (sine.abs() > parallel).then_some((m, turn))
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

/// A wall between two of its straight edges, read as its section across them.
struct Read {
    wall: Wall,
    /// The section's two axes and the direction of the edges.
    axes: [Vec3; 3],
    /// The section's origin, a point of the first edge.
    origin: Point3,
    /// The sine within which directions count as one: over the longer edge they drift apart by
    /// the body's tolerance at most.
    slack: f64,
    /// Each edge's two ends, as heights along `axes[2]` from `origin`, the lower first.
    spans: [[f64; 2]; 2],
}

impl Read {
    /// Wall `p` between its edges `e1` and `e2`, the faces `f1` and `f2` beyond them; `None`
    /// where the edges are not two parallel lines, a face is no plane or cylinder along them, or
    /// the corners are not one reentrant and one convex.
    fn of(
        k: &Kernel,
        b: &Brep,
        p: FaceId,
        [(e1, f1), (e2, f2)]: [(EdgeId, FaceId); 2],
        parallel: f64,
    ) -> Result<Option<Self>> {
        let (Some((q1, v, l1)), Some((q2, v2, l2))) = (ruling(b, e1)?, ruling(b, e2)?) else {
            return Ok(None);
        };
        let slack = b.tolerance() / l1.max(l2);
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
        let flat = |q: Point3| [(q - q1).dot(axes[0]), (q - q1).dot(axes[1])];
        let from = (q2 - q1).dot(v);
        let to = from + l2 * v.dot(v2).signum();
        Ok(
            Wall::new(wall, [n1, n2], [[0.0, 0.0], flat(q2)], parallel).map(|wall| Self {
                wall,
                axes,
                origin: q1,
                slack,
                spans: [[0.0, l1], [from.min(to), from.max(to)]],
            }),
        )
    }
}

/// A wall that closes up at an inset ([`closing`]), where it stands between two of its edges
/// that run beside each other: over a part of their length only, it can go on elsewhere.
#[derive(Clone, Debug)]
pub(super) struct Closing {
    /// The wall's reentrant corner, its convex corner and the point where the neighbour beyond
    /// the first, carried on, meets the other: on the section at the lower end of the part of
    /// the edges that run beside each other.
    pub corners: [Point3; 3],
    /// The direction of the edges.
    pub along: Vec3,
    /// How far they run beside each other.
    pub height: f64,
    /// Where the neighbours' insets meet, on the same section.
    pub met: Point3,
    /// The neighbour beyond the convex corner.
    pub beside: FaceId,
    /// The unit directions the two neighbours run on in past `corners[2]`.
    pub on: [Vec3; 2],
    /// The sine within which directions count as one.
    pub slack: f64,
    /// The area of the section between the wall and its neighbours carried on, where the triangle
    /// of `corners` holds it and nothing more of the material: between three planes, or two and
    /// a hole beyond the convex corner.
    pub sliver: Option<f64>,
}

/// The wall `p` between its edges `e1` and `e2` (the faces `f1` and `f2` beyond them), where they
/// run beside each other and its inset by `d` there is empty; `None` where it is not.
///
/// # Errors
///
/// Those of the topology queries and the surface evaluations.
pub(super) fn closing(
    k: &Kernel,
    b: &Brep,
    p: FaceId,
    beyond: [(EdgeId, FaceId); 2],
    d: f64,
    parallel: f64,
) -> Result<Option<Closing>> {
    let Some(read) = Read::of(k, b, p, beyond, parallel)? else {
        return Ok(None);
    };
    let tol = b.tolerance();
    let [s1, s2] = read.spans;
    let (low, high) = (s1[0].max(s2[0]), s1[1].min(s2[1]));
    if high - low <= tol {
        return Ok(None);
    }
    let wall = &read.wall;
    let (Some((met, turn)), Some((_, first)), [a, b]) = (
        wall.meeting(d, tol, parallel),
        wall.length(0.0, tol),
        wall.beside,
    ) else {
        return Ok(None);
    };
    let (Some(second), Some(tip)) = (wall.p.meet(b, wall.turns[1]), a.meet(b, turn)) else {
        return Ok(None);
    };
    let (mut ends, mut sides) = ([first, second], [a, b]);
    let [(_, f1), (_, f2)] = beyond;
    let beside = if wall.reentrant == 1 { f1 } else { f2 };
    if wall.reentrant == 1 {
        ends.reverse();
        sides.reverse();
    }
    let [x, y, v] = read.axes;
    let lift = |q: P2| read.origin + x * q[0] + y * q[1] + v * low;
    let turned = |q: P2| x * q[0] + y * q[1];
    let mut on = [Vec3::ZERO; 2];
    for (out, (side, from)) in on.iter_mut().zip(sides.iter().zip(ends)) {
        let n = side.normal(tip);
        let t = [-n[1], n[0]];
        let sense = if dot(t, sub(tip, from)) < 0.0 {
            -1.0
        } else {
            1.0
        };
        *out = turned(t.map(|c| c * sense));
    }
    let area = cross(sub(ends[1], ends[0]), sub(tip, ends[0])).abs() / 2.0;
    let sliver = match (wall.p, sides) {
        (Section::Line { .. }, [Section::Line { .. }, Section::Line { .. }]) => Some(area),
        (Section::Line { .. }, [Section::Line { .. }, Section::Circle { r, out, .. }])
            if out < 0.0 =>
        {
            let c = sub(tip, ends[1]);
            let half = det::asin((dot(c, c).sqrt() / (2.0 * r)).min(1.0));
            Some(area - r * r * (half - det::sin(half) * det::cos(half)))
        }
        _ => None,
    };
    Ok(Some(Closing {
        corners: [lift(ends[0]), lift(ends[1]), lift(tip)],
        along: v,
        height: high - low,
        met: lift(met),
        beside,
        on,
        slack: read.slack,
        sliver: sliver.filter(|s| *s > 0.0),
    }))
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
    let Some(read) = Read::of(k, b, p, [(e1, f1), (e2, f2)], parallel)? else {
        return Ok(None);
    };
    Ok(Some(Across {
        edges: [e1, e2],
        faces: [f1, f2],
        wall: read.wall,
        axes: read.axes,
        origin: read.origin,
        slack: read.slack,
    }))
}

/// The side beyond the reentrant corner of wall `p` that the hole across `p` comes back out
/// past, some of `p` left at the inset `d` (the module notes); `None` where there is none. A
/// hole that already meets that side has an edge with it, and its wall is trimmed there: an edge
/// of the piece of its wall across `p`, or of another piece on the same cylinder. Nor is there
/// one where the piece of the hole's circle past a straight side is wall already, or reached
/// from another wall the hole meets (the module notes); the faces of `unmoved` are the openings,
/// which are wall of nothing.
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
) -> Result<Option<FaceId>> {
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
    // only a straight side is judged so far: past a round one the hole stays refused
    let (Some(Section::Line { n, c }), Some(Section::Circle { at, r, .. })) =
        (next.inset(d, tol), hole.inset(d, tol))
    else {
        return Ok(Some(side));
    };
    let Some((base, along, length)) = ruling(b, hole_edge)? else {
        return Ok(Some(side));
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
        d,
    };
    // Past the ends of the side, moved, the hole's circle is whole and nothing is missing there.
    let heights = match (walls.heights(hole_face, hole)?, walls.heights(side, next)?) {
        (Some([low, high]), Some([from, to])) if from.max(low) < to.min(high) - tol => {
            Some([from.max(low), to.min(high)])
        }
        (hole_heights, _) => hole_heights,
    };
    let Covers {
        mut regions,
        more,
        outline,
    } = walls.covers(hole, heights, at, r, parallel)?;
    let leads = walls.leads(hole, parallel)?;
    // By the walls' own strips first: a lead is where one of them ends, and a region that goes
    // on past it would leave the open part of the arc ending short of it.
    if covered(at, r, n, c, &regions, None, &leads, tol) {
        return Ok(None);
    }
    regions.extend(more);
    let whole = covered(at, r, n, c, &regions, outline.as_ref(), &leads, tol);
    Ok((!whole).then_some(side))
}

/// What is wall round a piece of a hole's circle once the body is inset, each region the points
/// past all its sections.
struct Covers {
    /// Past the body's outside, along its flat walls and in its round holes.
    regions: Vec<Vec<Section>>,
    /// Along its other round walls, at the walls' ends and at the pockets' corners.
    more: Vec<Vec<Section>>,
    /// What is void already, where the body's walls tell it.
    outline: Option<Outline>,
}

/// What it takes to read the walls round a piece of a hole's circle in a body inset by `d`. The
/// hole's edge beside the piece stands over the heights `reach` above `base`.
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
    d: f64,
}

impl<F: Fn(FaceId) -> Result<Option<Section>>> Walls<'_, F> {
    fn flat(&self, q: Point3) -> P2 {
        let [x, y, _] = self.axes;
        [(q - self.origin).dot(x), (q - self.origin).dot(y)]
    }

    /// The heights the wall `own` that face `f` is part of stands over beside the piece: between
    /// its caps, once moved, taken all along it. `None` where its other edges are not all on such
    /// caps, or don't tell its height.
    fn heights(&self, f: FaceId, own: Section) -> Result<Option<[f64; 2]>> {
        let tol = self.b.tolerance();
        let [low, high] = self.reach;
        let Some((wall, _)) = self.standing(f, own)? else {
            return Ok(None);
        };
        let Some(pairs) = storeys(own, &wall.rims, tol)
            .into_iter()
            .map(|s| s.pairs)
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let [from, to] = pairs
            .into_iter()
            .flatten()
            .filter(|[floor, top]| floor.height < high - tol && top.height > low + tol)
            .fold(
                [f64::INFINITY, f64::NEG_INFINITY],
                |[a, b], [floor, top]| [a.min(floor.moved), b.max(top.moved)],
            );
        Ok((from.is_finite() && to.is_finite()).then_some([from, to]))
    }

    /// The regions that are wall once the body is inset, of those that reach the disc of radius
    /// `r` about `at`, over the heights `heights`: what lies past a side on the body's outside
    /// or in a round hole other than `own`, grown, what is within `d` of a wall, and the kites
    /// at the pockets' corners. Without `heights` a wall has to stand, unmoved, over the whole
    /// edge beside the piece.
    fn covers(
        &self,
        own: Section,
        heights: Option<[f64; 2]>,
        at: P2,
        r: f64,
        parallel: f64,
    ) -> Result<Covers> {
        let (tol, d) = (self.b.tolerance(), self.d);
        let [_, _, v] = self.axes;
        let faces: Vec<FaceId> = self.b.faces().ids().collect();
        let mut sections = Vec::new();
        // a side is judged to be on the outside by planes and cylinders along `v` alone
        let mut prismatic = true;
        // and what is void by walls along `v` and caps across it alone
        let mut upright = true;
        for &f in &faces {
            self.k
                .check_cancelled("offset::offset_executive::short_wall")?;
            if let Some(s) = (self.of)(f)? {
                sections.push((f, s));
            } else {
                let cap = plane(self.b, f)?;
                prismatic &= cap.is_some();
                upright &= cap.is_some_and(|p| p.normal.cross(v).length() <= self.slack);
            }
        }
        let mut points = Vec::new();
        for id in self.b.vertices().ids() {
            points.push(self.flat(vertex::point(self.b, id)?));
        }
        let covers_nothing = |s: Section| {
            s.same(own, tol, self.slack)
                || sections
                    .iter()
                    .any(|&(g, t)| self.unmoved.contains(&g) && t.same(s, tol, self.slack))
        };

        let mut found = Vec::new();
        for &(_, s) in &sections {
            let Section::Line { n, c } = s else { continue };
            let outside = prismatic
                && points.iter().all(|&p| dot(n, p) <= c + tol)
                && sections.iter().all(|&(_, t)| match t {
                    Section::Line { .. } => true,
                    Section::Circle { at, r, .. } => dot(n, at) + r <= c + tol,
                });
            if outside && !covers_nothing(s) {
                found.push(vec![Section::Line { n, c: c - d }]);
            }
        }

        let mut walls = Vec::new();
        let mut seen: BTreeSet<FaceId> = BTreeSet::new();
        for &(f, s) in &sections {
            if seen.contains(&f) {
                continue;
            }
            if let Some((mut wall, faces)) = self.standing(f, s)? {
                seen.extend(faces);
                if heights.is_none() {
                    for rim in &mut wall.rims {
                        rim.moved = rim.height;
                    }
                }
                wall.stretches = stretches(s, &wall.rims, heights.unwrap_or(self.reach), tol);
                walls.push(wall);
            } else {
                upright = false;
            }
        }

        let mut more = Vec::new();
        let mut ends = Vec::new();
        for wall in &walls {
            let s = wall.section;
            if covers_nothing(s) {
                continue;
            }
            for &part in &wall.stretches {
                let [from, to] = part.map(|u| s.point(u));
                match s {
                    Section::Line { n, c } => {
                        found.push(strip(n, c, part, d));
                        let t = [-n[1], n[0]];
                        for (q, into) in [(from, t), (to, t.map(|v| -v))] {
                            ends.push(End {
                                n,
                                c,
                                q,
                                into,
                                corners: &wall.corners,
                            });
                        }
                    }
                    Section::Circle {
                        at: centre,
                        r: radius,
                        out,
                    } => {
                        more.extend(bands(centre, radius, part, d, tol));
                        // a post standing in the hole would have a vertex inside the circle
                        let empty = out < 0.0
                            && part[1] - part[0] >= 2.0 * PI - s.step(tol)
                            && points.iter().all(|&p| {
                                let apart = sub(p, centre);
                                dot(apart, apart).sqrt() >= radius - tol
                            });
                        if empty {
                            found.extend(s.inset(d, tol).map(|grown| vec![grown]));
                        }
                    }
                }
                // within `d` of its ends: the strips of two walls that go on from each other
                // there only touch, on the line between them
                for at in [from, to] {
                    more.push(vec![Section::Circle {
                        at,
                        r: d,
                        out: -1.0,
                    }]);
                }
            }
        }
        for (i, a) in ends.iter().enumerate() {
            self.k
                .check_cancelled("offset::offset_executive::short_wall")?;
            for b in ends.iter().skip(i + 1) {
                more.extend(kite(a, b, d, tol, parallel));
            }
        }
        let reaches = |cover: &Vec<Section>| cover.iter().all(|s| s.past(at) > -r);
        found.retain(reaches);
        more.retain(reaches);
        Ok(Covers {
            regions: found,
            more,
            outline: upright.then_some(Outline { walls }),
        })
    }

    /// The wall that face `f`, of section `section`, is part of, with its edges, and its faces;
    /// the stretches are left to the caller. `None` where an edge of it is neither along `v` nor
    /// on a flat cap across `v`, or lies on more than two faces.
    fn standing(&self, f: FaceId, section: Section) -> Result<Option<(Standing, Vec<FaceId>)>> {
        let (b, tol) = (self.b, self.b.tolerance());
        let [_, _, v] = self.axes;
        let mut faces = vec![f];
        let mut rims = Vec::new();
        let mut corners = Vec::new();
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
                let beyond = (self.of)(other)?;
                if beyond.is_some_and(|s| s.same(section, tol, self.slack)) {
                    faces.push(other);
                    continue;
                }
                let cap = plane(b, other)?.filter(|p| p.normal.cross(v).length() <= self.slack);
                if let Some(cap) = cap {
                    let Some([p, mid, q]) = self.three_points(e)? else {
                        return Ok(None);
                    };
                    let Some(span) = section.span(p, mid, q, tol) else {
                        continue;
                    };
                    let height = (cap.origin - self.base).dot(v);
                    let moves = if self.unmoved.contains(&other) {
                        0.0
                    } else {
                        self.d * cap.normal.dot(v).signum()
                    };
                    rims.push(Rim {
                        span,
                        height,
                        moved: height - moves,
                    });
                    continue;
                }
                match ruling(b, e)? {
                    Some((q, along, _)) if along.cross(v).length() <= self.slack => {
                        let still = self.unmoved.contains(&other);
                        corners.push(Corner {
                            at: self.flat(q),
                            beyond: beyond.and_then(|s| {
                                let moved = if still { s } else { s.inset(self.d, tol)? };
                                Some([s, moved])
                            }),
                        });
                    }
                    _ => return Ok(None),
                }
            }
        }
        let wall = Standing {
            section,
            rims,
            corners,
            stretches: Vec::new(),
        };
        Ok(Some((wall, faces)))
    }

    /// The start, the middle and the end of edge `e` in the section; `None` for an edge without
    /// a curve of its own.
    fn three_points(&self, e: EdgeId) -> Result<Option<[P2; 3]>> {
        let Some(curve) = edge::curve(self.b, e)? else {
            return Ok(None);
        };
        if matches!(curve.kind(), CurveKind::Composite(_)) {
            return Ok(None);
        }
        let over = edge::interval(self.b, e)?;
        let at = |t: f64| Ok::<P2, SolidError>(self.flat(curve.evaluate_point(self.k, t)?));
        let points = [at(over.min())?, at(over.mid())?, at(over.max())?];
        Ok(points
            .iter()
            .flatten()
            .all(|x| x.is_finite())
            .then_some(points))
    }

    /// The points where the offset of the hole `own` meets another moved wall it has an edge
    /// with, on any piece of its wall, the edges at that point reaching over `reach`.
    fn leads(&self, own: Section, parallel: f64) -> Result<Vec<P2>> {
        let (b, tol, d) = (self.b, self.b.tolerance(), self.d);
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

/// The most neighbours in a row, on each side of a wall, that are asked whether they close first.
const MAX_NEIGHBOURS: usize = 16;

/// A wall in a row of them, in the section across all.
#[derive(Clone, Copy, Debug)]
struct Link {
    section: Section,
    /// Its corner with the wall after it (unused in the last one).
    next: P2,
    /// Whether it is the wall that is asked about.
    asked: bool,
}

/// Whether the first and last of three walls in a row, all moved in by `at`, face one another where
/// the middle one shrinks to the point `x`: both corners turn the same way, by more than half a
/// turn together. The outline closes there and the two do not meet beyond: the tip they bound is
/// gone with the wall between them.
fn tip_goes(walls: [Section; 3], at: f64, x: P2, tol: f64) -> Option<bool> {
    let [a, b, c] = walls;
    let [a, b, c] = [
        a.inset(at, tol)?.normal(x),
        b.inset(at, tol)?.normal(x),
        c.inset(at, tol)?.normal(x),
    ];
    let (first, second, both) = (cross(a, b), cross(b, c), cross(a, c));
    Some(first * second > 0.0 && first * both <= 0.0)
}

/// Whether some of the asked wall is left at the inset `d` once the walls beside it that close
/// before it are taken out, the first one each time. The first and the last wall of `row` stay.
/// `None` where that is not decided: a corner too flat to follow, one lost on the way, or a tip
/// that is gone as a whole ([`tip_goes`]).
fn outlives(row: &[Link], d: f64, tol: f64, parallel: f64) -> Option<bool> {
    let mut row = row.to_vec();
    let mut left = d;
    // each round takes one wall out
    for _ in 0..row.len() {
        let mut first: Option<(f64, P2, usize)> = None;
        let mut own = None;
        let walls = row.iter().zip(row.iter().skip(1)).zip(row.iter().skip(2));
        for (before, ((prev, wall), after)) in walls.enumerate() {
            let w = Wall::between(
                wall.section,
                [prev.section, after.section],
                [prev.next, wall.next],
                parallel,
            )?;
            if wall.asked && w.length(0.0, tol)?.0 <= tol {
                return None;
            }
            let Some((at, x)) = w.event(left, tol) else {
                continue;
            };
            if wall.asked {
                own = Some(at);
            }
            if first.is_none_or(|(least, ..)| at < least) {
                first = Some((at, x, before));
            }
        }
        let Some((at, x, before)) = first else {
            return Some(true);
        };
        if own.is_some_and(|own| own <= at + tol) {
            return Some(false);
        }
        if let Some([prev, wall, after]) = row.get(before..before + 3) {
            if tip_goes([prev.section, wall.section, after.section], at, x, tol)? {
                return None;
            }
        }
        let mut moved = Vec::new();
        for (j, link) in row.iter().enumerate() {
            if j == before + 1 {
                continue;
            }
            let section = link.section.inset(at, tol)?;
            let next = match row.get(j + 1) {
                _ if j == before => x,
                Some(after) => {
                    let turn = cross(
                        link.section.normal(link.next),
                        after.section.normal(link.next),
                    );
                    section.meet(after.section.inset(at, tol)?, turn)?
                }
                None => link.next,
            };
            moved.push(Link {
                section,
                next,
                asked: link.asked,
            });
        }
        row = moved;
        left -= at;
    }
    None
}

/// The edge across face `f` from its edge `e`, where the face has one loop of four edges.
fn opposite(b: &Brep, f: FaceId, e: EdgeId) -> Result<Option<EdgeId>> {
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let [lu] = b.faceuse(fu)?.loopuses.as_slice() else {
        return Ok(None);
    };
    let uses = eu::loopuse_edgeuses(b, *lu)?;
    let [u0, u1, u2, u3] = uses.as_slice() else {
        return Ok(None);
    };
    for (near, far) in [(u0, u2), (u1, u3), (u2, u0), (u3, u1)] {
        if eu::edge(b, *near)? == Some(e) {
            return eu::edge(b, *far);
        }
    }
    Ok(None)
}

/// The walls from `p` on past its corner `q` with face `f`, across edge `e`: each with its corner
/// on the side of `p`, up to the first that does not close alone within `d`, and that one.
/// `None` where one of them is not ruled along `v`, or is one of `unmoved`: the walls do not close
/// against an open face as they do against one that moves.
#[allow(clippy::too_many_arguments)] // the section's frame, as its callers hold it
fn beside(
    k: &Kernel,
    b: &Brep,
    [p, f]: [FaceId; 2],
    e: EdgeId,
    (wall, q): (Section, P2),
    of: &impl Fn(FaceId) -> Result<Option<Section>>,
    flat: &impl Fn(Point3) -> P2,
    (v, slack): (Vec3, f64),
    (d, parallel): (f64, f64),
    unmoved: &[FaceId],
) -> Result<Option<Vec<(Section, P2)>>> {
    let tol = b.tolerance();
    let mut seen = vec![p, f];
    let mut out = Vec::new();
    let (mut from, mut near, mut face, mut edge) = (wall, q, f, e);
    for _ in 0..MAX_NEIGHBOURS {
        k.check_cancelled("offset::offset_executive::short_wall")?;
        if unmoved.contains(&face) {
            return Ok(None);
        }
        let Some(section) = of(face)? else {
            return Ok(None);
        };
        out.push((section, near));
        let Some(far) = opposite(b, face, edge)? else {
            break;
        };
        let Some((corner, next)) = beyond(b, face, far, v, slack)? else {
            break;
        };
        let Some(after) = of(next)? else {
            break;
        };
        let corner = flat(corner);
        let closes = Wall::between(section, [from, after], [near, corner], parallel)
            .is_some_and(|w| w.event(d, tol).is_some());
        if !closes || seen.contains(&next) {
            break;
        }
        seen.push(next);
        (from, near, face, edge) = (section, corner, next, far);
    }
    Ok(Some(out))
}

/// Whether the inset by `d` of wall `p` is empty between the neighbours beyond its opposite
/// edge uses `ua` and `ub` (the module notes), `parallel` the sine of the tangency tolerance;
/// with `d` below zero, whether its place in the body grown by `-d` is. The offset leaves the faces
/// `unmoved` in place.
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
    unmoved: &[FaceId],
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
    let outward = d < 0.0;
    let (wall, d) = if outward {
        (wall.flipped(), -d)
    } else {
        (wall, d)
    };
    if !wall.closes(d, tol, parallel) {
        return Ok(false);
    }
    let [n1, n2] = wall.beside;
    let [_, _, v] = axes;
    let of = |f| -> Result<Option<Section>> {
        let read = section(k, b, f, axes, origin, slack)?;
        Ok(if outward {
            read.map(Section::flipped)
        } else {
            read
        })
    };
    let flat = |q: Point3| [(q - origin).dot(axes[0]), (q - origin).dot(axes[1])];
    // the walls beside it that close too, and may do so first
    let Some((far, _, _)) = ruling(b, e2)? else {
        return Ok(false);
    };
    let ends = [[0.0, 0.0], flat(far)];
    let row = |f, e, q| {
        beside(
            k,
            b,
            [p, f],
            e,
            (wall.p, q),
            &of,
            &flat,
            (v, slack),
            (d, parallel),
            unmoved,
        )
    };
    if let (Some(before), Some(after)) = (row(f1, e1, ends[0])?, row(f2, e2, ends[1])?) {
        if before.len() > 1 || after.len() > 1 {
            let mut links: Vec<Link> = before
                .iter()
                .rev()
                .map(|&(section, next)| Link {
                    section,
                    next,
                    asked: false,
                })
                .collect();
            links.push(Link {
                section: wall.p,
                next: ends[1],
                asked: true,
            });
            let corners = after.iter().skip(1).map(|&(_, q)| q).chain([ends[1]]);
            links.extend(after.iter().zip(corners).map(|(&(section, _), next)| Link {
                section,
                next,
                asked: false,
            }));
            if outlives(&links, d, tol, parallel) == Some(true) {
                k.short_walls.note_outlived();
                return Ok(false);
            }
        }
    }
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
            covered([0.0, 1.0], 2.0, [0.0, 1.0], 0.0, covers, None, leads, 1e-6)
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

    fn line(n: P2, c: f64) -> Section {
        Section::Line { n, c }
    }

    fn holds(cover: &[Section], x: P2) -> bool {
        cover.iter().all(|s| s.past(x) > 0.0)
    }

    /// Two sides of a pocket that meet at `turn` in the origin, one along x, moved by 2.7: they meet
    /// at 2.7 / sin(turn / 2) from it, straight away from the void. The kite ends there, and beside
    /// the ends of both strips. Round a corner of the material there is none.
    #[test]
    fn the_wall_past_a_pockets_corner_is_the_kite_between_its_strips() {
        for turn in [PI / 3.0, PI / 2.0, 2.0 * PI / 3.0] {
            let (sin, cos) = det::sin_cos(turn);
            let end = |n: P2, into: P2| End {
                n,
                c: 0.0,
                q: [0.0, 0.0],
                into,
                corners: &[],
            };
            let a = end([0.0, 1.0], [1.0, 0.0]);
            let b = end([sin, -cos], [cos, sin]);
            let cover = kite(&a, &b, 2.7, 1e-6, 1e-3).unwrap();
            let (half_sin, half_cos) = det::sin_cos(0.5 * turn);
            let out = |far: f64| [-far * half_cos, -far * half_sin];
            let tip = 2.7 / half_sin;
            assert!(holds(&cover, out(0.997 * tip)), "{turn}");
            assert!(!holds(&cover, out(1.003 * tip)), "{turn}");
            // beside it are the strips of the two sides
            assert!(holds(&cover, [-0.01, -2.57]), "{turn}");
            assert!(!holds(&cover, [0.01, -2.57]), "{turn}");

            let c = end([0.0, -1.0], [1.0, 0.0]);
            let e = end([-sin, cos], [cos, sin]);
            assert!(kite(&c, &e, 2.7, 1e-6, 1e-3).is_none(), "{turn}");
        }
    }

    /// The side along x from the corner at the origin is 1.3 long and turns down there by `turn`,
    /// round a corner of the material. Moved by 2.7 that end is at 1.3 - 2.7 tan(turn / 2): -1.4 for
    /// a quarter turn, before the point (-2.7, -2.7) where the side meets the one along y, and -3.38
    /// for a third of a turn, past it, so that point is no corner of the wall.
    #[test]
    fn a_pockets_corner_that_a_short_side_no_longer_reaches_has_no_kite() {
        for (turn, stands) in [(PI / 2.0, true), (2.0 * PI / 3.0, false)] {
            let (sin, cos) = det::sin_cos(turn);
            let corners = [Corner {
                at: [1.3, 0.0],
                beyond: Some([
                    line([sin, cos], 1.3 * sin),
                    line([sin, cos], 1.3 * sin - 2.7),
                ]),
            }];
            let a = End {
                n: [0.0, 1.0],
                c: 0.0,
                q: [0.0, 0.0],
                into: [1.0, 0.0],
                corners: &corners,
            };
            let b = End {
                n: [1.0, 0.0],
                c: 0.0,
                q: [0.0, 0.0],
                into: [0.0, 1.0],
                corners: &[],
            };
            assert_eq!(kite(&a, &b, 2.7, 1e-6, 1e-3).is_some(), stands, "{turn}");
            assert_eq!(kite(&b, &a, 2.7, 1e-6, 1e-3).is_some(), stands, "{turn}");
        }
    }

    /// A quarter round of radius 1.3 at a pocket's corner, and three quarters of a turn, moved in:
    /// what is within 3.5 of the axis between the rays through the round's ends.
    #[test]
    fn the_wall_round_a_rounded_corner_lies_between_its_ends() {
        let quarter = bands([0.0, 0.0], 1.3, [PI, 1.5 * PI], 2.2, 1e-6);
        assert_eq!(quarter.len(), 1);
        assert!(holds(&quarter[0], [-2.0, -2.0]));
        assert!(!holds(&quarter[0], [-2.6, -2.6]));
        assert!(!holds(&quarter[0], [-2.0, 0.1]));
        assert!(!holds(&quarter[0], [0.1, -2.0]));

        let most = bands([0.0, 0.0], 3.4, [0.0, 1.5 * PI], 1.7, 1e-6);
        for i in 0..24 {
            let along = (f64::from(i) + 0.5) * PI / 12.0;
            let (sin, cos) = det::sin_cos(along);
            let held = |r: f64| most.iter().any(|c| holds(c, [r * cos, r * sin]));
            assert_eq!(held(5.03), along < 1.5 * PI, "{along}");
            assert_eq!(held(1.77), along < 1.5 * PI, "{along}");
            assert!(!held(5.17) && !held(1.63), "{along}");
        }
    }

    /// A blind hole whose floor at 7.4 moves down to 3.5 in a plate up to 14.6, open at the top:
    /// it covers from 3.9 up, the plate's floor moved, but not from 2.3. The same upside down. A flat
    /// side that such a hole takes a piece out of covers beside that piece.
    #[test]
    fn a_wall_covers_from_its_moved_floor_and_beside_a_gap() {
        let hole = Section::Circle {
            at: [0.0, 0.0],
            r: 2.6,
            out: -1.0,
        };
        let rim = |span: [f64; 2], height: f64, moved: f64| Rim {
            span,
            height,
            moved,
        };
        let all = [1.0, 1.0 + 2.0 * PI];
        let up = [rim(all, 7.4, 3.5), rim(all, 14.6, 14.6)];
        assert_eq!(stretches(hole, &up, [3.9, 14.6], 1e-6).len(), 1);
        assert!(stretches(hole, &up, [2.3, 14.6], 1e-6).is_empty());
        let down = [rim(all, 7.2, 11.1), rim(all, 0.0, 0.0)];
        assert_eq!(stretches(hole, &down, [0.0, 10.7], 1e-6).len(), 1);
        assert!(stretches(hole, &down, [0.0, 12.3], 1e-6).is_empty());

        // over the angle 0, in one piece
        let part = [5.63, 7.17];
        let arc = [rim(part, 0.0, 3.9), rim(part, 14.6, 14.6)];
        let found = stretches(hole, &arc, [3.9, 14.6], 1e-6);
        assert_eq!(found.len(), 1);
        assert!((found[0][0] - 5.63).abs() < 1e-9 && (found[0][1] - 7.17).abs() < 1e-9);

        let side = line([0.0, 1.0], 0.0);
        let notched = [
            rim([0.0, 10.4], 0.0, 3.9),
            rim([0.0, 3.3], 14.6, 14.6),
            rim([3.3, 6.2], 7.4, 3.5),
            rim([6.2, 10.4], 14.6, 14.6),
        ];
        let found = stretches(side, &notched, [3.9, 14.6], 1e-6);
        assert_eq!(found, [[0.0, 3.3], [6.2, 10.4]]);
    }

    /// A square pocket of side 10 with a round post of radius 1 in its middle: void between the
    /// two, not in the post or beyond the sides, and nowhere where the walls stand too low.
    #[test]
    fn what_a_pocket_leaves_open_is_void() {
        let outline = |top: f64| {
            let post = Section::Circle {
                at: [5.0, 5.0],
                r: 1.0,
                out: 1.0,
            };
            // each side's length runs a quarter turn on from its normal, into the pocket
            let sides = [
                (line([0.0, 1.0], 0.0), [-10.0, 0.0]),
                (line([1.0, 0.0], 0.0), [0.0, 10.0]),
                (line([0.0, -1.0], -10.0), [0.0, 10.0]),
                (line([-1.0, 0.0], -10.0), [-10.0, 0.0]),
                (post, [0.0, 2.0 * PI]),
            ];
            let walls = sides
                .into_iter()
                .map(|(section, span)| {
                    let rims = vec![
                        Rim {
                            span,
                            height: 0.0,
                            moved: 1.0,
                        },
                        Rim {
                            span,
                            height: top,
                            moved: top,
                        },
                    ];
                    Standing {
                        section,
                        stretches: stretches(section, &rims, [1.0, 9.0], 1e-6),
                        rims,
                        corners: Vec::new(),
                    }
                })
                .collect();
            Outline { walls }
        };
        let whole = outline(9.0);
        assert!(whole.void([2.0, 5.0], 1e-6));
        assert!(whole.void([9.0, 9.0], 1e-6));
        assert!(!whole.void([5.2, 5.0], 1e-6));
        assert!(!outline(8.0).void([2.0, 5.0], 1e-6));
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

    /// Two slots that cross at 75 degrees, as in the issue: a side N of length 5.59 whose end
    /// runs into a short one P (2.46) at a turn of 165 degrees, and P into the next side at a
    /// right angle. Inset by d, P has the length `2.46 - (tan 82.5 - 1) d` and is gone at 0.374.
    /// Read against P, N would be gone at `5.59 / (tan 82.5 - 1) = 0.849`; past P it is
    /// `5.59 + d - (2.46 / cos 15 + tan(37.5) d)` long, which grows.
    #[test]
    fn a_wall_outlives_a_neighbour_that_closes_first() {
        let turn = |deg: f64| [det::cos(deg.to_radians()), det::sin(deg.to_radians())];
        // the outline runs with the material on its right: start side, N, P, end side
        let headings = [-90.0, 0.0, -165.0, -75.0];
        let lengths = [7.11, 5.59, 2.46];
        let mut x = [0.0, 0.0];
        let mut row = Vec::new();
        for (i, heading) in headings.into_iter().enumerate() {
            let t = turn(heading);
            // void on the left of the heading
            let n = [-t[1], t[0]];
            let section = Section::Line { n, c: dot(n, x) };
            if let Some(l) = lengths.get(i) {
                x = [x[0] + l * t[0], x[1] + l * t[1]];
            }
            row.push(Link {
                section,
                next: x,
                asked: i == 1,
            });
        }
        let wall = |i: usize| {
            let (a, w, c) = (row[i - 1], row[i], row[i + 1]);
            Wall::between(w.section, [a.section, c.section], [a.next, w.next], 1e-3).unwrap()
        };
        let rate = det::tan(82.5_f64.to_radians()) - 1.0;
        let (n, p) = (wall(1), wall(2));
        assert!((p.event(1.0, 1e-6).unwrap().0 - 2.46 / rate).abs() < 1e-9);
        assert!((n.event(1.0, 1e-6).unwrap().0 - 5.59 / rate).abs() < 1e-9);
        for d in [0.9, 1.0, 2.0] {
            assert!(n.closes(d, 1e-6, 1e-3), "read alone at {d}");
            assert_eq!(outlives(&row, d, 1e-6, 1e-3), Some(true), "{d}");
        }
        // the short one is gone itself
        for link in &mut row {
            link.asked = false;
        }
        row[2].asked = true;
        assert_eq!(outlives(&row, 0.9, 1e-6, 1e-3), Some(false));
        assert_eq!(outlives(&row, 0.3, 1e-6, 1e-3), Some(true));
    }

    /// A tip of three walls that turn by 98 and 112 degrees, more than half a turn together, with a
    /// reentrant right angle past the short one P (0.82). N between them (4.47) is gone first, at
    /// `4.47 / (tan 49.1 + tan 55.8) = 1.70`, and the tip with it: P does not live on between the
    /// first wall and the last, though P alone would close only at `0.82 / (tan 55.8 - 1) = 1.74`.
    #[test]
    fn a_tip_that_closes_takes_its_last_wall_along() {
        let link = |n: P2, next: P2, asked| Link {
            section: Section::Line { n, c: dot(n, next) },
            next,
            asked,
        };
        let row = [
            link(
                [0.498_018_6, 0.867_166_3],
                [1.649_922_2, 4.158_742_9],
                false,
            ),
            link([-0.929_519_3, 0.368_773_6], [0.0, 0.0], false),
            link([0.0, -1.0], [0.820_407_5, 0.0], true),
            link([-1.0, 0.0], [0.820_407_5, 0.0], false),
        ];
        assert_eq!(
            outlives(&row, 1.6, 1e-6, 1e-3),
            Some(true),
            "before either goes"
        );
        assert_eq!(outlives(&row, 2.0, 1e-6, 1e-3), None);
    }

    /// A wall of a body that grows closes where the same wall of a cavity in a block does: a side
    /// of length 1 with a right angle of the void at one end and a turn of 135 degrees back at the
    /// other is `1 + d - tan(67.5) d` long, and gone at `1 / (tan 67.5 - 1) = 0.7071`.
    #[test]
    fn a_wall_of_a_body_that_grows_closes_as_that_of_a_cavity() {
        let r = 0.5_f64.sqrt();
        let line = |n: P2, x: P2| Section::Line { n, c: dot(n, x) };
        let q = [[0.0, 0.0], [1.0, 0.0]];
        // the void above y = 0, right of x = 0, and below the line back down from (1, 0)
        let side = line([0.0, 1.0], q[0]);
        let beside = [line([1.0, 0.0], q[0]), line([r, -r], q[1])];
        let cavity = Wall::new(side, beside, q, 1e-3).unwrap();
        let body = Wall::new(side.flipped(), beside.map(Section::flipped), q, 1e-3).unwrap();
        assert_eq!((cavity.reentrant, body.reentrant), (0, 1));
        assert!(!body.closes(1.0, 1e-6, 1e-3), "the body inset");
        let grown = body.flipped();
        assert_eq!(grown.reentrant, 0);
        for wall in [cavity, grown] {
            let (at, _) = wall.event(2.0, 1e-6).unwrap();
            assert!((at - r).abs() < 1e-9, "{at}");
            assert!(wall.closes(1.0, 1e-6, 1e-3) && !wall.closes(0.5, 1e-6, 1e-3));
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
