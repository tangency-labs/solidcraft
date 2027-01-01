//! Which of several rigid parts stay where they are when only their contacts push on them.
//!
//! Parts that rest on each other without friction stay exactly when every part's weight can be
//! balanced by pushes at the contacts: there are forces, none of them pulling, that leave no part
//! a force or a turn. When there are none, the parts can move so that no contact is pressed in and
//! weight goes down, and that motion says which of them sink. Both come out of one linear program:
//! its answer is the forces, or its dual the motion.
//!
//! How a part's weight divides between several supports needs no guess: the question is only
//! whether some division balances everything.

use super::balance::{Balance, Column, balance};
use super::footing;
use crate::vector::{add, cross, dot, length, scaled, sub};

/// A part that is free to move: its centre of mass and its mass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Load {
    /// The centre of mass.
    pub centre: [f64; 3],
    /// The mass, above 0, in any unit all of them share.
    pub mass: f64,
}

/// A point where a contact pushes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Push {
    /// Where.
    pub at: [f64; 3],
    /// The unit direction it pushes `on` in.
    pub normal: [f64; 3],
    /// The part it pushes, by its index in the loads; none for something that doesn't move.
    pub on: Option<usize>,
    /// The part that pushes and is pushed back; none for something that doesn't move.
    pub by: Option<usize>,
}

/// What holds a part where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Its contacts balance its weight, pushing square to their faces only.
    Stands,
    /// They don't, but contacts that also held along their faces could: friction, however much it
    /// takes, might keep it.
    ByFrictionOnly,
    /// No push or friction at these contacts can keep it where it is.
    Falls,
}

/// How a part is held ([`standing`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    /// Whether its contacts keep it where it is.
    pub standing: Standing,
    /// The parts it carries, on it or on one another, by index in rising order: for a part that
    /// stands, without those that fall.
    pub carries: Vec<usize>,
    /// The centre of mass of the part and what it carries.
    pub centre: [f64; 3],
    /// How far that centre is inside the outline of the points the part and what it carries stand
    /// on, seen from above ([`footing`]): negative outside. `None` where this distance doesn't
    /// decide it, because a contact slopes, one pushes from above, parts carry each other, or
    /// contacts from the side are what keeps it up.
    pub margin: Option<f64>,
}

/// How much of the weight on a part may stay unbalanced, as a share of it: an offset of its
/// centre of a ten-millionth of its reach.
pub(super) const UNBALANCED: f64 = 1e-7;

/// The least share of a part's scale that rounding leaves alone: what stays unbalanced below it
/// says nothing about a part, however light it is beside what it could carry.
pub(super) const ROUNDING: f64 = 1e-10;

/// How far off level (the sine of the angle) a contact still counts as level.
const LEVEL: f64 = 1e-7;

/// The largest table a balance may take (numbers held).
const MOST_CELLS: usize = 16_000_000;

/// What weighing up contacts may cost ([`standing`]), for one call or for several that share it,
/// and when to stop early. Counted in numbers worked through, not in time, so that the same parts
/// get the same answer on every machine.
pub struct Effort<'a> {
    left: u64,
    stop: &'a dyn Fn() -> bool,
}

impl<'a> Effort<'a> {
    /// As much as takes a few seconds, all calls that share it together. `stop` is asked again
    /// and again on the way: true ends it.
    #[must_use]
    pub fn new(stop: &'a dyn Fn() -> bool) -> Self {
        Self {
            left: MOST_WORK,
            stop,
        }
    }

    /// Takes `work` off what is left: `None` when that is not enough, or when asked to stop.
    pub(super) fn spend(&mut self, work: usize) -> Option<()> {
        if (self.stop)() {
            return None;
        }
        let left = u64::try_from(work)
            .ok()
            .and_then(|work| self.left.checked_sub(work));
        self.left = left.unwrap_or(0);
        left.map(|_| ())
    }
}

/// The numbers an [`Effort`] may work through.
const MOST_WORK: u64 = 9_000_000_000;

/// What holds each of `loads` where it is, resting on each other and on things that don't move
/// through `pushes`. A part that rests on one that falls falls with it unless the others hold it,
/// and one tipped by what it carries falls too: what is left is asked again without them until
/// nothing more falls. `None` for a number that is not finite, a mass that is not above 0, a push
/// that names a part not there or doesn't have a unit direction, or when `effort` ends first.
#[must_use]
pub fn standing(loads: &[Load], pushes: &[Push], effort: &mut Effort) -> Option<Vec<Held>> {
    let finite = |v: [f64; 3]| v.iter().all(|x| x.is_finite());
    let known = |part: Option<usize>| part.is_none_or(|i| i < loads.len());
    let sound = loads
        .iter()
        .all(|l| finite(l.centre) && l.mass.is_finite() && l.mass > 0.0)
        && pushes.iter().all(|p| {
            finite(p.at)
                && finite(p.normal)
                && (length(p.normal) - 1.0).abs() < 1e-6
                && known(p.on)
                && known(p.by)
        });
    if !sound {
        return None;
    }
    // Every push from the side that is below.
    let pushes: Vec<Push> = pushes
        .iter()
        .map(|p| {
            if p.normal[2] < 0.0 {
                let normal = scaled(p.normal, -1.0);
                Push {
                    at: p.at,
                    normal,
                    on: p.by,
                    by: p.on,
                }
            } else {
                *p
            }
        })
        .collect();
    let pile = Pile::new(loads, &pushes);
    let none = vec![false; loads.len()];
    let stacks: Vec<Stack> = (0..loads.len()).map(|i| pile.stack(i, &none)).collect();
    let weights: Vec<f64> = stacks.iter().map(|s| s.mass).collect();
    let all: Vec<usize> = (0..loads.len()).collect();
    let falls = pile.falling(&all, &none, &weights, &none, effort)?;
    let fell = |i: &usize| falls.get(*i) != Some(&false);
    let loose: Vec<usize> = all.iter().copied().filter(fell).collect();
    let rough = if loose.is_empty() {
        none
    } else {
        pile.falling_rough(&loose, &weights, effort)?
    };
    let slides = |i: &usize| rough.get(*i) == Some(&false);
    let held = stacks.into_iter().enumerate().map(|(i, s)| {
        let standing = if !fell(&i) {
            Standing::Stands
        } else if slides(&i) && s.carries.iter().all(slides) {
            Standing::ByFrictionOnly
        } else {
            Standing::Falls
        };
        // What stands is measured without what falls, on it or under it.
        let s = match standing {
            Standing::Stands => pile.stack(i, &falls),
            _ => s,
        };
        Held {
            standing,
            carries: s.carries,
            centre: s.centre,
            margin: s
                .margin
                .filter(|m| *m >= 0.0 || !s.leans || standing == Standing::Falls),
        }
    });
    Some(held.collect())
}

/// A part and what it carries, taken as one.
struct Stack {
    carries: Vec<usize>,
    centre: [f64; 3],
    mass: f64,
    margin: Option<f64>,
    /// Something touches it from the side.
    leans: bool,
    /// How far its lowest contacts are from its centre.
    reach: f64,
    /// Its lowest contacts are all at one height: friction at them doesn't turn it.
    flat: bool,
}

impl Stack {
    /// Its centre is outside its feet, and nothing else touches it: it can't stay as one.
    fn is_over_an_edge(&self) -> bool {
        !self.leans && self.margin.is_some_and(|m| m < -UNBALANCED * self.reach)
    }
}

/// The parts and the contacts between them, each push from the side that is below.
struct Pile<'a> {
    loads: &'a [Load],
    pushes: &'a [Push],
    /// The pushes each part takes part in, by their place, in rising order.
    touch: Vec<Vec<usize>>,
}

impl<'a> Pile<'a> {
    fn new(loads: &'a [Load], pushes: &'a [Push]) -> Self {
        let mut touch: Vec<Vec<usize>> = vec![Vec::new(); loads.len()];
        for (i, push) in pushes.iter().enumerate() {
            let by = push.by.filter(|by| Some(*by) != push.on);
            for part in [push.on, by].into_iter().flatten() {
                if let Some(touch) = touch.get_mut(part) {
                    touch.push(i);
                }
            }
        }
        Self {
            loads,
            pushes,
            touch,
        }
    }

    /// The pushes `part` takes part in, without those of parts in `gone`.
    fn of(&self, part: usize, gone: &[bool]) -> impl Iterator<Item = (usize, &'a Push)> {
        let there = |part: Option<usize>| part.is_none_or(|p| gone.get(p) != Some(&true));
        let touch = self.touch.get(part).into_iter().flatten();
        touch
            .filter_map(|i| Some((*i, self.pushes.get(*i)?)))
            .filter(move |(_, p)| there(p.on) && there(p.by))
    }

    /// The most a [`Pile::stack`] works through.
    fn stack_work(&self) -> usize {
        self.loads.len() + 16 * self.pushes.len()
    }

    /// `part` and what it carries, as if what is `gone` were not there.
    fn stack(&self, part: usize, gone: &[bool]) -> Stack {
        let mut inside = vec![false; self.loads.len()];
        let mut enter = |part: usize| {
            inside
                .get_mut(part)
                .is_some_and(|there| !std::mem::replace(there, true))
        };
        enter(part);
        let mut all = vec![part];
        let mut at = 0;
        let mut round = false;
        while let Some(below) = all.get(at).copied() {
            at += 1;
            for (_, push) in self
                .of(below, gone)
                .filter(|(_, p)| p.by == Some(below) && p.normal[2] > LEVEL)
            {
                let Some(on) = push.on else { continue };
                round |= on == part;
                if enter(on) {
                    all.push(on);
                }
            }
        }
        let members = || all.iter().filter_map(|i| self.loads.get(*i));
        let mass: f64 = members().map(|l| l.mass).sum();
        let centre = members().fold([0.0; 3], |sum, l| add(sum, scaled(l.centre, l.mass / mass)));
        let within = |part: Option<usize>| part.is_some_and(|p| inside.get(p) == Some(&true));
        let outside: Vec<&Push> = all
            .iter()
            .flat_map(|i| self.of(*i, gone).map(|(_, p)| p))
            .filter(|p| within(p.on) != within(p.by))
            .collect();
        // Contacts from the side bear no weight: over its feet it stands without them.
        let from_the_side = |p: &Push| p.normal[2].abs() <= LEVEL;
        let leans = outside.iter().any(|p| from_the_side(p));
        let feet = || outside.iter().filter(|p| !from_the_side(p));
        let level =
            feet().all(|p| within(p.on) && length([p.normal[0], p.normal[1], 0.0]) <= LEVEL);
        let points: Vec<[f64; 2]> = feet().map(|p| [p.at[0], p.at[1]]).collect();
        let margin = (level && !round && !points.is_empty())
            .then(|| footing(&points, [centre[0], centre[1]]))
            .filter(|f| f.nearest.is_some())
            .map(|f| f.margin);
        let reach = outside
            .iter()
            .map(|p| length(sub(p.at, centre)))
            .fold(0.0, f64::max);
        let heights = || feet().map(|p| p.at[2]);
        let (low, high) = (
            heights().fold(f64::INFINITY, f64::min),
            heights().fold(f64::NEG_INFINITY, f64::max),
        );
        let flat = high - low <= ROUNDING * reach;
        let mut carries: Vec<usize> = all.into_iter().filter(|p| *p != part).collect();
        carries.sort_unstable();
        Stack {
            carries,
            centre,
            mass,
            margin,
            leans,
            reach,
            flat,
        }
    }

    /// Which parts don't stay even were there friction at every contact, however much it takes, of
    /// those in `loose`, which don't without: of the others it says nothing.
    fn falling_rough(
        &self,
        loose: &[usize],
        weights: &[f64],
        effort: &mut Effort,
    ) -> Option<Vec<bool>> {
        let count = self.loads.len();
        let (none, every) = (vec![false; count], vec![true; count]);
        // What falls while all the others are held falls for certain, and a few parts tell it.
        let fell = self.falling(loose, &none, weights, &every, effort)?;
        let stays = |p: &usize| fell.get(*p) == Some(&false);
        if !loose.iter().any(stays) {
            return Some(fell);
        }
        // The rest stays for certain when friction at its own contacts is enough.
        let own: Vec<bool> = (0..count)
            .map(|p| loose.contains(&p) && stays(&p))
            .collect();
        let left: Vec<usize> = (0..count).filter(stays).collect();
        let held = self.falling(&left, &fell, weights, &own, effort)?;
        if held == fell {
            return Some(held);
        }
        self.falling(&left, &fell, weights, &every, effort)
    }

    /// Which of `parts` don't stay, besides what is `gone`; any other part is held where it is.
    /// What rests on each other is balanced as one; the parts of it that sink are taken away, and
    /// the rest has to stand without them. So are the parts that tip under what sank off them,
    /// and what is left is asked again. `weights`: what each part's contacts have to bear, the
    /// measure of what may stay unbalanced on it. `rough`: the parts with friction at their
    /// contacts.
    fn falling(
        &self,
        parts: &[usize],
        gone: &[bool],
        weights: &[f64],
        rough: &[bool],
        effort: &mut Effort,
    ) -> Option<Vec<bool>> {
        let mut fell = gone.to_vec();
        let mut open = self.clusters(parts, &fell);
        let mut stay: Vec<Vec<usize>> = Vec::new();
        loop {
            let before = fell.clone();
            while let Some(parts) = open.pop() {
                let sinking = self.sinking(&parts, weights, &fell, rough, effort)?;
                if sinking.is_empty() {
                    stay.push(parts);
                    continue;
                }
                open.extend(self.without(parts, &sinking, &mut fell));
            }
            let sank = |p: &usize| fell.get(*p) == Some(&true);
            let mut tipped = Vec::new();
            for part in stay.iter().flatten() {
                let s = self.stack(*part, &before);
                effort.spend(self.stack_work())?;
                if s.carries.iter().any(sank) && self.tips(*part, &s, weights, rough, effort)? {
                    tipped.push(*part);
                }
            }
            if tipped.is_empty() {
                return Some(fell);
            }
            let (shaken, still) = std::mem::take(&mut stay)
                .into_iter()
                .partition(|parts| parts.iter().any(|p| tipped.contains(p)));
            stay = still;
            for parts in shaken {
                open.extend(self.without(parts, &tipped, &mut fell));
            }
        }
    }

    /// Whether a part that would stand alone doesn't under the stack `s` it carries, all of which
    /// would stand were the part held: the part tips, and what it carries goes with it.
    fn tips(
        &self,
        part: usize,
        s: &Stack,
        weights: &[f64],
        rough: &[bool],
        effort: &mut Effort,
    ) -> Option<bool> {
        if !s.is_over_an_edge() {
            return Some(false);
        }
        // Only what it carries, and the part as something that doesn't move.
        let mut gone = vec![true; self.loads.len()];
        for p in s.carries.iter().chain([&part]) {
            if let Some(gone) = gone.get_mut(*p) {
                *gone = false;
            }
        }
        // One that is over an edge itself answers it without weighing anything up.
        for p in &s.carries {
            effort.spend(self.stack_work())?;
            let own = self.stack(*p, &gone);
            if own.is_over_an_edge() && (own.flat || rough.get(*p) != Some(&true)) {
                return Some(false);
            }
        }
        for parts in self.clusters(&s.carries, &gone) {
            if !self
                .sinking(&parts, weights, &gone, rough, effort)?
                .is_empty()
            {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Takes `parts` in `away` out as fallen, and splits the others into what still rests on each
    /// other.
    fn without(&self, parts: Vec<usize>, away: &[usize], fell: &mut [bool]) -> Vec<Vec<usize>> {
        let (gone, left): (Vec<usize>, Vec<usize>) =
            parts.into_iter().partition(|p| away.contains(p));
        for part in gone {
            if let Some(f) = fell.get_mut(part) {
                *f = true;
            }
        }
        self.clusters(&left, fell)
    }

    /// `parts` split into those that push on each other, each in rising order.
    fn clusters(&self, parts: &[usize], gone: &[bool]) -> Vec<Vec<usize>> {
        let mut waits = vec![false; self.loads.len()];
        for part in parts {
            if let Some(waits) = waits.get_mut(*part) {
                *waits = true;
            }
        }
        let mut take = |part: usize| {
            waits
                .get_mut(part)
                .is_some_and(|waits| std::mem::replace(waits, false))
        };
        let mut out = Vec::new();
        for first in parts {
            if !take(*first) {
                continue;
            }
            let mut cluster = vec![*first];
            let mut at = 0;
            while let Some(part) = cluster.get(at).copied() {
                at += 1;
                for (_, push) in self.of(part, gone) {
                    cluster.extend(
                        [push.on, push.by]
                            .into_iter()
                            .flatten()
                            .filter(|p| take(*p)),
                    );
                }
            }
            cluster.sort_unstable();
            out.push(cluster);
        }
        out
    }

    /// The parts of a cluster that sink; none when it is balanced. Every other part that is not
    /// `gone` is held where it is.
    fn sinking(
        &self,
        parts: &[usize],
        weights: &[f64],
        gone: &[bool],
        rough: &[bool],
        effort: &mut Effort,
    ) -> Option<Vec<usize>> {
        let place = |part: Option<usize>| part.and_then(|p| parts.binary_search(&p).ok());
        let mut here: Vec<(usize, &Push)> = parts.iter().flat_map(|p| self.of(*p, gone)).collect();
        here.sort_unstable_by_key(|(i, _)| *i);
        here.dedup_by_key(|(i, _)| *i);
        if here.is_empty() {
            return Some(parts.to_vec());
        }
        let rows = parts.len() * 6;
        if here.len().checked_mul(4 * 12)?.checked_add(rows * rows)? > MOST_CELLS {
            return None;
        }
        let own: Vec<Load> = parts
            .iter()
            .filter_map(|p| self.loads.get(*p).copied())
            .collect();
        // Each part's rows in shares of the weight on it and of how far its contacts reach.
        let scales: Vec<(f64, f64)> = own
            .iter()
            .zip(parts)
            .enumerate()
            .map(|(i, (l, part))| {
                let reach = here
                    .iter()
                    .filter(|(_, p)| place(p.on) == Some(i) || place(p.by) == Some(i))
                    .map(|(_, p)| length(sub(p.at, l.centre)))
                    .fold(f64::MIN_POSITIVE.sqrt(), f64::max);
                (weights.get(*part).copied().unwrap_or(l.mass), reach)
            })
            .collect();
        let is_rough = |push: &Push| {
            let mut ends = [push.on, push.by].into_iter().flatten();
            ends.any(|p| rough.get(p) == Some(&true))
        };
        let mut columns: Vec<Column> = Vec::new();
        for (_, push) in here {
            for direction in directions(push.normal, is_rough(push)) {
                let mut column = Column::new();
                for (part, way) in [(push.on, 1.0), (push.by, -1.0)] {
                    let Some(i) = place(part) else { continue };
                    let (Some(load), Some((weight, reach))) = (own.get(i), scales.get(i)) else {
                        continue;
                    };
                    let force = scaled(direction, way / weight);
                    let turn = scaled(cross(sub(push.at, load.centre), force), 1.0 / reach);
                    let cells = (i * 6..).zip(force.into_iter().chain(turn));
                    column.extend(cells.filter(|(_, x)| *x != 0.0));
                }
                // A force's own unit is free: its largest effect is 1.
                let most = column.iter().fold(0.0_f64, |m, (_, x)| m.max(x.abs()));
                if most > 0.0 {
                    for (_, x) in &mut column {
                        *x /= most;
                    }
                    columns.push(column);
                }
            }
        }
        let mut down = vec![0.0; rows];
        for (i, (load, (weight, _))) in own.iter().zip(&scales).enumerate() {
            if let Some(share) = down.get_mut(i * 6 + 2) {
                *share = load.mass / weight;
            }
        }
        let motion = match balance(&columns, &down, effort)? {
            Balance::Held => return Some(Vec::new()),
            Balance::Loose(own) => {
                return Some(own.iter().filter_map(|i| parts.get(*i).copied()).collect());
            }
            Balance::Moves(motion) => motion,
        };
        // How far each part's centre goes down in the motion that nothing stops.
        let drops: Vec<f64> = (0..own.len())
            .map(|i| i * 6 + 2)
            .map(|z| motion.get(z).copied().unwrap_or(0.0) * down.get(z).copied().unwrap_or(0.0))
            .collect();
        let most = drops.iter().copied().fold(0.0, f64::max);
        if most <= 0.0 {
            return None;
        }
        let sinks = |(part, drop): (&usize, &f64)| (*drop > most * 1e-6).then_some(*part);
        Some(parts.iter().zip(&drops).filter_map(sinks).collect())
    }
}

/// The directions a contact can push in: along its normal, and with friction along its face too.
fn directions(normal: [f64; 3], friction: bool) -> Vec<[f64; 3]> {
    let mut out = vec![normal];
    if friction {
        let least = if normal[0].abs() < 0.6 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let along = sub(least, scaled(normal, dot(normal, least)));
        let along = scaled(along, 1.0 / length(along));
        let across = cross(normal, along);
        let whole = add(along, across);
        // Three directions on the face that add up to nothing reach every direction on it.
        out.extend([along, across, scaled(whole, -1.0)]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use Standing::{ByFrictionOnly, Falls, Stands};

    const UP: [f64; 3] = [0.0, 0.0, 1.0];

    /// As much effort as there is, that nothing ends.
    fn whole() -> Effort<'static> {
        Effort::new(&|| false)
    }

    /// Only whether each part stands.
    fn standing(loads: &[Load], pushes: &[Push]) -> Option<Vec<Standing>> {
        Some(
            super::standing(loads, pushes, &mut whole())?
                .iter()
                .map(|h| h.standing)
                .collect(),
        )
    }

    fn load(centre: [f64; 3], mass: f64) -> Load {
        Load { centre, mass }
    }

    /// The four corners of the rectangle `x` by `y` at height `z` push `on` up, off `by`.
    fn patch(x: [f64; 2], y: [f64; 2], z: f64, on: usize, by: Option<usize>) -> Vec<Push> {
        let corners = [[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]];
        corners
            .map(|[x, y]| Push {
                at: [x, y, z],
                normal: UP,
                on: Some(on),
                by,
            })
            .to_vec()
    }

    #[test]
    fn a_box_stands_while_its_centre_is_over_its_contacts() {
        // 60 x 24 x 10 with its centre at x = 0, on four points at y = -10 and 10.
        let centre = [load([0.0, 0.0, 5.0], 1.0)];
        let on = |x| standing(&centre, &patch(x, [-10.0, 10.0], 0.0, 0, None));
        assert_eq!(on([-25.0, 20.0]), Some(vec![Stands]));
        assert_eq!(on([-25.0, -5.0]), Some(vec![Falls]));
        // On the edge of the four it still stands, a little past it it doesn't.
        assert_eq!(on([-25.0, 0.0]), Some(vec![Stands]));
        assert_eq!(on([-25.0, -0.001]), Some(vec![Falls]));
        assert_eq!(standing(&centre, &[]), Some(vec![Falls]));
    }

    #[test]
    fn a_part_standing_on_another_loads_it() {
        // A plate 40 long on a post 10 wide, and a weight on the plate's end: the centre of the
        // two is at 15 * m / (1 + m), over the post (up to 5) while m is at most 0.5.
        let with = |weight: f64| {
            let loads = [load([0.0, 0.0, 12.0], 1.0), load([15.0, 0.0, 16.0], weight)];
            let mut pushes = patch([-5.0, 5.0], [-5.0, 5.0], 10.0, 0, None);
            pushes.extend(patch([12.0, 18.0], [-3.0, 3.0], 14.0, 1, Some(0)));
            super::standing(&loads, &pushes, &mut whole()).unwrap()
        };
        let (light, heavy) = (with(0.49), with(0.51));
        assert_eq!(
            light.iter().map(|h| h.standing).collect::<Vec<_>>(),
            [Stands, Stands]
        );
        // The plate tips, and what stands on it goes with it.
        assert_eq!(
            heavy.iter().map(|h| h.standing).collect::<Vec<_>>(),
            [Falls, Falls]
        );
        for (held, m) in [(&light, 0.49), (&heavy, 0.51)] {
            assert_eq!(
                (&held[0].carries[..], &held[1].carries[..]),
                (&[1][..], &[][..])
            );
            let margin = 5.0 - 15.0 * m / (1.0 + m);
            assert!((held[0].margin.unwrap() - margin).abs() < 1e-12);
            assert!((held[1].margin.unwrap() - 3.0).abs() < 1e-12);
        }
    }

    #[test]
    fn a_shim_under_a_million_times_its_weight_is_judged_by_its_load() {
        let machine = |x: f64| [load([0.0, 0.0, 0.5], 1e-3), load([x, 0.0, 100.0], 1000.0)];
        let mut pushes = patch([-20.0, 20.0], [-20.0, 20.0], 0.0, 0, None);
        pushes.extend(patch([-20.0, 20.0], [-20.0, 20.0], 1.0, 1, Some(0)));
        assert_eq!(
            standing(&machine(19.9), &pushes),
            Some(vec![Stands, Stands])
        );
        // It tips over the shim's edge, which the shim alone would bear.
        assert_eq!(standing(&machine(20.1), &pushes), Some(vec![Stands, Falls]));
    }

    #[test]
    fn a_bridge_needs_both_its_piers_and_they_stand_without_it() {
        // Two free piers on the ground and a bar across them.
        let loads = [
            load([-20.0, 0.0, 5.0], 1.0),
            load([20.0, 0.0, 5.0], 1.0),
            load([0.0, 0.0, 12.0], 3.0),
        ];
        let mut pushes = patch([-23.0, -17.0], [-3.0, 3.0], 0.0, 0, None);
        pushes.extend(patch([17.0, 23.0], [-3.0, 3.0], 0.0, 1, None));
        pushes.extend(patch([-23.0, -17.0], [-3.0, 3.0], 10.0, 2, Some(0)));
        let one = pushes.clone();
        pushes.extend(patch([17.0, 23.0], [-3.0, 3.0], 10.0, 2, Some(1)));
        assert_eq!(standing(&loads, &pushes), Some(vec![Stands; 3]));
        // The bar tips off the one pier, whose own footing is 3 wide on every side; its own
        // centre is 17 past the pier.
        let left = super::standing(&loads, &one, &mut whole()).unwrap();
        assert_eq!(
            left.iter().map(|h| h.standing).collect::<Vec<_>>(),
            [Stands, Stands, Falls]
        );
        let margins: Vec<f64> = left.iter().map(|h| h.margin.unwrap().round()).collect();
        assert_eq!(margins, [3.0, 3.0, -17.0]);
    }

    #[test]
    fn a_ledge_above_holds_a_part_down() {
        // A shelf in a slot: its centre is past the slot's lower lip, and the upper lip holds
        // its back end down.
        let shelf = [load([10.0, 0.0, 1.0], 1.0)];
        let mut pushes = patch([-10.0, 0.0], [-5.0, 5.0], 0.0, 0, None);
        assert_eq!(standing(&shelf, &pushes), Some(vec![Falls]));
        pushes.extend(
            patch([-10.0, 0.0], [-5.0, 5.0], 2.0, 0, None)
                .into_iter()
                .map(|p| Push {
                    normal: [0.0, 0.0, -1.0],
                    ..p
                }),
        );
        assert_eq!(standing(&shelf, &pushes), Some(vec![Stands]));
    }

    #[test]
    fn a_slope_needs_friction_and_two_slopes_do_not() {
        let s = 0.5_f64.sqrt();
        let block = [load([0.0, 0.0, 10.0], 1.0)];
        // Faces at 45 degrees left and right of the block, each with two rows of points as far
        // up as down from where its normal through the centre meets it.
        let side = |way: f64| {
            [-3.0, 3.0].into_iter().flat_map(move |up: f64| {
                [-5.0, 5.0].map(|y| Push {
                    at: [way * (5.0 + up), y, 5.0 + up],
                    normal: [-way * s, 0.0, s],
                    on: Some(0),
                    by: None,
                })
            })
        };
        let one: Vec<Push> = side(1.0).collect();
        // Over the slope it only slides; beside it it tips over whatever the friction.
        let over = [load([5.0, 0.0, 10.0], 1.0)];
        assert_eq!(standing(&over, &one), Some(vec![ByFrictionOnly]));
        assert_eq!(standing(&block, &one), Some(vec![Falls]));
        assert_eq!(
            super::standing(&over, &one, &mut whole()).unwrap()[0].margin,
            None
        );
        let both: Vec<Push> = side(1.0).chain(side(-1.0)).collect();
        assert_eq!(standing(&block, &both), Some(vec![Stands]));
    }

    #[test]
    fn contacts_from_the_side_leave_the_margin_over_the_feet() {
        let wall = |x: f64, way: f64| {
            [[-5.0, 5.0], [5.0, 5.0], [5.0, 15.0], [-5.0, 15.0]].map(|[y, z]| Push {
                at: [x, y, z],
                normal: [way, 0.0, 0.0],
                on: Some(0),
                by: None,
            })
        };
        let feet = |from: f64, to: f64| {
            [[from, -5.0], [to, -5.0], [to, 5.0], [from, 5.0]].map(|[x, y]| Push {
                at: [x, y, 0.0],
                normal: [0.0, 0.0, 1.0],
                on: Some(0),
                by: None,
            })
        };
        let part = [load([0.0, 0.0, 10.0], 1.0)];
        let held = |pushes: Vec<Push>| {
            let held = super::standing(&part, &pushes, &mut whole())
                .unwrap()
                .remove(0);
            (held.standing, held.margin)
        };
        // Beside a wall it stands on its feet as it does alone.
        let beside = feet(-4.0, 4.0).into_iter().chain(wall(-5.0, 1.0)).collect();
        assert_eq!(held(beside), (Stands, Some(4.0)));
        // 2 mm past its feet it tips, unless the wall behind it keeps it down by friction.
        let past: Vec<Push> = feet(-5.0, -2.0)
            .into_iter()
            .chain(wall(-5.0, 1.0))
            .collect();
        assert_eq!(held(past.clone()), (ByFrictionOnly, None));
        // Between two walls it can't, and its distance from its feet doesn't say why.
        let between = past.into_iter().chain(wall(5.0, -1.0)).collect();
        assert_eq!(held(between), (Stands, None));
    }

    #[test]
    fn a_wall_beside_a_part_holds_it_by_friction_only() {
        let part = [load([0.0, 0.0, 10.0], 1.0)];
        let wall = [[-5.0, 5.0], [5.0, 5.0], [5.0, 15.0], [-5.0, 15.0]];
        let pushes = wall.map(|[y, z]| Push {
            at: [-5.0, y, z],
            normal: [1.0, 0.0, 0.0],
            on: Some(0),
            by: None,
        });
        // One wall alone: friction needs something to press the part against it.
        assert_ne!(standing(&part, &pushes), Some(vec![Stands]));
        let facing = pushes.map(|p| Push {
            at: [5.0, p.at[1], p.at[2]],
            normal: [-1.0, 0.0, 0.0],
            ..p
        });
        let pinched: Vec<Push> = pushes.into_iter().chain(facing).collect();
        assert_eq!(standing(&part, &pinched), Some(vec![ByFrictionOnly]));
    }

    #[test]
    fn a_part_a_millionth_as_heavy_is_judged_by_its_own_weight() {
        let loads = [
            load([0.0, 0.0, 50.0], 1000.0),
            load([52.0, 0.0, 102.0], 1e-3),
        ];
        let mut pushes = patch([-50.0, 50.0], [-50.0, 50.0], 0.0, 0, None);
        // The small part hangs over the edge of the large one's top.
        pushes.extend(patch([45.0, 50.0], [-2.0, 2.0], 100.0, 1, Some(0)));
        assert_eq!(standing(&loads, &pushes), Some(vec![Stands, Falls]));
        let inboard = [loads[0], load([47.0, 0.0, 102.0], 1e-3)];
        assert_eq!(standing(&inboard, &pushes), Some(vec![Stands, Stands]));
    }

    /// A 1000 kg machine on two fixed blocks, and under it a clip that touches it from below and
    /// that nothing holds up: with 1 g and with 10 mg, a hundred-millionth of the machine.
    #[test]
    fn a_light_part_under_a_heavy_one_falls_when_nothing_holds_it() {
        for mass in [1e-3, 1e-5] {
            let loads = [load([0.0, 0.0, 5.0], mass), load([0.0, 0.0, 100.0], 1000.0)];
            let mut pushes = patch([-50.0, -40.0], [-20.0, 20.0], 10.0, 1, None);
            pushes.extend(patch([40.0, 50.0], [-20.0, 20.0], 10.0, 1, None));
            pushes.extend(patch([-5.0, 5.0], [-5.0, 5.0], 10.0, 1, Some(0)));
            assert_eq!(standing(&loads, &pushes), Some(vec![Falls, Stands]));
            // On a foot under its centre it stands, and on one beside it the machine's underside
            // keeps it from tipping. With the foot past where they touch only friction could.
            let on = |x: [f64; 2]| {
                let mut all = pushes.clone();
                all.extend(patch(x, [-1.0, 1.0], 0.0, 0, None));
                standing(&loads, &all)
            };
            assert_eq!(on([-1.0, 1.0]), Some(vec![Stands, Stands]));
            assert_eq!(on([2.0, 4.0]), Some(vec![Stands, Stands]));
            assert_eq!(on([6.0, 8.0]), Some(vec![ByFrictionOnly, Stands]));
        }
    }

    #[test]
    fn a_tall_stack_settles() {
        // Thirty blocks, each a tenth of a millimetre further out: the lean of the whole is what
        // tips the lowest joint it reaches, long before the top one hangs over its own seat.
        let stack = |lean: f64| {
            let at = |i: usize| i as f64 * lean;
            let loads: Vec<Load> = (0..30)
                .map(|i| load([at(i), 0.0, i as f64 * 10.0 + 5.0], 1.0))
                .collect();
            let mut pushes = Vec::new();
            for i in 0..30_usize {
                let by = i.checked_sub(1);
                let low = at(by.unwrap_or(0));
                pushes.extend(patch(
                    [at(i) - 5.0, low + 5.0],
                    [-5.0, 5.0],
                    i as f64 * 10.0,
                    i,
                    by,
                ));
            }
            standing(&loads, &pushes)
        };
        // The centre of all but the lowest is 15 leans out, held up to 5 by the lowest's edge.
        assert_eq!(stack(0.333), Some(vec![Stands; 30]));
        let tipped = stack(0.334);
        assert!(tipped.is_some_and(|all| all.contains(&Falls)));
    }

    /// A box: where it starts and ends along x, y and z (mm).
    type Block = [[f64; 2]; 3];

    /// A box of `x` by `z`, 6 deep.
    fn block(x: [f64; 2], z: [f64; 2]) -> Block {
        [x, [0.0, 6.0], z]
    }

    /// The blocks after the first, which doesn't move, with their contacts where a top is at the
    /// height of a bottom and, when they `lean`, where an end is at another's.
    fn pile(blocks: &[Block], lean: bool) -> (Vec<Load>, Vec<Push>) {
        let middle = |[a, b]: [f64; 2]| f64::midpoint(a, b);
        let loads = blocks.iter().skip(1).map(|b| {
            let mass = b.iter().map(|[from, to]| to - from).product();
            load(b.map(middle), mass)
        });
        let mut pushes = Vec::new();
        for (i, a) in blocks.iter().enumerate() {
            for (j, b) in blocks.iter().enumerate().filter(|(j, _)| i + j > 0) {
                for axis in [2, 0].into_iter().take(if lean { 2 } else { 1 }) {
                    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                    let over = |k: usize| [a[k][0].max(b[k][0]), a[k][1].min(b[k][1])];
                    let (s, t) = (over(u), over(v));
                    if i == j || a[axis][1] != b[axis][0] || s[0] >= s[1] || t[0] >= t[1] {
                        continue;
                    }
                    for (p, q) in [(s[0], t[0]), (s[1], t[0]), (s[1], t[1]), (s[0], t[1])] {
                        let (mut at, mut normal) = ([0.0; 3], [0.0; 3]);
                        (at[axis], at[u], at[v]) = (b[axis][0], p, q);
                        normal[axis] = 1.0;
                        let (on, by) = (j.checked_sub(1), i.checked_sub(1));
                        pushes.push(Push { at, normal, on, by });
                    }
                }
            }
        }
        (loads.collect(), pushes)
    }

    fn held(blocks: &[Block]) -> Vec<Held> {
        let (loads, pushes) = pile(blocks, false);
        super::standing(&loads, &pushes, &mut whole()).unwrap()
    }

    /// The stack bherbruck found (#44187). On the base, which ends at 12, the whole has its centre
    /// at 12.5: (16*8 + 8*12 + 16*12 + 16*16 + 8*16) / 64. P0 tips, and P2 and P3 have only P0
    /// under them.
    #[test]
    fn what_stands_on_a_part_that_tips_falls_with_it() {
        let blocks = [
            block([0.0, 12.0], [-4.0, 0.0]),
            block([0.0, 16.0], [0.0, 4.0]),
            block([8.0, 16.0], [4.0, 8.0]),
            block([4.0, 20.0], [8.0, 12.0]),
            block([8.0, 24.0], [12.0, 16.0]),
            block([12.0, 20.0], [16.0, 20.0]),
        ];
        let all = held(&blocks);
        assert_eq!(
            all.iter().map(|h| h.standing).collect::<Vec<_>>(),
            [Falls; 5]
        );
        assert!((all[0].margin.unwrap() + 0.5).abs() < 1e-12);
    }

    /// A box 12 wide on two others, of which the right one tips off the base with a post on its
    /// end. Turning about the base's end at 12 the post's 48 * 2 is more than the 10 * 1 of the
    /// box under it and the 12 * 6 of the box on both, with all its weight at 6.
    /// Friction under the box on both, 4 higher than at the base, could still keep it.
    #[test]
    fn the_margin_is_measured_without_what_falls_below() {
        let on = |base: f64| {
            held(&[
                block([0.0, base], [-4.0, 0.0]),
                block([0.0, 6.0], [0.0, 4.0]),
                block([6.0, 16.0], [0.0, 4.0]),
                block([0.0, 12.0], [4.0, 8.0]),
                block([12.0, 16.0], [4.0, 52.0]),
            ])
        };
        let all = on(12.0);
        assert_eq!(
            all.iter().map(|h| h.standing).collect::<Vec<_>>(),
            [Stands, ByFrictionOnly, Stands, ByFrictionOnly]
        );
        // On the one that is left its centre, at 6, is over the edge.
        assert!(all[2].margin.unwrap().abs() < 1e-12, "{all:?}");
        // With the base under both it has 6 to either end and 3 to the sides.
        let all = on(16.0);
        assert!(all.iter().all(|h| h.standing == Stands));
        assert!((all[2].margin.unwrap() - 3.0).abs() < 1e-12);
    }

    /// Nothing stands when all that is under it falls, and what stands does so without the rest:
    /// its centre, with what it still carries, is over its feet, and asked alone it stands again.
    #[test]
    fn in_any_stack_what_stands_does_so_without_what_falls() {
        let mut seed = 44187_u64;
        let mut next = move |most: u32| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            f64::from(u32::try_from(seed >> 33).unwrap() % most)
        };
        let (mut stood, mut fell) = (0, 0);
        for round in 0..2000 {
            let mut blocks = vec![block([0.0, 12.0 + 4.0 * next(4)], [-4.0, 0.0])];
            for _ in 0..3 + round % 8 {
                // Dropped onto the highest block below it; one with none below is left out.
                let from = 4.0 * next(8);
                let to = from + 8.0 + 4.0 * next(3);
                let below = blocks.iter().filter(|b| b[0][0] < to && from < b[0][1]);
                if let Some(z) = below.map(|b| b[2][1]).reduce(f64::max) {
                    blocks.push(block([from, to], [z, z + 4.0]));
                }
            }
            let all = held(&blocks);
            let stands = |i: usize| i == 0 || all[i - 1].standing == Stands;
            for (i, b) in blocks.iter().enumerate().skip(1) {
                if !stands(i) {
                    fell += 1;
                    continue;
                }
                stood += 1;
                let on = |a: &Block| a[2][1] == b[2][0] && a[0][0] < b[0][1] && b[0][0] < a[0][1];
                let mut under = blocks.iter().enumerate().filter(|(_, a)| on(a));
                assert!(
                    under.any(|(j, _)| stands(j)),
                    "{i} has nothing under it: {blocks:?}"
                );
                assert!(
                    all[i - 1].margin.unwrap() > -1e-6,
                    "{i} is past its feet: {blocks:?}"
                );
            }
            let left: Vec<Block> = (0..blocks.len())
                .filter(|i| stands(*i))
                .map(|i| blocks[i])
                .collect();
            assert!(
                held(&left).iter().all(|h| h.standing == Stands),
                "{blocks:?}"
            );
        }
        assert!(stood > 1000 && fell > 1000, "{stood} stand, {fell} fall");
    }

    /// A wall `long` bricks of 20 by 6 long and `high` courses high, each course half a brick
    /// along, its last brick `more` longer than the others.
    fn wall(long: u32, high: u32, more: f64) -> Vec<Block> {
        let mut blocks = vec![block([-20.0, 20.0 * f64::from(long) + 20.0], [-6.0, 0.0])];
        for row in 0..high {
            for brick in 0..long {
                let x = 20.0 * f64::from(brick) + 10.0 * f64::from(row % 2);
                let z = 6.0 * f64::from(row);
                blocks.push(block([x, x + 20.0], [z, z + 6.0]));
            }
        }
        if let Some(last) = blocks.last_mut() {
            last[0][1] += more;
        }
        blocks
    }

    /// A wall of 160 bricks, half over each other, is weighed up, also when its last brick is 2
    /// longer and has its centre 1 past the one below. End to end with its neighbour friction
    /// could hold that one.
    #[test]
    fn a_long_wall_is_weighed_up() {
        for (lean, last) in [(false, Falls), (true, ByFrictionOnly)] {
            let of = |more: f64| {
                let (loads, pushes) = pile(&wall(10, 16, more), lean);
                standing(&loads, &pushes).unwrap()
            };
            assert!(of(0.0).iter().all(|s| *s == Stands));
            let all = of(2.0);
            assert!(all[..159].iter().all(|s| *s == Stands));
            assert_eq!(all[159], last);
        }
    }

    /// Blocks each a step further out: again and again something falls, until what is left
    /// stands. Every one that stands has the centre of what it still carries over the one below.
    #[test]
    fn a_leaning_tower_falls_piece_by_piece() {
        let tower: Vec<Block> = (0..96)
            .map(|i| {
                let (x, z) = (f64::from(i), 6.0 * f64::from(i));
                block([x, x + 10.0], [z, z + 6.0])
            })
            .collect();
        let all = held(&tower);
        let stand = all.iter().take_while(|h| h.standing == Stands).count();
        assert!(all.iter().skip(stand).all(|h| h.standing == Falls));
        // `n` blocks above one have their centre (n + 1) / 2 further out than its own, which is 5
        // from its end: 9 of them are over its edge.
        assert!((1..=9).contains(&stand), "{stand}");
    }

    #[test]
    fn weighing_up_stops_when_told_and_when_it_takes_too_much() {
        use std::cell::Cell;
        let (loads, pushes) = pile(&wall(8, 12, 2.0), true);
        // Each time it is asked counts; from the one given on the answer is to stop.
        let asked = Cell::new(0);
        let after = |most: usize| {
            asked.set(0);
            let stop = || {
                asked.set(asked.get() + 1);
                asked.get() > most
            };
            super::standing(&loads, &pushes, &mut Effort::new(&stop))
        };
        assert!(after(usize::MAX).is_some());
        let whole = asked.get();
        // It asks at every step of the balance, and stops at once.
        assert!(whole > 1000, "{whole}");
        for most in [0, 1, whole / 2, whole - 1] {
            assert_eq!(after(most), None);
            assert_eq!(asked.get(), most + 1);
        }
        // One effort is for all the calls that share it.
        let mut shared = Effort {
            left: 300_000_000,
            stop: &|| false,
        };
        let calls = (0..20).take_while(|_| super::standing(&loads, &pushes, &mut shared).is_some());
        assert!((1..19).contains(&calls.count()));
        assert_eq!(super::standing(&loads, &pushes, &mut shared), None);
    }

    #[test]
    fn numbers_and_names_that_make_no_sense_are_refused() {
        let one = [load([0.0; 3], 1.0)];
        assert_eq!(standing(&[load([0.0; 3], 0.0)], &[]), None);
        assert_eq!(standing(&[load([f64::NAN, 0.0, 0.0], 1.0)], &[]), None);
        let push = Push {
            at: [0.0; 3],
            normal: UP,
            on: Some(1),
            by: None,
        };
        assert_eq!(standing(&one, &[push]), None);
        assert_eq!(
            standing(
                &one,
                &[Push {
                    on: Some(0),
                    normal: [0.0; 3],
                    ..push
                }]
            ),
            None
        );
        assert_eq!(standing(&[], &[]), Some(Vec::new()));
        // Too many contacts to weigh up is no answer, not a wrong one.
        let many = vec![
            Push {
                on: Some(0),
                ..push
            };
            4_000_000
        ];
        assert_eq!(standing(&one, &many), None);
    }
}
