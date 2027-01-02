use super::*;
use serde_json::json;

/// The app's error, as an app has one.
#[derive(Debug, PartialEq)]
struct AppError(String);

impl From<FormatError> for AppError {
    fn from(e: FormatError) -> Self {
        AppError(e.to_string())
    }
}

/// Each step appends its name to the file's `log`, so the order steps ran in can be read back.
fn log(v: &mut Value, step: &str) {
    if let Some(list) = v.get_mut("log").and_then(Value::as_array_mut) {
        list.push(json!(step));
    }
}

const HAND: [Step<AppError>; 2] = [
    |v| {
        log(v, "1to2");
        Ok(())
    },
    |v| {
        log(v, "2to3");
        Ok(())
    },
];
const V4: [Part<AppError>; 2] = [
    Part {
        name: "a",
        step: Some(|v| {
            log(v, "a");
            Ok(())
        }),
        each_feature: None,
        text_step: None,
    },
    Part { name: "b", step: None, each_feature: None, text_step: None },
];
const V5: [Part<AppError>; 1] = [Part {
    name: "c",
    step: Some(|v| {
        log(v, "c");
        Ok(())
    }),
    each_feature: None,
    text_step: None,
}];
const FOLDED: [(u32, &[Part<AppError>]); 2] = [(4, &V4), (5, &V5)];
const PENDING: [Part<AppError>; 2] = [
    Part {
        name: "d",
        step: Some(|v| {
            log(v, "d");
            Ok(())
        }),
        each_feature: None,
        text_step: None,
    },
    Part {
        name: "e",
        step: Some(|v| {
            log(v, "e");
            Ok(())
        }),
        each_feature: None,
        text_step: None,
    },
];
const ALIASES: [Alias; 1] = [Alias { format: 5, name: "old-c", known_as: "c" }];

/// Format 1 untagged; hand steps to 3; folded 4 and 5; pending changes make 6.
const FAMILY: Family<'static, AppError> = Family {
    app: "App",
    noun: "design",
    prefix: "app/",
    legacy_prefix: Some("old/"),
    untagged: Some(1),
    aliases: &ALIASES,
    formats: Formats { hand: &HAND, folded: &FOLDED, pending: &PENDING },
    read: |text| serde_json::from_str(text).map_err(|e| AppError(e.to_string())),
};

fn steps_run(version: u32, applied: Option<&[String]>) -> Vec<String> {
    let mut v = json!({"log": []});
    FAMILY.upgrade(&mut v, version, applied).unwrap();
    v["log"].as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
}

#[test]
fn tags_and_numbers() {
    assert_eq!(FAMILY.current(), 6);
    assert_eq!(FAMILY.format_string(6), "app/6");
    assert_eq!(FAMILY.version_of("app/4"), Some(4));
    assert_eq!(FAMILY.version_of("old/3"), Some(3), "the legacy tag is read");
    assert_eq!(FAMILY.version_of("other/3"), None);
    assert_eq!(FAMILY.pending_names(), vec!["d".to_string(), "e".to_string()]);
    let made_of_changes: Vec<u32> = (0..=7).filter(|&v| FAMILY.has_changes(v)).collect();
    assert_eq!(made_of_changes, [4, 5, 6], "the folded formats and the pending one");
}

#[test]
fn a_file_is_taken_apart_or_refused_with_the_apps_words() {
    let mut v = json!({"format": "app/6", "format_pending": ["d"], "x": 1});
    assert_eq!(FAMILY.take_version(&mut v), Ok((6, Some(vec!["d".to_string()]))));
    assert!(v.get("format_pending").is_none(), "taken out");
    assert_eq!(FAMILY.take_version(&mut json!({})), Ok((1, None)), "untagged");
    let refused = |mut v: Value| FAMILY.take_version(&mut v).unwrap_err().0;
    assert_eq!(refused(json!([])), "not a App design (expected a JSON object)");
    assert_eq!(refused(json!({"format": "other/2"})), "not a App design (format `other/2`)");
    assert_eq!(refused(json!({"format": 2})), "not a App design (format is not a string)");
    assert_eq!(refused(json!({"format": "app/0"})), "not a App design (format 0)");
    assert_eq!(refused(json!({"format": "app/2", "format_pending": [1]})), "damaged design: `format_pending` is not a short list of names");
}

#[test]
fn every_step_runs_once_in_order() {
    assert_eq!(steps_run(1, None), ["1to2", "2to3", "a", "c", "d", "e"]);
    assert_eq!(steps_run(4, None), ["c", "d", "e"]);
    assert_eq!(steps_run(6, None), Vec::<String>::new());
    // A file written while `d` was pending has it: only `e` runs.
    assert_eq!(steps_run(6, Some(&["d".to_string()])), ["e"]);
    // A file of format 5 written while `c` was still pending, without it: `c` runs first.
    assert_eq!(steps_run(5, Some(&[])), ["c", "d", "e"]);
    // Under its other spelling `c` counts as had.
    assert_eq!(steps_run(5, Some(&["old-c".to_string()])), ["d", "e"]);
    // A list beside a hand-written format means nothing.
    assert_eq!(steps_run(2, Some(&["d".to_string()])), ["2to3", "a", "c", "d", "e"]);
    let mut v = json!({});
    assert_eq!(FAMILY.upgrade(&mut v, 0, None), Err(AppError("not a App design (format 0)".into())));
}

#[test]
fn a_file_is_upgraded_a_feature_at_a_time_only_when_every_step_allows_it() {
    fn step(_: &mut Value) -> Result<(), AppError> {
        Ok(())
    }
    let each = |name, each_feature| Part::<AppError> { name, step: Some(step), each_feature, text_step: None };
    let pending = [each("d", Some(&["rails"])), Part { name: "e", step: None, each_feature: None, text_step: None }, each("f", Some(&["links"]))];
    let family = Family { formats: Formats { hand: &HAND, folded: &FOLDED, pending: &pending }, ..FAMILY };
    let words = |version, applied: Option<&[String]>| {
        family.each_feature_steps(version, applied).map(|steps| {
            let words = |step| match step {
                PartStep::Feature(_, words) | PartStep::Text(_, words) => words,
            };
            steps.into_iter().flat_map(words).copied().collect::<Vec<_>>()
        })
    };
    assert_eq!(words(5, None), Some(vec!["rails", "links"]), "in the order they run");
    assert_eq!(words(6, Some(&["d".to_string()])), Some(vec!["links"]));
    assert_eq!(words(6, None), Some(Vec::new()), "nothing to do");
    assert_eq!(words(4, None), None, "`c` may look anywhere");
    assert_eq!(words(2, None), None, "so may a hand-written step");
}

#[test]
fn a_newer_file_is_told_by_its_number_or_an_unknown_change() {
    assert_eq!(FAMILY.newer(6, None), None);
    assert_eq!(FAMILY.newer(6, Some(&["d".to_string()])), None);
    assert_eq!(FAMILY.newer(7, None), Some(Newer { format: 7, reads_up_to: 6, unknown_changes: Vec::new() }));
    assert_eq!(FAMILY.newer(6, Some(&["z".to_string()])), Some(Newer { format: 6, reads_up_to: 6, unknown_changes: vec!["z".to_string()] }));
    assert_eq!(FAMILY.newer(5, Some(&["old-c".to_string()])), None, "an alias of a known change");
    assert_eq!(FAMILY.newer(4, Some(&["old-c".to_string()])), Some(Newer { format: 4, reads_up_to: 6, unknown_changes: vec!["old-c".to_string()] }));
    assert_eq!(FAMILY.newer(2, Some(&["z".to_string()])), None, "a list beside a hand-written format means nothing");
}

/// A release (nothing pending) writes the names of its last format's changes, so a build from before it,
/// with the same number and fewer changes, tells its file from its own.
#[test]
fn a_releases_file_is_newer_to_the_builds_before_it() {
    let folded: [(u32, &[Part<AppError>]); 3] = [(4, &V4), (5, &V5), (6, &PENDING)];
    let release = Family { formats: Formats { hand: &HAND, folded: &folded, pending: &[] }, ..FAMILY };
    // Only `d` had landed in the build before it; `f` lands after it.
    let changes = PENDING;
    let before = Family { formats: Formats { hand: &HAND, folded: &FOLDED, pending: &changes[..1] }, ..FAMILY };
    let last = Family { formats: Formats { hand: &HAND, folded: &FOLDED, pending: &[] }, ..FAMILY };
    let names = release.pending_names();
    assert_eq!((release.current(), before.current(), last.current()), (6, 6, 5));
    assert_eq!(names, ["d", "e"]);
    let newer =
        |reads_up_to, unknown: &[&str]| Some(Newer { format: 6, reads_up_to, unknown_changes: unknown.iter().map(|n| (*n).into()).collect() });
    assert_eq!(before.newer(6, Some(&names)), newer(6, &["e"]));
    assert_eq!(before.newer(6, None), None, "without the list it looks like its own");
    assert_eq!(last.newer(6, Some(&names)), newer(5, &["d", "e"]));

    // The release, and the builds after it, read the file with the list as they do one without.
    let f = [Part { name: "f", ..V5[0] }];
    let later = Family { formats: Formats { hand: &HAND, folded: &folded, pending: &f }, ..FAMILY };
    for build in [&release, &later] {
        assert_eq!(build.newer(6, Some(&names)), None);
        for version in [5, 6] {
            let applied = if version == 6 { names.clone() } else { last.pending_names() };
            let ran = |applied: Option<&[String]>| {
                let mut v = json!({"log": []});
                build.upgrade(&mut v, version, applied).unwrap();
                v["log"].clone()
            };
            assert_eq!(ran(Some(&applied)), ran(None), "{version}");
            for name in ["a", "c", "d", "e", "f"] {
                assert_eq!(build.predates_change(version, Some(&applied), name), build.predates_change(version, None, name), "{version} {name}");
            }
        }
    }
    assert!(!release.needs_upgrade(6, Some(&names)));
    // What the build before saved still gets the change it lacks.
    assert!(release.runs_change(6, Some(&before.pending_names()), "e") && !release.runs_change(6, Some(&before.pending_names()), "d"));
    // A family with only hand-written steps, or none, has no names to write.
    assert!(Family { formats: Formats { hand: &HAND, folded: &[], pending: &[] }, ..FAMILY }.pending_names().is_empty());
}

/// `runs_change` says of each change exactly whether `upgrade` runs its step: for every format,
/// with no list, an empty one, one naming a change and one naming it by its other spelling.
#[test]
fn runs_change_agrees_with_upgrade() {
    let lists: [Option<Vec<String>>; 5] =
        [None, Some(vec![]), Some(vec!["c".into()]), Some(vec!["old-c".into()]), Some(vec!["d".into(), "e".into()])];
    for version in 1..=7 {
        for list in &lists {
            let applied = list.as_deref();
            let ran = if version <= 6 { steps_run(version, applied) } else { Vec::new() };
            for name in ["a", "b", "c", "d", "e", "z"] {
                assert_eq!(FAMILY.runs_change(version, applied, name), ran.iter().any(|s| s == name), "{version} {list:?} {name}");
            }
        }
    }
    assert!(!FAMILY.runs_change(0, None, "a"), "format 0 runs nothing");
}

/// A file from before a change is told by its format or the changes it lists, though the change
/// (`b`, of format 4) has no step to run.
#[test]
fn a_change_without_a_step_is_missing_from_older_files() {
    let b = ["b".to_string()];
    let without = |version, applied| FAMILY.predates_change(version, applied, "b");
    assert!(without(1, None) && without(3, None), "older formats");
    assert!(without(4, Some(&[])) && !without(4, Some(&b)), "saved while the changes of format 4 were pending");
    assert!(!without(4, None) && !without(5, None) && !without(6, Some(&[])), "saved with it");
    assert!(!FAMILY.runs_change(3, None, "b"), "it has no step");
}

/// A step that takes a file's text runs at its place among the others, for a file held whole too, and doesn't
/// need one held whole.
#[test]
fn a_step_on_the_text_runs_in_its_place() {
    fn before(v: &mut Value) -> Result<(), AppError> {
        log(v, "before");
        Ok(())
    }
    fn after(v: &mut Value) -> Result<(), AppError> {
        log(v, "after");
        Ok(())
    }
    fn on_text(text: &str, applied: Option<&[String]>) -> Result<Option<String>, AppError> {
        assert!(applied.is_none());
        Ok(text.contains("before").then(|| text.replace("before", "seen")))
    }
    let part = |name, step| Part::<AppError> { name, step, each_feature: Some(&["x"]), text_step: None };
    let text = Part { text_step: Some((on_text as TextStep<AppError>, &["before"])), each_feature: None, ..part("b", None) };
    let pending = [part("a", Some(before as Step<AppError>)), text, part("c", Some(after))];
    let family = Family { formats: Formats { hand: &HAND, folded: &FOLDED, pending: &pending }, ..FAMILY };
    let mut v = json!({"log": []});
    family.upgrade(&mut v, 5, None).unwrap();
    assert_eq!(v["log"], json!(["seen", "after"]));
    assert!(family.needs_upgrade(6, Some(&["a".to_string(), "c".to_string()])));
    let steps = family.each_feature_steps(5, None).unwrap();
    assert!(matches!(steps.as_slice(), [PartStep::Feature(..), PartStep::Text(..), PartStep::Feature(..)]));
}
