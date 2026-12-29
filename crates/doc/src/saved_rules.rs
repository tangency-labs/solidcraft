//! Which result rules a feature is made by ([`solidcraft_kernel::result_rules`]), as its `rules`
//! save them.
//!
//! A change to the kernel that gives another result for the same input would change a saved design
//! where it is rebuilt or edited. As a rule it doesn't: a feature made since names the rule, and one
//! that doesn't name it is built as before. To add one: a [`Rule`] with its name, its row in
//! [`TABLE`] in the change that also asks for it (`result_rules::has`), and a note in
//! `format/pending/`. A row without the code would mark features built the old way as new.

use solidcraft_kernel::result_rules::{Rule, Rules};

use crate::{Feature, FeatureKind};

/// A rule and the features it may change the result of: these save it. One it could reach that is
/// missing here is built as before the rule, also when new.
type Row = (Rule, fn(&FeatureKind) -> bool);

const TABLE: &[Row] = &[(Rule::ExtendAlongLines, measures_along_faces), (Rule::ExtendFollowsEdges, extends_sheets)];

/// The features that extend a sheet or inset one, or may ([`extends_sheets`]). Not a sketch: each of its
/// offset curves on a face says it for itself (`LinkSource::FaceOffset`), so one added to a saved sketch
/// is as new beside those it has.
pub(crate) fn measures_along_faces(kind: &FeatureKind) -> bool {
    extends_sheets(kind) || matches!(kind, FeatureKind::SurfaceInset { .. })
}

/// The features that extend a sheet, or may: whether one does is up to its own fields and the shape. An
/// inset doesn't: it has no picked edge to follow ([`Rule::ExtendFollowsEdges`]).
fn extends_sheets(kind: &FeatureKind) -> bool {
    matches!(
        kind,
        FeatureKind::SurfaceExtend { .. }
            | FeatureKind::SurfaceTrim { .. }
            | FeatureKind::SurfaceFillet { .. }
            | FeatureKind::SurfaceChamfer { .. }
            | FeatureKind::SurfaceMidsurface { .. }
    )
}

/// The rules a new feature of `kind` saves.
#[must_use]
pub fn of_new(kind: &FeatureKind) -> Vec<String> {
    new_in(TABLE, kind)
}

/// The rules of `old` once an edit makes it `kind`: the ones it has, so that it is built as it was
/// also when its picks change, and those of `kind` that could not reach it before, for which it is
/// as new (a Trim by a plane that is given a face). One edited out of an older rule's reach (that Trim
/// saved with a face, given a plane) notes it, so that it is built as it was once the face is back.
#[must_use]
pub fn after_edit(old: &Feature, kind: &FeatureKind) -> Vec<String> {
    after_edit_in(TABLE, old, kind)
}

/// The rules `f` is built by, where the evaluator builds it and where a pattern or mirror builds it
/// again: each source goes by its own.
pub(crate) fn built_by(f: &Feature) -> Rules {
    Rule::ALL.into_iter().filter(|rule| names_it(f, *rule)).collect()
}

/// The features of `d`, a design last saved by 0.76.0 or a build since, from before features named their
/// rules, name the one 0.76.0 had already: it followed the edges picked ([`Rule::ExtendFollowsEdges`]),
/// where releases before it took the edge nearest each point by then, and it saves the same picks. Which
/// of the two a feature is built by, only the design's format tells.
pub(crate) fn mark_followed_edges(d: &mut crate::Document) {
    for f in d.features.iter_mut().filter(|f| extends_sheets(&f.kind)) {
        if !names_it(f, Rule::ExtendFollowsEdges) {
            f.rules.push(Rule::ExtendFollowsEdges.name().to_owned());
        }
    }
}

fn new_in(table: &[Row], kind: &FeatureKind) -> Vec<String> {
    table.iter().filter(|(_, reaches)| reaches(kind)).map(|(rule, _)| rule.name().to_owned()).collect()
}

fn after_edit_in(table: &[Row], old: &Feature, kind: &FeatureKind) -> Vec<String> {
    let mut names = old.rules.clone();
    for (rule, reaches) in table {
        let without = format!("without_{}", rule.name());
        if names_it(old, *rule) || names.contains(&without) {
            continue;
        }
        match (reaches(&old.kind), reaches(kind)) {
            (false, true) => names.push(rule.name().to_owned()),
            (true, false) => names.push(without),
            _ => {}
        }
    }
    names
}

fn names_it(f: &Feature, rule: Rule) -> bool {
    f.rules.iter().any(|name| name == rule.name())
}

/// What the evaluator built, for the tests of the rules it built it by.
#[cfg(test)]
pub(crate) mod built {
    use std::sync::Mutex;

    use super::{Feature, Rule};

    /// Features whose name starts with this are noted: other tests run beside.
    pub const NOTED: &str = "Noted by its rules";
    static NOTES: Mutex<Vec<(What, String, [bool; Rule::ALL.len()])>> = Mutex::new(Vec::new());

    /// What of a feature is built. (Not every feature is made from its tools: a box that is a body of
    /// its own is not, while a copy of it is.)
    #[derive(Clone, Copy, PartialEq)]
    pub enum What {
        /// The feature itself, in its place in the design.
        Feature,
        /// Its tools, as for a copy of it.
        Tools,
    }

    /// `what` of `f` is being built by the rules this thread holds.
    pub fn note(f: &Feature, what: What) {
        if f.name.starts_with(NOTED) {
            NOTES.lock().unwrap().push((what, f.name.clone(), Rule::ALL.map(solidcraft_kernel::result_rules::has)));
        }
    }

    /// The features of which `what` was built since the last call, each with which rules it was built
    /// by, in no order. What else was noted is dropped.
    pub fn taken(what: What) -> std::collections::BTreeSet<(String, [bool; Rule::ALL.len()])> {
        NOTES.lock().unwrap().drain(..).filter(|(of, ..)| *of == what).map(|(_, name, by)| (name, by)).collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{Document, Model};

    /// Boxes by the one rule, cylinders and spheres by the other.
    const ROWS: &[Row] = &[
        (Rule::FlatToolReach, |kind| matches!(kind, FeatureKind::Box { .. })),
        (Rule::ExtendAlongLines, |kind| matches!(kind, FeatureKind::Cylinder { .. } | FeatureKind::Sphere { .. })),
    ];
    const FLAT: &str = "flat_tool_reach";
    const LINES: &str = "extend_along_lines";

    fn block() -> Value {
        json!({"type": "box", "corner": [0, 0, 0], "length": "10", "width": "20", "height": "30"})
    }

    fn ball() -> Value {
        json!({"type": "sphere", "center": [0, 0, 0], "radius": "3"})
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
        assert_eq!(after_edit_in(ROWS, older, &ball.kind), ["without_flat_tool_reach", LINES]);
        assert_eq!(after_edit_in(ROWS, newer, &ball.kind), [FLAT, "a_rule_of_tomorrow", LINES]);
    }

    /// Edited out of the rule's reach and back, an older feature is still built as it was.
    #[test]
    fn an_older_feature_edited_away_and_back_stays_older() {
        let mut doc = saved(&[(block(), &[]), (ball(), &[LINES]), (ball(), &[])]);
        let (box_kind, ball_kind) = (doc.features[0].kind.clone(), doc.features[1].kind.clone());
        let mut edit = |i: usize, kind: &FeatureKind| {
            let f = &mut doc.features[i];
            f.rules = after_edit_in(ROWS, f, kind);
            f.kind = kind.clone();
            [Rule::FlatToolReach, Rule::ExtendAlongLines].map(|rule| built_by(f).has(rule))
        };
        assert_eq!(edit(0, &ball_kind), [false, true]);
        assert_eq!(edit(0, &box_kind), [false, true], "the box is as it was");
        assert_eq!(edit(0, &ball_kind), [false, true]);
        assert_eq!(edit(1, &box_kind), [true, true]);
        assert_eq!(edit(1, &ball_kind), [true, true], "a new one has both");
        assert_eq!(edit(2, &box_kind), [true, false]);
        assert_eq!(edit(2, &ball_kind), [true, false], "the ball is as it was");
        assert_eq!(doc.features[0].rules, ["without_flat_tool_reach", LINES]);
    }

    /// A new inset goes by the geodesics an extension does; a sketch doesn't, as each of its offset
    /// curves says it for itself.
    #[test]
    fn an_inset_saves_the_rule_and_a_sketch_does_not() {
        let kind = |v: Value| -> FeatureKind { serde_json::from_value(v).unwrap() };
        let inset = kind(json!({"type": "surface_inset", "body": "Wall", "distance": "3", "keep": [[0, 0, 0]]}));
        assert_eq!(of_new(&inset), [LINES]);
        let sketch = kind(json!({"type": "sketch", "plane": {"type": "origin", "name": "XY"},
            "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}], "curves": [], "constraints": []}}));
        assert!(of_new(&sketch).is_empty());
    }

    /// Copies are built by the rules of the feature they copy: in a pattern and a mirror, in a pattern
    /// and a mirror of those, beside a source with other rules, and beside a suppressed one.
    #[test]
    fn copies_are_built_by_the_rules_of_their_own_source() {
        let mut doc = saved(&[(block(), &[]), (block(), &[FLAT]), (ball(), &[LINES, "a_rule_of_tomorrow"])]);
        for (f, name) in doc.features.iter_mut().zip(["older", "flat", "lines"]) {
            f.name = format!("{} {name}", built::NOTED);
        }
        let rules_of = |names: &[&str]| -> std::collections::BTreeSet<(String, [bool; Rule::ALL.len()])> {
            let by = |name: &str| if name == "older" { [false; 3] } else { [name == "flat", name == "lines", false] };
            names.iter().map(|name| (format!("{} {name}", built::NOTED), by(name))).collect()
        };
        let mut model = Model::new();
        model.evaluate(&doc);
        assert_eq!(built::taken(built::What::Feature), rules_of(&["older", "flat", "lines"]), "the features themselves");
        let pattern = |features: &[u64], y: f64| {
            json!({"type": "pattern", "features": features, "bodies": [],
                "pattern": {"type": "circular", "angle": "360 deg", "axis": [0.0, 0.0, 1.0], "count": "3", "origin": [0.0, y, 0.0]}})
        };
        let mirror = |features: &[u64], x: f64| {
            json!({"type": "mirror", "features": features,
                "plane": {"type": "custom", "plane": {"origin": [x, 0.0, 0.0], "x_dir": [0.0, 1.0, 0.0], "y_dir": [0.0, 0.0, 1.0]}}})
        };
        let mut add = |kind: Value, suppressed: Option<u64>, want: &[&str], what: &str| {
            for f in &mut doc.features {
                f.suppressed = Some(f.id) == suppressed;
            }
            model.evaluate(&doc);
            let _ = built::taken(built::What::Tools);
            let id = doc.add_feature(serde_json::from_value(kind).unwrap(), None).unwrap();
            model.evaluate(&doc);
            let failed: Vec<String> = model.results.iter().filter_map(|r| r.error.as_ref().map(ToString::to_string)).collect();
            assert!(failed.is_empty(), "{what}: {failed:?}");
            assert_eq!(built::taken(built::What::Tools), rules_of(want), "{what}");
            id
        };
        let all: &[&str] = &["older", "flat", "lines"];
        let p = add(pattern(&[1, 2, 3], -100.0), None, all, "a pattern of old and new features");
        let m = add(mirror(&[1, 2, 3], 500.0), None, all, "a mirror of them");
        add(pattern(&[p], -2000.0), None, all, "a pattern of the pattern");
        add(mirror(&[p], 5000.0), None, all, "a mirror of the pattern");
        add(pattern(&[m], -9000.0), None, all, "a pattern of the mirror");
        add(mirror(&[1, 2], 20000.0), Some(1), &["flat"], "a mirror with the old source suppressed");
        add(pattern(&[1, 3], -70000.0), Some(1), &["lines"], "a pattern with the old source suppressed");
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
