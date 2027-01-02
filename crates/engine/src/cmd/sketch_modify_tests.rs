use std::cell::Cell;
use std::collections::HashSet;
use std::f64::consts::{FRAC_PI_4, TAU};
use std::time::Instant;

use cad_geom::arc_start::ArcStart;
use cad_geom::det::DetMath;
use cad_values::Vec2;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Vec3, curves::Curve as ExactCurve};
use solidcraft_sketch::{ConstraintKind, Curve, CurveKind, LinkSource, Shape, Sketch};

use super::{
    BREAK_NEEDS_A_PLACE, BREAK_NEEDS_TWO_PLACES, BREAK_OR_POINTS, CHAIN_MEETS, CLOSING_TRIES, END_CELL, ENDPOINT_JOIN, Picks, TOL, chain,
    coincident_points, copy_through, find_point, involved_points, offset_leaves_out, offset_pool, union_points,
};
use crate::{Result, Session};

#[path = "sketch_pattern_tests.rs"]
mod pattern_tests;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn sketch(s: &Session) -> solidcraft_sketch::Sketch {
    let id = s.active_sketch.unwrap();
    s.model.state().sketch(id).unwrap().sketch.clone()
}

fn new_sketch() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

fn profiles(s: &Session) -> Vec<f64> {
    let id = s.active_sketch.unwrap();
    let mut a: Vec<f64> = s.model.state().sketch(id).unwrap().profiles.iter().map(|p| p.area).collect();
    a.sort_by(|x, y| x.total_cmp(y));
    a
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn assert_closed_offset(sk: &solidcraft_sketch::Sketch, curves: &[String]) {
    assert!(!curves.is_empty(), "an offset boundary must contain curves");
    let ends: Vec<_> = curves.iter().map(|id| sk.curves[sk.curve_index(id).unwrap()].kind.ends().unwrap()).collect();
    let mut adjacency = std::collections::BTreeMap::<usize, Vec<usize>>::new();
    for (edge, &(a, b)) in ends.iter().enumerate() {
        assert_ne!(a, b, "offset edge must have distinct endpoints");
        adjacency.entry(a).or_default().push(edge);
        adjacency.entry(b).or_default().push(edge);
    }
    for (point, edges) in &adjacency {
        assert_eq!(edges.len(), 2, "offset corner {point} must be shared by two curves");
    }
    let mut visited = std::collections::BTreeSet::new();
    let mut pending = vec![0];
    while let Some(edge) = pending.pop() {
        if visited.insert(edge) {
            let (a, b) = ends[edge];
            pending.extend(&adjacency[&a]);
            pending.extend(&adjacency[&b]);
        }
    }
    assert_eq!(visited.len(), ends.len(), "all offset curves must belong to one connected loop");
}

#[test]
#[should_panic(expected = "all offset curves must belong to one connected loop")]
fn closed_offset_assertion_rejects_disconnected_loops() {
    let mut sk = solidcraft_sketch::Sketch::new();
    let mut curves = Vec::new();
    for x in [0.0, 20.0] {
        let a = sk.add_point(Vec2::new(x, 0.0), None).unwrap();
        let b = sk.add_point(Vec2::new(x + 10.0, 0.0), None).unwrap();
        let c = sk.add_point(Vec2::new(x, 10.0), None).unwrap();
        for (p, q) in [(a, b), (b, c), (c, a)] {
            let edge = sk.add_line_pts(p, q, None).unwrap();
            curves.push(sk.curves[edge].id.clone());
        }
    }
    assert_closed_offset(&sk, &curves);
}

#[test]
fn offset_chain_resolves_transitive_coincidence_and_stops_at_branches() {
    let mut sk = solidcraft_sketch::Sketch::new();
    for xy in [[0., 0.], [10., 0.], [10., 0.], [20., 0.], [10., 0.], [10., 10.], [10., 0.]] {
        sk.add_point(Vec2::new(xy[0], xy[1]), None).unwrap();
    }
    let a = sk.add_line_pts(0, 1, None).unwrap();
    let b = sk.add_line_pts(2, 3, None).unwrap();
    let c = sk.add_line_pts(4, 5, None).unwrap();
    // Equal coordinates do not connect curves without shared points or constraints.
    assert_eq!(super::chain(&sk, a, &[a, b], &[a]), (vec![(a, true)], false, vec![]));
    sk.add_constraint(ConstraintKind::Coincident { p: 1, q: 6 }, None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: 2, q: 6 }, None).unwrap();
    assert_eq!(super::chain(&sk, a, &[a, b], &[a]), (vec![(a, true), (b, true)], false, vec![]));
    sk.add_constraint(ConstraintKind::Coincident { p: 4, q: 6 }, None).unwrap();
    // Three curves meet and none of the others is picked: the chain stops there.
    assert_eq!(super::chain(&sk, a, &[a, b, c], &[a]), (vec![(a, true)], false, vec![]));
    assert_eq!(super::chain(&sk, a, &[a, b], &[a]), (vec![(a, true), (b, true)], false, vec![]));
}

/// An arch: a 20 × 20 mm rectangle with an arc across its top line, the arc's ends on the
/// rectangle's top corners, where three curves meet. The ids of the arc and of the top, right,
/// bottom and left lines.
fn arch() -> (Session, [String; 5]) {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -20], "p1": [10, 0]}));
    let arc = ids(&run(&mut s, "sketch.arc.three_point", json!({"start": [10, 0], "end": [-10, 0], "through": [0, 6.2]}))["curves"])[0].clone();
    let sk = sketch(&s);
    let line = |at: fn(Vec2) -> bool| {
        sk.curves.iter().find(|c| matches!(c.kind, CurveKind::Line { a, b } if at(sk.points[a].pos) && at(sk.points[b].pos))).unwrap().id.clone()
    };
    let lines = [line(|p| close(p.y, 0.0)), line(|p| close(p.x, 10.0)), line(|p| close(p.y, -20.0)), line(|p| close(p.x, -10.0))];
    let [top, right, bottom, left] = lines;
    (s, [arc, top, right, bottom, left])
}

/// The sources of the one chain an offset of `picks` follows, sorted, and whether it is closed.
fn arch_offset(picks: &[&String]) -> (Vec<String>, bool) {
    let (mut s, _) = arch();
    let r = run(&mut s, "sketch.offset", json!({"curves": picks, "distance": 1}));
    assert_eq!(r["sides"].as_array().unwrap().len(), 1, "{picks:?}: {r}");
    let made = ids(&r["curves"]);
    let sk = sketch(&s);
    let chain = sk.offsets.iter().find(|o| o.owns_output(&made[0])).unwrap_or_else(|| panic!("{picks:?}: no association: {r}"));
    assert_eq!(made.len(), chain.sources.len(), "{picks:?}: {r}");
    if chain.closed {
        assert_closed_offset(&sk, &made);
    }
    let mut sources: Vec<String> = chain.sources.iter().map(|(id, _)| id.clone()).collect();
    sources.sort();
    (sources, chain.closed)
}

#[test]
fn offset_chain_through_a_corner_of_three_curves_follows_the_picked_one_and_closes_the_picked_shape() {
    let (_, [arc, top, right, bottom, left]) = arch();
    let sorted = |v: &[&String]| {
        let mut v: Vec<String> = v.iter().map(|s| s.to_string()).collect();
        v.sort();
        v
    };
    let rectangle = sorted(&[&top, &right, &bottom, &left]);
    let outline = sorted(&[&arc, &right, &bottom, &left]);
    // Nothing else picked where three curves meet: the chain stops there.
    assert_eq!(arch_offset(&[&arc]), (sorted(&[&arc]), false));
    assert_eq!(arch_offset(&[&top]), (sorted(&[&top]), false));
    assert_eq!(arch_offset(&[&left]), (sorted(&[&left, &bottom, &right]), false));
    // Picks that close a shape offset that shape, every corner joined (#14788).
    assert_eq!(arch_offset(&[&left, &top]), (rectangle.clone(), true));
    assert_eq!(arch_offset(&[&arc, &right]), (outline.clone(), true));
    assert_eq!(arch_offset(&[&arc, &right, &bottom, &left]), (outline.clone(), true));
    // A curve picked after the shape closed, touching it, is left alone: not offset on its own
    // and not a second way on at the corner that would break the chain open.
    assert_eq!(arch_offset(&[&left, &top, &arc]), (rectangle, true));
    assert_eq!(arch_offset(&[&arc, &right, &bottom, &left, &top]), (outline.clone(), true));
    // Also where the later pick would close another shape with the first one alone.
    assert_eq!(arch_offset(&[&arc, &right, &top]), (outline.clone(), true));
    assert_eq!(arch_offset(&[&arc, &left, &top]), (outline, true));
}

/// #5569: an arc and the construction line it meets, both picked, offset as one chain, joined where
/// the two offsets cross, whichever is picked first. The line left unpicked stays out, and an
/// infinite line keeps an offset of its own.
#[test]
fn offset_joins_an_arc_and_a_picked_construction_line() {
    // Each chain's number of sources, and the points its offset curves share.
    let offset = |infinite: bool, picks: &[&str]| -> Vec<(usize, Vec<Vec2>)> {
        let mut s = new_sketch();
        let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [20, 0], "end": [0, 20]}))["curves"])[0].clone();
        run(&mut s, "sketch.line", json!({"points": [[0, 20], [-30, 25]], "construction": true, "ids": ["line"]}));
        if infinite {
            run(&mut s, "sketch.infinite", json!({"curves": ["line"]}));
        }
        let picks: Vec<&str> = picks.iter().map(|p| if *p == "arc" { arc.as_str() } else { p }).collect();
        run(&mut s, "sketch.offset", json!({"curves": picks, "distance": 3, "side": [0, 0]}));
        let sk = sketch(&s);
        let shared = |outputs: &[String]| {
            let mut ends: Vec<usize> =
                outputs.iter().filter_map(|id| sk.curves[sk.curve_index(id).unwrap()].kind.ends()).flat_map(|(a, b)| [a, b]).collect();
            ends.sort_unstable();
            ends.windows(2).filter(|w| w[0] == w[1]).map(|w| sk.points[w[0]].pos).collect()
        };
        sk.offsets.iter().map(|o| (o.sources.len(), shared(&o.outputs))).collect()
    };
    for picks in [["arc", "line"], ["line", "arc"]] {
        let made = offset(false, &picks);
        assert_eq!(made.iter().map(|(n, at)| (*n, at.len())).collect::<Vec<_>>(), [(2, 1)], "one joined chain: {picks:?}: {made:?}");
        // 17 from the arc's centre, and 3 from the line through (0, 20) along (-30, 5).
        let p = made[0].1[0];
        let from_line = (5.0 * p.x + 30.0 * (p.y - 20.0)).abs() / 925f64.sqrt();
        assert!((p.len() - 17.0).abs() < 1e-6 && (from_line - 3.0).abs() < 1e-6 && p.y > 0.0, "{p:?}");
    }
    assert_eq!(offset(false, &["arc"]), [(1, vec![])]);
    assert_eq!(offset(true, &["arc", "line"]), [(1, vec![]), (1, vec![])]);
    assert_eq!(offset(true, &["line", "arc"]), [(1, vec![]), (1, vec![])]);
}

/// #5569: how many curves each chain has, and whether it closes, is the same whichever curve is
/// picked first. Every picked curve has an offset, and no curve has two. Drawn lines and
/// construction lines, each by its own points, meet at equal coordinates.
#[test]
fn offset_of_drawn_and_construction_lines_does_not_depend_on_the_pick_order() {
    type Lines<'a> = &'a [(&'a str, [f64; 2], [f64; 2])];
    let offset = |drawn: Lines, dashed: Lines, picks: &[&str]| -> Vec<(usize, bool)> {
        let mut s = new_sketch();
        for (lines, construction) in [(drawn, false), (dashed, true)] {
            for (id, a, b) in lines {
                run(&mut s, "sketch.line", json!({"points": [a, b], "construction": construction, "ids": [id]}));
            }
        }
        let picks: Vec<String> = picks.iter().map(|p| p.to_string()).collect();
        run(&mut s, "sketch.offset", json!({"curves": &picks, "distance": 0.5}));
        let sk = sketch(&s);
        let sources: Vec<&String> = sk.offsets.iter().flat_map(|o| &o.sources).map(|(id, _)| id).collect();
        let twice = sources.iter().find(|id| sources.iter().filter(|other| other == id).count() > 1);
        assert_eq!(twice, None, "a curve is offset twice: {picks:?} {sources:?}");
        let left_out = picks.iter().find(|id| !sources.contains(id));
        assert_eq!(left_out, None, "a picked curve has no offset: {picks:?} {sources:?}");
        let mut chains: Vec<_> = sk.offsets.iter().map(|o| (o.sources.len(), o.closed)).collect();
        chains.sort_unstable();
        chains
    };
    // Every order of the picks.
    fn orders<'a>(picks: &[&'a str]) -> Vec<Vec<&'a str>> {
        if picks.len() < 2 {
            return vec![picks.to_vec()];
        }
        (0..picks.len())
            .flat_map(|k| {
                let mut rest = picks.to_vec();
                let first = rest.remove(k);
                orders(&rest).into_iter().map(move |tail| [vec![first], tail].concat())
            })
            .collect()
    }
    let square: Lines =
        &[("s1", [0.0, 0.0], [20.0, 0.0]), ("s2", [20.0, 0.0], [20.0, 20.0]), ("s3", [20.0, 20.0], [0.0, 20.0]), ("s4", [0.0, 20.0], [0.0, 0.0])];
    let diagonals: Lines = &[("d1", [0.0, 0.0], [20.0, 20.0]), ("d2", [20.0, 0.0], [0.0, 20.0])];
    let outline: Lines = &[("a", [0.0, 0.0], [20.0, 0.0]), ("b", [20.0, 0.0], [20.0, 20.0]), ("c", [20.0, 20.0], [40.0, 25.0])];
    let path: Lines = &[("near", [40.0, 25.0], [50.0, 45.0]), ("far", [50.0, 45.0], [80.0, 50.0])];
    let (one, one_open) = (&outline[..1], (1, false));
    // Lines from the end of `a`, at (20, 0).
    let up: (&str, [f64; 2], [f64; 2]) = ("up", [20.0, 0.0], [25.0, 20.0]);
    let radius = ("radius", [20.0, 0.0], [10.0, -30.0]);
    let back = ("back", [25.0, 20.0], [0.0, 0.0]);
    let cases: &[(&str, Lines, Lines, &[&str], &[(usize, bool)])] = &[
        ("a side and the diagonal", square, &diagonals[..1], &["s1", "d1"], &[one_open, (4, true)]),
        ("all sides and the diagonal", square, &diagonals[..1], &["s1", "s2", "s3", "s4", "d1"], &[one_open, (4, true)]),
        ("a side and both diagonals", square, diagonals, &["s3", "d1", "d2"], &[one_open, one_open, (4, true)]),
        ("an outline and the line at its end", outline, &path[..1], &["a", "near"], &[(4, false)]),
        ("the outline's pieces and the line", outline, &path[..1], &["a", "b", "c", "near"], &[(4, false)]),
        ("an outline and the near line of a path", outline, path, &["a", "near"], &[(5, false)]),
        ("an outline and the far line of a path", outline, path, &["b", "far"], &[(5, false)]),
        ("the path alone", outline, path, &["far"], &[(2, false)]),
        ("a triangle of one drawn line and two others", one, &[up, back], &["a", "up"], &[(3, true)]),
        ("a line beside one that is not picked", one, &[up, radius], &["a", "up"], &[(2, false)]),
        (
            "a dashed line past a corner, on to a triangle",
            &[("s1", [164.0, 127.9], [211.2, 15.4]), ("s2", [211.2, 15.4], [223.3, 2.1])],
            &[("side", [223.3, 2.1], [164.0, 127.9]), ("spur", [211.2, 15.4], [225.4, 58.4]), ("between", [164.0, 127.9], [225.4, 58.4])],
            &["side", "spur", "s2"],
            &[(2, false), (3, true)],
        ),
        ("two picked lines at one end", one, &[up, radius], &["a", "up", "radius"], &[one_open, (2, false)]),
        (
            "a line that meets a drawn one not picked",
            outline,
            &[("on", [40.0, 25.0], [50.0, 60.0]), ("off", [60.0, 0.0], [70.0, 5.0])],
            &["a", "off"],
            &[one_open, (3, false)],
        ),
    ];
    for (what, drawn, dashed, picks, expected) in cases {
        for picks in orders(picks) {
            assert_eq!(offset(drawn, dashed, &picks), *expected, "{what}: {picks:?}");
        }
    }
    // Where three drawn lines meet, the order decides which of them chain, as without a dashed line:
    // picked first, `b` has two ways on at that corner, and is offset alone. It is offset once.
    let end = [37.799, 0.631];
    let fan: Lines =
        &[("a", [13.079, -0.227], end), ("b", [22.494, 11.512], end), ("c", [10.158, 13.103], end), ("d", [10.158, 13.103], [22.687, -0.586])];
    let dashed: Lines = &[("dashed", [13.079, -0.227], [36.3, 12.304])];
    assert_eq!(offset(fan, dashed, &["dashed", "b"]), [(3, false)]);
    assert_eq!(offset(fan, dashed, &["b", "dashed"]), [one_open, one_open]);
    // `spur` ends on a corner of the triangle and is left alone while that is offset. The chain from
    // `tail`, picked after it, still goes on along it.
    let (left, right, top, foot) = ([1.056, 13.221], [23.066, 10.863], [23.84, 22.638], [11.233, 24.204]);
    let triangle: Lines = &[("t1", left, top), ("t2", left, right), ("t3", right, top), ("spur", foot, right), ("tail", [12.489, -1.054], foot)];
    let dashed: Lines = &[("dashed", foot, [34.53, 1.392])];
    assert_eq!(offset(triangle, dashed, &["dashed", "t2", "spur", "tail"]), [one_open, (2, false), (3, true)]);
}

/// A construction line does not chain with drawn curves at a corner where two of them meet, so one
/// that ends on a closed shape's corner cannot break that chain open: it keeps an offset of its own.
#[test]
fn offset_keeps_a_picked_construction_line_that_ends_on_a_corner_of_a_closed_shape() {
    let mut s = new_sketch();
    let sides = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}))["curves"]);
    run(&mut s, "sketch.line", json!({"points": [[-10, -10], [10, 10]], "construction": true, "ids": ["diagonal"]}));
    let r = run(&mut s, "sketch.offset", json!({"curves": [sides[0], "diagonal"], "distance": 1}));
    let sk = sketch(&s);
    let chains: Vec<(usize, bool)> = sk.offsets.iter().map(|o| (o.sources.len(), o.closed)).collect();
    assert_eq!(chains, [(4, true), (1, false)], "{r}");
}

/// How near the curves `made` come to the curves `sources`, over points along all of them.
fn nearest(sk: &solidcraft_sketch::Sketch, made: &[String], sources: &[&str]) -> f64 {
    let along = |id: &str, steps: usize| {
        let pieces = sk.exact_pieces(sk.curve_index(id).unwrap());
        pieces.iter().flat_map(|piece| (0..=steps).map(move |k| piece.point_at(k as f64 / steps as f64))).collect::<Vec<Vec2>>()
    };
    let sources: Vec<Vec2> = sources.iter().flat_map(|id| along(id, 2000)).collect();
    let made = made.iter().flat_map(|id| along(id, 16));
    made.flat_map(|p| sources.iter().map(move |q| q.dist(p))).fold(f64::INFINITY, f64::min)
}

#[test]
fn offset_chain_follows_construction_lines_but_skips_unpicked_tangent_handles() {
    let mut s = new_sketch();
    let points = json!([[12.5, -3.25], [22.5, 0], [32.5, -3.25]]);
    run(&mut s, "sketch.spline.fit_point", json!({"points": points, "construction": true}));
    run(&mut s, "sketch.spline.handles", json!({"curve": "s1"}));
    let offset = |s: &Session, chain: bool| {
        let mut trial = s.scratch();
        run(&mut trial, "sketch.offset", json!({"curves": ["s1"], "distance": 0.5, "chain": chain}));
        sketch(&trial)
    };
    assert_eq!(offset(&s, true), offset(&s, false));
    // Picking the first handle explicitly still asks for a chain that reverses at p1.
    let error = s.execute("sketch.offset", &json!({"curves": ["s1", "h1"], "distance": 0.5})).unwrap_err();
    assert!(error.to_string().contains("turns back on itself"), "{error}");

    run(&mut s, "sketch.line", json!({"points": ["p3", [42.5, -6.5]], "construction": true, "ids": ["tail"], "infer": false}));
    assert_eq!(offset(&s, true).freeform_chain_offsets[0].sources, [("s1".to_string(), true), ("tail".to_string(), true)]);
}

/// #37106: Chain passes over a construction line that ends where the picked construction spline ends
/// and also crosses it. Picked too, the line is part of the chain as before. A construction line
/// that only goes on from the spline's end is still taken along.
#[test]
fn offset_chain_passes_over_a_helper_line_that_crosses_the_spline() {
    // How many sources the offset records on both sides, how many of them are the line, and how
    // near the offset comes to the spline and the line.
    let offset = |line: Value, pick_line: bool| {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": line, "construction": true, "ids": ["helper"]}));
        let points = json!([[0, 40], [-6, 40], [0, 68], [6, 68], [0, 96]]);
        let made = run(&mut s, "sketch.spline.control_point", json!({"points": points, "construction": true, "connect": false}));
        let mut picks = ids(&made["curves"]);
        let spline = picks[0].clone();
        picks.extend(pick_line.then(|| "helper".to_string()));
        let out = run(&mut s, "sketch.offset", json!({"curves": picks, "distance": 1, "symmetric": true}));
        let sk = sketch(&s);
        let chained = sk.freeform_chain_offsets.iter().flat_map(|o| &o.sources).map(|(id, _)| id.clone());
        let sources: Vec<String> = sk.freeform_offsets.iter().map(|o| o.source.clone()).chain(chained).collect();
        let near = nearest(&sk, &ids(&out["curves"]), &[&spline, "helper"]);
        (sources.len(), sources.iter().filter(|id| *id == "helper").count(), near)
    };
    let (sources, lines, _) = offset(json!([[0, 0], [0, 96]]), false);
    assert_eq!((sources, lines), (2, 0), "the spline alone, once on each side");
    // The spline crosses the line, so no one curve is 1 mm from both. The offset of the two is cut
    // where one comes too near the other, and every piece keeps the distance from both.
    let (sources, lines, near) = offset(json!([[0, 0], [0, 96]]), true);
    assert_eq!((sources, lines), (4, 2), "picked, the line is not left out");
    assert!((near - 1.0).abs() < solidcraft_sketch::OFFSET_TOLERANCE, "{near}");
    let (sources, lines, _) = offset(json!([[0, 96], [-20, 130]]), false);
    assert_eq!((sources, lines), (4, 2), "a line that goes on from the end is taken along");
}

/// #37106: where a helper line that crosses the outline and one other construction curve meet it,
/// the chain ends there as before: it does not go on along the other one.
#[test]
fn offset_chain_ends_at_a_corner_where_a_helper_line_and_another_curve_meet() {
    let mut s = new_sketch();
    let control = json!([[0, 0], [6.40413, -1.0752], [9.39169, 3.79072], [13.65803, 6.43296], [17.3917, 10.00148]]);
    run(&mut s, "sketch.spline.control_point", json!({"points": control, "construction": true, "connect": false}));
    let fit = json!([[17.3917, 10.00148], [21.90017, 15.99986], [28.33553, 19.66404], [30.62413, 28.35157], [39.89646, 28.57904]]);
    run(&mut s, "sketch.spline.fit_point", json!({"points": fit, "construction": true, "connect": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [56.54355, 39.17019]], "construction": true}));
    let line = run(&mut s, "sketch.line", json!({"points": [[17.3917, 10.00148], [31.46243, 22.33655]], "construction": true}));
    let made = run(&mut s, "sketch.offset", json!({"curves": ids(&line["curves"]), "distance": -0.2, "chain": true}));
    assert_eq!(ids(&made["curves"]).len(), 1, "the picked line alone: {made}");
}

/// #37106: a picked construction curve that crosses the first pick is not passed over, whichever
/// way the shape could close without it.
#[test]
fn offset_chain_never_leaves_out_a_picked_curve_that_crosses_the_first() {
    let mut s = new_sketch();
    let sides = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 10], [0, 10], [0, 0]], "construction": true}));
    let points = json!([[10, 0], [8, -10], [5, 5], [0, 10]]);
    let made = run(&mut s, "sketch.spline.control_point", json!({"points": points, "construction": true, "connect": false}));
    let (side, spline) = (ids(&sides["curves"])[0].clone(), ids(&made["curves"])[0].clone());
    let sk = sketch(&s);
    let at = |id: &str| sk.curve_index(id).unwrap();
    let pool: Vec<usize> = (0..sk.curves.len()).collect();
    let (order, closed, strays) = chain(&sk, at(&side), &pool, &[at(&side), at(&spline)]);
    assert!(closed && order.iter().any(|(c, _)| *c == at(&spline)), "{order:?}");
    assert!(strays.is_empty(), "{strays:?}");
}

/// #29333: `construction: true` makes every offset curve construction, on both sides and in every
/// instance, so the offsets add no profile. The curves stay construction when the distance
/// changes and the offset is rebuilt. Without it, the offset curves are normal geometry.
#[test]
fn offset_with_construction_makes_construction_curves_that_stay_after_a_distance_change() {
    let mut s = new_sketch();
    let sides = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}))["curves"]);
    let r = run(&mut s, "sketch.offset", json!({"curves": [sides[0]], "distance": 2, "distance2": 3, "instances": 2, "construction": true}));
    let made = ids(&r["curves"]);
    assert_eq!(made.len(), 16, "{r}");
    let all_construction = |s: &Session| {
        let sk = sketch(s);
        made.iter().all(|id| sk.curves[sk.curve_index(id).unwrap()].construction)
    };
    assert!(all_construction(&s), "{r}");
    assert!(sides.iter().all(|id| !sketch(&s).curves[sketch(&s).curve_index(id).unwrap()].construction));
    assert_eq!(profiles(&s), [400.0]);
    let param = r["param"].as_str().unwrap().to_string();
    assert_eq!(run(&mut s, "parameters.change", json!({"name": param, "expression": 1}))["errors"], json!([]));
    assert!(all_construction(&s), "the curves stay construction when the offset is rebuilt");
    assert_eq!(profiles(&s), [400.0]);

    let mut s = new_sketch();
    let sides = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}))["curves"]);
    let r = run(&mut s, "sketch.offset", json!({"curves": [sides[0]], "distance": 2}));
    let sk = sketch(&s);
    assert!(ids(&r["curves"]).iter().all(|id| !sk.curves[sk.curve_index(id).unwrap()].construction), "{r}");
}

/// #29333: a construction offset of a rounded square 3 mm in has no corner arcs, because the
/// 2 mm fillets shrink away. At 1 mm the arcs come back, and they are construction too, like the
/// sides.
#[test]
fn construction_offset_corner_arcs_that_come_back_are_construction() {
    let mut s = new_sketch();
    let sides = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}))["curves"]);
    for i in 0..4 {
        run(&mut s, "sketch.fillet", json!({"a": sides[i], "b": sides[(i + 1) % 4], "radius": 2}));
    }
    let r = run(&mut s, "sketch.offset", json!({"curves": [sides[0]], "distance": 3, "side": [0, 0], "construction": true}));
    let live = |s: &Session| {
        let sk = sketch(s);
        let topology = sk.offsets.iter().find_map(|o| o.topology.clone()).expect("a topology offset");
        topology
            .roles
            .iter()
            .filter(|role| !role.retired)
            .map(|role| {
                let curve = &sk.curves[sk.curve_index(&role.output).unwrap()];
                (matches!(curve.kind, CurveKind::Arc { .. }), curve.construction)
            })
            .collect::<Vec<_>>()
    };
    let before = live(&s);
    assert!(before.iter().all(|(arc, construction)| !arc && *construction), "{r}: {before:?}");
    let param = r["param"].as_str().unwrap().to_string();
    assert_eq!(run(&mut s, "parameters.change", json!({"name": param, "expression": 1}))["errors"], json!([]));
    let after = live(&s);
    assert_eq!(after.iter().filter(|(arc, _)| *arc).count(), 4, "{after:?}");
    assert!(after.iter().all(|(_, construction)| *construction), "{after:?}");
}

#[test]
fn offset_leaves_out_only_a_curve_on_a_corner_of_a_shape_the_picks_close() {
    let (mut s, [arc, top, right, bottom, left]) = arch();
    // A rectangle and a circle apart from the arch, and a construction line on its corners.
    let apart = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, -20], "p1": [50, 0]}))["curves"]);
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [40, 20], "radius": 5}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[-10, 0], [10, -20]], "construction": true, "ids": ["diagonal"]}));
    let diagonal = "diagonal".to_string();
    let sk = sketch(&s);
    let out = |picks: &[&String], id: &str, chain: bool| {
        let picks: Vec<String> = picks.iter().map(|s| s.to_string()).collect();
        super::offset_leaves_out(&sk, &picks, id, chain)
    };
    // Picks that close nothing leave nothing out.
    for id in [&arc, &top, &right, &bottom, &left] {
        assert!(!out(&[], id, true), "{id}");
        assert!(!out(&[&left], id, true), "{id}: one side stops at the arc's feet");
    }
    // The left and top lines close the rectangle: the arc meets it, its own lines belong to it.
    assert!(out(&[&left, &top], &arc, true));
    assert!(out(&[&arc, &right], &top, true));
    for id in [&left, &top, &right, &bottom] {
        assert!(!out(&[&left, &top], id, true), "{id}");
    }
    // Nothing apart from the closed shape is left out, and several closed shapes each keep their
    // own strays out, whichever was picked first.
    for id in apart.iter().chain([&circle, &diagonal]) {
        assert!(!out(&[&left, &top], id, true), "{id}");
    }
    assert!(!out(&[&circle], &arc, true), "a circle has no corner to meet");
    assert!(out(&[&apart[0], &circle, &left, &top], &arc, true));
    assert!(out(&[&left, &top, &apart[0], &circle], &arc, true));
    // Without Chain only the picks make the shape.
    assert!(!out(&[&arc, &right], &top, false));
    assert!(out(&[&left, &top, &right, &bottom], &arc, false));
    assert!(!out(&[&left, &top, &right, &bottom], &apart[0], false));
    // Hostile picks: unknown ids are ignored.
    assert!(!out(&[&"nope".to_string()], &arc, true));
    assert!(!out(&[&left, &top], "nope", true));
}

#[test]
fn explicit_freeform_break_preserves_exact_geometry_and_undo() {
    for (command, params) in [
        ("sketch.spline.control_point", json!({"points": [[0,0], [0,12], [20,12], [20,0]], "connect": false})),
        ("sketch.spline.control_point_5", json!({"points": [[0,0], [0,12], [5,20], [12,20], [20,12], [20,0]], "connect": false})),
        ("sketch.spline.fit_point", json!({"points": [[0,0], [6,12], [14,8], [20,0]], "connect": false})),
        ("sketch.conic", json!({"start": [0,0], "end": [20,0], "apex": [10,20], "rho": 0.65, "connect": false})),
    ] {
        let mut s = new_sketch();
        let id = ids(&run(&mut s, command, params)["curves"])[0].clone();
        let before = sketch(&s);
        let exact = before.exact_segs(before.curve_index(&id).unwrap()).unwrap();
        let a = exact.first().unwrap().point_at(0.25);
        let b = exact.last().unwrap().point_at(0.75);
        let out = run(&mut s, "sketch.break", json!({"curve": id, "points": [b, a, a]}));
        assert!(ids(&out["curves"]).len() >= 3, "{command}: {out}");
        let after = sketch(&s);
        let segs: Vec<_> = after.curves.iter().enumerate().flat_map(|(i, _)| after.exact_segs(i).unwrap_or_default()).collect();
        for old in &exact {
            for k in 0..=40 {
                let q = old.point_at(k as f64 / 40.0);
                let d = segs.iter().map(|seg| seg.point_at(seg.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min);
                assert!(d < 1e-6, "{command}: geometry moved {d} at {q:?}");
            }
        }
        let encoded = serde_json::to_value(&after).unwrap();
        let restored: solidcraft_sketch::Sketch = serde_json::from_value(encoded).unwrap();
        assert_eq!(restored.curves.len(), after.curves.len());
        run(&mut s, "edit.undo", json!({}));
        assert!(sketch(&s).curve_index(&id).is_some());
    }
}

#[test]
fn explicit_ellipse_break_keeps_closed_profile() {
    let mut s = new_sketch();
    let id = ids(&run(&mut s, "sketch.ellipse", json!({"center": [0,0], "major": [10,0], "minor": [0,4]}))["curves"])[0].clone();
    let area = profiles(&s)[0];
    // Two distinct places: two pieces. The quarter from (10, 0) to (0, 4) stays one conic; the
    // other three quarters are one rational spline, not three conics.
    let out = run(&mut s, "sketch.break", json!({"curve": id, "points": [[10,0], [0,4], [10,0]]}));
    assert_eq!(ids(&out["curves"]).len(), 2, "{out}");
    let after = sketch(&s);
    let kinds: Vec<&CurveKind> = after.curves.iter().filter(|c| !c.construction).map(|c| &c.kind).collect();
    assert_eq!(kinds.iter().filter(|k| matches!(k, CurveKind::Conic { .. })).count(), 1, "{kinds:?}");
    assert_eq!(
        kinds.iter().filter(|k| matches!(k, CurveKind::Spline { control: true, degree: 2, nurbs: Some(n), .. } if !n.weights.is_empty())).count(),
        1,
        "{kinds:?}"
    );
    assert_eq!(profiles(&s).len(), 1);
    assert!((profiles(&s)[0] - area).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    let original = sketch(&s);
    let q = original.exact_segs(original.curve_index(&id).unwrap()).unwrap()[0].point_at(0.4);
    let out = run(&mut s, "sketch.break", json!({"curve": id, "points": [q]}));
    assert_eq!(ids(&out["curves"]).len(), 1, "a single cut opens the ellipse into one curve: {out}");
    assert_eq!(profiles(&s).len(), 1);
    assert!((profiles(&s)[0] - area).abs() < 1e-6);
}

/// Break at given places and Trim keep each interval of a spline or an ellipse as one exact curve,
/// never one curve per Bezier span or per quarter of the ellipse.
#[test]
fn break_and_trim_keep_each_interval_one_curve() {
    // A 4-span fit spline broken at one place: two control splines that trace it exactly.
    for (command, params) in [
        ("sketch.spline.fit_point", json!({"points": [[0,0], [10,5], [20,-3], [30,4], [40,0]], "connect": false})),
        ("sketch.spline.control_point", json!({"points": [[0,0], [10,5], [20,-3], [30,4], [40,0]], "connect": false})),
    ] {
        let mut s = new_sketch();
        let id = ids(&run(&mut s, command, params)["curves"])[0].clone();
        let before = sketch(&s);
        let exact = before.exact_segs(before.curve_index(&id).unwrap()).unwrap();
        assert!(exact.len() >= 2, "{command}: the test needs several spans");
        let q = exact[exact.len() / 2].point_at(0.3);
        let out = run(&mut s, "sketch.break", json!({"curve": id, "points": [q]}));
        let pieces = ids(&out["curves"]);
        assert_eq!(pieces.len(), 2, "{command}: one place, two pieces: {out}");
        let after = sketch(&s);
        let segs: Vec<_> = pieces.iter().flat_map(|p| after.exact_segs(after.curve_index(p).unwrap()).unwrap()).collect();
        for old in &exact {
            for k in 0..=40 {
                let p = old.point_at(k as f64 / 40.0);
                let d = segs.iter().map(|seg| seg.point_at(seg.closest_param(p)).dist(p)).fold(f64::INFINITY, f64::min);
                assert!(d < 1e-9, "{command}: geometry moved {d} at {p:?}");
            }
        }
    }
    // An ellipse trimmed by a line across it: what is left, three quarters and more, is one curve.
    let mut s = new_sketch();
    let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [20, 0], "major": [35, 0], "minor_radius": 6}))["curves"])[0].clone();
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[25, -20], [25, 20]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.trim", json!({"curve": e, "at": [35, 0]}));
    let sk = sketch(&s);
    let left: Vec<_> = sk.curves.iter().filter(|c| !c.construction && c.id != l).collect();
    assert_eq!(left.len(), 1, "{left:?}");
    let piece = sk.curve_index(&left[0].id).unwrap();
    for q in sk.polyline(piece) {
        let ellipse = ((q.x - 20.0) / 15.0).det_powi(2) + (q.y / 6.0).det_powi(2);
        assert!((ellipse - 1.0).abs() < 1e-9 && q.x < 25.0 + 1e-9, "{q:?} is off the kept part of the ellipse");
    }
}

/// A piece of a cubic spline that Break or Trim keeps holds as few control points as its
/// smoothness allows: a fit point spline and a uniform control point spline are both twice
/// continuous at their inner knots, so a piece over `s` spans is the cubic B-spline with single
/// inner knots, `s + 3` control points (it was the Bezier form, `3 s + 1`: 10 points for a piece
/// over three spans and a bit). It is still the spline exactly (to 1e-9 mm).
#[test]
fn a_broken_spline_piece_keeps_no_joint_it_does_not_need() {
    for (command, params) in [
        ("sketch.spline.fit_point", json!({"points": [[0,0], [10,5], [20,-3], [30,4], [40,0]], "connect": false})),
        ("sketch.spline.control_point", json!({"points": [[0,0], [10,5], [20,-3], [30,4], [40,0], [50, 6]], "connect": false})),
    ] {
        let mut s = new_sketch();
        let id = ids(&run(&mut s, command, params)["curves"])[0].clone();
        let before = sketch(&s);
        let exact = before.exact_segs(before.curve_index(&id).unwrap()).unwrap();
        let q = exact[exact.len() / 2].point_at(0.3);
        let out = run(&mut s, "sketch.break", json!({"curve": id, "points": [q]}));
        let after = sketch(&s);
        for piece in ids(&out["curves"]) {
            let ci = after.curve_index(&piece).unwrap();
            let CurveKind::Spline { pts, degree: 3, nurbs, .. } = &after.curves[ci].kind else { panic!("{command}: a cubic spline: {out}") };
            let spans = after.exact_segs(ci).unwrap().len();
            assert_eq!(pts.len(), spans + 3, "{command}: {} control points over {spans} spans ({nurbs:?})", pts.len());
            for seg in after.exact_segs(ci).unwrap() {
                for k in 0..=40 {
                    let p = seg.point_at(k as f64 / 40.0);
                    let d = exact.iter().map(|old| old.point_at(old.closest_param(p)).dist(p)).fold(f64::INFINITY, f64::min);
                    assert!(d < 1e-9, "{command}: the piece is off the spline by {d} at {p:?}");
                }
            }
        }
    }
}

#[test]
fn explicit_break_rejects_bad_points_atomically_and_merges_duplicates() {
    for freeform in [false, true] {
        let mut s = new_sketch();
        let out = if freeform {
            run(&mut s, "sketch.spline.control_point", json!({"points": [[0,0], [0,10], [20,10], [20,0]], "connect": false}))
        } else {
            run(&mut s, "sketch.line", json!({"points": [[0,0], [20,0]], "connect": false}))
        };
        let id = ids(&out["curves"])[0].clone();
        let before = serde_json::to_value(sketch(&s)).unwrap();
        for points in [json!([]), json!("wrong"), json!([[8, 4], ["bad", 0]]), json!([[0, 0]]), json!([[1e20, 0]]), json!(vec![[10, 5]; 1001])] {
            assert!(s.execute("sketch.break", &json!({"curve": id, "points": points})).is_err());
            assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before);
        }
        let out = run(&mut s, "sketch.break", json!({"curve": id, "points": [[10,7], [10,7]]}));
        assert_eq!(ids(&out["curves"]).len(), 2, "{out}");
    }
}

/// An axis line moved, turned or scaled on its own takes its ellipse and the other axis along,
/// as a drag of the same line does, instead of pulling away from the ellipse.
#[test]
fn an_ellipse_axis_moved_turned_or_scaled_alone_takes_its_ellipse_along() {
    for (cmd, params, centre, major) in [
        ("sketch.move", json!({"translate": [0, 30]}), Vec2::new(0.0, 30.0), Vec2::new(20.0, 30.0)),
        ("sketch.move", json!({"angle": 90, "center": [0, 0]}), Vec2::ZERO, Vec2::new(0.0, 20.0)),
        ("sketch.scale", json!({"base": [0, 0], "factor": 2}), Vec2::ZERO, Vec2::new(40.0, 0.0)),
        ("sketch.transform", json!({"translate": [5, 0]}), Vec2::new(5.0, 0.0), Vec2::new(25.0, 0.0)),
    ] {
        for which in ["major", "minor"] {
            let mut s = new_sketch();
            let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8}))["curves"])[0].clone();
            let sk = sketch(&s);
            let Some((Some((major_line, _)), Some((minor_line, ..)))) = sk.ellipse_axis_lines(sk.curve_index(&e).unwrap()) else {
                panic!("its axes")
            };
            let axis = sk.curves[if which == "major" { major_line } else { minor_line }].id.clone();
            let mut p = params.clone();
            p["entities"] = json!([axis]);
            let r = run(&mut s, cmd, p);
            assert_eq!(r["sketch"]["solved"], json!(true), "{cmd} {params} {which}: {r}");
            let sk = sketch(&s);
            let ei = sk.curve_index(&e).unwrap();
            let CurveKind::Ellipse { c, m, .. } = sk.curves[ei].kind else { panic!("an ellipse") };
            assert!(sk.point(c).unwrap().dist(centre) < 1e-6, "{cmd} {params} {which}: the ellipse's centre follows: {:?}", sk.point(c));
            assert!(sk.point(m).unwrap().dist(major) < 1e-6, "{cmd} {params} {which}: its major end follows: {:?}", sk.point(m));
            assert!(sk.ellipse_axis_lines(ei).is_some_and(|(a, b)| a.is_some() && b.is_some()), "{cmd} {params} {which}: still its axes");
            assert!(ids(&r["curves"]).contains(&e), "{cmd} {params} {which}: the reply lists the ellipse: {r}");
        }
    }
}

/// An ellipse moved, turned or scaled on its own takes its axes along, as a drag does: they
/// stay its axes and nothing is left failing.
#[test]
fn an_ellipse_moved_turned_or_scaled_alone_takes_its_axes_along() {
    // With the minor axis deleted, the major axis that is left still goes along.
    let mut s = new_sketch();
    let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8}))["curves"])[0].clone();
    let minor = sketch(&s).curves.iter().rev().find(|c| matches!(c.kind, CurveKind::Line { .. })).unwrap().id.clone();
    run(&mut s, "sketch.delete", json!({"entities": [minor]}));
    let r = run(&mut s, "sketch.move", json!({"entities": [e], "translate": [0, 30]}));
    assert_eq!(r["sketch"]["solved"], json!(true), "{r}");
    let sk = sketch(&s);
    let (major, _) = sk.ellipse_axis_lines(sk.curve_index(&e).unwrap()).and_then(|(major, _)| major).expect("its major axis");
    let CurveKind::Line { a, b } = sk.curves[major].kind else { panic!("a line") };
    assert!(sk.point(a).unwrap().dist(Vec2::new(-20.0, 30.0)) < 1e-6 && sk.point(b).unwrap().dist(Vec2::new(20.0, 30.0)) < 1e-6);
    assert!(ids(&r["curves"]).contains(&sk.curves[major].id), "the reply lists the axis moved: {r}");
    for (cmd, params, centre, major) in [
        ("sketch.move", json!({"translate": [0, 30]}), Vec2::new(0.0, 30.0), Vec2::new(20.0, 30.0)),
        ("sketch.move", json!({"angle": 90, "center": [0, 0]}), Vec2::ZERO, Vec2::new(0.0, 20.0)),
        ("sketch.scale", json!({"base": [0, 0], "factor": 2}), Vec2::ZERO, Vec2::new(40.0, 0.0)),
        ("sketch.transform", json!({"translate": [5, 0]}), Vec2::new(5.0, 0.0), Vec2::new(25.0, 0.0)),
    ] {
        let mut s = new_sketch();
        let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8}))["curves"])[0].clone();
        let mut p = params.clone();
        p["entities"] = json!([e]);
        let r = run(&mut s, cmd, p);
        assert_eq!(r["sketch"]["solved"], json!(true), "{cmd} {params}: {r}");
        let sk = sketch(&s);
        let ei = sk.curve_index(&e).unwrap();
        let Some((Some((major_line, opposite)), Some((minor_line, n1, n2)))) = sk.ellipse_axis_lines(ei) else {
            panic!("{cmd} {params}: still its axes")
        };
        let CurveKind::Ellipse { m, .. } = sk.curves[ei].kind else { panic!("an ellipse") };
        let ends: Vec<Vec2> = [m, opposite, n1, n2].iter().map(|q| sk.point(*q).unwrap()).collect();
        assert!(ends[0].dist(major) < 1e-6 && ends[1].dist(centre * 2.0 - major) < 1e-6, "{cmd} {params}: the major axis follows: {ends:?}");
        assert!(((ends[2] + ends[3]) * 0.5).dist(centre) < 1e-6, "{cmd} {params}: the minor axis follows: {ends:?}");
        let listed = ids(&r["curves"]);
        for l in [major_line, minor_line] {
            assert!(listed.contains(&sk.curves[l].id), "{cmd} {params}: the reply lists the axis lines: {r}");
        }
    }
}

#[test]
fn analytic_trim_and_break_use_freeform_cutters() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[-5,5], [25,5]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0,0], [0,10], [20,10], [20,0]], "connect": false}));
    let out = run(&mut s, "sketch.break", json!({"curve": line, "at": [10,5]}));
    assert_eq!(ids(&out["curves"]).len(), 3, "{out}");
    let sk = sketch(&s);
    for id in ids(&out["curves"]) {
        let shape = sk.shape(sk.curve_index(&id).unwrap()).unwrap();
        assert!(matches!(shape, solidcraft_sketch::Shape::Line { a, b } if (a.y - 5.0).abs() < 1e-6 && (b.y - 5.0).abs() < 1e-6));
    }

    let mut s = new_sketch();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0,0], "radius": 5}))["curves"])[0].clone();
    run(&mut s, "sketch.ellipse", json!({"center": [0,0], "major": [8,0], "minor": [0,3]}));
    // Picked 15 degrees round from where the major axis crosses the circle: the piece from the
    // axis to the ellipse's crossing goes, the rest stays. Its construction axes cut too (see
    // the next test).
    run(&mut s, "sketch.trim", json!({"curve": circle, "at": [4.8296,1.2941]}));
    let sk = sketch(&s);
    let ci = sk.curve_index(&circle).unwrap();
    let CurveKind::Arc { a, b, .. } = sk.curves[ci].kind else { panic!("{:?}", sk.curves[ci].kind) };
    let crossing = Vec2::new((25.0f64 - 351.0 / 55.0).sqrt(), (351.0f64 / 55.0).sqrt());
    let mut ends = [sk.point(a).unwrap(), sk.point(b).unwrap()];
    ends.sort_by(|p, q| p.y.total_cmp(&q.y));
    assert!(ends[0].dist(Vec2::new(5.0, 0.0)) < 1e-6 && ends[1].dist(crossing) < 1e-6, "{ends:?}");
    let shape = sk.shape(ci).unwrap();
    assert!(shape.dist(Vec2::new(-5.0, 0.0)) < 1e-6 && shape.dist(Vec2::new(4.8296, -1.2941)) < 1e-3);
    assert!(shape.dist(Vec2::new(4.8296, 1.2941)) > 0.5);
}

/// #34203: Trim on a spline in a large sketch was refused with "intersection work limit
/// exceeded": every short line of the sketch was tested against each span of the spline along its
/// whole infinite line, so lines that never meet the spline used up the limit. Those lines are
/// passed over now, and the trim cuts where it does with no other lines in the sketch.
#[test]
fn trim_on_a_spline_in_a_large_sketch_passes_over_lines_far_from_it() {
    let trimmed = |band: usize, above: usize| {
        let mut s = new_sketch();
        let points: Vec<[f64; 2]> = (0..40).map(|i| [10.0 * i as f64, if i % 2 == 0 { -10.0 } else { 10.0 }]).collect();
        let spline = ids(&run(&mut s, "sketch.spline.control_point", json!({"points": points, "connect": false}))["curves"])[0].clone();
        run(&mut s, "sketch.line", json!({"points": [[105, -30], [105, 30]], "connect": false}));
        // Short lines that do not touch the spline: `band` inside its height, `above` over it.
        for (n, low) in [(band, -4.0), (above, 96.0)] {
            for i in 0..n {
                let (x, y) = (1000.0 + 5.0 * (i % 20) as f64, low + 8.0 * i as f64 / n as f64);
                run(&mut s, "sketch.line", json!({"points": [[x, y], [x + 2.0, y]], "connect": false}));
            }
        }
        match s.execute("sketch.trim", &json!({"curve": spline, "at": [52, 3]})) {
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
        let sk = sketch(&s);
        Ok((0..sk.curves.len()).filter(|&ci| sk.curves[ci].kind.is_freeform()).map(|ci| format!("{:?}", sk.exact_segs(ci))).collect::<Vec<_>>())
    };
    let alone = trimmed(0, 0).unwrap();
    assert_eq!(alone.len(), 1, "one spline piece is left: {alone:?}");
    for (band, above) in [(400, 0), (0, 1000), (400, 1000)] {
        assert_eq!(trimmed(band, above).as_ref(), Ok(&alone), "{band} lines in the band, {above} above it");
    }
}

/// #15619: two crossing lines trimmed back to a corner hold it with one Coincident. The first
/// trim pins its new end on the other line; the second joins the ends, and that pin goes.
#[test]
fn two_crossing_lines_trimmed_to_a_corner_keep_one_constraint_there() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points": [[-5, 0], [10, 0]], "connect": false}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points": [[0, -5], [0, 10]], "connect": false}))["curves"])[0].clone();
    let at_corner = |s: &Session| -> Vec<ConstraintKind> {
        let sk = sketch(s);
        let near = |p: usize| sk.point(p).is_some_and(|q| q.dist(Vec2::new(0.0, 0.0)) < 1e-6);
        sk.constraints
            .iter()
            .filter(|k| match k.kind {
                ConstraintKind::Coincident { p, q } => near(p) || near(q),
                ConstraintKind::PointOnCurve { p, .. } => near(p),
                _ => false,
            })
            .map(|k| k.kind.clone())
            .collect()
    };
    run(&mut s, "sketch.trim", json!({"curve": a, "at": [-3, 0]}));
    let first = at_corner(&s);
    assert!(matches!(first.as_slice(), [ConstraintKind::PointOnCurve { .. }]), "the first trim pins the end on the other line: {first:?}");
    run(&mut s, "sketch.trim", json!({"curve": b, "at": [0, -3]}));
    let second = at_corner(&s);
    assert!(matches!(second.as_slice(), [ConstraintKind::Coincident { .. }]), "one Coincident holds the corner: {second:?}");
    // Two free lines have 8 degrees of freedom; the corner takes 2.
    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], 6);
}

/// #15619: a trim that drops a Point On Curve at a corner still moves an end tangency recorded
/// after it onto the piece that keeps that end (the drop shifts every constraint after it).
#[test]
fn trim_dropping_a_corner_point_on_curve_keeps_a_later_end_tangent() {
    let mut s = new_sketch();
    run(&mut s, "sketch.arc.center_point", json!({"center": [5, 10], "start": [10, 10], "end": [0, 10]}));
    let v = ids(&run(&mut s, "sketch.line", json!({"points": [[0, -5], "a1.end"], "connect": false}))["curves"])[0].clone();
    let h = ids(&run(&mut s, "sketch.line", json!({"points": [[-5, 0], [10, 0]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[-5, 5], [5, 5]], "connect": false}));
    // The Point On Curve at the corner comes first, the Tangent after it.
    run(&mut s, "sketch.trim", json!({"curve": h, "at": [-3, 0]}));
    let tangent = run(&mut s, "sketch.constraint.tangent", json!({"a": v, "b": "a1"}))["constraint"].as_str().unwrap().to_string();
    // The middle of the vertical line goes; its top piece keeps the end on the arc.
    run(&mut s, "sketch.trim", json!({"curve": v, "at": [0, 2.5]}));
    let sk = sketch(&s);
    let at = |p: usize, x: f64, y: f64| sk.point(p).is_some_and(|q| q.dist(Vec2::new(x, y)) < 1e-6);
    let top = sk.curves.iter().position(|c| matches!(c.kind, CurveKind::Line { a, b } if at(a, 0.0, 10.0) || at(b, 0.0, 10.0))).unwrap();
    let arc = sk.curve_index("a1").unwrap();
    assert!(
        sk.constraints
            .iter()
            .any(|k| k.id == tangent && matches!(k.kind, ConstraintKind::Tangent { a, b } if (a, b) == (top, arc) || (a, b) == (arc, top))),
        "the tangent follows the top piece: {:?}",
        sk.constraints
    );
    assert!(
        !sk.constraints.iter().any(|k| matches!(k.kind, ConstraintKind::PointOnCurve { p, .. } if at(p, 0.0, 0.0))),
        "the corner's Point On Curve goes: {:?}",
        sk.constraints
    );
}

/// An ellipse's own axes do not cut it (they end on it, where a Center Rectangle's diagonals end
/// at its corners): a lone ellipse trims away whole, its axes staying as when it is deleted, and
/// a trim of its outline stops where a line crosses, not at an axis end.
#[test]
fn an_ellipse_s_own_axes_do_not_cut_it() {
    let mut s = new_sketch();
    let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8}))["curves"])[0].clone();
    run(&mut s, "sketch.trim", json!({"curve": e, "at": [0, 8]}));
    let sk = sketch(&s);
    assert!(sk.curves.iter().all(|c| c.construction), "the whole ellipse goes: {:?}", sk.curves);
    assert_eq!(sk.curves.len(), 2, "its two axes stay");

    let mut s = new_sketch();
    let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[10, -10], [10, 10]], "connect": false}));
    // Clicked 10 degrees round from the major end: the cap right of the line goes, from one
    // crossing to the other, past the major end.
    let at = Vec2::new(20.0 * 10f64.to_radians().det_cos(), 8.0 * 10f64.to_radians().det_sin());
    run(&mut s, "sketch.trim", json!({"curve": e, "at": [at.x, at.y]}));
    let sk = sketch(&s);
    let left: Vec<usize> =
        (0..sk.curves.len()).filter(|i| !sk.curves[*i].construction && !matches!(sk.curves[*i].kind, CurveKind::Line { .. })).collect();
    // What is left of the ellipse comes back as one curve; the trim must leave some.
    assert!(!left.is_empty(), "part of the ellipse is left: {:?}", sk.curves);
    for i in left {
        let right = sk.polyline(i).iter().map(|q| q.x).fold(f64::MIN, f64::max);
        assert!(right < 10.0 + 1e-6, "{}: what is left stays left of the line, reaching x = {right}", sk.curves[i].id);
    }
}

/// An ellipse's construction axes cut a trim, as a Center Rectangle's construction diagonals
/// do: a line inside the ellipse trims back to the minor axis, one inside the rectangle to the
/// diagonals.
#[test]
fn an_ellipse_s_axes_cut_as_a_center_rectangle_s_diagonals_do() {
    // What is left of the line at y = 1, as x ranges.
    let lines = |s: &Session| {
        let sk = sketch(s);
        let mut ends: Vec<[f64; 2]> = sk
            .curves
            .iter()
            .filter_map(|c| match c.kind {
                CurveKind::Line { a, b } => {
                    let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
                    (close(a.y, 1.0) && close(b.y, 1.0)).then(|| [a.x.min(b.x), a.x.max(b.x)])
                }
                _ => None,
            })
            .collect();
        ends.sort_by(|x, y| x[0].total_cmp(&y[0]));
        ends
    };
    let mut s = new_sketch();
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8}));
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[-3, 1], [3, 1]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.trim", json!({"curve": line, "at": [1, 1]}));
    let ends = lines(&s);
    assert!(ends.len() == 1 && close(ends[0][0], -3.0) && close(ends[0][1], 0.0), "{ends:?}");

    // Extend stops at them too: a line inside the ellipse reaches the minor axis, not the outline.
    let mut s = new_sketch();
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8}));
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[-6, 1], [-3, 1]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.extend", json!({"curve": line, "at": [-3, 1]}));
    let ends = lines(&s);
    assert!(ends.len() == 1 && close(ends[0][0], -6.0) && close(ends[0][1], 0.0), "{ends:?}");

    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [20, 8]}));
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[-3, 1], [3, 1]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.trim", json!({"curve": line, "at": [1, 1]}));
    let ends = lines(&s);
    assert!(ends.len() == 2 && close(ends[0][1], -2.5) && close(ends[1][0], 2.5), "{ends:?}");
}

/// #10851: an endpoint's tangent must stay with the arc piece that owns that endpoint,
/// including when the endpoints are separate points joined by a Coincident constraint.
#[test]
fn trim_keeps_endpoint_tangency_on_its_arc_piece() {
    for path in [false, true] {
        for separate in [false, true] {
            for at_start in [false, true] {
                for reverse in [false, true] {
                    let mut s = new_sketch();
                    run(&mut s, "sketch.arc.center_point", json!({"center": [0,0], "start": [50,0], "end": [-50,0]}));
                    let endpoint = if at_start { "a1.start" } else { "a1.end" };
                    let x = if at_start { 50 } else { -50 };
                    let start = if separate { json!([x, 0]) } else { json!(endpoint) };
                    run(&mut s, "sketch.line", json!({"points": [start, [x,-30]], "connect": false, "infer": false}));
                    if separate {
                        run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": endpoint}));
                    }
                    let (a, b) = if reverse { ("a1", "l1") } else { ("l1", "a1") };
                    let tangent = run(&mut s, "sketch.constraint.tangent", json!({"a": a, "b": b}))["constraint"].as_str().unwrap().to_string();
                    run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius", "value": "50"}));
                    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "30"}));
                    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["origin", "a1.start"], "mode": "horizontal"}));
                    for x in [-10, 10] {
                        run(&mut s, "sketch.line", json!({"points": [[x,40],[x,60]]}));
                    }
                    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l2", "l3"]}));
                    assert_eq!(run(&mut s, "sketch.solve", json!({}))["dof"], 1);
                    let before = sketch(&s);
                    let undo = s.undo.len();
                    let result = if path {
                        run(&mut s, "sketch.trim.path", json!({"points": [[0,45],[0,55]]}))
                    } else {
                        run(&mut s, "sketch.trim", json!({"curve": "a1", "at": [0,50]}))
                    };
                    assert_eq!(result["sketch"]["dof"], 1, "path={path}, separate={separate}, at_start={at_start}, reverse={reverse}: {result}");
                    assert_eq!(s.undo.len(), undo + 1);
                    let after = sketch(&s);
                    let ci = after.curve_index(if at_start { "a1" } else { "a3" }).unwrap();
                    let li = after.curve_index("l1").unwrap();
                    assert!(after.constraints.iter().any(
                        |k| k.id == tangent && matches!(k.kind, ConstraintKind::Tangent { a, b } if (a == ci && b == li) || (a == li && b == ci))
                    ));
                    let at = |id: &str| after.point(after.resolve_point(id).unwrap()).unwrap();
                    assert!(at(endpoint).dist(at("l1.start")) < 1e-8);
                    let radius = at("l1.start") - at("a1.center");
                    let line = at("l1.end") - at("l1.start");
                    assert!(radius.dot(line).abs() < 1e-6, "the line stays tangent to the circle");
                    run(&mut s, "edit.undo", json!({}));
                    assert_eq!(sketch(&s), before);
                    run(&mut s, "edit.redo", json!({}));
                    assert_eq!(sketch(&s), after);
                }
            }
        }
    }
}

#[test]
fn trim_keeps_or_removes_tangency_with_the_original_end() {
    for remove_tangent_end in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.arc.center_point", json!({"center": [0,0], "start": [50,0], "end": [-50,0]}));
        run(&mut s, "sketch.line", json!({"points": ["a1.end", [-50,-30]]}));
        let tangent = run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "a1"}))["constraint"].as_str().unwrap().to_string();
        run(&mut s, "sketch.line", json!({"points": [[0,40],[0,60]]}));
        let before = sketch(&s);
        let x = if remove_tangent_end { -40 } else { 40 };
        run(&mut s, "sketch.trim", json!({"curve": "a1", "at": [x,30]}));
        let after = sketch(&s);
        assert!(after.curve_index("a1").is_some(), "the original curve ID survives either end trim");
        assert_eq!(after.constraints.iter().any(|k| k.id == tangent), !remove_tangent_end);
        if !remove_tangent_end {
            let arc = after.curve_index("a1").unwrap();
            let line = after.curve_index("l1").unwrap();
            assert!(after.constraints.iter().any(|k| k.id == tangent && matches!(k.kind, ConstraintKind::Tangent { a, b } if a == line && b == arc)));
        }
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(sketch(&s), before);
    }
}

#[test]
fn trim_extend_break() {
    let mut s = new_sketch();
    // A cross: horizontal line crossed by a vertical one.
    let h = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"])[0].clone();
    let v = ids(&run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 5]]}))["curves"])[0].clone();
    // Trim the right half of the horizontal line.
    run(&mut s, "sketch.trim", json!({"curve": h, "at": [15, 0]}));
    let sk = sketch(&s);
    let sh = sk.shape(sk.curve_index(&h).unwrap()).unwrap();
    assert!(
        matches!(sh, solidcraft_sketch::Shape::Line { a, b } if a.dist(Vec2::new(0.0, 0.0)) < 1e-9 && b.dist(Vec2::new(10.0, 0.0)) < 1e-9),
        "{sh:?}"
    );
    // Trim the lower half of the vertical line: the original id survives on the upper piece.
    run(&mut s, "sketch.trim", json!({"curve": v, "at": [10, -3]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), 2);
    // Extend: a short line reaching toward the vertical one.
    let e = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 3], [4, 3]]}))["curves"])[0].clone();
    run(&mut s, "sketch.extend", json!({"curve": e, "at": [4, 3]}));
    let sk = sketch(&s);
    let end = sk.resolve_point(&format!("{e}.end")).and_then(|i| sk.point(i)).unwrap();
    assert!(end.dist(Vec2::new(10.0, 3.0)) < 1e-7, "{end:?}");
    // Break the horizontal line where... nothing crosses it inside: error.
    assert!(s.execute("sketch.break", &json!({"curve": h, "at": [5, 0]})).is_err());
    // Break the vertical at the extended line: two pieces.
    let r = run(&mut s, "sketch.break", json!({"curve": v, "at": [10, 1]}));
    assert_eq!(ids(&r["curves"]).len(), 2, "{r}");
    // A lone curve trims away entirely.
    let lone = ids(&run(&mut s, "sketch.line", json!({"points": [[50, 50], [60, 50]]}))["curves"])[0].clone();
    run(&mut s, "sketch.trim", json!({"curve": lone, "at": [55, 50]}));
    assert!(sketch(&s).curve_index(&lone).is_none());
}

/// A line that ends where an arc ends crosses it there only within the intersection's
/// tolerance: trimmed from its other end, it was cut a hair inside its own end and left a piece
/// about 1e-7 mm long (found by a local trim fuzzer). Nothing else crosses it, so it trims away.
#[test]
fn trimming_a_line_that_ends_on_an_arc_leaves_no_piece_of_no_length() {
    let mut s = new_sketch();
    let l =
        ids(&run(&mut s, "sketch.line", json!({"points": [[30, 20], [-6.10565359059288, -8.884522872474289]], "infer": false}))["curves"])[0].clone();
    run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [-8.972171771153333, -9.973571767012182], "end": format!("{l}.end"), "through": [-7.4533649085502365, -9.654220170934645]}),
    );
    run(&mut s, "sketch.trim", json!({"curve": l, "at": [30.001, 19.999]}));
    let sk = sketch(&s);
    for c in &sk.curves {
        if let Some((a, b)) = c.kind.ends().and_then(|(a, b)| sk.point(a).zip(sk.point(b))) {
            assert!(a.dist(b) > 1e-6, "{} is left {} mm long: {:?}", c.id, a.dist(b), c.kind);
        }
    }
}

/// An arc rounded into a corner, whose end is also where a line ends that touches the arc's
/// circle there: extended from that end, it stopped on the touch at its own end and added an arc
/// from that point to itself (found by a local trim fuzzer). The touch is the growing end, not a
/// stop.
#[test]
fn an_arc_extended_from_an_end_a_tangent_line_ends_on_adds_no_arc_of_no_length() {
    let mut s = new_sketch();
    for (id, p) in [
        ("sketch.line", json!({"infer": false, "points": [[-20, -20], [-10, 20]]})),
        ("sketch.arc.three_point", json!({"end": [0, 30], "start": [10, 20], "through": [-7, 7]})),
        ("sketch.line", json!({"infer": false, "points": [[-10, -30], [10, 30]]})),
        ("sketch.rectangle.two_point", json!({"p0": [-10, 30], "p1": [20, 0]})),
        ("sketch.arc.three_point", json!({"end": [0, 10], "start": [20, -30], "through": [3, 27]})),
        ("sketch.trim", json!({"at": [2.829281375022314, 26.51870311540471], "curve": "a2"})),
        ("sketch.trim", json!({"at": [-9.999, 29.999], "curve": "l6"})),
        ("sketch.fillet", json!({"point": "p1", "radius": 5})),
    ] {
        run(&mut s, id, p);
    }
    let _ = s.execute("sketch.extend", &json!({"at": [-8.670612547178429, 1.6049962723352929], "curve": "a4"}));
    let sk = sketch(&s);
    for c in &sk.curves {
        if let CurveKind::Arc { a: p, b: q, .. } = c.kind {
            let (pa, pb) = (sk.point(p).unwrap(), sk.point(q).unwrap());
            assert!(p != q && pa.dist(pb) > 1e-6, "{} runs from {pa:?} to {pb:?}: {:?}", c.id, c.kind);
        }
    }
}

/// #7410: two lines drawn as one chain share their corner point. Break at that point gives the
/// picked line its own end there: both stay in place, and each can move without the other.
#[test]
fn break_at_a_shared_point_separates_the_curves_that_meet_there() {
    let mut s = new_sketch();
    let chain = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 10]]}))["curves"]);
    let (first, second) = (chain[0].clone(), chain[1].clone());
    let ends = |s: &Session, id: &str| {
        let sk = sketch(s);
        let (a, b) = sk.curves[sk.curve_index(id).unwrap()].kind.ends().unwrap();
        (a, b, sk.point(a).unwrap(), sk.point(b).unwrap())
    };
    let (_, shared, ..) = ends(&s, &first);
    assert_eq!(ends(&s, &second).0, shared, "the chain shares its corner");
    let points = sketch(&s).points.len();

    let out = run(&mut s, "sketch.break", json!({"curve": second, "at": [20, 0]}));
    assert_eq!(ids(&out["curves"]), vec![second.clone()], "{out}");
    let (own, _, at, far) = ends(&s, &second);
    let (_, kept, ..) = ends(&s, &first);
    assert_eq!(kept, shared, "the first line keeps the point");
    assert_ne!(own, shared, "the second line has its own end");
    assert_eq!(sketch(&s).points.len(), points + 1);
    assert!(at.dist(Vec2::new(20.0, 0.0)) < 1e-9 && far.dist(Vec2::new(20.0, 10.0)) < 1e-9, "the second line stays put: {at:?} {far:?}");
    let own_id = sketch(&s).points[own].id.clone();
    assert_eq!(own_id, format!("{second}.start"));

    // Moving the second line's new end leaves the first line where it was.
    run(&mut s, "sketch.move_point", json!({"point": own_id, "to": [25, 0]}));
    let (_, _, a, b) = ends(&s, &first);
    assert!(a.dist(Vec2::new(0.0, 0.0)) < 1e-9 && b.dist(Vec2::new(20.0, 0.0)) < 1e-9, "{a:?} {b:?}");

    // A point only one curve ends at has nothing to separate: Break there still refuses.
    let lone = s.execute("sketch.break", &json!({"curve": second, "at": [20, 10]}));
    assert!(lone.is_err(), "{lone:?}");
}

#[test]
fn trim_circle_makes_an_arc_and_a_profile() {
    let mut s = new_sketch();
    let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0]]}));
    run(&mut s, "sketch.trim", json!({"curve": c, "at": [0, -10]}));
    let sk = sketch(&s);
    let ci = sk.curve_index(&c).unwrap();
    assert!(matches!(sk.curves[ci].kind, CurveKind::Arc { .. }));
    // Upper half disc closes against the line.
    let a = profiles(&s);
    assert_eq!(a.len(), 1, "{a:?}");
    assert!(close(a[0], std::f64::consts::PI * 50.0), "{a:?}");
}

/// The same break given as `points` (the point the picked line ends at) separates the curves too.
#[test]
fn break_points_at_a_shared_point_separates_the_curves_that_meet_there() {
    let mut s = new_sketch();
    let chain = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 10]]}))["curves"]);
    let (first, second) = (chain[0].clone(), chain[1].clone());
    let shared_end = |s: &Session, id: &str| {
        let sk = sketch(s);
        sk.curves[sk.curve_index(id).unwrap()].kind.ends().unwrap()
    };
    let (_, shared) = shared_end(&s, &first);
    assert_eq!(shared_end(&s, &second).0, shared, "the chain shares its corner");

    let out = run(&mut s, "sketch.break", json!({"curve": second, "points": [[20, 0]]}));
    assert_eq!(ids(&out["curves"]), vec![second.clone()], "{out}");
    let (own, _) = shared_end(&s, &second);
    let (_, kept) = shared_end(&s, &first);
    assert_eq!(kept, shared, "the first line keeps the point");
    assert_ne!(own, shared, "the second line has its own end");
    let sk = sketch(&s);
    assert!(sk.point(own).unwrap().dist(Vec2::new(20.0, 0.0)) < 1e-9, "the second line stays put");
}

/// Trimming half of a center rectangle's diagonal left two points at the centre, one held by
/// nothing: dragging a corner pulled them apart. Either diagonal, the half that stays ends on the
/// one centre point, which stays where the diagonals cross.
#[test]
fn trimming_half_a_center_rectangle_diagonal_keeps_one_centre() {
    for (diagonal, at) in [(0, [7.5, 4.25]), (1, [7.5, -0.25])] {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.center", json!({"center": [3, 2], "corner": [12, 6.5]}));
        let sk = sketch(&s);
        let diagonals: Vec<String> = sk.curves.iter().filter(|c| c.construction).map(|c| c.id.clone()).collect();
        assert_eq!(diagonals.len(), 2, "{diagonals:?}");
        let (cut, other) = (diagonals[diagonal].clone(), diagonals[1 - diagonal].clone());
        run(&mut s, "sketch.trim", json!({"curve": cut, "at": at}));
        let sk = sketch(&s);
        let at_centre = sk.points.iter().filter(|p| p.pos.dist(Vec2::new(3.0, 2.0)) < 1e-7).count();
        assert_eq!(at_centre, 1, "diagonal {cut}: {} points at the centre", at_centre);
        let si = run(&mut s, "sketch.inspect", json!({}));
        assert_eq!(si["dof"], 4, "diagonal {cut}: {si}");
        assert_ne!(si["status"], "conflict", "diagonal {cut}: {si}");
        assert!(si["status"].as_str().is_none_or(|t| !t.contains("over")), "diagonal {cut}: {si}");
        // Drag a corner: the trimmed half still ends where the diagonals cross.
        run(&mut s, "sketch.drag", json!({"entity": "l2.end", "from": [12, 6.5], "to": [16, 9]}));
        let sk = sketch(&s);
        let ends = |id: &str| {
            let (a, b) = sk.curves[sk.curve_index(id).unwrap()].kind.ends().unwrap();
            (sk.point(a).unwrap(), sk.point(b).unwrap())
        };
        let (o0, o1) = ends(&other);
        let centre = (o0 + o1) * 0.5;
        let (c0, c1) = ends(&cut);
        assert!(c0.dist(centre).min(c1.dist(centre)) < 1e-6, "diagonal {cut}: {c0:?} {c1:?}, centre {centre:?}");
    }
}

#[test]
fn trimming_the_start_half_of_a_center_rectangle_diagonal_keeps_its_parallel_distance_on_the_centre() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.center", json!({"center": [3, 2], "corner": [12, 6.5]}));
    let diagonal = sketch(&s).curves.iter().find(|c| c.construction).map(|c| c.id.clone()).unwrap();
    // A line parallel to the diagonal (-6,-2.5)-(12,6.5), 10 mm lower, dimensioned from the
    // diagonal's start.
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[-6, -12.5], [12, -3.5]], "connect": false, "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.parallel", json!({"a": diagonal, "b": line}));
    run(&mut s, "sketch.dimension", json!({"entities": [diagonal, line]}));
    let value = |sk: &solidcraft_sketch::Sketch| {
        sk.constraints.iter().find_map(|c| match c.kind {
            ConstraintKind::PointLineDistance { p, value, .. } => Some((sk.point(p).unwrap(), value)),
            _ => None,
        })
    };
    let (from, d) = value(&sketch(&s)).expect("the distance between the parallel lines");
    assert!(from.dist(Vec2::new(-6.0, -2.5)) < 1e-7, "{from:?}");
    // Trim the half from the diagonal's start: the kept half starts at the centre, so the
    // distance moves there, onto the one point the cut is welded to.
    run(&mut s, "sketch.trim", json!({"curve": diagonal, "at": [-1.5, -0.25]}));
    let sk = sketch(&s);
    let (from, after) = value(&sk).expect("the distance survives the trim");
    assert!(from.dist(Vec2::new(3.0, 2.0)) < 1e-7, "{from:?}");
    assert!((after - d).abs() < 1e-9, "{after} != {d}");
}

/// A center rectangle whose bottom is held square to a side instead of horizontal keeps one
/// centre after a trim: what makes its diagonals bisect each other is the solver's to say, not
/// which constraints hold the sides.
#[test]
fn trimming_a_diagonal_of_a_center_rectangle_held_by_other_constraints_keeps_one_centre() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.center", json!({"center": [3, 2], "corner": [12, 6.5]}));
    let sk = sketch(&s);
    let bottom = sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Horizontal { l: 0 })).map(|c| c.id.clone()).unwrap();
    run(&mut s, "sketch.delete", json!({"entities": [bottom]}));
    run(&mut s, "sketch.constraint.perpendicular", json!({"a": "l1", "b": "l2"}));
    let dof = run(&mut s, "sketch.inspect", json!({}))["dof"].clone();
    let diagonal = sketch(&s).curves.iter().find(|c| c.construction).map(|c| c.id.clone()).unwrap();
    run(&mut s, "sketch.trim", json!({"curve": diagonal, "at": [7.5, 4.25]}));
    let sk = sketch(&s);
    let at_centre = sk.points.iter().filter(|p| p.pos.dist(Vec2::new(3.0, 2.0)) < 1e-7).count();
    assert_eq!(at_centre, 1, "{at_centre} points at the centre");
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["dof"], dof, "the trim frees the centre: {si}");
}

/// A line's held midpoint trimmed at a crossing line that only happens to have its middle there
/// ends the kept half on that point and keeps it on the crossing line, without tying the crossing
/// line's middle to it: nothing held that middle before.
#[test]
fn trimming_at_a_held_midpoint_on_an_unrelated_line_adds_no_hold_to_that_line() {
    let mut s = new_sketch();
    let trimmed = ids(&run(&mut s, "sketch.line", json!({"points": [[0,0], [10,0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let crossing = ids(&run(&mut s, "sketch.line", json!({"points": [[5,-3], [5,3]], "connect": false, "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.point", json!({"point": format!("mid:{trimmed}")}));
    let sk = sketch(&s);
    let mid = sk.points.iter().find(|p| p.pos.dist(Vec2::new(5.0, 0.0)) < 1e-7).map(|p| p.id.clone()).unwrap();
    run(&mut s, "sketch.trim", json!({"curve": trimmed, "at": [8, 0]}));
    let sk = sketch(&s);
    let l = sk.curve_index(&crossing).unwrap();
    let m = sk.resolve_point(&mid).unwrap();
    assert!(
        !sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { l: cl, .. } if cl == l)),
        "the crossing line gets no midpoint hold: {:?}",
        sk.constraints
    );
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c: cc } if p == m && cc == l)),
        "the old midpoint stays on the crossing line: {:?}",
        sk.constraints
    );
    assert_eq!(sk.points.iter().filter(|p| p.pos.dist(Vec2::new(5.0, 0.0)) < 1e-7).count(), 1, "one point at the cut");
}

/// Breaking a center rectangle's diagonal at the centre left two points there, one held by
/// nothing: dragging a corner pulled them apart. Either diagonal, both pieces meet at the one
/// centre point, which stays where the diagonals cross. Break given `points` at the centre does
/// the same (#30180).
#[test]
fn breaking_a_center_rectangle_diagonal_at_its_centre_keeps_one_centre() {
    // A click directly on the centre must reuse the same point as a break at the surrounding intersections.
    let centre = [3.0, 2.0];
    for (diagonal, at, form) in
        [(0, [7.5, 4.25], "at"), (1, [7.5, -0.25], "at"), (0, centre, "at"), (1, centre, "at"), (0, centre, "points"), (1, centre, "points")]
    {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.center", json!({"center": [3, 2], "corner": [12, 6.5]}));
        let sk = sketch(&s);
        let diagonals: Vec<String> = sk.curves.iter().filter(|c| c.construction).map(|c| c.id.clone()).collect();
        assert_eq!(diagonals.len(), 2, "{diagonals:?}");
        let (cut, other) = (diagonals[diagonal].clone(), diagonals[1 - diagonal].clone());
        let params = if form == "at" { json!({"curve": cut, "at": at}) } else { json!({"curve": cut, "points": [at]}) };
        run(&mut s, "sketch.break", params);
        let sk = sketch(&s);
        let at_centre = sk.points.iter().filter(|p| p.pos.dist(Vec2::new(3.0, 2.0)) < 1e-7).count();
        assert_eq!(at_centre, 1, "{form} diagonal {cut}: {} points at the centre", at_centre);
        let si = run(&mut s, "sketch.inspect", json!({}));
        assert_eq!(si["dof"], 4, "{form} diagonal {cut}: {si}");
        assert_ne!(si["status"], "conflict", "diagonal {cut}: {si}");
        assert!(si["status"].as_str().is_none_or(|t| !t.contains("over")), "diagonal {cut}: {si}");
        // Drag a corner: both pieces still end where the diagonals cross.
        run(&mut s, "sketch.drag", json!({"entity": "l2.end", "from": [12, 6.5], "to": [16, 9]}));
        let sk = sketch(&s);
        let ends = |i: usize| {
            let (a, b) = sk.curves[i].kind.ends().unwrap();
            (sk.point(a).unwrap(), sk.point(b).unwrap())
        };
        let (o0, o1) = ends(sk.curve_index(&other).unwrap());
        let centre = (o0 + o1) * 0.5;
        let pieces: Vec<usize> = (0..sk.curves.len()).filter(|i| sk.curves[*i].construction && sk.curves[*i].id != other).collect();
        assert_eq!(pieces.len(), 2, "diagonal {cut}: {pieces:?}");
        for piece in pieces {
            let (c0, c1) = ends(piece);
            assert!(c0.dist(centre).min(c1.dist(centre)) < 1e-6, "diagonal {cut}: {c0:?} {c1:?}, centre {centre:?}");
        }
    }
}

/// A line extended up to a center rectangle's centre became the curve the break found at that
/// place, and Break given `points` there on the second diagonal still left a free second point:
/// the centre is held at the middle of the first diagonal, whichever curve cuts there.
#[test]
fn breaking_a_diagonal_at_a_centre_another_line_ends_on_keeps_one_centre() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.center", json!({"center": [3, 2], "corner": [12, 6.5]}));
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[3, -1], [3, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.extend", json!({"curve": line, "at": [3, -0.1]}));
    let sk = sketch(&s);
    let second = sk.curves.iter().filter(|c| c.construction).nth(1).map(|c| c.id.clone()).unwrap();
    run(&mut s, "sketch.break", json!({"curve": second, "points": [[3, 2]]}));
    let sk = sketch(&s);
    // The extended line's own end may sit there too, tied to the centre; both pieces end on the
    // one point the first diagonal holds at its middle.
    let centre = sk.constraints.iter().find_map(|k| match k.kind {
        ConstraintKind::Midpoint { p, .. } if sk.point(p).is_some_and(|q| q.dist(Vec2::new(3.0, 2.0)) < 1e-7) => Some(p),
        _ => None,
    });
    let centre = centre.expect("the centre is held at the first diagonal's middle");
    let ending = sk.curves.iter().filter(|c| c.construction).filter_map(|c| c.kind.ends()).filter(|(a, b)| *a == centre || *b == centre).count();
    assert_eq!(ending, 2, "both pieces of the second diagonal end on the centre");
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert!(si["status"].as_str().is_none_or(|t| !t.contains("over") && t != "conflict"), "{si}");
}

/// Break given `points` on a spline at a point Divide Curve held on it added a second point
/// beside the held one; `at` there ends both pieces on it, and now so does `points`.
#[test]
fn breaking_a_spline_with_points_at_a_divide_point_ends_both_pieces_on_it() {
    let mut s = new_sketch();
    let spline =
        ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [[0,0], [10,5], [20,-3], [30,4]], "connect": false}))["curves"])[0].clone();
    let divided = run(&mut s, "sketch.point.divide", json!({"curve": spline, "segments": 2}));
    let point = divided["points"][0].as_str().unwrap().to_owned();
    let sk = sketch(&s);
    let at = sk.point(sk.resolve_point(&point).unwrap()).unwrap();
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": spline, "points": [[at.x, at.y]]}))["curves"]);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let sk = sketch(&s);
    let held = sk.resolve_point(&point).unwrap();
    assert_eq!(sk.points.iter().filter(|p| p.pos.dist(at) < 1e-6).count(), 1, "one point at the cut");
    let ending = pieces.iter().filter_map(|id| sk.curves[sk.curve_index(id).unwrap()].kind.ends()).filter(|(a, b)| *a == held || *b == held).count();
    assert_eq!(ending, 2, "both pieces end on the divide point");
}

/// Two `points` a hair either side of a point held at a line's middle both matched it and were
/// both welded to it, leaving a piece from the point to itself: they make one cut there.
#[test]
fn two_break_points_either_side_of_a_held_point_make_one_cut() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0,0], [10,0]], "connect": false, "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.point", json!({"point": format!("mid:{line}")}));
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": line, "points": [[4.9999991, 0], [5.0000009, 0]]}))["curves"]);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let sk = sketch(&s);
    assert_eq!(sk.points.iter().filter(|p| p.pos.dist(Vec2::new(5.0, 0.0)) < 1e-5).count(), 1, "one point at the cut");
    for id in &pieces {
        let (a, b) = sk.curves[sk.curve_index(id).unwrap()].kind.ends().unwrap();
        assert_ne!(a, b, "{id} goes from a point to itself");
    }
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert!(si["status"].as_str().is_none_or(|t| !t.contains("over") && t != "conflict"), "{si}");
}

/// Break given `points` keeps a point held on the line where nothing crosses it, and gives a
/// plain crossing a new point of its own, held by nothing but the two pieces.
#[test]
fn break_points_keep_a_held_point_and_add_one_at_a_plain_crossing() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0,0], [10,0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let crossing = ids(&run(&mut s, "sketch.line", json!({"points": [[7,-3], [7,3]], "connect": false, "infer": false}))["curves"])[0].clone();
    let held = run(&mut s, "sketch.point", json!({"point": format!("on:{line}:3,0")}))["point"].as_str().unwrap().to_owned();
    let before = sketch(&s).points.len();
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": line, "points": [[3, 0], [7, 0]]}))["curves"]);
    assert_eq!(pieces.len(), 3, "{pieces:?}");
    let sk = sketch(&s);
    assert_eq!(sk.points.len(), before + 1, "one new point, at the crossing");
    assert_eq!(sk.points.iter().filter(|p| p.pos.dist(Vec2::new(3.0, 0.0)) < 1e-7).count(), 1, "the held point is the joint");
    let held = sk.resolve_point(&held).unwrap();
    let ending =
        |p: usize| pieces.iter().filter_map(|id| sk.curves[sk.curve_index(id).unwrap()].kind.ends()).filter(|(a, b)| *a == p || *b == p).count();
    assert_eq!(ending(held), 2);
    let new = (0..sk.points.len()).find(|i| sk.points[*i].pos.dist(Vec2::new(7.0, 0.0)) < 1e-7).unwrap();
    assert_eq!(ending(new), 2);
    let l = sk.curve_index(&crossing).unwrap();
    assert!(
        !sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c: cc } if p == new && cc == l)),
        "the new point is not held on the crossing line: {:?}",
        sk.constraints
    );
}

/// A point held at a spline's end matched a `points` entry just inside that end, and the break
/// was refused ("empty spline piece"). The end is no cut place: the entry cuts where it is, as
/// before #30180.
#[test]
fn break_points_just_inside_a_spline_end_with_a_point_held_there_still_break() {
    let mut s = new_sketch();
    let spline =
        ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [[0,0], [10,5], [20,-3], [30,4]], "connect": false}))["curves"])[0].clone();
    let sid = s.active_sketch.unwrap();
    let sk = s.doc_mut().sketch_mut(sid).unwrap();
    let ci = sk.curve_index(&spline).unwrap();
    let end = sk.add_point(Vec2::new(30.0, 4.0), None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: end, c: ci }, None).unwrap();
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": spline, "points": [[29.9999995, 3.9999996], [15, 1]]}))["curves"]);
    assert!(pieces.len() >= 2, "{pieces:?}");
}

/// When the crossings of a line cannot be found (a free-form curve in the sketch that the search
/// refuses), Break given `points` still reuses a point held on the line, and a point held at the
/// line's end, matched by an entry a hair from it, no longer refuses the whole list.
#[test]
fn break_points_keep_a_held_point_when_the_crossing_search_fails() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0,0], [10,0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let held = run(&mut s, "sketch.point", json!({"point": format!("on:{line}:4,0")}))["point"].as_str().unwrap().to_owned();
    let at_end = run(&mut s, "sketch.point", json!({"point": [10, 0]}))["point"].as_str().unwrap().to_owned();
    let spline =
        ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [[2,-5], [4,5], [6,-5], [8,5]], "connect": false}))["curves"])[0].clone();
    let sid = s.active_sketch.unwrap();
    let sk = s.doc_mut().sketch_mut(sid).unwrap();
    let (li, si, end) = (sk.curve_index(&line).unwrap(), sk.curve_index(&spline).unwrap(), sk.resolve_point(&at_end).unwrap());
    sk.add_constraint(ConstraintKind::PointOnCurve { p: end, c: li }, None).unwrap();
    // Weights the knots do not fit: the crossing search refuses this spline.
    if let CurveKind::Spline { nurbs, .. } = &mut sk.curves[si].kind {
        *nurbs = Some(solidcraft_sketch::Nurbs { knots: vec![0.0, 1.0], weights: vec![1.0, 2.0, 2.0, 1.0] });
    }
    // The crossing search fails: the same break given `at` is refused for it.
    let err = s.execute("sketch.break", &json!({"curve": line, "at": [4, 0]})).unwrap_err().to_string();
    assert!(err.contains("invalid free-form curve"), "{err}");
    let before = sketch(&s).points.len();
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": line, "points": [[4, 0], [9.9999995, 0]]}))["curves"]);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let sk = sketch(&s);
    assert_eq!(sk.points.len(), before, "no new point: the held one is the joint");
    let held = sk.resolve_point(&held).unwrap();
    let ending = pieces.iter().filter_map(|id| sk.curves[sk.curve_index(id).unwrap()].kind.ends()).filter(|(a, b)| *a == held || *b == held).count();
    assert_eq!(ending, 2, "both pieces end on the held point");
}

/// With a free-form curve in the sketch that the crossing search refuses, Break given `points`
/// at a center rectangle's centre still ends both pieces of the diagonal on the one centre point.
#[test]
fn break_points_at_a_centre_keep_one_centre_when_the_crossing_search_fails() {
    for diagonal in [0, 1] {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.center", json!({"center": [3, 2], "corner": [12, 6.5]}));
        let spline =
            ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [[20,-5], [22,5], [24,-5], [26,5]], "connect": false}))["curves"])[0]
                .clone();
        let sid = s.active_sketch.unwrap();
        let sk = s.doc_mut().sketch_mut(sid).unwrap();
        let si = sk.curve_index(&spline).unwrap();
        // Weights the knots do not fit: the crossing search refuses this spline.
        if let CurveKind::Spline { nurbs, .. } = &mut sk.curves[si].kind {
            *nurbs = Some(solidcraft_sketch::Nurbs { knots: vec![0.0, 1.0], weights: vec![1.0, 2.0, 2.0, 1.0] });
        }
        let cut = sketch(&s).curves.iter().filter(|c| c.construction).nth(diagonal).map(|c| c.id.clone()).unwrap();
        let err = s.execute("sketch.break", &json!({"curve": cut, "at": [3, 2]})).unwrap_err().to_string();
        assert!(err.contains("invalid free-form curve"), "{err}");
        run(&mut s, "sketch.break", json!({"curve": cut, "points": [[3, 2]]}));
        let sk = sketch(&s);
        let at_centre = sk.points.iter().filter(|p| p.pos.dist(Vec2::new(3.0, 2.0)) < 1e-7).count();
        assert_eq!(at_centre, 1, "diagonal {cut}: {at_centre} points at the centre");
    }
}

/// On a long line a free `points` entry within 1e-9 of the parameter of a held point, but more
/// than 1e-6 mm from it, sorted first and the parameter dedup dropped the held entry: the cut got
/// a new point beside the held one.
#[test]
fn on_a_long_line_a_free_break_point_beside_a_held_one_gives_way_to_it() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0,0], [2000,0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let held = run(&mut s, "sketch.point", json!({"point": format!("mid:{line}")}))["point"].as_str().unwrap().to_owned();
    let before = sketch(&s).points.len();
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": line, "points": [[999.9999985, 0], [1000, 0]]}))["curves"]);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let sk = sketch(&s);
    assert_eq!(sk.points.len(), before, "no new point beside the held one");
    let held = sk.resolve_point(&held).unwrap();
    let ending = pieces.iter().filter_map(|id| sk.curves[sk.curve_index(id).unwrap()].kind.ends()).filter(|(a, b)| *a == held || *b == held).count();
    assert_eq!(ending, 2, "both pieces end on the held point");
}

/// A point held on a line but a hair off it (within the tolerance that still counts it as on the
/// line), and a free `points` entry inside the break gap of that point that sorts before it: the
/// held point is the cut, the free entry gives way.
#[test]
fn a_free_break_point_beside_a_held_one_gives_way_to_it() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0,0], [10,0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let held = run(&mut s, "sketch.point", json!({"point": format!("on:{line}:5,0")}))["point"].as_str().unwrap().to_owned();
    let sid = s.active_sketch.unwrap();
    let sk = s.doc_mut().sketch_mut(sid).unwrap();
    let p = sk.resolve_point(&held).unwrap();
    sk.points[p].pos = Vec2::new(5.0, 0.9e-6);
    let before = sketch(&s).points.len();
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": line, "points": [[4.9999991, 0], [5, 0]]}))["curves"]);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    let sk = sketch(&s);
    assert_eq!(sk.points.len(), before, "no new point beside the held one");
    let ending = pieces.iter().filter_map(|id| sk.curves[sk.curve_index(id).unwrap()].kind.ends()).filter(|(a, b)| *a == p || *b == p).count();
    assert_eq!(ending, 2, "both pieces end on the held point");
}

#[test]
fn a_midpoint_boundary_stays_halfway_along_the_broken_line() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0,0], [10,0]], "ids": ["side"], "connect": false, "infer": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "side.start"}));
    let mid = run(&mut s, "sketch.point", json!({"point": "mid:side"}))["point"].as_str().unwrap().to_owned();
    let before = sketch(&s);
    let out = run(&mut s, "sketch.break", json!({"curve": "side", "at": [7,0]}));
    let pieces = ids(&out["curves"]);
    assert_eq!(pieces.len(), 2);
    let sk = sketch(&s);
    let (start, left_end) = sk.curves[sk.curve_index(&pieces[0]).unwrap()].kind.ends().unwrap();
    let (right_start, end) = sk.curves[sk.curve_index(&pieces[1]).unwrap()].kind.ends().unwrap();
    assert_eq!(Some(left_end), sk.resolve_point(&mid));
    assert_eq!(right_start, left_end);
    assert_eq!(sk.points.len(), before.points.len());

    run(&mut s, "sketch.drag", json!({"entity": sk.points[end].id, "from": [10,0], "to": [14,4]}));
    let sk = sketch(&s);
    let outer_end = sk.point(end).unwrap();
    assert!(outer_end.dist(Vec2::new(14.0, 4.0)) < 1e-5);
    assert!(sk.point(left_end).unwrap().dist((sk.point(start).unwrap() + outer_end) * 0.5) < 1e-6);
}

#[test]
fn trim_and_break_use_the_same_constrained_point_and_crossing() {
    for command in ["sketch.break", "sketch.trim"] {
        for kind in ["line", "arc", "circle"] {
            let mut s = new_sketch();
            let (make, args, held, crossing, pick, cutter) = match kind {
                "line" => ("sketch.line", json!({"points": [[0,0],[100,0]], "infer": false}), [40, 0], [70, 0], [51, 0], [[70, -5], [70, 5]]),
                "arc" => {
                    ("sketch.arc.three_point", json!({"start":[10,0],"through":[0,10],"end":[-10,0]}), [8, 6], [6, 8], [7, 7], [[-12, 8], [12, 8]])
                }
                // Across the circle's parameter seam.
                _ => ("sketch.circle.center", json!({"center":[0,0],"radius":10}), [8, -6], [8, 6], [10, 0], [[0, 6], [12, 6]]),
            };
            let curve = ids(&run(&mut s, make, args)["curves"])[0].clone();
            let point =
                run(&mut s, "sketch.point", json!({"point": format!("on:{curve}:{},{}", held[0], held[1])}))["point"].as_str().unwrap().to_owned();
            run(&mut s, "sketch.line", json!({"points":cutter,"infer":false,"connect":false}));
            run(&mut s, "sketch.point", json!({"point":pick,"id":"free","connect":false}));
            let before = sketch(&s);
            let pos = |[x, y]: [i32; 2]| Vec2::new(f64::from(x), f64::from(y));
            let preview = super::trim_piece(&before, &curve, pos(pick)).unwrap();
            let ends = [preview.first().unwrap(), preview.last().unwrap()];
            for want in [held, crossing] {
                assert!(ends.iter().any(|p| p.dist(pos(want)) < 1e-6), "{kind}: {ends:?} missing {want:?}");
            }
            let out = run(&mut s, command, json!({"curve":curve, "at":pick}));
            let sk = sketch(&s);
            let held = sk.resolve_point(&point).unwrap();
            let ends_at_held = sk.curves.iter().filter_map(|c| c.kind.ends()).filter(|(a, b)| *a == held || *b == held).count();
            assert_eq!(ends_at_held, if command == "sketch.break" { 2 } else { 1 }, "{kind} {command}: {out}");
            let mid = before.shape(before.curve_index(&curve).unwrap()).unwrap().project(pos(pick));
            let on_a_piece = (0..sk.curves.len()).filter_map(|ci| sk.shape(ci)).any(|sh| sh.dist(mid) < 1e-6);
            assert_eq!(on_a_piece, command == "sketch.break", "{kind} {command}: {out}");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(sketch(&s), before);
        }
    }
}

/// A line's held midpoint broken at a crossing line that only happens to have its middle there
/// joins the two pieces at that point and keeps it on the crossing line, without tying the
/// crossing line's middle to it.
#[test]
fn breaking_at_a_held_midpoint_on_an_unrelated_line_adds_no_hold_to_that_line() {
    let mut s = new_sketch();
    let broken = ids(&run(&mut s, "sketch.line", json!({"points": [[0,0], [10,0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let crossing = ids(&run(&mut s, "sketch.line", json!({"points": [[5,-3], [5,3]], "connect": false, "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.point", json!({"point": format!("mid:{broken}")}));
    let sk = sketch(&s);
    let mid = sk.points.iter().find(|p| p.pos.dist(Vec2::new(5.0, 0.0)) < 1e-7).map(|p| p.id.clone()).unwrap();
    run(&mut s, "sketch.break", json!({"curve": broken, "at": [8, 0]}));
    let sk = sketch(&s);
    let l = sk.curve_index(&crossing).unwrap();
    let m = sk.resolve_point(&mid).unwrap();
    assert!(
        !sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Midpoint { l: cl, .. } if cl == l)),
        "the crossing line gets no midpoint hold: {:?}",
        sk.constraints
    );
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c: cc } if p == m && cc == l)),
        "the old midpoint stays on the crossing line: {:?}",
        sk.constraints
    );
    assert_eq!(sk.points.iter().filter(|p| p.pos.dist(Vec2::new(5.0, 0.0)) < 1e-7).count(), 1, "one point at the cut");
}

/// Extending a line up to a center rectangle's centre ends it on the centre point, as an
/// extension up to a curve's end joins that end. It used to end on one diagonal only, free to
/// slide along it, so a corner drag took the line's end off the centre.
#[test]
fn extending_a_line_to_a_center_rectangle_centre_ends_it_on_the_centre() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.center", json!({"center": [3, 2], "corner": [12, 6.5]}));
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[3, -1], [3, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let dof = run(&mut s, "sketch.inspect", json!({}))["dof"].as_i64().unwrap();
    run(&mut s, "sketch.extend", json!({"curve": line, "at": [3, -0.1]}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["dof"], dof - 2, "the extended end is held at the centre: {si}");
    assert!(si["status"].as_str().is_none_or(|t| !t.contains("over")), "{si}");
    run(&mut s, "sketch.drag", json!({"entity": "l2.end", "from": [12, 6.5], "to": [16, 9]}));
    let sk = sketch(&s);
    let diagonal = sk.curves.iter().find(|c| c.construction).unwrap();
    let (a, b) = diagonal.kind.ends().unwrap();
    let centre = (sk.point(a).unwrap() + sk.point(b).unwrap()) * 0.5;
    let (e0, e1) = sk.curves[sk.curve_index(&line).unwrap()].kind.ends().unwrap();
    let reach = sk.point(e0).unwrap().dist(centre).min(sk.point(e1).unwrap().dist(centre));
    // The extension may be a new line from the old end: any line ending at the centre counts.
    let joined = reach < 1e-6
        || sk
            .curves
            .iter()
            .filter(|c| !c.construction)
            .filter_map(|c| c.kind.ends())
            .any(|(p, q)| [p, q].iter().any(|e| sk.point(*e).is_some_and(|x| x.dist(centre) < 1e-6)));
    assert!(joined, "no line ends at the centre {centre:?} after the drag");
}

#[test]
fn exact_extend_ellipse_preserves_support_target_and_history() {
    for (y, expected_x) in [(3.0, 12.0), (5.0, 20.0)] {
        let mut s = new_sketch();
        let ellipse = ids(&run(&mut s, "sketch.ellipse", json!({"center":[20,0],"major":[30,0],"minor_radius":5}))["curves"])[0].clone();
        run(&mut s, "sketch.constraint.fix", json!({"entity":ellipse}));
        let line = ids(&run(&mut s, "sketch.line", json!({"points":[[0,y],[5,y]],"connect":false,"infer":false}))["curves"])[0].clone();
        let before = s.doc.to_json();
        let target = sketch(&s).exact_segs(0).unwrap();
        run(&mut s, "sketch.extend", json!({"curve":line,"at":[5,y]}));
        let sk = sketch(&s);
        let end = sk.point(sk.resolve_point(&format!("{line}.end")).unwrap()).unwrap();
        assert!(end.dist(Vec2::new(expected_x, y)) < 1e-7, "exact ellipse contact {end:?}");
        assert_eq!(sk.exact_segs(0).unwrap(), target);
        let persisted = s.doc.to_json();
        let reopened = solidcraft_doc::format::read(&persisted).unwrap();
        assert_eq!(reopened.to_json(), persisted);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), persisted);
    }
}

#[test]
fn exact_extend_arc_closes_round_a_cutter_inside_its_own_sweep() {
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,10],"connect":false}))["curves"])[0].clone();
    let x = 50.0_f64.sqrt();
    // A cutter crossing the circle at 45°: inside the arc's own quarter, so it is not on the path
    // the extension takes round the other way.
    let cutter = ids(&run(&mut s, "sketch.line", json!({"points":[[x,5],[x,9]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entity":cutter}));
    let before = sketch(&s);
    run(&mut s, "sketch.extend", json!({"curve":arc,"at":[10,0]}));
    let sk = sketch(&s);
    let ci = sk.curve_index(&arc).expect("the arc");
    // Nothing stops the extension, so the arc keeps its quarter...
    assert!(matches!(sk.shape(ci), Some(solidcraft_sketch::Shape::Round { sweep, .. }) if (sweep - std::f64::consts::FRAC_PI_2).abs() < 1e-9));
    // ...and a new arc runs from its far end back round to close the circle.
    assert_eq!(sk.curves.len(), before.curves.len() + 1);
    let sh = sk.shape(sk.curves.len() - 1).expect("the closing arc");
    assert!(matches!(sh, solidcraft_sketch::Shape::Round { sweep, .. } if (sweep - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-9), "{sh:?}");
    assert!(sh.dist(Vec2::new(10.0, 0.0)) < 1e-6 && sh.dist(Vec2::new(0.0, 10.0)) < 1e-6, "{sh:?}");
}

#[test]
fn arc_extend_with_nothing_in_the_way_closes_into_a_full_circle() {
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,10],"connect":false}))["curves"])[0].clone();
    let before = sketch(&s);
    let ci = before.curve_index(&arc).expect("the arc");
    assert!(profiles(&s).is_empty(), "an arc alone bounds nothing");
    // The preview shows the whole circle: the closing arc from the growing end to the far end.
    let preview = super::extend_arc_preview(&before, ci, Vec2::new(10.0, 0.0)).expect("a closing preview");
    assert!(preview.first().is_some_and(|p| p.dist(Vec2::new(10.0, 0.0)) < 1e-6), "the preview starts at the growing end: {preview:?}");
    assert!(preview.last().is_some_and(|p| p.dist(Vec2::new(0.0, 10.0)) < 1e-6), "and ends on the arc's far end: {preview:?}");

    run(&mut s, "sketch.extend", json!({"curve": arc, "at": [10, 0]}));

    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), before.curves.len() + 1, "a new arc closes the circle");
    assert_eq!(sk.points.len(), before.points.len(), "it joins the arc's own far end instead of laying a second point over it");
    let area = profiles(&s);
    assert_eq!(area.len(), 1, "the two arcs bound one disc: {area:?}");
    assert!((area[0] - std::f64::consts::PI * 100.0).abs() < 1e-3, "{area:?}");
}

#[test]
fn arc_extend_grows_a_free_end_in_place_to_the_first_geometry() {
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,10],"connect":false}))["curves"])[0].clone();
    // A cutter crossing the circle at `deg`, two millimetres either side of it.
    let cut = |s: &mut Session, deg: f64| {
        let a = deg.to_radians();
        let (ux, uy) = (a.det_cos(), a.det_sin());
        let (x, y) = (10.0 * ux, 10.0 * uy);
        run(s, "sketch.line", json!({"points": [[x - 2.0 * ux, y - 2.0 * uy], [x + 2.0 * ux, y + 2.0 * uy]], "connect": false, "infer": false}));
    };
    // Past the arc's end there are two: the extension stops at the nearer one.
    cut(&mut s, 200.0);
    cut(&mut s, 260.0);
    let before = sketch(&s);
    let round = |sk: &solidcraft_sketch::Sketch, ci: usize| match sk.shape(ci) {
        Some(solidcraft_sketch::Shape::Round { start, sweep, .. }) => (start.to_degrees(), sweep.to_degrees()),
        other => panic!("{other:?}"),
    };
    // A free end grows in place: the arc itself reaches the 200° stop, so the sketch gains no
    // curve and no point.
    run(&mut s, "sketch.extend", json!({"curve": arc, "at": [0, 10]}));
    let sk = sketch(&s);
    let ci = sk.curve_index(&arc).unwrap();
    assert_eq!((sk.curves.len(), sk.points.len()), (before.curves.len(), before.points.len()), "the arc itself reaches the stop");
    let (start, sweep) = round(&sk, ci);
    assert!(start.abs() < 1e-6 && (sweep - 200.0).abs() < 1e-6, "{start}, {sweep}");
    assert!(
        sk.shape(ci).is_some_and(|sh| sh.dist(Vec2::new(10.0 * 200.0_f64.to_radians().det_cos(), 10.0 * 200.0_f64.to_radians().det_sin())) < 1e-6)
    );
    // The other way round: clockwise from the arc's start to the 300° cutter, again in place.
    cut(&mut s, 300.0);
    let before = sketch(&s);
    run(&mut s, "sketch.extend", json!({"curve": arc, "at": [10, 0]}));
    let sk = sketch(&s);
    assert_eq!((sk.curves.len(), sk.points.len()), (before.curves.len(), before.points.len()), "the arc itself reaches the stop");
    let (start, sweep) = round(&sk, ci);
    assert!((start.rem_euclid(360.0) - 300.0).abs() < 1e-6 && (sweep - 260.0).abs() < 1e-6, "{start}, {sweep}");
}

#[test]
fn arc_extend_joins_an_end_that_already_carries_geometry_with_a_new_arc() {
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,10],"connect":false}))["curves"])[0].clone();
    // A line running on from the arc's end, and a circle crossing the arc's circle further round.
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[0,10],[0,20]],"connect":true,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.circle.center", json!({"center":[12,0],"radius":10,"connect":false}));
    let before = sketch(&s);
    let end = before.resolve_point(&format!("{arc}.end")).expect("the arc's end");
    let line_start = before.resolve_point(&format!("{line}.start")).expect("the line's start");
    // `connect` merges the line's start into the arc's end, so the end carries geometry there.
    assert!(before.point(end).zip(before.point(line_start)).is_some_and(|(a, b)| a.dist(b) < 1e-9));
    assert_eq!(end, line_start, "connect merges the line's start into the arc's end");
    run(&mut s, "sketch.extend", json!({"curve": arc, "at": [0, 10]}));
    let sk = sketch(&s);
    let ci = sk.curve_index(&arc).unwrap();
    // The end the line starts at stays where it is, so the arc keeps its geometry...
    assert!(matches!(sk.shape(ci).unwrap(), solidcraft_sketch::Shape::Round { sweep, .. } if (sweep - std::f64::consts::FRAC_PI_2).abs() < 1e-9));
    // ...and the extension is a new arc from that end to the circle's crossing.
    let grown = (0..sk.curves.len())
        .find(|i| sk.curves[*i].id != arc && sk.curves[*i].id != line && matches!(sk.curves[*i].kind, CurveKind::Arc { .. }))
        .expect("a new arc");
    let sh = sk.shape(grown).unwrap();
    assert!(sh.dist(Vec2::new(0.0, 10.0)) < 1e-6 && sh.dist(Vec2::new(6.0, -8.0)) < 1e-6, "{sh:?}");
    assert_eq!(sk.points.len(), before.points.len() + 1, "the crossing point is new");
}

#[test]
fn arc_extend_closes_the_gap_onto_the_arcs_own_far_end() {
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,10],"connect":false}))["curves"])[0].clone();
    // A line touching the circle at the arc's far end: the only geometry on the way round.
    run(&mut s, "sketch.line", json!({"points":[[-3,10],[3,10]],"connect":false,"infer":false}));
    let before = sketch(&s);
    // Growing the arc's start clockwise runs three quarters round to its end.
    run(&mut s, "sketch.extend", json!({"curve": arc, "at": [10, 0]}));
    let sk = sketch(&s);
    let ci = sk.curve_index(&arc).unwrap();
    assert!(matches!(sk.shape(ci).unwrap(), solidcraft_sketch::Shape::Round { sweep, .. } if (sweep - std::f64::consts::FRAC_PI_2).abs() < 1e-9));
    let closed = (0..sk.curves.len()).find(|i| *i != ci && matches!(sk.curves[*i].kind, CurveKind::Arc { .. })).expect("a new arc");
    let sh = sk.shape(closed).unwrap();
    assert!(sh.dist(Vec2::new(0.0, 10.0)) < 1e-6 && sh.dist(Vec2::new(10.0, 0.0)) < 1e-6, "{sh:?}");
    assert!(matches!(sh, solidcraft_sketch::Shape::Round { sweep, .. } if (sweep - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-9), "{sh:?}");
    // The new arc joins the arc's far end instead of laying a second point over it.
    assert_eq!(sk.points.len(), before.points.len());
}

#[test]
fn arc_extend_stops_on_another_circle_or_arc() {
    let arc_from = |s: &mut Session| {
        ids(&run(s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,10],"connect":false}))["curves"])[0].clone()
    };
    // A whole circle crossing the arc's circle stops the extension where they cross: a free end
    // grows to that point, so the arc itself reaches it without new geometry.
    let mut s = new_sketch();
    let arc = arc_from(&mut s);
    run(&mut s, "sketch.circle.center", json!({"center":[12,0],"radius":10}));
    let before = sketch(&s);
    run(&mut s, "sketch.extend", json!({"curve": arc, "at": [0,10]}));
    let sk = sketch(&s);
    assert_eq!((sk.curves.len(), sk.points.len()), (before.curves.len(), before.points.len()), "the arc itself reaches the crossing");
    let sh = sk.shape(sk.curve_index(&arc).unwrap()).unwrap();
    assert!(sh.dist(Vec2::new(6.0, -8.0)) < 1e-6 && sh.dist(Vec2::new(0.0, 10.0)) < 1e-6, "{sh:?}");
    // The arc keeps its quarter and grows by the 216.9° it travelled to the crossing.
    let grown = std::f64::consts::FRAC_PI_2 + 216.869_897_f64.to_radians();
    assert!(matches!(sh, solidcraft_sketch::Shape::Round { sweep, .. } if (sweep - grown).abs() < 1e-6), "{sh:?}");

    // The same stop when another arc ends exactly on the crossing: the growing end is free, so the
    // arc itself grows onto that point instead of laying a second point over it.
    let mut s = new_sketch();
    let arc = arc_from(&mut s);
    let other =
        ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[12,0],"start":[2,0],"end":[6,-8],"connect":false}))["curves"])[0].clone();
    let sk = sketch(&s);
    let other_end = match sk.curves[sk.curve_index(&other).expect("the other arc")].kind {
        CurveKind::Arc { b, .. } => b,
        _ => panic!("an arc"),
    };
    let before = sketch(&s);
    run(&mut s, "sketch.extend", json!({"curve": arc, "at": [0,10]}));
    let sk = sketch(&s);
    assert_eq!((sk.curves.len(), sk.points.len()), (before.curves.len(), before.points.len()), "the arc itself reaches the point that is there");
    let ci = sk.curve_index(&arc).expect("the arc");
    // The arc keeps its own end point, tied to the point that was already there.
    let end = sk.resolve_point(&format!("{arc}.end")).expect("the arc's end");
    assert!(sk.point(end).zip(sk.point(other_end)).is_some_and(|(a, b)| a.dist(b) < 1e-9), "the arc ends on the other arc's end");
    assert!(
        sk.constraints
            .iter()
            .any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if (p, q) == (end, other_end) || (p, q) == (other_end, end)))
    );
    let sh = sk.shape(ci).expect("the arc's shape");
    assert!(sh.dist(Vec2::new(6.0, -8.0)) < 1e-6, "{sh:?}");
}

#[test]
fn extend_with_nothing_in_the_way_adds_the_line_the_preview_shows() {
    // The preview paints the extension [`EXTEND_REACH`] past the end when nothing stops it: the
    // click adds that line instead of reporting that there is nothing to reach.
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let sk = sketch(&s);
    let ci = sk.curve_index(&line).expect("the line");
    let preview = super::extend_preview(&sk, ci, Vec2::new(10.0, 0.0)).expect("a preview with nothing in the way");
    assert!(preview.dist(Vec2::new(60.0, 0.0)) < 1e-9, "{preview:?}");
    // A free end moves out there, so the sketch keeps one line.
    run(&mut s, "sketch.extend", json!({"curve": line, "at": [10.0, 0.0]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), 1);
    let end = sk.point(sk.resolve_point(&format!("{line}.end")).expect("the line's end")).expect("a point");
    assert!(end.dist(Vec2::new(60.0, 0.0)) < 1e-6, "{end:?}");

    // An end shared with the next line moves with it, out to the preview's end. The next line's
    // start is that same point, so it comes along and no second line is added (#25534).
    let mut s = new_sketch();
    let lines = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,10]],"connect":false,"infer":false}))["curves"]);
    let sk = sketch(&s);
    let ci = sk.curve_index(&lines[0]).expect("the line");
    let preview = super::extend_preview(&sk, ci, Vec2::new(10.0, 0.0)).expect("a preview with nothing in the way");
    assert!(preview.dist(Vec2::new(60.0, 0.0)) < 1e-9, "{preview:?}");
    run(&mut s, "sketch.extend", json!({"curve": lines[0], "at": [10.0, 0.0]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), 2, "the line itself lengthens");
    let end = sk.resolve_point(&format!("{}.end", lines[0])).expect("the line's end");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(60.0, 0.0)) < 1e-6), "{:?}", sk.point(end));
    let bend = sk.resolve_point(&format!("{}.start", lines[1])).expect("the next line's start");
    assert_eq!(bend, end, "the shared corner moves with the end");
}

// Refs #5152: Extend must continue past its previous stop and from a joined L corner.
#[test]
fn extend_continues_past_a_previous_stop_and_from_a_joined_corner() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 30], [30, 30]]}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[40, 20], [40, 40]]}));
    run(&mut s, "sketch.line", json!({"points": [[60, 20], [60, 40]]}));
    // The intersections with the two vertical supports are (40,30) and (60,30).
    for (at, expected) in [(30, 40), (40, 60)] {
        run(&mut s, "sketch.extend", json!({"curve": line, "at": [at, 30]}));
        let sk = sketch(&s);
        let end = sk.resolve_point(&format!("{line}.end")).and_then(|i| sk.point(i)).unwrap();
        assert!(end.dist(Vec2::new(f64::from(expected), 30.0)) < 1e-7, "{end:?}");
    }

    let mut s = new_sketch();
    let lines = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 20]]}))["curves"]);
    run(&mut s, "sketch.line", json!({"points": [[50, -10], [50, 10]]}));
    run(&mut s, "sketch.extend", json!({"curve": lines[0], "at": [30, 0]}));
    let sk = sketch(&s);
    let end = sk.resolve_point(&format!("{}.end", lines[0])).and_then(|i| sk.point(i)).unwrap();
    let bend = sk.resolve_point(&format!("{}.start", lines[1])).expect("the joined line start");
    let extended_end = sk.resolve_point(&format!("{}.end", lines[0])).expect("the extended end");
    assert_eq!(bend, extended_end, "the corner stays shared after extending");
    // The horizontal support y=0 meets the wall x=50 at (50,0).
    assert!(end.dist(Vec2::new(50.0, 0.0)) < 1e-7, "{end:?}");
}

#[test]
fn line_extend_joins_a_stop_that_is_another_curves_end() {
    // The end being extended is shared with a horizontal stub. The first stop on the way is
    // another line's end: the shared point moves there and is held to it, instead of a new line
    // (#25534).
    let mut s = new_sketch();
    let vertical = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[0,45],[15,45]],"connect":false,"infer":false}))["curves"])[0].clone();
    let top = ids(&run(&mut s, "sketch.line", json!({"points":[[0,47],[10,47]],"connect":false,"infer":false}))["curves"])[0].clone();
    let before = sketch(&s);
    let stop = before.resolve_point(&format!("{top}.start")).expect("the top line's start");
    assert!(before.point(stop).is_some_and(|p| p.dist(Vec2::new(0.0, 47.0)) < 1e-9));
    let (curves, points) = (before.curves.len(), before.points.len());
    let ci = before.curve_index(&vertical).expect("the vertical line");
    let preview = super::extend_preview(&before, ci, Vec2::new(0.0, 45.0));

    run(&mut s, "sketch.extend", json!({"curve": vertical, "at": [0,45]}));

    assert!(preview.is_some_and(|q| q.dist(Vec2::new(0.0, 47.0)) < 1e-6), "the preview shows the line to the stop: {preview:?}");

    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), curves, "the line itself reaches the stop");
    assert_eq!(sk.points.len(), points, "the end joins the point that is there");
    let end = sk.resolve_point(&format!("{vertical}.end")).expect("the vertical line's end");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(0.0, 47.0)) < 1e-6), "{:?}", sk.point(end));
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if (p, q) == (end, stop) || (p, q) == (stop, end))),
        "the end is held to the point that was already there"
    );

    // A free end moves onto the point that is there, and is held to it instead of doubling it.
    let mut s = new_sketch();
    let vertical = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[0,45]],"connect":false,"infer":false}))["curves"])[0].clone();
    let top = ids(&run(&mut s, "sketch.line", json!({"points":[[0,47],[10,47]],"connect":false,"infer":false}))["curves"])[0].clone();
    let before = sketch(&s);
    let stop = before.resolve_point(&format!("{top}.start")).expect("the top line's start");
    run(&mut s, "sketch.extend", json!({"curve": vertical, "at": [0,45]}));
    let sk = sketch(&s);
    assert_eq!((sk.curves.len(), sk.points.len()), (before.curves.len(), before.points.len()), "the line itself reaches the point");
    let end = sk.resolve_point(&format!("{vertical}.end")).expect("the line's end");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(0.0, 47.0)) < 1e-9), "{end}");
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if (p, q) == (end, stop) || (p, q) == (stop, end))),
        "the end is held to the point that was already there"
    );
}

#[test]
fn extend_joins_the_end_of_a_freeform_curve() {
    // A line whose end is free grows onto a spline's start instead of laying a second point over
    // the spline's own end.
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[5,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let spline = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points":[[10,0],[15,5],[20,0]],"connect":false}))["curves"])[0].clone();
    let before = sketch(&s);
    let stop = before.resolve_point(&format!("{spline}.start")).expect("the spline's start");
    run(&mut s, "sketch.extend", json!({"curve": line, "at": [5,0]}));
    let sk = sketch(&s);
    assert_eq!((sk.curves.len(), sk.points.len()), (before.curves.len(), before.points.len()));
    let end = sk.resolve_point(&format!("{line}.end")).expect("the line's end");
    assert!(
        sk.point(end).zip(sk.point(stop)).is_some_and(|(a, b)| a.dist(b) < 1e-9),
        "the line ends on the spline's own point: {:?} / {:?}",
        sk.point(end),
        sk.point(stop)
    );
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if (p, q) == (end, stop) || (p, q) == (stop, end))),
        "the end is held to the spline's point"
    );

    // An arc whose end is free grows onto a conic's start the same way.
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[10,0],"end":[0,10],"connect":false}))["curves"])[0].clone();
    let conic =
        ids(&run(&mut s, "sketch.conic", json!({"start":[0,-10],"end":[-20,-10],"apex":[-10,-20],"rho":0.5,"connect":false}))["curves"])[0].clone();
    let before = sketch(&s);
    let stop = before.resolve_point(&format!("{conic}.start")).expect("the conic's start");
    run(&mut s, "sketch.extend", json!({"curve": arc, "at": [10,0]}));
    let sk = sketch(&s);
    assert_eq!((sk.curves.len(), sk.points.len()), (before.curves.len(), before.points.len()));
    let end = sk.resolve_point(&format!("{arc}.start")).expect("the arc's start");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(0.0, -10.0)) < 1e-6), "{end}");
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if (p, q) == (end, stop) || (p, q) == (stop, end))),
        "the arc ends on the conic's own point"
    );
}

/// An open spline grows from the end nearest the click along its own end span, carried on past
/// the end, to the first curve in the way. It stays one spline: up to its old end it is the
/// spline as drawn, the new end lies on the stopping curve, held there, and the preview shows the
/// piece the command adds. A fit point spline and a control point spline both grow, either end.
#[test]
fn extend_carries_an_open_spline_on_to_the_first_curve() {
    let on = |q: Vec2, segs: &[solidcraft_kernel::api::record::Seg2]| {
        segs.iter().map(|g| g.point_at(g.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min)
    };
    let points = json!([[0, 0], [10, 5], [20, -3], [30, 4], [40, 0]]);
    for (cmd, at, wall) in [
        ("sketch.spline.fit_point", [40.0, 0.0], [[46.0, -20.0], [46.0, 20.0]]),
        ("sketch.spline.control_point", [40.0, 0.0], [[44.0, -20.0], [44.0, 20.0]]),
        ("sketch.spline.fit_point", [0.0, 0.0], [[-5.0, -20.0], [-5.0, 20.0]]),
    ] {
        let mut s = new_sketch();
        let spline = ids(&run(&mut s, cmd, json!({"points": points, "connect": false}))["curves"])[0].clone();
        let wall = ids(&run(&mut s, "sketch.line", json!({"points": wall, "connect": false, "infer": false}))["curves"])[0].clone();
        let before = sketch(&s);
        let ci = before.curve_index(&spline).unwrap();
        let drawn = before.exact_segs(ci).unwrap();
        let preview = crate::cmd::extend_spline_preview(&before, ci, Vec2::new(at[0], at[1])).expect("a preview");
        run(&mut s, "sketch.extend", json!({"curve": spline, "at": at}));
        let sk = sketch(&s);
        assert_eq!(sk.curves.len(), before.curves.len(), "{cmd} {at:?}: the spline grows in place");
        let ci = sk.curve_index(&spline).unwrap();
        let grown = sk.exact_segs(ci).unwrap();
        // Every point of the spline as drawn is still on it.
        for g in &drawn {
            for k in 0..=40 {
                let q = g.point_at(k as f64 / 40.0);
                assert!(on(q, &grown) < 1e-9, "{cmd} {at:?}: the spline moved off {q:?} by {}", on(q, &grown));
            }
        }
        // It ends on the wall, held there, where the preview ends.
        let (a, b) = sk.curves[ci].kind.ends().unwrap();
        let end = if at[0] > 0.0 { b } else { a };
        let x = sk.point(end).unwrap();
        assert!(
            (x.x - before.point(before.curves[before.curve_index(&wall).unwrap()].kind.ends().unwrap().0).unwrap().x).abs() < 1e-7,
            "{cmd} {at:?}: ends at {x:?}"
        );
        assert!(preview.last().is_some_and(|p| p.dist(x) < 1e-6), "{cmd} {at:?}: the preview ends at {:?}, the spline at {x:?}", preview.last());
        assert!(
            sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, .. } if p == end)),
            "{cmd} {at:?}: the end is held on the wall"
        );
        // The end span is carried on, not bent: it leaves the old end in the old direction.
        let old_end = if at[0] > 0.0 { drawn.last().unwrap().end() } else { drawn[0].start() };
        assert!(on(old_end, &grown) < 1e-9);
        assert!(grown.len() <= drawn.len() + 1, "{cmd}: {} spans from {}", grown.len(), drawn.len());
    }
    // Nothing in the way: refused, the sketch unchanged.
    let mut s = new_sketch();
    let spline = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": points, "connect": false}))["curves"])[0].clone();
    let before = sketch(&s);
    let e = s.execute("sketch.extend", &json!({"curve": spline, "at": [40, 0]})).unwrap_err().to_string();
    assert!(e.contains("nothing is in the way"), "{e}");
    assert_eq!(sketch(&s), before);
}

/// A conic grows from the end nearest the click along the conic itself, to the first curve in
/// the way: an ellipse's, a parabola's and a hyperbola's piece (rho 0.3, 0.5, 0.8), from either
/// end. A free end grows in place: the conic keeps its id, every point of it as drawn is still on
/// it, its new end lies on the stopping line, held there, where the preview ends. Where its end
/// is shared with another curve, that end stays and a new conic of the same curve runs from it.
#[test]
fn extend_carries_a_conic_on_along_itself() {
    let on = |q: Vec2, segs: &[solidcraft_kernel::api::record::Seg2]| {
        segs.iter().map(|g| g.point_at(g.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min)
    };
    let pieces = |sk: &solidcraft_sketch::Sketch, ci: usize| sk.exact_segs(ci).unwrap_or_else(|| sk.exact_pieces(ci));
    for rho in [0.3, 0.5, 0.8] {
        for at in [[40.0, 0.0], [0.0, 0.0]] {
            let mut s = new_sketch();
            let conic =
                ids(&run(&mut s, "sketch.conic", json!({"start": [0, 0], "apex": [20, 10], "end": [40, 0], "rho": rho, "connect": false}))["curves"])
                    [0]
                .clone();
            run(&mut s, "sketch.line", json!({"points": [[-60, -2], [100, -2]], "connect": false, "infer": false}));
            let before = sketch(&s);
            let ci = before.curve_index(&conic).unwrap();
            let drawn = pieces(&before, ci);
            let preview = crate::cmd::extend_conic_preview(&before, ci, Vec2::new(at[0], at[1])).expect("a preview");
            run(&mut s, "sketch.extend", json!({"curve": conic, "at": at}));
            let sk = sketch(&s);
            assert_eq!(sk.curves.len(), before.curves.len(), "{rho} {at:?}: the conic grows in place");
            let ci = sk.curve_index(&conic).unwrap();
            assert!(matches!(sk.curves[ci].kind, CurveKind::Conic { .. }), "{rho} {at:?}: still a conic");
            let grown = pieces(&sk, ci);
            for g in &drawn {
                for k in 0..=40 {
                    let q = g.point_at(k as f64 / 40.0);
                    assert!(on(q, &grown) < 1e-9, "{rho} {at:?}: the conic moved off {q:?} by {}", on(q, &grown));
                }
            }
            let (a, b) = sk.curves[ci].kind.ends().unwrap();
            let end = if at[0] > 0.0 { b } else { a };
            let x = sk.point(end).unwrap();
            assert!((x.y + 2.0).abs() < 1e-7, "{rho} {at:?}: ends at {x:?}");
            assert!(preview.last().is_some_and(|p| p.dist(x) < 1e-6), "{rho} {at:?}: the preview ends at {:?}, the conic at {x:?}", preview.last());
            assert!(
                sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, .. } if p == end)),
                "{rho} {at:?}: the end is held on the line"
            );
        }
    }
    // An end another curve shares stays: a new conic runs on from it, on the same conic.
    let mut s = new_sketch();
    let conic = ids(&run(&mut s, "sketch.conic", json!({"start": [0, 0], "apex": [20, 10], "end": [40, 0], "rho": 0.5, "connect": false}))["curves"])
        [0]
    .clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{conic}.end"), [40, 20]], "connect": false, "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[-60, -2], [100, -2]], "connect": false, "infer": false}));
    let before = sketch(&s);
    let ci = before.curve_index(&conic).unwrap();
    run(&mut s, "sketch.extend", json!({"curve": conic, "at": [40, 0]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), before.curves.len() + 1, "a new conic is added");
    assert_eq!(sk.curves[sk.curve_index(&conic).unwrap()].kind, before.curves[ci].kind, "the conic as drawn stays");
    let added = sk.curves.last().unwrap();
    let CurveKind::Conic { a, b, .. } = added.kind else { panic!("the extension is a conic: {:?}", added.kind) };
    assert!(sk.point(a).is_some_and(|p| p.dist(Vec2::new(40.0, 0.0)) < 1e-9), "it starts at the old end");
    assert!(sk.point(b).is_some_and(|p| (p.y + 2.0).abs() < 1e-7), "it ends on the line");
    // The parabola y = x (40 - x) / 80 through all three: the new piece lies on it too.
    let added_pieces = pieces(&sk, sk.curves.len() - 1);
    for g in &added_pieces {
        for k in 0..=20 {
            let q = g.point_at(k as f64 / 20.0);
            assert!((q.y - q.x * (40.0 - q.x) / 80.0).abs() < 1e-9, "{q:?} is off the parabola");
        }
    }
}

#[test]
fn exact_extend_takes_one_of_two_stops_at_the_same_distance() {
    // A vertical line and a diagonal cross the line's support at the same point: two curves stop
    // the extension equally far out. Either stop is the same point, so the extension takes it
    // instead of refusing to choose, and the preview shows the line the command adds.
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[5,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points":[[10,-5],[10,5]],"connect":false,"infer":false}));
    run(&mut s, "sketch.line", json!({"points":[[8,-2],[12,2]],"connect":false,"infer":false}));
    let before = sketch(&s);
    let ci = before.curve_index(&line).expect("the line");
    let preview = super::extend_preview(&before, ci, Vec2::new(5.0, 0.0)).expect("a preview");
    assert!(preview.dist(Vec2::new(10.0, 0.0)) < 1e-9, "{preview:?}");
    run(&mut s, "sketch.extend", json!({"curve":line,"at":[5,0]}));
    let sk = sketch(&s);
    let end = sk.point(sk.resolve_point(&format!("{line}.end")).expect("the line's end")).expect("a point");
    assert!(end.dist(Vec2::new(10.0, 0.0)) < 1e-6, "{end:?}");
}

#[test]
fn extend_does_not_treat_a_line_end_inside_a_circle_as_lying_on_it() {
    // #9731: the "lies on a circle" test was true for every end *inside* a circle, so a large
    // construction circle around the drawing made Extend treat a free end as held and lay a
    // loose new line instead of lengthening the line. Only an end on the circle is held.
    let mut s = new_sketch();
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points":[[0,5],[10,5]],"connect":false,"infer":false}))["curves"])[0].clone();
    let l2 = ids(&run(&mut s, "sketch.line", json!({"points":[[20,-10],[20,20]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.circle.center", json!({"center":[5,5],"radius":60}));
    run(&mut s, "sketch.extend", json!({"curve": l1, "at": [9,5]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), 3, "the circle around the drawing must not add a line");
    let end = sk.resolve_point(&format!("{l1}.end")).expect("l1's end");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(20.0, 5.0)) < 1e-6), "l1 reaches l2: {:?}", sk.point(end));
    let l2i = sk.curve_index(&l2).expect("l2");
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c } if p == end && c == l2i)),
        "the extended end is held on l2"
    );

    // The same end deep inside a far larger circle behaves the same way.
    let mut s = new_sketch();
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points":[[0,5],[10,5]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points":[[20,-10],[20,20]],"connect":false,"infer":false}));
    run(&mut s, "sketch.circle.center", json!({"center":[100,100],"radius":200}));
    run(&mut s, "sketch.extend", json!({"curve": l1, "at": [9,5]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), 3, "an end inside a circle is not held by it");
    let end = sk.resolve_point(&format!("{l1}.end")).expect("l1's end");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(20.0, 5.0)) < 1e-6), "{:?}", sk.point(end));

    // An end that lies ON the circle is still held: Extend adds a new line from it.
    let mut s = new_sketch();
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points":[[0,5],[10,5]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points":[[20,-10],[20,20]],"connect":false,"infer":false}));
    run(&mut s, "sketch.circle.center", json!({"center":[5,5],"radius":5}));
    run(&mut s, "sketch.extend", json!({"curve": l1, "at": [9,5]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), 4, "an end on the circle stays put and gains a new line");
    let end = sk.resolve_point(&format!("{l1}.end")).expect("l1's end");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(10.0, 5.0)) < 1e-6), "l1 stays put: {:?}", sk.point(end));
}

#[test]
fn extend_lengthens_a_line_whose_end_is_only_held_on_a_circle() {
    // #25266: a line from the centre ending coincident on a circle is itself lengthened to the
    // outer circle, off the inner one, not given a second line.
    let mut s = new_sketch();
    let inner = ids(&run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10}))["curves"])[0].clone();
    let outer = ids(&run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":20}))["curves"])[0].clone();
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{l1}.end"), "b": inner}));
    let before = sketch(&s).curves.len();
    run(&mut s, "sketch.extend", json!({"curve": l1, "at": [9,0]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), before, "no second line");
    let end = sk.resolve_point(&format!("{l1}.end")).expect("l1's end");
    assert!(sk.point(end).is_some_and(|p| (p.len() - 20.0).abs() < 1e-6), "{:?}", sk.point(end));
    let held: Vec<usize> = sk
        .constraints
        .iter()
        .filter_map(|c| match c.kind {
            ConstraintKind::PointOnCurve { p, c } if p == end => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(held, vec![sk.curve_index(&outer).expect("outer")], "held on the outer circle only");
}

#[test]
fn extend_lengthens_a_line_whose_end_is_coincident_with_another_curves_end() {
    // #25534: the end is its own point, held coincident with another line's end. Both can move,
    // so the line reaches the wall and the other end comes with it. No second line.
    let mut s = new_sketch();
    let wall = ids(&run(&mut s, "sketch.line", json!({"points":[[20,-10],[20,10]],"connect":false,"infer":false}))["curves"])[0].clone();
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let l2 = ids(&run(&mut s, "sketch.line", json!({"points":[[10,0],[10,10]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{l1}.end"), "b": format!("{l2}.start")}));
    let curves = sketch(&s).curves.len();
    run(&mut s, "sketch.extend", json!({"curve": l1, "at": [9, 0]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), curves, "no second line");
    let end = sk.resolve_point(&format!("{l1}.end")).expect("l1's end");
    let other = sk.resolve_point(&format!("{l2}.start")).expect("l2's start");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(20.0, 0.0)) < 1e-6), "{:?}", sk.point(end));
    assert!(sk.point(other).is_some_and(|p| p.dist(Vec2::new(20.0, 0.0)) < 1e-6), "the coincident end moves along: {:?}", sk.point(other));
    let walli = sk.curve_index(&wall).expect("the wall");
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c } if p == end && c == walli)),
        "the end is held on the wall"
    );
}

#[test]
fn extend_leaves_a_fixed_point_that_a_free_end_is_coincident_with() {
    // The line's own end is free, but a constraint glues it to another line's start, and that
    // start is fixed. Extend lengthens the line. The fixed point stays where it was.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[20,-10],[20,10]],"connect":false,"infer":false}));
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let l2 = ids(&run(&mut s, "sketch.line", json!({"points":[[10,0],[10,10]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{l1}.end"), "b": format!("{l2}.start")}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": [format!("{l2}.start")]}));
    let before = sketch(&s);
    let fixed = before.resolve_point(&format!("{l2}.start")).expect("l2's start");
    let curves = before.curves.len();
    run(&mut s, "sketch.extend", json!({"curve": l1, "at": [9, 0]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), curves, "no second line");
    let end = sk.resolve_point(&format!("{l1}.end")).expect("l1's end");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(20.0, 0.0)) < 1e-6), "{:?}", sk.point(end));
    assert!(end != fixed && sk.point(fixed).is_some_and(|p| p.dist(Vec2::new(10.0, 0.0)) < 1e-6), "the fixed point stays");
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Fix { p } if p == fixed)), "still fixed");
}

#[test]
fn extend_lengthens_a_line_off_a_fixed_corner_another_curve_keeps() {
    // #25534: the end is fixed and is also the next line's start. The line reaches the wall.
    // The fixed point stays, and the other line stays on it.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[20,-10],[20,10]],"connect":false,"infer":false}));
    let joined = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,10]],"connect":false,"infer":false}))["curves"]);
    let l1 = joined[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entities": [format!("{l1}.end")]}));
    let before = sketch(&s);
    let old = before.resolve_point(&format!("{l1}.end")).expect("the shared end");
    run(&mut s, "sketch.extend", json!({"curve": l1, "at": [9, 0]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), before.curves.len(), "no second line");
    let end = sk.resolve_point(&format!("{l1}.end")).expect("l1's end");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(20.0, 0.0)) < 1e-6), "{:?}", sk.point(end));
    assert!(sk.point(old).is_some_and(|p| p.dist(Vec2::new(10.0, 0.0)) < 1e-6) && old != end, "the fixed point stays");
    let other = sk.curve_index(&joined[1]).expect("the other line");
    assert!(matches!(sk.curves[other].kind, CurveKind::Line { a, .. } if a == old), "the other line keeps the fixed point");
}

#[test]
fn extend_keeps_the_added_line_in_line_with_the_line_it_grew_from() {
    // A length dimension keeps the free end where it is, so Extend adds a line from it. Turning
    // the first line afterwards turns the added one with it.
    let mut s = new_sketch();
    let wall = ids(&run(&mut s, "sketch.line", json!({"points":[[30,-40],[30,40]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entities": [wall]}));
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{l1}.start"), "b": "origin"}));
    run(&mut s, "sketch.dimension", json!({"entities": [l1.clone()], "value": 10}));
    let before = sketch(&s).curves.len();
    run(&mut s, "sketch.extend", json!({"curve": l1, "at": [9, 0]}));
    assert_eq!(sketch(&s).curves.len(), before + 1, "a line is added");
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", format!("{l1}.end")], "type": "vertical", "value": 6}));
    let sk = sketch(&s);
    let added = sk.curves.last().expect("the added line");
    let CurveKind::Line { a, b } = added.kind else { panic!("a line") };
    let (a, b) = (sk.point(a).expect("start"), sk.point(b).expect("end"));
    assert!((a.y.abs() - 6.0).abs() < 1e-6, "the first line turned: {a:?}");
    assert!((b.x - 30.0).abs() < 1e-6, "still reaches the wall: {b:?}");
    assert!(a.cross(b).abs() < 1e-6, "in line with the first line: {a:?} {b:?}");
}

#[test]
fn extend_names_the_length_dimension_that_holds_a_shared_end() {
    // #25534: a length dimension stops the line from lengthening. Extend says so and changes nothing.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[20,-10],[20,10]],"connect":false,"infer":false}));
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,10]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [l1.clone()], "value": 10}));
    let before = serde_json::to_value(sketch(&s)).unwrap();
    let e = s.execute("sketch.extend", &json!({"curve": l1, "at": [9, 0]})).unwrap_err().to_string();
    assert!(e.contains("length dimension") && e.contains("cannot extend"), "{e}");
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before, "a refused extend changes nothing");
}

#[test]
fn extend_lengthens_a_line_ending_on_a_fixed_point_and_leaves_the_point() {
    // #25266: a line from the origin to a fixed point is itself lengthened; the point stays.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[20,-10],[20,10]],"connect":false,"infer":false}));
    let l1 = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entities": [format!("{l1}.end")]}));
    let before = sketch(&s);
    let old = before.resolve_point(&format!("{l1}.end")).expect("l1's end");
    run(&mut s, "sketch.extend", json!({"curve": l1, "at": [9,0]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), before.curves.len(), "no second line");
    let end = sk.resolve_point(&format!("{l1}.end")).expect("l1's end");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(20.0, 0.0)) < 1e-6), "{:?}", sk.point(end));
    assert!(sk.points.iter().any(|p| p.pos.dist(Vec2::new(10.0, 0.0)) < 1e-9), "the fixed point stays");
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Fix { p } if p == old)) && old != end, "still fixed, no longer the end");
}

#[test]
fn extend_from_a_held_end_is_pinned_to_the_curve_it_stops_on() {
    // The end being extended is shared with another line. The line itself lengthens to the
    // middle of a third curve, and that end is held on it (#25534).
    let mut s = new_sketch();
    let both = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,10]],"connect":false,"infer":false}))["curves"]);
    let l1 = both[0].clone();
    let wall = ids(&run(&mut s, "sketch.line", json!({"points":[[20,-10],[20,10]],"connect":false,"infer":false}))["curves"])[0].clone();
    let before = sketch(&s).curves.len();
    run(&mut s, "sketch.extend", json!({"curve": l1, "at": [10,0]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), before, "the shared end moves, so no new line is added");
    let end = sk.resolve_point(&format!("{l1}.end")).expect("l1's end");
    assert!(sk.point(end).is_some_and(|p| p.dist(Vec2::new(20.0, 0.0)) < 1e-6), "the line stops on the wall: {:?}", sk.point(end));
    let walli = sk.curve_index(&wall).expect("the wall");
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::PointOnCurve { p, c } if p == end && c == walli)),
        "the end is held on the curve it stops on"
    );
}

#[test]
fn fillet_keeps_expression_corner_when_parameter_changes() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "20 mm"}));
    let outline = run(&mut s, "sketch.line", json!({"closed": true, "points": [["0 mm", "0 mm"], ["W", "0 mm"], ["W", "H"], ["0 mm", "H"]]}));
    assert_eq!(outline["sketch"]["dof"], 0);
    let fillet = run(&mut s, "sketch.fillet", json!({"point": "l2.end", "radius": 5}));
    assert_eq!(fillet["sketch"]["dof"], 0, "{fillet}");
    let corners = ids(&fillet["virtual_corners"]);
    assert_eq!(corners.len(), 1, "{fillet}");

    for width in [60.0, 30.0] {
        run(&mut s, "parameters.change", json!({"name": "W", "expression": format!("{width} mm")}));
        let info = run(&mut s, "sketch.inspect", json!({}));
        assert_eq!(info["dof"], 0, "{info}");
        let sk = sketch(&s);
        let corner = &sk.points[sk.resolve_point(&corners[0]).unwrap()];
        assert!(corner.fixed && corner.exprs.is_some());
        for (point, expected) in [
            (corners[0].as_str(), Vec2::new(width, 20.0)),
            ("l2.start", Vec2::new(width, 0.0)),
            ("l2.end", Vec2::new(width, 15.0)),
            ("l3.start", Vec2::new(width - 5.0, 20.0)),
            ("l3.end", Vec2::new(0.0, 20.0)),
        ] {
            let actual = sk.point(sk.resolve_point(point).unwrap()).unwrap();
            assert!(actual.dist(expected) < 1e-6, "{point}: {actual:?}, expected {expected:?}");
        }
        let area = profiles(&s);
        assert_eq!(area.len(), 1);
        assert!(close(area[0], width * 20.0 - 25.0 * (1.0 - std::f64::consts::PI / 4.0)), "{area:?}");
    }
}

/// #15240: a tilted profile with two corners rounded in one fillet call keeps its area when a
/// parameter moves it. The rebuild used to add a full disc of the fillet radius (pi * 1.5^2
/// here) to the profile, so an extruded body came out that disc times its depth larger.
#[test]
fn a_tilted_profile_with_two_fillets_keeps_its_area_when_a_parameter_moves_it() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "lean", "expression": "15 deg"}));
    run(&mut s, "parameters.add", json!({"name": "c0", "expression": "26 mm"}));
    // The step-shaped profile from the issue: no line horizontal or vertical, every point an
    // expression of `lean` and `c0`.
    let pts = [
        ["c0 + (-19.5 mm) * cos(lean) + (3.5 mm) * sin(lean)", "16 mm - (-19.5 mm) * sin(lean) + (3.5 mm) * cos(lean)"],
        ["c0 + (-16 mm) * cos(lean) + (3.5 mm) * sin(lean)", "16 mm - (-16 mm) * sin(lean) + (3.5 mm) * cos(lean)"],
        ["c0 + (-16 mm) * cos(lean) + (0 mm) * sin(lean)", "16 mm - (-16 mm) * sin(lean) + (0 mm) * cos(lean)"],
        ["c0 + (0 mm) * cos(lean) + (0 mm) * sin(lean)", "16 mm - (0 mm) * sin(lean) + (0 mm) * cos(lean)"],
        ["c0 + (0 mm) * cos(lean) + (28 mm) * sin(lean)", "16 mm - (0 mm) * sin(lean) + (28 mm) * cos(lean)"],
        ["c0 + (3 mm) * cos(lean) + (28 mm) * sin(lean)", "16 mm - (3 mm) * sin(lean) + (28 mm) * cos(lean)"],
        ["c0 + (3 mm) * cos(lean) + (58 mm) * sin(lean)", "16 mm - (3 mm) * sin(lean) + (58 mm) * cos(lean)"],
        ["c0 + (-19.5 mm) * cos(lean) + (58 mm) * sin(lean)", "16 mm - (-19.5 mm) * sin(lean) + (58 mm) * cos(lean)"],
    ];
    let outline = run(&mut s, "sketch.line", json!({"closed": true, "points": pts}));
    assert_eq!(outline["sketch"]["dof"], 0, "{outline}");
    let fillet = run(&mut s, "sketch.fillet", json!({"points": ["l2.start", "l5.start"], "radius": "1.5 mm"}));
    assert_eq!(fillet["sketch"]["dof"], 0, "{fillet}");
    let area = profiles(&s);
    assert_eq!(area.len(), 1, "{area:?}");
    // Moving the whole profile does not change it: the same area, not that plus a disc.
    run(&mut s, "parameters.change", json!({"name": "c0", "expression": "30 mm"}));
    let info = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(info["dof"], 0, "{info}");
    let moved = profiles(&s);
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert!(close(moved[0], area[0]), "{moved:?} before {area:?}");
}

#[test]
fn fillet_and_chamfers() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    // Pin the rectangle so a dimension change only moves the fillet.
    run(&mut s, "sketch.constraint.fix", json!({"entity": l[2]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": l[3]}));
    let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 5}));
    assert!(f["param"].is_string());
    let a = profiles(&s);
    assert!(close(a[0], 1200.0 - (25.0 - std::f64::consts::PI * 25.0 / 4.0)), "{a:?}");
    // The fillet radius is a dimension: change it.
    let pname = f["param"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": pname, "expression": "8 mm"}));
    let a = profiles(&s);
    assert!(close(a[0], 1200.0 - (64.0 - std::f64::consts::PI * 64.0 / 4.0)), "{a:?}");
    run(&mut s, "sketch.chamfer.equal_distance", json!({"a": l[2], "b": l[3], "distance": 4}));
    let a2 = profiles(&s)[0];
    assert!(close(a[0] - a2, 8.0), "{a2}");
    run(&mut s, "sketch.chamfer.two_distance", json!({"a": l[1], "b": l[2], "distance": 2, "distance2": 6}));
    let a3 = profiles(&s)[0];
    assert!(close(a2 - a3, 6.0), "{a3}");
    // Distance-angle at the last corner (origin, 90 degrees): 45 deg gives an isosceles cut.
    run(&mut s, "sketch.chamfer.distance_angle", json!({"a": l[3], "b": l[0], "distance": 3, "angle": 45}));
    let a4 = profiles(&s)[0];
    assert!(close(a3 - a4, 4.5), "{a4}");
    assert!(s.execute("sketch.fillet", &json!({"a": l[0], "b": l[2], "radius": 1})).is_err(), "no shared corner");
}

/// #2500, #5951, #7805: the second fillet of a side with a radius of half its length takes all
/// that is left of the line, so the line goes and the two arcs meet: a 20 × 10 rectangle with
/// r = 5 becomes a slot, a 10 × 10 square a circle.
#[test]
fn fillets_of_half_a_side_meet_and_the_side_goes() {
    for (w, h, area) in [(20.0, 10.0, 10.0 * 10.0 + std::f64::consts::PI * 25.0), (10.0, 10.0, std::f64::consts::PI * 25.0)] {
        let mut s = new_sketch();
        let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [w, h]}))["curves"]);
        let mut last = Value::Null;
        for k in 0..4 {
            last = run(&mut s, "sketch.fillet", json!({"a": l[k], "b": l[(k + 1) % 4], "radius": 5}));
        }
        assert_eq!(last["sketch"]["solved"], true, "{last}");
        let sk = sketch(&s);
        let lines = sk.curves.iter().filter(|c| !c.construction && matches!(c.kind, CurveKind::Line { .. })).count();
        let arcs = sk.curves.iter().filter(|c| matches!(c.kind, CurveKind::Arc { .. })).count();
        assert_eq!((lines, arcs), (if w > h { 2 } else { 0 }, 4), "{w} x {h}");
        let a = profiles(&s);
        assert_eq!(a.len(), 1, "{a:?}");
        assert!(close(a[0], area), "{w} x {h}: {a:?}");
    }
    // All four corners in one call: the arcs keep one radius dimension and equal constraints
    // although the short sides go in between.
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    let f = run(&mut s, "sketch.fillet", json!({"points": ["l1.start", "l1.end", "l2.end", "l3.end"], "radius": 5}));
    assert_eq!(ids(&f["curves"]).len(), 4, "{f}");
    assert_eq!(f["sketch"]["solved"], true, "{f}");
    let a = profiles(&s);
    assert!(a.len() == 1 && close(a[0], 100.0 + std::f64::consts::PI * 25.0), "{a:?}");
    let equal = sketch(&s).constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Equal { .. })).count();
    assert!(equal >= 3, "the arcs stay equal to the first: {equal}");
    // A radius past the line's length is still refused.
    let mut s = new_sketch();
    let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}))["curves"]);
    run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 5}));
    assert!(s.execute("sketch.fillet", &json!({"a": l[1], "b": l[2], "radius": 5.1})).is_err());
}

/// Point reference (`l1.end`) of the corner two lines share, as `sketch.fillet` takes it.
fn shared_corner(sk: &solidcraft_sketch::Sketch, a: &str, b: &str) -> String {
    let ends = |id: &str| {
        let curve = &sk.curves[sk.curve_index(id).expect("a rectangle side")];
        let (start, end) = curve.kind.ends().expect("a line");
        if curve.reversed { (end, start) } else { (start, end) }
    };
    let (a_start, a_end) = ends(a);
    let (b_start, b_end) = ends(b);
    let role = if a_start == b_start || a_start == b_end {
        "start"
    } else if a_end == b_start || a_end == b_end {
        "end"
    } else {
        panic!("{a} and {b} do not meet");
    };
    format!("{a}.{role}")
}

fn non_construction_counts(sk: &solidcraft_sketch::Sketch) -> (usize, usize) {
    let lines = sk.curves.iter().filter(|c| !c.construction && matches!(c.kind, CurveKind::Line { .. })).count();
    let arcs = sk.curves.iter().filter(|c| !c.construction && matches!(c.kind, CurveKind::Arc { .. })).count();
    (lines, arcs)
}

fn line_lengths(sk: &solidcraft_sketch::Sketch) -> Vec<f64> {
    let mut lengths: Vec<f64> = sk
        .curves
        .iter()
        .filter(|c| !c.construction && matches!(c.kind, CurveKind::Line { .. }))
        .map(|c| {
            let (a, b) = c.kind.ends().expect("a line");
            sk.point(a).unwrap().dist(sk.point(b).unwrap())
        })
        .collect();
    lengths.sort_by(f64::total_cmp);
    lengths
}

/// Radius equal to both sides of one square corner drops those sides. What remains is a quarter disc.
#[test]
fn a_fillet_radius_equal_to_both_sides_of_a_square_corner_leaves_a_quarter_disc() {
    for by_point in [false, true] {
        let mut s = new_sketch();
        let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]}))["curves"]);
        let corner = shared_corner(&sketch(&s), &l[0], &l[1]);
        let f = if by_point {
            run(&mut s, "sketch.fillet", json!({"points": [corner], "radius": 40}))
        } else {
            run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 40}))
        };
        assert_eq!(f["sketch"]["solved"], true, "{by_point}: {f}");
        let sk = sketch(&s);
        assert_eq!(non_construction_counts(&sk), (2, 1), "{by_point}: two lines and one arc");
        let arc = sk.curves.iter().position(|c| !c.construction && matches!(c.kind, CurveKind::Arc { .. })).expect("the fillet arc");
        let sweep = match sk.shape(arc) {
            Some(solidcraft_sketch::Shape::Round { sweep, .. }) => sweep,
            other => panic!("{by_point}: the fillet is an arc, not {other:?}"),
        };
        assert!(close(sweep.abs(), std::f64::consts::PI / 2.0), "{by_point}: |sweep| is a quarter turn, not three quarters: {sweep}");
        assert!(close(sk.radius(arc).unwrap(), 40.0), "{by_point}: {:?}", sk.radius(arc));
        let area = profiles(&s);
        assert_eq!(area.len(), 1, "{by_point}: {area:?}");
        assert!(close(area[0], std::f64::consts::PI * 40.0 * 40.0 / 4.0), "{by_point}: {area:?}");
    }
}

/// Radius equal to the short side of a 40×60 corner drops only that side. The 60-side keeps 20.
#[test]
fn a_fillet_radius_equal_to_the_short_side_removes_only_that_side() {
    for by_point in [false, true] {
        let mut s = new_sketch();
        let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 60]}))["curves"]);
        let corner = shared_corner(&sketch(&s), &l[0], &l[1]);
        let f = if by_point {
            run(&mut s, "sketch.fillet", json!({"points": [corner], "radius": 40}))
        } else {
            run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 40}))
        };
        assert_eq!(f["sketch"]["solved"], true, "{by_point}: {f}");
        let sk = sketch(&s);
        assert_eq!(non_construction_counts(&sk), (3, 1), "{by_point}: three lines and one arc");
        // The filleted 40-side is gone. The parallel side stays 40; the 60-side leaves 20; the far side stays 60.
        let lengths = line_lengths(&sk);
        assert!(
            lengths.len() == 3 && close(lengths[0], 20.0) && close(lengths[1], 40.0) && close(lengths[2], 60.0),
            "{by_point}: lines {lengths:?}, want 20, 40 and 60"
        );
        let area = profiles(&s);
        assert_eq!(area.len(), 1, "{by_point}: {area:?}");
        let want = 40.0 * 60.0 - (40.0 * 40.0 - std::f64::consts::PI * 40.0 * 40.0 / 4.0);
        assert!(close(area[0], want), "{by_point}: {area:?}");
    }
}

/// A spent side leaves a construction copy of its line, which keeps the arc tangent to that
/// direction so a later solve cannot flip it to the outside three-quarter arc. An ordinary
/// fillet leaves none; neither leaves a virtual corner point behind.
#[test]
fn a_spent_side_leaves_only_construction_copies_that_hold_the_arc_tangent() {
    let counts = |radius: f64| {
        let mut s = new_sketch();
        let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]}))["curves"]);
        run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": radius}));
        let sk = sketch(&s);
        let construction = sk.curves.iter().filter(|c| c.construction).count();
        let virtual_corner = sk.points.iter().any(|p| p.id.starts_with("corner"));
        (sk.points.len(), sk.curves.len(), construction, virtual_corner)
    };
    assert_eq!(counts(5.0), (7, 5, 0, false), "an ordinary round: four lines and an arc");
    assert_eq!(counts(40.0), (6, 5, 2, false), "a spent round: two lines, the arc and one construction copy per spent side");
}

/// A radius a hair either side of a side still spends it: the quarter disc, with no sliver line.
#[test]
fn a_fillet_radius_within_rounding_of_a_side_is_still_the_quarter_disc() {
    for radius in [39.99999999, 40.0 + 1e-9] {
        let mut s = new_sketch();
        let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]}))["curves"]);
        let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": radius}));
        assert_eq!(f["sketch"]["solved"], true, "{radius}: {f}");
        let sk = sketch(&s);
        assert_eq!(non_construction_counts(&sk), (2, 1), "{radius}: two lines and one arc, no sliver");
        assert!(line_lengths(&sk).iter().all(|len| *len > 39.0), "{radius}: {:?}", line_lengths(&sk));
        let area = profiles(&s);
        assert_eq!(area.len(), 1, "{radius}: {area:?}");
        let want = std::f64::consts::PI * 40.0 * 40.0 / 4.0;
        assert!((area[0] - want).abs() <= 1e-6 * want, "{radius}: {area:?}");
    }
}

/// A radius within the sketch's end-join tolerance (1e-4 mm) of a side, short or past, spends the
/// side. Further short, the side keeps a stub; further past, the radius is refused. The quarter
/// disc then has a radius within 1e-4 of 40, so its area is within pi / 2 * 40 * 1e-4 = 6.3e-3 mm^2
/// of pi * 40^2 / 4.
#[test]
fn a_fillet_radius_within_the_join_tolerance_of_a_side_spends_it() {
    let want = std::f64::consts::PI * 40.0 * 40.0 / 4.0;
    let slack = std::f64::consts::FRAC_PI_2 * 40.0 * 1e-4;
    for radius in [40.0 - 9e-5, 40.0 - 5e-5, 40.0 + 1e-5, 40.0 + 5e-5, 40.0 + 9e-5] {
        let mut s = new_sketch();
        let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]}))["curves"]);
        let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": radius}));
        assert_eq!(f["sketch"]["solved"], true, "{radius}: {f}");
        let sk = sketch(&s);
        assert_eq!(non_construction_counts(&sk), (2, 1), "{radius}: two lines and one arc, no sliver");
        let area = profiles(&s);
        assert_eq!(area.len(), 1, "{radius}: {area:?}");
        assert!((area[0] - want).abs() <= slack, "{radius}: {area:?}");
    }
    // 2e-4 short of each side: both sides keep a 2e-4 stub, so four lines and the arc.
    let mut s = new_sketch();
    let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]}))["curves"]);
    run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 40.0 - 2e-4}));
    assert_eq!(non_construction_counts(&sketch(&s)), (4, 1), "{:?}", line_lengths(&sketch(&s)));
    for radius in [40.0 + 2e-4, 40.0 + 1e-3] {
        let mut s = new_sketch();
        let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]}))["curves"]);
        let err =
            s.execute("sketch.fillet", &json!({"a": l[0], "b": l[1], "radius": radius})).expect_err("past the join tolerance is refused").to_string();
        assert!(err.contains("too large"), "{radius}: {err}");
    }
}

/// At a 120 degree corner a radius whose tangent point lands on the far end of the shorter side
/// spends that side only; the profile keeps its area less the corner the round takes.
#[test]
fn a_fillet_spending_a_side_of_an_obtuse_corner_keeps_the_profile_closed() {
    // Corner at the origin; the sides run along +x and at 120 degrees. Half the corner angle is
    // 60 degrees, so a radius r puts the tangent points d = r / tan(60) = r / sqrt(3) from it.
    let half = std::f64::consts::FRAC_PI_3;
    let r = 30.0_f64;
    let d = r / half.det_tan();
    let (la, lb) = (d, 50.0);
    let (ux, uy) = (-0.5_f64, 3.0_f64.sqrt() / 2.0);
    let a = [la, 0.0];
    let b = [lb * ux, lb * uy];
    // A triangle on the corner, a, b, with the long side's far end closing it.
    let mut s = new_sketch();
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [a, [0.0, 0.0], b, a]}))["curves"]);
    assert_eq!(l.len(), 3, "{l:?}");
    let before = profiles(&s)[0];
    let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": r}));
    assert_eq!(f["sketch"]["solved"], true, "{f}");
    let sk = sketch(&s);
    let (lines, arcs) = non_construction_counts(&sk);
    assert_eq!((lines, arcs), (2, 1), "the short side is spent: {:?}", line_lengths(&sk));
    let area = profiles(&s);
    assert_eq!(area.len(), 1, "{area:?}");
    // The corner the round takes off: kite of the two tangent points around the centre, less the
    // sector of the circle that stays.
    let kite = r * d;
    let sector = 0.5 * r * r * (std::f64::consts::PI - 2.0 * half);
    let want = before - (kite - sector);
    assert!((area[0] - want).abs() <= 1e-6 * want, "{area:?}, want {want}");
}

/// At a 60 degree corner a radius whose tangent point lands on the far end of the shorter side
/// spends that side only, and the round stays inside the corner.
#[test]
fn a_fillet_spending_a_side_of_an_acute_corner_keeps_the_profile_closed() {
    // Corner at the origin; the sides run along +x and at 60 degrees. Half the corner angle is
    // 30 degrees, so a radius r puts the tangent points d = r / tan(30) = r sqrt(3) from it.
    let half = std::f64::consts::FRAC_PI_6;
    let r = 10.0_f64;
    let d = r / half.det_tan();
    let (la, lb) = (d, 50.0);
    let (ux, uy) = (0.5_f64, 3.0_f64.sqrt() / 2.0);
    let a = [la, 0.0];
    let b = [lb * ux, lb * uy];
    let mut s = new_sketch();
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [a, [0.0, 0.0], b, a]}))["curves"]);
    assert_eq!(l.len(), 3, "{l:?}");
    let before = profiles(&s)[0];
    let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": r}));
    assert_eq!(f["sketch"]["solved"], true, "{f}");
    let sk = sketch(&s);
    let (lines, arcs) = non_construction_counts(&sk);
    assert_eq!((lines, arcs), (2, 1), "the short side is spent: {:?}", line_lengths(&sk));
    let area = profiles(&s);
    assert_eq!(area.len(), 1, "{area:?}");
    // The kite of the two tangent points around the centre, less the sector that stays:
    // r d - r^2 (pi - 2 half) / 2. An arc flipped to the outside would add area instead.
    let kite = r * d;
    let sector = 0.5 * r * r * (std::f64::consts::PI - 2.0 * half);
    let want = before - (kite - sector);
    assert!((area[0] - want).abs() <= 1e-6 * want, "{area:?}, want {want}");
}

/// A radius just past a side is refused, and the message names the largest radius that side allows.
#[test]
fn a_fillet_just_past_a_side_names_the_largest_radius() {
    for by_point in [false, true] {
        let mut s = new_sketch();
        let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 40]}))["curves"]);
        let corner = shared_corner(&sketch(&s), &l[0], &l[1]);
        let params = if by_point { json!({"points": [corner], "radius": 40.001}) } else { json!({"a": l[0], "b": l[1], "radius": 40.001}) };
        let err = s.execute("sketch.fillet", &params).expect_err("a radius past the side is not a success").to_string();
        let low = err.to_lowercase();
        assert!(err.contains("40 mm"), "{by_point}: {err}");
        assert!(low.contains("too large"), "{by_point}: {err}");
    }
}

/// #35963's L-shaped outline, 20 x 20 with a 10 x 5 foot: its sides' ids. Its area is 450, and
/// `l[1]` is the 5 mm wall at x = 30.
fn outline_with_a_short_wall(s: &mut Session) -> Vec<String> {
    let points = json!([[0, 0], [30, 0], [30, 5], [20, 5], [20, 20], [0, 20]]);
    ids(&run(s, "sketch.line", json!({"points": points, "closed": true}))["curves"])
}

/// Every constraint a fillet's reply lists is one the sketch has.
fn assert_constraints_exist(s: &Session, f: &Value) {
    let sk = sketch(s);
    for id in ids(&f["constraints"]) {
        assert!(sk.constraints.iter().any(|c| c.id == id), "{id} is not in the sketch: {f}");
    }
}

/// #35963: a fillet that needs the whole of a line removes the line, and its reply says so: just
/// under the wall's 5 mm the wall keeps a stub and nothing is said, at 5 mm the wall and the
/// construction line in its place are named, and just over 5 mm is refused with nothing changed.
/// At the square corner (30, 0) a radius r touches the sides at (30 - r, 0) and (30, r), and takes
/// r^2 (1 - pi / 4) off the outline's 450.
#[test]
fn a_fillet_names_the_line_its_radius_uses_up() {
    for (r, lines, stub) in [(4.9, 6, Some(0.1)), (5.0, 5, None)] {
        let mut s = new_sketch();
        let l = outline_with_a_short_wall(&mut s);
        let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": r}));
        assert_eq!(f["sketch"]["solved"], true, "{f}");
        assert_constraints_exist(&s, &f);
        let sk = sketch(&s);
        assert_eq!(non_construction_counts(&sk), (lines, 1), "{r}: {:?}", line_lengths(&sk));
        let arc = sk.curve_index(f["curves"][0].as_str().unwrap()).unwrap();
        let (a, b) = sk.curves[arc].kind.ends().unwrap();
        let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        assert!(a.dist(Vec2::new(30.0 - r, 0.0)) < 1e-6 && b.dist(Vec2::new(30.0, r)) < 1e-6, "{r}: {a:?} {b:?}");
        let area = profiles(&s);
        assert!(area.len() == 1 && close(area[0], 450.0 - r * r * (1.0 - std::f64::consts::FRAC_PI_4)), "{r}: {area:?}");
        let construction: Vec<_> = sk.curves.iter().filter(|c| c.construction).collect();
        if let Some(stub) = stub {
            assert!(close(line_lengths(&sk)[0], stub), "{:?}", line_lengths(&sk));
            assert!(construction.is_empty(), "{f}");
            assert!(["used_up_lines", "released", "warning"].iter().all(|k| f.get(k).is_none()), "nothing was used up: {f}");
            continue;
        }
        let [wall] = construction[..] else { panic!("one construction line in the wall's place: {f}") };
        let (a, b) = wall.kind.ends().unwrap();
        let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        assert!(a.dist(Vec2::new(30.0, 0.0)) < 1e-6 && b.dist(Vec2::new(30.0, 5.0)) < 1e-6, "{a:?} {b:?}");
        assert!(sk.curve_index(&l[1]).is_none(), "the wall is gone");
        assert_eq!(f["used_up_lines"], json!([{"line": l[1], "construction": wall.id}]), "{f}");
        assert!(f.get("released").is_none(), "the wall had no constraints of its own: {f}");
        let warning = f["warning"].as_str().unwrap_or_default();
        assert!(warning.contains(&format!("`{}`", l[1])) && warning.contains("smaller radius"), "{f}");
        // One undo brings the wall back.
        run(&mut s, "edit.undo", json!({}));
        assert!(sketch(&s).curve_index(&l[1]).is_some());
        assert!(close(profiles(&s)[0], 450.0), "{:?}", profiles(&s));
    }
    let mut s = new_sketch();
    let l = outline_with_a_short_wall(&mut s);
    let err = s.execute("sketch.fillet", &json!({"a": l[0], "b": l[1], "radius": 5.1})).expect_err("longer than the wall").to_string();
    assert!(err.contains("the largest radius is 5 mm"), "{err}");
    assert_eq!(non_construction_counts(&sketch(&s)), (6, 0));
}

/// #35963: of the constraints on a line a fillet uses up, one that sets its direction or holds a
/// point on it moves to the construction line in its place, and the others go with the line. The
/// reply names only those: here the distance of a point from the wall. With the constraint that
/// holds a point, the sketch keeps as many degrees of freedom as one where that point stays on the
/// wall: the arc brings its centre and its end on the floor (4), held by its two ends' one radius,
/// two tangencies, the radius and the old corner on the floor's line (5), and the lost distance
/// gives 1 back.
#[test]
fn a_fillet_names_the_constraints_that_go_with_a_line_it_uses_up() {
    let mut s = new_sketch();
    let l = outline_with_a_short_wall(&mut s);
    let vertical = run(&mut s, "sketch.constraint.vertical", json!({"line": l[1]}))["constraint"].as_str().unwrap().to_string();
    let held = run(&mut s, "sketch.point", json!({"point": format!("on:{}:30,2", l[1])}));
    let point = held["point"].as_str().unwrap().to_string();
    let held = ids(&held["created"]["constraints"]);
    assert_eq!(held.len(), 1, "the point is held on the wall");
    let beside = run(&mut s, "sketch.point", json!({"point": [26, 3]}))["point"].clone();
    let distance = run(&mut s, "sketch.dimension", json!({"entities": [beside, l[1]], "value": 4}));
    let distance = ids(&distance["created"]["dimensions"]);
    assert_eq!(distance.len(), 1, "one distance");
    let before = sketch(&s);
    let dof = run(&mut s, "sketch.solve", json!({}))["dof"].as_u64().unwrap();
    let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 5}));
    assert_eq!(f["released"], json!([{"id": distance[0], "kind": "LinearDimension"}]), "{f}");
    assert_eq!(f["sketch"], json!({"solved": true, "dof": dof + 4 - 5 + 1}), "{f}");
    let sk = sketch(&s);
    assert!(!sk.constraints.iter().any(|c| c.id == distance[0]), "it went with the wall");
    let on = |id: &str| sk.constraints.iter().find(|c| c.id == id).map(|c| c.kind.clone());
    let copy = sk.curve_index(f["used_up_lines"][0]["construction"].as_str().unwrap()).unwrap();
    assert_eq!(on(&vertical), Some(ConstraintKind::Vertical { l: copy }), "the direction stays, on the construction line");
    let p = sk.resolve_point(&point).unwrap();
    assert_eq!(on(&held[0]), Some(ConstraintKind::PointOnCurve { p, c: copy }), "and so does the point");
    for was in &before.points {
        let now = sk.points.iter().find(|q| q.id == was.id).unwrap_or_else(|| panic!("{} is gone", was.id));
        assert!(now.pos.dist(was.pos) < 1e-6, "{} moved from {:?} to {:?}", was.id, was.pos, now.pos);
    }
    // One undo puts every constraint back on the wall.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s).constraints, before.constraints);
}

/// The outline with its floor held level and its wall upright, `width` wide from a fixed corner at
/// the origin: the ids of its sides and of the width's parameter.
fn outline_of_a_set_width(s: &mut Session) -> (Vec<String>, String) {
    let l = outline_with_a_short_wall(s);
    run(s, "sketch.constraint.fix", json!({"entities": [format!("{}.start", l[0])]}));
    run(s, "sketch.constraint.horizontal", json!({"line": l[0]}));
    run(s, "sketch.constraint.vertical", json!({"line": l[1]}));
    let ends = json!([format!("{}.start", l[0]), format!("{}.end", l[1])]);
    let width = run(s, "sketch.dimension", json!({"entities": ends, "type": "horizontal", "value": 30}));
    (l, width["param"].as_str().unwrap().to_string())
}

/// #35963: a point held on a line a fillet uses up follows the construction line afterwards. The
/// wall stands at the outline's width and the point 2 above the floor, so 34 wide puts it at
/// (34, 2).
#[test]
fn a_point_on_a_line_a_fillet_uses_up_follows_the_construction_line() {
    let mut s = new_sketch();
    let (l, width) = outline_of_a_set_width(&mut s);
    let point = run(&mut s, "sketch.point", json!({"point": format!("on:{}:30,2", l[1])}))["point"].as_str().unwrap().to_string();
    let height = json!([format!("{}.start", l[0]), point]);
    run(&mut s, "sketch.dimension", json!({"entities": height, "type": "vertical", "value": 2}));
    let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 5}));
    assert!(f.get("released").is_none(), "everything on the wall stays: {f}");
    run(&mut s, "parameters.change", json!({"name": width, "expression": "34 mm"}));
    let sk = sketch(&s);
    let at = sk.point(sk.resolve_point(&point).unwrap()).unwrap();
    assert!(at.dist(Vec2::new(34.0, 2.0)) < 1e-6, "{at:?}");
}

/// #35963: the points Divide Curve puts on a line keep their shares of its length on the
/// construction line. The wall now ends where the arc does, r above the floor, so in quarters the
/// points stand at r/4, r/2 and 3r/4: also at the radius of 6 set later.
#[test]
fn the_points_dividing_a_line_a_fillet_uses_up_keep_their_shares() {
    let mut s = new_sketch();
    let (l, _) = outline_of_a_set_width(&mut s);
    let points = ids(&run(&mut s, "sketch.point.divide", json!({"curve": l[1], "segments": 4}))["points"]);
    assert_eq!(points.len(), 3);
    let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 5}));
    assert!(f.get("released").is_none(), "everything on the wall stays: {f}");
    for r in [5.0, 6.0] {
        run(&mut s, "parameters.change", json!({"name": f["param"], "expression": format!("{r} mm")}));
        let sk = sketch(&s);
        for (id, share) in points.iter().zip([0.25, 0.5, 0.75]) {
            let at = sk.point(sk.resolve_point(id).unwrap()).unwrap();
            assert!(at.dist(Vec2::new(30.0, share * r)) < 1e-6, "r = {r}, {id}: {at:?}");
        }
    }
}

/// #35963: a radius within the sketch's 1e-4 join tolerance of the wall's 5 mm uses it up too, and
/// the corner moves by the difference. With a fixed point on the wall and its far end fixed the
/// corner cannot: that point is let go and named, and the sketch solves. At 5 mm it stays held.
#[test]
fn a_point_that_would_stop_the_fillet_from_solving_is_let_go() {
    for (r, goes) in [(4.99991, true), (5.0, false), (5.00009, true)] {
        let mut s = new_sketch();
        let l = outline_with_a_short_wall(&mut s);
        run(&mut s, "sketch.constraint.horizontal", json!({"line": l[0]}));
        let held = run(&mut s, "sketch.point", json!({"point": format!("on:{}:30,2", l[1])}));
        let fixed = json!([held["point"], format!("{}.start", l[0]), format!("{}.end", l[1])]);
        run(&mut s, "sketch.constraint.fix", json!({"entities": fixed}));
        let held = ids(&held["created"]["constraints"]);
        let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": r}));
        assert_eq!(f["sketch"]["solved"], true, "{r}: {f}");
        let released = if goes { json!([{"id": held[0], "kind": "Coincident"}]) } else { Value::Null };
        assert_eq!(f["released"], released, "{r}: {f}");
        assert_eq!(sketch(&s).constraints.iter().any(|c| c.id == held[0]), !goes, "{r}");
    }
}

/// #35963: the same on a drawing's sheet, whose dimensions are expressions and whose edits are
/// refused when they do not solve: the fillet still works, and lets the point go.
#[test]
fn a_point_that_would_stop_a_sheets_fillet_from_solving_is_let_go() {
    for (r, goes) in [(4.99991, true), (5.0, false)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5}));
        let made = run(&mut s, "drawing.create", json!({}));
        run(&mut s, "drawing.sketch.create", json!({"owner": made["sheets"][0]["id"]}));
        run(&mut s, "sketch.line", json!({"points": [[20, 20], [50, 20], [50, 25]], "ids": ["floor", "wall"]}));
        run(&mut s, "sketch.constraint.horizontal", json!({"line": "floor"}));
        let point = run(&mut s, "sketch.point", json!({"point": [50, 22]}))["point"].clone();
        let id = run(&mut s, "sketch.constraint.coincident", json!({"a": point, "b": "wall"}))["constraint"].clone();
        run(&mut s, "sketch.constraint.fix", json!({"entities": [point, "floor.start", "wall.end"]}));
        let f = run(&mut s, "sketch.fillet", json!({"a": "floor", "b": "wall", "radius": r}));
        assert_eq!(f["sketch"]["solved"], true, "{r}: {f}");
        let released = if goes { json!([{"id": id, "kind": "Coincident"}]) } else { Value::Null };
        assert_eq!(f["released"], released, "{r}: {f}");
    }
}

/// #35963: a point on the wall stands at x = `run`, the length of a block's edge that another
/// sketch measures. The block's own sketch is then dragged from 30 to 28 wide, which leaves the
/// measuring sketch as it was stored, at 30: the fillet decides with the 28 its own solve uses. The
/// wall's far end is fixed at x = 30, so the point at 28 cannot be on it: it is let go and named, and
/// the sketch solves. With the block left at 30 the point stays held.
#[test]
fn a_fillet_lets_a_point_go_by_the_values_its_own_solve_uses() {
    for (width, goes) in [(28.0, true), (30.0, false)] {
        let mut s = new_sketch();
        let block = s.active_sketch.unwrap();
        let base = json!({"points": [[0, 0], [30, 0], [30, 20], [0, 20]], "closed": true, "ids": ["b1", "b2", "b3", "b4"]});
        run(&mut s, "sketch.line", base);
        run(&mut s, "sketch.constraint.horizontal", json!({"line": "b1"}));
        run(&mut s, "sketch.constraint.vertical", json!({"line": "b2"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": block, "distance": 5}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let measuring = s.active_sketch.unwrap();
        let run_length = run(&mut s, "sketch.dimension", json!({"entities": [{"edge": [15, 0, 0]}], "driven": true, "name": "run"}));
        assert!(close(run_length["measured"].as_f64().unwrap(), 30.0), "{run_length}");
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let outline = s.active_sketch.unwrap();
        let l = outline_with_a_short_wall(&mut s);
        run(&mut s, "sketch.constraint.vertical", json!({"line": l[1]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": [format!("{}.end", l[1])]}));
        run(&mut s, "sketch.point", json!({"point": ["run", "2"], "id": "held"}));
        let held = run(&mut s, "sketch.constraint.coincident", json!({"a": "held", "b": l[1]}))["constraint"].clone();
        run(&mut s, "sketch.finish", json!({}));
        if goes {
            run(&mut s, "sketch.edit", json!({"sketch": block}));
            run(&mut s, "sketch.move_point", json!({"point": "b2.start", "to": [width, 0]}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "sketch.edit", json!({"sketch": outline}));
        // What makes the case: the measurement stored with the design is not the model's.
        let kept = s.doc.sketch(measuring).unwrap().driven_dimensions()[0].2.unwrap();
        let live = s.model.state().driven_params()["run"].v;
        assert!(close(kept, 30.0) && close(live, width), "stored {kept}, live {live}");
        let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 5}));
        assert_eq!(f["sketch"]["solved"], true, "{width}: {f}");
        let released = if goes { json!([{"id": held, "kind": "Coincident"}]) } else { Value::Null };
        assert_eq!(f["released"], released, "{width}: {f}");
        let sk = sketch(&s);
        let at = sk.point(sk.resolve_point("held").unwrap()).unwrap();
        assert!(at.dist(Vec2::new(width, 2.0)) < 1e-6, "{width}: {at:?}");
    }
}

/// A block 30 wide whose edge a second sketch measures as `run`, then dragged to 28 wide: the
/// design still stores 30 for `run`, and the model measures 28. A third sketch, left open, has the
/// line `f1` with an offset 1 away from it, and a roof: its base `t1` is `run` long and its two
/// rafters are 14.5, so it closes at 28 and not at 30. Gives the block's sketch, the third sketch,
/// the offset's curve and dimension, and the dimensions of the roof.
fn a_roof_on_a_measured_base(s: &mut Session) -> (u64, u64, String, String, Vec<String>) {
    let block = s.active_sketch.unwrap();
    let base = json!({"points": [[0, 0], [30, 0], [30, 20], [0, 20]], "closed": true, "ids": ["b1", "b2", "b3", "b4"]});
    run(s, "sketch.line", base);
    run(s, "sketch.constraint.horizontal", json!({"line": "b1"}));
    run(s, "sketch.constraint.vertical", json!({"line": "b2"}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": block, "distance": 5}));
    run(s, "sketch.create", json!({"plane": "XY"}));
    let measuring = s.active_sketch.unwrap();
    run(s, "sketch.dimension", json!({"entities": [{"edge": [15, 0, 0]}], "driven": true, "name": "run"}));
    run(s, "sketch.finish", json!({}));
    widen_block(s, block, 28.0);
    let kept = s.doc.sketch(measuring).unwrap().driven_dimensions()[0].2.unwrap();
    let live = s.model.state().driven_params()["run"].v;
    assert!(close(kept, 30.0) && close(live, 28.0), "stored {kept}, live {live}");
    run(s, "sketch.create", json!({"plane": "XY"}));
    let roof = s.active_sketch.unwrap();
    run(s, "sketch.line", json!({"points": [[80, 0], [90, 0]], "ids": ["f1"]}));
    let copy = run(s, "sketch.offset", json!({"curves": ["f1"], "distance": 1}));
    let apex = 40.0 + (14.5_f64 * 14.5 - 14.0 * 14.0).sqrt();
    run(s, "sketch.line", json!({"points": [[0, 40], [28, 40], [14, apex]], "closed": true, "ids": ["t1", "t2", "t3"]}));
    run(s, "sketch.constraint.horizontal", json!({"line": "t1"}));
    run(s, "sketch.constraint.fix", json!({"entities": ["t1.start"]}));
    let mut dimensions = Vec::new();
    for (line, value) in [("t2", json!(14.5)), ("t3", json!(14.5)), ("t1", json!("run"))] {
        let made = run(s, "sketch.dimension", json!({"entities": [line], "value": value}));
        assert_eq!(made["sketch"]["solved"], true, "{line}: {made}");
        dimensions.extend(ids(&made["created"]["dimensions"]));
    }
    assert_eq!(dimensions.len(), 3, "{dimensions:?}");
    (block, roof, ids(&copy["curves"])[0].clone(), ids(&copy["created"]["dimensions"])[0].clone(), dimensions)
}

/// Drag the block of [`a_roof_on_a_measured_base`] to `width` in its own sketch, and finish it.
fn widen_block(s: &mut Session, block: u64, width: f64) {
    run(s, "sketch.edit", json!({"sketch": block}));
    run(s, "sketch.move_point", json!({"point": "b2.start", "to": [width, 0]}));
    run(s, "sketch.finish", json!({}));
}

/// Offset, Extend, Break Offset, Trim, Delete and Auto Constrain refused a sketch that solves, as
/// conflicting: they checked it with the length `run` had when the design was stored, not the one
/// it measures now (#4583). A drag solved with that length too, and releasing a fixed point placed
/// at x = `run` moved it there. f1's offset 2 away runs from x = 80 to 90 at y = 2 or -2, the line
/// extended to the wall ends at (95, 20), and the released point stays at x = 28.
#[test]
fn sketch_edits_solve_with_what_the_model_measures_now() {
    for case in ["offset", "extend", "break", "trim", "delete", "auto", "drag", "live drag", "release"] {
        let mut s = new_sketch();
        let (_, _, copy, copy_dimension, _) = a_roof_on_a_measured_base(&mut s);
        let reply = match case {
            "offset" => run(&mut s, "sketch.offset", json!({"curves": ["f1"], "distance": 2})),
            "extend" => {
                run(&mut s, "sketch.line", json!({"points": [[80, 20], [85, 20]], "ids": ["e1"]}));
                run(&mut s, "sketch.line", json!({"points": [[95, 10], [95, 30]], "ids": ["wall"]}));
                run(&mut s, "sketch.extend", json!({"curve": "e1", "at": [85, 20]}))
            }
            "break" => run(&mut s, "sketch.offset.break", json!({"curve": copy})),
            "trim" => run(&mut s, "sketch.trim", json!({"curve": "f1", "at": [85, 0]})),
            "delete" => run(&mut s, "sketch.delete", json!({"entities": [copy_dimension]})),
            "auto" => run(&mut s, "sketch.auto_constrain", json!({})),
            "release" => {
                run(&mut s, "sketch.point", json!({"point": ["run", "2"], "id": "held"}));
                run(&mut s, "sketch.constraint.fix", json!({"entities": ["held"], "fixed": false}))
            }
            _ => {
                let drag = json!({"entity": "f1", "from": [85, 0], "to": [85, 3], "live": case == "live drag"});
                let moved = run(&mut s, "sketch.drag", drag);
                assert!(close(moved["reached"].as_f64().unwrap(), 1.0), "{case}: {moved}");
                moved
            }
        };
        assert_eq!(reply["sketch"]["solved"], true, "{case}: {reply}");
        let sk = sketch(&s);
        let at = |point: &str| sk.point(sk.resolve_point(point).unwrap()).unwrap();
        assert!(close(at("t1.start").dist(at("t1.end")), 28.0), "{case}: {:?} {:?}", at("t1.start"), at("t1.end"));
        if case == "offset" {
            let made = ids(&reply["curves"]);
            let mut ends = [at(&format!("{}.start", made[0])), at(&format!("{}.end", made[0]))];
            ends.sort_by(|a, b| a.x.total_cmp(&b.x));
            assert!(close(ends[0].x, 80.0) && close(ends[1].x, 90.0) && ends.iter().all(|e| close(e.y.abs(), 2.0)), "{ends:?}");
        }
        if case == "extend" {
            assert!(at("e1.end").dist(Vec2::new(95.0, 20.0)) < 1e-6, "{:?}", at("e1.end"));
        }
        if case == "release" {
            assert!(at("held").dist(Vec2::new(28.0, 2.0)) < 1e-6, "{:?}", at("held"));
        }
    }
}

/// With the block 32 wide the roof cannot close (14.5 + 14.5 = 29), so the sketch does conflict.
/// Each command that needs it solved says which constraints to change, the roof's three
/// dimensions among them, and leaves the sketch as it was (#4583).
#[test]
fn offset_tools_name_the_constraints_that_do_not_solve() {
    let mut s = new_sketch();
    let (block, roof, copy, copy_dimension, dimensions) = a_roof_on_a_measured_base(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    widen_block(&mut s, block, 32.0);
    run(&mut s, "sketch.edit", json!({"sketch": roof}));
    let before = sketch(&s);
    for (id, params, why) in [
        ("sketch.offset", json!({"curves": ["f1"], "distance": 2}), "solve the existing sketch constraints before offsetting"),
        ("sketch.extend", json!({"curve": "f1", "at": [90, 0]}), "solve the existing sketch constraints before extending"),
        ("sketch.offset.break", json!({"curve": copy}), "cannot break an offset with conflicting dimensions"),
        ("sketch.trim", json!({"curve": "f1", "at": [85, 0]}), "cannot release an offset with conflicting dimensions"),
        ("sketch.delete", json!({"entities": [copy_dimension]}), "cannot remove an offset dimension from a conflicting sketch"),
    ] {
        let error = s.execute(id, &params).unwrap_err().to_string();
        let (_, named) = error.split_once(&format!("{why} (conflicting: ")).unwrap_or_else(|| panic!("{id}: {error}"));
        let named: Vec<&str> = named.trim_end_matches(')').split(", ").collect();
        assert!(dimensions.iter().all(|d| named.contains(&d.as_str())), "{id}: {error}, not all of {dimensions:?}");
        assert!(!named.contains(&copy_dimension.as_str()), "{id}: {error}");
        assert_eq!(sketch(&s), before, "{id}");
    }
}

/// A rounded outline with an offset `gap` inside it, then five lines `u0` to `u4`, drawn after it,
/// `u0` with an offset of its own. `gap` then grows past the outline's corner radius of 2, so the
/// offset's four corner arcs go when the sketch is solved, and the lines move up in its list of
/// curves. `gap` is a parameter, or follows a length another sketch measures (`measured`). Gives
/// the offset's dimension.
fn an_offset_whose_corners_went(s: &mut Session, measured: bool) -> String {
    let block = s.active_sketch.unwrap();
    let gap = if measured {
        run(s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 20], [0, 20]], "closed": true, "ids": ["b1", "b2", "b3", "b4"]}));
        run(s, "sketch.constraint.horizontal", json!({"line": "b1"}));
        run(s, "sketch.constraint.vertical", json!({"line": "b2"}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": block, "distance": 5}));
        run(s, "sketch.create", json!({"plane": "XY"}));
        run(s, "sketch.dimension", json!({"entities": [{"edge": [15, 0, 0]}], "driven": true, "name": "run"}));
        run(s, "sketch.finish", json!({}));
        run(s, "sketch.create", json!({"plane": "XY"}));
        "run - 29 mm"
    } else {
        run(s, "parameters.add", json!({"name": "gap", "expression": "1 mm"}));
        "gap"
    };
    let outline = s.active_sketch.unwrap();
    let sides = ids(&run(s, "sketch.rectangle.two_point", json!({"p0": [-20, -45], "p1": [20, -15]}))["curves"]);
    let corners: Vec<String> = sides.iter().map(|side| format!("{side}.start")).collect();
    run(s, "sketch.fillet", json!({"points": corners, "radius": "2 mm"}));
    let inside = run(s, "sketch.offset", json!({"curves": [sides[0]], "distance": gap, "side": [0, -30]}));
    for i in 0..5 {
        let y = 100 + 10 * i;
        run(s, "sketch.line", json!({"points": [[0, y], [10, y]], "ids": [format!("u{i}")]}));
    }
    run(s, "sketch.offset", json!({"curves": ["u0"], "distance": 1}));
    run(s, "sketch.finish", json!({}));
    if measured {
        widen_block(s, block, 32.0);
    } else {
        run(s, "parameters.change", json!({"name": "gap", "expression": "3 mm"}));
    }
    run(s, "sketch.edit", json!({"sketch": outline}));
    let arcs = |sk: &Sketch| sk.curves.iter().filter(|c| matches!(c.kind, CurveKind::Arc { .. })).count();
    assert_eq!((arcs(s.doc.sketch(outline).unwrap()), arcs(&sketch(s))), (8, 4), "stored and shown arcs");
    ids(&inside["created"]["dimensions"])[0].clone()
}

/// Delete, Trim and Drag find the curve they were given by its id once the sketch is solved: a
/// solve that takes an offset's corner arcs away renumbers the curves after them, and the
/// position found before it named another line. Only `u1` (or the trimmed `u0`) goes or moves.
#[test]
fn a_curve_is_found_again_after_an_offset_loses_its_corners() {
    let mut wrong = Vec::new();
    for measured in [false, true] {
        for case in ["delete", "trim", "trim path", "drag"] {
            let mut s = new_sketch();
            let dimension = an_offset_whose_corners_went(&mut s, measured);
            let shown = |s: &Session| -> std::collections::BTreeMap<String, f64> {
                let sk = sketch(s);
                (0..5).filter_map(|i| Some((format!("u{i}"), sk.point(sk.resolve_point(&format!("u{i}.start"))?)?.y))).collect()
            };
            let mut want = shown(&s);
            assert_eq!(want.len(), 5, "{want:?}");
            let (id, params) = match case {
                "delete" => ("sketch.delete", json!({"entities": [dimension, "u1"]})),
                "trim" => ("sketch.trim", json!({"curve": "u0", "at": [5, 100]})),
                "trim path" => ("sketch.trim.path", json!({"points": [[5, 99.5], [5, 100.5]]})),
                _ => ("sketch.drag", json!({"entity": "u1", "from": [5, 110], "to": [5, 113]})),
            };
            match case {
                "delete" => want.remove("u1"),
                "drag" => want.insert("u1".into(), 113.0),
                _ => want.remove("u0"),
            };
            match s.execute(id, &params) {
                Ok(_) if shown(&s).iter().map(|(k, y)| (k, (y * 1e6).round())).eq(want.iter().map(|(k, y)| (k, (y * 1e6).round()))) => {}
                Ok(_) => wrong.push(format!("measured {measured}, {case}: {:?}, not {want:?}", shown(&s))),
                Err(e) => wrong.push(format!("measured {measured}, {case}: {e}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #35963: the end of the floor's offset, 3 below it, is held on the wall's line. The fillet cuts
/// the floor back to x = 25 and the offset with it, so holding that end at the wall would tilt the
/// wall, or conflict where the wall is fixed upright. It is let go and named, the offset ends at
/// (25, -3), and nothing else moves. A point on the wall that the offset does not take along stays
/// held.
#[test]
fn an_offsets_end_held_on_a_line_a_fillet_uses_up_does_not_pull_the_sketch() {
    for (offset_end, upright) in [(true, false), (true, true), (false, false)] {
        let mut s = new_sketch();
        let l = outline_with_a_short_wall(&mut s);
        let below = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 3, "side": [15, -5], "chain": false}));
        let end = format!("{}.end", below["curves"][0].as_str().unwrap());
        let held = if offset_end {
            run(&mut s, "sketch.constraint.coincident", json!({"a": end, "b": l[1]}))["constraint"].clone()
        } else {
            run(&mut s, "sketch.point", json!({"point": format!("on:{}:30,2", l[1])}))["created"]["constraints"][0].clone()
        };
        if upright {
            run(&mut s, "sketch.constraint.fix", json!({"entities": [format!("{}.end", l[1])]}));
            run(&mut s, "sketch.constraint.vertical", json!({"line": l[1]}));
        }
        let before = sketch(&s);
        let end = before.points[before.resolve_point(&end).unwrap()].id.clone();
        let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 5}));
        let case = format!("offset end {offset_end}, upright {upright}: {f}");
        assert_eq!(f["sketch"]["solved"], true, "{case}");
        let released = if offset_end { json!([{"id": held, "kind": "Coincident"}]) } else { Value::Null };
        assert_eq!(f["released"], released, "{case}");
        let sk = sketch(&s);
        for was in &before.points {
            let now = sk.points.iter().find(|q| q.id == was.id).unwrap_or_else(|| panic!("{} is gone", was.id));
            let to = if was.id == end { Vec2::new(25.0, -3.0) } else { was.pos };
            assert!(now.pos.dist(to) < 1e-6, "{case}: {} is at {:?}, not {to:?}", was.id, now.pos);
        }
    }
}

/// #35963: a 20 x 10 rectangle rounded with r = 5 at all four corners in one call is a slot: both
/// 10 mm ends are used up, each by the second of its two rounds, so the arcs run into each other
/// and no construction line is left. The reply names both ends, the Vertical each had and the
/// constraint holding a point on one of them, and lists no tangency that an end took with it.
#[test]
fn a_slot_made_by_filleting_names_both_ends_it_uses_up() {
    let mut s = new_sketch();
    let l = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}))["curves"]);
    let on_ends: Vec<Value> = {
        let sk = sketch(&s);
        let ends = [sk.curve_index(&l[1]).unwrap(), sk.curve_index(&l[3]).unwrap()];
        let on = |k: &ConstraintKind| matches!(k, ConstraintKind::Vertical { l } if ends.contains(l));
        sk.constraints.iter().filter(|c| on(&c.kind)).map(|c| json!({"id": c.id, "kind": "Vertical"})).collect()
    };
    assert_eq!(on_ends.len(), 2, "each end is held vertical");
    let held = run(&mut s, "sketch.point", json!({"point": format!("on:{}:20,7", l[1])}));
    let on_ends = [on_ends[0].clone(), json!({"id": held["created"]["constraints"][0], "kind": "Coincident"}), on_ends[1].clone()].to_vec();
    let f = run(&mut s, "sketch.fillet", json!({"points": ["l1.start", "l1.end", "l2.end", "l3.end"], "radius": 5}));
    assert_constraints_exist(&s, &f);
    assert_eq!(f["used_up_lines"], json!([{"line": l[1]}, {"line": l[3]}]), "{f}");
    assert_eq!(f["released"], Value::Array(on_ends), "{f}");
    let area = profiles(&s);
    assert!(area.len() == 1 && close(area[0], 100.0 + std::f64::consts::PI * 25.0), "{area:?}");
}

/// #35963: a later corner of the same call may name, as `a`, the construction line an earlier one
/// leaves. When it uses that line up too, the reply names only the user's own line, with the
/// construction line that is in the sketch at the end, and a point held on the line is held there.
#[test]
fn a_used_up_lines_construction_line_is_one_the_sketch_has() {
    // The id the construction line gets, from the same first corner alone.
    let mut s = new_sketch();
    let l = outline_with_a_short_wall(&mut s);
    let f = run(&mut s, "sketch.fillet", json!({"a": l[0], "b": l[1], "radius": 5}));
    let first = f["used_up_lines"][0]["construction"].as_str().unwrap().to_string();
    let mut s = new_sketch();
    let l = outline_with_a_short_wall(&mut s);
    let held = run(&mut s, "sketch.point", json!({"point": format!("on:{}:30,2", l[1])}));
    let f = run(&mut s, "sketch.fillet", json!({"points": [{"a": l[0], "b": l[1]}, {"a": first, "b": l[2]}], "radius": 5}));
    let sk = sketch(&s);
    assert!(sk.curve_index(&first).is_none(), "the second corner used it up: {f}");
    let used = f["used_up_lines"].as_array().unwrap();
    assert_eq!(used.len(), 1, "one line of the user's went: {f}");
    assert_eq!(used[0]["line"], json!(l[1]), "{f}");
    let left = used[0]["construction"].as_str().unwrap();
    assert!(sk.curve_index(left).is_some_and(|c| sk.curves[c].construction), "`{left}` is in the sketch: {f}");
    assert!(!f["warning"].as_str().unwrap().contains(&first), "{f}");
    // The point held on the wall is held on the line left at the end, and is not named as gone.
    assert!(f.get("released").is_none(), "{f}");
    let on = sk.constraints.iter().find(|c| held["created"]["constraints"][0] == json!(c.id)).map(|c| c.kind.clone());
    let p = sk.resolve_point(held["point"].as_str().unwrap()).unwrap();
    assert_eq!(on, Some(ConstraintKind::PointOnCurve { p, c: sk.curve_index(left).unwrap() }));
}

/// A radius refused for a square 25.4 mm (1 in) on a side, in a design of `units`: by a rounded rectangle on a copy of
/// it, or by a fillet of its corner.
fn radius_refused(units: &str, rounded: bool, radius: &str) -> String {
    let mut s = Session::default();
    s.doc_mut().units = units.into();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let square = json!({"p0": ["0 mm", "0 mm"], "p1": ["25.4 mm", "25.4 mm"]});
    let l = ids(&run(&mut s, "sketch.rectangle.two_point", square)["curves"]);
    let corner = shared_corner(&sketch(&s), &l[0], &l[1]);
    let (id, params) = if rounded {
        ("sketch.rectangle.rounded", json!({"p0": ["0 mm", "30 mm"], "p1": ["25.4 mm", "55.4 mm"], "radius": radius}))
    } else {
        ("sketch.fillet", json!({"points": [corner], "radius": radius}))
    };
    s.execute(id, &params).expect_err("a radius past the side is refused").to_string()
}

/// A rounded rectangle refuses a radius past half its shorter side in the design's length unit: half of 25.4 mm is
/// 12.7 mm in a millimetre design and 0.5 in in an inch design.
#[test]
fn a_rounded_rectangles_refused_radius_names_half_its_side_in_the_designs_unit() {
    let (mm, inch) = (radius_refused("mm", true, "13 mm"), radius_refused("in", true, "13 mm"));
    assert!(mm.contains("(12.700 mm)"), "{mm}");
    assert!(inch.contains("(0.5 in)") && !inch.contains("mm"), "{inch}");
}

/// A fillet refuses a radius too large for its corner in the design's length unit: 25.5 mm needs 25.5 mm of each line,
/// which an inch design says as 1.00393701 in, of a largest radius of 25.4 mm, which it says as 1 in.
#[test]
fn a_fillets_refused_radius_names_the_lengths_in_the_designs_unit() {
    let (mm, inch) = (radius_refused("mm", false, "25.5 mm"), radius_refused("in", false, "25.5 mm"));
    assert!(mm.contains("needs 25.500 mm of each line") && mm.contains("largest radius is 25.4 mm"), "{mm}");
    assert!(inch.contains("needs 1.00393701 in of each line") && inch.contains("largest radius is 1 in") && !inch.contains("mm"), "{inch}");
}

/// A rectangle drawn as four separate lines (each its own points, the corners held by
/// coincident constraints) offsets as one closed shape, every side the same way. Its lines used
/// to be offset one by one, each to the left of the way it was drawn: both horizontals moved up
/// and the corners came apart.
#[test]
fn offset_of_lines_drawn_one_by_one_stays_a_closed_shape() {
    let mut s = new_sketch();
    for pts in [[[0, 0], [20, 0]], [[20, 0], [20, 10]], [[0, 10], [20, 10]], [[0, 0], [0, 10]]] {
        run(&mut s, "sketch.line", json!({"points": pts}));
    }
    let r = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": 2}));
    let made: Vec<String> = r["curves"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
    assert_eq!(made.len(), 4, "{r}");
    let sk = sketch(&s);
    let ends: Vec<(Vec2, Vec2)> = made
        .iter()
        .map(|id| match sk.curves[sk.curve_index(id).unwrap()].kind {
            CurveKind::Line { a, b } => (sk.points[a].pos, sk.points[b].pos),
            _ => panic!("{id} is not a line"),
        })
        .collect();
    // Every side 2 in: the bottom up, the top down, the sides in.
    let mut ys: Vec<f64> = ends.iter().filter(|e| (e.0.y - e.1.y).abs() < 1e-9).map(|e| e.0.y).collect();
    let mut xs: Vec<f64> = ends.iter().filter(|e| (e.0.x - e.1.x).abs() < 1e-9).map(|e| e.0.x).collect();
    ys.sort_by(f64::total_cmp);
    xs.sort_by(f64::total_cmp);
    assert!(ys.len() == 2 && (ys[0] - 2.0).abs() < 1e-9 && (ys[1] - 8.0).abs() < 1e-9, "{ys:?}");
    assert!(xs.len() == 2 && (xs[0] - 2.0).abs() < 1e-9 && (xs[1] - 18.0).abs() < 1e-9, "{xs:?}");
    assert_closed_offset(&sk, &made);
}

#[test]
fn offset_of_trimmed_circle_and_fillet_chains_coincident_ends() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0]]}));
    run(&mut s, "sketch.trim", json!({"curve": "c1", "at": [0, -10]}));
    run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [-15, 0]}));
    run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [15, 0]}));
    // A point on the line alone is a different case: #5019 explicitly joins these ends
    // with Coincident, while the fillet makes its own two shared ends.
    run(&mut s, "sketch.constraint.coincident", json!({"a": "c1.end", "b": "l1.start"}));
    let fillet = run(&mut s, "sketch.fillet", json!({"a": "c1", "b": "l1", "radius": 1}));
    let arc = ids(&fillet["curves"])[0].clone();
    assert_eq!(profiles(&s).len(), 1);
    let r = run(&mut s, "sketch.offset", json!({"curves": ["c1", "l1", arc], "distance": -0.5}));
    assert_eq!(r["sides"].as_array().unwrap().len(), 1, "{r}");
    let made = ids(&r["curves"]);
    assert_eq!(made.len(), 3, "{r}");
    let sk = sketch(&s);
    assert_closed_offset(&sk, &made);
    let mut radii: Vec<_> = made
        .iter()
        .filter_map(|id| match sk.curves[sk.curve_index(id).unwrap()].kind {
            CurveKind::Arc { c, a, .. } => Some(sk.points[c].pos.dist(sk.points[a].pos)),
            _ => None,
        })
        .collect();
    radii.sort_by(f64::total_cmp);
    assert!(radii.len() == 2 && close(radii[0], 1.5) && close(radii[1], 10.5), "{radii:?}");
}

#[test]
fn offset_of_separately_drawn_fillet_and_chamfer_stays_closed() {
    let mut s = new_sketch();
    for points in [[[0, 0], [20, 0]], [[20, 0], [20, 10]], [[0, 10], [20, 10]], [[0, 0], [0, 10]]] {
        run(&mut s, "sketch.line", json!({"points": points}));
    }
    run(&mut s, "sketch.fillet", json!({"a": "l1", "b": "l2", "radius": 2}));
    run(&mut s, "sketch.chamfer.equal_distance", json!({"a": "l3", "b": "l4", "distance": 1}));
    let sources: Vec<_> = sketch(&s).curves.iter().map(|c| c.id.clone()).collect();
    assert_eq!(profiles(&s).len(), 1);
    let r = run(&mut s, "sketch.offset", json!({"curves": sources, "distance": 1}));
    assert_eq!(r["sides"].as_array().unwrap().len(), 1, "{r}");
    let made = ids(&r["curves"]);
    assert_eq!(made.len(), 6, "{r}");
    let sk = sketch(&s);
    assert_closed_offset(&sk, &made);
    let radii: Vec<_> = made
        .iter()
        .filter_map(|id| match sk.curves[sk.curve_index(id).unwrap()].kind {
            CurveKind::Arc { c, a, .. } => Some(sk.points[c].pos.dist(sk.points[a].pos)),
            _ => None,
        })
        .collect();
    assert!(radii.len() == 1 && close(radii[0], 1.0), "{radii:?}");
}

#[test]
fn offset_chain_mirror_patterns_move_scale() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    // Outward offset by 2 (toward a point outside).
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 2, "side": [20, -10]}));
    assert_eq!(ids(&o["curves"]).len(), 4, "{o}");
    let a = profiles(&s);
    assert!(close(a[1], 44.0 * 34.0 - 1200.0) || close(a.iter().sum::<f64>(), 44.0 * 34.0), "{a:?}");
    // Circle offset inward.
    let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [100, 0], "radius": 10}))["curves"])[0].clone();
    run(&mut s, "sketch.offset", json!({"curves": [c], "distance": 3, "side": [100, 0]}));
    // Mirror a circle about a vertical line.
    let m = ids(&run(&mut s, "sketch.line", json!({"points": [[120, -50], [120, 50]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.mirror", json!({"entities": [c], "line": m}));
    let mc = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    assert!(sk.center(sk.curve_index(&mc).unwrap()).unwrap().dist(Vec2::new(140.0, 0.0)) < 1e-7);
    // Circular pattern of the mirrored circle: 4 around (120, 0).
    let r = run(&mut s, "sketch.pattern.circular", json!({"entities": [mc], "center": [120, 0], "count": 4}));
    assert_eq!(ids(&r["curves"]).len(), 3);
    let sk = sketch(&s);
    let c2 = sk.center(sk.curve_index(&ids(&r["curves"])[0]).unwrap()).unwrap();
    assert!(c2.dist(Vec2::new(120.0, 20.0)) < 1e-7, "{c2:?}");
    // Rectangular pattern 3 x 2.
    let small = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 100], "radius": 1}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.pattern.rectangular", json!({"entities": [small], "count": 3, "spacing": 5, "count2": 2, "spacing2": 4}));
    assert_eq!(ids(&r["curves"]).len(), 5);
    // Move and scale.
    run(&mut s, "sketch.move", json!({"entities": [small], "translate": [0, 10]}));
    run(&mut s, "sketch.scale", json!({"entities": [small], "base": [0, 110], "factor": 3}));
    let sk = sketch(&s);
    let ci = sk.curve_index(&small).unwrap();
    assert!(sk.center(ci).unwrap().dist(Vec2::new(0.0, 110.0)) < 1e-7);
    assert!(close(sk.radius(ci).unwrap(), 3.0));
    let r = run(&mut s, "sketch.move", json!({"entities": [small], "angle": 90, "center": [0, 0], "copy": true}));
    let cp = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    assert!(sk.center(sk.curve_index(&cp).unwrap()).unwrap().dist(Vec2::new(-110.0, 0.0)) < 1e-7);
}

/// A pattern copy picked without its original is put straight back by the pattern. Move,
/// Transform and Scale say so and change nothing instead of reporting success; the original and
/// the copies without their pattern relation still move.
#[test]
fn a_pattern_copy_picked_without_its_original_is_not_reported_as_moved() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 5]]}))["curves"])[0].clone();
    let copy = ids(&run(&mut s, "sketch.pattern.rectangular", json!({"entities": [line], "count": 2, "spacing": 40}))["curves"])[0].clone();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [100, 0], "radius": 3}))["curves"])[0].clone();
    let round = ids(&run(&mut s, "sketch.pattern.circular", json!({"entities": [circle], "center": [120, 0], "count": 4}))["curves"])[0].clone();
    let end = {
        let sk = sketch(&s);
        let (a, _) = sk.curves[sk.curve_index(&copy).unwrap()].kind.ends().unwrap();
        sk.points[a].id.clone()
    };
    let before = sketch(&s);
    let cases = [
        ("sketch.move", json!({"entities": [copy], "translate": [0, 30]}), &copy, &line),
        ("sketch.move", json!({"entities": [end], "translate": [0, 30]}), &end, &line),
        ("sketch.transform", json!({"entities": [copy], "angle": 90, "center": [50, 0]}), &copy, &line),
        ("sketch.scale", json!({"entities": [copy], "base": [0, 0], "factor": 2}), &copy, &line),
        ("sketch.move", json!({"entities": [round], "translate": [0, 30]}), &round, &circle),
        // The centre stays, so only the radius is asked to change.
        ("sketch.scale", json!({"entities": [round], "base": [120, -20], "factor": 2}), &round, &circle),
    ];
    for (command, params, picked, original) in cases {
        let error = s.execute(command, &params).map(|r| r.to_string()).unwrap_err().to_string();
        assert!(error.contains(&format!("`{picked}` is a pattern copy")) && error.contains(&format!("(`{original}`)")), "{command}: {error}");
        assert_eq!(sketch(&s), before, "{command} {params}");
    }
    // Picked with its original, the copy follows it.
    run(&mut s, "sketch.move", json!({"entities": [line, copy], "translate": [0, 30]}));
    let sk = sketch(&s);
    let (a, _) = sk.curves[sk.curve_index(&copy).unwrap()].kind.ends().unwrap();
    assert!(sk.point(a).unwrap().dist(Vec2::new(50.0, 30.0)) < 1e-7, "{:?}", sk.point(a));
    // The other thing the message offers: without the relation the copy is ordinary geometry.
    let error = s.execute("sketch.move", &json!({"entities": [copy], "translate": [0, 30]})).unwrap_err().to_string();
    let relation = error.split("relation `").nth(1).and_then(|rest| rest.split('`').next()).unwrap().to_string();
    run(&mut s, "sketch.delete", json!({"entities": [relation]}));
    run(&mut s, "sketch.move", json!({"entities": [copy], "translate": [0, 30]}));
    let sk = sketch(&s);
    let (a, _) = sk.curves[sk.curve_index(&copy).unwrap()].kind.ends().unwrap();
    assert!(sk.point(a).unwrap().dist(Vec2::new(50.0, 60.0)) < 1e-7, "{:?}", sk.point(a));
}

/// A selection that holds a pattern copy without its original along with other curves moves the
/// other curves as before, and the answer names the copies that stayed and the way out. Only when
/// nothing in the selection moves is the call refused.
#[test]
fn a_pattern_copy_picked_with_other_curves_lets_them_move_and_says_it_stayed() {
    let new = || {
        let mut s = new_sketch();
        let line = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 5]]}))["curves"])[0].clone();
        let copies = ids(&run(&mut s, "sketch.pattern.rectangular", json!({"entities": [line], "count": 3, "spacing": 40}))["curves"]);
        let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [60, 70], "radius": 4}))["curves"])[0].clone();
        (s, line, copies, circle)
    };
    let center = |s: &Session, c: &str| {
        let sk = sketch(s);
        let i = sk.curve_index(c).unwrap();
        (sk.center(i).unwrap(), sk.radius(i).unwrap())
    };
    let start = |s: &Session, c: &str| {
        let sk = sketch(s);
        sk.point(sk.curves[sk.curve_index(c).unwrap()].kind.ends().unwrap().0).unwrap()
    };
    let cases = [
        ("sketch.move", json!({"translate": [0, 30]}), Vec2::new(60.0, 100.0), 4.0),
        ("sketch.transform", json!({"angle": 90, "center": [0, 0]}), Vec2::new(-70.0, 60.0), 4.0),
        ("sketch.scale", json!({"base": [0, 0], "factor": 2}), Vec2::new(120.0, 140.0), 8.0),
    ];
    for (command, mut params, at, radius) in cases {
        let (mut s, _, copies, circle) = new();
        params["entities"] = json!([copies[0], copies[1], circle]);
        let r = run(&mut s, command, params);
        let warning = r["warning"].as_str().unwrap_or_default();
        for copy in &copies {
            assert!(warning.contains(&format!("`{copy}`")), "{command}: {warning}");
        }
        assert!(warning.contains("are pattern copies and stayed"), "{command}: {warning}");
        assert_eq!(ids(&r["curves"]), vec![circle.clone()], "{command}");
        let (c, rr) = center(&s, &circle);
        assert!(c.dist(at) < 1e-7 && close(rr, radius), "{command}: {c:?} {rr}");
        assert!(start(&s, &copies[0]).dist(Vec2::new(50.0, 0.0)) < 1e-7, "{command}");
    }
    // A line drawn on from a copy, picked with it: the line's free end moves.
    let (mut s, _, copies, _) = new();
    let sk = sketch(&s);
    let end = sk.points[sk.curves[sk.curve_index(&copies[0]).unwrap()].kind.ends().unwrap().1].id.clone();
    let tail = ids(&run(&mut s, "sketch.line", json!({"points": [end, [70, 40]]}))["curves"])[0].clone();
    let sk = sketch(&s);
    assert_eq!(sk.points[sk.curves[sk.curve_index(&tail).unwrap()].kind.ends().unwrap().0].id, end, "the tail starts on the copy");
    let r = run(&mut s, "sketch.move", json!({"entities": [copies[0], tail], "translate": [0, 30]}));
    assert!(r["warning"].as_str().unwrap_or_default().contains("is a pattern copy and stayed"), "{r}");
    let sk = sketch(&s);
    let free = sk.point(sk.curves[sk.curve_index(&tail).unwrap()].kind.ends().unwrap().1).unwrap();
    assert!(free.dist(Vec2::new(70.0, 70.0)) < 1e-7, "{free:?}");
    // Nothing else picked moves (a circle turned about its own centre): still refused.
    let (mut s, _, copies, circle) = new();
    let before = sketch(&s);
    let error = s.execute("sketch.transform", &json!({"entities": [copies[0], circle], "angle": 90, "center": [60, 70]})).unwrap_err().to_string();
    assert!(error.contains(&format!("`{}` is a pattern copy", copies[0])), "{error}");
    assert_eq!(sketch(&s), before);
}

/// With more than one original, the move of one does not stand for the copy of another: each
/// picked copy is judged by itself. A turn about an original's point leaves that point's copy
/// where it was and is still accepted, and so is a scale too small to move anything.
#[test]
fn a_pattern_copy_is_judged_apart_from_the_other_copies_of_its_pattern() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 5]]}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 20], [20, 25]]}))["curves"])[0].clone();
    let copies = ids(&run(&mut s, "sketch.pattern.rectangular", json!({"entities": [a, b], "count": 2, "spacing": 40}))["curves"]);
    let start = |sk: &Sketch, curve: &String| sk.curves[sk.curve_index(curve).unwrap()].kind.ends().unwrap().0;
    let before = sketch(&s);
    let r = run(&mut s, "sketch.move", json!({"entities": [a, copies[1]], "translate": [0, 30]}));
    let warning = r["warning"].as_str().unwrap_or_default();
    assert!(warning.contains(&format!("`{}` is a pattern copy", copies[1])) && warning.contains(&format!("(`{a}`, `{b}`)")), "{r}");
    assert!(!ids(&r["curves"]).contains(&copies[1]), "{r}");
    let sk = sketch(&s);
    assert!(sk.point(start(&sk, &a)).unwrap().dist(Vec2::new(10.0, 30.0)) < 1e-7);
    assert!(sk.point(start(&sk, &copies[1])).unwrap().dist(Vec2::new(50.0, 20.0)) < 1e-7);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s), before);
    // Nothing to move: not a refusal.
    run(&mut s, "sketch.scale", json!({"entities": [copies[0]], "base": [0, 0], "factor": 1.000000000000001}));
    // A turn about the original's start: the copy of that point stays, the rest follows.
    let pivot = before.points[start(&before, &a)].id.clone();
    let stays = before.points[start(&before, &copies[0])].id.clone();
    run(&mut s, "sketch.transform", json!({"entities": [a, pivot, copies[0], stays], "angle": 90, "center": [10, 0]}));
    let sk = sketch(&s);
    assert!(sk.point(start(&sk, &copies[0])).unwrap().dist(Vec2::new(50.0, 0.0)) < 1e-7);
    // The other copy with its own original.
    run(&mut s, "sketch.move", json!({"entities": [b, copies[1]], "translate": [0, 30]}));
    let sk = sketch(&s);
    assert!(sk.point(start(&sk, &copies[1])).unwrap().dist(Vec2::new(50.0, 50.0)) < 1e-7);

    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [100, 0], "radius": 3}))["curves"])[0].clone();
    let round = ids(&run(&mut s, "sketch.pattern.circular", json!({"entities": [circle], "center": [120, 0], "count": 4}))["curves"])[0].clone();
    // A change of radius below the tolerance asks for nothing.
    run(&mut s, "sketch.scale", json!({"entities": [round], "base": [120, -20], "factor": 1.000000000001}));
}

/// #15697: the Transform tool turns a rounded square about its middle. Picked by its sides and
/// corner arcs, with a corner drawn on the origin, it turns whole: every point of its curves and
/// its centre point land where the rotation puts them, so the square does not come out as a
/// trapezoid (the corner's hold on the origin is let go, as Move does).
#[test]
fn rotation_turns_a_rounded_square_whole() {
    for command in ["sketch.transform", "sketch.move"] {
        for angle in [45.0, 30.0] {
            let at = format!("{command} {angle}");
            let mut s = new_sketch();
            let r = run(&mut s, "sketch.rectangle.rounded", json!({"p0": [0, 0], "p1": [20, 20], "radius": 3}));
            let source = ids(&r["curves"]);
            assert_eq!(source.len(), 8, "four sides and four corner arcs: {r}");
            let before = sketch(&s);
            let mut shape: Vec<usize> = source.iter().flat_map(|id| before.curves[before.curve_index(id).unwrap()].kind.point_ids()).collect();
            shape.push(before.points.iter().position(|p| Some(p.id.as_str()) == r["centre"].as_str()).unwrap());
            let out = run(&mut s, command, json!({"entities": source, "angle": angle, "center": [10, 10]}));
            assert_eq!(out["sketch"]["solved"], true, "{at}: {out}");
            let after = sketch(&s);
            let (sin, cos) = f64::to_radians(angle).det_sin_cos();
            let c = Vec2::new(10.0, 10.0);
            for i in shape {
                let (p, q) = (before.points[i].pos - c, after.points[i].pos);
                let expected = c + Vec2::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos);
                assert!(q.dist(expected) < 1e-6, "{at}: point {} at {q:?}, expected {expected:?}", before.points[i].id);
            }
        }
    }
}

/// A horizontal dimension to the edge of a circle, from a point or from another circle, turns
/// with what it measures: vertical after a quarter turn, horizontal after a half turn, gone at
/// any other angle, and nothing moves from where the turn puts it. The circles have radii 5 and 3
/// and centres 20 apart along x; the point is 30 right of the first centre.
#[test]
fn move_rotation_turns_horizontal_dimensions_to_circles() {
    use solidcraft_sketch::LinearAxis;
    for (angle, turned) in [(90.0, Some(LinearAxis::Vertical)), (180.0, Some(LinearAxis::Horizontal)), (30.0, None)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 12], "radius": 3}));
        run(&mut s, "sketch.point", json!({"point": [30, 8], "id": "pt"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "type": "horizontal"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["pt", "c1"], "far": ["c1"], "type": "horizontal"}));
        let out = run(&mut s, "sketch.move", json!({"entities": ["c1", "c2", "pt"], "angle": angle, "center": [0, 0]}));
        assert_eq!(out["sketch"]["solved"], true, "{angle}: {out}");
        let after = sketch(&s);
        let (sin, cos) = f64::to_radians(angle).det_sin_cos();
        for (id, x, y) in [("c1.center", 0.0, 0.0), ("c2.center", 20.0, 12.0), ("pt", 30.0, 8.0)] {
            let at = after.resolve_point(id).and_then(|p| after.point(p)).unwrap();
            assert!(at.dist(Vec2::new(x * cos - y * sin, x * sin + y * cos)) < 1e-6, "{angle}: {id} at {at:?}");
        }
        let axes: Vec<LinearAxis> = after
            .constraints
            .iter()
            .filter_map(|c| match c.kind {
                ConstraintKind::CircleCircleDistance { axis, .. } | ConstraintKind::PointCircleDistance { axis, far: true, .. } => Some(axis),
                _ => None,
            })
            .collect();
        assert_eq!(axes, turned.map_or(vec![], |axis| vec![axis; 2]), "{angle}");
    }
}

/// #4645: rotating a constrained 40 × 10 rectangle turns it at its size. Horizontal and vertical
/// relations and dimensions swap at odd quarter turns, stay at half turns and go at other angles;
/// lengths stay. A rotated copy is unconstrained and leaves the original as it was.
#[test]
fn move_rotation_turns_axis_constraints() {
    for (angle, swap) in [(90.0, Some(true)), (-90.0, Some(true)), (450.0, Some(true)), (180.0, Some(false)), (30.0, None)] {
        for dims in ["none", "length", "horizontal"] {
            for copy in [false, true] {
                let at = format!("angle={angle}, dims={dims}, copy={copy}");
                let mut s = new_sketch();
                let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 10]}));
                let source = ids(&r["curves"]);
                if dims != "none" {
                    for (i, value, ty) in [(0, 40, dims), (1, 10, if dims == "length" { "length" } else { "vertical" })] {
                        run(&mut s, "sketch.dimension", json!({"entities": [source[i]], "value": value, "type": ty}));
                    }
                }
                let before = sketch(&s);
                let out = run(&mut s, "sketch.move", json!({"entities": source, "angle": angle, "center": [0, 0], "copy": copy}));
                assert_eq!(out["sketch"]["solved"], true, "{at}: {out}");
                let after = sketch(&s);
                let (sin, cos) = f64::to_radians(angle).det_sin_cos();
                for (i, id) in ids(&out["curves"]).iter().enumerate() {
                    let new = after.curve_index(id).unwrap();
                    let old = before.curves[before.curve_index(&source[i]).unwrap()].kind.point_ids();
                    for (p, q) in old.iter().zip(&after.curves[new].kind.point_ids()) {
                        let p = before.point(*p).unwrap();
                        let expected = Vec2::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos);
                        assert!(after.point(*q).unwrap().dist(expected) < 1e-6, "{at}: {after:?}");
                    }
                    let horizontal_source = i % 2 == 0;
                    let axes: Vec<bool> = after
                        .constraints
                        .iter()
                        .filter_map(|c| match c.kind {
                            ConstraintKind::Horizontal { l } if l == new => Some(true),
                            ConstraintKind::Vertical { l } if l == new => Some(false),
                            _ => None,
                        })
                        .collect();
                    let expected = match (copy, swap) {
                        (false, Some(swap)) => vec![horizontal_source ^ swap],
                        _ => vec![],
                    };
                    assert_eq!(axes, expected, "{at}: line {i}");
                }
                let measured: Vec<(&str, f64)> = after.constraints[if copy { before.constraints.len() } else { 0 }..]
                    .iter()
                    .filter_map(|c| match c.kind {
                        ConstraintKind::Length { value, .. } => Some(("length", value)),
                        ConstraintKind::DistanceX { value, .. } => Some(("x", value)),
                        ConstraintKind::DistanceY { value, .. } => Some(("y", value)),
                        _ => None,
                    })
                    .collect();
                let expected: Vec<(&str, f64)> = match (copy, dims, swap) {
                    (true, ..) | (_, "none", _) => vec![],
                    (_, "length", _) => vec![("length", 40.0), ("length", 10.0)],
                    (_, _, Some(true)) => vec![("y", 40.0), ("x", 10.0)],
                    (_, _, Some(false)) => vec![("x", 40.0), ("y", 10.0)],
                    (_, _, None) => vec![],
                };
                assert_eq!(measured, expected, "{at}");
                if copy {
                    assert_eq!(&after.points[..before.points.len()], before.points.as_slice(), "{at}");
                    assert_eq!(&after.constraints[..before.constraints.len()], before.constraints.as_slice(), "{at}");
                }
            }
        }
    }
}

/// #4645: a line's angle dimension turns with the line, and so does its parameter.
#[test]
fn move_rotation_turns_line_angle_dimension() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "connect": false}));
    let line = ids(&r["curves"]).remove(0);
    run(&mut s, "sketch.dimension", json!({"entities": [line], "type": "angle", "value": 30}));
    let length = {
        let sk = sketch(&s);
        let ends = sk.curves[sk.curve_index(&line).unwrap()].kind.point_ids();
        sk.point(ends[0]).unwrap().dist(sk.point(ends[1]).unwrap())
    };
    let out = run(&mut s, "sketch.move", json!({"entities": [line], "angle": 90, "center": [0, 0]}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    let sk = sketch(&s);
    let c = sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::LineAngle { .. })).unwrap();
    let value = if let ConstraintKind::LineAngle { value, .. } = c.kind { value } else { f64::NAN };
    assert!(close(value, 120f64.to_radians()), "{value}");
    assert_eq!(s.doc.param(c.param.as_deref().unwrap()).unwrap().expr, "120 deg");
    let ends = sk.curves[sk.curve_index(&line).unwrap()].kind.point_ids();
    let d = sk.point(ends[1]).unwrap() - sk.point(ends[0]).unwrap();
    assert!(close(d.len(), length) && close(d.angle(), 120f64.to_radians()), "{d:?}");
}

/// #5034: a circle drawn with its centre on the fixed origin is ordinary geometry: it keeps a
/// centre of its own, and `sketch.move` takes it to the place asked for.
#[test]
fn a_circle_drawn_at_the_origin_can_be_moved() {
    let mut s = new_sketch();
    let drawn = run(&mut s, "sketch.circle.center", json!({"center": "origin", "radius": 10}));
    let c = ids(&drawn["curves"])[0].clone();
    // The circle's centre is a point of the sketch, and the sketch can name it.
    assert!(sketch(&s).resolve_point(&format!("{c}.center")).is_some(), "the circle's centre is a point of the sketch");
    let moved = run(&mut s, "sketch.move", json!({"entities": [c], "translate": [10, 5]}));
    let sk = sketch(&s);
    let centre = sk.center(sk.curve_index(&c).unwrap()).unwrap();
    assert!(centre.dist(Vec2::new(10.0, 5.0)) < 1e-7, "the circle moved where it was asked to: {centre:?}");
    assert!(moved["sketch"]["solved"].as_bool().unwrap_or(false), "the sketch stayed solved: {moved}");
}

/// One Transform scales and turns about a centre and moves, in a single undo step, where Scale
/// and Move would be two.
#[test]
fn transform_scales_turns_and_moves_in_one_step() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0]], "ids": ["bar"]}))["curves"])[0].clone();
    let disc = ids(&run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 2}))["curves"])[0].clone();
    // Twice as big and a quarter turn about (10, 0), then 5 along x: the line (10..20, 0) runs
    // up to (10, 20) and over to (15, 20); the circle's centre goes from (10, 10) to (-10, 0) + (5, 0).
    run(&mut s, "sketch.transform", json!({"entities": [line, disc], "factor": 2, "angle": 90, "center": [10, 0], "translate": [5, 0]}));
    let sk = sketch(&s);
    let (a, b) = (sk.point(sk.resolve_point("bar.start").unwrap()).unwrap(), sk.point(sk.resolve_point("bar.end").unwrap()).unwrap());
    assert!(a.dist(Vec2::new(15.0, 0.0)) < 1e-7 && b.dist(Vec2::new(15.0, 20.0)) < 1e-7, "{a:?} {b:?}");
    let ci = sk.curve_index(&disc).unwrap();
    assert!(sk.center(ci).unwrap().dist(Vec2::new(-5.0, 0.0)) < 1e-7, "{:?}", sk.center(ci));
    assert!(close(sk.radius(ci).unwrap(), 4.0));
    run(&mut s, "edit.undo", json!({}));
    let sk = sketch(&s);
    assert!(sk.point(sk.resolve_point("bar.start").unwrap()).unwrap().dist(Vec2::new(10.0, 0.0)) < 1e-7, "one undo restores it");
    for bad in [json!({"factor": 0}), json!({"factor": -1}), json!({"angle": "x"})] {
        let mut p = json!({"entities": ["bar"]});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert!(s.execute("sketch.transform", &p).is_err(), "{bad}");
    }
}

/// Transform must leave a dimensioned rectangle where its preview put it, rather than letting
/// the old horizontal/vertical relations and size dimensions pull it back (#11617).
#[test]
fn transform_turns_and_scales_a_dimensioned_rectangle() {
    for angle in [30.0_f64, 90.0, 180.0] {
        let mut s = new_sketch();
        let drawn = run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [25, 12.5]}));
        let curves = ids(&drawn["curves"]);
        let width = run(&mut s, "sketch.dimension", json!({"entities": [curves[0]], "type": "length", "value": "50 mm"}));
        let height = run(&mut s, "sketch.dimension", json!({"entities": [curves[1]], "type": "length", "value": "25 mm"}));
        let before = sketch(&s);
        let result = run(&mut s, "sketch.transform", json!({"entities": curves, "factor": 2, "angle": angle, "center": [0, 0]}));
        assert_eq!(result["sketch"]["solved"], true);
        let after = sketch(&s);
        let (sin, cos) = angle.to_radians().det_sin_cos();
        for id in ["p1", "p2", "p3", "p4"] {
            let p = before.point(before.resolve_point(id).unwrap()).unwrap();
            let expected = Vec2::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos) * 2.0;
            let actual = after.point(after.resolve_point(id).unwrap()).unwrap();
            assert!(actual.dist(expected) < 1e-6, "{angle} degrees, {id}: {actual:?}, expected {expected:?}");
        }
        for (dimension, expected) in [(&width, 100.0), (&height, 50.0)] {
            let name = dimension["param"].as_str().unwrap();
            assert!(close(s.doc.eval(name, solidcraft_doc::expr::Kind::Length).unwrap(), expected));
        }
        assert!(close(profiles(&s)[0], 5000.0));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(sketch(&s).constraints, before.constraints);
        assert!(close(profiles(&s)[0], 1250.0));
        run(&mut s, "edit.redo", json!({}));
        assert!(close(profiles(&s)[0], 5000.0));
    }
}

/// Leaving the plane keeps exact line IDs, releases planar dimensions, and round-trips through undo and storage.
#[test]
fn spatial_move_copy_lifts_a_dimensioned_rectangle_and_undo_restores_its_constraints() {
    let mut s = new_sketch();
    let rectangle = run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]}));
    let curves = ids(&rectangle["curves"]);
    run(&mut s, "sketch.dimension", json!({"entities":[curves[0]],"type":"length","value":"20 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities":[curves[1]],"type":"length","value":"10 mm"}));
    let untouched = ids(&run(&mut s, "sketch.line", json!({"points":[[40,30],[50,30]]}))["curves"])[0].clone();
    let before = sketch(&s);
    let json_before = s.doc.to_json();
    let original: Vec<_> = curves.iter().map(|id| before.polyline(before.curve_index(id).unwrap())).collect();
    let result = run(
        &mut s,
        "sketch.move",
        json!({
            "entities":curves,"spatial":{"rotation":[90,0,0],"translate":[3,4,5],"center":[0,0,0]}
        }),
    );
    assert_eq!(result["promoted"], json!(curves));
    assert!(result["removed_constraints"].as_u64().unwrap() > 0);
    let after = sketch(&s);
    assert!(after.view.three_d);
    for (id, original) in curves.iter().zip(original) {
        assert!(after.curve_index(id).is_none());
        let wire = &after.wires[after.wire_index(id).unwrap()];
        assert_eq!(wire.space, solidcraft_sketch::WireSpace::Component);
        assert_eq!(wire.fit.len(), 2);
        assert!(wire.exact.is_empty(), "a straight wire is exact through its authored endpoints");
        assert_eq!(wire.pts, wire.fit);
        for (actual, p) in wire.fit.iter().zip(original) {
            assert!(actual.dist(Vec3::new(p.x + 3.0, 4.0, p.y + 5.0)) < 1e-7);
        }
    }
    assert_eq!(after.polyline(after.curve_index(&untouched).unwrap()), before.polyline(before.curve_index(&untouched).unwrap()));
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::format::read(&saved).unwrap();
    assert_eq!(reopened.sketch(s.active_sketch.unwrap()).unwrap().wires, after.wires);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), json_before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
}

/// A spatial command whose motion stays planar preserves the rectangle's dimensions and filled profile.
#[test]
fn spatial_move_copy_inside_the_plane_keeps_planar_dimensions_and_profiles() {
    let mut s = new_sketch();
    let rectangle = run(&mut s, "sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]}));
    let curves = ids(&rectangle["curves"]);
    let width = run(&mut s, "sketch.dimension", json!({"entities":[curves[0]],"type":"length","value":"20 mm"}));
    let result = run(
        &mut s,
        "sketch.move",
        json!({
            "entities":curves,"spatial":{"rotation":[0,0,90],"translate":[10,20,0],"center":[10,10,0]}
        }),
    );
    assert_eq!(result["promoted"], json!([]));
    assert_eq!(result["removed_constraints"], 0);
    assert!(sketch(&s).wires.is_empty());
    assert!(close(profiles(&s)[0], 200.0));
    assert!(close(s.doc.eval(width["param"].as_str().unwrap(), solidcraft_doc::expr::Kind::Length).unwrap(), 20.0));
    let first = sketch(&s).polyline(sketch(&s).curve_index(&curves[0]).unwrap());
    assert!(first[0].dist(Vec2::new(20.0, 30.0)) < 1e-7);
}

/// A second transform rotates an existing spatial curve about its chosen endpoint without creating a new ID.
#[test]
fn spatial_move_copy_reuses_promoted_curve_ids_and_turns_about_the_selected_pivot() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]]}))["curves"])[0].clone();
    run(&mut s, "sketch.move", json!({"entities":[line],"spatial":{"translate":[0,0,5]}}));
    let before = sketch(&s).wires[0].fit.clone();
    let result = run(&mut s, "sketch.move", json!({"entities":[line],"spatial":{"rotation":[0,90,0],"center":[10,0,5]}}));
    assert_eq!(result["promoted"], json!([]));
    let after = sketch(&s);
    assert_eq!(after.wires.len(), 1);
    assert_eq!(after.wires[0].id, line);
    assert!(after.wires[0].fit[0].dist(before[0]) < 1e-7);
    assert!(after.wires[0].fit[1].dist(Vec3::new(10.0, 0.0, -5.0)) < 1e-7);
}

#[test]
fn spatial_promotion_keeps_a_line_exact_when_either_move_form_edits_its_endpoint() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]]}))["curves"])[0].clone();
    run(&mut s, "sketch.move", json!({"entities":[line],"spatial":{"translate":[0,0,5]}}));
    // The existing Move path reads the same two authored endpoints as spatial Move.
    run(&mut s, "sketch.move", json!({"entities":[format!("{line}@1")],"translate":[3,0],"z":2}));
    let after_legacy = sketch(&s);
    let w = &after_legacy.wires[after_legacy.wire_index(&line).unwrap()];
    assert!(w.exact.is_empty());
    assert_eq!(w.pts, w.fit);
    assert!(w.fit[1].dist(Vec3::new(23.0, 0.0, 7.0)) < 1e-7);
    run(&mut s, "sketch.move", json!({"entities":[format!("{line}@1")],"spatial":{"translate":[0,2,1]}}));
    let after_spatial = sketch(&s);
    let w = &after_spatial.wires[after_spatial.wire_index(&line).unwrap()];
    assert!(w.exact.is_empty());
    assert_eq!(w.pts, w.fit);
    assert!(w.fit[0].dist(Vec3::new(10.0, 0.0, 5.0)) < 1e-7);
    assert!(w.fit[1].dist(Vec3::new(23.0, 2.0, 8.0)) < 1e-7);
}

/// Circle promotion retains its analytic record; unsupported geometry and malformed parameters change nothing.
#[test]
fn spatial_move_copy_keeps_exact_circles_and_rejects_unsupported_geometry_atomically() {
    let mut s = new_sketch();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center":[10,10],"radius":4}))["curves"])[0].clone();
    run(&mut s, "sketch.move", json!({"entities":[circle],"spatial":{"rotation":[90,0,0]}}));
    let wire = &sketch(&s).wires[0];
    assert!(wire.fit.is_empty());
    assert_eq!(wire.exact.len(), 1);
    for exact in &wire.exact {
        let ExactCurve::Circle { radius, frame } = &exact.curve else { panic!("an exact circle remains circular") };
        assert!(close(*radius, 4.0));
        assert!(Vec3::from(frame.origin).dist(Vec3::new(10.0, 0.0, 10.0)) < 1e-7);
    }
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[1,2],[3,4]]}))["curves"])[0].clone();
    run(&mut s, "sketch.construction", json!({"curves":[line]}));
    let before = s.doc.to_json();
    for params in [
        json!({"entities":[line],"spatial":{"translate":[0,0,1]}}),
        json!({"entities":[circle],"translate":[1,2],"spatial":{"translate":[0,0,1]}}),
        json!({"entities":[circle],"spatial":false}),
        json!({"entities":[circle],"spatial":{"rotation":[0,"bad",0]}}),
        json!({"entities":[circle],"spatial":{"translate":[0,0,1e100]}}),
    ] {
        assert!(s.execute("sketch.move", &params).is_err(), "{params}");
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn spatial_move_copy_keeps_original_dimensions_profiles_and_exact_geometry() {
    let mut s = new_sketch();
    let rectangle = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]}))["curves"]);
    run(&mut s, "sketch.dimension", json!({"entities":[rectangle[0]],"type":"length","value":"20 mm"}));
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center":[50,10],"radius":4}))["curves"])[0].clone();
    let mut selection = rectangle.clone();
    selection.push(circle.clone());
    selection.push(rectangle[0].clone());
    let before = sketch(&s);
    let areas = profiles(&s);
    let saved_before = s.doc.to_json();
    let copied = run(
        &mut s,
        "sketch.move",
        json!({
            "entities":selection,"copy":true,"spatial":{"rotation":[90,0,0],"translate":[3,4,5]}
        }),
    );
    let copies = ids(&copied["curves"]);
    assert_eq!(copies.len(), 5, "a repeated selection creates one copy");
    assert_eq!(copied["promoted"], json!(copies));
    assert_eq!(copied["removed_constraints"], 0);
    assert_eq!(copied["released"], json!([]));
    let after = sketch(&s);
    assert_eq!(after.curves, before.curves);
    assert_eq!(after.points, before.points);
    assert_eq!(after.constraints, before.constraints);
    assert_eq!(profiles(&s), areas, "the original filled profiles stay available");
    assert_eq!(after.wires.len(), copies.len());
    let unique: std::collections::BTreeSet<_> = copies.iter().collect();
    assert_eq!(unique.len(), copies.len());
    for id in &copies {
        assert!(before.curve_index(id).is_none() && before.wire_index(id).is_none());
    }
    let circular_copy =
        after.wires.iter().find(|wire| matches!(wire.exact.first().map(|piece| &piece.curve), Some(ExactCurve::Circle { .. }))).unwrap();
    let ExactCurve::Circle { frame, radius } = &circular_copy.exact[0].curve else { panic!("the exact copy remains a circle") };
    assert!(close(*radius, 4.0));
    assert!(Vec3::from(frame.origin).dist(Vec3::new(53.0, 4.0, 15.0)) < 1e-7);
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::format::read(&saved).unwrap();
    assert_eq!(reopened.sketch(s.active_sketch.unwrap()).unwrap().wires, after.wires);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), saved_before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
}

/// Copying an existing spatial curve keeps the source and its exact record, with distinct IDs.
#[test]
fn spatial_move_copy_duplicates_promoted_wires_and_fixed_planar_sources() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[10,0],[20,0]]}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entities":[format!("{line}.end")]}));
    let before = s.doc.to_json();
    assert!(s.execute("sketch.move", &json!({"entities":[line],"spatial":{"translate":[0,0,5]}})).is_err());
    assert_eq!(s.doc.to_json(), before, "a fixed source cannot be moved out of its plane");
    let first = ids(&run(&mut s, "sketch.move", json!({"entities":[line],"copy":true,"spatial":{"translate":[0,0,5]}}))["curves"])[0].clone();
    let source = sketch(&s).wires[0].clone();
    let copied = run(&mut s, "sketch.move", json!({"entities":[first,first],"copy":true,"spatial":{"rotation":[0,90,0],"center":[10,0,5]}}));
    let second = ids(&copied["curves"])[0].clone();
    assert_ne!(first, second);
    assert_eq!(copied["promoted"], json!([]));
    let after = sketch(&s);
    assert_eq!(after.wires.len(), 2);
    assert_eq!(after.wires[after.wire_index(&first).unwrap()], source);
    assert!(after.curve_index(&line).is_some(), "the fixed planar original is retained");
    let copy = &after.wires[after.wire_index(&second).unwrap()];
    assert!(copy.fit[0].dist(Vec3::new(10.0, 0.0, 5.0)) < 1e-7);
    assert!(copy.fit[1].dist(Vec3::new(10.0, 0.0, -5.0)) < 1e-7);
    assert_eq!(copy.exact.len(), source.exact.len());
}

#[test]
fn spatial_move_keeps_a_whole_arc_exact_without_changing_its_interval() {
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.three_point", json!({"start":[4,0],"through":[0,4],"end":[-4,0]}))["curves"])[0].clone();
    run(&mut s, "sketch.move", json!({"entities":[arc],"spatial":{"translate":[0,0,5]}}));
    let initial = sketch(&s).wires[0].exact[0].clone();
    let made = run(&mut s, "sketch.move", json!({"entities":[arc],"copy":true,"spatial":{"center":[0,0,5],"rotation":[90,0,0]}}));
    let copy = ids(&made["curves"])[0].clone();
    let sk = sketch(&s);
    let original = &sk.wires[sk.wire_index(&arc).unwrap()].exact[0];
    let exact = &sk.wires[sk.wire_index(&copy).unwrap()].exact[0];
    assert_eq!(*original, initial);
    assert_eq!(exact.interval, initial.interval);
    let ExactCurve::Circle { frame, radius } = &exact.curve else { panic!("a circular arc stays analytic") };
    assert!(close(*radius, 4.0));
    assert!(Vec3::from(frame.origin).dist(Vec3::new(0.0, 0.0, 5.0)) < 1e-7);
    assert!(Vec3::from(frame.y_axis).z.abs() > 0.9999999);
}

#[test]
fn in_plane_spatial_move_keeps_planar_geometry_planar_with_an_exact_wire_selected() {
    let mut s = new_sketch();
    let planar = ids(&run(&mut s, "sketch.line", json!({"points":[[10,10],[20,10]]}))["curves"])[0].clone();
    let spatial = ids(&run(&mut s, "sketch.circle.center", json!({"center":[40,10],"radius":5}))["curves"])[0].clone();
    run(&mut s, "sketch.move", json!({"entities":[spatial],"spatial":{"translate":[0,0,5]}}));
    let before = s.doc.to_json();
    let reply = run(&mut s, "sketch.move", json!({"entities":[planar,spatial],"spatial":{"translate":[5,0,0]}}));
    assert_eq!(reply["promoted"], json!([]));
    assert_eq!(reply["curves"], json!([planar, spatial]));
    let sk = sketch(&s);
    let points = sk.polyline(sk.curve_index(&planar).unwrap());
    assert!(points[0].dist(Vec2::new(15.0, 10.0)) < 1e-7);
    let ExactCurve::Circle { frame, .. } = &sk.wires[sk.wire_index(&spatial).unwrap()].exact[0].curve else {
        panic!("the moved wire is still a circle");
    };
    let expected = Vec3::new(45.0, 10.0, 5.0);
    assert!(Vec3::from(frame.origin).dist(expected) < 1e-7);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// In-plane spatial copies retain the established planar Move/Copy path, not spatial wires.
#[test]
fn spatial_move_copy_inside_the_plane_keeps_copies_planar() {
    let mut s = new_sketch();
    let rectangle = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]}))["curves"]);
    let before = sketch(&s);
    let moved =
        run(&mut s, "sketch.move", json!({"entities":rectangle,"copy":true,"spatial":{"rotation":[0,0,90],"translate":[50,0,0],"center":[10,10,0]}}));
    assert_eq!(moved["promoted"], json!([]));
    assert_eq!(moved["removed_constraints"], 0);
    let after = sketch(&s);
    assert!(after.wires.is_empty());
    assert_eq!(after.curves.len(), before.curves.len() * 2);
    for curve in &before.curves {
        assert_eq!(after.curves[after.curve_index(&curve.id).unwrap()], *curve);
    }
    assert!(profiles(&s).iter().all(|area| close(*area, 200.0)));
    let copies = ids(&moved["curves"]);
    assert_eq!(copies.len(), 4);
    let first = after.polyline(after.curve_index(&copies[0]).unwrap());
    assert!(first[0].dist(Vec2::new(60.0, 10.0)) < 1e-7);
}

#[test]
fn transform_scales_dimension_formulas_once_and_keeps_unselected_dimensions() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "50 mm"}));
    let rectangle = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [60, 35]}));
    let curves = ids(&rectangle["curves"]);
    let width = run(&mut s, "sketch.dimension", json!({"entities": [curves[0]], "type": "length", "value": "=width"}));
    let width_param = width["param"].as_str().unwrap();
    let height = run(&mut s, "sketch.dimension", json!({"entities": [curves[1]], "type": "length", "value": format!("{width_param} / 2")}));
    run(&mut s, "sketch.dimension", json!({"entities": [curves[2]], "type": "length", "driven": true}));
    let circle = run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 5}));
    let radius = run(&mut s, "sketch.dimension", json!({"entities": [circle["curves"][0]], "type": "radius", "value": "5 mm"}));
    let outside = s.doc.param(radius["param"].as_str().unwrap()).unwrap().clone();
    run(&mut s, "sketch.transform", json!({"entities": curves, "factor": 2, "angle": 90, "center": [35, 22.5]}));
    let length = solidcraft_doc::expr::Kind::Length;
    assert!(close(s.doc.eval("width", length).unwrap(), 50.0), "the user parameter stays unchanged");
    assert!(close(s.doc.eval(width_param, length).unwrap(), 100.0));
    assert!(close(s.doc.eval(height["param"].as_str().unwrap(), length).unwrap(), 50.0));
    assert_eq!(s.doc.param(&outside.name).unwrap(), &outside);
    assert!(close(sketch(&s).radius(sketch(&s).curve_index(circle["curves"][0].as_str().unwrap()).unwrap()).unwrap(), 5.0));
    run(&mut s, "parameters.change", json!({"name": "width", "expression": "60 mm"}));
    assert!(close(s.doc.eval(width_param, length).unwrap(), 120.0), "the formula still follows its user parameter");
    assert!(close(s.doc.eval(height["param"].as_str().unwrap(), length).unwrap(), 60.0), "dependent dimensions scale only once");
}

/// #17315: Transform turns, scales and moves a text as a unit, the way Move turns it, instead of
/// refusing its outline points as projected. The text stays one editable text.
#[test]
fn transform_turns_scales_and_moves_a_text_as_a_unit() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.text", json!({"text": "I", "at": [10, 0], "height": 10}));
    let link = r["link"].as_str().unwrap().to_string();
    let curves = ids(&r["curves"]);
    let before = s.doc.to_json();
    // Twice as big and a quarter turn about the origin, then 5 along x: (10, 0) goes to (5, 20).
    let out = run(&mut s, "sketch.transform", json!({"entities": curves, "factor": 2, "angle": 90, "center": [0, 0], "translate": [5, 0]}));
    assert!(!ids(&out["curves"]).is_empty(), "{out}");
    let sk = sketch(&s);
    let Some(LinkSource::Text { at, height, angle, .. }) = sk.link(&link).map(|l| l.source.clone()) else {
        panic!("the text keeps its link: {:?}", sk.links);
    };
    assert!(at.dist(Vec2::new(5.0, 20.0)) < 1e-9, "{at:?}");
    assert!(close(height, 20.0), "{height}");
    assert!(close(angle, std::f64::consts::FRAC_PI_2), "{angle}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before, "one undo restores the text");
}

/// Transform's `factor` scales a text's letter spacing with its height, so the scaled text is the
/// original drawn larger, not one with the old gaps between bigger letters.
#[test]
fn transform_scales_a_texts_letter_spacing_with_its_letters() {
    for spacing in [json!(3), json!("gap")] {
        let mut s = new_sketch();
        run(&mut s, "parameters.add", json!({"name": "gap", "expression": "3 mm"}));
        let r = run(&mut s, "sketch.text", json!({"text": "II", "at": [10, 4], "height": 10, "letter_spacing": spacing}));
        let link = r["link"].as_str().unwrap().to_string();
        let curves = ids(&r["curves"]);
        let (lo, hi) = bounds(&sketch(&s), &curves);
        // A move that does not scale leaves the spacing, and an expression behind it, alone.
        run(&mut s, "sketch.transform", json!({"entities": curves, "translate": [1, 0]}));
        let Some(LinkSource::Text { exprs, .. }) = sketch(&s).link(&link).map(|l| l.source.clone()) else { panic!("the text keeps its link") };
        assert_eq!(exprs.letter_spacing.as_deref(), spacing.as_str());
        run(&mut s, "sketch.transform", json!({"entities": curves, "translate": [-1, 0]}));
        let out = run(&mut s, "sketch.transform", json!({"entities": curves, "factor": 2, "center": [0, 0]}));
        let scaled = ids(&out["curves"]);
        assert!(box_is(&sketch(&s), &scaled, [2.0 * lo.x, 2.0 * lo.y], [2.0 * hi.x, 2.0 * hi.y]), "{spacing}: {:?}", bounds(&sketch(&s), &scaled));
        let Some(LinkSource::Text { height, style, exprs, .. }) = sketch(&s).link(&link).map(|l| l.source.clone()) else {
            panic!("the text keeps its link");
        };
        assert!(close(height, 20.0) && close(style.letter_spacing, 6.0), "{spacing}: {height} {}", style.letter_spacing);
        assert_eq!(exprs.letter_spacing, None, "a scaled spacing is a number, as the height is");
    }
}

/// `scale_x` and `scale_y` stretch width and height apart, along the sketch's axes: a rectangle
/// keeps its right angles, a circle becomes an ellipse, an arc the exact rational spline on the
/// stretched circle, and an ellipse turns its major axis when the stretch makes it taller.
#[test]
fn transform_stretches_width_and_height_apart() {
    let mut s = new_sketch();
    let rect = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}))["curves"]);
    let out = run(&mut s, "sketch.transform", json!({"entities": rect, "scale_x": 3, "scale_y": 0.5}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    assert!(close(profiles(&s)[0], 150.0), "{:?}", profiles(&s));

    let mut s = new_sketch();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    let arc = ids(&run(&mut s, "sketch.arc.three_point", json!({"start": [50, 0], "end": [30, 0], "through": [40, 10]}))["curves"])[0].clone();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [format!("{arc}.end"), format!("{arc}.start")]}))["curves"])[0].clone();
    run(&mut s, "sketch.transform", json!({"entities": [circle.clone(), arc.clone(), line], "scale_x": 2, "center": [0, 0]}));
    let sk = sketch(&s);
    let Some(CurveKind::Ellipse { c, m, r }) = sk.curve_index(&circle).map(|i| sk.curves[i].kind.clone()) else { panic!("{:?}", sk.curves) };
    let (c, m) = (sk.point(c).unwrap(), sk.point(m).unwrap());
    assert!(c.len() < 1e-9 && close(r, 10.0) && m.dist(Vec2::new(20.0, 0.0)) < 1e-9, "{c:?} {m:?} {r}");
    let i = sk.curve_index(&arc).unwrap();
    assert!(matches!(&sk.curves[i].kind, CurveKind::Spline { degree: 2, nurbs: Some(_), .. }), "{:?}", sk.curves[i].kind);
    for q in sk.polyline(i) {
        assert!(close(Vec2::new(q.x / 2.0, q.y).dist(Vec2::new(40.0, 0.0)), 10.0), "{q:?} is off the stretched arc");
    }
    assert!(sk.points.iter().all(|q| q.pos.dist(Vec2::new(80.0, 0.0)) > 1e-6), "the arc's centre is not left behind");
    let half_disc = std::f64::consts::PI * 50.0;
    let areas = profiles(&s);
    assert!(areas.len() == 2 && (areas[0] - 2.0 * half_disc).abs() < 1e-3 && (areas[1] - 200.0 * std::f64::consts::PI).abs() < 1e-3, "{areas:?}");

    let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [100, 0], "major": [120, 0], "minor_radius": 8}))["curves"])[0].clone();
    run(&mut s, "sketch.transform", json!({"entities": [e.clone()], "scale_x": 1, "scale_y": 3, "center": [100, 0]}));
    let sk = sketch(&s);
    let i = sk.curve_index(&e).unwrap();
    let Some(CurveKind::Ellipse { c, m, r }) = sk.curves.get(i).map(|x| x.kind.clone()) else { panic!() };
    let (c, m) = (sk.point(c).unwrap(), sk.point(m).unwrap());
    assert!(c.dist(Vec2::new(100.0, 0.0)) < 1e-9 && close(r, 20.0) && close((m - c).x, 0.0) && close((m - c).len(), 24.0), "{c:?} {m:?} {r}");
    let (major, minor) = sk.ellipse_axis_lines(i).unwrap();
    assert!(sk.point(major.unwrap().1).unwrap().dist(c - (m - c)) < 1e-9, "the major axis line follows");
    let (_, a, b) = minor.unwrap();
    assert!(close(sk.point(a).unwrap().dist(c), 20.0) && close(sk.point(b).unwrap().dist(c), 20.0), "the minor axis line follows");
    run(&mut s, "edit.undo", json!({}));
    assert!(matches!(sketch(&s).curves[i].kind, CurveKind::Ellipse { r, .. } if close(r, 8.0)), "one undo restores it");
}

/// A stretch lets go of the relations it breaks, refuses what it cannot keep (a driving
/// dimension, a text, a group) with nothing changed, and equal factors are an ordinary scale.
#[test]
fn transform_stretch_releases_or_refuses_what_it_cannot_keep() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["h"]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [20, 10]], "ids": ["v"]}));
    run(&mut s, "sketch.constraint.equal", json!({"a": "h", "b": "v"}));
    let out = run(&mut s, "sketch.transform", json!({"entities": ["h", "v"], "scale_x": 2}));
    assert!(out["released"].as_array().unwrap().iter().any(|c| c["kind"] == "Equal"), "{out}");
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    let sk = sketch(&s);
    assert!(close(sk.point(sk.resolve_point("h.end").unwrap()).unwrap().x, 20.0), "the stretch is not pulled back");

    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["d"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["d"], "type": "length", "value": "10 mm"}));
    let disc = ids(&run(&mut s, "sketch.circle.center", json!({"center": [50, 0], "radius": 5}))["curves"])[0].clone();
    let text = ids(&run(&mut s, "sketch.text", json!({"text": "I", "at": [100, 0], "height": 10}))["curves"]);
    let before = s.doc.to_json();
    for (entities, why) in [(json!(["d"]), "dimension"), (json!(text), "text")] {
        let err = s.execute("sketch.transform", &json!({"entities": entities, "scale_x": 2, "scale_y": 1})).unwrap_err().to_string();
        assert!(err.contains(why) && err.contains("factor"), "{err}");
        assert_eq!(s.doc.to_json(), before, "a refused stretch changes nothing");
    }
    for bad in [json!({"scale_x": 0}), json!({"scale_y": -1}), json!({"scale_x": "x"}), json!({"scale_y": 1e7})] {
        let mut p = json!({"entities": [disc.clone()]});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert!(s.execute("sketch.transform", &p).is_err(), "{bad}");
    }
    run(&mut s, "sketch.transform", json!({"entities": [disc.clone()], "scale_x": 2, "scale_y": 2, "center": [50, 0]}));
    let sk = sketch(&s);
    let i = sk.curve_index(&disc).unwrap();
    assert!(matches!(sk.curves[i].kind, CurveKind::Circle { r, .. } if close(r, 10.0)), "{:?}", sk.curves[i].kind);

    let mut s = new_sketch();
    let rect = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}))["curves"]);
    run(&mut s, "sketch.group.make", json!({"curves": rect.clone()}));
    let before = s.doc.to_json();
    let err = s.execute("sketch.transform", &json!({"entities": [rect[0].clone()], "scale_x": 2})).unwrap_err().to_string();
    assert!(err.contains("group"), "{err}");
    assert_eq!(s.doc.to_json(), before);
}

/// A stretch that turns an ellipse taller swaps its axes, which would take its major end to the
/// top: with that end held fixed (typed as a parameter) the stretch is refused, nothing changed.
#[test]
fn transform_stretch_refuses_to_move_an_ellipse_s_fixed_major_end() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "reach", "expression": "20 mm"}));
    let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": ["reach", "0"], "minor_radius": 8}))["curves"])[0].clone();
    let sk = sketch(&s);
    let Some(CurveKind::Ellipse { m, .. }) = sk.curve_index(&e).map(|i| sk.curves[i].kind.clone()) else { panic!("{:?}", sk.curves) };
    assert!(sk.points[m].fixed, "the typed major end is held fixed");
    let before = s.doc.to_json();
    let err = s.execute("sketch.transform", &json!({"entities": [e], "scale_x": 1, "scale_y": 3})).unwrap_err().to_string();
    assert!(err.contains(&format!("point `{}` is fixed and cannot move", sk.points[m].id)), "{err}");
    assert_eq!(s.doc.to_json(), before, "a refused stretch changes nothing");
}

/// A fit spline is stretched as the exact control spline it is, so the curve is the stretched
/// image of the old one, not a new fit through stretched points; an even scale keeps fit points,
/// and a spline with tangent handles or a closed one stretches its fit points.
#[test]
fn transform_stretches_a_fit_spline_into_its_exact_image() {
    let mut s = new_sketch();
    let given = [[0.0, 0.0], [10.0, 10.0], [30.0, 0.0], [40.0, 20.0]];
    let sp = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": given, "connect": false}))["curves"])[0].clone();
    let fit: Vec<Vec2> = given.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let old = solidcraft_sketch::fit_beziers_mode(&fit, false).unwrap();
    let out = run(&mut s, "sketch.transform", json!({"entities": [sp.clone()], "scale_x": 2, "scale_y": 1}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    let sk = sketch(&s);
    let i = sk.curve_index(&sp).unwrap();
    let CurveKind::Spline { pts, control: true, degree, nurbs: Some(nurbs), .. } = &sk.curves[i].kind else { panic!("{:?}", sk.curves[i].kind) };
    let at: Vec<Vec2> = pts.iter().map(|q| sk.point(*q).unwrap()).collect();
    let new = nurbs.segs(&at, *degree).unwrap();
    assert_eq!(new.len(), old.len());
    let bezier = |[p0, p1, p2, p3]: [Vec2; 4], t: f64| {
        let u = 1.0 - t;
        p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t)
    };
    for (piece, before) in new.iter().zip(old) {
        for n in 0..=8 {
            let t = f64::from(n) / 8.0;
            let q = bezier(before, t);
            assert!(piece.point_at(t).dist(Vec2::new(2.0 * q.x, q.y)) < 1e-9, "t={t}: {:?} is off the stretched curve", piece.point_at(t));
        }
    }
    assert_eq!(sk.points.len(), 1 + at.len(), "the inner fit points nothing uses are gone");

    let mut s = new_sketch();
    let sp = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": given, "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.transform", json!({"entities": [sp.clone()], "factor": 2}));
    let sk = sketch(&s);
    assert!(matches!(sk.curves[sk.curve_index(&sp).unwrap()].kind, CurveKind::Spline { control: false, .. }), "an even scale keeps fit points");

    // A spline with tangent handles and a closed one stretch their fit points and solve, as they
    // did before (the reviewer's two cases).
    let mut s = new_sketch();
    let sp = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": given, "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.spline.handles", json!({"curve": sp.clone()}));
    let out = run(&mut s, "sketch.transform", json!({"entities": [sp.clone()], "scale_x": 2}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    let sk = sketch(&s);
    assert!(
        matches!(sk.curves[sk.curve_index(&sp).unwrap()].kind, CurveKind::Spline { control: false, .. }),
        "a spline with handles keeps fit points"
    );
    assert!(close(sk.point(sk.resolve_point(&format!("{sp}.end")).unwrap()).unwrap().x, 80.0), "its fit points are stretched");

    let loop_points = [[0.0, 0.0], [20.0, -5.0], [30.0, 10.0], [10.0, 20.0]];
    let mut s = new_sketch();
    let sp = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": loop_points, "connect": true}))["curves"])[0].clone();
    let out = run(&mut s, "sketch.transform", json!({"entities": [sp], "scale_x": 2, "scale_y": 1}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");

    let mut s = new_sketch();
    let sp = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": loop_points, "periodic": true}))["curves"])[0].clone();
    let out = run(&mut s, "sketch.transform", json!({"entities": [sp.clone()], "scale_x": 2, "scale_y": 1}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    let sk = sketch(&s);
    let CurveKind::Spline { pts, control: false, periodic: true, .. } = &sk.curves[sk.curve_index(&sp).unwrap()].kind else {
        panic!("{:?}", sk.curves)
    };
    let xs: Vec<f64> = pts.iter().map(|q| sk.point(*q).unwrap().x).collect();
    assert!(xs.iter().zip([0.0, 40.0, 60.0, 20.0]).all(|(x, want)| close(*x, want)), "the closed spline's fit points are stretched: {xs:?}");
}

/// A circle left out of a stretch keeps its radius, so its radius dimension does not refuse the
/// stretch of a line through its centre; a picked circle's still does.
#[test]
fn transform_stretch_refuses_only_the_dimensions_it_changes() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[50, 0], [60, 0]], "connect": false}))["curves"])[0].clone();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": format!("{line}.start"), "radius": 5}))["curves"])[0].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [circle.clone()], "type": "radius", "value": "5 mm"}));
    let sk = sketch(&s);
    let Some(CurveKind::Circle { c, .. }) = sk.curve_index(&circle).map(|i| sk.curves[i].kind.clone()) else { panic!() };
    assert_eq!(Some(c), sk.resolve_point(&format!("{line}.start")), "the circle is centred on the line's start");
    let out = run(&mut s, "sketch.transform", json!({"entities": [line.clone()], "scale_x": 2, "center": [50, 0]}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    let sk = sketch(&s);
    assert!(close(sk.point(sk.resolve_point(&format!("{line}.end")).unwrap()).unwrap().x, 70.0), "the line is stretched");
    assert!(matches!(sk.curves[sk.curve_index(&circle).unwrap()].kind, CurveKind::Circle { r, .. } if close(r, 5.0)));
    let err = s.execute("sketch.transform", &json!({"entities": [circle], "scale_x": 2, "center": [50, 0]})).unwrap_err().to_string();
    assert!(err.contains("dimension") && err.contains("factor"), "{err}");
}

/// The Sketch Scale command scales a text as a unit, as Transform and Move take it, instead of
/// refusing its outline points as projected. The text stays one editable text.
#[test]
fn scale_scales_a_text_as_a_unit() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.text", json!({"text": "I", "at": [10, 0], "height": 10}));
    let link = r["link"].as_str().unwrap().to_string();
    let curves = ids(&r["curves"]);
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 30], [10, 30]]}))["curves"])[0].clone();
    let before = s.doc.to_json();
    // Three times as big about (10, -10): the baseline start (10, 0) goes to (10, 20).
    let mut picked = curves.clone();
    picked.push(line.clone());
    let out = run(&mut s, "sketch.scale", json!({"entities": picked, "factor": 3, "base": [10, -10]}));
    assert_eq!(ids(&out["curves"]).len(), picked.len(), "{out}");
    let sk = sketch(&s);
    let Some(LinkSource::Text { at, height, angle, .. }) = sk.link(&link).map(|l| l.source.clone()) else {
        panic!("the text keeps its link: {:?}", sk.links);
    };
    assert!(at.dist(Vec2::new(10.0, 20.0)) < 1e-9, "{at:?}");
    assert!(close(height, 30.0) && close(angle, 0.0), "{height} {angle}");
    let end = sk.point(sk.resolve_point(&format!("{line}.end")).unwrap()).unwrap();
    assert!(end.dist(Vec2::new(10.0, 110.0)) < 1e-9, "the line scales with the text: {end:?}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before, "one undo restores the text");
}

/// A picked text's points move with it, so a driving dimension from one of them to other picked
/// geometry scales as any dimension inside the selection does, and one to geometry that stays is
/// let go. Left as it was, the solve pulled the picked geometry back.
#[test]
fn a_dimension_on_a_scaled_texts_point_scales_or_is_let_go() {
    for (cmd, base) in [("sketch.scale", "base"), ("sketch.transform", "center")] {
        let mut s = new_sketch();
        let r = run(&mut s, "sketch.text", json!({"text": "I", "at": [10, 0], "height": 10}));
        let link = r["link"].as_str().unwrap().to_string();
        let (t, at) = sketch(&s).points.iter().find(|q| q.link.as_deref() == Some(link.as_str())).map(|q| (q.id.clone(), q.pos)).unwrap();
        run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 10]], "ids": ["picked"]}));
        run(&mut s, "sketch.line", json!({"points": [[60, 0], [60, 10]], "ids": ["left"]}));
        run(&mut s, "sketch.dimension", json!({"entities": [t.clone(), "picked.start"], "type": "horizontal"}));
        run(&mut s, "sketch.dimension", json!({"entities": [t.clone(), "left.start"], "type": "horizontal"}));
        assert_eq!(sketch(&s).constraints.len(), 2, "{cmd}");
        let mut picked = ids(&r["curves"]);
        picked.push("picked".into());
        let mut p = json!({"entities": picked, "factor": 3});
        p.as_object_mut().unwrap().insert(base.into(), json!([0, 0]));
        let out = run(&mut s, cmd, p);
        assert_eq!(out["sketch"]["solved"], true, "{cmd}: {out}");
        let sk = sketch(&s);
        let start = sk.point(sk.resolve_point("picked.start").unwrap()).unwrap();
        assert!(start.dist(Vec2::new(120.0, 0.0)) < 1e-6, "{cmd}: {start:?}");
        let values: Vec<f64> = sk.constraints.iter().filter_map(|c| c.kind.value()).collect();
        assert!(values.len() == 1 && close(values[0].abs(), 3.0 * (40.0 - at.x).abs()), "{cmd}: {values:?}");
    }
}

/// #14411: Scale takes the driving dimensions of what it scales with it, as Transform does: a
/// 40 × 20 rectangle filleted r5, scaled 2× about the origin, is 80 × 40 with r10 corners, not a
/// skewed shape the solver bent to keep the old radius.
#[test]
fn scale_scales_the_dimensions_it_takes_with_it() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 20], [0, 20]], "closed": true}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.end", "l2.end", "l3.end", "l4.end"], "radius": 5}));
    let curves = ["l1", "l2", "l3", "l4", "a1", "a2", "a3", "a4"];
    let radius = sketch(&s).constraints.iter().find_map(|c| c.param.clone()).unwrap();
    let out = run(&mut s, "sketch.scale", json!({"entities": curves, "base": [0, 0], "factor": 2}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    assert!(close(s.doc.eval(&radius, solidcraft_doc::expr::Kind::Length).unwrap(), 10.0), "{:?}", s.doc.param(&radius));
    let sk = sketch(&s);
    for (id, a, b) in [("l1", [10.0, 0.0], [70.0, 0.0]), ("l2", [80.0, 10.0], [80.0, 30.0])] {
        let (p, q) = (
            sk.point(sk.resolve_point(&format!("{id}.start")).unwrap()).unwrap(),
            sk.point(sk.resolve_point(&format!("{id}.end")).unwrap()).unwrap(),
        );
        assert!(p.dist(Vec2::new(a[0], a[1])) < 1e-6 && q.dist(Vec2::new(b[0], b[1])) < 1e-6, "{id}: {p:?} {q:?}");
    }
    let area = 80.0 * 40.0 - (4.0 - std::f64::consts::PI) * 100.0;
    assert!((profiles(&s)[0] - area).abs() < 1e-6, "{:?}", profiles(&s));
    run(&mut s, "edit.undo", json!({}));
    assert!(close(s.doc.eval(&radius, solidcraft_doc::expr::Kind::Length).unwrap(), 5.0), "one undo restores the radius");
}

/// #16611: a filleted rectangle scaled about a base point other than the origin keeps its
/// shape: the fillet's virtual corner left on the curves' extensions at the sketch origin is
/// let go when the scale moves away from it, instead of the solver bending the profile back.
#[test]
fn scale_about_another_base_point_keeps_the_profile() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 20], [0, 20]], "closed": true}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.end", "l2.end", "l3.end", "l4.end"], "radius": 5}));
    let curves = ["l1", "l2", "l3", "l4", "a1", "a2", "a3", "a4"];
    let out = run(&mut s, "sketch.scale", json!({"entities": curves, "base": [20, 10], "factor": 2}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    let sk = sketch(&s);
    let ids: Vec<String> = curves.iter().map(|c| c.to_string()).collect();
    assert!(box_is(&sk, &ids, [-20.0, -10.0], [60.0, 30.0]), "{:?}", bounds(&sk, &ids));
    let (p, q) = (sk.point(sk.resolve_point("l1.start").unwrap()).unwrap(), sk.point(sk.resolve_point("l1.end").unwrap()).unwrap());
    assert!((p.x + 10.0).abs() < 1e-6 && (p.y + 10.0).abs() < 1e-6 && (q.x - 50.0).abs() < 1e-6 && (q.y + 10.0).abs() < 1e-6, "l1: {p:?} {q:?}");
    // 80 × 40 − (4 − π) × 10² = 3114.159265358979, the issue's expected volume at height 1.
    let area = 3114.159265358979;
    assert!((profiles(&s)[0] - area).abs() < 1e-6, "{:?}", profiles(&s));
}

/// A 40 × 30 rectangle from (10, 10), a Center Rectangle with `centred`, with its width and height
/// dimensioned, then its first `corners` corners cut by `cut` (a Fillet or an Equal Distance
/// Chamfer) of 5 mm: the outline's curves, the two dimensions' parameters and the cut's reply.
/// With `patterned` it is the original of a pattern, made before the cut.
fn cut_rectangle(s: &mut Session, centred: bool, cut: &str, corners: usize, patterned: bool) -> (Vec<String>, [String; 2], Value) {
    let (command, given) = if centred {
        ("sketch.rectangle.center", json!({"center": [30, 25], "corner": [50, 40]}))
    } else {
        ("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 40]}))
    };
    let mut curves = ids(&run(s, command, given)["curves"]);
    let params = [(0, 40), (1, 30)].map(|(side, value)| {
        let made = run(s, "sketch.dimension", json!({"entities": [curves[side]], "value": value}));
        made["param"].as_str().unwrap().to_string()
    });
    if patterned {
        run(s, "sketch.pattern.rectangular", json!({"entities": curves, "count": 2, "spacing": "200 mm", "dir": [1, 0]}));
    }
    if corners == 0 {
        return (curves, params, Value::Null);
    }
    let points: Vec<String> = curves.iter().take(corners).map(|c| format!("{c}.end")).collect();
    let size = if cut == "sketch.fillet" { "radius" } else { "distance" };
    let made = run(s, cut, json!({"points": points, size: 5}));
    curves.extend(ids(&made["curves"]));
    (curves, params, made)
}

/// The value of the dimension with the parameter `param`, when the sketch still has it.
fn dimension_value(sk: &solidcraft_sketch::Sketch, param: &str) -> Option<f64> {
    sk.constraints.iter().find(|c| c.param.as_deref() == Some(param)).and_then(|c| c.kind.value())
}

/// #46567: a rectangle's width and height are measured to its sharp corners, which rounding or
/// cutting the corners leaves on no curve, or only on a Center Rectangle's diagonals. However many
/// are cut, they go with the outline when it is scaled, moved or turned: the dimensions read the
/// new size and still drive it.
#[test]
fn a_rectangle_with_cut_corners_keeps_its_width_and_height() {
    for (centred, cut) in [false, true].into_iter().flat_map(|c| [(c, "sketch.fillet"), (c, "sketch.chamfer.equal_distance")]) {
        for corners in 0..=4 {
            for (command, how, factor, lo, hi) in [
                ("sketch.scale", json!({"base": [0, 0], "factor": 2}), 2.0, [20.0, 20.0], [100.0, 80.0]),
                ("sketch.move", json!({"translate": [30, 5]}), 1.0, [40.0, 15.0], [80.0, 45.0]),
                ("sketch.move", json!({"angle": 90, "center": [0, 0]}), 1.0, [-40.0, 10.0], [-10.0, 50.0]),
                ("sketch.transform", json!({"angle": 90, "factor": 2, "center": [0, 0]}), 2.0, [-80.0, 20.0], [-20.0, 100.0]),
            ] {
                let at = format!("centred {centred}, {cut} on {corners}, {command} {how}");
                let mut s = new_sketch();
                let (curves, params, _) = cut_rectangle(&mut s, centred, cut, corners, false);
                let mut given = how.clone();
                given["entities"] = json!(curves);
                let out = run(&mut s, command, given);
                // Free to move across the plane, and nothing else, as before.
                assert_eq!(out["sketch"], json!({"solved": true, "dof": 2}), "{at}: {out}");
                let sk = sketch(&s);
                assert!(box_is(&sk, &curves, lo, hi), "{at}: {:?}", bounds(&sk, &curves));
                for (param, size) in params.iter().zip([40.0, 30.0]) {
                    let value = dimension_value(&sk, param);
                    assert!(value.is_some_and(|v| close(v, size * factor)), "{at}: {param} reads {value:?}");
                }
                run(&mut s, "parameters.change", json!({"name": params[0], "expression": "100"}));
                let (lo, hi) = bounds(&sketch(&s), &curves);
                assert!(((hi.x - lo.x).max(hi.y - lo.y) - 100.0).abs() < 1e-5, "{at}: the width still drives it: {lo:?} {hi:?}");
            }
        }
    }
}

/// #46567: a sharp corner also dimensioned to something that is not picked goes with its sides,
/// as it does when it is not rounded. What it was dimensioned to stays: a line, the origin and a
/// fixed point. A free point that is only dimensioned to the corner keeps its distance in a Move,
/// and stays in a Scale.
#[test]
fn a_cut_corner_dimensioned_to_something_outside_goes_with_its_sides() {
    for (command, how, factor, lo, hi, free) in [
        ("sketch.move", json!({"translate": [30, 5]}), 1.0, [40.0, 15.0], [80.0, 45.0], [90.0, 30.0]),
        ("sketch.scale", json!({"base": [0, 0], "factor": 2}), 2.0, [20.0, 20.0], [100.0, 80.0], [60.0, 25.0]),
    ] {
        let mut s = new_sketch();
        let (curves, params, made) = cut_rectangle(&mut s, false, "sketch.fillet", 4, false);
        let corners = ids(&made["virtual_corners"]);
        run(&mut s, "sketch.line", json!({"points": [[80, 0], [80, 30]], "ids": ["other"], "connect": false}));
        run(&mut s, "sketch.point", json!({"point": [20, 70], "id": "pin"}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "pin"}));
        run(&mut s, "sketch.point", json!({"point": [60, 25], "id": "free"}));
        for (from, to, kind) in [
            ("origin", &corners[0], "horizontal"),
            ("other.start", &corners[0], "vertical"),
            ("pin", &corners[1], "vertical"),
            ("free", &corners[0], "horizontal"),
            ("free", &corners[0], "vertical"),
        ] {
            run(&mut s, "sketch.dimension", json!({"entities": [from, to], "type": kind}));
        }
        let mut given = how.clone();
        given["entities"] = json!(curves);
        let out = run(&mut s, command, given);
        assert_eq!(out["sketch"]["solved"], true, "{command}: {out}");
        let sk = sketch(&s);
        assert!(box_is(&sk, &curves, lo, hi), "{command}: {:?}", bounds(&sk, &curves));
        for (param, size) in params.iter().zip([40.0, 30.0]) {
            let value = dimension_value(&sk, param);
            assert!(value.is_some_and(|v| close(v, size * factor)), "{command}: {param} reads {value:?}");
        }
        for (id, [x, y]) in [("other.start", [80.0, 0.0]), ("other.end", [80.0, 30.0]), ("pin", [20.0, 70.0]), ("free", free)] {
            let at = sk.point(sk.resolve_point(id).unwrap()).unwrap();
            assert!(at.dist(Vec2::new(x, y)) < 1e-6, "{command}: {id} at {at:?}");
        }
    }
}

/// #46567: a cut corner that is the sketch origin, which a scale or a turn about it leaves where it
/// is, and the corners of a square with equal sides, which still end the construction lines that
/// keep them equal: the dimensions measured to them go with the outline too.
#[test]
fn cut_corners_on_the_origin_or_on_construction_lines_keep_their_dimensions() {
    let outline = json!({"points": ["origin", [40, 0], [40, 30], [0, 30]], "closed": true});
    let square = json!({"p0": [10, 10], "p1": [40, 40], "equal": true});
    for cut in [("sketch.fillet", "radius"), ("sketch.chamfer.equal_distance", "distance")] {
        for (make, given, sizes, scaled, turned) in [
            ("sketch.line", &outline, vec![40.0, 30.0], [[0.0, 0.0], [80.0, 60.0]], [[-30.0, 0.0], [0.0, 40.0]]),
            ("sketch.rectangle.two_point", &square, vec![30.0], [[20.0, 20.0], [80.0, 80.0]], [[-40.0, 10.0], [-10.0, 40.0]]),
        ] {
            for (command, how, factor, [lo, hi]) in
                [("sketch.scale", json!({"factor": 2}), 2.0, scaled), ("sketch.move", json!({"angle": 90, "center": [0, 0]}), 1.0, turned)]
            {
                let at = format!("{make}, {}, {command}", cut.0);
                let mut s = new_sketch();
                let mut curves = ids(&run(&mut s, make, given.clone())["curves"]);
                let mut params = Vec::new();
                for (side, size) in curves.iter().zip(&sizes) {
                    let made = run(&mut s, "sketch.dimension", json!({"entities": [side], "value": size}));
                    params.push(made["param"].as_str().unwrap().to_string());
                }
                let points: Vec<String> = curves.iter().map(|c| format!("{c}.end")).collect();
                let made = run(&mut s, cut.0, json!({"points": points, cut.1: 5}));
                curves.extend(ids(&made["curves"]));
                let mut given = how.clone();
                given["entities"] = json!(curves);
                let out = run(&mut s, command, given);
                assert_eq!(out["sketch"], made["sketch"], "{at}: no more freedom than before: {out}");
                let sk = sketch(&s);
                assert!(box_is(&sk, &curves, lo, hi), "{at}: {:?}", bounds(&sk, &curves));
                for (param, size) in params.iter().zip(&sizes) {
                    let value = dimension_value(&sk, param);
                    assert!(value.is_some_and(|v| close(v, size * factor)), "{at}: {param} reads {value:?}");
                }
            }
        }
    }
}

/// #46567: what a pattern of a sketch point ties together is placed by the pattern and does not
/// go along: its original moves without the centre it turns about, and a copy picked alone is
/// refused, as copies of curves are.
#[test]
fn a_pattern_of_a_point_moves_by_its_original_only() {
    for (pattern, how) in [
        ("sketch.pattern.circular", json!({"center": [50, 0], "count": 4})),
        ("sketch.pattern.rectangular", json!({"count": 2, "spacing": "10 mm", "dir": [1, 0]})),
        ("sketch.pattern.rectangular", json!({"count": 3, "spacing": "10 mm", "dir": [1, 0]})),
    ] {
        let mut s = new_sketch();
        run(&mut s, "sketch.point", json!({"point": [20, 0], "id": "seed"}));
        let mut given = how.clone();
        given["entities"] = json!(["seed"]);
        let made = run(&mut s, pattern, given);
        let copy = ids(&made["created"]["points"]).pop().unwrap();
        for (command, change) in [("sketch.move", json!({"translate": [0, 30]})), ("sketch.scale", json!({"factor": 2}))] {
            let at = format!("{pattern} {how}, {command}");
            let before = sketch(&s);
            let mut given = change.clone();
            given["entities"] = json!([copy]);
            let refused = s.execute(command, &given).unwrap_err().to_string();
            assert!(refused.contains("is a pattern copy"), "{at}: {refused}");
            assert!(sketch(&s) == before, "{at}: a refused change changes nothing");
            given["entities"] = json!(["seed"]);
            run(&mut s, command, given);
            let sk = sketch(&s);
            let place = |id: &str| sk.point(sk.resolve_point(id).unwrap()).unwrap();
            let seed = if command == "sketch.move" { Vec2::new(20.0, 30.0) } else { Vec2::new(40.0, 0.0) };
            assert!(place("seed").dist(seed) < 1e-6, "{at}: {:?}", place("seed"));
            if let Some(centre) = made["center"].as_str() {
                assert!(place(centre).dist(Vec2::new(50.0, 0.0)) < 1e-6, "{at}: the centre stays, {:?}", place(centre));
            } else {
                let last = seed + Vec2::new(if how["count"] == 2 { 10.0 } else { 20.0 }, 0.0);
                assert!(place(&copy).dist(last) < 1e-6, "{at}: the spacing stays, {:?}", place(&copy));
            }
            run(&mut s, "edit.undo", json!({}));
        }
    }
}

/// #46567: a closed group that is not picked keeps its place and shape, also when one of its lines
/// ends at a cut corner of what is scaled or moved: the outline goes exactly where it is sent, and
/// the corner stays with the group.
#[test]
fn a_cut_corner_in_a_group_that_is_not_picked_stays_with_the_group() {
    for (command, how, lo, hi) in [
        ("sketch.move", json!({"translate": [30, 5]}), [40.0, 15.0], [80.0, 45.0]),
        ("sketch.scale", json!({"factor": 2}), [20.0, 20.0], [100.0, 80.0]),
    ] {
        let mut s = new_sketch();
        let mut curves = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 40]}))["curves"]);
        for (side, value) in [(0, 40), (1, 30)] {
            run(&mut s, "sketch.dimension", json!({"entities": [curves[side]], "value": value}));
        }
        let corner = format!("{}.end", curves[0]);
        run(&mut s, "sketch.line", json!({"points": [corner, [70, 0], [80, 20]], "ids": ["g1", "g2"]}));
        let sides = json!([{"a": curves[0], "b": curves[1]}]);
        curves.extend(ids(&run(&mut s, "sketch.fillet", json!({"points": sides, "radius": 5}))["curves"]));
        run(&mut s, "sketch.group.make", json!({"curves": ["g1", "g2"], "scale": "fixed"}));
        let mut given = how.clone();
        given["entities"] = json!(curves);
        let out = run(&mut s, command, given);
        assert_eq!(out["sketch"]["solved"], true, "{command}: {out}");
        let sk = sketch(&s);
        assert!(box_is(&sk, &curves, lo, hi), "{command}: {:?}", bounds(&sk, &curves));
        for (id, x, y) in [("g1.start", 50.0, 10.0), ("g1.end", 70.0, 0.0), ("g2.end", 80.0, 20.0)] {
            let at = sk.point(sk.resolve_point(id).unwrap()).unwrap();
            assert!(at.dist(Vec2::new(x, y)) < 1e-6, "{command}: {id} at {at:?}");
        }
    }
}

/// #46567: a reference dimension only measures: a point it joins to the moved line, or to the
/// midpoint that goes with the line, stays where it is.
#[test]
fn a_reference_dimension_takes_no_point_along() {
    for (command, how, middle) in [
        ("sketch.move", json!({"translate": [30, 5]}), [60.0, 15.0]),
        ("sketch.transform", json!({"factor": 2}), [60.0, 20.0]),
        ("sketch.scale", json!({"factor": 2}), [60.0, 20.0]),
    ] {
        for from in ["bar.end", "mid"] {
            let mut s = new_sketch();
            run(&mut s, "sketch.line", json!({"points": [[10, 10], [50, 10]], "ids": ["bar"]}));
            run(&mut s, "sketch.point", json!({"point": [30, 10], "id": "mid"}));
            run(&mut s, "sketch.constraint.midpoint", json!({"point": "mid", "line": "bar"}));
            run(&mut s, "sketch.point", json!({"point": [60, 30], "id": "free"}));
            run(&mut s, "sketch.dimension", json!({"entities": [from, "free"], "type": "horizontal", "driven": true}));
            let mut given = how.clone();
            given["entities"] = json!(["bar"]);
            run(&mut s, command, given);
            let sk = sketch(&s);
            for (id, [x, y]) in [("mid", middle), ("free", [60.0, 30.0])] {
                let at = sk.point(sk.resolve_point(id).unwrap()).unwrap();
                assert!(at.dist(Vec2::new(x, y)) < 1e-6, "{command}, measured from {from}: {id} at {at:?}");
            }
        }
    }
}

/// #46567: two sides and the round between them, scaled about their sharp corner without the rest
/// of the rectangle: the corner is theirs, so both dimensions scale.
#[test]
fn a_cut_corner_scales_with_its_two_sides_alone() {
    let mut s = new_sketch();
    let (curves, params, made) = cut_rectangle(&mut s, false, "sketch.fillet", 1, false);
    let picked = [&curves[0], &curves[1], &curves[4]];
    let out = run(&mut s, "sketch.scale", json!({"entities": picked, "base": [50, 10], "factor": 2}));
    assert_eq!(out["sketch"]["solved"], true, "{out}");
    let sk = sketch(&s);
    let corner = ids(&made["virtual_corners"])[0].clone();
    for (id, x, y) in [(format!("{}.start", curves[0]), -30.0, 10.0), (corner, 50.0, 10.0), (format!("{}.end", curves[1]), 50.0, 70.0)] {
        let at = sk.point(sk.resolve_point(&id).unwrap()).unwrap();
        assert!(at.dist(Vec2::new(x, y)) < 1e-6, "{id} at {at:?}");
    }
    let values = params.map(|p| dimension_value(&sk, &p));
    assert!(values[0].is_some_and(|v| close(v, 80.0)) && values[1].is_some_and(|v| close(v, 60.0)), "{values:?}");
}

/// #46567: a pattern's original with its corners rounded or cut scales to the size asked for, with
/// its width and height. Left at 40 × 30, those two kept the original at its old size.
#[test]
fn a_patterns_original_with_cut_corners_scales_with_its_dimensions() {
    for cut in ["sketch.fillet", "sketch.chamfer.equal_distance"] {
        let mut s = new_sketch();
        let (curves, params, _) = cut_rectangle(&mut s, false, cut, 4, true);
        let out = run(&mut s, "sketch.scale", json!({"entities": curves, "base": [0, 0], "factor": 2}));
        assert_eq!(out["sketch"]["solved"], true, "{cut}: {out}");
        let sk = sketch(&s);
        assert_eq!(sk.patterns.len(), 1, "{cut}: the pattern is kept");
        assert!(box_is(&sk, &curves, [20.0, 20.0], [100.0, 80.0]), "{cut}: {:?}", bounds(&sk, &curves));
        for (param, size) in params.iter().zip([80.0, 60.0]) {
            let value = dimension_value(&sk, param);
            assert!(value.is_some_and(|v| close(v, size)), "{cut}: {param} reads {value:?}");
        }
    }
}

/// #46567: Scale takes a rounded rectangle's centre point along, as Move does (#15697): it stays
/// held at the middle of the outline, which has no more freedom than before.
#[test]
fn scale_takes_a_rounded_rectangles_centre_along() {
    let mut s = new_sketch();
    let made = run(&mut s, "sketch.rectangle.rounded", json!({"p0": [10, 10], "p1": [50, 40], "radius": 5}));
    let out = run(&mut s, "sketch.scale", json!({"entities": made["curves"], "base": [0, 0], "factor": 2}));
    assert_eq!(out["sketch"], made["sketch"], "{out}");
    let sk = sketch(&s);
    let centre = sk.point(sk.resolve_point(made["centre"].as_str().unwrap()).unwrap()).unwrap();
    assert!(centre.dist(Vec2::new(60.0, 50.0)) < 1e-6, "{centre:?}");
}

/// #1485: after a circle is trimmed between two construction lines, clicking the trimmed end
/// picks the construction line's end lying there, not the arc's own; the tangent arc still starts
/// from the trimmed arc, tangent to it.
#[test]
fn a_tangent_arc_starts_from_a_trimmed_end() {
    let mut s = new_sketch();
    let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["guide_a"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 10]], "ids": ["guide_b"]}));
    run(&mut s, "sketch.construction", json!({"curves": ["guide_a", "guide_b"]}));
    run(&mut s, "sketch.trim", json!({"curve": c, "at": [7.07, 7.07]}));
    let sk = sketch(&s);
    let picked = sk.resolve_point("guide_a.end").unwrap();
    assert!(sk.point(picked).unwrap().dist(Vec2::new(10.0, 0.0)) < 1e-6);
    let trimmed = sk.curves.iter().position(|cu| !cu.construction && matches!(cu.kind, CurveKind::Arc { .. })).expect("the trimmed arc");
    let r = run(&mut s, "sketch.arc.tangent", json!({"start": "guide_a.end", "end": [14, 6]}));
    let sk = sketch(&s);
    let a = sk.curve_index(&ids(&r["curves"])[0]).unwrap();
    let a_ends: Vec<usize> = sk.curves[a].kind.point_ids();
    let t_ends: Vec<usize> = sk.curves[trimmed].kind.point_ids();
    assert!(a_ends.iter().any(|q| t_ends.contains(q) && *q != picked), "the new arc shares the trimmed arc's own end");
    assert!(
        sk.constraints.iter().any(|k| matches!(k.kind, ConstraintKind::Tangent { a: x, b: y } if (x, y) == (trimmed, a) || (x, y) == (a, trimmed))),
        "and is tangent to it"
    );
}

#[test]
fn three_point_arc_keeps_referenced_through_points_when_dimensions_change() {
    for (through, scale) in [(json!("height.end"), 1.0), (json!({"ref":"height.end"}), 1.0), (json!("mid:height"), 2.0)] {
        for reverse in [false, true] {
            let mut s = new_sketch();
            run(&mut s, "sketch.line", json!({"points":[[-20,0],[20,0]],"ids":["base"]}));
            run(&mut s, "sketch.constraint.fix", json!({"entity":"base"}));
            run(&mut s, "sketch.line", json!({"points":["origin",[0,10.0 * scale]],"ids":["height"],"infer":true}));
            let dim = run(&mut s, "sketch.dimension", json!({"entities":["height"],"value":10.0 * scale}));
            let before = s.doc.to_json();
            let (start, end) = if reverse { ("base.end", "base.start") } else { ("base.start", "base.end") };
            let out = run(&mut s, "sketch.arc.three_point", json!({"start":start,"end":end,"through":through,"id":"arc"}));
            let sk = sketch(&s);
            let arc = sk.curve_index("arc").unwrap();
            let constraint = sk.constraints.iter().find(|k| matches!(k.kind, ConstraintKind::PointOnCurve { c, .. } if c == arc)).unwrap();
            assert!(ids(&out["created"]["constraints"]).contains(&constraint.id), "{out}");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before, "the arc and its attachment are one undo step");
            run(&mut s, "edit.redo", json!({}));
            run(&mut s, "parameters.change", json!({"name":dim["param"],"expression":format!("{} mm", 15.0 * scale)}));

            let sid = s.active_sketch.unwrap();
            // Saving and reopening preserves the ordinary point-on-curve constraint too.
            let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            for session in [&s, &reopened] {
                let state = session.model.state();
                let ss = state.sketch(sid).unwrap();
                let sk = &ss.sketch;
                let arc = sk.curve_index("arc").unwrap();
                assert!(ss.report.ok(), "{:?}", ss.report);
                assert!(close(sk.radius(arc).unwrap(), 125.0 / 6.0), "{:?}", sk.radius(arc));
                let shape = sk.shape(arc).unwrap();
                for point in [Vec2::new(-20.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(0.0, 15.0)] {
                    assert!(shape.dist(point) < 1e-6, "{through}, reverse={reverse}: {point:?}");
                }
            }
        }
    }
}

#[test]
fn three_point_arc_coordinates_stay_free_and_invalid_references_are_atomic() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":["origin",[0,10]],"ids":["height"]}));
    let out = run(&mut s, "sketch.arc.three_point", json!({"start":[-20,0],"end":[20,0],"through":[0,10],"id":"arc","connect":false}));
    assert!(ids(&out["created"]["constraints"]).is_empty(), "coordinates must not fix the arc or attach it to a nearby point");
    let before = s.doc.to_json();
    for through in [json!("missing.end"), json!({"ref":"missing.end"}), json!([null, 10]), json!("origin"), json!("mid:height")] {
        // The midpoint snap creates a point before the collinear arc is refused.
        assert!(s.execute("sketch.arc.three_point", &json!({"start":[0,-10],"end":[0,20],"through":through})).is_err(), "{through}");
        assert_eq!(s.doc.to_json(), before, "failed through point {through} changed the sketch");
    }
}

#[test]
fn midpoint_line_keeps_curve_and_midpoint_snaps() {
    for (mid, at) in [("on:c1:20,0", Vec2::new(20.0, 0.0)), ("mid:base", Vec2::new(20.0, -10.0))] {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":20}));
        run(&mut s, "sketch.line", json!({"points":[[10,-10],[30,-10]],"ids":["base"]}));
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let out = run(&mut s, "sketch.line.midpoint", json!({"mid":mid,"end":[at.x,at.y + 15.0]}));
        let line = ids(&out["curves"])[0].clone();
        let check = |s: &Session| {
            let sk = sketch(s);
            let l = sk.curve_index(&line).unwrap();
            let a = sk.resolve_point(&format!("{line}.start")).and_then(|i| sk.point(i)).unwrap();
            let b = sk.resolve_point(&format!("{line}.end")).and_then(|i| sk.point(i)).unwrap();
            assert!(a.dist(at - Vec2::new(0.0, 15.0)) < 1e-6);
            assert!(b.dist(at + Vec2::new(0.0, 15.0)) < 1e-6);
            let point = sk
                .constraints
                .iter()
                .find_map(|c| match c.kind {
                    ConstraintKind::Midpoint { p, l: target } if target == l => Some(p),
                    _ => None,
                })
                .unwrap();
            assert!(sk.point(point).unwrap().dist(at) < 1e-6);
            let reference = sk.curve_index(if mid.starts_with("on:") { "c1" } else { "base" }).unwrap();
            assert!(
                sk.constraints.iter().any(|c| match c.kind {
                    ConstraintKind::PointOnCurve { p, c } => mid.starts_with("on:") && p == point && c == reference,
                    ConstraintKind::Midpoint { p, l } => mid.starts_with("mid:") && p == point && l == reference,
                    _ => false,
                }),
                "the line's middle must remain attached to the snapped geometry"
            );
        };
        check(&s);
        assert_eq!(s.undo.len(), undo + 1, "the snap and line are one edit");
        let after = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        check(&s);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&after).unwrap());
        reopened.active_sketch = s.active_sketch;
        check(&reopened);
    }
}

#[test]
fn midpoint_line_rejects_bad_snaps_and_degenerate_lines_atomically() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":20}));
    s.mark_saved();
    let before = s.doc.to_json();
    let history = (s.undo.len(), s.redo.len());
    for mid in ["on:missing:20,0", "on:c1:NaN,0", "mid:c1", "on:c1:20,0"] {
        // The last snap creates a point before the zero-length line is refused.
        assert!(s.execute("sketch.line.midpoint", &json!({"mid":mid,"end":[20,0]})).is_err(), "{mid}");
        assert_eq!(s.doc.to_json(), before, "failed midpoint {mid} changed the sketch");
        assert_eq!((s.undo.len(), s.redo.len()), history);
        assert!(!s.is_dirty());
    }
}

#[test]
fn new_creation_tools() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.line.midpoint", json!({"mid": [0, 0], "end": [10, 5]}));
    let l = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    let start = sk.resolve_point(&format!("{l}.start")).and_then(|i| sk.point(i)).unwrap();
    assert!(start.dist(Vec2::new(-10.0, -5.0)) < 1e-9);
    // Tangent arc off the end of a horizontal line.
    let h = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 20], [10, 20]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.arc.tangent", json!({"start": format!("{h}.end"), "end": [20, 30]}));
    let a = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    let ai = sk.curve_index(&a).unwrap();
    assert!(sk.center(ai).unwrap().dist(Vec2::new(10.0, 30.0)) < 1e-7, "{:?}", sk.center(ai));
    assert!(close(sk.radius(ai).unwrap(), 10.0));
    // 2-tangent circle in the corner of two lines.
    let x = ids(&run(&mut s, "sketch.line", json!({"points": [[100, 0], [150, 0]]}))["curves"])[0].clone();
    let y = ids(&run(&mut s, "sketch.line", json!({"points": [[100, 0], [100, 50]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.circle.two_tangent", json!({"curves": [x, y], "radius": 5, "near": [106, 104 - 100]}));
    let c = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    let ci = sk.curve_index(&c).unwrap();
    assert!(sk.center(ci).unwrap().dist(Vec2::new(105.0, 5.0)) < 1e-6, "{:?}", sk.center(ci));
    // 3-tangent circle inside a triangle: the incircle of the 3-4-5 triangle (r = 1).
    let t = run(&mut s, "sketch.line", json!({"points": [[200, 0], [203, 0], [200, 4]], "closed": true}));
    let tl = ids(&t["curves"]);
    let r = run(&mut s, "sketch.circle.three_tangent", json!({"curves": tl, "near": [201, 1.2]}));
    let c = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    let ci = sk.curve_index(&c).unwrap();
    assert!(close(sk.radius(ci).unwrap(), 1.0), "{:?}", sk.radius(ci));
    assert!(sk.center(ci).unwrap().dist(Vec2::new(201.0, 1.0)) < 1e-6);
    // Slots.
    let before = profiles(&s).len();
    run(&mut s, "sketch.slot.center_point", json!({"center": [0, -100], "end": [10, -100], "width": 4}));
    run(&mut s, "sketch.slot.arc_three_point", json!({"start": [100, -100], "through": [110, -90], "end": [120, -100], "width": 2}));
    run(&mut s, "sketch.slot.arc_center", json!({"center": [200, -100], "start": [210, -100], "end": [200, -90], "width": 2}));
    let a = profiles(&s);
    assert_eq!(a.len(), before + 3, "{a:?}");
    let pi = std::f64::consts::PI;
    assert!(a.iter().any(|x| close(*x, 20.0 * 4.0 + pi * 4.0)), "{a:?}");
    // Half-circle arc slot: centre arc length pi*10, width 2, plus a full cap circle.
    assert!(a.iter().any(|x| close(*x, pi * 10.0 * 2.0 + pi)), "{a:?}");
    assert!(a.iter().any(|x| close(*x, pi * 5.0 * 2.0 + pi)), "{a:?}");
}

/// #3141: a 2-tangent circle asked for near a point on one of its curves (where a click on that
/// curve puts it) is solved from the touching circle nearest that point: it lands in the corner,
/// the rectangle stays as drawn, and fixed sides no longer make it fail.
#[test]
fn two_tangent_circle_from_a_click_on_a_curve_leaves_the_curves_as_drawn() {
    let side = |s: &Session, sides: &[String], on: fn(Vec2) -> bool| -> String {
        let sk = sketch(s);
        sides
            .iter()
            .find(|c| {
                let i = sk.curve_index(c).unwrap();
                matches!(sk.shape(i), Some(solidcraft_sketch::Shape::Line { a, b }) if on(a) && on(b))
            })
            .unwrap()
            .clone()
    };
    let points = |s: &Session| sketch(s).points.iter().map(|p| p.pos).collect::<Vec<_>>();
    for fixed in [false, true] {
        let mut s = new_sketch();
        let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-800, 0], "p1": [-300, 500]}));
        let sides = ids(&r["curves"]);
        if fixed {
            run(&mut s, "sketch.constraint.fix", json!({"entities": sides}));
        }
        let before = points(&s);
        let bottom = side(&s, &sides, |p| p.y.abs() < 1e-9);
        let left = side(&s, &sides, |p| (p.x + 800.0).abs() < 1e-9);
        // Midway between a click on the bottom side and one on the left side.
        let r = run(&mut s, "sketch.circle.two_tangent", json!({"curves": [bottom, left], "radius": 50, "near": [-675, 125]}));
        let c = ids(&r["curves"])[0].clone();
        let sk = sketch(&s);
        let ci = sk.curve_index(&c).unwrap();
        assert!(sk.center(ci).unwrap().dist(Vec2::new(-750.0, 50.0)) < 1e-6, "fixed {fixed}: {:?}", sk.center(ci));
        assert!(close(sk.radius(ci).unwrap(), 50.0));
        let after = points(&s);
        assert!(before.iter().zip(&after).all(|(a, b)| a.dist(*b) < 1e-9), "fixed {fixed}: the rectangle did not move: {after:?}");
        // Asked for right on the left side: still a touching circle next to it.
        let r = run(&mut s, "sketch.circle.two_tangent", json!({"curves": [bottom, left], "radius": 20, "near": [-800, 30]}));
        let c = ids(&r["curves"])[0].clone();
        let sk = sketch(&s);
        let o = sk.center(sk.curve_index(&c).unwrap()).unwrap();
        assert!(close(o.y, 20.0) && close((o.x + 800.0).abs(), 20.0), "fixed {fixed}: {o:?}");
    }
}

/// #3099: a centre circle drawn through a point stays on it. Centred on a line's midpoint and
/// through its end, the circle's radius follows the line when the line is dimensioned.
#[test]
fn centre_circle_through_a_point_keeps_it_on_the_circle() {
    let mut s = new_sketch();
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 30], [40, 30]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.circle.center", json!({"center": format!("mid:{l}"), "radius": 20, "through": format!("{l}.end")}));
    let c = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    let (li, ci) = (sk.curve_index(&l).unwrap(), sk.curve_index(&c).unwrap());
    let end = sk.resolve_point(&format!("{l}.end")).unwrap();
    assert!(sk.constraints.iter().any(|k| k.kind == ConstraintKind::PointOnCurve { p: end, c: ci }), "{:?}", sk.constraints);
    run(&mut s, "sketch.dimension", json!({"entities": [l], "value": 60}));
    let sk = sketch(&s);
    let line = sk.shape(li).unwrap();
    let solidcraft_sketch::Shape::Line { a, b } = line else { panic!("{line:?}") };
    assert!(close(a.dist(b), 60.0));
    assert!(close(sk.radius(ci).unwrap(), 30.0), "the circle followed the line's end: {:?}", sk.radius(ci));
    // Through a plain position: nothing to keep it on.
    let r = run(&mut s, "sketch.circle.center", json!({"center": [100, 0], "radius": 5, "through": [105, 0]}));
    let ci = sketch(&s).curve_index(&ids(&r["curves"])[0]).unwrap();
    assert!(!sketch(&s).constraints.iter().any(|k| matches!(k.kind, ConstraintKind::PointOnCurve { c, .. } if c == ci)));
}

/// #9858: a 3-point circle drawn on snapped clicks keeps them. Drawn through a line's start,
/// its midpoint and another line's end, the circle stays on those points when the line is
/// dimensioned.
#[test]
fn three_point_circle_keeps_snapped_points() {
    let mut s = new_sketch();
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}))["curves"])[0].clone();
    let v = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 5], [20, 30]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.circle.three_point", json!({"p0": format!("{l}.start"), "p1": format!("mid:{l}"), "p2": format!("{v}.end")}));
    let c = ids(&r["curves"])[0].clone();
    assert_eq!(ids(&r["constraints"]).len(), 3, "{r}");
    let sk = sketch(&s);
    let ci = sk.curve_index(&c).unwrap();
    let on_circle =
        |sk: &solidcraft_sketch::Sketch, p: usize, c: usize| sk.constraints.iter().any(|k| k.kind == ConstraintKind::PointOnCurve { p, c });
    let (start, tip) = (sk.resolve_point(&format!("{l}.start")).unwrap(), sk.resolve_point(&format!("{v}.end")).unwrap());
    // The midpoint snap holds its point at the line's midpoint, and the circle keeps it too.
    let mid = sk
        .constraints
        .iter()
        .find_map(|k| match k.kind {
            ConstraintKind::Midpoint { p, .. } => Some(p),
            _ => None,
        })
        .expect("midpoint snap point");
    for p in [start, mid, tip] {
        assert!(on_circle(&sk, p, ci), "{:?} is not on the circle: {:?}", sk.points[p].id, sk.constraints);
    }
    // Seeded as the circumcircle of the three clicks.
    let (o, rad) = (sk.center(ci).unwrap(), sk.radius(ci).unwrap());
    for p in [start, mid, tip] {
        assert!(close(o.dist(sk.points[p].pos), rad), "the circle does not pass its click: {o:?} {rad}");
    }
    // Dimensioning the line: the circle stays on the start, midpoint and end.
    run(&mut s, "sketch.dimension", json!({"entities": [l], "value": 60}));
    let sk = sketch(&s);
    let (o, rad) = (sk.center(ci).unwrap(), sk.radius(ci).unwrap());
    for p in [start, mid, tip] {
        assert!(close(o.dist(sk.points[p].pos), rad), "the circle left a snapped point: {:?}", sk.points);
    }
    // Plain positions: nothing to keep.
    let r = run(&mut s, "sketch.circle.three_point", json!({"p0": [100, 0], "p1": [110, 0], "p2": [105, 8]}));
    let ci = sketch(&s).curve_index(&ids(&r["curves"])[0]).unwrap();
    assert!(ids(&r["constraints"]).is_empty());
    assert!(!sketch(&s).constraints.iter().any(|k| matches!(k.kind, ConstraintKind::PointOnCurve { c, .. } if c == ci)));
}

#[test]
fn ellipse_splines_conic() {
    let pi = std::f64::consts::PI;
    let mut s = new_sketch();
    let e = run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor": [0, 4]}));
    let eid = ids(&e["curves"])[0].clone();
    let a = profiles(&s);
    assert!((a[0] - pi * 40.0).abs() / (pi * 40.0) < 2e-3, "{a:?}");
    // A point constrained onto the ellipse lands on it.
    run(&mut s, "sketch.point", json!({"point": [3, 5], "id": "q"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "q", "b": eid}));
    let sk = sketch(&s);
    let q = sk.point(sk.point_index("q").unwrap()).unwrap();
    let exact = sk.exact_segs(sk.curve_index(&eid).unwrap()).unwrap();
    let distance = exact.iter().map(|seg| q.dist(seg.point_at(seg.closest_param(q)))).fold(f64::INFINITY, f64::min);
    assert!(distance < 1e-6, "on the exact ellipse: {q:?}");
    // Fit spline closed by a line: one profile.
    let sp = run(&mut s, "sketch.spline.fit_point", json!({"points": [[100, 0], [110, 8], [120, 3], [130, 0]]}));
    let sid = ids(&sp["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{sid}.end"), format!("{sid}.start")]}));
    assert_eq!(profiles(&s).len(), 2);
    // Moving a fit point reshapes the spline (it is a sketch point).
    let sk = sketch(&s);
    let si = sk.curve_index(&sid).unwrap();
    let pts = sk.curves[si].kind.point_ids();
    let pid = sk.points[pts[1]].id.clone();
    run(&mut s, "sketch.move_point", json!({"point": pid, "to": [110, 12]}));
    let sk = sketch(&s);
    assert!(sk.polyline(si).iter().any(|q| q.dist(Vec2::new(110.0, 12.0)) < 1e-9));
    // Control point splines (degree 3 and 5) and a conic.
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 50], [0, 60], [10, 60], [10, 50]]}));
    run(&mut s, "sketch.spline.control_point_5", json!({"points": [[20, 50], [20, 60], [25, 65], [30, 60], [35, 62], [40, 50]]}));
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let k = run(&mut s, "sketch.conic", json!({"start": [210, 0], "end": [200, 10], "apex": [210, 10], "rho": w / (1.0 + w)}));
    let kid = ids(&k["curves"])[0].clone();
    // A line tangent to the conic at its end: the tangent arc tool continues it.
    let r = run(&mut s, "sketch.arc.tangent", json!({"start": format!("{kid}.end"), "end": [190, 0]}));
    let aid = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    // The conic is a quarter circle about (200, 0) leaving (200, 10) heading -x: the tangent
    // arc from there to (190, 0) continues the same circle.
    let ai = sk.curve_index(&aid).unwrap();
    assert!(sk.center(ai).unwrap().dist(Vec2::new(200.0, 0.0)) < 1e-6, "{:?}", sk.center(ai));
    assert!(s.execute("sketch.spline.fit_point", &json!({"points": [[0, 0]]})).is_err());
    assert!(s.execute("sketch.conic", &json!({"start": [0, 0], "end": [1, 0], "apex": [0, 1], "rho": 1.5})).is_err());
    // Mirror and pattern copy free-form curves too.
    let m = ids(&run(&mut s, "sketch.line", json!({"points": [[-50, -50], [-50, 50]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.mirror", json!({"entities": [eid, sid], "line": m}));
    assert_eq!(ids(&r["curves"]).len(), 2);
}

/// #6533: Add Spline Point puts a fit point on the curve at the spot, between its neighbours, as
/// one undo step. A dimension between two old fit points and a line joined to the spline's end
/// stay, and the curve still runs through every old point.
#[test]
fn a_point_added_to_a_spline_keeps_its_constraints_and_undoes() {
    let mut s = new_sketch();
    let sid =
        ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 8], [20, 0], [30, 6]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{sid}.end"), [40, 6]], "connect": false}));
    let sk = sketch(&s);
    let si = sk.curve_index(&sid).unwrap();
    let fit_ids = |k: &CurveKind| if let CurveKind::Spline { pts, .. } = k { pts.clone() } else { Vec::new() };
    let old = fit_ids(&sk.curves[si].kind);
    let names: Vec<String> = old.iter().map(|i| sk.points[*i].id.clone()).collect();
    run(&mut s, "sketch.dimension", json!({"entities": [names[0], names[1]], "value": 12.8}));
    let before = sketch(&s);
    let fit: Vec<Vec2> = old.iter().map(|i| before.point(*i).unwrap()).collect();
    let curve = before.exact_segs(si).unwrap();
    let off = |segs: &[cad_values::Seg2], q: Vec2| segs.iter().map(|seg| seg.point_at(seg.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min);

    let out = run(&mut s, "sketch.spline.insert_point", json!({"curve": sid, "at": [15, 6]}));
    let after = sketch(&s);
    let new = after.point_index(out["point"].as_str().unwrap()).unwrap();
    let now = fit_ids(&after.curves[si].kind);
    assert_eq!(now.len(), old.len() + 1);
    assert_eq!(now[2], new, "between the second and third fit points: {now:?}");
    let q = after.point(new).unwrap();
    assert!(off(&curve, q) < 1e-9, "the new point is on the curve as it was: {q:?}");
    let segs = after.exact_segs(si).unwrap();
    for (i, p) in old.iter().zip(&fit) {
        assert!(after.point(*i).unwrap().dist(*p) < 1e-9, "fit point {i} stays");
        assert!(off(&segs, *p) < 1e-9, "the curve still runs through {p:?}");
    }
    assert_eq!(after.constraints.len(), before.constraints.len(), "the dimension and the end join stay");
    let d = after.constraints.iter().find(|c| c.kind.value().is_some()).unwrap();
    let (mut on, _) = d.kind.indices();
    on.sort_unstable();
    assert_eq!(on, vec![old[0], old[1]], "the dimension still measures the first two fit points: {:?}", d.kind);
    assert!(after.curves.iter().any(|c| matches!(c.kind, CurveKind::Line { a, .. } if a == old[3])), "the line still starts at the spline's end");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s), before, "undo restores the spline");
    // A control point spline, a line, and ends joined to a line or a dimension are refused.
    let cv =
        ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 20], [10, 30], [20, 20]], "connect": false}))["curves"])[0].clone();
    assert!(s.execute("sketch.spline.insert_point", &json!({"curve": cv, "at": [10, 24]})).is_err());
    let line = before.curves.iter().find(|c| matches!(c.kind, CurveKind::Line { .. })).unwrap().id.clone();
    let unchanged = sketch(&s);
    assert!(s.execute("sketch.spline.insert_point", &json!({"curve": line, "at": [35, 6]})).is_err());
    assert!(s.execute("sketch.spline.insert_point", &json!({"curve": sid, "at": [35, 10], "end": "end"})).is_err());
    assert!(
        s.execute("sketch.spline.insert_point", &json!({"curve": sid, "at": [-10, 4], "end": "start"})).is_err(),
        "the start carries the dimension"
    );
    assert_eq!(sketch(&s), unchanged, "refusals change nothing");
}

/// Remove Spline Point (#10783): one fit point goes, with the dimension on it. The spline runs
/// through its other points, which stay where they were, and the line joined to its end stays.
/// Undo puts the point back. The end the line joins, a line and an unknown point are refused; a
/// control point spline gives up a point too.
#[test]
fn a_point_removed_from_a_spline_goes_with_its_dimension_and_undoes() {
    let mut s = new_sketch();
    let sid =
        ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 8], [20, 0], [30, 6]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{sid}.end"), [40, 6]], "connect": false}));
    let sk = sketch(&s);
    let si = sk.curve_index(&sid).unwrap();
    // Its fit points, not their tangent handles (#6502).
    let CurveKind::Spline { pts, .. } = &sk.curves[si].kind else { panic!("a spline") };
    let names: Vec<String> = pts.iter().map(|i| sk.points[*i].id.clone()).collect();
    run(&mut s, "sketch.dimension", json!({"entities": [names[1], names[2]], "value": 12.8}));
    let before = sketch(&s);
    let at = |sk: &solidcraft_sketch::Sketch, id: &str| sk.point(sk.point_index(id).unwrap()).unwrap();

    let r = run(&mut s, "sketch.spline.remove_point", json!({"curve": sid, "point": names[1]}));
    assert_eq!((r["curve"].as_str(), r["point"].as_str(), r["deleted"].as_bool()), (Some(sid.as_str()), Some(names[1].as_str()), Some(true)), "{r}");
    let after = sketch(&s);
    assert!(after.point_index(&names[1]).is_none(), "the point went");
    let CurveKind::Spline { pts: left, .. } = &after.curves[si].kind else { panic!("a spline") };
    let left: Vec<String> = left.iter().map(|i| after.points[*i].id.clone()).collect();
    assert_eq!(left, [names[0].clone(), names[2].clone(), names[3].clone()]);
    let segs = after.exact_segs(si).unwrap();
    for id in &left {
        let q = at(&after, id);
        assert!(q.dist(at(&before, id)) < 1e-9, "{id} stays where it was");
        let off = segs.iter().map(|seg| seg.point_at(seg.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min);
        assert!(off < 1e-9, "the curve runs through {id}");
    }
    assert!(after.constraints.iter().all(|c| c.kind.value().is_none()), "the dimension on the point went");
    let joined = after.curves.iter().any(|c| matches!(c.kind, CurveKind::Line { a, .. } if after.points[a].id == names[3]));
    assert!(joined, "the line still starts at the spline's end");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s), before, "undo puts the point back");

    let line = before.curves.iter().find(|c| matches!(c.kind, CurveKind::Line { .. })).unwrap().id.clone();
    for (p, why) in [
        (json!({"curve": sid, "point": format!("{sid}.end")}), "joined"),
        (json!({"curve": line, "point": names[0]}), "spline"),
        (json!({"curve": sid, "point": "nope"}), "unknown sketch point"),
        (json!({"curve": sid}), "`point`"),
    ] {
        let e = s.execute("sketch.spline.remove_point", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(sketch(&s), before, "refusals change nothing");

    let cv =
        ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 20], [10, 30], [20, 20]], "connect": false}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.spline.remove_point", json!({"curve": cv, "point": format!("{cv}.start")}));
    assert_eq!(r["deleted"], json!(true), "{r}");
    let sk = sketch(&s);
    let ci = sk.curve_index(&cv).unwrap();
    let left: Vec<Vec2> = sk.curves[ci].kind.point_ids().iter().map(|i| sk.point(*i).unwrap()).collect();
    assert_eq!(left, [Vec2::new(10.0, 30.0), Vec2::new(20.0, 20.0)]);
}

/// Reverse Spline Direction (#8224): a fit, a control point and a closed spline each run the
/// other way along the same path, their ends swapped. Their points, the constraints on them and
/// a line joined to an end stay, and undo restores the spline. A line and the source and output
/// of an offset are refused.
#[test]
fn a_reversed_spline_runs_the_other_way_along_the_same_path() {
    use cad_values::Seg2;
    let mut s = new_sketch();
    let fit =
        ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 8], [25, 2], [30, 6]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{fit}.end"), [40, 6]], "connect": false}));
    let cv = ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 20], [10, 30], [25, 18], [30, 26]], "connect": false}))["curves"])
        [0]
    .clone();
    let closed = ids(&run(
        &mut s,
        "sketch.spline.fit_point",
        json!({"points": [[0, 40], [10, 48], [20, 40], [10, 34]], "periodic": true, "connect": false}),
    )["curves"])[0]
        .clone();
    let off = |segs: &[Seg2], q: Vec2| segs.iter().map(|seg| seg.point_at(seg.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min);
    let unit = |v: Vec2| v.normalized().unwrap_or_default();
    for id in [&fit, &cv, &closed] {
        let before = sketch(&s);
        let ci = before.curve_index(id).unwrap();
        let path = before.exact_segs(ci).unwrap();
        let r = run(&mut s, "sketch.spline.reverse", json!({"curve": id}));
        assert_eq!(r["curve"], json!(id), "{r}");
        let after = sketch(&s);
        let fit_points = |k: &CurveKind| match k {
            CurveKind::Spline { pts, handles, .. } => (pts.clone(), handles.clone()),
            _ => (Vec::new(), Vec::new()),
        };
        let (mut reversed, handles) = fit_points(&before.curves[ci].kind);
        reversed.reverse();
        assert_eq!(fit_points(&after.curves[ci].kind).0, reversed, "{id}");
        // Tangent handles (#6502) turn about their fit points; every other point stays.
        let others = |sk: &solidcraft_sketch::Sketch| {
            sk.points.iter().enumerate().filter(|(i, _)| !handles.contains(i)).map(|(_, p)| p.clone()).collect::<Vec<_>>()
        };
        assert_eq!((others(&after), &after.constraints), (others(&before), &before.constraints), "{id}: points and constraints stay");
        let segs = after.exact_segs(ci).unwrap();
        for (a, b) in [(&path, &segs), (&segs, &path)] {
            for seg in a {
                for k in 0..=8 {
                    let q = seg.point_at(k as f64 / 8.0);
                    assert!(off(b, q) < 1e-7, "{id}: {q:?} is off the other path by {}", off(b, q));
                }
            }
        }
        // It starts where it ended, heading back the way it came.
        let (first, last) = (segs.first().unwrap(), path.last().unwrap());
        assert!(first.point_at(0.0).dist(last.point_at(1.0)) < 1e-9, "{id}");
        assert!(unit(first.derivative(0.0)).dist(unit(last.derivative(1.0)) * -1.0) < 1e-7, "{id}");
    }
    let before = sketch(&s);
    run(&mut s, "sketch.spline.reverse", json!({"curve": fit}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s), before, "undo restores the spline");

    let line = before.curves.iter().find(|c| matches!(c.kind, CurveKind::Line { .. })).unwrap().id.clone();
    let made = ids(&run(&mut s, "sketch.offset", json!({"curves": [cv], "distance": 2, "side": [10, 40]}))["curves"]);
    let unchanged = sketch(&s);
    for id in [&line, &cv, &made[0]] {
        assert!(s.execute("sketch.spline.reverse", &json!({"curve": id})).is_err(), "{id} is refused");
    }
    assert_eq!(sketch(&s), unchanged, "refusals change nothing");
}

#[test]
fn text_curvature_synthetic_arch_extrudes_as_one_closed_body() {
    use cad_values::Seg2;
    // Independent narrow arch: R(1/2)=0.015²/72, below the unchanged
    // box-diagonal/10000 minimum. Close it with its baseline as a glyph region.
    for scale in [1.0, 4.0, 16.0] {
        let points = [Vec2::ZERO, Vec2::new(12.0, 12.0) * scale, Vec2::new(0.02, 12.0) * scale, Vec2::new(12.0, 0.0) * scale];
        let build = |segments: Vec<Seg2>| {
            let mut s = new_sketch();
            let mut first = None;
            let mut previous = None;
            for segment in segments {
                // Share the actual end point, rather than asking profile discovery to
                // infer joints among several almost coincident ends at the sharp tip.
                let start = previous.as_ref().map_or_else(|| json!([segment.start().x, segment.start().y]), |id: &String| json!(format!("{id}.end")));
                let created = match segment {
                    Seg2::Line { b, .. } => run(&mut s, "sketch.line", json!({"points":[start,[b.x,b.y]],"connect":false})),
                    Seg2::Cubic { p1, p2, p3, .. } => run(
                        &mut s,
                        "sketch.spline.control_point",
                        json!({"points":[start,[p1.x,p1.y],[p2.x,p2.y],[p3.x,p3.y]],"degree":3,"connect":false}),
                    ),
                    _ => panic!("unexpected synthetic outline segment"),
                };
                let id = created["curves"][0].as_str().unwrap().to_string();
                first.get_or_insert_with(|| id.clone());
                previous = Some(id);
            }
            run(&mut s, "sketch.line", json!({"points":[format!("{}.end",previous.unwrap()),format!("{}.start",first.unwrap())],"connect":false}));
            assert_eq!(profiles(&s).len(), 1, "the synthetic outline is a connected closed profile");
            run(&mut s, "sketch.finish", json!({}));
            s
        };
        let [p0, p1, p2, p3] = points;
        let mut original = build(vec![Seg2::Cubic { p0, p1, p2, p3 }]);
        assert!(original.execute("solid.extrude", &json!({"distance":"0.75 in","operation":"new","exact_regions":true})).is_err());
        let segments = solidcraft_geom::cubic_cleanup_corners(points, 12.0 * scale / 500.0, 2e-4, &[], solidcraft_geom::TextCorner::Pointed)
            .expect("bounded corner");
        let mut repaired = build(segments);
        run(&mut repaired, "solid.extrude", json!({"distance":"0.75 in","operation":"new","exact_regions":true}));
        let m = run(&mut repaired, "inspect.measure", json!({}));
        assert_eq!(m["bodies"].as_array().unwrap().len(), 1);
        assert_eq!(m["bodies"][0]["closed"], true);
        assert!(m["bodies"][0]["volume_mm3"].as_f64().unwrap() > 0.0);
    }
}

/// Two letters of `text-tight-curves.otf`, whose capitals are 700 units high. In units of the
/// font, by Green's theorem over the outlines it was drawn with, J is 124586 and M 265221.75 in
/// area; both have curves with a radius below the smallest the kernel promises to take.
const TIGHT_J: f64 = 124_586.0;
const TIGHT_M: f64 = 265_221.75;

fn tight_font() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/text-tight-curves.otf")
}

/// The volume of `area` font units, `height` mm high and 3 mm deep.
fn tight_volume(area: f64, height: f64) -> f64 {
    area * (height / 700.0).det_powi(2) * 3.0
}

/// Each body's faces and volume, largest first.
fn faces_and_volumes(s: &Session) -> Vec<(usize, f64)> {
    let mut out: Vec<_> = s.model.state().bodies.iter().map(|b| (b.body.face_count(), solidcraft_kernel::measure(&b.body).unwrap().volume)).collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out
}

/// The kernel takes these letters as the font draws them, tight curves and all, so they get no
/// corner: a side face for each of J's six segments, one for each of M's thirteen, and two caps.
/// At 5 mm, the default height, a corner on J would be too small for the sketch to keep.
#[test]
fn a_letter_the_kernel_takes_as_drawn_gets_no_corners() {
    for (letter, height, area, faces) in [("J", 5.0, TIGHT_J, 8), ("M", 19.05, TIGHT_M, 15)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.text", json!({"text": letter, "at": [0, 0], "height": height, "font": tight_font()}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 3, "operation": "new"}));
        let got = faces_and_volumes(&s);
        assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), [faces], "{letter} {height}");
        let want = tight_volume(area, height);
        assert!((got[0].1 - want).abs() < 1e-6 * want, "{letter} {height}: {} (want {want})", got[0].1);
    }
}

/// At 3 and 5 mm the kernel refuses M as drawn. The diagonal dips past the foot of the letter and
/// hooks back across the foot's own line, with its tightest spot past the crossing: a corner
/// there leaves the crossing in, so the cut has to start before it. The letter is one body.
#[test]
fn a_letter_with_a_hook_past_its_foot_extrudes_as_one_body() {
    for height in [3.0, 5.0] {
        let mut s = new_sketch();
        run(&mut s, "sketch.text", json!({"text": "M", "at": [0, 0], "height": height, "font": tight_font()}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 3, "operation": "new"}));
        let got = faces_and_volumes(&s);
        assert_eq!(got.len(), 1, "{height}: {got:?}");
        // the corners stay within a five-hundredth of the height of a few short stretches
        let want = tight_volume(TIGHT_M, height);
        assert!((got[0].1 - want).abs() < 1e-3 * want, "{height}: {got:?} (want {want})");
    }
}

/// `text-tight-curves-0.69.0.sc` was saved by SolidCraft 0.69.0 from a 5 mm J and a 19.05 mm M of
/// `text-tight-curves.otf`, extruded 3 mm. Its saved bodies are left out here and its text is
/// pointed at the font, so the sketch and the bodies are made again: they come out as 0.69.0 made
/// them, with the same faces.
#[test]
fn letters_saved_by_0_69_0_with_tight_curves_open_with_the_same_faces() {
    let s = reopened_with_font("text-tight-curves-0.69.0.sc", "/tmp/sc-fonts/tight.otf", 2, &tight_font());
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));
    let got = faces_and_volumes(&s);
    assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), [15, 8], "{got:?}");
    for ((_, volume), want) in got.iter().zip([tight_volume(TIGHT_M, 19.05), tight_volume(TIGHT_J, 5.0)]) {
        assert!((volume - want).abs() < 1e-6 * want, "{volume} (want {want})");
    }
}

/// The saved design `name`, opened without its saved bodies and with its `count` texts pointed
/// from the font file `from` at `font`, so its sketches and bodies are made again.
fn reopened_with_font(name: &str, from: &str, count: usize, font: &std::path::Path) -> Session {
    use std::io::{Read as _, Write as _};
    let saved = std::fs::read(tight_font().with_file_name(name)).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        if name.starts_with("cache/") {
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "document.json" {
            let text = String::from_utf8(data).unwrap();
            let from = json!(from).to_string();
            assert_eq!(text.matches(&from).count(), count);
            data = text.replace(&from, &json!(font).to_string()).into_bytes();
        }
        zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();
    let path = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-{}-{name}", std::process::id()));
    std::fs::write(&path, out.into_inner()).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let _ = std::fs::remove_file(&path);
    s
}

/// Two letters of `text-turned-curves.otf`, whose capitals are 720 units high, by Green's theorem
/// over the outlines they were drawn with: A is one arch, and B an arch of 155649.6 with a loose
/// bar of 59.31 by 60.6 beside its top.
const TURNED_A: f64 = 177_408.0;
const TURNED_B: f64 = 155_649.6 + 59.31 * 60.6;

fn turned_font() -> std::path::PathBuf {
    tight_font().with_file_name("text-turned-curves.otf")
}

/// The volume of `area` units of `text-turned-curves.otf`, `height` mm high and 3 mm deep.
fn turned_volume(area: f64, height: f64) -> f64 {
    area * (height / 720.0).det_powi(2) * 3.0
}

/// A letter's direction has no part in whether it extrudes (#39242). The smallest radius the kernel
/// takes grows with a curve's box along the world's axes: A's curve passes upright and failed
/// turned, or on a slanted sketch plane. B got its corner upright only.
#[test]
fn a_letter_with_a_tight_curve_extrudes_whatever_way_it_faces() {
    // a plane whose normal leans the same way from all three axes
    let (a, b, c) = (0.5_f64.sqrt(), 1.0 / 6.0_f64.sqrt(), 2.0 / 6.0_f64.sqrt());
    let slanted = json!({"origin": [0, 0, 0], "x_dir": [a, -a, 0.0], "y_dir": [b, b, -c]});
    for (letter, area, bodies) in [("A", TURNED_A, 1), ("B", TURNED_B, 2)] {
        for (plane, angles) in [(json!("XY"), &[0, 5, 15, 30, 45, 60, 75, 90, 135, 200][..]), (slanted.clone(), &[0, 20, 45, 90][..])] {
            for angle in angles {
                let mut s = Session::default();
                run(&mut s, "sketch.create", json!({"plane": plane}));
                run(&mut s, "sketch.text", json!({"text": letter, "at": [0, 0], "height": 12, "angle": angle, "font": turned_font()}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"distance": 3, "operation": "new"}));
                let got = faces_and_volumes(&s);
                assert_eq!(got.len(), bodies, "{letter} at {angle} on {plane}: {got:?}");
                let (volume, want) = (got.iter().map(|g| g.1).sum::<f64>(), turned_volume(area, 12.0));
                assert!((volume - want).abs() < 1e-3 * want, "{letter} at {angle} on {plane}: {volume} (want {want})");
            }
        }
    }
}

/// J and M are taken as drawn whatever way they face: no corner, and every face the font gives them.
#[test]
fn a_letter_taken_as_drawn_keeps_its_faces_when_it_is_turned() {
    for (letter, height, area, faces) in [("J", 5.0, TIGHT_J, 8), ("M", 19.05, TIGHT_M, 15)] {
        for angle in [15, 45, 100] {
            let mut s = new_sketch();
            run(&mut s, "sketch.text", json!({"text": letter, "at": [0, 0], "height": height, "angle": angle, "font": tight_font()}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 3, "operation": "new"}));
            let got = faces_and_volumes(&s);
            assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), [faces], "{letter} at {angle}");
            let want = tight_volume(area, height);
            assert!((got[0].1 - want).abs() < 1e-6 * want, "{letter} at {angle}: {} (want {want})", got[0].1);
        }
    }
}

/// `text-turned-curves-0.71.0.sc` was saved by SolidCraft 0.71.0: 12 mm letters of
/// `text-turned-curves.otf`, extruded 3 mm. A stands upright and built; an A and a B at 45 degrees
/// were refused. All of them build now.
#[test]
fn turned_letters_0_71_0_refused_build_when_the_design_is_opened() {
    let s = reopened_with_font("text-turned-curves-0.71.0.sc", "/tmp/sc-fonts/turned.otf", 3, &turned_font());
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));
    let got = faces_and_volumes(&s);
    assert_eq!(got.len(), 4, "{got:?}");
    let (volume, want) = (got.iter().map(|g| g.1).sum::<f64>(), turned_volume(2.0 * TURNED_A + TURNED_B, 12.0));
    assert!((volume - want).abs() < 1e-3 * want, "{volume} (want {want})");
}

#[test]
fn text_makes_profiles_that_extrude_and_edit() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.text", json!({"text": "SO", "at": [0, 0], "height": 10}));
    let link = r["link"].as_str().unwrap().to_string();
    let a = profiles(&s);
    // S (one region) + O (ring = outer with a hole, plus the counter as its own region).
    assert!(a.len() >= 2, "{a:?}");
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(si["dof"], 0);
    // Edit the text: the outlines change, the link stays.
    let r2 = run(&mut s, "sketch.edit_text", json!({"link": link, "text": "I", "height": 20}));
    assert_eq!(r2["link"], json!(link));
    let a = profiles(&s);
    assert_eq!(a.len(), 1, "{a:?}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let v = m["total"]["volume_mm3"].as_f64().unwrap();
    // An "I" 20 mm tall is a bar a couple of mm wide.
    assert!(v > 40.0 && v < 200.0, "{v}");
    assert!(s.execute("sketch.text", &json!({"text": "", "at": [0, 0]})).is_err());
}

/// Volumes (mm³) of the bodies in the design, smallest first.
fn body_volumes(s: &mut Session) -> Vec<f64> {
    let m = run(s, "inspect.measure", json!({}));
    let mut v: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    v.sort_by(f64::total_cmp);
    v
}

#[test]
fn text_extrudes_with_its_counters_and_beside_other_curves() {
    // Letter areas in mm² at a capital height of 10 mm, summed from the Liberation Sans contours (shoelace
    // formula, quadratic pieces flattened finely), each outer contour minus its counters:
    //   A 39.2159 - 9.0647   B 68.9283 - 12.9336 - 16.6277   8 56.8394 - 10.6451 - 13.7347   I 13.5557
    // Extruded 2 mm, so the volumes are twice that. Faceted walls: within 0.02 mm³.
    let near = |got: &[f64], want: &[f64]| {
        assert_eq!(got.len(), want.len(), "{got:?} against {want:?}");
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.02), "{got:?} against {want:?}");
    };
    // Letters with counters, alone: a letter is one body with its counters as holes. (A counter used to be
    // extruded as a body of its own, or the extrude failed with "profile has no area".)
    for (text, want) in
        [("AB", vec![2.0 * (39.2159 - 9.0647), 2.0 * (68.9283 - 12.9336 - 16.6277)]), ("8", vec![2.0 * (56.8394 - 10.6451 - 13.7347)])]
    {
        let mut s = new_sketch();
        run(&mut s, "sketch.text", json!({"text": text, "at": [0, 0], "height": 10}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 2}));
        near(&body_volumes(&mut s), &want);
    }
    // Text beside a drawn rectangle is extruded with it (it used to be left out): the 30 x 20 x 2 plate and an "I".
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
    run(&mut s, "sketch.text", json!({"text": "I", "at": [40, 0], "height": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2}));
    near(&body_volumes(&mut s), &[2.0 * 13.5557, 1200.0]);
    // A counter can still be picked on its own, by a point inside it: the inner contour of an O, 47.4584 mm².
    let mut s = new_sketch();
    run(&mut s, "sketch.text", json!({"text": "O", "at": [0, 0], "height": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "profiles": [{"point": [5.65, 5.0]}]}));
    near(&body_volumes(&mut s), &[2.0 * 47.4584]);
}

/// Deleting one line of a letter breaks the text into plain curves, and a feature that took every
/// profile no longer fills the letter's hole (an O becomes a disc): it takes the default pick
/// instead, which leaves a loop inside another open whatever drew it.
#[test]
fn deleting_part_of_a_text_keeps_its_letters_holes_in_an_extrude() {
    // A text is drawn as one body per letter; the O carries its hole as a counter. Deleting one
    // line of the H makes the text plain curves; the O must keep its hole, so its volume is its
    // hole-out area times 3 mm, not a solid disc of its full outer area.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.text", json!({"text": "HOLE", "at": [0, 0], "height": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 3}));
    let before = body_volumes(&mut s);
    assert_eq!(before.len(), 4, "one body per letter: {before:?}");

    // Reopen the text's sketch, delete one line of the H, and finish: the O keeps its hole.
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    let line = {
        let sk = sketch(&s);
        let h = sk.links.iter().find(|l| matches!(&l.source, solidcraft_sketch::LinkSource::Text { .. })).map(|l| l.id.clone()).unwrap();
        sk.curves[sk.link_curves(&h)[0]].id.clone()
    };
    run(&mut s, "sketch.delete", json!({"entities": [line]}));
    run(&mut s, "sketch.finish", json!({}));
    let after = body_volumes(&mut s);
    // The O (outer 83.3133 mm², hole 47.4584 mm², at capital height 10) keeps its hole: its body
    // is the hole-out area x 3, not the solid disc it would be if every profile filled the hole.
    let o = (83.3133 - 47.4584) * 3.0;
    assert!(after.iter().any(|v| (v - o).abs() < 0.02), "the O keeps its hole: {after:?}");
}

#[test]
fn text_embossed_or_debossed_leaves_its_counters_alone() {
    // A 40 x 30 x 5 plate (6000 mm³) with 10 mm tall text raised from, or cut 1 mm into, its top. Only the letters
    // change the volume, by their area in mm² (see above) x 1 mm; the counters of the O and of A and B stay as
    // they are. (Emboss and deboss used to fail with "boolean Cut: no result" or "boolean Union: no result",
    // because each counter was a tool body of its own, filling the hole of its letter.)
    let (o, ab) = (83.3133 - 47.4584, (39.2159 - 9.0647) + (68.9283 - 12.9336 - 16.6277));
    for (text, mode, change) in [("O", "deboss", -o), ("O", "emboss", o), ("AB", "deboss", -ab)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "body_name": "Plate"}));
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Lid"}));
        run(&mut s, "sketch.create", json!({"plane": "Lid", "name": "Text"}));
        run(&mut s, "sketch.text", json!({"text": text, "at": [10, 10], "height": 10}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.emboss", json!({"sketch": "Text", "depth": 1, "mode": mode}));
        let v = body_volumes(&mut s);
        assert!(v.len() == 1 && (v[0] - (6000.0 + change)).abs() < 0.02, "{text} {mode}: {v:?} against {}", 6000.0 + change);
    }
}

#[test]
fn text_takes_a_font_and_edit_text_keeps_or_changes_it() {
    // The repository's second font is BIZ UDPGothic. Its "I" is a polygon of two 606 x 145 bars and a 188 x 1369
    // stem in font units, with a capital height of 1567 units, so at 10 mm its area is
    // (2 x 606 x 145 + 188 x 1369) x (10 / 1567)^2 = 17.6385 mm². The built-in Liberation Sans "I" is 13.5557 mm².
    let font = concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf");
    let near = |s: &Session, want: f64| {
        let a = profiles(s);
        assert!(a.len() == 1 && (a[0] - want).abs() < 1e-3, "{a:?} against {want}");
    };
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.text", json!({"text": "I", "at": [0, 0], "height": 10}));
    near(&s, 13.5557);
    let link = r["link"].as_str().unwrap().to_string();
    // A font by file path changes the outlines; the same edit with the built-in family's name changes them back.
    run(&mut s, "sketch.edit_text", json!({"link": link, "font": font}));
    near(&s, 17.6385);
    run(&mut s, "sketch.edit_text", json!({"link": link, "font": "Liberation Sans"}));
    near(&s, 13.5557);
    run(&mut s, "sketch.edit_text", json!({"link": link, "font": font}));
    // An edit that does not name a font keeps it (the height scales the area by 4), and an empty name is the built-in font.
    run(&mut s, "sketch.edit_text", json!({"link": link, "height": 20}));
    near(&s, 4.0 * 17.6385);
    run(&mut s, "sketch.edit_text", json!({"link": link, "font": ""}));
    near(&s, 4.0 * 13.5557);
    run(&mut s, "sketch.edit_text", json!({"link": link, "font": font}));
    // The font is kept in the design: after saving and reopening, the text is still in it.
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let source = reopened.doc.sketch(s.active_sketch.unwrap()).unwrap().link(&link).unwrap().source.clone();
    assert!(matches!(&source, solidcraft_sketch::LinkSource::Text { font: Some(f), .. } if f == font), "{source:?}");
    // A new text takes the font too. Unknown fonts and values that are not names are errors.
    let mut s = new_sketch();
    run(&mut s, "sketch.text", json!({"text": "I", "at": [0, 0], "height": 10, "font": font}));
    near(&s, 17.6385);
    let e = s.execute("sketch.text", &json!({"text": "I", "at": [0, 0], "font": "No Such Family 12345"})).unwrap_err().to_string();
    assert!(e.contains("unknown font `No Such Family 12345`"), "{e}");
    assert!(s.execute("sketch.text", &json!({"text": "I", "at": [0, 0], "font": 12})).is_err());
    assert!(s.execute("sketch.text", &json!({"text": "I", "at": [0, 0], "font": "C:/no/such/dir/font.ttf"})).is_err());
    near(&s, 17.6385);
}

#[test]
fn a_relative_font_path_is_read_from_the_design_folder_not_the_working_folder() {
    // The repository's BIZ UDPGothic "I" is 17.6385 mm² at 10 mm; the built-in "I" is 13.5557 mm² (see the font test above).
    let source = concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf");
    let dir = std::env::temp_dir().join(format!("solidcraft-text-font-folder-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("fonts")).unwrap();
    std::fs::copy(source, dir.join("fonts/Bold.ttf")).unwrap();
    let design = dir.join("text.json").to_string_lossy().into_owned();
    let near = |s: &Session, id: u64, want: f64| {
        let a: Vec<f64> = s.model.state().sketch(id).unwrap().profiles.iter().map(|p| p.area).collect();
        assert!(a.len() == 1 && (a[0] - want).abs() < 1e-3, "{a:?} against {want}");
    };
    // The test's working folder has no `fonts/Bold.ttf`: the path can only be found from the design's folder.
    let mut s = Session::default();
    run(&mut s, "file.save_as", json!({"path": design}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let id = s.active_sketch.unwrap();
    run(&mut s, "sketch.text", json!({"text": "I", "at": [0, 0], "height": 10, "font": "fonts/Bold.ttf"}));
    near(&s, id, 17.6385);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "file.save", json!({"path": design, "cache": false}));
    // A `.json` design is saved as plain JSON (a `.sc` one is a container), so the text can be read. The file keeps the path as it was typed, so the folder with its fonts moves as one.
    let saved = std::fs::read_to_string(&design).unwrap();
    assert!(saved.contains("\"fonts/Bold.ttf\""), "{saved}");
    // Opened again, from wherever the program runs, the text is still set in that font.
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": design}));
    near(&reopened, id, 17.6385);
    let source = reopened.doc.sketch(id).unwrap().links.iter().find_map(|l| match &l.source {
        LinkSource::Text { font, .. } => font.clone(),
        _ => None,
    });
    assert!(source.is_some_and(|f| std::path::Path::new(&f).is_absolute() && f.ends_with("Bold.ttf")));
    // Reopen the same design in a folder without the font. Its saved geometry was generated
    // in BIZ UDPGothic and still has the area of that face.
    let bare = dir.join("bare");
    let copied = std::fs::create_dir_all(&bare).and_then(|()| std::fs::copy(&design, bare.join("text.json")));
    assert!(copied.is_ok());
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": bare.join("text.json").to_string_lossy()}));
    near(&again, id, 17.6385);
    assert!(again.model.results.iter().filter_map(|r| r.warning.as_deref()).any(|warning| warning.contains("kept saved outlines")));

    // Explicitly selecting the built-in font is an edit and regenerates its different outline.
    let link = again.doc.sketch(id).unwrap().links[0].id.clone();
    run(&mut again, "sketch.edit", json!({"sketch": id}));
    run(&mut again, "sketch.edit_text", json!({"link": link, "font": ""}));
    near(&again, id, 13.5557);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn blend_curve_joins_tangentially() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 10], [20, 20]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.blend_curve", json!({"a": format!("{a}.end"), "b": format!("{b}.start")}));
    assert_eq!(r["sketch"]["solved"], true, "{r}");
    let sp = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    let pts: Vec<Vec2> = sk.curves[sk.curve_index(&sp).unwrap()].kind.point_ids().iter().map(|i| sk.point(*i).unwrap()).collect();
    // Leaves along +x, arrives going +y (control polygon end legs).
    let d0 = (pts[1] - pts[0]).normalized().unwrap();
    let d1 = (pts[3] - pts[2]).normalized().unwrap();
    assert!(d0.y.abs() < 1e-6 && d0.x > 0.0, "{d0:?}");
    assert!(d1.x.abs() < 1e-6 && d1.y > 0.0, "{d1:?}");
}

#[test]
fn centerline_is_left_out_of_profiles() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    let l = ids(&r["curves"]);
    let m = ids(&run(&mut s, "sketch.line", json!({"points": [[5, -5], [5, 15]]}))["curves"])[0].clone();
    assert_eq!(profiles(&s).len(), 2);
    run(&mut s, "sketch.centerline", json!({"curves": [m]}));
    assert_eq!(profiles(&s).len(), 1);
    assert!(s.execute("sketch.centerline", &json!({"curves": ["nope"]})).is_err());
    let _ = l;
}

// A 10 x 20 rectangle whose fourth side is a centerline or a construction line is a profile for
// every feature (#3905): extruded 5 it has 1,000 mm³, and turned about that side, or about the
// origin axis it lies on, it is a cylinder sector, V = π r² h × 150/360.
#[test]
fn a_centerline_side_closes_a_profile_for_extrude_and_revolve() {
    for line_type in ["sketch.centerline", "sketch.construction"] {
        for qualified in [false, true] {
            let mut s = new_sketch();
            let sketch_id = s.active_sketch.unwrap();
            let outline = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 20], [0, 20]], "closed": true}));
            let axis = ids(&outline["curves"])[3].clone();
            run(&mut s, line_type, json!({"curves": [axis], "value": true}));
            assert_eq!(profiles(&s), [200.0]);
            run(&mut s, "sketch.finish", json!({}));
            let sector = std::f64::consts::PI * 10.0 * 10.0 * 20.0 * 150.0 / 360.0;
            let axis_param = if qualified { json!({"sketch": sketch_id, "curve": axis}) } else { json!(axis) };
            for (command, params, expected) in [
                ("solid.extrude", json!({"sketch": sketch_id, "distance": 5}), 1000.0),
                ("solid.revolve", json!({"sketch": sketch_id, "axis": "y", "angle": "150 deg"}), sector),
                ("solid.revolve", json!({"sketch": sketch_id, "axis": axis_param, "angle": "150 deg"}), sector),
            ] {
                run(&mut s, command, params);
                let measured = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
                assert!((measured - expected).abs() < expected * 1e-6, "{line_type}, {command}: {measured} != {expected}");
                run(&mut s, "edit.undo", json!({}));
            }
            // The line stays what it was drawn as.
            let line = s.model.state().sketch(sketch_id).unwrap().sketch.curves.iter().find(|c| c.id == axis).cloned().unwrap();
            assert!(line.centerline || line.construction, "{line_type}");
        }
    }
}

// A stepped half section that the Revolve's axis closes, with another construction line joining
// loose ends as well: across a second open outline, or an arc beside the axis. The Revolve turns
// the half section alone, as before such lines could close a profile:
// V = π (20² × 5 + 10² × 10) = 9424.778, and π (27.43² × 3.68 + 11.46² × 6.85) = 11524.843.
#[test]
fn revolve_leaves_an_outline_that_another_construction_line_closes() {
    let shaft = json!([[0, 0], [20, 0], [20, 5], [10, 5], [10, 15], [0, 15]]);
    let narrow = json!([[0, 0], [27.43, 0], [27.43, 3.68], [11.46, 3.68], [11.46, 10.53], [0, 10.53]]);
    let second = |x: f64, to: f64, h: f64| Some(json!([[x, 0], [to, 0], [to, h], [x, h]]));
    for (section, top, other, expected) in
        [(&shaft, 15.0, second(30.0, 40.0, 8.0), 9424.778), (&shaft, 15.0, None, 9424.778), (&narrow, 10.53, second(40.0, 48.0, 6.0), 11524.843)]
    {
        let mut s = new_sketch();
        let sketch_id = s.active_sketch.unwrap();
        run(&mut s, "sketch.line", json!({"points": section}));
        let axis = ids(&run(&mut s, "sketch.line", json!({"points": [[0, top], [0, 0]]}))["curves"])[0].clone();
        let helper = match &other {
            Some(outline) => {
                run(&mut s, "sketch.line", json!({"points": outline}));
                run(&mut s, "sketch.line", json!({"points": [outline[3], outline[0]]}))
            }
            None => run(&mut s, "sketch.arc.three_point", json!({"start": [0, 0], "through": [-4, 7], "end": [0, top]})),
        };
        let helper = ids(&helper["curves"])[0].clone();
        run(&mut s, "sketch.construction", json!({"curves": [axis, helper], "value": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": sketch_id, "axis": axis}));
        let measured = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!((measured - expected).abs() < 2e-3, "{other:?}: {measured} != {expected}");
    }
}

#[test]
fn free_form_profiles_extrude_exactly() {
    let pi = std::f64::consts::PI;
    let vol = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    // Ellipse a = 10, b = 4: π a b h.
    let mut s = new_sketch();
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 4}));
    let a = profiles(&s)[0];
    assert!((a - pi * 40.0).abs() < 1e-9, "{a}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    let v = vol(&mut s);
    assert!((v - pi * 40.0 * 5.0).abs() / (pi * 200.0) < 2e-4, "{v}");
    // An exact ellipse: its side's area is h times the perimeter, 4a E(e), e² = 1 − b²/a²
    // (by the Gauss–Kummer series, P = 46.026225), and only the top and bottom are planes.
    let m = run(&mut s, "inspect.measure", json!({}));
    let area = m["bodies"][0]["area_mm2"].as_f64().unwrap_or(f64::NAN);
    assert!((area - (2.0 * pi * 40.0 + 5.0 * 46.026_225_191_329_7)).abs() < 1e-4, "{area} ({m})");
    assert_eq!(m["bodies"][0]["face_types"]["plane"], 2, "{m}");
    // A region closed by a fit spline and a line.
    let mut s = new_sketch();
    let sp = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 8], [20, 0]]}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{sp}.end"), format!("{sp}.start")]}));
    let a = profiles(&s)[0];
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2}));
    let v = vol(&mut s);
    assert!((v - a * 2.0).abs() / (a * 2.0) < 2e-4, "{v} vs {}", a * 2.0);
    // Exact: the spline's side is curved, the planes are the top, the bottom and the line's side.
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["face_types"]["plane"], 3, "{m}");
}

#[test]
fn degree_five_and_cut_free_form_profiles_extrude_exactly() {
    let vol = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    // A degree-5 control spline closed by a line: one B-spline side face.
    let mut s = new_sketch();
    let sp =
        ids(&run(&mut s, "sketch.spline.control_point_5", json!({"points": [[0, 0], [4, 10], [10, 12], [16, 12], [22, 10], [26, 0]]}))["curves"])[0]
            .clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{sp}.end"), format!("{sp}.start")]}));
    let a = profiles(&s)[0];
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 3}));
    let v = vol(&mut s);
    assert!((v - a * 3.0).abs() / (a * 3.0) < 2e-4, "{v} vs {}", a * 3.0);
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["faces"], 4, "{m}");
    // A fit spline arch cut by a line: both sides extrude with exact curved faces.
    let mut s = new_sketch();
    let sp = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [6, 9], [14, 9], [20, 0]]}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{sp}.end"), format!("{sp}.start")]}));
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 20]]}));
    let areas = profiles(&s);
    assert_eq!(areas.len(), 2, "{areas:?}");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2, "profiles": [0]}));
    let v = vol(&mut s);
    assert!((v - areas[0] * 2.0).abs() / (areas[0] * 2.0) < 2e-4, "{v} vs {}", areas[0] * 2.0);
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!(m["bodies"][0]["faces"].as_u64().unwrap() <= 7, "no polyline facets: {m}");
}

#[test]
fn trim_and_break_free_form_curves_exactly() {
    let pi = std::f64::consts::PI;
    let mut s = new_sketch();
    // An ellipse cut by a line through its centre: trimming the lower half leaves the upper
    // half, which closes with the line into half the ellipse.
    let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 4}))["curves"])[0].clone();
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[-15, 0], [15, 0]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.trim", json!({"curve": e, "at": [0, -4]}));
    assert!(!r["result"]["pieces"].as_array().unwrap().is_empty(), "{r}");
    let a = profiles(&s);
    assert_eq!(a.len(), 1, "{a:?}");
    assert!((a[0] - pi * 20.0).abs() < 1e-6, "{a:?}");
    let _ = l;
    // A fit spline broken where a line crosses it: two pieces that still trace the curve.
    let mut s = new_sketch();
    let sp = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 10], [20, 0], [30, 5]]}))["curves"])[0].clone();
    let before = sketch(&s).polyline(sketch(&s).curve_index(&sp).unwrap());
    run(&mut s, "sketch.line", json!({"points": [[15, -10], [15, 20]]}));
    let r = run(&mut s, "sketch.break", json!({"curve": sp, "at": [15, 5]}));
    let pieces = ids(&r["curves"]);
    assert_eq!(pieces.len(), 2, "one crossing splits the spline into two pieces: {r}");
    let sk = sketch(&s);
    // Every original sample lies on one of the pieces.
    let polys: Vec<Vec<Vec2>> = pieces.iter().map(|id| sk.polyline(sk.curve_index(id).unwrap())).collect();
    for q in before.iter().step_by(5) {
        let d = polys
            .iter()
            .flat_map(|p| {
                p.windows(2).map(|w| {
                    let (a, b) = (w[0], w[1]);
                    let t = ((*q - a).dot(b - a) / (b - a).len2()).clamp(0.0, 1.0);
                    q.dist(a + (b - a) * t)
                })
            })
            .fold(f64::INFINITY, f64::min);
        assert!(d < 0.05, "{q:?} {d}");
    }
}

#[test]
fn ellipse_radii_dimensions() {
    let mut s = new_sketch();
    let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 4}))["curves"])[0].clone();
    run(&mut s, "sketch.dimension", json!({"entities": [e], "type": "major", "value": 12}));
    run(&mut s, "sketch.dimension", json!({"entities": [e], "value": 5}));
    let a = profiles(&s)[0];
    assert!((a - std::f64::consts::PI * 60.0).abs() < 1e-6, "{a}");
}

/// A circle given a `radius` and a `diameter` that name different sizes is refused: the radius used
/// to win and the diameter was dropped without a word. Two that agree are one circle.
#[test]
fn a_circle_given_a_radius_and_a_diameter_that_disagree_is_refused() {
    let mut s = new_sketch();
    for (cmd, shape) in [("sketch.circle.center", json!({"center": [0, 0]})), ("sketch.polygon.inscribed", json!({"center": [0, 0], "sides": 6}))] {
        let with = |radius: Value, diameter: Value| {
            let mut p = shape.clone();
            p["radius"] = radius;
            p["diameter"] = diameter;
            p
        };
        let err = s.execute(cmd, &with(json!(5), json!(20))).unwrap_err().to_string();
        assert!(err.contains("`radius` 5 is a diameter of 10") && err.contains("`diameter` 20"), "{cmd}: {err}");
        assert!(profiles(&s).is_empty(), "{cmd}: nothing was drawn");
    }
    let err = s.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": "5 mm", "diameter": "20 mm"})).unwrap_err().to_string();
    assert!(err.contains("diameter of 10") && err.contains("`diameter` 20"), "{err}");
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "diameter": 10}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": "5 mm", "diameter": "10 mm"}));
    assert_eq!(profiles(&s).len(), 2);
    // A diameter rounded to everyday precision agrees: radius 5 with 10.0001 (a number, and an
    // expression) draws; one 0.1 % off (10.01) is refused.
    run(&mut s, "sketch.circle.center", json!({"center": [80, 0], "radius": 5, "diameter": 10.0001}));
    run(&mut s, "sketch.circle.center", json!({"center": [120, 0], "radius": "5 mm", "diameter": "10.0001 mm"}));
    assert_eq!(profiles(&s).len(), 4);
    let err = s.execute("sketch.circle.center", &json!({"center": [160, 0], "radius": 5, "diameter": 10.01})).unwrap_err().to_string();
    assert!(err.contains("`diameter` 10.01"), "{err}");
}

/// A centre-point arc given a `sweep` ended where the sweep says and dropped an `end` that lies
/// elsewhere, or a `clockwise` against the sweep's sign, without a word. They are refused now; an
/// `end` on the sweep's ray, a negative sweep with `clockwise`, and either one alone still draw.
#[test]
fn an_arc_whose_end_or_direction_disagrees_with_its_sweep_is_refused() {
    let mut s = new_sketch();
    let arc = json!({"center": [0, 0], "start": [10, 0]});
    let with = |extra: Value| {
        let mut p = arc.clone();
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        p
    };
    let err = s.execute("sketch.arc.center_point", &with(json!({"end": [0, 10], "sweep": 180}))).unwrap_err().to_string();
    assert!(err.contains("`sweep` 180") && err.contains("`end` [0, 10]"), "{err}");
    let err = s.execute("sketch.arc.center_point", &with(json!({"sweep": 90, "clockwise": true}))).unwrap_err().to_string();
    assert!(err.contains("`clockwise`") && err.contains("`sweep` 90"), "{err}");
    // An end on the centre names no direction, so it cannot agree with the sweep's (also one a hair off it).
    for end in [json!([0, 0]), json!([1e-10, 0])] {
        let err = s.execute("sketch.arc.center_point", &with(json!({"end": end, "sweep": 90}))).unwrap_err().to_string();
        assert!(err.contains("is at the centre") && err.contains("names no direction"), "{err}");
    }
    assert!(sketch(&s).curves.is_empty(), "nothing was drawn");
    for extra in [
        json!({"end": [0, 20], "sweep": 90}),
        json!({"end": [0, -3], "sweep": -90, "clockwise": true}),
        json!({"sweep": 90}),
        json!({"end": [0, 10]}),
        // `clockwise: false` beside a negative sweep is accepted (the sweep decides).
        json!({"sweep": -90, "clockwise": false}),
    ] {
        run(&mut s, "sketch.arc.center_point", with(extra));
    }
    assert_eq!(sketch(&s).curves.len(), 5);
    // An end rounded to everyday precision agrees with the sweep: radius 10, sweep 30 ends at
    // (8.660254, 5), and [8.6603, 5] and [8.66, 5] draw; an end 0.01 rad off its ray does not.
    let mut s = new_sketch();
    let ten = json!({"center": [0, 0], "start": [10, 0], "sweep": 30});
    for end in [json!([8.6603, 5]), json!([8.66, 5]), json!([17.3, 10])] {
        let mut p = ten.clone();
        p["end"] = end;
        run(&mut s, "sketch.arc.center_point", p);
    }
    assert_eq!(sketch(&s).curves.len(), 3);
    let mut p = ten.clone();
    p["end"] = json!([8.6, 5.1]);
    let err = s.execute("sketch.arc.center_point", &p).unwrap_err().to_string();
    assert!(err.contains("`sweep` 30"), "{err}");
    assert_eq!(sketch(&s).curves.len(), 3, "nothing more was drawn");
}

/// A `minor` point and a `minor_radius` that name different ellipses are refused: the radius used to
/// win and the point was dropped without a word. Two that agree are the same ellipse.
#[test]
fn an_ellipse_given_a_minor_point_and_a_minor_radius_that_disagree_is_refused() {
    let mut s = new_sketch();
    let err = s.execute("sketch.ellipse", &json!({"center": [0, 0], "major": [10, 0], "minor": [0, 3], "minor_radius": 4})).unwrap_err().to_string();
    assert!(err.contains("`minor_radius` 4") && err.contains("minor radius 3"), "{err}");
    assert!(profiles(&s).is_empty(), "nothing was drawn");
    let err =
        s.execute("sketch.ellipse", &json!({"center": [0, 0], "major": [10, 0], "minor": [0, 3], "minor_radius": "4 mm"})).unwrap_err().to_string();
    assert!(err.contains("minor radius 3"), "{err}");
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor": [0, 4], "minor_radius": 4}));
    let a = profiles(&s)[0];
    assert!((a - std::f64::consts::PI * 40.0).abs() < 1e-6, "{a}");
    // A point given to four decimals agrees: [0, 4.0001] with minor_radius 4 draws; 0.1 % off
    // ([0, 4.01]) is refused.
    run(&mut s, "sketch.ellipse", json!({"center": [30, 0], "major": [40, 0], "minor": [30, 4.0001], "minor_radius": 4}));
    assert_eq!(profiles(&s).len(), 2);
    let err =
        s.execute("sketch.ellipse", &json!({"center": [60, 0], "major": [70, 0], "minor": [60, 4.01], "minor_radius": 4})).unwrap_err().to_string();
    assert!(err.contains("minor radius 4.01"), "{err}");
    // A point at the major end, where the radius cannot be read off it, is still checked against the
    // given radius: [9.999999999999, 1.788854381999832e-6] lies on the radius-4 ellipse (it drew
    // before the agreement check was added), [10, 1] does not.
    run(
        &mut s,
        "sketch.ellipse",
        json!({"center": [0, 80], "major": [10, 80], "minor": [9.999999999999, 80.000001788854381999832], "minor_radius": 4}),
    );
    assert_eq!(profiles(&s).len(), 3);
    let err =
        s.execute("sketch.ellipse", &json!({"center": [0, 120], "major": [10, 120], "minor": [10, 121], "minor_radius": 4})).unwrap_err().to_string();
    assert!(err.contains("disagree") && err.contains("at its end"), "{err}");
    assert_eq!(profiles(&s).len(), 3);
}

/// An ellipse comes with its major and minor axes as construction lines through its centre.
/// They add no freedom (the ellipse keeps 5 degrees), follow its size, and stay when the
/// ellipse is deleted, as a Center Rectangle's construction diagonals stay with its edges gone.
#[test]
fn an_ellipse_comes_with_its_axes_as_construction_lines() {
    let axes = |s: &Session| {
        let sk = sketch(s);
        let mut lengths: Vec<f64> = sk
            .curves
            .iter()
            .filter_map(|c| match c.kind {
                CurveKind::Line { a, b } if c.construction => Some(sk.point(a).unwrap().dist(sk.point(b).unwrap())),
                _ => None,
            })
            .collect();
        lengths.sort_by(f64::total_cmp);
        lengths
    };
    let mut s = new_sketch();
    let out = run(&mut s, "sketch.ellipse", json!({"center": [5, 3], "major": [25, 3], "minor_radius": 8}));
    let e = ids(&out["curves"])[0].clone();
    assert_eq!(out["created"]["curves"].as_array().map(Vec::len), Some(3), "{out}");
    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], json!(5));
    let lengths = axes(&s);
    assert!(lengths.len() == 2 && close(lengths[0], 16.0) && close(lengths[1], 40.0), "{lengths:?}");
    assert!(profiles(&s).len() == 1 && close(profiles(&s)[0], std::f64::consts::PI * 160.0), "{:?}", profiles(&s));
    // Dragging either axis moves the ellipse and its axes as one, sizes kept, as dragging a
    // Center Rectangle's diagonal moves the rectangle.
    let half_axes = |s: &Session| {
        let sk = sketch(s);
        let Some(CurveKind::Ellipse { c, m, r }) = sk.curves.iter().map(|x| x.kind.clone()).find(|k| matches!(k, CurveKind::Ellipse { .. })) else {
            panic!("the ellipse")
        };
        (sk.point(c).unwrap(), sk.point(c).unwrap().dist(sk.point(m).unwrap()), r)
    };
    let (centre, ..) = half_axes(&s);
    let (major, minor) = {
        let sk = sketch(&s);
        let mut lines: Vec<(f64, String)> = sk
            .curves
            .iter()
            .filter_map(|c| match c.kind {
                CurveKind::Line { a, b } => Some((sk.point(a).unwrap().dist(sk.point(b).unwrap()), c.id.clone())),
                _ => None,
            })
            .collect();
        lines.sort_by(|x, y| y.0.total_cmp(&x.0));
        (lines[0].1.clone(), lines[1].1.clone())
    };
    let mut moved = centre;
    for (line, by) in [(&major, Vec2::new(4.0, 6.0)), (&minor, Vec2::new(-3.0, 2.0))] {
        let from = moved + if *line == major { Vec2::new(-12.0, 0.0) } else { Vec2::new(0.0, 4.0) };
        run(&mut s, "sketch.drag", json!({"entity": line, "from": [from.x, from.y], "to": [from.x + by.x, from.y + by.y]}));
        run(&mut s, "sketch.drag_end", json!({}));
        moved += by;
        let (at, a, b) = half_axes(&s);
        assert!(at.dist(moved) < 1e-6 && close(a, 20.0) && close(b, 8.0), "dragging {line}: centre {at:?}, half-axes {a} {b}");
        let lengths = axes(&s);
        assert!(close(lengths[0], 16.0) && close(lengths[1], 40.0), "dragging {line}: {lengths:?}");
    }
    // Dragging the outline still sets the minor half-axis, the axes following it.
    run(&mut s, "sketch.drag", json!({"entity": &e, "from": [moved.x, moved.y + 8.0], "to": [moved.x, moved.y + 10.0]}));
    run(&mut s, "sketch.drag_end", json!({}));
    let (at, a, b) = half_axes(&s);
    assert!(at.dist(moved) < 1e-6 && close(a, 20.0) && close(b, 10.0), "dragging the outline: centre {at:?}, half-axes {a} {b}");
    let lengths = axes(&s);
    assert!(close(lengths[0], 20.0) && close(lengths[1], 40.0), "dragging the outline: {lengths:?}");
    // Sizing the ellipse resizes its axes, and they stay through its centre.
    run(&mut s, "sketch.dimension", json!({"entities": [&e], "type": "major", "value": 30}));
    run(&mut s, "sketch.dimension", json!({"entities": [&e], "type": "minor", "value": 10}));
    let lengths = axes(&s);
    assert!(close(lengths[0], 20.0) && close(lengths[1], 60.0), "{lengths:?}");
    assert!(close(profiles(&s)[0], std::f64::consts::PI * 300.0), "{:?}", profiles(&s));
    // A double-click on the ellipse or on either axis selects all three, as one on a Center
    // Rectangle's edge or diagonal selects its edges and both diagonals.
    let curves: Vec<String> = sketch(&s).curves.iter().map(|c| c.id.clone()).collect();
    for id in &curves {
        let mut chain = ids(&run(&mut s, "sketch.chain", json!({"curve": id}))["curves"]);
        chain.sort();
        assert_eq!(chain, curves, "double-click on {id}");
    }
    // Deleting it leaves the two axes, still construction and still perpendicular, and still
    // bisected by the centre, which stays as a Center Rectangle's centre does.
    run(&mut s, "sketch.delete", json!({"entities": [&e]}));
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), 2);
    assert!(sk.curves.iter().all(|c| c.construction && matches!(c.kind, CurveKind::Line { .. })));
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Perpendicular { .. })));
    let centres: Vec<usize> =
        sk.constraints.iter().filter_map(|c| if let ConstraintKind::Midpoint { p, .. } = c.kind { Some(p) } else { None }).collect();
    assert!(centres.len() == 2 && centres[0] == centres[1], "both axes keep their midpoint on the centre: {:?}", sk.constraints);
    // The same as a Center Rectangle whose edges are deleted: its diagonals stay.
    let mut s = new_sketch();
    let edges = ids(&run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [20, 10]}))["curves"]);
    assert_eq!(ids(&run(&mut s, "sketch.chain", json!({"curve": &edges[0]}))["curves"]).len(), 6);
    run(&mut s, "sketch.delete", json!({"entities": edges}));
    let sk = sketch(&s);
    assert!(sk.curves.len() == 2 && sk.curves.iter().all(|c| c.construction), "{:?}", sk.curves);
    // With axes: false (the Sketch preference off), the ellipse alone, as before its axes.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8, "axes": false}));
    let sk = sketch(&s);
    assert!(sk.curves.len() == 1 && sk.constraints.is_empty(), "{r}");
    assert_eq!(r["sketch"]["dof"], json!(5));
    let refused = s.execute("sketch.ellipse", &json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8, "axes": "false"}));
    assert!(refused.is_err_and(|e| e.to_string().contains("true or false")));
}

/// An ellipse with its axes, the minor one (or the major one) then deleted: the ids of the
/// ellipse and of the axis left.
fn ellipse_with_one_axis(s: &mut Session, keep_major: bool) -> (String, String) {
    let e = ids(&run(s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 8}))["curves"])[0].clone();
    let sk = sketch(s);
    let mut lines: Vec<(f64, String)> = sk
        .curves
        .iter()
        .filter_map(|c| match c.kind {
            CurveKind::Line { a, b } => Some((sk.point(a).unwrap().dist(sk.point(b).unwrap()), c.id.clone())),
            _ => None,
        })
        .collect();
    lines.sort_by(|x, y| y.0.total_cmp(&x.0));
    let (kept, gone) = if keep_major { (&lines[0].1, &lines[1].1) } else { (&lines[1].1, &lines[0].1) };
    run(s, "sketch.delete", json!({"entities": [gone]}));
    (e, kept.clone())
}

/// With one of its axes deleted, dragging the other still moves the ellipse with it, sizes kept.
#[test]
fn an_ellipse_s_remaining_axis_drags_it_along() {
    for (keep_major, from) in [(true, Vec2::new(-12.0, 0.0)), (false, Vec2::new(0.0, 4.0))] {
        let mut s = new_sketch();
        let (_, axis) = ellipse_with_one_axis(&mut s, keep_major);
        run(&mut s, "sketch.drag", json!({"entity": &axis, "from": [from.x, from.y], "to": [from.x + 4.0, from.y + 6.0]}));
        run(&mut s, "sketch.drag_end", json!({}));
        let sk = sketch(&s);
        let Some(CurveKind::Ellipse { c, m, r }) = sk.curves.iter().map(|x| x.kind.clone()).find(|k| matches!(k, CurveKind::Ellipse { .. })) else {
            panic!("the ellipse: {:?}", sk.curves)
        };
        let (at, a) = (sk.point(c).unwrap(), sk.point(c).unwrap().dist(sk.point(m).unwrap()));
        assert!(at.dist(Vec2::new(4.0, 6.0)) < 1e-6 && close(a, 20.0) && close(r, 8.0), "major kept {keep_major}: centre {at:?}, half-axes {a} {r}");
    }
}

/// With one of its axes deleted, a double-click on the ellipse or the other axis selects both.
#[test]
fn an_ellipse_and_its_remaining_axis_are_one_chain() {
    let mut s = new_sketch();
    let (e, major) = ellipse_with_one_axis(&mut s, true);
    let mut both = vec![e.clone(), major.clone()];
    both.sort();
    for id in [&e, &major] {
        let mut chain = ids(&run(&mut s, "sketch.chain", json!({"curve": id}))["curves"]);
        chain.sort();
        assert_eq!(chain, both, "double-click on {id}");
    }
}

/// #1026: a construction diagonal ending at a rectangle's corner is not one of the corner's
/// sides. The corner is rounded, and the diagonal keeps its end on the virtual sharp corner.
#[test]
fn fillet_a_corner_a_construction_diagonal_ends_in() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 0], [50, 30], [0, 30]], "closed": true, "ids": ["a", "b", "c", "d"]}));
    let diag = ids(&run(&mut s, "sketch.line", json!({"points": ["c.end", "a.end"], "construction": true}))["curves"])[0].clone();
    let f = run(&mut s, "sketch.fillet", json!({"point": "a.end", "radius": 2}));
    let arc = ids(&f["curves"])[0].clone();
    let sk = sketch(&s);
    let ai = sk.curve_index(&arc).unwrap();
    assert!((sk.radius(ai).unwrap() - 2.0).abs() < 1e-7);
    let c = sk.center(ai).unwrap();
    assert!(c.dist(Vec2::new(48.0, 2.0)) < 1e-6, "{c:?}");
    // The diagonal still runs from (0, 30) to the sharp corner (50, 0).
    let di = sk.curve_index(&diag).unwrap();
    let Some(CurveKind::Line { a, b }) = sk.curves.get(di).map(|x| &x.kind) else { panic!("the diagonal is a line") };
    let (pa, pb) = (sk.point(*a).unwrap(), sk.point(*b).unwrap());
    assert!(pa.dist(Vec2::new(0.0, 30.0)) < 1e-6 && pb.dist(Vec2::new(50.0, 0.0)) < 1e-6, "{pa:?} {pb:?}");
    assert!(sk.curves.get(di).unwrap().construction);
    // Three lines at a corner, none of them construction, stay ambiguous.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 0], [50, 30]], "ids": ["a", "b"]}));
    run(&mut s, "sketch.line", json!({"points": ["a.end", [80, 20]]}));
    let e = s.execute("sketch.fillet", &json!({"point": "a.end", "radius": 2})).unwrap_err().to_string();
    assert!(e.contains("exactly two lines") && e.contains("`a` and `b`"), "{e}");
}

/// A refusal names the curves it left out of the corner (#31467).
#[test]
fn a_fillet_refusal_names_the_construction_lines_it_left_out() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": ["a.end", [50, 30]], "construction": true, "ids": ["c1"]}));
    run(&mut s, "sketch.line", json!({"points": ["a.end", [80, 30]], "construction": true, "ids": ["c2"]}));
    let e = s.execute("sketch.fillet", &json!({"point": "a.end", "radius": 3})).unwrap_err().to_string();
    assert!(e.contains("exactly two lines") && e.contains("`c1`") && e.contains("`c2`") && e.contains("construction"), "{e}");
}

/// A refusal says which lines meet at the corner, and which of them lies on another and can't be
/// seen (#37206). With several corners picked it names the refused one. Nothing changes, and
/// without the hidden line the corner rounds. Chamfer says the same.
#[test]
fn a_fillet_refusal_names_the_lines_at_the_corner_and_the_hidden_one() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 20]], "ids": ["l1", "side"]}));
    run(&mut s, "sketch.line", json!({"points": ["l1.start", [0, 20]], "ids": ["l2"]}));
    run(&mut s, "sketch.line", json!({"points": ["l1.start", [12, 0]], "ids": ["l3"]}));
    let k = sketch(&s);
    let corner = k.points[k.resolve_point("l1.start").unwrap()].id.clone();
    let before = s.doc.to_json();
    for (cmd, p) in [
        ("sketch.fillet", json!({"points": ["l1.start"], "radius": 2})),
        ("sketch.fillet", json!({"points": ["l1.end", "l1.start"], "radius": 2})),
        ("sketch.chamfer.equal_distance", json!({"point": "l1.start", "distance": 2})),
    ] {
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains("exactly two lines"), "{cmd} {p}: {e}");
        assert!(e.contains(&format!("3 lines meet at `{corner}`: `l1`, `l2`, `l3`; `l3` lies on `l1`")), "{cmd} {p}: {e}");
        assert_eq!(s.doc.to_json(), before, "{cmd} {p}");
    }
    run(&mut s, "sketch.delete", json!({"entities": ["l3"]}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.start"], "radius": 2}));

    // Three lines that all show: none is said to lie on another.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 0], [50, 30]], "ids": ["a", "b"]}));
    run(&mut s, "sketch.line", json!({"points": ["a.end", [80, 0]], "ids": ["c"]}));
    let e = s.execute("sketch.fillet", &json!({"point": "a.end", "radius": 2})).unwrap_err().to_string();
    assert!(e.contains("3 lines meet at") && !e.contains("lies on"), "{e}");
}

/// Two ends at one place that aren't tied: the refusal says that only one line ends at the corner,
/// names the other and what to use, and after Tie Loose Ends the corner rounds (#37206).
#[test]
fn a_fillet_refusal_names_the_end_that_is_not_tied_to_the_corner() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": ["origin", [0, -20]], "ids": ["l1"]}));
    run(&mut s, "sketch.line.midpoint", json!({"mid": "l1.end", "end": [15, -20]}));
    run(&mut s, "sketch.line", json!({"points": ["l2.end", [8, 10]], "infer": false}));
    run(&mut s, "sketch.mirror", json!({"entities": ["l3"], "line": "l1"}));
    let k = sketch(&s);
    let q = k.resolve_point("l2.start").unwrap();
    let at = k.point(q).unwrap();
    let copy = k
        .curves
        .iter()
        .find(|c| c.id != "l2" && c.kind.ends().is_some_and(|(a, b)| [a, b].into_iter().any(|e| e != q && k.point(e).unwrap().dist(at) < 1e-9)));
    let copy = copy.expect("the mirrored line ends there").id.clone();
    let e = s.execute("sketch.fillet", &json!({"points": ["l2.start"], "radius": 2})).unwrap_err().to_string();
    let corner = k.points[q].id.clone();
    assert!(
        e.contains(&format!("only `l2` ends at `{corner}`: `{copy}` ends at the same place but isn't tied to it (use Tie Loose Ends first)")),
        "{e}"
    );
    run(&mut s, "sketch.loose_ends.tie", json!({}));
    run(&mut s, "sketch.fillet", json!({"points": ["l2.start"], "radius": 2}));
}

/// Lines drawn from the origin are tied to each other through it: there is nothing for Tie Loose
/// Ends to tie, so the refusal says what does round the corner, and it does.
#[test]
fn a_fillet_refusal_at_the_origin_says_to_give_the_two_lines() {
    let refused = |s: &mut Session, cmd: &str, p: Value| s.execute(cmd, &p).unwrap_err().to_string();
    // A closed triangle from the origin.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 20], [0, 0]], "ids": ["l1", "l2", "l3"]}));
    let k = sketch(&s);
    let corner = k.points[k.resolve_point("l1.start").unwrap()].id.clone();
    assert_ne!(corner, "origin", "the line has a start of its own, tied to the origin");
    let e = refused(&mut s, "sketch.fillet", json!({"points": ["l1.start"], "radius": 2}));
    let says = format!("only `l1` ends at `{corner}`: `l3` ends at the same place, tied through `origin` (give the two lines as `a` and `b`)");
    assert!(e.contains(&says) && !e.contains("Tie Loose Ends"), "{e}");
    let e = refused(&mut s, "sketch.chamfer.equal_distance", json!({"points": ["l1.start"], "distance": 2}));
    assert!(e.contains(&says), "{e}");
    run(&mut s, "sketch.fillet", json!({"a": "l1", "b": "l3", "radius": 2}));

    // Three lines of their own from the origin, and one that only touches them there.
    let mut s = new_sketch();
    for (id, to) in [("l1", [20, 0]), ("l2", [0, 20]), ("l3", [-20, -5])] {
        run(&mut s, "sketch.line", json!({"points": [[0, 0], to], "ids": [id]}));
    }
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [5, -20]], "ids": ["l4"], "infer": false}));
    let k = sketch(&s);
    let e = refused(&mut s, "sketch.fillet", json!({"points": ["l1.start"], "radius": 2}));
    assert!(e.contains("`l2`, `l3`") && e.contains("tied through `origin` (give the two lines as `a` and `b`)"), "{e}");
    let start = k.resolve_point("l4.start").unwrap();
    let loose = solidcraft_sketch::loose_ends(&k).untied.iter().any(|u| u.point == start);
    assert_eq!(e.contains("`l4` ends at the same place but isn't tied to it (use Tie Loose Ends first)"), loose, "{e}");
    run(&mut s, "sketch.fillet", json!({"a": "l1", "b": "l2", "radius": 2}));
}

#[test]
fn fillet_circle_and_radial_line() {
    let mut s = new_sketch();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10}))["curves"])[0].clone();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[5,0],[20,0]]}))["curves"])[0].clone();
    let f = run(&mut s, "sketch.fillet", json!({"a":circle,"b":line,"radius":2}));
    let sk = sketch(&s);
    let ci = sk.curve_index(&circle).unwrap();
    let li = sk.curve_index(&line).unwrap();
    let fi = sk.curve_index(f["curves"][0].as_str().unwrap()).unwrap();
    // The supporting line crosses at x = ±10, but only +10 is in [5,20].
    // External tangency: |C| = 10 + 2, Cy = 2, hence Cx² = 140.
    let x = 140.0_f64.sqrt();
    let center = sk.center(fi).unwrap();
    assert!(center.dist(Vec2::new(x, 2.0)) < 1e-6, "{center:?}");
    assert!((sk.radius(fi).unwrap() - 2.0).abs() < 1e-7);
    assert!(matches!(sk.curves[ci].kind, CurveKind::Arc { .. }));
    let on_circle = Vec2::new(x * 10.0 / 12.0, 20.0 / 12.0);
    let on_line = Vec2::new(x, 0.0);
    for (curve, point) in [(ci, on_circle), (li, on_line), (fi, on_circle), (fi, on_line)] {
        let (a, b) = sk.curves[curve].kind.ends().unwrap();
        assert!(sk.point(a).unwrap().dist(point).min(sk.point(b).unwrap().dist(point)) < 1e-6);
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(matches!(sketch(&s).curves[sketch(&s).curve_index(&circle).unwrap()].kind, CurveKind::Circle { .. }));
}

#[test]
fn fillet_patterned_circle_and_radial_line_round_trips() {
    let mut s = new_sketch();
    let seed = ids(&run(&mut s, "sketch.circle.center", json!({"center":[-40,0],"radius":10}))["curves"])[0].clone();
    let copies = run(&mut s, "sketch.pattern.rectangular", json!({"entities":[seed],"count":2,"spacing":40}));
    let circle = ids(&copies["curves"])[0].clone();
    let ci = sketch(&s).curve_index(&circle).unwrap();
    assert!(sketch(&s).constraints.iter().any(|k| matches!(k.kind, ConstraintKind::PatternRadius { a, b } if a == ci || b == ci)));
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[5,0],[20,0]]}))["curves"])[0].clone();
    let f = run(&mut s, "sketch.fillet", json!({"a":circle,"b":line,"radius":2}));
    let sketch_id = s.active_sketch.unwrap();
    let check = |session: &Session| {
        // Reopening preserves the sketch, but does not enter sketch edit mode.
        let state = session.model.state();
        let sk = &state.sketch(sketch_id).unwrap().sketch;
        let ci = sk.curve_index(&circle).unwrap();
        assert!(matches!(sk.curves[ci].kind, CurveKind::Arc { .. }));
        for constraint in &sk.constraints {
            sk.validate(&constraint.kind).unwrap();
            assert!(!matches!(constraint.kind, ConstraintKind::PatternRadius { a, b } if a == ci || b == ci));
        }
        // External tangency gives |C| = 12 and Cy = 2, hence Cx² = 140.
        let fi = sk.curve_index(f["curves"][0].as_str().unwrap()).unwrap();
        assert!(sk.center(fi).unwrap().dist(Vec2::new(140.0_f64.sqrt(), 2.0)) < 1e-6);
    };
    check(&s);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened);
}

#[test]
fn fillet_circle_and_non_meeting_line_is_refused() {
    // Both supporting-line crossings, x = ±10, lie outside [15,20].
    let mut s = new_sketch();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10}))["curves"])[0].clone();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[15,0],[20,0]]}))["curves"])[0].clone();
    let error = s.execute("sketch.fillet", &json!({"a":circle,"b":line,"radius":2})).unwrap_err().to_string();
    assert!(error.contains("do not meet"), "{error}");
}

#[test]
fn fillet_circle_and_radial_line_keeps_picked_side() {
    use solidcraft_sketch::Shape;
    use std::f64::consts::{FRAC_PI_2, TAU};
    // Radius 10, fillet radius 2: external centre (sqrt(140), ±2),
    // contact angle alpha = asin(2/12). Keeping the upper side cuts
    // the circle's start to +alpha; keeping the lower side cuts its end
    // to -alpha. Both retained sweeps are 2pi-alpha. The fillet itself
    // sweeps pi/2-alpha between the downward/upward line normal and
    // the inward circle normal. Reversing a/b must not change this.
    let x = 140.0_f64.sqrt();
    let alpha = (1.0_f64 / 6.0).det_asin();
    for sign in [1.0, -1.0] {
        for reverse in [false, true] {
            for (end, line_start) in [("start", 5), ("end", 10)] {
                let mut s = new_sketch();
                let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10}))["curves"])[0].clone();
                let line = ids(&run(&mut s, "sketch.line", json!({"points":[[line_start,0],[20,0]]}))["curves"])[0].clone();
                let (a, b) = if reverse { (&line, &circle) } else { (&circle, &line) };
                let f = run(&mut s, "sketch.fillet", json!({"a":a,"b":b,"at":[0,sign*10.0],"radius":2,"end":end}));
                let sk = sketch(&s);
                let ci = sk.curve_index(&circle).unwrap();
                let fi = sk.curve_index(f["curves"][0].as_str().unwrap()).unwrap();
                assert!(sk.center(fi).unwrap().dist(Vec2::new(x, sign * 2.0)) < 1e-6);
                let Some(Shape::Round { start, sweep, .. }) = sk.shape(ci) else { panic!("circle was not opened") };
                let expected_start = if sign > 0.0 { alpha } else { 0.0 };
                assert!((start - expected_start).rem_euclid(TAU).min((expected_start - start).rem_euclid(TAU)) < 1e-6);
                assert!((sweep - (TAU - alpha)).abs() < 1e-6, "{sweep}");
                let Some(Shape::Round { sweep, .. }) = sk.shape(fi) else { panic!("missing fillet") };
                assert!((sweep - (FRAC_PI_2 - alpha)).abs() < 1e-6);
                run(&mut s, "edit.undo", json!({}));
                let sk = sketch(&s);
                assert!(matches!(sk.curves[sk.curve_index(&circle).unwrap()].kind, CurveKind::Circle { .. }));
                assert!((sk.radius(sk.curve_index(&circle).unwrap()).unwrap() - 10.0).abs() < 1e-9);
            }
        }
    }
}

#[test]
fn fillet_circle_and_tangent_line_is_refused() {
    let mut s = new_sketch();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10}))["curves"])[0].clone();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[-20,10],[20,10]]}))["curves"])[0].clone();
    for (a, b) in [(&circle, &line), (&line, &circle)] {
        let error = s.execute("sketch.fillet", &json!({"a":a,"b":b,"radius":2})).unwrap_err().to_string();
        assert!(error.contains("line is tangent to the circle"), "{error}");
        let sk = sketch(&s);
        assert!(matches!(sk.curves[sk.curve_index(&circle).unwrap()].kind, CurveKind::Circle { .. }));
    }
}

#[test]
fn fillet_circle_and_arc_is_refused() {
    let mut s = new_sketch();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10}))["curves"])[0].clone();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[10,0],"start":[15,0],"end":[5,0],"connect":false}))["curves"])[0].clone();
    for (a, b) in [(&circle, &arc), (&arc, &circle)] {
        let error = s.execute("sketch.fillet", &json!({"a":a,"b":b,"radius":2})).unwrap_err().to_string();
        assert!(error.contains("not supported yet: filleting a circle and an arc"), "{error}");
        let sk = sketch(&s);
        assert!(matches!(sk.curves[sk.curve_index(&circle).unwrap()].kind, CurveKind::Circle { .. }));
    }
}

#[test]
fn fillet_a_line_and_an_arc() {
    let mut s = new_sketch();
    // A line into a quarter arc meeting at a sharp corner.
    let l = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"])[0].clone();
    let a =
        ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [30, 0], "start": format!("{l}.end"), "end": [30, -10]}))["curves"])[0].clone();
    let _ = a;
    let f = run(&mut s, "sketch.fillet", json!({"point": format!("{l}.end"), "radius": 2}));
    let arc = ids(&f["curves"])[0].clone();
    let sk = sketch(&s);
    let ai = sk.curve_index(&arc).unwrap();
    assert!((sk.radius(ai).unwrap() - 2.0).abs() < 1e-7);
    // The fillet touches the line (its centre 2 below it) and the arc's circle (outside it: 10 + 2).
    let c = sk.center(ai).unwrap();
    assert!((c.y - 2.0).abs() < 1e-6 || (c.y + 2.0).abs() < 1e-6, "{c:?}");
    let d = c.dist(Vec2::new(30.0, 0.0));
    assert!((d - 12.0).abs() < 1e-6, "{d} {c:?}");
}

#[test]
fn fillet_a_line_and_an_arc_drawn_to_meet_at_a_point() {
    // #1208: the arc starts at the line's end by coordinates, so the corner is two points held
    // together by a Coincident constraint. By point and by naming the two curves.
    for how in [json!({"point": "l1.end"}), json!({"a": "l1", "b": "a1"}), json!({"a": "a1", "b": "l1"})] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l1"]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [50, 0], "start": [60, 0], "end": [40, 0], "id": "a1"}));
        let mut p = how.clone();
        p["radius"] = json!(3);
        let f = run(&mut s, "sketch.fillet", p);
        let sk = sketch(&s);
        let ai = sk.curve_index(&ids(&f["curves"])[0]).unwrap();
        assert!((sk.radius(ai).unwrap() - 3.0).abs() < 1e-7, "{how}");
        // Tangent to the line (centre 3 above it) and outside the R10 arc (13 from its centre).
        let c = sk.center(ai).unwrap();
        let want = Vec2::new(50.0 - 160f64.sqrt(), 3.0);
        assert!(c.dist(want) < 1e-6, "{how}: {c:?} vs {want:?}");
        // The line now ends where the fillet touches it, and the arc where the fillet touches it.
        let l1 = sk.curve_index("l1").unwrap();
        let CurveKind::Line { b, .. } = sk.curves[l1].kind else { panic!("l1 is a line") };
        assert!(sk.point(b).unwrap().dist(Vec2::new(want.x, 0.0)) < 1e-6, "{how}");
        let a1 = sk.curve_index("a1").unwrap();
        let on_arc = Vec2::new(50.0, 0.0) + (want - Vec2::new(50.0, 0.0)) * (10.0 / 13.0);
        assert!(sk.curves[a1].kind.point_ids().iter().any(|i| sk.point(*i).unwrap().dist(on_arc) < 1e-6), "{how}");
        // No coincident pair is left at the old corner (only the line's start on the origin).
        let coincident = sk.constraints.iter().filter(|k| matches!(k.kind, ConstraintKind::Coincident { .. })).count();
        assert_eq!(coincident, 1, "{how}");
    }
}

/// #7507: a line drawn on from another line's end by coordinates meets it through a Coincident
/// constraint, and a dimension measures to the second line's own end at that corner. The corner
/// is still rounded, by point and by naming the two lines, and the dimension keeps measuring to
/// the sharp corner.
#[test]
fn fillet_a_coincident_corner_that_a_dimension_measures_to() {
    for how in [json!({"point": "l1.end"}), json!({"a": "l1", "b": "l2"})] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[40, 0], [100, -30]]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l2.start"], "type": "horizontal", "value": "40"}));
        let mut p = how.clone();
        p["radius"] = json!(5);
        let f = run(&mut s, "sketch.fillet", p);
        let made = ids(&f["curves"]);
        assert_eq!(made.len(), 1, "{how}: {f}");
        let sk = sketch(&s);
        let ai = sk.curve_index(&made[0]).unwrap();
        assert!((sk.radius(ai).unwrap() - 5.0).abs() < 1e-7, "{how}");
        // Tangent to both lines: 5 below the first and 5 from the second's line.
        let c = sk.center(ai).unwrap();
        let along = Vec2::new(60.0, -30.0).normalized().unwrap();
        assert!((c.y + 5.0).abs() < 1e-6 && ((c - Vec2::new(40.0, 0.0)).cross(along).abs() - 5.0).abs() < 1e-6, "{how}: {c:?}");
        // The dimension still measures 40 to the sharp corner, and the sketch solves.
        let info = run(&mut s, "sketch.inspect", json!({}));
        assert_eq!(info["status"], "solved", "{how}: {info}");
        let (p, q) = sk
            .constraints
            .iter()
            .find_map(|k| match k.kind {
                ConstraintKind::DistanceX { p, q, .. } => Some((p, q)),
                _ => None,
            })
            .unwrap();
        assert!((sk.point(q).unwrap().x - sk.point(p).unwrap().x - 40.0).abs() < 1e-6, "{how}");
        assert!(sk.point(q).unwrap().dist(Vec2::new(40.0, 0.0)) < 1e-6, "{how}");
    }
}

#[test]
fn fillet_coincident_line_and_arc_selection_order() {
    for held in ["l1.end", "a1.end"] {
        for (a, b) in [("l1", "a1"), ("a1", "l1")] {
            let mut s = new_sketch();
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l1"]}));
            run(&mut s, "sketch.arc.center_point", json!({"center": [50, 0], "start": [60, 0], "end": [40, 0], "id": "a1"}));
            // Keep the fixed sharp corner in place, whichever endpoint is fixed or picked
            // first when rounding the same corner.
            run(&mut s, "sketch.constraint.fix", json!({"entity": held}));
            let before = serde_json::to_value(sketch(&s)).unwrap();
            let f = run(&mut s, "sketch.fillet", json!({"a": a, "b": b, "radius": 3}));
            let sk = sketch(&s);
            let ai = sk.curve_index(&ids(&f["curves"])[0]).unwrap();
            let want = Vec2::new(50.0 - 160f64.sqrt(), 3.0);
            assert!((sk.radius(ai).unwrap() - 3.0).abs() < 1e-7, "{held}: {a}, {b}");
            assert!(sk.center(ai).unwrap().dist(want) < 1e-6, "{held}: {a}, {b}");
            let fixed = sk
                .constraints
                .iter()
                .find_map(|c| match c.kind {
                    ConstraintKind::Fix { p } => Some(p),
                    _ => None,
                })
                .unwrap();
            assert!(sk.point(fixed).unwrap().dist(Vec2::new(40.0, 0.0)) < 1e-6);
            assert_eq!(run(&mut s, "sketch.inspect", json!({}))["status"], "solved");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before);
        }
    }
}
#[test]
fn chamfer_two_lines_drawn_to_meet_at_a_point() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l1"]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 30]], "ids": ["l2"]}));
    let c = run(&mut s, "sketch.chamfer.equal_distance", json!({"point": "l1.end", "distance": 5}));
    let sk = sketch(&s);
    let ci = sk.curve_index(&ids(&c["curves"])[0]).unwrap();
    let CurveKind::Line { a, b } = sk.curves[ci].kind else { panic!("the chamfer is a line") };
    let mut ends = [sk.point(a).unwrap(), sk.point(b).unwrap()];
    ends.sort_by(|p, q| p.x.total_cmp(&q.x));
    assert!(ends[0].dist(Vec2::new(35.0, 0.0)) < 1e-6 && ends[1].dist(Vec2::new(40.0, 5.0)) < 1e-6, "{ends:?}");
}

#[test]
fn offset_free_form_curves() {
    let mut s = new_sketch();
    let sp = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 8], [20, 0], [30, 6]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.offset", json!({"curves": [sp], "distance": 2, "side": [10, 20]}));
    let made = ids(&r["curves"]);
    assert_eq!(made.len(), 1, "{r}");
    let sk = sketch(&s);
    let orig = sk.polyline(sk.curve_index(&sp).unwrap());
    let off = sk.polyline(sk.curve_index(&made[0]).unwrap());
    let dist = |q: Vec2| {
        orig.windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let t = ((q - a).dot(b - a) / (b - a).len2()).clamp(0.0, 1.0);
                q.dist(a + (b - a) * t)
            })
            .fold(f64::INFINITY, f64::min)
    };
    for q in off.iter().step_by(4) {
        assert!((dist(*q) - 2.0).abs() < 0.08, "{q:?} {}", dist(*q));
    }
    // An ellipse grows by the offset all round.
    let e = ids(&run(&mut s, "sketch.ellipse", json!({"center": [100, 0], "major": [110, 0], "minor_radius": 5}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.offset", json!({"curves": [e], "distance": 1, "side": [100, 20]}));
    assert_eq!(ids(&r["curves"]).len(), 1, "{r}");
}

#[test]
fn irregular_closed_spline_offset_certificate_edits_undoes_and_reopens() {
    // Public-safe reproduction of #971: the fit uses chord-length parameters,
    // while its exact offset's speed varies across eight unequal source spans.
    let mut s = new_sketch();
    run(
        &mut s,
        "sketch.spline.fit_point",
        json!({
            "points":[[-17,15],[0,8],[17,13],[15,0],[5,-7],[-1,-14],[-9,-1],[-21,-1]],
            "periodic":true
        }),
    );
    let original = sketch(&s);
    let before = s.doc.to_json();
    let result = run(&mut s, "sketch.offset", json!({"curves":["s1"],"distance":2.0,"chain":true}));
    let output = result["curves"][0].as_str().unwrap().to_string();
    let parameter = result["param"].as_str().unwrap().to_string();
    let output_index = sketch(&s).curve_index(&output).unwrap();
    let point_ids = sketch(&s).curves[output_index].kind.point_ids();
    let verify = |s: &Session, distance: f64| {
        let state = s.world_state().unwrap();
        let sk = &state.sketch(1).unwrap().sketch;
        assert_eq!(sk.curves[0], original.curves[0]);
        assert_eq!(&sk.points[..original.points.len()], &original.points);
        let index = sk.curve_index(&output).unwrap();
        assert_eq!(sk.curves[index].kind.point_ids(), point_ids);
        assert!(matches!(sk.curves[index].kind, CurveKind::Spline { periodic: true, .. }));
        let exact = sk.exact_segs(0).unwrap();
        let fitted = sk.exact_segs(index).unwrap();
        let mut max_error = 0.0_f64;
        for curve in &fitted {
            for j in 0..=8 {
                let p = curve.point_at(j as f64 / 8.0);
                let normal_distance = exact.iter().map(|s| s.point_at(s.closest_param(p)).dist(p)).fold(f64::INFINITY, f64::min);
                max_error = max_error.max((normal_distance - distance).abs());
            }
        }
        assert!(max_error < solidcraft_sketch::OFFSET_TOLERANCE, "normal-distance error {max_error}");
        eprintln!("#971 offset {distance} mm: maximum sampled normal-distance error {max_error} mm");
        assert_eq!(sk.freeform_offsets.len(), 1);
        assert_eq!(sk.freeform_offsets[0].divisions, 32);
        sk.validate_freeform_offsets().unwrap();
        sk.validate_periodic_splines().unwrap();
        assert_eq!(state.sketch(1).unwrap().profiles.len(), 2);
    };
    verify(&s, 2.0);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    verify(&s, 2.0);
    run(&mut s, "parameters.change", json!({"name":parameter,"expression":"3 mm"}));
    verify(&s, 3.0);
    run(&mut s, "edit.undo", json!({}));
    verify(&s, 2.0);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    verify(&reopened, 2.0);
    run(&mut reopened, "parameters.change", json!({"name":parameter,"expression":"3 mm"}));
    verify(&reopened, 3.0);
}

#[test]
fn certified_offset_follows_dimension_drag_reopen_break_and_undo() {
    let mut s = new_sketch();
    let ellipse = ids(&run(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":[10,0],"minor_radius":5,"connect":false}))["curves"])[0].clone();
    run(&mut s, "sketch.dimension", json!({"entities":[ellipse],"type":"major","value":10}));
    let before = s.doc.to_json();
    let out = run(&mut s, "sketch.offset", json!({"curves":[ellipse],"distance":-1,"chain":false}));
    let output = out["curves"][0].as_str().unwrap().to_string();
    assert_eq!(sketch(&s).freeform_offsets.len(), 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    let result = run(&mut s, "parameters.change", json!({"name":"d1","expression":12}));
    assert_eq!(result["errors"], json!([]));
    let verify = |s: &Session| {
        let sk = sketch(s);
        let source = sk.curve_index(&ellipse).unwrap();
        let (c, m) = match sk.curves[source].kind {
            CurveKind::Ellipse { c, m, .. } => (sk.point(c).unwrap(), sk.point(m).unwrap()),
            _ => panic!("ellipse"),
        };
        let derived = sk.exact_segs(sk.curve_index(&output).unwrap()).unwrap();
        let want = m + (m - c).normalized().unwrap();
        assert!(derived[0].point_at(0.0).dist(want) < 1e-7, "updated offset {want:?}");
    };
    verify(&s);
    run(&mut s, "sketch.drag", json!({"entity":ellipse,"from":[0,0],"to":[4,3]}));
    verify(&s);
    let mut reopened = Session {
        doc: std::sync::Arc::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap()),
        active_sketch: s.active_sketch,
        ..Session::default()
    };
    reopened.refresh();
    verify(&reopened);
    let attached = reopened.doc.to_json();
    run(&mut reopened, "sketch.offset.break", json!({"curve":output}));
    let sk = sketch(&reopened);
    assert!(sk.freeform_offsets.is_empty());
    assert!(sk.curves[sk.curve_index(&output).unwrap()].kind.point_ids().iter().all(|i| !sk.points[*i].fixed));
    run(&mut reopened, "edit.undo", json!({}));
    assert_eq!(reopened.doc.to_json(), attached);
}

#[test]
fn certified_offset_delete_output_undo_reopen_and_refuse_dependent_source() {
    let mut s = new_sketch();
    run(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":[10,0],"minor_radius":5}));
    let out = run(&mut s, "sketch.offset", json!({"curves":["e1"],"distance":-1,"chain":false}));
    let id = out["curves"][0].as_str().unwrap().to_string();
    let attached = s.doc.to_json();
    let history = s.undo.len();
    assert!(s.execute("sketch.delete", &json!({"entities":["e1"]})).is_err());
    assert_eq!(s.doc.to_json(), attached);
    assert_eq!(s.undo.len(), history);
    run(&mut s, "sketch.delete", json!({"entities":[id]}));
    let sk = sketch(&s);
    assert!(sk.freeform_offsets.is_empty());
    assert!(sk.curve_index(&id).is_none());
    assert!(sk.curve_index("e1").is_some());
    let deleted = s.doc.to_json();
    let reopened = solidcraft_doc::format::read(&deleted).unwrap();
    assert_eq!(reopened.to_json(), deleted);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), attached);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), deleted);
    // The central removal path also handles a deleted fit node, which removes its curve.
    run(&mut s, "edit.undo", json!({}));
    let sk = sketch(&s);
    let node = sk.points[sk.curves[sk.curve_index(&id).unwrap()].kind.point_ids()[3]].id.clone();
    run(&mut s, "sketch.delete", json!({"entities":[node]}));
    assert!(sketch(&s).freeform_offsets.is_empty());
    assert!(sketch(&s).curve_index(&id).is_none());
    // The origin, the ellipse's centre and major end, and its three other axis ends.
    assert_eq!(sketch(&s).points.len(), 6, "all private derived nodes must be removed");
}

#[test]
fn periodic_closed_offset_chain_break_drag_reopen_and_material_volume() {
    let mut s = new_sketch();
    run(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":[10,0],"minor_radius":5}));
    run(&mut s, "sketch.dimension", json!({"entities":["e1"],"type":"major","value":10}));
    let source = sketch(&s).points.clone();
    let a = run(&mut s, "sketch.offset", json!({"curves":["e1"],"distance":-1,"chain":false}))["curves"][0].as_str().unwrap().to_string();
    let before_second = s.doc.to_json();
    let b = run(&mut s, "sketch.offset", json!({"curves":[a],"distance":-0.5,"chain":false}))["curves"][0].as_str().unwrap().to_string();
    assert_eq!(&sketch(&s).points[..source.len()], source.as_slice());
    let check = |session: &Session| {
        let sk = sketch(session);
        assert_eq!(sk.freeform_offsets.iter().map(|r| r.certificate).collect::<Vec<_>>(), [2, 2]);
        assert_eq!(solidcraft_sketch::find_profiles(&sk).len(), 3);
        for id in [&a, &b] {
            assert!(matches!(sk.curves[sk.curve_index(id).unwrap()].kind, CurveKind::Spline { periodic: true, .. }));
        }
    };
    check(&s);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before_second);
    run(&mut s, "edit.redo", json!({}));
    check(&s);
    run(&mut s, "parameters.change", json!({"name":"d1","expression":12}));
    check(&s);
    let mut reopened =
        Session { doc: solidcraft_doc::format::read(&s.doc.to_json()).unwrap().into(), active_sketch: s.active_sketch, ..Default::default() };
    reopened.refresh();
    check(&reopened);
    let attached = reopened.doc.to_json();
    let exact_before = sketch(&reopened).exact_segs(sketch(&reopened).curve_index(&b).unwrap()).unwrap();
    run(&mut reopened, "sketch.offset.break", json!({"curve":b}));
    let sk = sketch(&reopened);
    assert_eq!(sk.exact_segs(sk.curve_index(&b).unwrap()).unwrap(), exact_before);
    let points = sk.curves[sk.curve_index(&b).unwrap()].kind.point_ids();
    let first = sk.points[points[0]].id.clone();
    let from = sk.points[points[0]].pos;
    run(&mut reopened, "sketch.drag", json!({"entity":first,"from":from,"to":[from.x+0.2,from.y+0.1]}));
    let moved = sketch(&reopened);
    moved.validate_periodic_splines().unwrap();
    let indices = moved.curves[moved.curve_index(&b).unwrap()].kind.point_ids();
    assert_eq!(moved.point(indices[0]), moved.point(*indices.last().unwrap()));
    assert!(moved.point(indices[0]).unwrap().dist(from) > 0.1);
    assert_eq!(solidcraft_doc::format::read(&reopened.doc.to_json()).unwrap().to_json(), reopened.doc.to_json());
    run(&mut reopened, "edit.undo", json!({}));
    run(&mut reopened, "edit.undo", json!({}));
    assert_eq!(reopened.doc.to_json(), attached);
    // An independent ring area multiplied by height probes actual profile material.
    let regions = solidcraft_sketch::find_profiles(&sketch(&s));
    let selected = regions.iter().enumerate().min_by(|(_, x), (_, y)| x.area.total_cmp(&y.area)).unwrap();
    let n = 4096;
    let h = std::f64::consts::TAU / n as f64;
    let perimeter = (0..=n)
        .map(|i| {
            let t = i as f64 * h;
            (144.0 * t.det_sin().det_powi(2) + 25.0 * t.det_cos().det_powi(2)).sqrt()
                * if i == 0 || i == n {
                    1.0
                } else if i % 2 == 0 {
                    2.0
                } else {
                    4.0
                }
        })
        .sum::<f64>()
        * h
        / 3.0;
    let analytic_ring = 0.5 * perimeter + 1.25 * std::f64::consts::PI;
    assert!((selected.1.area - analytic_ring).abs() < 0.03);
    let expected = analytic_ring * 3.0;
    let sketch_id = s.active_sketch.unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":sketch_id,"profiles":[selected.0],"distance":3,"operation":"new"}));
    let state = s.world_state().unwrap();
    let volume = solidcraft_kernel::measure(&state.bodies.last().unwrap().body).unwrap().volume;
    assert!((volume - expected).abs() < 0.05, "{volume} vs {expected}");
}

#[test]
fn periodic_fit_creator_keeps_legacy_and_refuses_hostile_intent_atomically() {
    let mut s = new_sketch();
    let p = json!({"points":[[0,0],[4,0],[3,2],[-1,1]],"periodic":true});
    let id = run(&mut s, "sketch.spline.fit_point", p.clone())["curves"][0].as_str().unwrap().to_string();
    let sk = sketch(&s);
    let i = sk.curve_index(&id).unwrap();
    assert!(matches!(sk.curves[i].kind, CurveKind::Spline { periodic: true, .. }));
    sk.validate_periodic_splines().unwrap();
    assert_eq!(solidcraft_sketch::find_profiles(&sk).len(), 1);
    let before = s.doc.to_json();
    let history = s.undo.len();
    for (cmd, p) in [
        ("sketch.spline.control_point", json!({"points":[[0,0],[4,0],[3,2]],"periodic":true})),
        ("sketch.spline.fit_point", json!({"points":[[0,0],[1,0],[0,0],[1,0]],"periodic":true})),
        ("sketch.spline.fit_point", json!({"points":[[0,0],[1,0],[1,1]],"periodic":"yes"})),
    ] {
        assert!(s.execute(cmd, &p).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), history);
    }
    let indices = sk.curves[i].kind.point_ids();
    let point = sk.points[indices[1]].id.clone();
    let target = sk.points[indices[0]].pos;
    let redo = s.redo.len();
    assert!(s.execute("sketch.drag", &json!({"entity":point,"from":sk.points[indices[1]].pos,"to":target})).is_err());
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), history);
    assert_eq!(s.redo.len(), redo);
    let legacy =
        run(&mut s, "sketch.spline.fit_point", json!({"points":[[0,0],[4,0],[3,2],[-1,1],[0,0]]}))["curves"][0].as_str().unwrap().to_string();
    assert!(matches!(sketch(&s).curves[sketch(&s).curve_index(&legacy).unwrap()].kind, CurveKind::Spline { periodic: false, .. }));
}

#[test]
fn analytic_offset_partial_delete_releases_survivors_preserves_source_and_undo() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,30]}));
    let out = run(&mut s, "sketch.offset", json!({"curves":["l1"],"distance":-1}));
    let outputs = ids(&out["curves"]);
    assert_eq!(outputs.len(), 4);
    let before = s.doc.to_json();
    run(&mut s, "sketch.delete", json!({"entities":[outputs[0]]}));
    let sk = sketch(&s);
    assert!(sk.offsets.is_empty());
    for id in outputs.iter().skip(1) {
        let curve = &sk.curves[sk.curve_index(id).unwrap()];
        assert!(curve.kind.point_ids().iter().all(|i| !sk.points[*i].fixed));
    }
    assert!(sk.curve_index("l1").is_some());
    let saved = s.doc.to_json();
    assert_eq!(solidcraft_doc::format::read(&saved).unwrap().to_json(), saved);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn periodic_offset_extrusion_survives_post_extrude_span_changes_and_cold_reopen() {
    let mut s = new_sketch();
    run(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":[10,0],"minor_radius":5}));
    run(&mut s, "sketch.dimension", json!({"entities":["e1"],"type":"major","value":10}));
    let a = run(&mut s, "sketch.offset", json!({"curves":["e1"],"distance":-1,"chain":false}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.offset", json!({"curves":[a],"distance":-0.5,"chain":false}));
    let sk_id = s.active_sketch.unwrap();
    let initial = solidcraft_sketch::find_profiles(&sketch(&s));
    let (index, ring) = initial.iter().enumerate().min_by(|(_, a), (_, b)| a.area.total_cmp(&b.area)).unwrap();
    let initial_count = ring.outer_curves.len();
    let boundary = ring.whole_curve_boundaries().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":sk_id,"profiles":[index],"distance":3,"operation":"new"}));
    let initial_doc = s.doc.to_json();
    for major in [12.0, 16.0, 20.0] {
        run(&mut s, "parameters.change", json!({"name":"d1","expression":major}));
        let state = s.world_state().unwrap();
        let sk = state.sketch(sk_id).unwrap();
        let ring = sk.profiles.iter().find(|p| p.whole_curve_boundaries().as_ref() == Some(&boundary)).unwrap();
        assert_ne!(ring.outer_curves.len(), initial_count, "the repro must actually change graph span multiplicity");
        // Length-only intent leaves the centre and axis pose free. Measure that rigid frame,
        // then derive independent ellipse normal probes (not fitted-output points).
        let CurveKind::Ellipse { c, m, r } = sk.sketch.curves[sk.sketch.curve_index("e1").unwrap()].kind else { panic!("ellipse") };
        let centre = sk.sketch.point(c).unwrap();
        let axis = sk.sketch.point(m).unwrap() - centre;
        assert!((axis.len() - major).abs() < 1e-6);
        assert!((r - 5.0).abs() < 1e-6);
        let u = axis / axis.len();
        let v = Vec2::new(-u.y, u.x);
        let t: f64 = 0.2;
        let ellipse = centre + u * (major * t.det_cos()) + v * (5.0 * t.det_sin());
        let gradient = u * (t.det_cos() / major) + v * (t.det_sin() / 5.0);
        let normal = gradient / gradient.len();
        eprintln!("major={major} centre={centre:?} axis={axis:?}");
        assert!(ring.region.contains(ellipse + normal * 1.25), "major={major}, ring area={}", ring.area);
        assert!(!ring.region.contains(ellipse + normal * 0.5));
        assert!(!ring.region.contains(ellipse + normal * 1.75));
        let n = 4096;
        let h = std::f64::consts::TAU / n as f64;
        let perimeter = (0..=n)
            .map(|i| {
                let t = i as f64 * h;
                (major * major * t.det_sin().det_powi(2) + 25.0 * t.det_cos().det_powi(2)).sqrt()
                    * if i == 0 || i == n {
                        1.0
                    } else if i % 2 == 0 {
                        2.0
                    } else {
                        4.0
                    }
            })
            .sum::<f64>()
            * h
            / 3.0;
        let expected = (0.5 * perimeter + 1.25 * std::f64::consts::PI) * 3.0;
        assert_eq!(state.bodies.len(), 1);
        let body = &state.bodies[0].body;
        for (distance, material) in [(1.25, true), (0.5, false), (1.75, false)] {
            let point = ellipse + normal * distance;
            assert_eq!(body.classify_point(cad_values::Vec3::new(point.x, point.y, 1.5)).unwrap() == solidcraft_kernel::PointClass::Inside, material);
        }
        // Repeat at the exact major-axis seam as a physical material control.
        for (distance, material) in [(1.25, true), (0.5, false), (1.75, false)] {
            let point = centre + u * (major + distance);
            assert_eq!(ring.region.contains(point), material);
            assert_eq!(body.classify_point(cad_values::Vec3::new(point.x, point.y, 1.5)).unwrap() == solidcraft_kernel::PointClass::Inside, material);
        }
        let volume = solidcraft_kernel::measure(body).unwrap().volume;
        assert!((volume - expected).abs() < 0.05, "{major}: {volume} vs independent {expected}");
        let mut cold = Session { doc: solidcraft_doc::format::read(&s.doc.to_json()).unwrap().into(), ..Default::default() };
        cold.refresh();
        let cold_state = cold.world_state().unwrap();
        assert_eq!(cold_state.bodies.len(), 1);
        let cold_volume = solidcraft_kernel::measure(&cold_state.bodies[0].body).unwrap().volume;
        assert!((cold_volume - volume).abs() < 1e-8);
        let edited = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), initial_doc);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), edited);
        run(&mut s, "edit.undo", json!({}));
    }
}

/// The bounding box of a set of sketch curves, from their polylines.
fn bounds(sk: &solidcraft_sketch::Sketch, curves: &[String]) -> (Vec2, Vec2) {
    let mut lo = Vec2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for id in curves {
        let i = sk.curve_index(id).unwrap();
        for p in sk.polyline(i) {
            lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
        }
    }
    (lo, hi)
}

fn box_is(sk: &solidcraft_sketch::Sketch, curves: &[String], lo: [f64; 2], hi: [f64; 2]) -> bool {
    let (a, b) = bounds(sk, curves);
    a.dist(Vec2::new(lo[0], lo[1])) < 1e-6 && b.dist(Vec2::new(hi[0], hi[1])) < 1e-6
}

fn side_curves(v: &Value, i: usize) -> Vec<String> {
    ids(&v["sides"][i]["curves"])
}

#[test]
fn offset_symmetric_puts_the_same_distance_on_both_sides_of_a_chain() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    // A 40 by 30 rectangle offset symmetrically by 5: one chain 5 inside (5,5)-(35,25), a
    // 30 by 20 rectangle, and one 5 outside (-5,-5)-(45,35), a 50 by 40 rectangle.
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 5, "symmetric": true}));
    assert_eq!(o["sides"].as_array().map(Vec::len), Some(2), "{o}");
    assert_eq!(ids(&o["curves"]).len(), 8, "{o}");
    let (a, b) = (side_curves(&o, 0), side_curves(&o, 1));
    assert_eq!((a.len(), b.len()), (4, 4), "{o}");
    let sk = sketch(&s);
    // The chain's walk direction decides which side is first, so match on the sizes.
    let inner = box_is(&sk, &a, [5.0, 5.0], [35.0, 25.0]) && box_is(&sk, &b, [-5.0, -5.0], [45.0, 35.0]);
    let outer = box_is(&sk, &b, [5.0, 5.0], [35.0, 25.0]) && box_is(&sk, &a, [-5.0, -5.0], [45.0, 35.0]);
    assert!(inner || outer, "{:?} {:?}", bounds(&sk, &a), bounds(&sk, &b));
    // The two distances are equal and opposite.
    let d: Vec<f64> = o["sides"].as_array().unwrap().iter().map(|x| x["distance"].as_f64().unwrap()).collect();
    assert!(close(d[0], -d[1]) && close(d[0].abs(), 5.0), "{d:?}");
    // Each side has four parallels and a persistent offset-distance driver.
    assert_eq!(ids(&o["constraints"]).len(), 10, "{o}");
    assert_eq!(sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Parallel { .. })).count(), 8);
    assert_eq!(sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::OffsetDistance { .. })).count(), 2);
}

#[test]
fn offset_two_sides_takes_an_independent_distance_the_other_way() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    // `side` sends `distance` 5 inward, so `distance2` 3 goes outward: (5,5)-(35,25), a 30 by
    // 20 rectangle, and (-3,-3)-(43,33), a 46 by 36 one.
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 5, "distance2": 3, "side": [20, 15]}));
    assert_eq!(o["sides"].as_array().map(Vec::len), Some(2), "{o}");
    let sk = sketch(&s);
    assert!(box_is(&sk, &side_curves(&o, 0), [5.0, 5.0], [35.0, 25.0]), "{:?}", bounds(&sk, &side_curves(&o, 0)));
    assert!(box_is(&sk, &side_curves(&o, 1), [-3.0, -3.0], [43.0, 33.0]), "{:?}", bounds(&sk, &side_curves(&o, 1)));
}

#[test]
fn offset_two_sides_of_one_curve_follows_the_sign_of_the_distance() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    // The bottom edge runs (0,0)-(40,0). Chain off, distance -5 and distance2 3: one line at
    // y = -5 and one at y = 3, each 40 long.
    let f = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": -5, "distance2": 3, "chain": false}));
    assert_eq!(f["sides"].as_array().map(Vec::len), Some(2), "{f}");
    let sk = sketch(&s);
    let (one, two) = (bounds(&sk, &side_curves(&f, 0)), bounds(&sk, &side_curves(&f, 1)));
    assert!(close(one.0.y, one.1.y) && close(two.0.y, two.1.y), "{one:?} {two:?}");
    assert!(close(one.0.y, -5.0) && close(two.0.y, 3.0), "{one:?} {two:?}");
    assert!(close(one.1.x - one.0.x, 40.0) && close(two.1.x - two.0.x, 40.0), "{one:?} {two:?}");
}

/// Each instance of an outward offset of a 40 by 30 rectangle, as a box one more step out.
fn offset_rings(sk: &solidcraft_sketch::Sketch, o: &Value, out: &[f64]) {
    for (index, out) in out.iter().copied().enumerate() {
        let curves = side_curves(o, index);
        assert_eq!(curves.len(), 4, "{o}");
        assert!(box_is(sk, &curves, [-out, -out], [40.0 + out, 30.0 + out]), "instance {}: {:?}", index + 1, bounds(sk, &curves));
    }
}

#[test]
fn offset_instances_stack_one_behind_another_at_the_same_distance() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    // Three instances outward by 5 from a 40 by 30 rectangle: rings 5, 10 and 15 out, each the
    // offset of the one before it.
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 5, "side": [20, -10], "instances": 3}));
    assert_eq!(o["instances"], 3, "{o}");
    let sides = o["sides"].as_array().unwrap().clone();
    assert_eq!(sides.len(), 3, "{o}");
    assert_eq!(sides.iter().map(|side| side["instance"].as_u64()).collect::<Vec<_>>(), vec![Some(1), Some(2), Some(3)], "{o}");
    assert_eq!(ids(&o["curves"]).len(), 12, "{o}");
    offset_rings(&sketch(&s), &o, &[5.0, 10.0, 15.0]);
    // One dimension drives the whole ladder, so every ring moves together when it changes.
    let param = o["param"].as_str().unwrap().to_string();
    assert!(sides.iter().all(|side| side["param"].as_str() == Some(param.as_str())), "{o}");
    assert_eq!(sketch(&s).constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::OffsetDistance { .. })).count(), 3);
    run(&mut s, "parameters.change", json!({"name": param, "expression": "8 mm"}));
    offset_rings(&sketch(&s), &o, &[8.0, 16.0, 24.0]);
}

#[test]
fn offset_instances_go_the_way_the_first_one_went() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    // Inward by 5: rings at (5,5)-(35,25) and (10,10)-(30,20). A later instance reads its side
    // from the ring it follows, so it never doubles back over the one before it.
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 5, "side": [20, 15], "instances": 2}));
    let sk = sketch(&s);
    assert!(box_is(&sk, &side_curves(&o, 0), [5.0, 5.0], [35.0, 25.0]), "{:?}", bounds(&sk, &side_curves(&o, 0)));
    assert!(box_is(&sk, &side_curves(&o, 1), [10.0, 10.0], [30.0, 20.0]), "{:?}", bounds(&sk, &side_curves(&o, 1)));
}

#[test]
fn offset_instances_stop_where_the_shape_runs_out() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let before = s.doc.to_json();
    // Inward by 5 twice reaches a 20 by 10 ring; a third would have no height left, so the
    // whole command is refused and names the instance that could not be made.
    let error = s.execute("sketch.offset", &json!({"curves": ["l1"], "distance": 5, "side": [20, 15], "instances": 3})).unwrap_err().to_string();
    assert!(error.contains("instance 3 of 3"), "{error}");
    assert_eq!(s.doc.to_json(), before, "a refused instance leaves the design alone");
    // Two of them still work on the same shape.
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 5, "side": [20, 15], "instances": 2}));
    assert_eq!(o["sides"].as_array().map(Vec::len), Some(2), "{o}");
}

/// Instances picked from an arc keep going inward: a slot with r5 ends, stepped 2 mm in three
/// times from an end arc. The third step would pass that arc's centre, so the command is
/// refused there, where the third instance used to turn round onto the first (its side was
/// read past the centre, outside the arc).
#[test]
fn offset_instances_from_an_arc_stop_where_the_arc_runs_out() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[-10, -5], [10, -5]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [10, 0], "start": [10, -5], "end": [10, 5]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 5], [-10, 5]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-10, 0], "start": [-10, 5], "end": [-10, -5]}));
    let before = s.doc.to_json();
    let error = s.execute("sketch.offset", &json!({"curves": ["a1"], "distance": 2, "side": [10, 0], "instances": 3})).unwrap_err().to_string();
    assert!(error.contains("instance 3 of 3"), "{error}");
    assert_eq!(s.doc.to_json(), before, "a refused instance leaves the design alone");
    let o = run(&mut s, "sketch.offset", json!({"curves": ["a1"], "distance": 2, "side": [10, 0], "instances": 2}));
    let sk = sketch(&s);
    let radii: Vec<f64> = o["sides"]
        .as_array()
        .unwrap()
        .iter()
        .map(|side| {
            let id = side["curves"].as_array().unwrap().iter().filter_map(|v| v.as_str()).find(|id| id.starts_with('a')).unwrap();
            let CurveKind::Arc { c, a, .. } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("{id} is no arc") };
            sk.points[c].pos.dist(sk.points[a].pos)
        })
        .collect();
    assert!(radii.len() == 2 && (radii[0] - 3.0).abs() < 1e-6 && (radii[1] - 1.0).abs() < 1e-6, "{radii:?}");
}

/// `side` is read off the picked curve itself: an arc's end of a slot left a hair of radius by
/// the first instance still makes the second go on inward, and run out of room, and a tiny
/// distance far from the origin still goes the way `side` says (a step a thousandth of it is
/// lost to rounding there).
#[test]
fn offset_side_is_read_off_the_picked_curve() {
    let mut s = new_sketch();
    let r = 2.0005;
    run(&mut s, "sketch.line", json!({"points": [[-10, -r], [10, -r]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [10, 0], "start": [10, -r], "end": [10, r]}));
    run(&mut s, "sketch.line", json!({"points": [[10, r], [-10, r]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-10, 0], "start": [-10, r], "end": [-10, -r]}));
    let error = s.execute("sketch.offset", &json!({"curves": ["a1"], "distance": 2, "side": [10, 0], "instances": 2})).unwrap_err().to_string();
    assert!(error.contains("instance 2 of 2"), "{error}");
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 1e8], [20, 1e8]]}));
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 0.000001, "side": [10, 99999999]}));
    let sk = sketch(&s);
    let out = o["curves"][0].as_str().unwrap();
    let CurveKind::Line { a, .. } = sk.curves[sk.curve_index(out).unwrap()].kind else { panic!("{out} is no line") };
    assert!(sk.points[a].pos.y < 1e8, "below, toward `side`: {:?}", sk.points[a].pos);
}

/// A rounded outline whose first curve is a corner arc: a point in the middle of the outline is
/// outside that small arc's circle, yet `side` still means "inside the outline" (#18606).
#[test]
fn offset_side_of_a_chain_starting_with_a_fillet_arc_means_the_outline_not_the_arc_circle() {
    let mut s = new_sketch();
    run(&mut s, "sketch.arc.center_point", json!({"center": [37, 3], "start": [37, 0], "end": [40, 3]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 3], [40, 27]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [37, 27], "start": [40, 27], "end": [37, 30]}));
    run(&mut s, "sketch.line", json!({"points": [[37, 30], [3, 30]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [3, 27], "start": [3, 30], "end": [0, 27]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 27], [0, 3]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [3, 3], "start": [0, 3], "end": [3, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[3, 0], [37, 0]]}));
    let inward = run(&mut s, "sketch.offset", json!({"curves": ["a1"], "distance": 2, "side": [20, 15]}));
    let sk = sketch(&s);
    let made = ids(&inward["curves"]);
    assert!(box_is(&sk, &made, [2.0, 2.0], [38.0, 28.0]), "inward: {:?}", bounds(&sk, &made));
    let outward = run(&mut s, "sketch.offset", json!({"curves": ["a1"], "distance": 2, "side": [100, 100]}));
    let sk = sketch(&s);
    let made = ids(&outward["curves"]);
    assert!(box_is(&sk, &made, [-2.0, -2.0], [42.0, 32.0]), "outward: {:?}", bounds(&sk, &made));
}

/// An open L of a line, a fillet arc and a line: a point on the inner side but beyond the arc's
/// circle is still inside the corner, read off the pieces nearest it (#18606).
#[test]
fn offset_side_of_an_open_chain_is_read_off_the_nearest_piece() {
    let mut s = new_sketch();
    run(&mut s, "sketch.arc.center_point", json!({"center": [5, 5], "start": [0, 5], "end": [5, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 5]]}));
    run(&mut s, "sketch.line", json!({"points": [[5, 0], [20, 0]]}));
    let inward = run(&mut s, "sketch.offset", json!({"curves": ["a1"], "distance": 2, "side": [11, 11]}));
    let sk = sketch(&s);
    let made = ids(&inward["curves"]);
    assert!(box_is(&sk, &made, [2.0, 2.0], [20.0, 20.0]), "inward: {:?}", bounds(&sk, &made));
    let outward = run(&mut s, "sketch.offset", json!({"curves": ["a1"], "distance": 2, "side": [-3, -3]}));
    let sk = sketch(&s);
    let made = ids(&outward["curves"]);
    assert!(box_is(&sk, &made, [-2.0, -2.0], [20.0, 20.0]), "outward: {:?}", bounds(&sk, &made));
}

#[test]
fn offset_instances_count_must_be_a_whole_number_within_the_cap() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    for count in [json!(0), json!(-1), json!(1.5), json!(101), json!("two"), json!(true)] {
        let params = json!({"curves": ["l1"], "distance": 1, "side": [20, -10], "instances": count.clone()});
        assert!(s.execute("sketch.offset", &params).is_err(), "instances {count} must be refused");
    }
    // No count, and a count of one, are the offset by itself.
    for count in [json!(null), json!(1), json!("1")] {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 1, "side": [20, -10], "instances": count}));
        assert_eq!(o["instances"], 1, "{o}");
        assert_eq!(o["sides"].as_array().map(Vec::len), Some(1), "{o}");
        assert_eq!(ids(&o["curves"]).len(), 4, "{o}");
    }
}

#[test]
fn offset_instances_into_a_circle_run_out_at_the_centre() {
    let mut s = new_sketch();
    let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    let radii = |s: &Session, o: &Value| -> Vec<f64> {
        let sk = sketch(s);
        o["sides"]
            .as_array()
            .unwrap()
            .iter()
            .map(|side| match sk.curves.get(sk.curve_index(ids(&side["curves"])[0].as_str()).unwrap()).unwrap().kind {
                CurveKind::Circle { r, .. } => r,
                ref other => panic!("{other:?}"),
            })
            .collect()
    };
    // Inward by 3 from a 10 mm circle: rings at 7, 4 and 1 mm.
    let o = run(&mut s, "sketch.offset", json!({"curves": [c.clone()], "distance": 3, "side": [0, 0], "instances": 3}));
    let got = radii(&s, &o);
    assert!(got.iter().zip([7.0, 4.0, 1.0]).all(|(a, b)| close(*a, b)), "{got:?}");
    let before = s.doc.to_json();
    // A fourth has nothing left to take. The ladder has to run out here: a step past a ring
    // smaller than the distance lands beyond the centre, and reading that as the outward side
    // turned the ladder round and grew it again (1, 4, 1, 4 ...) rather than refusing.
    let error = s.execute("sketch.offset", &json!({"curves": [c.clone()], "distance": 3, "side": [0, 0], "instances": 4})).unwrap_err().to_string();
    assert!(error.contains("instance 4 of 4"), "{error}");
    assert!(error.contains("no size"), "{error}");
    assert_eq!(s.doc.to_json(), before, "a refused instance leaves the design alone");
    // Outward is unaffected: every ring is one distance larger than the last.
    let out = run(&mut s, "sketch.offset", json!({"curves": [c], "distance": 3, "side": [40, 0], "instances": 3}));
    let got = radii(&s, &out);
    assert!(got.iter().zip([13.0, 16.0, 19.0]).all(|(a, b)| close(*a, b)), "{got:?}");
}

/// #37046: an arc on its own, offset toward its centre by more than its radius, says how to offset
/// it outward too, and that works.
#[test]
fn offset_of_a_small_arc_inward_names_the_way_out() {
    let mut s = new_sketch();
    let arc = json!({"center": [0, 0], "start": [1.4, 0], "end": [0, 1.4]});
    let a = ids(&run(&mut s, "sketch.arc.center_point", arc)["curves"])[0].clone();
    let error = s.execute("sketch.offset", &json!({"curves": [a.clone()], "distance": 2, "side": [0, 0]})).unwrap_err().to_string();
    assert!(error.contains("collapses an arc") && error.contains("Change Flip"), "{error}");
    assert_eq!(sketch(&s).curves.len(), 1);
    run(&mut s, "sketch.offset", json!({"curves": [a], "distance": 2, "side": [5, 5]}));
    assert_eq!(sketch(&s).curves.len(), 2);
}

/// #10093: a Ø4 mm circle offset 4 mm inward made nothing visible and said nothing. Inward by d
/// the copy's radius is 2 - d, so at d = 4 (and already at d = 2, the radius itself) there is
/// no circle to draw: the offset is refused with a message that says so, and the sketch keeps
/// only the source. Just under the radius still makes a copy, of radius 2 - 1.9 = 0.1.
#[test]
fn offset_of_a_circle_inward_by_its_radius_or_more_is_refused_not_silent() {
    let mut s = new_sketch();
    let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 4}))["curves"])[0].clone();
    let before = s.doc.to_json();
    for distance in [4.0, 2.0] {
        let error = s.execute("sketch.offset", &json!({"curves": [c.clone()], "distance": distance, "side": [0, 0]})).unwrap_err().to_string();
        assert!(error.contains("the offset circle would have no size"), "{distance}: {error}");
        assert!(error.contains("Change Flip"), "{distance}: the way out is named: {error}");
        assert_eq!(s.doc.to_json(), before, "{distance}: a refused offset adds nothing");
    }
    // Both sides at once have no other direction to turn to.
    let error = s.execute("sketch.offset", &json!({"curves": [c.clone()], "distance": 4, "symmetric": true})).unwrap_err().to_string();
    assert!(error.contains("outward only") && !error.contains("Flip"), "{error}");
    assert_eq!(sketch(&s).curves.len(), 1);
    let o = run(&mut s, "sketch.offset", json!({"curves": [c], "distance": 1.9, "side": [0, 0]}));
    let sk = sketch(&s);
    let copy = sk.curve_index(&ids(&o["curves"])[0]).unwrap();
    assert!(matches!(sk.curves[copy].kind, CurveKind::Circle { r, .. } if close(r, 0.1)), "{o}");
}

#[test]
fn offset_instances_follow_each_side_of_a_symmetric_offset() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    // Symmetric by 5, two instances: both ways get a second ring a further 5 out, so the four
    // rings are 5 and 10 inside and 5 and 10 outside.
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 5, "symmetric": true, "instances": 2}));
    let sides = o["sides"].as_array().unwrap().clone();
    assert_eq!(sides.len(), 4, "{o}");
    assert_eq!(sides.iter().filter(|side| side["instance"] == 2).count(), 2, "{o}");
    let sk = sketch(&s);
    let mut boxes: Vec<[f64; 4]> = sides
        .iter()
        .map(|side| {
            let (lo, hi) = bounds(&sk, &ids(&side["curves"]));
            [lo.x, lo.y, hi.x, hi.y]
        })
        .collect();
    boxes.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let want = [[-10.0, -10.0, 50.0, 40.0], [-5.0, -5.0, 45.0, 35.0], [5.0, 5.0, 35.0, 25.0], [10.0, 10.0, 30.0, 20.0]];
    for (got, want) in boxes.iter().zip(&want) {
        assert!(got.iter().zip(want).all(|(a, b)| close(*a, *b)), "{boxes:?}");
    }
}

#[test]
fn offset_both_sides_of_a_rounded_boundary_keep_separate_associations() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-38, -33], "p1": [38, 33]}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.start", "l1.end", "l2.end", "l3.end"], "radius": "1 mm"}));
    // A 76 by 66 boundary with 1 mm corners, offset symmetrically by 0.2: 75.6 by 65.6 with
    // 0.8 mm corners inside, and 76.4 by 66.4 with 1.2 mm corners outside.
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 0.2, "symmetric": true}));
    let sides = o["sides"].as_array().unwrap().clone();
    assert_eq!(sides.len(), 2, "{o}");
    // Each side is its own offset association; a single side still reports the one it always did.
    let associations: Vec<&str> = sides.iter().filter_map(|x| x["association"].as_str()).collect();
    assert_eq!(associations.len(), 2, "{o}");
    assert_ne!(associations[0], associations[1], "{o}");
    assert!(o["association"].is_null(), "two sides name no single association: {o}");
    let sk = sketch(&s);
    assert_eq!(sk.offsets.len(), 2);
    for association in &associations {
        assert_eq!(sk.offset_boundary(association).unwrap().len(), 8, "{association}");
    }
    let radii = |curves: &[String]| {
        let mut r: Vec<f64> = curves
            .iter()
            .filter_map(|id| {
                let CurveKind::Arc { c, a, .. } = sk.curves.get(sk.curve_index(id)?)?.kind else { return None };
                Some(sk.point(c)?.dist(sk.point(a)?))
            })
            .collect();
        r.sort_by(f64::total_cmp);
        r
    };
    let (a, b) = (side_curves(&o, 0), side_curves(&o, 1));
    let (ra, rb) = (radii(&a), radii(&b));
    assert_eq!((ra.len(), rb.len()), (4, 4), "{ra:?} {rb:?}");
    let shrunk = ra.iter().all(|r| close(*r, 0.8)) && rb.iter().all(|r| close(*r, 1.2));
    let grown = rb.iter().all(|r| close(*r, 0.8)) && ra.iter().all(|r| close(*r, 1.2));
    assert!(shrunk || grown, "{ra:?} {rb:?}");
    let small = if shrunk { &a } else { &b };
    let large = if shrunk { &b } else { &a };
    assert!(box_is(&sk, small, [-37.8, -32.8], [37.8, 32.8]), "{:?}", bounds(&sk, small));
    assert!(box_is(&sk, large, [-38.2, -33.2], [38.2, 33.2]), "{:?}", bounds(&sk, large));
}

#[test]
fn offset_both_sides_of_a_circle_are_concentric() {
    let mut s = new_sketch();
    let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    // Symmetric by 3 on a 10 mm circle: a 7 mm circle and a 13 mm one, both about the centre.
    let o = run(&mut s, "sketch.offset", json!({"curves": [c], "distance": 3, "symmetric": true}));
    let sk = sketch(&s);
    let radius = |id: &str| match sk.curves.get(sk.curve_index(id).unwrap()).unwrap().kind {
        CurveKind::Circle { c, r } => (sk.point(c).unwrap(), r),
        _ => panic!("not a circle"),
    };
    let made = ids(&o["curves"]);
    assert_eq!(made.len(), 2, "{o}");
    let (p0, r0) = radius(&made[0]);
    let (p1, r1) = radius(&made[1]);
    assert!(p0.dist(Vec2::default()) < 1e-9 && p1.dist(Vec2::default()) < 1e-9);
    assert!(close(r0, 7.0) && close(r1, 13.0), "{r0} {r1}");
    // A circle whose inward side would be offset away to nothing is refused, both sides with it.
    assert!(s.execute("sketch.offset", &json!({"curves": [c], "distance": 10, "symmetric": true})).is_err());
}

#[test]
fn an_offset_circle_takes_its_radius_from_the_source() {
    // #9264: the offset rebuilds a circle's radius from its source after the solve, but the
    // solve still counted that radius as an unknown: a dimensioned circle and its offset
    // reported 1 degree of freedom.
    let mut s = new_sketch();
    let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": "origin", "radius": 25}))["curves"])[0].clone();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [c], "type": "diameter", "value": "d = 50"}));
    assert_eq!(d["sketch"]["dof"], 0, "{d}");
    let o = run(&mut s, "sketch.offset", json!({"curves": [c], "distance": 5, "side": [40, 0]}));
    assert_eq!(o["sketch"]["dof"], 0, "the offset circle's radius follows its source: {o}");
    let out = ids(&o["curves"])[0].clone();
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "60"}));
    let sk = sketch(&s);
    let CurveKind::Circle { r, .. } = sk.curves[sk.curve_index(&out).unwrap()].kind else { panic!("{out} is not a circle") };
    assert!(close(r, 35.0), "30 mm source plus 5 mm: {r}");
}

#[test]
fn offset_refuses_the_combinations_that_would_be_guesswork() {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    let refused = |s: &mut Session, p: Value| s.execute("sketch.offset", &p).unwrap_err().to_string();
    let e = refused(&mut s, json!({"curves": [l[0]], "distance": 5, "symmetric": true, "side": [20, 15]}));
    assert!(e.contains("no side left to pick"), "{e}");
    let e = refused(&mut s, json!({"curves": [l[0]], "distance": 5, "symmetric": true, "distance2": 3}));
    assert!(e.contains("`distance2` or `symmetric`"), "{e}");
    let e = refused(&mut s, json!({"curves": [l[0]], "distance": 5, "distance2": -3}));
    assert!(e.contains("`distance2` must be a positive length"), "{e}");
    let e = refused(&mut s, json!({"curves": [l[0]], "distance": 5, "distance2": 0}));
    assert!(e.contains("`distance2` must be a positive length"), "{e}");
    let e = refused(&mut s, json!({"curves": [l[0]], "distance": 5, "direction": "negative"}));
    assert!(e.contains("no negative direction"), "{e}");
    let e = refused(&mut s, json!({"curves": [l[0]], "distance": 5, "direction": "sideways"}));
    assert!(e.contains("unknown direction"), "{e}");
    // An inward side the shape cannot hold refuses the whole command, the outward side with it.
    let e = refused(&mut s, json!({"curves": [l[0]], "distance": 20, "symmetric": true}));
    assert!(e.contains("larger than the shape allows"), "{e}");
    assert_eq!(sketch(&s).curves.len(), 4, "a refused offset leaves the sketch alone");
    // `direction: symmetric` is the word `solid.extrude` uses, and it means the same here.
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 5, "direction": "symmetric"}));
    assert_eq!(o["sides"].as_array().map(Vec::len), Some(2), "{o}");
}

/// #36504: the splines whose one end curls back over the middle. Their offsets came nearer to that
/// end than the distance with no message; each is cut there into two curves now. At a distance the
/// whole offset keeps it is one curve, as before.
#[test]
fn an_offset_is_cut_where_its_splines_end_comes_nearer_than_the_distance() {
    let curl = json!([[-20, 0], [-10, 0], [0, 0], [10, 0], [20, 0], [20, 10], [10, 14], [0, 12], [0, 8], [0, 3]]);
    let hook = json!([[-15, 0], [-5, 0], [0, 0], [5, 0], [9, 0], [10, -5], [6, -8], [1, -6], [1, -5], [0, -2]]);
    for (points, distance, curves) in [(&curl, "2", 2), (&curl, "2.5", 2), (&hook, "-1.5", 2), (&hook, "-1", 1)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.spline.control_point", json!({"points": points}));
        let o = run(&mut s, "sketch.offset", json!({"curves": ["s1"], "distance": distance, "chain": false}));
        assert_eq!(o["curves"].as_array().map(Vec::len), Some(curves), "{distance}: {o}");
        assert_eq!(sketch(&s).clear_offsets.len(), 1);
    }

    // An offset of an older design is not looked at until its distance is edited. This one holds
    // at 0.9 mm; at 1.5 mm it would be two curves, so the edit is refused and says what to do.
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.control_point", json!({"points": hook}));
    let o = run(&mut s, "sketch.offset", json!({"curves": ["s1"], "distance": "-1", "chain": false}));
    let param = o["param"].as_str().unwrap().to_string();
    let id = s.active_sketch.unwrap();
    s.doc_mut().sketch_mut(id).unwrap().clear_offsets.clear();
    let e = s.execute("parameters.change", &json!({"name": param, "expression": "1.5 mm"})).unwrap_err().to_string();
    assert!(e.contains("break the offset and make it again"), "{e}");
    assert!(s.doc.sketch(id).unwrap().clear_offsets.is_empty(), "a refused edit leaves the sketch alone");
    run(&mut s, "parameters.change", json!({"name": param, "expression": "0.9 mm"}));
    assert_eq!(s.doc.sketch(id).unwrap().clear_offsets.len(), 1);
}

/// The same where the distance reads a driven dimension of an earlier sketch: its new value is
/// known only once that sketch is solved again.
#[test]
fn an_older_offset_whose_distance_reads_a_driven_dimension_is_looked_at_when_that_changes() {
    let hook = json!([[-15, 0], [-5, 0], [0, 0], [5, 0], [9, 0], [10, -5], [6, -8], [1, -6], [1, -5], [0, -2]]);
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "1 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [1, 4]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "w"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l3"], "driven": true, "name": "gap"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": hook}));
    let o = run(&mut s, "sketch.offset", json!({"curves": ["s1"], "distance": "-1", "chain": false}));
    let param = o["param"].as_str().unwrap().to_string();
    let id = s.active_sketch.unwrap();
    run(&mut s, "parameters.change", json!({"name": param, "expression": "gap"}));
    run(&mut s, "sketch.finish", json!({}));
    s.doc_mut().sketch_mut(id).unwrap().clear_offsets.clear();
    s.refresh();
    let e = s.execute("parameters.change", &json!({"name": "w", "expression": "1.5 mm"})).unwrap_err().to_string();
    assert!(e.contains("break the offset and make it again"), "{e}");
    assert!(s.doc.sketch(id).unwrap().clear_offsets.is_empty(), "a refused edit leaves the sketch alone");
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "0.9 mm"}));
    assert_eq!(s.doc.sketch(id).unwrap().clear_offsets.len(), 1);
    let after = s.model.state().sketch(id).unwrap().sketch.clone();
    assert!((after.freeform_offsets.first().map_or_else(|| after.freeform_chain_offsets[0].distance, |o| o.distance).abs() - 0.9).abs() < 1e-9);
    assert_eq!(after.clear_offsets.len(), 1, "the refreshed model has the mark too");
}

/// #32535: a 62 x 48 rectangle with one corner cut off by 0.8 mm, offset inward by 4.5 mm. The
/// cut's 1.13 mm line has no copy at that distance: the copies of the sides beside it meet at
/// (57.5, 43.5) before it starts. The whole offset was refused as "larger than the shape allows",
/// though the shape is 48 mm wide. The short line is left out now and its neighbours meet at their
/// crossing: the offset is the rectangle (4.5, 4.5) … (57.5, 43.5), four lines. At 0.3 mm the cut
/// still has its copy (five lines), and a distance the outline has no room for is refused as before.
#[test]
fn offset_leaves_out_a_short_line_its_neighbours_run_over() {
    let outline = |s: &mut Session| run(s, "sketch.line", json!({"points": [[0, 0], [62, 0], [62, 47.2], [61.2, 48], [0, 48]], "closed": true}));
    let mut s = new_sketch();
    outline(&mut s);
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 4.5, "side": [47, 6], "chain": true}));
    let made: Vec<String> = o["curves"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
    assert_eq!(made.len(), 4, "{o}");
    let sk = sketch(&s);
    let mut corners: Vec<(f64, f64)> = Vec::new();
    for id in &made {
        let CurveKind::Line { a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("{id} is no line") };
        for p in [sk.point(a).unwrap(), sk.point(b).unwrap()] {
            if !corners.iter().any(|c| (c.0 - p.x).abs() < 1e-9 && (c.1 - p.y).abs() < 1e-9) {
                corners.push((p.x, p.y));
            }
        }
    }
    corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let want = [(4.5, 4.5), (4.5, 43.5), (57.5, 4.5), (57.5, 43.5)];
    assert_eq!(corners.len(), 4, "{corners:?}");
    for (got, want) in corners.iter().zip(want) {
        assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9, "{corners:?}");
    }
    // The offset still follows its outline: the bottom side 2 mm lower takes the copy with it.
    run(&mut s, "sketch.drag", json!({"entity": "l1.start", "from": [0, 0], "to": [0, -2]}));
    let mut moved = sketch(&s).clone();
    assert!(moved.refresh_offsets().is_ok(), "{:?}", moved.refresh_offsets());

    // The line left out stays out only while it is run over. At 0.3 mm its copy has room, and
    // the copies of the sides beside it would meet at (61.7, 47.7), outside the outline (past the
    // cut, x + y = 109.2): the change is refused and the offset stays as it was.
    let param = o["param"].as_str().unwrap().to_string();
    let e = s.execute("parameters.change", &json!({"name": param, "expression": "0.3 mm"})).unwrap_err().to_string();
    assert!(e.contains("left out has room for a copy now"), "{e}");
    let corner = |s: &Session| {
        let sk = sketch(s);
        made.iter().any(|id| {
            let CurveKind::Line { a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("{id} is no line") };
            [a, b].iter().any(|p| sk.point(*p).unwrap().dist(Vec2::new(57.5, 43.5)) < 1e-9)
        })
    };
    assert!(corner(&s), "the offset is still the one made at 4.5 mm");
    // 4 mm still runs the cut over: its copy would be 1.131 - 2 · 4 · tan 22.5° = -2.18 mm long.
    run(&mut s, "parameters.change", json!({"name": param, "expression": "4 mm"}));
    assert!(!corner(&s));
    // The same for a cut made long enough to keep a copy at 4.5 mm: with 10 mm legs, from
    // (62, 38) to (52, 48), its copy is 14.142 - 2 · 4.5 · tan 22.5° = 10.41 mm long.
    let mut s = new_sketch();
    outline(&mut s);
    run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 4.5, "side": [47, 6], "chain": true}));
    let mut longer = sketch(&s).clone();
    let CurveKind::Line { a, b } = longer.curves[longer.curve_index("l3").unwrap()].kind else { panic!("l3 is the cut") };
    assert!(longer.point(a).unwrap().dist(Vec2::new(62.0, 47.2)) < 1e-9 && longer.point(b).unwrap().dist(Vec2::new(61.2, 48.0)) < 1e-9);
    longer.points[a].pos = Vec2::new(62.0, 38.0);
    longer.points[b].pos = Vec2::new(52.0, 48.0);
    let e = longer.refresh_offsets().unwrap_err().to_string();
    assert!(e.contains("left out has room for a copy now"), "{e}");

    // Started from the cut itself, the line that is left out: the same four corners. The pick
    // counted as one the offset never took, and the command failed.
    let mut s = new_sketch();
    outline(&mut s);
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l3"], "distance": 4.5, "side": [47, 6], "chain": true}));
    let made: Vec<&str> = o["curves"].as_array().unwrap().iter().map(|c| c.as_str().unwrap()).collect();
    assert_eq!(made.len(), 4, "{o}");
    let sk = sketch(&s);
    for want in [(4.5, 4.5), (4.5, 43.5), (57.5, 4.5), (57.5, 43.5)] {
        let ends = made.iter().filter(|id| {
            let CurveKind::Line { a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("{id} is no line") };
            [a, b].iter().any(|p| sk.point(*p).unwrap().dist(Vec2::new(want.0, want.1)) < 1e-9)
        });
        assert_eq!(ends.count(), 2, "two of the four lines end at {want:?}: {o}");
    }

    // Near enough from the start, the cut keeps its copy.
    let mut s = new_sketch();
    outline(&mut s);
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 0.3, "side": [47, 6], "chain": true}));
    assert_eq!(o["curves"].as_array().map(Vec::len), Some(5), "{o}");

    // No room at all: every side is run over, none is left out, and the offset is refused.
    let mut s = new_sketch();
    outline(&mut s);
    let before = sketch(&s).curves.len();
    let e = s.execute("sketch.offset", &json!({"curves": ["l1"], "distance": 30, "side": [47, 6], "chain": true})).unwrap_err().to_string();
    assert!(e.contains("larger than the shape allows"), "{e}");
    assert_eq!(sketch(&s).curves.len(), before);
}

/// #11251: an L, 60 x 40 with 20 mm legs, its inside corner rounded with 3 mm, offset outward by
/// more than the round's radius. The copies of the sides beside the round cross at (20 + d, 20 + d)
/// before either gets to it, so the offset has a sharp corner there. It was refused as "the offset
/// collapses an arc". Below 3 mm the round keeps its copy.
#[test]
fn offset_turns_a_fillet_it_uses_up_into_a_corner() {
    let outline = |s: &mut Session, r: f64| {
        run(s, "sketch.line", json!({"points": [[20, 20.0 + r], [20, 40], [0, 40], [0, 0], [60, 0], [60, 20], [20.0 + r, 20]]}));
        run(s, "sketch.arc.center_point", json!({"center": [20.0 + r, 20.0 + r], "start": [20, 20.0 + r], "end": [20.0 + r, 20]}));
    };
    let corner = |s: &Session, made: &[String], at: Vec2| {
        let sk = sketch(s);
        let ends = made.iter().filter(|id| {
            let CurveKind::Line { a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { return false };
            [a, b].iter().any(|p| sk.point(*p).unwrap().dist(at) < 1e-9)
        });
        ends.count() == 2
    };
    // The last pick is the round itself, the curve that is left out.
    for (d, pick) in [(3.0, "l1"), (4.0, "l1"), (6.0, "l1"), (6.0, "a1")] {
        let mut s = new_sketch();
        outline(&mut s, 3.0);
        let o = run(&mut s, "sketch.offset", json!({"curves": [pick], "distance": d, "side": [50, 35], "chain": true}));
        let made = ids(&o["curves"]);
        assert_eq!(made.len(), 6, "{d} from {pick}: {o}");
        for at in [(20.0 + d, 20.0 + d), (20.0 + d, 40.0 + d), (-d, 40.0 + d), (-d, -d), (60.0 + d, -d), (60.0 + d, 20.0 + d)] {
            assert!(corner(&s, &made, Vec2::new(at.0, at.1)), "{d} from {pick}: no corner at {at:?}");
        }
    }
    let mut s = new_sketch();
    outline(&mut s, 3.0);
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 2, "side": [50, 35], "chain": true}));
    assert_eq!(ids(&o["curves"]).len(), 7, "{o}");

    // The corner follows a new distance while the round has no copy. At 2 mm it has one, and the
    // corner would lie outside the offset: the change is refused and the offset stays.
    let mut s = new_sketch();
    outline(&mut s, 3.0);
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 6, "side": [50, 35], "chain": true}));
    let (made, param) = (ids(&o["curves"]), o["param"].as_str().unwrap().to_string());
    run(&mut s, "parameters.change", json!({"name": param, "expression": "4 mm"}));
    assert!(corner(&s, &made, Vec2::new(24.0, 24.0)));
    let e = s.execute("parameters.change", &json!({"name": param, "expression": "2 mm"})).unwrap_err().to_string();
    assert!(e.contains("left out has room for a copy now"), "{e}");
    assert!(corner(&s, &made, Vec2::new(24.0, 24.0)), "the offset is still the one made at 4 mm");
    // The round it left out is saved with it, so a design opened again refuses the same change.
    let saved = serde_json::to_string(&sketch(&s)).unwrap();
    let mut opened: solidcraft_sketch::Sketch = serde_json::from_str(&saved).unwrap();
    assert_eq!(opened.offsets[0].left_out, ["a1"]);
    for constraint in &mut opened.constraints {
        if let ConstraintKind::OffsetDistance { value, .. } = &mut constraint.kind {
            *value *= 0.5;
        }
    }
    assert!(opened.refresh_offsets().is_err());

    // The same round on an open chain, and the outline's outer corners rounded, offset inward.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[60, 20], [23, 20]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [23, 23], "start": [20, 23], "end": [23, 20]}));
    run(&mut s, "sketch.line", json!({"points": [[20, 23], [20, 40]]}));
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 5, "side": [50, 35], "chain": true}));
    let made = ids(&o["curves"]);
    assert_eq!(made.len(), 2, "{o}");
    assert!(corner(&s, &made, Vec2::new(25.0, 25.0)), "{o}");
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[2, 0], [60, 0], [60, 20], [20, 20], [20, 40], [0, 40], [0, 2]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [2, 2], "start": [0, 2], "end": [2, 0]}));
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 5, "side": [10, 10], "chain": true}));
    let made = ids(&o["curves"]);
    assert_eq!(made.len(), 6, "{o}");
    assert!(corner(&s, &made, Vec2::new(5.0, 5.0)), "{o}");

    // A distance the outline has no room for stays refused, and the sketch keeps what it had.
    let before = sketch(&s).curves.len();
    s.execute("sketch.offset", &json!({"curves": ["l1"], "distance": 12, "side": [10, 10], "chain": true})).unwrap_err();
    assert_eq!(sketch(&s).curves.len(), before);
}

/// #11251: the copies beside a used-up fillet have to cross between their own ends. An arc about
/// (6, 0) with radius 5 runs clockwise to (1, 0), a fillet of 1 mm from there to (0, 1), and a line on
/// to (-10, 1). At 2 mm the copies' supports cross at (6 - sqrt(48), -1), 0.1436 rad before the arc's
/// end. An arc of 0.3 rad reaches it and is cut there; one of 0.05 rad starts after it, and joined
/// there its copy would run nearly all the way round: that offset is refused.
#[test]
fn offset_joins_an_arc_beside_a_used_up_fillet_only_within_its_sweep() {
    let chain = |sweep: f64| {
        let mut s = new_sketch();
        let far = [6.0 - 5.0 * sweep.det_cos(), -5.0 * sweep.det_sin()];
        run(&mut s, "sketch.arc.center_point", json!({"center": [6, 0], "start": [1, 0], "end": far}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [1, 0], "end": [0, 1]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 1], [-10, 1]]}));
        s
    };
    let offset = json!({"curves": ["l1"], "distance": 2, "side": [-5, 0.5], "chain": true});
    let mut s = chain(0.05);
    let e = s.execute("sketch.offset", &offset).unwrap_err().to_string();
    assert!(e.contains("collapses an arc"), "{e}");
    assert_eq!(sketch(&s).curves.len(), 3);

    let mut s = chain(0.3);
    let made = ids(&run(&mut s, "sketch.offset", offset)["curves"]);
    let sk = sketch(&s);
    let corner = Vec2::new(6.0 - 48f64.sqrt(), -1.0);
    let ends: Vec<[Vec2; 2]> = made
        .iter()
        .map(|id| match sk.curves[sk.curve_index(id).unwrap()].kind {
            CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } => [sk.point(a).unwrap(), sk.point(b).unwrap()],
            ref other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(ends.len(), 2, "{ends:?}");
    assert!(ends.iter().all(|e| e.iter().any(|p| p.dist(corner) < 1e-9)), "{ends:?}");
    // The arc's far end stays 7 mm from its centre on the same ray.
    let far = Vec2::new(6.0 - 7.0 * 0.3f64.det_cos(), -7.0 * 0.3f64.det_sin());
    assert!(ends.iter().flatten().any(|p| p.dist(far) < 1e-9), "{ends:?}");
}

/// #11251, #32535: a construction arc between the ends of a short line the offset left out is not
/// the curve it left out. It would have room for a copy, but the offset stays as it is.
#[test]
fn offset_minds_no_construction_arc_across_a_line_it_left_out() {
    for ends in [[[61.2, 48.0], [62.0, 47.2]], [[62.0, 47.2], [61.2, 48.0]]] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[62, 0], [62, 47.2], [61.2, 48], [0, 48]]}));
        run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 4.5, "side": [30, 20], "chain": true}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [70, 56], "start": ends[0], "end": ends[1], "construction": true}));
        let mut sk = sketch(&s).clone();
        assert!(sk.refresh_offsets().is_ok(), "{:?}", sk.refresh_offsets());
    }
}

/// #11251: a corner rounded after the offset was made is no arc the offset left out, though the round
/// has room for a copy. The offset keeps its sharp corner there and still follows a new length of a
/// side and a new distance. The rounds an offset did leave out are saved with it.
#[test]
fn offset_keeps_its_corner_over_a_fillet_made_after_it() {
    for (side, inward) in [([20, -10], false), ([20, 15], true)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        let length = run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "40 mm"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": "30 mm"}));
        let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 2, "side": side, "chain": true}));
        let (made, distance) = (ids(&o["curves"]), o["param"].as_str().unwrap().to_string());
        run(&mut s, "sketch.fillet", json!({"points": ["l2.end"], "radius": "5 mm"}));
        // The offset's lines run the whole width and height, `out` past the outline on each side.
        let reaches = |s: &Session, width: f64, out: f64| {
            let sk = sketch(s);
            assert!(sk.offsets.iter().all(|o| o.left_out.is_empty()), "{:?}", sk.offsets);
            let mut lengths: Vec<f64> = made
                .iter()
                .map(|id| match sk.curves[sk.curve_index(id).unwrap()].kind {
                    CurveKind::Line { a, b } => sk.point(a).unwrap().dist(sk.point(b).unwrap()),
                    ref other => panic!("{other:?}"),
                })
                .collect();
            lengths.sort_by(f64::total_cmp);
            let expected = [30.0 + 2.0 * out, 30.0 + 2.0 * out, width + 2.0 * out, width + 2.0 * out];
            assert!(lengths.iter().zip(expected).all(|(l, e)| (l - e).abs() < 1e-6) && lengths.len() == 4, "{lengths:?}, not {expected:?}");
        };
        let sign = if inward { -1.0 } else { 1.0 };
        reaches(&s, 40.0, 2.0 * sign);
        run(&mut s, "parameters.change", json!({"name": length["param"], "expression": "50 mm"}));
        reaches(&s, 50.0, 2.0 * sign);
        run(&mut s, "parameters.change", json!({"name": distance, "expression": "3 mm"}));
        reaches(&s, 50.0, 3.0 * sign);
    }
}

/// An outline with a neck: an inward offset wider than half the neck would pinch it into two,
/// which one outline can't be. The offset is refused, and the sketch keeps what it had, where
/// it used to be drawn as a loop back over itself (found by fuzzing). Narrower, it is made; an
/// outline that already crosses itself (a bow tie) still gets its crossing offset.
#[test]
fn offset_refuses_an_outline_that_would_loop_over_itself() {
    let necked = |s: &mut Session| {
        run(s, "sketch.arc.three_point", json!({"start": [-18.297, -25.082], "end": [16.306, -24.151], "through": [-1.25, -15.158]}));
        run(s, "sketch.arc.three_point", json!({"start": [16.306, -24.151], "end": [12.319, -5.785], "through": [21.544, -13.398]}));
        run(s, "sketch.line", json!({"points": [[12.319, -5.785], [19.695, 22.256], [-2.01, 25.074], [-12.378, 20.824], [-24.959, -8.303]]}));
        run(s, "sketch.arc.three_point", json!({"start": [-24.959, -8.303], "end": [-18.297, -25.082], "through": [-19.508, -15.851]}));
    };
    let mut s = new_sketch();
    necked(&mut s);
    let curves = sketch(&s).curves.len();
    let e = s.execute("sketch.offset", &json!({"curves": ["a1"], "distance": 3.71, "side": [0, 0]})).unwrap_err().to_string();
    assert!(e.contains("would cross"), "{e}");
    assert_eq!(sketch(&s).curves.len(), curves, "a refused offset leaves the sketch alone");
    let o = run(&mut s, "sketch.offset", json!({"curves": ["a1"], "distance": 1, "side": [0, 0]}));
    assert_eq!(ids(&o["curves"]).len(), 7, "{o}");
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 20], [20, 0], [0, 20]], "closed": true}));
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 1, "side": [10, -5]}));
    assert_eq!(ids(&o["curves"]).len(), 4, "{o}");
    // The same bow tie split where it crosses itself only touches itself there: it too keeps
    // its offset.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 10], [20, 20], [20, 0], [0, 20]], "closed": true}));
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 1, "side": [10, -5]}));
    assert_eq!(ids(&o["curves"]).len(), 5, "{o}");
    // A dumbbell whose neck is 2 high: inward by exactly 1 the neck's two sides land on one
    // another, which is no outline either; a little less is made.
    let dumbbell = [[0, 0], [4, 0], [4, 1], [8, 1], [8, 0], [12, 0], [12, 4], [8, 4], [8, 3], [4, 3], [4, 4], [0, 4]];
    for (distance, made) in [(1.0, false), (0.9, true)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": dumbbell, "closed": true}));
        let r = s.execute("sketch.offset", &json!({"curves": ["l1"], "distance": distance, "side": [2, 2]}));
        assert_eq!(r.is_ok(), made, "{distance}: {r:?}");
    }
}

#[test]
fn offset_one_side_still_reports_one_set_of_curves_and_its_association() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-38, -33], "p1": [38, 33]}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.start", "l1.end", "l2.end", "l3.end"], "radius": "1 mm"}));
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 0.2, "side": [0, 0]}));
    assert_eq!(o["sides"].as_array().map(Vec::len), Some(1), "{o}");
    let association = o["association"].as_str().unwrap().to_string();
    assert_eq!(o["sides"][0]["association"].as_str(), Some(association.as_str()), "{o}");
    assert_eq!(ids(&o["curves"]), ids(&o["sides"][0]["curves"]), "{o}");
    assert!(close(o["sides"][0]["distance"].as_f64().unwrap().abs(), 0.2), "{o}");
}

#[test]
fn offset_driver_edits_reopens_and_undoes_without_moving_sources() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]}));
    let original = sketch(&s).points.clone();
    let result = run(&mut s, "sketch.offset", json!({"curves":["l1"],"distance":"2 mm","side":[20,-10]}));
    let param = result["param"].as_str().unwrap().to_string();
    let outputs = ids(&result["curves"]);
    let check = |s: &Session, distance: f64| {
        let state = s.world_state().unwrap();
        let sk = &state.sketch(1).unwrap().sketch;
        assert!((sk.offset_distance(&outputs[0]).unwrap().abs() - distance).abs() < 1e-8);
        let constraint = sk.constraints.iter().find(|c| c.param.as_deref() == Some(&param)).unwrap();
        assert!(solidcraft_sketch::dim_frame(sk, &constraint.kind).is_some());
        for (a, b) in sk.points.iter().zip(&original) {
            assert!(a.pos.dist(b.pos) < 1e-7);
        }
        let boundary =
            outputs.iter().flat_map(|id| sk.segs(sk.curve_index(id).unwrap())).flat_map(|s| [s.point_at(0.0), s.point_at(1.0)]).collect::<Vec<_>>();
        let min_x = boundary.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let max_x = boundary.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let min_y = boundary.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let max_y = boundary.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        assert!((min_x + distance).abs() < 1e-7 && (max_x - 40.0 - distance).abs() < 1e-7);
        assert!((min_y + distance).abs() < 1e-7 && (max_y - 30.0 - distance).abs() < 1e-7);
    };
    check(&s, 2.0);
    run(&mut s, "parameters.change", json!({"name":param,"expression":"4 mm"}));
    check(&s, 4.0);
    run(&mut s, "edit.undo", json!({}));
    check(&s, 2.0);
    run(&mut s, "edit.redo", json!({}));
    check(&s, 4.0);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened, 4.0);
    run(&mut reopened, "parameters.change", json!({"name":param,"expression":"3 mm"}));
    check(&reopened, 3.0);
}

/// The right end of a 15 mm arc can reach (16, 11) on the circle without changing
/// either radius. With the ends on their original radii it stays at (19, 20).
#[test]
fn free_offset_arc_end_meets_a_circle() {
    for free in [None, Some(false), Some(true)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.arc.center_point", json!({"center": [4, 20], "start": [21, 20], "end": [-13, 20]}));
        run(&mut s, "sketch.circle.center", json!({"center": [16, 6], "radius": 5}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["a1", "c1"], "fixed": true}));
        let mut params = json!({"curves": ["a1"], "distance": 2});
        if let Some(free) = free {
            params["free_ends"] = json!(free);
        }
        let offset = run(&mut s, "sketch.offset", params);
        let join = json!({"a": "a2.start", "b": "c1"});
        if free != Some(true) {
            assert_eq!(offset["sketch"]["dof"], 0);
            let before = s.doc.to_json();
            assert!(s.execute("sketch.constraint.coincident", &join).is_err());
            assert_eq!(s.doc.to_json(), before);
            continue;
        }
        let joined = run(&mut s, "sketch.constraint.coincident", join);
        assert_eq!(offset["sketch"]["dof"], 2);
        assert_eq!(joined["sketch"]["dof"], 1);
        let check = |s: &Session, distance: f64| {
            let sk = sketch(s);
            let CurveKind::Arc { c, a, b } = sk.curves[sk.curve_index("a2").unwrap()].kind else { panic!("arc") };
            let (centre, start, end) = (sk.point(c).unwrap(), sk.point(a).unwrap(), sk.point(b).unwrap());
            assert!(close(sk.offset_distance("a2").unwrap(), distance));
            assert!(close(start.dist(centre), 17.0 - distance) && close(end.dist(centre), 17.0 - distance));
            assert!(close(start.dist(Vec2::new(16., 6.)), 5.), "{start:?}");
            if distance == 2.0 {
                assert!(close(start.dist(Vec2::new(16., 11.)), 0.), "{start:?}");
            }
        };
        check(&s, 2.);
        let change = |s: &mut Session, distance| {
            assert_eq!(run(s, "parameters.change", json!({"name": offset["param"], "expression": distance}))["errors"], json!([]));
            check(s, distance);
        };
        change(&mut s, 3.);
        run(&mut s, "edit.undo", json!({}));
        check(&s, 2.);
        run(&mut s, "edit.redo", json!({}));
        check(&s, 3.);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        reopened.active_sketch = s.active_sketch;
        check(&reopened, 3.);
        change(&mut reopened, 2.);
    }
}

/// The steps of #6611: an offset of a floor and a leaning wall, a level line from the offset's top
/// end, and the wall extended to that line. The offset's end straight across from the wall's end
/// and both ends on one level line can't both hold, so each edit pushed the top a few millimetres
/// further up, also when it was dragged down, and the offset left its distance. Now the offset's
/// ends slide: the wall stays as it leans, and the top goes where it is dragged.
#[test]
fn an_offset_end_level_with_its_wall_goes_where_it_is_dragged() {
    // The wall leans 100 degrees from the floor and is 60 mm long.
    let (sin, cos) = 100f64.to_radians().det_sin_cos();
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[50, 0], [0, 0], [60.0 * cos, 60.0 * sin]]}));
    run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2"], "distance": 10, "side": [30, 30]}));
    let end = |s: &Session, id: &str| {
        let sk = sketch(s);
        let CurveKind::Line { a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("{id} is no line") };
        (sk.point(a).unwrap(), sk.point(b).unwrap())
    };
    // Straight across from the wall's end: 10 mm along the wall's normal.
    let top = end(&s, "l4").1;
    assert!(close(top.dist(Vec2::new(60.0 * cos + 10.0 * sin, 60.0 * sin - 10.0 * cos)), 0.0), "{top:?}");
    run(&mut s, "sketch.line", json!({"points": [[top.x, top.y], [top.x - 40.0, top.y]]}));
    run(&mut s, "sketch.constraint.horizontal", json!({"line": "l5"}));
    run(&mut s, "sketch.extend", json!({"curve": "l2", "at": [60.0 * cos, 60.0 * sin]}));
    let (from, to) = end(&s, "l2");
    let lean = (to - from).angle().to_degrees();
    assert!((lean - 100.0).abs() < 1e-6 && close(to.y, top.y), "the wall leans {lean} and ends at {to:?}");
    for y in [85.0, 60.0, 40.0, 30.0] {
        let at = end(&s, "l4").1;
        run(&mut s, "sketch.drag", json!({"entity": "l5.start", "from": [at.x, at.y], "to": [at.x, y]}));
        run(&mut s, "sketch.drag_end", json!({}));
        let ((foot, wall), (inner, across)) = (end(&s, "l2"), end(&s, "l4"));
        assert!(close(across.y, y) && close(wall.y, y), "dragged to {y}: {across:?} {wall:?}");
        // Still parallel, 10 mm apart.
        let along = (wall - foot).normalized().unwrap();
        assert!(close(along.cross(across - foot).abs(), 10.0) && close(along.cross(inner - foot).abs(), 10.0), "dragged to {y}");
    }
}

/// The same tie made by hand: the wall's end put on the level line with Coincident, for a wall that
/// leans over the floor and one that leans away from it (#6611). It takes one freedom away, so it
/// is neither a conflict nor redundant, though it lets the offset's ends slide.
#[test]
fn a_wall_put_on_the_level_line_of_its_offsets_end_moves_with_it() {
    for degrees in [70f64, 110.0] {
        let (sin, cos) = degrees.to_radians().det_sin_cos();
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[50, 0], [0, 0], [50.0 * cos, 50.0 * sin]]}));
        run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2"], "distance": 6, "side": [30, 20]}));
        let top = [50.0 * cos + 6.0 * sin, 50.0 * sin - 6.0 * cos];
        run(&mut s, "sketch.line", json!({"points": [top, [top[0] - 40.0, top[1]]]}));
        run(&mut s, "sketch.constraint.horizontal", json!({"line": "l5"}));
        let tied = run(&mut s, "sketch.constraint.coincident", json!({"a": "l2.end", "b": "l5"}));
        assert!(tied.get("redundant").is_none_or(|r| r.is_null() || r == &json!(false) || r == &json!([])), "{degrees}: {tied}");
        run(&mut s, "sketch.drag", json!({"entity": "l5.start", "from": top, "to": [top[0], 35]}));
        run(&mut s, "sketch.drag_end", json!({}));
        let sk = sketch(&s);
        let y = |id: &str| sk.point(sk.point_index(id).unwrap()).unwrap().y;
        assert!(close(y("l5.start"), 35.0) && close(y("l2.end"), 35.0), "{degrees}: {} {}", y("l5.start"), y("l2.end"));
        assert!(close(sk.offset_distance("l4").unwrap().abs(), 6.0));
    }
}

/// An offset whose ends only close a wall comes to rest by itself and keeps its ends straight
/// across from its source's (#6611): a line across the end follows both.
#[test]
fn an_offset_end_joined_to_its_source_by_a_cap_stays_straight_across() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[50, 0], [0, 0], [-10, 50]]}));
    run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2"], "distance": 10, "side": [30, 30]}));
    let sk = sketch(&s);
    let CurveKind::Line { b, .. } = sk.curves[sk.curve_index("l4").unwrap()].kind else { panic!("line") };
    let top = sk.point(b).unwrap();
    run(&mut s, "sketch.line", json!({"points": [[-10, 50], [top.x, top.y]]}));
    run(&mut s, "sketch.drag", json!({"entity": "l2.end", "from": [-10, 50], "to": [-20, 70]}));
    run(&mut s, "sketch.drag_end", json!({}));
    let sk = sketch(&s);
    assert!(!sk.offsets[0].free_ends);
    let (wall, across) = (sk.point(sk.point_index("l2.end").unwrap()).unwrap(), sk.point(b).unwrap());
    assert!(close(wall.dist(Vec2::new(-20.0, 70.0)), 0.0) && close(wall.dist(across), 10.0), "{wall:?} {across:?}");
}

#[test]
fn free_offset_ends_slide_on_a_line_and_arc_but_the_join_stays_tangent() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [40, 12], "start": [40, 0], "end": [52, 12]}));
    run(&mut s, "sketch.line", json!({"points": [[-5, -5], [-5, 10]]}));
    run(&mut s, "sketch.line", json!({"points": [[40, 16], [60, 16]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "a1", "l2", "l3"], "fixed": true}));
    let offset = run(&mut s, "sketch.offset", json!({"curves": ["l1", "a1"], "distance": 2, "free_ends": true}));
    assert_eq!(offset["sketch"]["dof"], 2);
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l4.start", "b": "l2"}));
    let joined = run(&mut s, "sketch.constraint.coincident", json!({"a": "a2.end", "b": "l3"}));
    assert_eq!(joined["sketch"]["dof"], 0);
    for distance in [2., 4.] {
        if distance == 4. {
            run(&mut s, "parameters.change", json!({"name": offset["param"], "expression": distance}));
        }
        let sk = sketch(&s);
        let at = |name| sk.point(sk.resolve_point(name).unwrap()).unwrap();
        assert!(close(at("l4.start").dist(Vec2::new(-5., distance)), 0.));
        assert_eq!(at("l4.end"), at("a2.start"));
        assert!(close(at("l4.end").dist(Vec2::new(40., distance)), 0.));
        assert!(close(at("a2.end").y, 16.) && close(at("a2.end").dist(Vec2::new(40., 12.)), 12. - distance));
    }
}

#[test]
fn free_offset_ends_determine_when_a_corner_collapses() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 10]]}));
    run(&mut s, "sketch.line", json!({"points": [[-20, -5], [-20, 30]]}));
    run(&mut s, "sketch.line", json!({"points": [[-10, 20], [15, 20]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "l2", "l3", "l4"], "fixed": true}));
    let offset = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2"], "distance": 2, "free_ends": true}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l5.start", "b": "l3"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l6.end", "b": "l4"}));

    // The source-aligned ends would meet the corner at 10 mm. The actual ends still span both legs.
    let edit = |distance: f64| json!({"name": offset["param"], "expression": distance});
    assert_eq!(run(&mut s, "parameters.change", edit(10.))["errors"], json!([]));
    let sk = sketch(&s);
    let at = |name| sk.point(sk.resolve_point(name).unwrap()).unwrap();
    assert!(close(at("l5.start").dist(Vec2::new(-20., 10.)), 0.));
    assert!(close(at("l5.end").dist(Vec2::new(0., 10.)), 0.));
    assert_eq!(at("l5.end"), at("l6.start"));
    assert!(close(at("l6.end").dist(Vec2::new(0., 20.)), 0.));

    // At 20 mm the second leg really does collapse. Reject the edit atomically.
    let before = s.doc.to_json();
    assert!(s.execute("parameters.change", &edit(20.)).is_err());
    assert_eq!(s.doc.to_json(), before);
}

/// `ends` closes an open offset with lines or half circles that follow the distance (#14925).
#[test]
fn an_offsets_ends_close_with_lines_or_arcs() {
    let area = |ends: &str, more: Value| {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["src"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["src"], "fixed": true}));
        let mut p = json!({"curves": ["src"], "distance": 4, "param": "wall", "ends": ends});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let r = run(&mut s, "sketch.offset", p);
        assert_eq!(r["ends"].as_array().unwrap().len(), 2, "{r}");
        assert_eq!(r["sketch"], json!({"solved": true, "dof": 0}), "{r}");
        let first: f64 = profiles(&s).iter().sum();
        run(&mut s, "parameters.change", json!({"name": "wall", "expression": "6 mm"}));
        (first, profiles(&s).iter().sum::<f64>())
    };
    let round = |d: f64| std::f64::consts::PI * d * d / 4.0;
    for (ends, more, want) in [
        ("line", json!({}), (80.0, 120.0)),
        ("line", json!({"symmetric": true}), (160.0, 240.0)),
        ("line", json!({"instances": 2}), (160.0, 240.0)),
        ("line", json!({"distance2": 1}), (100.0, 140.0)),
        ("arc", json!({"symmetric": true}), (160.0 + round(8.0), 240.0 + round(12.0))),
        ("arc", json!({}), (80.0 + round(4.0), 120.0 + round(6.0))),
        ("arc", json!({"flip": true}), (80.0 + round(4.0), 120.0 + round(6.0))),
        ("arc", json!({"distance2": 1}), (100.0 + round(5.0), 140.0 + round(7.0))),
    ] {
        let got = area(ends, more.clone());
        assert!((got.0 - want.0).abs() < 1e-4 && (got.1 - want.1).abs() < 1e-4, "{ends} {more}: {got:?}, not {want:?}");
    }
}

#[test]
fn an_offsets_ends_close_on_chains_arcs_and_splines() {
    for (id, p) in [
        ("sketch.line", json!({"points": [[0, 0], [30, 0], [30, 20]]})),
        ("sketch.arc.three_point", json!({"start": [0, 0], "through": [10, 6], "end": [20, 0]})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0], [20, 10], [40, 0], [60, 8]]})),
    ] {
        for ends in ["line", "arc"] {
            for symmetric in [false, true] {
                let mut s = new_sketch();
                let made = run(&mut s, id, p.clone());
                let r = run(
                    &mut s,
                    "sketch.offset",
                    json!({"curves": [made["curves"][0]], "distance": 2, "symmetric": symmetric, "ends": ends, "param": "wall"}),
                );
                assert_eq!(r["ends"].as_array().map(Vec::len), Some(2), "{id} {ends}: {r}");
                // One side closes with its source, two sides with each other.
                let sources = made["curves"].as_array().unwrap().iter().filter(|_| !symmetric);
                let curves: Vec<String> = sources.chain(r["curves"].as_array().unwrap()).map(|c| c.as_str().unwrap().to_string()).collect();
                assert_closed_offset(&sketch(&s), &curves);
                let before: f64 = profiles(&s).iter().sum();
                run(&mut s, "parameters.change", json!({"name": "wall", "expression": "3 mm"}));
                assert_closed_offset(&sketch(&s), &curves);
                let after: f64 = profiles(&s).iter().sum();
                assert!(before > 1.0 && after > before * 1.4, "{id} {ends} {symmetric}: {before} then {after}");
            }
        }
    }
}

/// Half circles on one side of an offset leave the picked curve where it is when the distance
/// changes, also with nothing holding it (#14925).
#[test]
fn an_offsets_half_circles_leave_a_free_source_in_place() {
    for (id, p) in [
        ("sketch.line", json!({"points": [[5, 5], [35, 12]]})),
        ("sketch.line", json!({"points": [[5, 5], [35, 12], [30, 40]]})),
        ("sketch.arc.three_point", json!({"start": [0, 0], "through": [10, 6], "end": [20, 0]})),
        ("sketch.spline.fit_point", json!({"points": [[0, 0], [20, 10], [40, 0], [60, 8]]})),
    ] {
        for flip in [false, true] {
            let mut s = new_sketch();
            let made = run(&mut s, id, p.clone());
            let shape = json!({"curves": [made["curves"][0]], "distance": 2, "flip": flip, "ends": "arc", "param": "wall"});
            let r = run(&mut s, "sketch.offset", shape);
            let source = |s: &Session| -> Vec<Vec2> {
                let sk = sketch(s);
                let curves = made["curves"].as_array().unwrap().iter().map(|c| sk.curve_index(c.as_str().unwrap()).unwrap());
                curves.flat_map(|c| sk.curves[c].kind.point_ids()).map(|p| sk.point(p).unwrap()).collect()
            };
            let before = source(&s);
            for distance in [3., 1.5] {
                run(&mut s, "parameters.change", json!({"name": "wall", "expression": distance}));
                let now = source(&s);
                assert!(before.iter().zip(&now).all(|(a, b)| a.dist(*b) < 1e-7), "{id} {flip} {distance}: {before:?} became {now:?}");
                let sk = sketch(&s);
                for end in r["ends"].as_array().unwrap() {
                    let radius = sk.radius(sk.curve_index(end.as_str().unwrap()).unwrap()).unwrap();
                    assert!(close(radius, distance / 2.), "{id} {flip}: {radius}");
                }
            }
        }
    }
}

/// An offset's free ends take their half circles along: still tangent at both joints (#14925).
#[test]
fn half_circles_on_free_offset_ends_stay_half_circles() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["src"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["src"], "fixed": true}));
    let r = run(&mut s, "sketch.offset", json!({"curves": ["src"], "distance": 4, "ends": "arc", "free_ends": true}));
    assert_eq!(r["sketch"], json!({"solved": true, "dof": 0}), "{r}");
    let outer = r["sides"][0]["curves"][0].as_str().unwrap().to_string();
    // The drag may be refused, but it must not leave a kink.
    let _ = s.execute("sketch.move_point", &json!({"point": format!("{outer}.end"), "to": [23, 4]}));
    let sk = sketch(&s);
    for end in r["ends"].as_array().unwrap() {
        let CurveKind::Arc { c, a, b } = sk.curves[sk.curve_index(end.as_str().unwrap()).unwrap()].kind else { panic!("{end}") };
        let (c, a, b) = (sk.point(c).unwrap(), sk.point(a).unwrap(), sk.point(b).unwrap());
        assert!(close(a.x, b.x) && close(c.dist(a.lerp(b, 0.5)), 0.) && close(a.dist(b), 4.), "{a:?} {c:?} {b:?}");
    }
    let free = run(&mut s, "sketch.line", json!({"points": [[0, 40], [20, 40]]}));
    let r = run(&mut s, "sketch.offset", json!({"curves": free["curves"], "distance": 4, "symmetric": true, "ends": "arc", "free_ends": true}));
    assert_eq!(r["ends"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(r["sketch"]["dof"], 6, "the line's four, and each end's two sides together: {r}");
    // A spline's offset has no free ends, so nothing more is held there.
    let spline = run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 80], [20, 90], [40, 80], [60, 88]]}));
    let shape = json!({"curves": spline["curves"], "distance": 2, "symmetric": true, "ends": "arc", "free_ends": true});
    assert_eq!(run(&mut s, "sketch.offset", shape)["sketch"]["solved"], true);
}

#[test]
fn closing_an_offsets_ends_needs_an_open_curve() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [30, 0]]}));
    let before = sketch(&s).curves.len();
    let refused = s.execute("sketch.offset", &json!({"curves": ["c1"], "distance": 2, "ends": "arc"})).unwrap_err().to_string();
    assert!(refused.contains("a closed outline has no ends to close"), "{refused}");
    let refused = s.execute("sketch.offset", &json!({"curves": ["l1"], "distance": 2, "ends": "round"})).unwrap_err().to_string();
    assert!(refused.contains("(open, line, arc)"), "{refused}");
    assert_eq!(sketch(&s).curves.len(), before);
    let r = run(&mut s, "sketch.offset", json!({"curves": ["c1", "l1"], "distance": 2, "ends": "line", "construction": true}));
    assert_eq!(r["ends"].as_array().unwrap().len(), 2, "the circle has none: {r}");
    let sk = sketch(&s);
    assert!(r["curves"].as_array().unwrap().iter().all(|c| sk.curves[sk.curve_index(c.as_str().unwrap()).unwrap()].construction));
    let open = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 3, "ends": "open"}));
    assert!(open.get("ends").is_none(), "{open}");
    // Two lines with their corner 0.00005 mm open are one chain, as for the offset itself.
    for (ends, symmetric, count) in [("line", false, 4), ("arc", false, 4), ("line", true, 6)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false}));
        run(&mut s, "sketch.line", json!({"points": [[10.00005, 0], [15, 8]], "connect": false}));
        let r = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 2, "symmetric": symmetric, "ends": ends}));
        assert_eq!((r["ends"].as_array().unwrap().len(), r["curves"].as_array().unwrap().len()), (2, count), "{r}");
    }
}

#[test]
fn free_offset_ends_only_affect_open_chains() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[13, -5], [13, 5]]}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 0], "radius": 5}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "l2", "c1"], "fixed": true}));
    let r = run(&mut s, "sketch.offset", json!({"curves": ["l1", "c1"], "distance": 2, "symmetric": true, "free_ends": true}));
    assert_eq!(r["sketch"]["dof"], 4, "only the two lines gain freedom");
    for (line, height) in [("l3.end", 2.), ("l4.end", -2.)] {
        run(&mut s, "sketch.constraint.coincident", json!({"a": line, "b": "l2"}));
        let sk = sketch(&s);
        assert!(close(sk.point(sk.resolve_point(line).unwrap()).unwrap().dist(Vec2::new(13., height)), 0.));
    }
}

/// A spline's end dragged round and back leaves the sketch with the points it had: none of the
/// offset's old ones stay behind (#41288).
#[test]
fn an_offset_leaves_no_points_behind_while_its_spline_is_dragged() {
    for kind in ["sketch.spline.control_point", "sketch.spline.fit_point"] {
        let mut s = new_sketch();
        let made = run(&mut s, kind, json!({"points": [[0, 0], [20, 30], [50, 30], [70, 0]]}));
        let spline = made["curves"][0].as_str().unwrap().to_string();
        let offset = run(&mut s, "sketch.offset", json!({"curves": [spline], "distance": 5, "side": [35, 60]}));
        let offset = offset["curves"][0].as_str().unwrap().to_string();
        let end = format!("{spline}.end");
        let unused = |sk: &solidcraft_sketch::Sketch| {
            (1..sk.points.len()).filter(|p| sk.curves.iter().all(|c| !c.kind.uses(*p))).map(|p| sk.points[p].id.clone()).collect::<Vec<_>>()
        };
        let mut rounds = Vec::new();
        for _ in 0..3 {
            for to in [[82, 12], [70, 24], [58, 12], [70, 0]] {
                let moved = run(&mut s, "sketch.move_points", json!({"moves": [{"point": end, "to": to}]}));
                assert_eq!(moved["moved"][0]["reached"], true, "{kind}: {moved}");
                assert_eq!(unused(&sketch(&s)), Vec::<String>::new(), "{kind}: after {to:?}");
            }
            let sk = sketch(&s);
            assert!(sk.curve_index(&offset).is_some(), "{kind}: the offset keeps its name");
            rounds.push(sk.points.len());
        }
        assert!(rounds.iter().all(|n| *n == rounds[0]), "{kind}: {rounds:?}");
    }
}

/// A fixed line from (0, 0) to (40, 0) and a fixed arc tangent to it round (40, 12), offset
/// 3 mm toward (20, 5) as l2 and a2, and the offset's dimension.
fn tangent_chain_offset() -> (Session, String) {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [40, 12], "start": [40, 0], "end": [52, 12], "clockwise": false}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "a1"}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1", "fixed": true}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "a1", "fixed": true}));
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1", "a1"], "distance": 3, "chain": false, "side": [20, 5]}));
    assert_eq!(ids(&o["curves"]), ["l2", "a2"], "{o}");
    let dimension = offset_dimension(&sketch(&s));
    (s, dimension)
}

fn offset_dimension(sk: &solidcraft_sketch::Sketch) -> String {
    sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::OffsetDistance { .. })).map(|c| c.id.clone()).unwrap()
}

/// l2's height and a2's radius, once they are checked to be still one offset of l1 and a1:
/// l2 level from x = 0, a2 round a1's own centre, the two meeting tangent at x = 40.
fn chain_offset(sk: &solidcraft_sketch::Sketch) -> (f64, f64) {
    let at = |p: usize| sk.points[p].pos;
    let CurveKind::Line { a, b } = sk.curves[sk.curve_index("l2").unwrap()].kind else { panic!("l2 is a line") };
    let CurveKind::Arc { c, a: start, b: end } = sk.curves[sk.curve_index("a2").unwrap()].kind else { panic!("a2 is an arc") };
    let CurveKind::Arc { c: centre, .. } = sk.curves[sk.curve_index("a1").unwrap()].kind else { panic!("a1 is an arc") };
    assert_eq!(c, centre, "a2 keeps a1's centre");
    assert!(close(at(c).x, 40.0) && close(at(c).y, 12.0));
    let (a, b, start, end) = (at(a), at(b), at(start), at(end));
    let r = start.dist(at(c));
    assert!(close(a.y, b.y) && close(a.x, 0.0) && close(b.x, 40.0), "l2 runs level from x = 0 to 40: {a:?} {b:?}");
    assert!(close(b.dist(start), 0.0), "l2 ends where a2 starts");
    assert!(close(end.dist(at(c)), r) && close(end.x, 40.0 + r) && close(end.y, 12.0), "a2 ends level with its centre: {end:?}");
    assert!(close(12.0 - r, a.y), "l2 touches a2 at x = 40");
    (a.y, r)
}

fn driven_value(sk: &solidcraft_sketch::Sketch, id: &str) -> f64 {
    let c = sk.constraints.iter().find(|c| c.id == id).unwrap();
    assert!(c.driven, "{id} is driven");
    c.kind.value().unwrap()
}

#[test]
fn an_offsets_distance_turns_driven_and_other_constraints_set_it() {
    let (mut s, k) = tangent_chain_offset();
    assert_eq!(chain_offset(&sketch(&s)), (3.0, 9.0));
    let t = run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": true}));
    assert_eq!(t["sketch"]["dof"], 1, "nothing sets the distance yet: {t}");
    assert_eq!(chain_offset(&sketch(&s)), (3.0, 9.0));
    assert!(close(driven_value(&sketch(&s), &k), 3.0));
    run(&mut s, "sketch.line", json!({"points": [[0, 8], [40, 8]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l3", "fixed": true}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l2", "l3"], "type": "distance", "value": 3}));
    assert_eq!(d["sketch"]["dof"], 0, "{d}");
    let (y, r) = chain_offset(&sketch(&s));
    assert!(close(y, 5.0) && close(r, 7.0), "{y} {r}");
    assert!(close(driven_value(&sketch(&s), &k), 5.0));
    run(&mut s, "parameters.change", json!({"name": d["param"], "expression": "2 mm"}));
    let (y, r) = chain_offset(&sketch(&s));
    assert!(close(y, 6.0) && close(r, 6.0), "{y} {r}");
    assert!(close(driven_value(&sketch(&s), &k), 6.0));
    assert!(close(sketch(&s).offset_distance("l2").unwrap().abs(), 6.0), "the association keeps the distance it was solved for");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    reopened.active_sketch = s.active_sketch;
    let (y, r) = chain_offset(&sketch(&reopened));
    assert!(close(y, 6.0) && close(r, 6.0), "{y} {r}");
    assert!(close(driven_value(&sketch(&reopened), &k), 6.0));

    // Tangent to a fixed circle of radius 1 round (20, 9).
    let (mut s, k) = tangent_chain_offset();
    run(&mut s, "sketch.circle.center", json!({"center": [20, 9], "radius": 1}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
    run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": true}));
    let t = run(&mut s, "sketch.constraint.tangent", json!({"a": "l2", "b": "c1"}));
    assert_eq!(t["sketch"]["dof"], 0, "{t}");
    let (y, r) = chain_offset(&sketch(&s));
    assert!(close(y, 8.0) && close(r, 4.0), "{y} {r}");
    // Driving again, it holds the distance it measured.
    let (mut free, k) = tangent_chain_offset();
    run(&mut free, "sketch.toggle_driven", json!({"constraint": k, "driven": true}));
    let t = run(&mut free, "sketch.toggle_driven", json!({"constraint": k, "driven": false}));
    assert_eq!(t["sketch"]["dof"], 0, "{t}");
    assert_eq!(chain_offset(&sketch(&free)), (3.0, 9.0));

    // A driving offset still refuses a second distance.
    let (mut s, _) = tangent_chain_offset();
    run(&mut s, "sketch.line", json!({"points": [[0, 8], [40, 8]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l3", "fixed": true}));
    let e = s.execute("sketch.dimension", &json!({"entities": ["l2", "l3"], "type": "distance", "value": 3})).unwrap_err().to_string();
    assert!(e.contains("over-constrain"), "{e}");
}

/// The same rectangle with its height free and a free point above it, dimensioned 40 from the
/// offset's top side (review of #32877): the point moves and the rectangle stays as drawn, 94
/// high, as before #32863's fix. Only a dimension of the offset's own geometry moves its source.
#[test]
fn a_point_dimensioned_to_an_offset_side_moves_and_the_source_keeps_its_size() {
    let len = |s: &Session, id: &str| {
        let sk = sketch(s);
        let c = sk.curves.iter().find(|c| c.id == id).unwrap();
        let solidcraft_sketch::CurveKind::Line { a, b } = c.kind else { panic!("{id} is a line") };
        sk.point(a).unwrap().dist(sk.point(b).unwrap())
    };
    // the offset's horizontal sides: the point is 40 from the one dimensioned afterwards
    for side in ["l7", "l9"] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [32.5, 47]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 65}));
        run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": 4, "side": "inside"}));
        let p = run(&mut s, "sketch.point", json!({"point": [0, 80]}))["point"].as_str().unwrap().to_owned();
        let at = |s: &Session| {
            let sk = sketch(s);
            sk.point(sk.point_index(&p).unwrap()).unwrap()
        };
        let before = at(&s);
        let d = s.execute("sketch.dimension", &json!({"entities": [p, side], "value": 40}));
        assert!(d.is_ok(), "{side}: {d:?}");
        assert!(close(len(&s, "l2"), 94.0) && close(len(&s, "l8"), 86.0), "{side}: {} {}", len(&s, "l2"), len(&s, "l8"));
        assert!(close(len(&s, "l1"), 65.0) && close(len(&s, "l7"), 57.0), "{side}");
        assert!(at(&s).dist(before) > 1.0, "{side}: the point moved, from {before:?} to {:?}", at(&s));
    }
}

/// A 65 by 94 rectangle with its outline offset 4 inward, and the 94 deleted: one freedom, the
/// height. The offset's upright side takes a driving dimension of 80, and the rectangle follows
/// it to 88 high, the offset still 4 inside it (#32863). The offset's lines are held in place
/// while a sketch solves, so the dimension was refused as over-constraining. A reference
/// dimension there turns driving too, and with the dimension deleted the height is free again.
#[test]
fn an_offset_side_takes_a_driving_dimension_and_its_source_follows() {
    let start = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [32.5, 47]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 65}));
        let height = run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 94}));
        let o = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": 4, "side": "inside"}));
        assert_eq!(o["sketch"]["dof"], 0, "{o}");
        let d = run(&mut s, "sketch.delete", json!({"entities": [height["created"]["dimensions"][0]]}));
        assert_eq!(d["sketch"]["dof"], 1, "{d}");
        s
    };
    let len = |s: &Session, id: &str| {
        let sk = sketch(s);
        let c = sk.curves.iter().find(|c| c.id == id).unwrap();
        let solidcraft_sketch::CurveKind::Line { a, b } = c.kind else { panic!("{id} is a line") };
        sk.point(a).unwrap().dist(sk.point(b).unwrap())
    };
    let follows = |s: &Session, inner: f64| {
        assert!(close(len(s, "l8"), inner) && close(len(s, "l2"), inner + 8.0), "{} {}", len(s, "l8"), len(s, "l2"));
        assert!(close(len(s, "l1"), 65.0) && close(len(s, "l7"), 57.0), "{} {}", len(s, "l1"), len(s, "l7"));
        assert!(close(sketch(s).offset_distance("l7").unwrap().abs(), 4.0));
    };
    let mut s = start();
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l8"], "value": 80}));
    assert_eq!(d["sketch"]["dof"], 0, "{d}");
    follows(&s, 80.0);
    run(&mut s, "parameters.change", json!({"name": d["param"], "expression": "70 mm"}));
    follows(&s, 70.0);
    // Saved and opened, it is as it was.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    reopened.active_sketch = s.active_sketch;
    follows(&reopened, 70.0);
    // A second height is one too many.
    let e = s.execute("sketch.dimension", &json!({"entities": ["l2"], "value": 90})).unwrap_err().to_string();
    assert!(e.contains("over-constrain"), "{e}");
    // Without the dimension the height is free again and the offset is held as before.
    let gone = run(&mut s, "sketch.delete", json!({"entities": [d["created"]["dimensions"][0]]}));
    assert_eq!(gone["sketch"]["dof"], 1, "{gone}");
    follows(&s, 70.0);

    // A reference dimension there measures 86 and turns driving.
    let mut s = start();
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["l8"], "driven": true}));
    assert!(close(driven_value(&sketch(&s), r["created"]["dimensions"][0].as_str().unwrap()), 86.0), "{r}");
    let t = run(&mut s, "sketch.toggle_driven", json!({"constraint": r["created"]["dimensions"][0], "driven": false}));
    assert_eq!(t["sketch"]["dof"], 0, "{t}");
    follows(&s, 86.0);
}

/// A rectangle drawn 40 by 30 with its outline offset 3 outward: a corner or the sides of the
/// offset go on the origin and the axes, or are dimensioned to it, and the rectangle goes along,
/// its size kept (#45177). The offset's lines are held in place while a sketch solves, so with
/// two freedoms left every one of them was refused as fully constrained.
#[test]
fn an_offsets_corner_and_sides_are_placed_by_the_origin_and_the_outline_follows() {
    let start = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [45, 35]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 40}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 30}));
        let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 3, "side": [0, 0]}));
        assert_eq!(o["sketch"]["dof"], 2, "{o}");
        s
    };
    // The lower left corners of the rectangle (`p1`) and of its offset (`p5`).
    let placed = |s: &Session, outer: Vec2| {
        let sk = sketch(s);
        let at = |id: &str| sk.point(sk.point_index(id).unwrap()).unwrap();
        for (id, want) in [("p5", (0.0, 0.0)), ("p1", (3.0, 3.0)), ("p3", (43.0, 33.0)), ("p7", (46.0, 36.0))] {
            let want = outer + Vec2::new(want.0, want.1);
            assert!(at(id).dist(want) < 1e-6, "{id} at {:?}, not {want:?}", at(id));
        }
    };
    for (a, b) in [("p5", "origin"), ("origin", "p5")] {
        let mut s = start();
        let c = run(&mut s, "sketch.constraint.coincident", json!({"a": a, "b": b}));
        assert_eq!(c["sketch"]["dof"], 0, "{c}");
        placed(&s, Vec2::ZERO);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        reopened.active_sketch = s.active_sketch;
        placed(&reopened, Vec2::ZERO);
        // The rectangle has its place by its offset now.
        assert!(s.execute("sketch.constraint.coincident", &json!({"a": "p1", "b": "origin"})).is_err());
        // Without the constraint it is free again.
        let gone = run(&mut s, "sketch.delete", json!({"entities": [c["constraint"]]}));
        assert_eq!(gone["sketch"]["dof"], 2, "{gone}");
        placed(&s, Vec2::ZERO);
    }
    // The two sides on the axes.
    let mut s = start();
    run(&mut s, "sketch.constraint.coincident", json!({"a": "origin", "b": "l5"}));
    let c = run(&mut s, "sketch.constraint.coincident", json!({"a": "l8", "b": "origin"}));
    assert_eq!(c["sketch"]["dof"], 0, "{c}");
    placed(&s, Vec2::ZERO);
    // Dimensioned to the origin.
    let mut s = start();
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p5"], "type": "distance_x", "value": 10}));
    let c = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p5"], "type": "distance_y", "value": 20}));
    assert_eq!(c["sketch"]["dof"], 0, "{c}");
    placed(&s, Vec2::new(10.0, 20.0));
}

/// A triangle's offset side made horizontal turns the triangle's side with it. A free point put
/// on an offset corner still goes to the corner, and the triangle stays as drawn.
#[test]
fn an_offset_side_takes_a_constraint_only_it_can_meet() {
    let start = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[5, 5], [45, 12], [40, 40]], "closed": true, "ids": ["l1", "l2", "l3"]}));
        run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 3, "side": [-50, -50]}));
        s
    };
    let ends = |s: &Session, id: &str| {
        let sk = sketch(s);
        let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("{id} is a line") };
        (sk.point(a).unwrap(), sk.point(b).unwrap())
    };
    let mut s = start();
    let outer = sketch(&s).offsets[0].outputs[0].clone();
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": outer, "mode": "horizontal"}));
    for id in [outer.as_str(), "l1"] {
        let (a, b) = ends(&s, id);
        assert!((a.y - b.y).abs() < 1e-6 && a.dist(b) > 30.0, "{id}: {a:?} {b:?}");
    }
    let mut s = start();
    let drawn = ["l1", "l2", "l3"].map(|id| ends(&s, id));
    let corner = ends(&s, &outer).0;
    let p = run(&mut s, "sketch.point", json!({"point": [-30, -20]}))["point"].as_str().unwrap().to_owned();
    let sk = sketch(&s);
    let id = sk.points.iter().find(|q| q.pos.dist(corner) < 1e-9).unwrap().id.clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a": id, "b": p}));
    assert_eq!(["l1", "l2", "l3"].map(|id| ends(&s, id)), drawn);
    // A fixed corner of the triangle doesn't fix the offset's corner beside it: it goes round the
    // fixed one as the triangle turns, here onto the X axis.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 2], [40, 9], [35, 37]], "closed": true, "ids": ["l1", "l2", "l3"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start"]}));
    run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 3, "side": [-50, -50]}));
    let sk = sketch(&s);
    let fixed = Vec2::new(0.0, 2.0);
    let corner =
        sk.points.iter().filter(|q| q.pos.dist(fixed) > 1e-6).min_by(|a, b| a.pos.dist(fixed).total_cmp(&b.pos.dist(fixed))).unwrap().id.clone();
    run(&mut s, "sketch.constraint.coincident", json!({"a": corner, "b": "x"}));
    let sk = sketch(&s);
    assert!(sk.point(sk.point_index(&corner).unwrap()).unwrap().y.abs() < 1e-6, "the offset's corner is on the axis");
    assert!(ends(&s, "l1").0.dist(fixed) < 1e-9, "the fixed corner stays");
}

#[test]
fn a_projected_outlines_offset_takes_its_distance_from_a_dimension_across_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 5, "operation": "new", "name": "block"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [15, 10, 5]}, "name": "around"}));
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": 2, "chain": false, "side": [-50, -50]}));
    let outputs = ids(&o["curves"]);
    let k = offset_dimension(&sketch(&s));
    let t = run(&mut s, "sketch.toggle_driven", json!({"constraint": k, "driven": true}));
    assert_eq!(t["sketch"]["dof"], 1, "{t}");
    let d = run(&mut s, "sketch.dimension", json!({"entities": [outputs[0], outputs[2]], "type": "distance", "value": 36}));
    assert_eq!(d["sketch"]["dof"], 0, "{d}");
    let sk = sketch(&s);
    let ends: Vec<Vec2> =
        outputs.iter().flat_map(|id| sk.segs(sk.curve_index(id).unwrap())).flat_map(|s| [s.point_at(0.0), s.point_at(1.0)]).collect();
    let (lo, hi) = ends.iter().fold((Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN)), |(lo, hi), p| {
        (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
    });
    assert!(close(hi.x - lo.x, 36.0) && close(hi.y - lo.y, 26.0), "the outline grows 3 mm each side: {lo:?} {hi:?}");
    assert!(close(driven_value(&sk, &k), 3.0));
}

#[test]
fn a_splines_offset_keeps_its_distance_driving() {
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 5], [20, 0], [30, 5]], "connect": false}));
    run(&mut s, "sketch.offset", json!({"curves": ["s1"], "distance": 1, "side": [10, 0]}));
    let k = offset_dimension(&sketch(&s));
    let e = s.execute("sketch.toggle_driven", &json!({"constraint": k, "driven": true})).unwrap_err().to_string();
    assert!(e.contains("can have a driven distance"), "{e}");
}

#[test]
fn an_offset_leaves_its_source_lines_free_to_turn() {
    // #4464: the Parallel between each source line and its offset line pinned the source to the
    // offset's held direction: 8 degrees of freedom became 6, Horizontal and angle edits conflicted.
    let mut s = new_sketch();
    let points = json!([[-2, 38.9], [36.7, 17.1], [-5, 0], [57.7, -17.7], [-7.6, -25.7], [-22, 21.3]]);
    run(&mut s, "sketch.line", json!({"points": points, "closed": true, "ids": ["l1", "l2", "l3", "l4", "l5", "l6"]}));
    let mut angle = String::new();
    for pair in [["l6", "l1"], ["l1", "l2"], ["l2", "l3"], ["l4", "l5"]] {
        let d = run(&mut s, "sketch.dimension", json!({"entities": pair, "type": "angle"}));
        angle = d["param"].as_str().unwrap().to_string();
    }
    let o = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 2, "side": [5, 5]}));
    assert_eq!(o["sketch"]["dof"], 8, "the offset follows its source and takes no freedom away: {o}");
    let outputs = ids(&o["curves"]);
    let line = |sk: &solidcraft_sketch::Sketch, id: &str| match sk.curves[sk.curve_index(id).unwrap()].kind {
        CurveKind::Line { a, b } => (sk.points[a].pos, sk.points[b].pos),
        ref other => panic!("{id} is {other:?}"),
    };
    let follows = |s: &Session| {
        let sk = sketch(s);
        for (source, output) in ["l1", "l2", "l3", "l4", "l5", "l6"].iter().zip(&outputs) {
            let ((a, b), (c, d)) = (line(&sk, source), line(&sk, output));
            let u = (b - a).normalized().unwrap();
            assert!(u.cross((d - c).normalized().unwrap()).abs() < 1e-7, "{output} is parallel to {source}");
            assert!(close(u.cross(c - a).abs(), 2.0) && close(u.cross(d - a).abs(), 2.0), "{output} is 2 mm from {source}");
        }
    };
    follows(&s);
    let h = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l4", "mode": "horizontal"}));
    assert_eq!(h["sketch"]["dof"], 7, "{h}");
    follows(&s);
    let (a, b) = line(&sketch(&s), "l4");
    assert!((a.y - b.y).abs() < 1e-7, "l4 is horizontal");
    run(&mut s, "parameters.change", json!({"name": angle, "expression": "90 deg"}));
    follows(&s);
    // A rounded boundary takes the convex path, whose lines pair with the association's roles.
    let polygon = run(&mut s, "sketch.line", json!({"points": [[100, 0], [130, 5], [125, 30], [105, 25]], "closed": true}));
    let corners = run(&mut s, "sketch.fillet", json!({"points": polygon["created"]["points"], "radius": "1 mm"}));
    let o = run(&mut s, "sketch.offset", json!({"curves": [ids(&polygon["curves"])[0]], "distance": 1, "side": [115, 15]}));
    assert!(o["association"].is_string(), "{o}");
    assert_eq!(o["sketch"]["dof"], corners["sketch"]["dof"], "{o}");
}

#[test]
fn an_offset_slot_still_moves_with_the_dimension_that_places_it() {
    // #6569: an offset arc shares its source's centre and its ends are held while the sketch
    // solves. Its own arc condition tied that centre to the middle of the held ends: the slot
    // lost a degree of freedom, and the length that places it was refused as conflicting.
    let build = |offset: bool| {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 10]], "construction": true}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.start"}));
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "vertical"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "a = 10"}));
        let slot = run(&mut s, "sketch.slot.center_to_center", json!({"p0": [0, 10], "p1": [8, 10], "width": 3}));
        let dof = if offset {
            run(&mut s, "sketch.offset", json!({"curves": ["l2"], "distance": 1, "side": [4, 5]}))["sketch"]["dof"].clone()
        } else {
            slot["sketch"]["dof"].clone()
        };
        (s, dof)
    };
    let (mut plain, without) = build(false);
    let (mut s, with) = build(true);
    assert_eq!(with, without, "the offset takes no freedom away from the slot");
    for s in [&mut plain, &mut s] {
        run(s, "parameters.change", json!({"name": "a", "expression": "8"}));
    }
    // The slot moves as it does without the offset, and the offset follows it, 1 mm out.
    let (a, b) = (sketch(&plain), sketch(&s));
    for p in &a.points {
        let q = b.points.iter().find(|q| q.id == p.id).unwrap();
        assert!(p.pos.dist(q.pos) < 1e-9, "{} at {:?}, without the offset at {:?}", p.id, q.pos, p.pos);
    }
    let arc = |id: &str| match b.curves[b.curve_index(id).unwrap()].kind {
        CurveKind::Arc { c, a, .. } => (c, b.points[a].pos.dist(b.points[c].pos)),
        ref other => panic!("{id} is {other:?}"),
    };
    for (source, output) in [("a1", "a3"), ("a2", "a4")] {
        let ((c, r), (oc, or)) = (arc(source), arc(output));
        assert!(c == oc && close(or - r, 1.0), "{output} is round {source}'s centre, 1 mm out: {r} and {or}");
    }
}

fn capped_line_offset(fixed_cap: bool) -> Session {
    let mut s = Session::default();
    run(
        &mut s,
        "timeline.add",
        json!({
            "feature": {"id":1,"name":"Capped offset","type":"sketch","plane":{"type":"origin","name":"XY"},"sketch":{
                "points":[
                    {"id":"origin","pos":[0,0],"fixed":true},
                    {"id":"end","pos":[0,50],"fixed":false},
                    {"id":"oa","pos":[-2,0],"fixed":true},
                    {"id":"ob","pos":[-2,50],"fixed":true},
                    {"id":"center","pos":[-1,50],"fixed":false},
                    {"id":"cap_end","pos":[-2,50],"fixed":fixed_cap}
                ],
                "curves":[
                    {"id":"source","type":"line","a":0,"b":1},
                    {"id":"offset","type":"line","a":2,"b":3},
                    {"id":"cap","type":"arc","c":4,"a":1,"b":5}
                ],
                "constraints":[
                    {"id":"vertical","type":"vertical","l":0},
                    {"id":"length","type":"length","l":0,"value":50,"param":"height"},
                    {"id":"source_tangent","type":"tangent","a":0,"b":2},
                    {"id":"offset_tangent","type":"tangent","a":1,"b":2},
                    {"id":"end_join","type":"coincident","p":3,"q":5}
                ],
                "offsets":[{"sources":[["source",true]],"outputs":["offset"],"distance":2,"closed":false}]
            }},
            "params":[{"name":"height","expression":"50","unit":"mm"}]
        }),
    );
    run(&mut s, "sketch.edit", json!({"sketch":1}));
    s
}

#[test]
fn a_tangent_cap_follows_its_offset_when_the_source_length_changes() {
    // #4823: the cap joins the source to the offset's held endpoint. Solving against the old
    // endpoint first makes every length change look contradictory, before the offset can move.
    let mut s = capped_line_offset(false);
    let check = |s: &Session, height: f64| {
        let world = s.world_state().unwrap();
        let solved = world.sketch(1).unwrap();
        assert!(solved.report.keeps_orientation(), "{:?}", solved.report);
        assert!(solved.report.fully_constrained());
        let sk = &solved.sketch;
        for (id, expected) in [
            ("origin", Vec2::ZERO),
            ("end", Vec2::new(0.0, height)),
            ("oa", Vec2::new(-2.0, 0.0)),
            ("ob", Vec2::new(-2.0, height)),
            ("center", Vec2::new(-1.0, height)),
            ("cap_end", Vec2::new(-2.0, height)),
        ] {
            let point = sk.points.iter().find(|p| p.id == id).unwrap();
            assert!(point.pos.dist(expected) < 1e-6, "{id}: {:?}, expected {expected:?}", point.pos);
        }
        assert_eq!(sk.constraints.len(), 5);
        assert_eq!(sk.offsets.len(), 1);
    };
    check(&s, 50.0);
    let mut previous = 50.0;
    for height in [60.0, 40.0, 70.0] {
        run(&mut s, "parameters.change", json!({"name":"height","expression":height.to_string()}));
        check(&s, height);
        run(&mut s, "edit.undo", json!({}));
        check(&s, previous);
        run(&mut s, "edit.redo", json!({}));
        check(&s, height);
        previous = height;
    }
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened, 70.0);
}

/// #39568: the solve for a new length fails against the old offset and is given up for another
/// from the source alone. A driven angle runs from the line between a point placed at the height,
/// 10 mm beside the source's end, and that end (180°, before and after) to a line at 30°: 210°,
/// chosen that way round. In the solve given up, the point is at 60 and the end still at 50, the
/// line at 225°: 30° - 225° = 165°. An angle left at that would have its lines swapped at the end
/// and read 150°.
#[test]
fn a_driven_angle_above_half_a_turn_stays_when_an_offsets_first_solve_is_given_up() {
    let s = capped_line_offset(false);
    let mut stored = sketch(&s);
    let end = stored.point_index("end").unwrap();
    let eye = stored.add_point(Vec2::new(10.0, 50.0), None).unwrap();
    stored.points[eye].fixed = true;
    stored.points[eye].exprs = Some(Box::new(solidcraft_sketch::PointExprs { x: None, y: Some("height".into()) }));
    let a = stored.add_line_pts(eye, end, None).unwrap();
    let foot = Vec2::new(30.0, 0.0);
    let b = stored.add_line(foot, foot + Vec2::from_angle(30f64.to_radians()) * 10.0, None, None, None).unwrap();
    let CurveKind::Line { a: b0, b: b1 } = stored.curves[b].kind else { panic!() };
    for p in [b0, b1] {
        stored.points[p].fixed = true;
    }
    let k = stored.constraints.len();
    stored.add_constraint(ConstraintKind::Angle { a, b, value: 210f64.to_radians(), flip: false }, None).unwrap();
    stored.constraints[k].driven = true;
    let reads = |sk: &Sketch, lines: (usize, usize), degrees: f64| match sk.constraints[k].kind {
        ConstraintKind::Angle { a, b, value, .. } => {
            assert_eq!((a, b), lines, "its lines keep their order");
            assert!((value.to_degrees() - degrees).abs() < 1e-6, "{} instead of {degrees}", value.to_degrees());
        }
        _ => panic!("{:?}", sk.constraints[k]),
    };
    let old = stored.driving_values();
    let (mut values, _) = s.doc.param_values();
    values.insert("height".into(), solidcraft_doc::expr::Value::length(60.0));

    let mut first = stored.clone();
    s.doc.apply_dimension_values(&values, &mut first).unwrap();
    let was = first.positions_in(&stored);
    assert!(!solidcraft_sketch::solve_after_edit(&mut first, &old, was.as_deref()).ok(), "the first solve is given up");
    reads(&first, (a, b), 165.0);

    let mut sk = stored.clone();
    let report = s.doc.solve_sketch(&values, &mut sk, &old, Some(&stored)).unwrap();
    assert!(report.keeps_orientation(), "{report:?}");
    assert!(sk.points[end].pos.dist(Vec2::new(0.0, 60.0)) < 1e-6, "{:?}", sk.points[end].pos);
    reads(&sk, (a, b), 210.0);
}

#[test]
fn an_offset_cap_fixed_at_the_old_height_still_refuses_a_length_change() {
    let mut s = capped_line_offset(true);
    let before = s.doc.to_json();
    let undo = s.undo.len();
    assert!(s.execute("parameters.change", &json!({"name":"height","expression":"60"})).is_err());
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn a_cap_on_an_offset_arc_keeps_its_radius_through_large_length_edits() {
    // Two externally tangent source arcs: radii 3 and 6, centres separated by (4, -sqrt(65)).
    // Their inward/outward offsets share those centres; a radius-1 cap closes the 2 mm gap.
    // The preliminary keep-start solve used to stretch that cap onto another tangency branch.
    let dy = 65.0_f64.sqrt();
    let end_dy = 11.0_f64.sqrt();
    for batch in [false, true] {
        let mut s = Session::default();
        run(
            &mut s,
            "timeline.add",
            json!({
                "feature":{"id":1,"name":"Curved cap","type":"sketch","plane":{"type":"origin","name":"XY"},"sketch":{
                    "points":[
                        {"id":"origin","pos":[0,0],"fixed":true},
                        {"id":"end","pos":[0,50]},
                        {"id":"bend_center","pos":[3,50]},
                        {"id":"bend_join","pos":[3.0+4.0/3.0,50.0-dy/3.0]},
                        {"id":"tip_center","pos":[7,50.0-dy]},
                        {"id":"tip_end","pos":[2,50.0-dy-end_dy]},
                        {"id":"oa","pos":[-2,0],"fixed":true},
                        {"id":"ob","pos":[-2,50],"fixed":true},
                        {"id":"offset_join","pos":[3.0+20.0/9.0,50.0-dy*5.0/9.0],"fixed":true},
                        {"id":"offset_end","pos":[7.0-10.0/3.0,50.0-dy-end_dy*2.0/3.0],"fixed":true},
                        {"id":"cap_center","pos":[7.0-25.0/6.0,50.0-dy-end_dy*5.0/6.0]},
                        {"id":"cap_end","pos":[7.0-10.0/3.0,50.0-dy-end_dy*2.0/3.0]}
                    ],
                    "curves":[
                        {"id":"source","type":"line","a":0,"b":1},
                        {"id":"bend","type":"arc","c":2,"a":3,"b":1},
                        {"id":"tip","type":"arc","c":4,"a":3,"b":5},
                        {"id":"offset","type":"line","a":6,"b":7},
                        {"id":"bend_offset","type":"arc","c":2,"a":8,"b":7},
                        {"id":"tip_offset","type":"arc","c":4,"a":8,"b":9},
                        {"id":"cap","type":"arc","c":10,"a":5,"b":11}
                    ],
                    "constraints":[
                        {"id":"vertical","type":"vertical","l":0},
                        {"id":"length","type":"length","l":0,"value":50,"param":"height"},
                        {"id":"bend_tangent","type":"tangent","a":0,"b":1},
                        {"id":"tip_tangent","type":"tangent","a":1,"b":2},
                        {"id":"tip_distance","type":"line_circle_distance","l":0,"c":2,"value":1},
                        {"id":"bend_radius","type":"radius","c":1,"value":3},
                        {"id":"tip_radius","type":"radius","c":2,"value":6},
                        {"id":"end_distance","type":"point_line_distance","p":5,"l":0,"value":2},
                        {"id":"cap_tangent","type":"tangent","a":2,"b":6},
                        {"id":"end_join","type":"coincident","p":9,"q":11}
                    ],
                    "offsets":[{"sources":[["source",true],["bend",false],["tip",true]],
                        "outputs":["offset","bend_offset","tip_offset"],"distance":2,"closed":false}]
                }},
                "params":[{"name":"height","expression":"50","unit":"mm"}]
            }),
        );
        run(&mut s, "sketch.edit", json!({"sketch":1}));
        let initial = sketch(&s);
        for height in [55.0, 60.0, 70.0, 40.0] {
            let params =
                if batch { json!({"changes":{"height":height.to_string()}}) } else { json!({"name":"height","expression":height.to_string()}) };
            run(&mut s, "parameters.change", params);
            let world = s.world_state().unwrap();
            let solved = world.sketch(1).unwrap();
            assert!(solved.report.keeps_orientation() && solved.report.fully_constrained(), "{:?}", solved.report);
            for (p, before) in solved.sketch.points.iter().zip(&initial.points) {
                let shift = if matches!(p.id.as_str(), "origin" | "oa") { 0.0 } else { height - 50.0 };
                let expected = before.pos + Vec2::new(0.0, shift);
                assert!(p.pos.dist(expected) < 1e-6, "batch={batch}, height={height}, {}: {:?}, expected {expected:?}", p.id, p.pos);
                assert_eq!(p.fixed, before.fixed, "temporary source holds must not be saved");
            }
            assert_eq!(solved.sketch.constraints.len(), 10);
        }
    }
}

#[test]
fn offset_driver_covers_disconnected_selections_and_refuses_bad_values_atomically() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}));
    run(&mut s, "sketch.circle.center", json!({"center":[30,0],"radius":10}));
    let result = run(&mut s, "sketch.offset", json!({"curves":["l1","c1"],"distance":"2 mm","chain":false}));
    assert_eq!(result["curves"].as_array().unwrap().len(), 2);
    let param = result["param"].as_str().unwrap();
    run(&mut s, "parameters.change", json!({"name":param,"expression":"3 mm"}));
    assert!(sketch(&s).offsets.iter().all(|offset| (offset.distance.abs() - 3.0).abs() < 1e-8));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    for value in [json!(0), json!("0 mm"), json!("1 deg"), json!("1e20 mm")] {
        assert!(s.execute("sketch.offset", &json!({"curves":["l1"],"distance":value})).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
    assert!(s.execute("sketch.offset", &json!({"curves":["l1","missing"],"distance":1})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn offset_driver_delete_and_break_remove_annotation_and_preserve_geometry() {
    for source in ["rectangle", "ellipse"] {
        let mut s = new_sketch();
        let id = if source == "rectangle" {
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]}));
            "l1"
        } else {
            run(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":[20,0],"minor_radius":10}));
            "e1"
        };
        let result = run(&mut s, "sketch.offset", json!({"curves":[id],"distance":1}));
        let outputs = ids(&result["curves"]);
        let param = result["param"].as_str().unwrap();
        run(&mut s, "sketch.offset.break", json!({"curve":outputs[0]}));
        assert!(!sketch(&s).constraints.iter().any(|c| c.param.as_deref() == Some(param)));
        assert!(s.doc.param(param).is_none());
        assert!(outputs.iter().all(|id| sketch(&s).curve_index(id).is_some()));
        run(&mut s, "edit.undo", json!({}));
        assert!(sketch(&s).constraints.iter().any(|c| c.param.as_deref() == Some(param)));
        run(&mut s, "sketch.delete", json!({"entities":outputs}));
        assert!(s.doc.param(param).is_none());
    }
}

#[test]
fn offset_driver_uses_design_units_and_dimension_delete_freezes_current_distance() {
    let mut s = new_sketch();
    run(&mut s, "document.units", json!({"units":"in"}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[100,0]]}));
    let result = run(&mut s, "sketch.offset", json!({"curves":["l1"],"distance":"0.1","chain":false}));
    let param = result["param"].as_str().unwrap();
    assert!((sketch(&s).offsets[0].distance - 2.54).abs() < 1e-8);
    run(&mut s, "parameters.change", json!({"name":param,"expression":"0.2 in"}));
    let sk = sketch(&s);
    let annotation = sk.constraints.iter().find(|c| c.param.as_deref() == Some(param)).unwrap().id.clone();
    run(&mut s, "sketch.delete", json!({"entities":[annotation]}));
    assert!((sketch(&s).offsets[0].distance - 5.08).abs() < 1e-8);
    assert!(s.doc.param(param).is_none());
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((reopened.world_state().unwrap().sketch(1).unwrap().sketch.offsets[0].distance - 5.08).abs() < 1e-8);
}

#[test]
fn offset_driver_arc_first_retires_breaks_undoes_and_reopens() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-20,-15],"p1":[20,15]}));
    let fillet = run(&mut s, "sketch.fillet", json!({"points":["l1.start","l1.end","l2.end","l3.end"],"radius":"2 mm"}));
    let arc = fillet["curves"][0].as_str().unwrap();
    let result = run(&mut s, "sketch.offset", json!({"curves":[arc],"distance":"1 mm"}));
    let param = result["param"].as_str().unwrap();
    run(&mut s, "parameters.change", json!({"name":param,"expression":"3 mm"}));
    let sk = sketch(&s);
    let driver = sk.constraints.iter().find(|c| c.param.as_deref() == Some(param)).unwrap();
    let solidcraft_sketch::ConstraintKind::OffsetDistance { output, .. } = &driver.kind else {
        panic!("missing offset driver");
    };
    let record = sk.offsets.iter().find(|o| o.owns_output(output)).unwrap();
    assert!(!record.outputs.contains(output), "the dimension's first output arc must be absent from the live boundary");
    assert!(record.topology.as_ref().unwrap().roles.iter().any(|r| r.output == *output && r.retired));
    let survivor = sk.offsets[0].outputs.first().unwrap().clone();
    let before = sk.segs(sk.curve_index(&survivor).unwrap());
    run(&mut s, "sketch.offset.break", json!({"curve":survivor}));
    assert!(s.doc.param(param).is_none());
    assert!(sketch(&s).offsets.is_empty());
    assert_eq!(sketch(&s).segs(sketch(&s).curve_index(&survivor).unwrap()), before);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.world_state().unwrap().sketch(1).unwrap().sketch.offsets.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.param(param).is_some());
    run(&mut s, "edit.redo", json!({}));
    assert!(s.doc.param(param).is_none());
}

#[test]
fn offset_driver_symmetric_disconnected_sources_share_one_distance() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}));
    run(&mut s, "sketch.line", json!({"points":[[20,20],[30,20]]}));
    let source = sketch(&s).points.clone();
    let result = run(&mut s, "sketch.offset", json!({"curves":["l1","l2"],"distance":"2 mm","symmetric":true,"chain":false}));
    assert_eq!(ids(&result["curves"]).len(), 4);
    assert_eq!(result["sides"].as_array().unwrap().len(), 4);
    let param = result["param"].as_str().unwrap();
    assert!(result["sides"].as_array().unwrap().iter().all(|side| side["param"] == param));
    run(&mut s, "parameters.change", json!({"name":param,"expression":"3 mm"}));
    let sk = sketch(&s);
    assert_eq!(sk.offsets.len(), 4);
    assert!(sk.offsets.iter().all(|offset| (offset.distance.abs() - 3.0).abs() < 1e-8));
    assert!(sk.points.iter().zip(&source).all(|(a, b)| a.pos.dist(b.pos) < 1e-8));
    // Breaking one side keeps the shared parameter while another association uses it.
    let first = result["curves"][0].as_str().unwrap();
    run(&mut s, "sketch.offset.break", json!({"curve":first}));
    assert!(s.doc.param(param).is_some());
    run(&mut s, "parameters.change", json!({"name":param,"expression":"4 mm"}));
    assert!(sketch(&s).offsets.iter().all(|offset| (offset.distance.abs() - 4.0).abs() < 1e-8));
}

#[test]
fn offset_driver_two_sides_edit_independently_and_reopen() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,30]}));
    let result = run(&mut s, "sketch.offset", json!({"curves":["l1"],"distance":"2 mm","distance2":"1 mm","side":[20,15]}));
    let primary = result["param"].as_str().unwrap();
    let secondary = result["param2"].as_str().unwrap();
    assert_ne!(primary, secondary);
    let inside = side_curves(&result, 0);
    let outside = side_curves(&result, 1);
    run(&mut s, "parameters.change", json!({"name":primary,"expression":"4 mm"}));
    assert!(box_is(&sketch(&s), &inside, [4.0, 4.0], [36.0, 26.0]));
    assert!(box_is(&sketch(&s), &outside, [-1.0, -1.0], [41.0, 31.0]));
    run(&mut s, "parameters.change", json!({"name":secondary,"expression":"3 mm"}));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut reopened, "sketch.edit", json!({"sketch":1}));
    assert!(box_is(&sketch(&reopened), &inside, [4.0, 4.0], [36.0, 26.0]));
    assert!(box_is(&sketch(&reopened), &outside, [-3.0, -3.0], [43.0, 33.0]));
    run(&mut s, "edit.undo", json!({}));
    assert!(box_is(&sketch(&s), &outside, [-1.0, -1.0], [41.0, 31.0]));
    run(&mut s, "edit.redo", json!({}));
    assert!(box_is(&sketch(&s), &outside, [-3.0, -3.0], [43.0, 33.0]));
    let before = s.doc.to_json();
    for second in [json!(0), json!(-1), json!("1 deg"), json!("1e20 mm")] {
        assert!(s.execute("sketch.offset", &json!({"curves":["l1"],"distance":1,"distance2":second})).is_err());
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn offset_driver_later_groups_never_walk_outputs_created_by_earlier_groups() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}));
    run(&mut s, "sketch.line", json!({"points":[[10,2],[20,2]]}));
    // The first offset ends exactly on the second source; it must not join its chain.
    let result = run(&mut s, "sketch.offset", json!({"curves":["l1","l2"],"distance":2}));
    assert_eq!(ids(&result["curves"]).len(), 2);
    let sk = sketch(&s);
    assert_eq!(sk.offsets.len(), 2);
    assert_eq!(sk.offsets[0].sources, vec![("l1".into(), true)]);
    assert_eq!(sk.offsets[1].sources, vec![("l2".into(), true)]);
}

#[test]
fn offset_driver_format18_offsets_keep_fixed_distances_on_upgrade() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}));
    let result = run(&mut s, "sketch.offset", json!({"curves":["l1"],"distance":2}));
    let param = result["param"].as_str().unwrap();
    let mut doc = (*s.doc).clone();
    doc.sketch_mut(1).unwrap().constraints.retain(|c| !matches!(c.kind, ConstraintKind::OffsetDistance { .. }));
    doc.params.retain(|p| p.name != param);
    let mut json: Value = serde_json::from_str(&doc.to_json()).unwrap();
    json["format"] = json!("solidcraft/18");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&json.to_string()).unwrap());
    assert_eq!(reopened.doc.format, solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT), "upgraded on opening");
    run(&mut reopened, "sketch.edit", json!({"sketch":1}));
    let sk = sketch(&reopened);
    assert!((sk.offsets[0].distance - 2.0).abs() < 1e-8);
    assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::OffsetDistance { .. })));
    assert_eq!(ids(&result["curves"]).len(), sk.offsets[0].outputs.len());
}

#[test]
fn several_texts_edit_in_one_rebuild() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Labels"}));
    let a = run(&mut s, "sketch.text", json!({"text": "I", "at": [0, 0], "height": 10}))["link"].as_str().unwrap().to_string();
    let b = run(&mut s, "sketch.text", json!({"text": "I", "at": [30, 0], "height": 10}))["link"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Labels", "distance": 2}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let v0 = volume(&mut s);
    run(&mut s, "sketch.edit", json!({"sketch": "Labels"}));
    let (before, steps) = (s.evaluations, s.undo.len());
    let r = run(&mut s, "sketch.edit_text", json!({"edits": [{"link": a, "text": "II"}, {"link": b, "text": "II"}]}));
    assert_eq!(s.evaluations, before + 1, "one rebuild for both texts");
    assert_eq!(s.undo.len(), steps + 1, "one undo step for both texts");
    assert_eq!(r["edits"][1]["link"], json!(b), "{r}");
    // All or nothing: a bad second edit leaves the first text as it was.
    assert!(s.execute("sketch.edit_text", &json!({"edits": [{"link": a, "text": "III"}, {"link": "nope", "text": "I"}]})).is_err());
    assert!(s.execute("sketch.edit_text", &json!({"edits": []})).is_err());
    // A live frame takes the same list.
    let r = run(&mut s, "sketch.edit_text", json!({"edits": [{"link": a, "height": 12}, {"link": b, "height": 12}], "live": true}));
    assert_eq!(r["edits"][0]["link"], json!(a), "{r}");
    run(&mut s, "sketch.edit_text", json!({"edits": [{"link": a, "height": 10}, {"link": b, "height": 10}], "live": true}));
    run(&mut s, "sketch.drag_end", json!({}));
    run(&mut s, "sketch.finish", json!({}));
    let v1 = volume(&mut s);
    assert!((v1 / v0 - 2.0).abs() < 0.05, "two bars per label now: {v0} -> {v1}");
}

/// Two ends tied to each other only through a third curve's end stay tied when a trim takes
/// that curve away: they still meet there (found by a local trim fuzzer: two rectangles'
/// corners made coincident with one arc end came apart when the arc was trimmed).
#[test]
fn ends_tied_through_a_trimmed_away_end_stay_tied() {
    let mut s = new_sketch();
    for (a, b) in [([0, 0], [10, 0]), ([10, 0], [10, 10]), ([10, 0], [20, 5])] {
        run(&mut s, "sketch.line", json!({"points": [a, b], "infer": false, "connect": false}));
    }
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.end", "b": "l3.start"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l2.start", "b": "l3.start"}));
    assert!(solidcraft_sketch::loose_ends(&sketch(&s)).untied.is_empty());
    let r = run(&mut s, "sketch.trim", json!({"curve": "l3", "at": [15, 2.5]}));
    assert_eq!(r["result"]["deleted"], "l3");
    let sk = sketch(&s);
    let ends = solidcraft_sketch::loose_ends(&sk);
    assert!(ends.untied.is_empty(), "l1 and l2 still meet at (10, 0): {ends:?}");
    // Tied, not merely touching: dragging one end takes the other along.
    run(&mut s, "sketch.drag", json!({"entity": "l1.end", "from": [10, 0], "to": [12, 1]}));
    let sk = sketch(&s);
    let at = |r: &str| sk.point(sk.resolve_point(r).unwrap()).unwrap();
    assert!(at("l1.end").dist(at("l2.start")) < 1e-9);
}

/// An end held on a line exactly where that line meets another curve stays tied to it when a
/// trim takes the line away (found by the local trim fuzzer: a trimmed circle ended on a line
/// where a fillet started, and trimming the line left the circle's end loose on the fillet's).
#[test]
fn an_end_held_on_a_trimmed_away_line_at_its_end_stays_tied() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 10]], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[20, 5], [10, 0]], "infer": false, "connect": false}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l3.end", "b": "l2"}));
    assert!(solidcraft_sketch::loose_ends(&sketch(&s)).untied.is_empty());
    let r = run(&mut s, "sketch.trim", json!({"curve": "l2", "at": [10, 5]}));
    assert_eq!(r["result"]["deleted"], "l2");
    let ends = solidcraft_sketch::loose_ends(&sketch(&s));
    assert!(ends.untied.is_empty(), "l1 and l3 still meet at (10, 0): {ends:?}");
    run(&mut s, "sketch.drag", json!({"entity": "l1.end", "from": [10, 0], "to": [12, 1]}));
    let sk = sketch(&s);
    let at = |r: &str| sk.point(sk.resolve_point(r).unwrap()).unwrap();
    assert!(at("l1.end").dist(at("l3.end")) < 1e-9);
}

#[test]
fn trim_keeps_the_rest_of_a_dimensioned_line_where_it_was() {
    // A 40 x 40 square, its right side dimensioned with the Dimension tool (a line length).
    let mut s = new_sketch();
    let sq = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 40], [0, 40]], "closed": true, "infer": true}))["curves"]);
    let (right, top) = (sq[1].clone(), sq[2].clone());
    run(&mut s, "sketch.dimension", json!({"entities": [right]}));
    // A step drawn across the top right corner, its ends on the top and right sides.
    let step = ids(&run(&mut s, "sketch.line", json!({"points": [[23, 40], [23, 23], [40, 23]], "infer": true}))["curves"]);
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", step[0]), "b": top}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.end", step[1]), "b": right}));
    let corner = |s: &Session| {
        let sk = sketch(s);
        sk.point(sk.resolve_point(&format!("{}.end", step[1])).unwrap()).unwrap()
    };
    let forty = |s: &Session| {
        sketch(s).constraints.iter().filter(|c| c.kind.value().is_some_and(|v| close(v, 40.0))).map(|c| c.kind.clone()).collect::<Vec<_>>()
    };

    // Trim the right side above the step: the 40 stays between the square's corners, which are
    // both still there, instead of stretching the 23 mm that is left back to 40.
    run(&mut s, "sketch.trim", json!({"curve": right, "at": [40, 30]}));
    assert!(corner(&s).dist(Vec2::new(40.0, 23.0)) < 1e-6, "the step moved to {:?}", corner(&s));
    let sk = sketch(&s);
    let ends = sk.shape(sk.curve_index(&right).unwrap()).unwrap();
    assert!(matches!(ends, solidcraft_sketch::Shape::Line { a, b } if close(a.dist(b), 23.0)), "{ends:?}");
    assert!(matches!(forty(&s)[..], [ConstraintKind::Distance { .. }]), "{:?}", forty(&s));

    // Trim the top side right of the step: the corner the 40 measured to goes, and the 40 with it.
    run(&mut s, "sketch.trim", json!({"curve": top, "at": [30, 40]}));
    assert!(corner(&s).dist(Vec2::new(40.0, 23.0)) < 1e-6, "the step moved to {:?}", corner(&s));
    assert!(forty(&s).is_empty(), "{:?}", forty(&s));
}

/// #3052: the piece Trim shows under the cursor is the one `sketch.trim` takes away there: its
/// ends lie on the crossings either side of the cursor (or the curve's own end), and after the
/// trim no curve runs through its middle any more. A line crossed twice, its middle and an end
/// piece; a circle crossed by a line, the half round the cursor; a line nothing crosses, whole.
#[test]
fn trim_piece_is_what_a_trim_there_takes_away() {
    let near = |a: Vec2, b: [f64; 2]| (a - Vec2::new(b[0], b[1])).len() < 1e-6;
    let crossed_line = || {
        let mut s = new_sketch();
        let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0,0], [30,0]], "connect": false}))["curves"])[0].clone();
        run(&mut s, "sketch.line", json!({"points": [[10,-5], [10,5]], "connect": false}));
        run(&mut s, "sketch.line", json!({"points": [[20,-5], [20,5]], "connect": false}));
        (s, line)
    };
    let crossed_circle = || {
        let mut s = new_sketch();
        let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0,0], "radius": 10}))["curves"])[0].clone();
        run(&mut s, "sketch.line", json!({"points": [[-20,0], [20,0]], "connect": false}));
        (s, circle)
    };
    let cases: [(&dyn Fn() -> (Session, String), [f64; 2], [[f64; 2]; 2], [f64; 2]); 4] = [
        (&crossed_line, [15.0, 0.0], [[10.0, 0.0], [20.0, 0.0]], [15.0, 0.0]),
        (&crossed_line, [4.0, 0.0], [[0.0, 0.0], [10.0, 0.0]], [5.0, 0.0]),
        (&crossed_circle, [0.0, 10.0], [[10.0, 0.0], [-10.0, 0.0]], [0.0, 10.0]),
        (&crossed_circle, [0.0, -10.0], [[10.0, 0.0], [-10.0, 0.0]], [0.0, -10.0]),
    ];
    for (make, at, ends, inside) in cases {
        let (mut s, curve) = make();
        let piece = super::trim_piece(&sketch(&s), &curve, Vec2::new(at[0], at[1])).unwrap();
        let (first, last) = (piece[0], piece[piece.len() - 1]);
        assert!((near(first, ends[0]) && near(last, ends[1])) || (near(first, ends[1]) && near(last, ends[0])), "{at:?}: {first:?} {last:?}");
        let mid = if piece.len() > 2 { piece[piece.len() / 2] } else { (first + last) * 0.5 };
        assert!(near(mid, inside), "{at:?}: {mid:?}");
        run(&mut s, "sketch.trim", json!({"curve": curve, "at": at}));
        let sk = sketch(&s);
        assert!(!(0..sk.curves.len()).filter_map(|i| sk.shape(i)).any(|sh| sh.dist(mid) < 1e-6), "the trim at {at:?} took the piece shown away");
    }
    let mut s = new_sketch();
    let lone = ids(&run(&mut s, "sketch.line", json!({"points": [[0,0], [8,0]], "connect": false}))["curves"])[0].clone();
    let piece = super::trim_piece(&sketch(&s), &lone, Vec2::new(3.0, 0.0)).unwrap();
    assert!(near(piece[0], [0.0, 0.0]) && near(piece[piece.len() - 1], [8.0, 0.0]), "{piece:?}");
}

/// The hover keeps one [`super::TrimHover`] per curve while the sketch is unchanged and asks it
/// for each cursor position: it answers what working the piece out afresh there answers, and the
/// trim there takes that piece away. Lines, circles and arcs cut by each other and by a spline.
/// Extend's previews depend on the cursor only through the end it grows
/// ([`super::extend_end_at`]), which lets the hover keep them while that end stays the nearer.
#[test]
fn trim_hover_made_once_and_extend_previews_per_end_answer_as_afresh() {
    let mut s = new_sketch();
    for y in [0.0, 6.0, 13.0] {
        run(&mut s, "sketch.line", json!({"points": [[-20, y], [40, y]], "connect": false}));
    }
    for x in [-8.0, 9.0, 27.0] {
        run(&mut s, "sketch.circle.center", json!({"center": [x, 4], "radius": 5}));
    }
    run(&mut s, "sketch.arc.three_point", json!({"start": [-15, -6], "end": [35, -6], "through": [10, 18]}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-12, -9], [0, 20], [14, -8], [30, 19]]}));
    run(&mut s, "sketch.line", json!({"points": [[3, 3], [5, 4]], "connect": false}));
    let sk = sketch(&s);
    let (mut trimmed, mut extended) = (0, 0);
    for (ci, c) in sk.curves.iter().enumerate() {
        let Some(hover) = super::trim_hover(&sk, &c.id) else {
            assert!(c.kind.is_freeform(), "{}", c.id);
            continue;
        };
        let poly = sk.polyline(ci);
        for k in 1..12 {
            let at = poly[(poly.len() - 1) * k / 12] + Vec2::new(0.01, -0.02);
            let piece = hover.piece(at);
            assert_eq!(piece, super::trim_piece(&sk, &c.id, at), "{} at {at:?}", c.id);
            let Some(piece) = piece else { continue };
            if k % 4 == 1 {
                let mut after = sk.clone();
                let (_, removed) = super::remove_piece(&mut after, ci, at, "sketch.trim").unwrap();
                if c.kind.is_freeform() {
                    assert_eq!(piece, removed, "{} at {at:?}", c.id);
                }
                let mid = if piece.len() > 2 { piece[piece.len() / 2] } else { (piece[0] + piece[1]) * 0.5 };
                assert!(!(0..after.curves.len()).filter_map(|i| after.shape(i)).any(|sh| sh.dist(mid) < 1e-6), "{} at {at:?}", c.id);
                trimmed += 1;
            }
        }
        if !matches!(c.kind, CurveKind::Line { .. } | CurveKind::Arc { .. }) {
            continue;
        }
        let (CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. }) = c.kind else { continue };
        let (qa, qb) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        for k in 0..=10 {
            let at = qa.lerp(qb, f64::from(k) / 10.0) + Vec2::new(0.3, 0.2);
            let at_b = super::extend_end_at(&sk, ci, at).unwrap();
            let end = if at_b { qb } else { qa };
            let preview = |p: Vec2| {
                if matches!(c.kind, CurveKind::Arc { .. }) {
                    super::extend_arc_preview(&sk, ci, p)
                } else {
                    super::extend_preview(&sk, ci, p).map(|q| vec![q])
                }
            };
            assert_eq!(preview(at), preview(end), "{} at {at:?}", c.id);
            extended += usize::from(preview(at).is_some());
        }
    }
    assert!(trimmed >= 15 && extended >= 40, "{trimmed} trims, {extended} extensions");
}

/// An offset's ends follow its source curves, so breaking it is refused (a trim used to report
/// success and leave the curve whole; since #8074 a trim releases the copy first, and since #39342
/// an extend does: see `extend_releases_an_offsets_copy_keeping_its_distance`).
/// Once the association is broken the trim cuts it as an ordinary line.
#[test]
fn break_refuses_an_offsets_ends_until_its_association_is_broken() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let out = ids(&run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": "2 mm", "side": [-5, -5]}))["curves"]);
    assert_eq!(out, ["l5", "l6", "l7", "l8"]);
    run(&mut s, "sketch.line", json!({"points": [[20, -10], [20, 10]]}));
    let before = serde_json::to_value(sketch(&s)).unwrap();
    // Trim releases the copy instead (#8074): see `trim_cuts_a_piece_of_an_offset_copy_made_from_several_curves`.
    for params in [json!({"curve": "l5", "at": [30, -2]}), json!({"curve": "l5", "points": [[20, -2]]})] {
        let e = s.execute("sketch.break", &params).unwrap_err().to_string();
        assert!(e.contains("offset") && e.contains("break the offset association"), "{params}: {e}");
    }
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before, "a refused break changes nothing");

    run(&mut s, "sketch.offset.break", json!({"curve": "l5"}));
    run(&mut s, "sketch.trim", json!({"curve": "l5", "at": [30, -2]}));
    let sk = sketch(&s);
    let sh = sk.shape(sk.curve_index("l5").unwrap()).unwrap();
    assert!(
        matches!(sh, solidcraft_sketch::Shape::Line { a, b } if a.dist(Vec2::new(-2.0, -2.0)) < 1e-9 && b.dist(Vec2::new(20.0, -2.0)) < 1e-9),
        "{sh:?}"
    );
}

/// #39342: extending a line or an arc made by Offset was refused, though Trim takes it. The offset is
/// released first, as Trim does it: the copy keeps its distance from the source, still driven by the
/// offset's parameter, the reply names the released curves, and one undo puts the offset back.
/// Extending the source keeps the offset.
#[test]
fn extend_releases_an_offsets_copy_keeping_its_distance() {
    let line = |s: &Session, id: &str| {
        let sk = sketch(s);
        match sk.shape(sk.curve_index(id).unwrap()).unwrap() {
            solidcraft_sketch::Shape::Line { a, b } => (a, b),
            other => panic!("{id}: {other:?}"),
        }
    };
    let near = |p: Vec2, x: f64, y: f64| p.dist(Vec2::new(x, y)) < 1e-7;
    // l1 along y = 0 to x = 30, its copy 5 mm above it, and an upright line at x = 40.
    let offset_line = || {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l1"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1"]}));
        run(&mut s, "sketch.line", json!({"points": [[40, -10], [40, 20]], "ids": ["l2"], "connect": false, "infer": false}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["l2"]}));
        let offset = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": "5 mm", "side": [10, 10]}));
        let parameter = offset["param"].as_str().unwrap().to_string();
        (s, ids(&offset["curves"])[0].clone(), parameter)
    };
    for pair in [false, true] {
        let (mut s, copy, parameter) = offset_line();
        let before = s.doc.to_json();
        let params = if pair {
            run(&mut s, "sketch.line", json!({"points": [[50, 8], [50, 20]], "ids": ["l9"], "connect": false, "infer": false}));
            json!({"curves": [copy.as_str(), "l9"]})
        } else {
            json!({"curve": copy.as_str(), "at": [29, 5]})
        };
        let r = run(&mut s, "sketch.extend", params);
        assert_eq!(r["sketch"]["solved"], json!(true), "{r}");
        assert_eq!(r["offset_released"], json!([copy]), "{r}");
        assert!(sketch(&s).offsets.is_empty(), "pair {pair}");
        let (a, b) = line(&s, &copy);
        let reached = if pair { 50.0 } else { 40.0 };
        assert!(near(a, 0.0, 5.0) && near(b, reached, 5.0), "pair {pair}: {a:?} {b:?}");
        run(&mut s, "parameters.change", json!({"name": parameter, "expression": "7 mm"}));
        let (a, b) = line(&s, &copy);
        assert!((a.y - 7.0).abs() < 1e-7 && (b.y - 7.0).abs() < 1e-7, "pair {pair}: the parameter drives the distance: {a:?} {b:?}");
        for _ in 0..if pair { 3 } else { 2 } {
            run(&mut s, "edit.undo", json!({}));
        }
        assert_eq!(s.doc.to_json(), before, "pair {pair}: undo puts the offset back");
    }

    // The side of an offset outline runs past its corner; the other sides stay where they were.
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "l2", "l3", "l4"]}));
    let out = ids(&run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": "2 mm", "side": [-5, -5]}))["curves"]);
    run(&mut s, "sketch.line", json!({"points": [[60, -10], [60, 10]], "connect": false, "infer": false}));
    let others: Vec<_> = out[1..].iter().map(|id| line(&s, id)).collect();
    let r = run(&mut s, "sketch.extend", json!({"curve": out[0], "at": [41, -2]}));
    assert_eq!(ids(&r["offset_released"]).len(), out.len(), "{r}");
    let (a, b) = line(&s, &out[0]);
    assert!((near(a, -2.0, -2.0) && near(b, 60.0, -2.0)) || (near(b, -2.0, -2.0) && near(a, 60.0, -2.0)), "{a:?} {b:?}");
    for (id, (a, b)) in out[1..].iter().zip(others) {
        let now = line(&s, id);
        assert!(now.0.dist(a) < 1e-7 && now.1.dist(b) < 1e-7, "{id}: {now:?}, was {a:?} {b:?}");
    }

    // At its other end the side leaves the corner it shares, and still follows the parameter with
    // the other sides.
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "l2", "l3", "l4"]}));
    let offset = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": "2 mm", "side": [-5, -5]}));
    let out = ids(&offset["curves"]);
    run(&mut s, "sketch.line", json!({"points": [[-20, -10], [-20, 10]], "ids": ["stop"], "connect": false, "infer": false}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["stop"]}));
    run(&mut s, "sketch.extend", json!({"curve": out[0], "at": [-1, -2]}));
    for d in [2.0, 5.0] {
        run(&mut s, "parameters.change", json!({"name": offset["param"], "expression": format!("{d} mm")}));
        let (a, b) = line(&s, &out[0]);
        assert!(near(a, -20.0, -d) && (b.y + d).abs() < 1e-7, "{d}: {a:?} {b:?}");
        let (a, b) = line(&s, &out[2]);
        assert!((a.y - 30.0 - d).abs() < 1e-7 && (b.y - 30.0 - d).abs() < 1e-7, "{d}: {a:?} {b:?}");
    }

    // A side left of a rounded outline, inset past its corner rounds: one click extends it.
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.start", "l1.end", "l2.end", "l3.end"], "radius": "3 mm"}));
    let outline: Vec<String> = sketch(&s).curves.iter().map(|c| c.id.clone()).collect();
    run(&mut s, "sketch.constraint.fix", json!({"entities": outline}));
    let offset = run(&mut s, "sketch.offset", json!({"curves": outline, "distance": "5 mm", "side": [20, 15]}));
    let side = ids(&offset["curves"])
        .into_iter()
        .find(|id| {
            let sk = sketch(&s);
            let shape = sk.shape(sk.curve_index(id).unwrap());
            matches!(shape, Some(solidcraft_sketch::Shape::Line { a, b }) if (a.y - 5.0).abs() < 1e-7 && (b.y - 5.0).abs() < 1e-7)
        })
        .expect("the lower side");
    let r = run(&mut s, "sketch.extend", json!({"curve": side, "at": [34, 5]}));
    assert!(ids(&r["offset_released"]).contains(&side), "{r}");
    for d in [5.0, 6.0] {
        run(&mut s, "parameters.change", json!({"name": offset["param"], "expression": format!("{d} mm")}));
        let (a, b) = line(&s, &side);
        assert!((a.y - d).abs() < 1e-7 && (b.y - d).abs() < 1e-7 && (a.x.max(b.x) - 40.0).abs() < 1e-7, "{d}: {a:?} {b:?}");
    }

    // An arc's copy grows along its circle and keeps its gap.
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}))["curves"])[0].clone();
    let copy = ids(&run(&mut s, "sketch.offset", json!({"curves": [arc], "distance": "2 mm", "side": [20, 20]}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [-5, 0]], "connect": false, "infer": false}));
    let r = run(&mut s, "sketch.extend", json!({"curve": copy, "at": [0, 12]}));
    assert_eq!(r["offset_released"], json!([copy]), "{r}");
    let sk = sketch(&s);
    let CurveKind::Arc { a, b, .. } = sk.curves[sk.curve_index(&copy).unwrap()].kind else { panic!("{copy} is an arc") };
    assert!([a, b].iter().any(|p| near(sk.points[*p].pos, -12.0, 0.0)), "{:?} {:?}", sk.points[a].pos, sk.points[b].pos);

    // The source grows as before, and its offset follows.
    let (mut s, copy, _) = offset_line();
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1"], "fixed": false}));
    let r = run(&mut s, "sketch.extend", json!({"curve": "l1", "at": [29, 0]}));
    assert!(r.get("offset_released").is_none(), "{r}");
    assert_eq!(sketch(&s).offsets.len(), 1);
    let (_, b) = line(&s, &copy);
    assert!(near(b, 40.0, 5.0), "{b:?}");
}

/// #2874, #8903: an offset's corners follow its source curves, so a fillet there first releases
/// the offset into ordinary lines, each held parallel to its source at the offset's distance
/// (still driven by the offset's parameter), and then rounds the corners. Before #8903 the fillet
/// was refused; before #2874 it left full circles and an unsolved sketch.
#[test]
fn fillet_releases_an_offsets_corners_keeping_its_distance() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    // Fully dimensioned (its first corner is on the origin), so each released line has a known place.
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "40 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "type": "length", "value": "30 mm"}));
    let offset = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": "2 mm", "side": [-5, -5]}));
    let out = ids(&offset["curves"]);
    assert_eq!(out, ["l5", "l6", "l7", "l8"]);
    let distance = offset["param"].as_str().unwrap().to_string();
    let corners = json!({"points": ["l5.start", "l5.end", "l6.end", "l7.end"], "radius": "2 mm"});
    let f = run(&mut s, "sketch.fillet", corners);
    assert_eq!(f["sketch"]["solved"], json!(true), "{f}");
    assert_eq!(ids(&f["offset_released"]), out, "{f}");
    let sk = sketch(&s);
    assert!(sk.offsets.is_empty(), "the offset association is released");
    let arcs = ids(&f["curves"]);
    assert_eq!(arcs.len(), 4);
    for arc in &arcs {
        let ai = sk.curve_index(arc).unwrap();
        assert!(matches!(sk.curves[ai].kind, CurveKind::Arc { .. }), "{arc} is a trimmed arc");
        assert!((sk.radius(ai).unwrap() - 2.0).abs() < 1e-7);
    }
    // The released lines still stand the offset's distance outside the 40 × 30 mm rectangle, and
    // the distance parameter moves them: the bottom line (l5) below it, the right one (l6) right
    // of it, the top one (l7) above it, the left one (l8) left of it. A line that flipped inside
    // would sit at the mirrored coordinate.
    let at = |s: &Session, output: &str| {
        let sk = sketch(s);
        match sk.shape(sk.curve_index(output).unwrap()).unwrap() {
            solidcraft_sketch::Shape::Line { a, .. } => a,
            other => panic!("{other:?}"),
        }
    };
    for (d, when) in [(2.0, "after the fillet"), (3.0, "after the distance changed")] {
        if d == 3.0 {
            run(&mut s, "parameters.change", json!({"name": distance, "expression": "3 mm"}));
        }
        let expected: [(fn(Vec2) -> f64, f64); 4] = [(|p| p.y, -d), (|p| p.x, 40.0 + d), (|p| p.y, 30.0 + d), (|p| p.x, -d)];
        for ((coordinate, value), output) in expected.iter().zip(&out) {
            let p = at(&s, output);
            assert!((coordinate(p) - value).abs() < 1e-7, "{output} {when}: at {p:?}, expected {value}");
        }
    }

    // A chamfer releases an offset the same way.
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": "2 mm", "side": [-5, -5]}));
    let c = run(&mut s, "sketch.chamfer.equal_distance", json!({"point": "l6.end", "distance": 1}));
    assert_eq!(c["sketch"]["solved"], json!(true), "{c}");
    assert_eq!(ids(&c["offset_released"]).len(), 4, "{c}");
    assert!(sketch(&s).offsets.is_empty());
}

/// #35305: Trim of a spline's offset is refused, and the refusal names the command that lets it
/// through, Break Offset Association.
#[test]
fn trim_refusal_on_an_offset_output_names_break_offset_association() {
    let mut s = new_sketch();
    let spline =
        ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [6, 12], [14, 8], [20, 0]], "connect": false}))["curves"])[0].clone();
    let output = ids(&run(&mut s, "sketch.offset", json!({"curves": [spline], "distance": "1 mm", "side": [10, 30]}))["curves"])[0].clone();
    let e = s.execute("sketch.trim", &json!({"curve": output, "at": [10, 12]})).unwrap_err().to_string();
    assert!(e.contains("break the offset association") && e.contains("sketch.offset.break"), "{e}");
}

/// #2874, #8903: an offset this PR does not release keeps its association, so Fillet and
/// Chamfer still refuse a corner on its output, before anything changes. A circle's offset is
/// one: a fillet between it and a line ending on it is refused, and the sketch stays as it was.
#[test]
fn fillet_still_refuses_a_corner_on_a_circle_offset() {
    let mut s = new_sketch();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    let output = ids(&run(&mut s, "sketch.offset", json!({"curves": [circle], "distance": "2 mm", "side": [20, 0]}))["curves"])[0].clone();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[12, 0], [30, 0]]}))["curves"])[0].clone();
    let before = serde_json::to_value(sketch(&s)).unwrap();
    let e = s.execute("sketch.fillet", &json!({"a": line, "b": output, "radius": "2 mm"})).unwrap_err().to_string();
    assert!(e.contains("is an offset") && e.contains("break the offset association"), "{e}");
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before, "a refused fillet changes nothing");
    assert_eq!(sketch(&s).offsets.len(), 1, "the circle's offset keeps its association");
}

/// #8903: an offset of an outline with a rounded corner has an arc among its curves. Filleting
/// one of the offset's sharp corners releases the arc too: it keeps its source's centre and
/// stays the offset's distance from the source arc.
#[test]
fn fillet_releases_an_offset_with_an_arc() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let rounded = run(&mut s, "sketch.fillet", json!({"point": "l2.end", "radius": "5 mm"}));
    let source_arc = ids(&rounded["curves"])[0].clone();
    let sk = sketch(&s);
    let chain: Vec<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
    let offset = run(&mut s, "sketch.offset", json!({"curves": chain, "distance": "2 mm", "side": [-5, -5]}));
    let out = ids(&offset["curves"]);
    let sk = sketch(&s);
    let output_arc = out.iter().find(|id| matches!(sk.curves[sk.curve_index(id).unwrap()].kind, CurveKind::Arc { .. })).unwrap().clone();
    let corner = out.iter().find(|id| matches!(sk.curves[sk.curve_index(id).unwrap()].kind, CurveKind::Line { .. })).unwrap().clone();
    let f = run(&mut s, "sketch.fillet", json!({"point": format!("{corner}.start"), "radius": "1 mm"}));
    assert_eq!(f["sketch"]["solved"], json!(true), "{f}");
    assert!(ids(&f["offset_released"]).contains(&output_arc), "{f}");
    let radii = |s: &Session| {
        let sk = sketch(s);
        (sk.radius(sk.curve_index(&source_arc).unwrap()).unwrap(), sk.radius(sk.curve_index(&output_arc).unwrap()).unwrap())
    };
    let (source, output) = radii(&s);
    assert!((source - output).abs() > 1.0 && ((source - output).abs() - 2.0).abs() < 1e-7, "{source} {output}");
    run(&mut s, "parameters.change", json!({"name": rounded["param"], "expression": "8 mm"}));
    let (source, output) = radii(&s);
    assert!((source - 8.0).abs() < 1e-7 && ((source - output).abs() - 2.0).abs() < 1e-7, "{source} {output}");
}

/// #35955: a fillet at the end of an offset arc that a line is joined to left the arc's ends fixed
/// where they were, so no other offset distance could be given any more ("its constraints would
/// conflict"). The arcs keep one centre, so each radius is the source's less the distances.
#[test]
fn fillet_at_an_offset_arcs_joined_end_keeps_the_offset_distances_editable() {
    let mut s = new_sketch();
    // The source's ends are (-2.5172989, ±3) from its centre: at its radius along (-ux, ±uy).
    let (cx, x, r1, ux, uy) = (-17.5837781_f64, -20.101077_f64, 3.916_221_872_f64, 0.642_787_611_f64, 0.766_044_442_f64);
    let arc = json!({"center": [cx, 3], "start": [x, 6], "end": [x, 0], "construction": true});
    let a1 = ids(&run(&mut s, "sketch.arc.center_point", arc)["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entities": [a1, format!("{a1}.center")]}));
    let inside = [cx, 3.0];
    let a2 =
        ids(&run(&mut s, "sketch.offset", json!({"curves": [a1], "distance": "0.3 mm", "side": inside, "param": "clearance"}))["curves"])[0].clone();
    let a3 = ids(&run(&mut s, "sketch.offset", json!({"curves": [a2], "distance": "1.2 mm", "side": inside, "param": "gap"}))["curves"])[0].clone();
    let at = |s: &Session, p: &str| {
        let sk = sketch(s);
        sk.point(sk.resolve_point(p).unwrap()).unwrap()
    };
    // A 5 mm horizontal line from each arc's end, joined at the far side, and one between the starts.
    let (end2, end3) = (at(&s, &format!("{a2}.end")), at(&s, &format!("{a3}.end")));
    let infer = |points: Value, id: &str| json!({"points": points, "ids": [id], "infer": true});
    run(&mut s, "sketch.line", infer(json!([format!("{a2}.end"), [end2.x + 5.0, end2.y]]), "low"));
    run(&mut s, "sketch.dimension", json!({"entities": ["low"], "type": "length", "value": "5 mm"}));
    run(&mut s, "sketch.line", infer(json!([format!("{a3}.end"), [end2.x + 5.0, end3.y]]), "high"));
    run(&mut s, "sketch.line", infer(json!(["low.end", "high.end"]), "side"));
    run(&mut s, "sketch.line", json!({"points": [format!("{a2}.start"), format!("{a3}.start")], "ids": ["cap"]}));
    let free = dof(&mut s);
    let before = s.doc.to_json();
    let construction = |s: &Session| sketch(s).curves.iter().filter(|c| c.construction).count();
    let drawn = construction(&s);
    let f = run(&mut s, "sketch.fillet", json!({"point": format!("{a3}.start"), "radius": "0.8 mm"}));
    assert_eq!(f["sketch"]["solved"], json!(true), "{f}");
    assert_eq!(ids(&f["offset_released"]), std::slice::from_ref(&a3), "{f}");
    let round = ids(&f["curves"])[0].clone();
    // The cap holds the start; no line joins a3's other end to a2's, so a construction line does.
    assert_eq!(construction(&s), drawn + 1);
    let check = |s: &mut Session, clearance: f64, gap: f64, r: f64| {
        let sk = sketch(s);
        let radius = |id: &str| sk.radius(sk.curve_index(id).unwrap()).unwrap();
        let what = format!("clearance {clearance}, gap {gap}");
        assert!((radius(&a2) - (r1 - clearance)).abs() < 1e-6, "{what}: {}", radius(&a2));
        assert!((radius(&a3) - (r1 - clearance - gap)).abs() < 1e-6, "{what}: {}", radius(&a3));
        assert!((radius(&round) - r).abs() < 1e-6, "{what}: {}", radius(&round));
        // The far ends stay on the radius through the source arc's end, and nothing comes free.
        for (id, r) in [(&a2, r1 - clearance), (&a3, r1 - clearance - gap)] {
            let end = at(s, &format!("{id}.end"));
            assert!(end.dist(Vec2::new(cx - ux * r, 3.0 - uy * r)) < 1e-6, "{what}: {id} ends at {end:?}");
        }
        assert_eq!(dof(s), free, "{what}");
        // The round still runs from the arc to the line, and the outline is still closed.
        let area = profiles(s);
        assert!(area.len() == 1 && area[0] > 0.0, "{what}: {area:?}");
        assert!((at(s, "low.end").x - at(s, "low.start").x - 5.0).abs() < 1e-6, "{what}: the 5 mm line");
        assert!((at(s, "high.start").y - at(s, "high.end").y).abs() < 1e-6, "{what}: the upper line is horizontal");
    };
    check(&mut s, 0.3, 1.2, 0.8);
    let set = |s: &mut Session, name: &str, value: &str| run(s, "parameters.change", json!({"name": name, "expression": value}));
    for (value, gap) in [("1.19 mm", 1.19), ("1.3 mm", 1.3), ("2 mm", 2.0), ("1.2 mm", 1.2)] {
        set(&mut s, "gap", value);
        check(&mut s, 0.3, gap, 0.8);
    }
    set(&mut s, "clearance", "0.4 mm");
    check(&mut s, 0.4, 1.2, 0.8);
    // Five changed values and the fillet: undone, the offset and its joined ends are back.
    for _ in 0..6 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.doc.to_json(), before);
}

/// The degrees of freedom of the sketch being edited.
fn dof(s: &mut Session) -> u64 {
    run(s, "sketch.solve", json!({}))["dof"].as_u64().unwrap()
}

/// The two ends of a line.
fn both_ends(s: &Session, id: &str) -> (Vec2, Vec2) {
    let sk = sketch(s);
    match sk.shape(sk.curve_index(id).unwrap()).unwrap() {
        Shape::Line { a, b } => (a, b),
        other => panic!("{id}: {other:?}"),
    }
}

/// #35955 with lines: a strip between an L and its offset, closed by a line at each end. Rounding
/// the offset's corner frees its ends where the closing lines meet them, so its distance still
/// moves both lines. The strip's other ends stay straight across from the L's ends, on x = 0 and
/// y = 20. At distance d it is a 20 by d and a d by 20 - d rectangle; cutting the inner corner adds
/// 4 - pi (2 mm fillet: a 2 by 2 square less a quarter disc) or 2 (2 mm chamfer: half that square).
#[test]
fn fillet_at_the_corner_of_a_closed_strip_keeps_the_offset_distance_editable() {
    for (cut, corner) in [("sketch.fillet", 4.0 - std::f64::consts::PI), ("sketch.chamfer.equal_distance", 2.0)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 20]], "ids": ["l1", "l2"]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "l2"]}));
        let offset = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2"], "distance": "3 mm", "side": [10, 10], "param": "strip"}));
        assert_eq!(ids(&offset["curves"]), ["l3", "l4"], "{offset}");
        run(&mut s, "sketch.line", json!({"points": ["l1.start", "l3.start"], "ids": ["c1"]}));
        run(&mut s, "sketch.line", json!({"points": ["l2.end", "l4.end"], "ids": ["c2"]}));
        let size = if cut == "sketch.fillet" { "radius" } else { "distance" };
        let f = run(&mut s, cut, json!({"point": "l3.end", size: 2}));
        assert_eq!(f["sketch"]["solved"], json!(true), "{cut}: {f}");
        assert_eq!(dof(&mut s), 0, "{cut}");
        for (value, d) in [("4 mm", 4.0), ("1 mm", 1.0)] {
            run(&mut s, "parameters.change", json!({"name": "strip", "expression": value}));
            let ((a, b), (c, e)) = (both_ends(&s, "l3"), both_ends(&s, "l4"));
            assert!((a.y - d).abs() < 1e-6 && (b.y - d).abs() < 1e-6, "{cut} {value}: l3 along y = {d}: {a:?} {b:?}");
            assert!((c.x - 20.0 + d).abs() < 1e-6 && (e.x - 20.0 + d).abs() < 1e-6, "{cut} {value}: l4 along x = {}: {c:?} {e:?}", 20.0 - d);
            assert!(a.x.abs() < 1e-6 && (e.y - 20.0).abs() < 1e-6, "{cut} {value}: the ends stay on x = 0 and y = 20: {a:?} {e:?}");
            let area = profiles(&s);
            let expected = 20.0 * d + (20.0 - d) * d + corner;
            assert!(area.len() == 1 && (area[0] - expected).abs() < 1e-5, "{cut} {value}: {area:?}, expected {expected}");
            assert_eq!(dof(&mut s), 0, "{cut} {value}");
        }
    }
}

/// #35955 between two arcs: a quarter band inside a 20 mm arc round the origin, closed by a line on
/// each axis, with a 1 mm fillet where the inner arc meets the line on the x axis. With R = 20 - d
/// and the round's centre at (c, 1), c = sqrt((R + 1)^2 - 1), t = asin(1 / (R + 1)), the area is
/// pi/4 (400 - R^2) less the cut corner c/2 - R^2 t/2 - (pi/2 - t)/2: 137.2502824 at d = 5 and
/// 59.4927548 at d = 2. The line on the x axis then starts under the centre, at x = c.
#[test]
fn fillet_at_the_end_of_a_band_between_two_arcs_keeps_its_ends_square() {
    let mut s = new_sketch();
    let outer = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [20, 0], "end": [0, 20]}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entities": [outer]}));
    let offset = run(&mut s, "sketch.offset", json!({"curves": [outer], "distance": "3 mm", "side": [5, 5], "param": "band"}));
    let inner = ids(&offset["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [format!("{outer}.start"), format!("{inner}.start")], "ids": ["low"]}));
    run(&mut s, "sketch.line", json!({"points": [format!("{outer}.end"), format!("{inner}.end")], "ids": ["high"]}));
    let free = dof(&mut s);
    run(&mut s, "sketch.fillet", json!({"point": format!("{inner}.start"), "radius": "1 mm"}));
    assert_eq!(dof(&mut s), free);
    for (value, d, start, area) in [("5 mm", 5.0, 15.968_719_4, 137.250_282_4), ("2 mm", 2.0, 18.973_666_0, 59.492_754_8)] {
        run(&mut s, "parameters.change", json!({"name": "band", "expression": value}));
        let (a, b) = both_ends(&s, "low");
        assert!(a.dist(Vec2::new(20.0, 0.0)) < 1e-6 && b.dist(Vec2::new(start, 0.0)) < 1e-6, "{value}: {a:?} {b:?}");
        let (a, b) = both_ends(&s, "high");
        assert!(a.dist(Vec2::new(0.0, 20.0)) < 1e-6 && b.dist(Vec2::new(0.0, 20.0 - d)) < 1e-6, "{value}: {a:?} {b:?}");
        let found = profiles(&s);
        assert!(found.len() == 1 && (found[0] - area).abs() < 1e-5, "{value}: {found:?}, expected {area}");
        assert_eq!(dof(&mut s), free, "{value}");
    }
}

/// #35955: an offset made with free ends keeps them free when a fillet releases it. One end was slid
/// to x = -2, with a line joined to it; the other is straight across, with a line to its source.
#[test]
fn fillet_at_the_corner_of_an_offset_with_free_ends_leaves_them_free() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 20]], "ids": ["l1", "l2"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "l2"]}));
    let offset =
        run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2"], "distance": "3 mm", "side": [10, 10], "param": "wall", "free_ends": true}));
    assert_eq!(ids(&offset["curves"]), ["l3", "l4"], "{offset}");
    run(&mut s, "sketch.move_point", json!({"point": "l3.start", "to": [-2, 3]}));
    assert!(both_ends(&s, "l3").0.dist(Vec2::new(-2.0, 3.0)) < 1e-6, "{:?}", both_ends(&s, "l3"));
    run(&mut s, "sketch.line", json!({"points": ["l3.start", [-10, 10]], "ids": ["tail"]}));
    run(&mut s, "sketch.line", json!({"points": ["l2.end", "l4.end"], "ids": ["cap"]}));
    // Each end slides (1 + 1) and the tail's far end moves both ways (2).
    assert_eq!(dof(&mut s), 4);
    run(&mut s, "sketch.fillet", json!({"point": "l3.end", "radius": 2}));
    assert_eq!(dof(&mut s), 4, "the fillet holds neither end");
    assert!(sketch(&s).curves.iter().all(|c| !c.construction));
    run(&mut s, "parameters.change", json!({"name": "wall", "expression": "4 mm"}));
    let ((a, b), (c, e)) = (both_ends(&s, "l3"), both_ends(&s, "l4"));
    assert!((a.y - 4.0).abs() < 1e-6 && (b.y - 4.0).abs() < 1e-6, "l3 along y = 4: {a:?} {b:?}");
    assert!((c.x - 16.0).abs() < 1e-6 && (e.x - 16.0).abs() < 1e-6, "l4 along x = 16: {c:?} {e:?}");
    assert!(a.x < -1.0, "the slid end is not brought back over the source's end: {a:?}");
}

/// Free ends are the chain's two outer ends only: where a line meets an arc tangent, the offset's
/// joint still has to be held when the offset is released.
#[test]
fn an_offset_with_free_ends_still_lists_its_tangent_joint_as_sliding() {
    for (free, ends) in [(false, vec!["l2.start", "l2.end", "a2.end"]), (true, vec!["l2.end"])] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [40, 12], "start": [40, 0], "end": [52, 12]}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "a1"], "fixed": true}));
        let offset = run(&mut s, "sketch.offset", json!({"curves": ["l1", "a1"], "distance": 2, "free_ends": free}));
        assert_eq!(ids(&offset["curves"]), ["l2", "a2"], "{offset}");
        let sk = sketch(&s);
        let found: Vec<usize> = sk.offset_sliding_ends(0).iter().map(|e| e.end).collect();
        let expected: Vec<usize> = ends.iter().map(|p| sk.resolve_point(p).unwrap()).collect();
        assert_eq!(found, expected, "free ends: {free}");
    }
}

/// #35955: a corner cut at an offset arc's own end, with no line to the source's end, gets no
/// construction line. A chamfer there is refused for the fixed end, as before, not for a line nobody
/// drew; a fillet rounds it.
#[test]
fn a_cut_at_an_offset_arcs_end_adds_no_construction_line_there() {
    let mut s = new_sketch();
    let outer = ids(&run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [20, 0], "end": [0, 20]}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entities": [outer]}));
    let offset = run(&mut s, "sketch.offset", json!({"curves": [outer], "distance": "3 mm", "side": [5, 5]}));
    let corner = format!("{}.start", ids(&offset["curves"])[0]);
    run(&mut s, "sketch.line", json!({"points": [corner, [10, -5]]}));
    let before = s.doc.to_json();
    let e = s.execute("sketch.chamfer.equal_distance", &json!({"point": corner, "distance": 1})).unwrap_err().to_string();
    assert!(e.contains("it is fixed"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    let f = run(&mut s, "sketch.fillet", json!({"point": corner, "radius": 1}));
    assert_eq!(f["sketch"]["solved"], json!(true), "{f}");
    assert!(sketch(&s).curves.iter().all(|c| !c.construction));
}

/// #35955 on a U of three lines, 30 wide and 20 high, closed at the top by a line at each end. At
/// distance d the band is two 20 by d legs and a 30 - 2d by d base. A 2 mm fillet at an inner corner
/// adds 4 - pi; a second fillet, 0.5 mm at the end of the released line, takes (4 - pi)/16 away.
#[test]
fn fillets_at_a_corner_and_an_end_of_a_closed_u_keep_its_ends_square() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 0], [30, 0], [30, 20]], "ids": ["l1", "l2", "l3"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "l2", "l3"]}));
    let offset = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3"], "distance": "3 mm", "side": [15, 10], "param": "wall"}));
    assert_eq!(ids(&offset["curves"]), ["l4", "l5", "l6"], "{offset}");
    run(&mut s, "sketch.line", json!({"points": ["l1.start", "l4.start"], "ids": ["c1"]}));
    run(&mut s, "sketch.line", json!({"points": ["l3.end", "l6.end"], "ids": ["c2"]}));
    let round = 4.0 - std::f64::consts::PI;
    let mut corners = 0.0;
    for (point, radius, added) in [("l4.end", 2.0, round), ("l4.start", 0.5, -round / 16.0)] {
        run(&mut s, "sketch.fillet", json!({"point": point, "radius": radius}));
        corners += added;
        for (value, d) in [("4 mm", 4.0), ("1 mm", 1.0)] {
            run(&mut s, "parameters.change", json!({"name": "wall", "expression": value}));
            for (id, x) in [("c1", 0.0), ("c2", 30.0)] {
                let (a, b) = both_ends(&s, id);
                assert!(a.dist(Vec2::new(x, 20.0)) < 1e-6 && (b.y - 20.0).abs() < 1e-6, "{point} {value}: {id} along y = 20: {a:?} {b:?}");
            }
            let (area, expected) = (profiles(&s), 40.0 * d + (30.0 - 2.0 * d) * d + corners);
            assert!(area.len() == 1 && (area[0] - expected).abs() < 1e-5, "{point} {value}: {area:?}, expected {expected}");
            assert_eq!(dof(&mut s), 0, "{point} {value}");
        }
    }
}

/// #10658: a 40 x 30 rectangle with nothing that holds its size, its offset 5 mm outward, and a
/// 2 mm fillet or chamfer on a corner of the offset. A new distance moves the offset alone, as it
/// does while the offset is whole, twice in a row. A distance d leaves a (40 + 2d) x (30 + 2d) outline less what the corner lost.
#[test]
fn a_released_offset_s_distance_leaves_the_curves_it_follows_in_place() {
    let round = 4.0 - std::f64::consts::PI;
    for (cut, size, lost) in [("sketch.fillet", "radius", round), ("sketch.chamfer.equal_distance", "distance", 2.0)] {
        let mut s = new_sketch();
        let sides = ids(&run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}))["curves"]);
        let offset = run(&mut s, "sketch.offset", json!({"curves": sides, "distance": "5 mm", "side": [-10, 10], "param": "gap"}));
        let copies = ids(&offset["curves"]);
        let drawn: Vec<_> = sides.iter().map(|id| both_ends(&s, id)).collect();
        let free = dof(&mut s);
        run(&mut s, cut, json!({"point": format!("{}.end", copies[0]), size: 2}));
        assert_eq!(dof(&mut s), free, "{cut}");
        for (value, d) in [("8 mm", 8.0), ("3 mm", 3.0)] {
            run(&mut s, "parameters.change", json!({"name": "gap", "expression": value}));
            for (id, (a, b)) in sides.iter().zip(&drawn) {
                let now = both_ends(&s, id);
                assert!(now.0.dist(*a) < 1e-9 && now.1.dist(*b) < 1e-9, "{cut} {value}: {id} moved from {a:?} {b:?} to {now:?}");
            }
            let outline = (40.0 + 2.0 * d) * (30.0 + 2.0 * d) - lost;
            let found = profiles(&s);
            assert!(found.iter().any(|a| (a - (outline - 1200.0)).abs() < 1e-5), "{cut} {value}: {found:?}, expected a ring of {}", outline - 1200.0);
            assert_eq!(dof(&mut s), free, "{cut} {value}");
        }
        // The offset still follows the rectangle: a side moved 10 mm out takes its copy along.
        run(&mut s, "sketch.move_point", json!({"point": format!("{}.start", sides[0]), "to": [-10, 0]}));
        let outer: Vec<f64> = copies.iter().flat_map(|id| [both_ends(&s, id).0.x, both_ends(&s, id).1.x]).collect();
        let inner: Vec<f64> = sides.iter().flat_map(|id| [both_ends(&s, id).0.x, both_ends(&s, id).1.x]).collect();
        let left = |xs: &[f64]| xs.iter().copied().fold(f64::INFINITY, f64::min);
        assert!((left(&inner) - left(&outer) - 3.0).abs() < 1e-6, "{cut}: {inner:?} {outer:?}");
    }
}

/// #34674: an outline with rounded corners, offset inward by more than its corner radius, has
/// sharp corners: the rounds are used up (retired roles of the offset's topology). Such an offset
/// of a smooth convex outline keeps a topology, and `release_corner_offsets` released only
/// offsets without one, so `refuse_offset_corner` refused a fillet on those corners ("is an
/// offset, and its corners follow its source curves") and Break was the only way round it. The
/// fillet now releases it like any other offset: each line stays parallel to its source at the
/// offset's distance and follows the distance parameter, and the round sits in the corner.
#[test]
fn fillet_releases_the_sharp_corner_of_a_rounded_outlines_inset() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.start", "l1.end", "l2.end", "l3.end"], "radius": "1 mm"}));
    let chain: Vec<String> = sketch(&s).curves.iter().map(|c| c.id.clone()).collect();
    // 3 mm inside a 40 × 30 mm outline with 1 mm rounds: the lines y = 3, x = 37, y = 27 and
    // x = 3, meeting at sharp corners.
    let offset = run(&mut s, "sketch.offset", json!({"curves": chain, "distance": "3 mm", "side": [20, 15]}));
    let distance = offset["param"].as_str().unwrap().to_string();
    let out = ids(&offset["curves"]);
    let sk = sketch(&s);
    assert_eq!(out.len(), 4, "{offset}");
    let topology = sk.offsets.last().and_then(|o| o.topology.as_ref()).expect("a rounded outline's offset keeps a topology");
    assert_eq!(topology.roles.iter().filter(|role| role.retired).count(), 4, "the inset uses up every round");
    let line = |s: &Session, id: &str| {
        let sk = sketch(s);
        match sk.shape(sk.curve_index(id).unwrap()).unwrap() {
            Shape::Line { a, b } => (a, b),
            other => panic!("{id}: {other:?}"),
        }
    };
    // The bottom line (y = 3) and the left one (x = 3), which meet at (3, 3).
    let find = |s: &Session, horizontal: bool, at: f64| {
        out.iter()
            .find(|id| {
                let (a, b) = line(s, id);
                if horizontal { (a.y - at).abs() < 1e-7 && (b.y - at).abs() < 1e-7 } else { (a.x - at).abs() < 1e-7 && (b.x - at).abs() < 1e-7 }
            })
            .unwrap_or_else(|| panic!("an offset line at {at}"))
            .clone()
    };
    let (bottom, left) = (find(&s, true, 3.0), find(&s, false, 3.0));

    let f = run(&mut s, "sketch.fillet", json!({"a": bottom, "b": left, "radius": "2 mm"}));
    assert_eq!(f["sketch"]["solved"], json!(true), "{f}");
    let mut released = ids(&f["offset_released"]);
    released.sort();
    let mut expected = out.clone();
    expected.sort();
    assert_eq!(released, expected, "{f}");
    let sk = sketch(&s);
    assert!(sk.offsets.is_empty(), "the offset association is released");
    let arc = sk.curve_index(&ids(&f["curves"])[0]).unwrap();
    let CurveKind::Arc { c, .. } = sk.curves[arc].kind else { panic!("a round") };
    assert!((sk.radius(arc).unwrap() - 2.0).abs() < 1e-7);
    // The round is tangent to y = 3 and x = 3 inside the corner, so its centre is at (5, 5).
    assert!(sk.point(c).unwrap().dist(Vec2::new(5.0, 5.0)) < 1e-6, "{:?}", sk.point(c));
    // The released lines follow the distance: at 4 mm they are y = 4 and x = 4.
    for d in [3.0, 4.0] {
        if d == 4.0 {
            run(&mut s, "parameters.change", json!({"name": distance, "expression": "4 mm"}));
        }
        let ((b0, b1), (l0, l1)) = (line(&s, &bottom), line(&s, &left));
        assert!((b0.y - d).abs() < 1e-7 && (b1.y - d).abs() < 1e-7, "{bottom} at {d}: {b0:?} {b1:?}");
        assert!((l0.x - d).abs() < 1e-7 && (l1.x - d).abs() < 1e-7, "{left} at {d}: {l0:?} {l1:?}");
    }
}

/// #4681: a fillet radius typed as `=name` (a leading equals sign, as in a spreadsheet) is the
/// expression after the sign, so it can follow a parameter.
#[test]
fn fillet_radius_accepts_a_leading_equals_sign() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [50, 0], [50, 30], [0, 30]], "closed": true, "ids": ["a", "b", "c", "d"]}));
    let first = run(&mut s, "sketch.fillet", json!({"point": "a.end", "radius": 4}));
    let pname = first["param"].as_str().unwrap().to_string();
    let second = run(&mut s, "sketch.fillet", json!({"point": "b.end", "radius": format!("={pname}")}));
    let sk = sketch(&s);
    let arc = ids(&second["curves"])[0].clone();
    let ai = sk.curve_index(&arc).unwrap();
    assert!((sk.radius(ai).unwrap() - 4.0).abs() < 1e-7);
    // Changing the parameter moves both fillets.
    run(&mut s, "parameters.change", json!({"name": pname, "expression": "6 mm"}));
    let sk = sketch(&s);
    let ai = sk.curve_index(&arc).unwrap();
    assert!((sk.radius(ai).unwrap() - 6.0).abs() < 1e-7);
    let plain = run(&mut s, "sketch.fillet", json!({"point": "c.end", "radius": "= 2 mm"}));
    assert!(plain["curves"].is_array());
}

/// A value typed after a formula's `=` (#4681) also works where the command puts it inside a
/// larger expression: a radius from a diameter, a coil's pitch from its height, a hole's head gap,
/// a negative distance flipped to the other side, a radius switched to a diameter, a negative
/// offset, a turned angle. Each was refused with "unexpected `=`" (or, for `parameters.change`,
/// left the parameter unflipped).
#[test]
fn a_leading_equals_sign_works_inside_the_expression_a_command_builds() {
    let length = solidcraft_doc::expr::Kind::Length;
    let input = |s: &Session, key: &str| {
        let inputs = s.doc.features.last().unwrap().kind.inputs();
        let (_, e, kind) = inputs.into_iter().find(|(k, ..)| *k == key).unwrap_or_else(|| panic!("no {key}"));
        s.doc.eval(&e, kind).unwrap()
    };
    let solids = [
        ("solid.sphere", json!({"diameter": "=20"}), "Radius", 10.0),
        ("solid.sphere", json!({"diameter": "=4 * w"}), "Radius", 4.0),
        ("solid.cone", json!({"radius": 10, "top_diameter": "=w", "height": 10}), "Top radius", 1.0),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "height": "=20", "revolutions": "=k"}), "Pitch", 5.0),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "height": "=20", "pitch": "=w"}), "Revolutions", 10.0),
        ("solid.coil", json!({"diameter": 40, "section_size": "=w", "height": 20, "pitch": 5, "height_measure": "overall"}), "Revolutions", 3.6),
    ];
    for (cmd, p, key, want) in solids {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "2 mm"}));
        run(&mut s, "parameters.add", json!({"name": "k", "expression": "4", "unit": ""}));
        run(&mut s, cmd, p.clone());
        assert!(close(input(&s, key), want), "{cmd} {p}: {key} {}", input(&s, key));
    }
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.5 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5]}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 10], "clearance": "M4", "head": "ISO 4762", "head_gap": "=w"}));

    // A negative distance flips the point and keeps following the parameter.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    run(&mut s, "sketch.point", json!({"point": [15, 0]}));
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "horizontal", "value": "=-w"}));
    assert_eq!(d["expression"], "-(-w)");
    assert!(close(sketch(&s).points[1].pos.x, -10.0));
    // Changed to a negative formula again, it flips back to the side it was drawn on.
    let changed = run(&mut s, "parameters.change", json!({"name": d["param"], "expression": "=-w"}));
    assert_eq!(changed["expression"], "-(-w)");
    assert!(close(sketch(&s).points[1].pos.x, 10.0), "{}", sketch(&s).points[1].pos.x);

    // A radius switched to a diameter keeps following its parameter.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "5 mm"}));
    let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}))["curves"])[0].clone();
    let d = run(&mut s, "sketch.dimension", json!({"entities": [c], "type": "radius", "value": "=w"}));
    let param = d["param"].as_str().unwrap();
    let cid = sketch(&s).constraints.iter().find(|c| c.param.as_deref() == Some(param)).unwrap().id.clone();
    run(&mut s, "sketch.toggle_diameter", json!({"constraint": cid}));
    assert!(close(s.doc.eval(param, length).unwrap(), 10.0));

    // A negative offset goes the other way.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "2 mm"}));
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"]);
    run(&mut s, "sketch.offset", json!({"curves": line, "distance": "=-w"}));

    // A turned angle keeps its formula and gains the turn.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "a", "expression": "30 deg"}));
    let lines = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"]);
    let d = run(&mut s, "sketch.dimension", json!({"entities": [lines[0].clone()], "type": "angle", "value": "=a"}));
    run(&mut s, "sketch.transform", json!({"entities": lines, "angle": 90, "center": [0, 0]}));
    let turned = s.doc.eval(d["param"].as_str().unwrap(), solidcraft_doc::expr::Kind::Angle).unwrap().to_degrees();
    assert!(close(turned, 120.0), "{turned}");
}

/// #5074: lines made tangent to a circle by the solver touch it within rounding noise, and the
/// noise often falls outside, so trim found no cut at the touch and deleted the whole line. Each
/// line is trimmed back to its tangent point instead: the belt shape (two lines from one point)
/// and two parallel lines.
#[test]
fn trim_cuts_a_line_at_its_tangent_point_on_a_circle() {
    // (start, end, where the trim picks: past the tangent point)
    let belt = [([30.0, 0.0], [-8.0, 12.0], [-7.0, 12.5]), ([30.0, 0.0], [-8.0, -12.0], [-7.0, -12.5])];
    let parallel = [([-20.0, 11.0], [20.0, 11.0], [-15.0, 10.0]), ([-20.0, -11.0], [20.0, -11.0], [-15.0, -10.0])];
    for (name, lines) in [("belt", belt), ("parallel", parallel)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
        for (a, b, _) in lines {
            run(&mut s, "sketch.line", json!({"points": [a, b], "connect": false, "infer": false}));
        }
        run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "c1"}));
        run(&mut s, "sketch.constraint.tangent", json!({"a": "l2", "b": "c1"}));
        for (line, (_, _, at)) in ["l1", "l2"].into_iter().zip(lines) {
            let r = run(&mut s, "sketch.trim", json!({"curve": line, "at": at}));
            assert_eq!(r["result"]["trimmed"], line, "{name}: {line} was {}", r["result"]);
            let sk = sketch(&s);
            let at = |r: &str| sk.point(sk.resolve_point(r).unwrap()).unwrap();
            // The solve may size the circle to the lines (its radius isn't dimensioned).
            let radius = sk.radius(sk.curve_index("c1").unwrap()).unwrap();
            let touches = [format!("{line}.start"), format!("{line}.end")].iter().any(|e| (at(e).len() - radius).abs() < 1e-6);
            assert!(touches, "{name}: {line} now ends at its tangent point");
        }
        assert_eq!(sketch(&s).curves.len(), 3, "{name}: the circle and both lines stay");
    }
}

/// A dog bone: a 100 x 50 rectangle with a 50 mm circle on each corner, the sides and the
/// circles' insides trimmed away. Neighbouring circles touch where a side crossed them; the arc
/// ends there are tied to each other whatever the trim order, as the drawing shows them, and not
/// to a side a later trim removes (#8612).
#[test]
fn trimmed_touching_circles_stay_joined_where_they_touch() {
    let lines = [("l4", [0.0, 10.0]), ("l4", [0.0, 40.0]), ("l2", [100.0, 10.0]), ("l2", [100.0, 40.0])];
    let rest = [("l1", [10.0, 0.0]), ("l1", [90.0, 0.0]), ("l3", [10.0, 50.0]), ("l3", [90.0, 50.0])];
    let circles = [("c1", [17.68, 17.68]), ("c2", [82.32, 17.68]), ("c3", [82.32, 32.32]), ("c4", [17.68, 32.32])];
    let sides_first: Vec<_> = lines.iter().chain(&rest).chain(&circles).collect();
    let circles_first: Vec<_> = circles.iter().chain(&lines).chain(&rest).collect();
    for (name, trims) in [("sides first", sides_first), ("circles first", circles_first)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
        for c in [[0, 0], [100, 0], [100, 50], [0, 50]] {
            run(&mut s, "sketch.circle.center", json!({"center": c, "radius": 25}));
        }
        for (curve, at) in trims {
            run(&mut s, "sketch.trim", json!({"curve": curve, "at": at}));
        }
        let sk = sketch(&s);
        let ends = solidcraft_sketch::loose_ends(&sk);
        assert!(ends.is_empty(), "{name}: loose ends {ends:?}");
        assert_eq!(profiles(&s).len(), 1, "{name}");
        // Dragging one circle's centre keeps the outline closed.
        run(&mut s, "sketch.drag", json!({"entity": "c4.center", "from": [0, 50], "to": [-3, 52]}));
        assert!(solidcraft_sketch::loose_ends(&sketch(&s)).is_empty(), "{name}: the touch point held after a drag");
    }
}

/// A point midway between an offset output and its source, inside the wall they bound.
fn inside_offset_wall(s: &Session, output: &str) -> Vec2 {
    let sk = sketch(s);
    let index = sk.curve_index(output).unwrap();
    let q = sk.exact_pieces(index)[0].point_at(0.5);
    // The source curves, not a spline's tangent handle lines (#6502) or an offset's output.
    let source: Vec<_> = (0..sk.curves.len())
        .filter(|i| *i < index && sk.curves[*i].spline_handle_of.is_none() && !sk.freeform_offsets.iter().any(|o| o.output == sk.curves[*i].id))
        .collect();
    let p = source
        .iter()
        .flat_map(|i| sk.exact_pieces(*i))
        .flat_map(|seg| (0..=2000).map(move |k| seg.point_at(k as f64 / 2000.0)))
        .min_by(|a, b| a.dist(q).total_cmp(&b.dist(q)))
        .unwrap();
    p.lerp(q, 0.5)
}

#[test]
fn freeform_offsets_trim_folds_and_round_chain_corners_into_an_extrudable_wall() {
    // A cookie-cutter outline whose notch near (4.2, 36) bends with a radius of about
    // 0.3 mm: 1.26 mm outwards its plain offset folds over itself there. The offset is
    // trimmed to the parallel boundary (open splines meeting at a corner), unlinked.
    let cookie = json!([
        [0, 0],
        [-1.6, 12.8],
        [-7.4, 23.4],
        [-4.8, 26.6],
        [-8.6, 39],
        [2.8, 41.6],
        [4.2, 36],
        [11.8, 43.2],
        [17.2, 43.2],
        [37.2, 24.6],
        [38.6, 23],
        [35.8, 16.4],
        [35.8, 0],
        [24.2, 0],
        [9.6, 0]
    ]);
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.fit_point", json!({"points": cookie, "periodic": true}));
    let source_dof = run(&mut s, "sketch.inspect", json!({}))["dof"].as_u64().unwrap();
    let (before, params) = (s.doc.to_json(), s.doc.params.len());
    let out = run(&mut s, "sketch.offset", json!({"curves": ["s1"], "distance": 1.26}));
    let curves = ids(&out["curves"]);
    assert!(!curves.is_empty(), "{out}");
    assert!(out["param"].is_string(), "the trimmed offset is driven by its distance: {out}");
    assert_eq!(out["sketch"]["dof"], source_dof, "the offset adds no freedom: {out}");
    assert_eq!(s.doc.params.len(), params + 1, "the distance parameter drives the offset");
    let sk = sketch(&s);
    assert!(sk.freeform_offsets.is_empty(), "a trimmed offset is not a linked one");
    assert_eq!(sk.freeform_chain_offsets.len(), 1, "the trimmed offset keeps its sources");
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::OffsetDistance { .. })), "the trimmed offset has a driving dimension");
    // The source and its offset bound the inner region and the wall around it.
    let areas = profiles(&s);
    assert_eq!(areas.len(), 2, "{areas:?}");
    let wall = inside_offset_wall(&s, &curves[0]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "profiles": [{"point": [wall.x, wall.y]}]}));
    let volume = body_volumes(&mut s);
    assert_eq!(volume.len(), 1);
    assert!((volume[0] - 10.0 * areas[0]).abs() < 0.01 * volume[0], "{volume:?} for a wall of {} mm²", areas[0]);

    // An outline the way drawing programs save it: cubic Bézier curves with two corners,
    // a joint kinked by a few thousandths of a degree, and a zero-length handle. Each
    // side is the parallel boundary, rounded at outer corners and trimmed at inner ones.
    let svg = r#"<svg width="60mm" height="60mm" viewBox="-15 -15 60 60"><path d="M0,0 C10,-5 20,-5 30,0 C35,10 35,20 30,30 C25.0002,40 10,40 5,35 C4,31 8,20 8,20 C0,15 -5,5 0,0 Z"/></svg>"#;
    for distance in [1.26, -1.26] {
        let mut s = new_sketch();
        run(&mut s, "sketch.insert_svg", json!({"text": svg}));
        let sources = sketch(&s).curves.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        assert_eq!(sources.len(), 5);
        // Picking every curve of the chain makes one offset, not one per curve.
        let out = run(&mut s, "sketch.offset", json!({"curves": sources, "distance": distance}));
        let curves = ids(&out["curves"]);
        let sk = sketch(&s);
        assert!(
            curves.iter().any(|c| matches!(sk.curves[sk.curve_index(c).unwrap()].kind, CurveKind::Arc { .. })),
            "an outer corner is rounded: {out}"
        );
        assert_eq!(sk.curves.len(), 5 + curves.len());
        let source: Vec<_> = (0..5).flat_map(|i| sk.exact_pieces(i)).collect();
        for c in &curves {
            for seg in sk.exact_pieces(sk.curve_index(c).unwrap()) {
                for k in 0..=8 {
                    let p = seg.point_at(k as f64 / 8.0);
                    let d = source.iter().flat_map(|s| (0..=2000).map(move |j| s.point_at(j as f64 / 2000.0).dist(p))).fold(f64::INFINITY, f64::min);
                    assert!((d - 1.26).abs() < solidcraft_sketch::OFFSET_TOLERANCE, "distance {d} at {p:?}");
                }
            }
        }
        let areas = profiles(&s);
        assert_eq!(areas.len(), 2, "{areas:?}");
        let wall = inside_offset_wall(&s, &curves[0]);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10, "profiles": [{"point": [wall.x, wall.y]}]}));
        let volume = body_volumes(&mut s);
        let ring = areas.iter().copied().fold(f64::INFINITY, f64::min).min((areas[1] - areas[0]).abs());
        assert_eq!(volume.len(), 1);
        assert!(volume[0] > 0.0 && (volume[0] - 10.0 * ring).abs() < 0.02 * volume[0], "{volume:?} against {areas:?}");
    }
}

#[test]
fn a_splines_offset_trims_the_fold_of_a_hook_at_its_end() {
    // #33927: the last two control points nearly meet, so the spline ends in a hook far
    // smaller than the offset distance. On the hook's inner side the plain offset folds there
    // and its tail runs back over the source without crossing the rest of the offset: it was
    // refused ("no interior certificate correspondence"). The offset is cut back where it stops
    // being the distance from the source, the end piece trimmed away. The last point 1 mm past
    // the third one folds nothing and builds as before. (The hook's outer side, where the offset
    // swings round the hook, is a fit of its own and not this.)
    for last in [[19.996, 0.003], [19.9, 0.01], [19.0, 0.1], [21.0, -0.1]] {
        let mut s = new_sketch();
        run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 1], [20, 0], last]}));
        let before = s.doc.to_json();
        let out = run(&mut s, "sketch.offset", json!({"curves": ["s1"], "distance": "0.5", "chain": false}));
        let curves = ids(&out["curves"]);
        assert!(!curves.is_empty(), "{last:?}: {out}");
        // The offset's distance from the spline and how far it runs are checked where the cut is
        // made (solidcore's `cad_geom::offset_ends` and the sketch's freeform offset tests); here
        // the command builds it, its distance drives it and undo takes it back.
        let curves_now = |s: &Session| curves.iter().filter(|c| sketch(s).curve_index(c).is_some()).count();
        assert_eq!(curves_now(&s), curves.len(), "{last:?}: {out}");
        let built = s.doc.to_json();
        // The distance still drives it: a rebuild at another distance trims it again.
        let param = out["param"].as_str().unwrap_or_else(|| panic!("the offset is driven by its distance: {out}"));
        run(&mut s, "parameters.change", json!({"name": param, "expression": "0.4 mm"}));
        assert_eq!(curves_now(&s), curves.len(), "{last:?}: the rebuild at 0.4 mm keeps the offset");
        assert_ne!(s.doc.to_json(), built, "{last:?}: the rebuild at 0.4 mm moves the offset");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "{last:?}");
    }
}

#[test]
fn a_hooked_splines_offset_is_cut_where_it_passes_the_other_end_too_closely() {
    // #33927 review, #36504: the hook at the first point is cut back, and the spline's last point
    // (0, -2) comes back 0.5 mm from the offset's point (0, -1.5), nearer than the distance 1.5 mm.
    // There the offset is cut into two curves.
    let mut s = new_sketch();
    let points = json!([[-14.336, -0.378], [-15, 0], [-5, 0], [0, 0], [5, 0], [9, 0], [10, -5], [6, -8], [1, -6], [1, -5], [0, -2]]);
    run(&mut s, "sketch.spline.control_point", json!({"points": points}));
    let out = run(&mut s, "sketch.offset", json!({"curves": ["s1"], "distance": "-1.5", "chain": false}));
    let made = ids(&out["curves"]);
    assert_eq!(made.len(), 2, "{out}");
    let sk = sketch(&s);
    let near = nearest(&sk, &made, &["s1"]);
    assert!((near - 1.5).abs() < solidcraft_sketch::OFFSET_TOLERANCE, "{near}");
    // The spline runs along y = 0 there, so the offset along y = -1.5. The circle of 1.5 mm about
    // (0, -2) crosses that at x = ±√(1.5² - 0.5²) = ±√2.
    let end = Vec2::new(0.0, -2.0);
    for (id, x) in made.iter().zip([-std::f64::consts::SQRT_2, std::f64::consts::SQRT_2]) {
        let pieces = sk.exact_pieces(sk.curve_index(id).unwrap());
        let ends = [pieces.first().unwrap().point_at(0.0), pieces.last().unwrap().point_at(1.0)];
        assert!(ends.iter().any(|p| p.dist(Vec2::new(x, -1.5)) < 1e-6), "{ends:?}");
        assert!(ends.iter().all(|p| p.dist(end) > 1.5 - 1e-6), "{ends:?}");
    }
}

#[test]
fn freeform_chain_offsets_take_the_straight_pieces_of_the_chain_along() {
    // Outlines mix straight pieces with free-form ones: an SVG path with `L` commands, a
    // text glyph (lines and conics). Picking one curve offsets the whole chain, lines too.
    let distance = 1.26;
    let certified = |s: &Session, curves: &[String]| {
        let sk = sketch(s);
        let offsets: Vec<usize> = curves.iter().map(|c| sk.curve_index(c).unwrap()).collect();
        let source: Vec<_> = (0..sk.curves.len()).filter(|i| !offsets.contains(i)).flat_map(|i| sk.exact_pieces(i)).collect();
        for &c in &offsets {
            for seg in sk.exact_pieces(c) {
                for k in 0..=8 {
                    let p = seg.point_at(k as f64 / 8.0);
                    let d = source.iter().flat_map(|s| (0..=2000).map(move |j| s.point_at(j as f64 / 2000.0).dist(p))).fold(f64::INFINITY, f64::min);
                    assert!((d - distance).abs() < solidcraft_sketch::OFFSET_TOLERANCE, "distance {d} at {p:?}");
                }
            }
        }
    };

    let svg = r#"<svg width="60mm" height="60mm" viewBox="-15 -15 60 60"><path d="M0,0 L30,0 C35,10 35,20 30,30 L0,30 Z"/></svg>"#;
    for d in [distance, -distance] {
        let mut s = new_sketch();
        run(&mut s, "sketch.insert_svg", json!({"text": svg}));
        let sk = sketch(&s);
        let kinds = sk.curves.iter().map(|c| matches!(c.kind, CurveKind::Line { .. })).collect::<Vec<_>>();
        assert_eq!(kinds, [true, false, true, true], "lines and one Bézier curve");
        let line = sk.curves[0].id.clone();
        let out = run(&mut s, "sketch.offset", json!({"curves": [line], "distance": d}));
        let curves = ids(&out["curves"]);
        assert!(!curves.is_empty(), "{out}");
        assert_eq!(sketch(&s).curves.len(), 4 + curves.len());
        certified(&s, &curves);
        let areas = profiles(&s);
        assert_eq!(areas.len(), 2, "{areas:?}");
        let wall = inside_offset_wall(&s, &curves[0]);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 10, "profiles": [{"point": [wall.x, wall.y]}]}));
        assert_eq!(body_volumes(&mut s).len(), 1);
    }

    // The letter D: a straight stem and conic bowls, outside and inside.
    let mut s = new_sketch();
    run(&mut s, "sketch.text", json!({"text": "D", "at": [0, 0], "height": 30}));
    let sk = sketch(&s);
    assert!(
        sk.curves.iter().any(|c| matches!(c.kind, CurveKind::Line { .. }))
            && sk.curves.iter().any(|c| sk.shape(sk.curve_index(&c.id).unwrap()).is_none())
    );
    let line = sk.curves.iter().find(|c| matches!(c.kind, CurveKind::Line { .. })).unwrap().id.clone();
    let out = run(&mut s, "sketch.offset", json!({"curves": [line], "distance": distance}));
    let curves = ids(&out["curves"]);
    assert!(!curves.is_empty(), "{out}");
    certified(&s, &curves);
}

#[test]
fn sketch_inspect_names_each_curve_of_a_free_form_loop_once() {
    // A loop is walked piece by piece, and a conic or spline as many short pieces:
    // `sketch.inspect` listed such a curve once per piece, 50 times for one Bézier (#9179).
    let svg = r#"<svg width="40mm" height="40mm" viewBox="-5 -5 40 40"><path d="M0,0 L20,0 L20,10 Q20,20 10,30 Q0,20 0,10 Z"/></svg>"#;
    let mut s = new_sketch();
    run(&mut s, "sketch.insert_svg", json!({"text": svg}));
    let drawn: std::collections::BTreeSet<String> = sketch(&s).curves.iter().map(|c| c.id.clone()).collect();
    assert_eq!(drawn.len(), 5, "three lines and two Bézier curves: {drawn:?}");
    let line = sketch(&s).curves[0].id.clone();
    let out = run(&mut s, "sketch.offset", json!({"curves": [line], "distance": 1, "side": [100, 100]}));
    let made: std::collections::BTreeSet<String> = ids(&out["curves"]).into_iter().collect();
    assert!(!made.is_empty() && made.is_disjoint(&drawn), "{out}");

    let once = |ids: &[String], what: &str| {
        let set: std::collections::BTreeSet<&String> = ids.iter().collect();
        assert_eq!(set.len(), ids.len(), "{what} names a curve twice: {ids:?}");
    };
    let si = run(&mut s, "sketch.inspect", json!({}));
    let state = s.model.state();
    let solved = state.sketch(s.active_sketch.unwrap()).unwrap();
    let profiles = si["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 2, "the outline and the wall around it: {si}");
    for (p, solved) in profiles.iter().zip(&solved.profiles) {
        let curves = ids(&p["curves"]);
        once(&curves, "a profile");
        // In the order the loop walks them, as the solved profile has them.
        assert_eq!(curves, solidcraft_sketch::distinct_curves(&solved.outer_curves));
        let holes: Vec<Vec<String>> = p["holes"].as_array().unwrap().iter().map(ids).collect();
        holes.iter().for_each(|h| once(h, "a hole"));
        let set = |v: &[String]| v.iter().cloned().collect::<std::collections::BTreeSet<_>>();
        match holes.as_slice() {
            [] => assert_eq!(set(&curves), drawn, "the outline is the drawn curves"),
            [hole] => {
                assert_eq!(set(&curves), made, "the wall's outside is the offset");
                assert_eq!(set(hole), drawn, "its hole is the outline");
            }
            _ => panic!("one hole at most: {p}"),
        }
    }

    // The lists are a profile pick as they stand (a pick refuses a curve named twice): the
    // wall extrudes from them.
    let wall = profiles.iter().find(|p| p["holes"].as_array().is_some_and(|h| !h.is_empty())).unwrap();
    let pick = json!({"type": "whole_boundaries", "profiles": [{"outer": wall["curves"], "holes": wall["holes"]}]});
    let areas = profiles.iter().map(|p| p["area_mm2"].as_f64().unwrap()).collect::<Vec<_>>();
    let ring = areas.iter().copied().fold(f64::INFINITY, f64::min).min((areas[1] - areas[0]).abs());
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "profiles": pick}));
    let volume = body_volumes(&mut s);
    assert_eq!(volume.len(), 1);
    assert!((volume[0] - 10.0 * ring).abs() < 0.02 * volume[0], "{volume:?} against {areas:?}");
}

#[test]
fn a_frame_around_a_shape_split_in_two_by_an_inner_curve_extrudes() {
    // An SVG drawing from #17613: a 96 mm square of cubic Béziers around a 60 mm square that
    // a middle curve splits into two halves. Both halves are holes of the frame and share the
    // middle curve, so the frame's pick names that curve in two holes. The pick was refused
    // ("whole-source boundary needs canonical disjoint curve identities").
    let svg = r#"<svg width="100mm" height="100mm" viewBox="0 0 100 100"><g fill="none" stroke="black">
        <path d="M2 2 C34 2 66 2 98 2"/><path d="M98 2 C98 34 98 66 98 98"/>
        <path d="M98 98 C66 98 34 98 2 98"/><path d="M2 98 C2 66 2 34 2 2"/>
        <path d="M20 20 C30 20 40 20 50 20"/><path d="M50 20 C60 20 70 20 80 20"/>
        <path d="M80 20 C80 40 80 60 80 80"/><path d="M80 80 C70 80 60 80 50 80"/>
        <path d="M50 80 C40 80 30 80 20 80"/><path d="M20 80 C20 60 20 40 20 20"/>
        <path d="M50 20 C50 40 50 60 50 80"/></g></svg>"#;
    let mut s = new_sketch();
    run(&mut s, "sketch.insert_svg", json!({"text": svg}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    let profiles = si["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 3, "the frame and the two halves: {si}");
    let frame = profiles.iter().position(|p| p["holes"].as_array().is_some_and(|h| !h.is_empty())).unwrap();
    let holes: Vec<Vec<String>> = profiles[frame]["holes"].as_array().unwrap().iter().map(ids).collect();
    assert_eq!(holes.len(), 2, "{si}");
    assert!(holes[0].iter().any(|c| holes[1].contains(c)), "the halves share the middle curve: {holes:?}");
    run(&mut s, "sketch.finish", json!({}));
    // As the Extrude dialog sends a click on the frame.
    run(&mut s, "solid.extrude", json!({"distance": 10, "profiles": [frame], "exact_regions": true}));
    let volume = body_volumes(&mut s);
    let want = 10.0 * (96.0 * 96.0 - 60.0 * 60.0);
    assert_eq!(volume.len(), 1, "{volume:?}");
    assert!((volume[0] - want).abs() < 1e-6 * want, "{volume:?} against {want}");
}

/// The arc's counter-clockwise sweep from its stored start to its end, degrees, from `sketch.inspect`.
fn arc_sweep_deg(si: &Value, id: &str) -> f64 {
    let c = si["curves"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap();
    let at = |k: &str| Vec2::new(c[k][0].as_f64().unwrap(), c[k][1].as_f64().unwrap());
    let (centre, a, b) = (at("center_at"), at("start_at"), at("end_at"));
    ((b - centre).angle() - (a - centre).angle()).rem_euclid(std::f64::consts::TAU).to_degrees()
}

#[test]
fn a_fillet_stays_a_quarter_arc_when_its_corner_is_pinned_or_dragged_to_the_other_side() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [40, 10], [40, 30]]}));
    let f = run(&mut s, "sketch.fillet", json!({"point": "l1.end", "radius": 5}));
    let arc = ids(&f["curves"])[0].clone();
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1"}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l2"}));
    let curve = |si: &Value, id: &str| si["curves"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap().clone();
    // Pin the vertical line's far end below the horizontal line: the corner mirrors, and the
    // fillet is the quarter arc inside the mirrored corner (its lines leave it, none cuts
    // through it).
    run(&mut s, "sketch.point", json!({"point": [40, -20], "id": "q"}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "q"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l2.end", "b": "q"}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert!((arc_sweep_deg(&si, &arc) - 90.0).abs() < 1e-6, "{}", arc_sweep_deg(&si, &arc));
    assert_eq!(curve(&si, &arc)["center_at"], json!([35.0, 5.0]), "{}", curve(&si, &arc));
    assert_eq!(curve(&si, "l2")["start_at"], json!([40.0, 5.0]), "{}", curve(&si, "l2"));
    // Dragging the horizontal line's far end through the corner would push the line through its
    // fillet: the drag stops at the arc.
    let d = run(&mut s, "sketch.drag", json!({"entity": "l1.start", "from": [10, 10], "to": [70, 10]}));
    assert!(d["reached"].as_f64().unwrap() < 0.5, "{d}");
    let si = run(&mut s, "sketch.inspect", json!({}));
    let l1 = curve(&si, "l1");
    assert!(l1["start_at"][0].as_f64().unwrap() <= 35.0 + 1e-6, "{l1}");
    assert!((arc_sweep_deg(&si, &arc) - 90.0).abs() < 1e-6, "{}", arc_sweep_deg(&si, &arc));
    assert_eq!(curve(&si, &arc)["center_at"], json!([35.0, 5.0]), "{}", curve(&si, &arc));
    // Pinned on the far side instead, the corner mirrors again and the fillet follows.
    run(&mut s, "sketch.point", json!({"point": [70, 10], "id": "r"}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "r"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": "r"}));
    let si = run(&mut s, "sketch.inspect", json!({}));
    assert!((arc_sweep_deg(&si, &arc) - 90.0).abs() < 1e-6, "{}", arc_sweep_deg(&si, &arc));
    assert_eq!(curve(&si, &arc)["center_at"], json!([45.0, 5.0]), "{}", curve(&si, &arc));
    assert_eq!(curve(&si, "l1")["end_at"], json!([45.0, 10.0]), "{}", curve(&si, "l1"));
    assert_eq!(curve(&si, "l2")["start_at"], json!([40.0, 5.0]), "{}", curve(&si, "l2"));
}

// ---------------------------------------------------------------------------------------------
// `sketch.extend` with two curves (#4750): each grows to where the two meet, and they are joined.

fn coincident_count(sk: &solidcraft_sketch::Sketch) -> usize {
    sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Coincident { .. })).count()
}

fn point_at(sk: &solidcraft_sketch::Sketch, id: &str) -> Vec2 {
    sk.point(sk.resolve_point(id).expect("a point")).expect("its position")
}

/// The distance an offset runs at: the nearest its curves come to the line that closes the
/// chain, which the offset of that line runs one distance away from.
fn offset_gap(s: &Session, offset: &[String], line: &str) -> f64 {
    let sk = sketch(s);
    let source = sk.curve_index(line).expect("the source line");
    let ends = sk.curves[source].kind.point_ids();
    let (a, b) = (sk.point(ends[0]).expect("its start"), sk.point(ends[1]).expect("its end"));
    let along = b - a;
    offset
        .iter()
        .filter_map(|id| sk.curve_index(id))
        .flat_map(|index| sk.curves[index].kind.point_ids())
        .filter_map(|point| sk.point(point))
        .map(|at| {
            let t = ((at - a).dot(along) / along.len2()).clamp(0.0, 1.0);
            at.dist(a + along * t)
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn extend_two_lines_meet_in_an_open_l_and_close_into_one_profile() {
    // A runs right along y=0 and stops at (8,0); B comes down x=12 from (12,6) to (12,2). Their
    // lines meet at (12,0): A grows 4 (8 to 12), B grows 2 (2 to 0). One Coincident joins them.
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[8,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points":[[12,6],[12,2]],"connect":false,"infer":false}))["curves"])[0].clone();
    let before = sketch(&s);
    let (curves, points, coincident) = (before.curves.len(), before.points.len(), coincident_count(&before));

    let out = run(&mut s, "sketch.extend", json!({"curves": [a, b]}));

    let sk = sketch(&s);
    assert_eq!((sk.curves.len(), sk.points.len()), (curves, points), "no curve or point is added");
    assert_eq!(coincident_count(&sk), coincident + 1, "one Coincident joins the two ends");
    assert!(point_at(&sk, &format!("{a}.end")).dist(Vec2::new(12.0, 0.0)) < 1e-6, "{a} ends at the meeting point");
    assert!(point_at(&sk, &format!("{b}.end")).dist(Vec2::new(12.0, 0.0)) < 1e-6, "{b} ends at the meeting point");
    let meet = out["moved"].as_str().expect("the meeting point id");
    assert!(point_at(&sk, meet).dist(Vec2::new(12.0, 0.0)) < 1e-6, "{meet}");

    // A closing line (12,6) to (0,0) makes the L a triangle of area 12 * 6 / 2 = 36.
    run(&mut s, "sketch.line", json!({"points":[[12,6],[0,0]],"closed":false}));
    assert!(profiles(&s).iter().any(|area| (area - 36.0).abs() < 1e-6), "{:?}", profiles(&s));
}

#[test]
fn extend_a_line_and_an_arc_meet_at_the_point_both_reach() {
    // Arc: centre (0,0), radius 5, from (0,5) round to (-5,0). Line: x=-3 from (-3,-1) to (-3,-2).
    // They meet at (-3,-4), a 3-4-5 point: the arc grows from (-5,0) through 53.13 degrees
    // (atan2(-4,-3) is 233.13 degrees), and the line grows 2 (from (-3,-2) to (-3,-4)).
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[0,5],"end":[-5,0],"connect":false}))["curves"])[0].clone();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[-3,-1],[-3,-2]],"connect":false,"infer":false}))["curves"])[0].clone();

    run(&mut s, "sketch.extend", json!({"curves": [arc, line], "at": [[-5, 0], [-3, -2]]}));

    let sk = sketch(&s);
    assert!(point_at(&sk, &format!("{arc}.end")).dist(Vec2::new(-3.0, -4.0)) < 1e-6, "the arc reaches the meeting point");
    assert!(point_at(&sk, &format!("{line}.end")).dist(Vec2::new(-3.0, -4.0)) < 1e-6, "the line reaches it");
    assert_eq!(coincident_count(&sk), 1, "one Coincident joins them");
    let ci = sk.curve_index(&arc).expect("the arc");
    assert!(sk.shape(ci).is_some_and(|sh| sh.dist(Vec2::new(-3.0, -4.0)) < 1e-6), "the arc stays on its circle");
}

#[test]
fn extend_two_lines_grows_only_the_one_that_does_not_reach() {
    // A already ends at (12,0), where B meets it: only B grows (2 to 0), and A keeps its end.
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[12,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points":[[12,6],[12,2]],"connect":false,"infer":false}))["curves"])[0].clone();
    let before = sketch(&s);
    let a_end = before.resolve_point(&format!("{a}.end")).expect("a's end");

    run(&mut s, "sketch.extend", json!({"curves": [a, b]}));

    let sk = sketch(&s);
    assert_eq!(sk.resolve_point(&format!("{a}.end")), Some(a_end), "the line that already reaches keeps its end");
    assert!(point_at(&sk, &format!("{b}.end")).dist(Vec2::new(12.0, 0.0)) < 1e-6, "only {b} grows");
    assert_eq!(sk.points.len(), before.points.len(), "its end joins the point that is there");
    assert_eq!(coincident_count(&sk), coincident_count(&before) + 1);
}

#[test]
fn extend_two_lines_moves_an_end_shared_with_other_geometry() {
    // B's end (12,2) is shared with C (to (14,2)). Nothing else holds that point, so B itself
    // lengthens to where it meets A, (12,0), and C's start comes along (#25534).
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[8,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let bc = ids(&run(&mut s, "sketch.line", json!({"points":[[12,6],[12,2],[14,2]],"connect":false,"infer":false}))["curves"]);
    let b = bc[0].clone();
    let c = bc[1].clone();
    let before = sketch(&s);
    let (curves, points) = (before.curves.len(), before.points.len());

    run(&mut s, "sketch.extend", json!({"curves": [a, b]}));

    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), curves, "the shared end moves, so no new line is added");
    assert_eq!(sk.points.len(), points, "the end joins the point that is there");
    assert!(point_at(&sk, &format!("{b}.end")).dist(Vec2::new(12.0, 0.0)) < 1e-6, "B reaches the meeting point");
    assert!(point_at(&sk, &format!("{a}.end")).dist(Vec2::new(12.0, 0.0)) < 1e-6, "A reaches it");
    assert!(point_at(&sk, &format!("{c}.start")).dist(Vec2::new(12.0, 0.0)) < 1e-6, "C's start is the same point and moves with B");
}

#[test]
fn extend_two_curves_refuses_what_cannot_meet_and_changes_nothing() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[8,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points":[[12,6],[12,2]],"connect":false,"infer":false}))["curves"])[0].clone();
    let p = ids(&run(&mut s, "sketch.line", json!({"points":[[0,5],[8,5]],"connect":false,"infer":false}))["curves"])[0].clone();
    let before = serde_json::to_value(sketch(&s)).unwrap();
    let cases = [
        (json!({"curves": [a, p]}), "parallel"),
        (json!({"curves": [a, a]}), "twice"),
        (json!({"curves": [a, "l99"]}), "unknown curve"),
        (json!({"curve": a, "at": [8, 0], "curves": [a, b]}), "not both"),
        (json!({"curves": [a]}), "exactly two"),
        (json!({"curves": [a, b], "at": [[0, 0], [12, 6]]}), "shorten"),
        (json!({"curves": [a, b], "at": [8, 0]}), "one point per curve"),
    ];
    for (params, expected) in cases {
        let e = s.execute("sketch.extend", &params).unwrap_err().to_string();
        assert!(e.contains(expected), "{params}: {e}");
    }
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before, "a refused extension changes nothing");
}

#[test]
fn extend_two_curves_is_one_undo_step() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[8,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points":[[12,6],[12,2]],"connect":false,"infer":false}))["curves"])[0].clone();
    let before = serde_json::to_value(sketch(&s)).unwrap();

    run(&mut s, "sketch.extend", json!({"curves": [a, b]}));
    assert_ne!(serde_json::to_value(sketch(&s)).unwrap(), before);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before, "one undo restores the sketch");
}

#[test]
fn extend_two_curves_meeting_at_the_origin_returns_the_joined_end() {
    // A runs right along y=0 from (-8,0) to (-4,0); B comes down x=0 from (0,4) to (0,2). They meet
    // at the origin. `moved` is the joined end (one of their ends), not whichever point sits there.
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points":[[-8,0],[-4,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points":[[0,4],[0,2]],"connect":false,"infer":false}))["curves"])[0].clone();

    let out = run(&mut s, "sketch.extend", json!({"curves": [a, b]}));

    let sk = sketch(&s);
    let moved = out["moved"].as_str().expect("the joined end's id");
    assert_ne!(moved, "origin", "the joined end is not the origin point");
    let joined = sk.point_index(moved).expect("the returned point");
    assert!([format!("{a}.end"), format!("{b}.end")].iter().any(|r| sk.resolve_point(r) == Some(joined)), "{moved} is an end of {a} or {b}");
    assert!(point_at(&sk, moved).dist(Vec2::new(0.0, 0.0)) < 1e-6);
}

#[test]
fn extend_two_arcs_meet_at_the_one_point_both_reach() {
    // Arc 1: centre (0,0), radius 5, from (5,0) to (0,5). Arc 2: centre (6,0), radius 5, from (11,0)
    // to (6,5). The circles cross at (3,4) and (3,-4). From (3,4) arc 1 would run back past its own
    // far end, so only (3,-4) is reached: arc 1 grows clockwise from (5,0) by 53.13 degrees (its
    // circle angle goes from 0 to -53.13), arc 2 grows clockwise from (11,0) by 126.87 degrees.
    let mut s = new_sketch();
    let a1 = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[5,0],"end":[0,5],"connect":false}))["curves"])[0].clone();
    let a2 = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[6,0],"start":[11,0],"end":[6,5],"connect":false}))["curves"])[0].clone();

    run(&mut s, "sketch.extend", json!({"curves": [a1, a2]}));

    let sk = sketch(&s);
    assert!(point_at(&sk, &format!("{a1}.start")).dist(Vec2::new(3.0, -4.0)) < 1e-6, "arc 1 reaches (3,-4)");
    assert!(point_at(&sk, &format!("{a2}.start")).dist(Vec2::new(3.0, -4.0)) < 1e-6, "arc 2 reaches (3,-4)");
    assert_eq!(coincident_count(&sk), 1, "one Coincident joins them");
    let ci = sk.curve_index(&a1).expect("arc 1");
    assert!(sk.shape(ci).is_some_and(|sh| sh.dist(Vec2::new(3.0, -4.0)) < 1e-6), "arc 1 stays on its circle");
}

#[test]
fn extend_two_arcs_take_the_meeting_point_with_the_least_growth() {
    // Arc 1: centre (0,0), radius 5, angles -30 to 20. Arc 2: centre (6,0), radius 5, angles 150 to
    // 210. Both crossings (3,4) and (3,-4) are reachable. At (3,4) arc 1 grows its end 20 -> 53.13
    // (33.13 degrees) and arc 2 its start 150 -> 126.87 (23.13): 56.26 in all. At (3,-4) arc 1 grows
    // its start -30 -> -53.13 (23.13) and arc 2 its end 210 -> 233.13 (23.13): 46.26. (3,-4) wins.
    let mut s = new_sketch();
    let a1 = ids(
        &run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[4.330127,-2.5],"end":[4.698463,1.710101],"connect":false}))["curves"]
    )[0]
    .clone();
    let a2 =
        ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[6,0],"start":[1.669873,2.5],"end":[1.669873,-2.5],"connect":false}))["curves"])
            [0]
        .clone();
    let a1_end = point_at(&sketch(&s), &format!("{a1}.end"));

    run(&mut s, "sketch.extend", json!({"curves": [a1, a2]}));

    let sk = sketch(&s);
    assert!(point_at(&sk, &format!("{a1}.start")).dist(Vec2::new(3.0, -4.0)) < 1e-5, "arc 1 grows its start to (3,-4)");
    assert!(point_at(&sk, &format!("{a2}.end")).dist(Vec2::new(3.0, -4.0)) < 1e-5, "arc 2 grows its end to (3,-4)");
    assert!(point_at(&sk, &format!("{a1}.end")).dist(a1_end) < 1e-9, "arc 1's other end stays");
    assert_eq!(coincident_count(&sk), 1, "one Coincident joins them");
}

#[test]
fn extend_two_arcs_with_two_equal_meeting_points_is_refused() {
    // Both arcs are symmetric about the x-axis: arc 1 from (4.330127,-2.5) to (4.330127,2.5) (circle
    // angles -30 to 30), arc 2 centre (6,0) from (1.669873,2.5) to (1.669873,-2.5) (angles 150 to 210).
    // Their circles cross at (3,4) and (3,-4), and each point takes 23.13 degrees from each arc: the
    // same growth both ways, so there is no reason to choose, and the extension is refused.
    let mut s = new_sketch();
    let a1 =
        ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[4.330127,-2.5],"end":[4.330127,2.5],"connect":false}))["curves"])
            [0]
        .clone();
    let a2 =
        ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[6,0],"start":[1.669873,2.5],"end":[1.669873,-2.5],"connect":false}))["curves"])
            [0]
        .clone();
    let before = serde_json::to_value(sketch(&s)).unwrap();

    let e = s.execute("sketch.extend", &json!({"curves": [a1, a2]})).unwrap_err().to_string();

    assert!(e.contains("same growth"), "{e}");
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before, "a refused extension changes nothing");
}

#[test]
fn extend_a_held_arc_end_adds_a_new_arc_and_the_line_joins_it() {
    // The arc's end (-5,0) carries a line running down from it, so the arc does not move: its growth
    // is a new arc from (-5,0), 53.13 degrees round the circle, to (-3,-4). The line x=-3 grows to
    // (-3,-4) and joins that new arc's end with one Coincident.
    let mut s = new_sketch();
    let arc = ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[0,5],"end":[-5,0],"connect":false}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points":[[-5,0],[-5,-3]],"connect":true,"infer":false}));
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[-3,-1],[-3,-2]],"connect":false,"infer":false}))["curves"])[0].clone();
    let before = sketch(&s);
    let (curves, coincident) = (before.curves.len(), coincident_count(&before));

    run(&mut s, "sketch.extend", json!({"curves": [arc, line], "at": [[-5, 0], [-3, -2]]}));

    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), curves + 1, "the held end gets a new arc");
    assert!(point_at(&sk, &format!("{arc}.end")).dist(Vec2::new(-5.0, 0.0)) < 1e-9, "the held arc end does not move");
    assert!(point_at(&sk, &format!("{line}.end")).dist(Vec2::new(-3.0, -4.0)) < 1e-6, "the line reaches the meeting point");
    assert_eq!(coincident_count(&sk), coincident + 1, "one Coincident joins the line to the new arc");
    let new = sk.curves.len() - 1;
    assert!(matches!(sk.curves[new].kind, CurveKind::Arc { .. }), "the extension is an arc");
    assert!(sk.shape(new).is_some_and(|sh| sh.dist(Vec2::new(-3.0, -4.0)) < 1e-6), "the new arc ends on the meeting point");
}

#[test]
fn extend_two_curves_refuses_a_spline_and_an_infinite_line() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[8,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let spline = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points":[[12,-6],[14,-2],[16,0]],"connect":false}))["curves"])[0].clone();
    let line = ids(&run(&mut s, "sketch.line", json!({"points":[[0,5],[8,5]],"connect":false,"infer":false}))["curves"])[0].clone();
    run(&mut s, "sketch.infinite", json!({"curves": [line]}));
    let before = serde_json::to_value(sketch(&s)).unwrap();

    let e = s.execute("sketch.extend", &json!({"curves": [a, spline]})).unwrap_err().to_string();
    assert!(e.contains("only lines and arcs"), "{e}");
    let e = s.execute("sketch.extend", &json!({"curves": [a, line]})).unwrap_err().to_string();
    assert!(e.contains("infinite"), "{e}");
    assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), before, "refused curves change nothing");
}

#[test]
fn extend_two_collinear_lines_are_refused_as_collinear() {
    // Two lines on y=0 with a gap between them: they lie on one line and never meet at a point.
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points":[[0,0],[8,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let c = ids(&run(&mut s, "sketch.line", json!({"points":[[12,0],[16,0]],"connect":false,"infer":false}))["curves"])[0].clone();
    let e = s.execute("sketch.extend", &json!({"curves": [a, c]})).unwrap_err().to_string();
    assert!(e.contains("collinear"), "{e}");
}

/// Refs #6604: a closed sketch can mirror about the origin Y axis.
#[test]
fn mirror_closed_rectangle_about_origin_y_preserves_both_profiles() {
    let mut s = new_sketch();
    let rectangle = run(&mut s, "sketch.line", json!({"points": [[5, 0], [10, 0], [10, 10], [5, 10]], "closed": true}));
    let curves = ids(&rectangle["curves"]);
    let mirrored = run(&mut s, "sketch.mirror", json!({"entities": curves, "line": {"axis": "Y"}}));
    assert_eq!(ids(&mirrored["curves"]).len(), 4);
    // Reflection preserves each 5 mm by 10 mm rectangle's area. The two
    // profiles must remain separate on opposite sides of the origin axis.
    let areas = profiles(&s);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!(areas.iter().all(|area| close(*area, 50.0)), "{areas:?}");
    let sk = sketch(&s);
    for id in ids(&mirrored["curves"]) {
        for end in ["start", "end"] {
            let point = sk.point(sk.resolve_point(&format!("{id}.{end}")).unwrap()).unwrap();
            assert!(close(point.x, -5.0) || close(point.x, -10.0), "{point:?}");
            assert!(close(point.y, 0.0) || close(point.y, 10.0), "{point:?}");
        }
    }
}

#[test]
fn mirror_origin_axes_keep_symmetry_and_fully_constrained_sources_driving_copies() {
    for axis in ["x", "y"] {
        let mut s = new_sketch();
        run(&mut s, "parameters.add", json!({"name":"width","expression":"10 mm"}));
        run(&mut s, "sketch.line", json!({"points":[["width","3 mm"],["width + 5 mm","8 mm"]],"ids":["source"]}));
        let before = run(&mut s, "sketch.inspect", json!({}))["dof"].clone();
        assert_eq!(before, 0);
        let out = run(&mut s, "sketch.mirror", json!({"entities":["source"],"line":axis}));
        assert_eq!(out["sketch"]["dof"], before);
        let copy = out["curves"][0].as_str().unwrap();
        for width in [10, 20] {
            if width == 20 {
                run(&mut s, "parameters.change", json!({"name":"width","expression":"20 mm"}));
            }
            let sk = sketch(&s);
            let l = sk.sketch_axis_curve(axis).unwrap();
            assert!(sk.is_linked_curve(l) && sk.curves[l].construction);
            assert_eq!(sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Symmetric { l: line, .. } if line == l)).count(), 2);
            for (source_end, copy_end, x, y) in [("start", "end", width, 3), ("end", "start", width + 5, 8)] {
                let source = sk.point(sk.resolve_point(&format!("source.{source_end}")).unwrap()).unwrap();
                assert!(source.dist(Vec2::new(x as f64, y as f64)) < 1e-6);
                let expected = if axis == "y" { Vec2::new(-source.x, source.y) } else { Vec2::new(source.x, -source.y) };
                let actual = sk.point(sk.resolve_point(&format!("{copy}.{copy_end}")).unwrap()).unwrap();
                assert!(actual.dist(expected) < 1e-6, "{axis}: {actual:?} != {expected:?}");
            }
            assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], before);
        }
    }
}

/// The minor radius of ellipse `id`.
fn minor_radius(s: &Session, id: &str) -> f64 {
    let sk = sketch(s);
    match sk.curves[sk.curve_index(id).unwrap()].kind {
        CurveKind::Ellipse { r, .. } => r,
        ref other => panic!("{id} is not an ellipse: {other:?}"),
    }
}

/// #24228: a mirrored ellipse keeps the minor radius of its source. Mirror tied only the centre and
/// the major-axis end, so the copy's minor radius stayed where it was drawn, a free value.
#[test]
fn a_mirrored_ellipse_follows_the_minor_radius_of_its_source() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "minor", "expression": "4 mm"}));
    run(&mut s, "sketch.ellipse", json!({"center": [20, 10], "major": [30, 10], "minor_radius": "minor", "axes": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 40]], "ids": ["ax"], "construction": true}));
    let before = run(&mut s, "sketch.inspect", json!({}))["dof"].clone();
    let out = run(&mut s, "sketch.mirror", json!({"entities": ["e1"], "line": "ax"}));
    assert_eq!(out["sketch"]["dof"], before, "the copy adds nothing free");
    let copy = out["curves"][0].as_str().unwrap().to_string();
    let sk = sketch(&s);
    let equal = sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Equal { a, b } if sk.curves[a].id == "e1" && sk.curves[b].id == copy));
    assert!(equal, "the copy is equal to its source: {:?}", sk.constraints);
    run(&mut s, "parameters.change", json!({"name": "minor", "expression": "6 mm"}));
    assert!((minor_radius(&s, "e1") - 6.0).abs() < 1e-6);
    assert!((minor_radius(&s, &copy) - 6.0).abs() < 1e-6, "the copy follows: {}", minor_radius(&s, &copy));
    let sk = sketch(&s);
    let centre = |id: &str| sk.point(sk.resolve_point(&format!("{id}.center")).unwrap()).unwrap();
    assert!(centre(&copy).dist(Vec2::new(-20.0, 10.0)) < 1e-6, "still mirrored: {:?}", centre(&copy));
}

/// #15341: curves mirrored one after another with `join` meet on the other side as they do on this
/// one, nothing is drawn twice, and nothing new is free.
#[test]
fn curves_mirrored_one_after_another_join_up_on_the_other_side() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 40]], "ids": ["ax"], "construction": true}));
    let mut corners = Vec::new();
    for ends in [[[0, 10], [20, 10]], [[20, 10], [20, 0]], [[20, 0], [0, 0]]] {
        let line = run(&mut s, "sketch.line", json!({"points": ends}))["curves"].clone();
        let dof = run(&mut s, "sketch.inspect", json!({}))["dof"].clone();
        let out = run(&mut s, "sketch.mirror", json!({"entities": line, "line": "ax", "join": true}));
        assert_eq!(out["curves"].as_array().unwrap().len(), 1, "{out}");
        // The first line's start is held on the mirror line from now on, so that may leave less.
        assert!(out["sketch"]["dof"].as_u64() <= dof.as_u64(), "the copy adds nothing free: {dof}, {out}");
        corners.push(out["curves"][0].as_str().unwrap().to_string());
    }
    let sk = sketch(&s);
    let ends = |id: &str| [".start", ".end"].map(|end| sk.resolve_point(&format!("{id}{end}")).unwrap());
    // A copy runs the other way round, so its start mirrors its source's end.
    assert_eq!(ends(&corners[0])[0], ends(&corners[1])[1], "the first two copies share their corner");
    assert_eq!(ends(&corners[1])[0], ends(&corners[2])[1], "so do the next two");
    // A circle on the line, and a line across it, are their own mirror images.
    let count = sk.curves.len();
    let circle = run(&mut s, "sketch.circle.center", json!({"center": [0, 30], "radius": 5}))["curves"][0].clone();
    run(&mut s, "sketch.line", json!({"points": [[-20, 30], [20, 30]], "ids": ["across"], "connect": false}));
    let out = run(&mut s, "sketch.mirror", json!({"entities": [circle, "across"], "line": "ax", "join": true}));
    assert_eq!(out["curves"], json!([]), "{out}");
    assert_eq!(sketch(&s).curves.len(), count + 2);
    // They are held as they were seen: the circle's middle on the line, the line's ends as a pair,
    // so a line drawn on from one end has its copy start at the other.
    let end_to_end = run(&mut s, "sketch.line", json!({"points": ["across.end", [20, 40]]}))["curves"].clone();
    let up = run(&mut s, "sketch.mirror", json!({"entities": end_to_end, "line": "ax", "join": true}))["curves"][0].as_str().unwrap().to_string();
    let sk = sketch(&s);
    assert_eq!(sk.resolve_point(&format!("{up}.end")), sk.resolve_point("across.start"), "the copy starts at the line's other end");
    let on_line = |x: &solidcraft_sketch::Constraint| matches!(x.kind, ConstraintKind::PointOnCurve { p, .. } if Some(p) == sk.resolve_point(&format!("{}.center", circle.as_str().unwrap())));
    assert!(sk.constraints.iter().any(on_line), "the circle's middle is held on the line");
    let report = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(report["redundant"].as_array().map_or(0, Vec::len), 0, "{report}");
    // Mirror itself still copies whatever it is given.
    assert_eq!(run(&mut s, "sketch.mirror", json!({"entities": [circle], "line": "ax"}))["curves"].as_array().unwrap().len(), 1);
}

/// #15341: with `join`, a curve of any kind that is its own mirror image is not drawn twice, one
/// that isn't is copied, and a curve copied once isn't copied again.
#[test]
fn a_joined_mirror_draws_no_curve_twice_whatever_its_kind() {
    for (what, command, own, beside) in [
        (
            "conic",
            "sketch.conic",
            json!({"start": [-10, 0], "end": [10, 0], "apex": [0, 10], "rho": 0.5}),
            json!({"start": [-10, 0], "end": [10, 0], "apex": [1, 10], "rho": 0.5}),
        ),
        (
            "fit spline",
            "sketch.spline.fit_point",
            json!({"points": [[-10, 0], [-4, 6], [4, 6], [10, 0]]}),
            json!({"points": [[-10, 0], [-4, 6], [4, 7], [10, 0]]}),
        ),
        (
            "control spline",
            "sketch.spline.control_point",
            json!({"points": [[-10, 0], [-4, 6], [4, 6], [10, 0]]}),
            json!({"points": [[-10, 0], [-4, 6], [4, 7], [10, 0]]}),
        ),
        (
            "ellipse",
            "sketch.ellipse",
            json!({"center": [0, 0], "major": [20, 0], "minor_radius": 5}),
            json!({"center": [1, 0], "major": [20, 0], "minor_radius": 5}),
        ),
    ] {
        for (params, copies) in [(own, 0), (beside, 1)] {
            let mut s = new_sketch();
            run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 40]], "ids": ["ax"], "construction": true}));
            let made = run(&mut s, command, params)["created"]["curves"][0].clone();
            for copies in [copies, 0] {
                let out = run(&mut s, "sketch.mirror", json!({"entities": [made], "line": "ax", "join": true}));
                assert_eq!(out["curves"].as_array().unwrap().len(), copies, "{what}: {out}");
            }
        }
    }
}

/// #15341: a rectangle drawn across the mirror line is tied to itself with nothing redundant, and
/// what is drawn on from one of its corners is copied to the corner opposite.
#[test]
fn a_joined_mirror_ties_a_rectangle_across_the_line_without_redundancy() {
    let mut s = new_sketch();
    let sides = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-15, 0], "p1": [15, 10]}))["created"]["curves"].clone();
    let before = run(&mut s, "sketch.inspect", json!({}))["dof"].as_u64().unwrap();
    let out = run(&mut s, "sketch.mirror", json!({"entities": sides, "line": "y", "join": true}));
    assert_eq!(out["curves"], json!([]), "{out}");
    let after = run(&mut s, "sketch.inspect", json!({}));
    assert_eq!(after["dof"].as_u64().unwrap() + 1, before, "it can no longer slide sideways: {after}");
    assert_eq!(after["redundant"].as_array().map_or(0, Vec::len), 0, "{after}");
    let points = sketch(&s).points.len();
    // The pair of corners whose tie would be redundant is used all the same.
    for corner in [[15, 0], [15, 10]] {
        let leg = run(&mut s, "sketch.line", json!({"points": [corner, [25, 5]]}))["curves"].clone();
        run(&mut s, "sketch.mirror", json!({"entities": leg, "line": "y", "join": true}));
    }
    assert_eq!(sketch(&s).points.len(), points + 2, "one new corner on either side");
}

/// #15341: a point tied to its copy keeps it when it is put on the mirror line later.
#[test]
fn a_joined_mirror_keeps_the_copy_of_a_point_moved_onto_the_line() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 40]], "ids": ["ax"], "construction": true}));
    run(&mut s, "sketch.line", json!({"points": [[5, 0], [20, 0]], "ids": ["a"], "infer": false}));
    let first = run(&mut s, "sketch.mirror", json!({"entities": ["a"], "line": "ax", "join": true}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.constraint.coincident", json!({"a": "a.start", "b": "ax"}));
    run(&mut s, "sketch.line", json!({"points": ["a.start", [20, 20]], "ids": ["b"]}));
    let second = run(&mut s, "sketch.mirror", json!({"entities": ["b"], "line": "ax", "join": true}))["curves"][0].as_str().unwrap().to_string();
    let sk = sketch(&s);
    assert_eq!(sk.resolve_point(&format!("{second}.end")), sk.resolve_point(&format!("{first}.end")), "both copies start at one point");
}

#[test]
fn dragging_a_mirrored_conic_reshapes_both_sides_alike() {
    let mut s = new_sketch();
    run(&mut s, "sketch.conic", json!({"start": [10, 0], "apex": [20, 20], "end": [30, 0], "rho": 0.5, "connect": false}));
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 40]], "ids": ["ax"], "construction": true}));
    let source = sketch(&s).curves[0].id.clone();
    let copy = run(&mut s, "sketch.mirror", json!({"entities": [source.clone()], "line": "ax"}))["curves"][0].as_str().unwrap().to_string();
    let rho = |s: &Session, id: &str| match sketch(s).curves[sketch(s).curve_index(id).unwrap()].kind {
        CurveKind::Conic { rho, .. } => rho,
        _ => panic!("{id} is not a conic"),
    };
    // At x = 20 the curve's middle is at height 20 * rho.
    for (grabbed, x, to) in [(&source, 20.0, 14.0), (&copy, -20.0, 6.0)] {
        let from = 20.0 * rho(&s, grabbed);
        run(&mut s, "sketch.drag", json!({"entity": grabbed, "from": [x, from], "to": [x, to]}));
        assert!((rho(&s, grabbed) - to / 20.0).abs() < 1e-6, "{grabbed}: {}", rho(&s, grabbed));
        assert!((rho(&s, &source) - rho(&s, &copy)).abs() < 1e-9, "mirrored: {} {}", rho(&s, &source), rho(&s, &copy));
    }
}

/// The copy of a conic that is fixed or projected keeps its shape too: a drag moves neither.
#[test]
fn dragging_the_copy_of_a_locked_conic_reshapes_neither() {
    let conic = json!({"start": [10, 0], "apex": [20, 20], "end": [30, 0], "rho": 0.5, "connect": false});
    let mut fixed = new_sketch();
    run(&mut fixed, "sketch.conic", conic.clone());
    let source = sketch(&fixed).curves[0].id.clone();
    run(&mut fixed, "sketch.constraint.fix", json!({"entity": source, "fixed": true}));
    let mut projected = new_sketch();
    run(&mut projected, "sketch.conic", conic);
    let source = sketch(&projected).curves[0].id.clone();
    run(&mut projected, "sketch.finish", json!({}));
    run(&mut projected, "sketch.create", json!({"plane": "XY", "offset": 5}));
    run(&mut projected, "sketch.project", json!({"refs": [{"sketch": 1, "curve": source}]}));
    for (case, mut s) in [("fixed", fixed), ("projected", projected)] {
        run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 40]], "ids": ["ax"], "construction": true}));
        let source = sketch(&s).curves[0].id.clone();
        let copy = run(&mut s, "sketch.mirror", json!({"entities": [source], "line": "ax"}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.drag", json!({"entity": copy, "from": [-20, 10], "to": [-20, 6]}));
        for id in [&source, &copy] {
            let CurveKind::Conic { rho, .. } = sketch(&s).curves[sketch(&s).curve_index(id).unwrap()].kind else {
                panic!("{case}: {id} is not a conic")
            };
            assert!((rho - 0.5).abs() < 1e-9, "{case}: {id} has {rho}");
        }
    }
}

/// Drags the middle of a conic (chord on y = 0, apex at height 20) from `rho` `from` to `to`.
fn drag_rho(s: &mut Session, id: &str, x: f64, from: f64, to: f64) {
    run(s, "sketch.drag", json!({"entity": id, "from": [x, 20.0 * from], "to": [x, 20.0 * to]}));
}

fn rhos(s: &Session, ids: &[&str]) -> Vec<f64> {
    let sk = sketch(s);
    let rho = |id: &&str| match sk.curves[sk.curve_index(id).unwrap()].kind {
        CurveKind::Conic { rho, .. } => (rho * 1e6).round() / 1e6,
        _ => panic!("{id} is not a conic"),
    };
    ids.iter().map(rho).collect()
}

/// Two conics on the same points are no images of each other, whatever else is mirrored.
#[test]
fn dragging_one_of_two_conics_on_the_same_points_leaves_the_other() {
    let mut s = new_sketch();
    run(&mut s, "sketch.conic", json!({"start": [10, 0], "apex": [20, 20], "end": [30, 0], "rho": 0.5, "connect": false}));
    let sk = sketch(&s);
    let CurveKind::Conic { a, b, apex, .. } = sk.curves[0].kind else { panic!("a conic") };
    let id = |p: usize| sk.points[p].id.clone();
    run(&mut s, "sketch.conic", json!({"start": id(a), "apex": id(apex), "end": id(b), "rho": 0.3, "connect": false}));
    let ids: Vec<String> = sketch(&s).curves.iter().map(|c| c.id.clone()).collect();
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 40]], "ids": ["ax"], "construction": true}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 20], "radius": 3}));
    let circle = sketch(&s).curves.last().unwrap().id.clone();
    run(&mut s, "sketch.mirror", json!({"entities": [circle], "line": "ax"}));
    drag_rho(&mut s, &ids[0], 20.0, 0.5, 0.7);
    assert_eq!(rhos(&s, &[&ids[0], &ids[1]]), [0.7, 0.3]);
}

/// A pattern's copy has its seed's shape, so neither it nor its mirror image is reshaped alone.
#[test]
fn dragging_a_patterned_conic_keeps_its_mirror_image_alike() {
    let mut s = new_sketch();
    run(&mut s, "sketch.conic", json!({"start": [10, 0], "apex": [20, 20], "end": [30, 0], "rho": 0.5, "connect": false}));
    let seed = sketch(&s).curves[0].id.clone();
    run(&mut s, "sketch.pattern.rectangular", json!({"entities": [seed], "count": 2, "spacing": 40}));
    let copy = sketch(&s).patterns[0].instances[0].curves[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 40]], "ids": ["ax"], "construction": true}));
    let image = run(&mut s, "sketch.mirror", json!({"entities": [copy], "line": "ax"}))["curves"][0].as_str().unwrap().to_string();
    drag_rho(&mut s, &copy, 60.0, 0.5, 0.7);
    let first = rhos(&s, &[&seed, &copy, &image]);
    let at = first[2];
    drag_rho(&mut s, &image, -60.0, at, 0.3);
    assert_eq!(first, [0.5; 3]);
    assert_eq!(rhos(&s, &[&seed, &copy, &image]), [0.5; 3]);
}

/// #24228: a curve listed twice is mirrored once, and each copy is tied to its own source. The
/// copies came one per curve but were paired with the list by position, so with `e1` twice the
/// circle's copy was made equal to the ellipse.
#[test]
fn a_curve_listed_twice_is_mirrored_once_and_each_copy_follows_its_own_source() {
    let mut s = new_sketch();
    run(&mut s, "sketch.ellipse", json!({"center": [20, 10], "major": [30, 10], "minor_radius": 4, "axes": false}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 30], "radius": 3, "id": "c1"}));
    run(&mut s, "sketch.line", json!({"points": [[0, -20], [0, 40]], "ids": ["ax"], "construction": true}));
    let out = run(&mut s, "sketch.mirror", json!({"entities": ["e1", "e1", "c1"], "line": "ax"}));
    let copies = ids(&out["curves"]);
    assert_eq!(copies.len(), 2, "one copy each: {out}");
    let sk = sketch(&s);
    let curve = |id: &str| sk.curve_index(id).unwrap();
    let equal = |a: usize, b: usize| sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Equal { a: x, b: y } if (x, y) == (a, b)));
    assert!(equal(curve("e1"), curve(&copies[0])), "the ellipse's copy: {:?}", sk.constraints);
    assert!(equal(curve("c1"), curve(&copies[1])), "the circle's copy: {:?}", sk.constraints);
    assert!(!equal(curve("e1"), curve(&copies[1])), "the ellipse and the circle's copy aren't tied");
    assert!((sk.radius(curve(&copies[1])).unwrap() - 3.0).abs() < 1e-6, "the circle's copy keeps its radius");
}

#[test]
fn mirror_origin_axis_in_rotated_plane_reuses_projection_and_rejects_invalid_lines() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,5,0],"x_dir":[1,1,0],"y_dir":[-1,1,0]}}));
    run(&mut s, "sketch.line", json!({"points":[[10,3],[15,8]],"ids":["source"]}));
    let out = run(&mut s, "sketch.mirror", json!({"entities":["source"],"line":{"axis":"Y"}}));
    let sk = sketch(&s);
    let copy = out["curves"][0].as_str().unwrap();
    for (source_end, copy_end) in [("start", "end"), ("end", "start")] {
        let source = sk.point(sk.resolve_point(&format!("source.{source_end}")).unwrap()).unwrap();
        let copy = sk.point(sk.resolve_point(&format!("{copy}.{copy_end}")).unwrap()).unwrap();
        assert!(copy.dist(Vec2::new(source.y, source.x)) < 1e-6, "{source:?}: {copy:?}");
    }
    run(&mut s, "sketch.mirror", json!({"entities":["source"],"line":{"axis":"Y"}}));
    assert_eq!(sketch(&s).links.len(), 1);
    run(&mut s, "sketch.circle.center", json!({"center":[20,10],"radius":2,"id":"circle"}));
    let before = s.doc.to_json();
    for line in [json!({"axis":"Z"}), json!({"axis":"bad"}), json!({"plane":"XY"}), json!("circle"), json!("missing")] {
        assert!(s.execute("sketch.mirror", &json!({"entities":["source"],"line":line})).is_err(), "{line}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// #29270: a component's origin axis, by the key the Browser picks it by (`o:<id>/origin/Y`), is a
/// mirror line: in a sketch of that component, and from another component where it stands. Its
/// axis square to the sketch is refused, leaving the design as it was.
#[test]
fn a_components_origin_axis_is_a_mirror_line() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    let part = s.doc.occurrence_of(s.doc.find_component("Part").unwrap()).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [100, 0, 0], "move_grounded": true}));
    let copy_of = |s: &mut Session, axis: String| {
        let out = run(s, "sketch.mirror", json!({"entities": ["source"], "line": {"axis": axis}}));
        let sk = sketch(s);
        let copy = out["curves"][0].as_str().unwrap().to_string();
        let at = |id: &str| sk.point(sk.resolve_point(id).unwrap()).unwrap();
        (at("source.start"), at("source.end"), at(&format!("{copy}.end")), at(&format!("{copy}.start")))
    };
    // In a sketch of the active component, on its own XY: its Y axis is the sketch's y line.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 3], [15, 8]], "ids": ["source"]}));
    let (a, b, ca, cb) = copy_of(&mut s, format!("o:{part}/origin/Y"));
    assert!(ca.dist(Vec2::new(-a.x, a.y)) < 1e-6 && cb.dist(Vec2::new(-b.x, b.y)) < 1e-6, "{a:?} {b:?}: {ca:?} {cb:?}");
    let before = s.doc.to_json();
    let err = s.execute("sketch.mirror", &json!({"entities": ["source"], "line": {"axis": format!("o:{part}/origin/Z")}})).unwrap_err().to_string();
    assert!(err.contains("perpendicular"), "{err}");
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "sketch.finish", json!({}));
    // From the design, on XY: the component's Y axis stands at x = 100.
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 3], [15, 8]], "ids": ["source"]}));
    let (a, b, ca, cb) = copy_of(&mut s, format!("o:{part}/origin/Y"));
    assert!(ca.dist(Vec2::new(200.0 - a.x, a.y)) < 1e-6 && cb.dist(Vec2::new(200.0 - b.x, b.y)) < 1e-6, "{a:?} {b:?}: {ca:?} {cb:?}");
    let from_root = s.active_sketch.unwrap();
    // A construction axis, by its name: x = 30 in the design's XY.
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [30, 0, 0]}, "b": {"point": [30, 10, 0]}, "name": "Guide"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 3], [15, 8]], "ids": ["source"]}));
    let (a, b, ca, cb) = copy_of(&mut s, "Guide".to_string());
    assert!(ca.dist(Vec2::new(60.0 - a.x, a.y)) < 1e-6 && cb.dist(Vec2::new(60.0 - b.x, b.y)) < 1e-6, "{a:?} {b:?}: {ca:?} {cb:?}");
    run(&mut s, "sketch.finish", json!({}));
    // A construction axis named as the part's X axis, at y = 20, comes before that axis (at
    // y = 0), as everywhere a name or Browser key is read.
    let shadowed = format!("o:{part}/origin/X");
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 20, 0]}, "b": {"point": [10, 20, 0]}, "name": shadowed}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 3], [15, 8]], "ids": ["source"]}));
    let (a, b, ca, cb) = copy_of(&mut s, shadowed);
    assert!(ca.dist(Vec2::new(a.x, 40.0 - a.y)) < 1e-6 && cb.dist(Vec2::new(b.x, 40.0 - b.y)) < 1e-6, "{a:?} {b:?}: {ca:?} {cb:?}");
    run(&mut s, "sketch.finish", json!({}));
    // In a sketch of a part turned a quarter about Z and moved: the part's Y axis is the sketch's
    // own y line, where the mirror puts its line straight away.
    run(&mut s, "component.create", json!({"name": "Turned", "parent": 0}));
    let turned = s.doc.occurrence_of(s.doc.find_component("Turned").unwrap()).unwrap().id;
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence": turned, "translate": [0, 50, 0], "axis": [0, 0, 1], "angle": "90 deg", "move_grounded": true}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 3], [15, 8]], "ids": ["source"]}));
    let key = format!("o:{turned}/origin/Y");
    let (a, b, ca, cb) = copy_of(&mut s, key.clone());
    assert!(ca.dist(Vec2::new(-a.x, a.y)) < 1e-6 && cb.dist(Vec2::new(-b.x, b.y)) < 1e-6, "{a:?} {b:?}: {ca:?} {cb:?}");
    let sk = sketch(&s);
    let link = sk.links.iter().find(|l| matches!(&l.source, LinkSource::Axis { name } if *name == key)).expect("the part's Y axis is a link");
    match sk.shape(sk.link_curves(&link.id)[0]) {
        Some(solidcraft_sketch::Shape::Line { a, b }) => assert!(a.x.abs() < 1e-6 && b.x.abs() < 1e-6, "the sketch's y line: {a:?} {b:?}"),
        other => panic!("the part's Y axis is not a line: {other:?}"),
    }
    // A construction axis given the part's Y key later in the timeline leaves the earlier
    // sketch's link on the part's axis: it is not lost, and the copy stays at 200 - x.
    run(&mut s, "sketch.finish", json!({}));
    let key = format!("o:{part}/origin/Y");
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [30, 0, 0]}, "b": {"point": [30, 10, 0]}, "name": key}));
    let st = s.model.state();
    let sk = &st.sketch(from_root).unwrap().sketch;
    let link = sk.links.iter().find(|l| matches!(&l.source, LinkSource::Axis { name } if *name == key)).expect("the earlier sketch's link");
    assert!(!link.lost, "the earlier sketch keeps the part's axis");
    match sk.shape(sk.link_curves(&link.id)[0]) {
        Some(solidcraft_sketch::Shape::Line { a, b }) => assert!((a.x - 100.0).abs() < 1e-6 && (b.x - 100.0).abs() < 1e-6, "{a:?} {b:?}"),
        other => panic!("the part's Y axis is not a line: {other:?}"),
    }
}

/// #8201: a sketch on a face or on any other plane that an origin axis does not lie in still
/// mirrors about that axis, using the axis's projection into the sketch plane.
#[test]
fn mirror_uses_the_projection_of_an_origin_axis_outside_the_sketch_plane() {
    // Slanted through the origin: world X is outside the plane, and its projection is the
    // sketch's y line, so a mirror about it turns the x coordinate around.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,0],"x_dir":[0,1,-1],"y_dir":[-2,1,1]}}));
    run(&mut s, "sketch.line", json!({"points":[[10,3],[15,8]],"ids":["source"]}));
    let out = run(&mut s, "sketch.mirror", json!({"entities":["source"],"line":{"axis":"X"}}));
    let sk = sketch(&s);
    let copy = out["curves"][0].as_str().unwrap();
    for (source_end, copy_end) in [("start", "end"), ("end", "start")] {
        let source = sk.point(sk.resolve_point(&format!("source.{source_end}")).unwrap()).unwrap();
        let copy = sk.point(sk.resolve_point(&format!("{copy}.{copy_end}")).unwrap()).unwrap();
        assert!(copy.dist(Vec2::new(-source.x, source.y)) < 1e-6, "{source:?}: {copy:?}");
    }
    let link = sk.links.iter().find(|l| matches!(&l.source, LinkSource::Axis { name } if name == "X")).expect("the projected X axis is a link");
    let line = sk.link_curves(&link.id)[0];
    assert!(sk.curves[line].construction && sk.is_linked_curve(line));
    match sk.shape(line) {
        Some(solidcraft_sketch::Shape::Line { a, b }) => {
            assert!(a.x.abs() < 1e-6 && b.x.abs() < 1e-6, "the projected X axis is the sketch y: {a:?} {b:?}");
        }
        other => panic!("the projected X axis is not a line: {other:?}"),
    }
    // A second mirror reuses the same projected axis instead of adding another.
    run(&mut s, "sketch.mirror", json!({"entities":["source"],"line":{"axis":"X"}}));
    assert_eq!(sketch(&s).links.len(), 1);

    // Offset above the origin, as a sketch on a part's top face: the projection is still the
    // world X line, which is the sketch's own x here.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,10],"x_dir":[1,0,0],"y_dir":[0,1,0]}}));
    run(&mut s, "sketch.line", json!({"points":[[10,3],[15,8]],"ids":["source"]}));
    let out = run(&mut s, "sketch.mirror", json!({"entities":["source"],"line":{"axis":"X"}}));
    let sk = sketch(&s);
    let copy = out["curves"][0].as_str().unwrap();
    for (source_end, copy_end) in [("start", "end"), ("end", "start")] {
        let source = sk.point(sk.resolve_point(&format!("source.{source_end}")).unwrap()).unwrap();
        let copy = sk.point(sk.resolve_point(&format!("{copy}.{copy_end}")).unwrap()).unwrap();
        assert!(copy.dist(Vec2::new(source.x, -source.y)) < 1e-6, "{source:?}: {copy:?}");
    }
}

#[test]
fn corner_tools_refuse_all_spatial_curves_with_an_unsupported_message() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius":20}));
    run(&mut s, "sketch.create", json!({"plane":"XY", "offset":50}));
    run(&mut s, "sketch.line", json!({"points":[[-10,0],[10,0]],"ids":["source"]}));
    run(&mut s, "sketch.finish", json!({}));
    let src = s.doc.features.last().unwrap().id;
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    let projected = run(&mut s, "sketch.project_to_surface", json!({"curves":[{"sketch":src,"curve":"source"}],"face":[0,0,20]}));
    let linked = projected["links"][0]["wires"][0].as_str().unwrap().to_owned();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let line = ids(&run(&mut s, "sketch.line3d", json!({"points":[[0,0,0],[20,0,20]]}))["curves"])[0].clone();
    let spline = ids(&run(&mut s, "sketch.spline3d", json!({"points":[[0,0,0],[10,5,10],[20,0,20]]}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[0,20]],"ids":["side"]}));
    let before = s.doc.to_json();
    for cmd in ["sketch.fillet", "sketch.chamfer.equal_distance", "sketch.chamfer.two_distance", "sketch.chamfer.distance_angle"] {
        let action = if cmd == "sketch.fillet" { "filleting" } else { "chamfering" };
        for wire in [&line, &spline, &linked] {
            for (a, b) in [(wire.as_str(), "side"), ("side", wire.as_str())] {
                let error = s.execute(cmd, &json!({"a":a,"b":b,"radius":2,"distance":2,"distance2":3,"angle":45})).unwrap_err().to_string();
                assert!(error.contains(&format!("not supported yet: {action} 3D or linked sketch curves")), "{cmd}: {error}");
                assert_eq!(s.doc.to_json(), before);
            }
        }
    }
}

/// #10653: a tangent arc started on a line between its ends (`on:l1:…`, which a click there
/// gives) is refused as no end to start from, not as an unknown point; `tangent_arc_starts_at`
/// tells a tool which points it can start at.
#[test]
fn a_tangent_arc_starts_only_at_a_curves_end() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[5, 0], [15, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let before = s.doc.to_json();
    let on = format!("on:{line}:10,0");
    for start in [on.clone(), format!("mid:{line}")] {
        let err = s.execute("sketch.arc.tangent", &json!({"start": start, "end": [20, 10]})).map(|v| v.to_string()).unwrap_err().to_string();
        assert!(err.contains("`start` must be the end point of a line or arc") && !err.contains("unknown sketch point"), "{start}: {err}");
        assert_eq!(s.doc.to_json(), before);
    }
    let sk = sketch(&s);
    assert!(crate::cmd::tangent_arc_starts_at(&sk, &format!("{line}.end")));
    assert!(crate::cmd::tangent_arc_starts_at(&sk, &format!("{line}.start")));
    assert!(!crate::cmd::tangent_arc_starts_at(&sk, &on));
    assert!(!crate::cmd::tangent_arc_starts_at(&sk, "origin"), "no curve ends at the origin here");
}

/// `sketch.arc.tangent` ends on an existing point when `end` names it, so a chain can close, and
/// makes a new point for coordinates as before (#9489). The preview is the arc the command draws.
#[test]
fn a_tangent_arc_can_end_on_an_existing_point() {
    let mut s = new_sketch();
    let far = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 20], [40, 20]], "connect": false, "infer": false}))["curves"])[0].clone();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let start = format!("{line}.end");
    let target = format!("{far}.start");
    let sk = sketch(&s);
    let preview = crate::cmd::tangent_arc_preview(&sk, &line, &start, ArcStart::Tangent, Vec2::new(20.0, 20.0)).expect("an arc");
    assert_eq!(preview.curves.len(), 1);
    assert!(preview.center(0).unwrap().dist(Vec2::new(10.0, 12.5)) < 1e-9, "{:?}", preview.center(0));
    assert!(crate::cmd::tangent_arc_preview(&sk, &line, &start, ArcStart::Tangent, Vec2::new(30.0, 0.0)).is_none(), "straight ahead there is no arc");

    let points = sk.points.len();
    let r = run(&mut s, "sketch.arc.tangent", json!({"start": start, "curve": line, "end": target}));
    let arc = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    assert_eq!(sk.resolve_point(&format!("{arc}.end")), sk.resolve_point(&format!("{far}.start")), "the arc ends on that point");
    assert_eq!(sk.resolve_point(&format!("{arc}.start")), sk.resolve_point(&format!("{line}.end")));
    assert_eq!(sk.points.len(), points + 1, "only the arc's centre is new");
    let ai = sk.curve_index(&arc).unwrap();
    assert!(sk.center(ai).unwrap().dist(Vec2::new(10.0, 12.5)) < 1e-6, "{:?}", sk.center(ai));
    assert!(close(sk.radius(ai).unwrap(), 12.5));

    // Clockwise: the arc is stored the other way round, and its end is still the named point.
    let down = ids(&run(&mut s, "sketch.line", json!({"points": [[0, -50], [10, -50]], "connect": false, "infer": false}))["curves"])[0].clone();
    let mark = ids(&run(&mut s, "sketch.line", json!({"points": [[20, -70], [40, -70]], "connect": false, "infer": false}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.arc.tangent", json!({"start": format!("{down}.end"), "curve": down, "end": format!("{mark}.start")}));
    let arc = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    assert_eq!(sk.resolve_point(&format!("{arc}.end")), sk.resolve_point(&format!("{mark}.start")));
    assert_eq!(sk.resolve_point(&format!("{arc}.start")), sk.resolve_point(&format!("{down}.end")));

    // A name that is no point, and the arc's own start, are refused and change nothing.
    let before = s.doc.to_json();
    assert!(s.execute("sketch.arc.tangent", &json!({"start": format!("{down}.end"), "curve": down, "end": "nowhere"})).is_err());
    assert!(s.execute("sketch.arc.tangent", &json!({"start": format!("{down}.end"), "curve": down, "end": format!("{down}.end")})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

/// `direction` starts the arc square to its line (#41399). A line along +X into (0, 0) and an end
/// 20 along and 10 to the side: the arc leaves along +Y or -Y, so its radius is
/// |q|^2 / (2 |cross|) = 500 / 40 = 12.5 and its centre is on the line's own line, at (12.5, 0),
/// where Perpendicular holds it. Left out, the arc is tangent: radius 500 / 20 = 25 about (0, 25).
#[test]
fn an_arc_can_leave_a_line_square_to_it_on_either_side() {
    for (direction, leaves, side) in [("left", ArcStart::Left, 1.0), ("right", ArcStart::Right, -1.0)] {
        let mut s = new_sketch();
        let line = ids(&run(&mut s, "sketch.line", json!({"points": [[-20, 0], [0, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
        let (start, end) = (format!("{line}.end"), Vec2::new(20.0, 10.0 * side));
        let preview = crate::cmd::tangent_arc_preview(&sketch(&s), &line, &start, leaves, end).expect("an arc");
        let r = run(&mut s, "sketch.arc.tangent", json!({"start": start, "curve": line, "end": [end.x, end.y], "direction": direction}));
        let arc = ids(&r["curves"])[0].clone();
        let sk = sketch(&s);
        let (li, ai) = (sk.curve_index(&line).unwrap(), sk.curve_index(&arc).unwrap());
        assert!(sk.center(ai).unwrap().dist(Vec2::new(12.5, 0.0)) < 1e-6, "{direction}: {:?}", sk.center(ai));
        assert!(preview.center(0).unwrap().dist(Vec2::new(12.5, 0.0)) < 1e-9, "the preview is the arc drawn: {:?}", preview.center(0));
        assert!(close(sk.radius(ai).unwrap(), 12.5));
        assert_eq!(sk.resolve_point(&format!("{arc}.start")), sk.resolve_point(&start), "it starts on the line's own end");
        // Left turns clockwise onto (20, 10) and right counter-clockwise onto (20, -10): each the
        // short way, over a chord of sqrt(500): 2 asin(sqrt(500) / 25) = 2.2142974.
        assert_eq!(sk.curves[ai].reversed, side > 0.0);
        let Some(Shape::Round { sweep, .. }) = sk.shape(ai) else { panic!("not an arc") };
        assert!(close(sweep.abs(), 2.214_297_435_588_181), "{direction}: sweep {sweep}");
        let held: Vec<_> = sk.constraints.iter().map(|k| &k.kind).collect();
        assert!(held.iter().any(|k| matches!(k, ConstraintKind::Perpendicular { a, b } if (*a, *b) == (li, ai))), "{held:?}");
        assert!(!held.iter().any(|k| matches!(k, ConstraintKind::Tangent { .. })), "{held:?}");

        // It stays square when the arc changes size: the centre is still on the line's own line,
        // 8 from its end.
        run(&mut s, "sketch.dimension", json!({"entities": [arc.clone()], "type": "radius", "value": "8 mm"}));
        let sk = sketch(&s);
        let ai = sk.curve_index(&arc).unwrap();
        let at = |id: &str| sk.point(sk.resolve_point(id).unwrap()).unwrap();
        let (from, to, centre) = (at(&format!("{line}.start")), at(&start), sk.center(ai).unwrap());
        assert!(close(sk.radius(ai).unwrap(), 8.0) && close(centre.dist(to), 8.0), "{direction}: {centre:?}");
        assert!((to - from).cross(centre - to).abs() < 1e-5, "{direction}: {from:?} {to:?} {centre:?}");
    }

    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[-20, 0], [0, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let start = format!("{line}.end");
    let r = run(&mut s, "sketch.arc.tangent", json!({"start": start, "curve": line, "end": [20, 10], "direction": "tangent"}));
    let arc = ids(&r["curves"])[0].clone();
    let sk = sketch(&s);
    let ai = sk.curve_index(&arc).unwrap();
    assert!(sk.center(ai).unwrap().dist(Vec2::new(0.0, 25.0)) < 1e-6, "{:?}", sk.center(ai));

    // The pointer's way off the line's end says which; off the arc's end it is always tangent, as
    // nothing holds two curves square.
    let toward = |curve: &str, start: &str, x: f64, y: f64| crate::cmd::arc_start_toward(&sk, curve, start, Vec2::new(x, y));
    assert_eq!(toward(&line, &start, 5.0, 1.0), Some(ArcStart::Tangent));
    assert_eq!(toward(&line, &start, 1.0, 5.0), Some(ArcStart::Left));
    assert_eq!(toward(&line, &start, 1.0, -5.0), Some(ArcStart::Right));
    let end = sk.point(sk.resolve_point(&start).unwrap()).unwrap();
    assert_eq!(toward(&line, &start, end.x, end.y), None, "on the point itself there is no way off it");
    assert_eq!(toward(&arc, &format!("{arc}.end"), 0.0, 10.0), Some(ArcStart::Tangent));
    let before = s.doc.to_json();
    let square = json!({"start": format!("{arc}.end"), "curve": arc, "end": [40, 40], "direction": "left"});
    let err = s.execute("sketch.arc.tangent", &square).map(|v| v.to_string()).unwrap_err().to_string();
    assert!(err.contains("only an arc from the end of a line can leave square to it"), "{err}");
    // Straight along the way it leaves there is no arc, as with the tangent one.
    let ahead = json!({"start": start, "curve": line, "end": [0, 30], "direction": "left"});
    assert!(s.execute("sketch.arc.tangent", &ahead).is_err());
    assert_eq!(s.doc.to_json(), before, "a refused arc changes nothing");
}

/// A tangent arc from an arc's end carries on the way that arc ran there (the Line tool's drag
/// chains arcs this way). A line (0,0)-(10,0), the quarter turn about (10,10) to (20,10), which
/// arrives running +Y; from there to (30,20) the arc leaves running +Y and bends right: the
/// quarter turn about (30,10). Both centres lie on the line through the joint square to +Y, on
/// either side of it, and each arc is tangent to the curve before it.
#[test]
fn a_tangent_arc_from_an_arcs_end_carries_on_the_way_the_arc_ran() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let first = ids(&run(&mut s, "sketch.arc.tangent", json!({"start": format!("{line}.end"), "curve": line, "end": [20, 10]}))["curves"])[0].clone();
    let second =
        ids(&run(&mut s, "sketch.arc.tangent", json!({"start": format!("{first}.end"), "curve": first, "end": [30, 20]}))["curves"])[0].clone();
    let sk = sketch(&s);
    let (i1, i2) = (sk.curve_index(&first).unwrap(), sk.curve_index(&second).unwrap());
    assert!(sk.center(i1).unwrap().dist(Vec2::new(10.0, 10.0)) < 1e-6, "{:?}", sk.center(i1));
    assert!(sk.center(i2).unwrap().dist(Vec2::new(30.0, 10.0)) < 1e-6, "{:?}", sk.center(i2));
    assert!(close(sk.radius(i2).unwrap(), 10.0));
    // As drawn, it starts on the first arc's own end. (Looked up by the stored ends: drawn clockwise,
    // the arc stores its ends the other way round and its new point carries the stored start's name.)
    let CurveKind::Arc { a, b, .. } = sk.curves[i2].kind else { panic!("not an arc") };
    let drawn_start = if sk.curves[i2].reversed { b } else { a };
    assert_eq!(Some(drawn_start), sk.resolve_point(&format!("{first}.end")), "on the first arc's own end");
    let li = sk.curve_index(&line).unwrap();
    let tangent = |a: usize, b: usize| sk.constraints.iter().any(|k| matches!(k.kind, ConstraintKind::Tangent { a: x, b: y } if (x, y) == (a, b)));
    assert!(tangent(li, i1) && tangent(i1, i2), "{:?}", sk.constraints);
    // The second is a quarter turn, not the three quarters an arc leaving running -Y would be.
    let Some(Shape::Round { sweep, .. }) = sk.shape(i2) else { panic!("not an arc") };
    assert!(close(sweep.abs(), std::f64::consts::FRAC_PI_2), "sweep {sweep}");
}

/// Where a circle of radius `r1` at the origin meets a circle of radius `r2` at `(-d, 0)`,
/// then the same on the right. `(top-left, bottom-left, top-right, bottom-right)`.
fn lobe_corners(r1: f64, r2: f64, d: f64) -> (Vec2, Vec2, Vec2, Vec2) {
    let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
    let h = (r1 * r1 - a * a).sqrt();
    (Vec2::new(-a, h), Vec2::new(-a, -h), Vec2::new(a, h), Vec2::new(a, -h))
}

fn arc_ends(sk: &solidcraft_sketch::Sketch, id: &str) -> (usize, usize, Vec2, Vec2, Vec2) {
    match sk.curves[sk.curve_index(id).unwrap()].kind {
        CurveKind::Arc { c, a, b } => (a, b, sk.point(c).unwrap(), sk.point(a).unwrap(), sk.point(b).unwrap()),
        ref other => panic!("{id} is {other:?}"),
    }
}

fn line_ends(sk: &solidcraft_sketch::Sketch, id: &str) -> (usize, Vec2, usize, Vec2) {
    match sk.curves[sk.curve_index(id).unwrap()].kind {
        CurveKind::Line { a, b } => (a, sk.point(a).unwrap(), b, sk.point(b).unwrap()),
        ref other => panic!("{id} is {other:?}"),
    }
}

/// Midpoint of the counter-clockwise arc from `a` to `b` around `c`.
fn ccw_mid(c: Vec2, a: Vec2, b: Vec2) -> Vec2 {
    let start = (a - c).angle();
    let mut sweep = (b - c).angle() - start;
    if sweep <= 1e-12 {
        sweep += std::f64::consts::TAU;
    }
    c + Vec2::from_angle(start + sweep * 0.5) * c.dist(a)
}

/// Corners whose ends are separate points offset as one chain. An offset that runs past the
/// crossing is trimmed back to it; one that stops short is extended until the curves intersect.
#[test]
fn offset_corners_trim_the_overlap_and_extend_the_gap() {
    let (big, small, apart) = (27.5, 12.5, 27.95);
    let (tl, bl, tr, br) = lobe_corners(big, small, apart);
    let mut s = new_sketch();
    let draw = |s: &mut Session, id: &str, center: [f64; 2], start: Vec2, end: Vec2| {
        run(
            s,
            "sketch.arc.center_point",
            json!({
                "id": id, "center": center, "start": [start.x, start.y], "end": [end.x, end.y], "connect": false,
            }),
        );
    };
    draw(&mut s, "top", [0.0, 0.0], tr, tl);
    draw(&mut s, "left", [-apart, 0.0], tl, bl);
    draw(&mut s, "bottom", [0.0, 0.0], bl, br);
    draw(&mut s, "right", [apart, 0.0], br, tr);
    let sk = sketch(&s);
    let (top_end, left_start) = (sk.resolve_point("top.end").unwrap(), sk.resolve_point("left.start").unwrap());
    assert_ne!(top_end, left_start, "the corner is two points");
    assert!(sk.point(top_end).unwrap().dist(sk.point(left_start).unwrap()) < 1e-9);
    assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { p, q } if p == top_end || q == top_end)));
    assert_eq!(profiles(&s).len(), 1, "the four arcs are one profile");

    // Chain off copies the one arc, source angle and all, so the corner stays open.
    let alone = run(&mut s, "sketch.offset", json!({"curves": ["top"], "distance": -3, "chain": false}));
    assert_eq!(ids(&alone["curves"]).len(), 1);
    let radial = tl.normalized().unwrap() * (big + 3.0);
    let (_, _, _, _, open_end) = arc_ends(&sketch(&s), &ids(&alone["curves"])[0]);
    assert!(open_end.dist(radial) < 1e-4, "untrimmed end {open_end:?}, radial {radial:?}");
    run(&mut s, "edit.undo", json!({}));

    let out = run(&mut s, "sketch.offset", json!({"curves": ["top"], "distance": -3}));
    assert_eq!(ids(&out["curves"]).len(), 4, "{out}");
    assert_eq!(out["sides"].as_array().unwrap().len(), 1);
    let sk = sketch(&s);
    assert_eq!(sk.offsets.len(), 1);
    let rec = &sk.offsets[0];
    assert!(rec.closed);
    assert_eq!(
        rec.sources.iter().map(|(id, forward)| (id.as_str(), *forward)).collect::<Vec<_>>(),
        vec![("top", true), ("left", true), ("bottom", true), ("right", true)]
    );
    let (meet_tl, meet_bl, meet_tr, meet_br) = lobe_corners(big + 3.0, small + 3.0, apart);
    let mut prev_end = arc_ends(&sk, rec.outputs.last().unwrap()).1;
    for (id, radius, center) in [
        ("top", big + 3.0, Vec2::ZERO),
        ("left", small + 3.0, Vec2::new(-apart, 0.0)),
        ("bottom", big + 3.0, Vec2::ZERO),
        ("right", small + 3.0, Vec2::new(apart, 0.0)),
    ] {
        let i = rec.sources.iter().position(|(source, _)| source == id).unwrap();
        let (a, b, c, start, _) = arc_ends(&sk, &rec.outputs[i]);
        assert_eq!(prev_end, a, "{id} starts where the previous arc ends");
        assert!((c.dist(start) - radius).abs() < 1e-4 && c.dist(center) < 1e-6, "{id} at {c:?} radius {}", c.dist(start));
        prev_end = b;
    }
    let (_, _, _, _, trimmed) = arc_ends(&sk, &rec.outputs[0]);
    assert!(trimmed.dist(meet_tl) < 1e-4, "top-left corner {trimmed:?}, intersection {meet_tl:?}");
    assert!(trimmed.dist(radial) > 1.0, "trimmed back from the untrimmed end {radial:?} to {trimmed:?}");
    let (_, _, c, a, b) = arc_ends(&sk, &rec.outputs[0]);
    let mid = ccw_mid(c, a, b);
    assert!(mid.dist(Vec2::new(0.0, big + 3.0)) < 1e-3, "the top arc stays the short one, mid {mid:?}");
    let left_i = rec.sources.iter().position(|(source, _)| source == "left").unwrap();
    let (_, _, c, a, b) = arc_ends(&sk, &rec.outputs[left_i]);
    let mid = ccw_mid(c, a, b);
    assert!(mid.dist(Vec2::new(-apart - (small + 3.0), 0.0)) < 1e-3, "the left arc stays the outer one, mid {mid:?}");
    // The other three crossings, so a closed chain joins the last corner as well.
    let corners: Vec<Vec2> = rec
        .outputs
        .iter()
        .map(|id| {
            let (_, _, _, _, end) = arc_ends(&sk, id);
            end
        })
        .collect();
    for want in [meet_tl, meet_bl, meet_tr, meet_br] {
        assert!(corners.iter().any(|q| q.dist(want) < 1e-4), "missing {want:?} in {corners:?}");
    }

    // Editing the distance keeps the corners on the new intersection.
    let param = out["param"].as_str().unwrap();
    run(&mut s, "parameters.change", json!({"name": param, "expression": "4 mm"}));
    let sk = sketch(&s);
    assert!((sk.offsets[0].distance + 4.0).abs() < 1e-6, "distance {}", sk.offsets[0].distance);
    let (grown, _, _, _) = lobe_corners(big + 4.0, small + 4.0, apart);
    let top_i = sk.offsets[0].sources.iter().position(|(source, _)| source == "top").unwrap();
    let top_out = sk.offsets[0].outputs[top_i].clone();
    let (_, _, _, _, trimmed) = arc_ends(&sk, &top_out);
    assert!(trimmed.dist(grown) < 1e-4, "after the edit {trimmed:?}, intersection {grown:?}");

    // An L of two lines. Negative (outward) stops short of the corner and must be extended.
    // Positive runs past it and must be trimmed back. The ends only share a position.
    let corner_of = |distance: f64| -> Vec2 {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [20.0, 0.0]], "connect": false, "infer": false}));
        run(&mut s, "sketch.line", json!({"points": [[20.0, 0.0], [20.0, 20.0]], "connect": false, "infer": false}));
        let sk = sketch(&s);
        assert_ne!(sk.resolve_point("l1.end").unwrap(), sk.resolve_point("l2.start").unwrap());
        let out = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": distance}));
        assert_eq!(ids(&out["curves"]).len(), 2, "distance {distance}: {out}");
        let sk = sketch(&s);
        let (first, second) = (&sk.offsets[0].outputs[0], &sk.offsets[0].outputs[1]);
        let (_, _, end_i, end) = line_ends(&sk, first);
        let (start_i, start, _, _) = line_ends(&sk, second);
        assert_eq!(end_i, start_i, "one corner point");
        assert!(end.dist(start) < 1e-9);
        end
    };
    let extended = corner_of(-3.0);
    assert!(extended.dist(Vec2::new(23.0, -3.0)) < 1e-6, "extended to {extended:?}");
    let trimmed = corner_of(3.0);
    assert!(trimmed.dist(Vec2::new(17.0, 3.0)) < 1e-6, "trimmed to {trimmed:?}");

    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [20.0, 0.0]], "connect": false, "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[20.0, 0.0], [20.0, 20.0]], "connect": false, "infer": false}));
    let alone = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": -3, "chain": false}));
    assert_eq!(ids(&alone["curves"]).len(), 1);
    let (_, _, _, end) = line_ends(&sketch(&s), &ids(&alone["curves"])[0]);
    assert!(end.dist(Vec2::new(20.0, -3.0)) < 1e-6, "chain off leaves the gap, end {end:?}");

    // The same L, joined only by a coincident constraint across a gap the tolerance would not.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0.0, 0.0], [20.0, 0.0]], "connect": false, "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[20.5, 0.5], [20.5, 20.0]], "connect": false, "infer": false}));
    let gap = {
        let sk = sketch(&s);
        sk.point(sk.resolve_point("l1.end").unwrap()).unwrap().dist(sk.point(sk.resolve_point("l2.start").unwrap()).unwrap())
    };
    assert!(gap > 0.4, "the ends start {gap} mm apart");
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1.start"}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l2.end"}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "horizontal"}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l2", "mode": "vertical"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.end", "b": "l2.start"}));
    let out = run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": -3}));
    assert_eq!(ids(&out["curves"]).len(), 2, "{out}");
    let sk = sketch(&s);
    let (_, _, _, end) = line_ends(&sk, &sk.offsets[0].outputs[0]);
    assert!(end.dist(Vec2::new(23.5, -3.0)) < 1e-4, "coincident corner extended to {end:?}");
}

#[test]
fn move_copy_drawn_arc_keeps_exact_geometry_and_original() {
    use cad_values::Vec3;
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let source = ids(&run(&mut s, "sketch.arc3d", json!({"start":[10,0,3],"through":[0,10,3],"end":[-10,0,3]}))["curves"])[0].clone();
    let id = s.active_sketch.unwrap();
    let original = s.doc.sketch(id).unwrap().wires[0].clone();
    let before = s.doc.to_json();
    let out = run(&mut s, "sketch.move", json!({"entities":[source],"translate":[1.6,0],"copy":true}));
    let copied = ids(&out["curves"]);
    assert_eq!(copied.len(), 1);
    assert_ne!(copied[0], source);
    let sk = s.doc.sketch(id).unwrap();
    assert_eq!(sk.wires.len(), 2);
    assert_eq!(sk.wires[0], original);
    let wire = &sk.wires[1];
    assert_eq!(wire.id, copied[0]);
    assert_eq!(wire.space, original.space);
    assert_eq!(wire.link, None);
    let arc = wire.arc.unwrap();
    assert!(arc.center.dist(Vec3::new(1.6, 0.0, 3.0)) < 1e-9);
    assert!(close(arc.radius, 10.0));
    assert!(close(solidcraft_sketch::arc_sweep(&arc), std::f64::consts::PI));
    for (p, q) in wire.fit.iter().zip(&original.fit) {
        assert!(p.dist(*q + Vec3::new(1.6, 0.0, 0.0)) < 1e-9);
    }
    let after = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), after);
    let reopened = solidcraft_doc::format::read(&after).unwrap();
    assert_eq!(reopened.sketch(id).unwrap().wires, s.doc.sketch(id).unwrap().wires);
}

#[test]
fn move_copy_joins_ordinary_drawn_ends_without_joining_ink() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let line = ids(&run(&mut s, "sketch.line3d", json!({"points":[[0,0,3],[10,0,3]]}))["curves"])[0].clone();
    let ink = ids(&run(&mut s, "sketch.brush_3d", json!({"points":[[10,0,3],[20,0,3]],"diameter":2}))["curves"])[0].clone();
    let ink_copy = ids(&run(&mut s, "sketch.move", json!({"entities":[ink],"translate":[-20,0],"copy":true}))["curves"])[0].clone();
    let sketch = s.active_sketch.unwrap();
    assert!(s.doc.sketch(sketch).unwrap().wire_constraints.is_empty());
    let line_copy = ids(&run(&mut s, "sketch.move", json!({"entities":[line],"translate":[10,0],"copy":true}))["curves"])[0].clone();
    let sk = s.doc.sketch(sketch).unwrap();
    assert_eq!(sk.wires[sk.wire_index(&ink_copy).unwrap()].ink_diameter, Some(2.0));
    assert_eq!(sk.wire_constraints.len(), 1);
    let joined = sk.wire_constraints[0].kind.wires();
    assert!(joined.contains(&line.as_str()) && joined.contains(&line_copy.as_str()));
}

#[test]
fn move_copy_drawn_arc_turns_in_the_sketch_plane_without_flattening() {
    use cad_values::Vec3;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"YZ"}));
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let source = ids(&run(&mut s, "sketch.arc3d", json!({"start":[5,12,3],"through":[5,2,13],"end":[5,-8,3]}))["curves"])[0].clone();
    run(&mut s, "sketch.move", json!({"entities":[source],"translate":[4,-1],"angle":90,"center":[2,3],"copy":true}));
    let sk = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
    let copy = &sk.wires[1];
    for (p, expected) in copy.fit.iter().zip([Vec3::new(5.0, 6.0, 12.0), Vec3::new(5.0, -4.0, 2.0), Vec3::new(5.0, 6.0, -8.0)]) {
        assert!(p.dist(expected) < 1e-9, "{p:?} != {expected:?}");
    }
    let arc = copy.arc.unwrap();
    assert!(arc.center.dist(Vec3::new(5.0, 6.0, 2.0)) < 1e-9);
    assert!(arc.normal.dist(Vec3::X) < 1e-9);
    assert!(close(arc.radius, 10.0));
}

#[test]
fn move_copy_drawn_wires_mix_with_planar_curves_and_deduplicate() {
    use cad_values::Vec3;
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let curve = ids(&run(&mut s, "sketch.line", json!({"points":[[1,2],[4,2]]}))["curves"])[0].clone();
    let wire = ids(&run(&mut s, "sketch.spline3d", json!({"points":[[1,2,3],[4,6,8],[10,8,9]]}))["curves"])[0].clone();
    let point = run(&mut s, "sketch.point3d", json!({"point":[2,3,4]}))["point"].as_str().unwrap().to_owned();
    let before = sketch(&s);
    let out = run(&mut s, "sketch.move", json!({"entities":[wire,curve,point,wire],"translate":[3,-2],"copy":true}));
    assert_eq!(ids(&out["curves"]).len(), 3);
    let after = sketch(&s);
    assert_eq!(after.curves.len(), before.curves.len() + 1);
    assert_eq!(after.wires.len(), before.wires.len() + 2);
    for (original, copy) in before.wires.iter().zip(after.wires.iter().skip(2)) {
        assert_eq!(after.wires.iter().find(|w| w.id == original.id).unwrap(), original);
        assert_eq!(copy.space, original.space);
        assert_eq!(copy.arc, None);
        for (p, q) in copy.fit.iter().zip(&original.fit) {
            assert!(p.dist(*q + Vec3::new(3.0, -2.0, 0.0)) < 1e-9);
        }
    }
    let copied = &after.curves[1];
    let CurveKind::Line { a, b } = copied.kind else { panic!("expected a copied line") };
    assert!(after.point(a).unwrap().dist(Vec2::new(4.0, 0.0)) < 1e-9);
    assert!(after.point(b).unwrap().dist(Vec2::new(7.0, 0.0)) < 1e-9);
}

#[test]
fn move_copy_drawn_wire_failures_leave_the_design_and_history_unchanged() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let wire = ids(&run(&mut s, "sketch.arc3d", json!({"start":[10,0,0],"through":[0,10,0],"end":[-10,0,0]}))["curves"])[0].clone();
    let original = s.doc.to_json();
    let history = (s.undo.len(), s.redo.len());
    for params in [
        json!({"entities":[wire],"copy":true,"translate":[1e9,0]}),
        json!({"entities":[wire,"missing"],"copy":true,"translate":[1,0]}),
        json!({"entities":[],"copy":true}),
    ] {
        assert!(s.execute("sketch.move", &params).is_err());
        assert_eq!(s.doc.to_json(), original);
        assert_eq!((s.undo.len(), s.redo.len()), history);
    }
    // An unlinked reference wire has no editable fit points: Copy must not convert its
    // samples to a fitted spline and silently change the curve's shape.
    let id = s.active_sketch.unwrap();
    s.doc_mut().sketch_mut(id).unwrap().wires[0].fit.clear();
    s.doc_mut().sketch_mut(id).unwrap().wires[0].arc = None;
    s.refresh();
    let original = s.doc.to_json();
    let error = s.execute("sketch.move", &json!({"entities":[wire],"copy":true})).unwrap_err().to_string();
    assert!(error.contains("drawn 3D"), "{error}");
    assert_eq!(s.doc.to_json(), original);
    assert_eq!((s.undo.len(), s.redo.len()), history);
}

/// A construction line and its two offsets each stop at their own crossing. Trimming one
/// must never shorten the others, whatever order the three curves are picked in.
#[test]
fn trim_source_and_two_offsets_independently_in_any_order() {
    for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0,0],[40,40]], "construction": true, "connect": false, "infer": false, "ids": ["source"]}));
        let out = run(&mut s, "sketch.offset", json!({"curves": ["source"], "distance": 2, "symmetric": true, "chain": false}));
        let mut curves = vec!["source".to_string()];
        curves.extend(ids(&out["curves"]));
        assert_eq!(curves.len(), 3);
        run(&mut s, "sketch.line", json!({"points": [[-20,20],[60,20]], "connect": false, "infer": false}));
        for picked in order {
            let before = sketch(&s);
            let geometry = |sk: &solidcraft_sketch::Sketch, id: &str| sk.shape(sk.curve_index(id).unwrap()).unwrap();
            let solidcraft_sketch::Shape::Line { a, b } = geometry(&before, &curves[picked]) else { panic!("line") };
            let r = run(&mut s, "sketch.trim", json!({"curve": curves[picked], "at": [a.x + 1.0, a.y + 1.0]}));
            assert_eq!(r["sketch"]["solved"], true, "{order:?}: {r}");
            let after = sketch(&s);
            let solidcraft_sketch::Shape::Line { a: start, b: end } = geometry(&after, &curves[picked]) else { panic!("line") };
            assert!((start.y - 20.0).abs() < 1e-6 && (start.x - (20.0 + a.x - a.y)).abs() < 1e-6, "{order:?}: {start:?}");
            assert!(end.dist(b) < 1e-6, "the far end stays put: {order:?}: {end:?} {b:?}");
            for (i, id) in curves.iter().enumerate().filter(|(i, _)| *i != picked) {
                let solidcraft_sketch::Shape::Line { a: old_a, b: old_b } = geometry(&before, id) else { panic!("line") };
                let solidcraft_sketch::Shape::Line { a: new_a, b: new_b } = geometry(&after, id) else { panic!("line") };
                assert!(new_a.dist(old_a) < 1e-6 && new_b.dist(old_b) < 1e-6, "unpicked {i} changed in {order:?}: {old_a:?} -> {new_a:?}");
            }
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(
                serde_json::to_value(sketch(&s)).unwrap(),
                serde_json::to_value(before).unwrap(),
                "one undo restores the complete association"
            );
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(serde_json::to_value(sketch(&s)).unwrap(), serde_json::to_value(after).unwrap());
        }
    }
}

/// Trimming one output preserves the source, sibling association and unrelated offsets; Undo restores the full design.
#[test]
fn trimming_one_offset_line_keeps_its_source_sibling_and_other_offsets() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0,0],[40,40]], "connect": false, "infer": false, "ids": ["source"]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["source"]}));
    let out = run(&mut s, "sketch.offset", json!({"curves": ["source"], "distance": 2, "symmetric": true, "chain": false}));
    let outputs = ids(&out["curves"]);
    run(&mut s, "sketch.line", json!({"points": [[-20,20],[60,20]], "connect": false, "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[100,100],[120,100]], "connect": false, "infer": false, "ids": ["other"]}));
    let unrelated = ids(&run(&mut s, "sketch.offset", json!({"curves": ["other"], "distance": 3, "chain": false}))["curves"])[0].clone();
    let before = sketch(&s);
    let document = s.doc.to_json();
    let solidcraft_sketch::Shape::Line { a, .. } = before.shape(before.curve_index(&outputs[0]).unwrap()).unwrap() else { panic!("line") };
    let r = run(&mut s, "sketch.trim", json!({"curve": outputs[0], "at": [a.x+1.0, a.y+1.0]}));
    assert_eq!(r["sketch"]["solved"], true, "{r}");
    let after = sketch(&s);
    let solidcraft_sketch::Shape::Line { a: start, .. } = after.shape(after.curve_index(&outputs[0]).unwrap()).unwrap() else { panic!("line") };
    assert!((start.y - 20.0).abs() < 1e-6, "{start:?}");
    for id in ["source", &outputs[1], "other", &unrelated] {
        assert_eq!(after.polyline(after.curve_index(id).unwrap()), before.polyline(before.curve_index(id).unwrap()), "{id} must stay put");
    }
    assert_eq!(after.offset_distance(&outputs[1]), Some(-2.0));
    assert_eq!(after.offset_distance(&unrelated), Some(3.0));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), document, "one Undo restores the offset association as well as the trimmed end");
}

/// Deleting the driving dimension freezes its last distance; both Trim entry points must
/// still cut the output, or remove it entirely without a crossing, and undo in one step.
#[test]
fn trim_offset_after_deleting_its_dimension_keeps_the_stored_distance() {
    for distance in [2.0_f64, -3.0] {
        for path in [false, true] {
            for crossing in [false, true] {
                let mut s = new_sketch();
                run(&mut s, "sketch.line", json!({"points": [[0,0],[20,0]], "connect": false, "infer": false, "ids": ["source"]}));
                run(&mut s, "sketch.constraint.fix", json!({"entities": ["source"]}));
                let out = run(&mut s, "sketch.offset", json!({"curves": ["source"], "distance": distance, "chain": false}));
                let output = ids(&out["curves"])[0].clone();
                let parameter = out["param"].as_str().unwrap().to_string();
                run(&mut s, "parameters.change", json!({"name": parameter, "expression": "4 mm"}));
                let sk = sketch(&s);
                let dimension = sk.constraints.iter().find(|c| c.param.as_deref() == Some(&parameter)).unwrap().id.clone();
                run(&mut s, "sketch.delete", json!({"entities": [dimension]}));
                assert!(s.doc.param(&parameter).is_none());
                let before_sketch = sketch(&s);
                let stored_distance = before_sketch.offsets[0].distance;
                assert!((stored_distance.abs() - 4.0).abs() < 1e-6);
                if crossing {
                    run(&mut s, "sketch.line", json!({"points": [[10,-10],[10,10]], "connect": false, "infer": false}));
                }
                let before = s.doc.to_json();
                let request = json!({"points": [[5,stored_distance-0.5],[5,stored_distance+0.5]]});
                if path {
                    let mut preview = request.clone();
                    preview["dry_run"] = json!(true);
                    let preview = run(&mut s, "sketch.trim.path", preview);
                    assert_eq!(preview["trimmed"].as_array().unwrap().len(), 1, "{preview}");
                    assert_eq!(s.doc.to_json(), before, "preview must leave the stored association intact");
                    let result = run(&mut s, "sketch.trim.path", request);
                    assert_eq!(result["trimmed"], preview["trimmed"]);
                    assert!(result["skipped"].as_array().unwrap().is_empty());
                } else {
                    run(&mut s, "sketch.trim", json!({"curve": output, "at": [5,stored_distance]}));
                }
                let after_sketch = sketch(&s);
                assert!(after_sketch.offsets.is_empty());
                assert!(s.doc.param(&parameter).is_none(), "Trim must not resurrect the deleted parameter");
                assert_eq!(
                    after_sketch.polyline(after_sketch.curve_index("source").unwrap()),
                    before_sketch.polyline(before_sketch.curve_index("source").unwrap())
                );
                if crossing {
                    let solidcraft_sketch::Shape::Line { a, b } = after_sketch.shape(after_sketch.curve_index(&output).unwrap()).unwrap() else {
                        panic!("line")
                    };
                    assert!((a.x.min(b.x) - 10.0).abs() < 1e-6 && (a.x.max(b.x) - 20.0).abs() < 1e-6, "{a:?} {b:?}");
                    assert!((a.y - stored_distance).abs() < 1e-6 && (b.y - stored_distance).abs() < 1e-6);
                } else {
                    assert!(after_sketch.curve_index(&output).is_none(), "an uncut output must be removed completely");
                }
                let after = s.doc.to_json();
                run(&mut s, "edit.undo", json!({}));
                assert_eq!(s.doc.to_json(), before);
                run(&mut s, "edit.redo", json!({}));
                assert_eq!(s.doc.to_json(), after);
                if crossing {
                    run(&mut s, "sketch.move_point", json!({"point": format!("{output}.end"), "to": [25,stored_distance+2.0]}));
                    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
                    let state = reopened.world_state().unwrap();
                    let sk = &state.sketch(1).unwrap().sketch;
                    let solidcraft_sketch::Shape::Line { a, b } = sk.shape(sk.curve_index(&output).unwrap()).unwrap() else { panic!("line") };
                    assert!((a.y - stored_distance).abs() < 1e-6 && (b.y - stored_distance).abs() < 1e-6);
                }
            }
        }
    }
}

/// Path preview is inert; applying the same path trims all three lines at their own crossings in one undo step.
#[test]
fn trim_path_cuts_source_and_two_offsets_at_their_own_crossings() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0,0],[40,40]], "construction": true, "connect": false, "infer": false, "ids": ["source"]}));
    let out = run(&mut s, "sketch.offset", json!({"curves": ["source"], "distance": 2, "symmetric": true, "chain": false}));
    let mut curves = vec!["source".to_string()];
    curves.extend(ids(&out["curves"]));
    run(&mut s, "sketch.line", json!({"points": [[-20,20],[60,20]], "connect": false, "infer": false}));
    let before = s.doc.to_json();
    let path = json!({"points": [[15,5],[-10,5]], "dry_run": true});
    let preview = run(&mut s, "sketch.trim.path", path);
    assert_eq!(preview["trimmed"].as_array().unwrap().len(), 3, "{preview}");
    assert_eq!(s.doc.to_json(), before, "preview releases no stored associations or parameters");
    let r = run(&mut s, "sketch.trim.path", json!({"points": [[15,5],[-10,5]]}));
    assert_eq!(r["trimmed"], preview["trimmed"]);
    assert!(r["skipped"].as_array().unwrap().is_empty(), "{r}");
    let sk = sketch(&s);
    assert!(sk.offsets.is_empty());
    for id in curves {
        let solidcraft_sketch::Shape::Line { a, .. } = sk.shape(sk.curve_index(&id).unwrap()).unwrap() else { panic!("line") };
        assert!((a.y - 20.0).abs() < 1e-6, "{id}: {a:?}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before, "one undo restores all three lines and their associations");
}

#[test]
fn trim_whole_source_keeps_its_offsets_and_unrelated_associations() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0,0],[40,40]], "connect": false, "infer": false, "ids": ["source"]}));
    let out = run(&mut s, "sketch.offset", json!({"curves": ["source"], "distance": 2, "symmetric": true, "chain": false}));
    let outputs = ids(&out["curves"]);
    run(&mut s, "sketch.line", json!({"points": [[100,100],[120,100]], "connect": false, "infer": false, "ids": ["unrelated"]}));
    let other = run(&mut s, "sketch.offset", json!({"curves": ["unrelated"], "distance": 3, "chain": false}));
    let before = sketch(&s);
    let doc_before = s.doc.to_json();
    let r = run(&mut s, "sketch.trim", json!({"curve": "source", "at": [10,10]}));
    assert_eq!(r["result"]["deleted"], "source");
    assert_eq!(r["sketch"]["solved"], true);
    let sk = sketch(&s);
    assert!(sk.curve_index("source").is_none());
    assert_eq!(sk.offsets.len(), 1);
    for id in outputs {
        assert_eq!(sk.polyline(sk.curve_index(&id).unwrap()), before.polyline(before.curve_index(&id).unwrap()), "{id}");
    }
    let other_output = other["curves"][0].as_str().unwrap();
    assert_eq!(sk.offset_distance(other_output), Some(3.0));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), doc_before);
}

/// #7390: trimming a circle or arc that has an offset copy, or trimming the copy, failed with
/// "an offset source vanished or changed shape" (the source) or was refused (the copy). The trim
/// now releases the offset first, as for lines: the cut happens, the copy keeps its centre and
/// its gap to the source, that gap stays driven by the offset's parameter, and one undo puts
/// everything back.
#[test]
fn trim_cuts_a_circle_or_arc_with_an_offset_and_keeps_the_gap_driving() {
    let radius = |s: &Session, id: &str| {
        let sk = sketch(s);
        sk.radius(sk.curve_index(id).unwrap()).unwrap()
    };
    let round = |s: &Session, id: &str| {
        let sk = sketch(s);
        matches!(sk.curves[sk.curve_index(id).unwrap()].kind, CurveKind::Arc { .. } | CurveKind::Circle { .. })
    };
    let circle = || json!({"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 10}});
    let arc = || json!({"command": "sketch.arc.center_point", "params": {"center": [0, 0], "start": [10, 0], "end": [-10, 0]}});
    // The circles lose their lower half; the arcs (the upper half) the piece at their start,
    // below the line at y = 5 (it crosses the source at 30° and the copy at about 24.6°).
    for (source, cutter, at_source, at_copy) in
        [(circle(), [[-20.0, 0.0], [20.0, 0.0]], [0.0, -10.0], [0.0, -12.0]), (arc(), [[-20.0, 5.0], [20.0, 5.0]], [9.659, 2.588], [11.818, 2.084])]
    {
        for trim_copy_first in [false, true] {
            let mut s = new_sketch();
            let src = ids(&run(&mut s, source["command"].as_str().unwrap(), source["params"].clone())["curves"])[0].clone();
            let offset = run(&mut s, "sketch.offset", json!({"curves": [src], "distance": "2 mm", "side": [0, 30], "chain": false}));
            let copy = ids(&offset["curves"])[0].clone();
            let parameter = offset["param"].as_str().unwrap().to_string();
            assert!((radius(&s, &copy) - 12.0).abs() < 1e-7, "{source}: the copy is outside");
            run(&mut s, "sketch.line", json!({"points": cutter, "connect": false, "infer": false}));
            let before = s.doc.to_json();
            let picks = if trim_copy_first { [(&copy, at_copy), (&src, at_source)] } else { [(&src, at_source), (&copy, at_copy)] };
            for (n, (id, at)) in picks.into_iter().enumerate() {
                let r = run(&mut s, "sketch.trim", json!({"curve": id, "at": at}));
                assert_eq!(r["sketch"]["solved"], json!(true), "{source} {id}: {r}");
                if n == 0 {
                    assert_eq!(ids(&r["result"]["offset_released"]), std::slice::from_ref(&copy), "{source} {id}: {r}");
                    assert!(sketch(&s).offsets.is_empty(), "{source}: the association is released");
                    let undone = s.doc.to_json();
                    run(&mut s, "edit.undo", json!({}));
                    assert_eq!(s.doc.to_json(), before, "{source} {id}: one undo restores the offset");
                    run(&mut s, "edit.redo", json!({}));
                    assert_eq!(s.doc.to_json(), undone);
                }
                assert!(round(&s, &src) && round(&s, &copy), "{source} {id}: both stay round");
                assert!((radius(&s, &copy) - radius(&s, &src) - 2.0).abs() < 1e-7, "{source} {id}: the gap is kept");
            }
            let sk = sketch(&s);
            for id in [&src, &copy] {
                let CurveKind::Arc { c: centre, .. } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("{source} {id}: cut into an arc") };
                assert!(sk.points[centre].pos.dist(Vec2::ZERO) < 1e-7, "{source} {id}: the centre stays");
            }
            run(&mut s, "parameters.change", json!({"name": parameter, "expression": "3 mm"}));
            assert!((radius(&s, &copy) - radius(&s, &src) - 3.0).abs() < 1e-7, "{source}: the parameter still drives the gap");
        }
    }
}

/// Deleting a curve that an offset follows was refused ("offset source vanished"), though Trim
/// takes the same whole curve away. Delete now releases the offset: its curves stay where they are
/// as ordinary geometry, and undo, redo and reopening agree.
#[test]
fn deleting_a_source_of_an_offset_keeps_the_copies_as_ordinary_curves() {
    let cases = [
        (
            "a chain of lines",
            "sketch.line",
            json!({"points": [[0, 0], [20, 0], [20, 10], [0, 10]], "closed": true, "ids": ["a", "b", "c", "d"]}),
            4,
            false,
        ),
        ("a line", "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["a"]}), 1, false),
        ("a line by its end point", "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["a"]}), 1, true),
        ("a circle", "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "a"}), 1, false),
        ("an arc", "sketch.arc.center_point", json!({"center": [0, 0], "start": [5, 0], "end": [0, 5], "id": "a"}), 1, false),
    ];
    for (name, command, draw, copies, by_point) in cases {
        let mut s = new_sketch();
        run(&mut s, command, draw);
        let made = ids(&run(&mut s, "sketch.offset", json!({"curves": ["a"], "distance": 2, "param": "gap"}))["curves"]);
        assert_eq!(made.len(), copies, "{name}");
        let id = s.active_sketch.unwrap();
        let drawn = |s: &Session| s.world_state().unwrap().sketch(id).unwrap().sketch.clone();
        let shape = |s: &Session| -> Vec<Vec2> {
            let sk = drawn(s);
            made.iter()
                .flat_map(|copy| {
                    let c = sk.curve_index(copy).unwrap();
                    let mut v: Vec<Vec2> = sk.curves[c].kind.point_ids().into_iter().filter_map(|p| sk.point(p)).collect();
                    v.push(Vec2::new(sk.radius(c).unwrap_or(0.0), 0.0));
                    v
                })
                .collect()
        };
        let (before, at) = (s.doc.to_json(), shape(&s));
        let target = if by_point {
            let sk = drawn(&s);
            let end = sk.curves[sk.curve_index("a").unwrap()].kind.point_ids()[0];
            sk.points[end].id.clone()
        } else {
            "a".to_string()
        };
        let r = run(&mut s, "sketch.delete", json!({"entities": [target]}));
        assert_eq!(r["sketch"]["solved"], json!(true), "{name}: {r}");
        let check = |s: &Session, tag: &str| {
            let sk = drawn(s);
            assert!(sk.curve_index("a").is_none() && sk.offsets.is_empty(), "{name} {tag}: the source is gone and the offset released");
            let now = shape(s);
            assert!(at.len() == now.len() && at.iter().zip(&now).all(|(x, y)| x.dist(*y) < 1e-9), "{name} {tag}: the copies stay where they were");
        };
        check(&s, "deleted");
        let after = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "{name}: one undo restores the offset");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), after, "{name}: redo");
        check(&Session::new(solidcraft_doc::Document::from_json(&after).unwrap()), "reopened");
    }
}

/// A curve and its copy deleted together, as a cut does: the copy's dimension goes with the
/// released offset, while another offset of the sketch stays driven.
#[test]
fn deleting_a_source_and_its_offset_copy_together_leaves_other_offsets_driven() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 0], "radius": 5, "id": "c"}));
    let made = ids(&run(&mut s, "sketch.offset", json!({"curves": ["a"], "distance": 2, "param": "gap"}))["curves"]);
    run(&mut s, "sketch.offset", json!({"curves": ["c"], "distance": 1, "param": "rim"}));
    let id = s.active_sketch.unwrap();
    let mut gone = vec!["a".to_string()];
    gone.extend(made);
    run(&mut s, "sketch.delete", json!({"entities": gone}));
    let sk = s.world_state().unwrap().sketch(id).unwrap().sketch.clone();
    assert_eq!(sk.offsets.len(), 1);
    assert_eq!(sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::OffsetDistance { .. })).count(), 1);
}

/// #26522: a trim that takes a whole source of an offset mixing lines with arcs, or a whole
/// curve of a copy that has an offset of its own, failed with "offset source vanished".
#[test]
fn trim_removes_a_whole_curve_that_feeds_a_line_and_arc_offset() {
    for (curve, at) in [("l2", [0.0, 0.0]), ("a1", [20.0, 0.0]), ("l5", [-2.0, 0.0])] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[10, 10], [0, 10], [0, -10], [10, -10]], "ids": ["l1", "l2", "l3"]}));
        run(&mut s, "sketch.arc.center_point", json!({"center": [10, 0], "start": [10, -10], "end": [10, 10]}));
        let first = ids(&run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": 2, "side": [30, 0]}))["curves"]);
        run(&mut s, "sketch.offset", json!({"curves": [first[0]], "distance": 2, "side": [30, 0]}));
        assert!(sketch(&s).curve_index(curve).is_some(), "{curve}: {first:?}");
        let before = s.doc.to_json();
        let r = run(&mut s, "sketch.trim", json!({"curve": curve, "at": at}));
        assert_eq!(r["result"]["deleted"], json!(curve), "{r}");
        assert!(sketch(&s).curve_index(curve).is_none(), "{curve}");
        sketch(&s).validate_offset_topologies().unwrap();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "{curve}: one undo restores it");
    }
}

/// #32822: Trim and Trim Along Path must release every offset association referencing the trimmed
/// source (symmetric or repeated convex offsets, mixed convex + analytic, mixed free-form chain +
/// analytic, and symmetric free-form chains) instead of stopping after the first one.
#[test]
fn trim_releases_all_symmetric_and_mixed_offsets_on_trimmed_source() {
    let rounded_rect = || {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        for (a, b) in [("l1", "l2"), ("l2", "l3"), ("l3", "l4"), ("l4", "l1")] {
            run(&mut s, "sketch.fillet", json!({"a": a, "b": b, "radius": 3}));
        }
        s
    };

    // 1. Symmetric topology-aware convex offset: whole-curve trim, partial trim, and trim.path.
    for mode in ["whole", "partial", "path"] {
        let mut s = rounded_rect();
        let out = ids(&run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": "1", "symmetric": true, "chain": true}))["curves"]);
        assert_eq!(sketch(&s).offsets.len(), 2, "{mode}: symmetric convex offset makes two records");
        assert_eq!(out.len(), 16, "{mode}");
        if mode == "partial" {
            run(&mut s, "sketch.line", json!({"points": [[20, -10], [20, 30]], "connect": false, "infer": false}));
        }
        let before = s.doc.to_json();
        let before_polys: Vec<_> = {
            let sk = sketch(&s);
            out.iter().map(|id| sk.polyline(sk.curve_index(id).unwrap())).collect()
        };
        let released = match mode {
            "whole" => {
                let r = run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [20, 0]}));
                assert_eq!(r["result"]["deleted"], json!("l1"), "{r}");
                ids(&r["result"]["offset_released"])
            }
            "partial" => {
                let r = run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [10, 0]}));
                assert_eq!(r["result"]["trimmed"], json!("l1"), "{r}");
                ids(&r["result"]["offset_released"])
            }
            _ => {
                let preview = run(&mut s, "sketch.trim.path", json!({"points": [[20, -0.4], [20, 0.4]], "dry_run": true}));
                assert_eq!(s.doc.to_json(), before, "preview must leave sketch unchanged");
                let r = run(&mut s, "sketch.trim.path", json!({"points": [[20, -0.4], [20, 0.4]]}));
                assert_eq!(r["trimmed"], preview["trimmed"]);
                assert!(r["skipped"].as_array().unwrap().is_empty(), "{r}");
                ids(&r["trimmed"][0]["offset_released"])
            }
        };
        let mut expected = out.clone();
        expected.sort();
        assert_eq!(released, expected, "{mode}: both symmetric offset boundaries are reported released");
        let sk = sketch(&s);
        assert!(sk.offsets.is_empty(), "{mode}: both topology associations are released");
        assert!(sk.constraints.iter().all(|c| !matches!(c.kind, ConstraintKind::OffsetDistance { .. })), "{mode}");
        for (id, want) in out.iter().zip(&before_polys) {
            assert_eq!(&sk.polyline(sk.curve_index(id).unwrap()), want, "{mode}: {id} keeps its shape");
        }
        let after = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "{mode}: one undo restores both associations");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), after, "{mode}: redo");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&after).unwrap());
        assert!(reopened.world_state().unwrap().sketch(1).unwrap().sketch.offsets.is_empty(), "{mode}: reopened");
    }

    // 2. Topology-aware convex offset + ordinary single-line analytic offset on the same line.
    let mut s = rounded_rect();
    let convex = ids(&run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": "1", "side": [20, 10], "chain": true}))["curves"]);
    let single = ids(&run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": "5", "side": [20, -10], "chain": false}))["curves"]);
    assert_eq!(sketch(&s).offsets.len(), 2);
    let before = s.doc.to_json();
    let r = run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [20, 0]}));
    assert_eq!(r["result"]["deleted"], json!("l1"), "{r}");
    let mut expected = [convex, single].concat();
    expected.sort();
    assert_eq!(ids(&r["result"]["offset_released"]), expected);
    assert!(sketch(&s).offsets.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);

    // 3. Free-form chain offset + ordinary analytic offset on the same line.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[20, 0], [35, 10], [50, 0]]}));
    let chain_out = ids(&run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": "2", "side": [10, 10], "chain": true}))["curves"]);
    let line_out = ids(&run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": "4", "side": [10, -10], "chain": false}))["curves"]);
    assert_eq!(sketch(&s).freeform_chain_offsets.len(), 1);
    assert_eq!(sketch(&s).offsets.len(), 1);
    let before = s.doc.to_json();
    let r = run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [10, 0]}));
    assert_eq!(r["result"]["deleted"], json!("l1"), "{r}");
    let mut expected = [chain_out, line_out].concat();
    expected.sort();
    assert_eq!(ids(&r["result"]["offset_released"]), expected);
    assert!(sketch(&s).freeform_chain_offsets.is_empty());
    assert!(sketch(&s).offsets.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);

    // 4. Symmetric free-form chain offsets: partial trim disconnecting the line from the spline.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[20, 0], [35, 10], [50, 0]]}));
    let sym_out = ids(&run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": "2", "symmetric": true, "chain": true}))["curves"]);
    assert_eq!(sketch(&s).freeform_chain_offsets.len(), 2);
    run(&mut s, "sketch.line", json!({"points": [[10, -10], [10, 10]], "connect": false, "infer": false}));
    let before = s.doc.to_json();
    let r = run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [15, 0]}));
    assert_eq!(r["result"]["trimmed"], json!("l1"), "{r}");
    let mut expected = sym_out.clone();
    expected.sort();
    assert_eq!(ids(&r["result"]["offset_released"]), expected);
    assert!(sketch(&s).freeform_chain_offsets.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// #32822: an analytic offset with corner rounds (#8107, `outputs.len() > sources.len()`) is
/// released into ordinary geometry when Trim removes a source curve or detaches the corner where
/// the round sits, while a trim on a free end that leaves the corner intact keeps the offset.
#[test]
fn trim_releases_corner_round_offset_when_source_goes_or_corner_detaches() {
    let open_corner = || {
        let mut s = new_sketch();
        run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [5, 0], "end": [-5, 0]}));
        run(&mut s, "sketch.line", json!({"points": [[-5, 0], [-20, 0]]}));
        let out = ids(&run(&mut s, "sketch.offset", json!({"curves": ["a1"], "distance": "3.5", "side": [0, 0], "chain": true}))["curves"]);
        assert_eq!(sketch(&s).offsets.len(), 1);
        assert!(sketch(&s).offsets[0].outputs.len() > sketch(&s).offsets[0].sources.len(), "offset must include a corner round: {out:?}");
        (s, out)
    };

    // Whole-curve trim on line, on arc, and via trim.path.
    for (label, use_path, curve, at) in
        [("whole_line", false, "l1", [-12.0, 0.0]), ("whole_arc", false, "a1", [0.0, 5.0]), ("trim_path_line", true, "l1", [-12.0, 0.0])]
    {
        let (mut s, out) = open_corner();
        let before = s.doc.to_json();
        let before_polys: Vec<_> = {
            let sk = sketch(&s);
            out.iter().map(|id| sk.polyline(sk.curve_index(id).unwrap())).collect()
        };
        let released = if use_path {
            let r = run(&mut s, "sketch.trim.path", json!({"points": [[-12, -1], [-12, 1]]}));
            assert!(r["skipped"].as_array().unwrap().is_empty(), "{label}: {r}");
            ids(&r["trimmed"][0]["offset_released"])
        } else {
            let r = run(&mut s, "sketch.trim", json!({"curve": curve, "at": at}));
            assert_eq!(r["result"]["deleted"], json!(curve), "{label}: {r}");
            ids(&r["result"]["offset_released"])
        };
        let mut expected = out.clone();
        expected.sort();
        assert_eq!(released, expected, "{label}");
        let sk = sketch(&s);
        assert!(sk.offsets.is_empty(), "{label}");
        assert!(sk.curve_index(curve).is_none(), "{label}");
        for (id, want) in out.iter().zip(&before_polys) {
            assert_eq!(&sk.polyline(sk.curve_index(id).unwrap()), want, "{label}: {id} keeps its shape");
        }
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "{label}: undo restores the corner-round offset");
    }

    // Partial trim detaching the line or arc from the corner at (-5, 0) releases the offset.
    for (label, cutter, curve, at) in
        [("detach_line", [[-12.0, -10.0], [-12.0, 10.0]], "l1", [-8.0, 0.0]), ("detach_arc", [[0.0, 0.0], [0.0, 10.0]], "a1", [-3.5, 3.5])]
    {
        let (mut s, out) = open_corner();
        run(&mut s, "sketch.line", json!({"points": cutter, "connect": false, "infer": false}));
        let before = s.doc.to_json();
        let r = run(&mut s, "sketch.trim", json!({"curve": curve, "at": at}));
        assert_eq!(r["result"]["trimmed"], json!(curve), "{label}: {r}");
        let mut expected = out.clone();
        expected.sort();
        assert_eq!(ids(&r["result"]["offset_released"]), expected, "{label}");
        assert!(sketch(&s).offsets.is_empty(), "{label}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "{label}: undo restores the corner-round offset");
    }

    // Partial trim on the far free end of l1 keeps the corner round intact and stays associative.
    let (mut s, _) = open_corner();
    run(&mut s, "sketch.line", json!({"points": [[-12, -10], [-12, 10]], "connect": false, "infer": false}));
    let r = run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [-16, 0]}));
    assert_eq!(r["result"]["trimmed"], json!("l1"), "{r}");
    assert!(ids(&r["result"]["offset_released"]).is_empty());
    assert_eq!(sketch(&s).offsets.len(), 1, "far-end trim keeps the corner-round offset associative");

    // Closed loop (3+ curves) with a corner round: whole-curve trim must not fail with "offset source vanished".
    let mut s = new_sketch();
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [5, 0], "end": [-5, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[-5, 0], [-20, 0], [-20, -20], [5, -20], [5, 0]]}));
    let out = ids(&run(&mut s, "sketch.offset", json!({"curves": ["a1"], "distance": "3.5", "side": [0, -1], "chain": true}))["curves"]);
    assert!(sketch(&s).offsets[0].outputs.len() > sketch(&s).offsets[0].sources.len());
    let before = s.doc.to_json();
    let r = run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [-12, 0]}));
    assert_eq!(r["result"]["deleted"], json!("l1"), "{r}");
    let mut expected = out;
    expected.sort();
    assert_eq!(ids(&r["result"]["offset_released"]), expected);
    assert!(sketch(&s).offsets.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// #32822: trimming an ellipse that feeds one or more certified `freeform_offsets` releases those
/// associations into ordinary free splines instead of failing with "offset source vanished".
#[test]
fn trim_releases_certified_freeform_offsets_on_trimmed_ellipse() {
    for (label, symmetric, partial) in [("single_whole", false, false), ("single_partial", false, true), ("symmetric_whole", true, false)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 5}));
        let out = ids(&run(&mut s, "sketch.offset", json!({"curves": ["e1"], "distance": -1, "symmetric": symmetric, "chain": false}))["curves"]);
        assert_eq!(sketch(&s).freeform_offsets.len(), if symmetric { 2 } else { 1 }, "{label}");
        if partial {
            run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0]], "connect": false, "infer": false}));
        }
        let before = s.doc.to_json();
        let before_polys: Vec<_> = {
            let sk = sketch(&s);
            out.iter().map(|id| sk.polyline(sk.curve_index(id).unwrap())).collect()
        };
        let at = if partial { [0.0, 5.0] } else { [10.0, 0.0] };
        let r = run(&mut s, "sketch.trim", json!({"curve": "e1", "at": at}));
        let mut expected = out.clone();
        expected.sort();
        assert_eq!(ids(&r["result"]["offset_released"]), expected, "{label}: {r}");
        let sk = sketch(&s);
        assert!(sk.freeform_offsets.is_empty(), "{label}");
        assert!(sk.constraints.iter().all(|c| !matches!(c.kind, ConstraintKind::OffsetDistance { .. })), "{label}");
        for (id, want) in out.iter().zip(&before_polys) {
            let ci = sk.curve_index(id).unwrap();
            assert_eq!(&sk.polyline(ci), want, "{label}: {id} keeps its shape");
            assert!(sk.curves[ci].kind.point_ids().iter().all(|p| !sk.points[*p].fixed), "{label}: {id} points are unfixed");
        }
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "{label}: undo restores the ellipse and offset");
    }

    // Parameter-driven distance edit before Trim must materialize the updated offset points before
    // releasing the association, rather than snapping back to stale stored coordinates.
    let mut s = new_sketch();
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [10, 0], "minor_radius": 5}));
    let made = run(&mut s, "sketch.offset", json!({"curves": ["e1"], "distance": -1, "chain": false}));
    let out = ids(&made["curves"])[0].clone();
    let param = made["param"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": param, "expression": 3}));
    let before = s.doc.to_json();
    let r = run(&mut s, "sketch.trim", json!({"curve": "e1", "at": [10, 0]}));
    assert_eq!(ids(&r["result"]["offset_released"]), std::slice::from_ref(&out), "{r}");
    let sk = sketch(&s);
    assert!(sk.freeform_offsets.is_empty());
    let first = sk.exact_segs(sk.curve_index(&out).unwrap()).unwrap()[0].point_at(0.0);
    assert!(first.dist(Vec2::new(13.0, 0.0)) < 1e-6, "released offset must keep updated distance 3 (got {first:?})");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

/// #32822: when Trim or Trim Along Path releases symmetric topology-aware offsets whose boundary is
/// referenced by a downstream feature (`ProfileSel::OffsetBoundaries`), those profile selections
/// are frozen to their current curves before the associations are removed so recompute succeeds.
#[test]
fn trim_freezes_downstream_offset_boundary_profiles_before_releasing() {
    for use_path in [false, true] {
        let mut s = new_sketch();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        for (a, b) in [("l1", "l2"), ("l2", "l3"), ("l3", "l4"), ("l4", "l1")] {
            run(&mut s, "sketch.fillet", json!({"a": a, "b": b, "radius": 3}));
        }
        run(&mut s, "sketch.offset", json!({"curves": ["l1"], "distance": "1", "symmetric": true, "chain": true}));
        assert_eq!(sketch(&s).offsets.len(), 2);
        let sk_id = s.active_sketch.unwrap();
        // Find the inner offset profile (the only hole-free region: bounded solely by the inner convex offset).
        let inner_idx = {
            let st = s.world_state().unwrap();
            let ss = st.sketch(sk_id).unwrap();
            ss.profiles.iter().position(|p| p.hole_curves.is_empty()).unwrap()
        };
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": sk_id, "profiles": [inner_idx], "distance": 5}));
        let has_offset_boundary =
            s.doc.features.iter().any(|f| {
                matches!(&f.kind, solidcraft_doc::FeatureKind::Extrude { profiles: solidcraft_doc::ProfileSel::OffsetBoundaries { .. }, .. })
            });
        assert!(has_offset_boundary, "path {use_path}: extrude must store ProfileSel::OffsetBoundaries");
        let volume_before = solidcraft_kernel::measure(&s.world_state().unwrap().bodies[0].body).unwrap().volume;
        assert!(volume_before > 0.0);

        run(&mut s, "sketch.edit", json!({"sketch": sk_id}));
        if use_path {
            let r = run(&mut s, "sketch.trim.path", json!({"points": [[20, -0.4], [20, 0.4]]}));
            assert!(r["skipped"].as_array().unwrap().is_empty(), "{r}");
        } else {
            let r = run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [20, 0]}));
            assert_eq!(r["result"]["deleted"], json!("l1"), "{r}");
        }
        assert!(sketch(&s).offsets.is_empty(), "path {use_path}: both offset associations released");
        run(&mut s, "sketch.finish", json!({}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert!(errors.is_empty(), "path {use_path}: downstream extrude must recompute cleanly: {errors:?}");
        let st = s.world_state().unwrap();
        let volume_after = solidcraft_kernel::measure(&st.bodies[0].body).unwrap().volume;
        assert!((volume_after - volume_before).abs() < 1e-3, "path {use_path}: {volume_after} vs {volume_before}");
    }
}

/// #8074: trimming a piece of an offset's copy was refused ("`l3` is an offset, and its ends
/// follow its source curves") whenever the copy came from more than one curve, which is the usual
/// case: Offset takes the connected outline. The trim now releases the whole copy first, as a
/// fillet at its corner does: each piece keeps following its source at the offset's distance,
/// still driven by the offset's parameter, and one undo puts the association back. Trim Along
/// Path does the same. A copy mixing lines with an arc is released too. #8921 asked for exactly
/// this (Trim on a line of an offset outline breaks the association instead of refusing); the
/// rounded rectangle at the end is that case.
#[test]
fn trim_cuts_a_piece_of_an_offset_copy_made_from_several_curves() {
    let line = |s: &Session, id: &str| {
        let sk = sketch(s);
        match sk.shape(sk.curve_index(id).unwrap()).unwrap() {
            solidcraft_sketch::Shape::Line { a, b } => (a, b),
            other => panic!("{id}: {other:?}"),
        }
    };
    let near = |p: Vec2, x: f64, y: f64| p.dist(Vec2::new(x, y)) < 1e-7;
    // A line's two ends, the one with the smaller x (then y) first.
    let ends = |a: Vec2, b: Vec2| if (a.x, a.y) <= (b.x, b.y) { (a, b) } else { (b, a) };
    for path in [false, true] {
        // An L of two lines, offset 3 mm inside: l3 runs along y = 3 and l4 along x = 17, meeting
        // at (17, 3). A line at x = 10 crosses l3, and the piece left of it is trimmed away.
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 20]], "ids": ["l1", "l2"]}));
        // Fixed, so the released copy has one place for each distance (free sources could turn).
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1", "l2"]}));
        let offset = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2"], "distance": "3 mm", "side": [10, 10]}));
        let out = ids(&offset["curves"]);
        assert_eq!(out, ["l3", "l4"], "{offset}");
        let parameter = offset["param"].as_str().unwrap().to_string();
        run(&mut s, "sketch.line", json!({"points": [[10, -10], [10, 10]], "connect": false, "infer": false}));
        let sources = (line(&s, "l1"), line(&s, "l2"));
        let before = s.doc.to_json();
        let released = if path {
            let r = run(&mut s, "sketch.trim.path", json!({"points": [[5, 2], [5, 4]]}));
            assert!(r["skipped"].as_array().unwrap().is_empty(), "{r}");
            ids(&r["trimmed"][0]["offset_released"])
        } else {
            let r = run(&mut s, "sketch.trim", json!({"curve": "l3", "at": [5, 3]}));
            assert_eq!(r["sketch"]["solved"], json!(true), "{r}");
            ids(&r["result"]["offset_released"])
        };
        let mut released = released;
        released.sort();
        assert_eq!(released, out, "path {path}: the whole copy is released");
        assert!(sketch(&s).offsets.is_empty(), "path {path}");
        let (a, b) = ends(line(&s, "l3").0, line(&s, "l3").1);
        assert!(near(a, 10.0, 3.0) && near(b, 17.0, 3.0), "path {path}: l3 runs from the cut to the corner: {a:?} {b:?}");
        let (a, b) = ends(line(&s, "l4").0, line(&s, "l4").1);
        assert!(near(a, 17.0, 3.0) && near(b, 17.0, 20.0), "path {path}: l4 stays: {a:?} {b:?}");
        assert_eq!((line(&s, "l1"), line(&s, "l2")), sources, "path {path}: the sources stay");
        // The offset's parameter still sets how far the copy stands from the L.
        run(&mut s, "parameters.change", json!({"name": parameter, "expression": "4 mm"}));
        let (a, b) = line(&s, "l3");
        assert!((a.y - 4.0).abs() < 1e-7 && (b.y - 4.0).abs() < 1e-7, "path {path}: {a:?} {b:?}");
        let (a, b) = line(&s, "l4");
        assert!((a.x - 16.0).abs() < 1e-7 && (b.x - 16.0).abs() < 1e-7, "path {path}: {a:?} {b:?}");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "path {path}: one undo per step puts the offset back");
    }

    // A rectangle with a rounded corner, offset 2 mm outside: lines and an arc. Trimming the
    // bottom line of the copy releases all of it, and the arc keeps its 2 mm gap.
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let rounded = run(&mut s, "sketch.fillet", json!({"point": "l2.end", "radius": "5 mm"}));
    let source_arc = ids(&rounded["curves"])[0].clone();
    let chain: Vec<String> = sketch(&s).curves.iter().map(|c| c.id.clone()).collect();
    let offset = run(&mut s, "sketch.offset", json!({"curves": chain, "distance": "2 mm", "side": [-5, -5]}));
    let out = ids(&offset["curves"]);
    let parameter = offset["param"].as_str().unwrap().to_string();
    let sk = sketch(&s);
    let output_arc = out.iter().find(|id| matches!(sk.curves[sk.curve_index(id).unwrap()].kind, CurveKind::Arc { .. })).unwrap().clone();
    let bottom = out
        .iter()
        .find(|id| matches!(sk.shape(sk.curve_index(id).unwrap()).unwrap(), solidcraft_sketch::Shape::Line { a, b } if (a.y + 2.0).abs() < 1e-7 && (b.y + 2.0).abs() < 1e-7))
        .unwrap()
        .clone();
    run(&mut s, "sketch.line", json!({"points": [[20, -10], [20, -1]], "connect": false, "infer": false}));
    let r = run(&mut s, "sketch.trim", json!({"curve": bottom, "at": [30, -2]}));
    assert_eq!(r["sketch"]["solved"], json!(true), "{r}");
    assert_eq!(ids(&r["result"]["offset_released"]).len(), out.len(), "{r}");
    assert!(sketch(&s).offsets.is_empty());
    let (a, b) = line(&s, &bottom);
    let (a, b) = ends(a, b);
    assert!(near(a, -2.0, -2.0) && near(b, 20.0, -2.0), "{a:?} {b:?}");
    let gap = |s: &Session| {
        let sk = sketch(s);
        sk.radius(sk.curve_index(&output_arc).unwrap()).unwrap() - sk.radius(sk.curve_index(&source_arc).unwrap()).unwrap()
    };
    assert!((gap(&s) - 2.0).abs() < 1e-7, "{}", gap(&s));
    run(&mut s, "parameters.change", json!({"name": parameter, "expression": "3 mm"}));
    assert!((gap(&s) - 3.0).abs() < 1e-7, "{}", gap(&s));
}

#[test]
fn trim_offset_circle_and_source_releases_association_and_cuts() {
    let mut s = new_sketch();
    let circle = run(&mut s, "sketch.circle.two_point", json!({"p0": [0, 0], "p1": [20, 0]}));
    let c = ids(&circle["curves"])[0].clone();
    let offset = run(&mut s, "sketch.offset", json!({"curves": [c], "distance": "2 mm"}));
    let copy = ids(&offset["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[-10, 5], [30, 5]], "connect": false, "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[-10, -5], [30, -5]], "connect": false, "infer": false}));
    let r1 = s.execute("sketch.trim", &json!({"curve": c, "at": [10, 10]}));
    assert!(r1.is_ok(), "trimming offset circle source succeeds: {r1:?}");
    let r2 = s.execute("sketch.trim", &json!({"curve": copy, "at": [10, 12]}));
    assert!(r2.is_ok(), "trimming offset circle copy succeeds: {r2:?}");
}

#[test]
fn trim_topology_offset_copy_and_source_releases_association_and_cuts() {
    // Trimming the copy releases the association and cuts the piece
    let mut s = new_sketch();
    let rect = run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [10, 10]}));
    let rect_curves = ids(&rect["curves"]);
    let offset = run(&mut s, "sketch.offset", json!({"curves": rect_curves, "distance": "2 mm"}));
    let copy = ids(&offset["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0]], "connect": false, "infer": false}));
    let r = s.execute("sketch.trim", &json!({"curve": copy, "at": [12, 5]}));
    assert!(r.is_ok(), "trimming offset copy succeeds: {r:?}");
    let r = r.unwrap();
    assert_eq!(r["sketch"]["solved"], json!(true));
    assert!(sketch(&s).offsets.is_empty(), "offset association was released");

    // Trimming the source of a topology offset also cleanly releases and cuts
    let mut s = new_sketch();
    let rect = run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [10, 10]}));
    let rect_curves = ids(&rect["curves"]);
    let src = rect_curves[0].clone();
    run(&mut s, "sketch.offset", json!({"curves": rect_curves, "distance": "2 mm"}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [20, 0]], "connect": false, "infer": false}));
    let r = s.execute("sketch.trim", &json!({"curve": src, "at": [10, 5]}));
    assert!(r.is_ok(), "trimming offset source succeeds: {r:?}");
    let r = r.unwrap();
    assert_eq!(r["sketch"]["solved"], json!(true));
    assert!(sketch(&s).offsets.is_empty(), "offset association was released");
}

/// All pick orders retain driving distances through repeated trims, dragging, parameter edits and native reload.
#[test]
fn trim_keeps_offset_distances_driving_after_trims_drag_and_reopen() {
    let verify = |s: &Session, distance: f64, parameter: &str| {
        let state = s.world_state().unwrap();
        let sk = &state.sketch(1).unwrap().sketch;
        let solidcraft_sketch::Shape::Line { a, b } = sk.shape(sk.curve_index("source").unwrap()).unwrap() else { panic!("source line") };
        let dir = (b - a).normalized().unwrap();
        for (id, sign) in [("l1", 1.0), ("l2", -1.0)] {
            let solidcraft_sketch::Shape::Line { a: p, b: q } = sk.shape(sk.curve_index(id).unwrap()).unwrap() else { panic!("offset line") };
            assert!(dir.cross((q - p).normalized().unwrap()).abs() < 1e-6, "{id} is parallel");
            for point in [p, q] {
                assert!((dir.cross(point - a) - sign * distance).abs() < 1e-6, "{id}: {point:?}, distance {distance}");
            }
        }
        assert!(s.doc.param(parameter).is_some(), "the original driving offset parameter remains");
        assert_eq!(sk.constraints.iter().filter(|c| c.param.as_deref() == Some(parameter)).count(), 2, "both sides retain their dimensions");
        assert!(state.sketch(1).unwrap().report.ok());
    };
    for order in [
        ["source", "l1", "l2"],
        ["source", "l2", "l1"],
        ["l1", "source", "l2"],
        ["l1", "l2", "source"],
        ["l2", "source", "l1"],
        ["l2", "l1", "source"],
    ] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points":[[0,0],[40,40]],"construction":true,"connect":false,"infer":false,"ids":["source"]}));
        let out = run(&mut s, "sketch.offset", json!({"curves":["source"],"distance":2,"symmetric":true,"chain":false}));
        let parameter = out["param"].as_str().unwrap().to_string();
        let cutter =
            run(&mut s, "sketch.line", json!({"points":[[-20,20],[60,20]],"connect":false,"infer":false}))["curves"][0].as_str().unwrap().to_string();
        for id in order {
            let sk = sketch(&s);
            let solidcraft_sketch::Shape::Line { a, .. } = sk.shape(sk.curve_index(id).unwrap()).unwrap() else { panic!("line") };
            run(&mut s, "sketch.trim", json!({"curve":id,"at":[a.x+1.0,a.y+1.0]}));
            verify(&s, 2.0, &parameter);
        }
        // A second end trim must reattach the existing distance witness to the retained line.
        let second_cutter =
            run(&mut s, "sketch.line", json!({"points":[[-20,25],[60,25]],"connect":false,"infer":false}))["curves"][0].as_str().unwrap().to_string();
        for id in order {
            let sk = sketch(&s);
            let solidcraft_sketch::Shape::Line { a, .. } = sk.shape(sk.curve_index(id).unwrap()).unwrap() else { panic!("line") };
            run(&mut s, "sketch.trim", json!({"curve":id,"at":[a.x+1.0,a.y+1.0]}));
            verify(&s, 2.0, &parameter);
        }
        run(&mut s, "sketch.constraint.fix", json!({"entities":["source",cutter,second_cutter]}));
        run(&mut s, "sketch.move_point", json!({"point":"l1.end","to":[55,25]}));
        verify(&s, 2.0, &parameter);
        run(&mut s, "parameters.change", json!({"name":parameter,"expression":"3 mm"}));
        verify(&s, 3.0, &parameter);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        verify(&reopened, 3.0, &parameter);
        run(&mut reopened, "parameters.change", json!({"name":parameter,"expression":"4 mm"}));
        verify(&reopened, 4.0, &parameter);
        run(&mut reopened, "edit.undo", json!({}));
        verify(&reopened, 3.0, &parameter);
    }
}

/// Breaking a piece again where it was already broken adds nothing: no zero-length piece and
/// no new constraints, however often it is clicked.
#[test]
fn breaking_again_where_a_curve_was_broken_adds_nothing() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}))["curves"])[0].clone();
    // A circle tangent to A (as the slot's end arc is to its side): a tangent touch is a double
    // root, found as two cuts a hair apart.
    let x = 20.0 / 3.0 + 0.123_456_789;
    run(&mut s, "sketch.circle.center", json!({"center": [x, 3.0], "radius": 3.0}));
    run(&mut s, "sketch.dimension", json!({"entities": [a.clone()], "value": 20}));
    run(&mut s, "sketch.break", json!({"curve": a, "at": [5, 0]}));
    let count = |s: &Session| {
        let k = sketch(s);
        (k.curves.len(), k.constraints.len())
    };
    let first = count(&s);
    let shown = |s: &Session| {
        let k = sketch(s);
        k.curves
            .iter()
            .map(|c| match c.kind {
                CurveKind::Line { a, b } => format!("line {:?}-{:?}", k.point(a), k.point(b)),
                _ => "other".into(),
            })
            .collect::<Vec<_>>()
    };
    eprintln!("after the first break: {:?}", shown(&s));
    for _ in 0..5 {
        let k = sketch(&s);
        let left = k
            .curves
            .iter()
            .find(|c| {
                matches!(c.kind, CurveKind::Line { .. })
                    && k.shape(k.curve_index(&c.id).unwrap()).is_some_and(|sh| sh.project(Vec2::new(5.0, 0.0)).dist(Vec2::new(5.0, 0.0)) < 1e-9)
            })
            .map(|c| c.id.clone());
        let Some(left) = left else { panic!("no piece through (5, 0): {:?}", shown(&s)) };
        let _ = s.execute("sketch.break", &json!({"curve": left, "at": [5, 0]}));
        let _ = s.execute("sketch.break", &json!({"curve": left, "at": [x - 1e-7, 0]}));
    }
    let k = sketch(&s);
    eprintln!("first {first:?} now {:?}; constraints {:?}", count(&s), k.constraints.iter().map(|c| format!("{:?}", c.kind)).collect::<Vec<_>>());
    assert_eq!(count(&s), first, "repeated breaks added curves or constraints");
    // The line stays where it was, 20 long: the length became the distance between its old ends.
    let k = sketch(&s);
    for c in &k.curves {
        if let CurveKind::Line { a, b } = c.kind {
            let (pa, pb) = (k.point(a).unwrap(), k.point(b).unwrap());
            assert!(pa.y.abs() < 1e-9 && pb.y.abs() < 1e-9 && pa.dist(pb) > 1e-3, "{:?}", shown(&s));
        }
    }
    assert!(k.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Distance { value, .. } if close(value, 20.0))), "{:?}", k.constraints);
}

/// #4712: the split inside the sketch modify tools refuses in the name of the public
/// command the caller used, not an internal step: an error must never name a command the
/// caller cannot write.
#[test]
fn split_failures_name_the_public_command() {
    let mut s = new_sketch();
    // A circle, split at one point: the circle needs two points to split at.
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    let error = s.execute("sketch.break", &json!({"curve": circle, "points": [[10, 0]]})).expect_err("a circle needs two points to split at");
    let crate::EngineError::BadParams { cmd, msg } = &error else { panic!("a parameter error: {error}") };
    assert_eq!(cmd, "sketch.break", "{error}");
    assert_eq!(msg, "a circle needs two points to split at");
    // The message the caller reads names the public command, never an internal step.
    let text = error.to_string();
    assert!(text.contains("invalid parameters for `sketch.break`"), "{text}");
    assert!(!text.contains("invalid parameters for `split`"), "{text}");
    assert!(!text.contains("sketch.modify"), "{text}");
}

/// #11523: two lines whose ends already sit at one place, as points of their own, make a corner
/// to round without any end having to move, however much holds those ends (a fixed position, a
/// length). The fillet was refused as if each end had to move to the meeting point.
#[test]
fn fillet_of_lines_that_already_meet_needs_no_end_to_move() {
    for hold in ["fixed", "length", "both"] {
        let mut s = new_sketch();
        let a = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
        let b = ids(&run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 50]], "connect": false, "infer": false}))["curves"])[0].clone();
        if hold != "length" {
            run(&mut s, "sketch.constraint.fix", json!({"entities": [format!("{a}.end")]}));
        }
        if hold != "fixed" {
            run(&mut s, "sketch.dimension", json!({"entities": [a.clone()], "type": "length", "value": "40"}));
            run(&mut s, "sketch.dimension", json!({"entities": [b.clone()], "type": "length", "value": "50"}));
        }
        let r = s.execute("sketch.fillet", &json!({"a": a, "b": b, "radius": 5})).unwrap_or_else(|e| panic!("{hold}: {e}"));
        let sk = sketch(&s);
        // What held the lines is still there (a length now measures to the kept corner), none merged.
        let held = |sk: &solidcraft_sketch::Sketch, f: fn(&ConstraintKind) -> bool| sk.constraints.iter().filter(|k| f(&k.kind)).count();
        assert_eq!(
            held(&sk, |k| matches!(k, ConstraintKind::Length { .. } | ConstraintKind::Distance { .. })),
            if hold == "fixed" { 0 } else { 2 },
            "{hold}"
        );
        assert_eq!(held(&sk, |k| matches!(k, ConstraintKind::Fix { .. })), if hold == "length" { 0 } else { 1 }, "{hold}");
        let arcs: Vec<_> = sk.curves.iter().filter(|c| matches!(c.kind, CurveKind::Arc { .. })).collect();
        assert_eq!(arcs.len(), 1, "{hold}: {r}");
        // The arc's tangent points: 5 mm from the corner (40, 0) along each line.
        let CurveKind::Arc { a, b, .. } = arcs[0].kind else { panic!("an arc") };
        let ends: Vec<Vec2> = vec![sk.point(a).unwrap(), sk.point(b).unwrap()];
        for want in [Vec2::new(35.0, 0.0), Vec2::new(40.0, 5.0)] {
            assert!(ends.iter().any(|e| e.dist(want) < 1e-6), "{hold}: {ends:?}");
        }
    }
}

/// #11523: a line ending at the sketch origin keeps the origin as the corner when another line
/// is brought to meet it there, so a third line still ending at the origin still shares it.
#[test]
fn fillet_meeting_at_the_origin_keeps_the_origin_shared() {
    let mut s = new_sketch();
    let a = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 0], [5, 0]], "connect": false, "infer": false}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points": ["origin", [0, 30]], "connect": false, "infer": false}))["curves"])[0].clone();
    let c = ids(&run(&mut s, "sketch.line", json!({"points": ["origin", [-20, -20]], "connect": false, "infer": false}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.fillet", json!({"a": a, "b": b, "radius": 2}));
    let sk = sketch(&s);
    let ci = sk.curve_index(&c).expect("the third line");
    assert!(matches!(sk.curves[ci].kind, CurveKind::Line { a: 0, .. }), "the third line still starts at the origin: {r}");
    assert!(!sk.curves.iter().enumerate().any(|(i, l)| i != ci && matches!(l.kind, CurveKind::Line { a, b } if (a == 0) != (b == 0) && sk.point(if a == 0 { b } else { a }).is_some_and(|q| q.len() < 1e-9))), "no other point sits on the origin");
}

/// #11523: two ends already at one place but each placed by its own expressions can't become one
/// corner point that follows both: the fillet is refused instead of dropping one end's expressions.
#[test]
fn fillet_refuses_meeting_ends_placed_by_different_expressions() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "parameters.add", json!({"name": "X", "expression": "40 mm"}));
    let a =
        ids(&run(&mut s, "sketch.line", json!({"points": [["0 mm", "0 mm"], ["W", "0 mm"]], "connect": false, "infer": false}))["curves"])[0].clone();
    let b =
        ids(&run(&mut s, "sketch.line", json!({"points": [["X", "0 mm"], ["X", "30 mm"]], "connect": false, "infer": false}))["curves"])[0].clone();
    let err = s.execute("sketch.fillet", &json!({"a": a, "b": b, "radius": 5})).expect_err("two placements can't both hold one corner").to_string();
    assert!(err.contains("one corner point can't follow both"), "{err}");
    // The same expressions on both ends are one placement: that corner rounds.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    let a =
        ids(&run(&mut s, "sketch.line", json!({"points": [["0 mm", "0 mm"], ["W", "0 mm"]], "connect": false, "infer": false}))["curves"])[0].clone();
    let b =
        ids(&run(&mut s, "sketch.line", json!({"points": [["W", "0 mm"], ["W", "30 mm"]], "connect": false, "infer": false}))["curves"])[0].clone();
    s.execute("sketch.fillet", &json!({"a": a, "b": b, "radius": 5})).expect("one placement on both ends");
}

/// #11523: an end placed by expressions and one linked to a model vertex, at one place, can't
/// become one corner point: the expressions would overwrite where the vertex moves it. Refused.
#[test]
fn fillet_refuses_meeting_ends_placed_by_an_expression_and_a_link() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    let a =
        ids(&run(&mut s, "sketch.line", json!({"points": [["0 mm", "0 mm"], ["W", "0 mm"]], "connect": false, "infer": false}))["curves"])[0].clone();
    let b = ids(&run(&mut s, "sketch.line", json!({"points": [[40, 0], [40, 30]], "connect": false, "infer": false}))["curves"])[0].clone();
    let id = s.active_sketch.unwrap();
    let start = sketch(&s).resolve_point(&format!("{b}.start")).expect("b's start");
    s.doc_mut().sketch_mut(id).unwrap().points[start].link = Some("model-vertex".into());
    let err = s
        .execute("sketch.fillet", &json!({"a": a, "b": b, "radius": 5}))
        .expect_err("an expression and a link can't both hold one corner")
        .to_string();
    assert!(err.contains("one corner point can't follow both"), "{err}");
}

/// #2980: a rectangle drawn from the origin and a circle, all moved: they move as drawn. The
/// corner's coincidence with the origin is let go instead of pulling that corner back and
/// bending the rectangle; its own horizontals and verticals stay.
#[test]
fn moving_shapes_held_to_the_origin_moves_them_whole() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, -30]}));
    run(&mut s, "sketch.circle.center", json!({"center": [-5, 20], "radius": 12}));
    let sk = sketch(&s);
    let at_origin = sk.constraints.iter().find(|c| matches!(c.kind, ConstraintKind::Coincident { .. })).map(|c| c.id.clone());
    assert!(at_origin.is_some(), "the rectangle's corner is held on the origin");
    let before: Vec<(String, Vec2)> = sk.points.iter().filter(|p| p.id != "origin").map(|p| (p.id.clone(), p.pos)).collect();
    let ids: Vec<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
    let r = run(&mut s, "sketch.move", json!({"entities": ids, "translate": [15.5, 0]}));
    assert_eq!(r["released"], json!([{"id": at_origin.clone().unwrap(), "kind": "Coincident"}]), "{r}");
    let after = sketch(&s);
    for (id, p) in &before {
        let q = after.points.iter().find(|q| &q.id == id).map(|q| q.pos).unwrap();
        assert!(q.dist(*p + Vec2::new(15.5, 0.0)) < 1e-9, "{id} went from {p:?} to {q:?}");
    }
    assert_eq!(after.constraints.len(), sk.constraints.len() - 1, "only the origin's coincidence is let go");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s).constraints.len(), sk.constraints.len(), "undo brings it back");
}

/// A point far from the move says nothing about how exactly the moved line has to stay level with
/// the line that stays: a short move still breaks that relation, so it is still let go.
#[test]
fn a_far_away_point_does_not_keep_a_constraint_the_move_broke() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let stays = ids(&run(&mut s, "sketch.line", json!({"points": [[5, 5], [15, 5]], "connect": false}))["curves"])[0].clone();
    let moved = ids(&run(&mut s, "sketch.line", json!({"points": [[30, 5], [30, 20]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": [format!("{moved}.start"), format!("{stays}.end")], "mode": "horizontal"}));
    let level = sketch(&s).constraints.iter().find(|c| matches!(c.kind, ConstraintKind::HorizontalPoints { .. })).map(|c| c.id.clone()).unwrap();
    run(&mut s, "sketch.point", json!({"point": [1e8, 0], "id": "far"}));
    let r = run(&mut s, "sketch.move", json!({"entities": [moved], "translate": [0, 1]}));
    assert_eq!(r["released"], json!([{"id": level, "kind": "Horizontal"}]), "{r}");
}

/// #12294: the offset of a chain that includes a spline is trimmed, but it is kept with the
/// sources it was made from, so the distance that names a parameter drives it: changing the
/// parameter rebuilds the offset at the new distance.
#[test]
fn a_chain_offset_with_a_spline_follows_its_distance_parameter() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "wall", "expression": "1 mm"}));
    let sp = ids(&run(&mut s, "sketch.spline.fit_point", json!({"points": [[-20, 0], [-10, 15], [10, 15], [20, 0]]}))["curves"])[0].clone();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[20, 0], [-20, 0]]}))["curves"])[0].clone();
    let r = run(&mut s, "sketch.offset", json!({"curves": [sp], "distance": "wall", "side": [0, 5], "param": "w_in"}));
    // The offset gets the dimension its distance names.
    assert_eq!(r["param"], "w_in", "{r}");
    let curves = ids(&r["curves"]);
    assert!(!curves.is_empty(), "{r}");
    assert!((offset_gap(&s, &curves, &line) - 1.0).abs() < 0.01, "the offset runs at the parameter's distance");
    // Changing the parameter rebuilds the offset at the new distance, in place.
    run(&mut s, "parameters.change", json!({"name": "wall", "expression": "2 mm"}));
    let sk = sketch(&s);
    assert!(curves.iter().all(|id| sk.curve_index(id).is_some()), "the offset keeps its curves");
    assert!((offset_gap(&s, &curves, &line) - 2.0).abs() < 0.01, "the offset follows the parameter");
    // A rectangle's offset is driven the same way.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "wall", "expression": "1 mm"}));
    let lines: Vec<String> = [[[0, 0], [20, 0]], [[20, 0], [20, 10]], [[20, 10], [0, 10]], [[0, 10], [0, 0]]]
        .iter()
        .map(|p| ids(&run(&mut s, "sketch.line", json!({"points": p}))["curves"])[0].clone())
        .collect();
    let r = run(&mut s, "sketch.offset", json!({"curves": lines, "distance": "wall", "side": [10, 5]}));
    assert!(r["param"].is_string(), "{r}");
}

fn side_directions(s: &Session, sides: &[String]) -> Vec<Vec2> {
    let sk = sketch(s);
    sides
        .iter()
        .map(|id| {
            let ends = sk.curves[sk.curve_index(id).unwrap()].kind.point_ids();
            sk.point(ends[1]).unwrap() - sk.point(ends[0]).unwrap()
        })
        .collect()
}

fn rect_with_sides() -> (Session, Vec<String>) {
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [1, 1], "p1": [21, 15]}));
    let sides = ids(&r["curves"]);
    (s, sides)
}

/// A rectangle turned 30 degrees stays a rectangle: parallel and perpendicular relations take the
/// place of the horizontal and vertical ones it can't keep. Four horizontal/vertical relations
/// held x, y, width, height; the turned one has the same four plus its angle, so one more freedom
/// than before (5), and three relations (2 parallel, 1 perpendicular) replace the four.
#[test]
fn a_rectangle_turned_off_the_axes_stays_a_rectangle() {
    let (mut s, sides) = rect_with_sides();
    let before = run(&mut s, "sketch.inspect", json!({}))["dof"].as_i64().unwrap();
    assert_eq!(before, 4);
    let r = run(&mut s, "sketch.move", json!({"entities": sides, "angle": 30, "center": [1, 1]}));
    assert_eq!(r["sketch"]["solved"], true, "{r}");
    let kinds: Vec<_> = r["added"].as_array().unwrap().iter().map(|a| a["kind"].as_str().unwrap().to_string()).collect();
    assert_eq!(kinds.iter().filter(|k| *k == "Parallel").count(), 2, "{r}");
    assert_eq!(kinds.iter().filter(|k| *k == "Perpendicular").count(), 1, "{r}");
    let sk = sketch(&s);
    assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Horizontal { .. } | ConstraintKind::Vertical { .. })));
    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"].as_i64().unwrap(), before + 1);
    // Drag a corner: it stays a rectangle.
    let ends = |id: &str| sk.curves[sk.curve_index(id).unwrap()].kind.point_ids();
    let corner = ends(&sides_of(&r)[0])[0];
    let at = sk.point(corner).unwrap();
    let corner_name = sk.points[corner].id.clone();
    run(&mut s, "sketch.drag", json!({"entity": corner_name, "from": [at.x, at.y], "to": [at.x - 3.0, at.y + 2.0]}));
    let d = side_directions(&s, &sides_of(&r));
    let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
    let dot = |a: Vec2, b: Vec2| a.x * b.x + a.y * b.y;
    assert!(cross(d[0], d[2]).abs() < 1e-6 && cross(d[1], d[3]).abs() < 1e-6, "{d:?}");
    for i in 0..4 {
        assert!(dot(d[i], d[(i + 1) % 4]).abs() < 1e-6, "{d:?}");
    }
    assert!(d[0].len() > 1e-6 && d[1].len() > 1e-6);
}

/// #16642: relations to a stationary line that the turn releases must not stand in for the
/// rectangle's own relations. Its opposite sides stay parallel through a later corner drag.
#[test]
fn a_turned_rectangle_keeps_its_shape_after_releasing_external_parallels() {
    let (mut s, sides) = rect_with_sides();
    let fixed = ids(&run(&mut s, "sketch.line", json!({"points": [[0, -5], [30, -5]], "connect": false}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entity": fixed}));
    let holds: Vec<Value> = [0, 2]
        .into_iter()
        .map(|i| {
            let r = run(&mut s, "sketch.constraint.parallel", json!({"a": sides[i], "b": fixed}));
            assert_eq!(r["redundant"], true, "{r}");
            json!({"id": r["constraint"], "kind": "Parallel"})
        })
        .collect();
    let r = run(&mut s, "sketch.move", json!({"entities": sides, "angle": 30, "center": [1, 1]}));
    assert_eq!(r["released"], json!(holds), "{r}");
    assert_eq!(r["sketch"]["dof"], 5, "the rectangle keeps only x, y, width, height and angle free: {r}");
    assert_eq!(r["sketch"]["solved"], true, "{r}");
    let kinds: Vec<_> = r["added"].as_array().unwrap().iter().map(|a| a["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds.iter().filter(|&&k| k == "Parallel").count(), 2, "{r}");
    assert_eq!(kinds.iter().filter(|&&k| k == "Perpendicular").count(), 1, "{r}");

    run(&mut s, "sketch.drag", json!({"entity": format!("{}.start", sides[0]), "from": [1, 1], "to": [-2, 3]}));
    run(&mut s, "sketch.drag_end", json!({}));
    let d = side_directions(&s, &sides);
    assert!(d[0].cross(d[2]).abs() < 1e-6 && d[1].cross(d[3]).abs() < 1e-6, "opposite sides stay parallel: {d:?}");
    for i in 0..4 {
        assert!(d[i].dot(d[(i + 1) % 4]).abs() < 1e-6, "adjacent sides stay perpendicular: {d:?}");
    }
    assert!(d[0].len() > 1e-6 && d[1].len() > 1e-6);
    let sk = sketch(&s);
    let at = sk.point(sk.resolve_point(&format!("{}.start", sides[0])).unwrap()).unwrap();
    assert!(at.dist(Vec2::new(-2.0, 3.0)) < 1e-6, "the dragged corner reaches its target: {at:?}");
    for (end, expected) in [("start", Vec2::new(0.0, -5.0)), ("end", Vec2::new(30.0, -5.0))] {
        assert_eq!(sk.point(sk.resolve_point(&format!("{fixed}.{end}")).unwrap()).unwrap(), expected);
    }
}

fn sides_of(r: &Value) -> Vec<String> {
    ids(&r["curves"])
}

/// Quarter turns are as before: 90 swaps horizontal and vertical, 180 keeps them, nothing added.
#[test]
fn quarter_turns_of_a_rectangle_swap_or_keep_horizontal_and_vertical() {
    for (angle, swapped) in [(90, true), (180, false)] {
        let (mut s, sides) = rect_with_sides();
        let before = sketch(&s);
        let r = run(&mut s, "sketch.move", json!({"entities": sides, "angle": angle, "center": [1, 1]}));
        assert!(r.get("added").is_none(), "{r}");
        let count = |sk: &solidcraft_sketch::Sketch, h: bool| {
            sk.constraints
                .iter()
                .filter(|c| if h { matches!(c.kind, ConstraintKind::Horizontal { .. }) } else { matches!(c.kind, ConstraintKind::Vertical { .. }) })
                .count()
        };
        let after = sketch(&s);
        assert_eq!(
            (count(&after, true), count(&after, false)),
            if swapped { (count(&before, false), count(&before, true)) } else { (count(&before, true), count(&before, false)) }
        );
        assert_eq!(after.constraints.len(), before.constraints.len());
    }
}

/// The centres of a sketch's circles, in the order the circles were made.
fn circle_centres(s: &Session) -> Vec<Vec2> {
    let sk = sketch(s);
    (0..sk.curves.len()).filter_map(|i| sk.center(i)).collect()
}

fn assert_places(s: &Session, want: &[[f64; 2]], what: &str) {
    let at = circle_centres(s);
    assert!(at.len() == want.len() && at.iter().zip(want).all(|(a, w)| a.dist(Vec2::new(w[0], w[1])) < 1e-6), "{what}: {at:?}, not {want:?}");
}

/// A rectangular pattern turned whole, its original and every copy picked, turns as one shape:
/// its copies don't go back to the direction it had. Its spacing stays the one it was given, and
/// a turn of the original alone still leaves the direction.
#[test]
fn a_rectangular_pattern_turned_whole_turns_its_directions() {
    for command in ["sketch.move", "sketch.transform"] {
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center": [5, 0], "radius": 1, "id": "c1"}));
        let made = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["c1"], "count": 2, "spacing": "10", "count2": 2, "spacing2": "6"}));
        assert_places(&s, &[[5.0, 0.0], [5.0, 6.0], [15.0, 0.0], [15.0, 6.0]], command);
        let all: Vec<String> = std::iter::once("c1".to_string()).chain(ids(&made["curves"])).collect();
        let out = run(&mut s, command, json!({"entities": all, "angle": 90, "center": [0, 0]}));
        assert_eq!(out["sketch"]["solved"], true, "{command}: {out}");
        assert!(out["released"].as_array().is_none_or(Vec::is_empty) && out["warning"].is_null(), "{command}: {out}");
        assert_places(&s, &[[0.0, 5.0], [-6.0, 5.0], [0.0, 15.0], [-6.0, 15.0]], command);
        // The spacing still sets how far apart the copies are, along the turned direction.
        run(
            &mut s,
            "sketch.pattern.rectangular",
            json!({"pattern": made["pattern"], "entities": ["c1"], "count": 2, "spacing": "20",
            "dir": [0, 1], "count2": 2, "spacing2": "6"}),
        );
        assert_places(&s, &[[0.0, 5.0], [-6.0, 5.0], [0.0, 25.0], [-6.0, 25.0]], command);
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_places(&s, &[[5.0, 0.0], [5.0, 6.0], [15.0, 0.0], [15.0, 6.0]], command);
        run(&mut s, command, json!({"entities": ["c1"], "angle": 90, "center": [0, 0]}));
        assert_places(&s, &[[0.0, 5.0], [0.0, 11.0], [10.0, 5.0], [10.0, 11.0]], command);
    }
}

/// A pattern that runs along a sketch line: the line turned with it keeps setting the direction.
/// A line left behind sets it no longer, and turning that line later moves no copy.
#[test]
fn a_pattern_along_a_line_turns_with_the_line_or_without_it() {
    for with_line in [true, false] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, -20], [50, -20]], "ids": ["g"]}));
        run(&mut s, "sketch.circle.center", json!({"center": [5, 0], "radius": 1, "id": "c1"}));
        let made = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["c1"], "count": 3, "spacing": "10", "direction": "g"}));
        let mut all: Vec<String> = std::iter::once("c1".to_string()).chain(ids(&made["curves"])).collect();
        if with_line {
            all.push("g".into());
        }
        run(&mut s, "sketch.move", json!({"entities": all, "angle": 30, "center": [5, 0]}));
        let (sin, cos) = 30f64.to_radians().det_sin_cos();
        let want: Vec<[f64; 2]> = [0.0, 10.0, 20.0].map(|d| [5.0 + d * cos, d * sin]).to_vec();
        assert_places(&s, &want, "turned");
        run(&mut s, "sketch.move", json!({"entities": ["g"], "angle": 60, "center": "g.start"}));
        let after = if with_line { vec![[5.0, 0.0], [5.0, 10.0], [5.0, 20.0]] } else { want };
        assert_places(&s, &after, "line turned afterwards");
    }
}

/// A direction line that is not picked but starts at the original's centre: its start turns with the
/// circle, so the line points elsewhere by then. The copies turn from where it pointed before.
#[test]
fn a_pattern_along_a_line_that_shares_its_centre_turns_once() {
    for command in ["sketch.move", "sketch.transform"] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[5, 0], [15, 0]], "ids": ["g"]}));
        run(&mut s, "sketch.circle.center", json!({"center": "g.start", "radius": 1, "id": "c1"}));
        let made = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["c1"], "count": 3, "spacing": "10", "direction": "g"}));
        let all: Vec<String> = std::iter::once("c1".to_string()).chain(ids(&made["curves"])).collect();
        assert_places(&s, &[[5.0, 0.0], [15.0, 0.0], [25.0, 0.0]], command);
        run(&mut s, command, json!({"entities": all, "angle": 90, "center": [15, 0]}));
        assert_places(&s, &[[15.0, -10.0], [15.0, 0.0], [15.0, 10.0]], command);
    }
}

/// A lone horizontal line turned 30 degrees just loses its horizontal: no vertical, nothing added.
#[test]
fn a_lone_horizontal_line_turned_loses_its_horizontal_and_gains_nothing() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "connect": false}))["curves"]).remove(0);
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": line, "mode": "horizontal"}));
    assert!(sketch(&s).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Horizontal { .. })));
    let r = run(&mut s, "sketch.move", json!({"entities": [line], "angle": 30, "center": [0, 0]}));
    assert!(r.get("added").is_none(), "{r}");
    assert!(sketch(&s).constraints.is_empty(), "{:?}", sketch(&s).constraints);
}

/// #16164: a point a sketch projects from the geometry it was drawn on, or one it holds fixed,
/// cannot be moved. The refusal names the point and says which of the two it is.
#[test]
fn the_move_of_a_projected_or_fixed_point_says_which_one_it_is() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 20, "sides": 8}));
    let curves: Vec<String> = sketch(&s).curves.iter().map(|c| c.id.clone()).collect();
    run(&mut s, "solid.extrude", json!({"profile": curves, "distance": 10}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 10]}, "name": "OnTop"}));
    // The corners of the face come into the sketch as projected points: they follow the solid.
    let e = s.execute("sketch.move", &json!({"entities": ["p8"], "translate": [6.0, 0.0], "angle": 0.0, "copy": false})).unwrap_err().to_string();
    assert!(e.contains("point `p8` is projected and follows its source: change the source, or use Break Link on it first"), "{e}");
    // The origin is fixed by the sketch itself.
    let e = s.execute("sketch.move", &json!({"entities": ["origin"], "translate": [6.0, 0.0]})).unwrap_err().to_string();
    assert!(e.contains("point `origin` is fixed and cannot move"), "{e}");
}

/// #35219: Scale on geometry projected from another sketch is refused, and the refusal names the
/// way out: change the source, or Break Link. After Break Link the same Scale takes the geometry.
#[test]
fn the_scale_of_projected_geometry_names_break_link_and_scales_after_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let refs: Vec<Value> = ["l1", "l2", "l3", "l4"].iter().map(|c| json!({"sketch": 1, "curve": c})).collect();
    run(&mut s, "sketch.project", json!({"refs": refs}));
    let entities = json!(["l1", "l2", "l3", "l4", "p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8"]);
    let scale = json!({"entities": entities.clone(), "base": [0, 0], "factor": 0.75});
    let e = s.execute("sketch.scale", &scale).unwrap_err().to_string();
    assert!(e.contains("point `p2` is projected and follows its source: change the source, or use Break Link on it first"), "{e}");
    run(&mut s, "sketch.break_link", json!({"entities": entities}));
    run(&mut s, "sketch.scale", scale);
    let sk = sketch(&s);
    let mut corners: Vec<(i64, i64)> = sk
        .points
        .iter()
        .filter(|x| x.id != "origin")
        .map(|x| {
            assert!(x.link.is_none(), "{} is still projected", x.id);
            ((x.pos.x * 1000.0).round() as i64, (x.pos.y * 1000.0).round() as i64)
        })
        .collect();
    corners.sort_unstable();
    corners.dedup();
    assert_eq!(corners, vec![(0, 0), (0, 15000), (30000, 0), (30000, 15000)], "{:?}", sk.points);
}

/// #24823: a turn or scale about the origin leaves the origin where it is, so a line that ends on
/// it turns with the rest and stays on it; a move that would take the origin away is still refused.
#[test]
fn a_turn_about_the_origin_keeps_a_line_that_ends_on_it() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": ["origin", [0, -50]]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0]]}));
    for center in [json!("origin"), json!([0, 0])] {
        run(&mut s, "sketch.transform", json!({"angle": -90, "center": center, "entities": ["l1", "l2"]}));
    }
    let sk = sketch(&s);
    let at = |id: &str| sk.points.iter().find(|p| p.id == id).map(|p| p.pos).unwrap();
    let ends = |id: &str| {
        let c = sk.curves.iter().find(|c| c.id == id).unwrap();
        let ids = c.kind.point_ids();
        (sk.points[ids[0]].pos, sk.points[ids[1]].pos, sk.points[ids[0]].id.clone())
    };
    assert!(at("origin").len() < 1e-12);
    // Two quarter turns clockwise: (0, -50) goes to (0, 50), (10, 0)..(20, 0) to (-10, 0)..(-20, 0).
    let (a, b, first) = ends("l1");
    assert_eq!(first, "origin");
    assert!(a.len() < 1e-9 && (b - Vec2::new(0.0, 50.0)).len() < 1e-9, "{a:?} {b:?}");
    let (a, b, _) = ends("l2");
    assert!((a - Vec2::new(-10.0, 0.0)).len() < 1e-9 && (b - Vec2::new(-20.0, 0.0)).len() < 1e-9, "{a:?} {b:?}");
    run(&mut s, "sketch.transform", json!({"factor": 2, "center": "origin", "entities": ["l1"]}));
    assert!(at("origin").len() < 1e-12);
    // About another centre the origin would move: refused, naming it.
    let e = s.execute("sketch.transform", &json!({"angle": 90, "center": [5, 5], "entities": ["l1"]})).unwrap_err().to_string();
    assert!(e.contains("point `origin` is fixed and cannot move"), "{e}");
}

/// Area of the closed cubic B-spline over `cv`, from the textbook closed form with indices wrapped
/// (Piegl & Tiller, the uniform basis), sampled on every span.
fn closed_cubic_area(cv: &[[f64; 2]]) -> f64 {
    let n = cv.len() as isize;
    let p = |k: isize| cv[k.rem_euclid(n) as usize];
    let mut pts = Vec::new();
    for i in 0..n {
        for k in 0..200 {
            let t = k as f64 / 200.0;
            let b = [
                (-t * t * t + 3.0 * t * t - 3.0 * t + 1.0) / 6.0,
                (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
                (-3.0 * t * t * t + 3.0 * t * t + 3.0 * t + 1.0) / 6.0,
                t * t * t / 6.0,
            ];
            pts.push([0, 1, 2, 3].map(|j| p(i - 1 + j)).iter().zip(b).fold([0.0, 0.0], |acc, (q, w)| [acc[0] + q[0] * w, acc[1] + q[1] * w]));
        }
    }
    let m = pts.len();
    ((0..m).map(|j| pts[j][0] * pts[(j + 1) % m][1] - pts[(j + 1) % m][0] * pts[j][1]).sum::<f64>() / 2.0).abs()
}

/// #19337: a closed control-point spline draws, solves and extrudes to one closed profile whose
/// area and volume are those of the closed cubic B-spline over its control points, and a closed
/// control spline with fewer than degree + 1 points is refused.
#[test]
fn closed_control_point_spline_draws_and_extrudes_to_one_profile() {
    let cv = [[0.0, 0.0], [12.0, -2.0], [20.0, 8.0], [10.0, 16.0], [-3.0, 12.0], [-6.0, 3.0]];
    let area = closed_cubic_area(&cv);
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.control_point", json!({"points": cv, "periodic": true}));
    let areas = profiles(&s);
    assert_eq!(areas.len(), 1, "{areas:?}");
    assert!((areas[0] - area).abs() < 1e-4 * area, "profile {} mm² vs B-spline {area} mm²", areas[0]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let volume = measured["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 10.0 * area).abs() < 1e-4 * 10.0 * area, "volume {volume} mm³ vs {} mm³", 10.0 * area);
    let mut few = new_sketch();
    let refused = few.execute("sketch.spline.control_point", &json!({"points": [[0, 0], [10, 0], [10, 10]], "periodic": true}));
    assert!(refused.is_err(), "three control points cannot close a cubic spline: {refused:?}");
}

/// #15301: `extrude-sharp-beside-an-end-refused-0.69.0.sc`, saved by the 0.69.0 release CLI, is a
/// 4 x 3 x 2 plate (z = -1 to 1) and an outline on z = 0 extruded 2 up and joined to it (`Letter`).
/// The outline is the 2 x 1 rectangle with the cubic x = 3t - t^3, y = h t^3 for its lower side.
/// It was drawn with h = 0.5, which builds, and its last control point then moved to h = 0.01,
/// where the cubic turns tightest just inside its end and 0.69.0 refused the extrude. It is refused
/// today too: the design opens with its plate and its error as they were saved, and nothing changes.
#[test]
fn an_outline_turning_sharply_beside_its_end_refused_by_0_69_0_opens_as_saved() {
    let plate = 24.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-sharp-beside-an-end-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let refused = |s: &Session| s.model.results.iter().any(|r| r.name == "Letter" && r.error.is_some());
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - plate).abs() < 1e-9 && refused(&opened), "shown as 0.69.0 saved it: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - plate).abs() < 1e-9 && refused(&opened), "made again the same: {}", volume(&mut opened));
}

/// `extrude-sharp-beside-an-end-built-after-0.72.0.sc` was saved by a development build after 0.72.0
/// that cut such a curve in two (#36745), which is taken out again (#39440): the outline of the test
/// above, with h = 0.01, extruded 2 mm. It holds 2 (2 - h/4) mm^3. The extrude is refused now; the
/// design opens with its saved body, says that it is no longer built and keeps the body.
#[test]
fn an_outline_turning_sharply_beside_its_end_saved_built_keeps_its_body() {
    let want = 2.0 * (2.0 - 0.01 / 4.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-sharp-beside-an-end-built-after-0.72.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - want).abs() < 1.7e-5, "shown as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Letter came out differently") && said.contains("no longer built"), "{said}");
    assert!((volume(&mut opened) - want).abs() < 1.7e-5, "kept as saved: {}", volume(&mut opened));
}

/// #18075: a fillet reaches the corner symmetric to the one it rounds. Two corners tied by a
/// Symmetry constraint round together: the counterpart gets the same radius held by an Equal
/// constraint, and both sharp corners stay as virtual corners for the constraint to measure to.
#[test]
fn a_fillet_reaches_the_corner_symmetric_to_the_one_it_rounds() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"closed": true, "points": [[-20, 0], [20, 0], [20, 20], [-20, 20]]}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": "l1.start", "b": "l1.end", "line": "y"}));
    let f = run(&mut s, "sketch.fillet", json!({"point": "l1.start", "radius": 5}));
    assert_eq!(f["sketch"]["solved"], true, "{f}");
    let corners = ids(&f["virtual_corners"]);
    assert_eq!(corners.len(), 2, "{f}");
    assert_eq!(ids(&f["curves"]).len(), 2, "{f}");
    let sk = sketch(&s);
    let mut cs: Vec<Vec2> = corners.iter().map(|c| sk.point(sk.resolve_point(c).unwrap()).unwrap()).collect();
    cs.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(cs[0].dist(Vec2::new(-20.0, 0.0)) < 1e-6, "{cs:?}");
    assert!(cs[1].dist(Vec2::new(20.0, 0.0)) < 1e-6, "{cs:?}");
    assert_eq!(sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Equal { .. })).count(), 1, "{:?}", sk.constraints);
    for (point, expected) in
        [("l1.start", Vec2::new(-15.0, 0.0)), ("l1.end", Vec2::new(15.0, 0.0)), ("l2.start", Vec2::new(20.0, 5.0)), ("l4.end", Vec2::new(-20.0, 5.0))]
    {
        let actual = sk.point(sk.resolve_point(point).unwrap()).unwrap();
        assert!(actual.dist(expected) < 1e-6, "{point}: {actual:?}, expected {expected:?}");
    }
    let area = profiles(&s);
    assert_eq!(area.len(), 1);
    assert!(close(area[0], 800.0 - 50.0 * (1.0 - std::f64::consts::PI / 4.0)), "{area:?}");
}

/// #18075: a fillet reaches the mirrored corner of a mirrored copy. The Mirror tool ties every
/// copied point to its source with a Symmetry constraint, so rounding one corner of the source
/// rounds the matching corner of the copy too.
#[test]
fn a_fillet_reaches_the_mirrored_corner_of_a_mirrored_copy() {
    let mut s = new_sketch();
    run(
        &mut s,
        "sketch.line",
        json!({"closed": true, "points": [[-20, 0], [-20, 20], [-5, 20], [-5, 0]], "ids": ["left", "top", "right", "bottom"]}),
    );
    let mirror = run(&mut s, "sketch.mirror", json!({"entities": ["left", "top", "right", "bottom"], "line": "y"}));
    let copies = ids(&mirror["curves"]);
    assert_eq!(copies.len(), 4, "{mirror}");
    let f = run(&mut s, "sketch.fillet", json!({"point": "left.start", "radius": 3}));
    assert_eq!(f["sketch"]["solved"], true, "{f}");
    let corners = ids(&f["virtual_corners"]);
    assert_eq!(corners.len(), 2, "{f}");
    let arcs = ids(&f["curves"]);
    assert_eq!(arcs.len(), 2, "{f}");
    let sk = sketch(&s);
    let mut cs: Vec<Vec2> = corners.iter().map(|c| sk.point(sk.resolve_point(c).unwrap()).unwrap()).collect();
    cs.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(cs[0].dist(Vec2::new(-20.0, 0.0)) < 1e-6, "{cs:?}");
    assert!(cs[1].dist(Vec2::new(20.0, 0.0)) < 1e-6, "{cs:?}");
    // The arc of the source's corner and the arc of the copy's: both corners are rounded, with the
    // same radius.
    let mut centres: Vec<Vec2> = arcs
        .iter()
        .map(|a| {
            let CurveKind::Arc { c, .. } = sk.curves[sk.curve_index(a).unwrap()].kind else { panic!("a fillet arc") };
            sk.point(c).unwrap()
        })
        .collect();
    centres.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(centres[0].dist(Vec2::new(-17.0, 3.0)) < 1e-6, "{centres:?}");
    assert!(centres[1].dist(Vec2::new(17.0, 3.0)) < 1e-6, "{centres:?}");
    assert_eq!(sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Equal { .. })).count(), 1, "{:?}", sk.constraints);
    for (point, expected) in [
        ("left.start", Vec2::new(-20.0, 3.0)),
        ("bottom.end", Vec2::new(-17.0, 0.0)),
        // A mirror maps each source end to the copy's opposite end.
        (format!("{}.end", copies[0]).as_str(), Vec2::new(20.0, 3.0)),
        (format!("{}.start", copies[3]).as_str(), Vec2::new(17.0, 0.0)),
    ] {
        let actual = sk.point(sk.resolve_point(point).unwrap()).unwrap();
        assert!(actual.dist(expected) < 1e-6, "{point}: {actual:?}, expected {expected:?}");
    }
    // Both rectangles lose the same corner: the copy is rounded as the source is.
    let area = profiles(&s);
    assert_eq!(area.len(), 2, "{area:?}");
    let cut = 9.0 * (1.0 - std::f64::consts::PI / 4.0);
    assert!(close(area[0], 300.0 - cut) && close(area[1], 300.0 - cut), "{area:?}");
}

/// A second mirror of the original and its copy produces four symmetric corners.
#[test]
fn corner_tools_follow_two_successive_mirrors() {
    for (command, size, cut) in
        [("sketch.fillet", "radius", 9.0 * (1.0 - std::f64::consts::PI / 4.0)), ("sketch.chamfer.equal_distance", "distance", 4.5)]
    {
        let mut s = new_sketch();
        run(
            &mut s,
            "sketch.line",
            json!({"closed": true, "points": [[-20, 5], [-20, 20], [-5, 20], [-5, 5]], "ids": ["left", "top", "right", "bottom"]}),
        );
        let mut curves = vec!["left".to_string(), "top".into(), "right".into(), "bottom".into()];
        let first = run(&mut s, "sketch.mirror", json!({"entities": curves, "line": "y"}));
        curves.extend(ids(&first["curves"]));
        assert_eq!(curves.len(), 8);
        let second = run(&mut s, "sketch.mirror", json!({"entities": curves, "line": "x"}));
        assert_eq!(ids(&second["curves"]).len(), 8);
        let mut params = json!({"point": "left.start"});
        params[size] = json!(3);
        let result = run(&mut s, command, params);
        assert_eq!(result["sketch"]["solved"], true, "{result}");
        assert_eq!(ids(&result["virtual_corners"]).len(), 4, "{result}");
        assert_eq!(ids(&result["curves"]).len(), 4, "{result}");
        let areas = profiles(&s);
        assert_eq!(areas.len(), 4, "{areas:?}");
        assert!(areas.iter().all(|&a| close(a, 225.0 - cut)), "{areas:?}");
    }
}

/// #18075: a chamfer reaches the corner symmetric to the one it cuts, and keeps the distances it
/// measures along the mirrored sides.
#[test]
fn a_chamfer_reaches_the_corner_symmetric_to_the_one_it_cuts() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"closed": true, "points": [[-20, 0], [20, 0], [20, 20], [-20, 20]]}));
    run(&mut s, "sketch.constraint.symmetry", json!({"a": "l1.start", "b": "l1.end", "line": "y"}));
    let c = run(&mut s, "sketch.chamfer.equal_distance", json!({"point": "l1.start", "distance": 5}));
    assert_eq!(c["sketch"]["solved"], true, "{c}");
    assert_eq!(ids(&c["virtual_corners"]).len(), 2, "{c}");
    assert_eq!(ids(&c["curves"]).len(), 2, "{c}");
    let sk = sketch(&s);
    for (point, expected) in
        [("l1.start", Vec2::new(-15.0, 0.0)), ("l1.end", Vec2::new(15.0, 0.0)), ("l2.start", Vec2::new(20.0, 5.0)), ("l4.end", Vec2::new(-20.0, 5.0))]
    {
        let actual = sk.point(sk.resolve_point(point).unwrap()).unwrap();
        assert!(actual.dist(expected) < 1e-6, "{point}: {actual:?}, expected {expected:?}");
    }
    // Each corner loses the triangle its chamfer cuts off.
    let area = profiles(&s);
    assert_eq!(area.len(), 1);
    assert!(close(area[0], 800.0 - 2.0 * 0.5 * 5.0 * 5.0), "{area:?}");
}

/// #21336: changing an offset's driving dimension from positive to negative flips the offset to
/// the opposite side instead of failing the sketch and wiping everything from view, both alone and
/// after a downstream extrude.
#[test]
fn offset_dimension_edited_negative_flips_side_and_keeps_sketch() {
    // 1. Center rectangle with outward 2 mm offset, no extrude: +2 -> -2 -> -2 -> -5, plus undo/reopen.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [20, 15]}));
    let l = ids(&r["curves"]);
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 2, "side": [0, -25]}));
    let out = ids(&o["curves"]);
    let param = o["param"].as_str().unwrap().to_string();
    let curve_count = sketch(&s).curves.len();
    assert!(box_is(&sketch(&s), &out, [-22.0, -17.0], [22.0, 17.0]), "initial outward offset: {:?}", bounds(&sketch(&s), &out));

    let changed = run(&mut s, "parameters.change", json!({"name": param, "expression": "-2"}));
    assert_eq!(changed["errors"], json!([]), "{changed}");
    assert_eq!(changed["expression"], "2 mm", "{changed}");
    assert!(box_is(&sketch(&s), &out, [-18.0, -13.0], [18.0, 13.0]), "flipped inward offset: {:?}", bounds(&sketch(&s), &out));
    assert_eq!(sketch(&s).curves.len(), curve_count);

    // Flipping back to the outside with -2 and resizing to 5 mm inward.
    let back = run(&mut s, "parameters.change", json!({"name": param, "expression": "-2"}));
    assert_eq!(back["errors"], json!([]), "{back}");
    assert!(box_is(&sketch(&s), &out, [-22.0, -17.0], [22.0, 17.0]), "flipped back outward: {:?}", bounds(&sketch(&s), &out));
    run(&mut s, "parameters.change", json!({"name": param, "expression": "-5"}));
    assert!(box_is(&sketch(&s), &out, [-15.0, -10.0], [15.0, 10.0]), "flipped inward 5 mm: {:?}", bounds(&sketch(&s), &out));

    // Undo and save/reopen preserve the flipped side.
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let world_reopened = reopened.world_state().unwrap();
    let sk_reopened = &world_reopened.sketch(1).unwrap().sketch;
    assert!(box_is(sk_reopened, &out, [-15.0, -10.0], [15.0, 10.0]), "reopened: {:?}", bounds(sk_reopened, &out));
    run(&mut s, "edit.undo", json!({}));
    assert!(box_is(&sketch(&s), &out, [-22.0, -17.0], [22.0, 17.0]), "undo restores outward: {:?}", bounds(&sketch(&s), &out));

    // 2. Same workflow after extruding the outer rectangle and re-entering sketch edit.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let r = run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [20, 15]}));
    let l = ids(&r["curves"]);
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 2, "side": [0, -25]}));
    let out = ids(&o["curves"]);
    let param = o["param"].as_str().unwrap().to_string();
    let curve_count = sketch(&s).curves.len();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    run(&mut s, "sketch.edit", json!({"sketch": 1}));
    let changed = run(&mut s, "parameters.change", json!({"name": param, "expression": "-2"}));
    assert!(s.world_state().unwrap().sketch(1).is_some(), "sketch must stay visible after negative offset edit: {changed}");
    let sk = sketch(&s);
    assert_eq!(sk.curves.len(), curve_count);
    assert!(box_is(&sk, &out, [-18.0, -13.0], [18.0, 13.0]), "flipped inward after extrude: {:?}", bounds(&sk, &out));
}

/// #21336: negative values also work through a referenced user parameter, symmetric offsets, and
/// multi-instance ladders; zero or collapsing offset values are refused cleanly without wiping the
/// sketch.
#[test]
fn offset_negative_user_param_symmetric_ladder_and_refusal() {
    // 1. Driven by a user parameter whose sign flips from +2 to -2 and back.
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "off", "expression": "2 mm"}));
    let r = run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [20, 15]}));
    let l = ids(&r["curves"]);
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": "off", "side": [0, -25]}));
    let out = ids(&o["curves"]);
    assert!(box_is(&sketch(&s), &out, [-22.0, -17.0], [22.0, 17.0]));
    let r_neg = run(&mut s, "parameters.change", json!({"name": "off", "expression": "-2 mm"}));
    assert_eq!(r_neg["errors"], json!([]), "{r_neg}");
    assert!(box_is(&sketch(&s), &out, [-18.0, -13.0], [18.0, 13.0]), "negative user param flips inward: {:?}", bounds(&sketch(&s), &out));
    let r_pos = run(&mut s, "parameters.change", json!({"name": "off", "expression": "2 mm"}));
    assert_eq!(r_pos["errors"], json!([]), "{r_pos}");
    assert!(box_is(&sketch(&s), &out, [-22.0, -17.0], [22.0, 17.0]), "positive user param flips back outward: {:?}", bounds(&sketch(&s), &out));

    // Zero or collapsing distance is refused and leaves the sketch untouched.
    let before = s.doc.to_json();
    let e_zero = s.execute("parameters.change", &json!({"name": "off", "expression": "0 mm"})).unwrap_err().to_string();
    assert!(e_zero.contains("the values were not changed"), "{e_zero}");
    assert_eq!(s.doc.to_json(), before);
    let e_collapse = s.execute("parameters.change", &json!({"name": "off", "expression": "-20 mm"})).unwrap_err().to_string();
    assert!(e_collapse.contains("the values were not changed"), "{e_collapse}");
    assert_eq!(s.doc.to_json(), before);
    assert!(s.world_state().unwrap().sketch(1).is_some());

    // 2. Direct negative edit that would collapse the flipped offset is also refused cleanly.
    let param = o["param"].as_str().unwrap().to_string();
    let e_direct = s.execute("parameters.change", &json!({"name": param, "expression": "-20"})).unwrap_err().to_string();
    assert!(e_direct.contains("the values were not changed"), "{e_direct}");
    assert_eq!(s.doc.to_json(), before);

    // 3. Symmetric offset: editing the shared parameter to -3 swaps both sides cleanly.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 2, "symmetric": true}));
    let (a, b) = (side_curves(&o, 0), side_curves(&o, 1));
    let param = o["param"].as_str().unwrap().to_string();
    let a_was_inner = box_is(&sketch(&s), &a, [2.0, 2.0], [38.0, 28.0]);
    let changed = run(&mut s, "parameters.change", json!({"name": param, "expression": "-3"}));
    assert_eq!(changed["errors"], json!([]), "{changed}");
    let sk = sketch(&s);
    if a_was_inner {
        assert!(box_is(&sk, &a, [-3.0, -3.0], [43.0, 33.0]), "{:?}", bounds(&sk, &a));
        assert!(box_is(&sk, &b, [3.0, 3.0], [37.0, 27.0]), "{:?}", bounds(&sk, &b));
    } else {
        assert!(box_is(&sk, &a, [3.0, 3.0], [37.0, 27.0]), "{:?}", bounds(&sk, &a));
        assert!(box_is(&sk, &b, [-3.0, -3.0], [43.0, 33.0]), "{:?}", bounds(&sk, &b));
    }

    // 4. Multi-instance offset ladder: editing the shared parameter to -2 flips all 3 rings inward.
    let mut s = new_sketch();
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    let l = ids(&r["curves"]);
    let o = run(&mut s, "sketch.offset", json!({"curves": [l[0]], "distance": 2, "side": [20, -10], "instances": 3}));
    let param = o["param"].as_str().unwrap().to_string();
    offset_rings(&sketch(&s), &o, &[2.0, 4.0, 6.0]);
    let changed = run(&mut s, "parameters.change", json!({"name": param, "expression": "-2"}));
    assert_eq!(changed["errors"], json!([]), "{changed}");
    let sk = sketch(&s);
    for (index, inset) in [2.0, 4.0, 6.0].into_iter().enumerate() {
        let curves = side_curves(&o, index);
        assert!(box_is(&sk, &curves, [inset, inset], [40.0 - inset, 30.0 - inset]), "ring {}: {:?}", index + 1, bounds(&sk, &curves));
    }

    // 5. Combined source + offset edit that collapses the offset against the solved source
    // geometry (circle r=10 -> 3, inward offset 2 -> 5) is refused cleanly without wiping the
    // sketch.
    let mut s = new_sketch();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}))["curves"])[0].clone();
    let dim_r = run(&mut s, "sketch.dimension", json!({"entities": [circle], "type": "radius", "value": 10}))["param"].as_str().unwrap().to_string();
    let o = run(&mut s, "sketch.offset", json!({"curves": [circle], "distance": 2, "side": [0, 0]}));
    let dim_off = o["param"].as_str().unwrap().to_string();
    let before = s.doc.to_json();
    let e_combined = s.execute("parameters.change", &json!({"changes": {dim_r.clone(): "3 mm", dim_off: "5 mm"}})).unwrap_err().to_string();
    assert!(e_combined.contains("the values were not changed"), "{e_combined}");
    assert_eq!(s.doc.to_json(), before);
    assert!(s.world_state().unwrap().sketch(1).is_some());
    // Shrinking only the source circle below the existing inward offset is also refused cleanly.
    let e_shrink = s.execute("parameters.change", &json!({"name": dim_r, "expression": "1 mm"})).unwrap_err().to_string();
    assert!(e_shrink.contains("the values were not changed"), "{e_shrink}");
    assert_eq!(s.doc.to_json(), before);
    assert!(s.world_state().unwrap().sketch(1).is_some());
}

/// The fit points of drawn 3D curve `id`, rounded to a micrometre.
fn wire_fit(s: &Session, id: &str) -> Vec<[f64; 3]> {
    let r = |v: f64| (v * 1000.0).round() / 1000.0;
    let sk = sketch(s);
    sk.wires.iter().find(|w| w.id == id).map(|w| w.fit.iter().map(|p| [r(p.x), r(p.y), r(p.z)]).collect()).unwrap_or_default()
}

/// The issue's own steps (#23110): a line on XY with its start moved 60 mm up is a drawn 3D
/// line, and Break splits it at the place picked over it, as it splits a line on the plane.
#[test]
fn break_splits_a_line_moved_off_the_sketch_plane() {
    let mut s = new_sketch();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [200, 0]]}))["curves"])[0].clone();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.move", json!({"entities": [format!("{line}.start")], "z": 60}));
    let wire = sketch(&s).wires[0].id.clone();
    let undo = s.undo.len();
    let result = run(&mut s, "sketch.break", json!({"curve": wire, "at": [150, 0]}));
    let pieces = ids(&result["curves"]);
    assert_eq!(pieces.len(), 2, "{result}");
    assert_eq!(pieces[0], wire);
    assert_eq!(ids(&result["created"]["wires"]), vec![pieces[1].clone()], "{result}");
    // 150 of 200 mm along: three quarters of the way down from 60 mm.
    assert_eq!(wire_fit(&s, &pieces[0]), vec![[0.0, 0.0, 60.0], [150.0, 0.0, 15.0]]);
    assert_eq!(wire_fit(&s, &pieces[1]), vec![[150.0, 0.0, 15.0], [200.0, 0.0, 0.0]]);
    assert_eq!(s.undo.len(), undo + 1);
    // The pieces stay joined: moving the cut moves both ends there.
    let sk = sketch(&s);
    assert!(
        sk.wire_constraints.iter().any(|c| matches!(&c.kind, solidcraft_sketch::WireConstraintKind::Coincident { a, b }
            if [a.wire.as_str(), b.wire.as_str()].contains(&pieces[0].as_str()) && [a.wire.as_str(), b.wire.as_str()].contains(&pieces[1].as_str()))),
        "{:?}",
        sk.wire_constraints
    );
    // Several places at once, as `points`, give a piece between each.
    let more = run(&mut s, "sketch.break", json!({"curve": pieces[0], "points": [[100, 0], [50, 0]]}));
    let three = ids(&more["curves"]);
    assert_eq!(three.len(), 3, "{more}");
    assert_eq!(wire_fit(&s, &three[1]), vec![[50.0, 0.0, 45.0], [100.0, 0.0, 30.0]]);
    // A plane line in the same sketch still breaks as before.
    let planar = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 20], [200, 20]], "infer": false}))["curves"])[0].clone();
    let result = run(&mut s, "sketch.break", json!({"curve": planar, "points": [[150, 20]]}));
    assert_eq!(ids(&result["curves"]).len(), 2);
}

/// A drawn 3D arc breaks into arcs of its own circle, and a constraint on its end goes with
/// the end to the last piece (#23110).
#[test]
fn break_splits_a_3d_arc_into_arcs_of_its_circle_and_moves_its_end_constraints() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    // A half circle of radius 50 standing up in XZ, from (50, 0, 0) over (0, 0, 50) to (-50, 0, 0).
    let arc = ids(&run(&mut s, "sketch.arc3d", json!({"start": [50, 0, 0], "through": [0, 0, 50], "end": [-50, 0, 0]}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{arc}.end")}));
    // Picked over (35.355, 0) on XY: the point of the arc at 45 degrees.
    let h = 50.0 * std::f64::consts::FRAC_1_SQRT_2;
    let result = run(&mut s, "sketch.break", json!({"curve": arc, "at": [h, 0]}));
    let pieces = ids(&result["curves"]);
    assert_eq!(pieces.len(), 2, "{result}");
    let sk = sketch(&s);
    for id in &pieces {
        let w = sk.wires.iter().find(|w| &w.id == id).unwrap();
        let a = w.arc.expect("each piece is an exact arc");
        assert!((a.radius - 50.0).abs() < 1e-9 && a.center.dist(solidcraft_kernel::api::record::Vec3::ZERO) < 1e-9, "{a:?}");
    }
    let r = |v: f64| (v * 1000.0).round() / 1000.0;
    let cut = r(h);
    assert_eq!(wire_fit(&s, &pieces[0])[2], [cut, 0.0, cut]);
    assert_eq!(wire_fit(&s, &pieces[1])[0], [cut, 0.0, cut]);
    assert_eq!(wire_fit(&s, &pieces[1])[2], [-50.0, 0.0, 0.0]);
    let fixed: Vec<_> = sk
        .wire_constraints
        .iter()
        .filter_map(|c| match &c.kind {
            solidcraft_sketch::WireConstraintKind::Fix { p, .. } => Some((p.wire.clone(), p.index)),
            _ => None,
        })
        .collect();
    assert_eq!(fixed, vec![(pieces[1].clone(), 2)]);
}

/// Break cuts a drawn 3D line where a parameter change has put it, not where it was drawn: the
/// line, 100 mm by parameter `run`, is 200 mm long after the change, so (150, 0) is on it.
#[test]
fn break_cuts_a_3d_line_where_a_parameter_change_put_it() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let sketch = s.active_sketch.unwrap();
    let line = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 0]]}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{line}.start")}));
    run(&mut s, "sketch.constraint.along_axis", json!({"line": line, "axis": "x"}));
    run(&mut s, "sketch.dimension", json!({"entities": [line], "value": "run = 100"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "run", "expression": "200 mm"}));
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    let pieces = ids(&run(&mut s, "sketch.break", json!({"curve": line, "at": [150, 0]}))["curves"]);
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    assert_eq!(wire_fit(&s, &pieces[0]), vec![[0.0, 0.0, 0.0], [150.0, 0.0, 0.0]]);
    assert_eq!(wire_fit(&s, &pieces[1]), vec![[150.0, 0.0, 0.0], [200.0, 0.0, 0.0]]);
}

/// A place just inside a 3D arc's start, where it lies behind the first chord of the arc's
/// samples, still cuts the arc on its circle; and the hair-long first piece keeps that circle
/// instead of being refitted from three points that round to one line.
#[test]
fn break_cuts_a_3d_arc_a_hair_from_its_start() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    // A half circle of radius 200 about the origin, on XY, from (200, 0, 0) to (-200, 0, 0).
    let arc = ids(&run(&mut s, "sketch.arc3d", json!({"start": [200, 0, 0], "through": [0, 200, 0], "end": [-200, 0, 0]}))["curves"])[0].clone();
    // Over the circle at an angle of 1e-8 rad: 0.002 µm along the arc from its start, which is
    // past the 0.001 µm in which a place counts as the end, and 0.01 mm outside the circle.
    let result = run(&mut s, "sketch.break", json!({"curve": arc, "at": [200.01, 0.000002]}));
    let pieces = ids(&result["curves"]);
    assert_eq!(pieces.len(), 2, "{result}");
    let sk = sketch(&s);
    for id in &pieces {
        let a = sk.wires.iter().find(|w| &w.id == id).unwrap().arc.expect("each piece is an exact arc");
        assert!((a.radius - 200.0).abs() < 1e-9 && a.center.len() < 1e-9, "{a:?}");
    }
    let cut = sk.wires.iter().find(|w| w.id == pieces[0]).unwrap().arc.unwrap().end;
    assert!((cut.x - 200.0).abs() < 1e-9 && (cut.y - 2e-6).abs() < 1e-7 && cut.z.abs() < 1e-12, "{cut:?}");
}

/// #38073: Break on a curve that nothing crosses said only "nothing to break at there". It says
/// what the curve needs, and with that done the same pick splits it.
#[test]
fn break_on_a_curve_that_nothing_crosses_says_what_it_needs() {
    let mut s = new_sketch();
    let spline = ids(&run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 12], [25, 3], [40, 15]]}))["curves"])[0].clone();
    let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0, -20], [40, -20]]}))["curves"])[0].clone();
    let circle = ids(&run(&mut s, "sketch.circle.center", json!({"center": [80, 0], "diameter": 20}))["curves"])[0].clone();
    let refuse = |s: &mut Session, curve: &str, at: [f64; 2]| {
        let before = s.doc.to_json();
        let error = s.execute("sketch.break", &json!({"curve": curve, "at": at})).unwrap_err().to_string();
        assert_eq!(s.doc.to_json(), before);
        error
    };
    for (curve, at) in [(&spline, [20.0, 8.0]), (&line, [20.0, -20.0])] {
        let error = refuse(&mut s, curve, at);
        assert!(error.contains(BREAK_NEEDS_A_PLACE) && error.ends_with(BREAK_OR_POINTS), "{error}");
    }
    assert!(refuse(&mut s, &circle, [90.0, 0.0]).contains(BREAK_NEEDS_TWO_PLACES));
    // One place is enough for an open curve; a closed one needs a second.
    for on in [format!("on:{spline}:20,8"), format!("on:{line}:20,-20"), format!("on:{circle}:90,0")] {
        run(&mut s, "sketch.point", json!({"point": on}));
    }
    assert!(refuse(&mut s, &circle, [80.0, 10.0]).contains(BREAK_NEEDS_TWO_PLACES));
    run(&mut s, "sketch.point", json!({"point": format!("on:{circle}:70,0")}));
    // No points given is another mistake: these curves have places to break at.
    for curve in [&spline, &line, &circle] {
        let error = s.execute("sketch.break", &json!({"curve": curve, "points": []})).unwrap_err().to_string();
        assert!(!error.contains(BREAK_NEEDS_A_PLACE) && !error.contains(BREAK_NEEDS_TWO_PLACES), "{curve}: {error}");
    }
    for (curve, at) in [(spline, [30.0, 8.0]), (line, [30.0, -20.0]), (circle, [80.0, 10.0])] {
        let result = run(&mut s, "sketch.break", json!({"curve": curve, "at": at}));
        assert_eq!(ids(&result["curves"]).len(), 2, "{curve}: {result}");
    }
}

/// What Break still refuses on a drawn 3D curve, each leaving the design and the undo history
/// as they were: a place on its end or off it, a 3D spline, and a line held equal to another.
#[test]
fn break_refuses_what_it_cannot_split_on_a_drawn_3d_curve() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let line = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 50]]}))["curves"])[0].clone();
    let spline = ids(&run(&mut s, "sketch.spline3d", json!({"points": [[0, 50, 0], [50, 60, 20], [100, 50, 0]]}))["curves"])[0].clone();
    let other = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, -50, 0], [100, -50, 50]]}))["curves"])[0].clone();
    let before = s.doc.to_json();
    let undo = s.undo.len();
    for (p, want) in [
        (json!({"curve": line, "at": [100, 0]}), "already broken there"),
        (json!({"curve": line, "at": [150, 0]}), "nothing to break at there"),
        (json!({"curve": spline, "at": [50, 55]}), "Break splits 3D lines and arcs"),
    ] {
        let error = s.execute("sketch.break", &p).unwrap_err().to_string();
        assert!(error.contains(want), "{p}: {error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
    run(&mut s, "sketch.constraint.equal", json!({"a": line, "b": other}));
    let error = s.execute("sketch.break", &json!({"curve": line, "at": [50, 0]})).unwrap_err().to_string();
    assert!(error.contains("as long as another line"), "{error}");
}

/// `translate` is how far to move, not a place, so a bad one is called a move (#23215).
#[test]
fn a_bad_translate_is_named_as_a_move_not_a_point() {
    for cmd in ["sketch.move", "sketch.transform"] {
        let mut s = new_sketch();
        let line = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "connect": false}))["curves"])[0].clone();
        let e = s.execute(cmd, &json!({"entities": [line], "translate": "far"})).expect_err("a bad translate is refused").to_string();
        assert!(e.contains("`translate` must be a move [x, y]"), "{cmd}: {e}");
    }
}

/// 3D sketch Trim on drawn 3D lines (#25678): shortens end pieces, splits middle pieces, trims
/// vertical struts with 3D picks, cuts against 2D planar base curves, deletes uncrossed wires,
/// and refuses 3D splines cleanly.
#[test]
fn trim_shortens_and_splits_3d_lines_against_3d_wires_and_planar_curves() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));

    // 1. Cross two 3D lines at (50, 0, 20) and trim the overhanging end using a 2D [x, y] pick.
    let beam = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 20], [100, 0, 20]]}))["curves"])[0].clone();
    let _cross_a = ids(&run(&mut s, "sketch.line3d", json!({"points": [[50, -30, 20], [50, 30, 20]]}))["curves"])[0].clone();
    let res = run(&mut s, "sketch.trim", json!({"curve": beam, "at": [80, 0]}));
    assert_eq!(res["result"]["trimmed"], beam, "{res}");
    assert_eq!(wire_fit(&s, &beam), vec![[0.0, 0.0, 20.0], [50.0, 0.0, 20.0]]);

    // 2. Split a 3D line by trimming its middle piece between two crossing 3D lines.
    let span = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, 50, 10], [90, 50, 10]]}))["curves"])[0].clone();
    run(&mut s, "sketch.constraint.fix", json!({"entity": format!("{span}.end")}));
    let _cut1 = ids(&run(&mut s, "sketch.line3d", json!({"points": [[30, 30, 10], [30, 70, 10]]}))["curves"])[0].clone();
    let _cut2 = ids(&run(&mut s, "sketch.line3d", json!({"points": [[60, 30, 10], [60, 70, 10]]}))["curves"])[0].clone();
    let split = run(&mut s, "sketch.trim", json!({"curve": span, "at": [45, 50, 10]}));
    assert_eq!(split["result"]["trimmed"], span, "{split}");
    let created = ids(&split["created"]["wires"]);
    assert_eq!(created.len(), 1, "{split}");
    assert_eq!(wire_fit(&s, &span), vec![[0.0, 50.0, 10.0], [30.0, 50.0, 10.0]]);
    assert_eq!(wire_fit(&s, &created[0]), vec![[60.0, 50.0, 10.0], [90.0, 50.0, 10.0]]);
    // Fix on the original end moved to the created second piece.
    assert!(
        sketch(&s)
            .wire_constraints
            .iter()
            .any(|c| matches!(&c.kind, solidcraft_sketch::WireConstraintKind::Fix { p, .. } if p.wire == created[0] && p.index == 1)),
        "{:?}",
        sketch(&s).wire_constraints
    );

    // 3. Dead-vertical 3D strut trimmed at its upper half using a 3D [x, y, z] pick.
    let strut = ids(&run(&mut s, "sketch.line3d", json!({"points": [[-40, 0, 0], [-40, 0, 60]]}))["curves"])[0].clone();
    let _brace = ids(&run(&mut s, "sketch.line3d", json!({"points": [[-60, 0, 30], [-20, 0, 30]]}))["curves"])[0].clone();
    let trimmed_strut = run(&mut s, "sketch.trim", json!({"curve": strut, "at": [-40, 0, 50]}));
    assert_eq!(trimmed_strut["result"]["trimmed"], strut, "{trimmed_strut}");
    assert_eq!(wire_fit(&s, &strut), vec![[-40.0, 0.0, 0.0], [-40.0, 0.0, 30.0]]);

    // 4. Hybrid skeleton: a 3D diagonal crossing a 2D base line on the XY plane is trimmed at it.
    let _planar = ids(&run(&mut s, "sketch.line", json!({"points": [[-10, -40], [10, -40]], "infer": false}))["curves"])[0].clone();
    let diag = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, -40, -20], [0, -40, 20]]}))["curves"])[0].clone();
    let trimmed_diag = run(&mut s, "sketch.trim", json!({"curve": diag, "at": [0, -40, -10]}));
    assert_eq!(trimmed_diag["result"]["trimmed"], diag, "{trimmed_diag}");
    assert_eq!(wire_fit(&s, &diag), vec![[0.0, -40.0, 0.0], [0.0, -40.0, 20.0]]);

    // 5. Uncrossed 3D line is deleted whole.
    let lone = ids(&run(&mut s, "sketch.line3d", json!({"points": [[200, 0, 0], [220, 0, 10]]}))["curves"])[0].clone();
    let del = run(&mut s, "sketch.trim", json!({"curve": lone, "at": [210, 0, 5]}));
    assert_eq!(del["result"]["deleted"], lone, "{del}");
    assert!(sketch(&s).wire_index(&lone).is_none());

    // 6. 3D splines are refused cleanly.
    let spline = ids(&run(&mut s, "sketch.spline3d", json!({"points": [[0, 100, 0], [20, 110, 10], [40, 100, 0]]}))["curves"])[0].clone();
    let err = s.execute("sketch.trim", &json!({"curve": spline, "at": [20, 110, 10]})).unwrap_err().to_string();
    assert!(err.contains("drawn 3D lines and arcs"), "{err}");
}

/// 3D sketch Trim on a drawn 3D arc keeps its exact circle and trims at a crossing 3D line (#25678).
#[test]
fn trim_trims_3d_arc_against_3d_line() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let arc = ids(&run(&mut s, "sketch.arc3d", json!({"start": [50, 0, 0], "through": [0, 0, 50], "end": [-50, 0, 0]}))["curves"])[0].clone();
    let _cutter = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, -20, 50], [0, 20, 50]]}))["curves"])[0].clone();
    let res = run(&mut s, "sketch.trim", json!({"curve": arc, "at": [-35, 0, 35]}));
    assert_eq!(res["result"]["trimmed"], arc, "{res}");
    let sk = sketch(&s);
    let w = sk.wires.iter().find(|w| w.id == arc).unwrap();
    let a = w.arc.expect("trimmed 3D arc stays an exact arc");
    assert!((a.radius - 50.0).abs() < 1e-9 && a.center.len() < 1e-9, "{a:?}");
    assert_eq!(wire_fit(&s, &arc)[0], [50.0, 0.0, 0.0]);
    assert_eq!(wire_fit(&s, &arc)[2], [0.0, 0.0, 50.0]);
}

/// 3D sketch Extend on drawn 3D lines and arcs (#25678): single-curve extend to another 3D wire,
/// to a 2D planar curve, to the default 50 mm reach, adding a segment from a joined end,
/// two-curve 3D extend to a 3D intersection (refusing skew lines), and extending a 3D arc.
#[test]
fn extend_grows_3d_lines_and_arcs_to_3d_wires_and_planar_curves() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));

    // 1. Free 3D line extends to meet a 3D wall line and joins there.
    let stub = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 25], [30, 0, 25]]}))["curves"])[0].clone();
    let _wall = ids(&run(&mut s, "sketch.line3d", json!({"points": [[80, -20, 25], [80, 20, 25]]}))["curves"])[0].clone();
    let ext = run(&mut s, "sketch.extend", json!({"curve": stub, "at": [28, 0]}));
    assert_eq!(ext["moved"], format!("{stub}.end"), "{ext}");
    assert_eq!(wire_fit(&s, &stub), vec![[0.0, 0.0, 25.0], [80.0, 0.0, 25.0]]);

    // 2. Vertical 3D line extends down to meet a 2D planar base line on the XY plane.
    let _base = ids(&run(&mut s, "sketch.line", json!({"points": [[-20, 40], [20, 40]], "infer": false}))["curves"])[0].clone();
    let drop = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, 40, 50], [0, 40, 15]]}))["curves"])[0].clone();
    let ext2 = run(&mut s, "sketch.extend", json!({"curve": drop, "at": [0, 40, 16]}));
    assert_eq!(ext2["moved"], format!("{drop}.end"), "{ext2}");
    assert_eq!(wire_fit(&s, &drop), vec![[0.0, 40.0, 50.0], [0.0, 40.0, 0.0]]);

    // 3. Extending a joined end leaves the corner in place and adds a new 3D line segment.
    let corner_a = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, -50, 10], [20, -50, 10]]}))["curves"])[0].clone();
    let _corner_b = ids(&run(&mut s, "sketch.line3d", json!({"points": [[20, -50, 10], [20, -30, 10]]}))["curves"])[0].clone();
    let _stop = ids(&run(&mut s, "sketch.line3d", json!({"points": [[50, -60, 10], [50, -40, 10]]}))["curves"])[0].clone();
    let ext3 = run(&mut s, "sketch.extend", json!({"curve": corner_a, "at": [19, -50, 10]}));
    let added = ext3["moved"].as_str().unwrap().to_string();
    assert_ne!(added, format!("{corner_a}.end"));
    assert_eq!(wire_fit(&s, &corner_a), vec![[0.0, -50.0, 10.0], [20.0, -50.0, 10.0]]);
    assert_eq!(wire_fit(&s, &added), vec![[20.0, -50.0, 10.0], [50.0, -50.0, 10.0]]);

    // 4. Unobstructed 3D line grows by 50 mm along its direction.
    let free = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, 100, 100], [10, 100, 100]]}))["curves"])[0].clone();
    run(&mut s, "sketch.extend", json!({"curve": free, "at": [9, 100, 100]}));
    assert_eq!(wire_fit(&s, &free), vec![[0.0, 100.0, 100.0], [60.0, 100.0, 100.0]]);

    // 5. Two-curve 3D extend grows both lines to their 3D meeting point and joins them.
    let p_a = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 80], [20, 0, 80]]}))["curves"])[0].clone();
    let p_b = ids(&run(&mut s, "sketch.line3d", json!({"points": [[40, -30, 80], [40, -10, 80]]}))["curves"])[0].clone();
    run(&mut s, "sketch.extend", json!({"curves": [p_a, p_b]}));
    assert_eq!(wire_fit(&s, &p_a), vec![[0.0, 0.0, 80.0], [40.0, 0.0, 80.0]]);
    assert_eq!(wire_fit(&s, &p_b), vec![[40.0, -30.0, 80.0], [40.0, 0.0, 80.0]]);

    // 6. Two skew 3D lines that do not meet in 3D are refused cleanly.
    let skew_a = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 200], [10, 0, 200]]}))["curves"])[0].clone();
    let skew_b = ids(&run(&mut s, "sketch.line3d", json!({"points": [[30, 0, 210], [30, 10, 210]]}))["curves"])[0].clone();
    let err = s.execute("sketch.extend", &json!({"curves": [skew_a, skew_b]})).unwrap_err().to_string();
    assert!(err.contains("do not meet in 3D"), "{err}");

    // 7. A 3D arc extends along its circle to meet a crossing 3D line.
    let arc = ids(
        &run(&mut s, "sketch.arc3d", json!({"start": [50, 200, 0], "through": [35.3553390593, 200, 35.3553390593], "end": [0, 200, 50]}))["curves"]
    )[0]
    .clone();
    let _arc_stop = ids(&run(&mut s, "sketch.line3d", json!({"points": [[-50, 190, 0], [-50, 210, 0]]}))["curves"])[0].clone();
    run(&mut s, "sketch.extend", json!({"curve": arc, "at": [0, 200, 50]}));
    assert_eq!(wire_fit(&s, &arc)[2], [-50.0, 200.0, 0.0]);
}

/// 3D Trim and Extend preview helpers return world polylines matching what the commands do (#25678).
#[test]
fn trim_and_extend_3d_previews_match_execution() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    let sid = s.active_sketch.unwrap();
    let line = ids(&run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 40], [100, 0, 40]]}))["curves"])[0].clone();
    let _cutter = ids(&run(&mut s, "sketch.line3d", json!({"points": [[60, -20, 40], [60, 20, 40]]}))["curves"])[0].clone();
    let _stop = ids(&run(&mut s, "sketch.line3d", json!({"points": [[130, -20, 40], [130, 20, 40]]}))["curves"])[0].clone();

    let trim_pv =
        crate::cmd::trim_wire_piece(&s, sid, &line, solidcraft_sketch::WirePick::World(solidcraft_kernel::api::record::Vec3::new(80.0, 0.0, 40.0)))
            .expect("trim preview for 3D wire");
    assert_eq!(trim_pv.first().copied(), Some(solidcraft_kernel::api::record::Vec3::new(60.0, 0.0, 40.0)));
    assert_eq!(trim_pv.last().copied(), Some(solidcraft_kernel::api::record::Vec3::new(100.0, 0.0, 40.0)));

    let ext_pv = crate::cmd::extend_wire_preview(
        &s,
        sid,
        &line,
        solidcraft_sketch::WirePick::World(solidcraft_kernel::api::record::Vec3::new(95.0, 0.0, 40.0)),
    )
    .expect("extend preview for 3D wire");
    assert_eq!(ext_pv.first().copied(), Some(solidcraft_kernel::api::record::Vec3::new(100.0, 0.0, 40.0)));
    assert_eq!(ext_pv.last().copied(), Some(solidcraft_kernel::api::record::Vec3::new(130.0, 0.0, 40.0)));

    // Out-of-range unobstructed 50 mm fallback is not previewed (matches execution refusal).
    let near_limit = ids(&run(&mut s, "sketch.line3d", json!({"points": [[999_999_980, 0, 0], [999_999_990, 0, 0]]}))["curves"])[0].clone();
    assert!(
        crate::cmd::extend_wire_preview(
            &s,
            sid,
            &near_limit,
            solidcraft_sketch::WirePick::World(solidcraft_kernel::api::record::Vec3::new(999_999_990.0, 0.0, 0.0)),
        )
        .is_none(),
        "preview must not show an extension past MAX_COORD"
    );
}

/// Edge cases for 3D Trim/Extend: non-orthogonal arc-arc plane intersection, same-circle arc
/// continuation refusal, pair Extend refusing arc self-closure, and invalid object `z` rejection.
#[test]
fn trim_and_extend_3d_handle_non_orthogonal_arcs_and_edge_cases() {
    let mut s = new_sketch();
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));

    // 1. Two non-orthogonal 3D arcs meeting on the line y = 4, z = 0 (planes z = 0 and 0.6y + 0.8z = 2.4).
    // Arc 1 in z = 0 centered at (0, 0, 0), radius 5, passing through (3, 4, 0) and (-3, 4, 0).
    let arc1 = ids(&run(&mut s, "sketch.arc3d", json!({"start": [5, 0, 0], "through": [0, 5, 0], "end": [-5, 0, 0]}))["curves"])[0].clone();
    // Arc 2 in plane 0.6y + 0.8z = 2.4 (normal (0, 0.6, 0.8)), centered at (0, 4, 0), radius 3,
    // lying in that plane with tangent directions (1, 0, 0) and (0, 0.8, -0.6).
    let _arc2 = ids(&run(&mut s, "sketch.arc3d", json!({"start": [3, 4, 0], "through": [0, 6.4, -1.8], "end": [-3, 4, 0]}))["curves"])[0].clone();
    let trimmed = run(&mut s, "sketch.trim", json!({"curve": arc1, "at": [0, 5, 0]}));
    assert_eq!(trimmed["result"]["trimmed"], arc1, "{trimmed}");
    let created = ids(&trimmed["created"]["wires"]);
    assert_eq!(created.len(), 1, "middle of arc1 between (3,4,0) and (-3,4,0) splits into two arcs: {trimmed}");
    assert_eq!(wire_fit(&s, &arc1)[2], [3.0, 4.0, 0.0]);
    assert_eq!(wire_fit(&s, &created[0])[0], [-3.0, 4.0, 0.0]);

    // 2. Extending an arc into a same-circle continuation arc is refused.
    let q1 =
        ids(&run(&mut s, "sketch.arc3d", json!({"start": [10, 50, 0], "through": [7.0710678119, 57.0710678119, 0], "end": [0, 60, 0]}))["curves"])[0]
            .clone();
    let _q2 =
        ids(&run(&mut s, "sketch.arc3d", json!({"start": [0, 60, 0], "through": [-7.0710678119, 57.0710678119, 0], "end": [-10, 50, 0]}))["curves"])
            [0]
        .clone();
    let err = s.execute("sketch.extend", &json!({"curve": q1, "at": [0, 60, 0]})).unwrap_err().to_string();
    assert!(err.contains("connected to other geometry"), "{err}");

    // 3. Pair Extend refuses growing an arc's far end all the way onto its own start point.
    let quarter =
        ids(&run(&mut s, "sketch.arc3d", json!({"start": [10, -50, 0], "through": [7.0710678119, -42.9289321881, 0], "end": [0, -40, 0]}))["curves"])
            [0]
        .clone();
    // Tangent line x = 10 meets the quarter arc's circle only at its start point (10, -50, 0).
    let ray = ids(&run(&mut s, "sketch.line3d", json!({"points": [[10, -70, 0], [10, -60, 0]]}))["curves"])[0].clone();
    let err = s.execute("sketch.extend", &json!({"curves": [quarter, ray], "at": [[0, -40, 0], [10, -60, 0]]})).unwrap_err().to_string();
    assert!(err.contains("neither end"), "{err}");

    // 4. Invalid `z` in an object pick is rejected instead of falling back to 2D.
    let bad_z = s.execute("sketch.trim", &json!({"curve": ray, "at": {"x": 10, "y": -65, "z": "bad"}})).unwrap_err().to_string();
    assert!(bad_z.contains("`at` must be a point"), "{bad_z}");
}

// #28132: `copy_through` (mirror, and move or rotate with copy) finds each point's copy in a hash
// map and makes its ids through a `SketchBatch`, instead of reading the point map from its front
// for every point a copied curve uses and searching every id of the sketch for every new point
// and curve. The code before is kept here as the reference: the new one must give the same
// result, the same error and the same sketch after, bit for bit.

thread_local! {
    static MAP_PROBES: Cell<usize> = const { Cell::new(0) };
    static ID_SCANS: Cell<usize> = const { Cell::new(0) };
}

/// Pairs of the point map read to find the copies of points.
pub(super) fn count_map_probes(pairs: usize) {
    MAP_PROBES.with(|c| c.set(c.get().saturating_add(pairs)));
}

/// Searches of every id the sketch holds.
pub(super) fn count_id_scan() {
    ID_SCANS.with(|c| c.set(c.get().saturating_add(1)));
}

/// The counts since the last call: (point-map pairs read, whole-sketch id searches).
fn take_counts() -> (usize, usize) {
    (MAP_PROBES.with(|c| c.replace(0)), ID_SCANS.with(|c| c.replace(0)))
}

/// `copy_through` before #28132, counted: each lookup of the point map reads its pairs from the
/// front up to the point's own (all of them when it has none), and each `Sketch::add_point` and
/// `Sketch::fresh` searches every id the sketch holds for the first id it tries.
fn copy_through_reference(
    sk: &mut Sketch,
    cs: &[usize],
    ps: &[usize],
    f: &dyn Fn(Vec2) -> Vec2,
    flip: bool,
    keep: &dyn Fn(Vec2) -> bool,
    scale_r: f64,
) -> Result<(Vec<usize>, Vec<(usize, usize)>)> {
    let mut sources = cs.to_vec();
    let spline_ids: std::collections::BTreeSet<String> = cs
        .iter()
        .filter_map(|index| sk.curves.get(*index))
        .filter(|curve| matches!(curve.kind, CurveKind::Spline { .. }))
        .map(|curve| curve.id.clone())
        .collect();
    sources.extend(
        sk.curves
            .iter()
            .enumerate()
            .filter_map(|(index, curve)| curve.spline_guide_owner().is_some_and(|parent| spline_ids.contains(parent)).then_some(index)),
    );
    let mut seen = std::collections::BTreeSet::new();
    sources.retain(|source| seen.insert(*source));
    if sk.curves.len().saturating_add(sources.len()) > solidcraft_sketch::limits::max_curves() {
        return Err(solidcraft_sketch::SketchError::TooLarge.into());
    }
    let pts = involved_points(sk, &sources, ps);
    let mut map: Vec<(usize, usize)> = Vec::new();
    for q in &pts {
        let pos = sk.point(*q).unwrap_or_default();
        let n = if keep(pos) {
            *q
        } else {
            count_id_scan();
            sk.add_point(f(pos), None)?
        };
        map.push((*q, n));
    }
    let m = |q: usize| {
        count_map_probes(map.iter().position(|x| x.0 == q).map_or(map.len(), |i| i + 1));
        map.iter().find(|x| x.0 == q).map(|x| x.1).unwrap_or(q)
    };
    let mut made = Vec::new();
    let mut clones = Vec::new();
    let mut curve_map = std::collections::BTreeMap::new();
    for c in &sources {
        let Some(cu) = sk.curves.get(*c).cloned() else { continue };
        let mut kind = cu.kind.clone();
        kind.map_points(&m);
        let helper_line = cu.spline_guide_owner().is_some();
        let (kind, prefix) = match cu.kind {
            CurveKind::Ellipse { r, .. } => {
                if let CurveKind::Ellipse { r: slot, .. } = &mut kind {
                    *slot = r * scale_r;
                }
                (kind, "e")
            }
            CurveKind::Spline { .. } => (kind, "s"),
            CurveKind::Conic { .. } => (kind, "n"),
            CurveKind::Line { a, b } => (CurveKind::Line { a: m(a), b: m(b) }, if helper_line { "h" } else { "l" }),
            CurveKind::Circle { c, r } => (CurveKind::Circle { c: m(c), r: r * scale_r }, "c"),
            CurveKind::Arc { c, a, b } => {
                if flip {
                    (CurveKind::Arc { c: m(c), a: m(b), b: m(a) }, "a")
                } else {
                    (CurveKind::Arc { c: m(c), a: m(a), b: m(b) }, "a")
                }
            }
        };
        count_id_scan();
        let id = sk.fresh(prefix)?;
        let infinite = cu.infinite && matches!(kind, CurveKind::Line { .. });
        let clone = Curve {
            id,
            kind,
            construction: cu.construction,
            reversed: if flip { !cu.reversed } else { cu.reversed },
            link: None,
            centerline: false,
            fixed: false,
            infinite,
            spline_handle_of: cu.spline_handle_of,
            spline_control_polygon_of: cu.spline_control_polygon_of,
            cut_from: None,
        };
        curve_map.insert(cu.id, clone.id.clone());
        clones.push(clone);
    }
    for clone in &mut clones {
        for owner in [&mut clone.spline_handle_of, &mut clone.spline_control_polygon_of] {
            *owner = owner.as_ref().and_then(|parent| curve_map.get(parent).cloned());
        }
        sk.curves.push(clone.clone());
        made.push(sk.curves.len() - 1);
    }
    Ok((made, map))
}

/// A fixed-seed xorshift generator, so every run draws the same sketches.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        self.next_u64().checked_rem(n as u64).map_or(0, |r| r as usize)
    }

    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn point(&mut self) -> Vec2 {
        Vec2::new(self.unit() * 100.0 - 50.0, self.unit() * 100.0 - 50.0)
    }

    /// An existing point now and then, so curves share points.
    fn shared(&mut self, sk: &Sketch) -> Option<usize> {
        (self.below(3) == 0).then(|| self.below(sk.points.len()))
    }
}

/// Lines (some sharing points), circles, arcs, ellipses, conics, fit splines with tangent
/// handles, control splines with their polygon and lone points, some construction, reversed or
/// infinite. Anything the sketch refuses is left out.
fn random_sketch(rng: &mut Rng, items: usize) -> Sketch {
    let mut sk = Sketch::new();
    for _ in 0..items {
        let (p, q) = (rng.point(), rng.point());
        match rng.below(8) {
            0 | 1 => {
                let a = rng.shared(&sk);
                let _ = sk.add_line(p, q, a, None, None);
            }
            2 => {
                let c = rng.shared(&sk);
                let _ = sk.add_circle(p, 0.5 + rng.unit() * 5.0, c, None);
            }
            3 => {
                let a = rng.shared(&sk);
                let _ = sk.add_arc(p, p + Vec2::new(3.0, 0.0), p + Vec2::new(0.0, 3.0), [None, a, None], None);
            }
            4 => {
                if let (Ok(c), Ok(m)) = (sk.add_point(p, None), sk.add_point(q, None)) {
                    let _ = sk.add_curve(CurveKind::Ellipse { c, m, r: 0.5 + rng.unit() * 4.0 }, None);
                }
            }
            5 => {
                if let (Ok(a), Ok(b), Ok(apex)) = (sk.add_point(p, None), sk.add_point(q, None), sk.add_point(rng.point(), None)) {
                    let _ = sk.add_curve(CurveKind::Conic { a, b, apex, rho: 0.2 + rng.unit() * 0.6 }, None);
                }
            }
            6 => {
                let control = rng.below(2) == 0;
                let pts: Vec<usize> =
                    (0..4).filter_map(|i| sk.add_point(p + Vec2::new(f64::from(i) * 4.0, rng.unit() * 6.0 - 3.0), None).ok()).collect();
                let spline = CurveKind::Spline { pts, control, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
                if let Ok(spline) = sk.add_curve(spline, None) {
                    let _ = if control { sk.add_spline_control_polygon(spline).map(|_| ()) } else { sk.add_spline_handles(spline) };
                }
            }
            _ => {
                let _ = sk.add_point(p, None);
            }
        }
        let last = sk.curves.len().checked_sub(1);
        if let Some(last) = last
            && rng.below(4) == 0
        {
            let (construction, reversed, infinite) = (rng.below(2) == 0, rng.below(2) == 0, rng.below(2) == 0);
            if let Some(curve) = sk.curves.get_mut(last) {
                curve.construction = construction;
                curve.reversed = reversed;
                curve.infinite = infinite && matches!(curve.kind, CurveKind::Line { .. });
            }
        }
    }
    sk
}

/// Curves and points picked at random: repeats, and an index past the end now and then.
fn random_pick(rng: &mut Rng, len: usize, chance: usize) -> Vec<usize> {
    let mut picked: Vec<usize> = (0..len).filter(|_| rng.below(chance) == 0).collect();
    if let Some(&first) = picked.first()
        && rng.below(3) == 0
    {
        picked.push(first);
    }
    if rng.below(5) == 0 {
        picked.push(len + rng.below(3));
    }
    picked
}

/// A reflection across the line through `a` along the unit `u`, as `mirror` makes it.
fn reflection(a: Vec2, u: Vec2) -> impl Fn(Vec2) -> Vec2 {
    move |q: Vec2| {
        let foot = a + u * (q - a).dot(u);
        foot * 2.0 - q
    }
}

/// Whether a point lies on that line, as `mirror` keeps it.
fn on_line(a: Vec2, u: Vec2) -> impl Fn(Vec2) -> bool {
    move |q: Vec2| u.cross(q - a).abs() < TOL * 10.0
}

/// The old and the new code from the same sketch: the same result or error, and the same sketch
/// after (its points, curves, ids and id counters), compared as text so that equal bits match.
fn assert_same(sk: &Sketch, cs: &[usize], ps: &[usize], f: &dyn Fn(Vec2) -> Vec2, flip: bool, keep: &dyn Fn(Vec2) -> bool, scale_r: f64, what: &str) {
    let mut old = sk.clone();
    let mut new = sk.clone();
    let before = copy_through_reference(&mut old, cs, ps, f, flip, keep, scale_r);
    let after = copy_through(&mut new, cs, ps, f, flip, keep, scale_r);
    assert_eq!(format!("{after:?}"), format!("{before:?}"), "{what}: the result");
    assert_eq!(format!("{new:?}"), format!("{old:?}"), "{what}: the sketch after");
}

/// An open chain of `n` lines end to end, made in a batch so a large one is quick to make.
fn line_chain(n: usize) -> Sketch {
    let mut sk = Sketch::new();
    let mut batch = sk.batch();
    let mut a = batch.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    for i in 1..=n {
        let x = i as f64;
        let b = batch.add_point(Vec2::new(x, (x * 0.7).det_sin()), None).unwrap();
        batch.add_curve(CurveKind::Line { a, b }, None).unwrap();
        a = b;
    }
    drop(batch);
    sk
}

#[test]
fn random_mirrors_and_copies_match_the_old_code() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..150 {
        let items = 3 + rng.below(40);
        let sk = random_sketch(&mut rng, items);
        let cs = random_pick(&mut rng, sk.curves.len(), 2);
        let ps = random_pick(&mut rng, sk.points.len(), 6);
        // A mirror line through a point of the sketch, so that point stays where it is.
        let a = sk.point(rng.below(sk.points.len())).unwrap_or_default();
        let turn = rng.unit() * std::f64::consts::TAU;
        let u = Vec2::new(turn.det_cos(), turn.det_sin());
        assert_same(&sk, &cs, &ps, &reflection(a, u), true, &on_line(a, u), 1.0, &format!("round {round}: mirror"));
        let t = rng.point();
        assert_same(&sk, &cs, &ps, &|q: Vec2| q + t, false, &|_| false, 1.0, &format!("round {round}: copy"));
        let (s, c) = turn.det_sin_cos();
        let scale = 0.5 + rng.unit() * 2.0;
        let turned = |q: Vec2| Vec2::new(q.x * c - q.y * s, q.x * s + q.y * c) * scale;
        assert_same(&sk, &cs, &ps, &turned, false, &|q: Vec2| q.x > 0.0, scale, &format!("round {round}: turned, half kept"));
    }
}

#[test]
fn edge_cases_match_the_old_code() {
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    let sk = random_sketch(&mut rng, 30);
    let all_curves: Vec<usize> = (0..sk.curves.len()).collect();
    let all_points: Vec<usize> = (0..sk.points.len()).collect();
    let shift = |q: Vec2| q + Vec2::new(7.0, -3.0);
    assert_same(&sk, &[], &[], &shift, false, &|_| false, 1.0, "nothing picked");
    assert_same(&sk, &all_curves, &all_points, &shift, false, &|_| true, 1.0, "every point kept");
    assert_same(&sk, &[0, 0, 1, 1, 0], &[2, 2, 9999], &shift, true, &|_| false, 1.0, "repeats and a point past the end");
    assert_same(&sk, &[usize::MAX], &[usize::MAX], &shift, false, &|_| false, 1.0, "only indices past the end");
    // Copies the sketch refuses: not a number, infinite, far past its largest coordinate, and
    // some refused part way through, after other points were added.
    assert_same(&sk, &all_curves, &[], &|_| Vec2::new(f64::NAN, 0.0), false, &|_| false, 1.0, "not a number");
    assert_same(&sk, &all_curves, &[], &|_| Vec2::new(f64::INFINITY, f64::NEG_INFINITY), false, &|_| false, 1.0, "infinite");
    assert_same(&sk, &all_curves, &[], &|q: Vec2| q * 1e300, false, &|_| false, 1.0, "huge");
    assert_same(&sk, &all_curves, &[], &|q: Vec2| if q.x > 0.0 { q * 1e12 } else { q }, false, &|_| false, 1.0, "refused part way");
    // Radii scaled to what no sketch would take: copied as they come, by both.
    for scale in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e300] {
        assert_same(&sk, &all_curves, &[], &shift, false, &|_| false, scale, &format!("radius scale {scale}"));
    }
    // A point exactly at the mirror's tolerance and one just inside it.
    let mut near = Sketch::new();
    let at = near.add_point(Vec2::new(3.0, TOL * 10.0), None).unwrap();
    let inside = near.add_point(Vec2::new(4.0, TOL * 9.0), None).unwrap();
    near.add_line_pts(at, inside, None).unwrap();
    let axis = (Vec2::ZERO, Vec2::new(1.0, 0.0));
    assert_same(&near, &[0], &[], &reflection(axis.0, axis.1), true, &on_line(axis.0, axis.1), 1.0, "at the mirror's tolerance");
}

/// Ids already taken past the sketch's counters (named by hand) make each new id try the next
/// number: the same ids, from the batch's index as from searching the sketch.
#[test]
fn ids_taken_ahead_of_the_counters_match_the_old_code() {
    let mut sk = Sketch::new();
    let named: Vec<usize> = (1..=6).map(|i| sk.add_point(Vec2::new(f64::from(i), 1.0), Some(&format!("p{i}"))).unwrap()).collect();
    sk.add_line_pts(named[0], named[1], Some("l1")).unwrap();
    sk.add_line_pts(named[1], named[2], Some("l2")).unwrap();
    sk.add_line_pts(named[2], named[3], Some("h1")).unwrap();
    sk.add_circle(Vec2::new(9.0, 9.0), 2.0, Some(named[4]), Some("c1")).unwrap();
    sk.add_arc(Vec2::new(-9.0, 9.0), Vec2::new(-6.0, 9.0), Vec2::new(-9.0, 12.0), [None, None, None], Some("a2")).unwrap();
    // Taken by other kinds of entity: a point named like a curve and the other way round.
    sk.add_point(Vec2::new(20.0, 20.0), Some("l3")).unwrap();
    sk.add_line(Vec2::new(30.0, 0.0), Vec2::new(31.0, 1.0), None, None, Some("p7")).unwrap();
    let all: Vec<usize> = (0..sk.curves.len()).collect();
    let shift = |q: Vec2| q + Vec2::new(0.0, 50.0);
    assert_same(&sk, &all, &[named[5]], &shift, false, &|_| false, 1.0, "taken ids");
    assert_same(&sk, &all, &[named[5]], &reflection(Vec2::ZERO, Vec2::new(0.0, 1.0)), true, &|_| false, 1.0, "taken ids, mirrored");
}

/// A sketch at its point limit refuses the copy part way through, with the same error and the
/// same points added before it.
#[test]
fn the_point_limit_stops_both_at_the_same_point() {
    let mut sk = line_chain(3);
    {
        let mut batch = sk.batch();
        while batch.sketch().points.len() + 2 < solidcraft_sketch::limits::max_points() {
            batch.add_point(Vec2::new(-5.0, -5.0), None).unwrap();
        }
    }
    let cs = [0, 1, 2];
    assert_same(&sk, &cs, &[], &|q: Vec2| q + Vec2::new(0.0, 9.0), false, &|_| false, 1.0, "point limit");
    let mut new = sk.clone();
    let err = copy_through(&mut new, &cs, &[], &|q: Vec2| q + Vec2::new(0.0, 9.0), false, &|_| false, 1.0).unwrap_err();
    assert!(err.to_string().contains("sketch is too large"), "{err}");
}

/// Spline guides follow their spline: a picked spline brings its tangent handles or control
/// polygon, and each copied guide names the copied spline.
#[test]
fn spline_guides_are_copied_with_their_spline_as_before() {
    let mut sk = Sketch::new();
    let fit: Vec<usize> = (0..4).map(|i| sk.add_point(Vec2::new(f64::from(i) * 5.0, f64::from(i % 2)), None).unwrap()).collect();
    let fit_spline =
        sk.add_curve(CurveKind::Spline { pts: fit, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    sk.add_spline_handles(fit_spline).unwrap();
    let control: Vec<usize> = (0..4).map(|i| sk.add_point(Vec2::new(f64::from(i) * 5.0, 10.0 + f64::from(i % 2)), None).unwrap()).collect();
    let control_spline =
        sk.add_curve(CurveKind::Spline { pts: control, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
    sk.add_spline_control_polygon(control_spline).unwrap();
    assert!(sk.curves.iter().any(|c| c.spline_handle_of.is_some()) && sk.curves.iter().any(|c| c.spline_control_polygon_of.is_some()));
    let a = Vec2::new(0.0, -5.0);
    let u = Vec2::new(1.0, 0.0);
    assert_same(&sk, &[fit_spline, control_spline], &[], &reflection(a, u), true, &on_line(a, u), 1.0, "splines with guides");
    let mut new = sk.clone();
    let (made, _) = copy_through(&mut new, &[fit_spline, control_spline], &[], &reflection(a, u), true, &on_line(a, u), 1.0).unwrap();
    let copied: Vec<&str> = made.iter().filter_map(|&c| new.curves.get(c)).map(|c| c.id.as_str()).collect();
    for c in made.iter().filter_map(|&c| new.curves.get(c)) {
        if let Some(owner) = c.spline_guide_owner() {
            assert!(copied.contains(&owner), "{} names {owner}, not a copy", c.id);
        }
    }
}

/// The counts the change is for: the copy of a chain of lines reads one point-map pair per point
/// a curve uses (four per line) instead of the map from its front, and indexes the sketch's ids
/// once instead of searching them for every new point and curve.
#[test]
fn a_chain_is_copied_with_one_lookup_per_point_and_one_id_index() {
    let n = 300;
    let sk = line_chain(n);
    let cs: Vec<usize> = (0..n).collect();
    let shift = |q: Vec2| q + Vec2::new(0.0, 1000.0);
    take_counts();
    let mut old = sk.clone();
    copy_through_reference(&mut old, &cs, &[], &shift, false, &|_| false, 1.0).unwrap();
    let before = take_counts();
    let mut new = sk.clone();
    copy_through(&mut new, &cs, &[], &shift, false, &|_| false, 1.0).unwrap();
    let after = take_counts();
    assert_eq!(format!("{new:?}"), format!("{old:?}"));
    assert_eq!(before, (2 * n * n + 4 * n, 2 * n + 1), "before: map pairs read, whole-sketch id searches");
    assert_eq!(after, (4 * n, 1), "after: map pairs read, whole-sketch id searches");
    assert!(after.0 * 100 <= before.0 && after.1 * 100 <= before.1, "{before:?} → {after:?}");
}

#[test]
#[ignore = "bench: cargo test -p solidcraft-engine --lib cmd::sketch_modify::tests::bench_copy_through_counts -- --ignored --nocapture"]
fn bench_copy_through_counts() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for n in [250, 1000, 4000] {
        let sk = line_chain(n);
        let cs: Vec<usize> = (0..n).collect();
        let (a, u) = (Vec2::new(0.0, -100.0), Vec2::new(1.0, 0.0));
        take_counts();
        let mut old = sk.clone();
        let start = Instant::now();
        copy_through_reference(&mut old, &cs, &[], &reflection(a, u), true, &on_line(a, u), 1.0).unwrap();
        let (old_time, before) = (start.elapsed(), take_counts());
        let mut new = sk.clone();
        let start = Instant::now();
        copy_through(&mut new, &cs, &[], &reflection(a, u), true, &on_line(a, u), 1.0).unwrap();
        let (new_time, after) = (start.elapsed(), take_counts());
        assert_eq!(format!("{new:?}"), format!("{old:?}"));
        let ratio = |b: usize, a: usize| b as f64 / a.max(1) as f64;
        println!("| mirror {n} lines: point-map pairs read | {} | {} | {:.0}x |", before.0, after.0, ratio(before.0, after.0));
        println!("| mirror {n} lines: whole-sketch id searches | {} | {} | {:.0}x |", before.1, after.1, ratio(before.1, after.1));
        let secs = |b: std::time::Duration, a: std::time::Duration| b.as_secs_f64() / a.as_secs_f64().max(1e-9);
        println!("| mirror {n} lines: time (indicative) | {old_time:?} | {new_time:?} | {:.1}x |", secs(old_time, new_time));
    }
}

// Offset's `chain` finds the curves that meet a corner through an index of the pool's ends
// (#28131) instead of testing every pool curve at every corner, which Offset paid on every hover
// frame through `offset_leaves_out`. The former walk is kept here as the reference: the
// chains, closures, strays and answers must be the same, bit for bit.

thread_local! {
    static BEFORE_MEETS: Cell<usize> = const { Cell::new(0) };
}

fn before_meets() -> usize {
    BEFORE_MEETS.with(Cell::get)
}

fn after_meets() -> usize {
    CHAIN_MEETS.with(Cell::get)
}

/// The former [`super::chain`], verbatim but for the counter: every corner tested against the
/// whole pool.
fn chain_before(sk: &Sketch, start: usize, pool: &[usize], picks: &[usize]) -> (Vec<(usize, bool)>, bool, Vec<usize>) {
    let groups = coincident_points(sk);
    let root = |i: usize| groups.get(i).copied().unwrap_or(i);
    let endpoints: Vec<_> = sk.curves.iter().map(|c| c.kind.ends().map(|(a, b)| (root(a), root(b)))).collect();
    let ends = |c: usize| endpoints.get(c).copied().flatten();
    let Some((s0, s1)) = ends(start) else { return (vec![(start, true)], true, Vec::new()) };
    let mut parent: Vec<usize> = (0..sk.points.len()).collect();
    for constraint in &sk.constraints {
        if let ConstraintKind::Coincident { p, q } = constraint.kind {
            union_points(&mut parent, p, q);
        }
    }
    let group: Vec<usize> = (0..parent.len()).map(|i| find_point(&mut parent, i)).collect();
    let same = |a: usize, b: usize| -> bool {
        if a == b {
            return true;
        }
        if group.get(a).zip(group.get(b)).is_some_and(|(x, y)| x == y) {
            return true;
        }
        match (sk.point(a), sk.point(b)) {
            (Some(p), Some(q)) if p.is_finite() && q.is_finite() => p.dist(q) <= ENDPOINT_JOIN,
            _ => false,
        }
    };
    let meets = |c: usize, at: usize| {
        BEFORE_MEETS.with(|n| n.set(n.get() + 1));
        ends(c).is_some_and(|(a, b)| same(a, at) || same(b, at))
    };
    let walk = |picked: &[usize]| -> (Vec<(usize, bool)>, bool) {
        let next = |from: usize, at: usize, used: &[usize]| -> Option<usize> {
            let others: Vec<usize> = pool.iter().copied().filter(|c| *c != from && meets(*c, at)).collect();
            let chosen = match others.as_slice() {
                [only] => *only,
                _ => match others.iter().copied().filter(|c| picked.contains(c)).collect::<Vec<_>>().as_slice() {
                    [only] => *only,
                    _ => return None,
                },
            };
            (!used.contains(&chosen)).then_some(chosen)
        };
        let mut fwd = vec![(start, true)];
        let mut used = vec![start];
        let (mut cur, mut at) = (start, s1);
        while let Some(n) = next(cur, at, &used) {
            let Some((a, b)) = ends(n) else { break };
            let forward = same(a, at);
            fwd.push((n, forward));
            used.push(n);
            cur = n;
            at = if forward { b } else { a };
            if used.len() > 10_000 {
                break;
            }
        }
        if fwd.len() > 1 && same(at, s0) {
            return (fwd, true);
        }
        let stopped = at;
        let (mut cur, mut at) = (start, s0);
        let mut back = Vec::new();
        while let Some(n) = next(cur, at, &used) {
            let Some((a, b)) = ends(n) else { break };
            let forward = same(b, at);
            back.push((n, forward));
            used.push(n);
            cur = n;
            at = if forward { a } else { b };
            if used.len() > 10_000 {
                break;
            }
        }
        let joined = !back.is_empty() && same(at, stopped);
        back.reverse();
        back.extend(fwd);
        (back, joined)
    };
    let branch = |c: usize| ends(c).is_some_and(|(a, b)| [a, b].into_iter().any(|at| pool.iter().filter(|o| meets(**o, at)).count() > 2));
    let (order, closed) = (1..=picks.len())
        .filter(|k| *k == 1 || picks.get(k - 1).is_some_and(|c| branch(*c)))
        .take(CLOSING_TRIES)
        .find_map(|k| picks.get(..k).map(walk).filter(|w| w.1))
        .unwrap_or_else(|| walk(picks));
    let strays = if closed {
        let corners: Vec<usize> = order.iter().filter_map(|(c, _)| ends(*c)).flat_map(|(a, b)| [a, b]).collect();
        let stray = |p: &usize| pool.contains(p) && !order.iter().any(|(c, _)| c == p) && corners.iter().any(|at| meets(*p, *at));
        picks.iter().copied().filter(stray).collect()
    } else {
        Vec::new()
    };
    (order, closed, strays)
}

/// The former [`super::offset_leaves_out`], verbatim, on [`chain_before`].
fn offset_leaves_out_before(sk: &Sketch, picks: &[String], id: &str, use_chain: bool) -> bool {
    let Some(next) = sk.curve_index(id) else { return false };
    let mut pending: Vec<usize> = picks.iter().filter_map(|id| sk.curve_index(id)).collect();
    if pending.contains(&next) {
        return false;
    }
    pending.push(next);
    let selection = Picks::new(&pending);
    let eligible: HashSet<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
    while let Some(&first) = pending.first().filter(|c| **c != next && pending.contains(&next)) {
        let pool = offset_pool(sk, first, &pending, &selection, &eligible, use_chain);
        let (order, _, strays) = chain_before(sk, first, &pool, &pending);
        if strays.contains(&next) {
            return true;
        }
        pending.retain(|c| *c != first && !strays.contains(c) && !order.iter().any(|(o, _)| o == c));
    }
    false
}

/// SplitMix64: a fixed seed gives the same sketches on every run.
struct OffsetRng(u64);

impl OffsetRng {
    fn bits(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.bits() % n.max(1) as u64) as usize
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.bits() % 100 < percent
    }
}

/// How far a point lies from its anchor: on it, inside the join distance, exactly at it, just
/// past it, and a cell or more away.
const NUDGES: [f64; 8] = [0.0, 3e-5, 7e-5, ENDPOINT_JOIN, 1.0001e-4, 2.5e-4, END_CELL, 1.2e-3];

/// Lines, arcs and circles between points that often share a place (a few anchors, nudged),
/// some construction, some ends tied by coincident constraints.
fn random_offset_sketch(rng: &mut OffsetRng, curves: usize) -> Sketch {
    let mut sk = Sketch::new();
    let anchors: Vec<Vec2> = (0..10).map(|_| Vec2::new(rng.below(5) as f64 - 2.0, rng.below(5) as f64 - 2.0)).collect();
    let mut points = vec![0];
    for _ in 0..curves + 4 {
        let anchor = anchors[rng.below(anchors.len())];
        let nudge = NUDGES[rng.below(NUDGES.len())];
        let angle = rng.below(8) as f64 * FRAC_PI_4;
        if let Ok(p) = sk.add_point(Vec2::new(anchor.x + nudge * angle.det_cos(), anchor.y + nudge * angle.det_sin()), None) {
            points.push(p);
        }
    }
    for _ in 0..curves {
        let (a, b) = (points[rng.below(points.len())], points[rng.below(points.len())]);
        let (pa, pb) = (sk.point(a).unwrap_or_default(), sk.point(b).unwrap_or_default());
        let made = match rng.below(10) {
            0..=6 => sk.add_line_pts(a, b, None),
            7 | 8 => {
                let c = points[rng.below(points.len())];
                let pc = sk.point(c).unwrap_or_default();
                sk.add_arc(pc, pa, pb, [Some(c), Some(a), Some(b)], None)
            }
            _ => sk.add_circle(pa, 1.0, Some(a), None),
        };
        if let Ok(i) = made
            && rng.chance(15)
        {
            sk.curves[i].construction = true;
        }
    }
    for _ in 0..rng.below(curves / 3 + 1) {
        let (p, q) = (points[rng.below(points.len())], points[rng.below(points.len())]);
        let _ = sk.add_constraint(ConstraintKind::Coincident { p, q }, None);
    }
    sk
}

fn assert_chain_parity(sk: &Sketch, start: usize, pool: &[usize], picks: &[usize]) {
    assert_eq!(chain(sk, start, pool, picks), chain_before(sk, start, pool, picks), "start {start}, pool {pool:?}, picks {picks:?}");
}

/// Every start, the picks given, and each one alone, against both pools; and whether Offset
/// leaves out each curve after those picks, with Chain and without.
fn assert_parity_everywhere(sk: &Sketch, picks: &[Vec<usize>]) {
    let ids: Vec<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
    let eligible: HashSet<String> = ids.iter().cloned().collect();
    for picked in picks {
        for start in picked.first().copied().into_iter().chain(0..sk.curves.len()) {
            for use_chain in [true, false] {
                let pool = offset_pool(sk, start, picked, &Picks::new(picked), &eligible, use_chain);
                assert_chain_parity(sk, start, &pool, picked);
            }
        }
        let named: Vec<String> = picked.iter().filter_map(|c| ids.get(*c).cloned()).collect();
        for id in ids.iter().map(String::as_str).chain(["unknown"]) {
            for use_chain in [true, false] {
                let (after, before) = (offset_leaves_out(sk, &named, id, use_chain), offset_leaves_out_before(sk, &named, id, use_chain));
                assert_eq!(after, before, "picks {named:?}, hover {id}, chain {use_chain}");
            }
        }
    }
}

#[test]
fn chain_and_leaves_out_match_the_full_scan_on_random_sketches() {
    let mut rng = OffsetRng(0x2813_1000);
    let (mut closed, mut strays, mut left_out) = (0, 0, 0);
    for round in 0..200 {
        let size = 4 + rng.below(36);
        let sk = random_offset_sketch(&mut rng, size);
        let n = sk.curves.len();
        if n == 0 {
            continue;
        }
        let ids: Vec<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
        let eligible: HashSet<String> = ids.iter().cloned().collect();
        for _ in 0..4 {
            // Picks may repeat a curve.
            let picks: Vec<usize> = (0..1 + rng.below(8)).map(|_| rng.below(n)).collect();
            let start = picks[0];
            for use_chain in [true, false] {
                let pool = offset_pool(&sk, start, &picks, &Picks::new(&picks), &eligible, use_chain);
                let got = chain(&sk, start, &pool, &picks);
                assert_eq!(got, chain_before(&sk, start, &pool, &picks), "round {round}, picks {picks:?}, chain {use_chain}");
                closed += usize::from(got.1);
                strays += got.2.len();
            }
            // A pool in no particular order, with repeats.
            let pool: Vec<usize> = (0..rng.below(2 * n)).map(|_| rng.below(n)).collect();
            assert_chain_parity(&sk, rng.below(n), &pool, &picks);
            let mut named: Vec<String> = picks.iter().map(|c| ids[*c].clone()).collect();
            if rng.chance(10) {
                named.insert(rng.below(named.len()), "unknown".into());
            }
            for id in ids.iter().map(String::as_str).chain(["unknown"]) {
                for use_chain in [true, false] {
                    let after = offset_leaves_out(&sk, &named, id, use_chain);
                    assert_eq!(after, offset_leaves_out_before(&sk, &named, id, use_chain), "round {round}, picks {named:?}, hover {id}");
                    left_out += usize::from(after);
                }
            }
        }
    }
    // The sketches reach the cases that matter: closed chains, strays, curves left out.
    assert!(closed > 5 && strays > 5 && left_out > 5, "closed {closed}, strays {strays}, left out {left_out}");
}

/// A point at `q`, set directly: the sketch refuses points past its bounds.
fn place(sk: &mut Sketch, q: Vec2) -> usize {
    let i = sk.add_point(Vec2::ZERO, None).expect("point");
    sk.points[i].pos = q;
    i
}

/// A triangle round `p` whose second side starts at `p` moved by `delta` rather than at `p`, the
/// first side's end, so the triangle closes only when the two ends join; and a fourth line out of
/// `p`, so three curves meet there when they do.
fn pair_at(p: Vec2, delta: Vec2) -> Sketch {
    let mut sk = Sketch::new();
    let a = place(&mut sk, Vec2::new(p.x - 1.0, p.y - 1.0));
    let b = place(&mut sk, p);
    let c = place(&mut sk, Vec2::new(p.x + 1.0, p.y - 1.0));
    let e = place(&mut sk, Vec2::new(p.x + delta.x, p.y + delta.y));
    let top = place(&mut sk, Vec2::new(p.x, p.y + 1.0));
    for (from, to) in [(a, b), (e, c), (c, a), (b, top)] {
        sk.add_line_pts(from, to, None).expect("line");
    }
    sk
}

fn all_picks(sk: &Sketch) -> Vec<Vec<usize>> {
    let n = sk.curves.len();
    let mut picks: Vec<Vec<usize>> = (0..n).map(|c| vec![c]).collect();
    picks.extend((0..n).flat_map(|a| (0..n).map(move |b| vec![a, b])));
    picks.push((0..n).collect());
    picks.push((0..n).rev().collect());
    picks
}

#[test]
fn chain_matches_at_the_join_distance_across_cells_and_out_of_reach() {
    let join = ENDPOINT_JOIN;
    let diagonal = join / 2f64.sqrt();
    let places = [
        Vec2::new(0.0, 0.0),
        Vec2::new(3.0, -2.0),
        // Just below a cell's edge, so a nudge crosses it.
        Vec2::new(END_CELL * 7.0 - 2e-5, -END_CELL * 3.0 + 1e-5),
        Vec2::new(-END_CELL * 11.0 + 3e-6, END_CELL * 5.0 - 3e-6),
        // At the edge of the grid's reach, and past it.
        Vec2::new(1e9, 0.0),
        Vec2::new(-1e9, 1e9),
        Vec2::new(1e9 - 5e-5, 0.0),
        Vec2::new(2e9, -3e9),
        Vec2::new(1e300, 0.0),
    ];
    let deltas = [
        Vec2::ZERO,
        Vec2::new(join, 0.0),
        Vec2::new(-join, 0.0),
        Vec2::new(0.0, join),
        Vec2::new(f64::from_bits(join.to_bits() + 1), 0.0),
        Vec2::new(diagonal, diagonal),
        Vec2::new(-diagonal, diagonal),
        Vec2::new(6e-5, 0.0),
        Vec2::new(1.5e-4, 0.0),
        Vec2::new(END_CELL, 0.0),
        Vec2::new(1e-3 + 1e-5, -1e-3),
    ];
    let mut joined = 0;
    for p in places {
        for delta in deltas {
            let sk = pair_at(p, delta);
            assert_parity_everywhere(&sk, &all_picks(&sk));
            let pool: Vec<usize> = (0..sk.curves.len()).collect();
            joined += usize::from(chain(&sk, 0, &pool, &[0]).1);
        }
    }
    // On every place the ends join at least when they are on each other or 6e-5 apart.
    assert!(joined > 10, "{joined}");
}

#[test]
fn chain_matches_with_non_finite_ends_and_ends_that_are_no_point() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, -f64::MAX] {
        for (x, y) in [(bad, 0.0), (0.0, bad), (bad, bad)] {
            // The second side's start (point 4) is not finite; two more such points on the same
            // place, joined by a line, and a line from them to the first side's end (point 2).
            let mut sk = pair_at(Vec2::new(1.0, 1.0), Vec2::ZERO);
            sk.points[4].pos = Vec2::new(x, y);
            let e = place(&mut sk, Vec2::new(x, y));
            let f = place(&mut sk, Vec2::new(x, y));
            sk.add_line_pts(e, f, None).expect("line");
            sk.add_line_pts(f, 2, None).expect("line");
            assert_parity_everywhere(&sk, &all_picks(&sk));
        }
    }
    // Lines whose ends name no sketch point: two of them share one, a third ends on the origin.
    let mut sk = pair_at(Vec2::new(5.0, 5.0), Vec2::ZERO);
    // A coincident constraint ties two points of the triangle.
    sk.add_constraint(ConstraintKind::Coincident { p: 1, q: 3 }, None).expect("coincident");
    let template = sk.curves[0].clone();
    for (id, a, b) in [("far-a", 5000, 5001), ("far-b", 5001, 5002), ("far-c", 5002, 0)] {
        let mut curve = template.clone();
        curve.id = id.into();
        curve.kind = CurveKind::Line { a, b };
        sk.curves.push(curve);
    }
    assert_parity_everywhere(&sk, &all_picks(&sk));
    let pool: Vec<usize> = (0..sk.curves.len()).collect();
    let far = sk.curves.len() - 3;
    assert_eq!(chain(&sk, far, &pool, &[far]).0.len(), 3, "the lines with no points chain through the one they share");
}

/// A closed polygon of `sides` lines sharing their corners, a stray line out of one corner,
/// and `apart` short lines away from it. Returns the sketch, the sides, the stray and the last
/// line apart.
fn polygon_among_lines(sides: usize, apart: usize) -> (Sketch, Vec<String>, String, String) {
    let mut sk = Sketch::new();
    let corners: Vec<usize> = (0..sides)
        .map(|i| {
            let t = i as f64 * TAU / sides as f64;
            sk.add_point(Vec2::new(20.0 * t.det_cos(), 20.0 * t.det_sin()), None).expect("corner")
        })
        .collect();
    let mut ids = Vec::new();
    for (i, a) in corners.iter().enumerate() {
        let line = sk.add_line_pts(*a, corners[(i + 1) % sides], None).expect("side");
        ids.push(sk.curves[line].id.clone());
    }
    let corner = corners[sides / 2];
    let at = sk.point(corner).expect("corner");
    let out = sk.add_point(at * 1.5, None).expect("out");
    let stray = sk.add_line_pts(corner, out, None).expect("stray");
    let stray = sk.curves[stray].id.clone();
    let mut last = String::new();
    for i in 0..apart {
        let (x, y) = (100.0 + (i % 50) as f64 * 3.0, (i / 50) as f64 * 3.0);
        let a = sk.add_point(Vec2::new(x, y), None).expect("apart");
        let b = sk.add_point(Vec2::new(x + 1.0, y + 1.0), None).expect("apart");
        let line = sk.add_line_pts(a, b, None).expect("apart");
        last = sk.curves[line].id.clone();
    }
    (sk, ids, stray, last)
}

/// An open zigzag of `count` lines sharing their ends.
fn zigzag(count: usize) -> (Sketch, Vec<String>) {
    let mut sk = Sketch::new();
    let points: Vec<usize> = (0..=count).map(|i| sk.add_point(Vec2::new(i as f64, (i % 2) as f64), None).expect("point")).collect();
    let mut ids = Vec::new();
    for w in points.windows(2) {
        let line = sk.add_line_pts(w[0], w[1], None).expect("line");
        ids.push(sk.curves[line].id.clone());
    }
    (sk, ids)
}

/// The answer and the corner tests of both versions: (answer, before, after).
fn measure(sk: &Sketch, picks: &[String], id: &str, use_chain: bool) -> (bool, usize, usize) {
    let (b0, a0) = (before_meets(), after_meets());
    let before = offset_leaves_out_before(sk, picks, id, use_chain);
    let (b1, a1) = (before_meets(), after_meets());
    let after = offset_leaves_out(sk, picks, id, use_chain);
    let (b2, a2) = (before_meets(), after_meets());
    assert_eq!(after, before, "hover {id}");
    assert_eq!((a1, b2), (a0, b1), "each version counts only its own tests");
    (after, b1 - b0, a2 - a1)
}

#[test]
fn a_hover_on_a_large_sketch_tests_far_fewer_corners() {
    let (sk, sides, stray, apart) = polygon_among_lines(120, 1500);
    let (out, before, after) = measure(&sk, &sides, &stray, true);
    assert!(out, "the stray on a corner of the closed polygon is left out");
    assert!(before >= 50 * after, "before {before}, after {after}");
    let (out, before, after) = measure(&sk, &sides, &apart, true);
    assert!(!out, "a line apart from the polygon is not left out");
    assert!(before >= 50 * after, "before {before}, after {after}");
    let (sk, lines) = zigzag(400);
    let (out, before, after) = measure(&sk, &lines[..1], &lines[399], true);
    assert!(!out);
    assert!(before >= 50 * after, "before {before}, after {after}");
}

/// Refs #10830: the posted ellipse-offset band must keep whole walls and accept its
/// outer top edge's 1 mm chamfer, rather than splitting it into hundreds of edges.
#[test]
fn ellipse_offset_band_keeps_whole_walls_and_chamfers() {
    let mut s = new_sketch();
    run(&mut s, "sketch.ellipse", json!({"center":[0,0],"major":[100,0],"minor_radius":60}));
    run(&mut s, "sketch.offset", json!({"curves":["e1"],"distance":6,"side":[110,0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":"10 mm","profiles":[{"point":[103,0]}]}));

    // P = integral_0^2pi hypot(100 sin(t), 60 cos(t)) dt = 510.539977268 mm
    // (composite Simpson quadrature, 100000 intervals). Steiner's parallel-area
    // formula gives band area 6P + pi*6². A 1x1 chamfer removes
    // integral_0^1 (P + 2pi*(6-u))*(1-u) du = (P+12pi)/2 - pi/3.
    // Allow 0.1 mm³ for the spline approximation to the true ellipse offset.
    let pi = std::f64::consts::PI;
    let perimeter = 510.539977268;
    let band_volume = 10.0 * (6.0 * perimeter + 36.0 * pi);
    let check = |s: &mut Session, faces: u64, expected: f64| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0]["closed"], true);
        assert_eq!(bodies[0]["faces"].as_u64(), Some(faces));
        let volume = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - expected).abs() < 0.1, "{volume} versus {expected}");
    };
    check(&mut s, 4, band_volume);
    run(&mut s, "solid.chamfer", json!({"edges":[[106,0,10]],"distance":"1 mm"}));
    check(&mut s, 5, band_volume - ((perimeter + 12.0 * pi) / 2.0 - pi / 3.0));
}

#[test]
#[ignore = "bench: cargo test -p solidcraft-engine --lib cmd::sketch_modify::tests::bench_offset_leaves_out_corner_tests -- --ignored --nocapture"]
fn bench_offset_leaves_out_corner_tests() {
    let (polygon, sides, stray, apart) = polygon_among_lines(120, 1500);
    let (line, lines) = zigzag(400);
    let few = sides[..3].to_vec();
    let scenarios: [(&str, &Sketch, &[String], &str, bool); 5] = [
        ("120-gon picked among 1500 lines, hover its stray", &polygon, sides.as_slice(), stray.as_str(), true),
        ("120-gon picked among 1500 lines, hover a line apart", &polygon, sides.as_slice(), apart.as_str(), true),
        ("3 sides picked, hover the stray", &polygon, few.as_slice(), stray.as_str(), true),
        ("400-line zigzag, 1 pick, hover the far end", &line, &lines[..1], lines[399].as_str(), true),
        ("120-gon picked, Chain off, hover the stray", &polygon, sides.as_slice(), stray.as_str(), false),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---:|---:|---:|");
    for (name, sk, picks, id, use_chain) in scenarios {
        let (_, before, after) = measure(sk, picks, id, use_chain);
        println!("| {name} | {before} | {after} | {:.1}x |", before as f64 / after.max(1) as f64);
    }
}

/// Refs #3281: rounding a corner of the enlarged offset must trim the corner,
/// rather than adding an untrimmed circle at it.
#[test]
fn enlarged_square_offset_corner_fillets_to_a_closed_profile() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.center", json!({"center":[0,0],"corner":[12.5,12.5]}));
    run(&mut s, "sketch.offset", json!({"curves":["l1","l2","l3","l4"],"distance":-2}));
    let rounded = run(&mut s, "sketch.fillet", json!({"a":"l7","b":"l8","radius":2}));
    assert_eq!(ids(&rounded["curves"]), vec!["a1"]);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":5}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 1);
    assert_eq!(measured["bodies"][0]["closed"], true);
    // The inner 25 mm square is a hole. One outer r=2 corner loses a square
    // minus its quarter-disc; a stray full circle cannot produce this area.
    let expected = (cad_geom::det::powi(29.0_f64, 2) - cad_geom::det::powi(25.0_f64, 2) - (4.0 - std::f64::consts::PI)) * 5.0;
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - expected).abs() < 1e-6, "{measured}");
}

/// #9015: a sketch command reads a bare number beside a parameter as the rebuild does. In an
/// inch design with `w` at 0.2 in, `1 - w` is 0.8 in (20.32 mm), not 1 mm less 5.08 mm.
#[test]
fn sketch_commands_read_bare_numbers_beside_a_parameter_as_the_rebuild_does() {
    let drawn = |setup: &[(&str, Value)], command: &str, params: Value| {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        for (id, p) in setup {
            run(&mut s, id, p.clone());
        }
        run(&mut s, command, params);
        s
    };
    let square = [("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [90, 90]}))];
    // Each was refused: "radius must be positive", "`width` must be positive", "`height` ...".
    drawn(&[], "sketch.circle.center", json!({"center": [0, 0], "radius": "1 - w"}));
    // A bare area beside one is in square inches, as the radius's parameter reads it:
    // sqrt(0.04 in² + 1 in²) - 0.5 in is 13.2 mm, where 1 mm² gave -7.5 mm and a refusal.
    let s = drawn(&[], "sketch.circle.center", json!({"center": [0, 0], "radius": "sqrt(w*w + 1) - 0.5"}));
    let radius = (1.04f64.sqrt() - 0.5) * 25.4;
    let id = s.doc.features.last().map(|f| f.id).expect("the sketch");
    let state = s.model.state();
    let curves = &state.sketch(id).expect("evaluated").sketch.curves;
    assert!(
        curves.iter().any(|c| matches!(c.kind, CurveKind::Circle { r, .. } if (r - radius).abs() < 1e-6)),
        "{:?}",
        curves.iter().map(|c| c.kind.clone()).collect::<Vec<_>>()
    );
    drawn(&[], "sketch.slot.center_point", json!({"center": [0, 0], "end": [90, 0], "width": "1 - w"}));
    drawn(&[], "sketch.text", json!({"text": "I", "at": [0, 0], "height": "1 - w"}));
    // A text's numbers are kept on the text and read again by the rebuild: each is drawn at the
    // value the rebuild reads (its x and angle as created, then rebuilt from their expressions
    // with `w` moved and back).
    let text_read = |mut s: Session| {
        let id = s.doc.features.last().map(|f| f.id).expect("the sketch");
        let text =
            |sk: &Sketch| sk.links.iter().find_map(|l| if let LinkSource::Text { at, angle, .. } = &l.source { Some((at.x, *angle)) } else { None });
        let created = text(s.doc.sketch(id).expect("stored")).expect("a text");
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "0.3"}));
        run(&mut s, "parameters.change", json!({"name": "w", "expression": "0.2"}));
        let state = s.model.state();
        let rebuilt = text(&state.sketch(id).expect("evaluated").sketch).expect("a text");
        (created, rebuilt)
    };
    // An angle beside a parameter.
    let ((_, created), (_, rebuilt)) = text_read(drawn(&[], "sketch.text", json!({"text": "I", "at": [0, 0], "angle": "atan(w / (1 - w))"})));
    assert!(created.abs() > 1e-6 && (created - rebuilt).abs() < 1e-12, "created {created}, rebuilt {rebuilt}");
    // A bare area beside one: the text's x is not a radius's parameter, so 1 stays 1 mm² there.
    let ((created, _), (rebuilt, _)) = text_read(drawn(&[], "sketch.text", json!({"text": "I", "at": ["sqrt(w*w + 1)", 0]})));
    assert!(created.abs() > 1e-6 && (created - rebuilt).abs() < 1e-9, "created {created}, rebuilt {rebuilt}");
    drawn(&[], "sketch.rectangle.rounded", json!({"p0": [0, 0], "p1": [90, 90], "radius": "1 - w"}));
    drawn(&square, "sketch.fillet", json!({"points": ["l1.end"], "radius": "1 - w"}));
    // The offset went 4.08 mm outward; it is 20.32 mm inward.
    let s = drawn(&square, "sketch.offset", json!({"curves": ["l1"], "distance": "1 - w", "chain": true}));
    let id = s.doc.features.last().map(|f| f.id).expect("the sketch");
    let state = s.model.state();
    let points = &state.sketch(id).expect("evaluated").sketch.points;
    assert!(
        points.iter().any(|p| (p.pos.x - 20.32).abs() < 1e-6 && (p.pos.y - 20.32).abs() < 1e-6),
        "{:?}",
        points.iter().map(|p| p.pos).collect::<Vec<_>>()
    );
}

/// Break kept one piece under the old curve's id, and a feature that listed the curve silently
/// used only that piece: a sweep, pipe, sheet or thin wall along a broken line came out half as
/// long, with no error. Every piece is now listed, and undo, redo and reopening agree.
#[test]
fn features_along_a_curve_follow_every_piece_of_a_break_or_trim() {
    let features = [
        ("sweep", "solid.sweep", json!({"sketch": "Ring", "path_sketch": "Path", "path": ["a"], "body_name": "B"})),
        ("pipe", "solid.pipe", json!({"path_sketch": "Path", "path": ["a"], "diameter": 2, "operation": "new", "body_name": "B"})),
        ("surface extrude", "surface.extrude", json!({"sketch": "Path", "curves": ["a"], "distance": 10, "body_name": "B"})),
        (
            "thin extrude",
            "solid.extrude",
            json!({"sketch": "Path", "thin": true, "curves": ["a"], "thickness": 2, "distance": 10, "operation": "new", "body_name": "B"}),
        ),
    ];
    // Break keeps the whole line. A trim of its middle leaves two thirds of it in two pieces.
    let cuts = [
        ("break", "sketch.break", json!({"curve": "a", "at": [15, 0]}), 1.0),
        ("trim", "sketch.trim", json!({"curve": "a", "at": [15, 0]}), 2.0 / 3.0),
    ];
    // Every body the feature made: the pieces of a trimmed wall are two.
    let size = |s: &Session| -> f64 {
        s.model
            .state()
            .bodies
            .iter()
            .map(|b| {
                let m = solidcraft_kernel::measure(&b.body).unwrap();
                if m.volume.abs() > 1.0 { m.volume } else { m.area }
            })
            .sum()
    };
    for (name, feature, params) in &features {
        for (how, command, args, share) in &cuts {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["a"]}));
            for (x, id) in [(10, "m"), (20, "n")] {
                run(&mut s, "sketch.line", json!({"points": [[x, -5], [x, 5]], "ids": [id], "construction": true}));
            }
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Ring"}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 2}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, feature, params.clone());
            let whole = size(&s);
            run(&mut s, "sketch.edit", json!({"sketch": "Path"}));
            let before = s.doc.to_json();
            run(&mut s, command, args.clone());
            let after = s.doc.to_json();
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before, "{name} {how}: one undo");
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(s.doc.to_json(), after, "{name} {how}: redo");
            run(&mut s, "sketch.finish", json!({}));
            // A thin wall's two pieces have a gap after the trim; a sweep's path does not build across one.
            if *how == "break" || *name == "surface extrude" || *name == "thin extrude" {
                let now = size(&s);
                assert!((now - whole * share).abs() < 0.01 * whole, "{name} {how}: {now} of {whole}");
                let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
                reopened.refresh();
                assert!((size(&reopened) - now).abs() < 1e-6, "{name} {how}: reopened");
            } else {
                // The path now has a gap: the feature says so, instead of using one side of it.
                let report = run(&mut s, "document.inspect", json!({"measure": false}));
                let failed = report["timeline"].as_array().unwrap().iter().any(|f| !f["error"].is_null());
                assert!(failed, "{name} {how}: {report}");
            }
        }
    }
}

/// The same beyond one straight line: a line drawn against the path's direction, a spline, a
/// circle that a break replaces with two arcs, and a trim drawn across the curve.
#[test]
fn features_follow_pieces_of_reversed_free_form_closed_and_path_trimmed_curves() {
    let cases = [
        (
            "a line drawn against the path",
            "sketch.line",
            json!({"points": [[20, 0], [0, 0]], "ids": ["a"]}),
            "solid.pipe",
            "sketch.break",
            json!({"curve": "a", "points": [[15, 0]]}),
            1.0,
        ),
        (
            "a spline",
            "sketch.spline.fit_point",
            json!({"points": [[0, 0], [10, 4], [20, 0]], "ids": ["a"]}),
            "surface.extrude",
            "sketch.break",
            json!({"curve": "a", "points": [[10, 4]]}),
            1.0,
        ),
        (
            "a circle",
            "sketch.circle.center",
            json!({"center": [0, 0], "radius": 10, "id": "a"}),
            "surface.extrude",
            "sketch.break",
            json!({"curve": "a", "points": [[10, 0], [-10, 0]]}),
            1.0,
        ),
        (
            "a trim drawn across it",
            "sketch.line",
            json!({"points": [[0, 0], [30, 0]], "ids": ["a"]}),
            "surface.extrude",
            "sketch.trim.path",
            json!({"points": [[15, -2], [15, 2]]}),
            2.0 / 3.0,
        ),
        // The second crossing takes away a piece the first one made.
        (
            "a trim stroke that crosses it twice",
            "sketch.line",
            json!({"points": [[0, 0], [30, 0]], "ids": ["a"]}),
            "surface.extrude",
            "sketch.trim.path",
            json!({"points": [[15, -6], [15, 6], [25, 6], [25, -6]]}),
            1.0 / 3.0,
        ),
    ];
    for (name, draw, curve, feature, command, mut args, share) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        // A spline names its own curve.
        let made = run(&mut s, draw, curve);
        let a = made["curves"][0].as_str().or_else(|| made["id"].as_str()).unwrap_or("a").to_string();
        if args.get("curve").is_some() {
            args["curve"] = a.clone().into();
        }
        if command == "sketch.trim.path" {
            for (x, id) in [(10, "m"), (20, "n")] {
                run(&mut s, "sketch.line", json!({"points": [[x, -5], [x, 5]], "ids": [id], "construction": true}));
            }
        }
        run(&mut s, "sketch.finish", json!({}));
        let params = if feature == "solid.pipe" {
            json!({"path_sketch": "Path", "path": [a], "diameter": 2, "operation": "new", "body_name": "B"})
        } else {
            json!({"sketch": "Path", "curves": [a], "distance": 10, "body_name": "B"})
        };
        run(&mut s, feature, params);
        let size = |s: &Session| -> f64 {
            s.model
                .state()
                .bodies
                .iter()
                .map(|b| {
                    let m = solidcraft_kernel::measure(&b.body).unwrap();
                    if m.volume.abs() > 1.0 { m.volume } else { m.area }
                })
                .sum()
        };
        let whole = size(&s);
        run(&mut s, "sketch.edit", json!({"sketch": "Path"}));
        run(&mut s, command, args);
        run(&mut s, "sketch.finish", json!({}));
        let report = run(&mut s, "document.inspect", json!({"measure": false}));
        assert!(report["timeline"].as_array().unwrap().iter().all(|f| f["error"].is_null()), "{name}: {report}");
        let now = size(&s);
        assert!((now - whole * share).abs() < 0.01 * whole, "{name}: {now} of {whole}");
    }
}

/// One Trim stroke cuts a spline where another line crosses it and then takes away both pieces.
/// Each feature that lists the spline says it is missing, as after Delete: Surface Trim and Surface
/// Loft used every other curve of the sketch instead (#42923), and a wall lost a stretch, without
/// a message.
#[test]
fn a_curve_one_trim_stroke_takes_away_whole_is_missing_for_its_features() {
    let trim = json!({"body": "Sheet", "curves": {"sketch": "Curve", "curves": ["s1"]}, "keep": [5, 10, 0]});
    let loft = json!({"sections": [{"sketch": "Curve", "curves": ["s1"]}, {"sketch": "Top", "curves": ["t"]}], "body_name": "Skin"});
    let wall = json!({"sketch": "Curve", "curves": ["s1", "next"], "distance": 5, "body_name": "Wall"});
    for (feature, params) in [("surface.trim", trim), ("surface.loft", loft), ("surface.extrude", wall)] {
        let error = |command: &str, args: Value| {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Sheet"}));
            run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Up"}));
            run(&mut s, "sketch.create", json!({"plane": "Up", "name": "Top"}));
            run(&mut s, "sketch.line", json!({"points": [[30, -5], [30, 25]], "ids": ["t"]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
            let made = run(&mut s, "sketch.spline.fit_point", json!({"points": [[30, -5], [30, 5], [30, 15], [30, 25]]}));
            assert_eq!(made["curves"], json!(["s1"]), "{made}");
            run(&mut s, "sketch.line", json!({"points": [[24, -5], [34, 25]], "ids": ["cutter"]}));
            run(&mut s, "sketch.line", json!({"points": [[30, 25], [30, 35]], "ids": ["next"]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, feature, params.clone());
            run(&mut s, "sketch.edit", json!({"sketch": "Curve"}));
            run(&mut s, command, args);
            run(&mut s, "sketch.finish", json!({}));
            let report = run(&mut s, "document.inspect", json!({"measure": false}));
            report["timeline"].as_array().unwrap().last().unwrap()["error"].as_str().unwrap_or_default().to_string()
        };
        let trimmed = error("sketch.trim.path", json!({"points": [[29, 0], [35, 0], [35, 30], [29, 30], [29, 20], [31, 20]]}));
        assert!(trimmed.contains("unknown curve `s1`"), "{feature}: `{trimmed}`");
        assert_eq!(trimmed, error("sketch.delete", json!({"entities": ["s1"]})), "{feature}");
    }
}

#[test]
fn features_follow_the_curve_a_fillet_or_chamfer_draws_across_a_corner() {
    // Two 30 mm legs, 10 high. A round of radius 5 replaces 10 mm of them with a quarter circle,
    // a 5 mm chamfer with a 7.07 mm line.
    let cases = [
        ("surface.extrude", "sketch.fillet", json!({"a": "a", "b": "b", "radius": 5}), 50.0 + 2.5 * std::f64::consts::PI),
        ("surface.extrude", "sketch.chamfer.equal_distance", json!({"a": "a", "b": "b", "distance": 5}), 50.0 + 5.0 * std::f64::consts::SQRT_2),
        ("solid.extrude", "sketch.fillet", json!({"a": "a", "b": "b", "radius": 5}), 50.0 + 2.5 * std::f64::consts::PI),
        ("solid.pipe", "sketch.fillet", json!({"a": "a", "b": "b", "radius": 5}), 50.0 + 2.5 * std::f64::consts::PI),
    ];
    for (feature, command, args, length) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["a"]}));
        run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, 30]], "ids": ["b"]}));
        run(&mut s, "sketch.finish", json!({}));
        let params = match feature {
            "solid.pipe" => json!({"path_sketch": "Path", "path": ["a", "b"], "diameter": 2, "operation": "new", "body_name": "B"}),
            "solid.extrude" => {
                json!({"sketch": "Path", "thin": true, "curves": ["a", "b"], "thickness": 1, "distance": 10, "operation": "new", "body_name": "B"})
            }
            _ => json!({"sketch": "Path", "curves": ["a", "b"], "distance": 10, "body_name": "B"}),
        };
        run(&mut s, feature, params);
        // One body, and its size per mm of path.
        let size = |s: &Session| -> f64 {
            let bodies = &s.model.state().bodies;
            assert_eq!(bodies.len(), 1, "{feature} {command}");
            let m = solidcraft_kernel::measure(&bodies[0].body).unwrap();
            if m.volume.abs() > 1.0 { m.volume } else { m.area }
        };
        let whole = size(&s);
        run(&mut s, "sketch.edit", json!({"sketch": "Path"}));
        run(&mut s, command, args);
        run(&mut s, "sketch.finish", json!({}));
        let report = run(&mut s, "document.inspect", json!({"measure": false}));
        assert!(report["timeline"].as_array().unwrap().iter().all(|f| f["error"].is_null()), "{feature} {command}: {report}");
        let now = size(&s);
        assert!((now - whole * length / 60.0).abs() < 0.01 * whole, "{feature} {command}: {now} of {whole}");
        run(&mut s, "edit.undo", json!({}));
        assert!((size(&s) - whole).abs() < 1e-3 * whole, "{feature} {command}: undo");
    }
    // A radius that uses up the 5 mm wall between `a` and `c`: the list trades it for the round.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, 5]], "ids": ["w"]}));
    run(&mut s, "sketch.line", json!({"points": [[30, 5], [60, 5]], "ids": ["c"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Path", "curves": ["a", "w", "c"], "distance": 10, "body_name": "B"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Path"}));
    run(&mut s, "sketch.fillet", json!({"a": "a", "b": "w", "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let report = run(&mut s, "document.inspect", json!({"measure": false}));
    assert!(report["timeline"].as_array().unwrap().iter().all(|f| f["error"].is_null()), "{report}");
    let area = solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().area;
    assert!((area - 10.0 * (55.0 + 2.5 * std::f64::consts::PI)).abs() < 0.5, "{area}");
    // Two corners in one command, each using up its own 5 mm leg, and a corner using up both of
    // its legs: each list trades its own used-up lines for its own round.
    let quarter = 2.5 * std::f64::consts::PI;
    let runs: [(&[[[i32; 2]; 2]], Value, f64); 2] = [
        (
            &[[[0, 0], [30, 0]], [[30, 0], [30, 5]], [[0, 50], [30, 50]], [[30, 50], [30, 55]]],
            json!({"points": [{"a": "c0", "b": "c1"}, {"a": "c2", "b": "c3"}], "radius": 5}),
            20.0 * (25.0 + quarter),
        ),
        (&[[[0, 0], [5, 0]], [[5, 0], [5, 5]]], json!({"a": "c0", "b": "c1", "radius": 5}), 10.0 * quarter),
    ];
    for (lines, args, expected) in runs {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        let ids: Vec<String> = (0..lines.len()).map(|i| format!("c{i}")).collect();
        for (points, id) in lines.iter().zip(&ids) {
            run(&mut s, "sketch.line", json!({"points": points, "ids": [id]}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "Path", "curves": ids, "distance": 10, "body_name": "B"}));
        run(&mut s, "sketch.edit", json!({"sketch": "Path"}));
        run(&mut s, "sketch.fillet", args);
        run(&mut s, "sketch.finish", json!({}));
        let report = run(&mut s, "document.inspect", json!({"measure": false}));
        assert!(report["timeline"].as_array().unwrap().iter().all(|f| f["error"].is_null()), "{report}");
        let area: f64 = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().area).sum();
        assert!((area - expected).abs() < 0.5, "{area} of {expected}");
    }
    // A pipe along two drawn 3D lines follows the bend's arc.
    let mut s = Session::default();
    run(&mut s, "sketch.create3d", json!({"name": "Route"}));
    let lines = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [30, 0, 0], [30, 0, 30]]}));
    let (a, b) = (lines["curves"][0].clone(), lines["curves"][1].clone());
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch": "Route", "path": [a, b], "diameter": 2, "operation": "new", "body_name": "B"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Route"}));
    run(&mut s, "sketch.fillet", json!({"a": a, "b": b, "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let report = run(&mut s, "document.inspect", json!({"measure": false}));
    assert!(report["timeline"].as_array().unwrap().iter().all(|f| f["error"].is_null()), "{report}");
    let volume = solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().volume;
    assert!((volume - std::f64::consts::PI * (50.0 + 2.5 * std::f64::consts::PI)).abs() < 0.5, "{volume}");
    // A list that names one side only is that one curve still.
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, 30]], "ids": ["b"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Path", "curves": ["a"], "distance": 10, "body_name": "B"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Path"}));
    run(&mut s, "sketch.fillet", json!({"a": "a", "b": "b", "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let area = solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().area;
    assert!((area - 250.0).abs() < 0.1, "{area}");
}

#[test]
fn a_rounded_corner_where_a_closed_list_starts_keeps_the_way_it_runs() {
    // A 38.98 x 26.96 rectangle, listed from its first corner, with a 2 mm box patterned along
    // it. Rounding the corner between the last curve and the first keeps the copies going along
    // the bottom first. With a 4 mm wall in place of the closing side, a radius that uses it up
    // must not turn the list round either.
    let closed: &[[f64; 2]] = &[[60.0, 0.0], [98.98, 0.0], [98.98, 26.96], [60.0, 26.96], [60.0, 0.0]];
    let walled: &[[f64; 2]] = &[[64.0, 0.0], [98.98, 0.0], [98.98, 26.96], [60.0, 26.96], [60.0, 4.0], [64.0, 0.0]];
    let cases =
        [(closed, "c3", "c0", 4.52, [[59.0, -1.0], [75.1, -2.3], [91.6, -2.3], [96.7, 9.1], [95.7, 24.6]]), (walled, "c3", "c4", 6.0, [[0.0; 2]; 5])];
    for (points, a, b, radius, expected) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        let mut ids = Vec::new();
        for (i, ends) in points.windows(2).enumerate() {
            let id = format!("c{i}");
            run(&mut s, "sketch.line", json!({"points": ends, "ids": [id]}));
            ids.push(id);
        }
        run(&mut s, "sketch.finish", json!({}));
        let start = points[0];
        run(
            &mut s,
            "solid.box",
            json!({"length": 2, "width": 2, "height": 2, "center": [start[0], start[1], 1], "operation": "new", "name": "Bead"}),
        );
        run(&mut s, "solid.pattern.path", json!({"bodies": ["Body1"], "path_sketch": "Path", "path": ids, "count": 5, "spacing": 16.49}));
        let corners = |s: &Session| -> Vec<[f64; 2]> {
            let bodies = &s.model.state().bodies;
            bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().bbox.min).map(|p| [p.x, p.y]).collect()
        };
        let before = corners(&s);
        run(&mut s, "sketch.edit", json!({"sketch": "Path"}));
        run(&mut s, "sketch.fillet", json!({"a": a, "b": b, "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
        let report = run(&mut s, "document.inspect", json!({"measure": false}));
        assert!(report["timeline"].as_array().unwrap().iter().all(|f| f["error"].is_null()), "{report}");
        let after = corners(&s);
        assert_eq!(after.len(), 5, "{after:?}");
        if expected[0][0] > 0.0 {
            for (got, want) in after.iter().zip(expected) {
                assert!((got[0] - want[0]).abs() < 0.1 && (got[1] - want[1]).abs() < 0.1, "{after:?}");
            }
        } else {
            // The second copy is on the first side either way.
            assert!((after[1][0] - before[1][0]).abs() < 4.0 && (after[1][1] - before[1][1]).abs() < 4.0, "{before:?} then {after:?}");
        }
    }
}

/// Every way a line break is written starts a new line, and the characters that print nothing and that the font has no
/// glyph for are left out: none of them is set as the `?` of a missing glyph, as a text typed with `\n` and without
/// them is not.
#[test]
fn text_line_breaks_in_any_spelling_and_unprinted_characters_set_no_question_mark() {
    let area = |words: &str| {
        let mut s = new_sketch();
        run(&mut s, "sketch.text", json!({"text": words, "at": [0, 0], "height": 10}));
        profiles(&s)
    };
    let lines = area("A\nB");
    let one_line = area("AB");
    assert_eq!(lines.len(), 5, "{lines:?}");
    for breaks in ["A\r\nB", "A\rB", "A\u{85}B", "A\u{b}B", "A\u{c}B", "A\u{2028}B", "A\u{2029}B"] {
        assert_eq!(area(breaks), lines, "{breaks:?}");
    }
    for unprinted in ["A\u{feff}B", "A\u{2060}B", "A\u{fe0f}B", "\u{feff}AB"] {
        assert_eq!(area(unprinted), one_line, "{unprinted:?}");
    }
    // Nothing else is left of a text that is only such characters.
    let mut s = new_sketch();
    for empty in ["\u{feff}", "\r\n", "\u{2060}\u{fe0f}"] {
        let e = s.execute("sketch.text", &json!({"text": empty, "at": [0, 0]})).unwrap_err().to_string();
        assert!(e.contains("must not be empty"), "{empty:?}: {e}");
    }
    // Editing a text, and a text built from a text parameter, read them the same way.
    run(&mut s, "sketch.text", json!({"text": "I", "at": [0, 0], "height": 10}));
    let link = s.doc.sketch(s.active_sketch.unwrap()).unwrap().links[0].id.clone();
    run(&mut s, "sketch.edit_text", json!({"link": link, "text": "A\r\nB"}));
    assert_eq!(profiles(&s), lines);
    let mut p = Session::default();
    run(&mut p, "parameters.add", json!({"name": "lbl", "unit": "text", "expression": "AB"}));
    run(&mut p, "sketch.create", json!({"plane": "XY"}));
    run(&mut p, "sketch.text", json!({"text_expression": "lbl", "at": [0, 0], "height": 10}));
    assert_eq!(profiles(&p), one_line);
    run(&mut p, "parameters.change", json!({"name": "lbl", "expression": "A\r\nB"}));
    assert_eq!(profiles(&p), lines);
}

/// `sketch-text-parameter-line-break-0.63.0.sc` was saved by a 0.63.0 development build from the
/// text parameter `lbl` = "A\r\nB", sketched at 10 mm and extruded 2 mm as `Label`, when the CR was
/// drawn as a ?. Opened now, the design is evaluated again beside the window, which says it came
/// out differently and keeps the saved bodies.
#[test]
fn a_saved_text_parameter_line_break_drawn_as_a_question_mark_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sketch-text-parameter-line-break-0.63.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let volume = |s: &Session| s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum::<f64>();
    let saved = volume(&opened);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&opened) - saved).abs() < 1e-6, "kept as saved");
}

/// `sketch-text-bold-arial-0.69.2.sc` was saved by the SolidCraft 0.69.2 release with the two fonts
/// this test writes as the only installed ones: an "I" in bold `Arial`, sketched at 10 mm and
/// extruded 2 mm as `Label`. Arial Narrow Bold gives "Arial" as its typographic family and comes
/// first in the folder, so the text was set in it (#36607). Opened now, the design says it came out
/// differently and keeps the saved body; Undo shows the text in Arial Bold.
/// The font folder is named in a process of its own, so no other test sees the variable.
#[test]
fn a_saved_bold_arial_text_drawn_in_arial_narrow_says_it_came_out_differently() {
    const CHILD: &str = "SOLIDCRAFT_TEST_BOLD_ARIAL";
    if std::env::var_os(CHILD).is_none() {
        // Arial Bold has the outlines of Liberation Sans here and Arial Narrow Bold those of BIZ
        // UDPGothic, so the areas of their "I" (see the font test above) tell which one was used.
        // Name ids: 1 family, 4 full name, 16 typographic family.
        let narrow = concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf");
        let narrow = std::fs::read(narrow).unwrap();
        let narrow_names = [(1, "Arial Narrow"), (4, "Arial Narrow Bold"), (16, "Arial")];
        let own = solidcraft_sketch::font_data(None).unwrap();
        let folder = std::env::temp_dir().join(format!("solidcraft-bold-arial-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let write = |file: &str, font: Option<Vec<u8>>| std::fs::write(folder.join(file), font.unwrap()).unwrap();
        write("ARIALNB.TTF", solidcraft_testkit::named_font(&narrow, &narrow_names, true, false));
        write("arialbd.ttf", solidcraft_testkit::named_font(own.bytes(), &[(1, "Arial"), (4, "Arial Bold")], true, false));
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["a_saved_bold_arial_text_drawn_in_arial_narrow_says_it_came_out_differently", "--test-threads=1"])
            .env("SOLIDCRAFT_FONT_DIRS", &folder)
            .env(CHILD, "1")
            .output()
            .unwrap();
        std::fs::remove_dir_all(folder).unwrap();
        let said = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&child.stderr));
        return;
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sketch-text-bold-arial-0.69.2.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |s: &Session, area: f64| {
        let volume = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum::<f64>();
        assert!((volume - 2.0 * area).abs() < 2e-3, "{volume} against {}", 2.0 * area);
    };
    near(&opened, 17.6385);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    near(&opened, 17.6385);
    run(&mut opened, "edit.undo", json!({}));
    near(&opened, 13.5557);
}

/// Break kept one piece under the old curve's id, and a loft connector named that id with a
/// fraction of it: the connector slid along the section, and the loft twisted to another shape.
#[test]
fn a_loft_connector_stays_at_its_point_when_its_curve_is_broken() {
    let lofted = |cmd: &str| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
        let corners = [[-10, -10], [10, -10], [10, 10], [-10, 10]];
        run(&mut s, "sketch.line", json!({"points": corners, "closed": true, "ids": ["s1", "s2", "s3", "s4"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "Circle"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"}));
        run(&mut s, "sketch.finish", json!({}));
        let sections = if cmd == "surface.loft" {
            json!([{"sketch": "Square", "curves": ["s1", "s2", "s3", "s4"]}, {"sketch": "Circle", "curves": ["c"]}])
        } else {
            json!([{"sketch": "Square"}, {"sketch": "Circle"}])
        };
        run(&mut s, cmd, json!({"sections": sections, "connectors": [[{"curve": "s1", "at": 0.5}, {"curve": "c", "at": 0.875}]]}));
        s
    };
    // The connector's point on section `section`: its curve, its fraction and where that is.
    let connector = |s: &Session, sketch_name: &str, section: usize| {
        let point = s
            .doc
            .features
            .iter()
            .find_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Loft { connectors, .. } | solidcraft_doc::FeatureKind::SurfaceLoft { connectors, .. } => {
                    connectors.first().and_then(|c| c.points.get(section)).cloned()
                }
                _ => None,
            })
            .unwrap();
        let feature = s.doc.features.iter().find(|f| f.name == sketch_name).unwrap().id;
        let sk = s.doc.sketch(feature).unwrap();
        let ci = sk.curve_index(&point.curve).unwrap();
        let pieces = sk.exact_segs(ci).unwrap_or_else(|| sk.segs(ci));
        (point.curve.clone(), point.at, solidcraft_kernel::profile_curve_point(&pieces, point.at).unwrap())
    };
    let builds = |s: &Session, what: &str| {
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty() && !s.model.state().bodies.is_empty(), "{what}: {errors:?}");
    };
    for cmd in ["solid.loft", "surface.loft"] {
        // The kept piece holds the point, then the new piece does.
        for (cut, kept, at) in [(6, true, 0.625), (-6, false, 0.375)] {
            let mut s = lofted(cmd);
            run(&mut s, "sketch.edit", json!({"sketch": "Square"}));
            let made = ids(&run(&mut s, "sketch.break", json!({"curve": "s1", "points": [[cut, -10]]}))["curves"]);
            run(&mut s, "sketch.finish", json!({}));
            let (curve, fraction, p) = connector(&s, "Square", 0);
            assert_eq!(&curve, &made[usize::from(!kept)], "{cmd} {cut}");
            assert!(close(fraction, at) && p.dist(Vec2::new(0.0, -10.0)) < 1e-6, "{cmd} {cut}: {fraction} at {p:?}");
            builds(&s, &format!("{cmd} break at {cut}"));
        }
        // A circle broken in two.
        let mut s = lofted(cmd);
        let (.., before) = connector(&s, "Circle", 1);
        run(&mut s, "sketch.edit", json!({"sketch": "Circle"}));
        run(&mut s, "sketch.break", json!({"curve": "c", "points": [[10, 0], [-10, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        let (.., after) = connector(&s, "Circle", 1);
        assert!(before.dist(after) < 1e-6, "{cmd}: {before:?} became {after:?}");
        builds(&s, &format!("{cmd} broken circle"));
        // A Trim of one end shortens the curve: the point has another fraction of it.
        let mut s = lofted(cmd);
        run(&mut s, "sketch.edit", json!({"sketch": "Square"}));
        run(&mut s, "sketch.line", json!({"points": [[6, -12], [6, -8]]}));
        run(&mut s, "sketch.trim", json!({"curve": "s1", "at": [8, -10]}));
        let (curve, fraction, p) = connector(&s, "Square", 0);
        assert!(curve == "s1" && close(fraction, 0.625) && p.dist(Vec2::new(0.0, -10.0)) < 1e-6, "{cmd} end trim: {fraction} at {p:?}");
        // A middle Trim leaves the point on the far piece.
        let mut s = lofted(cmd);
        run(&mut s, "sketch.edit", json!({"sketch": "Square"}));
        for x in [-6, -3] {
            run(&mut s, "sketch.line", json!({"points": [[x, -12], [x, -8]]}));
        }
        run(&mut s, "sketch.trim", json!({"curve": "s1", "at": [-4.5, -10]}));
        let (curve, _, p) = connector(&s, "Square", 0);
        assert!(curve != "s1" && p.dist(Vec2::new(0.0, -10.0)) < 1e-6, "{cmd} trim: {curve} at {p:?}");
    }
}

/// A Split Body tool that is one spline: a break replaces the curve with two new ones, and the
/// split still cuts along both.
#[test]
fn a_split_body_follows_both_pieces_of_a_broken_spline() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "B"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
    let spline = run(&mut s, "sketch.spline.fit_point", json!({"points": [[15, -5], [12, 10], [15, 25]]}))["curves"][0].clone();
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.split_body", json!({"body": "B", "sketch": sketch, "line": spline}));
    let volumes = |s: &Session| -> Vec<f64> {
        let mut v: Vec<f64> = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let whole = volumes(&s);
    assert_eq!(whole.len(), 2);
    run(&mut s, "sketch.edit", json!({"sketch": "Cut"}));
    run(&mut s, "sketch.break", json!({"curve": spline, "points": [[12, 10]]}));
    run(&mut s, "sketch.finish", json!({}));
    let report = run(&mut s, "document.inspect", json!({"measure": false}));
    assert!(report["timeline"].as_array().unwrap().iter().all(|f| f["error"].is_null()), "{report}");
    let now = volumes(&s);
    assert!(now.len() == 2 && whole.iter().zip(&now).all(|(a, b)| (a - b).abs() < 1.0), "{whole:?} {now:?}");
}

/// A patch of four sides keeps all of a side that a Break cut in two, and of a side of arcs.
#[test]
fn a_boundary_patch_keeps_a_broken_side_whole() {
    let area = |s: &Session| -> f64 { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().area).sum() };
    for (name, curve, at) in [("a straight side", "a", [15.0, 0.0]), ("an arc side", "c", [15.0, 25.0])] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Loop"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [30, 0], [30, 20]], "ids": ["a", "b"]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [30, 20], "end": [0, 20], "through": [15, 25], "id": "c"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 0]], "ids": ["d"]}));
        let sketch = s.active_sketch.unwrap();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.boundary", json!({"sketch": sketch, "curves": ["a", "b", "c", "d"], "body_name": "B"}));
        let whole = area(&s);
        run(&mut s, "sketch.edit", json!({"sketch": "Loop"}));
        run(&mut s, "sketch.break", json!({"curve": curve, "points": [at]}));
        run(&mut s, "sketch.finish", json!({}));
        let report = run(&mut s, "document.inspect", json!({"measure": false}));
        assert!(report["timeline"].as_array().unwrap().iter().all(|f| f["error"].is_null()), "{name}: {report}");
        let now = area(&s);
        assert!((now - whole).abs() < 1e-3 * whole, "{name}: {now} of {whole}");
    }
}

/// A pipe along a drawn 3D line keeps both halves of a Break, and both ends of a middle Trim.
#[test]
fn a_pipe_along_a_3d_line_follows_its_break_and_trim() {
    for (how, command, pieces) in [("break", "sketch.break", 2), ("trim", "sketch.trim", 2)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
        run(&mut s, "sketch.options", json!({"sketch_3d": true}));
        let wire = run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [30, 0, 0]]}))["curves"][0].clone();
        for (x, id) in [(10, "m"), (20, "n")] {
            run(&mut s, "sketch.line", json!({"points": [[x, -5], [x, 5]], "ids": [id], "construction": true}));
        }
        let sketch = s.active_sketch.unwrap();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.pipe", json!({"path_sketch": sketch, "path": [wire], "diameter": 2, "operation": "new", "body_name": "B"}));
        let volume = |s: &Session| -> f64 { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum() };
        let whole = volume(&s);
        run(&mut s, "sketch.edit", json!({"sketch": "Path"}));
        let args = if command == "sketch.break" { json!({"curve": wire, "points": [[15, 0]]}) } else { json!({"curve": wire, "at": [15, 0]}) };
        run(&mut s, command, args);
        run(&mut s, "sketch.finish", json!({}));
        let kind = &s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Pipe { .. })).unwrap().kind;
        let solidcraft_doc::FeatureKind::Pipe { path, .. } = kind else { panic!("{kind:?}") };
        assert_eq!(path.len(), pieces, "{how}");
        if how == "break" {
            let now = volume(&s);
            assert!((now - whole).abs() < 0.01 * whole, "{now} of {whole}");
        }
    }
}

/// Refs #5977: rounding an offset square must leave a closed, extrudable profile.
#[test]
fn an_offset_square_takes_a_fillet_and_extrudes_the_rounded_frame() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,100]}));
    run(&mut s, "sketch.offset", json!({"curves":["l1","l2","l3","l4"],"distance":5}));
    run(&mut s, "sketch.fillet", json!({"a":"l5","b":"l6","radius":10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":10}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let body = &measured["bodies"][0];
    assert_eq!(measured["body_count"], 1);
    assert_eq!(body["closed"], true);
    // The 100-square frame has a 90-square hole. Rounding one inner corner with
    // r=10 adds the 10-square minus its quarter circle, through a height of 10.
    let expected = (10000.0 - 8100.0 + 100.0 - 25.0 * std::f64::consts::PI) * 10.0;
    let actual = body["volume_mm3"].as_f64().unwrap();
    assert!((actual - expected).abs() < 1e-6, "{measured}");
}

#[test]
fn text_missing_glyph_warns_without_refusing_and_clears_when_fixed() {
    let font = concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf");

    let mut s = new_sketch();
    let missing = run(&mut s, "sketch.text", json!({"text": "A \u{2161} B", "at": [0, 0], "height": 10}));
    let warnings = missing["warnings"].as_array().expect("missing-glyph warning expected");
    assert_eq!(warnings.len(), 1, "{missing}");
    let w = warnings[0].as_str().unwrap();
    assert!(w.contains("Liberation Sans") && w.contains("'Ⅱ'"), "{w}");
    assert!(!profiles(&s).is_empty(), "missing glyph still produces closed profiles");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 2}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!(m["total"]["volume_mm3"].as_f64().unwrap_or(0.0) > 0.0, "{m}");

    let mut s = new_sketch();
    let clean = run(&mut s, "sketch.text", json!({"text": "AB", "at": [0, 0], "height": 10}));
    assert!(clean.get("warnings").is_none(), "{clean}");
    let link = clean["link"].as_str().unwrap().to_string();

    let edited_missing = run(&mut s, "sketch.edit_text", json!({"link": link, "text": "A \u{2161} B"}));
    let w = edited_missing["warnings"][0].as_str().unwrap();
    assert!(w.contains("Liberation Sans") && w.contains("'Ⅱ'"), "{edited_missing}");

    // Switching to a font that has 'Ⅱ' clears the warning.
    let with_glyph = run(&mut s, "sketch.edit_text", json!({"link": link, "font": font}));
    assert!(with_glyph.get("warnings").is_none(), "{with_glyph}");

    // Switching back to the built-in font via live edit surfaces the warning again, and editing
    // back to "AB" clears it.
    let live_missing = run(&mut s, "sketch.edit_text", json!({"link": link, "font": "", "live": true}));
    let w = live_missing["warnings"][0].as_str().unwrap();
    assert!(w.contains("Liberation Sans") && w.contains("'Ⅱ'"), "{live_missing}");
    let live_clean = run(&mut s, "sketch.edit_text", json!({"link": link, "text": "AB", "live": true}));
    assert!(live_clean.get("warnings").is_none(), "{live_clean}");
    run(&mut s, "sketch.drag_end", json!({}));
}

#[test]
fn batch_edit_text_aggregates_missing_glyph_warnings_with_link_ids() {
    let mut s = new_sketch();
    let a = run(&mut s, "sketch.text", json!({"text": "AB", "at": [0, 0], "height": 10}))["link"].as_str().unwrap().to_string();
    let b = run(&mut s, "sketch.text", json!({"text": "CD", "at": [30, 0], "height": 10}))["link"].as_str().unwrap().to_string();

    let r = run(&mut s, "sketch.edit_text", json!({"edits": [{"link": a, "text": "A \u{2161} B"}, {"link": b, "text": "C \u{5b57} D"}]}));
    let warnings = r["warnings"].as_array().expect("batch warnings expected");
    assert_eq!(warnings.len(), 2, "{r}");
    assert!(warnings[0].as_str().unwrap().starts_with(&format!("{a}: ")) && warnings[0].as_str().unwrap().contains("'Ⅱ'"), "{r}");
    assert!(warnings[1].as_str().unwrap().starts_with(&format!("{b}: ")) && warnings[1].as_str().unwrap().contains("'字'"), "{r}");
    assert!(r["edits"][0].get("warnings").is_none() && r["edits"][1].get("warnings").is_none(), "{r}");

    let clean = run(&mut s, "sketch.edit_text", json!({"edits": [{"link": a, "text": "AB"}, {"link": b, "text": "CD"}]}));
    assert!(clean.get("warnings").is_none(), "{clean}");
}

#[test]
fn text_expression_parameter_change_to_missing_glyph_surfaces_model_warning() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "lbl", "unit": "text", "expression": "AB"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let sketch_id = s.active_sketch.unwrap();
    let r = run(&mut s, "sketch.text", json!({"text_expression": "lbl", "at": [0, 0], "height": 10}));
    assert!(r.get("warnings").is_none(), "{r}");
    assert_eq!(s.model.result(sketch_id).and_then(|res| res.warning.as_deref()), None);
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "parameters.change", json!({"name": "lbl", "expression": "A \u{2161} B"}));
    let warn = s.model.result(sketch_id).and_then(|res| res.warning.as_deref()).unwrap_or_default();
    assert!(warn.contains("Liberation Sans") && warn.contains("'Ⅱ'"), "{warn}");
    assert!(!s.model.state().sketch(sketch_id).unwrap().profiles.is_empty());

    run(&mut s, "parameters.change", json!({"name": "lbl", "expression": "AB"}));
    assert_eq!(s.model.result(sketch_id).and_then(|res| res.warning.as_deref()), None);
}

#[test]
fn text_font_parameter_updates_linked_labels_and_keeps_heights() {
    const CHILD: &str = "SOLIDCRAFT_TEST_FONT_PARAM_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let font_dir = concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic");
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cmd::sketch_modify::tests::text_font_parameter_updates_linked_labels_and_keeps_heights", "--nocapture"])
            .env("SOLIDCRAFT_FONT_DIRS", font_dir)
            .env(CHILD, "1")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success() && out.contains("1 passed"), "{out}{}", String::from_utf8_lossy(&child.stderr));
        return;
    }

    // Repository-owned BIZ UDPGothic ("I" is 17.6385 mm² at 10 mm; Liberation Sans "I" is 13.5557 mm²).
    const OTHER_FONT: &str = "BIZ UDPGothic";

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "LabelFont", "unit": "text", "expression": solidcraft_sketch::DEFAULT_FONT_FAMILY}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let sketch_id = s.active_sketch.unwrap();

    let first = run(&mut s, "sketch.text", json!({"text": "I", "at": [0, 0], "height": 11, "font": "=LabelFont"}));
    let second = run(&mut s, "sketch.text", json!({"text": "I", "at": [0, 20], "height": 8, "font": "=LabelFont"}));
    assert_eq!(first["exprs"]["font"], json!("LabelFont"));
    assert_eq!(second["exprs"]["font"], json!("LabelFont"));
    let first_link = first["link"].as_str().unwrap().to_string();
    let second_link = second["link"].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));

    let snapshot = |s: &Session, link_id: &str| {
        let state = s.model.state();
        let solved = state.sketch(sketch_id).unwrap();
        let sk = &solved.sketch;
        let link = sk.link(link_id).expect("text link");
        let (font, expr_font, height) = match &link.source {
            LinkSource::Text { font, height, exprs, .. } => (font.clone(), exprs.font.clone(), *height),
            other => panic!("expected text link, got {other:?}"),
        };
        let curves: Vec<Vec<Vec2>> = sk.link_curves(link_id).into_iter().map(|ci| sk.polyline(ci)).collect();
        assert!(!curves.is_empty(), "link {link_id} should have outlines");
        let link_curve_ids: std::collections::HashSet<&str> = sk.link_curves(link_id).into_iter().map(|ci| sk.curves[ci].id.as_str()).collect();
        let area: f64 = solved
            .profiles
            .iter()
            .filter(|profile| profile.curve_ids().iter().all(|id| link_curve_ids.contains(id.as_str())))
            .map(|profile| profile.area)
            .sum();
        (font, expr_font, height, curves, area)
    };

    let (first_font_before, first_expr_before, first_height_before, first_outlines_before, first_area_before) = snapshot(&s, &first_link);
    let (second_font_before, second_expr_before, second_height_before, second_outlines_before, second_area_before) = snapshot(&s, &second_link);
    assert_eq!(first_font_before.as_deref(), Some(solidcraft_sketch::DEFAULT_FONT_FAMILY));
    assert_eq!(second_font_before.as_deref(), Some(solidcraft_sketch::DEFAULT_FONT_FAMILY));
    assert_eq!(first_expr_before.as_deref(), Some("LabelFont"));
    assert_eq!(second_expr_before.as_deref(), Some("LabelFont"));
    assert!((first_height_before - 11.0).abs() < 1e-9);
    assert!((second_height_before - 8.0).abs() < 1e-9);
    assert!((first_area_before - 13.5557 * 1.1 * 1.1).abs() < 2e-3, "{first_area_before}");
    assert!((second_area_before - 13.5557 * 0.8 * 0.8).abs() < 2e-3, "{second_area_before}");

    run(&mut s, "parameters.change", json!({"name": "LabelFont", "expression": OTHER_FONT}));
    assert_eq!(s.model.result(sketch_id).and_then(|res| res.error.as_deref()), None);
    assert_eq!(s.model.result(sketch_id).and_then(|res| res.warning.as_deref()), None);

    let (first_font_after, first_expr_after, first_height_after, first_outlines_after, first_area_after) = snapshot(&s, &first_link);
    let (second_font_after, second_expr_after, second_height_after, second_outlines_after, second_area_after) = snapshot(&s, &second_link);
    assert_eq!(first_font_after.as_deref(), Some(OTHER_FONT));
    assert_eq!(second_font_after.as_deref(), Some(OTHER_FONT));
    assert_eq!(first_expr_after.as_deref(), Some("LabelFont"));
    assert_eq!(second_expr_after.as_deref(), Some("LabelFont"));
    assert!((first_height_after - 11.0).abs() < 1e-9);
    assert!((second_height_after - 8.0).abs() < 1e-9);
    assert_ne!(first_outlines_after, first_outlines_before, "first label outlines should follow the new font");
    assert_ne!(second_outlines_after, second_outlines_before, "second label outlines should follow the new font");
    assert!((first_area_after - 17.6385 * 1.1 * 1.1).abs() < 2e-3, "{first_area_after}");
    assert!((second_area_after - 17.6385 * 0.8 * 0.8).abs() < 2e-3, "{second_area_after}");

    // Choosing a literal font on one label unlinks only that label.
    run(&mut s, "sketch.edit", json!({"sketch": sketch_id}));
    run(&mut s, "sketch.edit_text", json!({"link": second_link, "font": OTHER_FONT}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": "LabelFont", "expression": solidcraft_sketch::DEFAULT_FONT_FAMILY}));
    let (first_font_final, first_expr_final, _, _, _) = snapshot(&s, &first_link);
    let (second_font_final, second_expr_final, _, _, _) = snapshot(&s, &second_link);
    assert_eq!(first_font_final.as_deref(), Some(solidcraft_sketch::DEFAULT_FONT_FAMILY));
    assert_eq!(first_expr_final.as_deref(), Some("LabelFont"));
    assert_eq!(second_font_final.as_deref(), Some(OTHER_FONT));
    assert_eq!(second_expr_final, None);
}

#[test]
fn only_missing_glyphs_path_text_and_whitespace_font_warn_once_through_roundtrip() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "px", "unit": "mm", "expression": "80 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let sketch_id = s.active_sketch.unwrap();

    // Only-missing characters ('Ⅱ' rendered via '?', U+FFFF rendered via .notdef) still produce
    // outlines and emit missing-glyph warnings; whitespace font resolves to Liberation Sans.
    let only_roman = run(&mut s, "sketch.text", json!({"text": "\u{2161}", "at": [0, 0], "height": 10, "font": "   "}));
    assert!(!ids(&only_roman["curves"]).is_empty(), "{only_roman}");
    assert_eq!(only_roman["warnings"], json!(["the font Liberation Sans has no glyph for 'Ⅱ'; missing glyphs render as '?' or placeholder"]));

    let only_notdef = run(&mut s, "sketch.text", json!({"text": "\u{ffff}", "at": [20, 0], "height": 10}));
    assert!(!ids(&only_notdef["curves"]).is_empty(), "{only_notdef}");
    assert_eq!(
        only_notdef["warnings"],
        json!(["the font Liberation Sans has no glyph for '\\u{ffff}'; missing glyphs render as '?' or placeholder"])
    );

    // Path text with missing glyph warns on creation, and does not duplicate on rebuild or JSON roundtrip.
    run(&mut s, "sketch.line", json!({"points": [[0, 30], ["px", 30]], "ids": ["path_line"]}));
    let pathed = run(&mut s, "sketch.text", json!({"text": "A \u{2161} B", "at": [0, 0], "height": 10, "path": "path_line"}));
    assert_eq!(pathed["guide"], json!("path_line"));
    assert_eq!(pathed["warnings"], json!(["the font Liberation Sans has no glyph for 'Ⅱ'; missing glyphs render as '?' or placeholder"]));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "parameters.change", json!({"name": "px", "expression": "110 mm"}));
    let warn = s.model.result(sketch_id).and_then(|res| res.warning.as_deref()).unwrap_or_default().to_string();
    assert_eq!(warn.matches("text \"A \u{2161} B\"").count(), 1, "{warn}");

    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let reopened_warn = reopened.model.result(sketch_id).and_then(|res| res.warning.as_deref()).unwrap_or_default();
    assert_eq!(reopened_warn, warn);
}

/// A coordinate of 1e12 is the right shape for a point, so the refusal names its size, not its
/// shape. A scale factor outside 1e-9..1e6 is positive, so the refusal names the limits.
#[test]
fn a_point_or_scale_factor_out_of_range_is_named_as_out_of_range() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let refusal = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).expect_err("refused").to_string();
    let size = "of numbers (each below 1e9 in size)";
    for (id, p, key) in [
        ("sketch.move", json!({"entities": ["l1"], "translate": [1e12, 0]}), "translate"),
        ("sketch.circle.two_point", json!({"p0": [1e12, 0], "p1": [5, 5]}), "p0"),
    ] {
        let err = refusal(&mut s, id, p);
        assert!(err.contains(key) && err.contains(size), "{id}: {err}");
    }
    let limits = "between 1e-9 and 1e6";
    for factor in [1e12, 1e-12, 1e6] {
        let err = refusal(&mut s, "sketch.scale", json!({"entities": ["l1"], "factor": factor}));
        assert!(err.contains(limits), "sketch.scale {factor}: {err}");
        let err = refusal(&mut s, "sketch.transform", json!({"entities": ["l1"], "scale_x": factor}));
        assert!(err.contains(limits), "sketch.transform {factor}: {err}");
    }
    // Not a size problem: zero, a negative and a word are still "positive".
    for factor in [json!(0), json!(-2), json!("big")] {
        let err = refusal(&mut s, "sketch.scale", json!({"entities": ["l1"], "factor": factor}));
        assert!(err.contains("must be a positive number"), "{factor}: {err}");
    }
}

/// A size the commands cannot take for being too large is refused as too large. A circle's
/// `radius` of 1e12 said "`radius` must be a number", a slot's `width` the same, and an offset's
/// `distance` said "must be a length expression"; each one was a number.
#[test]
fn a_size_too_large_for_a_sketch_command_is_refused_as_too_large_not_as_no_number() {
    let mut s = new_sketch();
    let c = run(&mut s, "sketch.circle.center", json!({"center": [5, 5], "radius": 2}));
    let c1 = ids(&c["curves"])[0].clone();
    let n = sketch(&s).curves.len();
    let range = "must be a number between -1e9 and 1e9";
    let cases = [
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 1e12}), format!("`radius` {range}")),
        ("sketch.circle.center", json!({"center": [0, 0], "diameter": 1e12}), format!("`diameter` {range}")),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": "1e9"}), "radius must be less than 1e8".to_string()),
        ("sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 1e12, "sides": 6}), format!("`radius` {range}")),
        ("sketch.slot.overall", json!({"p0": [0, 0], "p1": [20, 0], "width": 1e12}), format!("`width` {range}")),
        ("sketch.slot.overall", json!({"p0": [0, 0], "p1": [20, 0], "width": "1e12"}), "`width` must be less than 1e9".to_string()),
        ("sketch.offset", json!({"curves": [c1], "distance": 1e12}), format!("`distance` {range}")),
        // What is no number is still said not to be one, and a size that is too small is still not positive.
        ("sketch.circle.center", json!({"center": [0, 0], "radius": true}), "`radius` must be a number".to_string()),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 0}), "radius must be positive".to_string()),
        ("sketch.slot.overall", json!({"p0": [0, 0], "p1": [20, 0], "width": -1}), "`width` must be positive".to_string()),
        ("sketch.offset", json!({"curves": [c1], "distance": true}), "`distance` must be a length expression".to_string()),
    ];
    for (cmd, p, want) in cases {
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.ends_with(&want), "{cmd} {p}: {e}");
        assert_eq!(sketch(&s).curves.len(), n, "{cmd} {p}");
    }
}

#[test]
fn offset_names_owning_sketch_when_given_curve_ids_from_another_sketch() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "BaseSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.finish", json!({}));

    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "EmptySketch"}));
    let err = s
        .execute("sketch.offset", &json!({"curves": ["l2", "l4", "l1"], "distance": "2", "chain": true, "flip": false, "instances": 1}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("unknown curve `l2`"), "{err}");
    assert!(err.contains("BaseSketch"), "{err}");
    assert!(err.contains("project"), "{err}");

    let missing = s.execute("sketch.offset", &json!({"curves": ["l999"], "distance": "2"})).unwrap_err().to_string();
    assert!(missing.contains("unknown curve `l999`"), "{missing}");
    assert!(!missing.contains("BaseSketch"), "{missing}");

    // When two other sketches contain `l1`, both are named.
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "ThirdSketch"}));
    let both = s.execute("sketch.offset", &json!({"curves": ["l1"], "distance": "2"})).unwrap_err().to_string();
    assert!(both.contains("unknown curve `l1`"), "{both}");
    assert!(both.contains("BaseSketch") && both.contains("EmptySketch"), "{both}");
}

/// An outline of more than 500 curves is offset when all of them are picked, as it is from one
/// of them with `chain`; 501 curves apart from each other are refused, and nothing changes.
#[test]
fn an_outline_of_more_than_500_picked_curves_is_offset() {
    let sides = 600;
    let radius = 300.0;
    let half = std::f64::consts::PI / sides as f64;
    let outline: Vec<_> = (0..sides).map(|i| (2.0 * half * i as f64).det_sin_cos()).map(|(y, x)| json!([radius * x, radius * y])).collect();
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    let picked: Vec<String> = sketch(&s).curves.iter().map(|c| c.id.clone()).collect();
    assert_eq!(picked.len(), sides);
    let made = run(&mut s, "sketch.offset", json!({"curves": picked, "distance": 1, "side": [400, 0]}));
    let curves: Vec<String> = serde_json::from_value(made["curves"].clone()).unwrap();
    assert_eq!(curves.len(), sides);
    assert_eq!(made["sides"].as_array().map(Vec::len), Some(1), "one chain, one offset");
    // The sides move out by the distance, so the corners by the distance over cos(half).
    let corners_stand_out_by = |s: &Session, distance: f64| {
        let sk = sketch(s);
        assert_closed_offset(&sk, &curves);
        for id in &curves {
            let (a, b) = sk.curves[sk.curve_index(id).unwrap()].kind.ends().unwrap();
            for p in [a, b] {
                let out = sk.points[p].pos.len() - radius;
                assert!(close(out, distance / half.det_cos()), "{id}: {out} for {distance}");
            }
        }
    };
    corners_stand_out_by(&s, 1.0);
    run(&mut s, "parameters.change", json!({"name": made["param"], "expression": "2"}));
    corners_stand_out_by(&s, 2.0);

    let mut s = new_sketch();
    for i in 0..501 {
        let (x, y) = ((i % 25) as f64 * 10.0, (i / 25) as f64 * 10.0);
        run(&mut s, "sketch.line", json!({"points": [[x, y], [x + 6.0, y + 1.0]]}));
    }
    let before = sketch(&s);
    let apart: Vec<String> = before.curves.iter().map(|c| c.id.clone()).collect();
    let error = s.execute("sketch.offset", &json!({"curves": apart, "distance": 1})).unwrap_err().to_string();
    assert!(error.contains("more than 500 separate chains"), "{error}");
    assert_eq!(sketch(&s), before);
}

/// #39672: deleting one copy of a sketch pattern turns the others into ordinary geometry; the reply
/// names the pattern, from the Delete key's command too. Deleting every copy, the whole pattern or
/// something outside it releases nothing.
#[test]
fn deleting_part_of_a_pattern_names_the_pattern_it_releases() {
    let drawn = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 3}));
        run(&mut s, "sketch.line", json!({"points": [[0, 40], [10, 40]], "ids": ["apart"]}));
        let made = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["c1"], "count": 4, "spacing": 10}));
        let id = made["pattern"].as_str().unwrap().to_string();
        let sketch = s.doc.sketch(s.active_sketch.unwrap()).unwrap();
        let copies: Vec<String> = sketch.patterns[0].instances.iter().flat_map(|i| i.curves.clone()).filter(|c| c != "c1").collect();
        assert_eq!(copies.len(), 3);
        (s, id, copies)
    };
    let (_, _, copies) = drawn();
    let everything: Vec<String> = copies.iter().cloned().chain(["c1".to_string()]).collect();
    for (gone, releases) in [
        (vec![copies[1].clone()], true),
        (vec!["c1".to_string()], true),
        (copies.clone(), false),
        (everything, false),
        (vec!["apart".to_string()], false),
    ] {
        let items: Vec<Value> = gone.iter().map(|id| json!({"type": "sketch_curve", "id": id})).collect();
        for (command, params) in [("sketch.delete", json!({"entities": gone})), ("selection.delete", json!({"items": items}))] {
            let (mut s, id, _) = drawn();
            let reply = run(&mut s, command, params);
            let named = reply.get("released_patterns").cloned();
            assert_eq!(named, releases.then(|| json!([id])), "{command} {gone:?}: {reply}");
        }
    }
    // The sketch goes in the same delete, and the copies left with it: nothing is released.
    let (mut s, _, copies) = drawn();
    let items = json!([{"type": "sketch_curve", "id": copies[1]}, {"type": "feature", "id": s.active_sketch.unwrap()}]);
    let reply = run(&mut s, "selection.delete", json!({"items": items}));
    assert!(s.active_sketch.is_none() && reply.get("released_patterns").is_none(), "{reply}");
}

/// A circle of radius `r` about the origin and its touching point at `deg` degrees, with the
/// direction of the tangent there (counter-clockwise).
fn touching(r: f64, deg: f64) -> (Vec2, Vec2) {
    let along = Vec2::from_angle(deg.to_radians());
    (along * r, Vec2::new(-along.y, along.x))
}

#[test]
fn extend_a_line_and_an_arc_that_touch_meet_at_the_touching_point() {
    // The line lies on the tangent at `t` and stops 50 before it; the arc of radius 50 starts 0.5 rad
    // past it. Both grow to `t`, whichever way the rounding of the tangency falls.
    for step in 0..36 {
        let deg = f64::from(step) * 10.0 + 0.5;
        let (t, u) = touching(50.0, deg);
        let (a0, a1) = (touching(50.0, deg + 0.5_f64.to_degrees()).0, touching(50.0, deg + 1.5_f64.to_degrees()).0);
        let (p, q) = (t - u * 100.0, t - u * 50.0);
        let mut s = new_sketch();
        let arc =
            ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[a0.x,a0.y],"end":[a1.x,a1.y],"connect":false}))["curves"])[0]
                .clone();
        let line = ids(&run(&mut s, "sketch.line", json!({"points":[[p.x,p.y],[q.x,q.y]],"connect":false,"infer":false}))["curves"])[0].clone();

        run(&mut s, "sketch.extend", json!({"curves": [line, arc], "at": [[q.x,q.y],[a0.x,a0.y]]}));

        let sk = sketch(&s);
        assert!(point_at(&sk, &format!("{line}.end")).dist(t) < 1e-5, "{deg}: the line reaches the touching point");
        assert!(point_at(&sk, &format!("{arc}.start")).dist(t) < 1e-5, "{deg}: the arc reaches it");
        assert_eq!(coincident_count(&sk), 1, "{deg}: one Coincident joins them");
    }
}

#[test]
fn extend_two_arcs_that_touch_meet_at_the_touching_point() {
    // Circles of radius 50 about the origin and about 2t touch at `t`; each arc starts 0.5 rad past it.
    for step in 0..36 {
        let deg = f64::from(step) * 10.0 + 0.5;
        let t = touching(50.0, deg).0;
        let c2 = t * 2.0;
        let on = |c: Vec2, deg: f64, past: f64| c + touching(50.0, deg + past.to_degrees()).0;
        let (a0, a1) = (on(Vec2::ZERO, deg, 0.5), on(Vec2::ZERO, deg, 1.5));
        let (b0, b1) = (on(c2, deg + 180.0, 0.5), on(c2, deg + 180.0, 1.5));
        let mut s = new_sketch();
        let mut arc = |c: Vec2, a: Vec2, b: Vec2| {
            ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[c.x,c.y],"start":[a.x,a.y],"end":[b.x,b.y],"connect":false}))["curves"])[0]
                .clone()
        };
        let (one, two) = (arc(Vec2::ZERO, a0, a1), arc(c2, b0, b1));

        run(&mut s, "sketch.extend", json!({"curves": [one, two], "at": [[a0.x,a0.y],[b0.x,b0.y]]}));

        let sk = sketch(&s);
        assert!(point_at(&sk, &format!("{one}.start")).dist(t) < 1e-5, "{deg}: the first arc reaches the touching point");
        assert!(point_at(&sk, &format!("{two}.start")).dist(t) < 1e-5, "{deg}: the second arc reaches it");
    }
}

#[test]
fn extend_stops_a_line_at_a_circle_and_an_arc_at_a_line_it_touches() {
    // The exact crossings missed the touch at 8 of these 36 angles for the line, which ran 45 past
    // it, and at 8 for the arc, which grew on past the line.
    for step in 0..36 {
        let deg = f64::from(step) * 10.0 + 0.5;
        let (t, u) = touching(5.0, deg);
        let (p, q) = (t - u * 10.0, t - u * 5.0);
        let mut s = new_sketch();
        run(&mut s, "sketch.circle.center", json!({"center": [0,0], "radius": 5}));
        let line = ids(&run(&mut s, "sketch.line", json!({"points":[[p.x,p.y],[q.x,q.y]],"connect":false,"infer":false}))["curves"])[0].clone();
        run(&mut s, "sketch.extend", json!({"curve": line, "at": [q.x,q.y]}));
        assert!(point_at(&sketch(&s), &format!("{line}.end")).dist(t) < 1e-5, "{deg}: the line stops at the circle");

        let (a0, a1) = (touching(5.0, deg + 0.5_f64.to_degrees()).0, touching(5.0, deg + 1.5_f64.to_degrees()).0);
        let (p, q) = (t - u * 5.0, t + u * 5.0);
        let mut s = new_sketch();
        let arc =
            ids(&run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[a0.x,a0.y],"end":[a1.x,a1.y],"connect":false}))["curves"])[0]
                .clone();
        run(&mut s, "sketch.line", json!({"points":[[p.x,p.y],[q.x,q.y]],"connect":false,"infer":false}));
        run(&mut s, "sketch.extend", json!({"curve": arc, "at": [a0.x,a0.y]}));
        assert!(point_at(&sketch(&s), &format!("{arc}.start")).dist(t) < 1e-5, "{deg}: the arc stops at the line");
    }
}

/// Trim and Trim along a path name the pattern they release when they cut its source or one of its
/// copies, and none when they cut a curve beside it. A dry run names it and keeps it. Break leaves
/// a pattern of lines as it is and names none.
#[test]
fn cutting_a_curve_of_a_pattern_names_the_pattern_it_releases() {
    let drawn = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 10]], "ids": ["source"]}));
        let made = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["source"], "count": 3, "spacing": 20}));
        run(&mut s, "sketch.line", json!({"points": [[70, 0], [70, 10]], "ids": ["apart"]}));
        run(&mut s, "sketch.line", json!({"points": [[-5, 5], [75, 5]], "ids": ["across"]}));
        (s, made["pattern"].as_str().unwrap().to_string())
    };
    for (x, releases) in [(0.0, true), (20.0, true), (70.0, false)] {
        for command in ["sketch.trim", "sketch.trim.path", "sketch.break"] {
            let (mut s, id) = drawn();
            let sketch = s.active_sketch.unwrap();
            let sk = s.doc.sketch(sketch).unwrap();
            let curve = match x {
                0.0 => "source".to_string(),
                20.0 => sk.patterns[0].instances.iter().find(|i| i.index == [1, 0]).unwrap().curves[0].clone(),
                _ => "apart".to_string(),
            };
            let params = match command {
                "sketch.trim.path" => json!({"points": [[x - 2.0, 8], [x + 2.0, 8]]}),
                _ => json!({"curve": curve, "at": [x, 8]}),
            };
            let releases = releases && command != "sketch.break";
            let named = releases.then(|| json!([id]));
            if command == "sketch.trim.path" {
                let mut dry = params.clone();
                dry["dry_run"] = json!(true);
                let reply = run(&mut s, command, dry);
                assert_eq!(reply.get("released_patterns").cloned(), named, "dry run at {x}: {reply}");
                assert_eq!(s.doc.sketch(sketch).unwrap().patterns.len(), 1);
            }
            let reply = run(&mut s, command, params);
            assert_eq!(reply.get("released_patterns").cloned(), named, "{command} at {x}: {reply}");
            assert_eq!(s.doc.sketch(sketch).unwrap().patterns.is_empty(), releases, "{command} at {x}");
        }
    }
}

/// Break makes arcs of a circle, which releases the pattern the circle is in, and says so.
#[test]
fn breaking_a_circle_of_a_pattern_names_the_pattern_it_releases() {
    for x in [0, 20] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        let sketch = s.active_sketch.unwrap();
        let source = s.doc.sketch(sketch).unwrap().curves[0].id.clone();
        let made = run(&mut s, "sketch.pattern.rectangular", json!({"entities": [source], "count": 3, "spacing": 20}));
        run(&mut s, "sketch.line", json!({"points": [[-8, 2], [48, 2]]}));
        let curve = if x == 0 { json!(source) } else { made["curves"][0].clone() };
        let reply = run(&mut s, "sketch.break", json!({"curve": curve, "at": [x, 5]}));
        assert_eq!(reply["released_patterns"], json!([made["pattern"]]), "at {x}: {reply}");
        assert!(s.doc.sketch(sketch).unwrap().patterns.is_empty(), "at {x}");
    }
}

#[test]
fn fit_point_spline_connect_merges_shared_endpoints_and_closes_profile() {
    let strict_sketch = || {
        let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        s
    };

    // 1. Opt-in connect: true merges shared off-origin endpoints (origin p0 + 4 spline points = 5),
    //    shares endpoint indices, and closes 1 profile.
    let mut s = strict_sketch();
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[10, 0], [20, 8], [30, 0]], "connect": true}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[30, 0], [20, -8], [10, 0]], "connect": true}));
    let sk = sketch(&s);
    assert_eq!(sk.points.len(), 5, "shared endpoints must merge: {:?}", sk.points);
    let c0_pts = sk.curves[0].kind.point_ids();
    let c1_pts = sk.curves[1].kind.point_ids();
    assert_eq!(c0_pts[0], *c1_pts.last().unwrap(), "start/end must share point index");
    assert_eq!(*c0_pts.last().unwrap(), c1_pts[0], "end/start must share point index");
    assert_eq!(solidcraft_sketch::find_profiles(&sk).len(), 1, "merged splines must close a profile");

    // 2. Default (omitted connect) and connect: false leave endpoints unconnected (7 points, disjoint indices).
    for params in [
        (json!({"points": [[10, 0], [20, 8], [30, 0]]}), json!({"points": [[30, 0], [20, -8], [10, 0]]})),
        (json!({"points": [[10, 0], [20, 8], [30, 0]], "connect": false}), json!({"points": [[30, 0], [20, -8], [10, 0]], "connect": false})),
    ] {
        let mut s = strict_sketch();
        run(&mut s, "sketch.spline.fit_point", params.0);
        run(&mut s, "sketch.spline.fit_point", params.1);
        let sk = sketch(&s);
        assert_eq!(sk.points.len(), 7, "unconnected splines must keep separate endpoints: {:?}", sk.points);
        let c0_pts = sk.curves[0].kind.point_ids();
        let c1_pts = sk.curves[1].kind.point_ids();
        assert!(c0_pts.iter().all(|p| !c1_pts.contains(p)), "unconnected splines must not share point indices");
    }

    // 3. Origin-touching two-spline loop: protected p0 gets Coincident constraints while [20, 0]
    //    merges (6 sketch points total) and the loop still closes a profile.
    let mut s = strict_sketch();
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[0, 0], [10, 8], [20, 0]], "connect": true}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[20, 0], [10, -8], [0, 0]], "connect": true}));
    let sk = sketch(&s);
    assert_eq!(sk.points.len(), 6, "protected origin p0 stays separate while [20, 0] merges: {:?}", sk.points);
    assert_eq!(solidcraft_sketch::find_profiles(&sk).len(), 1, "origin-touching loop must close a profile");

    // 4. Non-boolean connect is refused under ParamCheck::Strict.
    assert!(s.execute("sketch.spline.fit_point", &json!({"points": [[0, 0], [5, 5]], "connect": "yes"})).is_err());
}

/// How long sketch `id`'s curves are together, in the evaluated model.
fn drawn_length(s: &Session, id: u64) -> f64 {
    let state = s.model.state();
    let sk = &state.sketch(id).unwrap().sketch;
    (0..sk.curves.len()).map(|i| sk.polyline(i).windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).sum()
}

/// Sketch B projects a curve of sketch A, and sketch C projects B's projection. A Break or Trim
/// of the curve in A leaves B and C showing all of what is left of it, not one piece.
#[test]
fn projections_of_a_cut_curve_take_in_every_piece() {
    let line = json!({"points": [[0, 0], [30, 0]], "ids": ["a"]});
    let circle = json!({"center": [0, 0], "radius": 10, "id": "a"});
    let cases = [
        ("break", "sketch.line", line.clone(), "sketch.break", json!({"curve": "a", "points": [[15, 0]]})),
        ("trim the middle", "sketch.line", line.clone(), "sketch.trim", json!({"curve": "a", "at": [15, 0]})),
        ("trim stroke crossing twice", "sketch.line", line.clone(), "sketch.trim.path", json!({"points": [[13, -6], [13, 6], [17, 6], [17, -6]]})),
        ("break a circle", "sketch.circle.center", circle, "sketch.break", json!({"curve": "a", "points": [[10, 0], [-10, 0]]})),
    ];
    for (name, draw, curve, command, args) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
        run(&mut s, draw, curve);
        if command != "sketch.break" {
            for (x, id) in [(10, "m"), (20, "n")] {
                run(&mut s, "sketch.line", json!({"points": [[x, -5], [x, 5]], "ids": [id]}));
            }
        }
        run(&mut s, "sketch.finish", json!({}));
        let b = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "B"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "A", "curve": "a"}]}));
        // Hidden, to tell that the links the cut adds are hidden with it.
        let link = s.doc.sketch(b).unwrap().links[0].id.clone();
        run(&mut s, "sketch.link_visibility", json!({"links": [link], "visible": false}));
        run(&mut s, "sketch.finish", json!({}));
        let c = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "C"}))["sketch"].as_u64().unwrap();
        let first = s.model.state().sketch(b).unwrap().sketch.curves[0].id.clone();
        run(&mut s, "sketch.project", json!({"refs": [{"sketch": "B", "curve": first}]}));
        run(&mut s, "sketch.finish", json!({}));
        let whole = drawn_length(&s, b);
        let profiles = s.model.state().sketch(b).unwrap().profiles.len();
        run(&mut s, "sketch.edit", json!({"sketch": "A"}));
        let before = s.doc.to_json();
        run(&mut s, command, args);
        let after = s.doc.to_json();
        // The new links go with the cut, in the one undo step.
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.to_json() == before, "{name}: one undo takes back the cut and its links");
        run(&mut s, "edit.redo", json!({}));
        assert!(s.doc.to_json() == after, "{name}: redo");
        run(&mut s, "sketch.finish", json!({}));
        let links = &s.doc.sketch(b).unwrap().links;
        assert!(links.len() > 1 && links.iter().all(|l| l.hidden), "{name}: {links:?}");
        // A trim takes out what lies between the two crossing lines; a break takes out nothing.
        let left = if command == "sketch.break" { whole } else { whole - 10.0 };
        for (which, id) in [("B", b), ("C", c)] {
            let now = drawn_length(&s, id);
            assert!((now - left).abs() < 0.1, "{name}: sketch {which} shows {now} of {left}");
        }
        assert_eq!(s.model.state().sketch(b).unwrap().profiles.len(), profiles, "{name}: B's profiles");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((drawn_length(&reopened, c) - left).abs() < 0.1, "{name}: reopened {}", drawn_length(&reopened, c));
    }
}

/// A dimension that Trim or Break takes away takes its parameter along, as Delete does: it stayed
/// in the parameter list, used by nothing, and kept its name from the next dimension.
#[test]
fn trim_and_break_drop_the_parameter_of_a_dimension_they_remove() {
    let names = |s: &Session| s.doc.params.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    let line = json!({"points": [[0, 0], [20, 0]], "infer": false});
    let crossing = json!({"points": [[10, -5], [10, 5]], "infer": false});
    let circle = json!({"center": [20, 0], "radius": 2});
    let arc = json!({"center": [0, 0], "start": [5, 0], "end": [0, 5]});
    let cases = [
        ("sketch.circle.center", circle.clone(), json!({"value": 4}), "sketch.trim", json!({"at": [22, 0]})),
        ("sketch.circle.center", circle, json!({"value": 4}), "sketch.trim.path", json!({"points": [[21, 0], [25, 0]]})),
        ("sketch.line", line, json!({"value": 20}), "sketch.trim", json!({"at": [15, 0]})),
        ("sketch.arc.center_point", arc, json!({"value": 8, "type": "arc_length"}), "sketch.break", json!({"points": [[3.6, 3.6]]})),
    ];
    for (draw, shape, dimension, command, mut params) in cases {
        let mut s = new_sketch();
        let curve = ids(&run(&mut s, draw, shape)["curves"])[0].clone();
        run(&mut s, "sketch.line", crossing.clone());
        let mut size = dimension;
        size["entities"] = json!([curve]);
        run(&mut s, "sketch.dimension", size);
        // A parameter the user made stays, used or not.
        run(&mut s, "parameters.add", json!({"name": "Mine", "expression": "7 mm"}));
        assert_eq!(names(&s), ["d1", "Mine"], "{command} of {draw}");
        let before = s.doc.to_json();
        if command != "sketch.trim.path" {
            params["curve"] = json!(curve);
        }
        run(&mut s, command, params);
        assert_eq!(names(&s), ["Mine"], "{command} of {draw}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before, "{command} of {draw}: Undo brings both back");
    }
}

/// A dimension that Trim leaves in place, or whose parameter another one uses, keeps its parameter.
#[test]
fn trim_keeps_the_parameters_that_are_still_used() {
    let mut s = new_sketch();
    let cut = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "infer": false}))["curves"])[0].clone();
    let other = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 30], [20, 30]], "infer": false}))["curves"])[0].clone();
    run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 5]], "infer": false}));
    run(&mut s, "sketch.dimension", json!({"entities": [cut], "value": "20"}));
    run(&mut s, "sketch.dimension", json!({"entities": [other], "value": "d1"}));
    run(&mut s, "sketch.trim", json!({"curve": cut, "at": [15, 0]}));
    let names: Vec<_> = s.doc.params.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["d1", "d2"]);
}

/// A parameter that a saved section or a part's quantity uses stays when Trim takes its dimension.
#[test]
fn trim_keeps_a_parameter_used_outside_the_sketches() {
    let section = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(s, "construct.plane.offset", json!({"base": "XY", "offset": 1, "name": "Datum"}));
        run(s, "inspect.section", json!({"plane": "Datum", "offset": "d1 / 10", "follow": true, "save": "Cut"}));
    };
    let quantity = |s: &mut Session| {
        run(s, "component.create", json!({"name": "Lid", "activate": false, "bom_quantity": "d1 / 1 mm"}));
    };
    let uses: [&dyn Fn(&mut Session); 2] = [&section, &quantity];
    for (k, make) in uses.iter().enumerate() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Layout"}));
        let cut = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "infer": false}))["curves"])[0].clone();
        run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 5]], "infer": false}));
        run(&mut s, "sketch.dimension", json!({"entities": [cut], "value": "20"}));
        run(&mut s, "sketch.finish", json!({}));
        make(&mut s);
        run(&mut s, "sketch.edit", json!({"sketch": "Layout"}));
        run(&mut s, "sketch.trim", json!({"curve": cut, "at": [15, 0]}));
        assert!(s.doc.params.iter().any(|p| p.name == "d1"), "use {k}: {:?}", s.doc.params);
    }
}

/// The same for a line of a 3D sketch.
#[test]
fn trimming_a_3d_line_away_drops_the_parameter_of_its_length() {
    let mut s = Session::default();
    run(&mut s, "sketch.create3d", json!({}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [20, 0, 0]]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["w1"], "value": "20"}));
    assert_eq!(s.doc.params.len(), 1);
    run(&mut s, "sketch.trim", json!({"curve": "w1", "at": [10, 0]}));
    assert!(s.doc.params.is_empty(), "{:?}", s.doc.params);
}
