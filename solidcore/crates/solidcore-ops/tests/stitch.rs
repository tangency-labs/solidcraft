//! The stitch and merge family on boxes.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test

use solidcore::{Point3, Vec3};
use solidcore_ops::boolean::union_all;
use solidcore_ops::cancel::{self, CancelToken};
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_ops::stitch::{
    dividing_cut, edges_on_shared_edges, foot_lines, gather, open_edges, open_slots, overhangs,
    runs_through, sew, stitch, stitch_at_requested_tolerance, stitch_sharing_ends, Cut, FootLine,
};
use solidcore_ops::sweep::{extrude, planar_faces, Curve, DraftCorner};
use solidcore_ops::{make_box, session, Body, Error};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

#[test]
fn a_closed_box_stitches_to_itself_closed() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let (s, closed) = stitch(b, 1e-6).unwrap();
    assert!(closed);
    assert_eq!(s.counts().unwrap(), [6, 12, 8]);
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        assert_eq!(stitch(b, t).unwrap_err(), Error::Argument, "{t}");
    }
}

/// The planar sheet bounded by the closed polygon through `corners`.
fn sheet(corners: &[[f64; 3]]) -> Body {
    let next = corners.iter().cycle().skip(1);
    let sides: Vec<Curve> = corners
        .iter()
        .zip(next)
        .map(|(&start, &end)| Curve::Line { start, end })
        .collect();
    planar_faces(&sides).unwrap()
}

/// The square of side `side` in z = 0 whose lower x is `x0`.
fn square(x0: f64, side: f64) -> Body {
    let x1 = x0 + side;
    sheet(&[
        [x0, 0.0, 0.0],
        [x1, 0.0, 0.0],
        [x1, side, 0.0],
        [x0, side, 0.0],
    ])
}

/// The record edges of `body` one face uses once, from its record (each edge's uses), and the
/// record edges whose both ends have x in `[lo, hi]`.
fn record_edges(body: &Body, lo: f64, hi: f64) -> (Vec<usize>, Vec<usize>) {
    let (rec, _) = body.to_record().unwrap();
    let x = |v: u32| rec.vertices.get(v as usize).unwrap().point[0];
    let edges = rec.edges.iter().enumerate();
    let one_use = edges
        .clone()
        .filter(|(_, e)| e.uses.len() == 1)
        .map(|(i, _)| i)
        .collect();
    let across = edges
        .filter(|(_, e)| e.vertices.iter().all(|&v| (lo..=hi).contains(&x(v))))
        .map(|(i, _)| i)
        .collect();
    (one_use, across)
}

#[test]
fn two_squares_sharing_an_edge_sew_into_one_open_sheet() {
    all_fixes();
    let (a, b) = (square(0.0, 1.0), square(1.0, 1.0));
    let gathered = gather(&[&a, &b]).unwrap();
    assert_eq!(gathered.counts().unwrap()[..2], [2, 8]);
    assert_eq!(open_edges(&gathered).unwrap(), (0..8).collect::<Vec<_>>());
    let sewn = sew(&[&a, &b], 1e-6).unwrap();
    assert!(!sewn.closed);
    assert_eq!(sewn.body.counts().unwrap()[..2], [2, 7]);
    let (one_use, shared) = record_edges(&sewn.body, 1.0, 1.0);
    assert_eq!(sewn.open_edges.len(), 6);
    assert_eq!(sewn.open_edges, one_use);
    assert_eq!(shared.len(), 1);
    assert!(shared.iter().all(|e| !sewn.open_edges.contains(e)));
    // the inputs are unchanged, and a body given twice is taken once
    assert_eq!(a.counts().unwrap()[..2], [1, 4]);
    assert_eq!(gather(&[&a, &a]).unwrap().counts().unwrap()[..2], [1, 4]);
    assert_eq!(gather(&[]).unwrap_err(), Error::Argument);
}
#[test]
fn a_boxs_six_faces_as_six_sheets_sew_closed() {
    all_fixes();
    let p = |x: f64, y: f64, z: f64| [x, y, z];
    let faces = [
        sheet(&[p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)]),
        sheet(&[p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)]),
        sheet(&[p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)]),
        sheet(&[p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.), p(1., 1., 0.)]),
        sheet(&[p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.)]),
        sheet(&[p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)]),
    ];
    let refs: Vec<&Body> = faces.iter().collect();
    let sewn = sew(&refs, 1e-6).unwrap();
    assert!(sewn.closed);
    assert!(sewn.open_edges.is_empty());
    assert_eq!(sewn.body.counts().unwrap(), [6, 12, 8]);
    assert!((sewn.body.volume(1e-6).unwrap() - 1.0).abs() < 1e-9);
}

/// Four unit squares on the z axis (out along x, y, -x and -y). Two sew into one edge there and
/// nothing lies along it; the third's edge stays open along it; the fourth pairs with the third
/// into a second edge along the first, and of those two one is listed, the later. An edge listed
/// lies on the axis, as does the one it is listed with, which two faces use.
#[test]
fn an_edge_along_a_shared_one_is_listed_once() {
    all_fixes();
    let out = |x: f64, y: f64| sheet(&[[0.0; 3], [x, y, 0.0], [x, y, 1.0], [0.0, 0.0, 1.0]]);
    let squares = [out(1.0, 0.0), out(0.0, 1.0), out(-1.0, 0.0), out(0.0, -1.0)];
    for (n, uses) in [(2, None), (3, Some(1)), (4, Some(2))] {
        let refs: Vec<&Body> = squares.iter().take(n).collect();
        let sewn = sew(&refs, 1e-6).unwrap().body;
        let (rec, order) = sewn.to_record().unwrap();
        let on = edges_on_shared_edges(&sewn, &order, 1e-6).unwrap();
        assert_eq!(on.len(), usize::from(uses.is_some()), "{n} squares: {on:?}");
        for e in on {
            let (edge, shared) = (&rec.edges[e.edge], &rec.edges[e.shared]);
            assert_eq!(
                (Some(edge.uses.len()), shared.uses.len()),
                (uses, 2),
                "{n} squares"
            );
            assert!(e.edge != e.shared && (edge.uses.len() == 1 || e.shared < e.edge));
            for &v in edge.vertices.iter().chain(&shared.vertices) {
                let [x, y, _] = rec.vertices[v as usize].point;
                assert!(x.abs().max(y.abs()) < 1e-9, "{n} squares: ({x}, {y})");
            }
        }
        for reach in [-1.0, f64::NAN, f64::INFINITY] {
            let refused = edges_on_shared_edges(&sewn, &order, reach).unwrap_err();
            assert_eq!(refused, Error::Argument, "{reach}");
        }
    }
}

/// A floor 40 x 40 and two walls on its sides at x 0 and y 0, each stopping 3 short of the corner:
/// one slot, 3 wide, with both walls short of it. Stopped at any poll the search answers
/// `Cancelled`, or the same slot where the poll stops nothing, and never that there is none.
#[test]
fn a_stopped_search_for_open_slots_is_a_stop() {
    all_fixes();
    let sheets = [
        square(0.0, 40.0),
        sheet(&[[3., 0., 0.], [40., 0., 0.], [40., 0., 20.], [3., 0., 20.]]),
        sheet(&[[0., 3., 0.], [0., 40., 0.], [0., 40., 20.], [0., 3., 20.]]),
    ];
    let refs: Vec<&Body> = sheets.iter().collect();
    let sewn = sew(&refs, 1e-6).unwrap().body;
    let (_, order) = sewn.to_record().unwrap();
    // Each sheet is one face, so any numbering tells them apart.
    let of = [Some(0), Some(1), Some(2)];
    let search = || open_slots(&sewn, &order, &of, 1e-6);
    let counted = CancelToken::after_polls(u64::MAX);
    let want = cancel::within(&counted, search).unwrap();
    assert_eq!(want.len(), 1, "{want:?}");
    assert!((want[0].gap - 3.0).abs() < 1e-6, "{want:?}");
    assert!(want[0].other_short.is_some(), "{want:?}");
    let polls = counted.polls().unwrap();
    let mut cancelled = 0;
    for n in 1..=polls {
        match cancel::within(&CancelToken::after_polls(n), search) {
            Err(Error::Cancelled) => cancelled += 1,
            Ok(found) => assert_eq!(found, want, "poll {n}"),
            Err(other) => panic!("poll {n} of {polls}: {other:?}"),
        }
    }
    assert!(cancelled >= 3, "{cancelled} of {polls} cancelled");
    for reach in [-1.0, f64::NAN, f64::INFINITY] {
        let refused = open_slots(&sewn, &order, &of, reach).unwrap_err();
        assert_eq!(refused, Error::Argument, "{reach}");
    }
}

/// A rectangle 30 high standing on the floor from `a` to `b`.
fn upright([a, b]: [[f64; 2]; 2], z: f64) -> Body {
    sheet(&[
        [a[0], a[1], z],
        [b[0], b[1], z],
        [b[0], b[1], z + 30.0],
        [a[0], a[1], z + 30.0],
    ])
}

/// The floor 100 x 60 in z = 0.
fn floor() -> Body {
    sheet(&[
        [0.0, 0.0, 0.0],
        [100.0, 0.0, 0.0],
        [100.0, 60.0, 0.0],
        [0.0, 60.0, 0.0],
    ])
}

/// The points of each line sheets stand on inside a face of `sheets`, from its end of lower x,
/// and the number of distinct faces the lines are on.
fn feet_of(sheets: &[&Body]) -> (Vec<Vec<[f64; 2]>>, usize) {
    let body = gather(sheets).unwrap();
    let (rec, order) = body.to_record().unwrap();
    let faces: Vec<usize> = (0..order.faces.len()).collect();
    let feet = foot_lines(&body, &order, &faces, 1e-6).unwrap();
    assert!(feet.unproved.is_empty(), "{feet:?}");
    let found = feet.lines;
    let faces: std::collections::BTreeSet<usize> = found.iter().map(|l| l.face).collect();
    let lines = found.iter().map(|l| {
        let at = |v: u32| {
            let [x, y, z] = rec.vertices[v as usize].point;
            assert!(z.abs() < 1e-9, "({x}, {y}, {z}) is off the floor");
            [x, y]
        };
        let mut points: Vec<[f64; 2]> = Vec::new();
        for &(e, forward) in &l.edges {
            let edge = &rec.edges[e];
            assert_eq!(edge.uses.len(), 1);
            assert!(edge.uses.iter().all(|u| u.face as usize != l.face));
            let [a, b] = edge.vertices;
            let (from, to) = if forward { (a, b) } else { (b, a) };
            match points.last() {
                Some(&last) => assert_eq!(last, at(from), "the edges run end to end"),
                None => points.push(at(from)),
            }
            points.push(at(to));
        }
        if points.first() > points.last() {
            points.reverse();
        }
        points
    });
    (lines.collect(), faces.len())
}

/// What stands on the floor in a case: its name, each wall's foot and height over the floor, and the
/// points of the lines listed.
type FootCase<'a> = (&'a str, &'a [([[f64; 2]; 2], f64)], Vec<Vec<[f64; 2]>>);

/// Walls on a floor 100 x 60 (#24356). The lines listed, all on the floor: the foot of a wall from
/// x 20 to 80 at y 30; of a wall across the whole floor; of two walls on both sides of the floor
/// over one line, once; of two walls round a corner, end to end; of three that meet at (80, 30),
/// first the two that go on straight, 80 long, then the third's 20; and of two walls apart, the
/// longer first. None is listed for a wall 1 above the floor, one along its side, one through it
/// whose foot is 10 below, or no wall.
#[test]
fn the_foot_of_a_wall_inside_a_floor_is_listed_once() {
    all_fixes();
    let f = floor();
    let main = [[20.0, 30.0], [80.0, 30.0]];
    let side = [[80.0, 30.0], [80.0, 50.0]];
    let on = [[80.0, 30.0], [100.0, 30.0]];
    let full = [[0.0, 30.0], [100.0, 30.0]];
    let short = [[20.0, 10.0], [50.0, 10.0]];
    let cases: [FootCase; 10] = [
        ("one", &[(main, 0.0)], vec![main.to_vec()]),
        ("across", &[(full, 0.0)], vec![full.to_vec()]),
        (
            "both sides",
            &[(main, 0.0), (main, -30.0)],
            vec![main.to_vec()],
        ),
        (
            "a corner",
            &[(main, 0.0), (side, 0.0)],
            vec![vec![main[0], main[1], side[1]]],
        ),
        (
            "three",
            &[(main, 0.0), (side, 0.0), (on, 0.0)],
            vec![vec![main[0], main[1], on[1]], side.to_vec()],
        ),
        (
            "apart",
            &[(short, 0.0), (main, 0.0)],
            vec![main.to_vec(), short.to_vec()],
        ),
        ("above", &[(main, 1.0)], vec![]),
        ("along a side", &[([[20.0, 0.0], [80.0, 0.0]], 0.0)], vec![]),
        ("through", &[(main, -10.0)], vec![]),
        ("none", &[], vec![]),
    ];
    for (what, walls, want) in cases {
        let walls: Vec<Body> = walls.iter().map(|&(ends, z)| upright(ends, z)).collect();
        let mut all = vec![&f];
        all.extend(&walls);
        let (lines, faces) = feet_of(&all);
        assert_eq!(faces, usize::from(!want.is_empty()), "{what}");
        assert_eq!(lines, want, "{what}");
    }
}

/// A floor 1 wide under a wall 2000 long is found wherever along the wall it is: between any of the
/// evenly spaced points of the wall's foot that are looked at too. A wall that ends 1 before the
/// floor, or runs along its side, has no line on it.
#[test]
fn a_narrow_floor_under_a_long_wall_is_found() {
    all_fixes();
    let strip = |x: f64| {
        sheet(&[
            [x, 0., 0.],
            [x + 1., 0., 0.],
            [x + 1., 60., 0.],
            [x, 60., 0.],
        ])
    };
    let line = [[-1000.0, 30.0], [1000.0, 30.0]];
    let wall = upright(line, 0.0);
    for x in [-999.5, -500.0, 0.0, 30.0, 62.0, 998.0] {
        assert_eq!(
            feet_of(&[&strip(x), &wall]).0,
            [line.to_vec()],
            "floor at {x}"
        );
    }
    let ends_before = upright([[-1000.0, 30.0], [29.0, 30.0]], 0.0);
    let beside = upright([[30.0, -1000.0], [30.0, 1000.0]], 0.0);
    for wall in [&ends_before, &beside] {
        assert_eq!(feet_of(&[&strip(30.0), wall]).0.len(), 0);
    }
}

/// The one cut that divides a floor along the foot of a wall, by how far it is carried on before the
/// foot and after it to the middle of a gap, `None` past the whole floor. On a U of legs 40 wide
/// with 20 between them, at y 40: a foot from x 10 to 30 needs its own leg cut, so the cut stops 20
/// on, at x 50; one that ends at 50, in the gap, 5 on, at 55; one from 10 to 90 stands on both
/// legs; and at y 10, through the U's own foot, there is no gap. A hole of 4 x 4 about (20, 40) lies
/// between a foot from 4 to 10 and the leg's side: the cut goes on past it, 40 on. The distance is
/// measured square to the sweep, however the cut leans; a sheet held to 5 above and below it leaves
/// a floor it leans away from by 1 in 1 before any side, and only the whole sweep is left.
///
/// A hole like a U, its arms at x 40 to 50 and 70 to 80, has a tongue of the floor between them. A
/// cut from a foot at x 10 to 30 to the floor's far side would cut the tongue off, where nothing
/// stands, and one that stops in an arm divides nothing. The foot of a square tube inside the floor
/// is a ring by itself.
#[test]
fn the_one_cut_that_divides_a_floor_along_a_foot_is_told_beforehand() {
    type Run = Option<f64>;
    all_fixes();
    let closed = |corners: &[[f64; 2]], z: f64| -> Vec<Curve> {
        let at = |[x, y]: [f64; 2]| [x, y, z];
        let next = corners.iter().cycle().skip(1);
        let ends = corners.iter().zip(next);
        ends.map(|(a, b)| Curve::Line {
            start: at(*a),
            end: at(*b),
        })
        .collect()
    };
    let with_hole = |outer: &[[f64; 2]], hole: &[[f64; 2]]| {
        let mut sides = closed(outer, 0.0);
        sides.extend(closed(hole, 0.0));
        planar_faces(&sides).unwrap()
    };
    let u = [
        [0., 0.],
        [100., 0.],
        [100., 60.],
        [60., 60.],
        [60., 20.],
        [40., 20.],
        [40., 60.],
        [0., 60.],
    ];
    let legs = planar_faces(&closed(&u, 0.0)).unwrap();
    let holed = with_hole(&u, &[[18., 38.], [22., 38.], [22., 42.], [18., 42.]]);
    let tongue = with_hole(
        &[[0., 0.], [100., 0.], [100., 60.], [0., 60.]],
        &[
            [40., 15.],
            [80., 15.],
            [80., 45.],
            [70., 45.],
            [70., 25.],
            [50., 25.],
            [50., 45.],
            [40., 45.],
        ],
    );
    let up = [0., 0., 1.];
    let cut = |floor: &Body, [from, to]: [f64; 2], y: f64, lean: f64, dir: [f64; 3], span| {
        let wall = upright([[from, y], [to, y]], 0.0);
        let body = gather(&[floor, &wall]).unwrap();
        let (rec, order) = body.to_record().unwrap();
        let faces: Vec<usize> = (0..order.faces.len()).collect();
        let feet = foot_lines(&body, &order, &faces, 1e-6).unwrap().lines;
        assert_eq!(feet.len(), 1, "{from} to {to} at {y}");
        // The line runs along the foot's edge, whichever way that was drawn.
        let (e, forward) = feet[0].edges[0];
        let first = rec.edges[e].vertices[usize::from(!forward)] as usize;
        let starts_at = rec.vertices[first].point[0];
        let end = |x: f64, way: f64| (Point3::new(x, y, 0.0), Vec3::new(way, 0.0, lean));
        let mut ends = [end(from, -1.0), end(to, 1.0)];
        let turned = (starts_at - to).abs() < 1e-9;
        if turned {
            ends.reverse();
        }
        match dividing_cut(&body, &order, &feet[0], ends, dir.into(), span, 1e-6).unwrap() {
            Cut::To([a, b]) if turned => Cut::To([b, a]),
            cut => cut,
        }
    };
    let told = |found: Cut, want: Option<[Run; 2]>, what: &str| {
        let near = |a: Run, b: Run| match (a, b) {
            (Some(a), Some(b)) => (a - b).abs() < 1e-9,
            (a, b) => a.is_none() && b.is_none(),
        };
        let same = match (found, want) {
            (Cut::To([a, b]), Some([c, d])) => near(a, c) && near(b, d),
            (cut, want) => cut == Cut::Nowhere && want.is_none(),
        };
        assert!(same, "{what}: {found:?} for {want:?}");
    };
    let plain = |floor: &Body, ends, y| cut(floor, ends, y, 0.0, up, None);
    let past = Some([None, None]);
    told(
        plain(&legs, [10., 30.], 40.),
        Some([None, Some(20.)]),
        "a leg",
    );
    told(
        plain(&legs, [70., 90.], 40.),
        Some([Some(20.), None]),
        "the other",
    );
    told(
        plain(&legs, [10., 50.], 40.),
        Some([None, Some(5.)]),
        "over the gap",
    );
    told(plain(&legs, [10., 90.], 40.), past, "both legs");
    told(plain(&legs, [10., 30.], 10.), past, "no gap");
    told(
        plain(&holed, [4., 10.], 40.),
        Some([None, Some(40.)]),
        "past a hole",
    );
    told(plain(&tongue, [10., 30.], 35.), None, "a tongue");
    let leaning = cut(&legs, [10., 30.], 40., 1.0, [0., 0., -2.], None);
    told(leaning, Some([None, Some(20.)]), "leaning");
    let held = cut(&legs, [10., 30.], 40., 1.0, up, Some([-5., 5.]));
    assert_eq!(held, Cut::Round, "held to one side");

    let ring = closed(&[[20., 20.], [40., 20.], [40., 40.], [20., 40.]], 0.0);
    let tube = extrude(&ring, up, 30.0, 0.0, DraftCorner::Curvature, false).unwrap();
    let body = gather(&[&floor(), &tube]).unwrap();
    let (_, order) = body.to_record().unwrap();
    let faces: Vec<usize> = (0..order.faces.len()).collect();
    let feet = foot_lines(&body, &order, &faces, 1e-6).unwrap().lines;
    assert_eq!((feet.len(), feet[0].edges.len()), (1, 4));
    let end = (Point3::new(20., 20., 0.), Vec3::new(-1., 0., 0.));
    let found = dividing_cut(&body, &order, &feet[0], [end; 2], up.into(), None, 1e-6);
    told(found.unwrap(), past, "a ring");

    // One face past the last, no sweep, a sweep and a distance that are no numbers.
    let beyond = FootLine {
        face: faces.len(),
        ..feet[0].clone()
    };
    for (line, dir, reach) in [
        (&beyond, up, 1e-6),
        (&feet[0], [0.0; 3], 1e-6),
        (&feet[0], [f64::NAN, 0., 1.], 1e-6),
        (&feet[0], up, f64::NAN),
    ] {
        let refused = dividing_cut(&body, &order, line, [end; 2], dir.into(), None, reach);
        assert_eq!(refused.unwrap_err(), Error::Argument, "{dir:?}, {reach}");
    }
    let refused = foot_lines(&body, &order, &[faces.len()], 1e-6);
    assert_eq!(refused.unwrap_err(), Error::Argument);
}

/// Two flat sheets that overlap in one plane, 20 x 20 at their corners, have sides inside each other
/// but neither stands on the other, so none is listed. A wall 1e-4 above the floor is on it for a
/// stitch at 1e-3 and not for one at 1e-5.
#[test]
fn a_sheet_along_a_floor_or_farther_than_the_stitch_reaches_has_no_foot() {
    all_fixes();
    let f = floor();
    let lapping = sheet(&[
        [80.0, 40.0, 0.0],
        [180.0, 40.0, 0.0],
        [180.0, 100.0, 0.0],
        [80.0, 100.0, 0.0],
    ]);
    assert_eq!(feet_of(&[&f, &lapping]).0.len(), 0);

    let body = gather(&[&f, &upright([[20.0, 30.0], [80.0, 30.0]], 1e-4)]).unwrap();
    let (_, order) = body.to_record().unwrap();
    for (reach, lines) in [(1e-3, 1), (1e-5, 0)] {
        assert_eq!(
            foot_lines(&body, &order, &[0, 1], reach)
                .unwrap()
                .lines
                .len(),
            lines,
            "{reach}"
        );
    }
}

/// The search refuses a distance that is none, and stopped at any poll it answers `Cancelled`, or
/// the same line where the poll stops nothing, and never that there is none.
#[test]
fn a_stopped_search_for_feet_is_a_stop() {
    all_fixes();
    let body = gather(&[&floor(), &upright([[20.0, 30.0], [80.0, 30.0]], 0.0)]).unwrap();
    let (_, order) = body.to_record().unwrap();
    for reach in [-1.0, f64::NAN, f64::INFINITY] {
        let refused = foot_lines(&body, &order, &[0, 1], reach).unwrap_err();
        assert_eq!(refused, Error::Argument, "{reach}");
    }
    let search = || foot_lines(&body, &order, &[0, 1], 1e-6);
    let counted = CancelToken::after_polls(u64::MAX);
    let want = cancel::within(&counted, search).unwrap();
    assert_eq!(want.lines.len(), 1, "{want:?}");
    let mut cancelled = 0;
    let polls = counted.polls().unwrap();
    for n in 1..=polls {
        match cancel::within(&CancelToken::after_polls(n), search) {
            Err(Error::Cancelled) => cancelled += 1,
            Ok(found) => assert_eq!(found, want, "poll {n}"),
            Err(other) => panic!("poll {n} of {polls}: {other:?}"),
        }
    }
    assert!(cancelled >= 1, "{cancelled} of {polls} cancelled");
}

/// Sheets on one line, sewn as the Sew command does and sharing ends: no edge has more than two
/// faces, and each further one or two sheets have an edge of their own.
///
/// `n` unit squares on the z axis are one shell on the axis' two vertices either way, since every
/// vertex there is on a free edge: n faces, an edge there for each two squares (and one for an odd
/// one) and three more a square, two vertices more a square.
///
/// The floor's two halves are sewn first, along y 30 with vertices at x 20 and 80, which are then
/// on no free edge. A wall on that part of the line is a second shell, on 4 vertices of its own
/// beside the floor's 8; sharing ends, 2 of them are the floor's and all is one shell. The edges are
/// the floor's 6 outer ones and 3 on the line, and the wall's 4. A second wall below adds 3 edges
/// and 2 vertices, its upper edge being the first one's foot.
#[test]
fn any_number_of_sheets_on_one_line_share_its_ends() {
    all_fixes();
    let sewn_both_ways =
        |refs: &[&Body], apart: ([usize; 3], usize), sharing: ([usize; 3], usize)| {
            for (share, want) in [(false, apart), (true, sharing)] {
                let body = gather(refs).unwrap();
                let (sewn, closed) = if share {
                    stitch_sharing_ends(body, 1e-6).unwrap()
                } else {
                    stitch_at_requested_tolerance(body, 1e-6).unwrap()
                };
                let what = format!("{} bodies, sharing {share}", refs.len());
                assert!(!closed, "{what}");
                let (rec, _) = sewn.to_record().unwrap();
                assert_eq!((sewn.counts().unwrap(), rec.shells.len()), want, "{what}");
                let uses: Vec<usize> = rec.edges.iter().map(|e| e.uses.len()).collect();
                assert!(uses.into_iter().all(|n| n == 1 || n == 2), "{what}");
            }
        };
    let out = |x: f64, y: f64| sheet(&[[0.0; 3], [x, y, 0.0], [x, y, 1.0], [0.0, 0.0, 1.0]]);
    let squares = [
        out(1.0, 0.0),
        out(0.0, 1.0),
        out(-1.0, 0.0),
        out(0.0, -1.0),
        out(0.6, 0.8),
    ];
    for n in 2..=5 {
        let refs: Vec<&Body> = squares.iter().take(n).collect();
        let want = ([n, 3 * n + n.div_ceil(2), 2 * n + 2], 1);
        sewn_both_ways(&refs, want, want);
    }

    let half = |y: f64| {
        let line = [0.0, 20.0, 80.0, 100.0].map(|x| [x, 30.0, 0.0]);
        let far = [[100.0, y, 0.0], [0.0, y, 0.0]];
        sheet(&[line.as_slice(), far.as_slice()].concat())
    };
    let floor = sew(&[&half(0.0), &half(60.0)], 1e-6).unwrap().body;
    assert_eq!(floor.counts().unwrap(), [2, 9, 8]);
    let ends = [[20.0, 30.0], [80.0, 30.0]];
    let (wall, below) = (upright(ends, 0.0), upright(ends, -30.0));
    sewn_both_ways(&[&floor, &wall], ([3, 13, 12], 2), ([3, 13, 10], 1));
    sewn_both_ways(&[&floor, &wall, &below], ([4, 16, 14], 2), ([4, 16, 12], 1));
}

/// A floor 40 x 40 and a wall 20 high on its side y 0, whose foot runs on 10 past either end, with a
/// corner where the floor ends: two edges run on past the floor, from the middle of the joint
/// (20, 0, 0). The joint runs through neither sheet, being a side of the floor and of the wall; it
/// runs through a floor that goes on behind it. A second wall that fills what the first leaves at
/// one end leaves the other. A wall that ends where the floor does has none.
#[test]
fn the_edges_that_run_on_past_a_joint_are_listed() {
    all_fixes();
    let floor = square(0.0, 40.0);
    let wide: Vec<[f64; 3]> = [
        [-10., 0.],
        [0., 0.],
        [40., 0.],
        [50., 0.],
        [50., 20.],
        [-10., 20.],
    ]
    .iter()
    .map(|&[x, z]| [x, 0., z])
    .collect();
    let wide = sheet(&wide);
    let same = sheet(&[[0., 0., 0.], [40., 0., 0.], [40., 0., 20.], [0., 0., 20.]]);
    let under = sheet(&[
        [40., 0., 0.],
        [50., 0., 0.],
        [50., 0., -20.],
        [40., 0., -20.],
    ]);
    for (sheets, xs) in [
        (vec![&floor, &wide], vec![-5.0, 45.0]),
        (vec![&wide, &floor], vec![-5.0, 45.0]),
        (vec![&floor, &wide, &under], vec![-5.0]),
        (vec![&floor, &same], vec![]),
    ] {
        let sewn = sew(&sheets, 1e-6).unwrap().body;
        let (_, order) = sewn.to_record().unwrap();
        let of: Vec<Option<usize>> = (0..sheets.len()).map(Some).collect();
        let slots = open_slots(&sewn, &order, &of, 1e-6).unwrap();
        assert!(slots.is_empty(), "{xs:?}: {slots:?}");
        let found = overhangs(&sewn, &order, &of, &slots, 1e-6).unwrap();
        let mut at: Vec<f64> = found.iter().map(|o| o.at.x).collect();
        at.sort_by(f64::total_cmp);
        assert_eq!(at.len(), xs.len(), "{xs:?}: {found:?}");
        assert!(at.iter().zip(&xs).all(|(a, b)| (a - b).abs() < 1e-9));
        for o in &found {
            assert!((o.joint.x - 20.0).abs() < 1e-9 && o.joint.z.abs() < 1e-9);
            for (whole, through) in [(&floor, false), (&wide, false)] {
                assert_eq!(runs_through(whole, o.joint, 1e-6).unwrap(), Some(through));
            }
            let behind = sheet(&[
                [0., -30., 0.],
                [40., -30., 0.],
                [40., 40., 0.],
                [0., 40., 0.],
            ]);
            assert_eq!(runs_through(&behind, o.joint, 1e-6).unwrap(), Some(true));
            assert_eq!(runs_through(&same, o.at, 1e-6).unwrap(), Some(false));
        }
    }
    let sewn = sew(&[&floor, &wide], 1e-6).unwrap().body;
    let (_, order) = sewn.to_record().unwrap();
    let of = [Some(0), Some(1)];
    let search = || overhangs(&sewn, &order, &of, &[], 1e-6);
    let counted = CancelToken::after_polls(u64::MAX);
    let want = cancel::within(&counted, search).unwrap();
    assert_eq!(want.len(), 2);
    for n in 1..=counted.polls().unwrap() {
        match cancel::within(&CancelToken::after_polls(n), search) {
            Err(Error::Cancelled) => {}
            Ok(found) => assert_eq!(found, want, "poll {n}"),
            Err(other) => panic!("poll {n}: {other:?}"),
        }
    }
    for reach in [-1.0, f64::NAN, f64::INFINITY] {
        let refused = overhangs(&sewn, &order, &of, &[], reach).unwrap_err();
        assert_eq!(refused, Error::Argument, "{reach}");
        let refused = runs_through(&floor, want[0].joint, reach).unwrap_err();
        assert_eq!(refused, Error::Argument, "{reach}");
    }
}

/// The flat sheet inside `sides`, given in the plane of x and y, or of x and z where `upright`: a line
/// from a point to a point, or an arc about a centre from an angle to an angle, counter-clockwise.
fn outlined(upright: bool, sides: &[Side]) -> Body {
    let at = |[a, b]: [f64; 2]| {
        if upright {
            [a, 0.0, b]
        } else {
            [a, b, 0.0]
        }
    };
    let curves: Vec<Curve> = sides
        .iter()
        .map(|side| match *side {
            Side::Line(a, b) => Curve::Line {
                start: at(a),
                end: at(b),
            },
            Side::Arc(center, radius, [start, end]) => Curve::Arc {
                center: at(center),
                axis: if upright {
                    [0.0, -1.0, 0.0]
                } else {
                    [0.0, 0.0, 1.0]
                },
                reference: [1.0, 0.0, 0.0],
                radius,
                start,
                end,
            },
        })
        .collect();
    planar_faces(&curves).unwrap()
}

/// A side of a sheet ([`outlined`]).
#[derive(Clone, Copy)]
enum Side {
    Line([f64; 2], [f64; 2]),
    Arc([f64; 2], f64, [f64; 2]),
}

/// Sheets whose outlines curve, joined on a line from x 0 to 40 at y 0, z 0. An outline that leads
/// round its sheet to the joint's other end is no opening, and one that comes back farther along
/// the line is.
///
/// - A wall whose foot reaches 5 past a square floor either way and then goes round corners of
///   radius 5: both ends of the foot, middles -2.5 and 42.5.
/// - A round wall about (20, 48) of radius 52 = sqrt(20^2 + 48^2), so that its foot is as wide as
///   the floor. It bulges past the floor on both sides, and is told of at the joint's ends.
/// - A floor of radius sqrt(20^2 + 50^2) about (20, 50), whose rim parts from the line by the angle
///   of tangent 20 / 50, 21.8 degrees, under a wall that reaches 40 past it: the wall runs on, at
///   -20 and 60, and the rim doesn't. Under a wall as wide as the joint it is the rim that runs on.
/// - A wall with an arched opening in its foot from x 15 to 25, over a notch of the floor there. The
///   arch leaves the foot at 30 degrees: radius 10 about (20, -10 cos 30).
#[test]
#[allow(clippy::disallowed_methods)] // the outlines' closed forms, not ops computing geometry
fn an_outline_that_leads_round_a_sheet_is_no_opening() {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, PI, TAU};
    // Which sheet runs on past which, and where along x it is told of: all of the places, or some.
    type Told<'a> = (usize, usize, &'a [f64], bool);
    all_fixes();
    let line = Side::Line;
    let floor = square(0.0, 40.0);
    let quarter = |c: [f64; 2], n: f64| Side::Arc(c, 5.0, [(n - 1.0) * FRAC_PI_2, n * FRAC_PI_2]);
    let rounded = outlined(
        true,
        &[
            line([-5., 0.], [0., 0.]),
            line([0., 0.], [40., 0.]),
            line([40., 0.], [45., 0.]),
            quarter([45., 5.], 0.0),
            line([50., 5.], [50., 15.]),
            quarter([45., 15.], 1.0),
            line([45., 20.], [-5., 20.]),
            quarter([-5., 15.], 2.0),
            line([-10., 15.], [-10., 5.]),
            quarter([-5., 5.], 3.0),
        ],
    );
    // From (40, 0) round over the top to (0, 0), about (20, `up`).
    let round = |upright: bool, up: f64| {
        let radius = (400.0 + up * up).sqrt();
        let half = solidcore::math::det::atan(20.0 / up);
        let ends = [half - FRAC_PI_2, TAU - half - FRAC_PI_2];
        let foot = line([0., 0.], [40., 0.]);
        outlined(upright, &[foot, Side::Arc([20., up], radius, ends)])
    };
    let wall = |x0: f64, x1: f64| {
        let mut sides = vec![line([0., 0.], [40., 0.])];
        if x0 < 0.0 {
            sides.insert(0, line([x0, 0.], [0., 0.]));
            sides.push(line([40., 0.], [x1, 0.]));
        }
        sides.extend([
            line([x1, 0.], [x1, 20.]),
            line([x1, 20.], [x0, 20.]),
            line([x0, 20.], [x0, 0.]),
        ]);
        outlined(true, &sides)
    };
    let arched = outlined(
        true,
        &[
            line([0., 0.], [15., 0.]),
            Side::Arc([20., -(75.0_f64.sqrt())], 10.0, [FRAC_PI_3, PI - FRAC_PI_3]),
            line([25., 0.], [40., 0.]),
            line([40., 0.], [40., 20.]),
            line([40., 20.], [0., 20.]),
            line([0., 20.], [0., 0.]),
        ],
    );
    let notched = sheet(&[
        [0., 0., 0.],
        [15., 0., 0.],
        [15., 3., 0.],
        [25., 3., 0.],
        [25., 0., 0.],
        [40., 0., 0.],
        [40., 40., 0.],
        [0., 40., 0.],
    ]);
    let cases: [(&str, [&Body; 2], Option<Told>); 5] = [
        (
            "rounded corners",
            [&floor, &rounded],
            Some((1, 0, &[-2.5, 42.5], true)),
        ),
        (
            "a round wall",
            [&floor, &round(true, 48.0)],
            Some((1, 0, &[0., 40.], false)),
        ),
        (
            "past a round floor",
            [&round(false, 50.0), &wall(-40., 80.)],
            Some((1, 0, &[-20., 60.], true)),
        ),
        (
            "on a round floor",
            [&round(false, 50.0), &wall(0., 40.)],
            Some((0, 1, &[0., 40.], false)),
        ),
        ("an arch", [&notched, &arched], None),
    ];
    // The floor, sheet 0 of every case, lies in z = 0 and the wall, sheet 1, stands on it.
    let sheet_of = |face: &solidcore_record::brep::Face| {
        let surface = ExactSurface::new(&face.surface).unwrap();
        let [us, vs] = face.domain;
        let mut corners = us.iter().flat_map(|&u| vs.iter().map(move |&v| [u, v]));
        usize::from(!corners.all(|at| surface.point(at).unwrap().z.abs() < 1e-9))
    };
    for (what, sheets, told) in cases {
        for turned in [false, true] {
            let mut both = sheets;
            if turned {
                both.reverse();
            }
            let sewn = sew(&both, 1e-6).unwrap().body;
            let (rec, order) = sewn.to_record().unwrap();
            // The record numbers its faces along a walk of its own, not in the order they were sewn.
            let of: Vec<usize> = rec.faces.iter().map(sheet_of).collect();
            assert!(of == [0, 1] || of == [1, 0], "{what}: {of:?}");
            let of: Vec<Option<usize>> = of.into_iter().map(Some).collect();
            let found = overhangs(&sewn, &order, &of, &[], 1e-6).unwrap();
            let Some((past, base, xs, all)) = told else {
                assert!(found.is_empty(), "{what}: {found:?}");
                continue;
            };
            assert!(!found.is_empty() && found.len() <= 2, "{what}: {found:?}");
            let mut at: Vec<f64> = found.iter().map(|o| o.at.x).collect();
            at.sort_by(f64::total_cmp);
            at.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            let near = |x: &f64| xs.iter().any(|want| (x - want).abs() < 1e-6);
            assert!(at.iter().all(near), "{what}: {found:?}");
            assert!(!all || at.len() == xs.len(), "{what}: {found:?}");
            for o in &found {
                let pair = (of[o.face], of[o.past]);
                assert_eq!(pair, (Some(past), Some(base)), "{what}: {o:?}");
                assert!(o.at.y.abs() < 1e-6 && o.at.z.abs() < 1e-6, "{what}: {o:?}");
                assert!((o.joint.x - 20.0).abs() < 1e-6, "{what}: {o:?}");
            }
        }
    }
}

/// Entity tolerances describe uncertainty, not permission to close a wider gap.
#[test]
fn a_lifted_cube_lid_sews_only_within_the_requested_tolerance() {
    all_fixes();
    for gap in [1e-5, 2e-5, 5e-5] {
        let (o, t, z) = (0.0, 1.0, 1.0 + gap);
        let faces = [
            sheet(&[[o, o, o], [o, t, o], [t, t, o], [t, o, o]]),
            sheet(&[[o, o, z], [t, o, z], [t, t, z], [o, t, z]]),
            sheet(&[[o, o, o], [t, o, o], [t, o, t], [o, o, t]]),
            sheet(&[[o, t, o], [o, t, t], [t, t, t], [t, t, o]]),
            sheet(&[[o, o, o], [o, o, t], [o, t, t], [o, t, o]]),
            sheet(&[[t, o, o], [t, t, o], [t, t, t], [t, o, t]]),
        ];
        let refs: Vec<&Body> = faces.iter().collect();
        for tolerance in [1e-4, 1e-6, 1e-9] {
            let gathered = gather(&refs).unwrap();
            let (body, closed) = stitch_at_requested_tolerance(gathered, tolerance).unwrap();
            let sewn = solidcore_ops::stitch::Sewn {
                open_edges: open_edges(&body).unwrap(),
                body,
                closed,
            };
            let joins = gap < tolerance;
            assert_eq!(sewn.closed, joins, "gap {gap}, tolerance {tolerance}");
            assert_eq!(sewn.open_edges.len(), if joins { 0 } else { 8 });
            assert_eq!(
                sewn.body.counts().unwrap(),
                if joins { [6, 12, 8] } else { [6, 16, 12] },
                "gap {gap}, tolerance {tolerance}"
            );
        }
    }
}

/// Squares of side 10 with a gap of 0.5 between them: a tolerance a fifth of the gap sews
/// nothing; one twice the gap, a tenth of the side, sews the two edges across the gap into one.
#[test]
fn sheets_half_apart_sew_only_at_a_tolerance_past_the_gap() {
    all_fixes();
    let (side, gap) = (10.0, 0.5);
    let (a, b) = (square(0.0, side), square(side + gap, side));
    let apart = sew(&[&a, &b], gap / 5.0).unwrap();
    assert!(!apart.closed);
    assert_eq!(apart.body.counts().unwrap()[..2], [2, 8]);
    assert_eq!(apart.open_edges, (0..8).collect::<Vec<_>>());
    assert_eq!(apart.open_edges, record_edges(&apart.body, 0.0, 0.0).0);
    let joined = sew(&[&a, &b], 2.0 * gap).unwrap();
    assert!(!joined.closed);
    assert_eq!(joined.body.counts().unwrap()[..2], [2, 7]);
    let (one_use, across) = record_edges(&joined.body, side, side + gap);
    assert_eq!(joined.open_edges.len(), 6);
    assert_eq!(joined.open_edges, one_use);
    assert_eq!(across.len(), 1);
    assert!(across.iter().all(|e| !joined.open_edges.contains(e)));
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(sew(&[&a, &b], t).unwrap_err(), Error::Argument, "{t}");
    }
}

/// A square tube capped at both ends by a union of the three sheets arrives closed but with
/// no material; stitched, the space it encloses is the solid, as for the box from `make_box`.
#[test]
fn a_tube_closed_by_a_union_of_caps_stitches_to_a_solid() {
    all_fixes();
    let at = |z: f64| -> Vec<Curve> {
        let p = [[0.0, 0.0, z], [1.0, 0.0, z], [1.0, 1.0, z], [0.0, 1.0, z]];
        (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect()
    };
    let tube = extrude(
        &at(0.0),
        [0.0, 0.0, 1.0],
        1.0,
        0.0,
        DraftCorner::Curvature,
        false,
    )
    .unwrap();
    let caps = [
        planar_faces(&at(0.0)).unwrap(),
        planar_faces(&at(1.0)).unwrap(),
    ];
    let [bottom, top] = caps;
    let merged = union_all(vec![tube, bottom, top]).unwrap();
    let (s, closed) = stitch(merged, 1e-6).unwrap();
    assert!(closed);
    assert_eq!(s.counts().unwrap(), [6, 12, 8]);
    let v = s.volume(1e-6).unwrap();
    assert!(v > 0.0 && (v - 1.0).abs() < 1e-9, "{v}");
    let made = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    assert!((made.volume(1e-6).unwrap() - v).abs() < 1e-9);
}

/// Sheets sewn across a gap near the stitch tolerance (#17295: `surface.stitch` at 0.05 and
/// 0.1), a body at the default tolerance of 1e-5 (a limit of 0.01): the seam edge carries about
/// the gap, which is past 1000 times the body's tolerance, and the check refused it (`SmBrep`
/// Test #59, "Edge tolerance relative to brep tolerance"). The sewn body's tolerance is raised
/// to cover its widest edge's, and the check, as a stitch is held to it, finds the body valid.
#[test]
fn sheets_sewn_across_a_wide_gap_pass_the_check_on_their_edge_tolerances() {
    all_fixes();
    let side = 2.0;
    for tol in [0.02, 0.05, 0.1] {
        let gap = 0.95 * tol;
        let (a, b) = (square(0.0, side), square(side + gap, side));
        let sewn = sew(&[&a, &b], tol).unwrap();
        assert_eq!(sewn.body.counts().unwrap()[..2], [2, 7], "tolerance {tol}");
        let check = sewn
            .body
            .check_scoped(
                solidcore_ops::check::CheckLevel::All,
                solidcore_ops::check::ValidityScope::Stitched,
            )
            .unwrap();
        assert!(check.is_valid(), "tolerance {tol}: {check}");
        let (before, after) = (a.tolerance().unwrap(), sewn.body.tolerance().unwrap());
        if tol > 0.04 {
            assert!(after > before, "tolerance {tol}: {before} -> {after}");
        } else {
            assert!(after >= before, "tolerance {tol}: {before} -> {after}");
        }
    }
}

/// The unit square [x0, x0 + 1] x [0, 1] in z = 0 as the plane trimmed by its model-space sides
/// (`trim_surface_with_3d_curves`), a sheet whose tolerance is that call's 0.01.
fn trimmed_square(x0: f64) -> Body {
    use solidcore::curve::curve::Curve as KernelCurve;
    use solidcore::curve::line::Line;
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::geom::vector2d::Vec2;
    use solidcore::surface::plane::Plane;
    use solidcore::surface::surface::Surface;
    let mut k = solidcore::Kernel::default();
    let domain = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
    let plane = Plane::new(
        Point3::new(0.0, 0.0, 0.0),
        Vec3::X,
        Vec3::Y,
        Vec2::new(1.0, 1.0),
        &domain,
    );
    let corners = [[x0, 0.0], [x0 + 1.0, 0.0], [x0 + 1.0, 1.0], [x0, 1.0]];
    let unit = Extent1d::from_min_max(0.0, 1.0);
    let at = |c: [f64; 2]| Point3::new(c[0], c[1], 0.0);
    let next = corners.iter().cycle().skip(1);
    let sides = corners
        .iter()
        .zip(next)
        .map(|(&from, &to)| {
            let line = Line::create_line_segment(3, at(from), at(to), Some(&unit));
            KernelCurve::from(line.unwrap())
        })
        .collect();
    let brep = solidcore::primitive::api_trim_ops::trim_surface_with_3d_curves(
        &mut k,
        Surface::from(plane),
        &[4],
        sides,
    )
    .unwrap();
    Body::from_kernel(brep)
}

/// #31023: a modelled unit square (tolerance 1e-5) and a trimmed one beside it (0.01) sew into
/// the same body, with the same face, edge and vertex tolerances, whichever comes first, and it
/// passes the check. With the trimmed sheet first the sewn body took its 0.01, which left the
/// modelled square's items far under it, and the check refused them (`SmBrep` Tests #6, #60,
/// #83).
#[test]
fn a_tight_and_a_loose_sheet_sew_the_same_in_either_order() {
    all_fixes();
    let (tight, loose) = (square(0.0, 1.0), trimmed_square(1.0));
    assert!(tight.tolerance().unwrap() < loose.tolerance().unwrap());
    // The sewn body's tolerance, and its faces', edges' and vertices' in order of size.
    let tolerances_of = |b: &Body| {
        let g = b.lock();
        let mut items: Vec<f64> = g.faces().iter().map(|(_, f)| f.tolerance).collect();
        items.extend(g.edges().iter().map(|(_, e)| e.tolerance));
        items.extend(g.vertices().iter().map(|(_, v)| v.tolerance));
        items.sort_by(f64::total_cmp);
        (g.tolerance(), items)
    };
    let mut tolerances = Vec::new();
    for (order, bodies) in [
        ("modelled first", [&tight, &loose]),
        ("trimmed first", [&loose, &tight]),
    ] {
        let sewn = sew(&bodies, 1e-6).unwrap();
        assert_eq!(sewn.body.counts().unwrap(), [2, 7, 6], "{order}");
        let check = sewn
            .body
            .check(solidcore_ops::check::CheckLevel::All)
            .unwrap();
        assert!(check.is_valid(), "{order}: {check}");
        tolerances.push(tolerances_of(&sewn.body));
    }
    assert_eq!(tolerances[0], tolerances[1]);
    assert!(tolerances[0].0 < 1e-4, "{tolerances:?}");
}
