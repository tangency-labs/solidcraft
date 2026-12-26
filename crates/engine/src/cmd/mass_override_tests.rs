//! `apply_overrides` on the mass and properties commands (#24248): the mass values saved with
//! `component.physical_override` counted by `assembly.mass_properties`, `component.properties`,
//! `occurrence.properties`, `assembly.bom` and `motion.simulate`; replace and add; the centre of
//! mass and inertia; a linked child's override at two levels; provenance; the equivalent density;
//! what a total leaves out; a STEP insert with a catalogue mass; and that a call without the flag
//! answers as it always did.

use std::path::PathBuf;

use serde_json::{Value, json};
use solidcraft_doc::OverrideSource;
use solidcraft_geom::inertia::Tensor3 as Tensor;

use crate::Session;
use crate::schema::tests::conforms;
use crate::schema::{input_schema_for, output_schema_for};

fn run(s: &mut Session, cmd: &str, params: Value) -> Value {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn near(actual: f64, expected: f64, rel: f64) {
    assert!((actual - expected).abs() <= rel * expected.abs().max(1e-9), "{actual} != {expected} (rel {rel})");
}

fn tensor(v: &Value) -> Tensor {
    let mut t = [[0.0; 3]; 3];
    for (i, row) in t.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = num(&v[i][j]);
        }
    }
    t
}

fn diag(t: &Tensor, expected: [f64; 3], rel: f64) {
    let scale = expected.iter().fold(0.0f64, |a, b| a.max(b.abs()));
    for i in 0..3 {
        near(t[i][i], expected[i], rel);
        for j in 0..3 {
            if i != j {
                assert!(t[i][j].abs() <= rel * scale, "off-diagonal [{i}][{j}] = {} in {t:?}", t[i][j]);
            }
        }
    }
}

fn box_inertia(m: f64, [a, b, c]: [f64; 3]) -> [f64; 3] {
    [m / 12.0 * (b * b + c * c), m / 12.0 * (a * a + c * c), m / 12.0 * (a * a + b * b)]
}

/// A component (not grounded) holding a box of `material`; its id, its occurrence and the body.
fn block(s: &mut Session, name: &str, size: [f64; 3], material: Option<&str>) -> (u64, u64, String) {
    run(s, "component.activate", json!({"component": "root"}));
    let c = run(s, "component.create", json!({"name": name, "grounded": false}));
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2]}));
    let body = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap_or_default();
    if let Some(material) = material {
        run(s, "material.assign", json!({"bodies": [body], "material": material}));
    }
    (c["component"].as_u64().unwrap_or(0), c["occurrence"].as_u64().unwrap_or(0), body)
}

fn occurrence(r: &Value, id: u64) -> &Value {
    r["occurrences"].as_array().and_then(|a| a.iter().find(|o| o["occurrence"] == id)).unwrap_or_else(|| panic!("no occurrence {id} in {r}"))
}

fn of_component(r: &Value, component: u64) -> &Value {
    r["occurrences"]
        .as_array()
        .and_then(|a| a.iter().find(|o| o["component"] == component))
        .unwrap_or_else(|| panic!("no component {component} in {r}"))
}

fn folder(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-mass-override-{case}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn apply() -> Value {
    json!({"apply_overrides": true})
}

#[test]
fn without_the_flag_a_saved_override_changes_no_reply() {
    let mut s = Session::default();
    let (c, occ, _) = block(&mut s, "Block", [10.0, 20.0, 30.0], Some("Steel"));
    let mass_before = run(&mut s, "assembly.mass_properties", json!({}));
    let properties_before = run(&mut s, "component.properties", json!({"component": c}));
    let bom_before = run(&mut s, "assembly.bom", json!({"mass": true}));
    run(&mut s, "component.physical_override", json!({"component": c, "mass": 5.0, "source": "catalogue", "reference": "ACME-1"}));
    let mass_after = run(&mut s, "assembly.mass_properties", json!({}));
    assert_eq!(mass_before, mass_after, "the default reply is the bodies' alone, as before");
    assert_eq!(mass_before, run(&mut s, "assembly.mass_properties", json!({"apply_overrides": false})));
    assert_eq!(mass_before, run(&mut s, "assembly.mass_properties", json!({"apply_overrides": null})));
    let properties_after = run(&mut s, "component.properties", json!({"component": c}));
    assert_eq!(properties_before["total"], properties_after["total"]);
    assert_eq!(properties_before["bodies"], properties_after["bodies"]);
    assert_eq!(bom_before, run(&mut s, "assembly.bom", json!({"mass": true})));
    assert_eq!(bom_before, run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": false})));
    let occurrence_properties = run(&mut s, "occurrence.properties", json!({"occurrence": occ}));
    assert_eq!(occurrence_properties["total"]["mass_g"], properties_before["total"]["mass_g"]);
    for key in ["mass_override", "mass_complete", "incomplete_mass_bodies"] {
        assert!(occurrence(&mass_after, occ).get(key).is_none() && mass_after.get(key).is_none(), "{key} in {mass_after}");
    }
    // A flag that is not a boolean is refused.
    assert!(s.execute("assembly.mass_properties", &json!({"apply_overrides": "yes"})).is_err());
    assert!(s.execute("component.properties", &json!({"component": c, "apply_overrides": 1})).is_err());
}

#[test]
fn a_design_that_is_complete_answers_the_same_with_the_flag() {
    let mut s = Session::default();
    block(&mut s, "Block", [10.0, 20.0, 30.0], Some("Steel"));
    let plain = run(&mut s, "assembly.mass_properties", json!({}));
    let flagged = run(&mut s, "assembly.mass_properties", apply());
    assert_eq!(plain, flagged, "no override and nothing left out: not a key more");
    let properties = run(&mut s, "component.properties", json!({}));
    let properties_flagged = run(&mut s, "component.properties", apply());
    assert_eq!(properties, properties_flagged);
}

#[test]
fn replace_counts_the_saved_mass_with_the_bodies_centre_and_scaled_inertia() {
    let mut s = Session::default();
    let (c, occ, _) = block(&mut s, "Block", [10.0, 20.0, 30.0], Some("Steel"));
    run(&mut s, "component.physical_override", json!({"component": c, "mass": 5.0}));
    let r = run(&mut s, "assembly.mass_properties", apply());
    let o = occurrence(&r, occ);
    let mass = &o["mass"];
    near(num(&mass["mass_kg"]), 5.0, 1e-12);
    for (k, centre) in [5.0, 10.0, 15.0].iter().enumerate() {
        near(num(&mass["center_of_mass_mm"][k]), *centre, 1e-9);
    }
    diag(&tensor(&mass["inertia_world_kg_mm2"]), box_inertia(5.0, [10.0, 20.0, 30.0]), 1e-9);
    assert_eq!(o["mass_override"], json!({"mode": "replace"}));
    // The group is weighed by it too.
    let group = &r["groups"][o["group"].as_u64().unwrap_or(0) as usize];
    near(num(&group["mass"]["mass_kg"]), 5.0, 1e-12);
    // The bodies are listed as they are measured.
    assert_eq!(o["bodies"][0]["closed"], true);
    // Properties and the other mass reports count it the same way.
    let p = run(&mut s, "component.properties", json!({"component": c, "apply_overrides": true}));
    near(num(&p["total"]["mass_g"]), 5000.0, 1e-12);
    let q = run(&mut s, "occurrence.properties", json!({"occurrence": occ, "apply_overrides": true}));
    near(num(&q["total"]["mass_g"]), 5000.0, 1e-12);
    let bom = run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true}));
    near(num(&bom["total_mass_g"]), 5000.0, 1e-12);
    near(num(&bom["rows"][0]["mass_g"]), 5000.0, 1e-12);
}

#[test]
fn replace_takes_the_saved_centre_of_mass_and_inertia() {
    let mut s = Session::default();
    let (c, occ, _) = block(&mut s, "Block", [10.0, 20.0, 30.0], Some("Steel"));
    run(&mut s, "component.physical_override", json!({"component": c, "mass": 2.0, "com": [1, 2, 3], "inertia": [0.1, 0.2, 0.3, 0, 0, 0]}));
    let r = run(&mut s, "assembly.mass_properties", apply());
    let mass = &occurrence(&r, occ)["mass"];
    near(num(&mass["mass_kg"]), 2.0, 1e-12);
    for (k, centre) in [1.0, 2.0, 3.0].iter().enumerate() {
        near(num(&mass["center_of_mass_mm"][k]), *centre, 1e-9);
        near(num(&mass["center_of_mass_local_mm"][k]), *centre, 1e-9);
    }
    // kg m² to kg mm².
    diag(&tensor(&mass["inertia_world_kg_mm2"]), [1e5, 2e5, 3e5], 1e-9);
    diag(&tensor(&mass["inertia_local_kg_mm2"]), [1e5, 2e5, 3e5], 1e-9);
    // component.properties: grams and g·mm².
    let p = run(&mut s, "component.properties", json!({"component": c, "apply_overrides": true}));
    near(num(&p["total"]["mass_g"]), 2000.0, 1e-12);
    for (k, centre) in [1.0, 2.0, 3.0].iter().enumerate() {
        near(num(&p["total"]["center_of_mass"][k]), *centre, 1e-9);
    }
    diag(&tensor(&p["total"]["inertia_g_mm2"]), [1e8, 2e8, 3e8], 1e-9);
    // A placement that turns the component turns the saved tensor with it.
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "axis": [0, 0, 1], "angle": "90 deg", "translate": [100, 0, 0], "capture": false}));
    let turned = run(&mut s, "assembly.mass_properties", apply());
    let mass = &occurrence(&turned, occ)["mass"];
    diag(&tensor(&mass["inertia_world_kg_mm2"]), [2e5, 1e5, 3e5], 1e-9);
    diag(&tensor(&mass["inertia_local_kg_mm2"]), [1e5, 2e5, 3e5], 1e-9);
    // The centre follows the turn and the move: (1, 2, 3) becomes (-2, 1, 3), then 100 along x.
    near(num(&mass["center_of_mass_mm"][0]), 98.0, 1e-9);
    near(num(&mass["center_of_mass_mm"][1]), 1.0, 1e-9);
    near(num(&mass["center_of_mass_mm"][2]), 3.0, 1e-9);
}

#[test]
fn add_comes_on_top_of_the_bodies() {
    let mut s = Session::default();
    let (c, occ, body) = block(&mut s, "Block", [10.0, 20.0, 30.0], Some("Steel"));
    let m = 6000.0 * s.doc.density(&body) * 1e-6;
    // A cable's 2 kg, 30 mm along x from the block's centre.
    run(&mut s, "component.physical_override", json!({"component": c, "mass": 2.0, "mode": "add", "com": [35, 10, 15]}));
    // An addition leaves the replacing slot empty: robot exports read it from the note.
    let component = s.doc.components.iter().find(|x| x.id == c).unwrap();
    assert!(component.physical_override.is_none());
    assert_eq!(component.physical_note.as_ref().and_then(|n| n.addition).map(|o| o.mass), Some(2.0));
    let r = run(&mut s, "assembly.mass_properties", apply());
    let o = occurrence(&r, occ);
    let mass = &o["mass"];
    near(num(&mass["mass_kg"]), m + 2.0, 1e-9);
    near(num(&mass["center_of_mass_mm"][0]), (5.0 * m + 35.0 * 2.0) / (m + 2.0), 1e-9);
    near(num(&mass["center_of_mass_mm"][1]), 10.0, 1e-9);
    // The shift is along x: about x nothing is added, about y and z the parallel-axis terms are.
    let own = box_inertia(m, [10.0, 20.0, 30.0]);
    let cx = (5.0 * m + 35.0 * 2.0) / (m + 2.0);
    let (own_arm, added_arm) = (cx - 5.0, 35.0 - cx);
    let shift = m * own_arm * own_arm + 2.0 * added_arm * added_arm;
    diag(&tensor(&mass["inertia_world_kg_mm2"]), [own[0], own[1] + shift, own[2] + shift], 1e-9);
    assert_eq!(o["mass_override"]["mode"], "add");
    let p = run(&mut s, "component.properties", json!({"component": c, "apply_overrides": true}));
    near(num(&p["total"]["mass_g"]), (m + 2.0) * 1000.0, 1e-9);
    assert_eq!(p["physical_override"]["mode"], "add");
    let bom = run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true}));
    near(num(&bom["total_mass_g"]), (m + 2.0) * 1000.0, 1e-9);
    // Back to a replacement: the addition goes.
    run(&mut s, "component.physical_override", json!({"component": c, "mass": 4.0}));
    let component = s.doc.components.iter().find(|x| x.id == c).unwrap();
    assert!(component.physical_note.is_none());
    assert_eq!(component.physical_override.map(|o| o.mass), Some(4.0));
    // An addition without a mass, or fitted to a density, is refused.
    assert!(s.execute("component.physical_override", &json!({"component": c, "mode": "add"})).is_err());
    assert!(s.execute("component.physical_override", &json!({"component": c, "mass": 1.0, "mode": "add", "fit_density": true})).is_err());
    assert!(s.execute("component.physical_override", &json!({"component": c, "mass": 1.0, "mode": "sum"})).is_err());
}

#[test]
fn a_linked_childs_override_counts_at_two_levels() {
    let dir = folder("linked");
    let file = dir.join("child.solidcraft");
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut source, "material.assign", json!({"bodies": ["Cube"], "material": "Steel"}));
    run(&mut source, "file.save", json!({"path": file}));
    let mut s = Session::default();
    let sub = run(&mut s, "component.create", json!({"name": "Sub", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let inserted = run(&mut s, "component.insert_design", json!({"path": file, "parent": "Sub"}));
    let child = inserted["component"].as_u64().unwrap();
    run(&mut s, "component.physical_override", json!({"component": child, "mass": 7.0, "source": "catalogue", "reference": "LINK-7"}));
    let before = run(&mut s, "assembly.mass_properties", json!({}));
    let was = num(&of_component(&before, child)["mass"]["mass_kg"]);
    assert!(was < 0.1, "a steel cube of 1 cm³: {was}");
    let r = run(&mut s, "assembly.mass_properties", apply());
    let o = of_component(&r, child);
    // Root, then the subassembly, then the linked child.
    assert_eq!(o["path"].as_array().map(Vec::len), Some(2), "{o}");
    near(num(&o["mass"]["mass_kg"]), 7.0, 1e-12);
    assert_eq!(o["mass_override"]["source"], "catalogue");
    // The subassembly's totals, and the whole design's, hold it.
    let p = run(&mut s, "component.properties", json!({"component": sub, "apply_overrides": true}));
    near(num(&p["total"]["mass_g"]), 7000.0, 1e-9);
    let top = run(&mut s, "component.properties", json!({"component": "root", "apply_overrides": true}));
    near(num(&top["total"]["mass_g"]), 7000.0, 1e-9);
    let bom = run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true}));
    near(num(&bom["total_mass_g"]), 7000.0, 1e-9);
    // The same without the flag: the cube's.
    let plain = run(&mut s, "component.properties", json!({"component": sub}));
    near(num(&plain["total"]["mass_g"]), was * 1000.0, 1e-9);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn provenance_shows_in_the_bill_of_materials_and_the_mass_report() {
    let mut s = Session::default();
    let (c, occ, _) = block(&mut s, "Motor", [10.0, 20.0, 30.0], Some("Steel"));
    run(&mut s, "component.physical_override", json!({"component": c, "mass": 1.5, "source": "weighed", "reference": "  scale log 2026-11-02  "}));
    let saved = s.doc.components.iter().find(|x| x.id == c).unwrap();
    assert_eq!(saved.physical_note.as_ref().and_then(|n| n.source), Some(OverrideSource::Weighed));
    assert_eq!(saved.physical_note.as_ref().and_then(|n| n.reference.as_deref()), Some("scale log 2026-11-02"));
    let bom = run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true}));
    let row = &bom["rows"][0];
    assert_eq!(row["mass_source"], "weighed");
    assert_eq!(row["mass_reference"], "scale log 2026-11-02");
    near(num(&row["mass_g"]), 1500.0, 1e-12);
    // Not asked for, not shown.
    let plain = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert!(plain["rows"][0].get("mass_source").is_none() && plain["rows"][0].get("mass_reference").is_none(), "{plain}");
    let unweighed = run(&mut s, "assembly.bom", json!({"apply_overrides": true}));
    assert!(unweighed["rows"][0].get("mass_source").is_none(), "no mass, no columns: {unweighed}");
    // The CSV gains the two columns after the mass.
    let path = folder("provenance").join("bom.csv");
    run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true, "path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines = text.lines();
    assert!(lines.next().unwrap().ends_with("\"mass_g\",\"mass_source\",\"mass_reference\""), "{text}");
    let row = lines.next().unwrap();
    assert!(row.contains("\"weighed\"") && row.contains("\"scale log 2026-11-02\""), "{row}");
    run(&mut s, "assembly.bom", json!({"mass": true, "path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.lines().next().unwrap().ends_with("\"mass_g\""), "{text}");
    // The mass report and the properties say so too.
    let r = run(&mut s, "assembly.mass_properties", apply());
    assert_eq!(occurrence(&r, occ)["mass_override"], json!({"mode": "replace", "source": "weighed", "reference": "scale log 2026-11-02"}));
    let p = run(&mut s, "component.properties", json!({"component": c}));
    assert_eq!(p["physical_override"]["source"], "weighed");
    assert_eq!(p["physical_override"]["reference"], "scale log 2026-11-02");
    // What is refused: a source that is none of the three, a reference with a control character
    // or too long, and either without a mass.
    for bad in [
        json!({"component": c, "mass": 1.0, "source": "guess"}),
        json!({"component": c, "mass": 1.0, "source": 3}),
        json!({"component": c, "mass": 1.0, "reference": "two\nlines"}),
        json!({"component": c, "mass": 1.0, "reference": "x".repeat(201)}),
        json!({"component": c, "mass": 1.0, "reference": 7}),
        json!({"component": c, "source": "weighed"}),
        json!({"component": c, "reference": "orphan"}),
    ] {
        assert!(s.execute("component.physical_override", &bad).is_err(), "{bad}");
    }
    run(&mut s, "component.physical_override", json!({"component": c, "mass": 1.0, "reference": "x".repeat(200)}));
    // Clearing takes the note with it.
    run(&mut s, "component.physical_override", json!({"component": c}));
    let cleared = s.doc.components.iter().find(|x| x.id == c).unwrap();
    assert!(cleared.physical_override.is_none() && cleared.physical_note.is_none());
}

#[test]
fn the_equivalent_density_fits_a_target_mass_to_the_closed_volume() {
    let mut s = Session::default();
    let (c, occ, body) = block(&mut s, "Block", [10.0, 10.0, 10.0], None);
    // 0.5 kg in 1000 mm³: 500 g/cm³.
    let r = run(&mut s, "component.physical_override", json!({"component": c, "mass": 0.5, "fit_density": true}));
    near(num(&r["closed_volume_mm3"]), 1000.0, 1e-9);
    near(num(&r["equivalent_density_g_cm3"]), 500.0, 1e-9);
    assert!(r.get("fit_material").is_none());
    assert!(s.doc.user_materials.is_empty(), "the density alone changes no material");
    // With a material name: made, and given to the bodies, so the bodies alone weigh the target.
    let r = run(&mut s, "component.physical_override", json!({"component": c, "mass": 0.5, "fit_material": "Fitted block"}));
    assert_eq!(r["fit_material"], "Fitted block");
    assert_eq!(r["fitted_bodies"], json!([body]));
    near(s.doc.material_density("Fitted block").unwrap(), 500.0, 1e-9);
    assert_eq!(s.doc.body_material(&body), "Fitted block");
    let plain = run(&mut s, "assembly.mass_properties", json!({}));
    near(num(&occurrence(&plain, occ)["mass"]["mass_kg"]), 0.5, 1e-9);
    // A density no material can have, a name that is taken and a part with nothing to fit are refused.
    assert!(s.execute("component.physical_override", &json!({"component": c, "mass": 5.0, "fit_density": true})).is_err());
    assert!(s.execute("component.physical_override", &json!({"component": c, "mass": 0.5, "fit_material": "Fitted block"})).is_err());
    assert!(s.execute("component.physical_override", &json!({"component": c, "mass": 0.5, "fit_material": "Steel"})).is_err());
    assert!(s.execute("component.physical_override", &json!({"component": c, "fit_density": true})).is_err());
    let empty = run(&mut s, "component.create", json!({"name": "Empty", "grounded": false}))["component"].as_u64().unwrap();
    assert!(
        s.execute("component.physical_override", &json!({"component": empty, "mass": 1.0, "inertia": [1, 1, 1, 0, 0, 0], "fit_density": true}))
            .is_err()
    );
}

#[test]
fn a_total_lists_the_bodies_it_leaves_out_or_guesses() {
    let mut s = Session::default();
    let (steel, _, _) = block(&mut s, "Steel part", [10.0, 10.0, 10.0], Some("Steel"));
    let (guessed, _, guessed_body) = block(&mut s, "Guessed part", [10.0, 10.0, 10.0], None);
    // An open body: a patch on a rectangle.
    let skin = run(&mut s, "component.create", json!({"name": "Skin", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rect"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "Rect", "body_name": "Plate"}));
    let _ = steel;
    // Without the flag, no new key.
    let plain = run(&mut s, "assembly.mass_properties", json!({}));
    assert!(plain.get("mass_complete").is_none() && plain.get("incomplete_mass_bodies").is_none(), "{plain}");
    let r = run(&mut s, "assembly.mass_properties", apply());
    assert_eq!(r["mass_complete"], false);
    assert_eq!(
        r["incomplete_mass_bodies"],
        json!([
            {"component": guessed, "body": guessed_body, "reason": "default material: its density is a placeholder"},
            {"component": skin, "body": "Plate", "reason": "open body: adds 0 kg"},
        ])
    );
    // The same in properties, the bill of materials and the schema.
    let p = run(&mut s, "component.properties", json!({"component": "root", "apply_overrides": true}));
    assert_eq!(p["total"]["mass_complete"], false);
    assert_eq!(p["total"]["incomplete_mass_bodies"], r["incomplete_mass_bodies"]);
    let plain_properties = run(&mut s, "component.properties", json!({"component": "root"}));
    assert!(plain_properties["total"].get("mass_complete").is_none());
    let bom = run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true}));
    assert_eq!(bom["mass_complete"], false);
    assert_eq!(bom["incomplete_mass_bodies"], r["incomplete_mass_bodies"]);
    let schema = output_schema_for::<crate::schema::mass_properties::AssemblyMassResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &r), "{r}");
    let schema = output_schema_for::<crate::schema::component::PropertiesResult>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &p), "{p}");
    let schema = output_schema_for::<crate::schema::bom::Bom>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &bom), "{bom}");
    // A mass override that replaces the bodies' answers for them; the material fixed answers too.
    run(&mut s, "component.physical_override", json!({"component": guessed, "mass": 1.0}));
    run(&mut s, "component.physical_override", json!({"component": skin, "mass": 1.0, "inertia": [0.001, 0.001, 0.001, 0, 0, 0]}));
    let done = run(&mut s, "assembly.mass_properties", apply());
    assert!(done.get("mass_complete").is_none() && done.get("incomplete_mass_bodies").is_none(), "{done}");
    // An addition leaves the bodies in the total, so the open one is still listed.
    run(&mut s, "component.physical_override", json!({"component": skin, "mass": 1.0, "mode": "add"}));
    let added = run(&mut s, "assembly.mass_properties", apply());
    assert_eq!(added["incomplete_mass_bodies"], json!([{"component": skin, "body": "Plate", "reason": "open body: adds 0 kg"}]));
    // The point mass of an open body's addition is the total.
    near(num(&of_component(&added, skin)["mass"]["mass_kg"]), 1.0, 1e-12);
}

#[test]
fn motion_simulate_takes_the_masses_when_asked() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Frame", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 20, "height": 20, "corner": [-50, 10, 0]}));
    let (ball, _, _) = block(&mut s, "Ball", [10.0; 3], Some("Steel"));
    run(
        &mut s,
        "joint.create",
        json!({"type": "ball", "name": "Test joint", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]},
               "b": {"occurrence": "Ball", "point": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}}),
    );
    run(&mut s, "component.physical_override", json!({"component": ball, "mass": 3.0, "com": [0, 0, 0], "inertia": [0.01, 0.01, 0.01, 0, 0, 0]}));
    let run_for = |s: &mut Session, extra: Value| {
        let mut p = json!({"duration": 0.002, "output_interval": 0.001, "gravity": [0, 0, 0]});
        for (k, v) in extra.as_object().unwrap() {
            p[k.as_str()] = v.clone();
        }
        run(s, "motion.simulate", p)
    };
    let plain = run_for(&mut s, json!({}));
    let steel = 1000.0 * s.doc.density(&s.model.state().bodies.last().map(|b| b.name.clone()).unwrap_or_default()) * 1e-6;
    near(num(&plain["groups"][0]["mass_kg"]), steel, 1e-9);
    assert_eq!(plain, run_for(&mut s, json!({"apply_overrides": false})));
    let applied = run_for(&mut s, json!({"apply_overrides": true}));
    near(num(&applied["groups"][0]["mass_kg"]), 3.0, 1e-12);
    // Complete: nothing more in the reply but the mass.
    assert!(applied.get("mass_complete").is_none(), "{applied}");
    // The design is untouched by either.
    assert_eq!(s.doc.components.iter().find(|x| x.id == ball).and_then(|x| x.physical_override).map(|o| o.mass), Some(3.0));
}

#[test]
fn a_step_insert_can_carry_the_catalogue_mass() {
    let dir = folder("step");
    let file = dir.join("block.step");
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
    run(&mut source, "file.export_step", json!({"path": file}));
    // Without it, as before.
    let mut plain = Session::default();
    let r = run(&mut plain, "file.insert_step", json!({"path": file}));
    assert!(r.get("catalogue_mass_kg").is_none(), "{r}");
    let c = r["component"].as_u64().unwrap();
    let component = plain.doc.components.iter().find(|x| x.id == c).unwrap();
    assert!(component.physical_override.is_none() && component.physical_note.is_none());
    // With it: a replacing override from the catalogue.
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": file, "catalogue_mass_kg": 2.5}));
    assert_eq!(r["catalogue_mass_kg"], 2.5);
    let c = r["component"].as_u64().unwrap();
    let component = s.doc.components.iter().find(|x| x.id == c).unwrap();
    assert_eq!(component.physical_override.map(|o| o.mass), Some(2.5));
    assert_eq!(component.physical_note.as_ref().and_then(|n| n.source), Some(OverrideSource::Catalogue));
    assert!(component.physical_note.as_ref().is_some_and(|n| n.addition.is_none()));
    let r = run(&mut s, "assembly.mass_properties", apply());
    near(num(&of_component(&r, c)["mass"]["mass_kg"]), 2.5, 1e-12);
    assert_eq!(of_component(&r, c)["mass_override"]["source"], "catalogue");
    // Not counted without the flag.
    let r = run(&mut s, "assembly.mass_properties", json!({}));
    assert!(num(&of_component(&r, c)["mass"]["mass_kg"]) < 0.1);
    // A mass that can't be one refuses the call, and leaves the design as it was.
    let mut refused = Session::default();
    for bad in [json!(0), json!(-1.0), json!("heavy"), json!(1e12)] {
        assert!(refused.execute("file.insert_step", &json!({"path": file, "catalogue_mass_kg": bad})).is_err(), "{bad}");
    }
    assert!(refused.doc.components.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// A linked subassembly's own component (#5526: its link keeps the linked design's three parts as
/// components, each weighed by its own bodies) takes no replacing mass, which would count them
/// twice: the call is refused, and one saved before is left out by the mass report (with a
/// warning), the properties and the bill of materials.
#[test]
fn a_linked_subassembly_takes_no_replacing_mass_and_one_saved_before_is_left_out() {
    let dir = folder("subassembly");
    let unit = dir.join("unit.sc");
    let mut child = Session::default();
    block(&mut child, "A", [10.0, 10.0, 10.0], Some("Steel"));
    block(&mut child, "B", [10.0, 20.0, 10.0], Some("Steel"));
    block(&mut child, "C", [10.0, 10.0, 30.0], Some("Steel"));
    run(&mut child, "file.save", json!({"path": unit}));
    let mut s = Session::default();
    let top = run(&mut s, "component.insert_design", json!({"path": unit, "structure": true}))["component"].as_u64().unwrap();
    assert!(s.doc.keeps_linked_components(top), "three parts kept: {:?}", s.doc.links.get(&top).and_then(|l| l.tree.as_ref()));
    let total = |r: &Value| r["occurrences"].as_array().into_iter().flatten().filter_map(|o| o["mass"]["mass_kg"].as_f64()).sum::<f64>();
    let bodies = total(&run(&mut s, "assembly.mass_properties", apply()));
    assert!(bodies > 0.0);
    let properties = run(&mut s, "component.properties", json!({"component": top}));
    let bom = run(&mut s, "assembly.bom", json!({"mass": true}));

    // Refused, inertia given or not.
    for params in [json!({"component": top, "mass": 5.0, "inertia": [0.1, 0.1, 0.1, 0, 0, 0]}), json!({"component": top, "mass": 5.0})] {
        let refused = s.execute("component.physical_override", &params).expect_err("a replacing mass on a linked subassembly");
        assert!(refused.to_string().contains("keeps the components of its linked design"), "{refused}");
    }
    assert!(s.doc.components.iter().all(|c| c.physical_override.is_none()));

    // Saved before (an older file): left out wherever the overrides apply.
    let at = s.doc.components.iter().position(|c| c.id == top).unwrap();
    s.doc_mut().components[at].physical_override =
        Some(solidcraft_doc::PhysicalOverride { mass: 5.0, com: None, inertia: Some([0.1, 0.1, 0.1, 0.0, 0.0, 0.0]) });
    let r = run(&mut s, "assembly.mass_properties", apply());
    near(total(&r), bodies, 1e-12);
    assert!(of_component(&r, top).get("mass_override").is_none(), "{r}");
    let warned = |r: &Value| r["warnings"].as_array().into_iter().flatten().any(|w| w.as_str().is_some_and(|w| w.contains("override is left out")));
    assert!(warned(&r), "{r}");
    assert!(!warned(&run(&mut s, "assembly.mass_properties", json!({}))), "only a call that applies overrides says so");
    let flagged = run(&mut s, "component.properties", json!({"component": top, "apply_overrides": true}));
    assert_eq!(flagged["total"]["mass_g"], properties["total"]["mass_g"], "{flagged}");
    // The properties say so too, for a component they count, and only when asked to apply overrides.
    assert!(warned(&flagged), "{flagged}");
    assert!(!warned(&run(&mut s, "component.properties", json!({"component": top}))), "only a call that applies overrides says so");
    assert!(warned(&run(&mut s, "component.properties", json!({"component": "root", "apply_overrides": true}))));
    let occurrence = s.doc.occurrences.iter().find(|o| o.component == top).map(|o| o.id).expect("an occurrence of the subassembly");
    assert!(warned(&run(&mut s, "occurrence.properties", json!({"occurrence": occurrence, "apply_overrides": true}))));
    let bom_flagged = run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true}));
    assert_eq!(bom_flagged["total_mass_g"], bom["total_mass_g"], "{bom_flagged}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_new_parameters_are_in_the_published_schemas() {
    for (command, key) in [
        ("assembly.mass_properties", "apply_overrides"),
        ("component.properties", "apply_overrides"),
        ("occurrence.properties", "apply_overrides"),
        ("assembly.bom", "apply_overrides"),
        ("motion.simulate", "apply_overrides"),
        ("component.physical_override", "mode"),
        ("component.physical_override", "source"),
        ("component.physical_override", "reference"),
        ("component.physical_override", "fit_density"),
        ("component.physical_override", "fit_material"),
        ("file.insert_step", "catalogue_mass_kg"),
    ] {
        let schema = match command {
            "assembly.mass_properties" => serde_json::to_value(input_schema_for::<crate::schema::mass_properties::AssemblyMassParams>().as_value()),
            "component.properties" => serde_json::to_value(input_schema_for::<crate::schema::component::PropertiesParams>().as_value()),
            "occurrence.properties" => serde_json::to_value(input_schema_for::<crate::schema::component::OccurrencePropertiesParams>().as_value()),
            "assembly.bom" => serde_json::to_value(input_schema_for::<crate::schema::bom::BomParams>().as_value()),
            "motion.simulate" => serde_json::to_value(input_schema_for::<crate::schema::motion_simulate::SimulateParams>().as_value()),
            "component.physical_override" => serde_json::to_value(input_schema_for::<crate::schema::component::PhysicalOverrideParams>().as_value()),
            _ => serde_json::to_value(input_schema_for::<crate::schema::insert_step::InsertStepParams>().as_value()),
        }
        .unwrap();
        assert!(schema["properties"].get(key).is_some(), "{command} has no `{key}`: {schema}");
    }
    let step_schema = serde_json::to_value(input_schema_for::<crate::schema::insert_step::InsertStepParams>().as_value()).unwrap();
    assert_eq!(step_schema["properties"]["catalogue_mass_kg"]["exclusiveMinimum"], 0);
    assert_eq!(step_schema["properties"]["catalogue_mass_kg"]["exclusiveMaximum"], 1e9);
}

#[test]
fn mixed_provenance_bom_row_omits_misattributed_mass_source_and_reference() {
    let mut s = Session::default();
    let a = run(&mut s, "component.create", json!({"name": "Left"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.metadata.set", json!({"component": a, "part_number": "SHARED-PN"}));
    run(&mut s, "component.physical_override", json!({"component": a, "mass": 1.0, "source": "catalogue", "reference": "Cat-A"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let b = run(&mut s, "component.create", json!({"name": "Right"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
    run(&mut s, "component.metadata.set", json!({"component": b, "part_number": "SHARED-PN"}));
    // Differing mass -> mass_g is null, provenance must be omitted.
    let bom = run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true}));
    let row = &bom["rows"][0];
    assert!(row["mass_g"].is_null(), "{row}");
    assert!(row.get("mass_source").is_none() && row.get("mass_reference").is_none(), "{row}");

    // Matching mass (1.0 kg), but different provenance (Right weighed vs Left catalogue) -> omitted.
    run(&mut s, "component.physical_override", json!({"component": b, "mass": 1.0, "source": "weighed", "reference": "Scale-B"}));
    let bom2 = run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true}));
    let row2 = &bom2["rows"][0];
    assert_eq!(row2["mass_g"], 1000.0, "{row2}");
    assert!(row2.get("mass_source").is_none() && row2.get("mass_reference").is_none(), "{row2}");

    // Same provenance on every component of the row -> reported.
    run(&mut s, "component.physical_override", json!({"component": b, "mass": 1.0, "source": "catalogue", "reference": "Cat-A"}));
    let bom3 = run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true}));
    let row3 = &bom3["rows"][0];
    assert_eq!((row3["mass_source"].clone(), row3["mass_reference"].clone()), (json!("catalogue"), json!("Cat-A")), "{row3}");
}

/// A thin rod's inertia rounded to three digits, which rounding alone takes just below 0.
const ROUNDED_ROD: [f64; 6] = [0.0789, 0.00443, 0.0833, 0.0187, 0.000154, -0.000653];

/// The warnings of a reply about an inertia no body can have.
fn odd_inertia(reply: &Value) -> Vec<String> {
    let all = reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str);
    all.filter(|w| w.contains("inertia of `Motor` is not physically possible")).map(str::to_string).collect()
}

/// `mass-override-impossible-inertia-0.72.0.sc` was saved by SolidCraft 0.72.0: a steel block of
/// 0.0471 kg called `Motor`, on a revolute joint to a grounded base, with a mass override of 2.5 kg
/// and an inertia no body can have. Every report and export counts the 2.5 kg and says so.
#[test]
fn a_design_saved_with_an_impossible_inertia_keeps_its_mass_and_warns() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/mass-override-impossible-inertia-0.72.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let motor = s.doc.find_component("Motor").unwrap();
    let saved = s.doc.components.iter().find(|c| c.id == motor).and_then(|c| c.physical_override).unwrap();
    assert_eq!((saved.mass, saved.inertia), (2.5, Some([1.0, 1.0, 1.0, 2.0, 0.0, 0.0])));

    let masses = run(&mut s, "assembly.mass_properties", apply());
    near(num(&of_component(&masses, motor)["mass"]["mass_kg"]), 2.5, 1e-12);
    let properties = run(&mut s, "component.properties", json!({"component": motor, "apply_overrides": true}));
    near(num(&properties["total"]["mass_g"]), 2500.0, 1e-12);
    let bom = run(&mut s, "assembly.bom", json!({"mass": true, "apply_overrides": true}));
    let row = bom["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Motor").unwrap();
    near(num(&row["mass_g"]), 2500.0, 1e-12);
    let simulate = json!({"duration": 0.002, "output_interval": 0.001, "gravity": [0, 0, 0], "apply_overrides": true});
    let simulated = run(&mut s, "motion.simulate", simulate);
    near(num(&simulated["groups"][0]["mass_kg"]), 2.5, 1e-12);
    for (what, reply) in [("mass report", &masses), ("properties", &properties), ("bill of materials", &bom), ("simulation", &simulated)] {
        assert_eq!(odd_inertia(reply).len(), 1, "{what}: {reply}");
    }
    let twin = run(&mut s, "inspect.twin_readiness", json!({}));
    let issue = twin["issues"].as_array().unwrap().iter().find(|i| i["kind"] == "impossible_inertia").unwrap_or_else(|| panic!("{twin}"));
    assert_eq!((&issue["severity"], &issue["where"]["component"]), (&json!("warning"), &json!(motor)), "{twin}");
    assert!(issue["what"].as_str().unwrap().contains("inertia of `Motor`"), "{twin}");

    // The robot exports take their masses from one place.
    let robot = solidcraft_io::urdf(&s.doc, &s.doc.painted(&s.model.state()), "t", &solidcraft_io::urdf::UrdfOptions::default()).unwrap();
    let link = robot.model.links.iter().find(|l| l.name == "Motor").and_then(|l| l.inertial).unwrap();
    near(link.mass, 2.5, 1e-12);
    assert!(robot.warnings.iter().any(|w| w.contains("the inertia of `Motor` is not physically possible")), "{:?}", robot.warnings);
    // Without the flag nothing is said: the bodies alone are weighed.
    assert!(odd_inertia(&run(&mut s, "assembly.mass_properties", json!({}))).is_empty());
}

#[test]
fn a_rounded_thin_rods_inertia_is_taken_and_simulated() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Frame", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 200, "width": 20, "height": 20, "corner": [-50, 10, 0]}));
    let (motor, _, _) = block(&mut s, "Motor", [10.0; 3], Some("Steel"));
    run(
        &mut s,
        "joint.create",
        json!({"type": "ball", "name": "Test joint", "flip": true,
               "a": {"occurrence": "Frame", "point": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]},
               "b": {"occurrence": "Motor", "point": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}}),
    );
    for mode in ["replace", "add"] {
        run(&mut s, "component.physical_override", json!({"component": motor, "mass": 1.0, "inertia": ROUNDED_ROD, "mode": mode}));
        let simulate = json!({"duration": 0.002, "output_interval": 0.001, "gravity": [0, 0, 0], "apply_overrides": true});
        for (cmd, params) in [("assembly.mass_properties", apply()), ("motion.simulate", simulate)] {
            let reply = run(&mut s, cmd, params);
            assert!(odd_inertia(&reply).is_empty(), "{mode} {cmd}: {reply}");
        }
        // The simulation leaves what is saved alone.
        assert_eq!(s.doc.components.iter().find(|c| c.id == motor).and_then(|c| c.mass_values()).and_then(|(o, _)| o.inertia), Some(ROUNDED_ROD));
    }
}

#[test]
fn a_refused_mass_value_is_named_alone() {
    let mut s = Session::default();
    let (motor, _, _) = block(&mut s, "Motor", [10.0; 3], Some("Steel"));
    let ok = json!([0.001, 0.001, 0.001, 0, 0, 0]);
    for (wrong, mass, com, inertia) in [
        ("mass", json!(-1), json!([0, 0, 0]), ok.clone()),
        ("com", json!(1), json!([1e10, 0, 0]), ok.clone()),
        ("inertia", json!(1), json!([0, 0, 0]), json!([0, 1, 1, 0, 0, 0])),
        ("inertia", json!(1), json!([0, 0, 0]), json!([1, 1, 1, 2, 0, 0])),
    ] {
        let params = json!({"component": motor, "mass": mass, "com": com, "inertia": inertia});
        let refused = s.execute("component.physical_override", &params).expect_err("refused").to_string();
        for key in ["mass", "com", "inertia"] {
            assert_eq!(refused.contains(&format!("`{key}`")), key == wrong, "{refused}");
        }
    }
    assert!(s.doc.components.iter().all(|c| c.physical_override.is_none()));
}
