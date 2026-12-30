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
const UNBALANCED: f64 = 1e-7;

/// The least share of a part's scale that rounding leaves alone: what stays unbalanced below it
/// says nothing about a part, however light it is beside what it could carry.
const ROUNDING: f64 = 1e-10;

/// How far off level (the sine of the angle) a contact still counts as level.
const LEVEL: f64 = 1e-7;

/// The largest table the linear program may take (numbers held).
const MOST_CELLS: usize = 16_000_000;

/// What holds each of `loads` where it is, resting on each other and on things that don't move
/// through `pushes`. A part that rests on one that falls falls with it unless the others hold it,
/// and one tipped by what it carries falls too. `None` for a number that is not finite, a mass
/// that is not above 0, a push that names a part not there or doesn't have a unit direction, or
/// more contacts than it can weigh up.
#[must_use]
pub fn standing(loads: &[Load], pushes: &[Push]) -> Option<Vec<Held>> {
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
    let stacks: Vec<Stack> = (0..loads.len()).map(|i| stack(i, loads, &pushes)).collect();
    let weights: Vec<f64> = stacks.iter().map(|s| s.mass).collect();
    let smooth = falling(loads, &weights, &pushes, false)?;
    let rough = if smooth.contains(&true) {
        falling(loads, &weights, &pushes, true)?
    } else {
        smooth.clone()
    };
    // A part that would stand alone but not under what it carries, all of which would stand were
    // the part held: the part tips, and what it carries goes with it.
    let mut tipped = vec![false; loads.len()];
    for (i, (s, tips)) in stacks.iter().zip(&mut tipped).enumerate() {
        if smooth.get(i) == Some(&false)
            && !s.leans
            && s.margin.is_some_and(|m| m < -UNBALANCED * s.reach)
        {
            let other = |part: Option<usize>| part.filter(|p| *p != i);
            let above: Vec<Push> = pushes
                .iter()
                .filter(|p| {
                    [p.on, p.by]
                        .into_iter()
                        .flatten()
                        .any(|q| s.carries.contains(&q))
                })
                .map(|p| Push {
                    on: other(p.on),
                    by: other(p.by),
                    ..*p
                })
                .collect();
            let fell = falling(loads, &weights, &above, false)?;
            *tips = s.carries.iter().all(|c| fell.get(*c) == Some(&false));
        }
    }
    let falls = |i: usize| smooth.get(i) != Some(&false) || tipped.get(i) == Some(&true);
    let state = |i: usize| {
        let slides = |i: usize| rough.get(i) == Some(&false);
        if !falls(i) {
            Standing::Stands
        } else if slides(i)
            && stacks
                .get(i)
                .is_some_and(|s| s.carries.iter().all(|c| slides(*c)))
        {
            Standing::ByFrictionOnly
        } else {
            Standing::Falls
        }
    };
    let held = stacks.iter().enumerate().map(|(i, s)| {
        let standing = state(i);
        // What stands is measured without what falls off it.
        let s = if standing == Standing::Stands && s.carries.iter().any(|c| falls(*c)) {
            let left: Vec<Push> = pushes
                .iter()
                .filter(|p| ![p.on, p.by].into_iter().flatten().any(falls))
                .copied()
                .collect();
            stack(i, loads, &left)
        } else {
            s.clone()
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
#[derive(Clone)]
struct Stack {
    carries: Vec<usize>,
    centre: [f64; 3],
    mass: f64,
    margin: Option<f64>,
    /// Something touches it from the side.
    leans: bool,
    /// How far its lowest contacts are from its centre.
    reach: f64,
}

fn stack(part: usize, loads: &[Load], pushes: &[Push]) -> Stack {
    let mut all = vec![part];
    let mut at = 0;
    let mut round = false;
    while let Some(below) = all.get(at).copied() {
        at += 1;
        for push in pushes
            .iter()
            .filter(|p| p.by == Some(below) && p.normal[2] > LEVEL)
        {
            let Some(on) = push.on else { continue };
            round |= on == part;
            if !all.contains(&on) {
                all.push(on);
            }
        }
    }
    let members = || all.iter().filter_map(|i| loads.get(*i));
    let mass: f64 = members().map(|l| l.mass).sum();
    let centre = members().fold([0.0; 3], |sum, l| add(sum, scaled(l.centre, l.mass / mass)));
    let within = |part: Option<usize>| part.is_some_and(|p| all.contains(&p));
    let outside: Vec<&Push> = pushes
        .iter()
        .filter(|p| within(p.on) != within(p.by))
        .collect();
    // Contacts from the side bear no weight: over its feet it stands without them.
    let from_the_side = |p: &Push| p.normal[2].abs() <= LEVEL;
    let leans = outside.iter().any(|p| from_the_side(p));
    let feet = || outside.iter().filter(|p| !from_the_side(p));
    let level = feet().all(|p| within(p.on) && length([p.normal[0], p.normal[1], 0.0]) <= LEVEL);
    let points: Vec<[f64; 2]> = feet().map(|p| [p.at[0], p.at[1]]).collect();
    let margin = (level && !round && !points.is_empty())
        .then(|| footing(&points, [centre[0], centre[1]]))
        .filter(|f| f.nearest.is_some())
        .map(|f| f.margin);
    let reach = outside
        .iter()
        .map(|p| length(sub(p.at, centre)))
        .fold(0.0, f64::max);
    let mut carries: Vec<usize> = all.into_iter().filter(|p| *p != part).collect();
    carries.sort_unstable();
    Stack {
        carries,
        centre,
        mass,
        margin,
        leans,
        reach,
    }
}

/// Which of the parts don't stay. What rests on each other is balanced as one; the parts of it
/// that sink are taken away, and the rest has to stand without them. `weights`: what each part's
/// contacts have to bear, the measure of what may stay unbalanced on it.
fn falling(loads: &[Load], weights: &[f64], pushes: &[Push], friction: bool) -> Option<Vec<bool>> {
    let mut fell = vec![false; loads.len()];
    let mut open = clusters(&(0..loads.len()).collect::<Vec<_>>(), pushes, &fell);
    while let Some(parts) = open.pop() {
        let sinking = sinking(&parts, loads, weights, pushes, &fell, friction)?;
        if sinking.is_empty() {
            continue;
        }
        for part in &sinking {
            if let Some(f) = fell.get_mut(*part) {
                *f = true;
            }
        }
        let left: Vec<usize> = parts.into_iter().filter(|p| !sinking.contains(p)).collect();
        open.extend(clusters(&left, pushes, &fell));
    }
    Some(fell)
}

/// `parts` split into those that push on each other.
fn clusters(parts: &[usize], pushes: &[Push], fell: &[bool]) -> Vec<Vec<usize>> {
    let mut left: Vec<usize> = parts.to_vec();
    let mut out = Vec::new();
    while let Some(first) = left.pop() {
        let mut cluster = vec![first];
        let mut at = 0;
        while let Some(part) = cluster.get(at).copied() {
            at += 1;
            for push in pushes {
                let other = match (push.on, push.by) {
                    (Some(a), Some(b)) if a == part => b,
                    (Some(a), Some(b)) if b == part => a,
                    _ => continue,
                };
                if fell.get(other) == Some(&false)
                    && let Some(i) = left.iter().position(|p| *p == other)
                {
                    cluster.push(left.swap_remove(i));
                }
            }
        }
        cluster.sort_unstable();
        out.push(cluster);
    }
    out
}

/// The parts of a cluster that sink; none when it is balanced.
fn sinking(
    parts: &[usize],
    loads: &[Load],
    weights: &[f64],
    pushes: &[Push],
    fell: &[bool],
    friction: bool,
) -> Option<Vec<usize>> {
    let place = |part: Option<usize>| part.and_then(|p| parts.binary_search(&p).ok());
    let gone = |part: Option<usize>| part.is_some_and(|p| fell.get(p) == Some(&true));
    let here: Vec<&Push> = pushes
        .iter()
        .filter(|p| (place(p.on).is_some() || place(p.by).is_some()) && !gone(p.on) && !gone(p.by))
        .collect();
    if here.is_empty() {
        return Some(parts.to_vec());
    }
    let rows = parts.len() * 6;
    let ways = if friction { 4 } else { 1 };
    if (here.len() * ways + rows + 1).checked_mul(rows + 1)? > MOST_CELLS {
        return None;
    }
    let own: Vec<Load> = parts
        .iter()
        .filter_map(|p| loads.get(*p).copied())
        .collect();
    // Each part's rows in shares of the weight on it and of how far its contacts reach.
    let scales: Vec<(f64, f64)> = own
        .iter()
        .zip(parts)
        .enumerate()
        .map(|(i, (l, part))| {
            let reach = here
                .iter()
                .filter(|p| place(p.on) == Some(i) || place(p.by) == Some(i))
                .map(|p| length(sub(p.at, l.centre)))
                .fold(f64::MIN_POSITIVE.sqrt(), f64::max);
            (weights.get(*part).copied().unwrap_or(l.mass), reach)
        })
        .collect();
    let mut columns: Vec<Vec<f64>> = Vec::new();
    for push in here {
        for direction in directions(push.normal, friction) {
            let mut column = vec![0.0; rows];
            for (part, way) in [(push.on, 1.0), (push.by, -1.0)] {
                let Some(i) = place(part) else { continue };
                let (Some(load), Some((weight, reach))) = (own.get(i), scales.get(i)) else {
                    continue;
                };
                let force = scaled(direction, way / weight);
                let turn = scaled(cross(sub(push.at, load.centre), force), 1.0 / reach);
                for (cell, x) in column.iter_mut().skip(i * 6).zip(force.iter().chain(&turn)) {
                    *cell += *x;
                }
            }
            // A force's own unit is free: its largest effect is 1.
            let most = column.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            if most > 0.0 {
                for x in &mut column {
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
    let motion = match balance(&columns, &down)? {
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

enum Balance {
    /// Pushes that balance the weights exist.
    Held,
    /// They do but for parts too light to show among the others, which nothing holds: those
    /// parts, by their place.
    Loose(Vec<usize>),
    /// None do: per row, the motion that shows it.
    Moves(Vec<f64>),
}

/// Whether shares of `columns`, none below 0, add up to `weights` (none below 0): the first phase
/// of the simplex method, on one helper column per row whose total it brings down. `None` when it
/// doesn't settle.
fn balance(columns: &[Vec<f64>], weights: &[f64]) -> Option<Balance> {
    let rows = weights.len();
    let width = columns.len() + rows + 1;
    // One row per equation: the columns, the helpers, the weight.
    let mut table: Vec<Vec<f64>> = (0..rows)
        .map(|r| {
            let mut row: Vec<f64> = columns
                .iter()
                .map(|c| c.get(r).copied().unwrap_or(0.0))
                .collect();
            row.extend((0..rows).map(|h| f64::from(u8::from(h == r))));
            row.push(weights.get(r).copied().unwrap_or(0.0));
            row
        })
        .collect();
    let mut basis: Vec<usize> = (columns.len()..columns.len() + rows).collect();
    // What a unit of each column takes off the helpers' total; the last entry is that total.
    let mut gain: Vec<f64> = (0..width)
        .map(|c| {
            let sum: f64 = table.iter().filter_map(|row| row.get(c)).sum();
            if (columns.len()..columns.len() + rows).contains(&c) {
                0.0
            } else {
                sum
            }
        })
        .collect();
    let unbalanced = |gain: &[f64]| gain.last().copied().unwrap_or(0.0);
    let settle = 20 * (width + rows);
    for step in 0..2 * settle {
        let settled = unbalanced(&gain) <= UNBALANCED;
        let left = if settled {
            loose(columns, weights, &table, &basis)
        } else {
            Vec::new()
        };
        if settled && left.is_empty() {
            return Some(Balance::Held);
        }
        // The columns that take some off, the one that takes most first; after many steps the
        // first of them, which can't go in circles.
        let mut takes: Vec<(usize, f64)> = gain
            .iter()
            .take(columns.len())
            .copied()
            .enumerate()
            .filter(|(_, g)| *g > 1e-10)
            .collect();
        if step < settle {
            takes.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        }
        // One that no row can take in is a rounding above nothing.
        let step = takes
            .iter()
            .find_map(|(c, _)| Some((*c, leaving(&table, &basis, *c)?)));
        let Some((enters, leaves)) = step else {
            if settled {
                return Some(Balance::Loose(left));
            }
            // The motion: how much each equation's helper is still worth.
            let motion = gain
                .iter()
                .skip(columns.len())
                .take(rows)
                .map(|g| g + 1.0)
                .collect();
            return Some(Balance::Moves(motion));
        };
        let pivot = table.get_mut(leaves)?;
        let by = *pivot.get(enters)?;
        for x in pivot.iter_mut() {
            *x /= by;
        }
        let pivot = pivot.clone();
        let clear = |row: &mut Vec<f64>| {
            let by = row.get(enters).copied().unwrap_or(0.0);
            if by != 0.0 {
                row.iter_mut().zip(&pivot).for_each(|(x, p)| *x -= by * p);
            }
        };
        table
            .iter_mut()
            .enumerate()
            .filter(|(r, _)| *r != leaves)
            .for_each(|(_, row)| clear(row));
        clear(&mut gain);
        *basis.get_mut(leaves)? = enters;
        // A share a rounding put below nothing is nothing.
        for row in &mut table {
            if let Some(share) = row.last_mut() {
                *share = share.max(0.0);
            }
        }
    }
    None
}

/// The parts with more left unbalanced than their share of what presses on them. A part's rows
/// are scaled by all it could carry, so of one that is light beside that and carries none of it,
/// the whole weight is next to nothing in the total.
fn loose(columns: &[Vec<f64>], weights: &[f64], table: &[Vec<f64>], basis: &[usize]) -> Vec<usize> {
    let share = |r: usize| table.get(r).and_then(|row| row.last()).copied();
    let is_loose = |part: &usize| {
        let own = part * 6..part * 6 + 6;
        // A helper stays in its own row until a push takes its place.
        let helps = |r: &usize| basis.get(*r) == Some(&(columns.len() + r));
        let left: f64 = own.clone().filter(helps).filter_map(share).sum();
        let pressing = |(r, column): (usize, &usize)| {
            let force = columns.get(*column)?.iter().skip(own.start).take(3);
            Some(share(r)? * force.fold(0.0_f64, |most, x| most.max(x.abs())))
        };
        let pressed: f64 = basis.iter().enumerate().filter_map(pressing).sum();
        let weight: f64 = own.clone().filter_map(|r| weights.get(r)).sum();
        left > (UNBALANCED * (weight + pressed)).max(ROUNDING)
    };
    (0..weights.len() / 6).filter(is_loose).collect()
}

/// The row whose column makes way for `enters`: the first to run out as it grows.
fn leaving(table: &[Vec<f64>], basis: &[usize], enters: usize) -> Option<usize> {
    let mut leaves: Option<(usize, f64, usize)> = None;
    for (r, (row, held)) in table.iter().zip(basis).enumerate() {
        let (Some(by), Some(share)) = (row.get(enters), row.last()) else {
            continue;
        };
        if *by <= 1e-9 {
            continue;
        }
        let ratio = share / by;
        let better = leaves.is_none_or(|(_, least, had)| {
            ratio < least - 1e-12 || (ratio <= least + 1e-12 && *held < had)
        });
        if better {
            leaves = Some((r, ratio, *held));
        }
    }
    leaves.map(|(r, _, _)| r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Standing::{ByFrictionOnly, Falls, Stands};

    const UP: [f64; 3] = [0.0, 0.0, 1.0];

    /// Only whether each part stands.
    fn standing(loads: &[Load], pushes: &[Push]) -> Option<Vec<Standing>> {
        Some(
            super::standing(loads, pushes)?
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
            super::standing(&loads, &pushes).unwrap()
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
        let left = super::standing(&loads, &one).unwrap();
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
        assert_eq!(super::standing(&over, &one).unwrap()[0].margin, None);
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
            let held = super::standing(&part, &pushes).unwrap().remove(0);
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
