use serde_json::{Value, json};
use solidcraft_ifc::{
    Element, ElementClass, ExportElement, ExportInput, Extrusion, GlobalId, IfcModel, IfcVersion, Layer, LayerSet, Material, PValue, Placement,
    Storey,
};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn refused(s: &mut Session, id: &str, p: Value) -> String {
    match s.execute(id, &p) {
        Ok(v) => panic!("{id} {p} was not refused: {v}"),
        Err(e) => e.to_string(),
    }
}

/// A folder of its own for one test's files.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join(format!("solidcraft-ifc-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const WALL_VOLUME: f64 = 4000.0 * 200.0 * 3000.0;
const ROOF_VOLUME: f64 = 4000.0 * 4000.0 * 200.0;

#[test]
fn picker_class_change_survives_design_and_ifc_and_refuses_incompatible_exports() {
    let dir = scratch("class-picker");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": house(&dir)}));
    let query = json!({"body":"Wall"});
    let original = run(&mut s, "ifc.element", query.clone());
    let choose = json!({"body":"Wall","schema":"ifc4","entity":"IfcPipeSegment","subtype":"RIGIDSEGMENT"});
    let history = s.undo.len();
    for (schema, entity, subtype) in [
        ("ifc4", "IfcPipeSegment", "SKYLIGHT"),
        ("ifc2x3", "IfcReinforcingBar", "MAIN"),
        ("ifc4", "IfcWallStandardCase", "STANDARD"),
        ("ifc4", "IfcPumpType", "USERDEFINED"),
    ] {
        refused(&mut s, "ifc.class.set", json!({"id":original["id"],"schema":schema,"entity":entity,"subtype":subtype}));
    }
    assert_eq!(s.undo.len(), history);
    assert_eq!(run(&mut s, "ifc.class.set", choose.clone())["changed"], true);
    assert_eq!(run(&mut s, "ifc.class.set", choose.clone())["changed"], false);
    assert_eq!(s.undo.len(), history + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "ifc.element", query.clone()), original);
    run(&mut s, "ifc.class.set", choose);
    let path = dir.join("classified.sc");
    run(&mut s, "file.save_as", json!({"path":path}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path":path}));
    let now = run(&mut again, "ifc.element", query);
    for key in ["name", "id", "bodies", "properties", "storey"] {
        assert_eq!(now[key], original[key]);
    }
    assert_eq!(now["entity"], "IfcPipeSegment");
    let out = dir.join("classified.ifc");
    run(&mut again, "file.export", json!({"path":out, "format":"ifc4"}));
    let bytes = std::fs::read_to_string(&out).unwrap();
    let step = solidcraft_ifc::step::parse(&bytes).unwrap();
    let row = step.of_type("IFCPIPESEGMENT").next().unwrap();
    assert_eq!(row.attr(8).as_enum(), Some("RIGIDSEGMENT"));
    assert!(row.attr(6).as_ref_id().is_some(), "same body representation");
    assert_eq!(row.attr(0).as_str(), original["id"].as_str());
    let back = solidcraft_ifc::import_ifc(&bytes).unwrap();
    let pipe = back.model.element_by_source("Wall").unwrap();
    assert_eq!(pipe.classification.as_ref().unwrap().entity, "IfcPipeSegment");
    assert_eq!(pipe.predefined_type.as_deref(), Some("RIGIDSEGMENT"));
    assert!(refused(&mut again, "file.export", json!({"path":out,"format":"ifc2x3"})).contains("IfcPipeSegment"));
    assert_eq!(std::fs::read_to_string(out).unwrap(), bytes);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn class_set_saves_required_values() {
    let dir = scratch("class-requirements");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path":house(&dir)}));
    let wall = run(&mut s, "ifc.element", json!({"body":"Wall"}));
    let required = json!({
        "id":wall["id"],
        "schema":"ifc2x3",
        "entity":"IfcReinforcingBar",
        "subtype":"MAIN",
        "required_attributes":{"NominalDiameter":16.0,"CrossSectionArea":201.0}
    });
    let undo = s.undo.len();
    let mut invalid = required.clone();
    invalid["required_attributes"]["NominalDiameter"] = json!(0.0);
    refused(&mut s, "ifc.class.set", invalid);
    assert_eq!(s.undo.len(), undo, "invalid required data must not create an undo step");
    run(&mut s, "ifc.class.set", required);
    let required_attributes = s.doc.ifc.element(wall["id"].as_str().unwrap()).unwrap().classification.as_ref().unwrap().required_attributes.clone();
    assert_eq!(required_attributes["NominalDiameter"], 16.0);
    assert_eq!(required_attributes["CrossSectionArea"], 201.0);
    let saved = dir.join("required-attributes.sc");
    run(&mut s, "file.save_as", json!({"path":saved}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path":saved}));
    let stored = reopened.doc.ifc.element(wall["id"].as_str().unwrap()).unwrap().classification.as_ref().unwrap();
    assert_eq!(stored.required_attributes, required_attributes);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn class_set_changes_the_material_association_and_keeps_an_imported_class() {
    let dir = scratch("material-association");
    let path = house_of(&dir, false, IfcVersion::Ifc2x3, |model| {
        model.materials.extend([Material::named("Concrete"), Material::named("Insulation")]);
        // Archicad's build-up names can end in a space.
        model.layer_sets.push(LayerSet {
            name: "Exterior ".into(),
            layers: vec![Layer { material: "Concrete".into(), thickness_mm: 200.0 }, Layer { material: "Insulation".into(), thickness_mm: 160.0 }],
        });
        model.elements[0].layer_set = Some("Exterior ".into());
        model.elements[1].material = Some("Concrete".into());
    });
    // As Archicad writes its walls.
    let text = std::fs::read_to_string(&path).unwrap().replace("IFCWALL(", "IFCWALLSTANDARDCASE(");
    std::fs::write(&path, text).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path":path}));
    let wall = run(&mut s, "ifc.element", json!({"body":"Wall"}));
    assert_eq!(wall["entity"], "IfcWallStandardCase");
    assert_eq!((wall["layer_set"].as_str(), wall["layers"].as_array().map(Vec::len)), (Some("Exterior "), Some(2)));
    assert_eq!(run(&mut s, "ifc.model", json!({}))["layer_sets"], json!(["Exterior "]), "the names layer_set takes");
    let id = wall["id"].as_str().unwrap().to_owned();
    let element = |s: &Session| s.doc.ifc.element(&id).unwrap().clone();
    let imported = element(&s).classification.unwrap();
    assert!(!imported.assigned);
    let keep = |key: &str, value: &str| {
        let mut p = json!({"id":id,"schema":"ifc2x3","entity":"IfcWallStandardCase"});
        p[key] = json!(value);
        p
    };

    let undo = s.undo.len();
    let standard = json!({"id":id,"schema":"ifc4","entity":"IfcWallStandardCase","subtype":"STANDARD"});
    assert!(refused(&mut s, "ifc.class.set", standard).contains("choose IfcWall"));
    assert!(refused(&mut s, "ifc.class.set", keep("layer_set", "Interior")).contains("Interior"));
    let mut both = keep("material", "Concrete");
    both["layer_set"] = json!("Exterior");
    assert!(refused(&mut s, "ifc.class.set", both).contains("not both"));
    assert_eq!(s.undo.len(), undo);

    assert_eq!(run(&mut s, "ifc.class.set", keep("material", " Concrete "))["changed"], true);
    let now = element(&s);
    assert_eq!((now.material.as_deref(), now.layer_set.as_deref()), (Some("Concrete"), None));
    assert_eq!(s.doc.ifc.model().unwrap().materials.iter().filter(|material| material.name.contains("Concrete")).count(), 1);
    assert_eq!(now.classification.as_ref(), Some(&imported), "a material alone keeps the class as the file gives it");
    run(&mut s, "ifc.class.set", keep("layer_set", "Exterior"));
    let now = element(&s);
    assert_eq!((now.material.as_deref(), now.layer_set.as_deref()), (None, Some("Exterior ")), "the model's own spelling");
    run(&mut s, "ifc.class.set", keep("material", "Timber"));
    assert!(s.doc.ifc.model().unwrap().material_named("Timber").is_some());
    assert_eq!(s.undo.len(), undo + 3);

    let out = dir.join("timber.ifc");
    run(&mut s, "file.export", json!({"path":out,"format":"ifc2x3"}));
    let step = solidcraft_ifc::step::parse(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert!(step.of_type("IFCWALLSTANDARDCASE").next().is_none(), "IFC2X3 needs a layer set usage, axis and SweptSolid for it");
    let wall_row = step.of_type("IFCWALL").next().unwrap().id;
    let timber = step.of_type("IFCMATERIAL").find(|material| material.attr(0).as_str() == Some("Timber")).unwrap().id;
    assert!(step.of_type("IFCRELASSOCIATESMATERIAL").any(|relation| relation.attr(5).as_ref_id() == Some(timber)
        && relation.attr(4).as_list().unwrap().iter().any(|related| related.as_ref_id() == Some(wall_row))));

    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.ifc.model().unwrap().material_named("Timber").is_none(), "the new material goes with its association");
    assert_eq!(element(&s).layer_set.as_deref(), Some("Exterior "));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A house of one storey as an IFC file: a wall 4 m long, 200 mm thick and 3 m high, given as an
/// extrusion, with two properties; and a roof slab 4 m square and 200 mm thick on top of it,
/// given as triangles.
fn house(dir: &std::path::Path) -> String {
    house_with_roof(dir, false)
}

fn house_with_roof(dir: &std::path::Path, solid_roof: bool) -> String {
    house_of(dir, solid_roof, IfcVersion::Ifc4, |_| {})
}

/// [`house_with_roof`] in `version`, its model changed by `edit` before it is written.
fn house_of(dir: &std::path::Path, solid_roof: bool, version: IfcVersion, edit: impl FnOnce(&mut IfcModel)) -> String {
    let extrusion = |profile: Vec<[f64; 2]>, depth_mm: f64, z: f64| Extrusion {
        profile,
        holes: Vec::new(),
        analytic_rings: Vec::new(),
        depth_mm,
        direction: [0.0, 0.0, 1.0],
        placement: Placement { origin: [0.0, 0.0, z], ..Placement::default() },
    };
    let mut model = IfcModel::default();
    model.project.name = "House".into();
    model.storeys.push(Storey::new("Ground floor", 0.0));
    let mut wall = Element::new(GlobalId::from_u128(1), "Wall", ElementClass::Wall);
    wall.storey = Some("Ground floor".into());
    wall.pset_mut("Pset_WallCommon").set("IsExternal", PValue::Bool(true));
    wall.pset_mut("Pset_WallCommon").set("FireRating", PValue::Text("REI 60".into()));
    let mut roof = Element::new(GlobalId::from_u128(2), "Roof", ElementClass::Roof);
    roof.storey = Some("Ground floor".into());
    model.elements = vec![wall, roof];
    edit(&mut model);
    let roof_shape = extrusion(vec![[0.0, 0.0], [4000.0, 0.0], [4000.0, 4000.0], [0.0, 4000.0]], 200.0, 3000.0);
    let geometry = vec![
        ExportElement {
            source: "Wall".into(),
            meshes: Vec::new(),
            extrusion: Some(extrusion(vec![[0.0, 0.0], [4000.0, 0.0], [4000.0, 200.0], [0.0, 200.0]], 3000.0, 0.0)),
            ..Default::default()
        },
        ExportElement {
            source: "Roof".into(),
            meshes: if solid_roof { Vec::new() } else { vec![roof_shape.to_mesh().unwrap()] },
            extrusion: solid_roof.then_some(roof_shape),
            ..Default::default()
        },
    ];
    let text =
        solidcraft_ifc::export_ifc(&ExportInput { model: &model, geometry, version, file_name: "house.ifc".into() }).expect("valid IFC fixture");
    let path = dir.join("house.ifc");
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().to_string()
}

/// A body's volume and whether it is a mesh.
fn body(s: &Session, name: &str) -> (f64, bool) {
    let state = s.model.state();
    let body = state.bodies.iter().find(|b| b.name == name).unwrap_or_else(|| panic!("no body {name}"));
    (solidcraft_kernel::measure(&body.body).unwrap().volume, body.body.is_mesh())
}

#[test]
fn an_ifc_file_opens_as_bodies_under_its_storey_with_its_model() {
    let dir = scratch("open");
    let mut s = Session::default();
    let opened = run(&mut s, "doc.open", json!({"path": house(&dir)}));
    assert_eq!(opened["bodies"], json!(["Wall", "Roof"]));
    assert_eq!(opened["ifc"], json!({"elements": 2, "storeys": 1, "meshes": 2, "solids": 0}));
    assert_eq!((opened["component_name"].as_str(), opened["subcomponents"].as_u64()), (Some("house"), Some(1)));
    // Both are meshes of the size the file gives them, in the storey's component.
    let (wall, roof) = (body(&s, "Wall"), body(&s, "Roof"));
    assert!((wall.0 - WALL_VOLUME).abs() < 1.0 && wall.1, "{wall:?}");
    assert!((roof.0 - ROOF_VOLUME).abs() < 1.0 && roof.1, "{roof:?}");
    let storey = s.doc.components.iter().find(|c| c.name == "Ground floor").map(|c| c.id).unwrap();
    assert_eq!(s.doc.body_components.get("Wall"), Some(&storey));

    let model = run(&mut s, "ifc.model", json!({"elements": true}));
    assert_eq!((model["project"].as_str(), model["count"].as_u64(), model["without_bodies"].as_u64()), (Some("House"), Some(2), Some(0)));
    assert_eq!(model["storeys"], json!([{"name": "Ground floor", "elevation": 0.0, "building": "Building", "elements": 2}]));
    assert_eq!(model["classes"], json!({"roof": 1, "wall": 1}));
    assert_eq!(model["elements"][0]["bodies"], json!(["Wall"]));

    let wall = run(&mut s, "ifc.element", json!({"body": "Wall"}));
    assert_eq!((wall["class"].as_str(), wall["storey"].as_str()), (Some("wall"), Some("Ground floor")));
    assert_eq!(wall["id"], json!(GlobalId::from_u128(1).as_str()));
    assert_eq!(wall["properties"], json!({"Pset_WallCommon": {"IsExternal": true, "FireRating": "REI 60"}}));
    // The same element by its GlobalId.
    assert_eq!(run(&mut s, "ifc.element", json!({"id": wall["id"]})), wall);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn with_brep_an_extrusion_is_a_solid_and_the_rest_stay_meshes() {
    let dir = scratch("brep");
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    let opened = run(&mut s, "doc.open", json!({"path": house(&dir), "representation": "brep"}));
    assert_eq!(opened["ifc"], json!({"elements": 2, "storeys": 1, "meshes": 1, "solids": 1}));
    let (wall, roof) = (body(&s, "Wall"), body(&s, "Roof"));
    assert!((wall.0 - WALL_VOLUME).abs() < 1.0 && !wall.1, "{wall:?}");
    assert!((roof.0 - ROOF_VOLUME).abs() < 1.0 && roof.1, "{roof:?}");
    // The solid lies in its storey's component, as the mesh does, and shows its element.
    let storey = s.doc.components.iter().find(|c| c.name == "Ground floor").map(|c| c.id).unwrap();
    assert_eq!((s.doc.body_components.get("Wall"), s.doc.body_components.get("Roof")), (Some(&storey), Some(&storey)));
    assert_eq!(run(&mut s, "ifc.element", json!({"body": "Wall"}))["class"], "wall");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn with_brep_all_solids_survive_open_save_and_reopen() {
    let dir = scratch("all-solids");
    let saved = dir.join("house.sc");
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    let opened = run(&mut s, "doc.open", json!({"path": house_with_roof(&dir, true), "representation": "brep"}));
    assert_eq!(opened["bodies"], json!(["Wall", "Roof"]));
    assert_eq!(opened["ifc"], json!({"elements": 2, "storeys": 1, "meshes": 0, "solids": 2}));
    assert_eq!(opened["warnings"], json!([]));
    run(&mut s, "file.save_as", json!({"path": saved}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": saved}));
    for session in [&mut s, &mut again] {
        assert_eq!(session.model.state().bodies.len(), 2);
        let storey = session.doc.components.iter().find(|c| c.name == "Ground floor").map(|c| c.id).unwrap();
        for (name, volume, class) in [("Wall", WALL_VOLUME, "wall"), ("Roof", ROOF_VOLUME, "roof")] {
            let measured = body(session, name);
            assert!((measured.0 - volume).abs() < 1.0 && !measured.1, "{name}: {measured:?}");
            assert_eq!(session.doc.body_components.get(name), Some(&storey));
            let element = run(session, "ifc.element", json!({"body": name}));
            assert_eq!(element["class"], class);
            assert_eq!(element["bodies"], json!([name]));
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ifc_tessellation_accepts_the_shared_chord_option_and_refuses_two_quality_choices() {
    let dir = scratch("chord");
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40, "body_name": "Round"}));
    let mut facets = Vec::new();
    for (name, chord) in [("coarse.ifc", 1.0), ("fine.ifc", 0.1)] {
        let path = dir.join(name);
        run(&mut s, "file.export", json!({"path": path, "format": "ifc2x3", "chord": chord}));
        let text = std::fs::read_to_string(path).unwrap();
        let imported = solidcraft_ifc::import_ifc(&text).unwrap();
        let count: usize = imported.elements.iter().flat_map(|e| &e.geometry).map(|geometry| geometry.to_mesh().unwrap().triangles().len()).sum();
        facets.push(count);
    }
    assert!(facets[0] > 0 && facets[1] > facets[0], "{facets:?}");
    let refused_path = dir.join("refused.ifc");
    let error = refused(&mut s, "file.export", json!({"path": refused_path, "format": "ifc2x3", "chord": 0.1, "quality": "fine"}));
    assert!(error.contains("`quality` or `chord`"), "{error}");
    assert!(!refused_path.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_property_is_set_changed_and_removed_each_in_one_undo_step() {
    let dir = scratch("property");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": house(&dir)}));
    let rating = |s: &mut Session| run(s, "ifc.element", json!({"body": "Wall"}))["properties"]["Pset_WallCommon"]["FireRating"].clone();

    let set = run(&mut s, "ifc.property.set", json!({"body": "Wall", "set": "Pset_WallCommon", "name": "FireRating", "value": "REI 90"}));
    assert_eq!((set["value"].as_str(), set["changed"].as_bool()), (Some("REI 90"), Some(true)));
    assert_eq!(rating(&mut s), "REI 90");
    // The same value again changes nothing, and makes no undo step: one undo brings the file's back.
    let again = run(&mut s, "ifc.property.set", json!({"body": "Wall", "set": "Pset_WallCommon", "name": "FireRating", "value": "REI 90"}));
    assert_eq!(again["changed"], false);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(rating(&mut s), "REI 60");

    // A set the element doesn't have is made, with the kind of value given; null removes the
    // property, and the set with its last one.
    run(&mut s, "ifc.property.set", json!({"body": "Roof", "set": "Costs", "name": "Price", "value": 1250.5}));
    run(&mut s, "ifc.property.set", json!({"body": "Roof", "set": "Costs", "name": "Ordered", "value": false}));
    assert_eq!(run(&mut s, "ifc.element", json!({"body": "Roof"}))["properties"], json!({"Costs": {"Price": 1250.5, "Ordered": false}}));
    run(&mut s, "ifc.property.set", json!({"body": "Roof", "set": "Costs", "name": "Price", "value": null}));
    run(&mut s, "ifc.property.set", json!({"body": "Roof", "set": "Costs", "name": "Ordered", "value": null}));
    assert_eq!(run(&mut s, "ifc.element", json!({"body": "Roof"}))["properties"], json!({}));

    assert!(refused(&mut s, "ifc.property.set", json!({"body": "Wall", "set": " ", "name": "x", "value": 1})).contains("`set` must be a name"));
    assert!(refused(&mut s, "ifc.property.set", json!({"body": "Wall", "set": "A", "name": "x", "value": [1]})).contains("`value` must be"));
    assert!(refused(&mut s, "ifc.property.set", json!({"body": "Door", "set": "A", "name": "x", "value": 1})).contains("no body `Door`"));
    assert!(refused(&mut s, "ifc.element", json!({})).contains("give `body`"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_model_is_saved_with_the_design_follows_a_renamed_body_and_exports() {
    let dir = scratch("export");
    let path = |name: &str| dir.join(name).to_string_lossy().to_string();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": house(&dir), "representation": "brep"}));
    run(&mut s, "ifc.property.set", json!({"body": "Wall", "set": "Pset_WallCommon", "name": "FireRating", "value": "REI 90"}));
    run(&mut s, "body.rename", json!({"body": "Wall", "name": "North wall"}));
    assert_eq!(run(&mut s, "ifc.element", json!({"body": "North wall"}))["name"], "Wall");
    run(&mut s, "file.save_as", json!({"path": path("house.sc")}));

    // Saved and opened again, the design still has its model.
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": path("house.sc")}));
    let wall = run(&mut again, "ifc.element", json!({"body": "North wall"}));
    assert_eq!(wall["properties"]["Pset_WallCommon"], json!({"IsExternal": true, "FireRating": "REI 90"}));

    // Written back, the file holds the same elements with what they are now.
    let out = run(&mut again, "file.export", json!({"path": path("out.ifc")}));
    assert_eq!(out["format"], "Ifc4");
    let back = solidcraft_ifc::import_ifc(&std::fs::read_to_string(path("out.ifc")).unwrap()).unwrap();
    assert_eq!(back.model.elements.len(), 2);
    let wall = back.model.elements.iter().position(|e| e.global_id == GlobalId::from_u128(1)).unwrap();
    assert_eq!((back.model.elements[wall].class, back.model.elements[wall].storey.as_deref()), (ElementClass::Wall, Some("Ground floor")));
    assert_eq!(back.model.elements[wall].psets[0].get("FireRating"), Some(&PValue::Text("REI 90".into())));
    let volume: f64 = back.elements[wall]
        .geometry
        .iter()
        .map(|shape| match shape {
            solidcraft_ifc::ImportedGeometry::Mesh(mesh)
            | solidcraft_ifc::ImportedGeometry::WithVoids(mesh)
            | solidcraft_ifc::ImportedGeometry::Surface(mesh) => mesh.volume_mm3(),
            solidcraft_ifc::ImportedGeometry::Extrusion(extrusion) => extrusion.volume_mm3(),
            solidcraft_ifc::ImportedGeometry::CutPieces(_) => shape.to_mesh().unwrap().volume_mm3(),
        })
        .sum();
    assert!((volume.abs() - WALL_VOLUME).abs() < 1.0, "{volume}");

    assert!(refused(&mut again, "file.export", json!({"path": path("part.ifc"), "bodies": ["Roof"]})).contains("omit bodies"));
    let old = run(&mut again, "file.export", json!({"path": path("old.ifc"), "format": "ifc2x3"}));
    assert_eq!(old["format"], "Ifc2x3");
    assert!(std::fs::read_to_string(path("old.ifc")).unwrap().contains("FILE_SCHEMA(('IFC2X3'))"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A strip 2 m long, 100 mm wide and 50 mm high, with a slot right through its middle that
/// leaves two pieces 900 mm long; and beside it an element of the same name that has no shape.
fn strip_in_two(dir: &std::path::Path) -> String {
    let text = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('f','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
        #1= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#6= IFCUNITASSIGNMENT((#1));\n\
        #10= IFCCARTESIANPOINT((0.,0.,0.));\n#11= IFCAXIS2PLACEMENT3D(#10,$,$);\n#12= IFCLOCALPLACEMENT($,#11);\n#13= IFCDIRECTION((0.,0.,1.));\n\
        #22= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,2000.,100.);\n#23= IFCEXTRUDEDAREASOLID(#22,#11,#13,50.);\n\
        #24= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#23));\n#25= IFCPRODUCTDEFINITIONSHAPE($,$,(#24));\n\
        #26= IFCMEMBER('0000000000000000000001',$,'Strip',$,$,#12,#25,$,$);\n\
        #27= IFCMEMBER('0000000000000000000002',$,'Strip',$,$,#12,$,$,$);\n\
        #30= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,200.,300.);\n#31= IFCCARTESIANPOINT((0.,0.,-10.));\n#32= IFCAXIS2PLACEMENT3D(#31,$,$);\n\
        #33= IFCEXTRUDEDAREASOLID(#30,#32,#13,70.);\n#34= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#33));\n\
        #35= IFCPRODUCTDEFINITIONSHAPE($,$,(#34));\n#36= IFCOPENINGELEMENT('0000000000000000000003',$,'Slot',$,$,#12,#35,$,$);\n\
        #37= IFCRELVOIDSELEMENT('0000000000000000000004',$,$,$,#26,#36);\n\
        #40= IFCSITE('0000000000000000000005',$,'Plot',$,$,#12,$,$,.ELEMENT.,$,$,$,$,$);\n\
        #41= IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000006',$,$,$,(#27),#40);\n\
        ENDSEC;\nEND-ISO-10303-21;\n";
    let path = dir.join("strip.ifc");
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().to_string()
}

#[test]
fn an_element_cut_in_two_is_shown_by_both_pieces_either_way_and_is_written_whole() {
    let dir = scratch("pieces");
    let file = strip_in_two(&dir);
    let piece = 900.0 * 100.0 * 50.0;
    for representation in ["mesh", "brep"] {
        let mut s = Session::default();
        let opened = run(&mut s, "doc.open", json!({"path": file, "representation": representation}));
        // The same bodies under the same names, as meshes or as solids.
        assert_eq!(opened["bodies"], json!(["Strip", "Strip (2)"]), "{representation}");
        assert_eq!(opened["warnings"], json!([]), "{representation}");
        for name in ["Strip", "Strip (2)"] {
            let (volume, mesh) = body(&s, name);
            assert!((volume - piece).abs() < 1.0 && mesh == (representation == "mesh"), "{representation} {name}: {volume}");
            // Both show the element that has the shape; the one without is shown by nothing,
            // though it goes by the name of a body.
            let element = run(&mut s, "ifc.element", json!({"body": name}));
            assert_eq!((element["id"].as_str(), &element["bodies"]), (Some("0000000000000000000001"), &json!(["Strip", "Strip (2)"])));
        }
        let bare = run(&mut s, "ifc.element", json!({"id": "0000000000000000000002"}));
        assert_eq!((&bare["bodies"], bare.get("missing_bodies")), (&json!([]), None));
        // It stands on no storey: the site holds it, and holds it still when written out.
        assert_eq!((bare.get("storey"), bare["held_by"].as_str()), (None, Some("site")));
        let model = run(&mut s, "ifc.model", json!({}));
        assert_eq!((model["count"].as_u64(), model["without_bodies"].as_u64()), (Some(2), Some(1)));

        // Written out and opened again, the element has all of its shape, and it is closed.
        let out = dir.join(format!("{representation}.ifc")).to_string_lossy().to_string();
        run(&mut s, "file.export", json!({"path": out}));
        let mut again = Session::default();
        let reopened = run(&mut again, "doc.open", json!({"path": out}));
        assert_eq!(reopened["ifc"]["elements"], 2, "{representation}");
        let whole: f64 = reopened["bodies"].as_array().unwrap().iter().map(|name| body(&again, name.as_str().unwrap()).0).sum();
        assert!((whole - 2.0 * piece).abs() < 1.0, "{representation}: {whole}");
        assert_eq!(run(&mut again, "ifc.element", json!({"id": "0000000000000000000002"}))["held_by"], "site", "{representation}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_design_without_a_model_exports_its_bodies_as_proxies_and_has_nothing_to_read() {
    let dir = scratch("proxy");
    let path = dir.join("box.ifc").to_string_lossy().to_string();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    assert!(refused(&mut s, "ifc.model", json!({})).contains("no IFC data"));
    assert!(refused(&mut s, "ifc.element", json!({"body": "Block"})).contains("no IFC data"));
    assert!(
        refused(&mut s, "doc.open", json!({"path": dir.join("part.stl").to_string_lossy(), "representation": "brep"}))
            .contains("`representation` applies")
    );

    let part = dir.join("part.ifc");
    assert!(
        refused(&mut s, "file.export", json!({"path": part.to_string_lossy(), "objects": "component"})).contains("`objects: component` is for 3MF")
    );
    assert!(!part.exists());
    run(&mut s, "file.export", json!({"path": path, "objects": "body"}));
    let back = solidcraft_ifc::import_ifc(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(back.model.elements.len(), 1);
    assert_eq!((back.model.elements[0].name.as_str(), back.model.elements[0].class), ("Block", ElementClass::Proxy));
    let solidcraft_ifc::ImportedGeometry::Mesh(mesh) = &back.elements[0].geometry[0] else { panic!("triangles") };
    assert!((mesh.volume_mm3().abs() - 100.0 * 50.0 * 20.0).abs() < 1e-3, "{}", mesh.volume_mm3());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn proxy_ids_survive_renaming_save_and_reopen_and_distinguish_placements() {
    let dir = scratch("proxy-identities");
    let path = |name: &str| dir.join(name).to_string_lossy().to_string();
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [40, 0, 0]}));
    let read_ids = |name: &str| {
        solidcraft_ifc::import_ifc(&std::fs::read_to_string(path(name)).unwrap())
            .unwrap()
            .model
            .elements
            .into_iter()
            .map(|e| e.global_id.as_str().to_string())
            .collect::<std::collections::BTreeSet<_>>()
    };
    run(&mut s, "file.export", json!({"path": path("before.ifc")}));
    let before = read_ids("before.ifc");
    assert_eq!(before.len(), 2, "each placement is a distinct proxy");
    assert_eq!(s.doc.ifc_proxy_ids.keys().filter(|key| key.as_str() != solidcraft_doc::ifc::PROJECT_KEY).count(), 2);
    assert!(s.doc.ifc_proxy_ids.contains_key(solidcraft_doc::ifc::PROJECT_KEY), "the project's identity is kept too");
    assert!(s.doc.ifc.is_empty(), "export does not invent an imported building model");

    run(&mut s, "body.rename", json!({"body": "Block", "name": "Renamed"}));
    run(&mut s, "component.rename", json!({"component": "Part", "name": "Renamed part"}));
    run(&mut s, "component.rename", json!({"component": "root", "name": "Renamed design"}));
    run(&mut s, "file.save_as", json!({"path": path("renamed-design.sc")}));
    let saved_ids = s.doc.ifc_proxy_ids.clone();
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": path("renamed-design.sc")}));
    assert_eq!(again.doc.ifc_proxy_ids, saved_ids);
    for (name, format) in [("after.ifc", "ifc"), ("old.ifc", "ifc2x3"), ("new.ifc", "ifc4x3")] {
        run(&mut again, "file.export", json!({"path": path(name), "format": format}));
        assert_eq!(read_ids(name), before, "{format}");
    }
    let mut other = Session::default();
    run(&mut other, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    run(&mut other, "file.export", json!({"path": path("other.ifc")}));
    assert!(before.is_disjoint(&read_ids("other.ifc")), "unrelated designs with equal labels are not the same element");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn proxy_ids_survive_undo_redo_and_a_checkpoint_from_before_the_export() {
    let dir = scratch("proxy-history");
    let path = |name: &str| dir.join(name).to_string_lossy().to_string();
    let id_of = |name: &str, body: &str| {
        let model = solidcraft_ifc::import_ifc(&std::fs::read_to_string(path(name)).unwrap()).unwrap().model;
        model.elements.into_iter().find(|e| e.name == body).map(|e| e.global_id.as_str().to_string())
    };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "A"}));
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    let second = json!({"length": 10, "width": 20, "height": 30, "corner": [50, 0, 0], "operation": "new", "body_name": "B"});
    run(&mut s, "solid.box", second.clone());
    run(&mut s, "file.export", json!({"path": path("both.ifc")}));
    let (a, b) = (id_of("both.ifc", "A").unwrap(), id_of("both.ifc", "B").unwrap());

    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "file.export", json!({"path": path("undone.ifc")}));
    assert_eq!((id_of("undone.ifc", "A"), id_of("undone.ifc", "B")), (Some(a.clone()), None), "undoing B leaves A's identity");
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "file.export", json!({"path": path("redone.ifc")}));
    assert_eq!((id_of("redone.ifc", "A"), id_of("redone.ifc", "B")), (Some(a.clone()), Some(b.clone())), "redone B is the same element");

    // Undo hands B's feature id to the next feature: that body is a new element.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.box", second.clone());
    run(&mut s, "file.export", json!({"path": path("again.ifc")}));
    assert_eq!(id_of("again.ifc", "A"), Some(a.clone()));
    let again = id_of("again.ifc", "B").unwrap();
    assert!(again != a && again != b, "a body made after the undo is a new element");

    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    run(&mut s, "solid.box", second);
    run(&mut s, "file.export", json!({"path": path("restored.ifc")}));
    assert_eq!(id_of("restored.ifc", "A"), Some(a.clone()), "a checkpoint from before the export keeps A's identity");
    let restored = id_of("restored.ifc", "B").unwrap();
    assert!(![a, b, again].contains(&restored), "a body made after the restore is a new element");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn designs_of_one_name_share_no_ifc_id_and_each_keeps_its_own() {
    let dir = scratch("spatial-identities");
    let path = |name: &str| dir.join(name).to_string_lossy().to_string();
    let ids = |name: &str| {
        let parsed = solidcraft_ifc::step::parse(&std::fs::read_to_string(path(name)).unwrap()).unwrap();
        let mut by_class = std::collections::BTreeMap::<String, Vec<String>>::new();
        for entity in parsed.entities.values() {
            if let Some(id) = entity.attr(0).as_str().and_then(GlobalId::parse) {
                by_class.entry(entity.name.clone()).or_default().push(id.as_str().to_string());
            }
        }
        by_class
    };
    let (mut first, mut second) = (Session::default(), Session::default());
    assert_eq!(first.doc.name, second.doc.name);
    for s in [&mut first, &mut second] {
        run(s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    }
    run(&mut first, "file.export", json!({"path": path("first.ifc")}));
    run(&mut first, "body.rename", json!({"body": "Block", "name": "Renamed"}));
    run(&mut first, "file.export", json!({"path": path("first-again.ifc")}));
    run(&mut second, "file.export", json!({"path": path("second.ifc")}));
    let (one, again, other) = (ids("first.ifc"), ids("first-again.ifc"), ids("second.ifc"));
    for class in ["IFCPROJECT", "IFCSITE", "IFCBUILDING", "IFCBUILDINGELEMENTPROXY"] {
        assert_eq!(one.get(class).map(Vec::len), Some(1), "{class}");
        assert_eq!(one.get(class), again.get(class), "{class} keeps its id from one export to the next");
    }
    let all =
        |by_class: &std::collections::BTreeMap<String, Vec<String>>| by_class.values().flatten().cloned().collect::<std::collections::BTreeSet<_>>();
    assert!(all(&one).is_disjoint(&all(&other)), "two designs named alike are different objects: {one:?} {other:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_ifc_write_does_not_allocate_persistent_proxy_ids() {
    let dir = scratch("proxy-failed-write");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"}));
    let destination = dir.join("directory.ifc");
    std::fs::create_dir(&destination).unwrap();
    let before = s.doc.clone();
    assert!(s.execute("file.export", &json!({"path": destination.to_string_lossy()})).is_err());
    assert_eq!(s.doc, before);
    assert!(destination.is_dir());
    let _ = std::fs::remove_dir_all(&dir);
}
