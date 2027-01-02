use super::*;
use cad_values::Vec3;
use serde_json::json;

#[test]
fn piece_names_parse_into_stem_and_bounding_faces() {
    use crate::naming::{parent_piece, strip_edge_piece, strip_piece};
    use crate::piece_names::piece_parts;
    assert_eq!(strip_piece("F2:top#[F2:side:l4,F4:side:l4]"), "F2:top");
    assert_eq!(strip_piece("F2:top#[a]#[b]"), "F2:top");
    assert_eq!(parent_piece("F2:top#[a]#[b]"), Some("F2:top#[a]"));
    assert_eq!(strip_piece("F2:top#[a]#2"), "F2:top");
    assert_eq!(strip_piece("F2:top#2"), "F2:top", "an older design's numbered piece");
    assert_eq!(strip_piece("F2:top"), "F2:top");
    assert_eq!(parent_piece("F2:top"), None);
    assert_eq!(piece_parts("F2:top#[F2:side:l4,F5:blend:A#[x,y]|B]"), Some(("F2:top", vec!["F2:side:l4", "F5:blend:A#[x,y]|B"])));
    assert_eq!(piece_parts("F2:top#[]"), Some(("F2:top", vec![])));
    assert_eq!(strip_edge_piece("F2:side:l2|F2:top#[F4:side:l2]~2"), "F2:side:l2|F2:top");
    assert_eq!(strip_edge_piece("F2:side:l2#1|F2:top#2"), "F2:side:l2|F2:top");
    // Hostile names never panic and are their own stems.
    for n in ["", "#", "#[", "]", "a#[", "a]", "#[]", "a#[b", "x#[[]]]", "é#[ü]", "#1", "a#[b]#", "~", "a~"] {
        let _ = (strip_piece(n), parent_piece(n), piece_parts(n), strip_edge_piece(n));
    }
    assert_eq!(strip_piece("#[]"), "#[]");
}

/// The pieces a Split Face or a Fold makes had names told by the rims around them, and are told by
/// their side of the cut now: those rims are no earlier name of a converted sheet's rim (#42684).
#[test]
fn a_cut_pieces_neighbours_are_no_rim_by_the_bend() {
    let piece = "F2:top#[F3:end0:F1:-y]";
    assert!(names_rim_by_bend(piece, "F2:top#[F3:side(F1:+x|F1:-y)]"));
    assert!(!names_rim_by_bend(piece, "F2:top:split:1"));
    assert!(!names_rim_by_bend(piece, "F2:top:fold:3"));
    assert!(names_rim_by_bend("F3:far:F1:-y", "F3:side(F1:+z|F1:-y)"));
}

fn named(names: &[&str]) -> Vec<Named> {
    names.iter().map(|n| Named { name: n.to_string(), verified: true, ..Named::default() }).collect()
}

#[test]
fn sphere_pieces_keep_their_bounds_without_renaming_their_neighbours() {
    let mut faces = named(&["F1:top", "F1:top", "F2:side", "F2:side", "F1:bottom", "F3:side"]);
    for sphere in &mut faces[2..4] {
        sphere.synonyms.push("F2:sphere".into());
    }
    // One top piece touches the sphere, the other a cylinder, also named "side".
    let names = qualify(faces, &[(0, 2), (1, 5), (3, 4)]);
    assert_eq!(names.faces[0], "F1:top");
    assert_eq!(names.faces[1], "F1:top#[F3:side]");
    assert_eq!(names.faces[2], "F2:side#[F1:top]");
    assert_eq!(names.faces[3], "F2:side#[F1:bottom]");
    assert!(names.verified(2) && names.verified(3));
}

#[test]
fn pieces_are_told_apart_by_the_faces_only_they_touch() {
    // A top face cut in two by a slot: each piece touches the front and back walls (common),
    // its own end wall and its own slot wall.
    let faces = named(&["top", "top", "front", "back", "left", "right", "slot:a", "slot:b"]);
    let adjacent = [(0, 2), (0, 3), (0, 4), (0, 6), (1, 2), (1, 3), (1, 5), (1, 7)];
    let names = qualify(faces, &adjacent);
    assert_eq!(names.faces[0], "top#[left,slot:a]");
    assert_eq!(names.faces[1], "top#[right,slot:b]");
    assert!(names.verified(0) && names.verified(1));
    // A stored name finds its piece, though the faces around it have changed since.
    assert_eq!(matches(&names, 0, "top#[left]"), Some(Match::Piece));
    assert_eq!(matches(&names, 1, "top#[left]"), Some(Match::Stem));
    assert_eq!(matches(&names, 0, "top"), Some(Match::Piece), "a piece of the named face");
    assert_eq!(matches(&names, 0, "top#[left,slot:a]"), Some(Match::Exact));
    assert_eq!(matches(&names, 2, "top"), None);
}

/// A pattern's copy names its faces after the original's with the instance after them
/// (`…@F9.1`, after any qualifier): a stored piece name of a copy finds its piece as the
/// original's does, in that copy only.
#[test]
fn a_pattern_copys_piece_names_match_as_the_originals_do() {
    let faces = named(&["top#[left,slot:a]@F9.1", "top#[right,slot:b]@F9.1", "front@F9.1", "top#[left,slot:a]@F9.2", "top#[left,slot:a]"]);
    let names = qualify(faces, &[]);
    // The faces around the piece have changed since the name was stored (other slot walls).
    let stored = "top#[left,slot:c]@F9.1";
    assert_eq!(matches(&names, 0, stored), Some(Match::Stem));
    assert_eq!(matches(&names, 1, stored), Some(Match::Stem));
    assert_eq!(matches(&names, 2, stored), None);
    assert_eq!(matches(&names, 3, stored), None, "another copy");
    assert_eq!(matches(&names, 4, stored), None, "the original");
    assert_eq!(matches(&names, 0, "top@F9.1"), Some(Match::Piece), "a piece of the copy's face");
    assert_eq!(matches(&names, 0, "top#[left,slot:a]@F9.1"), Some(Match::Exact));
    // A copy's face split after it was copied has its instance before the qualifier (#41120).
    let split = qualify(named(&["top@F9.1#[left]", "top@F9.1#[right]", "top@F9.2#[left]", "top#[left]"]), &[]);
    for (name, found) in [("top@F9.1", [true, true, false, false]), ("top@F9.2", [false, false, true, false]), ("top", [false, false, false, true])] {
        for (face, found) in found.into_iter().enumerate() {
            assert_eq!(matches(&split, face, name), found.then_some(Match::Piece), "{name}, face {face}");
        }
        // The index saved colors are looked up in finds the same pieces, joined or not.
        let expected: Vec<usize> = (0..found.len()).filter(|face| found[*face]).collect();
        let lookup = crate::name_lookup::FaceNameLookup::new(&split);
        assert_eq!(lookup.look_faces(name, found.len()), expected, "{name}");
        assert_eq!(lookup.matching_faces(name, found.len()), expected, "{name}");
    }
    let whole = qualify(named(&["top@F9.1", "top@F9.2", "top"]), &[]);
    assert_eq!([0, 1, 2].map(|face| matches(&whole, face, "top@F9.1#[left]")), [Some(Match::Stem), None, None]);
    // Copies of copies carry one instance after another.
    let names = qualify(named(&["top#[left]@F9.1@F12.2", "top#[left]@F9.1@F12.1"]), &[]);
    assert_eq!(matches(&names, 0, "top#[slot:c]@F9.1@F12.2"), Some(Match::Stem));
    assert_eq!(matches(&names, 1, "top#[slot:c]@F9.1@F12.2"), None);
    // Hostile suffixes never panic.
    for n in ["@", "@F", "@F.", "@F1.", "a@F1.1@", "a#[b]@F1.1]", "@F1.1"] {
        let _ = matches(&names, 0, n);
    }
}

#[test]
fn pieces_nothing_tells_apart_are_numbered_and_unverified() {
    let faces = named(&["top", "top", "ring"]);
    let names = qualify(faces, &[(0, 2), (1, 2)]);
    assert_eq!(names.faces[0], "top#1");
    assert_eq!(names.faces[1], "top#2");
    assert!(!names.verified(0) && !names.verified(1));
}

/// #7990, change 4: pieces nothing around them tells apart, whose feature says where each
/// starts along its definition (a hole's wall's halves along its sketch circle), are numbered in
/// that order, whatever order the faces come in, and the names are exact. Where two would share a
/// place the order says nothing, and they are numbered as before.
#[test]
fn pieces_are_numbered_along_their_definition_where_the_feature_says() {
    let ranked = |order: [usize; 2]| {
        let mut faces = named(&["F3:side:c1", "F3:side:c1", "F1:top"]);
        for (face, place) in faces.iter_mut().zip(order) {
            face.ordinal = Some(place);
        }
        qualify(faces, &[(0, 2), (1, 2)])
    };
    let names = ranked([2, 1]);
    assert_eq!((names.faces[0].as_str(), names.faces[1].as_str()), ("F3:side:c1#2", "F3:side:c1#1"));
    assert!(names.verified(0) && names.verified(1));
    let names = ranked([1, 2]);
    assert_eq!((names.faces[0].as_str(), names.faces[1].as_str()), ("F3:side:c1#1", "F3:side:c1#2"));
    let names = ranked([1, 1]);
    assert!(!names.verified(0) && !names.verified(1));
}

/// #5860: a piece of a split face that is split again must not stack another qualifier on
/// its name: the name grew with every split (728 characters after eleven splits).
#[test]
fn a_piece_split_again_does_not_grow_its_name() {
    // A face split in two: the pieces are told apart by the walls only they touch.
    let first = qualify(named(&["top", "top", "wall:a", "wall:b"]), &[(0, 2), (1, 3)]);
    assert_eq!(first.faces[0], "top#[wall:a]");
    assert_eq!(first.faces[1], "top#[wall:b]");
    // The piece that touches wall:a is split again, and again: its name lists the walls
    // around it, not the qualifiers of the pieces it came from.
    let mut piece = first.faces[0].clone();
    for _ in 0..10 {
        let names = qualify(named(&[piece.as_str(), piece.as_str(), "wall:a", "wall:b"]), &[(0, 2), (1, 3)]);
        piece = names.faces[0].clone();
    }
    assert_eq!(piece, "top#[wall:a]");
}

/// A name has to stay within the length a command accepts for a face name (512 bytes), or
/// the face could not be named again.
#[test]
fn a_piece_with_many_faces_around_it_keeps_a_name_that_can_be_used() {
    let around: Vec<String> = (0..80).map(|i| format!("F{i}:blend:face:{i}")).collect();
    let mut faces: Vec<&str> = vec!["top", "top"];
    faces.extend(around.iter().map(String::as_str));
    // Each piece touches forty faces of its own: none of them tells the pieces apart.
    let adjacent: Vec<(usize, usize)> = (2..42).map(|i| (0, i)).chain((42..82).map(|i| (1, i))).collect();
    let names = qualify(named(&faces), &adjacent);
    assert!(names.faces.iter().all(|n| n.len() <= 512), "{:?}", names.faces);
    assert_ne!(names.faces[0], names.faces[1], "the pieces are still told apart");
}

/// A name saved in the older form (`F5:blend:F2:+x|F2:+z`) names the same face as today's
/// `F5:blend(F2:+x|F2:+z)`, so a stored name still finds the face, its piece and its stem.
#[test]
fn a_name_in_the_older_form_still_finds_the_face_it_names() {
    let names = qualify(named(&["F5:blend(F2:+x|F2:+z)#[F6:-y]", "F2:+x", "F2:+z"]), &[]);
    // The face is a piece of the blend face the stored name names.
    assert_eq!(matches(&names, 0, "F5:blend:F2:+x|F2:+z"), Some(Match::Piece), "the older form names the same face");
    assert_eq!(matches(&names, 0, "F5:blend(F2:+x|F2:+z)"), Some(Match::Piece), "the current form as well");
    // Another face of the design is not that face.
    assert_eq!(matches(&names, 1, "F5:blend:F2:+x|F2:+z"), None);
    // The inner face of an older design is found as well.
    let names = qualify(named(&["F3:inner(F2:top)#[F4:-y]", "F2:top"]), &[]);
    assert_eq!(matches(&names, 0, "F3:inner:F2:top"), Some(Match::Piece), "the older form names the same face");
    assert_eq!(matches(&names, 1, "F3:inner:F2:top"), None);
}

/// A blend whose edge's second side was split after the design was saved names that piece inside
/// its parentheses (`F5:blend(F2:+x|F2:+z#[F6:-y])`); the older form wrote that qualifier at the
/// end (`F5:blend:F2:+x|F2:+z#[F6:-y]`), where it made the face a piece of the blend of the whole
/// sides. A name saved as that blend (`F5:blend:F2:+x|F2:+z`) still finds it, and only it (#14977).
#[test]
fn a_name_in_the_older_form_finds_the_blend_of_a_side_split_since() {
    let names = qualify(named(&["F5:blend(F2:+x|F2:+z#[F6:-y])", "F2:+x", "F2:+z#[F6:-y]", "F5:blend(F2:+x|F2:+y)"]), &[]);
    assert_eq!(matches(&names, 0, "F5:blend:F2:+x|F2:+z"), Some(Match::Piece), "the older form names the blend it was");
    assert_eq!(matches(&names, 0, "F5:blend(F2:+x|F2:+z)"), Some(Match::Piece), "the current form as well");
    // The blend of another edge, and another feature's blend, are not that face.
    assert_eq!(matches(&names, 3, "F5:blend:F2:+x|F2:+z"), None);
    assert_eq!(matches(&names, 0, "F7:blend:F2:+x|F2:+z"), None);
    // A qualifier on the edge's first side was never at the end of the older form's name: the
    // name finds no more than it did then.
    let names = qualify(named(&["F5:blend(F2:+x#[F6:-y]|F2:+z)", "F2:+x#[F6:-y]", "F2:+z"]), &[]);
    assert_eq!(matches(&names, 0, "F5:blend:F2:+x|F2:+z"), None);
}

/// A blend saved before a side of its edge was in pieces is found as the one blend beside a piece of
/// that side, whichever side it is and however deep it is in the name (#45384). A name that fits a blend
/// on each piece finds both, so its caller takes neither.
#[test]
fn a_blend_is_found_once_either_side_of_its_edge_is_in_pieces() {
    let saved = "F5:blend(F2:+x#[F6:-y]|F2:+z)";
    let faces = [
        "F5:blend(F2:+x#[F6:-y]|F2:+z#[F7:-y])",
        "F5:blend(F2:+x#[F6:+y]|F2:+z#[F7:-y])",
        "F5:blend(F2:+x#[F6:-y]|F2:-z#[F7:-y])",
        "F8:blend(F2:+x#[F6:-y]|F2:+z#[F7:-y])",
        "F5:blend(F2:+x#[F6:-y]|F2:+z#[F7:-y])@F9.1",
        "F5:blend(F2:+x#[F6:-y]|F2:+z#[F7:-y])@F9.1#[F2:-x]",
        "F5:blend(F2:-y#[F7:-y]|F2:+z#[F6:-y])",
        "F9:blend(F5:blend(F2:-y#[F7:-y]|F2:+z)|F2:-x)",
        "F5:blend(F2:+y#[F6:-x]|F2:-x)",
        "F5:blend(F2:+y#[F6:+x]|F2:-x)",
    ];
    let names = qualify(named(&faces), &[]);
    let found = |saved: &str| crate::split_since::blends(&names, &crate::persistent_name::FaceName::parse(saved).unwrap());
    // Not beside another piece of the first side, nor of another edge or feature, nor on a copy.
    assert_eq!(found(saved), [0], "the second side is in pieces since");
    assert_eq!(found("F5:blend(F2:+x#[F6:-y]|F2:+z)@F9.1"), [4, 5], "on the copy alone");
    assert_eq!(found("F5:blend(F2:-y|F2:+z#[F6:-y])"), [6], "the first side is");
    assert_eq!(found("F5:blend:F2:-y|F2:+z#[F6:-y]"), Vec::<usize>::new(), "the older form's qualifier is the blend's own");
    assert_eq!(found("F9:blend(F5:blend(F2:-y|F2:+z)|F2:-x)"), [7], "a side of the blend it stands beside is");
    assert_eq!(found("F5:blend(F2:+y|F2:-x)"), [8, 9], "a blend on each piece");
    for other in ["F2:+x", "F5:blend(F2:+x#[F6:-x]|F2:+z)", "F5:blend(F2:+z|F2:+x#[F6:-y])", "F5:blend:0", "?"] {
        assert_eq!(found(other), Vec::<usize>::new(), "{other}");
    }
    // The comparison every body is asked with first still says no: a copy with the very face is found.
    assert_eq!(matches(&names, 0, saved), None);
}

/// A shell's inner wall over a piece of a face that an earlier feature split names that piece inside
/// its parentheses (`F4:inner(F1:side#[F1:top])`); the older form wrote the qualifier at the end
/// (`F4:inner:F1:side#[F1:top]`), where it made the wall a piece of the wall over the whole face. A
/// name saved as the wall over the whole face finds each wall over a piece, and only those (#38864).
#[test]
fn a_shell_wall_name_finds_the_walls_over_the_pieces_of_a_face_split_since() {
    let names = qualify(
        named(&[
            "F4:inner(F1:side#[F1:top])",
            "F4:inner(F1:side#[F1:bottom])",
            "F4:inner(F1:side#[F1:top])#[F6:+x]",
            "F1:side#[F1:top]",
            "F4:inner(F2:side)",
            "F1:top",
        ]),
        &[(0, 5)],
    );
    for face in [0, 1, 2] {
        assert_eq!(matches(&names, face, "F4:inner(F1:side)"), Some(Match::Piece), "face {face}");
        assert_eq!(matches(&names, face, "F4:inner:F1:side"), Some(Match::Piece), "face {face} by the older form");
    }
    // The face the wall offsets, the wall over another face, another shell's wall and a copy's
    // wall are not that face.
    assert_eq!(matches(&names, 3, "F4:inner(F1:side)"), None);
    assert_eq!(matches(&names, 4, "F4:inner(F1:side)"), None);
    assert_eq!(matches(&names, 0, "F7:inner(F1:side)"), None);
    assert_eq!(matches(&names, 0, "F4:inner(F1:side)@F9.1"), None);
    // The face index answers as the comparison does.
    let lookup = crate::name_lookup::FaceNameLookup::new(&names);
    assert_eq!(lookup.matching_faces("F4:inner(F1:side)", names.faces.len()), [0, 1, 2]);
}

/// The other way round: a name saved as the wall over a piece (`F4:inner(F1:side#[F1:top])`) finds
/// the wall over the face whole again since, and its pieces, when the faces that told the piece
/// apart still bound it, as a piece of a face whole again does (#38864).
#[test]
fn a_shell_wall_name_over_a_piece_finds_the_wall_over_the_face_whole_again() {
    let names = qualify(named(&["F4:inner(F1:side)", "F1:top", "F1:bottom", "F4:inner(F1:side)#[F6:+x]"]), &[(0, 1), (3, 1)]);
    for face in [0, 3] {
        assert_eq!(matches(&names, face, "F4:inner(F1:side#[F1:top])"), Some(Match::Piece), "face {face}");
        assert_eq!(matches(&names, face, "F4:inner:F1:side#[F1:top]"), Some(Match::Piece), "face {face} by the older form");
        // F1:bottom does not bound it.
        assert_eq!(matches(&names, face, "F4:inner(F1:side#[F1:bottom])"), None, "face {face}");
    }
    assert_eq!(matches(&names, 1, "F4:inner(F1:side#[F1:top])"), None);
    let lookup = crate::name_lookup::FaceNameLookup::new(&names);
    assert_eq!(lookup.matching_faces("F4:inner(F1:side#[F1:top])", names.faces.len()), [0, 3]);
    assert!(lookup.matching_faces("F4:inner(F1:side#[F1:bottom])", names.faces.len()).is_empty());
}

/// A name saved as the wall over a numbered piece (`F4:inner(F1:side#1)`, a piece nothing around it
/// told apart) says nothing about which part of the face it was: whatever its number, it finds no
/// piece of the wall over the face whole again, nor that wall.
#[test]
fn a_shell_wall_name_over_a_numbered_piece_finds_no_wall_over_the_face_whole_again() {
    let pieces = qualify(named(&["F4:inner(F1:side)#[F6:+x]", "F4:inner(F1:side)#[F6:-x]", "F6:+x", "F6:-x"]), &[(0, 2), (1, 3)]);
    let whole = qualify(named(&["F4:inner(F1:side)", "F6:+x"]), &[(0, 1)]);
    for saved in ["F4:inner(F1:side#1)", "F4:inner(F1:side#2)"] {
        for names in [&pieces, &whole] {
            for face in 0..names.faces.len() {
                assert_eq!(matches(names, face, saved), None, "{saved} on {}", names.faces[face]);
            }
            let lookup = crate::name_lookup::FaceNameLookup::new(names);
            assert!(lookup.matching_faces(saved, names.faces.len()).is_empty(), "{saved}");
        }
    }
}

#[test]
fn a_merged_face_takes_the_shared_stem_or_the_first_name_and_answers_to_the_others() {
    let m = merged(named(&["top#[a]", "top#[b]"]), 9).unwrap();
    assert_eq!(m.name, "top");
    assert_eq!(m.aliases, vec!["top#[a]".to_string(), "top#[b]".to_string()]);
    let m = merged(named(&["top#1", "top#2"]), 9).unwrap();
    assert_eq!(m.name, "top", "numbered pieces joined again");
    let m = merged(named(&["F2:top", "F9:top"]), 9).unwrap();
    assert_eq!(m.name, "F2:top");
    assert_eq!(m.aliases, vec!["F9:top".to_string()]);
    let names = qualify(vec![m], &[]);
    assert_eq!(matches(&names, 0, "F9:top"), Some(Match::Alias));
}

/// Two rounds one fillet made, joined into one face by a later feature, come in the kernel's face order, which
/// round-off can turn round (#36546): the name is the first in name order either way, and both
/// names find the face. A third face's name is still an alias.
#[test]
fn two_rounds_of_one_fillet_made_one_face_are_named_the_same_in_either_order() {
    let (a, b, wall) = ("F3:blend(F2:side:l2|F2:side:l3)", "F3:blend(F2:side:l3|F2:side:l4)", "F8:side:a1");
    for order in [[a, b, wall], [b, a, wall]] {
        let m = merged(named(&order), 9).unwrap();
        assert_eq!((m.name.as_str(), m.synonyms.as_slice(), m.aliases.as_slice()), (a, [b.to_string()].as_slice(), [wall.to_string()].as_slice()));
    }
    // A face the fillet itself makes of both (its turn at a corner) keeps the first of its edges'
    // names and only that one, as 0.69.0 saved it: a number on that name (`#2`) finds its face.
    let m = merged(named(&[b, a]), 3).unwrap();
    assert_eq!((m.name.as_str(), m.synonyms.len(), m.aliases.as_slice()), (b, 0, [a.to_string()].as_slice()));
    // The edge it shares with another face, written with the other name: the sides in order again,
    // the number after them.
    let edge = format!("{a}|F8:bottom~2");
    assert_eq!(edge_written_with(&edge, a, b), Some(format!("{b}|F8:bottom~2")));
    assert_eq!(edge_written_with(&edge, "F2:top", b), None);
    // Rounds of two fillets are no twins: the first keeps its name, the other is an alias.
    let other = "F5:blend(F2:side:l1|F2:side:l2)";
    let m = merged(named(&[other, a]), 9).unwrap();
    assert_eq!((m.name.as_str(), m.synonyms.len(), m.aliases.as_slice()), (other, 0, [a.to_string()].as_slice()));
}

/// A round keeps the names it had before its wall was laid out anew (#26530) when it is joined with
/// its twin, as it keeps its own; where both took part of the place of one round, the joined one is
/// still a part. A face joined that is no twin leaves its earlier names behind.
#[test]
fn two_rounds_made_one_face_keep_the_earlier_names_of_both() {
    let (a, b, wall) = ("F3:blend(F2:side:s4|F2:top)", "F3:blend(F2:side:s5|F2:top)", "F8:side:s7");
    let (was_a, was_b, shared) = ("F3:blend(F2:side:s1|F2:top)", "F3:blend(F2:side:s2|F2:top)", "F3:blend(F2:side:s3|F2:top)");
    let mut faces = named(&[b, a, wall]);
    faces[0].earlier = [(was_b.to_string(), true), (shared.to_string(), false)].into();
    faces[1].earlier = [(was_a.to_string(), true), (shared.to_string(), false)].into();
    faces[2].earlier = [("F8:side:s6".to_string(), true)].into();
    let names = qualify(vec![merged(faces, 9).unwrap()], &[]);
    assert_eq!(names.faces[0], a);
    for (saved, level) in [(b, Match::Exact), (was_a, Match::Exact), (was_b, Match::Exact), (shared, Match::Piece), (wall, Match::Alias)] {
        assert_eq!(matches(&names, 0, saved), Some(level), "{saved}");
    }
    assert_eq!(matches(&names, 0, "F8:side:s6"), None);
}

/// Two rounds joined into one face, named after the first and answering to the second.
fn twin_round() -> (Named, &'static str, &'static str) {
    let (a, b) = ("F3:blend(F2:side:l2|F2:side:l3)", "F3:blend(F2:side:l3|F2:side:l4)");
    (merged(named(&[b, a]), 9).unwrap(), a, b)
}

#[test]
fn the_inside_of_a_shell_on_a_merged_round_answers_to_both_its_names() {
    let (round, a, b) = twin_round();
    let inside = inner_face(&round, 9);
    assert_eq!((inside.name.as_str(), inside.synonyms.as_slice()), (format!("F9:inner({a})").as_str(), [format!("F9:inner({b})")].as_slice()));
    let names = qualify(vec![inside], &[]);
    assert_eq!(matches(&names, 0, &format!("F9:inner({b})")), Some(Match::Exact));
    // The edge it shares with another face, by either name.
    let edge = format!("F8:bottom|F9:inner({a})");
    let other = edge_written_with(&edge, &format!("F9:inner({a})"), &format!("F9:inner({b})"));
    assert_eq!(other, Some(format!("F8:bottom|F9:inner({b})")));
    assert!(another_round(&format!("F9:inner({a})"), &format!("F9:inner({b})")));
    assert!(!another_round(&format!("F9:inner({a})"), &format!("F7:inner({b})")));
}

#[test]
fn a_piece_of_a_cut_merged_round_answers_to_both_its_names_and_to_no_other_pieces() {
    let (round, a, b) = twin_round();
    for outside in [round.clone(), inner_face(&round, 9)] {
        let other = outside.synonyms[0].clone();
        let name = outside.name.clone();
        let mut faces = vec![outside.clone(), outside];
        faces.extend(named(&["F8:+x", "F8:-x"]));
        let names = qualify(faces, &[(0, 2), (1, 3)]);
        // The pieces' own names are as before; each also answers to the other round's.
        assert_eq!(names.faces[0], format!("{name}#[F8:+x]"));
        assert_eq!(names.faces[1], format!("{name}#[F8:-x]"));
        assert_eq!(matches(&names, 0, &format!("{other}#[F8:+x]")), Some(Match::Exact), "{a} {b}");
        assert_eq!(matches(&names, 1, &format!("{other}#[F8:-x]")), Some(Match::Exact));
        assert!(matches!(matches(&names, 1, &format!("{other}#[F8:+x]")), None | Some(Match::Stem)));
        // A face beside a piece, told apart by it, is found by the other name too.
        let mut faces = named(&["F1:top", "F1:top", "F8:-x"]);
        faces.push(round.clone());
        let beside = qualify(faces, &[(0, 3), (1, 2)]);
        assert_eq!(beside.faces[0], format!("F1:top#[{a}]"));
        assert_eq!(matches(&beside, 0, &format!("F1:top#[{b}]")), Some(Match::Exact));
        assert_ne!(matches(&beside, 1, &format!("F1:top#[{b}]")), Some(Match::Exact));
    }
    // Pieces joined again: the face still is each round.
    let mut pieces = named(&[&format!("{a}#[F8:+x]"), &format!("{a}#[F8:-x]")]);
    pieces[0].synonyms.push(b.to_string());
    let whole = merged(pieces, 12).unwrap();
    assert_eq!((whole.name.as_str(), whole.synonyms.as_slice()), (a, [b.to_string()].as_slice()));
}

/// A side drawn in two collinear pieces is one face its feature made from both: each piece's role
/// names that very face, a piece of it once it is split. Joined with another feature's face, it
/// keeps them, and the other face's names are aliases only.
#[test]
fn a_face_made_from_several_roles_is_named_by_each_and_keeps_them_when_merged() {
    let side = Named { name: "F2:side:c1".into(), synonyms: vec!["F2:side:c2".into()], verified: true, ..Named::default() };
    let names = qualify(vec![side.clone()], &[]);
    assert_eq!(names.faces[0], "F2:side:c1");
    assert_eq!(matches(&names, 0, "F2:side:c2"), Some(Match::Exact));
    let other = Named { name: "F9:side:a".into(), synonyms: vec!["F9:side:b".into()], verified: true, ..Named::default() };
    let m = merged(vec![side.clone(), other], 9).unwrap();
    assert_eq!((m.name.as_str(), m.synonyms.as_slice()), ("F2:side:c1", ["F2:side:c2".to_string()].as_slice()));
    assert_eq!(m.aliases, vec!["F9:side:a".to_string(), "F9:side:b".to_string()]);
    let names = qualify(vec![m], &[]);
    assert_eq!(matches(&names, 0, "F2:side:c2"), Some(Match::Exact));
    assert_eq!(matches(&names, 0, "F9:side:b"), Some(Match::Alias));
    // Split by a cut: each piece is a piece of what either role names.
    let names = qualify(vec![side.clone(), side, Named { name: "F4:side:x".into(), ..Named::default() }], &[(0, 2)]);
    assert_eq!(names.faces[0], "F2:side:c1#[F4:side:x]");
    assert_eq!(matches(&names, 0, "F2:side:c2"), Some(Match::Piece));
}

/// #3330: a linked design's faces are named after the names that design gave them, so what the
/// name holds must mean nothing else in the assembly, while its pieces stay pieces.
#[test]
fn a_linked_designs_face_names_keep_their_pieces_and_nothing_else() {
    use crate::lineage::link_role;
    let role = |n: &str| link_role(7, n, 0);
    // A whole face is a digest of its name, the same on every build.
    assert_eq!(role("F2:top"), "link:eb25d870dc3c9480");
    assert_ne!(role("F2:side:c0"), role("F3:side:c0"));
    // No feature number, `@`, `|` or `#` of that design is left to be read as one of this design.
    let blend = role("F3:blend:F2:top|F2:side:l4@F5.1");
    assert!(blend.starts_with("link:") && !blend.contains(['@', '|', '#', 'F']), "{blend}");
    // A piece keeps its qualifier, the faces around it named as they are here.
    assert_eq!(role("F2:top#[F2:side:l4,F4:side:l4]#2"), format!("{}#[F7:{},F7:{}]#2", role("F2:top"), role("F2:side:l4"), role("F4:side:l4")));
    assert_eq!(role("F2:top#3"), format!("{}#3", role("F2:top")));
    let nested = format!("F7:{}", role("F2:top#[a]#[b]"));
    assert_eq!(crate::naming::strip_piece(&nested), format!("F7:{}", role("F2:top")));
    assert_eq!(crate::naming::parent_piece(&nested), Some(format!("F7:{}", role("F2:top#[a]")).as_str()));
    // Hostile names never panic, and qualifiers are read only so deep.
    assert!(role(&format!("F1:top{}", "#[a]".repeat(10_000))).len() < 2_000);
    for n in ["", "#", "#[", "]", "a#[", "#[]", "x#[[]]]", "#1", "a#[b]#", "é#[ü]"] {
        let _ = role(n);
    }
}

/// #26115: a linked face's Split Face and Fold piece-role qualifiers keep their prefix
/// (`split:link:…`, `fold:link:…`) through single and nested links so `names_split_piece`
/// keeps each split piece distinct, while ordinary neighbour qualifiers stay `link:…`.
#[test]
fn linked_split_and_fold_piece_roles_survive_single_and_nested_links() {
    use crate::history_names::names_split_piece;
    use crate::lineage::link_role;

    let linked = |fid: u64, n: &str| format!("F{fid}:{}", link_role(fid, n, 0));

    let strip1 = linked(7, "F1:+z#[F2:split:-]");
    let strip2 = linked(7, "F1:+z#[F2:split:+,F3:split:-]");
    let strip3 = linked(7, "F1:+z#[F2:split:+,F3:split:+]");
    assert!(names_split_piece(&strip1), "{strip1}");
    assert!(names_split_piece(&strip2), "{strip2}");
    assert!(names_split_piece(&strip3), "{strip3}");
    assert_ne!(strip1, strip2);
    assert_ne!(strip2, strip3);
    assert!(strip1.contains("#[F7:split:link:"), "{strip1}");
    assert!(strip2.contains("#[F7:split:link:") && strip2.contains(",F7:split:link:"), "{strip2}");

    let fold_cap = linked(7, "F2:bottom#[F30:fold:1]");
    assert!(names_split_piece(&fold_cap), "{fold_cap}");
    assert!(fold_cap.contains("#[F7:fold:link:"), "{fold_cap}");

    // Ordinary neighbour qualifiers are not split/fold piece roles.
    let cut_piece = linked(7, "F2:top#[F2:side:l4]");
    assert!(!names_split_piece(&cut_piece), "{cut_piece}");
    assert!(cut_piece.contains("#[F7:link:"), "{cut_piece}");

    // Nested link (subassembly linked into a top-level assembly) keeps the piece-role prefix.
    let nested_strip = linked(11, &strip2);
    assert!(names_split_piece(&nested_strip), "{nested_strip}");
    assert!(nested_strip.contains("#[F11:split:link:"), "{nested_strip}");
    let nested_fold = linked(11, &fold_cap);
    assert!(names_split_piece(&nested_fold), "{nested_fold}");
    assert!(nested_fold.contains("#[F11:fold:link:"), "{nested_fold}");

    // Pattern copies of a split piece still count as split pieces.
    assert!(names_split_piece(&format!("{strip1}@F9.1")));
    assert!(names_split_piece("F1:+z#[F2:split:-]@F9.1"));
}

/// A face that was split when a name was stored and is whole again (#11731): the stored piece
/// is all of it, when the face still touches the faces that told the piece apart.
#[test]
fn a_piece_name_finds_its_face_once_it_is_whole_again() {
    let faces = named(&["top", "left", "right", "start"]);
    let names = qualify(faces, &[(0, 1), (0, 3)]);
    assert_eq!(names.faces[0], "top");
    assert_eq!(matches(&names, 0, "top#[left]"), Some(Match::Piece));
    assert_eq!(matches(&names, 0, "top#[left,start]"), Some(Match::Piece));
    // It no longer touches a face the qualifier names: some other piece, gone since.
    assert_eq!(matches(&names, 0, "top#[right]"), Some(Match::Stem));
    assert_eq!(matches(&names, 0, "top#[left]@F9.1"), None, "a copy's piece");
    // A numbered piece (nothing told it apart, or a tie) says nothing about which part it was.
    assert_eq!(matches(&names, 0, "top#1"), Some(Match::Stem));
    assert_eq!(matches(&names, 0, "top#[left]#2"), Some(Match::Stem));
    assert_eq!(matches(&names, 0, "top#[]"), Some(Match::Stem));
}

/// A fillet or chamfer replaces the edge between two faces with a face of its own, named after
/// that edge (`F3:blend:side|start`): the two no longer touch, and the blend is what tells a piece
/// of one from a piece of another. A piece told apart by the face the blend separated from is
/// still found, so the edge saved with it is too (#4325).
#[test]
fn a_piece_name_survives_the_blend_that_replaced_the_edge_it_was_told_apart_by() {
    // The side now meets the start cap only through the blend along their old edge.
    let faces = named(&["side", "start", "F3:blend:side|start"]);
    let names = qualify(faces, &[(0, 2), (1, 2)]);
    assert_eq!(names.faces[0], "side");
    assert_eq!(matches(&names, 0, "side#[start]"), Some(Match::Piece));
    // A face the blend does not round an edge with is not one the side is told apart by.
    assert_eq!(matches(&names, 0, "side#[top]"), Some(Match::Stem));
    assert_eq!(matches(&names, 0, "side#[F3:blend:side|top]"), Some(Match::Stem), "a blend of another edge");
}

/// A blend face's own name is the edge it replaced, so the faces that told a piece of one apart
/// sit inside that name (`F3:blend:side#[start]|start`); the face whole again since is the blend
/// of the sides without their qualifiers (#4325).
#[test]
fn a_piece_of_a_blend_face_finds_it_once_it_is_one_face_again() {
    let faces = named(&["F3:blend:side|start", "side", "start"]);
    let names = qualify(faces, &[(0, 1), (0, 2)]);
    assert_eq!(names.faces[0], "F3:blend:side|start");
    assert_eq!(matches(&names, 0, "F3:blend:side#[start]|start"), Some(Match::Piece));
    assert_eq!(matches(&names, 0, "F3:blend:side#[side]|start"), Some(Match::Piece));
    // A face the blend no longer touches, inside its name: not its piece.
    assert_eq!(matches(&names, 0, "F3:blend:side#[top]|start"), None);
    // A qualifier on the side that is whole anyway is not a piece at all.
    assert_eq!(matches(&names, 0, "F3:blend:side|start"), Some(Match::Exact));
    // A pattern copy's blend: the qualifier carries the copy's instance, as the faces around the
    // copy do, and the name compares within that copy only.
    let copied = qualify(named(&["F3:blend:side|start@F9.1", "side@F9.1", "start@F9.1"]), &[(0, 1), (0, 2)]);
    assert_eq!(matches(&copied, 0, "F3:blend:side#[start@F9.1]|start@F9.1"), Some(Match::Piece));
    assert_eq!(matches(&copied, 0, "F3:blend:side#[start@F9.1]|start@F9.2"), None, "another copy");
}

/// A piece of a blend face is found by the name the blend is written in today as well: the
/// qualifier that tells the piece apart sits inside the blend's name, on one of the edge's sides,
/// and the face whole again since is the blend of the sides without their qualifiers.
#[test]
fn a_piece_of_a_blend_face_is_found_by_the_name_the_blend_is_written_in_today() {
    let faces = named(&["F3:blend(side|start)", "side", "start"]);
    let names = qualify(faces, &[(0, 1), (0, 2)]);
    assert_eq!(names.faces[0], "F3:blend(side|start)");
    assert_eq!(matches(&names, 0, "F3:blend(side#[start]|start)"), Some(Match::Piece));
    assert_eq!(matches(&names, 0, "F3:blend(side#[side]|start)"), Some(Match::Piece));
    // A face the blend no longer touches, inside its name: not its piece.
    assert_eq!(matches(&names, 0, "F3:blend(side#[top]|start)"), None);
}

/// Two pieces of one face that a blend tells apart from the same face both answer to the stored
/// name: one through the face itself, one through the blend that replaced its edge. The lookup
/// chooses neither (#4325).
#[test]
fn two_pieces_told_apart_by_one_blend_both_answer_to_a_stored_name() {
    let doc = crate::Document {
        features: serde_json::from_value(serde_json::json!([
            {"id": 1, "name": "Box1", "type": "box", "corner": [0, 0, 0], "length": "40", "width": "30", "height": "10"},
            {"id": 2, "name": "Round", "type": "fillet", "edges": [[20, 0, 10]], "radius": "2"},
            // A slot through the front wall, top to bottom: the wall is two pieces, and each keeps
            // the round along its own top edge.
            {"id": 3, "name": "Slot", "type": "box", "corner": [15, -1, 0], "length": "10", "width": "12", "height": "12"},
            {"id": 4, "name": "SlotCut", "type": "combine", "target": "Body1", "tools": ["Body2"], "operation": "cut"}
        ]))
        .unwrap(),
        ..crate::Document::default()
    };
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let body = state.body("Body1").unwrap();
    let names = crate::naming::names(body);
    let stored = "F1:-y#[F1:+z]";
    let answering: Vec<usize> =
        (0..names.faces.len()).filter(|face| matches(&names, *face, stored).is_some_and(|level| level >= Match::Piece)).collect();
    assert_eq!(answering.len(), 2, "{:?}", names.faces);
    assert!(crate::name_lookup::locate_face_on_body(&state, Some("Body1"), stored, Vec3::new(5., 0., 4.)).is_none(), "two faces answer");
}

/// A face named only by its index (a thread's groove, `F7:face:12`, unverified) never tells its
/// neighbours apart: the next evaluation can give that index to another face, so an exact piece
/// qualified by it could change its name or take another's. Pieces only such faces tell apart
/// are numbered and unverified, and a stored name qualified by an index finds no piece by its name
/// alone (an edge saved with one is found only where its pick still lies beside such a face,
/// #19455).
#[test]
fn a_face_named_by_its_index_never_qualifies_an_exact_piece() {
    let groove = |name: &str| Named { name: name.to_string(), verified: false, ..Named::default() };
    let mut faces = named(&["F2:side", "F2:side", "F2:end", "F2:start"]);
    faces.extend([groove("F7:face:12"), groove("F7:face:13")]);
    // Each piece touches one end of the part and a groove face of its own.
    let names = qualify(faces, &[(0, 2), (0, 4), (1, 3), (1, 5)]);
    assert_eq!(names.faces[0], "F2:side#[F2:end]");
    assert_eq!(names.faces[1], "F2:side#[F2:start]");
    assert!(names.verified(0) && names.verified(1));
    assert!(names.info.iter().all(|i| !i.bounds.iter().any(|b| b.contains(":face:"))), "{:?}", names.info);
    assert!(matches(&names, 0, "F2:side#[F7:face:12]").is_none_or(|m| m < Match::Piece), "an index never finds a piece");
    // Told apart by nothing but groove faces: numbered, and no longer exact.
    let mut faces = named(&["F2:side", "F2:side"]);
    faces.extend([groove("F7:face:12"), groove("F7:face:13")]);
    let names = qualify(faces, &[(0, 2), (1, 3)]);
    assert!(names.faces.iter().take(2).all(|n| !n.contains(":face:")), "{:?}", names.faces);
    assert_ne!(names.faces[0], names.faces[1]);
    assert!(!names.verified(0) && !names.verified(1));
}

/// A modelled thread in a hole wider than its minor diameter narrows the bore to it first, with the
/// kernel's face move, which carries the part's top face on in to the new bore: the top face keeps its
/// exact name (a sketch can attach to it and follows a taller part), and a face made only of an
/// unnamed tool's faces still has none (#20594).
#[test]
fn a_top_face_keeps_its_exact_name_after_a_thread_narrows_the_hole() {
    let doc_of = |height: f64| {
        let doc = crate::Document {
            features: serde_json::from_value(serde_json::json!([
                {"id": 1, "name": "Cyl", "type": "cylinder", "base": [0, 0, 0], "radius": "25", "height": height.to_string()},
                {"id": 2, "name": "Bore", "type": "hole", "position": [0, 0, height], "direction": [0, 0, -1], "diameter": "8", "depth": "15"},
                {"id": 3, "name": "Tap", "type": "thread", "face": [4, 0, height - 5.0], "designation": "M8", "modeled": true}
            ]))
            .unwrap(),
            ..crate::Document::default()
        };
        crate::format::read(&doc.to_json()).unwrap()
    };
    let top_of = |model: &crate::Model, z: f64| {
        let state = model.state();
        let body = state.body("Body1").unwrap().clone();
        let tops: Vec<usize> =
            (0..body.body.face_count()).filter(|&i| body.body.planar_face(i).is_some_and(|p| (p.origin.z - z).abs() < 1e-6)).collect();
        (body, tops)
    };

    let doc = doc_of(25.0);
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "the thread builds");
    let (body, tops) = top_of(&model, 25.0);
    assert_eq!(tops.len(), 1, "one top face");
    let names = crate::naming::names(&body);
    assert!(names.verified(tops[0]), "the top face's name follows exact history: {:?}", names.faces);
    let target = doc.lineage_face_target(&body, tops[0], cad_values::Vec3::new(10.0, 0.0, 25.0)).expect("a sketch can attach to the top face");

    // A taller part: the attachment finds the top face at its new height.
    let taller = doc_of(35.0);
    let mut model = crate::Model::new();
    model.evaluate(&taller);
    let (body, tops) = top_of(&model, 35.0);
    assert_eq!(tops.len(), 1);
    assert_eq!(taller.configuration_face_indices(&body, &target).unwrap(), tops);

    // A face made only of an unnamed tool's faces has no exact name.
    let unnamed = Operand::Made(vec![Vec::new()]);
    let one = OperandNames { operand: &unnamed, body: None, names: Arc::default(), edges: OnceLock::new(), no_mesh: false, as_guessed: false };
    let only = FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face: 0 }], change: solidcraft_kernel::history::Change::Kept };
    assert!(from_origins(&only, &[one], 1).is_none());
}

/// The pieces of a round panel's cap a fold parted are named by the fold's role of each
/// (`F2:top#[F30:fold:stay]`, `F2:top#[F30:fold:1]`, #21300), and keep the number by place earlier
/// builds gave them (`F2:top#2`, `F2:top#1`) as their former name. A later sheet feature that keeps
/// both pieces (Unfold) carries each name to the same piece only: neither answers to the other's
/// name, new or former, so a reference on one never moves to the other.
#[test]
fn a_folded_sheet_cap_piece_answers_only_to_its_own_names_after_a_later_sheet_feature() {
    let doc = crate::Document {
        features: serde_json::from_value(serde_json::json!([
            {"id": 1, "name": "Sketch1", "plane": {"name": "XY", "type": "origin"}, "type": "sketch", "sketch": {
                "constraints": [], "counters": {"c": 2, "k": 0, "l": 3},
                "curves": [{"c": 1, "construction": false, "id": "c1", "r": 40.0, "type": "circle"}, {"a": 2, "b": 3, "construction": true, "id": "l1", "type": "line"}],
                "points": [{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}, {"fixed": false, "id": "c1.center", "pos": [0.0, 0.0]},
                           {"fixed": false, "id": "f0a", "pos": [-45.0, -20.0]}, {"fixed": false, "id": "f0b", "pos": [45.0, -20.0]}]}},
            {"body_names": ["Body1"], "id": 2, "name": "BaseFlange1", "profiles": {"loops": [["c1"]], "type": "curves"}, "sketch": 1, "type": "sheet_base"},
            {"a": [-45.0, -20.0, 0.0], "b": [45.0, -20.0, 0.0], "angle": "90 deg", "curve": "l1", "id": 30, "name": "Fold1",
             "position": "centerline", "stays": "left", "sketch": 1, "type": "sheet_fold"},
            {"id": 31, "name": "Unfold1", "type": "sheet_unfold"}
        ]))
        .unwrap(),
        ..crate::Document::default()
    };
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let state = model.state();
    let body = state.body("Body1").unwrap();
    let names = crate::naming::names(body);
    let caps: Vec<usize> = (0..names.faces.len()).filter(|&f| crate::naming::strip_piece(&names.faces[f]) != names.faces[f]).collect();
    let cap_names: Vec<&String> = caps.iter().map(|&f| &names.faces[f]).collect();
    let formers = [("top", "stay", 2), ("top", "1", 1), ("bottom", "stay", 2), ("bottom", "1", 1)];
    for (side, role, number) in formers {
        let (want, former) = (format!("F2:{side}#[F30:fold:{role}]"), format!("F2:{side}#{number}"));
        let Some(&f) = caps.iter().find(|&&f| names.faces[f] == want) else { panic!("{cap_names:?}") };
        assert!(names.verified(f), "{want}");
        assert_eq!(names.info[f].former.as_deref(), Some(former.as_str()), "{want}");
        // Its own names find it, and only it.
        for name in [&want, &former] {
            let found: Vec<&String> = caps.iter().filter(|&&g| matches(&names, g, name) == Some(Match::Exact)).map(|&g| &names.faces[g]).collect();
            assert_eq!(found, [&want], "{name}");
        }
    }
    for &f in &caps {
        let others: Vec<&String> =
            names.info[f].aliases.iter().chain(&names.info[f].synonyms).filter(|a| **a != names.faces[f] && cap_names.contains(a)).collect();
        assert!(others.is_empty(), "{} answers to {others:?}", names.faces[f]);
    }
}

/// Two folds of one round panel (#21300): the second, Fold F31, folds the part the first left.
/// The bends around the pieces of the cap tell them apart (the middle piece lies between both), so
/// they are named by them as before, exactly, with no former name: the folds' roles name only
/// pieces nothing around them tells apart.
#[test]
fn the_pieces_of_a_round_cap_two_folds_parted_are_named_by_the_bends_around_them_as_before() {
    let doc = crate::Document {
        features: serde_json::from_value(serde_json::json!([
            {"id": 1, "name": "Sketch1", "plane": {"name": "XY", "type": "origin"}, "type": "sketch", "sketch": {
                "constraints": [], "counters": {"c": 2, "k": 0, "l": 4},
                "curves": [{"c": 1, "construction": false, "id": "c1", "r": 40.0, "type": "circle"},
                           {"a": 2, "b": 3, "construction": true, "id": "l1", "type": "line"},
                           {"a": 4, "b": 5, "construction": true, "id": "l2", "type": "line"}],
                "points": [{"fixed": true, "id": "origin", "pos": [0.0, 0.0]}, {"fixed": false, "id": "c1.center", "pos": [0.0, 0.0]},
                           {"fixed": false, "id": "f0a", "pos": [-45.0, -20.0]}, {"fixed": false, "id": "f0b", "pos": [45.0, -20.0]},
                           {"fixed": false, "id": "f1a", "pos": [-45.0, 20.0]}, {"fixed": false, "id": "f1b", "pos": [45.0, 20.0]}]}},
            {"body_names": ["Body1"], "id": 2, "name": "BaseFlange1", "profiles": {"loops": [["c1"]], "type": "curves"}, "sketch": 1, "type": "sheet_base"},
            {"a": [-45.0, -20.0, 0.0], "b": [45.0, -20.0, 0.0], "angle": "90 deg", "curve": "l1", "id": 30, "name": "Fold1",
             "position": "centerline", "stays": "left", "sketch": 1, "type": "sheet_fold"},
            {"a": [-45.0, 20.0, 0.0], "b": [45.0, 20.0, 0.0], "angle": "90 deg", "curve": "l2", "id": 31, "name": "Fold2",
             "position": "centerline", "stays": "right", "sketch": 1, "type": "sheet_fold"}
        ]))
        .unwrap(),
        ..crate::Document::default()
    };
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let state = model.state();
    let body = state.body("Body1").unwrap();
    let names = crate::naming::names(body);
    let mut tops: Vec<(&str, Option<&str>, bool)> = (0..names.faces.len())
        .filter(|&f| crate::naming::strip_piece(&names.faces[f]) == "F2:top" && names.faces[f] != "F2:top")
        .map(|f| (names.faces[f].as_str(), names.info[f].former.as_deref(), names.verified(f)))
        .collect();
    tops.sort_unstable();
    let got: Vec<&str> = tops.iter().map(|t| t.0).collect();
    assert_eq!(
        got,
        ["F2:top#[F30:bend.inner:F2:top,F31:bend.inner:F2:top]", "F2:top#[F30:bend.inner:F2:top]", "F2:top#[F31:bend.inner:F2:top]"],
        "{tops:?}"
    );
    assert!(tops.iter().all(|t| t.2 && t.1.is_none()), "{tops:?}");
}

/// #22047: a piece whose neighbour list loses one adjacent face (e.g. a shortened bevel or corner
/// cut) is still uniquely identified by its surviving neighbours, both in one design and across a
/// link, while numbered ties, split pieces, pattern copies and zero-overlap whole faces are
/// refused.
#[test]
fn piece_overlap_and_resuffixed_lookup_survive_adjacent_neighbour_changes() {
    use crate::lineage::link_role;
    use crate::name_lookup::unique_resuffixed_on_body;

    // Two pieces of `side`: piece 0 touches 5 unique neighbours (including `bevel`); piece 1
    // touches `top` and `notch`.
    let before = qualify(
        named(&["side", "side", "bottom", "hole1", "hole2", "hole3", "bevel", "top", "notch"]),
        &[(0, 2), (0, 3), (0, 4), (0, 5), (0, 6), (1, 7), (1, 8)],
    );
    let stored = before.faces[0].clone();
    assert_eq!(stored, "side#[bevel,bottom,hole1,hole2,hole3]");

    // Shortening the bevel removes `bevel` from piece 0's bounds while the other 4 remain.
    let after =
        qualify(named(&["side", "side", "bottom", "hole1", "hole2", "hole3", "top", "notch"]), &[(0, 2), (0, 3), (0, 4), (0, 5), (1, 6), (1, 7)]);
    assert_eq!(matches(&after, 0, &stored), Some(Match::Stem));
    assert_eq!(piece_overlap(&after, 0, &stored), Some((4, 5)));
    assert_eq!(piece_overlap(&after, 1, &stored), Some((0, 5)));
    assert_eq!(unique_resuffixed_on_body(&after, &stored), Some(0));

    // Same across a linked component (`F3:link:<digest>#[F3:link:…,…]`).
    let linked = |n: &str| format!("F3:{}", link_role(3, n, 0));
    let stored_linked = linked(&stored);
    assert!(stored_linked.starts_with("F3:link:") && stored_linked.contains("#["));
    let linked_after_faces: Vec<String> = after.faces.iter().map(|n| linked(n)).collect();
    let linked_after_refs: Vec<&str> = linked_after_faces.iter().map(String::as_str).collect();
    let linked_after = qualify(named(&linked_after_refs), &[(0, 2), (0, 3), (0, 4), (0, 5), (1, 6), (1, 7)]);
    assert_eq!(matches(&linked_after, 0, &stored_linked), Some(Match::Stem));
    assert_eq!(piece_overlap(&linked_after, 0, &stored_linked), Some((4, 5)));
    assert_eq!(unique_resuffixed_on_body(&linked_after, &stored_linked), Some(0));

    // Split piece: two pieces on the same body both keep some of the stored neighbours -> refused.
    let split = qualify(named(&["side", "side", "bottom", "hole1", "hole2", "hole3"]), &[(0, 2), (0, 3), (1, 4), (1, 5)]);
    assert_eq!(piece_overlap(&split, 0, &stored), Some((2, 5)));
    assert_eq!(piece_overlap(&split, 1, &stored), Some((2, 5)));
    assert_eq!(unique_resuffixed_on_body(&split, &stored), None);

    // Whole face (unqualified again, #11731) -> refused even if some neighbours remain.
    let whole_unrelated = qualify(named(&["side", "other"]), &[(0, 1)]);
    assert_eq!(piece_overlap(&whole_unrelated, 0, &stored), None);
    assert_eq!(unique_resuffixed_on_body(&whole_unrelated, &stored), None);

    // Numbered pieces carry no neighbour identity -> refused.
    assert_eq!(piece_overlap(&after, 0, "side#1"), None);
    assert_eq!(piece_overlap(&after, 0, "side#[bottom,hole1]#2"), None);
    assert_eq!(unique_resuffixed_on_body(&after, "side#[bottom,hole1]#2"), None);

    // Pattern copies stay isolated by instance suffix (`…#[…]@F9.1`, suffix after qualifier),
    // including when copied neighbours carry the same instance suffix in `info.bounds`.
    let copy_after = qualify(
        named(&[
            "side#[bottom,hole1,hole2,hole3]@F9.1",
            "side#[back,top]@F9.1",
            "bottom@F9.1",
            "hole1@F9.1",
            "hole2@F9.1",
            "hole3@F9.1",
            "top@F9.1",
            "back@F9.1",
        ]),
        &[(0, 2), (0, 3), (0, 4), (0, 5), (1, 6), (1, 7)],
    );
    assert_eq!(piece_overlap(&copy_after, 0, "side#[bevel,bottom,hole1,hole2,hole3]@F9.1"), Some((4, 5)));
    assert_eq!(piece_overlap(&copy_after, 0, "side#[bevel,bottom]@F9.2"), None);
    assert_eq!(piece_overlap(&copy_after, 0, &stored), None);
    assert_eq!(unique_resuffixed_on_body(&copy_after, "side#[bevel,bottom,hole1,hole2,hole3]@F9.1"), Some(0));
    assert_eq!(unique_resuffixed_on_body(&copy_after, "side#[bevel,bottom,hole1,hole2,hole3]@F9.2"), None);
}

/// #22047: an unmoved planar face piece keeps resolving through `locate_face`, `locate_one`,
/// `face_has_name` and `lineage_face_indices` when an adjacent corner cut shortens and drops off
/// its boundary, while splitting that piece itself is still rejected as ambiguous.
#[test]
fn a_planar_face_piece_stays_resolved_when_an_adjacent_cut_shortens() {
    let build = |corner_len: &str, split_main: bool| {
        let mut features = vec![
            serde_json::json!({"id": 1, "name": "Base", "type": "box", "corner": [0, 0, 0], "length": "100", "width": "40", "height": "60"}),
            serde_json::json!({"id": 2, "name": "Hole1", "type": "hole", "position": [100, 12, 35], "direction": [-1, 0, 0], "diameter": "6", "depth": "20"}),
            serde_json::json!({"id": 3, "name": "Hole2", "type": "hole", "position": [100, 28, 35], "direction": [-1, 0, 0], "diameter": "6", "depth": "20"}),
            serde_json::json!({"id": 4, "name": "CornerCut", "type": "box", "corner": [50, -1, 50], "length": corner_len, "width": "42", "height": "12", "operation": "cut"}),
            serde_json::json!({"id": 5, "name": "LowerSlot", "type": "box", "corner": [85, -1, 10], "length": "20", "width": "42", "height": "10", "operation": "cut"}),
        ];
        if split_main {
            features.push(serde_json::json!({
                "id": 6, "name": "CenterSlot", "type": "box", "corner": [85, 18, 19], "length": "20", "width": "4", "height": "45", "operation": "cut"
            }));
        }
        let doc = crate::Document { features: serde_json::from_value(serde_json::Value::Array(features)).unwrap(), ..crate::Document::default() };
        let doc = crate::format::read(&doc.to_json()).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        (doc, model)
    };

    let pick = Vec3::new(100.0, 20.0, 35.0);
    let (_, before_model) = build("52", false);
    let before_state = before_model.state();
    let before_body = before_state.body("Body1").unwrap();
    let before_names = crate::naming::names(before_body);
    let main_before = (0..before_body.body.face_count())
        .find(|&f| before_body.body.point_lies_on_face(f, pick, 1e-3).ok().flatten().is_some())
        .expect("main +x face at pick");
    let stored = before_names.faces[main_before].clone();
    assert!(stored.starts_with("F1:+x#[") && stored.contains("F4:-z"), "expected corner cut in qualifier: {stored}");

    // Shortening CornerCut so it stops at x = 80 drops F4:-z from the +x face's qualifier.
    let (after_doc, after_model) = build("30", false);
    let after_state = after_model.state();
    let after_body = after_state.body("Body1").unwrap();
    let after_names = crate::naming::names(after_body);
    let main_after = (0..after_body.body.face_count())
        .find(|&f| after_body.body.point_lies_on_face(f, pick, 1e-3).ok().flatten().is_some())
        .expect("main +x face after shortening corner cut");
    assert_ne!(after_names.faces[main_after], stored, "qualifier should have changed after edit");
    assert_eq!(matches(&after_names, main_after, &stored), Some(Match::Stem));

    let hit = crate::name_lookup::locate_face(&after_state, &stored, pick).expect("locate_face recovers resuffixed piece");
    assert_eq!(hit.face, main_after);
    assert!(hit.verified);
    let one = crate::name_lookup::locate_one(&after_state, Some("Body1"), &stored).expect("locate_one recovers resuffixed piece");
    assert_eq!(one.face, main_after);
    assert!(crate::name_lookup::face_has_name(after_body, main_after, &stored));
    assert_eq!(after_doc.lineage_face_indices(after_body, &stored).unwrap(), vec![main_after]);
    assert_eq!(crate::name_lookup::face_body(&after_state, &stored).map(|b| b.name.as_str()), Some("Body1"));

    // An exact-match body must win over an overlap-only body in `face_body`, matching `locate_face`.
    let mut exact_body = before_body.clone();
    exact_body.name = "ExactBody".into();
    let mut overlap_body = after_body.clone();
    overlap_body.name = "OverlapBody".into();
    let mut mixed = crate::ModelState::default();
    mixed.bodies = vec![overlap_body, exact_body].into();
    assert_eq!(crate::name_lookup::face_body(&mixed, &stored).map(|b| b.name.as_str()), Some("ExactBody"));

    // Splitting the main +x piece itself so two pieces each keep one hole must stay ambiguous.
    let (split_doc, split_model) = build("30", true);
    let split_state = split_model.state();
    let split_body = split_state.body("Body1").unwrap();
    assert!(crate::name_lookup::locate_face(&split_state, &stored, Vec3::new(100.0, 6.0, 35.0)).is_none());
    assert!(crate::name_lookup::locate_one(&split_state, Some("Body1"), &stored).is_err());
    assert!(split_doc.lineage_face_indices(split_body, &stored).is_err());
}

#[test]
fn qualifier_status_tracks_surviving_and_missing_context_for_whole_and_split_faces() {
    let whole = qualify(named(&["F15:side:l15", "F10:side:l7", "F123:side:l2"]), &[(0, 1), (0, 2)]);
    let status = qualifier_status(&whole, 0, "F15:side:l15#[F10:side:l7,F25:side:l2]", "F123:side:l2").expect("whole face matches by stem");
    assert_eq!(status.matched, 1);
    assert!(!status.lists_other);
    assert_eq!(status.missing, vec!["F25:side:l2".to_string()]);

    let corner = qualify(named(&["F48:side:l2", "F48:side:l1"]), &[(0, 1)]);
    let status = qualifier_status(&corner, 0, "F48:side:l2#[F48:side:l1,F52:side:l1]", "F48:side:l1").expect("whole corner face");
    assert_eq!(status.matched, 1);
    assert!(status.lists_other);
    assert_eq!(status.missing, vec!["F52:side:l1".to_string()]);

    // Numbered pieces and mismatched copy instances return None.
    assert_eq!(qualifier_status(&whole, 0, "F15:side:l15#1", "F123:side:l2"), None);
    assert_eq!(qualifier_status(&whole, 0, "F15:side:l15#[F10:side:l7]#2", "F123:side:l2"), None);
    let copied = qualify(named(&["F48:side:l2@F60.1", "F48:side:l1@F60.1"]), &[(0, 1)]);
    let status = qualifier_status(&copied, 0, "F48:side:l2#[F48:side:l1,F52:side:l1]@F60.1", "F48:side:l1@F60.1").expect("copy matches");
    assert_eq!(status.matched, 1);
    assert!(status.lists_other);
    assert_eq!(qualifier_status(&copied, 0, "F48:side:l2#[F48:side:l1,F52:side:l1]@F60.2", "F48:side:l1@F60.2"), None);

    // On a still-split face where one sibling piece has bare stem (`own` empty), `unique_resuffixed_on_body`
    // must not abort on the unqualified sibling and must still recover the qualified piece.
    let split_with_bare_sibling = qualify(named(&["side", "side", "common_a", "hole1", "hole2", "hole3"]), &[(0, 2), (0, 3), (0, 4), (0, 5), (1, 2)]);
    assert_eq!(split_with_bare_sibling.faces[0], "side#[hole1,hole2,hole3]");
    assert_eq!(split_with_bare_sibling.faces[1], "side");
    assert_eq!(crate::name_lookup::unique_resuffixed_on_body(&split_with_bare_sibling, "side#[bevel,hole1,hole2,hole3]"), Some(0));
}

#[test]
fn profile_and_cap_origins_count_as_unnamed_new_faces_when_base_face_survives() {
    use solidcraft_kernel::history::{Change, FaceOrigin, FaceProv};

    let empty: Vec<OperandNames> = Vec::new();
    let cap = FaceProv { origins: vec![FaceOrigin::Cap { end: true }], change: Change::Generated };
    let wall = FaceProv { origins: vec![FaceOrigin::Profile { segment: 0 }], change: Change::Generated };
    let kept = FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face: 0 }], change: Change::Kept };
    let mixed = FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face: 0 }, FaceOrigin::Cap { end: true }], change: Change::Modified };

    assert!(built_by_unnamed_tool(&cap, &empty));
    assert!(built_by_unnamed_tool(&wall, &empty));
    assert!(!built_by_unnamed_tool(&kept, &empty));
    assert!(!built_by_unnamed_tool(&mixed, &empty));
}

/// A lineage composed in one pass over its faces and edges is what one `History::substitute` per
/// operand made of it (#28865).
mod one_pass_lineage {
    use std::sync::Arc;

    use cad_values::Vec3;
    use solidcraft_kernel::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side};
    use solidcraft_kernel::{self as kernel, Body, BoolOp};

    use crate::lineage::{COMPOSED, Lineage, Operand};

    /// The composition before #28865, kept as the reference: one `History::substitute` per
    /// operand, last first.
    fn per_operand(mut history: History, inputs: &[&Lineage]) -> Option<History> {
        if history.operands != inputs.len() {
            return None;
        }
        for (k, input) in inputs.iter().enumerate().rev() {
            history.substitute(k, &input.history).ok()?;
        }
        Some(history)
    }

    /// `history` composed with `inputs` by `Lineage::from_history`, checked against the reference.
    fn same(history: &History, inputs: &[&Lineage]) -> Option<History> {
        let one = Lineage::from_history(history.clone(), inputs).map(|lineage| lineage.history);
        let inners: Vec<&History> = inputs.iter().map(|input| &input.history).collect();
        assert_eq!(one, per_operand(history.clone(), inputs), "{history:?} over {inners:?}");
        one
    }

    /// A lineage over bodies of the model whose history is `history`.
    fn over_bodies(history: History) -> Lineage {
        let operands = (0..history.operands).map(|i| Arc::new(Operand::Body(format!("B{i}")))).collect();
        Lineage { history, operands, cap_pieces: Vec::new(), pieces: None, placed: Vec::new() }
    }

    fn of(body: &Body, name: &str) -> Lineage {
        Lineage::of(body, Operand::Body(name.into()))
    }

    fn cube(x: f64, y: f64, z: f64, size: f64) -> Body {
        kernel::box_solid(Vec3::new(x, y, z), Vec3::new(x + size, y + size, z + size)).unwrap()
    }

    /// A plate and `n` × `n` pins 5 mm square at height `z` over its top (0: standing on it), with
    /// their lineages: the plate first.
    fn plate_and_pins(n: usize, z: f64) -> (Vec<Body>, Vec<Lineage>) {
        let side = 10.0 * n as f64;
        let plate = kernel::box_solid(Vec3::new(-5.0, -5.0, -2.0), Vec3::new(side, side, 0.0)).unwrap();
        let pins = (0..n * n).map(|i| cube(10.0 * (i % n) as f64, 10.0 * (i / n) as f64, z, 5.0));
        let bodies: Vec<Body> = std::iter::once(plate).chain(pins).collect();
        let lineages = bodies.iter().enumerate().map(|(i, body)| of(body, &format!("P{i}"))).collect();
        (bodies, lineages)
    }

    #[test]
    fn kernel_histories_compose_as_one_step_per_operand_does() {
        // A box with a corner cut away, two boxes joined, a box: each the lineage of steps of its
        // own. All three overlap, so their union splits and merges faces of several of them.
        let (a, notch) = (cube(0.0, 0.0, 0.0, 10.0), cube(6.0, 6.0, 6.0, 10.0));
        let notched = kernel::boolean(&a, &notch, BoolOp::Cut).unwrap().unwrap();
        let notched = (notched.clone(), Lineage::step(&notched, &[&of(&a, "A"), &Lineage::unnamed(&notch)]).unwrap());
        let (b, c) = (cube(8.0, 0.0, 0.0, 10.0), cube(12.0, 0.0, 0.0, 10.0));
        let joined = kernel::union_all(&[&b, &c]).unwrap();
        let joined = (joined.clone(), Lineage::step(&joined, &[&of(&b, "B"), &of(&c, "C")]).unwrap());
        let d = cube(4.0, 4.0, -5.0, 4.0);
        let all = kernel::union_all(&[&notched.0, &joined.0, &d]).unwrap();
        let inputs = [&notched.1, &joined.1, &of(&d, "D")];
        let composed = same(all.history().unwrap(), &inputs).unwrap();
        assert!(composed.faces.iter().any(|f| f.change != Change::Kept), "{composed:?}");
        // A pocket cut into that union: the union's lineage is itself one over five bodies.
        let united = Lineage::step(&all, &inputs).unwrap();
        let pocket = cube(14.0, 2.0, 8.0, 4.0);
        let cut = kernel::boolean(&all, &pocket, BoolOp::Cut).unwrap().unwrap();
        same(cut.history().unwrap(), &[&united, &Lineage::unnamed(&pocket)]).unwrap();
        // Pins apart from a plate, joined without intersection work (the join of #28865), and
        // pins standing on it, joined by the kernel's union.
        for z in [3.0, 0.0] {
            let (bodies, lineages) = plate_and_pins(4, z);
            let joined =
                if z > 0.0 { kernel::union_apart(&bodies).unwrap().unwrap() } else { kernel::union_all(&bodies.iter().collect::<Vec<_>>()).unwrap() };
            same(joined.history().unwrap(), &lineages.iter().collect::<Vec<_>>()).unwrap();
        }
    }

    #[test]
    fn a_join_of_bodies_apart_composes_each_entry_once() {
        let (bodies, lineages) = plate_and_pins(10, 3.0);
        let joined = kernel::union_apart(&bodies).unwrap().unwrap();
        let history = joined.history().unwrap();
        let inputs: Vec<&Lineage> = lineages.iter().collect();
        COMPOSED.with(|c| c.set(0));
        let lineage = Lineage::from_history(history.clone(), &inputs).unwrap();
        let composed = COMPOSED.with(|c| c.get());
        // One `History::substitute` per operand rebuilt every face and edge entry each time.
        let entries = history.faces.len() + history.edges.len();
        eprintln!("101 bodies apart: {composed} entries composed, {} one operand at a time", entries * inputs.len());
        assert_eq!(composed, entries);
        assert_eq!(Some(lineage.history), per_operand(history.clone(), &inputs));
    }

    /// A small xorshift: the same histories on every run.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n.max(1) as u64) as usize
        }

        /// An operand of `count`, now and then one past them.
        fn operand(&mut self, count: usize) -> usize {
            if count == 0 || self.below(20) == 0 { count + self.below(2) } else { self.below(count) }
        }
    }

    /// A face origin on operands with `counts` (faces, edges), now and then past its operand's.
    fn origin(rng: &mut Rng, counts: &[(usize, usize)]) -> FaceOrigin {
        let k = rng.operand(counts.len());
        let (faces, edges) = counts.get(k).copied().unwrap_or((2, 2));
        let past = rng.below(20) == 0;
        let (kind, r) = (rng.below(10), rng.below(1 << 20));
        let at = |n: usize| if past { n } else { r % n.max(1) };
        match kind {
            0 => FaceOrigin::Profile { segment: r % 3 },
            1 => FaceOrigin::Cap { end: r % 2 == 1 },
            2 => FaceOrigin::Edge { operand: k, edge: at(edges) },
            3 => FaceOrigin::Offset { operand: k, face: at(faces) },
            _ => FaceOrigin::Face { operand: k, face: at(faces) },
        }
    }

    /// A history of `faces` faces and `edges` edges over operands with `counts`: any changes,
    /// repeated origins, meetings in any order.
    fn random(rng: &mut Rng, counts: &[(usize, usize)], faces: usize, edges: usize) -> History {
        const CHANGES: [Change; 5] = [Change::Kept, Change::Modified, Change::Split, Change::Merged, Change::Generated];
        let faces: Vec<FaceProv> = (0..faces)
            .map(|_| {
                let origins = (0..rng.below(4)).map(|_| origin(rng, counts)).collect();
                FaceProv { origins, change: CHANGES[rng.below(5)] }
            })
            .collect();
        let side = |rng: &mut Rng| Side::new((0..1 + rng.below(2)).map(|_| origin(rng, counts)).collect::<Vec<_>>()).unwrap();
        let edges = (0..edges)
            .map(|_| {
                let origins = (0..rng.below(3))
                    .map(|_| {
                        if rng.below(2) == 0 {
                            let operand = rng.operand(counts.len());
                            EdgeOrigin::Edge { operand, edge: rng.below(counts.get(operand).map_or(2, |c| c.1)) }
                        } else {
                            EdgeOrigin::Meet { a: side(rng), b: side(rng) }
                        }
                    })
                    .collect();
                EdgeProv { faces: vec![rng.below(faces.len()), rng.below(faces.len())], origins }
            })
            .collect();
        History { operands: counts.len(), faces, edges }
    }

    #[test]
    fn random_histories_compose_as_one_step_per_operand_does() {
        let mut rng = Rng(0x2886_5000_0001);
        let (mut composed, mut failed) = (0, 0);
        let mut changes = [false; 5];
        for _ in 0..20_000 {
            let inners: Vec<History> = (0..rng.below(5))
                .map(|_| {
                    let counts: Vec<(usize, usize)> = (0..rng.below(3)).map(|_| (1 + rng.below(4), 1 + rng.below(4))).collect();
                    let (faces, edges) = (rng.below(5), rng.below(5));
                    random(&mut rng, &counts, faces, edges)
                })
                .collect();
            let counts: Vec<(usize, usize)> = inners.iter().map(|h| (h.faces.len(), h.edges.len())).collect();
            let (faces, edges) = (rng.below(7), rng.below(5));
            let outer = random(&mut rng, &counts, faces, edges);
            let inputs: Vec<Lineage> = inners.into_iter().map(over_bodies).collect();
            match same(&outer, &inputs.iter().collect::<Vec<_>>()) {
                Some(history) => {
                    composed += 1;
                    for f in &history.faces {
                        changes[f.change as usize] = true;
                    }
                }
                None => failed += 1,
            }
        }
        assert!(composed > 2_000 && failed > 2_000 && changes == [true; 5], "{composed} composed, {failed} failed, {changes:?}");
    }

    #[test]
    fn edge_cases_compose_as_one_step_per_operand_does() {
        let face = |operand, face| FaceOrigin::Face { operand, face };
        let prov = |origins: Vec<FaceOrigin>, change| FaceProv { origins, change };
        let history = |operands, faces, edges| History { operands, faces, edges };
        let identity = over_bodies(history(1, vec![prov(vec![face(0, 0)], Change::Kept)], Vec::new()));
        let nothing = over_bodies(history(0, vec![prov(Vec::new(), Change::Kept)], Vec::new()));
        // A Kept face from two faces of operand 1 that its operation kept from one face: one origin
        // again, still Kept (settling the change before mapping them would say Modified).
        let twice = over_bodies(history(1, vec![prov(vec![face(0, 0)], Change::Kept); 2], Vec::new()));
        let outer = history(2, vec![prov(vec![face(1, 0), face(1, 1)], Change::Kept), prov(vec![face(0, 0)], Change::Kept)], Vec::new());
        assert_eq!(same(&outer, &[&identity, &twice]).unwrap().faces[0], prov(vec![face(1, 0)], Change::Kept));
        // A face another shares an origin with on a step before the last: Split at the end.
        let outer = history(2, vec![prov(vec![face(0, 0)], Change::Kept), prov(vec![face(0, 0), face(1, 0)], Change::Modified)], Vec::new());
        assert_eq!(same(&outer, &[&identity, &identity]).unwrap().faces[0], prov(vec![face(0, 0)], Change::Split));
        // A face from one its operation made from nothing: Generated, with no origins.
        let outer = history(2, vec![prov(vec![face(1, 0)], Change::Kept)], Vec::new());
        assert_eq!(same(&outer, &[&identity, &nothing]).unwrap().faces[0], prov(Vec::new(), Change::Generated));
        // Origins on an operand past the last move past the composed operands; a meeting's sides
        // out of order are put in order.
        let pair = over_bodies(history(2, vec![prov(vec![face(0, 0)], Change::Kept), prov(vec![face(1, 0)], Change::Kept)], Vec::new()));
        let meet = EdgeOrigin::Meet { a: Side::from(face(2, 0)), b: Side::from(face(0, 0)) };
        let edge = EdgeProv { faces: vec![0], origins: vec![meet, EdgeOrigin::Edge { operand: 2, edge: 5 }] };
        let outer = history(1, vec![prov(vec![face(3, 1), face(0, 0)], Change::Merged)], vec![edge]);
        let composed = same(&outer, &[&pair]).unwrap();
        assert_eq!(composed.faces[0].origins, vec![face(0, 0), face(4, 1)]);
        assert_eq!(composed.edges[0].origins, vec![EdgeOrigin::Edge { operand: 3, edge: 5 }, EdgeOrigin::meet(face(0, 0), face(3, 0))]);
        // Nothing to compose: the history as it is, its changes not worked out again.
        let alone = history(0, vec![prov(vec![FaceOrigin::Cap { end: true }; 2], Change::Kept)], Vec::new());
        assert_eq!(same(&alone, &[]), Some(alone.clone()));
        // Failures: an offset of a face made from nothing, a blend of an edge where two faces
        // meet, a meeting with a face made from nothing, a face past the inner result.
        let offset = history(1, vec![prov(vec![FaceOrigin::Offset { operand: 0, face: 0 }], Change::Generated)], Vec::new());
        assert_eq!(same(&offset, &[&nothing]), None);
        let met = over_bodies(history(1, Vec::new(), vec![EdgeProv { faces: Vec::new(), origins: vec![EdgeOrigin::meet(face(0, 0), face(0, 1))] }]));
        let blend = history(1, vec![prov(vec![FaceOrigin::Edge { operand: 0, edge: 0 }], Change::Generated)], Vec::new());
        assert_eq!(same(&blend, &[&met]), None);
        let meeting = history(1, Vec::new(), vec![EdgeProv { faces: Vec::new(), origins: vec![EdgeOrigin::meet(face(0, 0), face(0, 0))] }]);
        assert_eq!(same(&meeting, &[&nothing]), None);
        assert_eq!(same(&history(1, vec![prov(vec![face(0, 3)], Change::Kept)], Vec::new()), &[&identity]), None);
    }
}

/// The names kept without meshing (a cache entry's, and what a saved design holds of its model) are
/// the ones naming gives: a Stitch's round wall answers to its place in the result there too
/// (#20633), the name a design saved before the Stitch kept its history may use.
#[test]
fn a_stitched_wall_answers_to_its_place_in_kept_names_too() {
    let circle = json!({
        "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "c1.center", "pos": [0.0, 0.0], "fixed": false}],
        "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 10.0, "construction": false}],
        "constraints": [{"id": "k1", "type": "coincident", "p": 0, "q": 1}],
        "counters": {"c": 1, "k": 1},
    });
    let xy = json!({"type": "origin", "name": "XY"});
    let doc = json!({"format": "solidcraft/107", "units": "mm", "name": "tube", "next_id": 7, "params": [], "features": [
        {"id": 1, "name": "Low", "type": "sketch", "plane": xy, "sketch": circle},
        {"id": 2, "name": "High", "type": "sketch", "plane": {"type": "offset", "base": xy, "distance": "10"}, "sketch": circle},
        {"id": 3, "name": "Walls", "type": "surface_extrude", "sketch": 1, "profiles": {"type": "all"}, "body_names": ["Walls"],
         "extent": {"convention": "total_distance", "direction": "positive", "distance": "10"}},
        {"id": 4, "name": "Floor", "type": "patch", "sketch": 1, "profiles": {"type": "all"}, "body_names": ["Floor"]},
        {"id": 5, "name": "Roof", "type": "patch", "sketch": 2, "profiles": {"type": "all"}, "body_names": ["Roof"]},
        {"id": 6, "name": "Sewn", "type": "stitch", "bodies": ["Walls", "Floor", "Roof"], "tolerance": "0"},
    ]});
    let mut model = crate::Model::new();
    model.evaluate(&crate::Document::from_json(&doc.to_string()).unwrap());
    let state = model.state();
    let body = state.body("Walls").unwrap();
    let (o, lineage) = (body.names.origin.as_ref().unwrap(), body.names.lineage().unwrap());
    let (named, kept) = (derive(body, o, lineage).unwrap(), derive_exact_no_mesh(body, o, lineage).unwrap());
    let wall = (0..body.body.face_count()).find(|f| body.body.planar_face(*f).is_none()).unwrap();
    for names in [&named, &kept] {
        assert!(names.info[wall].verified);
        assert_eq!(names.info[wall].synonyms, [format!("F6:face:{wall}")]);
    }
    assert_eq!(named.faces, kept.faces);
}

/// A box 26.5 x 38 x 23 with a long lower edge rounded 3.5 and a shell of 2.5 open below, then the
/// features `later`. The shell leaves a wall 21.5 x 2.5 under the end of the round, which builds
/// before #3438 took for a piece of the round inside: they named it [`END_WALL`].
fn round_ended_shell(later: &[serde_json::Value]) -> crate::Model {
    rounded_shell("F1:+y|F1:-z", [13.25, 38.0, 0.0], later)
}

/// [`round_ended_shell`] with the box's edge `edge`, at `at`, rounded.
fn rounded_shell(edge: &str, at: [f64; 3], later: &[serde_json::Value]) -> crate::Model {
    let mut features = vec![
        json!({"id": 1, "name": "Box1", "type": "box", "operation": "new_body", "body_names": ["Body1"],
               "corner": [0.0, 0.0, 0.0], "length": "26.5", "width": "38", "height": "23"}),
        json!({"id": 2, "name": "Round", "type": "fillet", "edge_names": [edge], "edges": [at], "radius": "3.5"}),
        json!({"id": 3, "name": "Hollow", "type": "shell", "face_names": ["F1:-z"], "faces": [[5.0, 20.0, 0.0]], "thickness": "2.5"}),
    ];
    features.extend_from_slice(later);
    let doc = json!({"format": "solidcraft/110", "units": "mm", "name": "tray", "next_id": 20, "params": [], "features": features});
    let mut model = crate::Model::new();
    model.evaluate(&crate::Document::from_json(&doc.to_string()).unwrap());
    model
}

/// The name builds before #3438 gave the end wall of [`round_ended_shell`].
const END_WALL: &str = "F3:inner(F2:blend(F1:+y|F1:-z))#[F2:blend(F1:+y|F1:-z)]";

/// A Surface Offset of the face of `Body1` a design saved as `name`, picked at `at`.
fn offset_of(id: u64, name: &str, at: [f64; 3]) -> serde_json::Value {
    json!({"id": id, "name": format!("Skin{id}"), "type": "surface_offset", "body": "Body1", "body_names": [format!("Skin{id}")],
           "face_names": [name], "faces": [at], "distance": "0.01", "corners": "extended", "stays_surface": true})
}

/// A box 6 x 8 x 6 cut out of `Body1` from `x` on, right through the end wall of [`round_ended_shell`].
fn cut_through_end_wall(id: u64, x: f64) -> serde_json::Value {
    json!({"id": id, "name": format!("Cut{id}"), "type": "box", "operation": "cut", "participants": ["Body1"],
           "corner": [x, 33.0, -1.0], "length": "6", "width": "8", "height": "6"})
}

/// What later features make of the wall a shell leaves at the end of a round was saved, before #3438,
/// with the name that wall had then, a piece of the round beside it. Each such reference still finds
/// its own face: the pieces a Split Face or a cut parts the wall into (a cut's were found on the round
/// instead, in silence), a chamfer on an edge of it and what that leaves of it, and that chamfer after
/// a round on its own edge. The areas are worked out by hand, each face offset by next to nothing.
#[test]
fn what_is_made_of_a_shells_end_wall_answers_to_the_names_designs_saved() {
    use cad_geom::det::DetMath;
    let wall = |bounds: &str| format!("F3:inner(F2:blend(F1:+y|F1:-z))#[F2:blend(F1:+y|F1:-z),{bounds}]");
    let corner = format!("F3:inner(F1:-x)|{END_WALL}");
    let strip = format!("F4:blend({corner})");
    let chamfer = |distance: &str| json!({"id": 4, "name": "Chamfer", "type": "chamfer", "edge_names": [corner], "edges": [[2.5, 34.5, 1.25]], "distance": distance});
    // The chamfer's strip, `t` in from the wall, ends on the round's cylinder (radius 1, axis 3.5 up):
    // its area up to there is the integral of 3.5 - sqrt(1 - t^2), along the strip.
    let strip_area = |t: f64| std::f64::consts::SQRT_2 * (3.5 * t - (t * (1.0 - t * t).sqrt() + t.det_asin()) / 2.0);
    // A round of 0.3 between the wall and a strip at 45 degrees takes 0.3 tan(22.5) of the strip.
    let taken = 0.3 * (std::f64::consts::SQRT_2 - 1.0) / std::f64::consts::SQRT_2;
    let cases = [
        (
            vec![
                json!({"id": 4, "name": "Line", "type": "split_face", "face_names": [END_WALL], "faces": [[13.0, 34.5, 1.0]],
                       "plane": {"type": "custom", "plane": {"origin": [13.0, 0.0, 0.0], "x_dir": [0.0, 1.0, 0.0], "y_dir": [0.0, 0.0, 1.0]}}}),
                offset_of(10, &wall("F4:split:-"), [8.0, 34.5, 1.0]),
                offset_of(11, &wall("F4:split:+"), [18.0, 34.5, 1.0]),
            ],
            vec![10.5 * 2.5, 11.0 * 2.5],
        ),
        (
            vec![
                cut_through_end_wall(4, 10.0),
                offset_of(10, &wall("F3:inner(F1:-x),F4:-x"), [6.0, 34.5, 1.0]),
                offset_of(11, &wall("F3:inner(F1:+x),F4:+x"), [20.0, 34.5, 1.0]),
            ],
            vec![7.5 * 2.5, 8.0 * 2.5],
        ),
        (
            vec![chamfer("0.4"), offset_of(10, &strip, [2.7, 34.3, 1.25]), offset_of(11, END_WALL, [13.0, 34.5, 1.0])],
            vec![strip_area(0.4), 21.1 * 2.5],
        ),
        (
            vec![
                chamfer("1"),
                json!({"id": 5, "name": "Soft", "type": "fillet", "edge_names": [format!("{END_WALL}|{strip}")], "edges": [[3.5, 34.5, 1.25]], "radius": "0.3"}),
                offset_of(10, &strip, [2.9, 33.9, 1.25]),
            ],
            vec![strip_area(1.0) - strip_area(taken)],
        ),
    ];
    for (features, areas) in cases {
        let model = round_ended_shell(&features);
        let errors: Vec<_> = model.results.iter().filter_map(|result| result.error.as_ref()).collect();
        assert!(errors.is_empty(), "{}: {errors:?}", features[0]["name"]);
        for (id, area) in (10..).zip(areas) {
            let skin = solidcraft_kernel::measure(&model.state().body(&format!("Skin{id}")).unwrap().body).unwrap();
            assert!((skin.area - area).abs() < 1e-6, "{} Skin{id}: {} for {area}", features[0]["name"], skin.area);
        }
    }
}

/// A face is found by its name of today and by the one builds before #3438 gave it, each time alone,
/// beside the end wall, on its pieces and on a chamfer of it. The name of the whole round inside is
/// that round's, and its pieces', and no longer the wall's: a colour on it paints nothing else.
#[test]
fn a_name_beside_an_end_wall_finds_one_face_by_the_name_of_today_and_of_before() {
    let chamfer = json!({"id": 4, "name": "Chamfer", "type": "chamfer", "edge_names": [format!("F3:inner(F1:-x)|{END_WALL}")],
                         "edges": [[2.5, 34.5, 1.25]], "distance": "0.4"});
    for (later, rounds) in [(vec![], 1), (vec![cut_through_end_wall(4, 10.0)], 2), (vec![chamfer], 1)] {
        let model = round_ended_shell(&later);
        let state = model.state();
        let body = state.body("Body1").unwrap();
        let names = crate::naming::names(body);
        let (lookup, before) = (crate::name_lookup::FaceNameLookup::new(&names), names.as_guessed().unwrap());
        let count = names.faces.len();
        for face in 0..count {
            assert_eq!(lookup.matching_faces(&names.faces[face], count), [face], "{}", names.faces[face]);
            assert_eq!(lookup.look_faces(&names.faces[face], count), [face], "{}", names.faces[face]);
            assert_eq!(lookup.matching_faces(&before.faces[face], count), [face], "{}", before.faces[face]);
        }
        let inside = lookup.look_faces("F3:inner(F2:blend(F1:+y|F1:-z))", count);
        assert!(inside.len() == rounds && inside.iter().all(|face| body.body.planar_face(*face).is_none()), "{inside:?}");
    }
}

/// A reference saved to the whole end wall could mean either piece once a cut parts that wall, so it
/// is refused as any lost pick is, and never lands on one of them, or on the round beside them, in
/// silence. So is one saved to a piece whose cut is gone, and one to a piece that is two now.
#[test]
fn a_saved_name_of_an_end_wall_that_means_two_faces_now_is_refused() {
    let left = "F3:inner(F2:blend(F1:+y|F1:-z))#[F2:blend(F1:+y|F1:-z),F3:inner(F1:-x),F4:-x]";
    let (at, piece) = ([6.0, 34.5, 1.0], [5.0, 34.5, 1.0]);
    let designs = [
        vec![cut_through_end_wall(4, 10.0), offset_of(10, END_WALL, at)],
        vec![offset_of(10, left, piece)],
        vec![cut_through_end_wall(4, 14.0), cut_through_end_wall(5, 4.0), offset_of(10, left, piece)],
    ];
    for features in designs {
        let model = round_ended_shell(&features);
        let error = model.results.iter().find(|result| result.id == 10).and_then(|result| result.error.clone()).unwrap_or_default();
        assert!(error.ends_with("no longer exists as it was picked; reselect it"), "{error:?}");
        assert!(model.state().body("Skin10").is_none());
    }
}

/// The end wall can become part of another face of the same plane: here a Combine joins a tab to the
/// shell, whose side lies in the wall's plane and, the tab being the target, gives the face its name.
/// The chamfer a design saved on a corner of the wall, by the name the wall had before #3438, stays on
/// that corner and fills it from the opening up to the round inside, whose radius is 1: at a distance `u`
/// from the corner it is `0.4 - u` wide and `3.5 - sqrt(1 - u^2)` high.
#[test]
fn an_end_wall_joined_into_another_face_answers_to_the_name_designs_saved() {
    use cad_geom::det::DetMath;
    let tab = json!({"id": 4, "name": "Plate", "type": "box", "operation": "new_body", "body_names": ["Tab"],
                     "corner": [2.5, 34.5, -5.0], "length": "21.5", "width": "5.5", "height": "6"});
    let join = json!({"id": 5, "name": "Join", "type": "combine", "target": "Tab", "tools": ["Body1"], "operation": "join"});
    let chamfer = json!({"id": 6, "name": "Chamfer", "type": "chamfer", "edge_names": [format!("F3:inner(F1:-x)|{END_WALL}")],
                         "edges": [[2.5, 34.5, 1.25]], "distance": "0.4"});
    let volume = |later: &[serde_json::Value]| {
        let model = round_ended_shell(later);
        let errors: Vec<_> = model.results.iter().filter_map(|result| result.error.as_ref()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        let state = model.state();
        let body = state.body("Tab").unwrap();
        let names = crate::naming::names(body);
        let merged = names.info.iter().filter(|info| info.aliases.iter().any(|alias| alias == END_WALL)).count();
        assert_eq!(merged, 1, "{:?}", names.faces);
        body.body.volume_at(1e-3).unwrap()
    };
    let plain = volume(&[tab.clone(), join.clone()]);
    let change = volume(&[tab, join, chamfer]) - plain;
    let (t, chord) = (0.4f64, 0.84f64.sqrt());
    let want = 3.5 * t * t / 2.0 - t * (t * chord + t.det_asin()) / 2.0 + (1.0 - chord * chord * chord) / 3.0;
    assert!((change - want).abs() < 1e-6, "{change}, not {want}");
}

/// A damaged model cache can give each of many faces of one stem another name of before, and each of
/// them the others as the faces around it. Worked out as those builds did, they hold no more names
/// than were read, and few such names all stay.
#[test]
fn names_of_before_take_no_more_room_than_was_read() {
    for (count, held) in [(MOST_STEMS, MOST_STEMS * MOST_STEMS), (1000, 1000)] {
        let faces = (0..count).map(|i| format!("F3:wall#{i}")).collect();
        let info = |i| FaceInfo { guessed: Some(format!("F2:round{i}:old")), bounds: BTreeSet::from(["F3:wall".to_string()]), ..FaceInfo::default() };
        let names = Names::new(faces, (0..count).map(info).collect());
        let then = names.as_guessed().unwrap();
        assert_eq!(then.info.iter().map(|info| info.bounds.len()).sum::<usize>(), held, "{count} faces");
    }
}

/// Only a body with a face builds before #3438 named otherwise is named a second time, as they named
/// it: after each step of a timeline without such a wall (the rounded edge is not at the opening) not
/// once, and after each step of the same timeline with one, exactly once.
#[test]
fn only_a_body_with_a_face_named_otherwise_before_is_named_twice() {
    let later = [
        json!({"id": 4, "name": "Pocket", "type": "box", "operation": "cut", "participants": ["Body1"],
               "corner": [8.0, 8.0, 21.5], "length": "10", "width": "20", "height": "5"}),
        json!({"id": 5, "name": "Rim", "type": "fillet", "edge_names": ["F1:+z|F4:-y"], "edges": [[13.0, 8.0, 23.0]], "radius": "0.4"}),
        json!({"id": 6, "name": "Bore", "type": "hole", "face_names": ["F1:+z"], "position": [22.0, 31.0, 23.0], "direction": [0.0, 0.0, -1.0],
               "diameter": "3", "hole": {"type": "simple"}}),
        json!({"id": 7, "name": "Line", "type": "split_face", "face_names": ["F1:+z"], "faces": [[4.0, 4.0, 23.0]],
               "plane": {"type": "custom", "plane": {"origin": [0.0, 19.0, 0.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 0.0, 1.0]}}}),
        json!({"id": 8, "name": "Twin", "type": "mirror", "features": [], "bodies": ["Body1"], "combine": true,
               "plane": {"type": "custom", "plane": {"origin": [26.5, 0.0, 0.0], "x_dir": [0.0, 1.0, 0.0], "y_dir": [0.0, 0.0, 1.0]}}}),
    ];
    for (edge, at, twice) in [("F1:+y|F1:+z", [13.25, 38.0, 23.0], 0), ("F1:+y|F1:-z", [13.25, 38.0, 0.0], 1)] {
        for steps in 0..=later.len() {
            let model = rounded_shell(edge, at, &later[..steps]);
            let errors: Vec<_> = model.results.iter().filter_map(|result| result.error.as_ref()).collect();
            assert!(errors.is_empty(), "{edge}, {steps}: {errors:?}");
            let state = model.state();
            let body = state.body("Body1").unwrap();
            let (o, lineage) = (body.names.origin.as_ref().unwrap(), body.names.lineage().unwrap());
            derive(body, o, lineage).unwrap(); // (names the bodies it is made of, which keep their names)
            let before = NAMED_AS_BEFORE.with(|n| n.get());
            let names = derive(body, o, lineage).unwrap();
            assert_eq!(NAMED_AS_BEFORE.with(|n| n.get()) - before, twice, "{edge}, {steps} steps");
            assert_eq!(names.as_guessed().is_some(), twice == 1);
        }
    }
}
