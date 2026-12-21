//! The golden rows the point merge's edge-end cover moved (tangency-labs/solidcraft#21340).
//!
//! `PointClassification::merge_into_brep` now grows the merged vertex's tolerance to twice
//! the farthest end of its edges at it, when every such end lies inside the merged
//! neighbourhood (a ball of the merged zone tolerance). Per end the bound is the evaluated
//! end point's distance `d` plus `√3` times the curve's bound on its evaluation's error `E`
//! (`Curve::point_error_bound`), each step rounded up by 4 ulps. Before, the vertex was
//! sized by the merged points' zone neighbourhood only, and an edge end could lie farther
//! than half its tolerance (`AssertValid`'s test of an edge end against its vertex,
//! `docs/validity-and-tolerances.md`).
//!
//! Each test replays the moved rows and holds them to main's rows, which are kept verbatim
//! in `merged_vertex_rows_base.jsonl` (the units' expected lines at this change's base):
//! 1. Vertex tolerance rows (`boolean.topology_intersector_p3`, `topology.brep_p9`): each
//!    moved value is a vertex tolerance `old -> new`. On the bodies the operation leaves,
//!    every vertex holding `new` has its ends within `new / 2`, and one of them (the vertex
//!    the merge sized; the others are its mates in the other body, which take the larger
//!    tolerance of the pair) has its farthest end `d` beyond `old / 2`, so the old value
//!    failed the end test, and `new` is at most twice the end's certified bound `d + √3·E`
//!    plus 16 ulps (the sizing's four roundings up by 4 ulps each). Then the row is
//!    rebuilt with every entry holding a `new` replaced by its `old` and encoded as the
//!    golden encodes it: it must equal main's row exactly (every block's sum, absolute sum
//!    and weighted sum), so no other entry moved and the `old` values are main's. Three
//!    rows ([`NOT_REBUILT`]) are not rebuilt: other values of theirs differ from main's too.
//!
//! 2. Pole rows ([`POLE_ROWS`]): since tangency-labs/solidcraft#30436 a vertex merged on a
//!    surface pole stays on the pole, and its tolerance is the neighbourhood around the
//!    pole, `max(zv, zs + gap)`, not the end cover of rows 1
//!    (`pole_rows_keep_the_vertex_on_its_pole`).
//!
//! The `topology.face_p1` `MoveSeam` rows this change once moved no longer split a seam
//! (tangency-labs/solidcraft#21381) and do not move.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::Value;
use solidcore::topology::Brep;
use solidcore::Kernel;

use crate::case::regression_case;
use crate::output::Output;

/// Main's expected lines for the moved cases (`(unit) (json line)` per line).
const BASE: &str = include_str!("merged_vertex_rows_base.jsonl");

/// A vertex tolerance row: (unit, case, [(old, new)]).
type ToleranceRow = (&'static str, &'static str, &'static [(f64, f64)]);

/// The vertex tolerance moves: (unit, case, [(old, new)]), each `new` the value the row
/// now records, `old` main's.
const TOLERANCE_ROWS: [ToleranceRow; 6] = [
    (
        "boolean.topology_intersector_p3",
        "gen0012",
        &[
            (6.404311934977263, 12.803875079777878),
            (7.142616126087225, 14.280483461997921),
        ],
    ),
    (
        "boolean.topology_intersector_p3",
        "gen0017",
        &[
            (6.4043119349772235, 12.803875079777916),
            (7.071073311865475, 14.14212662373102),
        ],
    ),
    (
        "boolean.topology_intersector_p3",
        "gen0165",
        &[
            (5.000055, 10.000090000000071),
            (5.000055, 10.00009000000009),
        ],
    ),
    (
        "boolean.topology_intersector_p3",
        "gen0207",
        &[(5.0000050499999995, 9.99999010000054)],
    ),
    (
        "boolean.topology_intersector_p3",
        "gen0243",
        &[
            (2.93969447868463, 5.879368957369961),
            (6.793148519900026, 13.586277039800766),
        ],
    ),
    (
        "topology.brep_p9",
        "point_merge_7_new_center",
        &[(0.6090170443749475, 1.0180340887499457)],
    ),
];

/// The rows whose merged vertices lie on a surface pole (tangency-labs/solidcraft#31075):
/// (unit, case, [`old`]), each `old` main's midpoint-merged tolerance.
const POLE_ROWS: [(&str, &str, &[f64]); 2] = [
    (
        "boolean.topology_intersector_p3",
        "gen0115",
        &[2.523574537176181, 3.5143882263587067],
    ),
    (
        "boolean.topology_intersector_p3",
        "gen0187",
        &[5.0009999999999994],
    ),
];

/// The zone tolerances `boolean.topology_intersector_p3`'s generator gives a case (its `tol`).
const GENERATED_TOLS: [f64; 5] = [1e-7, 1e-6, 1e-5, 1e-4, 1e-3];

/// The `boolean.topology_intersector_p3` rows whose other values also differ from main's
/// row (main's was run on main's code, before the old-main replay was retired): their moved
/// tolerances are certified as sized, but the row is not rebuilt to main's.
const NOT_REBUILT: [&str; 3] = ["gen0012", "gen0017", "gen0165"];

/// One edge end: (vertex index, vertex tolerance, the evaluated end's distance to the
/// vertex `d`, the certified bound `d + √3·E`, `None` without an error bound).
type End = (u32, f64, f64, Option<f64>);

/// A body the runner observed: its edge ends.
struct Body {
    ends: Vec<End>,
}

/// Every edge end of `b` (see [`End`]).
fn body(b: &Brep) -> Body {
    let k = Kernel::default();
    let mut ends = Vec::new();
    let edges = solidcore::topology::brep::p1::edges(b, None).unwrap();
    for e in edges {
        let rec = b.edge(e).unwrap();
        let Some(c) = rec.curve.as_ref() else {
            continue;
        };
        let (s, t) = solidcore::topology::edge::start_end_vertices(b, e).unwrap();
        let iv = solidcore::topology::edge::interval(b, e).unwrap();
        for (v, at) in [(s, iv.min()), (t, iv.max())] {
            let Some(v) = v else { continue };
            let vr = b.vertex(v).unwrap();
            let d = c.evaluate_point(&k, at).unwrap().distance(vr.point);
            let bound = c.point_error_bound(at).map(|err| d + 3.0_f64.sqrt() * err);
            ends.push((v.index(), vr.tolerance, d, bound));
        }
    }
    Body { ends }
}

/// Runs `case` of `unit`: its output and each body the runner observes.
fn run(unit: &str, case: &str) -> (Output, Vec<Body>) {
    let u = crate::registry()
        .into_iter()
        .find(|u| u.id() == unit)
        .unwrap_or_else(|| panic!("no unit {unit}"));
    let c = regression_case(u.as_ref(), case);
    let bodies: Rc<RefCell<Vec<Body>>> = Rc::default();
    let into = Rc::clone(&bodies);
    let out = crate::trim_hook::with_hook(
        Box::new(move |b: &mut Brep| into.borrow_mut().push(body(b))),
        || u.run_rust(&c),
    )
    .unwrap_or_else(|e| panic!("{case}: {e:?}"));
    assert!(
        out.error.is_none() && out.deferred.is_none(),
        "{case}: {:?} {:?}",
        out.error,
        out.deferred
    );
    (out, bodies.take())
}

/// Main's row for `case` of `unit`.
fn base_row(unit: &str, case: &str) -> Value {
    let mut found = None;
    for line in BASE.lines() {
        let (u, json) = line.split_once(' ').unwrap();
        let row: Value = serde_json::from_str(json).unwrap();
        if u == unit && row["case"] == case {
            assert!(found.is_none(), "{unit} {case}: two base rows");
            found = Some(row);
        }
    }
    found.unwrap_or_else(|| panic!("{unit} {case}: no base row"))
}

/// Asserts that `out` with each value `edit` changes encodes to main's row for `case`.
fn assert_rebuilds_base(
    unit: &str,
    case: &str,
    out: &Output,
    edit: impl Fn(&str, usize, f64) -> f64,
) {
    let mut old = out.clone();
    for (key, xs) in &mut old.values {
        for (i, x) in xs.iter_mut().enumerate() {
            *x = edit(key, i, *x);
        }
    }
    let now = crate::golden_format1::encode(case, out);
    let base = base_row(unit, case);
    assert_ne!(now, base, "{unit} {case}: the row did not move");
    assert_eq!(
        crate::golden_format1::encode(case, &old),
        base,
        "{unit} {case}: the row with the moved values put back is not main's"
    );
}

/// #21340's regression test: every edge end of each body the moved vertex tolerance rows
/// leave lies within half its vertex's tolerance (`AssertValid`'s test of an edge end). On
/// main the merge sized those vertices from the merged points alone, and an end at each
/// sized vertex lay past half its tolerance.
#[test]
fn issue_21340_merged_vertices_cover_their_edge_ends() {
    let rows = TOLERANCE_ROWS.iter().map(|(u, c, _)| (*u, *c));
    for (unit, case) in rows.chain(POLE_ROWS.iter().map(|(u, c, _)| (*u, *c))) {
        let (_, bodies) = run(unit, case);
        assert!(!bodies.is_empty(), "{case}: no body observed");
        for body in &bodies {
            for (v, tol, d, _) in &body.ends {
                assert!(
                    *d <= 0.5 * tol,
                    "{case}: an end {d} from v{v}, tolerance {tol}"
                );
            }
        }
    }
}

/// For each move `(old, new)` of a row's `bodies`: every vertex whose tolerance `is` `new`
/// covers its ends within half of it, and at least one (the vertex the merge sized; the others
/// are its mates in the other body, which take the larger tolerance of the pair, the mates'
/// own rule, unchanged here) has an end past `old / 2` and a tolerance at most twice its
/// farthest end's certified bound plus 16 ulps.
fn assert_sized(case: &str, bodies: &[Body], moves: &[(f64, f64)], is: impl Fn(f64, f64) -> bool) {
    let slack = 1.0 + 16.0 * f64::EPSILON;
    assert!(!bodies.is_empty(), "{case}: no body observed");
    for &(old, new) in moves {
        let mut sized = 0;
        for body in bodies {
            let mut vertices: Vec<(u32, f64)> = body
                .ends
                .iter()
                .filter(|(_, tol, _, _)| is(*tol, new))
                .map(|(v, tol, ..)| (*v, *tol))
                .collect();
            vertices.sort_unstable_by_key(|x| x.0);
            vertices.dedup_by_key(|x| x.0);
            for (v, tol) in vertices {
                let at: Vec<&End> = body.ends.iter().filter(|(w, ..)| *w == v).collect();
                let d = at.iter().map(|e| e.2).fold(0.0_f64, f64::max);
                let bound = at
                    .iter()
                    .map(|e| e.3.unwrap_or(e.2))
                    .fold(0.0_f64, f64::max);
                assert!(d <= 0.5 * tol, "{case} v{v}: {d} not covered by {tol}");
                if d > 0.5 * old && tol <= 2.0 * bound * slack {
                    sized += 1;
                }
            }
        }
        assert!(
            sized > 0,
            "{case}: no vertex sized to {new} by an end past {old} / 2"
        );
    }
}

/// Rows 1: each moved tolerance is forced (the old one failed the end test), covers its
/// vertex's farthest end, and is at most twice that end's certified bound plus 16 ulps; and
/// the row with each new tolerance put back to its old one is main's row, except for the
/// rows of [`NOT_REBUILT`].
#[test]
fn moved_vertex_tolerances_are_twice_the_certified_farthest_end() {
    for (unit, case, moves) in TOLERANCE_ROWS {
        let (out, bodies) = run(unit, case);
        assert_sized(case, &bodies, moves, |tol, new| {
            tol.to_bits() == new.to_bits()
        });
        if NOT_REBUILT.contains(&case) {
            continue;
        }
        assert_rebuilds_base(unit, case, &out, |_, _, x| {
            moves
                .iter()
                .find(|(_, new)| new.to_bits() == x.to_bits())
                .map_or(x, |&(old, _)| old)
        });
    }
}

/// Rows 2 (tangency-labs/solidcraft#30436, #31075): a merged vertex on a surface pole stays on
/// the pole. Main's `merge_vertex_neighborhood` put the vertex between the two points, `gap`
/// apart, the vertex's with zone tolerance `zv` and the source point's with `zs`, so main's
/// tolerance is `old = (zs + gap + zv) / 2`. On the pole the centre stays at the vertex, and
/// the ball that holds the source point's neighbourhood has radius `zs + gap = 2·old − zv`
/// (`intersect::point_class`'s pole branch). `zv` is one of the generator's tolerances
/// ([`GENERATED_TOLS`]), so each such vertex holds `2·old − zv` for one of them to 16 ulps, its
/// edge ends lie on it (within their certified error), and the row with each such tolerance
/// put back to `old` is main's row.
#[test]
fn pole_rows_keep_the_vertex_on_its_pole() {
    let near = |x: f64, y: f64| (x - y).abs() <= 16.0 * f64::EPSILON * y;
    for (unit, case, olds) in POLE_ROWS {
        let (out, bodies) = run(unit, case);
        assert!(!bodies.is_empty(), "{case}: no body observed");
        let mut moved: Vec<(f64, f64)> = Vec::new();
        for &old in olds {
            let mut seen = 0;
            for body in &bodies {
                for &(v, tol, d, bound) in &body.ends {
                    if !GENERATED_TOLS.iter().any(|zv| near(tol, 2.0 * old - zv)) {
                        continue;
                    }
                    seen += 1;
                    assert!(
                        d <= bound.unwrap_or(0.0),
                        "{case} v{v}: an end {d} off the pole vertex"
                    );
                    if !moved.iter().any(|m| m.1.to_bits() == tol.to_bits()) {
                        moved.push((old, tol));
                    }
                }
            }
            assert!(
                seen > 0,
                "{case}: no pole vertex with tolerance 2·{old} − zv"
            );
        }
        assert_rebuilds_base(unit, case, &out, |_, _, x| {
            moved
                .iter()
                .find(|(_, new)| new.to_bits() == x.to_bits())
                .map_or(x, |&(old, _)| old)
        });
    }
}
