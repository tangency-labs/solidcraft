//! A body's terminals ([`crate::terminals`]) on parts built from boxes and cylinders, every
//! dimension exact: a board with a raised pad, a square pin, a round pin and a pocket, whose tips
//! and floors are known by construction.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test

use crate::blend::{blend, Blend, Corners};
use crate::boolean::boolean;
use crate::terminals::{terminals, Terminal, TerminalKind};
use crate::{make_box, make_cylinder, session, Body, BooleanOp, Error};

fn fixes() {
    session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
        .unwrap();
}

fn union(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Union).unwrap().unwrap()
}

fn subtract(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Subtract).unwrap().unwrap()
}

/// A 20 x 20 x 2 board with, on its top (z = 2): a pad 2.5 x 1.5, 0.1 high; a square pin
/// 0.64 x 0.64, 4 high; a round pin of radius 0.5, 3 high; and a pocket 3 x 3, 1 deep.
fn board() -> Body {
    fixes();
    let mut b = make_box([0.0; 3], [20.0, 20.0, 2.0]).unwrap();
    b = union(b, make_box([2.0, 2.0, 2.0], [2.5, 1.5, 0.1]).unwrap());
    b = union(b, make_box([10.0, 10.0, 2.0], [0.64, 0.64, 4.0]).unwrap());
    b = union(b, make_cylinder([5.0, 15.0, 2.0], 0.5, 3.0).unwrap());
    subtract(b, make_box([14.0, 3.0, 1.0], [3.0, 3.0, 2.0]).unwrap())
}

/// The terminals of `body` read on its own record.
fn terminals_of(body: &Body, max_area: f64) -> crate::Result<Vec<Terminal>> {
    let (record, order) = body.to_record()?;
    terminals(body, &record, &order, max_area)
}

/// The index of the edge of `b` through `p`.
fn edge_through(b: &Body, p: [f64; 3]) -> usize {
    let k = solidcore::Kernel::default();
    let brep = b.lock();
    let q = solidcore::Vec3::new(p[0], p[1], p[2]);
    brep.edge_list()
        .iter()
        .position(|&e| {
            solidcore::query::api_queries::edge_closest_point(&k, &brep, e, q)
                .unwrap()
                .closest
                .distance
                < 1e-6
        })
        .unwrap()
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

/// The terminal whose point lies at height `z` inside the box `[x0, y0]..[x1, y1]`.
fn at(found: &[Terminal], x: [f64; 2], y: [f64; 2], z: f64) -> &Terminal {
    found
        .iter()
        .find(|t| {
            (x[0]..=x[1]).contains(&t.point[0])
                && (y[0]..=y[1]).contains(&t.point[1])
                && near(t.point[2], z, 1e-6)
        })
        .unwrap_or_else(|| panic!("no terminal at z = {z} in {x:?} x {y:?}: {found:?}"))
}

/// Each tip is the end of something that stands out, bounded by convex edges; the pocket's floor
/// is bounded by concave ones. The board's sides (40 mm²) and bottom are larger than the limit;
/// its top, the pins' and the pad's sides and the pocket's walls have edges of both senses.
#[test]
fn a_board_has_its_pad_pin_ends_and_pocket_floor() {
    let found = terminals_of(&board(), 25.0).unwrap();
    assert_eq!(found.len(), 4, "{found:?}");
    let up = |t: &Terminal| near(t.normal[2], 1.0, 1e-9) && near(t.normal[0], 0.0, 1e-9);

    let pad = at(&found, [2.0, 4.5], [2.0, 3.5], 2.1);
    assert_eq!(pad.kind, TerminalKind::Tip);
    assert!(near(pad.area, 3.75, 1e-6) && up(pad), "{pad:?}");
    let centred = |t: &Terminal, c: [f64; 3]| (0..3).all(|k| near(t.centroid[k], c[k], 1e-6));
    assert!(centred(pad, [3.25, 2.75, 2.1]), "{pad:?}");

    let square = at(&found, [10.0, 10.64], [10.0, 10.64], 6.0);
    assert_eq!(square.kind, TerminalKind::Tip);
    assert!(
        near(square.area, 0.64 * 0.64, 1e-6) && up(square),
        "{square:?}"
    );

    let round = at(&found, [4.5, 5.5], [14.5, 15.5], 5.0);
    assert_eq!(round.kind, TerminalKind::Tip);
    assert!(
        near(round.area, std::f64::consts::PI * 0.25, 1e-6) && up(round),
        "{round:?}"
    );

    let floor = at(&found, [14.0, 17.0], [3.0, 6.0], 1.0);
    assert_eq!(floor.kind, TerminalKind::Floor);
    assert!(near(floor.area, 9.0, 1e-6) && up(floor), "{floor:?}");
    assert!(centred(square, [10.32, 10.32, 6.0]), "{square:?}");
    assert!(centred(round, [5.0, 15.0, 5.0]), "{round:?}");
    assert!(centred(floor, [15.5, 4.5, 1.0]), "{floor:?}");
}

/// The faces of a comb of `n` pins 1 x 1 x 2 are asked about together (#41984): the body is
/// opened to change, which copies it whole, as often with 12 pins as with 3. Each pin's end is a
/// tip of area 1 with its centre over the pin's.
#[test]
fn more_pins_do_not_open_the_body_more_often() {
    fixes();
    let opened = [3_u32, 12].map(|n| {
        let mut b = make_box([0.0; 3], [2.0 * f64::from(n), 10.0, 2.0]).unwrap();
        for i in 0..n {
            let x = 2.0 * f64::from(i) + 0.5;
            b = union(b, make_box([x, 4.0, 1.0], [1.0, 1.0, 3.0]).unwrap());
        }
        let (record, order) = b.to_record().unwrap();
        // the first look makes the trims the kernel still lacks, face by face
        let first = terminals(&b, &record, &order, 2.0).unwrap();
        let before = b.edits_now();
        let found = terminals(&b, &record, &order, 2.0).unwrap();
        assert_eq!(found, first);
        assert_eq!(found.len(), n as usize, "{found:?}");
        for i in 0..n {
            let x = 2.0 * f64::from(i);
            let t = at(&found, [x + 0.5, x + 1.5], [4.0, 5.0], 4.0);
            assert_eq!(t.kind, TerminalKind::Tip);
            assert!(near(t.area, 1.0, 1e-6), "{t:?}");
            assert!(
                near(t.centroid[0], x + 1.0, 1e-6) && near(t.centroid[1], 4.5, 1e-6),
                "{t:?}"
            );
            assert!(near(t.normal[2], 1.0, 1e-9), "{t:?}");
        }
        b.edits_now() - before
    });
    assert_eq!(opened[0], opened[1]);
}

/// An L-shaped pad of two bars, 4 x 1 (centre 2, 0.5) and 1 x 3 (centre 0.5, 2.5), at (5, 5): its
/// area is 7 and its centroid (4 (2, 0.5) + 3 (0.5, 2.5)) / 7 = (9.5, 9.5) / 7 from the corner,
/// which is in neither bar. The centroid is given all the same, and the point is in the face.
#[test]
fn an_l_shaped_pad_has_its_centroid_and_a_point_inside() {
    fixes();
    let mut b = make_box([0.0; 3], [20.0, 20.0, 2.0]).unwrap();
    let mut pad = make_box([5.0, 5.0, 1.0], [4.0, 1.0, 1.1]).unwrap();
    pad = union(pad, make_box([5.0, 6.0, 1.0], [1.0, 3.0, 1.1]).unwrap());
    b = union(b, pad);
    let found = terminals_of(&b, 25.0).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let t = &found[0];
    assert!(
        t.kind == TerminalKind::Tip && near(t.area, 7.0, 1e-6),
        "{t:?}"
    );
    let c = 5.0 + 9.5 / 7.0;
    assert!(
        near(t.centroid[0], c, 1e-6)
            && near(t.centroid[1], c, 1e-6)
            && near(t.centroid[2], 2.1, 1e-6),
        "{t:?}"
    );
    let in_bar = |x: [f64; 2], y: [f64; 2]| {
        (x[0]..=x[1]).contains(&t.point[0]) && (y[0]..=y[1]).contains(&t.point[1])
    };
    assert!(
        in_bar([5.0, 9.0], [5.0, 6.0]) || in_bar([5.0, 6.0], [5.0, 9.0]),
        "{t:?}"
    );
}

/// The largest area decides which faces count: below the pad's area only the pin ends remain.
#[test]
fn the_largest_area_keeps_smaller_faces_only() {
    let found = terminals_of(&board(), 1.0).unwrap();
    let mut areas: Vec<f64> = found.iter().map(|t| t.area).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 2, "{found:?}");
    assert!(
        near(areas[0], 0.64 * 0.64, 1e-6) && near(areas[1], std::f64::consts::PI * 0.25, 1e-6),
        "{areas:?}"
    );
}

/// Every face of a plain block is bounded by convex edges: with no limit on the area, all six
/// are tips, which is why the area limit is what keeps a part's own faces out.
#[test]
fn every_face_of_a_block_is_a_tip_without_an_area_limit() {
    fixes();
    let block = make_box([0.0; 3], [3.0, 2.0, 1.0]).unwrap();
    let found = terminals_of(&block, 1e6).unwrap();
    assert_eq!(found.len(), 6, "{found:?}");
    assert!(found.iter().all(|t| t.kind == TerminalKind::Tip));
    assert!(
        terminals_of(&block, 1.9).unwrap().is_empty(),
        "the smallest face is 2 mm²"
    );
}

#[test]
fn a_bad_area_limit_is_refused() {
    fixes();
    let block = make_box([0.0; 3], [1.0, 1.0, 1.0]).unwrap();
    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(
            matches!(terminals_of(&block, bad), Err(Error::Argument)),
            "{bad}"
        );
    }
}

/// A round socket of radius 1, 2 deep, in a 10 x 10 x 3 block: its floor (z = 1, area pi) is
/// bounded by one concave edge, a floor. Rounded into its wall (radius 0.3), the floor's edge is
/// tangent to the round, which a pad's top rounded into its sides would be too, so the floor is
/// neither tip nor floor; read as convex, as tangent edges are for the swept volume, it was a tip.
#[test]
fn a_socket_floor_rounded_into_its_wall_is_not_a_tip() {
    fixes();
    let block = make_box([0.0; 3], [10.0, 10.0, 3.0]).unwrap();
    let b = subtract(block, make_cylinder([5.0, 5.0, 1.0], 1.0, 3.0).unwrap());
    let found = terminals_of(&b, 25.0).unwrap();
    let floor = at(&found, [4.0, 6.0], [4.0, 6.0], 1.0);
    assert_eq!(floor.kind, TerminalKind::Floor, "{found:?}");
    assert!(near(floor.area, std::f64::consts::PI, 1e-6), "{floor:?}");

    let rim = edge_through(&b, [4.0, 5.0, 1.0]);
    blend(&b, Blend::Round, &[rim], &[0.3], &[], Corners::Filled).unwrap();
    let found = terminals_of(&b, 25.0).unwrap();
    assert!(
        found.iter().all(|t| !near(t.point[2], 1.0, 1e-6)),
        "the rounded floor is listed: {found:?}"
    );
}
