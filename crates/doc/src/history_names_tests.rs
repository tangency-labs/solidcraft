use super::*;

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

#[test]
fn a_merged_face_takes_the_shared_stem_or_the_first_name_and_answers_to_the_others() {
    let m = merged(named(&["top#[a]", "top#[b]"])).unwrap();
    assert_eq!(m.name, "top");
    assert_eq!(m.aliases, vec!["top#[a]".to_string(), "top#[b]".to_string()]);
    let m = merged(named(&["top#1", "top#2"])).unwrap();
    assert_eq!(m.name, "top", "numbered pieces joined again");
    let m = merged(named(&["F2:top", "F9:top"])).unwrap();
    assert_eq!(m.name, "F2:top");
    assert_eq!(m.aliases, vec!["F9:top".to_string()]);
    let names = qualify(vec![m], &[]);
    assert_eq!(matches(&names, 0, "F9:top"), Some(Match::Alias));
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
    let m = merged(vec![side.clone(), other]).unwrap();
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
    let one = OperandNames { operand: &unnamed, body: None, names: Arc::default(), edges: OnceLock::new(), no_mesh: false };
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
    mixed.bodies = vec![overlap_body, exact_body];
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
        Lineage { history, operands, cap_pieces: Vec::new(), pieces: None }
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

mod knurl {
    use crate::knurl::KnurlPattern;
    use crate::{Document, FacePick, FeatureKind, Model, Operation, dir_expr, point_expr};
    use cad_geom::det::DetMath;
    use cad_values::Vec3;
    use serde_json::{Value, json};

    fn knurl_stock() -> (Document, Model, u64, u64, String) {
        let mut doc = Document::new("Knurl upstream references");
        for (name, expression) in [("stock_diameter", "30 mm"), ("stock_height", "28 mm")] {
            doc.add_user_param(name, expression, Some("mm"), None).unwrap();
        }
        let cylinder = doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: point_expr(Vec3::ZERO),
                    axis: dir_expr(Vec3::Z),
                    radius: "stock_diameter / 2".into(),
                    height: "stock_height".into(),
                    operation: Operation::NewBody,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let stock = model.state();
        let body = &stock.bodies[0];
        let pick = Vec3::new(15.0, 0.0, 14.0);
        let index = body.body.face_at_point(pick).unwrap().unwrap();
        let target = crate::naming::face_names(body)[index].clone();
        let knurl = doc
            .add_feature(
                FeatureKind::Knurl {
                    pattern: KnurlPattern::Straight,
                    body: body.name.clone().into(),
                    face: FacePick(pick),
                    pitch: "4.7 mm".into(),
                    depth: "0.3 mm".into(),
                    angle: "90 deg".into(),
                    offset: "3 mm".into(),
                    length: Some("20 mm".into()),
                },
                None,
            )
            .unwrap();
        doc.feature_mut(knurl).unwrap().face_names.push(target.clone());
        (doc, model, cylinder, knurl, target)
    }

    #[test]
    fn knurl_pattern_metadata_agrees_with_native_identifiers() {
        let expected = ["straight", "diagonal_left", "diagonal_right", "diamond_raised", "diamond_recessed", "cross_raised", "cross_recessed"];
        assert_eq!(KnurlPattern::ALL.map(KnurlPattern::id), expected);
        assert_eq!(KnurlPattern::default(), KnurlPattern::Straight);
        for (pattern, id) in KnurlPattern::ALL.into_iter().zip(expected) {
            assert_eq!(KnurlPattern::from_id(id), Some(pattern));
            assert_eq!(serde_json::to_value(pattern).unwrap(), json!(id));
            assert_eq!(serde_json::from_value::<KnurlPattern>(json!(id)).unwrap(), pattern);
            assert_eq!(pattern.is_available(), pattern == KnurlPattern::Straight);
            assert_eq!(pattern.unavailable_label_key().is_none(), pattern.is_available());
            assert_eq!(pattern.label_key(), format!("knurl.pattern.{id}"));
        }
        for bad in [json!(""), json!("future_knurl"), json!(null), json!(1)] {
            assert!(serde_json::from_value::<KnurlPattern>(bad).is_err());
        }
    }

    #[test]
    fn knurl_native_pattern_defaults_and_never_substitutes_unavailable_geometry() {
        let (doc, mut model, _, knurl, source) = knurl_stock();
        let text = doc.to_json();
        let mut native: Value = serde_json::from_str(&text).unwrap();
        let knurl_index = doc.feature_index(knurl).unwrap();
        assert_eq!(native["features"][knurl_index]["pattern"], "straight");
        let saved = Document::from_json(&text).unwrap();

        native["features"][knurl_index].as_object_mut().unwrap().remove("pattern");
        let before_pattern = Document::from_json(&native.to_string()).unwrap();
        assert_eq!(before_pattern.feature(knurl), saved.feature(knurl));
        assert_eq!(before_pattern.feature(knurl).unwrap().face_names, [source]);
        assert!(matches!(&before_pattern.feature(knurl).unwrap().kind,
            FeatureKind::Knurl { pattern: KnurlPattern::Straight, pitch, .. } if pitch.as_ref() == "4.7 mm"));
        model.evaluate(&before_pattern);
        assert!(model.result(knurl).unwrap().error.is_none());
        let valid_volume = solidcraft_kernel::measure(&model.state().bodies[0].body).unwrap().volume;

        native["features"][knurl_index]["pattern"] = json!("diagonal_left");
        let unavailable = Document::from_json(&native.to_string()).unwrap();
        model.evaluate(&unavailable);
        let failure = model.result(knurl).unwrap().error.as_deref().unwrap();
        assert!(failure.contains("diagonal_left") && failure.contains("not implemented"), "{failure}");
        assert!(!model.state().knurl_reports.contains_key(&knurl));
        let stock = model.state();
        assert_eq!(stock.bodies.len(), 1);
        let stock_volume = solidcraft_kernel::measure(&stock.bodies[0].body).unwrap().volume;
        assert!((stock_volume - std::f64::consts::PI * 15.0f64.det_powi(2) * 28.0).abs() < 1e-6);
        assert!(stock_volume > valid_volume);
        let saved_unavailable: Value = serde_json::from_str(&unavailable.to_json()).unwrap();
        assert_eq!(saved_unavailable["features"][knurl_index]["pattern"], "diagonal_left");
        model.evaluate(&saved);
        assert!(model.result(knurl).unwrap().error.is_none());
        assert!((solidcraft_kernel::measure(&model.state().bodies[0].body).unwrap().volume - valid_volume).abs() < 1e-6);

        native["features"][knurl_index]["pattern"] = json!("future_knurl");
        let error = Document::from_json(&native.to_string()).unwrap_err().to_string();
        assert!(error.contains("future_knurl"), "{error}");
        native["format"] = json!(crate::format::format_string(crate::format::FORMAT + 1));
        let newer = Document::from_json(&native.to_string()).unwrap();
        assert!(matches!(newer.feature(knurl).unwrap().kind, FeatureKind::NewerFileFeature { .. }));
        let saved_newer: Value = serde_json::from_str(&newer.to_json()).unwrap();
        assert_eq!(saved_newer["features"][knurl_index]["pattern"], "future_knurl");
    }

    #[test]
    fn knurl_keeps_the_selected_cylinder_when_upstream_size_and_pose_change() {
        let (mut doc, mut model, cylinder, knurl, target) = knurl_stock();
        for (diameter, count) in [(30.0, 20), (32.0, 21), (40.0, 27), (30.0, 20)] {
            doc.set_param("stock_diameter", &format!("{diameter} mm"), Some("mm"), None).unwrap();
            model.evaluate(&doc);
            assert!(model.result(knurl).unwrap().error.is_none(), "{:?}", model.result(knurl).unwrap().error);
            let state = model.state();
            let actual = state.knurl_reports[&knurl];
            let radius = diameter / 2.0;
            let root = radius - 0.3;
            assert_eq!(actual.groove_count, count);
            assert!((actual.effective_pitch - std::f64::consts::TAU * radius / f64::from(count)).abs() < 1e-9);
            assert!((actual.root_diameter - 2.0 * root).abs() < 1e-9);
            assert_eq!(doc.feature(knurl).unwrap().face_names, [target.as_str()]);
            // In a radial section, each flank meets the circle at (root + y, ±y).
            // The circular sector less the triangle from the axis to the two mouths and root
            // has area r² asin(y/r) - root*y.
            let mouth_half = ((2.0 * radius * radius - root * root).sqrt() - root) / 2.0;
            let groove_area = radius * radius * (mouth_half / radius).det_asin() - root * mouth_half;
            let expected = std::f64::consts::PI * radius * radius * 28.0 - groove_area * 20.0 * f64::from(count);
            let [body] = state.bodies.as_slice() else { panic!("one stock solid expected") };
            assert_eq!(body.body.material_region_count(), 1);
            assert!(body.body.validity().is_empty());
            assert!((solidcraft_kernel::measure(&body.body).unwrap().volume - expected).abs() < 1e-6);
        }

        doc.set_param("stock_height", "35 mm", Some("mm"), None).unwrap();
        let origin = Vec3::new(50.0, 25.0, -10.0);
        let FeatureKind::Cylinder { base, axis, .. } = &mut doc.feature_mut(cylinder).unwrap().kind else {
            panic!("the stock feature must be a Cylinder")
        };
        (*base, *axis) = (point_expr(origin), dir_expr(Vec3::X));
        model.evaluate(&doc);
        assert!(model.result(knurl).unwrap().error.is_none(), "{:?}", model.result(knurl).unwrap().error);
        let state = model.state();
        assert_eq!(state.knurl_reports[&knurl].groove_count, 20);
        let body = &state.bodies[0];
        let middle_root = root_edge(body, knurl, 20, Vec3::ZERO).1.point;
        assert!((middle_root.x - 63.0).abs() < 1e-8);
        assert!(((middle_root.y - origin.y).det_hypot(middle_root.z - origin.z) - 14.7).abs() < 1e-8);

        let FeatureKind::Knurl { length, offset, .. } = &mut doc.feature_mut(knurl).unwrap().kind else {
            panic!("the feature under test must be a Knurl")
        };
        (*length, *offset) = (None, "0 mm".into());
        for (height, centre) in [(35, 67.5), (38, 69.0)] {
            doc.set_param("stock_height", &format!("{height} mm"), Some("mm"), None).unwrap();
            model.evaluate(&doc);
            assert!(model.result(knurl).unwrap().error.is_none(), "{:?}", model.result(knurl).unwrap().error);
            let state = model.state();
            let (_, edge) = root_edge(&state.bodies[0], knurl, 20, Vec3::ZERO);
            assert!((edge.point.x - centre).abs() < 1e-8);
            assert_eq!(doc.feature(knurl).unwrap().face_names, [target.as_str()]);
        }
    }

    fn root_edge(body: &crate::ModelBody, feature: u64, count: u32, near: Vec3) -> (String, crate::naming::EdgeHit) {
        let segment = 2 * count * (count - 1);
        let name = format!("F{feature}:knurl:{segment}|F{feature}:knurl:{}", segment + 1);
        let picked = crate::naming::locate_edge(body, &name, near).unwrap();
        (name, picked)
    }

    #[test]
    fn knurl_retires_topology_that_a_new_groove_count_or_band_removes() {
        use crate::naming::{edge_names, face_names, locate_edge, locate_face_on_body, locate_one};
        let (mut doc, mut model, _, knurl, cylinder_side) = knurl_stock();
        model.evaluate(&doc);
        let original = model.state();
        let b = &original.bodies[0];
        let (root, old_edge) = root_edge(b, knurl, 20, Vec3::ZERO);
        let flank = format!("F{knurl}:knurl:760");
        let end = format!("F{knurl}:knurl:762");
        let cap = face_names(b).iter().find(|name| name.ends_with(":top")).unwrap().clone();
        let check = |st: &crate::ModelState, name: &str| locate_face_on_body(st, Some(&b.name), name, Vec3::ZERO);
        assert!(old_edge.verified);
        assert!(check(&original, &flank).unwrap().verified);
        assert!(check(&original, &end).is_some());
        assert!(check(&original, &cap).is_some());
        let side = locate_one(&original, Some(&b.name), &cylinder_side).expect("the periodic stock skin retains the whole-cylinder reference");
        assert!(side.verified);
        assert_eq!(face_names(b)[side.face], cylinder_side);
        let unchanged_count = [
            ("4.8 mm", "0.2 mm", "0 mm", Some("20 mm"), 10.0, false),
            ("4.7 mm", "0.3 mm", "0 mm", None, 14.0, false),
            ("4.7 mm", "0.3 mm", "3 mm", Some("20 mm"), 13.0, true),
        ];
        for (pitch_expr, depth_expr, start, span, edge_z, cap_present) in unchanged_count {
            let FeatureKind::Knurl { pitch, depth, offset, length, .. } = &mut doc.feature_mut(knurl).unwrap().kind else {
                panic!("the feature under test must be a Knurl")
            };
            (*pitch, *depth, *offset, *length) = (pitch_expr.into(), depth_expr.into(), start.into(), span.map(Into::into));
            model.evaluate(&doc);
            assert!(model.result(knurl).unwrap().error.is_none(), "{:?}", model.result(knurl).unwrap().error);
            let st = model.state();
            let next = locate_edge(&st.bodies[0], &root, Vec3::ZERO).unwrap();
            assert!(next.verified);
            assert!((next.point.z - edge_z).abs() < 1e-8);
            assert!(check(&st, &flank).unwrap().verified);
            assert_eq!(check(&st, &end).is_some(), cap_present);
            assert!(check(&st, &cap).is_some());
        }

        let FeatureKind::Knurl { pitch, .. } = &mut doc.feature_mut(knurl).unwrap().kind else { panic!("the feature under test must be a Knurl") };
        *pitch = "4.5 mm".into();
        model.evaluate(&doc);
        let changed = model.state();
        assert_eq!(changed.knurl_reports[&knurl].groove_count, 21);
        assert!(check(&changed, &flank).is_none());
        assert!(check(&changed, &end).is_none());
        assert!(locate_edge(&changed.bodies[0], &root, old_edge.point).is_err());
        let saved = Document::from_json(&doc.to_json()).unwrap();
        let mut reopened = Model::new();
        reopened.evaluate(&saved);
        assert_eq!(face_names(&changed.bodies[0]), face_names(&reopened.state().bodies[0]));
        assert_eq!(edge_names(&changed.bodies[0]), edge_names(&reopened.state().bodies[0]));
    }

    #[test]
    fn knurl_reports_which_face_to_reselect_after_the_upstream_face_is_removed() {
        let (mut doc, mut model, cylinder, knurl, target) = knurl_stock();
        doc.marker = doc.features.iter().position(|feature| feature.id == knurl);
        let independent = doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: point_expr(Vec3::new(50.0, 0.0, 0.0)),
                    axis: dir_expr(Vec3::Z),
                    radius: "15 mm".into(),
                    height: "28 mm".into(),
                    operation: Operation::NewBody,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        doc.marker = None;
        model.evaluate(&doc);
        assert!(model.state().knurl_reports.contains_key(&knurl));
        let original = doc.feature(cylinder).unwrap().kind.clone();
        doc.feature_mut(cylinder).unwrap().kind = FeatureKind::Box {
            corner: point_expr(Vec3::new(-15.0, -15.0, 0.0)),
            length: "30 mm".into(),
            width: "30 mm".into(),
            height: "28 mm".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        model.evaluate(&doc);
        let error = model.result(knurl).unwrap().error.as_deref().unwrap();
        assert_eq!(crate::reselect_parts(error).map(|(_, name)| name), Some(target.as_str()), "{error}");
        let state = model.state();
        assert!(!state.knurl_reports.contains_key(&knurl));
        assert_eq!(state.bodies.len(), 2);
        let other = state.bodies.iter().find(|body| body.feature == independent).unwrap();
        assert!((solidcraft_kernel::measure(&other.body).unwrap().volume - std::f64::consts::PI * 15.0f64.det_powi(2) * 28.0).abs() < 1e-6);
        doc.feature_mut(cylinder).unwrap().kind = original;
        model.evaluate(&doc);
        assert!(model.result(knurl).unwrap().error.is_none());
        assert_eq!(model.state().knurl_reports[&knurl].groove_count, 20);
    }
}
