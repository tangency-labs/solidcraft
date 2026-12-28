//! The attributes a file states: small files written here, in the form of the CAx-IF recommended
//! practices for user defined attributes. Expected values are the ones the files write.

use super::{Attribute, Class, On, Value, placed_part, read};
use crate::p21::{self, Exchange};
use crate::units;

/// A file of one part (`PRODUCT_DEFINITION` #12, its shape #13), lengths in millimetres (#1), and
/// `entities` after it.
fn file(entities: &str) -> Exchange {
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n\
         #1=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );\n\
         #2=( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) );\n\
         #5=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('','3D') );\n\
         #10=PRODUCT('7','plate','',());\n#11=PRODUCT_DEFINITION_FORMATION('','',#10);\n\
         #12=PRODUCT_DEFINITION('design','',#11,$);\n#13=PRODUCT_DEFINITION_SHAPE('','',#12);\n\
         {entities}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    p21::parse(&text).unwrap()
}

/// The attribute `name` of `of` (#100 onwards) with the value items `items`, marked as one.
fn attribute(name: &str, description: &str, of: &str, items: &str) -> String {
    format!(
        "#100=GENERAL_PROPERTY('','{name}',$);\n#101=GENERAL_PROPERTY_ASSOCIATION('',$,#100,#102);\n\
         #102=PROPERTY_DEFINITION('{name}',{description},{of});\n#103=PROPERTY_DEFINITION_REPRESENTATION(#102,#104);\n\
         #104=REPRESENTATION('',(#105),#5);\n#105={items};\n"
    )
}

/// Everything `ex` states: what it is on, its class, its name, its value and that value's unit.
fn all(ex: &Exchange) -> Vec<(On, Class, &str, Value<'_>, Option<String>)> {
    let unit = |a: &Attribute| match a.value(ex) {
        Value::Measure { unit, .. } => units::name(ex, unit?),
        _ => None,
    };
    read(ex).iter().map(|a| (a.on, a.class, a.name(ex), a.value(ex), unit(a))).collect()
}

/// Every kind of value the practice names, as the file writes it.
#[test]
fn every_kind_of_value_is_read_as_the_file_writes_it() {
    let millimetre = |value| Value::Measure { value, unit: Some(1) };
    for (item, value) in [
        ("DESCRIPTIVE_REPRESENTATION_ITEM('','ZnNi')", Value::Text("ZnNi")),
        ("DESCRIPTIVE_REPRESENTATION_ITEM('ZnNi','')", Value::Text("ZnNi")),
        ("REPRESENTATION_ITEM('ZnNi')", Value::Text("ZnNi")),
        ("( DESCRIPTIVE_REPRESENTATION_ITEM('ZnNi') REPRESENTATION_ITEM('') )", Value::Text("ZnNi")),
        ("INTEGER_REPRESENTATION_ITEM('',2)", Value::Integer(2)),
        ("INTEGER_REPRESENTATION_ITEM('',2.)", Value::Integer(2)),
        ("( INT_LITERAL() INTEGER_REPRESENTATION_ITEM() LITERAL_NUMBER(2) REPRESENTATION_ITEM('') )", Value::Integer(2)),
        ("REAL_REPRESENTATION_ITEM('',2.5)", Value::Number(2.5)),
        ("REAL_REPRESENTATION_ITEM('',2.)", Value::Number(2.0)),
        ("BOOLEAN_REPRESENTATION_ITEM('',.T.)", Value::Boolean(true)),
        ("BOOLEAN_REPRESENTATION_ITEM('',.F.)", Value::Boolean(false)),
        ("VALUE_REPRESENTATION_ITEM('',COUNT_MEASURE(4.))", Value::Integer(4)),
        ("VALUE_REPRESENTATION_ITEM('',NUMERIC_MEASURE(4.))", Value::Number(4.0)),
        // Its unit is the context's of that kind; the context has none of mass.
        ("VALUE_REPRESENTATION_ITEM('',POSITIVE_LENGTH_MEASURE(4.))", millimetre(4.0)),
        ("VALUE_REPRESENTATION_ITEM('',PLANE_ANGLE_MEASURE(4.))", Value::Measure { value: 4.0, unit: Some(2) }),
        ("VALUE_REPRESENTATION_ITEM('',MASS_MEASURE(4.))", Value::Measure { value: 4.0, unit: None }),
        ("VALUE_REPRESENTATION_ITEM('',DESCRIPTIVE_MEASURE('about 4'))", Value::Text("about 4")),
        ("MEASURE_REPRESENTATION_ITEM('',LENGTH_MEASURE(0.02),#1)", millimetre(0.02)),
        (
            "( LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(0.02),#1) REPRESENTATION_ITEM('') )",
            millimetre(0.02),
        ),
        ("MEASURE_REPRESENTATION_ITEM('',LENGTH_MEASURE(0.02),$)", Value::Measure { value: 0.02, unit: None }),
        ("MEASURE_REPRESENTATION_ITEM('',LENGTH_MEASURE(0.02),#999)", Value::Measure { value: 0.02, unit: Some(999) }),
        // Nothing given, and what no reader could give as a value.
        ("DESCRIPTIVE_REPRESENTATION_ITEM('',' ')", Value::Missing),
        ("INTEGER_REPRESENTATION_ITEM('',$)", Value::Missing),
        ("MEASURE_REPRESENTATION_ITEM('')", Value::Missing),
        ("REAL_REPRESENTATION_ITEM('',1.E999)", Value::Unread),
        ("BOOLEAN_REPRESENTATION_ITEM('',.MAYBE.)", Value::Unread),
        ("CARTESIAN_POINT('',(0.,0.,0.))", Value::Unread),
    ] {
        let ex = file(&attribute("a", "$", "#12", item));
        let [(on, class, name, read, _)] = all(&ex)[..] else { panic!("{item}: one value") };
        assert_eq!((on, class, name, read), (On::Part(12), Class::User, "a", value), "{item}");
    }
}

/// A unit's name is the file's: an SI unit's prefix and name, a label, and a derived unit's
/// elements with their powers.
#[test]
fn a_units_name_is_the_files() {
    let kelvin = "#201=( NAMED_UNIT(*) SI_UNIT($,.KELVIN.) THERMODYNAMIC_TEMPERATURE_UNIT() );\n";
    for (unit, name) in [
        ("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MICRO.,.METRE.) )", Some("micrometre")),
        ("( CONVERSION_BASED_UNIT('INCH',#1) LENGTH_UNIT() NAMED_UNIT(#1) )", Some("INCH")),
        ("CONTEXT_DEPENDENT_UNIT(#1,'each')", Some("each")),
        ("DERIVED_UNIT((#202))", Some("kelvin^-1")),
        ("DERIVED_UNIT((#203,#202,#204))", Some("millimetre kelvin^-1 ?^0.5")),
        ("( DERIVED_UNIT((#203)) FORCE_UNIT() SI_FORCE_UNIT(*,.KILO.,.NEWTON.) )", Some("kilonewton")),
        // A unit without a name, one of itself, and none at all.
        ("DERIVED_UNIT(())", None),
        ("DERIVED_UNIT((#200))", None),
        ("NAMED_UNIT(#200)", None),
        ("CONTEXT_DEPENDENT_UNIT(#1,'')", None),
    ] {
        let ex = file(&format!(
            "#200={unit};\n{kelvin}#202=DERIVED_UNIT_ELEMENT(#201,-1.);\n#203=DERIVED_UNIT_ELEMENT(#1,1.);\n#204=DERIVED_UNIT_ELEMENT(#205,0.5);\n"
        ));
        assert_eq!(units::name(&ex, 200).as_deref(), name, "{unit}");
    }
    assert_eq!(units::name(&file(""), 200), None);
    // However long a label or a list, the name stays short.
    let long = file(&format!("#200=CONTEXT_DEPENDENT_UNIT(#1,'{}');\n", "é".repeat(5000)));
    assert_eq!(units::name(&long, 200).map(|n| n.len()), Some(128));
    let many = file(&format!("#200=DERIVED_UNIT(({}));\n#203=DERIVED_UNIT_ELEMENT(#1,1.);\n", vec!["#203"; 5000].join(",")));
    assert_eq!(units::name(&many, 200).map(|n| n.split(' ').count()), Some(16));
}

/// What an attribute is on: a part, by its definition or its shape; a placement; a face, with its
/// part; a record of the PMI; and anything else.
#[test]
fn an_attribute_names_what_it_is_on() {
    let aspects = "#20=SHAPE_ASPECT('','',#13,.T.);\n#21=SHAPE_ASPECT('','',#22,.T.);\n\
                   #22=PRODUCT_DEFINITION_SHAPE('','',#30);\n\
                   #30=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','plate:1','',#40,#12,$);\n\
                   #31=SPECIFIED_HIGHER_USAGE_OCCURRENCE('2','','',#40,#12,$,#30,#30);\n\
                   #32=MULTI_LEVEL_REFERENCE_DESIGNATOR('3','','',#40,#41,$,(#33,#30));\n\
                   #33=NEXT_ASSEMBLY_USAGE_OCCURRENCE('4','','',#40,#41,$);\n\
                   #50=DIMENSIONAL_SIZE(#20,'diameter');\n#51=FLATNESS_TOLERANCE('','',#1,#20);\n#52=DATUM_FEATURE('','',#13,.T.);\n\
                   #60=SHAPE_ASPECT('','',#60,.T.);\n#61=CHARACTERIZED_OBJECT('','');\n";
    for (of, on) in [
        ("#12", On::Part(12)),
        ("#13", On::Part(12)),
        ("#30", On::Occurrence(30)),
        ("#22", On::Occurrence(30)),
        ("#31", On::Occurrence(31)),
        ("#32", On::Occurrence(32)),
        ("#20", On::Shape(Some(12))),
        ("#21", On::Shape(None)),
        ("#60", On::Shape(None)),
        ("#50", On::Pmi),
        ("#51", On::Pmi),
        ("#52", On::Pmi),
        ("#61", On::Other),
        ("#999", On::Other),
        ("$", On::Other),
    ] {
        let ex = file(&(attribute("a", "$", of, "DESCRIPTIVE_REPRESENTATION_ITEM('','x')") + aspects));
        assert_eq!(read(&ex).iter().map(|a| a.on).collect::<Vec<_>>(), [on], "{of}");
    }
    let ex = file(aspects);
    assert_eq!([30, 31, 32, 33, 20, 999].map(|id| placed_part(&ex, id)), [Some(12), Some(12), Some(12), Some(41), None, None]);
}

/// The description says whose attribute it is. A property the file does not mark as one is one
/// when it has a name and a plain representation; a value of a check or a PMI note is none.
#[test]
fn the_files_other_properties_are_no_attributes() {
    let text = "DESCRIPTIVE_REPRESENTATION_ITEM('','x')";
    for (description, class) in [
        ("'user defined attribute'", Class::User),
        ("''", Class::User),
        ("$", Class::User),
        ("'PDM property'", Class::Pdm),
        ("'customized PDM property'", Class::Pdm),
        ("'System Property'", Class::System),
    ] {
        let ex = file(&attribute("a", description, "#12", text));
        assert_eq!(read(&ex).iter().map(|a| a.class).collect::<Vec<_>>(), [class], "{description}");
    }
    let alone = |name: &str, kind: &str| {
        format!(
            "#102=PROPERTY_DEFINITION('{name}','',#12);\n#103=PROPERTY_DEFINITION_REPRESENTATION(#102,#104);\n\
             #104={kind}('',(#105),#5);\n#105={text};\n"
        )
    };
    for (name, kind, count) in [
        ("coating", "REPRESENTATION", 1),
        ("", "REPRESENTATION", 0),
        ("coating", "SHAPE_REPRESENTATION", 0),
        ("geometric validation property", "REPRESENTATION", 0),
        ("Attribute Validation Property", "REPRESENTATION", 0),
        ("semantic text", "REPRESENTATION", 0),
    ] {
        assert_eq!(read(&file(&alone(name, kind))).len(), count, "{name} {kind}");
    }
}

/// An attribute with several values lists each, by its own name; the head of a group has none and
/// is none; one that is marked and has no value is listed without.
#[test]
fn groups_and_several_values() {
    let several = "#100=GENERAL_PROPERTY('','check',$);\n#101=GENERAL_PROPERTY_ASSOCIATION('',$,#100,#102);\n\
                   #102=PROPERTY_DEFINITION('check',$,#12);\n#103=PROPERTY_DEFINITION_REPRESENTATION(#102,#104);\n\
                   #104=REPRESENTATION('',(#105,#106),#5);\n#105=DESCRIPTIVE_REPRESENTATION_ITEM('result','failed');\n\
                   #106=MEASURE_REPRESENTATION_ITEM('gap',LENGTH_MEASURE(1.),#1);\n";
    let ex = file(several);
    let read_as: Vec<_> = read(&ex).iter().map(|a| (a.name(&ex), a.component(&ex), a.value(&ex))).collect();
    assert_eq!(read_as, [("check", "result", Value::Text("failed")), ("check", "gap", Value::Measure { value: 1.0, unit: Some(1) })]);

    let empty = "#100=GENERAL_PROPERTY('','box',$);\n#101=GENERAL_PROPERTY_ASSOCIATION('',$,#100,#102);\n#102=PROPERTY_DEFINITION('',$,#12);\n";
    let ex = file(empty);
    assert_eq!(all(&ex), [(On::Part(12), Class::User, "box", Value::Missing, None)]);
    for group in ["GENERAL_PROPERTY_RELATIONSHIP('decomposition','',#100,#200)", "PROPERTY_DEFINITION_RELATIONSHIP('decomposition','',#102,#201)"] {
        assert_eq!(read(&file(&format!("{empty}#150={group};\n"))), [], "{group}");
    }
}

/// A material's values: each is named by its property's description. A named material, and a
/// product the part is made from when that is a material, are listed by the material's name.
#[test]
fn every_value_of_a_material_is_listed() {
    let ex = file(
        "#100=PROPERTY_DEFINITION('material property','thermal expansion',#12);\n#101=PROPERTY_DEFINITION_REPRESENTATION(#100,#102);\n\
         #102=REPRESENTATION('',(#103),#5);\n#103=MEASURE_REPRESENTATION_ITEM('',POSITIVE_RATIO_MEASURE(1.2E-05),#104);\n\
         #104=DERIVED_UNIT((#105));\n#105=DERIVED_UNIT_ELEMENT(#106,-1.);\n#106=( NAMED_UNIT(*) SI_UNIT($,.KELVIN.) THERMODYNAMIC_TEMPERATURE_UNIT() );\n\
         #110=MATERIAL_PROPERTY('hardness','',#12);\n#111=MATERIAL_PROPERTY_REPRESENTATION(#110,#112,$);\n\
         #112=REPRESENTATION('',(#113),#5);\n#113=DESCRIPTIVE_REPRESENTATION_ITEM('','60 HRC');\n\
         #120=MATERIAL_DESIGNATION('Steel',(#12,#13));\n",
    );
    let part = On::Part(12);
    let expansion = Value::Measure { value: 1.2e-5, unit: Some(104) };
    assert_eq!(
        all(&ex),
        [
            (part, Class::Material, "thermal expansion", expansion, Some("kelvin^-1".to_string())),
            (part, Class::Material, "hardness", Value::Text("60 HRC"), None),
            (part, Class::Material, "material", Value::Text("Steel"), None),
            (part, Class::Material, "material", Value::Text("Steel"), None),
        ]
    );
    let stock = |more: &str| {
        let made = "#90=MAKE_FROM_USAGE_OPTION('','','',#12,#84,1,'',$);\n";
        let product = "#82=PRODUCT('M1','Steel bar','',());\n#83=PRODUCT_DEFINITION_FORMATION('','',#82);\n#84=PRODUCT_DEFINITION('','',#83,$);\n";
        file(&format!("{product}{made}{more}"))
    };
    for (more, listed) in [
        ("", false),
        ("#85=PRODUCT_RELATED_PRODUCT_CATEGORY('part','',(#82));\n", false),
        ("#85=PRODUCT_RELATED_PRODUCT_CATEGORY('Raw_Material','',(#82));\n", true),
        ("#85=PROPERTY_DEFINITION('material property','density',#84);\n", true),
    ] {
        let ex = stock(more);
        let expected: &[_] = if listed { &[(part, Class::Material, "material", Value::Text("Steel bar"), None)] } else { &[] };
        assert_eq!(all(&ex), expected, "{more}");
    }
}

/// Files made to go wrong: entities that name themselves or nothing, parameters of another kind,
/// long texts, and many attributes that share one long representation. Each is read, and the
/// list stays as short as the file.
#[test]
fn a_hostile_file_is_read_and_its_list_stays_short() {
    for entities in [
        "#100=PROPERTY_DEFINITION('a','',#100);\n#101=PROPERTY_DEFINITION_REPRESENTATION(#100,#101);\n",
        "#100=PROPERTY_DEFINITION('a','',#12);\n#101=PROPERTY_DEFINITION_REPRESENTATION(#100,#102);\n#102=REPRESENTATION('',(#102),#102);\n",
        "#100=PROPERTY_DEFINITION();\n#101=PROPERTY_DEFINITION_REPRESENTATION();\n#102=GENERAL_PROPERTY_ASSOCIATION();\n#103=MATERIAL_PROPERTY();\n",
        "#100=PROPERTY_DEFINITION($,$,$);\n#101=PROPERTY_DEFINITION_REPRESENTATION(#100,$);\n#102=MATERIAL_DESIGNATION($,$);\n#103=MATERIAL_DESIGNATION();\n",
        "#100=MAKE_FROM_USAGE_OPTION('','','',#100,#100,1,'',$);\n#101=MAKE_FROM_USAGE_OPTION();\n#102=MULTI_LEVEL_REFERENCE_DESIGNATOR();\n",
        "#100=GENERAL_PROPERTY_RELATIONSHIP('decomposition','',#100,#100);\n#101=PRODUCT_RELATED_PRODUCT_CATEGORY('raw material','',#101);\n",
        "#100=PROPERTY_DEFINITION(1,(2),'3');\n#101=PROPERTY_DEFINITION_REPRESENTATION(#100,#102);\n#102=REPRESENTATION(1,2,3);\n",
        "#100=PROPERTY_DEFINITION('a','',#12);\n#101=PROPERTY_DEFINITION_REPRESENTATION(#100,#102);\n#102=REPRESENTATION('',(#103),#5);\n\
         #103=VALUE_REPRESENTATION_ITEM('',LENGTH(1.));\n",
    ] {
        let ex = file(entities);
        for a in read(&ex) {
            let _ = (a.name(&ex), a.component(&ex), a.value(&ex));
            assert!(matches!(a.on, On::Part(12) | On::Other), "{entities}");
        }
        for id in 100..104 {
            assert_eq!(placed_part(&ex, id), (id == 100 && entities.contains("#100=MAKE_FROM")).then_some(100));
        }
    }
    let text = "x".repeat(1 << 20);
    let long = attribute(&text, "$", "#12", &format!("DESCRIPTIVE_REPRESENTATION_ITEM('{text}','{text}')"));
    let ex = file(&long);
    assert_eq!(all(&ex), [(On::Part(12), Class::User, text.as_str(), Value::Text(&text), None)]);

    // 1000 attributes of one representation of 1000 values would be a million of them.
    let mut shared = String::from("#5000=DESCRIPTIVE_REPRESENTATION_ITEM('','x');\n");
    shared += &format!("#5001=REPRESENTATION('',({}),#5);\n", vec!["#5000"; 1000].join(","));
    for k in 0..1000 {
        shared += &format!("#{}=PROPERTY_DEFINITION('a','',#12);\n#{}=PROPERTY_DEFINITION_REPRESENTATION(#{0},#5001);\n", 6000 + 2 * k, 6001 + 2 * k);
    }
    let ex = file(&shared);
    let list = read(&ex);
    let stated: std::collections::BTreeSet<u64> = list.iter().map(|a| a.entity).collect();
    assert_eq!(stated.len(), 1000);
    assert!(list.len() < ex.entities.len() + 1000, "{}", list.len());
    assert_eq!(list.len() + list.iter().map(|a| a.further).sum::<usize>(), 1_000_000, "the values not listed are counted");
}

/// The values an attribute gives and the list does not name are counted on the last one it names,
/// and only there: here the file has 13 entities, so 13 values besides each attribute's first one.
#[test]
fn values_left_out_of_the_list_are_counted_on_the_last_one_named() {
    let mut entities = String::from("#200=DESCRIPTIVE_REPRESENTATION_ITEM('','x');\n");
    entities += &format!("#201=REPRESENTATION('',({}),#5);\n", vec!["#200"; 20].join(","));
    for k in [210, 220] {
        entities += &format!("#{k}=PROPERTY_DEFINITION('a','',#12);\n#{}=PROPERTY_DEFINITION_REPRESENTATION(#{k},#201);\n", k + 1);
    }
    let ex = file(&entities);
    assert_eq!(ex.entities.len(), 13);
    let further = |entity: u64| read(&ex).iter().filter(|a| a.entity == entity).map(|a| a.further).collect::<Vec<_>>();
    assert_eq!(further(210), [vec![0; 12], vec![7]].concat());
    assert_eq!(further(220), [19]);
}

/// Thousands of attributes that share one representation of 400,000 entries that are no items are
/// read in the time one of them takes, and each has one row without a value.
#[test]
fn a_long_representation_many_attributes_share_is_walked_once() {
    let mut shared = format!("#5001=REPRESENTATION('',({}),#5);\n", vec!["$"; 400_000].join(","));
    for k in 0..20_000 {
        shared += &format!("#{}=PROPERTY_DEFINITION('a','',#12);\n#{}=PROPERTY_DEFINITION_REPRESENTATION(#{0},#5001);\n", 6000 + 2 * k, 6001 + 2 * k);
    }
    let ex = file(&shared);
    let start = std::time::Instant::now();
    let list = read(&ex);
    assert!(start.elapsed().as_secs_f64() < 3.0, "{:?}", start.elapsed());
    assert!(list.len() == 20_000 && list.iter().all(|a| a.item.is_none() && a.further == 0));
}
