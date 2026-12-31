//! Tessellated solids and shells read from small files written here: a box of 1 × 2 × 3 units,
//! whose triangles, volume and outward directions follow from its corners.

use solidcore_record::Vec3;

use super::{MAX_TRIANGLES, Tessellation, read, shared_beyond, shown_exactly};
use crate::p21::{self, Exchange, Param};
use crate::vec::Vec3Geom as _;

/// The box: its sides as one strip round them (#11), its bottom as a strip through a numbering of
/// its own (#12), its top as a fan (#13), and its corners (#10).
const BOX: &str = "#1=TESSELLATED_SOLID('',(#11,#12,#13),$);\n\
    #10=COORDINATES_LIST('',8,((0.,0.,0.),(1.,0.,0.),(1.,2.,0.),(0.,2.,0.),(0.,0.,3.),(1.,0.,3.),(1.,2.,3.),(0.,2.,3.)));\n\
    #11=COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),((5,1,6,2,7,3,8,4,5,1)),());\n\
    #12=COMPLEX_TRIANGULATED_FACE('',#10,4,(),$,(3,4,2,1),((4,2,3,1)),());\n\
    #13=COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),(),((5,6,7,8)));\n";

fn file(entities: &str) -> Exchange {
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n{entities}ENDSEC;\nEND-ISO-10303-21;\n"
    );
    p21::parse(&text).unwrap()
}

fn corners(t: &Tessellation) -> Vec<[Vec3; 3]> {
    t.triangles.iter().map(|t3| t3.map(|i| t.positions[i as usize])).collect()
}

/// The volume the triangles enclose, positive when they face outwards.
fn signed_volume(t: &Tessellation) -> f64 {
    corners(t).iter().map(|[a, b, c]| a.dot(b.cross(*c)) / 6.0).sum()
}

/// The winding comes from the file alone (nothing here turns a triangle round afterwards), so
/// every triangle of a strip or a fan, an even one too, must face away from the box's middle.
#[test]
fn strips_and_fans_keep_the_files_winding() {
    // The same box with every face a fan, and with every face plain triangles.
    let fans = BOX.replace("((5,1,6,2,7,3,8,4,5,1)),()", "(),((1,2,6,5),(3,4,8,7),(4,1,5,8),(2,3,7,6))").replace("((4,2,3,1)),()", "(),((4,2,1,3))");
    let plain = BOX.replace("#13=COMPLEX_TRIANGULATED_FACE", "#13=TRIANGULATED_FACE").replace("(),(),((5,6,7,8))", "(),((5,6,7),(5,7,8))");
    for text in [BOX, &fans, &plain] {
        let t = read(&file(text), 1, 10.0).unwrap();
        assert!(t.left_out.is_empty(), "{:?}", t.left_out);
        assert_eq!((t.positions.len(), t.triangles.len()), (8, 12));
        // 1 × 2 × 3 centimetres, read in millimetres.
        assert!((signed_volume(&t) - 6000.0).abs() < 1e-9, "{}", signed_volume(&t));
        let middle = Vec3::new(5.0, 10.0, 15.0);
        for [a, b, c] in corners(&t) {
            assert!((b - a).cross(c - a).dot(a - middle) > 0.0, "{a:?} {b:?} {c:?}");
        }
    }
}

/// Two runs joined through repeated points: the triangles of no area between them do not shift
/// which of the later ones are turned.
#[test]
fn a_strip_joined_from_two_keeps_its_winding() {
    // Bottom 1 4 2 3, then top 5 6 8 7, joined by 3 and 5 twice.
    let joined = BOX.replace("(#11,#12,#13)", "(#11,#14)") + "#14=COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),((1,4,2,3,3,5,5,6,8,7)),());\n";
    let t = read(&file(&joined), 1, 1.0).unwrap();
    assert!((signed_volume(&t) - 6.0).abs() < 1e-12, "{}", signed_volume(&t));
}

/// Whatever is wrong with the top, it alone is left out, by its id and with nothing of it kept.
#[test]
fn a_face_that_cannot_be_read_is_left_out_by_its_id() {
    let top = "#13=COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),(),((5,6,7,8)));\n";
    for (broken, why) in [
        ("COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),(),((0,6,7,8)))", "missing vertex"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),(),((5,6,7,-1)))", "missing vertex"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),(),((5,6,7,9)))", "missing vertex"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),(),((5,6,7,999999999999)))", "missing vertex"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),(),((5,6,7.5,8)))", "missing vertex"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,4,(),$,(5,6,7,9),(),((1,2,3,4)))", "missing vertex"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),((5,6,7),(5,6)),())", "at least three"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),(),())", "triangle count"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,8,(),$,(),(5,6,7),())", "triangle count"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,4,(),$,(),(),((1,2,3,4)))", "mapping count"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,-8,(),$,(),(),((5,6,7,8)))", "count"),
        ("COMPLEX_TRIANGULATED_FACE('',#10,2000000,(),$,(),(),((5,6,7,8)))", "count"),
        ("COMPLEX_TRIANGULATED_FACE('',#99,8,(),$,(),(),((5,6,7,8)))", "coordinates"),
        ("COMPLEX_TRIANGULATED_FACE('',#1,8,(),$,(),(),((5,6,7,8)))", "coordinates"),
        ("COMPLEX_TRIANGULATED_FACE('',#14,3,(),$,(),(),((1,2,3)))", "three numbers"),
        ("COMPLEX_TRIANGULATED_FACE('',#15,3,(),$,(),(),((1,2,3)))", "huge"),
        ("COMPLEX_TRIANGULATED_FACE()", "coordinates"),
        ("TRIANGULATED_FACE('',#10,8,(),$,(),((5,6)))", "three indices"),
        ("CUBIC_BEZIER_TRIANGULATED_FACE('',#10,8,(),$,((5,6,7)))", "not supported"),
    ] {
        let lists =
            "#14=COORDINATES_LIST('',3,((0.,0.,9.),(1.,0.,9.),(1.,1.)));\n#15=COORDINATES_LIST('',3,((0.,0.,9.),(1.,0.,9.),(1.,1.,1.E100)));\n";
        let t = read(&file(&BOX.replace(top, &format!("#13={broken};\n{lists}"))), 1, 1.0).unwrap();
        assert_eq!((t.positions.len(), t.triangles.len(), t.left_out.len()), (8, 10, 1), "{broken}");
        assert!(t.left_out[0].starts_with("face #13: ") && t.left_out[0].contains(why), "{broken}: {:?}", t.left_out);
    }
    let gone = read(&file(&BOX.replace(top, "")), 1, 1.0).unwrap();
    assert_eq!(gone.left_out, ["face #13: it is not in the file"]);
    assert!(read(&file(&BOX.replace("(#11,#12,#13)", "()")), 1, 1.0).is_err());
}

/// The triangle limit is the whole item's, however its faces share it out.
#[test]
fn an_item_over_the_triangle_limit_is_refused_whole() {
    let mut ex = file(BOX);
    let top = &mut ex.entities.get_mut(&13).unwrap().records[0].params;
    top[7] = Param::List(vec![Param::List(vec![Param::Int(5); MAX_TRIANGLES])]);
    assert!(read(&ex, 1, 1.0).unwrap_err().contains("triangle count"));
}

/// An edge or a vertex of a tessellated shell only draws a line or a point: it is no missing face.
#[test]
fn edges_and_vertices_are_not_faces_left_out() {
    let lines = "#16=TESSELLATED_EDGE('',#10,$,(1,2));\n#17=TESSELLATED_VERTEX('',#10,$,1);\n";
    let t = read(&file(&(BOX.replace("(#11,#12,#13)", "(#16,#11,#12,#13,#17,#11)") + lines)), 1, 1.0).unwrap();
    assert_eq!((t.triangles.len(), t.left_out.len()), (12, 0));
}

/// A tessellation shows an exact body when it, or every one of its faces, is linked to a B-rep
/// that a representation of the file lists. It names that body's solid and shell.
#[test]
fn a_tessellation_linked_to_a_listed_solid_shows_it() {
    let brep = "#20=MANIFOLD_SOLID_BREP('',#21);\n#21=CLOSED_SHELL('',(#22));\n#22=ADVANCED_FACE('',(),#23,.T.);\n#23=PLANE('',#24);\n";
    let shows = |text: &str, listed: &[u64]| {
        let shown = shown_exactly(&file(&(text.to_string() + brep)), &[1], listed.iter().copied());
        let Some(bodies) = shown.items.get(&1) else {
            assert!(shown.items.is_empty(), "{shown:?}");
            return false;
        };
        assert_eq!((bodies.as_slice(), shown.bodies[&20].as_slice()), (&[20][..], &[20, 21][..]));
        true
    };
    let solid = BOX.replace("(#11,#12,#13),$", "(#11,#12,#13),#20");
    let shell = BOX.replace("SOLID('',(#11,#12,#13),$", "SHELL('',(#11,#12,#13),#21");
    let one_face = BOX.replace("#11=COMPLEX_TRIANGULATED_FACE('',#10,8,(),$", "#11=COMPLEX_TRIANGULATED_FACE('',#10,8,(),#22");
    // The two faces without a link are in no exact body: nothing of the item is left out.
    assert!(!shows(&one_face, &[20]));
    let faces = one_face
        .replace(",$,(3,4,2,1)", ",#22,(3,4,2,1)")
        .replace("#13=COMPLEX_TRIANGULATED_FACE('',#10,8,(),$", "#13=COMPLEX_TRIANGULATED_FACE('',#10,8,(),#22");
    assert_eq!(faces.matches(",#22,").count(), 3, "{faces}");
    for text in [&solid, &shell, &faces] {
        assert!(shows(text, &[20]), "{text}");
        // The B-rep is in no representation, so only the triangles come in.
        assert!(!shows(text, &[]), "{text}");
    }
    assert!(!shows(BOX, &[20]));
    // A face linked to a surface alone has no exact body.
    assert!(!shows(&faces.replace("#22,(),((5", "#23,(),((5"), &[20]));
}

/// Solids that list the same faces each keep a mesh of their own: what they share is counted, the
/// first one's own faces are not, and the ones past the limit are named.
#[test]
fn faces_that_several_solids_list_are_counted() {
    // The box has 12 triangles: 8 round it, 2 below and 2 above.
    let more = "#2=TESSELLATED_SOLID('',(#11,#12,#13),$);\n#3=TESSELLATED_SHELL('',(#13,#13),$);\n#4=TESSELLATED_SHELL('',(#11),$);\n";
    let ex = file(&(BOX.to_string() + more));
    let items = [1, 2, 3, 4];
    assert!(shared_beyond(&ex, &items, 22).is_empty());
    assert_eq!(shared_beyond(&ex, &items, 21), [4]);
    assert_eq!(shared_beyond(&ex, &items, 11), [2]);
    // Nothing is shared: no limit applies.
    assert!(shared_beyond(&ex, &[1], 0).is_empty());
}

/// One plain face, so its triangle numbers also index the shell's triangles. Only the test
/// follows the AP242 pair record. The reader supplies the corners before any mesh repair.
fn read_triangle_pair(points: [Vec3; 4], triangles: &str) -> [[Vec3; 3]; 2] {
    let schema = solidcore_record::step::protocol::Ap242Edition::Fourth.schema();
    let coordinates = points.map(|p| format!("({:?},{:?},{:?})", p.x, p.y, p.z)).join(",");
    let text = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('pair','',(''),(''),'','','');\n\
         FILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n\
         #1=TESSELLATED_SHELL('',(#2),$);\n\
         #2=TRIANGULATED_FACE('',#3,4,(),$,(),({triangles}));\n\
         #3=COORDINATES_LIST('',4,({coordinates}));\n\
         #4=ADJACENT_TRIANGLE_PAIR('',1,#2,2);\nENDSEC;\nEND-ISO-10303-21;\n"
    );
    let ex = p21::parse(&text).unwrap();
    let pair = ex.get(4).unwrap().record("ADJACENT_TRIANGLE_PAIR").unwrap();
    let [_, Param::Int(first), Param::Ref(face), Param::Int(second)] = pair else { panic!("{pair:?}") };
    assert_eq!(*face, 2);
    let mesh = read(&ex, 1, 1.0).unwrap();
    assert!(mesh.left_out.is_empty(), "{:?}", mesh.left_out);
    assert_eq!((mesh.positions.len(), mesh.triangles.len()), (4, 2));
    let rows = corners(&mesh);
    [*first, *second].map(|id| rows[usize::try_from(id - 1).unwrap()])
}

/// On a 10 mm square, ABC traverses the diagonal C to A. A fold keeps the opposite
/// traversal on the second triangle. Reversing its winding makes the two agree.
#[test]
fn a_fold_and_reversed_winding_stay_distinct_after_reindexing() {
    let a = Vec3::new(0.0, 0.0, 0.0);
    let b = Vec3::new(10.0, 0.0, 0.0);
    let c = Vec3::new(10.0, 10.0, 0.0);
    let d = Vec3::new(0.0, 10.0, 0.0);
    // D is sqrt(50) from AC. At 60 degrees its in-plane offset halves and its height is sqrt(50 * 3/4).
    let folded = Vec3::new(2.5, 7.5, 37.5_f64.sqrt());
    for (fourth, indices, reordered, fold) in [
        (d, "(1,2,3),(1,3,4)", "(3,4,2),(3,2,1)", Some((0.0, false))),
        (folded, "(1,2,3),(1,3,4)", "(3,4,2),(3,2,1)", Some((60.0, true))),
        (d, "(1,2,3),(3,1,4)", "(3,4,2),(2,3,1)", None),
    ] {
        let pair = read_triangle_pair([a, b, c, fourth], indices);
        assert_eq!(read_triangle_pair([fourth, c, a, b], reordered), pair);
        let [first, [start, end, tip]] = pair;
        assert_eq!(first, [a, b, c]);
        assert_eq!(tip, fourth);
        let [left, right] = pair.map(|[p, q, r]| (q - p).cross(r - p));
        for normal in [left, right] {
            let area = normal.len() / 2.0;
            assert!((area - 50.0).abs() < 1e-12, "{area} mm² for {pair:?}");
        }
        if let Some((expected, exceeds_threshold)) = fold {
            assert_eq!([start, end], [a, c]);
            let angle = solidcore::math::det::atan2(left.cross(right).len(), left.dot(right)).to_degrees();
            assert!((angle - expected).abs() < 1e-12, "{angle} degrees");
            assert_eq!(angle > 30.0, exceeds_threshold);
        } else {
            assert_eq!([start, end], [c, a]);
            assert!(left.dot(right) < 0.0);
        }
    }

    // The same face and triangle numbers on a new split now identify BD, not AC.
    let other = read_triangle_pair([a, b, c, d], "(2,3,4),(2,4,1)");
    assert_eq!(other, [[b, c, d], [b, d, a]]);
}
