//! #45233: a cut that splits a body into more pieces than before numbers the new piece past the bodies that
//! later features made, so a copy keeps its name, its material and its later steps.
//!
//! The bar is 60 x 20 x 10 mm, a slot is 2 mm wide. One slot at 10 leaves 2000 and 9600 mm³, a second one at 30
//! leaves 2000, 3600 and 5600 mm³.

use super::*;

/// Each body: its name, its volume and its lowest corner, by name.
type Bodies = Vec<(String, f64, [f64; 3])>;

fn bodies(s: &Session) -> Bodies {
    let of = |b: &solidcraft_doc::ModelBody| {
        let m = b.measure().unwrap();
        let low = m.bbox.min;
        (b.name.clone(), (m.volume * 1e3).round() / 1e3, [low.x, low.y, low.z].map(|x| (x * 1e3).round() / 1e3 + 0.0))
    };
    let mut all: Bodies = s.model.state().bodies.iter().map(of).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

#[track_caller]
fn holds(s: &Session, when: &str, want: &[(&str, f64, [f64; 3])]) {
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "{when}: {failed:?}");
    let want: Bodies = want.iter().map(|(name, volume, low)| (name.to_string(), *volume, *low)).collect();
    assert_eq!(bodies(s), want, "{when}");
    // Saved and evaluated from nothing, the bodies have the same names.
    assert_eq!(bodies(&afresh(s)), want, "{when}, built afresh");
}

fn afresh(s: &Session) -> Session {
    let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    fresh.refresh();
    fresh
}

fn slot(s: &mut Session, name: &str, x: i32) {
    let cut = json!({"length": 2, "width": 22, "height": 12, "corner": [x, -1, -1], "operation": "cut", "targets": ["Bar"], "name": name});
    run(s, "solid.box", cut);
}

fn row(s: &mut Session, of: &str, name: &str, spacing: i32) {
    run(s, "solid.pattern.rectangular", json!({"features": [of], "dir1": [1, 0, 0], "count1": "n", "spacing1": spacing, "name": name}));
}

/// The bar with as many slots as `n` says: one.
fn slotted_bar() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "1", "unit": "none"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Bar", "name": "Box"}));
    slot(&mut s, "Slot", 10);
    row(&mut s, "Slot", "Slots", 20);
    s
}

fn slots(s: &mut Session, count: &str) -> Value {
    run(s, "parameters.change", json!({"name": "n", "expression": count}))
}

fn copy(s: &mut Session, name: &str, y: i32) {
    run(s, "solid.move", json!({"bodies": ["Bar"], "translate": [0, y, 0], "copy": true, "name": name}));
}

fn steel(s: &mut Session, body: &str) {
    run(s, "material.assign", json!({"bodies": [body], "material": "Steel"}));
}

fn is_steel(s: &Session, body: &str) -> bool {
    s.doc.body_material(body) == "Steel"
}

fn lift(s: &mut Session, body: &str) {
    run(s, "solid.move", json!({"bodies": [body], "translate": [0, 0, 50], "name": "Lift"}));
}

const ONE: [(&str, f64, [f64; 3]); 2] = [("Bar", 9600.0, [12.0, 0.0, 0.0]), ("Bar (1)", 2000.0, [0.0, 0.0, 0.0])];
const TWO: [(&str, f64, [f64; 3]); 2] = [("Bar", 5600.0, [32.0, 0.0, 0.0]), ("Bar (1)", 2000.0, [0.0, 0.0, 0.0])];
const NEW: (&str, f64, [f64; 3]) = ("Bar (3)", 3600.0, [12.0, 0.0, 0.0]);

/// The issue's two scripts in one, and the same for the other ways to a second bar. What the paste makes is
/// the whole bar: the slots are not in it.
#[test]
fn a_cuts_new_piece_leaves_a_later_copy_its_name_material_and_move() {
    type Make = fn(&mut Session);
    let moved: Make = |s| copy(s, "Copy", 40);
    let mirrored: Make = |s| _ = run(s, "solid.mirror", json!({"bodies": ["Bar"], "plane": "XZ", "name": "Copy"}));
    let in_a_row: Make =
        |s| _ = run(s, "solid.pattern.rectangular", json!({"bodies": ["Bar"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 40, "name": "Copy"}));
    let pasted: Make = |s| {
        run(s, "timeline.copy", json!({"features": ["Box"]}));
        run(s, "timeline.paste", json!({"translate": [0, 40, 0]}));
    };
    let ways = [
        ("Move with Copy", moved, [12.0, 32.0], 40.0, [9600.0, 5600.0]),
        ("Mirror", mirrored, [12.0, 32.0], -20.0, [9600.0, 5600.0]),
        ("Pattern of the body", in_a_row, [12.0, 32.0], 40.0, [9600.0, 5600.0]),
        ("Paste Features", pasted, [0.0, 0.0], 40.0, [12000.0, 12000.0]),
    ];
    for (way, make, x, y, volume) in ways {
        let mut s = slotted_bar();
        make(&mut s);
        steel(&mut s, "Bar (2)");
        lift(&mut s, "Bar (2)");
        let one = [ONE[0], ONE[1], ("Bar (2)", volume[0], [x[0], y, 50.0])];
        let two = [TWO[0], TWO[1], ("Bar (2)", volume[1], [x[1], y, 50.0]), NEW];
        holds(&s, way, &one);
        for round in 1..3 {
            slots(&mut s, "2");
            holds(&s, &format!("{way}, two slots, round {round}"), &two);
            assert!(is_steel(&s, "Bar (2)") && !is_steel(&s, "Bar (3)"), "{way}, round {round}");
            slots(&mut s, "1");
            holds(&s, &format!("{way}, one slot again, round {round}"), &one);
            assert!(is_steel(&s, "Bar (2)"), "{way}, round {round}");
        }
        // The number is part of the change's one undo step.
        slots(&mut s, "2");
        run(&mut s, "edit.undo", json!({}));
        holds(&s, &format!("{way}, undone"), &one);
        run(&mut s, "edit.redo", json!({}));
        holds(&s, &format!("{way}, redone"), &two);
    }
}

/// The same when the count is changed in the pattern itself, by a configuration, or right after opening. The
/// Join uses the copy up, so no body of the model is called `Bar (2)` before the change.
#[test]
fn the_copy_keeps_its_name_however_the_cut_gets_another_piece() {
    let two = [TWO[0], TWO[1], ("Bar (2)", 5600.0, [32.0, 40.0, 0.0]), NEW];
    let mut s = slotted_bar();
    copy(&mut s, "Copy", 40);
    run(&mut s, "timeline.edit", json!({"feature": "Slots", "set": {"pattern.count1": 2}}));
    holds(&s, "timeline.edit", &two);

    let mut s = slotted_bar();
    copy(&mut s, "Copy", 40);
    let again = json!({"features": ["Slot"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20});
    run(&mut s, "timeline.redefine", json!({"feature": "Slots", "command": "solid.pattern.rectangular", "params": again}));
    holds(&s, "timeline.redefine", &two);

    let mut s = slotted_bar();
    copy(&mut s, "Copy", 40);
    run(&mut s, "config.configure", json!({"params": ["n"]}));
    run(&mut s, "config.row", json!({"name": "Two", "values": {"param:n": "2"}}));
    run(&mut s, "config.activate", json!({"row": "Two"}));
    holds(&s, "config.activate", &two);

    let mut s = slotted_bar();
    copy(&mut s, "Copy", 40);
    run(&mut s, "solid.box", json!({"length": 100, "width": 4, "height": 4, "corner": [-5, 48, 3], "body_name": "Rod", "name": "RodBox"}));
    run(&mut s, "solid.combine", json!({"target": "Rod", "tools": ["Bar (2)"], "operation": "join", "name": "Joined"}));
    // The rod's 1600 mm³ and the copy, less the 4 x 4 mm that they share over the copy's length.
    let mut opened = afresh(&s);
    for (when, s) in [("the copy used up", &mut s), ("the copy used up, just opened", &mut opened)] {
        holds(s, when, &[ONE[0], ONE[1], ("Rod", 9600.0 + 1600.0 - 48.0 * 16.0, [-5.0, 40.0, 0.0])]);
        slots(s, "2");
        holds(s, when, &[TWO[0], TWO[1], NEW, ("Rod", 5600.0 + 1600.0 - 28.0 * 16.0, [-5.0, 40.0, 0.0])]);
    }
}

/// A copy made beside the session and taken into it counts too, as one made in it. So it does when the
/// change is undone and made again there.
#[test]
fn a_copy_taken_from_a_computed_session_keeps_its_name() {
    let mut s = slotted_bar();
    let mut computed = s.scratch();
    copy(&mut computed, "Copy", 40);
    s.accept_computed(computed).unwrap();
    let one = [ONE[0], ONE[1], ("Bar (2)", 9600.0, [12.0, 40.0, 0.0])];
    let two = [TWO[0], TWO[1], ("Bar (2)", 5600.0, [32.0, 40.0, 0.0]), NEW];
    holds(&s, "taken in", &one);
    slots(&mut s, "2");
    holds(&s, "two slots", &two);
    run(&mut s, "edit.undo", json!({}));
    holds(&s, "undone", &one);
    let mut computed = s.scratch();
    slots(&mut computed, "2");
    s.accept_computed(computed).unwrap();
    holds(&s, "two slots, computed", &two);
}

/// A second rectangle in the cut's sketch splits the bar again. While the sketch is open the copy is out of
/// the model, and its name is still its own when the sketch is finished, in the session or beside it.
#[test]
fn a_cut_whose_sketch_gets_another_profile_leaves_the_copy_its_name() {
    for beside in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Bar", "name": "Box"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -5], "p1": [12, 25]}));
        run(&mut s, "sketch.finish", json!({}));
        let cut = json!({"sketch": "S", "distance": 30, "direction": "symmetric", "operation": "cut", "targets": ["Bar"], "name": "Slot"});
        run(&mut s, "solid.extrude", cut);
        copy(&mut s, "Copy", 40);
        steel(&mut s, "Bar (2)");
        run(&mut s, "sketch.edit", json!({"sketch": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, -5], "p1": [32, 25]}));
        if beside {
            let mut computed = s.scratch();
            run(&mut computed, "sketch.finish", json!({}));
            s.accept_computed(computed).unwrap();
        } else {
            run(&mut s, "sketch.finish", json!({}));
        }
        // The cut keeps the name on the piece beside the first slot, so the new one is the end of the bar.
        let want = [
            ("Bar", 3600.0, [12.0, 0.0, 0.0]),
            ("Bar (1)", 2000.0, [0.0, 0.0, 0.0]),
            ("Bar (2)", 3600.0, [12.0, 40.0, 0.0]),
            ("Bar (3)", 5600.0, [32.0, 0.0, 0.0]),
        ];
        holds(&s, if beside { "finished beside the session" } else { "finished" }, &want);
        assert!(is_steel(&s, "Bar (2)") && !is_steel(&s, "Bar (3)"));
    }
}

/// Two patterns of slots grow by one parameter, and the names both new pieces would get are those of two
/// copies: the pieces get different ones.
#[test]
fn two_cuts_that_split_a_body_together_choose_different_names() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "1", "unit": "none"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Bar", "name": "Box"}));
    slot(&mut s, "Slot", 10);
    slot(&mut s, "End", 30);
    row(&mut s, "Slot", "Slots", 40);
    row(&mut s, "End", "Ends", 24);
    copy(&mut s, "First", 40);
    copy(&mut s, "Second", 80);
    steel(&mut s, "Bar (3)");
    let names = |s: &Session| bodies(s).into_iter().map(|(name, ..)| name).collect::<Vec<_>>();
    assert_eq!(names(&s), ["Bar", "Bar (1)", "Bar (2)", "Bar (3)", "Bar (4)"]);
    slots(&mut s, "2");
    let two = bodies(&s);
    assert_eq!(names(&s), ["Bar", "Bar (1)", "Bar (2)", "Bar (3)", "Bar (4)", "Bar (5)", "Bar (6)"]);
    let y = |name: &str| two.iter().find(|(n, ..)| n == name).unwrap().2[1];
    assert_eq!(["Bar (3)", "Bar (4)", "Bar (5)", "Bar (6)"].map(y), [40.0, 80.0, 0.0, 0.0]);
    assert!(is_steel(&s, "Bar (3)") && !is_steel(&s, "Bar (5)") && !is_steel(&s, "Bar (6)"));
    assert_eq!(bodies(&afresh(&s)), two);
}

/// A design saved with the piece called `Bar (2)` opens so, and the next command leaves it so: with the
/// names stored, and without the piece's own, as an older build could save it.
#[test]
fn a_design_saved_with_the_names_the_other_way_round_keeps_them() {
    let mut s = slotted_bar();
    copy(&mut s, "Copy", 40);
    let mut doc = (*s.doc).clone();
    doc.params.iter_mut().find(|p| p.name == "n").unwrap().expr = "2".into();
    let saved = [TWO[0], TWO[1], ("Bar (2)", 3600.0, [12.0, 0.0, 0.0]), ("Bar (2) (2)", 5600.0, [32.0, 40.0, 0.0])];
    for (piece, copied) in [(vec!["Bar (2)".to_string()], "Bar (2) (2)"), (Vec::new(), "Bar (2)")] {
        for f in &mut doc.features {
            match f.name.as_str() {
                "Slots" => f.body_names.clone_from(&piece),
                "Copy" => f.body_names = vec![copied.to_string()],
                _ => {}
            }
        }
        let mut s = Session::new(doc.clone());
        s.refresh();
        assert_eq!(bodies(&s).len(), 4);
        holds(&s, "opened", &saved);
        run(&mut s, "parameters.add", json!({"name": "other", "expression": "5"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 200, 0], "body_name": "Zed", "name": "Zed"}));
        let [a, b, c, d] = saved;
        holds(&s, "after the next command", &[a, b, c, d, ("Zed", 125.0, [0.0, 200.0, 0.0])]);
    }
}

/// The design is evaluated once more where a name clashes, and not where none does: with a copy of another
/// name, or once the piece's number is stored.
#[test]
fn only_a_clash_evaluates_the_design_again() {
    let count = |s: &mut Session, n: &str| {
        let before = s.evaluations;
        slots(s, n);
        s.evaluations - before
    };
    let mut other = slotted_bar();
    copy(&mut other, "Copy", 40);
    run(&mut other, "body.rename", json!({"body": "Bar (2)", "name": "Other"}));
    let [first, back, second] = ["2", "1", "2"].map(|n| count(&mut other, n));
    let mut clash = slotted_bar();
    copy(&mut clash, "Copy", 40);
    assert_eq!(["2", "1", "2"].map(|n| count(&mut clash, n)), [first + 1, back, second], "once, and then the number is stored");
}
