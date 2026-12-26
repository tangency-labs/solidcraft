//! The physical materials a file states: reading them (targets, names, densities and their units)
//! from small files written here, in the form of the CAx-IF recommended practices for material
//! identification and density. Expected values follow from the numbers in the files.

use super::{Stated, Target, density_of, material_name, read};
use crate::p21::{self, Exchange};

/// A file of one part (`PRODUCT_DEFINITION` #12, its shape #13) with two solids (#20 and #22),
/// lengths in millimetres, a kilogram (#2) and a metre (#3), and `entities` after them.
fn part(entities: &str) -> Exchange {
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n\
         #1=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );\n\
         #2=( MASS_UNIT() NAMED_UNIT(*) SI_UNIT(.KILO.,.GRAM.) );\n\
         #3=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.) );\n\
         #5=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('','3D') );\n\
         #10=PRODUCT('plate','plate','',());\n#11=PRODUCT_DEFINITION_FORMATION('','',#10);\n\
         #12=PRODUCT_DEFINITION('design','',#11,$);\n#13=PRODUCT_DEFINITION_SHAPE('','',#12);\n\
         #20=MANIFOLD_SOLID_BREP('',#21);\n#21=CLOSED_SHELL('',());\n\
         #22=MANIFOLD_SOLID_BREP('',#23);\n#23=CLOSED_SHELL('',());\n\
         #30=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#20,#22),#5);\n#31=SHAPE_DEFINITION_REPRESENTATION(#13,#30);\n\
         {entities}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    p21::parse(&text).unwrap()
}

/// The name property and the density property of `of`, as the practice's section 4 writes them
/// (`#base` onwards): the material `id` and `name`, the density `value` in unit `unit`.
fn material(base: u64, of: &str, id: &str, name: &str, value: &str, unit: &str) -> String {
    let n = |k: u64| base + k;
    format!(
        "#{}=PROPERTY_DEFINITION('material property','material name',{of});\n\
         #{}=DESCRIPTIVE_REPRESENTATION_ITEM('{id}','{name}');\n\
         #{}=REPRESENTATION('material name',(#{}),#5);\n\
         #{}=PROPERTY_DEFINITION_REPRESENTATION(#{},#{});\n\
         #{}=PROPERTY_DEFINITION('material property','density',{of});\n\
         #{}=MEASURE_REPRESENTATION_ITEM('density measure',POSITIVE_RATIO_MEASURE({value}),{unit});\n\
         #{}=REPRESENTATION('density',(#{}),#5);\n\
         #{}=PROPERTY_DEFINITION_REPRESENTATION(#{},#{});\n",
        n(0),
        n(1),
        n(2),
        n(1),
        n(3),
        n(0),
        n(2),
        n(4),
        n(5),
        n(6),
        n(5),
        n(7),
        n(4),
        n(6),
    )
}

/// Kilograms per cubic metre (#60).
const KG_PER_M3: &str = "#60=DERIVED_UNIT((#61,#62));\n#61=DERIVED_UNIT_ELEMENT(#2,1.);\n#62=DERIVED_UNIT_ELEMENT(#3,-3.);\n";

/// A part's material on its product definition: the name is the item's description, and 7850
/// kg/m³ is 7850 × 1000 g over 100³ cm³, the number 7.85 exactly.
#[test]
fn a_parts_material_and_density_are_read_in_grams_per_cubic_centimetre() {
    let ex = part(&(material(100, "#12", "S235JR", "Steel", "7850.", "#60") + KG_PER_M3));
    assert_eq!(read(&ex), vec![Stated { target: Target::Definition(12), name: Some("Steel".into()), density: Some(7.85) }]);
}

/// The practice's own example: Titanium 6-4 (id AMS4928) at 2.0 lb/in³, the pound given as
/// 0.4536 kg and the inch as 25.4 mm: 2 × 453.6 g over 2.54³ cm³. The properties are on the
/// part's shape, which is the same part.
#[test]
fn a_density_in_pounds_per_cubic_inch_is_converted() {
    let units = "#60=DERIVED_UNIT((#61,#62));\n#61=DERIVED_UNIT_ELEMENT(#65,1.);\n#62=DERIVED_UNIT_ELEMENT(#68,-3.);\n\
                 #63=DIMENSIONAL_EXPONENTS(0.E0,1.E0,0.E0,0.E0,0.E0,0.E0,0.E0);\n\
                 #64=MASS_MEASURE_WITH_UNIT(MASS_MEASURE(4.536E-1),#2);\n\
                 #65=( CONVERSION_BASED_UNIT('POUND',#64) MASS_UNIT() NAMED_UNIT(#63) );\n\
                 #66=DIMENSIONAL_EXPONENTS(1.E0,0.E0,0.E0,0.E0,0.E0,0.E0,0.E0);\n\
                 #67=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.54E1),#1);\n\
                 #68=( CONVERSION_BASED_UNIT('INCH',#67) LENGTH_UNIT() NAMED_UNIT(#66) );\n";
    let ex = part(&(material(100, "#13", "AMS4928", "Titanium 6-4", "2.0", "#60") + units));
    let stated = read(&ex);
    assert_eq!(stated.len(), 1, "{stated:?}");
    let s = &stated[0];
    assert_eq!((&s.target, s.name.as_deref()), (&Target::Definition(12), Some("Titanium 6-4")));
    let expected = 2.0 * 453.6 / (2.54 * 2.54 * 2.54);
    let got = s.density.unwrap();
    assert!((got - expected).abs() <= 1e-12 * expected, "{got} vs {expected}");
}

/// A material on a shape aspect is about the solids the aspect's shape lists, here #22 alone; the
/// part's other solid has none. With no description the name is the item's id.
#[test]
fn a_material_on_a_shape_aspect_is_about_its_solids() {
    let aspect = "#40=SHAPE_ASPECT('Pin','',#13,.F.);\n#41=PROPERTY_DEFINITION('','',#40);\n\
                  #42=SHAPE_REPRESENTATION('',(#22),#5);\n#43=SHAPE_DEFINITION_REPRESENTATION(#41,#42);\n";
    let ex = part(&(aspect.to_string() + &material(100, "#40", "Brass", "", "8500.", "#60") + KG_PER_M3));
    assert_eq!(
        read(&ex),
        vec![Stated { target: Target::Items { definition: Some(12), items: vec![22] }, name: Some("Brass".into()), density: Some(8.5) }]
    );
}

/// A name with no density and a density with no name are each kept as given; a measure that is
/// not a density (a mass in kilograms), a property of another name, and a property of an
/// occurrence's shape are not read.
#[test]
fn what_is_not_a_material_is_not_read() {
    let name_only = "#100=PROPERTY_DEFINITION('material property','material name',#12);\n\
                     #101=DESCRIPTIVE_REPRESENTATION_ITEM('Oak','Oak');\n#102=REPRESENTATION('material name',(#101),#5);\n\
                     #103=PROPERTY_DEFINITION_REPRESENTATION(#100,#102);\n";
    assert_eq!(read(&part(name_only)), vec![Stated { target: Target::Definition(12), name: Some("Oak".into()), density: None }]);

    let mass = "#100=PROPERTY_DEFINITION('material property','density',#12);\n\
                #101=MEASURE_REPRESENTATION_ITEM('density measure',POSITIVE_RATIO_MEASURE(7.85),#2);\n\
                #102=REPRESENTATION('density',(#101),#5);\n#103=PROPERTY_DEFINITION_REPRESENTATION(#100,#102);\n";
    assert_eq!(read(&part(mass)), Vec::new());

    let other = material(100, "#12", "Steel", "Steel", "7850.", "#60").replace("'material property'", "'general property'") + KG_PER_M3;
    assert_eq!(read(&part(&other)), Vec::new());

    let occurrence = "#50=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','1','',#12,#12,$);\n#51=PRODUCT_DEFINITION_SHAPE('','',#50);\n";
    let ex = part(&(occurrence.to_string() + &material(100, "#51", "Steel", "Steel", "7850.", "#60") + KG_PER_M3));
    assert_eq!(read(&ex), Vec::new());

    let density_only = "#100=PROPERTY_DEFINITION('material property','density',#12);\n\
                        #101=MEASURE_REPRESENTATION_ITEM('density measure',POSITIVE_RATIO_MEASURE(2700.),#60);\n\
                        #102=REPRESENTATION('density',(#101),#5);\n#103=PROPERTY_DEFINITION_REPRESENTATION(#100,#102);\n";
    let ex = part(&(density_only.to_string() + KG_PER_M3));
    assert_eq!(read(&ex), vec![Stated { target: Target::Definition(12), name: None, density: Some(2.7) }]);
}

/// A pound given by a complex conversion factor whose first record is not the measure (here a
/// measure that is also a representation item, its records in the alphabetical order Part 21
/// writes them): the value and unit are its `MEASURE_WITH_UNIT` record's, 0.4536 kg, so 2.0 lb/in³
/// is 2 × 453.6 g over 2.54³ cm³ as with a simple factor.
#[test]
fn a_complex_conversion_factor_is_read_from_its_measure_record() {
    let units = "#60=DERIVED_UNIT((#61,#62));\n#61=DERIVED_UNIT_ELEMENT(#65,1.);\n#62=DERIVED_UNIT_ELEMENT(#68,-3.);\n\
                 #63=DIMENSIONAL_EXPONENTS(0.E0,1.E0,0.E0,0.E0,0.E0,0.E0,0.E0);\n\
                 #64=( MASS_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(MASS_MEASURE(4.536E-1),#2) REPRESENTATION_ITEM('pound') );\n\
                 #65=( CONVERSION_BASED_UNIT('POUND',#64) MASS_UNIT() NAMED_UNIT(#63) );\n\
                 #66=DIMENSIONAL_EXPONENTS(1.E0,0.E0,0.E0,0.E0,0.E0,0.E0,0.E0);\n\
                 #67=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.54E1),#1);\n\
                 #68=( CONVERSION_BASED_UNIT('INCH',#67) LENGTH_UNIT() NAMED_UNIT(#66) );\n";
    let ex = part(&(material(100, "#12", "AMS4928", "Titanium 6-4", "2.0", "#60") + units));
    let expected = 2.0 * 453.6 / (2.54 * 2.54 * 2.54);
    let got = read(&ex).first().and_then(|s| s.density);
    assert!(got.is_some_and(|d| (d - expected).abs() <= 1e-12 * expected), "{got:?} vs {expected}");
}

/// An inch given by a complex conversion factor whose first record is an empty
/// `LENGTH_MEASURE_WITH_UNIT()` (#25169 review, raised by CodeRabbit): its value and unit are its
/// `MEASURE_WITH_UNIT` record's, 25.4 mm, so 2.0 lb/in³ reads as with a simple factor.
#[test]
fn a_complex_length_factor_is_read_from_its_measure_record() {
    let units = "#60=DERIVED_UNIT((#61,#62));\n#61=DERIVED_UNIT_ELEMENT(#65,1.);\n#62=DERIVED_UNIT_ELEMENT(#68,-3.);\n\
                 #63=DIMENSIONAL_EXPONENTS(0.E0,1.E0,0.E0,0.E0,0.E0,0.E0,0.E0);\n\
                 #64=MASS_MEASURE_WITH_UNIT(MASS_MEASURE(4.536E-1),#2);\n\
                 #65=( CONVERSION_BASED_UNIT('POUND',#64) MASS_UNIT() NAMED_UNIT(#63) );\n\
                 #66=DIMENSIONAL_EXPONENTS(1.E0,0.E0,0.E0,0.E0,0.E0,0.E0,0.E0);\n\
                 #67=( LENGTH_MEASURE_WITH_UNIT() MEASURE_WITH_UNIT(LENGTH_MEASURE(2.54E1),#1) );\n\
                 #68=( CONVERSION_BASED_UNIT('INCH',#67) LENGTH_UNIT() NAMED_UNIT(#66) );\n";
    let ex = part(&(material(100, "#12", "AMS4928", "Titanium 6-4", "2.0", "#60") + units));
    let expected = 2.0 * 453.6 / (2.54 * 2.54 * 2.54);
    let got = read(&ex).first().and_then(|s| s.density);
    assert!(got.is_some_and(|d| (d - expected).abs() <= 1e-12 * expected), "{got:?} vs {expected}");
}

/// A density per cubic length unit whose size the file does not state (a context-dependent unit,
/// a conversion to one, or a length unit whose `SI_UNIT` names another base such as the radian) is
/// not read, rather than taken per cubic millimetre (#25169 review, raised by CodeRabbit): the
/// material keeps its name and has no density.
#[test]
fn a_density_per_a_length_of_unknown_size_is_not_read() {
    let per = |length: &str| {
        format!(
            "#60=DERIVED_UNIT((#61,#62));\n#61=DERIVED_UNIT_ELEMENT(#2,1.);\n#62=DERIVED_UNIT_ELEMENT(#70,-3.);\n\
             #69=DIMENSIONAL_EXPONENTS(1.E0,0.E0,0.E0,0.E0,0.E0,0.E0,0.E0);\n{length}"
        )
    };
    let context_dependent = per("#70=( CONTEXT_DEPENDENT_UNIT('block') LENGTH_UNIT() NAMED_UNIT(#69) );\n");
    let converted = per("#71=( CONTEXT_DEPENDENT_UNIT('block') LENGTH_UNIT() NAMED_UNIT(#69) );\n\
                         #72=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(2.),#71);\n\
                         #70=( CONVERSION_BASED_UNIT('two blocks',#72) LENGTH_UNIT() NAMED_UNIT(#69) );\n");
    let radian = per("#70=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.RADIAN.) );\n");
    for units in [context_dependent, converted, radian] {
        let ex = part(&(material(100, "#12", "Steel", "Steel", "1.", "#60") + &units));
        assert_eq!(read(&ex), vec![Stated { target: Target::Definition(12), name: Some("Steel".into()), density: None }], "{units}");
    }
}

/// Thousands of values can share one long name, or one unit of 100,000 elements (#36637 review): a
/// name is not copied for each, and a unit with more elements than a density needs is not gone
/// through, and gives none.
#[test]
fn a_long_name_or_unit_is_not_gone_through_for_each_value_that_has_it() {
    let unit = |pairs: usize| {
        format!(
            "#60=DERIVED_UNIT((#61,#62{}));\n#61=DERIVED_UNIT_ELEMENT(#2,1.);\n#62=DERIVED_UNIT_ELEMENT(#65,-3.);\n\
             #63=DERIVED_UNIT_ELEMENT(#65,1.);\n#64=DERIVED_UNIT_ELEMENT(#65,-1.);\n#65=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.) );\n",
            ",#63,#64".repeat(pairs)
        )
    };
    let name = "x".repeat(4 << 20);
    let few = part(&(material(100, "#12", "", "Steel", "2.", "#60") + &unit(2)));
    let many = part(&(material(100, "#12", "", &name, "2.", "#60") + &unit(50_000)));
    assert_eq!(density_of(&few, 105), Some(2000.0));
    let started = std::time::Instant::now();
    assert!((0..20_000).all(|_| material_name(&many, 101).is_some_and(|n| n.len() == name.len())));
    assert!((0..20_000).all(|_| density_of(&many, 105).is_none()));
    assert!(started.elapsed().as_secs_f64() < 3.0, "{:?}", started.elapsed());
}
