use super::super::{StepReading, p21, step_import, step_import_selection_shared, step_read_pmi, store};
use super::*;

/// The entities `data` as an exchange structure.
fn file(data: &str) -> Exchange {
    p21::parse(&format!("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n")).unwrap()
}

/// [`super::find`] with nobody to stop it.
fn find(ex: &Exchange) -> Vec<NotUsed> {
    super::find(ex, &|| false).unwrap()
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

/// An assembly that has a sub-assembly twice, by #11 and #12, and in it a part twice, by #21 and
/// #22, the part's body #30, one of its faces #31 and the body's grey style #40, with colours and
/// style lists to use: #51 grey, #52 red, #53 red and see-through, #54 a red line, #55 none.
fn placed(more: &str) -> Vec<(NotUsedKind, usize, Vec<String>)> {
    let place = |id: u64| {
        format!(
            "#{id}=(REPRESENTATION_RELATIONSHIP('','',$,$)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION($)SHAPE_REPRESENTATION_RELATIONSHIP());\n\
             #1{id}=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{id},$);\n"
        )
    };
    let fill = |id: u64, colour: &str, more: &str| {
        format!(
            "#{id}=PRESENTATION_STYLE_ASSIGNMENT((#{id}1));\n#{id}1=SURFACE_STYLE_USAGE(.BOTH.,#{id}2);\n#{id}2=SURFACE_SIDE_STYLE('',(#{id}3{more}));\n\
             #{id}3=SURFACE_STYLE_FILL_AREA(#{id}4);\n#{id}4=FILL_AREA_STYLE('',(#{id}5));\n#{id}5=FILL_AREA_STYLE_COLOUR('',#{id}6);\n#{id}6=COLOUR_RGB('',{colour});\n"
        )
    };
    let assembly: String = [11, 12, 21, 22].map(place).concat();
    let styles = fill(51, "0.5,0.5,0.5", "") + &fill(52, "1.,0.,0.", "") + &fill(53, "1.,0.,0.", ",#539");
    let data = format!(
        "{assembly}{styles}#539=SURFACE_STYLE_RENDERING_WITH_PROPERTIES($,#536,(#538));\n#538=SURFACE_STYLE_TRANSPARENT(0.5);\n\
         #54=PRESENTATION_STYLE_ASSIGNMENT((#541));\n#541=CURVE_STYLE('',$,$,#526);\n#55=PRESENTATION_STYLE_ASSIGNMENT((NULL_STYLE(.NULL.)));\n\
         #40=STYLED_ITEM('',(#51),#30);\n#60=DRAUGHTING_MODEL('view',(),$);\n{more}"
    );
    find(&file(&data)).into_iter().map(|n| (n.kind, n.count, n.records)).collect()
}

/// #40822: a colour a file gives one placement of a part is counted once for the placement, by
/// the whole way to it, however many styles say so; one that changes nothing is not counted.
#[test]
fn the_colour_of_a_single_placement_is_counted_once() {
    let style = |id: u64, look: u64, item: u64, replaced: u64, context: &str| {
        format!("#{id}=CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM('',(#{look}),#{item},#{replaced},({context}));\n")
    };
    let coloured = |count: usize| vec![(NotUsedKind::PlacementColor, count, vec!["CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM".to_string()])];
    assert_eq!(placed(""), []);
    // One of the four, then the same place of the other sub-assembly, then its other part.
    let one = style(70, 52, 30, 40, "#11,#21");
    assert_eq!(placed(&one), coloured(1));
    let two = one.clone() + &style(71, 52, 30, 40, "#12,#21");
    assert_eq!(placed(&two), coloured(2));
    assert_eq!(placed(&(two + &style(72, 52, 30, 40, "#12,#22"))), coloured(3));
    // A face of the placed body over the body's own, and the placements named by the records that
    // place them.
    let again = style(71, 53, 31, 70, "#11,#21") + &style(72, 52, 31, 40, "#111,#121");
    assert_eq!(placed(&(one.clone() + &again)), coloured(1));
    // A mapped item places a part too.
    assert_eq!(placed(&("#23=MAPPED_ITEM('',$,$);\n".to_string() + &style(70, 52, 30, 40, "#23"))), coloured(1));
    // See-through is a look of its own; the grey it has already, a line's colour and none are not.
    assert_eq!(placed(&(style(70, 53, 30, 71, "#21") + "#71=STYLED_ITEM('',(#52),#30);\n")), coloured(1));
    for look in [51, 54, 55] {
        assert_eq!(placed(&style(70, look, 30, 40, "#11,#21")), [], "#{look}");
    }
    // The look of a saved view, not of a placement.
    assert_eq!(placed(&style(70, 52, 30, 40, "#60")), []);
}

/// #40822: so is whether a placement is hidden, where the part is not: hidden for good or in one
/// view, or shown while the part is hidden.
#[test]
fn the_visibility_of_a_single_placement_is_counted_once() {
    use NotUsedKind::{PlacementColor, PlacementVisibility};
    let style = |look: u64| format!("#70=CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM('',(#{look}),#30,#40,(#11,#21));\n");
    let hidden = |record: &str| vec![(PlacementVisibility, 1, vec![record.to_string()])];
    // The hidden placement repeats the part's own style, as the practice has it, or has none.
    for look in [51, 55] {
        assert_eq!(placed(&(style(look) + "#80=INVISIBILITY((#70));\n")), hidden("INVISIBILITY"));
        assert_eq!(placed(&(style(look) + "#80=CONTEXT_DEPENDENT_INVISIBILITY((#70),#60);\n")), hidden("CONTEXT_DEPENDENT_INVISIBILITY"));
        let both = "#80=INVISIBILITY((#70));\n#81=CONTEXT_DEPENDENT_INVISIBILITY((#70),#60);\n";
        assert_eq!(placed(&(style(look) + both)), hidden("INVISIBILITY"));
    }
    let own = "CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM";
    let coloured = (PlacementColor, 1, vec![own.to_string()]);
    assert_eq!(placed(&(style(52) + "#80=INVISIBILITY((#70));\n")), [vec![coloured.clone()], hidden("INVISIBILITY")].concat());
    // The part is hidden: shown there alone, or hidden there too.
    assert_eq!(placed(&(style(55) + "#80=INVISIBILITY((#40));\n")), hidden(own));
    assert_eq!(placed(&(style(55) + "#80=INVISIBILITY((#40,#70));\n")), []);
    // The part is hidden in a view, which says nothing of the placement.
    assert_eq!(placed(&(style(52) + "#80=CONTEXT_DEPENDENT_INVISIBILITY((#40),#60);\n")), [coloured]);
    assert_eq!(placed("#80=INVISIBILITY((#40));\n"), []);
}

/// A style for a placement the file does not have is left out, and records that name nothing,
/// themselves or each other do no harm.
#[test]
fn a_look_of_no_placement_is_left_out() {
    for context in ["(#9999)", "(#11,#9999)", "()", "$", "*", "#21", "(#30)", "('')", "((#21))"] {
        let style = format!("#70=CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM('',(#52),#30,#40,{context});\n#80=INVISIBILITY((#70));\n");
        assert_eq!(placed(&style), [], "{context}");
    }
    let one = |values: &str| placed(&format!("#70=CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM({values});\n")).len();
    assert_eq!(["", "$", "'',$,$,$,(#21)", "'',(#9999),#30,#40,(#21)"].map(one), [0; 4]);
    assert_eq!(["'',(#52),#9999,#9998,(#21)", "'',(#52),$,$,(#21)", "'',(#52),#30,#70,(#21)"].map(one), [1; 3]);
    let ring = "#70=CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM('',(#52),#30,#71,(#21));\n#71=CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM('',(#53),#30,#70,(#21));\n\
                #80=INVISIBILITY((#80,#70,#9999));\n#81=INVISIBILITY($);\n#82=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION();\n";
    let counts: Vec<_> = placed(ring).into_iter().map(|(kind, count, _)| (kind, count)).collect();
    assert_eq!(counts, [(NotUsedKind::PlacementColor, 1), (NotUsedKind::PlacementVisibility, 1)]);
}

/// A placement whose own record places it by a relationship the file does not have, or by none, is
/// one the file does not have either.
#[test]
fn a_look_of_a_placement_without_its_relationship_is_left_out() {
    let style = |context: &str, placing: &str| {
        placed(&format!(
            "#90=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION({placing},$);\n\
             #70=CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM('',(#52),#30,#40,({context}));\n#80=INVISIBILITY((#70));\n"
        ))
    };
    for context in ["#90", "#11,#90", "#90,#21"] {
        assert_eq!(style(context, "#21").len(), 2, "{context}");
        for placing in ["#9999", "$", "*", "''"] {
            assert_eq!(style(context, placing), [], "{context} by {placing}");
        }
    }
}

/// Styles that over-ride each other at one placement: what the last one leaves counts, beside the
/// part's own look, and not what is between them.
#[test]
fn a_chain_of_styles_counts_by_its_last_one() {
    use NotUsedKind::{PlacementColor, PlacementVisibility};
    let style = |id: u64, look: u64, item: u64, replaced: u64, context: &str| {
        format!("#{id}=CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM('',(#{look}),#{item},#{replaced},({context}));\n")
    };
    let kinds = |more: &str| -> Vec<_> { placed(more).into_iter().map(|n| (n.0, n.1)).collect() };
    // Grey, red and grey again, in both orders of the records, and by the placement's own record.
    let red = style(75, 52, 30, 40, "#11,#21");
    for last in [70, 78] {
        assert_eq!(kinds(&(red.clone() + &style(last, 51, 30, 75, "#11,#21"))), [], "#{last}");
        assert_eq!(kinds(&(red.clone() + &style(last, 51, 30, 75, "#111,#121"))), [], "#{last}");
        // Red, then see-through or red again.
        assert_eq!(kinds(&(red.clone() + &style(last, 53, 30, 75, "#11,#21"))), [(PlacementColor, 1)], "#{last}");
        assert_eq!(kinds(&(red.clone() + &style(last, 52, 30, 75, "#11,#21"))), [(PlacementColor, 1)], "#{last}");
        // A line's colour and none leave the surface red.
        for look in [54, 55] {
            assert_eq!(kinds(&(red.clone() + &style(last, look, 30, 75, "#11,#21"))), [(PlacementColor, 1)], "#{last} #{look}");
        }
    }
    let grey = style(76, 51, 30, 75, "#11,#21");
    assert_eq!(kinds(&(red.clone() + &grey + &style(77, 52, 30, 76, "#11,#21"))), [(PlacementColor, 1)]);
    // Grey again for one face only, or at one placement of the red sub-assembly: the red stays.
    assert_eq!(kinds(&(red.clone() + &style(76, 51, 31, 75, "#11,#21"))), [(PlacementColor, 1)]);
    assert_eq!(kinds(&(style(75, 52, 30, 40, "#21") + &style(76, 51, 30, 75, "#11,#21"))), [(PlacementColor, 1)]);
    // The red is a saved view's, which the import does not take either.
    assert_eq!(kinds(&(style(75, 52, 30, 40, "#60") + &grey)), []);
    // Hidden, and shown again as the part is; shown and hidden again; both where the part is hidden.
    let hide = |styles: &str| format!("#80=INVISIBILITY(({styles}));\n");
    let two = style(75, 55, 30, 40, "#11,#21") + &style(76, 55, 30, 75, "#11,#21");
    for (hidden, expected) in [("#75", 0), ("#76", 1), ("#75,#76", 1), ("#40", 1), ("#40,#75", 1), ("#40,#76", 0)] {
        assert_eq!(kinds(&(two.clone() + &hide(hidden))), vec![(PlacementVisibility, 1); expected], "{hidden}");
    }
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

/// One instance can be several PMI items, and the reader brings or lists each: a datum feature that
/// is also a size, and one that is a hole too, which the hole's kind does not hide.
#[test]
fn an_instance_that_is_several_pmi_items_counts_as_each() {
    let of = |records: &[&str], count: usize| NotUsed {
        kind: NotUsedKind::Pmi,
        count,
        records: records.iter().map(|&r| r.into()).collect(),
        more_records: 0,
    };
    let datum_size = "#1=(DATUM_FEATURE()DIMENSIONAL_SIZE($,'diameter')SHAPE_ASPECT('A','',$,.T.));\n";
    let hole = "#2=(COUNTERBORE_HOLE_OCCURRENCE($)DATUM_FEATURE()SHAPE_ASPECT('B','',$,.T.));\n";
    let target = "#3=(DATUM_FEATURE()DATUM_TARGET('1')SHAPE_ASPECT('C','',$,.T.));\n";
    let position = "#4=(GEOMETRIC_TOLERANCE('','',$,$)GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE(())POSITION_TOLERANCE());\n";
    assert_eq!(find(&file(datum_size)), [of(&["DATUM_FEATURE", "DIMENSIONAL_SIZE"], 2)]);
    assert_eq!(find(&file(position)), [of(&["POSITION_TOLERANCE"], 1)]);
    assert_eq!(counts(hole), [(NotUsedKind::HoleFeature, 1), (NotUsedKind::Pmi, 1)]);
    for (data, count) in [(datum_size, 2), (hole, 1), (target, 2), (position, 1)] {
        let text = block_with(&data.replace("#", "#900"));
        let import = step_import(&text).unwrap();
        let listed = import.not_used.iter().find(|n| n.kind == NotUsedKind::Pmi).map(|n| n.count);
        let read = step_read_pmi(&text, &import.bodies).unwrap();
        let items = read.pmi.datums.len() + read.pmi.tolerances.len() + read.pmi.dimensions.len() + read.not_read.len();
        assert_eq!((listed, items), (Some(count), count), "{data}: {:?}", read.not_read);
    }
}

/// Cancel while the rest of a large file is counted stops the import, at any of the count's own
/// checks, and nothing of it is kept.
#[test]
fn a_cancel_while_counting_stops_the_import() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    /// Cancels from the `after`th time on that it is asked.
    struct Asked(AtomicUsize, usize);
    impl crate::watch::Watch for Asked {
        fn cancelled(&self) -> bool {
            self.0.fetch_add(1, Relaxed) >= self.1
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let pairs: String = (0..10_000).map(|i| format!("#{}=KINEMATIC_PAIR('','',$,$,$);\n", 9001 + i)).collect();
    let text = block_with(&pairs);
    let read = |body: Option<usize>, after: usize| {
        let watch = std::sync::Arc::new(Asked(AtomicUsize::new(0), after));
        let import = crate::watch::watching(watch.clone(), || StepReading::new_selection(&text, body)?.finish_shared());
        (watch.0.load(Relaxed), import)
    };
    // One body read alone counts nothing, so what the whole file asks more is the count's.
    let (alone, import) = read(Some(0), usize::MAX);
    assert_eq!(import.unwrap().not_used, []);
    for after in alone.. {
        match read(None, after).1 {
            Err(e) => assert!(e.to_string().contains("cancelled"), "{after}: {e}"),
            Ok(import) => {
                assert_eq!(import.not_used.iter().map(|n| n.count).sum::<usize>(), 10_000);
                assert!(after >= alone + 3, "{after} checks, {alone} without the count");
                break;
            }
        }
    }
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
    names.extend(CAMERAS.iter().chain(MEANT).chain(UNLISTED));
    let distinct: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(distinct.len(), names.len());
    let listed = p21::listed_names();
    assert!(UNLISTED.iter().all(|name| !listed.contains(name)));
    assert!(MEANT.iter().chain(CAMERAS).all(|name| listed.contains(name)));
    // What the reader takes in is never listed.
    for used in ["PRODUCT", "SHAPE_ASPECT", "STYLED_ITEM", "PROPERTY_DEFINITION", "PRESENTATION_LAYER_ASSIGNMENT", "TESSELLATED_SOLID", "SEAM_EDGE"] {
        assert_eq!(class_of(used, &listed), Class::Quiet, "{used}");
    }
}
