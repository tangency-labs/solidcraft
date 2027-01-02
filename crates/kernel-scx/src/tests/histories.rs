//! Where a new body's faces come from, as scx's changes tell it.

use scx_brep::{Changes, Entity, Origin, Origins};

use super::*;

/// A round comes from its edge, a wall from the face it is offset from, a face between two rounds from
/// both edges, and one at a corner from the edges there that were rounded, or from all of them.
#[test]
fn a_new_face_comes_from_what_it_was_made_along() {
    let body = made(BOX);
    let body = ours(&*body);
    let brep = body.brep();
    let corner = brep.vertices().next().unwrap();
    let at: Vec<_> = corner.edges().map(|e| e.id()).collect();
    assert_eq!(at.len(), 3);
    let number = |e| body.ids().edge(e).unwrap() as usize;
    let edge = |e| FaceOrigin::Edge { operand: 0, edge: number(e) };
    let faces: Vec<_> = brep.faces().map(|f| f.id()).collect();
    let told = |created: Vec<(usize, Vec<Origin>)>| {
        let mut changes = Changes::default();
        changes.faces.created = created.into_iter().map(|(f, from)| (faces[f], Origins::new(from))).collect();
        history::of(body, &changes, &[body], |_| None)
    };
    let sorted = |mut of: Vec<FaceOrigin>| {
        of.sort();
        of
    };
    let new = told(vec![
        (0, vec![Origin::Edge(at[0])]),
        (1, vec![Origin::Edge(at[1])]),
        (2, vec![Origin::Edge(at[0]), Origin::Edge(at[1])]),
        (3, vec![Origin::Vertex(corner.id())]),
        (4, vec![Origin::Offset(Entity::Face(faces[5]))]),
    ])
    .unwrap();
    let want = [
        vec![edge(at[0])],
        vec![edge(at[1])],
        sorted(vec![edge(at[0]), edge(at[1])]),
        sorted(vec![edge(at[0]), edge(at[1])]),
        vec![FaceOrigin::Offset { operand: 0, face: 5 }],
    ];
    for ((id, prov), want) in new.faces.iter().zip(want) {
        assert_eq!((&prov.origins, prov.change), (&want, Change::Generated), "face {id}");
    }
    assert_eq!((&new.faces[5].1.origins[..], new.faces[5].1.change), (&[FaceOrigin::Face { operand: 0, face: 5 }][..], Change::Kept));

    let alone = told(vec![(3, vec![Origin::Vertex(corner.id())])]).unwrap();
    assert_eq!(alone.faces[3].1.origins, sorted(at.iter().map(|&e| edge(e)).collect()));
    assert!(matches!(told(vec![(3, vec![Origin::Free])]), Err(BackendError::Failed(_))));
}

/// Two cuts one after the other are one step to the history: every face names the body they began with
/// or the tool it came from.
#[test]
fn two_steps_have_one_history() {
    let block = |low: f64, x: f64, y: f64, z: f64| made(Primitive::Box { a: v(low, low, low), b: v(x, y, z) });
    let (whole, first, second) = (block(0.0, 20.0, 20.0, 20.0), block(-1.0, 5.0, 30.0, 5.0), block(-1.0, 30.0, 5.0, 4.0));
    let brep = |b: &Arc<dyn HeldBody>| ours(&**b).brep().clone();
    let done = with_cx("cut", &Document::default(), |cx| {
        let one = scx_boolean::boolean(&brep(&whole), &brep(&first), BooleanOp::Subtract, cx).unwrap();
        let two = scx_boolean::boolean(&one.body, &brep(&second), BooleanOp::Subtract, cx).unwrap();
        let changes = one.changes.join(&Changes::default(), two.changes, &two.body, scx_brep::Operand::from_raw(2));
        Ok((two.body, changes))
    });
    let (body, changes) = done.unwrap();
    let left = ScxBody::from_operands(body, &changes, &[ours(&*whole), ours(&*first), ours(&*second)], |_| None).unwrap();
    let told = left.history().unwrap().unwrap();
    assert_eq!(told.operands, 3);
    let mut from = [0; 3];
    for (_, prov) in &told.faces {
        let [FaceOrigin::Face { operand, .. }] = prov.origins[..] else { panic!("{prov:?}") };
        from[operand] += 1;
    }
    // Each cut takes one edge away and leaves two walls of its tool; no face of the block goes.
    assert_eq!(from, [6, 2, 2]);
}
