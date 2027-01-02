use super::*;
use crate::browser_links::LinkState;
use crate::scenario::{Harness, handle_at, rect_of};
use crate::semantic_content::{self, ContentOwner, ContentRequest};
use crate::ui_kit::{LayoutMode, SHELL_GAP};

/// The group a `browser.group` reply made.
fn made_group(reply: &Value) -> ObjectId {
    ObjectId::from_json(&reply["group"]).unwrap()
}

#[test]
fn clicked_browser_folders_toggle_visibility_with_v() {
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        let mut h = Harness::new();
        h.app.ui.layout = mode;
        for (name, x) in [("One", 0), ("Two", 20)] {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
        }
        let group =
            h.app.run("browser.group", json!({"component":0,"folder":"bodies","items":["One"],"name":"Group"})).unwrap()["group"].as_u64().unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":5})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("construct.plane.offset", json!({"base":"XY","offset":20})).unwrap();
        h.app.run("browser.visibility", json!({"items":["Two"],"visible":false})).unwrap();
        h.settle();
        for (label, key) in [
            ("Bodies", "c0/bodies".into()),
            ("Sketches", "c0/sketches".into()),
            ("Construction", "c0/construction".into()),
            ("Group", format!("c0/g{group}")),
        ] {
            h.app.run("select.set", json!({"items":[Sel::Body {name:"One".into()}]})).unwrap();
            let before = h.app.session.visibility.clone();
            let mut hidden = before.clone();
            hidden.hidden_folders.push(key.clone());
            h.step(&json!({"click":{"handle":format!("row:{label}")}})).unwrap();
            h.step(&json!({"key":"V"})).unwrap();
            assert_eq!(h.app.session.visibility, hidden, "{mode:?}: V hides {label}, leaving individual items alone");
            h.step(&json!({"key":"V"})).unwrap();
            assert_eq!(h.app.session.visibility, before, "V shows the same folder again");
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.visibility, hidden);
            h.app.run("edit.redo", json!({})).unwrap();
            assert_eq!(h.app.session.visibility, before);
            // Restore expansion so the later group row is still reachable.
            h.step(&json!({"click":{"handle":format!("row:{label}")}})).unwrap();
        }
    }
}

/// #14554: V on the Origin row of the Browser shows or hides the whole Origin, as it does for a folder.
#[test]
fn v_on_the_clicked_origin_row_hides_the_origin() {
    let mut h = Harness::new();
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"operation":"new_body","body_name":"One"})).unwrap();
    h.settle();
    assert!(h.app.origin_shown());
    h.step(&json!({"click":{"handle":"row:Origin"}})).unwrap();
    h.step(&json!({"key":"V"})).unwrap();
    assert!(!h.app.origin_shown(), "V hides the Origin picked in the Browser");
    h.step(&json!({"key":"V"})).unwrap();
    assert!(h.app.origin_shown(), "V shows it again");
}

/// #10526: New Group from the root's context menu in a design with no bodies yet makes a group
/// the Browser shows, and a body made later can be dropped into it.
#[test]
fn a_new_group_in_a_folder_with_nothing_in_it_yet_shows() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.settle();
    assert!(handle_at("row:Bodies").is_none(), "no bodies, no Bodies folder");
    // What the root's New Group item runs.
    group_action(&mut h.app, "ui.newGroup", &json!({"component": 0}));
    h.settle();
    let group = h.app.session.doc.browser_groups.first().map(|g| (g.id, g.name.clone())).expect("New Group makes a group");
    assert!(handle_at(&format!("row:{}", group.1)).is_some(), "the new group shows in the Browser");
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"operation":"new_body","body_name":"One"})).unwrap();
    h.settle();
    h.step(&json!({"drag":[{"handle":"row:One"},{"handle":format!("row:{}", group.1)}]})).unwrap();
    h.settle();
    let items = h.app.session.doc.browser_group(group.0).map(|g| g.items.len()).unwrap_or(0);
    assert_eq!(items, 1, "the body went into the group");
}

/// #27732: New Group on a placed component's menu shows the group it makes. The placement's row
/// starts closed, and its folder and groups fold under the placement's own key, so the placement,
/// its Bodies folder and the new group open there.
#[test]
fn a_new_group_from_a_placements_menu_shows_under_that_placement() {
    let (mut h, component, occurrence) = crate::test_support::component_box();
    h.app.home.open = false;
    h.settle();
    let menu = crate::context_menu::items(&h.app, &Target::Occurrence { path: vec![occurrence] });
    let organize = menu.iter().find(|i| i.label == "Organize").expect("a placement's menu has Organize");
    let new_group = organize.children.iter().find(|i| i.id == "ui.newGroup").cloned().expect("one placement keeps New Group");
    crate::context_menu::run_item(&mut h.app, &new_group, Pos2::ZERO);
    h.settle();
    let group = h.app.session.doc.browser_groups.first().map(|g| (g.component, g.folder.clone(), g.name.clone())).expect("New Group makes a group");
    assert_eq!((group.0, group.1.as_str()), (component, "bodies"), "the group is for the component's bodies");
    assert!(handle_at(&format!("row:{}", group.2)).is_some(), "the new group shows in the Browser: {:?}", crate::scenario::handles("row:"));
}

/// #10005: F2 on a group picked in the Browser opens its Rename box, as for other rows, and the
/// typed name renames the group, at the top level and inside a component; a body selected
/// alongside does not take the rename from the clicked group.
#[test]
fn f2_on_a_clicked_browser_group_renames_the_group() {
    for inside_component in [false, true] {
        let (mut h, component) = if inside_component {
            let (h, component, _) = crate::test_support::component_box();
            (h, component)
        } else {
            let mut h = Harness::new();
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Body1"})).unwrap();
            (h, 0)
        };
        // The group's row sits inside a placement, which starts closed (#9274).
        h.app.preferences.browser_components_open = true;
        let body = h.app.session.model.state().bodies[0].name.clone();
        let group = made_group(&h.app.run("browser.group", json!({"component":component,"folder":"bodies","items":[body],"name":"Group"})).unwrap());
        h.app.preferences.browser_bodies_folders = crate::prefs::BodiesFolders::Always;
        h.settle();
        let world_body = crate::open_meshing::session_world(&h.app.session).bodies[0].name.clone();
        h.app.run("select.set", json!({"items":[Sel::Body { name: world_body.clone() }]})).unwrap();
        h.step(&json!({"click":{"handle":"row:Group"}})).unwrap();
        h.step(&json!({"key":"F2"})).unwrap();
        h.frames(2);
        let what = h.app.menu.rename.as_ref().map(|r| (r.what.clone(), r.text.clone()));
        assert_eq!(
            what,
            Some((crate::context_menu::RenameWhat::Group(group), "Group".to_string())),
            "component {inside_component}: F2 renames the group"
        );
        h.step(&json!({"text":"Fasteners"})).unwrap();
        h.frames(1);
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        assert!(h.app.menu.rename.is_none());
        let names: Vec<&str> = h.app.session.doc.browser_groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Fasteners"], "component {inside_component}: Enter renames the group; status {:?}", h.app.status);
        assert!(crate::open_meshing::session_world(&h.app.session).body(&world_body).is_some(), "the body keeps its name");
    }
}

/// #15331: F2 renames the saved view whose row under Named Views was clicked last, and the
/// view's menu shows F2. A click on another row drops the view.
#[test]
fn f2_on_a_clicked_saved_view_renames_the_view() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"One"})).unwrap();
    let new_view = crate::context_menu::items(&h.app, &crate::context_menu::Target::NamedViews)
        .into_iter()
        .find(|i| i.label == "New Named View")
        .expect("Named Views offers New Named View");
    crate::context_menu::run_item(&mut h.app, &new_view, pos2(0.0, 0.0));
    let name = h.app.session.doc.named_views.first().map(|v| v.name.clone()).expect("a saved view");
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::NamedView { name: name.clone() });
    assert_eq!(items.iter().find(|i| i.label == "Rename").map(|i| i.shortcut.as_str()), Some("F2"));
    h.app.tree.expanded.insert("namedviews".into());
    h.app.preferences.browser_bodies_folders = crate::prefs::BodiesFolders::Always;
    h.settle();

    h.step(&json!({"click":{"handle":format!("row:{name}")}})).unwrap();
    h.step(&json!({"key":"F2"})).unwrap();
    h.frames(2);
    let what = h.app.menu.rename.as_ref().map(|r| (r.what.clone(), r.text.clone()));
    assert_eq!(what, Some((crate::context_menu::RenameWhat::View(name.clone()), name.clone())), "F2 renames the clicked view");
    h.step(&json!({"text":"Front detail"})).unwrap();
    h.frames(1);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    let names: Vec<&str> = h.app.session.doc.named_views.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["Front detail"]);
    // The pick follows the new name, so F2 again renames the same view.
    h.step(&json!({"key":"F2"})).unwrap();
    h.frames(2);
    let what = h.app.menu.rename.as_ref().map(|r| r.what.clone());
    assert_eq!(what, Some(crate::context_menu::RenameWhat::View("Front detail".into())), "a second F2 renames the renamed view");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);

    // A click on a body row picks the body instead: F2 renames the body, not the view.
    h.step(&json!({"click":{"handle":"row:One"}})).unwrap();
    h.step(&json!({"key":"F2"})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.menu.rename.as_ref().map(|r| &r.what), Some(crate::context_menu::RenameWhat::Body(b)) if b == "One"));
}

/// #10654: a refused inline rename keeps the editor open and says why, instead of closing
/// silently and leaving the old name; the name can then be corrected without a click.
#[test]
fn a_refused_inline_rename_keeps_the_editor_and_shows_the_error() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"B"})).unwrap();
    h.app.preferences.browser_bodies_folders = crate::prefs::BodiesFolders::Always;
    h.settle();
    // Open B's name for editing in its row (a delayed second click) and type a taken name.
    h.step(&json!({"click":{"handle":"row:B"}})).unwrap();
    h.frames(30);
    h.step(&json!({"click":{"handle":"row:B"}})).unwrap();
    h.frames(30);
    assert!(h.app.menu.rename.as_ref().is_some_and(|r| r.inline), "B's row is being renamed");
    // A taken name is numbered (#25147); a name over 128 characters is still refused.
    h.step(&json!({"text":"x".repeat(129)})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_some(), "the editor stays open after a refused rename");
    let (text, _, error) = h.app.status.clone().expect("the refusal is shown");
    assert!(error && text.contains("128 characters"), "{text}");
    assert!(h.app.session.world_state().unwrap().body("B").is_some(), "the body keeps its name");
    h.step(&json!({"text":"C"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.session.world_state().unwrap().body("C").is_some(), "the name can be corrected at once; status {:?}", h.app.status);
}

/// A Browser group's inline editor keeps a refused name too, with the reason, and takes the
/// corrected one.
#[test]
fn a_refused_inline_group_rename_keeps_the_editor() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
    let group = made_group(&h.app.run("browser.group", json!({"folder":"bodies","items":["A"],"name":"Held"})).unwrap());
    h.app.preferences.browser_bodies_folders = crate::prefs::BodiesFolders::Always;
    h.settle();
    h.step(&json!({"click":{"handle":"row:Held"}})).unwrap();
    h.frames(30);
    h.step(&json!({"click":{"handle":"row:Held"}})).unwrap();
    h.frames(30);
    assert!(h.app.menu.rename.as_ref().is_some_and(|r| r.inline), "the group's row is being renamed");
    h.step(&json!({"text":"x".repeat(200)})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_some(), "the editor stays open after a refused rename");
    let (text, _, error) = h.app.status.clone().expect("the refusal is shown");
    assert!(error && text.contains("1…128 characters"), "{text}");
    h.step(&json!({"text":"Kept"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc.browser_group(group).map(|g| g.name.as_str()), Some("Kept"));
}

/// #25301: a group made with Group Selected shows the exact name typed in the Browser row rather
/// than baking " (2)" into its label, while its item count stays in the muted trailing count slot.
#[test]
fn group_selected_and_renamed_shows_exact_name_without_count_suffix_in_label() {
    let mut h = Harness::new();
    for (name, x) in [("Left", 0), ("Right", 20)] {
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
    }
    group_action(&mut h.app, "ui.groupSelected", &json!({"component": 0, "folder": "bodies", "items": ["Left", "Right"]}));
    h.settle();
    let group = h.app.session.doc.browser_groups.first().expect("Group Selected creates a group");
    let id = group.id;
    assert_eq!(group.name, "Group1");
    assert!(handle_at("row:Group1").is_some(), "initial group row uses its plain name");
    assert!(handle_at("row:Group1 (2)").is_none(), "item count is not baked into the group label");

    h.step(&json!({"click":{"handle":"row:Group1"}})).unwrap();
    h.step(&json!({"key":"F2"})).unwrap();
    h.frames(2);
    h.step(&json!({"text":"Brackets"})).unwrap();
    h.frames(1);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();

    assert_eq!(h.app.session.doc.browser_group(id).map(|g| g.name.as_str()), Some("Brackets"));
    assert!(handle_at("row:Brackets").is_some(), "renamed group row shows the exact typed name");
    assert!(handle_at("row:Brackets (2)").is_none(), "renamed two-item group must not look like a duplicate (2)");
    assert!(rect_of("row_label:Brackets").is_some(), "the painted row label is Brackets");
    let rows = super::arrange(&h.app.session.doc, 0, "bodies", "c0", super::entries(&h.app, 0, "bodies"));
    let grouped = rows.iter().find_map(|row| match row {
        super::cache::Row::Group(g) if g.id == id => Some((g.label.as_str(), g.count)),
        _ => None,
    });
    assert_eq!(grouped, Some(("Brackets", 2)), "cached group keeps exact label and separate item count");
}

/// Renaming a component to a name another component has takes the next free number; a name
/// nobody has stays as typed.
#[test]
fn a_component_renamed_to_a_taken_name_takes_the_next_number() {
    let mut h = Harness::new();
    let id = |v: Value| v["component"].as_u64().unwrap();
    let a = id(h.app.run("component.create", json!({"name": "Bracket"})).unwrap());
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let b = id(h.app.run("component.create", json!({"name": "Plate"})).unwrap());
    let name_of = |h: &Harness, c: u64| h.app.session.doc.components.iter().find(|k| k.id == c).map(|k| k.name.clone()).unwrap();
    let rename = |h: &mut Harness, c: u64, text: &str| {
        let r = crate::context_menu::Rename {
            what: crate::context_menu::RenameWhat::Component(c),
            text: text.into(),
            at: egui::Pos2::ZERO,
            focused: false,
            inline: true,
            inline_id: None,
            session: h.app.session.uid,
        };
        crate::context_menu::commit_rename(&mut h.app, &r).unwrap();
    };
    rename(&mut h, b, "Bracket");
    assert_eq!(name_of(&h, b), "Bracket (2)");
    assert_eq!(name_of(&h, a), "Bracket", "the other keeps its name");
    rename(&mut h, b, "Bracket (2)");
    assert_eq!(name_of(&h, b), "Bracket (2)", "its own name is not taken");
    rename(&mut h, a, "Base");
    assert_eq!(name_of(&h, a), "Base");
}

/// A placement with a name of its own, as an import gives it, shows that name in its row: F2, a
/// slow second click and the menu's Rename edit it, and the menu's Rename Component the part's.
/// A placement named after its component still renames the component (#33891).
#[test]
fn renaming_a_placement_edits_the_name_its_row_shows() {
    use crate::context_menu::{RenameWhat, Target};
    let mut h = Harness::new();
    let made = h.app.run("component.create", json!({"name": "Plate"})).unwrap();
    let component = made["component"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let first = h.app.session.doc.occurrences.iter().find(|o| o.component == component).map(|o| o.id).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component": component, "translate": [20,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.rename", json!({"occurrence": second, "name": "Left plate"})).unwrap();
    let names = |h: &Harness| {
        let doc = &h.app.session.doc;
        let of = |id: u64| doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap();
        (doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap(), of(first), of(second))
    };
    let select = |h: &mut Harness, id: u64| {
        h.app.run("select.set", json!({"items": [Sel::Occurrence { path: vec![id] }]})).unwrap();
        h.settle();
    };
    select(&mut h, second);
    h.step(&json!({"key": "F2"})).unwrap();
    let begun = h.app.menu.rename.clone().expect("F2 begins a rename");
    assert_eq!((begun.what, begun.text.as_str()), (RenameWhat::Occurrence(second), "Left plate"));
    h.step(&json!({"text": "Right plate"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    assert_eq!(names(&h), ("Plate".into(), "Plate:1".into(), "Right plate".into()));

    select(&mut h, first);
    h.step(&json!({"key": "F2"})).unwrap();
    assert_eq!(h.app.menu.rename.as_ref().map(|r| r.what.clone()), Some(RenameWhat::Component(component)));
    h.step(&json!({"key": "Escape"})).unwrap();

    h.app.run("select.set", json!({"items": []})).unwrap();
    h.settle();
    let row = format!("row:occurrence:{second}");
    h.step(&json!({"click": {"handle": row}})).unwrap();
    h.frames(30);
    h.step(&json!({"click": {"handle": row}})).unwrap();
    h.frames(30);
    let inline = h.app.menu.rename.clone().expect("a slow second click begins a rename");
    assert!(inline.inline && inline.what == RenameWhat::Occurrence(second), "{inline:?}");
    h.step(&json!({"key": "Escape"})).unwrap();

    for (id, want) in [(first, vec![json!({"component": component})]), (second, vec![json!({"occurrence": second}), json!({"component": component})])]
    {
        let menu = crate::context_menu::entries(&h.app, &Target::Occurrence { path: vec![id] });
        let found: Vec<Value> = menu.into_iter().filter(|item| item.id == "ui.rename").filter_map(|item| item.params).collect();
        assert_eq!(found, want);
    }
}

#[test]
fn folder_visibility_target_clears_when_the_user_moves_on() {
    for action in
        ["body click", "selection command", "empty click", "escape", "design tab", "model edit", "tool", "save prompt escape", "save prompt cancel"]
    {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"One"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("select.set", json!({"items":[Sel::Body {name:"One".into()}]})).unwrap();
        h.settle();
        h.step(&json!({"click":{"handle":"row:Sketches"}})).unwrap();
        match action {
            "body click" => h.step(&json!({"click":{"handle":"row:One"}})).unwrap(),
            "selection command" => {
                // Explicitly picking the same body must also leave the folder target.
                h.app.run("select.set", json!({"items":[Sel::Body {name:"One".into()}]})).unwrap();
            }
            "empty click" => h.step(&json!({"click":[950,650]})).unwrap(),
            "escape" => h.step(&json!({"key":"Escape"})).unwrap(),
            "design tab" => {
                crate::documents::new_tab(&mut h.app);
                h.settle();
                crate::documents::switch(&mut h.app, 0);
                h.settle();
            }
            "model edit" => {
                h.app.run("sketch.create", json!({"plane":"XZ"})).unwrap();
                h.app.run("sketch.finish", json!({})).unwrap();
            }
            "tool" => {
                h.app.start("file.save_mesh");
                h.settle();
            }
            // A modal card has the keys while it is up, yet the click or Escape that answers it
            // still ends the folder target.
            "save prompt escape" | "save prompt cancel" => {
                h.app.docs.closing = Some(h.app.docs.active);
                h.frames(3);
                if action == "save prompt escape" {
                    h.step(&json!({"key":"Escape"})).unwrap();
                } else {
                    h.step(&json!({"click":{"handle":"dialog:Cancel"}})).unwrap();
                }
                h.frames(3);
                assert!(h.app.docs.closing.is_none(), "{action}: the card answered Cancel");
            }
            _ => panic!("unknown test action: {action}"),
        }
        h.step(&json!({"key":"V"})).unwrap();
        assert!(h.app.session.visibility.hidden_folders.is_empty(), "{action}: V must no longer target Sketches");
        if matches!(action, "body click" | "selection command") {
            assert!(!h.app.session.body_visible("One"), "{action}: normal selection shortcuts still work");
        }
    }
}

#[test]
fn folder_visibility_shortcut_does_not_take_dialog_body_picks_or_chevrons() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"One"})).unwrap();
    h.settle();
    h.step(&json!({"click":{"chevron":"Bodies"}})).unwrap();
    h.step(&json!({"key":"V"})).unwrap();
    assert!(!h.app.session.folder_hidden("c0/bodies"), "the fold arrow does not pick a visibility target");
    // The click below picks the body, so Bodies must start empty (#13098 fills in an only body).
    h.app.preferences.export_selects_only_body = false;
    h.app.start("file.save_mesh");
    h.settle();
    h.step(&json!({"click":{"handle":"row:Bodies"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Body { name: "One".into() }]);
    h.step(&json!({"key":"V"})).unwrap();
    assert!(!h.app.session.folder_hidden("c0/bodies"), "a body input consumes the folder click");
}

#[test]
fn save_mesh_add_all_and_add_visible_bodies_fill_the_bodies_input() {
    let mut h = Harness::new();
    for (name, x) in [("One", 0), ("Two", 20), ("Three", 40)] {
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
    }
    h.app.run("browser.visibility", json!({"items":["Two"],"visible":false})).unwrap();
    h.app.start("file.save_mesh");
    h.settle();
    for (button, expected) in [("Select all bodies", vec!["One", "Two", "Three"]), ("Select visible bodies", vec!["One", "Three"])] {
        let handle = crate::scenario::handles("dialog:button:").into_iter().find(|(n, _)| n.ends_with(&format!(":{button}")));
        let (handle, _) = handle.unwrap_or_else(|| panic!("{button} is shown"));
        h.step(&json!({"click":{"handle":handle}})).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        let crate::dialogs::Kind::SaveMesh(k) = &d.kind else { panic!("Save as Mesh is open") };
        let commands = crate::dialogs_save_mesh::commands(k, &d.inputs).unwrap();
        assert_eq!(commands[0].1["bodies"], json!(expected), "{button}");
        assert!(h.app.session.selection.is_empty(), "the buttons do not change the global selection");
    }
}

#[test]
fn browser_body_clicks_fill_and_toggle_save_mesh_inputs() {
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        let mut h = Harness::new();
        h.app.ui.layout = mode;
        for (name, x) in [("One", 0), ("Two", 20)] {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
        }
        h.app.start("file.save_mesh");
        h.settle();
        for (clicked, expected) in [("One", vec!["One"]), ("Two", vec!["One", "Two"]), ("One", vec!["Two"])] {
            h.step(&json!({"click":{"handle":format!("row:{clicked}")}})).unwrap();
            let d = h.app.dialog.as_ref().unwrap();
            let crate::dialogs::Kind::SaveMesh(k) = &d.kind else { panic!("Save as Mesh is open") };
            let commands = crate::dialogs_save_mesh::commands(k, &d.inputs).unwrap();
            assert_eq!(commands[0].1["bodies"], json!(expected), "{mode:?}: clicked {clicked}");
            assert!(crate::dialogs_save_mesh::ready(&d.inputs));
            assert!(h.app.session.selection.is_empty(), "dialog picks do not change the global selection");
        }
        h.step(&json!({"click":{"handle":"row:Two"}})).unwrap();
        assert!(!crate::dialogs_save_mesh::ready(&h.app.dialog.as_ref().unwrap().inputs));
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"click":{"handle":"row:One"}})).unwrap();
        assert_eq!(h.app.session.selection, vec![Sel::Body { name: "One".into() }]);
    }
}

#[test]
fn browser_body_clicks_respect_the_active_dialog_input() {
    let mut h = Harness::new();
    for (name, x) in [("One", 0), ("Two", 20)] {
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
    }
    h.app.start("solid.combine");
    h.app.dialog.as_mut().unwrap().preview_enabled = false;
    h.settle();
    h.step(&json!({"click":{"handle":"row:One"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1, "a target pick advances to Tool Bodies");
    h.step(&json!({"click":{"handle":"row:Two"}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "One".into() }]);
    assert_eq!(d.inputs[1].items, vec![Sel::Body { name: "Two".into() }]);
    h.call("ui.dialogInput", json!({"index":0}));
    h.step(&json!({"click":{"handle":"row:Two"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Body { name: "Two".into() }], "a single input replaces its pick");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.app.start("solid.fillet");
    h.settle();
    h.step(&json!({"click":{"handle":"row:One"}})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs.iter().all(|i| i.items.is_empty()), "a body is not an edge");
    assert!(h.app.session.selection.is_empty(), "an incompatible pick does not leak into the global selection");
}

#[test]
fn browser_name_rows_rename_on_a_delayed_second_click() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"One"})).unwrap();
    h.app.tree.expanded.insert("c0/features".into());
    h.settle();

    h.step(&json!({"click":{"handle":"row:One"}})).unwrap();
    assert!(h.app.menu.rename.is_none(), "the first click only selects the body");
    h.frames(30);
    h.step(&json!({"click":{"handle":"row:One"}})).unwrap();
    h.frames(30);
    assert!(matches!(
        h.app.menu.rename.as_ref(),
        Some(crate::context_menu::Rename { what: crate::context_menu::RenameWhat::Body(name), inline: true, .. }) if name == "One"
    ));

    h.step(&json!({"key":"Escape"})).unwrap();
    let feature = h.app.session.doc.features.first().map(|feature| feature.id).unwrap();
    let feature_row = format!("row:browser-feature:c0:{feature}");
    h.step(&json!({"click":{"handle":feature_row}})).unwrap();
    assert!(h.app.menu.rename.is_none(), "the first click only selects the feature");
    h.frames(30);
    h.step(&json!({"click":{"handle":feature_row}})).unwrap();
    h.frames(30);
    assert!(matches!(
        h.app.menu.rename.as_ref(),
        Some(crate::context_menu::Rename { what: crate::context_menu::RenameWhat::Feature(id), inline: true, .. }) if *id == feature
    ));
    let feature_name = h.app.session.doc.feature(feature).map(|feature| feature.name.clone()).unwrap_or_default();
    assert!(crate::scenario::handle_at(&format!("rename:{feature_name}")).is_some(), "the feature name is edited in its row");
    h.step(&json!({"text":"Renamed feature"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.feature(feature).map(|feature| feature.name.as_str()), Some("Renamed feature"));
}

/// W898: a slower second click on a weld's row in the Welds folder edits its name there: the name alone, not the type
/// beside it. The first click picks the weld, and with a dialog open the second one renames nothing.
#[test]
fn a_weld_row_renames_on_a_delayed_second_click_w898() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1600, "height": 1300}));
    let id = crate::dialogs_weld::tests::tee_weld(&mut h.app, 0);
    h.settle();
    let row = json!({"click": {"handle": "row:W1 Fillet"}});
    h.step(&row).unwrap();
    assert!(h.app.menu.rename.is_none(), "the first click only picks the weld");
    assert_eq!(crate::browser::selected_welds(&h.app), [id]);
    h.frames(30);
    h.step(&row).unwrap();
    h.frames(30);
    let rename = h.app.menu.rename.as_ref().map(|r| (r.what.clone(), r.text.clone(), r.inline));
    assert_eq!(rename, Some((crate::context_menu::RenameWhat::Weld(id), "W1".into(), true)));
    assert!(handle_at("rename:W1 Fillet").is_some(), "the name is edited in its row");
    h.step(&json!({"text": "Rib"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.doc.welds[0].name(), "Rib");
    assert!(h.app.menu.rename.is_none() && handle_at("row:Rib Fillet").is_some());

    h.app.start("solid.fillet");
    h.settle();
    for _ in 0..2 {
        h.step(&json!({"click": {"handle": "row:Rib Fillet"}})).unwrap();
        h.frames(30);
    }
    assert!(h.app.menu.rename.is_none(), "a dialog is open");
}

/// With no dialog open a construction row is selected like any other row, so a delayed second
/// click renames it.
#[test]
fn a_construction_row_renames_on_a_delayed_second_click() {
    let mut h = Harness::new();
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":20})).unwrap();
    h.app.tree.expanded.insert("c0/construction".into());
    h.settle();
    let feature = h.app.session.doc.features.last().map(|feature| feature.id).unwrap();
    let name = h.app.session.doc.feature(feature).map(|feature| feature.name.clone()).unwrap_or_default();
    let row = format!("row:{name}");
    h.step(&json!({"click":{"handle":row}})).unwrap();
    assert!(h.app.menu.rename.is_none(), "the first click only selects the plane");
    h.frames(30);
    h.step(&json!({"click":{"handle":row}})).unwrap();
    h.frames(30);
    assert!(
        matches!(h.app.menu.rename.as_ref(), Some(crate::context_menu::Rename { inline: true, .. })),
        "{:?}",
        h.app.menu.rename.as_ref().map(|r| &r.what)
    );
}

/// #30163: a double-click on a construction plane's row opens its editor instead of renaming
/// it, as its row in the Features folder does: an open sketch finishes first, and a plane of a
/// placed component is edited with that component active, which is given back afterwards.
#[test]
fn a_double_click_on_a_construction_row_edits_it() {
    let mut h = Harness::new();
    let feature = h.app.run("construct.plane.offset", json!({"base":"XY","offset":20,"name":"Datum"})).unwrap()["feature"].as_u64().unwrap();
    h.app.tree.expanded.insert("c0/construction".into());
    h.settle();
    let editing = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.editing).map(|(id, _)| id);
    let close = |h: &mut Harness| {
        crate::dialogs::cancel(&mut h.app);
        h.settle();
        // Long enough that the next click is not a double click.
        h.frames(40);
    };
    let datum = json!({"handle": "row:Datum"});
    h.step(&json!({"click": datum, "double": true})).unwrap();
    h.frames(30);
    assert!(h.app.menu.rename.is_none(), "{:?}", h.app.menu.rename.as_ref().map(|r| &r.what));
    assert_eq!(editing(&h), Some(feature), "the plane's editor opens");
    close(&mut h);

    h.app.run("sketch.create", json!({"plane":"YZ"})).unwrap();
    h.settle();
    h.step(&json!({"click": datum, "double": true})).unwrap();
    h.frames(30);
    assert_eq!(h.app.session.active_sketch, None, "the open sketch finishes");
    assert_eq!(editing(&h), Some(feature), "and the plane's editor opens");
    close(&mut h);

    let part = h.app.run("component.create", json!({"name":"Part"})).unwrap();
    let component = part["component"].as_u64().unwrap();
    let occurrence = part["occurrence"].as_u64().unwrap();
    let placement = occurrence_key(&[occurrence]);
    let peg = h.app.run("construct.plane.offset", json!({"base":"XY","offset":30,"name":"Peg"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let sketch = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.tree.expanded.insert(placement.clone());
    h.app.tree.expanded.insert(format!("{placement}/construction"));
    h.settle();
    h.step(&json!({"click": {"handle": "row:Peg"}, "double": true})).unwrap();
    h.frames(30);
    assert_eq!(editing(&h), Some(peg), "the component's plane's editor opens");
    assert_eq!(h.app.session.active_component, component, "with its component active");
    close(&mut h);
    assert_eq!(h.app.session.active_component, 0, "the design is active again");

    // The component's sketch, opened from its row, finishes, and the plane is still edited
    // with the component active.
    h.app.edit_sketch_in(sketch, Some((component, &[occurrence])));
    h.settle();
    assert_eq!((h.app.session.active_sketch, h.app.session.active_component), (Some(sketch), component));
    h.step(&json!({"click": {"handle": "row:Peg"}, "double": true})).unwrap();
    h.frames(30);
    assert_eq!(h.app.session.active_sketch, None, "the component's sketch finishes");
    assert_eq!(editing(&h), Some(peg), "the plane's editor opens");
    assert_eq!(h.app.session.active_component, component, "still with its component active");
    close(&mut h);
    assert_eq!(h.app.session.active_component, 0, "the design is active again");
}

#[test]
fn browser_sketch_rename_stays_inline() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.tree.expanded.insert("c0/sketches".into());
    h.settle();

    h.step(&json!({"click":{"handle":"row:Profile"}})).unwrap();
    assert!(h.app.menu.rename.is_none(), "the first click only selects the sketch");
    h.frames(30);
    h.step(&json!({"click":{"handle":"row:Profile"}})).unwrap();
    h.frames(30);
    assert!(matches!(
        h.app.menu.rename.as_ref(),
        Some(crate::context_menu::Rename { what: crate::context_menu::RenameWhat::Feature(_), inline: true, .. })
    ));
    assert!(crate::scenario::handle_at("rename:Profile").is_some(), "the sketch name is edited in its row");
    h.step(&json!({"text":"Profile renamed"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.features.first().map(|feature| feature.name.as_str()), Some("Profile renamed"));
}

#[test]
fn browser_edit_sketch_in_place_keeps_later_sketches_visible() {
    let mut h = Harness::new();
    for name in ["Earlier", "Guide"] {
        h.app.run("sketch.create", json!({"plane":"XY", "name":name})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[10,5]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.app.tree.expanded.insert("c0/sketches".into());
    h.settle();
    h.step(&json!({"click":{"handle":"row:Earlier"}, "button":"right"})).unwrap();
    h.step(&json!({"widget":"Edit Sketch in Place"})).unwrap();
    h.settle();
    let earlier = h.app.session.doc.find_feature("Earlier").unwrap().id;
    let guide = h.app.session.doc.find_feature("Guide").unwrap().id;
    assert_eq!(h.app.session.active_sketch, Some(earlier));
    assert!(h.app.session.selection.is_empty());
    assert!(handle_at("row:Guide").is_some());
    assert!(sketch_visible(&h.app, guide));
    assert!(h.app.session.model.state().sketch(guide).is_some());
}

#[test]
fn browser_sketches_after_history_marker_are_not_listed() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Earlier"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Later"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("timeline.roll_to", json!({"position":1})).unwrap();
    h.app.tree.expanded.insert("c0/sketches".into());
    h.settle();

    let labels: Vec<_> = drawn_rows().into_iter().map(|(label, ..)| label).collect();
    assert!(labels.contains(&"Earlier".to_owned()), "{labels:?}");
    assert!(!labels.contains(&"Later".to_owned()), "{labels:?}");
}

#[test]
fn browser_card_shrinks_and_scrolls_without_covering_history() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1400,"height":900}));
    h.settle();
    let short = rect_of("browser:card").unwrap();
    let history = rect_of("history:card").unwrap();
    assert_eq!(short.left(), SHELL_GAP);
    assert_eq!(short.width(), 250.0);
    assert_eq!(short.top(), rect_of("ribbon:card").unwrap().bottom() + SHELL_GAP);
    assert!(short.bottom() < history.top() - SHELL_GAP);
    assert!(drawn_rows().iter().all(|(_, rect, _, _)| rect.height() == 26.0));

    for i in 0..35 {
        h.app.run("sketch.create", json!({"plane":"XY", "name":format!("Sketch{i}")})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.settle();
    let tall = rect_of("browser:card").unwrap();
    assert!(tall.height() > short.height());
    assert!((tall.bottom() - (history.top() - SHELL_GAP)).abs() < 1.0, "{tall:?} {history:?}");
    assert!(h.app.viewport.rect.unwrap().contains_rect(tall));
    assert!(handle_at("row:Sketch34").is_none(), "last row starts below the scroll clip");
    let camera = h.app.cam;
    h.call("ui.scroll", json!({"x":tall.center().x,"y":tall.center().y,"delta":-1800}));
    h.settle();
    assert!(handle_at("row:Sketch34").is_some(), "scrolling must reveal the last row");
    assert_eq!(h.app.cam, camera);
    assert_eq!(rect_of("browser:card").unwrap(), tall);

    h.call("ui.set", json!({"layout":"docked"}));
    h.settle();
    assert_eq!(rect_of("browser:card").unwrap().left(), 0.0);
    assert_eq!(h.app.viewport.rect.unwrap().left(), 0.0);
    assert!(drawn_rows().iter().all(|(_, rect, _, _)| rect.height() == 26.0));
    h.call("ui.set", json!({"layout":"floating"}));
    h.app.tree.collapsed.insert("c0".into());
    h.settle();
    assert!(rect_of("browser:card").unwrap().height() < short.height());
}

/// In the compact layout, a Browser holding the History fills the window's height; the floating layout,
/// a folded Browser and a Browser beside a bottom History still hug their rows (#14566).
#[test]
fn compact_browser_holding_the_history_fills_the_window_height() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1400,"height":900}));
    h.app.run("view.history_layout", json!({"dock":"browser"})).unwrap();
    h.settle();
    assert!(h.app.preferences.history_in_browser);
    let floating = rect_of("browser:card").unwrap();
    let viewport = h.app.viewport.rect.unwrap();
    assert!(floating.bottom() < viewport.bottom() - 100.0, "the floating card still hugs its rows: {floating:?} in {viewport:?}");

    h.call("ui.set", json!({"layout":"docked"}));
    h.settle();
    let compact = rect_of("browser:card").unwrap();
    assert!(compact.height() > floating.height() + 100.0, "{compact:?} {floating:?}");
    let foot = viewport.bottom() - compact.bottom();
    assert!((-0.5..=SHELL_GAP + 0.5).contains(&foot), "{compact:?} reaches the window's foot {viewport:?}");

    set_browser_collapsed(&mut h, true);
    h.settle();
    let folded = rect_of("browser:card").unwrap();
    assert!(folded.height() < floating.height(), "a folded Browser keeps only its header: {folded:?}");
    set_browser_collapsed(&mut h, false);
    h.settle();
    assert_eq!(rect_of("browser:card").unwrap(), compact, "unfolded, it fills the column again");

    h.app.run("view.history_layout", json!({"dock":"bottom"})).unwrap();
    h.settle();
    assert!(rect_of("browser:card").unwrap().height() < compact.height() - 100.0, "History at the bottom: the Browser hugs its rows again");
}

#[test]
fn selected_row_paints_tab_soft_fill_and_accent_text_in_both_layouts() {
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        solidcraft_theme::set_dark(dark);
        for mode in [LayoutMode::Floating, LayoutMode::Docked] {
            for tab in ["MODEL", "SKETCH", "SURFACE", "MESH", "FORM", "SHEET METAL", "RENDER"] {
                let ctx = crate::fonts::test_context();
                let mut app = SolveApp::new(Default::default(), Default::default());
                app.ui.layout = mode;
                app.ui.tab = tab.into();
                app.publish_tab_accent(&ctx);
                let accent = crate::workspace::tab_accent(&Tokens::get(), tab);
                let mut row_rect = Rect::NOTHING;
                let out = crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
                    let row = Row { selected: true, label: "Selected body", dim: true, color: Some(Tokens::get().error), ..Default::default() };
                    row_rect = crate::ui_kit::tree_row(ui, egui::Id::unique("selected-row"), &row).rect.unwrap();
                });
                assert_eq!(row_rect.height(), 26.0);
                assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect == row_rect && r.fill == accent.soft)));
                assert!(
                    out.shapes
                        .iter()
                        .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Selected body" && t.fallback_color == accent.ink))
                );
            }
        }
    }
    solidcraft_theme::set_dark(previous);
}

#[test]
fn card_and_column_keep_body_eyes_menus_and_group_drops() {
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        let mut h = Harness::new();
        h.app.ui.layout = mode;
        for (name, x) in [("One", 0), ("Two", 20)] {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
        }
        let group = made_group(&h.app.run("browser.group", json!({"component":0,"folder":"bodies","items":["One"],"name":"Group"})).unwrap());
        h.settle();
        h.step(&json!({"click":{"handle":"eye:Two"}})).unwrap();
        assert!(h.app.session.visibility.hidden_bodies.iter().any(|name| name == "Two"));
        h.step(&json!({"click":{"handle":"eye:Two"}})).unwrap();
        assert!(!h.app.session.visibility.hidden_bodies.iter().any(|name| name == "Two"));
        h.step(&json!({"click":{"handle":"row:Two"},"button":"right"})).unwrap();
        assert!(matches!(&h.app.menu.target, crate::context_menu::Target::Body { name } if name == "Two"));
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"drag":[{"handle":"row:Two"},{"handle":"row:Group"}]})).unwrap();
        h.settle();
        let group = h.app.session.doc.browser_groups.iter().find(|g| g.id == group).unwrap();
        assert!(group.has_item("Two"), "body drop into the folder failed in {mode:?}");
    }
}

/// A second click on a Document Settings entry closes the window it opened, the way that
/// window's own × does, and a third opens it again (#4150): the Units menu, Preferences (a change
/// made there is put back), Parameters (a value typed but not applied is dropped) and Design
/// Properties (nothing typed there is saved).
#[test]
fn a_second_click_on_a_document_settings_entry_closes_its_window() {
    for mode in [LayoutMode::Floating, LayoutMode::Docked] {
        let mut h = Harness::new();
        h.app.ui.layout = mode;
        h.app.run("parameters.add", json!({"name":"width","expression":"10 mm"})).unwrap();
        h.settle();
        h.step(&json!({"click":{"chevron":"Document Settings"}})).unwrap();
        h.settle();
        // The Units, Precision and Parameters labels carry their values.
        let row = |start: &str| {
            let (_, rect, _, _) = drawn_rows().into_iter().find(|(label, ..)| label.starts_with(start)).unwrap();
            json!({"click":[rect.center().x, rect.center().y]})
        };

        h.step(&row("Units")).unwrap();
        assert!(h.app.viewport.context_menu.is_some() && h.app.menu.target == Target::Units, "{mode:?}: the first click opens the Units menu");
        h.step(&row("Units")).unwrap();
        h.frames(2);
        assert!(h.app.viewport.context_menu.is_none(), "{mode:?}: the second click closes it instead of reopening it");
        h.step(&row("Units")).unwrap();
        assert!(h.app.viewport.context_menu.is_some(), "{mode:?}: and a third opens it again");
        h.step(&json!({"key":"Escape"})).unwrap();

        h.step(&row("Precision")).unwrap();
        h.frames(2);
        assert!(h.app.prefs_window.shell.open, "{mode:?}: the first click opens Preferences");
        let decimals = h.app.preferences.angle_decimals;
        h.app.preferences.angle_decimals = decimals + 2;
        h.step(&row("Precision")).unwrap();
        h.frames(2);
        assert!(!h.app.prefs_window.shell.open, "{mode:?}: the second click closes it");
        assert_eq!(h.app.preferences.angle_decimals, decimals, "{mode:?}: and puts back what changed there, as × does");
        h.step(&row("Precision")).unwrap();
        h.frames(2);
        assert!(h.app.prefs_window.shell.open, "{mode:?}: a third opens it again");
        h.step(&json!({"key":"Escape"})).unwrap();

        h.step(&row("Parameters")).unwrap();
        h.frames(2);
        assert!(h.app.params.is_some(), "{mode:?}: the first click opens Parameters");
        h.step(&json!({"click":{"handle":"param:width"}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"25 mm"})).unwrap();
        h.step(&row("Parameters")).unwrap();
        h.frames(2);
        assert!(h.app.params.is_none(), "{mode:?}: the second click closes it");
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, "10 mm", "{mode:?}: and drops a value typed but not applied");
        h.step(&row("Parameters")).unwrap();
        assert!(h.app.params.is_some(), "{mode:?}: a third opens it again");
        h.app.params = None;

        h.step(&row("Design Properties")).unwrap();
        assert!(h.app.design_properties.is_some(), "{mode:?}: the first click opens Design Properties");
        h.app.design_properties.as_mut().unwrap().fields[0] = "Typed".into();
        h.frames(2);
        h.step(&row("Design Properties")).unwrap();
        assert!(h.app.design_properties.is_none(), "{mode:?}: the second click closes it");
        assert_eq!(h.app.session.doc.metadata.project(), None, "{mode:?}: and saves nothing typed there");
        h.step(&row("Design Properties")).unwrap();
        assert!(h.app.design_properties.is_some(), "{mode:?}: a third opens it again");
    }
}

fn set_browser_collapsed(h: &mut Harness, collapsed: bool) {
    use solidcraft_engine::panels::{InstanceId, LayoutAction, Mutation};
    let layout = h.app.panel_runtime().unwrap().layout().layout();
    let section = layout.containing(&InstanceId::new("browser").unwrap()).unwrap().id.clone();
    h.app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations: vec![Mutation::Collapse { section, collapsed }] }).unwrap();
    h.frames(3);
}

#[test]
fn the_folded_browser_is_remembered_across_runs() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.frames(3);
    let open = rect_of("browser:card").unwrap();
    set_browser_collapsed(&mut h, true);
    let folded = rect_of("browser:card").unwrap();
    assert!(folded.height() < open.height());
    assert_eq!(folded.width(), open.width());
    let saved = h.app.prefs();
    let mut next = Harness::new();
    next.app.disable_panel_runtime().unwrap();
    next.app.load_prefs(&saved);
    next.app.home.open = false;
    next.frames(6);
    assert_eq!(rect_of("browser:card").unwrap().height(), folded.height());
    set_browser_collapsed(&mut next, false);
    assert!(rect_of("browser:card").unwrap().height() > folded.height());
}

#[test]
fn tiny_floating_windows_never_panic() {
    for (w, h) in [(100, 60), (240, 90), (320, 140), (700, 150), (700, 300), (1400, 120), (180, 800)] {
        for scale in [1.0, 2.0] {
            let mut harness = Harness::new();
            harness.call("ui.resize", json!({"width": w, "height": h}));
            harness.call("ui.prefs", json!({"ui_scale": scale}));
            harness.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
            harness.settle();
            for mode in [LayoutMode::Floating, LayoutMode::Docked] {
                harness.app.ui.layout = mode;
                harness.settle();
            }
        }
    }
}

#[test]
fn a_long_body_name_stays_inside_the_card_and_ends_in_an_ellipsis() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1400,"height":900}));
    let name = "W".repeat(128);
    h.app.run("solid.box", json!({"body_name":name, "operation":"new", "length":10, "width":10, "height":10})).unwrap();
    h.settle();
    let card = rect_of("browser:card").unwrap();
    let label = rect_of(&format!("row_label:{name}")).expect("the body row is drawn");
    assert!(label.right() <= card.right(), "{label:?} spills out of {card:?}");
    assert!(label.width() > 100.0, "the name keeps the room it has: {label:?}");
}

/// #6907: a mesh body's row has its own icon and tooltip, so it can be told from a solid one.
#[test]
fn mesh_and_solid_body_rows_have_different_icons_and_tooltips() {
    use cad_values::Vec3;
    use solidcraft_engine::doc::{Document, FeatureKind, MeshData};
    let solid = solidcraft_engine::kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
    let mesh = solid.mesh(&solidcraft_engine::kernel::MeshTolerance::chord(0.01)).unwrap();
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "box.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    let mut h = Harness::new();
    h.app.session = solidcraft_engine::Session::new(doc);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[20,0,0],"operation":"new_body","body_name":"Solid"})).unwrap();
    h.settle();
    let rows = entries(&h.app, 0, "bodies");
    let row = |name: &str| rows.iter().find(|e| e.key == name).unwrap_or_else(|| panic!("no {name} row in {:?}", body_rows(&h.app)));
    assert_eq!((row("Mesh").icon, row("Mesh").tip), ("mesh_body", Some("ui.body_kind_mesh")));
    assert_eq!((row("Solid").icon, row("Solid").tip), ("body", Some("ui.body_kind_solid")));
    assert_eq!(solidcraft_ui_text::tr_by_id("ui.body_kind_mesh"), "Mesh body");
    assert_eq!(solidcraft_ui_text::tr_by_id("ui.body_kind_solid"), "Solid body");
    // Its own drawing in the mesh colours, not the solid body's grey cube.
    let icon = crate::icon_svg::resolve("mesh_body");
    assert!(!icon.placeholder);
    assert_ne!(icon.master, crate::icon_svg::resolve("body").master);
    assert_eq!(icon.accent, crate::icon_svg::accent_index("mesh"));
}

#[test]
fn browser_occurrence_clicks_fill_align_components_input() {
    let mut h = Harness::new();
    let comp = h.app.run("component.create", json!({"name": "Extrusion", "grounded": false})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 40, "body_name": "Beam"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"component": comp, "translate": [30, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();

    h.app.start("solid.align");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = crate::dialogs::Kind::Align { flip: false, components: true, axes: [true; 3], angle: String::new() };
        d.inputs[0].label = "Components";
        d.active = 0;
    }
    h.settle();

    let handle = format!("row:occurrence:{second}");
    h.step(&json!({"click": {"handle": &handle}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Occurrence { path: vec![second] }]);
    assert!(h.app.session.selection.is_empty(), "dialog picks do not change global selection");

    // Clicking the same occurrence row again toggles it off in the multi-select Components input.
    h.step(&json!({"click": {"handle": &handle}})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
}

/// #8718: the eyes form one column at the rows' right end, right of each name and radio at every
/// depth, and a click on one hides without activating; the preference puts them back by the fold arrow.
#[test]
fn row_eyes_line_up_at_the_right_end_unless_the_preference_keeps_them_left() {
    let mut h = Harness::new();
    // These rows are read with every placement open, as placements started before #9274.
    h.app.preferences.browser_components_open = true;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Top"})).unwrap();
    let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[20,0,0],"body_name":"Inner"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.settle();
    let placement = format!("occurrence:{part}");
    let eye = |name: &str| handle_at(&format!("eye:{name}")).unwrap_or_else(|| panic!("eye:{name}"));
    let label = |name: &str| rect_of(&format!("row_label:{name}")).unwrap_or_else(|| panic!("row_label:{name}"));
    let activate = || handle_at(&format!("activate:{placement}")).unwrap();
    let card = rect_of("browser:card").unwrap();
    let column = eye(&placement).x;
    for name in ["Bodies", "Top", "Inner", placement.as_str()] {
        assert!((eye(name).x - column).abs() < 0.5, "{name}: {} is off the column at {column}", eye(name).x);
    }
    for name in ["Bodies", "Top", "Inner"] {
        assert!(eye(name).x > label(name).right(), "{name}: the eye is right of the name");
    }
    assert!(column > activate().x + 40.0 && column > card.right() - 40.0, "the eye sits at the row's end, apart from the radio");
    assert!(eye("Inner").y > eye(&placement).y + 10.0, "the body sits under its placement");
    let indent = |name: &str| handle_at(&format!("indent:{name}")).unwrap_or_else(|| panic!("indent:{name}")).x;
    assert!((indent("Inner") - indent("Part:1") - super::INDENT).abs() < 0.5, "one level deeper, one indent further right");
    assert!((label("Inner").left() - label("Top").left()).abs() < 0.5, "bodies at one depth start their names together");
    // Its tip shows by the eye, not under the name.
    h.step(&json!({"move":{"handle":"eye:Top"}})).unwrap();
    h.frames(60);
    h.frame();
    let mut tip = None;
    for clipped in &h.shapes {
        crate::test_support::each_shape(&clipped.shape, &mut |s| {
            if let egui::Shape::Text(t) = s
                && t.galley.text() == "Hide"
            {
                tip = Some(t.pos.x + t.galley.rect.center().x);
            }
        });
    }
    let tip = tip.expect("the eye's Hide tip");
    assert!(tip > label("Top").right(), "the tip at {tip} is by the eye at {}", eye("Top").x);

    // Between the fold arrow and the radio, a click neither folds nor activates.
    let (fold, radio) = (handle_at(&format!("fold:{placement}")).unwrap(), activate());
    assert!(radio.x - fold.x >= 24.0, "the radio keeps clear of the fold arrow: {fold:?} {radio:?}");
    for dx in [11.0, 14.0] {
        h.frames(40);
        h.step(&json!({"click":[fold.x + dx, fold.y]})).unwrap();
        h.settle();
        assert!(handle_at("indent:Inner").is_some(), "{dx}: the placement stays open");
        assert_eq!(h.app.session.active_component, 0, "{dx}: nothing is activated");
    }
    h.frames(40);
    h.step(&json!({"click":{"handle":format!("eye:{placement}")}})).unwrap();
    assert!(h.app.session.occurrence_hidden(&[part]), "the placement's eye hides it");
    h.step(&json!({"click":{"handle":"eye:Top"}})).unwrap();
    assert!(h.app.session.visibility.hidden_bodies.iter().any(|b| b == "Top"), "the body's eye hides it");
    assert_eq!(h.app.session.active_component, 0, "an eye click activates nothing");
    assert!(h.app.session.active_occurrence_path.is_none());

    h.call("ui.prefs", json!({"browser_eye_left": true}));
    h.settle();
    assert!(eye("Top").x < label("Top").left() && eye(&placement).x < activate().x, "beside the fold arrow, as before");
    assert!((eye("Inner").x - eye(&placement).x - super::INDENT).abs() < 0.5, "one level deeper, one indent further right");
    h.step(&json!({"click":{"handle":"eye:Top"}})).unwrap();
    assert!(!h.app.session.visibility.hidden_bodies.iter().any(|b| b == "Top"), "the eye still shows it");
    assert_eq!(h.app.session.active_component, 0);
}

/// #8718: with the rows overflowing the card, an eye at the rows' end stays clear of the scroll
/// bar laid over them: a click on it hides the sketch and scrolls nothing.
#[test]
fn an_eye_at_the_row_end_takes_its_click_from_the_scroll_bar() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1400,"height":900}));
    for i in 0..35 {
        h.app.run("sketch.create", json!({"plane":"XY", "name":format!("Sketch{i}")})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.settle();
    assert!(handle_at("row:Sketch34").is_none(), "the rows overflow the card");
    let card = rect_of("browser:card").unwrap();
    let eye = handle_at("eye:Sketch3").unwrap();
    let row = handle_at("row:Sketch3").unwrap();
    let bar = h.ctx.global_style().spacing.scroll.bar_width;
    let row_rect = drawn_rows().into_iter().find(|r| r.0 == "Sketch3").unwrap().1;
    assert!(card.contains_rect(row_rect));
    let half = (Tokens::get().space_16 + Tokens::get().space_3) / 2.0;
    assert!(eye.x + half <= row_rect.right() - bar, "the eye at {} is left of the bar along {}", eye.x, row_rect.right());
    // The bar widens under the pointer before the click.
    h.step(&json!({"move":[row_rect.right() - 3.0, eye.y]})).unwrap();
    h.frames(30);
    // The eye's edge nearest the bar.
    h.step(&json!({"click":[eye.x + half - 1.0, eye.y]})).unwrap();
    h.settle();
    assert_eq!(h.app.session.visibility.hidden_sketches.len(), 1, "the eye hides its sketch");
    assert_eq!(handle_at("row:Sketch3"), Some(row), "the list did not scroll");
}

/// Dragging a group's row onto the middle of another group's row nests it; onto the top of a row
/// puts it before that group. A group cannot be dropped into one of its own groups.
#[test]
fn a_group_dragged_onto_another_group_nests_in_it_or_goes_before_it() {
    let mut h = Harness::new();
    let ids: Vec<ObjectId> = ["Alpha", "Beta", "Gamma"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[i as f64 * 20.0,0,0],"body_name":name})).unwrap();
            made_group(&h.app.run("browser.group", json!({"component":0,"folder":"bodies","items":[name],"name":name})).unwrap())
        })
        .collect();
    let (alpha, beta, gamma) = (ids[0], ids[1], ids[2]);
    h.settle();
    let drag = |h: &mut Harness, from: &str, to: &str, dy: f32| {
        let (from, to) = (handle_at(from).unwrap(), handle_at(to).unwrap());
        assert_eq!(h.call("ui.drag", json!({"x0":from.x,"y0":from.y,"x1":to.x,"y1":to.y + dy,"steps":12}))["ok"], true);
        h.settle();
    };
    let parent = |h: &Harness, id: ObjectId| h.app.session.doc.browser_group(id).unwrap().parent;
    drag(&mut h, &format!("row:group:{alpha}"), &format!("row:group:{beta}"), 0.0);
    assert_eq!(parent(&h, alpha), Some(beta));
    drag(&mut h, &format!("row:group:{beta}"), &format!("row:group:{alpha}"), 0.0);
    assert_eq!(parent(&h, beta), None, "a group does not go into its own group");
    drag(&mut h, &format!("row:group:{gamma}"), &format!("row:group:{beta}"), -10.0);
    assert_eq!(h.app.session.doc.ordered_entries(0, "bodies", None), [BrowserEntry::Group(gamma), BrowserEntry::Group(beta)]);
}

/// Three bodies with their eyes in the Browser, the first one's eye hidden or shown per the test.
fn three_bodies(h: &mut Harness) {
    for (name, x) in [("One", 0), ("Two", 20), ("Three", 40)] {
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
    }
    h.settle();
}

fn body_hidden(h: &Harness, name: &str) -> bool {
    h.app.session.visibility.hidden_bodies.iter().any(|b| b == name)
}

/// Ctrl-clicking a body eye isolates it, while plain clicks retain their normal toggle.
/// Each gesture is undoable as one visibility change (#17864).
#[test]
fn ctrl_click_body_eye_isolates_while_plain_click_toggles() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"eye:Two"},"ctrl":true})).unwrap();
    h.settle();
    assert!(!body_hidden(&h, "Two"));
    assert!(body_hidden(&h, "One") && body_hidden(&h, "Three"), "only Two remains visible");
    assert_eq!(h.app.session.undo.len(), undo + 1, "isolation is one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert!(!body_hidden(&h, "One") && !body_hidden(&h, "Two") && !body_hidden(&h, "Three"));
    h.step(&json!({"click":{"handle":"eye:Two"}})).unwrap();
    h.settle();
    assert!(body_hidden(&h, "Two") && !body_hidden(&h, "One") && !body_hidden(&h, "Three"), "plain click toggles only Two");
}

/// Ctrl-clicking the eye of a sketch or a construction item hides the others of its folder and
/// nothing else, in one undo step (#17864).
#[test]
fn ctrl_click_isolates_a_sketch_and_a_construction_item_in_their_folders() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    for name in ["Low", "Mid", "High"] {
        h.app.run("sketch.create", json!({"plane":"XY","name":name})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":5})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("construct.plane.offset", json!({"base":"XY","offset":10,"name":format!("Plane {name}")})).unwrap();
    }
    h.app.tree.expanded.extend(["c0/sketches".to_string(), "c0/construction".to_string()]);
    h.settle();
    let shown = |h: &Harness| -> Vec<&str> {
        let s = &h.app.session;
        let sketch = |name: &str| solidcraft_engine::view::sketch_shown(s, s.doc.find_feature(name).unwrap().id);
        let planes = ["Plane Low", "Plane Mid", "Plane High"].into_iter().filter(|name| s.construction_visible(name));
        ["Low", "Mid", "High"].into_iter().filter(|name| sketch(name)).chain(planes).collect()
    };
    let all = shown(&h);
    assert_eq!(all.len(), 6);
    for (eye, left) in [("Mid", ["Mid", "Plane Low", "Plane Mid", "Plane High"]), ("Plane Mid", ["Low", "Mid", "High", "Plane Mid"])] {
        let undo = h.app.session.undo.len();
        h.step(&json!({"click":{"handle":format!("eye:{eye}")},"ctrl":true})).unwrap();
        h.settle();
        assert_eq!(shown(&h), left);
        assert!(!["One", "Two", "Three"].iter().any(|body| body_hidden(&h, body)), "the bodies stay");
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        assert_eq!(shown(&h), all);
        h.step(&json!({"click":{"handle":format!("eye:{eye}")}})).unwrap();
        h.settle();
        assert_eq!(shown(&h).len(), 5, "a plain click hides {eye} alone");
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
    }
}

/// Ctrl-clicking a placement eye isolates that occurrence without hiding its own bodies.
#[test]
fn ctrl_click_placement_eye_isolates_the_selected_copy() {
    let mut h = Harness::new();
    h.app.preferences.browser_components_open = true;
    let a = h.app.run("component.create", json!({"name":"First"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"First body"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let b = h.app.run("component.create", json!({"name":"Second"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Second body"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.settle();
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":format!("eye:occurrence:{a}")},"ctrl":true})).unwrap();
    assert!(!h.app.session.occurrence_hidden(&[a]));
    assert!(h.app.session.occurrence_hidden(&[b]), "other placement is hidden");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(!h.app.session.occurrence_hidden(&[a]) && !h.app.session.occurrence_hidden(&[b]));
}

/// #42537: hidden and shown again by its eye, V or the menu, a component keeps its two hidden bodies hidden.
#[test]
fn hiding_and_showing_a_component_keeps_its_hidden_bodies_hidden() {
    for control in ["eye", "V", "menu"] {
        let mut h = Harness::new();
        h.app.preferences.browser_components_open = true;
        let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
        for n in 1..=5 {
            h.app.run("solid.box", json!({"length":1,"width":1,"height":1,"corner":[n * 3,0,0],"body_name":format!("Body{n}")})).unwrap();
        }
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.app.run("component.create", json!({"name":"Other"})).unwrap();
        h.app.run("solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Other body"})).unwrap();
        h.app.run("browser.visibility", json!({"items":["Body1","Body2"],"visible":false})).unwrap();
        let before = h.app.session.visibility.clone();
        let target = Target::Occurrence { path: vec![part] };
        h.settle();
        for show in [false, true] {
            if show {
                h.app.run("component.activate", json!({"component":0})).unwrap();
                h.settle();
            }
            match control {
                "eye" => h.step(&json!({"click":{"handle":format!("eye:occurrence:{part}")}})).unwrap(),
                "V" => {
                    h.app.run("select.set", json!({"items":[Sel::Occurrence {path:vec![part]}]})).unwrap();
                    h.step(&json!({"key":"V"})).unwrap();
                }
                _ => {
                    let item = crate::context_menu::items(&h.app, &target).into_iter().find(|i| i.label == "Show/Hide").unwrap();
                    assert_eq!(item.params.as_ref().unwrap()["paths"], json!([[part]]));
                    crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
                }
            }
            // By hand: hidden, none of the five is drawn; shown, all but Body1 and Body2, whose
            // own eyes stay off throughout. The body of the other component stays drawn.
            assert_eq!(h.app.session.occurrence_hidden(&[part]), !show, "{control}");
            for n in 1..=5 {
                let name = format!("Body{n}");
                assert_eq!(body_hidden(&h, &name), n <= 2, "{control}: {name}'s own eye");
                assert_eq!(h.app.body_drawn(&name), show && n > 2, "{control}: {name} drawn");
            }
            assert!(h.app.body_drawn("Other body"));
            h.settle();
        }
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.visibility.hidden_bodies, before.hidden_bodies);
        assert!((1..=5).all(|n| !h.app.body_drawn(&format!("Body{n}"))));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.visibility, before);
        for n in 1..=5 {
            assert_eq!(h.app.body_drawn(&format!("Body{n}")), n > 2);
        }
    }
}

/// #42537: leaving isolation puts each body's own eye back as it was.
#[test]
fn isolate_component_eye_and_exit_restore_the_two_hidden_body_eyes() {
    let mut h = Harness::new();
    h.app.preferences.browser_components_open = true;
    let part = h.app.run("component.create", json!({"name":"Part"})).unwrap()["occurrence"].as_u64().unwrap();
    for n in 1..=5 {
        h.app.run("solid.box", json!({"length":1,"width":1,"height":1,"corner":[n * 3,0,0],"body_name":format!("Body{n}")})).unwrap();
    }
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.run("component.create", json!({"name":"Other"})).unwrap();
    h.app.run("solid.box", json!({"length":1,"width":1,"height":1,"body_name":"Other body"})).unwrap();
    h.app.run("browser.visibility", json!({"items":["Body1","Body2"],"visible":false})).unwrap();
    let before = h.app.session.visibility.clone();
    h.settle();
    h.step(&json!({"click":{"handle":format!("eye:occurrence:{part}")},"ctrl":true})).unwrap();
    // By hand: five bodies in the isolated placement show temporarily, and Other does not.
    assert!((1..=5).all(|n| !body_hidden(&h, &format!("Body{n}")) && h.app.body_drawn(&format!("Body{n}"))));
    assert!(!h.app.body_drawn("Other body"));
    let isolated = h.app.session.visibility.clone();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let exit = crate::context_menu::items(&h.app, &Target::Occurrence { path: vec![part] }).into_iter().find(|i| i.id == "ui.unisolate").unwrap();
    crate::context_menu::run_item(&mut h.app, &exit, egui::Pos2::ZERO);
    assert_eq!(h.app.session.visibility, before);
    for n in 1..=5 {
        assert_eq!(body_hidden(&h, &format!("Body{n}")), n <= 2);
        assert_eq!(h.app.body_drawn(&format!("Body{n}")), n > 2);
    }
    assert!(h.app.body_drawn("Other body"));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.visibility, isolated);
    assert!(!h.app.body_drawn("Other body"));
    h.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(h.app.session.visibility, before);
    assert!(h.app.body_drawn("Other body"));
}

/// #26012: Alt-clicking a group's eye shows everything in the group, the group inside it included.
/// When all of it shows, the same click hides it all. Each click is one undo step, and a body
/// outside the group keeps its state. A plain click still hides the group alone, and the group's
/// menu offers the same toggle as the Alt-click.
#[test]
fn alt_click_group_eye_shows_or_hides_everything_in_the_group() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let outer = made_group(&h.app.run("browser.group", json!({"component":0,"folder":"bodies","items":["One"],"name":"Parts"})).unwrap());
    let inner = made_group(&h.app.run("browser.group", json!({"component":0,"parent":outer,"items":["Two"],"name":"Inner"})).unwrap());
    let (outer_key, inner_key) = (format!("c0/g{outer}"), format!("c0/g{inner}"));
    h.app.run("browser.visibility", json!({"items":["One","Three"],"visible":false})).unwrap();
    h.app.run("browser.visibility", json!({"tree_folders":[inner_key.clone()],"visible":false})).unwrap();
    h.settle();
    let menu_label = |h: &Harness| {
        group_items(&h.app, outer, "c0").into_iter().find(|i| i.id == "ui.groupContentsVisible").map(|i| i.label.to_string()).unwrap_or_default()
    };
    assert_eq!(menu_label(&h), "Show Group Contents");

    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"eye:Parts"},"alt":true})).unwrap();
    h.settle();
    assert!(!body_hidden(&h, "One") && !h.app.session.folder_hidden(&inner_key), "{:?}", h.app.session.visibility);
    assert!(h.app.body_visible("One") && h.app.body_visible("Two"), "everything in the group shows");
    assert!(body_hidden(&h, "Three"), "a body outside the group keeps its state");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert_eq!(menu_label(&h), "Hide Group Contents");

    h.step(&json!({"click":{"handle":"eye:Parts"},"alt":true})).unwrap();
    h.settle();
    assert!(body_hidden(&h, "One") && body_hidden(&h, "Two"), "all shows, so the same click hides it all");
    assert!(h.app.session.folder_hidden(&outer_key) && h.app.session.folder_hidden(&inner_key));
    h.app.run("edit.undo", json!({})).unwrap();
    h.settle();
    assert!(h.app.body_visible("One") && h.app.body_visible("Two"), "one undo shows it all again");

    // A plain click hides the group alone; its items keep their own state.
    h.step(&json!({"click":{"handle":"eye:Parts"}})).unwrap();
    h.settle();
    assert!(h.app.session.folder_hidden(&outer_key) && !h.app.session.folder_hidden(&inner_key));
    assert_eq!(h.app.session.visibility.hidden_bodies, ["Three"]);

    // The menu entry shows the contents, the hidden group itself included.
    let item = group_items(&h.app, outer, "c0").into_iter().find(|i| i.id == "ui.groupContentsVisible").unwrap();
    crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
    assert!(!h.app.session.folder_hidden(&outer_key) && h.app.body_visible("One") && h.app.body_visible("Two"));
}

/// The texts painted while the pointer rests on a handle, its tooltip included.
fn hovered_texts(h: &mut Harness, at: &str) -> Vec<String> {
    let mut texts = Vec::new();
    h.step(&json!({"move":[5,5]})).unwrap();
    h.frames(3);
    h.step(&json!({"move":{"handle":at}})).unwrap();
    h.frames(6);
    for clipped in &h.shapes {
        crate::ui_kit::test_support::each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape {
                texts.push(text.galley.job.text.clone());
            }
        });
    }
    texts
}

/// #31170: while the Bodies folder or a group is hidden, the rows of a body in it and of the
/// feature that made it say so, on the eye and on the row, and leave the folder as it is. A row
/// whose own eye is off only offers to show it.
#[test]
fn eyes_in_a_hidden_folder_name_the_folder() {
    let mut h = Harness::new();
    h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    three_bodies(&mut h);
    let group =
        h.app.run("browser.group", json!({"component":0,"folder":"bodies","items":["One"],"name":"Frame"})).unwrap()["group"].as_u64().unwrap();
    h.app.tree.expanded.insert("c0/features".into());
    h.settle();
    let says = |texts: &[String], note: &str| texts.iter().any(|text| text.contains(note));
    for at in ["eye:One", "row:One", "eye:Box1"] {
        let texts = hovered_texts(&mut h, at);
        assert!(!says(&texts, "Hidden by the folder"), "{at}, all shown: {texts:?}");
    }
    for (key, name) in [("c0/bodies".to_string(), "Bodies"), (format!("c0/g{group}"), "Frame")] {
        h.app.run("browser.visibility", json!({"tree_folders":[key],"visible":false})).unwrap();
        h.settle();
        let note = format!("Hidden by the folder {name}. Show the folder to see it.");
        for at in ["eye:One", "row:One", "eye:Box1", "row:Box1"] {
            let texts = hovered_texts(&mut h, at);
            assert!(says(&texts, &note), "{at} in hidden {name}: {texts:?}");
        }
        // Off and on again by its own eye: the folder stays hidden, and the eye still says so.
        h.step(&json!({"click":{"handle":"eye:Box1"}})).unwrap();
        h.settle();
        assert!(body_hidden(&h, "One"));
        let texts = hovered_texts(&mut h, "eye:Box1");
        assert!(!says(&texts, &note), "its own eye is off: {texts:?}");
        h.step(&json!({"click":{"handle":"eye:Box1"}})).unwrap();
        h.settle();
        assert!(!body_hidden(&h, "One") && h.app.session.folder_hidden(&key) && !h.app.body_visible("One"));
        let texts = hovered_texts(&mut h, "eye:Box1");
        assert!(says(&texts, &note), "its own eye is on again: {texts:?}");
        h.app.run("browser.visibility", json!({"tree_folders":[key],"visible":true})).unwrap();
        h.settle();
    }
}

/// #31170: the sketch being edited is drawn even in a hidden Sketches folder, so its row doesn't
/// call it hidden; once the sketch is finished it does.
#[test]
fn the_open_sketch_in_a_hidden_folder_is_not_called_hidden() {
    let mut h = Harness::new();
    h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Sk"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point", json!({"point":[1,1]})).unwrap();
    h.app.run("browser.visibility", json!({"tree_folders":["c0/sketches"],"visible":false})).unwrap();
    h.app.tree.expanded.insert("c0/sketches".into());
    h.settle();
    let note = "Hidden by the folder Sketches";
    let says = |texts: &[String]| texts.iter().any(|text| text.contains(note));
    assert!(solidcraft_engine::view::sketch_shown(&h.app.session, sketch));
    // The open sketch's row carries a mark that it is being edited, so its handles go by that name.
    let row_name = || drawn_rows().into_iter().map(|row| row.0).find(|name| name == "Sk" || name.starts_with("Sk ")).unwrap();
    let open = row_name();
    for at in [format!("eye:{open}"), format!("row:{open}")] {
        let texts = hovered_texts(&mut h, &at);
        assert!(!says(&texts), "{at}, open: {texts:?}");
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.settle();
    assert!(!solidcraft_engine::view::sketch_shown(&h.app.session, sketch));
    let finished = row_name();
    for at in [format!("eye:{finished}"), format!("row:{finished}")] {
        let texts = hovered_texts(&mut h, &at);
        assert!(says(&texts), "{at}, finished: {texts:?}");
    }
}

/// Alt-click on the Sketches folder's eye shows every sketch in it, grouped or not, and hides
/// them all when all of them show; the folder's menu names the same action (#29117).
#[test]
fn alt_click_on_the_sketches_folders_eye_shows_or_hides_every_sketch() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let mut sketches = Vec::new();
    for plane in ["XY", "XZ"] {
        sketches.push(h.app.run("sketch.create", json!({"plane":plane})).unwrap()["sketch"].as_u64().unwrap());
        h.app.run("sketch.point", json!({"point":[1,1]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    let group =
        h.app.run("browser.group", json!({"component":0,"folder":"sketches","items":[sketches[0].to_string()],"name":"Layout"})).unwrap()["group"]
            .as_u64()
            .unwrap();
    h.app.run("browser.visibility", json!({"items":[sketches[1]],"visible":false})).unwrap();
    h.app.run("browser.visibility", json!({"items":["Three"],"visible":false})).unwrap();
    h.settle();
    let item = |h: &Harness| folder_items(&h.app, 0, "sketches", "c0").into_iter().find(|i| i.id == "ui.sketchesFolderVisible").unwrap();
    let all = |h: &Harness| sketches.iter().map(|id| sketch_visible(&h.app, *id)).collect::<Vec<_>>();
    assert_eq!((item(&h).label.to_string(), all(&h)), ("Show All Sketches".to_string(), vec![true, false]));

    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"eye:Sketches"},"alt":true})).unwrap();
    h.settle();
    assert_eq!((item(&h).label.to_string(), all(&h)), ("Hide All Sketches".to_string(), vec![true, true]));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");

    h.step(&json!({"click":{"handle":"eye:Sketches"},"alt":true})).unwrap();
    h.settle();
    assert_eq!(all(&h), [false, false], "all shows, so the same click hides them all");
    assert!(h.app.session.folder_hidden("c0/sketches") && h.app.session.folder_hidden(&format!("c0/g{group}")));
    assert!(body_hidden(&h, "Three") && !body_hidden(&h, "One"), "bodies keep their state");

    // The menu entry shows them again, the hidden folder and group included.
    let show = item(&h);
    crate::context_menu::run_item(&mut h.app, &show, egui::Pos2::ZERO);
    assert_eq!(all(&h), [true, true]);
    assert!(!h.app.session.folder_hidden("c0/sketches") && !h.app.session.folder_hidden(&format!("c0/g{group}")));

    // A plain click still hides the folder alone.
    h.step(&json!({"click":{"handle":"eye:Sketches"}})).unwrap();
    h.settle();
    assert!(h.app.session.folder_hidden("c0/sketches") && h.app.session.visibility.hidden_sketches.is_empty());
}

/// Alt-click on the Bodies folder's eye shows every body in it, grouped or not, and hides them
/// all when all of them show; the folder's menu names the same action (#29120).
#[test]
fn alt_click_on_the_bodies_folders_eye_shows_or_hides_every_body() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point", json!({"point":[1,1]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let group =
        h.app.run("browser.group", json!({"component":0,"folder":"bodies","items":["One"],"name":"Frame"})).unwrap()["group"].as_u64().unwrap();
    h.app.run("browser.visibility", json!({"items":["Two"],"visible":false})).unwrap();
    h.app.run("browser.visibility", json!({"items":[sketch],"visible":false})).unwrap();
    h.settle();
    let item = |h: &Harness| folder_items(&h.app, 0, "bodies", "c0").into_iter().find(|i| i.id == "ui.bodiesFolderVisible").unwrap();
    let all = |h: &Harness| ["One", "Two", "Three"].map(|name| !body_hidden(h, name));
    assert_eq!((item(&h).label.to_string(), all(&h)), ("Show All Bodies".to_string(), [true, false, true]));
    assert!(item(&h).tip.as_deref().is_some_and(|t| t.contains("Alt-click")));

    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"eye:Bodies"},"alt":true})).unwrap();
    h.settle();
    assert_eq!((item(&h).label.to_string(), all(&h)), ("Hide All Bodies".to_string(), [true, true, true]));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");

    h.step(&json!({"click":{"handle":"eye:Bodies"},"alt":true})).unwrap();
    h.settle();
    assert_eq!(all(&h), [false, false, false], "all shows, so the same click hides them all");
    assert!(h.app.session.folder_hidden("c0/bodies") && h.app.session.folder_hidden(&format!("c0/g{group}")));
    assert!(!sketch_visible(&h.app, sketch), "sketches keep their state");

    // The menu entry shows them again, the hidden folder and group included.
    let show = item(&h);
    crate::context_menu::run_item(&mut h.app, &show, egui::Pos2::ZERO);
    assert_eq!(all(&h), [true, true, true]);
    assert!(!h.app.session.folder_hidden("c0/bodies") && !h.app.session.folder_hidden(&format!("c0/g{group}")));

    // A plain click still hides the folder alone.
    h.step(&json!({"click":{"handle":"eye:Bodies"}})).unwrap();
    h.settle();
    assert!(h.app.session.folder_hidden("c0/bodies") && h.app.session.visibility.hidden_bodies.is_empty());
}

/// Alt-click on the Canvases folder's eye shows every canvas in it, and hides them all when all of
/// them show; the folder's menu, opened by a right-click, names the same action (#29121).
#[test]
fn alt_click_on_the_canvases_folders_eye_shows_or_hides_every_canvas() {
    use crate::context_menu::{self, Target};
    let mut h = Harness::new();
    three_bodies(&mut h);
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend(400u32.to_be_bytes());
    png.extend(200u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let path = crate::scenario::image_file(&png);
    for (name, plane) in [("Plan", "XY"), ("Elevation", "XZ")] {
        h.app.run("canvas.insert", json!({"path":path.clone(),"plane":plane,"width":80,"name":name})).unwrap();
    }
    h.app.run("canvas.edit", json!({"canvas":"Elevation","visible":false})).unwrap();
    h.app.run("browser.visibility", json!({"items":["Three"],"visible":false})).unwrap();
    h.settle();
    let item = |h: &Harness| folder_items(&h.app, 0, "canvases", "c0").into_iter().find(|i| i.id == "ui.canvasesFolderVisible");
    let label = |h: &Harness| item(h).map(|i| i.label.to_string()).unwrap_or_default();
    let all = |h: &Harness| h.app.session.doc.canvases.iter().map(|c| c.visible).collect::<Vec<_>>();
    assert_eq!(all(&h), [true, false]);

    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"eye:Canvases"},"alt":true})).unwrap();
    h.settle();
    assert_eq!(all(&h), [true, true], "one is hidden, so the click shows them all");
    assert!(!h.app.session.folder_hidden("c0/canvases"));
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    assert_eq!(label(&h), "Hide All Canvases");

    h.step(&json!({"click":{"handle":"eye:Canvases"},"alt":true})).unwrap();
    h.settle();
    assert_eq!(all(&h), [false, false], "all shows, so the same click hides them all");
    assert!(h.app.session.folder_hidden("c0/canvases"));
    assert!(body_hidden(&h, "Three") && !body_hidden(&h, "One"), "bodies keep their state");
    assert_eq!(label(&h), "Show All Canvases");

    // The menu entry shows them again, the hidden folder included.
    let show = item(&h).expect("the folder's menu has the entry");
    assert!(show.tip.as_deref().is_some_and(|t| t.contains("Alt-click")));
    context_menu::run_item(&mut h.app, &show, egui::Pos2::ZERO);
    assert_eq!(all(&h), [true, true]);
    assert!(!h.app.session.folder_hidden("c0/canvases"));

    // A plain click still hides the folder alone, and then the menu offers to show them all.
    h.settle();
    h.step(&json!({"click":{"handle":"eye:Canvases"}})).unwrap();
    h.settle();
    assert!(h.app.session.folder_hidden("c0/canvases"));
    assert_eq!((label(&h), all(&h)), ("Show All Canvases".to_string(), vec![true, true]));

    // A right-click on the folder's row opens that menu.
    h.step(&json!({"click":{"handle":"row:Canvases"},"button":"right"})).unwrap();
    h.settle();
    let folder = Target::Folder { component: 0, folder: "canvases".into(), scope: "c0".into() };
    assert!(h.app.viewport.context_menu.is_some(), "the folder's menu opens");
    assert_eq!(h.app.menu.target, folder);
    assert_eq!(context_menu::check_target(&h.app, &folder), Ok(()));
    // Without a canvas there is no such folder.
    h.app.session.doc_mut().canvases.clear();
    assert!(context_menu::check_target(&h.app, &folder).is_err());
}

/// In a placed copy of a component, Alt-click on the Bodies folder's eye (and its menu entry)
/// goes by that copy's bodies (`KB (K:2)`): hiding or showing the copy's Bodies folder leaves the
/// first placement's bodies alone (#29120).
#[test]
fn bodies_folder_in_a_placed_copy_goes_by_that_copys_bodies() {
    let mut h = Harness::new();
    let made = h.app.run("component.create", json!({"name":"K"})).unwrap();
    let (k, first) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    h.app.run("solid.box", json!({"body_name":"KB","length":10,"width":10,"height":10})).unwrap();
    h.app.run("solid.box", json!({"body_name":"KL","corner":[20,0,0],"length":10,"width":10,"height":10})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"occurrence":first})).unwrap()["occurrence"].as_u64().unwrap();
    let copy_kb = h.app.session.doc.world_body_name(&h.app.session.model.state(), "KB", k, &[second]);
    let copy_kl = h.app.session.doc.world_body_name(&h.app.session.model.state(), "KL", k, &[second]);
    h.app.run("browser.visibility", json!({"items":[copy_kb.clone()],"visible":false})).unwrap();
    h.settle();
    let (first_scope, copy_scope) = (format!("o:{first}"), format!("o:{second}"));
    let label = |h: &Harness, scope: &str| {
        folder_items(&h.app, k, "bodies", scope).into_iter().find(|i| i.id == "ui.bodiesFolderVisible").unwrap().label.to_string()
    };
    assert_eq!(label(&h, &first_scope), "Hide All Bodies", "the first placement's bodies all show");
    assert_eq!(label(&h, &copy_scope), "Show All Bodies", "the copy has a hidden body");

    crate::browser::toggle_bodies_folder(&mut h.app, k, &copy_scope);
    assert!(h.app.body_visible(&copy_kb) && h.app.body_visible(&copy_kl) && h.app.body_visible("KB") && h.app.body_visible("KL"));
    crate::browser::toggle_bodies_folder(&mut h.app, k, &copy_scope);
    assert!(!h.app.body_visible(&copy_kb) && !h.app.body_visible(&copy_kl), "copy bodies hidden");
    assert!(h.app.body_visible("KB") && h.app.body_visible("KL"), "first placement keeps its state");
}

/// In a placed copy of a component, Alt-click on a group's eye goes by that copy's bodies
/// (`KB (K:2)`): with the copy's body hidden, the first click shows it, even while the first
/// placement's body shows; the first placement's body keeps its state.
#[test]
fn group_contents_in_a_placed_copy_go_by_that_copys_bodies() {
    let mut h = Harness::new();
    let made = h.app.run("component.create", json!({"name":"K"})).unwrap();
    let (k, first) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    h.app.run("solid.box", json!({"body_name":"KB","length":10,"width":10,"height":10})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"occurrence":first})).unwrap()["occurrence"].as_u64().unwrap();
    let group = made_group(&h.app.run("browser.group", json!({"component":k,"folder":"bodies","items":["KB"]})).unwrap());
    let copy = h.app.session.doc.world_body_name(&h.app.session.model.state(), "KB", k, &[second]);
    h.app.run("browser.visibility", json!({"items":[copy.clone()],"visible":false})).unwrap();
    h.settle();
    let (first_scope, copy_scope) = (format!("o:{first}"), format!("o:{second}"));
    assert!(group_contents_shown(&h.app, group, &first_scope), "the first placement's body shows");
    assert!(!group_contents_shown(&h.app, group, &copy_scope), "the copy's body is hidden");

    crate::browser::toggle_group_contents(&mut h.app, group, &copy_scope);
    assert!(h.app.body_visible(&copy) && h.app.body_visible("KB"), "{:?}", h.app.session.visibility.hidden_bodies);
    crate::browser::toggle_group_contents(&mut h.app, group, &copy_scope);
    assert!(!h.app.body_visible(&copy) && h.app.body_visible("KB"), "{:?}", h.app.session.visibility.hidden_bodies);
}

/// Isolate in a group's menu under a placed copy isolates that copy's bodies, not the first
/// placement's: the copy shows its body under its placed name.
#[test]
fn isolate_in_a_placed_copys_group_menu_goes_by_that_copys_bodies() {
    let mut h = Harness::new();
    let made = h.app.run("component.create", json!({"name":"K"})).unwrap();
    let (k, first) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    h.app.run("solid.box", json!({"body_name":"KB","length":10,"width":10,"height":10})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"occurrence":first})).unwrap()["occurrence"].as_u64().unwrap();
    let group = made_group(&h.app.run("browser.group", json!({"component":k,"folder":"bodies","items":["KB"]})).unwrap());
    h.settle();
    let copy = h.app.session.doc.world_body_name(&h.app.session.model.state(), "KB", k, &[second]);
    let isolated = |scope: &str| {
        let items = crate::browser::group_items(&h.app, group, scope);
        let isolate = items.iter().find(|i| i.id == "ui.isolate").map(|i| i.params.clone());
        isolate.flatten().map(|p| p["bodies"].clone())
    };
    let moved = |scope: &str| {
        let items = crate::browser::group_items(&h.app, group, scope);
        items.iter().find(|i| i.id == "ui.moveBodies").and_then(|i| i.params.clone()).map(|p| p["bodies"].clone())
    };
    assert_eq!(moved(&format!("o:{first}")), Some(json!(["KB"])), "Move/Copy takes the first placement's body (#36443)");
    assert_eq!(moved(&format!("o:{second}")), Some(json!([copy])), "and in the copy the copy's body");
    assert_eq!(isolated(&format!("o:{first}")), Some(json!(["KB"])), "the first placement isolates its own body");
    assert_eq!(isolated(&format!("o:{second}")), Some(json!([copy])), "the copy isolates the copy's body");

    // A menu kept for a copy that is gone isolates nothing: the world holds none of its bodies.
    h.app.run("selection.delete", json!({"occurrences":[second]})).unwrap();
    h.settle();
    let gone = crate::browser::group_items(&h.app, group, &format!("o:{second}"));
    let isolate = gone.iter().find(|i| i.id == "ui.isolate");
    assert!(isolate.is_some_and(|i| !i.enabled), "Isolate is off for a deleted copy: {:?}", isolate.map(|i| &i.params));
}

/// #9680: a press on an eye that drags over other eyes sets each eye it passes to the first eye's
/// new state, and the whole drag is one undo step.
#[test]
fn eye_drag_sets_every_eye_it_passes_in_one_undo_step() {
    for eye_left in [false, true] {
        let mut h = Harness::new();
        three_bodies(&mut h);
        if eye_left {
            h.call("ui.prefs", json!({"browser_eye_left": true}));
            h.settle();
        }
        let undo = h.app.session.undo.len();
        h.step(&json!({"drag":[{"handle":"eye:One"},{"handle":"eye:Three"}],"steps":40})).unwrap();
        h.settle();
        for name in ["One", "Two", "Three"] {
            assert!(body_hidden(&h, name), "eye_left {eye_left}: {name} is hidden by the drag");
        }
        assert_eq!(h.app.session.undo.len(), undo + 1, "eye_left {eye_left}: the drag is one undo step");
        h.app.run("edit.undo", json!({})).unwrap();
        for name in ["One", "Two", "Three"] {
            assert!(!body_hidden(&h, name), "eye_left {eye_left}: one undo shows {name} again");
        }
    }
}

/// #37132: with the undo history full, which drops its oldest step for each new one, a drag over the
/// eyes is still one undo step.
#[test]
fn eye_drag_is_one_undo_step_with_a_full_history() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    h.fill_undo_history();
    let last = h.app.session.undo.last().unwrap().doc.clone();
    h.step(&json!({"drag":[{"handle":"eye:One"},{"handle":"eye:Three"}],"steps":40})).unwrap();
    h.settle();
    for name in ["One", "Two", "Three"] {
        assert!(body_hidden(&h, name), "{name} is hidden by the drag");
    }
    h.app.run("edit.undo", json!({})).unwrap();
    for name in ["One", "Two", "Three"] {
        assert!(!body_hidden(&h, name), "one undo shows {name} again");
    }
    assert!(std::sync::Arc::ptr_eq(&h.app.session.undo.last().unwrap().doc, &last), "the step under the drag is the one made before it");
}

/// #37132: the same when a step of the drag goes back to what the step before the drag went back to:
/// the hide of One before it and the drag's show of Two both go back to One shown, Two and Three not.
#[test]
fn eye_drag_with_a_full_history_leaves_an_equal_earlier_step_alone() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    h.fill_undo_history();
    for name in ["Two", "Three", "One"] {
        h.app.run("browser.visibility", json!({"items":[name],"visible":false})).unwrap();
    }
    h.settle();
    h.step(&json!({"drag":[{"handle":"eye:One"},{"handle":"eye:Three"}],"steps":40})).unwrap();
    h.settle();
    let hidden = |h: &Harness| ["One", "Two", "Three"].map(|name| body_hidden(h, name));
    assert_eq!(hidden(&h), [false; 3], "the drag shows all three");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(hidden(&h), [true; 3], "one undo takes back the whole drag");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(hidden(&h), [false, true, true], "the hide before the drag is its own step");
}

/// #9680: an eye already in the target state stays as it is: a drag from a shown eye over a hidden
/// one hides both, and undo brings back the hidden one as it was.
#[test]
fn eye_drag_leaves_an_eye_already_in_the_target_state_alone() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    h.app.run("browser.visibility", json!({"items":["Two"],"visible":false})).unwrap();
    h.settle();
    h.step(&json!({"drag":[{"handle":"eye:One"},{"handle":"eye:Three"}],"steps":40})).unwrap();
    h.settle();
    for name in ["One", "Two", "Three"] {
        assert!(body_hidden(&h, name), "{name} is hidden: the hidden eye is not flipped back");
    }
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(!body_hidden(&h, "One") && !body_hidden(&h, "Three"), "undo shows the two the drag hid");
    assert!(body_hidden(&h, "Two"), "undo keeps the eye hidden before the drag");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(!body_hidden(&h, "Two"), "the hide before the drag is its own undo step");
}

/// #9680: a plain click on an eye still toggles that one row, as one undo step.
#[test]
fn a_plain_eye_click_still_toggles_one_row_as_one_undo_step() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"eye:Two"}})).unwrap();
    h.settle();
    assert!(body_hidden(&h, "Two") && !body_hidden(&h, "One") && !body_hidden(&h, "Three"), "only Two is hidden");
    assert_eq!(h.app.session.undo.len(), undo + 1, "the click is one undo step");
}

/// #9680: a drag over the eyes that rests near the rows' bottom edge scrolls them, and the eyes
/// the rows bring under the pointer take the drag's state too.
#[test]
fn eye_drag_near_the_rows_bottom_edge_scrolls_them() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1400,"height":900}));
    for i in 0..35 {
        h.app.run("sketch.create", json!({"plane":"XY", "name":format!("Sketch{i}")})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.settle();
    assert!(handle_at("row:Sketch34").is_none(), "the rows overflow the card");
    let card = rect_of("browser:card").unwrap();
    let eye = handle_at("eye:Sketch0").unwrap();
    h.call("ui.drag", json!({"x0": eye.x, "y0": eye.y, "x1": eye.x, "y1": card.bottom() - 10.0, "steps": 20, "hold_end": 240}));
    h.settle();
    assert!(handle_at("row:Sketch34").is_some(), "the drag scrolled the list down to its last row");
    assert!(h.app.session.visibility.hidden_sketches.len() > 10, "the eyes the drag reached are hidden");
}

/// #30727: a body's row dragged to the rows' bottom edge and held there scrolls them, as an eye
/// drag does, so it can be dropped where it was out of view.
#[test]
fn row_drag_held_at_the_rows_bottom_edge_scrolls_them() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1400,"height":900}));
    for i in 0..35 {
        let params = json!({"length":4,"width":4,"height":4,"corner":[i * 6, 0, 0],"operation":"new","body_name":format!("Box{i:02}")});
        h.app.run("solid.box", params).unwrap();
    }
    h.settle();
    assert!(handle_at("row:Box34").is_none(), "the rows overflow the card");
    let card = rect_of("browser:card").unwrap();
    let row = handle_at("row:Box00").unwrap();
    h.call("ui.drag", json!({"x0": row.x, "y0": row.y, "x1": row.x, "y1": card.bottom() - 10.0, "steps": 20, "hold_end": 240}));
    h.settle();
    assert!(handle_at("row:Box34").is_some(), "the drag scrolled the rows down to the last body");
}

/// #9680: a drag from the Origin's eye over the plane eyes is one undo step of its own, and the show
/// before it stays a step: one undo takes back only the drag. The Origin's eye is not an undo step (a
/// click on it is not either), so that one undo leaves it as the drag set it.
#[test]
fn eye_drag_from_the_origin_is_its_own_undo_step_and_leaves_an_earlier_show_alone() {
    let mut h = Harness::new();
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"One"})).unwrap();
    h.app.run("browser.visibility", json!({"items":["One"],"visible":false})).unwrap();
    h.app.run("browser.visibility", json!({"items":["One"],"visible":true})).unwrap();
    h.app.run("browser.expand_all", json!({})).unwrap();
    h.settle();
    let undo = h.app.session.undo.len();
    h.step(&json!({"drag":[{"handle":"eye:Origin"},{"handle":"eye:YZ"}],"steps":40})).unwrap();
    h.settle();
    let origin_hidden = |h: &Harness| h.app.session.visibility.origin_hidden == Some(true);
    assert!(origin_hidden(&h) && h.app.session.visibility.hidden_origin.iter().any(|k| k == "YZ"), "the drag hid the Origin and its planes");
    assert_eq!(h.app.session.undo.len(), undo + 1, "the drag is one undo step");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(!body_hidden(&h, "One"), "one undo takes back only the drag: the show before it stays");
    assert!(h.app.session.visibility.hidden_origin.is_empty(), "the planes the drag hid are shown again");
    assert!(origin_hidden(&h), "the Origin's eye is not an undo step: it keeps what the drag set");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(body_hidden(&h, "One"), "the show is its own undo step: undoing it hides One again");
}

/// #9953: hiding or showing a sketch or body dynamically dims/undims the row without needing a full row rebuild.
#[test]
fn hiding_or_showing_body_or_sketch_updates_row_dimming() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"One"})).unwrap();
    h.app.run("browser.expand_all", json!({})).unwrap();
    h.settle();

    // Toggle body hidden via eye click
    h.step(&json!({"click":{"handle":"eye:One"}})).unwrap();
    h.settle();
    assert!(body_hidden(&h, "One"));

    // Toggle body shown again via eye click
    h.step(&json!({"click":{"handle":"eye:One"}})).unwrap();
    h.settle();
    assert!(!body_hidden(&h, "One"));
}

/// #7267: the design's top row is named after its file, like its tab, even when the file was
/// renamed away from the name stored in the design; a rename since the last save shows at once.
#[test]
fn the_top_row_follows_the_file_name_like_the_tab() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("component.rename", json!({"component": 0, "name": "Plate"})).unwrap();
    h.app.session.mark_saved();
    h.settle();
    assert!(handle_at("row:Plate").is_some(), "an unsaved design shows its own name");
    // The file was saved as one name and renamed on disk: the document itself is unchanged.
    h.app.session.path = Some("parts/Plate rev C.solidcraft".into());
    h.settle();
    assert!(handle_at("row:Plate rev C").is_some(), "the top row shows the file's name");
    assert!(handle_at("row:Plate").is_none(), "not the name stored in the design");
    assert_eq!(crate::documents::tabs_info(&h.app)[0].0, "Plate rev C", "the tab shows the same name");
    h.app.run("component.rename", json!({"component": 0, "name": "Lid"})).unwrap();
    h.settle();
    assert!(handle_at("row:Lid").is_some(), "a rename since the last save shows on the top row");
    assert_eq!(crate::documents::tabs_info(&h.app)[0].0, "Lid");
    // With the preference off, a saved design's tab and top row show its own name, as before.
    h.app.session.mark_saved();
    h.app.session.path = Some("parts/Plate rev D.solidcraft".into());
    h.app.preferences.names_from_file = false;
    h.settle();
    assert!(handle_at("row:Lid").is_some(), "the design's own name, not the file's");
    assert!(handle_at("row:Plate rev D").is_none());
    assert_eq!(crate::documents::tabs_info(&h.app)[0].0, "Lid");
    h.app.preferences.names_from_file = true;
    h.settle();
    assert!(handle_at("row:Plate rev D").is_some(), "on again: the file's name");
}

/// Draw content without either panel host. Changing submission order does not change IDs,
/// screen placement or the input stream, so these exercise the adapters' shared boundary.
fn semantic_frame(h: &mut Harness, owners: &[ContentOwner], events: Vec<egui::Event>, modifiers: egui::Modifiers) {
    semantic_frame_switch(h, owners, events, modifiers, None);
}

fn semantic_frame_switch(h: &mut Harness, owners: &[ContentOwner], events: Vec<egui::Event>, modifiers: egui::Modifiers, tab: Option<usize>) {
    semantic_frame_transitions(h, owners, events, modifiers, tab, None);
}

fn semantic_frame_transitions(
    h: &mut Harness,
    owners: &[ContentOwner],
    events: Vec<egui::Event>,
    modifiers: egui::Modifiers,
    tab: Option<usize>,
    after_content: Option<usize>,
) {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 900.0))),
        focused: true,
        events: std::iter::once(egui::Event::ModifiersChanged(modifiers)).chain(events).collect(),
        ..Default::default()
    };
    h.ctx
        .run_ui(raw, |ui| {
            crate::scenario::clear_handles();
            publish_row_prefs(&h.app, ui.ctx());
            eye_drag_frame(&mut h.app, ui.ctx());
            semantic_content::begin(&mut h.app, ui.ctx());
            if let Some(tab) = tab {
                crate::documents::switch(&mut h.app, tab);
            }
            for &owner in owners {
                let x = if owner == ContentOwner::BROWSER { 10.0 } else { 450.0 };
                let mut content = ui.new_child(
                    egui::UiBuilder::new().id_salt(("semantic-test", owner)).max_rect(Rect::from_min_size(pos2(x, 10.0), vec2(400.0, 850.0))),
                );
                let request = if owner == ContentOwner::HISTORY {
                    ContentRequest::ActiveBodiesOrigin
                } else {
                    ContentRequest::Browser { shrink_height: false }
                };
                semantic_content::show(&mut h.app, &mut content, owner, request);
            }
            if let Some(tab) = after_content {
                crate::documents::switch(&mut h.app, tab);
            }
            semantic_content::finalize(&mut h.app, ui.ctx());
            // App paths may converge after an early return; finalization must be idempotent.
            semantic_content::finalize(&mut h.app, ui.ctx());
            if ui.ctx().data_mut(|data| data.remove_temp::<bool>(egui::Id::unique("semantic-test-discard"))).unwrap_or(false) {
                ui.ctx().request_discard("repeat semantic layout after input");
            }
        })
        .textures_delta
        .clear();
}

fn semantic_at(owner: ContentOwner, label: &str) -> Pos2 {
    semantic_content::output(owner).rows.into_iter().find(|(name, ..)| name == label).unwrap().1.center()
}

fn semantic_control(owner: ContentOwner, handle: &str) -> Pos2 {
    let rows = semantic_content::output(owner).rows;
    crate::scenario::handles(handle)
        .into_iter()
        .find(|(name, point)| name == handle && rows.iter().any(|(_, rect, ..)| rect.contains(*point)))
        .unwrap()
        .1
}

fn semantic_button(at: Pos2, button: egui::PointerButton, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::PointerButton { pos: at, button, pressed, modifiers }
}

fn semantic_click(h: &mut Harness, owners: &[ContentOwner], at: Pos2, modifiers: egui::Modifiers) {
    semantic_frame(h, owners, vec![egui::Event::PointerMoved(at)], modifiers);
    semantic_frame(h, owners, vec![semantic_button(at, egui::PointerButton::Primary, true, modifiers)], modifiers);
    semantic_frame(h, owners, vec![semantic_button(at, egui::PointerButton::Primary, false, modifiers)], modifiers);
}

/// The Bodies rows at the top of the History take the arrows as the Browser's do, so a click on one
/// keeps them from the view too, plain and with Shift.
#[test]
fn arrows_in_the_historys_bodies_rows_leave_the_view_alone() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    h.app.preferences.navigation.look_at_anim = false;
    h.app.ui.show_browser = false;
    h.app.run("view.history_layout", json!({"dock":"left","width":260})).unwrap();
    h.app.preferences.timeline_origin_bodies = true;
    h.frames(4);
    let body = semantic_at(ContentOwner::HISTORY, "One");
    h.step(&json!({"click":[body.x, body.y]})).unwrap();
    h.frames(2);
    let before = h.app.cam;
    h.step(&json!({"key": "ArrowDown"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection, [Sel::Body { name: "Two".into() }], "Down goes to the next body");
    assert_eq!(h.app.cam, before, "and does not turn the view");
    h.step(&json!({"key": "ArrowDown", "shift": true})).unwrap();
    h.frames(2);
    assert_eq!(h.app.session.selection.len(), 2, "Shift+Down adds the third body");
    assert_eq!(h.app.cam, before, "and does not turn the view");
    // Closed, the History gives the arrows up at once, with no frame drawn in between.
    h.app.run("view.timeline", json!({"visible": false})).unwrap();
    h.step(&json!({"key": "ArrowLeft"})).unwrap();
    h.frames(2);
    assert!((h.app.cam.yaw - before.yaw).abs() > 0.1, "Left turns the view once the History is closed");
}

#[test]
fn history_bodies_and_origin_work_with_browser_hidden() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    h.app.ui.show_browser = false;
    h.app.run("view.history_layout", json!({"dock":"left","width":260})).unwrap();
    h.app.preferences.timeline_origin_bodies = true;
    h.app.tree.expanded.insert("origin".into());
    h.frames(4);
    assert!(drawn_rows().is_empty() && drawn_occurrences().is_empty());
    let body = semantic_at(ContentOwner::HISTORY, "One");
    h.step(&json!({"move":[body.x, body.y]})).unwrap();
    assert_eq!(h.app.viewport.hover_bodies, ["One"]);
    h.step(&json!({"click":[body.x, body.y]})).unwrap();
    assert_eq!(h.app.session.selection, [Sel::Body { name: "One".into() }]);
    let eye = semantic_control(ContentOwner::HISTORY, "eye:One");
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":[eye.x, eye.y]})).unwrap();
    assert!(body_hidden(&h, "One"));
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let plane = semantic_at(ContentOwner::HISTORY, "XY");
    h.step(&json!({"move":[plane.x, plane.y]})).unwrap();
    assert_eq!(h.app.viewport.hover_plane.as_deref(), Some("XY"));
    h.step(&json!({"click":[plane.x, plane.y]})).unwrap();
    assert_eq!(h.app.session.selection, [Sel::Plane { name: "XY".into(), feature: None }]);
    h.step(&json!({"click":[plane.x, plane.y],"button":"right"})).unwrap();
    assert_eq!(h.app.menu.target, Target::OriginPlane { name: "XY".into() });
    crate::context_menu::close(&mut h.app);
    h.frames(2);
    let body = semantic_at(ContentOwner::HISTORY, "Two");
    h.step(&json!({"click":[body.x, body.y],"button":"right"})).unwrap();
    assert_eq!(h.app.menu.target, Target::Body { name: "Two".into() });
    crate::context_menu::close(&mut h.app);
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("solid.combine");
    h.frames(2);
    for name in ["One", "Two"] {
        let body = semantic_at(ContentOwner::HISTORY, name);
        h.step(&json!({"click":[body.x, body.y]})).unwrap();
    }
    let dialog = h.app.dialog.as_ref().unwrap();
    assert_eq!(dialog.inputs[0].items, [Sel::Body { name: "One".into() }]);
    assert_eq!(dialog.inputs[1].items, [Sel::Body { name: "Two".into() }]);
    assert!(h.app.session.selection.is_empty(), "tool picks do not leak into document selection");
}

#[test]
fn semantic_owner_submission_order_preserves_hover_selection_picks_and_single_visibility_command() {
    for owners in [[ContentOwner::BROWSER, ContentOwner::HISTORY], [ContentOwner::HISTORY, ContentOwner::BROWSER]] {
        for owner in [ContentOwner::BROWSER, ContentOwner::HISTORY] {
            let mut h = Harness::new();
            three_bodies(&mut h);
            for _ in 0..3 {
                semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
            }
            let body = semantic_at(owner, "One");
            semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(body)], egui::Modifiers::NONE);
            assert_eq!(h.app.viewport.hover_bodies, ["One"], "{owners:?}, {owner:?}");
            let ctrl = egui::Modifiers { ctrl: true, ..Default::default() };
            semantic_click(&mut h, &owners, body, ctrl);
            assert_eq!(h.app.session.selection, [Sel::Body { name: "One".into() }], "Ctrl must toggle exactly once");
            let eye = semantic_control(owner, "eye:Two");
            let undo = h.app.session.undo.len();
            semantic_click(&mut h, &owners, eye, egui::Modifiers::NONE);
            assert_eq!(h.app.session.undo.len(), undo + 1, "visibility command runs once");
            assert!(body_hidden(&h, "Two"));
            h.app.run("select.clear", json!({})).unwrap();
            h.app.start("solid.combine");
            for name in ["One", "Three"] {
                let body = semantic_at(owner, name);
                semantic_click(&mut h, &owners, body, egui::Modifiers::NONE);
            }
            let dialog = h.app.dialog.as_ref().unwrap();
            assert_eq!(dialog.inputs[0].items, [Sel::Body { name: "One".into() }]);
            assert_eq!(dialog.inputs[1].items, [Sel::Body { name: "Three".into() }]);
            assert!(h.app.session.selection.is_empty());
        }
    }
}

#[test]
fn absent_semantic_owners_expire_geometry_and_hover_without_losing_selection_or_folds() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    h.app.tree.expanded.insert("origin".into());
    let owners = [ContentOwner::BROWSER, ContentOwner::HISTORY];
    for _ in 0..3 {
        semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
    }
    let body = semantic_at(ContentOwner::HISTORY, "One");
    semantic_click(&mut h, &owners, body, egui::Modifiers::NONE);
    assert_eq!(h.app.viewport.hover_bodies, ["One"]);
    let selected = h.app.session.selection.clone();
    let folds = (h.app.tree.collapsed.clone(), h.app.tree.expanded.clone());
    semantic_frame(&mut h, &[], Vec::new(), egui::Modifiers::NONE);
    assert!(h.app.viewport.hover_bodies.is_empty() && h.app.viewport.hover_plane.is_none());
    for owner in owners {
        let output = semantic_content::output(owner);
        assert!(output.rows.is_empty() && output.occurrences.is_empty());
    }
    assert_eq!(h.app.session.selection, selected);
    assert_eq!((h.app.tree.collapsed.clone(), h.app.tree.expanded.clone()), folds);
    // Unrelated viewport contributors must survive frames with no semantic presentations.
    h.app.viewport.hover_bodies = vec!["external contributor".into()];
    h.app.viewport.hover_plane = Some("external plane".into());
    semantic_frame(&mut h, &[], Vec::new(), egui::Modifiers::NONE);
    assert_eq!(h.app.viewport.hover_bodies, ["external contributor"]);
    assert_eq!(h.app.viewport.hover_plane.as_deref(), Some("external plane"));
    // Egui hit-tests the previous pass: register the reappearing rows before moving to one.
    semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
    let body = semantic_at(ContentOwner::HISTORY, "One");
    semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(body)], egui::Modifiers::NONE);
    assert!(
        h.app.viewport.hover_bodies.contains(&"external contributor".into()) && h.app.viewport.hover_bodies.contains(&"One".into()),
        "hover contributors: {:?}",
        h.app.viewport.hover_bodies
    );
    let plane = semantic_at(ContentOwner::HISTORY, "XY");
    semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(plane)], egui::Modifiers::NONE);
    assert_eq!(h.app.viewport.hover_plane.as_deref(), Some("XY"));
    semantic_frame(&mut h, &[], Vec::new(), egui::Modifiers::NONE);
    assert_eq!(h.app.viewport.hover_bodies, ["external contributor"]);
    assert_eq!(h.app.viewport.hover_plane.as_deref(), Some("external plane"));
}

#[test]
fn semantic_shift_and_ctrl_ranges_use_each_owners_anchor_and_complete_previous_order() {
    for owners in [[ContentOwner::BROWSER, ContentOwner::HISTORY], [ContentOwner::HISTORY, ContentOwner::BROWSER]] {
        for (owner, other) in [(ContentOwner::BROWSER, ContentOwner::HISTORY), (ContentOwner::HISTORY, ContentOwner::BROWSER)] {
            let mut h = Harness::new();
            three_bodies(&mut h);
            for _ in 0..3 {
                semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
            }
            let first = semantic_at(owner, "One");
            semantic_click(&mut h, &owners, first, egui::Modifiers::NONE);
            let unrelated = semantic_at(other, "Three");
            semantic_click(&mut h, &owners, unrelated, egui::Modifiers::NONE);
            let middle = semantic_at(owner, "Two");
            semantic_click(&mut h, &owners, middle, egui::Modifiers { shift: true, ..Default::default() });
            assert_eq!(h.app.session.selection, [Sel::Body { name: "One".into() }, Sel::Body { name: "Two".into() }]);
            // Start below the target, so the current order is incomplete at the Shift click.
            let last = semantic_at(owner, "Three");
            semantic_click(&mut h, &owners, last, egui::Modifiers::NONE);
            let first = semantic_at(owner, "One");
            semantic_click(&mut h, &owners, first, egui::Modifiers { shift: true, ctrl: true, ..Default::default() });
            let names: BTreeSet<_> = h.app.session.selection.iter().filter_map(|selection| picked_body(selection).map(str::to_owned)).collect();
            assert_eq!(names, BTreeSet::from(["One".into(), "Two".into(), "Three".into()]));
        }
    }
}

#[test]
fn browser_body_reveal_survives_history_only_and_unrelated_presentations() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    reveal_body(&mut h.app, "Three");
    for owners in [&[ContentOwner::HISTORY][..], &[][..], &[ContentOwner::HISTORY][..]] {
        semantic_frame(&mut h, owners, Vec::new(), egui::Modifiers::NONE);
        assert_eq!(h.app.tree.reveal.as_deref(), Some("Three"));
    }
    h.app.ui.show_browser = true;
    h.app.ui.show_timeline = false;
    set_browser_collapsed(&mut h, true);
    assert_eq!(h.app.tree.reveal.as_deref(), Some("Three"), "collapsed Browser does not acknowledge a row");
    set_browser_collapsed(&mut h, false);
    for _ in 0..4 {
        semantic_frame(&mut h, &[ContentOwner::HISTORY, ContentOwner::BROWSER], Vec::new(), egui::Modifiers::NONE);
    }
    assert!(h.app.tree.reveal.is_none());
    assert!(drawn_rows().iter().any(|(label, ..)| label == "Three"));
}

#[test]
fn history_reveal_survives_hidden_and_nonmatching_content_in_all_existing_compositions() {
    for (left, combined) in [(false, false), (true, false), (false, true)] {
        let mut h = Harness::new();
        h.app.home.open = false;
        let feature = h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"name":"Target","body_name":"Body"})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        h.app.run("view.history_layout", json!({"dock":if left { "left" } else { "bottom" }})).unwrap();
        h.app.preferences.history_in_browser = combined;
        h.app.ui.show_timeline = false;
        h.app.ui.show_browser = false;
        h.app.tree.timeline_reveal = Some(feature);
        h.frames(3);
        assert_eq!(h.app.tree.timeline_reveal, Some(feature));
        semantic_frame(&mut h, &[ContentOwner::HISTORY], Vec::new(), egui::Modifiers::NONE);
        assert_eq!(h.app.tree.timeline_reveal, Some(feature), "Bodies/Origin is not a feature presentation");
        if combined {
            h.app.ui.show_browser = true;
            h.app.tree.collapsed.insert("c0/history".into());
            h.frames(3);
            assert_eq!(h.app.tree.timeline_reveal, Some(feature), "a folded combined History retains the request");
            h.app.tree.collapsed.remove("c0/history");
        } else {
            h.app.ui.show_timeline = true;
        }
        h.frames(8);
        assert!(h.app.tree.timeline_reveal.is_none(), "left={left}, combined={combined}");
    }
}

#[test]
fn native_feature_reveal_waits_for_its_intended_browser_composition() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Body"})).unwrap();
    let id = h.app.session.doc.features[0].id;
    reveal_feature(&mut h.app, id, "Body");
    h.app.preferences.history_in_browser = true;
    h.frames(3);
    assert!(h.app.tree.reveal_feature.is_some(), "combined History does not consume a native Features request");
    h.app.preferences.history_in_browser = false;
    h.frames(4);
    assert!(h.app.tree.reveal_feature.is_none());
}

#[test]
fn eye_capture_disappearance_finishes_one_undo_group_and_does_not_transfer_to_another_owner() {
    for owner in [ContentOwner::BROWSER, ContentOwner::HISTORY] {
        let mut h = Harness::new();
        three_bodies(&mut h);
        let owners = [ContentOwner::BROWSER, ContentOwner::HISTORY];
        for _ in 0..3 {
            semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
        }
        let first = semantic_control(owner, "eye:One");
        let undo = h.app.session.undo.len();
        semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(first)], egui::Modifiers::NONE);
        semantic_frame(
            &mut h,
            &owners,
            vec![semantic_button(first, egui::PointerButton::Primary, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        let middle = semantic_control(owner, "eye:Two");
        for at in [first + vec2(0.0, 7.0), middle] {
            semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(at)], egui::Modifiers::NONE);
        }
        assert!(h.ctx.data(|data| data.get_temp::<bool>(crate::ui_kit::eye_drag_id())).is_some());
        assert!(body_hidden(&h, "One") && body_hidden(&h, "Two") && !body_hidden(&h, "Three"));
        let other = if owner == ContentOwner::BROWSER { ContentOwner::HISTORY } else { ContentOwner::BROWSER };
        let other_eye = semantic_control(other, "eye:Three");
        semantic_frame(&mut h, &[], Vec::new(), egui::Modifiers::NONE);
        assert!(h.ctx.data(|data| data.get_temp::<bool>(crate::ui_kit::eye_drag_id())).is_none());
        assert!(h.app.tree.eye_press.is_none());
        assert_eq!(h.app.session.undo.len(), undo + 1, "disappearance closes the existing drag group");
        semantic_frame(&mut h, &[other], vec![egui::Event::PointerMoved(other_eye)], egui::Modifiers::NONE);
        assert!(!body_hidden(&h, "Three"), "the vanished owner's eye target cannot transfer to another presentation");
        semantic_frame(
            &mut h,
            &owners,
            vec![semantic_button(other_eye, egui::PointerButton::Primary, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(!body_hidden(&h, "One") && !body_hidden(&h, "Two") && !body_hidden(&h, "Three"));
    }
}

#[test]
fn shared_body_origin_rows_keep_their_geometry_labels_and_composition() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    h.app.tree.expanded.insert("origin".into());
    let owners = [ContentOwner::BROWSER, ContentOwner::HISTORY];
    for _ in 0..3 {
        semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
    }
    let browser = semantic_content::output(ContentOwner::BROWSER);
    let history = semantic_content::output(ContentOwner::HISTORY);
    let labels: Vec<_> = history.rows.iter().map(|(label, ..)| label.as_str()).collect();
    assert_eq!(labels, ["Bodies", "One", "Two", "Three", "Origin", "O", "X", "Y", "Z", "XY", "XZ", "YZ"]);
    for (label, rect, fold, open) in history.rows {
        let (_, browser_rect, browser_fold, browser_open) = browser.rows.iter().find(|(name, ..)| *name == label).unwrap();
        assert_eq!(rect.height(), browser_rect.height(), "{label}: existing shared row height");
        assert_eq!(fold.is_some(), browser_fold.is_some(), "{label}: existing disclosure composition");
        assert_eq!(open, *browser_open, "{label}: canonical fold state");
    }
    assert_eq!(drawn_rows(), browser.rows, "legacy automation remains Browser-only");
}

#[test]
fn semantic_drop_runs_once_in_either_owner_submission_order() {
    for owners in [[ContentOwner::BROWSER, ContentOwner::HISTORY], [ContentOwner::HISTORY, ContentOwner::BROWSER]] {
        for owner in [ContentOwner::BROWSER, ContentOwner::HISTORY] {
            let mut h = Harness::new();
            three_bodies(&mut h);
            let group = made_group(&h.app.run("browser.group", json!({"component":0,"folder":"bodies","name":"Destination"})).unwrap());
            for _ in 0..3 {
                semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
            }
            let from = semantic_at(owner, "One");
            let to = semantic_at(owner, "Destination");
            let undo = h.app.session.undo.len();
            semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(from)], egui::Modifiers::NONE);
            semantic_frame(
                &mut h,
                &owners,
                vec![semantic_button(from, egui::PointerButton::Primary, true, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            for at in [from + vec2(8.0, 0.0), to] {
                semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(at)], egui::Modifiers::NONE);
            }
            semantic_frame(
                &mut h,
                &owners,
                vec![semantic_button(to, egui::PointerButton::Primary, false, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            assert!(h.app.session.doc.browser_group(group).unwrap().has_item("One"));
            assert_eq!(h.app.session.undo.len(), undo + 1, "{owners:?}, {owner:?}: exactly one drop command");
            h.app.run("edit.undo", json!({})).unwrap();
            assert!(!h.app.session.doc.browser_group(group).unwrap().has_item("One"));
        }
    }
}

#[test]
fn disappearing_semantic_drag_owner_releases_only_its_payload_and_widget_capture() {
    for owner in [ContentOwner::BROWSER, ContentOwner::HISTORY] {
        let mut h = Harness::new();
        three_bodies(&mut h);
        for _ in 0..3 {
            semantic_frame(&mut h, &[owner], Vec::new(), egui::Modifiers::NONE);
        }
        let from = semantic_at(owner, "One");
        semantic_frame(&mut h, &[owner], vec![egui::Event::PointerMoved(from)], egui::Modifiers::NONE);
        semantic_frame(
            &mut h,
            &[owner],
            vec![semantic_button(from, egui::PointerButton::Primary, true, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
        );
        semantic_frame(&mut h, &[owner], vec![egui::Event::PointerMoved(from + vec2(10.0, 0.0))], egui::Modifiers::NONE);
        assert!(egui::DragAndDrop::has_payload_of_type::<Dragged>(&h.ctx));
        semantic_frame(&mut h, &[], Vec::new(), egui::Modifiers::NONE);
        assert!(!egui::DragAndDrop::has_any_payload(&h.ctx));
        assert!(h.ctx.dragged_id().is_none());
        assert!(semantic_content::output(owner).rows.is_empty());
    }
}

#[test]
fn pending_semantic_reveals_expire_when_their_targets_are_removed() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Body"})).unwrap();
    let feature = h.app.session.doc.features[0].id;
    let other = h
        .app
        .run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[20,0,0],"operation":"new_body","body_name":"Other"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    h.app.run("timeline.suppress", json!({"feature":other})).unwrap();
    reveal_body(&mut h.app, "Body");
    reveal_feature(&mut h.app, feature, "Body");
    h.app.tree.reveal = Some("Body".into());
    h.app.tree.timeline_reveal = Some(feature);
    h.app.run("selection.delete", json!({"items":[Sel::Feature { id: feature }]})).unwrap();
    semantic_frame(&mut h, &[], Vec::new(), egui::Modifiers::NONE);
    assert!(h.app.tree.reveal.is_none() && h.app.tree.reveal_feature.is_none() && h.app.tree.timeline_reveal.is_none());
}

#[test]
fn semantic_row_commands_are_consumed_once_across_layout_repeats() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let owners = [ContentOwner::BROWSER, ContentOwner::HISTORY];
    for _ in 0..3 {
        semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
    }
    let at = semantic_control(ContentOwner::HISTORY, "eye:One");
    let undo = h.app.session.undo.len();
    semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(at)], egui::Modifiers::NONE);
    semantic_frame(&mut h, &owners, vec![semantic_button(at, egui::PointerButton::Primary, true, egui::Modifiers::NONE)], egui::Modifiers::NONE);
    h.ctx.data_mut(|data| data.insert_temp(egui::Id::unique("semantic-test-discard"), true));
    semantic_frame(&mut h, &owners, vec![semantic_button(at, egui::PointerButton::Primary, false, egui::Modifiers::NONE)], egui::Modifiers::NONE);
    assert!(body_hidden(&h, "One"), "a repeated layout cannot toggle the eye back on");
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

#[test]
fn invisible_browser_content_keeps_its_reveal_and_publishes_no_geometry() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    reveal_body(&mut h.app, "Three");
    let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 900.0))), ..Default::default() };
    h.ctx
        .run_ui(raw, |ui| {
            semantic_content::begin(&mut h.app, ui.ctx());
            ui.set_opacity(0.0);
            semantic_content::show(&mut h.app, ui, ContentOwner::BROWSER, ContentRequest::Browser { shrink_height: false });
            semantic_content::finalize(&mut h.app, ui.ctx());
        })
        .textures_delta
        .clear();
    assert_eq!(h.app.tree.reveal.as_deref(), Some("Three"));
    assert!(drawn_rows().is_empty() && drawn_occurrences().is_empty());
}

#[test]
fn combined_history_reveal_opens_and_acknowledges_the_features_placement() {
    let (mut h, _, occurrence) = crate::test_support::component_box();
    let feature = h.app.session.model.state().body("Body1").unwrap().feature;
    h.app.preferences.history_in_browser = true;
    h.app.tree.close_row(&occurrence_key(&[occurrence]));
    reveal_in_history(&mut h.app, feature);
    h.app.tree.timeline_reveal = Some(feature);
    h.frames(6);
    assert!(is_open(&h.app, &occurrence_key(&[occurrence]), true));
    assert!(h.app.tree.reveal_feature.is_none() && h.app.tree.timeline_reveal.is_none());
    let name = &h.app.session.doc.feature(feature).unwrap().name;
    assert!(drawn_rows().iter().any(|(label, ..)| label == name));
}

#[test]
fn browser_editors_have_one_app_owned_host_when_both_presentations_are_hidden() {
    let (mut h, _, occurrence) = crate::test_support::component_box();
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [10, 0, 0], "capture": false})).unwrap();
    h.app.start("sketch.create");
    h.frames(4);
    assert!(drawn_rows().is_empty());
    assert_eq!(h.app.tree.capture_prompt.as_deref(), Some("sketch.create"));
    assert!(h.widget("Capture Position").is_some(), "the Capture Position question is hosted despite both panels being hidden");
}

#[test]
fn body_reveal_waits_through_rollback_until_its_creator_is_presented_again() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    reveal_body(&mut h.app, "Three");
    h.app.run("timeline.roll_to", json!({"position":1})).unwrap();
    for _ in 0..3 {
        semantic_frame(&mut h, &[ContentOwner::HISTORY, ContentOwner::BROWSER], Vec::new(), egui::Modifiers::NONE);
        assert_eq!(h.app.tree.reveal.as_deref(), Some("Three"), "rollback is not removal");
    }
    h.app.run("timeline.roll_to", json!({})).unwrap();
    for _ in 0..4 {
        semantic_frame(&mut h, &[ContentOwner::HISTORY, ContentOwner::BROWSER], Vec::new(), egui::Modifiers::NONE);
    }
    assert!(h.app.tree.reveal.is_none());
}

/// Make an actual second document tab with identical semantic names and IDs. Return to A;
/// tests can switch during an input frame without rebuilding or rendering B first.
fn matching_semantic_tab(h: &mut Harness) -> (usize, String, usize) {
    let original = h.app.docs.active;
    let incoming = solidcraft_engine::Session::new((*h.app.session.doc).clone());
    let original_session = h.app.session.uid;
    crate::documents::open_tab(&mut h.app, incoming).unwrap();
    assert_ne!(h.app.session.uid, original_session);
    let tab = h.app.docs.active;
    let document = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    crate::documents::switch(&mut h.app, original);
    (tab, document, undo)
}

fn semantic_drag_start(h: &mut Harness, owners: &[ContentOwner], from: Pos2) {
    semantic_frame(h, owners, vec![egui::Event::PointerMoved(from)], egui::Modifiers::NONE);
    semantic_frame(h, owners, vec![semantic_button(from, egui::PointerButton::Primary, true, egui::Modifiers::NONE)], egui::Modifiers::NONE);
    semantic_frame(h, owners, vec![egui::Event::PointerMoved(from + vec2(10.0, 0.0))], egui::Modifiers::NONE);
}

fn semantic_occurrence_at(owner: ContentOwner, occurrence: u64) -> Pos2 {
    semantic_content::output(owner).occurrences.into_iter().find(|(path, ..)| path.last() == Some(&occurrence)).unwrap().2.center()
}

#[test]
fn switching_documents_cancels_body_payloads_before_matching_incoming_groups_can_drop() {
    for after_begin in [false, true] {
        for owner in [ContentOwner::BROWSER, ContentOwner::HISTORY] {
            let mut h = Harness::new();
            three_bodies(&mut h);
            h.app.run("browser.group", json!({"component":0,"folder":"bodies","name":"Destination"})).unwrap();
            let (tab, document, undo) = matching_semantic_tab(&mut h);
            let owners = [ContentOwner::BROWSER, ContentOwner::HISTORY];
            for _ in 0..3 {
                semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
            }
            let from = semantic_at(owner, "One");
            let to = semantic_at(owner, "Destination");
            semantic_drag_start(&mut h, &owners, from);
            let outgoing = h.app.session.uid;
            let payload = egui::DragAndDrop::payload::<Dragged>(&h.ctx).unwrap();
            assert_eq!(payload.source.scope, outgoing);
            let stale_payload = (*payload).clone();
            if !after_begin {
                crate::documents::switch(&mut h.app, tab);
            }
            semantic_frame_switch(
                &mut h,
                &owners,
                vec![egui::Event::PointerMoved(to), semantic_button(to, egui::PointerButton::Primary, false, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
                after_begin.then_some(tab),
            );
            assert_ne!(h.app.session.uid, outgoing);
            assert_eq!(h.app.session.doc.to_json(), document);
            assert_eq!(h.app.session.undo.len(), undo);
            assert!(!egui::DragAndDrop::has_payload_of_type::<Dragged>(&h.ctx));
            assert!(h.ctx.dragged_id().is_none());
            // Even a delayed payload reintroduced after cancellation must fail provenance
            // validation; matching body/group names cannot make it belong to the new tab.
            egui::DragAndDrop::set_payload(&h.ctx, stale_payload);
            semantic_frame(
                &mut h,
                &owners,
                vec![semantic_button(to, egui::PointerButton::Primary, true, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            semantic_frame(
                &mut h,
                &owners,
                vec![semantic_button(to, egui::PointerButton::Primary, false, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            assert_eq!(h.app.session.doc.to_json(), document);
            assert_eq!(h.app.session.undo.len(), undo);
        }
    }
}

#[test]
fn switching_documents_cancels_occurrence_payloads_with_matching_component_and_path_ids() {
    for after_begin in [false, true] {
        let (mut h, _, occurrence) = crate::test_support::component_box();
        let destination = h.app.run("component.create", json!({"name":"Destination"})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        let (tab, document, undo) = matching_semantic_tab(&mut h);
        let owners = [ContentOwner::BROWSER];
        for _ in 0..3 {
            semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
        }
        let from = semantic_occurrence_at(ContentOwner::BROWSER, occurrence);
        let to = semantic_occurrence_at(ContentOwner::BROWSER, destination);
        semantic_drag_start(&mut h, &owners, from);
        assert!(egui::DragAndDrop::has_payload_of_type::<Dragged>(&h.ctx));
        if !after_begin {
            crate::documents::switch(&mut h.app, tab);
        }
        semantic_frame_switch(
            &mut h,
            &owners,
            vec![egui::Event::PointerMoved(to), semantic_button(to, egui::PointerButton::Primary, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
            after_begin.then_some(tab),
        );
        assert_eq!(h.app.session.doc.to_json(), document);
        assert_eq!(h.app.session.undo.len(), undo);
        assert!(!egui::DragAndDrop::has_payload_of_type::<Dragged>(&h.ctx));
        assert!(h.ctx.dragged_id().is_none());
    }
}

#[test]
fn switching_documents_clears_combined_history_drag_even_when_feature_ids_match() {
    for after_begin in [false, true] {
        let mut h = Harness::new();
        three_bodies(&mut h);
        h.app.preferences.history_in_browser = true;
        let source = h.app.session.doc.features[2].id;
        let target = h.app.session.doc.features[0].id;
        let (tab, document, undo) = matching_semantic_tab(&mut h);
        let owners = [ContentOwner::BROWSER];
        for _ in 0..3 {
            semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
        }
        let from = semantic_control(ContentOwner::BROWSER, &format!("row:browser-feature:c0:{source}"));
        let to = semantic_control(ContentOwner::BROWSER, &format!("row:browser-feature:c0:{target}"));
        semantic_drag_start(&mut h, &owners, from);
        assert!(!h.app.tree.content.owner(ContentOwner::BROWSER).unwrap().feature_drags.is_empty());
        if !after_begin {
            crate::documents::switch(&mut h.app, tab);
        }
        semantic_frame_switch(
            &mut h,
            &owners,
            vec![egui::Event::PointerMoved(to), semantic_button(to, egui::PointerButton::Primary, false, egui::Modifiers::NONE)],
            egui::Modifiers::NONE,
            after_begin.then_some(tab),
        );
        assert_eq!(h.app.session.doc.to_json(), document);
        assert_eq!(h.app.session.undo.len(), undo);
        assert!(h.app.tree.content.owner(ContentOwner::BROWSER).unwrap().feature_drags.is_empty());
        assert!(h.ctx.dragged_id().is_none());
    }
}

#[test]
fn document_switch_drops_shift_anchors_without_changing_the_incoming_document_or_undo() {
    for owner in [ContentOwner::BROWSER, ContentOwner::HISTORY] {
        let mut h = Harness::new();
        three_bodies(&mut h);
        let (tab, document, undo) = matching_semantic_tab(&mut h);
        let owners = [ContentOwner::BROWSER, ContentOwner::HISTORY];
        for _ in 0..3 {
            semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
        }
        let at = semantic_at(owner, "One");
        semantic_click(&mut h, &owners, at, egui::Modifiers::NONE);
        assert!(h.app.tree.content.owner(owner).unwrap().browser.anchor().is_some());
        semantic_frame_switch(&mut h, &owners, Vec::new(), egui::Modifiers::NONE, Some(tab));
        assert!(h.app.tree.content.owner(owner).unwrap().browser.anchor().is_none());
        let at = semantic_at(owner, "Two");
        semantic_click(&mut h, &owners, at, egui::Modifiers { shift: true, ..Default::default() });
        assert_eq!(h.app.session.selection, [Sel::Body { name: "Two".into() }], "A's One anchor cannot extend B's selection");
        assert_eq!(h.app.session.doc.to_json(), document);
        assert_eq!(h.app.session.undo.len(), undo);
    }
}

#[test]
fn switching_documents_finishes_eye_undo_group_in_the_outgoing_session_only() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let original = h.app.docs.active;
    let (tab, document, undo_b) = matching_semantic_tab(&mut h);
    let owners = [ContentOwner::BROWSER, ContentOwner::HISTORY];
    for _ in 0..3 {
        semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
    }
    let undo_a = h.app.session.undo.len();
    let one = semantic_control(ContentOwner::BROWSER, "eye:One");
    let two = semantic_control(ContentOwner::BROWSER, "eye:Two");
    semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(one)], egui::Modifiers::NONE);
    semantic_frame(&mut h, &owners, vec![semantic_button(one, egui::PointerButton::Primary, true, egui::Modifiers::NONE)], egui::Modifiers::NONE);
    for point in [one + vec2(0.0, 7.0), two] {
        semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(point)], egui::Modifiers::NONE);
    }
    assert!(body_hidden(&h, "One") && body_hidden(&h, "Two"));
    semantic_frame_switch(&mut h, &owners, Vec::new(), egui::Modifiers::NONE, Some(tab));
    let three = semantic_control(ContentOwner::BROWSER, "eye:Three");
    semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(three)], egui::Modifiers::NONE);
    semantic_frame(&mut h, &owners, vec![semantic_button(three, egui::PointerButton::Primary, false, egui::Modifiers::NONE)], egui::Modifiers::NONE);
    assert_eq!(h.app.session.doc.to_json(), document);
    assert_eq!(h.app.session.undo.len(), undo_b);
    assert!(!body_hidden(&h, "One") && !body_hidden(&h, "Two") && !body_hidden(&h, "Three"));
    crate::documents::switch(&mut h.app, original);
    assert_eq!(h.app.session.undo.len(), undo_a + 1, "only the outgoing session receives the merged drag undo group");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(!body_hidden(&h, "One") && !body_hidden(&h, "Two"));
}

#[test]
fn switching_semantic_documents_preserves_unrelated_payload_and_capture() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let (tab, _, _) = matching_semantic_tab(&mut h);
    let owners = [ContentOwner::BROWSER];
    for _ in 0..3 {
        semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
    }
    let from = semantic_at(ContentOwner::BROWSER, "One");
    semantic_drag_start(&mut h, &owners, from);
    let external = egui::Id::unique("external capture");
    egui::DragAndDrop::set_payload(&h.ctx, "external payload".to_string());
    h.ctx.set_dragged_id(external);
    crate::documents::switch(&mut h.app, tab);
    assert_eq!(egui::DragAndDrop::payload::<String>(&h.ctx).as_deref().map(String::as_str), Some("external payload"));
    assert_eq!(h.ctx.dragged_id(), Some(external));
}

#[test]
fn hidden_body_or_group_drag_source_cannot_drop_through_a_surviving_history_target() {
    for group_source in [false, true] {
        for keep_source in [false, true] {
            let mut h = Harness::new();
            three_bodies(&mut h);
            if group_source {
                h.app.run("browser.group", json!({"component":0,"folder":"bodies","name":"Source","items":["One"]})).unwrap();
            }
            let destination = made_group(&h.app.run("browser.group", json!({"component":0,"folder":"bodies","name":"Destination"})).unwrap());
            let owners = [ContentOwner::BROWSER, ContentOwner::HISTORY];
            for _ in 0..3 {
                semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
            }
            let from = semantic_at(ContentOwner::BROWSER, if group_source { "Source" } else { "One" });
            let to = semantic_at(ContentOwner::HISTORY, "Destination");
            let document = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            semantic_drag_start(&mut h, &owners, from);
            assert!(egui::DragAndDrop::has_payload_of_type::<Dragged>(&h.ctx));
            let presented = if keep_source { &owners[..] } else { &[ContentOwner::HISTORY][..] };
            semantic_frame(
                &mut h,
                presented,
                vec![egui::Event::PointerMoved(to), semantic_button(to, egui::PointerButton::Primary, false, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            if keep_source {
                assert_ne!(h.app.session.doc.to_json(), document, "cross-owner drops remain valid while both owners are presented");
                assert_eq!(h.app.session.undo.len(), undo + 1);
                if !group_source {
                    assert!(h.app.session.doc.browser_group(destination).unwrap().has_item("One"));
                }
            } else {
                assert_eq!(h.app.session.doc.to_json(), document);
                assert_eq!(h.app.session.undo.len(), undo);
            }
            assert!(!egui::DragAndDrop::has_payload_of_type::<Dragged>(&h.ctx));
            assert!(h.ctx.dragged_id().is_none());
        }
    }
}

#[test]
fn hidden_occurrence_source_cannot_reparent_or_reorder_through_a_surviving_adapter() {
    for reorder in [false, true] {
        for keep_source in [false, true] {
            let (mut h, _, occurrence) = crate::test_support::component_box();
            let destination = h.app.run("component.create", json!({"name":"Destination"})).unwrap()["occurrence"].as_u64().unwrap();
            h.app.run("component.activate", json!({"component":0})).unwrap();
            let adapter = ContentOwner(2);
            let owners = [ContentOwner::BROWSER, adapter];
            for _ in 0..3 {
                semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
            }
            // Move the later placement before the earlier one for a real reorder change.
            let (source, target) = if reorder { (destination, occurrence) } else { (occurrence, destination) };
            let from = semantic_occurrence_at(ContentOwner::BROWSER, source);
            let mut to = semantic_occurrence_at(adapter, target);
            if reorder {
                to.y -= crate::ui_kit::TREE_ROW_HEIGHT * 0.4;
            }
            let document = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            semantic_drag_start(&mut h, &owners, from);
            assert!(egui::DragAndDrop::has_payload_of_type::<Dragged>(&h.ctx));
            let presented = if keep_source { &owners[..] } else { std::slice::from_ref(&adapter) };
            semantic_frame(
                &mut h,
                presented,
                vec![egui::Event::PointerMoved(to), semantic_button(to, egui::PointerButton::Primary, false, egui::Modifiers::NONE)],
                egui::Modifiers::NONE,
            );
            if keep_source {
                assert_ne!(h.app.session.doc.to_json(), document);
                assert_eq!(h.app.session.undo.len(), undo + 1);
            } else {
                assert_eq!(h.app.session.doc.to_json(), document);
                assert_eq!(h.app.session.undo.len(), undo);
            }
            assert!(!egui::DragAndDrop::has_payload_of_type::<Dragged>(&h.ctx));
            assert!(h.ctx.dragged_id().is_none());
        }
    }
}

#[test]
fn session_switch_after_target_rows_render_discards_their_already_queued_drop() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    h.app.run("browser.group", json!({"component":0,"folder":"bodies","name":"Destination"})).unwrap();
    let (tab, document, undo) = matching_semantic_tab(&mut h);
    let owners = [ContentOwner::BROWSER, ContentOwner::HISTORY];
    for _ in 0..3 {
        semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
    }
    let from = semantic_at(ContentOwner::BROWSER, "One");
    let to = semantic_at(ContentOwner::HISTORY, "Destination");
    semantic_drag_start(&mut h, &owners, from);
    semantic_frame_transitions(
        &mut h,
        &owners,
        vec![egui::Event::PointerMoved(to), semantic_button(to, egui::PointerButton::Primary, false, egui::Modifiers::NONE)],
        egui::Modifiers::NONE,
        None,
        Some(tab),
    );
    assert_eq!(h.app.session.doc.to_json(), document);
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(semantic_content::output(ContentOwner::BROWSER).rows.is_empty());
    assert!(semantic_content::output(ContentOwner::HISTORY).rows.is_empty());
}

#[test]
fn semantic_entrypoints_reject_replaced_sessions_even_without_a_documents_hook() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    h.app.run("browser.group", json!({"component":0,"folder":"bodies","name":"Destination"})).unwrap();
    let incoming = solidcraft_engine::Session::new((*h.app.session.doc).clone());
    let document = incoming.doc.to_json();
    let undo = incoming.undo.len();
    let owners = [ContentOwner::BROWSER];
    for _ in 0..3 {
        semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
    }
    let from = semantic_at(ContentOwner::BROWSER, "One");
    semantic_click(&mut h, &owners, from, egui::Modifiers::NONE);
    let to = semantic_at(ContentOwner::BROWSER, "Destination");
    semantic_drag_start(&mut h, &owners, from);
    assert!(egui::DragAndDrop::has_payload_of_type::<Dragged>(&h.ctx));
    h.app.session.replace_design(incoming);
    semantic_frame(
        &mut h,
        &owners,
        vec![egui::Event::PointerMoved(to), semantic_button(to, egui::PointerButton::Primary, false, egui::Modifiers::NONE)],
        egui::Modifiers::NONE,
    );
    assert_eq!(h.app.session.doc.to_json(), document);
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(h.app.tree.content.owner(ContentOwner::BROWSER).unwrap().browser.anchor().is_none());
    assert!(!egui::DragAndDrop::has_payload_of_type::<Dragged>(&h.ctx));
    assert!(h.ctx.dragged_id().is_none());
}

fn reveal_browser_at_height(h: &mut Harness, height: f32) {
    let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), ..Default::default() };
    h.ctx
        .run_ui(raw, |ui| {
            semantic_content::begin(&mut h.app, ui.ctx());
            let mut content = ui.new_child(
                egui::UiBuilder::new().id_salt("reveal-document-test").max_rect(Rect::from_min_size(pos2(10.0, 10.0), vec2(400.0, height))),
            );
            semantic_content::show(&mut h.app, &mut content, ContentOwner::BROWSER, ContentRequest::Browser { shrink_height: false });
            semantic_content::finalize(&mut h.app, ui.ctx());
        })
        .textures_delta
        .clear();
}

fn assert_no_pending_reveals(h: &Harness) {
    assert!(h.app.tree.reveal.is_none());
    assert!(h.app.tree.reveal_source.is_none());
    assert!(h.app.tree.reveal_occurrence.is_none());
    assert!(h.app.tree.reveal_feature.is_none());
    assert!(h.app.tree.timeline_reveal.is_none());
    assert!(h.app.tree.view_pick.is_none());
}

fn queue_all_document_reveals(h: &mut Harness) -> u64 {
    let feature = h.app.session.model.state().body("Three").unwrap().feature;
    reveal_body(&mut h.app, "Three");
    reveal_feature(&mut h.app, feature, "Three");
    // Keep both independently pending presentations, with the body's real provenance from
    // reveal_body. Public request fields also remain supported for existing adapters.
    h.app.tree.reveal = Some("Three".into());
    request_timeline_reveal(&mut h.app, feature);
    h.app.tree.view_pick = Some(feature);
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    feature
}

#[test]
fn body_reveals_park_with_each_document_and_cannot_scroll_a_matching_incoming_browser() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let original = h.app.docs.active;
    let original_uid = h.app.session.uid;
    let (tab, _, _) = matching_semantic_tab(&mut h);
    crate::documents::switch(&mut h.app, tab);
    for _ in 0..3 {
        reveal_browser_at_height(&mut h, 120.0);
    }
    let root = h.app.session.doc.name.clone();
    let incoming_root = semantic_at(ContentOwner::BROWSER, &root);
    assert!(!drawn_rows().iter().any(|(label, ..)| label == "Three"), "the target starts outside the scroll viewport");
    crate::documents::switch(&mut h.app, original);
    reveal_body(&mut h.app, "Three");
    h.app.ui.show_browser = false;
    h.app.tree.view_pick = Some(h.app.session.doc.features[2].id);
    semantic_frame_transitions(&mut h, &[ContentOwner::HISTORY], Vec::new(), egui::Modifiers::NONE, None, Some(tab));
    assert_no_pending_reveals(&h);
    for _ in 0..8 {
        reveal_browser_at_height(&mut h, 120.0);
    }
    assert_eq!(semantic_at(ContentOwner::BROWSER, &root), incoming_root, "B must not scroll in response to A's same-named body");
    reveal_body(&mut h.app, "Two");
    h.app.ui.show_browser = false;
    semantic_frame(&mut h, &[], Vec::new(), egui::Modifiers::NONE);
    assert_eq!(h.app.tree.reveal.as_deref(), Some("Two"));
    crate::documents::switch(&mut h.app, original);
    assert_eq!(h.app.tree.reveal.as_deref(), Some("Three"));
    assert_eq!(h.app.tree.reveal_source.as_ref().unwrap().session, original_uid);
    assert!(h.app.tree.view_pick.is_none());
    for _ in 0..30 {
        reveal_browser_at_height(&mut h, 120.0);
    }
    assert!(h.app.tree.reveal.is_none(), "A acknowledges its restored target only after scrolling presents it");
    crate::documents::switch(&mut h.app, tab);
    assert_eq!(h.app.tree.reveal.as_deref(), Some("Two"), "B's independent request survives A's acknowledgment");
    for _ in 0..30 {
        reveal_browser_at_height(&mut h, 120.0);
    }
    assert!(h.app.tree.reveal.is_none());
}

#[test]
fn native_feature_reveals_restore_only_in_their_document_even_when_feature_ids_match() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let original = h.app.docs.active;
    let target_a = h.app.session.doc.features[2].id;
    let target_b = h.app.session.doc.features[0].id;
    let (tab, _, _) = matching_semantic_tab(&mut h);
    reveal_feature(&mut h.app, target_a, "Three");
    h.app.ui.show_browser = false;
    semantic_frame(&mut h, &[], Vec::new(), egui::Modifiers::NONE);
    semantic_frame_switch(&mut h, &[ContentOwner::BROWSER], Vec::new(), egui::Modifiers::NONE, Some(tab));
    assert_no_pending_reveals(&h);
    assert!(h.app.session.doc.feature(target_a).is_some(), "matching numeric IDs do exist in B");
    reveal_feature(&mut h.app, target_b, "One");
    h.app.ui.show_browser = false;
    crate::documents::switch(&mut h.app, original);
    assert_eq!(h.app.tree.reveal_feature.as_ref().map(|target| target.id), Some(target_a));
    for _ in 0..4 {
        semantic_frame(&mut h, &[ContentOwner::BROWSER], Vec::new(), egui::Modifiers::NONE);
    }
    assert!(h.app.tree.reveal_feature.is_none());
    crate::documents::switch(&mut h.app, tab);
    assert_eq!(h.app.tree.reveal_feature.as_ref().map(|target| target.id), Some(target_b));
    for _ in 0..4 {
        semantic_frame(&mut h, &[ContentOwner::BROWSER], Vec::new(), egui::Modifiers::NONE);
    }
    assert!(h.app.tree.reveal_feature.is_none());
}

#[test]
fn timeline_reveals_remain_per_document_in_bottom_vertical_and_combined_history() {
    for (left, combined) in [(false, false), (true, false), (false, true)] {
        let mut h = Harness::new();
        three_bodies(&mut h);
        let original = h.app.docs.active;
        let target_a = h.app.session.doc.features[2].id;
        let target_b = h.app.session.doc.features[0].id;
        let (tab, _, _) = matching_semantic_tab(&mut h);
        h.app.preferences.timeline_left = left;
        h.app.preferences.history_in_browser = combined;
        if combined {
            reveal_in_history(&mut h.app, target_a);
        }
        request_timeline_reveal(&mut h.app, target_a);
        h.app.tree.view_pick = Some(target_a);
        h.app.ui.show_timeline = false;
        h.app.ui.show_browser = false;
        h.frames(2);
        semantic_frame_switch(&mut h, &[], Vec::new(), egui::Modifiers::NONE, Some(tab));
        assert_no_pending_reveals(&h);
        h.app.ui.show_timeline = true;
        h.app.ui.show_browser = combined;
        h.frames(4);
        assert!(h.app.tree.timeline_reveal.is_none());
        request_timeline_reveal(&mut h.app, target_b);
        h.app.ui.show_timeline = false;
        h.app.ui.show_browser = false;
        h.frames(2);
        semantic_frame_switch(&mut h, &[], Vec::new(), egui::Modifiers::NONE, Some(original));
        assert_eq!(h.app.tree.timeline_reveal, Some(target_a));
        assert!(h.app.tree.view_pick.is_none());
        if combined {
            assert_eq!(h.app.tree.reveal_feature.as_ref().map(|target| target.id), Some(target_a));
        }
        h.app.ui.show_timeline = true;
        h.app.ui.show_browser = combined;
        h.frames(8);
        assert!(h.app.tree.timeline_reveal.is_none(), "left={left}, combined={combined}: A acknowledges its own request");
        assert!(h.app.tree.reveal_feature.is_none());
        crate::documents::switch(&mut h.app, tab);
        assert_eq!(h.app.tree.timeline_reveal, Some(target_b));
        h.frames(8);
        assert!(h.app.tree.timeline_reveal.is_none(), "B acknowledges its independent request");
    }
}

#[test]
fn closing_a_document_destroys_its_parked_reveals_and_clears_stale_view_pick() {
    for active in [false, true] {
        let mut h = Harness::new();
        three_bodies(&mut h);
        let original = h.app.docs.active;
        let (tab, _, _) = matching_semantic_tab(&mut h);
        queue_all_document_reveals(&mut h);
        if !active {
            crate::documents::switch(&mut h.app, tab);
        }
        crate::documents::close(&mut h.app, original, true);
        assert_eq!(h.app.docs.count(), 1);
        assert_no_pending_reveals(&h);
        let replacement = solidcraft_engine::Session::new((*h.app.session.doc).clone());
        crate::documents::open_tab(&mut h.app, replacement).unwrap();
        assert_no_pending_reveals(&h);
        for _ in 0..3 {
            semantic_frame(&mut h, &[ContentOwner::BROWSER], Vec::new(), egui::Modifiers::NONE);
        }
        assert_no_pending_reveals(&h);
    }
}

#[test]
fn last_close_blank_adoption_and_direct_replacement_discard_outgoing_reveal_requests() {
    for replacement in ["last-close", "blank-adopt", "direct"] {
        let mut h = Harness::new();
        three_bodies(&mut h);
        let incoming = solidcraft_engine::Session::new((*h.app.session.doc).clone());
        queue_all_document_reveals(&mut h);
        match replacement {
            "last-close" => {
                let original = h.app.docs.active;
                crate::documents::close(&mut h.app, original, true);
                assert_no_pending_reveals(&h);
                crate::documents::adopt(&mut h.app, incoming);
                assert_no_pending_reveals(&h);
            }
            "blank-adopt" => {
                h.app.session.replace_design(solidcraft_engine::Session::default());
                crate::documents::adopt(&mut h.app, incoming);
                assert_no_pending_reveals(&h);
            }
            _ => h.app.session.replace_design(incoming),
        }
        for _ in 0..3 {
            semantic_frame(&mut h, &[ContentOwner::BROWSER], Vec::new(), egui::Modifiers::NONE);
        }
        assert_no_pending_reveals(&h);
        assert!(h.app.session.model.state().body("Three").is_some(), "the incoming target still exists; matching names cannot preserve A's request");
    }
}

#[test]
fn unpresented_app_requests_have_provenance_before_a_direct_session_replacement() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let document = (*h.app.session.doc).clone();
    *h.app = crate::SolveApp::new(solidcraft_engine::Session::new(document.clone()), crate::Services::default());
    // Existing callers can set the public request fields before the first UI frame.
    h.app.tree.reveal = Some("Three".into());
    h.app.tree.timeline_reveal = Some(document.features[2].id);
    h.app.tree.view_pick = Some(document.features[2].id);
    h.app.session.replace_design(solidcraft_engine::Session::new(document));
    semantic_frame(&mut h, &[ContentOwner::HISTORY], Vec::new(), egui::Modifiers::NONE);
    assert_no_pending_reveals(&h);
}

#[test]
fn parked_reveals_are_pruned_against_their_own_document_when_the_target_is_removed() {
    let mut h = Harness::new();
    three_bodies(&mut h);
    let original = h.app.docs.active;
    let owner = h.app.session.uid;
    let (tab, _, _) = matching_semantic_tab(&mut h);
    let feature = queue_all_document_reveals(&mut h);
    crate::documents::switch(&mut h.app, tab);
    let parked = h.app.docs.background_mut().find(|slot| slot.session.uid == owner).unwrap();
    parked.session.execute("selection.delete", &json!({"items":[Sel::Feature { id: feature }]})).unwrap();
    assert_no_pending_reveals(&h);
    assert!(h.app.session.doc.feature(feature).is_some(), "B retains the matching feature");
    crate::documents::switch(&mut h.app, original);
    assert_eq!(h.app.tree.timeline_reveal, Some(feature), "the request returns to A before ordinary target pruning");
    semantic_frame(&mut h, &[], Vec::new(), egui::Modifiers::NONE);
    assert_no_pending_reveals(&h);
}

/// #7533: the first click of a double-click that comes a little after a click on the same name
/// does not rename it; the double-click edits the feature, and a rename waits out the
/// double-click delay.
#[test]
fn a_double_click_after_a_slow_click_edits_instead_of_renaming() {
    let mut h = Harness::new();
    let feature = h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"One"})).unwrap()["feature"].as_u64().unwrap();
    h.app.tree.expanded.insert("c0/features".into());
    h.settle();
    let row = json!({"handle": format!("row:browser-feature:c0:{feature}")});
    h.step(&json!({"click": row})).unwrap();
    h.frames(30);
    h.step(&json!({"click": row})).unwrap();
    assert!(h.app.menu.rename.is_none(), "the rename waits out the double-click delay");
    h.step(&json!({"click": row, "double": true})).unwrap();
    h.frames(30);
    assert!(h.app.menu.rename.is_none(), "a double-click drops the held rename");
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some_and(|(id, _)| id == feature)), "the double-click edits the feature");
    crate::dialogs::cancel(&mut h.app);
    h.frames(40);
    // A double-click a while after an earlier double-click edits again.
    h.step(&json!({"click": row, "double": true})).unwrap();
    h.frames(2);
    assert!(h.app.menu.rename.is_none());
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some_and(|(id, _)| id == feature)), "the second double-click edits too");
}

/// #16677: a component's row is marked with the colour the component was given, and with Component
/// Colors on every component's row carries the colour the 3D view tints its bodies with.
#[test]
fn component_rows_carry_the_identification_colour() {
    let (mut h, component, _) = crate::test_support::component_box();
    h.settle();
    let bar = |h: &Harness| component_colour_bar(&h.app, component);
    // Automatic Component Color, the way back from a colour of its own, waits until there is one.
    let automatic_offered = |h: &Harness| {
        crate::context_menu::items(&h.app, &Target::Component { id: component })
            .iter()
            .flat_map(|item| item.children.iter())
            .find(|item| item.id == "component.set_color")
            .map(|item| item.enabled)
    };
    assert_eq!(automatic_offered(&h), Some(false), "nothing to put back yet");
    assert_eq!(bar(&h), None, "a component left on its automatic colour keeps the tree plain");
    assert_eq!(component_colour_bar(&h.app, 0), None, "the design row is no component");
    h.app.run("component.set_color", json!({"component": component, "color": [12, 34, 56]})).unwrap();
    assert_eq!(bar(&h), Some(Color32::from_rgb(12, 34, 56)), "its own colour marks the row");
    assert_eq!(automatic_offered(&h), Some(true), "and now it can be put back");
    h.app.run("component.set_color", json!({"component": component})).unwrap();
    assert_eq!(bar(&h), None, "the automatic colour again, so the row is plain again");
    h.app.run("inspect.colored_components", json!({"enabled": true})).unwrap();
    let [r, g, b] = h.app.session.doc.component_identification_color(component);
    assert_eq!(bar(&h), Some(Color32::from_rgb(r, g, b)), "Component Colors marks every component");
    assert_eq!(component_colour_bar(&h.app, 0), None, "still not the design row");
    // Colour-tab descendants reuse the component's active identification colour (#27671).
    h.app.preferences.browser_color_tabs = true;
    let mut cache = cache::Cache::default();
    cache.prepare(&h.app);
    assert_eq!(component_tab_color(&h.app, &cache, component), Some(Color32::from_rgb(r, g, b)), "descendant colour tab matches Component Colors");
    h.app.preferences.browser_color_tabs = false;
    h.app.run("inspect.colored_components", json!({"enabled": false})).unwrap();
    assert_eq!(bar(&h), None);
    // A colour of its own marks the row whatever the switch says, so the mark follows the colour.
    h.app.run("component.set_color", json!({"component": component, "color": [12, 34, 56]})).unwrap();
    h.app.run("inspect.colored_components", json!({"enabled": true})).unwrap();
    assert_eq!(bar(&h), Some(Color32::from_rgb(12, 34, 56)), "its own colour wins over the automatic one");
    h.app.run("inspect.colored_components", json!({"enabled": false})).unwrap();
    assert_eq!(bar(&h), Some(Color32::from_rgb(12, 34, 56)), "and stays when the switch goes off");
    // The tree draws with the colour in place: the component's row is still there.
    h.settle();
    let rows = drawn_rows();
    assert!(rows.iter().any(|(label, ..)| label.contains("Block")), "the component's row is drawn: {rows:?}");
}

/// A component's body placed twice appears as two Browser rows.
#[test]
fn the_browser_lists_one_body_per_placement() {
    let (mut h, _, _) = crate::test_support::component_box();
    h.app.preferences.browser_components_open = true;
    h.settle();
    h.app.run("occurrence.copy", json!({"component": "Block", "translate": [0, 40, 0]})).unwrap();
    h.settle();
    assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 2);
    // One body row under each placement's row, both labelled with the body's own name.
    let rows = drawn_rows();
    let body_rows = rows.iter().filter(|(label, ..)| label == "Body1").count();
    assert_eq!(body_rows, 2, "a body row per placement: {rows:?}");
}

/// A body dropped on the row of a component placed twice, or on that placement's Bodies folder,
/// moves into the component, placed by that placement, so it stays where it is in the world: the
/// move refuses a component placed more than once unless the drop names the placement.
#[test]
fn a_body_dropped_on_a_placements_row_moves_into_its_component() {
    for on_folder in [false, true] {
        let (mut h, component, _) = crate::test_support::component_box();
        h.app.preferences.browser_components_open = true;
        if on_folder {
            h.app.preferences.browser_bodies_folders = crate::prefs::BodiesFolders::Always;
        }
        let second = h.app.run("occurrence.copy", json!({"component": "Block", "translate": [0, 40, 0]})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,0,40],"operation":"new_body","body_name":"Loose"})).unwrap();
        h.settle();
        let centre = |h: &mut Harness, body: &str| {
            h.app.session.selection = vec![Sel::Body { name: body.into() }];
            let c = crate::viewport::selection_bounds(&h.app).unwrap().center();
            h.app.session.selection.clear();
            [c.x, c.y, c.z]
        };
        let before = centre(&mut h, "Loose");
        let owners = [ContentOwner::BROWSER];
        for _ in 0..3 {
            semantic_frame(&mut h, &owners, Vec::new(), egui::Modifiers::NONE);
        }
        let row = semantic_occurrence_at(ContentOwner::BROWSER, second);
        let to = if on_folder {
            let rows = semantic_content::output(ContentOwner::BROWSER).rows;
            rows.iter().find(|(name, rect, ..)| name == "Bodies" && rect.min.y > row.y).map(|(_, rect, ..)| rect.center()).unwrap()
        } else {
            row
        };
        let from = semantic_at(ContentOwner::BROWSER, "Loose");
        semantic_drag_start(&mut h, &owners, from);
        semantic_frame(&mut h, &owners, vec![egui::Event::PointerMoved(to)], egui::Modifiers::NONE);
        semantic_frame(&mut h, &owners, vec![semantic_button(to, egui::PointerButton::Primary, false, egui::Modifiers::NONE)], egui::Modifiers::NONE);
        let state = h.app.session.model.state();
        let moved = state.bodies.iter().find(|b| b.name == "Loose").map(|b| h.app.session.doc.model_body_component(b));
        assert_eq!(moved, Some(component), "dropped on the Bodies folder: {on_folder}");
        let placed = h.app.session.occurrence_bodies(&[second], false).unwrap();
        let kept = placed.iter().any(|body| centre(&mut h, body).iter().zip(before).all(|(a, b)| (a - b).abs() < 1e-6));
        assert!(kept, "seen through the placement it was dropped on, the body is where it was: {placed:?}");
    }
}

/// Frames until the link badges' answer is back.
fn link_answer(h: &mut Harness) {
    h.frames(1);
    for _ in 0..2000 {
        if !h.app.tree.links.busy() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.frames(1);
    }
    h.frames(1);
    assert!(!h.app.tree.links.busy(), "the answer never came");
}

#[test]
fn browser_context_menu_update_links_uses_scoped_worker() {
    let mut h = Harness::new();
    let part = h.dir.join("worker-part.solidcraft");
    let mut source = solidcraft_engine::Session::default();
    source.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    source.execute("file.save", &json!({"path": part})).unwrap();
    let component = h.app.run("component.insert_design", json!({"path": part})).unwrap()["component"].as_u64().unwrap();
    link_answer(&mut h);
    source.execute("component.create", &json!({"name": "Changed part"})).unwrap();
    source.execute("file.save", &json!({"path": part})).unwrap();
    h.app.synthetic.push(egui::Event::WindowFocused(true));
    link_answer(&mut h);
    fn update(items: &[crate::ui_kit::Item]) -> Option<&crate::ui_kit::Item> {
        items.iter().find_map(|item| if item.label == "Update Links" { Some(item) } else { update(&item.children) })
    }
    let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Component { id: component });
    let item = update(&items).expect("changed link offers Update Links");
    let before = h.app.session.doc.clone();
    crate::context_menu::run_item(&mut h.app, item, egui::Pos2::ZERO);
    assert!(h.app.file_load.busy(), "the row must start a worker");
    let request = h.app.file_load.current_request().expect("Update Links request");
    assert_eq!(request.kind, crate::file_load::Kind::UpdateLinks);
    assert_eq!(request.options.get("components"), Some(&json!([component])));
    assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc), "no synchronous update");
    h.app.file_load.cancel();
}

#[test]
fn browser_link_update_from_changed_row() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let part = h.dir.join("part.solidcraft");
    let mut source = solidcraft_engine::Session::default();
    source.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    source.execute("file.save", &json!({"path": part})).unwrap();
    let component = h.app.run("component.insert_design", json!({"path": part})).unwrap()["component"].as_u64().unwrap();
    link_answer(&mut h);
    let target = crate::context_menu::Target::Component { id: component };
    fn update(items: &[crate::ui_kit::Item]) -> Option<&crate::ui_kit::Item> {
        items.iter().find_map(|item| if item.id == "component.update_links" { Some(item) } else { update(&item.children) })
    }
    assert!(update(&crate::context_menu::items(&h.app, &target)).is_none_or(|item| !item.enabled));
    source.execute("component.create", &json!({"name": "New part"})).unwrap();
    source.execute("file.save", &json!({"path": part})).unwrap();
    h.app.synthetic.push(egui::Event::WindowFocused(true));
    link_answer(&mut h);
    assert_eq!(h.app.tree.links.get(component).unwrap().state, LinkState::Changed);
    h.settle();
    let name = h.app.session.doc.occurrence_of(component).unwrap().name.clone();
    h.step(&json!({"click":{"handle":format!("row:{name}")},"button":"right"})).unwrap();
    let items = crate::context_menu::items(&h.app, &h.app.menu.target);
    let item = update(&items).expect("changed link offers Update link");
    assert!(item.enabled);
    let reply = h.call("ui.menuPick", json!({"item":"Update Links"}));
    assert_eq!(reply["ok"], true, "{reply}");
    let began = std::time::Instant::now();
    while !h.app.file_load.idle() {
        assert!(began.elapsed() < std::time::Duration::from_secs(120), "Update Links went on");
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    link_answer(&mut h);
    assert_eq!(h.app.tree.links.get(component).unwrap().state, LinkState::Linked);
    assert!(update(&crate::context_menu::items(&h.app, &target)).is_none_or(|item| !item.enabled));
}

/// #14024: a linked component's row says which file it comes from and how that file is, asked
/// beside the window: once for a design, and again when the window comes back to the front.
#[test]
fn a_linked_components_row_shows_the_state_of_its_file() {
    fn back_to_the_front(h: &mut Harness) {
        h.app.synthetic.push(egui::Event::WindowFocused(true));
        link_answer(h);
    }
    let mut h = Harness::new();
    h.frames(2);
    assert!(!h.app.tree.links.busy(), "nothing is asked without a link");
    let part = h.dir.join("part.solidcraft");
    let mut source = solidcraft_engine::Session::default();
    source.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    source.execute("file.save", &json!({"path": part})).unwrap();
    let component = h.app.run("component.insert_design", json!({"path": part})).unwrap()["component"].as_u64().unwrap();
    // The frame asks, whichever layout paints the Browser, or none.
    let ctx = h.ctx.clone();
    ctx.run_ui(egui::RawInput::default(), |ui| h.app.logic(ui.ctx())).drop_without_applying_deltas();
    assert!(h.app.tree.links.busy(), "asked without painting the Browser");
    link_answer(&mut h);

    let link = h.app.tree.links.get(component).expect("the link's badge").clone();
    assert_eq!((link.state, link.note), (LinkState::Linked, None));
    assert!(link.tooltip().contains("part.solidcraft"), "{}", link.tooltip());
    assert_eq!(link.icon_badge().glyph, "link");
    h.frames(5);
    assert!(!h.app.tree.links.busy(), "the files are not read again every frame");

    source.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
    source.execute("file.save", &json!({"path": part})).unwrap();
    h.frames(2);
    assert_eq!(h.app.tree.links.get(component).unwrap().note, None, "not looked at until the window returns");
    back_to_the_front(&mut h);
    let changed = h.app.tree.links.get(component).unwrap();
    assert_eq!((changed.state, changed.note), (LinkState::Changed, Some("ui.link_changed")));

    std::fs::remove_file(&part).unwrap();
    back_to_the_front(&mut h);
    let missing = h.app.tree.links.get(component).unwrap();
    assert_eq!((missing.state, missing.note), (LinkState::Missing, Some("ui.link_missing")));
    assert_eq!(missing.icon_badge().glyph, "link_broken", "a file that is not there breaks the chain");

    // A file that was not looked at may be fine: an outlined badge, and the note says why.
    let not_allowed = json!({"component": 7, "file": "//server/share/a.solidcraft", "found": null, "host": "server", "reason": "not allowed"});
    let (id, network) = crate::browser_links::badge_of(&not_allowed).unwrap();
    assert_eq!((id, network.state, network.note), (7, LinkState::Unchecked, Some("ui.link_not_checked_network")));
    let device = json!({"component": 8, "file": "CON", "found": null, "reason": "names a device, not a file"});
    let (_, device) = crate::browser_links::badge_of(&device).unwrap();
    assert_eq!((device.state, device.note), (LinkState::Unchecked, Some("ui.link_not_checked")));
    assert!(device.icon_badge().outlined, "an unchecked state says nothing, so it is only outlined");

    h.app.run("component.break_link", json!({"component": component})).unwrap();
    h.frames(2);
    assert!(h.app.tree.links.get(component).is_none(), "a design with no links shows no badge");
}

/// A KiCad board's link, which names no importer plugin, gets the same badges as any other: the
/// badge is only looked at again when the window returns to the front, like every link's.
#[test]
fn a_changed_kicad_boards_link_gets_the_changed_badge() {
    let mut h = Harness::new();
    h.frames(2);
    let board = h.dir.join("board.kicad_pcb");
    let write = |width: &str| {
        std::fs::write(&board, format!("(kicad_pcb (general (thickness 1.6)) (gr_rect (start 0 0) (end {width} 10) (layer \"Edge.Cuts\")))"))
            .unwrap();
    };
    write("20");
    let component = h.app.run("doc.open", json!({"path": board})).unwrap()["component"].as_u64().unwrap();
    let ctx = h.ctx.clone();
    ctx.run_ui(egui::RawInput::default(), |ui| h.app.logic(ui.ctx())).drop_without_applying_deltas();
    link_answer(&mut h);
    let badge = h.app.tree.links.get(component).expect("the board's badge");
    assert_eq!((badge.state, badge.note), (LinkState::Linked, None));

    write("30.5");
    h.frames(2);
    assert_eq!(h.app.tree.links.get(component).unwrap().note, None, "not looked at until the window returns");
    h.app.synthetic.push(egui::Event::WindowFocused(true));
    link_answer(&mut h);
    let changed = h.app.tree.links.get(component).unwrap();
    assert_eq!((changed.state, changed.note), (LinkState::Changed, Some("ui.link_changed")));
}

/// A design opened from its file reads its link next to that file, and asks once.
#[test]
fn a_saved_designs_linked_component_shows_its_badge() {
    let mut h = Harness::new();
    let part = h.dir.join("part.solidcraft");
    let mut source = solidcraft_engine::Session::default();
    source.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
    source.execute("file.save", &json!({"path": part})).unwrap();
    let component = h.app.run("component.insert_design", json!({"path": part})).unwrap()["component"].as_u64().unwrap();
    let host = h.dir.join("host.solidcraft");
    h.app.run("file.save", json!({"path": host})).unwrap();
    h.app.run("doc.open", json!({"path": host})).unwrap();
    assert_eq!(h.app.session.design().links[&component].path, "part.solidcraft", "the file keeps the link relative");

    link_answer(&mut h);
    let link = h.app.tree.links.get(component).expect("the link's badge");
    assert_eq!((link.state, link.note), (LinkState::Linked, None));
    h.frames(5);
    assert!(!h.app.tree.links.busy(), "one answer, no asking again every frame");
}

/// The option is a ticked or unticked row in the View section of the Browser panel's ⋯ menu,
/// and a click on the row turns the saved setting over.
#[test]
fn the_hide_folder_options_are_rows_of_the_browser_menu() {
    let mut h = Harness::new();
    assert!(!h.app.preferences.browser_hide_sketches_folder, "off by default");
    assert!(
        crate::browser::menu_toggles(&h.app).contains(&("hide-sketches-folder", "prefs.browser_hide_sketches_folder", false)),
        "a row of the menu, unticked"
    );
    crate::browser::menu_action(&mut h.app, "hide-sketches-folder").unwrap();
    assert!(h.app.preferences.browser_hide_sketches_folder, "a click turns it on");
    assert!(crate::browser::menu_toggles(&h.app).contains(&("hide-sketches-folder", "prefs.browser_hide_sketches_folder", true)), "ticked");
    crate::browser::menu_action(&mut h.app, "hide-sketches-folder").unwrap();
    assert!(!h.app.preferences.browser_hide_sketches_folder, "a second click turns it off");
    assert!(!h.app.preferences.browser_hide_construction_folder, "off by default");
    assert!(
        crate::browser::menu_toggles(&h.app).contains(&("hide-construction-folder", "prefs.browser_hide_construction_folder", false)),
        "a row of the menu, unticked"
    );
    crate::browser::menu_action(&mut h.app, "hide-construction-folder").unwrap();
    assert!(h.app.preferences.browser_hide_construction_folder, "a click turns it on");
    assert!(crate::browser::menu_toggles(&h.app).contains(&("hide-construction-folder", "prefs.browser_hide_construction_folder", true)), "ticked");
    crate::browser::menu_action(&mut h.app, "hide-construction-folder").unwrap();
    assert!(!h.app.preferences.browser_hide_construction_folder, "a second click turns it off");
    assert!(!h.app.preferences.browser_hide_features_folder, "off by default");
    assert!(
        crate::browser::menu_toggles(&h.app).contains(&("hide-features-folder", "prefs.browser_hide_features_folder", false)),
        "a row of the menu, unticked"
    );
    crate::browser::menu_action(&mut h.app, "hide-features-folder").unwrap();
    assert!(h.app.preferences.browser_hide_features_folder, "a click turns it on");
    assert!(crate::browser::menu_toggles(&h.app).contains(&("hide-features-folder", "prefs.browser_hide_features_folder", true)), "ticked");
    crate::browser::menu_action(&mut h.app, "hide-features-folder").unwrap();
    assert!(!h.app.preferences.browser_hide_features_folder, "a second click turns it off");
}

/// "Hide the Features folder": the History panel lists the features, so the Browser leaves its
/// Features folder out, except while searching.
#[test]
fn the_features_folder_hides_when_the_preference_is_on() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap();
    h.settle();
    assert!(handle_at("row:Features").is_some(), "off by default: the folder is there");
    h.app.preferences.browser_hide_features_folder = true;
    h.settle();
    assert!(handle_at("row:Features").is_none(), "on: no Features folder");
    assert!(handle_at("row:Bodies").is_some() || handle_at("row:Origin").is_some(), "the rest of the tree still draws");
    h.app.tree.search.show();
    h.app.tree.search.text = "Box".to_string();
    h.frames(2);
    assert!(handle_at("row:Features").is_some(), "a search still finds features in their folder");
}

/// With the Features folder hidden, Find in Browser on a feature goes to its row in the History
/// panel instead of waiting for a folder that is not drawn, with the History at the side or below.
#[test]
fn a_hidden_features_folder_sends_find_to_the_history_panel() {
    let mut h = Harness::new();
    let made = h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap()["feature"].as_u64().unwrap();
    h.app.preferences.browser_hide_features_folder = true;
    for dock in ["left", "bottom"] {
        h.app.run("view.history_layout", json!({ "dock": dock })).unwrap();
        h.settle();
        crate::browser::reveal_feature(&mut h.app, made, "Plate");
        assert!(h.app.tree.reveal_feature.is_none(), "{dock}: no request left waiting for the hidden folder");
        assert!(!h.app.tree.expanded.contains("c0/features"), "{dock}: the hidden folder is not opened");
        assert!(h.app.ui.show_timeline, "{dock}: the History panel is shown");
        h.frames(8);
        assert!(h.app.tree.timeline_reveal.is_none(), "{dock}: the feature's History row was reached");
    }
}

/// "Hide the Sketches folder": the History lists the sketches, so the Browser leaves its Sketches
/// folder out, except while searching.
#[test]
fn the_sketches_folder_hides_when_the_preference_is_on() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY", "name":"Outline"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.settle();
    assert!(handle_at("row:Sketches").is_some(), "off by default: the folder is there");
    h.app.preferences.browser_hide_sketches_folder = true;
    h.settle();
    assert!(handle_at("row:Sketches").is_none(), "on: no Sketches folder");
    assert!(handle_at("row:Bodies").is_some() || handle_at("row:Origin").is_some(), "the rest of the tree still draws");
    h.app.tree.search.show();
    h.app.tree.search.text = "Outline".to_string();
    h.frames(2);
    assert!(handle_at("row:Sketches").is_some(), "a search still finds sketches in their folder");
}

/// "Hide the Construction folder": the History lists the construction planes, axes and points, so
/// the Browser leaves its Construction folder out, except while searching.
#[test]
fn the_construction_folder_hides_when_the_preference_is_on() {
    let mut h = Harness::new();
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":20,"name":"Lid plane"})).unwrap();
    h.settle();
    assert!(handle_at("row:Construction").is_some(), "off by default: the folder is there");
    h.app.preferences.browser_hide_construction_folder = true;
    h.settle();
    assert!(handle_at("row:Construction").is_none(), "on: no Construction folder");
    h.app.tree.search.show();
    h.app.tree.search.text = "Lid plane".to_string();
    h.frames(2);
    assert!(handle_at("row:Construction").is_some(), "a search still finds the plane in its folder");
}

/// With the Construction folder hidden, Find in Browser on a plane goes to its History row instead
/// of waiting for a folder that is not drawn, with the History in the Browser or in its own panel;
/// and a Construction folder hidden by its own eye stays listed, so that eye can show its planes again.
#[test]
fn a_hidden_construction_folder_leaves_find_and_its_eye_working() {
    let mut h = Harness::new();
    let plane = h.app.run("construct.plane.offset", json!({"base":"XY","offset":20,"name":"Lid plane"})).unwrap()["feature"].as_u64().unwrap();
    h.app.preferences.browser_hide_construction_folder = true;
    for dock in ["left", "browser"] {
        h.app.run("view.history_layout", json!({ "dock": dock })).unwrap();
        h.settle();
        reveal_construction(&mut h.app, plane);
        assert!(h.app.tree.reveal_construction.is_none(), "{dock}: no request left waiting for the hidden folder");
        h.frames(8);
        assert!(h.app.tree.reveal_feature.is_none(), "{dock}: the plane's History row in the Browser was reached");
        assert!(h.app.tree.timeline_reveal.is_none(), "{dock}: the plane's History row was reached");
    }

    h.app.run("browser.visibility", json!({"tree_folders": ["c0/construction"], "visible": false})).unwrap();
    h.settle();
    assert!(handle_at("row:Construction").is_some(), "hidden by its eye, the folder stays listed");
    h.app.run("browser.visibility", json!({"tree_folders": ["c0/construction"], "visible": true})).unwrap();
    h.settle();
    assert!(handle_at("row:Construction").is_none(), "shown again, the option hides it");
}

/// The option is a ticked or unticked row in the View section of the Browser panel's ⋯ menu,
/// and a click on the row turns the saved setting over.
#[test]
fn the_fold_option_is_a_row_of_the_browser_menu() {
    let mut h = Harness::new();
    assert!(!h.app.preferences.browser_fold_other_components, "off by default");
    assert!(
        crate::browser::menu_toggles(&h.app).contains(&("fold-other-components", "prefs.browser_fold_other_components", false)),
        "a row of the menu, unticked"
    );
    crate::browser::menu_action(&mut h.app, "fold-other-components").unwrap();
    assert!(h.app.preferences.browser_fold_other_components, "a click turns it on");
    assert!(crate::browser::menu_toggles(&h.app).contains(&("fold-other-components", "prefs.browser_fold_other_components", true)), "ticked");
    crate::browser::menu_action(&mut h.app, "fold-other-components").unwrap();
    assert!(!h.app.preferences.browser_fold_other_components, "a second click turns it off");
}

/// "Fold other components on activate": activating one component folds every other placement's
/// row and opens the active one's; off, activating leaves the rows as they are.
#[test]
fn activating_a_component_folds_the_others_when_the_preference_is_on() {
    let mut h = Harness::new();
    let made = |h: &mut Harness, name: &str, x: f64| {
        let reply = h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"body_name":name})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        (reply["component"].as_u64().unwrap(), reply["occurrence"].as_u64().unwrap())
    };
    let (a, a_at) = made(&mut h, "A", 0.0);
    let (b, b_at) = made(&mut h, "B", 20.0);
    let (a_key, b_key) = (occurrence_key(&[a_at]), occurrence_key(&[b_at]));
    let open_both = |h: &mut Harness| {
        h.app.tree.open_row(&a_key);
        h.app.tree.open_row(&b_key);
        h.settle();
        assert!(fold_open(&h.app, &a_key, true) && fold_open(&h.app, &b_key, true));
    };
    open_both(&mut h);
    h.app.run("component.activate", json!({"component":a})).unwrap();
    h.settle();
    assert!(fold_open(&h.app, &a_key, true) && fold_open(&h.app, &b_key, true), "off by default: the rows stay as they were");

    h.app.preferences.browser_fold_other_components = true;
    h.app.run("component.activate", json!({"component":b})).unwrap();
    h.settle();
    assert!(!fold_open(&h.app, &a_key, true), "the component left folds");
    assert!(fold_open(&h.app, &b_key, true), "the active one stays open");
    h.app.run("component.activate", json!({"component":a})).unwrap();
    h.settle();
    assert!(fold_open(&h.app, &a_key, true) && !fold_open(&h.app, &b_key, true), "activating opens the one made active");
    // The design itself active: every placement folds.
    open_both(&mut h);
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.settle();
    assert!(!fold_open(&h.app, &a_key, true) && !fold_open(&h.app, &b_key, true));
    // A row opened by hand afterwards stays open until the next activation.
    open_both(&mut h);
    h.frames(3);
    assert!(fold_open(&h.app, &a_key, true) && fold_open(&h.app, &b_key, true));
}

/// Hidden Origin planes remain selectable as sketch supports from the Browser (#23316).
#[test]
fn origin_rows_pick_hidden_planes_for_create_sketch() {
    use solidcraft_engine::doc::{FeatureKind, PlaneRef};

    for plane in ["XY", "XZ", "YZ"] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.set_origin_shown(false);
        h.app.tree.expanded.insert("origin".into());
        h.app.start("sketch.create");
        h.frames(4);
        assert!(!h.app.origin_shown(), "the support is picked while the Origin is hidden");
        h.step(&json!({"click":{"handle":format!("row:{plane}")}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{plane}: the plane pick starts the sketch");
        let sketch = h.app.session.active_sketch.expect("the Browser pick creates a sketch");
        let FeatureKind::Sketch { plane: support, .. } = &h.app.session.doc.feature(sketch).unwrap().kind else {
            panic!("not a sketch");
        };
        let support = match support {
            PlaneRef::Flipped { base, .. } => base.as_ref(),
            support => support,
        };
        assert_eq!(support, &PlaneRef::Origin { name: plane.into() }, "{plane}: uses its origin plane");
    }
}

/// A double-click on an origin plane's Browser row starts the first sketch of an empty design on
/// it, also while the Origin is hidden. In a design with a body it selects the plane (#37113).
#[test]
fn double_clicking_an_origin_plane_row_starts_the_first_sketch() {
    for empty in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        if !empty {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        }
        h.app.set_origin_shown(false);
        h.app.tree.expanded.insert("origin".into());
        h.frames(4);
        h.step(&json!({"click":{"handle":"row:XZ"},"double":true})).unwrap();
        h.settle();
        assert_eq!(h.app.session.active_sketch.is_some(), empty);
        assert!(h.app.dialog.is_none());
        if !empty {
            assert_eq!(h.app.session.selection, [solidcraft_engine::Sel::Plane { name: "XZ".into(), feature: None }]);
        }
    }
}

/// A pointer of `source` pressed at `at`, held still for `frames` frames, then lifted.
fn hold(h: &mut Harness, source: crate::input_sources::Source, at: Pos2, frames: usize) {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame};
    let platform = |phase, buttons| {
        let mut event = PointerEvent::new(source, 7, phase, at, 0.0);
        (event.buttons, event.button) = (buttons, Some(0));
        let mut frame = PointerFrame::default();
        frame.push(event);
        frame
    };
    let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    h.frame_with_input(vec![egui::Event::PointerMoved(at)], PointerFrame::default());
    h.frame_with_input(vec![press(true)], platform(Phase::Down, 1));
    for _ in 0..frames {
        h.frame_with_input(Vec::new(), PointerFrame::default());
    }
    h.frame_with_input(vec![press(false)], platform(Phase::Up, 0));
    h.frames(2);
}

/// A pen held still on a row opens the row's menu, as a finger's hold and a right-click do. A
/// mouse held there does not, and a pen held in the view opens no menu (a hold there is Select Other).
#[test]
fn a_pen_held_on_a_row_opens_its_menu() {
    use crate::input_sources::Source;
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"operation":"new_body","body_name":"One"})).unwrap();
    h.settle();
    let row = handle_at("row:One").unwrap();
    hold(&mut h, Source::Mouse, row, 72);
    assert_eq!(h.app.menu.target, Target::Viewport, "a mouse's hold is a press");
    hold(&mut h, Source::Pen, row, 72);
    assert_eq!(h.app.menu.target, Target::Body { name: "One".into() });
    crate::context_menu::close(&mut h.app);
    h.frames(2);
    let view = h.app.viewport.rect.unwrap();
    hold(&mut h, Source::Pen, view.right_center() - egui::vec2(80.0, 0.0), 72);
    assert!(h.app.viewport.context_menu.is_none(), "no menu from a hold in the view");
}

/// The pen's hold ends its press with a right-click, not a click or a drag: the row stays where it
/// was, the menu stays open when the tip lifts, and the next pen tap on a row is a plain click.
#[test]
fn a_pen_hold_menu_outlives_the_lift_and_the_next_tap_clicks() {
    use crate::input_sources::Source;
    let mut h = Harness::new();
    for (name, x) in [("One", 0), ("Two", 20)] {
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"operation":"new_body","body_name":name})).unwrap();
    }
    h.settle();
    let (one, two) = (handle_at("row:One").unwrap(), handle_at("row:Two").unwrap());
    hold(&mut h, Source::Pen, two, 72);
    assert!(h.app.viewport.context_menu.is_some(), "the lift leaves the menu open");
    assert_eq!(h.app.menu.target, Target::Body { name: "Two".into() });
    assert_eq!((handle_at("row:One"), handle_at("row:Two")), (Some(one), Some(two)), "nothing was dragged");
    crate::context_menu::close(&mut h.app);
    h.frames(2);
    hold(&mut h, Source::Pen, one, 3);
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Body { name: "One".into() }], "a short tap selects");
    assert!(h.app.viewport.context_menu.is_none());
}

/// A fresh click after a held pen's menu must keep its own release, including a coalesced click.
#[test]
fn a_pen_hold_menu_keeps_a_new_press_and_its_release_together() {
    let mut h = Harness::new();
    h.app.pointers.hold_menu = true;
    let button = |pressed| egui::Event::PointerButton {
        pos: egui::pos2(20.0, 20.0),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let mut raw = egui::RawInput { events: vec![button(true), button(false)], ..Default::default() };
    crate::pencil::pen_hold_menu(&mut h.app, &h.ctx, &mut raw);
    assert!(matches!(raw.events.as_slice(), [egui::Event::PointerButton { pressed: true, .. }, egui::Event::PointerButton { pressed: false, .. }]));
    assert!(!h.app.pointers.hold_menu);
}

/// Collapse All and Expand All are rows of the Browser panel's ⋯ menu too (#26235).
#[test]
fn the_browser_menu_folds_and_opens_the_whole_tree() {
    let mut h = Harness::new();
    h.app.run("solid.box", serde_json::json!({"length": 2, "width": 3, "height": 4})).unwrap();
    h.frames(3);
    crate::browser::menu_action(&mut h.app, "collapse-all").unwrap();
    assert!(!crate::browser::is_open(&h.app, "c0/bodies", true), "folded");
    crate::browser::menu_action(&mut h.app, "expand-all").unwrap();
    assert!(crate::browser::is_open(&h.app, "c0/bodies", false), "opened");
}

/// #35493: the ⋯ menu's Collapse All folds the Annotations folder, its plane and its Notes
/// sub-folder, and the Named Selections and Exploded Views folders; Expand All opens them again.
#[test]
fn the_browser_menu_folds_annotations_named_selections_and_exploded_views() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, x) in [("Left", 0), ("Right", 20)] {
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"body_name":name})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
    }
    let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
    h.app.run("note.add", json!({"anchor": [0, 0, 0], "text": "On the plane", "plane": plane})).unwrap();
    h.app.run("note.add", json!({"anchor": [0, 0, 0], "text": "Loose"})).unwrap();
    h.app.run("named_selection.save", json!({"name": "Left side", "items": [{"type": "body", "name": "Left"}]})).unwrap();
    h.app.run("explode.create", json!({"name": "Apart", "scale": 1})).unwrap();
    h.settle();
    let plane_key = format!("annotation_plane:{plane}");
    let keys = ["c0/annotations", plane_key.as_str(), "c0/annotations/notes", "namedselections", "explodedviews"];
    for key in keys {
        assert!(crate::browser::is_open(&h.app, key, true), "{key} starts open");
    }
    crate::browser::menu_action(&mut h.app, "collapse-all").unwrap();
    h.settle();
    for key in keys {
        assert!(!crate::browser::is_open(&h.app, key, true), "Collapse All folds {key}");
    }
    crate::browser::menu_action(&mut h.app, "expand-all").unwrap();
    h.settle();
    for key in keys {
        assert!(crate::browser::is_open(&h.app, key, true), "Expand All opens {key}");
    }
}

#[test]
fn the_browser_menu_expand_visible_opens_visible_and_closes_hidden_and_metadata_rows() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4})).unwrap();
    let vis_occ = h.app.run("component.create", json!({"name": "VisiblePart"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let hid_occ = h.app.run("component.create", json!({"name": "HiddenPart"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("browser.visibility", json!({"paths": [[hid_occ]], "visible": false})).unwrap();
    h.app.preferences.hide_origin = crate::prefs::OriginDisplay::Automatic;
    h.frames(3);

    // Expand All opens everything, including metadata folders, Origin, and hidden placement.
    crate::browser::menu_action(&mut h.app, "expand-all").unwrap();
    assert!(crate::browser::is_open(&h.app, "docsettings", false));
    assert!(crate::browser::is_open(&h.app, "namedviews", false));
    assert!(crate::browser::is_open(&h.app, "origin", false));
    assert!(crate::browser::is_open(&h.app, "c0/features", false));
    assert!(crate::browser::is_open(&h.app, &format!("o:{hid_occ}"), false));

    // Expand All Visible keeps visible branches open and collapses hidden/metadata/automatic-hidden Origin rows.
    crate::browser::menu_action(&mut h.app, "expand-visible").unwrap();
    assert!(crate::browser::is_open(&h.app, "c0/bodies", false));
    assert!(crate::browser::is_open(&h.app, &format!("o:{vis_occ}"), false));
    assert!(crate::browser::is_open(&h.app, &format!("o:{vis_occ}/bodies"), false));
    assert!(!crate::browser::is_open(&h.app, "docsettings", false));
    assert!(!crate::browser::is_open(&h.app, "namedviews", false));
    assert!(!crate::browser::is_open(&h.app, "origin", false), "Automatic Origin is hidden once a body exists");
    assert!(!crate::browser::is_open(&h.app, "c0/features", false));
    assert!(!crate::browser::is_open(&h.app, &format!("o:{hid_occ}"), false));
}

/// #26235: right-clicking a folder or group offers Expand Below / Collapse Below scoped to that
/// branch, and Expand All / Collapse All run from default or rebound keyboard shortcuts without
/// cancelling active tools.
#[test]
fn folder_and_group_menus_fold_their_branch_and_shortcuts_fold_the_tree() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Wall"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Floor"})).unwrap();
    let outer = made_group(&h.app.run("browser.group", json!({"folder": "bodies", "name": "Outer", "items": ["Wall"]})).unwrap());
    let inner = h.app.run("browser.group", json!({"folder": "bodies", "name": "Inner", "parent": outer, "items": ["Floor"]})).unwrap()["group"]
        .as_u64()
        .unwrap();
    let sk_group = h.app.run("browser.group", json!({"folder": "sketches", "name": "SketchesGroup"})).unwrap()["group"].as_u64().unwrap();
    h.frames(3);

    let (outer_key, inner_key, sk_key) = (format!("c0/g{outer}"), format!("c0/g{inner}"), format!("c0/g{sk_group}"));

    // Folder right-click menu: Collapse Below folds groups in Bodies only, keeping Bodies and SketchesGroup open.
    let folder_menu = crate::browser::folder_items(&h.app, 0, "bodies", "c0");
    let collapse_folder = folder_menu.iter().find(|i| i.id == "browser.collapse_all").expect("folder Collapse Below");
    let expand_folder = folder_menu.iter().find(|i| i.id == "browser.expand_all").expect("folder Expand Below");
    let expand_vis_folder = folder_menu.iter().find(|i| i.id == "browser.expand_visible").expect("folder Expand Visible Below");
    crate::context_menu::run_item(&mut h.app, collapse_folder, egui::Pos2::ZERO);
    assert!(crate::browser::is_open(&h.app, "c0/bodies", true), "folder itself stays open");
    assert!(!crate::browser::is_open(&h.app, &outer_key, true) && !crate::browser::is_open(&h.app, &inner_key, true));
    assert!(crate::browser::is_open(&h.app, &sk_key, true), "other folder's group is untouched");
    crate::context_menu::run_item(&mut h.app, expand_folder, egui::Pos2::ZERO);
    assert!(crate::browser::is_open(&h.app, &outer_key, false) && crate::browser::is_open(&h.app, &inner_key, false));
    h.app.run("browser.visibility", json!({"tree_folders": [&inner_key], "visible": false})).unwrap();
    crate::context_menu::run_item(&mut h.app, expand_vis_folder, egui::Pos2::ZERO);
    assert!(crate::browser::is_open(&h.app, &outer_key, false));
    assert!(!crate::browser::is_open(&h.app, &inner_key, false), "hidden subgroup collapses on Expand Visible Below");
    h.app.run("browser.visibility", json!({"tree_folders": [&inner_key], "visible": true})).unwrap();

    // Group right-click menu: Collapse Below folds nested subgroups while keeping the clicked group open.
    let group_menu = crate::browser::group_items(&h.app, outer, "c0");
    let collapse_group = group_menu.iter().find(|i| i.id == "browser.collapse_all").expect("group Collapse Below");
    let expand_group = group_menu.iter().find(|i| i.id == "browser.expand_all").expect("group Expand Below");
    assert!(group_menu.iter().any(|i| i.id == "browser.expand_visible"), "group Expand Visible Below");
    crate::context_menu::run_item(&mut h.app, collapse_group, egui::Pos2::ZERO);
    assert!(crate::browser::is_open(&h.app, &outer_key, true), "clicked group stays open");
    assert!(!crate::browser::is_open(&h.app, &inner_key, true), "nested subgroup collapses");
    crate::context_menu::run_item(&mut h.app, expand_group, egui::Pos2::ZERO);
    assert!(crate::browser::is_open(&h.app, &inner_key, false), "nested subgroup expands");

    // Default shortcuts fold and open the whole tree, and can be rebound in Keymap.
    assert_eq!(crate::keymap::effective(&h.app, "browser.expand_all").as_deref(), Some("Alt+Shift+E"));
    assert_eq!(crate::keymap::effective(&h.app, "browser.collapse_all").as_deref(), Some("Alt+Shift+C"));
    crate::keymap::press(&mut h.app, "Alt+Shift+C", false);
    assert!(!crate::browser::is_open(&h.app, "c0/bodies", true), "Alt+Shift+C collapses tree");
    crate::keymap::press(&mut h.app, "Alt+Shift+E", false);
    assert!(crate::browser::is_open(&h.app, "c0/bodies", false), "Alt+Shift+E expands tree");

    // Rebinding works via Preferences › Keyboard Shortcuts.
    crate::keymap::bind(&mut h.app, "browser.collapse_all", "Alt+Shift+F9", false).unwrap();
    crate::keymap::press(&mut h.app, "Alt+Shift+F9", false);
    assert!(!crate::browser::is_open(&h.app, "c0/bodies", true), "rebound shortcut collapses tree");

    // Collapse Below / Expand Below also fold and open matching groups during an active Browser search.
    crate::keymap::press(&mut h.app, "Alt+Shift+E", false);
    h.app.tree.search.show();
    h.app.tree.search.text = "Inner".into();
    h.frames(2);
    assert!(crate::browser::is_open(&h.app, &inner_key, true), "matching subgroup starts open in search");
    crate::context_menu::run_item(&mut h.app, collapse_group, egui::Pos2::ZERO);
    assert!(!crate::browser::is_open(&h.app, &inner_key, true), "Collapse Below folds subgroup during search");
    crate::context_menu::run_item(&mut h.app, expand_group, egui::Pos2::ZERO);
    assert!(crate::browser::is_open(&h.app, &inner_key, false), "Expand Below reopens subgroup during search");
    h.app.tree.search.clear();
}

/// #26501: a body renamed to a number. Its eye hides and shows the body, not the sketch whose id
/// the number is, and the sketch's own eye still hides the sketch.
#[test]
fn a_body_named_with_a_sketchs_id_hides_from_its_own_eye() {
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point", json!({"point":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"})).unwrap();
    let name = sketch.to_string();
    h.app.run("body.rename", json!({"body":"Plate","name":name})).unwrap();
    h.settle();
    let body_eye = format!("eye:{name}");
    h.step(&json!({"click":{"handle":body_eye}})).unwrap();
    assert_eq!(h.app.session.visibility.hidden_bodies, [name.as_str()]);
    assert!(h.app.session.visibility.hidden_sketches.is_empty(), "the sketch is not what the eye hid");
    h.step(&json!({"click":{"handle":body_eye}})).unwrap();
    assert!(h.app.session.visibility.hidden_bodies.is_empty(), "shown again");
    let sketch_name = h.app.session.doc.feature(sketch).unwrap().name.clone();
    h.step(&json!({"click":{"handle":format!("eye:{sketch_name}")}})).unwrap();
    assert_eq!(h.app.session.visibility.hidden_sketches, [sketch]);
    assert!(h.app.session.visibility.hidden_bodies.is_empty(), "the body is not what the sketch's eye hid");
}

/// #28059: component groups (`folder: "components"`) render in the Browser, accept dragged
/// sibling placements, support right-click Group Selected & Isolate, and toggle visibility.
#[test]
fn component_groups_render_drag_hide_and_group_selected() {
    let mut h = Harness::new();
    let make = |h: &mut Harness, name: &str, x: f64| -> u64 {
        let occ = h.app.run("component.create", json!({"name": name})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "body_name": format!("{name}_Body")})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        occ
    };
    let a = make(&mut h, "BoltA", 0.0);
    let b = make(&mut h, "BoltB", 20.0);
    let c = make(&mut h, "Bracket", 40.0);
    h.settle();

    // Selecting two sibling placements offers Group Selected on their context menu.
    h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [a]}, {"type": "occurrence", "path": [b]}]})).unwrap();
    let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Occurrence { path: vec![a] });
    let group_sel = menu.iter().find(|i| i.id == "ui.groupSelected").expect("Group Selected on multi-selected placements");
    assert_eq!(group_sel.params.as_ref().and_then(|p| p.get("folder")), Some(&json!("components")));
    crate::context_menu::run_item(&mut h.app, group_sel, egui::Pos2::ZERO);
    h.settle();

    let gid = h.app.session.doc.browser_groups.iter().find(|g| g.folder == "components").expect("component group created").id;
    assert!(handle_at(&format!("row:group:{gid}")).is_some(), "component group row is drawn in the Browser");

    // Dragging sibling placement `c` onto the component group moves it inside.
    let from = handle_at(&format!("row:occurrence:{c}")).unwrap();
    let to = handle_at(&format!("row:group:{gid}")).unwrap();
    assert_eq!(h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": to.x, "y1": to.y, "steps": 12}))["ok"], true);
    h.settle();
    assert!(h.app.session.doc.browser_group(gid).unwrap().has_item(&c.to_string()), "dragged placement moved into component group");

    // Context menu on the component group offers Isolate (on its placements) and Show/Hide.
    let gmenu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Group { id: gid, scope: "c0".into() });
    let iso = gmenu.iter().find(|i| i.id == "ui.isolateOccurrence").expect("component group menu offers Isolate");
    // Isolating a multi-placement group replaces Isolate with Exit Isolation alone when reopened.
    let extra = make(&mut h, "Frame", 60.0);
    h.settle();
    crate::context_menu::run_item(&mut h.app, iso, egui::Pos2::ZERO);
    assert!(!h.app.session.body_visible("Frame_Body") && h.app.session.body_visible("BoltA_Body") && h.app.session.body_visible("Bracket_Body"));
    let after = crate::context_menu::items(&h.app, &crate::context_menu::Target::Group { id: gid, scope: "c0".into() });
    assert!(!after.iter().any(|i| i.id == "ui.isolateOccurrence"), "no redundant Isolate after isolating a multi-placement group");
    let uniso = after.iter().find(|i| i.id == "ui.unisolate").expect("Exit Isolation replaces Isolate");
    crate::context_menu::run_item(&mut h.app, uniso, egui::Pos2::ZERO);
    assert!(h.app.session.body_visible("Frame_Body") && h.app.session.occurrence_visible(&[extra]));

    // Searching a component group with only an empty placement keeps Hide others disabled.
    let empty = h.app.run("component.create", json!({"name": "EmptyComp"})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("browser.group", json!({"folder": "components", "name": "EmptyGroup", "items": [empty.to_string()]})).unwrap();
    h.app.tree.search.show();
    h.app.tree.search.text = "EmptyGroup".into();
    h.settle();
    assert!(!h.app.tree.search.hits().expect("search hits").shows_bodies(&h.app.session), "empty component group disables Hide others");
    h.app.tree.search.clear();
    h.settle();

    // Hiding the component group hides all three placements' bodies without altering hidden_occurrences.
    crate::browser::toggle_folder(&mut h.app, &format!("c0/g{gid}"));
    assert!(!h.app.session.body_visible("BoltA_Body") && !h.app.session.body_visible("BoltB_Body") && !h.app.session.body_visible("Bracket_Body"));
    crate::browser::toggle_folder(&mut h.app, &format!("c0/g{gid}"));
    assert!(h.app.session.body_visible("BoltA_Body") && h.app.session.body_visible("Bracket_Body"));
}

/// #46219: Organize on a component's menu lists the groups there are, nested as in the Browser, under Move to Folder:
/// every selected component goes into the one picked, at its end, as one step. The group that holds them all is off,
/// and Move out of Folder takes them out. A body has it in Modify, a sketch in Organize, each with its own folder's
/// groups, and without a group there is no such entry.
#[test]
fn move_to_folder_lists_the_groups_and_moves_the_selection_into_one() {
    use crate::context_menu::{self, Target};
    fn row(menu: &[crate::ui_kit::Item], submenu: &str) -> Option<crate::ui_kit::Item> {
        let held = menu.iter().find(|i| i.id == submenu)?;
        held.children.iter().find(|i| i.id == "ui.moveToGroup").cloned()
    }
    let mut h = Harness::new();
    let parts = ["A", "B", "C"].map(|name| {
        let id = h.app.run("component.create", json!({"name": name})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        id
    });
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.settle();
    let at = |id: u64| Target::Occurrence { path: vec![id] };
    let body = Target::Body { name: "Plate".into() };
    assert!(row(&context_menu::shown(&h.app, &at(parts[0])), "ui.group.organize").is_none(), "no group, no entry");
    assert!(row(&context_menu::shown(&h.app, &body), "ui.menu.modify").is_none());

    let make = |h: &mut Harness, params: serde_json::Value| h.app.run("browser.group", params).unwrap()["group"].as_u64().unwrap();
    let outer = make(&mut h, json!({"folder": "components", "name": "Hardware", "items": [parts[2].to_string()]}));
    let inner = make(&mut h, json!({"parent": outer, "name": "Screws", "items": []}));
    let bodies = make(&mut h, json!({"folder": "bodies", "name": "Plates", "items": []}));
    make(&mut h, json!({"folder": "sketches", "name": "Layouts", "items": []}));
    h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [parts[0]]}, {"type": "occurrence", "path": [parts[1]]}]})).unwrap();
    h.settle();
    let held = |h: &Harness, id: u64| {
        let groups = &h.app.session.doc.browser_groups;
        groups.iter().find(|g| json!(g.id) == json!(id)).unwrap().item_keys().map(str::to_string).collect::<Vec<_>>()
    };

    // Through the menu as it is drawn.
    h.step(&json!({"click": {"handle": format!("row:occurrence:{}", parts[1])}, "button": "right"})).unwrap();
    h.step(&json!({"move": {"handle": "menu:ui.group.organize"}})).unwrap();
    h.frames(2);
    h.step(&json!({"move": {"handle": "menu:ui.moveToGroup"}})).unwrap();
    h.frames(2);
    let undo = h.app.session.undo.len();
    h.step(&json!({"widget": "Hardware"})).unwrap();
    h.settle();
    assert_eq!(held(&h, outer), [parts[2], parts[0], parts[1]].map(|id| id.to_string()), "at the end, both");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one step");

    let listed = row(&context_menu::shown(&h.app, &at(parts[0])), "ui.group.organize").unwrap().children;
    let shown: Vec<_> = listed.iter().filter(|i| !i.is_sep()).map(|i| (i.label.as_str(), i.indent, i.enabled)).collect();
    assert_eq!(shown, [("Hardware", 0, false), ("Screws", 1, true), ("Move out of Folder", 0, true)]);
    context_menu::run_item(&mut h.app, &listed[1], egui::Pos2::ZERO);
    assert_eq!(held(&h, inner), [parts[0], parts[1]].map(|id| id.to_string()));
    context_menu::run_item(&mut h.app, listed.last().unwrap(), egui::Pos2::ZERO);
    assert!(held(&h, inner).is_empty(), "out again");
    assert_eq!(held(&h, outer), [parts[2].to_string()]);

    // A row outside the selection goes alone; bodies and sketches have their own groups.
    let other = row(&context_menu::shown(&h.app, &at(parts[2])), "ui.group.organize").unwrap().children;
    assert_eq!(other[1].params.as_ref().unwrap()["items"], json!([parts[2].to_string()]));
    let of_body = row(&context_menu::shown(&h.app, &body), "ui.menu.modify").unwrap().children;
    assert_eq!(of_body.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Plates"]);
    context_menu::run_item(&mut h.app, &of_body[0], egui::Pos2::ZERO);
    assert_eq!(held(&h, bodies), ["Plate"]);
    let of_sketch = row(&context_menu::shown(&h.app, &Target::Sketch { id: sketch }), "ui.group.organize").unwrap().children;
    assert_eq!(of_sketch.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Layouts"]);
}

/// A body of a component's second copy has a name of its own in the Browser. Move to Folder on that row moves the
/// body the folder lists, once when both copies are selected (#46219).
#[test]
fn move_to_folder_works_on_a_body_of_a_second_copy() {
    use crate::context_menu::{self, Target};
    let mut h = Harness::new();
    let first = h.app.run("component.create", json!({"name": "Arm"})).unwrap();
    let (component, occurrence) = (first["component"].as_u64().unwrap(), first["occurrence"].as_u64().unwrap());
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("occurrence.copy", json!({"occurrence": occurrence, "translate": [50, 0, 0]})).unwrap();
    h.app.run("browser.group", json!({"component": component, "folder": "bodies", "name": "Plates", "items": []})).unwrap();
    h.settle();
    let worlds: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    let copy = worlds.iter().find(|name| *name != "Plate").expect("the copy's body has its own name").clone();
    for selected in [vec![], vec!["Plate".to_string(), copy.clone()]] {
        h.app.session.selection = selected.into_iter().map(|name| Sel::Body { name }).collect();
        let menu = context_menu::shown(&h.app, &Target::Body { name: copy.clone() });
        let modify = menu.iter().find(|i| i.id == "ui.menu.modify").unwrap();
        let to = modify.children.iter().find(|i| i.id == "ui.moveToGroup").expect("Move to Folder on the copy's body");
        assert_eq!(to.children[0].params.as_ref().unwrap()["items"], json!(["Plate"]));
        context_menu::run_item(&mut h.app, &to.children[0], egui::Pos2::ZERO);
        assert!(h.app.session.doc.browser_groups[0].has_item("Plate"));
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(!h.app.session.doc.browser_groups[0].has_item("Plate"));
    }
}

/// #26898: the Exploded Views folder lists the design's exploded views under an Assembled row. A
/// click on a row's mark shows that view and marks it; Assembled, or Collapse on the folder's
/// menu, puts the parts back. A view deleted while shown leaves its placements shown (#30315):
/// then no row is marked and Assembled still puts the parts back. A design without an exploded
/// view has no folder.
#[test]
fn exploded_views_folder_shows_switches_and_collapses_views() {
    use crate::context_menu::{self, Target};
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, x) in [("Left", 0), ("Right", 20)] {
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"body_name":name})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
    }
    h.settle();
    assert!(handle_at("row:Exploded Views").is_none(), "no folder while the design has no exploded view");
    let apart = h.app.run("explode.create", json!({"name":"Apart","scale":1})).unwrap()["view"].as_u64().unwrap();
    let up =
        h.app.run("explode.create", json!({"name":"Up","moves":[{"occurrence":"Right","translate":[0,0,30]}]})).unwrap()["view"].as_u64().unwrap();
    h.settle();
    for row in ["row:Exploded Views", "row:Assembled", "row:Apart", "row:Up"] {
        assert!(handle_at(row).is_some(), "{row}");
    }
    let shown = |h: &Harness| solidcraft_engine::shown_exploded_view(&h.app.session);
    assert_eq!(shown(&h), None, "the design opens assembled");
    let pick = |h: &mut Harness, key: &str| {
        h.frames(40);
        h.step(&json!({"click":{"handle":format!("activate:explodedview:{key}")}})).unwrap();
        h.settle();
    };
    pick(&mut h, &up.to_string());
    assert_eq!(shown(&h), Some(up), "a click on the row's mark shows the view");
    assert!(!h.app.session.pending_moves.is_empty());
    pick(&mut h, &apart.to_string());
    assert_eq!(shown(&h), Some(apart), "another row switches to its view");
    pick(&mut h, "assembled");
    assert_eq!(shown(&h), None, "Assembled puts the parts back");
    assert!(h.app.session.pending_moves.is_empty());
    assert_eq!(h.app.session.doc.assembly.exploded.len(), 2, "showing changes no view");

    // The menus: Show on a view, Collapse on the folder (only while a view is shown), Delete.
    let item = |h: &Harness, target: &Target, id: &str| context_menu::items(&h.app, target).into_iter().find(|i| i.id == id && i.enabled);
    let collapse = |h: &Harness| item(h, &Target::ExplodedViews, "explode.show");
    assert!(collapse(&h).is_none(), "nothing to collapse while assembled");
    let show = item(&h, &Target::ExplodedView { id: up }, "explode.show").expect("Show");
    context_menu::run_item(&mut h.app, &show, egui::Pos2::ZERO);
    assert_eq!(shown(&h), Some(up));
    assert!(item(&h, &Target::ExplodedView { id: up }, "explode.show").is_none(), "the view shown offers no Show");
    let collapse_now = collapse(&h).expect("Collapse while a view is shown");
    context_menu::run_item(&mut h.app, &collapse_now, egui::Pos2::ZERO);
    assert_eq!(shown(&h), None);
    assert!(context_menu::items(&h.app, &Target::ExplodedViews).iter().any(|i| i.id == "explode.create"), "a new view from the folder");
    context_menu::run_item(&mut h.app, &show, egui::Pos2::ZERO);
    let delete = item(&h, &Target::ExplodedView { id: up }, "explode.delete").expect("Delete");
    context_menu::run_item(&mut h.app, &delete, egui::Pos2::ZERO);
    h.settle();
    assert_eq!(shown(&h), None, "a deleted view is not shown");
    assert!(handle_at("row:Up").is_none() && handle_at("row:Apart").is_some());
    assert!(!h.app.session.exploded.is_empty(), "its placements stay shown");
    assert!(collapse(&h).is_some(), "Collapse is offered while they are");
    pick(&mut h, "assembled");
    assert!(h.app.session.exploded.is_empty() && h.app.session.pending_moves.is_empty(), "Assembled puts the parts back");
    // With the last view deleted while shown, the folder stays until the parts are back.
    pick(&mut h, &apart.to_string());
    let delete = item(&h, &Target::ExplodedView { id: apart }, "explode.delete").expect("Delete");
    context_menu::run_item(&mut h.app, &delete, egui::Pos2::ZERO);
    h.settle();
    assert!(handle_at("row:Exploded Views").is_some() && handle_at("row:Apart").is_none());
    pick(&mut h, "assembled");
    assert!(h.app.session.exploded.is_empty() && h.app.session.pending_moves.is_empty());
    assert!(handle_at("row:Exploded Views").is_none(), "no view and nothing apart: no folder");
}

/// #26898: while the Exploded View dialog shows its preview, the folder's rows and menus show no
/// view, so cancelling the dialog puts back exactly what was shown before it.
#[test]
fn exploded_views_folder_waits_while_the_exploded_view_dialog_previews() {
    use crate::context_menu::{self, Target};
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, x) in [("Left", 0), ("Right", 20)] {
        h.app.run("component.create", json!({"name": name})).unwrap();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,0,0],"body_name":name})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
    }
    let up =
        h.app.run("explode.create", json!({"name":"Up","moves":[{"occurrence":"Right","translate":[0,0,30]}]})).unwrap()["view"].as_u64().unwrap();
    h.app.start("explode.create");
    h.settle();
    assert!(h.app.dialog.is_some(), "the Exploded View dialog is open");
    let show = context_menu::items(&h.app, &Target::ExplodedView { id: up }).into_iter().find(|i| i.id == "explode.show").unwrap();
    assert!(!show.enabled, "no Show while the dialog previews");
    let preview = (h.app.session.exploded.clone(), h.app.session.pending_moves.clone());
    crate::browser::show_exploded_view(&mut h.app, Some(up));
    assert!(h.app.session.exploded == preview.0 && h.app.session.pending_moves == preview.1, "the row's click leaves the preview alone");
    crate::dialogs::cancel(&mut h.app);
    h.settle();
    assert!(h.app.session.exploded.is_empty() && h.app.session.pending_moves.is_empty(), "cancel leaves the design assembled");
}

/// #40317: F2 renames the named selection or saved section whose row was clicked last, and their
/// menus show F2.
#[test]
fn f2_renames_a_clicked_named_selection_or_saved_section() {
    use crate::context_menu::{RenameWhat, Target, items};
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"One"})).unwrap();
    h.app.run("named_selection.save", json!({"items":[{"type":"body","name":"One"}],"name":"Picked"})).unwrap();
    h.app.run("inspect.section", json!({"plane":"XY"})).unwrap();
    h.app.run("inspect.section.save", json!({"name":"Cut"})).unwrap();
    h.app.tree.expanded.insert("namedselections".into());
    h.app.tree.expanded.insert("analysis".into());
    h.settle();
    for (row, target, what) in [
        ("namedselection:0", Target::NamedSelection { name: "Picked".into() }, RenameWhat::Selection("Picked".into())),
        ("saved_section:Cut", Target::SavedSection { name: "Cut".into() }, RenameWhat::SavedSection("Cut".into())),
    ] {
        let menu = items(&h.app, &target);
        assert_eq!(menu.iter().find(|i| i.label == "Rename").map(|i| i.shortcut.as_str()), Some("F2"), "{row}");
        let label = match &what {
            RenameWhat::SavedSection(_) => "row:Cut",
            _ => "row:Picked",
        };
        h.step(&json!({"click":{"handle":label}})).unwrap();
        h.step(&json!({"key":"F2"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.menu.rename.as_ref().map(|r| r.what.clone()), Some(what), "{row}");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
    }
    // A saved section that is not on show is still the row picked.
    crate::browser::set_saved_section_shown(&mut h.app, "Cut", false);
    assert!(crate::dialogs::saved_section_planes(&h.app, "Cut").is_empty());
    h.settle();
    // Another row first: a second click on the same one would be a double click.
    h.step(&json!({"click":{"handle":"row:Picked"}})).unwrap();
    h.frames(30);
    h.step(&json!({"click":{"handle":"row:Cut"}})).unwrap();
    h.frames(2);
    h.step(&json!({"key":"F2"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.menu.rename.as_ref().map(|r| r.what.clone()), Some(RenameWhat::SavedSection("Cut".into())), "hidden");
}
