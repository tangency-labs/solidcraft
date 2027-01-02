//! `sketch.trim.path` dry runs (#27954): the Trim drag asks for one every few pixels, and it
//! now edits a copy of the sketch alone instead of a scratch session holding a copy of the whole
//! design. The reply stays the one the scratch session gave, bit for bit: the old command is kept
//! below as the reference.

use std::sync::Arc;

use serde_json::{Value, json};

use super::super::sketch::{design_copies, edit, solve_counts};
use super::super::sketch_project::refresh_count;
use super::{MAX_PATH_TRIMS, detach_linked, next_crossing, release_trim_offsets, remove_piece, trim_path_counts, trim_path_reply};
use crate::Result;
use crate::Session;
use crate::params::{bad, bool_, vec2_list};
use crate::schema::sketch_modify::{MAX_PATH_POINTS, TrimOutcome, TrimPathResult};

/// `trim_path_reply` before #27954: a dry run trims on a scratch session, whose edit copies the
/// design and prunes its model parameters. Counted as the command counts it. The one change since:
/// it prunes after the edit, as the command now does; inside it, a removed dimension's parameter
/// still counted as used and stayed.
fn old_trim_path_reply(s: &mut Session, p: &Value) -> Result<TrimPathResult> {
    let cmd = "sketch.trim.path";
    let path = vec2_list(cmd, p, "points", MAX_PATH_POINTS)?;
    if path.len() < 2 {
        return Err(bad(cmd, "`points` needs at least two positions"));
    }
    if bool_(p, "dry_run").unwrap_or(false) {
        trim_path_counts::scratch();
        let mut t = s.scratch();
        let mut q = p.clone();
        if let Some(o) = q.as_object_mut() {
            o.remove("dry_run");
        }
        let mut out = old_trim_path_reply(&mut t, &q)?;
        out.dry_run = Some(true);
        return Ok(out);
    }
    let model_edit = !s.sheet_sketching();
    let mut patterns = Vec::new();
    let live_driven = super::super::sketch::measured_now(s);
    let ((trimmed, removed, skipped), info) = edit(s, p, cmd, false, |sk, doc| {
        patterns.clone_from(&sk.patterns);
        let mut trimmed: Vec<TrimOutcome> = Vec::new();
        let mut removed: Vec<Vec<[f64; 2]>> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        let mut after = (0, f64::NEG_INFINITY);
        for _ in 0..MAX_PATH_TRIMS {
            let Some((si, t, ci, q)) = next_crossing(sk, &path, after) else { break };
            after = (si, t);
            // A piece trim refuses (a closed spline crossed once) stays as it was.
            let before = sk.clone();
            let id: Vec<String> = sk.curves.get(ci).map(|c| c.id.clone()).into_iter().collect();
            let cut = super::super::sketch_group::refuse_members(sk, &id, cmd)
                .and_then(|()| release_trim_offsets(sk, &mut super::TrimDoc::Edit(doc, None), live_driven.as_ref(), ci, q, cmd))
                .and_then(|(ci, released)| {
                    let ci = detach_linked(sk, ci, cmd)?;
                    let follows = sk.curves.get(ci).and_then(|c| c.cut_from.clone());
                    let (out, gone) = remove_piece(sk, ci, q, cmd)?;
                    Ok((out.released(released).following(follows), gone))
                });
            match cut {
                Ok((out, gone)) => {
                    trimmed.push(out);
                    removed.push(gone.iter().map(|v| [v.x, v.y]).collect());
                }
                Err(e) => {
                    *sk = before;
                    let why = e.to_string().replace(&format!("{cmd}: "), "");
                    if !skipped.contains(&why) {
                        skipped.push(why);
                    }
                }
            }
        }
        if trimmed.is_empty() {
            return Err(bad(cmd, skipped.first().cloned().unwrap_or_else(|| "the path crosses no curve that can be trimmed".into())));
        }
        Ok((trimmed, removed, skipped))
    })?;
    if model_edit {
        trim_path_counts::prune();
        s.doc_mut().prune_model_params();
    }
    let released_patterns = super::released_patterns(s, p, cmd, &patterns)?;
    Ok(TrimPathResult {
        trimmed,
        removed,
        skipped,
        sketch: info,
        released_patterns,
        warnings: Vec::new(),
        dry_run: None,
        created: None,
        param_warnings: Vec::new(),
    })
}

/// The work one call did, as the thread's counters saw it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Work {
    scratch: usize,
    copies: usize,
    prunes: usize,
    solves: usize,
    refreshes: usize,
}

impl std::ops::AddAssign for Work {
    fn add_assign(&mut self, o: Work) {
        self.scratch += o.scratch;
        self.copies += o.copies;
        self.prunes += o.prunes;
        self.solves += o.solves;
        self.refreshes += o.refreshes;
    }
}

fn take_work() -> Work {
    let (scratch, prunes) = trim_path_counts::take();
    Work { scratch, copies: design_copies::take(), prunes, solves: solve_counts::take().0, refreshes: refresh_count::take() }
}

/// A reply or refusal written out in full: JSON keeps every number's shortest round trip, so equal
/// text is equal bits.
fn outcome(r: Result<TrimPathResult>) -> String {
    match r {
        Ok(v) => format!("ok {}", serde_json::to_string(&v).unwrap()),
        Err(e) => format!("err {e}"),
    }
}

fn counted(f: impl FnOnce() -> Result<TrimPathResult>) -> (String, Work) {
    take_work();
    let out = outcome(f());
    (out, take_work())
}

/// The old and the new dry run of `points` on `s`: the same reply, neither changes the session,
/// and the new one solves and refreshes as much as the old. Returns (old work, new work).
fn same_dry_run(s: &mut Session, points: &Value, what: &str) -> (Work, Work) {
    let p = json!({"points": points, "dry_run": true});
    let (doc, undo, revision) = (s.doc.clone(), s.undo.len(), s.revision);
    let (old, old_work) = counted(|| old_trim_path_reply(s, &p));
    assert!(Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == undo && s.revision == revision, "{what}: the old dry run changed the session");
    let (new, new_work) = counted(|| trim_path_reply(s, &p));
    assert!(Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == undo && s.revision == revision, "{what}: the dry run changed the session");
    assert_eq!(new, old, "{what}: {points}");
    assert_eq!((new_work.solves, new_work.refreshes), (old_work.solves, old_work.refreshes), "{what}: {points}");
    (old_work, new_work)
}

/// The edit itself (no dry run) on two sessions built alike: the same reply, sketch and parameters.
fn same_trim(build: &dyn Fn() -> Session, points: &Value, what: &str) {
    let p = json!({"points": points});
    let (mut a, mut b) = (build(), build());
    let old = outcome(old_trim_path_reply(&mut a, &p));
    let new = outcome(trim_path_reply(&mut b, &p));
    assert_eq!(new, old, "{what}: {points}");
    assert_eq!(b.doc.params, a.doc.params, "{what}: {points}");
    assert_eq!(b.undo.len(), a.undo.len(), "{what}: {points}");
    if let (Some(x), Some(y)) = (a.active_sketch, b.active_sketch) {
        assert_eq!(b.doc.sketch(y).unwrap(), a.doc.sketch(x).unwrap(), "{what}: {points}");
    }
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn new_sketch() -> Session {
    let mut s = Session::default();
    s.seed_ids(27954);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

fn line(s: &mut Session, points: Value) -> Vec<String> {
    ids(&run(s, "sketch.line", json!({"points": points, "connect": false, "infer": false}))["curves"])
}

/// A 40 x 40 square with a step cut across its top right corner, its right side dimensioned.
fn square_with_step() -> Session {
    let mut s = new_sketch();
    let sq = ids(&run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 40], [0, 40]], "closed": true, "infer": true}))["curves"]);
    let (right, top) = (sq[1].clone(), sq[2].clone());
    run(&mut s, "sketch.dimension", json!({"entities": [right]}));
    let step = ids(&run(&mut s, "sketch.line", json!({"points": [[23, 40], [23, 23], [40, 23]], "infer": true}))["curves"]);
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.start", step[0]), "b": top}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": format!("{}.end", step[1]), "b": right}));
    s
}

/// A ladder: two rails and rungs between them, a rung's length driven by a user parameter.
fn ladder() -> Session {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name": "Rung", "expression": "30 mm"}));
    line(&mut s, json!([[0, 0], [0, 60]]));
    line(&mut s, json!([[30, 0], [30, 60]]));
    for y in [10, 20, 30, 40, 50] {
        let rung = line(&mut s, json!([[-5, y], [35, y]]));
        if y == 30 {
            run(&mut s, "sketch.dimension", json!({"entities": [rung[0]], "value": "Rung + 10 mm"}));
        }
    }
    s
}

fn circle_and_arc() -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-20, 5], "through": [0, 25], "end": [20, 5], "connect": false}));
    line(&mut s, json!([[-30, 0], [30, 0]]));
    line(&mut s, json!([[0, -30], [0, 30]]));
    s
}

/// A closed spline crossed once (trim refuses it) and an infinite line (trim passes it over).
fn refused_pieces() -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[-10, 0], [0, 10], [10, 0], [0, -10]], "periodic": true, "connect": false}));
    let inf = line(&mut s, json!([[20, -10], [20, 10]]))[0].clone();
    run(&mut s, "sketch.infinite", json!({"curves": [inf]}));
    line(&mut s, json!([[-30, 3], [30, 3]]));
    s
}

/// A line offset twice: trimming the source releases the offsets into dimensioned lines.
fn offsets() -> Session {
    let mut s = new_sketch();
    let source = line(&mut s, json!([[0, 0], [40, 0]]));
    run(&mut s, "sketch.offset", json!({"curves": source, "distance": 3}));
    line(&mut s, json!([[20, -10], [20, 10]]));
    s
}

/// Lines across an edge of a box projected into the sketch: the edit refreshes the link.
fn projected_edge() -> Session {
    let mut s = Session::default();
    s.seed_ids(27954);
    run(&mut s, "solid.box", json!({"body_name": "Block", "corner": [0, 0, 0], "length": 40, "width": 30, "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [20, 0, 0], "body": "Block"}]}));
    line(&mut s, json!([[10, -10], [10, 20]]));
    line(&mut s, json!([[30, -10], [30, 20]]));
    s
}

/// The square with a driven dimension that has no name: it is no parameter, and the solve reads
/// nothing for it, so the dry run needs no scratch session.
fn unnamed_driven_dimension() -> Session {
    let mut s = square_with_step();
    let l = line(&mut s, json!([[0, -10], [40, -10]]));
    run(&mut s, "sketch.dimension", json!({"entities": l, "driven": true}));
    s
}

/// A comb of `teeth` short lines across one path, more than one drag may trim.
fn comb(teeth: usize) -> Session {
    let mut s = new_sketch();
    let points: Vec<[f64; 2]> = (0..=teeth).map(|i| [i as f64, if i % 2 == 0 { 0.0 } else { 4.0 }]).collect();
    run(&mut s, "sketch.line", json!({"points": points, "infer": false}));
    s
}

type Build = fn() -> Session;

/// Sketches every dry run below is tried on, with paths across them, along them and past them.
fn scenarios() -> Vec<(&'static str, Build, Vec<Value>)> {
    let edge_cases = || {
        vec![
            json!([[45, 30], [30, 30], [30, 45]]),
            json!([[-5, 5], [45, 5]]),
            json!([[0, 0], [40, 40]]),
            json!([[40, -5], [40, 45]]),
            json!([[5, 5], [5, 5], [50, 5]]),
            json!([[100, 100], [110, 110]]),
            json!([[1e300, 5], [-1e300, 5]]),
            json!([[20, 20], [20, 20]]),
            json!([[-1, 23], [41, 23]]),
            json!([["nan", 0], [1, 1]]),
            json!([[0, 1]]),
        ]
    };
    vec![
        ("square with a step", square_with_step as Build, edge_cases()),
        ("ladder", ladder, vec![json!([[15, -5], [15, 65]]), json!([[-2, 5], [32, 55], [15, 65]]), json!([[0, 30], [30, 30]])]),
        ("circle and arc", circle_and_arc, vec![json!([[5, -40], [5, 40]]), json!([[-25, 8], [25, 8]]), json!([[-40, -40], [40, 40], [-40, 40]])]),
        ("refused pieces", refused_pieces, vec![json!([[-5, -20], [-5, 20]]), json!([[15, -5], [25, -5]]), json!([[-40, 0], [40, 0], [40, 6]])]),
        ("offsets", offsets, vec![json!([[10, -5], [10, 5]]), json!([[30, 1], [30, -1]]), json!([[-5, 1.5], [45, 1.5]])]),
        ("projected edge", projected_edge, vec![json!([[5, -5], [35, -5]]), json!([[0, 0], [40, 0]]), json!([[5, 15], [35, -5]])]),
        ("unnamed driven dimension", unnamed_driven_dimension, vec![json!([[45, 30], [30, 30], [30, 45]]), json!([[20, -15], [20, -5]])]),
    ]
}

/// A dry run replies as the scratch session did, on each sketch and path, without one, and the
/// edit itself is unchanged.
#[test]
fn dry_runs_reply_as_the_scratch_session_did() {
    for (what, build, paths) in scenarios() {
        let mut s = build();
        for points in &paths {
            let (_, new) = same_dry_run(&mut s, points, what);
            assert_eq!((new.scratch, new.copies, new.prunes), (0, 0, 0), "{what}: {points}");
            same_trim(&build, points, what);
        }
    }
}

/// The most crossings one path trims is the same, and so is the reply that stops there.
#[test]
fn a_path_trimming_the_most_pieces_stops_where_it_did() {
    let teeth = MAX_PATH_TRIMS + 10;
    let mut s = comb(teeth);
    let points = json!([[-1, 2], [teeth as f64 + 1.0, 2]]);
    let (_, new) = same_dry_run(&mut s, &points, "comb");
    assert_eq!((new.scratch, new.copies), (0, 0));
    let dry = trim_path_reply(&mut s, &json!({"points": points, "dry_run": true})).unwrap();
    assert_eq!(dry.trimmed.len(), MAX_PATH_TRIMS);
    // The longest path is the same refusal.
    let long: Vec<[f64; 2]> = (0..=MAX_PATH_POINTS).map(|i| [i as f64, 1.0]).collect();
    same_dry_run(&mut s, &json!(long), "too many points");
}

/// A small generator with a fixed seed, for sketches nobody drew by hand.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A whole number in `lo..hi` (whole numbers meet exactly: shared ends, crossings at an end).
    fn int(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % (hi - lo) as u64) as i64
    }
}

fn random_sketch(seed: u64) -> Session {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut s = new_sketch();
    for i in 0..rng.int(3, 10) {
        let points = json!([[rng.int(0, 60), rng.int(0, 60)], [rng.int(0, 60), rng.int(0, 60)]]);
        // Some lines join what they touch; a zero-length one is refused, alike for both.
        if let Ok(made) = s.execute("sketch.line", &json!({"points": points, "connect": i % 3 == 0, "infer": i % 4 == 0}))
            && i % 5 == 1
        {
            let _ = s.execute("sketch.dimension", &json!({"entities": [ids(&made["curves"])[0]]}));
        }
    }
    for _ in 0..rng.int(0, 3) {
        let _ = s.execute("sketch.circle.center", &json!({"center": [rng.int(5, 55), rng.int(5, 55)], "radius": rng.int(2, 15)}));
    }
    s
}

fn random_path(seed: u64) -> Value {
    let mut rng = Rng(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
    let points: Vec<[i64; 2]> = (0..rng.int(2, 7)).map(|_| [rng.int(-10, 70), rng.int(-10, 70)]).collect();
    json!(points)
}

#[test]
fn dry_runs_on_random_sketches_reply_as_the_scratch_session_did() {
    for seed in 0..24 {
        let mut s = random_sketch(seed);
        for k in 0..4 {
            let points = random_path(seed * 31 + k);
            let what = format!("seed {seed}");
            let (_, new) = same_dry_run(&mut s, &points, &what);
            assert_eq!((new.scratch, new.copies, new.prunes), (0, 0, 0), "{what}: {points}");
            if k == 0 {
                same_trim(&|| random_sketch(seed), &points, &what);
            }
        }
    }
}

/// What the dry run leaves to the scratch session still goes through it, with the same reply: a
/// sheet sketch, a previewed motion, a sketch whose solve reads parameters through more than its
/// dimensions (points placed by expressions, equation curves, patterns, named driven dimensions).
#[test]
fn what_only_the_scratch_session_answers_exactly_still_goes_through_it() {
    let sheet = || {
        let mut s = Session::default();
        s.seed_ids(27954);
        // A drawing needs something to draw.
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
        let drawing = run(&mut s, "drawing.create", json!({}));
        run(&mut s, "drawing.sketch.create", json!({"owner": drawing["sheets"][0]["id"]}));
        line(&mut s, json!([[10, 10], [50, 10]]));
        line(&mut s, json!([[30, 0], [30, 30]]));
        s
    };
    let posed = || {
        let mut s = square_with_step();
        s.pending_poses = Some(Vec::new());
        s
    };
    let point_expression = || {
        let mut s = square_with_step();
        run(&mut s, "parameters.add", json!({"name": "Inset", "expression": "5 mm"}));
        run(&mut s, "sketch.point", json!({"point": ["Inset", 60], "id": "placed"}));
        s
    };
    let equation = || {
        let mut s = square_with_step();
        run(&mut s, "sketch.equation_curve", json!({"x": "t", "y": "t * t", "start": -2, "end": 2}));
        s
    };
    let pattern = || {
        let mut s = new_sketch();
        let c = ids(&run(&mut s, "sketch.circle.center", json!({"center": [10, 0], "radius": 2}))["curves"]);
        run(&mut s, "sketch.pattern.circular", json!({"entities": c, "center": [0, 0], "count": 4}));
        line(&mut s, json!([[-20, 0], [20, 0]]));
        s
    };
    let driven = || {
        let mut s = square_with_step();
        let l = line(&mut s, json!([[0, -10], [40, -10]]));
        run(&mut s, "sketch.dimension", json!({"entities": l, "driven": true, "name": "Measured"}));
        s
    };
    let cases: [(&str, Build, Value); 6] = [
        ("sheet sketch", sheet, json!([[20, 5], [20, 15], [40, 15]])),
        ("previewed motion", posed, json!([[45, 30], [30, 30], [30, 45]])),
        ("point expression", point_expression, json!([[45, 30], [30, 30], [30, 45]])),
        ("equation curve", equation, json!([[-5, 1], [45, 1]])),
        ("pattern", pattern, json!([[-15, -5], [-15, 5]])),
        ("driven dimension", driven, json!([[45, 30], [30, 30], [30, 45]])),
    ];
    for (what, build, points) in cases {
        let mut s = build();
        let (old, new) = same_dry_run(&mut s, &points, what);
        assert_eq!(new.scratch, 1, "{what}");
        assert_eq!((new.copies, new.prunes), (old.copies, old.prunes), "{what}");
        same_trim(&build, &points, what);
    }
}

/// A model parameter that only a point's expression reads: the edit's pruning keeps it (it reads
/// the sketch's point expressions), so the dry run that edits a scratch session finds it, and the
/// dry run replies as that one did.
#[test]
fn a_model_parameter_only_a_point_reads_is_found_as_before() {
    let build = || {
        let mut s = square_with_step();
        run(&mut s, "parameters.add", json!({"name": "Inset", "expression": "5 mm"}));
        run(&mut s, "sketch.point", json!({"point": ["Inset", 60], "id": "placed"}));
        let mut doc = (*s.doc).clone();
        doc.params.iter_mut().filter(|p| p.name == "Inset").for_each(|p| p.model = true);
        s.set_doc(doc);
        s
    };
    let mut s = build();
    let points = json!([[45, 30], [30, 30], [30, 45]]);
    let old = outcome(old_trim_path_reply(&mut s, &json!({"points": points, "dry_run": true})));
    assert!(old.starts_with("ok "), "{old}");
    let (_, new) = same_dry_run(&mut s, &points, "model parameter read by a point");
    assert_eq!(new.scratch, 1);
    same_trim(&build, &points, "model parameter read by a point");
    let mut trimmed = build();
    trim_path_reply(&mut trimmed, &json!({"points": points})).unwrap();
    assert!(trimmed.doc.params.iter().any(|p| p.name == "Inset"), "the pruning keeps it");
}

/// A Trim drag of `frames` steps: each step dry-runs the whole path so far, as the sketch tool
/// does every 4 pixels. Returns the work of the old and the new command.
fn drag(s: &mut Session, frames: usize) -> (Work, Work) {
    let (mut old, mut new) = (Work::default(), Work::default());
    // The first step already crosses the grid's first lines, so every dry run trims something.
    let mut points: Vec<[f64; 2]> = vec![[-3.0, 3.0]];
    for i in 0..frames {
        let t = i as f64;
        points.push([5.0 + t * 1.7, 1.0 + (t * 0.9) % 37.0]);
        let (o, n) = same_dry_run(s, &json!(points), "drag");
        old += o;
        new += n;
    }
    (old, new)
}

/// A sketch to drag across: a grid of lines, some dimensioned, after a few features.
fn grid(size: usize) -> Session {
    let mut s = Session::default();
    s.seed_ids(27954);
    run(&mut s, "solid.box", json!({"body_name": "Base", "corner": [0, 0, -10], "length": 120, "width": 120, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 20}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let step = 100.0 / size as f64;
    for i in 0..size {
        let at = i as f64 * step + 2.0;
        let h = line(&mut s, json!([[0, at], [100, at]]));
        let v = line(&mut s, json!([[at, 0], [at, 100]]));
        if i % 3 == 0 {
            run(&mut s, "sketch.dimension", json!({"entities": [h[0]]}));
            run(&mut s, "sketch.dimension", json!({"entities": [v[0]]}));
        }
    }
    s
}

/// The drag's dry runs no longer take a scratch session, copy the design or prune parameters,
/// and solve and refresh the sketch as often as before.
#[test]
fn a_trim_drag_copies_nothing() {
    let mut s = grid(6);
    let frames = 20;
    let (old, new) = drag(&mut s, frames);
    assert_eq!((old.scratch, old.copies, old.prunes), (frames, frames, frames));
    assert_eq!((new.scratch, new.copies, new.prunes), (0, 0, 0));
    assert_eq!((new.solves, new.refreshes), (old.solves, old.refreshes));
}

/// `cargo test -p solidcraft-engine --lib trim_drag_dry_run_bench -- --ignored --nocapture`
#[test]
#[ignore]
fn trim_drag_dry_run_bench() {
    let ratio = |before: usize, after: usize| if after == 0 { "∞".to_string() } else { format!("{:.1}x", before as f64 / after as f64) };
    let mut rows = Vec::new();
    for (size, frames) in [(6, 40), (12, 60)] {
        let mut s = grid(size);
        let (old, new) = drag(&mut s, frames);
        let name = format!("{}-line grid, {frames} frames", 2 * size);
        rows.push((format!("{name}: scratch sessions"), old.scratch, new.scratch));
        rows.push((format!("{name}: design copies"), old.copies, new.copies));
        rows.push((format!("{name}: parameter prunes"), old.prunes, new.prunes));
        rows.push((format!("{name}: sketch solves"), old.solves, new.solves));
        rows.push((format!("{name}: link refreshes"), old.refreshes, new.refreshes));
        // Indicative only: the counts above are the measure.
        let p = json!({"points": [[-3, 1], [50, 37], [101, 60]], "dry_run": true});
        let time = |f: &mut dyn FnMut()| {
            let start = std::time::Instant::now();
            for _ in 0..10 {
                f();
            }
            start.elapsed().as_micros() as usize / 10
        };
        let before = time(&mut || {
            let _ = old_trim_path_reply(&mut s, &p);
        });
        let after = time(&mut || {
            let _ = trim_path_reply(&mut s, &p);
        });
        rows.push((format!("{name}: µs per dry run (indicative)"), before, after));
    }
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for (name, before, after) in rows {
        println!("| {name} | {before} | {after} | {} |", ratio(before, after));
    }
}
