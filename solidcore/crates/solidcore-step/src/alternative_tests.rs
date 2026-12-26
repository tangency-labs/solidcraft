//! The shapes of a part, read from small files written here in the form of the CAx-IF recommended
//! practices for alternative shapes (section 5). Only the entity types of the items matter, so
//! the solids and meshes are empty.

use super::{Part, read};
use crate::p21;

/// A part (`PRODUCT_DEFINITION` #12, its shape #13) with an exact shape #30 of solid #20, given by
/// #31, and a mesh `LOD_1` #40 of tessellated solid #25, given by #41; then `entities`.
fn part(entities: &str) -> Vec<Part> {
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n\
         #12=PRODUCT_DEFINITION('design','',#11,$);\n#13=PRODUCT_DEFINITION_SHAPE('','',#12);\n\
         #20=MANIFOLD_SOLID_BREP('',#21);\n#25=TESSELLATED_SOLID('',(),$);\n\
         #30=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#20),#5);\n#31=SHAPE_DEFINITION_REPRESENTATION(#13,#30);\n\
         #40=TESSELLATED_SHAPE_REPRESENTATION('LOD_1',(#25),#5);\n#41=SHAPE_DEFINITION_REPRESENTATION(#13,#40);\n\
         {entities}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    read(&p21::parse(&text).unwrap())
}

/// Each shape as (name, mesh, used), in order.
fn shapes(part: &Part) -> Vec<(&str, bool, bool)> {
    part.shapes.iter().map(|s| (s.name.as_str(), s.tessellated, s.used)).collect()
}

/// The items left out of a part with the shapes that are not used.
fn left_out(part: &Part) -> Vec<u64> {
    part.left_out(|i| part.shapes[i].used)
}

const MESH_IS_ALTERNATIVE: &str = "#42=NAME_ATTRIBUTE('alternative shape representation',#41);\n";

#[test]
fn a_named_alternative_is_left_out() {
    let parts = part(MESH_IS_ALTERNATIVE);
    assert_eq!(parts.len(), 1);
    assert_eq!((parts[0].definition, left_out(&parts[0]).as_slice()), (12, &[25][..]));
    assert_eq!(shapes(&parts[0]), [("", false, true), ("LOD_1", true, false)]);
}

/// The exact shape stands for the part even where the file names it as the alternative.
#[test]
fn exact_geometry_stands_before_a_mesh_that_is_the_main_shape() {
    let parts = part("#42=NAME_ATTRIBUTE('Alternative Shape Representation ',#31);\n");
    assert_eq!(left_out(&parts[0]), [25]);
    assert_eq!(shapes(&parts[0]), [("", false, true), ("LOD_1", true, false)]);
    assert!(parts[0].shapes[0].alternative && !parts[0].shapes[1].alternative);
}

/// Of meshes only, the main one is read, wherever the file puts it.
#[test]
fn of_several_meshes_the_main_one_is_used() {
    // A second part, whose first mesh by id is the alternative.
    let parts = part(
        "#52=PRODUCT_DEFINITION('design','',#11,$);\n#53=PRODUCT_DEFINITION_SHAPE('','',#52);\n\
         #60=TESSELLATED_SOLID('',(),$);\n#61=TESSELLATED_SHELL('',(),$);\n\
         #62=TESSELLATED_SHAPE_REPRESENTATION('LOD_2',(#60),#5);\n#63=TESSELLATED_SHAPE_REPRESENTATION('LOD_0',(#61),#5);\n\
         #64=SHAPE_DEFINITION_REPRESENTATION(#53,#62);\n#65=SHAPE_DEFINITION_REPRESENTATION(#53,#63);\n\
         #66=NAME_ATTRIBUTE('alternative shape representation',#64);\n",
    );
    assert_eq!(parts.len(), 1, "the part with no named alternative is not listed");
    assert_eq!((parts[0].definition, left_out(&parts[0]).as_slice()), (52, &[60][..]));
    assert_eq!(shapes(&parts[0]), [("LOD_0", true, true), ("LOD_2", true, false)]);
}

/// Edition 1's mesh: the part's shape is a plain representation, and a relationship links it to
/// the tessellated one. A link between two shapes of the part does not make them one.
#[test]
fn a_shape_is_followed_through_plain_links_and_mapped_items() {
    let parts = part(
        "#42=NAME_ATTRIBUTE('alternative shape representation',#73);\n\
         #70=TESSELLATED_SHELL('',(),$);\n#71=TESSELLATED_SHAPE_REPRESENTATION('',(#70),#5);\n\
         #72=SHAPE_REPRESENTATION('LOD_2',(#80),#5);\n#73=SHAPE_DEFINITION_REPRESENTATION(#13,#72);\n\
         #74=SHAPE_REPRESENTATION_RELATIONSHIP('','',#72,#71);\n#75=SHAPE_REPRESENTATION_RELATIONSHIP('','',#30,#72);\n\
         #80=MAPPED_ITEM('',#81,#82);\n#81=REPRESENTATION_MAP(#82,#83);\n\
         #83=TESSELLATED_SHAPE_REPRESENTATION('',(#84),#5);\n#84=TRIANGULATED_SURFACE_SET('',#85,0,(),$,());\n",
    );
    // #40 has no name attribute here, so it stays a main shape beside the exact one.
    assert_eq!(shapes(&parts[0]), [("", false, true), ("LOD_1", true, true), ("LOD_2", true, false)]);
    let mut left_out = left_out(&parts[0]);
    left_out.sort();
    assert_eq!(left_out, [70, 84]);
}

/// An attribute that names no shape of a part changes nothing: missing, dangling, of another
/// entity, of another name, with no name at all, or of the attribute itself.
#[test]
fn a_broken_name_attribute_is_not_read() {
    for attribute in [
        "",
        "#42=NAME_ATTRIBUTE('alternative shape representation',$);\n",
        "#42=NAME_ATTRIBUTE('alternative shape representation');\n",
        "#42=NAME_ATTRIBUTE();\n",
        "#42=NAME_ATTRIBUTE('alternative shape representation',#99);\n",
        "#42=NAME_ATTRIBUTE('alternative shape representation',#40);\n",
        "#42=NAME_ATTRIBUTE('alternative shape representation',#42);\n",
        "#42=NAME_ATTRIBUTE('alternative shape representation','LOD_1');\n",
        "#42=NAME_ATTRIBUTE('shape',#41);\n",
        "#42=NAME_ATTRIBUTE($,#41);\n",
        // Of a shape that names no part, or no representation.
        "#42=NAME_ATTRIBUTE('alternative shape representation',#43);\n#43=SHAPE_DEFINITION_REPRESENTATION(#99,#40);\n",
        "#42=NAME_ATTRIBUTE('alternative shape representation',#43);\n#43=SHAPE_DEFINITION_REPRESENTATION(#13,$);\n",
    ] {
        assert_eq!(part(attribute), [], "{attribute}");
    }
}

/// A shape named as an alternative of itself: the part's only shape, or its main shape given
/// again with the name.
#[test]
fn a_shape_is_no_alternative_of_itself() {
    let own = "#52=PRODUCT_DEFINITION('design','',#11,$);\n#53=PRODUCT_DEFINITION_SHAPE('','',#52);\n#60=MANIFOLD_SOLID_BREP('',#21);\n\
         #61=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#60),#5);\n#62=SHAPE_DEFINITION_REPRESENTATION(#53,#61);\n";
    assert_eq!(part(&format!("{own}#63=NAME_ATTRIBUTE('alternative shape representation',#62);\n")), []);
    let again = "#64=SHAPE_DEFINITION_REPRESENTATION(#53,#61);\n#65=NAME_ATTRIBUTE('alternative shape representation',#64);\n";
    assert_eq!(part(&format!("{own}{again}")), []);
    // Another representation of the same solid: listed, but nothing is left out.
    let same = "#64=ADVANCED_BREP_SHAPE_REPRESENTATION('again',(#60),#5);\n#65=SHAPE_DEFINITION_REPRESENTATION(#53,#64);\n\
         #66=NAME_ATTRIBUTE('alternative shape representation',#65);\n";
    let parts = part(&format!("{own}{same}"));
    assert_eq!((parts.len(), left_out(&parts[0]).len()), (1, 0));
}

/// Every shape named as an alternative, so none is the main one: one still stands for the part.
#[test]
fn one_shape_is_used_where_all_are_alternatives() {
    let parts = part(&format!("{MESH_IS_ALTERNATIVE}#43=NAME_ATTRIBUTE('alternative shape representation',#31);\n"));
    assert_eq!((shapes(&parts[0]), left_out(&parts[0]).as_slice()), (vec![("", false, true), ("LOD_1", true, false)], &[25][..]));
}

/// A part with more shapes than any writer gives is read as if none were an alternative.
#[test]
fn a_part_of_too_many_shapes_names_no_alternatives() {
    let more = |n: u64| -> String {
        let shape = |i| {
            format!("#{}=TESSELLATED_SHAPE_REPRESENTATION('',(#25),#5);\n#{}=SHAPE_DEFINITION_REPRESENTATION(#13,#{});\n", 100 + i, 300 + i, 100 + i)
        };
        (0..n).map(shape).collect()
    };
    // The exact shape and `LOD_1` are two more.
    assert_eq!(part(&(more(62) + MESH_IS_ALTERNATIVE))[0].shapes.len(), 64);
    assert_eq!(part(&(more(63) + MESH_IS_ALTERNATIVE)), []);
}

/// A shape spread over more representations than are followed is not known whole: leaving out the
/// part of it that is known would bring in the rest beside the exact shape. The file is read as if
/// it named no alternatives of that part. Linked one to the next, and each mapped by the one before.
#[test]
fn a_shape_of_too_many_representations_names_no_alternatives() {
    let linked = |n: u64| -> String {
        let one = |i: u64| {
            let before = if i == 0 { 40 } else { 1000 + i - 1 };
            format!(
                "#{0}=TESSELLATED_SHAPE_REPRESENTATION('',(#{1}),#5);\n#{1}=TESSELLATED_SOLID('',(),$);\n#{2}=SHAPE_REPRESENTATION_RELATIONSHIP('','',#{before},#{0});\n",
                1000 + i,
                3000 + i,
                5000 + i
            )
        };
        (0..n).map(one).collect()
    };
    let mapped = |n: u64| -> String {
        let one = |i: u64| {
            let next = if i + 1 < n { format!(",#{}", 5000 + i + 1) } else { String::new() };
            format!(
                "#{0}=TESSELLATED_SHAPE_REPRESENTATION('',(#{1}{next}),#5);\n#{1}=TESSELLATED_SOLID('',(),$);\n#{2}=MAPPED_ITEM('',#{3},#6);\n#{3}=REPRESENTATION_MAP(#6,#{0});\n",
                1000 + i,
                3000 + i,
                5000 + i,
                7000 + i
            )
        };
        let first = "#45=TESSELLATED_SHAPE_REPRESENTATION('',(#5000),#5);\n#46=SHAPE_REPRESENTATION_RELATIONSHIP('','',#40,#45);\n";
        first.to_string() + &(0..n).map(one).collect::<String>()
    };
    // The shape's own representation, and the one that maps the first of the others, are more.
    for (whole, cut) in [(linked(1023), linked(1024)), (mapped(1022), mapped(1023))] {
        let parts = part(&(whole.clone() + MESH_IS_ALTERNATIVE));
        assert_eq!(left_out(&parts[0]).len(), 1 + whole.matches("=TESSELLATED_SOLID(").count());
        assert_eq!(part(&(cut + MESH_IS_ALTERNATIVE)), []);
    }
}

/// A mesh that is another part's own shape is still only an alternative of this one: what is left
/// out is said for each part, not for the file.
#[test]
fn an_item_another_part_uses_is_left_out_of_this_one() {
    let parts = part(&format!(
        "{MESH_IS_ALTERNATIVE}#52=PRODUCT_DEFINITION('design','',#11,$);\n#53=PRODUCT_DEFINITION_SHAPE('','',#52);\n\
         #60=TESSELLATED_SHAPE_REPRESENTATION('',(#25),#5);\n#61=SHAPE_DEFINITION_REPRESENTATION(#53,#60);\n"
    ));
    assert_eq!((parts.len(), left_out(&parts[0]).as_slice()), (1, &[25][..]));
    assert_eq!(shapes(&parts[0]), [("", false, true), ("LOD_1", true, false)]);
}
