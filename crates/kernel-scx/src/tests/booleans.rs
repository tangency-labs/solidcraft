//! Joins, cuts and intersections.

use super::*;

/// A hole of radius 2 up through a box 10 by 20 by 30: the four sides are the box's own, its two
/// ends are its own cut by the hole, and the wall is the cylinder's; the box's edges stay, and the
/// two rims are where the wall meets the ends.
#[test]
fn a_cut_says_where_each_face_and_edge_came_from() {
    let slab = Primitive::Box { a: Vec3::ZERO, b: v(10.0, 20.0, 30.0) };
    let drill = Primitive::Cylinder { base: v(5.0, 10.0, -5.0), axis: Vec3::Z, radius: 2.0, height: 40.0 };
    let (slab_faces, drill_faces) = (made(slab).history().unwrap().unwrap().faces, made(drill).history().unwrap().unwrap().faces);
    let role = |origin: &FaceOrigin| match *origin {
        FaceOrigin::Face { operand, face } => (operand, [&slab_faces, &drill_faces][operand][face].1.origins[0]),
        _ => panic!("{origin:?}"),
    };
    let cut = combined(slab, drill, BoolOp::Cut).unwrap().unwrap();
    let history = cut.history().unwrap().unwrap();
    assert_eq!((history.operands, history.faces.len(), history.edges.len()), (2, 7, 15));
    for (face, prov) in &history.faces {
        let [origin] = prov.origins.as_slice() else { panic!("face {face}: {prov:?}") };
        let want = match role(origin) {
            (0, FaceOrigin::Profile { .. }) => Change::Kept,
            (0, FaceOrigin::Cap { .. }) => Change::Modified,
            (1, FaceOrigin::Profile { segment: 0 }) => Change::Modified,
            other => panic!("face {face}: {other:?}"),
        };
        assert_eq!(prov.change, want, "face {face}: {origin:?}");
    }
    let mut own: Vec<usize> = Vec::new();
    let mut rims = 0;
    let mut seams = 0;
    for (edge, from) in &history.edges {
        match from.as_slice() {
            [EdgeOrigin::Edge { operand: 0, edge }] => own.push(*edge),
            [EdgeOrigin::Edge { operand: 1, .. }] => seams += 1,
            [EdgeOrigin::Meet { .. }] => rims += 1,
            other => panic!("edge {edge}: {other:?}"),
        }
    }
    own.sort_unstable();
    assert_eq!((own, rims, seams), ((0..12).collect(), 2, 1));
}

/// A cube with a box on its top that hangs over its front. The cube's front loses nothing, though the
/// box's sides cut its upper edge in three, and so do the box's sides, whose lower edges the cube's
/// edge cuts: only the cube's top and the box's bottom are less than they were, whichever is first.
#[test]
fn a_face_with_an_edge_cut_in_pieces_is_kept() {
    let cube = Primitive::Box { a: Vec3::ZERO, b: v(10.0, 10.0, 10.0) };
    let ledge = Primitive::Box { a: v(2.0, -2.0, 10.0), b: v(5.0, 5.0, 12.0) };
    for (what, a, b) in [("cube first", cube, ledge), ("ledge first", ledge, cube)] {
        let history = combined(a, b, BoolOp::Union).unwrap().unwrap().history().unwrap().unwrap();
        let changes = |of: usize| {
            let from = |origin: &FaceOrigin| matches!(origin, FaceOrigin::Face { operand, .. } if *operand == of);
            let mut all: Vec<String> =
                history.faces.iter().filter(|(_, p)| p.origins.iter().any(from)).map(|(_, p)| format!("{:?}", p.change)).collect();
            all.sort();
            all
        };
        assert_eq!(history.faces.len(), 12, "{what}");
        let want = ["Kept", "Kept", "Kept", "Kept", "Kept", "Modified"];
        assert_eq!([changes(0), changes(1)], [want, want], "{what}");
    }
}

/// A wall across a bar, with a shelf beside the bar on one side of the wall, level with its top. The
/// bar's top is left in two pieces: one becomes one face with the shelf's top, and the other, alone,
/// is still a piece of it.
#[test]
fn a_piece_is_one_where_the_other_took_in_more() {
    let bar = made(Primitive::Box { a: Vec3::ZERO, b: v(30.0, 10.0, 10.0) });
    let shelf = Primitive::Box { a: v(0.0, 10.0, 0.0), b: v(10.0, 20.0, 10.0) };
    let wall = Primitive::Box { a: v(10.0, -5.0, 0.0), b: v(20.0, 20.0, 15.0) };
    let tool = combined(shelf, wall, BoolOp::Union).unwrap().unwrap();
    let history = ScxKernel.boolean(&*bar, &*tool, BoolOp::Union).unwrap().unwrap().unwrap().history().unwrap().unwrap();
    let mut beside_a_merged_one = 0;
    for (face, prov) in &history.faces {
        let [origin] = prov.origins.as_slice() else { continue };
        let others: Vec<Change> = history.faces.iter().filter(|(f, p)| f != face && p.origins.contains(origin)).map(|(_, p)| p.change).collect();
        assert_eq!(prov.change == Change::Split, !others.is_empty(), "face {face}: {prov:?} beside {others:?}");
        beside_a_merged_one += usize::from(others.contains(&Change::Merged));
    }
    assert_eq!(beside_a_merged_one, 1);
}

/// The place of a note is where scx says, not where the words round it to.
#[test]
fn a_note_keeps_the_place_to_the_last_digit() {
    let at = 0.0004;
    let [low, high] = [Primitive::Box { a: v(-9.0, -9.0, -9.0), b: v(at, 0.0, 0.0) }, Primitive::Box { a: v(at, 0.0, 0.0), b: v(9.0, 9.0, 9.0) }];
    let notes = combined(low, high, BoolOp::Union).unwrap().unwrap().notes();
    let [note] = notes.as_slice() else { panic!("{notes:?}") };
    assert!(note.text.contains("(0.000, 0.000, 0.000)"), "{}", note.text);
    let point = note.at[0].point.unwrap();
    near("the contact", [point.x, point.y, point.z], [at, 0.0, 0.0]);
}

#[test]
fn a_boolean_that_leaves_nothing_says_so() {
    let small = Primitive::Box { a: v(2.0, 3.0, 4.0), b: v(3.0, 4.0, 5.0) };
    let round = Primitive::Box { a: Vec3::ZERO, b: v(20.0, 20.0, 20.0) };
    assert!(combined(small, round, BoolOp::Cut).unwrap().is_none());
    let far = Primitive::Box { a: v(50.0, 0.0, 0.0), b: v(60.0, 10.0, 10.0) };
    assert!(combined(small, far, BoolOp::Intersect).unwrap().is_none());
}

/// Two boxes that share one corner and nothing else are joined, with a note that names the point
/// they hold together by. Joined where they overlap, they have none.
#[test]
fn a_join_at_a_single_point_comes_with_a_note() {
    let one = Primitive::Box { a: Vec3::ZERO, b: v(10.0, 10.0, 10.0) };
    let next = |from: f64| Primitive::Box { a: v(from, from, from), b: v(20.0, 20.0, 20.0) };
    let joined = combined(one, next(10.0), BoolOp::Union).unwrap().unwrap();
    assert_eq!(joined.topology().unwrap().unwrap().faces.len(), 12);
    let notes = joined.notes();
    let [note] = notes.as_slice() else { panic!("{notes:?}") };
    assert!(note.text.contains("a single point, (10.000, 10.000, 10.000)"), "{note:?}");
    assert_eq!(note.at, [Place { on: PlaceOn::Made, point: Some(v(10.0, 10.0, 10.0)), edge: None, face: None }]);
    assert_eq!(combined(one, next(5.0), BoolOp::Union).unwrap().unwrap().notes(), []);
}

/// Two boxes 0.000005 mm apart are joined as if they touched, and the note names the filled gap with
/// its size: some thickness, no more than the resolution of 0.00001 mm, over the one face of 100 mm²
/// it lies on. A join of that body with a third doesn't say it again.
#[test]
fn a_gap_that_is_filled_is_noted_with_its_size() {
    let one = Primitive::Box { a: Vec3::ZERO, b: v(10.0, 10.0, 10.0) };
    let next = Primitive::Box { a: v(10.000005, 0.0, 0.0), b: v(20.0, 10.0, 10.0) };
    let joined = combined(one, next, BoolOp::Union).unwrap().unwrap();
    let notes = joined.notes();
    let [note] = notes.as_slice() else { panic!("{notes:?}") };
    assert!(note.text.contains("gap") && note.text.contains("was filled"), "{note:?}");
    // The number that stands before `unit`.
    let before = |unit: &str| -> f64 {
        let (left, _) = note.text.split_once(unit).unwrap_or_else(|| panic!("no{unit}: {note:?}"));
        left.rsplit(' ').next().unwrap().parse().unwrap()
    };
    let (thick, area) = (before(" mm thick"), before(" mm²"));
    assert!(thick > 0.0 && thick <= 1e-5, "{note:?}");
    assert!((area - 100.0).abs() <= 0.01, "{note:?}");
    let third = made(Primitive::Box { a: v(5.0, 5.0, 5.0), b: v(8.0, 8.0, 15.0) });
    let more = ScxKernel.boolean(&*joined, &*third, BoolOp::Union).unwrap().unwrap().unwrap();
    assert_eq!(more.notes(), []);
}

#[test]
fn a_sheet_is_no_operand_yet() {
    let sheet = read(&open_box()).unwrap().body;
    let solid = made(SPHERE);
    for (a, b) in [(&sheet, &solid), (&solid, &sheet)] {
        let e = ScxKernel.boolean(&**a, &**b, BoolOp::Union).unwrap().unwrap_err();
        assert!(matches!(&e, BackendError::Failed(why) if why.contains("SolidCraft doesn't") && why.contains("sheet")), "{e}");
    }
}

/// What an operation says of its own faces and warnings goes before what is read from scx: here a
/// join of two cubes at one corner, as an operation that made its first face from an edge and knows
/// better what the touching means.
#[test]
fn an_operation_names_its_own_faces_and_warnings() {
    let cube = |at: f64| made(Primitive::Box { a: v(at, at, at), b: v(at + 10.0, at + 10.0, at + 10.0) });
    let (a, b) = (cube(0.0), cube(10.0));
    let operands = [ours(&*a), ours(&*b)];
    let done =
        with_cx("join", &Document::default(), |cx| Ok(scx_boolean::boolean(operands[0].brep(), operands[1].brep(), BooleanOp::Union, cx).unwrap()))
            .unwrap();
    let first = done.body.faces().next().unwrap().id();
    let from_edge = || generated(vec![FaceOrigin::Edge { operand: 0, edge: 3 }]);
    let body = ScxBody::from_operands(done.body.clone(), &done.changes, &operands, |f| (f == first).then(from_edge)).unwrap();
    let plain = ScxBody::from_operands(done.body.clone(), &done.changes, &operands, |_| None).unwrap();
    let (named, plain) = (body.history().unwrap().unwrap(), plain.history().unwrap().unwrap());
    assert_eq!(named.faces[0], (0, from_edge()));
    assert_eq!(named.faces[1..], plain.faces[1..]);
    assert_eq!(history::of(&body, &done.changes, &operands, |_| None).unwrap(), plain);

    let said = |own: fn() -> Option<warned::Said>| warned::notes("join", &done.report.warnings, &done.body, &operands, |_| own()).unwrap();
    let common = said(|| None);
    assert!(common.iter().any(|n| n.text.contains("a single point")), "{common:?}");
    assert_eq!(said(|| Some(warned::Said::Quiet)), []);
    assert_eq!(said(|| Some(warned::Said::Note(Note { text: "on purpose".into(), at: vec![] }))), [Note { text: "on purpose".into(), at: vec![] }]);
}
