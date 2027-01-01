//! #39553: a copy of a Split Body gives the body's name to the piece its original gave it to, also
//! where an edit has made another piece the largest since. A later cut on that name then cuts the
//! copy of the same piece, so each copy has its original's volumes.

use super::*;

/// The bar 20 x 10 x 10 mm split 2 mm from its end: the 18 mm piece is `Body1`.
const BAR: [&str; 2] = ["Bar", "Split"];
/// What is left of the bar made 60 mm long: the slot 1 mm wide cuts the 18 mm piece in two,
/// 18 x 8.5 x 10 and 18 x 0.5 x 10, and leaves the 42 mm piece whole.
const BAR_PIECES: [f64; 3] = [90.0, 1530.0, 4200.0];
/// The U's base is 30 x 10 x 10 with legs 4 and 10 wide up to z = 40 and, once edited, z = 22. Split
/// at z = 12 it is the base with 2 mm of the legs, 3000 + 14 x 10 x 2, the thin leg's 4 x 10 x 28,
/// and the wide leg's 10 x 10 x 10, which the slot cuts into 10 x 8.5 x 10 and 10 x 0.5 x 10.
const U_PIECES: [f64; 4] = [50.0, 850.0, 1120.0, 3280.0];

pub(super) fn bar(s: &mut Session) {
    run(s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Body1", "name": "Bar"}));
}

fn split_bar(s: &mut Session) {
    run(s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [18, 0, 0], "normal": [1, 0, 0]}, "name": "Split"}));
}

/// A U with a wide leg up to z = 70, its largest piece when it is split across both legs.
pub(super) fn u(s: &mut Session) {
    run(s, "solid.box", json!({"length": 30, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "U", "name": "Base"}));
    for (name, x, length, height) in [("Thin", 26, 4, 35), ("Wide", 0, 10, 65)] {
        let leg = json!({"length": length, "width": 10, "height": height, "corner": [x, 0, 5], "operation": "join", "targets": ["U"], "name": name});
        run(s, "solid.box", leg);
    }
}

fn split_u(s: &mut Session) {
    run(s, "solid.split_body", json!({"body": "U", "plane": {"origin": [0, 0, 12], "normal": [0, 0, 1]}, "name": "Split"}));
}

/// The slot along x, 1 mm wide, through `body` alone.
pub(super) fn slot(s: &mut Session, body: &str) {
    let slot = json!({"length": 400, "width": 1, "height": 400, "corner": [-5, 0.5, -10], "operation": "cut", "targets": [body], "name": "Later"});
    run(s, "solid.box", slot);
}

/// Make another piece the largest: the bar's other end, or the U's base.
pub(super) fn resize(s: &mut Session, body: &str) {
    let (feature, set) = if body == "U" { ("Wide", json!({"height": 17})) } else { ("Bar", json!({"length": 60})) };
    run(s, "timeline.edit", json!({"feature": feature, "set": set}));
}

/// Each body's volume and centroid as the design shows it.
pub(super) fn shown(s: &Session) -> Vec<(f64, [f64; 3])> {
    let world = s.world_state().unwrap();
    let of = |b: &solidcraft_doc::ModelBody| {
        let m = b.measure().unwrap();
        (m.volume, [m.centroid.x, m.centroid.y, m.centroid.z])
    };
    world.bodies.iter().map(of).collect()
}

pub(super) fn same(a: &[(f64, [f64; 3])], b: &[(f64, [f64; 3])]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|((v, p), (w, q))| (v - w).abs() < 1e-5 && p.iter().zip(q).all(|(p, q)| (p - q).abs() < 1e-5))
}

/// The design holds the pieces `want` and then, piece by piece, a copy of them moved by each of `moves`.
pub(super) fn check(s: &Session, want: &[f64], moves: &[[f64; 3]], what: &str) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}: {:?}", s.model.results.iter().find_map(|r| r.error.clone()));
    let bodies = shown(s);
    assert_eq!(bodies.len(), want.len() * (moves.len() + 1), "{what}: {bodies:?}");
    let (original, copies) = bodies.split_at(want.len());
    let mut volumes: Vec<f64> = original.iter().map(|(v, _)| *v).collect();
    volumes.sort_by(f64::total_cmp);
    assert!(volumes.iter().zip(want).all(|(v, w)| (v - w).abs() < 1e-5), "{what}: the original has {volumes:?}, not {want:?}");
    for (copy, by) in copies.chunks(want.len()).zip(moves) {
        let moved: Vec<_> = original.iter().map(|(v, [x, y, z])| (*v, [x + by[0], y + by[1], z + by[2]])).collect();
        assert!(same(copy, &moved), "{what}: the copy has {copy:?}, the original {original:?}");
    }
}

/// Every split's record names the feature that makes the body it cuts.
fn records_name_their_bodies(s: &Session) {
    for f in &s.doc.features {
        let solidcraft_doc::FeatureKind::Split { body, .. } = &f.kind else { continue };
        let record: Vec<u64> = f.name_kept_by.iter().flatten().map(|(id, _)| *id).collect();
        assert_eq!(record, [s.model.state_before(f.id).body(body.as_ref()).unwrap().feature], "{}", f.name);
    }
}

/// Copy the features `names` and paste them moved by `y`; the names of the pasted ones.
pub(super) fn copy_features(s: &mut Session, names: &[String], y: f64) -> Vec<String> {
    run(s, "timeline.copy", json!({"features": names}));
    paste(s, y)
}

pub(super) fn paste(s: &mut Session, y: f64) -> Vec<String> {
    let pasted = run(s, "timeline.paste", json!({"translate": [0, y, 0]}));
    pasted["pasted"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect()
}

/// Copy and Paste Features, twice, and a copy of the copy.
#[test]
fn a_pasted_split_gives_the_name_to_the_piece_its_original_does() {
    for (body, want) in [("Body1", &BAR_PIECES[..]), ("U", &U_PIECES[..])] {
        let mut s = Session::default();
        if body == "U" {
            u(&mut s);
            split_u(&mut s);
        } else {
            bar(&mut s);
            split_bar(&mut s);
        }
        slot(&mut s, body);
        resize(&mut s, body);
        check(&s, want, &[], body);
        let all: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
        let copy = copy_features(&mut s, &all, 90.0);
        paste(&mut s, 180.0);
        copy_features(&mut s, &copy, 180.0);
        check(&s, want, &[[0.0, 90.0, 0.0], [0.0, 180.0, 0.0], [0.0, 270.0, 0.0]], body);
        records_name_their_bodies(&s);
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(same(&shown(&reopened), &shown(&s)), "{body}: reopened");
    }
}

/// A pasted split reads the names of its pieces as its original does, by the faces' numbers in one
/// from a long design saved by 0.74.0 (#42797). So does a cut pasted with the body it cut (#40688); one
/// pasted alone chooses its pieces anew.
#[test]
fn a_pasted_split_reads_its_pieces_names_as_its_original_does() {
    let mut s = Session::default();
    bar(&mut s);
    split_bar(&mut s);
    slot(&mut s, "Body1");
    for name in ["Split", "Later"] {
        let id = s.doc.find_feature(name).unwrap().id;
        s.doc_mut().feature_mut(id).unwrap().numbered_piece_order = true;
    }
    let all: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    let copy = copy_features(&mut s, &all, 90.0);
    let marked = |name: &String| s.doc.find_feature(name).unwrap().numbered_piece_order;
    assert_eq!(copy.iter().map(marked).collect::<Vec<_>>(), [false, true, true]);

    let mut s = Session::default();
    bar(&mut s);
    let cut = json!({"length": 1, "width": 30, "height": 30, "corner": [17, -10, -10], "operation": "cut", "targets": ["Body1"], "name": "Part cut"});
    let id = run(&mut s, "solid.box", cut)["feature"].as_u64().unwrap();
    s.doc_mut().feature_mut(id).unwrap().numbered_piece_order = true;
    run(&mut s, "timeline.copy", json!({"features": ["Part cut"]}));
    let alone = run(&mut s, "timeline.paste", json!({"translate": [-15, 0, 0]}));
    let alone = s.doc.find_feature(alone["pasted"][0]["name"].as_str().unwrap()).unwrap();
    assert!(!alone.numbered_piece_order);
}

/// A split pasted back onto the body it cut, once the original is deleted, is the split it was.
#[test]
fn a_split_pasted_onto_the_body_it_was_cut_from_is_the_split_it_was() {
    let mut s = Session::default();
    bar(&mut s);
    split_bar(&mut s);
    resize(&mut s, "Body1");
    let before = shown(&s);
    run(&mut s, "timeline.copy", json!({"features": ["Split"]}));
    run(&mut s, "timeline.delete", json!({"feature": "Split"}));
    run(&mut s, "timeline.paste", json!({}));
    assert!(same(&shown(&s), &before) && (before[0].0 - 1800.0).abs() < 1e-6, "{:?}, not {before:?}", shown(&s));
}

/// Paste New, twice, and a copy of the copy: of a component that made the body, and of one the body
/// came into from outside, where an import stands in for it in the copy.
#[test]
fn a_component_copied_with_a_split_body_gives_the_name_to_the_same_piece() {
    for body in ["Body1", "U"] {
        for from_outside in [false, true] {
            let what = format!("{body}, from outside: {from_outside}");
            let (mut s, part, want) = component_with_a_split(body, from_outside);
            check(&s, want, &[], &what);
            let copy = |s: &mut Session, part: u64, y: f64| {
                run(s, "component.paste_new", json!({"component": part, "translate": [0, y, 0]}))["component"].as_u64().unwrap()
            };
            let first = copy(&mut s, part, -90.0);
            copy(&mut s, part, -180.0);
            copy(&mut s, first, -180.0);
            check(&s, want, &[[0.0, -90.0, 0.0], [0.0, -180.0, 0.0], [0.0, -270.0, 0.0]], &what);
            records_name_their_bodies(&s);
            let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert!(same(&shown(&reopened), &shown(&s)), "{what}: reopened");
        }
    }
}

/// The design with component `Part`, which splits `body` and cuts its named piece, resized after.
fn component_with_a_split(body: &str, from_outside: bool) -> (Session, u64, &'static [f64]) {
    let mut s = Session::default();
    let made = |s: &mut Session| if body == "U" { u(s) } else { bar(s) };
    if from_outside {
        made(&mut s);
    }
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
    if from_outside {
        run(&mut s, "component.move_bodies", json!({"bodies": [body], "component": "Part"}));
        run(&mut s, "component.activate", json!({"component": "Part"}));
    } else {
        made(&mut s);
    }
    if body == "U" {
        split_u(&mut s)
    } else {
        split_bar(&mut s)
    }
    slot(&mut s, body);
    resize(&mut s, body);
    run(&mut s, "component.activate", json!({"component": 0}));
    (s, part, if body == "U" { &U_PIECES } else { &BAR_PIECES })
}

/// Into another design a split goes with its component. Its features alone are refused there, as every
/// feature that is not a sketch is.
#[test]
fn a_split_body_pasted_into_another_design_gives_the_name_to_the_same_piece() {
    for body in ["Body1", "U"] {
        for from_outside in [false, true] {
            let what = format!("{body}, from outside: {from_outside}");
            let (s, part, want) = component_with_a_split(body, from_outside);
            let occurrence = s.doc.occurrence_of(part).unwrap().id;
            let copy = crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap();
            let mut target = Session { foreign_copy: Some(std::sync::Arc::new(copy)), ..Session::default() };
            // Twice, both where the original is.
            for _ in 0..2 {
                run(&mut target, "component.paste_from_design", json!({}));
            }
            check(&target, want, &[[0.0; 3]], &what);
            assert!(same(&shown(&target)[..want.len()], &shown(&s)), "{what}");
            records_name_their_bodies(&target);
        }
    }
    let mut s = Session::default();
    bar(&mut s);
    split_bar(&mut s);
    run(&mut s, "timeline.copy", json!({"features": BAR}));
    let mut target = Session { foreign_copy: s.foreign_copy.clone(), ..Session::default() };
    let refused = target.execute("timeline.paste", &json!({"from_design": true})).unwrap_err().to_string();
    assert!(refused.contains("only sketch features can be pasted between designs"), "{refused}");
}

/// SolidCraft 0.72.0 saved `split-offcut-later-cut-0.72.0.sc`: the 20 mm bar split at x = 18, with the
/// 2 mm offcut as `Body1`, which the slot cuts into 2 x 8.5 x 10 and 2 x 0.5 x 10. The split has no
/// record, and neither have its copies: they cut the offcut too.
#[test]
fn a_split_saved_by_0_72_0_is_copied_with_the_names_it_was_saved_with() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-offcut-later-cut-0.72.0.sc");
    let want = [10.0, 170.0, 1800.0];
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    let copy = copy_features(&mut s, &["Bar", "Split", "Later"].map(String::from), 90.0);
    paste(&mut s, 180.0);
    copy_features(&mut s, &copy, 180.0);
    check(&s, &want, &[[0.0, 90.0, 0.0], [0.0, 180.0, 0.0], [0.0, 270.0, 0.0]], "features");
    let splits: Vec<_> = s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Split { .. })).collect();
    assert!(splits.len() == 4 && splits.iter().all(|f| f.name_kept_by.is_none()), "{:?}", splits.iter().map(|f| &f.name_kept_by).collect::<Vec<_>>());
}

/// Remove History puts a base feature in place of what made the body. A split after it, left out just
/// then, still gives the name to its piece when it is back.
#[test]
fn a_suppressed_split_keeps_its_piece_when_the_bodys_history_is_removed() {
    for body in ["Body1", "U"] {
        let mut s = Session::default();
        if body == "U" {
            u(&mut s);
            split_u(&mut s);
        } else {
            bar(&mut s);
            let step = json!({"length": 400, "width": 2, "height": 2, "corner": [-5, -1, 9], "operation": "cut", "targets": [body], "name": "Step"});
            run(&mut s, "solid.box", step);
            split_bar(&mut s);
        }
        resize(&mut s, body);
        let before = shown(&s);
        run(&mut s, "timeline.suppress", json!({"feature": "Split", "suppressed": true}));
        run(&mut s, "body.remove_history", json!({"body": body}));
        run(&mut s, "timeline.suppress", json!({"feature": "Split", "suppressed": false}));
        assert!(same(&shown(&s), &before), "{body}: {:?}, not {before:?}", shown(&s));
    }
}

/// Break Link puts the linked design's features in place of its import: the split made here of the
/// linked body keeps its names, so the history comes in.
#[test]
fn break_link_keeps_the_names_of_a_split_linked_body() {
    let dir = std::env::temp_dir().join(format!("solidcraft-split-break-link-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for body in ["Plate", "U"] {
        let path = dir.join(format!("{body}.sc"));
        let mut part = Session::default();
        if body == "U" {
            u(&mut part);
        } else {
            run(&mut part, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": body}));
        }
        run(&mut part, "file.save", json!({"path": path}));
        let mut s = Session::default();
        let linked = run(&mut s, "component.insert_design", json!({"path": path, "name": "Part"}))["component"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": linked}));
        if body == "U" {
            split_u(&mut s);
        } else {
            run(&mut s, "solid.split_body", json!({"body": body, "plane": {"origin": [18, 0, 0], "normal": [1, 0, 0]}, "name": "Split"}));
        }
        let kept = |s: &Session| s.model.state().body(body).unwrap().volume().unwrap();
        assert!((kept(&s) - if body == "U" { 5800.0 } else { 1800.0 }).abs() < 1e-3, "{body}: {}", kept(&s));
        let before = kept(&s);
        let out = run(&mut s, "component.break_link", json!({"component": linked}));
        assert_eq!(out["history"], true, "{body}: {out}");
        assert!((kept(&s) - before).abs() < 1e-3, "{body}: {}, not {before}", kept(&s));
        records_name_their_bodies(&s);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #6422: one call splits several bodies with one tool, each by a feature of its own, all in one
/// undo step. Two 20 x 10 x 10 boxes, 30 apart, cut at z = 4 leave 800 and 1200 each; the pieces
/// take their own body's colour.
#[test]
fn one_split_cuts_several_bodies_in_one_undo_step() {
    let mut s = Session::default();
    for (name, x, color) in [("Left", 0, "#ff0000"), ("Right", 30, "#00ff00")] {
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": name}));
        run(&mut s, "appearance.assign", json!({"bodies": [name], "color": color}));
    }
    let boxes = s.doc.features.len();
    let plane = json!({"origin": [0, 0, 4], "normal": [0, 0, 1]});
    let reply = run(&mut s, "solid.split_body", json!({"body": "Left", "more_bodies": ["Right"], "plane": plane}));
    let volumes = |s: &Session| {
        let mut v: Vec<f64> = shown(s).iter().map(|(v, _)| *v).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let near = |got: Vec<f64>, want: &[f64]| got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    assert!(near(volumes(&s), &[800.0, 800.0, 1200.0, 1200.0]), "{:?}", volumes(&s));
    assert_eq!(s.doc.features.len(), boxes + 2, "a split for each body");
    assert_eq!(reply["created_bodies"], json!(["Left (1)", "Right (1)"]), "{reply}");
    assert_eq!(reply["changed_bodies"], json!(["Left", "Right"]), "{reply}");
    let look = |s: &Session, name: &str| s.doc.model_body_look(s.model.state().body(name).unwrap());
    assert_eq!(look(&s, "Left (1)"), look(&s, "Left"));
    assert_eq!(look(&s, "Right (1)"), look(&s, "Right"));
    assert_ne!(look(&s, "Left (1)"), look(&s, "Right (1)"));
    run(&mut s, "edit.undo", json!({}));
    assert!(near(volumes(&s), &[2000.0, 2000.0]), "one undo takes all of it back: {:?}", volumes(&s));

    // A face of one of the bodies is the tool, whichever of them is named first: the step at
    // z = 6 of `Left` cuts both.
    run(&mut s, "solid.box", json!({"length": 5, "width": 10, "height": 4, "corner": [0, 0, 6], "operation": "cut", "targets": ["Left"]}));
    for (body, more) in [("Left", "Right"), ("Right", "Left")] {
        let mut t = s.scratch();
        let tool = json!({"body": "Left", "point": [2, 5, 6]});
        run(&mut t, "solid.split_body", json!({"body": body, "more_bodies": [more], "tool": tool, "tool_plane": true}));
        assert!(near(volumes(&t), &[600.0, 800.0, 1200.0, 1200.0]), "{body} first: {:?}", volumes(&t));
    }
}

/// #6422: where the tool misses one of the bodies, or the call says of several bodies what can only
/// be said of one, nothing is split and the message names the body or the key.
#[test]
fn a_split_of_several_bodies_is_all_or_nothing() {
    let mut s = Session::default();
    for (name, z) in [("Low", 0), ("High", 40)] {
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, z], "body_name": name}));
    }
    let (before, steps) = (s.doc.clone(), s.undo.len());
    let plane = json!({"origin": [0, 0, 4], "normal": [0, 0, 1]});
    for (extra, says) in [
        (json!({"more_bodies": ["High"]}), "`High`"),
        (json!({"more_bodies": ["Low"]}), "`Low` is named twice"),
        (json!({"more_bodies": ["Gone"]}), "no body `Gone`"),
        (json!({"more_bodies": ["High"], "keep_name_at": [1, 1, 1]}), "`keep_name_at`"),
        (json!({"more_bodies": ["High"], "body_names": ["A"]}), "`body_names`"),
    ] {
        let mut p = json!({"body": "Low", "plane": plane});
        for (k, v) in extra.as_object().unwrap() {
            p[k.as_str()] = v.clone();
        }
        let e = s.execute("solid.split_body", &p).unwrap_err().to_string();
        assert!(e.contains(says), "{p}: {e}");
        assert!(*s.doc == *before && s.undo.len() == steps, "{p} changed the design");
    }
    // A session that keeps a feature that fails (Allow acceptance of failed features) keeps that
    // body's split as it keeps any other, and the reply says why it fails.
    s.set_keep_failed_features(true);
    let kept = run(&mut s, "solid.split_body", json!({"body": "Low", "more_bodies": ["High"], "plane": plane}));
    assert!(kept["error"].is_string(), "{kept}");
    assert_eq!(s.doc.features.len(), before.features.len() + 2);
}

/// #6422: the further bodies are named as the first is: with spaces around the name, or as a
/// further placement shows it. The tool cuts each where it is shown: the plane z = 4 cuts `Left`,
/// 20 x 10 x 10 from z = 0, into 800 and 1200, and the copy of `Bit`, the same size but 2 higher,
/// into 400 and 1600, whichever of them comes first.
#[test]
fn a_split_of_several_bodies_takes_placed_copies_and_trims_names() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Left"}));
    let part = run(&mut s, "component.create", json!({"name": "Part"}))["component"].clone();
    run(&mut s, "component.activate", json!({"component": part}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 30, 0], "body_name": "Bit"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [100, 0, 2]}));
    let plane = json!({"origin": [0, 0, 4], "normal": [0, 0, 1]});
    for (body, more, want) in [
        ("Left", "Bit (Part:2)", [400.0, 800.0, 1200.0, 1600.0]),
        ("Bit (Part:2)", "Left", [400.0, 800.0, 1200.0, 1600.0]),
        ("Left", " Bit ", [800.0, 800.0, 1200.0, 1200.0]),
    ] {
        let mut t = s.scratch();
        run(&mut t, "solid.split_body", json!({"body": body, "more_bodies": [more], "plane": plane}));
        let mut got: Vec<f64> = t.model.state().bodies.iter().map(|b| b.measure().unwrap().volume).collect();
        got.sort_by(f64::total_cmp);
        assert!(got.len() == 4 && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{body} and {more}: {got:?}");
    }
    let twice = json!({"body": "Bit", "more_bodies": ["Bit (Part:2)"], "plane": plane});
    let e = s.execute("solid.split_body", &twice).unwrap_err().to_string();
    assert!(e.contains("named twice"), "two placements are one body: {e}");
}
