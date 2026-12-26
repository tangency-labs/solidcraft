use std::fmt::Write as _;

use super::super::{NotUsed, NotUsedKind, not_used, step_import};
use super::*;

/// The part or assembly `name` with its product on `#n`: its definition is `#n+2`, the shape of it
/// `#n+3` and its representation `#n+4`, which lists `items`.
fn product(n: u64, name: &str, items: &str) -> String {
    format!(
        "#{n}=PRODUCT('{name}','{name}','',(#1));\n#{}=PRODUCT_DEFINITION_FORMATION('','',#{n});\n#{}=PRODUCT_DEFINITION('design','',#{},#2);\n\
         #{}=PRODUCT_DEFINITION_SHAPE('','',#{});\n#{}=SHAPE_REPRESENTATION('',({items}),#3);\n#{}=SHAPE_DEFINITION_REPRESENTATION(#{},#{});\n",
        n + 1,
        n + 2,
        n + 1,
        n + 3,
        n + 2,
        n + 4,
        n + 5,
        n + 3,
        n + 4
    )
}

/// A body on `#n` of two faces, `#n+2` and `#n+3`, which meet in the edge `#n+4`.
fn body(n: u64) -> String {
    let mut t = format!("#{n}=MANIFOLD_SOLID_BREP('',#{});\n#{}=CLOSED_SHELL('',(#{},#{}));\n", n + 1, n + 1, n + 2, n + 3);
    for (face, bound) in [(n + 2, n + 5), (n + 3, n + 8)] {
        let (ring, turn) = (bound + 1, bound + 2);
        writeln!(t, "#{face}=ADVANCED_FACE('',(#{bound}),#5,.T.);\n#{bound}=FACE_OUTER_BOUND('',#{ring},.T.);").unwrap();
        writeln!(t, "#{ring}=EDGE_LOOP('',(#{turn}));\n#{turn}=ORIENTED_EDGE('',*,*,#{},.T.);", n + 4).unwrap();
    }
    t + &format!("#{}=EDGE_CURVE('',#5,#5,#5,.T.);\n", n + 4)
}

/// An arm (`#100`) made of a plate (`#200`, its body `#220`) and a pin (`#300`, `#320`), and `more`.
fn arm(more: &str) -> String {
    format!(
        "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=APPLICATION_CONTEXT('');\n#2=PRODUCT_DEFINITION_CONTEXT('',#1,'design');\n\
         #3=GEOMETRIC_REPRESENTATION_CONTEXT('','',3);\n#4=AXIS2_PLACEMENT_3D('',#5,$,$);\n#5=CARTESIAN_POINT('',(0.,0.,0.));\n\
         {}{}{}{}{}#401=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#102,#202,$);\n#402=NEXT_ASSEMBLY_USAGE_OCCURRENCE('2','','',#102,#302,$);\n\
         {more}ENDSEC;\nEND-ISO-10303-21;\n",
        product(100, "Arm", "#4"),
        product(200, "Plate", "#4,#220"),
        product(300, "Pin", "#4,#320,#390"),
        body(220),
        body(320),
    )
}

/// What of `text` belongs to what, as lines: `part[ on faces]: kind count`, or `file: kind count`.
fn lines(text: &str) -> Vec<String> {
    let found = step_not_used_by_part(text).unwrap();
    // Each thing the import counts is in one place.
    let mut together: BTreeMap<NotUsedKind, usize> = BTreeMap::new();
    let lists = found.parts.iter().flat_map(|p| [&p.whole, &p.faces]).chain([&found.file]);
    lists.flatten().for_each(|n| *together.entry(n.kind).or_default() += n.count);
    let counted: BTreeMap<_, _> = not_used::find(&p21::parse(text).unwrap()).iter().map(|n| (n.kind, n.count)).collect();
    assert_eq!(together, counted);
    let mut out = Vec::new();
    let mut say = |of: &str, list: &[NotUsed]| out.extend(list.iter().map(|n| format!("{of}: {} {}", n.kind.id(), n.count)));
    for part in &found.parts {
        say(&part.name, &part.whole);
        say(&format!("{} on faces", part.name), &part.faces);
    }
    say("file", &found.file);
    out
}

/// #39239: a thing is of the part its own references lead to, and on its faces when they lead to
/// one of them, however many parts share what else they point to.
#[test]
fn a_thing_belongs_to_the_part_its_references_lead_to() {
    let holes = "\
#1010=BASIC_ROUND_HOLE('6 mm','',$,$,#1011,$,$,.T.);
#1011=LENGTH_MEASURE_WITH_UNIT(6.,#1);
#1012=BASIC_ROUND_HOLE_OCCURRENCE('left','',#203,.T.,#1010);
#1013=BASIC_ROUND_HOLE_OCCURRENCE('right','',#203,.T.,#1010);
#1014=BASIC_ROUND_HOLE_OCCURRENCE('pin','',#303,.T.,#1010);
#1015=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#1013,#204,#222);
";
    assert_eq!(lines(&arm(holes)), ["Plate: hole_feature 1", "Plate on faces: hole_feature 1", "Pin: hole_feature 1"]);
    // Tolerances: on a face, on an edge, on a group of faces and on the part. The vendor's record
    // points to a face itself, the second one to a body.
    let more = "\
#1020=SHAPE_ASPECT('','',#203,.T.);
#1021=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#1020,#204,#223);
#1022=FLATNESS_TOLERANCE('','',#1011,#1020);
#1023=SHAPE_ASPECT('','',#203,.T.);
#1024=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#1023,#204,SET_REPRESENTATION_ITEM((#224)));
#1025=STRAIGHTNESS_TOLERANCE('','',#1011,#1023);
#1026=COMPOSITE_SHAPE_ASPECT('','',#203,.T.);
#1027=SHAPE_ASPECT_RELATIONSHIP('','',#1026,#1020);
#1028=SURFACE_PROFILE_TOLERANCE('','',#1011,#1026);
#1029=SURFACE_PROFILE_TOLERANCE('','',#1011,#203);
#1030=VENDOR_NOTE('',#322);
#1031=VENDOR_NOTE('',(#320));
";
    assert_eq!(lines(&arm(more)), ["Plate: pmi 1", "Plate on faces: pmi 3", "Pin: other 1", "Pin on faces: other 1"]);
}

/// What points to no part itself is of the part another record ties it to: a mechanism to its
/// assembly, a requirement to the part that has to meet it, a scan to the shape that lists it, a
/// saved view to the shape its drawing shows and a ply table to the version it describes.
#[test]
fn a_thing_belongs_to_the_part_it_is_tied_to() {
    let mechanism = "\
#1001=KINEMATIC_LINK('frame',$);
#1002=KINEMATIC_LINK('plate',$);
#1003=KINEMATIC_JOINT('hinge',#1001,#1002);
#1004=REVOLUTE_PAIR('hinge','',#4,#4,#1003);
#1005=RIGID_LINK_REPRESENTATION('',(#4),#3,#1001);
#1006=RIGID_LINK_REPRESENTATION('',(#4),#3,#1002);
#1007=KINEMATIC_LINK_REPRESENTATION_ASSOCIATION('','',#1006,#204);
#1008=PAIR_REPRESENTATION_RELATIONSHIP('','',#1005,#1006,#1004);
#1009=MECHANISM_REPRESENTATION('',(#1008),#3,$);
#1010=PRODUCT_DEFINITION_KINEMATICS('','',#102);
#1011=KINEMATIC_PROPERTY_MECHANISM_REPRESENTATION(#1010,#1009,#1005);
";
    assert_eq!(lines(&arm(mechanism)), ["Arm: joint 1"]);
    // Two requirements for two parts, with the person, the category and the approval they share,
    // and a third for both parts.
    let mut requirements = String::from(
        "#1100=PERSON('1','A','B',$,$,$);\n#1101=PRODUCT_RELATED_PRODUCT_CATEGORY('requirement','',(#1110,#1120,#1130));\n\
         #1102=APPLIED_APPROVAL_ASSIGNMENT(#1,(#1112,#1122,#1132,#202));\n#1103=APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT(#1100,#1,(#1110,#1120,#202));\n",
    );
    for (n, to) in [(1110, vec![203]), (1120, vec![322]), (1130, vec![203, 303])] {
        writeln!(requirements, "#{n}=PRODUCT('REQ','','',(#1));\n#{}=PRODUCT_DEFINITION_FORMATION('','',#{n});", n + 1).unwrap();
        writeln!(requirements, "#{}=PRODUCT_DEFINITION('','',#{},#2);\n#{}=REQUIREMENT_ASSIGNMENT('','');", n + 2, n + 1, n + 3).unwrap();
        // The second one is written in parts: its assignment is in the record of its supertype.
        let assigned = if n == 1120 {
            "(ASSIGNED_REQUIREMENT((#1122))GROUP_ASSIGNMENT(#1123))".into()
        } else {
            format!("ASSIGNED_REQUIREMENT(#{},(#{}))", n + 3, n + 2)
        };
        writeln!(requirements, "#{}={assigned};", n + 4).unwrap();
        for (k, to) in to.into_iter().enumerate() {
            writeln!(requirements, "#{}=REQUIREMENT_ASSIGNED_OBJECT(#{},(#{to}));", n + 5 + k, n + 3).unwrap();
        }
    }
    assert_eq!(lines(&arm(&requirements)), ["Plate: requirement 1", "Pin on faces: requirement 1", "file: requirement 1"]);
    let rest = "\
#390=POINT_CLOUD_DATASET('scan',((0.,0.,0.)));
#1200=CAMERA_MODEL_D3('Front',#4,#1);
#1201=DRAUGHTING_MODEL('',(#1200),#3);
#1202=MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP('','',#1201,#304);
#1210=PLY_LAMINATE_TABLE('plies','',#201,#2);
#1220=DOCUMENT_FILE('spec','','',#1,'',$);
#1221=APPLIED_DOCUMENT_REFERENCE(#1220,'',(#202));
";
    assert_eq!(lines(&arm(rest)), ["Plate: ply_table 1", "Plate: document 1", "Pin: point_cloud 1", "Pin: saved_view 1"]);
}

/// What points to a thing that another record ties to a part is of that part too, over more
/// records, further ties and rings, and what points to things of two parts is of neither. What
/// has its own part keeps it, and a context the parts share ties nothing.
#[test]
fn what_points_to_a_tied_thing_belongs_to_its_part() {
    let documents = "\
#1001=DOCUMENT_FILE('spec','','',#1,'',$);
#1002=APPLIED_DOCUMENT_REFERENCE(#1001,'',(#202));
#1003=DOCUMENT_FILE('test','','',#1,'',$);
#1004=APPLIED_DOCUMENT_REFERENCE(#1003,'',(#302));
";
    let given = |more: &str| {
        let mut out = lines(&arm(&format!("{documents}{more}")));
        out.retain(|line| !line.contains("document"));
        out
    };
    assert_eq!(lines(&arm(documents)), ["Plate: document 1", "Pin: document 1"]);
    assert_eq!(given("#1010=VENDOR_NOTE('',#1001);"), ["Plate: other 1"]);
    // Over another record, in a ring, and of both.
    assert_eq!(given("#1010=VENDOR_NOTE('',#1011);\n#1011=VENDOR_NOTE('',(#1001,#1010));"), ["Plate: other 2"]);
    assert_eq!(given("#1010=VENDOR_NOTE('',#1001,#1003);"), ["file: other 1"]);
    // Its own references come first, and the context every document has says nothing.
    assert_eq!(given("#1010=VENDOR_NOTE('',#1001,#322);"), ["Pin on faces: other 1"]);
    assert_eq!(given("#1010=VENDOR_NOTE('',#1);"), ["file: other 1"]);
    // A property of the document ties what it lists.
    let property = "#1010=PROPERTY_DEFINITION('','',#1001);\n#1011=REPRESENTATION('',(#1013),#3);\n\
                    #1012=PROPERTY_DEFINITION_REPRESENTATION(#1010,#1011);\n#1013=VENDOR_NOTE('');\n#1014=VENDOR_NOTE('',#1013);";
    assert_eq!(given(property), ["Plate: other 2"]);
    // The document its file counts for.
    let managed = "\
#1001=DOCUMENT_FILE('a.pdf','','',#1,'',$);
#1002=DOCUMENT('A','','',#1);
#1003=PRODUCT('A','','',(#1));
#1004=PRODUCT_DEFINITION_FORMATION('1','',#1003);
#1005=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('','',#1004,#2,(#1001));
#1006=DOCUMENT_PRODUCT_EQUIVALENCE('','',#1002,#1004);
#1007=APPLIED_DOCUMENT_REFERENCE(#1002,'',(#202));
#1008=VENDOR_NOTE('',#1002);
";
    assert_eq!(lines(&arm(managed)), ["Plate: document 1", "Plate: other 1"]);
}

/// What the file ties to nothing, to several parts or only by a list everything is on is not
/// given to a part.
#[test]
fn nothing_is_given_to_a_part_by_guess() {
    let loose = "\
#1001=VENDOR_NOTE('Plate',$);
#1002=APPLIED_GROUP_ASSIGNMENT(#1,(#1001,#202));
#1003=PRESENTATION_LAYER_ASSIGNMENT('1','',(#1001,#220));
#1004=STYLED_ITEM('',(#1),#1001);
#1005=MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',(#1004,#220),#3);
#1010=DOCUMENT_FILE('spec','','',#1,'',$);
#1011=APPLIED_DOCUMENT_REFERENCE(#1010,'',(#202,#302));
";
    assert_eq!(lines(&arm(loose)), ["file: document 1", "file: other 1"]);
    // A file with parts and nothing else to say has no list at all.
    let plain = step_not_used_by_part(&arm("")).unwrap();
    assert_eq!(plain, NotUsedByPart::default());
    assert!(step_not_used_by_part("not a STEP file").is_err());
}

/// Records that point to each other, in long chains and rings: each is looked at a few times.
#[test]
fn chains_and_rings_of_records_end() {
    let count = 200_000;
    let ring = |last: &str| -> String {
        let one = |i: u64| format!("#{}=VENDOR_NOTE('',#{},#{});\n", 1000 + i, 1000 + (i + 1) % count, 1000 + (i * 7 + 3) % count);
        (0..count).map(one).collect::<String>() + &format!("#{}=VENDOR_NOTE('',#1000,{last});\n#999=VENDOR_NOTE('',#1000);\n", 1000 + count)
    };
    // Nothing in the ring leads out of it; what points into it adds nothing to it.
    assert_eq!(lines(&arm(&ring("#202"))), ["Plate: other 1", &format!("file: other {}", count + 1)]);
    let out = ring("$").replacen("#1000=VENDOR_NOTE('',", "#1000=VENDOR_NOTE('',#322,", 1);
    assert_eq!(lines(&arm(&out)), [format!("Pin on faces: other {}", count + 2)]);
    let both = ring("$").replacen("#1000=VENDOR_NOTE('',", "#1000=VENDOR_NOTE('',#322,#202,", 1);
    assert_eq!(lines(&arm(&both)), [format!("file: other {}", count + 2)]);
}

/// The PMI sample's items are on the faces of its one part, which is told by the body the import
/// reads of it.
#[test]
fn the_pmi_of_a_part_is_on_its_faces() {
    let sample = include_str!("../../../../docs/formats/samples/pmi-block.step");
    let found = step_not_used_by_part(sample).unwrap();
    let [part] = &found.parts[..] else { panic!("{found:?}") };
    let import = step_import(sample).unwrap();
    assert_eq!((&part.faces, &part.whole, &found.file), (&import.not_used, &Vec::new(), &Vec::new()));
    assert_eq!(part.items, import.bodies.iter().map(|b| b.source_item).collect::<Vec<_>>());
}
