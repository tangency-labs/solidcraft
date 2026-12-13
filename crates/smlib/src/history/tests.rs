use super::*;
use crate::Error;
use solidcore_record::brep::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History};

fn face(operand: usize, face: usize) -> FaceOrigin {
    FaceOrigin::Face { operand, face }
}

/// Two boxes joined across a face: face 0 is operand 0's face 2 kept, face 1 operand 1's face 4
/// trimmed, face 2 both boxes' coplanar faces 0 merged. Edge 0 is new between faces 0 and 1, edge
/// 1 is operand 0's edge 7, edge 2 joins edge 3 of each box and bounds faces 1 and 2.
fn joined() -> Raw {
    Raw {
        faces: vec![
            RawFace { change: Change::Kept, origins: vec![(0, 2)] },
            RawFace { change: Change::Modified, origins: vec![(1, 4)] },
            RawFace { change: Change::Merged, origins: vec![(0, 0), (1, 0)] },
        ],
        edges: vec![
            RawEdge { faces: vec![0, 1], origins: vec![] },
            RawEdge { faces: vec![0, 2], origins: vec![(0, 7)] },
            RawEdge { faces: vec![1, 2], origins: vec![(0, 3), (1, 3)] },
        ],
    }
}

#[test]
fn new_edges_are_where_their_faces_meet() {
    let raw = joined();
    let h = raw.history(&[Order::default(), Order::default()], &Order::default()).unwrap();
    assert_eq!(h.operands, 2);
    assert_eq!(h.faces[0].origins, vec![face(0, 2)]);
    assert_eq!(h.faces[0].change, Change::Kept);
    assert_eq!(h.edges[0].origins, vec![EdgeOrigin::meet(face(0, 2), face(1, 4))]);
    assert_eq!(h.edges[1].origins, vec![EdgeOrigin::Edge { operand: 0, edge: 7 }]);
    assert_eq!(h.edges[2].origins, vec![EdgeOrigin::Edge { operand: 0, edge: 3 }, EdgeOrigin::Edge { operand: 1, edge: 3 }]);
    assert_eq!(h.edges[2].faces, vec![1, 2]);
    h.check_counts((3, 3), &[(3, 8), (5, 4)]).unwrap();
}

/// A face split in two (a split line across operand 0's face 0): the new edge lies between two
/// pieces of one face, where nothing met, so it comes from nothing.
#[test]
fn a_split_line_comes_from_nothing() {
    let piece = RawFace { change: Change::Split, origins: vec![(0, 0)] };
    let raw = Raw { faces: vec![piece.clone(), piece], edges: vec![RawEdge { faces: vec![0, 1], origins: vec![] }] };
    let h = raw.history(&[Order::default()], &Order::default()).unwrap();
    assert_eq!(h.faces.iter().map(|f| (f.origins.clone(), f.change)).collect::<Vec<_>>(), vec![(vec![face(0, 0)], Change::Split); 2]);
    assert_eq!(h.edges[0].faces, vec![0, 1]);
    assert!(h.edges[0].origins.is_empty(), "{:?}", h.edges[0].origins);
}

#[test]
fn renumbers_into_canonical_order() {
    let raw = joined();
    // Operand 0's SMLib face 2 is its canonical face 5, edge 7 its edge 0; the result's faces
    // and edges are listed backwards.
    let a = Order { faces: vec![1, 2, 5, 0, 3, 4], edges: vec![1, 2, 3, 4, 5, 6, 7, 0], pieces: vec![] };
    let b = Order { faces: vec![0, 1, 2, 3, 4], edges: vec![0, 1, 2, 3], pieces: vec![] };
    let result = Order { faces: vec![2, 1, 0], edges: vec![2, 1, 0], pieces: vec![] };
    let h = raw.history(&[a, b], &result).unwrap();
    assert_eq!(h.faces[2].origins, vec![face(0, 5)]);
    assert_eq!(h.faces[0].origins, vec![face(0, 1), face(1, 0)]);
    assert_eq!(h.edges[1].origins, vec![EdgeOrigin::Edge { operand: 0, edge: 0 }]);
    // The new edge now bounds result faces 2 and 1, and meets the renumbered origins.
    assert_eq!(h.edges[2].faces, vec![1, 2]);
    assert_eq!(h.edges[2].origins, vec![EdgeOrigin::meet(face(0, 5), face(1, 4))]);
}

#[test]
fn bad_orders_are_errors() {
    let raw = joined();
    let ok = Order::default();
    // An origin on an operand that isn't there.
    assert!(raw.history(std::slice::from_ref(&ok), &ok).is_err());
    // An operand order too short for an origin.
    assert!(raw.history(&[Order { faces: vec![0], edges: vec![], pieces: vec![] }, ok.clone()], &ok).is_err());
    // A result order that isn't a permutation.
    assert!(raw.history(&[ok.clone(), ok.clone()], &Order { faces: vec![0, 0, 1], edges: vec![], pieces: vec![] }).is_err());
    assert!(raw.history(&[ok.clone(), ok.clone()], &Order { faces: vec![0, 1, 3], edges: vec![], pieces: vec![] }).is_err());
}

/// A box with its edge 0 (between faces 4 and 5) filleted, as SMLib reports it: the fillet face
/// (6) has no tag; it lies between faces from 4 and 5 and two end faces.
#[test]
fn a_fillet_face_comes_from_its_edge() {
    let kept = |i: usize| FaceProv { origins: vec![face(0, i)], change: Change::Modified };
    let mut faces: Vec<FaceProv> = (0..6).map(kept).collect();
    faces.push(FaceProv { origins: vec![], change: Change::Generated });
    let edge = |a: usize, b: usize| EdgeProv { faces: vec![a, b], origins: vec![] };
    let mut h = History { operands: 1, faces, edges: vec![edge(4, 6), edge(5, 6), edge(0, 6), edge(2, 6), edge(0, 4)] };
    // The operand's own edges: edge 0 between faces 4 and 5, edge 1 between 0 and 4.
    let operand = vec![edge(4, 5), edge(0, 4)];
    blends(&mut h, &operand, &[0], &[1]);
    assert_eq!(h.faces[6].origins, vec![FaceOrigin::Edge { operand: 0, edge: 0 }]);
    assert!(h.faces[..6].iter().all(|f| f.origins.len() == 1));
}

/// A block whose floor (face 1, between the wall 0, the side 2 and the ends 3 and 4) is
/// narrower than a concave chamfer of its edge with the wall (edge 0): the chamfer fills the
/// floor up to the side and the ends, taking up every other edge of the floor (1 to 3), and no
/// result face comes from the floor. The chamfer face (6) meets every face the floor bordered,
/// so the floor lies under it and it comes from the picked edge.
#[test]
fn a_chamfer_that_took_up_its_floor_comes_from_its_edge() {
    let kept = |i: usize| FaceProv { origins: vec![face(0, i)], change: Change::Modified };
    let mut faces: Vec<FaceProv> = [0, 2, 3, 4, 5].into_iter().map(kept).collect();
    faces.push(FaceProv { origins: vec![], change: Change::Generated });
    let edge = |a: usize, b: usize| EdgeProv { faces: vec![a, b], origins: vec![] };
    // result faces: 0 the wall, 1 the side, 2 and 3 the ends, 4 the bottom, 5 the chamfer
    let mut h = History { operands: 1, faces, edges: vec![edge(0, 5), edge(1, 5), edge(2, 5), edge(3, 5), edge(1, 4)] };
    let operand = vec![edge(0, 1), edge(1, 2), edge(1, 3), edge(1, 4), edge(2, 5)];
    blends(&mut h, &operand, &[0], &[1, 2, 3]);
    assert_eq!(h.faces[5].origins, vec![FaceOrigin::Edge { operand: 0, edge: 0 }]);
    assert!(h.faces[..5].iter().all(|f| f.origins.len() == 1));
}

/// Two concave chamfers (edges 0 and 1, of the floors 2 and 6 with the wall 0) each fill their
/// floor, and both floors bordered the same faces (0, 1, 3 and 7), which both chamfer faces meet.
/// Each chamfer face holds an edge from one edge of its own floor (2 with 1, 6 with 3), so it lies
/// under that floor and comes from its own edge alone: a floor it does not hold an edge of is not
/// put under it.
#[test]
fn two_chamfers_that_took_up_floors_beside_the_same_faces_each_come_from_their_own_edge() {
    let kept = |i: usize| FaceProv { origins: vec![face(0, i)], change: Change::Modified };
    let mut faces: Vec<FaceProv> = [0, 1, 3, 7].into_iter().map(kept).collect();
    faces.push(FaceProv { origins: vec![], change: Change::Generated });
    faces.push(FaceProv { origins: vec![], change: Change::Generated });
    let edge = |a: usize, b: usize| EdgeProv { faces: vec![a, b], origins: vec![] };
    let from = |a: usize, b: usize, e: usize| EdgeProv { faces: vec![a, b], origins: vec![EdgeOrigin::Edge { operand: 0, edge: e }] };
    // result faces: 0, 1, 2 and 3 from 0, 1, 3 and 7; 4 and 5 the chamfers
    let edges = vec![edge(0, 4), from(1, 4, 2), edge(2, 4), edge(3, 4), edge(0, 5), edge(1, 5), from(2, 5, 6), edge(3, 5)];
    let mut h = History { operands: 1, faces, edges };
    let operand = vec![edge(2, 0), edge(6, 0), edge(2, 1), edge(2, 3), edge(2, 7), edge(6, 1), edge(6, 3), edge(6, 7)];
    blends(&mut h, &operand, &[0, 1], &[3, 4, 5, 7]);
    assert_eq!(h.faces[4].origins, vec![FaceOrigin::Edge { operand: 0, edge: 0 }]);
    assert_eq!(h.faces[5].origins, vec![FaceOrigin::Edge { operand: 0, edge: 1 }]);
}

#[test]
fn a_tagged_body_is_its_own_history() {
    let b = Brep::make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap();
    let raw = b.tagged(4).unwrap().history().unwrap();
    assert_eq!((raw.faces.len(), raw.edges.len()), (6, 12));
    for (i, f) in raw.faces.iter().enumerate() {
        assert_eq!(f, &RawFace { change: Change::Kept, origins: vec![(4, i)] });
    }
    for (i, e) in raw.edges.iter().enumerate() {
        assert_eq!(e.origins, vec![(4, i)]);
        assert_eq!(e.faces.len(), 2);
    }
    // Untagged: every face new, every edge where two of them meet.
    let raw = b.history().unwrap();
    assert!(raw.faces.iter().all(|f| f.change == Change::Generated && f.origins.is_empty()));
    let h = raw.history(&[], &Order::default()).unwrap();
    assert!(h.edges.iter().all(|e| e.origins.is_empty()));
    assert_eq!(b.tagged(usize::MAX).unwrap_err(), Error::Argument);
}
