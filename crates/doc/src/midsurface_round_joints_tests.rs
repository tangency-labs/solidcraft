//! [`round_joints`] asks the kernel whether faces meet tangentially once for all the edges a
//! joint is read on (#28137): the joints and the round ends are those of the old code, which
//! asked once for every joint read on every edge, bit for bit; the asks are counted.

use super::*;
use solidcraft_kernel::extrude;
use std::f64::consts::FRAC_PI_2;

thread_local! {
    /// How many times [`old_round_joints`] has asked the kernel on this thread.
    static OLD_ASKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The old [`round_joints`], as it was but for counting its asks: the reference.
fn old_round_joints(body: &Body, q: &Query, pairs: &[Pair]) -> (Vec<Joint>, Vec<RoundEnd>) {
    let mut joints: Vec<Joint> = Vec::new();
    let mut ends: Vec<RoundEnd> = Vec::new();
    let tol = (body.size() * 1e-6).max(1e-6);
    for e in 0..body.record().edges.len() {
        let on = q.edge_faces(e);
        let [fa, fb] = on.as_slice() else { continue };
        let middle = q.edge_interval(e).and_then(|[t0, t1]| q.edge_at(e, 0.5 * (t0 + t1))).map(|(m, _)| m);
        for (flat_face, round_face) in [(*fa, *fb), (*fb, *fa)] {
            for (fi, pf) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_none() && p.faces.contains(&flat_face)) {
                for (ri, pr) in pairs.iter().enumerate().filter(|(_, p)| p.faces.contains(&round_face)) {
                    let (Some(round), Wall::Round { axis_point, axis, inner, outer }) = (&pr.round, pr.wall) else { continue };
                    // The kernel decides whether the two faces meet tangentially along the edge.
                    let tangent = middle.is_some_and(|m| {
                        OLD_ASKS.set(OLD_ASKS.get() + 1);
                        smooth_picks(body, &[m]).is_ok_and(|s| s.first() == Some(&true))
                    });
                    let radius = 0.5 * (inner + outer);
                    let met = plane_meets_cylinder(&pf.mid, axis_point, axis, radius);
                    let kind = match (&met, tangent) {
                        (_, true) => JointKind::Tangent,
                        // A circle joint needs a wall that goes all the way round: `whole` says
                        // only that its two faces cover the same part of it.
                        (Ok(Some(PlaneCylinder::Ellipse { ellipse, square: true, .. })), false) if round.whole && round.full => {
                            JointKind::Circle { centre: ellipse.centre, radius }
                        }
                        (Ok(Some(PlaneCylinder::Ellipse { square: true, .. })), false) if round.whole => JointKind::Open(
                            "the round wall does not go all the way round its axis (the joint is an arc of a circle): not joined yet".to_string(),
                        ),
                        (Ok(Some(PlaneCylinder::Ellipse { square: true, .. })), false) => {
                            JointKind::Open("the round wall is not built (see its pair's notes)".to_string())
                        }
                        (Ok(Some(PlaneCylinder::Ellipse { .. })), false) => JointKind::Open(
                            "they meet at an angle, the flat wall across the round wall's axis at a slant (the joint is an ellipse): not joined yet".to_string(),
                        ),
                        (Ok(Some(PlaneCylinder::Lines(_))), false) => JointKind::Open(
                            "they meet at an angle, the flat wall along the round wall's axis (the joint is a straight line on the round sheet): not joined yet".to_string(),
                        ),
                        (Ok(None), false) => JointKind::Open("they meet at an angle, and their halfway surfaces do not meet".to_string()),
                        (Err(err), false) => JointKind::Open(format!("they meet at an angle, and where their halfway surfaces meet could not be read: {err}")),
                    };
                    // The sheet face's edge on the flat wall is an end of the round sheet: carried
                    // along the axis to the flat wall's halfway plane.
                    if let (JointKind::Circle { .. }, Some(m)) = (&kind, middle)
                        && round_face == round.sheet_face
                    {
                        let distance = along_axis_to_plane(&pf.mid, array(m), axis).ok().flatten();
                        let at = onto_cylinder(axis_point, axis, radius, array(m)).ok();
                        // One end per flat wall: two flat pairs sharing the face on this edge (a
                        // plate stepped underneath) each keep theirs, and the build carries the
                        // end only to the one its sheet is joined to.
                        if let (Some(distance), Some(at)) = (distance, at)
                            && distance.abs() > tol
                            && !ends.iter().any(|x| x.round == ri && x.flat == fi && near(x.at, at, tol * 100.0))
                        {
                            ends.push(RoundEnd { round: ri, flat: fi, at, distance: distance.abs() });
                        }
                    }
                    record(&mut joints, [fi, ri], kind);
                }
            }
        }
        // Two round walls meeting on this edge (a branch pipe on a tube): not joined yet, and
        // said so, each two walls once (the lower index first). Pairs sharing a face are one wall
        // split along it (a tube's outside cut in two by a ring), not two walls meeting.
        if fa == fb {
            continue;
        }
        for (ia, pa) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_some() && p.faces.contains(fa)) {
            for (ib, pb) in pairs.iter().enumerate().filter(|(_, p)| p.round.is_some() && p.faces.contains(fb)) {
                if ia == ib || pa.faces.iter().any(|f| pb.faces.contains(f)) {
                    continue;
                }
                // The kernel decides whether the two faces meet tangentially along the edge.
                let tangent = middle.is_some_and(|m| {
                    OLD_ASKS.set(OLD_ASKS.get() + 1);
                    smooth_picks(body, &[m]).is_ok_and(|s| s.first() == Some(&true))
                });
                let kind = if tangent {
                    JointKind::Tangent
                } else {
                    JointKind::Open("two round walls meet (the joint is a curve on both round sheets): not joined yet".to_string())
                };
                record(&mut joints, [ia.min(ib), ia.max(ib)], kind);
            }
        }
    }
    (joints, ends)
}

fn opts(max: f64) -> Options {
    Options { min_thickness: 0.0, max_thickness: max, min_aspect: 5.0, tolerance: 0.0 }
}

/// A box from `lo` to `hi`.
fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Body {
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let outer = Loop2::polygon(&[p(lo[0], lo[1]), p(hi[0], lo[1]), p(hi[0], hi[1]), p(lo[0], hi[1])]);
    extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], lo[2], hi[2]).unwrap().pop().unwrap()
}

fn union(a: &Body, b: &Body) -> Body {
    solidcraft_kernel::boolean(a, b, BoolOp::Union).unwrap().unwrap()
}

fn cut(a: &Body, b: &Body) -> Body {
    solidcraft_kernel::boolean(a, b, BoolOp::Cut).unwrap().unwrap()
}

/// A disc of radius `r` about `o` from `z0` to `z1`.
fn disc(o: Vec2, r: f64, z0: f64, z1: f64) -> Body {
    extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(o, r), holes: vec![] }], z0, z1).unwrap().pop().unwrap()
}

/// A tube of radii `inner` and `outer` about `o` from `z0` to `z1`.
fn tube(o: Vec2, inner: f64, outer: f64, z0: f64, z1: f64) -> Body {
    let ring = Region2 { outer: Loop2::circle(o, outer), holes: vec![Loop2::circle(o, inner)] };
    extrude(&Plane::XY, &[ring], z0, z1).unwrap().pop().unwrap()
}

/// A plate 4 thick (z 0..4) from `lo` to `hi` and a tube of radii 8 and 10 standing on it at each
/// of `centres` up to z = 40, its bore of radius 8 running on through the plate.
fn tubes_on_plate(lo: [f64; 2], hi: [f64; 2], centres: &[Vec2]) -> Body {
    let mut part = cuboid([lo[0], lo[1], 0.0], [hi[0], hi[1], 4.0]);
    for &o in centres {
        part = union(&part, &tube(o, 8.0, 10.0, 2.0, 40.0));
    }
    for &o in centres {
        part = cut(&part, &disc(o, 8.0, -1.0, 41.0));
    }
    part
}

/// `k` by `k` tubes 30 apart on a plate 30 `k` square.
fn grid(k: usize) -> Body {
    let half = 15.0 * k as f64;
    let centres: Vec<Vec2> = (0..k * k).map(|i| Vec2::new(30.0 * (i % k) as f64 + 15.0 - half, 30.0 * (i / k) as f64 + 15.0 - half)).collect();
    tubes_on_plate([-half, -half], [half, half], &centres)
}

/// A plate 120 x 60 x 4 (x -30..90, z 0..4) stepped underneath from x = 30 on (its bottom at z = 1),
/// and a tube of radii 8 and 10 standing on its top at `o` up to z = 40, its bore running on
/// through the plate: the plate's top is in two flat pairs.
fn tube_on_stepped_plate(o: Vec2) -> Body {
    let slab = cuboid([-30.0, -30.0, 0.0], [90.0, 30.0, 4.0]);
    let step = cuboid([30.0, -31.0, 0.0], [91.0, 31.0, 1.0]);
    cut(&union(&cut(&slab, &step), &tube(o, 8.0, 10.0, 2.0, 40.0)), &disc(o, 8.0, -1.0, 41.0))
}

/// A sheet 2 thick, 20 wide: a flat leg, a quarter bend of radii 3 and 5 and a flat leg, meeting
/// tangentially.
fn leg_bend_leg() -> Body {
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let section = Loop2 {
        segs: vec![
            Seg2::Line { a: p(-30.0, 0.0), b: p(0.0, 0.0) },
            Seg2::Arc { center: p(0.0, 5.0), radius: 5.0, start: -FRAC_PI_2, sweep: FRAC_PI_2 },
            Seg2::Line { a: p(5.0, 5.0), b: p(5.0, 30.0) },
            Seg2::Line { a: p(5.0, 30.0), b: p(3.0, 30.0) },
            Seg2::Line { a: p(3.0, 30.0), b: p(3.0, 5.0) },
            Seg2::Arc { center: p(0.0, 5.0), radius: 3.0, start: 0.0, sweep: -FRAC_PI_2 },
            Seg2::Line { a: p(0.0, 2.0), b: p(-30.0, 2.0) },
            Seg2::Line { a: p(-30.0, 2.0), b: p(-30.0, 0.0) },
        ],
    };
    extrude(&Plane::XY, &[Region2 { outer: section, holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap()
}

/// A tube of radii 8 and 10 along z (z 0..40) and a branch of radii 3 and 5 along x at z = 20:
/// two round walls meeting.
fn branch_on_tube() -> Body {
    let branch_axis = Vec3::new(1.0, 0.0, 0.0);
    let outer = solidcraft_kernel::cylinder(Vec3::new(8.5, 0.0, 20.0), branch_axis, 5.0, 21.5).unwrap();
    let inner = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, 20.0), branch_axis, 3.0, 31.0).unwrap();
    cut(&union(&tube(Vec2::new(0.0, 0.0), 8.0, 10.0, 0.0, 40.0), &outer), &inner)
}

/// A fixed-seed generator (xorshift64*): the same inputs on every run.
struct Rng(u64);

impl Rng {
    fn step(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A number in `0..n` (`n` > 0).
    fn below(&mut self, n: usize) -> usize {
        (self.step() % n as u64) as usize
    }

    /// A number in `[-1, 1)`.
    fn signed(&mut self) -> f64 {
        (self.step() >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

/// One to three tubes on a plate 90 x 60, each in a cell of its own, moved about in it.
fn random_tubes(rng: &mut Rng) -> Body {
    let cells = [Vec2::new(-30.0, -15.0), Vec2::new(0.0, -15.0), Vec2::new(30.0, -15.0), Vec2::new(-30.0, 15.0), Vec2::new(0.0, 15.0)];
    let count = 1 + rng.below(3);
    let first = rng.below(cells.len());
    let centres: Vec<Vec2> = (0..count)
        .map(|i| {
            let c = cells[(first + 2 * i) % cells.len()];
            Vec2::new(c.x + 2.0 * rng.signed(), c.y + 2.0 * rng.signed())
        })
        .collect();
    tubes_on_plate([-45.0, -30.0], [45.0, 30.0], &centres)
}

/// The pairs as read, and read otherwise: reversed, shuffled, some left out, each twice, none,
/// and hostile (a round pair read as flat, a flat one as round, a round pair with a flat wall,
/// faces swapped, a face past the body's).
fn readings(pairs: &[Pair], rng: &mut Rng) -> Vec<Vec<Pair>> {
    let mut out = vec![pairs.to_vec(), pairs.iter().rev().cloned().collect(), Vec::new()];
    let mut shuffled = pairs.to_vec();
    for i in (1..shuffled.len()).rev() {
        shuffled.swap(i, rng.below(i + 1));
    }
    out.push(shuffled);
    for _ in 0..3 {
        out.push(pairs.iter().filter(|_| rng.below(2) == 0).cloned().collect());
    }
    out.push(pairs.iter().chain(pairs).cloned().collect());
    let flat_wall = pairs.iter().find(|p| p.round.is_none()).map(|p| p.wall);
    let round_pair = pairs.iter().find(|p| p.round.is_some()).cloned();
    for _ in 0..3 {
        let mut odd = pairs.to_vec();
        for p in &mut odd {
            match rng.below(6) {
                0 => p.round = None,
                1 => p.faces.swap(0, 1),
                2 => p.faces = [usize::MAX, p.faces[0]],
                3 => {
                    if let Some(w) = flat_wall {
                        p.wall = w;
                    }
                }
                4 => {
                    if let Some(r) = &round_pair {
                        p.round = r.round.clone();
                        p.wall = r.wall;
                    }
                }
                _ => {}
            }
        }
        out.push(odd);
    }
    out
}

type JointKey = ([usize; 2], String, Vec<u64>);

/// The joints, their numbers as bits.
fn joint_keys(joints: &[Joint]) -> Vec<JointKey> {
    joints
        .iter()
        .map(|j| match &j.kind {
            JointKind::Circle { centre, radius } => {
                (j.pairs, "circle".to_string(), vec![centre[0].to_bits(), centre[1].to_bits(), centre[2].to_bits(), radius.to_bits()])
            }
            JointKind::Tangent => (j.pairs, "tangent".to_string(), Vec::new()),
            JointKind::Open(why) => (j.pairs, format!("open: {why}"), Vec::new()),
        })
        .collect()
}

/// The round ends, their numbers as bits.
fn end_keys(ends: &[RoundEnd]) -> Vec<(usize, usize, [u64; 3], u64)> {
    ends.iter().map(|x| (x.round, x.flat, x.at.map(f64::to_bits), x.distance.to_bits())).collect()
}

/// Runs the old code and the new on `pairs` of `body`, checks they agree bit for bit, and gives
/// how many times each asked the kernel.
fn agree(body: &Body, pairs: &[Pair]) -> (usize, usize) {
    let q = Query::new(body.record());
    OLD_ASKS.set(0);
    let (old_joints, old_ends) = old_round_joints(body, &q, pairs);
    let before = OLD_ASKS.get();
    SMOOTH_ASKS.set(0);
    let (joints, ends) = round_joints(body, &q, pairs);
    let after = SMOOTH_ASKS.get();
    assert_eq!(joint_keys(&joints), joint_keys(&old_joints));
    assert_eq!(format!("{joints:?}"), format!("{old_joints:?}"));
    assert_eq!(end_keys(&ends), end_keys(&old_ends));
    (before, after)
}

#[test]
fn joints_and_round_ends_match_the_old_code_on_every_reading_of_the_pairs() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut parts = vec![
        tubes_on_plate([-30.0, -30.0], [30.0, 30.0], &[Vec2::new(0.0, 0.0)]),
        tube_on_stepped_plate(Vec2::new(0.0, 0.0)),
        tube_on_stepped_plate(Vec2::new(60.0, 0.0)),
    ];
    parts.extend([leg_bend_leg(), branch_on_tube()]);
    for _ in 0..3 {
        parts.push(random_tubes(&mut rng));
    }
    let (mut circles, mut tangents, mut rounds_meeting) = (0, 0, 0);
    for part in &parts {
        let pairs = analyze(part, &opts(5.0)).unwrap().pairs;
        let q = Query::new(part.record());
        for j in round_joints(part, &q, &pairs).0 {
            match &j.kind {
                JointKind::Circle { .. } => circles += 1,
                JointKind::Tangent => tangents += 1,
                JointKind::Open(why) if why.contains("two round walls meet") => rounds_meeting += 1,
                JointKind::Open(_) => {}
            }
        }
        for reading in readings(&pairs, &mut rng) {
            let (before, after) = agree(part, &reading);
            // One ask where the old code asked at all, and none where it did not: the edges
            // asked together are exactly those it asked about.
            assert_eq!(after, usize::from(before > 0), "{before} asks before");
        }
    }
    // Every kind of joint the kernel's answer decides was read.
    assert!(circles > 0 && tangents > 0 && rounds_meeting > 0, "{circles} {tangents} {rounds_meeting}");
}

#[test]
fn nothing_is_asked_where_no_joint_is_read() {
    let part = tubes_on_plate([-30.0, -30.0], [30.0, 30.0], &[Vec2::new(0.0, 0.0)]);
    assert_eq!(agree(&part, &[]), (0, 0));
    let plate = cuboid([0.0, 0.0, 0.0], [40.0, 30.0, 3.0]);
    let pairs = analyze(&plate, &opts(5.0)).unwrap().pairs;
    assert_eq!(agree(&plate, &pairs), (0, 0));
}

#[test]
fn the_kernel_is_asked_once_for_all_the_edges_of_many_tubes() {
    // Four tubes on a plate: each tube's foot and its bore's mouth under the plate are edges
    // between the plate's flat pair and the tube's round pair. The old code asked for each of
    // them, the body's whole mesh and kernel form taken each time; now once for all.
    let part = grid(2);
    let pairs = analyze(&part, &opts(5.0)).unwrap().pairs;
    let (before, after) = agree(&part, &pairs);
    assert!(before >= 8, "{before}");
    assert_eq!(after, 1);
}

#[test]
#[ignore = "bench: cargo test -p solidcraft-doc --lib midsurface::round_joints_tests -- --ignored --nocapture"]
fn bench_round_joints_asks() {
    let scenarios: Vec<(&str, Body)> = vec![
        ("tube on plate", tubes_on_plate([-30.0, -30.0], [30.0, 30.0], &[Vec2::new(0.0, 0.0)])),
        ("tube on stepped plate", tube_on_stepped_plate(Vec2::new(0.0, 0.0))),
        ("branch on tube", branch_on_tube()),
        ("2 x 2 tubes", grid(2)),
        ("3 x 3 tubes", grid(3)),
        ("4 x 4 tubes", grid(4)),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    let mut times = Vec::new();
    for (name, part) in &scenarios {
        let pairs = analyze(part, &opts(5.0)).unwrap().pairs;
        let q = Query::new(part.record());
        let start = std::time::Instant::now();
        let _ = old_round_joints(part, &q, &pairs);
        let old_time = start.elapsed();
        let start = std::time::Instant::now();
        let _ = round_joints(part, &q, &pairs);
        let new_time = start.elapsed();
        let (before, after) = agree(part, &pairs);
        println!("| {name} (kernel asks) | {before} | {after} | {:.1}x |", before as f64 / after.max(1) as f64);
        times.push((name, old_time, new_time));
    }
    println!();
    println!("| Scenario | Before (ms) | After (ms) |");
    println!("|---|---|---|");
    for (name, old_time, new_time) in times {
        println!("| {name} | {:.1} | {:.1} |", old_time.as_secs_f64() * 1e3, new_time.as_secs_f64() * 1e3);
    }
}
