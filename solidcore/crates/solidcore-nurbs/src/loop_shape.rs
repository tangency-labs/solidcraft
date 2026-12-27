//! A closed loop of curves told by its shape alone: the same places on it whichever edge it is
//! given from, whichever way round, however its curves are cut into edges and whatever their
//! parameters are.
//!
//! A surface fitted through points of a loop ([`crate::fill::fill_loop`]) depends on where the
//! points are taken. Taken at even steps of each edge's own parameter, two bodies with the same
//! loop get two surfaces when one of them cuts an edge in two, starts a smooth loop elsewhere, or
//! holds a curve on another parameter. Here the loop is
//!
//! - cut into **sides** only where it turns by more than an angle given: an edge's end where the
//!   loop runs straight on is no place of the loop's own;
//! - run counter-clockwise about its area vector, turned so that its largest component is
//!   positive;
//! - started at the corner farthest from its centroid, or where it has no corner at its point
//!   farthest from there ([`KEYS`] says what tells apart places equally far);
//! - measured by its **length**: a side's place `t` is the point after the fraction `t` of the
//!   side's length.
//!
//! All of it is found to rounding, so two descriptions of one loop give the same points to
//! rounding. Lengths and the centroid are integrals by Gauss-Legendre rules (Abramowitz & Stegun,
//! 25.4.29) on pieces halved until the halves agree with the whole; every place is a point of the
//! curve itself, wherever the measure puts it.

use cad_geom::det::DetMath as _;
use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

use crate::form_fill::ring::RingEdge;
use crate::spline::{invalid, segment, HPoint, SplineError, SplineResult};

/// Eight-point Gauss-Legendre nodes and weights on `[-1, 1]` (exact to degree 15).
const GAUSS8: [(f64, f64); 8] = [
    (-0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
    (-0.796_666_477_413_626_7, 0.222_381_034_453_374_48),
    (-0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_48),
    (0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
];
/// How closely a piece's length and its halves' agree, as a share of the loop's size, for the piece
/// to be measured whole: rounding.
const LENGTH_ROUNDING: f64 = 1e-13;
/// Most halvings of a piece: one that turns back on itself has no smooth speed there.
const MAX_HALVINGS: u32 = 16;
/// Steps of the search for a place by its length; it halves the stretch where Newton's step
/// leaves it.
const PLACE_STEPS: usize = 64;
/// How near a place's length is to the one asked for, as a share of its stretch's: the rounding of
/// the rule's sum.
const PLACE_ROUNDING: f64 = 8.0 * f64::EPSILON;
/// Even stretches of a piece looked at for a farthest point of a smooth loop.
const LOOKS: u32 = 8;
/// Two places as far, as high and so on as each other to this share of the loop's size are alike.
const ALIKE: f64 = 1e-9;
/// A loop whose points are all as far from its centroid as each other to this share of its size
/// has no farthest one.
const EVEN: f64 = 1e-6;
/// What tells a loop's start from its other places, one after another where they are alike: the
/// distance from its centroid, the height over its mean plane, then the coordinates. The first
/// two move with the loop, so places alike in both are alike by the loop's symmetry.
const KEYS: [Key; 5] = [Key::Reach, Key::Height, Key::X, Key::Y, Key::Z];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Reach,
    Height,
    X,
    Y,
    Z,
}

/// Where a loop is, as the keys measure it.
#[derive(Clone, Copy, Debug)]
struct Middle {
    centroid: Vec3,
    /// Its unit area vector, the largest component positive.
    normal: Vec3,
}

impl Key {
    fn of(self, p: Vec3, middle: &Middle) -> f64 {
        let d = p - middle.centroid;
        match self {
            Key::Reach => d.len(),
            Key::Height => d.dot(middle.normal),
            Key::X => d.x,
            Key::Y => d.y,
            Key::Z => d.z,
        }
    }

    /// The way the key grows fastest at `p`.
    fn grows(self, p: Vec3, middle: &Middle) -> Vec3 {
        match self {
            Key::Reach => p - middle.centroid,
            Key::Height => middle.normal,
            Key::X => Vec3::new(1.0, 0.0, 0.0),
            Key::Y => Vec3::new(0.0, 1.0, 0.0),
            Key::Z => Vec3::new(0.0, 0.0, 1.0),
        }
    }
}

/// A Bezier piece of one of the loop's edges, on `[0, 1]`, the edge's way.
#[derive(Clone, Debug)]
struct Arc {
    edge: usize,
    ctrl: Vec<HPoint>,
}

impl Arc {
    /// The point at `t` and the derivative there.
    fn at(&self, t: f64) -> Option<(Vec3, Vec3)> {
        let mut level = self.ctrl.clone();
        while level.len() > 2 {
            level = level
                .windows(2)
                .filter_map(|w| match w {
                    [a, b] => Some(*a * (1.0 - t) + *b * t),
                    _ => None,
                })
                .collect();
        }
        let [a, b] = level.as_slice() else {
            return None;
        };
        let (h, d) = (
            *a * (1.0 - t) + *b * t,
            (*b - *a) * (self.ctrl.len() - 1) as f64,
        );
        let p = h.project()?;
        let v = (d.xyz() - p * d.w) / h.w;
        v.is_finite().then_some((p, v))
    }

    /// The farthest a control point is from its start.
    fn reach(&self) -> f64 {
        let points: Vec<Vec3> = self.ctrl.iter().filter_map(|h| h.project()).collect();
        let from = points.first().copied().unwrap_or(Vec3::ZERO);
        points.iter().map(|p| p.dist(from)).fold(0.0, f64::max)
    }

    /// The unit direction it runs in at its start, or at its end.
    fn direction(&self, end: bool) -> Option<Vec3> {
        let mut points = self
            .ctrl
            .iter()
            .map(|h| h.project())
            .collect::<Option<Vec<Vec3>>>()?;
        if end {
            points.reverse();
        }
        let from = *points.first()?;
        let size = points.iter().map(|p| p.dist(from)).fold(0.0, f64::max);
        let next = points.iter().find(|p| p.dist(from) > ALIKE * size)?;
        (if end { from - *next } else { *next - from }).normalized()
    }
}

/// A stretch of an arc, run from parameter `from` to `to` (back along the arc where `to` is the
/// smaller), and its length.
#[derive(Clone, Copy, Debug)]
struct Stretch {
    arc: usize,
    from: f64,
    to: f64,
    length: f64,
}

/// A closed loop told by its shape ([module docs](self)).
#[derive(Clone, Debug)]
pub struct LoopShape {
    /// A point of the loop: the arcs are kept from there, so a loop far from the origin is
    /// measured as closely as one beside it.
    origin: Vec3,
    arcs: Vec<Arc>,
    /// The sides in turn, each the stretches it is made of.
    sides: Vec<Vec<Stretch>>,
}

impl LoopShape {
    /// The loop of `edges`, each running the loop's way from where the one before ends, with a
    /// corner where it turns by more than `corner_turn` (radians).
    ///
    /// # Errors
    /// [`SplineError::Invalid`] for edges that do not evaluate, and for a loop of no length or that
    /// encloses no area.
    pub fn new(edges: &[RingEdge<'_>], corner_turn: f64) -> SplineResult<LoopShape> {
        let (origin, size, arcs) = arcs_of(edges)?;
        let within = LENGTH_ROUNDING * size;
        let mut stretches = Vec::with_capacity(arcs.len());
        for (k, arc) in arcs.iter().enumerate() {
            measure(arc, k, [0.0, 1.0], within, MAX_HALVINGS, &mut stretches).ok_or_else(broken)?;
        }
        let (middle, forward) = middle_of(&arcs, &stretches)?;
        if !forward {
            stretches.reverse();
            for s in &mut stretches {
                (s.from, s.to) = (s.to, s.from);
            }
        }
        let corners = corners_of(&arcs, &stretches, corner_turn)?;
        let mut shape = LoopShape {
            origin,
            arcs,
            sides: Vec::new(),
        };
        let start = if corners.is_empty() {
            shape.farthest(&mut stretches, &middle)?
        } else {
            let places = corners.iter().filter_map(|&k| {
                let s = stretches.get(k)?;
                Some((k, shape.point_on(s, s.from)?))
            });
            first_of(places.collect(), &middle).ok_or_else(broken)?
        };
        let count = stretches.len();
        stretches.rotate_left(start);
        // The corners as they are now, each side's end where the next starts.
        let mut cuts: Vec<usize> = corners
            .iter()
            .map(|k| (k + count - start) % count)
            .collect();
        cuts.sort_unstable();
        if cuts.is_empty() {
            cuts.push(0);
        }
        cuts.push(count);
        shape.sides = cuts
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => stretches.get(*a..*b).map(<[Stretch]>::to_vec),
                _ => None,
            })
            .collect();
        Ok(shape)
    }

    /// How many sides the loop has: its corners, or one where it has none.
    #[must_use]
    pub fn sides(&self) -> usize {
        self.sides.len()
    }

    /// The edge the loop starts on, and whether it runs along it.
    #[must_use]
    pub fn first(&self) -> Option<(usize, bool)> {
        let s = self.sides.first()?.first()?;
        Some((self.arcs.get(s.arc)?.edge, s.from < s.to))
    }

    /// Points along the loop in turn, `per_side` at even lengths from each side's start on.
    #[must_use]
    pub fn points(&self, per_side: u32) -> Option<Vec<Vec3>> {
        (0..self.sides())
            .flat_map(|k| (0..per_side).map(move |i| (k, f64::from(i) / f64::from(per_side))))
            .map(|(k, t)| self.point(k, t))
            .collect()
    }

    /// The loop in pieces of about one length: each side, whole or cut into even parts, as its place
    /// in the loop and the fractions of its length the piece runs between. A side of the share `x`
    /// of the loop's length is cut into `count · x` parts, rounded up, so there are at least
    /// `count` pieces and at most one a side more, and none is longer than the loop's length over
    /// `count`.
    ///
    /// Fitted at as many points on each side, a loop with one long side has points far apart there,
    /// and a fine grid has cells with none.
    #[must_use]
    pub fn pieces(&self, count: u32) -> Vec<(usize, [f64; 2])> {
        let lengths: Vec<f64> = self
            .sides
            .iter()
            .map(|side| side.iter().map(|s| s.length).sum())
            .collect();
        let total: f64 = lengths.iter().sum();
        let mut pieces = Vec::new();
        for (side, length) in lengths.iter().enumerate() {
            // A whole number of parts may come out a rounding error above it.
            let parts = (f64::from(count) * length / total - ALIKE).ceil().max(1.0);
            let parts = parts as u32;
            pieces.extend((0..parts).map(|i| {
                let at = |i: u32| f64::from(i) / f64::from(parts);
                (side, [at(i), at(i + 1)])
            }));
        }
        pieces
    }

    /// The point of side `side` after the fraction `t` of its length.
    #[must_use]
    pub fn point(&self, side: usize, t: f64) -> Option<Vec3> {
        Some(self.local(side, t)? + self.origin)
    }

    /// [`LoopShape::point`], from the loop's own origin.
    fn local(&self, side: usize, t: f64) -> Option<Vec3> {
        let side = self.sides.get(side)?;
        let total: f64 = side.iter().map(|s| s.length).sum();
        let mut left = t.clamp(0.0, 1.0) * total;
        for (k, s) in side.iter().enumerate() {
            if left <= 0.0 {
                return self.point_on(s, s.from);
            }
            if left < s.length {
                return self.point_on(s, self.along(s, left)?);
            }
            if k + 1 == side.len() {
                return self.point_on(s, s.to);
            }
            left -= s.length;
        }
        None
    }

    fn point_on(&self, s: &Stretch, t: f64) -> Option<Vec3> {
        Some(self.arcs.get(s.arc)?.at(t)?.0)
    }

    /// The parameter after the length `length` of the stretch: Newton's method on the length,
    /// whose derivative is the speed, kept between the places known to be short of it and past it.
    fn along(&self, s: &Stretch, length: f64) -> Option<f64> {
        let arc = self.arcs.get(s.arc)?;
        let run = s.to - s.from;
        let (mut short, mut past) = (0.0, 1.0);
        let mut x = length / s.length;
        for _ in 0..PLACE_STEPS {
            let t = s.from + run * x;
            let off = length_of(arc, [s.from, t])? - length;
            if off.abs() <= PLACE_ROUNDING * s.length {
                break;
            }
            if off < 0.0 {
                short = x;
            } else {
                past = x;
            }
            let speed = arc.at(t)?.1.len() * run.abs();
            let next = x - off / speed;
            let next = if next > short && next < past {
                next
            } else {
                0.5 * (short + past)
            };
            if next == x {
                break;
            }
            x = next;
        }
        Some(s.from + run * x)
    }

    /// Where a loop with no corner starts: the stretch that begins at its farthest point, the
    /// stretch the point lies in cut in two there.
    fn farthest(&self, stretches: &mut Vec<Stretch>, middle: &Middle) -> SplineResult<usize> {
        // Every stretch at even places, its ends among them.
        let mut looks: Vec<(usize, f64, Vec3)> = Vec::new();
        for (k, s) in stretches.iter().enumerate() {
            for i in 0..=LOOKS {
                let t = s.from + (s.to - s.from) * f64::from(i) / f64::from(LOOKS);
                looks.push((k, t, self.point_on(s, t).ok_or_else(broken)?));
            }
        }
        let size = looks
            .iter()
            .map(|(_, _, p)| p.dist(middle.centroid))
            .fold(0.0, f64::max);
        let uneven = |key: &Key| {
            let of = |f: fn(f64, f64) -> f64, from: f64| {
                looks
                    .iter()
                    .map(|(_, _, p)| key.of(*p, middle))
                    .fold(from, f)
            };
            of(f64::max, f64::NEG_INFINITY) - of(f64::min, f64::INFINITY) > EVEN * size
        };
        let key = KEYS.into_iter().find(uneven).ok_or_else(broken)?;
        // How fast the key grows along the loop.
        let rate = |k: usize, t: f64| -> Option<f64> {
            let s = stretches.get(k)?;
            let (p, v) = self.arcs.get(s.arc)?.at(t)?;
            Some(key.grows(p, middle).dot(v) * (s.to - s.from))
        };
        let mut peaks: Vec<((usize, f64), Vec3)> = Vec::new();
        for (i, &(k, t, p)) in looks.iter().enumerate() {
            let s = stretches.get(k).ok_or_else(broken)?;
            let next = looks.get(i + 1).or_else(|| looks.first());
            let &(j, u, _) = next.ok_or_else(broken)?;
            let (a, b) = (
                rate(k, t).ok_or_else(broken)?,
                rate(j, u).ok_or_else(broken)?,
            );
            if a <= 0.0 || b > 0.0 {
                continue;
            }
            if t == s.to {
                // The loop's joint from one stretch to the next.
                peaks.push(((j, u), p));
                continue;
            }
            let (mut up, mut down) = (t, u);
            loop {
                let half = 0.5 * (up + down);
                if half == up || half == down {
                    break;
                }
                if rate(k, half).ok_or_else(broken)? > 0.0 {
                    up = half;
                } else {
                    down = half;
                }
            }
            peaks.push(((k, down), self.point_on(s, down).ok_or_else(broken)?));
        }
        let (k, t) = first_of(peaks, middle).ok_or_else(broken)?;
        let s = *stretches.get(k).ok_or_else(broken)?;
        if t == s.from {
            return Ok(k);
        }
        if t == s.to {
            return Ok((k + 1) % stretches.len());
        }
        let arc = self.arcs.get(s.arc).ok_or_else(broken)?;
        let part = |from: f64, to: f64| -> SplineResult<Stretch> {
            let length = length_of(arc, [from, to]).ok_or_else(broken)?;
            Ok(Stretch {
                arc: s.arc,
                from,
                to,
                length,
            })
        };
        let parts = [part(s.from, t)?, part(t, s.to)?];
        drop(stretches.splice(k..=k, parts));
        Ok(k + 1)
    }
}

fn broken() -> SplineError {
    SplineError::Invalid("a loop's edge does not evaluate".into())
}

/// The edges' Bezier pieces in turn, from a point of the loop, that point, and the loop's size: the
/// farthest any of their control points is from it.
fn arcs_of(edges: &[RingEdge<'_>]) -> SplineResult<(Vec3, f64, Vec<Arc>)> {
    let first = edges.first().and_then(|e| e.points.first());
    let origin = first
        .and_then(|&[x, y, z, w]| HPoint { x, y, z, w }.project())
        .ok_or_else(broken)?;
    let mut arcs = Vec::with_capacity(edges.len());
    for (edge, e) in edges.iter().enumerate() {
        if e.degree == 0 {
            return invalid("a loop's edge has no degree");
        }
        let ctrl: Vec<HPoint> = e
            .points
            .iter()
            .map(|&[x, y, z, w]| HPoint {
                x: x - origin.x * w,
                y: y - origin.y * w,
                z: z - origin.z * w,
                w,
            })
            .collect();
        let [a, b] = e.domain();
        let mut knots: Vec<f64> = e
            .knots
            .iter()
            .copied()
            .filter(|k| (a..=b).contains(k))
            .collect();
        knots.dedup();
        for w in knots.windows(2) {
            let &[from, to] = w else { continue };
            let (_, ctrl) = segment(e.degree, e.knots, &ctrl, from, to)?;
            arcs.push(Arc { edge, ctrl });
        }
    }
    let mut size = 0.0f64;
    for h in arcs.iter().flat_map(|a| &a.ctrl) {
        size = size.max(h.project().ok_or_else(broken)?.len());
    }
    // A piece of no length (a point held as a curve, two knots a rounding error apart) runs no way.
    arcs.retain(|a| a.reach() > ALIKE * size);
    if arcs.is_empty() {
        return invalid("a loop has no length");
    }
    Ok((origin, size, arcs))
}

/// The rule's integral over `[from, to]` of what `f` makes of the point and the derivative.
fn integral(arc: &Arc, [from, to]: [f64; 2], f: impl Fn(Vec3, Vec3) -> Vec3) -> Option<Vec3> {
    let (middle, half) = (0.5 * (from + to), 0.5 * (to - from));
    let mut sum = Vec3::ZERO;
    for (x, w) in GAUSS8 {
        let (p, v) = arc.at(middle + half * x)?;
        sum += f(p, v) * (w * half);
    }
    Some(sum)
}

/// The rule's length of the arc between two parameters, in either order.
fn length_of(arc: &Arc, range: [f64; 2]) -> Option<f64> {
    integral(arc, range, |_, v| Vec3::new(v.len(), 0.0, 0.0)).map(|l| l.x.abs())
}

/// The arc over `[from, to]` in stretches the rule measures to `within`.
fn measure(
    arc: &Arc,
    index: usize,
    [from, to]: [f64; 2],
    within: f64,
    halvings: u32,
    out: &mut Vec<Stretch>,
) -> Option<()> {
    let half = 0.5 * (from + to);
    let whole = length_of(arc, [from, to])?;
    let halves = length_of(arc, [from, half])? + length_of(arc, [half, to])?;
    if halvings == 0 || (whole - halves).abs() <= within {
        out.push(Stretch {
            arc: index,
            from,
            to,
            length: whole,
        });
        return Some(());
    }
    measure(arc, index, [from, half], within, halvings - 1, out)?;
    measure(arc, index, [half, to], within, halvings - 1, out)
}

/// The loop's centroid (its length's) and the normal it is run counter-clockwise about, and
/// whether `stretches` run that way.
fn middle_of(arcs: &[Arc], stretches: &[Stretch]) -> SplineResult<(Middle, bool)> {
    let (mut length, mut sum, mut area) = (0.0, Vec3::ZERO, Vec3::ZERO);
    for s in stretches {
        let arc = arcs.get(s.arc).ok_or_else(broken)?;
        length += s.length;
        sum += integral(arc, [s.from, s.to], |p, v| p * v.len()).ok_or_else(broken)?;
        area += integral(arc, [s.from, s.to], |p, v| p.cross(v)).ok_or_else(broken)?;
    }
    if !(length > 0.0 && length.is_finite()) {
        return invalid("a loop has no length");
    }
    // `area` is twice the area vector, at most length² / 2π long.
    let Some(normal) = area
        .normalized()
        .filter(|_| area.len() > ALIKE * length * length)
    else {
        return invalid("the loop encloses no area");
    };
    let largest = [normal.x, normal.y, normal.z]
        .into_iter()
        .fold(0.0f64, |a, c| if c.abs() > a.abs() { c } else { a });
    let forward = largest > 0.0;
    let middle = Middle {
        centroid: sum / length,
        normal: if forward { normal } else { -normal },
    };
    Ok((middle, forward))
}

/// The stretches that start at a corner of the loop.
fn corners_of(arcs: &[Arc], stretches: &[Stretch], corner_turn: f64) -> SplineResult<Vec<usize>> {
    let straight = corner_turn.det_cos();
    // The way the loop runs where it enters or leaves a stretch.
    let way = |s: &Stretch, end: bool| -> Option<Vec3> {
        let forward = s.from < s.to;
        let d = arcs.get(s.arc)?.direction(end == forward)?;
        Some(if forward { d } else { -d })
    };
    let mut corners = Vec::new();
    let mut before = stretches.last().ok_or_else(broken)?;
    for (k, s) in stretches.iter().enumerate() {
        // Inside an arc, between two stretches of it, the loop is smooth.
        let ends = |t: f64| t == 0.0 || t == 1.0;
        if ends(before.to) && ends(s.from) {
            let (a, b) = (
                way(before, true).ok_or_else(broken)?,
                way(s, false).ok_or_else(broken)?,
            );
            if a.dot(b) < straight {
                corners.push(k);
            }
        }
        before = s;
    }
    Ok(corners)
}

/// The place the loop starts at, of `places` with their points: the greatest by the first key,
/// of those alike in it the greatest by the next, and so on.
fn first_of<T: Copy>(mut places: Vec<(T, Vec3)>, middle: &Middle) -> Option<T> {
    let size = places
        .iter()
        .map(|(_, p)| p.dist(middle.centroid))
        .fold(0.0, f64::max);
    for key in KEYS {
        let greatest = places
            .iter()
            .map(|(_, p)| key.of(*p, middle))
            .fold(f64::NEG_INFINITY, f64::max);
        places.retain(|(_, p)| key.of(*p, middle) >= greatest - ALIKE * size);
    }
    places.first().map(|(place, _)| *place)
}

#[cfg(test)]
#[path = "loop_shape_tests.rs"]
mod tests;
