//! The smallest raises that bring a surface to its offset ([`raise`]).
//!
//! Each raise moves some points a fixed way, so the surface is linear in the raises. The places
//! found too low ([`super::Work::examine`]) become conditions: each is a fixed place of the
//! surface, kept to the end, whose distance must reach the aim. The smallest raises that meet
//! all conditions to first order ([`least_raises`]) are solved for in total, not added to the
//! last ones, so a raise goes down again where it was too much; then the conditions are looked
//! at where they are now and solved again, and once they hold the whole surface is looked at for
//! places not yet among them (an exchange method of semi-infinite programming; Hettich and
//! Kortanek 1993).
//!
//! Nothing here proves anything: the caller makes the raises and asks [`super::clearance`].

use solidcore_kernel::sort::{CollectBTree as _, SliceSort as _};
use std::collections::{BTreeMap, BTreeSet};

use crate::form_limit::{ControlCage, Weights};
use solidcore_kernel::eval::vec::VecExt;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::topology::Brep;
use solidcore_kernel::{Result, SolidError, Vec3};

use super::target::Target;
use super::{about, asked, common_origin, Depth, Find, Goal, Want, Work};

const OP: &str = "query::clearance::raise";

/// The most times the whole surface is looked at.
const MAX_ROUNDS: usize = 40;
/// Rounds without a gain of a twentieth of what is missing, after which it is given up. What is
/// missing goes up and down on the way: new places dip where the raises pull the old ones up.
const STALLED: usize = 8;
/// The most times the conditions are solved for between two looks.
const SOLVES: usize = 8;
/// The raises are settled once none changes by more than this, in mm.
const SETTLED: f64 = 0.1;
/// The most places of one face that become conditions in a round.
const PER_FACE: usize = 4;
/// The most conditions.
const MAX_CONDITIONS: usize = 4096;
/// The most sweeps of one solve.
const SWEEPS: usize = 2_000;

/// The raises found.
#[derive(Clone, Debug, PartialEq)]
pub struct Raises {
    /// Each raise in mm, none negative. All zero when there was nothing to raise.
    pub raises: Vec<f64>,
    /// Whether nothing too low was found with them.
    pub enough: bool,
    /// How often the whole surface was looked at.
    pub rounds: usize,
}

/// One place's need for [`least_raises`]: how much each raise lifts it, by raise index, and how
/// much it must rise.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// `(raise, lift per mm of that raise)`; a negative lift lowers the place.
    weights: Vec<(usize, f64)>,
    /// How far the place must rise, in mm; a negative need is how far it may fall.
    need: f64,
}

/// The smallest raises, in the least-squares sense, that lift every row at least its need:
/// `count` raises, none negative and none above `cap`. Solved by Hildreth's method (a cyclic
/// projection onto each row's need, and onto each raise's floor and cap, on the dual), which
/// ends when a sweep changes no raise by more than a nanometre or after a bounded number of
/// sweeps. A row no raise lifts cannot be met and is left out; where rows
/// conflict, or the cap is too low, the raises end between them. The caller measures what the
/// raises did. The only error is a cancel.
fn least_raises(k: &Kernel, rows: &[Row], count: usize, cap: f64) -> Result<Vec<f64>> {
    let norms: Vec<f64> = rows
        .iter()
        .map(|row| row.weights.iter().map(|(_, w)| w * w).sum())
        .collect();
    let mut duals = vec![0.0_f64; rows.len()];
    let mut bounds = vec![0.0_f64; count];
    let mut raises = vec![0.0_f64; count];
    for _ in 0..SWEEPS {
        k.check_cancelled(OP)?;
        let mut largest = 0.0_f64;
        for ((row, &norm), dual) in rows.iter().zip(&norms).zip(duals.iter_mut()) {
            if norm.is_nan() || norm <= 1e-12 {
                continue;
            }
            let lifted: f64 = row
                .weights
                .iter()
                .map(|&(j, w)| w * raises.get(j).copied().unwrap_or(0.0))
                .sum();
            let next = (*dual + (row.need - lifted) / norm).max(0.0);
            let change = next - *dual;
            if change == 0.0 {
                continue;
            }
            *dual = next;
            for &(j, w) in &row.weights {
                if let Some(r) = raises.get_mut(j) {
                    *r += change * w;
                    largest = largest.max((change * w).abs());
                }
            }
        }
        // Each raise's floor of zero and its cap are rows of their own; at most one holds it, so
        // one number is their share: what is added to it at the floor, or taken off at the cap.
        for (raise, bound) in raises.iter_mut().zip(bounds.iter_mut()) {
            let free = *raise - *bound;
            let held = free.max(0.0).min(cap);
            let change = held - *raise;
            *bound = held - free;
            *raise = held;
            largest = largest.max(change.abs());
        }
        if largest <= 1e-9 {
            break;
        }
    }
    Ok(raises.into_iter().map(|r| r.max(0.0).min(cap)).collect())
}

/// A place that must reach the aim.
struct Condition {
    find: Find,
    /// Where it is with no raise.
    at: Vec3,
    /// How it moves a millimetre of each raise that moves it.
    moves: Vec<(usize, Vec3)>,
}

impl Condition {
    fn with(&self, raises: &[f64]) -> Vec3 {
        self.moves
            .iter()
            .filter_map(|&(k, by)| Some(by * *raises.get(k)?))
            .fold(self.at, |x, by| x + by)
    }
}

/// The smallest raises that bring the surface over `faces` of `cage` to `want` from body `b`
/// (module docs), with at most half of the `looks` left, which it counts down. Each of `raises`
/// names the control points it moves and how far each goes a millimetre of it; none is made larger
/// than `cap`.
///
/// # Errors
/// `InvalidInput` for a raise of a point the cage does not have, one that is not finite, or a cap
/// that is not a distance; those of [`super::clearance`].
pub fn raise(
    k: &mut Kernel,
    b: &mut Brep,
    cage: &ControlCage,
    faces: &[usize],
    want: Want,
    (raises, cap): (&[Vec<(usize, Vec3)>], f64),
    looks: &mut usize,
) -> Result<Raises> {
    let count = raises.len();
    let mut out = Raises {
        raises: vec![0.0; count],
        enough: false,
        rounds: 0,
    };
    let known = |&(id, by): &(usize, Vec3)| id < cage.points.len() && by.is_finite();
    if !(cap >= 0.0 && cap.is_finite() && raises.iter().flatten().all(known)) {
        return Err(SolidError::invalid_input(
            OP,
            "a raise moves points of the cage by finite amounts, up to a finite cap",
        ));
    }
    // (before the answers below that find nothing to raise: they are for a request that is one)
    asked(cage, faces, want)?;
    // what moves each control point: the raise, and how far a millimetre of it
    let mut movers: BTreeMap<usize, Vec<(usize, Vec3)>> = BTreeMap::new();
    for (k, raise) in raises.iter().enumerate() {
        for &(id, by) in raise {
            movers.entry(id).or_default().push((k, by));
        }
    }
    let origin = common_origin(b, cage)?;
    let Some(target) = Target::new(k, b, origin)? else {
        return Ok(out);
    };
    let Ok(goal) = Goal::new(want, &target) else {
        return Ok(out);
    };
    let surface = about(cage, origin);
    let links = surface.links()?;
    let mut work = Work::new(k, b, target, goal, looks);
    let shadow = work.shadow(&surface, &links, faces)?;
    let mut weights = Weights::new(&surface, &links);
    let aim = goal.aim;
    let missing = 0.1 * goal.tolerance;
    let mut conditions: Vec<Condition> = Vec::new();
    let mut raises = vec![0.0; count];
    let mut best = f64::NEG_INFINITY;
    let mut stalled = 0;
    while out.rounds < MAX_ROUNDS && *work.looks > work.spared {
        out.rounds += 1;
        let mut trial = shadow.clone();
        for (&id, moved_by) in &movers {
            if let Some(p) = trial.points.get_mut(id) {
                for &(k, by) in moved_by {
                    *p += by * raises.get(k).copied().unwrap_or(0.0);
                }
            }
        }
        let mut low = Vec::new();
        let exam = work.examine(&trial, &links, faces, Depth::Coarse, Some(&mut low))?;
        if exam.blind {
            break;
        }
        let worst = low.iter().map(|f| f.value).fold(aim, f64::min);
        stalled = if worst > best + 0.05 * (aim - best) {
            0
        } else {
            stalled + 1
        };
        if worst > best {
            best = worst;
            out.raises.clone_from(&raises);
        }
        if low.is_empty() || worst >= goal.floor && exam.clear {
            out.raises = raises;
            out.enough = true;
            break;
        }
        if stalled >= STALLED {
            break;
        }
        if !take(&mut conditions, low, |find| {
            let row = weights.of_watched(&find.place, &|| work.k.check_cancelled(OP))?;
            let at = row
                .iter()
                .filter_map(|&(id, w)| Some(*shadow.points.get(id)? * w))
                .fold(Vec3::ZERO, |x, p| x + p);
            let mut moves: BTreeMap<usize, Vec3> = BTreeMap::new();
            for (id, w) in &row {
                for &(k, by) in movers.get(id).into_iter().flatten() {
                    *moves.entry(k).or_insert(Vec3::ZERO) += by * *w;
                }
            }
            let moves = moves.into_iter().filter(|(_, by)| by.length() > 1e-4);
            Ok(Condition {
                find,
                at,
                moves: moves.collect(),
            })
        })? {
            break;
        }
        // a distance grows no faster than its point moves: one no raises can lift is given up
        let hopeless = conditions.iter().any(|c| {
            let reach: f64 = c.moves.iter().map(|(_, by)| by.length()).sum();
            let from = (c.with(&raises) - c.at).length();
            c.find.value + from + cap * reach < goal.floor
        });
        if hopeless {
            break;
        }
        let mut change = f64::INFINITY;
        for solve in 0..SOLVES {
            if solve > 0 {
                for c in &mut conditions {
                    if !work.look()? {
                        return Ok(out);
                    }
                    let x = c.with(&raises);
                    let seen = work.target.seen(work.k, work.b, x, 0.02 * goal.tolerance)?;
                    if let Some(seen) = seen {
                        c.find.value = goal.side * seen.distance;
                        c.find.away = seen.away * goal.side;
                    }
                }
            }
            let low = conditions.iter().map(|c| c.find.value).fold(aim, f64::min);
            if low >= aim - missing && change < SETTLED {
                break;
            }
            let rows: Vec<Row> = conditions
                .iter()
                .map(|c| {
                    let weights: Vec<(usize, f64)> = c
                        .moves
                        .iter()
                        .map(|&(k, by)| (k, by.dot(c.find.away)))
                        .filter(|(_, w)| w.abs() > 1e-4)
                        .collect();
                    let now: f64 = weights
                        .iter()
                        .filter_map(|&(k, w)| Some(w * raises.get(k)?))
                        .sum();
                    Row {
                        weights,
                        need: aim + 2.0 * missing - c.find.value + now,
                    }
                })
                .collect();
            let next = least_raises(work.k, &rows, count, cap)?;
            change = next
                .iter()
                .zip(&raises)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            raises = next;
        }
    }
    Ok(out)
}

/// Adds the lowest of `low` to the conditions, few a face; whether any was new.
fn take(
    conditions: &mut Vec<Condition>,
    mut low: Vec<Find>,
    mut made: impl FnMut(Find) -> Result<Condition>,
) -> Result<bool> {
    low.sort_by_erased(|a, b| {
        a.value
            .total_cmp(&b.value)
            .then_with(|| a.place.cmp(&b.place))
    });
    let known: BTreeSet<_> = conditions
        .iter()
        .map(|c| c.find.place.clone())
        .collect_btree_set();
    let before = conditions.len();
    let mut taken: BTreeMap<usize, usize> = BTreeMap::new();
    for find in low {
        let here = taken.entry(find.place.face).or_default();
        if *here < PER_FACE && conditions.len() < MAX_CONDITIONS && !known.contains(&find.place) {
            *here += 1;
            conditions.push(made(find)?);
        }
    }
    Ok(conditions.len() > before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::form_cage::{build, Primitive};
    use crate::form_clearance::{clearance, Answer, MAX_LOOKS};
    use solidcore_kernel::primitive::api_primitives::{create_box, create_plane};

    const WANT: Want = Want {
        offset: 1.0,
        tolerance: 0.005,
    };

    fn cage(primitive: Primitive, size: f64, spans: usize) -> ControlCage {
        let made = build(primitive, [size; 3], [spans; 3], [0.0; 2], &[]).unwrap();
        ControlCage {
            points: made.points,
            faces: made.faces,
            ..ControlCage::default()
        }
    }

    /// A raise for every control point, along `way`.
    fn each(cage: &ControlCage, way: impl Fn(Vec3) -> Vec3) -> Vec<Vec<(usize, Vec3)>> {
        let points = cage.points.iter().enumerate();
        points.map(|(i, &p)| vec![(i, way(p))]).collect()
    }

    fn made(cage: &ControlCage, raises: &[Vec<(usize, Vec3)>], by: &[f64]) -> ControlCage {
        let mut out = cage.clone();
        for (moves, &r) in raises.iter().zip(by) {
            for &(i, way) in moves {
                out.points[i] += way * r;
            }
        }
        out
    }

    #[test]
    fn a_flat_panel_is_lifted_by_what_is_missing() {
        let looks = &mut { MAX_LOOKS };
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(-50.0, -50.0, -20.0), 100.0, 100.0, 20.0).unwrap();
        let mut low = cage(Primitive::Plane, 40.0, 4);
        for p in &mut low.points {
            p.z = 0.7;
        }
        let all: Vec<usize> = (0..low.faces.len()).collect();
        let raises = each(&low, |_| Vec3::Z);
        let found = raise(&mut k, &mut b, &low, &all, WANT, (&raises, 5.0), looks).unwrap();
        assert!(found.enough, "{found:?}");
        // 0.3 mm is missing everywhere: no point need rise by much more, and none is left out
        assert!(
            found.raises.iter().all(|r| (0.2..0.45).contains(r)),
            "{found:?}"
        );
        let lifted = made(&low, &raises, &found.raises);
        let proof = clearance(&mut k, &mut b, &lifted, &all, WANT, looks).unwrap();
        assert_eq!(proof.answer, Answer::Kept, "{proof:?}");
        // with a tenth of a millimetre to go it cannot be, and no raise goes past it
        let found = raise(&mut k, &mut b, &low, &all, WANT, (&raises, 0.1), looks).unwrap();
        assert!(
            !found.enough && found.raises.iter().all(|&r| r <= 0.1),
            "{found:?}"
        );
        // one corner alone hardly moves the far side: given up at the first look
        let one = (&raises[..1], 5.0);
        let found = raise(&mut k, &mut b, &low, &all, WANT, one, looks).unwrap();
        assert!(!found.enough && found.rounds == 1, "{found:?}");
        // a search takes no more than half of the looks left
        let mut few = 20;
        let found = raise(&mut k, &mut b, &low, &all, WANT, (&raises, 5.0), &mut few).unwrap();
        assert!((10..20).contains(&few), "{few}: {found:?}");
    }

    #[test]
    fn a_ball_round_a_box_is_raised_to_its_offset_and_not_past_it() {
        let looks = &mut { MAX_LOOKS };
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(-10.0, -10.0, -10.0), 20.0, 20.0, 20.0).unwrap();
        let ball = cage(Primitive::Quadball, 30.0, 4);
        let all: Vec<usize> = (0..ball.faces.len()).collect();
        let before = clearance(&mut k, &mut b, &ball, &all, WANT, looks).unwrap();
        assert_eq!(before.answer, Answer::Broken, "the box's corners stick out");
        let raises = each(&ball, |p| p.normalized().unwrap());
        let found = raise(&mut k, &mut b, &ball, &all, WANT, (&raises, 12.0), looks).unwrap();
        assert!(found.enough, "{found:?}");
        let raised = made(&ball, &raises, &found.raises);
        let proof = clearance(&mut k, &mut b, &raised, &all, WANT, looks).unwrap();
        assert_eq!(proof.answer, Answer::Kept, "{proof:?}");
        assert!(proof.least.unwrap().0 < 1.02, "{proof:?}");
    }

    /// Each row's lifts and need, the cap, and the raises by hand.
    #[test]
    fn least_raises_are_the_smallest_that_meet_every_need() {
        type Case = (&'static [(&'static [(usize, f64)], f64)], f64, [f64; 2]);
        let cases: [Case; 9] = [
            // two equal raises share
            (&[(&[(0, 1.0), (1, 1.0)], 2.0)], 100.0, [1.0, 1.0]),
            // the nearest point of the line r0 + r1 = 3
            (
                &[(&[(0, 1.0)], 1.0), (&[(0, 1.0), (1, 1.0)], 3.0)],
                100.0,
                [1.5, 1.5],
            ),
            // r0 >= 2 already meets r0 + r1 >= 1
            (
                &[(&[(0, 1.0)], 2.0), (&[(0, 1.0), (1, 1.0)], 1.0)],
                100.0,
                [2.0, 0.0],
            ),
            // half a lift needs twice the raise; a met need and a row nothing lifts raise nothing
            (
                &[(&[(0, 0.5)], 1.0), (&[(1, 1.0)], -1.0), (&[], 5.0)],
                100.0,
                [2.0, 0.0],
            ),
            // r1 lowers the first place by half of itself, and has to be 1
            (
                &[(&[(0, 1.0), (1, -0.5)], 1.0), (&[(1, 1.0)], 1.0)],
                100.0,
                [1.5, 1.0],
            ),
            // alone (0.5, -0.5), and no raise is negative
            (&[(&[(0, 1.0), (1, -1.0)], 1.0)], 100.0, [1.0, 0.0]),
            // alone (2.4, 1.2); what the cap takes from r0 is r1's
            (&[(&[(0, 1.0), (1, 0.5)], 3.0)], 2.0, [2.0, 2.0]),
            // a cap too low for it holds
            (&[(&[(0, 1.0), (1, 0.5)], 3.0)], 1.0, [1.0, 1.0]),
            (&[], 1.0, [0.0, 0.0]),
        ];
        for (rows, cap, by_hand) in cases {
            let made = |&(weights, need): &(&[(usize, f64)], f64)| Row {
                weights: weights.to_vec(),
                need,
            };
            let made: Vec<Row> = rows.iter().map(made).collect();
            let found = least_raises(&Kernel::default(), &made, 2, cap).unwrap();
            for (x, y) in found.iter().zip(by_hand) {
                assert!((x - y).abs() < 1e-6, "{rows:?}: {found:?}");
            }
        }
    }

    #[test]
    fn raises_of_what_is_not_there_are_refused() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let panel = cage(Primitive::Plane, 40.0, 2);
        for (id, by, cap) in [
            (99, Vec3::Z, 1.0),
            (0, Vec3::Z * f64::NAN, 1.0),
            (0, Vec3::Z, f64::NAN),
        ] {
            let raises = [vec![(id, by)]];
            let looks = &mut { MAX_LOOKS };
            assert!(raise(&mut k, &mut b, &panel, &[0], WANT, (&raises, cap), looks).is_err());
        }
        // A face the cage does not have is refused too, also where there is nothing to raise for
        // another reason: at no offset a sheet has no side, and the answer was "no raises".
        let mut sheet = create_plane(&mut k, Vec3::new(-50.0, -50.0, 0.0), 100.0, 100.0).unwrap();
        let none = Want {
            offset: 0.0,
            ..WANT
        };
        let raises = [vec![(0, Vec3::Z)]];
        let looks = &mut { MAX_LOOKS };
        let found = raise(
            &mut k,
            &mut sheet,
            &panel,
            &[0],
            none,
            (&raises, 1.0),
            looks,
        )
        .unwrap();
        assert!(!found.enough && found.raises == [0.0], "{found:?}");
        assert!(raise(
            &mut k,
            &mut sheet,
            &panel,
            &[99],
            none,
            (&raises, 1.0),
            looks
        )
        .is_err());
    }
}
