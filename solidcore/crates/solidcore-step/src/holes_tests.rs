//! The holes a file describes, read from small files written here by the record definitions of the
//! published AP242 schema. Expected values are the numbers in the files, in millimetres and
//! radians.

use super::*;
use crate::p21;

/// A part (`PRODUCT_DEFINITION` #12, its shape #13, its representation #30 in context #5) with
/// millimetres (#1), radians (#2), degrees (#3) and inches (#8) at hand, faces #70 to #79, and
/// `entities` after them.
fn file(entities: &str) -> Exchange {
    let faces: String = (70..80).map(|i| format!("#{i}=ADVANCED_FACE('',(),#9,.T.);\n")).collect();
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n\
         #1=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );\n\
         #2=( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) );\n\
         #3=( CONVERSION_BASED_UNIT('DEGREE',#4) NAMED_UNIT(#6) PLANE_ANGLE_UNIT() );\n\
         #4=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.017453292519943295),#2);\n\
         #5=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('','3D') );\n\
         #6=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);\n\
         #7=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\n\
         #8=( CONVERSION_BASED_UNIT('INCH',#7) LENGTH_UNIT() NAMED_UNIT(#6) );\n\
         #9=PLANE('',#33);\n\
         #10=PRODUCT('plate','plate','',());\n#11=PRODUCT_DEFINITION_FORMATION('','',#10);\n\
         #12=PRODUCT_DEFINITION('design','',#11,$);\n#13=PRODUCT_DEFINITION_SHAPE('','',#12);\n\
         #30=SHAPE_REPRESENTATION('',(#33),#5);\n#31=SHAPE_DEFINITION_REPRESENTATION(#13,#30);\n\
         #33=AXIS2_PLACEMENT_3D('',#34,$,$);\n#34=CARTESIAN_POINT('',(0.,0.,0.));\n\
         {faces}{entities}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    p21::parse(&text).unwrap()
}

/// The holes, all of them on part #12, whose shape is in context #5.
fn all(entities: &str) -> FileHoles {
    read(&file(entities), &mut |part| {
        if part == 12 { vec![5] } else { vec![] }
    })
}

fn holes(entities: &str) -> Vec<StatedHole> {
    let read = all(entities);
    assert_eq!(read.not_read, Vec::<String>::new());
    read.holes
        .into_iter()
        .map(|(part, hole)| {
            assert_eq!(part, 12);
            hole
        })
        .collect()
}

fn one(entities: &str) -> StatedHole {
    let mut all = holes(entities);
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn kinds(hole: &StatedHole) -> Vec<HoleFindingKind> {
    hole.findings.iter().map(|f| f.kind).collect()
}

/// A length (#id) of `value` in unit #1.
fn mm(id: u64, value: f64) -> String {
    format!("#{id}=LENGTH_MEASURE_WITH_UNIT(POSITIVE_LENGTH_MEASURE({value:?}),#1);\n")
}

/// An angle (#id) of `value` degrees, as a complex entity.
fn deg(id: u64, value: f64) -> String {
    format!("#{id}=( MEASURE_WITH_UNIT(POSITIVE_PLANE_ANGLE_MEASURE({value:?}),#3) PLANE_ANGLE_MEASURE_WITH_UNIT() );\n")
}

/// A shape representation (#id, using #id+1 to #id+3) that holds the placement at `at` with its z
/// axis down.
fn placed(id: u64, at: [f64; 3]) -> String {
    let [x, y, z] = at;
    format!(
        "#{id}=SHAPE_REPRESENTATION('',(#{}),#5);\n#{}=AXIS2_PLACEMENT_3D('',#{},#{},$);\n\
         #{}=CARTESIAN_POINT('',({x:?},{y:?},{z:?}));\n#{}=DIRECTION('',(0.,0.,-1.));\n",
        id + 1,
        id + 1,
        id + 2,
        id + 3,
        id + 2,
        id + 3
    )
}

/// The face `face` as the item a usage (#id) names for `of`.
fn usage(id: u64, of: u64, face: &str) -> String {
    format!("#{id}=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#{of},#30,{face});\n")
}

fn length(value: f64) -> Option<HoleSize> {
    Some(HoleSize { value, tolerance: None })
}

const DOWN: [f64; 3] = [0.0, 0.0, -1.0];

/// A blind round hole of 6 mm, 20 mm deep, at (10, 5, 8): definition #100, occurrence #101 on the
/// part, face #70. `bottom` is what its bottom condition states after the target.
fn blind(bottom: &str) -> String {
    let bottom = if bottom.is_empty() { String::new() } else { format!("#102=ROUND_HOLE_BOTTOM_CONDITION(#100,{bottom});\n") };
    format!(
        "#100=BASIC_ROUND_HOLE('dowel','',#110,$,#111,$,#120,.F.);\n#101=BASIC_ROUND_HOLE_OCCURRENCE('A1','',#13,.T.,#100);\n{bottom}{}{}{}{}",
        mm(110, 20.0),
        mm(111, 6.0),
        placed(120, [10.0, 5.0, 8.0]),
        usage(130, 101, "#70"),
    )
}

#[test]
fn a_blind_hole_is_read_as_its_record_states_it() {
    let hole = one(&format!("{}{}", blind(".CONICAL.,$,$,$,#112,$"), deg(112, 118.0)));
    assert_eq!((hole.id, hole.name.as_str(), hole.record.as_str(), hole.kind), (101, "A1", "BASIC_ROUND_HOLE", HoleKind::Simple));
    assert_eq!((hole.diameter, hole.depth, hole.through), (length(6.0), length(20.0), Some(false)));
    assert_eq!(hole.placement, Some(HolePlacement { point: [10.0, 5.0, 8.0], axis: DOWN }));
    let bottom = hole.bottom.unwrap();
    assert_eq!(bottom.kind, BottomKind::Conical);
    assert!((bottom.tip_angle.unwrap() - 118f64.to_radians()).abs() < 1e-12);
    assert_eq!((bottom.radius, bottom.final_diameter, bottom.taper_angle, bottom.tip_radius), (None, None, None, None));
    assert_eq!((hole.steps.len(), hole.cone, hole.taper), (0, None, None));
    assert_eq!((hole.faces, hole.findings), (vec![70], vec![]));
}

#[test]
fn every_bottom_of_the_standard_is_read() {
    let of = |bottom: &str| one(&format!("{}{}{}{}", blind(bottom), mm(112, 0.5), mm(113, 4.0), deg(114, 45.0))).bottom.unwrap();
    assert_eq!(of(".FLAT.,$,$,$,$,$").kind, BottomKind::Flat);
    let round = of(".FLAT_WITH_RADIUS.,#112,$,$,$,$");
    assert_eq!((round.kind, round.radius), (BottomKind::FlatWithRadius, Some(0.5)));
    let taper = of(".FLAT_WITH_TAPER.,$,#113,#114,$,$");
    assert_eq!((taper.kind, taper.final_diameter), (BottomKind::FlatWithTaper, Some(4.0)));
    assert!((taper.taper_angle.unwrap() - 45f64.to_radians()).abs() < 1e-12);
    let ball = of(".SPHERICAL.,#113,$,$,$,$");
    assert_eq!((ball.kind, ball.radius), (BottomKind::Spherical, Some(4.0)));
    let drill = of(".CONICAL.,$,$,$,#114,#112");
    assert_eq!((drill.kind, drill.tip_radius), (BottomKind::Conical, Some(0.5)));
}

#[test]
fn a_through_hole_has_no_depth_and_no_bottom() {
    let of = |depth: &str, bottom: &str| {
        one(&format!(
            "#100=BASIC_ROUND_HOLE('','',{depth},$,#111,$,#120,.T.);\n#101=BASIC_ROUND_HOLE_OCCURRENCE('','',#13,.T.,#100);\n{bottom}{}{}{}{}",
            mm(110, 20.0),
            mm(111, 6.0),
            placed(120, [0.0; 3]),
            usage(130, 101, "#70"),
        ))
    };
    let hole = of("$", "");
    assert_eq!((hole.name.as_str(), hole.depth.as_ref(), hole.through, hole.bottom.as_ref()), ("", None, Some(true), None));
    assert_eq!(hole.findings, vec![]);
    // Both statements are kept, and that they exclude each other is said.
    let both = of("#110", "#102=ROUND_HOLE_BOTTOM_CONDITION(#100,.FLAT.,$,$,$,$,$);\n");
    assert_eq!((both.depth.is_some(), both.through, both.bottom.is_some()), (true, Some(true), true));
    assert_eq!(kinds(&both), [HoleFindingKind::Contradiction, HoleFindingKind::Contradiction]);
}

/// The occurrence (#101, face #70) of definition #100 by record `occurrence`, the definition's
/// placement (#120), and the sizes 20, 6, 11 and 15 mm (#110 to #113) and 90° (#114).
fn stepped(occurrence: &str, definition: &str) -> String {
    format!(
        "#100={definition};\n#101={occurrence}('','',#13,.T.,#100);\n{}{}{}{}{}{}{}",
        mm(110, 20.0),
        mm(111, 6.0),
        mm(112, 11.0),
        mm(113, 15.0),
        deg(114, 90.0),
        placed(120, [0.0; 3]),
        usage(130, 101, "#70"),
    )
}

fn step(diameter: f64, depth: f64) -> HoleStep {
    HoleStep { diameter: length(diameter), depth: length(depth), spotface_radius: None }
}

#[test]
fn a_counterbore_keeps_each_wider_part_in_order() {
    let hole = one(&format!(
        "{}#140=EXPLICIT_ROUND_HOLE('','',#111,$,#113,$,#120);\n#141=EXPLICIT_ROUND_HOLE('','',#112,$,#112,$,#120);\n",
        stepped("COUNTERBORE_HOLE_OCCURRENCE", "COUNTERBORE_HOLE_DEFINITION('M6','',#120,(#140,#141),$,$,#111,$,.T.)"),
    ));
    assert_eq!((hole.name.as_str(), hole.record.as_str(), hole.kind), ("M6", "COUNTERBORE_HOLE_DEFINITION", HoleKind::Counterbore));
    assert_eq!((hole.diameter, hole.depth, hole.through), (length(6.0), None, Some(true)));
    assert_eq!(hole.steps, [step(15.0, 6.0), step(11.0, 11.0)]);
    assert_eq!((hole.cone, hole.findings), (None, vec![]));
}

#[test]
fn a_spotface_has_its_radius_too() {
    let hole = one(&format!(
        "{}#140=SPOTFACE_DEFINITION('','',#111,$,#113,$,#120,#115,$);\n{}",
        stepped("SPOTFACE_OCCURRENCE", "SPOTFACE_HOLE_DEFINITION('','',#120,(#140),#110,$,#111,$,.F.)"),
        mm(115, 0.8),
    ));
    assert_eq!((hole.kind, hole.depth), (HoleKind::Spotface, length(20.0)));
    assert_eq!(hole.steps, [HoleStep { spotface_radius: length(0.8), ..step(15.0, 6.0) }]);
}

#[test]
fn a_countersink_has_an_angle_and_a_diameter() {
    let hole = one(&stepped("COUNTERSINK_HOLE_OCCURRENCE", "COUNTERSINK_HOLE_DEFINITION('','',#120,#114,$,#112,$,#110,$,#111,$,.F.)"));
    assert_eq!((hole.kind, hole.diameter, hole.depth, hole.through), (HoleKind::Countersink, length(6.0), length(20.0), Some(false)));
    let cone = hole.cone.unwrap();
    assert_eq!(cone.diameter, length(11.0));
    assert!((cone.angle.unwrap().value - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
}

#[test]
fn a_counterdrill_has_a_wider_part_and_a_cone() {
    let hole = one(&format!(
        "{}#140=EXPLICIT_ROUND_HOLE('','',#111,$,#112,$,#120);\n",
        stepped("COUNTERDRILL_HOLE_OCCURRENCE", "COUNTERDRILL_HOLE_DEFINITION('','',#120,#140,#114,$,#110,$,#111,$,.F.)"),
    ));
    assert_eq!((hole.kind, hole.diameter, hole.depth, hole.through), (HoleKind::Counterdrill, length(6.0), length(20.0), Some(false)));
    assert_eq!(hole.steps, [step(11.0, 6.0)]);
    let cone = hole.cone.unwrap();
    assert_eq!(cone.diameter, None);
    assert!((cone.angle.unwrap().value - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
}

/// The standard's file form lets a writer list each supertype's attributes in a record of its own.
#[test]
fn a_definition_written_as_a_complex_entity_reads_the_same() {
    let simple = format!(
        "{}#140=EXPLICIT_ROUND_HOLE('','',#111,$,#113,$,#120);\n",
        stepped("COUNTERBORE_HOLE_OCCURRENCE", "COUNTERBORE_HOLE_DEFINITION('M6','',#120,(#140),#110,$,#111,$,.F.)"),
    );
    let complex = format!(
        "{}#140=( CHARACTERIZED_OBJECT('','') EXPLICIT_ROUND_HOLE(#111,$,#113,$,#120) FEATURE_DEFINITION() ROUND_HOLE() );\n",
        stepped(
            "COUNTERBORE_HOLE_OCCURRENCE",
            "( CHARACTERIZED_OBJECT('M6','') COMPOSITE_HOLE() COMPOUND_FEATURE() COUNTERBORE_HOLE_DEFINITION((#140),#110,$,#111,$,.F.) \
             EXPLICIT_COMPOSITE_HOLE(#120) FEATURE_DEFINITION() )"
        )
        .replace(
            "#101=COUNTERBORE_HOLE_OCCURRENCE('','',#13,.T.,#100)",
            "#101=( COUNTERBORE_HOLE_OCCURRENCE() SHAPE_ASPECT('','',#13,.T.) SHAPE_ASPECT_OCCURRENCE(#100) )"
        ),
    );
    assert!(complex.contains("SHAPE_ASPECT_OCCURRENCE(#100)"));
    assert_eq!(one(&simple), one(&complex));
    // A spotface's occurrence, whose record has another kind of name, is one hole too.
    let spotface = |occurrence: &str| {
        let hole = "SPOTFACE_HOLE_DEFINITION('','',#120,(#140),#110,$,#111,$,.F.)";
        let text = stepped("SPOTFACE_OCCURRENCE", hole).replace("#101=SPOTFACE_OCCURRENCE('','',#13,.T.,#100)", occurrence);
        one(&format!("{text}#140=SPOTFACE_DEFINITION('','',#111,$,#113,$,#120,#112,$);\n"))
    };
    let written_apart = "#101=( SHAPE_ASPECT('','',#13,.T.) SHAPE_ASPECT_OCCURRENCE(#100) SPOTFACE_OCCURRENCE() )";
    assert_eq!(spotface("#101=SPOTFACE_OCCURRENCE('','',#13,.T.,#100)"), spotface(written_apart));
    // The general record of an occurrence puts the hole on the part as well.
    assert_eq!(one(&simple), one(&simple.replace("COUNTERBORE_HOLE_OCCURRENCE", "SHAPE_ASPECT_OCCURRENCE")));
}

/// Two holes of one size, each with a tolerance of its own: H7, and +0.1/-0.05.
#[test]
fn equal_holes_keep_their_own_tolerance() {
    let hole = |id: u64, tolerance: &str, face: &str| {
        format!(
            "#{id}=BASIC_ROUND_HOLE('','',#110,#160,#111,{tolerance},#120,.F.);\n#{}=BASIC_ROUND_HOLE_OCCURRENCE('','',#13,.T.,#{id});\n{}",
            id + 1,
            usage(id + 2, id + 1, face),
        )
    };
    let read = holes(&format!(
        "{}{}{}{}{}#150=LIMITS_AND_FITS('H','hole','7','');\n#151=TOLERANCE_VALUE(#152,#153);\n\
         #152=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(-0.05),#1);\n#153=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);\n\
         #160=TOLERANCE_VALUE(#161,#153);\n#161=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.),#1);\n",
        hole(200, "#150", "#70"),
        hole(210, "#151", "#71"),
        mm(110, 20.0),
        mm(111, 6.0),
        placed(120, [0.0; 3]),
    ));
    let sizes: Vec<_> = read.iter().map(|h| h.diameter.clone().unwrap()).collect();
    assert_eq!(
        sizes,
        [
            HoleSize {
                value: 6.0,
                tolerance: Some(HoleTolerance::Fit { form: "H".into(), zone: "hole".into(), grade: "7".into(), source: String::new() })
            },
            HoleSize { value: 6.0, tolerance: Some(HoleTolerance::Deviations { lower: -0.05, upper: 0.1 }) },
        ]
    );
    for hole in &read {
        assert_eq!(hole.depth, Some(HoleSize { value: 20.0, tolerance: Some(HoleTolerance::Deviations { lower: 0.0, upper: 0.1 }) }));
        assert_eq!(hole.findings, vec![]);
    }
}

/// Each length says its own unit, whatever the part's is.
#[test]
fn a_length_in_inches_is_read_as_one() {
    let hole = one(&blind("").replace("POSITIVE_LENGTH_MEASURE(6.0),#1", "POSITIVE_LENGTH_MEASURE(0.25),#8"));
    assert!((hole.diameter.unwrap().value - 6.35).abs() < 1e-12);
    assert_eq!(hole.depth, length(20.0));
}

#[test]
fn a_size_without_a_unit_is_left_out_and_said() {
    // No unit, one that is missing, an angle's, a length unit of no stated size, and metres with
    // a prefix that is none.
    for unit in ["$", "#999", "#2", "#170", "#171"] {
        let hole = one(&format!(
            "{}#170=( CONTEXT_DEPENDENT_UNIT('block') LENGTH_UNIT() NAMED_UNIT(#6) );\n\
             #171=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILI.,.METRE.) );\n",
            blind("").replace("POSITIVE_LENGTH_MEASURE(6.0),#1", &format!("POSITIVE_LENGTH_MEASURE(6.0),{unit}"))
        ));
        assert_eq!((hole.diameter.as_ref(), hole.depth.as_ref()), (None, length(20.0).as_ref()), "{unit}");
        assert_eq!(kinds(&hole), [HoleFindingKind::NoUnit], "{unit}");
        assert!(hole.findings[0].detail.contains("diameter (6)"), "{}", hole.findings[0].detail);
    }
}

#[test]
fn a_size_that_is_none_is_left_out_and_said() {
    for value in ["#100", "#999", "7.", "'x'"] {
        let hole = one(&blind("").replace("#110,$,#111,$", &format!("#110,$,{value},$")));
        assert_eq!((hole.diameter.as_ref(), kinds(&hole)), (None, vec![HoleFindingKind::NotRead, HoleFindingKind::NotRead]), "{value}");
    }
    let negative = one(&blind("").replace("POSITIVE_LENGTH_MEASURE(6.0)", "POSITIVE_LENGTH_MEASURE(-6.0)"));
    assert_eq!(negative.diameter, None);
}

/// The two ways a file ties faces to a hole, each with the forms it can take.
#[test]
fn faces_are_read_by_each_way_the_standard_has() {
    let by = |faces: &str| {
        let text = blind("").replace(&usage(130, 101, "#70"), faces);
        let hole = one(&text);
        (hole.faces, hole.findings)
    };
    let of = |ids: &[u64]| (ids.to_vec(), vec![]);
    // A usage names one face, or a set of them, for the hole or for its definition.
    assert_eq!(by(&usage(130, 101, "#71")), of(&[71]));
    assert_eq!(by(&usage(130, 101, "SET_REPRESENTATION_ITEM((#72,#71,#72))")), of(&[72, 71]));
    assert_eq!(by(&usage(130, 100, "#73")), of(&[73]));
    assert_eq!(by(&usage(130, 101, "#73").replace("GEOMETRIC_ITEM_SPECIFIC_USAGE", "ITEM_IDENTIFIED_REPRESENTATION_USAGE")), of(&[73]));
    // A shell or a turned face is the faces it holds.
    let shell = "#131=OPEN_SHELL('',(#74,#132));\n#132=ORIENTED_FACE('',*,#75,.F.);\n";
    assert_eq!(by(&format!("{}{shell}", usage(130, 101, "#131"))), of(&[74, 75]));
    // So is a set of turned shells, however the records are nested.
    let turned = "#133=ORIENTED_OPEN_SHELL('',*,#131,.F.);\n";
    let set = usage(130, 101, "SET_REPRESENTATION_ITEM((#133,#76))");
    assert_eq!(by(&format!("{set}{shell}{turned}")), of(&[74, 75, 76]));
    // Records that hold one another deeper than any shell does: what is left out is said.
    let nested: String = (300..320).map(|i| format!("#{i}=ORIENTED_FACE('',*,#{},.F.);\n", i + 1)).collect();
    let (faces, findings) = by(&format!("{}{nested}#320=ORIENTED_FACE('',*,#77,.F.);\n", usage(130, 101, "SET_REPRESENTATION_ITEM((#300,#76))")));
    assert_eq!((faces, findings.iter().map(|f| f.kind).collect::<Vec<_>>()), (vec![76], vec![HoleFindingKind::NotRead]));
    // The hole's own shape representation lists them.
    let shape =
        "#131=PROPERTY_DEFINITION('','',#101);\n#132=SHAPE_DEFINITION_REPRESENTATION(#131,#133);\n#133=SHAPE_REPRESENTATION('',(#76,#77),#5);\n";
    assert_eq!(by(shape), of(&[76, 77]));
    // Nothing else is a face of the hole.
    let (faces, findings) = by(&usage(130, 101, "#33"));
    assert_eq!((faces.len(), findings[0].kind), (0, HoleFindingKind::NoFace));
}

/// An occurrence made of several aspects has the faces of each.
#[test]
fn a_composite_occurrence_has_its_components_faces() {
    let text = blind("").replace(
        "#101=BASIC_ROUND_HOLE_OCCURRENCE('A1','',#13,.T.,#100)",
        "#101=( BASIC_ROUND_HOLE_OCCURRENCE() COMPOSITE_SHAPE_ASPECT() SHAPE_ASPECT('A1','',#13,.T.) SHAPE_ASPECT_OCCURRENCE(#100) )",
    );
    let hole = one(&format!(
        "{}#140=SHAPE_ASPECT('','',#13,.T.);\n#141=SHAPE_ASPECT('','',#13,.T.);\n#142=SHAPE_ASPECT_RELATIONSHIP('','',#101,#140);\n\
         #143=SHAPE_ASPECT_RELATIONSHIP('','',#101,#141);\n{}{}",
        text.replace(&usage(130, 101, "#70"), ""),
        usage(144, 140, "#70"),
        usage(145, 141, "#71"),
    ));
    assert_eq!((hole.faces, hole.findings), (vec![70, 71], vec![]));
}

#[test]
fn a_hole_without_a_face_says_so() {
    let hole = one(&blind("").replace(&usage(130, 101, "#70"), ""));
    assert_eq!((hole.faces.len(), kinds(&hole)), (0, vec![HoleFindingKind::NoFace]));
}

#[test]
fn a_face_of_two_holes_is_said_on_both() {
    let second = "#201=BASIC_ROUND_HOLE_OCCURRENCE('A2','',#13,.T.,#200);\n#200=BASIC_ROUND_HOLE('','',#110,$,#111,$,#120,.F.);\n";
    let read = holes(&format!("{}{second}{}", blind(""), usage(131, 201, "SET_REPRESENTATION_ITEM((#71,#70))")));
    assert_eq!(read.len(), 2);
    for (hole, other) in read.iter().zip(["#201", "#101"]) {
        assert_eq!(kinds(hole), [HoleFindingKind::SharedFace]);
        assert!(hole.findings[0].detail.contains("#70") && hole.findings[0].detail.contains(other), "{}", hole.findings[0].detail);
    }
}

/// Two parts with one shape each have their own holes on it.
#[test]
fn a_face_of_two_parts_is_shared_by_none_of_their_holes() {
    let second = "#14=PRODUCT_DEFINITION('design','',#11,$);\n#15=PRODUCT_DEFINITION_SHAPE('','',#14);\n\
                  #16=SHAPE_DEFINITION_REPRESENTATION(#15,#30);\n#201=BASIC_ROUND_HOLE_OCCURRENCE('A2','',#15,.T.,#200);\n\
                  #200=BASIC_ROUND_HOLE('','',#110,$,#111,$,#120,.F.);\n";
    let read = read(&file(&format!("{}{second}{}", blind(""), usage(131, 201, "#70"))), &mut |_| vec![5]);
    let of: Vec<_> = read.holes.iter().map(|(part, hole)| (*part, hole.id, hole.faces.clone(), kinds(hole))).collect();
    assert_eq!(of, [(12, 101, vec![70], vec![]), (14, 201, vec![70], vec![])]);
}

/// One definition for two holes: each keeps its sizes, and the definition's one position is
/// neither's. A position of the hole's own is.
#[test]
fn a_shared_definition_gives_sizes_and_no_position() {
    let second = "#201=BASIC_ROUND_HOLE_OCCURRENCE('A2','',#13,.T.,#100);\n#202=PROPERTY_DEFINITION('','',#201);\n\
                  #203=SHAPE_DEFINITION_REPRESENTATION(#202,#210);\n";
    let read = holes(&format!("{}{second}{}{}", blind(""), placed(210, [1.0, 2.0, 3.0]), usage(131, 201, "#71")));
    assert_eq!(read.iter().map(|h| h.diameter.clone()).collect::<Vec<_>>(), [length(6.0), length(6.0)]);
    assert_eq!((read[0].placement, kinds(&read[0])), (None, vec![HoleFindingKind::NoPosition]));
    assert_eq!((read[1].placement.unwrap().point, kinds(&read[1])), ([1.0, 2.0, 3.0], vec![]));
}

/// A position in another coordinate space than the part's shape is not one on the part.
#[test]
fn a_position_in_other_coordinates_is_not_used() {
    let other = "#170=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('','3D') );\n";
    let hole = one(&format!("{other}{}", blind("").replace("(#121),#5", "(#121),#170")));
    assert_eq!((hole.placement, kinds(&hole)), (None, vec![HoleFindingKind::NoPosition]));
}

/// The stated diameter against the cylinder the file has for the hole, which is a radius in the
/// units of the part's shape.
#[test]
fn a_diameter_that_is_not_the_cylinders_is_said() {
    let with = |hole: &str, radius: f64| {
        let text = hole.replace(&usage(130, 101, "#70"), &usage(130, 101, "SET_REPRESENTATION_ITEM((#180,#181,#70))"));
        one(&format!(
            "{text}#180=ADVANCED_FACE('',(),#182,.F.);\n#181=ADVANCED_FACE('',(),#182,.F.);\n#182=CYLINDRICAL_SURFACE('',#33,{radius:?});\n"
        ))
    };
    assert_eq!(with(&blind(""), 3.0).findings, vec![]);
    assert_eq!(with(&blind(""), 3.0004).findings, vec![]);
    let differs = with(&blind(""), 3.1);
    assert_eq!(kinds(&differs), [HoleFindingKind::DiameterDiffers]);
    let detail = &differs.findings[0].detail;
    assert!(detail.contains("#180") && detail.contains("6.2 mm") && detail.contains("states 6 mm"), "{detail}");
    // What the file states stays as it is.
    assert_eq!(differs.diameter, length(6.0));
    // A cylinder inside the stated tolerance is right.
    let toleranced = blind("").replace("#110,$,#111,$", "#110,$,#111,#190")
        + "#190=TOLERANCE_VALUE(#191,#192);\n#191=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#1);\n#192=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.3),#1);\n";
    assert_eq!(with(&toleranced, 3.1).findings, vec![]);
    assert_eq!(kinds(&with(&toleranced, 3.2)), [HoleFindingKind::DiameterDiffers]);
    // One between the nominal 6 and the 6.1 to 6.3 it may be is neither.
    assert_eq!(kinds(&with(&toleranced, 3.025)), [HoleFindingKind::DiameterDiffers]);
    assert_eq!(with(&toleranced, 3.0).findings, vec![]);
    // Any of a counterbored hole's diameters is one of its cylinders'.
    let bore = format!(
        "{}#140=EXPLICIT_ROUND_HOLE('','',#111,$,#113,$,#120);\n",
        stepped("COUNTERBORE_HOLE_OCCURRENCE", "COUNTERBORE_HOLE_DEFINITION('','',#120,(#140),$,$,#111,$,.T.)")
    );
    assert_eq!((with(&bore, 3.0).findings, with(&bore, 7.5).findings), (vec![], vec![]));
    assert_eq!(kinds(&with(&bore, 5.0)), [HoleFindingKind::DiameterDiffers]);
}

/// A part whose shape is in representations of two length units: a cylinder is as wide as the
/// units of the one its solid is in say, whichever of the two comes first. One whose units are not
/// known is not compared.
#[test]
fn a_cylinder_is_measured_in_the_units_of_its_own_representation() {
    let inches = "#170=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#8,#2)) REPRESENTATION_CONTEXT('','3D') );\n";
    let with = |representations: &str, radius: f64| {
        let tied = blind("").replace(&usage(130, 101, "#70"), "#130=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#101,#185,#180);\n");
        let ex = file(&format!(
            "{inches}{tied}#180=ADVANCED_FACE('',(),#181,.F.);\n#181=CYLINDRICAL_SURFACE('',#33,{radius:?});\n\
             #182=CLOSED_SHELL('',(#180));\n#183=MANIFOLD_SOLID_BREP('',#182);\n{representations}"
        ));
        let read = [[5, 170], [170, 5]].map(|contexts| read(&ex, &mut |_| contexts.to_vec()).holes.remove(0).1);
        assert_eq!(read[0], read[1], "the order of the part's contexts");
        let [hole, _] = read;
        assert_eq!((hole.faces.as_slice(), hole.diameter), (&[180][..], length(6.0)));
        hole.findings.into_iter().map(|f| (f.kind, f.detail)).collect::<Vec<_>>()
    };
    let (in_mm, in_inches) = ("#185=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#183),#5);\n", "#186=SHAPE_REPRESENTATION('',(#183),#170);\n");
    assert_eq!((with(in_mm, 3.0), with(in_inches, 3.0 / 25.4)), (vec![], vec![]));
    for (representation, radius, wide) in [(in_mm, 3.1, "6.2 mm"), (in_inches, 0.2, "10.16 mm")] {
        let said = with(representation, radius);
        assert!(matches!(&said[..], [(HoleFindingKind::DiameterDiffers, detail)] if detail.contains(wide)), "{said:?}");
    }
    assert_eq!((with("", 3.1), with(&format!("{in_mm}{in_inches}"), 3.1)), (vec![], vec![]));
}

/// What is no hole on a part is named, with the others read all the same.
#[test]
fn what_is_not_read_is_named() {
    let read = all(&format!(
        "{}#200=BASIC_ROUND_HOLE('spare','',$,$,#111,$,#120,.T.);\n\
         #210=BASIC_ROUND_HOLE_OCCURRENCE_IN_ASSEMBLY('line bore','',#13,.T.,#200,(#999));\n\
         #220=BASIC_ROUND_HOLE('loose','',$,$,#111,$,#120,.T.);\n\
         #230=( CHARACTERIZED_OBJECT('','') FEATURE_DEFINITION() HOLE_IN_PANEL() );\n#231=HOLE_IN_PANEL('','');\n\
         #240=BASIC_ROUND_HOLE_OCCURRENCE('odd','',#13,.T.,#13);\n#250=BASIC_ROUND_HOLE_OCCURRENCE('adrift','',#12,.T.,#260);\n\
         #260=BASIC_ROUND_HOLE('','',$,$,#111,$,#120,.T.);\n#251=BASIC_ROUND_HOLE_OCCURRENCE('adrift','',#999,.T.,#260);\n\
         #270=EXTERNALLY_DEFINED_FEATURE_DEFINITION('M6','thread',IDENTIFIER('M6'),#999);\n",
        blind("")
    ));
    // A shape aspect of the part itself, rather than of its shape, is taken as on the part.
    assert_eq!(read.holes.iter().map(|(_, h)| h.id).collect::<Vec<_>>(), [101, 250]);
    let expected = [
        "BASIC_ROUND_HOLE_OCCURRENCE_IN_ASSEMBLY #210 \"line bore\"",
        "BASIC_ROUND_HOLE_OCCURRENCE #240 \"odd\"",
        "BASIC_ROUND_HOLE_OCCURRENCE #251 \"adrift\"",
        "BASIC_ROUND_HOLE #220 \"loose\"",
        "2 HOLE_IN_PANEL",
        "1 EXTERNALLY_DEFINED_FEATURE_DEFINITION",
    ];
    assert_eq!(read.not_read.len(), expected.len(), "{:#?}", read.not_read);
    for (line, start) in read.not_read.iter().zip(expected) {
        assert!(line.starts_with(start), "{line}");
    }
}

/// Many occurrences of what is no hole are gone through once each: this file took over a minute
/// when each was looked up among all of them.
#[test]
fn many_occurrences_without_a_definition_are_read_at_once() {
    let n = 200_000u64;
    let many: String = (0..n).map(|i| format!("#{}=BASIC_ROUND_HOLE_OCCURRENCE('','',#13,.T.,#13);\n", 1000 + i)).collect();
    let ex = file(&many);
    let start = std::time::Instant::now();
    let read = read(&ex, &mut |_| vec![5]);
    assert_eq!((read.holes.len(), read.not_read.len()), (0, MAX_NOTES + 1));
    assert!(read.not_read[MAX_NOTES].contains(&format!("{} more", n as usize - MAX_NOTES)));
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

/// The position of a definition many holes share is looked for once, whether or not its
/// representation has one: these files took minutes when each hole went through all the items of
/// that representation.
#[test]
fn a_position_many_holes_share_is_looked_for_once() {
    let n = 30_000u64;
    let holes: String = (0..n).map(|i| format!("#{}=BASIC_ROUND_HOLE_OCCURRENCE('','',#13,.T.,#100);\n", 1000 + i)).collect();
    let many = "#34,".repeat(n as usize);
    for (last, position) in [("#33", "30001 holes share its definition"), ("#34", "does not say where it is")] {
        let shape = placed(120, [10.0, 5.0, 8.0]).replace("(#121)", &format!("({many}{last})"));
        let ex = file(&(blind("").replace(&placed(120, [10.0, 5.0, 8.0]), &shape) + &holes));
        let start = std::time::Instant::now();
        let read = read(&ex, &mut |_| vec![5]);
        assert_eq!(read.holes.len(), n as usize + 1);
        for (_, hole) in &read.holes {
            assert!(hole.findings.iter().any(|f| f.kind == HoleFindingKind::NoPosition && f.detail.contains(position)), "{hole:?}");
        }
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }
}

#[test]
fn a_file_without_hole_records_has_none() {
    assert_eq!(all("#100=SHAPE_ASPECT('hole','',#13,.T.);\n#101=SOLID_WITH_HOLE('',#999);\n"), FileHoles::default());
}

/// A round hole of the older form (#id, itself on the part): its diameter (#id+1 to #id+7), depth
/// (#id+10 to #id+17), bottom (#id+20 to #id+27, `bottom` with the parameters `values`) and,
/// where `taper` has a parameter, taper (#id+30 to #id+37). `turned` gives the relationships the
/// other way round.
fn profiled(id: u64, faces: &str, diameter: f64, depth: f64, bottom: (&str, &str), taper: Option<(&str, &str)>, turned: bool) -> String {
    let component = |at: u64, occurrence: &str, relationship: &str, record: &str, description: &str, values: &str| {
        let n = |k: u64| id + at + k;
        let (relating, related) = if turned { (n(1), n(2)) } else { (n(2), n(1)) };
        format!(
            "#{}=SHAPE_ASPECT('','{occurrence}',#{},.T.);\n#{}={record}('','{description}',#{},.F.);\n#{}={relationship},#{relating},#{related});\n\
             #{}=PROPERTY_DEFINITION('','',#{});\n#{}=PROPERTY_DEFINITION_REPRESENTATION(#{},#{});\n\
             #{}=SHAPE_REPRESENTATION_WITH_PARAMETERS('',({values}),#5);\n",
            n(1),
            id + 40,
            n(2),
            id + 40,
            n(3),
            n(4),
            n(2),
            n(5),
            n(4),
            n(6),
            n(6),
        )
    };
    let named = |id: u64, name: &str, measure: &str, unit: u64| {
        format!("#{id}=( {measure}_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT({measure}) REPRESENTATION_ITEM('{name}') );\n")
            .replace(&format!("{measure}) REP"), &format!("{measure},#{unit}) REP"))
            .replacen(&format!("{measure}_WITH"), &format!("{}_WITH", measure.split('(').next().unwrap()), 1)
    };
    let mut out = format!(
        "#{id}=( CHARACTERIZED_OBJECT('bore','') FEATURE_DEFINITION() INSTANCED_FEATURE() ROUND_HOLE() SHAPE_ASPECT('','',#13,.T.) );\n\
         #{}=PRODUCT_DEFINITION_SHAPE('','',#{id});\n{}{}{}{}{}",
        id + 40,
        component(
            0,
            "diameter occurrence",
            "SHAPE_DEFINING_RELATIONSHIP('diameter','profile usage'",
            "CIRCULAR_CLOSED_PROFILE",
            "",
            &format!("#33,#{}", id + 7)
        ),
        named(id + 7, "diameter", &format!("LENGTH_MEASURE({diameter:?})"), 1),
        component(
            10,
            "hole depth occurrence",
            "SHAPE_DEFINING_RELATIONSHIP('hole depth','path feature component usage'",
            "PATH_FEATURE_COMPONENT",
            "linear",
            &format!("#33,#{}", id + 17)
        ),
        named(id + 17, "distance", &format!("LENGTH_MEASURE({depth:?})"), 1),
        usage(id + 41, id, faces),
    );
    let value = |id: u64, (name, value): (&str, &str)| match value.strip_suffix("deg") {
        _ if value.is_empty() => String::new(),
        Some(angle) => named(id, name, &format!("PLANE_ANGLE_MEASURE({angle})"), 3),
        None => named(id, name, &format!("LENGTH_MEASURE({value})"), 1),
    };
    let (shape, values) = bottom;
    let (name, of) = values.split_once('=').unwrap_or_default();
    let listed = if of.is_empty() { String::new() } else { format!("#{}", id + 27) };
    out += &component(
        20,
        "bottom condition occurrence",
        "FEATURE_COMPONENT_RELATIONSHIP('hole depth end','hole bottom usage'",
        "HOLE_BOTTOM",
        shape,
        &listed,
    );
    out += &value(id + 27, (name, of));
    if let Some((kind, values)) = taper {
        out += &component(
            30,
            "change in diameter occurrence",
            "FEATURE_COMPONENT_RELATIONSHIP('','taper usage'",
            "TAPER",
            kind,
            &format!("#{}", id + 37),
        );
        out += &value(id + 37, values.split_once('=').unwrap());
    }
    // Where the hole is: the placement in its own representation.
    out + &format!(
        "#{}=PROPERTY_DEFINITION('','',#{id});\n#{}=SHAPE_DEFINITION_REPRESENTATION(#{},#{});\n#{}=SHAPE_REPRESENTATION_WITH_PARAMETERS('',(#{}),#5);\n\
         #{}=AXIS2_PLACEMENT_3D('orientation',#{},#{},$);\n#{}=CARTESIAN_POINT('',({id}.,2.,3.));\n#{}=DIRECTION('',(0.,0.,-1.));\n",
        id + 42,
        id + 43,
        id + 42,
        id + 44,
        id + 44,
        id + 45,
        id + 45,
        id + 46,
        id + 47,
        id + 46,
        id + 47,
    )
}

#[test]
fn a_hole_of_the_older_form_is_read() {
    for turned in [false, true] {
        let hole = one(&profiled(200, "#70", 8.0, 25.0, ("conical", "tip angle=118.deg"), None, turned));
        assert_eq!((hole.id, hole.name.as_str(), hole.record.as_str(), hole.kind), (200, "bore", "ROUND_HOLE", HoleKind::Simple));
        assert_eq!((hole.diameter, hole.depth, hole.through), (length(8.0), length(25.0), Some(false)));
        let bottom = hole.bottom.unwrap();
        assert_eq!(bottom.kind, BottomKind::Conical);
        assert!((bottom.tip_angle.unwrap() - 118f64.to_radians()).abs() < 1e-12);
        assert_eq!(hole.placement, Some(HolePlacement { point: [200.0, 2.0, 3.0], axis: DOWN }));
        assert_eq!((hole.taper, hole.faces, hole.findings), (None, vec![70], vec![]));
    }
    // This form gives a through hole a depth too, so that is no contradiction.
    let through = one(&profiled(200, "#70", 8.0, 25.0, ("through", ""), Some(("diameter taper", "final diameter=7.5")), false));
    assert_eq!((through.through, through.depth, through.bottom), (Some(true), length(25.0), None));
    assert_eq!((through.taper, through.findings), (Some(HoleTaper { angle: None, final_diameter: Some(7.5) }), vec![]));
}

/// `COMPOSITE_HOLE` #100 of the round holes #200 and #300.
fn composite(kind: &str) -> String {
    format!(
        "#100=( CHARACTERIZED_OBJECT('seat','{kind}') COMPOSITE_HOLE() COMPOUND_FEATURE() FEATURE_DEFINITION() INSTANCED_FEATURE() SHAPE_ASPECT('','',#13,.T.) );\n\
         #101=PRODUCT_DEFINITION_SHAPE('','',#100);\n#102=COMPOSITE_SHAPE_ASPECT('compound feature in solid','',#101,.T.);\n\
         #103=FEATURE_COMPONENT_RELATIONSHIP('','',#102,#200);\n#104=FEATURE_COMPONENT_RELATIONSHIP('','',#102,#300);\n"
    )
}

/// A compound hole is one hole: its two parts are not listed again on their own.
#[test]
fn a_compound_hole_of_the_older_form_is_one_hole() {
    let narrow = |id: u64, face: &str| profiled(id, face, 6.0, 20.0, ("flat", ""), None, false);
    let wide = |id: u64, face: &str| profiled(id, face, 11.0, 6.0, ("through", ""), None, false);
    for (text, at) in [(narrow(200, "#70") + &wide(300, "#71"), 300.0), (narrow(300, "#70") + &wide(200, "#71"), 200.0)] {
        let hole = one(&(composite("counterbore") + &text));
        assert_eq!((hole.id, hole.name.as_str(), hole.record.as_str(), hole.kind), (100, "seat", "COMPOSITE_HOLE", HoleKind::Counterbore));
        assert_eq!((hole.diameter, hole.depth, hole.through), (length(6.0), length(20.0), Some(false)));
        assert_eq!(hole.steps, [step(11.0, 6.0)]);
        // It starts where its wider part does.
        assert_eq!(hole.placement.unwrap().point, [at, 2.0, 3.0]);
        assert_eq!((hole.faces, hole.findings), (vec![71, 70], vec![]));
    }
    let cone = profiled(300, "#71", 12.0, 3.0, ("through", ""), Some(("angle taper", "taper angle=45.deg")), false);
    let hole = one(&(composite("countersunk") + &narrow(200, "#70") + &cone));
    assert_eq!((hole.kind, hole.diameter, hole.steps.len()), (HoleKind::Countersink, length(6.0), 0));
    let cone = hole.cone.unwrap();
    assert_eq!((cone.diameter, cone.depth, cone.angle), (length(12.0), length(3.0), None));
    // The file states a taper's angle, which is not said to be the full angle of the cone.
    assert!((cone.taper.unwrap().angle.unwrap() - 45f64.to_radians()).abs() < 1e-12);
    // One of another kind, or of one hole, is named and not read.
    let odd = all(&(composite("keyhole") + &narrow(200, "#70") + &wide(300, "#71")));
    assert_eq!((odd.holes.len(), odd.not_read.len()), (0, 1), "{:?}", odd.not_read);
    assert!(odd.not_read[0].contains("keyhole"));
    let lone = all(&(composite("counterbore") + &narrow(200, "#70")));
    assert_eq!((lone.holes.len(), lone.not_read.len()), (0, 1), "{:?}", lone.not_read);
}

/// Hostile files: every parameter of every record of both forms, replaced by each kind of value
/// one can hold, and dropped. Nothing panics, and every size that is read is a real one.
#[test]
fn hostile_records_never_panic() {
    let text = format!(
        "{}#140=EXPLICIT_ROUND_HOLE('','',#111,$,#113,$,#120);\n#150=TOLERANCE_VALUE(#111,#112);\n#102=ROUND_HOLE_BOTTOM_CONDITION(#100,.CONICAL.,$,$,$,#114,$);\n{}{}{}",
        stepped("COUNTERBORE_HOLE_OCCURRENCE", "COUNTERBORE_HOLE_DEFINITION('M6','',#120,(#140,#100),#110,#150,#111,#150,.F.)"),
        composite("countersunk").replace("#10", "#50"),
        profiled(200, "#70", 6.0, 20.0, ("spherical", "radius=3."), None, false),
        profiled(300, "SET_REPRESENTATION_ITEM((#71,#72))", 12.0, 3.0, ("through", ""), Some(("angle taper", "taper angle=45.deg")), true),
    );
    let ex = file(&text);
    let base = read(&ex, &mut |_| vec![5]);
    assert_eq!(base.holes.len(), 2, "{base:#?}");
    let hostile = |id: u64| {
        let nested = (0..64).fold(Param::Ref(id), |inner, _| Param::List(vec![inner]));
        [
            Param::Null,
            Param::Derived,
            Param::Ref(id),
            Param::Ref(u64::MAX),
            Param::Int(i64::MIN),
            Param::Real(f64::NAN),
            Param::Real(f64::MAX),
            Param::Str(String::new()),
            Param::Enum("X".into()),
            Param::List(vec![]),
            Param::Typed("LENGTH_MEASURE".into(), vec![]),
            nested,
        ]
    };
    let mut tried = 0;
    for id in ex.entities.keys().copied().filter(|id| *id >= 100) {
        for record in 0..ex.entities[&id].records.len() {
            let count = ex.entities[&id].records[record].params.len();
            for param in 0..count {
                for value in hostile(id) {
                    let mut ex = ex.clone();
                    ex.entities.get_mut(&id).unwrap().records[record].params[param] = value;
                    check(&ex);
                    tried += 1;
                }
                let mut ex = ex.clone();
                ex.entities.get_mut(&id).unwrap().records[record].params.truncate(param);
                check(&ex);
                tried += 1;
            }
        }
    }
    assert!(tried > 1000, "{tried}");
}

fn check(ex: &Exchange) {
    for (_, hole) in read(ex, &mut |_| vec![5]).holes {
        for size in hole.diameter.iter().chain(&hole.depth).chain(hole.steps.iter().flat_map(|s| s.diameter.iter().chain(&s.depth))) {
            assert!(size.value.is_finite() && size.value > 0.0);
        }
        assert!(hole.placement.is_none_or(|p| p.point.iter().chain(&p.axis).all(|x| x.is_finite())));
    }
}
