//! The geometric validation properties: reading them (targets, names, units) from small files
//! written here. Expected values follow from the numbers in the files.

use super::{Quantity, Stated, Target, read};
use crate::p21::{self, Exchange};

/// A file of one part (`PRODUCT_DEFINITION` #12, its shape #13) with two solids (#20 and #22)
/// and a surface model (#24), lengths in the unit #1 (`length_unit`), and `entities` after them.
fn part(length_unit: &str, entities: &str) -> Exchange {
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n\
         #1={length_unit};\n\
         #5=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('','3D') );\n\
         #10=PRODUCT('bracket','bracket','',());\n#11=PRODUCT_DEFINITION_FORMATION('','',#10);\n\
         #12=PRODUCT_DEFINITION('design','',#11,$);\n#13=PRODUCT_DEFINITION_SHAPE('','',#12);\n\
         #20=MANIFOLD_SOLID_BREP('',#21);\n#21=CLOSED_SHELL('',());\n\
         #22=MANIFOLD_SOLID_BREP('',#23);\n#23=CLOSED_SHELL('',());\n\
         #24=SHELL_BASED_SURFACE_MODEL('',(#25));\n#25=OPEN_SHELL('',());\n\
         #26=AXIS2_PLACEMENT_3D('',#27,$,$);\n#27=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #30=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#26,#20,#22,#24),#5);\n#31=SHAPE_DEFINITION_REPRESENTATION(#13,#30);\n\
         {entities}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    p21::parse(&text).unwrap()
}

const MM: &str = "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )";

/// A validation property on `#target` with `items` (entities #102 on, which `items` defines),
/// numbered from #100.
fn property(target: u64, items: &[u64], defined: &str) -> String {
    let list: Vec<String> = items.iter().map(|i| format!("#{i}")).collect();
    format!(
        "#100=PROPERTY_DEFINITION('geometric validation property','',#{target});\n\
         #101=REPRESENTATION('',({}),#5);\n{defined}\
         #199=PROPERTY_DEFINITION_REPRESENTATION(#100,#101);\n",
        list.join(",")
    )
}

/// Each figure a part's property states, read from its shape, scaled to millimetres: a volume
/// through a derived unit of the length unit cubed, a centre in the context's length unit.
#[test]
fn a_parts_figures_are_read_in_millimetres() {
    let defined = "#102=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE(2.5),#103);\n\
                   #103=DERIVED_UNIT((#104));\n#104=DERIVED_UNIT_ELEMENT(#1,3.);\n\
                   #105=CARTESIAN_POINT('centre point',(1.,2.,3.));\n\
                   #106=MEASURE_REPRESENTATION_ITEM('surface area measure',AREA_MEASURE(4.),#107);\n\
                   #107=( AREA_UNIT() DERIVED_UNIT((#108)) );\n#108=DERIVED_UNIT_ELEMENT(#1,2.);\n\
                   #109=MEASURE_REPRESENTATION_ITEM('wetted area measure',AREA_MEASURE(5.),#107);\n\
                   #110=MEASURE_REPRESENTATION_ITEM('independent surface area measure',AREA_MEASURE(6.),#107);\n\
                   #111=CARTESIAN_POINT('surface centre point',(4.,5.,6.));\n";
    let items = [102, 105, 106, 109, 110, 111];
    let mm = read(&part(MM, &property(13, &items, defined)));
    let quantities: Vec<Quantity> = mm.iter().map(|s| s.quantity).collect();
    assert_eq!(
        quantities,
        [
            Quantity::Volume(2.5),
            Quantity::Centre([1.0, 2.0, 3.0]),
            Quantity::Area(4.0),
            Quantity::WettedArea(5.0),
            Quantity::SheetArea(6.0),
            Quantity::SheetCentre([4.0, 5.0, 6.0])
        ]
    );
    assert!(mm.iter().all(|s| s.property == 100 && s.target == Target::Part(12)), "{mm:?}");
    // In inches: 25.4 mm, so 25.4³ mm³ an in³ and 25.4² mm² an in².
    let inch = "( CONVERSION_BASED_UNIT('INCH',#2) LENGTH_UNIT() NAMED_UNIT(*) );\n\
                #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#3);\n#3=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )";
    let inches: Vec<Quantity> = read(&part(inch, &property(13, &items, defined))).iter().map(|s| s.quantity).collect();
    let [Quantity::Volume(v), Quantity::Centre(c), Quantity::Area(a), ..] = inches[..] else { panic!("{inches:?}") };
    let near = |x: f64, y: f64| (x - y).abs() <= 1e-12 * y.abs();
    assert!(near(v, 2.5 * 25.4 * 25.4 * 25.4), "{v}");
    assert!(near(a, 4.0 * 25.4 * 25.4), "{a}");
    assert!(c.iter().zip([25.4, 50.8, 76.2]).all(|(x, y)| near(*x, y)), "{c:?}");
}

/// Names are matched without regard to case or surrounding spaces; a complex measure item keeps
/// its name and value in its own records. An item of another name, a measure in a unit that is
/// not a length to the right power, and a property of another name are not read.
#[test]
fn only_validation_figures_in_length_units_are_read() {
    let defined = "#102=( MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(VOLUME_MEASURE(7.),#103) REPRESENTATION_ITEM(' Volume Measure ') );\n\
                   #103=DERIVED_UNIT((#104));\n#104=DERIVED_UNIT_ELEMENT(#1,3.);\n\
                   #105=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE(8.),#106);\n\
                   #106=DERIVED_UNIT((#107));\n#107=DERIVED_UNIT_ELEMENT(#1,2.);\n\
                   #108=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE(9.),#109);\n\
                   #109=DERIVED_UNIT((#110,#111));\n#110=DERIVED_UNIT_ELEMENT(#1,2.);\n#111=DERIVED_UNIT_ELEMENT(#112,1.);\n\
                   #112=( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) );\n\
                   #113=CARTESIAN_POINT('origin',(1.,2.,3.));\n\
                   #114=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE(10.),$);\n";
    let stated = read(&part(MM, &property(13, &[102, 105, 108, 113, 114], defined)));
    assert_eq!(stated, [Stated { property: 100, target: Target::Part(12), quantity: Quantity::Volume(7.0) }]);
    let other = property(13, &[102], defined).replace("'geometric validation property'", "'mass property'");
    assert_eq!(read(&part(MM, &other)), Vec::<Stated>::new());
}

/// A property on a shape aspect is about the solids the aspect identifies, by an item usage or by
/// a shape representation of a property of the aspect (placements left out); an aspect that
/// identifies anything but solids and surface models, and a property on an occurrence's shape,
/// are not read.
#[test]
fn a_shape_aspects_property_is_about_its_solids() {
    let volume = "#102=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE(1.),#103);\n\
                  #103=DERIVED_UNIT((#104));\n#104=DERIVED_UNIT_ELEMENT(#1,3.);\n";
    let usage = format!("{volume}#150=SHAPE_ASPECT('','',#13,.F.);\n#151=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#150,#30,(#22,#20));\n");
    let stated = read(&part(MM, &property(150, &[102], &usage)));
    assert_eq!(stated.iter().map(|s| &s.target).collect::<Vec<_>>(), [&Target::Solids(vec![20, 22])]);
    let by_shape = format!(
        "{volume}#150=SHAPE_ASPECT('','',#13,.F.);\n#152=PROPERTY_DEFINITION('','',#150);\n\
         #153=SHAPE_REPRESENTATION('',(#26,#24),#5);\n#154=SHAPE_DEFINITION_REPRESENTATION(#152,#153);\n"
    );
    let stated = read(&part(MM, &property(150, &[102], &by_shape)));
    assert_eq!(stated.iter().map(|s| &s.target).collect::<Vec<_>>(), [&Target::Solids(vec![24])]);
    let a_shell = format!("{volume}#150=SHAPE_ASPECT('','',#13,.F.);\n#151=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#150,#30,#21);\n");
    assert_eq!(read(&part(MM, &property(150, &[102], &a_shell))), Vec::<Stated>::new());
    let occurrence = format!("{volume}#160=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#12,#12,$);\n#161=PRODUCT_DEFINITION_SHAPE('','',#160);\n");
    assert_eq!(read(&part(MM, &property(161, &[102], &occurrence))), Vec::<Stated>::new());
}
