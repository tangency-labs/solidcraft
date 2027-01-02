//! What scx's warnings say, and where.

use scx_brep::op::{LeftAtEnd, Mm, NotHonoured, Warning, WarningKind};
use scx_brep::{EdgeId, Entity, FaceId, VertexId};

use super::*;

/// The first three faces, edges and corners of the box, and the corners' places.
struct Parts {
    faces: [FaceId; 3],
    edges: [EdgeId; 3],
    corners: [VertexId; 3],
    places: [Vec3; 3],
}

fn parts(body: &ScxBody) -> Parts {
    fn three<T: std::fmt::Debug>(all: impl Iterator<Item = T>) -> [T; 3] {
        all.take(3).collect::<Vec<_>>().try_into().unwrap()
    }
    let b = body.brep();
    Parts {
        faces: three(b.faces().map(|f| f.id())),
        edges: three(b.edges().map(|e| e.id())),
        corners: three(b.vertices().map(|v| v.id())),
        places: three(b.vertices().map(|v| v.point()).map(|p| v(p.x, p.y, p.z))),
    }
}

/// What a chamfer of the box that gave the box again would say of `kind`.
fn said(body: &ScxBody, entity: Entity, kind: WarningKind) -> Vec<Note> {
    warned::notes("chamfer", &[Warning { entity, kind }], body.brep(), &[body], |_| None).unwrap()
}

/// A place in a note's words.
fn at(p: Vec3) -> String {
    format!("({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)
}

/// The kinds of warning that scx 0.11.0 to 0.13.0 added each say what happened, with its size, and name
/// the faces, edges and corners meant on the body they are of.
#[test]
fn a_warning_says_what_happened_and_where() {
    let body = made(BOX);
    let body = ours(&*body);
    let Parts { faces: [f, g, h], edges: [e, e1, e2], corners: [c, c1, _], places: [p, p1, _] } = parts(body);
    let (given, made) = (PlaceOn::Operand(0), PlaceOn::Made);
    let face = |on, id| Place { on, point: None, edge: None, face: Some(id) };
    let point = |p| Place { on: given, point: Some(p), edge: None, face: None };
    let middle = scx_bodyq::edge_middle(body.brep(), e).map(|m| v(m.x, m.y, m.z)).unwrap();
    let edge = Place { on: given, point: Some(middle), edge: Some(0), face: None };
    let inside = v(1.5, -0.00001, 2.25);
    let mm = Mm::new;
    let (on_edge, on_face) = (Entity::Edge(e), Entity::Face(f));
    let cases: Vec<(Entity, WarningKind, Vec<String>, Vec<Place>)> = vec![
        (
            on_edge,
            WarningKind::BlendLeftLand { between: [e1, e2], square: [true, false], length: mm(1.25) },
            vec![format!("the chamfer of the edge at {}", at(middle)), "a sharp edge 1.25 mm long".into()],
            vec![edge],
        ),
        (
            on_face,
            WarningKind::RimBallTooLarge { asked: mm(3.0), fits: mm(2.123_456_78) },
            vec!["radius 3 mm".into(), "up to 2.123456 mm".into()],
            vec![face(made, 0)],
        ),
        (on_face, WarningKind::RimBallTooLarge { asked: mm(3.0), fits: mm(0.0) }, vec!["No radius does".into()], vec![face(made, 0)]),
        (on_face, WarningKind::HollowOnWall { wall: g }, vec!["touches the wall it lies in".into()], vec![face(made, 0), face(made, 1)]),
        (
            on_face,
            WarningKind::PartOfFaceGone { at: [inside.x, inside.y, inside.z].map(mm), after: Some(mm(0.5)), by: g },
            vec!["near (1.500, 0.000, 2.250)".into(), "less than 0.5 mm".into()],
            vec![point(inside), face(given, 0), face(given, 1)],
        ),
        (on_face, WarningKind::EndNotDecided, vec!["couldn't be told".into()], vec![face(given, 0)]),
        (
            on_face,
            WarningKind::StoppedAtEnd { beside: g, past: h, left: LeftAtEnd::Stock },
            vec!["left standing".into()],
            vec![face(given, 0), face(given, 1), face(given, 2)],
        ),
        (
            on_face,
            WarningKind::StoppedAtEnd { beside: g, past: h, left: LeftAtEnd::Gap },
            vec!["the gap beyond that end stays open".into()],
            vec![face(given, 0), face(given, 1), face(given, 2)],
        ),
        (
            on_edge,
            WarningKind::PickNotHonoured { why: NotHonoured::EndPlaneDropped { vertex: c, joint: c1, by: mm(0.25) } },
            vec![format!("ends flat at {}", at(p)), format!("the corner at {}", at(p1)), "up to 0.25 mm".into()],
            vec![edge, point(p), point(p1)],
        ),
    ];
    for (entity, kind, says, places) in cases {
        let notes = said(body, entity, kind);
        let [note] = notes.as_slice() else { panic!("{kind:?}: {notes:?}") };
        assert!(says.iter().all(|s| note.text.contains(s)), "{kind:?}: {}", note.text);
        assert_eq!(note.at, places, "{kind:?}");
    }
}
