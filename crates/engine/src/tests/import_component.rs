//! An imported file becomes a component named after it (#1386): a STEP part is one component
//! with its body, a STEP assembly nested components that mirror the file with a repeated part's
//! placements as occurrences of one component, held together as one rigid group until it is
//! unlocked; a mesh file one component. Undo takes the whole import away, and designs whose
//! imports sit loose in a component open and rebuild as they did.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::Aabb3;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};

use super::run;
use crate::*;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-import-component-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn at(x: f64, y: f64, z: f64) -> [[f64; 4]; 4] {
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]]
}

/// A quarter turn about Z, then moved to (x, y, z).
fn turned(x: f64, y: f64, z: f64) -> [[f64; 4]; 4] {
    [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]]
}

/// `Rig`: a base plate, two `Arm` sub-assemblies (each a 20 × 4 × 4 beam and a `Pin`) and a third
/// `Pin` on its own; one arm is turned a quarter turn. Pins: 2 × 2 × 10. Six bodies in the
/// file: four products, one of them a sub-assembly placed twice.
fn rig_file(dir: &std::path::Path) -> String {
    let plate = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 5.0)).unwrap();
    let beam = box_solid(Vec3::ZERO, Vec3::new(20.0, 4.0, 4.0)).unwrap();
    let pin = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 10.0)).unwrap();
    let part = |name: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: name.into(), body, color: None }],
        children: Vec::new(),
    };
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Rig".into(),
            bodies: Vec::new(),
            children: vec![
                (1, at(0.0, 0.0, 0.0), "Base-1".into()),
                (2, at(10.0, 10.0, 5.0), "Arm-1".into()),
                (2, turned(60.0, 10.0, 5.0), "Arm-2".into()),
                (4, at(90.0, 50.0, 5.0), "Pin-3".into()),
            ],
        },
        part("Base", &plate),
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Arm".into(),
            bodies: Vec::new(),
            children: vec![(3, at(0.0, 0.0, 0.0), "Beam-1".into()), (4, at(18.0, 1.0, 4.0), "Pin-1".into())],
        },
        part("Beam", &beam),
        part("Pin", &pin),
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("rig.step");
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().to_string()
}

/// Where the file itself puts its bodies: their bounding boxes, sorted.
fn file_boxes(path: &str) -> Vec<[i64; 6]> {
    let imp = solidcraft_kernel::step_import(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut out: Vec<[i64; 6]> = imp.bodies.iter().map(|b| key(solidcraft_kernel::measure(&b.body).unwrap().bbox)).collect();
    out.sort();
    out
}

fn key(b: solidcraft_geom::Aabb3) -> [i64; 6] {
    let r = |v: f64| (v * 1000.0).round() as i64;
    [r(b.min.x), r(b.min.y), r(b.min.z), r(b.max.x), r(b.max.y), r(b.max.z)]
}

/// Where the design shows its bodies, sorted.
fn shown_boxes(s: &Session) -> Vec<[i64; 6]> {
    let mut out: Vec<[i64; 6]> = s.world_state().unwrap().bodies.iter().map(|b| key(solidcraft_kernel::measure(&b.body).unwrap().bbox)).collect();
    out.sort();
    out
}

fn components(s: &mut Session) -> Vec<Value> {
    run(s, "component.list", json!({}))["components"].as_array().unwrap().clone()
}

fn component<'a>(list: &'a [Value], name: &str) -> &'a Value {
    list.iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("no component {name}: {list:?}"))
}

fn occurrence_named(s: &Session, name: &str) -> u64 {
    s.doc.occurrences.iter().find(|o| o.name == name).unwrap_or_else(|| panic!("no occurrence {name}")).id
}

/// The world corner of the bodies of one occurrence (by name) nearest -∞.
fn corner_of(s: &Session, occurrence: &str) -> Vec3 {
    let occ = occurrence_named(s, occurrence);
    let path = {
        let mut path = vec![occ];
        let mut parent = s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().parent;
        while parent != 0 {
            let o = s.doc.occurrence_of(parent).unwrap();
            path.insert(0, o.id);
            parent = o.parent;
        }
        path
    };
    let names = s.occurrence_bodies(&path, true).unwrap();
    assert!(!names.is_empty());
    let world = s.world_state().unwrap();
    world.bodies.iter().filter(|b| names.contains(&b.name)).fold(Aabb3::EMPTY, |a, b| a.union(&solidcraft_kernel::measure(&b.body).unwrap().bbox)).min
}

fn close(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-6
}

/// A box exported as `name.step` in `dir`.
fn part_file(dir: &std::path::Path, name: &str) -> String {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 10}));
    let path = dir.join(format!("{name}.step")).to_string_lossy().to_string();
    run(&mut s, "file.export", json!({"path": path}));
    path
}

#[test]
fn a_step_part_comes_in_as_one_component_named_after_the_file() {
    let dir = temp_dir("part");
    let path = part_file(&dir, "bracket");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0]}));
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    let list = components(&mut s);
    assert_eq!(list.len(), 2, "the design and the import: {list:?}");
    let bracket = component(&list, "bracket");
    assert_eq!((r["component"].clone(), r["component_name"].clone()), (bracket["id"].clone(), json!("bracket")), "{r}");
    assert_eq!(bracket["bodies"].as_array().unwrap().len(), 1, "{bracket}");
    assert_eq!(component(&list, &s.doc.name.clone())["bodies"].as_array().unwrap().len(), 1, "my own box stays where it was");
    let feature = r["feature"].as_u64().unwrap();
    assert_eq!(s.doc.feature(feature).unwrap().component, r["component"].as_u64().unwrap());
    // One part: nothing to hold together.
    assert!(s.doc.assembly.joints.is_empty() && r.get("subcomponents").is_none(), "{r}");
    // The active component is still the one I was working in.
    assert_eq!(s.active_component, 0);

    // Opening the file as a design makes the component too, so the browser shows its name.
    let r = run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(r["component_name"], "bracket", "{r}");
    assert_eq!(s.doc.components.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["bracket"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Body folders go out as STEP layers and come back as folders: a body in a nested folder is on
/// the layer its path names (`Frame/Rails`), and inserting the file puts each body into that
/// folder of the import's component, nested as it was; a body in no folder is on no layer and
/// stays loose.
#[test]
fn body_folders_go_out_as_step_layers_and_come_back_as_folders() {
    let dir = temp_dir("layers");
    let mut s = Session::default();
    for corner in [[0, 0, 0], [20, 0, 0], [40, 0, 0]] {
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": corner}));
    }
    let names = body_names(&s);
    let [a, b, c] = [names[0].clone(), names[1].clone(), names[2].clone()];
    let frame = run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Frame", "items": [a]}))["group"].clone();
    run(&mut s, "browser.group", json!({"folder": "bodies", "name": "Rails", "parent": frame, "items": [b]}));
    let path = dir.join("layers.step").to_string_lossy().to_string();
    run(&mut s, "file.export", json!({"path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("PRESENTATION_LAYER_ASSIGNMENT('Frame',").count(), 1, "{text}");
    assert_eq!(text.matches("PRESENTATION_LAYER_ASSIGNMENT('Frame/Rails',").count(), 1, "{text}");
    assert_eq!(text.matches("PRESENTATION_LAYER_ASSIGNMENT(").count(), 2, "{c} is on no layer: {text}");

    let mut n = Session::default();
    let r = run(&mut n, "file.insert_step", json!({"path": path}));
    let component = r["component"].as_u64().unwrap();
    let groups: Vec<_> = n.doc.browser_groups.iter().filter(|g| g.component == component && g.folder == "bodies").collect();
    assert_eq!(groups.len(), 2, "{groups:?}");
    let top = groups.iter().find(|g| g.name == "Frame").unwrap();
    let rails = groups.iter().find(|g| g.name == "Rails").unwrap();
    assert_eq!((top.parent, rails.parent), (None, Some(top.id)), "{groups:?}");
    // Imported bodies are named after the file: each group holds the body at the place of the one
    // that was in its folder.
    let state = n.model.state();
    let left_x = |g: &solidcraft_doc::BrowserGroup| -> Vec<i64> {
        g.item_keys()
            .map(|k| state.bodies.iter().find(|b| b.name == k).unwrap())
            .map(|b| solidcraft_kernel::measure(&b.body).unwrap().bbox.min.x.round() as i64)
            .collect()
    };
    assert_eq!((left_x(top), left_x(rails)), (vec![0], vec![20]), "{groups:?}");
    let foldered: Vec<&str> = groups.iter().flat_map(|g| g.item_keys()).collect();
    assert_eq!(state.bodies.iter().filter(|b| !foldered.contains(&b.name.as_str())).count(), 1, "the third body stays loose");
    // Exported again, the folders are the same layers.
    let again = dir.join("again.step").to_string_lossy().to_string();
    run(&mut n, "file.export", json!({"path": again}));
    let text = std::fs::read_to_string(&again).unwrap();
    assert_eq!(text.matches("PRESENTATION_LAYER_ASSIGNMENT(").count(), 2, "{text}");
    assert!(text.contains("PRESENTATION_LAYER_ASSIGNMENT('Frame/Rails',"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A numbered copy is made for one material name and is reused for that name alone (#25169
/// review): two names that begin with the same 64 characters stay two materials. The first name
/// at 7 and then at 8 g/cm³ makes the name and its copy `<name> (imported 1)`; the second name at
/// 8 g/cm³ is free and comes in under its own name, and the first name at 8 g/cm³ again reuses its
/// copy.
#[test]
fn a_numbered_material_copy_is_reused_for_its_own_name_only() {
    let dir = temp_dir("material-copies");
    let mut one = Session::default();
    run(&mut one, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut one, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    let single = dir.join("single.step").to_string_lossy().to_string();
    run(&mut one, "file.export_step", json!({"path": single}));
    let single = std::fs::read_to_string(&single).unwrap();
    let stem = "x".repeat(64);
    let (first, second) = (format!("{stem} first"), format!("{stem} second"));
    let mut n = Session::default();
    let mut material_of = |name: &str, density: &str, k: usize| {
        let text = single
            .replace("DESCRIPTIVE_REPRESENTATION_ITEM('Steel','Steel')", &format!("DESCRIPTIVE_REPRESENTATION_ITEM('{name}','{name}')"))
            .replace("POSITIVE_RATIO_MEASURE(7.85)", &format!("POSITIVE_RATIO_MEASURE({density})"));
        let path = dir.join(format!("{k}.step")).to_string_lossy().to_string();
        std::fs::write(&path, text).unwrap();
        run(&mut n, "file.insert_step", json!({"path": path}));
        let last = n.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
        n.doc.body_material(&last)
    };
    let made = [material_of(&first, "7.0", 1), material_of(&first, "8.0", 2), material_of(&second, "8.0", 3), material_of(&first, "8.0", 4)];
    // The second name is free: it is its own material, not the first name's copy.
    assert_eq!(made[2], second);
    assert_eq!(made, [first.clone(), format!("{first} (imported 1)"), second.clone(), format!("{first} (imported 1)")]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A body a STEP file gives a colour and a material shows the file's colour, as it did before
/// imports brought materials; a material the user assigns after the import shows its look over
/// that colour, as it always has (#25169 review, raised by CodeRabbit). Saved and opened again, a
/// Paste New copy of its component, and the body after a cut still show the file's colour.
#[test]
fn a_material_assigned_after_import_shows_over_the_files_colour() {
    let dir = temp_dir("material-after-import");
    let mut one = Session::default();
    run(&mut one, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut one, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    run(&mut one, "appearance.assign", json!({"bodies": ["Plate"], "color": "#ff0000"}));
    let path = dir.join("red-steel.step").to_string_lossy().to_string();
    run(&mut one, "file.export_step", json!({"path": path}));
    let mut n = Session::default();
    let component = run(&mut n, "file.insert_step", json!({"path": path}))["component"].as_u64().unwrap();
    let names = |n: &Session| n.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let shown = |n: &Session, name: &str| n.doc.body_color(n.model.state().body(name).unwrap());
    let red = Some([1.0, 0.0, 0.0]);
    let [body] = <[String; 1]>::try_from(names(&n)).unwrap();
    assert_eq!(n.doc.body_material(&body), "Steel");
    assert_eq!(shown(&n, &body), red, "the file's red, not Steel's look");
    let back = solidcraft_doc::Document::from_json(&n.doc.to_json()).unwrap();
    assert_eq!(back.body_color(n.model.state().body(&body).unwrap()), red);
    // A Paste New copy of the component.
    run(&mut n, "component.paste_new", json!({"component": component, "translate": [0, 50, 0]}));
    let copies: Vec<String> = names(&n).into_iter().filter(|b| *b != body).collect();
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert_eq!((n.doc.body_material(&copies[0]), shown(&n, &copies[0])), ("Steel".to_string(), red));
    // The piece of a cut that keeps the body's name keeps its colour and its material from the
    // file, and shows the colour. (A piece split off it has no colour from the file, so it shows
    // its inherited Steel's look, as it would without this.)
    let before = names(&n);
    run(&mut n, "solid.box", json!({"corner": [4, -1, -1], "length": 2, "width": 12, "height": 12, "body_name": "Gap"}));
    run(&mut n, "solid.combine", json!({"target": body, "tools": ["Gap"], "operation": "cut"}));
    let pieces: Vec<String> = names(&n).into_iter().filter(|b| *b == body || !before.contains(b)).collect();
    assert_eq!(pieces.len(), 2, "{pieces:?}");
    assert!(pieces.iter().all(|p| n.doc.body_material(p) == "Steel"), "{pieces:?}");
    assert_eq!(shown(&n, &body), red);
    // The user's Brass, after the import, shows its look.
    run(&mut n, "material.assign", json!({"bodies": [body.clone()], "material": "Brass"}));
    let brass = solidcraft_doc::appearance::material_look("Brass").unwrap().rgb();
    assert_eq!(shown(&n, &body), Some(brass), "the Brass the user picked");
    assert_eq!(shown(&n, &copies[0]), red, "the copy keeps the file's");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A material name the 128-character cut leaves ending in a space is trimmed after the cut (#25169
/// review, raised by CodeRabbit): 127 `a`s and ` b` come in as the 127 `a`s, a design material
/// the design finds again by name, so the body weighs with the file's 7 g/cm³, not the default's.
#[test]
fn a_material_name_cut_before_a_space_is_trimmed() {
    let dir = temp_dir("material-cut");
    let mut one = Session::default();
    run(&mut one, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut one, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    let path = dir.join("single.step").to_string_lossy().to_string();
    run(&mut one, "file.export_step", json!({"path": path}));
    let long = format!("{} b", "a".repeat(127));
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("DESCRIPTIVE_REPRESENTATION_ITEM('Steel','Steel')", &format!("DESCRIPTIVE_REPRESENTATION_ITEM('{long}','{long}')"))
        .replace("POSITIVE_RATIO_MEASURE(7.85)", "POSITIVE_RATIO_MEASURE(7.0)");
    std::fs::write(&path, text).unwrap();
    let mut n = Session::default();
    run(&mut n, "file.insert_step", json!({"path": path}));
    let body = n.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    let name = "a".repeat(127);
    assert_eq!(n.doc.user_materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), [name.as_str()]);
    assert_eq!((n.doc.body_material(&body), n.doc.density(&body)), (name, 7.0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A material name a STEP file states is made one a material library can carry: at most 128
/// bytes, the ` (imported 1)` copy of a name at the limit included, and no control character. So
/// `library.export` still writes the design.
#[test]
fn a_step_material_name_is_one_a_material_library_carries() {
    let dir = temp_dir("material-bytes");
    let mut one = Session::default();
    run(&mut one, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut one, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    let single = dir.join("single.step").to_string_lossy().to_string();
    run(&mut one, "file.export_step", json!({"path": single}));
    let single = std::fs::read_to_string(&single).unwrap();
    let mut n = Session::default();
    let mut material_of = |name: &str, density: &str, k: usize| {
        let text = single
            .replace("DESCRIPTIVE_REPRESENTATION_ITEM('Steel','Steel')", &format!("DESCRIPTIVE_REPRESENTATION_ITEM('{name}','{name}')"))
            .replace("POSITIVE_RATIO_MEASURE(7.85)", &format!("POSITIVE_RATIO_MEASURE({density})"));
        let path = dir.join(format!("{k}.step")).to_string_lossy().to_string();
        std::fs::write(&path, text).unwrap();
        run(&mut n, "file.insert_step", json!({"path": path}));
        let last = n.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
        n.doc.body_material(&last)
    };
    // 100 two-byte characters: 200 bytes.
    let wide = "\\X2\\00E9\\X0\\".repeat(100);
    let long = "x".repeat(128);
    let made = [
        material_of(&wide, "7.0", 1),
        material_of(&long, "7.0", 2),
        material_of(&long, "8.0", 3),
        material_of(&long, "8.0", 4),
        material_of("Oak\\X2\\0007\\X0\\wood", "0.7", 5),
    ];
    let copy = format!("{} (imported 1)", "x".repeat(115));
    assert_eq!(made, ["é".repeat(64), long, copy.clone(), copy, "Oak wood".to_string()]);
    assert_eq!(n.doc.user_materials.len(), 4, "the copy is made once");
    let library = dir.join("materials.json").to_string_lossy().to_string();
    run(&mut n, "library.export", json!({"path": library}));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Physical materials go out as STEP material properties and come back (#25169): a Steel plate
/// comes in as built-in Steel (7.85 g/cm³), a body of a design material as that material with its
/// density, made in the new design (once, however often the file is inserted), and a body of the
/// default material writes and gets no material. A built-in name with another density in the file
/// comes in as a design material of its own, the name followed by ` (imported 1)`.
#[test]
fn physical_materials_go_out_in_step_and_come_back() {
    let dir = temp_dir("materials");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 200, "width": 150, "height": 20, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [300, 0, 0], "body_name": "Spacer"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [400, 0, 0], "body_name": "Block"}));
    run(&mut s, "material.create", json!({"name": "Tool steel", "density_g_cm3": 7.8}));
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    run(&mut s, "material.assign", json!({"bodies": ["Spacer"], "material": "Tool steel"}));
    let path = dir.join("materials.step").to_string_lossy().to_string();
    run(&mut s, "file.export_step", json!({"path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("DESCRIPTIVE_REPRESENTATION_ITEM('Steel','Steel')") && text.contains("POSITIVE_RATIO_MEASURE(7.85)"), "{text}");
    assert!(text.contains("DESCRIPTIVE_REPRESENTATION_ITEM('Tool steel','Tool steel')") && text.contains("POSITIVE_RATIO_MEASURE(7.8)"), "{text}");
    assert_eq!(text.matches("'material name'").count(), 4, "two bodies with a material, two entities each: {text}");

    let mut n = Session::default();
    for _ in 0..2 {
        run(&mut n, "file.insert_step", json!({"path": path}));
    }
    // Each body by where its box starts.
    let state = n.model.state();
    let material_at = |x: i64| -> Vec<String> {
        let mut found: Vec<String> = state
            .bodies
            .iter()
            .filter(|b| solidcraft_kernel::measure(&b.body).unwrap().bbox.min.x.round() as i64 == x)
            .map(|b| n.doc.body_material(&b.name))
            .collect();
        found.dedup();
        found
    };
    assert_eq!(material_at(0), vec!["Steel".to_string()]);
    assert_eq!(material_at(300), vec!["Tool steel".to_string()]);
    assert_eq!(material_at(400), vec![solidcraft_doc::DEFAULT_MATERIAL.to_string()]);
    let made: Vec<(&str, f64)> = n.doc.user_materials.iter().map(|m| (m.name.as_str(), m.density)).collect();
    assert_eq!(made, vec![("Tool steel", 7.8)]);
    let plate = state.bodies.iter().find(|b| solidcraft_kernel::measure(&b.body).unwrap().bbox.min.x.round() as i64 == 0).unwrap();
    assert_eq!(n.doc.density(&plate.name), 7.85);

    let other = dir.join("other.step").to_string_lossy().to_string();
    let mut one = Session::default();
    run(&mut one, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut one, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    let single = dir.join("single.step").to_string_lossy().to_string();
    run(&mut one, "file.export_step", json!({"path": single}));
    let single = std::fs::read_to_string(&single).unwrap();
    assert_eq!(single.matches("POSITIVE_RATIO_MEASURE(7.85)").count(), 1, "{single}");
    std::fs::write(&other, single.replace("POSITIVE_RATIO_MEASURE(7.85)", "POSITIVE_RATIO_MEASURE(7.8)")).unwrap();
    run(&mut n, "file.insert_step", json!({"path": other}));
    let last = n.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    assert_eq!(n.doc.body_material(&last), "Steel (imported 1)");
    assert_eq!(n.doc.density(&last), 7.8);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_step_assembly_comes_in_as_nested_components_with_its_instances() {
    let dir = temp_dir("assembly");
    let path = rig_file(&dir);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    // rig ⊃ Base, Arm (twice; Beam, Pin inside), Pin (once more, directly).
    let list = components(&mut s);
    let names: Vec<&str> = list.iter().filter_map(|c| c["name"].as_str()).collect();
    assert_eq!(names.len(), 6, "{names:?}");
    for n in ["rig", "Base", "Arm", "Beam", "Pin"] {
        assert!(names.contains(&n), "{n} in {names:?}");
    }
    let id = |n: &str| component(&list, n)["id"].as_u64().unwrap();
    let parent = |n: &str| component(&list, n)["parent"].as_u64().unwrap();
    assert_eq!(parent("rig"), 0);
    assert_eq!((parent("Base"), parent("Arm")), (id("rig"), id("rig")));
    assert_eq!((parent("Beam"), parent("Pin")), (id("Arm"), id("Arm")));
    assert_eq!(r["component"], id("rig"), "{r}");
    assert_eq!(r["subcomponents"], 4, "{r}");
    // A repeated part is one component placed again: Arm twice, Pin in the arm and on its own.
    let placements = |c: u64| s.doc.occurrences.iter().filter(|o| o.component == c).count();
    assert_eq!((placements(id("Arm")), placements(id("Pin")), placements(id("Beam"))), (2, 2, 1));
    // Each component holds its own part's body; the file's later instances are not built again.
    let own = |n: &str| component(&list, n)["bodies"].as_array().unwrap().len();
    assert_eq!((own("rig"), own("Base"), own("Arm"), own("Beam"), own("Pin")), (0, 1, 0, 1, 1));
    assert_eq!(s.model.state().bodies.len(), 3, "base, beam and pin, once each");
    // And every body shows where the file puts it.
    assert_eq!(shown_boxes(&s), file_boxes(&path));

    // Saved and opened again, it is the same.
    let design = dir.join("rig.solidcraft").to_string_lossy().to_string();
    run(&mut s, "file.save_as", json!({"path": design}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": design}));
    assert_eq!(shown_boxes(&again), file_boxes(&path));
    assert_eq!(again.doc.components.len(), 5);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #30858: the design contains Asm, Asm uses Mid twice and Mid holds Leaf. Import adds a
/// component for the file. Exporting that component should skip exactly the new design root.
#[test]
fn step_component_export_keeps_shared_parts_and_placements_across_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let mut source = Session::default();
    for name in ["Asm", "Mid", "Leaf"] {
        run(&mut source, "component.create", json!({"name": name}));
    }
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [2, 3, 4]}));
    run(&mut source, "component.activate", json!({"component": "Asm"}));
    run(&mut source, "occurrence.copy", json!({"component": "Mid", "translate": [30, 0, 0]}));
    let mut path = dir.path().join("original.step");
    run(&mut source, "file.export_step", json!({"path": path}));

    let check = |path: &std::path::Path, count| {
        let text = std::fs::read_to_string(path).unwrap();
        assert_eq!(text.matches("PRODUCT(").count(), count, "{path:?}");
        assert_eq!(text.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), count, "{path:?}");
        assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 1, "{path:?}");
    };
    check(&path, 4);
    // The box and its copy 30 mm along X, in thousandths of a millimetre.
    let boxes = [[2000, 3000, 4000, 12000, 13000, 14000], [32000, 3000, 4000, 42000, 13000, 14000]];
    for round in 1..=4 {
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path}));
        assert_eq!(shown_boxes(&s), boxes, "round {round}");
        assert_eq!(s.doc.components.len(), 4);
        let mid = s.doc.components.iter().find(|c| c.name == "Mid").unwrap();
        assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == mid.id).count(), 2);
        if round == 1 {
            let default = dir.path().join("default.step");
            run(&mut s, "file.export_step", json!({"path": default}));
            check(&default, 5);
        }
        path = dir.path().join(format!("round-{round}.step"));
        let reply = run(&mut s, "file.export_step", json!({"path": path, "structure": "component", "stamp": true}));
        assert!(reply["stamp"]["design_hash"].is_string());
        check(&path, 4);
        if round == 1 {
            // #31153's `instance_suffix: false` applies to this export too: no occurrence name
            // keeps its `:n` index.
            let indexed = |path: &std::path::Path| {
                let text = std::fs::read_to_string(path).unwrap();
                let index = |name: &str| name.rsplit_once(':').is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
                text.split("NEXT_ASSEMBLY_USAGE_OCCURRENCE('").skip(1).filter(|rest| rest.split('\'').next().is_some_and(index)).count()
            };
            let clean = dir.path().join("clean.step");
            run(&mut s, "file.export_step", json!({"path": clean, "structure": "component", "instance_suffix": false}));
            check(&clean, 4);
            assert!(indexed(&path) > 0, "the default keeps the index");
            assert_eq!(indexed(&clean), 0);
        }
    }
    assert_eq!(file_boxes(&path.to_string_lossy()), boxes);
}

#[test]
fn step_component_export_refuses_to_drop_bodies_placements_or_flat_options() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keep.step");
    std::fs::write(&path, "previous export").unwrap();
    let refuse = |s: &mut Session, mut params: Value| {
        params["path"] = json!(path);
        params["structure"] = json!("component");
        let error = s.execute("file.export_step", &params).unwrap_err().to_string();
        assert!(error.contains("structure"), "{params}: {error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "previous export");
    };
    let mut s = Session::default();
    refuse(&mut s, json!({}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let body = s.world_state().unwrap().bodies[0].name.clone();
    refuse(&mut s, json!({"bodies": [body]}));
    refuse(&mut s, json!({"pmi": true}));
    refuse(&mut s, json!({"persistent_face_names": true}));
    refuse(&mut s, json!({"face_names": {(body.as_str()): {"F2:top": "inlet"}}}));
    refuse(&mut s, json!({"named_selections": true}));
    for mut params in [json!({"translate": [1, 0, 0]}), json!({"axis": [0, 0, 1], "angle": "90 deg"})] {
        params["occurrence"] = part["occurrence"].clone();
        run(&mut s, "occurrence.move", params);
        refuse(&mut s, json!({}));
        run(&mut s, "edit.undo", json!({}));
    }
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [30, 0, 0]}));
    refuse(&mut s, json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [20, 0, 0]}));
    refuse(&mut s, json!({}));
}

/// #26619 with #30858: `structure: component` writes the component's whole tree, so with a hidden
/// body `visible_only` is refused instead of writing that body. With nothing hidden it changes
/// nothing, and the default export leaves the hidden body out and keeps its component (#31156).
#[test]
fn step_component_export_with_visible_only_refuses_a_hidden_body() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).to_string_lossy().to_string();
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "Shown"}));
    let corner = json!([30, 0, 0]);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner, "operation": "new", "body_name": "Hidden"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let read = |path: &str| {
        let text = std::fs::read_to_string(path).unwrap();
        (text.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), text.matches("MANIFOLD_SOLID_BREP(").count())
    };
    let component = |visible_only| json!({"path": at("part.step"), "structure": "component", "visible_only": visible_only});
    run(&mut s, "file.export_step", component(false));
    let whole = read(&at("part.step"));
    assert_eq!(whole.1, 2);
    run(&mut s, "file.export_step", component(true));
    assert_eq!(read(&at("part.step")), whole, "nothing hidden: the same file");

    let hidden = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).find(|n| n.contains("Hidden")).unwrap();
    run(&mut s, "browser.visibility", json!({"visible": false, "items": [hidden]}));
    assert!(!s.body_visible(&hidden));
    // The default export follows #26619 and #31156: without the hidden body, the shown one in its
    // component, placed by the one link.
    run(&mut s, "file.export_step", json!({"path": at("shown.step"), "visible_only": true}));
    assert_eq!(read(&at("shown.step")), (1, 1));
    let error = s.execute("file.export_step", &component(true)).unwrap_err().to_string();
    assert!(error.contains("`structure: component`") && error.contains("hidden"), "{error}");
    assert_eq!(read(&at("part.step")), whole, "the refused export leaves the file as it was");
    run(&mut s, "file.export_step", component(false));
    assert_eq!(read(&at("part.step")), whole, "without the option, the hidden body too");
}

/// A board: a `resistor` component placed three times, its placements renamed `R1`, `R2` and
/// `C7` as a board's reference designators, exported as `board.step` in `dir`.
fn board_file(dir: &std::path::Path) -> String {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "resistor", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 1, "height": 1, "body_name": "Res"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    for x in [5, 10] {
        run(&mut s, "occurrence.copy", json!({"component": "resistor", "translate": [x, 0, 0]}));
    }
    let placed: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.parent == 0).map(|o| o.id).collect();
    assert_eq!(placed.len(), 3);
    for (id, name) in placed.iter().zip(["R1", "R2", "C7"]) {
        s.doc_mut().occurrences.iter_mut().find(|o| o.id == *id).unwrap().name = name.to_string();
    }
    let path = dir.join("board.step").to_string_lossy().to_string();
    run(&mut s, "file.export", json!({"path": path}));
    path
}

/// The names of the placements of the component named `name`, in the order they were made.
fn placement_names(s: &mut Session, name: &str) -> Vec<String> {
    let list = components(s);
    let id = component(&list, name)["id"].as_u64().unwrap();
    s.doc.occurrences.iter().filter(|o| o.component == id).map(|o| o.name.clone()).collect()
}

/// An assembly's placements keep the names the file gives them (#29257: a board tool writes its
/// reference designators there): exported and inserted again, they are the names they had, and
/// the bodies of the later placements are named after them. A name a writer makes from
/// its own tree (`=>[0:1:1:9]`) with a bare number for an id says nothing, so that placement
/// gets the component's name and its number.
#[test]
fn a_step_assemblys_placements_keep_the_names_the_file_gives_them() {
    let dir = temp_dir("occurrence-names");
    let path = board_file(&dir);
    let text = std::fs::read_to_string(&path).unwrap();
    for name in ["R1", "R2", "C7"] {
        assert!(text.contains(&format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('{name}','{name}',")), "{name}: {text}");
    }
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(placement_names(&mut s, "resistor"), ["R1", "R2", "C7"]);
    let mut bodies: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    bodies.sort();
    assert_eq!(bodies, ["Res", "Res (board:1/C7)", "Res (board:1/R2)"]);

    let labelled = dir.join("labelled.step");
    std::fs::write(&labelled, text.replace("NEXT_ASSEMBLY_USAGE_OCCURRENCE('C7','C7',", "NEXT_ASSEMBLY_USAGE_OCCURRENCE('3','=>[0:1:1:9]',"))
        .unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": labelled.to_string_lossy()}));
    assert_eq!(placement_names(&mut s, "resistor"), ["R1", "R2", "resistor:3"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #30170: a subassembly whose only part was already read for another one still gets its file,
/// with that part linked in it.
#[test]
fn split_to_files_writes_a_subassembly_that_shares_all_its_parts() {
    let dir = temp_dir("split-shared-part");
    let p = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let q = box_solid(Vec3::ZERO, Vec3::new(5.0, 5.0, 5.0)).unwrap();
    let part = |name: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: name.into(), body, color: None }],
        children: Vec::new(),
    };
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "TOP".into(),
            bodies: Vec::new(),
            children: vec![(1, at(0.0, 0.0, 0.0), "A-1".into()), (4, at(0.0, 40.0, 0.0), "S1-1".into())],
        },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "A".into(),
            bodies: Vec::new(),
            children: vec![(2, at(0.0, 0.0, 0.0), "P-1".into()), (3, at(20.0, 0.0, 0.0), "Q-1".into())],
        },
        part("P", &p),
        part("Q", &q),
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "S1".into(),
            bodies: Vec::new(),
            children: vec![(2, at(0.0, 0.0, 0.0), "P-2".into())],
        },
    ];
    let path = dir.join("shared.step");
    std::fs::write(&path, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy(), "split_to_files": true, "split_folder": out.to_string_lossy()}));
    assert_eq!(r["split_files"].as_array().map(Vec::len), Some(5), "{r}");
    let mut sub = Session::default();
    run(&mut sub, "doc.open", json!({"path": out.join("S1.sc").to_string_lossy()}));
    assert_eq!(sub.world_state().unwrap().bodies.len(), 1, "S1 links P");
    assert_eq!(s.world_state().unwrap().bodies.len(), 3, "P twice and Q");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #30206: Open CASCADE's name for a part it has no name for is not taken as the body's name:
/// with no named product it is the file's name, flattened or not.
#[test]
fn a_translators_made_up_name_gives_way_to_the_files() {
    let dir = temp_dir("translator-name");
    let path = bracket_step(&dir, StepHeader::default());
    let text = std::fs::read_to_string(&path).unwrap();
    let made_up = "'Open CASCADE STEP translator 7.8 1'";
    let text = text.replace("'Bracket'", made_up).replace("'Wspornik'", "''");
    std::fs::write(&path, text).unwrap();
    for flatten in [false, true] {
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path, "flatten": flatten}));
        assert_eq!(body_names(&s), ["bracket"], "flatten: {flatten}");
        assert!(s.doc.components.iter().all(|c| !c.name.contains("translator")), "{:?}", s.doc.components);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The import's bodies by name, sorted.
fn body_names(s: &Session) -> Vec<String> {
    let mut names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    names.sort();
    names
}

/// A placement the file names as SolidCraft names placements (`resistor:1`, which its export
/// writes for a design whose placements keep their usual names) comes back with that name, not
/// `resistor:1 (2)`: the name the import gave it first is its own, not another placement's. A name
/// a placement gave up for the file's is free for a later placement.
#[test]
fn placements_named_as_solidcraft_names_them_keep_those_names() {
    let dir = temp_dir("usual-names");
    let text = std::fs::read_to_string(board_file(&dir)).unwrap();
    let named = |names: [&str; 3]| {
        let mut t = text.clone();
        for (old, new) in ["R1", "R2", "C7"].iter().zip(names) {
            t = t.replace(&format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('{old}','{old}',"), &format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('{new}','{new}',"));
        }
        t
    };
    for names in [["resistor:1", "resistor:2", "resistor:3"], ["R1", "resistor:1", "resistor:2"]] {
        let path = dir.join("named.step");
        std::fs::write(&path, named(names)).unwrap();
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        assert_eq!(placement_names(&mut s, "resistor"), names);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two sub-assemblies alike in everything but the names of their placements (each footprint of
/// a board its own product, all named `Module`, placing the same part as `R1` in one and `R2` in
/// the other) are two components, so each keeps its placement's name.
#[test]
fn alike_subassemblies_keep_the_names_of_their_own_placements() {
    let dir = temp_dir("alike-modules");
    let res = box_solid(Vec3::ZERO, Vec3::new(2.0, 1.0, 1.0)).unwrap();
    let module = |name: &str, placement: &str| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: Vec::new(),
        children: vec![(3, at(0.0, 0.0, 0.0), placement.into())],
    };
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Board".into(),
            bodies: Vec::new(),
            children: vec![(1, at(0.0, 0.0, 0.0), "Module-1".into()), (2, at(10.0, 0.0, 0.0), "Module-2".into())],
        },
        module("Module", "R1"),
        // Written under another name, then renamed in the text: the writer keeps one product per
        // name.
        module("Twin", "R2"),
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "resistor".into(),
            bodies: vec![ExportBody { name: "Res".into(), body: &res, color: None }],
            children: Vec::new(),
        },
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap().replace("'Twin'", "'Module'");
    assert!(!text.contains("Twin"), "{text}");
    let path = dir.join("modules.step");
    std::fs::write(&path, text).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    assert_eq!(placement_names(&mut s, "resistor"), ["R1", "R2"]);
    assert_eq!(shown_boxes(&s), file_boxes(&path.to_string_lossy()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `flatten` brings an assembly in as bodies of the import's one component: no subcomponents,
/// occurrences or joints, a part placed twice one body per placement where the file places it,
/// and each body named after the part it belongs to, an exporter's placeholder name (Open
/// CASCADE names its sub-shapes `Open CASCADE STEP translator …`) giving way to its part's. The
/// design opens, undoes, redoes and rebuilds to the same bodies.
#[test]
fn a_flattened_step_assembly_is_one_component_of_bodies_where_the_file_places_them() {
    let dir = temp_dir("flatten");
    let path = rig_file(&dir);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "flatten": true, "folder": true}));
    assert!(r.get("subcomponents").is_none() && r.get("rigid_members").is_none() && r.get("group").is_none(), "{r}");
    assert_eq!(s.doc.components.len(), 1, "only the import's own component");
    assert_eq!(s.doc.occurrences.len(), 1, "and its one occurrence");
    assert!(s.doc.assembly.joints.is_empty() && s.doc.assembly.rigid_groups.is_empty(), "no joints and no rigid group");
    let list = components(&mut s);
    assert_eq!(component(&list, "rig")["bodies"].as_array().unwrap().len(), 6, "{list:?}");
    // Every placement is a body, where the file puts it.
    assert_eq!(shown_boxes(&s), file_boxes(&path));
    let names = ["Arm: Beam", "Arm: Beam (2)", "Arm: Pin", "Arm: Pin (2)", "Base", "Pin"];
    assert_eq!(body_names(&s), names);

    let again = |s: &Session| (body_names(s), shown_boxes(s));
    let before = again(&s);
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(again(&s), before, "rebuilt");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().bodies.is_empty() && s.doc.components.is_empty(), "undo takes it away");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(again(&s), before, "redone");
    let design = dir.join("flat.sc").to_string_lossy().to_string();
    run(&mut s, "file.save_as", json!({"path": design}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": design}));
    assert_eq!(again(&opened), before, "opened");
    assert_eq!((opened.doc.components.len(), opened.doc.occurrences.len()), (1, 1));

    // Saved by a reader that left out a body a nested import skips (a later placement of a
    // part, #13382), the flat import still builds it: a nested one's skip is not carried over.
    let nested = {
        let mut n = Session::default();
        run(&mut n, "file.insert_step", json!({"path": path}));
        match &n.doc.features[0].kind {
            solidcraft_doc::FeatureKind::Import { skip, .. } => skip.clone(),
            _ => panic!("no Import"),
        }
    };
    let gone = *nested.last().expect("the rig's later placements are skipped nested") as usize;
    let mut older = (*s.doc).clone();
    let f = older.features.iter_mut().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Import { .. })).unwrap();
    f.body_names.remove(gone);
    fn renumber(nodes: &mut [solidcraft_doc::kernel::StepNode], gone: usize) {
        for n in nodes {
            n.bodies = n.bodies.iter().filter(|b| **b != gone).map(|b| if *b > gone { b - 1 } else { *b }).collect();
            renumber(&mut n.children, gone);
        }
    }
    if let solidcraft_doc::FeatureKind::Import { components, skip, .. } = &mut f.kind {
        renumber(components, gone);
        assert!(skip.is_empty(), "a flat import skips nothing: {skip:?}");
    }
    let older = Session::opened(older, None);
    assert_eq!(shown_boxes(&older), file_boxes(&path), "every placement is built");

    // A sub-shape the exporter names for itself, in a part placed twice, is named after the part.
    let pin = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 10.0)).unwrap();
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Board".into(),
            bodies: Vec::new(),
            children: vec![(1, at(0.0, 0.0, 0.0), "U1".into()), (1, at(5.0, 0.0, 0.0), "U2".into())],
        },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "U1".into(),
            bodies: Vec::new(),
            children: vec![(2, at(0.0, 0.0, 0.0), "Shape".into())],
        },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Open CASCADE STEP translator 7.5 1.1".into(),
            bodies: vec![ExportBody { name: String::new(), body: &pin, color: None }],
            children: Vec::new(),
        },
    ];
    let board = dir.join("board.step");
    std::fs::write(&board, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();
    let mut s = Session::default();
    let plain = run(&mut s, "file.insert_step", json!({"path": board.to_string_lossy()}));
    assert_eq!(plain["bodies"], json!(["U1"]), "nested, the part's name too (#30206): {plain}");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": board.to_string_lossy(), "flatten": true}));
    assert_eq!(body_names(&s), ["U1", "U1 (2)"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file inserted again, flattened, after the bodies of its earlier nested import were removed:
/// bodies whose names still carry `body_components` / `body_offsets` entries from the earlier
/// import take fresh names (`Base (2)`, `Pin (2)`), so all 6 go in the new import's own component
/// where the file places them while the shared entries — and earlier features that depend on them,
/// such as component envelopes of `Base` and `Pin` — stay unchanged across full rebuilds.
#[test]
fn a_flattened_import_keeps_its_bodies_when_an_earlier_part_had_their_names() {
    let dir = temp_dir("flatten-again");
    let path = rig_file(&dir);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let earlier = body_names(&s);
    // Earlier features that read the first import's bodies through `body_components` and
    // `body_offsets`: envelopes of the `Base` and `Pin` subcomponents.
    let base_env_feat = run(&mut s, "solid.bounding_solid", json!({"component": "Base", "body_name": "BaseEnvelope"}))["feature"].as_u64().unwrap();
    let pin_env_feat = run(&mut s, "solid.bounding_solid", json!({"component": "Pin", "body_name": "PinEnvelope"}))["feature"].as_u64().unwrap();
    let body_box = |s: &Session, name: &str| key(solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().bbox);
    let base_env_before = body_box(&s, "BaseEnvelope");
    let pin_env_before = body_box(&s, "PinEnvelope");
    let old_components = s.doc.body_components.clone();
    let old_offsets = s.doc.body_offsets.clone();
    assert!(old_components.contains_key("Base") && old_components.contains_key("Pin"), "{old_components:?}");
    assert!(!old_offsets.is_empty(), "nested import records offsets");

    run(&mut s, "solid.remove", json!({"bodies": earlier}));
    assert_eq!(body_names(&s), ["BaseEnvelope", "PinEnvelope"]);

    let r = run(&mut s, "file.insert_step", json!({"path": path, "flatten": true}));
    let (top, feature) = (r["component"].as_u64().unwrap(), r["feature"].as_u64().unwrap());
    let state = s.model.state();
    let built: Vec<&solidcraft_doc::ModelBody> = state.bodies.iter().filter(|b| b.feature == feature).collect();
    assert_eq!(built.len(), 6, "{r}");
    for b in &built {
        assert!(!old_components.contains_key(&b.name) && !old_offsets.contains_key(&b.name), "{} must not reuse a stale entry", b.name);
        assert_eq!(s.doc.model_body_component(b), top, "{} is in the import's component", b.name);
        assert!(s.doc.model_body_offset(b).is_none(), "{} keeps the file's frame", b.name);
    }
    let mut built_names: Vec<String> = built.iter().map(|b| b.name.clone()).collect();
    built_names.sort();
    assert_eq!(built_names, ["Arm: Beam", "Arm: Beam (2)", "Arm: Pin", "Arm: Pin (2)", "Base (2)", "Pin (2)"]);
    // Shared ownership/offset entries for earlier timeline states are untouched.
    assert_eq!(s.doc.body_components, old_components);
    assert_eq!(s.doc.body_offsets, old_offsets);
    let list = components(&mut s);
    let own = list.iter().find(|c| c["id"] == top).unwrap()["bodies"].as_array().unwrap().len();
    assert_eq!(own, 6, "{list:?}");
    // Each body of the new import once, where the file puts it.
    let mut import_boxes: Vec<[i64; 6]> = s
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .filter(|b| b.feature == feature)
        .map(|b| key(solidcraft_kernel::measure(&b.body).unwrap().bbox))
        .collect();
    import_boxes.sort();
    assert_eq!(import_boxes, file_boxes(&path));

    // Rebuilding the whole timeline keeps both earlier envelopes valid and unchanged.
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.result(base_env_feat).and_then(|r| r.error.as_deref()).is_none(), "{:?}", s.model.result(base_env_feat));
    assert!(s.model.result(pin_env_feat).and_then(|r| r.error.as_deref()).is_none(), "{:?}", s.model.result(pin_env_feat));
    assert_eq!(body_box(&s, "BaseEnvelope"), base_env_before);
    assert_eq!(body_box(&s, "PinEnvelope"), pin_env_before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Inserting the same STEP assembly again (nested, not flattened) after removing the earlier
/// import's bodies also leaves the earlier entries in `body_components` / `body_offsets` untouched
/// by giving the new bodies fresh names, so earlier component envelopes stay unchanged.
#[test]
fn a_nested_reimport_keeps_earlier_component_envelopes_unchanged() {
    let dir = temp_dir("nested-again");
    let path = rig_file(&dir);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let earlier = body_names(&s);
    let base_env_feat = run(&mut s, "solid.bounding_solid", json!({"component": "Base", "body_name": "BaseEnvelope"}))["feature"].as_u64().unwrap();
    let pin_env_feat = run(&mut s, "solid.bounding_solid", json!({"component": "Pin", "body_name": "PinEnvelope"}))["feature"].as_u64().unwrap();
    let body_box = |s: &Session, name: &str| key(solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().bbox);
    let base_env_before = body_box(&s, "BaseEnvelope");
    let pin_env_before = body_box(&s, "PinEnvelope");
    let old_components = s.doc.body_components.clone();
    let old_offsets = s.doc.body_offsets.clone();

    run(&mut s, "solid.remove", json!({"bodies": earlier}));
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    let feature = r["feature"].as_u64().unwrap();
    let mut built_names: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect();
    built_names.sort();
    assert_eq!(built_names, ["Base (2)", "Beam (2)", "Pin (2)"]);
    // Every earlier mapping still points to the first import's component and offset.
    for (name, comp) in &old_components {
        assert_eq!(s.doc.body_components.get(name), Some(comp), "{name}");
    }
    for (name, mat) in &old_offsets {
        assert_eq!(s.doc.body_offsets.get(name), Some(mat), "{name}");
    }
    let mut import_boxes: Vec<[i64; 6]> = s
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .filter(|b| b.feature == feature)
        .map(|b| key(solidcraft_kernel::measure(&b.body).unwrap().bbox))
        .collect();
    import_boxes.sort();
    assert_eq!(import_boxes, file_boxes(&path));

    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.result(base_env_feat).and_then(|r| r.error.as_deref()).is_none(), "{:?}", s.model.result(base_env_feat));
    assert!(s.model.result(pin_env_feat).and_then(|r| r.error.as_deref()).is_none(), "{:?}", s.model.result(pin_env_feat));
    assert_eq!(body_box(&s, "BaseEnvelope"), base_env_before);
    assert_eq!(body_box(&s, "PinEnvelope"), pin_env_before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `flatten` with `reader: "cadmpeg"`: the records route's product tree is flattened the same
/// way, every placement a body of the import's one component where the file places it, named
/// after its part as with SolidCraft's reader, and it rebuilds to the same bodies.
#[test]
fn a_flattened_step_assembly_read_by_cadmpeg_is_the_same_bodies() {
    let dir = temp_dir("flatten-cadmpeg");
    let path = rig_file(&dir);
    let mut ours = Session::default();
    run(&mut ours, "file.insert_step", json!({"path": path, "flatten": true}));
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "flatten": true, "reader": "cadmpeg"}));
    assert!(r.get("subcomponents").is_none() && r.get("rigid_joints").is_none(), "{r}");
    assert_eq!((s.doc.components.len(), s.doc.occurrences.len()), (1, 1), "only the import's own component");
    assert!(s.doc.assembly.joints.is_empty());
    assert!(matches!(&s.doc.features[0].kind, solidcraft_doc::FeatureKind::Import { skip, .. } if skip.is_empty()), "a flat import skips nothing");
    assert_eq!(shown_boxes(&s), file_boxes(&path));
    assert_eq!(body_names(&s), body_names(&ours));
    let before = (body_names(&s), shown_boxes(&s));
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!((body_names(&s), shown_boxes(&s)), before, "rebuilt");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each occurrence's degrees of freedom, as `joint.list` gives them.
fn dofs(s: &mut Session) -> (std::collections::BTreeMap<u64, u64>, Value) {
    let r = run(s, "joint.list", json!({}));
    let dof = r["dof"].as_array().unwrap().iter().map(|d| (d["occurrence"].as_u64().unwrap(), d["dof"].as_u64().unwrap())).collect();
    (dof, r)
}

#[test]
fn an_imported_assembly_moves_as_one_until_it_is_unlocked() {
    let dir = temp_dir("rigid");
    let path = rig_file(&dir);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let rig = occurrence_named(&s, "rig:1");
    let inside: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.id != rig).map(|o| o.id).collect();
    assert_eq!(inside.len(), 6);
    let pin = corner_of(&s, "Pin-3");
    let arm = corner_of(&s, "Arm-1");

    // The whole import is one rigid body: no part of it moves against the others. One rigid
    // group holds it, not a joint per placement.
    let (dof, r) = dofs(&mut s);
    assert!(r["conflicts"].as_array().unwrap().is_empty(), "{r}");
    assert!(s.doc.assembly.joints.is_empty(), "{r}");
    assert_eq!(
        r["rigid_groups"],
        json!([{"id": s.doc.assembly.rigid_groups[0].id, "name": "rig", "component": s.doc.components.iter().find(|c| c.name == "rig").unwrap().id, "members": 6}]),
        "{r}"
    );
    for o in &inside {
        assert_eq!(dof.get(o), dof.get(&rig), "occurrence {o} moves only with the import: {r}");
    }
    // The design's first part is grounded when it comes in; free, it moves.
    run(&mut s, "occurrence.ground", json!({"occurrence": "rig:1", "grounded": false}));

    // Moving the import's component moves everything in it.
    run(&mut s, "occurrence.move", json!({"occurrence": "rig:1", "translate": [0, 0, 50]}));
    assert!(close(corner_of(&s, "Pin-3"), pin + Vec3::new(0.0, 0.0, 50.0)), "{:?}", corner_of(&s, "Pin-3"));
    assert!(close(corner_of(&s, "Arm-1"), arm + Vec3::new(0.0, 0.0, 50.0)));
    // A part inside doesn't move on its own; the refusal says what to move instead.
    for part in ["Pin-3", "Pin-1"] {
        let e = s.execute("occurrence.move", &json!({"occurrence": part, "translate": [30, 0, 0]})).unwrap_err().to_string();
        assert!(e.contains("move rig"), "{e}");
    }
    assert!(close(corner_of(&s, "Pin-3"), pin + Vec3::new(0.0, 0.0, 50.0)));

    // Next to a grounded part of mine the import is still one rigid body.
    run(&mut s, "component.create", json!({"name": "Mine"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-50, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Mine:1", "grounded": true}));
    let (dof, r) = dofs(&mut s);
    for o in &inside {
        assert_eq!(dof.get(o), dof.get(&rig), "{r}");
    }
    assert!(r["conflicts"].as_array().unwrap().is_empty(), "{r}");

    // A joint from my part to a part inside the import moves the whole import there.
    let arm_now = corner_of(&s, "Arm-1");
    let pin_now = corner_of(&s, "Pin-3");
    let mine = occurrence_named(&s, "Mine:1");
    let pin1 = occurrence_named(&s, "Pin-1");
    let slider = run(&mut s, "joint.as_built", json!({"type": "slider", "a": mine, "b": pin1, "name": "Slide"}));
    run(&mut s, "joint.drive", json!({"joint": slider["joint"], "value": 7}));
    let shift = corner_of(&s, "Pin-3") - pin_now;
    assert!(shift.dist(Vec3::ZERO) > 1e-6, "the import moved");
    assert!(close(corner_of(&s, "Arm-1"), arm_now + shift), "the arm moved with the pin: {:?} {:?}", corner_of(&s, "Arm-1"), arm_now + shift);
    run(&mut s, "joint.delete", json!({"joint": slider["joint"]}));
    let pin = corner_of(&s, "Pin-3") - Vec3::new(0.0, 0.0, 50.0);
    let arm = corner_of(&s, "Arm-1") - Vec3::new(0.0, 0.0, 50.0);

    // A component inside the import is held by the import's group: unlocking it says so.
    let e = s.execute("component.unlock", &json!({"component": "Pin"})).unwrap_err().to_string();
    assert!(e.contains("`rig`"), "{e}");

    // Unlocked (one undo step), the parts move one by one.
    let undo = s.undo.len();
    let r = run(&mut s, "component.unlock", json!({"component": "rig"}));
    assert!(r["rigid_group"].is_u64() && s.doc.assembly.rigid_groups.is_empty(), "{r}");
    assert_eq!(s.undo.len(), undo + 1);
    run(&mut s, "occurrence.move", json!({"occurrence": "Pin-3", "translate": [30, 0, 0]}));
    assert!(close(corner_of(&s, "Pin-3"), pin + Vec3::new(30.0, 0.0, 50.0)), "{:?}", corner_of(&s, "Pin-3"));
    assert!(close(corner_of(&s, "Arm-1"), arm + Vec3::new(0.0, 0.0, 50.0)), "the others stay");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly.rigid_groups.len(), 1, "undo locks it again");
    assert!(s.execute("component.unlock", &json!({"component": "Mine"})).is_err(), "nothing holds my own component");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The box around boxes.
fn union(boxes: &[[i64; 6]]) -> [i64; 6] {
    let mut u = [i64::MAX, i64::MAX, i64::MAX, i64::MIN, i64::MIN, i64::MIN];
    for b in boxes {
        for i in 0..3 {
            u[i] = u[i].min(b[i]);
            u[i + 3] = u[i + 3].max(b[i + 3]);
        }
    }
    u
}

/// The world box of the body `name`, and that of every other body.
fn envelope_and_parts(s: &Session, name: &str) -> ([i64; 6], [i64; 6]) {
    let world = s.world_state().unwrap();
    let boxed = |b: &solidcraft_doc::ModelBody| key(solidcraft_kernel::measure(&b.body).unwrap().bbox);
    let parts: Vec<[i64; 6]> = world.bodies.iter().filter(|b| b.name != name).map(boxed).collect();
    (boxed(world.body(name).unwrap()), union(&parts))
}

/// `envelope: "box"` keeps a hidden box around every body the import placed, the turned arm and
/// each repeated part included, in the import's component: it moves with the import, and is
/// built again around a part moved once the import is unlocked.
#[test]
fn an_import_with_an_envelope_keeps_a_hidden_box_around_its_parts() {
    let dir = temp_dir("envelope");
    let path = rig_file(&dir);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "envelope": "box"}));
    assert_eq!(r["envelope"], "rig Envelope", "{r}");
    assert!(s.visibility.hidden_bodies.iter().any(|b| b == "rig Envelope"), "{:?}", s.visibility.hidden_bodies);
    let rig = s.doc.find_component("rig").unwrap();
    assert_eq!(s.doc.features.last().map(|f| f.component), Some(rig));
    let (envelope, parts) = envelope_and_parts(&s, "rig Envelope");
    assert_eq!(envelope, union(&file_boxes(&path)));
    assert_eq!(envelope, parts);

    run(&mut s, "occurrence.ground", json!({"occurrence": "rig:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "rig:1", "translate": [0, 0, 50]}));
    let (moved, parts) = envelope_and_parts(&s, "rig Envelope");
    assert_eq!(moved, parts);
    assert_eq!(moved[2], envelope[2] + 50_000, "{moved:?}");

    run(&mut s, "component.unlock", json!({"component": "rig"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Pin-3", "translate": [0, 0, 30]}));
    let (grown, parts) = envelope_and_parts(&s, "rig Envelope");
    assert_eq!(grown, parts);
    assert_ne!(grown, moved, "the pin left the old box");
    let _ = std::fs::remove_dir_all(&dir);
}

/// With `flatten`, the envelope is a box around the bodies of the import's one component, every
/// placement included, and it is that component's only addition: no subcomponent holds it.
#[test]
fn a_flattened_import_with_an_envelope_keeps_a_box_around_its_bodies() {
    let dir = temp_dir("flat-envelope");
    let path = rig_file(&dir);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "flatten": true, "envelope": "box"}));
    assert_eq!(r["envelope"], "rig Envelope", "{r}");
    assert!(r.get("subcomponents").is_none(), "{r}");
    assert!(s.visibility.hidden_bodies.iter().any(|b| b == "rig Envelope"), "{:?}", s.visibility.hidden_bodies);
    assert_eq!((s.doc.components.len(), s.doc.occurrences.len()), (1, 1), "still one component");
    let rig = s.doc.find_component("rig").unwrap();
    assert_eq!(s.doc.features.last().map(|f| f.component), Some(rig));
    let (envelope, parts) = envelope_and_parts(&s, "rig Envelope");
    assert_eq!(envelope, union(&file_boxes(&path)));
    assert_eq!(envelope, parts);

    run(&mut s, "occurrence.ground", json!({"occurrence": "rig:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "rig:1", "translate": [0, 0, 50]}));
    let (moved, parts) = envelope_and_parts(&s, "rig Envelope");
    assert_eq!(moved, parts);
    assert_eq!(moved[2], envelope[2] + 50_000, "{moved:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An import's rigid group holds the parts the import placed, and only those: it survives save
/// and reopen when it is the design's only assembly record, a part placed inside the import later
/// moves on its own, and an assembly imported inside another is released by its own unlock.
#[test]
fn an_imports_rigid_group_holds_the_parts_it_placed() {
    let dir = temp_dir("rigid-members");
    let path = rig_file(&dir);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let [group] = s.doc.assembly.rigid_groups.as_slice() else { panic!("{:?}", s.doc.assembly.rigid_groups) };
    assert_eq!(group.members.len(), 6);
    assert!(s.doc.assembly.joints.is_empty(), "the group is the only assembly record");

    // Saved and opened again, the group is there.
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.assembly.rigid_groups, s.doc.assembly.rigid_groups);

    // A part placed inside the import afterwards is not held.
    run(&mut s, "component.activate", json!({"component": "rig"}));
    run(&mut s, "component.create", json!({"name": "Mine"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-50, 0, 0]}));
    let mine = occurrence_named(&s, "Mine:1");
    assert!(s.held_by_rigid_group(mine).is_none(), "my own part moves on its own");
    assert!(s.held_by_rigid_group(occurrence_named(&s, "Pin-3")).is_some(), "the import's parts are still held");

    // A second assembly imported inside the first: unlocking it releases its parts, not the first's.
    run(&mut s, "component.activate", json!({"component": "rig"}));
    let inner = run(&mut s, "file.insert_step", json!({"path": path, "name": "Inner"}))["component"].as_u64().unwrap();
    assert_eq!(s.doc.assembly.rigid_groups.len(), 2);
    run(&mut s, "component.unlock", json!({"component": inner}));
    let [left] = s.doc.assembly.rigid_groups.as_slice() else { panic!("{:?}", s.doc.assembly.rigid_groups) };
    assert_eq!(left.name, "rig");
    let inner_part = s.doc.occurrences.iter().find(|o| o.parent != 0 && s.doc.component_within(o.parent, inner)).unwrap().id;
    assert!(s.held_by_rigid_group(inner_part).is_none(), "the inner import's parts are free");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Paste New of a later placement of an imported assembly copies its rigid group too: the
/// copy's parts are held, as a copy of the first placement's would be.
#[test]
fn paste_new_of_a_later_placement_of_an_import_copies_its_rigid_group() {
    let dir = temp_dir("rigid-paste");
    let path = rig_file(&dir);
    let mut s = Session::default();
    let rig = run(&mut s, "file.insert_step", json!({"path": path}))["component"].as_u64().unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"component": rig, "translate": [200, 0, 0]}))["occurrence"].as_u64().unwrap();
    let copied = run(&mut s, "component.paste_new", json!({"component": rig, "occurrence": second, "translate": [0, 200, 0]}));
    let copy = copied["component"].as_u64().unwrap();
    assert_ne!(copy, rig);
    let group = s.doc.rigid_group_of(copy).unwrap_or_else(|| panic!("no group for the copy: {:?}", s.doc.assembly.rigid_groups));
    assert_eq!(s.doc.rigid_group_members(group).len(), 6, "{group:?}");
    let original = s.doc.rigid_group_of(rig).unwrap();
    assert!(group.members.iter().all(|m| !original.members.contains(m)), "the copy holds its own parts");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_mesh_file_comes_in_as_one_component() {
    let dir = temp_dir("stl");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let stl = dir.join("cube.stl").to_string_lossy().to_string();
    run(&mut s, "file.save_mesh", json!({"path": stl}));
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_mesh", json!({"path": stl}));
    assert_eq!(r["component_name"], "cube", "{r}");
    let list = components(&mut s);
    assert_eq!(list.len(), 2);
    assert_eq!(component(&list, "cube")["bodies"].as_array().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 10 x 20 x 30 box with its low corner at (100, 50, 7), saved as `block.stl` in `dir`.
fn off_origin_stl(dir: &std::path::Path) -> String {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "corner": [100, 50, 7]}));
    let stl = dir.join("block.stl").to_string_lossy().to_string();
    run(&mut s, "file.save_mesh", json!({"path": stl}));
    stl
}

/// The one box the design shows.
fn only_box(s: &Session) -> [i64; 6] {
    let boxes = shown_boxes(s);
    assert_eq!(boxes.len(), 1, "{boxes:?}");
    boxes[0]
}

/// Insert Mesh's `origin` (#12543): off, the mesh stays where its file puts it; on, its box is
/// centred on X and Y with its base on Z = 0, by moving the import's occurrence, and the reply
/// says by how much. A unit scales the mesh first, so the scaled box is the one centred.
#[test]
fn a_mesh_import_moves_to_the_origin_only_when_asked() {
    let dir = temp_dir("origin");
    let stl = off_origin_stl(&dir);
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_mesh", json!({"path": stl}));
    assert!(r.get("moved_to_origin").is_none(), "{r}");
    assert_eq!(only_box(&s), [100_000, 50_000, 7_000, 110_000, 70_000, 37_000], "the file's coordinates by default");

    let mut s = Session::default();
    let r = run(&mut s, "file.insert_mesh", json!({"path": stl, "origin": true}));
    assert_eq!(only_box(&s), [-5_000, -10_000, 0, 5_000, 10_000, 30_000], "centred on X and Y, base on Z = 0");
    assert_eq!(r["moved_to_origin"], json!([-105.0, -60.0, -7.0]), "{r}");
    let occ = r["occurrence"].as_u64().unwrap();
    let placed = s.doc.occurrences.iter().find(|o| o.id == occ).unwrap().transform;
    assert_eq!(placed[3], [-105.0, -60.0, -7.0, 1.0], "the occurrence carries the move");
    // One undo step takes the whole import, move and all, away.
    run(&mut s, "edit.undo", json!({}));
    assert!(s.world_state().unwrap().bodies.is_empty());

    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": stl, "origin": true, "units": "cm"}));
    assert_eq!(only_box(&s), [-50_000, -100_000, 0, 50_000, 100_000, 300_000], "scaled to millimetres, then centred");

    let mut s = Session::default();
    let e = s.execute("file.insert_mesh", &json!({"path": stl, "origin": "yes"})).unwrap_err().to_string();
    assert!(e.contains("`origin` must be true"), "{e}");
    assert!(s.doc.features.is_empty(), "a refused import adds nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `origin` is the origin of the component the mesh is inserted into, wherever that component
/// is placed; and opening a mesh file as a design takes it too.
#[test]
fn a_mesh_moved_to_the_origin_sits_on_the_active_components_origin() {
    let dir = temp_dir("origin-active");
    let stl = off_origin_stl(&dir);
    let mut s = Session::default();
    let holder = run(&mut s, "component.create", json!({"name": "Holder", "grounded": false}));
    // Made active as it is made.
    run(&mut s, "occurrence.move", json!({"occurrence": holder["occurrence"], "translate": [0, 0, 40]}));
    assert_ne!(s.active_component, 0);
    run(&mut s, "file.insert_mesh", json!({"path": stl, "origin": true}));
    assert_eq!(only_box(&s), [-5_000, -10_000, 40_000, 5_000, 10_000, 70_000], "on Holder's origin, 40 mm up");

    let mut s = Session::default();
    let r = run(&mut s, "doc.open", json!({"path": stl, "origin": true}));
    assert_eq!(r["moved_to_origin"], json!([-105.0, -60.0, -7.0]), "{r}");
    assert_eq!(only_box(&s), [-5_000, -10_000, 0, 5_000, 10_000, 30_000]);
    let e = s.execute("doc.open", &json!({"path": dir.join("x.sc").to_string_lossy(), "origin": true})).unwrap_err().to_string();
    assert!(e.contains("`origin` applies to"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Moving to the origin measures the mesh in the active component's own frame, so a component
/// turned 45 degrees takes exactly the file box's shift (not a larger box around the turned
/// one's corners); and a component made active without an occurrence path is taken at its first
/// placement, as everywhere else.
#[test]
fn a_mesh_moves_to_the_origin_of_a_turned_or_pathless_active_component() {
    let dir = temp_dir("origin-turned");
    let stl = off_origin_stl(&dir);
    let shift = |r: &Value| -> Vec3 {
        let v = r["moved_to_origin"].as_array().unwrap_or_else(|| panic!("not moved: {r}"));
        Vec3::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap())
    };

    let mut s = Session::default();
    let holder = run(&mut s, "component.create", json!({"name": "Holder", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": holder["occurrence"], "axis": [1, 0, 0], "angle": "45 deg", "translate": [0, 0, 40]}));
    assert_ne!(s.active_component, 0);
    let r = run(&mut s, "file.insert_mesh", json!({"path": stl, "origin": true}));
    assert!(close(shift(&r), Vec3::new(-105.0, -60.0, -7.0)), "in Holder's frame: {r}");

    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Holder", "grounded": false}));
    assert_ne!(s.active_component, 0);
    s.active_occurrence_path = None;
    let r = run(&mut s, "file.insert_mesh", json!({"path": stl, "origin": true}));
    assert!(close(shift(&r), Vec3::new(-105.0, -60.0, -7.0)), "at Holder's first placement: {r}");
    assert_eq!(only_box(&s), [-5_000, -10_000, 0, 5_000, 10_000, 30_000]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undo_takes_the_whole_import_away() {
    let dir = temp_dir("undo");
    let path = rig_file(&dir);
    let mut s = Session::default();
    let undo = s.undo.len();
    run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(s.undo.len(), undo + 1, "one step");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.features.is_empty() && s.doc.components.is_empty() && s.doc.occurrences.is_empty(), "nothing left");
    assert!(s.doc.assembly.joints.is_empty() && s.doc.body_components.is_empty() && s.doc.body_offsets.is_empty());
    assert!(s.world_state().unwrap().bodies.is_empty());
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(shown_boxes(&s), file_boxes(&path));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design saved before imports made components has its Import loose in the design: it opens
/// as it is (no component is made for it) and builds every body of the file where it was.
#[test]
fn a_design_with_a_loose_import_rebuilds_unchanged() {
    let dir = temp_dir("loose");
    let path = rig_file(&dir);
    let sf = solidcraft_io::step_import_feature(&std::fs::read(&path).unwrap(), &path).unwrap();
    let mut doc = solidcraft_doc::Document::new("Old");
    let id = doc.add_feature(sf.kind, Some(&sf.name)).unwrap();
    doc.feature_mut(id).unwrap().body_names = sf.body_names;
    // As a format 21 file (0.12.0) has it.
    let mut json: Value = serde_json::from_str(&doc.to_json()).unwrap();
    json["format"] = json!("solidcraft/21");
    assert!(json["features"][0]["kind"].get("skip").is_none());
    let file = dir.join("old.solidcraft");
    std::fs::write(&file, json.to_string()).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
    assert!(s.doc.components.is_empty() && s.doc.occurrences.is_empty(), "not migrated");
    assert_eq!(s.doc.features[0].component, 0);
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Base", "Beam", "Pin", "Beam (2)", "Pin (2)", "Pin (3)"]);
    assert_eq!(shown_boxes(&s), file_boxes(&path));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design whose `Outer` component holds a plate and an `Inner` component placed twice (the
/// first placement turned and moved), with `Outer` itself turned about X and lifted.
fn nested_file(dir: &std::path::Path) -> String {
    let mut s = Session::default();
    let outer = run(&mut s, "component.create", json!({"name": "Outer", "grounded": false}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 5, "body_name": "Plate"}));
    let inner = run(&mut s, "component.create", json!({"name": "Inner"}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "Outer"}));
    run(&mut s, "occurrence.move", json!({"occurrence": inner, "axis": [0, 0, 1], "angle": "90 deg", "translate": [100, 0, 0]}));
    run(&mut s, "occurrence.copy", json!({"component": "Inner", "translate": [0, 0, 30]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": outer, "space": "world", "axis": [1, 0, 0], "angle": "90 deg", "translate": [0, 0, 50]}));
    let path = dir.join("nested.step").to_string_lossy().to_string();
    run(&mut s, "file.export", json!({"path": path}));
    path
}

#[test]
fn an_inserted_assembly_exports_its_nested_parts_where_they_are() {
    let dir = temp_dir("reexport");
    let path = nested_file(&dir);
    let placed = file_boxes(&path);
    assert_eq!(placed.len(), 3, "a plate and two blocks: {placed:?}");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(shown_boxes(&s), placed);
    // The whole design as an assembly: every part is placed once, by its occurrences.
    let again = dir.join("again.step").to_string_lossy().to_string();
    run(&mut s, "file.export", json!({"path": again}));
    assert_eq!(file_boxes(&again), placed);
    // And inserted again, it shows as the first file did.
    let mut back = Session::default();
    run(&mut back, "file.insert_step", json!({"path": again}));
    assert_eq!(shown_boxes(&back), placed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file from the STEP corpus (`tests/step-conformance`).
fn corpus(name: &str) -> String {
    format!("{}/../../tests/step-conformance/{name}.step", env!("CARGO_MANIFEST_DIR"))
}

/// With `folder: true`, an assembly's file (one cylinder placed twice, an assembly) gets a
/// history folder of its own, `Group #N` with the first free number, holding its Import feature,
/// made by the same command and undone with it; a file with one object gets none. Inserted
/// between the features of a folder, the import's folder nests in it.
#[test]
fn a_multi_object_step_insert_is_one_history_folder() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "name": "Mine"}));
    let r = run(&mut s, "file.insert_step", json!({"path": corpus("cylinder"), "folder": true}));
    assert!(r.get("group").is_none() && s.doc.timeline_groups.is_empty(), "one object: no folder: {r}");

    let undo = s.undo.len();
    let r = run(&mut s, "file.insert_step", json!({"path": corpus("cylinder_twice"), "folder": true}));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    let feature = r["feature"].as_u64().unwrap();
    let [folder] = s.doc.timeline_groups.as_slice() else { panic!("one folder: {:?}", s.doc.timeline_groups) };
    assert_eq!(
        (json!(folder.id), folder.name.as_str(), folder.features.as_slice(), folder.parent),
        (r["group"].clone(), "Group #1", &[feature][..], None),
        "{r}"
    );
    assert!(folder.joints.is_empty() && s.doc.assembly.rigid_groups.len() == 1, "a rigid group holds the parts: {folder:?}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.timeline_groups.is_empty() && s.doc.feature(feature).is_none(), "undo takes the folder with the import");

    // An assembly, inserted with the marker inside a folder: its folder nests in that one.
    let dir = temp_dir("folder");
    let path = rig_file(&dir);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0], "operation": "new_body", "name": "Later"}));
    let all: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let outer =
        solidcraft_doc::ids::ObjectId::from_json(&run(&mut s, "timeline.group", json!({"name": "Everything", "features": all}))["group"]).unwrap();
    run(&mut s, "timeline.roll_to", json!({"feature": "Mine"}));
    let r = run(&mut s, "file.insert_step", json!({"path": path, "folder": true}));
    let folder = s.doc.timeline_groups.iter().find(|f| json!(f.id) == r["group"]).unwrap();
    assert_eq!((folder.name.as_str(), folder.parent), ("Group #1", Some(outer)), "{r}");
    assert_eq!(folder.features, [r["feature"].as_u64().unwrap()]);
    // The next one takes the next free number.
    let r = run(&mut s, "file.insert_step", json!({"path": path, "folder": true}));
    let folder = s.doc.timeline_groups.iter().find(|f| json!(f.id) == r["group"]).unwrap();
    assert_eq!(folder.name, "Group #2", "{r}");
    assert!(solidcraft_doc::non_contiguous_timeline_group(&s.doc.features, &s.doc.timeline_groups).is_none());
    // Opening a file as a design folds it the same way.
    let r = run(&mut s, "doc.open", json!({"path": corpus("cylinder_twice"), "folder": true}));
    assert_eq!(s.doc.timeline_groups.len(), 1, "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without `folder`, as before the option, and with `folder: false` (the app's "Fold the History
/// bar into groups" turned off), a multi-object import goes into no folder, inserted or opened as
/// a design; a value that isn't true or false is refused.
#[test]
fn a_step_import_told_no_folder_makes_none() {
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": corpus("cylinder_twice"), "folder": false}));
    assert!(r.get("group").is_none() && s.doc.timeline_groups.is_empty(), "no folder: {r}");
    assert_eq!(s.doc.assembly.rigid_groups.len(), 1, "its rigid group is there all the same");
    let r = run(&mut s, "doc.open", json!({"path": corpus("cylinder_twice"), "folder": false}));
    assert!(s.doc.timeline_groups.is_empty(), "opened as a design, no folder either: {r}");
    let e = s.execute("file.insert_step", &json!({"path": corpus("cylinder_twice"), "folder": "no"})).unwrap_err();
    assert!(e.to_string().contains("`folder` must be true"), "{e}");
    // Left out or null, as before the option: no folder either.
    let r = run(&mut s, "doc.open", json!({"path": corpus("cylinder_twice")}));
    assert!(s.doc.timeline_groups.is_empty(), "opened without `folder`, no folder: {r}");
    let r = run(&mut s, "file.insert_step", json!({"path": corpus("cylinder_twice"), "folder": null}));
    assert!(r.get("group").is_none() && s.doc.timeline_groups.is_empty(), "inserted with `folder: null`, no folder: {r}");
}

/// Grouping is refused, with a reason a menu can show, when the features aren't one run of the
/// history or would split another folder; one or several neighbours group.
#[test]
fn group_refusal_says_why_a_selection_cannot_be_grouped() {
    let mut s = Session::default();
    for (i, name) in ["A", "B", "C", "D"].iter().enumerate() {
        let corner = [20.0 * i as f64, 0.0, 0.0];
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": corner, "operation": "new_body", "name": name}));
    }
    let id = |s: &Session, n: &str| s.doc.find_feature(n).unwrap().id;
    let (a, b, c, d) = (id(&s, "A"), id(&s, "B"), id(&s, "C"), id(&s, "D"));
    assert_eq!(s.group_refusal(&[b], None), None);
    assert_eq!(s.group_refusal(&[b, c], None), None);
    let apart = s.group_refusal(&[a, c], None).unwrap();
    assert!(apart.contains("next to each other"), "{apart}");
    assert!(s.execute("timeline.group", &json!({"features": [a, c]})).is_err(), "the command refuses it too");
    run(&mut s, "timeline.group", json!({"name": "Run", "features": [a, b, c]}));
    let split = s.group_refusal(&[b], None).unwrap();
    assert!(split.contains("Run"), "taking the middle out splits the folder: {split}");
    let run_id = s.doc.timeline_groups.first().unwrap().id;
    assert_eq!(s.group_refusal(&[b], Some(run_id)), None, "inside the folder it nests");
    assert_eq!(s.group_refusal(&[c, d], None), None, "a folder's last feature leaves it for the new folder");
    assert!(s.group_refusal(&[], None).is_some());
}

/// The parts of one STEP import share their face names, and each keeps its body where the file
/// has it, placed in its component by an offset. A joint on one part's hole takes that part's
/// hole, not the other part's hole of that name, though the pick (in the part's own coordinates)
/// lies nearer that one as the bodies lie.
#[test]
fn a_joint_on_an_imported_part_takes_its_own_hole() {
    // Two 40 × 30 × 5 plates with a 6.2 mm hole through each: A's at (28, 20), B's at (10, 10);
    // B placed 60 mm along X, so its hole is at (70, 10) in the world.
    let plate = |x: f64, y: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5}));
        run(&mut s, "solid.hole", json!({"position": [x, y, 5], "diameter": 6.2, "depth": 5}));
        s.model.state().bodies[0].body.clone()
    };
    let (a, b) = (plate(28.0, 20.0), plate(10.0, 10.0));
    let part = |name: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: name.into(), body, color: None }],
        children: Vec::new(),
    };
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Pair".into(),
            bodies: Vec::new(),
            children: vec![(1, at(0.0, 0.0, 0.0), "A-1".into()), (2, at(60.0, 0.0, 0.0), "B-1".into())],
        },
        part("A", &a),
        part("B", &b),
    ];
    let dir = temp_dir("own-hole");
    let path = dir.join("pair.step");
    std::fs::write(&path, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);

    // A pin jointed into B's hole, picked on its wall.
    let on_b = occurrence_named(&s, "B-1");
    let pin = run(&mut s, "component.create", json!({"name": "Pin"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 10, "base": [0, -40, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = json!({"occurrence": pin, "point": [0, -40, 0]});
    run(&mut s, "joint.create", json!({"type": "rigid", "name": "Into B", "a": a, "b": {"occurrence": on_b, "circle": [73.1, 10, 2.5]}}));
    let o = s.doc.assembly.joints.iter().find(|j| j.name == "Into B").unwrap().b.clone();
    let st = s.model.state();
    // A's hole has the very name B's has (the case this is about).
    let solidcraft_doc::joints::Snap::CircleCenter { face: Some(name), .. } = &o.snap else { panic!("{:?}", o.snap) };
    let a_comp = s.doc.occurrences.iter().find(|x| x.id == occurrence_named(&s, "A-1")).unwrap().component;
    let a_body = st.bodies.iter().find(|x| s.doc.model_body_component(x) == a_comp).unwrap();
    assert!(solidcraft_doc::naming::face_names(a_body).iter().any(|n| n == name), "{name}");
    let f = solidcraft_doc::joints::resolve_origin(&s.doc, &st, &o).unwrap();
    let at = solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(&s.doc, on_b), Vec3::new(f[3][0], f[3][1], f[3][2]));
    assert!(Vec3::new(at.x, at.y, 0.0).dist(Vec3::new(70.0, 10.0, 0.0)) < 1e-6, "B's hole is at (70, 10), the joint at {at:?}");
    // And the pin stands in it.
    let pin_at = solidcraft_doc::apply_point(&solidcraft_doc::joints::occurrence_world(&s.doc, pin), Vec3::new(0.0, -40.0, 0.0));
    assert!(Vec3::new(pin_at.x, pin_at.y, 0.0).dist(Vec3::new(70.0, 10.0, 0.0)) < 1e-6, "the pin's base is at {pin_at:?}");
}

/// Each component's bodies, by component name.
fn bodies_by_component(s: &mut Session) -> Vec<(String, Vec<String>)> {
    components(s)
        .iter()
        .map(|c| (c["name"].as_str().unwrap().to_string(), c["bodies"].as_array().unwrap().iter().map(|b| b.as_str().unwrap().to_string()).collect()))
        .collect()
}

/// Renaming one body of an imported assembly renames that body and nothing else (#2175). An
/// Import keeps its bodies' names by their place in the file, and builds no body for the file's
/// later instances of a repeated part: the rename stored the names by their place in the model,
/// so once the design was rebuilt the bodies after those instances took the wrong names and left
/// their components.
#[test]
fn renaming_an_imported_body_after_a_repeated_part_keeps_every_body_in_its_component() {
    let dir = temp_dir("rename-after-repeat");
    // Bracket and Pin placed twice, then Plate and Knob: the file's bodies are Bracket, Pin,
    // Bracket, Pin, Plate, Knob, and the Import builds Bracket, Pin, Plate, Knob.
    let mut a = Session::default();
    run(&mut a, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Bracket"}));
    run(&mut a, "solid.box", json!({"length": 4, "width": 4, "height": 16, "corner": [8, 3, 10], "operation": "new_body", "body_name": "Pin"}));
    run(&mut a, "component.from_bodies", json!({"bodies": ["Bracket", "Pin"]}));
    for part in ["Bracket", "Pin"] {
        run(&mut a, "occurrence.copy", json!({"component": part, "translate": [0, 25, 0]}));
    }
    run(
        &mut a,
        "solid.box",
        json!({"length": 60, "width": 50, "height": 3, "corner": [-20, -10, -3], "operation": "new_body", "body_name": "Plate"}),
    );
    run(&mut a, "solid.box", json!({"length": 6, "width": 6, "height": 6, "corner": [30, 30, 0], "operation": "new_body", "body_name": "Knob"}));
    run(&mut a, "component.from_bodies", json!({"bodies": ["Plate", "Knob"]}));
    let path = dir.join("fixture.step").to_string_lossy().to_string();
    run(&mut a, "file.export", json!({"path": path}));

    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let f = &s.doc.features[0];
    assert!(matches!(&f.kind, solidcraft_doc::FeatureKind::Import { skip, .. } if *skip == [2, 3]), "{:?}", f.body_names);
    let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s), ["Bracket", "Pin", "Plate", "Knob"]);
    let mut expected = bodies_by_component(&mut s);
    let boxes = shown_boxes(&s);

    let mut rename = |s: &mut Session, old: &str, new: &str| {
        run(s, "body.rename", json!({"body": old, "name": new}));
        for (_, bodies) in &mut expected {
            for b in bodies.iter_mut().filter(|b| *b == old) {
                *b = new.to_string();
            }
        }
        // Rebuilt from the stored names, the design is the same.
        run(s, "timeline.compute_all", json!({}));
        assert_eq!(bodies_by_component(s), expected);
        assert_eq!(shown_boxes(s), boxes, "every body is where it was");
    };
    rename(&mut s, "Plate", "Base plate");
    rename(&mut s, "Pin", "Peg");
    rename(&mut s, "Knob", "Handle");
    assert_eq!(names(&s), ["Bracket", "Peg", "Base plate", "Handle"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn step_source_link_is_recorded_saved_relative_updated_and_broken() {
    let dir = temp_dir("source-link");
    let path = part_file(&dir, "bracket");
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Default::default() };
    let inserted = run(&mut s, "file.insert_step", json!({"path": path, "up": "y"}));
    let comp = inserted["component"].as_u64().unwrap();
    let feature = inserted["feature"].as_u64().unwrap();
    let occurrence = inserted["occurrence"].as_u64().unwrap();
    let placement = s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().transform;
    assert_eq!(s.doc.links[&comp].step_names.as_deref(), Some("auto"));
    assert!(std::path::Path::new(&s.doc.links[&comp].path).is_absolute());
    assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["changed"], false);
    assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["importer"], json!({"format": "step"}));
    let saved = dir.join("assembly.sc");
    run(&mut s, "file.save", json!({"path": saved}));
    let (doc, _) = solidcraft_io::read_design_file(&saved.to_string_lossy(), None::<fn(solidcraft_io::DesignPreview)>).unwrap();
    assert_eq!(doc.links[&comp].path, "bracket.step");
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": saved}));
    assert_eq!(opened.doc.links[&comp].step_names.as_deref(), Some("auto"));
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    run(&mut source, "file.export", json!({"path": path}));
    assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["changed"], true);
    let old = shown_boxes(&s);
    let undo = s.undo.len();
    let reply = run(&mut s, "component.update_links", json!({}));
    assert_eq!(reply["updated"], json!(["bracket"]));
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.doc.links[&comp].feature, feature);
    assert_eq!(s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().transform, placement);
    let volume: f64 = s.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
    assert!((volume - 8000.0).abs() < 1e-6, "{volume}");
    assert_eq!(run(&mut s, "component.links", json!({}))["links"][0]["changed"], false);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(shown_boxes(&s), old);
    run(&mut s, "component.update_links", json!({}));
    let before = shown_boxes(&s);
    run(&mut s, "component.break_link", json!({"component": comp}));
    assert!(s.doc.links.is_empty());
    assert_eq!(shown_boxes(&s), before);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.links.contains_key(&comp));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn step_source_link_failures_keep_bodies_and_do_not_hold_up_other_links() {
    let dir = temp_dir("link-failures");
    let missing = part_file(&dir, "missing");
    let corrupt = part_file(&dir, "corrupt");
    let good = part_file(&dir, "good");
    let mut s = Session::default();
    let a = run(&mut s, "file.insert_step", json!({"path": missing}))["component"].as_u64().unwrap();
    let b = run(&mut s, "file.insert_step", json!({"path": corrupt}))["component"].as_u64().unwrap();
    let c = run(&mut s, "file.insert_step", json!({"path": good}))["component"].as_u64().unwrap();
    let original = s.doc.links.clone();
    std::fs::remove_file(&missing).unwrap();
    std::fs::write(&corrupt, b"ISO-10303-21; hostile incomplete file").unwrap();
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut source, "file.export", json!({"path": good}));
    let before = s.undo.len();
    let r = run(&mut s, "component.update_links", json!({}));
    assert_eq!(r["updated"], json!(["good"]));
    assert_eq!(r["failed"].as_array().unwrap().len(), 2);
    assert_eq!(s.doc.links[&a], original[&a]);
    assert_eq!(s.doc.links[&b], original[&b]);
    assert_eq!(s.undo.len(), before + 1);
    let volume: f64 = s.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
    assert!((volume - 13000.0).abs() < 1e-6, "{volume}");
    assert_eq!(run(&mut s, "component.links", json!({}))["links"][1]["changed"], true);
    // A repaired source is retried, even after the other source already updated.
    part_file(&dir, "corrupt");
    run(&mut s, "component.update_links", json!({"components": [b, c]}));
    assert_eq!(run(&mut s, "component.links", json!({}))["links"][1]["changed"], false);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn step_source_link_opt_out_and_old_designs_stay_independent() {
    let dir = temp_dir("link-old");
    let path = part_file(&dir, "part");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path, "link": false}));
    assert!(s.doc.links.is_empty());
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old.as_object_mut().unwrap().remove("links");
    let doc = solidcraft_doc::Document::from_json(&old.to_string()).unwrap();
    let mut opened = Session::opened(doc, None);
    assert!(opened.doc.links.is_empty());
    let before = shown_boxes(&opened);
    std::fs::remove_file(&path).unwrap();
    let r = run(&mut opened, "component.update_links", json!({}));
    assert_eq!(r["updated"], json!([]));
    assert_eq!(shown_boxes(&opened), before);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn step_source_link_assembly_update_keeps_repeated_bodies_and_components() {
    let dir = temp_dir("link-assembly");
    let path = rig_file(&dir);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let before = shown_boxes(&s);
    let comps = s.doc.components.clone();
    // A harmless header change still exercises reading and replacing an assembly source.
    let text = std::fs::read_to_string(&path).unwrap().replace("ISO-10303-21;", "ISO-10303-21;\n/* changed source */");
    std::fs::write(&path, text).unwrap();
    run(&mut s, "component.update_links", json!({}));
    assert_eq!(shown_boxes(&s), before);
    assert_eq!(s.doc.components, comps);
    let _ = std::fs::remove_dir_all(dir);
}

/// The STEP record of the usage named `name` in `text`: its id and the whole line.
fn usage_line<'a>(text: &'a str, name: &str) -> (&'a str, &'a str) {
    let line = text.lines().find(|l| l.contains(&format!("=NEXT_ASSEMBLY_USAGE_OCCURRENCE('{name}'"))).unwrap_or_else(|| panic!("no usage {name}"));
    (line.split('=').next().unwrap(), line)
}

/// `text` with its record `line` written as `record`.
fn with_record(text: &str, line: &str, record: &str) -> String {
    let (id, _) = line.split_once('=').unwrap();
    let out = text.replace(line, &format!("{id}={record};"));
    assert_ne!(out, text);
    out
}

/// The design an older STEP reader made of a file (#40820): `seen` is a file that this reader
/// reads the way the older one read `file`, the same records but one, so the design has the
/// bodies, names, tree and components it had then, and the feature holds `file` itself.
fn saved_by_an_older_reader(dir: &std::path::Path, seen: &str, file: &str, flatten: bool) -> (Session, solidcraft_doc::Document) {
    let mut s = Session::default();
    let doc = inserted_by_an_older_reader(&mut s, dir, seen, file, json!({"flatten": flatten}));
    (s, doc)
}

/// [`saved_by_an_older_reader`], the file inserted into `s` with `options`.
fn inserted_by_an_older_reader(s: &mut Session, dir: &std::path::Path, seen: &str, file: &str, options: Value) -> solidcraft_doc::Document {
    let path = dir.join("rig.step");
    std::fs::write(&path, seen).unwrap();
    let mut params = options;
    params["path"] = json!(path);
    run(s, "file.insert_step", params);
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::Import { step, .. } = &mut f.kind {
            *step = file.into();
        }
    }
    std::fs::write(&path, file).unwrap();
    doc
}

/// The design `doc` opened, with no feature in error.
fn opened_clean(doc: solidcraft_doc::Document, what: &str) -> Session {
    let opened = Session::opened(doc, None);
    let errors: Vec<_> = opened.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{what}: {errors:?}");
    opened
}

/// Each body the design shows, by name and place.
fn shown_bodies(s: &Session) -> Vec<(String, [i64; 6])> {
    let mut out: Vec<_> =
        s.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), key(solidcraft_kernel::measure(&b.body).unwrap().bbox))).collect();
    out.sort();
    out
}

/// The rig as an older reader read it when one of its records is of a kind that reader
/// misread, and the file with that record: what was read, and the name of the usage it is of.
/// The usage's record can come before or after the ones it names.
fn misread_rigs(dir: &std::path::Path) -> Vec<(String, String, String)> {
    let rig = std::fs::read_to_string(rig_file(dir)).unwrap();
    let refs = |line: &str| -> Vec<String> { line.split(['(', ',', ')']).skip(1).filter(|p| p.starts_with('#')).map(str::to_string).collect() };
    let mut out = Vec::new();
    // The pin beside the arms is only the name of the first arm's pin, seen from the rig: the
    // older reader placed one more pin. It is the last body, or (swapped with the base's
    // usage) the first, which the arms' pins are then further placements of.
    let (_, pin) = usage_line(&rig, "Pin-3");
    let (_, base) = usage_line(&rig, "Base-1");
    let after = |l: &str| l.split_once('=').unwrap().1.trim_end_matches(';').to_string();
    let swapped = {
        let marked = with_record(&rig, pin, "MARK");
        with_record(&marked, base, &after(pin)).replace("=MARK;", &format!("={};", after(base)))
    };
    for (what, seen) in [("a deeper name, last", rig.clone()), ("a deeper name, first", swapped)] {
        let (_, line) = usage_line(&seen, "Pin-3");
        let (ends, arm, inner) = (refs(line), usage_line(&seen, "Arm-1").0, usage_line(&seen, "Pin-1").0);
        let named = format!("SPECIFIED_HIGHER_USAGE_OCCURRENCE('Pin-3','','',{},{},$,{arm},{inner})", ends[0], ends[1]);
        out.push((what.to_string(), seen.clone(), with_record(&seen, line, &named)));
    }
    // A usage with a quantity: the older reader did not see it, so the part came in beside the
    // assembly, at the origin.
    for name in ["Beam-1", "Base-1"] {
        let (_, line) = usage_line(&rig, name);
        let ends = refs(line);
        let counted = format!(
            "(ASSEMBLY_COMPONENT_USAGE($)NEXT_ASSEMBLY_USAGE_OCCURRENCE()PRODUCT_DEFINITION_RELATIONSHIP('{name}','{name}','',{},{})PRODUCT_DEFINITION_USAGE()QUANTIFIED_ASSEMBLY_COMPONENT_USAGE(#90001))",
            ends[0], ends[1]
        );
        let measure = "#90001=MEASURE_WITH_UNIT(COUNT_MEASURE(4.),#90002);\n#90002=NAMED_UNIT($);\nENDSEC;\nEND-ISO";
        let file = with_record(&rig, line, &counted).replace("ENDSEC;\nEND-ISO", measure);
        assert!(file.contains("#90001=MEASURE"));
        out.push((format!("a quantity of {name}"), with_record(&rig, line, "UNREAD()"), file));
    }
    // The same of both arms: the arm came in once beside the rig, its pin away from the origin.
    let mut both = (rig.clone(), rig.clone());
    for name in ["Arm-1", "Arm-2"] {
        let (_, line) = usage_line(&rig, name);
        let ends = refs(line);
        let counted = format!("QUANTIFIED_ASSEMBLY_COMPONENT_USAGE('{name}','{name}','',{},{},$,#90001)", ends[0], ends[1]);
        both = (with_record(&both.0, line, "UNREAD()"), with_record(&both.1, line, &counted));
    }
    let measure = "#90001=MEASURE_WITH_UNIT(COUNT_MEASURE(1.),#90002);\n#90002=NAMED_UNIT($);\nENDSEC;\nEND-ISO";
    out.push(("a quantity of both arms".into(), both.0, both.1.replace("ENDSEC;\nEND-ISO", measure)));
    // The rig's definition lists its documents: the older reader took it for no top part, so
    // each part came in once, at the origin.
    let (top, _) = usage_line(&rig, "Base-1").1.split_once(",#").map(|(_, rest)| rest.split_once(',').unwrap()).unwrap();
    let line = rig.lines().find(|l| l.starts_with(&format!("#{top}=PRODUCT_DEFINITION("))).expect("the rig's definition");
    let listed = after(line).replace("PRODUCT_DEFINITION(", "PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS(");
    let listed = format!("{},())", listed.trim_end_matches(')'));
    let unread = after(line).replace("PRODUCT_DEFINITION(", "UNREAD(");
    out.push(("documents".into(), with_record(&rig, line, &unread), with_record(&rig, line, &listed)));
    out
}

/// A file with one screw, 10 x 20 x 5, that its assembly places 50 along x with a quantity: as an
/// older reader read it, at the origin, and as it is.
fn misread_screw() -> (String, String) {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/step-regressions/assembly_usage_with_quantity.step");
    let file = std::fs::read_to_string(file).unwrap();
    let counted = file.lines().find(|l| l.contains("QUANTIFIED_ASSEMBLY_COMPONENT_USAGE(")).unwrap();
    (with_record(&file, counted, "UNREAD()"), file.clone())
}

/// Where the pin is that the older reader placed for a deeper name ([`misread_rigs`]).
fn extra_pin(what: &str) -> [i64; 6] {
    if what.contains("last") { [90000, 50000, 5000, 92000, 52000, 15000] } else { [0, 0, 0, 2000, 2000, 10000] }
}

// Before 0.64 a placement could be read backwards. The stored tree can still have that
// inverse even after the design has been worked on with the part in its correct place.
fn check_stale_pin_placement(renamed: bool) {
    let dir = temp_dir(if renamed { "stale-pin-renamed" } else { "stale-pin" });
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": rig_file(&dir), "flatten": true}));
    let mut doc = (*s.doc).clone();
    let solidcraft_doc::FeatureKind::Import { components, .. } = &mut doc.features[0].kind else { panic!("expected an import") };
    let pin = components[0].children.iter_mut().find(|n| n.occurrence.as_deref() == Some("Pin-3")).unwrap();
    pin.transform = at(-90.0, -50.0, -5.0);
    if renamed {
        pin.name = "Old pin".into();
    }
    let shown = shown_bodies(&opened_clean(doc, "ordinary STEP assembly"));
    // The rig places its free 2 x 2 x 10 mm pin at (90, 50, 5), independently of the two arms.
    assert!(shown.contains(&("Pin".into(), [90000, 50000, 5000, 92000, 52000, 15000])), "{shown:?}");
    assert_eq!(shown, shown_bodies(&s));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_ordinary_step_assembly_uses_the_files_placement_despite_a_stale_tree() {
    check_stale_pin_placement(false);
}

#[test]
fn an_ordinary_step_assembly_uses_the_files_placement_even_when_the_stored_product_name_differs() {
    check_stale_pin_placement(true);
}

/// A design saved with one more part than its file has, or with parts outside their assembly
/// (#40820), opens as it was saved: this reader numbers the file's bodies otherwise, and each
/// stored name, component and place stays with its own body. By index the names went to other
/// parts, and parts were left out. Nested, the extra placement stays too; flattened, the extra
/// body is gone, as the file has none. Saved and opened again, nothing changes.
#[test]
fn a_design_with_an_older_readers_assembly_opens_with_its_parts_in_place() {
    let dir = temp_dir("older-assembly");
    for (what, seen, file) in misread_rigs(&dir) {
        for flatten in [false, true] {
            let what = format!("{what}, flatten {flatten}");
            let (older, doc) = saved_by_an_older_reader(&dir, &seen, &file, flatten);
            let mut expected = shown_bodies(&older);
            if flatten && what.starts_with("a deeper name") {
                let count = expected.len();
                expected.retain(|(_, at)| *at != extra_pin(&what));
                assert_eq!(expected.len(), count - 1, "{what}: {expected:?}");
            }
            let opened = Session::opened(doc, None);
            let errors: Vec<_> = opened.model.results.iter().filter_map(|r| r.error.clone()).collect();
            assert!(errors.is_empty(), "{what}: {errors:?}");
            assert_eq!(shown_bodies(&opened), expected, "{what}");
            let again = Session::opened((*opened.doc).clone(), None);
            assert_eq!(shown_bodies(&again), expected, "{what}, opened again");
            assert_eq!(again.doc.features, opened.doc.features, "{what}, opened again");
            assert_eq!(again.doc.body_offsets, opened.doc.body_offsets, "{what}, opened again");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The older reader made two pins of one whose only place is in the name it has from the rig: one
/// at its arm's origin, and one where that name puts it (#40820). Nested, a design it saved keeps
/// both. Flattened, it keeps one of them, where it was.
#[test]
fn an_older_readers_part_placed_from_further_up_stays_in_place() {
    let dir = temp_dir("older-assembly-above");
    let mut seen = std::fs::read_to_string(rig_file(&dir)).unwrap();
    // One arm, with no place, and its pin with none.
    let (_, second) = usage_line(&seen, "Arm-2");
    seen = with_record(&seen, second, "UNREAD()");
    for name in ["Arm-1", "Pin-1"] {
        let (usage, _) = usage_line(&seen, name);
        let shape = seen.lines().find(|l| l.contains("=PRODUCT_DEFINITION_SHAPE(") && l.ends_with(&format!(",{usage});"))).expect("its shape");
        let shape = shape.split('=').next().unwrap();
        let place = seen.lines().find(|l| l.contains("=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(") && l.ends_with(&format!(",{shape});")));
        seen = with_record(&seen, place.expect("its place"), "UNREAD()");
    }
    let (_, line) = usage_line(&seen, "Pin-3");
    let ends: Vec<&str> = line.split([',', ')']).filter(|p| p.starts_with('#') && !p.contains('=')).collect();
    let (arm, inner) = (usage_line(&seen, "Arm-1").0, usage_line(&seen, "Pin-1").0);
    let named = format!("SPECIFIED_HIGHER_USAGE_OCCURRENCE('Pin-3','','',{},{},$,{arm},{inner})", ends[0], ends[1]);
    let file = with_record(&seen, line, &named);
    for flatten in [false, true] {
        let (older, doc) = saved_by_an_older_reader(&dir, &seen, &file, flatten);
        let before = shown_bodies(&older);
        assert_eq!(before.len(), 4, "the base, the beam and two pins: {before:?}");
        let opened = opened_clean(doc, &format!("flatten {flatten}"));
        let shown = shown_bodies(&opened);
        assert!(shown.iter().all(|body| before.contains(body)), "flatten {flatten}: {shown:?}, before {before:?}");
        assert_eq!(shown.len(), if flatten { 3 } else { 4 }, "{shown:?}");
        assert_eq!(shown_bodies(&opened_clean((*opened.doc).clone(), "again")), shown, "flatten {flatten}, opened again");
    }
    // Inserted now, the file has one pin, where the name puts it.
    let mut s = Session::default();
    let path = dir.join("rig.step");
    std::fs::write(&path, &file).unwrap();
    let reply = run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(reply["warnings"], json!([]), "{reply}");
    let pins: Vec<_> = shown_bodies(&s).into_iter().filter(|(name, _)| name.contains("Pin")).map(|(_, at)| at).collect();
    assert_eq!(pins, [[90000, 50000, 5000, 92000, 52000, 15000]]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The steps before such an import take or leave names the import's bodies have (#40820): a
/// suppressed import and a removed body have theirs no more, and a box has one of them. Each
/// body stays in place under the name it had, and a design that stores no names for the import,
/// or only the first, opens the same.
#[test]
fn an_older_readers_parts_stay_in_place_whatever_the_steps_before_have_for_names() {
    let dir = temp_dir("older-assembly-names");
    let earlier: [(&str, fn(&mut Session, &std::path::Path)); 3] = [
        ("a suppressed import", |s, path| {
            run(s, "file.insert_step", json!({"path": path, "flatten": true}));
            let feature = s.doc.features[0].id;
            run(s, "timeline.suppress", json!({"feature": feature, "suppressed": true}));
        }),
        ("removed bodies", |s, path| {
            run(s, "file.insert_step", json!({"path": path, "flatten": true}));
            let bodies: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
            run(s, "solid.remove", json!({"bodies": bodies}));
        }),
        ("a box", |s, _| {
            for (k, name) in ["Base", "Beam", "Pin"].iter().enumerate() {
                run(s, "solid.box", json!({"corner": [500 + 50 * k, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": name}));
            }
        }),
    ];
    for (what, seen, file) in misread_rigs(&dir) {
        for (first, before) in &earlier {
            for stored in [usize::MAX, 0, 1] {
                let what = format!("{what}, {first}, {stored} names stored");
                let path = dir.join("rig.step");
                std::fs::write(&path, &seen).unwrap();
                let mut older = Session::default();
                before(&mut older, &path);
                let mut doc = inserted_by_an_older_reader(&mut older, &dir, &seen, &file, json!({}));
                let expected = shown_bodies(&older);
                doc.features.last_mut().unwrap().body_names.truncate(stored);
                // Without the stored names, the older reader's own numbering gives the same ones.
                let mut unnamed = (*older.doc).clone();
                unnamed.features.last_mut().unwrap().body_names.truncate(stored);
                assert_eq!(shown_bodies(&opened_clean(unnamed, &what)), expected, "{what}: as the older reader read it");
                let opened = opened_clean(doc, &what);
                assert_eq!(shown_bodies(&opened), expected, "{what}");
                let again = opened_clean((*opened.doc).clone(), &what);
                assert_eq!(shown_bodies(&again), expected, "{what}, opened again");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Flattened, the extra part an older reader placed is gone, and with it a name the others were
/// numbered after (#40820): a design that stores no names, or only the first, keeps the names its
/// other parts had, and a step that removed the extra part takes no other one away. The extra part
/// was numbered as "Body", not by the file's name for it, so another part got its name.
#[test]
fn parts_beside_one_an_older_reader_added_keep_their_names() {
    let dir = temp_dir("older-assembly-dropped");
    for (what, seen, file) in misread_rigs(&dir).into_iter().filter(|(what, ..)| what.starts_with("a deeper name")) {
        for (stored, removed) in [(0, false), (0, true), (1, false), (1, true)] {
            let what = format!("{what}, {stored} names stored, removed: {removed}");
            let mut older = Session::default();
            run(&mut older, "solid.box", json!({"corner": [500, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Beam"}));
            inserted_by_an_older_reader(&mut older, &dir, &seen, &file, json!({"flatten": true}));
            let mut doc = (*older.doc).clone();
            doc.features[1].body_names.truncate(stored);
            let mut older = opened_clean(doc, &what);
            let mut expected = shown_bodies(&older);
            let extra = expected.iter().position(|(_, at)| *at == extra_pin(&what)).expect("the extra pin");
            let (extra, _) = expected.remove(extra);
            if removed {
                run(&mut older, "solid.remove", json!({"bodies": [extra]}));
                assert_eq!(shown_bodies(&older), expected, "{what}");
            }
            let mut doc = (*older.doc).clone();
            doc.features[1].body_names.truncate(stored);
            let solidcraft_doc::FeatureKind::Import { step, .. } = &mut doc.features[1].kind else { panic!("{what}: no import") };
            *step = file.as_str().into();
            let opened = opened_clean(doc, &what);
            assert_eq!(shown_bodies(&opened), expected, "{what}");
            assert_eq!(shown_bodies(&opened_clean((*opened.doc).clone(), &what)), expected, "{what}, opened again");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A step that removed the part an older reader added removes nothing now (#40820). A later step
/// that removes a later part of the same name still does, alone or with others.
#[test]
fn a_later_body_of_a_dropped_parts_name_is_still_removed() {
    let dir = temp_dir("older-assembly-dropped-name");
    for (what, seen, file) in misread_rigs(&dir).into_iter().filter(|(what, ..)| what.starts_with("a deeper name")) {
        for with_another in [false, true] {
            let what = format!("{what}, removed with another: {with_another}");
            let mut older = Session::default();
            inserted_by_an_older_reader(&mut older, &dir, &seen, &file, json!({"flatten": true}));
            let (extra, _) = shown_bodies(&older).into_iter().find(|(_, at)| *at == extra_pin(&what)).expect("the extra pin");
            run(&mut older, "solid.remove", json!({"bodies": [&extra]}));
            run(&mut older, "solid.box", json!({"corner": [500, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": &extra}));
            let kept = older.doc.clone();
            assert!(shown_bodies(&older).iter().any(|(name, at)| *name == extra && at[0] == 500_000), "{what}: the box has the name");
            let another = shown_bodies(&older).into_iter().map(|(name, _)| name).find(|name| name.contains("Beam")).expect("a beam");
            let bodies: Vec<String> = with_another.then_some(another).into_iter().chain([extra]).collect();
            run(&mut older, "solid.remove", json!({"bodies": bodies}));
            for doc in [kept, older.doc.clone()] {
                let expected = shown_bodies(&Session::opened((*doc).clone(), None));
                let mut doc = (*doc).clone();
                let solidcraft_doc::FeatureKind::Import { step, .. } = &mut doc.features[0].kind else { panic!("{what}: no import") };
                *step = file.as_str().into();
                let opened = opened_clean(doc, &what);
                assert_eq!(shown_bodies(&opened), expected, "{what}");
                assert_eq!(shown_bodies(&opened_clean((*opened.doc).clone(), &what)), expected, "{what}, opened again");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part an older reader placed for a record that only names one deeper down can have the name and
/// the place in the tree of one the older reader missed (#40820). The products are the same by
/// their names then, and still each plate stays where the design has it: the one 250 mm along x
/// went to the other's place.
#[test]
fn an_older_readers_part_stays_in_place_where_the_file_has_another_of_its_name() {
    let dir = temp_dir("older-assembly-same-names");
    let plate = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 5.0)).unwrap();
    let part =
        |name: &str, bodies, children| ExportProduct { part_number: String::new(), revision: String::new(), name: name.into(), bodies, children };
    let place = |name: &str| match name {
        "Frame-1" => (2, at(0.0, 0.0, 50.0)),
        "Plate-2" => (1, at(250.0, 0.0, 0.0)),
        "Plate-3" => (1, at(0.0, 100.0, 0.0)),
        _ => (1, at(0.0, 200.0, 0.0)),
    };
    for order in [&["Frame-1", "Plate-2", "Plate-3"][..], &["Frame-1", "Plate-2", "Plate-4", "Plate-3"], &["Plate-2", "Plate-3", "Frame-1"]] {
        let children = order.iter().map(|name| (place(name).0, place(name).1, name.to_string())).collect();
        let products = [
            part("Rack", Vec::new(), children),
            part("Plate", vec![ExportBody { name: "Plate".into(), body: &plate, color: None }], Vec::new()),
            part("Frame", Vec::new(), vec![(1, at(0.0, 0.0, 0.0), "Plate-1".into())]),
        ];
        let rack = step_export_products(&products, 0, &StepHeader::default()).unwrap();
        let ends = |line: &str| line.split([',', ')']).filter(|p| p.starts_with('#') && !p.contains('=')).map(str::to_string).collect::<Vec<_>>();
        // The file's second plate is the frame's, named from the rack, and its third has a quantity.
        let ((_, named), (_, counted)) = (usage_line(&rack, "Plate-2"), usage_line(&rack, "Plate-3"));
        let (frame, inner) = (usage_line(&rack, "Frame-1").0, usage_line(&rack, "Plate-1").0);
        let (of, by) = (ends(named), ends(counted));
        let deeper = format!("SPECIFIED_HIGHER_USAGE_OCCURRENCE('Plate-2','','',{},{},$,{frame},{inner})", of[0], of[1]);
        let quantity = format!("QUANTIFIED_ASSEMBLY_COMPONENT_USAGE('Plate-3','Plate-3','',{},{},$,#90001)", by[0], by[1]);
        let measure = "#90001=MEASURE_WITH_UNIT(COUNT_MEASURE(1.),#90002);\n#90002=NAMED_UNIT($);\nENDSEC;\nEND-ISO";
        let file = with_record(&with_record(&rack, named, &deeper), counted, &quantity).replace("ENDSEC;\nEND-ISO", measure);
        let seen = with_record(&rack, counted, "UNREAD()");
        let names = |tree: &[solidcraft_kernel::StepNode]| tree[0].children.iter().map(|n| n.name.clone()).collect::<Vec<_>>();
        let read = |text: &str| names(&solidcraft_kernel::step_import(text).unwrap().tree);
        assert_eq!(read(&seen), read(&file), "{order:?}: the names say nothing");
        for flatten in [false, true] {
            let what = format!("{order:?}, flatten {flatten}");
            let (older, doc) = saved_by_an_older_reader(&dir, &seen, &file, flatten);
            let expected = shown_bodies(&older);
            assert!(expected.iter().any(|(_, at)| at[0] == 250_000), "{what}: {expected:?}");
            let opened = opened_clean(doc, &what);
            assert_eq!(shown_bodies(&opened), expected, "{what}");
            let again = opened_clean((*opened.doc).clone(), &what);
            assert_eq!(shown_bodies(&again), expected, "{what}, opened again");
            assert_eq!(again.doc.features, opened.doc.features, "{what}, opened again");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A solid that doesn't read keeps its place in the design of an older reader (#40820, #16857): its
/// bodies are missing, no other body takes their names, and they come back under their names, each
/// in its place, once the solid reads.
#[test]
fn a_solid_left_out_keeps_its_place_beside_an_older_readers_part() {
    let dir = temp_dir("older-assembly-left-out");
    for (what, seen, file) in misread_rigs(&dir) {
        for flatten in [false, true] {
            let what = format!("{what}, flatten {flatten}");
            let mut older = Session::default();
            inserted_by_an_older_reader(&mut older, &dir, &seen, &file, json!({"flatten": flatten}));
            let beams: Vec<String> = older.model.state().bodies.iter().map(|b| b.name.clone()).filter(|name| name.contains("Beam")).collect();
            for (k, beam) in beams.iter().enumerate() {
                run(&mut older, "body.rename", json!({"body": beam, "name": format!("Girder {k}")}));
            }
            let mut expected = shown_bodies(&older);
            if flatten && what.starts_with("a deeper name") {
                expected.retain(|(_, at)| *at != extra_pin(&what));
            }
            let solid = file.lines().find(|l| l.contains("=MANIFOLD_SOLID_BREP('Beam',")).expect("the beam's solid");
            let broken = with_record(&file, solid, "MANIFOLD_SOLID_BREP('Beam',#999999)");
            let reading = |doc: &solidcraft_doc::Document, text: &str| {
                let mut doc = doc.clone();
                let solidcraft_doc::FeatureKind::Import { step, .. } = &mut doc.features[0].kind else { panic!("{what}: no import") };
                *step = text.into();
                opened_clean(doc, &what)
            };
            let without = reading(&older.doc, &broken);
            let others: Vec<_> = expected.iter().filter(|(name, _)| !name.starts_with("Girder")).cloned().collect();
            assert!(others.len() < expected.len());
            assert_eq!(shown_bodies(&without), others, "{what}: without the beam");
            let again = reading(&without.doc, &broken);
            assert_eq!(again.doc.features, without.doc.features, "{what}: opened again");
            assert_eq!(shown_bodies(&reading(&again.doc, &file)), expected, "{what}: with the beam again");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An import that is suppressed when the design is opened goes on as the older reader left it once
/// it is brought back (#40820): its names and places went by the older reader's numbers, to other
/// parts.
#[test]
fn a_suppressed_import_of_an_older_reader_comes_back_with_its_parts_in_place() {
    let dir = temp_dir("older-assembly-suppressed");
    for (what, seen, file) in misread_rigs(&dir) {
        for flatten in [false, true] {
            let what = format!("{what}, flatten {flatten}");
            let (older, mut doc) = saved_by_an_older_reader(&dir, &seen, &file, flatten);
            let mut expected = shown_bodies(&older);
            if flatten && what.starts_with("a deeper name") {
                expected.retain(|(_, at)| *at != extra_pin(&what));
            }
            doc.features[0].suppressed = true;
            let feature = doc.features[0].id;
            let mut opened = opened_clean(doc, &what);
            assert!(shown_bodies(&opened).is_empty(), "{what}");
            run(&mut opened, "timeline.suppress", json!({"feature": feature, "suppressed": false}));
            assert_eq!(shown_bodies(&opened), expected, "{what}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Which place of a solid a design's body goes on with (#40820): the first one where the design
/// has it, else the first left, the built bodies choosing first. A solid placed 100,000 times, no
/// place of which is where the design has it, took minutes: each was compared with all the others.
#[test]
fn a_solid_placed_many_times_is_paired_the_same_and_in_a_short_time() {
    use crate::cmd::{pairs_by_solid, placed_bodies};
    let tree = |places: &[[f64; 3]]| -> Vec<solidcraft_kernel::StepNode> {
        let node = |(k, [x, y, z]): (usize, &[f64; 3])| -> solidcraft_kernel::StepNode {
            let transform = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [*x, *y, *z, 1.]];
            serde_json::from_value(json!({"name": "Pin", "transform": transform, "bodies": [k], "items": [7]})).unwrap()
        };
        places.iter().enumerate().map(node).collect()
    };
    // Few enough to look for each among all: places apart and shared.
    let place = |k: usize, step: usize| [((k * step) % 7) as f64, ((k * step) % 5) as f64 * 1.5, 0.0];
    let (was, now): (Vec<_>, Vec<_>) = ((0..150).map(|k| place(k, 3)).collect(), (0..120).map(|k| place(k, 11)).collect());
    let built = |k: usize| k % 4 != 1;
    let mut expected = std::collections::BTreeMap::new();
    let mut left: Vec<usize> = (0..now.len()).collect();
    for (shows, in_place) in [(true, true), (true, false), (false, true), (false, false)] {
        for (k, was) in was.iter().enumerate().filter(|(k, _)| built(*k) == shows) {
            let near = |new: &usize| was.iter().zip(&now[*new]).all(|(a, b)| (a - b).abs() < 1e-6);
            if !expected.contains_key(&k)
                && let Some(at) = left.iter().position(|new| !in_place || near(new))
            {
                expected.insert(k, left.remove(at));
            }
        }
    }
    let pairs = pairs_by_solid(&placed_bodies(&tree(&was)).unwrap(), placed_bodies(&tree(&now)).unwrap(), built);
    assert_eq!(pairs, expected);
    // A difference of rounding is none, whichever way it goes.
    let (was, now) = ([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]], [[4.0 - 5e-7, 5.0 + 5e-7, 6.0], [1.0 + 5e-7, 2.0, 3.0 - 5e-7]]);
    let pairs = pairs_by_solid(&placed_bodies(&tree(&was)).unwrap(), placed_bodies(&tree(&now)).unwrap(), |_| true);
    assert_eq!(pairs.into_iter().collect::<Vec<_>>(), [(0, 1), (1, 0)]);

    let many = 100_000;
    let was = placed_bodies(&tree(&vec![[0.0, 0.0, -1.0]; many])).unwrap();
    let now = placed_bodies(&tree(&(0..many).map(|k| [(k % 300) as f64, (k / 300) as f64, 0.0]).collect::<Vec<_>>())).unwrap();
    let started = std::time::Instant::now();
    let pairs = pairs_by_solid(&was, now, |_| true);
    assert!(pairs.iter().all(|(old, new)| old == new) && pairs.len() == many);
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(5), "{took:?}");
}

/// What keeps an older reader's part in place is its own import's (#40820): a part of the same
/// name from a later file, which this reader places as the older one did, is not moved with it,
/// nor is the file's own part when it is inserted again after the first was deleted.
#[test]
fn only_an_older_readers_own_part_is_kept_in_place_not_a_later_one_of_its_name() {
    let dir = temp_dir("older-assembly-same-name");
    let (seen, file) = misread_screw();
    let (origin, filed) = ([0, 0, 0, 10000, 20000, 5000], [50000, 0, 0, 60000, 20000, 5000]);
    let screw = |at: [i64; 6]| ("Screw".to_string(), at);
    let later = dir.join("later.step");
    std::fs::write(&later, &seen).unwrap();
    for flatten in [false, true] {
        let what = format!("flatten {flatten}");
        let (mut older, _) = saved_by_an_older_reader(&dir, &seen, &file, flatten);
        assert_eq!(shown_bodies(&older), [screw(origin)], "{what}");
        let first = older.doc.features[0].id;
        run(&mut older, "solid.remove", json!({"bodies": ["Screw"]}));
        run(&mut older, "file.insert_step", json!({"path": later, "flatten": flatten}));
        let expected = shown_bodies(&older);
        assert_eq!(expected, [screw(origin)], "{what}: the later part has the name again");
        let mut doc = (*older.doc).clone();
        if let solidcraft_doc::FeatureKind::Import { step, .. } = &mut doc.feature_mut(first).unwrap().kind {
            *step = file.as_str().into();
        }
        let opened = opened_clean(doc, &what);
        assert_eq!(shown_bodies(&opened), expected, "{what}: the later part");
        assert_eq!(shown_bodies(&opened_clean((*opened.doc).clone(), &what)), expected, "{what}, opened again");

        // The import deleted, and the file inserted again.
        let (_, doc) = saved_by_an_older_reader(&dir, &seen, &file, flatten);
        let mut again = opened_clean(doc, &what);
        assert_eq!(shown_bodies(&again), [screw(origin)], "{what}");
        run(&mut again, "timeline.delete", json!({"features": [first]}));
        assert_eq!(shown_bodies(&again), [], "{what}");
        run(&mut again, "file.insert_step", json!({"path": dir.join("rig.step"), "flatten": flatten}));
        assert_eq!(shown_bodies(&again), [screw(filed)], "{what}: where the file has it");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part of such a design that was moved in it stays where it was moved to (#40820): its place in
/// its component as the design stores it, its component moved, or a Move step. The screw was at the
/// origin and the file has it 50 along x.
#[test]
fn an_older_readers_part_moved_in_the_design_stays_where_it_was_moved_to() {
    let dir = temp_dir("older-assembly-moved");
    let (seen, file) = misread_screw();
    let offset = |doc: &mut solidcraft_doc::Document, name: &str| {
        let own = doc.body_offsets.get(name).copied().unwrap_or(solidcraft_doc::IDENTITY);
        doc.body_offsets.insert(name.into(), solidcraft_doc::mat_mul(&at(0.0, 30.0, 0.0), &own));
    };
    let moves: [(&str, [i64; 6]); 3] = [
        ("its stored place", [0, 30000, 0, 10000, 50000, 5000]),
        ("its component", [0, 0, 40000, 10000, 20000, 45000]),
        ("a Move step", [7000, 0, 0, 17000, 20000, 5000]),
    ];
    for flatten in [false, true] {
        for (moved, place) in moves {
            let what = format!("{moved}, flatten {flatten}");
            let (mut older, mut doc) = saved_by_an_older_reader(&dir, &seen, &file, flatten);
            assert_eq!(shown_bodies(&older), [("Screw".to_string(), [0, 0, 0, 10000, 20000, 5000])], "{what}: before");
            match moved {
                "its stored place" => offset(&mut doc, "Screw"),
                "its component" => {
                    let top = doc.features[0].component;
                    doc.occurrences.iter_mut().find(|o| o.component == top).expect("its placement").transform = at(0.0, 0.0, 40.0);
                }
                _ => {
                    run(&mut older, "solid.move", json!({"bodies": ["Screw"], "translate": [7, 0, 0]}));
                    doc.features.push(older.doc.features.last().unwrap().clone());
                    doc.next_id = older.doc.next_id;
                }
            }
            let opened = opened_clean(doc, &what);
            assert_eq!(shown_bodies(&opened), [("Screw".to_string(), place)], "{what}: opened");
            assert_eq!(shown_bodies(&opened_clean((*opened.doc).clone(), &what)), [("Screw".to_string(), place)], "{what}: opened again");
        }
    }
    // Parts with a place of their own in their component keep it under the move.
    for (what, seen, file) in misread_rigs(&dir) {
        let (older, mut doc) = saved_by_an_older_reader(&dir, &seen, &file, false);
        let mut same = (*older.doc).clone();
        for body in &older.model.state().bodies {
            offset(&mut same, &body.name);
            offset(&mut doc, &body.name);
        }
        let expected = shown_bodies(&opened_clean(same, &what));
        assert_ne!(expected, shown_bodies(&older), "{what}");
        assert_eq!(shown_bodies(&opened_clean(doc, &what)), expected, "{what}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Undo and redo in such a design, opened with the model it was saved with and rebuilt beside
/// the window: every step taken before the rebuild keeps the parts where they were (#40820).
#[test]
fn undo_and_redo_keep_an_older_readers_parts_in_place() {
    let dir = temp_dir("older-assembly-undo");
    // A file with one part keeps its index and name, so its import is as it was.
    let (seen, file) = misread_screw();
    let one = ("a quantity of the only part".to_string(), seen, file);
    for (what, seen, file) in misread_rigs(&dir).into_iter().chain([one]) {
        let (older, doc) = saved_by_an_older_reader(&dir, &seen, &file, false);
        let expected = shown_bodies(&older);
        let first = opened_clean(doc.clone(), &what);
        let doc_features = doc.features.clone();
        let mut shown = Session::with_model(std::sync::Arc::new(doc), solidcraft_doc::Visibility::default(), older.model.clone());
        shown.mark_saved();
        shown.undo.push(crate::Snapshot::of(&shown, "Hide"));
        shown.redo.push(crate::Snapshot::of(&shown, "Show"));
        // A step from before the import has no body to keep in place.
        let mut empty = crate::Snapshot::of(&shown, "Insert");
        empty.doc = Default::default();
        shown.undo.insert(0, empty);
        shown.recheck = crate::cmd::open_saved_model::Recheck::start(shown.doc.clone(), None, shown.model.state(), shown.validation());
        let said = shown.settle_recheck(true);
        assert!(said.is_empty(), "{what}: {said:?}");
        assert_eq!(shown_bodies(&shown), expected, "{what}");
        assert_eq!(first.doc.body_offsets, older.doc.body_offsets, "{what}: the design's own places are as they were");
        if what == "a quantity of the only part" {
            assert_eq!(first.doc.features, doc_features, "{what}: the import is as it was");
        }
        for step in shown.undo.iter().skip(1).chain(&shown.redo) {
            assert_eq!(step.doc.body_offsets, first.doc.body_offsets, "{what}, {}", step.label);
            assert_eq!(step.doc.features, first.doc.features, "{what}, {}", step.label);
        }
        assert!(shown.undo[0].doc.body_offsets.is_empty(), "{what}");
        for step in ["edit.undo", "edit.redo", "edit.redo"] {
            run(&mut shown, step, json!({}));
            assert_eq!(shown_bodies(&shown), expected, "{what}, {step}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Such a design opens with the model it was saved with (#40820): every body is where that model
/// has it, so none came out differently, though the file has some of them elsewhere. One that did
/// (here a round of another size) is kept as it was saved, in its place, and so is the part a
/// flattened file never had. A linked import's bodies are shown as rebuilt instead, for the link to
/// follow the file. The command line compares them the same.
#[test]
fn a_part_kept_as_an_older_reader_saved_it_stays_in_place() {
    use crate::cmd::open_saved_model::{Recheck, keep_saved_model};
    let dir = temp_dir("older-assembly-model");
    for (what, seen, file) in misread_rigs(&dir) {
        for case in 0..8 {
            let [flatten, round, link] = [1, 2, 4].map(|bit| case & bit != 0);
            let what = format!("{what}, flatten {flatten}, round {round}, link {link}");
            let mut older = Session::default();
            let mut doc = inserted_by_an_older_reader(&mut older, &dir, &seen, &file, json!({"flatten": flatten, "link": link}));
            if round {
                let state = older.world_state().unwrap();
                let pin = state.bodies.iter().find(|b| b.name.ends_with("Pin")).unwrap();
                let at = solidcraft_kernel::measure(&pin.body).unwrap().bbox;
                run(&mut older, "solid.fillet", json!({"edges": [[(at.min.x + at.max.x) / 2.0, at.min.y, at.max.z]], "radius": 0.5}));
                let mut step = older.doc.features.last().unwrap().clone();
                if let solidcraft_doc::FeatureKind::Fillet { radius, .. } = &mut step.kind {
                    *radius = "0.25".into();
                }
                doc.features.push(step);
                doc.next_id = older.doc.next_id;
            }
            let gone = flatten && what.starts_with("a deeper name");
            let mut expected = shown_bodies(&older);
            if gone && link {
                expected.retain(|(_, at)| *at != extra_pin(&what));
            }
            let saved = || older.model.saved(&older.doc).unwrap();
            let mut opened = Session::opened(doc.clone(), None);
            let told = opened.rebuilt_differently(&saved());
            let said = keep_saved_model(&mut opened, &saved());
            for lines in [&told, &said] {
                assert_eq!(lines.is_empty(), !(round || gone), "{what}: {lines:?}");
                assert!(lines.iter().all(|line| line.contains("Pin") || line.contains("Fillet")), "{what}: {lines:?}");
            }
            assert_eq!(shown_bodies(&opened), expected, "{what}");
            // The same beside the window.
            let mut shown = Session::with_model(std::sync::Arc::new(doc), solidcraft_doc::Visibility::default(), older.model.clone());
            shown.recheck = Recheck::start(shown.doc.clone(), Some(saved()), shown.model.state(), shown.validation());
            assert_eq!(shown.settle_recheck(true), said, "{what}");
            assert_eq!(shown_bodies(&shown), expected, "{what}, beside the window");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design that holds one body of such a file (`body_index`) keeps that body in its place,
/// though this reader counts the file's bodies otherwise (#40820): by the old count it was
/// another body, or none.
#[test]
fn a_single_body_an_older_reader_chose_stays_the_same_body_in_place() {
    let dir = temp_dir("older-assembly-body");
    for (what, seen, file) in misread_rigs(&dir) {
        let count = solidcraft_kernel::step_import(&seen).unwrap().bodies.len();
        for (index, flatten) in (0..count).flat_map(|k| [(k, false), (k, true)]) {
            let what = format!("{what}, body {index}, flatten {flatten}");
            let mut older = Session::default();
            let doc = inserted_by_an_older_reader(&mut older, &dir, &seen, &file, json!({"body_index": index, "flatten": flatten}));
            let expected = shown_bodies(&older);
            assert_eq!(expected.len(), 1, "{what}");
            let opened = opened_clean(doc, &what);
            assert_eq!(shown_bodies(&opened), expected, "{what}");
            let again = opened_clean((*opened.doc).clone(), &what);
            assert_eq!(shown_bodies(&again), expected, "{what}, opened again");
            assert_eq!(again.doc.features, opened.doc.features, "{what}, opened again");
            let mut linked = opened;
            let reply = run(&mut linked, "component.update_links", json!({}));
            assert_eq!(shown_bodies(&linked), expected, "{what}, the same file: {reply}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Steps made on such a design's parts after the import, a pocket sketched on a face and a round,
/// keep their result: the parts they are on are where they were when each step runs (#40820).
#[test]
fn steps_on_an_older_readers_part_keep_their_result() {
    use sha2::{Digest, Sha256};
    let dir = temp_dir("older-assembly-steps");
    let shown = |s: &Session| -> Vec<(String, [i64; 6], i64)> {
        let measured = |b: &solidcraft_doc::ModelBody| {
            let m = solidcraft_kernel::measure(&b.body).unwrap();
            (b.name.clone(), key(m.bbox), (m.volume * 1000.0).round() as i64)
        };
        let mut out: Vec<_> = s.world_state().unwrap().bodies.iter().map(measured).collect();
        out.sort();
        out
    };
    let place = |s: &Session, name: &str| {
        let state = s.world_state().unwrap();
        let body = state.bodies.iter().find(|b| b.name.ends_with(name)).unwrap();
        solidcraft_kernel::measure(&body.body).unwrap().bbox
    };
    for (what, seen, file) in misread_rigs(&dir) {
        for flatten in [false, true] {
            let what = format!("{what}, flatten {flatten}");
            let (mut older, _) = saved_by_an_older_reader(&dir, &seen, &file, flatten);
            let base = place(&older, "Base");
            let top = [base.min.x + 80.0, base.min.y + 30.0, base.max.z];
            let sketch = run(&mut older, "sketch.create", json!({"plane": {"face": top}}))["sketch"].clone();
            run(&mut older, "sketch.rectangle.two_point", json!({"p0": [3, 3], "p1": [7, 7]}));
            run(&mut older, "sketch.finish", json!({}));
            run(&mut older, "solid.extrude", json!({"sketch": sketch, "distance": -2, "operation": "cut"}));
            let beam = place(&older, "Beam");
            let edge = [(beam.min.x + beam.max.x) / 2.0, beam.min.y, beam.max.z];
            run(&mut older, "solid.fillet", json!({"edges": [edge], "radius": 1}));
            // The file is the same one for both readers, so the faces the steps name in it, by
            // its hash, are of the file with the record too.
            let digest = |text: &str| format!("{:x}", Sha256::digest(text.as_bytes()));
            let mut doc = (*older.doc).clone();
            let mut read = String::new();
            for f in &mut doc.features {
                if let solidcraft_doc::FeatureKind::Import { step, .. } = &mut f.kind {
                    read = digest(step);
                    *step = file.as_str().into();
                }
            }
            let text = serde_json::to_string(&doc).unwrap();
            assert!(text.contains(&read), "{what}: no step names a face of the file");
            let doc = serde_json::from_str(&text.replace(&read, &digest(&file))).unwrap();
            let mut expected = shown(&older);
            if flatten && what.starts_with("a deeper name") {
                expected.retain(|(_, at, _)| *at != extra_pin(&what));
            }
            assert_eq!(shown(&opened_clean(doc, &what)), expected, "{what}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Update Links on such a design: the file as it was changes nothing, and once the file is
/// written again the design is what a new insert of it gives, with the placements the file
/// never had named in the reply (#40820).
#[test]
fn update_links_gives_an_older_readers_assembly_the_files_own_structure() {
    let dir = temp_dir("older-assembly-link");
    let path = dir.join("rig.step");
    for (what, seen, file) in misread_rigs(&dir) {
        for flatten in [false, true] {
            let what = format!("{what}, flatten {flatten}");
            let (_, doc) = saved_by_an_older_reader(&dir, &seen, &file, flatten);
            let mut s = Session::opened(doc, None);
            let before = shown_bodies(&s);
            let reply = run(&mut s, "component.update_links", json!({}));
            assert_eq!(shown_bodies(&s), before, "{what}: the same file: {reply}");
            std::fs::write(&path, file.replacen("ISO-10303-21;", "ISO-10303-21;\n/* written again */", 1)).unwrap();
            let reply = run(&mut s, "component.update_links", json!({}));
            assert_eq!(shown_boxes(&s), file_boxes(&path.to_string_lossy()), "{what}: {reply}");
            if !flatten && what.starts_with("a deeper name") {
                assert!(reply["warnings"].to_string().contains("no longer has these placements, so they were removed: Pin-3"), "{what}: {reply}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn step_source_link_update_rebuilds_downstream_features() {
    let dir = temp_dir("link-downstream");
    let path = part_file(&dir, "bracket");
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [5, 5, 10]}}))["sketch"].clone();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [3, 3], "p1": [7, 7]}));
    run(&mut s, "sketch.finish", json!({}));
    let cut = run(&mut s, "solid.extrude", json!({"sketch": sketch, "distance": -20, "operation": "cut"}))["feature"].as_u64().unwrap();
    let volume = |s: &Session| s.world_state().unwrap().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum::<f64>();
    assert!((volume(&s) - (6000.0 - 160.0)).abs() < 1e-5);
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length": 40, "width": 20, "height": 10}));
    run(&mut source, "file.export", json!({"path": path}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert!(s.model.result(cut).unwrap().error.is_none(), "{updated}: {:?}", s.model.result(cut).unwrap().error);
    assert!((volume(&s) - (8000.0 - 160.0)).abs() < 1e-5, "volume after the update: {} {updated} {}", volume(&s), s.doc.to_json());
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&s) - (6000.0 - 160.0)).abs() < 1e-5);
    run(&mut s, "edit.redo", json!({}));
    assert!((volume(&s) - (8000.0 - 160.0)).abs() < 1e-5);
    let mut sphere = Session::default();
    run(&mut sphere, "solid.sphere", json!({"radius": 5}));
    run(&mut sphere, "file.export", json!({"path": path}));
    let lost = run(&mut s, "component.update_links", json!({}));
    assert!(lost["warnings"].to_string().contains("no longer exists"), "{lost}");
    assert!(s.model.result(cut).unwrap().error.is_some());
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&s) - (8000.0 - 160.0)).abs() < 1e-5);
    let component = *s.doc.links.keys().next().unwrap();
    run(&mut s, "component.break_link", json!({"component": component}));
    assert!(s.model.result(cut).unwrap().error.is_none());
    let saved = dir.join("attached.sc");
    run(&mut s, "file.save", json!({"path": saved}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": saved}));
    assert!(opened.doc.links.is_empty());
    assert!(opened.model.result(cut).unwrap().error.is_none());
    assert!((volume(&opened) - (8000.0 - 160.0)).abs() < 1e-5);
    let _ = std::fs::remove_dir_all(dir);
}

/// Deleting a component of an imported assembly deletes its bodies too (#17578). The Import
/// feature that builds them sits in the assembly's own component, so deleting the part's
/// component only dropped the bodies' component assignment, and they stayed in the design.
/// The bodies left keep their names and places, also when the deleted body had their name first.
#[test]
fn deleting_a_component_of_an_imported_assembly_deletes_its_bodies() {
    let dir = temp_dir("delete-subcomponent");
    // `Plate` (a 20 × 20 × 10 box) and `Pin` (a 10 × 10 × 20 box at x = 40), each with a body
    // named "Part": the import names them "Part" and "Part (2)".
    let plate = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
    let pin = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 20.0)).unwrap();
    let part = |name: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: "Part".into(), body, color: None }],
        children: Vec::new(),
    };
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "TwoParts".into(),
            bodies: Vec::new(),
            children: vec![(1, at(0.0, 0.0, 0.0), "Plate-1".into()), (2, at(40.0, 0.0, 0.0), "Pin-1".into())],
        },
        part("Plate", &plate),
        part("Pin", &pin),
    ];
    let path = dir.join("two_parts.step").to_string_lossy().to_string();
    std::fs::write(&path, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();
    let volumes = |s: &mut Session| -> Vec<(String, i64)> {
        let m = run(s, "inspect.measure", json!({}));
        let mut out: Vec<(String, i64)> = m["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| (b["name"].as_str().unwrap().to_string(), b["volume_mm3"].as_f64().unwrap().round() as i64))
            .collect();
        out.sort();
        out
    };
    let holding = |s: &mut Session| -> Vec<(String, Vec<String>)> { bodies_by_component(s).into_iter().filter(|(_, b)| !b.is_empty()).collect() };

    // The issue's steps: the pin goes with its component, the plate stays.
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(volumes(&mut s), [("Part".to_string(), 4000), ("Part (2)".to_string(), 2000)]);
    run(&mut s, "component.delete", json!({"component": "Pin"}));
    assert_eq!(volumes(&mut s), [("Part".to_string(), 4000)]);
    assert_eq!(holding(&mut s), [("Plate".to_string(), vec!["Part".to_string()])]);
    // Undo brings the pin back.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(volumes(&mut s).len(), 2);

    // The plate goes: the pin keeps its name, though the plate's "Part" is free now, and its place.
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let pin_box = shown_boxes(&s).into_iter().find(|b| b[0] == 40_000).unwrap();
    run(&mut s, "component.delete", json!({"component": "Plate"}));
    let expected = [("Pin".to_string(), vec!["Part (2)".to_string()])];
    assert_eq!(holding(&mut s), expected);
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(holding(&mut s), expected, "rebuilt");
    assert_eq!(shown_boxes(&s), [pin_box]);
    // Saved and opened again, it is the same.
    let design = dir.join("pin.solidcraft").to_string_lossy().to_string();
    run(&mut s, "file.save_as", json!({"path": design}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": design}));
    assert_eq!(holding(&mut again), expected, "reopened");
    assert_eq!(shown_boxes(&again), [pin_box]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A STEP assembly `FourParts` of four parts in a row, Plate, Pin, Peg and Cap, each with a body
/// named "Part".
fn four_parts_file(dir: &std::path::Path) -> String {
    // Four parts in a row, each with a body named "Part".
    let plate = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
    let pin = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 20.0)).unwrap();
    let peg = box_solid(Vec3::ZERO, Vec3::new(5.0, 5.0, 8.0)).unwrap();
    let cap = box_solid(Vec3::ZERO, Vec3::new(6.0, 6.0, 5.0)).unwrap();
    let part = |name: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: "Part".into(), body, color: None }],
        children: Vec::new(),
    };
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "FourParts".into(),
            bodies: Vec::new(),
            children: vec![
                (1, at(0.0, 0.0, 0.0), "Plate-1".into()),
                (2, at(40.0, 0.0, 0.0), "Pin-1".into()),
                (3, at(80.0, 0.0, 0.0), "Peg-1".into()),
                (4, at(120.0, 0.0, 0.0), "Cap-1".into()),
            ],
        },
        part("Plate", &plate),
        part("Pin", &pin),
        part("Peg", &peg),
        part("Cap", &cap),
    ];
    let path = dir.join("four_parts.step").to_string_lossy().to_string();
    std::fs::write(&path, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();
    path
}

/// Parts of an imported assembly deleted together (`selection.delete` of their components) go
/// with one evaluation of the model, as one part does, not one each, and leave the design as
/// deleting them one at a time does: the Import skips both, and the parts left keep their bodies'
/// names and places, also rebuilt.
#[test]
fn deleting_components_of_an_imported_assembly_together_evaluates_the_model_once() {
    let dir = temp_dir("delete-subcomponents-together");
    let path = four_parts_file(&dir);
    let inserted = || {
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path}));
        // The import's check of its parts runs beside the session, and settling what it found
        // evaluates the design again: settled here, so each delete below counts its own
        // evaluations alone, however long the check takes.
        for (_, checks) in s.model.running_import_checks() {
            checks.wait();
        }
        s.settle_import_checks();
        s
    };
    let holding = |s: &mut Session| -> Vec<(String, Vec<String>)> { bodies_by_component(s).into_iter().filter(|(_, b)| !b.is_empty()).collect() };
    let deleting = |s: &mut Session, components: Value| {
        let before = s.evaluation_count();
        run(s, "selection.delete", json!({"components": components}));
        s.evaluation_count() - before
    };

    // What is left: the plate and the peg, with the names and places they had.
    let mut all = inserted();
    let kept = |name: &str| !matches!(name, "Pin" | "Cap");
    let expected: Vec<(String, Vec<String>)> = holding(&mut all).into_iter().filter(|(c, _)| kept(c)).collect();
    assert_eq!(expected.len(), 2, "{expected:?}");
    let boxes: Vec<[i64; 6]> = shown_boxes(&all).into_iter().filter(|b| b[0] == 0 || b[0] == 80_000).collect();
    assert_eq!(boxes.len(), 2, "{boxes:?}");

    let for_one = deleting(&mut inserted(), json!(["Pin"]));
    let mut together = inserted();
    assert_eq!(deleting(&mut together, json!(["Pin", "Cap"])), for_one, "two parts, one evaluation");
    let mut apart = inserted();
    run(&mut apart, "component.delete", json!({"component": "Pin"}));
    run(&mut apart, "component.delete", json!({"component": "Cap"}));
    assert!(*together.doc == *apart.doc, "the same design as deleting them one at a time");
    for s in [&mut together, &mut apart] {
        assert_eq!(holding(s), expected);
        assert_eq!(shown_boxes(s), boxes);
        run(s, "timeline.compute_all", json!({}));
        assert_eq!(holding(s), expected, "rebuilt");
        assert_eq!(shown_boxes(s), boxes, "rebuilt");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part deleted together with a component that holds a placement of its assembly, where that
/// assembly stays for a placement outside it, goes as when they are deleted one at a time: the
/// Import of the assembly left skips the part's body, though the component the Import sits in was
/// inside the tree of the other one deleted. So too when the part was moved out of the assembly
/// first (CodeRabbit's sequence on #27117).
#[test]
fn a_part_deleted_with_a_component_its_assembly_outlives_loses_its_body() {
    let dir = temp_dir("delete-part-with-holder");
    let path = four_parts_file(&dir);
    for moved_out in [false, true] {
        let made = || {
            let mut s = Session::default();
            run(&mut s, "component.create", json!({"name": "Holder"}));
            let assembly = run(&mut s, "file.insert_step", json!({"path": path, "link": false}))["component"].as_u64().unwrap();
            for (_, checks) in s.model.running_import_checks() {
                checks.wait();
            }
            s.settle_import_checks();
            run(&mut s, "component.activate", json!({"component": "root"}));
            if moved_out {
                run(&mut s, "component.unlock", json!({"component": assembly}));
                let pin = occurrence_named(&s, "Pin-1");
                run(&mut s, "occurrence.reparent", json!({"occurrence": pin, "parent": "root"}));
            }
            run(&mut s, "occurrence.copy", json!({"component": assembly, "parent": "root", "translate": [0, 100, 0]}));
            s
        };
        let mut together = made();
        run(&mut together, "selection.delete", json!({"components": ["Holder", "Pin"]}));
        let mut apart = made();
        run(&mut apart, "component.delete", json!({"component": "Holder"}));
        run(&mut apart, "component.delete", json!({"component": "Pin"}));
        let pin_gone = |s: &mut Session| !bodies_by_component(s).iter().any(|(c, _)| c == "Pin");
        assert!(pin_gone(&mut apart) && pin_gone(&mut together), "moved out: {moved_out}");
        assert_eq!(apart.model.state().bodies.len(), 3, "moved out: {moved_out}: {:?}", bodies_by_component(&mut apart));
        assert_eq!(together.model.state().bodies.len(), 3, "moved out: {moved_out}: the Pin's body goes: {:?}", bodies_by_component(&mut together));
        assert!(*together.doc == *apart.doc, "moved out: {moved_out}: the same design as deleting them one at a time");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Inspection must inventory the STEP's six placements, not its three definitions (#21797).
/// The expected boxes/volumes come from rig_file's dimensions and the second arm's Z quarter-turn.
#[test]
fn document_inspection_lists_every_nested_step_placement_after_reopening() {
    fn check(s: &mut Session) {
        let doc = s.doc.clone();
        let before = (s.revision, s.undo.len(), s.redo.len(), s.is_dirty(), s.doc.marker);
        let r = run(s, "document.inspect", json!({"measure":true}));
        let bodies = r["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 6, "three part definitions have six placements: {r}");
        let names: std::collections::BTreeSet<_> = bodies.iter().map(|b| b["name"].as_str().unwrap()).collect();
        assert_eq!(names.len(), 6, "each placement has a distinct usable world name");
        for (min, max, volume) in [
            ([0.0, 0.0, 0.0], [100.0, 60.0, 5.0], 30000.0),
            ([10.0, 10.0, 5.0], [30.0, 14.0, 9.0], 320.0),
            ([28.0, 11.0, 9.0], [30.0, 13.0, 19.0], 40.0),
            ([56.0, 10.0, 5.0], [60.0, 30.0, 9.0], 320.0),
            ([57.0, 28.0, 9.0], [59.0, 30.0, 19.0], 40.0),
            ([90.0, 50.0, 5.0], [92.0, 52.0, 15.0], 40.0),
        ] {
            let body = bodies.iter().find(|b| (0..3).all(|k| (b["bbox"]["min"][k].as_f64().unwrap() - min[k]).abs() < 1e-6)).unwrap();
            assert_eq!(body["closed"], true, "{body}");
            assert!((body["volume_mm3"].as_f64().unwrap() - volume).abs() < 1e-6, "{body}");
            for (k, expected) in max.into_iter().enumerate() {
                assert!((body["bbox"]["max"][k].as_f64().unwrap() - expected).abs() < 1e-6, "{body}");
            }
        }
        assert!((bodies.iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum::<f64>() - 30760.0).abs() < 1e-6);
        let listed = run(s, "document.inspect", json!({"bodies":"names", "measure":true}));
        assert_eq!(listed["bodies"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect::<std::collections::BTreeSet<_>>(), names);
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc));
        assert_eq!((s.revision, s.undo.len(), s.redo.len(), s.is_dirty(), s.doc.marker), before);
    }
    let dir = temp_dir("inspect-placements");
    let path = rig_file(&dir);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path":path}));
    assert_eq!(s.model.state().bodies.len(), 3, "the importer still shares the part definitions");
    check(&mut s);
    let design = dir.join("inspection.solidcraft");
    run(&mut s, "file.save_as", json!({"path":design.to_string_lossy()}));
    std::fs::remove_file(path).unwrap();
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path":design.to_string_lossy()}));
    check(&mut reopened);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_link_names_its_importer_and_older_designs_load_without_one() {
    use solidcraft_doc::{DesignLink, LinkImporter};
    let importer =
        LinkImporter { format: "kic.convert".into(), plugin: Some("kic".into()), version: Some("1.2".into()), options: json!({"layers": ["top"]}) };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    s.doc_mut().links.insert(1, DesignLink { path: "board.kic".into(), feature: 1, importer: Some(importer.clone()), ..Default::default() });
    s.doc_mut().links.insert(2, DesignLink { path: "part.sc".into(), feature: 2, ..Default::default() });
    let text = solidcraft_io::write_design(&s.doc).unwrap();
    let read = solidcraft_io::read_design(&text).unwrap();
    assert_eq!(read.links[&1].importer, Some(importer));
    assert!(read.links[&1].path == "board.kic" && !read.links[&1].is_design());
    assert!(read.links[&2].importer.is_none() && read.links[&2].is_design());
    // A link saved before the field has no importer, is a design link, and saves without one.
    let old: DesignLink = serde_json::from_value(json!({"path": "part.sc", "feature": 3})).unwrap();
    assert!(old.importer.is_none() && old.is_design());
    assert!(serde_json::to_value(&old).unwrap().get("importer").is_none());
    // A build that does not know the field ignores it: the design opens with its linked bodies.
    let mut written: serde_json::Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for link in written["links"].as_object_mut().unwrap().values_mut() {
        link.as_object_mut().unwrap().remove("importer");
    }
    let unaware = solidcraft_io::read_design(written.to_string().as_bytes()).unwrap();
    assert!(unaware.links.values().all(|l| l.importer.is_none()) && unaware.links.len() == 2);
    assert_eq!(unaware.features.len(), s.doc.features.len(), "the bodies' features are kept");
}

/// `split_to_files` writes each leaf once and each assembly as a linked `.sc`, then inserts the top.
#[test]
fn split_to_files_writes_leaves_once_and_nested_assemblies() {
    let dir = temp_dir("split-assembly");
    let path = rig_file(&dir);
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true}));
    assert_eq!(r["path"], json!(path), "{r}");
    assert!(r["system"].is_string(), "system: {r}");
    assert_eq!(r["content_sha256"].as_str().map(str::len), Some(64), "content_sha256: {r}");
    assert!(r.get("param_warnings").is_none(), "{r}");
    let files = r["split_files"].as_array().expect("split_files");
    let names: Vec<String> =
        files.iter().filter_map(|f| f.as_str()).map(|p| std::path::Path::new(p).file_stem().unwrap().to_string_lossy().into_owned()).collect();
    for n in ["Base", "Beam", "Pin", "Arm", "rig"] {
        assert!(names.iter().any(|x| x == n), "{n} in {names:?}; {r}");
    }
    assert_eq!(names.iter().filter(|n| *n == "Pin").count(), 1, "Pin once: {names:?}");
    // The design holds a link to the top assembly, not a live STEP Import of the whole tree.
    assert!(s.doc.links.values().any(|l| l.path.contains("rig")), "{:?}", s.doc.links);
    let arm = out.join("Arm.sc");
    let mut arm_s = Session::default();
    run(&mut arm_s, "doc.open", json!({"path": arm.to_string_lossy()}));
    assert_eq!(arm_s.doc.links.len(), 2, "Arm links Beam and Pin: {:?}", arm_s.doc.links);
    let pin_links: Vec<_> = arm_s.doc.links.values().filter(|l| l.path.contains("Pin")).collect();
    assert_eq!(pin_links.len(), 1);
    for id in arm_s.doc.links.keys() {
        let parent = arm_s.doc.components.iter().find(|c| c.id == *id).map(|c| c.parent);
        assert_eq!(parent, Some(0), "linked component {id} sits on the design, not in an envelope");
    }
    assert!(
        !arm_s.doc.components.iter().any(|c| c.parent == 0 && !arm_s.doc.links.contains_key(&c.id)),
        "Arm.sc has no extra envelope component: {:?}",
        arm_s.doc.components.iter().map(|c| (c.id, c.parent, c.name.as_str())).collect::<Vec<_>>()
    );

    let root = std::path::Path::new(r["split_root"].as_str().expect("split_root"));
    let mut rig = Session::default();
    run(&mut rig, "doc.open", json!({"path": root.to_string_lossy()}));
    let (arm_id, arm_link) = rig.doc.links.iter().find(|(_, l)| l.path.contains("Arm")).expect("Arm link");
    assert!(arm_link.tree.is_some(), "default split keeps Arm's components");
    let nested: Vec<&str> = rig.doc.components.iter().filter(|c| c.parent == *arm_id).map(|c| c.name.as_str()).collect();
    assert!(nested.iter().any(|n| n.starts_with("Beam")), "Beam inside Arm in {nested:?}");
    assert!(nested.iter().any(|n| n.contains("Pin")), "Pin inside Arm in {nested:?}");
    assert!(!nested.iter().any(|n| n.starts_with("Arm")), "no double envelope named Arm: {nested:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn split_to_files_structure_false_flattens_a_linked_subassembly() {
    let dir = temp_dir("split-flat-structure");
    let path = rig_file(&dir);
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let r = run(
        &mut s,
        "file.insert_step",
        json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true, "structure": false}),
    );
    let arm = out.join("Arm.sc");
    let mut arm_s = Session::default();
    run(&mut arm_s, "doc.open", json!({"path": arm.to_string_lossy()}));
    for id in arm_s.doc.links.keys() {
        let parent = arm_s.doc.components.iter().find(|c| c.id == *id).map(|c| c.parent);
        assert_eq!(parent, Some(0), "envelope is stripped even with structure: false");
    }
    let root = std::path::Path::new(r["split_root"].as_str().expect("split_root"));
    let mut rig = Session::default();
    run(&mut rig, "doc.open", json!({"path": root.to_string_lossy()}));
    let arm_link = rig.doc.links.values().find(|l| l.path.contains("Arm")).expect("Arm link");
    assert!(arm_link.tree.is_none(), "structure: false leaves Arm as one component");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A one-part STEP file named `bracket.step`, with the header `header`.
fn bracket_step(dir: &std::path::Path, header: StepHeader) -> String {
    let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let products = vec![ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: "Bracket".into(),
        bodies: vec![ExportBody { name: "Bracket".into(), body: &body, color: None }],
        children: Vec::new(),
    }];
    let text = step_export_products(&products, 0, &header).unwrap();
    let path = dir.join("bracket.step");
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().to_string()
}

/// Rewrite the exported product's definition fields and append `properties` (with `{pds}` and
/// `{ctx}` standing for the product definition shape and the representation context).
fn patch_product(path: &str, product: &str, definition: &str, formation: &str, properties: &str) {
    let text = std::fs::read_to_string(path).unwrap();
    let text = text
        // With no part number, the export leaves PRODUCT.id empty (it no longer repeats the name).
        .replace("PRODUCT('','Bracket','',", &format!("PRODUCT('{definition}','{product}','',"))
        .replace("PRODUCT_DEFINITION_FORMATION('','',", &format!("PRODUCT_DEFINITION_FORMATION('{formation}','',"))
        .replace("PRODUCT_DEFINITION('design','',", &format!("PRODUCT_DEFINITION('{definition}','Wspornik',"));
    let pds = text
        .lines()
        .find_map(|l| {
            let (id, rest) = l.strip_prefix('#')?.split_once('=')?;
            rest.starts_with("PRODUCT_DEFINITION_SHAPE(").then(|| id.to_string())
        })
        .expect("a product definition shape");
    let ctx = text
        .lines()
        .find_map(|l| {
            let (_, rest) = l.strip_prefix('#')?.split_once('=')?;
            if !rest.starts_with("SHAPE_REPRESENTATION(") {
                return None;
            }
            let (_, c) = rest.rsplit_once('#')?;
            Some(c.trim_end_matches([';', ')']).trim().to_string())
        })
        .expect("a representation context");
    let properties = properties.replace("{pds}", &pds).replace("{ctx}", &ctx);
    let text = text.replace("ENDSEC;\nEND-ISO-10303-21;", &format!("{properties}ENDSEC;\nEND-ISO-10303-21;"));
    std::fs::write(path, text).unwrap();
}

#[test]
fn split_to_files_writes_metadata_from_step() {
    let dir = temp_dir("split-metadata");
    let path = bracket_step(
        &dir,
        StepHeader {
            part_number: String::new(),
            revision: String::new(),
            file_name: "bracket.step".into(),
            time_stamp: "2026-12-03T10:00:00".into(),
            author: "Jane Doe".into(),
            organization: "ACME".into(),
            description: "A bracket".into(),
            ..Default::default()
        },
    );
    patch_product(
        &path,
        "Bracket",
        "BR-1042",
        "B",
        "#9001=PROPERTY_DEFINITION('drawing_number','numer rysunku',#{pds});\n\
         #9002=REPRESENTATION('',(#9003),#{ctx});\n\
         #9003=DESCRIPTIVE_REPRESENTATION_ITEM('drawing_number','R-77');\n\
         #9004=PROPERTY_DEFINITION_REPRESENTATION(#9001,#9002);\n\
         #9005=PROPERTY_DEFINITION('material','material',#{pds});\n\
         #9006=REPRESENTATION('',(#9007),#{ctx});\n\
         #9007=DESCRIPTIVE_REPRESENTATION_ITEM('material','1.4301');\n\
         #9008=PROPERTY_DEFINITION_REPRESENTATION(#9005,#9006);\n",
    );
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true}));
    assert!(r["split_files"].is_array(), "{r}");
    let file = out.join("bracket.sc");
    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": file.to_string_lossy()}));
    assert_eq!(part.doc.metadata.text("part_number"), Some("BR-1042"));
    assert_eq!(part.doc.metadata.text("description"), Some("Wspornik"));
    assert_eq!(part.doc.metadata.text("revision"), Some("B"));
    assert_eq!(part.doc.metadata.text("material"), Some("1.4301"));
    assert_eq!(part.doc.metadata.text("author"), Some("Jane Doe"));
    assert_eq!(part.doc.metadata.text("organization"), Some("ACME"));
    let import = part.doc.metadata.get("step.import").expect("step.import");
    assert_eq!(import["file_name"], "bracket.step");
    assert_eq!(import["content_sha256"].as_str().map(str::len), Some(64));
    let root = part.doc.components.iter().find(|c| c.parent == 0).expect("the root component");
    assert_eq!(root.metadata.text("part_number"), Some("BR-1042"));
    assert_eq!(root.properties.get("drawing_number").map(String::as_str), Some("R-77"));
    let bom = run(&mut part, "assembly.bom", json!({}));
    assert_eq!(bom["rows"][0]["properties"]["drawing_number"], "R-77", "{bom}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn split_to_files_metadata_placeholders_are_ignored() {
    let dir = temp_dir("split-metadata-placeholders");
    let path = bracket_step(&dir, StepHeader { description: "A bracket".into(), ..Default::default() });
    patch_product(&path, "NONE", "NONE", "Open CASCADE STEP translator 7.5", "");
    let text = std::fs::read_to_string(&path).unwrap().replace("'Wspornik'", "'Body1'");
    std::fs::write(&path, text).unwrap();
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true}));
    assert!(r["split_files"].is_array(), "{r}");
    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": out.join("bracket.sc").to_string_lossy()}));
    for key in ["part_number", "revision", "material", "finish"] {
        assert_eq!(part.doc.metadata.text(key), None, "{key}: {:?}", part.doc.metadata);
    }
    assert_eq!(part.doc.metadata.text("description"), Some("A bracket"), "the header's description, not the placeholder");
    assert!(part.doc.metadata.get("step.properties").is_none(), "{:?}", part.doc.metadata);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn split_to_files_metadata_limits_and_bad_properties_warn() {
    let dir = temp_dir("split-metadata-limits");
    let path = bracket_step(&dir, StepHeader::default());
    let long = "x".repeat(5000);
    let bad_name = "n".repeat(200);
    patch_product(
        &path,
        "Bracket",
        "BR-1042",
        "B",
        &format!(
            "#9001=PROPERTY_DEFINITION('too_long','',#{{pds}});\n\
             #9002=REPRESENTATION('',(#9003),#{{ctx}});\n\
             #9003=DESCRIPTIVE_REPRESENTATION_ITEM('too_long','{long}');\n\
             #9004=PROPERTY_DEFINITION_REPRESENTATION(#9001,#9002);\n\
             #9005=PROPERTY_DEFINITION('{bad_name}','',#{{pds}});\n\
             #9006=REPRESENTATION('',(#9007),#{{ctx}});\n\
             #9007=DESCRIPTIVE_REPRESENTATION_ITEM('{bad_name}','value');\n\
             #9008=PROPERTY_DEFINITION_REPRESENTATION(#9005,#9006);\n\
             #9009=PROPERTY_DEFINITION('numeric','',#{{pds}});\n\
             #9010=REPRESENTATION('',(#9011),#{{ctx}});\n\
             #9011=MEASURE_REPRESENTATION_ITEM('numeric',LENGTH_MEASURE(1.),#{{ctx}});\n\
             #9012=PROPERTY_DEFINITION_REPRESENTATION(#9009,#9010);\n"
        ),
    );
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true}));
    let warnings = r["warnings"].as_array().cloned().unwrap_or_default();
    let text = warnings.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
    assert!(text.contains("too_long"), "{text}");
    assert!(text.contains("not usable"), "{text}");
    assert!(text.contains("no text value"), "{text}");
    assert!(out.join("bracket.sc").exists(), "the file is written anyway");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The reply names every attribute, part number and material value of the file that the design does
/// not have, as the file writes it, and the design has the others (#36637): inserted, the material
/// alone; split into files, the part number and the texts, and not the material.
#[test]
fn attributes_a_step_file_loses_are_named_with_their_values() {
    let dir = temp_dir("attributes-named");
    let path = bracket_step(&dir, StepHeader::default());
    let property = |base: u32, name: &str, description: &str, item: &str| {
        format!(
            "#{base}=PROPERTY_DEFINITION('{name}','{description}',#{{pds}});\n#{}=REPRESENTATION('',(#{}),#{{ctx}});\n#{1}={item};\n\
             #{}=PROPERTY_DEFINITION_REPRESENTATION(#{base},#{0});\n",
            base + 1,
            base + 2,
            base + 3
        )
    };
    let ratio = |value: &str, unit: u32| format!("MEASURE_REPRESENTATION_ITEM('',POSITIVE_RATIO_MEASURE({value}),#{unit})");
    let properties = [
        property(9010, "coating", "", "DESCRIPTIVE_REPRESENTATION_ITEM('','ZnNi')"),
        property(9020, "coat thickness", "", "MEASURE_REPRESENTATION_ITEM('',LENGTH_MEASURE(0.02),#9001)"),
        property(9030, "material property", "material name", "DESCRIPTIVE_REPRESENTATION_ITEM('','Housing alloy')"),
        property(9040, "material property", "density", &ratio("7.", 9002)),
        property(9050, "material property", "thermal expansion", &ratio("1.2E-05", 9003)),
        "#9001=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n#9002=DERIVED_UNIT((#9004,#9005));\n\
           #9003=DERIVED_UNIT((#9006));\n#9004=DERIVED_UNIT_ELEMENT(#9007,1.);\n#9005=DERIVED_UNIT_ELEMENT(#9008,-3.);\n\
           #9006=DERIVED_UNIT_ELEMENT(#9009,-1.);\n#9007=(MASS_UNIT()NAMED_UNIT(*)SI_UNIT($,.GRAM.));\n\
           #9008=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.));\n\
           #9009=(NAMED_UNIT(*)SI_UNIT($,.KELVIN.)THERMODYNAMIC_TEMPERATURE_UNIT());\n"
            .to_string(),
    ]
    .concat();
    patch_product(&path, "Bracket", "BR-7", "C", &properties);

    let row = |name: &str, class: &str, kind: &str, value: Value, unit: Option<&str>, reason: Option<&str>| {
        let mut row = json!({"part": "Bracket", "on": "part", "name": name, "class": class, "type": kind, "value": value, "kept": reason.is_none()});
        for (key, text) in [("unit", unit), ("reason", reason)] {
            if let Some(text) = text {
                row[key] = json!(text);
            }
        }
        row
    };
    let density = "gram centimetre^-3";
    let lost = [
        row("coat thickness", "user", "measure", json!(0.02), Some("millimetre"), Some("not_text")),
        row("thermal expansion", "material", "measure", json!(1.2e-5), Some("kelvin^-1"), Some("material_value")),
    ];
    let texts = |reason: Option<&str>| {
        [("coating", "user", "ZnNi"), ("part_number", "pdm", "BR-7"), ("revision", "pdm", "C"), ("description", "pdm", "Wspornik")]
            .map(|(name, class, value)| row(name, class, "text", json!(value), None, reason))
    };
    let material = |reason: Option<&str>| {
        [
            row("material name", "material", "text", json!("Housing alloy"), None, reason),
            row("density", "material", "measure", json!(7.0), Some(density), reason),
        ]
    };
    let sorted = |rows: &[Value]| {
        let mut rows: Vec<String> = rows.iter().map(Value::to_string).collect();
        rows.sort();
        rows
    };
    let check = |reply: &Value, kept: &[Value], not_kept: &[Value]| {
        let attributes = &reply["attributes"];
        assert_eq!((&attributes["kept"], &attributes["not_kept"]), (&json!(kept.len()), &json!(not_kept.len())), "{attributes}");
        assert!(attributes.get("rows_left_out").is_none(), "{attributes}");
        let rows = attributes["rows"].as_array().unwrap();
        assert_eq!(sorted(&rows[..not_kept.len()]), sorted(not_kept), "the ones not kept come first");
        assert_eq!(sorted(&rows[not_kept.len()..]), sorted(kept));
    };

    for command in ["file.insert_step", "doc.open"] {
        let mut s = Session::default();
        let r = run(&mut s, command, json!({"path": path}));
        check(&r, &material(None), &[&lost[..], &texts(Some("only_with_split_to_files"))].concat());
        let body = &s.world_state().unwrap().bodies[0].name;
        assert_eq!(s.doc.materials.get(body).map(String::as_str), Some("Housing alloy"));
        let c = s.doc.components.iter().find(|c| c.name.contains("racket")).unwrap();
        assert!(c.metadata.text("part_number").is_none() && c.properties.is_empty(), "{c:?}");
    }

    let out = dir.join("parts");
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy()}));
    check(&r, &texts(None), &[&lost[..], &material(Some("not_with_split_to_files"))].concat());
    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": out.join("bracket.sc").to_string_lossy()}));
    let root = part.doc.components.iter().find(|c| c.parent == 0).expect("the root component");
    for (key, value) in [("part_number", "BR-7"), ("revision", "C"), ("description", "Wspornik")] {
        assert_eq!(root.metadata.text(key), Some(value));
    }
    assert_eq!(root.properties.get("coating").map(String::as_str), Some("ZnNi"));
    assert!(part.doc.materials.is_empty(), "{:?}", part.doc.materials);

    // A name alone, of a material the design does not have, gives the body none.
    let text = std::fs::read_to_string(&path).unwrap().replace("'density',#", "'hardness',#").replace("#9002);", "#9003);");
    std::fs::write(&path, text).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    let name = r["attributes"]["rows"].as_array().unwrap().iter().find(|row| row["name"] == "material name").unwrap();
    assert_eq!((&name["kept"], &name["reason"]), (&json!(false), &json!("material_not_used")), "{name}");
    assert!(s.doc.materials.is_empty(), "{:?}", s.doc.materials);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The first record `NAME(…)` of `text` that contains `with`: its `#id`.
fn record_id<'a>(text: &'a str, name: &str, with: &str) -> &'a str {
    let is = |line: &&str| line.split_once('=').is_some_and(|(_, record)| record.starts_with(&format!("{name}(")) && record.contains(with));
    text.lines().find(is).and_then(|line| line.split('=').next()).unwrap_or_else(|| panic!("no {name} with {with}"))
}

/// `text` with `records` added, each `{pds}` in them the shape of the product `name`.
fn with_records_on(text: &str, name: &str, records: &str) -> String {
    let product = record_id(text, "PRODUCT", &format!("'{name}'"));
    let formation = record_id(text, "PRODUCT_DEFINITION_FORMATION", &format!("{product})"));
    let definition = record_id(text, "PRODUCT_DEFINITION", &format!("{formation},"));
    let shape = record_id(text, "PRODUCT_DEFINITION_SHAPE", &format!("{definition})"));
    text.replace("ENDSEC;\nEND-ISO", &format!("{}ENDSEC;\nEND-ISO", records.replace("{pds}", shape)))
}

/// The property `name` of `{pds}` as `#base` to `#base + 3`, its value `item`.
fn property_records(base: usize, name: &str, description: &str, item: &str) -> String {
    let [rep, value, link] = [1, 2, 3].map(|k| base + k);
    format!(
        "#{base}=PROPERTY_DEFINITION('{name}','{description}',{{pds}});\n#{rep}=REPRESENTATION('',(#{value}),$);\n#{value}={item};\n\
         #{link}=PROPERTY_DEFINITION_REPRESENTATION(#{base},#{rep});\n"
    )
}

fn numbered_part<'a>(name: &'a str, bodies: Vec<ExportBody<'a>>, children: Vec<(usize, [[f64; 4]; 4], String)>) -> ExportProduct<'a> {
    ExportProduct { part_number: format!("PN-{name}"), revision: String::new(), name: name.into(), bodies, children }
}

/// The reply's rows of `field`: the part, whether it is kept and why not.
fn rows_of(reply: &Value, field: &str) -> Vec<(String, bool, String)> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let rows = reply["attributes"]["rows"].as_array().unwrap().iter();
    let mut rows: Vec<_> =
        rows.filter(|row| row["name"] == field).map(|row| (text(&row["part"]), row["kept"] == true, text(&row["reason"]))).collect();
    rows.sort();
    rows
}

/// A part of the file that is no component of the design has its part number nowhere, and the reply
/// says so (#36637 review): one the file places twice as large, whose body goes to the assembly, and
/// one without a body. The product that is the import's own component has its own, whatever products
/// without a body stand beside it.
#[test]
fn the_part_number_of_a_part_that_is_no_component_is_told_as_lost() {
    let dir = temp_dir("attributes-no-component");
    let plate = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap();
    let body = |name: &str| vec![ExportBody { name: name.into(), body: &plate, color: None }];
    let placed = [(1, 0.0, "Plate-1"), (2, 40.0, "Pin-1"), (3, 0.0, "Manual-1")].map(|(k, x, name)| (k, at(x, 0.0, 0.0), name.to_string()));
    let products = [
        numbered_part("Rig", Vec::new(), placed.to_vec()),
        numbered_part("Plate", body("Plate"), Vec::new()),
        numbered_part("Pin", body("Pin"), Vec::new()),
        numbered_part("Manual", Vec::new(), Vec::new()),
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let moved = text.lines().filter(|line| line.contains("=ITEM_DEFINED_TRANSFORMATION(")).nth(1).unwrap();
    let larger = with_record(&text, moved, "CARTESIAN_TRANSFORMATION_OPERATOR_3D('','',$,$,#9000,2.,$)");
    let rig = larger.replace("ENDSEC;\nEND-ISO", "#9000=CARTESIAN_POINT('',(40.,0.,0.));\nENDSEC;\nEND-ISO");
    // One part, and beside it one whose only solid doesn't read: no assembly places either.
    let placed = [(1, 0.0, "Plate-1"), (2, 40.0, "Manual-1")].map(|(k, x, name)| (k, at(x, 0.0, 0.0), name.to_string()));
    let both = ExportProduct { part_number: String::new(), ..numbered_part("Both", Vec::new(), placed.to_vec()) };
    let products = [both, numbered_part("Plate", body("Plate"), Vec::new()), numbered_part("Manual", body("Manual"), Vec::new())];
    let mut single = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    for name in ["Plate-1", "Manual-1"] {
        single = with_record(&single, usage_line(&single, name).1, "UNREAD()");
    }
    let solid = single.lines().find(|l| l.contains("=MANIFOLD_SOLID_BREP('Manual',")).expect("the manual's solid");
    let single = with_record(&single, solid, "MANIFOLD_SOLID_BREP('Manual',#999999)");

    let lost = |part: &str| (part.to_string(), false, "no_component".to_string());
    let kept = |part: &str| (part.to_string(), true, String::new());
    for (name, text, expected) in
        [("rig", rig, vec![lost("Manual"), lost("Pin"), kept("Plate"), kept("Rig")]), ("single", single, vec![lost("Manual"), kept("Plate")])]
    {
        let path = dir.join(format!("{name}.step")).to_string_lossy().to_string();
        std::fs::write(&path, text).unwrap();
        let out = dir.join(name);
        let mut s = Session::default();
        let r = run(&mut s, "file.insert_step", json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy()}));
        // The file has each number twice: as the product's id and as a property.
        let mut rows = rows_of(&r, "part_number");
        assert_eq!(rows.len(), 2 * expected.len(), "{name}: {}", r["attributes"]);
        rows.dedup();
        assert_eq!(rows, expected, "{name}: {}", r["attributes"]);
        // The files have the numbers the reply calls kept, and no other.
        let mut found: Vec<String> = Vec::new();
        for file in r["split_files"].as_array().unwrap() {
            let mut part = Session::default();
            run(&mut part, "doc.open", json!({"path": file}));
            found.extend(part.doc.metadata.part_number().map(str::to_string));
        }
        found.sort();
        let numbers: Vec<String> = expected.iter().filter(|(_, kept, _)| *kept).map(|(part, ..)| format!("PN-{part}")).collect();
        assert_eq!(found, numbers, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Text properties too large together for a design's metadata are kept by a part's file, on its
/// component; the file of an assembly has no component of its own, and the reply and the warning say
/// they are lost (#36637 review).
#[test]
fn properties_too_large_for_an_assemblys_file_are_told_as_lost() {
    let dir = temp_dir("attributes-too-large");
    let path = rig_file(&dir);
    let mut text = std::fs::read_to_string(&path).unwrap();
    const EACH: usize = 20;
    for (first, part) in [(9000, "Arm"), (9500, "Pin")] {
        let long = format!("DESCRIPTIVE_REPRESENTATION_ITEM('','{}')", "x".repeat(4000));
        let records: String = (0..EACH).map(|k| property_records(first + 10 * k, &format!("{part} note {k}"), "", &long)).collect();
        text = with_records_on(&text, part, &records);
    }
    std::fs::write(&path, text).unwrap();
    let out = dir.join("parts");
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy()}));
    for k in 0..EACH {
        assert_eq!(rows_of(&r, &format!("Arm note {k}")), [("Arm".to_string(), false, "too_many".to_string())]);
        assert_eq!(rows_of(&r, &format!("Pin note {k}")), [("Pin".to_string(), true, String::new())]);
    }
    let properties = |name: &str| {
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": out.join(format!("{name}.sc")).to_string_lossy()}));
        assert!(part.doc.metadata.get("step.properties").is_none());
        // Without those of the parts the file links.
        part.doc.components.iter().flat_map(|c| c.properties.keys()).filter(|key| key.starts_with(name)).count()
    };
    assert_eq!((properties("Pin"), properties("Arm")), (EACH, 0));
    let warnings: Vec<&str> = r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("too large")).collect();
    assert!(warnings.iter().any(|w| w.contains("`Arm`") && w.contains("were not kept")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("kept on the component")), "{warnings:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A value the design loses is named however many it keeps before it, or loses for another reason
/// (#36637 review): the last part of a long file has a density and no material name, which gives its
/// body none.
#[test]
fn a_material_lost_after_many_kept_ones_is_named() {
    const PARTS: usize = 110;
    let dir = temp_dir("attributes-late");
    let block = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0)).unwrap();
    let names: Vec<String> = (0..PARTS).map(|k| format!("Block {k}")).collect();
    let placed = |k: usize| (k + 1, at(4.0 * k as f64, 0.0, 0.0), format!("Block {k}-1"));
    let mut products = vec![numbered_part("Row", Vec::new(), (0..PARTS).map(placed).collect())];
    products.extend(names.iter().map(|name| numbered_part(name, vec![ExportBody { name: name.clone(), body: &block, color: None }], Vec::new())));
    let mut text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let start = 1_000_000;
    let units = format!(
        "#{start}=DERIVED_UNIT((#1000001,#1000002));\n#1000001=DERIVED_UNIT_ELEMENT(#1000003,1.);\n#1000002=DERIVED_UNIT_ELEMENT(#1000004,-3.);\n\
         #1000003=(MASS_UNIT()NAMED_UNIT(*)SI_UNIT($,.GRAM.));\n#1000004=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.));\n"
    );
    for (k, name) in names.iter().enumerate() {
        let base = start + 10 * (k + 1);
        let density = format!("MEASURE_REPRESENTATION_ITEM('',POSITIVE_RATIO_MEASURE(7.),#{start})");
        let mut records = property_records(base + 4, "material property", "density", &density);
        if k + 1 < PARTS {
            records += &property_records(base, "material property", "material name", "DESCRIPTIVE_REPRESENTATION_ITEM('','Alloy')");
        }
        text = with_records_on(&text, name, &records);
    }
    text = with_records_on(&text, "Row", &units);
    let path = dir.join("row.step").to_string_lossy().to_string();
    std::fs::write(&path, text).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path}));
    assert_eq!(s.doc.materials.len(), PARTS - 1);
    let last = format!("Block {}", PARTS - 1);
    let densities = rows_of(&r, "density");
    assert!(densities.contains(&(last, false, "material_not_used".to_string())), "{densities:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn split_to_files_refuses_flatten_and_existing_files_without_overwrite() {
    let dir = temp_dir("split-refuse");
    let path = rig_file(&dir);
    let mut s = Session::default();
    let err = s
        .execute("file.insert_step", &json!({"path": path, "split_to_files": true, "flatten": true, "split_folder": dir.to_string_lossy()}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("flatten") && err.contains("split_to_files"), "{err}");

    let err = s.execute("file.insert_step", &json!({"path": path, "structure": true})).unwrap_err().to_string();
    assert!(err.contains("structure") && err.contains("split_to_files"), "{err}");

    let out = dir.join("once");
    std::fs::create_dir_all(&out).unwrap();
    run(&mut s, "file.insert_step", json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true}));
    let err =
        s.execute("file.insert_step", &json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy()})).unwrap_err().to_string();
    assert!(err.contains("already exists") || err.contains("overwrite"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn split_to_files_keeps_a_multi_body_part_as_one_file() {
    let dir = temp_dir("split-multibody");
    let a = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let b = box_solid(Vec3::new(20.0, 0.0, 0.0), Vec3::new(5.0, 5.0, 5.0)).unwrap();
    let products = vec![ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: "Block".into(),
        bodies: vec![ExportBody { name: "A".into(), body: &a, color: None }, ExportBody { name: "B".into(), body: &b, color: None }],
        children: Vec::new(),
    }];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("block.step");
    std::fs::write(&path, text).unwrap();
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let r = run(
        &mut s,
        "file.insert_step",
        json!({"path": path.to_string_lossy(), "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true}),
    );
    let files = r["split_files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{r}");
    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": files[0]}));
    assert_eq!(part.model.state().bodies.len(), 2, "both solids in one part file");
    let roots: Vec<_> = part.doc.components.iter().filter(|c| c.parent == 0).map(|c| c.name.as_str()).collect();
    assert_eq!(roots.len(), 1, "a leaf keeps one Import component: {roots:?}");
    assert!(part.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Import { .. })), "the leaf's bodies sit in an Import");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An assembly product that also owns solids: the split keeps those bodies in the assembly `.sc`
/// and still links its child parts (no geometry dropped).
#[test]
fn split_to_files_keeps_bodies_owned_by_an_assembly_with_children() {
    let dir = temp_dir("split-asm-bodies");
    let deck = box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 3.0)).unwrap();
    let pin = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 8.0)).unwrap();
    let bracket = box_solid(Vec3::ZERO, Vec3::new(10.0, 6.0, 4.0)).unwrap();
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Frame".into(),
            bodies: vec![ExportBody { name: "Deck".into(), body: &deck, color: None }],
            // Indices into `products`: 1 = Arm, 2 = Pin.
            children: vec![(1, at(5.0, 5.0, 3.0), "Arm-1".into()), (2, at(30.0, 5.0, 3.0), "Pin-2".into())],
        },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Arm".into(),
            bodies: vec![ExportBody { name: "Bracket".into(), body: &bracket, color: None }],
            children: vec![(2, at(0.0, 0.0, 0.0), "Pin-1".into())],
        },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Pin".into(),
            bodies: vec![ExportBody { name: "Pin".into(), body: &pin, color: None }],
            children: Vec::new(),
        },
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("frame.step");
    std::fs::write(&path, &text).unwrap();
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let r = run(
        &mut s,
        "file.insert_step",
        json!({"path": path.to_string_lossy(), "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true}),
    );
    let files = r["split_files"].as_array().expect("split_files");
    let names: Vec<String> =
        files.iter().filter_map(|f| f.as_str()).map(|p| std::path::Path::new(p).file_stem().unwrap().to_string_lossy().into_owned()).collect();
    // Top assembly file is named after the STEP stem (`frame`), not the product label `Frame`.
    for n in ["Arm", "Pin"] {
        assert!(names.iter().any(|x| x == n), "{n} in {names:?}; {r}");
    }
    assert!(names.iter().any(|x| x.eq_ignore_ascii_case("frame")), "top assembly in {names:?}; {r}");
    assert_eq!(names.iter().filter(|n| *n == "Pin").count(), 1, "Pin once: {names:?}");

    let mut arm = Session::default();
    run(&mut arm, "doc.open", json!({"path": out.join("Arm.sc").to_string_lossy()}));
    assert_eq!(arm.doc.links.len(), 1, "Arm links Pin: {:?}", arm.doc.links);
    assert!(arm.doc.links.values().any(|l| l.path.contains("Pin")), "{:?}", arm.doc.links);
    assert!(!arm.model.state().bodies.is_empty(), "Arm keeps its own Bracket body: {:?}", body_names(&arm));
    let pin_id = *arm.doc.links.keys().next().expect("Pin link");
    assert_eq!(arm.doc.components.iter().find(|c| c.id == pin_id).map(|c| c.parent), Some(0), "Pin sits on the design");
    assert!(
        !arm.doc.components.iter().any(|c| c.parent == 0 && !arm.doc.links.contains_key(&c.id)),
        "Arm's own body is not in an envelope component: {:?}",
        arm.doc.components.iter().map(|c| (c.id, c.parent, c.name.as_str())).collect::<Vec<_>>()
    );

    let root = std::path::Path::new(r["split_root"].as_str().expect("split_root"));
    let mut frame = Session::default();
    run(&mut frame, "doc.open", json!({"path": root.to_string_lossy()}));
    assert!(frame.doc.links.len() >= 2, "Frame links Arm and Pin: {:?}", frame.doc.links);
    assert!(!frame.model.state().bodies.is_empty(), "Frame keeps its own Deck body: {:?}", body_names(&frame));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Mid-write failure removes only files this run created; a pre-existing neighbour is untouched.
#[test]
fn split_to_files_rolls_back_created_files_on_mid_write_failure() {
    let dir = temp_dir("split-rollback");
    let path = rig_file(&dir);
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let other = out.join("Other.sc");
    std::fs::write(&other, b"keep-me").unwrap();
    let before = std::fs::read(&other).unwrap();

    crate::cmd::test_fail_after_saves(2);
    let mut s = Session::default();
    let err = s
        .execute("file.insert_step", &json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true}))
        .unwrap_err()
        .to_string();
    crate::cmd::test_fail_clear();

    assert!(err.contains("save refused") || err.contains("Removed"), "{err}");
    assert!(err.contains("Removed") && err.contains("created by this run"), "{err}");
    assert_eq!(std::fs::read(&other).unwrap(), before, "pre-existing file must stay");
    let leftover: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "Other.sc")
        .collect();
    assert!(leftover.is_empty(), "created files must be removed, leftover {leftover:?}; {err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Preflight refuses when only a later target already exists — nothing new is written.
#[test]
fn split_to_files_refuses_when_one_planned_file_already_exists() {
    let dir = temp_dir("split-one-exists");
    let path = rig_file(&dir);
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("Arm.sc"), b"stale").unwrap();
    let mut s = Session::default();
    let err =
        s.execute("file.insert_step", &json!({"path": path, "split_to_files": true, "split_folder": out.to_string_lossy()})).unwrap_err().to_string();
    assert!(err.contains("already exists") || err.contains("overwrite"), "{err}");
    let names: Vec<_> = std::fs::read_dir(&out).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["Arm.sc".to_string()], "only the pre-existing file: {names:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `Pin` and `PIN` stay two distinct files (case-folded unique), each with its own body size.
#[test]
fn split_to_files_keeps_pin_and_pin_distinct() {
    let dir = temp_dir("split-case-batch");
    let a = box_solid(Vec3::ZERO, Vec3::new(3.0, 3.0, 3.0)).unwrap();
    let b = box_solid(Vec3::ZERO, Vec3::new(4.0, 4.0, 4.0)).unwrap();
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Asm".into(),
            bodies: Vec::new(),
            children: vec![(1, at(0.0, 0.0, 0.0), "p1".into()), (2, at(10.0, 0.0, 0.0), "p2".into())],
        },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Pin".into(),
            bodies: vec![ExportBody { name: "Pin".into(), body: &a, color: None }],
            children: Vec::new(),
        },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "PIN".into(),
            bodies: vec![ExportBody { name: "PIN".into(), body: &b, color: None }],
            children: Vec::new(),
        },
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("case.step");
    std::fs::write(&path, text).unwrap();
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let r = run(
        &mut s,
        "file.insert_step",
        json!({"path": path.to_string_lossy(), "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true}),
    );
    let leaf_paths: Vec<std::path::PathBuf> = r["split_files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f.as_str())
        .map(std::path::PathBuf::from)
        .filter(|p| {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            stem.eq_ignore_ascii_case("pin") || stem.to_ascii_lowercase().starts_with("pin_")
        })
        .collect();
    assert_eq!(leaf_paths.len(), 2, "two Pin/PIN files: {leaf_paths:?}; {r}");
    let keys: std::collections::HashSet<_> = leaf_paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_ascii_lowercase()).collect();
    assert_eq!(keys.len(), 2, "case-folded names must differ: {keys:?}");
    let on_disk: std::collections::HashSet<_> =
        std::fs::read_dir(&out).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_ascii_lowercase()).collect();
    for k in &keys {
        assert!(on_disk.contains(k), "{k} missing from {on_disk:?}");
    }
    let mut sizes = Vec::new();
    for p in &leaf_paths {
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": p.to_string_lossy()}));
        let boxes = shown_boxes(&part);
        assert_eq!(boxes.len(), 1, "{}: {:?}", p.display(), boxes);
        sizes.push(boxes[0]);
    }
    assert_ne!(sizes[0], sizes[1], "each Pin/PIN file keeps its own body size: {sizes:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Names that differ by the case of a non-ASCII letter, or by Unicode form, are one file on a disk
/// that ignores both (Windows, macOS): each part takes its own file, as `Pin` and `PIN` do. On a
/// case-sensitive disk the names are told apart as well, so the result is the same on every system.
#[test]
fn split_to_files_keeps_names_that_differ_by_accent_case_or_form_distinct() {
    let dir = temp_dir("split-accent-batch");
    let sizes = [3.0, 4.0, 5.0];
    let boxes: Vec<_> = sizes.iter().map(|&n| box_solid(Vec3::ZERO, Vec3::new(n, n, n)).unwrap()).collect();
    // Composed capital, composed small, and the small letter as `e` plus an accent mark.
    let names = ["\u{c9}tag\u{e8}re", "\u{e9}tag\u{e8}re", "e\u{301}tag\u{e8}re"];
    let mut products = vec![ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: "Asm".into(),
        bodies: Vec::new(),
        children: vec![(1, at(0.0, 0.0, 0.0), "p1".into()), (2, at(10.0, 0.0, 0.0), "p2".into()), (3, at(20.0, 0.0, 0.0), "p3".into())],
    }];
    for (name, body) in names.iter().zip(&boxes) {
        products.push(ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: (*name).into(),
            bodies: vec![ExportBody { name: (*name).into(), body, color: None }],
            children: Vec::new(),
        });
    }
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("shelf.step");
    std::fs::write(&path, text).unwrap();
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy(), "split_to_files": true, "split_folder": out.to_string_lossy()}));
    let parts: Vec<std::path::PathBuf> = r["split_files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f.as_str())
        .map(std::path::PathBuf::from)
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| solidcraft_io::vfs::name_key(n).starts_with("\u{e9}tag\u{e8}re")))
        .collect();
    assert_eq!(parts.len(), 3, "{parts:?}; {r}");
    let keys: std::collections::HashSet<_> = parts.iter().map(|p| solidcraft_io::vfs::name_key(&p.file_name().unwrap().to_string_lossy())).collect();
    assert_eq!(keys.len(), 3, "names a case-insensitive disk takes for one file: {parts:?}");
    let mut found = Vec::new();
    for p in &parts {
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": p.to_string_lossy()}));
        let boxes = shown_boxes(&part);
        assert_eq!(boxes.len(), 1, "{}: {boxes:?}", p.display());
        found.push(boxes[0]);
    }
    found.sort_by(|a, b| a.partial_cmp(b).unwrap());
    found.dedup();
    assert_eq!(found.len(), 3, "each part keeps its own body: {found:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A file already in the folder that differs only by a non-ASCII letter's case, or by Unicode form,
/// is not replaced: with `overwrite` the new part takes `_1`; without it the split is refused.
#[test]
fn split_to_files_does_not_replace_a_file_that_differs_by_accent_case_or_form() {
    for (stale, step_name) in [("\u{c9}TAG\u{c8}RE.sc", "\u{e9}tag\u{e8}re.step"), ("cafe\u{301}.sc", "caf\u{e9}.step")] {
        let dir = temp_dir("split-accent-disk");
        let pin = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 8.0)).unwrap();
        let products = vec![ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Pin".into(),
            bodies: vec![ExportBody { name: "Pin".into(), body: &pin, color: None }],
            children: Vec::new(),
        }];
        let path = dir.join(step_name);
        std::fs::write(&path, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();
        let out = dir.join("parts");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join(stale), b"do-not-touch").unwrap();
        let split = json!({"path": path.to_string_lossy(), "split_to_files": true, "split_folder": out.to_string_lossy()});
        let mut s = Session::default();
        let err = s.execute("file.insert_step", &split).unwrap_err().to_string();
        assert!(err.contains("collides"), "{stale}: {err}");
        let mut with = split.clone();
        with["overwrite"] = json!(true);
        let r = run(&mut s, "file.insert_step", with);
        let written = std::path::Path::new(r["split_files"][0].as_str().unwrap());
        let stem = step_name.trim_end_matches(".step");
        assert_eq!(written.file_name().and_then(|n| n.to_str()), Some(format!("{stem}_1.sc").as_str()), "{stale}: {r}");
        assert_eq!(std::fs::read(out.join(stale)).unwrap(), b"do-not-touch", "{stale} must stay");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A pre-existing other-case file is not overwritten: with `overwrite` the new part takes `_1`.
#[test]
fn split_to_files_case_clash_on_disk_takes_suffix_with_overwrite() {
    let dir = temp_dir("split-case-disk");
    let pin = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 8.0)).unwrap();
    let products = vec![ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: "Pin".into(),
        bodies: vec![ExportBody { name: "Pin".into(), body: &pin, color: None }],
        children: Vec::new(),
    }];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("pin.step");
    std::fs::write(&path, text).unwrap();
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let stale = out.join("PIN.sc");
    std::fs::write(&stale, b"do-not-touch").unwrap();
    let before = std::fs::read(&stale).unwrap();
    let mut s = Session::default();
    let r = run(
        &mut s,
        "file.insert_step",
        json!({"path": path.to_string_lossy(), "split_to_files": true, "split_folder": out.to_string_lossy(), "overwrite": true}),
    );
    assert_eq!(std::fs::read(&stale).unwrap(), before, "other-case file must stay");
    let files = r["split_files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{r}");
    let written = std::path::Path::new(files[0].as_str().unwrap());
    // Single-part stem comes from the STEP file name (`pin.step` → `pin`), not the product label.
    assert_eq!(written.file_name().and_then(|s| s.to_str()), Some("pin_1.sc"), "{r}");
    assert!(written.is_file(), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without overwrite, a case-only clash with a file already in the folder is refused.
#[test]
fn split_to_files_refuses_case_clash_on_disk_without_overwrite() {
    let dir = temp_dir("split-case-refuse");
    let pin = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 8.0)).unwrap();
    let products = vec![ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: "Pin".into(),
        bodies: vec![ExportBody { name: "Pin".into(), body: &pin, color: None }],
        children: Vec::new(),
    }];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("pin.step");
    std::fs::write(&path, text).unwrap();
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("PIN.sc"), b"stale").unwrap();
    let mut s = Session::default();
    let err = s
        .execute("file.insert_step", &json!({"path": path.to_string_lossy(), "split_to_files": true, "split_folder": out.to_string_lossy()}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("letter case") || err.contains("collides") || err.contains("already exists"), "{err}");
    assert_eq!(std::fs::read(out.join("PIN.sc")).unwrap(), b"stale");
    // By listed name: on a case-insensitive disk (Windows, macOS) `Pin.sc` also opens `PIN.sc`.
    let names: Vec<_> = std::fs::read_dir(&out).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names, [std::ffi::OsString::from("PIN.sc")]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Hostile product names stay inside `split_folder`: no path escape, no device stem, unique case-folded.
#[test]
fn split_to_files_hostile_names_stay_in_the_folder() {
    let dir = temp_dir("split-hostile");
    let out = dir.join("out");
    let canary = dir.join("canary");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&canary).unwrap();

    let long = "n".repeat(300);
    // Control chars and trailing spaces are stripped by STEP before split sees them
    // (covered by `sanitize_tests`); use forms that survive the round-trip.
    let hostile = ["../../x", "a/b", "a\\b", "C:\\x", "\\\\host\\share\\x", "CON", "nul", "bellx", long.as_str(), "name.", "...", "Pin", "PIN"];
    let bodies: Vec<_> = hostile.iter().enumerate().map(|(i, _)| box_solid(Vec3::ZERO, Vec3::new(1.0 + i as f64, 1.0, 1.0)).unwrap()).collect();
    let mut products = vec![ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: "Hostile".into(),
        bodies: Vec::new(),
        children: hostile.iter().enumerate().map(|(i, _)| (i + 1, at(i as f64 * 2.0, 0.0, 0.0), format!("c{i}"))).collect(),
    }];
    for (i, name) in hostile.iter().enumerate() {
        products.push(ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: (*name).into(),
            bodies: vec![ExportBody { name: (*name).into(), body: &bodies[i], color: None }],
            children: Vec::new(),
        });
    }
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    // Names must survive STEP round-trip or the splitter never sees them.
    let imported = solidcraft_kernel::step_import(&text).unwrap();
    fn collect_names(nodes: &[solidcraft_kernel::StepNode], out: &mut std::collections::HashSet<String>) {
        for n in nodes {
            out.insert(n.name.clone());
            collect_names(&n.children, out);
        }
    }
    let mut tree_names = std::collections::HashSet::new();
    collect_names(&imported.tree, &mut tree_names);
    for name in &hostile {
        assert!(tree_names.contains(*name), "STEP dropped hostile name {name:?}; tree={tree_names:?}");
    }
    let path = dir.join("hostile.step");
    std::fs::write(&path, &text).unwrap();

    let mut s = Session::default();
    let r = run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy(), "split_to_files": true, "split_folder": out.to_string_lossy()}));
    let files: Vec<&str> = r["split_files"].as_array().unwrap().iter().filter_map(|f| f.as_str()).collect();
    assert!(!files.is_empty(), "{r}");

    let out_canon = out.canonicalize().unwrap();
    let mut names = Vec::new();
    for f in &files {
        let p = std::path::Path::new(f);
        assert!(p.is_file(), "missing {f}");
        assert_eq!(p.parent().unwrap().canonicalize().unwrap(), out_canon, "escaped folder: {f}");
        let name = p.file_name().and_then(|s| s.to_str()).expect("utf-8 name");
        assert!(name.len() <= 255, "{name}");
        assert!(!name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()), "{name}");
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        assert!(!stem.ends_with(['.', ' ']), "trailing junk: {stem}");
        assert!(!solidcraft_io::vfs::is_windows_device_name(stem), "device stem: {stem}");
        names.push(name.to_string());
    }
    // Loose: a device-like product left a clue in some stem (not collapsed to a bare `Part`).
    assert!(names.iter().any(|n| n.to_ascii_uppercase().contains("CON")), "expected a CON-derived name in {names:?}");
    assert!(names.iter().any(|n| n.to_ascii_lowercase().contains("nul")), "expected a nul-derived name in {names:?}");

    let keys: std::collections::HashSet<_> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    assert_eq!(keys.len(), names.len(), "case-folded collision in {names:?}");

    let on_disk: std::collections::HashSet<_> =
        std::fs::read_dir(&out).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let reported: std::collections::HashSet<_> = names.iter().cloned().collect();
    assert_eq!(on_disk, reported, "disk vs split_files");

    let top: std::collections::HashSet<_> =
        std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(top, std::collections::HashSet::from(["hostile.step".into(), "out".into(), "canary".into()]), "leak outside out/: {top:?}");
    assert!(std::fs::read_dir(&canary).unwrap().next().is_none(), "canary must stay empty");

    // Written files open; the assembly links resolve to the sanitized names.
    let root = std::path::Path::new(r["split_root"].as_str().unwrap());
    let mut root_s = Session::default();
    run(&mut root_s, "doc.open", json!({"path": root.to_string_lossy()}));
    assert!(!root_s.doc.links.is_empty(), "root assembly links children: {:?}", root_s.doc.links);
    let leaf = files.iter().copied().find(|f| std::path::Path::new(f) != root).expect("a leaf file");
    let mut leaf_s = Session::default();
    run(&mut leaf_s, "doc.open", json!({"path": leaf}));
    assert!(!leaf_s.model.state().bodies.is_empty(), "leaf has a body: {leaf}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A dangling symlink at the planned target is refused (with and without overwrite); nothing leaks.
#[cfg(unix)]
#[test]
fn split_to_files_refuses_a_dangling_symlink_target() {
    use std::os::unix::fs::symlink;

    let dir = temp_dir("split-symlink");
    let out = dir.join("out");
    let outside = dir.join("outside");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let link = out.join("Gear.sc");
    symlink(outside.join("leak.sc"), &link).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());

    let gear = box_solid(Vec3::ZERO, Vec3::new(5.0, 5.0, 5.0)).unwrap();
    let products = vec![ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: "Gear".into(),
        bodies: vec![ExportBody { name: "Gear".into(), body: &gear, color: None }],
        children: Vec::new(),
    }];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    // File stem `Gear` so the planned path is exactly the dangling link.
    let path = dir.join("Gear.step");
    std::fs::write(&path, text).unwrap();

    let mut s = Session::default();
    for overwrite in [false, true] {
        let err = s
            .execute(
                "file.insert_step",
                &json!({
                    "path": path.to_string_lossy(),
                    "split_to_files": true,
                    "split_folder": out.to_string_lossy(),
                    "overwrite": overwrite,
                }),
            )
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("symlink") || err.contains("not a regular file") || err.contains("link") || err.contains("directory or device"),
            "overwrite={overwrite}: {err}"
        );
        assert!(!outside.join("leak.sc").exists(), "overwrite={overwrite}: wrote through the link");
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "overwrite={overwrite}: link replaced");
        let extras: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "Gear.sc")
            .collect();
        assert!(extras.is_empty(), "overwrite={overwrite}: unexpected files {extras:?}");
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none(), "overwrite={overwrite}: outside not empty");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A STEP file of one part, `Block`: a 10 mm cube with the body `Block`.
fn block_file(dir: &std::path::Path) -> String {
    let block = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let products = vec![ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: "Block".into(),
        bodies: vec![ExportBody { name: "Block".into(), body: &block, color: None }],
        children: Vec::new(),
    }];
    let path = dir.join("block.step").to_string_lossy().to_string();
    std::fs::write(&path, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();
    path
}

/// Deleting an Import moved into another component deletes the Import and its bodies only
/// (#29633). The Import records the component it made, so the component it was moved into stays
/// with its own features and every placement, placed once or twice, also after a save.
#[test]
fn deleting_an_import_moved_into_another_component_keeps_that_component() {
    let dir = temp_dir("moved-import");
    let path = block_file(&dir);
    for placements in [1, 2] {
        // The issue's steps: a component A with a plane, a STEP file inserted and its Import
        // moved into A, the file's emptied component deleted.
        let mut s = Session::default();
        let a = run(&mut s, "component.create", json!({"name": "A"}))["component"].as_u64().unwrap();
        let plane = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Shelf"}))["feature"].as_u64().unwrap();
        let inserted = run(&mut s, "file.insert_step", json!({"path": path, "link": false}));
        let (made, import) = (inserted["component"].as_u64().unwrap(), inserted["feature"].as_u64().unwrap());
        run(&mut s, "component.move_features", json!({"features": [import], "component": a}));
        run(&mut s, "component.delete", json!({"component": made}));
        if placements == 2 {
            run(&mut s, "occurrence.copy", json!({"component": a, "translate": [30, 0, 0]}));
        }
        assert_eq!(s.model.state().bodies.len(), 1, "{placements}: the Import builds its body in A");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for (mut s, when) in [(s, "as made"), (reopened, "reopened")] {
            let placed = s.doc.occurrences.iter().filter(|o| o.component == a).cloned().collect::<Vec<_>>();
            assert_eq!(placed.len(), placements, "{placements} {when}");
            let reply = run(&mut s, "timeline.delete", json!({"feature": import}));
            assert_eq!(reply["deleted"], json!([import]), "{placements} {when}: {reply}");
            assert_eq!(s.doc.components.iter().map(|c| c.id).collect::<Vec<_>>(), [a], "{placements} {when}");
            assert_eq!(s.doc.occurrences.iter().filter(|o| o.component == a).cloned().collect::<Vec<_>>(), placed, "{placements} {when}");
            assert!(s.doc.feature(plane).is_some_and(|f| f.component == a), "{placements} {when}: the plane stays in A");
            assert!(s.doc.feature(import).is_none() && s.model.state().bodies.is_empty(), "{placements} {when}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design saved before an Import recorded the component it made marks the Import `inserted`.
/// It opens with the Import recording the component it is in, and deleting the Import still
/// takes that component, its placement and its body, as #4113 set.
#[test]
fn an_older_insert_mark_records_the_component_it_is_in_and_still_deletes_it() {
    let dir = temp_dir("older-insert-mark");
    let path = block_file(&dir);
    let mut s = Session::default();
    let kept = run(&mut s, "component.create", json!({"name": "Kept", "activate": false}))["component"].as_u64().unwrap();
    let kept_placement = s.doc.occurrence_of(kept).unwrap().clone();
    let inserted = run(&mut s, "file.insert_step", json!({"path": path, "link": false}));
    let (made, import) = (inserted["component"].as_u64().unwrap(), inserted["feature"].as_u64().unwrap());
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    saved["format"] = json!("solidcraft/85");
    saved.as_object_mut().unwrap().remove("format_pending");
    let feature = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == json!(import)).unwrap().as_object_mut().unwrap();
    assert_eq!(feature.remove("made_component"), Some(json!(made)));
    feature.insert("inserted".into(), json!(true));

    let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert_eq!(old.doc.feature(import).unwrap().made_component, Some(made));
    assert_eq!(old.model.state().bodies.len(), 1);
    run(&mut old, "timeline.delete", json!({"feature": import}));
    assert_eq!(old.doc.components.iter().map(|c| c.id).collect::<Vec<_>>(), [kept]);
    assert_eq!(old.doc.occurrences, [kept_placement]);
    assert!(old.model.state().bodies.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn step_metadata_roundtrip_split_parts_and_assemblies() {
    let dir = temp_dir("step-metadata-roundtrip");
    let body = box_solid(Vec3::ZERO, Vec3::new(20.0, 10.0, 5.0)).unwrap();
    let names = ["TOP", "A", "S1", "P", "Q"];
    let children = [vec![1, 2], vec![3, 4], vec![3], vec![], vec![]];
    let products: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, name)| ExportProduct {
            name: (*name).into(),
            part_number: format!("PN-{name}-001"),
            revision: "B".into(),
            bodies: if i >= 3 { vec![ExportBody { name: (*name).into(), body: &body, color: None }] } else { vec![] },
            children: children[i].iter().map(|c| (*c, at(0.0, 0.0, 0.0), names[*c].into())).collect(),
        })
        .collect();
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let path = dir.join("roundtrip.step");
    std::fs::write(&path, text).unwrap();
    let out = dir.join("parts");
    std::fs::create_dir_all(&out).unwrap();
    let mut s = Session::default();
    let result = run(&mut s, "doc.open", json!({"path": path.to_string_lossy(), "split_to_files": true, "split_folder": out.to_string_lossy()}));
    let mut found = std::collections::BTreeSet::new();
    for file in result["split_files"].as_array().unwrap() {
        let mut part = Session::default();
        run(&mut part, "doc.open", json!({"path": file.as_str().unwrap()}));
        let pn = part.doc.metadata.part_number().unwrap().to_string();
        assert_eq!(part.doc.metadata.revision(), Some("B"));
        found.insert(pn);
    }
    for name in names {
        assert!(found.contains(&format!("PN-{name}-001")), "{found:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// #31156: a STEP assembly holds the captured places, so a move not captured yet is said.
#[test]
fn step_export_says_a_move_not_captured_yet() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "PartA"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    let id = s.doc.occurrences[0].id;
    let mut moved = s.doc.occurrences[0].transform;
    moved[0][3] += 50.0;
    s.pending_moves.insert(id, moved);
    let path = dir.path().join("moved.step");
    let out = run(&mut s, "file.export", json!({"path": path.to_string_lossy()}));
    assert!(out["warnings"].to_string().contains("capture_position"), "{out}");
}

/// #31156: a STEP export of chosen bodies (the Browser's Export… of a component or a selection)
/// keeps the components they are placed in, by name, with a link per placement, as the whole
/// design's export does. Only the components that hold a chosen body are written.
#[test]
fn step_export_of_chosen_bodies_keeps_their_components() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "PartA"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "PartB"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let bodies: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(bodies.len(), 2, "{bodies:?}");
    let occurrence = |part: &str| {
        let id = s.doc.components.iter().find(|c| c.name == part).unwrap().id;
        s.doc.occurrences.iter().find(|o| o.component == id).unwrap().name.clone()
    };
    let (a, b) = (occurrence("PartA"), occurrence("PartB"));
    let export = |s: &mut Session, file: &str, chosen: &[String]| {
        let path = dir.path().join(file);
        run(s, "file.export", json!({"path": path.to_string_lossy(), "bodies": chosen}));
        std::fs::read_to_string(&path).unwrap()
    };

    let both = export(&mut s, "both.step", &bodies);
    for (part, placed) in [("PartA", &a), ("PartB", &b)] {
        assert!(both.contains(&format!("PRODUCT('','{part}'")), "{part}: {both}");
        assert!(both.contains(&format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('{placed}','{placed}',")), "{placed}: {both}");
    }
    assert_eq!(both.matches("MANIFOLD_SOLID_BREP").count(), 2, "{both}");

    // One body: its component alone, still by name and placed by a link.
    let one = export(&mut s, "one.step", &bodies[..1]);
    let parts = ["PartA", "PartB"].iter().filter(|part| one.contains(&format!("PRODUCT('','{part}'"))).count();
    assert_eq!(parts, 1, "{one}");
    assert_eq!(one.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), 1, "{one}");
    assert_eq!(one.matches("MANIFOLD_SOLID_BREP").count(), 1, "{one}");
}

/// #31156 (bherbruck on #33886): a STEP export of chosen bodies puts each one where the design
/// shows it. The file is inserted into a new design and its bodies' boxes compared:
/// - the issue's PartA at the origin and PartB at x = 40;
/// - a component `Holder` of two 4 mm cubes (at x = 0 and x = 10, y = 50) placed twice, the
///   second placement 30 along x: its body chosen there alone comes back at x = 30, once;
/// - one cube chosen in each placement (the first at x = 0, the other at 10 + 30 = 40), so the
///   two placements are written as two products, each with its own cube.
#[test]
fn step_export_of_chosen_bodies_puts_each_where_the_design_shows_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "PartA"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "PartB"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Holder"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [0, 50, 0]}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [10, 50, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Holder", "translate": [30, 0, 0]}));
    // A shown body by where it is: the least corner of its box, in mm.
    let named = |s: &Session, corner: [i64; 3]| {
        let world = s.world_state().unwrap();
        let found: Vec<String> = world
            .bodies
            .iter()
            .filter(|b| key(solidcraft_kernel::measure(&b.body).unwrap().bbox)[..3] == corner.map(|c| c * 1000))
            .map(|b| b.name.clone())
            .collect();
        assert_eq!(found.len(), 1, "{corner:?}: {found:?}");
        found[0].clone()
    };
    let round_trip = |s: &mut Session, file: &str, corners: &[[i64; 3]]| {
        let chosen: Vec<String> = corners.iter().map(|c| named(s, *c)).collect();
        let path = dir.path().join(file);
        run(s, "file.export", json!({"path": path.to_string_lossy(), "bodies": chosen}));
        let mut back = Session::default();
        run(&mut back, "file.insert_step", json!({"path": path.to_string_lossy()}));
        (shown_boxes(&back), std::fs::read_to_string(&path).unwrap())
    };
    let mm = |b: [i64; 6]| b.map(|v| v * 1000);

    let (boxes, _) = round_trip(&mut s, "parts.step", &[[0, 0, 0], [40, 0, 0]]);
    assert_eq!(boxes, [mm([0, 0, 0, 20, 20, 10]), mm([40, 0, 0, 50, 10, 10])]);

    let (boxes, file) = round_trip(&mut s, "second.step", &[[30, 50, 0]]);
    assert_eq!(boxes, [mm([30, 50, 0, 34, 54, 4])]);
    assert_eq!(file.matches("PRODUCT('','Holder'").count(), 1, "{file}");

    let (boxes, file) = round_trip(&mut s, "each.step", &[[0, 50, 0], [40, 50, 0]]);
    assert_eq!(boxes, [mm([0, 50, 0, 4, 54, 4]), mm([40, 50, 0, 44, 54, 4])]);
    assert_eq!(file.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count(), 2, "{file}");
    assert_eq!(file.matches("MANIFOLD_SOLID_BREP").count(), 2, "{file}");
}

/// #31153 with #31156 (bherbruck on #33886): `instance_suffix: false` applies to a STEP export of
/// chosen bodies as it does to the whole design's. `Pin` is placed twice and both bodies chosen:
/// two links named `Pin`, and by default `Pin:1` and `Pin:2`. A component whose own name ends in
/// `:1` keeps it and loses only its index.
#[test]
fn step_export_of_chosen_bodies_can_omit_the_instance_suffix() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 10, "base": [5, 5, 5]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Pin", "translate": [20, 0, 0]}));
    run(&mut s, "component.create", json!({"name": "Ratio 2:1"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let chosen: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(chosen.len(), 3, "{chosen:?}");
    let links = |text: &str, name: &str| text.matches(&format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('{name}','{name}',")).count();
    for command in ["file.export", "file.export_step"] {
        let path = dir.path().join("chosen.step");
        run(&mut s, command, json!({"path": path, "bodies": chosen}));
        let kept = std::fs::read_to_string(&path).unwrap();
        assert_eq!(["Pin:1", "Pin:2", "Ratio 2:1:1"].map(|name| links(&kept, name)), [1, 1, 1], "{command}: {kept}");

        run(&mut s, command, json!({"path": path, "bodies": chosen, "instance_suffix": false}));
        let clean = std::fs::read_to_string(&path).unwrap();
        assert_eq!(["Pin", "Ratio 2:1"].map(|name| links(&clean, name)), [2, 1], "{command}: {clean}");
        assert!(!clean.contains("Pin:1") && !clean.contains("Pin:2") && !clean.contains("Ratio 2:1:1"), "{command}: {clean}");
    }
}

/// #31156 (CodeRabbit on #33886): a mesh chosen in a STEP export of chosen bodies is left out
/// with a note by the name it has where it is placed, one for each placement chosen. A component
/// `Holder` holds a mesh and is placed twice; with a box of another component chosen beside both
/// placements of the mesh, the reply names each placement's mesh, not the mesh's own name once.
/// With a sketch's curves to write (#40200) a mesh chosen alone is noted the same way, and the
/// curves are in its component at that placement.
#[test]
fn step_export_of_chosen_bodies_notes_each_placed_mesh_by_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let stl = dir.path().join("Scan.stl");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Scan"}));
    run(&mut s, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Holder"}));
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Holder", "translate": [30, 0, 0]}));
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 2, "corner": [0, 40, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let world = s.world_state().unwrap();
    let names: Vec<String> = world.bodies.iter().map(|b| b.name.clone()).collect();
    let meshes: Vec<String> = world.bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect();
    assert_eq!(meshes.len(), 2, "{names:?}");
    assert_ne!(meshes[0], meshes[1], "{names:?}");
    let path = dir.path().join("chosen.step");
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "bodies": names}));
    let text = reply.to_string();
    for mesh in &meshes {
        assert!(text.contains(&format!("{mesh}: skipped")), "{mesh}: {text}");
    }
    let written = std::fs::read_to_string(&path).unwrap();
    assert_eq!(written.matches("MANIFOLD_SOLID_BREP").count(), 1, "{written}");

    // The mesh is in a component of its own, `Scan`, in `Holder`.
    let copy = meshes.iter().find(|name| name.contains("Holder:2")).unwrap();
    run(&mut s, "component.activate", json!({"component": "Scan"}));
    run(&mut s, "sketch.create3d", json!({"name": "Rim line"}));
    run(&mut s, "sketch.line3d", json!({"points": [[1, 2, 3], [11, 22, 23]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let reply = run(&mut s, "file.export", json!({"path": path.to_string_lossy(), "bodies": [copy], "sketch_curves": true}));
    let warnings: Vec<&str> = reply["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(matches!(warnings[..], [note] if note.starts_with(&format!("{copy}: skipped"))), "{warnings:?}");
    let written = std::fs::read_to_string(&path).unwrap();
    let count = |entity: &str| written.matches(entity).count();
    let link = |name: &str| count(&format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('{name}"));
    assert_eq!([link("Holder:2"), link("Scan:1"), link("")], [1, 1, 2], "{written}");
    assert_eq!([count("GEOMETRIC_CURVE_SET('Rim line'"), count("MANIFOLD_SOLID_BREP")], [1, 0], "{written}");
}

/// #32276: a fresh insert of a 12,000-body STEP assembly imports all 12,000 placements with no
/// warning, while a design saved under the earlier 10,000-body cap keeps a feature warning on open
/// and re-save saying the import was cut at insert and to insert it again to bring the rest.
#[test]
fn old_design_cut_at_ten_thousand_step_bodies_keeps_cut_warning_on_open_and_resave() {
    use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};

    let dir = tempfile::tempdir().unwrap();
    let cube = box_solid(Vec3::ZERO, Vec3::new(5.0, 5.0, 5.0)).unwrap();
    let mut children = Vec::with_capacity(12_000);
    for k in 0..12_000usize {
        let (x, y) = ((k % 120) as f64 * 10.0, (k / 120) as f64 * 10.0);
        let m = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, 0.0, 1.0]];
        children.push((1, m, format!("P:{k}")));
    }
    let products = vec![
        ExportProduct { part_number: String::new(), revision: String::new(), name: "Assembly".into(), bodies: Vec::new(), children },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Block".into(),
            bodies: vec![ExportBody { name: "Block".into(), body: &cube, color: None }],
            children: Vec::new(),
        },
    ];
    let step_path = dir.path().join("twelve-thousand.step");
    std::fs::write(&step_path, step_export_products(&products, 0, &StepHeader::default()).unwrap()).unwrap();

    // Fresh insert under the raised cap: all 12,000 placed bodies, no warning.
    let mut fresh = Session::default();
    let inserted = run(&mut fresh, "file.insert_step", json!({"path": step_path.to_string_lossy()}));
    let feat_id = inserted["feature"].as_u64().unwrap();
    assert_eq!(fresh.world_state().unwrap().bodies.len(), 12_000);
    assert_eq!(fresh.model.result(feat_id).and_then(|r| r.warning.as_deref()), None);

    // Simulate a 0.64.0 design saved when the STEP reader stopped at 10,000 bodies: only the top
    // occurrence + the first 10,000 part occurrences were created, the feature stored 10,000 body
    // slots, and the remaining assembly tree children had empty bodies/items.
    let mut old_doc = (*fresh.doc).clone();
    old_doc.occurrences.truncate(10_001);
    let f = old_doc.feature_mut(feat_id).unwrap();
    f.body_names.truncate(10_000);
    if let solidcraft_doc::FeatureKind::Import { components, skip, .. } = &mut f.kind {
        if let Some(root) = components.first_mut() {
            for child in root.children.iter_mut().skip(10_000) {
                child.bodies.clear();
                child.items.clear();
            }
        }
        skip.retain(|&idx| idx < 10_000);
    }
    let old_path = dir.path().join("cut-at-10000.sc");
    std::fs::write(&old_path, solidcraft_io::write_design(&old_doc).unwrap()).unwrap();

    // Opening the 0.64.0 design re-reads the STEP text (12,000 bodies) while placements stay at
    // 10,000; the feature must carry an explicit warning instead of looking silently complete.
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": old_path.to_string_lossy()}));
    assert_eq!(reopened.world_state().unwrap().bodies.len(), 10_000);
    let warn = reopened.model.result(feat_id).and_then(|r| r.warning.clone()).expect("cut warning must remain on open");
    assert!(warn.contains("cut at 10000 bodies") && warn.contains("insert it again"), "{warn}");

    // Re-saving and reopening must keep the warning intact as well.
    let resaved_path = dir.path().join("resaved.sc");
    run(&mut reopened, "file.save_as", json!({"path": resaved_path.to_string_lossy()}));
    let mut reopened_again = Session::default();
    run(&mut reopened_again, "doc.open", json!({"path": resaved_path.to_string_lossy()}));
    assert_eq!(reopened_again.world_state().unwrap().bodies.len(), 10_000);
    let warn2 = reopened_again.model.result(feat_id).and_then(|r| r.warning.clone()).expect("cut warning must survive re-save");
    assert!(warn2.contains("cut at 10000 bodies") && warn2.contains("insert it again"), "{warn2}");
}

/// #35269 with #31156: a closed surface body chosen for a STEP export stays a surface when the
/// design has components, as it does in the whole design's file. `Ring` holds a closed profile
/// turned all the way round, which encloses a volume but is not a solid.
#[test]
fn step_export_of_a_chosen_closed_surface_body_stays_a_surface() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Ring"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, -10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"sketch": "S", "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "body_name": "R"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let bodies: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    for (file, params) in [("whole.step", json!({})), ("chosen.step", json!({"bodies": bodies}))] {
        let path = dir.path().join(file);
        let mut params = params;
        params["path"] = json!(path.to_string_lossy());
        run(&mut s, "file.export_step", params);
        let text = std::fs::read_to_string(&path).unwrap();
        let kinds = ["MANIFOLD_SOLID_BREP(", "SHELL_BASED_SURFACE_MODEL("].map(|kind| text.matches(kind).count());
        assert_eq!(kinds, [0, 1], "{file}: solids and surface models");
        let mut back = Session::default();
        run(&mut back, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let world = back.world_state().unwrap();
        assert_eq!(world.bodies.iter().map(|b| b.is_surface()).collect::<Vec<_>>(), [true], "{file}: read back");
    }
}

fn gzipped(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    out.write_all(bytes).unwrap();
    out.finish().unwrap()
}

fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
    solidcraft_io::safe_zip::write(files).unwrap()
}

/// `text` packed in each way a file may hold it, under names that fit its contents and names that
/// do not. Each is `part` without its endings.
fn packed_files(dir: &std::path::Path, text: &[u8]) -> Vec<String> {
    let zip = zipped(&[("part.step", text)]);
    let files = [
        ("part.stpZ", zip.clone()),
        ("part.STPZ", gzipped(text)),
        ("part.stepZ", zipped(&[("notes/", b""), ("notes/readme.txt", b"about the part"), ("part.p21", text)])),
        ("part.step.gz", gzipped(text)),
        ("part.stp.gz", zip.clone()),
        ("part.stp", zip),
        ("part.stpz", text.to_vec()),
    ];
    let write = |(at, (name, bytes)): (usize, (&str, Vec<u8>))| {
        // Two of the names are one on a disk that ignores case.
        let folder = dir.join(at.to_string());
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name), bytes).unwrap();
        folder.join(name).to_string_lossy().to_string()
    };
    files.into_iter().enumerate().map(write).collect()
}

/// What an import made: the design without its own identity, and each body's volume and colour.
fn made(s: &Session) -> (Value, Vec<(String, i64, Value)>) {
    let mut doc = serde_json::to_value(&*s.doc).unwrap();
    for own in ["id", "links"] {
        doc.as_object_mut().unwrap().remove(own);
    }
    // An import keeps the name its file has unpacked: `part.stp` for `part.stpZ`.
    for file in doc["features"].as_array_mut().unwrap().iter_mut().filter_map(|f| f.get_mut("file")) {
        let name = file.as_str().unwrap().to_ascii_lowercase();
        assert!(["part.step", "part.stp"].contains(&name.as_str()), "{name}");
        *file = json!("part");
    }
    let world = s.world_state().unwrap();
    let bodies = world.bodies.iter().map(|b| {
        let volume = solidcraft_kernel::measure(&b.body).unwrap().volume;
        (b.name.clone(), (volume * 1e6).round() as i64, json!(s.doc.body_color(b)))
    });
    (doc, bodies.collect())
}

/// A packed STEP file comes in as the file inside it does, opened or inserted, by either reader:
/// the same bodies, volumes, names, colours, part numbers and assembly. Its ending does not have to
/// say how it is packed. It is a copy, with no link, and the design is a new one that has no file:
/// saving it never writes the packed file.
#[test]
fn a_packed_step_file_imports_as_the_file_inside_it() {
    let dir = temp_dir("packed");
    let plate = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 5.0)).unwrap();
    let pin = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 10.0)).unwrap();
    let part = |name: &str, number: &str, body, color| ExportProduct {
        part_number: number.into(),
        revision: "B".into(),
        name: name.into(),
        bodies: vec![ExportBody { name: name.into(), body, color: Some(color) }],
        children: Vec::new(),
    };
    let products = [
        ExportProduct {
            part_number: "A-1".into(),
            revision: "A".into(),
            name: "Rig".into(),
            bodies: Vec::new(),
            children: vec![(1, at(0.0, 0.0, 0.0), "Plate-1".into()), (2, at(4.0, 4.0, 5.0), "Pin-1".into()), (2, at(24.0, 4.0, 5.0), "Pin-2".into())],
        },
        part("Plate", "P-17", &plate, [0.8, 0.1, 0.1]),
        part("Größe 4", "P-18", &pin, [0.1, 0.2, 0.9]),
    ];
    let text = step_export_products(&products, 0, &StepHeader::default()).unwrap();
    let plain = dir.join("part.step").to_string_lossy().to_string();
    std::fs::write(&plain, &text).unwrap();
    let import = |command: &str, path: &str, reader: &str| {
        let mut s = Session::default();
        let reply = run(&mut s, command, json!({"path": path, "reader": reader}));
        assert_eq!(reply["component_name"], "part", "{path}: {reply}");
        (s, reply)
    };
    for command in ["doc.open", "file.insert_step"] {
        for reader in ["solidcraft", "cadmpeg"] {
            let (s, reply) = import(command, &plain, reader);
            let (doc, bodies) = made(&s);
            assert_eq!(bodies.len(), 3, "{command} {reader}: {bodies:?}");
            assert_eq!(bodies.iter().map(|b| b.1).sum::<i64>(), 3_080_000_000, "{command} {reader}: {bodies:?}");
            for path in packed_files(&dir, text.as_bytes()) {
                let before = std::fs::read(&path).unwrap();
                let (mut packed, packed_reply) = import(command, &path, reader);
                let (packed_doc, packed_bodies) = made(&packed);
                assert_eq!(packed_bodies, bodies, "{command} {reader} {path}");
                assert_eq!(packed_doc, doc, "{command} {reader} {path}");
                assert_eq!(packed_reply["bodies"], reply["bodies"], "{command} {reader} {path}");
                assert!(packed.doc.links.is_empty(), "{path}: a copy, not a link");
                assert!(packed.path.is_none(), "{path}: the design has no file of its own");
                assert!(packed.execute("file.save", &json!({})).is_err(), "{path}");
                assert!(packed.execute("file.save_as", &json!({"path": path})).is_err(), "{path}");
                run(&mut packed, "file.save_as", json!({"path": dir.join("saved.sc").to_string_lossy()}));
                assert_eq!(std::fs::read(&path).unwrap(), before, "{path}: the packed file stays as it was");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The PMI of a packed file comes in as it does from the file inside it.
#[test]
fn a_packed_step_file_brings_its_pmi() {
    let dir = temp_dir("packed-pmi");
    let text = include_bytes!("../../../../docs/formats/samples/pmi-block.step");
    let plain = dir.join("part.step").to_string_lossy().to_string();
    std::fs::write(&plain, text).unwrap();
    for command in ["doc.open", "file.insert_step"] {
        let import = |path: &str| {
            let mut s = Session::default();
            let reply = run(&mut s, command, json!({"path": path, "pmi": true}));
            (made(&s), reply["pmi"].clone())
        };
        let expected = import(&plain);
        assert_eq!((expected.1["datums"].as_u64(), expected.1["tolerances"].as_u64()), (Some(2), Some(3)), "{}", expected.1);
        for path in packed_files(&dir, text) {
            assert!(import(&path) == expected, "{command} {path}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A packed file that is not one whole STEP file is refused with the reason, opened or inserted,
/// and the open design stays as it is. So is a kind of STEP package SolidCraft does not read.
#[test]
fn a_packed_file_without_one_whole_step_file_is_refused() {
    let dir = temp_dir("packed-refused");
    let text = std::fs::read(part_file(&dir, "box")).unwrap();
    let mut locked = zipped(&[("part.stp", &text)]);
    let directory = locked.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
    for flags in [6, directory + 8] {
        locked[flags] |= 1;
    }
    let short = gzipped(&text);
    for (name, bytes, reason) in [
        ("two.stpZ", zipped(&[("left.stp", &text), ("right.step", &text)]), "2 STEP files (left.stp, right.step)"),
        ("empty.stpZ", zipped(&[]), "the archive is empty"),
        ("other.stpZ", zipped(&[("part.stpx", b"<xml/>")]), "no STEP file (.step or .stp), only part.stpx"),
        ("up.stpZ", zipped(&[("../part.stp", &text)]), "unsafe entry `../part.stp`"),
        ("locked.stpZ", locked, "encrypted (`part.stp` needs a password)"),
        ("short.step.gz", short[..short.len() / 2].to_vec(), "damaged or cut short"),
        ("package.stpA", zipped(&[("part.stp", &text)]), ".stpA archive holds several STEP files"),
        ("part.stpx", b"<xml/>".to_vec(), "holds STEP data as XML"),
    ] {
        let path = dir.join(name).to_string_lossy().to_string();
        std::fs::write(&path, bytes).unwrap();
        for command in ["doc.open", "file.insert_step"] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
            let before = s.doc.clone();
            let said = s.execute(command, &json!({"path": path})).unwrap_err().to_string();
            assert!(said.contains(reason) && said.contains(name), "{command} {name}: {said}");
            assert_eq!(s.doc, before, "{command} {name}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
