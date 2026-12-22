//! Save as Part File on a component whose placements were moved into it one at a time.

use std::path::PathBuf;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-save-part-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // macOS's temporary folder is under /var, a link to /private/var, and a design opened from
    // it names its links by their real path; the folder's own real path keeps the two alike.
    if cfg!(target_os = "macos") { dir.canonicalize().unwrap_or(dir) } else { dir }
}

/// Where the bodies are, whatever they are called: volumes to the mm³ and centres to 0.01 mm.
fn shapes(s: &Session) -> Vec<[i64; 4]> {
    let mut out: Vec<[i64; 4]> = s
        .world_state()
        .unwrap()
        .bodies
        .iter()
        .map(|b| {
            let m = solidcraft_kernel::measure(&b.body).unwrap();
            let c = [m.centroid.x, m.centroid.y, m.centroid.z].map(|v| (v * 100.0).round() as i64);
            [m.volume.round() as i64, c[0], c[1], c[2]]
        })
        .collect();
    out.sort_unstable();
    out
}

/// A screw placed three times at the root, two of its placements moved into a new component one
/// at a time: while the third is at the root, the screw is placed inside and elsewhere, and the
/// component is refused. Once the third is deleted, the screw is placed only inside, though it is
/// still defined at the root, and it goes with the component.
#[test]
fn a_part_placed_only_inside_once_its_other_placement_is_deleted_goes_along() {
    let dir = folder("placed-only-inside");
    let mut s = Session::default();
    let screw = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 16}));
    let (screw, first, screw_name) =
        (screw["component"].as_u64().unwrap(), screw["occurrence"].as_u64().unwrap(), screw["name"].as_str().unwrap().to_string());
    let mut copy = |x: i64| run(&mut s, "occurrence.copy", json!({"component": screw, "translate": [x, 0, 0]}))["occurrence"].as_u64().unwrap();
    let (second, third) = (copy(20), copy(40));
    let holder = run(&mut s, "component.create", json!({"name": "Holder", "parent": 0}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 2, "corner": [-5, -5, -30], "body_name": "Base"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    for o in [first, second] {
        run(&mut s, "occurrence.reparent", json!({"occurrence": o, "parent": holder}));
    }
    assert_eq!(s.doc.components.iter().find(|c| c.id == screw).map(|c| c.parent), Some(0), "the screw is still defined at the root");
    run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
    let file = dir.join("Holder.scprt");

    // Still placed at the root too: refused, and nothing changes
    let before = serde_json::to_value(&*s.doc).unwrap();
    let err = s.execute("component.save_part", &json!({"component": holder, "path": file})).unwrap_err().to_string();
    assert!(err.contains(&format!("{screw_name} is placed inside Holder and elsewhere")), "{err}");
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
    assert!(!file.exists());

    run(&mut s, "selection.delete", json!({"occurrences": [third]}));
    let world = shapes(&s);
    run(&mut s, "component.save_part", json!({"component": holder, "path": file}));
    assert_eq!(shapes(&s), world, "the design looks as it did");
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    assert!(s.doc.links.contains_key(&holder));
    assert!(!s.doc.components.iter().any(|c| c.id == screw), "the screw went with Holder");

    let mut part = Session::default();
    run(&mut part, "doc.open", json!({"path": file}));
    assert!(part.model.results.iter().all(|r| r.error.is_none()));
    let inner = part.doc.components.iter().find(|c| c.name == screw_name).unwrap();
    assert_eq!(inner.parent, 0);
    assert!(part.doc.parts.contains_key(&inner.id), "still a standard part");
    assert_eq!(part.doc.occurrences.iter().filter(|o| o.component == inner.id).count(), 2);
    assert_eq!(part.world_state().unwrap().bodies.len(), world.len());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A subassembly made at the root that holds a flexible occurrence of a linked design and is
/// placed only inside `Holder` is adopted into `Holder`'s extracted subtree, so
/// `component.save_part` must refuse it with the flexible-occurrence error and leave the document
/// unchanged.
#[test]
fn a_root_subassembly_with_a_flexible_occurrence_placed_only_inside_is_refused() {
    let dir = folder("adopted-flexible");
    let linked_path = dir.join("hinge.sc");
    {
        let mut linked = Session::default();
        run(&mut linked, "component.create", json!({"name": "Base", "grounded": true}));
        run(&mut linked, "solid.box", json!({"length": 30, "width": 16, "height": 5, "body_name": "BaseBody"}));
        run(&mut linked, "component.create", json!({"name": "Arm", "grounded": false}));
        run(&mut linked, "solid.box", json!({"length": 20, "width": 4, "height": 4, "corner": [0, 6, 5], "body_name": "ArmBody"}));
        run(
            &mut linked,
            "joint.create",
            json!({
                "type": "revolute",
                "name": "Hinge",
                "limits": [[-90, 90]],
                "a": {"occurrence": "Base", "point": [0, 8, 7], "z": [0, 0, 1]},
                "b": {"occurrence": "Arm", "point": [0, 8, 7], "z": [0, 0, 1]},
            }),
        );
        run(&mut linked, "file.save", json!({"path": linked_path}));
    }

    let mut s = Session::default();
    let sub = run(&mut s, "component.create", json!({"name": "Sub", "parent": 0}));
    let (sub_comp, sub_occ) = (sub["component"].as_u64().unwrap(), sub["occurrence"].as_u64().unwrap());
    let sub_copy = run(&mut s, "occurrence.copy", json!({"component": sub_comp, "translate": [40, 0, 0]}))["occurrence"].as_u64().unwrap();
    let holder = run(&mut s, "component.create", json!({"name": "Holder", "parent": 0}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 2, "corner": [-5, -5, -30], "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.reparent", json!({"occurrence": sub_occ, "parent": holder}));
    run(&mut s, "selection.delete", json!({"occurrences": [sub_copy]}));
    assert_eq!(s.doc.components.iter().find(|c| c.id == sub_comp).map(|c| c.parent), Some(0), "Sub stays defined at the root");
    assert!(!s.doc.component_within(sub_comp, holder));

    let inserted = run(&mut s, "component.insert_design", json!({"path": linked_path, "name": "Mechanism", "parent": sub_comp, "flexible": true}));
    let linked_comp = inserted["component"].as_u64().unwrap();
    let linked_occ = inserted["occurrence"].as_u64().unwrap();
    let linked_occ_name = s.doc.occurrences.iter().find(|o| o.id == linked_occ).unwrap().name.clone();
    assert!(
        s.doc.links.get(&linked_comp).and_then(|l| l.tree.as_ref()).is_some_and(|t| t.flexible.contains_key(&linked_occ)),
        "inserted occurrence must be flexible"
    );

    run(&mut s, "file.save", json!({"path": dir.join("asm.sc")}));
    let file = dir.join("Holder.scprt");
    let before = serde_json::to_value(&*s.doc).unwrap();
    let err = s.execute("component.save_part", &json!({"component": holder, "path": file})).unwrap_err().to_string();
    let expected = format!(
        "{linked_occ_name} is a flexible occurrence of a linked subassembly: make it rigid (component.link_mode) first, since its joints and its pose stay in this design"
    );
    assert!(err.contains(&expected), "{err}");
    assert_eq!(serde_json::to_value(&*s.doc).unwrap(), before);
    assert!(!file.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The files told beforehand are the ones Split into Part Files writes: a second component of one
/// name, and one whose name is that of a file the design links, get a number.
#[test]
fn the_part_files_told_beforehand_are_the_ones_split_all_writes() {
    let dir = folder("told-beforehand");
    let mut rib = Session::default();
    run(&mut rib, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    run(&mut rib, "file.save", json!({"path": dir.join("Rib.scprt")}));
    let mut s = Session::default();
    for (name, x) in [("Plate", 0), ("plate", 20), ("Rib", 40)] {
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    assert!(super::unnamed_part_files(&s, "component.split_all", &json!({})).is_empty(), "a design with no file has no folder");
    run(&mut s, "file.save", json!({"path": dir.join("rig.sc")}));
    run(&mut s, "component.insert_design", json!({"path": dir.join("Rib.scprt")}));
    let told = super::unnamed_part_files(&s, "component.split_all", &json!({"overwrite": true}));
    assert_eq!(told, ["Plate.scprt", "plate (2).scprt", "Rib (2).scprt"].map(|name| dir.join(name)));
    let one = super::unnamed_part_files(&s, "component.save_part", &json!({"component": "Plate"}));
    assert_eq!(one, [dir.join("Plate.scprt")]);
    assert!(super::unnamed_part_files(&s, "component.save_part", &json!({"component": "Plate", "path": "x.scprt"})).is_empty());

    let out = run(&mut s, "component.split_all", json!({"overwrite": true}));
    let written: Vec<PathBuf> = out["parts"].as_array().unwrap().iter().map(|p| PathBuf::from(p["path"].as_str().unwrap())).collect();
    assert_eq!(written, told, "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}
