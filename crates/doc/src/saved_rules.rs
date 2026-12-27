//! Which result rules a feature is made by ([`solidcraft_kernel::result_rules`]), as its `rules`
//! save them.
//!
//! A change to the kernel that gives another result for the same input would change a saved design
//! where it is rebuilt or edited. As a rule it doesn't: a feature made since names the rule, and one
//! that doesn't name it is built as before. To add one: a [`Rule`] with its name, its row in
//! [`TABLE`] in the change that also asks for it (`result_rules::has`), and a note in
//! `format/pending/`. A row without the code would mark features built the old way as new.

use solidcraft_kernel::result_rules::{Rule, Rules};

use crate::{Document, Feature, FeatureKind};

/// A rule and the features it may change the result of: these save it. One it could reach that is
/// missing here is built as before the rule, also when new.
type Row = (Rule, fn(&FeatureKind) -> bool);

const TABLE: &[Row] = &[(Rule::FlatToolReach, cuts_by_a_face)];

/// Which features [`Rule::FlatToolReach`] may reach: those whose bodies the kernel may cut by the
/// surface of a body's face, extended (`kernel::SplitTool::Face`). A face picked as the tool or as
/// the end to run to, the surfaces of a Mutual Trim or of a surface fillet or chamfer, and every
/// Extend, which is also checked against the surface it starts from.
fn cuts_by_a_face(kind: &FeatureKind) -> bool {
    match kind {
        FeatureKind::SurfaceExtend { .. } | FeatureKind::SurfaceFillet { .. } | FeatureKind::SurfaceChamfer { .. } => true,
        FeatureKind::SurfaceTrim { tool, with, .. } => tool.is_some() || with.is_some(),
        FeatureKind::SplitFace { tool, .. } => tool.is_some(),
        FeatureKind::Split { tool, tool_plane, .. } => tool.is_some() && !tool_plane,
        FeatureKind::Extrude { extent, .. } | FeatureKind::SurfaceExtrude { extent, .. } => extent.named_picks().contains(&true),
        FeatureKind::FrameTrim { to, .. } => to.iter().any(|t| matches!(t, crate::frame::TrimTarget::Surface { .. })),
        _ => false,
    }
}

/// The rules a new feature of `kind` saves.
#[must_use]
pub fn of_new(kind: &FeatureKind) -> Vec<String> {
    new_in(TABLE, kind)
}

/// The rules of `old` once an edit makes it `kind`: the ones it has, so that it is built as it was
/// also when its picks change, and those of `kind` that could not reach it before, for which it is
/// as new (a Trim by a plane that is given a face).
#[must_use]
pub fn after_edit(old: &Feature, kind: &FeatureKind) -> Vec<String> {
    after_edit_in(TABLE, old, kind)
}

/// The rules `f` is built by. A pattern or mirror of features builds its sources' steps again, so it
/// goes by a rule where every source the rule may reach does.
pub(crate) fn built_by(doc: &Document, f: &Feature) -> Rules {
    built_by_in(TABLE, doc, f)
}

fn new_in(table: &[Row], kind: &FeatureKind) -> Vec<String> {
    table.iter().filter(|(_, reaches)| reaches(kind)).map(|(rule, _)| rule.name().to_owned()).collect()
}

fn after_edit_in(table: &[Row], old: &Feature, kind: &FeatureKind) -> Vec<String> {
    let mut names = old.rules.clone();
    for (rule, reaches) in table {
        if reaches(kind) && !reaches(&old.kind) && !names_it(old, *rule) {
            names.push(rule.name().to_owned());
        }
    }
    names
}

fn built_by_in(table: &[Row], doc: &Document, f: &Feature) -> Rules {
    let (FeatureKind::Pattern { features, .. } | FeatureKind::Mirror { features, .. }) = &f.kind else {
        return Rule::ALL.into_iter().filter(|rule| names_it(f, *rule)).collect();
    };
    let of_all = |(rule, reaches): &&Row| {
        let mut reached = features.iter().filter_map(|id| doc.feature(id.0)).filter(|g| reaches(&g.kind)).peekable();
        reached.peek().is_some() && reached.all(|g| names_it(g, *rule))
    };
    table.iter().filter(of_all).map(|(rule, _)| *rule).collect()
}

fn names_it(f: &Feature, rule: Rule) -> bool {
    f.rules.iter().any(|name| name == rule.name())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{FeatureId, Model};

    /// Boxes by the one rule, cylinders and spheres by the other.
    const ROWS: &[Row] = &[
        (Rule::FlatToolReach, |kind| matches!(kind, FeatureKind::Box { .. })),
        (Rule::ExtendAlongLines, |kind| matches!(kind, FeatureKind::Cylinder { .. } | FeatureKind::Sphere { .. })),
    ];
    const FLAT: &str = "flat_tool_reach";
    const LINES: &str = "extend_along_lines";

    fn block() -> Value {
        json!({"type": "box", "corner": [0, 0, 0], "length": "10", "width": "20", "height": "30", "operation": "new"})
    }

    fn ball() -> Value {
        json!({"type": "sphere", "center": [0, 0, 0], "radius": "3", "operation": "new"})
    }

    /// A design of these features, each with the names it saves, opened from its file.
    fn saved(features: &[(Value, &[&str])]) -> Document {
        let mut file: Value = serde_json::from_str(&Document::new("A").to_json()).unwrap();
        let features = features.iter().enumerate().map(|(i, (kind, rules))| {
            let mut f = kind.clone();
            f["id"] = json!(i + 1);
            f["name"] = json!(format!("F{}", i + 1));
            if !rules.is_empty() {
                f["rules"] = json!(rules);
            }
            f
        });
        file["next_id"] = json!(features.len() + 1);
        file["features"] = features.collect();
        crate::format::read(&file.to_string()).unwrap()
    }

    #[test]
    fn a_new_feature_saves_the_rules_that_may_reach_it() {
        let doc = saved(&[(block(), &[]), (ball(), &[])]);
        let of: Vec<Vec<String>> = doc.features.iter().map(|f| new_in(ROWS, &f.kind)).collect();
        assert_eq!(of, [[FLAT], [LINES]]);
        // What this build saves, on every way a feature is added.
        let mut made = Document::new("B");
        let id = made.add_feature(doc.features[0].kind.clone(), None).unwrap();
        assert_eq!(made.feature(id).unwrap().rules, of_new(&doc.features[0].kind));
    }

    /// Opened and saved again, a design saved before the rules has none, and a name this build
    /// doesn't know stays, on a sketch too, which is read in a way of its own.
    #[test]
    fn a_saved_feature_keeps_the_names_it_has() {
        let plane = crate::PlaneRef::Origin { name: "XY".into() };
        let sketch = serde_json::to_value(FeatureKind::Sketch { plane, sketch: solidcraft_sketch::Sketch::new() }).unwrap();
        let doc = saved(&[(block(), &[]), (block(), &[FLAT, "a_rule_of_tomorrow"]), (sketch.clone(), &["a_rule_of_tomorrow"]), (sketch, &[])]);
        let want: [&[&str]; 4] = [&[], &[FLAT, "a_rule_of_tomorrow"], &["a_rule_of_tomorrow"], &[]];
        assert!(doc.features.iter().zip(want).all(|(f, want)| f.rules == want), "{:?}", doc.features);
        let again: Value = serde_json::from_str(&doc.to_json()).unwrap();
        let has: Vec<bool> = again["features"].as_array().unwrap().iter().map(|f| f.get("rules").is_some()).collect();
        assert_eq!(has, [false, true, true, false]);
        assert_eq!(crate::format::read(&doc.to_json()).unwrap().features, doc.features);
    }

    #[test]
    fn an_edit_keeps_the_rules_and_adds_one_that_could_not_reach_the_feature_before() {
        let doc = saved(&[(block(), &[]), (block(), &[FLAT, "a_rule_of_tomorrow"]), (ball(), &[])]);
        let [older, newer, ball] = doc.features.as_slice() else { panic!("three features") };
        let mut taller = older.kind.clone();
        if let FeatureKind::Box { height, .. } = &mut taller {
            *height = "40".into();
        }
        assert!(after_edit_in(ROWS, older, &taller).is_empty());
        assert_eq!(after_edit_in(ROWS, newer, &taller), [FLAT, "a_rule_of_tomorrow"]);
        assert_eq!(after_edit_in(ROWS, older, &ball.kind), [LINES]);
        assert_eq!(after_edit_in(ROWS, newer, &ball.kind), [FLAT, "a_rule_of_tomorrow", LINES]);
    }

    #[test]
    fn a_feature_is_built_by_its_rules_and_a_pattern_by_those_of_all_its_sources() {
        let mut doc = saved(&[(block(), &[]), (block(), &[FLAT]), (ball(), &[LINES, "a_rule_of_tomorrow"])]);
        let by = |doc: &Document, i: usize| Rule::ALL.map(|rule| built_by_in(ROWS, doc, &doc.features[i]).has(rule));
        assert_eq!([0, 1, 2].map(|i| by(&doc, i)), [[false, false], [true, false], [false, true]]);
        for (sources, want) in [(vec![2, 3], [true, true]), (vec![1, 2], [false, false]), (vec![3], [false, true])] {
            let features: Vec<FeatureId> = sources.into_iter().map(FeatureId).collect();
            let mirror = json!({"type": "mirror", "plane": {"type": "origin", "name": "YZ"}, "features": features});
            let id = doc.add_feature(serde_json::from_value(mirror).unwrap(), None).unwrap();
            assert_eq!(by(&doc, doc.feature_index(id).unwrap()), want);
        }
    }

    /// The result of a feature built by one rule never answers for the same feature built by
    /// another, or by none; set back, its first one does.
    #[test]
    fn features_of_other_rules_share_no_cached_result() {
        let mut doc = saved(&[(block(), &[])]);
        let mut model = Model::new();
        for rules in [&[] as &[&str], &[FLAT], &[LINES], &[FLAT, LINES]] {
            doc.features[0].rules = rules.iter().map(|r| (*r).to_owned()).collect();
            model.evaluate(&doc);
            assert_eq!(model.last_recomputed, 1, "{rules:?}");
            model.evaluate(&doc);
            assert_eq!(model.last_recomputed, 0, "{rules:?} again");
        }
        doc.features[0].rules.clear();
        model.evaluate(&doc);
        assert_eq!(model.last_recomputed, 0, "as first saved");
    }
}
