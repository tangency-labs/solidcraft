//! The `intersect.surface_drop_lib_p3` rows the clamped-sliver drop fix moves, replayed
//! against main's values.
//!
//! The fix leaves out a first or last span of a dropped UV curve that clamping into the
//! domain collapses to a point (a *clamped sliver*: its polygon leaves the domain, its
//! clamped polygon is within the drop's UV tolerance and the curve piece it covers is
//! within the drop's 3D tolerance), and stretches the neighbouring span over the sliver's
//! range. Main's trim kept such a span as an out-and-back fold. For each moved row the
//! test takes main's `rec` values ([`MAIN_GEN0812`] and the rest, from a run of main's
//! drop tracer) and this branch's (run here), and checks:
//!
//! 1. main's values encode to main's committed golden line ([`MAIN_LINES`], copied from
//!    main's `intersect.surface_drop_lib_p3.jsonl`), and this branch's to the committed
//!    line;
//! 2. the two differ only in the record's control polygon and knots of a failed trace;
//! 3. that polygon is main's with exactly one end span removed: every other control point
//!    and knot is main's bit for bit, the inner control point next to the new end included
//!    (the stretched span keeps its polygon), and the new end point is main's junction
//!    point;
//! 4. the removed span of main's curve folds back on itself (it is not monotone in a
//!    coordinate), and every control point of the new curve lies in the domain.
//!
//! So each committed row is main's with the fold removed and nothing else changed beyond
//! the reported deviations, which stay within the drop's tolerance. The
//! `blend.fillet_executive_p3` rows the fix moves (mass properties) are classified in
//! `drop_clamped_sliver_moved_mass_rows.rs`. Both [`KEPT`] rows retain every span.
//! gen0649 keeps every bit. gen1306 records a failed trace instead of a folded curve.
//!
//! `gen0119` left the moved rows with tangency-labs/solidcraft#22201: the drop's end span now
//! starts with the curve's speed ahead of the knot, so the rule leaves out no span on gen0119,
//! and its row is back within the goldens' comparator of the line from before the rule. It
//! was the ledger's only row whose dropped curve (not a failed trace's polygon) lost its tail
//! span, so the ledger no longer has an end-to-end witness of a tail span being removed on a
//! successful drop; that witness proved the rule only against main from before it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_cmp
)] // test

use goldens::case::repo_root;
use goldens::golden_format1;
use goldens::{CaseContext, Output};

include!("drop_clamped_sliver_moved_rows/main_values.rs");

const UNIT: &str = "intersect.surface_drop_lib_p3";
/// The seeds the goldens run with (`--seeds` default).
const SEEDS: usize = 16;

/// Main's committed golden lines of the moved rows.
const MAIN_LINES: [&str; 1] = [
    r#"{"case":"gen0812","deferred":null,"error":null,"ints":{},"topology":null,"values":{"rec":{"blocks":[[4180.699273288129,4190.577912346329,209689.88911730016]],"n":94}}}"#,
];

/// Traces that must keep every span, as (case, main's values): gen1306, which an earlier,
/// sampled version of the stretch test moved and the certified test does not; and
/// gen0649, whose trace leaves its lead sliver out and then ends with a failure status,
/// so the left-out span is added back before the failure is handled (`p3.rs`; without
/// the add-back the failed trace's record lost the lead span: 60 values, not main's 74).
const KEPT: [(&str, &[f64]); 2] = [("gen0649", &MAIN_GEN0649), ("gen1306", &MAIN_GEN1306)];

/// Main's committed golden lines of the [`KEPT`] rows.
const KEPT_LINES: [&str; 2] = [
    r#"{"case":"gen0649","deferred":null,"error":null,"ints":{},"topology":null,"values":{"rec":{"blocks":[[1088.890588438216,1088.890588438216,6455.066806365119]],"n":74}}}"#,
    r#"{"case":"gen1306","deferred":null,"error":null,"ints":{},"topology":null,"values":{"rec":{"blocks":[["-inf","inf","-inf"]],"n":166}}}"#,
];

/// Which end span of the moved curve was removed.
#[derive(Clone, Copy, Debug)]
enum End {
    Lead,
}

/// Where the moved curve is.
#[derive(Clone, Copy, Debug)]
enum Place {
    /// The record's control polygon and knots of a failed trace.
    Polygon,
}

/// The moved rows: case, main's values, the curve that moved, the span removed.
const MOVED: [(&str, &[f64], Place, End); 1] =
    [("gen0812", &MAIN_GEN0812, Place::Polygon, End::Lead)];

struct Reader<'a> {
    a: &'a [f64],
    i: usize,
}

impl Reader<'_> {
    fn one(&mut self) -> f64 {
        self.i += 1;
        self.a[self.i - 1]
    }
    fn many(&mut self, n: usize) -> Vec<f64> {
        self.i += n;
        self.a[self.i - n..self.i].to_vec()
    }
    fn count(&mut self) -> usize {
        let n = self.one();
        assert!(n >= 0.0 && n.fract() == 0.0, "count {n}");
        n as usize
    }
}

/// A Bezier-spline B-spline curve as the runner writes it.
#[derive(Clone, Debug, PartialEq)]
struct Curve {
    degree: f64,
    points: Vec<Vec<f64>>,
    knots: Vec<f64>,
    mults: Vec<f64>,
    interval: Vec<f64>,
}

fn curve(r: &mut Reader) -> Curve {
    let degree = r.one();
    let n = r.count();
    let points = (0..n).map(|_| r.many(4)).collect();
    let nk = r.count();
    let knots = r.many(nk);
    let mults = r.many(nk);
    let interval = r.many(2);
    Curve {
        degree,
        points,
        knots,
        mults,
        interval,
    }
}

fn curves(r: &mut Reader) -> Vec<Curve> {
    let n = r.count();
    (0..n).map(|_| curve(r)).collect()
}

/// The record of a drop (the runner's `put_record`), split into the parts the test reads.
#[derive(Clone, Debug, PartialEq)]
struct Record {
    /// Status, call, path, context, domain, interval and tolerance.
    head: Vec<f64>,
    /// The largest drop-to-surface argument, and the deviation.
    deviations: [f64; 2],
    /// The flags, with the largest drop-to-surface distance (`[5]`).
    flags: Vec<f64>,
    /// Singularities, poles, pole normals and solutions.
    rest: Vec<f64>,
    polygon: Vec<Vec<f64>>,
    knots: Vec<f64>,
    curves: Vec<Curve>,
}

impl Record {
    fn domain(&self) -> [f64; 4] {
        [self.head[4], self.head[5], self.head[6], self.head[7]]
    }
}

fn record(r: &mut Reader) -> Record {
    let head = r.many(11);
    let deviations = [r.one(), r.one()];
    let flags = r.many(9);
    let mut rest = r.many(2);
    for width in [3, 3, 2] {
        let n = r.count();
        rest.push(n as f64);
        rest.extend(r.many(width * n));
    }
    let n = r.count();
    let polygon = (0..n).map(|_| r.many(3)).collect();
    let n = r.count();
    let knots = r.many(n);
    let curves = curves(r);
    Record {
        head,
        deviations,
        flags,
        rest,
        polygon,
        knots,
        curves,
    }
}

/// A drop's `rec` values: status, the reported distances, the curves and the record.
#[derive(Clone, Debug, PartialEq)]
struct Drop {
    status: f64,
    distances: [f64; 2],
    curves: Vec<Curve>,
    record: Record,
}

fn decode(a: &[f64]) -> Drop {
    let mut r = Reader { a, i: 0 };
    let status = r.one();
    let (distances, curves) = if status == 0.0 {
        ([r.one(), r.one()], curves(&mut r))
    } else {
        r.many(3);
        ([0.0; 2], Vec::new())
    };
    let record = record(&mut r);
    assert_eq!(r.i, a.len(), "trailing values");
    Drop {
        status,
        distances,
        curves,
        record,
    }
}

fn in_domain(p: &[f64], d: [f64; 4]) -> bool {
    d[0] <= p[0] && p[0] <= d[2] && d[1] <= p[1] && p[1] <= d[3]
}

/// Whether the points are monotone (non-decreasing or non-increasing) in coordinate `c`.
fn monotone(points: &[Vec<f64>], c: usize) -> bool {
    let up = points.windows(2).all(|w| w[0][c] <= w[1][c]);
    let down = points.windows(2).all(|w| w[0][c] >= w[1][c]);
    up || down
}

/// Checks that `new` is `old` with its `end` span removed (module docs, 3 and 4), on the
/// polygon and distinct knots of a Bezier spline.
fn one_span_removed(
    old: &[Vec<f64>],
    old_knots: &[f64],
    new: &[Vec<f64>],
    new_knots: &[f64],
    end: End,
    domain: [f64; 4],
) {
    let spans = old_knots.len() - 1;
    assert_eq!(
        old.len(),
        3 * spans + 1,
        "main's polygon is a Bezier spline"
    );
    let removed = match end {
        End::Lead => {
            if spans == 1 {
                assert!(new.is_empty() && new_knots.is_empty(), "{new:?}");
            } else {
                assert_eq!(new_knots[0], old_knots[0]);
                assert_eq!(new_knots[1..], old_knots[2..]);
                assert_eq!(new.len(), old.len() - 3);
                assert_eq!(new[0], old[3], "the new start is main's junction point");
                assert_eq!(new[1..], old[4..], "the stretched span keeps its polygon");
            }
            &old[..4]
        }
    };
    assert!(
        !monotone(removed, 0) || !monotone(removed, 1),
        "the removed span folds back: {removed:?}"
    );
    for p in new {
        assert!(in_domain(p, domain), "{p:?} outside {domain:?}");
    }
}

fn this_branch(case: &str) -> Output {
    run_case(case).1
}

fn run_case(case: &str) -> (serde_json::Value, Output) {
    let ctx = CaseContext {
        root: repo_root(),
        seeds: SEEDS,
    };
    let runner = goldens::registry()
        .into_iter()
        .find(|u| u.id() == UNIT)
        .unwrap();
    let c = runner
        .cases(&ctx)
        .unwrap()
        .into_iter()
        .find(|c| c.name == case)
        .unwrap_or_else(|| panic!("no case {case}"));
    let out = runner.run_rust(&c).unwrap();
    (c.inputs, out)
}

/// 1: main's values are main's lines, as the goldens compare them, and this branch's run
/// moved each row.
#[test]
fn main_values_are_mains_lines() {
    for ((case, main, _, _), line) in MOVED.iter().zip(MAIN_LINES) {
        let want: serde_json::Value = serde_json::from_str(line).unwrap();
        let got = golden_format1::encode(case, &Output::new().values("rec", main.to_vec()));
        assert_eq!(
            golden_format1::diff(&want, &got, &[]),
            None,
            "{case}: main's values are not main's line"
        );
        let out = this_branch(case);
        assert!(
            golden_format1::diff(&want, &golden_format1::encode(case, &out), &[]).is_some(),
            "{case}: the row did not move"
        );
    }
}

/// 2 to 4: each moved row is main's with one folded end span removed.
#[test]
fn each_moved_row_is_mains_without_a_folded_end_span() {
    for (case, main, place, end) in MOVED {
        let old = decode(main);
        let out = this_branch(case);
        let new = decode(&out.values["rec"]);
        let domain = old.record.domain();
        let mut expect = old.clone();
        match place {
            Place::Polygon => {
                assert_ne!(old.record.head[0], 0.0, "{case}: a failed trace's record");
                one_span_removed(
                    &old.record.polygon,
                    &old.record.knots,
                    &new.record.polygon,
                    &new.record.knots,
                    end,
                    domain,
                );
                expect.record.polygon = new.record.polygon.clone();
                expect.record.knots = new.record.knots.clone();
            }
        }
        assert_eq!(new, expect, "{case}: something else moved");
    }
}

/// gen1306 must still keep all three spans. The third cannot be returned as a curve.
/// Main clipped [K, K - (a, 0), K + (-b, d), K] to [K, K, K + (0, d), K] at the
/// lower corner K. This has zero initial velocity and retraces 3 d t² (1 - t).
fn check_refused_fold(input: &serde_json::Value, main: &[f64], ours: &[f64]) {
    let old = decode(main);
    assert_eq!(old.status, 0.);
    assert_eq!(old.curves, old.record.curves);
    let [c] = old.curves.as_slice() else {
        panic!("expected one curve");
    };
    assert_eq!(c.degree, 3.);
    assert_eq!(c.mults, [4., 3., 3., 4.]);
    let [u, v, _, _] = old.record.domain();
    assert_eq!(c.points.len(), 10);
    assert_eq!(&c.points[6][..2], &[u, v]);
    assert_eq!(c.points[6], c.points[7]);
    assert_eq!(c.points[6], c.points[9]);
    assert_eq!(c.points[8][0], u);
    assert!(c.points[8][1] > v);

    let err = f64::from(solidcore::error::SM_ERR);
    assert_eq!(ours[..4], [err, 0., 0., 0.]);
    let new = decode(ours);
    let mut expected = old.record;
    expected.head[0] = err;
    expected.head[2] = 0.; // the flush never finished
    expected.deviations = [0.; 2];
    expected.curves.clear();
    expected.knots.clone_from(&c.knots);
    expected.polygon = c.points.iter().map(|p| p[..3].to_vec()).collect();

    // Derive the three unclipped U handles from the input polyline. U has unit
    // scale. At a domain side the walk carries the arriving velocity into the
    // next span, with that span's own knot interval. The last handle uses the
    // last segment's velocity. A negative U derivative at u_min leaves the box.
    let curve = &input["curve"];
    let plane = &input["surface"];
    assert_eq!(curve["p"], 1);
    assert_eq!(plane["kind"], "plane");
    assert_eq!(plane["scale"][0], 1.);
    let x: [f64; 3] = serde_json::from_value(plane["x"].clone()).unwrap();
    let pts: [[f64; 4]; 4] = serde_json::from_value(curve["cpts"].clone()).unwrap();
    let du = |i: usize| {
        (0..3)
            .map(|j| x[j] * (pts[i + 1][j] - pts[i][j]))
            .sum::<f64>()
    };
    let ratio = (c.knots[3] - c.knots[2]) / (c.knots[2] - c.knots[1]);
    let p = &new.record.polygon;
    assert_eq!(p.len(), c.points.len());
    assert!(p[5][0] > u && p[7][0] < u && p[8][0] < u);
    for (i, dx) in [(5, -du(1)), (7, du(1) * ratio), (8, -du(2))] {
        assert_eq!(c.points[i][0], u);
        // The independent projection and the walk round at different stages.
        // Allow one last bit at the knot, only in these three restored coordinates.
        assert!(p[i][0].to_bits().abs_diff((u + dx / 3.).to_bits()) <= 1);
        expected.polygon[i][0] = p[i][0];
    }
    assert_eq!(new.record, expected, "another part of the trace changed");
}

/// gen0649 checks the lead span added back before handling a failed trace.
/// gen1306 keeps its tail span even when the final boundary repair fails.
#[test]
fn kept_rows_retain_every_span() {
    for ((case, main), line) in KEPT.iter().zip(KEPT_LINES) {
        let want: serde_json::Value = serde_json::from_str(line).unwrap();
        let mains = Output::new().values("rec", main.to_vec());
        assert_eq!(
            golden_format1::diff(&want, &golden_format1::encode(case, &mains), &[]),
            None,
            "{case}: main's values are not main's line"
        );
        let (input, out) = run_case(case);
        let ours = &out.values["rec"];
        if *case == "gen1306" {
            check_refused_fold(&input, main, ours);
            continue;
        }
        assert_eq!(ours.len(), main.len(), "{case}: a span was lost");
        for (i, (a, b)) in ours.iter().zip(main.iter()).enumerate() {
            assert!(a.to_bits() == b.to_bits(), "{case}[{i}]: {a} != {b}");
        }
    }
}

/// Prints this tree's `rec` values of every row here in `main_values.rs`'s form. Main's
/// values were made by this test on main (this file and `drop_clamped_sliver_moved_rows/`
/// copied into a checkout of main, at this branch's merge base):
/// `cargo test --profile goldens -p goldens --test drop_clamped_sliver_moved_rows --
/// --ignored --nocapture print_rec_values`.
#[test]
#[ignore = "prints the values main_values.rs holds; run on main to regenerate them"]
#[allow(clippy::print_stdout)] // its output is the file
fn print_rec_values() {
    for case in ["gen0649", "gen0812", "gen1306"] {
        let rec = &this_branch(case).values["rec"];
        let body: Vec<String> = rec.iter().map(|x| format!("{x:?}")).collect();
        println!(
            "static MAIN_{}: [f64; {}] = [{}];",
            case.to_uppercase(),
            rec.len(),
            body.join(", ")
        );
    }
}
