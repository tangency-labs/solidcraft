//! Classes, text encoding, curved profiles and face-based shapes.

use solidcraft_ifc::ids::IdGen;
use solidcraft_ifc::step::{StepEntity, StepValue, entity_line, parse};
use solidcraft_ifc::{
    Element, ElementClass, ExportBrep, ExportElement, ExportInput, Extrusion, IfcModel, IfcVersion, ImportedGeometry, Mesh, NativeBrep, PValue,
    Storey, export_ifc, import_ifc,
};

fn model_of(classes: &[ElementClass]) -> IfcModel {
    let mut ids = IdGen::new(11);
    let mut model = IfcModel::default();
    model.storeys.push(Storey::new("1NP", 0.0));
    for class in classes {
        let mut element = Element::new(ids.next_id(), format!("{}-1", class.as_snake()), *class);
        element.storey = Some("1NP".into());
        element.material = Some("Steel".into());
        element.pset_mut("Pset_Common").set("Reference", PValue::Text("R".into()));
        model.upsert_element(element);
    }
    model
}

fn box_of(source: &str, x: f64) -> ExportElement {
    ExportElement {
        source: source.into(),
        extrusion: Some(Extrusion {
            profile: vec![[0.0, 0.0], [50.0, 0.0], [50.0, 150.0], [0.0, 150.0]],
            holes: Vec::new(),
            analytic_rings: Vec::new(),
            depth_mm: 2700.0,
            direction: [0.0, 0.0, 1.0],
            placement: solidcraft_ifc::Placement { origin: [x, 0.0, 0.0], ..Default::default() },
        }),
        meshes: Vec::new(),
        ..Default::default()
    }
}

#[test]
fn nonfinite_facets_refuse_export_and_name_the_element() {
    let model = model_of(&[ElementClass::Member]);
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., f64::NAN, 0.]], vec![[0, 1, 2]]);
        let geometry = vec![ExportElement { source: "member-1".into(), meshes: vec![mesh], ..Default::default() }];
        let error = export_ifc(&ExportInput { model: &model, geometry, version, file_name: "bad.ifc".into() }).unwrap_err();
        assert!(error.contains("member-1") && error.contains("non-finite facet"), "{error}");
    }
}

#[test]
fn every_class_comes_back_as_itself_in_every_version() {
    let model = model_of(ElementClass::ALL);
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let text =
            export_ifc(&ExportInput { model: &model, geometry: Vec::new(), version, file_name: "classes.ifc".into() }).expect("valid IFC fixture");
        let back = import_ifc(&text).expect("exported file parses");
        assert_eq!(back.model.elements.len(), ElementClass::ALL.len());
        for &class in ElementClass::ALL {
            let source = format!("{}-1", class.as_snake());
            let element = back.model.element_by_source(&source).unwrap_or_else(|| panic!("{source} in {version:?}"));
            // IFC2X3 cannot hold a reinforcing bar without its diameter.
            let expected = match (class, version) {
                (ElementClass::Reinforcement, IfcVersion::Ifc2x3) => ElementClass::Proxy,
                _ => class,
            };
            assert_eq!(element.class, expected, "{source} in {version:?}");
        }
    }
}

#[test]
fn picker_writes_schema_specific_enum_slots_and_user_defined_names() {
    use solidcraft_ifc::catalog::Classification;
    for (schema, name, kind, slot, object_type) in [
        (IfcVersion::Ifc2x3, "IfcRoof", Some("GABLE_ROOF"), 8, None),
        (IfcVersion::Ifc2x3, "IfcElectricDistributionPoint", Some("USERDEFINED"), 8, Some("Meter cabinet")),
        (IfcVersion::Ifc4, "IfcWindow", Some("SKYLIGHT"), 10, None),
        (IfcVersion::Ifc4x3, "IfcPipeSegment", None, 8, None),
    ] {
        let mut model = model_of(&[ElementClass::Wall]);
        model.elements[0].classification = Some(Classification {
            schema,
            entity: name.into(),
            subtype: kind.map(str::to_owned),
            object_type: object_type.map(str::to_owned),
            assigned: true,
            required_attributes: Default::default(),
        });
        let export =
            |m: &IfcModel| export_ifc(&ExportInput { model: m, geometry: Vec::new(), version: schema, file_name: "picker.ifc".into() }).unwrap();
        let text = export(&model);
        let imported = import_ifc(&text).unwrap();
        let second = export(&imported.model);
        for bytes in [&text, &second] {
            let file = parse(bytes).unwrap();
            let upper = name.to_ascii_uppercase();
            let row = file.of_type(&upper).next().unwrap();
            assert_eq!(row.attr(slot).as_enum(), kind, "{schema:?} {name}");
            assert_eq!(row.attr(4).as_str(), object_type);
            if name == "IfcElectricDistributionPoint" {
                assert_eq!(row.attr(9).as_str(), object_type);
            }
        }
    }
}

#[test]
fn class_requirements_are_saved_and_exported_without_faking_geometry_or_relationships() {
    use solidcraft_ifc::catalog::Classification;

    let mut reinforcement = model_of(&[ElementClass::Reinforcement]);
    reinforcement.elements[0].classification = Some(Classification {
        schema: IfcVersion::Ifc2x3,
        entity: "IfcReinforcingBar".into(),
        subtype: Some("MAIN".into()),
        object_type: None,
        assigned: true,
        required_attributes: [("NominalDiameter".into(), 16.0), ("CrossSectionArea".into(), 201.0)].into(),
    });
    let text = export_ifc(&ExportInput { model: &reinforcement, geometry: Vec::new(), version: IfcVersion::Ifc2x3, file_name: "bar.ifc".into() })
        .expect("required bar attributes are present");
    let file = parse(&text).unwrap();
    let bar = file.of_type("IFCREINFORCINGBAR").next().unwrap();
    assert_eq!(bar.attr(9).as_f64(), Some(16.0));
    assert!((bar.attr(10).as_f64().unwrap() - 0.000201).abs() < 1e-12);
    let imported = import_ifc(&text).expect("required bar attributes are imported");
    let imported_bar = imported.model.elements.iter().find(|element| element.name == reinforcement.elements[0].name).unwrap();
    assert_eq!(imported_bar.classification.as_ref().unwrap().required_attributes["NominalDiameter"], 16.0);
    assert_eq!(imported_bar.classification.as_ref().unwrap().required_attributes["CrossSectionArea"], 201.0);
    let cross_schema =
        export_ifc(&ExportInput { model: &reinforcement, geometry: Vec::new(), version: IfcVersion::Ifc4, file_name: "bar-ifc4.ifc".into() })
            .expect("IFC2X3-only required attributes do not invalidate a compatible IFC4 class");
    assert!(parse(&cross_schema).unwrap().of_type("IFCREINFORCINGBAR").next().is_some());
}

#[test]
fn import_only_classes_export_as_their_supertype_with_their_relationships() {
    use solidcraft_ifc::catalog::Classification;
    use solidcraft_ifc::{Layer, LayerSet};

    let layered = |model: &mut IfcModel| {
        model.layer_sets.push(LayerSet { name: "Exterior".into(), layers: vec![Layer { material: "Steel".into(), thickness_mm: 360.0 }] });
        model.elements[0].material = None;
        model.elements[0].layer_set = Some("Exterior".into());
    };
    let export = |model: &IfcModel, version| export_ifc(&ExportInput { model, geometry: Vec::new(), version, file_name: "wall.ifc".into() });
    let layer_set_of = |text: &str| {
        let file = parse(text).unwrap();
        assert!(file.of_type("IFCWALLSTANDARDCASE").next().is_none(), "deprecated or unbacked StandardCase written");
        let wall = file.of_type("IFCWALL").next().unwrap();
        let set = file.of_type("IFCMATERIALLAYERSET").next().unwrap().id;
        assert!(file.of_type("IFCRELASSOCIATESMATERIAL").any(|relation| relation.attr(5).as_ref_id() == Some(set)
            && relation.attr(4).as_list().unwrap().iter().any(|id| id.as_ref_id() == Some(wall.id))));
        wall.attr(8).as_enum().map(str::to_owned)
    };

    // A StandardCase an earlier build assigned needs no SweptSolid or opening to be written.
    let mut assigned = model_of(&[ElementClass::Wall]);
    layered(&mut assigned);
    assigned.elements[0].classification = Some(Classification {
        schema: IfcVersion::Ifc4,
        entity: "IfcWallStandardCase".into(),
        subtype: Some("STANDARD".into()),
        object_type: None,
        assigned: true,
        required_attributes: Default::default(),
    });
    assert_eq!(layer_set_of(&export(&assigned, IfcVersion::Ifc4).expect("written as IfcWall")).as_deref(), Some("STANDARD"));

    // A file's own IFC2X3 IfcWallStandardCase, read and written again unedited.
    let mut plain = model_of(&[ElementClass::Wall]);
    layered(&mut plain);
    let text = export(&plain, IfcVersion::Ifc2x3).unwrap().replace("IFCWALL(", "IFCWALLSTANDARDCASE(");
    let imported = import_ifc(&text).unwrap();
    let wall = imported.model.elements.iter().find(|element| element.name == "wall-1").unwrap();
    let selection = wall.classification.as_ref().unwrap();
    assert_eq!((selection.entity.as_str(), selection.assigned), ("IfcWallStandardCase", false));
    assert_eq!(wall.layer_set.as_deref(), Some("Exterior"));
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        layer_set_of(&export(&imported.model, version).unwrap_or_else(|e| panic!("{version:?}: {e}")));
    }

    let mut assembly = model_of(&[ElementClass::Wall, ElementClass::Member]);
    let parent = assembly.elements[0].global_id.clone();
    assembly.elements[0].classification = Some(Classification {
        schema: IfcVersion::Ifc4,
        entity: "IfcWallElementedCase".into(),
        subtype: Some("ELEMENTEDWALL".into()),
        object_type: None,
        assigned: true,
        required_attributes: Default::default(),
    });
    assembly.elements[1].parent = Some(parent);
    let text = export(&assembly, IfcVersion::Ifc4).expect("an ElementedCase is written as IfcWall with its parts");
    let file = parse(&text).unwrap();
    assert!(file.of_type("IFCWALLELEMENTEDCASE").next().is_none());
    let wall = file.of_type("IFCWALL").next().unwrap();
    assert_eq!(wall.attr(8).as_enum(), Some("ELEMENTEDWALL"));
    let relation = file.of_type("IFCRELAGGREGATES").find(|relation| relation.attr(4).as_ref_id() == Some(wall.id)).unwrap();
    let child_step_id = file.of_type("IFCMEMBER").next().unwrap().id;
    assert!(relation.attr(5).as_list().unwrap().iter().any(|id| id.as_ref_id() == Some(child_step_id)));
}

#[test]
fn standard_pset_properties_export_with_their_ifc_datatypes_and_enumerations() {
    use solidcraft_ifc::catalog::Classification;

    let mut model = model_of(&[ElementClass::Wall]);
    model.elements[0].classification = Some(Classification {
        schema: IfcVersion::Ifc4,
        entity: "IfcWall".into(),
        subtype: None,
        object_type: None,
        assigned: true,
        required_attributes: Default::default(),
    });
    let set = model.elements[0].pset_mut("Pset_WallCommon");
    set.set("FireRating", PValue::Text("REI 60".into()));
    set.set("IsExternal", PValue::Bool(true));
    set.set("Status", PValue::Text("EXISTING".into()));
    let text = export_ifc(&ExportInput { model: &model, geometry: Vec::new(), version: IfcVersion::Ifc4, file_name: "psets.ifc".into() }).unwrap();
    let file = parse(&text).unwrap();
    let single = |name| file.of_type("IFCPROPERTYSINGLEVALUE").find(|property| property.attr(0).as_str() == Some(name)).unwrap();
    assert!(matches!(single("FireRating").attr(2), StepValue::Typed(kind, value) if kind == "IFCLABEL" && value.as_str() == Some("REI 60")));
    assert!(matches!(single("IsExternal").attr(2), StepValue::Typed(kind, value) if kind == "IFCBOOLEAN" && value.as_enum() == Some("T")));
    let status = file.of_type("IFCPROPERTYENUMERATEDVALUE").find(|property| property.attr(0).as_str() == Some("Status")).unwrap();
    let status_values = status.attr(2).as_list().unwrap();
    assert!(matches!(&status_values[0], StepValue::Typed(kind, value) if kind == "IFCLABEL" && value.as_str() == Some("EXISTING")));
    let enumeration = file.deref(status.attr(3)).unwrap();
    assert_eq!(enumeration.attr(0).as_str(), Some("PEnum_ElementStatus"));
    assert!(
        enumeration.attr(1).as_list().unwrap().iter().any(|value| matches!(value, StepValue::Typed(_, inner) if inner.as_str() == Some("EXISTING")))
    );
}

#[test]
fn imported_standard_property_values_export_in_every_schema() {
    use solidcraft_ifc::catalog::Classification;

    // Archicad writes IFCCOUNTMEASURE(17.), read as an integer; IfcCountMeasure is a NUMBER in
    // IFC2X3 and IFC4 but an INTEGER in IFC4X3. A value no standard type holds keeps its own type.
    let mut model = model_of(&[ElementClass::Stair]);
    model.elements[0].classification = Some(Classification {
        schema: IfcVersion::Ifc2x3,
        entity: "IfcStair".into(),
        subtype: None,
        object_type: None,
        assigned: false,
        required_attributes: Default::default(),
    });
    let set = model.elements[0].pset_mut("Pset_StairCommon");
    set.set("NumberOfRiser", PValue::Integer(17));
    set.set("NumberOfTreads", PValue::Real(16.0));
    set.set("RiserHeight", PValue::Text("170 – 175".into()));
    set.set("Status", PValue::Text("Existing".into()));
    let label = |text: &str| StepValue::Typed("IFCLABEL".into(), Box::new(StepValue::Str(text.into())));
    for (version, riser, treads) in [
        (IfcVersion::Ifc2x3, StepValue::Real(17.0), StepValue::Real(16.0)),
        (IfcVersion::Ifc4, StepValue::Real(17.0), StepValue::Real(16.0)),
        (IfcVersion::Ifc4x3, StepValue::Integer(17), StepValue::Integer(16)),
    ] {
        let text = export_ifc(&ExportInput { model: &model, geometry: Vec::new(), version, file_name: "stair.ifc".into() })
            .unwrap_or_else(|error| panic!("{version:?}: {error}"));
        let file = parse(&text).unwrap();
        let value = |name| file.of_type("IFCPROPERTYSINGLEVALUE").find(|property| property.attr(0).as_str() == Some(name)).unwrap().attr(2).clone();
        assert_eq!(value("NumberOfRiser"), StepValue::Typed("IFCCOUNTMEASURE".into(), Box::new(riser)), "{version:?}");
        assert_eq!(value("NumberOfTreads"), StepValue::Typed("IFCCOUNTMEASURE".into(), Box::new(treads)), "{version:?}");
        assert_eq!(value("RiserHeight"), label("170 – 175"), "{version:?}");
        assert_eq!(value("Status"), label("Existing"), "{version:?}");
    }
}

#[test]
fn ifc2x3_uses_open_surface_models_for_open_meshes_and_breps_for_closed_parts() {
    use solidcraft_ifc::step::parse;

    let model = model_of(&[ElementClass::Member]);
    let closed_cube = Mesh::new(
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]],
        vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]],
    );
    let open_quad = Mesh::new(vec![[2.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 1.0, 0.0], [2.0, 1.0, 0.0]], vec![[0, 1, 2], [0, 2, 3]]);
    let text = export_ifc(&ExportInput {
        model: &model,
        geometry: vec![ExportElement { source: "member-1".into(), extrusion: None, meshes: vec![closed_cube, open_quad], ..Default::default() }],
        version: IfcVersion::Ifc2x3,
        file_name: "mesh.ifc".into(),
    })
    .expect("valid IFC fixture");

    let file = parse(&text).expect("exported file parses");
    let representations: Vec<_> = file.of_type("IFCSHAPEREPRESENTATION").filter(|rep| rep.attr(1).as_str() == Some("Body")).collect();
    assert_eq!(representations.len(), 1);
    assert_eq!(representations[0].attr(2).as_str(), Some("SurfaceModel"));
    let items = representations[0].attr(3).as_list().unwrap();
    let kinds: Vec<_> = items.iter().map(|item| file.deref(item).unwrap().name.as_str()).collect();
    assert_eq!(kinds, ["IFCFACETEDBREP", "IFCSHELLBASEDSURFACEMODEL"]);
    assert_eq!(file.of_type("IFCCLOSEDSHELL").count(), 1);
    let surface = file.of_type("IFCSHELLBASEDSURFACEMODEL").next().expect("open mesh has a surface model");
    let shell_id = surface.attr(0).as_list().unwrap()[0].as_ref_id().unwrap();
    assert_eq!(file.get(shell_id).unwrap().name, "IFCOPENSHELL");

    let imported = import_ifc(&text).expect("exported file imports");
    assert!(imported.issues.is_empty(), "{:?}", imported.issues);
    let element = imported.elements.iter().find(|element| element.source == "member-1").unwrap();
    assert_eq!(element.geometry.len(), 2);
    assert!(element.geometry.iter().all(|geometry| matches!(geometry, ImportedGeometry::Mesh(_) | ImportedGeometry::Surface(_))));
}

#[test]
fn native_breps_are_analytic_in_ifc4_and_refused_by_name_in_ifc2x3() {
    let entities = vec![
        StepEntity { id: 1, name: "MANIFOLD_SOLID_BREP".into(), attrs: vec![StepValue::Str("Cylinder".into()), StepValue::Ref(2)] },
        StepEntity { id: 2, name: "CLOSED_SHELL".into(), attrs: vec![StepValue::Str(String::new()), StepValue::List(vec![StepValue::Ref(3)])] },
        StepEntity {
            id: 3,
            name: "ADVANCED_FACE".into(),
            attrs: vec![StepValue::Str(String::new()), StepValue::List(vec![]), StepValue::Ref(4), StepValue::Enum("T".into())],
        },
        StepEntity {
            id: 4,
            name: "CYLINDRICAL_SURFACE".into(),
            attrs: vec![StepValue::Str(String::new()), StepValue::Ref(5), StepValue::Real(25.0)],
        },
        StepEntity {
            id: 5,
            name: "AXIS2_PLACEMENT_3D".into(),
            attrs: vec![StepValue::Str(String::new()), StepValue::Ref(6), StepValue::Null, StepValue::Null],
        },
        StepEntity {
            id: 6,
            name: "CARTESIAN_POINT".into(),
            attrs: vec![StepValue::Str(String::new()), StepValue::List(vec![StepValue::Real(0.0), StepValue::Real(0.0), StepValue::Real(0.0)])],
        },
    ];
    let brep = NativeBrep::from_entities(entities).expect("native B-rep graph");
    let model = model_of(&[ElementClass::Member]);
    let geometry = vec![ExportElement { source: "member-1".into(), breps: vec![ExportBrep { body_index: 0, brep }], ..Default::default() }];
    let error = export_ifc(&ExportInput { model: &model, geometry: geometry.clone(), version: IfcVersion::Ifc2x3, file_name: "brep.ifc".into() })
        .expect_err("IFC2X3 cannot write a native B-rep");
    assert!(error.contains("member-1") && error.contains("IFC2X3"), "{error}");
    let text =
        export_ifc(&ExportInput { model: &model, geometry, version: IfcVersion::Ifc4, file_name: "brep.ifc".into() }).expect("valid IFC fixture");

    let file = parse(&text).expect("exported IFC parses");
    assert_eq!(file.of_type("IFCADVANCEDBREP").count(), 1);
    assert_eq!(file.of_type("IFCCYLINDRICALSURFACE").count(), 1);
    assert_eq!(file.of_type("IFCTRIANGULATEDFACESET").count(), 0);
    assert_eq!(file.of_type("IFCADVANCEDBREP").next().unwrap().attrs.len(), 1);
    assert_eq!(file.of_type("IFCCARTESIANPOINT").next().unwrap().attrs.len(), 1);
}

#[test]
fn unsupported_product_placements_are_reported_without_geometry() {
    let text = r#"ISO-10303-21;
HEADER;
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#2= IFCUNITASSIGNMENT((#1));
#3= IFCCARTESIANPOINT((10.,20.,30.));
#4= IFCAXIS2PLACEMENT3D(#3,$,$);
#5= IFCDIRECTION((0.,0.,1.));
#6= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,100.,100.);
#7= IFCEXTRUDEDAREASOLID(#6,#4,#5,100.);
#8= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#7));
#9= IFCPRODUCTDEFINITIONSHAPE($,$,(#8));
#10= IFCLINEARPLACEMENT($,$);
#11= IFCGRIDPLACEMENT($,$);
#12= IFCBUILDINGELEMENTPROXY('0000000000000000000001',$,'Linear',$,$,#10,#9,$,$);
#13= IFCBUILDINGELEMENTPROXY('0000000000000000000002',$,'Grid',$,$,#11,#9,$,$);
ENDSEC;
END-ISO-10303-21;
"#;
    let imported = import_ifc(text).expect("file parses");
    assert_eq!(imported.elements.len(), 2);
    for element in &imported.elements {
        assert!(element.geometry.is_empty(), "unsupported placements must not silently use the origin");
        assert!(element.incomplete);
    }
    assert!(imported.issues.iter().any(|issue| issue.contains("IFCLINEARPLACEMENT is not supported")));
    assert!(imported.issues.iter().any(|issue| issue.contains("IFCGRIDPLACEMENT is not supported")));
}

#[test]
fn text_outside_ascii_is_read_and_written_in_step_encoding() {
    let file = parse(
        "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
         #1= IFCWALL('g',$,'St\\X2\\011B\\X0\\na \\S\\C\\X\\E9 a\\\\b');\nENDSEC;\nEND-ISO-10303-21;\n",
    )
    .unwrap();
    let wall = file.get(1).unwrap();
    // \X2\ is UTF-16, \S\ and \X\ are ISO 8859-1, \\ is one backslash.
    assert_eq!(wall.attr(2).as_str(), Some("Stěna Ãé a\\b"));
    // Written back, everything outside ASCII is encoded again.
    let line = entity_line(wall);
    assert!(line.is_ascii(), "{line}");
    let again = parse(&format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n{line}\nENDSEC;\nEND-ISO-10303-21;\n")).unwrap();
    assert_eq!(again.get(1).unwrap().attr(2).as_str(), Some("Stěna Ãé a\\b"));
}

/// A slab outlined by lines and a quarter-circle arc, with a round hole,
/// lying on a plane tilted out of the horizontal; and a box given as a
/// polygonal face set with a concave face.
#[test]
fn curved_profiles_with_voids_and_face_sets_are_read() {
    let text = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('f','',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#2= IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);
#3= IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.0174532925199433),#2);
#4= IFCDIMENSIONALEXPONENTS(0,0,0,0,0,0,0);
#5= IFCCONVERSIONBASEDUNIT(#4,.PLANEANGLEUNIT.,'degree',#3);
#6= IFCUNITASSIGNMENT((#1,#5));
#10= IFCCARTESIANPOINT((0.,0.,0.));
#11= IFCAXIS2PLACEMENT3D(#10,$,$);
#12= IFCLOCALPLACEMENT($,#11);
#13= IFCDIRECTION((0.,0.,1.));
#20= IFCCARTESIANPOINT((0.,0.));
#21= IFCCARTESIANPOINT((1000.,0.));
#22= IFCCARTESIANPOINT((1000.,500.));
#23= IFCCARTESIANPOINT((500.,1000.));
#24= IFCCARTESIANPOINT((0.,1000.));
#25= IFCPOLYLINE((#20,#21,#22));
#26= IFCCARTESIANPOINT((500.,500.));
#27= IFCAXIS2PLACEMENT2D(#26,$);
#28= IFCCIRCLE(#27,500.);
#29= IFCTRIMMEDCURVE(#28,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(90.)),.T.,.PARAMETER.);
#30= IFCPOLYLINE((#23,#24,#20));
#31= IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#25);
#32= IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#29);
#33= IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#30);
#34= IFCCOMPOSITECURVE((#31,#32,#33),.F.);
#35= IFCCARTESIANPOINT((300.,300.));
#36= IFCAXIS2PLACEMENT2D(#35,$);
#37= IFCCIRCLE(#36,100.);
#38= IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,$,#34,(#37));
#40= IFCDIRECTION((1.,0.,0.));
#41= IFCDIRECTION((0.,1.,0.));
#42= IFCAXIS2PLACEMENT3D(#10,#40,#41);
#43= IFCEXTRUDEDAREASOLID(#38,#42,#13,200.);
#44= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#43));
#45= IFCPRODUCTDEFINITIONSHAPE($,$,(#44));
#46= IFCSLAB('0000000000000000000001',$,'Slab',$,$,#12,#45,$,$);
#50= IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(200.,0.,0.),(200.,100.,0.),(100.,100.,0.),(100.,200.,0.),(0.,200.,0.),(0.,0.,50.),(200.,0.,50.),(200.,100.,50.),(100.,100.,50.),(100.,200.,50.),(0.,200.,50.)));
#51= IFCINDEXEDPOLYGONALFACE((6,5,4,3,2,1));
#52= IFCINDEXEDPOLYGONALFACE((7,8,9,10,11,12));
#53= IFCINDEXEDPOLYGONALFACE((1,2,8,7));
#54= IFCINDEXEDPOLYGONALFACE((2,3,9,8));
#55= IFCINDEXEDPOLYGONALFACE((3,4,10,9));
#56= IFCINDEXEDPOLYGONALFACE((4,5,11,10));
#57= IFCINDEXEDPOLYGONALFACE((5,6,12,11));
#58= IFCINDEXEDPOLYGONALFACE((6,1,7,12));
#59= IFCPOLYGONALFACESET(#50,.T.,(#51,#52,#53,#54,#55,#56,#57,#58),$);
#60= IFCSHAPEREPRESENTATION($,'Body','Tessellation',(#59));
#61= IFCPRODUCTDEFINITIONSHAPE($,$,(#60));
#62= IFCFURNITURE('0000000000000000000002',$,'Desk',$,$,#12,#61,$,$);
ENDSEC;
END-ISO-10303-21;
"#;
    let back = import_ifc(text).unwrap();
    assert!(back.issues.is_empty(), "{:?}", back.issues);
    assert!(back.elements.iter().all(|e| !e.incomplete));

    let [ImportedGeometry::Extrusion(slab)] = back.elements[0].geometry.as_slice() else {
        panic!("expected one extrusion");
    };
    // A 1000 mm square with one corner rounded at 500 mm, less a 100 mm hole.
    let corner = 500.0 * 500.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    let expected = (1_000_000.0 - corner - std::f64::consts::PI * 100.0 * 100.0) * 200.0;
    assert!((slab.volume_mm3() / expected - 1.0).abs() < 0.005, "{} vs {expected}", slab.volume_mm3());
    assert_eq!(slab.holes.len(), 1);
    // The profile plane is turned so that its normal is the world X axis.
    assert!((slab.placement.z_axis[0] - 1.0).abs() < 1e-9);
    assert_eq!(slab.is_straight(), Some(false));

    assert_eq!(back.model.elements[1].class, ElementClass::Furniture);
    let [ImportedGeometry::Mesh(desk)] = back.elements[1].geometry.as_slice() else {
        panic!("expected one mesh");
    };
    assert_eq!(desk.positions().len(), 12, "corners are shared between faces");
    // An L-shaped prism: 30 000 mm2 by 50 mm, closed and facing outwards.
    let volume: f64 = desk
        .triangles()
        .iter()
        .map(|t| {
            let [a, b, c] = [0, 1, 2].map(|i| desk.positions()[t[i] as usize]);
            (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0])) / 6.0
        })
        .sum();
    assert!((volume - 1_500_000.0).abs() < 1e-6, "{volume}");
}

#[test]
fn a_door_opening_comes_with_its_wall() {
    let text = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('f','',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#6= IFCUNITASSIGNMENT((#1));
#10= IFCCARTESIANPOINT((0.,0.,0.));
#11= IFCAXIS2PLACEMENT3D(#10,$,$);
#12= IFCLOCALPLACEMENT($,#11);
#13= IFCDIRECTION((0.,0.,1.));
#22= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,4000.,200.);
#23= IFCEXTRUDEDAREASOLID(#22,#11,#13,2700.);
#24= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#23));
#25= IFCPRODUCTDEFINITIONSHAPE($,$,(#24));
#26= IFCWALL('0000000000000000000001',$,'Wall',$,$,#12,#25,$,$);
#32= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,900.,200.);
#33= IFCEXTRUDEDAREASOLID(#32,#11,#13,2100.);
#34= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#33));
#35= IFCPRODUCTDEFINITIONSHAPE($,$,(#34));
#36= IFCOPENINGELEMENT('0000000000000000000002',$,'Door opening',$,$,#12,#35,$,$);
#37= IFCRELVOIDSELEMENT('0000000000000000000003',$,$,$,#26,#36);
ENDSEC;
END-ISO-10303-21;
"#;
    let back = import_ifc(text).unwrap();
    assert_eq!(back.model.elements.len(), 1, "the opening is not an element of its own");
    assert_eq!(back.elements[0].openings.len(), 1);
    assert!((back.elements[0].openings[0].depth_mm - 2100.0).abs() < 1e-9);
}

#[test]
fn a_layer_written_as_the_wall_less_other_bodies_is_worked_out_and_has_its_walls_openings() {
    // As ArchiCAD writes a built-up wall: the wall itself has no body, its
    // layers are its parts, and each is a solid with others taken away
    // one after another. Here six: five slices off one end, and a wedge
    // (a mesh, no box) off a top corner. The doorway is the wall's.
    let text = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('f','',(''),(''),'','','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#6= IFCUNITASSIGNMENT((#1));
#10= IFCCARTESIANPOINT((0.,0.,0.));
#11= IFCAXIS2PLACEMENT3D(#10,$,$);
#12= IFCLOCALPLACEMENT($,#11);
#13= IFCDIRECTION((0.,0.,1.));
#22= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,4000.,200.);
#23= IFCEXTRUDEDAREASOLID(#22,#11,#13,3000.);
#30= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,100.,400.);
#41= IFCCARTESIANPOINT((-1950.,0.,0.));
#42= IFCCARTESIANPOINT((-1850.,0.,0.));
#43= IFCCARTESIANPOINT((-1750.,0.,0.));
#44= IFCCARTESIANPOINT((-1650.,0.,0.));
#45= IFCCARTESIANPOINT((-1550.,0.,0.));
#46= IFCAXIS2PLACEMENT3D(#41,$,$);
#47= IFCAXIS2PLACEMENT3D(#42,$,$);
#48= IFCAXIS2PLACEMENT3D(#43,$,$);
#49= IFCAXIS2PLACEMENT3D(#44,$,$);
#50= IFCAXIS2PLACEMENT3D(#45,$,$);
#51= IFCEXTRUDEDAREASOLID(#30,#46,#13,3000.);
#52= IFCEXTRUDEDAREASOLID(#30,#47,#13,3000.);
#53= IFCEXTRUDEDAREASOLID(#30,#48,#13,3000.);
#54= IFCEXTRUDEDAREASOLID(#30,#49,#13,3000.);
#55= IFCEXTRUDEDAREASOLID(#30,#50,#13,3000.);
#56= IFCCARTESIANPOINTLIST3D(((2000.,-200.,3000.),(1000.,-200.,3000.),(2000.,-200.,2000.),(2000.,200.,3000.),(1000.,200.,3000.),(2000.,200.,2000.)));
#57= IFCTRIANGULATEDFACESET(#56,$,.T.,((1,2,3),(4,6,5),(1,4,5),(1,5,2),(2,5,6),(2,6,3),(3,6,4),(3,4,1)),$);
#60= IFCBOOLEANRESULT(.DIFFERENCE.,#23,#51);
#61= IFCBOOLEANRESULT(.DIFFERENCE.,#60,#52);
#62= IFCBOOLEANRESULT(.DIFFERENCE.,#61,#53);
#63= IFCBOOLEANRESULT(.DIFFERENCE.,#62,#54);
#64= IFCBOOLEANRESULT(.DIFFERENCE.,#63,#55);
#65= IFCBOOLEANRESULT(.DIFFERENCE.,#64,#57);
#70= IFCSHAPEREPRESENTATION($,'Body','CSG',(#65));
#71= IFCPRODUCTDEFINITIONSHAPE($,$,(#70));
#72= IFCBUILDINGELEMENTPART('0000000000000000000002',$,'Layer',$,$,#12,#71,$);
#80= IFCWALL('0000000000000000000001',$,'Wall',$,$,#12,$,$,$);
#81= IFCRELAGGREGATES('0000000000000000000003',$,$,$,#80,(#72));
#32= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,900.,200.);
#33= IFCEXTRUDEDAREASOLID(#32,#11,#13,2100.);
#34= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#33));
#35= IFCPRODUCTDEFINITIONSHAPE($,$,(#34));
#36= IFCOPENINGELEMENT('0000000000000000000004',$,'Doorway',$,$,#12,#35,$,$);
#37= IFCRELVOIDSELEMENT('0000000000000000000005',$,$,$,#80,#36);
ENDSEC;
END-ISO-10303-21;
"#;
    let back = import_ifc(text).unwrap();
    assert_eq!(back.issues, Vec::<String>::new());
    let at = |name: &str| back.model.elements.iter().position(|e| e.name == name).unwrap();
    let (wall, layer) = (at("Wall"), at("Layer"));
    assert!(back.elements[wall].geometry.is_empty() && !back.elements[wall].incomplete, "the wall is its layers");
    assert!(!back.elements[layer].incomplete);
    // Boolean operands have already been subtracted from this item's geometry. Only the
    // inherited doorway remains an element-wide opening.
    assert!(!back.elements[layer].geometry.is_empty());
    assert_eq!((back.model.elements[wall].openings.len(), back.model.elements[layer].openings.len()), (1, 0));
    assert_eq!(back.elements[layer].openings.len(), 1);
    let built = solidcraft_ifc::build(text).unwrap();
    let mut issues = Vec::new();
    let left = built.bodies[0].shape.mesh("Layer", &mut issues);
    assert!(left.is_closed() && issues.is_empty(), "{issues:?}");
    // The wall less 500 off its end, less the wedge within its thickness, less the doorway.
    let want = (4000.0 - 500.0) * 200.0 * 3000.0 - 1000.0 * 1000.0 / 2.0 * 200.0 - 900.0 * 200.0 * 2100.0;
    assert!((left.volume_mm3() - want).abs() < 1.0, "{} against {want}", left.volume_mm3());
    let (low, high) = left.bounds().unwrap();
    assert!((low[0] + 1500.0).abs() < 1e-6 && (high[0] - 2000.0).abs() < 1e-6, "{low:?} {high:?}");

    // A body that is no prism is taken away here, as a mesh: the wedge with one corner
    // pulled out of its end's plane.
    let text = text.replace("(1000.,200.,3000.)", "(1000.,300.,3000.)");
    let back = import_ifc(&text).unwrap();
    let [ImportedGeometry::Mesh(left)] = &back.elements[layer].geometry[..] else { panic!("one body, worked out") };
    assert!((left.volume_mm3() - (want + 900.0 * 200.0 * 2100.0)).abs() < 1.0, "{}", left.volume_mm3());
    assert_eq!(back.elements[layer].openings.len(), 1);
}

/// A window of a frame and a pane, and a wall that looks as its material
/// does: looks are written as surface styles and read back the same.
#[test]
fn looks_go_out_as_surface_styles_and_come_back_in_every_version() {
    use solidcraft_ifc::{Look, Material};
    let frame = Look { name: "Dřevo - borovice".into(), rgb: [217, 201, 173], opacity: 1.0 };
    let pane = Look { name: "Sklo".into(), rgb: [133, 173, 250], opacity: 0.3 };
    let concrete = Look { name: String::new(), rgb: [127, 127, 127], opacity: 1.0 };

    let mut model = model_of(&[ElementClass::Window, ElementClass::Wall]);
    model.materials.push(Material { look: Some(concrete.clone()), ..Material::named("Steel") });
    model.elements[0].looks = vec![Some(frame.clone()), Some(pane.clone())];
    let piece = |source: &str, x: f64| box_of(source, x).extrusion.expect("a box").to_mesh().unwrap();
    let geometry = vec![
        ExportElement {
            source: "window-1".into(),
            extrusion: None,
            meshes: vec![piece("window-1", 0.0), piece("window-1", 100.0)],
            ..Default::default()
        },
        ExportElement { source: "wall-1".into(), extrusion: None, meshes: vec![piece("wall-1", 1000.0)], ..Default::default() },
    ];
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let text = export_ifc(&ExportInput { model: &model, geometry: geometry.clone(), version, file_name: "looks.ifc".into() })
            .expect("valid IFC fixture");
        // Only IFC2X3 hangs a style on an item through an assignment.
        assert_eq!(text.contains("IFCPRESENTATIONSTYLEASSIGNMENT"), version == IfcVersion::Ifc2x3, "{version:?}");
        let back = import_ifc(&text).unwrap_or_else(|e| panic!("{version:?}: {e}"));
        let at = |source: &str| back.model.elements.iter().position(|e| e.source == source).unwrap();
        assert_eq!(back.elements[at("window-1")].looks, vec![Some(frame.clone()), Some(pane.clone())], "{version:?}");
        // The wall's look is its material's, and stays the material's.
        assert_eq!(back.elements[at("wall-1")].looks, vec![None], "{version:?}");
        assert_eq!(back.model.material_named("Steel").and_then(|m| m.look.clone()), Some(concrete.clone()), "{version:?}");
        assert_eq!(back.model.material_look(&back.model.elements[at("window-1")]), Some(&concrete), "{version:?}");
    }
}

/// A file as building services models are written: types declared in one relationship, ports
/// joined to each other, a desk standing in a room and a mullion that is a part of a curtain
/// wall. Every element is found, on its storey, and rooms and ports are none.
#[test]
fn elements_are_found_through_rooms_and_wholes_and_ports_are_none() {
    let id = |n: usize| format!("{n:022}");
    let mut data = String::from(
        "#1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,$,#5);\n\
         #2=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
         #5=IFCUNITASSIGNMENT((#2));\n\
         #6=IFCCARTESIANPOINT((0.,0.,0.));\n\
         #7=IFCAXIS2PLACEMENT3D(#6,$,$);\n\
         #8=IFCLOCALPLACEMENT($,#7);\n\
         #9=IFCBUILDINGSTOREY('0000000000000000000002',$,'1NP',$,$,#8,$,$,.ELEMENT.,0.);\n\
         #10=IFCRELAGGREGATES('0000000000000000000003',$,$,$,#1,(#9));\n",
    );
    let points: Vec<String> = (0..400).map(|i| format!("({i}.,0.,{}.)", i % 7)).collect();
    let (mut types, mut windows) = (Vec::new(), Vec::new());
    for i in 0..6 {
        let b = 100 + i * 20;
        data += &format!(
            "#{b}=IFCCARTESIANPOINTLIST3D(({}));\n\
             #{}=IFCTRIANGULATEDFACESET(#{b},$,.T.,((1,2,3)),$);\n\
             #{}=IFCSHAPEREPRESENTATION($,'Body','Tessellation',(#{}));\n\
             #{}=IFCREPRESENTATIONMAP(#7,#{});\n\
             #{}=IFCWINDOWTYPE('{}',$,'Type {i}',$,$,$,(#{}),$,$,.WINDOW.,.SINGLE_PANEL.,$,$);\n\
             #{}=IFCWINDOW('{}',$,'Window {i}',$,$,#8,$,$,$,$,.WINDOW.,.SINGLE_PANEL.,$);\n\
             #{}=IFCRELDEFINESBYTYPE('{}',$,$,$,(#{}),#{});\n",
            points.join(","),
            b + 1,
            b + 2,
            b + 1,
            b + 3,
            b + 2,
            b + 4,
            id(b + 4),
            b + 3,
            b + 5,
            id(b + 5),
            b + 6,
            id(b + 6),
            b + 5,
            b + 4,
        );
        types.push(format!("#{}", b + 4));
        windows.push(format!("#{}", b + 5));
    }
    data += &format!(
        "#900=IFCRELDECLARES('{}',$,$,$,#1,({}));\n\
         #901=IFCRELCONTAINEDINSPATIALSTRUCTURE('{}',$,$,$,({},#50),#9);\n\
         #910=IFCDISTRIBUTIONPORT('{}',$,'{}',$,$,#8,$,.SOURCE.,$,$);\n\
         #911=IFCDISTRIBUTIONPORT('{}',$,'B',$,$,#8,$,.SINK.,$,$);\n\
         #912=IFCRELCONNECTSPORTS('{}',$,$,$,#910,#911,$);\n\
         #50=IFCCURTAINWALL('{}',$,'Facade',$,$,#8,$,$,.NOTDEFINED.);\n\
         #950=IFCSPACE('{}',$,'Room',$,$,#8,$,$,.ELEMENT.,.INTERNAL.,$);\n\
         #951=IFCFURNITURE('{}',$,'Desk',$,$,#8,$,$,.DESK.);\n\
         #952=IFCRELAGGREGATES('{}',$,$,$,#9,(#950));\n\
         #953=IFCRELCONTAINEDINSPATIALSTRUCTURE('{}',$,$,$,(#951),#950);\n\
         #990=IFCMEMBER('{}',$,'Mullion',$,$,#8,$,$,.MULLION.);\n\
         #991=IFCRELAGGREGATES('{}',$,$,$,#50,(#990));\n",
        id(900),
        types.join(","),
        id(901),
        windows.join(","),
        id(910),
        "A".repeat(5000),
        id(911),
        id(912),
        id(50),
        id(950),
        id(951),
        id(952),
        id(953),
        id(990),
        id(991),
    );
    let whole = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    let back = import_ifc(&whole).unwrap();
    assert_eq!(back.model.elements.len(), 9);
    let named = |name: &str| back.model.elements.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("{name} imported"));
    // The desk stands in a room of the storey; the mullion is a part of the wall that is on it.
    assert_eq!((named("Desk").storey.as_deref(), named("Facade").storey.as_deref()), (Some("1NP"), Some("1NP")));
    assert_eq!(named("Mullion").parent.as_ref(), Some(&named("Facade").global_id));
}

#[test]
fn properties_of_several_values_are_kept_as_text() {
    let text = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
        FILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
        #1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,$,#5);\n\
        #2=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #5=IFCUNITASSIGNMENT((#2));\n\
        #6=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #7=IFCAXIS2PLACEMENT3D(#6,$,$);\n\
        #8=IFCLOCALPLACEMENT($,#7);\n\
        #9=IFCBUILDINGSTOREY('0000000000000000000002',$,'1NP',$,$,#8,$,$,.ELEMENT.,0.);\n\
        #10=IFCRELAGGREGATES('0000000000000000000003',$,$,$,#1,(#9));\n\
        #20=IFCDOOR('0000000000000000000004',$,'Door',$,$,#8,$,$,$,$,.DOOR.,$,$);\n\
        #21=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000005',$,$,$,(#20),#9);\n\
        #30=IFCPROPERTYENUMERATEDVALUE('Status',$,(IFCLABEL('NEW')),$);\n\
        #31=IFCPROPERTYENUMERATEDVALUE('Finish',$,(IFCLABEL('PAINT'),IFCLABEL('VARNISH')),$);\n\
        #32=IFCPROPERTYLISTVALUE('Widths',$,(IFCLENGTHMEASURE(800.),IFCLENGTHMEASURE(900.)),$);\n\
        #33=IFCPROPERTYBOUNDEDVALUE('Rating',$,IFCREAL(60.),IFCREAL(30.),$,$);\n\
        #34=IFCPROPERTYTABLEVALUE('Curve',$,$,$,$,$,$,$);\n\
        #35=IFCPROPERTYTABLEVALUE('Curve 2',$,$,$,$,$,$,$);\n\
        #40=IFCPROPERTYSET('0000000000000000000006',$,'Pset_DoorCommon',$,(#30,#31,#32,#33,#34,#35));\n\
        #41=IFCRELDEFINESBYPROPERTIES('0000000000000000000007',$,$,$,(#20),#40);\n\
        ENDSEC;\nEND-ISO-10303-21;\n";
    let back = import_ifc(text).unwrap();
    let pset = &back.model.elements[0].psets[0];
    assert_eq!(pset.get("Status"), Some(&PValue::Text("NEW".into())));
    assert_eq!(pset.get("Finish"), Some(&PValue::Text("PAINT, VARNISH".into())));
    assert_eq!(pset.get("Widths"), Some(&PValue::Text("800 mm, 900 mm".into())));
    assert_eq!(pset.get("Rating"), Some(&PValue::Text("30 – 60".into())));
    let skipped: Vec<&String> = back.issues.iter().filter(|i| i.contains("IFCPROPERTYTABLEVALUE")).collect();
    assert_eq!(skipped.len(), 1, "said once: {:?}", back.issues);
}

#[test]
fn elements_and_storeys_of_one_name_are_told_apart_by_a_number() {
    let text = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
        FILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
        #1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,$,#5);\n\
        #2=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #5=IFCUNITASSIGNMENT((#2));\n\
        #6=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #7=IFCAXIS2PLACEMENT3D(#6,$,$);\n\
        #8=IFCLOCALPLACEMENT($,#7);\n\
        #9=IFCBUILDINGSTOREY('0000000000000000000002',$,'NP',$,$,#8,$,$,.ELEMENT.,0.);\n\
        #11=IFCBUILDINGSTOREY('0000000000000000000003',$,'NP',$,$,#8,$,$,.ELEMENT.,3000.);\n\
        #10=IFCRELAGGREGATES('0000000000000000000004',$,$,$,#1,(#9,#11));\n\
        #20=IFCDOOR('0000000000000000000005',$,'Door',$,$,#8,$,$,$,$,.DOOR.,$,$);\n\
        #22=IFCDOOR('0000000000000000000006',$,'Door',$,$,#8,$,$,$,$,.DOOR.,$,$);\n\
        #24=IFCDOOR('0000000000000000000007',$,'Door-2',$,$,#8,$,$,$,$,.DOOR.,$,$);\n\
        #26=IFCDOOR('0000000000000000000008',$,'Door',$,$,#8,$,$,$,$,.DOOR.,$,$);\n\
        #30=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000009',$,$,$,(#20,#22,#24),#9);\n\
        #31=IFCRELCONTAINEDINSPATIALSTRUCTURE('0000000000000000000010',$,$,$,(#26),#11);\n\
        ENDSEC;\nEND-ISO-10303-21;\n";
    let back = import_ifc(text).unwrap();
    let storeys: Vec<&str> = back.model.storeys.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(storeys, ["NP", "NP-2"]);
    let names: Vec<&str> = back.model.elements.iter().map(|e| e.source.as_str()).collect();
    assert_eq!(names, ["Door", "Door-2", "Door-2-2", "Door-3"]);
    assert_eq!(back.model.elements[3].storey.as_deref(), Some("NP-2"));
}

/// A wall 4000 x 200 x 3000 about the origin, with whatever `more` adds to
/// the file; the wall's body is `#25` unless `more` says otherwise.
fn wall_with(more: &str, shape: &str) -> String {
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('f','',(''),(''),'','','');\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
         #1= IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n#6= IFCUNITASSIGNMENT((#1));\n\
         #10= IFCCARTESIANPOINT((0.,0.,0.));\n#11= IFCAXIS2PLACEMENT3D(#10,$,$);\n#12= IFCLOCALPLACEMENT($,#11);\n#13= IFCDIRECTION((0.,0.,1.));\n\
         #22= IFCRECTANGLEPROFILEDEF(.AREA.,$,$,4000.,200.);\n#23= IFCEXTRUDEDAREASOLID(#22,#11,#13,3000.);\n\
         {more}\n\
         #24= IFCSHAPEREPRESENTATION($,'Body','Clipping',({shape}));\n#25= IFCPRODUCTDEFINITIONSHAPE($,$,(#24));\n\
         #26= IFCWALL('0000000000000000000001',$,'Wall',$,$,#12,#25,$,$);\n\
         ENDSEC;\nEND-ISO-10303-21;\n"
    )
}

fn built_mesh(text: &str) -> Mesh {
    let built = solidcraft_ifc::build(text).unwrap();
    let mut mesh = Mesh::default();
    for body in built.bodies {
        let part = body.shape.mesh(&body.name, &mut Vec::new());
        mesh.append(&part);
    }
    mesh
}

#[test]
fn a_storey_without_elevation_is_measured_in_its_buildings_frame() {
    let text = wall_with(
        "#100=IFCCARTESIANPOINT((12.,34.,56.));\n#101=IFCDIRECTION((0.,1.,0.));\n#102=IFCDIRECTION((1.,0.,0.));\n\
         #103=IFCAXIS2PLACEMENT3D(#100,#101,#102);\n#104=IFCLOCALPLACEMENT($,#103);\n\
         #105=IFCBUILDING('0000000000000000000002',$,'Building',$,$,#104,$,$,.ELEMENT.,$,$,$);\n\
         #106=IFCCARTESIANPOINT((0.,0.,-23.));\n#107=IFCAXIS2PLACEMENT3D(#106,$,$);\n#108=IFCLOCALPLACEMENT(#104,#107);\n\
         #109=IFCBUILDINGSTOREY('0000000000000000000003',$,'Lower',$,$,#108,$,$,.ELEMENT.,$);\n\
         #110=IFCRELAGGREGATES('0000000000000000000004',$,$,$,#105,(#109));",
        "#23",
    );
    let back = import_ifc(&text).unwrap();
    assert!(back.issues.is_empty(), "{:?}", back.issues);
    assert_eq!(back.model.storey_named("Lower").unwrap().elevation_mm, -23.0);
}

#[test]
fn placed_blocks_start_at_the_corner_and_keep_their_enclosed_cut() {
    let text = wall_with(
        "#100=IFCCARTESIANPOINT((4.,2.,1.));\n#101=IFCDIRECTION((0.,1.,0.));\n#102=IFCAXIS2PLACEMENT3D(#100,#13,#101);\n\
         #103=IFCBLOCK(#102,2.,3.,1.);\n#104=IFCCARTESIANPOINT((2.,2.5,1.25));\n#105=IFCAXIS2PLACEMENT3D(#104,$,$);\n\
         #106=IFCBLOCK(#105,0.5,0.5,0.5);\n#107=IFCBOOLEANRESULT(.DIFFERENCE.,#103,#106);\n#108=IFCCSGSOLID(#107);",
        "#108",
    )
    .replace(".MILLI.", "$");
    let built = solidcraft_ifc::build(&text).unwrap();
    assert!(built.issues.is_empty(), "{:?}", built.issues);
    assert_eq!(built.bodies.len(), 1);
    let mesh = built.bodies[0].shape.mesh("Wall", &mut vec![]);
    assert_eq!(mesh.bounds(), Some(([1000., 2000., 1000.], [4000., 4000., 2000.])));
    assert!(solidcraft_ifc::mend::shown_closed(&mesh));
    assert!((mesh.volume_mm3() - 5.875e9).abs() < 1e-4);
    for bad in ["0.", "-2.", "$", "1.E307"] {
        let invalid = text.replace("IFCBLOCK(#102,2.", &format!("IFCBLOCK(#102,{bad}"));
        let imported = import_ifc(&invalid).unwrap();
        assert!(imported.elements[0].geometry.is_empty(), "{bad}");
        assert!(imported.issues.iter().any(|issue| issue.contains("#103 (IFCBLOCK)")), "{bad}: {:?}", imported.issues);
    }
}

#[test]
fn the_selected_projects_units_ignore_other_assignments() {
    let text = wall_with(
        "#90=IFCPROJECT('0000000000000000000090',$,'Project',$,$,$,$,$,#6);\n\
         #91=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#92=IFCUNITASSIGNMENT((#91));",
        "#23",
    );
    let mesh = built_mesh(&text);
    assert!((mesh.volume_mm3() - 4000.0 * 200.0 * 3000.0).abs() < 1e-3);
}

fn notched_cube() -> String {
    wall_with(
        "#100=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,20.,20.);\n#101=IFCEXTRUDEDAREASOLID(#100,#11,#13,20.);\n\
         #102=IFCCARTESIANPOINT((5.,5.,10.));\n#103=IFCAXIS2PLACEMENT3D(#102,$,$);\n\
         #104=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,10.,10.);\n#105=IFCEXTRUDEDAREASOLID(#104,#103,#13,10.);\n\
         #106=IFCBOOLEANRESULT(.DIFFERENCE.,#101,#105);\n#107=IFCEXTRUDEDAREASOLID(#100,#11,#13,10.);\n\
         #108=IFCCARTESIANPOINTLIST2D(((-10.,-10.),(10.,-10.),(10.,0.),(0.,0.),(0.,10.),(-10.,10.)));\n\
         #109=IFCINDEXEDPOLYCURVE(#108,$,.F.);\n#110=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#109);\n\
         #111=IFCCARTESIANPOINT((0.,0.,10.));\n#112=IFCAXIS2PLACEMENT3D(#111,$,$);\n\
         #113=IFCEXTRUDEDAREASOLID(#110,#112,#13,10.);",
        "#106",
    )
}

#[test]
fn cut_fragments_lose_only_their_artificial_interfaces_and_keep_later_openings() {
    let text = notched_cube();
    for (items, area) in [("#106", 2400.), ("#107,#113", 3000.)] {
        let built = solidcraft_ifc::build(&text.replace("'Clipping',(#106)", &format!("'Clipping',({items})"))).unwrap();
        assert!(built.issues.is_empty(), "{items}: {:?}", built.issues);
        assert_eq!(built.bodies.len(), 1);
        let mut issues = Vec::new();
        let mesh = built.bodies[0].shape.mesh("Wall", &mut issues);
        assert!(issues.is_empty(), "{items}: {issues:?}");
        assert!(solidcraft_ifc::mend::shown_closed(&mesh), "{items}");
        assert!((mesh.volume_mm3() - 7000.).abs() < 1e-6, "{items}: {}", mesh.volume_mm3());
        assert!((mesh.area_mm2() - area).abs() < 1e-6, "{items}: {}", mesh.area_mm2());
    }
    let imported = import_ifc(&text).unwrap();
    let opening = Extrusion {
        profile: vec![[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]],
        holes: Vec::new(),
        analytic_rings: Vec::new(),
        depth_mm: 20.,
        direction: [0., 0., 1.],
        placement: solidcraft_ifc::Placement { origin: [-5., -5., 0.], ..Default::default() },
    };
    for as_mesh in [false, true] {
        let mut issues = Vec::new();
        let mesh = if as_mesh {
            solidcraft_ifc::bodies::mesh_with_cutters(&imported.elements[0].geometry, &[], &[opening.to_mesh().unwrap()], "Wall", &mut issues)
        } else {
            solidcraft_ifc::bodies::mesh_with_openings(&imported.elements[0].geometry, std::slice::from_ref(&opening), "Wall", &mut issues)
        };
        assert!(issues.is_empty(), "mesh cutter {as_mesh}: {issues:?}");
        assert!(solidcraft_ifc::mend::shown_closed(&mesh), "mesh cutter {as_mesh}");
        assert!((mesh.volume_mm3() - 6920.).abs() < 1e-6, "mesh cutter {as_mesh}: {}", mesh.volume_mm3());
        assert!((mesh.area_mm2() - 2552.).abs() < 1e-6, "mesh cutter {as_mesh}: {}", mesh.area_mm2());
    }
}

#[test]
fn a_later_cavity_keeps_cut_fragments_together_and_a_filling_sibling_separate() {
    let text = notched_cube()
        .replace(
            "#24= IFCSHAPEREPRESENTATION",
            "#120=IFCCSGSOLID(#106);\n\
             #121=IFCCARTESIANPOINT((-5.,-5.,4.));\n#122=IFCAXIS2PLACEMENT3D(#121,$,$);\n\
             #123=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,2.,2.);\n#124=IFCEXTRUDEDAREASOLID(#123,#122,#13,2.);\n\
             #125=IFCBOOLEANRESULT(.DIFFERENCE.,#120,#124);\n#24= IFCSHAPEREPRESENTATION",
        )
        .replace("'Clipping',(#106)", "'Clipping',(#125,#124)");
    let built = solidcraft_ifc::build(&text).unwrap();
    assert!(built.issues.is_empty(), "{:?}", built.issues);
    assert_eq!(built.bodies.len(), 2);
    assert_eq!(built.model.elements[0].cavity_bodies, ["Wall"]);
    for (body, (area, volume)) in built.bodies.iter().zip([(2424., 6992.), (24., 8.)]) {
        let mut issues = Vec::new();
        let mesh = body.shape.mesh(&body.name, &mut issues);
        assert!(issues.is_empty(), "{issues:?}");
        assert!(solidcraft_ifc::mend::shown_closed(&mesh), "{}", body.name);
        assert!((mesh.area_mm2() - area).abs() < 1e-6, "{}: area {}", body.name, mesh.area_mm2());
        assert!((mesh.volume_mm3() - volume).abs() < 1e-6, "{}: volume {}", body.name, mesh.volume_mm3());
    }
    let imported = import_ifc(&text).unwrap();
    let mut issues = Vec::new();
    let mesh = solidcraft_ifc::bodies::mesh_of(&imported.elements[0].geometry, "Wall", &mut issues);
    assert!(issues.is_empty(), "{issues:?}");
    assert!((mesh.area_mm2() - 2448.).abs() < 1e-6, "{}", mesh.area_mm2());
    assert!((mesh.volume_mm3() - 7000.).abs() < 1e-6, "{}", mesh.volume_mm3());
    let opening = Extrusion {
        profile: vec![[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]],
        holes: Vec::new(),
        analytic_rings: Vec::new(),
        depth_mm: 20.,
        direction: [0., 0., 1.],
        placement: solidcraft_ifc::Placement { origin: [-5., 5., 0.], ..Default::default() },
    };
    for as_mesh in [false, true] {
        let mut issues = Vec::new();
        let mesh = if as_mesh {
            solidcraft_ifc::bodies::mesh_with_cutters(&imported.elements[0].geometry, &[], &[opening.to_mesh().unwrap()], "Wall", &mut issues)
        } else {
            solidcraft_ifc::bodies::mesh_with_openings(&imported.elements[0].geometry, std::slice::from_ref(&opening), "Wall", &mut issues)
        };
        assert!(issues.is_empty(), "mesh cutter {as_mesh}: {issues:?}");
        assert!((mesh.area_mm2() - 2600.).abs() < 1e-6, "mesh cutter {as_mesh}: {}", mesh.area_mm2());
        assert!((mesh.volume_mm3() - 6920.).abs() < 1e-6, "mesh cutter {as_mesh}: {}", mesh.volume_mm3());
    }
}

#[test]
fn mislabeled_face_bounds_are_repaired_only_when_verified_and_are_reported() {
    let text = wall_with(
        "#100=IFCCARTESIANPOINT((0.,0.,0.));\n#101=IFCCARTESIANPOINT((10.,0.,0.));\n\
         #102=IFCCARTESIANPOINT((10.,10.,0.));\n#103=IFCCARTESIANPOINT((0.,10.,0.));\n\
         #104=IFCPOLYLOOP((#100,#101,#102,#103));\n#105=IFCFACEBOUND(#104,.T.);\n\
         #106=IFCCARTESIANPOINT((2.,2.,0.));\n#107=IFCCARTESIANPOINT((4.,2.,0.));\n\
         #108=IFCCARTESIANPOINT((4.,4.,0.));\n#109=IFCCARTESIANPOINT((2.,4.,0.));\n\
         #110=IFCPOLYLOOP((#106,#107,#108,#109));\n#111=IFCFACEOUTERBOUND(#110,.T.);\n\
         #112=IFCFACE((#111,#105));\n#113=IFCOPENSHELL((#112));\n#114=IFCSHELLBASEDSURFACEMODEL((#113));",
        "#114",
    )
    .replace("'Clipping'", "'SurfaceModel'");
    let correct = text.replace("#105=IFCFACEBOUND", "#105=IFCFACEOUTERBOUND").replace("#111=IFCFACEOUTERBOUND", "#111=IFCFACEBOUND");
    for (source, repaired) in [(&correct, false), (&text, true)] {
        let built = solidcraft_ifc::build(source).unwrap();
        assert_eq!(built.bodies.len(), 1, "{:?}", built.issues);
        if repaired {
            assert_eq!(built.issues.len(), 1, "{:?}", built.issues);
            assert!(built.issues[0].contains("mislabeled face outer bound corrected"));
        } else {
            assert!(built.issues.is_empty(), "{:?}", built.issues);
        }
        let mut issues = Vec::new();
        let mesh = built.bodies[0].shape.mesh("Wall", &mut issues);
        assert!(issues.is_empty(), "{issues:?}");
        assert!(!solidcraft_ifc::mend::shown_closed(&mesh));
        assert!((mesh.area_mm2() - 96.).abs() < 1e-6, "{}", mesh.area_mm2());
    }
    let disjoint = text
        .replace("(2.,2.,0.)", "(20.,2.,0.)")
        .replace("(4.,2.,0.)", "(22.,2.,0.)")
        .replace("(4.,4.,0.)", "(22.,4.,0.)")
        .replace("(2.,4.,0.)", "(20.,4.,0.)");
    let refused = solidcraft_ifc::build(&disjoint).unwrap();
    assert!(refused.bodies.is_empty());
    assert_eq!(refused.model.elements.len(), 1);
    assert!(refused.issues.iter().any(|issue| issue.contains("invalid or ambiguous face bounds")), "{:?}", refused.issues);
}

#[test]
fn repaired_boolean_cutter_bounds_keep_their_warning_and_cut_the_correct_volume() {
    let model = model_of(&[ElementClass::Member]);
    let cutter = Extrusion {
        profile: vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]],
        holes: vec![vec![[2., 2.], [4., 2.], [4., 4.], [2., 4.]]],
        analytic_rings: Vec::new(),
        depth_mm: 2.,
        direction: [0., 0., 1.],
        placement: Default::default(),
    };
    let text = export_ifc(&ExportInput {
        model: &model,
        geometry: vec![ExportElement { source: "member-1".into(), meshes: vec![cutter.to_mesh().unwrap()], ..Default::default() }],
        version: IfcVersion::Ifc2x3,
        file_name: "cutter.ifc".into(),
    })
    .unwrap();
    let file = parse(&text).unwrap();
    let representation = file.of_type("IFCSHAPEREPRESENTATION").find(|rep| rep.attr(1).as_str() == Some("Body")).unwrap();
    let cutter_id = representation.attr(3).as_list().unwrap()[0].as_ref_id().unwrap();
    let face = file.of_type("IFCFACE").find(|face| face.attr(0).as_list().unwrap().len() == 2).unwrap();
    let bounds: Vec<_> = face.attr(0).as_list().unwrap().iter().map(|bound| bound.as_ref_id().unwrap()).collect();
    let first = file.entities.keys().max().unwrap() + 1;
    let [point, place, direction, profile, solid, cut] = std::array::from_fn::<_, 6, _>(|i| first + i as u64);
    let additions = format!(
        "#{point}=IFCCARTESIANPOINT((0.,0.,-10.));\n#{place}=IFCAXIS2PLACEMENT3D(#{point},$,$);\n\
         #{direction}=IFCDIRECTION((0.,0.,1.));\n#{profile}=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,40.,40.);\n\
         #{solid}=IFCEXTRUDEDAREASOLID(#{profile},#{place},#{direction},40.);\n\
         #{cut}=IFCBOOLEANRESULT(.DIFFERENCE.,#{solid},#{cutter_id});"
    );
    for repaired in [false, true] {
        let data = file
            .entities
            .values()
            .cloned()
            .map(|mut entity| {
                if entity.id == representation.id {
                    entity.attrs[2] = StepValue::Str("CSG".into());
                    entity.attrs[3] = StepValue::List(vec![StepValue::Ref(cut)]);
                }
                if repaired && bounds.contains(&entity.id) {
                    entity.name = if entity.name == "IFCFACEBOUND" { "IFCFACEOUTERBOUND" } else { "IFCFACEBOUND" }.into();
                }
                entity_line(&entity)
            })
            .collect::<Vec<_>>()
            .join("\n");
        let header = text.split_once("DATA;").unwrap().0;
        let source = format!("{header}DATA;\n{data}\n{additions}\nENDSEC;\nEND-ISO-10303-21;\n");
        let built = solidcraft_ifc::build(&source).unwrap();
        assert_eq!(built.bodies.len(), 1, "repaired {repaired}: {:?}", built.issues);
        assert_eq!(built.issues.len(), usize::from(repaired), "repaired {repaired}: {:?}", built.issues);
        assert!(built.issues.iter().all(|issue| issue.contains("mislabeled face outer bound corrected")), "{:?}", built.issues);
        let mut issues = Vec::new();
        let mesh = built.bodies[0].shape.mesh("member-1", &mut issues);
        assert!(issues.is_empty(), "{issues:?}");
        assert!(solidcraft_ifc::mend::shown_closed(&mesh), "repaired {repaired}");
        assert!((mesh.volume_mm3() - 63_808.).abs() < 1e-6, "repaired {repaired}: {}", mesh.volume_mm3());
        assert!((mesh.area_mm2() - 9888.).abs() < 1e-6, "repaired {repaired}: {}", mesh.area_mm2());
    }
}

#[test]
fn boolean_cutters_do_not_reach_sibling_items() {
    let text = wall_with(
        "#100=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,20.,20.);\n#101=IFCEXTRUDEDAREASOLID(#100,#11,#13,20.);\n\
         #102=IFCCARTESIANPOINT((0.,0.,5.));\n#103=IFCAXIS2PLACEMENT3D(#102,$,$);\n\
         #104=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,10.,10.);\n#105=IFCEXTRUDEDAREASOLID(#104,#103,#13,10.);\n\
         #106=IFCBOOLEANRESULT(.DIFFERENCE.,#101,#105);\n#107=IFCCARTESIANPOINT((100.,0.,0.));\n\
         #108=IFCAXIS2PLACEMENT3D(#107,$,$);\n#109=IFCEXTRUDEDAREASOLID(#104,#108,#13,10.);\n\
         #110=IFCBOOLEANRESULT(.DIFFERENCE.,#105,#109);",
        "#106,#110",
    );
    let imported = import_ifc(&text).unwrap();
    assert!(imported.elements[0].openings.is_empty());
    for (items, count, area, volume) in [("#106,#110", 2, 3600.0, 8000.0), ("#106", 1, 3000.0, 7000.0), ("#110", 1, 600.0, 1000.0)] {
        let built = solidcraft_ifc::build(&text.replace("#106,#110", items)).unwrap();
        assert_eq!(built.bodies.len(), count, "{items}");
        assert!(built.issues.is_empty(), "{items}: {:?}", built.issues);
        let mut mesh = Mesh::default();
        let mut issues = Vec::new();
        for body in built.bodies {
            let part = body.shape.mesh(&body.name, &mut issues);
            assert!(part.is_closed(), "{items}: {}", body.name);
            mesh.append(&part);
        }
        assert!(issues.is_empty(), "{items}: {issues:?}");
        assert!((mesh.volume_mm3() - volume).abs() < 1e-6, "{items}: volume {}", mesh.volume_mm3());
        assert!((mesh.area_mm2() - area).abs() < 1e-6, "{items}: area {}", mesh.area_mm2());
    }
    let built = solidcraft_ifc::build(&text).unwrap();
    assert!(built.issues.is_empty(), "{:?}", built.issues);
    assert_eq!(built.model.elements[0].cavity_bodies, ["Wall"]);
    let meshes: Vec<_> = built.bodies.iter().map(|b| b.shape.mesh(&b.name, &mut Vec::new())).collect();
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let geometry = vec![ExportElement { source: "Wall".into(), meshes: meshes.clone(), ..Default::default() }];
        let file = export_ifc(&ExportInput { model: &built.model, geometry, version, file_name: "cavity.ifc".into() }).unwrap();
        let back = solidcraft_ifc::build(&file).unwrap();
        assert!(back.issues.is_empty(), "{version:?}: {:?}", back.issues);
        assert_eq!(back.bodies.len(), 2, "{version:?}");
        for (body, (area, volume)) in back.bodies.iter().zip([(3000., 7000.), (600., 1000.)]) {
            let mesh = body.shape.mesh(&body.name, &mut Vec::new());
            assert!(solidcraft_ifc::mend::shown_closed(&mesh), "{version:?}: {}", body.name);
            assert!((mesh.area_mm2() - area).abs() < 1e-6 && (mesh.volume_mm3() - volume).abs() < 1e-6, "{version:?}: {}", body.name);
        }
    }
    // IFC2X3 has no representation type for CSG and open sheets together.
    let sheet = Mesh::new(vec![[40., 0., 0.], [42., 0., 0.], [40., 3., 0.]], vec![[0, 1, 2]]);
    let geometry = vec![ExportElement { source: "Wall".into(), meshes: vec![meshes[0].clone(), sheet], ..Default::default() }];
    let file = export_ifc(&ExportInput { model: &built.model, geometry, version: IfcVersion::Ifc2x3, file_name: "mixed.ifc".into() }).unwrap();
    let back = solidcraft_ifc::build(&file).unwrap();
    assert!(back.issues.is_empty(), "{:?}", back.issues);
    assert_eq!(back.bodies.len(), 2);
    let sheet = back.bodies[1].shape.mesh("sheet", &mut Vec::new());
    assert!(!sheet.is_closed() && (sheet.area_mm2() - 3.0).abs() < 1e-6);
}

#[test]
fn through_openings_survive_sub_millimetre_sheet_thickness() {
    let text = wall_with(
        "#100=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,2.,2.);\n#101=IFCEXTRUDEDAREASOLID(#100,#11,#13,0.8);\n\
         #102=IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#101));\n#103=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));\n\
         #104=IFCOPENINGELEMENT('0000000000000000000002',$,'Hole',$,$,#12,#103,$,.OPENING.);\n\
         #105=IFCRELVOIDSELEMENT('0000000000000000000003',$,$,$,#26,#104);",
        "#23",
    )
    .replace("4000.,200.", "10.,10.")
    .replace("#13,3000.", "#13,0.8");
    let mesh = built_mesh(&text);
    assert!(mesh.is_closed());
    assert!((mesh.volume_mm3() - 76.8).abs() < 1e-8, "{}", mesh.volume_mm3());
}

#[test]
fn oblique_extrusions_keep_their_displacement_and_volume_in_the_mesh_fallback() {
    let text = wall_with("", "#23")
        .replace("4000.,200.", "10.,10.")
        .replace("#13,3000.", "#13,1000.")
        .replace("IFCDIRECTION((0.,0.,1.))", "IFCDIRECTION((0.04,0.,1.))");
    let read = import_ifc(&text).unwrap();
    let [ImportedGeometry::Extrusion(extrusion)] = &read.elements[0].geometry[..] else { panic!("extrusion") };
    assert!(solidcraft_ifc::sweep::prism(extrusion, 1e9).is_err());
    assert!((extrusion.volume_mm3() - 100_000.0 / 1.0016f64.sqrt()).abs() < 1e-7);
    let built = solidcraft_ifc::build(&text).unwrap();
    assert!(matches!(built.bodies[0].shape, solidcraft_ifc::Shape::Mesh(_)));
    let mesh = built_mesh(&text);
    assert!((mesh.bounds().unwrap().1[0] - (5.0 + 40.0 / 1.0016f64.sqrt())).abs() < 1e-8);
    assert!((mesh.volume_mm3() - extrusion.volume_mm3()).abs() < 1e-7);
}

#[test]
fn literal_regular_polygons_need_circle_provenance_for_analytic_reconstruction() {
    let mut points = String::new();
    for k in 0..36 {
        let angle = k as f64 * std::f64::consts::TAU / 36.0;
        points.push_str(&format!("#{}=IFCCARTESIANPOINT(({:.15},{:.15}));\n", 100 + k, 10.0 * angle.cos(), 10.0 * angle.sin()));
    }
    let refs = (100..136).chain([100]).map(|k| format!("#{k}")).collect::<Vec<_>>().join(",");
    points.push_str(&format!(
        "#136=IFCPOLYLINE(({refs}));\n#137=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#136);\n#138=IFCEXTRUDEDAREASOLID(#137,#11,#13,10.);"
    ));
    let text = wall_with(&points, "#138");
    let imported = import_ifc(&text).unwrap();
    let [ImportedGeometry::Extrusion(extrusion)] = &imported.elements[0].geometry[..] else { panic!("extrusion") };
    let sweep = solidcraft_ifc::sweep::prism(extrusion, 1e9).unwrap();
    assert!(matches!(sweep.regions[0].outer, solidcraft_ifc::sweep::Ring::Polygon(_)));
    let circular = wall_with("#100=IFCCIRCLEPROFILEDEF(.AREA.,$,$,10.);\n#101=IFCEXTRUDEDAREASOLID(#100,#11,#13,10.);", "#101");
    let imported = import_ifc(&circular).unwrap();
    let [ImportedGeometry::Extrusion(extrusion)] = &imported.elements[0].geometry[..] else { panic!("extrusion") };
    assert!(matches!(solidcraft_ifc::sweep::prism(extrusion, 1e9).unwrap().regions[0].outer, solidcraft_ifc::sweep::Ring::Circle { .. }));
}

#[test]
fn swept_disk_holes_are_retained_and_unsupported_trims_are_reported() {
    let disk = |inner: &str, trim: &str| {
        wall_with(
            &format!(
                "#100=IFCCARTESIANPOINT((0.,0.,100.));\n#101=IFCPOLYLINE((#10,#100));\n\
         #102=IFCSWEPTDISKSOLID(#101,10.,{inner},{trim},$);"
            ),
            "#102",
        )
    };
    let solid = built_mesh(&disk("$", "$"));
    let hollow = built_mesh(&disk("8.", "$"));
    assert!(solid.is_closed() && hollow.is_closed());
    assert!((hollow.volume_mm3() / solid.volume_mm3() - 0.36).abs() < 1e-10);
    let trimmed = import_ifc(&disk("8.", "0.25")).unwrap();
    assert!(trimmed.elements[0].geometry.is_empty() && trimmed.elements[0].incomplete);
    assert!(trimmed.issues.iter().any(|issue| issue.contains("StartParam/EndParam")));
    let invalid = import_ifc(&disk("12.", "$")).unwrap();
    assert!(invalid.elements[0].geometry.is_empty());
    assert!(invalid.issues.iter().any(|issue| issue.contains("inner radius")));
    let cusp = import_ifc(&disk("$", "$").replace("IFCPOLYLINE((#10,#100))", "IFCPOLYLINE((#10,#100,#10))")).unwrap();
    assert!(cusp.elements[0].geometry.is_empty() && cusp.elements[0].incomplete);
    assert!(cusp.issues.iter().any(|issue| issue.contains("swept-disk geometry not meshed")));
}

#[test]
fn a_refused_sweep_reports_its_element_and_keeps_valid_sibling_parts() {
    let good = box_of("Mixed member", 0.).extrusion.unwrap();
    let outside_hole = Extrusion {
        profile: vec![[0., 0.], [800., 0.], [800., 20.], [0., 20.]],
        holes: vec![vec![[100., 50.], [300., 50.], [300., 150.], [100., 150.]]],
        depth_mm: 800.,
        placement: solidcraft_ifc::Placement { origin: [0., 0., 4100.], ..Default::default() },
        ..good.clone()
    };
    for bad in [Extrusion { holes: vec![vec![[1., 1.], [2., 1.]]], ..good.clone() }, outside_hole] {
        assert!(bad.to_mesh().is_err());
        let mut issues = Vec::new();
        let mesh = solidcraft_ifc::bodies::mesh_with_openings(
            &[ImportedGeometry::Extrusion(good.clone()), ImportedGeometry::Extrusion(bad)],
            &[],
            "Mixed member",
            &mut issues,
        );
        assert!(mesh.is_closed());
        assert!((mesh.volume_mm3() - 50. * 150. * 2700.).abs() < 1e-6);
        assert_eq!(issues.len(), 1);
        assert!(issues[0].contains("Mixed member") && issues[0].contains("extrusion not meshed"));
    }
}

#[test]
fn triangulated_faces_resolve_and_validate_both_index_layers() {
    let text = wall_with(
        "#100=IFCCARTESIANPOINTLIST3D(((100.,100.,100.),(0.,0.,0.),(10.,0.,0.),(0.,10.,0.)));\n\
         #101=IFCTRIANGULATEDFACESET(#100,$,.F.,((1,2,3)),(2,3,4));",
        "#101",
    );
    assert!((built_mesh(&text).area_mm2() - 50.0).abs() < 1e-9);
    for map in ["(2,3,5)", "(0,3,4)", "(2,3,3.5)", "(2,3)"] {
        let read = import_ifc(&text.replace("(2,3,4)", map)).unwrap();
        assert!(read.elements[0].incomplete && read.elements[0].geometry.is_empty(), "{map}");
        assert!(!read.issues.is_empty());
    }
}

#[test]
fn explicit_open_tessellations_are_not_healed_into_solids() {
    let text = wall_with(
        "#100=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(10.,0.,0.),(0.,10.,0.),(0.,0.,10.)));\n\
         #101=IFCTRIANGULATEDFACESET(#100,$,.F.,((1,2,4),(2,3,4),(3,1,4)),$);",
        "#101",
    );
    let mesh = built_mesh(&text);
    assert_eq!(mesh.triangles().len(), 3);
    assert!(!mesh.is_closed());
}

#[test]
fn line_same_sense_does_not_reverse_topological_edge_endpoints() {
    let text = wall_with(
        "#100=IFCCARTESIANPOINT((10.,0.,0.));\n#101=IFCCARTESIANPOINT((10.,10.,0.));\n#102=IFCCARTESIANPOINT((0.,10.,0.));\n\
         #110=IFCVERTEXPOINT(#10);\n#111=IFCVERTEXPOINT(#100);\n#112=IFCVERTEXPOINT(#101);\n#113=IFCVERTEXPOINT(#102);\n\
         #120=IFCDIRECTION((1.,0.,0.));\n#121=IFCDIRECTION((0.,-1.,0.));\n#122=IFCDIRECTION((-1.,0.,0.));\n\
         #123=IFCVECTOR(#120,1.);\n#124=IFCVECTOR(#121,1.);\n#125=IFCVECTOR(#122,1.);\n\
         #130=IFCLINE(#10,#123);\n#131=IFCLINE(#101,#124);\n#132=IFCLINE(#101,#125);\n#133=IFCLINE(#102,#124);\n\
         #140=IFCEDGECURVE(#110,#111,#130,.T.);\n#141=IFCEDGECURVE(#111,#112,#131,.F.);\n\
         #142=IFCEDGECURVE(#112,#113,#132,.T.);\n#143=IFCEDGECURVE(#113,#110,#133,.T.);\n\
         #150=IFCORIENTEDEDGE(*,*,#140,.T.);\n#151=IFCORIENTEDEDGE(*,*,#141,.T.);\n\
         #152=IFCORIENTEDEDGE(*,*,#142,.T.);\n#153=IFCORIENTEDEDGE(*,*,#143,.T.);\n\
         #160=IFCEDGELOOP((#150,#151,#152,#153));\n#161=IFCFACEOUTERBOUND(#160,.T.);\n\
         #162=IFCPLANE(#11);\n#163=IFCADVANCEDFACE((#161),#162,.T.);\n#164=IFCOPENSHELL((#163));\n\
         #165=IFCSHELLBASEDSURFACEMODEL((#164));",
        "#165",
    );
    let mesh = built_mesh(&text);
    assert!((mesh.area_mm2() - 100.0).abs() < 1e-9);
    assert!(!mesh.is_closed());
}

#[test]
fn explicit_measure_units_and_quantity_names_are_preserved() {
    let text = wall_with(
        "#90=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n#91=IFCSIUNIT(*,.VOLUMEUNIT.,.MILLI.,.CUBIC_METRE.);\n\
         #92=IFCPROPERTYSINGLEVALUE('Length',$,IFCLENGTHMEASURE(2.),#90);\n\
         #93=IFCPROPERTYSET('0000000000000000000093',$,'Measures',$,(#92));\n\
         #94=IFCRELDEFINESBYPROPERTIES('0000000000000000000094',$,$,$,(#26),#93);\n\
         #95=IFCQUANTITYVOLUME('NetVolume',$,#91,7000.,$);\n#96=IFCQUANTITYVOLUME('GrossVolume',$,#91,8000.,$);\n\
         #97=IFCELEMENTQUANTITY('0000000000000000000097',$,'BaseQuantities',$,$,(#95,#96));\n\
         #98=IFCRELDEFINESBYPROPERTIES('0000000000000000000098',$,$,$,(#26),#97);",
        "#23",
    );
    let imported = import_ifc(&text).unwrap();
    let element = &imported.model.elements[0];
    assert_eq!(element.psets[0].get("Length"), Some(&PValue::LengthMm(2000.0)));
    assert_eq!(element.quantities.unwrap().volume_mm3, Some(7000.0));
    assert_eq!(
        element.quantity_sets[0].quantities.iter().map(|q| (&*q.name, q.value)).collect::<Vec<_>>(),
        vec![
            ("NetVolume", solidcraft_ifc::quantities::QuantityValue::VolumeMm3(7000.0)),
            ("GrossVolume", solidcraft_ifc::quantities::QuantityValue::VolumeMm3(8000.0)),
        ]
    );
}

#[test]
fn predefined_types_use_class_attributes_not_object_type() {
    let base = wall_with("", "#23");
    for (entity, attrs, expected) in [
        ("IFCSLAB", ".FLOOR.", "FLOOR"),
        ("IFCWALL", ".STANDARD.", "STANDARD"),
        ("IFCELEMENTASSEMBLY", ".SITE.,.TRUSS.", "TRUSS"),
        ("IFCWINDOW", "1200.,800.,.WINDOW.,.SINGLE_PANEL.,$", "WINDOW"),
        ("IFCMECHANICALFASTENER", "10.,100.,.BOLT.", "BOLT"),
    ] {
        let text = base.replace(
            "IFCWALL('0000000000000000000001',$,'Wall',$,$,#12,#25,$,$)",
            &format!("{entity}('0000000000000000000001',$,'Wall',$,'Not the predefined type',#12,#25,$,{attrs})"),
        );
        let read = import_ifc(&text).unwrap();
        assert_eq!(read.model.elements[0].predefined_type.as_deref(), Some(expected), "{entity}");
    }
}

#[test]
fn cancellation_from_the_final_shape_progress_callback_returns_an_error() {
    struct Stop(std::sync::atomic::AtomicBool);
    impl solidcraft_ifc::Watch for Stop {
        fn cancelled(&self) -> bool {
            self.0.load(std::sync::atomic::Ordering::Relaxed)
        }
        fn progress(&self, stage: &'static str, _: usize, _: usize) {
            if stage == "shapes" {
                self.0.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    assert_eq!(solidcraft_ifc::build_watched(&wall_with("", "#23"), &Stop(false.into())).err().as_deref(), Some(solidcraft_ifc::CANCELLED));
}

#[test]
fn a_wall_is_cut_by_a_half_space_level_or_at_a_slant_within_a_polygon() {
    let volume = |text: &str| {
        let built = solidcraft_ifc::build(text).unwrap();
        assert_eq!(built.issues, Vec::<String>::new());
        let mut issues = Vec::new();
        let mesh = built.bodies[0].shape.mesh("Wall", &mut issues);
        assert_eq!(issues, Vec::<String>::new());
        assert!(mesh.is_closed());
        mesh.volume_mm3()
    };
    // All above 2 m goes: the plane's normal points up, into the half space; or down, away
    // from it.
    let level = |axis: &str, flag: &str| {
        wall_with(
            &format!(
                "#30= IFCCARTESIANPOINT((0.,0.,2000.));\n#35= IFCDIRECTION((0.,0.,{axis}));\n#36= IFCDIRECTION((1.,0.,0.));\n\
                 #31= IFCAXIS2PLACEMENT3D(#30,#35,#36);\n#32= IFCPLANE(#31);\n#33= IFCHALFSPACESOLID(#32,{flag});\n\
                 #34= IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#23,#33);"
            ),
            "#34",
        )
    };
    for text in [level("1.", ".F."), level("-1.", ".T.")] {
        assert!((volume(&text) - 4000.0 * 200.0 * 2000.0).abs() < 1.0, "{}", volume(&text));
    }
    // A slope falling from 2 m at the middle to the ground at the end, over the half of the
    // wall a polygon marks: what lies above it there goes.
    let slant = wall_with(
        "#30= IFCCARTESIANPOINT((0.,0.,2000.));\n#35= IFCDIRECTION((1.,0.,1.));\n#36= IFCDIRECTION((1.,0.,-1.));\n\
         #31= IFCAXIS2PLACEMENT3D(#30,#35,#36);\n#32= IFCPLANE(#31);\n\
         #40= IFCCARTESIANPOINT((0.,-500.));\n#41= IFCCARTESIANPOINT((3000.,-500.));\n#42= IFCCARTESIANPOINT((3000.,500.));\n#43= IFCCARTESIANPOINT((0.,500.));\n\
         #44= IFCPOLYLINE((#40,#41,#42,#43,#40));\n\
         #33= IFCPOLYGONALBOUNDEDHALFSPACE(#32,.F.,#11,#44);\n\
         #34= IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#23,#33);",
        "#34",
    );
    assert!((volume(&slant) - (2.4e9 - 4e6 * 200.0)).abs() < 1e3, "{}", volume(&slant));
}

#[test]
fn shapes_the_file_cuts_away_completely_are_said_once_by_name_and_the_element_stays() {
    // A gable-shaped face set between 500 and 1500 mm up, less everything above a plane 100 mm
    // below the ground: nothing of it is left, in the file as in any viewer.
    let gable = "#30= IFCCARTESIANPOINTLIST3D(((-500.,-200.,500.),(500.,-200.,500.),(0.,-200.,1500.),(-500.,200.,500.),(500.,200.,500.),(0.,200.,1500.)));\n\
         #31= IFCTRIANGULATEDFACESET(#30,$,.T.,((1,2,3),(4,6,5),(1,4,5),(1,5,2),(2,5,6),(2,6,3),(1,3,6),(1,6,4)),$);\n\
         #32= IFCCARTESIANPOINT((0.,0.,-100.));\n#33= IFCDIRECTION((0.,0.,1.));\n#34= IFCDIRECTION((1.,0.,0.));\n\
         #35= IFCAXIS2PLACEMENT3D(#32,#33,#34);\n#36= IFCPLANE(#35);\n#37= IFCHALFSPACESOLID(#36,.F.);\n\
         #38= IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#31,#37);";
    let one = import_ifc(&wall_with(gable, "#38")).unwrap();
    assert_eq!(one.issues, ["1 element has a shape the file cuts away completely, so it is not shown: Wall (#26)"]);
    assert_eq!((one.model.elements.len(), one.elements[0].geometry.len()), (1, 0));

    // Many are told by their first few names and a count.
    let walls: String =
        (0..7).map(|n| format!("#{}= IFCWALL('00000000000000000000{:02}',$,'Wall {}',$,$,#12,#25,$,$);\n", 40 + n, 10 + n, n + 1)).collect();
    let many = import_ifc(&wall_with(&format!("{gable}\n{walls}"), "#38")).unwrap();
    assert_eq!(
        many.issues,
        [
            "8 elements have a shape the file cuts away completely, so it is not shown: Wall (#26), Wall 1 (#40), Wall 2 (#41), Wall 3 (#42), Wall 4 (#43) and 3 more"
        ]
    );
    assert_eq!(many.model.elements.len(), 8);
}

#[test]
fn an_opening_that_only_marks_its_place_is_recorded_and_cuts_nothing() {
    // As Vertex BD writes a window's opening in a wall given layer by layer: the layers
    // are already cut, the opening has an outline for reference and no body.
    let text = wall_with(
        "#30= IFCPOLYLINE((#10,#10));\n#34= IFCSHAPEREPRESENTATION($,'Reference','Curve2D',(#30));\n#35= IFCPRODUCTDEFINITIONSHAPE($,$,(#34));\n\
         #36= IFCOPENINGELEMENT('0000000000000000000002',$,'Window opening',$,$,#12,#35,$,$);\n\
         #37= IFCRELVOIDSELEMENT('0000000000000000000003',$,$,$,#26,#36);",
        "#23",
    )
    .replace(
        "#24= IFCSHAPEREPRESENTATION($,'Body','Clipping',(#23));\n#25= IFCPRODUCTDEFINITIONSHAPE($,$,(#24));",
        "#27= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#23));\n#25= IFCPRODUCTDEFINITIONSHAPE($,$,(#27));",
    );
    let back = import_ifc(&text).unwrap();
    assert_eq!(back.issues, Vec::<String>::new());
    assert_eq!((back.model.elements[0].openings.len(), back.elements[0].openings.len()), (1, 0));
}

#[test]
fn an_opening_given_as_the_faces_of_a_prism_is_cut_as_that_prism() {
    // As Revit writes an opening that is no box: a face set. Here a gable-shaped one, a
    // triangle 1 m wide and 1 m high right through the wall.
    let text = wall_with(
        "#30= IFCCARTESIANPOINTLIST3D(((-500.,-200.,500.),(500.,-200.,500.),(0.,-200.,1500.),(-500.,200.,500.),(500.,200.,500.),(0.,200.,1500.)));\n\
         #31= IFCTRIANGULATEDFACESET(#30,$,.T.,((1,2,3),(4,6,5),(1,4,5),(1,5,2),(2,5,6),(2,6,3),(1,3,6),(1,6,4)),$);\n\
         #34= IFCSHAPEREPRESENTATION($,'Body','Tessellation',(#31));\n#35= IFCPRODUCTDEFINITIONSHAPE($,$,(#34));\n\
         #36= IFCOPENINGELEMENT('0000000000000000000002',$,'Gable opening',$,$,#12,#35,$,$);\n\
         #37= IFCRELVOIDSELEMENT('0000000000000000000003',$,$,$,#26,#36);",
        "#23",
    )
    .replace(
        "#24= IFCSHAPEREPRESENTATION($,'Body','Clipping',(#23));\n#25= IFCPRODUCTDEFINITIONSHAPE($,$,(#24));",
        "#27= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#23));\n#25= IFCPRODUCTDEFINITIONSHAPE($,$,(#27));",
    );
    let back = import_ifc(&text).unwrap();
    assert_eq!(back.issues, Vec::<String>::new());
    let [opening] = &back.elements[0].openings[..] else { panic!("one opening") };
    assert!((opening.volume_mm3() - 0.5 * 1000.0 * 1000.0 * 400.0).abs() < 1e-3, "{}", opening.volume_mm3());
    assert!(opening.is_straight().is_some() && (opening.depth_mm - 400.0).abs() < 1e-9);
    // And the wall comes with it cut out.
    let built = solidcraft_ifc::build(&text).unwrap();
    let mut issues = Vec::new();
    let mesh = built.bodies[0].shape.mesh("Wall", &mut issues);
    assert!(mesh.is_closed() && issues.is_empty(), "{issues:?}");
    assert!((mesh.volume_mm3() - (2.4e9 - 0.5 * 1000.0 * 1000.0 * 200.0)).abs() < 1.0, "{}", mesh.volume_mm3());
}

/// The wall's body given as a swept solid, as a wall without booleans has it.
fn swept(text: String) -> String {
    text.replace(
        "#24= IFCSHAPEREPRESENTATION($,'Body','Clipping',(#23));\n#25= IFCPRODUCTDEFINITIONSHAPE($,$,(#24));",
        "#27= IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#23));\n#25= IFCPRODUCTDEFINITIONSHAPE($,$,(#27));",
    )
}

/// An opening through the wall that splays: a face of 1200 x 1200 mm in front of it, narrowing to
/// one of 800 x 800 mm behind, 300 mm on. No prism. Its faces are the ones of a closed shell with
/// `last` (a triangle with a comma before it) added to the others, or none.
fn splayed(last: &str) -> String {
    format!(
        "#30= IFCCARTESIANPOINTLIST3D(((-600.,-150.,600.),(600.,-150.,600.),(600.,-150.,1800.),(-600.,-150.,1800.),\
         (-400.,150.,800.),(400.,150.,800.),(400.,150.,1600.),(-400.,150.,1600.)));\n\
         #31= IFCTRIANGULATEDFACESET(#30,$,.T.,((1,2,3),(1,3,4),(5,7,6),(5,8,7),(1,6,2),(1,5,6),(4,3,7),(4,7,8),(1,4,8),(1,8,5),(2,7,3){last}),$);\n\
         #34= IFCSHAPEREPRESENTATION($,'Body','Tessellation',(#31));\n#35= IFCPRODUCTDEFINITIONSHAPE($,$,(#34));\n\
         #36= IFCOPENINGELEMENT('0000000000000000000002',$,'Splayed opening',$,$,#12,#35,$,$);\n\
         #37= IFCRELVOIDSELEMENT('0000000000000000000003',$,$,$,#26,#36);"
    )
}

#[test]
fn an_opening_that_is_no_prism_is_taken_out_of_the_wall_as_the_solid_it_is() {
    let text = swept(wall_with(&splayed(",(2,6,7)"), "#23"));
    let back = import_ifc(&text).unwrap();
    assert_eq!(back.issues, Vec::<String>::new());
    // It is no prism, so it is kept as the solid it is, to take away from the wall's mesh.
    assert_eq!((back.elements[0].openings.len(), back.elements[0].cutters.len()), (0, 1));

    let built = solidcraft_ifc::build(&text).unwrap();
    assert_eq!(built.issues, Vec::<String>::new());
    let solidcraft_ifc::Shape::Mesh(mesh) = &built.bodies[0].shape else { panic!("a mesh: no extrusion with openings is the wall") };
    // The wall is 200 mm thick, so of the opening there is its middle: 1133 mm square where it
    // enters, 867 mm where it leaves, the area between them falling as a square does.
    let side = |y: f64| 1200.0 - 400.0 * (y + 150.0) / 300.0;
    let taken = (side(-100.0).powi(3) - side(100.0).powi(3)) * 300.0 / 1200.0;
    assert!((mesh.volume_mm3() - (2.4e9 - taken)).abs() < 1e3, "{} against {}", mesh.volume_mm3(), 2.4e9 - taken);
    assert_eq!(mesh.bounds(), Some(([-2000.0, -100.0, 0.0], [2000.0, 100.0, 3000.0])));
}

#[test]
fn openings_that_cannot_be_read_are_said_once_by_the_elements_they_leave_whole() {
    // The same window with a face missing: no solid to take away, so the wall stays whole.
    let one = import_ifc(&swept(wall_with(&splayed(""), "#23"))).unwrap();
    assert_eq!(one.issues, ["1 element has an opening that could not be read, so it is not cut: Wall (#26)"]);
    assert_eq!((one.elements[0].openings.len(), one.elements[0].cutters.len(), one.model.elements[0].openings.len()), (0, 0, 1));

    let more = format!(
        "{}\n#40= IFCWALL('0000000000000000000010',$,'Wall 2',$,$,#12,#25,$,$);\n\
         #41= IFCRELVOIDSELEMENT('0000000000000000000011',$,$,$,#40,#36);",
        splayed("")
    );
    let two = import_ifc(&swept(wall_with(&more, "#23"))).unwrap();
    assert_eq!(two.issues, ["2 elements have an opening that could not be read, so it is not cut: Wall (#26), Wall 2 (#40)"]);
}

/// Someone who waits for an import: hears how far each step is, and stops the import when it
/// has been looked at `stop_after` times (never, if it has not been told to).
#[derive(Default)]
struct Waiting {
    stop_after: Option<usize>,
    looks: std::sync::atomic::AtomicUsize,
    heard: std::sync::Mutex<Vec<(&'static str, usize, usize)>>,
}

impl solidcraft_ifc::Watch for Waiting {
    fn cancelled(&self) -> bool {
        self.looks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= self.stop_after.unwrap_or(usize::MAX)
    }

    fn progress(&self, stage: &'static str, done: usize, total: usize) {
        self.heard.lock().unwrap().push((stage, done, total));
    }
}

#[test]
fn a_watch_hears_how_far_each_step_is_and_stops_the_import_at_the_first_look_that_asks() {
    let walls: String = (0..300).map(|n| format!("#{}= IFCWALL('{:022}',$,'Wall {}',$,$,#12,#25,$,$);\n", 40 + n, 10 + n, n + 1)).collect();
    let text = wall_with(&walls, "#23");

    // One that never stops changes nothing, and hears each step in its turn.
    let patient = Waiting::default();
    let watched = solidcraft_ifc::build_watched(&text, &patient).unwrap();
    assert_eq!(watched.bodies.len(), solidcraft_ifc::build(&text).unwrap().bodies.len());
    let heard = patient.heard.lock().unwrap();
    let mut steps: Vec<&str> = heard.iter().map(|(stage, ..)| *stage).collect();
    steps.dedup();
    assert_eq!(steps, ["parsing", "importing", "shapes"]);
    assert!(heard.iter().all(|&(_, done, total)| total > 0 && done <= total), "{heard:?}");

    // One that stops ends it at that look, in whichever step it is, and no look is made after.
    for stop_after in [0, 1, 10, 200] {
        let impatient = Waiting { stop_after: Some(stop_after), ..Default::default() };
        assert_eq!(solidcraft_ifc::build_watched(&text, &impatient).err().as_deref(), Some(solidcraft_ifc::CANCELLED));
        assert_eq!(impatient.looks.load(std::sync::atomic::Ordering::Relaxed), stop_after + 1);
    }
    let impatient = Waiting { stop_after: Some(0), ..Default::default() };
    assert_eq!(solidcraft_ifc::step::parse_watched(&text, &impatient).err().as_deref(), Some(solidcraft_ifc::CANCELLED));
    assert_eq!(solidcraft_ifc::import_ifc_watched(&text, &impatient).err().as_deref(), Some(solidcraft_ifc::CANCELLED));
}

#[test]
fn a_file_that_gives_one_id_again_and_again_is_still_looked_at_as_it_is_read() {
    // Each of them replaces the one before, so the entities held stay one however many are read.
    let again: String = (0..3000).map(|_| "#900= IFCCARTESIANPOINT((0.,0.,0.));\n").collect();
    let text = wall_with(&again, "#23");
    let impatient = Waiting { stop_after: Some(1), ..Default::default() };
    assert_eq!(solidcraft_ifc::step::parse_watched(&text, &impatient).err().as_deref(), Some(solidcraft_ifc::CANCELLED));
    assert_eq!(impatient.looks.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[test]
fn what_stands_on_no_storey_is_held_by_the_site_or_a_building_and_goes_back_there() {
    use solidcraft_ifc::{Building, Holder};
    let mut model = model_of(&[ElementClass::Proxy, ElementClass::Footing, ElementClass::Wall]);
    model.buildings = vec![Building { global_id: None, name: "House".into() }, Building { global_id: None, name: "Garage".into() }];
    // A tree on the site, a footing of the garage, and a wall on its storey.
    for (at, holder) in [(0, Holder::Site), (1, Holder::Building(1))] {
        model.elements[at].storey = None;
        model.elements[at].holder = Some(holder);
    }
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let text =
            export_ifc(&ExportInput { model: &model, geometry: Vec::new(), version, file_name: "site.ifc".into() }).expect("valid IFC fixture");
        let back = import_ifc(&text).unwrap();
        let held = |source: &str| back.model.element_by_source(source).map(|e| (e.storey.clone(), e.holder));
        assert_eq!(held("proxy-1"), Some((None, Some(Holder::Site))), "{version:?}");
        assert_eq!(held("footing-1"), Some((None, Some(Holder::Building(1)))), "{version:?}");
        assert_eq!(held("wall-1"), Some((Some("1NP".into()), None)), "{version:?}");
    }
}

#[test]
fn an_element_made_of_constituents_has_the_first_ones_material() {
    let text = wall_with(
        "#50= IFCMATERIAL('Timber',$,$);\n#51= IFCMATERIAL('Glass',$,$);\n\
         #52= IFCMATERIALCONSTITUENT('Frame',$,#50,$,$);\n#53= IFCMATERIALCONSTITUENT('Glazing',$,#51,$,$);\n\
         #54= IFCMATERIALCONSTITUENTSET('Window',$,(#52,#53));\n\
         #55= IFCRELASSOCIATESMATERIAL('0000000000000000000004',$,$,$,(#26),#54);",
        "#23",
    );
    let back = import_ifc(&text).unwrap();
    assert_eq!(back.model.elements[0].material.as_deref(), Some("Timber"));
    assert!(back.model.material_named("Timber").is_some());
}
