use serde_json::{Value, json};

use super::tests::{entry, listed};
use super::*;

/// A list of shafts and pivots: a pivot has a tip, a shaft none. Two items to start with.
fn list_schema(kinds: bool) -> Value {
    let mut sections = json!({"type":"array","title":"Sections","minItems":1,"maxItems":4,
        "x-solidcraft-item-title":"{kind} {length} mm",
        "items":{"type":"object","required":["kind","length"],"properties":{
            "kind":{"type":"string","title":"Kind","enum":["shaft","pivot"],"default":"shaft"},
            "length":{"type":"number","title":"Length","default":1.0,"minimum":0.1},
            "tip":{"type":"string","title":"Tip","enum":["flat","round"],"default":"flat","x-solidcraft-visible-when":{"field":"kind","eq":"pivot"}}}},
        "default":[{"kind":"pivot","length":0.4,"tip":"round"},{"kind":"shaft","length":2.0}]});
    if kinds {
        sections["x-solidcraft-item-kind"] = json!("kind");
    }
    json!({"type":"object","required":["sections"],"properties":{"sections":sections}})
}

fn rows(fields: &mut [(Field, Input)]) -> &mut Vec<Row> {
    let Some((_, Input::List(rows))) = fields.iter_mut().find(|(f, _)| f.key == "sections") else { panic!("no list") };
    rows
}

#[test]
fn a_list_of_objects_is_a_list_field_whose_items_are_forms() {
    let mut fields = form(&list_schema(true)).expect("a list of objects is drawn");
    let (field, _) = &fields[0];
    let Kind::List { item, min, max, kind, .. } = &field.kind else { panic!("{:?}", field.kind) };
    assert_eq!((*min, *max, kind.as_deref()), (1, Some(4), Some("kind")));
    assert_eq!(item.iter().map(|(f, _)| f.key.as_str()).collect::<Vec<_>>(), ["kind", "length", "tip"]);
    // Each item sends its visible fields: the shaft has no tip.
    assert_eq!(params(&fields).unwrap(), json!({"sections":[{"kind":"pivot","length":0.4,"tip":"round"},{"kind":"shaft","length":2.0}]}));
    let titles: Vec<String> = rows(&mut fields).iter().enumerate().map(|(i, row)| row_title(Some("{kind} {length} mm"), None, i, row)).collect();
    assert_eq!(titles, ["1  pivot 0.4 mm", "2  shaft 2 mm"]);
    // Stored and default items start folded; an added one opens.
    assert!(rows(&mut fields).iter().all(|row| !row.added));
    // A problem in an item is said with its number.
    let second = &mut rows(&mut fields)[1];
    let (_, length) = second.fields.iter_mut().find(|(f, _)| f.key == "length").unwrap();
    *length = Input::Typed("long".into());
    assert_eq!(params(&fields), Err(Problem::Invalid("Sections 2: Length".into())));
    // Fewer items than `minItems` is refused.
    rows(&mut fields).clear();
    assert_eq!(params(&fields), Err(Problem::Invalid("Sections".into())));
}

#[test]
fn a_stored_list_fills_its_items_and_keeps_their_order() {
    let mut fields = form(&list_schema(false)).unwrap();
    let (field, _) = &fields[0];
    let stored = json!([{"kind":"shaft","length":3.0},{"kind":"pivot","length":0.2,"tip":"flat"},{"kind":"shaft","length":1.5}]);
    let input = stored_input(field, &stored).expect("a stored list");
    fields[0].1 = input;
    assert_eq!(params(&fields).unwrap(), json!({ "sections": stored }));
    assert_eq!(input_value(&fields[0].0, &fields[0].1), Some(stored), "an edit form and a hook see the same items");
    let ids: Vec<u64> = rows(&mut fields).iter().map(|row| row.id).collect();
    assert!(ids.windows(2).all(|w| w[0] != w[1]), "each item has its own id");
}

#[test]
fn lists_the_dialog_cannot_draw_leave_the_entry_to_the_agent() {
    let with = |change: &dyn Fn(&mut Value)| {
        let mut schema = list_schema(true);
        change(&mut schema["properties"]["sections"]);
        form(&schema)
    };
    assert!(with(&|_| ()).is_some());
    assert!(with(&|s| s["maxItems"] = json!(0)).is_none(), "fewer allowed than required");
    assert!(with(&|s| s["x-solidcraft-item-kind"] = json!("length")).is_none(), "the kind is a choice");
    assert!(with(&|s| s["uniqueItems"] = json!(true)).is_none(), "a constraint the dialog does not check");
    assert!(
        with(&|s| s["items"]["properties"]["faces"] =
            json!({"type":"array","x-solidcraft-selection":{"version":1,"accept":["face"]},"items":{"type":"object"}}))
        .is_none(),
        "no picks in an item"
    );
    assert!(
        with(&|s| s["items"]["properties"]["rows"] = json!({"type":"array","items":{"type":"object","properties":{"n":{"type":"integer"}}}}))
            .is_none(),
        "no lists in a list"
    );
}

fn list_plugin() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    // Tall enough for every box open at once: nothing scrolls out of reach.
    h.call("ui.resize", json!({"width":1600,"height":1800}));
    let mut arbor = entry("arbor", "edit", json!([]));
    arbor.input_schema = list_schema(false);
    h.app.plugin_menu.listed = vec![listed("watch", vec![arbor])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
    h.frames(2);
    h
}

fn sent(h: &crate::scenario::Harness) -> Vec<(String, f64)> {
    let sent = h.app.plugin_menu.dialog().unwrap().ready(&h.app).expect("the list is complete");
    sent["sections"].as_array().unwrap().iter().map(|s| (s["kind"].as_str().unwrap().to_owned(), s["length"].as_f64().unwrap())).collect()
}

#[test]
fn boxes_start_folded_add_opens_one_and_items_move_and_go() {
    let mut h = list_plugin();
    let shown = |name: &str| crate::scenario::handle_at(name).is_some();
    crate::scenario::clear_handles();
    h.frames(2);
    assert!(shown("plugin_dialog:list:sections:0:remove"), "each box has its bin");
    assert!(!shown("plugin_dialog:list:sections:0:up") && !shown("plugin_dialog:list:sections:1:down"), "the boxes start folded");
    h.step(&json!({"click":{"handle":"plugin_dialog:list:sections:add"}})).unwrap();
    h.frames(2);
    assert_eq!(sent(&h), [("pivot".into(), 0.4), ("shaft".into(), 2.0), ("shaft".into(), 1.0)], "a new item at its defaults");
    assert!(shown("plugin_dialog:list:sections:2:up"), "the added box is open");
    // Up: the new shaft goes before the old one.
    h.step(&json!({"click":{"handle":"plugin_dialog:list:sections:2:up"}})).unwrap();
    h.frames(2);
    assert_eq!(sent(&h), [("pivot".into(), 0.4), ("shaft".into(), 1.0), ("shaft".into(), 2.0)]);
    assert!(shown("plugin_dialog:list:sections:1:up"), "the box stays open where it moved");
    // The handles a frame draws, not ones left from before the move.
    crate::scenario::clear_handles();
    h.frames(2);
    assert!(shown("plugin_dialog:list:sections:0:remove"), "the first box's bin is drawn");
    h.step(&json!({"click":{"handle":"plugin_dialog:list:sections:0:remove"}})).unwrap();
    h.frames(2);
    assert_eq!(sent(&h), [("shaft".into(), 1.0), ("shaft".into(), 2.0)]);
}
