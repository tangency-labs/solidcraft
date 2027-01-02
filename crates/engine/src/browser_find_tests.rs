//! Finding things in the browser by name: `browser_find` and `browser.find` (#1413).

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use solidcraft_derive::json;

use crate::browser_find::{Kind, MAX_PATTERN_CHARS, Pattern, find, find_within};
use crate::{Sel, Session};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn pattern(text: &str) -> Pattern {
    Pattern::new(text).unwrap_or_else(|| panic!("`{text}` is a pattern"))
}

/// A base plate with a sketch and a construction plane; two columns, each with two M20 bolts;
/// two more bolts and a washer on the plate, the washer held by a joint.
fn assembly() -> Session {
    let mut s = Session::default();
    let script = json!({"commands": [
        {"command": "solid.box", "params": {"length": 420, "width": 120, "height": 10, "corner": [-60, -40, -10], "body_name": "Base plate", "name": "Shape A"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Bolt holes"}},
        {"command": "sketch.circle.center", "params": {"center": [40, 20], "diameter": 22}},
        {"command": "sketch.finish", "params": {}},
        {"command": "construct.plane.offset", "params": {"base": "XY", "offset": 150, "name": "Bolt line"}},
        {"command": "component.create", "params": {"name": "Column"}},
        {"command": "solid.box", "params": {"length": 40, "width": 40, "height": 300, "corner": [0, 0, 0], "body_name": "Column web", "name": "Shape B"}},
        {"command": "component.create", "params": {"name": "Bolt M20", "parent": "Column"}},
        {"command": "solid.cylinder", "params": {"radius": 10, "height": 80, "base": [20, -20, 80], "axis": "Y", "body_name": "Bolt shank", "name": "Shape C"}},
        {"command": "component.activate", "params": {"component": "Column"}},
        {"command": "occurrence.copy", "params": {"component": "Bolt M20", "translate": [0, 0, 120]}},
        {"command": "component.activate", "params": {"component": "root"}},
        {"command": "occurrence.copy", "params": {"component": "Column", "translate": [300, 0, 0]}},
        {"command": "occurrence.copy", "params": {"component": "Bolt M20", "parent": "root", "translate": [150, 0, -60]}},
        {"command": "occurrence.copy", "params": {"component": "Bolt M20", "parent": "root", "translate": [190, 0, -60]}},
        {"command": "component.create", "params": {"name": "Washer M20"}},
        {"command": "solid.cylinder", "params": {"radius": 18, "height": 3, "base": [20, -23, 80], "axis": "Y", "body_name": "Washer", "name": "Shape D"}},
        {"command": "component.activate", "params": {"component": "root"}}
    ]});
    if let Err(e) = s.run_script(&script) {
        panic!("assembly: {e}");
    }
    let washer = occurrence(&s, 0, "Washer M20:1");
    let bolt = occurrence(&s, 0, "Bolt M20:3");
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": bolt, "b": washer, "name": "Washer seat"}));
    s
}

/// The occurrence called `name` placed in `parent`.
fn occurrence(s: &Session, parent: u64, name: &str) -> u64 {
    s.doc.occurrences.iter().find(|o| o.parent == parent && o.name == name).map(|o| o.id).unwrap_or_else(|| panic!("no {name} in {parent}"))
}

fn names(s: &Session, text: &str, kinds: &[Kind]) -> Vec<(Kind, String, Vec<u64>)> {
    find(s, Pattern::new(text).as_ref(), kinds).found.into_iter().map(|f| (f.kind, f.name, f.path)).collect()
}

#[test]
fn plain_text_is_found_anywhere_in_a_name_ignoring_case() {
    let p = pattern("  bOlT m2 ");
    assert!(p.matches("Bolt M20:3"));
    assert!(p.matches("Long BOLT M2 thread"));
    assert!(!p.matches("Bolt  M20"));
    assert!(!p.matches("Bol"));
    // Non-ASCII letters fold too.
    assert!(pattern("ÉCROU").matches("petit écrou"));
    assert!(pattern("болт").matches("БОЛТ М20"));
}

/// The part of a name the text matched, which the browser emphasises (#1634): wherever it is and
/// whatever its case. A wildcard pattern matches the whole name, so it marks no part.
#[test]
fn the_matched_part_of_a_name_is_marked() {
    let span = |text: &str, name: &str| Pattern::new(text).and_then(|p| p.span(name));
    assert_eq!(span("m20", "Bolt M20:1"), Some(5..8));
    assert_eq!(span("BOLT", "Bolt M20:1"), Some(0..4));
    assert_eq!(span("é", "Café É"), Some(3..5), "the first match, in bytes of the name");
    // A character whose lower case is longer (İ is i and a combining dot) still marks whole characters.
    assert_eq!(span("x", "İx"), Some(2..3));
    // One character that spells two (क़) is marked whole for a search of its first.
    assert_eq!(span("\u{915}", "\u{958}"), Some(0..3));
    // An accent that composes with its letter past a cedilla typed between them.
    assert_eq!(span("a\u{327}\u{301}", "a\u{327}\u{301}"), Some(0..5));
    // Marks that Unicode reorders stay with their letter, and nothing after them is taken along.
    assert_eq!(span("\u{327}\u{301}", "a\u{327}\u{301}\u{301}\u{323}"), Some(0..9));
    assert_eq!(span("x", "a\u{315}\u{301}x"), Some(5..6));
    assert_eq!(span("bolt", "Washer"), None);
    assert_eq!(span("*:1", "Bolt M20:1"), None);
}

/// A name can hold an accent as a mark of its own (macOS often stores file names that way, and
/// names taken from files keep them), while typing gives the one composed letter.
#[test]
fn accents_stored_as_separate_marks_are_found() {
    let name = "Geha\u{308}use 1"; // "Gehäuse 1", decomposed
    for text in ["häuse", "GEHÄUSE", "geh?use*", "ha\u{308}use"] {
        assert!(pattern(text).matches(name), "{text}");
    }
    assert!(!pattern("gehause").matches(name), "an accent still counts");
    assert!(pattern("a\u{308}").matches("Gehäuse"), "a decomposed query finds a composed name");
    assert_eq!(pattern("häu").span(name), Some(2..7));
    assert_eq!(pattern("se 1").span(name), Some(7..11));
    // Hangul kept as its jamo.
    let jamo = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}"; // "한글"
    assert!(pattern("한글").matches(jamo));
    assert_eq!(pattern("글").span(jamo), Some(9..18));
}

#[test]
fn wildcards_match_the_whole_name() {
    let p = pattern("*:1");
    assert!(p.matches("Column:1"));
    assert!(!p.matches("Column:12"));
    assert!(!p.matches("Column:1 copy"));
    let p = pattern("?olumn*");
    assert!(p.matches("Column:2"));
    assert!(p.matches("column"));
    assert!(!p.matches("A column"));
    assert!(pattern("b?lt m20:?").matches("Bolt M20:4"));
    assert!(!pattern("b?lt m20:?").matches("Bolt M20:40"));
    assert!(pattern("*").matches(""));
    assert!(pattern("**a***").matches("banana"));
    assert!(!pattern("?").matches(""));
    assert!(pattern("?").matches("é"));
}

#[test]
fn blank_and_overlong_patterns_are_no_search() {
    assert_eq!(Pattern::new(""), None);
    assert_eq!(Pattern::new(" \t\n "), None);
    assert!(Pattern::new(&"a".repeat(MAX_PATTERN_CHARS)).is_some());
    assert_eq!(Pattern::new(&"a".repeat(MAX_PATTERN_CHARS + 1)), None);
    // Characters, not bytes.
    assert!(Pattern::new(&"é".repeat(MAX_PATTERN_CHARS)).is_some());
}

/// `*` and `?` by a table of every prefix pair: slow, and plainly right.
fn by_table(glob: &[char], name: &[char]) -> bool {
    let mut m = vec![vec![false; name.len() + 1]; glob.len() + 1];
    m[0][0] = true;
    for i in 1..=glob.len() {
        if glob[i - 1] == '*' {
            m[i][0] = m[i - 1][0];
        }
        for j in 1..=name.len() {
            m[i][j] = match glob[i - 1] {
                '*' => m[i - 1][j] || m[i][j - 1],
                '?' => m[i - 1][j - 1],
                c => m[i - 1][j - 1] && c == name[j - 1],
            };
        }
    }
    m[glob.len()][name.len()]
}

#[test]
fn the_matcher_agrees_with_a_table_on_random_patterns() {
    const ALPHABET: [char; 9] = ['a', 'b', 'A', 'B', '*', '?', 'é', 'É', ':'];
    const NAME: [char; 7] = ['a', 'b', 'A', 'B', 'é', 'É', ':'];
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut wild = 0;
    for _ in 0..20_000 {
        let text: String = (0..1 + next(8)).map(|_| ALPHABET[next(ALPHABET.len())]).collect();
        let name: String = (0..next(12)).map(|_| NAME[next(NAME.len())]).collect();
        let Some(p) = Pattern::new(&text) else { continue };
        let (text, lower) = (text.to_lowercase(), name.to_lowercase());
        let expected = if text.contains(['*', '?']) {
            wild += 1;
            by_table(&text.chars().collect::<Vec<_>>(), &lower.chars().collect::<Vec<_>>())
        } else {
            lower.contains(&text)
        };
        assert_eq!(p.matches(&name), expected, "`{text}` against `{name}`");
    }
    assert!(wild > 5_000, "the wildcards were tried ({wild})");
}

#[test]
fn hostile_patterns_and_names_finish_quickly() {
    let started = Instant::now();
    let long = "a".repeat(1_000_000);
    for text in ["*a".repeat(100) + "b", "?".repeat(MAX_PATTERN_CHARS), "*".repeat(MAX_PATTERN_CHARS), "a*".repeat(128), "\0*\u{FFFF}?".into()] {
        let p = pattern(&text);
        let _ = p.matches(&long);
        let _ = p.matches("");
        let _ = p.matches("\0\u{10FFFF}");
    }
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

#[test]
fn every_placement_is_its_own_match_with_its_path() {
    let s = assembly();
    let (c1, c2) = (occurrence(&s, 0, "Column:1"), occurrence(&s, 0, "Column:2"));
    let column = s.doc.find_component("Column").unwrap();
    let (b1, b2) = (occurrence(&s, column, "Bolt M20:1"), occurrence(&s, column, "Bolt M20:2"));
    let (b3, b4, w) = (occurrence(&s, 0, "Bolt M20:3"), occurrence(&s, 0, "Bolt M20:4"), occurrence(&s, 0, "Washer M20:1"));
    let c = Kind::Component;
    assert_eq!(
        names(&s, "m20", &[]),
        [
            (c, "Bolt M20:1".into(), vec![c1, b1]),
            (c, "Bolt M20:2".into(), vec![c1, b2]),
            (c, "Bolt M20:1".into(), vec![c2, b1]),
            (c, "Bolt M20:2".into(), vec![c2, b2]),
            (c, "Bolt M20:3".into(), vec![b3]),
            (c, "Bolt M20:4".into(), vec![b4]),
            (c, "Washer M20:1".into(), vec![w]),
        ]
    );
    // Each bolt's shank is a body of its own in the world: six of them, each with its path.
    let shanks = find(&s, Some(&pattern("shank")), &[]).found;
    assert_eq!(shanks.len(), 6);
    let mut worlds: Vec<String> =
        shanks.iter().filter_map(|f| if let Some(Sel::Body { name }) = &f.item { Some(name.clone()) } else { None }).collect();
    worlds.sort();
    worlds.dedup();
    assert_eq!(worlds.len(), 6, "{worlds:?}");
    assert!(shanks.iter().all(|f| f.key == "Bolt shank" && f.name == "Bolt shank"));
    assert_eq!(
        shanks.iter().map(|f| f.path.clone()).collect::<Vec<_>>(),
        [vec![c1, b1], vec![c1, b2], vec![c2, b1], vec![c2, b2], vec![b3], vec![b4]]
    );
    // The design's own things, in folder order, then the joint.
    let bolt = names(&s, "bolt", &[Kind::Sketch, Kind::Construction, Kind::Joint]);
    assert_eq!(bolt, [(Kind::Sketch, "Bolt holes".into(), vec![]), (Kind::Construction, "Bolt line".into(), vec![])]);
    let seat = find(&s, Some(&pattern("seat")), &[]);
    assert_eq!(seat.total, 1);
    let joint = &seat.found[0];
    assert_eq!((joint.kind, joint.name.as_str(), joint.item.as_ref()), (Kind::Joint, "Washer seat", None));
    assert_eq!(joint.key, s.doc.assembly.joints[0].id.to_string());
    // Wildcards over the whole name.
    assert_eq!(names(&s, "*:1", &[]).iter().map(|f| f.1.as_str()).collect::<Vec<_>>(), ["Column:1", "Bolt M20:1", "Bolt M20:1", "Washer M20:1"]);
    assert_eq!(find(&s, Some(&pattern("nothing like it")), &[]), Default::default());
}

#[test]
fn kinds_narrow_a_search_and_alone_list_everything_of_a_kind() {
    let s = assembly();
    assert_eq!(find(&s, Some(&pattern("bolt")), &[]).total, 6 + 6 + 2);
    assert_eq!(find(&s, Some(&pattern("bolt")), &[Kind::Component]).total, 6);
    assert_eq!(find(&s, Some(&pattern("bolt")), &[Kind::Body, Kind::Sketch]).total, 7);
    let bodies = find(&s, None, &[Kind::Body]);
    // The plate, a web in each column, a shank in each bolt, the washer.
    assert_eq!(bodies.total, 1 + 2 + 6 + 1);
    assert!(bodies.found.iter().all(|f| f.kind == Kind::Body));
    assert_eq!(find(&s, None, &[Kind::Component]).total, 2 + 4 + 3);
    assert_eq!(find(&s, None, &Kind::ALL).total, find(&s, Some(&pattern("*")), &[]).total);
}

/// The browser's kind list shows how many of each kind match, whichever kinds are listed and however
/// many the list holds: every kind is counted on the one walk.
#[test]
fn every_kind_is_counted_whatever_is_listed() {
    let s = assembly();
    // `bolt`: six placements, six shanks, the Bolt holes sketch, the Bolt line plane, no joint, no canvas.
    let counts = |search: &crate::browser_find::Search| Kind::ALL.map(|k| search.count(k));
    let all = find(&s, Some(&pattern("bolt")), &[]);
    assert_eq!(counts(&all), [6, 6, 1, 1, 0, 0, 0, 0, 0, 0]);
    let bodies = find(&s, Some(&pattern("bolt")), &[Kind::Body]);
    assert_eq!((bodies.total, counts(&bodies)), (6, [6, 6, 1, 1, 0, 0, 0, 0, 0, 0]));
    assert_eq!(counts(&find_within(&s, Some(&pattern("bolt")), &[Kind::Sketch], 0, usize::MAX)), [6, 6, 1, 1, 0, 0, 0, 0, 0, 0]);
    // No text: every kind the design has.
    assert_eq!(counts(&find(&s, None, &[Kind::Joint])), [9, 10, 1, 1, 1, 0, 10, 0, 0, 0]);
}

#[test]
fn joint_origin_search_distinguishes_a_joint_with_the_same_name() {
    let mut s = assembly();
    run(&mut s, "joint.origin", json!({"name":"Washer seat","occurrence":0,"point":[2,3,4]}));
    let results = run(&mut s, "browser.find", json!({"text":"seat","kinds":["joint"]}));
    assert_eq!(results["total"], 2);
    let joint = &results["found"][0];
    assert_eq!(joint["key"], s.doc.assembly.joints[0].id.to_string());
    assert!(joint.get("item").is_none());
    let origin = &results["found"][1];
    assert_eq!(origin["key"], "joint-origin:Washer seat");
    assert_eq!(origin["item"], json!({"type":"joint_origin","name":"Washer seat"}));
    run(&mut s, "select.set", json!({"items":[origin["item"]]}));
    assert_eq!(s.selection, [Sel::JointOrigin { name: "Washer seat".into() }]);
}

#[test]
fn what_it_finds_selects() {
    let mut s = assembly();
    let found = run(&mut s, "browser.find", json!({"text": "m20:1"}));
    assert_eq!(found["total"], 3);
    assert_eq!(found["incomplete"], false);
    let items: Vec<Value> = found["found"].as_array().unwrap().iter().map(|f| f["item"].clone()).collect();
    assert!(items.iter().all(|i| i["type"] == "occurrence"));
    run(&mut s, "select.set", json!({"items": items}));
    assert_eq!(s.selection.len(), 3);
    assert!(s.selection.iter().all(|x| matches!(x, Sel::Occurrence { .. })));
    let shank = run(&mut s, "browser.find", json!({"text": "shank", "kinds": ["body"]}));
    run(&mut s, "select.set", json!({"items": shank["found"].as_array().unwrap().iter().map(|f| f["item"].clone()).collect::<Vec<_>>()}));
    assert_eq!(s.selection.len(), 6);
    // A query: no undo step, nothing changed.
    let undo = s.undo.len();
    let doc = s.doc.clone();
    run(&mut s, "browser.find", json!({"kinds": ["joint"]}));
    assert_eq!(s.undo.len(), undo);
    assert!(Arc::ptr_eq(&doc, &s.doc));
}

#[test]
fn listing_and_placements_are_capped_and_counted() {
    let s = assembly();
    let capped = find_within(&s, Some(&pattern("m20")), &[], 3, usize::MAX);
    assert_eq!((capped.found.len(), capped.total, capped.incomplete), (3, 7, false));
    assert_eq!(capped.found, find(&s, Some(&pattern("m20")), &[]).found[..3]);
    // Hide others in the browser needs every match listed.
    assert!(!capped.complete() && find(&s, Some(&pattern("m20")), &[]).complete());
    // Out of placements to look through: the search says it may have missed some.
    let short = find_within(&s, Some(&pattern("m20")), &[], usize::MAX, 2);
    assert!(short.incomplete);
    assert!(short.total < 7);
    assert!(!short.complete());
    assert!(!find_within(&s, Some(&pattern("m20")), &[], usize::MAX, 9).incomplete);
}

#[test]
fn a_component_placed_inside_itself_ends() {
    let mut s = assembly();
    let column = s.doc.find_component("Column").unwrap();
    let doc = Arc::make_mut(&mut s.doc);
    let mut inside = doc.occurrences.iter().find(|o| o.component == column).unwrap().clone();
    inside.id = 9_000;
    inside.parent = column;
    inside.name = "Column:3".into();
    doc.occurrences.push(inside);
    let started = Instant::now();
    let search = find(&s, Some(&pattern("column")), &[]);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(search.total >= 2);
    assert!(search.found.iter().all(|f| f.path.len() <= 64));
}

#[test]
fn browser_find_checks_its_params() {
    let mut s = assembly();
    for p in [
        json!({}),
        json!({"text": "   "}),
        json!({"text": 5}),
        json!({"text": ["bolt"]}),
        json!({"text": "a".repeat(MAX_PATTERN_CHARS + 1)}),
        json!({"kinds": "body"}),
        json!({"kinds": ["bodies"]}),
        json!({"kinds": [1]}),
        // one more than there are kinds
        json!({"kinds": ["body", "body", "body", "body", "body", "body", "body", "body", "body", "body", "body"]}),
        json!({"text": null, "kinds": null}),
        json!({"text": "bolt", "kinds": [null]}),
    ] {
        assert!(s.execute("browser.find", &p).is_err(), "{p}");
    }
    assert_eq!(run(&mut s, "browser.find", json!({"text": "   ", "kinds": ["sketch"]}))["total"], 1);
    assert_eq!(run(&mut s, "browser.find", json!({"text": "\0\u{FFFF}*?"}))["total"], 0);
    let found = run(&mut s, "browser.find", json!({"text": "washer", "kinds": ["component", "body", "joint"]}));
    assert_eq!(found["total"], 3);
    // The design's joints come before its placements, as in the browser.
    assert_eq!(found["found"][0]["kind"], "joint");
    assert_eq!(found["found"][1]["kind"], "component");
    assert_eq!(found["found"][1]["path"].as_array().map(Vec::len), Some(1));
    assert_eq!(found["found"][2]["kind"], "body");
}

/// While a sketch is edited the timeline is rolled back to it, and a body a later feature removes
/// is in the model again but not in the browser (#1167): the search doesn't find it either.
#[test]
fn a_body_removed_later_is_not_found_while_a_sketch_is_edited() {
    let mut s = Session::default();
    for (name, x) in [("Kept block", 0), ("Gone block", 20)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": format!("{name} sketch")}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": format!("{name} sketch"), "distance": 5, "body_name": name}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Edited"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.remove", json!({"bodies": ["Gone block"]}));
    run(&mut s, "timeline.roll_to", json!({"feature": "Edited"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Edited"}));
    assert!(s.model.state().body("Gone block").is_some() && s.body_removed_later("Gone block"));
    let found = find(&s, Some(&pattern("block")), &[Kind::Body]).found;
    assert_eq!(found.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Kept block"]);
}

/// Construction geometry is planes, axes and points, as in the browser's Construction folder: the
/// search finds each, and each selects as its row does.
#[test]
fn construction_axes_and_points_are_found_and_select_as_their_rows() {
    let mut s = Session::default();
    let shelf = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Shelf"}))["feature"].as_u64();
    let spine = run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}))["feature"].as_u64();
    let peg = run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Peg"}))["feature"].as_u64();
    let found = find(&s, None, &[Kind::Construction]);
    let items: Vec<(&str, Option<Sel>)> = found.found.iter().map(|f| (f.name.as_str(), f.item.clone())).collect();
    assert_eq!(
        items,
        [
            ("Shelf", Some(Sel::Plane { name: "Shelf".into(), feature: shelf })),
            ("Spine", Some(Sel::Axis { name: "Spine".into(), feature: spine })),
            ("Peg", Some(Sel::ConstructionPoint { name: "Peg".into(), feature: peg })),
        ]
    );
    assert_eq!(names(&s, "peg", &[]), [(Kind::Construction, "Peg".to_string(), vec![])]);
    // `select.set` takes what `browser.find` lists.
    let listed = run(&mut s, "browser.find", json!({"kinds": ["construction"]}));
    run(&mut s, "select.set", json!({"items": listed["found"].as_array().unwrap().iter().map(|f| f["item"].clone()).collect::<Vec<_>>()}));
    assert_eq!(s.selection.len(), 3);
}

/// With the timeline rolled back, the features after the marker are not in the browser's folders,
/// so the search doesn't find them either.
#[test]
fn a_feature_after_the_history_marker_is_not_found() {
    let mut s = Session::default();
    for name in ["Early sketch", "Late sketch"] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Late plane"}));
    assert_eq!(names(&s, "late", &[]).len(), 2);
    run(&mut s, "timeline.roll_to", json!({"feature": "Early sketch"}));
    let found = names(&s, "sketch", &[]);
    assert_eq!(found.iter().map(|(_, name, _)| name.as_str()).collect::<Vec<_>>(), ["Early sketch"]);
    assert!(names(&s, "late", &[]).is_empty());
}

/// Canvases are found by name, counted per kind, listed before folders in browser order, and
/// filtered with `kinds: ["canvas"]`.
#[test]
fn canvases_are_found_counted_and_filtered_by_kind() {
    let mut s = Session::default();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(40u32.to_be_bytes());
    png.extend(20u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let data = crate::tests::image_file(&png);
    let front =
        run(&mut s, "canvas.insert", json!({"path": data, "plane": "XY", "width": 80, "name": "Front blueprint"}))["canvas"].as_u64().unwrap();
    let side = run(&mut s, "canvas.insert", json!({"path": data, "plane": "XZ", "width": 80, "name": "Side blueprint"}))["canvas"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Front housing"}));

    let all_canvases = find(&s, None, &[Kind::Canvas]);
    assert_eq!(all_canvases.total, 2);
    assert_eq!(all_canvases.count(Kind::Canvas), 2);
    assert_eq!(all_canvases.count(Kind::Body), 1);
    assert_eq!(
        all_canvases.found.iter().map(|f| (f.kind, f.name.as_str(), f.key.as_str(), f.item.is_none())).collect::<Vec<_>>(),
        [(Kind::Canvas, "Front blueprint", front.to_string().as_str(), true), (Kind::Canvas, "Side blueprint", side.to_string().as_str(), true),]
    );

    // Canvases appear before Bodies in browser order.
    let front_hits = find(&s, Some(&pattern("front")), &[]);
    assert_eq!(front_hits.total, 2);
    assert_eq!(front_hits.found[0].kind, Kind::Canvas);
    assert_eq!(front_hits.found[1].kind, Kind::Body);

    // `browser.find` accepts `"canvas"` in `kinds`.
    let listed = run(&mut s, "browser.find", json!({"text": "side", "kinds": ["canvas"]}));
    assert_eq!(listed["total"], 1);
    assert_eq!(listed["found"][0]["kind"], "canvas");
    assert_eq!(listed["found"][0]["name"], "Side blueprint");
    assert_eq!(listed["found"][0]["key"], side.to_string());
    assert!(listed["found"][0].get("item").is_none());
}

/// Welds and their symbols are found by number, by type and by label, in the group that holds them;
/// a symbol deleted from the model is not.
#[test]
fn welds_and_their_symbols_are_found_by_number_type_and_label() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"}));
    let mut spot = |x: u32| {
        let picks = json!({"point": [{"point": [x, 20, 30]}]});
        run(&mut s, "weld.create", json!({"weld_type": "spot", "size": {"d": "6"}, "picks": picks}))["id"].as_u64().unwrap()
    };
    let (one, two) = (spot(20), spot(60));
    let group = run(&mut s, "browser.group", json!({"folder": "welds", "name": "Frame", "items": [two.to_string()]}))["group"].as_u64().unwrap();
    let found = |s: &Session, text: &str| -> Vec<(Kind, u64)> {
        find(s, Pattern::new(text).as_ref(), &[]).found.iter().map(|f| (f.kind, f.key.parse().unwrap())).collect()
    };
    let both = |id: u64| vec![(Kind::Weld, id), (Kind::WeldSymbol, id)];
    // The Welds folder's rows, then the Weld Symbols'.
    assert_eq!(found(&s, "spot"), [(Kind::Weld, one), (Kind::Weld, two), (Kind::WeldSymbol, one), (Kind::WeldSymbol, two)]);
    assert_eq!(found(&s, "w2"), both(two));
    assert_eq!(found(&s, "w2 spot"), both(two));
    // A weld that holds a weld-on part is found by the part and its size (W207), no longer by its type.
    let as_it_was = s.doc.welds[1].settings.clone();
    s.doc_mut().welds[1].settings.weld_type = "stud".into();
    s.doc_mut().welds[1].settings.on_part = Some(serde_json::from_value(json!({"what": "nut", "name": "M8 ISO 21670"})).unwrap());
    assert_eq!(found(&s, "nut m8"), both(two));
    assert!(found(&s, "w2 stud").is_empty());
    s.doc_mut().welds[1].settings = as_it_was;
    // A weld with a label is listed under it, and still found by its number.
    s.doc_mut().welds[1].label = Some("Rail".into());
    assert_eq!(found(&s, "rail"), both(two));
    assert_eq!(found(&s, "w2"), both(two));
    run(&mut s, "weld.symbol.delete", json!({"ids": [one]}));
    assert_eq!(found(&s, "w1"), [(Kind::Weld, one)]);
    let listed = run(&mut s, "browser.find", json!({"text": "rail", "kinds": ["weld", "weld_symbol"]}));
    assert_eq!(listed["total"], 2);
    assert_eq!(listed["found"][0]["groups"], json!([group]));
    assert!(listed["found"][1].get("groups").is_none(), "the symbols have groups of their own");
}

#[test]
fn features_are_searchable_by_name_and_kind_in_each_placement() {
    let mut s = assembly();
    let result = run(&mut s, "browser.find", json!({"text":"shape c", "kinds":["feature"]}));
    assert_eq!(result["total"], 6);
    let feature = s.doc.find_feature("Shape C").unwrap().id;
    let found = result["found"].as_array().unwrap();
    assert!(found.iter().all(|row| row["kind"] == "feature" && row["item"] == json!({"type":"feature","id":feature})));
    let paths: std::collections::HashSet<_> = found.iter().map(|row| row["path"].to_string()).collect();
    assert_eq!(paths.len(), 6);
}

#[test]
fn groups_are_searchable_by_name_and_kind_across_folders_and_placements() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Body1"}));
    let fasteners = run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Fasteners", "items": ["Body1"]}))["group"].as_u64().unwrap();
    let bolts = run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Hex Bolts", "parent": fasteners}))["group"].as_u64().unwrap();
    let sketch_group = run(&mut s, "browser.group", json!({"folder": "sketches", "name": "Layout Sketches"}))["group"].as_u64().unwrap();

    // Exact #26235 repro: searching for the group name finds the group.
    let direct = run(&mut s, "browser.find", json!({"text": "Fasteners"}));
    assert_eq!(direct["total"], 1, "{direct}");
    assert_eq!(direct["found"][0]["kind"], "group");
    assert_eq!(direct["found"][0]["name"], "Fasteners");
    assert_eq!(direct["found"][0]["key"], fasteners.to_string());
    assert!(direct["found"][0].get("item").is_none());

    // Filtering by kinds: ["group"] lists every group across folders.
    let only_groups = run(&mut s, "browser.find", json!({"kinds": ["group"]}));
    assert_eq!(only_groups["total"], 3, "{only_groups}");
    let keys: Vec<String> = only_groups["found"].as_array().unwrap().iter().map(|r| r["key"].as_str().unwrap().to_string()).collect();
    assert_eq!(keys, [fasteners.to_string(), bolts.to_string(), sketch_group.to_string()]);

    // Groups inside a placed component are returned per occurrence with the placement path.
    let created = run(&mut s, "component.create", json!({"name": "Bracket"}));
    let comp = created["component"].as_u64().unwrap();
    let occ1 = created["occurrence"].as_u64().unwrap();
    let hardware = run(&mut s, "browser.group", json!({"component": comp, "folder": "bodies", "name": "Hardware"}))["group"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    let occ2 = run(&mut s, "occurrence.copy", json!({"component": "Bracket", "translate": [40, 0, 0]}))["occurrence"].as_u64().unwrap();

    let placed = run(&mut s, "browser.find", json!({"text": "hard*", "kinds": ["group"]}));
    assert_eq!(placed["total"], 2, "{placed}");
    let found = placed["found"].as_array().unwrap();
    let hardware_key = hardware.to_string();
    assert!(found.iter().all(|row| row["kind"] == "group" && row["key"].as_str() == Some(hardware_key.as_str())));
    assert_eq!(found[0]["path"], json!([occ1]));
    assert_eq!(found[1]["path"], json!([occ2]));

    // #28059: `"components"` groups are searchable by name and kind too.
    let comp_group = run(&mut s, "browser.group", json!({"folder": "components", "name": "Mounted Brackets", "items": [occ1.to_string()]}))["group"]
        .as_u64()
        .unwrap();
    let comp_found = run(&mut s, "browser.find", json!({"text": "Mounted", "kinds": ["group"]}));
    assert_eq!(comp_found["total"], 1, "{comp_found}");
    assert_eq!(comp_found["found"][0]["key"], comp_group.to_string());
    assert_eq!(comp_found["found"][0]["path"], json!([]));
}

/// #28547: a grouped item says which groups hold it, and a key that names nothing in the
/// folder is refused instead of making an empty group.
#[test]
fn a_grouped_item_names_its_groups_and_an_unknown_key_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Body1"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Body2"}));
    let frame = run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Frame"}))["group"].as_u64().unwrap();
    let rails =
        run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Rails", "parent": frame, "items": ["Body1"]}))["group"].as_u64().unwrap();

    let found = run(&mut s, "browser.find", json!({"kinds": ["body", "group"]}));
    let groups_of = |name: &str| found["found"].as_array().unwrap().iter().find(|r| r["name"] == name).unwrap().get("groups").cloned();
    assert_eq!(groups_of("Body1"), Some(json!([frame, rails])), "{found}");
    assert_eq!(groups_of("Rails"), Some(json!([frame])), "{found}");
    assert_eq!(groups_of("Body2"), None, "{found}");
    assert_eq!(groups_of("Frame"), None, "{found}");

    let before = s.doc.browser_groups.clone();
    for (command, params) in [
        ("browser.group", json!({"folder": "bodies", "items": ["Body2", "Nothing"]})),
        ("browser.group", json!({"folder": "sketches", "items": ["Body2"]})),
        ("browser.move", json!({"folder": "bodies", "items": ["Nothing"], "group": frame})),
    ] {
        let e = s.execute(command, &params).unwrap_err().to_string();
        assert!(e.contains("component 0 has no"), "{command} {params}: {e}");
    }
    assert_eq!(s.doc.browser_groups, before, "nothing changed");
}
