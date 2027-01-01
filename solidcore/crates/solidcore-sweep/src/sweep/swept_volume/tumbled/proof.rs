//! That a tumbled polyhedron's shell is its swept volume's boundary, shown from bounds on the
//! motion ([`prove`]).
//!
//! The sheets the module above names hold the whole boundary of the swept volume `S`. Each is
//! covered with boxes in its own parameters, split until each box is shown to be one of:
//! - *clear*: no point of it is ever deeper than [`Proof::slack`] inside the moving polyhedron;
//! - *deep*: every point of it lies strictly inside the polyhedron at some time, one for all;
//! - no part of the sheet: outside its face, or on a wall whose two faces are both in front or
//!   both not.
//!
//! A box the shell's faces cover, or whose cover ends in it, has to be clear, and one they do
//! not cover deep or no part of the sheet; a box their edge runs through is split down to
//! [`Proof::small`]. So the shell nowhere runs inside `S`, and `S` has no boundary farther than
//! that from the shell: no crossing of the envelope with itself was missed, however it was
//! looked for.
//!
//! Every test is a value at the box's middle and a bound on how it changes over the box and over
//! time ([`super::super::moves::BackBounds`]). For a point carried from `t` to `t + u`, the height
//! over a face it lies on is `0` at `u = 0`, so it changes over the box by at most `u` times the
//! change of its rate, and the tests hold their strength as `u` goes to nothing. Rounding, far
//! below the slack, is not counted.

use crate::math::det;

use super::super::{add, dot, mul, norm, sub, Refusal, V};
use super::fits::spline_point;
use super::shell::{drawn, rims, Rim, Sheet, Track};
use super::{Ctx, Piece};
use crate::eval::geometry::Curve;

/// The size boxes at the edge of a face are split to, as a fraction of the polyhedron's.
const SMALL: f64 = 1e-5;
/// The depth a clear box may have, in small boxes.
const SLACK: f64 = 4.0;
/// The most boxes.
const MOST_BOXES: usize = 4_000_000;
/// Boxes between looks at whether the work is cancelled.
const POLLED: usize = 256;
/// The most steps over the motion for one box.
const MOST_STEPS: usize = 4000;
/// The steps a time deep inside is looked for by.
const DEEP_STEPS: usize = 256;
/// A box with a time to look about is looked over the whole motion again every so many halvings.
const LOOK_AGAIN: i32 = 4;
/// The golden-section steps a short stretch deep inside is looked for by.
const NARROW: usize = 48;
/// How far about the time a crease's other sheet is touched a time deep inside is looked for.
const HINTED: f64 = 0.02;
/// How long after a characteristic a time deep inside is looked for first, of how long its
/// second derivative keeps its sign for.
const LEVEL: f64 = 0.05;
/// Two touches of one point nearer in time than this are one.
const SAME_TIME: f64 = 1e-7;
/// The smallest box looked at, in small boxes.
const SMALLEST: f64 = 0.02;

struct Proof<'a> {
    ctx: &'a Ctx<'a>,
    tracks: &'a [Track<'a>],
    rims: Vec<Rim>,
    small: f64,
    slack: f64,
    boxes: usize,
    /// The shell's edges in space, as chords.
    edges: Vec<[V; 2]>,
}

/// A box in a sheet's parameters: its middle and half its sides.
#[derive(Clone, Copy, Debug)]
struct Patch {
    mid: [f64; 2],
    half: [f64; 2],
}

/// A box as points of the moving body: its middle, and how far its points and times are from it.
struct Spot {
    p: V,
    t: f64,
    rp: f64,
    rt: f64,
    /// The faces every point of it lies on.
    on: [Option<usize>; 2],
    /// Whether it lies on the first face's characteristic throughout: that height's rate is 0.
    level: bool,
    /// The box in space, where its sheet has straight sides.
    sides: Option<Sides>,
}

/// A box in space: the steps along its sheet's parameters at its middle, a unit long at most,
/// the most they change over it, and how far it reaches along them.
#[derive(Clone, Copy)]
struct Sides {
    steps: [V; 2],
    shifts: [f64; 2],
    reach: [f64; 2],
}

/// How the points of a box pass another sheet.
struct Pass {
    /// About when, and how long before and after the rest is known of.
    time: f64,
    hold: f64,
    /// `f - g` of [`Proof::crease`] at the box's middle, and the most it changes over the box.
    gap: f64,
    vary: f64,
    /// The planes passed: the face, its height's rate there and how that height changes along
    /// the box's sides, a unit long at most.
    planes: Vec<(usize, f64, [f64; 2])>,
    /// The most any of the rates changes over the box and that long.
    give: f64,
    /// The most the box's sides change over it.
    shifts: [f64; 2],
    /// Whether every other face has the box inside its plane throughout.
    held: bool,
}

/// A chord of the shell's cover of a sheet, in the sheet's parameters.
#[derive(Clone, Copy)]
struct Chord {
    ends: [[f64; 2]; 2],
    /// The edge of the shell it is on, and how it bounds the sheet there.
    edge: usize,
    bound: Bound,
}

/// How an edge of the shell bounds a sheet.
#[derive(Clone, Copy, PartialEq)]
enum Bound {
    /// The sheet itself ends there: a corner's path, an edge as the motion starts or ends, or
    /// where a face's rate changes sign.
    Own,
    /// It meets another sheet there that touches the same points at another time, about this
    /// one.
    Crease(Sheet, f64),
}

/// Shows that `shell`, its faces on `sheets`, is the boundary of `ctx`'s swept volume; the
/// distance within which it is.
///
/// # Errors
/// [`Refusal::Unproved`] where it is not shown.
pub(super) fn prove(
    ctx: &Ctx<'_>,
    tracks: &[Track<'_>],
    shell: &Piece,
    sheets: &[Sheet],
) -> Result<f64, Refusal> {
    let small = SMALL * ctx.size;
    let mut proof = Proof {
        ctx,
        tracks,
        rims: rims(&ctx.poly.faces)?,
        small,
        slack: SLACK * small,
        boxes: 0,
        edges: edges(shell)?,
    };
    let cover = |sheet: Sheet| cover(shell, sheets, sheet);
    for f in 0..ctx.poly.faces.len() {
        for end in 0..2 {
            let sheet = Sheet::Cap(end, f);
            let plane = super::shell::cap_plane(ctx, end, f)?;
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            let t = if end == 0 { 0.0 } else { 1.0 };
            for c in ctx.poly.faces.get(f).ok_or(Refusal::NotConvex)? {
                let p = *ctx.poly.vertices.get(*c).ok_or(Refusal::NotConvex)?;
                let q = super::shell::flat(&plane, ctx.moves.at(p, t));
                lo = [lo[0].min(q[0]), lo[1].min(q[1])];
                hi = [hi[0].max(q[0]), hi[1].max(q[1])];
            }
            proof.sheet(sheet, [lo, hi], &cover(sheet)?)?;
        }
    }
    for i in 0..proof.rims.len() {
        proof.sheet(
            Sheet::Wall(i),
            [[0.0; 2], [1.0; 2]],
            &cover(Sheet::Wall(i))?,
        )?;
    }
    // each characteristic over the whole motion, whatever stretches of it were found to cross
    // its face or to bend which way: those were looked for by samples
    for (f, track) in tracks.iter().enumerate() {
        if track.still() {
            continue;
        }
        let mut on = Vec::new();
        for j in 0..track.slab_count() {
            on.extend(cover(Sheet::Line(f, j))?);
        }
        proof.sheet(Sheet::Line(f, 0), [[0.0; 2], [1.0; 2]], &on)?;
    }
    Ok(proof.slack.max(2.0 * proof.small))
}

/// The time a point of `sheet` at the parameters `q` is touched at.
fn time_on(sheet: Sheet, q: [f64; 2]) -> f64 {
    match sheet {
        Sheet::Cap(0, _) => 0.0,
        Sheet::Cap(..) => 1.0,
        Sheet::Wall(_) | Sheet::Line(..) => q[1],
    }
}

/// The shell's edges in space, as chords between points of them.
fn edges(shell: &Piece) -> Result<Vec<[V; 2]>, Refusal> {
    let mut out = Vec::new();
    for e in &shell.edges {
        let points = match &e.curve {
            Curve::Line { start, end } => vec![*start, *end],
            Curve::Spline { knots, points } => {
                let [a, b] = e.interval;
                let mut at = vec![a];
                at.extend(knots.iter().filter(|k| **k > a && **k < b));
                at.push(b);
                at.dedup();
                let mut out = Vec::new();
                for w in at.windows(2) {
                    let [a, b] = w else {
                        continue;
                    };
                    out.extend([0.0, 0.25, 0.5, 0.75].map(|u| a + u * (b - a)));
                }
                out.push(b);
                out.into_iter()
                    .map(|t| spline_point(knots, points, t))
                    .collect::<Option<Vec<_>>>()
                    .ok_or(Refusal::Fit)?
            }
            _ => return Err(Refusal::Fit),
        };
        out.extend(points.windows(2).filter_map(|w| match w {
            [a, b] => Some([*a, *b]),
            _ => None,
        }));
    }
    Ok(out)
}

/// [`time_on`] at the box's middle.
fn patch_time(sheet: Sheet, b: &Patch) -> f64 {
    time_on(sheet, b.mid)
}

/// The shell's cover of `sheet`: the loops of its faces there, as chords.
fn cover(shell: &Piece, sheets: &[Sheet], sheet: Sheet) -> Result<Vec<Chord>, Refusal> {
    let mut out = Vec::new();
    for (face, s) in shell.faces.iter().zip(sheets) {
        if *s != sheet {
            continue;
        }
        for u in face.loops.iter().flatten() {
            let e = shell.edges.get(u.edge).ok_or(Refusal::Fit)?;
            let mine = drawn(&u.pcurve, e.interval).ok_or(Refusal::Fit)?;
            // the edge as the other face along it has it: its other use
            let other = shell
                .faces
                .iter()
                .zip(sheets)
                .flat_map(|(f, s)| f.loops.iter().flatten().map(move |v| (v, *s)))
                .find(|(v, s)| v.edge == u.edge && !(*s == sheet && v.pcurve == u.pcurve))
                .map(|(v, s)| Some((drawn(&v.pcurve, e.interval)?, s)));
            let other = match other {
                Some(other) => Some(other.ok_or(Refusal::Fit)?),
                None => None,
            };
            for (i, w) in mine.windows(2).enumerate() {
                let [a, b] = w else {
                    continue;
                };
                let t = 0.5 * (time_on(sheet, *a) + time_on(sheet, *b));
                // the two are drawn at the same places of the edge
                let there = other.as_ref().and_then(|(d, s)| {
                    let (p, q) = if d.len() == mine.len() {
                        (*d.get(i)?, *d.get(i + 1)?)
                    } else {
                        (*d.first()?, *d.last()?)
                    };
                    Some((*s, 0.5 * (time_on(*s, p) + time_on(*s, q))))
                });
                let bound = match there {
                    Some((s, at)) if (at - t).abs() > SAME_TIME => Bound::Crease(s, at),
                    _ => Bound::Own,
                };
                out.push(Chord {
                    ends: [*a, *b],
                    edge: u.edge,
                    bound,
                });
            }
        }
    }
    Ok(out)
}

/// Whether the chord `c` comes within the box grown by `grow` (each way).
fn meets(c: &Chord, b: &Patch, grow: [f64; 2]) -> bool {
    let h = [b.half[0] + grow[0], b.half[1] + grow[1]];
    let [p, q] = c.ends.map(|p| [p[0] - b.mid[0], p[1] - b.mid[1]]);
    if p[0].min(q[0]) > h[0]
        || p[0].max(q[0]) < -h[0]
        || p[1].min(q[1]) > h[1]
        || p[1].max(q[1]) < -h[1]
    {
        return false;
    }
    let d = [q[0] - p[0], q[1] - p[1]];
    let off = (d[0] * p[1] - d[1] * p[0]).abs();
    off <= d[0].abs() * h[1] + d[1].abs() * h[0]
}

/// The part of the chord `c` in the box three times the size of `b`.
fn clipped(c: &Chord, b: &Patch) -> Option<[[f64; 2]; 2]> {
    let [p, q] = c.ends;
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for (((p, q), m), h) in p.iter().zip(&q).zip(&b.mid).zip(&b.half) {
        let (d, lo, hi) = (q - p, m - 3.0 * h - p, m + 3.0 * h - p);
        if d == 0.0 {
            if lo > 0.0 || hi < 0.0 {
                return None;
            }
            continue;
        }
        let (a, b) = (lo / d, hi / d);
        from = from.max(a.min(b));
        to = to.min(a.max(b));
    }
    let at = |u: f64| [p[0] + u * (q[0] - p[0]), p[1] + u * (q[1] - p[1])];
    (from < to).then(|| [at(from), at(to)])
}

/// The chord nearest the box's middle.
fn nearest(near: &[Chord], b: &Patch, scale: [f64; 2]) -> Option<Chord> {
    let far = |c: &Chord| {
        let [p, q] = c
            .ends
            .map(|p| [(p[0] - b.mid[0]) * scale[0], (p[1] - b.mid[1]) * scale[1]]);
        let d = [q[0] - p[0], q[1] - p[1]];
        let l = d[0] * d[0] + d[1] * d[1];
        let u = if l > 0.0 {
            (-(p[0] * d[0] + p[1] * d[1]) / l).clamp(0.0, 1.0)
        } else {
            0.0
        };
        det::hypot(p[0] + u * d[0], p[1] + u * d[1])
    };
    near.iter()
        .min_by(|a, b| far(a).total_cmp(&far(b)))
        .copied()
}

/// Whether `p` is inside the loops the chords make up, by how many a ray from it crosses.
fn covered(cover: &[Chord], p: [f64; 2]) -> bool {
    cover
        .iter()
        .filter(|c| {
            let [a, b] = c.ends;
            (a[1] > p[1]) != (b[1] > p[1])
                && p[0] < a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1])
        })
        .count()
        % 2
        == 1
}

/// What is known of a box: the cover's edges near it, or whether it is covered throughout and,
/// where a crease was the nearest edge, its other sheet and when that is touched there.
#[derive(Clone)]
enum State {
    Edge(Vec<Chord>),
    Whole(bool, Option<(Sheet, f64)>),
}

impl Proof<'_> {
    /// Shows every box of `sheet`'s parameters `over`, the shell's cover of it given by its
    /// loops' chords.
    fn sheet(&mut self, sheet: Sheet, over: [[f64; 2]; 2], cover: &[Chord]) -> Result<(), Refusal> {
        let whole = Patch {
            mid: [
                0.5 * (over[0][0] + over[1][0]),
                0.5 * (over[0][1] + over[1][1]),
            ],
            half: [
                0.5 * (over[1][0] - over[0][0]),
                0.5 * (over[1][1] - over[0][1]),
            ],
        };
        let mut stack = vec![(whole, State::Edge(cover.to_vec()), None::<f64>)];
        while let Some((patch, state, hint)) = stack.pop() {
            self.boxes += 1;
            if self.boxes > MOST_BOXES {
                return Err(Refusal::Unproved);
            }
            if self.boxes % POLLED == 0 && (self.ctx.cancelled)() {
                return Err(Refusal::Cancelled);
            }
            // how far a step along either parameter moves a point, at most
            let (mut spot, scale) = self.spot(sheet, &patch)?;
            if let Some(spot) = &mut spot {
                spot.sides = self.sides(spot, &patch, scale)?;
            }
            let mut touched = Vec::new();
            let mut about = hint;
            let state = match state {
                State::Edge(near) => {
                    // the chords in the box and, for its creases, around it
                    let around = [
                        2.0 * patch.half[0] + self.small / scale[0],
                        2.0 * patch.half[1] + self.small / scale[1],
                    ];
                    let near: Vec<Chord> = near
                        .into_iter()
                        .filter(|c| meets(c, &patch, around))
                        .collect();
                    touched = near
                        .iter()
                        .filter(|c| meets(c, &patch, scale.map(|s| 0.5 * self.small / s)))
                        .copied()
                        .collect();
                    if touched.is_empty() {
                        // deep about when it touches the sheet its crease is with, if anywhere
                        let crease = nearest(&near, &patch, scale).and_then(|c| match c.bound {
                            Bound::Crease(s, t) => Some((s, t)),
                            Bound::Own => None,
                        });
                        if let Some((_, t)) = crease {
                            about = Some(t - patch_time(sheet, &patch));
                        }
                        State::Whole(covered(cover, patch.mid), crease)
                    } else {
                        State::Edge(near)
                    }
                }
                whole @ State::Whole(..) => whole,
            };
            let mut hint = about;
            let shown = match (&spot, &state) {
                // too large a box to bound the characteristic's line over, unless there is none
                (None, _) => self.uncrossed(sheet, &patch),
                (Some(spot), State::Edge(near)) => {
                    let across = spot.rp + self.ctx.bounds.speed * spot.rt;
                    if touched.iter().all(|c| c.bound == Bound::Own) {
                        // what the shell does not cover here is no part of the sheet
                        self.clear(spot, None)
                    } else {
                        self.crease(spot, &patch, scale, near, cover)?
                            || (across <= self.small && self.clear(spot, None))
                    }
                }
                (Some(spot), State::Whole(true, crease)) => {
                    self.clear(spot, None) || self.beside(spot, &patch, scale, *crease, true)?
                }
                (Some(spot), State::Whole(false, crease)) => {
                    self.outside(sheet, spot)?
                        || self.beside(spot, &patch, scale, *crease, false)?
                        || {
                            let (at, deep) = self.deep(spot, hint);
                            hint = at;
                            deep || self.at_edge(spot)
                        }
                }
            };
            if shown {
                continue;
            }
            let sides = [patch.half[0] * scale[0], patch.half[1] * scale[1]];
            let most = if spot.is_none() {
                sides[1]
            } else {
                sides[0].max(sides[1])
            };
            if most <= SMALLEST * self.small {
                return Err(Refusal::Unproved);
            }
            // the characteristic's line is bounded over short enough times
            let d = usize::from(spot.is_none() || sides[1] > sides[0]);
            for way in [-0.5, 0.5] {
                let mut half = patch.half;
                let mut mid = patch.mid;
                if let (Some(h), Some(m)) = (half.get_mut(d), mid.get_mut(d)) {
                    *m += way * *h;
                    *h *= 0.5;
                }
                stack.push((Patch { mid, half }, state.clone(), hint));
            }
        }
        Ok(())
    }

    /// The box as points of the body, and how far a unit of each parameter moves one at most;
    /// no points where the characteristic's line is not bounded over it.
    fn spot(&self, sheet: Sheet, b: &Patch) -> Result<(Option<Spot>, [f64; 2]), Refusal> {
        let ctx = self.ctx;
        let k = ctx.bounds;
        match sheet {
            Sheet::Cap(end, f) => {
                let t = if end == 0 { 0.0 } else { 1.0 };
                let [o, u, v] = super::shell::cap_plane(ctx, end, f)?;
                let x = add(o, add(mul(u, b.mid[0]), mul(v, b.mid[1])));
                let spot = Spot {
                    p: ctx.moves.back(x, t),
                    t,
                    rp: det::hypot(b.half[0], b.half[1]),
                    rt: 0.0,
                    on: [Some(f), None],
                    level: false,
                    sides: None,
                };
                Ok((Some(spot), [1.0, 1.0]))
            }
            Sheet::Wall(i) => {
                let r = self.rims.get(i).ok_or(Refusal::NotConvex)?;
                let l = norm(sub(ctx.on_rim(r, 1.0)?, ctx.on_rim(r, 0.0)?));
                let spot = Spot {
                    p: ctx.on_rim(r, b.mid[0])?,
                    t: b.mid[1],
                    rp: l * b.half[0],
                    rt: b.half[1],
                    on: [Some(r.faces[0].0), Some(r.faces[1].0)],
                    level: false,
                    sides: None,
                };
                Ok((Some(spot), [l, k.speed]))
            }
            Sheet::Line(f, _) => {
                let track = self.tracks.get(f).ok_or(Refusal::NotConvex)?;
                let (rt, w) = (b.half[1], b.mid[0]);
                let reach = track.reach;
                let Some((o, d, slope)) = track.line_with_slope(b.mid[1]) else {
                    return Ok((None, [2.0 * reach, k.speed]));
                };
                // the line's direction is the slope of `g` over the face, which changes at most
                // this fast, and `g` at a point of it this fast: so the line turns and shifts
                let turn = 2.0 * k.turning * k.turning;
                let least = slope - turn * rt;
                let scale = [2.0 * reach, k.speed];
                if least <= 0.5 * slope {
                    return Ok((None, scale));
                }
                let drift = (k.second + k.turning * k.speed + 2.0 * reach * turn) / least;
                let spot = Spot {
                    p: add(o, mul(d, (2.0 * w - 1.0) * reach)),
                    t: b.mid[1],
                    rp: 2.0 * reach * b.half[0] + drift * rt,
                    rt,
                    on: [Some(f), None],
                    level: true,
                    sides: None,
                };
                Ok((Some(spot), [2.0 * reach, k.speed + drift]))
            }
        }
    }

    /// Whether no point of the box is on the sheet: on a wall both of whose faces are in front
    /// throughout, or neither; on a cap, outside its face or where the face is on the other
    /// side; on a characteristic, off its face.
    fn outside(&self, sheet: Sheet, spot: &Spot) -> Result<bool, Refusal> {
        let ctx = self.ctx;
        let x = ctx.moves.at(spot.p, spot.t);
        let [p, v, _] = ctx.moves.back_jet(x, spot.t).ok_or(Refusal::Motion)?;
        let slack = self.rate_slack(spot);
        // in front (1), not (-1), or not told apart over the box (0)
        let side = |f: usize| -> i32 {
            let Some(n) = ctx.normals.get(f) else {
                return 0;
            };
            let g = -dot(*n, v);
            if g > slack {
                1
            } else if g < -slack || ctx.moves.keeps_plane(*n) {
                -1
            } else {
                0
            }
        };
        let off_face = |f: usize| {
            ctx.normals
                .iter()
                .zip(&ctx.offsets)
                .enumerate()
                .any(|(i, (n, d))| i != f && dot(*n, p) - d > spot.rp + 1e-9 * ctx.size)
        };
        Ok(match (sheet, spot.on) {
            (Sheet::Wall(_), [Some(a), Some(b)]) => side(a) * side(b) == 1,
            (Sheet::Cap(end, f), _) => side(f) == if end == 0 { 1 } else { -1 } || off_face(f),
            (Sheet::Line(f, _), _) => off_face(f),
            _ => false,
        })
    }

    /// Whether a face has no characteristic on it over a box's times: at its middle time every
    /// corner is in front, or none is, by more than any rate changes until its ends.
    fn uncrossed(&self, sheet: Sheet, b: &Patch) -> bool {
        let Sheet::Line(f, _) = sheet else {
            return false;
        };
        let (Some(n), Some(ids)) = (self.ctx.normals.get(f), self.ctx.poly.faces.get(f)) else {
            return false;
        };
        let k = self.ctx.bounds;
        let slack = (k.second + k.turning * k.speed) * b.half[1];
        let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
        for c in ids {
            let Some(p) = self.ctx.poly.vertices.get(*c) else {
                return false;
            };
            let g = self.ctx.g(*p, *n, b.mid[1]);
            (least, most) = (least.min(g), most.max(g));
        }
        least > slack || most < -slack
    }

    /// Whether a small box lies at an edge of the shell: beside where a wall comes to a point
    /// or a characteristic comes onto its face, sheets run nearer the shell than the box is
    /// large. Boundary there is within the distance the proof gives anyway.
    fn at_edge(&self, spot: &Spot) -> bool {
        let across = spot.rp + self.ctx.bounds.speed * spot.rt;
        if across > self.small {
            return false;
        }
        let x = self.ctx.moves.at(spot.p, spot.t);
        let near = self.slack - across;
        self.edges.iter().any(|[a, b]| {
            let (d, p) = (sub(*b, *a), sub(x, *a));
            let l = dot(d, d);
            let u = if l > 0.0 {
                (dot(p, d) / l).clamp(0.0, 1.0)
            } else {
                0.0
            };
            norm(sub(p, mul(d, u))) <= near
        })
    }

    /// The most the rate of a height at `u = 0` changes over the box, for a face its points lie
    /// on; `u` times it bounds how the height itself does.
    fn rate_slack(&self, spot: &Spot) -> f64 {
        let k = self.ctx.bounds;
        k.turning * spot.rp + (k.second + k.turning * k.speed) * spot.rt
    }

    /// The most the second derivative of a height changes over the box, each point looked at as
    /// long after its own time.
    fn bend_slack(&self, spot: &Spot) -> f64 {
        let k = self.ctx.bounds;
        k.turning * k.turning * spot.rp + (k.third + k.turning * k.turning * k.speed) * spot.rt
    }

    /// The most the height over face `i` changes over the box at `u`.
    fn height_slack(&self, spot: &Spot, i: usize, u: f64) -> f64 {
        let k = self.ctx.bounds;
        if spot.on.contains(&Some(i)) {
            let by_rate = u * self.rate_slack(spot);
            // on a characteristic the rate is 0 all over the box too: only the second
            // derivative changes
            if spot.level && spot.on[0] == Some(i) {
                by_rate.min(0.5 * u * u * self.bend_slack(spot))
            } else {
                by_rate
            }
        } else {
            spot.rp + spot.rt * (2.0 * k.speed).min(u * (k.second + k.turning * k.speed))
        }
    }

    /// Whether no point of the sheet in the box is ever deeper than the slack inside the
    /// polyhedron, the times in `but` aside.
    fn clear(&self, spot: &Spot, but: Option<[f64; 2]>) -> bool {
        // a face that only moves along its own plane has the box on that plane for good
        if spot.on.iter().flatten().any(|f| {
            self.ctx
                .normals
                .get(*f)
                .is_some_and(|n| self.ctx.moves.keeps_plane(*n))
        }) {
            return true;
        }
        let x = self.ctx.moves.at(spot.p, spot.t);
        // the times to pass over, from each point's own
        let skip = but.map(|[a, b]| [a - spot.t + spot.rt, b - spot.t - spot.rt]);
        self.clear_one_way(spot, x, 1.0, 1.0 - spot.t + spot.rt, skip)
            && self.clear_one_way(spot, x, -1.0, spot.t + spot.rt, skip.map(|[a, b]| [-b, -a]))
    }

    /// Which way in time the height over the `at`-th face the box lies on does not fall to
    /// begin with, anywhere on the sheet in the box, where the sheet itself tells: a wall has one
    /// of its faces in front (its height rises before) and the other not (after), so where one
    /// is told for the whole box so is the other; a cap's face is not in front at the start, and
    /// is at the end. 0 where it does not tell.
    fn leans(&self, spot: &Spot, at: usize, v: V, slack: f64) -> f64 {
        match spot.on {
            [Some(_), None] => {
                if spot.t == 0.0 {
                    1.0
                } else {
                    -1.0
                }
            }
            [Some(a), Some(b)] => {
                let other = if at == 0 { b } else { a };
                let rate = self.ctx.normals.get(other).map_or(0.0, |n| dot(*n, v));
                if rate > slack {
                    -1.0
                } else if rate < -slack {
                    1.0
                } else {
                    0.0
                }
            }
            _ => 0.0,
        }
    }

    /// [`Proof::clear`] for the times before (`way = -1`) or after the box's own, up to `end`
    /// from them.
    fn clear_one_way(&self, spot: &Spot, x: V, way: f64, end: f64, skip: Option<[f64; 2]>) -> bool {
        let ctx = self.ctx;
        let k = ctx.bounds;
        if end <= 0.0 {
            return true;
        }
        let Some([_, v, a]) = ctx.moves.back_jet(x, spot.t) else {
            return false;
        };
        // near its own time: the height over a face it lies on is at least
        // `r u + b u²/2 - third u³/6`
        let slack = self.rate_slack(spot);
        let mut u = 0.0f64;
        for (at, f) in spot.on.iter().enumerate() {
            let Some(n) = f.and_then(|f| ctx.normals.get(f)) else {
                continue;
            };
            let mut r = way * dot(*n, v) - slack;
            if at == 0 && spot.level {
                r = 0.0;
            } else if self.leans(spot, at, v, slack) == way {
                r = r.max(0.0);
            }
            let b = dot(*n, a) - self.bend_slack(spot);
            u = u.max(stays_above(r, b, k.third, self.slack));
        }
        // then a step at a time, each as far as the height over one face is shown to stay
        for _ in 0..MOST_STEPS {
            if u >= end {
                return true;
            }
            if let Some([a, b]) = skip {
                if u >= a && u < b {
                    u = b;
                    continue;
                }
            }
            let Some([p, v, _]) = ctx.moves.back_jet(x, spot.t + way * u) else {
                return false;
            };
            let mut step = 0.0f64;
            for (i, (n, d)) in ctx.normals.iter().zip(&ctx.offsets).enumerate() {
                let c = dot(*n, p) - d - self.height_slack(spot, i, u) + self.slack;
                if c <= 0.0 {
                    continue;
                }
                let r = way * dot(*n, v) - slack;
                let s = (r + (r * r + 2.0 * k.second * c).max(0.0).sqrt()) / k.second;
                step = step.max(s);
            }
            // where that is short, all points at one time, from the first of them to be there
            if step <= 8.0 * spot.rt {
                step = step.max(self.stays_out(spot, x, way, u - spot.rt) - 2.0 * spot.rt);
            }
            if step <= 1e-3 * self.slack / k.speed {
                return false;
            }
            u += step;
        }
        false
    }

    /// How long after `u` from the box's middle's time, that way, no point of the box is deeper
    /// than the slack inside, all looked at at one time.
    fn stays_out(&self, spot: &Spot, x: V, way: f64, u: f64) -> f64 {
        let ctx = self.ctx;
        let k = ctx.bounds;
        // no time before the motion's start or after its end counts
        let t = (spot.t + way * u).clamp(0.0, 1.0);
        let ahead = (way * (t - spot.t) - u).max(0.0);
        let (Some([p, v, _]), Some(over)) = (ctx.moves.back_jet(x, t), self.over(spot, x, t))
        else {
            return 0.0;
        };
        let turns = k.turning * (spot.rp + k.speed * spot.rt);
        let mut step = 0.0f64;
        for (n, d) in ctx.normals.iter().zip(&ctx.offsets) {
            let c = dot(*n, p) - d - over(n) + self.slack;
            if c > 0.0 {
                let r = way * dot(*n, v) - turns;
                step = step.max((r + (r * r + 2.0 * k.second * c).sqrt()) / k.second);
            }
        }
        if step > 0.0 {
            step + ahead
        } else {
            0.0
        }
    }

    /// Whether the box, which one crease runs through and no other edge of the cover comes near,
    /// is shown: covered on the crease's clear side, deep on the other.
    ///
    /// Beside a crease with a wall, a point of the box passes that wall's edge at another time:
    /// one of its two faces comes over the point there (its height falls, through 0 at `f`) and
    /// the other goes past it (its height rises, through 0 at `g`). The point is inside both
    /// planes between `f` and `g`, if `f < g`, and never otherwise. So it is deep where
    /// `f − g < 0`, and clear about that time where `f − g ≥ 0`; and the crease is where the two
    /// are at once. Beside a crease with a cap the point is on one side or the other of that
    /// face's plane as the motion starts or ends, `f` its height there. Where `f − g` (or `f`)
    /// grows along one direction `d` all over a box three times the size, every line along `d`
    /// changes sides once at most: so where the crease crosses all of those that meet the box,
    /// the points on its one side are clear and on its other deep.
    fn crease(
        &self,
        spot: &Spot,
        patch: &Patch,
        scale: [f64; 2],
        near: &[Chord],
        cover: &[Chord],
    ) -> Result<bool, Refusal> {
        let Some(first) = near.first() else {
            return Ok(false);
        };
        let Bound::Crease(other, _) = first.bound else {
            return Ok(false);
        };
        if near.iter().any(|c| c.edge != first.edge) {
            return Ok(false);
        }
        // the other time, by the chord nearest the box's middle
        let mut nearest = (first, [0.0; 2], f64::INFINITY);
        for c in near {
            let Some([a, b]) = clipped(c, patch) else {
                continue;
            };
            let m = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
            let far = det::hypot(
                (m[0] - patch.mid[0]) * scale[0],
                (m[1] - patch.mid[1]) * scale[1],
            );
            if far < nearest.2 {
                nearest = (c, m, far);
            }
        }
        let (nearest, from, _) = nearest;
        let Bound::Crease(_, time) = nearest.bound else {
            return Ok(false);
        };
        let Some(pass) = self.pass(spot, patch, scale, 3.0, (other, time))? else {
            return Ok(false);
        };
        if !pass.held {
            return Ok(false);
        }
        // the way `f - g` grows, and that it does all over: a slope over a rate each, both
        // taken at their least
        let mut grows = [0.0; 2];
        for (_, v, s) in &pass.planes {
            for (g, s) in grows.iter_mut().zip(s) {
                *g += s / v.abs();
            }
        }
        let length = det::hypot(grows[0], grows[1]);
        if !(length > 0.0 && length.is_finite()) {
            return Ok(false);
        }
        let d = grows.map(|g| g / length);
        let turn = self.ctx.bounds.turning * pass.hold * (d[0].abs() + d[1].abs())
            + d[0].abs() * pass.shifts[0]
            + d[1].abs() * pass.shifts[1];
        let mut least = 0.0;
        for (_, v, s) in &pass.planes {
            let a = d[0] * s[0] + d[1] * s[1] - turn;
            let v = v.abs();
            least += (a / (v + pass.give)).min(a / (v - pass.give));
        }
        if least <= 0.0 {
            return Ok(false);
        }
        // the crease crosses every line along `d` that meets the box, within the larger one
        let scaled = |q: [f64; 2]| {
            [
                (q[0] - patch.mid[0]) * scale[0],
                (q[1] - patch.mid[1]) * scale[1],
            ]
        };
        let side = |q: [f64; 2]| d[0] * q[1] - d[1] * q[0];
        let reach = d[0].abs() * patch.half[1] * scale[1] + d[1].abs() * patch.half[0] * scale[0];
        let mut spans: Vec<[f64; 2]> = near
            .iter()
            .filter_map(|c| clipped(c, patch))
            .map(|c| {
                let [a, b] = c.map(|q| side(scaled(q)));
                [a.min(b), a.max(b)]
            })
            .collect();
        spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut up_to = -reach;
        for [a, b] in spans {
            if a > up_to + 1e-9 * reach {
                break;
            }
            up_to = up_to.max(b);
        }
        if up_to < reach {
            return Ok(false);
        }
        // the cover is on the side `f - g` grows to
        let on = 0.5 * det::hypot(patch.half[0] * scale[0], patch.half[1] * scale[1]);
        let off = |s: f64| {
            [
                from[0] + s * on * d[0] / scale[0],
                from[1] + s * on * d[1] / scale[1],
            ]
        };
        if !covered(cover, off(1.0)) || covered(cover, off(-1.0)) {
            return Ok(false);
        }
        Ok(self.clear(spot, Some([pass.time - pass.hold, pass.time + pass.hold])))
    }

    /// Whether the box, wholly to one side of the crease with `crease`'s sheet, is shown by the
    /// way it passes that sheet: `f - g` of [`Proof::crease`] of one sign all over it, clear
    /// about that time and at all others where it is `covered`, and deep then where not.
    fn beside(
        &self,
        spot: &Spot,
        patch: &Patch,
        scale: [f64; 2],
        crease: Option<(Sheet, f64)>,
        covered: bool,
    ) -> Result<bool, Refusal> {
        let Some(crease) = crease.filter(|_| !spot.level) else {
            return Ok(false);
        };
        let Some(pass) = self.pass(spot, patch, scale, 1.0, crease)? else {
            return Ok(false);
        };
        Ok(if covered {
            pass.gap > pass.vary
                && self.clear(spot, Some([pass.time - pass.hold, pass.time + pass.hold]))
        } else {
            pass.gap < -pass.vary && pass.held
        })
    }

    /// How the points of a box, `times` its size, pass the sheet `other` at about `time`, where
    /// the rates of the planes they pass there are told ([`Proof::crease`]).
    fn pass(
        &self,
        spot: &Spot,
        patch: &Patch,
        scale: [f64; 2],
        times: f64,
        (other, mut time): (Sheet, f64),
    ) -> Result<Option<Pass>, Refusal> {
        let ctx = self.ctx;
        let k = ctx.bounds;
        // how far its points are from its middle one
        let (rp, rt) = (times * spot.rp, times * spot.rt);
        let wide = rp + k.speed * rt;
        let x = ctx.moves.at(spot.p, spot.t);
        // the world's steps along the two parameters, a unit long at most
        let steps = self.steps(spot, scale)?;
        let shifts = self.shifts(rp, rt);
        let height = |f: usize, t: f64| -> Option<(f64, f64)> {
            let (n, d) = (ctx.normals.get(f)?, ctx.offsets.get(f)?);
            let [p, v, _] = ctx.moves.back_jet(x, t)?;
            Some((dot(*n, p) - d, dot(*n, v)))
        };
        // how the height over `f` at `t` changes along the two steps
        let slopes = |f: usize, t: f64| -> Option<[f64; 2]> {
            let n = ctx.normals.get(f)?;
            let p = ctx.moves.back(x, t);
            Some(steps.map(|s| dot(*n, sub(ctx.moves.back(add(x, s), t), p))))
        };
        // how much a height with those slopes changes over the box
        let sides = [
            times * patch.half[0] * scale[0],
            times * patch.half[1] * scale[1],
        ];
        let over =
            |s: [f64; 2]| (s[0].abs() + shifts[0]) * sides[0] + (s[1].abs() + shifts[1]) * sides[1];
        // the planes it passes, each with its rate and slopes; the time it does and how long
        // about it they are looked at
        let mut planes: Vec<(usize, f64, [f64; 2])> = Vec::new();
        let (hold, gap);
        match other {
            Sheet::Wall(i) => {
                let r = self.rims.get(i).ok_or(Refusal::NotConvex)?;
                let mut at = [0.0; 2];
                for ((f, _), at) in r.faces.iter().zip(&mut at) {
                    let mut t = time;
                    for _ in 0..4 {
                        let Some((h, v)) = height(*f, t) else {
                            return Ok(None);
                        };
                        t -= h / v;
                    }
                    if !(t - time).is_finite() || (t - time).abs() > 0.25 {
                        return Ok(None);
                    }
                    let (Some((_, v)), Some(s)) = (height(*f, t), slopes(*f, t)) else {
                        return Ok(None);
                    };
                    planes.push((*f, v, s));
                    *at = t;
                }
                time = 0.5 * (at[0] + at[1]);
                let longest = planes
                    .iter()
                    .map(|p| over(p.2) / p.1.abs())
                    .fold(0.0, f64::max);
                hold = 0.5 * (at[0] - at[1]).abs() + 2.0 * longest + 2.0 * rt;
                // how much later the one that falls is passed than the one that rises
                gap = match planes.as_slice() {
                    [(_, v, _), _] if *v < 0.0 => at[0] - at[1],
                    _ => at[1] - at[0],
                };
                if time - hold < 0.0 || time + hold > 1.0 {
                    return Ok(None);
                }
                // one falls and the other rises
                if planes.iter().map(|p| p.1).product::<f64>() >= 0.0 {
                    return Ok(None);
                }
            }
            Sheet::Cap(end, f) => {
                time = if end == 0 { 0.0 } else { 1.0 };
                let (Some((h, v)), Some(s)) = (height(f, time), slopes(f, time)) else {
                    return Ok(None);
                };
                // the face comes over the point as the motion ends, or goes past it as it starts
                if (v < 0.0) != (end == 1) {
                    return Ok(None);
                }
                planes.push((f, v, s));
                hold = h.abs() / v.abs() + 2.0 * over(s) / v.abs() + 2.0 * rt;
                gap = h / v.abs();
            }
            Sheet::Line(..) => return Ok(None),
        }
        // the rates keep their signs over the box and that long
        let give = k.second * hold + k.turning * wide;
        if planes.iter().any(|p| p.1.abs() <= 2.0 * give) {
            return Ok(None);
        }
        // the other faces hold the point inside throughout
        let clear_of = |i: usize| planes.iter().any(|p| p.0 == i);
        let Some([p, v, _]) = ctx.moves.back_jet(x, time) else {
            return Ok(None);
        };
        let grow = (k.turning * wide + 0.5 * k.second * hold) * hold;
        let mut held = true;
        for (i, (n, d)) in ctx.normals.iter().zip(&ctx.offsets).enumerate() {
            if clear_of(i) {
                continue;
            }
            let near = over(slopes(i, time).ok_or(Refusal::Motion)?);
            if dot(*n, p) - d + near + dot(*n, v).abs() * hold + grow >= 0.0 {
                held = false;
                break;
            }
        }
        // each time's change along a side is a slope over a rate; the two largely make up for
        // each other
        let mut vary = 0.0;
        for (j, side) in sides.iter().enumerate() {
            let (mut sum, mut off) = (0.0f64, 0.0);
            for (_, v, s) in &planes {
                let (Some(s), Some(shift)) = (s.get(j), shifts.get(j)) else {
                    continue;
                };
                let v = v.abs();
                sum += s / v;
                off += (shift + k.turning * hold + s.abs() * give / v) / (v - give);
            }
            vary += (sum.abs() + off) * side;
        }
        Ok(Some(Pass {
            time,
            hold,
            gap,
            vary,
            planes,
            give,
            shifts,
            held,
        }))
    }

    /// The steps in space along the parameters of the sheet the box is on, each over the most
    /// it can be.
    fn steps(&self, spot: &Spot, scale: [f64; 2]) -> Result<[V; 2], Refusal> {
        let ctx = self.ctx;
        match spot.on {
            [Some(a), Some(b)] => {
                let r = self
                    .rims
                    .iter()
                    .find(|r| r.faces.iter().all(|(f, _)| *f == a || *f == b))
                    .ok_or(Refusal::NotConvex)?;
                let along = sub(
                    ctx.moves.at(ctx.on_rim(r, 1.0)?, spot.t),
                    ctx.moves.at(ctx.on_rim(r, 0.0)?, spot.t),
                );
                let (_, v) = ctx.moves.at_with_velocity(spot.p, spot.t);
                Ok([mul(along, 1.0 / scale[0]), mul(v, 1.0 / scale[1])])
            }
            [Some(f), None] => {
                let end = usize::from(spot.t > 0.5);
                let [_, u, v] = super::shell::cap_plane(ctx, end, f)?;
                Ok([u, v])
            }
            _ => Err(Refusal::Unproved),
        }
    }

    /// A time from the box's own at which every point of it lies strictly inside the polyhedron,
    /// if one is found, and whether one is: `hint` and about it first. Where none is, the time
    /// that came nearest about `hint`.
    fn deep(&self, spot: &Spot, hint: Option<f64>) -> (Option<f64>, bool) {
        let k = self.ctx.bounds;
        let x = self.ctx.moves.at(spot.p, spot.t);
        let above = |u: f64| self.highest(spot, x, u).unwrap_or(f64::INFINITY);
        let (first, last) = (-spot.t, 1.0 - spot.t);
        // times nearer than this are one to the box
        let fine = 0.05 * (spot.rp / k.speed + spot.rt);
        // or as the motion starts or ends, for all of the box
        for u in [hint.unwrap_or(0.0), first + spot.rt, last - spot.rt] {
            if above(u) < 0.0 {
                return (Some(u), true);
            }
        }
        if let Some(u) = self.deep_beside(spot, x, &above, fine) {
            return (Some(u), true);
        }
        let mut at = None;
        if let Some(hint) = hint {
            let reach = (4.0 * (spot.rp / k.speed + spot.rt)).max(HINTED);
            let (u, h) = narrow(
                above,
                (hint - reach).max(first),
                (hint + reach).min(last),
                fine,
            );
            if h < 0.0 {
                return (Some(u), true);
            }
            at = Some(u);
            // the rest of the motion at some sizes only
            #[allow(clippy::cast_possible_truncation)]
            let level = det::log2((spot.rp + k.speed * spot.rt) / self.small).floor() as i32;
            if level.checked_rem_euclid(LOOK_AGAIN) != Some(0) {
                return (at, false);
            }
        }
        // the whole motion, no faster than the body can come to hold the box, and about the
        // times it came nearest to
        let mut lowest = [(0.0, f64::INFINITY); 3];
        for way in [1.0, -1.0] {
            let mut u = 0.0;
            for _ in 0..DEEP_STEPS {
                let h = above(way * u);
                if h < 0.0 {
                    return (Some(way * u), true);
                }
                if let Some(last) = lowest.last_mut().filter(|l| h < l.1 && u > 0.0) {
                    *last = (way * u, h);
                    lowest.sort_by(|a, b| a.1.total_cmp(&b.1));
                }
                u += (h / k.speed).min(1.0).max(1.0 / DEEP_STEPS as f64);
            }
        }
        let step = 1.0 / DEEP_STEPS as f64;
        for (u, h) in lowest {
            if h < k.speed * step {
                let (u, h) = narrow(above, (u - step).max(first), (u + step).min(last), fine);
                if h < 0.0 {
                    return (Some(u), true);
                }
            }
        }
        if at.is_none() && lowest[0].1 < spot.rp + k.speed * spot.rt {
            at = Some(lowest[0].0);
        }
        (at, false)
    }

    /// How the steps along a wall's or a cap's parameters, a unit long at most, change over the
    /// box: they turn with the body, and a point's velocity changes by its acceleration,
    /// `x'' = -R⁻¹(B''x + 2 B'x')`, `B` the way back into the body.
    fn shifts(&self, rp: f64, rt: f64) -> [f64; 2] {
        let k = self.ctx.bounds;
        if rt > 0.0 {
            [
                k.turning * rt,
                (k.turning * rp + (k.second + 2.0 * k.turning * k.speed) * rt) / k.speed,
            ]
        } else {
            [0.0; 2]
        }
    }

    /// The box in space, but for one along a characteristic.
    fn sides(&self, spot: &Spot, patch: &Patch, scale: [f64; 2]) -> Result<Option<Sides>, Refusal> {
        if spot.level {
            return Ok(None);
        }
        Ok(Some(Sides {
            steps: self.steps(spot, scale)?,
            shifts: self.shifts(spot.rp, spot.rt),
            reach: [patch.half[0] * scale[0], patch.half[1] * scale[1]],
        }))
    }

    /// How much the height along a normal changes over the box, all of its points looked at at
    /// `t`.
    fn over(&self, spot: &Spot, x: V, t: f64) -> Option<impl Fn(&V) -> f64> {
        let Sides {
            steps,
            shifts,
            reach,
        } = spot.sides?;
        let p = self.ctx.moves.back(x, t);
        let [a, b] = steps.map(|s| sub(self.ctx.moves.back(add(x, s), t), p));
        Some(move |n: &V| {
            (dot(*n, a).abs() + shifts[0]) * reach[0] + (dot(*n, b).abs() + shifts[1]) * reach[1]
        })
    }

    /// The greatest height over any face of any point of the box, all of them `u` after their
    /// own time or, where that is less and its sides are known, all at the middle's own time and `u`.
    fn highest(&self, spot: &Spot, x: V, u: f64) -> Option<f64> {
        let ctx = self.ctx;
        let t = spot.t + u;
        // each at its own time only where all of those are in the motion
        let mut own = if t - spot.rt < 0.0 || t + spot.rt > 1.0 {
            f64::INFINITY
        } else {
            f64::NEG_INFINITY
        };
        if !(0.0..=1.0).contains(&t) || (own > 0.0 && spot.sides.is_none()) {
            return None;
        }
        let p = ctx.moves.back(x, t);
        let over = self.over(spot, x, t);
        let mut one = f64::NEG_INFINITY;
        for (i, (n, d)) in ctx.normals.iter().zip(&ctx.offsets).enumerate() {
            let h = dot(*n, p) - d;
            own = own.max(h + self.height_slack(spot, i, u.abs()));
            one = one.max(over.as_ref().map_or(f64::INFINITY, |over| h + over(n)));
        }
        Some(own.min(one))
    }

    /// [`Proof::deep`] just before or after the box's own time: past where the height over a
    /// face it lies on turns down again.
    fn deep_beside(
        &self,
        spot: &Spot,
        x: V,
        above: &impl Fn(f64) -> f64,
        fine: f64,
    ) -> Option<f64> {
        let ctx = self.ctx;
        let [_, v, a] = ctx.moves.back_jet(x, spot.t)?;
        let slack = self.rate_slack(spot);
        for f in spot.on.iter().flatten() {
            let n = ctx.normals.get(*f)?;
            let bend = dot(*n, a).abs();
            if bend <= 0.0 {
                continue;
            }
            let u = if spot.level {
                LEVEL * bend / ctx.bounds.third
            } else {
                2.0 * (dot(*n, v).abs() + slack) / bend
            };
            for way in [1.0, -1.0] {
                for m in [1.2, 2.0, 4.0, 8.0, 16.0, 32.0] {
                    if above(way * m * u) < 0.0 {
                        return Some(way * m * u);
                    }
                }
                // or a narrow stretch before another face's height comes up
                let (at, h) = narrow(|u| above(way * u), 0.5 * u, 4.0 * u, fine);
                if h < 0.0 {
                    return Some(way * at);
                }
            }
        }
        None
    }
}

/// The place between `lo` and `hi` a golden-section search takes `above` lowest at, to `fine`, and
/// its value there; where it goes below 0, the first such place.
fn narrow(above: impl Fn(f64) -> f64, mut lo: f64, mut hi: f64, fine: f64) -> (f64, f64) {
    const PART: f64 = 0.381_966_011_250_105;
    let (mut p, mut q) = (lo + PART * (hi - lo), hi - PART * (hi - lo));
    let (mut a, mut b) = (above(p), above(q));
    for _ in 0..NARROW {
        if a.min(b) < 0.0 || hi - lo <= fine {
            break;
        }
        if a < b {
            (hi, q, b) = (q, p, a);
            p = lo + PART * (hi - lo);
            a = above(p);
        } else {
            (lo, p, a) = (p, q, b);
            q = hi - PART * (hi - lo);
            b = above(q);
        }
    }
    if a < b {
        (p, a)
    } else {
        (q, b)
    }
}

/// How far `r u + b u²/2 - third u³/6` stays above `-slack` from `u = 0`, at least.
fn stays_above(r: f64, b: f64, third: f64, slack: f64) -> f64 {
    let f = |u: f64| r * u + 0.5 * b * u * u - third * u * u * u / 6.0 + slack;
    let third = third.max(f64::MIN_POSITIVE);
    // its turns: down to the first, up to the second, then down for good
    let q = b * b + 2.0 * third * r;
    let (mut lo, mut hi);
    if q <= 0.0 {
        (lo, hi) = (0.0, 1.0);
    } else {
        let root = q.sqrt();
        let (first, second) = ((b - root) / third, (b + root) / third);
        if first > 0.0 && f(first) < 0.0 {
            (lo, hi) = (0.0, first);
        } else {
            lo = second.max(0.0);
            hi = lo.max(1.0);
        }
    }
    for _ in 0..200 {
        if f(hi) < 0.0 {
            break;
        }
        lo = hi;
        hi *= 2.0;
        if lo > 2.0 {
            return lo;
        }
    }
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if f(mid) >= 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}
