use super::*;

fn face(s: &str) -> FaceName {
    let f = FaceName::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"));
    assert_eq!(f.to_string(), s, "writes back");
    f
}

fn edge(s: &str) -> EdgeName {
    let e = EdgeName::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"));
    assert_eq!(e.to_string(), s, "writes back");
    e
}

/// A name in the older form (a nested name after a colon), read as it was.
fn old(s: &str) -> FaceName {
    FaceName::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"))
}

/// An edge in the older form, read as it was.
fn old_edge(s: &str) -> EdgeName {
    EdgeName::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"))
}

fn made(feature: u64, role: Role) -> FaceName {
    FaceName { base: Base::Made { feature: FeatureId(feature), role }, suffixes: Vec::new() }
}

fn other(role: &str) -> Role {
    Role::Other(role.into())
}

#[test]
fn roles_are_typed_and_the_rest_kept_as_written() {
    assert_eq!(face("F2:top"), made(2, Role::Top));
    assert_eq!(face("F4:side#1").stem(), made(4, Role::Wall));
    assert_eq!(face("F2:side:l4"), made(2, Role::Side { profile: None, curve: "l4".into() }));
    assert_eq!(face("F2:side:s1.l4"), made(2, Role::Side { profile: Some(1), curve: "l4".into() }));
    assert_eq!(face("F3:+x"), made(3, Role::BoxFace { axis: Axis::X, high: true }));
    assert_eq!(face("F3:-z"), made(3, Role::BoxFace { axis: Axis::Z, high: false }));
    assert_eq!(face("F2:face:7"), made(2, Role::Index(7)));
    assert_eq!(face("F9:cap:high:0"), made(9, other("cap:high:0")));
    assert_eq!(face("F12:boss:side:3"), made(12, other("boss:side:3")));
    assert_eq!(face("Body1:face:3").base, Base::BodyFace { body: "Body1".into(), index: 3 });
    assert_eq!(face("Plate:rim.end").base, Base::Other("Plate:rim.end".into()));
    // Numbers that would not write back the same stay text.
    assert_eq!(face("F2:side:s01.l4"), made(2, Role::Side { profile: None, curve: "s01.l4".into() }));
}

#[test]
fn pieces_copies_and_numbered_pieces() {
    let p = face("F2:top#[F2:side:l2,F4:side:l2]");
    let Some(Suffix::Piece(q)) = p.suffixes.first() else { panic!("{p:?}") };
    assert_eq!(q.around().len(), 2);
    assert_eq!(p.stem(), made(2, Role::Top));
    assert!(matches!(face("F2:top#[F4:side:l2]#1").suffixes.as_slice(), [Suffix::Piece(Qualifier { tie: Some(1), .. })]));
    assert_eq!(face("F2:top#2").suffixes, vec![Suffix::Numbered(2)]);
    let c = face("F2:side:l1@F7.2");
    assert_eq!(c.suffixes, vec![Suffix::Copy { feature: FeatureId(7), instance: 2 }]);
    assert_eq!(c.feature(), Some(FeatureId(7)));
    assert_eq!(face("F2:side:l1@F7.2#[F8:x]").stem(), c);
    assert!(Qualifier::new(Vec::new(), None).is_none());
}

/// The fillet rounds an edge of a piece the slot made before it: the qualifier is the
/// piece's (corpus `naming-split-pieces`).
#[test]
fn a_blend_of_an_earlier_piece_keeps_the_qualifier_inside() {
    let f = face("F5:blend(F2:side:l2|F2:top#[F2:side:l2,F4:side:l2])");
    let Base::Blend { feature: FeatureId(5), rounds: Rounds::Edge(e) } = &f.base else { panic!("{f:?}") };
    assert!(f.suffixes.is_empty());
    assert_eq!(e.faces[1].stem(), made(2, Role::Top));
    assert_eq!(e.faces[1].suffixes.len(), 1);
}

/// A slot cut after the fillet splits the fillet face: the qualifier, naming the later slot,
/// is the fillet face's.
#[test]
fn a_blend_split_by_a_later_cut_takes_the_qualifier() {
    let f = face("F4:blend(F3:+x|F3:+z)#[F3:-y,F5:-y]");
    let Base::Blend { feature: FeatureId(4), rounds: Rounds::Edge(e) } = &f.base else { panic!("{f:?}") };
    assert_eq!(e.faces[1], made(3, Role::BoxFace { axis: Axis::Z, high: true }));
    assert!(matches!(f.suffixes.as_slice(), [Suffix::Piece(_)]));
    // Copied by a later pattern, then split: both are the blend face's, in order.
    let g = face("F4:blend(F3:+x|F3:+z)@F6.1#[F7:a]");
    assert!(matches!(g.suffixes.as_slice(), [Suffix::Copy { feature: FeatureId(6), .. }, Suffix::Piece(_)]));
    assert_eq!(g.feature(), Some(FeatureId(6)));
}

/// What the text cannot tell: a later cut told apart only by older faces reads as a piece of
/// the inner face.
#[test]
fn a_later_cut_told_apart_by_older_faces_reads_as_the_inner_faces() {
    let f = face("F4:blend(F3:+x|F3:+z#[F3:-y])");
    let Base::Blend { rounds: Rounds::Edge(e), .. } = &f.base else { panic!("{f:?}") };
    assert!(f.suffixes.is_empty() && e.faces[1].suffixes.len() == 1);
}

/// The same face, read two ways: the name inside the parentheses ends at its `)`, so a
/// qualifier inside them is the nested name's and one after them the outer face's. The two
/// faces of the corpus's two designs therefore no longer read alike (#5857).
#[test]
fn a_nested_name_in_parentheses_says_which_face_a_qualifier_qualifies() {
    // The fillet rounds an edge of a piece the slot made before it: the qualifier is inside.
    let inside = face("F3:blend(F1:+x|F1:+z#[F1:+x,F2:+x])");
    let Base::Blend { rounds: Rounds::Edge(e), .. } = &inside.base else { panic!("{inside:?}") };
    assert!(inside.suffixes.is_empty());
    assert_eq!(e.faces[1].suffixes.len(), 1);
    // A slot cut after the fillet splits the fillet face: the qualifier is after the `)`.
    let outside = face("F2:blend(F1:+x|F1:+z)#[F1:+y,F3:+y]");
    let Base::Blend { rounds: Rounds::Edge(e), .. } = &outside.base else { panic!("{outside:?}") };
    assert!(e.faces[1].suffixes.is_empty());
    assert_eq!(outside.suffixes.len(), 1);
    // Two names of the same shape, two different faces.
    assert_ne!(inside.to_string(), outside.to_string());
    // And the older form reads each of them as it did.
    assert_eq!(old("F3:blend:F1:+x|F1:+z#[F1:+x,F2:+x]"), inside);
    assert_eq!(old("F2:blend:F1:+x|F1:+z#[F1:+y,F3:+y]"), outside);
}

#[test]
fn edges_split_into_their_two_faces() {
    let e = edge("F2:side:l1|F2:side:l2");
    assert_eq!(e.faces[0], made(2, Role::Side { profile: None, curve: "l1".into() }));
    assert_eq!(edge("F2:side:l1|F2:top~1").tie, Some(1));
    // The blend face first: the whole blend name, then the slot's wall.
    let e = edge("F4:blend(F3:+x|F3:+z)#[F3:-y,F5:-y]|F5:-y");
    assert_eq!(e.faces[0].to_string(), "F4:blend(F3:+x|F3:+z)#[F3:-y,F5:-y]");
    assert_eq!(e.faces[1], made(5, Role::BoxFace { axis: Axis::Y, high: false }));
    // The blend face second.
    let e = edge("F2:side:l1|F5:blend(F2:side:l2|F2:top#[F2:side:l2,F4:side:l2])");
    assert!(matches!(e.faces[1].base, Base::Blend { feature: FeatureId(5), .. }));
    // A blend of a blend's edge.
    let e = edge("F6:blend(F4:blend(a|b)|c)|d");
    let Base::Blend { rounds: Rounds::Edge(inner), .. } = &e.faces[0].base else { panic!("{e:?}") };
    assert!(matches!(inner.faces[0].base, Base::Blend { feature: FeatureId(4), .. }));
    assert_eq!(e.faces[1].base, Base::Other("d".into()));
    // A `~k` ending the edge numbers it, not the blend's edge.
    let e = edge("F2:x|F5:blend(a|b)~1");
    assert_eq!(e.tie, Some(1));
    assert!(matches!(&e.faces[1].base, Base::Blend { rounds: Rounds::Edge(b), .. } if b.tie.is_none()));
    // A blend named by its edge's index.
    assert_eq!(edge("F5:blend(3)|F2:top").faces[0].base, Base::Blend { feature: FeatureId(5), rounds: Rounds::Index(3) });
}

#[test]
fn inner_walls_nest_a_face() {
    let f = face("F3:inner(F2:top#[F2:side:l2])");
    let Base::Inner { feature: FeatureId(3), offsets } = &f.base else { panic!("{f:?}") };
    assert_eq!(offsets.stem(), made(2, Role::Top));
}

/// A sheet's corner relief wall holds the edge between the rims its two bends stand on, as a
/// blend holds the edge it rounds: one face, whatever `|` its edge holds, its role kept as
/// written; an edge beside it is two faces, and a qualifier after the `)` is the wall's own.
#[test]
fn a_relief_wall_holds_the_edge_of_its_corner() {
    let corner = "F4:relief(F2:side:l1|F2:side:l2)";
    let f = face(&format!("{corner}#[F2:bottom,F2:top]#1"));
    assert!(matches!(f.suffixes.as_slice(), [Suffix::Piece(Qualifier { tie: Some(1), .. })]));
    assert_eq!(f.stem(), made(4, other("relief(F2:side:l1|F2:side:l2)")));
    let e = edge(&format!("F2:top|{corner}#[F4:bend.inner:F2:side:l1]"));
    assert_eq!(e.faces.len(), 2);
    assert_eq!(e.faces[1].stem().to_string(), corner);
    // Its edge must read.
    assert!(FaceName::parse("F4:relief(F2:side:l1|)").is_err());
}

/// A converted sheet's rim holds the edge of the body it was (`F3:side(…)`), and a wing bent up
/// from it is told apart by that rim (`F4:edge:…`, #38345): both read, and a copy's features take
/// the place of the ones copied inside them too, as in a relief wall.
#[test]
fn a_converted_rim_and_the_wing_on_it_are_copied_with_the_features_inside_them() {
    let rim = "F3:side(F2:side:l2|F2:top)";
    assert_eq!(face(rim), made(3, other("side(F2:side:l2|F2:top)")));
    let wing = format!("F4:top#[F4:edge:{rim}]");
    let read = face(&wing);
    let [Suffix::Piece(q)] = read.suffixes.as_slice() else { panic!("{wing}") };
    assert_eq!(q.around, [made(4, other(&format!("edge:{rim}")))]);
    assert_eq!(edge(&format!("{wing}|{rim}#1")).faces.len(), 2);
    let ids = std::collections::BTreeMap::from([(2, 12), (3, 13), (4, 14)]);
    let copied = |name: &str| face(name).map(&mut |id, _| ids.get(&id.0).map(|n| FeatureId(*n)), &mut |_| None).map(|n| n.to_string());
    assert_eq!(copied(rim).as_deref(), Some("F13:side(F12:side:l2|F12:top)"));
    assert_eq!(copied(&wing).as_deref(), Some("F14:top#[F14:edge:F13:side(F12:side:l2|F12:top)]"));
    assert_eq!(copied("F4:relief(F2:side:l1|F2:side:l2)#1").as_deref(), Some("F14:relief(F12:side:l1|F12:side:l2)#1"));
    // The side of a converted sheet opposite the face it was.
    assert_eq!(copied("F3:bottom:F2:top").as_deref(), Some("F13:bottom:F12:top"));
    assert_eq!(copied("F3:bottom:F2:top#[F3:side(F2:side:l2|F2:top)]").as_deref(), Some("F13:bottom:F12:top#[F13:side(F12:side:l2|F12:top)]"));
    assert_eq!(copied("F3:bottom:F9:top").as_deref(), Some("F13:bottom:F9:top"), "no copy of F9: as written");
    // A name inside them that has no copy leaves the whole without one.
    assert_eq!(copied("F3:side(F9:side:l2|F2:top)"), None);
}

#[test]
fn what_made_a_face_and_its_kind() {
    assert_eq!(made_by("F2:side:l1@F7.2"), Some(2));
    assert_eq!(made_by("F3:inner(F5:blend(a|b))"), Some(3));
    assert_eq!(made_by("Body1:face:3"), None);
    assert_eq!(split_feature("F12:boss:side:3"), Some((12, "boss:side:3")));
    // A blend named only inside another name is not one.
    assert!(is_blend("F5:blend(F2:x|F2:y#[F6:z])"));
    assert!(!is_blend("F2:top#[F5:blend(a|b)]"));
    assert!(!is_blend("F3:inner(F5:blend(a|b))"));
    // A copy only inside a blend's edge doesn't make the blend face a copy.
    assert!(is_copy("F2:side:l1@F7.2#[F8:x]"));
    assert!(!is_copy("F5:blend(F2:x@F3.1|F2:y)"));
    assert!(is_numbered_piece("F2:top#2") && is_numbered_piece("F2:top#[F4:x]#1"));
    assert!(!is_numbered_piece("F5:blend(F2:top#2|F2:x)") && !is_numbered_piece("F2:top#[F4:x]"));
    assert!(is_wall("F4:side") && !is_wall("F4:side#1") && !is_wall("F5:blend(F4:side:l2|F4:side)"));
}

/// A shell's inner wall split by a later cut: the qualifier, naming the cut, is the wall's.
#[test]
fn an_inner_wall_split_by_a_later_cut_takes_the_qualifier() {
    let f = face("F3:inner(F2:top)#[F2:side:l2,F6:x]");
    assert!(matches!(f.suffixes.as_slice(), [Suffix::Piece(_)]));
    assert_eq!(f.stem().to_string(), "F3:inner(F2:top)");
}

#[test]
fn features_in_text_order() {
    let ids = |s: &str| face(s).features().into_iter().map(|f| f.0).collect::<Vec<_>>();
    assert_eq!(ids("F3:inner(F2:blend(F1:+y|F1:-x))"), vec![3, 2, 1, 1]);
    assert_eq!(ids("F82:-z@F84.2"), vec![82, 84]);
    assert_eq!(ids("F2:top#[F2:side:l2,F4:side:l2]"), vec![2, 2, 4]);
    assert_eq!(ids("F1:side:曲線F10"), vec![1]);
    assert!(ids("Body1:face:3").is_empty());
    // A sheet's roles name an edge or a rim; a face a role is only written after is not counted.
    assert_eq!(ids("F4:relief(F2:side:l1|F3:side:l2)#1"), vec![4, 2, 3]);
    assert_eq!(ids("F4:top#[F4:edge:F3:side(F2:side:l2|F2:top)]"), vec![4, 4, 3, 2, 2]);
    assert_eq!(ids("F13:bottom:F2:top"), vec![13]);
}

#[test]
fn feature_ids_map_everywhere_but_role_text() {
    let ids = std::collections::BTreeMap::from([(2, 12), (5, 15)]);
    let mapped = map_features("F5:blend(F2:side:l2|F2:top#[F2:side:l2,F4:side:l2])@F2.1", &ids);
    assert_eq!(mapped.as_deref(), Some("F15:blend(F12:side:l2|F12:top#[F12:side:l2,F4:side:l2])@F12.1"));
    // Where an id sits: a name's ids must map, a qualifier's may stay.
    let f = face("F2:top#[F9:x]");
    let strict = f.map(
        &mut |id, place| match place {
            Place::Name => ids.get(&id.0).map(|n| FeatureId(*n)),
            Place::Qualifier => Some(ids.get(&id.0).map_or(id, |n| FeatureId(*n))),
        },
        &mut |_| None,
    );
    assert_eq!(strict.map(|f| f.to_string()).as_deref(), Some("F12:top#[F9:x]"));
    assert!(face("F9:top").map(&mut |id, _| ids.get(&id.0).map(|n| FeatureId(*n)), &mut |_| None).is_none());
    let body = face("Body1:face:3").map(&mut |id, _| Some(id), &mut |b| (b == "Body1").then(|| "Body2".to_string()));
    assert_eq!(body.map(|f| f.to_string()).as_deref(), Some("Body2:face:3"));
}

#[test]
fn errors_say_where() {
    assert_eq!(EdgeName::parse("F2:top|"), Err(NameError::Expected { at: 7, what: "a face" }));
    assert_eq!(FaceName::parse("F2:top#[F3:x"), Err(NameError::Expected { at: 12, what: "`,` or `]` in a piece's faces" }));
    assert_eq!(FaceName::parse("a|b"), Err(NameError::Expected { at: 1, what: "the end of the name" }));
    assert_eq!(FaceName::parse(""), Err(NameError::Expected { at: 0, what: "a face" }));
    assert_eq!(FaceName::parse("F2:blend("), Err(NameError::Expected { at: 9, what: "`)`" }));
}

/// Each side of an edge nests as deep as a name may, whichever face comes first and also where the other
/// one is a blend in the older form, which could hold it. That takes a reading of each side at no more
/// places than names nest, however long the name is and however many blends follow each other.
#[test]
fn each_side_of_an_edge_nests_as_deep_as_a_name() {
    let inner = |deep: usize| format!("{}F2:top{}", "F1:inner(".repeat(deep), ")".repeat(deep));
    let reads = || FACE_PARSES.with(|n| n.get());
    assert!(FaceName::parse(&inner(MAX_DEPTH)).is_ok());
    assert_eq!(FaceName::parse(&inner(MAX_DEPTH + 1)), Err(NameError::TooDeep));
    // A blend of one face, and as many blends of blends as a name holds.
    let most = format!("{}F2:top", "F5:blend:".repeat(MAX_DEPTH / 2));
    for blend in ["F45:blend:F2:top", &most] {
        assert!(FaceName::parse(blend).is_ok(), "{blend}");
        for deep in [0, MAX_DEPTH - 1, MAX_DEPTH, MAX_DEPTH + 1, 100 * MAX_DEPTH] {
            let other = inner(deep);
            for (one, two) in [(blend, other.as_str()), (other.as_str(), blend)] {
                let wanted = if deep <= MAX_DEPTH { vec![one.len()] } else { Vec::new() };
                assert_eq!(EdgeName::splits(&format!("{one}|{two}")), wanted, "{blend}, {deep} deep, first: {}", one == blend);
            }
        }
    }
    // And each is as long as a name may be: the two halves of a name are 1 MiB each at most.
    let sized = |face: &str, len: usize| format!("{face}{}", "x".repeat(len - face.len()));
    for (one, two) in [("F2:side:", "F3:side:"), ("F45:blend:F2:side:", "F3:side:"), ("F2:side:", "F45:blend:F3:side:")] {
        for (first, second) in [(0, 0), (1, 0), (0, 1), (MAX_NAME_LEN - 100, 0), (0, MAX_NAME_LEN - 100)] {
            // The one side is that much longer than a name may be, or the other shorter by as much.
            let long = |more: usize| if more == 1 { MAX_NAME_LEN + 1 } else { MAX_NAME_LEN - more };
            let name = format!("{}|{}", sized(one, long(first)), sized(two, long(second)));
            let wanted = if first == 1 || second == 1 { Vec::new() } else { vec![long(first)] };
            assert_eq!(EdgeName::splits(&name), wanted, "{one} of {} bytes and {two} of {}", long(first), long(second));
        }
    }
    // Blends that each hold the next one as their second face, `most` of them in a name: each takes two
    // levels, and a piece one more.
    let piece = format!("F1:+z#[{}]", vec!["F1:+x"; 40].join(","));
    for (face, most) in [("F2:top", MAX_DEPTH / 2), (&piece, (MAX_DEPTH - 1) / 2)] {
        let blend = format!("F5:blend:{face}");
        for many in [2, most, most + 1, 2 * most, 2 * most + 1, 3000] {
            let wanted: Vec<usize> =
                (1..many).filter(|first| *first <= most && many - first <= most).map(|first| first * (blend.len() + 1) - 1).collect();
            let before = reads();
            assert_eq!(EdgeName::splits(&vec![blend.as_str(); many].join("|")), wanted, "{many} blends of {} bytes", blend.len());
            assert!(reads() - before <= 2 * MAX_DEPTH, "{many} blends: {} readings", reads() - before);
        }
    }
}

#[test]
fn hostile_names_never_panic() {
    let long = "x".repeat(MAX_NAME_LEN + 1);
    let deep = format!("{}x{}", "F1:inner(".repeat(64), ")".repeat(64));
    let deep_pieces = format!("x{}{}", "#[x".repeat(64), "]".repeat(64));
    for s in [
        "",
        "|",
        "||",
        "#[",
        "#[]",
        "x#[",
        "x#[]",
        "x#[y",
        "x#[y,",
        "]",
        "x]",
        "F1:blend:",
        "F1:blend:x",
        "F1:blend:x|",
        "F1:blend(",
        "F1:blend()",
        "F1:inner(",
        "F1:blend(a|b",
        "F1:relief(",
        "F1:relief()",
        "F1:relief(a|b",
        "F1:relief(a|b)x",
        "F1:side(",
        "F1:side(a|b)x",
        "F1:edge:F2",
        "F1:edge:F2:",
        "F1:edge:F2:side(a|b)#1",
        "@F",
        "x@F1.",
        "x@F",
        "x~",
        "x|y~",
        "x|y~01",
        "F01:top",
        "x#0x",
        "F99999999999999999999999:top",
        "x#99999999999",
        "\u{1F600}|\u{1F601}",
        long.as_str(),
        deep.as_str(),
        deep_pieces.as_str(),
    ] {
        // Whatever reads back reads as the same name, in the current form.
        if let Ok(f) = FaceName::parse(s) {
            let back = FaceName::parse(&f.to_string()).unwrap_or_else(|e| panic!("{f}: {e}"));
            assert_eq!(back, f, "reads back as the same name: {s}");
        }
        if let Ok(e) = EdgeName::parse(s) {
            let back = EdgeName::parse(&e.to_string()).unwrap_or_else(|err| panic!("{e}: {err}"));
            assert_eq!(back, e, "reads back as the same edge: {s}");
        }
    }
    assert_eq!(FaceName::parse(&long), Err(NameError::TooLong));
    assert_eq!(FaceName::parse(&deep), Err(NameError::TooDeep));
    assert_eq!(FaceName::parse(&deep_pieces), Err(NameError::TooDeep));
    // An open boundary's edge has one face; an edge three faces meet at, three.
    assert_eq!(edge("F2:top").faces.len(), 1);
    assert_eq!(edge("x|y|z").faces.len(), 3);
    // A blend's edge is the edge it rounds; the rest of the name is the outer edge's.
    let e = edge("F5:blend(a|b|c)");
    assert!(matches!(&e.faces[0].base, Base::Blend { rounds: Rounds::Edge(inner), .. } if inner.faces.len() == 3) && e.faces.len() == 1);
    // In the older form the two are not told apart, and the third face is the outer edge's.
    let e = old_edge("F5:blend:a|b|c");
    assert!(matches!(&e.faces[0].base, Base::Blend { rounds: Rounds::Edge(inner), .. } if inner.faces.len() == 2) && e.faces.len() == 2);
    // A fillet on an open boundary's edge.
    assert!(matches!(face("F1:blend(F10:start)").base, Base::Blend { rounds: Rounds::Edge(ref e), .. } if e.faces.len() == 1));
}

#[test]
fn a_text_that_cannot_be_written_into_a_name_whole_is_told() {
    // A curve's id goes into the name of the faces the curve makes, so it has to come
    // back out of the name as itself (#5858).
    for good in ["c1", "l4", "s01.l4", "c-1", "c_1", "a.b", "x"] {
        assert!(text_fits_name(good), "`{good}` fits a name");
    }
    for bad in ["c|1", "c,1", "c~1", "c]1", "c#1", "c(1", "c)1", "", "s1.l4"] {
        assert!(!text_fits_name(bad), "`{bad}` does not fit a name");
    }
}

/// Names go in the order of the numbers in them, wherever they stand, and have a fixed order where the
/// numbers are the same.
#[test]
fn names_are_ordered_by_their_numbers() {
    let ordered = [
        "F1:+x",
        "F1:+x#2",
        "F1:+x#10",
        "F2:side:l2",
        "F2:side:l10",
        "F4:blend(F1:+x|F2:side:l9)",
        "F4:blend(F1:+x|F12:top)",
        "F12:side",
        "F99999999999999999999998:top",
        "F99999999999999999999999:top",
    ];
    for (at, a) in ordered.iter().enumerate() {
        for (other, b) in ordered.iter().enumerate() {
            assert_eq!(by_number(a).cmp(&by_number(b)), at.cmp(&other), "{a} and {b}");
        }
    }
    assert!(by_number("F2:side:l007") < by_number("F2:side:l07") && by_number("F2:side:l07") < by_number("F2:side:l7"));
}
