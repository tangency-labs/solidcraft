//! The states of a part, read from small files written here in the form of the CAx-IF recommended
//! practices for alternative shapes (section 6). Only the entity types of the items matter, so
//! the solids are empty.

use std::collections::BTreeMap;

use super::{States, read};
use crate::p21;

/// The view `#d` of the bracket's revision A (`#11`): definition `#d` called `id`, with one solid in
/// a shape called `name`, given by `#d+4`.
fn view(d: u64, id: &str, name: &str) -> String {
    format!(
        "#{d}=PRODUCT_DEFINITION('{id}','',#11,$);\n#{}=PRODUCT_DEFINITION_SHAPE('','',#{d});\n#{}=MANIFOLD_SOLID_BREP('',#9);\n\
         #{}=ADVANCED_BREP_SHAPE_REPRESENTATION('{name}',(#{}),#5);\n#{}=SHAPE_DEFINITION_REPRESENTATION(#{},#{});\n",
        d + 1,
        d + 2,
        d + 3,
        d + 2,
        d + 4,
        d + 1,
        d + 3
    )
}

/// The mark of the view `#d` as another state.
fn marked(d: u64) -> String {
    format!("#{}=NAME_ATTRIBUTE('alternative shape representation',#{});\n", d + 5, d + 4)
}

/// The step `#id` of making the part, from the state `#a` to `#b`.
fn step(id: u64, a: u64, b: u64) -> String {
    format!("#{id}=PRODUCT_DEFINITION_RELATIONSHIP('','process state relationship','',#{a},#{b});\n")
}

/// The states of the parts in `entities`, whose product definitions are `views`; an assembly
/// places those in `placed`.
fn states(entities: &str, views: &[u64], placed: &[u64]) -> Vec<States> {
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n\
         #10=PRODUCT('S1','Bracket','',());\n#11=PRODUCT_DEFINITION_FORMATION('A','',#10);\n{entities}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    let parts: BTreeMap<u64, bool> = views.iter().map(|id| (*id, placed.contains(id))).collect();
    read(&p21::parse(&text).unwrap(), &parts)
}

/// Each state of the only part as (name, order, used), in order.
fn told(states: &[States]) -> Vec<(&str, Option<usize>, bool)> {
    assert_eq!(states.len(), 1, "{states:?}");
    states[0].iter().map(|s| (s.name.as_str(), s.order, s.used)).collect()
}

fn folded_and_flat() -> String {
    view(20, "design", "folded") + &view(40, "flat", "flat pattern") + &marked(40) + &step(60, 40, 20)
}

const FOLDED_FIRST: [(&str, Option<usize>, bool); 2] = [("folded", Some(2), true), ("flat pattern", Some(1), false)];

#[test]
fn the_state_without_a_mark_stands_for_the_part() {
    let found = states(&folded_and_flat(), &[20, 40], &[]);
    assert_eq!(told(&found), FOLDED_FIRST);
    assert_eq!((found[0][0].definition, found[0][1].definition), (20, 40));
    // The flat one before it in the file, and with the lower entity number.
    let swapped = view(20, "flat", "flat pattern") + &marked(20) + &step(60, 20, 40) + &view(40, "design", "folded");
    assert_eq!(told(&states(&swapped, &[20, 40], &[])), FOLDED_FIRST);
}

/// The steps lead on from each other: a casting, rough machined, then finished.
#[test]
fn the_order_follows_the_steps() {
    let three = view(20, "", "finished") + &view(30, "", "cast") + &marked(30) + &view(40, "", "rough") + &marked(40);
    let made = |steps: &str| {
        let found = states(&format!("{three}{steps}"), &[20, 30, 40], &[]);
        told(&found).into_iter().map(|(name, order, _)| (name.to_string(), order)).collect::<Vec<_>>()
    };
    let named = |order: [Option<usize>; 3]| ["finished", "cast", "rough"].map(String::from).into_iter().zip(order).collect::<Vec<_>>();
    assert_eq!(made(&(step(60, 40, 20) + &step(61, 30, 40))), named([Some(3), Some(1), Some(2)]));
    // A step said twice, one from a state to itself, and one from a definition that is no state.
    assert_eq!(made(&(step(60, 40, 20) + &step(61, 40, 20) + &step(62, 30, 30) + &step(63, 99, 40))), named([Some(2), None, Some(1)]));
    // Steps round in a loop give no order.
    assert_eq!(made(&(step(60, 40, 20) + &step(61, 20, 30) + &step(62, 30, 40))), named([None, None, None]));
    assert_eq!(made(""), named([None, None, None]));
}

/// With no main state named, the first stands for the part, unless an assembly places another.
#[test]
fn a_part_of_marked_states_only_is_still_read() {
    let both = view(20, "design", "folded") + &marked(20) + &view(40, "flat", "flat pattern") + &marked(40);
    assert_eq!(told(&states(&both, &[20, 40], &[])), [("folded", None, true), ("flat pattern", None, false)]);
    assert_eq!(told(&states(&both, &[20, 40], &[40])), [("flat pattern", None, true), ("folded", None, false)]);
    // Neither has a mark, and only the step between them says that they are states.
    let steps = view(20, "design", "folded") + &view(40, "flat", "flat pattern") + &step(60, 40, 20);
    assert_eq!(told(&states(&steps, &[20, 40], &[])), FOLDED_FIRST);
    assert_eq!(told(&states(&steps, &[20, 40], &[40])), [("flat pattern", Some(1), true), ("folded", Some(2), false)]);
}

#[test]
fn every_state_an_assembly_places_is_used() {
    let found = states(&folded_and_flat(), &[20, 40], &[20, 40]);
    assert_eq!(told(&found), [("folded", Some(2), true), ("flat pattern", Some(1), true)]);
    // The assembly places the other state, so it is the one the design needs.
    assert_eq!(told(&states(&folded_and_flat(), &[20, 40], &[40])), [("flat pattern", Some(1), true), ("folded", Some(2), false)]);
}

/// What the file does not say is a state of the part stays a part.
#[test]
fn views_without_a_mark_stay_parts() {
    let two = view(20, "design", "folded") + &view(40, "flat", "flat pattern");
    assert_eq!(states(&two, &[20, 40], &[]), Vec::<States>::new());
    // Another relationship between them, and a mark or a step that names something else.
    let other = "#60=PRODUCT_DEFINITION_RELATIONSHIP('','derived','',#40,#20);\n#61=PRODUCT_DEFINITION_RELATIONSHIP('','process state relationship');\n\
         #62=NAME_ATTRIBUTE('alternative shape representation',#40);\n#63=NAME_ATTRIBUTE('alternative shape representation',$);\n";
    assert_eq!(states(&(two.clone() + other + &step(64, 40, 40) + &step(65, 40, 99)), &[20, 40], &[]), Vec::<States>::new());
    // A third view beside two states, which nothing says is one.
    let three = folded_and_flat() + &view(80, "design", "fixture");
    assert_eq!(told(&states(&three, &[20, 40, 80], &[])), [("folded", Some(2), true), ("fixture", None, true), ("flat pattern", Some(1), false)]);
    // It is a part of its own: what an assembly places of the one says nothing of the other.
    let apart = |placed: &[u64]| {
        let found = states(&three, &[20, 40, 80], placed);
        found[0].iter().map(|s| (s.definition, s.used, s.apart)).collect::<Vec<_>>()
    };
    assert_eq!(apart(&[]), [(20, true, false), (80, true, true), (40, false, false)]);
    assert_eq!(apart(&[80]), apart(&[]));
    assert_eq!(apart(&[40]), [(80, true, true), (40, true, false), (20, false, false)]);
    // Without the steps nothing says which of two unmarked views the marked one is a state of.
    let unsaid = states(&three.replace("process state", "other"), &[20, 40, 80], &[]);
    assert_eq!(
        unsaid[0].iter().map(|s| (s.definition, s.used, s.apart)).collect::<Vec<_>>(),
        [(20, true, false), (80, true, false), (40, false, false)]
    );
}

/// The mark alone does not make two parts one: they need the same part number and revision.
#[test]
fn another_revision_or_part_is_no_state() {
    let other = folded_and_flat().replace("'flat','',#11", "'flat','',#13") + "#13=PRODUCT_DEFINITION_FORMATION('B','',#10);\n";
    assert_eq!(states(&other, &[20, 40], &[]), Vec::<States>::new());
    // A view with no body, one the reader does not bring in as a part, and none of a revision.
    let empty = folded_and_flat().replace("'folded',(#22)", "'folded',()");
    assert_eq!(states(&empty, &[20, 40], &[]), Vec::<States>::new());
    assert_eq!(states(&folded_and_flat(), &[40], &[]), Vec::<States>::new());
    assert_eq!(states(&folded_and_flat().replace("#11,$", "$,$"), &[20, 40, 99], &[]), Vec::<States>::new());
}

/// The first field that tells the states apart names them.
#[test]
fn a_state_is_named_from_what_tells_it_apart() {
    let named = |entities: String| {
        let found = states(&(entities + &marked(40)), &[20, 40], &[]);
        told(&found).into_iter().map(|(name, ..)| name.to_string()).collect::<Vec<_>>()
    };
    assert_eq!(named(view(20, "design", "Bracket") + &view(40, "flat", "Bracket")), ["design", "flat"]);
    assert_eq!(named(view(20, "design", "Bracket") + &view(40, "design", " Blank ")), ["", "Blank"]);
    assert_eq!(named(view(20, "design", "") + &view(40, "design", "")), ["", ""]);
    let bodies = view(20, "design", "").replace("BREP('',#9", "BREP('Folded',#9") + &view(40, "design", "").replace("BREP('',#9", "BREP('Flat',#9");
    assert_eq!(named(bodies), ["Folded", "Flat"]);
}

/// A state can have a mesh of its own beside its exact shape.
#[test]
fn a_state_keeps_its_own_alternative_shapes() {
    let mesh = "#70=TESSELLATED_SOLID('',(),$);\n#71=TESSELLATED_SHAPE_REPRESENTATION('LOD_1',(#70),#5);\n\
         #72=SHAPE_DEFINITION_REPRESENTATION(#41,#71);\n#73=NAME_ATTRIBUTE('alternative shape representation',#72);\n";
    let found = states(&(folded_and_flat() + mesh), &[20, 40], &[]);
    assert_eq!(told(&found), FOLDED_FIRST);
    let shapes: Vec<_> = found[0][1].shapes.iter().map(|s| (s.name.as_str(), s.tessellated)).collect();
    assert_eq!(shapes, [("flat pattern", false), ("LOD_1", true)]);
}

/// A part in more states than any writer gives is read as if none were one.
#[test]
fn a_part_of_too_many_states_names_none() {
    let views = |n: u64| (1..=n).map(|i| i * 100).collect::<Vec<u64>>();
    let file = |n: u64| views(n).iter().map(|d| view(*d, "", &format!("s{d}"))).collect::<String>() + &marked(200);
    assert_eq!(states(&file(64), &views(64), &[])[0].len(), 64);
    assert_eq!(states(&file(65), &views(65), &[]), Vec::<States>::new());
}

/// A state whose shape is spread over more representations than are followed is not known whole, so
/// the views of that part stay parts. Those of another part do not depend on it.
#[test]
fn a_state_of_too_many_representations_names_none() {
    let linked = |n: u64| -> String {
        let one = |i: u64| {
            let before = if i == 0 { 43 } else { 1000 + i - 1 };
            format!("#{0}=SHAPE_REPRESENTATION('',(),#5);\n#{1}=SHAPE_REPRESENTATION_RELATIONSHIP('','',#{before},#{0});\n", 1000 + i, 3000 + i)
        };
        (0..n).map(one).collect()
    };
    assert_eq!(told(&states(&(folded_and_flat() + &linked(1023)), &[20, 40], &[])), FOLDED_FIRST);
    assert_eq!(states(&(folded_and_flat() + &linked(1024)), &[20, 40], &[]), Vec::<States>::new());
    let other = view(120, "design", "folded") + &view(140, "flat", "flat pattern") + &marked(140) + &step(160, 140, 120);
    let other = other.replace(",#11,", ",#13,") + "#13=PRODUCT_DEFINITION_FORMATION('B','',#10);\n";
    let found = states(&(folded_and_flat() + &linked(1024) + &other), &[20, 40, 120, 140], &[]);
    assert_eq!(told(&found), FOLDED_FIRST);
    assert_eq!(found[0][0].definition, 120);
}
