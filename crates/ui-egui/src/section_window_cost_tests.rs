//! What an open Section Analysis window costs each frame (#46315): the lengths typed in it are
//! read once for each text and design, and its list of saved sections runs no command. Both give
//! what they gave before.

use serde_json::{Value, json};
use solidcraft_engine::{Sel, Session};

use crate::dialogs::Kind;
use crate::length_input::TypedLengths;
use crate::scenario::Harness;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn reads(t: &TypedLengths) -> usize {
    t.reads.load(std::sync::atomic::Ordering::Relaxed)
}

/// The Section Analysis window open on XZ, on a box in a design with the parameter `gap`.
fn window() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name": "gap", "expression": "5 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.settle();
    h.app.session.selection = vec![Sel::Plane { name: "XZ".into(), feature: None }];
    h.app.start("inspect.section");
    h.frames(3);
    h
}

fn type_in(h: &mut Harness, distance: &str, thick: Option<&str>) {
    let Some(Kind::Section { offset, slice, thickness, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no Section window") };
    *offset = distance.into();
    *slice = thick.is_some();
    if let Some(t) = thick {
        *thickness = t.into();
    }
}

#[test]
fn an_open_section_window_reads_its_lengths_once_for_each_change() {
    let mut h = window();
    type_in(&mut h, "gap + 1", Some("gap / 2"));
    h.frames(2);
    let first = reads(&h.app.viewport.typed_lengths);
    h.frames(5);
    assert_eq!(reads(&h.app.viewport.typed_lengths), first, "still frames read nothing");
    type_in(&mut h, "gap + 2", Some("gap / 2"));
    h.frames(3);
    assert_eq!(reads(&h.app.viewport.typed_lengths), first + 1, "only the changed distance is read, once");
    h.app.session.execute("parameters.change", &json!({"name": "gap", "expression": "7 mm"})).unwrap();
    h.frames(3);
    assert_eq!(reads(&h.app.viewport.typed_lengths), first + 3, "both are read again in the changed design, once");
}

/// The kept lengths are those read anew, after every change that can move one: a parameter, the
/// design's unit, undo, another design. An inch design's are told its unit (#43852).
#[test]
fn a_kept_length_is_the_one_read_anew() {
    let lengths = TypedLengths::default();
    let texts = ["1/4", "gap", "gap + 1/8", "max(gap, 1/4)", "new = 1/4", "nowhere + 1", "3 mm"];
    let same = |s: &Session, when: &str| {
        // Twice: read, then kept. More texts than are kept, so some are read again.
        for text in texts.iter().chain(&texts[..3]).chain(&texts[..3]) {
            assert_eq!(lengths.text(s, text), s.typed_length_text(text), "`{text}` {when}");
        }
    };
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "5 mm"}));
    same(&s, "in a millimetre design");
    run(&mut s, "document.units", json!({"units": "in"}));
    same(&s, "in an inch design");
    assert_eq!(lengths.text(&s, "gap + 1/8").as_deref(), Some("gap + 1/8 in"));
    assert_eq!(lengths.text(&s, "max(gap, 1/4)"), None, "no place for the unit");
    // Without a unit `gap` takes another reading: the same text, another answer.
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "5", "unit": ""}));
    same(&s, "with the parameter changed");
    run(&mut s, "edit.undo", json!({}));
    same(&s, "after undo");
    run(&mut s, "document.units", json!({"units": "mm"}));
    same(&s, "back in millimetres");
    let mut other = Session::default();
    run(&mut other, "document.units", json!({"units": "in"}));
    run(&mut other, "parameters.add", json!({"name": "gap", "expression": "2"}));
    same(&other, "in another design");
    same(&s, "in the first design again");
    drop(other);
    for units in ["in", "mm", "cm"] {
        let mut next = Session::default();
        run(&mut next, "document.units", json!({"units": units}));
        same(&next, "in a design that may stand where a closed one stood");
    }
}

/// The window's cut follows the design while its text stays: a parameter it names, and the unit a
/// bare number is in.
#[test]
fn the_cut_follows_a_parameter_and_the_unit() {
    let mut h = window();
    let cut = |h: &Harness| {
        let [c] = crate::viewport::section_planes(&h.app)[..] else { panic!("one plane") };
        -c.origin.y
    };
    type_in(&mut h, "gap + 1", None);
    h.frames(3);
    assert!((cut(&h) - 6.0).abs() < 1e-9, "{}", cut(&h));
    h.app.session.execute("parameters.change", &json!({"name": "gap", "expression": "7 mm"})).unwrap();
    h.frames(3);
    assert!((cut(&h) - 8.0).abs() < 1e-9, "the parameter: {}", cut(&h));
    h.app.session.execute("document.units", &json!({"units": "in"})).unwrap();
    h.frames(3);
    assert!((cut(&h) - 32.4).abs() < 1e-9, "the unit: {}", cut(&h));
}

/// The list runs no command: a command is refused while a file dialog is open, and the rows went
/// away until it closed. They follow the design with no command of the window's own.
#[test]
fn the_saved_sections_stay_listed_while_no_command_runs() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 15, "save": "Cut A"})).unwrap();
    crate::dialogs::edit_section_plane(&mut h.app, None);
    h.frames(3);
    let listed = |name: &str| crate::scenario::handle_at(&format!("section:delete:{name}")).is_some();
    assert!(listed("Cut A"));
    h.app.begin_file_task(std::future::pending::<()>(), |_, ()| {});
    h.frames(3);
    assert!(h.app.run("inspect.section.list", json!({})).is_err(), "no command runs now");
    assert!(listed("Cut A"), "the row stays");
    let mut edit = |id: &str, p: Value| {
        h.app.session.execute(id, &p).unwrap();
        h.frames(3);
    };
    edit("inspect.section.rename", json!({"section": "Cut A", "name": "Cut B"}));
    assert!(listed("Cut B") && !listed("Cut A"), "renamed");
    edit("edit.undo", json!({}));
    assert!(listed("Cut A") && !listed("Cut B"), "rename undone");
    edit("inspect.section.delete", json!({"section": "Cut A"}));
    assert!(!listed("Cut A"), "deleted");
}

/// The window lists the saved sections, and marks the one on show, as `inspect.section.list` gives
/// them, whatever changed them.
#[test]
fn the_window_lists_the_saved_sections_as_the_command_does() {
    let mut s = Session::default();
    let same = |s: &mut Session, when: &str| {
        let list = run(s, "inspect.section.list", json!({}));
        let names: Vec<&str> = list["sections"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
        let read: Vec<&str> = s.doc.saved_sections.iter().map(|x| x.name.as_str()).collect();
        let shown = s.saved_section_on_show().map(|x| x.name.clone());
        assert_eq!(read, names, "{when}");
        assert_eq!(shown.as_deref(), list["shown"].as_str(), "{when}");
        (read.join(","), shown)
    };
    let on = |name: &str| Some(name.to_string());
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    assert_eq!(same(&mut s, "none saved"), (String::new(), None));
    run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 15, "save": "Wall"}));
    run(&mut s, "inspect.section", json!({"plane": "YZ", "at": 20}));
    assert_eq!(same(&mut s, "another cut on show"), ("Wall".into(), None));
    run(&mut s, "inspect.section.save", json!({"name": "End"}));
    assert_eq!(same(&mut s, "two saved"), ("Wall,End".into(), on("End")));
    run(&mut s, "inspect.section.show", json!({"section": "Wall"}));
    assert_eq!(same(&mut s, "the other shown"), ("Wall,End".into(), on("Wall")));
    run(&mut s, "inspect.section.rename", json!({"section": "Wall", "name": "Inner"}));
    assert_eq!(same(&mut s, "renamed"), ("Inner,End".into(), on("Inner")));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(same(&mut s, "rename undone"), ("Wall,End".into(), on("Wall")));
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "inspect.section.delete", json!({"section": "Inner"}));
    assert_eq!(same(&mut s, "deleted"), ("End".into(), None));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(same(&mut s, "delete undone").0, "Inner,End");
    run(&mut s, "inspect.section", json!({"clear": true}));
    assert_eq!(same(&mut s, "nothing on show"), ("Inner,End".into(), None));
}
