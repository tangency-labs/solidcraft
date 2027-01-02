//! Several faces moved as one piece (solidcraft#29371, [`move_faces_with`]): the walls of a slot, a
//! counterbored hole or a boss, and a part's end with its chamfer or rounds. Each case is held
//! against its closed form, its counts and points that show where the faces went.

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use super::{all_fixes, order, rel, volume};
use crate::offset::{move_faces_with, MovedFaces};
use crate::{make_box, make_cone, make_cylinder, Body, BooleanOp, Contract, Error, PointClass};

fn cut(a: Body, b: Body) -> Body {
    crate::boolean::boolean(a, b, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

fn join(a: Body, b: Body) -> Body {
    crate::boolean::boolean(a, b, BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// The faces of `b` through any of `picks`: both halves of a round wall at a point of its seam.
fn at(b: &Body, picks: &[[f64; 3]]) -> Vec<usize> {
    let o = order(b);
    let on = |i: &usize| {
        let away = b.face_distances(&o, *i, picks).unwrap();
        away.iter().flatten().any(|d| *d < 1e-9)
    };
    let hits: Vec<usize> = (0..o.faces.len()).filter(on).collect();
    assert!(hits.len() >= picks.len(), "{picks:?}: {hits:?}");
    hits
}

/// The faces of `b` at `picks` moved by `by`: a sound solid with the volume `want` and the faces,
/// edges and vertices it had, empty at `empty` and full at `full`.
fn moves(
    b: &Body,
    picks: &[[f64; 3]],
    by: [f64; 3],
    want: f64,
    empty: &[[f64; 3]],
    full: &[[f64; 3]],
) {
    let counts = b.counts().unwrap();
    let came = move_faces_with(b, &order(b), &at(b, picks), by, Contract::Proved);
    assert_eq!(came, Ok(MovedFaces::Moved), "{by:?}");
    assert!(rel(volume(b), want) < 1e-9, "{by:?}: {} {want}", volume(b));
    assert_eq!(b.counts().unwrap(), counts, "{by:?}");
    b.check_solid().unwrap();
    assert!(b.is_manifold_solid().unwrap(), "{by:?}");
    for (points, class) in [(empty, PointClass::Outside), (full, PointClass::Inside)] {
        for p in points {
            assert_eq!(b.classify_point(*p).unwrap(), class, "{by:?}: {p:?}");
        }
    }
}

/// The faces of `b` at `picks` don't move by `by`, and `b` stays as it was. What came of it.
fn stays(b: &Body, picks: &[[f64; 3]], by: [f64; 3]) -> MovedFaces {
    let (counts, before) = (b.counts().unwrap(), volume(b));
    let came = move_faces_with(b, &order(b), &at(b, picks), by, Contract::Closed).unwrap();
    assert_ne!(came, MovedFaces::Moved, "{by:?}");
    assert_eq!((b.counts().unwrap(), volume(b)), (counts, before), "{by:?}");
    b.check_solid().unwrap();
    came
}

/// A plate of 60 x 40 x 10 with a through slot 6 wide, its round ends about (20, 10) and (40, 10).
fn slotted() -> Body {
    let b = make_box([0.0; 3], [60.0, 40.0, 10.0]).unwrap();
    let b = cut(b, make_box([20.0, 7.0, -1.0], [20.0, 6.0, 12.0]).unwrap());
    let b = cut(b, make_cylinder([20.0, 10.0, -1.0], 3.0, 12.0).unwrap());
    cut(b, make_cylinder([40.0, 10.0, -1.0], 3.0, 12.0).unwrap())
}

const SIDES: [[f64; 3]; 2] = [[30.0, 7.0, 5.0], [30.0, 13.0, 5.0]];
const ENDS: [[f64; 3]; 2] = [[17.0, 10.0, 5.0], [43.0, 10.0, 5.0]];
const SLOT: [[f64; 3]; 4] = [SIDES[0], SIDES[1], ENDS[0], ENDS[1]];

/// The round ends run smoothly into the flat sides, so no order of moves of one face gets there.
#[test]
fn a_slot_moves_whole() {
    all_fixes();
    let want = 24000.0 - (120.0 + PI * 9.0) * 10.0;
    for [x, y] in [[0.0, 15.0], [5.0, 0.0], [-4.0, 9.0], [0.0, 1e-3]] {
        let ends = [[20.0 + x, 10.0 + y, 5.0], [40.0 + x, 10.0 + y, 5.0]];
        moves(&slotted(), &SLOT, [x, y, 0.0], want, &ends, &[]);
    }
    let old = [[30.0, 10.0, 5.0]];
    moves(&slotted(), &SLOT, [0.0, 15.0, 0.0], want, &[], &old);
    // its sides come along where the move runs along them
    let (empty, full) = ([[47.0, 10.0, 5.0]], [[18.0, 10.0, 5.0]]);
    moves(&slotted(), &ENDS, [5.0, 0.0, 0.0], want, &empty, &full);
    // and get longer with one end
    let longer = [[48.0, 10.0, 5.0], [18.0, 10.0, 5.0]];
    moves(
        &slotted(),
        &ENDS[1..],
        [7.0, 0.0, 0.0],
        want - 420.0,
        &longer,
        &[],
    );
}

/// A wall that got longer is a plane or a cylinder like before, so the faces move again and again.
#[test]
fn what_moved_moves_again() {
    all_fixes();
    let (b, want) = (slotted(), 24000.0 - (120.0 + PI * 9.0) * 10.0);
    let (mut x, mut y) = (0.0, 0.0);
    for by in [[5.0, 3.0], [-9.0, 12.0], [0.0, -10.0], [4.0, -5.0]] {
        let picks = SLOT.map(|p| [p[0] + x, p[1] + y, p[2]]);
        (x, y) = (x + by[0], y + by[1]);
        let middle = [[30.0 + x, 10.0 + y, 5.0]];
        moves(&b, &picks, [by[0], by[1], 0.0], want, &middle, &[]);
    }
    let (boss, mut top) = (make_cylinder([0.0; 3], 5.0, 20.0).unwrap(), 20.0);
    let boss = join(boss, make_cylinder([0.0, 0.0, 20.0], 3.0, 2.0).unwrap());
    for by in [6.0, -14.0, 9.0] {
        let picks = [
            [4.0, 0.0, top],
            [3.0, 0.0, top + 1.0],
            [0.0, 0.0, top + 2.0],
        ];
        top += by;
        let want = PI * (25.0 * top + 18.0);
        let empty = [[4.0, 0.0, top + 0.1]];
        moves(
            &boss,
            &picks,
            [0.0, 0.0, by],
            want,
            &empty,
            &[[4.0, 0.0, top - 0.1]],
        );
    }
}

/// A move that would take the slot through the side of the plate, onto it, or off the plate.
#[test]
fn a_slot_stays_inside_the_plate() {
    all_fixes();
    for y in [27.0, 29.0, 90.0] {
        assert_eq!(
            stays(&slotted(), &SLOT, [0.0, y, 0.0]),
            MovedFaces::InTheWay
        );
    }
    // the plate's top and bottom don't run along a move that also goes up
    let up = stays(&slotted(), &SLOT, [0.0, 1.0, 2.0]);
    assert!(matches!(up, MovedFaces::HeldBy(_)), "{up:?}");
    // a side alone: the round ends would have to change their shape
    let side = stays(&slotted(), &SIDES[..1], [0.0, 2.0, 0.0]);
    assert!(matches!(side, MovedFaces::HeldBy(_)), "{side:?}");
    // along themselves: a slot is the same slot after a move up
    for (picks, by) in [(&SIDES[..], [3.0, 0.0, 0.0]), (&SLOT[..], [0.0, 0.0, 2.0])] {
        assert_eq!(stays(&slotted(), picks, by), MovedFaces::Unchanged);
    }
}

/// A plate of 120 x 80 x 20 with a through hole of radius 10 at (95, 25) and its counterbore of
/// radius 12, 4 deep, less a hole of radius `r` at (`x`, 25).
fn counterbored(x: f64, r: f64) -> Body {
    let b = make_box([0.0; 3], [120.0, 80.0, 20.0]).unwrap();
    let b = cut(b, make_cylinder([95.0, 25.0, -1.0], 10.0, 22.0).unwrap());
    let b = cut(b, make_cylinder([95.0, 25.0, 16.0], 12.0, 5.0).unwrap());
    cut(b, make_cylinder([x, 25.0, -1.0], r, 22.0).unwrap())
}

const BORE: [[f64; 3]; 3] = [[105.0, 25.0, 8.0], [107.0, 25.0, 18.0], [95.0, 36.0, 16.0]];

/// Both walls and the step between them: with the through wall alone the volume is the same, so the
/// points beside both walls tell.
#[test]
fn a_counterbored_hole_moves_whole_and_past_another() {
    all_fixes();
    let want = 192_000.0 - PI * (100.0 * 16.0 + 144.0 * 4.0) - PI * 25.0 * 20.0;
    for [x, y] in [[8.0, 0.0], [-10.0, 40.0], [-70.0, 0.0]] {
        let (x, y) = (95.0 + x, 25.0 + y);
        let empty = [
            [x - 9.9, y, 8.0],
            [x + 9.9, y, 8.0],
            [x - 11.9, y, 18.0],
            [x + 11.9, y, 18.0],
        ];
        let full = [
            [x - 10.1, y, 8.0],
            [x + 10.1, y, 8.0],
            [x - 12.1, y, 18.0],
            [x + 12.1, y, 18.0],
        ];
        let b = counterbored(60.0, 5.0);
        moves(&b, &BORE, [x - 95.0, y - 25.0, 0.0], want, &empty, &full);
    }
    // onto a hole, over a small one and into a large one
    for (x, r, by) in [(60.0, 5.0, -25.0), (60.0, 2.0, -35.0), (40.0, 20.0, -55.0)] {
        let came = stays(&counterbored(x, r), &BORE, [by, 0.0, 0.0]);
        assert_eq!(came, MovedFaces::InTheWay, "hole of {r} at {x}");
    }
}

/// A pin of radius 1.5 and length 20 with a chamfer of 0.6: shortened and made longer by its end and
/// the chamfer, which a move of the end alone cuts off.
#[test]
fn a_pins_end_takes_its_chamfer_along() {
    all_fixes();
    let pin = || {
        let tip = make_cone([0.0, 0.0, 19.4], 1.5, 0.9, 0.6).unwrap();
        join(make_cylinder([0.0; 3], 1.5, 19.4).unwrap(), tip)
    };
    let tip = [[0.1, 0.1, 20.0], [1.2, 0.0, 19.7]];
    let long = |l: f64| PI * 2.25 * (l - 0.6) + PI * 0.2 * (2.25 + 1.35 + 0.81);
    for d in [-4.0, 7.0, -19.0] {
        let (top, side) = (20.0 + d, [1.4, 0.0, 19.3 + d]);
        let empty = [[0.0, 0.0, top + 0.01], [1.25, 0.0, top - 0.3]];
        moves(&pin(), &tip, [0.0, 0.0, d], long(top), &empty, &[side]);
    }
    for d in [-19.4, -19.5, -30.0] {
        assert_eq!(stays(&pin(), &tip, [0.0, 0.0, d]), MovedFaces::InTheWay);
    }
}

/// A plate of 60 x 40 x 12 whose end at x = 60 has corners of radius 5, less `holes` ([x, y] and
/// radius, `depth` deep from the top).
fn rounded(holes: &[([f64; 2], f64)], depth: f64) -> Body {
    let b = make_box([0.0; 3], [55.0, 40.0, 12.0]).unwrap();
    let b = join(b, make_box([50.0, 5.0, 0.0], [10.0, 30.0, 12.0]).unwrap());
    let b = join(b, make_cylinder([55.0, 5.0, 0.0], 5.0, 12.0).unwrap());
    let b = join(b, make_cylinder([55.0, 35.0, 0.0], 5.0, 12.0).unwrap());
    holes.iter().fold(b, |b, ([x, y], r)| {
        cut(
            b,
            make_cylinder([*x, *y, 12.0 - depth], *r, depth + 1.0).unwrap(),
        )
    })
}

/// The end of a plate goes out and in with the rounds beside it, and not past a hole or a pocket.
#[test]
fn a_plates_end_takes_its_rounds_along() {
    all_fixes();
    let c = 5.0 * FRAC_1_SQRT_2;
    let end = [
        [60.0, 20.0, 6.0],
        [55.0 + c, 5.0 - c, 6.0],
        [55.0 + c, 35.0 + c, 6.0],
    ];
    let long = |l: f64| (40.0 * l - 2.0 * (25.0 - PI * 6.25)) * 12.0;
    for d in [10.0, -20.0] {
        let x = 60.0 + d;
        let (empty, full) = ([[x - 0.5, 0.5, 6.0]], [[x - 0.5, 20.0, 6.0]]);
        moves(
            &rounded(&[], 0.0),
            &end,
            [d, 0.0, 0.0],
            long(x),
            &empty,
            &full,
        );
    }
    for depth in [13.0, 4.0] {
        for d in [-18.0, -25.0, -40.0] {
            let b = rounded(&[([40.0, 20.0], 4.0)], depth);
            let came = stays(&b, &end, [d, 0.0, 0.0]);
            assert_eq!(came, MovedFaces::InTheWay, "{depth} deep, moved {d}");
        }
    }
}

/// A notch open at the side y = 0 gets deeper beside a pocket that cuts through its round end. Its
/// flat sides are picked too: they only get longer.
#[test]
fn a_notch_gets_deeper_beside_a_pocket() {
    all_fixes();
    let b = make_box([-15.0, 0.0, 0.0], [30.0, 30.0, 10.0]).unwrap();
    let b = cut(b, make_box([-3.0, -1.0, -1.0], [6.0, 11.0, 12.0]).unwrap());
    let b = cut(b, make_cylinder([0.0, 10.0, -1.0], 3.0, 12.0).unwrap());
    let b = cut(b, make_box([-1.0, 8.0, -1.0], [2.0, 14.0, 12.0]).unwrap());
    let walls = [
        [-3.0, 5.0, 5.0],
        [3.0, 5.0, 5.0],
        [-1.8, 12.4, 5.0],
        [1.8, 12.4, 5.0],
    ];
    let want = volume(&b) - 4.0 * 5.0 * 10.0;
    let empty = [[2.5, 14.0, 5.0], [0.0, 21.0, 5.0]];
    moves(
        &b,
        &walls,
        [0.0, 5.0, 0.0],
        want,
        &empty,
        &[[0.0, 23.0, 5.0]],
    );
}

/// A boss with its top moves over the plate, not past its side and not over a hole.
#[test]
fn a_boss_moves_over_the_plate() {
    all_fixes();
    let bossed = || {
        let b = make_box([0.0; 3], [60.0, 40.0, 10.0]).unwrap();
        join(b, make_cylinder([15.0, 20.0, 9.0], 6.0, 11.0).unwrap())
    };
    let boss = [[21.0, 20.0, 15.0], [15.0, 20.5, 20.0]];
    let (empty, full) = ([[15.0, 20.0, 15.0]], [[40.0, 25.0, 15.0]]);
    let want = 24000.0 + PI * 360.0;
    moves(&bossed(), &boss, [25.0, 5.0, 0.0], want, &empty, &full);
    for x in [42.0, 90.0] {
        assert_eq!(stays(&bossed(), &boss, [x, 0.0, 0.0]), MovedFaces::InTheWay);
    }
    let holed = cut(
        bossed(),
        make_cylinder([45.0, 20.0, -1.0], 3.0, 12.0).unwrap(),
    );
    assert_eq!(stays(&holed, &boss, [30.0, 0.0, 0.0]), MovedFaces::InTheWay);
}

/// A pocket's walls without its floor, and a boss's without its top: the floor and the top have no
/// edge along the move that says how far they go along with the walls around them.
#[test]
fn walls_take_along_what_they_go_round() {
    all_fixes();
    let plate = || make_box([0.0; 3], [60.0, 40.0, 10.0]).unwrap();
    let pocketed = cut(
        plate(),
        make_box([20.0, 15.0, 6.0], [20.0, 10.0, 5.0]).unwrap(),
    );
    let walls = [
        [20.0, 20.0, 8.0],
        [40.0, 20.0, 8.0],
        [30.0, 15.0, 8.0],
        [30.0, 25.0, 8.0],
    ];
    let (empty, full) = ([[56.5, 20.0, 8.0]], [[36.0, 16.0, 8.0], [50.0, 20.0, 5.0]]);
    moves(&pocketed, &walls, [17.0, 3.0, 0.0], 23_200.0, &empty, &full);
    let bossed = join(
        plate(),
        make_cylinder([15.0, 20.0, 9.0], 6.0, 11.0).unwrap(),
    );
    let (empty, full) = ([[15.0, 20.0, 15.0]], [[40.0, 25.0, 19.0]]);
    let want = 24000.0 + PI * 360.0;
    let side = [[21.0, 20.0, 15.0]];
    moves(&bossed, &side, [25.0, 5.0, 0.0], want, &empty, &full);
}

/// Two plates, one over the other, held by a block at one end.
fn clamp() -> Body {
    let b = make_box([0.0; 3], [100.0, 40.0, 10.0]).unwrap();
    let b = join(b, make_box([0.0; 3], [10.0, 40.0, 40.0]).unwrap());
    join(b, make_box([0.0, 0.0, 30.0], [100.0, 40.0, 10.0]).unwrap())
}

/// The plate closes where a hole or a notch was, and a post that stood in it would be inside.
#[test]
fn a_hole_stays_around_a_post() {
    all_fixes();
    let post = || make_cylinder([70.0, 20.0, 9.0], 4.0, 51.0).unwrap();
    let holed = |x: f64, long: f64| {
        let hole = make_box([x, 12.0, 29.0], [long, 16.0, 12.0]).unwrap();
        join(cut(clamp(), hole), post())
    };
    let walls = [
        [62.0, 20.0, 35.0],
        [78.0, 20.0, 35.0],
        [70.0, 12.0, 35.0],
        [70.0, 28.0, 35.0],
    ];
    let want = 88_000.0 - 2560.0 + PI * 800.0;
    let empty = [[59.5, 20.0, 35.0]];
    moves(
        &holed(62.0, 16.0),
        &walls,
        [-3.0, 0.0, 0.0],
        want,
        &empty,
        &[],
    );
    for x in [-6.0, -30.0, 20.0] {
        let came = stays(&holed(62.0, 16.0), &walls, [x, 0.0, 0.0]);
        assert_eq!(came, MovedFaces::InTheWay, "{x}");
    }
    let notch = [walls[0], [80.0, 12.0, 35.0], [80.0, 28.0, 35.0]];
    let came = stays(&holed(62.0, 39.0), &notch, [15.0, 0.0, 0.0]);
    assert_eq!(came, MovedFaces::InTheWay);
}

/// A stepped boss under a ceiling goes up to just below it, not onto it or through it.
#[test]
fn a_boss_does_not_land_on_a_ceiling() {
    all_fixes();
    let bossed = || {
        let b = join(clamp(), make_cylinder([60.0, 20.0, 9.0], 6.0, 9.0).unwrap());
        join(b, make_cylinder([60.0, 20.0, 17.0], 4.0, 3.0).unwrap())
    };
    let top = [[65.0, 20.0, 18.0], [64.0, 20.0, 19.0], [60.0, 20.0, 20.0]];
    let want = 88_000.0 + PI * (36.0 * 17.5 + 32.0);
    let full = [[60.0, 20.0, 29.4]];
    moves(&bossed(), &top, [0.0, 0.0, 9.5], want, &[], &full);
    for z in [10.0, 12.0] {
        let came = stays(&bossed(), &top, [0.0, 0.0, z]);
        assert_eq!(came, MovedFaces::InTheWay, "{z}");
    }
}

/// A hollow in the material the faces leave, or go into, is not passed.
#[test]
fn a_hollow_is_not_passed() {
    all_fixes();
    let b = cut(
        slotted(),
        make_box([25.0, 22.0, 4.0], [5.0, 5.0, 2.0]).unwrap(),
    );
    assert_eq!(stays(&b, &SLOT, [0.0, 15.0, 0.0]), MovedFaces::InTheWay);
    let want = volume(&b);
    moves(&b, &SLOT, [0.0, 5.0, 0.0], want, &[[30.0, 15.0, 5.0]], &[]);
}

#[test]
fn what_is_no_move_is_refused() {
    all_fixes();
    let b = slotted();
    let o = order(&b);
    let by = [0.0, 1.0, 0.0];
    for (faces, by) in [
        (vec![], by),
        (vec![99], by),
        (vec![0], [0.0, f64::NAN, 0.0]),
    ] {
        let came = move_faces_with(&b, &o, &faces, by, Contract::Closed);
        assert_eq!(came, Err(Error::Argument), "{faces:?} {by:?}");
    }
}
