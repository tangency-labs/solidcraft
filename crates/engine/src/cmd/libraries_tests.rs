use super::*;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_io::catalog::{Definition, Entry, FORMAT, LibraryLook, LibraryMaterial, Provenance};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

struct File(String);
impl File {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(
            solidcraft_io::vfs::temp_dir()
                .join(format!("solidcraft-catalog-{}-{}.json", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)))
                .to_string_lossy()
                .into_owned(),
        )
    }
    fn write(&self, catalog: &Catalog) {
        std::fs::write(&self.0, catalog.encode().unwrap()).unwrap();
    }
}
impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn catalog() -> Catalog {
    Catalog {
        format: FORMAT.into(),
        id: "user.test".into(),
        name: "Original scalar test library".into(),
        entries: vec![
            Entry::new(
                "user.test",
                Definition::Appearance(LibraryLook { name: "Warm oak colour".into(), color: [180, 120, 70], opacity: 0.8, pbr: None }),
                Provenance::default(),
            )
            .unwrap(),
            Entry::new(
                "user.test",
                Definition::Material(LibraryMaterial {
                    name: "Timber density".into(),
                    density_g_cm3: 0.7,
                    physical_card: None,
                    appearance: Some(LibraryLook { name: "Timber tint".into(), color: [180, 120, 70], opacity: 1.0, pbr: None }),
                }),
                Provenance::default(),
            )
            .unwrap(),
        ],
    }
}
fn session() -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    s.mark_saved();
    s
}
fn apply_entry(s: &mut Session, file: &File, entry: &Entry, targets: Value) -> Result<Value> {
    s.execute("library.apply", &json!({"path":file.0,"entry":entry.id,"revision":entry.revision,"targets":targets}))
}

#[test]
fn catalog_world_instance_targets_map_once_and_invalid_targets_are_atomic() {
    let mut s = Session::default();
    let first = s.execute("component.create", &json!({"name":"Placed part"})).unwrap()["occurrence"].as_u64().unwrap();
    s.execute("solid.box", &json!({"length":2,"width":2,"height":2})).unwrap();
    let second = s.execute("occurrence.copy", &json!({"occurrence":first,"translate":[20,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let instance = s.occurrence_bodies(&[second], false).unwrap()[0].clone();
    let source = s.occurrence_placement(&[second]).unwrap().bodies[0].source.clone();
    let file = File::new();
    let c = catalog();
    file.write(&c);
    let before = s.doc.clone();
    let history = (s.undo.len(), s.redo.len(), s.revision);
    for entry in &c.entries {
        assert!(apply_entry(&mut s, &file, entry, json!({"bodies":[instance,"missing"]})).is_err());
        assert!(Arc::ptr_eq(&before, &s.doc));
        assert_eq!((s.undo.len(), s.redo.len(), s.revision), history);
    }
    assert!(apply_entry(&mut s, &file, &c.entries[0], json!({"bodies":[instance],"faces":[{"body":instance,"point":[999,999,999]}]})).is_err());
    assert!(Arc::ptr_eq(&before, &s.doc));
    assert_eq!((s.undo.len(), s.redo.len(), s.revision), history);
    apply_entry(&mut s, &file, &c.entries[0], json!({"bodies":[instance],"faces":[{"body":instance,"point":[21,1,2]}]})).unwrap();
    let Definition::Appearance(look) = &c.entries[0].definition else { panic!("appearance fixture") };
    assert_eq!(s.doc.appearances.bodies[&source], look.to_look());
    let face = &s.doc.appearances.faces[0];
    assert_eq!(face.body, source);
    assert!(face.point.dist(cad_values::Vec3::new(1., 1., 2.)) < 1e-9);
    assert_eq!(face.look, look.to_look());
    assert_eq!(s.undo.len(), history.0 + 1);
    let world = s.world_state().unwrap();
    let placed = world.body(&instance).unwrap();
    assert!(s.doc.face_colors(placed).iter().any(|(_, assigned)| assigned == &look.to_look()));
    apply_entry(&mut s, &file, &c.entries[1], json!({"bodies":[instance]})).unwrap();
    assert_eq!(s.doc.materials.get(&source).map(String::as_str), Some("Timber density"));
    assert_eq!(s.undo.len(), history.0 + 2);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc.user_materials.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc, before);
}

#[test]
fn catalog_export_obeys_file_scope_in_new_file_and_overwrite_modes() {
    let file = File::new();
    let base = std::path::Path::new(&file.0).with_extension("scope");
    std::fs::create_dir(&base).unwrap();
    let root = base.join("allowed");
    let outside = base.join("outside");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let sentinel = outside.join("existing.json");
    std::fs::write(&sentinel, b"previous contents").unwrap();
    let mut s = session();
    let before = s.doc.clone();
    let undo = s.undo.len();
    solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.clone()])), || {
        for path in [outside.join("new.json"), root.join("../outside/traversal.json"), sentinel.clone()] {
            for overwrite in [false, true] {
                let error = s.execute("library.export", &json!({"path":path,"overwrite":overwrite})).unwrap_err();
                assert!(error.to_string().contains("outside the folders this agent may use"), "{error}");
            }
        }
        for overwrite in [false, true] {
            s.execute("library.export", &json!({"path":root.join("allowed.json"),"overwrite":overwrite})).unwrap();
        }
    });
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"previous contents");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1);
    assert!(root.join("allowed.json").is_file());
    assert!(Arc::ptr_eq(&before, &s.doc));
    assert_eq!(s.undo.len(), undo);
    assert!(!s.is_dirty());
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn catalog_appearance_copy_keeps_mass_and_survives_undo_and_cold_reopen_without_file() {
    let file = File::new();
    let catalog = catalog();
    file.write(&catalog);
    let mut s = session();
    let original_format = s.doc.format.clone();
    let before = s.execute("component.properties", &json!({})).unwrap()["total"]["mass_g"].as_f64().unwrap();
    let undo = s.undo.len();
    apply_entry(&mut s, &file, &catalog.entries[0], json!({"bodies":["Body1"]})).unwrap();
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.doc.appearances.bodies["Body1"].name, "Warm oak colour");
    assert_eq!(s.execute("component.properties", &json!({})).unwrap()["total"]["mass_g"].as_f64().unwrap(), before);
    let saved = solidcraft_io::write_design(&s.doc).unwrap();
    std::fs::remove_file(&file.0).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc.appearances.bodies.is_empty());
    s.execute("edit.redo", &json!({})).unwrap();
    let reopened = Session::new(solidcraft_io::read_design(&saved).unwrap());
    assert_eq!(reopened.doc.appearances, s.doc.appearances);
    assert_eq!(reopened.doc.format, original_format, "scalar library adds no document schema");
}

#[test]
fn catalog_physical_copy_preserves_exact_look_label_and_is_one_transaction() {
    let file = File::new();
    let catalog = catalog();
    file.write(&catalog);
    let mut s = session();
    let undo = s.undo.len();
    apply_entry(&mut s, &file, &catalog.entries[1], json!({"bodies":["Body1"]})).unwrap();
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.doc.user_materials[0].appearance.as_ref().unwrap().name, "Timber tint");
    let mass = s.execute("component.properties", &json!({})).unwrap()["total"]["mass_g"].as_f64().unwrap();
    assert!((mass - 0.7).abs() < 1e-8);
    let saved = solidcraft_io::write_design(&s.doc).unwrap();
    std::fs::remove_file(&file.0).unwrap();
    let mut reopened = Session::new(solidcraft_io::read_design(&saved).unwrap());
    let actual = reopened.execute("component.properties", &json!({})).unwrap()["total"]["mass_g"].as_f64().unwrap();
    assert!((actual - 0.7).abs() < 1e-8);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc.user_materials.is_empty());
    assert!(s.doc.materials.is_empty());
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc.user_materials, reopened.doc.user_materials);
}

#[test]
fn catalog_conflicts_stale_revisions_and_invalid_targets_are_atomic() {
    let file = File::new();
    let catalog = catalog();
    file.write(&catalog);
    let mut s = session();
    s.execute("material.create", &json!({"name":"Timber density","density_g_cm3":1.2})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    let redo = s.redo.len();
    let doc = s.doc.clone();
    let undo = s.undo.len();
    let revision = s.revision;
    assert!(apply_entry(&mut s, &file, &catalog.entries[1], json!({"bodies":["missing"]})).is_err());
    assert_eq!(*s.doc, *doc);
    assert_eq!((s.undo.len(), s.redo.len(), s.revision), (undo, redo, revision));
    s.execute("edit.redo", &json!({})).unwrap();
    let doc = s.doc.clone();
    let history = (s.undo.len(), s.redo.len(), s.revision);
    assert!(apply_entry(&mut s, &file, &catalog.entries[1], json!({"bodies":["Body1"]})).is_err());
    assert_eq!(*s.doc, *doc);
    assert_eq!((s.undo.len(), s.redo.len(), s.revision), history);
    let mut changed = catalog.clone();
    if let Definition::Appearance(look) = &mut changed.entries[0].definition {
        look.color = [1, 2, 3];
    }
    changed.entries[0].revision = changed.entries[0].content_revision().unwrap();
    file.write(&changed);
    assert!(apply_entry(&mut s, &file, &catalog.entries[0], json!({"bodies":["Body1"]})).is_err());
    assert_eq!(*s.doc, *doc);
    assert_eq!((s.undo.len(), s.redo.len(), s.revision), history);
}

#[test]
fn catalog_explicit_material_rename_and_identical_definition_reuse() {
    let file = File::new();
    let catalog = catalog();
    file.write(&catalog);
    let entry = &catalog.entries[1];
    let mut s = session();
    s.execute("material.create", &json!({"name":"Timber density","density_g_cm3":1.2})).unwrap();
    let params = json!({"path":file.0,"entry":entry.id,"revision":entry.revision,"name":"Imported timber"});
    s.execute("library.apply", &params).unwrap();
    assert_eq!(s.doc.user_materials.len(), 2);
    let undo = s.undo.len();
    let revision = s.revision;
    let again = s.execute("library.apply", &params).unwrap();
    assert_eq!(again["result"]["reused"], true);
    assert_eq!((s.undo.len(), s.revision), (undo, revision));
    assert_eq!(s.doc.user_materials[0].density, 1.2);
}

#[test]
fn catalog_inspection_export_and_no_clobber_do_not_touch_design_or_history() {
    let file = File::new();
    let mut s = session();
    s.execute("appearance.assign", &json!({"bodies":["Body1"],"appearance":"Warm oak colour","color":[180,120,70],"opacity":0.8})).unwrap();
    s.mark_saved();
    let doc = s.doc.clone();
    let undo = s.undo.len();
    let revision = s.revision;
    let result = s.execute("library.export", &json!({"path":file.0})).unwrap();
    assert_eq!(result["entries"], 1);
    assert!(Arc::ptr_eq(&doc, &s.doc));
    assert_eq!((s.undo.len(), s.revision), (undo, revision));
    assert!(!s.is_dirty());
    let before = std::fs::read(&file.0).unwrap();
    s.execute("library.inspect", &json!({"path":file.0})).unwrap();
    assert!(s.execute("library.export", &json!({"path":file.0})).is_err());
    assert_eq!(before, std::fs::read(&file.0).unwrap());
    assert!(Arc::ptr_eq(&doc, &s.doc));
    assert_eq!((s.undo.len(), s.revision), (undo, revision));
    s.execute("library.export", &json!({"path":file.0,"overwrite":true})).unwrap();
    assert_eq!(before, std::fs::read(&file.0).unwrap());
    for command in ["library.inspect", "library.export", "library.apply"] {
        assert!(s.execute(command, &json!({"path":file.0,"unknown":true})).is_err());
    }
}

#[test]
fn catalog_export_omits_glowing_looks_with_named_warnings_and_preserves_the_design() {
    use solidcraft_doc::appearance::{FaceLook, Look};

    let glow = |name: &str| {
        let mut look = Look::custom([19, 73, 151], 0.6);
        look.name = name.into();
        look.emissive = solidcraft_doc::emissive::Emissive::new([80, 170, 240], 3.0).unwrap();
        look
    };
    let mut s = Session::default();
    let doc = s.doc_mut();
    // Two identical body assignments count as one omitted look. Of the five distinct
    // looks, four glow: the catalog therefore keeps one ordinary look and one physical
    // material, whose density survives independently of its omitted glowing appearance.
    doc.appearances.bodies.insert("Body1".into(), glow("Body glow"));
    doc.appearances.bodies.insert("Body2".into(), glow("Body glow"));
    let ordinary = Look { name: "Ordinary tint".into(), ..Look::custom([44, 89, 121], 0.75) };
    doc.appearances.bodies.insert("Body3".into(), ordinary.clone());
    doc.appearances.components.insert(1, glow("Component glow"));
    doc.appearances.faces.push(FaceLook {
        body: "Body1".into(),
        point: Default::default(),
        name: None,
        strict_name: false,
        certificate: None,
        look: glow("Face glow"),
    });
    doc.user_materials.push(solidcraft_doc::UserMaterial {
        name: "Lens material".into(),
        density: 1.7,
        appearance: Some(glow("Material glow")),
        physical_card: None,
        origin: None,
    });
    s.mark_saved();
    let before = s.doc.clone();
    let history = (s.undo.len(), s.redo.len(), s.revision);
    let file = File::new();
    for format in [FORMAT, solidcraft_io::catalog::V1_FORMAT] {
        let result = s.execute("library.export", &json!({"path":file.0,"format":format,"overwrite":true})).unwrap();
        assert_eq!(result["entries"], 2);
        let warnings = result["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 4);
        for name in ["Body glow", "Face glow", "Component glow", "Material glow"] {
            assert!(warnings.iter().any(|warning| warning.as_str().unwrap().contains(name)), "{warnings:?}");
        }
        let catalog = Catalog::read(&file.0).unwrap();
        assert_eq!(catalog.format, format);
        assert!(catalog.entries.iter().any(|entry| matches!(&entry.definition, Definition::Appearance(look) if look.to_look() == ordinary)));
        assert!(catalog.entries.iter().any(|entry| matches!(&entry.definition,
            Definition::Material(material) if material.name == "Lens material" && material.density_g_cm3 == 1.7 && material.appearance.is_none())));
        let output = crate::find_command("library.export").and_then(|spec| spec.output).unwrap();
        let schema = crate::schema::published_output_schema("library.export", output);
        assert!(crate::schema::tests::conforms(&schema, &schema, &result), "{result} doesn't match {schema}");
        assert!(Arc::ptr_eq(&before, &s.doc));
        assert_eq!((s.undo.len(), s.redo.len(), s.revision), history);
        assert!(!s.is_dirty());
    }
    // Export's explicit omission policy does not make single-entry conversion lossy.
    assert!(Catalog::from_document(&s.doc, "user.test", "Strict", Provenance::default()).is_err());
}

#[test]
fn catalog_export_of_one_glowing_look_writes_an_empty_library_with_its_named_warning() {
    let mut s = Session::default();
    let mut look = solidcraft_doc::appearance::Look::custom([25, 50, 75], 0.5);
    look.name = "Indicator glow".into();
    look.emissive = solidcraft_doc::emissive::Emissive::new([255, 0, 0], 2.0).unwrap();
    s.doc_mut().appearances.bodies.insert("Body1".into(), look.clone());
    s.mark_saved();
    let before = s.doc.clone();
    let history = (s.undo.len(), s.redo.len(), s.revision);
    let file = File::new();
    for format in [FORMAT, solidcraft_io::catalog::V1_FORMAT] {
        let result = s.execute("library.export", &json!({"path":file.0,"format":format,"overwrite":true})).unwrap();
        // The sole source look glows: zero entries, one warning, with no silent fallback tint.
        assert_eq!(result["entries"], 0);
        assert_eq!(result["warnings"], json!(["The appearance `Indicator glow` was left out because a library cannot hold its glow."]));
        let catalog = Catalog::read(&file.0).unwrap();
        assert_eq!(catalog.format, format);
        assert!(catalog.entries.is_empty());
        assert!(Arc::ptr_eq(&before, &s.doc));
        assert_eq!((s.undo.len(), s.redo.len(), s.revision), history);
        assert!(!s.is_dirty());
    }
    // Saving the look itself as a library entry still refuses to discard the glow.
    assert!(LibraryLook::from_look(&look).unwrap_err().to_string().contains("Indicator glow"));
}

#[test]
fn catalog_export_keeps_a_materials_engineering_card_when_its_glowing_look_is_omitted() {
    let source = rich_catalog();
    let Definition::Material(material) = &source.entries[1].definition else { panic!("material fixture") };
    let mut material = material.to_material("Lens material".into());
    let look = material.appearance.as_mut().unwrap();
    look.name = "Lens glow".into();
    look.emissive = solidcraft_doc::emissive::Emissive::new([0, 255, 0], 1.0).unwrap();
    let mut s = Session::default();
    s.doc_mut().user_materials.push(material.clone());
    let file = File::new();
    let result = s.execute("library.export", &json!({"path":file.0})).unwrap();
    // One physical material remains; its separate appearance entry is omitted.
    assert_eq!(result["entries"], 1);
    assert_eq!(result["warnings"], json!(["The appearance `Lens glow` was left out because a library cannot hold its glow."]));
    let catalog = Catalog::read(&file.0).unwrap();
    let Definition::Material(exported) = &catalog.entries[0].definition else { panic!("material export") };
    assert_eq!(exported.name, material.name);
    assert_eq!(exported.density_g_cm3, material.density);
    assert_eq!(exported.physical_card, material.physical_card);
    assert!(exported.appearance.is_none());
}

#[test]
fn lossy_scalar_export_never_creates_or_replaces_a_file_or_changes_history() {
    let mut s = session();
    s.execute(
        "appearance.assign",
        &json!({"bodies":["Body1"],"color":[180,120,70],
        "pbr":{"metallic":1.0,"roughness":0.3,"dielectric_ior":1.5}}),
    )
    .unwrap();
    s.mark_saved();
    let doc = s.doc.clone();
    let history = (s.undo.len(), s.redo.len(), s.revision);
    for existing in [false, true] {
        let file = File::new();
        if existing {
            std::fs::write(&file.0, b"preserve existing library").unwrap();
        }
        for overwrite in [false, true] {
            let error =
                s.execute("library.export", &json!({"path":file.0,"overwrite":overwrite,"format":solidcraft_io::catalog::V1_FORMAT})).unwrap_err();
            assert!(error.to_string().contains("cannot preserve PBR"));
            if existing {
                assert_eq!(std::fs::read(&file.0).unwrap(), b"preserve existing library");
            } else {
                assert!(!std::path::Path::new(&file.0).exists());
            }
            assert!(Arc::ptr_eq(&doc, &s.doc));
            assert_eq!((s.undo.len(), s.redo.len(), s.revision), history);
            assert!(!s.is_dirty());
        }
    }
}

fn rich_catalog() -> Catalog {
    use solidcraft_doc::{pbr_appearance::PbrParameters, physical_material::ValidatedCard};
    let mut c = catalog();
    if let Definition::Appearance(l) = &mut c.entries[0].definition {
        l.opacity = 1.0;
        l.pbr = Some(PbrParameters::new(1., 0.25, 1.5).unwrap());
    }
    if let Definition::Material(m) = &mut c.entries[1].definition {
        m.density_g_cm3 = 0.8;
        m.appearance.as_mut().unwrap().pbr = Some(PbrParameters::new(0., 0.65, 1.4).unwrap());
        m.physical_card = Some(
            ValidatedCard::from_value(&json!({"schema_version":1,"designation":"Original synthetic candidate","family":"other",
            "sources":[{"id":"fixture","title":"Original invented density","kind":"illustrative","license":"MIT","reference":"fixture:original"},
                {"id":"unused","title":"Unused metadata retained","kind":"user_supplied","license":null,"reference":null}],
            "properties":[{"source_id":"fixture","conditions":{"temperature_k":293.15123456789,"moisture_dry_basis_kg_kg":0.1234567890123456,
                "strain_rate_per_s":0.0012345678901234567,"state":" Original synthetic fixture "},"data":{"kind":"density","kg_m3":700.0}}]}))
            .unwrap(),
        );
    }
    for e in &mut c.entries {
        *e = Entry::new("user.test", e.definition.clone(), e.provenance.clone()).unwrap();
    }
    c
}

#[test]
fn rich_appearance_copy_preserves_product_response_and_mass_without_source_file() {
    let file = File::new();
    let c = rich_catalog();
    file.write(&c);
    let mut s = session();
    let mass = s.execute("component.properties", &json!({})).unwrap();
    let scene = crate::product_scene::extract(&s).unwrap();
    let undo = s.undo.len();
    apply_entry(&mut s, &file, &c.entries[0], json!({"bodies":["Body1"]})).unwrap();
    assert_eq!(s.undo.len(), undo + 1);
    let after = crate::product_scene::extract(&s).unwrap();
    assert!(Arc::ptr_eq(&scene.meshes[0].mesh, &after.meshes[0].mesh));
    assert_eq!(after.meshes[0].surface.unwrap().metallic(), 1.0);
    assert_eq!(s.execute("component.properties", &json!({})).unwrap(), mass);
    let saved = solidcraft_io::write_design(&s.doc).unwrap();
    std::fs::remove_file(&file.0).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc.appearances.bodies.is_empty());
    s.execute("edit.redo", &json!({})).unwrap();
    let mut reopened = Session::new(solidcraft_io::read_design(&saved).unwrap());
    assert_eq!(reopened.doc.appearances, s.doc.appearances);
    assert_eq!(reopened.execute("component.properties", &json!({})).unwrap(), mass);
}

#[test]
fn rich_material_copy_retains_engineering_card_label_optics_and_explicit_mass_density() {
    let file = File::new();
    let c = rich_catalog();
    file.write(&c);
    let mut s = session();
    let undo = s.undo.len();
    apply_entry(&mut s, &file, &c.entries[1], json!({"bodies":["Body1"]})).unwrap();
    assert_eq!(s.undo.len(), undo + 1);
    let material = &s.doc.user_materials[0];
    assert_eq!(material.appearance.as_ref().unwrap().name, "Timber tint");
    assert_eq!(material.appearance.as_ref().unwrap().pbr.unwrap().roughness(), 0.65);
    assert!(material.physical_card.is_some());
    let Definition::Material(source) = &c.entries[1].definition else { panic!("material fixture") };
    assert_eq!(material.physical_card, source.physical_card);
    assert_eq!(material.density, 0.8);
    let mass = s.execute("component.properties", &json!({})).unwrap()["total"]["mass_g"].as_f64().unwrap();
    assert!((mass - 0.8).abs() < 1e-8);
    let saved = solidcraft_io::write_design(&s.doc).unwrap();
    std::fs::remove_file(&file.0).unwrap();
    let reopened = Session::new(solidcraft_io::read_design(&saved).unwrap());
    assert_eq!(reopened.doc.user_materials, s.doc.user_materials);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc.user_materials.is_empty());
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.doc.user_materials, reopened.doc.user_materials);
}

/// A library entry's schema 2 card reaches the design whole.
#[test]
fn library_apply_copies_a_version_2_card_whole() {
    use solidcraft_doc::physical_material::ValidatedCard;
    let mut c = rich_catalog();
    if let Definition::Material(m) = &mut c.entries[1].definition {
        m.physical_card = Some(
            ValidatedCard::from_value(&json!({"schema_version":2,"designation":"Original synthetic rubber","family":"polymer",
                "description":"Invented values for tests.","similar_to":["Generic EPDM"],
                "sources":[{"id":"fixture","title":"Original invented constants","kind":"illustrative"}],
                "properties":[{"source_id":"fixture","basis":"typical","conditions":{"method":"Synthetic method"},
                    "data":{"kind":"hardness","scale":"shore_a","value":70.0}}]}))
            .unwrap(),
        );
    }
    c.entries[1] = Entry::new("user.test", c.entries[1].definition.clone(), c.entries[1].provenance.clone()).unwrap();
    let file = File::new();
    file.write(&c);
    let mut s = session();
    apply_entry(&mut s, &file, &c.entries[1], json!({"bodies":["Body1"]})).unwrap();
    let Definition::Material(source) = &c.entries[1].definition else { panic!("material fixture") };
    assert_eq!(s.doc.user_materials[0].physical_card, source.physical_card);
    assert_eq!(s.doc.user_materials[0].physical_card.as_ref().unwrap().card().schema_version, 2);
}

#[test]
fn explicit_v1_export_refuses_richer_data_before_overwriting_and_scalar_v1_still_works() {
    let file = File::new();
    let sentinel = b"Existing catalog must survive";
    std::fs::write(&file.0, sentinel).unwrap();
    let mut s = session();
    s.execute(
        "appearance.assign",
        &json!({"bodies":["Body1"],"color":"#b47846",
        "pbr":{"metallic":1,"roughness":0.3,"dielectric_ior":1.5}}),
    )
    .unwrap();
    let before = s.doc.clone();
    let history = (s.undo.len(), s.redo.len(), s.revision);
    assert!(s.execute("library.export", &json!({"path":file.0,"format":solidcraft_io::catalog::V1_FORMAT,"overwrite":true})).is_err());
    assert_eq!(std::fs::read(&file.0).unwrap(), sentinel);
    assert!(Arc::ptr_eq(&before, &s.doc));
    assert_eq!(history, (s.undo.len(), s.redo.len(), s.revision));
    s.execute("library.export", &json!({"path":file.0,"overwrite":true})).unwrap();
    assert_eq!(Catalog::read(&file.0).unwrap().format, FORMAT);
    s.execute("appearance.assign", &json!({"bodies":["Body1"],"color":"#b47846"})).unwrap();
    s.execute("library.export", &json!({"path":file.0,"format":solidcraft_io::catalog::V1_FORMAT,"overwrite":true})).unwrap();
    assert_eq!(Catalog::read(&file.0).unwrap().format, solidcraft_io::catalog::V1_FORMAT);
    let rich = rich_catalog();
    file.write(&rich);
    s.execute("material.create", &json!({"name":"Timber density","density_g_cm3":0.8,"color":"#b47846"})).unwrap();
    let before = s.doc.clone();
    let history = (s.undo.len(), s.redo.len(), s.revision);
    assert!(apply_entry(&mut s, &file, &rich.entries[1], json!({"bodies":["Body1"]})).is_err());
    assert!(Arc::ptr_eq(&before, &s.doc));
    assert_eq!(history, (s.undo.len(), s.redo.len(), s.revision));
}

/// An appearance applied to a component replies as Assign Appearance does, with the component by
/// id, and the reply matches the published output schema.
#[test]
fn an_appearance_applied_to_a_component_replies_as_its_schema_says() {
    let mut s = Session::default();
    let component = s.execute("component.create", &json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
    let file = File::new();
    let c = catalog();
    file.write(&c);
    let reply = apply_entry(&mut s, &file, &c.entries[0], json!({"components":["Part"]})).unwrap();
    assert_eq!(reply["result"]["components"], json!([component]), "{reply}");
    let output = crate::find_command("library.apply").and_then(|spec| spec.output).unwrap();
    let schema = crate::schema::published_output_schema("library.apply", output);
    assert!(crate::schema::tests::conforms(&schema, &schema, &reply), "{reply} doesn't match {schema}");
}

#[test]
fn catalog_labels_matching_starter_ids_are_inert_and_scalar_copies_clear_pbr_on_all_targets() {
    for format in [solidcraft_io::catalog::V1_FORMAT, FORMAT] {
        let mut s = Session::default();
        let component = s.execute("component.create", &json!({"name":"Part"})).unwrap()["component"].as_u64().unwrap();
        s.execute("solid.box", &json!({"body_name":"Specimen","length":10,"width":10,"height":10})).unwrap();
        let state = s.model.state();
        let bounds = state.body("Specimen").unwrap().mesh().bounds();
        let point = [(bounds.min.x + bounds.max.x) * 0.5, (bounds.min.y + bounds.max.y) * 0.5, bounds.max.z];
        let targets = json!({"bodies":["Specimen"],"faces":[{"body":"Specimen","point":point}],"components":["Part"]});
        let mut initial = targets.clone();
        initial["appearance"] = json!("Metal - Polished brass");
        initial["color"] = json!([20, 20, 20]);
        initial["pbr"] = json!({"metallic":1.0,"roughness":0.3,"dielectric_ior":1.5});
        s.execute("appearance.assign", &initial).unwrap();
        let file = File::new();
        let mut c = catalog().in_format(format).unwrap();
        let Definition::Appearance(look) = &mut c.entries[0].definition else { panic!("appearance fixture") };
        // This label must neither select nor bypass the unavailable glass recipe.
        look.name = "starter.glass.clear-soda-lime".into();
        let expected = look.to_look();
        c.entries[0] = Entry::new("user.test", c.entries[0].definition.clone(), c.entries[0].provenance.clone()).unwrap();
        file.write(&c);
        let before = s.doc.clone();
        let history = s.undo.len();
        apply_entry(&mut s, &file, &c.entries[0], targets).unwrap();
        assert_eq!(s.doc.appearances.bodies["Specimen"], expected);
        assert_eq!(s.doc.appearances.components[&component], expected);
        assert_eq!(s.doc.appearances.faces[0].look, expected);
        assert_eq!(s.undo.len(), history + 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.appearances, before.appearances);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc.appearances.bodies["Specimen"], expected);
    }
}

#[test]
fn physical_catalog_import_respects_design_cap_and_builtin_names_without_partial_mutation() {
    let file = File::new();
    let c = rich_catalog();
    file.write(&c);
    let mut s = session();
    for i in 0..solidcraft_doc::MAX_USER_MATERIALS {
        s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
            name: format!("Existing {i}"),
            origin: None,
            density: 1.0,
            appearance: None,
            physical_card: None,
        });
    }
    let before = s.doc.clone();
    let history = (s.undo.len(), s.redo.len(), s.revision);
    assert!(apply_entry(&mut s, &file, &c.entries[1], json!({"bodies":["Body1"]})).is_err());
    assert_eq!(s.doc, before);
    assert_eq!((s.undo.len(), s.redo.len(), s.revision), history);
    let mut s = session();
    let before = s.doc.clone();
    let history = (s.undo.len(), s.redo.len(), s.revision);
    let entry = &c.entries[1];
    assert!(s.execute("library.apply", &json!({"path":file.0,"entry":entry.id,"revision":entry.revision,"name":"Steel"})).is_err());
    assert_eq!(s.doc, before);
    assert_eq!((s.undo.len(), s.redo.len(), s.revision), history);
}

/// The library places are the user's, like the plugin host fields: one shared value that every copy
/// of a session reads and that opening or starting a design keeps. New sessions share the built-in one.
#[test]
fn a_sessions_library_places_are_shared_with_its_copies_and_kept_across_designs() {
    use solidcraft_io::library::{Libraries, Place, PlaceRow, scan};
    let mut s = Session::default();
    assert!(Arc::ptr_eq(&s.libraries, &Session::default().libraries), "the built-in value is made once");
    assert_eq!(s.libraries.set().places().len(), 1);
    assert_eq!(s.libraries.set().places()[0].place(), &Place::BuiltIn);

    let row = PlaceRow { place: Place::Library("/lib/shop".into()), read_only: true };
    let places = Arc::new(Libraries::new(Arc::new(scan(&Place::BuiltIn)), None, vec![row], &[], &[]));
    s.libraries = Arc::clone(&places);
    assert!(Arc::ptr_eq(&s.scratch().libraries, &places), "a copy shares the value, not a new scan");
    s.replace_design(Session::default());
    assert!(Arc::ptr_eq(&s.libraries, &places), "opening or starting a design keeps the user's places");
}

/// A session whose user has listed `rows`, none scanned yet.
fn with_places(rows: Vec<solidcraft_io::library::PlaceRow>) -> Session {
    use solidcraft_io::library::{Libraries, Place, scan};
    Session { libraries: Arc::new(Libraries::new(Arc::new(scan(&Place::BuiltIn)), None, rows, &[], &[])), ..Default::default() }
}

fn local_folder(name: &str) -> String {
    solidcraft_io::vfs::temp_dir().join(format!("{name}-{}", std::process::id())).to_string_lossy().into_owned()
}

/// The place commands check a change by the rule the app applies it with, and echo it for the
/// app. Nothing in the session changes, and nothing is read.
#[test]
fn the_library_place_commands_check_a_change_and_echo_it() {
    use solidcraft_io::library::{Place, PlaceRow};
    let shop = local_folder("sc-places-shop");
    let mine = local_folder("sc-places-mine");
    let mut s = with_places(vec![PlaceRow { place: Place::Folder(shop.clone()), read_only: false }]);
    let before = Arc::clone(&s.libraries);

    let added = s.execute("library.places.add", &json!({"path": mine, "kind": "library", "at": 0})).unwrap();
    assert_eq!(added, json!({"path": mine, "kind": "library", "read_only": false, "at": 0}), "a local folder can be changed");
    // A network folder by its Windows name; elsewhere a share is the folder it is mounted at.
    let network = json!({"path": r"\\server.example\lib", "kind": "folder"});
    if cfg!(windows) {
        let shared = s.execute("library.places.add", &network).unwrap();
        assert_eq!(shared["read_only"], json!(true), "a network folder is read-only unless the user says otherwise");
        let writable = s.execute("library.places.add", &json!({"path": r"\\server.example\lib", "kind": "folder", "read_only": false})).unwrap();
        assert_eq!(writable["read_only"], json!(false));
    } else {
        assert!(s.execute("library.places.add", &network).unwrap_err().to_string().contains("mounted"));
    }

    let set = s.execute("library.places.set", &json!({"path": shop, "read_only": true, "at": 0})).unwrap();
    assert_eq!(set, json!({"path": shop, "read_only": true, "at": 0}));
    assert_eq!(s.execute("library.places.remove", &json!({"path": shop})).unwrap(), json!({"path": shop}));
    assert_eq!(s.execute("library.places.refresh", &json!({"path": shop})).unwrap(), json!({"path": shop}));
    assert_eq!(s.execute("library.places.refresh", &json!({})).unwrap(), json!({"path": null}));
    let changed = s.execute("library.places.refresh", &json!({"changed_only": true})).unwrap();
    assert_eq!(changed, json!({"path": null, "changed_only": true}), "the app checks first");

    for (id, p, why) in [
        ("library.places.add", json!({"path": shop, "kind": "folder"}), "listed already"),
        ("library.places.add", json!({"path": mine, "kind": "library", "at": 2}), "past the end"),
        ("library.places.remove", json!({"path": mine}), "no place is listed"),
        ("library.places.set", json!({"path": mine, "at": 0}), "no place is listed"),
        ("library.places.refresh", json!({"path": mine}), "no place is listed"),
    ] {
        let e = s.execute(id, &p).unwrap_err().to_string();
        assert!(e.contains(why), "{id} {p}: {e}");
    }
    assert!(Arc::ptr_eq(&s.libraries, &before), "the app applies the change; the engine only checks it");
}

/// A place is an absolute folder, on this computer or a network share, inside the folders the
/// caller may reach, named in at most 4096 bytes without control characters.
#[test]
fn a_library_place_that_is_no_folder_the_caller_may_reach_is_refused() {
    let mut s = Session::default();
    let add = |s: &mut Session, path: &str| s.execute("library.places.add", &json!({"path": path, "kind": "library"}));
    let too_long = format!("/{}", "a".repeat(4096));
    for path in ["", "relative/lib", r"\\.\pipe\lib", "/lib/a\u{7}b", too_long.as_str()] {
        assert!(add(&mut s, path).is_err(), "{path:.40}");
    }
    assert!(s.execute("library.places.add", &json!({"path": local_folder("sc-places-kind"), "kind": "shelf"})).is_err());

    let (allowed, elsewhere) = (local_folder("sc-places-allowed"), local_folder("sc-places-elsewhere"));
    for folder in [&allowed, &elsewhere] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let scope = solidcraft_io::vfs::PathScope::new([std::path::PathBuf::from(&allowed)]);
    solidcraft_io::vfs::scoped(Some(scope), || {
        assert!(add(&mut s, &allowed).is_ok());
        assert!(add(&mut s, &elsewhere).is_err(), "a place outside the caller's folders is refused");
    });
    for folder in [&allowed, &elsewhere] {
        let _ = std::fs::remove_dir(folder);
    }
}

/// Listing reads no files: it answers from what the session holds, so it works under a scope
/// that refuses every path.
#[test]
fn listing_the_library_places_reads_no_files() {
    use solidcraft_io::library::{Place, PlaceRow};
    let shop = local_folder("sc-places-list");
    let mut s = with_places(vec![PlaceRow { place: Place::Library(shop.clone()), read_only: true }]);
    let listed = solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::default()), || s.execute("library.places.list", &json!({}))).unwrap();
    let places = listed["places"].as_array().unwrap();
    assert_eq!(places.len(), 2, "{listed}");
    assert_eq!((&places[0]["kind"], &places[0]["scan"]), (&json!("built_in"), &json!("scanned")));
    let built_in = places[0]["libraries"].as_array().unwrap();
    assert_eq!(built_in.len(), 1, "{listed}");
    assert_eq!(built_in[0]["available"], json!(true));
    assert!(built_in[0]["entries"].as_u64().unwrap() > 0, "{listed}");
    let expected = json!({"kind": "library", "path": shop, "read_only": true, "my_library": false, "scan": "scanning", "why": null, "libraries": []});
    assert_eq!(places[1], expected);
}

/// A session whose places are scanned, as the app gives it once their scans are done.
fn with_scanned(rows: Vec<solidcraft_io::library::PlaceRow>) -> Session {
    use solidcraft_io::library::{Libraries, Place, Scanned, scan};
    let scans: Vec<Arc<Scanned>> = rows.iter().map(|r| Arc::new(scan(&r.place))).collect();
    Session { libraries: Arc::new(Libraries::new(Arc::new(scan(&Place::BuiltIn)), None, rows, &scans, &[])), ..Default::default() }
}

/// The write commands: a library made in a place, an entry added, listed, changed from the revision
/// read, copied from the built-in library and removed, each one seen by the next command. A refusal
/// says why.
#[test]
fn the_library_write_commands_change_files_and_the_next_command_sees_them() {
    use solidcraft_io::library::{Place, PlaceRow};
    let folder = local_folder("sc-library-writes");
    let _ = std::fs::remove_dir_all(&folder);
    let mut s = with_scanned(vec![PlaceRow { place: Place::Folder(folder.clone()), read_only: false }]);
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));

    assert_eq!(
        run(&mut s, "library.create", json!({"place": folder, "name": "Shop"})),
        json!({"library": "user.shop", "file": "Shop.sclibrary.json"})
    );
    let steel = json!({"kind": "material", "value": {"name": "Steel", "density_g_cm3": 7.85}});
    let added = run(&mut s, "library.entry.add", json!({"library": "user.shop", "definition": steel}));
    assert_eq!((&added["entry"], &added["file"]), (&json!("user.shop/material-steel"), &json!("materials/Steel.json")), "{added}");
    let listed = run(&mut s, "library.entry.list", json!({"library": "user.shop"}));
    let entry = json!({"id": "user.shop/material-steel", "revision": added["revision"], "kind": "material", "name": "Steel", "file": "materials/Steel.json", "why": null});
    assert_eq!(listed, json!({"library": "user.shop", "available": true, "why": null, "entries": [entry]}));

    let firmer = json!({"kind": "material", "value": {"name": "Steel", "density_g_cm3": 7.9}});
    let edited = run(&mut s, "library.entry.edit", json!({"entry": added["entry"], "revision": added["revision"], "definition": firmer}));
    assert_eq!(edited["entry"], added["entry"]);
    assert_ne!(edited["revision"], added["revision"]);

    // A copy of a built-in entry, found by listing the built-in library.
    let built_in = run(&mut s, "library.entry.list", json!({"library": "solidcraft.builtin"}));
    let source = built_in["entries"].as_array().and_then(|e| e.iter().find(|e| e["id"].is_string())).cloned().unwrap_or_default();
    let copied = run(&mut s, "library.entry.copy", json!({"entry": source["id"], "to": "user.shop"}));
    assert!(copied["entry"].as_str().is_some_and(|id| id.starts_with("user.shop/")), "{copied}");

    let mut misses = Vec::new();
    for (id, p, why) in [
        ("library.entry.edit", json!({"entry": added["entry"], "revision": added["revision"], "definition": firmer}), "changed since it was read"),
        ("library.entry.edit", json!({"entry": added["entry"], "revision": "0", "definition": firmer}), "64 hex digits"),
        ("library.entry.remove", json!({"entry": added["entry"], "revision": "g".repeat(64)}), "64 hex digits"),
        ("library.entry.add", json!({"library": "solidcraft.builtin", "definition": steel}), "built-in library"),
        (
            "library.entry.add",
            json!({"library": "user.shop", "definition": {"kind": "material", "value": {"name": "Bad", "density_g_cm3": -1}}}),
            "density",
        ),
        ("library.entry.add", json!({"library": "user.shop", "definition": steel, "name": "x"}), "name"),
        // The wrong field is named, with the value when it is a number.
        (
            "library.entry.add",
            json!({"library": "user.shop", "definition": {"kind": "material", "value": {"name": " Padded", "density_g_cm3": 1}}}),
            "invalid library material name: it needs 1-128 bytes",
        ),
        (
            "library.entry.add",
            json!({"library": "user.shop", "definition": {"kind": "material", "value": {"name": "Weightless", "density_g_cm3": 0}}}),
            "invalid library material density 0: it must be above 0 and at most 1000 g/cm3",
        ),
        // An empty id is quoted, so the message does not begin with a bare colon.
        ("library.entry.copy", json!({"entry": "", "to": "user.shop"}), "`library.entry.copy`: an entry id is <library id>/<entry id>, not \"\""),
        ("library.entry.copy", json!({"entry": source["id"], "to": ""}), "`library.entry.copy`: no library \"\" is listed"),
        ("library.create", json!({"place": local_folder("sc-library-unlisted"), "name": "Shop"}), "no place is listed"),
        ("library.entry.list", json!({"library": "user.nobody"}), "no library"),
    ] {
        let e = s.execute(id, &p).unwrap_err().to_string();
        if !e.contains(why) {
            misses.push(format!("{id} {p}: {e}"));
        }
    }
    assert!(misses.is_empty(), "refusals that do not say why:\n{}", misses.join("\n"));

    let removed = run(&mut s, "library.entry.remove", json!({"entry": edited["entry"], "revision": edited["revision"]}));
    assert_eq!(removed["file"], json!(".removed/materials/Steel.json"));
    let left = run(&mut s, "library.entry.list", json!({"library": "user.shop"}));
    assert_eq!(left["entries"].as_array().map(|e| e.iter().map(|e| e["id"].clone()).collect::<Vec<_>>()), Some(vec![copied["entry"].clone()]));
    assert!(std::path::Path::new(&folder).join("Shop/.removed/materials/Steel.json").is_file(), "moved, never deleted");
    let _ = std::fs::remove_dir_all(&folder);
}

/// A read-only place takes no write, and listing reads no files.
#[test]
fn a_read_only_place_takes_no_write_and_listing_entries_reads_no_files() {
    use solidcraft_io::library::{Place, PlaceRow};
    let folder = local_folder("sc-library-read-only");
    let _ = std::fs::remove_dir_all(&folder);
    let mut open = with_scanned(vec![PlaceRow { place: Place::Library(folder.clone()), read_only: false }]);
    open.execute("library.create", &json!({"place": folder, "name": "Shop"})).unwrap();
    let mut s = with_scanned(vec![PlaceRow { place: Place::Library(folder.clone()), read_only: true }]);
    let steel = json!({"kind": "material", "value": {"name": "Steel", "density_g_cm3": 7.85}});
    let e = s.execute("library.entry.add", &json!({"library": "user.shop", "definition": steel})).unwrap_err().to_string();
    assert!(e.contains("read-only place"), "{e}");
    assert_eq!(std::fs::read_dir(std::path::Path::new(&folder).join("materials")).unwrap().count(), 0);
    let listed = solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::default()), || {
        s.execute("library.entry.list", &json!({"library": "user.shop"}))
    });
    assert_eq!(listed.unwrap()["entries"], json!([]));
    let _ = std::fs::remove_dir_all(&folder);
}

/// A design with the body Specimen in the component Part, and the user's library Shop at a writable
/// place, holding the material Shop steel (with a look) and the look Shop blue. The folder goes
/// when it is dropped.
struct Shop {
    s: Session,
    folder: String,
    steel: Value,
    blue: Value,
    component: u64,
}
impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}
const STEEL: &str = r#"{"kind": "material", "value": {"name": "Shop steel", "density_g_cm3": 7.85, "appearance": {"name": "Grey", "color": [90, 90, 90], "opacity": 1.0}}}"#;
const BLUE: &str = r#"{"kind": "appearance", "value": {"name": "Shop blue", "color": [20, 40, 200], "opacity": 1.0}}"#;
fn shop(name: &str) -> Shop {
    use solidcraft_io::library::{Place, PlaceRow};
    let folder = local_folder(name);
    let _ = std::fs::remove_dir_all(&folder);
    let mut s = with_scanned(vec![PlaceRow { place: Place::Library(folder.clone()), read_only: false }]);
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("library.create", json!({"place": folder, "name": "Shop"}));
    let definition = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let steel = run("library.entry.add", json!({"library": "user.shop", "definition": definition(STEEL)}));
    let blue = run("library.entry.add", json!({"library": "user.shop", "definition": definition(BLUE)}));
    let component = run("component.create", json!({"name": "Part"}))["component"].as_u64().unwrap();
    run("solid.box", json!({"body_name": "Specimen", "length": 10, "width": 10, "height": 10}));
    s.mark_saved();
    Shop { s, folder, steel, blue, component }
}
/// Points on Specimen's top face and on one of its sides.
fn top_and_side(s: &Session) -> (Value, Value) {
    let bounds = s.model.state().body("Specimen").unwrap().mesh().bounds();
    let (x, y, z) = ((bounds.min.x + bounds.max.x) * 0.5, (bounds.min.y + bounds.max.y) * 0.5, (bounds.min.z + bounds.max.z) * 0.5);
    (json!({"body": "Specimen", "point": [x, y, bounds.max.z]}), json!({"body": "Specimen", "point": [bounds.min.x, y, z]}))
}
fn copies(s: &mut Session, p: Value) -> Vec<Value> {
    let r = s.execute("library.entry.status", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
    r["copies"].as_array().cloned().unwrap_or_default()
}
fn states(s: &mut Session) -> Vec<(String, String)> {
    let state = |c: &Value| (c["kind"].as_str().unwrap_or_default().to_string(), c["state"].as_str().unwrap_or_default().to_string());
    copies(s, json!({})).iter().map(state).collect()
}
fn pair(kind: &str, state: &str) -> (String, String) {
    (kind.to_string(), state.to_string())
}

/// `material.assign` with `entry` copies a library material into the design with its receipt and
/// assigns it, in one undo step; the same entry again reuses the copy. One of the 14 old built-in
/// materials is named, never copied. The receipt's values hash is io's one rule, on both sides.
#[test]
fn a_library_material_is_copied_with_its_receipt_and_assigned_in_one_undo_step() {
    use solidcraft_io::library::Located;
    let mut shop = shop("sc-copies-material");
    let (s, id) = (&mut shop.s, shop.steel["entry"].clone());
    let undo = s.undo.len();
    let r = s.execute("material.assign", &json!({"bodies": ["Specimen"], "entry": id})).unwrap();
    assert_eq!(r, json!({"bodies": ["Specimen"], "material": "Shop steel", "entry": id, "reused": false}));
    assert_eq!(s.undo.len(), undo + 1, "the copy and the assignment are one step");
    let copy = s.doc.user_materials[0].clone();
    let origin = copy.origin.clone().unwrap();
    assert_eq!((origin.library(), origin.entry(), origin.revision()), ("user.shop", id.as_str().unwrap(), shop.steel["revision"].as_str().unwrap()));
    let Located::Usable(entry) = s.libraries.locate(origin.entry()) else { panic!("the entry is usable") };
    assert_eq!(origin.values(), entry.definition.values_hash().unwrap());
    assert_eq!(Definition::material_values_hash(&copy).unwrap(), origin.values(), "a fresh copy hashes as its entry");
    assert_eq!(copy.appearance.as_ref().map(|l| (l.name.as_str(), l.color)), Some(("Grey", [90, 90, 90])));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc.user_materials.is_empty() && !s.doc.materials.contains_key("Specimen"), "undo takes both back");
    s.execute("edit.redo", &json!({})).unwrap();
    let again = s.execute("material.assign", &json!({"bodies": ["Specimen"], "entry": id})).unwrap();
    assert_eq!((again["reused"].clone(), s.doc.user_materials.len()), (json!(true), 1));
    // Renamed in the design but otherwise unchanged, the copy is still the entry's: reused, not copied again.
    s.execute("material.edit", &json!({"material": "Shop steel", "name": "Renamed steel"})).unwrap();
    let renamed = s.execute("material.assign", &json!({"bodies": ["Specimen"], "entry": id})).unwrap();
    assert_eq!((renamed["material"].clone(), renamed["reused"].clone(), s.doc.user_materials.len()), (json!("Renamed steel"), json!(true), 1));

    // An old built-in material is named; a curated card is copied with the built-in library's receipt.
    let steel = s.execute("material.assign", &json!({"bodies": ["Specimen"], "entry": "solidcraft.builtin/material-steel"})).unwrap();
    assert_eq!(steel, json!({"bodies": ["Specimen"], "material": "Steel", "entry": "solidcraft.builtin/material-steel"}));
    assert_eq!(s.doc.user_materials.len(), 1, "an old built-in material isn't copied");
    let card = s.execute("material.assign", &json!({"bodies": ["Specimen"], "entry": "solidcraft.builtin/material-1-4016"})).unwrap();
    assert_eq!((card["material"].clone(), card["reused"].clone()), (json!("1.4016"), json!(false)));
    let curated = s.doc.user_materials.iter().find(|m| m.name == "1.4016").and_then(|m| m.origin.clone()).unwrap();
    assert_eq!(curated.library(), "solidcraft.builtin");

    // A design material of the same name with other values is never overwritten.
    s.execute("material.create", &json!({"name": "Bench steel", "density_g_cm3": 7.0})).unwrap();
    let bench = json!({"kind": "material", "value": {"name": "Bench steel", "density_g_cm3": 7.85}});
    let bench = s.execute("library.entry.add", &json!({"library": "user.shop", "definition": bench})).unwrap();
    let before = (Arc::clone(&s.doc), s.undo.len());
    for (p, why) in [
        (json!({"bodies": ["Specimen"], "entry": bench["entry"]}), "choose a new name explicitly"),
        (json!({"bodies": ["Specimen"], "entry": shop.blue["entry"]}), "appearance.assign takes it"),
        (json!({"bodies": ["Specimen"], "entry": "user.shop/material-nothing"}), "can't be used"),
        (json!({"bodies": ["Specimen"], "entry": "Shop steel"}), "<library id>/<entry id>"),
        (json!({"bodies": ["Specimen"], "entry": 5}), "<library id>/<entry id>"),
        (json!({"bodies": ["Specimen"], "entry": id, "material": "Steel"}), "not both"),
        (json!({"bodies": ["Nobody"], "entry": "solidcraft.builtin/material-1-4057"}), "existing bodies"),
    ] {
        let e = s.execute("material.assign", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
    }
    assert!(Arc::ptr_eq(&before.0, &s.doc) && before.1 == s.undo.len(), "a refusal changes nothing");
}

/// `appearance.assign` with `entry` puts the library look, with its receipt, on a body, a face and
/// a component, in place of the look keys.
#[test]
fn a_library_look_goes_on_bodies_faces_and_components_with_its_receipt() {
    let mut shop = shop("sc-copies-look");
    let (component, id, steel) = (shop.component, shop.blue["entry"].clone(), shop.steel["entry"].clone());
    let blue_revision = shop.blue["revision"].clone();
    let s = &mut shop.s;
    let (top, _) = top_and_side(s);
    let p = json!({"bodies": ["Specimen"], "faces": [top], "components": ["Part"], "entry": id});
    let r = s.execute("appearance.assign", &p).unwrap();
    assert_eq!(r["entry"], id);
    let look = s.doc.appearances.bodies["Specimen"].clone();
    assert_eq!((look.name.as_str(), look.color, look.origin.as_ref().map(|o| o.entry())), ("Shop blue", [20, 40, 200], id.as_str()));
    assert_eq!(look.origin.as_ref().map(|o| o.revision()), blue_revision.as_str());
    assert_eq!((&s.doc.appearances.faces[0].look, &s.doc.appearances.components[&component]), (&look, &look));
    let before = Arc::clone(&s.doc);
    for (p, why) in [
        (json!({"bodies": ["Specimen"], "entry": id, "color": [1, 2, 3]}), "not both"),
        (json!({"bodies": ["Specimen"], "entry": steel}), "material.assign takes it"),
        (json!({"bodies": ["Specimen"], "entry": 5}), "<library id>/<entry id>"),
    ] {
        let e = s.execute("appearance.assign", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
    }
    assert!(Arc::ptr_eq(&before, &s.doc), "a wrong `entry` never clears a look");
}

/// `library.entry.status` compares each copy with its entry as the session's libraries hold it now,
/// by revision and by the values hash: up to date, changed here, out of date (and whether changed
/// here too), entry missing, library unavailable, library not listed and receipt damaged. It reads
/// no files and changes nothing.
#[test]
fn library_entry_status_says_how_each_copy_compares_with_its_entry() {
    use solidcraft_io::library::{Place, PlaceRow};
    let mut shop = shop("sc-copies-status");
    let (steel, blue, folder) = (shop.steel.clone(), shop.blue.clone(), shop.folder.clone());
    let s = &mut shop.s;
    let (top, _) = top_and_side(s);
    s.execute("material.assign", &json!({"bodies": ["Specimen"], "entry": steel["entry"]})).unwrap();
    s.execute("appearance.assign", &json!({"bodies": ["Specimen"], "faces": [top], "entry": blue["entry"]})).unwrap();
    let doc = Arc::clone(&s.doc);
    let listed = copies(s, json!({}));
    let up_to_date = json!({
        "kind": "material", "name": "Shop steel", "entry": steel["entry"], "revision": steel["revision"],
        "state": "up_to_date", "current_revision": steel["revision"],
    });
    assert_eq!(listed[0], up_to_date);
    assert_eq!((&listed[1]["kind"], &listed[1]["targets"], &listed[1]["state"]), (&json!("appearance"), &json!(2), &json!("up_to_date")));
    assert!(Arc::ptr_eq(&doc, &s.doc), "status changes nothing");
    assert_eq!(copies(s, json!({"materials": ["Shop steel"]})).len(), 1, "naming materials leaves the looks out");
    assert!(s.execute("library.entry.status", &json!({"materials": ["Nothing"]})).is_err());

    // A rename keeps the receipt and the hash; a changed value reads as changed here.
    s.execute("material.edit", &json!({"material": "Shop steel", "name": "Bench steel"})).unwrap();
    assert_eq!(states(s), [pair("material", "up_to_date"), pair("appearance", "up_to_date")], "a rename isn't a change");
    s.execute("material.edit", &json!({"material": "Bench steel", "density_g_cm3": 7.0})).unwrap();
    assert_eq!(states(s), [pair("material", "changed_here"), pair("appearance", "up_to_date")]);

    // The library moves on: the look wasn't changed here, the material was.
    let darker = json!({"kind": "appearance", "value": {"name": "Shop blue", "color": [10, 20, 150], "opacity": 1.0}});
    let edited = s.execute("library.entry.edit", &json!({"entry": blue["entry"], "revision": blue["revision"], "definition": darker})).unwrap();
    let firmer: Value = serde_json::from_str(&STEEL.replace("7.85", "7.9")).unwrap();
    let steel2 = s.execute("library.entry.edit", &json!({"entry": steel["entry"], "revision": steel["revision"], "definition": firmer})).unwrap();
    let listed = copies(s, json!({}));
    assert_eq!((&listed[0]["state"], &listed[0]["changed_here_too"]), (&json!("out_of_date"), &json!(true)), "{listed:?}");
    assert_eq!((&listed[1]["state"], &listed[1]["changed_here_too"]), (&json!("out_of_date"), &json!(false)), "{listed:?}");
    assert_eq!((&listed[0]["current_revision"], &listed[1]["current_revision"]), (&steel2["revision"], &edited["revision"]));

    s.execute("library.entry.remove", &json!({"entry": steel["entry"], "revision": steel2["revision"]})).unwrap();
    assert_eq!(states(s)[0], pair("material", "entry_missing"));
    // While its place is still being read, the library is unavailable, never guessed missing.
    let row = PlaceRow { place: Place::Library(folder.clone()), read_only: false };
    let shop_libraries = Arc::clone(&s.libraries);
    s.libraries = Arc::clone(&with_places(vec![row]).libraries);
    assert_eq!(states(s), [pair("material", "library_unavailable"), pair("appearance", "library_unavailable")]);
    s.libraries = Arc::clone(&Session::default().libraries);
    assert_eq!(states(s), [pair("material", "library_not_listed"), pair("appearance", "library_not_listed")]);
    s.libraries = shop_libraries;

    // A receipt a file held in another shape is reported, not trusted.
    let damaged: solidcraft_doc::UserMaterial = serde_json::from_value(json!({"name": "Odd", "density": 1.0, "origin": "user.shop/x"})).unwrap();
    s.doc_mut().user_materials.push(damaged);
    let odd = copies(s, json!({"materials": ["Odd"]}));
    assert_eq!((&odd[0]["state"], &odd[0]["entry"]), (&json!("receipt_damaged"), &Value::Null), "{odd:?}");
}

/// `library.entry.update` brings copies up to date in one undo step: a material's values and receipt
/// change while its name and bodies stay, and every target of a look changes. A copy changed in
/// this design is replaced only with `discard_changes`; one that can't be compared is refused.
#[test]
fn library_entry_update_brings_copies_up_to_date_and_keeps_changes_made_here_unless_told() {
    let mut shop = shop("sc-copies-update");
    let (steel, blue) = (shop.steel.clone(), shop.blue.clone());
    let s = &mut shop.s;
    let (top, side) = top_and_side(s);
    s.execute("material.assign", &json!({"bodies": ["Specimen"], "entry": steel["entry"]})).unwrap();
    s.execute("appearance.assign", &json!({"bodies": ["Specimen"], "faces": [top, side], "entry": blue["entry"]})).unwrap();

    let before = (Arc::clone(&s.doc), s.undo.len(), s.revision);
    let r = s.execute("library.entry.update", &json!({"all": true})).unwrap();
    let updated: Vec<Value> = r["copies"].as_array().unwrap().iter().map(|c| c["updated"].clone()).collect();
    assert_eq!(updated, [json!(false), json!(false)], "{r}");
    assert!(Arc::ptr_eq(&before.0, &s.doc) && (before.1, before.2) == (s.undo.len(), s.revision), "nothing to do changes nothing");

    let darker = json!({"kind": "appearance", "value": {"name": "Shop blue", "color": [10, 20, 150], "opacity": 1.0}});
    let edited = s.execute("library.entry.edit", &json!({"entry": blue["entry"], "revision": blue["revision"], "definition": darker})).unwrap();
    let r = s.execute("library.entry.update", &json!({"looks": [blue["entry"]]})).unwrap();
    let expected =
        json!([{"kind": "appearance", "name": "Shop blue", "targets": 3, "entry": blue["entry"], "revision": edited["revision"], "updated": true}]);
    assert_eq!(r["copies"], expected);
    let a = &s.doc.appearances;
    let looks = [&a.bodies["Specimen"], &a.faces[0].look, &a.faces[1].look];
    let new =
        |l: &&solidcraft_doc::appearance::Look| l.color == [10, 20, 150] && l.origin.as_ref().map(|o| o.revision()) == edited["revision"].as_str();
    assert!(looks.iter().all(new), "{looks:?}");
    assert_eq!(s.undo.len(), before.1 + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc.appearances, before.0.appearances, "one step takes every target back");
    s.execute("edit.redo", &json!({})).unwrap();

    s.execute("material.edit", &json!({"material": "Shop steel", "density_g_cm3": 7.0})).unwrap();
    let held = Arc::clone(&s.doc);
    let e = s.execute("library.entry.update", &json!({"materials": ["Shop steel"]})).unwrap_err().to_string();
    assert!(e.contains("discard_changes"), "{e}");
    assert!(Arc::ptr_eq(&held, &s.doc), "a change made here is never replaced by accident");
    s.execute("library.entry.update", &json!({"materials": ["Shop steel"], "discard_changes": true})).unwrap();
    let copy = &s.doc.user_materials[0];
    assert_eq!((copy.name.as_str(), copy.density, s.doc.materials["Specimen"].as_str()), ("Shop steel", 7.85, "Shop steel"));
    assert_eq!(states(s), [pair("material", "up_to_date"), pair("appearance", "up_to_date")]);

    s.execute("library.entry.remove", &json!({"entry": steel["entry"], "revision": steel["revision"]})).unwrap();
    for (p, why) in [
        (json!({"all": true}), "can't be updated"),
        (json!({"looks": ["user.shop/appearance-nothing"]}), "no look in the design was copied"),
        (json!({"materials": ["Nothing"]}), "defines no material"),
        (json!({}), "give `materials`, `looks` or `all: true`"),
    ] {
        let e = s.execute("library.entry.update", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
    }
}

/// `library.apply` from a file and `material.assign` from a listed library copy a material by one
/// rule: the same values. The file's copy keeps no receipt (a file isn't one of the session's
/// libraries); the library's copy does.
#[test]
fn library_apply_and_material_assign_copy_a_material_by_one_rule() {
    let mut shop = shop("sc-copies-apply");
    let file = File::new();
    let c = catalog();
    file.write(&c);
    let mut applied = Session { libraries: Arc::clone(&shop.s.libraries), ..Default::default() };
    applied.execute("solid.box", &json!({"body_name": "Specimen", "length": 10, "width": 10, "height": 10})).unwrap();
    apply_entry(&mut applied, &file, &c.entries[1], json!({"bodies": ["Specimen"]})).unwrap();
    let s = &mut shop.s;
    let timber = serde_json::to_value(&c.entries[1].definition).unwrap();
    let entry = s.execute("library.entry.add", &json!({"library": "user.shop", "definition": timber})).unwrap();
    s.execute("material.assign", &json!({"bodies": ["Specimen"], "entry": entry["entry"]})).unwrap();
    let from_file = applied.doc.user_materials[0].clone();
    let from_library = s.doc.user_materials[0].clone();
    assert!(from_file.origin.is_none() && from_library.origin.is_some());
    assert_eq!(solidcraft_doc::UserMaterial { origin: None, ..from_library }, from_file);
}

/// `library.entry.favorite` checks a star and echoes it for the app: only an entry the session's
/// libraries can use is starred, any star can go, and at most 256 material entries are starred. An
/// appearance's star carries its look, as `appearance.favorite` gives it. `library.entry.list`
/// marks a starred material entry. Nothing in the design changes.
#[test]
fn library_entry_favorite_checks_a_star_and_echoes_it() {
    use solidcraft_io::library::{MAX_FAVORITES, Picks};
    let mut shop = shop("sc-picks-favorite");
    let (steel, blue) = (shop.steel["entry"].clone(), shop.blue["entry"].clone());
    let s = &mut shop.s;
    let doc = Arc::clone(&s.doc);
    let starred = s.execute("library.entry.favorite", &json!({"entry": steel, "favorite": true})).unwrap();
    assert_eq!(starred, json!({"entry": steel, "kind": "material", "favorite": true}));
    let look = s.execute("library.entry.favorite", &json!({"entry": blue, "favorite": true})).unwrap();
    let favorite_look = s.execute("appearance.favorite", &json!({"look": {"name": "Shop blue", "color": [20, 40, 200]}, "favorite": true})).unwrap();
    assert_eq!((&look["kind"], &look["look"]), (&json!("appearance"), &favorite_look["look"]), "the Appearance panel's own star, by its look");
    let gone = s.execute("library.entry.favorite", &json!({"entry": "user.gone/material-x", "favorite": false})).unwrap();
    assert_eq!(gone, json!({"entry": "user.gone/material-x", "kind": null, "favorite": false}), "any star can go");
    for (p, why) in [
        (json!({"entry": "user.gone/material-x", "favorite": true}), "can't be starred"),
        (json!({"entry": "user.shop/material-nothing", "favorite": true}), "can't be starred"),
        (json!({"entry": "Shop steel", "favorite": true}), "<library id>/<entry id>"),
        (json!({"entry": steel}), "favorite"),
    ] {
        let e = s.execute("library.entry.favorite", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{p}: {e}");
    }
    let full = (0..MAX_FAVORITES).map(|i| format!("user.shop/material-{i}")).collect();
    s.library_picks = Arc::new(Picks { favorites: full, ..Default::default() });
    let e = s.execute("library.entry.favorite", &json!({"entry": steel, "favorite": true})).unwrap_err().to_string();
    assert!(e.contains("at most 256"), "{e}");
    assert!(s.execute("library.entry.favorite", &json!({"entry": blue, "favorite": true})).is_ok(), "a look's star is the Render library's");
    assert!(Arc::ptr_eq(&doc, &s.doc), "a star changes nothing in the design");

    s.library_picks = Arc::new(Picks { favorites: [steel.as_str().unwrap().to_string()].into(), ..Default::default() });
    let listed = s.execute("library.entry.list", &json!({"library": "user.shop"})).unwrap();
    let marked: Vec<(Value, Value)> = listed["entries"].as_array().unwrap().iter().map(|e| (e["id"].clone(), e["favorite"].clone())).collect();
    assert!(marked.contains(&(steel.clone(), json!(true))) && marked.contains(&(blue.clone(), Value::Null)), "{marked:?}");
}

/// `library.entry.picks` lists every kept pick with whether it can be used now, the same words as
/// `library.entry.status`: one whose place is gone, whose entry was removed or whose library is
/// still being read is listed with why, never left out.
#[test]
fn library_entry_picks_lists_every_pick_with_its_state() {
    use solidcraft_io::library::{Picks, Place, PlaceRow};
    let mut shop = shop("sc-picks-list");
    let (steel, blue, folder) = (shop.steel.clone(), shop.blue.clone(), shop.folder.clone());
    let s = &mut shop.s;
    let id = |v: &Value| v["entry"].as_str().unwrap().to_string();
    let favorites = [id(&steel), "user.gone/material-x".to_string()].into();
    let recent = [id(&blue), id(&steel)].into();
    s.library_picks = Arc::new(Picks { favorites, recent });
    let state = |p: &Value| (p["entry"].clone(), p["state"].clone());
    let picks = s.execute("library.entry.picks", &json!({})).unwrap();
    let favorites: Vec<_> = picks["favorites"].as_array().unwrap().iter().map(state).collect();
    assert_eq!(favorites, [(json!("user.gone/material-x"), json!("library_not_listed")), (steel["entry"].clone(), json!("usable"))]);
    assert_eq!((&picks["favorites"][1]["kind"], &picks["favorites"][1]["name"]), (&json!("material"), &json!("Shop steel")));
    assert!(picks["favorites"][0]["why"].is_string(), "{picks}");
    assert_eq!(picks["recent"][0]["entry"], blue["entry"], "newest first");

    s.execute("library.entry.remove", &json!({"entry": steel["entry"], "revision": steel["revision"]})).unwrap();
    let picks = s.execute("library.entry.picks", &json!({})).unwrap();
    assert_eq!(picks["favorites"][1]["state"], json!("entry_missing"));
    s.libraries = Arc::clone(&with_places(vec![PlaceRow { place: Place::Library(folder), read_only: false }]).libraries);
    let picks = s.execute("library.entry.picks", &json!({})).unwrap();
    let recent: Vec<_> = picks["recent"].as_array().unwrap().iter().map(state).collect();
    assert_eq!(recent, [(blue["entry"].clone(), json!("library_unavailable")), (steel["entry"].clone(), json!("library_unavailable"))]);
    assert!(s.execute("library.entry.picks", &json!({"extra": 1})).is_err());
}

/// `appearance.assign` finds a look of the kept local library by its name or entry ID, as the
/// built-in library's (#23643); a name two of its looks share is refused, not guessed.
#[test]
fn assign_finds_a_kept_library_look_by_name_and_refuses_a_shared_name() {
    let look = |name: &str, color| Definition::Appearance(LibraryLook { name: name.into(), color, opacity: 1.0, pbr: None });
    let mut c = catalog();
    for (name, color) in [("PETG Orange", [240, 120, 20]), ("Twin", [10, 20, 30]), ("Twin", [30, 20, 10])] {
        c.entries.push(Entry::new("user.test", look(name, color), Provenance::default()).unwrap());
    }
    let file = File::new();
    file.write(&c);
    let mut s = session();
    let body = "Body1";
    let assign = |s: &mut Session, appearance: &str| s.execute("appearance.assign", &json!({"bodies":[body],"appearance":appearance}));

    // Without a kept library the name is unknown, as before.
    let unknown = assign(&mut s, "PETG Orange").unwrap_err().to_string();
    assert!(unknown.contains("no appearance `PETG Orange` in the library"), "{unknown}");

    s.appearance_library = Some(file.0.clone());
    let reply = assign(&mut s, "PETG Orange").unwrap();
    assert_eq!(reply["appearance"]["name"], "PETG Orange", "{reply}");
    assert_eq!(reply["appearance"]["color"], "#f07814", "{reply}");
    let oak = c.entries.iter().find(|e| e.definition.name() == "Warm oak colour").unwrap();
    let reply = assign(&mut s, &oak.id).unwrap();
    assert_eq!(reply["appearance"]["name"], "Warm oak colour", "an entry ID selects its look: {reply}");
    // A material's name is not a look.
    assert!(assign(&mut s, "Timber density").is_err());

    let before = s.doc.clone();
    let shared = assign(&mut s, "Twin").unwrap_err().to_string();
    let twins: Vec<_> = c.entries.iter().filter(|e| e.definition.name() == "Twin").map(|e| e.id.clone()).collect();
    assert!(shared.contains("2 looks") && twins.iter().all(|id| shared.contains(id.as_str())), "{shared}");
    assert!(Arc::ptr_eq(&before, &s.doc), "a refused name changes nothing");
    let twin = assign(&mut s, &twins[1]).unwrap();
    assert_eq!(twin["appearance"]["color"], "#1e140a", "one of the twins by its entry ID: {twin}");

    // A kept library that no longer reads says so.
    s.appearance_library = Some(format!("{}.missing", file.0));
    let gone = assign(&mut s, "PETG Orange").unwrap_err().to_string();
    assert!(gone.contains("could not be read"), "{gone}");
}

#[test]
fn a_material_name_the_library_cannot_carry_is_refused_when_the_material_is_made() {
    let file = File::new();
    let mut s = session();
    // A control character, or more than 128 bytes (100 two-byte letters), would be kept by the
    // design and then stop `library.export` for the whole design.
    for name in ["Oak\u{7}wood", "Oak\nwood", &"é".repeat(100)] {
        assert!(s.execute("material.create", &json!({"name":name,"density_g_cm3":0.7})).is_err(), "{name:?}");
    }
    s.execute("material.create", &json!({"name":"Shopwood","density_g_cm3":0.7})).unwrap();
    assert!(s.execute("material.edit", &json!({"material":"Shopwood","name":"Shop\u{7}wood"})).is_err());
    s.execute("library.export", &json!({"path":file.0})).unwrap();
}

#[test]
fn appearance_assign_refuses_non_string_appearance_without_clearing_existing_look() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"body_name": "Block", "length": 10, "width": 10, "height": 10})).unwrap();
    s.execute("appearance.assign", &json!({"bodies": ["Block"], "color": "#2040c0"})).unwrap();
    let before = s.doc.appearances.bodies.get("Block").cloned();
    assert!(before.is_some(), "initial look should be assigned");

    for bad_appearance in [json!({"color": "#2f353d", "opacity": 1}), json!(42), json!(true)] {
        let err = s.execute("appearance.assign", &json!({"bodies": ["Block"], "appearance": bad_appearance})).unwrap_err().to_string();
        assert!(err.contains("preset name string") && err.contains("top-level keys"), "{err}");
        assert_eq!(s.doc.appearances.bodies.get("Block").cloned(), before, "refused call must not clear existing look");
    }
}

/// #38826: `pbr` takes all three values or none, and the text of each command that lists them says so.
#[test]
fn a_command_that_lists_the_pbr_values_says_all_three_are_required() {
    let listing: Vec<_> = crate::cmd::command_specs().into_iter().filter(|c| c.params.contains("pbr?: {")).collect();
    assert!(listing.iter().any(|c| c.id == "appearance.assign") && listing.iter().any(|c| c.id == "material.create"));
    for c in listing {
        assert!(c.params.contains("dielectric_ior:1..3} (all three required"), "{}", c.id);
    }
}
