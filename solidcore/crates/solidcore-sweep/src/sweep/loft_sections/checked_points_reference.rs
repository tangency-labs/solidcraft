//! The order checks of [`checked_points`](super::checked_points) as they were before the
//! meeting pairs and the cyclic orders were ranked: every pair of connectors on every section,
//! every triple of points on every section. Kept as the reference the parity tests compare to.

use super::*;
use std::cell::Cell;

/// What the reference counts: the coincidence tests of two connectors, and the turn tests of
/// three points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub(super) near: u64,
    pub(super) turns: u64,
}

thread_local! {
    static COUNTS: Cell<Counts> = const { Cell::new(Counts { near: 0, turns: 0 }) };
}

fn bump(f: impl FnOnce(&mut Counts)) {
    COUNTS.with(|c| {
        let mut v = c.get();
        f(&mut v);
        c.set(v);
    });
}

/// The counts since the last call.
pub(super) fn take_counts() -> Counts {
    COUNTS.with(Cell::take)
}

/// The connectors' and rails' points checked against each other: every point on its section,
/// no two connectors meeting on one section and not on all, and every three points round every
/// section in the order they come round the first. For each connector, the earlier connector it
/// is (meeting it on every section), if any.
pub(super) fn checked_points_reference(
    sections: &[LoftSection],
    backs: &[bool],
    connectors: &[Vec<SectionPoint>],
    guides: &[Vec<SectionPoint>],
) -> Result<Vec<Option<usize>>> {
    let count = sections.len();
    let mut labels: Vec<Label> = Vec::new();
    let mut places: Vec<Vec<(f64, f64)>> = Vec::new();
    let lists = connectors
        .iter()
        .enumerate()
        .map(|(c, p)| (Label::Connector(c), p))
        .chain(guides.iter().enumerate().map(|(r, p)| (Label::Rail(r), p)));
    for (label, points) in lists {
        let off = |section: usize| {
            SolidError::sweep(
                OP,
                match label {
                    Label::Connector(connector) => {
                        SweepFailure::LoftConnectorOffSection { connector, section }
                    }
                    Label::Rail(rail) => SweepFailure::LoftRailOffSection { rail, section },
                },
            )
        };
        if points.len() != count {
            return Err(off(points.len().min(count.saturating_sub(1))));
        }
        let mut row = Vec::new();
        for (si, (s, p)) in sections.iter().zip(points).enumerate() {
            let on = s.segs.get(p.piece).is_some() && (0.0..=1.0).contains(&p.fraction);
            let at = backs
                .get(si)
                .filter(|_| on)
                .and_then(|b| wound_position(s, p, *b))
                .ok_or_else(|| off(si))?;
            row.push(at);
        }
        labels.push(label);
        places.push(row);
    }
    let at = |x: usize, si: usize| places.get(x).and_then(|r| r.get(si)).copied();
    let near = |a: (f64, f64), b: (f64, f64)| {
        bump(|c| c.near += 1);
        let d = (a.0 - b.0).abs();
        d.min(a.1 - d) < MIN_EDGE
    };
    // Connectors come first in `labels`.
    let mut same: Vec<Option<usize>> = vec![None; connectors.len()];
    for c in 0..connectors.len() {
        for d in 0..c {
            if same.get(d).copied().flatten().is_some() {
                continue;
            }
            let meets: Vec<bool> = (0..count)
                .map(|si| at(c, si).zip(at(d, si)).is_some_and(|(p, q)| near(p, q)))
                .collect();
            if meets.iter().all(|m| *m) {
                if let Some(x) = same.get_mut(c) {
                    *x = Some(d);
                }
                break;
            }
            if let Some(section) = meets.iter().position(|m| *m) {
                return Err(SolidError::sweep(
                    OP,
                    SweepFailure::LoftConnectorsCoincide {
                        first: d,
                        second: c,
                        section,
                    },
                ));
            }
        }
    }
    let live: Vec<usize> = (0..labels.len())
        .filter(|&x| match labels.get(x) {
            Some(Label::Connector(c)) => same.get(*c).copied().flatten().is_none(),
            Some(Label::Rail(_)) => true,
            None => false,
        })
        .collect();
    // Which way round three points come on a section: `None` where two of them meet.
    let turn = |x: usize, y: usize, z: usize, si: usize| -> Option<bool> {
        bump(|c| c.turns += 1);
        let ((px, l), (py, _), (pz, _)) = (at(x, si)?, at(y, si)?, at(z, si)?);
        let (ry, rz) = ((py - px).rem_euclid(l), (pz - px).rem_euclid(l));
        (ry >= MIN_EDGE && rz >= MIN_EDGE && (ry - rz).abs() >= MIN_EDGE).then_some(ry < rz)
    };
    for (a, &x) in live.iter().enumerate() {
        for (b, &y) in live.iter().enumerate().skip(a + 1) {
            for &z in live.iter().skip(b + 1) {
                let mut first: Option<bool> = None;
                for si in 0..count {
                    let Some(t) = turn(x, y, z, si) else {
                        continue;
                    };
                    match first {
                        None => first = Some(t),
                        Some(f) if f != t => {
                            let label = |i: usize| labels.get(i).copied().ok_or_else(unpaired);
                            let (ly, lz) = (label(y)?, label(z)?);
                            let pair = if matches!((ly, lz), (Label::Rail(_), Label::Rail(_))) {
                                (label(x)?, ly)
                            } else {
                                (ly, lz)
                            };
                            return Err(crossing(pair.0, pair.1, si));
                        }
                        Some(_) => {}
                    }
                }
            }
        }
    }
    Ok(same)
}

#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod parity {
    use super::*;
    use crate::math::Vec2;
    use std::collections::BTreeSet;

    /// A small generator with a fixed seed.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
    }

    /// A regular polygon of `n` sides of about `side` long, on the plane z = `z`.
    fn polygon(n: usize, side: f64, z: f64) -> LoftSection {
        let r = side / (2.0 * det::sin(std::f64::consts::PI / n as f64));
        let at = |i: usize| {
            let a = std::f64::consts::TAU * (i % n) as f64 / n as f64;
            Vec2::new(r * det::cos(a), r * det::sin(a))
        };
        LoftSection {
            origin: Vec3::new(0.0, 0.0, z),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
            segs: (0..n)
                .map(|i| Seg2::Line {
                    a: at(i),
                    b: at(i + 1),
                })
                .collect(),
        }
    }

    type Case = (
        Vec<LoftSection>,
        Vec<bool>,
        Vec<Vec<SectionPoint>>,
        Vec<Vec<SectionPoint>>,
    );

    fn pt(piece: usize, fraction: f64) -> SectionPoint {
        SectionPoint { piece, fraction }
    }

    fn case(rng: &mut Rng) -> Case {
        let count = rng.below(5);
        let n = 3 + rng.below(8);
        let sections: Vec<LoftSection> = (0..count).map(|k| polygon(n, 10.0, k as f64)).collect();
        let backs: Vec<bool> = (0..count).map(|_| rng.below(6) == 0).collect();
        let labels = rng.below(8);
        // About one fraction of a side per tolerance: a side is 10 long, `MIN_EDGE` is 1e-5.
        let jitters = [0.0, 5e-7, 9.9e-7, 1e-6, 1.01e-6, 2e-6, 3e-6, 1e-9, 1e-12];
        let fractions = [
            0.0,
            1.0,
            0.5,
            0.25,
            0.75,
            0.999_999,
            1e-6,
            f64::NAN,
            -0.1,
            f64::INFINITY,
        ];
        let mode = rng.below(4);
        let mut lists: Vec<Vec<SectionPoint>> = Vec::new();
        let mut slots = Vec::new();
        for l in 0..labels {
            // A base place for the label, spread round the polygon, some of them shared.
            let piece = if rng.below(4) == 0 {
                rng.below(n)
            } else {
                l * n / labels.max(1)
            };
            let base = fractions[rng.below(7)].clamp(0.0, 1.0);
            slots.push((piece, base));
            let mut row = Vec::new();
            for _ in 0..count {
                let (pc, fr) = match mode {
                    // The same place on every section, give or take a jitter.
                    0 | 2 => {
                        let j = jitters[rng.below(jitters.len())];
                        let sign = if rng.below(2) == 0 { 1.0 } else { -1.0 };
                        (piece, (base + sign * j).clamp(0.0, 1.0))
                    }
                    // Anywhere.
                    _ => (rng.below(n), fractions[rng.below(fractions.len())]),
                };
                row.push(pt(pc, fr));
            }
            if rng.below(40) == 0 {
                row.pop();
            }
            lists.push(row);
        }
        if mode == 2 && count > 1 && labels > 1 && lists.iter().all(|r| r.len() == count) {
            // Two labels swap places on one section.
            let si = rng.below(count);
            let (a, b) = (rng.below(labels), rng.below(labels));
            let (pa, pb) = (lists[a][si], lists[b][si]);
            lists[a][si] = pb;
            lists[b][si] = pa;
        }
        let split = if labels == 0 {
            0
        } else {
            rng.below(labels + 1)
        };
        let guides = lists.split_off(split);
        (sections, backs, lists, guides)
    }

    fn compare(c: &Case) -> Result<Vec<Option<usize>>> {
        let (sections, backs, connectors, guides) = c;
        let new = checked_points(sections, backs, connectors, guides);
        let old = checked_points_reference(sections, backs, connectors, guides);
        assert_eq!(
            format!("{new:?}"),
            format!("{old:?}"),
            "sections {} backs {backs:?} connectors {connectors:?} guides {guides:?}",
            sections.len(),
        );
        new
    }

    #[test]
    fn random_inputs_give_the_same_result_as_before() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let (mut ok, mut same, mut err, mut shortcut) = (0, 0, 0, 0);
        for _ in 0..30_000 {
            let c = case(&mut rng);
            CHECKED_COUNTS.with(Cell::take);
            match compare(&c) {
                Ok(s) => {
                    ok += 1;
                    same += s.iter().filter(|x| x.is_some()).count();
                }
                Err(_) => err += 1,
            }
            // The same order found round two sections or more, the triples not tried.
            if c.0.len() >= 2 && CHECKED_COUNTS.with(Cell::take).same_order > 0 {
                shortcut += 1;
            }
        }
        // The cases reach both the valid and the refused, connectors that are one, and lofts
        // whose order is told without trying the triples.
        assert!(
            ok > 1_000 && err > 1_000 && same > 100 && shortcut > 0,
            "{ok} {err} {same} {shortcut}"
        );
    }

    /// A loop so long that its length plus a place on it is past the largest float: the gap
    /// round the end is still told, and points that nearly close the loop are not taken as
    /// well apart.
    #[test]
    fn a_loop_near_the_largest_float_is_not_taken_as_well_apart() {
        let total = f64::MAX;
        // Round the end, from the last point to the first: 1e298 + 1.8e296, under the gap
        // the check asks for (about 1.8e299, the margin for rounding at this length).
        let (first, last) = (1e298, f64::MAX * (1.0 - 1e-12));
        assert!((first + total - last).is_infinite());
        let places = [
            vec![(first, total); 2],
            vec![(total / 2.0, total); 2],
            vec![(last, total); 2],
        ];
        assert!(!same_cyclic_order(&places, &[0, 1, 2], 2));
        // The same three points with room round the end are still well apart.
        let places = [
            vec![(first, total); 2],
            vec![(total / 2.0, total); 2],
            vec![(total * 0.75, total); 2],
        ];
        assert!(same_cyclic_order(&places, &[0, 1, 2], 2));
    }

    /// The error variants that the random cases reach: each one was first in the same place.
    #[test]
    fn random_inputs_reach_every_refusal_of_the_checks() {
        let mut rng = Rng(7);
        let mut seen = BTreeSet::new();
        for _ in 0..30_000 {
            if let Err(e) = compare(&case(&mut rng)) {
                let text = format!("{e:?}");
                seen.insert(
                    text.split([' ', '{', '('])
                        .find(|w| w.starts_with("Loft"))
                        .map(str::to_string),
                );
            }
        }
        let names: Vec<String> = seen.into_iter().flatten().collect();
        for want in [
            "LoftConnectorsCoincide",
            "LoftConnectorsCross",
            "LoftConnectorCrossesRail",
            "LoftRailsCross",
            "LoftConnectorOffSection",
        ] {
            assert!(
                names.iter().any(|n| n == want),
                "{want} not reached: {names:?}"
            );
        }
    }

    /// Points on each of `count` sections of a 256-gon, the same place on all.
    fn spread(count: usize, connectors: usize, rails: usize) -> Case {
        let n = 256;
        let sections: Vec<LoftSection> = (0..count).map(|k| polygon(n, 10.0, k as f64)).collect();
        let total = connectors + rails;
        let place = |k: usize| pt(k * n / total.max(1), 0.37);
        let row = |k: usize| vec![place(k); count];
        (
            sections,
            vec![false; count],
            (0..connectors).map(row).collect(),
            (connectors..total).map(row).collect(),
        )
    }

    #[test]
    fn edge_cases_give_the_same_result_as_before() {
        // No section at all, with and without points.
        compare(&(
            Vec::new(),
            Vec::new(),
            vec![Vec::new(); 3],
            vec![Vec::new()],
        ))
        .unwrap();
        compare(&(Vec::new(), Vec::new(), Vec::new(), Vec::new())).unwrap();
        // One section, two sections.
        compare(&spread(1, 3, 3)).unwrap();
        compare(&spread(2, 3, 3)).unwrap();
        // Valid, at the sizes the bench uses.
        let valid = compare(&spread(5, 12, 12)).unwrap();
        assert!(valid.iter().all(Option::is_none));
        // The same connector twice: the second is the first.
        let (s, b, mut c, g) = spread(4, 4, 4);
        c[2] = c[1].clone();
        let r = compare(&(s, b, c, g)).unwrap();
        assert_eq!(r, vec![None, None, Some(1), None]);
        // Two connectors that meet on one section only.
        let (s, b, mut c, g) = spread(4, 4, 4);
        c[3][2] = c[2][2];
        assert!(compare(&(s, b, c, g)).is_err());
        // Connectors exactly at, just inside and just outside the tolerance (a side is 10 long).
        for gap in [0.5e-6, 0.99e-6, 1e-6, 1.000_001e-6, 1.5e-6, 1e-12, 0.0] {
            let (s, b, mut c, g) = spread(3, 4, 0);
            for p in &mut c[1] {
                p.fraction += gap;
            }
            c[1][1].fraction -= 2.0 * gap;
            let _ = compare(&(s, b, c, g));
        }
        // A rail at a connector, a rail at a rail.
        let (s, b, c, mut g) = spread(3, 3, 3);
        g[0] = c[1].clone();
        let _ = compare(&(s, b, c, g));
        let (s, b, c, mut g) = spread(3, 3, 3);
        g[1] = g[0].clone();
        let _ = compare(&(s, b, c, g));
        // A section wound back: every order is reversed on it.
        let (s, mut b, c, g) = spread(4, 3, 3);
        b[2] = true;
        assert!(compare(&(s, b, c, g)).is_err());
        // Points that are not finite, or off their section.
        for bad in [f64::NAN, f64::INFINITY, -1.0, 2.0] {
            let (s, b, mut c, g) = spread(3, 3, 3);
            c[1][1].fraction = bad;
            assert!(compare(&(s, b, c, g)).is_err());
        }
        let (s, b, mut c, g) = spread(3, 3, 3);
        c[1][1].piece = 1000;
        assert!(compare(&(s, b, c, g)).is_err());
        // Huge and tiny sections (the loop's length not a usable number).
        let (mut s, b, c, g) = spread(3, 3, 3);
        s[1] = polygon(64, 1e300, 1.0);
        let _ = compare(&(s, b, c, g));
        let (mut s, b, c, g) = spread(3, 3, 3);
        s[1] = polygon(64, 1e-300, 1.0);
        let _ = compare(&(s, b, c, g));
        // A loop shorter than the tolerance: every pair of points meets.
        let (mut s, b, c, g) = spread(3, 3, 3);
        s[1] = polygon(64, 1e-9, 1.0);
        let _ = compare(&(s, b, c, g));
    }

    /// What the two versions count on `case`, as (reference, new).
    fn counts(c: &Case) -> (Counts, CheckedCounts) {
        let (sections, backs, connectors, guides) = c;
        take_counts();
        CHECKED_COUNTS.with(Cell::take);
        let old = checked_points_reference(sections, backs, connectors, guides);
        let old_counts = take_counts();
        let new = checked_points(sections, backs, connectors, guides);
        let new_counts = CHECKED_COUNTS.with(Cell::take);
        assert_eq!(format!("{old:?}"), format!("{new:?}"));
        (old_counts, new_counts)
    }

    #[test]
    fn a_valid_loft_is_checked_in_far_fewer_steps() {
        let (old, new) = counts(&spread(8, 30, 30));
        // 30 connectors on 8 sections: 435 pairs each; 60 live points: 34 220 triples each.
        assert_eq!(old.near, 435 * 8);
        assert_eq!(old.turns, 34_220 * 8);
        assert_eq!(new.near, 0);
        assert_eq!(new.turns, 0);
        assert_eq!(new.ranked, 60 * 8);
        assert_eq!(new.same_order, 1);
        assert!(old.turns > 500 * new.ranked);
    }

    /// The counts before and after on a realistic loft: `cargo test -p solidcore-sweep --lib
    /// checked_points_bench -- --ignored --nocapture`.
    #[test]
    #[ignore = "prints counts"]
    fn checked_points_bench() {
        for (count, connectors, rails) in [(4, 4, 4), (8, 10, 10), (8, 30, 30), (16, 60, 60)] {
            let (old, new) = counts(&spread(count, connectors, rails));
            println!(
                "sections {count} connectors {connectors} rails {rails}: \
                 before pairs {} triples {} | after pairs {} triples {} ranked {}",
                old.near, old.turns, new.near, new.turns, new.ranked
            );
        }
        // A refused loft keeps the old scan once the first order check fails.
        let (s, mut b, c, g) = spread(8, 30, 30);
        b[5] = true;
        let (old, new) = counts(&(s, b, c, g));
        println!(
            "refused: before pairs {} triples {} | after pairs {} triples {} ranked {}",
            old.near, old.turns, new.near, new.turns, new.ranked
        );
    }
}
