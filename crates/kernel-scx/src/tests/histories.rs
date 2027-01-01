//! Where a new body's faces come from, as scx's changes tell it.

use scx_brep::{Changes, EdgeId, Entity, FaceId, Operand, Origin, Origins, Touch, VertexId};
use scx_num::vector3d::Point3;
use solidcraft_kernel_api::history::FaceProv;
use solidcraft_kernel_api::{Loop2, Region2, Vec2};

use super::*;
use crate::drawn::{Profile, numbered};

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

/// A prism 10 high on a polygon of 256 corners, `radius` from the middle, with its lower cap.
fn many_sided(radius: f64) -> (ScxBody, FaceId) {
    const SIDES: u32 = 256;
    let corner = |i: u32| {
        let turn = f64::from(i) / f64::from(SIDES) * std::f64::consts::TAU;
        Vec2::new(radius * turn.det_cos(), radius * turn.det_sin())
    };
    prism(&(0..SIDES).map(corner).collect::<Vec<_>>(), &[])
}

/// A prism 10 high on the polygon `outer`, with a hole through it on the polygon `hole` if that has
/// corners, and its lower cap.
fn prism(outer: &[Vec2], hole: &[Vec2]) -> (ScxBody, FaceId) {
    let holes = if hole.is_empty() { Vec::new() } else { vec![Loop2::polygon(hole)] };
    let region = Region2 { outer: Loop2::polygon(outer), holes };
    let sides = outer.len() + hole.len();
    let profile = Profile::read("extrude", &numbered(&region).unwrap().oriented()).unwrap();
    let mm = scx_num::units::Length::from_mm;
    let made = with_cx("extrude", &Document::default(), |cx| {
        let (frame, span) = (crate::frame::upright(Vec3::ZERO)?, scx_make::Span::new(mm(0.0), mm(10.0)));
        Ok(scx_make::extrude_drawn(&profile.drawn, &frame, span, cx).unwrap().body)
    });
    let body = ScxBody::hold(made.unwrap());
    let brep = body.brep();
    let low = |f: &scx_brep::Face<'_>| f.uses().count() == sides && f.uses().all(|u| u.edge().start().point().z == 0.0);
    let cap = brep.faces().find(low).unwrap().id();
    (body, cap)
}

fn edges_and_corners(body: &ScxBody, face: FaceId) -> (Vec<EdgeId>, Vec<VertexId>) {
    let edges: Vec<_> = body.brep().face(face).unwrap().uses().map(|u| u.edge()).collect();
    let mut corners: Vec<_> = edges.iter().flat_map(|e| e.ends()).collect();
    corners.sort();
    corners.dedup();
    (edges.iter().map(|e| e.id()).collect(), corners)
}

fn change_of(face: FaceId, made: &ScxBody, changes: &Changes, operands: &[&ScxBody]) -> Result<Change, BackendError> {
    let told = history::of(made, changes, operands, |_| None)?;
    Ok(told.faces[made.ids().face(face)? as usize].1.change)
}

/// A face with many edges is known to bound what it did, where its boundary was only touched and where
/// each of its edges is new, a piece of the one it was.
#[test]
fn a_face_of_many_edges_keeps_its_region() {
    let (body, cap) = many_sided(100.0);
    let mut changes = Changes::default();
    changes.faces.replaced = vec![(cap, Touch::Boundary)];
    assert_eq!(change_of(cap, &body, &changes, &[&body]), Ok(Change::Kept));
    changes.edges.created = edges_and_corners(&body, cap).0.into_iter().map(|e| (e, Origins::new(vec![Origin::Edge(e)]))).collect();
    assert_eq!(change_of(cap, &body, &changes, &[&body]), Ok(Change::Kept));
}

/// What is told of the lower cap of `made` if it comes from the one of `old`, and its edges and corners name
/// nothing of `old` but, each corner, `corner`.
fn cap_of_new_edges((old, was): &(ScxBody, FaceId), (made, cap): &(ScxBody, FaceId), corner: Origin) -> Change {
    let surface = |body: &ScxBody, face: FaceId| body.brep().face(face).unwrap().surface().clone();
    assert_eq!(surface(old, *was), surface(made, *cap));
    let mut changes = Changes::default();
    changes.faces.created = vec![(*cap, Origins::new(vec![Origin::Face(*was)]))];
    changes.edges.created = made.brep().edges().map(|e| (e.id(), Origins::new(vec![Origin::Free]))).collect();
    changes.vertices.created = made.brep().vertices().map(|v| (v.id(), Origins::new(vec![corner]))).collect();
    let beside = |f| (f != *cap).then(|| FaceProv { origins: Vec::new(), change: Change::Generated });
    let told = history::of(made, &changes, &[old], beside).unwrap();
    told.faces[made.ids().face(*cap).unwrap() as usize].1.change
}

/// scx can make a corner anew where it was and name another corner for it: two chamfers that meet do. A
/// corner at its place holds it then. A face that lost the corners of a hole, or whose border moved, is
/// still not the one it was, and one corner does not stand for two.
#[test]
fn a_corner_made_anew_at_its_place_is_held() {
    let square = |half: f64| [(-half, -half), (half, -half), (half, half), (-half, half)].map(|(x, y)| Vec2::new(x, y));
    let whole = prism(&square(20.0), &[]);
    let (_, on_the_cap) = edges_and_corners(&whole.0, whole.1);
    let above = whole.0.brep().vertices().map(|v| v.id()).find(|v| !on_the_cap.contains(v)).unwrap();
    for named in [Origin::Vertex(above), Origin::Free] {
        assert_eq!(cap_of_new_edges(&whole, &whole, named), Change::Kept, "{named:?}");
    }
    let bored = prism(&square(20.0), &square(5.0));
    assert_eq!(cap_of_new_edges(&bored, &bored, Origin::Free), Change::Kept);
    assert_eq!(cap_of_new_edges(&bored, &whole, Origin::Free), Change::Modified);
    assert_eq!(cap_of_new_edges(&whole, &bored, Origin::Free), Change::Modified);
    for half in [19.999, 20.001] {
        assert_eq!(cap_of_new_edges(&whole, &prism(&square(half), &[]), Origin::Free), Change::Modified, "{half}");
    }

    let at = |x| Point3::new(x, 0.0, 0.0);
    let stop = scx_num::budget::Stop::new();
    let held = |lost: &[f64], others: &[f64]| {
        let places = |all: &[f64]| all.iter().copied().map(at).collect::<Vec<_>>();
        history::at_their_places(places(lost), places(others), &stop)
    };
    assert!(held(&[1.0, 1.0], &[2.0, 1.0, 1.0]));
    assert!(!held(&[1.0, 1.0], &[2.0, 1.0]));
}

/// Only the first operand's ids live on in the result. A face that comes from the second, with every
/// corner it had there, is bounded by edges of the first here that have the same ids as its old ones, and
/// lie elsewhere.
#[test]
fn an_edge_of_the_second_operand_is_not_known_by_its_id_alone() {
    let ((made, cap), (second, its_cap)) = (many_sided(100.0), many_sided(50.0));
    let (edges, corners) = edges_and_corners(&made, cap);
    assert_eq!((cap, &edges, &corners), (its_cap, &edges_and_corners(&second, cap).0, &edges_and_corners(&second, cap).1));
    let surface = |body: &ScxBody| body.brep().face(cap).unwrap().surface().clone();
    assert_eq!(surface(&made), surface(&second));
    let from = |entity| Origins::new(vec![Origin::Operand(Operand::from_raw(1), entity)]);
    let mut changes = Changes::default();
    changes.faces.created = vec![(cap, from(Entity::Face(cap)))];
    changes.vertices.created = corners.into_iter().map(|v| (v, from(Entity::Vertex(v)))).collect();
    assert_eq!(change_of(cap, &made, &changes, &[&made, &second]), Ok(Change::Modified));
}

/// The look at a face's edges asks the stop it is given: once that is set, it ends at the first edge it has to
/// measure, and the face isn't known to be as it was.
#[test]
fn a_stop_ends_the_look_at_a_face() {
    let (body, cap) = many_sided(100.0);
    let mut changes = Changes::default();
    changes.edges.created = edges_and_corners(&body, cap).0.into_iter().map(|e| (e, Origins::new(vec![Origin::Edge(e)]))).collect();
    changes.faces.replaced = vec![(cap, Touch::Boundary)];
    let stop = scx_num::budget::Stop::new();
    let change = || {
        let told = history::told(&body, &changes, &[&body], |_| None, &stop).unwrap();
        told.faces[body.ids().face(cap).unwrap() as usize].1.change
    };
    assert_eq!(change(), Change::Kept);
    stop.set();
    assert_eq!(change(), Change::Modified);
}

/// A cancel ends the look, and what it had found by then is not taken for an answer.
#[test]
fn a_cancelled_history_is_no_history() {
    struct Told;
    impl watch::Watch for Told {
        fn cancelled(&self) -> bool {
            false
        }
        fn on_cancel(&self, hook: &Arc<dyn Fn() + Send + Sync>) {
            hook();
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let (body, cap) = many_sided(100.0);
    let mut changes = Changes::default();
    changes.faces.replaced = vec![(cap, Touch::Boundary)];
    let told = watch::watching(Arc::new(Told), || change_of(cap, &body, &changes, &[&body]));
    assert!(matches!(told, Err(BackendError::Cancelled(_))), "{told:?}");
}
