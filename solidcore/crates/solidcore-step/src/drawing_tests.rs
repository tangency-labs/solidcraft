//! Drawn annotations read from small files written here, whose boxes and counts follow from their
//! coordinates.

use solidcore_record::step::drawing::{DataKind, Drawing, DrawingData, Drawings, DrawnLines, DrawnPart};

use super::parts::Parts;
use super::{CIRCLE_PIECES, ITEM_STEPS, MAX_DEPTH, MAX_DRAWINGS, MAX_LINES, MAX_PIECES, MAX_TEXT, may_draw, read, read_lines};
use crate::p21;

/// One flatness frame (#10) and one datum (#20), both drawn, on one annotation plane at z = 5 whose
/// reading direction is Y, shown by the view 'Front'. The frame is also a tolerance (#30) on face
/// #50; the datum is linked to a plain shape aspect (#32) on face #51.
const DRAWN: &str = "#10=DRAUGHTING_CALLOUT('Flatness.1',(#11));\n\
    #11=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#12);\n\
    #12=(GEOMETRIC_REPRESENTATION_ITEM()REPOSITIONED_TESSELLATED_ITEM(#13)REPRESENTATION_ITEM('flatness')TESSELLATED_GEOMETRIC_SET((#14,#15))TESSELLATED_ITEM());\n\
    #13=AXIS2_PLACEMENT_3D('',#60,#70,#72);\n\
    #14=TESSELLATED_CURVE_SET('',#16,((1,2,3),(3,4)));\n\
    #15=COMPLEX_TRIANGULATED_SURFACE_SET('',#16,4,(),(),((1,2,4,3)),());\n\
    #16=COORDINATES_LIST('',4,((0.,0.,0.),(8.,0.,0.),(0.,2.,0.),(8.,2.,0.)));\n\
    #20=DRAUGHTING_CALLOUT('Simple Datum.1',(#21));\n\
    #21=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#22);\n\
    #22=TESSELLATED_GEOMETRIC_SET('datum',(#23));\n\
    #23=TRIANGULATED_SURFACE_SET('',#16,4,(),(),((1,2,3)));\n\
    #30=FLATNESS_TOLERANCE('Flatness.1','',#33,#31);\n\
    #31=SHAPE_ASPECT('','',#34,.T.);\n\
    #32=SHAPE_ASPECT('','',#34,.T.);\n\
    #33=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.1),#81);\n\
    #40=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#30,#90,#10);\n\
    #41=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#32,#90,#20);\n\
    #42=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#31,#91,#50);\n\
    #43=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#32,#91,#51);\n\
    #50=ADVANCED_FACE('',(),#73,.T.);\n\
    #51=ADVANCED_FACE('',(),#73,.T.);\n\
    #60=CARTESIAN_POINT('',(10.,20.,5.));\n\
    #61=CARTESIAN_POINT('',(0.,0.,5.));\n\
    #70=DIRECTION('',(0.,0.,1.));\n\
    #71=DIRECTION('',(0.,1.,0.));\n\
    #72=DIRECTION('',(1.,0.,0.));\n\
    #73=PLANE('',#74);\n\
    #74=AXIS2_PLACEMENT_3D('',#61,#70,#71);\n\
    #75=ANNOTATION_PLANE('',(),#73,(#10,#20));\n\
    #80=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#81))REPRESENTATION_CONTEXT('',''));\n\
    #81=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n\
    #90=DRAUGHTING_MODEL('',(#10,#20,#75),#80);\n\
    #91=ADVANCED_BREP_SHAPE_REPRESENTATION('',(),#80);\n\
    #92=(CHARACTERIZED_OBJECT('','')CHARACTERIZED_REPRESENTATION()DRAUGHTING_MODEL()REPRESENTATION('Front',(#93,#10,#20,#75),#80));\n\
    #93=CAMERA_MODEL_D3('Front camera',#74,$);\n";

fn exchange(entities: &str) -> p21::Exchange {
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{entities}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    p21::parse(&text).unwrap()
}

fn drawings(entities: &str) -> Drawings {
    read(&exchange(entities))
}

/// The lines of each drawing of a file, which it lists the same with them and without.
fn lines(entities: &str) -> Vec<DrawnLines> {
    let ex = exchange(entities);
    let (list, lines) = read_lines(&ex);
    assert_eq!((&list, list.drawings.len()), (&read(&ex), lines.len()));
    lines
}

/// [`DRAWN`] with `from` replaced by `to`, which must be in it.
fn with(from: &str, to: &str) -> String {
    let changed = DRAWN.replace(from, to);
    assert_ne!(changed, DRAWN, "{from}");
    changed
}

fn items(read: &Drawings) -> Vec<u64> {
    read.drawings.iter().map(|d| d.item).collect()
}

#[test]
fn a_drawing_says_what_it_is_where_it_lies_and_what_it_draws() {
    let read = drawings(DRAWN);
    assert_eq!(read.not_read, Vec::<String>::new());
    let [frame, datum] = read.drawings.as_slice() else { panic!("{read:?}") };
    assert_eq!((frame.item, frame.name.as_str(), frame.kind.as_str()), (10, "Flatness.1", "flatness"));
    assert_eq!((frame.views.as_slice(), frame.faces.as_slice()), (&["Front".to_string()][..], &[50][..]));
    assert_eq!(frame.data, [DrawingData { item: 30, kind: DataKind::Tolerance }]);
    let drawn = frame.drawn.as_ref().unwrap();
    // Two lines and a strip of two triangles over the same four points, counted once per item.
    assert_eq!((drawn.points, drawn.lines, drawn.circles, drawn.triangles), (8, 2, 0, 2));
    assert_eq!((drawn.min, drawn.max), ([10.0, 20.0, 5.0], [18.0, 22.0, 5.0]));
    // The plane reads along Y: the frame is 2 mm wide along it and 8 mm high.
    assert_eq!(drawn.size, Some([2.0, 8.0]));
    let plane = frame.plane.unwrap();
    assert_eq!((plane.origin, plane.x, plane.z), ([0.0, 0.0, 5.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]));

    // Linked to a face and to no requirement: a drawing, never a datum.
    assert_eq!((datum.item, datum.kind.as_str(), datum.faces.as_slice(), datum.data.len()), (20, "datum", &[51][..], 0));
    let drawn = datum.drawn.as_ref().unwrap();
    assert_eq!((drawn.points, drawn.lines, drawn.triangles), (3, 0, 1));
    assert_eq!((drawn.min, drawn.max), ([0.0, 0.0, 0.0], [8.0, 2.0, 0.0]));
}

/// The lines and triangles lie where the box says, joined as the file joins them.
#[test]
fn the_lines_of_a_drawing_are_the_files_in_their_place() {
    let [frame, datum] = lines(DRAWN).try_into().unwrap();
    let corners = [[10.0, 20.0, 5.0], [18.0, 20.0, 5.0], [10.0, 22.0, 5.0], [18.0, 22.0, 5.0]];
    // The line set first, then the strip 1 2 4 3 with points of its own.
    assert_eq!(frame.points, [corners[0], corners[1], corners[2], corners[3], corners[0], corners[1], corners[3], corners[2]]);
    assert_eq!(frame.lines, [[0, 1], [1, 2], [2, 3]]);
    assert_eq!(frame.triangles, [[4, 5, 6], [6, 5, 7]]);
    assert_eq!((datum.points.len(), datum.lines.len(), datum.triangles.as_slice()), (3, 0, &[[0, 1, 2]][..]));
}

/// A circle is a closed ring of straight pieces with every corner on it, and costs their number.
#[test]
fn a_circle_is_drawn_as_a_ring() {
    let circle = with("#11=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#12)", "#11=ANNOTATION_CURVE_OCCURRENCE('',(),#100)")
        + "#100=GEOMETRIC_CURVE_SET('',(#102));\n#102=CIRCLE('',#104,2.);\n#104=AXIS2_PLACEMENT_3D('',#60,#72,#71);\n";
    let ring = lines(&circle).swap_remove(0);
    assert_eq!((ring.points.len(), ring.lines.len()), (CIRCLE_PIECES as usize, CIRCLE_PIECES as usize));
    assert_eq!((ring.lines[0], ring.lines.last()), ([0, 1], Some(&[CIRCLE_PIECES - 1, 0])));
    for [x, y, z] in &ring.points {
        assert!((x - 10.0).abs() < 1e-12 && ((y - 20.0).hypot(z - 5.0) - 2.0).abs() < 1e-12, "{x} {y} {z}");
    }
    let many = MAX_PIECES / CIRCLE_PIECES as usize + 1;
    let read = drawings(&circle.replace("(#102)", &format!("({})", vec!["#102"; many].join(","))));
    let why = format!("drawing `Flatness.1` (#10): the file's drawings have more than {MAX_PIECES} pieces of line");
    assert_eq!((items(&read), read.not_read), (vec![20], vec![why]));
}

/// Two parts, #500 with the solid #510 and #600 with #610 and a shape mapped into it (#611). An
/// assembly #400 places the second. The first is in the context of [`DRAWN`]'s drawings.
const PARTS: &str = "#400=PRODUCT_DEFINITION('','',$,$);\n#401=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#400,#600,$);\n\
    #500=PRODUCT_DEFINITION('','',$,$);\n#501=PRODUCT_DEFINITION_SHAPE('','',#500);\n#502=SHAPE_REPRESENTATION('',(),#80);\n\
    #503=SHAPE_DEFINITION_REPRESENTATION(#501,#502);\n#504=SHAPE_REPRESENTATION_RELATIONSHIP('','',#502,#505);\n\
    #505=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#510),#80);\n#510=MANIFOLD_SOLID_BREP('',#99);\n\
    #600=PRODUCT_DEFINITION('','',$,$);\n#601=PRODUCT_DEFINITION_SHAPE('','',#600);\n\
    #602=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#610,#612),#89);\n#603=SHAPE_DEFINITION_REPRESENTATION(#601,#602);\n\
    #610=MANIFOLD_SOLID_BREP('',#99);\n#611=MANIFOLD_SOLID_BREP('',#99);\n#612=MAPPED_ITEM('',#613,#74);\n\
    #613=REPRESENTATION_MAP(#74,#614);\n#614=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#611),#80);\n\
    #89=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#81))REPRESENTATION_CONTEXT('',''));\n";

/// Following the parts' shapes counts what it goes through, before it does: 300 parts share a
/// surface model of 1,000 closed shells and an open one, which is taken apart once.
#[test]
fn a_shape_many_parts_share_is_taken_apart_once() {
    let shells: String = (1000..2000).map(|id| format!("#{id}=CLOSED_SHELL('',());\n")).collect();
    let listed: Vec<String> = (1000..=2000).map(|id| format!("#{id}")).collect();
    let mut text = DRAWN.to_owned() + &shells + "#2000=OPEN_SHELL('',());\n";
    text += &format!("#700=SHELL_BASED_SURFACE_MODEL('',({}));\n", listed.join(","));
    for part in (3000..6000).step_by(10) {
        let [shape, representation, same] = [part + 1, part + 2, part + 3];
        text += &format!(
            "#{part}=PRODUCT_DEFINITION('','',$,$);\n#{shape}=PRODUCT_DEFINITION_SHAPE('','',#{part});\n\
             #{representation}=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#700),#80);\n#{same}=SHAPE_DEFINITION_REPRESENTATION(#{shape},#{representation});\n"
        );
    }
    let ex = exchange(&text);
    let mut parts = Parts::default();
    ex.entities.values().for_each(|e| parts.take(&ex, e));
    let mut steps = 0;
    parts
        .follow(&ex, |n| {
            steps += n;
            Ok(())
        })
        .unwrap();
    let (each, model) = (300 * 2 * ITEM_STEPS, 1002 * ITEM_STEPS);
    assert_eq!(steps, each + model);
    // Over the limit, the model is not taken apart, and one line says what is missing.
    let far = |n: usize| if n > 1000 * ITEM_STEPS { Err("too much".to_owned()) } else { Ok(()) };
    let mut parts = Parts::default();
    ex.entities.values().for_each(|e| parts.take(&ex, e));
    assert_eq!(parts.follow(&ex, far), Err("too much".to_owned()));
}

/// The names of the records tell a file that may draw annotations from one that draws none, in any
/// case and by ISO's short names; a product's name does not.
#[test]
fn the_names_of_records_say_that_a_file_may_draw() {
    assert!(may_draw(DRAWN) && may_draw(&DRAWN.to_lowercase()));
    assert!(!may_draw(PARTS) && !may_draw(""));
    for (record, draws) in [
        ("#1=DRGCLL('',(#2));", true),
        ("#1=ANNOCC('',(),#2);", true),
        ("#1=anploc ('',(),#2,.ANNOTATION_TEXT.,1.);", true),
        ("#1=(ANNOTATION_OCCURRENCE()DRAUGHTING_ANNOTATION_OCCURRENCE()STYLED_ITEM((),#2));", true),
        ("#1=ANNOTATION_PLANE('',(),#2,());", false),
        ("#1=PRODUCT('ANNOTATION_OCCURRENCE','DRAUGHTING_CALLOUT','',(#2));", false),
        ("#1=!ANNOTATION_OCCURRENCE('');", false),
    ] {
        assert_eq!(may_draw(record), draws, "{record}");
    }
}

/// A drawing is on the part whose shape shares its context, or else on the one that has the
/// aspects it is linked to; between several placed parts nothing is guessed.
#[test]
fn a_drawing_is_on_the_part_of_its_context_or_of_its_links() {
    let on = |entities: &str| {
        let read = drawings(entities);
        let of = |at: usize| read.drawings[at].part.map(|part| read.parts[part].clone());
        [of(0), of(1)]
    };
    let part = |solids: &[u64], is_root| Some(DrawnPart { solids: solids.to_vec(), is_root });
    let one = DRAWN.to_owned() + PARTS;
    assert_eq!(on(&one), [part(&[510], true), part(&[510], true)]);
    // The shape of the other part, with what is mapped into it.
    let other = one.replace("(#10,#20,#75),#80)", "(#10,#20,#75),#89)").replace("(#93,#10,#20,#75),#80)", "(#93,#10,#20,#75),#89)");
    assert_eq!(on(&other), [part(&[610, 611], false), part(&[610, 611], false)]);
    // Both in one context: the frame's aspect is of #600, and the datum's of no part.
    let shared = one.replace("#610,#612),#89", "#610,#612),#80").replace("#31=SHAPE_ASPECT('','',#34,.T.)", "#31=SHAPE_ASPECT('','',#601,.T.)");
    assert_eq!(on(&shared), [part(&[610, 611], false), None]);
    // Nothing places either: the axes of both are the file's.
    let roots = shared.replace("#401=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#400,#600,$);\n", "");
    assert_eq!(on(&roots), [part(&[610, 611], true), part(&[], true)]);
    // A solid two parts have says of neither where it is.
    let both = one.replace("(#510),#80)", "(#510,#611),#80)");
    assert_eq!(on(&both), [part(&[510], true), part(&[510], true)]);
    // A file with no part at all.
    assert_eq!(on(DRAWN), [part(&[], true), part(&[], true)]);
}

/// The context of the model a drawing is in gives its unit, for its coordinates, the places of its
/// sets and its plane alike.
#[test]
fn a_drawing_in_inches_comes_in_millimetres() {
    let inch = "#81=(CONVERSION_BASED_UNIT('INCH',#82)LENGTH_UNIT()NAMED_UNIT(*));\n\
        #82=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#83);\n#83=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n";
    let read = drawings(&with("#81=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n", inch));
    let frame = &read.drawings[0];
    let drawn = frame.drawn.as_ref().unwrap();
    for (got, inches) in drawn.min.iter().chain(&drawn.max).chain(&drawn.size.unwrap()).zip([10.0, 20.0, 5.0, 18.0, 22.0, 5.0, 2.0, 8.0]) {
        assert!((got - inches * 25.4).abs() < 1e-9, "{got} for {inches} in");
    }
    assert_eq!(frame.plane.unwrap().origin, [0.0, 0.0, 5.0 * 25.4]);
    let inch = with("#81=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n", inch);
    let [x, y, z] = lines(&inch)[0].points[1];
    assert!((x - 18.0 * 25.4).abs() < 1e-9 && (y - 20.0 * 25.4).abs() < 1e-9 && (z - 5.0 * 25.4).abs() < 1e-9, "{x} {y} {z}");
}

/// A set placed inside a placed set takes both placements, the inner one first, each once.
#[test]
fn nested_placements_are_applied_once_each() {
    // The outer set turns X to Y and moves by (10, 20, 5); the inner one moves by (0, 0, 5).
    let nested = with(
        "REPOSITIONED_TESSELLATED_ITEM(#13)REPRESENTATION_ITEM('flatness')TESSELLATED_GEOMETRIC_SET((#14,#15))",
        "REPOSITIONED_TESSELLATED_ITEM(#17)REPRESENTATION_ITEM('flatness')TESSELLATED_GEOMETRIC_SET((#18))",
    ) + "#17=AXIS2_PLACEMENT_3D('',#60,#70,#71);\n#19=AXIS2_PLACEMENT_3D('',#61,#70,#72);\n\
           #18=(GEOMETRIC_REPRESENTATION_ITEM()REPOSITIONED_TESSELLATED_ITEM(#19)REPRESENTATION_ITEM('')TESSELLATED_GEOMETRIC_SET((#14))TESSELLATED_ITEM());\n";
    let read = drawings(&nested);
    let drawn = read.drawings[0].drawn.as_ref().unwrap();
    // (8, 2, 0) → (8, 2, 5) → (10 − 2, 20 + 8, 5 + 5).
    assert_eq!((drawn.min, drawn.max), ([8.0, 20.0, 10.0], [10.0, 28.0, 10.0]));
}

/// A surface set with a place of its own is one record of several types, each with its own
/// attributes. It reads as the plain set does, moved by that place.
#[test]
fn a_surface_set_with_its_own_place_is_read() {
    let placed = |record: &str, own: &str, at: &str| {
        format!(
            "({record}({own})GEOMETRIC_REPRESENTATION_ITEM()REPOSITIONED_TESSELLATED_ITEM({at})REPRESENTATION_ITEM('')\
             TESSELLATED_ITEM()TESSELLATED_SURFACE_SET(#16,4,()))"
        )
    };
    let strips = with(
        "COMPLEX_TRIANGULATED_SURFACE_SET('',#16,4,(),(),((1,2,4,3)),())",
        &placed("COMPLEX_TRIANGULATED_SURFACE_SET", "(),((1,2,4,3)),()", "#17"),
    );
    let both = strips.replace("TRIANGULATED_SURFACE_SET('',#16,4,(),(),((1,2,3)))", &placed("TRIANGULATED_SURFACE_SET", "(),((1,2,3))", "#17"));
    assert_ne!(strips, both);
    let read = drawings(&(both + "#17=AXIS2_PLACEMENT_3D('',#61,#70,#72);\n"));
    assert_eq!(read.not_read, Vec::<String>::new());
    let [frame, datum] = [0, 1].map(|at| read.drawings[at].drawn.as_ref().unwrap());
    assert_eq!((frame.points, frame.lines, frame.triangles), (8, 2, 2));
    // The lines stay at the set's height, 5; the strip is 5 above them.
    assert_eq!((frame.min, frame.max), ([10.0, 20.0, 5.0], [18.0, 22.0, 10.0]));
    assert_eq!((datum.points, datum.triangles, datum.min, datum.max), (3, 1, [0.0, 0.0, 5.0], [8.0, 2.0, 5.0]));
}

/// Lines and circles given as curves: a circle's box is exact, not that of points on it.
#[test]
fn polylines_and_circles_have_exact_boxes() {
    let curves = with("#11=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#12)", "#11=ANNOTATION_CURVE_OCCURRENCE('',(),#100)")
        + "#100=GEOMETRIC_CURVE_SET('diameter',(#101,#102,#103));\n#101=POLYLINE('',(#61,#60));\n\
           #102=CIRCLE('',#104,2.);\n#103=ELLIPSE('',#105,5.,1.);\n#104=AXIS2_PLACEMENT_3D('',#60,#72,#71);\n#105=AXIS2_PLACEMENT_3D('',#60,#70,#71);\n";
    let read = drawings(&curves);
    let frame = &read.drawings[0];
    let drawn = frame.drawn.as_ref().unwrap();
    assert_eq!(frame.kind, "diameter");
    assert_eq!((drawn.points, drawn.lines, drawn.circles, drawn.triangles), (2, 1, 2, 0));
    // The circle stands across X at (10, 20, 5): y 18 to 22, z 3 to 7. The ellipse lies flat, its
    // long half axis along Y: x 9 to 11, y 15 to 25. The line starts at (0, 0, 5).
    assert_eq!((drawn.min, drawn.max), ([0.0, 0.0, 3.0], [11.0, 25.0, 7.0]));
    let filled = curves
        .replace("GEOMETRIC_CURVE_SET('diameter',(#101,#102,#103))", "ANNOTATION_FILL_AREA('',(#102))")
        .replace("ANNOTATION_CURVE_OCCURRENCE", "ANNOTATION_FILL_AREA_OCCURRENCE")
        .replace("(),#100)", "(),#100,#61)");
    let read = drawings(&filled);
    assert_eq!(read.drawings[0].drawn.as_ref().unwrap().max, [10.0, 22.0, 7.0], "an outline to fill: {:?}", read.not_read);
    let read = drawings(&curves.replace("#103=ELLIPSE('',#105,5.,1.)", "#103=LINE('',#61,#61)"));
    assert_eq!(
        (items(&read), read.not_read),
        (vec![20], vec!["drawing `Flatness.1` (#10): #103 is a LINE: drawings made of it are not read yet".into()])
    );
}

/// The place a file gives for an annotation is no drawing: it is listed with its place and data.
#[test]
fn a_placeholder_is_a_place_without_a_drawing() {
    let place = with("#11=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#12)", "#11=ANNOTATION_PLACEHOLDER_OCCURRENCE('',(),#100,.ANNOTATION_TEXT.,1.)")
        + "#100=GEOMETRIC_SET('datum',(#13));\n";
    let read = drawings(&place);
    assert_eq!((items(&read), read.not_read.len()), (vec![10, 20], 0));
    let frame = &read.drawings[0];
    assert_eq!((&frame.drawn, frame.plane.unwrap().origin, frame.data.len()), (&None, [10.0, 20.0, 5.0], 1));

    // A place that does not read is said, and the annotation stays listed. The next one in the set
    // that reads is taken.
    let broken = place.replace("'datum',(#13)", "'datum',(#99)");
    let read = drawings(&broken);
    let why = "drawing `Flatness.1` (#10): its place cannot be read: #99 is not in the file";
    assert_eq!((items(&read), read.not_read), (vec![10, 20], vec![why.into()]));
    let read = drawings(&broken.replace("(#99)", "(#99,#13)"));
    assert_eq!((read.drawings[0].plane.unwrap().origin, read.not_read.len()), ([10.0, 20.0, 5.0], 0));
}

/// A view shows what it names and what lies on the planes it names, each once.
#[test]
fn a_view_shows_what_it_names_and_what_lies_on_its_planes() {
    for named in ["(#93,#10,#20,#75)", "(#93,#10,#75)", "(#93,#75)", "(#93,#75,#75,#20)"] {
        let read = drawings(&DRAWN.replace("(#93,#10,#20,#75)", named));
        let views: Vec<_> = read.drawings.iter().map(|d| d.views.join(", ")).collect();
        assert_eq!((views, read.not_read.len()), (vec!["Front".to_string(); 2], 0), "{named}");
    }
    let read = drawings(&with("(#93,#10,#20,#75)", "(#93,#10)"));
    assert_eq!((read.drawings[0].views.len(), read.drawings[1].views.len()), (1, 0));
}

/// An annotation no callout holds (AP203, and AP242 files that list occurrences in the model) is
/// one drawing; one that no model, plane or link holds is part of a 2D drawing sheet.
#[test]
fn an_occurrence_without_a_callout_is_one_drawing_when_a_model_shows_it() {
    let loose = DRAWN
        .replace("#10=DRAUGHTING_CALLOUT('Flatness.1',(#11));\n", "")
        .replace("(#10,", "(#11,")
        .replace(",#10,", ",#11,")
        .replace("#90,#10)", "#90,#11)");
    let read = drawings(&loose);
    assert_eq!((items(&read), read.not_read.len()), (vec![11, 20], 0), "{read:?}");
    assert_eq!((read.drawings[0].views.as_slice(), read.drawings[0].faces.as_slice()), (&["Front".to_string()][..], &[50][..]));
    let sheet =
        "#1=ANNOTATION_CURVE_OCCURRENCE('',(),#2);\n#2=POLYLINE('',(#3,#4));\n#3=CARTESIAN_POINT('',(0.,0.));\n#4=CARTESIAN_POINT('',(1.,0.));\n";
    assert_eq!(drawings(sheet), Drawings::default());
}

/// The faces of a group, of a tolerance's target and of a datum's feature are the drawing's.
#[test]
fn faces_are_found_through_groups_tolerances_and_datums() {
    let faces = |entities: &str| drawings(entities).drawings.into_iter().map(|d| d.faces).collect::<Vec<_>>();
    let group = with(
        "#42=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#31,#91,#50);\n",
        "#42=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#35,#91,#50);\n#35=SHAPE_ASPECT('','',#34,.T.);\n#36=SHAPE_ASPECT_RELATIONSHIP('','',#31,#35);\n#37=SHAPE_ASPECT_RELATIONSHIP('','',#31,#32);\n",
    );
    assert_eq!(faces(&group), [vec![50, 51], vec![51]]);
    // One usage may name several faces.
    let set = with("#31,#91,#50)", "#31,#91,SET_REPRESENTATION_ITEM((#50,#51)))");
    assert_eq!(faces(&set), [vec![50, 51], vec![51]]);
    // The datum the frame draws is A, of feature #32; the feature's own drawing does not point back.
    let datum = with("DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#30,", "DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#38,")
        + "#38=DATUM('A','',#34,.F.,'A');\n#39=SHAPE_ASPECT_RELATIONSHIP('','',#32,#38);\n";
    let read = drawings(&datum);
    assert_eq!(read.drawings[0].data, [DrawingData { item: 38, kind: DataKind::Datum }]);
    assert_eq!(faces(&datum), [vec![51], vec![51]]);
    // A chain of groups that comes round to its start ends.
    let round = group.replace("#31,#32);\n", "#35,#31);\n");
    assert_eq!(faces(&round), [vec![50], vec![51]]);
}

/// Each of a wrong index, a loop, a set that is missing and nothing drawn leaves one drawing out
/// with one message, and the other comes in.
#[test]
fn a_broken_drawing_is_left_out_with_its_reason() {
    let deep: String = (0..=MAX_DEPTH).map(|i| format!("#{}=TESSELLATED_GEOMETRIC_SET('',(#{}));\n", 200 + i, 201 + i)).collect();
    for (from, to, why) in [
        ("(3,4))", "(3,9))", "#14: tessellated index refers to a missing vertex"),
        ("(3,4))", "(3))", "#14: tessellated line must have at least two indices"),
        ("(1,2,4,3)", "(0,2,4,3)", "#15: tessellated index refers to a missing vertex"),
        ("(#14,#15)", "(#12)", "#12 holds itself"),
        ("(#14,#15)", "(#99)", "#99 is not in the file"),
        ("(#14,#15)", "()", "it has no lines and no triangles"),
        ("(#14,#15)", "(#200)", "its sets are nested more than 32 deep"),
        ("Flatness.1',(#11)", "Flatness.1',(#98)", "#98 is not in the file"),
        ("REPOSITIONED_TESSELLATED_ITEM(#13)", "REPOSITIONED_TESSELLATED_ITEM($)", "#12 has no place"),
    ] {
        let read = drawings(&(with(from, to) + &deep));
        assert_eq!((items(&read), read.not_read), (vec![20], vec![format!("drawing `Flatness.1` (#10): {why}")]), "{from} -> {to}");
    }
}

/// What a view, a link or a plane names and the file does not hold is said once, and costs no
/// drawing.
#[test]
fn a_missing_view_link_or_plane_is_said_once() {
    let read = drawings(&with("#93=CAMERA_MODEL_D3('Front camera',#74,$);\n", ""));
    assert_eq!((items(&read), read.not_read), (vec![10, 20], vec!["view `Front` (#92): it has no camera: #93 is not in the file".into()]));
    let read = drawings(&with("(#93,#10,#20,#75)", "(#93,#10,#97,#20,#75)"));
    assert_eq!((items(&read), read.not_read), (vec![10, 20], vec!["view `Front` (#92): #97 is not in the file".into()]));
    let read = drawings(&with("#30,#90,#10)", "#30,#90,#97)"));
    assert_eq!((items(&read), read.not_read), (vec![10, 20], vec!["link #40: the annotation it names, #97, is not in the file".into()]));
    let read = drawings(&DRAWN.replace("#90=DRAUGHTING_MODEL('',(#10,#20,#75),#80);\n", ""));
    assert_eq!((items(&read), read.not_read), (vec![10, 20], vec!["draughting model #90 is not in the file: 2 of the file's links name it".into()]));
    let read = drawings(&(DRAWN.to_owned() + "#95=MODEL_GEOMETRIC_VIEW('Section A','',#93,#97);\n"));
    assert_eq!((items(&read), read.not_read), (vec![10, 20], vec!["view `Section A` (#95): its draughting model #97 is not in the file".into()]));
    let read = drawings(&with("ANNOTATION_PLANE('',(),#73,(#10,#20))", "ANNOTATION_PLANE('',(),#97,(#10))"));
    let why = "drawing `Flatness.1` (#10): its annotation plane #75 cannot be read: #97 is not in the file";
    assert_eq!((items(&read), read.not_read), (vec![10, 20], vec![why.into()]));
    let frame = &read.drawings[0];
    assert_eq!((frame.plane, frame.drawn.as_ref().unwrap().size), (None, None));
}

/// The caps on drawings, on work and on text each end with one message.
#[test]
fn every_limit_is_said_once() {
    let many: String = (0..=MAX_DRAWINGS).map(|i| format!("#{}=DRAUGHTING_CALLOUT('',(#21));\n", 1000 + i)).collect();
    let read = drawings(&(DRAWN.to_owned() + &many));
    assert_eq!(read.drawings.len(), MAX_DRAWINGS);
    assert_eq!(read.not_read, [format!("the file draws {} annotations: only the first {MAX_DRAWINGS} are read", MAX_DRAWINGS + 3)]);

    // 30 sets that each hold the next one 4 times: 4³⁰ items from 30 lines.
    let doubling: String = (0..30).map(|i| format!("#{0}=TESSELLATED_GEOMETRIC_SET('',(#{1},#{1},#{1},#{1}));\n", 200 + i, 201 + i)).collect();
    let read = drawings(&(with("(#14,#15)", "(#200)") + &doubling + "#230=TESSELLATED_GEOMETRIC_SET('',());\n"));
    let why = "drawing `Flatness.1` (#10): the file's drawings take too much work to read: this one and the 1 after it are left out";
    assert_eq!((items(&read), read.not_read), (vec![], vec![why.into()]));

    // Lists that name many entities in two places, on an aspect no drawing is linked to, and a set
    // that many placeholders share: the work counts before it is done.
    let list = |id: &str, n: usize| vec![id; n].join(",");
    for record in ["GEOMETRIC_ITEM_SPECIFIC_USAGE", "DRAUGHTING_MODEL_ITEM_ASSOCIATION"] {
        let wide = format!("#200={record}('','',({}),#90,({}));\n", list("#34", 10_000), list("#20", 10_000));
        let read = drawings(&(DRAWN.to_owned() + &wide));
        assert_eq!((items(&read), read.not_read), (vec![], vec![why.into()]), "{record}");
    }
    let shared: String = (0..1_000).map(|i| format!("#{}=ANNOTATION_PLACEHOLDER_OCCURRENCE('',(),#200,.ANNOTATION_TEXT.,1.);\n", 1000 + i)).collect();
    let shared = format!("{shared}#200=GEOMETRIC_SET('',({}));\n#201=ANNOTATION_PLANE('',(),#73,({}));\n", list("#83", 25_000), {
        (0..1_000).map(|i| format!("#{}", 1000 + i)).collect::<Vec<_>>().join(",")
    });
    let read = drawings(&(DRAWN.to_owned() + &shared + "#83=CARTESIAN_POINT('',(0.,0.,0.));\n"));
    let [why] = read.not_read.as_slice() else { panic!("{:?}", read.not_read) };
    assert!(why.contains("take too much work to read") && (2..200).contains(&read.drawings.len()), "{why}: {}", read.drawings.len());

    // Views that all list one plane, on which one callout has many occurrences.
    let held = (0..2_000).map(|i| format!("#{}", 1000 + i)).collect::<Vec<_>>().join(",");
    let occurrences: String = (0..2_000).map(|i| format!("#{}=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#22);\n", 1000 + i)).collect();
    let views: String = (0..2_000)
        .map(|i| format!("#{}=(CHARACTERIZED_REPRESENTATION()DRAUGHTING_MODEL()REPRESENTATION('V',(#93,#201),#80));\n", 4000 + i))
        .collect();
    let planes = format!("#200=DRAUGHTING_CALLOUT('Wide',({held}));\n#201=ANNOTATION_PLANE('',(),#73,({held}));\n");
    let read = drawings(&(DRAWN.to_owned() + &planes + &occurrences + &views));
    let why = "drawing `Flatness.1` (#10): the file's drawings take too much work to read: this one and the 2 after it are left out";
    assert_eq!((items(&read), read.not_read), (vec![], vec![why.into()]));

    let links: String = (0..MAX_LINES + 5).map(|i| format!("#{}=DRAUGHTING_MODEL_ITEM_ASSOCIATION('','',#30,#90,#99);\n", 1000 + i)).collect();
    let read = drawings(&(DRAWN.to_owned() + &links));
    assert_eq!((items(&read), read.not_read.len()), (vec![10, 20], MAX_LINES + 1));
    assert_eq!(read.not_read.last().unwrap(), "5 more lines like these are not listed");

    let read = drawings(&with("'Flatness.1',(#11)", &format!("'{}',(#11)", "ä".repeat(MAX_TEXT + 1))));
    assert_eq!(read.drawings[0].name, "ä".repeat(MAX_TEXT));
    assert_eq!(read.not_read, [format!("drawing #10: a name longer than {MAX_TEXT} characters is cut")]);
}

/// Points are capped over all drawings together: of three drawings of 400,000 the third would make
/// 1,200,000 and is left out, and the small ones after it still come in.
#[test]
fn points_are_capped_over_the_whole_file() {
    let points = vec!["(0.000000,0.000000,0.000000)"; 10_000].join(",");
    let line: Vec<String> = (1..=10_000).map(|i| i.to_string()).collect();
    let big = format!(
        "#300=COORDINATES_LIST('',10000,({points}));\n#301=TESSELLATED_CURVE_SET('',#300,(({})));\n#302=TESSELLATED_ANNOTATION_OCCURRENCE('',(),#303);\n\
         #303=TESSELLATED_GEOMETRIC_SET('',({}));\n",
        line.join(","),
        vec!["#301"; 40].join(",")
    );
    let calls: String = (1..4).map(|i| format!("#{i}=DRAUGHTING_CALLOUT('Big.{i}',(#302));\n")).collect();
    let read = drawings(&(DRAWN.to_owned() + &big + &calls));
    assert_eq!(items(&read), [1, 2, 10, 20]);
    assert_eq!(read.not_read, ["drawing `Big.3` (#3): the file's drawings have more than 1000000 points"]);
}

/// Every parameter of the file above dropped, emptied or pointed at another record: no panic, and
/// always one line for what is missing or a drawing.
#[test]
fn hostile_records_never_panic() {
    let read_all = |text: &str| -> Vec<Drawing> { drawings(text).drawings };
    let whole = DRAWN.to_owned() + PARTS;
    for (at, _) in whole.match_indices(['#', '(', '\'']) {
        for put in ["$", "#10", "#12", "()", "*", "1.E400"] {
            let rest = &whole[at + 1..];
            let end = rest.find([',', ')', '\'']).unwrap_or(0);
            let text = format!("{}{put}{}", &whole[..at], &rest[end..]);
            // The parser may refuse the whole file, which is no matter here.
            let file = format!("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n{text}ENDSEC;\nEND-ISO-10303-21;\n");
            if let Ok(ex) = p21::parse(&file) {
                let (list, lines) = read_lines(&ex);
                assert!(list.drawings.len() <= 3 && list.drawings.len() == lines.len());
            }
        }
    }
    assert_eq!(read_all("").len(), 0);
}

/// The public NIST PMI files (`solidcore/scripts/fetch-nist-pmi-corpus.sh`, not in the repository;
/// `SOLIDCORE_STEP_CORPUS` is their directory): how many annotations each kind of file has, draws,
/// and draws beside the data for them, as counted from the files' own records.
#[test]
#[ignore = "reads the NIST files in SOLIDCORE_STEP_CORPUS"]
fn the_nist_files_draw_as_many_annotations_as_their_records_say() {
    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for path in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            if path.is_dir() {
                files(&path, out);
            } else if path.extension().is_some_and(|e| e == "stp") {
                out.push(path);
            }
        }
    }
    let mut paths = Vec::new();
    files(std::path::Path::new(&std::env::var("SOLIDCORE_STEP_CORPUS").unwrap()), &mut paths);
    let (mut ap242, mut ap203, mut graphics_only) = ([0; 3], [0; 3], [0; 3]);
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let (read, lines) = read_lines(&p21::parse(&String::from_utf8_lossy(&std::fs::read(&path).unwrap())).unwrap());
        for (d, lines) in read.drawings.iter().zip(&lines) {
            let Some(drawn) = &d.drawn else { continue };
            assert!(!lines.lines.is_empty() || !lines.triangles.is_empty(), "{name} #{}", d.item);
            for (at, (min, max)) in drawn.min.iter().zip(&drawn.max).enumerate() {
                let inside = |p: &[f64; 3]| (min - 1e-9..=max + 1e-9).contains(&p[at]);
                assert!(lines.points.iter().all(inside), "{name} #{}", d.item);
            }
            // Every one of these files is of parts that no assembly places.
            assert!(d.part.is_some_and(|part| read.parts[part].is_root), "{name} #{}", d.item);
        }
        assert_eq!(read.not_read, Vec::<String>::new(), "{name}");
        let drawn = read.drawings.iter().filter(|d| d.drawn.is_some());
        let row = [read.drawings.len(), drawn.clone().count(), drawn.filter(|d| !d.data.is_empty()).count()];
        println!("{row:?} {name}, {} with faces", read.drawings.iter().filter(|d| !d.faces.is_empty()).count());
        if name.contains("ftc_08") && name.ends_with("-tg.stp") {
            graphics_only = row;
        }
        let sum = if name.contains("ap242") { &mut ap242 } else { &mut ap203 };
        sum.iter_mut().zip(row).for_each(|(sum, n)| *sum += n);
    }
    assert_eq!((ap242, ap203, graphics_only), ([900, 800, 681], [141, 141, 0], [60, 60, 0]));
}
