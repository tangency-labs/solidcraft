//! #28124: a menu asks [`params_for`] what each of its constraint commands takes from a selection,
//! and each answer looked every selected curve up by a search of the whole sketch, two or three
//! times. A selection of more than [`SEARCHED_MOST`] curves now finds them through one index of
//! the sketch's curve ids ([`CurveIds`]). The searches it replaces are kept here as the reference:
//! the answers must not change, only the number of curves visited.

use cad_values::Vec2;
use serde_json::{Value, json};

use super::{
    CurveIds, Kind, SEARCHED_MOST, count_visits, curves_visited, external_ref, kind, kinds_allow, kinds_fit, own_axis, own_curve, params_for,
    params_with_axes,
};
use crate::sketch::{CurveKind, Sketch};
use crate::{Sel, Session};

/// The constraint commands that take a selection (`takes!`), as a menu asks them all.
const COMMANDS: [&str; 15] = [
    "sketch.constraint.coincident",
    "sketch.constraint.collinear",
    "sketch.constraint.concentric",
    "sketch.constraint.curvature",
    "sketch.constraint.equal",
    "sketch.constraint.fix",
    "sketch.constraint.horizontal",
    "sketch.constraint.horizontal_vertical",
    "sketch.constraint.midpoint",
    "sketch.constraint.parallel",
    "sketch.constraint.perpendicular",
    "sketch.constraint.polygon",
    "sketch.constraint.symmetry",
    "sketch.constraint.tangent",
    "sketch.constraint.vertical",
];

/// The sketch being edited in the sketch-level tests, and another one.
const ACTIVE: u64 = 7;
const OTHER: u64 = 9;

// ---- The reference: the code before #28124, searching the sketch for each curve. ----

/// [`Sketch::curve_index`], counting the curves the search passes as [`CurveIds`] does.
fn search(sketch: &Sketch, id: &str) -> Option<usize> {
    let found = sketch.curve_index(id);
    count_visits(found.map_or(sketch.curves.len(), |i| i + 1));
    found
}

fn old_kind(sketch: &Sketch, sel: &Sel, active: Option<u64>) -> Option<Kind> {
    if let Some(id) = own_curve(sel, active) {
        return Some(match sketch.curves.get(search(sketch, id)?)?.kind {
            CurveKind::Line { .. } => Kind::Line,
            CurveKind::Circle { .. } | CurveKind::Arc { .. } => Kind::Round,
            CurveKind::Ellipse { .. } => Kind::Ellipse,
            _ => Kind::Curve,
        });
    }
    match sel {
        Sel::SketchPoint { .. } | Sel::SketchMidpoint { .. } => Some(Kind::Point),
        Sel::Axis { name, .. } if matches!(name.as_str(), "X" | "Y" | "Z") => Some(Kind::Line),
        s => external_ref(s, active).map(|(_, is_curve)| if is_curve { Kind::ExternalCurve } else { Kind::Point }),
    }
}

fn old_kinds_fit_in(command: &str, selection: &[Sel], sketch: &Sketch, active: Option<u64>) -> bool {
    let Some(kinds) = selection.iter().map(|s| old_kind(sketch, s, active)).collect::<Option<Vec<Kind>>>() else { return false };
    let count = |k: Kind| kinds.iter().filter(|x| **x == k).count();
    let (n, p, l, r, e, ec) =
        (kinds.len(), count(Kind::Point), count(Kind::Line), count(Kind::Round), count(Kind::Ellipse), count(Kind::ExternalCurve));
    let c = count(Kind::Curve) + e;
    match command.strip_prefix("sketch.constraint.").unwrap_or_default() {
        "parallel" | "perpendicular" | "collinear" => n == 2 && l + ec == 2,
        // #37699: a line can match the length of a circular arc, but not a full circle.
        "equal" if n == 2 && l == 1 && r == 1 => selection.iter().any(|s| {
            own_curve(s, active)
                .and_then(|id| search(sketch, id))
                .and_then(|i| sketch.curves.get(i))
                .is_some_and(|c| matches!(c.kind, CurveKind::Arc { .. }))
        }),
        "equal" => n >= 2 && (l + ec == n || r + ec == n || e + ec == n),
        "tangent" => n == 2 && p == 0 && l < 2,
        "concentric" => n == 2 && (r + ec == 2 || (r + ec == 1 && p == 1)),
        "curvature" => n == 2 && p == 0 && c + ec >= 1,
        "horizontal_vertical" | "horizontal" | "vertical" => n != 1 || l == 1,
        "midpoint" => {
            let arc = selection.iter().any(|s| {
                own_curve(s, active)
                    .and_then(|id| search(sketch, id))
                    .and_then(|i| sketch.curves.get(i))
                    .is_some_and(|c| matches!(c.kind, CurveKind::Arc { .. }))
            });
            p == n || l + ec == n - p || (n == 2 && p == 1 && r == 1 && arc)
        }
        "coincident" => n == 2 && (p == 2 || l + ec == 2 || r + ec == 2 || (p == 1 && (l + r + c + ec == 1))),
        "polygon" => l == n,
        _ => true,
    }
}

/// The check `params_for` made before it reads the selection, as it was.
fn old_kinds_allow(command: &str, selection: &[Sel], sketch: &Sketch, active: u64) -> bool {
    let stale = selection.iter().any(|sel| own_curve(sel, Some(active)).is_some_and(|id| search(sketch, id).is_none()));
    !(command != "sketch.constraint.fix" && !stale && !old_kinds_fit_in(command, selection, sketch, Some(active)))
}

fn old_params_for(command: &str, s: &Session, selection: &[Sel]) -> Option<Value> {
    let state = s.world_state().ok()?;
    let active = crate::cmd::sketch_store::active(s)?;
    let solved = state.sketch(active)?;
    let sketch = &solved.sketch;
    let stale = selection.iter().any(|sel| own_curve(sel, Some(active)).is_some_and(|id| search(sketch, id).is_none()));
    if command != "sketch.constraint.fix" && !stale && !old_kinds_fit_in(command, selection, sketch, Some(active)) {
        return None;
    }
    params_with_axes(command, selection, Some(sketch), Some(active), &|name| own_axis(solved, name))
}

// ---- Inputs. ----

/// Small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const POOL: usize = 64;

/// `n` curves `k0`, `k1`… over a shared pool of points: mostly lines, and circles, arcs,
/// ellipses, fit splines and conics. `kind_of(i, rng)` picks curve `i`'s kind (0 to 7, lines
/// below 3).
fn drawing(n: usize, rng: &mut Rng, kind_of: &dyn Fn(usize, &mut Rng) -> usize) -> Sketch {
    let mut sketch = Sketch::new();
    {
        let mut batch = sketch.batch();
        let pool: Vec<usize> =
            (0..POOL as i32).map(|i| batch.add_point(Vec2::new(f64::from(i % 8) * 10.0, f64::from(i / 8) * 10.0 + 1.0), None).unwrap()).collect();
        for i in 0..n {
            let a = rng.below(POOL);
            let b = (a + 1 + rng.below(POOL - 2)) % POOL;
            let c = (0..POOL).map(|k| (b + 1 + k) % POOL).find(|k| *k != a).unwrap();
            let [a, b, c] = [a, b, c].map(|k| pool[k]);
            let curve = match kind_of(i, rng) {
                0..=2 => CurveKind::Line { a, b },
                3 => CurveKind::Circle { c: a, r: 3.0 },
                4 => CurveKind::Arc { c: a, a: b, b: c },
                5 => CurveKind::Ellipse { c: a, m: b, r: 2.0 },
                6 => CurveKind::Spline { pts: vec![a, b, c], control: false, degree: 3, periodic: false, nurbs: None, handles: vec![] },
                _ => CurveKind::Conic { a, b, apex: c, rho: 0.5 },
            };
            batch.add_curve(curve, Some(&format!("k{i}"))).unwrap();
        }
    }
    sketch
}

fn any_kind(_: usize, rng: &mut Rng) -> usize {
    rng.below(8)
}

/// Gives the id of curve `of` to a copy of curve `like` at the end: a repeated id, which
/// [`Sketch::curve_index`] reads as its first curve.
fn repeat_id(sketch: &mut Sketch, of: usize, like: usize) {
    let mut copy = sketch.curves[like].clone();
    copy.id = sketch.curves[of].id.clone();
    sketch.curves.push(copy);
}

fn curve(id: &str) -> Sel {
    Sel::SketchCurve { id: id.into(), sketch: None }
}

/// A random selection of `len` items, mostly curves of the sketch (some repeated), with gone
/// curves, points, midpoints, axes, other sketches' geometry and bodies among them.
fn selection(rng: &mut Rng, curves: usize, len: usize) -> Vec<Sel> {
    (0..len)
        .map(|_| {
            let k = rng.below(curves);
            match rng.below(40) {
                0 => curve(&format!("gone{k}")),
                1 => Sel::SketchPoint { id: format!("p{k}") },
                2 => Sel::SketchMidpoint { id: format!("k{k}") },
                3 => Sel::Axis { name: ["X", "Y", "Z", "W"][rng.below(4)].into(), feature: None },
                4 => Sel::SketchCurve { id: format!("k{k}"), sketch: Some(OTHER) },
                5 => Sel::ExternalSketchCurve { sketch: OTHER, id: format!("k{k}") },
                6 => Sel::ExternalSketchPoint { sketch: OTHER, id: format!("p{k}") },
                7 => Sel::Body { name: "Body1".into() },
                8 => Sel::SketchConstraint { id: format!("c{k}") },
                9..=12 => Sel::SketchCurve { id: format!("k{k}"), sketch: Some(ACTIVE) },
                _ => curve(&format!("k{k}")),
            }
        })
        .collect()
}

/// Whether the new and old answers agree for every command (and two it doesn't know), for the
/// sketch being edited and for [`kinds_fit`] with no session.
fn assert_same(sketch: &Sketch, selection: &[Sel], what: &str) {
    for command in COMMANDS.into_iter().chain(["sketch.constraint.bogus", "solid.box"]) {
        assert_eq!(kinds_allow(command, selection, sketch, ACTIVE), old_kinds_allow(command, selection, sketch, ACTIVE), "{what}: {command}");
        assert_eq!(kinds_fit(command, selection, sketch), old_kinds_fit_in(command, selection, sketch, None), "{what}: {command}, no session");
    }
    for active in [None, Some(ACTIVE), Some(OTHER)] {
        let curves = CurveIds::new(sketch, selection, active);
        for (i, sel) in selection.iter().enumerate() {
            assert!(kind(&curves, sel, active) == old_kind(sketch, sel, active), "{what}: kind of pick {i} for {active:?}");
        }
    }
}

/// The curves visited while `f` runs.
fn visits(f: impl FnOnce()) -> usize {
    let before = curves_visited();
    f();
    curves_visited() - before
}

/// The curves the old and new checks visit asking every command about `selection`.
fn command_visits(sketch: &Sketch, selection: &[Sel]) -> (usize, usize) {
    let old = visits(|| {
        for command in COMMANDS {
            old_kinds_allow(command, selection, sketch, ACTIVE);
        }
    });
    let new = visits(|| {
        for command in COMMANDS {
            kinds_allow(command, selection, sketch, ACTIVE);
        }
    });
    (old, new)
}

/// A box over `m` curves of `drawing(n, …)` in a row, from the middle of the sketch on.
fn middle_box(n: usize, m: usize) -> Vec<Sel> {
    (n / 2..n / 2 + m).map(|i| curve(&format!("k{i}"))).collect()
}

/// Curve `i` is a circle when `i % 10 == 9`, else a line: every pick is found and none is an arc,
/// so the counts below can be worked out.
fn lines_and_circles(i: usize, _: &mut Rng) -> usize {
    if i % 10 == 9 { 3 } else { 0 }
}

/// The curves the old searches visit for a box of `m` curves from `n / 2` on, over the 15
/// commands: each pick visits the curves up to its own; every command searches each pick once
/// for a gone curve, all but Fix once more for its kind, and MidPoint a third time for an arc.
fn old_box_visits(n: usize, m: usize) -> usize {
    let one_pass: usize = (n / 2..n / 2 + m).map(|i| i + 1).sum();
    30 * one_pass
}

/// The same with the index, past [`SEARCHED_MOST`] picks: each command indexes the `n` curves
/// once, then each lookup visits one.
fn new_box_visits(n: usize, m: usize) -> usize {
    if m > SEARCHED_MOST { 15 * n + 30 * m } else { old_box_visits(n, m) }
}

// ---- Parity. ----

#[test]
fn random_selections_get_the_same_answers_with_or_without_the_index() {
    for seed in [1_u64, 0x2812_4000, 0xDEAD_BEEF, 77] {
        let mut rng = Rng(seed);
        let mut sketch = drawing(600, &mut rng, &any_kind);
        for _ in 0..12 {
            let (of, like) = (rng.below(600), rng.below(600));
            repeat_id(&mut sketch, of, like);
        }
        for len in [0, 1, 2, 3, 4, SEARCHED_MOST, SEARCHED_MOST + 1, SEARCHED_MOST + 2, 40, 201, 250] {
            for round in 0..3 {
                let selection = selection(&mut rng, 620, len);
                assert_same(&sketch, &selection, &format!("seed {seed}, {len} picks, round {round}"));
            }
        }
    }
}

#[test]
fn the_index_finds_the_first_curve_of_each_id_as_a_search_does() {
    let mut rng = Rng(28124);
    let mut sketch = drawing(300, &mut rng, &any_kind);
    // A repeated id of another kind: Line and Circle answers would differ if the last one won.
    for (of, like) in [(0, 3), (5, 5), (10, 299), (299, 0)] {
        repeat_id(&mut sketch, of, like);
    }
    let few: Vec<Sel> = (0..SEARCHED_MOST).map(|i| curve(&format!("k{i}"))).collect();
    let many: Vec<Sel> = (0..=SEARCHED_MOST).map(|i| curve(&format!("k{i}"))).collect();
    let searched = CurveIds::new(&sketch, &few, None);
    let indexed = CurveIds::new(&sketch, &many, None);
    assert!(searched.first.is_none(), "{SEARCHED_MOST} curves are searched for");
    assert!(indexed.first.is_some(), "{} curves are indexed", SEARCHED_MOST + 1);
    let ids: Vec<String> = sketch.curves.iter().map(|c| c.id.clone()).chain(["", "k", "k300", "K1", "k01", "origin"].map(String::from)).collect();
    for id in &ids {
        assert_eq!(indexed.index(id), sketch.curve_index(id), "{id}");
        assert_eq!(searched.index(id), sketch.curve_index(id), "{id}");
    }
    assert_eq!(indexed.index("k0"), Some(0));
    assert_eq!(indexed.index("k299"), Some(299));
}

#[test]
fn edge_cases_get_the_same_answers() {
    let mut rng = Rng(5);
    let sketch = drawing(40, &mut rng, &any_kind);
    let empty = Sketch::new();
    let gone: Vec<Sel> = (0..30).map(|i| curve(&format!("gone{i}"))).collect();
    let repeated: Vec<Sel> = (0..30).map(|_| curve("k3")).collect();
    let all: Vec<Sel> = (0..40).map(|i| curve(&format!("k{i}"))).collect();
    // Only lines, then lines and one gone curve last: Polygon and Equal answers turn on it.
    let lines: Vec<Sel> = sketch.curves.iter().filter(|c| matches!(c.kind, CurveKind::Line { .. })).map(|c| curve(&c.id)).collect();
    let mut lines_then_gone = lines.clone();
    lines_then_gone.push(curve("gone"));
    // Of the other sketch only: none is the active sketch's, so nothing is indexed for it.
    let elsewhere: Vec<Sel> = (0..30).map(|i| Sel::SketchCurve { id: format!("k{i}"), sketch: Some(OTHER) }).collect();
    let mut mixed = all.clone();
    mixed.extend([Sel::SketchPoint { id: "p1".into() }, Sel::Axis { name: "X".into(), feature: None }, Sel::Body { name: "B".into() }]);
    let at_the_limit: Vec<Sel> = (0..SEARCHED_MOST).map(|i| curve(&format!("k{i}"))).collect();
    let past_the_limit: Vec<Sel> = (0..=SEARCHED_MOST).map(|i| curve(&format!("k{i}"))).collect();
    for (what, selection) in [
        ("nothing", vec![]),
        ("gone curves", gone),
        ("one curve repeated", repeated),
        ("every curve", all),
        ("lines", lines),
        ("lines and a gone curve", lines_then_gone),
        ("another sketch's curves", elsewhere),
        ("curves, a point, an axis and a body", mixed),
        ("at the limit", at_the_limit),
        ("past the limit", past_the_limit),
    ] {
        assert_same(&sketch, &selection, what);
        assert_same(&empty, &selection, &format!("{what}, empty sketch"));
    }
}

#[test]
fn a_session_gives_every_command_the_same_parameters() {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
    let id = s.active_sketch.unwrap();
    // Lines, circles and arcs, each in a cell of its own.
    let n = 300_usize;
    {
        let sketch = s.doc_mut().sketch_mut(id).unwrap();
        let mut batch = sketch.batch();
        for i in 0..n {
            let (x, y) = (f64::from((i % 20) as u32) * 10.0, f64::from((i / 20) as u32) * 10.0);
            let mut point = |dx: f64, dy: f64| batch.add_point(Vec2::new(x + dx, y + dy), None).unwrap();
            let kind = match i % 5 {
                3 => CurveKind::Circle { c: point(5.0, 5.0), r: 2.0 },
                4 => CurveKind::Arc { c: point(5.0, 5.0), a: point(7.0, 5.0), b: point(5.0, 7.0) },
                _ => CurveKind::Line { a: point(1.0, 1.0), b: point(5.0, 2.0) },
            };
            batch.add_curve(kind, Some(&format!("k{i}"))).unwrap();
        }
    }
    s.refresh();
    let solved = s.world_state().unwrap();
    assert_eq!(solved.sketch(id).unwrap().sketch.curves.len(), n);
    let lines: Vec<Sel> = (0..n).filter(|i| i % 5 < 3).take(150).map(|i| curve(&format!("k{i}"))).collect();
    let mut rng = Rng(0x0002_8124);
    let mut selections = vec![lines.clone(), lines[..3].to_vec(), lines[..2].to_vec(), lines[..1].to_vec()];
    selections.push(vec![curve("k4"), curve("k0")]);
    for len in [2, 3, SEARCHED_MOST + 1, 40, 150, 260] {
        for _ in 0..3 {
            let mut picks = selection(&mut rng, n, len);
            // `ACTIVE` stands for this session's sketch.
            for sel in &mut picks {
                if let Sel::SketchCurve { sketch: Some(sketch), .. } = sel
                    && *sketch == ACTIVE
                {
                    *sketch = id;
                }
            }
            selections.push(picks);
        }
    }
    let mut answered = 0;
    for (i, selection) in selections.iter().enumerate() {
        for command in COMMANDS {
            let new = params_for(command, &s, selection);
            assert_eq!(new, old_params_for(command, &s, selection), "selection {i}: {command}");
            answered += usize::from(new.is_some());
        }
    }
    // Polygon and Equal over the 150 lines, among others: the answers compared are not all None.
    assert_eq!(params_for("sketch.constraint.polygon", &s, &lines).unwrap()["lines"].as_array().unwrap().len(), 150);
    assert!(answered > 10, "{answered}");
}

// ---- Counts. ----

#[test]
fn a_box_over_a_dense_sketch_visits_each_curve_once_per_command() {
    let (n, m) = (2_000, 200);
    let sketch = drawing(n, &mut Rng(3), &lines_and_circles);
    let selection = middle_box(n, m);
    let (old, new) = command_visits(&sketch, &selection);
    assert_eq!(old, old_box_visits(n, m));
    assert_eq!(new, new_box_visits(n, m));
    assert_eq!((old, new), (6_603_000, 36_000));
    assert!(old >= 100 * new, "{old} curves visited before, {new} now");
}

#[test]
fn a_few_picks_are_still_searched_for() {
    let n = 2_000;
    let sketch = drawing(n, &mut Rng(3), &lines_and_circles);
    for m in [1, 2, 3, SEARCHED_MOST] {
        let (old, new) = command_visits(&sketch, &middle_box(n, m));
        assert_eq!(old, old_box_visits(n, m), "{m} picks");
        assert_eq!(new, old, "{m} picks");
    }
}

#[test]
#[ignore = "bench: prints the curves visited before and after #28124"]
fn bench_menu_over_a_dense_sketch() {
    let n = 10_000;
    let sketch = drawing(n, &mut Rng(3), &lines_and_circles);
    println!("{n} curves, the 15 constraint commands asked once each; curves visited:");
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---:|---:|---:|");
    for m in [1, 2, 3, 40, 1_000, 4_000] {
        let (old, new) = command_visits(&sketch, &middle_box(n, m));
        assert_eq!(old, old_box_visits(n, m), "{m} picks");
        assert_eq!(new, new_box_visits(n, m), "{m} picks");
        println!("| {m} curves picked | {old} | {new} | {:.1}x |", old as f64 / new as f64);
    }
}

/// A box selection takes the lines' points and constraints too; Equal reads the lines (#42387).
#[test]
fn equal_takes_the_lines_of_a_box_selection() {
    let mut s = crate::Session::default();
    s.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
    for y in [0.0, 5.0, 10.0] {
        s.execute("sketch.line", &json!({"points": [[0.0, y], [10.0 + y, y]]})).unwrap();
    }
    let sid = s.active_sketch.unwrap();
    let st = s.model.state();
    let sk = &st.sketch(sid).unwrap().sketch;
    let mut sel: Vec<Sel> = sk.points.iter().filter(|p| p.id != "origin").map(|p| Sel::SketchPoint { id: p.id.clone() }).collect();
    sel.extend(sk.curves.iter().map(|c| Sel::SketchCurve { id: c.id.clone(), sketch: None }));
    let ends: std::collections::BTreeSet<usize> = sk.curves.iter().flat_map(|c| c.kind.point_ids()).collect();
    sel.retain(|x| !matches!(x, Sel::SketchPoint { id } if sk.point_index(id).is_some_and(|i| !ends.contains(&i))));
    let got = params_for("sketch.constraint.equal", &s, &sel).expect("Equal takes the box");
    assert_eq!(got["curves"].as_array().map(Vec::len), Some(3), "{got}");
}
