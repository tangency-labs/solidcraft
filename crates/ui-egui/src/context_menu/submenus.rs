//! The menu of a face, an edge or a body as it is shown: the everyday rows, then the rest in five
//! submenus whose names and order are the same in all three (#32469). [`super::items`] says what
//! the menu offers; this only says where each row stands, so no row is lost here: one without a
//! place keeps its own at the top, above the submenus. A weld's menu has one submenu instead, which takes
//! the rows without a place.

use super::{Item, Target};
use crate::tr;

/// Row ids in the order they are shown, a separator between the blocks.
type Blocks = &'static [&'static [&'static str]];

/// Above the submenus.
const TOP: Blocks = &[
    &["ui.repeat"],
    &["ui.selectOther"],
    // Only while something is isolated.
    &["ui.unisolate"],
    // Only over a section's cut face.
    &["ui.lookAtSection", "ui.editSectionView", "ui.sectionViewOff"],
    &["sketch.create", "solid.extrude", "solid.press_pull", "solid.fillet", "solid.chamfer", "solid.move", "ui.moveBodies"],
    &["view.normal_to", "ui.lookAt", "ui.zoomTo", "inspect.measure", "ui.editFeature"],
    &["ui.cut", "ui.copy", "ui.paste", "ui.rename"],
];

/// Below the submenus.
const END: Blocks = &[&["ui.show", "ui.hide", "body.visual_style", "ui.delete"]];

const SELECT: Blocks = &[
    &["select.set", "select.same_look", "select.same_surface", "select.components"],
    &[
        "select.boundary",
        "select.tangent_faces",
        "select.region",
        "select.hole_faces",
        "ui.tangentChain",
        "select.edge_loop",
        "select.parallel_edges",
    ],
    &["select.invert", "ui.clear"],
    &["named_selection.save"],
];

const MODIFY: Blocks = &[
    &["construct.plane.offset", "solid.transform_face", "form.edit_face", "solid.shell", "solid.dome", "occurrence.move"],
    &["ui.editSketch", "ui.editDimensions", "parts.resize", "gear.edit"],
    &["mesh.convert", "mesh.reduce", crate::refused_part::REPAIR],
    &["ui.material", "ui.appearance", "appearance.identification_color", "ui.opacity", "body.print_face"],
    &["ui.openLinkedDesign", "ui.openComponentDesign"],
    &["component.from_bodies", "body.collision", "occurrence.enable", "ui.lock"],
    &["solid.remove", "frame.remove_member", "body.remove_history"],
    &["ui.groupSelected"],
];

const INSPECT: Blocks = &[
    &["ui.properties", "ui.sectionView"],
    &["ui.addNoteHere"],
    &["ui.isolate", "ui.isolateOccurrence", "tab.view.preview_selection"],
    &["body.edge_lines", "body.triangle_edges"],
];

const FIND: Blocks = &[&["ui.findBrowser", "ui.findTimeline"]];

const EXPORT: Blocks = &[&["ui.export", "ui.saveMesh", "ui.sendToSlicer", "ui.exportFaceDxf"]];

/// Take the rows `blocks` names out of `rows`, in the blocks' order.
fn take(rows: &mut Vec<Item>, blocks: Blocks) -> Vec<Item> {
    let mut out = Vec::new();
    for block in blocks {
        let mut taken = Vec::new();
        for id in *block {
            taken.extend(rows.extract_if(.., |row| row.id == *id));
        }
        append(&mut out, taken);
    }
    out
}

/// Add `block` to `list`, a separator between them.
fn append(list: &mut Vec<Item>, block: Vec<Item>) {
    if !list.is_empty() && !block.is_empty() {
        list.push(Item::sep());
    }
    list.extend(block);
}

/// The Select submenu of a placement's menu, which keeps its other rows in its own groups.
pub(super) fn select(children: Vec<Item>) -> Item {
    Item::submenu("ui.menu.select", tr!("ui.select"), "select", children)
}

/// `rows`, a face's, an edge's or a body's, with the submenus.
pub(super) fn arrange(mut rows: Vec<Item>) -> Vec<Item> {
    let mut menu = take(&mut rows, TOP);
    let end = take(&mut rows, END);
    let submenus = [
        ("ui.menu.select", tr!("ui.select"), "select", SELECT),
        ("ui.menu.modify", tr!("ui.menu.modify"), "edit", MODIFY),
        ("ui.menu.inspect", tr!("ui.inspect"), "measure", INSPECT),
        ("ui.menu.find_in", tr!("ui.menu.find_in"), "list", FIND),
        ("ui.menu.export", tr!("file_menu.export"), "export", EXPORT),
    ]
    .into_iter()
    .filter_map(|(id, label, icon, blocks)| {
        let children = take(&mut rows, blocks);
        (!children.is_empty()).then(|| Item::submenu(id, label, icon, children))
    })
    .collect();
    // What has no place above, in the blocks it came in.
    for block in rows.split(Item::is_sep) {
        append(&mut menu, block.to_vec());
    }
    append(&mut menu, submenus);
    append(&mut menu, end);
    menu
}

/// A weld's rows above its submenu, Delete last. Every other one, a new one too, stands in the submenu.
const WELD_TOP: &[&str] = &[
    "ui.selectOther",
    "ui.weldEdit",
    "weld.suppress",
    "browser.visibility",
    // (Add Symbol)
    "weld.symbol.delete",
    "ui.groupSelected",
    "ui.weldToBodies",
    "ui.weldDelete",
];

/// The same for a weld's symbol.
const SYMBOL_TOP: &[&str] = &["weld.suppress", "weld.symbol.visibility", "ui.groupSelected", "weld.symbol.delete"];

/// The rows of a weld, its symbol or their folders in the Browser, with one submenu: above Delete, or last where there is
/// none. Any other folder's `rows` stay as they are.
pub(super) fn arrange_welds(rows: Vec<Item>, target: &Target) -> Vec<Item> {
    let (id, label, delete) = match target {
        Target::Weld { .. } => ("ui.menu.weld", tr!("ui.weld.title"), "ui.weldDelete"),
        Target::WeldSymbol { .. } => ("ui.menu.weld", tr!("ui.weld.title"), "weld.symbol.delete"),
        Target::Folder { folder, .. } if folder == "welds" => ("ui.menu.welds", tr!("ui.welds"), ""),
        Target::Folder { folder, .. } if folder == "weld_symbols" => ("ui.menu.weld_symbols", tr!("ui.annotations_welds"), ""),
        _ => return rows,
    };
    let stays = |row: &Item| match target {
        Target::Weld { .. } => WELD_TOP.contains(&row.id.as_str()),
        Target::WeldSymbol { .. } => SYMBOL_TOP.contains(&row.id.as_str()),
        // (Group by Type and Size names no way of its own, `by`)
        _ if row.id == "ui.weldsByKind" => row.params.as_ref().is_none_or(|p| p.get("by").is_none()),
        _ => ["ui.newGroup", "ui.weldToBodies"].contains(&row.id.as_str()),
    };
    let (mut menu, mut children, mut end) = (Vec::new(), Vec::new(), Vec::new());
    for block in rows.split(Item::is_sep) {
        let (top, rest): (Vec<Item>, Vec<Item>) = block.iter().cloned().partition(stays);
        let (last, top): (Vec<Item>, Vec<Item>) = top.into_iter().partition(|row| row.id == delete);
        append(&mut menu, top);
        append(&mut children, rest);
        append(&mut end, last);
    }
    if !children.is_empty() {
        append(&mut menu, vec![Item::submenu(id, label, "weld", children)]);
    }
    append(&mut menu, end);
    menu
}

#[cfg(test)]
mod tests {
    use super::super::{act, entries, items, shown};
    use super::*;
    use crate::scenario::Harness;
    use serde_json::json;

    /// Every row's id, label, key, state and parameters, whatever its place.
    fn rows(list: &[Item]) -> Vec<String> {
        let mut all: Vec<String> = list
            .iter()
            .filter(|row| !row.is_sep())
            .map(|row| format!("{} | {} | {} | {} | {:?}", row.id, row.label, row.shortcut, row.enabled, row.params))
            .collect();
        all.sort();
        all
    }

    fn top(menu: &[Item]) -> Vec<&str> {
        menu.iter().filter(|row| !row.is_sep()).map(|row| row.id.as_str()).collect()
    }

    /// The menu of each target holds the rows it had as one list, each of them once, and what is at
    /// its top is what [`TOP`], [`END`] and the submenus name.
    fn check(h: &Harness, target: &Target, what: &str) -> Vec<Item> {
        let flat = items(&h.app, target);
        let menu = shown(&h.app, target);
        let mut reached = Vec::new();
        for row in &menu {
            if row.id.starts_with("ui.menu.") {
                assert!(!row.children.is_empty() && row.params.is_none(), "{what}: {}", row.id);
                assert_eq!(row.enabled, row.children.iter().any(|child| child.enabled), "{what}: {}", row.id);
                reached.extend(row.children.iter().cloned());
            } else {
                reached.push(row.clone());
            }
        }
        assert_eq!(rows(&reached), rows(&flat), "{what}: the same rows as before");
        for list in std::iter::once(&menu).chain(menu.iter().map(|row| &row.children)) {
            assert!(!list.first().is_some_and(Item::is_sep) && !list.last().is_some_and(Item::is_sep), "{what}: no separator at an end");
            assert!(!list.windows(2).any(|two| two[0].is_sep() && two[1].is_sep()), "{what}: no two separators together");
        }
        for id in top(&menu) {
            let placed = TOP.iter().chain(END).any(|block| block.contains(&id)) || id.starts_with("ui.menu.");
            assert!(placed, "{what}: {id} has no place, give it one in submenus.rs");
        }
        let names: Vec<&str> = top(&menu).into_iter().filter(|id| id.starts_with("ui.menu.")).collect();
        let order = ["ui.menu.select", "ui.menu.modify", "ui.menu.inspect", "ui.menu.find_in", "ui.menu.export"];
        assert_eq!(names, order.into_iter().filter(|id| names.contains(id)).collect::<Vec<_>>(), "{what}: the submenus' order");
        // An agent's pick by id finds a row wherever it stands.
        let all = entries(&h.app, target);
        for row in flat.iter().filter(|row| !row.is_sep()) {
            assert!(all.iter().any(|entry| entry.id == row.id), "{what}: {} can be picked", row.id);
        }
        menu
    }

    /// #32469: a face, an edge and a body offer every row they did, the everyday ones at the top
    /// and the others one submenu away; with one or several selected, in either mouse preset that
    /// changes the rows, and in the Browser.
    #[test]
    fn face_edge_and_body_menus_keep_every_row_in_their_submenus() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
        h.app.run("solid.cylinder", json!({"base":[30,0,0],"radius":4,"height":10,"body_name":"B"})).unwrap();
        let flat = json!({"type":"face","body":"A","point":[5,5,10]});
        let other = json!({"type":"face","body":"A","point":[10,5,5]});
        let round = json!({"type":"face","body":"B","point":[32.4,3.2,5]});
        let edge = json!({"type":"edge","body":"A","point":[5,0,10]});
        let (a, b) = (json!({"type":"body","name":"A"}), json!({"type":"body","name":"B"}));
        for nav in ["solidcraft", "solidworks"] {
            h.app.preferences.navigation.nav = nav.into();
            for (what, picked) in [
                ("a flat face", json!([flat])),
                ("a round face", json!([round])),
                ("two faces", json!([flat, other])),
                ("an edge", json!([edge])),
                ("a body", json!([a])),
                ("two bodies", json!([a, b])),
                ("a face and a body", json!([flat, b])),
            ] {
                h.app.run("select.set", json!({"items": picked})).unwrap();
                for over in [false, true] {
                    h.app.menu.over_geometry = over;
                    h.app.menu.note_at = over.then_some([5.0, 5.0, 10.0]);
                    check(&h, &Target::Viewport, what);
                }
            }
            h.app.run("select.set", json!({"items": []})).unwrap();
            check(&h, &Target::Body { name: "A".into() }, "a body in the Browser");
        }
        // While something is isolated, the way out of it is in the list itself.
        h.app.run("select.set", json!({"items": [flat]})).unwrap();
        h.app.run("browser.isolate", json!({"bodies": ["A"]})).unwrap();
        let menu = check(&h, &Target::Viewport, "a face while isolated");
        assert!(top(&menu).contains(&"ui.unisolate"));
    }

    /// The top of a flat face's menu, in order: Press Pull stands there once.
    #[test]
    fn a_flat_faces_menu_leads_with_the_everyday_rows() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
        h.app.run("select.set", json!({"items":[{"type":"face","body":"A","point":[5,5,10]}]})).unwrap();
        h.app.menu.over_geometry = true;
        let menu = shown(&h.app, &Target::Viewport);
        let ids: Vec<&str> = top(&menu).into_iter().filter(|id| *id != "ui.repeat").collect();
        assert_eq!(
            ids,
            [
                "ui.selectOther",
                "sketch.create",
                "solid.extrude",
                "solid.press_pull",
                "solid.move",
                "ui.lookAt",
                "inspect.measure",
                "ui.editFeature",
                "ui.menu.select",
                "ui.menu.modify",
                "ui.menu.inspect",
                "ui.menu.find_in",
                "ui.menu.export",
                "ui.hide",
                "ui.delete",
            ]
        );
        let select = menu.iter().find(|row| row.id == "ui.menu.select").unwrap();
        assert!(top(&select.children).contains(&"select.same_surface"));
        let modify = menu.iter().find(|row| row.id == "ui.menu.modify").unwrap();
        for id in ["solid.shell", "solid.dome"] {
            assert!(top(&modify.children).contains(&id), "{id}");
        }
    }

    /// A body's row in the Render workspace has a short menu, which stays as it is.
    #[test]
    fn a_bodys_short_menu_in_the_render_workspace_has_no_submenus() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A"})).unwrap();
        crate::render_workspace::enter(&mut h.app, true).unwrap();
        let target = Target::Body { name: "A".into() };
        let flat = items(&h.app, &target);
        assert!(flat.iter().any(|row| row.id == "select.same_look"));
        assert_eq!(shown(&h.app, &target), flat);
    }

    /// A weld's menu, its symbol's and their folders' keep the rows they had before the weld builder at the top. The others
    /// are one submenu away, and none is lost.
    #[test]
    fn weld_menus_keep_new_rows_in_one_submenu() {
        let mut h = Harness::new();
        let id = crate::dialogs_weld::tests::tee_weld(&mut h.app, 0);
        crate::dialogs_weld::tests::tee_weld(&mut h.app, 1);
        let folder = |name: &str| Target::Folder { component: 0, folder: name.into(), scope: "c0".into() };
        type Ids = &'static [&'static str];
        let menus: [(Target, Ids, Ids); 4] = [
            (
                Target::Weld { id },
                &["ui.weldEdit", "weld.suppress", "browser.visibility", "ui.groupSelected", "ui.weldToBodies", "ui.menu.weld", "ui.weldDelete"],
                &["ui.weldLike", "weld.next", "weld.previous", "weld.symbol.visibility", "ui.isolate", "ui.group.weld_review", "ui.rename"],
            ),
            (
                Target::WeldSymbol { id },
                &["weld.suppress", "weld.symbol.visibility", "ui.groupSelected", "ui.menu.weld", "weld.symbol.delete"],
                &["browser.visibility", "ui.rename"],
            ),
            (
                folder("welds"),
                &["ui.newGroup", "ui.weldsByKind", "ui.weldToBodies", "ui.menu.welds"],
                &["ui.weldsByKind", "ui.weldsByStatus", crate::weld_import::COMMAND, "ui.group.execution_class", "weld.renumber"],
            ),
            (folder("weld_symbols"), &["ui.newGroup", "ui.weldsByKind", "ui.menu.weld_symbols"], &["ui.weldsByKind"]),
        ];
        for (target, first, inside) in menus {
            let menu = shown(&h.app, &target);
            assert_eq!(top(&menu), first, "{target:?}");
            let submenu = menu.iter().find(|row| row.id.starts_with("ui.menu.")).unwrap();
            for row in inside {
                assert!(top(&submenu.children).contains(row), "{target:?}: {row}");
            }
            for list in [&menu, &submenu.children] {
                assert!(!list.first().is_some_and(Item::is_sep) && !list.last().is_some_and(Item::is_sep), "{target:?}: no separator at an end");
                assert!(!list.windows(2).any(|two| two[0].is_sep() && two[1].is_sep()), "{target:?}: no two separators together");
            }
            let mut reached: Vec<Item> = menu.iter().filter(|row| row.id != submenu.id).cloned().collect();
            reached.extend(submenu.children.iter().cloned());
            assert_eq!(rows(&reached), rows(&items(&h.app, &target)), "{target:?}: the same rows");
        }
        let bodies = folder("bodies");
        assert_eq!(shown(&h.app, &bodies), items(&h.app, &bodies), "another folder's menu stays");
    }

    /// A row that has no place in the lists above stays in reach at the top.
    #[test]
    fn a_row_without_a_place_stays_at_the_top() {
        let row = |id: &str| act(id, id, "");
        let menu = arrange(vec![row("ui.delete"), Item::sep(), row("plugin.new"), Item::sep(), row("ui.export"), row("ui.repeat")]);
        assert_eq!(top(&menu), ["ui.repeat", "plugin.new", "ui.menu.export", "ui.delete"]);
        assert_eq!(top(&menu[4].children), ["ui.export"]);
    }
}
