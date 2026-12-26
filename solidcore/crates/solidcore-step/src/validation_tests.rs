//! The validation properties: reading them (parts, names, units) from small files written here,
//! and checking figures against bodies measured as given. Expected values follow from the numbers
//! in the files and the bodies.

use std::collections::BTreeMap;

use super::{
    Compared, Kind, LIMITS, Limits, Measured, Outcome, Part, PartItem, Quantity, Reason, Row, Stated, Subject, check, covered, read, read_within,
};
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

/// A validation property on `#target` with `items` (entities #102 on, which `defined` defines),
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
/// through a derived unit of the length unit cubed, a centre in the context's length unit. An
/// item listed twice is read once.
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
    let items = [102, 105, 106, 109, 110, 111, 102];
    let mm = read(&part(MM, &property(13, &items, defined))).stated;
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
    assert!(mm.iter().all(|s| s.property == 100 && s.definition == 12), "{mm:?}");
    // In inches: 25.4 mm, so 25.4³ mm³ an in³ and 25.4² mm² an in².
    let inch = "( CONVERSION_BASED_UNIT('INCH',#2) LENGTH_UNIT() NAMED_UNIT(*) );\n\
                #2=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#3);\n#3=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )";
    let inches: Vec<Quantity> = read(&part(inch, &property(13, &items, defined))).stated.iter().map(|s| s.quantity).collect();
    let [Quantity::Volume(v), Quantity::Centre(c), Quantity::Area(a), ..] = inches[..] else { panic!("{inches:?}") };
    let near = |x: f64, y: f64| (x - y).abs() <= 1e-12 * y.abs();
    assert!(near(v, 2.5 * 25.4 * 25.4 * 25.4), "{v}");
    assert!(near(a, 4.0 * 25.4 * 25.4), "{a}");
    assert!(c.iter().zip([25.4, 50.8, 76.2]).all(|(x, y)| near(*x, y)), "{c:?}");
}

/// A row for a value that was not checked.
fn unchecked(subject: Subject, kind: Kind, reason: Reason, count: usize) -> Row {
    Row { subject, kind, stated: None, outcome: Outcome::NotChecked(reason), count }
}

/// Names are matched without regard to case or surrounding spaces; a complex measure item keeps
/// its name and value in its own records. An item of another name and a measure in a unit that is
/// not a length to the right power, or has none, are no figures: each is a value that was not
/// checked, with why. A property that is no validation property states none.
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
    let values = read(&part(MM, &property(13, &[102, 105, 108, 113, 114], defined)));
    assert_eq!(values.stated, [Stated { property: 100, definition: 12, quantity: Quantity::Volume(7.0) }]);
    // #105 (mm²), #108 (mm² times radians) and #114 (no unit), and the point named 'origin'.
    let part_12 = Subject::Product(12);
    assert_eq!(
        values.unchecked,
        [unchecked(part_12, Kind::Volume, Reason::Unit, 3), unchecked(part_12, Kind::Other("origin".into()), Reason::Kind, 1)]
    );
    let other = property(13, &[102], defined).replace("'geometric validation property'", "'mass property'");
    assert!(read(&part(MM, &other)).is_empty());
}

/// Every way a figure can be unreadable gives a row that says so, never nothing: a unit that is
/// missing, dangling, of unknown size or prefix; a value that is missing, of another measure or not
/// a number; an item, a representation or a part the file does not hold; a centre whose context
/// names no length unit.
#[test]
fn a_value_that_cannot_be_read_is_a_row_with_the_reason() {
    let units = "#103=DERIVED_UNIT((#104));\n#104=DERIVED_UNIT_ELEMENT(#1,3.);\n";
    let rows = |target: u64, item: &str| {
        let values = read(&part(MM, &property(target, &[102], &format!("#102={item};\n{units}"))));
        assert_eq!(values.stated, [], "{item}");
        values.unchecked
    };
    let volume = |value: &str, unit: &str| format!("MEASURE_REPRESENTATION_ITEM('volume measure',{value},{unit})");
    let part_12 = Subject::Product(12);
    for unit in ["$", "#999", "#12", "#1"] {
        assert_eq!(rows(13, &volume("VOLUME_MEASURE(6000.)", unit)), [unchecked(part_12, Kind::Volume, Reason::Unit, 1)], "{unit}");
    }
    for value in ["$", "6000.", "AREA_MEASURE(6000.)", "VOLUME_MEASURE('6000')", "VOLUME_MEASURE($)", "VOLUME_MEASURE()", "VOLUME_MEASURE(1.E999)"] {
        assert_eq!(rows(13, &volume(value, "#103")), [unchecked(part_12, Kind::Volume, Reason::Value, 1)], "{value}");
    }
    for point in ["CARTESIAN_POINT('centre point',(1.,2.))", "CARTESIAN_POINT('centre point',(1.,2.,$))", "DIRECTION('centre point',(1.,2.,3.))"] {
        assert_eq!(rows(13, point), [unchecked(part_12, Kind::Centre, Reason::Value, 1)], "{point}");
    }
    // The volume reads; what it is the volume of is missing, or is no part.
    for target in [999, 30] {
        let unknown = Row { stated: Some(Quantity::Volume(5.0)), ..unchecked(Subject::Unknown, Kind::Volume, Reason::NoPart, 1) };
        assert_eq!(rows(target, &volume("VOLUME_MEASURE(5.)", "#103")), [unknown], "#{target}");
    }
    // No item, no representation, no link to one: the property has no value.
    let bare = "#100=PROPERTY_DEFINITION('geometric validation property','',#13);\n";
    let empty = unchecked(part_12, Kind::Other("geometric validation property".into()), Reason::Value, 1);
    for link in [
        "",
        "#199=PROPERTY_DEFINITION_REPRESENTATION(#100,#101);\n",
        "#101=REPRESENTATION('',(),#5);\n#199=PROPERTY_DEFINITION_REPRESENTATION(#100,#101);\n",
    ] {
        assert_eq!(read(&part(MM, &format!("{bare}{link}"))).unchecked, std::slice::from_ref(&empty), "{link}");
    }
    let missing = read(&part(MM, &property(13, &[999], "")));
    assert_eq!(missing.unchecked, [unchecked(part_12, Kind::Other(String::new()), Reason::Value, 1)]);
    // An entry of the list that is no item is a value that was not read, with items beside it or
    // alone. One that is left out is none.
    let volume_5 = format!("#102={};\n{units}", volume("VOLUME_MEASURE(5.)", "#103"));
    let listing = |family: &str, items: &str| {
        let property = property(13, &[102], &volume_5).replace("(#102)", &format!("({items})")).replace("'geometric", &format!("'{family}"));
        let values = read(&part(MM, &property));
        (values.stated.len(), values.unchecked)
    };
    let entries = |count: usize| vec![unchecked(part_12, Kind::Other(String::new()), Reason::Value, count)];
    assert_eq!(listing("geometric", "7.,#102,'volume',(#102),$,*"), (1, entries(3)));
    assert_eq!(listing("geometric", "7."), (0, entries(1)));
    assert_eq!(listing("geometric", "#102,$,*"), (1, Vec::new()));
    let pmi = |count: usize| vec![unchecked(Subject::Unknown, Kind::Other("pmi validation property".into()), Reason::Kind, count)];
    assert_eq!(listing("pmi", "7.,#102"), (0, pmi(2)));
    // Units whose size the file does not state: geometry in them still reads, a figure does not.
    for length in ["( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILI.,.METRE.) )", "( CONTEXT_DEPENDENT_UNIT('u') LENGTH_UNIT() NAMED_UNIT(*) )"] {
        let both = format!("#102={};\n{units}#105=CARTESIAN_POINT('centre point',(1.,2.,3.));\n", volume("VOLUME_MEASURE(5.)", "#103"));
        let values = read(&part(length, &property(13, &[102, 105], &both)));
        assert_eq!(values.stated, [], "{length}");
        assert_eq!(values.unchecked, [Kind::Volume, Kind::Centre].map(|kind| unchecked(part_12, kind, Reason::Unit, 1)), "{length}");
    }
}

/// Kinds that are not compared are counted by their names, one row for each: an assembly's number
/// of children and its notional centre, a part's bounding box, and the values of every other
/// validation property. A long name is cut, and a control character is left out.
#[test]
fn values_of_other_kinds_are_counted_as_not_checked() {
    let corners = "#102=CARTESIAN_POINT('bounding box corner point',(0.,0.,0.));\n#103=CARTESIAN_POINT('bounding box corner point',(1.,1.,1.));\n";
    let part_12 = Subject::Product(12);
    let values = read(&part(MM, &property(13, &[102, 103], corners)));
    assert_eq!(values.unchecked, [unchecked(part_12, Kind::Other("bounding box corner point".into()), Reason::Kind, 2)]);
    assert_eq!(values.products.iter().copied().collect::<Vec<_>>(), [12]);
    let children = "#102=VALUE_REPRESENTATION_ITEM('number of children',COUNT_MEASURE(2.));\n#103=CARTESIAN_POINT('centre point',(1.,1.,1.));\n";
    let assembly = property(13, &[102, 103], children).replace("'geometric", "'Assembly");
    let expected = [Kind::Children, Kind::NotionalCentre].map(|kind| unchecked(part_12, kind, Reason::Kind, 1));
    assert_eq!(read(&part(MM, &assembly)).unchecked, expected);
    let pmi = property(13, &[102, 103], children).replace("'geometric", "'pmi");
    let pmi_row = unchecked(Subject::Unknown, Kind::Other("pmi validation property".into()), Reason::Kind, 2);
    let pmi = read(&part(MM, &pmi));
    assert_eq!((pmi.unchecked, pmi.products.len()), (vec![pmi_row], 0), "nothing is stated for the part itself");
    let long = format!("#102=CARTESIAN_POINT('{}',(0.,0.,0.));\n", "é".repeat(500));
    assert_eq!(read(&part(MM, &property(13, &[102], &long))).unchecked, [unchecked(part_12, Kind::Other("é".repeat(60)), Reason::Kind, 1)]);
}

/// A file can list one representation's items under any number of properties. The figures kept one
/// by one have a limit, and those past it are counted as not checked, not dropped.
#[test]
fn figures_past_the_limit_are_counted_not_dropped() {
    let points: String = (0..1000).map(|k| format!("#{}=CARTESIAN_POINT('centre point',(1.,2.,3.));\n", 1000 + k)).collect();
    let items: Vec<String> = (0..1000).map(|k| format!("#{}", 1000 + k)).collect();
    let properties: String = (0..60)
        .map(|k| {
            let (definition, shape, property, link) = (5000 + k, 6000 + k, 7000 + k, 8000 + k);
            format!(
                "#{definition}=PRODUCT_DEFINITION('design','',#11,$);\n#{shape}=PRODUCT_DEFINITION_SHAPE('','',#{definition});\n\
                 #{property}=PROPERTY_DEFINITION('geometric validation property','',#{shape});\n\
                 #{link}=PROPERTY_DEFINITION_REPRESENTATION(#{property},#900);\n"
            )
        })
        .collect();
    let values = read(&part(MM, &format!("{points}{properties}#900=REPRESENTATION('',({}),#5);\n", items.join(","))));
    // 60 parts with 1000 centres each.
    assert_eq!(values.stated.len(), LIMITS.rows);
    assert_eq!(values.unchecked, [unchecked(Subject::Unknown, Kind::Other(String::new()), Reason::TooMany, 60_000 - LIMITS.rows)]);
    assert_eq!(values.products.len(), 60, "the parts past the limit count as having values");
}

/// One point can be a part's centre and the notional centre of the assembly it is: both are read,
/// whichever property comes first in the file.
#[test]
fn a_point_shared_by_a_geometric_and_an_assembly_property_is_a_value_of_each() {
    let both = |geometric: u64, assembly: u64| {
        let property = |id: u64, family: &str| {
            format!(
                "#{id}=PROPERTY_DEFINITION('{family} validation property','',#13);\n#{}=PROPERTY_DEFINITION_REPRESENTATION(#{id},#101);\n",
                id + 1
            )
        };
        let shared = "#101=REPRESENTATION('',(#102),#5);\n#102=CARTESIAN_POINT('centre point',(1.,2.,3.));\n";
        read(&part(MM, &format!("{shared}{}{}", property(geometric, "geometric"), property(assembly, "assembly"))))
    };
    for (geometric, assembly) in [(200, 300), (300, 200)] {
        let values = both(geometric, assembly);
        let centre = Stated { property: geometric, definition: 12, quantity: Quantity::Centre([1.0, 2.0, 3.0]) };
        assert_eq!(values.stated, [centre], "the geometric property is #{geometric}");
        assert_eq!(values.unchecked, [unchecked(Subject::Product(12), Kind::NotionalCentre, Reason::Kind, 1)]);
    }
}

/// `count` links from geometric validation properties of the part (#1000 on) to representation
/// #900.
fn linked(count: u64) -> String {
    let link = |k: u64| {
        let (property, link) = (1000 + 2 * k, 1001 + 2 * k);
        format!(
            "#{property}=PROPERTY_DEFINITION('geometric validation property','',#13);\n#{link}=PROPERTY_DEFINITION_REPRESENTATION(#{property},#900);\n"
        )
    };
    (0..count).map(link).collect()
}

/// A value that was read is none of those past the limit, however often the part's properties list
/// it again: only the values that were not read are counted there.
#[test]
fn a_value_listed_again_past_the_limit_is_not_counted_again() {
    let points: String = (0..4).map(|k| format!("#{}=CARTESIAN_POINT('centre point',({k}.,2.,3.));\n", 800 + k)).collect();
    let limits = Limits { values: 3, rows: 10 };
    let values = |second: &str, links: u64| {
        let lists = format!("#900=REPRESENTATION('',(#800,#801,#802),#5);\n#901=REPRESENTATION('',({second}),#5);\n");
        let again = "#950=PROPERTY_DEFINITION('geometric validation property','',#13);\n#99999=PROPERTY_DEFINITION_REPRESENTATION(#950,#901);\n";
        read_within(&part(MM, &format!("{points}{lists}{}{again}", linked(links))), limits)
    };
    let past = |count| vec![unchecked(Subject::Unknown, Kind::Other(String::new()), Reason::TooMany, count)];
    // The same list a hundred times, then its values in a list of their own.
    let repeated = values("#802,#801,#800", 100);
    assert_eq!((repeated.stated.len(), repeated.unchecked), (3, vec![]));
    let one_more = values("#802,#803,#801", 100);
    assert_eq!((one_more.stated.len(), one_more.unchecked), (3, past(1)));
    // As many values again are looked at as are read (three of each here); what follows is counted
    // without a look, so that the work has an end.
    let endless = values("#800,#800,#800,#800,#800", 1);
    assert_eq!((endless.stated.len(), endless.unchecked), (3, past(2)));
}

/// Values without a figure have a row for each of their names, up to the limit: those of further
/// names are counted together.
#[test]
fn rows_of_other_kinds_past_the_limit_are_counted_together() {
    let named: String = (0..5).map(|k| format!("#{}=CARTESIAN_POINT('name {}',(1.,2.,3.));\n", 800 + k, k % 4)).collect();
    let list = "#900=REPRESENTATION('',(#800,#801,#802,#803,#804),#5);\n";
    let values = read_within(&part(MM, &format!("{named}{list}{}", linked(1))), Limits { values: 100, rows: 2 });
    let row = |k: usize, count| unchecked(Subject::Product(12), Kind::Other(format!("name {k}")), Reason::Kind, count);
    // #804 is a second `name 0`, which has a row.
    let past = unchecked(Subject::Unknown, Kind::Other(String::new()), Reason::TooMany, 2);
    assert_eq!(values.unchecked, [row(0, 2), row(1, 1), past]);
}

/// A property of a drawn annotation, an attribute or a mesh without a value that can be read states
/// nothing for the part either: the part still counts as one without values.
#[test]
fn an_unanswered_property_of_an_annotation_is_not_the_parts() {
    let unanswered = |family: &str| read(&part(MM, &format!("#100=PROPERTY_DEFINITION('{family} validation property','',#13);\n")));
    let row = |subject, family: &str| [unchecked(subject, Kind::Other(format!("{family} validation property")), Reason::Value, 1)];
    let pmi = unanswered("pmi");
    assert_eq!((&pmi.unchecked[..], pmi.products.len()), (&row(Subject::Unknown, "pmi")[..], 0));
    let geometric = unanswered("geometric");
    assert_eq!((&geometric.unchecked[..], geometric.products.len()), (&row(Subject::Product(12), "geometric")[..], 1));
}

/// A representation is looked through once, also when it lists no item: thirty thousand properties
/// that share a list of thirty thousand empty entries are read at once, not after 900 million looks.
#[test]
fn a_representation_without_items_is_looked_through_once() {
    let empty = format!("#900=REPRESENTATION('',({}$),#5);\n", "$,".repeat(29_999));
    let values = read(&part(MM, &format!("{empty}{}", linked(30_000))));
    assert_eq!(values.unchecked, [unchecked(Subject::Product(12), Kind::Other("geometric validation property".into()), Reason::Value, 30_000)]);
}

/// Only a part's own shape carries figures that are compared: a figure on a shape aspect (some of
/// the part's solids) or on an occurrence's shape is a row that was not checked, with its value.
#[test]
fn a_property_of_an_aspect_or_an_occurrence_is_not_compared() {
    let volume = "#102=MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE(1.),#103);\n\
                  #103=DERIVED_UNIT((#104));\n#104=DERIVED_UNIT_ELEMENT(#1,3.);\n";
    assert_eq!(read(&part(MM, &property(13, &[102], volume))).stated.len(), 1);
    let one = |subject| Row { stated: Some(Quantity::Volume(1.0)), ..unchecked(subject, Kind::Volume, Reason::Subject, 1) };
    let aspect = format!("{volume}#150=SHAPE_ASPECT('','',#13,.F.);\n#151=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#150,#30,(#22,#20));\n");
    let of_aspect = read(&part(MM, &property(150, &[102], &aspect)));
    assert_eq!((of_aspect.stated, of_aspect.unchecked), (vec![], vec![one(Subject::Geometry(12))]));
    let occurrence = format!("{volume}#160=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#12,#12,$);\n#161=PRODUCT_DEFINITION_SHAPE('','',#160);\n");
    let of_occurrence = read(&part(MM, &property(161, &[102], &occurrence)));
    assert_eq!((of_occurrence.stated, of_occurrence.unchecked), (vec![], vec![one(Subject::Placement(160))]));
}

/// A unit cube's figures in its part's coordinates: 1 mm³, 6 mm², one shell, centre `at`.
fn cube(at: [f64; 3]) -> Measured {
    Measured { volume: 1.0, area: 6.0, shells: 1, centroid: at, closed: true }
}

fn stated(definition: u64, quantity: Quantity) -> Stated {
    Stated { property: 100, definition, quantity }
}

/// The bracket (#12) with `items`, each `(item, body)`.
fn bracket(items: &[(u64, Option<usize>)]) -> Part {
    Part { definition: 12, assembly: false, items: items.iter().map(|&(item, body)| PartItem { item, body }).collect() }
}

/// What came of each figure in `stated`.
fn outcomes(ex: &Exchange, stated: &[Stated], parts: &[Part], measured: &BTreeMap<usize, Measured>) -> Vec<Outcome> {
    let rows = check(ex, stated, parts, measured);
    assert!(rows.iter().zip(stated).all(|(r, s)| r.stated == Some(s.quantity) && r.subject == Subject::Product(s.definition) && r.count == 1));
    assert_eq!(rows.len(), stated.len(), "one row for each figure");
    rows.into_iter().map(|r| r.outcome).collect()
}

/// Whether every figure in `stated` matches.
fn all_match(ex: &Exchange, stated: &[Stated], parts: &[Part], measured: &BTreeMap<usize, Measured>) -> bool {
    outcomes(ex, stated, parts, measured).iter().all(|o| matches!(o, Outcome::Matches(_)))
}

fn measured(bodies: &[Measured]) -> BTreeMap<usize, Measured> {
    bodies.iter().copied().enumerate().collect()
}

/// A part's volume and area are its solids' totals, its centre their volume-weighted centre;
/// within a thousandth they match, and past it the row has both figures and how far they are apart.
#[test]
fn a_parts_solids_are_totalled_and_compared() {
    let ex = part(MM, "");
    let parts = [bracket(&[(20, Some(0)), (22, Some(1))])];
    let bodies = measured(&[cube([0.5, 0.5, 0.5]), Measured { volume: 3.0, ..cube([2.5, 0.5, 0.5]) }]);
    // 1 + 3 mm³, 6 + 6 mm², centre (0.5 + 3 × 2.5) / 4 = 2 along x.
    let right = [stated(12, Quantity::Volume(4.0)), stated(12, Quantity::Area(12.0)), stated(12, Quantity::Centre([2.0, 0.5, 0.5]))];
    assert!(all_match(&ex, &right, &parts, &bodies));
    // The part's size is the side of a cube of 4 mm³.
    let close = [stated(12, Quantity::Volume(4.0 * 1.0009)), stated(12, Quantity::Centre([2.0 + 0.9e-3 * det::cbrt(4.0), 0.5, 0.5]))];
    assert!(all_match(&ex, &close, &parts, &bodies), "within a thousandth");
    let off = [stated(12, Quantity::Volume(5.0)), stated(12, Quantity::Centre([2.0, 3.5, 0.5])), stated(12, Quantity::Area(0.0))];
    // 5 - 4 = 1 mm³ off a limit of 5/1000; 3.5 - 0.5 = 3 mm off a thousandth of the size; 12 mm² off
    // a limit of nothing.
    let limit = 1e-3 * det::cbrt(4.0);
    assert_eq!(
        outcomes(&ex, &off, &parts, &bodies),
        [
            Outcome::Differs(Compared { measured: Quantity::Volume(4.0), deviation: 1.0, limit: 1e-3 * 5.0 }),
            Outcome::Differs(Compared { measured: Quantity::Centre([2.0, 0.5, 0.5]), deviation: 3.0, limit }),
            Outcome::Differs(Compared { measured: Quantity::Area(12.0), deviation: 12.0, limit: 0.0 }),
        ]
    );
    // Figures no part has differ, by no more than a number can say.
    let absurd = [stated(12, Quantity::Volume(-4.0)), stated(12, Quantity::Volume(f64::MAX)), stated(12, Quantity::Centre([f64::MAX; 3]))];
    for outcome in outcomes(&ex, &absurd, &parts, &bodies) {
        assert!(matches!(outcome, Outcome::Differs(c) if c.deviation.is_finite() && c.limit.is_finite()), "{outcome:?}");
    }
}

/// The bodies to measure are those of the parts a figure is about, at their first place; an
/// assembly's figure is not compared, so its bodies are not measured, and neither is a figure of a
/// part that was not read at all.
#[test]
fn only_the_bodies_of_parts_with_figures_are_measured() {
    let ex = part(MM, "");
    let other = Part { definition: 40, ..bracket(&[(20, Some(5))]) };
    let parts = [other, bracket(&[(20, Some(0)), (22, Some(1))]), bracket(&[(20, Some(2)), (22, Some(3))])];
    let volume = [stated(12, Quantity::Volume(2.0))];
    assert_eq!(covered(&volume, &parts), [0, 1]);
    assert!(all_match(&ex, &volume, &parts, &measured(&[cube([0.0; 3]), cube([0.0; 3])])));
    let assembly = [Part { assembly: true, ..bracket(&[(20, Some(0))]) }];
    assert_eq!(covered(&volume, &assembly), Vec::<usize>::new());
    assert_eq!(outcomes(&ex, &volume, &assembly, &BTreeMap::new()), [Outcome::NotChecked(Reason::Subject)]);
    assert_eq!(outcomes(&ex, &volume, &[], &BTreeMap::new()), [Outcome::NotChecked(Reason::NotImported)]);
}

/// A figure is not checked, and says why, when a body item of its part did not come in, a body
/// could not be measured (or measured to a number that is not finite), or a solid came in open.
#[test]
fn a_figure_over_bodies_that_did_not_come_in_whole_is_said_not_checked() {
    let ex = part(MM, "");
    let volume = [stated(12, Quantity::Volume(2.0))];
    let not_checked = |parts: &[Part], bodies: &[Measured]| match outcomes(&ex, &volume, parts, &measured(bodies))[..] {
        [Outcome::NotChecked(reason)] => reason,
        ref other => panic!("{other:?}"),
    };
    assert_eq!(not_checked(&[bracket(&[(20, Some(0)), (22, None)])], &[cube([0.0; 3])]), Reason::NotImported);
    let parts = [bracket(&[(20, Some(0)), (22, Some(1))])];
    assert_eq!(not_checked(&parts, &[cube([0.0; 3])]), Reason::Unmeasured);
    assert_eq!(not_checked(&parts, &[cube([0.0; 3]), Measured { area: f64::NAN, ..cube([0.0; 3]) }]), Reason::Unmeasured);
    assert_eq!(not_checked(&parts, &[cube([0.0; 3]), Measured { closed: false, ..cube([0.0; 3]) }]), Reason::Open);
    // No solid at all: a surface model is none.
    assert_eq!(not_checked(&[bracket(&[])], &[]), Reason::NoBody);
    assert_eq!(not_checked(&[bracket(&[(24, Some(0))])], &[Measured { closed: false, ..cube([0.0; 3]) }]), Reason::NoBody);
    // A solid of no volume has no centre.
    let centre = [stated(12, Quantity::Centre([0.0; 3]))];
    let flat = measured(&[Measured { volume: 0.0, ..cube([0.0; 3]) }]);
    assert_eq!(outcomes(&ex, &centre, &[bracket(&[(20, Some(0))])], &flat), [Outcome::NotChecked(Reason::Unmeasured)]);
}

/// A mesh's figures are not those of the shape it approximates: a part with a mesh solid is not
/// checked, though the mesh measures what the file states, and one with a mesh shell is not checked
/// for its sheets' figures alone.
#[test]
fn a_part_with_a_mesh_body_is_not_checked() {
    let ex = part(MM, "#40=TESSELLATED_SOLID('',(),$);\n#41=TESSELLATED_SHELL('',(),$);\n");
    let figures = [stated(12, Quantity::Volume(2.0)), stated(12, Quantity::SheetArea(6.0))];
    let bodies = measured(&[cube([0.0; 3]), cube([0.0; 3]), Measured { closed: false, ..cube([0.0; 3]) }]);
    let solid = [bracket(&[(20, Some(0)), (40, Some(1)), (24, Some(2))])];
    assert!(matches!(outcomes(&ex, &figures, &solid, &bodies)[..], [Outcome::NotChecked(Reason::Mesh), Outcome::Matches(_)]));
    let shell = [bracket(&[(20, Some(0)), (22, Some(1)), (41, Some(2))])];
    assert!(matches!(outcomes(&ex, &figures, &shell, &bodies)[..], [Outcome::Matches(_), Outcome::NotChecked(Reason::Mesh)]));
}

/// A surface model's figures are its sheets': a sheet area and centre are compared with the
/// surface models (an open solid does not count among them), the solids' figures with the
/// solids; an outer area is compared only for bodies of one shell.
#[test]
fn sheets_and_outer_shells_are_compared_with_their_own_figures() {
    let ex = part(MM, "");
    let parts = [bracket(&[(20, Some(0)), (24, Some(1)), (25, Some(2))])];
    let sheet = Measured { volume: 0.0, area: 2.0, shells: 1, centroid: [0.0, 0.0, 9.0], closed: false };
    // #20 a solid of two shells, #24 a surface model, #25 a shell of it (as a reader splits one).
    let bodies = measured(&[Measured { shells: 2, ..cube([0.5, 0.5, 0.5]) }, sheet, Measured { centroid: [0.0, 0.0, 3.0], ..sheet }]);
    let right = [
        stated(12, Quantity::SheetArea(4.0)),
        stated(12, Quantity::SheetCentre([0.0, 0.0, 6.0])),
        stated(12, Quantity::Area(6.0)),
        stated(12, Quantity::WettedArea(99.0)),
    ];
    assert!(all_match(&ex, &right[..3], &parts, &bodies));
    assert_eq!(outcomes(&ex, &right[3..], &parts, &bodies), [Outcome::NotChecked(Reason::InnerShells)]);
    let one_shell = measured(&[cube([0.5, 0.5, 0.5]), sheet, sheet]);
    assert!(all_match(&ex, &[stated(12, Quantity::WettedArea(6.0))], &parts, &one_shell));
    // 2 + 2 mm² of sheets.
    let off = outcomes(&ex, &[stated(12, Quantity::SheetArea(3.0))], &parts, &bodies);
    assert_eq!(off, [Outcome::Differs(Compared { measured: Quantity::SheetArea(4.0), deviation: 1.0, limit: 1e-3 * 3.0 })]);
    // A solid that came in open is not a sheet: the sheets' figures stay theirs.
    let opened = measured(&[Measured { closed: false, area: 5.0, ..cube([0.5, 0.5, 0.5]) }, sheet, Measured { centroid: [0.0, 0.0, 3.0], ..sheet }]);
    assert!(all_match(&ex, &right[..2], &parts, &opened));
}
