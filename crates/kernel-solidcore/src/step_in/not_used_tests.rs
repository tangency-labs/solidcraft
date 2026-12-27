use super::super::{p21, step_import, step_import_selection_shared, step_read_pmi, store};
use super::*;

/// The entities `data` as an exchange structure.
fn file(data: &str) -> Exchange {
    p21::parse(&format!("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n")).unwrap()
}

/// What is not used of the entities `data`, as `(kind, count)` pairs.
fn counts(data: &str) -> Vec<(NotUsedKind, usize)> {
    find(&file(data)).iter().map(|n| (n.kind, n.count)).collect()
}

/// One of each: a hinge between two links, a counterbored hole placed once, a harness segment
/// between two nodes, a ply table, a setup for additive manufacturing, a process plan, a
/// requirement and a point cloud, with some of the helper records they come with.
const EIGHT_KINDS: &str = "\
#9001=KINEMATIC_LINK('base',#1);
#9002=KINEMATIC_LINK('lid',#1);
#9003=KINEMATIC_JOINT('hinge',#9001,#9002);
#9004=(GEOMETRIC_REPRESENTATION_ITEM()ITEM_DEFINED_TRANSFORMATION('hinge','',#1,#1)KINEMATIC_PAIR(#9003)LOW_ORDER_KINEMATIC_PAIR(.F.,.F.,.F.,.F.,.F.,.T.)REPRESENTATION_ITEM('hinge')REVOLUTE_PAIR());
#9010=EXPLICIT_ROUND_HOLE('','',$,$,$,$);
#9011=COUNTERBORE_HOLE_DEFINITION('M6','',(#9010),$,$,$,$,.T.);
#9012=COUNTERBORE_HOLE_OCCURRENCE('M6','',#1,.T.,#9011);
#9020=HARNESS_NODE('X1','',#1,.T.);
#9021=HARNESS_NODE('X2','',#1,.T.);
#9022=HARNESS_SEGMENT('W1','',#1,.T.);
#9030=PLY_LAMINATE_TABLE('plies','',#1,#1);
#9031=PLY_LAMINATE_SEQUENCE_DEFINITION('plies','',#1,#1);
#9040=ADDITIVE_MANUFACTURING_SETUP('setup','','',(#1));
#9050=PRODUCT_PROCESS_PLAN('plan','',#1,'1');
#9060=PRODUCT('REQ-1','max. mass','',(#1));
#9061=PRODUCT_RELATED_PRODUCT_CATEGORY('requirement','',(#9060));
#9062=REQUIREMENT_ASSIGNMENT('','');
#9063=ASSIGNED_REQUIREMENT(#9062,(#9065));
#9064=PRODUCT_DEFINITION_FORMATION('1','',#9060);
#9065=PRODUCT_DEFINITION('','',#9064,#1);
#9070=POINT_CLOUD_DATASET('scan',((0.,0.,0.),(1.,0.,0.)));
";

/// A 40 × 30 × 10 mm block as SolidCraft writes it, with `more` entities after its own.
fn block_with(more: &str) -> String {
    let block = crate::box_solid(solidcore_record::Vec3::ZERO, solidcore_record::Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let text = crate::step_export(&[&block], "block").unwrap();
    let (head, tail) = text.rsplit_once("ENDSEC;").unwrap();
    format!("{head}{more}ENDSEC;{tail}")
}

/// #39233: each kind once, in the kinds' order, under the names of the records that stand for it:
/// neither the hinge's links, joint and general records nor the hole's definition count again.
#[test]
fn a_file_with_a_hinge_a_harness_and_more_names_each_kind_once() {
    let import = step_import(&block_with(EIGHT_KINDS)).unwrap();
    let one = |kind, record: &str| NotUsed { kind, count: 1, records: vec![record.into()], more_records: 0 };
    assert_eq!(
        import.not_used,
        [
            one(NotUsedKind::Joint, "KINEMATIC_PAIR"),
            one(NotUsedKind::HoleFeature, "COUNTERBORE_HOLE_OCCURRENCE"),
            one(NotUsedKind::WireHarness, "HARNESS_SEGMENT"),
            one(NotUsedKind::PlyTable, "PLY_LAMINATE_TABLE"),
            one(NotUsedKind::AdditiveSetup, "ADDITIVE_MANUFACTURING_SETUP"),
            one(NotUsedKind::ProcessPlan, "PRODUCT_PROCESS_PLAN"),
            one(NotUsedKind::Requirement, "PRODUCT_RELATED_PRODUCT_CATEGORY"),
            one(NotUsedKind::PointCloud, "POINT_CLOUD_DATASET"),
        ]
    );
    // It is no warning, and the block came in as without them.
    let plain = step_import(&block_with("")).unwrap();
    assert_eq!((&import.warnings, &import.report.issues), (&plain.warnings, &plain.report.issues));
    assert_eq!(import.bodies.len(), 1);
    // One body of the file was asked for: the rest is left out on purpose.
    assert!(step_import_selection_shared(&block_with(EIGHT_KINDS), Some(0)).unwrap().not_used.is_empty());
}

/// A plain part says nothing, with the papers, units and styles files come with.
#[test]
fn a_plain_part_has_nothing_that_was_not_used() {
    assert_eq!(step_import(&block_with("")).unwrap().not_used, []);
    let papers = "\
#1=APPROVAL_STATUS('approved');
#2=APPROVAL(#1,'');
#3=CC_DESIGN_APPROVAL(#2,(#1));
#4=PERSON('1','A','B',$,$,$);
#5=ORGANIZATION('1','A','');
#6=PERSON_AND_ORGANIZATION(#4,#5);
#7=CALENDAR_DATE(2026,1,1);
#8=SECURITY_CLASSIFICATION('','',#1);
#9=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#10=DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);
#11=PRODUCT_RELATED_PRODUCT_CATEGORY('part','',(#1));
#12=CAMERA_MODEL_D3('',#1,#1);
#13=EDGE_WITH_LENGTH('',#1,#1,5.);
";
    assert_eq!(counts(papers), []);
}

/// 100,000 records under names nobody knows are one short entry: a few of the names, the most
/// frequent first, and how many more there are.
#[test]
fn many_unknown_records_are_one_short_entry() {
    let mut data: String = (1..=100_000).map(|i| format!("#{i}=VENDOR_THING_{i:06}();\n")).collect();
    let long = "X".repeat(10_000);
    data.push_str(&format!("#100001=VENDOR_THING_000777();\n#100002={long}();\n#100003={long}();\n#100004={long}();\n"));
    let found = find(&file(&data));
    let [other] = &found[..] else { panic!("one entry: {}", found.len()) };
    assert_eq!((other.kind, other.count, other.more_records), (NotUsedKind::Other, 100_004, 100_001 - NAMES));
    assert_eq!(other.records, [format!("{}…", "X".repeat(NAME_CHARS)), "VENDOR_THING_000777".into(), "VENDOR_THING_000001".into()]);
}

/// A hole that is only defined counts by its definition, and records that belong to a kind the
/// file has none of are not passed over: they are counted as other ones.
#[test]
fn a_kind_without_its_main_record_is_still_counted() {
    assert_eq!(counts("#1=ROUND_HOLE('','',$,$);\n#2=ROUND_HOLE('','',$,$);"), [(NotUsedKind::HoleFeature, 2)]);
    assert_eq!(counts("#1=KINEMATIC_JOINT('',$,$);\n#2=KINEMATIC_LINK('',$);"), [(NotUsedKind::Joint, 1)]);
    let links = find(&file("#1=KINEMATIC_LINK('',$);\n#2=KINEMATIC_LINK('',$);\n#3=HARNESS_NODE('','',$,.T.);"));
    let [other] = &links[..] else { panic!("{links:?}") };
    assert_eq!((other.kind, other.count), (NotUsedKind::Other, 3));
    assert_eq!(other.records, ["KINEMATIC_LINK", "HARNESS_NODE"]);
}

/// Two records are one thing only when the file ties them, not because they are of one kind: a
/// joint without a pair, a hole that is only defined, a document without a file and an assignment
/// without its requirement count beside others that have theirs.
#[test]
fn records_of_a_kind_are_one_thing_only_when_the_file_ties_them() {
    use NotUsedKind::{Document, HoleFeature, Joint, Requirement};
    let joints = "\
#1=KINEMATIC_JOINT('a',$,$);
#2=KINEMATIC_JOINT('b',$,$);
#3=REVOLUTE_PAIR('','',$,$,#1);
";
    assert_eq!(counts(joints), [(Joint, 2)]);
    // A hole of a part, one made in the assembly, and their one definition with its bore.
    let holes = "\
#1=EXPLICIT_ROUND_HOLE('','',$,$,$,$);
#2=COUNTERBORE_HOLE_DEFINITION('M6','',$,(#1),$,$,$,$,.T.);
#3=COUNTERBORE_HOLE_OCCURRENCE('','',$,.T.,#2);
#4=COUNTERBORE_HOLE_OCCURRENCE_IN_ASSEMBLY('','',$,.T.,#2,($));
";
    assert_eq!(counts(holes), [(HoleFeature, 2)]);
    // Another definition that nobody places, and its bore.
    let defined = format!("{holes}#5=COUNTERBORE_HOLE_DEFINITION('M8','',$,(#6),$,$,$,$,.T.);\n#6=EXPLICIT_ROUND_HOLE('','',$,$,$,$);\n");
    assert_eq!(counts(&defined), [(HoleFeature, 3)]);
    // A document that the product with the file is, by its definition, its version or itself.
    let document = |tie: &str| {
        format!(
            "#1=DOCUMENT_FILE('a.pdf','','',$,'',$);\n#2=DOCUMENT('A','','',$);\n#3=PRODUCT('A','','',($));\n\
             #4=PRODUCT_DEFINITION_FORMATION('1','',#3);\n#5=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('','',#4,$,(#1));\n{tie}"
        )
    };
    assert_eq!(counts(&document("")), [(Document, 2)]);
    for to in ["#3", "#4", "#5"] {
        assert_eq!(counts(&document(&format!("#6=DOCUMENT_PRODUCT_EQUIVALENCE('','',#2,{to});"))), [(Document, 1)], "{to}");
        let parts = format!("#6=(DOCUMENT_PRODUCT_ASSOCIATION('','',#2,{to})DOCUMENT_PRODUCT_EQUIVALENCE());");
        assert_eq!(counts(&document(&parts)), [(Document, 1)], "{to}");
    }
    // About the product, or of another one: a document of its own.
    for other in ["#6=DOCUMENT_PRODUCT_ASSOCIATION('','',#2,#3);", "#6=DOCUMENT_PRODUCT_EQUIVALENCE('','',#2,#7);\n#7=PRODUCT('B','','',($));"] {
        assert_eq!(counts(&document(other)), [(Document, 2)], "{other}");
    }
    let requirements = "\
#1=PRODUCT('REQ-1','','',($));
#2=PRODUCT_RELATED_PRODUCT_CATEGORY('requirement','',(#1));
#3=PRODUCT_DEFINITION_FORMATION('1','',#1);
#4=PRODUCT_DEFINITION('','',#3,$);
#5=REQUIREMENT_ASSIGNMENT('','');
#6=ASSIGNED_REQUIREMENT(#5,(#4));
#7=REQUIREMENT_ASSIGNMENT('','');
#8=(ASSIGNED_REQUIREMENT((#4))GROUP_ASSIGNMENT(#7));
";
    assert_eq!(counts(requirements), [(Requirement, 1)]);
    assert_eq!(counts(&format!("{requirements}#9=REQUIREMENT_ASSIGNMENT('','');\n")), [(Requirement, 2)]);
}

/// A saved view is a camera with a name; a requirement is a product, once however many categories
/// name it.
#[test]
fn saved_views_and_requirements_are_told_by_what_they_say() {
    let views = "\
#1=CAMERA_MODEL_D3('Front',$,$);
#2=CAMERA_MODEL_D3(' ',$,$);
#3=(CAMERA_MODEL()CAMERA_MODEL_D3($,$)CAMERA_MODEL_D3_MULTI_CLIPPING((#1))GEOMETRIC_REPRESENTATION_ITEM()REPRESENTATION_ITEM('Section A'));
#4=PRODUCT_RELATED_PRODUCT_CATEGORY('Requirement','',(#5,#6,#5));
#7=(PRODUCT_CATEGORY('requirement','')PRODUCT_RELATED_PRODUCT_CATEGORY((#6,#8)));
";
    assert_eq!(counts(views), [(NotUsedKind::Requirement, 3), (NotUsedKind::SavedView, 2)]);
}

/// The PMI is counted as its reader takes it: every item that reader brings or lists is one.
#[test]
fn the_pmi_count_is_what_the_pmi_reader_reads_or_lists() {
    // Two datums and four tolerances (docs/formats/step-pmi.md).
    let sample = include_str!("../../../../docs/formats/samples/pmi-block.step");
    let import = step_import(sample).unwrap();
    let [pmi] = &import.not_used[..] else { panic!("{:?}", import.not_used) };
    assert_eq!((pmi.kind, pmi.count), (NotUsedKind::Pmi, 6));
    let read = step_read_pmi(sample, &import.bodies).unwrap();
    assert_eq!(read.pmi.datums.len() + read.pmi.tolerances.len() + read.pmi.dimensions.len() + read.not_read.len(), 6);
    // A text note and a callout that is only drawn, which have no record of their own.
    let graphical = "\
#1=PROPERTY_DEFINITION('semantic text','',$);
#2=ANNOTATION_CURVE_OCCURRENCE('',$,$);
#3=DRAUGHTING_CALLOUT('',(#2));
";
    assert_eq!(find(&file(graphical)), [NotUsed { kind: NotUsedKind::Pmi, count: 2, records: Vec::new(), more_records: 0 }]);
}

/// A kept import still says what was not used.
#[test]
fn a_kept_import_keeps_what_was_not_used() {
    let import = step_import(&block_with(EIGHT_KINDS)).unwrap();
    assert_eq!(import.not_used.len(), 8);
    assert_eq!(store::decode(&store::encode(&import).unwrap()).unwrap().not_used, import.not_used);
}

/// A block minus a cylinder, as a Boolean tree.
const TREE: &str = "\
#9101=BLOCK('',#1,10.,20.,5.);
#9102=RIGHT_CIRCULAR_CYLINDER('',#1,5.,2.);
#9103=BOOLEAN_RESULT('',.DIFFERENCE.,#9101,#9102);
#9104=CSG_SOLID('Csg',#9103);
";

/// A wire: a disk moved along a line of two points.
const WIRE: &str = "#9111=POLYLINE('',(#1,#1));\n#9112=SWEPT_DISK_SOLID('Wire',#9111,1.5,$,0.,1.);\n";

/// Why a file with the entities `data` and no body to read is refused.
fn refused(data: &str) -> String {
    let schema = "FILE_DESCRIPTION((''),'2;1');\nFILE_NAME('','',(''),(''),'','','');\nFILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 3 1 4 }'));";
    let text = format!("ISO-10303-21;\nHEADER;\n{schema}\nENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n");
    step_import(&text).expect_err("nothing to import").to_string()
}

/// #40824: a solid given as a Boolean tree is named beside a body that came in, as one solid and
/// not as the three it is made of, and is no warning.
#[test]
fn a_boolean_tree_beside_a_body_is_one_solid_not_used() {
    let import = step_import(&block_with(TREE)).unwrap();
    let tree = NotUsed { kind: NotUsedKind::ConstructedSolid, count: 1, records: vec!["BOOLEAN_RESULT".into()], more_records: 0 };
    assert_eq!((import.bodies.len(), &import.not_used), (1, &vec![tree]));
    assert_eq!(import.warnings, step_import(&block_with("")).unwrap().warnings);
    assert!(step_import_selection_shared(&block_with(TREE), Some(0)).unwrap().not_used.is_empty());
}

/// #40824: a file with nothing else says what it has, not that it has no solids.
#[test]
fn a_file_of_shapes_that_cannot_be_read_says_which() {
    let says = |data: &str, has: &str| {
        let error = refused(data);
        assert!(error.ends_with(&format!("STEP import: no bodies (the file has {has}, which SolidCraft can't read yet)")), "{error}");
    };
    says(&format!("{TREE}#1=CSG_SHAPE_REPRESENTATION('',(#9104),$);"), "1 solid given as a Boolean tree");
    says(&format!("{WIRE}#1=SHAPE_REPRESENTATION('',(#9112),$);"), "1 solid given as a swept profile");
    // Outside any representation too.
    says(&format!("{TREE}{WIRE}"), "1 solid given as a Boolean tree and 1 solid given as a swept profile");
    says("#1=BLOCK('',$,1.,2.,3.);\n#2=CSG_SOLID('',#1);\n#3=SPHERE('',2.,$);", "2 solids given as basic shapes");
    says("#1=SPHERICAL_VOLUME('',$,2.);\n#2=CURVE_BOUNDED_SURFACE('',$,(),.F.);", "1 volume for analysis and 1 surface bounded by curves");
    let curve = "#1=POLYLINE('',(#4,#4));\n#2=GEOMETRIC_CURVE_SET('Axis',(#1));\n#3=SHAPE_REPRESENTATION('',(#2,#9104),$);\n";
    says(&format!("{TREE}{curve}"), "1 solid given as a Boolean tree and 1 free curve(s) (\"Axis\")");
    // What failed comes first.
    let failed = refused(&format!("{TREE}#1=MANIFOLD_SOLID_BREP('Box',#2);\n#3=SHAPE_REPRESENTATION('',(#1,#9104),$);"));
    assert!(failed.contains("'Box'") && failed.contains("; the file has 1 solid given as a Boolean tree, which"), "{failed}");
    assert!(refused("#1=DIRECTION('',(1.,0.,0.));").contains("no bodies (the file has no solids)"));
}

/// What a solid is made of belongs to it, however deep it goes, and a tree that contains itself is
/// still one solid.
#[test]
fn a_solid_is_counted_without_what_it_is_made_of() {
    let solids = |data: &str| match counts(data)[..] {
        [] => 0,
        [(NotUsedKind::ConstructedSolid, count)] => count,
        ref more => panic!("{more:?}"),
    };
    // A copy, and the solid it is a copy of when that one is in the shape itself.
    let copy = format!("{TREE}#1=SOLID_REPLICA('',#9104,$);\n");
    assert_eq!(solids(&copy), 1);
    assert_eq!(solids(&format!("{copy}#2=SHAPE_REPRESENTATION('',(#9104,#1),$);")), 2);
    assert_eq!(solids(&format!("{TREE}#1=SHAPE_REPRESENTATION('',(#9101,#9102,#9103,#9104),$);")), 1);
    // A cut by a half space, and the profile of an extrusion, which is a bounded surface.
    assert_eq!(solids("#1=BLOCK('',$,1.,1.,1.);\n#2=HALF_SPACE_SOLID('',$,.T.);\n#3=BOOLEAN_RESULT('',.DIFFERENCE.,#1,#2);"), 1);
    assert_eq!(solids("#1=CURVE_BOUNDED_SURFACE('',$,(),.F.);\n#2=EXTRUDED_AREA_SOLID('',#1,$,$,5.);"), 1);
    // The same as a complex instance.
    let complex = "#9=(CSG_SOLID(#9103)GEOMETRIC_REPRESENTATION_ITEM()REPRESENTATION_ITEM('')SOLID_MODEL());\n";
    assert_eq!(solids(&TREE.replace("#9104=CSG_SOLID('Csg',#9103);\n", complex)), 1);
    // Trees that contain themselves, with nothing outside them and as a solid.
    let ring = "#1=BLOCK('',$,1.,1.,1.);\n#2=BOOLEAN_RESULT('',.UNION.,#1,#3);\n#3=BOOLEAN_RESULT('',.UNION.,#2,#1);\n";
    assert_eq!(solids(ring), 1);
    assert_eq!(solids(&format!("{ring}#4=CSG_SOLID('',#3);")), 1);
    assert_eq!(solids("#1=BOOLEAN_RESULT('',.UNION.,#1,#1);"), 1);
    assert_eq!(solids("#1=CSG_SOLID('',#1);"), 1);
    // A ring and a block both of its trees are made of, whatever the numbers.
    for [a, b, block] in [[1, 2, 3], [1, 3, 2], [2, 3, 1]] {
        let ring = format!("#{a}=BOOLEAN_RESULT('',.UNION.,#{b},#{block});\n#{b}=BOOLEAN_RESULT('',.UNION.,#{a},#{block});\n");
        assert_eq!(solids(&format!("{ring}#{block}=BLOCK('',$,1.,1.,1.);")), 1, "{a} {b} {block}");
    }
    // A tree of 100,000 steps, each joined to the one before.
    let mut deep = String::from("#1=BLOCK('',$,1.,1.,1.);\n");
    deep.extend((2..=100_001).map(|i| format!("#{i}=BOOLEAN_RESULT('',.UNION.,#{},#1);\n", i - 1)));
    assert_eq!(solids(&deep), 1);
    assert!(refused(&deep).contains("(the file has 1 solid given as a Boolean tree, which"));
    // The steps of a construction history made what the file has as a body.
    let history = format!("{TREE}#1=PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE('',(#9104),(),'');");
    assert_eq!(counts(&history), [(NotUsedKind::Other, 1)]);
    // A step that the shape itself lists is a solid that did not come in.
    let listed = format!("{history}\n#2=SHAPE_REPRESENTATION('',(#9104),$);");
    assert_eq!(counts(&listed), [(NotUsedKind::ConstructedSolid, 1), (NotUsedKind::Other, 1)]);
}

/// A surface of a kind that can't be read is named where nothing else says so: a face on it has a
/// warning of its own.
#[test]
fn a_surface_that_cannot_be_read_is_named_unless_a_face_lies_on_it() {
    let surface = "#1=CURVE_BOUNDED_SURFACE('',$,(),.F.);\n";
    assert_eq!(counts(&format!("{surface}#2=GEOMETRIC_SET('',(#1));")), [(NotUsedKind::UnsupportedSurface, 1)]);
    assert_eq!(counts(&format!("{surface}#2=ADVANCED_FACE('',(),#1,.T.);")), []);
    assert_eq!(counts(&format!("{surface}#2=ADVANCED_FACE('',(),#1,.T.);\n#3=SHAPE_REPRESENTATION('',(#1),$);")), [], "listed too");
    // The same through a surface that is another one trimmed, offset or copied, which is not one
    // more: on a face, in a composite surface and in a set.
    for between in ["RECTANGULAR_TRIMMED_SURFACE('',#1,0.,1.,0.,1.,.T.,.T.)", "OFFSET_SURFACE('',#1,1.,.F.)", "SURFACE_REPLICA('',#1,$)"] {
        let made = format!("{surface}#2={between};\n");
        assert_eq!(counts(&format!("{made}#3=ADVANCED_FACE('',(),#2,.T.);")), [], "{between}");
        let patch = "#3=SURFACE_PATCH(#2,.CONTINUOUS.,.CONTINUOUS.,.T.,.T.);\n#4=RECTANGULAR_COMPOSITE_SURFACE('',((#3)));";
        assert_eq!(counts(&format!("{made}{patch}")), [(NotUsedKind::UnsupportedSurface, 1)], "{between}");
        assert_eq!(counts(&format!("{made}#3=GEOMETRIC_SET('',(#2));")), [(NotUsedKind::UnsupportedSurface, 1)], "{between}");
    }
    // A composite surface and its patches are one, also when it contains itself.
    let patches = "#2=SURFACE_PATCH(#1,.CONTINUOUS.,.CONTINUOUS.,.T.,.T.);\n#3=RECTANGULAR_COMPOSITE_SURFACE('',((#2)));\n";
    let found = find(&file(&format!("{surface}{patches}")));
    assert_eq!(
        found,
        [NotUsed { kind: NotUsedKind::UnsupportedSurface, count: 1, records: vec!["RECTANGULAR_COMPOSITE_SURFACE".into()], more_records: 0 }]
    );
    assert_eq!(counts(&patches.replace("(#1,", "(#3,")), [(NotUsedKind::UnsupportedSurface, 1)]);
    // Rational ones are complex instances, one for each.
    let rational = "\
#1=(BOUNDED_SURFACE()GEOMETRIC_REPRESENTATION_ITEM()LOCALLY_REFINED_SPLINE_SURFACE()RATIONAL_LOCALLY_REFINED_SPLINE_SURFACE()REPRESENTATION_ITEM('')SURFACE());
#2=(B_SPLINE_VOLUME()B_SPLINE_VOLUME_WITH_KNOTS()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_VOLUME()REPRESENTATION_ITEM('')VOLUME());
";
    assert_eq!(counts(rational), [(NotUsedKind::UnsupportedSurface, 1), (NotUsedKind::AnalysisVolume, 1)]);
}

/// Each name is in one list, and names a record of ISO's list or of an earlier edition.
#[test]
fn every_listed_record_has_one_class() {
    let mut names: Vec<&str> = KINDS.iter().flat_map(|w| w.main.iter().copied().flatten().chain(w.parts)).copied().collect();
    names.extend(CAMERAS.iter().chain(MEANT).chain(UNLISTED));
    names.extend(unread_shapes::names());
    let distinct: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(distinct.len(), names.len());
    let listed = p21::listed_names();
    assert!(UNLISTED.iter().all(|name| !listed.contains(name)));
    assert!(MEANT.iter().chain(CAMERAS).all(|name| listed.contains(name)));
    assert!(unread_shapes::names().all(|name| listed.contains(name)));
    // What the reader takes in is never listed.
    for used in ["PRODUCT", "SHAPE_ASPECT", "STYLED_ITEM", "PROPERTY_DEFINITION", "PRESENTATION_LAYER_ASSIGNMENT", "TESSELLATED_SOLID", "SEAM_EDGE"] {
        assert_eq!(class_of(used, &listed), Class::Quiet, "{used}");
    }
}
