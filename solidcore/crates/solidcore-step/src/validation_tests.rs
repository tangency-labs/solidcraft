//! The geometric validation properties: reading them (targets, names, units) from small files
//! written here, and checking figures against bodies measured as given. Expected values follow
//! from the numbers in the files and the bodies.

use super::{Measured, Part, Quantity, Solid, Stated, Target, check, read};
use crate::p21::{self, Exchange};
use solidcore::math::det;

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

const IDENTITY: [[f64; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// A unit cube's figures where it is built: 1 mm³, 6 mm², one shell, centre `at`.
fn cube(at: [f64; 3]) -> Measured {
    Measured { volume: 1.0, area: 6.0, shells: 1, centroid: at, closed: true }
}

fn stated(target: Target, quantity: Quantity) -> Stated {
    Stated { property: 100, target, quantity }
}

/// The bracket (#12) at the identity, with `solids`.
fn bracket(solids: Vec<Solid>) -> Part {
    Part { definition: 12, name: "bracket".into(), assembly: false, world: IDENTITY, solids }
}

/// A part's volume and area are its bodies' totals, its centre their volume-weighted centre;
/// within a thousandth they match, and past it the warning names the part with both figures.
#[test]
fn a_parts_bodies_are_totalled_and_compared() {
    let ex = part(MM, "");
    let parts = [bracket(vec![Solid { item: 20, body: Some(0) }, Solid { item: 22, body: Some(1) }])];
    let bodies = [cube([0.5, 0.5, 0.5]), Measured { volume: 3.0, ..cube([2.5, 0.5, 0.5]) }];
    let whole = Target::Part(12);
    // 1 + 3 mm³, 6 + 6 mm², centre (0.5 + 3 × 2.5) / 4 = 2 along x.
    let right = [
        stated(whole.clone(), Quantity::Volume(4.0)),
        stated(whole.clone(), Quantity::Area(12.0)),
        stated(whole.clone(), Quantity::Centre([2.0, 0.5, 0.5])),
    ];
    let mut measured = Vec::new();
    let warnings = check(&ex, &right, &parts, &mut |k| {
        measured.push(k);
        bodies.get(k).copied()
    });
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(measured, [0, 1], "each body measured once");
    let run = |s: &[Stated]| check(&ex, s, &parts, &mut |k| bodies.get(k).copied());
    // The part's size is the side of a cube of 4 mm³.
    let close =
        [stated(whole.clone(), Quantity::Volume(4.0 * 1.0009)), stated(whole.clone(), Quantity::Centre([2.0 + 0.9e-3 * det::cbrt(4.0), 0.5, 0.5]))];
    assert_eq!(run(&close), Vec::<String>::new(), "within a thousandth");
    let off = [stated(whole.clone(), Quantity::Volume(5.0)), stated(whole.clone(), Quantity::Centre([2.0, 3.5, 0.5]))];
    assert_eq!(
        run(&off),
        [
            "part 'bracket': the file states its volume as 5.000000 mm³; it imported as 4.000000 mm³ (20.000% off)",
            "part 'bracket': the file states its centre at (2.0000, 3.5000, 0.5000) mm; it imported at (2.0000, 0.5000, 0.5000) mm, 3.0000 mm away"
        ]
    );
}

/// A part placed turned and moved has its centre stated in its own coordinates, and is checked
/// there; a figure on an assembly is not compared.
#[test]
fn a_centre_is_compared_in_the_parts_coordinates() {
    let ex = part(MM, "");
    // Turned a quarter about z (x → y) and moved by (10, 20, 30): its centre (1, 0, 0) is built at (10, 21, 30).
    let world = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [10.0, 20.0, 30.0, 1.0]];
    let placed = Part { world, ..bracket(vec![Solid { item: 20, body: Some(0) }]) };
    let mut built = |_: usize| Some(cube([10.0, 21.0, 30.0]));
    let own = [stated(Target::Part(12), Quantity::Centre([1.0, 0.0, 0.0]))];
    assert_eq!(check(&ex, &own, std::slice::from_ref(&placed), &mut built), Vec::<String>::new());
    let world_centre = [stated(Target::Part(12), Quantity::Centre([10.0, 21.0, 30.0]))];
    assert_eq!(check(&ex, &world_centre, std::slice::from_ref(&placed), &mut built).len(), 1);
    let assembly = Part { assembly: true, ..placed };
    assert_eq!(check(&ex, &world_centre, &[assembly], &mut built), Vec::<String>::new());
}

/// A figure is not checked, and says so, when a solid it covers did not come in, could not be
/// measured, or came in open; a shape aspect's figure covers only its solids.
#[test]
fn a_figure_over_solids_that_did_not_come_in_whole_is_said_not_checked() {
    let ex = part(MM, "");
    let volume = |target: Target| [stated(target, Quantity::Volume(1.0))];
    let one = |body: Option<usize>| [bracket(vec![Solid { item: 20, body: Some(0) }, Solid { item: 22, body }])];
    let not_imported = check(&ex, &volume(Target::Part(12)), &one(None), &mut |_| Some(cube([0.0; 3])));
    assert_eq!(not_imported, ["part 'bracket': its volume the file states was not checked: some of its bodies were not imported"]);
    let unmeasured = check(&ex, &volume(Target::Part(12)), &one(Some(1)), &mut |k| (k == 0).then(|| cube([0.0; 3])));
    assert_eq!(unmeasured, not_imported);
    let open = check(&ex, &volume(Target::Part(12)), &one(Some(1)), &mut |k| Some(Measured { closed: k == 0, ..cube([0.0; 3]) }));
    assert_eq!(open, ["part 'bracket': its volume the file states was not checked: some of its solids came in as open surfaces"]);
    // The aspect covers #20 alone: #22 missing does not matter to it.
    assert_eq!(check(&ex, &volume(Target::Solids(vec![20])), &one(None), &mut |_| Some(cube([0.0; 3]))), Vec::<String>::new());
}

/// A surface model's figures are its sheets': a sheet area and centre are compared with the
/// surface models, the solids' figures with the solids; an outer area is compared only for
/// bodies of one shell, and a part without a name is "a part".
#[test]
fn sheets_and_outer_shells_are_compared_with_their_own_figures() {
    let ex = part(MM, "");
    let parts = [Part { name: " ".into(), ..bracket(vec![Solid { item: 20, body: Some(0) }, Solid { item: 24, body: Some(1) }]) }];
    let sheet = Measured { volume: 0.0, area: 2.0, shells: 1, centroid: [0.0, 0.0, 9.0], closed: false };
    let bodies = [Measured { shells: 2, ..cube([0.5, 0.5, 0.5]) }, sheet];
    let mut measure = |k: usize| bodies.get(k).copied();
    let whole = Target::Part(12);
    let right = [
        stated(whole.clone(), Quantity::SheetArea(2.0)),
        stated(whole.clone(), Quantity::SheetCentre([0.0, 0.0, 9.0])),
        stated(whole.clone(), Quantity::Area(6.0)),
        stated(whole.clone(), Quantity::WettedArea(99.0)),
    ];
    assert_eq!(check(&ex, &right, &parts, &mut measure), Vec::<String>::new());
    let off = [stated(whole.clone(), Quantity::SheetArea(3.0))];
    assert_eq!(
        check(&ex, &off, &parts, &mut measure),
        ["a part: the file states its sheet area as 3.000000 mm²; it imported as 2.000000 mm² (33.333% off)"]
    );
}
