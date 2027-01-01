//! #40688: a cut or a join that leaves a body in pieces keeps the body's name on the piece it first
//! gave it to, and so does a copy, also where an edit has made another piece the largest since.

use super::split_copies::{bar, check, copy_features, paste, resize, same, shown, slot, u};
use super::*;

/// How the body is left in pieces, and the volumes once another piece is made the largest and the
/// slot, 1 mm wide, has cut the piece with the name.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Parted {
    /// The bar 20 long less 1 mm at x = 17, then 60 long: 17 mm, slotted, and 42 mm.
    Cut,
    /// The U less 1 mm at z = 12 across both legs, the wide leg then up to z = 22: 10 x 10 x 9 of it,
    /// slotted, 4 x 10 x 27 of the thin one, and the base with 2 mm of both, 3000 + 14 x 10 x 2.
    CutAcrossLegs,
    /// The bar and a block 8 long joined to it, which touch along one edge once a second join makes
    /// the bar 30 long. The block is then 60 long: the bar, slotted, and 60 x 10 x 10.
    Join,
}

const ALL: [Parted; 3] = [Parted::Cut, Parted::CutAcrossLegs, Parted::Join];

impl Parted {
    fn body(self) -> &'static str {
        if self == Parted::CutAcrossLegs { "U" } else { "Body1" }
    }

    fn volumes(self) -> &'static [f64] {
        match self {
            Parted::Cut => &[85.0, 1445.0, 4200.0],
            Parted::CutAcrossLegs => &[45.0, 765.0, 1080.0, 3280.0],
            Parted::Join => &[150.0, 2550.0, 6000.0],
        }
    }

    fn make(self, s: &mut Session) {
        if self == Parted::CutAcrossLegs { u(s) } else { bar(s) }
    }

    /// Leave `body` in pieces, and slot the one that keeps the name.
    fn part(self, s: &mut Session, body: &str) {
        let slab = |size: [u32; 3], corner: [i32; 3]| {
            let [length, width, height] = size;
            json!({"length": length, "width": width, "height": height, "corner": corner, "operation": "cut", "targets": [body], "name": "Part cut"})
        };
        match self {
            Parted::Cut => _ = run(s, "solid.box", slab([1, 30, 30], [17, -10, -10])),
            Parted::CutAcrossLegs => _ = run(s, "solid.box", slab([60, 30, 1], [-10, -10, 12])),
            Parted::Join => {
                for (name, length, corner) in [("Block", 8, [30, 10, 0]), ("Longer", 15, [15, 0, 0])] {
                    let join =
                        json!({"length": length, "width": 10, "height": 10, "corner": corner, "operation": "join", "targets": [body], "name": name});
                    run(s, "solid.box", join);
                }
            }
        }
        slot(s, body);
    }

    fn part_and_resize(self, s: &mut Session) {
        self.part(s, self.body());
        match self {
            Parted::Join => _ = run(s, "timeline.edit", json!({"feature": "Block", "set": {"length": 60}})),
            _ => resize(s, self.body()),
        }
    }

    /// The design with component `Part`, which parts a body it made or was given.
    fn component(self, from_outside: bool) -> (Session, u64) {
        let mut s = Session::default();
        if from_outside {
            self.make(&mut s);
        }
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap();
        if from_outside {
            run(&mut s, "component.move_bodies", json!({"bodies": [self.body()], "component": "Part"}));
            run(&mut s, "component.activate", json!({"component": "Part"}));
        } else {
            self.make(&mut s);
        }
        self.part_and_resize(&mut s);
        run(&mut s, "component.activate", json!({"component": 0}));
        (s, part)
    }
}

fn reopens_the_same(s: &Session, what: &str) {
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(same(&shown(&reopened), &shown(s)), "{what}: reopened");
}

/// Copy and Paste Features, twice, and a copy of the copy.
#[test]
fn a_pasted_cut_or_join_gives_the_name_to_the_piece_its_original_does() {
    for parted in ALL {
        let mut s = Session::default();
        parted.make(&mut s);
        parted.part_and_resize(&mut s);
        let all: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
        let copy = copy_features(&mut s, &all, 90.0);
        paste(&mut s, 180.0);
        copy_features(&mut s, &copy, 180.0);
        let what = format!("{parted:?}");
        check(&s, parted.volumes(), &[[0.0, 90.0, 0.0], [0.0, 180.0, 0.0], [0.0, 270.0, 0.0]], &what);
        reopens_the_same(&s, &what);
    }
}

/// Paste New, twice, and a copy of the copy, of a component that made the body and of one the body
/// came into from outside.
#[test]
fn a_component_copied_with_a_cut_or_joined_body_gives_the_name_to_the_same_piece() {
    for parted in ALL {
        for from_outside in [false, true] {
            let what = format!("{parted:?}, from outside: {from_outside}");
            let (mut s, part) = parted.component(from_outside);
            let copy = |s: &mut Session, part: u64, y: f64| {
                run(s, "component.paste_new", json!({"component": part, "translate": [0, y, 0]}))["component"].as_u64().unwrap()
            };
            let first = copy(&mut s, part, -90.0);
            copy(&mut s, part, -180.0);
            copy(&mut s, first, -180.0);
            check(&s, parted.volumes(), &[[0.0, -90.0, 0.0], [0.0, -180.0, 0.0], [0.0, -270.0, 0.0]], &what);
            reopens_the_same(&s, &what);
        }
    }
}

#[test]
fn a_cut_or_joined_body_pasted_into_another_design_gives_the_name_to_the_same_piece() {
    for parted in ALL {
        for from_outside in [false, true] {
            let what = format!("{parted:?}, from outside: {from_outside}");
            let (s, part) = parted.component(from_outside);
            let occurrence = s.doc.occurrence_of(part).unwrap().id;
            let copy = crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap();
            let mut target = Session { foreign_copy: Some(std::sync::Arc::new(copy)), ..Session::default() };
            for _ in 0..2 {
                run(&mut target, "component.paste_from_design", json!({}));
            }
            check(&target, parted.volumes(), &[[0.0; 3]], &what);
            assert!(same(&shown(&target)[..parted.volumes().len()], &shown(&s)), "{what}");
        }
    }
}

/// SolidCraft 0.72.0 saved `cut-name-on-smaller-piece-0.72.0.sc`: `Part` with the bar, the cut and the
/// slot, the bar made 60 mm long. It opens as it was saved, and both copies are equal to it.
#[test]
fn a_cut_saved_by_0_72_0_is_copied_with_the_name_on_the_piece_it_was_saved_on() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cut-name-on-smaller-piece-0.72.0.sc");
    for features in [false, true] {
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        let opened = s.doc.features.clone();
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently") && s.doc.features == opened, "{said}");
        run(&mut s, "component.activate", json!({"component": if features { "Part" } else { "root" }}));
        if features {
            copy_features(&mut s, &["Bar", "Part cut", "Slot"].map(String::from), 90.0);
        } else {
            let part = s.doc.components.iter().find(|c| c.name == "Part").unwrap().id;
            run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 90, 0]}));
        }
        check(&s, Parted::Cut.volumes(), &[[0.0, 90.0, 0.0]], &format!("features: {features}"));
    }
}

/// A cut pasted without the bar cuts what the original left of it, and gives the name to the largest
/// piece of that, as a new cut does: 14 mm of the 17, not the 2 mm on the side its original kept.
#[test]
fn a_cut_pasted_alone_gives_the_name_to_the_largest_piece() {
    let mut s = Session::default();
    bar(&mut s);
    let cut = json!({"length": 1, "width": 30, "height": 30, "corner": [17, -10, -10], "operation": "cut", "targets": ["Body1"], "name": "Part cut"});
    run(&mut s, "solid.box", cut);
    run(&mut s, "timeline.copy", json!({"features": ["Part cut"]}));
    run(&mut s, "timeline.paste", json!({"translate": [-15, 0, 0]}));
    assert!((named_body_volume(&mut s, "Body1") - 1400.0).abs() < 1e-6, "{:?}", shown(&s));
}

/// Break Link puts the linked design's features in place of its import. A cut or a join made here of
/// the linked body keeps the names of its pieces, so the slot stays on its piece and the history comes in.
#[test]
fn break_link_keeps_the_names_of_a_cut_or_joined_linked_body() {
    let dir = std::env::temp_dir().join(format!("solidcraft-cut-break-link-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for parted in ALL {
        let path = dir.join(format!("{parted:?}.sc"));
        let mut part = Session::default();
        parted.make(&mut part);
        run(&mut part, "body.rename", json!({"body": parted.body(), "name": "Plate"}));
        run(&mut part, "file.save", json!({"path": path}));
        for slotted in [false, true] {
            let what = format!("{parted:?}, slotted: {slotted}");
            let mut s = Session::default();
            let linked = run(&mut s, "component.insert_design", json!({"path": path, "name": "Part"}))["component"].as_u64().unwrap();
            parted.part(&mut s, "Plate");
            if !slotted {
                run(&mut s, "timeline.delete", json!({"feature": "Later"}));
            }
            let named = |s: &Session| -> Vec<(String, f64)> {
                let mut bodies: Vec<_> = s.model.state().bodies.iter().map(|b| (b.name.clone(), (b.volume().unwrap() * 1e3).round())).collect();
                bodies.sort_by(|a, b| a.0.cmp(&b.0));
                bodies
            };
            let before = named(&s);
            let out = run(&mut s, "component.break_link", json!({"component": linked}));
            assert_eq!(out["history"], true, "{what}: {out}");
            assert_eq!(named(&s), before, "{what}");
            reopens_the_same(&s, &what);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
