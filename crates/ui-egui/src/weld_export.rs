//! Export Welds (the Welds folder's menu for every weld, a weld's menu for the picked ones): the lists `weld.export`
//! writes (#24180 W54, W57, W71). Each asks for its file as the other exports do and is written beside the window; the
//! ending chosen says CSV or JSON. The weld list has its status columns filled where asked for (each weld is then built
//! once more), and in the folder's menu it can be narrowed to a type, a process or a status; a component has every list,
//! narrowed further in the same way, and so have several welds picked.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_ui_text::tr_by_id;

use solidcraft_engine::doc::weld::WeldRecord;

use crate::ui_kit::Item;
use crate::{SolveApp, tr};

pub(crate) const COMMAND: &str = "weld.export";

/// Each list as the command's `report` names it, with the id of its text and the end of the file name offered.
static LISTS: [(&str, &str, &str); 5] = [
    ("qa", "weld_export.welds", "welds"),
    ("inspection", "weld_export.inspection", "inspection"),
    ("filler", "weld_export.filler", "filler"),
    ("ndt_lots", "weld_export.lots", "test-lots"),
    ("table", "weld_export.table", "weld-table"),
];

/// Export Welds ▸ its lists, of welds `ids` or, with none named, of every weld.
pub(crate) fn item(app: &SolveApp, ids: Option<&[u64]>) -> Item {
    let mut menu = Item::action("ui.group.export_welds", tr!("cmd.weld.export"), "export");
    let list = |(report, text, _): &(&str, &str, &str)| {
        Item::action("ui.weldExport", tr_by_id(text), "export").with(json!({ "report": report, "ids": ids }))
    };
    menu.children = LISTS.iter().map(list).collect();
    menu.children.push(weld_list(tr!("weld_export.with_status"), json!({ "ids": ids, "with_status": true })));
    let welds: Vec<&WeldRecord> = app.session.doc.welds.iter().filter(|w| ids.is_none_or(|ids| ids.contains(&w.id))).collect();
    // (one weld picked is narrowed already)
    if welds.len() > usize::from(ids.is_some()) {
        let within = ids.map_or_else(|| json!({}), |ids| json!({ "ids": ids }));
        menu.children.push(Item::sep());
        menu.children.extend(narrowed(app, &welds, &within, ""));
        menu.children.extend(components(app, &welds, &within));
    }
    menu
}

/// The weld list as `params` narrow it.
fn weld_list(label: &str, params: Value) -> Item {
    Item::action("ui.weldExport", label, "export").with(params)
}

/// `params` with what already narrows the list, `within`.
fn also(within: &Value, mut params: Value) -> Value {
    if let (Some(params), Some(within)) = (params.as_object_mut(), within.as_object()) {
        params.extend(within.clone());
    }
    params
}

/// Component ▸: every list of the `welds` in each, and its weld list narrowed further.
fn components(app: &SolveApp, welds: &[&WeldRecord], within: &Value) -> Option<Item> {
    let menu = |(id, name): (u64, String)| {
        let there = app.session.welds_in_component(id);
        let welds: Vec<&WeldRecord> = welds.iter().copied().filter(|w| there.contains(&w.id)).collect();
        if welds.is_empty() {
            return None;
        }
        let within = also(within, json!({ "components": [id.to_string()] }));
        let list = |(report, text, _): &(&str, &str, &str)| weld_list(tr_by_id(text), also(&within, json!({ "report": report })));
        let mut lists: Vec<Item> = LISTS.iter().map(list).collect();
        lists.push(Item::sep());
        lists.extend(narrowed(app, &welds, &within, &format!("_in_{id}")));
        Some(Item::submenu(&format!("ui.group.export_welds_component_{id}"), &name, "export", lists))
    };
    let menus: Vec<Item> = app.session.welded_components().into_iter().filter_map(menu).collect();
    (!menus.is_empty()).then(|| Item::submenu("ui.group.export_welds_component", tr!("ui.component_name"), "export", menus))
}

/// Type ▸, Process ▸ and Status ▸: the weld list of those of `welds` alone, narrowed as `within` says already; `place` ends
/// the menus' ids. Only what leaves some out is offered.
fn narrowed(app: &SolveApp, welds: &[&WeldRecord], within: &Value, place: &str) -> Vec<Item> {
    let of = |key: &str, label: &str, lists: Vec<Item>| Item::submenu(&format!("ui.group.export_welds_{key}{place}"), label, "export", lists);
    let weld_list = |label: &str, params: Value| weld_list(label, also(within, params));
    let mut menus = Vec::new();

    let types: BTreeSet<&str> = welds.iter().map(|w| w.settings.weld_type.as_str()).collect();
    if types.len() > 1 {
        let named = |name: &str| {
            let known = crate::weld_panel::TYPES.iter().find(|t| t.label.strip_prefix("ui.weld.type.") == Some(name));
            known.map_or_else(|| name.to_owned(), |t| tr_by_id(t.label).to_owned())
        };
        menus.push(of("type", tr!("ui.weld.section.type"), types.iter().map(|t| weld_list(&named(t), json!({ "weld_type": [t] }))).collect()));
    }
    let processes: BTreeSet<Option<&str>> = welds.iter().map(|w| w.settings.process.as_deref()).collect();
    if processes.len() > 1 {
        let lists = processes.iter().flatten().map(|p| weld_list(p, json!({ "process": [p] }))).collect();
        menus.push(of("process", tr!("ui.weld.several.process"), lists));
    }
    let mut lists = vec![
        weld_list(tr!("weld_export.built"), json!({ "statuses": ["built"] })),
        weld_list(tr!("weld_export.not_built"), json!({ "statuses": ["no_longer_fits", "lost", "ambiguous", "failed"] })),
    ];
    if welds.iter().any(|w| w.suppressed) {
        lists.push(weld_list(tr!("weld_export.suppressed"), json!({ "statuses": ["suppressed"] })));
    }
    let converted = app.session.converted_welds();
    if welds.iter().any(|w| converted.contains(&w.id)) {
        lists.push(weld_list(tr!("weld_export.converted"), json!({ "statuses": ["converted"] })));
    }
    menus.push(of("status", tr!("ui.sketch_report.status"), lists));
    menus
}

/// Ask for the file of the list a menu's `params` name, then write it. The list of every weld when they name none.
pub(crate) fn save(app: &mut SolveApp, mut params: Value) {
    let report = params.get("report").and_then(Value::as_str).unwrap_or("qa");
    let Some((_, _, ending)) = LISTS.iter().find(|(name, ..)| *name == report) else { return };
    let name = format!("{}-{ending}.csv", app.session.doc.name);
    app.pick_save(&name, &["csv", "json"], move |app, path| {
        let Some(path) = path else { return };
        // (a spreadsheet reads the texts' accents and signs only behind the byte order mark)
        params["bom"] = json!(path.to_ascii_lowercase().ends_with(".csv"));
        crate::file_load::export_command(app, &path, COMMAND, params, true, crate::file_load::ExportReport::File);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context_menu::{Target, entries, run_item};

    /// W54, W57, W71: every list of the Welds folder's menu is written to the file asked for, and a weld's own menu lists
    /// that weld alone.
    #[test]
    fn each_weld_list_is_written_to_the_file_asked_for_w54() {
        let mut h = crate::scenario::Harness::new();
        let ids = [0, 1].map(|n| crate::dialogs_weld::tests::tee_weld(&mut h.app, n));
        h.app.session.doc_mut().name = "Frame".into();
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            assert_eq!(extensions, ["csv", "json"]);
            Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))
        }));
        let write = |h: &mut crate::scenario::Harness, target: &Target, label: &str| {
            let item = entries(&h.app, target).into_iter().find(|i| i.label == label).unwrap();
            run_item(&mut h.app, &item, egui::Pos2::ZERO);
            h.frames(3);
            h.settle();
        };
        let folder = Target::Folder { component: 0, folder: "welds".into(), scope: "c0".into() };
        for (label, file, columns) in [
            ("Weld List…", "Frame-welds.csv", ["id", "number"]),
            ("Inspection Sheet…", "Frame-inspection.csv", ["design", "id"]),
            ("Filler List…", "Frame-filler.csv", ["process", "filler"]),
            ("Test Lots…", "Frame-test-lots.csv", ["wps", "execution_class"]),
            ("Weld Table…", "Frame-weld-table.csv", ["number", "label"]),
        ] {
            write(&mut h, &folder, label);
            let text = std::fs::read_to_string(h.dir.join(file)).unwrap();
            assert!(text.starts_with(&format!("\u{feff}\"{}\",\"{}\"", columns[0], columns[1])), "{label}: {text}");
        }
        // JSON by the ending chosen; of the two welds only the one the menu is on
        let one = h.dir.join("one.json").to_string_lossy().into_owned();
        let chosen = one.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        write(&mut h, &Target::Weld { id: ids[1] }, "Weld List…");
        let list: Value = serde_json::from_str(&std::fs::read_to_string(&one).unwrap()).unwrap();
        let listed: Vec<_> = list["welds"].as_array().unwrap().iter().map(|weld| weld["id"].as_u64()).collect();
        assert_eq!(listed, [Some(ids[1])]);
    }

    /// H35: a component's menu has all four lists, each of the welds in it alone: of two fillets the second is in Cart.
    #[test]
    fn a_component_has_every_weld_list_h35() {
        let mut h = crate::scenario::Harness::new();
        crate::dialogs_weld::tests::tee_weld(&mut h.app, 0);
        h.app.run("component.create", json!({"name":"Cart"})).unwrap();
        let inside = crate::dialogs_weld::tests::tee_weld(&mut h.app, 1);
        let file = h.dir.join("cart.json").to_string_lossy().into_owned();
        let chosen = file.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        let folder = Target::Folder { component: 0, folder: "welds".into(), scope: "c0".into() };
        let of_cart = |item: &Item| item.id.starts_with("ui.group.export_welds_component_");
        let cart = entries(&h.app, &folder).into_iter().find(of_cart).expect("Cart's lists");
        run_item(&mut h.app, &cart.children[0], egui::Pos2::ZERO);
        h.frames(3);
        h.settle();
        let list: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let listed: Vec<_> = list["welds"].as_array().unwrap().iter().map(|weld| weld["id"].as_u64()).collect();
        assert_eq!(listed, [Some(inside)]);
    }

    /// H62: narrowed twice. Three fillets that all build, the last in Cart: Cart's own Status menu lists that one alone. Of
    /// the first and the last picked, only the first with process 135: their menu's 135 lists the first, not the second,
    /// which has that process too. One weld picked has no such menus.
    #[test]
    fn a_list_is_narrowed_by_two_things_at_once_h62() {
        let mut h = crate::scenario::Harness::new();
        let [first, second] = [0, 1].map(|n| crate::dialogs_weld::tests::tee_weld(&mut h.app, n));
        h.app.run("component.create", json!({"name":"Cart"})).unwrap();
        let inside = crate::dialogs_weld::tests::tee_weld(&mut h.app, 2);
        for w in &mut h.app.session.doc_mut().welds {
            w.settings.process = (w.id != inside).then(|| "135".to_owned());
        }
        let file = h.dir.join("twice.json").to_string_lossy().into_owned();
        let chosen = file.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        fn found<'a>(items: &'a [Item], is: &dyn Fn(&Item) -> bool) -> Option<&'a Item> {
            items.iter().find_map(|item| if is(item) { Some(item) } else { found(&item.children, is) })
        }
        let all = [item(&h.app, None)];
        let cart = found(&all, &|i| i.id.starts_with("ui.group.export_welds_component_")).expect("Cart's lists");
        let picked = [item(&h.app, Some(&[first, inside]))];
        for (menu, label, want) in [(std::slice::from_ref(cart), "Built", inside), (&picked[..], "135", first)] {
            let list = found(menu, &|i| i.label == label).unwrap_or_else(|| panic!("{label}"));
            run_item(&mut h.app, list, egui::Pos2::ZERO);
            h.frames(3);
            h.settle();
            let list: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            let listed: Vec<_> = list["welds"].as_array().unwrap().iter().filter_map(|weld| weld["id"].as_u64()).collect();
            assert_eq!(listed, [want], "{label}");
        }
        let one = [item(&h.app, Some(&[second]))];
        assert!(found(&one, &|i| i.id.starts_with("ui.group.export_welds_")).is_none());
    }

    /// H62: what a component's list leaves out is said after the export, not in the command's reply alone.
    #[test]
    fn a_weld_in_no_component_is_named_after_the_export_h62() {
        let mut h = crate::scenario::Harness::new();
        crate::toolbar::exported(&mut h.app, "cart.csv", &json!({ "param_warnings": ["on no body: W2"] }), false);
        let said = h.app.status.as_ref().map(|(text, ..)| text.clone()).unwrap_or_default();
        assert!(said.contains("cart.csv") && said.contains("W2"), "{said}");
    }

    /// W54: the folder's menu writes the list with its status columns filled, of one process alone, and of the welds that
    /// build or do not. Two fillets, the first with process 135: no Type to choose there, and no component; a picked
    /// weld's menu narrows no further.
    #[test]
    fn the_weld_list_is_narrowed_from_the_welds_folder_w54() {
        let mut h = crate::scenario::Harness::new();
        let ids = [0, 1].map(|n| crate::dialogs_weld::tests::tee_weld(&mut h.app, n));
        for w in &mut h.app.session.doc_mut().welds {
            w.settings.process = (w.id == ids[0]).then(|| "135".to_owned());
        }
        let file = h.dir.join("narrowed.json").to_string_lossy().into_owned();
        let chosen = file.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        let folder = Target::Folder { component: 0, folder: "welds".into(), scope: "c0".into() };
        let all = ids.to_vec();
        for (label, want, status) in [
            ("Weld List with Status…", all.clone(), Some("built")),
            ("135", vec![ids[0]], None),
            ("Built", all, Some("built")),
            ("Not Built", Vec::new(), None),
        ] {
            let item = entries(&h.app, &folder).into_iter().find(|i| i.label == label).unwrap_or_else(|| panic!("{label}"));
            run_item(&mut h.app, &item, egui::Pos2::ZERO);
            h.frames(3);
            h.settle();
            let list: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
            let welds = list["welds"].as_array().unwrap();
            assert_eq!(welds.iter().filter_map(|weld| weld["id"].as_u64()).collect::<Vec<_>>(), want, "{label}");
            assert!(welds.iter().all(|weld| weld["status"].as_str() == status), "{label}: {list}");
        }
        let has = |target: &Target, id: &str| entries(&h.app, target).iter().any(|i| i.id == id);
        assert!(has(&folder, "ui.group.export_welds_status") && !has(&folder, "ui.group.export_welds_type"));
        assert!(!has(&folder, "ui.group.export_welds_component"));
        assert!(!has(&Target::Weld { id: ids[1] }, "ui.group.export_welds_status"));
    }
}
