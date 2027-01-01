//! Fillets and chamfers of bodies scx holds, against volumes worked out by hand and against
//! solidcore's own.

use std::collections::BTreeSet;

use solidcraft_kernel::api::history::FaceOrigin;
use solidcraft_kernel::{
    ChamferCorner, ChamferSide, FilletOverflow, FilletTurn, chamfer, chamfer_corner_scope, chamfer_sides, chamfers_as_before_scope, fillet,
    fillet_each, fillet_overflow_scope, fillet_removing,
};

use super::*;

struct Blend {
    what: &'static str,
    part: Build,
    blend: fn(&Body) -> solidcraft_kernel::Result<Body>,
    volume: f64,
    faces: usize,
}

/// A box 10 by 20 by 30 from the origin.
fn block() -> solidcraft_kernel::Result<Body> {
    box_solid(Vec3::ZERO, v(10.0, 20.0, 30.0))
}

fn less(a: solidcraft_kernel::Result<Body>, b: solidcraft_kernel::Result<Body>) -> solidcraft_kernel::Result<Body> {
    Ok(boolean(&a?, &b?, BoolOp::Cut)?.expect("something is left"))
}

/// The box with a step 4 deep and 10 high along its edge at x = 10.
fn stepped() -> solidcraft_kernel::Result<Body> {
    less(block(), box_solid(v(6.0, -1.0, 20.0), v(11.0, 21.0, 31.0)))
}

/// The box with a hole of radius 2 through it.
fn bored() -> solidcraft_kernel::Result<Body> {
    less(block(), cylinder(v(5.0, 10.0, -1.0), Vec3::Z, 2.0, 32.0))
}

fn rod() -> solidcraft_kernel::Result<Body> {
    cylinder(Vec3::ZERO, Vec3::Z, 4.0, 5.0)
}

/// Edges of the box: along y at its top, along x at its top, upright, all at the corner (10, 20, 30).
const ALONG_Y: Vec3 = Vec3::new(10.0, 10.0, 30.0);
const ALONG_X: Vec3 = Vec3::new(5.0, 20.0, 30.0);
const UPRIGHT: Vec3 = Vec3::new(10.0, 20.0, 15.0);
/// The four edges of its top.
const TOP: [Vec3; 4] = [ALONG_Y, ALONG_X, Vec3::new(0.0, 10.0, 30.0), Vec3::new(5.0, 0.0, 30.0)];

/// What a round of radius `r` leaves of the square beside it: its area, and the integral of its depth
/// squared over its height.
fn beside(r: f64) -> (f64, f64) {
    (r * r * (1.0 - PI / 4.0), r * r * r * (5.0 / 3.0 - PI / 2.0))
}

fn blends() -> Vec<Blend> {
    let (area, squared) = beside(2.0);
    let (area_1, squared_1) = beside(1.0);
    vec![
        Blend { what: "one edge rounded", part: block, blend: |b| fillet(b, &[ALONG_Y], 2.0), volume: 6000.0 - 20.0 * area, faces: 7 },
        // Three rounds up to 2 from the corner, and an eighth of a ball in it.
        Blend {
            what: "the three edges at a corner rounded",
            part: block,
            blend: |b| fillet(b, &[ALONG_Y, ALONG_X, UPRIGHT], 2.0),
            volume: 6000.0 - 54.0 * area - 8.0 * (1.0 - PI / 6.0),
            faces: 10,
        },
        Blend {
            what: "a rim rounded, its corners mitred",
            part: block,
            blend: |b| fillet_removing(b, &TOP, 2.0, FilletTurn::Mitre).map(|(body, _)| body),
            volume: 6000.0 - 60.0 * area + 4.0 * squared,
            faces: 10,
        },
        Blend {
            what: "two edges rounded at radii of their own",
            part: block,
            blend: |b| fillet_each(b, &[ALONG_Y, v(0.0, 10.0, 30.0)], &[2.0, 3.0], FilletTurn::Mitre),
            volume: 6000.0 - 20.0 * (area + beside(3.0).0),
            faces: 8,
        },
        Blend {
            what: "a step's inner edge filled",
            part: stepped,
            blend: |b| fillet(b, &[v(6.0, 10.0, 20.0)], 2.0),
            volume: 5200.0 + 20.0 * area,
            faces: 9,
        },
        Blend {
            what: "a rod's rim rounded",
            part: rod,
            blend: |b| fillet(b, &[v(4.0, 0.0, 5.0)], 1.0),
            volume: 80.0 * PI - PI * (8.0 * area_1 - squared_1),
            faces: 4,
        },
        Blend {
            what: "a hole's rim rounded",
            part: bored,
            blend: |b| fillet(b, &[v(7.0, 10.0, 30.0)], 1.0),
            volume: 6000.0 - 120.0 * PI - PI * (4.0 * area_1 + squared_1),
            faces: 8,
        },
        Blend { what: "one edge chamfered", part: block, blend: |b| chamfer(b, &[ALONG_Y], 2.0), volume: 5960.0, faces: 7 },
        // Three prisms, less what they share at the corner.
        Blend {
            what: "the three edges at a corner chamfered",
            part: block,
            blend: |b| chamfer(b, &[ALONG_Y, ALONG_X, UPRIGHT], 2.0),
            volume: 6000.0 - 114.0,
            faces: 9,
        },
        // The corner cut off flat besides: a pyramid of a twelfth of 2 cubed.
        Blend {
            what: "the same, the corner cut off flat",
            part: block,
            blend: |b| {
                let _corner = chamfer_corner_scope(ChamferCorner::Facet);
                chamfer(b, &[ALONG_Y, ALONG_X, UPRIGHT], 2.0)
            },
            volume: 6000.0 - 114.0 - 8.0 / 12.0,
            faces: 10,
        },
        Blend {
            what: "a rod's rim chamfered",
            part: rod,
            blend: |b| chamfer(b, &[v(4.0, 0.0, 5.0)], 1.0),
            volume: 80.0 * PI - PI * (16.0 - 37.0 / 3.0),
            faces: 4,
        },
        Blend {
            what: "a chamfer of two distances",
            part: block,
            blend: |b| chamfer_sides(b, &[ALONG_Y], 2.0, ChamferSide::Distance(3.0), false),
            volume: 5940.0,
            faces: 7,
        },
        Blend {
            what: "the same, the other way about",
            part: block,
            blend: |b| chamfer_sides(b, &[ALONG_Y], 2.0, ChamferSide::Distance(3.0), true),
            volume: 5940.0,
            faces: 7,
        },
        // Both faces at this edge are upright: which of them takes the 2 is the kernels' to agree on.
        Blend {
            what: "an upright edge chamfered by two distances",
            part: block,
            blend: |b| chamfer_sides(b, &[UPRIGHT], 2.0, ChamferSide::Distance(3.0), false),
            volume: 5910.0,
            faces: 7,
        },
        Blend {
            what: "the same, the other way about",
            part: block,
            blend: |b| chamfer_sides(b, &[UPRIGHT], 2.0, ChamferSide::Distance(3.0), true),
            volume: 5910.0,
            faces: 7,
        },
        Blend {
            what: "a chamfer of a distance and an angle",
            part: block,
            blend: |b| chamfer_sides(b, &[ALONG_Y], 2.0, ChamferSide::Angle(PI / 6.0), false),
            volume: 6000.0 - 40.0 / 3.0_f64.sqrt(),
            faces: 7,
        },
        // No knife edge: an older chamfer is built like a new one.
        Blend {
            what: "an older chamfer at a square edge",
            part: block,
            blend: |b| {
                let _older = chamfers_as_before_scope(true);
                chamfer(b, &[ALONG_Y], 2.0)
            },
            volume: 5960.0,
            faces: 7,
        },
    ]
}

/// Each face of `made` by the middle of its area, to a thousandth, with what was done to it and the
/// faces and edges of `part` it came from, by where they are: the two kernels number those of the part
/// each in its own order.
pub(super) fn came_from(part: &Body, made: &Body) -> Vec<([i64; 3], String)> {
    let thousandths = |p: [f64; 3]| p.map(|c| (c * 1e3).round() as i64);
    let middle = |b: &Body, face: usize| {
        let (_, at) = b.face_centroid(face).unwrap().unwrap();
        thousandths([at.x, at.y, at.z])
    };
    let record = part.record();
    let origin = |from: &FaceOrigin| match *from {
        FaceOrigin::Face { operand: 0, face } => format!("the face at {:?}", middle(part, face)),
        FaceOrigin::Edge { operand: 0, edge } => {
            let mut ends = record.edges[edge].vertices.map(|v| thousandths(record.vertices[v as usize].point));
            ends.sort_unstable();
            format!("the edge between {ends:?}")
        }
        ref other => format!("{other:?}"),
    };
    let history = made.history().unwrap();
    let mut all: Vec<_> = history
        .faces
        .iter()
        .enumerate()
        .map(|(face, prov)| {
            let mut from: Vec<String> = prov.origins.iter().map(origin).collect();
            from.sort();
            (middle(made, face), format!("{:?} from {}", prov.change, from.join(" and ")))
        })
        .collect();
    all.sort();
    all
}

/// Every blend has the volume worked out by hand, on scx and on solidcore, passes solidcore's check, and
/// traces its faces to the same faces and edges of the part as solidcore's own does.
#[test]
fn scx_and_solidcore_make_the_same_of_each_blend() {
    let mut wrong = Vec::new();
    for Blend { what, part, blend, volume, faces } in blends() {
        let run = || {
            let part = part()?;
            let made = blend(&part)?;
            Ok::<_, KernelError>((part, made))
        };
        let ((their_part, theirs), (own_part, own)) = match (by_scx(run), WorkKernel::solidcore().run(run)) {
            (Ok(t), Ok(o)) => (t, o),
            (t, o) => {
                wrong.push(format!("{what}: scx {:?}, solidcore {:?}", t.map(|_| "built"), o.map(|_| "built")));
                continue;
            }
        };
        assert_eq!(theirs.held_body().map(|h| h.backend().0), Some(NAME), "{what}");
        for (whose, b) in [("scx", &theirs), ("solidcore", &own)] {
            let mass = measure_mass(b).unwrap();
            if (mass.volume - volume).abs() > LINEAR * mass.area || b.face_count() != faces || !b.validity().is_empty() {
                wrong.push(format!("{what}: {whose} {} for {volume}, {} faces for {faces}, {:?}", mass.volume, b.face_count(), b.validity()));
            }
        }
        let (theirs, own) = (came_from(&their_part, &theirs), came_from(&own_part, &own));
        if theirs != own {
            wrong.push(format!("{what}: from\n  {theirs:?}\n  for solidcore's\n  {own:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A round with no room is refused as too large by both, which has a Fillet look for a smaller one.
#[test]
fn a_round_with_no_room_is_too_large_on_both() {
    let run = || fillet(&block()?, &[ALONG_Y], 500.0);
    for (whose, made) in [("scx", by_scx(run)), ("solidcore", WorkKernel::solidcore().run(run))] {
        assert!(matches!(&made, Err(KernelError::TooLarge(_))), "{whose}: {:?}", made.map(|b| b.face_count()));
    }
}

/// A chamfer wider than the floor it runs on goes on under the wall behind on both kernels, and the wall
/// stands over the cut: 7 by 7 by 20 halved is gone. On scx both faces it makes come from the edge picked.
#[test]
fn a_chamfer_wider_than_a_steps_floor_cuts_under_the_wall() {
    let run = || {
        let part = stepped()?;
        let _past = fillet_overflow_scope(FilletOverflow::RollPast);
        let made = chamfer(&part, &[v(10.0, 10.0, 20.0)], 7.0)?;
        Ok::<_, KernelError>((part, made))
    };
    let (part, made) = by_scx(run).unwrap();
    let (_, own) = WorkKernel::solidcore().run(run).unwrap();
    for (whose, b) in [("scx", &made), ("solidcore", &own)] {
        let volume = measure_mass(b).unwrap().volume;
        assert!((volume - 4710.0).abs() < 1e-6, "{whose}: {volume}");
        assert_eq!((b.face_count(), b.validity()), (9, Vec::new()), "{whose}");
    }
    let from = came_from(&part, &made);
    let along = from.iter().filter(|(_, from)| from == "Generated from the edge between [[10000, 0, 20000], [10000, 20000, 20000]]");
    assert_eq!(along.count(), 2, "{from:?}");
}

/// Asked to keep edges, a wide chamfer ends at the foot of a wall that stands along the whole floor: 4 by 7
/// by 20 halved is gone. Beside a block that leaves part of the floor open it runs its full width, asked either
/// way, and the material under the block stays: 7 by 7 by 20 halved, less 3 by 3 by 6 halved. Solidcore refuses
/// that where the block stands at an end of the floor (<https://github.com/tangency-labs/solidcraft/issues/46258>).
#[test]
fn a_wide_chamfer_keeps_to_the_foot_of_a_whole_wall_only() {
    let on_floor = |a: Vec3, b: Vec3| move || boolean(&box_solid(Vec3::ZERO, v(20.0, 20.0, 10.0))?, &box_solid(a, b)?, BoolOp::Union);
    let cut = |part: &Body, at: Vec3, how: FilletOverflow| {
        let _how = fillet_overflow_scope(how);
        chamfer(part, &[at], 7.0)
    };
    let volume = |b: &Body| measure_mass(b).unwrap().volume;
    let step = by_scx(stepped).unwrap();
    let kept = by_scx(|| cut(&step, v(10.0, 10.0, 20.0), FilletOverflow::KeepEdges)).unwrap();
    assert!((volume(&kept) - 4920.0).abs() < 1e-6, "{}", volume(&kept));
    // That holds for one edge picked alone. With others it cuts under for all, whether they reach a wall or not.
    let other_step = || less(stepped(), box_solid(v(-1.0, -1.0, 20.0), v(2.0, 21.0, 31.0)));
    for (part, other) in [(stepped as Build, v(0.0, 10.0, 0.0)), (other_step as Build, v(0.0, 10.0, 20.0))] {
        let run = || {
            let part = part()?;
            let _how = fillet_overflow_scope(FilletOverflow::KeepEdges);
            Ok::<_, KernelError>(volume(&part) - volume(&chamfer(&part, &[v(10.0, 10.0, 20.0), other], 4.5)?))
        };
        for (whose, off) in [("scx", by_scx(run)), ("solidcore", WorkKernel::solidcore().run(run))] {
            let off = off.unwrap();
            assert!((off - 2.0 * 4.5 * 4.5 / 2.0 * 20.0).abs() < 1e-6, "{whose} {other:?}: {off}");
        }
    }
    let edge = v(0.0, 10.0, 10.0);
    for (a, b, block) in [(v(4.0, 7.0, 10.0), v(20.0, 13.0, 20.0), 960.0), (v(4.0, 0.0, 10.0), v(10.0, 6.0, 20.0), 360.0)] {
        for how in [FilletOverflow::KeepEdges, FilletOverflow::RollPast] {
            let run = || cut(&on_floor(a, b)()?.expect("one body"), edge, how);
            assert!(WorkKernel::solidcore().run(run).is_err(), "{how:?}");
            let made = volume(&by_scx(run).unwrap());
            assert!((made - (4000.0 + block - 490.0 + 27.0)).abs() < 1e-6, "{how:?}: {made}");
        }
    }
}

/// `blend` made by scx of a part that solidcore made. [`by_scx`] would leave such a part with solidcore.
fn by_scx_of_solidcores(blend: impl FnOnce() -> solidcraft_kernel::Result<Body>) -> Body {
    let made = asked::with_fallback(Fallback::Refuse, || asked::with(Arc::new(ScxKernel), blend)).unwrap();
    assert!(made.held_body().is_some(), "scx didn't make it");
    made
}

/// A chamfer of 7 on a plate 20 by 20 by 10 (490 taken off it) that reaches what stands on the plate, 4 behind
/// the edge and more. It cuts on only under a step's straight wall, which stops it where edges are kept, and
/// keeps the material under anything else, for two distances too. solidcore does the same, or refuses. A cone,
/// and a step whose foot the chamfer just reaches behind a boss, scx refuses.
#[test]
fn a_wide_chamfer_does_at_each_wall_what_solidcore_does() {
    use solidcraft_kernel::api::record::{Loop2, Plane, Region2, Vec2};
    type Part = fn() -> solidcraft_kernel::Result<Body>;
    fn on_plate(what: solidcraft_kernel::Result<Body>) -> solidcraft_kernel::Result<Body> {
        Ok(boolean(&box_solid(Vec3::ZERO, v(20.0, 20.0, 10.0))?, &what?, BoolOp::Union)?.expect("one body"))
    }
    fn within(what: solidcraft_kernel::Result<Body>) -> solidcraft_kernel::Result<Body> {
        Ok(boolean(&what?, &box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 30.0))?, BoolOp::Intersect)?.expect("a part of it"))
    }
    fn upright(outer: Loop2, lean: f64) -> solidcraft_kernel::Result<Body> {
        let at = Plane { origin: v(0.0, 0.0, 10.0), ..Plane::XY };
        solidcraft_kernel::extrude_tapered(&at, &Region2 { outer, holes: vec![] }, 6.0, 1.0, lean, solidcraft_kernel::DraftCorner::default())
    }
    const BLOCK: Part = || on_plate(box_solid(v(4.0, 7.0, 10.0), v(10.0, 13.0, 20.0)));
    const ROUND: Part = || on_plate(cylinder(v(10.0, 10.0, 9.0), Vec3::Z, 6.0, 11.0));
    const CONE: Part = || on_plate(upright(Loop2::circle(Vec2::new(10.0, 10.0), 6.0), -0.3));
    const SMALL_CONE: Part = || on_plate(upright(Loop2::circle(Vec2::new(3.8, 10.0), 1.7), 0.26));
    const LIP: Part = || on_plate(box_solid(v(4.0, 0.0, 10.0), v(6.0, 20.0, 11.0)));
    const STEP: Part = || on_plate(box_solid(v(4.0, 0.0, 10.0), v(20.0, 20.0, 20.0)));
    // A wall 4 behind the edge at its middle, on a circle of radius 30, along the whole plate; and a half round boss.
    const CURVED: Part = || on_plate(within(cylinder(v(34.0, 10.0, 9.0), Vec3::Z, 30.0, 11.0)));
    const AT_THE_RIM: Part = || on_plate(within(cylinder(v(10.0, 0.0, 9.0), Vec3::Z, 6.0, 11.0)));
    // A boss that stands out over the plate's side, where its underside already shows.
    const OVER_THE_SIDE: Part = || on_plate(cylinder(v(8.0, 18.0, 10.0), Vec3::Z, 4.0, 10.0));
    // The block's front wall and a pocket's back wall, which looks the other way, are in one plane.
    const IN_LINE: Part = || less(on_plate(box_solid(v(5.0, 3.0, 10.0), v(10.0, 7.0, 20.0))), box_solid(v(5.0, 12.0, 4.0), v(9.0, 16.0, 12.0)));
    const PIERCED: Part = || less(BLOCK(), cylinder(v(6.0, 3.0, -1.0), Vec3::Z, 2.0, 12.0));
    const BOTH: Part = || {
        let block = on_plate(box_solid(v(4.0, 3.0, 10.0), v(10.0, 7.0, 20.0)))?;
        Ok(boolean(&block, &cylinder(v(8.0, 14.0, 9.0), Vec3::Z, 3.0, 11.0)?, BoolOp::Union)?.expect("one body"))
    };
    fn boss_before_step(at: f64) -> solidcraft_kernel::Result<Body> {
        let step = on_plate(box_solid(v(at, 0.0, 10.0), v(20.0, 20.0, 20.0)))?;
        Ok(boolean(&step, &cylinder(v(3.5, 10.0, 9.0), Vec3::Z, 1.5, 11.0)?, BoolOp::Union)?.expect("one body"))
    }
    const BEFORE_STEP: Part = || boss_before_step(6.0);
    const AT_STEP: Part = || boss_before_step(7.0);
    const CORNER: Part = || {
        let six = [(4.0, 10.0), (7.0, 5.0), (13.0, 5.0), (16.0, 10.0), (13.0, 15.0), (7.0, 15.0)].map(|(x, y)| Vec2::new(x, y));
        on_plate(upright(Loop2::polygon(&six), 0.0))
    };
    let (keep, past) = (FilletOverflow::KeepEdges, FilletOverflow::RollPast);
    let run = |part: &Body, how: FilletOverflow, other: Option<f64>| {
        let _how = fillet_overflow_scope(how);
        let edge = [v(0.0, 10.0, 10.0)];
        match other {
            None => chamfer(part, &edge, 7.0),
            Some(other) => chamfer_sides(part, &edge, 7.0, ChamferSide::Distance(other), false),
        }
    };
    let volume = |b: &Body| measure_mass(b).unwrap().volume;
    // What it takes off: 490 for equal distances and 35 times the second for two, less what is kept under what
    // stands there. With a lip or a step 4 behind and edges kept only 4 by 7.
    let under = |width: &dyn Fn(f64) -> f64| -> f64 {
        (0..100_000)
            .map(|i| {
                let x = 4.0 + 3.0 * (f64::from(i) + 0.5) / 100_000.0;
                (7.0 - x) * width(x) * 3.0 / 100_000.0
            })
            .sum()
    };
    let boss = under(&|x| 2.0 * (36.0 - (x - 10.0).powi(2)).sqrt());
    let small = under(&|x| 2.0 * (9.0 - (x - 8.0).powi(2)).max(0.0).sqrt());
    let corner = under(&|x| (x - 4.0) * 10.0 / 3.0);
    let over = under(&|x| {
        let half = (16.0 - (x - 8.0).powi(2)).sqrt();
        half + half.min(2.0)
    });
    let curved = under(&|x| 2.0 * (900.0 - (34.0 - x).powi(2)).sqrt().min(10.0));
    let (block, narrow) = (27.0, 18.0);
    // The boss of radius 1.5 is wholly over the cut: its area times the height of the cut at its axis.
    let pin = std::f64::consts::PI * 2.25;
    // And whether solidcore builds it too. It refuses two distances there
    // (<https://github.com/tangency-labs/solidcraft/issues/46258>).
    let off = [
        ("block", BLOCK, keep, None, 490.0 - block, true),
        ("block", BLOCK, past, None, 490.0 - block, true),
        ("block, two distances", BLOCK, keep, Some(8.0), 560.0 - block * 8.0 / 7.0, false),
        ("round", ROUND, keep, None, 490.0 - boss, true),
        ("round", ROUND, past, None, 490.0 - boss, true),
        ("block and round", BOTH, keep, None, 490.0 - narrow - small, true),
        ("corner", CORNER, past, None, 490.0 - corner, true),
        ("half round at the rim", AT_THE_RIM, keep, None, 490.0 - boss / 2.0, false),
        ("boss over the side", OVER_THE_SIDE, keep, None, 490.0 - over, false),
        // Of the pocket, 2 by 2 halved by 4 of the cut was open already.
        ("block in line with a pocket", IN_LINE, keep, None, 490.0 - 8.0 - 8.0, true),
        ("curved wall", CURVED, keep, None, 490.0 - curved, false),
        ("curved wall", CURVED, past, None, 490.0 - curved, false),
        ("lip", LIP, keep, None, 280.0, true),
        ("step", STEP, keep, None, 280.0, true),
        ("step", STEP, past, None, 490.0, true),
        ("boss before a step", BEFORE_STEP, keep, None, 420.0 - pin * (7.0 - 3.5 * 7.0 / 6.0), false),
        ("boss before a step", BEFORE_STEP, past, None, 490.0 - pin * 3.5, false),
        ("step, two distances", STEP, keep, Some(8.0), 560.0, true),
    ];
    // The parts are solidcore's, as scx makes no cone by a draft yet.
    for (what, part, how, other, off, both) in off {
        let part = WorkKernel::solidcore().run(part).unwrap();
        let own = WorkKernel::solidcore().run(|| run(&part, how, other));
        assert_eq!(own.is_ok(), both, "{what} {how:?}");
        for (whose, made) in [("scx", Some(by_scx_of_solidcores(|| run(&part, how, other)))), ("solidcore", own.ok())] {
            let Some(made) = made else { continue };
            let taken = volume(&part) - volume(&made);
            assert!((taken - off).abs() < 1e-4, "{whose} {what} {how:?}: {taken} for {off}");
            assert!(made.validity().is_empty(), "{whose} {what} {how:?}: {:?}", made.validity());
        }
    }
    // A hole that the chamfer runs over too changes nothing of that.
    let part = WorkKernel::solidcore().run(PIERCED).unwrap();
    let (made, own) = (by_scx_of_solidcores(|| run(&part, past, None)), WorkKernel::solidcore().run(|| run(&part, past, None)).unwrap());
    assert!((volume(&made) - volume(&own)).abs() < 1e-4, "{} {}", volume(&made), volume(&own));
    // A cone's wall would run on down. Behind a boss, a step whose foot the chamfer just reaches is refused too;
    // solidcore builds that.
    // Under a small cone scx grows a column that it doesn't name.
    let (under, column) = ("reaches under something that stands on the face", "gets a new wall down to the blend");
    for (what, part, why) in [("cone", CONE, under), ("small cone", SMALL_CONE, column), ("step at the chamfer's end", AT_STEP, under)] {
        let part = WorkKernel::solidcore().run(part).unwrap();
        for how in [keep, past] {
            let made = asked::with_fallback(Fallback::Refuse, || asked::with(Arc::new(ScxKernel), || run(&part, how, None)));
            let e = made.expect_err(what).to_string();
            assert!(e.contains(why), "{what} {how:?}: {e}");
        }
    }
}

/// A rib, a lying rod and a boss that a side wall holds too, with their whole foot inside the blend: scx would
/// leave them hanging from the wall, so they are refused. Under a deeper rib that the chamfer ends below it
/// keeps the material.
#[test]
fn a_blend_that_would_leave_something_hanging_from_a_wall_is_refused() {
    let walled = |what: solidcraft_kernel::Result<Body>| {
        let plate = boolean(&box_solid(Vec3::ZERO, v(20.0, 20.0, 10.0))?, &box_solid(v(0.0, -5.0, 0.0), v(20.0, 0.0, 20.0))?, BoolOp::Union)?;
        Ok::<_, solidcraft_kernel::KernelError>(boolean(&plate.expect("one body"), &what?, BoolOp::Union)?.expect("one body"))
    };
    let rib = |to: f64| box_solid(v(3.0, 0.0, 10.0), v(to, 6.0, 20.0));
    let parts = WorkKernel::solidcore().run(|| {
        [rib(6.0), cylinder(v(4.0, -2.0, 12.0), Vec3::Y, 2.5, 8.0), cylinder(v(3.5, 1.0, 9.0), Vec3::Z, 2.0, 11.0)].map(|what| walled(what).unwrap())
    });
    let edge = [v(0.0, 10.0, 10.0)];
    for how in [FilletOverflow::KeepEdges, FilletOverflow::RollPast] {
        let ask = |blend: &dyn Fn() -> solidcraft_kernel::Result<Body>| {
            let _how = fillet_overflow_scope(how);
            asked::with_fallback(Fallback::Refuse, || asked::with(Arc::new(ScxKernel), blend))
        };
        for (i, part) in parts.iter().enumerate() {
            let sides = || chamfer_sides(part, &edge, 7.0, ChamferSide::Distance(8.0), false);
            for made in [ask(&|| chamfer(part, &edge, 7.0)), ask(&sides), ask(&|| fillet(part, &edge, 7.0))] {
                let e = made.unwrap_err().to_string();
                assert!(e.contains("reaches under something that stands on the face"), "{i} {how:?}: {e}");
            }
        }
        let part = WorkKernel::solidcore().run(|| walled(rib(9.0))).unwrap();
        let made = ask(&|| chamfer(&part, &edge, 7.0)).unwrap();
        let taken = measure_mass(&part).unwrap().volume - measure_mass(&made).unwrap().volume;
        assert!((taken - (490.0 - 48.0)).abs() < 1e-4, "{how:?}: {taken}");
    }
}

/// A pin or a block that stands out of a shaft's side, its foot partly inside a chamfer of 7 on the shaft's end,
/// and a boss on a lower floor behind the edge: both kernels refuse them, and scx doesn't leave their undersides
/// bare. A boss on the lower floor would be bare on the upper floor's plane, so one of them stands out over the
/// floor's side, and another is on a part with a face looking down on that plane already. A chamfer that ends short of the pin is built.
#[test]
fn a_chamfer_bares_no_underside_on_a_round_or_a_lower_face() {
    let on_shaft = |what: solidcraft_kernel::Result<Body>| boolean(&cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0)?, &what?, BoolOp::Union);
    let parts = WorkKernel::solidcore().run(|| {
        let lower = less(box_solid(Vec3::ZERO, v(20.0, 20.0, 10.0)), box_solid(v(2.0, -1.0, 9.0), v(21.0, 21.0, 11.0))).unwrap();
        let add = |a: &Body, b: solidcraft_kernel::Result<Body>| boolean(a, &b?, BoolOp::Union);
        let post = add(&lower, box_solid(v(14.0, 5.0, 8.0), v(18.0, 15.0, 16.0))).unwrap().unwrap();
        let arm = add(&post, box_solid(v(17.0, 5.0, 10.0), v(25.0, 15.0, 12.0))).unwrap().unwrap();
        let edge = v(0.0, 10.0, 10.0);
        [
            (on_shaft(cylinder(v(5.0, 0.0, 13.0), Vec3::X, 1.5, 11.0)), v(-10.0, 0.0, 20.0)),
            (on_shaft(box_solid(v(5.0, -1.5, 11.5), v(16.0, 1.5, 14.5))), v(-10.0, 0.0, 20.0)),
            (add(&lower, cylinder(v(6.0, 10.0, 8.0), Vec3::Z, 2.0, 10.0)), edge),
            (add(&lower, cylinder(v(6.0, 20.0, 9.0), Vec3::Z, 2.0, 9.0)), edge),
            (add(&arm, cylinder(v(6.0, 10.0, 9.0), Vec3::Z, 2.0, 9.0)), edge),
        ]
        .map(|(part, edge)| (part.unwrap().expect("one body"), edge))
    });
    for (i, (part, edge)) in parts.iter().enumerate() {
        for how in [FilletOverflow::KeepEdges, FilletOverflow::RollPast] {
            let run = || {
                let _how = fillet_overflow_scope(how);
                chamfer(part, &[*edge], 7.0)
            };
            assert!(WorkKernel::solidcore().run(run).is_err(), "{i} {how:?}");
            assert!(asked::with_fallback(Fallback::Refuse, || asked::with(Arc::new(ScxKernel), run)).is_err(), "{i} {how:?}");
        }
    }
    // A triangle of 3 by 3 turned about the axis.
    let part = &parts[0].0;
    let made = by_scx_of_solidcores(|| chamfer(part, &[parts[0].1], 3.0));
    let taken = measure_mass(part).unwrap().volume - measure_mass(&made).unwrap().volume;
    assert!((taken - 2.0 * PI * 4.5 * 9.0).abs() < 1e-4, "{taken}");
}

/// The two edges of a flat beside a curved wall, by a chamfer of 1 and 3: the first distance is on the face
/// solidcore gives it, on a part of either kernel. Beside a wall extruded from an ellipse scx refuses.
#[test]
fn beside_a_curved_wall_the_first_distance_goes_as_on_solidcore() {
    use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
    fn shaft(from: f64, axis: Vec3) -> solidcraft_kernel::Result<Body> {
        less(cylinder(v(0.0, 6.0, from), axis, 10.0, 30.0), box_solid(v(-20.0, -20.0, -1.0), v(20.0, 0.0, 31.0)))
    }
    // A flat on y = 0 and the wall on the side of `out`.
    fn spline(out: f64) -> Vec<Seg2> {
        let p = |x: f64, y: f64| Vec2::new(x * out, y * out);
        vec![Seg2::Line { a: p(-8.0, 0.0), b: p(8.0, 0.0) }, Seg2::Cubic { p0: p(8.0, 0.0), p1: p(6.0, 12.0), p2: p(-6.0, 12.0), p3: p(-8.0, 0.0) }]
    }
    fn ellipse(out: f64) -> Vec<Seg2> {
        let p = |x: f64, y: f64| Vec2::new(x * out, y * out);
        let w = std::f64::consts::FRAC_1_SQRT_2;
        vec![
            Seg2::Line { a: p(-8.0, 0.0), b: p(8.0, 0.0) },
            Seg2::Conic { a: p(8.0, 0.0), apex: p(8.0, 12.0), b: p(0.0, 12.0), w },
            Seg2::Conic { a: p(0.0, 12.0), apex: p(-8.0, 12.0), b: p(-8.0, 0.0), w },
        ]
    }
    fn walled(segs: Vec<Seg2>) -> solidcraft_kernel::Result<Body> {
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        Ok(solidcraft_kernel::extrude(&Plane::XY, &[region], 0.0, 30.0)?.remove(0))
    }
    let native = |make: fn() -> Made| WorkKernel::only(Arc::new(Sample(make))).run(|| box_solid(Vec3::ZERO, v(1.0, 1.0, 1.0))).unwrap();
    let up: Build = || shaft(0.0, Vec3::Z);
    let down: Build = || shaft(30.0, -Vec3::Z);
    // The part by solidcore, the same by scx, and whether the face is told on each.
    let parts: [(&str, Build, Body, [bool; 2]); 6] = [
        ("shaft drawn upward", up, by_scx(up).unwrap(), [true, true]),
        ("shaft drawn downward", down, by_scx(down).unwrap(), [true, true]),
        ("spline", || walled(spline(1.0)), native(|| samples::extruded(&spline(1.0), 30.0)), [true, true]),
        ("spline, the other way", || walled(spline(-1.0)), native(|| samples::extruded(&spline(-1.0), 30.0)), [true, true]),
        ("ellipse", || walled(ellipse(1.0)), native(|| samples::extruded(&ellipse(1.0), 30.0)), [false, false]),
        ("ellipse, the other way", || walled(ellipse(-1.0)), native(|| samples::extruded(&ellipse(-1.0), 30.0)), [false, false]),
    ];
    let mut wrong = Vec::new();
    for (what, part, by_scx, told) in parts {
        let own_part = WorkKernel::solidcore().run(part).unwrap();
        for ((by, body), told) in [("solidcore", &own_part), ("scx", &by_scx)].into_iter().zip(told) {
            for (x, flip) in [(8.0, false), (8.0, true), (-8.0, false), (-8.0, true)] {
                let cut = |b: &Body, flip: bool| chamfer_sides(b, &[v(x, 0.0, 15.0)], 1.0, ChamferSide::Distance(3.0), flip);
                let made = match asked::with_fallback(Fallback::Refuse, || asked::with(Arc::new(ScxKernel), || cut(body, flip))) {
                    Ok(made) if told => made,
                    Err(e) if !told && e.to_string().contains("lean alike") => continue,
                    other => {
                        wrong.push(format!("{what} by {by} at {x}, flip {flip}: {:?}", other.map(|_| "built")));
                        continue;
                    }
                };
                // How far the chamfer goes on the flat.
                let on_the_flat = |b: &Body| {
                    let ends = vertices(b).into_iter().filter(|at| at[1].abs() < 1e-6).map(|at| at[0] * x.signum());
                    8.0 - ends.fold(f64::NEG_INFINITY, f64::max)
                };
                let own = on_the_flat(&WorkKernel::solidcore().run(|| cut(&own_part, flip)).unwrap());
                let made = on_the_flat(&made);
                // scx's is 1 or 3. solidcore's comes out up to 0.3 longer beside the spline.
                if (made - own).abs() > 0.5 || (made - 1.0).abs().min((made - 3.0).abs()) > 1e-6 {
                    wrong.push(format!("{what} by {by} at {x}, flip {flip}: {made} on the flat, {own} on solidcore"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Beside a curved wall, where the edge doesn't run along the sweep or two walls were swept opposite ways, the
/// first distance is on solidcore's face, or scx refuses where the two faces lean alike: the rims of shafts lying
/// along x and y, drawn either way, and the edges of a lens between two shafts.
#[test]
fn beside_any_other_curved_edge_the_first_distance_is_solidcores_or_refused() {
    type Near = Box<dyn Fn([f64; 3]) -> Option<f64>>;
    // A part, an edge of it, for a corner on one of the two faces there how far it is from the edge, and whether
    // scx can tell the faces apart.
    let mut parts: Vec<(String, Body, Vec3, Near, bool)> = Vec::new();
    WorkKernel::solidcore().run(|| {
        for (name, axis) in [("x", Vec3::X), ("y", Vec3::Y)] {
            for (way, base, along) in [("up", Vec3::ZERO, axis), ("down", axis * 30.0, -axis)] {
                let drawn = cylinder(base, along, 10.0, 30.0).unwrap();
                // A rim's middle is across from its one corner. With both at the side, the wall leans up there no
                // more than the flat end does.
                let corner = vertices(&drawn)[0];
                let to_the_side = if axis.x > 0.5 { -corner[2].atan2(corner[1]) } else { corner[2].atan2(corner[0]) };
                for (seam, angle, told) in [("as drawn", 0.0, true), ("at one side", to_the_side, false), ("at the other", to_the_side + PI, false)] {
                    let shaft = solidcraft_kernel::transform(&drawn, Vec3::ZERO, Vec3::ZERO, axis, angle).unwrap();
                    for end in [0.0, 30.0] {
                        let on_the_end: Near = Box::new(move |[x, y, z]| {
                            let (height, across) = if axis.x > 0.5 { (x, y) } else { (y, x) };
                            ((height - end).abs() < 1e-6).then(|| 10.0 - across.hypot(z))
                        });
                        parts.push((
                            format!("rim at {end} of {name} {way}, {seam}"),
                            shaft.clone(),
                            axis * end + v(0.0, 0.0, 10.0),
                            on_the_end,
                            told,
                        ));
                    }
                }
            }
        }
        for (way, base, along, told) in [("the same way", v(12.0, 0.0, 0.0), Vec3::Z, true), ("opposite ways", v(12.0, 0.0, 30.0), -Vec3::Z, false)] {
            let lens = boolean(&cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap(), &cylinder(base, along, 10.0, 30.0).unwrap(), BoolOp::Intersect);
            let lens = lens.unwrap().unwrap();
            for side in [8.0, -8.0] {
                let on_the_first: Near = Box::new(move |[x, y, _]| {
                    let far = (x - 6.0).hypot(y - side);
                    ((x.hypot(y) - 10.0).abs() < 1e-5 && y * side > 0.0 && far > 1e-3).then_some(far)
                });
                parts.push((format!("lens drawn {way} at {side}"), lens.clone(), v(6.0, side, 15.0), on_the_first, told));
            }
        }
    });
    let mut wrong = Vec::new();
    for (what, part, edge, near, told) in &parts {
        for flip in [false, true] {
            let cut = || chamfer_sides(part, &[*edge], 1.0, ChamferSide::Distance(3.0), flip);
            let length = |b: &Body| vertices(b).into_iter().filter_map(near).fold(f64::INFINITY, f64::min);
            let own = length(&WorkKernel::solidcore().run(cut).unwrap());
            match asked::with_fallback(Fallback::Refuse, || asked::with(Arc::new(ScxKernel), cut)).map(|b| length(&b)) {
                Ok(made) if *told && (made - own).abs() < 0.5 => {}
                Err(e) if !told && e.to_string().contains("lean alike") => {}
                other => wrong.push(format!("{what}, flip {flip}: {other:?}, {own} on solidcore")),
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// With edges kept, a chamfer wider than the shoulder of a stepped shaft ends at the thinner part's foot. On a
/// shaft cut in half along its axis both kernels refuse that.
#[test]
fn a_wide_chamfer_on_a_shoulder_goes_by_whether_it_runs_all_round() {
    let shaft = || {
        let thin = cylinder(v(0.0, 0.0, 7.0), Vec3::Z, 6.0, 9.0)?;
        boolean(&cylinder(Vec3::ZERO, Vec3::Z, 10.0, 8.0)?, &thin, BoolOp::Union)
    };
    let half = || boolean(&shaft()?.expect("one body"), &box_solid(v(-11.0, 0.0, -1.0), v(11.0, 11.0, 20.0))?, BoolOp::Intersect);
    let run = |part: &Body| {
        let _how = fillet_overflow_scope(FilletOverflow::KeepEdges);
        chamfer(part, &[v(0.0, 10.0, 8.0)], 5.0)
    };
    let part = WorkKernel::solidcore().run(shaft).unwrap().expect("one body");
    // A triangle of 4 by 5 turned about the axis.
    let off = std::f64::consts::PI * 2.0 * 10.0 * (10.0 - 4.0 / 3.0);
    for (whose, made) in [("scx", by_scx_of_solidcores(|| run(&part))), ("solidcore", WorkKernel::solidcore().run(|| run(&part)).unwrap())] {
        let taken = measure_mass(&part).unwrap().volume - measure_mass(&made).unwrap().volume;
        assert!((taken - off).abs() < 1e-4, "{whose}: {taken} for {off}");
        assert!(made.validity().is_empty(), "{whose}: {:?}", made.validity());
    }
    let part = WorkKernel::solidcore().run(half).unwrap().expect("one body");
    assert!(WorkKernel::solidcore().run(|| run(&part)).is_err());
    let e = asked::with_fallback(Fallback::Refuse, || asked::with(Arc::new(ScxKernel), || run(&part))).unwrap_err().to_string();
    assert!(e.contains("reaches under something that stands on the face"), "{e}");
}

/// A small chamfer on a hole's rim in a slanted wall reaches no wall, so nothing has to be told apart and it is
/// built, asked either way. scx measures along the hole's wall, so the volume is its own by a little.
#[test]
fn a_small_chamfer_on_a_rim_in_a_slanted_wall_is_built() {
    // The part is solidcore's, as scx makes no wedge yet.
    let slanted = || wedge(Vec3::ZERO, v(20.0, 20.0, 30.0), [4.0, 20.0], [0.0, 20.0]);
    let part = WorkKernel::solidcore().run(|| less(slanted(), cylinder(v(-5.0, 10.0, 12.0), Vec3::X, 2.0, 30.0))).unwrap();
    for how in [FilletOverflow::KeepEdges, FilletOverflow::RollPast] {
        let run = || {
            let _how = fillet_overflow_scope(how);
            chamfer(&part, &[v(1.62, 8.09, 11.42)], 0.5)
        };
        let (made, own) = (by_scx_of_solidcores(run), WorkKernel::solidcore().run(run).unwrap());
        let volume = |b: &Body| measure_mass(b).unwrap().volume;
        assert!((volume(&made) - volume(&own)).abs() < 0.01, "{how:?}: {} {}", volume(&made), volume(&own));
        assert!(made.validity().is_empty(), "{how:?}: {:?}", made.validity());
    }
}

/// A chamfer that takes the whole mouth of a hole, 3 deep at the hole's axis, leaves the hole's wall the
/// wall it was, and the box's sides too (solidcore calls them made along the edge, so it is no measure).
#[test]
fn a_chamfer_over_a_holes_mouth_keeps_the_names() {
    let part = by_scx(bored).unwrap();
    let made = by_scx(|| chamfer(&part, &[ALONG_Y], 8.0)).unwrap();
    let volume = measure_mass(&made).unwrap().volume;
    assert!((volume - (5360.0 - 108.0 * PI)).abs() < 1e-6, "{volume}");
    let from = came_from(&part, &made);
    let made_along = from.iter().filter(|(_, from)| from.starts_with("Generated from the edge")).count();
    let wall = from.iter().filter(|(_, from)| from == "Modified from the face at [5000, 10000, 15000]").count();
    assert_eq!((from.len(), made_along, wall), (8, 1, 1), "{from:?}");
}

/// A round of 7 on the 3 wide strip beside a slot runs over the slot, which scx then puts back. The strip on
/// the slot's other side lies in the same plane as the one that is used up, and is still told from it.
#[test]
fn a_round_over_a_slot_keeps_the_names() {
    let part = by_scx(|| less(block(), box_solid(v(3.0, -1.0, 24.0), v(7.0, 21.0, 31.0)))).unwrap();
    let strip = ([8500, 10000, 30000], "the face at [8500, 10000, 30000]");
    let round = |how| {
        let run = || {
            let _how = fillet_overflow_scope(how);
            fillet(&part, &[v(3.0, 10.0, 30.0)], 7.0)
        };
        let made = by_scx(run).unwrap();
        assert!(made.validity().is_empty(), "{how:?}: {:?}", made.validity());
        let from = came_from(&part, &made);
        assert!(from.iter().any(|(at, from)| *at == strip.0 && from.ends_with(strip.1)), "{how:?}: {from:?}");
        assert_eq!(from.iter().filter(|(_, from)| from.starts_with("Generated from the edge")).count(), 1, "{how:?}: {from:?}");
        measure_mass(&made).unwrap().volume
    };
    // Past the edges: of the strip's section above the slot's floor stays what is in the circle of radius 7 about
    // (-4, 23). It meets the floor at a height of 1 above its middle, and the box's side at the root of 33.
    let under = |t: f64| 0.5 * (t * (49.0 - t * t).sqrt() + 49.0 * (t / 7.0).asin()) - 4.0 * t;
    let section = 10.0 * 24.0 + 3.0 * 6.0 + under(33f64.sqrt()) - under(1.0);
    let volume = round(FilletOverflow::RollPast);
    assert!((volume - 20.0 * section).abs() < 1e-6, "{volume}");
    // With its edges kept the circle goes through the strip's far edge (0, 30) and is upright at the slot's wall.
    let under = |t: f64| 0.5 * (t * (49.0 - t * t).sqrt() + 49.0 * (t / 7.0).asin()) - 4.0 * t;
    let low = 30.0 - 33f64.sqrt();
    let section = 10.0 * 24.0 + 3.0 * 6.0 + 3.0 * (low - 24.0) + under(33f64.sqrt()) - under(0.0);
    let volume = round(FilletOverflow::KeepEdges);
    assert!((volume - 20.0 * section).abs() < 1e-6, "{volume}");
}

/// A round of 7 that runs under a half round boss, whose wall solidcore holds as two faces on one cylinder: each
/// is still told from the other.
#[test]
fn a_round_under_a_boss_tells_the_halves_of_its_wall_apart() {
    let boss = || -> solidcraft_kernel::Result<Body> {
        let whole = cylinder(v(10.0, 0.0, 9.0), Vec3::Z, 6.0, 11.0)?;
        Ok(boolean(&whole, &box_solid(v(-1.0, 0.0, -1.0), v(20.0, 20.0, 40.0))?, BoolOp::Intersect)?.expect("half of it"))
    };
    let part = || -> solidcraft_kernel::Result<Body> {
        Ok(boolean(&box_solid(Vec3::ZERO, v(20.0, 20.0, 10.0))?, &boss()?, BoolOp::Union)?.expect("one body"))
    };
    let part = WorkKernel::solidcore().run(part).unwrap();
    let run = || {
        let _how = fillet_overflow_scope(FilletOverflow::RollPast);
        fillet(&part, &[v(0.0, 10.0, 10.0)], 7.0)
    };
    let made = by_scx_of_solidcores(run);
    assert!(made.validity().is_empty(), "{:?}", made.validity());
    // The round takes its depth at each place along x, but for where the boss stands.
    let steps = 100_000;
    let taken: f64 = (0..steps)
        .map(|i| {
            let x = 7.0 * (f64::from(i) + 0.5) / f64::from(steps);
            let boss = (36.0 - (x - 10.0).powi(2)).max(0.0).sqrt();
            (7.0 - (49.0 - (7.0 - x).powi(2)).sqrt()) * (20.0 - boss) * 7.0 / f64::from(steps)
        })
        .sum();
    let volume = measure_mass(&made).unwrap().volume;
    assert!((volume - (4000.0 + 180.0 * PI - taken)).abs() < 1e-3, "{volume} {taken}");
    // The half the round doesn't reach stays where it was; the other one is longer at its foot.
    let from = came_from(&part, &made);
    let wall: BTreeSet<&str> = from.iter().filter(|(at, _)| at[2] > 10_500 && at[2] < 19_500).map(|(_, from)| from.as_str()).collect();
    assert_eq!(wall.len(), 2, "{from:?}");
    assert!(wall.iter().all(|from| from.contains("from the face at") && !from.contains(" and ")), "{from:?}");
}
