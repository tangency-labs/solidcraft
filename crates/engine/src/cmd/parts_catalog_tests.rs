//! Property classes, finish, supplier and catalog part number of `parts.insert` (#24215).

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute("parts.insert", &p) {
        Ok(v) => panic!("{p} should be refused, got {v}"),
        Err(e) => e.to_string(),
    }
}

fn material_of(s: &Session, comp: u64) -> String {
    let Some(body) = s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == comp).map(|b| b.name.clone()) else {
        panic!("the part has no body")
    };
    s.doc.body_material(&body)
}

fn component(s: &Session, comp: u64) -> &solidcraft_doc::Component {
    let Some(c) = s.doc.components.iter().find(|c| c.id == comp) else { panic!("no component {comp}") };
    c
}

fn class_of(s: &Session, comp: u64) -> Option<String> {
    super::part_property(s, comp, "property_class")
}

fn id_of(out: &Value) -> u64 {
    out["component"].as_u64().unwrap_or(0)
}

#[test]
fn stainless_classes_are_kept_and_pick_stainless_steel() {
    let mut s = Session::default();
    let a2 = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8", "length": 30, "property_class": "A2-70"}));
    assert_eq!(material_of(&s, id_of(&a2)), "Stainless Steel");
    assert_eq!(class_of(&s, id_of(&a2)).as_deref(), Some("A2-70"));
    assert_eq!(a2["property_class"], "A2-70", "{a2}");
    assert!(!component(&s, id_of(&a2)).properties.contains_key("property_class"), "only the part property is stored");
    assert!(a2.get("param_warnings").is_none(), "{a2}");

    // Any spelling of the class is kept in the standard's; nuts take it too.
    let a4 = run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M8", "property_class": " a4-80 "}));
    assert_eq!(material_of(&s, id_of(&a4)), "Stainless Steel");
    assert_eq!(class_of(&s, id_of(&a4)).as_deref(), Some("A4-80"));
    assert_eq!(a4["property_class"], "A4-80", "{a4}");

    // A material given stays (and is said to contradict the class); a carbon steel class changes
    // nothing but the property.
    let brass =
        run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8", "length": 30, "property_class": "A4-80", "material": "Brass"}));
    assert_eq!(material_of(&s, id_of(&brass)), "Brass");
    let steel = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8", "length": 30, "property_class": "8.8"}));
    assert_eq!(material_of(&s, id_of(&steel)), "Steel");
    assert_eq!(class_of(&s, id_of(&steel)).as_deref(), Some("8.8"));
    let nut = run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M8", "property_class": "8"}));
    assert_eq!(class_of(&s, id_of(&nut)).as_deref(), Some("8"));
    assert_eq!(nut["property_class"], "8", "{nut}");

    let odd = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8", "length": 30, "property_class": "A2-70", "material": "Steel"}));
    assert_eq!(odd["param_warnings"].as_array().map(Vec::len), Some(1), "{odd}");
    let odd = run(
        &mut s,
        "parts.insert",
        json!({"family": "hex_bolt", "size": "M8", "length": 30, "property_class": "8.8", "material": "Stainless Steel"}),
    );
    assert_eq!(odd["param_warnings"].as_array().map(Vec::len), Some(1), "{odd}");
}

#[test]
fn a_class_must_suit_the_family_and_be_known() {
    let mut s = Session::default();
    for class in [json!("A2-99"), json!("9.9"), json!(8.8)] {
        let e = refused(&mut s, json!({"family": "hex_bolt", "size": "M6", "property_class": class}));
        assert!(e.contains("property_class"), "{e}");
    }
    let e = refused(&mut s, json!({"family": "hex_bolt", "size": "M6", "property_class": "  "}));
    assert!(e.contains("must not be empty"), "{e}");
    let e = refused(&mut s, json!({"family": "hex_bolt", "size": "M6", "property_class": 5}));
    assert!(e.contains("must be text"), "{e}");
    // A nut has the ISO 898-2 classes, a bolt the ISO 898-1 ones.
    let e = refused(&mut s, json!({"family": "hex_nut", "size": "M6", "property_class": "8.8"}));
    assert!(e.contains("ISO 898-2"), "{e}");
    let e = refused(&mut s, json!({"family": "hex_bolt", "size": "M6", "property_class": "8"}));
    assert!(e.contains("ISO 898-1"), "{e}");
    // The other families have none.
    for (family, size, label) in
        [("washer", "M6", "washer"), ("set_screw", "M6", "set screw"), ("dowel_pin", "6", "dowel pin"), ("bearing", "608", "bearing")]
    {
        for class in ["8.8", "A2-70"] {
            let e = refused(&mut s, json!({"family": family, "size": size, "property_class": class}));
            assert!(e.contains(&format!("a {label} has no `property_class`")), "{e}");
        }
    }
    assert!(s.doc.components.is_empty(), "a refused insert makes nothing");
}

#[test]
fn the_class_makes_two_bom_rows_and_resize_keeps_it() {
    let mut s = Session::default();
    let a2 = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8", "length": 30, "property_class": "A2-70"}));
    let carbon = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8", "length": 30, "property_class": "8.8"}));
    let plain = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8", "length": 30}));
    let number = |s: &Session, out: &Value| component(s, id_of(out)).metadata.part_number().unwrap_or_default().to_string();
    let (a2_number, plain_number) = (number(&s, &a2), number(&s, &plain));
    assert!(a2_number.ends_with(" - A2-70"), "{a2_number}");
    assert!(number(&s, &carbon).ends_with(" - 8.8"));
    assert!(!plain_number.contains(" - "), "{plain_number}: unset class leaves the number alone");
    assert!(component(&s, id_of(&a2)).metadata.description().is_some_and(|d| d.ends_with(" A2-70")));

    let bom = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(bom["rows"].as_array().map(Vec::len), Some(3), "{bom}");

    // The suffix follows the size.
    run(&mut s, "parts.resize", json!({"component": id_of(&a2), "length": 40}));
    let resized = number(&s, &a2);
    assert!(resized.ends_with(" - A2-70") && resized != a2_number, "{resized}");
}

#[test]
fn resizing_drops_the_catalog_number_it_outgrew() {
    let mut s = Session::default();
    let out = run(
        &mut s,
        "parts.insert",
        json!({"family": "hex_bolt", "size": "M8", "length": 30, "property_class": "A2-70", "finish": "passivated", "supplier": "Acme", "catalog_part_number": "AC-1"}),
    );
    let comp = id_of(&out);
    // The same size changes nothing.
    let same = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8"}));
    assert!(same.get("param_warnings").is_none(), "{same}");
    assert!(component(&s, comp).properties.contains_key("catalog_part_number"));

    let r = run(&mut s, "parts.resize", json!({"component": comp, "size": "M10"}));
    assert_eq!(r["param_warnings"], json!(["catalog_part_number removed: it named the old size"]), "{r}");
    let c = component(&s, comp);
    assert!(!c.properties.contains_key("catalog_part_number"));
    assert!(!c.properties.contains_key("property_class"));
    assert_eq!(c.properties.get("supplier").map(String::as_str), Some("Acme"));
    assert_eq!(c.metadata.finish(), Some("passivated"));
    assert_eq!(class_of(&s, comp).as_deref(), Some("A2-70"));
}

#[test]
fn finish_supplier_and_catalog_number_are_kept_and_listed_in_the_bom() {
    let mut s = Session::default();
    let out = run(
        &mut s,
        "parts.insert",
        json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16, "finish": " black oxide ", "supplier": "Acme Fasteners", "catalog_part_number": "AF-4762-M5x16"}),
    );
    let c = component(&s, id_of(&out));
    assert_eq!(c.metadata.finish(), Some("black oxide"));
    assert_eq!(c.properties.get("supplier").map(String::as_str), Some("Acme Fasteners"));
    assert_eq!(c.properties.get("catalog_part_number").map(String::as_str), Some("AF-4762-M5x16"));
    assert!(!c.properties.contains_key("property_class"));
    assert_eq!(class_of(&s, id_of(&out)), None);

    let bom = run(&mut s, "assembly.bom", json!({}));
    let Some(rows) = bom["rows"].as_array() else { panic!("rows missing") };
    assert_eq!(rows.len(), 1, "{bom}");
    assert_eq!(rows[0]["finish"], "black oxide", "{bom}");
    assert_eq!(rows[0]["properties"]["supplier"], "Acme Fasteners", "{bom}");
    assert_eq!(rows[0]["properties"]["catalog_part_number"], "AF-4762-M5x16", "{bom}");
}

#[test]
fn several_holes_write_the_metadata_once_on_the_shared_definition() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [10, 15, 10], "diameter": 6.4}));
    run(&mut s, "solid.hole", json!({"position": [30, 15, 10], "diameter": 6.4}));
    let out = run(
        &mut s,
        "parts.insert",
        json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": [[13.2, 15.0, 10.0], [33.2, 15.0, 10.0]], "finish": "zinc", "supplier": "Acme"}),
    );
    assert_eq!(out["occurrences"].as_array().map(Vec::len), Some(2), "{out}");
    let c = component(&s, id_of(&out));
    assert_eq!(c.metadata.finish(), Some("zinc"));
    assert_eq!(c.properties.get("supplier").map(String::as_str), Some("Acme"));
    assert_eq!(s.doc.components.iter().filter(|c| c.properties.contains_key("supplier")).count(), 1, "one definition holds it");
    let bom = run(&mut s, "assembly.bom", json!({}));
    let Some(rows) = bom["rows"].as_array() else { panic!("rows missing") };
    let Some(row) = rows.iter().find(|r| r["finish"] == "zinc") else { panic!("no zinc row: {bom}") };
    assert_eq!(row["count"], 2, "{bom}");
    assert_eq!(row["properties"]["supplier"], "Acme", "{bom}");
}

#[test]
fn bad_finish_supplier_and_catalog_text_is_refused() {
    let mut s = Session::default();
    let long = "x".repeat(201);
    for key in ["finish", "supplier", "catalog_part_number"] {
        for value in [json!("   "), json!(""), json!(long), json!(5), json!("two\nlines")] {
            let e = refused(&mut s, json!({"family": "hex_nut", "size": "M6", key: value}));
            assert!(e.contains(key), "{e}");
        }
        // The longest text is fine, and so is null (as left out).
        run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M6", key: "y".repeat(200)}));
        run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M6", key: Value::Null}));
    }
}

#[test]
fn without_them_nothing_is_written() {
    let mut s = Session::default();
    let out = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8", "length": 30}));
    let comp = id_of(&out);
    let c = component(&s, comp);
    assert!(c.properties.is_empty(), "{:?}", c.properties);
    assert_eq!(c.metadata.finish(), None);
    assert_eq!(c.metadata.0.keys().map(String::as_str).collect::<Vec<_>>(), ["description", "part_number"]);
    assert_eq!(material_of(&s, comp), "Steel");
    let keys: Vec<&String> = out.as_object().map(|o| o.keys().collect()).unwrap_or_default();
    for key in ["property_class", "finish", "supplier", "catalog_part_number", "param_warnings"] {
        assert!(!keys.iter().any(|k| *k == key), "{out}");
    }
}

#[test]
fn resize_with_equivalent_size_spelling_keeps_catalog_number() {
    let mut s = Session::default();
    let out = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8", "length": 30, "catalog_part_number": "BOLT-M8-30"}));
    let comp = id_of(&out);
    if let Some(part) = s.doc_mut().parts.get_mut(&comp) {
        part.size = "m8".into();
    }
    let resized = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8", "length": 30}));
    assert!(resized.get("param_warnings").is_none(), "{resized}");
    assert_eq!(component(&s, comp).properties.get("catalog_part_number").map(String::as_str), Some("BOLT-M8-30"));

    let changed = run(&mut s, "parts.resize", json!({"component": comp, "size": "M10", "length": 30}));
    assert!(changed["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{changed}");
    assert!(!component(&s, comp).properties.contains_key("catalog_part_number"));
}
