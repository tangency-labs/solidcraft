//! Stitch and merge on solids and sheets.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test

use solidcore::{Point3, Vec3};
use solidcore_ops::boolean::union_all;
use solidcore_ops::cancel::{self, CancelToken};
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_ops::stitch::{
    dividing_cut, edges_on_shared_edges, foot_lines, gather, open_edges, open_slots, overhangs,
    runs_through, sew, stitch, stitch_at_requested_tolerance, stitch_sharing_ends, stitch_sheets,
    stitch_sheets_sharing_ends, Cut, FootLine,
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
                    stitch_sharing_ends(body, 1e-6, true).unwrap()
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

/// A wall over x -10 to 10 on a floor with a side along x -10 to 0 and another that leaves the corner
/// (0, 0, 0) within 37 degrees of it: both lie behind the wall's foot past the corner, and only the
/// first is where the two are joined. The foot past the corner is told whichever of the floor's sides
/// comes first in the sewn body.
#[test]
fn an_edge_past_a_joint_is_listed_beside_a_side_that_leaves_the_same_way() {
    all_fixes();
    let corners = [[0., 0., 0.], [-8., 6., 0.], [-10., 0., 0.]];
    let wall = sheet(&[
        [-10., 0., 0.],
        [0., 0., 0.],
        [10., 0., 0.],
        [10., 0., 10.],
        [-10., 0., 10.],
    ]);
    for start in 0..3 {
        for step in [1, 2] {
            let floor = sheet(&[0, 1, 2].map(|i| corners[(start + i * step) % 3]));
            for sheets in [[&floor, &wall], [&wall, &floor]] {
                let sewn = sew(&sheets, 1e-6).unwrap().body;
                let (_, order) = sewn.to_record().unwrap();
                let of = [Some(0), Some(1)];
                let found = overhangs(&sewn, &order, &of, &[], 1e-6).unwrap();
                let [one] = found.as_slice() else {
                    panic!("{start}, {step}: {found:?}");
                };
                assert!((one.at.x - 5.0).abs() < 1e-9 && one.at.z.abs() < 1e-9);
                assert!((one.joint.x + 5.0).abs() < 1e-9 && one.joint.y.abs() < 1e-9);
            }
        }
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

/// The four sheets of #38412 by name, each 50 long: the floors A (x -50..0) and `b` (x 0..50),
/// both y -50..0, the wall W1 on A's edge y = 0 and the wall W2 on the floors' seam x = 0, both
/// 20 tall.
fn floors_and_walls(b: Body) -> [(&'static str, Body); 4] {
    let l = 50.0;
    [
        (
            "A",
            sheet(&[[-l, -l, 0.], [0., -l, 0.], [0.; 3], [-l, 0., 0.]]),
        ),
        ("B", b),
        (
            "W1",
            sheet(&[[-l, 0., 0.], [0.; 3], [0., 0., 20.], [-l, 0., 20.]]),
        ),
        (
            "W2",
            sheet(&[[0., -l, 0.], [0.; 3], [0., 0., 20.], [0., -l, 20.]]),
        ),
    ]
}

/// The flat floor B of [`floors_and_walls`], in A's plane.
fn flat_floor() -> Body {
    sheet(&[[0., -50., 0.], [50., -50., 0.], [50., 0., 0.], [0., 0., 0.]])
}

/// What a sewing of [`floors_and_walls`] made: the pairs of sheets that share an edge, and
/// whether the floors A and B face up.
#[derive(Debug, PartialEq)]
struct Sewing {
    joined: Vec<[&'static str; 2]>,
    up: [bool; 2],
}

/// [`Sewing`] of `body`, from its record: a face is the sheet its corners' mean lies on, and its
/// side the way its boundary turns (the z of the boundary's area vector), turned over where its
/// shell uses it backward.
#[allow(clippy::indexing_slicing)]
fn sewing(body: &Body) -> Sewing {
    use solidcore_record::brep::{Loop, Shell};
    let (rec, _) = body.to_record().unwrap();
    let mut up = [None, None];
    let mut names = Vec::new();
    for (i, face) in rec.faces.iter().enumerate() {
        let edges = match &face.loops[0] {
            Loop::Edges { edges } => edges.as_slice(),
            Loop::Vertex { .. } => &[],
        };
        let corners: Vec<[f64; 3]> = edges
            .iter()
            .map(|e| {
                let start = rec.edges[e.edge as usize].vertices[usize::from(!e.forward)];
                rec.vertices[start as usize].point
            })
            .collect();
        assert_eq!(corners.len(), 4, "each sheet has four sides");
        let mean = |axis: usize| corners.iter().map(|c| c[axis]).sum::<f64>() / 4.0;
        let name = match (mean(0), mean(1)) {
            (x, _) if x > 1.0 => "B",
            (x, y) if x < -1.0 && y < -1.0 => "A",
            (x, _) if x < -1.0 => "W1",
            _ => "W2",
        };
        names.push(name);
        let next = corners.iter().cycle().skip(1);
        let turn: f64 = corners
            .iter()
            .zip(next)
            .map(|(p, q)| p[0] * q[1] - p[1] * q[0])
            .sum();
        let forward = rec.shells.iter().find_map(|s| match s {
            Shell::Faces { faces, .. } => faces
                .iter()
                .find(|f| f.face as usize == i)
                .map(|f| f.forward),
            _ => None,
        });
        let side = Some((turn > 0.0) == forward.unwrap());
        match name {
            "A" => up[0] = side,
            "B" => up[1] = side,
            _ => {}
        }
    }
    let mut joined: Vec<[&str; 2]> = rec
        .edges
        .iter()
        .filter(|e| e.uses.len() == 2)
        .map(|e| {
            let mut pair = [0, 1].map(|i| names[e.uses[i].face as usize]);
            pair.sort_unstable();
            pair
        })
        .collect();
    joined.sort_unstable();
    Sewing {
        joined,
        up: up.map(Option::unwrap),
    }
}

/// #38412: the floors A and B run on into each other across the seam x = 0 that W2 stands on, and
/// W1 stands on A alone. Three sheets end on the seam and an edge joins two, so the order the
/// four are given in settles which: each of the three is the one left beside in a third of the
/// 24 orders. Joined to W2 alone, B faces what W1 and W2 make of it: A up has W1 facing -y (into
/// the corner they make), W1 that way has W2 facing -x, and W2 that way has B, on its other side,
/// facing down. Those 8 orders are sewn again with A and B joined, and W2 on W1 only; the other
/// 16, the 8 with A and W2 joined among them, come out as [`stitch`] makes them, record for
/// record (its faces and edges in their order). Four sheets of four edges with three joined: 13
/// edges, 10 of them open.
#[test]
fn floors_on_both_sides_of_a_wall_face_one_way_in_every_order() {
    all_fixes();
    let sheets = floors_and_walls(flat_floor());
    let (mut apart, mut on_a) = (0, 0);
    for code in 0..256_usize {
        let order = [code / 64, code / 16 % 4, code / 4 % 4, code % 4];
        if (0..4).any(|i| !order.contains(&i)) {
            continue;
        }
        let picked = order.map(|i| &sheets[i].1);
        let names = order.map(|i| sheets[i].0);
        let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
        let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
        assert!(!closed, "{names:?}");
        let (was, now) = (sewing(&plain), sewing(&made));
        assert_eq!(now.up[0], now.up[1], "{names:?}: {now:?}, was {was:?}");
        if was.up[0] == was.up[1] {
            let (was, now) = (plain.to_record().unwrap().0, made.to_record().unwrap().0);
            assert_eq!(now, was, "{names:?}: unchanged");
        } else {
            apart += 1;
            let joined = vec![["A", "W1"], ["B", "W2"], ["W1", "W2"]];
            assert_eq!(was.joined, joined, "{names:?}");
            let joined = vec![["A", "B"], ["A", "W1"], ["W1", "W2"]];
            assert_eq!(now.joined, joined, "{names:?}");
        }
        on_a += usize::from(now.joined.contains(&["A", "W2"]));
        assert_eq!(made.counts().unwrap()[..2], [4, 13], "{names:?}");
        assert_eq!(open_edges(&made).unwrap().len(), 10, "{names:?}");
        let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{names:?}: {check}");
        // the Sew command's own call joins the same sheets
        let gathered = gather(&picked).unwrap();
        let (asked, _) =
            solidcore_ops::stitch::stitch_sheets_at_requested_tolerance(gathered, 1e-6).unwrap();
        assert_eq!(sewing(&asked), now, "{names:?}");
        // and without joining them it sews as `stitch` does
        let gathered = gather(&picked).unwrap();
        let (asked, _) = stitch_at_requested_tolerance(gathered, 1e-6).unwrap();
        assert_eq!(sewing(&asked), was, "{names:?}");
    }
    assert_eq!((apart, on_a), (8, 8));
}

/// A solid box of side 20 apart from [`floors_and_walls`], at x 100..120.
fn box_beside() -> Body {
    make_box([100., 0., 0.], [20., 20., 20.]).unwrap()
}

/// [`Sewing`] of the floors in a body with boxes at x >= 100. A box face is left unnamed,
/// so its joins cannot be mistaken for the floors' joins. The area-vector and shell-use
/// calculation is the same as in [`sewing`].
#[allow(clippy::indexing_slicing)]
fn sewing_beside_boxes(body: &Body) -> Sewing {
    use solidcore_record::brep::{Loop, Shell};
    let (rec, _) = body.to_record().unwrap();
    let mut up = [None, None];
    let mut names = Vec::new();
    for (i, face) in rec.faces.iter().enumerate() {
        let edges = if let Loop::Edges { edges } = &face.loops[0] {
            edges.as_slice()
        } else {
            &[]
        };
        let corners: Vec<[f64; 3]> = edges
            .iter()
            .map(|e| {
                let start = rec.edges[e.edge as usize].vertices[usize::from(!e.forward)];
                rec.vertices[start as usize].point
            })
            .collect();
        assert_eq!(corners.len(), 4, "each face has four sides");
        let mean = |axis: usize| corners.iter().map(|c| c[axis]).sum::<f64>() / 4.0;
        if mean(0) >= 100.0 {
            names.push(None);
            continue;
        }
        let name = match (mean(0), mean(1)) {
            (x, _) if x > 1.0 => "B",
            (x, y) if x < -1.0 && y < -1.0 => "A",
            (x, _) if x < -1.0 => "W1",
            _ => "W2",
        };
        names.push(Some(name));
        let turn: f64 = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(p, q)| p[0] * q[1] - p[1] * q[0])
            .sum();
        let forward = rec
            .shells
            .iter()
            .find_map(|s| {
                if let Shell::Faces { faces, .. } = s {
                    faces
                        .iter()
                        .find(|f| f.face as usize == i)
                        .map(|f| f.forward)
                } else {
                    None
                }
            })
            .unwrap();
        let side = Some((turn > 0.0) == forward);
        match name {
            "A" => up[0] = side,
            "B" => up[1] = side,
            _ => {}
        }
    }
    let mut joined: Vec<[&str; 2]> = rec
        .edges
        .iter()
        .filter(|e| e.uses.len() == 2)
        .filter_map(|e| {
            let mut pair = [
                names[e.uses[0].face as usize]?,
                names[e.uses[1].face as usize]?,
            ];
            pair.sort_unstable();
            Some(pair)
        })
        .collect();
    joined.sort_unstable();
    Sewing {
        joined,
        up: up.map(Option::unwrap),
    }
}

/// Each bounded region's void flag and number of boundary faces, independent of region ids.
/// The record's first region is the outside, which is not marked as a bounded void.
fn bounded_spaces(body: &Body) -> Vec<(bool, usize)> {
    use solidcore_record::brep::Shell;
    let (rec, _) = body.to_record().unwrap();
    let mut spaces: Vec<_> = rec
        .regions
        .iter()
        .skip(1)
        .map(|r| {
            let faces: usize = r
                .shells
                .iter()
                .map(|&s| {
                    if let Shell::Faces { faces, .. } = rec.shells.get(s as usize).unwrap() {
                        faces.len()
                    } else {
                        0
                    }
                })
                .sum();
            (r.void, faces)
        })
        .collect();
    spaces.sort_unstable();
    spaces
}

/// #38412: the four sheets in the order that joined B to W2 alone, and a solid box picked in
/// each of the five places. A and B are joined as without the box, both up. Four sheets of
/// four edges with three joins give 13 edges, 10 open; the box adds 6 faces and 12 closed edges:
/// 10 faces, 25 edges. Its one bounded material region still has six faces and volume 20³ = 8000.
#[test]
fn floors_beside_a_solid_box_face_one_way() {
    all_fixes();
    let sheets = floors_and_walls(flat_floor());
    let solid = box_beside();
    for at in 0..=4 {
        let mut picked: Vec<&Body> = sheets.iter().map(|(_, s)| s).collect();
        picked.insert(at, &solid);
        let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
        let was = sewing_beside_boxes(&plain);
        assert_ne!(was.up[0], was.up[1], "{at}: {was:?}");
        for requested in [false, true] {
            let gathered = gather(&picked).unwrap();
            let (made, closed) = if requested {
                solidcore_ops::stitch::stitch_sheets_at_requested_tolerance(gathered, 1e-6)
            } else {
                stitch_sheets(gathered, 1e-6)
            }
            .unwrap();
            assert!(!closed, "{at}, {requested}");
            let now = sewing_beside_boxes(&made);
            assert_eq!(now.up, [true, true], "{at}, {requested}: {now:?}");
            assert_eq!(now.joined, [["A", "B"], ["A", "W1"], ["W1", "W2"]], "{at}");
            assert_eq!(made.counts().unwrap()[..2], [10, 25], "{at}");
            assert_eq!(open_edges(&made).unwrap().len(), 10, "{at}");
            assert_eq!(bounded_spaces(&made), [(false, 6)], "{at}");
            assert!((made.volume(1e-6).unwrap() - 8000.0).abs() < 1e-6, "{at}");
            let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{at}: {check}");
        }
    }
}

/// A box x 0..50, y 0..50, z 0..20 and a sheet x -50..0 in the plane of its bottom, ending on
/// the bottom's x = 0 edge. The bottom must face out, and keep its own edge. Joining it to the
/// sheet would open the box. Both sheet sides and both pick orders are sewn exactly as
/// [`stitch`] does: 6 + 1 = 7 faces and 12 + 4 = 16 edges, four open, volume 50 · 50 · 20 = 50000.
#[test]
fn a_sheet_in_the_plane_of_a_boxs_bottom_leaves_the_box_closed() {
    all_fixes();
    let solid = make_box([0.; 3], [50., 50., 20.]).unwrap();
    let mut corners = [[-50., 0., 0.], [0.; 3], [0., 50., 0.], [-50., 50., 0.]];
    for _ in 0..2 {
        let wing = sheet(&corners);
        for picked in [[&solid, &wing], [&wing, &solid]] {
            let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
            let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
            assert!(!closed);
            assert_eq!(made.to_record().unwrap().0, plain.to_record().unwrap().0);
            assert_eq!(made.counts().unwrap()[..2], [7, 16]);
            assert_eq!(open_edges(&made).unwrap().len(), 4);
            assert_eq!(bounded_spaces(&made), [(false, 6)]);
            assert!((made.volume(1e-6).unwrap() - 50_000.0).abs() < 1e-6);
        }
        corners.reverse();
    }
}

/// Two separate boxes of side 20 keep their two material spaces, whether stitched alone or
/// beside the floors. Alone: 12 faces, 24 edges, volume 2 · 20³ = 16000. The four sheets add
/// 4 faces and 13 edges, 10 open; their seam is repaired without changing either space.
#[test]
fn two_solids_keep_their_spaces_when_the_floors_are_joined_again() {
    all_fixes();
    let boxes = [box_beside(), make_box([150., 0., 0.], [20.; 3]).unwrap()];
    let (plain, _) = stitch(gather(&boxes.each_ref()).unwrap(), 1e-6).unwrap();
    let (made, closed) = stitch_sheets(gather(&boxes.each_ref()).unwrap(), 1e-6).unwrap();
    assert!(closed);
    assert_eq!(made.to_record().unwrap().0, plain.to_record().unwrap().0);
    assert_eq!(made.counts().unwrap(), [12, 24, 16]);
    assert!((made.volume(1e-6).unwrap() - 16_000.0).abs() < 1e-6);
    let sheets = floors_and_walls(flat_floor());
    let mut picked: Vec<&Body> = sheets.iter().map(|(_, s)| s).collect();
    picked.extend(boxes.iter());
    let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
    assert!(!closed);
    assert_eq!(sewing_beside_boxes(&made).up, [true, true]);
    assert_eq!(made.counts().unwrap()[..2], [16, 37]);
    assert_eq!(open_edges(&made).unwrap().len(), 10);
    assert_eq!(bounded_spaces(&made), [(false, 6), (false, 6)]);
    assert!((made.volume(1e-6).unwrap() - 16_000.0).abs() < 1e-6);
    let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// The six outward faces of the box between `low` and `high`, as separate sheets.
fn box_sheets(low: [f64; 3], high: [f64; 3]) -> [Body; 6] {
    let [x, y, z] = low;
    let [u, v, w] = high;
    [
        sheet(&[[x, y, z], [x, v, z], [u, v, z], [u, y, z]]),
        sheet(&[[x, y, w], [u, y, w], [u, v, w], [x, v, w]]),
        sheet(&[[x, y, z], [u, y, z], [u, y, w], [x, y, w]]),
        sheet(&[[x, v, z], [x, v, w], [u, v, w], [u, v, z]]),
        sheet(&[[x, y, z], [x, y, w], [x, v, w], [x, v, z]]),
        sheet(&[[u, y, z], [u, v, z], [u, v, w], [u, y, w]]),
    ]
}

/// Six sheets close a cube of side 20 beside the floors. Stitch's nesting fills the cube's
/// only bounded space: 20³ = 8000. Its six faces and twelve edges add to the floors' four and
/// thirteen: 10 faces, 25 edges, 10 open. Joining the floors again keeps that closed shell.
#[test]
fn floors_beside_a_closed_box_of_sheets_face_one_way() {
    all_fixes();
    let shell = box_sheets([100., 0., 0.], [120., 20., 20.]);
    let sheets = floors_and_walls(flat_floor());
    let mut picked: Vec<&Body> = sheets.iter().map(|(_, s)| s).collect();
    picked.extend(shell.iter());
    let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
    let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
    assert!(!closed);
    assert_eq!(sewing_beside_boxes(&made).up, [true, true]);
    assert_eq!(made.counts().unwrap()[..2], [10, 25]);
    assert_eq!(open_edges(&made).unwrap().len(), 10);
    assert_eq!(bounded_spaces(&plain), [(false, 6)]);
    assert_eq!(bounded_spaces(&made), bounded_spaces(&plain));
    assert!((made.volume(1e-6).unwrap() - 8000.0).abs() < 1e-6);
    let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// A hollow box made from twelve sheets: a cube of side 20, and a concentric cube of side 10
/// round its cavity. Sewing closes both shells; the wall material is 20³ - 10³ = 7000, bounded
/// by twelve faces, and the empty cavity by six. Beside the floors, the 12 + 4 faces and 24 + 13
/// edges remain, 10 edges open. Repairing the floors must neither fill nor open the cavity.
#[test]
fn floors_beside_a_hollow_box_of_sheets_keep_its_cavity() {
    all_fixes();
    let outer = box_sheets([100., 0., 0.], [120., 20., 20.]);
    let inner = box_sheets([105., 5., 5.], [115., 15., 15.]);
    let sheets = floors_and_walls(flat_floor());
    let mut picked: Vec<&Body> = sheets.iter().map(|(_, s)| s).collect();
    picked.extend(outer.iter().chain(inner.iter()));
    let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
    let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
    assert!(!closed);
    assert_eq!(sewing_beside_boxes(&made).up, [true, true]);
    assert_eq!(made.counts().unwrap()[..2], [16, 37]);
    assert_eq!(open_edges(&made).unwrap().len(), 10);
    assert_eq!(bounded_spaces(&plain), [(false, 12), (true, 6)]);
    assert_eq!(bounded_spaces(&made), bounded_spaces(&plain));
    assert!((made.volume(1e-6).unwrap() - 7000.0).abs() < 1e-6);
    let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// Picked W1, B, A, W2, so with B before A and W2, the floors' seam joins A to W2 and leaves B
/// separate. B given down is turned over whole, and A, on the first sheet picked, keeps its side:
/// all three joins stay, with both floors up. The separate box adds six faces and twelve edges:
/// 10 faces, 25 edges, 10 open, and one material space of 20³ = 8000.
#[test]
fn a_separate_floor_is_turned_over_with_a_solid_beside_it() {
    all_fixes();
    let b = flat_floor();
    b.turn_over_listed(&[0]).unwrap();
    let sheets = floors_and_walls(b);
    let solid = box_beside();
    let mut picked: Vec<&Body> = [2, 1, 0, 3].map(|i| &sheets[i].1).into();
    picked.push(&solid);
    let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
    let was = sewing_beside_boxes(&plain);
    assert_eq!(was.up, [true, false]);
    assert!(was.joined.contains(&["A", "W2"]));
    let (made, closed) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
    assert!(!closed);
    let now = sewing_beside_boxes(&made);
    assert_eq!(now.up, [true, true]);
    assert_eq!(now.joined, was.joined);
    assert_eq!(made.counts().unwrap()[..2], [10, 25]);
    assert_eq!(open_edges(&made).unwrap().len(), 10);
    assert_eq!(bounded_spaces(&made), [(false, 6)]);
    assert!((made.volume(1e-6).unwrap() - 8000.0).abs() < 1e-6);
    let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// [`floors_on_both_sides_of_a_wall_face_one_way_in_every_order`] with each sheet given facing
/// either way, 16 ways. Where A and W2 are the two joined at the seam, B shares no edge with
/// any sheet: where it faces the other way from A, one of the two sheets is turned over whole, and
/// the seam stays as [`stitch`] sews it. The one with the first sheet picked keeps its side.
/// Sewing A to B there would leave W2 beside them, and the corners between the walls and the
/// floor without the edges they are filleted at. The 8 orders with B before A and W2 join A and
/// W2; B faces the other way from A in 8 of the 16 ways, so 64 are turned.
#[test]
fn a_floor_beside_the_others_is_turned_over_and_keeps_their_joints() {
    all_fixes();
    let sheets = floors_and_walls(flat_floor());
    let mut turned = 0;
    for code in 0..256_usize * 16 {
        let (code, turn) = (code / 16, code % 16);
        let order = [code / 64, code / 16 % 4, code / 4 % 4, code % 4];
        if (0..4).any(|i| !order.contains(&i)) {
            continue;
        }
        let given = order.map(|i| {
            let sheet = gather(&[&sheets[i].1]).unwrap();
            if turn >> i & 1 == 1 {
                sheet.turn_over_listed(&[0]).unwrap();
            }
            sheet
        });
        let picked = given.each_ref();
        let names = order.map(|i| sheets[i].0);
        let (plain, _) = stitch(gather(&picked).unwrap(), 1e-6).unwrap();
        let (made, _) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
        let (was, now) = (sewing(&plain), sewing(&made));
        assert_eq!(
            now.up[0], now.up[1],
            "{names:?} {turn}: {now:?}, was {was:?}"
        );
        if !was.joined.contains(&["A", "W2"]) {
            continue;
        }
        assert_eq!(now.joined, was.joined, "{names:?} {turn}");
        let kept = usize::from(names[0] == "B");
        assert_eq!(now.up[0], was.up[kept], "{names:?} {turn}");
        assert_eq!(made.counts().unwrap()[..2], [4, 13], "{names:?} {turn}");
        assert_eq!(open_edges(&made).unwrap().len(), 10, "{names:?} {turn}");
        if was.up[0] == was.up[1] {
            let (was, now) = (plain.to_record().unwrap().0, made.to_record().unwrap().0);
            assert_eq!(now, was, "{names:?} {turn}: unchanged");
        } else {
            turned += 1;
            let check = made.check(solidcore_ops::check::CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{names:?} {turn}: {check}");
        }
    }
    assert_eq!(turned, 64);
}

/// The sheets of [`a_floor_beside_the_others_is_turned_over_and_keeps_their_joints`] in every order
/// and facing every way: three end on the seam x = 0, z = 0, y from -50 to 0, so one is left there
/// with its edge open. [`edges_on_shared_edges`] lists that one edge and the one two others share,
/// both the whole seam, whether a sheet was turned over, the seam sewn again or nothing changed.
#[test]
fn the_sheet_left_at_a_seam_is_listed_whichever_way_the_floors_came_to_face() {
    all_fixes();
    let sheets = floors_and_walls(flat_floor());
    for code in 0..256_usize * 16 {
        let (code, turn) = (code / 16, code % 16);
        let order = [code / 64, code / 16 % 4, code / 4 % 4, code % 4];
        if (0..4).any(|i| !order.contains(&i)) {
            continue;
        }
        let given = order.map(|i| {
            let sheet = gather(&[&sheets[i].1]).unwrap();
            if turn >> i & 1 == 1 {
                sheet.turn_over_listed(&[0]).unwrap();
            }
            sheet
        });
        let (made, _) = stitch_sheets(gather(&given.each_ref()).unwrap(), 1e-6).unwrap();
        let (rec, places) = made.to_record().unwrap();
        let on = edges_on_shared_edges(&made, &places, 1e-6).unwrap();
        assert_eq!(on.len(), 1, "{order:?} {turn}: {on:?}");
        let (edge, shared) = (&rec.edges[on[0].edge], &rec.edges[on[0].shared]);
        assert_eq!((edge.uses.len(), shared.uses.len()), (1, 2));
        for e in [edge, shared] {
            let mut ends = e.vertices.map(|v| rec.vertices[v as usize].point);
            ends.sort_by(|p, q| p[1].total_cmp(&q[1]));
            for (end, y) in ends.iter().zip([-50.0, 0.0]) {
                let off = end[0].abs().max((end[1] - y).abs()).max(end[2].abs());
                assert!(off < 1e-9, "{order:?} {turn}: {ends:?}");
            }
        }
    }
}

/// The same sheets sewn sharing ends, as a Stitch that divides faces sews a floor's pieces and the
/// walls on them: whichever is left beside the seam has its ends on the seam's vertices, so there
/// are the floors' 6 and the walls' upper 3, and one shell, and it is still a sheet of its own to
/// turn over. The floors face one way in every order, each sheet given either way, which
/// [`stitch_sharing_ends`] alone does not give.
#[test]
fn floors_sewn_sharing_ends_face_one_way_too() {
    all_fixes();
    let sheets = floors_and_walls(flat_floor());
    let mut apart = 0;
    for code in 0..256_usize * 16 {
        let (code, turn) = (code / 16, code % 16);
        let order = [code / 64, code / 16 % 4, code / 4 % 4, code % 4];
        if (0..4).any(|i| !order.contains(&i)) {
            continue;
        }
        let given = order.map(|i| {
            let sheet = gather(&[&sheets[i].1]).unwrap();
            if turn >> i & 1 == 1 {
                sheet.turn_over_listed(&[0]).unwrap();
            }
            sheet
        });
        let picked = given.each_ref();
        let (plain, _) = stitch_sharing_ends(gather(&picked).unwrap(), 1e-6, true).unwrap();
        let (made, closed) =
            stitch_sheets_sharing_ends(gather(&picked).unwrap(), 1e-6, true).unwrap();
        assert!(!closed, "{order:?} {turn}");
        for sewn in [&plain, &made] {
            assert_eq!(sewn.counts().unwrap(), [4, 13, 9], "{order:?} {turn}");
            assert_eq!(open_edges(sewn).unwrap().len(), 10, "{order:?} {turn}");
            let shells = sewn.to_record().unwrap().0.shells.len();
            assert_eq!(shells, 1, "{order:?} {turn}");
        }
        let (was, now) = (sewing(&plain).up, sewing(&made).up);
        assert_eq!(now[0], now[1], "{order:?} {turn}");
        apart += usize::from(was[0] != was[1]);
    }
    assert!(apart > 0);
}

/// A, B and the wall on their seam alone: no second wall ties the wall's side to A's, so nothing
/// turns B over, and the three are sewn as [`stitch`] sews them, record for record.
#[test]
fn floors_on_both_sides_of_one_wall_are_sewn_as_before() {
    all_fixes();
    let [(_, a), (_, b), _, (_, wall)] = floors_and_walls(flat_floor());
    let sheets = [&a, &b, &wall];
    let (plain, _) = stitch(gather(&sheets).unwrap(), 1e-6).unwrap();
    let (made, _) = stitch_sheets(gather(&sheets).unwrap(), 1e-6).unwrap();
    let up = sewing(&made).up;
    assert_eq!(up[0], up[1]);
    assert_eq!(made.to_record().unwrap().0, plain.to_record().unwrap().0);
}

/// [`floors_on_both_sides_of_a_wall_face_one_way_in_every_order`] with B a quarter of a cylinder
/// of radius 50 about x = 0, z = 50, rising from the seam to x = z = 50: at the seam its tangent
/// plane is z = 0, A's own, all along. Picked A first, B was joined to W2 and turned over; A and
/// B are joined now, both facing up.
#[test]
fn a_floor_that_curves_up_from_the_seam_faces_the_way_the_flat_one_does() {
    all_fixes();
    let quarter = Curve::Arc {
        center: [0.0, -50.0, 50.0],
        axis: [0.0, -1.0, 0.0],
        reference: [0.0, 0.0, -1.0],
        radius: 50.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
    };
    let along = [0.0, 1.0, 0.0];
    let b = extrude(&[quarter], along, 50.0, 0.0, DraftCorner::Curvature, false).unwrap();
    let sheets = floors_and_walls(b);
    let picked = [0, 1, 2, 3].map(|i: usize| &sheets[i].1);
    let (made, _) = stitch_sheets(gather(&picked).unwrap(), 1e-6).unwrap();
    let now = sewing(&made);
    assert_eq!(now.joined, [["A", "B"], ["A", "W1"], ["W1", "W2"]]);
    assert_eq!(now.up[0], now.up[1]);
}

fn rim(angle: f64, z: f64, sense: f64) -> Curve {
    let start = sense * angle * std::f64::consts::TAU / 360.;
    Curve::Arc {
        center: [0., 0., z],
        axis: [0., 0., sense],
        reference: [1., 0., 0.],
        radius: 20.,
        start,
        end: start + std::f64::consts::TAU,
    }
}

fn tube(angle: f64, z: f64, sense: f64) -> Body {
    extrude(
        &[rim(angle, z, sense)],
        [0., 0., 1.],
        15.,
        0.,
        DraftCorner::Curvature,
        false,
    )
    .unwrap()
}

// Both ends on z = 0 pick out the rim, excluding the longitudinal seam of each wall.
// Each arc must belong to both faces and together they must cover one circumference.
fn check_rim(a: &Body, b: &Body, free_rims: usize, angle: f64) {
    let (body, closed) = stitch_at_requested_tolerance(gather(&[a, b]).unwrap(), 1e-5).unwrap();
    assert!(!closed);
    let check = body.check(solidcore_ops::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{angle}: {check}");
    assert_eq!(open_edges(&body).unwrap().len(), free_rims, "{angle}");
    let (record, order) = body.to_record().unwrap();
    let on_rim = |&v: &u32| record.vertices.get(v as usize).unwrap().point[2].abs() < 1e-8;
    let mut length = 0.;
    for (i, edge) in record.edges.iter().enumerate() {
        if edge.vertices.iter().all(on_rim) {
            assert!(
                matches!(edge.uses.as_slice(), [a, b] if a.face != b.face),
                "{angle}: {edge:?}"
            );
            length += body.edge_length(&order, i, 1e-9).unwrap();
        }
    }
    assert!(
        (length - 20. * std::f64::consts::TAU).abs() < 1e-6,
        "{angle}: {length}"
    );
}

#[test]
fn circular_rim_stitches_at_every_seam_angle() {
    all_fixes();
    let disc = planar_faces(&[rim(0., 0., 1.)]).unwrap();
    for angle in (0..360).step_by(15).map(f64::from).chain([13.7, 271.23]) {
        for sense in [1., -1.] {
            check_rim(&disc, &tube(angle, 0., sense), 1, angle);
        }
    }
}

#[test]
fn circular_rim_stitches_between_tubes_and_at_a_loft_end() {
    all_fixes();
    let lower = tube(0., -15., 1.);
    let disc = planar_faces(&[rim(0., 0., 1.)]).unwrap();
    for angle in (0..360).step_by(15).map(f64::from).chain([226.3]) {
        check_rim(&lower, &tube(angle, 0., 1.), 2, angle);
        let sections = [vec![rim(angle, 0., 1.)], vec![rim(angle, 15., 1.)]];
        let (loft, _) = solidcore_ops::sweep::loft_sheet(&sections, 1).unwrap();
        check_rim(&disc, &loft, 1, angle);
    }
}
