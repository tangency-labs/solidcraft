//! Round-trip: build a model, export it to every schema version, parse it
//! back and check that classification, properties, quantities, materials,
//! georeferencing and geometry survive.

use solidcraft_ifc as ifc;
use solidcraft_ifc::ids::IdGen;
use solidcraft_ifc::{
    Building, ColdFormedProfile, Element, ElementClass, ElementQuantities, ExportElement, ExportInput, Extrusion, Georeference, IfcModel, IfcVersion,
    Layer, LayerSet, Material, Mesh, Opening, PValue, Placement, ProfileKind, Storey, export_ifc, import_ifc,
};

fn sample_model() -> IfcModel {
    let mut ids = IdGen::new(0xBEEF);
    let mut m = IfcModel::default();
    m.project.name = "Steel house".into();
    m.project.author = Some("A. Builder".into());
    // The structure with identities of its own: project, site, two
    // buildings, a storey in each.
    let mut structure = IdGen::new(0x5EED);
    m.project.global_id = Some(structure.next_id());
    m.site.global_id = Some(structure.next_id());
    m.site.name = "Parcela 12".into();
    m.buildings = vec![
        Building { global_id: Some(structure.next_id()), name: "Dům".into() },
        Building { global_id: Some(structure.next_id()), name: "Garáž".into() },
    ];
    m.georef = Some(Georeference {
        epsg: 5514,
        eastings_m: -743000.25,
        northings_m: -1043500.5,
        orthogonal_height_m: 291.3,
        rotation_deg: 12.5,
        scale: 1.0,
        site_latitude_deg: Some(50.087465),
        site_longitude_deg: Some(14.421254),
        site_elevation_m: Some(291.3),
    });
    m.storeys.push(Storey { global_id: Some(structure.next_id()), ..Storey::new("1NP", 0.0) });
    m.storeys.push(Storey { global_id: Some(structure.next_id()), ..Storey::new("2NP", 2800.0) });
    m.storeys.push(Storey { global_id: Some(structure.next_id()), building: 1, ..Storey::new("Garáž 1NP", -150.0) });
    m.layer_sets.push(LayerSet {
        name: "Obvodová stěna".into(),
        layers: vec![
            Layer { material: "OSB".into(), thickness_mm: 15.0 },
            Layer { material: "S350GD+Z275".into(), thickness_mm: 150.0 },
            Layer { material: "Sádrokarton".into(), thickness_mm: 12.5 },
        ],
    });
    m.materials.push(Material { name: "S350GD+Z275".into(), category: Some("steel".into()), density_kg_m3: Some(7850.0), look: None });

    let mut stud = Element::new(ids.next_id(), "Stud-01", ElementClass::Member);
    stud.predefined_type = Some("STUD".into());
    stud.storey = Some("1NP".into());
    stud.material = Some("S350GD+Z275".into());
    stud.profile = Some(ColdFormedProfile {
        name: "C150/1.5".into(),
        kind: ProfileKind::C,
        web_depth_mm: 150.0,
        flange_width_mm: 50.0,
        lip_mm: 15.0,
        thickness_mm: 1.5,
    });
    stud.pset_mut("Pset_MemberCommon").set("IsExternal", PValue::Bool(false));
    stud.pset_mut("Pset_MemberCommon").set("Reference", PValue::Text("C150".into()));
    stud.quantities =
        Some(ElementQuantities { length_mm: Some(2700.0), area_mm2: Some(405_000.0), volume_mm3: Some(1_093_500.0), mass_g: Some(8584.0) });
    m.upsert_element(stud);

    let mut wall = Element::new(ids.next_id(), "Wall-A", ElementClass::Wall);
    wall.storey = Some("2NP".into());
    wall.layer_set = Some("Obvodová stěna".into());
    // A doorway in the wall with its door, and a panel the wall is made of.
    let mut door = Element::new(ids.next_id(), "Door-1", ElementClass::Door);
    door.storey = Some("2NP".into());
    wall.openings.push(Opening { global_id: ids.next_id(), name: "Doorway".into(), filled_by: Some(door.global_id.clone()) });
    wall.openings.push(Opening { global_id: ids.next_id(), name: "Niche".into(), filled_by: None });
    let mut panel = Element::new(ids.next_id(), "Panel-1", ElementClass::Part);
    panel.parent = Some(wall.global_id.clone());
    let mut shed = Element::new(ids.next_id(), "Shed column", ElementClass::Column);
    shed.storey = Some("Garáž 1NP".into());
    m.upsert_element(wall);
    m.upsert_element(door);
    m.upsert_element(panel);
    m.upsert_element(shed);
    m
}

fn sample_geometry() -> Vec<ExportElement> {
    vec![
        ExportElement {
            source: "Stud-01".into(),
            extrusion: Some(Extrusion {
                profile: vec![[0.0, 0.0], [50.0, 0.0], [50.0, 150.0], [0.0, 150.0]],
                // A web opening, as framing members have.
                holes: vec![vec![[10.0, 50.0], [40.0, 50.0], [40.0, 100.0], [10.0, 100.0]]],
                analytic_rings: Vec::new(),
                depth_mm: 2700.0,
                direction: [0.0, 0.0, 1.0],
                placement: Placement { origin: [100.0, 200.0, 0.0], ..Default::default() },
            }),
            meshes: Vec::new(),
            ..Default::default()
        },
        ExportElement {
            source: "Wall-A".into(),
            extrusion: None,
            meshes: vec![Mesh::new(vec![[0.0, 0.0, 0.0], [1000.0, 0.0, 0.0], [1000.0, 0.0, 2800.0], [0.0, 0.0, 2800.0]], vec![[0, 1, 2], [0, 2, 3]])],
            ..Default::default()
        },
    ]
}

fn roundtrip(version: IfcVersion) -> ifc::ImportedModel {
    let model = sample_model();
    let text =
        export_ifc(&ExportInput { model: &model, geometry: sample_geometry(), version, file_name: "test.ifc".into() }).expect("valid IFC fixture");
    let file = ifc::step::parse(&text).unwrap();
    for st in file.of_type("IFCBUILDINGSTOREY") {
        let z = model.storey_named(st.attr(2).as_str().unwrap()).unwrap().elevation_mm;
        if version == IfcVersion::Ifc4x3 {
            assert_eq!(st.attr(9), &ifc::step::StepValue::Null);
            let placement = file.deref(st.attr(5)).unwrap();
            let axes = file.deref(placement.attr(1)).unwrap();
            let point = file.deref(axes.attr(0)).unwrap();
            assert_eq!(point.attr(0).as_list().unwrap()[2].as_f64(), Some(z));
        } else {
            assert_eq!(st.attr(9).as_f64(), Some(z));
        }
    }
    import_ifc(&text).expect("exported file parses")
}

#[test]
fn predefined_types_use_the_target_schema_enum_without_losing_custom_names() {
    let cases = [
        (ElementClass::Slab, "IFCSLAB", "FLOOR", 8, [Some("FLOOR"); 3]),
        (ElementClass::Roof, "IFCROOF", "GABLE_ROOF", 8, [Some("GABLE_ROOF"); 3]),
        (ElementClass::Covering, "IFCCOVERING", "MOLDING", 8, [Some("USERDEFINED"), Some("MOLDING"), Some("MOLDING")]),
        (ElementClass::Slab, "IFCSLAB", "TRACKSLAB", 8, [Some("USERDEFINED"), Some("USERDEFINED"), Some("TRACKSLAB")]),
        (ElementClass::Window, "IFCWINDOW", "SKYLIGHT", 10, [None, Some("SKYLIGHT"), Some("SKYLIGHT")]),
        (ElementClass::Slab, "IFCSLAB", "WINDOW", 8, [Some("USERDEFINED"); 3]),
    ];
    for (schema, version) in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3].into_iter().enumerate() {
        for (class, entity_name, predefined, index, expected) in cases {
            let mut model = IfcModel::default();
            let mut element = Element::new(IdGen::new(77).next_id(), "typed", class);
            element.predefined_type = Some(predefined.into());
            model.upsert_element(element);
            let text =
                export_ifc(&ExportInput { model: &model, geometry: Vec::new(), version, file_name: "typed.ifc".into() }).expect("valid IFC fixture");
            let step = ifc::step::parse(&text).unwrap();
            let entity = step.entities.values().find(|e| e.name == entity_name).unwrap();
            assert_eq!(entity.attrs.get(index).and_then(ifc::step::StepValue::as_enum), expected[schema], "{version:?} {predefined}");
            let imported = import_ifc(&text).unwrap();
            assert_eq!(imported.model.elements[0].predefined_type.as_deref(), Some(predefined), "{version:?} {predefined}");
        }
    }
}

#[test]
fn named_quantities_survive_all_schemas_without_summary_relabelling() {
    use ifc::{Quantity, QuantitySet, QuantityValue::*};
    let quantities =
        |values: &[(&str, ifc::QuantityValue)]| values.iter().map(|(name, value)| Quantity { name: (*name).into(), value: *value }).collect();
    let mut model = IfcModel::default();
    let mut element = Element::new(IdGen::new(81).next_id(), "measured", ElementClass::Wall);
    element.quantities = Some(ElementQuantities { volume_mm3: Some(999.0), ..Default::default() });
    element.quantity_sets = vec![
        QuantitySet {
            name: "Qto_WallBaseQuantities".into(),
            quantities: quantities(&[
                ("GrossVolume", VolumeMm3(20e9)),
                ("NetVolume", VolumeMm3(16e9)),
                ("GrossArea", AreaMm2(2e6)),
                ("Height", LengthMm(2400.0)),
                ("GrossWeight", MassG(1000.0)),
                ("Count", Count(3.0)),
                ("EquivalentCount", Count(2.5)),
                ("LargeCount", Count(2f64.powi(63))),
            ]),
        },
        QuantitySet { name: "OtherQuantities".into(), quantities: quantities(&[("GrossVolume", VolumeMm3(3e9))]) },
    ];
    model.upsert_element(element);
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let text =
            export_ifc(&ExportInput { model: &model, geometry: Vec::new(), version, file_name: "quantities.ifc".into() }).expect("valid IFC fixture");
        let imported = import_ifc(&text).unwrap();
        assert_eq!(imported.model.elements[0].quantity_sets, model.elements[0].quantity_sets, "{version:?}");
        let step = ifc::step::parse(&text).unwrap();
        for set in step.of_type("IFCELEMENTQUANTITY") {
            match set.attr(2).as_str().unwrap() {
                "Qto_WallBaseQuantities" => assert_eq!(set.attr(4).as_str(), Some("BaseQuantities")),
                "OtherQuantities" => assert_eq!(set.attr(4), &ifc::step::StepValue::Null),
                name => panic!("unexpected quantity set {name}"),
            }
        }
        if version == IfcVersion::Ifc4x3 {
            let count = step.entities.values().find(|e| e.name == "IFCQUANTITYCOUNT").unwrap();
            assert_eq!(count.attrs.get(3), Some(&ifc::step::StepValue::Integer(3)));
            assert_eq!(step.of_type("IFCQUANTITYNUMBER").count(), 2);
        }
    }
}

#[test]
fn successive_exports_keep_root_ids_unique_in_every_schema() {
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        for mut model in [IfcModel::default(), sample_model()] {
            for _ in 0..3 {
                let text = export_ifc(&ExportInput { model: &model, geometry: Vec::new(), version, file_name: "again.ifc".into() })
                    .expect("valid IFC fixture");
                let parsed = ifc::step::parse(&text).unwrap();
                let mut seen = std::collections::HashSet::new();
                for entity in parsed.entities.values() {
                    if let Some(id) = entity.attr(0).as_str().and_then(ifc::GlobalId::parse) {
                        assert!(seen.insert(id), "duplicate GlobalId in {} #{}", entity.name, entity.id);
                    }
                }
                let back = import_ifc(&text).unwrap();
                if model.project.global_id.is_some() {
                    assert_eq!(back.model.project.global_id, model.project.global_id);
                    assert_eq!(back.model.site.global_id, model.site.global_id);
                }
                model = back.model;
            }
        }
    }
}

#[test]
fn native_brep_rejects_excessive_reference_and_value_nesting() {
    use ifc::step::{StepEntity, StepValue as V};
    let root = |value| StepEntity { id: 1, name: "MANIFOLD_SOLID_BREP".into(), attrs: vec![V::Str(String::new()), value] };
    let mut entities = vec![root(V::Ref(2))];
    for id in 2..140 {
        entities.push(StepEntity { id, name: "OPEN_SHELL".into(), attrs: vec![V::Str(String::new()), V::List(vec![V::Ref(id + 1)])] });
    }
    entities.push(StepEntity { id: 140, name: "OPEN_SHELL".into(), attrs: vec![V::Str(String::new()), V::List(Vec::new())] });
    let error = ifc::NativeBrep::from_entities(entities).unwrap_err();
    assert!(error.contains("reference levels"), "{error}");
    let nested = (0..140).fold(V::Null, |value, _| V::List(vec![value]));
    let error = ifc::NativeBrep::from_entities(vec![root(nested)]).unwrap_err();
    assert!(error.contains("attribute levels"), "{error}");
}

#[test]
fn distant_meshes_share_one_product_frame_without_moving_in_the_world() {
    let model = sample_model();
    let anchor = [-743_000_250.0, 1_043_500_500.0, 5050.0];
    let panel =
        |z: f64| Mesh::new([[0.0, 0.0, z], [10.0, 0.0, z], [0.0, 20.0, z]].map(|p| [0, 1, 2].map(|k| anchor[k] + p[k])).to_vec(), vec![[0, 1, 2]]);
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let geometry = vec![ExportElement { source: "Wall-A".into(), meshes: vec![panel(0.0), panel(12.0)], ..Default::default() }];
        let text = export_ifc(&ExportInput { model: &model, geometry, version, file_name: "placed.ifc".into() }).expect("valid IFC fixture");
        let file = ifc::step::parse(&text).unwrap();
        let wall = file.of_type("IFCWALL").next().unwrap();
        let placement = file.deref(wall.attr(5)).unwrap();
        let axes = file.deref(placement.attr(1)).unwrap();
        let point = file.deref(axes.attr(0)).unwrap();
        let values = |v: &ifc::step::StepValue| v.as_list().unwrap().iter().map(|n| n.as_f64().unwrap()).collect::<Vec<_>>();
        assert_eq!(values(point.attr(0)), anchor);
        // Check the face vertices, not the origins of other placements such as the storeys'.
        if version == IfcVersion::Ifc2x3 {
            assert!(file.of_type("IFCPOLYLOOP").next().is_some());
        }
        for poly in file.of_type("IFCPOLYLOOP") {
            for vertex in poly.attr(0).as_list().unwrap() {
                assert!(values(file.deref(vertex).unwrap().attr(0)).iter().all(|x| x.abs() <= 20.0));
            }
        }
        for points in file.of_type("IFCCARTESIANPOINTLIST3D") {
            assert!(points.attr(0).as_list().unwrap().iter().all(|p| values(p).iter().all(|x| x.abs() <= 20.0)));
        }
        for set in file.of_type("IFCTRIANGULATEDFACESET") {
            assert_eq!(set.attr(2).as_enum(), Some("F"));
        }
        let back = import_ifc(&text).unwrap();
        let wall = back.elements.iter().find(|el| el.source == "Wall-A").unwrap();
        assert_eq!(wall.geometry.len(), 2);
        for (part, expected) in wall.geometry.iter().zip([panel(0.0), panel(12.0)]) {
            let ifc::ImportedGeometry::Surface(mesh) = part else { panic!("open surface") };
            assert_eq!(mesh.positions().len(), 3);
            assert!(expected.positions().iter().all(|p| mesh.positions().contains(p)));
        }
    }
}

#[test]
fn roundtrip_preserves_the_model_in_every_version() {
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let back = roundtrip(version);
        assert_eq!(back.version, Some(version));
        assert_eq!(back.model.project.name, "Steel house");
        assert_eq!(back.model.storeys.len(), 3);

        // The structure comes back as it went out, identities included.
        let sent = sample_model();
        assert_eq!(back.model.project.global_id, sent.project.global_id, "{version:?}");
        assert_eq!((&back.model.site.name, &back.model.site.global_id), (&sent.site.name, &sent.site.global_id));
        let buildings: Vec<_> = back.model.buildings.iter().map(|b| (b.name.as_str(), b.global_id.clone())).collect();
        assert_eq!(buildings, sent.buildings.iter().map(|b| (b.name.as_str(), b.global_id.clone())).collect::<Vec<_>>());
        for storey in &sent.storeys {
            let read = back.model.storey_named(&storey.name).unwrap_or_else(|| panic!("{} in {version:?}", storey.name));
            assert_eq!((read.global_id.clone(), read.building), (storey.global_id.clone(), storey.building));
            assert!((read.elevation_mm - storey.elevation_mm).abs() < 1e-9);
        }
        assert_eq!(back.model.element_by_source("Shed column").unwrap().storey.as_deref(), Some("Garáž 1NP"));
        // A wall's openings, what fills them, its parts and its layers.
        let wall = back.model.element_by_source("Wall-A").unwrap();
        let sent_wall = sent.element_by_source("Wall-A").unwrap();
        assert_eq!(wall.openings, sent_wall.openings, "{version:?}");
        let panel = back.model.element_by_source("Panel-1").expect("a part is an element");
        assert_eq!(panel.parent.as_ref(), Some(&wall.global_id));
        assert_eq!(panel.storey.as_deref(), Some("2NP"), "a part is on its whole's storey");
        assert_eq!(wall.layer_set.as_deref(), Some("Obvodová stěna"));
        assert_eq!(back.model.layer_sets, sent.layer_sets, "{version:?}");
        assert!(back.model.material_named("OSB").is_some(), "a layer's material is a material of the model");
        assert!(back.issues.is_empty(), "{version:?}: {:?}", back.issues);

        let stud = back.model.element_by_source("Stud-01").expect("stud imported");
        assert_eq!(stud.class, ElementClass::Member);
        assert_eq!(stud.storey.as_deref(), Some("1NP"));
        assert_eq!(stud.material.as_deref(), Some("S350GD+Z275"));
        assert_eq!(stud.predefined_type.as_deref(), Some("STUD"));
        let profile = stud.profile.as_ref().expect("profile survives as pset");
        assert_eq!(profile.kind, ProfileKind::C);
        assert!((profile.web_depth_mm - 150.0).abs() < 1e-9);
        let common = stud.psets.iter().find(|p| p.name == "Pset_MemberCommon").unwrap();
        assert_eq!(common.get("IsExternal"), Some(&PValue::Bool(false)));
        let q = stud.quantities.expect("quantities survive");
        assert!((q.length_mm.unwrap() - 2700.0).abs() < 1e-6);
        assert!((q.mass_g.unwrap() - 8584.0).abs() < 1e-3);
        assert!((q.volume_mm3.unwrap() - 1_093_500.0).abs() < 1.0);

        let wall = back.model.element_by_source("Wall-A").expect("wall imported");
        assert_eq!(wall.class, ElementClass::Wall);
        assert_eq!(wall.storey.as_deref(), Some("2NP"));

        // Georeference survives in every version (IFC2X3 via the site pset).
        let g = back.model.georef.as_ref().expect("georef survives");
        assert_eq!(g.epsg, 5514);
        assert!((g.eastings_m - -743000.25).abs() < 1e-6);
        assert!((g.rotation_deg - 12.5).abs() < 1e-6);
        assert!((g.scale - 1.0).abs() < 1e-9);
        assert!((g.site_latitude_deg.unwrap() - 50.087465).abs() < 1e-5);
        assert!((g.site_elevation_m.unwrap() - 291.3).abs() < 1e-9);

        // Geometry: the stud comes back as an extrusion, the wall as a mesh.
        let stud_geo = back.elements.iter().find(|e| e.source == "Stud-01").and_then(|e| e.geometry.first()).expect("stud geometry");
        match stud_geo {
            ifc::ImportedGeometry::Extrusion(ex) => {
                assert!((ex.depth_mm - 2700.0).abs() < 1e-9);
                assert_eq!(ex.profile.len(), 4);
                assert_eq!(ex.holes.len(), 1, "the web opening survives");
                assert!((ex.placement.origin[0] - 100.0).abs() < 1e-9);
            }
            other => panic!("expected extrusion, got {other:?}"),
        }
        let wall_geo = back.elements.iter().find(|e| e.source == "Wall-A").and_then(|e| e.geometry.first()).expect("wall geometry");
        match wall_geo {
            ifc::ImportedGeometry::Surface(mesh) => {
                assert_eq!(mesh.triangles().len(), 2);
                // Corners shared by the two triangles are one point each.
                assert_eq!(mesh.positions().len(), 4);
                assert_eq!(mesh.bounds(), Some(([0., 0., 0.], [1000., 0., 2800.])), "storey elevation must not move world geometry");
            }
            other => panic!("expected mesh, got {other:?}"),
        }
    }
}

/// A mesh goes out as the flat faces its triangles tile, not as the triangles: a block as six
/// quadrilaterals over its eight corners, a wall with a window as one face with a hole, in
/// every version, and both come back the same shape.
#[test]
fn meshes_are_written_as_the_flat_faces_their_triangles_tile() {
    use ifc::step::parse;

    let (x, y, z) = (1000.0, 200.0, 2800.0);
    let block = Mesh::new(
        (0..8).map(|k| [if k & 1 == 0 { 0.0 } else { x }, if k & 2 == 0 { 0.0 } else { y }, if k & 4 == 0 { 0.0 } else { z }]).collect(),
        vec![[0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6], [0, 1, 5], [0, 5, 4], [2, 6, 7], [2, 7, 3], [0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5]],
    );
    let outline = [[0.0, 0.0], [1000.0, 0.0], [1000.0, 2800.0], [0.0, 2800.0]];
    let window = vec![[300.0, 800.0], [700.0, 800.0], [700.0, 2000.0], [300.0, 2000.0]];
    let (flat, triangles) = ifc::geometry::triangulate(&outline, &[window]);
    let wall = Mesh::new(flat.iter().map(|p| [p[0], 0.0, p[1]]).collect(), triangles);
    let geometry = || {
        vec![
            ExportElement { source: "Shed column".into(), meshes: vec![block.clone()], ..Default::default() },
            ExportElement { source: "Wall-A".into(), meshes: vec![wall.clone()], ..Default::default() },
        ]
    };

    let model = sample_model();
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let text =
            export_ifc(&ExportInput { model: &model, geometry: geometry(), version, file_name: "faces.ifc".into() }).expect("valid IFC fixture");
        let file = parse(&text).expect("exported file parses");
        let count = |name: &str| file.of_type(name).count();
        let lengths = |name: &str| file.of_type(name).map(|e| e.attr(0).as_list().map_or(0, <[_]>::len)).collect::<Vec<_>>();
        if version == IfcVersion::Ifc2x3 {
            assert_eq!((count("IFCFACETEDBREP"), count("IFCSHELLBASEDSURFACEMODEL")), (1, 1));
            assert_eq!((count("IFCFACE"), count("IFCFACEOUTERBOUND"), count("IFCFACEBOUND")), (7, 7, 1));
            assert_eq!(lengths("IFCPOLYLOOP"), vec![4; 8]);
        } else {
            assert_eq!((count("IFCPOLYGONALFACESET"), count("IFCTRIANGULATEDFACESET")), (2, 0), "{version:?}");
            let mut closed: Vec<_> = file.of_type("IFCPOLYGONALFACESET").map(|set| set.attr(1).as_enum()).collect();
            closed.sort();
            assert_eq!(closed, vec![Some("F"), Some("T")], "{version:?}");
            assert_eq!((count("IFCINDEXEDPOLYGONALFACE"), count("IFCINDEXEDPOLYGONALFACEWITHVOIDS")), (6, 1));
            assert_eq!(lengths("IFCCARTESIANPOINTLIST3D"), vec![8, 8]);
        }

        let back = import_ifc(&text).expect("exported file reads");
        let mesh_of = |source: &str, closed: bool| {
            let geometry = &back.elements.iter().find(|e| e.source == source).expect("element").geometry;
            match geometry.as_slice() {
                [ifc::ImportedGeometry::Mesh(mesh)] if closed => mesh.clone(),
                [ifc::ImportedGeometry::Surface(mesh)] if !closed => mesh.clone(),
                other => panic!("{source} in {version:?}: {other:?}"),
            }
        };
        assert!((mesh_of("Shed column", true).volume_mm3() - x * y * z).abs() < 1e-3, "{version:?}");
        assert!((mesh_of("Wall-A", false).area_mm2() - (1000.0 * 2800.0 - 400.0 * 1200.0)).abs() < 1e-3, "{version:?}");
    }
}

/// The written values themselves, as other software reads them (checked with
/// IfcOpenShell): a round trip alone cannot tell, since reader and writer
/// would agree on a shared mistake.
#[test]
fn georeference_is_written_in_map_units() {
    use ifc::step::{StepValue, parse};

    let model = sample_model();
    let export = |version| {
        let text =
            export_ifc(&ExportInput { model: &model, geometry: Vec::new(), version, file_name: "georef.ifc".into() }).expect("valid IFC fixture");
        parse(&text).expect("exported file parses")
    };
    let (sin, cos) = 12.5f64.to_radians().sin_cos();

    let file = export(IfcVersion::Ifc4);
    let conversion = file.of_type("IFCMAPCONVERSION").next().expect("map conversion");
    // Eastings in metres, and Scale takes the model's millimetres to metres.
    assert_eq!(conversion.attr(2).as_f64(), Some(-743000.25));
    assert!((conversion.attr(7).as_f64().unwrap() - 0.001).abs() < 1e-12);
    let map_unit = file.deref(file.deref(conversion.attr(1)).expect("crs").attr(6)).expect("map unit");
    assert_eq!(map_unit.attr(2), &StepValue::Null, "map unit is the plain metre");
    assert_eq!(map_unit.attr(3).as_enum(), Some("METRE"));
    // Grid north seen from the model leans towards +X for a positive rotation.
    let context = file.of_type("IFCGEOMETRICREPRESENTATIONCONTEXT").next().unwrap();
    let north = file.deref(context.attr(5)).expect("true north").attr(0).as_list().unwrap();
    assert!((north[0].as_f64().unwrap() - sin).abs() < 1e-12);
    assert!((north[1].as_f64().unwrap() - cos).abs() < 1e-12);
    // Site elevation is a project length: millimetres.
    let site = file.of_type("IFCSITE").next().unwrap();
    assert!((site.attr(11).as_f64().unwrap() - 291_300.0).abs() < 1e-6);
    // IFC4 allows a change action only together with a modification date.
    let history = file.of_type("IFCOWNERHISTORY").next().unwrap();
    assert_eq!(history.attr(3), &StepValue::Null);

    let file = export(IfcVersion::Ifc2x3);
    let history = file.of_type("IFCOWNERHISTORY").next().unwrap();
    assert_eq!(history.attr(3).as_enum(), Some("ADDED"), "mandatory in IFC2X3");
    // The property sets hang on both the project and the site.
    let project = file.of_type("IFCPROJECT").next().unwrap().id;
    let site = file.of_type("IFCSITE").next().unwrap().id;
    for name in ["ePSet_MapConversion", "ePSet_ProjectedCRS"] {
        let pset = file.of_type("IFCPROPERTYSET").find(|p| p.attr(2).as_str() == Some(name)).unwrap_or_else(|| panic!("{name} written"));
        let rel = file.of_type("IFCRELDEFINESBYPROPERTIES").find(|r| r.attr(5).as_ref_id() == Some(pset.id)).expect("pset is assigned");
        let targets: Vec<u64> = rel.attr(4).as_list().unwrap().iter().filter_map(|v| v.as_ref_id()).collect();
        assert_eq!(targets, vec![project, site]);
    }
}

#[test]
fn conversion_based_map_unit_scales_georeference_values() {
    let text = r#"ISO-10303-21;
HEADER;
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#2= IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#6= IFCUNITASSIGNMENT((#1));
#3= IFCDIMENSIONALEXPONENTS(1,0,0,0,0,0,0);
#4= IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(0.0254),#2);
#5= IFCCONVERSIONBASEDUNIT(#3,.LENGTHUNIT.,'inch',#4);
#7= IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-5,$,$);
#8= IFCPROJECTEDCRS('EPSG:9999',$,$,$,$,$,#5);
#9= IFCMAPCONVERSION(#7,#8,100.,0.,0.,1.,0.,1.);
ENDSEC;
END-ISO-10303-21;
"#;
    let imported = import_ifc(text).expect("file parses");
    let georef = imported.model.georef.expect("map conversion is read");
    assert!((georef.eastings_m - 2.54).abs() < 1e-12);
    assert!((georef.scale - 25.4).abs() < 1e-12);
}

#[test]
fn parametric_c_profile_import_builds_outline_and_profile_hint() {
    // A minimal IFC4 file with a member extruding an IfcCShapeProfileDef.
    let text = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('f','',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCCSHAPEPROFILEDEF(.AREA.,'C150',$,0.150,0.050,0.0015,0.015,$);
#2= IFCCARTESIANPOINT((0.,0.,0.));
#3= IFCAXIS2PLACEMENT3D(#2,$,$);
#4= IFCDIRECTION((0.,0.,1.));
#5= IFCEXTRUDEDAREASOLID(#1,#3,#4,2.7);
#6= IFCSHAPEREPRESENTATION(#99,'Body','SweptSolid',(#5));
#7= IFCPRODUCTDEFINITIONSHAPE($,$,(#6));
#8= IFCLOCALPLACEMENT($,#3);
#9= IFCMEMBER('0000000000000000000001',$,'Stud',$,'STUD',#8,#7,$,.USERDEFINED.);
#10= IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
ENDSEC;
END-ISO-10303-21;
"#;
    let back = import_ifc(text).unwrap();
    assert_eq!(back.model.elements.len(), 1);
    let el = &back.model.elements[0];
    assert_eq!(el.class, ElementClass::Member);
    let p = el.profile.as_ref().expect("profile hint from C shape");
    assert_eq!(p.kind, ProfileKind::C);
    assert!((p.web_depth_mm - 150.0).abs() < 1e-9);
    assert!((p.thickness_mm - 1.5).abs() < 1e-9);
    match back.elements[0].geometry.first().expect("geometry") {
        ifc::ImportedGeometry::Extrusion(ex) => {
            assert!((ex.depth_mm - 2700.0).abs() < 1e-9);
            assert_eq!(ex.profile.len(), 12);
        }
        other => panic!("expected extrusion, got {other:?}"),
    }
}

/// Framing exports reuse one stud shape and stretch it along its length for
/// the shorter pieces (a non-uniform mapped item). The stretch belongs in
/// the extrusion's depth, not ignored.
#[test]
fn a_stretched_mapped_shape_changes_the_extrusion_depth() {
    let text = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('f','',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#5= IFCUNITASSIGNMENT((#1));
#10= IFCCARTESIANPOINT((0.,0.,0.));
#11= IFCAXIS2PLACEMENT3D(#10,$,$);
#12= IFCLOCALPLACEMENT($,#11);
#13= IFCDIRECTION((0.,0.,1.));
#22= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,50.,150.);
#23= IFCEXTRUDEDAREASOLID(#22,#11,#13,2700.);
#31= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#23));
#40= IFCREPRESENTATIONMAP(#11,#31);
#41= IFCCARTESIANPOINT((600.,0.,100.));
#42= IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM($,$,#41,1.,$,1.,0.5);
#43= IFCMAPPEDITEM(#40,#42);
#44= IFCSHAPEREPRESENTATION($,'Body','MappedRepresentation',(#43));
#45= IFCPRODUCTDEFINITIONSHAPE($,$,(#44));
#46= IFCMEMBER('0000000000000000000001',$,'Cripple',$,$,#12,#45,$,$);
ENDSEC;
END-ISO-10303-21;
"#;
    let back = import_ifc(text).unwrap();
    assert!(back.issues.is_empty(), "{:?}", back.issues);
    match back.elements[0].geometry.as_slice() {
        [ifc::ImportedGeometry::Extrusion(ex)] => {
            assert!((ex.depth_mm - 1350.0).abs() < 1e-9, "half the mapped stud");
            assert_eq!(ex.placement.origin, [600.0, 0.0, 100.0]);
            let widest = ex.profile.iter().map(|p| p[0]).fold(f64::MIN, f64::max);
            assert!((widest - 25.0).abs() < 1e-9, "the section keeps its size");
        }
        other => panic!("expected one extrusion, got {other:?}"),
    }
}

/// The same exports also place shapes with their X and Y axes swapped: a
/// mirror, which a rigid placement cannot hold. The solid must still land
/// where the transformation puts it.
#[test]
fn a_mirrored_mapped_shape_lands_where_the_transformation_puts_it() {
    let text = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('f','',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#5= IFCUNITASSIGNMENT((#1));
#10= IFCCARTESIANPOINT((0.,0.,0.));
#11= IFCAXIS2PLACEMENT3D(#10,$,$);
#12= IFCLOCALPLACEMENT($,#11);
#13= IFCDIRECTION((0.,0.,1.));
#20= IFCCARTESIANPOINT((25.,75.));
#21= IFCAXIS2PLACEMENT2D(#20,$);
#22= IFCRECTANGLEPROFILEDEF(.AREA.,$,#21,50.,150.);
#23= IFCEXTRUDEDAREASOLID(#22,#11,#13,2700.);
#31= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#23));
#40= IFCREPRESENTATIONMAP(#11,#31);
#41= IFCCARTESIANPOINT((1000.,0.,0.));
#42= IFCDIRECTION((0.,1.,0.));
#43= IFCDIRECTION((1.,0.,0.));
#44= IFCCARTESIANTRANSFORMATIONOPERATOR3D(#42,#43,#41,1.,#13);
#45= IFCMAPPEDITEM(#40,#44);
#46= IFCSHAPEREPRESENTATION($,'Body','MappedRepresentation',(#45));
#47= IFCPRODUCTDEFINITIONSHAPE($,$,(#46));
#48= IFCMEMBER('0000000000000000000001',$,'Stud',$,$,#12,#47,$,$);
ENDSEC;
END-ISO-10303-21;
"#;
    let back = import_ifc(text).unwrap();
    assert!(back.issues.is_empty(), "{:?}", back.issues);
    let [ifc::ImportedGeometry::Extrusion(ex)] = back.elements[0].geometry.as_slice() else {
        panic!("expected one extrusion");
    };
    // The 50 x 150 section from (0, 0) to (50, 150) comes out with X and Y
    // swapped, 1000 along X: X from 1000 to 1150, Y from 0 to 50.
    let corners: Vec<[f64; 3]> = ex.profile.iter().map(|p| ex.placement.transform_point([p[0], p[1], 0.0])).collect();
    let span = |i: usize| {
        let values = corners.iter().map(|c| c[i]);
        (values.clone().fold(f64::MAX, f64::min), values.fold(f64::MIN, f64::max))
    };
    let ((x0, x1), (y0, y1)) = (span(0), span(1));
    assert!((x0 - 1000.0).abs() < 1e-9 && (x1 - 1150.0).abs() < 1e-9, "x {x0}..{x1}");
    assert!(y0.abs() < 1e-9 && (y1 - 50.0).abs() < 1e-9, "y {y0}..{y1}");
    assert!((ex.depth_mm - 2700.0).abs() < 1e-9);
}

/// What real exports do that hand-made files do not: imperial units, a
/// profile drawn off its origin, several solids in one body representation
/// next to an axis curve, and element types this importer has no class for.
#[test]
fn real_world_conventions_are_read_as_other_software_reads_them() {
    let text = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('f','',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);
#2= IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(0.0254),#1);
#3= IFCDIMENSIONALEXPONENTS(1,0,0,0,0,0,0);
#4= IFCCONVERSIONBASEDUNIT(#3,.LENGTHUNIT.,'inch',#2);
#5= IFCUNITASSIGNMENT((#4));
#10= IFCCARTESIANPOINT((0.,0.,0.));
#11= IFCAXIS2PLACEMENT3D(#10,$,$);
#12= IFCLOCALPLACEMENT($,#11);
#13= IFCDIRECTION((0.,0.,1.));
#20= IFCCARTESIANPOINT((10.,0.));
#21= IFCAXIS2PLACEMENT2D(#20,$);
#22= IFCRECTANGLEPROFILEDEF(.AREA.,$,#21,20.,4.);
#23= IFCEXTRUDEDAREASOLID(#22,#11,#13,100.);
#24= IFCCARTESIANPOINT((0.,50.,0.));
#25= IFCAXIS2PLACEMENT3D(#24,$,$);
#26= IFCEXTRUDEDAREASOLID(#22,#25,#13,100.);
#27= IFCPOLYLINE((#10,#24));
#30= IFCSHAPEREPRESENTATION($,'Axis','Curve2D',(#27));
#31= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#23,#26));
#32= IFCPRODUCTDEFINITIONSHAPE($,$,(#30,#31));
#33= IFCMEMBER('0000000000000000000001',$,'Studs',$,$,#12,#32,$,$);
#40= IFCBUILDINGSTOREY('0000000000000000000002',$,'L1',$,$,$,$,$,.ELEMENT.,0.);
#41= IFCWINDOW('0000000000000000000003',$,'W',$,$,#12,$,$,$,$,$,$,$);
#42= IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000004',$,$,$,(#33,#41),#40);
ENDSEC;
END-ISO-10303-21;
"#;
    let back = import_ifc(text).unwrap();
    assert_eq!(back.model.elements.len(), 2, "the member and the window");
    assert_eq!(back.model.elements[1].class, ElementClass::Window);

    // Both solids of the body, and nothing from the axis curve.
    let solids: Vec<&Extrusion> = back.elements[0]
        .geometry
        .iter()
        .map(|g| match g {
            ifc::ImportedGeometry::Extrusion(ex) => ex,
            other => panic!("expected extrusion, got {other:?}"),
        })
        .collect();
    assert_eq!(solids.len(), 2);

    // Inches: 100 in deep, the second solid 50 in along Y.
    assert!((solids[0].depth_mm - 2540.0).abs() < 1e-9);
    assert!((solids[1].placement.origin[1] - 1270.0).abs() < 1e-9);
    // The 20 x 4 in rectangle sits about (10, 0) in: X from 0 to 20 in.
    let xs: Vec<f64> = solids[0].profile.iter().map(|p| p[0]).collect();
    let (low, high) = (xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max));
    assert!(low.abs() < 1e-9 && (high - 508.0).abs() < 1e-9, "x from {low} to {high}");

    // What was left out is said, and the axis is not reported as a failure.
    // The axis curve is not part of the body, so nothing is reported for it.
    assert!(back.issues.is_empty(), "{:?}", back.issues);
    assert!(!back.issues.iter().any(|i| i.contains("IFCPOLYLINE")), "{:?}", back.issues);
}

#[test]
fn equal_storey_names_in_two_buildings_keep_each_element_in_its_own_building() {
    let id = |n: u32| format!("'{n:0>22}'");
    let text = format!(
        "ISO-10303-21;
HEADER;
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCPROJECT({},$,'P',$,$,$,$,$,#3);
#2= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#3= IFCUNITASSIGNMENT((#2));
#4= IFCSITE({},$,'Site',$,$,$,$,$,.ELEMENT.,$,$,$,$,$);
#5= IFCBUILDING({},$,'House',$,$,$,$,$,.ELEMENT.,$,$,$);
#6= IFCBUILDING({},$,'Garage',$,$,$,$,$,.ELEMENT.,$,$,$);
#7= IFCBUILDINGSTOREY({},$,'L1',$,$,$,$,$,.ELEMENT.,0.);
#8= IFCBUILDINGSTOREY({},$,'L1',$,$,$,$,$,.ELEMENT.,0.);
#9= IFCRELAGGREGATES({},$,$,$,#1,(#4));
#10= IFCRELAGGREGATES({},$,$,$,#4,(#5,#6));
#11= IFCRELAGGREGATES({},$,$,$,#5,(#7));
#12= IFCRELAGGREGATES({},$,$,$,#6,(#8));
#13= IFCCOLUMN({},$,'House column',$,$,$,$,$,$);
#14= IFCCOLUMN({},$,'Garage column',$,$,$,$,$,$);
#15= IFCRELCONTAINEDINSPATIALSTRUCTURE({},$,$,$,(#13),#7);
#16= IFCRELCONTAINEDINSPATIALSTRUCTURE({},$,$,$,(#14),#8);
ENDSEC;
END-ISO-10303-21;
",
        id(1),
        id(2),
        id(3),
        id(4),
        id(5),
        id(6),
        id(7),
        id(8),
        id(9),
        id(10),
        id(11),
        id(12),
        id(13),
        id(14)
    );
    let in_building = |model: &IfcModel, column: &str| {
        let element = model.elements.iter().find(|e| e.name == column).unwrap();
        let storey = model.storey_named(element.storey.as_deref().unwrap()).unwrap();
        (model.buildings[storey.building].name.clone(), storey.global_id.clone())
    };
    let first = import_ifc(&text).unwrap().model;
    let expected = [in_building(&first, "House column"), in_building(&first, "Garage column")];
    assert_eq!((expected[0].0.as_str(), expected[1].0.as_str()), ("House", "Garage"));
    assert_ne!(expected[0].1, expected[1].1);
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let text = export_ifc(&ExportInput { model: &first, geometry: Vec::new(), version, file_name: "two.ifc".into() }).unwrap();
        let back = import_ifc(&text).unwrap().model;
        assert_eq!([in_building(&back, "House column"), in_building(&back, "Garage column")], expected, "{version:?}");
    }
}

/// Two build-ups of one name are two build-ups: the second keeps its own layers under a name
/// of its own, and walls that share a definition, or one of the same layers, share the name.
#[test]
fn layer_sets_of_one_name_keep_their_own_layers() {
    let text = "ISO-10303-21;
HEADER;
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,$,#3);
#2= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#3= IFCUNITASSIGNMENT((#2));
#4= IFCSITE('0000000000000000000002',$,'Site',$,$,$,$,$,.ELEMENT.,$,$,$,$,$);
#5= IFCBUILDING('0000000000000000000003',$,'House',$,$,$,$,$,.ELEMENT.,$,$,$);
#6= IFCBUILDINGSTOREY('0000000000000000000004',$,'L1',$,$,$,$,$,.ELEMENT.,0.);
#7= IFCRELAGGREGATES('0000000000000000000005',$,$,$,#1,(#4));
#8= IFCRELAGGREGATES('0000000000000000000006',$,$,$,#4,(#5));
#9= IFCRELAGGREGATES('0000000000000000000007',$,$,$,#5,(#6));
#10= IFCWALL('0000000000000000000008',$,'Thin',$,$,$,$,$,$);
#11= IFCWALL('0000000000000000000009',$,'Thick',$,$,$,$,$,$);
#12= IFCWALL('0000000000000000000010',$,'Thin too',$,$,$,$,$,$);
#13= IFCWALL('0000000000000000000011',$,'Thin again',$,$,$,$,$,$);
#14= IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000012',$,$,$,(#10,#11,#12,#13),#6);
#20= IFCMATERIAL('Beton',$,$);
#21= IFCMATERIALLAYER(#20,100.,$,$,$,$,$);
#22= IFCMATERIALLAYERSET((#21),'External',$);
#23= IFCMATERIALLAYERSETUSAGE(#22,.AXIS2.,.POSITIVE.,0.,$);
#24= IFCRELASSOCIATESMATERIAL('0000000000000000000013',$,$,$,(#10,#12),#23);
#25= IFCMATERIALLAYER(#20,200.,$,$,$,$,$);
#26= IFCMATERIALLAYERSET((#25),'External',$);
#27= IFCRELASSOCIATESMATERIAL('0000000000000000000014',$,$,$,(#11),#26);
#28= IFCMATERIALLAYER(#20,100.,$,$,$,$,$);
#29= IFCMATERIALLAYERSET((#28),'External',$);
#30= IFCRELASSOCIATESMATERIAL('0000000000000000000015',$,$,$,(#13),#29);
ENDSEC;
END-ISO-10303-21;
";
    let layers_of = |model: &IfcModel, wall: &str| {
        let name = model.elements.iter().find(|e| e.name == wall).unwrap().layer_set.clone().unwrap();
        let thickness: Vec<f64> = model.layer_set_named(&name).unwrap().layers.iter().map(|l| l.thickness_mm).collect();
        (name, thickness)
    };
    let walls = ["Thin", "Thick", "Thin too", "Thin again"];
    let first = import_ifc(text).unwrap().model;
    let read: Vec<(String, Vec<f64>)> = walls.iter().map(|w| layers_of(&first, w)).collect();
    let external = |name: &str, mm: f64| (name.to_string(), vec![mm]);
    assert_eq!(read, [external("External", 100.0), external("External-2", 200.0), external("External", 100.0), external("External", 100.0)]);
    assert_eq!(first.layer_sets.len(), 2, "{:?}", first.layer_sets);
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let text = export_ifc(&ExportInput { model: &first, geometry: Vec::new(), version, file_name: "layers.ifc".into() }).unwrap();
        let back = import_ifc(&text).unwrap().model;
        assert_eq!(walls.iter().map(|w| layers_of(&back, w)).collect::<Vec<_>>(), read, "{version:?}");
        assert_eq!(back.layer_sets.len(), 2, "{version:?}: {:?}", back.layer_sets);
    }
}
