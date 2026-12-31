//! Expected values are read off the texts below by hand.
use super::super::parse;
use super::*;

const HEAD: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'4;1');\nFILE_NAME('n','',(''),(''),'','','');\nFILE_SCHEMA(('AP242'));\nENDSEC;\n";

fn file(sections: &str, data: &str) -> String {
    format!("{HEAD}{sections}DATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n")
}

/// Join `texts` with the bindings `bound[member] = [(reference, member, id)]`.
fn joined(texts: &[&str], bound: &[&[(u64, usize, u64)]]) -> Joined {
    let links: Vec<Links> = texts.iter().map(|t| read(t).unwrap()).collect();
    let parsed: Vec<Exchange> = texts.iter().map(|t| parse(t).unwrap()).collect();
    let bound: Vec<BTreeMap<u64, (usize, u64)>> = bound
        .iter()
        .map(|b| b.iter().map(|(r, m, id)| (*r, (*m, *id))).collect())
        .collect();
    let members: Vec<Member<'_>> = (0..texts.len())
        .map(|i| Member {
            text: texts[i],
            links: &links[i],
            exchange: &parsed[i],
            bound: &bound[i],
        })
        .collect();
    join(&members, None).unwrap()
}

/// `(id, name)` of every instance.
fn names(text: &str) -> Vec<(u64, String)> {
    let ex = parse(text).unwrap();
    ex.entities
        .iter()
        .map(|(id, e)| (*id, e.name().to_owned()))
        .collect()
}

#[test]
fn the_two_sections_are_read() {
    let text = file(
        "ANCHOR;\n<pin>=#10;\n<far>=<b.stp#x>;\n<size>=2.5{unit:'mm;>'};\n<twice>=#1;<twice>=#2;\nENDSEC;\n\
         REFERENCE;\n#2=<left/part.stp#pin>;\n/* #9=<no>; */ @7=<v.stp#size>;\n#3=<a#b>;#3=<a#c>;\nENDSEC;\n",
        "#1=A();\n",
    );
    let links = read(&text).unwrap();
    assert_eq!(links.anchors["pin"], Some(Target::Entity(10)));
    assert_eq!(
        links.anchors["far"],
        Some(Target::Resource("b.stp#x".into()))
    );
    assert_eq!(links.anchors["size"], Some(Target::Value));
    assert_eq!(
        links.anchors["twice"], None,
        "a name given twice names nothing"
    );
    assert_eq!(links.references[&2].as_deref(), Some("left/part.stp#pin"));
    assert_eq!(links.references[&3], None);
    assert_eq!(links.references.len(), 2);
    assert_eq!(links.values, 1);
    assert!(has_references(text.as_bytes()));
    let latin1: Vec<u8> = text.chars().map(|c| c as u8).collect();
    assert!(has_references(
        &[b"/* \xe4 */ ", latin1.as_slice()].concat()
    ));
}

#[test]
fn a_file_without_the_sections_has_no_links() {
    for text in [
        &file("", "#1=A('ANCHOR;<x>=#1;');\n"),
        "",
        "PK\u{3}\u{4}",
        "ISO-10303-21;",
        "\u{feff}ISO-10303-21;\nDATA;",
    ] {
        let links = read(text).unwrap();
        assert!(links.anchors.is_empty() && links.references.is_empty());
        assert!(!has_references(text.as_bytes()));
    }
}

#[test]
fn broken_sections_are_an_error() {
    for section in [
        "ANCHOR;\n<pin=#10;\nENDSEC;\n",
        "ANCHOR;\n<pin>=#;\nENDSEC;\n",
        "ANCHOR;\n<pin>='open;\n",
        "ANCHOR;\nWHAT;\n",
        "REFERENCE;\n2=<a#b>;\nENDSEC;\n",
        "REFERENCE;\n#2=a;\nENDSEC;\n",
        "REFERENCE;\n#99999999999999999999=<a#b>;\nENDSEC;\n",
        "REFERENCE;\n#2=<a#b>;\n",
    ] {
        // Without the closing sections, so nothing later in the text can end what is open.
        assert!(read(&format!("{HEAD}{section}")).is_err(), "{section}");
    }
}

#[test]
fn a_linked_instance_takes_the_place_of_the_reference() {
    let root = file(
        "REFERENCE;\n#2=<b.stp#pin>;\nENDSEC;\n",
        "#1=USES('#2 stays',#2,(#3,#2));\n#3=OWN();\n",
    );
    let other = file(
        "ANCHOR;\n<pin>=#1;\nENDSEC;\n",
        "#1=THING(#12);\n#12=LEAF();\n",
    );
    let j = joined(&[&root, &other], &[&[(2, 1, 1)], &[]]);
    // The root's largest id is 3, the other's 12: 12 has two digits, so its ids move by 100.
    let ex = parse(&j.text).unwrap();
    assert_eq!(
        ex.get(1).unwrap().params(),
        [
            Param::Str("#2 stays".into()),
            Param::Ref(101),
            Param::List(vec![Param::Ref(3), Param::Ref(101)])
        ]
    );
    assert_eq!(ex.get(101).unwrap().params(), [Param::Ref(112)]);
    assert_eq!(ex.entities.len(), 4);
    assert_eq!(read(&j.text).unwrap().references.len(), 0);
    assert_eq!(ex.schemas, ["AP242"]);
}

#[test]
fn a_missing_link_takes_only_what_needs_it() {
    let root = file(
        "REFERENCE;\n#2=<gone.stp#pin>;\nENDSEC;\n",
        "#1=NEEDS(#2);\n#3=NEEDS_THAT(#1);\n#4=FREE();\n\
         #5=SHAPE_REPRESENTATION('first',(#2,#4),#4);\n\
         #6=SHAPE_REPRESENTATION('last',(#4,#1),#4);\n\
         #7=SHAPE_REPRESENTATION('only',(#2),#4);\n",
    );
    let j = joined(&[&root], &[&[]]);
    let ex = parse(&j.text).unwrap();
    assert_eq!(
        ex.entities.keys().copied().collect::<Vec<_>>(),
        [4, 5, 6, 7]
    );
    let items = |id| ex.get(id).unwrap().params()[1].clone();
    assert_eq!(items(5), Param::List(vec![Param::Ref(4)]));
    assert_eq!(items(6), Param::List(vec![Param::Ref(4)]));
    assert_eq!(items(7), Param::List(Vec::new()));
}

/// A comment beside the item that goes does not hide its comma, and a comment that holds one is none.
#[test]
fn an_item_goes_with_its_comma_past_comments() {
    for (list, left) in [
        ("#2/*c*/,#4", vec![4]),
        ("#4,/*c*/#2", vec![4]),
        ("#4/*,*/,/*,*/ #2 /*,*/", vec![4]),
        ("/*,*/#2,#4", vec![4]),
        ("#2,/*c*/#2,#4", vec![4]),
        ("#4,#2/*c*/,#2 , #4", vec![4, 4]),
        ("/*,*/#2/*,*/", vec![]),
    ] {
        let root = file(
            "REFERENCE;\n#2=<gone.stp#pin>;\nENDSEC;\n",
            &format!("#4=FREE();\n#5=SHAPE_REPRESENTATION('',({list}),#4);\n"),
        );
        let j = joined(&[&root], &[&[]]);
        let ex = parse(&j.text).unwrap_or_else(|e| panic!("{list}: {e}: {}", j.text));
        let want = left.into_iter().map(Param::Ref).collect();
        assert_eq!(ex.get(5).unwrap().params()[1], Param::List(want), "{list}");
    }
}

/// The one representation an instance takes is no item of a list: without it the instance goes.
#[test]
fn an_instance_goes_with_the_one_representation_it_takes() {
    let root = file(
        "REFERENCE;\n#2=<gone.stp#pin>;\nENDSEC;\n",
        "#1=SHAPE_DEFINITION_REPRESENTATION(#4,#2);\n#4=FREE();\n\
         #5=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#4,#2);\n#6=NEEDS(#1);\n",
    );
    let j = joined(&[&root], &[&[]]);
    assert_eq!(names(&j.text), [(4, "FREE".to_owned())]);
}

#[test]
fn an_instance_of_the_wrong_type_is_named_and_left_out() {
    let root = file(
        "REFERENCE;\n#2=<b.stp#pin>;\nENDSEC;\n",
        "#1=PRODUCT_DEFINITION('','',$,$);\n#3=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#1,#2,$);\n",
    );
    let other = file(
        "ANCHOR;\n<pin>=#1;\nENDSEC;\n",
        "#1=CARTESIAN_POINT('',(0.,0.,0.));\n",
    );
    let j = joined(&[&root, &other], &[&[(2, 1, 1)], &[]]);
    assert_eq!(
        j.unfit,
        [Unfit {
            member: 0,
            id: 2,
            found: "CARTESIAN_POINT".into(),
            wanted: "a product definition"
        }]
    );
    assert!(!names(&j.text).iter().any(|(id, _)| *id == 3));
}

#[test]
fn products_of_a_linked_file_that_no_link_uses_stay_out() {
    let root = file(
        "REFERENCE;\n#2=<b.stp#pin>;\nENDSEC;\n",
        "#1=PRODUCT_DEFINITION('root','',$,$);\n#3=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#1,#2,$);\n",
    );
    // 1 is linked, 2 is a component of it; 3 is another product with a body of its own.
    let other = file(
        "ANCHOR;\n<pin>=#1;\nENDSEC;\n",
        "#1=PRODUCT_DEFINITION('used','',$,$);\n#2=PRODUCT_DEFINITION('inside','',$,$);\n#3=PRODUCT_DEFINITION('spare','',$,$);\n\
         #4=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#1,#2,$);\n\
         #5=PRODUCT_DEFINITION_SHAPE('','',#3);\n#6=SHAPE_DEFINITION_REPRESENTATION(#5,#7);\n\
         #7=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#8,#16),$);\n#8=MANIFOLD_SOLID_BREP('spare',#13);\n\
         #13=CLOSED_SHELL('',(#14,#17));\n#14=ADVANCED_FACE('',(),$,.T.);\n#15=STYLED_ITEM('',(),#8);\n\
         #9=PRODUCT_DEFINITION_SHAPE('','',#2);\n#10=SHAPE_DEFINITION_REPRESENTATION(#9,#11);\n\
         #11=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#12),$);\n#12=MANIFOLD_SOLID_BREP('inside',#18);\n\
         #16=MANIFOLD_SOLID_BREP('both',$);\n#17=ADVANCED_FACE('both',(),$,.T.);\n\
         #18=CLOSED_SHELL('',(#17));\n#19=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#16),$);\n\
         #20=SHAPE_REPRESENTATION_RELATIONSHIP('','',#11,#19);\n",
    );
    let j = joined(&[&root, &other], &[&[(2, 1, 1)], &[]]);
    assert_eq!(j.products_left_out, 1);
    let ex = parse(&j.text).unwrap();
    // Body 16 and face 17 are in what stays too; body 8 goes with its shell, its face and its look.
    for id in [101, 102, 104, 109, 110, 111, 112, 116, 117, 118, 119] {
        assert!(ex.get(id).is_some(), "#{id}");
    }
    for id in [103, 105, 106, 107, 108, 113, 114, 115] {
        assert!(ex.get(id).is_none(), "#{id}");
    }
}

/// Only what the links lead to is taken: a file they do not reach adds nothing, though it is there and
/// has a link of its own.
#[test]
fn a_file_no_link_leads_to_adds_nothing() {
    let root = file("REFERENCE;\n#2=<b.stp#pin>;\nENDSEC;\n", "#1=FREE();\n");
    let b = file("REFERENCE;\n#2=<c.stp#pin>;\nENDSEC;\n", "#1=USES(#2);\n");
    let c = file(
        "",
        "#1=PRODUCT_DEFINITION('c','',$,$);\n#2=MANIFOLD_SOLID_BREP('c',$);\n",
    );
    let j = joined(&[&root, &b, &c], &[&[], &[(2, 2, 1)], &[]]);
    assert_eq!(names(&j.text), [(1, "FREE".to_owned())]);
    assert_eq!(j.products_left_out, 0);
}

#[test]
fn ids_too_large_to_move_are_refused() {
    let root = file("", "#18446744073709551615=A();\n");
    let other = file("", "#18446744073709551615=B();\n");
    let (links, ex) = (read(&root).unwrap(), parse(&root).unwrap());
    let (links2, ex2) = (read(&other).unwrap(), parse(&other).unwrap());
    let bound = BTreeMap::new();
    let members = [
        Member {
            text: &root,
            links: &links,
            exchange: &ex,
            bound: &bound,
        },
        Member {
            text: &other,
            links: &links2,
            exchange: &ex2,
            bound: &bound,
        },
    ];
    assert!(join(&members, None).is_err());
}

/// Cut and changed at every place, the text gives an error or links, never a panic.
#[test]
fn hostile_text_never_panics() {
    let text = file(
        "ANCHOR;\n<pin>=#1{a:'b'};\nENDSEC;\nREFERENCE;\n#2=<b.stp#pin>;\nENDSEC;\n",
        "#1=SHAPE_REPRESENTATION('\u{e4}',(#2,#1),$);\n",
    );
    let bound = BTreeMap::new();
    let try_it = |text: &str| {
        let (Ok(links), Ok(exchange)) = (read(text), parse(text)) else {
            return;
        };
        let member = Member {
            text,
            links: &links,
            exchange: &exchange,
            bound: &bound,
        };
        let _ = join(&[member], None);
    };
    for (at, _) in text.char_indices() {
        try_it(&text[..at]);
        for other in [
            "'", "<", ">", ";", "#", "(", ")", ",", "\"", "/*", "\u{fffd}",
        ] {
            let rest: String = text[at..].chars().skip(1).collect();
            try_it(&format!("{}{other}{rest}", &text[..at]));
        }
    }
}
