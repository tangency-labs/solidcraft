//! `Document::prune_model_params` and `Document::referenced_names` against the former code, which
//! collected the referenced names in a `Vec<String>` and searched it once per model parameter,
//! and what the lookups cost.

use std::cell::Cell;
use std::collections::HashSet;

use crate::{Document, Param};

thread_local! {
    static LOOKUPS: Cell<usize> = const { Cell::new(0) };
}

/// One membership test of a model parameter in the referenced names.
pub(crate) fn count_lookup() {
    LOOKUPS.with(|c| c.set(c.get() + 1));
}

fn lookups_during(f: impl FnOnce()) -> usize {
    LOOKUPS.with(|c| c.set(0));
    f();
    LOOKUPS.with(Cell::get)
}

/// The former `Document::referenced_names`, as it was before it returned a set: every name in
/// the order it is met, duplicates included.
fn old_referenced_names(doc: &Document) -> Vec<String> {
    let mut used: Vec<String> = Vec::new();
    for rule in &doc.configs.rules {
        used.extend(rule.parameter_references());
    }
    for (index, column) in doc.configs.columns.iter().enumerate() {
        if let crate::config::Column::Param(name) = column {
            used.push(name.clone());
            for row in &doc.configs.rows {
                if let Some(value) = row.cells.get(index) {
                    used.extend(crate::expr::references(value));
                }
            }
        }
    }
    for f in &doc.features {
        for e in f.kind.expressions() {
            used.extend(crate::expr::references(e));
        }
        if let crate::FeatureKind::Sketch { sketch, .. } = &f.kind {
            used.extend(sketch.dimension_params().into_iter().cloned());
            used.extend(sketch.text_exprs().into_iter().flat_map(|(_, e)| crate::expr::references(e)));
        }
        if let crate::FeatureKind::CapturePosition { joints, .. } = &f.kind {
            used.extend(joints.iter().flat_map(|cj| cj.exprs.iter().flatten()).flat_map(|e| crate::expr::references(e)));
        }
    }
    used.extend(doc.assembly.exprs().into_iter().flat_map(|(_, _, e)| crate::expr::references(e)));
    used.extend(doc.assembly.study_curve_exprs().into_iter().flat_map(crate::expr::references).filter(|name| name != "step" && name != "t"));
    for study in &doc.assembly.studies {
        for pk in &study.params {
            used.push(pk.name.clone());
            used.extend(crate::expr::references(&pk.value));
        }
    }
    for p in &doc.params {
        used.extend(crate::expr::references(&p.expr));
    }
    used
}

/// The former pruning: the former list of referenced names, searched once per model parameter.
/// Returns the names kept, in order, and the names compared.
fn old_prune(doc: &Document) -> (Vec<String>, usize) {
    let used = old_referenced_names(doc);
    let mut compared = 0;
    let mut kept = Vec::new();
    for p in &doc.params {
        if p.model {
            let at = used.iter().position(|u| u == &p.name);
            compared += at.map_or(used.len(), |i| i + 1);
            if at.is_none() {
                continue;
            }
        }
        kept.push(p.name.clone());
    }
    (kept, compared)
}

fn param(name: &str, expr: &str, model: bool) -> Param {
    Param { name: name.into(), expr: expr.into(), unit: String::new(), comment: String::new(), model }
}

fn assert_parity(doc: &Document) -> (usize, usize) {
    let (expected, compared) = old_prune(doc);
    let mut pruned = doc.clone();
    let lookups = lookups_during(|| pruned.prune_model_params());
    let got: Vec<&str> = pruned.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(got, expected.iter().map(String::as_str).collect::<Vec<_>>());
    (compared, lookups)
}

fn next(seed: &mut u64) -> usize {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (*seed >> 33) as usize
}

#[test]
fn random_documents_prune_like_the_list() {
    let mut seed = 0x5eed_u64;
    for _ in 0..200 {
        let mut doc = Document::default();
        let count = next(&mut seed) % 40;
        for i in 0..count {
            // Names collide on purpose (duplicates, one name a prefix of another).
            let name = format!("d{}", next(&mut seed) % 30);
            let expr = match next(&mut seed) % 4 {
                0 => String::new(),
                1 => format!("d{} + d{}", next(&mut seed) % 40, next(&mut seed) % 40),
                2 => format!("d{} * 2", next(&mut seed) % 40),
                _ => "12".to_string(),
            };
            doc.params.push(param(&name, &expr, !next(&mut seed).is_multiple_of(3) || i == 0));
        }
        assert_parity(&doc);
    }
}

#[test]
fn edge_cases_prune_like_the_list() {
    let mut doc = Document::default();
    doc.params.push(param("d1", "1", true));
    doc.params.push(param("d10", "1", true));
    doc.params.push(param("d1", "1", true));
    doc.params.push(param("D1", "1", true));
    doc.params.push(param("", "1", true));
    doc.params.push(param("self", "self + 1", true));
    doc.params.push(param("user", "d10 + 1", false));
    let (compared, lookups) = assert_parity(&doc);
    assert!(compared > 0);
    assert_eq!(lookups, 6);
    let mut pruned = doc.clone();
    pruned.prune_model_params();
    let names: Vec<&str> = pruned.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["d10", "self", "user"]);
    // Nothing to prune, and no parameter at all.
    assert_parity(&Document::default());
}

/// A document with a name in each place the referenced names are collected from: configuration
/// rules, configuration columns and cells, feature inputs, sketch dimensions and point
/// expressions, captured joint values, assembly expressions, motion study curves (without their
/// local `step` and `t`), study parameter keys and parameter expressions.
fn every_source() -> Document {
    use crate::config::{Column, ConfigRow, ConfigRule, RuleCondition, RuleEffect, RuleOperator};
    use crate::motion::{MotionStudy, StudyKey, StudyParamKey};
    let mut doc = Document::new("sources");
    doc.configs.rules.push(ConfigRule {
        id: "r".into(),
        name: "r".into(),
        enabled: true,
        length_unit: None,
        enforce_on_edit: false,
        condition: RuleCondition::Parameter { parameter: "rule_target".into(), operator: RuleOperator::Gt, expression: "rule_cond".into() },
        effect: RuleEffect::DriveParameter { parameter: "rule_driven".into(), expression: "rule_expr * 2".into() },
    });
    doc.configs.columns = vec![Column::Param("cfg_column".into())];
    let row = doc.allocate_id().unwrap();
    doc.configs.rows.push(std::sync::Arc::new(ConfigRow { id: row, name: "Default".into(), cells: vec!["cfg_cell * 3".into()] }));
    let kind = crate::FeatureKind::Box {
        corner: ["0".into(), "0".into(), "0".into()],
        length: "box_len".into(),
        width: "10".into(),
        height: "10".into(),
        operation: crate::Operation::NewBody,
        centred: false,
        turn: None,
    };
    doc.add_feature(kind, None).unwrap();
    let mut sketch = solidcraft_sketch::Sketch::new();
    let a = sketch.add_point(cad_values::Vec2::ZERO, None).unwrap();
    let b = sketch.add_point(cad_values::Vec2::new(30.0, 0.0), None).unwrap();
    let line = sketch.add_line_pts(a, b, None).unwrap();
    sketch.add_constraint(solidcraft_sketch::ConstraintKind::Length { l: line, value: 30.0 }, Some("sketch_dim".into())).unwrap();
    sketch.points[b].exprs = Some(Box::new(solidcraft_sketch::PointExprs { x: Some("sketch_x + 1".into()), y: None }));
    doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    let joints = vec![crate::CapturedJoint { joint: 77, values: vec![0.0], exprs: vec![Some("capture_joint".into())] }];
    doc.add_feature(crate::FeatureKind::CapturePosition { moves: Vec::new(), joints }, None).unwrap();
    doc.assembly.studies.push(MotionStudy {
        id: 1,
        name: "S".into(),
        steps: 10,
        keys: vec![StudyKey {
            joint: 1,
            index: 0,
            points: vec![(0.0, 0.0), (10.0, 40.0)],
            exprs: vec![Some("key_expr".into()), None],
            easings: Vec::new(),
            curves: vec![Some("curve_expr * t + step".into())],
        }],
        configs: Vec::new(),
        params: vec![StudyParamKey { step: 0, name: "study_target".into(), value: "study_value * 2".into() }],
    });
    // `rule_cond` a second time: the former list held it twice.
    doc.params.push(param("user", "param_ref + rule_cond", false));
    doc.params.push(param("sketch_dim", "30", true));
    doc.params.push(param("orphan", "1", true));
    doc
}

#[test]
fn every_source_is_collected_like_the_list() {
    let doc = every_source();
    let old = old_referenced_names(&doc);
    let new = doc.referenced_names();
    assert_eq!(new, old.iter().cloned().collect::<HashSet<String>>());
    assert!(old.len() > new.len(), "the former list held a duplicate: {old:?}");
    for name in [
        "rule_target",
        "rule_cond",
        "rule_driven",
        "rule_expr",
        "cfg_column",
        "cfg_cell",
        "box_len",
        "sketch_dim",
        "sketch_x",
        "capture_joint",
        "key_expr",
        "curve_expr",
        "study_target",
        "study_value",
        "param_ref",
    ] {
        assert!(new.contains(name), "`{name}` is missing from {new:?}");
    }
    for local in ["step", "t", "orphan"] {
        assert!(!new.contains(local), "`{local}` should not be referenced: {new:?}");
    }
    let (compared, lookups) = assert_parity(&doc);
    assert!(compared > 0);
    assert_eq!(lookups, 2);
    let mut pruned = doc.clone();
    pruned.prune_model_params();
    assert!(pruned.params.iter().any(|p| p.name == "sketch_dim"));
    assert!(!pruned.params.iter().any(|p| p.name == "orphan"));
}

/// A thread size and a text column's cell built from parameters keep them, as `param_users` lists
/// them; a cell that is only text names none (#41924).
#[test]
fn a_thread_size_and_built_text_keep_their_parameters() {
    use crate::config::{Column, ConfigRow};
    let mut doc = Document::new("built");
    for name in ["m", "k", "plain"] {
        doc.params.push(param(name, "6", true));
    }
    let hole = serde_json::json!({"type": "hole", "position": [0, 0, 0], "direction": [0, 0, -1], "diameter": "5", "thread": "'M' + number(m, 0)"});
    doc.add_feature(serde_json::from_value(hole).unwrap(), Some("Tap")).unwrap();
    doc.set_text_param("label", "L", None).unwrap();
    doc.configs.columns = vec![Column::Param("label".into())];
    for cell in ["'L' + number(k, 0)", "plain"] {
        let id = doc.allocate_id().unwrap();
        doc.configs.rows.push(std::sync::Arc::new(ConfigRow { id, name: cell.into(), cells: vec![cell.into()] }));
    }
    let users: Vec<usize> = ["m", "k", "plain"].iter().map(|name| doc.param_users(name).len()).collect();
    assert_eq!(users, [1, 1, 0]);
    doc.prune_model_params();
    let left: Vec<&str> = doc.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(left, ["m", "k"]);
}

fn realistic(model: usize) -> Document {
    let mut doc = Document::default();
    for i in 0..model {
        doc.params.push(param(&format!("d{i}"), "10", true));
    }
    // A user parameter keeps one model parameter in ten alive.
    for i in (0..model).step_by(10) {
        doc.params.push(param(&format!("u{i}"), &format!("d{i} + 1"), false));
    }
    doc
}

#[test]
fn lookups_drop_by_a_large_factor() {
    let (compared, lookups) = assert_parity(&realistic(600));
    assert_eq!(lookups, 600);
    assert!(compared > 20 * lookups, "{compared} names compared before, {lookups} lookups after");
}

/// The xN printed is a ratio of operations, not of time: names compared one by one in the former
/// list against membership tests in the set, each of which hashes the name. Building the list or
/// the set is not counted.
#[test]
#[ignore = "prints the counts"]
fn bench_prune_counts() {
    println!("| Scenario | Before | After | Operations ratio (not time) |");
    println!("|---|---|---|---|");
    for model in [100, 600, 2000] {
        let (compared, lookups) = assert_parity(&realistic(model));
        println!(
            "| {model} model params, 1 in 10 referenced | {compared} name comparisons | {lookups} set lookups | x{:.0} |",
            compared as f64 / lookups as f64
        );
    }
}
