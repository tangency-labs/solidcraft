//! A damaged file is refused or read in part, never a panic: the reader and the body builder
//! are run over a file with each line removed, emptied or mangled in turn, and over the file cut
//! short at every length.

use solidcraft_ifc::ids::IdGen;
use solidcraft_ifc::{
    Element, ElementClass, ExportElement, ExportInput, Extrusion, IfcModel, IfcVersion, Layer, LayerSet, Look, Material, Opening, PValue, Placement,
    Storey, build, export_ifc,
};

/// A small file with one of each kind of thing the writer makes: storeys, a layered wall with an
/// opening and a door in it, a part of the wall, a window of two looks given as triangles, a
/// material with a look, property sets and quantities.
fn file(version: IfcVersion) -> String {
    let mut ids = IdGen::new(5);
    let mut model = IfcModel::default();
    model.storeys.push(Storey::new("Ground", 0.0));
    model.storeys.push(Storey::new("Upper", 3000.0));
    model.materials.push(Material { look: Some(Look { name: "Grey".into(), rgb: [128, 128, 128], opacity: 1.0 }), ..Material::named("Concrete") });
    model.layer_sets.push(LayerSet { name: "Outer wall".into(), layers: vec![Layer { material: "Concrete".into(), thickness_mm: 200.0 }] });
    let slab = |x: f64, y: f64, depth_mm: f64, z: f64| Extrusion {
        profile: vec![[0.0, 0.0], [x, 0.0], [x, y], [0.0, y]],
        holes: vec![vec![[100.0, y / 4.0], [300.0, y / 4.0], [300.0, 3.0 * y / 4.0], [100.0, 3.0 * y / 4.0]]],
        analytic_rings: Vec::new(),
        depth_mm,
        direction: [0.0, 0.0, 1.0],
        placement: Placement { origin: [0.0, 0.0, z], ..Placement::default() },
    };

    let mut wall = Element::new(ids.next_id(), "Wall", ElementClass::Wall);
    wall.storey = Some("Ground".into());
    wall.layer_set = Some("Outer wall".into());
    wall.pset_mut("Pset_WallCommon").set("IsExternal", PValue::Bool(true));
    wall.pset_mut("Pset_WallCommon").set("ThermalTransmittance", PValue::Real(0.25));
    wall.pset_mut("Pset_WallCommon").set("Reference", PValue::Text("W'1\\ ž".into()));
    wall.quantities = Some(solidcraft_ifc::ElementQuantities { length_mm: Some(4000.0), volume_mm3: Some(2.4e9), ..Default::default() });
    let mut door = Element::new(ids.next_id(), "Door", ElementClass::Door);
    door.storey = Some("Ground".into());
    wall.openings.push(Opening { global_id: ids.next_id(), name: "Doorway".into(), filled_by: Some(door.global_id.clone()) });
    let mut panel = Element::new(ids.next_id(), "Panel", ElementClass::Part);
    panel.parent = Some(wall.global_id.clone());
    let mut window = Element::new(ids.next_id(), "Window", ElementClass::Window);
    window.storey = Some("Upper".into());
    window.material = Some("Concrete".into());
    window.looks = vec![None, Some(Look { name: "Glass".into(), rgb: [150, 200, 250], opacity: 0.3 })];
    model.elements = vec![wall, door, panel, window];

    let geometry = vec![
        ExportElement { source: "Wall".into(), meshes: Vec::new(), extrusion: Some(slab(4000.0, 200.0, 3000.0, 0.0)), ..Default::default() },
        ExportElement { source: "Door".into(), meshes: Vec::new(), extrusion: Some(slab(900.0, 200.0, 2000.0, 0.0)), ..Default::default() },
        ExportElement {
            source: "Panel".into(),
            meshes: vec![slab(1000.0, 200.0, 3000.0, 0.0).to_mesh().unwrap()],
            extrusion: None,
            ..Default::default()
        },
        ExportElement {
            source: "Window".into(),
            meshes: vec![slab(1000.0, 200.0, 1000.0, 4000.0).to_mesh().unwrap(), slab(800.0, 20.0, 800.0, 4100.0).to_mesh().unwrap()],
            extrusion: None,
            ..Default::default()
        },
    ];
    export_ifc(&ExportInput { model: &model, geometry, version, file_name: "house.ifc".into() }).expect("valid IFC fixture")
}

/// The reader and the body builder over `text`. What they answer is not looked at: only
/// that they answer.
fn read(text: &str) {
    if let Ok(built) = build(text) {
        for body in &built.bodies {
            let _ = body.shape.mesh(&body.name, &mut Vec::new());
        }
    }
}

#[test]
fn the_whole_file_reads() {
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
        let built = build(&file(version)).unwrap_or_else(|e| panic!("{version:?}: {e}"));
        assert_eq!(built.model.elements.len(), 4, "{version:?}");
        // The wall and the door are solids, the panel and the window's two bodies meshes.
        assert_eq!(built.bodies.len(), 5, "{version:?}: {:?}", built.issues);
        assert_eq!(built.bodies.iter().filter(|b| matches!(b.shape, solidcraft_ifc::Shape::Solid { .. })).count(), 2, "{version:?}");
    }
}

/// The same over files of your own: `IFC_CORPUS=<folder of .ifc files> cargo test -p solidcraft-ifc
/// --test damaged -- --ignored`. A few hundred lines of each file, spread evenly, are removed and
/// mangled in turn.
#[test]
#[ignore = "needs IFC_CORPUS, a folder of IFC files"]
fn files_of_a_corpus_with_lines_mangled_do_not_panic() {
    let Ok(folder) = std::env::var("IFC_CORPUS") else { return };
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|e| e == "ifc"))
        .collect();
    files.sort();
    for path in files {
        let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        read(&text);
        let lines: Vec<&str> = text.lines().collect();
        let step = (lines.len() / 200).max(1);
        for at in (0..lines.len()).step_by(step) {
            let Some((head, _)) = lines[at].split_once('(') else { continue };
            let with = |line: String| {
                let mut changed = lines.clone();
                changed[at] = &line;
                read(&changed.join("\n"));
            };
            with(String::new());
            with(format!("{head}(*,(),((),()),'',.T.,1,1.,#1,#999999,(#1,#2,#3),$,$);"));
            with(lines[at].replace('#', "#9"));
            with(lines[at].replace(['1', '2', '3'], "0"));
            with(lines[at].replace("0.", "1.E308"));
            if let Some(id) = lines[at].split('=').next().filter(|id| id.starts_with('#')) {
                // Whatever this line refers to first now refers back to it.
                let own = lines[at].replacen("(#", &format!("({id},#"), 1);
                with(own);
            }
        }
        eprintln!("{}: {} lines", path.display(), lines.len());
    }
}

/// A material that leads back to itself (a layer set's usage of itself, a set of parts whose part
/// is the set) is no material, and the reader goes on; one that leads somewhere is read.
#[test]
fn materials_that_lead_back_to_themselves_are_no_material() {
    let text = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
        FILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
        #1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,$,#5);\n\
        #2=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #5=IFCUNITASSIGNMENT((#2));\n\
        #6=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #7=IFCAXIS2PLACEMENT3D(#6,$,$);\n\
        #8=IFCLOCALPLACEMENT($,#7);\n\
        #20=IFCWALL('0000000000000000000004',$,'Itself',$,$,#8,$,$,$);\n\
        #22=IFCWALL('0000000000000000000005',$,'Round',$,$,#8,$,$,$);\n\
        #24=IFCWALL('0000000000000000000006',$,'Concrete',$,$,#8,$,$,$);\n\
        #50=IFCMATERIALLAYERSETUSAGE(#50,.AXIS2.,.POSITIVE.,0.,$);\n\
        #51=IFCRELASSOCIATESMATERIAL('0000000000000000000007',$,$,$,(#20),#50);\n\
        #60=IFCMATERIALCONSTITUENTSET('Set',$,(#61));\n\
        #61=IFCMATERIALCONSTITUENT('Part',$,#60,$,$);\n\
        #62=IFCRELASSOCIATESMATERIAL('0000000000000000000008',$,$,$,(#22),#60);\n\
        #70=IFCMATERIAL('Beton',$,$);\n\
        #71=IFCMATERIALLIST((#70));\n\
        #72=IFCRELASSOCIATESMATERIAL('0000000000000000000009',$,$,$,(#24),#71);\n\
        ENDSEC;\nEND-ISO-10303-21;\n";
    let back = solidcraft_ifc::import_ifc(text).unwrap();
    let materials: Vec<(&str, Option<&str>, Option<&str>)> =
        back.model.elements.iter().map(|e| (e.source.as_str(), e.material.as_deref(), e.layer_set.as_deref())).collect();
    assert_eq!(materials, [("Itself", None, None), ("Round", None, None), ("Concrete", Some("Beton"), None)]);
}

/// A file in millimetres holding `data` (entity lines numbered from #100) after a project, its
/// units, a placement at the origin (#8 local, #7 axes) and a model context (#9).
fn small_file(units: &str, data: &str) -> String {
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n\
         #1=IFCPROJECT('0000000000000000000001',$,'P',$,$,$,$,(#9),#5);\n\
         #2=IFCSIUNIT(*,.LENGTHUNIT.,{units},.METRE.);\n\
         #5=IFCUNITASSIGNMENT((#2));\n\
         #6=IFCCARTESIANPOINT((0.,0.,0.));\n\
         #7=IFCAXIS2PLACEMENT3D(#6,$,$);\n\
         #8=IFCLOCALPLACEMENT($,#7);\n\
         #9=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-5,#7,$);\n\
         {data}ENDSEC;\nEND-ISO-10303-21;\n"
    )
}

/// A number too large for one (`1.E400`), or one that overflows when metres become millimetres,
/// is no value: the building model holds only numbers, so a design keeping it saves and opens.
#[test]
fn numbers_too_large_to_hold_are_left_out_of_the_model() {
    let text = small_file(
        "$",
        "#100=IFCBUILDINGSTOREY('0000000000000000000002',$,'High',$,$,#8,$,$,.ELEMENT.,1.E307);\n\
         #101=IFCWALL('0000000000000000000003',$,'Wall',$,$,#8,$,$,$);\n\
         #102=IFCPROPERTYSINGLEVALUE('Huge',$,IFCREAL(1.E400),$);\n\
         #103=IFCPROPERTYSINGLEVALUE('Long',$,IFCLENGTHMEASURE(1.E307),$);\n\
         #104=IFCPROPERTYSINGLEVALUE('Kept',$,IFCREAL(2.5),$);\n\
         #105=IFCPROPERTYSET('0000000000000000000004',$,'Pset_Test',$,(#102,#103,#104));\n\
         #106=IFCRELDEFINESBYPROPERTIES('0000000000000000000005',$,$,$,(#101),#105);\n\
         #107=IFCMATERIAL('Beton',$,$);\n\
         #108=IFCMATERIALLAYER(#107,1.E307,$,$,$,$,$);\n\
         #109=IFCMATERIALLAYERSET((#108),'Layers',$);\n\
         #110=IFCRELASSOCIATESMATERIAL('0000000000000000000006',$,$,$,(#101),#109);\n",
    );
    let back = solidcraft_ifc::import_ifc(&text).unwrap();
    let json = serde_json::to_string(&back.model).unwrap();
    let again: IfcModel = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{e}: {json}"));
    assert_eq!(again, back.model);
    assert!(json.contains("2.5"), "the finite property is kept: {json}");
}

/// IFC4 relates several definitions at once as a set of them: each is read, and one the file
/// does not hold is said to be left out.
#[test]
fn property_and_quantity_sets_related_as_a_set_are_each_read() {
    let text = small_file(
        ".MILLI.",
        "#100=IFCWALL('0000000000000000000002',$,'Wall',$,$,#8,$,$,$);\n\
         #101=IFCPROPERTYSINGLEVALUE('Kept',$,IFCREAL(2.5),$);\n\
         #102=IFCPROPERTYSET('0000000000000000000003',$,'Pset_Test',$,(#101));\n\
         #103=IFCQUANTITYLENGTH('Length',$,$,1500.,$);\n\
         #104=IFCELEMENTQUANTITY('0000000000000000000004',$,'Qto_Test',$,$,(#103));\n\
         #105=IFCRELDEFINESBYPROPERTIES('0000000000000000000005',$,$,$,(#100),IFCPROPERTYSETDEFINITIONSET((#102,#104,#999)));\n",
    );
    let back = solidcraft_ifc::import_ifc(&text).unwrap();
    let wall = &back.model.elements[0];
    assert_eq!(wall.psets.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Pset_Test"]);
    assert_eq!(wall.quantity_sets.iter().map(|q| q.name.as_str()).collect::<Vec<_>>(), ["Qto_Test"]);
    assert!(back.issues.iter().any(|i| i.contains("#105") && i.contains("#999")), "{:?}", back.issues);
}

/// A circle trimmed by parameters far beyond one turn is at most one turn of points, not a
/// request for more than memory holds.
#[test]
fn a_circle_trimmed_far_beyond_a_turn_is_one_turn() {
    for end in ["1.E12", "1.E300"] {
        let text = small_file(
            ".MILLI.",
            &format!(
                "#100=IFCWALL('0000000000000000000002',$,'Round',$,$,#8,#101,$,$);\n\
                 #101=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));\n\
                 #102=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#103));\n\
                 #103=IFCEXTRUDEDAREASOLID(#104,#7,#108,100.);\n\
                 #104=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#105);\n\
                 #105=IFCTRIMMEDCURVE(#106,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE({end})),.T.,.PARAMETER.);\n\
                 #106=IFCCIRCLE(#107,500.);\n\
                 #107=IFCAXIS2PLACEMENT2D(#109,$);\n\
                 #108=IFCDIRECTION((0.,0.,1.));\n\
                 #109=IFCCARTESIANPOINT((0.,0.));\n"
            ),
        );
        read(&text);
    }
}

/// A representation that maps another one in many times, four deep, would be many millions of
/// solids from a few lines; the element is read only so far, and said to be incomplete.
#[test]
fn representations_mapped_into_each_other_many_times_are_read_only_so_far() {
    let mut data = String::from(
        "#100=IFCWALL('0000000000000000000002',$,'Mapped',$,$,#8,#101,$,$);\n\
         #101=IFCPRODUCTDEFINITIONSHAPE($,$,(#110));\n\
         #102=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#6,$,$);\n\
         #103=IFCEXTRUDEDAREASOLID(#104,#7,#105,100.);\n\
         #104=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,100.,100.);\n\
         #105=IFCDIRECTION((0.,0.,1.));\n",
    );
    // #11k a representation listing #12k twelve times, #12k mapping #12(k+1)'s representation.
    for level in 0..4 {
        let next_rep = 110 + 10 * (level + 1);
        let items = vec![format!("#{}", 111 + 10 * level); 12].join(",");
        data += &format!("#{}=IFCSHAPEREPRESENTATION(#9,'Body','MappedRepresentation',({items}));\n", 110 + 10 * level);
        data += &format!("#{}=IFCMAPPEDITEM(#{},#102);\n", 111 + 10 * level, 112 + 10 * level);
        data += &format!("#{}=IFCREPRESENTATIONMAP(#7,#{next_rep});\n", 112 + 10 * level);
    }
    data += "#150=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#103));\n";
    let back = solidcraft_ifc::import_ifc(&small_file(".MILLI.", &data)).unwrap();
    let wall = back.elements.iter().find(|e| e.source == "Mapped").unwrap();
    assert!(wall.incomplete);
    assert!(!wall.geometry.is_empty() && wall.geometry.len() <= 10_000, "{} solids", wall.geometry.len());
}

/// Bodies are named after their elements, a second one of a name numbered, and a number that
/// another element already has as its own name skipped.
#[test]
fn bodies_of_elements_with_one_name_are_numbered_past_names_in_use() {
    let walls = ["Wall", "Wall (2)", "Wall", "Wall", "Wall (3)"]
        .iter()
        .enumerate()
        .map(|(k, name)| format!("#{}=IFCWALL('00000000000000000000{:02}',$,'{name}',$,$,#8,#101,$,$);\n", 120 + k, 10 + k))
        .collect::<String>();
    let text = small_file(
        ".MILLI.",
        &format!(
            "#101=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));\n\
             #102=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#103));\n\
             #103=IFCEXTRUDEDAREASOLID(#104,#7,#105,100.);\n\
             #104=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,100.,100.);\n\
             #105=IFCDIRECTION((0.,0.,1.));\n{walls}"
        ),
    );
    let built = build(&text).unwrap();
    let names: Vec<&str> = built.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Wall", "Wall (2)", "Wall (3)", "Wall (4)", "Wall (3) (2)"]);
}

/// A body that lists an item the file does not hold, directly or in a representation it maps,
/// is read without it and said to be incomplete: the rest is not shown as the whole element.
#[test]
fn a_body_item_the_file_does_not_hold_leaves_the_body_incomplete() {
    let text = small_file(
        ".MILLI.",
        "#100=IFCWALL('0000000000000000000002',$,'Direct',$,$,#8,#101,$,$);\n\
         #101=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));\n\
         #102=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#103,#999));\n\
         #103=IFCEXTRUDEDAREASOLID(#104,#7,#105,100.);\n\
         #104=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,100.,100.);\n\
         #105=IFCDIRECTION((0.,0.,1.));\n\
         #110=IFCWALL('0000000000000000000003',$,'Mapped',$,$,#8,#111,$,$);\n\
         #111=IFCPRODUCTDEFINITIONSHAPE($,$,(#112));\n\
         #112=IFCSHAPEREPRESENTATION(#9,'Body','MappedRepresentation',(#113));\n\
         #113=IFCMAPPEDITEM(#114,#115);\n\
         #114=IFCREPRESENTATIONMAP(#7,#116);\n\
         #115=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#6,$,$);\n\
         #116=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#103,#998));\n",
    );
    let back = solidcraft_ifc::import_ifc(&text).unwrap();
    for (name, wall, missing) in [("Direct", "#100", "#999"), ("Mapped", "#110", "#998")] {
        let element = back.elements.iter().find(|e| e.source == name).unwrap();
        assert_eq!(element.geometry.len(), 1, "{name}: the item the file holds is read");
        assert!(element.incomplete, "{name}");
        assert!(back.issues.iter().any(|i| i.contains(wall) && i.contains(missing)), "{name}: {:?}", back.issues);
    }
}

/// An opening given as the eight corners of a box is cut as that box only where its faces close
/// it: one with a face missing is no solid, so the wall is left whole and said to be.
#[test]
fn an_opening_box_with_a_face_missing_is_not_cut_as_a_box() {
    let closed = "(1,3,2),(1,4,3),(5,6,7),(5,7,8),(1,2,6),(1,6,5),(3,4,8),(3,8,7),(1,5,8),(1,8,4),(2,3,7),(2,7,6)";
    let open = "(1,3,2),(1,4,3),(5,6,7),(5,7,8),(1,2,6),(1,6,5),(3,4,8),(3,8,7),(1,5,8),(1,8,4)";
    let text = small_file(
        ".MILLI.",
        &format!(
            "#101=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));\n\
             #102=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#103));\n\
             #103=IFCEXTRUDEDAREASOLID(#104,#7,#105,1000.);\n\
             #104=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,1000.,200.);\n\
             #105=IFCDIRECTION((0.,0.,1.));\n\
             #106=IFCCARTESIANPOINTLIST3D(((100.,-110.,100.),(300.,-110.,100.),(300.,110.,100.),(100.,110.,100.),\
             (100.,-110.,300.),(300.,-110.,300.),(300.,110.,300.),(100.,110.,300.)));\n\
             #110=IFCWALL('0000000000000000000110',$,'Closed',$,$,#8,#101,$,$);\n\
             #111=IFCOPENINGELEMENT('0000000000000000000111',$,$,$,$,#8,#112,$,.OPENING.);\n\
             #112=IFCPRODUCTDEFINITIONSHAPE($,$,(#113));\n\
             #113=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#114));\n\
             #114=IFCTRIANGULATEDFACESET(#106,$,$,({closed}),$);\n\
             #115=IFCRELVOIDSELEMENT('0000000000000000000115',$,$,$,#110,#111);\n\
             #120=IFCWALL('0000000000000000000120',$,'Open',$,$,#8,#101,$,$);\n\
             #121=IFCOPENINGELEMENT('0000000000000000000121',$,$,$,$,#8,#122,$,.OPENING.);\n\
             #122=IFCPRODUCTDEFINITIONSHAPE($,$,(#123));\n\
             #123=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#124));\n\
             #124=IFCTRIANGULATEDFACESET(#106,$,$,({open}),$);\n\
             #125=IFCRELVOIDSELEMENT('0000000000000000000125',$,$,$,#120,#121);\n"
        ),
    );
    let back = solidcraft_ifc::import_ifc(&text).unwrap();
    let wall = |name: &str| back.elements.iter().find(|e| e.source == name).unwrap();
    assert_eq!((wall("Closed").openings.len(), wall("Closed").cutters.len()), (1, 0), "a closed box is cut as one");
    assert!(wall("Open").openings.is_empty() && wall("Open").cutters.is_empty(), "an open box is no solid");
    assert!(back.issues.iter().any(|i| i.contains("could not be read") && i.contains("Open")), "{:?}", back.issues);
}

/// A cut the import refuses (here: a cutter of more faces than it takes on) leaves the result
/// incomplete, even when an earlier cut of the same result was made: what is shown is not the
/// finished Boolean.
#[test]
fn a_refused_cut_leaves_the_boolean_result_incomplete() {
    // A closed box of 200 mm, each face 23 by 23 squares: 6348 triangles.
    let (n, low, high) = (23, [100.0, -150.0, 400.0], [300.0, 150.0, 600.0]);
    let (mut points, mut triangles) = (Vec::new(), Vec::new());
    for k in 0..3 {
        let (u, v) = ((k + 1) % 3, (k + 2) % 3);
        for side in [low, high] {
            let first = points.len() + 1;
            for i in 0..=n {
                for j in 0..=n {
                    let mut p = side;
                    p[u] = low[u] + (high[u] - low[u]) * i as f64 / n as f64;
                    p[v] = low[v] + (high[v] - low[v]) * j as f64 / n as f64;
                    points.push(format!("({:?},{:?},{:?})", p[0], p[1], p[2]));
                }
            }
            let at = |i: usize, j: usize| first + i * (n + 1) + j;
            for i in 0..n {
                for j in 0..n {
                    let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                    let turned = |t: [usize; 3]| if side == high { t } else { [t[0], t[2], t[1]] };
                    for [x, y, z] in [turned([a, b, c]), turned([a, c, d])] {
                        triangles.push(format!("({x},{y},{z})"));
                    }
                }
            }
        }
    }
    assert!(triangles.len() > solidcraft_ifc::csg::MOST_TRIANGLES);
    let text = small_file(
        ".MILLI.",
        &format!(
            "#100=IFCWALL('0000000000000000000002',$,'Wall',$,$,#8,#101,$,$);\n\
             #101=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));\n\
             #102=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#130));\n\
             #103=IFCEXTRUDEDAREASOLID(#104,#7,#105,1000.);\n\
             #104=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,1000.,200.);\n\
             #105=IFCDIRECTION((0.,0.,1.));\n\
             #130=IFCBOOLEANRESULT(.DIFFERENCE.,#131,#150);\n\
             #131=IFCBOOLEANRESULT(.DIFFERENCE.,#103,#140);\n\
             #140=IFCEXTRUDEDAREASOLID(#141,#142,#105,200.);\n\
             #141=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,100.,400.);\n\
             #142=IFCAXIS2PLACEMENT3D(#143,$,$);\n\
             #143=IFCCARTESIANPOINT((-300.,0.,100.));\n\
             #150=IFCTRIANGULATEDFACESET(#151,$,$,({}),$);\n\
             #151=IFCCARTESIANPOINTLIST3D(({}));\n",
            triangles.join(","),
            points.join(",")
        ),
    );
    let back = solidcraft_ifc::import_ifc(&text).unwrap();
    let wall = &back.elements[0];
    assert!(back.issues.iter().any(|i| i.contains("#100") && i.contains("subtraction refused")), "{:?}", back.issues);
    assert!(wall.incomplete, "the refused cut is said");
    assert!(!wall.geometry.is_empty(), "what was read is kept");
}

#[test]
fn a_file_cut_short_anywhere_does_not_panic() {
    let text = file(IfcVersion::Ifc4);
    let ends: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    for end in ends.into_iter().step_by(7) {
        read(&text[..end]);
    }
}

#[test]
fn an_empty_direction_in_a_trimmed_profile_is_rejected_without_panicking() {
    let text = small_file(
        ".MILLI.",
        "\
        #100=IFCCARTESIANPOINT((0.,0.));\n#101=IFCDIRECTION(());\n#102=IFCVECTOR(#101,1.);\n\
        #103=IFCLINE(#100,#102);\n\
        #104=IFCTRIMMEDCURVE(#103,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(1.)),.T.,.PARAMETER.);\n\
        #105=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,$,#104);\n#106=IFCEXTRUDEDAREASOLID(#105,$,$,1.);\n\
        #107=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#106));\n#108=IFCPRODUCTDEFINITIONSHAPE($,$,(#107));\n\
        #109=IFCWALL('0000000000000000000002',$,'Bad',$,$,#8,#108,$,$);",
    );
    let result = solidcraft_ifc::import_ifc(&text).expect("malformed geometry is reported, not a panic");
    assert!(result.elements[0].geometry.is_empty());
    assert!(result.elements[0].incomplete);
    assert!(result.issues.iter().any(|issue| issue.contains("profile curve")));
}

#[test]
fn a_file_with_a_line_removed_or_mangled_does_not_panic() {
    for version in [IfcVersion::Ifc2x3, IfcVersion::Ifc4] {
        let text = file(version);
        let lines: Vec<&str> = text.lines().collect();
        let without = |skip: usize| lines.iter().enumerate().filter(|(at, _)| *at != skip).map(|(_, line)| *line).collect::<Vec<_>>().join("\n");
        let with = |at: usize, line: String| {
            let mut changed: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
            changed[at] = line;
            changed.join("\n")
        };
        for (at, line) in lines.iter().enumerate() {
            read(&without(at));
            // Its arguments gone, of the wrong kind, pointing nowhere or at itself, and its numbers
            // made huge, tiny and not numbers.
            let Some((head, _)) = line.split_once('(') else { continue };
            read(&with(at, format!("{head}();")));
            read(&with(at, format!("{head}($,$,$,$,$,$,$,$,$,$,$,$);")));
            read(&with(at, format!("{head}(*,(),((),()),'',.T.,1,1.,#1,#999999,(#1,#2,#3),$,$);")));
            read(&with(at, line.replace('#', "#9")));
            read(&with(at, line.replace("0.", "1.E308")));
            read(&with(at, line.replace("0.", "-1.E-320")));
            read(&with(at, line.replace(['1', '2', '3'], "0")));
            read(&with(at, line.replace(',', ",,")));
            if let Some(id) = line.split('=').next().filter(|id| id.starts_with('#')) {
                // Every reference in the file pointing at this line: cycles.
                read(&text.replace("(#", &format!("({id},#")));
            }
        }
    }
}
