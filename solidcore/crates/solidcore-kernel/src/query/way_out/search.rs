//! The search ([`search`]): cubes fine enough to show every hollow, the hollows among them, and for
//! each the least room on its widest way out, closed in on from both sides.
//!
//! 1. **Cubes.** A cube with room in it is halved until it is small beside that room; where no cube
//!    next to it has much more room (the middle of a passage, of a hollow, of a neck) until it is
//!    ten times smaller than that.
//! 2. **Hollows.** Taken in the order of their room, cubes that touch join. Where two groups meet,
//!    the one with the smaller greatest room ends: a hollow, if that room is larger enough than
//!    the room where they meet. The outside is the group with the greatest room.
//! 3. **The way.** The path through the cubes' middles whose least room is greatest; then the
//!    narrowest place is moved across the way to where the room is greatest, until that gains
//!    nothing. The room all along it is proved from points close enough together.
//! 4. **No better way.** The cubes cut by the plane across the way at that place are halved until
//!    none of them has room for a larger ball. If a way through other cubes may still be wider,
//!    those are halved, and the way is looked for again.

use std::collections::{BinaryHeap, HashMap, HashSet};

use super::tree::{ask, part, Known, Tree};
use super::{Cavity, Opening, Room, Verdict, SHORT, WIDER};
use crate::math::{Point3, Vec3};
use crate::Result;

/// A cube's reach over the room in it, coarse and in the middle of a passage.
const COARSE: f64 = 0.7;
const FINE: f64 = 0.1;
/// The room grows by this share of the distance to a neighbour, at least, off the middle.
const STEEP: f64 = 0.5;
/// A group of cubes is looked at as a hollow from this ratio of its room to that where it ends.
const MAYBE: f64 = 1.02;
/// The measure of an opening is this share of the asked radius, or closer.
const EXACT: f64 = 2.5e-4;
/// Once the verdict is certain, no wider way than this times the one found is close enough.
const NEAR: f64 = 1.02;
/// The least room looked at is this share of the asked radius. A hollow with [`COARSE`] more than
/// that is sure to hold the middle of a cube with that much.
const SMALLEST: f64 = 0.5;
/// How often the smallest room looked at is halved to find a way out.
const CLOSER: usize = 2;
/// The most hollows listed.
const MOST_HOLLOWS: usize = 512;
/// How far a growing ball moves at once, times its radius: too little to pass a neck that
/// counts.
const HOP: f64 = 0.4;
/// The most squares or cubes kept while the greatest room near a point is closed in on.
const KEPT: usize = 16;
/// The most rounds of looking for a better way for one hollow.
const ROUNDS: usize = 24;
/// How often an opening whose bounds leave the asked width open is measured anew, each time so many
/// times closer, and the share of the points left that each may use up.
const FINER: usize = 2;
const TIMES: f64 = 4.0;
const SHARE: usize = 4;

/// What a search found.
pub(super) struct Found {
    pub(super) list: Vec<Cavity>,
    /// The hollows in closed regions: which region, and the largest ball in the hollow.
    pub(super) sealed: Vec<(usize, (Point3, f64))>,
    pub(super) smallest: f64,
    pub(super) complete: bool,
}

/// A number that can be put in order.
#[derive(Clone, Copy, PartialEq)]
struct Key(f64, usize);

impl Eq for Key {}
impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Key {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0).then(other.1.cmp(&self.1))
    }
}

/// A place already measured, with the way out of it.
struct Taken {
    /// The middle of the largest ball there, and its room.
    at: Point3,
    room: f64,
    neck: Neck,
    /// Whether it is a hollow of the list, or a part of one; else it lies open.
    listed: bool,
}

/// The narrowest place found on a way out.
#[derive(Clone, Copy, Debug)]
struct Neck {
    /// Where, the way there, and the room there. `None` where no way was found.
    place: Option<(Point3, Vec3, f64)>,
    /// The room all along the way is no less.
    low: f64,
    /// No way has more room than this all along.
    high: f64,
}

/// Where a way through the cubes ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Outside,
    Taken(usize),
}

/// The least room on a way: what it is at least, a point with the least found and its room, and
/// which part of the way that is on.
type Least = (f64, (Point3, f64), usize);

/// No cube.
const NONE: usize = usize::MAX;

/// Cubes joined to groups: each to another of its group, the root to itself.
struct Joined {
    to: Vec<usize>,
}

impl Joined {
    fn put(&mut self, i: usize, to: usize) {
        if let Some(place) = self.to.get_mut(i) {
            *place = to;
        }
    }

    fn at(&self, i: usize) -> Option<usize> {
        self.to.get(i).copied().filter(|&to| to != NONE)
    }

    /// The root of the group `i` is in, `None` for one that is in none yet.
    fn root(&mut self, mut i: usize) -> Option<usize> {
        loop {
            let to = self.at(i)?;
            if to == i {
                return Some(i);
            }
            let on = self.at(to)?;
            self.put(i, on);
            i = on;
        }
    }
}

struct Search<'a> {
    room: &'a mut dyn Room,
    tree: Tree,
    /// Half the asked width, and how closely an opening is measured.
    asked: f64,
    close: f64,
    /// No cube with less room than this is looked at.
    least: f64,
    /// The room at points of the way being measured, by their coordinates' bits.
    met: HashMap<[u64; 3], Known>,
    /// Points the cubes may not use up: they are for measuring.
    kept: usize,
}

/// The hollows in the box from `low` to `high`, and whether a ball of radius `asked` gets out,
/// from no more than about `points` points.
pub(super) fn search(
    room: &mut dyn Room,
    low: Point3,
    high: Point3,
    asked: f64,
    points: usize,
) -> Result<Found> {
    let tree = Tree::new(room, low, high, points)?;
    let mut s = Search {
        room,
        tree,
        asked,
        close: asked * EXACT,
        least: asked * SMALLEST,
        met: HashMap::new(),
        kept: points / 3,
    };
    let mut complete = s.cover()? && s.middles()?;
    s.kept = 0;
    s.tree.settle(0);
    let smallest = s.least * (1.0 + COARSE);
    complete &= !s.tree.untold(smallest);
    let hollows = s.groups();
    let mut taken: Vec<Taken> = Vec::new();
    let (mut list, mut sealed) = (Vec::new(), Vec::new());
    let mut tops = HashSet::new();
    for cube in hollows {
        if s.tree.left == 0 || list.len() >= MOST_HOLLOWS {
            complete = false;
            break;
        }
        let cube = s.uphill(cube);
        if !tops.insert(cube) {
            continue;
        }
        // (the same widest place as one already known, like another part of a ring: seen from the
        // cubes alone, before its middle is looked for)
        if s.drains(cube, s.tree.most(cube), &taken) {
            continue;
        }
        let Some((at, r)) = s.widest_from(cube)? else {
            continue;
        };
        let ball = (at, 2.0 * r);
        if let Some(region) = s.room.closed_round(at)? {
            sealed.push((region, ball));
            continue;
        }
        // (the balls of two places that overlap by so much have that room all along between them)
        let (need, ball_at) = (s.need(r), (at, r));
        let joined = |t: &Taken| {
            between((t.at, t.room), ball_at) >= need && (t.listed || t.neck.low >= need)
        };
        if taken.iter().any(joined) {
            continue;
        }
        // (a passage as wide as what it leaves is no hollow: seen before it is measured)
        let cube = s.tree.holding(at);
        let middle = (s.tree.middle(cube), s.tree.room(cube));
        if between(ball_at, middle) >= need && s.drains(cube, r, &taken) {
            continue;
        }
        // (a way proved to have this room all along leaves no hollow)
        let goal = if s.fits(r) {
            s.asked.max(r / WIDER)
        } else {
            r / WIDER
        };
        let (own, end) = s.neck(at, &taken, goal)?;
        // The way on from a place already known is the way out of that one.
        let on = end.and_then(|e| taken.get(e));
        let neck = on.map_or(own, |on| narrower(&own, &on.neck));
        let part = on.is_some_and(|on| on.listed);
        let way = if part { own } else { neck };
        let there = way.place.map_or(way.low, |(_, _, room)| room);
        // (measured as closely as it is asked, the narrowest place itself decides)
        let open = way.low >= goal
            || (there * WIDER > r
                && there - way.low <= s.eps()
                && (!s.fits(r) || way.low >= s.enough()));
        if !open {
            list.push(s.cavity(ball, &neck));
        }
        taken.push(Taken {
            at,
            room: r,
            neck,
            listed: part || !open,
        });
    }
    complete &= s.tree.left > 0;
    Ok(Found {
        list,
        sealed,
        smallest: 2.0 * smallest,
        complete,
    })
}

/// The least room there can be on the straight way between two points, from the room at both.
///
/// It is no less than half of what the two balls have over the way's length. Nor can the body come
/// close to the middle of a short way: for a point `m` of it, `x` from `p` and `y` from `q`, and any
/// point `o` of the body, `|om|² = (y |op|² + x |oq|²) / (x + y) - x y` (Stewart's theorem), and
/// `|op|`, `|oq|` are no less than the room at `p` and `q`.
fn between(p: (Point3, f64), q: (Point3, f64)) -> f64 {
    let ((a, b), long) = ((p.1, q.1), p.0.distance(q.0));
    let half = (a + b - long) / 2.0;
    if a <= 0.0 || b <= 0.0 || long <= 0.0 {
        return half.min(a).min(b);
    }
    let more = (b * b - a * a) / long;
    let x = ((long - more) / 2.0).max(0.0).min(long);
    let square = a * a + more * x - x * (long - x);
    half.max(square.max(0.0).sqrt()).min(a).min(b)
}

/// The way through `a` and then `b`.
fn narrower(a: &Neck, b: &Neck) -> Neck {
    let room = |n: &Neck| n.place.map_or(0.0, |(_, _, r)| r);
    let place = if room(a) <= room(b) { a.place } else { b.place };
    // A way off that does not come through the place `b` leads from is no wider than `a.high`. Were
    // it wider than `b.high` while that place can be reached through more room than `b.high`, it
    // would be a way out from there wider than `b.high` too, and there is none.
    let high = if a.low > b.high { b.high } else { a.high };
    Neck {
        place,
        low: a.low.min(b.low),
        high,
    }
}

impl Search<'_> {
    fn cavity(&self, ball: (Point3, f64), neck: &Neck) -> Cavity {
        let verdict = if neck.low >= self.enough() {
            Verdict::WideEnough
        } else if neck.high < self.enough() {
            Verdict::TooNarrow
        } else {
            Verdict::Unknown
        };
        let opening = neck.place.map(|(at, along, r)| Opening {
            at,
            along,
            width: 2.0 * r,
            at_least: 2.0 * neck.low.max(0.0),
        });
        let at_most = Some(2.0 * neck.high).filter(|h| h.is_finite());
        Cavity {
            verdict,
            ball: Some(ball),
            opening,
            at_most,
            faces: Vec::new(),
        }
    }

    /// The least room that counts as the asked one.
    fn enough(&self) -> f64 {
        self.asked * (1.0 - SHORT)
    }

    /// Whether a ball as large as asked fits where the largest is `r`, more than just.
    fn fits(&self, r: f64) -> bool {
        r > self.asked * (1.0 + SHORT)
    }

    /// The room a way from a place with room `r` has to have all along, for the place to be no
    /// hollow of its own.
    fn need(&self, r: f64) -> f64 {
        if self.fits(r) {
            (r / WIDER).max(self.enough())
        } else {
            r / WIDER
        }
    }

    /// Whether the cubes alone prove that a ball of radius `r` in cube `i` is in no hollow of its
    /// own: a way out, or to a place of `taken` that lies open or is a part of a hollow listed.
    fn drains(&self, i: usize, r: f64, taken: &[Taken]) -> bool {
        let Some((path, end, _)) = self.widest(i, taken, false) else {
            return false;
        };
        let (need, t) = (self.need(r), &self.tree);
        let cube = |i: usize| (t.middle(i), t.room(i));
        let all_along = path.windows(2).all(|w| match w {
            [a, b] => between(cube(*a), cube(*b)) >= need,
            _ => true,
        });
        let Some(last) = path.last().map(|&l| cube(l)).filter(|_| all_along) else {
            return false;
        };
        match end {
            End::Outside => last.1 - last.0.distance(t.way_off(last.0)) >= need,
            End::Taken(n) => taken.get(n).is_some_and(|t| {
                between(last, (t.at, t.room)) >= need && (t.listed || t.neck.low >= need)
            }),
        }
    }

    /// How far above the narrowest place's room the bound over all ways may stay.
    fn eps(&self) -> f64 {
        4.0 * self.close
    }

    /// Halves the cubes that `want` names until it names none. `false` when the points ran out.
    fn halve_while(&mut self, want: impl Fn(&Self, usize) -> bool) -> Result<bool> {
        loop {
            let which: Vec<usize> = self.tree.whole().filter(|&i| want(self, i)).collect();
            if which.is_empty() {
                return Ok(true);
            }
            if self.tree.left < which.len() * 8 + self.kept {
                return Ok(false);
            }
            if self.tree.halve(self.room, &which)? == 0 {
                return Ok(true);
            }
        }
    }

    /// Whether cube `i` has room worth a look and is larger than `share` of it.
    fn large(&self, i: usize, share: f64) -> bool {
        let t = &self.tree;
        let room = match t.cube(i).known {
            Known::Outside => return false,
            Known::Room(r) | Known::Apart(r) => r,
            Known::Nothing => 0.0,
        };
        // (by a wall a cube is small enough once it lets through no more than the smallest do)
        let small = room < self.least && t.most(i) <= self.least * (1.0 + COARSE);
        t.most(i) > self.least && t.reach(i) > share * room.max(self.least) && !small
    }

    /// Cubes small beside the room in them, all over the box.
    fn cover(&mut self) -> Result<bool> {
        self.halve_while(|s, i| s.large(i, COARSE))
    }

    /// Finer cubes where the room grows to no side: in the middle of passages and hollows.
    fn middles(&mut self) -> Result<bool> {
        self.halve_while(|s, i| {
            if !s.large(i, FINE) {
                return false;
            }
            let (at, room) = (s.tree.middle(i), s.tree.room(i));
            let mut near = Vec::new();
            s.tree.beside(i, &mut near);
            !near.iter().any(|&n| {
                let there = s.tree.room(n);
                there.is_finite() && there > room + STEEP * at.distance(s.tree.middle(n))
            })
        })
    }

    /// The groups of cubes that may be hollows, each by its cube with the greatest room, those with
    /// more room first.
    fn groups(&self) -> Vec<usize> {
        let t = &self.tree;
        let mut order: Vec<usize> = t
            .whole()
            .filter(|&i| !t.outside(i) && t.room(i) > 0.0 && t.most(i) > self.least)
            .collect();
        order.sort_by(|&a, &b| t.room(b).total_cmp(&t.room(a)).then(a.cmp(&b)));
        // Each group by its root: the cube with its greatest room, or the last for the outside.
        let outside = t.len();
        let mut groups = Joined {
            to: vec![NONE; outside + 1],
        };
        groups.put(outside, outside);
        let mut out = Vec::new();
        let mut near = Vec::new();
        for &i in &order {
            let room = t.room(i);
            groups.put(i, i);
            t.beside(i, &mut near);
            if t.on_border(i) {
                near.push(outside);
            }
            for &n in &near {
                let n = if t.outside(n) { outside } else { n };
                let (Some(own), Some(other)) = (groups.root(i), groups.root(n)) else {
                    continue;
                };
                if other == own {
                    continue;
                }
                let most = |g: usize| {
                    if g == outside {
                        f64::INFINITY
                    } else {
                        t.room(g)
                    }
                };
                let (stays, ends) = if most(other) >= most(own) {
                    (other, own)
                } else {
                    (own, other)
                };
                let r = most(ends);
                if r >= room * MAYBE || (r >= self.asked && room < self.asked) {
                    out.push(ends);
                }
                groups.put(ends, stays);
            }
        }
        let mut seen: HashSet<usize> = out.iter().copied().collect();
        seen.insert(outside);
        for &i in &order {
            if let Some(top) = groups.root(i) {
                if seen.insert(top) {
                    out.push(top);
                }
            }
        }
        out.sort_by(|&a, &b| t.room(b).total_cmp(&t.room(a)).then(a.cmp(&b)));
        out
    }

    /// The cube a ball in cube `i` comes to as it moves on to cubes near with more room.
    fn uphill(&self, mut i: usize) -> usize {
        let t = &self.tree;
        let mut near = Vec::new();
        loop {
            let (at, room) = (t.middle(i), t.room(i));
            let (mut open, mut best) = (vec![i], (room, i));
            let mut seen = HashSet::from([i]);
            while let Some(c) = open.pop() {
                t.beside(c, &mut near);
                for &n in &near {
                    let far = at.distance(t.middle(n));
                    if t.outside(n) || far > HOP * room || !seen.insert(n) {
                        continue;
                    }
                    let there = t.room(n);
                    // What the ball has at least all along the way there.
                    let least = between((at, room), (t.middle(n), there));
                    if there > best.0 && (room < self.asked || least >= self.asked) {
                        best = (there, n);
                    }
                    open.push(n);
                }
            }
            if best.1 == i {
                return i;
            }
            i = best.1;
        }
    }

    /// The middle of the largest ball that one in cube `i` can grow to while it moves and never
    /// shrinks, and its radius; `None` when it leaves the box.
    fn widest_from(&mut self, i: usize) -> Result<Option<(Point3, f64)>> {
        let mut at = (self.tree.middle(i), self.tree.room(i));
        for _ in 0..256 {
            let [low, high] = self.tree.bounds;
            if (0..3).any(|a| part(at.0, a) <= part(low, a) || part(at.0, a) >= part(high, a)) {
                return Ok(None);
            }
            let half = HOP * at.1 / crate::math::SQRT3;
            let (mut best, mut open, mut side) = (at, vec![at], half);
            while side > self.close * 1e-2 && !open.is_empty() {
                side /= 2.0;
                let points: Vec<Point3> = open
                    .iter()
                    .flat_map(|(p, _)| {
                        let p = *p;
                        (0..8_u8).map(move |c| {
                            let to = |bit: u8| if c & bit == 0 { -side } else { side };
                            p + Vec3::new(to(1), to(2), to(4))
                        })
                    })
                    .collect();
                let mut known = ask(self.room, &points, &mut self.tree.left)?;
                for (known, p) in known.iter_mut().zip(&points) {
                    *known = known.beside(*p, at);
                }
                open = kept(&points, &known, side * crate::math::SQRT3, &mut best);
                // (far from the middle of a hollow any larger ball will do to go on from)
                if best.1 > at.1 * 1.05 {
                    break;
                }
            }
            if best.1 <= at.1 + self.close {
                return Ok(Some(best));
            }
            let need = if self.fits(at.1) {
                (at.1 * 0.99).max(self.enough())
            } else {
                at.1 * 0.99
            };
            let least = self
                .narrowest(&[at.0, best.0], self.close, need)?
                .map_or(0.0, |(low, _, _)| low);
            if least < need {
                return Ok(Some(at));
            }
            at = best;
        }
        Ok(Some(at))
    }

    /// The way from cube `from` to the outside or a hollow of `taken` whose least room is
    /// greatest: by the room known to be in the cubes, or the `most` there may be. The cubes, the
    /// end, and that room.
    fn widest(&self, from: usize, taken: &[Taken], most: bool) -> Option<(Vec<usize>, End, f64)> {
        let t = &self.tree;
        let room = |i: usize| if most { t.most(i) } else { t.room(i) };
        let ends: HashMap<usize, usize> = taken
            .iter()
            .enumerate()
            .map(|(n, k)| (t.holding(k.at), n))
            .collect();
        // For each cube the most room a way to it has all along, and the cube before it there.
        let mut reached = vec![(0.0, NONE); self.tree.len()];
        if let Some(first) = reached.get_mut(from) {
            first.0 = room(from);
        }
        let mut heap = BinaryHeap::from([Key(room(from), from)]);
        let mut near = Vec::new();
        while let Some(Key(least, i)) = heap.pop() {
            if reached.get(i).is_some_and(|(r, _)| *r > least) {
                continue;
            }
            let end = match ends.get(&i) {
                Some(&n) => Some(End::Taken(n)),
                None if t.outside(i) || t.on_border(i) => Some(End::Outside),
                None => None,
            };
            if let Some(end) = end {
                let mut path = vec![i];
                let mut at = i;
                while let Some(&(_, before)) = reached.get(at).filter(|(_, b)| *b != NONE) {
                    path.push(before);
                    at = before;
                }
                path.reverse();
                return Some((path, end, least));
            }
            t.beside(i, &mut near);
            for &n in &near {
                let r = room(n).min(least);
                match reached.get_mut(n) {
                    Some(best) if r > best.0 => *best = (r, i),
                    _ => continue,
                }
                heap.push(Key(r, n));
            }
        }
        None
    }

    /// The narrowest place on the widest way from `from` out, or to a place of `taken`; the first
    /// one found for a way with room `goal` all along. Where its bounds leave open whether it is as
    /// wide as asked, it is measured more closely.
    fn neck(&mut self, from: Point3, taken: &[Taken], goal: f64) -> Result<(Neck, Option<usize>)> {
        let none = Neck {
            place: None,
            low: 0.0,
            high: f64::INFINITY,
        };
        let mut found = self.measured(from, taken, goal, (none, None))?;
        let close = self.close;
        for _ in 0..FINER {
            let (best, _) = &found;
            let open = best.low < self.enough() && best.high >= self.enough();
            // (only one measured as closely as it was asked: the others stay open for other reasons)
            let near = |(_, _, room): (Point3, Vec3, f64)| best.high <= room + 2.0 * self.eps();
            if !open || best.low >= goal || !best.place.is_some_and(near) {
                break;
            }
            self.close /= TIMES;
            let left = self.tree.left;
            self.tree.left = left / SHARE;
            let some = self.tree.left;
            found = self.measured(from, taken, goal, found)?;
            self.tree.left = left - (some - self.tree.left.min(some));
        }
        self.close = close;
        Ok(found)
    }

    /// [`Self::neck`], measured to [`Self::close`], from what is known of it.
    fn measured(
        &mut self,
        from: Point3,
        taken: &[Taken],
        goal: f64,
        (mut best, mut end): (Neck, Option<usize>),
    ) -> Result<(Neck, Option<usize>)> {
        let mut closer = CLOSER;
        // The narrowest places of the ways measured so far, and the room there.
        let mut tried: Vec<(Point3, f64)> = Vec::new();
        let mut next = self.widest(self.tree.holding(from), taken, false);
        for _ in 0..ROUNDS {
            if let Some((path, to, _)) = next.take() {
                let found = self.along(&self.points(from, &path, to, taken), goal)?;
                if let Some((at, along, room)) = found.place.filter(|_| found.low < goal) {
                    tried.push((at, room));
                    self.close_across(at, along, room)?;
                }
                if found.low > best.low {
                    end = if let End::Taken(n) = to {
                        Some(n)
                    } else {
                        None
                    };
                    best = Neck {
                        high: best.high,
                        ..found
                    };
                }
                if best.low >= goal {
                    break;
                }
            }
            let room = best.place.map_or(0.0, |(_, _, r)| r);
            let Some((path, to, high)) = self.widest(self.tree.holding(from), taken, true) else {
                best.high = best.high.min(room);
                break;
            };
            best.high = high;
            let known = best.low >= self.enough() || high < self.enough();
            let close = if known {
                (room * NEAR).max(room + self.eps())
            } else {
                room + self.eps()
            };
            if (best.place.is_some() && high <= close) || self.tree.left == 0 {
                break;
            }
            // Cubes with less room than is looked at let a way seem open: look at smaller rooms.
            if room.max(high) < 1.5 * self.least
                || (room < 1.5 * self.least && high < 2.0 * self.least)
            {
                if closer == 0 {
                    break;
                }
                closer -= 1;
                self.least /= 2.0;
                if !self.cover()? {
                    break;
                }
                if best.place.is_none() {
                    next = self.widest(self.tree.holding(from), taken, false);
                }
                continue;
            }
            // Another way than those measured, all through room that is known: that one is next.
            let new = path.iter().all(|&i| {
                let at = self.tree.middle(i);
                self.tree.room(i) > 0.0
                    && !tried
                        .iter()
                        .any(|(p, r)| p.distance(at) < r.max(self.tree.reach(i)))
            });
            if new {
                next = Some((path, to, high));
                continue;
            }
            let which: Vec<usize> = path
                .into_iter()
                .filter(|&i| self.tree.most(i) > self.tree.room(i).max(room) + self.eps())
                .collect();
            if self.tree.left < 8 * which.len() || self.tree.halve(self.room, &which)? == 0 {
                break;
            }
        }
        Ok((best, end))
    }

    /// The way through the cubes `path`, from `from` in the first on out or to a hollow known.
    fn points(&self, from: Point3, path: &[usize], to: End, taken: &[Taken]) -> Vec<Point3> {
        let mut way: Vec<Point3> = path.iter().map(|&i| self.tree.middle(i)).collect();
        if let Some(first) = way.first_mut() {
            *first = from;
        }
        match to {
            End::Outside => way.extend(way.last().map(|&last| self.tree.way_off(last))),
            End::Taken(n) => way.extend(taken.get(n).map(|t| t.at)),
        }
        way
    }

    /// Halves the cubes the plane through `at` across `along` cuts until none of those that hang
    /// together round `at` may have more room than `room`, by more than [`Self::eps`].
    fn close_across(&mut self, at: Point3, along: Vec3, room: f64) -> Result<()> {
        for _ in 0..super::tree::DEEPEST {
            let mut open = vec![self.tree.holding(at)];
            let mut seen: HashSet<usize> = open.iter().copied().collect();
            let (mut which, mut near) = (Vec::new(), Vec::new());
            while let Some(i) = open.pop() {
                if self.tree.outside(i) {
                    continue;
                }
                let half = self.tree.side(i) / 2.0;
                let off = (self.tree.middle(i) - at).dot(along).abs();
                let wide: f64 = (0..3).map(|a| part(along, a).abs()).sum();
                if off > half * wide || self.tree.most(i) <= room / 2.0 {
                    continue;
                }
                // (the plane runs on into wider space there: it does not close the way)
                if self.tree.room(i) > room + self.eps() {
                    return Ok(());
                }
                if self.tree.most(i) > room + self.eps() && self.tree.reach(i) > self.eps() / 4.0 {
                    which.push(i);
                }
                self.tree.beside(i, &mut near);
                open.extend(near.iter().copied().filter(|&n| seen.insert(n)));
            }
            if which.is_empty()
                || self.tree.left < 8 * which.len()
                || self.tree.halve(self.room, &which)? == 0
            {
                break;
            }
        }
        Ok(())
    }

    /// The narrowest place on the way along `way`, once its points are moved across it to where
    /// the room is greatest, measured to `close`.
    fn along(&mut self, way: &[Point3], goal: f64) -> Result<Neck> {
        self.met.clear();
        let mut way = self.shortened(way)?;
        let mut best = Neck {
            place: None,
            low: 0.0,
            high: f64::INFINITY,
        };
        // (the first point is the middle of the hollow)
        let turned: Vec<(Point3, Vec3)> = (1..way.len())
            .filter_map(|i| {
                let before = *way.get(i - 1)?;
                let after = way.get(i + 1).or_else(|| way.get(i))?;
                Some((*way.get(i)?, (*after - before).length_and_unit()?.1))
            })
            .collect();
        if turned.len() + 1 == way.len() {
            let moved = self.across(&turned, 1e-1)?;
            for (p, (to, _)) in way.iter_mut().skip(1).zip(moved) {
                *p = to;
            }
            let apart = self.close;
            way.dedup_by(|b, a| b.distance(*a) < apart);
        }
        for close in [32.0 * self.close, self.close] {
            for _ in 0..40 {
                let Some((low, (at, there), seg)) = self.narrowest(&way, close, goal)? else {
                    return Ok(best);
                };
                let ends = way.get(seg).copied().zip(way.get(seg + 1).copied());
                let Some((_, along)) = ends.and_then(|(a, b)| (b - a).length_and_unit()) else {
                    return Ok(best);
                };
                let (to, room) = self
                    .across(&[(at, along)], 1e-3)?
                    .first()
                    .copied()
                    .unwrap_or((at, there));
                if low > best.low {
                    best = Neck {
                        place: Some((to, along, room)),
                        low,
                        high: f64::INFINITY,
                    };
                }
                if low >= goal || room <= there + close {
                    break;
                }
                // (in place of a point that is there already: a piece without a length has no way)
                let same = |p: Option<&Point3>| p.is_some_and(|p| p.distance(to) < self.close);
                let last = way.len() - 1;
                match [seg, seg + 1].into_iter().find(|&i| same(way.get(i))) {
                    Some(i) if i == 0 || i == last => break,
                    Some(i) => {
                        if let Some(p) = way.get_mut(i) {
                            *p = to;
                        }
                    }
                    None => way.insert(seg + 1, to),
                }
            }
        }
        Ok(best)
    }

    /// [`ask`] for points of which many were asked for already.
    fn again(&mut self, points: &[Point3]) -> Result<Vec<Known>> {
        let bits = |p: &Point3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        let new: Vec<Point3> = points
            .iter()
            .filter(|p| !self.met.contains_key(&bits(p)))
            .copied()
            .collect();
        let known = ask(self.room, &new, &mut self.tree.left)?;
        self.met.extend(new.iter().map(bits).zip(known));
        Ok(points
            .iter()
            .map(|p| self.met.get(&bits(p)).copied().unwrap_or(Known::Nothing))
            .collect())
    }

    /// `way` without the points that a ball round the one before has in it.
    fn shortened(&mut self, way: &[Point3]) -> Result<Vec<Point3>> {
        let known = ask(self.room, way, &mut self.tree.left)?;
        let mut out: Vec<Point3> = Vec::new();
        let mut held: Option<(Point3, f64)> = None;
        let last = way.len().saturating_sub(1);
        for (i, (p, k)) in way.iter().zip(known).enumerate() {
            let k = held.map_or(k, |by| k.beside(*p, by));
            let room = if let Known::Room(r) = k { r } else { 0.0 };
            if i == last || held.is_none_or(|(q, r)| p.distance(q) > 0.5 * r.min(room)) {
                out.push(*p);
                held = Some((*p, room));
            }
        }
        Ok(out)
    }

    /// The least room along `way`: what it is at least, a point with the least found (the middle of
    /// the longest stretch of such points) and its room, and which part of the way it is on.
    /// Measured to `close`, and no closer than tells whether it is `goal`.
    fn narrowest(&mut self, way: &[Point3], close: f64, goal: f64) -> Result<Option<Least>> {
        /// The most points on one way.
        const MOST: usize = 400_000;
        let room = |k: Known| match k {
            Known::Room(r) => r,
            _ => 0.0,
        };
        let mut known = self.again(way)?;
        let mut by = None;
        for (p, k) in way.iter().zip(&mut known) {
            *k = by.map_or(*k, |by| k.beside(*p, by));
            by = Some((*p, room(*k)));
        }
        for (p, k) in way.iter().zip(&mut known).rev() {
            *k = by.map_or(*k, |by| k.beside(*p, by));
            by = Some((*p, room(*k)));
        }
        let rooms: Vec<f64> = known.into_iter().map(room).collect();
        let mut best = rooms.iter().copied().fold(f64::INFINITY, f64::min);
        let mut low = f64::INFINITY;
        // Stretches: the part of the way, from and to on it, and the room at both.
        let mut open: Vec<(usize, [f64; 2], [f64; 2])> = rooms
            .windows(2)
            .enumerate()
            .filter_map(|(i, w)| Some((i, [0.0, 1.0], [*w.first()?, *w.get(1)?])))
            .collect();
        let mut points: Vec<(usize, f64, f64)> = open
            .iter()
            .flat_map(|(i, t, r)| t.iter().zip(r).map(|(t, r)| (*i, *t, *r)))
            .collect();
        let on = |i: usize, t: f64| {
            let (a, b) = (
                way.get(i).copied().unwrap_or_default(),
                way.get(i + 1).copied().unwrap_or_default(),
            );
            a + (b - a) * t
        };
        while !open.is_empty() {
            let mut split = Vec::new();
            for (i, t, r) in open {
                let least = between((on(i, t[0]), r[0]), (on(i, t[1]), r[1]));
                if least >= goal.min(best - close) || points.len() > MOST || self.tree.left == 0 {
                    low = low.min(least);
                } else {
                    split.push((i, t, r));
                }
            }
            let middles: Vec<Point3> = split
                .iter()
                .map(|(i, t, _)| on(*i, (t[0] + t[1]) / 2.0))
                .collect();
            let known = self.again(&middles)?;
            open = Vec::new();
            for ((i, t, r), k) in split.into_iter().zip(known) {
                let m = (t[0] + t[1]) / 2.0;
                let p = on(i, m);
                let there = (t.iter().zip(&r)).fold(k, |k, (t, r)| k.beside(p, (on(i, *t), *r)));
                let there = room(there);
                best = best.min(there);
                points.push((i, m, there));
                open.push((i, [t[0], m], [r[0], there]));
                open.push((i, [m, t[1]], [there, r[1]]));
            }
        }
        // (a stretch passed while the least was not known yet may hold less than it is now)
        low = low.min(best);
        points.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut run: Option<(usize, usize)> = None;
        let mut longest: Option<(f64, usize, usize)> = None;
        let at = |n: usize| points.get(n).map(|p| on(p.0, p.1));
        for (n, p) in points.iter().enumerate() {
            run = match run {
                _ if p.2 > best + close => None,
                Some((from, _)) => Some((from, n)),
                None => Some((n, n)),
            };
            if let Some((from, to)) = run {
                let long = at(from).zip(at(to)).map_or(0.0, |(a, b)| a.distance(b));
                if longest.is_none_or(|(l, _, _)| long > l) {
                    longest = Some((long, from, to));
                }
            }
        }
        let Some((long, from, to)) = longest else {
            return Ok(None);
        };
        let middle = (from..=to)
            .filter_map(|n| Some((n, at(n)?.distance(at(from)?))))
            .min_by(|a, b| {
                (a.1 - long / 2.0)
                    .abs()
                    .total_cmp(&(b.1 - long / 2.0).abs())
            });
        Ok(middle.and_then(|(n, _)| Some((low, (at(n)?, points.get(n)?.2), points.get(n)?.0))))
    }

    /// For each place and way there: the place with the greatest room near it in the plane across
    /// the way, and that room, found to `fine` of `close`.
    fn across(&mut self, places: &[(Point3, Vec3)], fine: f64) -> Result<Vec<(Point3, f64)>> {
        struct Item {
            best: (Point3, f64),
            start: (Point3, f64),
            axes: [Vec3; 2],
            open: Vec<(Point3, f64)>,
            half: f64,
            side: f64,
            tries: usize,
        }
        let at: Vec<Point3> = places.iter().map(|(p, _)| *p).collect();
        let known = ask(self.room, &at, &mut self.tree.left)?;
        let mut items: Vec<Item> = Vec::new();
        for ((p, along), known) in places.iter().zip(known) {
            let start = (
                *p,
                if let Known::Room(r) = known {
                    r.max(0.0)
                } else {
                    0.0
                },
            );
            let axes = match cad_geom::vector::unit_ortho_vectors(along.to_array(), None) {
                Ok([_, u, v]) => [Vec3::from_array(u), Vec3::from_array(v)],
                Err(_) => [Vec3::ZERO; 2],
            };
            let half = 0.9 * start.1.max(self.close);
            items.push(Item {
                best: start,
                start,
                axes,
                open: vec![start],
                half,
                side: half,
                tries: 8,
            });
        }
        loop {
            let mut points = Vec::new();
            for item in &mut items {
                if item.side <= self.close * fine || item.open.is_empty() {
                    // Once more from there when it went far.
                    let far = item.best.0.distance(item.start.0) >= item.half / 2.0;
                    if !far || item.tries == 0 {
                        item.open.clear();
                        continue;
                    }
                    item.tries -= 1;
                    item.start = item.best;
                    item.half = 0.9 * item.best.1.max(self.close);
                    item.side = item.half;
                    item.open = vec![item.best];
                }
                item.side /= 2.0;
                let ([u, v], side) = (item.axes, item.side);
                for (p, _) in &item.open {
                    for (a, b) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                        points.push(*p + u * (a * side) + v * (b * side));
                    }
                }
            }
            if points.is_empty() {
                break;
            }
            let mut known = ask(self.room, &points, &mut self.tree.left)?;
            // (off the box the room grows without end: the way is out there already)
            for (known, p) in known.iter_mut().zip(&points) {
                if self.tree.past(*p) {
                    *known = Known::Nothing;
                }
            }
            let (mut points, mut known) = (points.as_slice(), known.as_slice());
            for item in &mut items {
                let n = (4 * item.open.len()).min(points.len()).min(known.len());
                if n == 0 {
                    continue;
                }
                let split = points.split_at_checked(n).zip(known.split_at_checked(n));
                let Some(((own, rest), (said, others))) = split else {
                    break;
                };
                (points, known) = (rest, others);
                let beside = |(k, p): (&Known, &Point3)| k.beside(*p, item.start);
                let said: Vec<Known> = said.iter().zip(own).map(beside).collect();
                item.open = kept(
                    own,
                    &said,
                    item.side * std::f64::consts::SQRT_2,
                    &mut item.best,
                );
            }
        }
        Ok(items.into_iter().map(|i| i.best).collect())
    }
}

/// Of `points` with what is `known` of the room there: the best into `best`, and those that may
/// have a better one within `reach`, a few of the widest.
fn kept(
    points: &[Point3],
    known: &[Known],
    reach: f64,
    best: &mut (Point3, f64),
) -> Vec<(Point3, f64)> {
    let mut open: Vec<(Point3, f64)> = points
        .iter()
        .zip(known)
        .filter_map(|(p, k)| match k {
            Known::Room(r) => Some((*p, *r)),
            _ => None,
        })
        .collect();
    for &(p, r) in &open {
        if r > best.1 {
            *best = (p, r);
        }
    }
    open.retain(|(_, r)| r + reach > best.1);
    open.sort_by(|a, b| b.1.total_cmp(&a.1));
    open.truncate(KEPT);
    open
}

#[cfg(test)]
mod tests {
    use super::{narrower, Neck};

    /// A way off through a second place: no wider than proved for both, and the second's bound holds
    /// only where the way there is proved wider than that; else another way round it may be wider.
    #[test]
    fn a_bound_past_a_second_place_holds_for_all_ways() {
        let neck = |low, high| Neck {
            place: None,
            low,
            high,
        };
        for (to, on, low, high) in [
            ((1.0, 1.5), (2.0, 2.1), 1.0, 1.5),
            ((1.9, 2.5), (2.0, 2.1), 1.9, 2.5),
            ((2.2, 2.5), (2.0, 2.1), 2.0, 2.1),
        ] {
            let both = narrower(&neck(to.0, to.1), &neck(on.0, on.1));
            assert_eq!((both.low, both.high), (low, high));
        }
    }
}
