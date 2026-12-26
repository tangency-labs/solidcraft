//! The value of an expression that names parameters ([`Document::eval`]) against the evaluation
//! of every parameter of the design, and what it costs.

use std::cell::Cell;

use solidcraft_sketch::{ConstraintKind, Sketch};
use solidcraft_values::Vec2;

use crate::expr::{self, Kind};
use crate::{DocError, Document, FeatureKind, Param, PlaneRef};

thread_local! {
    static DEFINITIONS: Cell<usize> = const { Cell::new(0) };
}

/// Parameter definitions handed to an evaluation on this thread.
pub(crate) fn count_definitions(n: usize) {
    DEFINITIONS.with(|c| c.set(c.get() + n));
}

/// What `f` returns, and the parameter definitions it handed to evaluations on this thread.
fn definitions<R>(f: impl FnOnce() -> R) -> (R, usize) {
    DEFINITIONS.with(|c| c.set(0));
    let r = f();
    (r, DEFINITIONS.with(Cell::get))
}

/// [`Document::eval`] as it was: every parameter of the design evaluated, then `e` read against
/// their values.
fn whole(doc: &Document, e: &str, kind: Kind) -> crate::Result<f64> {
    let vals = doc.param_values().0;
    expr::eval_with(e, &|n| vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))))?.to_kind(kind)
}

/// The same result, to the bit, or the same error.
fn same(a: &crate::Result<f64>, b: &crate::Result<f64>) -> bool {
    match (a, b) {
        (Ok(a), Ok(b)) => a.to_bits() == b.to_bits(),
        (Err(a), Err(b)) => a.to_string() == b.to_string(),
        _ => false,
    }
}

fn param(name: &str, expr: &str, unit: &str) -> Param {
    Param { name: name.into(), expr: expr.into(), unit: unit.into(), comment: String::new(), model: false }
}

/// A box whose length, width and height are `exprs`, its inputs named `names`.
fn named_box(doc: &mut Document, exprs: [&str; 3], names: &[&str]) {
    let kind = serde_json::json!({"type": "box", "corner": ["0", "0", "0"], "length": exprs[0], "width": exprs[1], "height": exprs[2], "operation": "new_body"});
    doc.add_feature(serde_json::from_value(kind).unwrap(), None).unwrap();
    doc.features.last_mut().unwrap().param_names = names.iter().map(|n| n.to_string()).collect();
}

/// A sketch with a 25 mm line whose length is a driven dimension named `driven`, and a 10 mm
/// line whose length reads the parameter `dimension` when there is one.
fn driven_sketch(doc: &mut Document, driven: &str, dimension: Option<&str>) -> usize {
    let mut sketch = Sketch::new();
    let a = sketch.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    let b = sketch.add_point(Vec2::new(25.0, 0.0), None).unwrap();
    let c = sketch.add_point(Vec2::new(0.0, 10.0), None).unwrap();
    let l = sketch.add_line_pts(a, b, None).unwrap();
    let m = sketch.add_line_pts(a, c, None).unwrap();
    let length = sketch.add_constraint(ConstraintKind::Length { l, value: 25.0 }, None).unwrap();
    let c = sketch.constraints.iter_mut().find(|c| c.id == length).unwrap();
    c.driven = true;
    c.driven_param = Some(driven.into());
    if let Some(dimension) = dimension {
        sketch.add_constraint(ConstraintKind::Length { l: m, value: 10.0 }, Some(dimension.into())).unwrap();
    }
    doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    doc.features.len() - 1
}

/// A field that names one parameter of a large design evaluates that parameter, not all of
/// them, with or without driven dimensions.
#[test]
fn a_field_naming_a_parameter_evaluates_only_what_it_reads() {
    let mut doc = Document::new("Large");
    doc.params = (0..2000).map(|i| param(&format!("p{i}"), &format!("{i} mm"), "mm")).collect();
    doc.params.push(param("half", "p7 / 2", "mm"));
    for i in 0..50 {
        let (a, b, c) = (format!("p{i}"), format!("q{i}"), format!("r{i}"));
        named_box(&mut doc, [&a, "30", "5"], &[&b, &c, ""]);
    }
    let (v, n) = definitions(|| doc.eval("half * 2 + q3", Kind::Length));
    assert!(same(&v, &whole(&doc, "half * 2 + q3", Kind::Length)));
    assert_eq!(v.unwrap(), 10.0);
    assert!(n <= 4, "{n} definitions evaluated for a field reading 3 parameters");

    driven_sketch(&mut doc, "late", None);
    named_box(&mut doc, ["late + p9", "30", "5"], &["after", "", ""]);
    let (v, n) = definitions(|| doc.eval("after + half", Kind::Length));
    assert!(same(&v, &whole(&doc, "after + half", Kind::Length)));
    assert_eq!(v.unwrap(), 37.5);
    assert!(n <= 4, "{n} definitions evaluated for a field reading 3 parameters");
}

/// Adding a number to a large design evaluates none of its other parameters, and leaves the
/// parameter, or the refusal, as before.
#[test]
fn adding_a_number_parameter_evaluates_no_other_parameter() {
    let mut doc = Document::new("Large");
    doc.params = (0..2000).map(|i| param(&format!("p{i}"), &format!("{i} mm"), "mm")).collect();
    let ((), n) = definitions(|| {
        doc.add_user_param("extra_bare", " 3 ", None, None).unwrap();
        doc.add_user_param("extra_inches", "2 in", None, Some("two")).unwrap();
        doc.add_user_param("extra_turn", "30 deg", None, None).unwrap();
    });
    assert_eq!(n, 0, "definitions evaluated by three adds");
    let (values, n) = definitions(|| doc.param_values_for("extra_inches", None));
    assert_eq!(n, 1, "definitions evaluated to read one parameter");
    // 2 in is 2 × 25.4 = 50.8 mm.
    assert_eq!(doc.param_display_value(&values, "extra_inches"), Some(50.8));
    let units: Vec<&str> = ["extra_bare", "extra_inches", "extra_turn"].iter().filter_map(|name| doc.param(name)).map(|p| p.unit.as_str()).collect();
    assert_eq!(units, ["mm", "mm", "deg"]);
    assert_eq!(doc.param("extra_bare").map(|p| p.expr.as_str()), Some("3"));
    assert_eq!(whole(&doc, "extra_bare + extra_inches", Kind::Length).unwrap(), 3.0 + 50.8);
    let before = doc.clone();
    assert!(doc.add_user_param("wrong", "30 deg", Some("mm"), None).is_err());
    assert!(doc.add_user_param("broken", "3 +", None, None).is_err());
    assert!(doc == before);
}

/// A feature input that reads a later sketch's driven dimension is refused, through a chain of
/// parameters too, and so is a sketch dimension that reads one; the parameters of the chain keep
/// their values, as they do when every parameter is evaluated.
#[test]
fn a_driven_dimension_read_before_its_sketch_is_refused_as_before() {
    let mut doc = Document::new("Forward");
    named_box(&mut doc, ["p0", "30", "5"], &["early_len", "", ""]);
    driven_sketch(&mut doc, "first", Some("early_dim"));
    driven_sketch(&mut doc, "late", None);
    named_box(&mut doc, ["late", "first", "5"], &["late_len", "first_len", ""]);
    doc.params = vec![param("p0", "p1", "mm"), param("p1", "late * 2", "mm"), param("early_dim", "late / 5", "mm")];
    for e in ["early_len", "early_dim", "p0", "p1", "late", "first", "late_len", "first_len", "p0 + early_len", "nothing"] {
        assert!(same(&doc.eval(e, Kind::Length), &whole(&doc, e, Kind::Length)), "{e}");
    }
    assert!(doc.eval("early_len", Kind::Length).is_err());
    assert!(doc.eval("early_dim", Kind::Length).is_err());
    assert_eq!(doc.eval("p0", Kind::Length).unwrap(), 50.0);
    assert_eq!(doc.eval("late_len", Kind::Length).unwrap(), 25.0);
}

/// A small deterministic generator (no seed from the clock).
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % n as u64) as usize
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

const NAMES: [&str; 16] = ["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7", "in0", "in1", "in2", "late", "first", "gone", "early_dim", "missing"];

/// An expression as people type them, reading names of [`NAMES`].
fn random_expr(rng: &mut Lcg) -> String {
    let (a, b) = (rng.pick(&NAMES), rng.pick(&NAMES));
    match rng.below(14) {
        0 => format!("{} mm", rng.below(50)),
        1 => format!("{a} + {b}"),
        2 => format!("{a} * 2"),
        3 => format!("{a} + 1 deg"),
        4 => format!("{a} / 3"),
        5 => "-0 mm".into(),
        6 => a.into(),
        7 => "2 in".into(),
        8 => format!("0.1 + {a}"),
        9 => "45 deg".into(),
        10 => format!("{}", rng.below(9)),
        11 => format!("{a} * {b}"),
        12 => "1e300 mm".into(),
        _ => format!("({a} - {b}) / 7"),
    }
}

/// A design of parameters reading each other at random: loops, unknown names, a name defined
/// twice, inputs named as stored parameters, driven dimensions read before and after their
/// sketches, a suppressed driven sketch, and a rollback marker.
fn random_design(seed: u64, units: &str) -> Document {
    let mut rng = Lcg(seed);
    let mut doc = Document::new("Random");
    doc.units = units.into();
    let input_names = ["in0", "in1", "in2", "p3", "p6", ""];
    let add_box = |doc: &mut Document, rng: &mut Lcg| {
        let exprs = [random_expr(rng), random_expr(rng), random_expr(rng)];
        let mut names: Vec<&str> = (0..3).map(|_| rng.pick(&input_names)).collect();
        if rng.below(4) == 0 {
            // One name more than the box has inputs: it names nothing.
            names.push(rng.pick(&NAMES));
        }
        named_box(doc, [&exprs[0], &exprs[1], &exprs[2]], &names);
    };
    add_box(&mut doc, &mut rng);
    driven_sketch(&mut doc, "first", Some("early_dim"));
    add_box(&mut doc, &mut rng);
    let gone = driven_sketch(&mut doc, "gone", None);
    doc.features[gone].suppressed = rng.below(2) == 0;
    driven_sketch(&mut doc, "late", None);
    add_box(&mut doc, &mut rng);
    let units_of = ["mm", "in", "deg", "", "mm"];
    for name in ["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7", "early_dim"] {
        let unit = rng.pick(&units_of);
        doc.params.push(param(name, &random_expr(&mut rng), unit));
    }
    if rng.below(2) == 0 {
        let name = rng.pick(&NAMES[..8]);
        doc.params.push(param(name, &random_expr(&mut rng), "mm"));
    }
    if rng.below(3) == 0 {
        doc.marker = Some(rng.below(doc.features.len() + 1));
    }
    doc
}

/// Every name and a few expressions of random designs evaluate to the same value, to the bit,
/// or the same error, as when every parameter of the design is evaluated.
#[test]
fn field_values_match_the_evaluation_of_every_parameter_to_the_bit() {
    let mut rng = Lcg(7);
    let (mut values, mut errors) = (0, 0);
    for seed in 0..120 {
        for units in ["mm", "in"] {
            let doc = random_design(seed, units);
            let mut exprs: Vec<String> = NAMES.iter().map(|n| n.to_string()).collect();
            exprs.extend((0..6).map(|_| random_expr(&mut rng)));
            for e in &exprs {
                for kind in [Kind::Length, Kind::Angle, Kind::Unitless] {
                    let new = doc.eval(e, kind);
                    let old = whole(&doc, e, kind);
                    assert!(same(&new, &old), "seed {seed} in {units}: `{e}` gives {new:?}, every parameter evaluated gives {old:?}");
                    if new.is_ok() {
                        values += 1;
                    } else {
                        errors += 1;
                    }
                }
            }
        }
    }
    assert!(values > 200 && errors > 200, "{values} values, {errors} errors");
}

/// The time of a field naming a parameter of a large design, evaluated as on every frame.
/// `cargo test -p solidcraft-doc --lib -- param_lookup_tests::time_a_field_naming_a_parameter --ignored --nocapture`
#[test]
#[ignore = "timing, run by hand"]
fn time_a_field_naming_a_parameter() {
    let mut doc = Document::new("Large");
    doc.params = (0..3000).map(|i| param(&format!("p{i}"), &format!("{} mm", i % 97 + 1), "mm")).collect();
    for i in 0..400 {
        let (length, width) = (format!("p{i} + 1"), format!("p{}", i + 1));
        let (l, w, h) = (format!("l{i}"), format!("w{i}"), format!("h{i}"));
        named_box(&mut doc, [&length, &width, "5"], &[&l, &w, &h]);
    }
    let frames = 500;
    for (label, driven) in [("no driven dimension", false), ("a driven dimension", true)] {
        if driven {
            driven_sketch(&mut doc, "late", None);
            named_box(&mut doc, ["late + p9", "30", "5"], &["after", "", ""]);
        }
        let expected = whole(&doc, "l12 * 2 + p40", Kind::Length).unwrap();
        let started = std::time::Instant::now();
        for _ in 0..frames {
            assert_eq!(doc.eval("l12 * 2 + p40", Kind::Length).unwrap().to_bits(), expected.to_bits());
        }
        let per_call = started.elapsed().as_secs_f64() * 1e6 / f64::from(frames);
        println!("PERF field naming a parameter, {label}, 3000 parameters and 1200 named inputs: {per_call:.1} us per call");
    }
}
