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
#9063=ASSIGNED_REQUIREMENT(#9062,(#1));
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

/// Each name is in one list, and names a record of ISO's list or of an earlier edition.
#[test]
fn every_listed_record_has_one_class() {
    let mut names: Vec<&str> = KINDS.iter().flat_map(|w| w.main.iter().copied().flatten().chain(w.parts)).copied().collect();
    names.extend(CAMERAS.iter().chain(MEANT).chain(EARLIER));
    let distinct: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(distinct.len(), names.len());
    assert!(EARLIER.iter().all(|name| !p21::is_listed_name(name)));
    assert!(MEANT.iter().chain(CAMERAS).all(|name| p21::is_listed_name(name)));
    // What the reader takes in is never listed.
    for used in ["PRODUCT", "SHAPE_ASPECT", "STYLED_ITEM", "PROPERTY_DEFINITION", "PRESENTATION_LAYER_ASSIGNMENT", "TESSELLATED_SOLID", "SEAM_EDGE"] {
        assert_eq!(class_of(used), Class::Quiet, "{used}");
    }
}
