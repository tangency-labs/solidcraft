//! Faces' pcurves made ahead ([`Assembly::faces_ahead`]): the record is the one made face by face,
//! whatever runs the faces ahead, and a face whose numbers moved after it was made ahead is made
//! again in order.

use super::super::{Assembly, Bound, Kind, Solid};
use crate::read::R;
use crate::topology::Beside;
use solidcore_record::brep::{Curve as BCurve, Surface as BSurface};
use std::collections::HashMap;

fn corner(c: usize) -> [f64; 3] {
    [if c & 1 == 0 { 0.0 } else { 10.0 }, if c & 2 == 0 { 0.0 } else { 20.0 }, if c & 4 == 0 { 0.0 } else { 30.0 }]
}

/// Each face: its corners, counter-clockwise about its outward normal, and the plane's axes.
const FACES: [([usize; 4], [f64; 3], [f64; 3]); 6] = [
    ([0, 2, 3, 1], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ([4, 5, 7, 6], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ([0, 1, 5, 4], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    ([2, 6, 7, 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ([0, 4, 6, 2], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
    ([1, 3, 7, 5], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
];

/// A 10 x 20 x 30 box's vertices, edges and faces added to an assembly that makes its faces'
/// pcurves on `beside`, and the faces as its shell lists them.
fn box_parts<'t>(beside: Option<&'t dyn Beside>) -> R<(Assembly<'t>, Vec<(u32, bool)>)> {
    let mut asm = Assembly::new(1e-6, None);
    asm.beside = beside;
    let mut vertices = Vec::new();
    for c in 0..8 {
        vertices.push(asm.add_vertex(corner(c))?);
    }
    let mut edges: HashMap<(usize, usize), (u32, usize)> = HashMap::new();
    let mut faces = Vec::new();
    for (f, (corners, u_axis, v_axis)) in FACES.into_iter().enumerate() {
        let mut uses = Vec::new();
        for k in 0..4 {
            let (i, j) = (corners[k], corners[(k + 1) % 4]);
            let key = (i.min(j), i.max(j));
            let (e, start) = match edges.get(&key) {
                Some(found) => *found,
                None => {
                    let (a, z) = key;
                    let line = BCurve::Line { start: corner(a), end: corner(z) };
                    let (e, along) = asm.add_edge(a as u64 * 8 + z as u64, line, [0.0, 1.0], [vertices[a], vertices[z]])?;
                    let start = if along { a } else { z };
                    edges.insert(key, (e, start));
                    (e, start)
                }
            };
            uses.push((e, start == i));
        }
        let plane = BSurface::Plane { origin: corner(corners[0]), u_axis, v_axis };
        faces.push((asm.add_face(f as u64, plane, vec![Bound::Edges(uses)], Some(0), true)?, true));
    }
    Ok((asm, faces))
}

fn finished_box(beside: Option<&dyn Beside>) -> R<Solid> {
    let (asm, faces) = box_parts(beside)?;
    asm.finish(0, "box".into(), vec![faces], Kind::Solid)
}

/// Runs `there` and each worker on threads of their own; a worker that panics is caught there,
/// as the kernel's threads catch theirs.
struct Threads;

impl Beside for Threads {
    fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send)) {
        std::thread::scope(|s| {
            s.spawn(there);
            here();
        });
    }

    fn each(&self, count: usize, work: &(dyn Fn(usize) + Sync)) {
        std::thread::scope(|s| {
            for i in 0..count {
                s.spawn(move || {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(i)));
                });
            }
        });
    }
}

/// Runs everything on the caller's thread, one after another ([`Beside`]'s own `each`).
struct InTurn;

impl Beside for InTurn {
    fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send)) {
        here();
        there();
    }
}

#[test]
fn faces_made_ahead_give_the_record_made_face_by_face() {
    let alone = format!("{:?}", finished_box(None).unwrap());
    for _ in 0..4 {
        assert_eq!(format!("{:?}", finished_box(Some(&Threads as &dyn Beside)).unwrap()), alone);
    }
    assert_eq!(format!("{:?}", finished_box(Some(&InTurn as &dyn Beside)).unwrap()), alone);
}

/// A face made ahead started from its edges' and vertices' numbers as they were then; where an
/// earlier face in order (one that shares only a vertex with it, so not one it waited on) raised
/// one of them, the face is made again in order, and the faces whose numbers did not move are
/// taken as made ahead. Here a corner's tolerance is raised after the faces were made ahead: the
/// three faces at that corner are made again, the other three are taken, and every face's
/// pcurves and the record's numbers are those made face by face.
#[test]
fn a_face_whose_numbers_moved_after_it_was_made_ahead_is_made_again_in_order() {
    let (mut ahead, _) = box_parts(Some(&InTurn as &dyn Beside)).unwrap();
    ahead.faces_ahead();
    assert_eq!(ahead.ahead.done.len(), 6);
    let mut alone = ahead.clone();
    alone.ahead = super::Ahead::default();
    for asm in [&mut ahead, &mut alone] {
        asm.vertices[7].tolerance *= 4.0;
    }
    let moved: Vec<usize> = (0..6).filter(|&fi| ahead.ahead.done.get(&fi).is_some_and(|d| d.start != ahead.start_of(fi))).collect();
    assert_eq!(moved, [1, 3, 5], "the faces at corner 7");
    for fi in 0..6 {
        assert_eq!(format!("{:?}", ahead.face_in_order(fi)), format!("{:?}", alone.face_pcurves(fi)), "face {fi}");
    }
    assert!(ahead.ahead.done.is_empty());
    let numbers = |asm: &Assembly<'_>| {
        let edges: Vec<(u64, u64)> = asm.edges.iter().map(|e| (e.tolerance.to_bits(), e.pcurve_tolerance.to_bits())).collect();
        let vertices: Vec<u64> = asm.vertices.iter().map(|v| v.tolerance.to_bits()).collect();
        (edges, vertices, asm.counts())
    };
    assert_eq!(numbers(&ahead), numbers(&alone));
}

/// A face made ahead brings along how far its edges lie off it: the gap each edge is noted raised
/// for, which grows from one of its faces to the next, and the farthest of them all. Here the
/// planes at the box's top and at one side lie off it, by less and by more, with an edge between.
#[test]
fn a_face_made_ahead_brings_its_edges_gaps_along() {
    let parts = |beside| {
        let (mut asm, faces) = box_parts(beside).unwrap();
        for (fi, axis, off) in [(1, 2, 1e-4), (5, 0, 3e-4)] {
            let BSurface::Plane { origin, .. } = &mut asm.faces[fi].surface else { panic!("a plane") };
            origin[axis] += off;
        }
        (asm, faces)
    };
    let gaps = |asm: &Assembly<'_>| {
        let raised: Vec<(u32, u64)> = asm.raised_edges.iter().map(|(&e, gap)| (e, gap.to_bits())).collect();
        (raised, asm.off_a_face.to_bits())
    };
    let (mut alone, faces) = parts(None);
    let pcurves: Vec<String> = (0..6).map(|fi| format!("{:?}", alone.face_pcurves(fi))).collect();
    assert_eq!(alone.raised_edges.len(), 7, "the edges of the two faces that lie off");
    assert!((alone.off_a_face - 3e-4).abs() < 1e-9, "{}", alone.off_a_face);
    for beside in [&Threads as &dyn Beside, &InTurn] {
        let (mut ahead, _) = parts(Some(beside));
        ahead.faces_ahead();
        assert_eq!(ahead.off_a_face, 0.0, "nothing is written before its face's turn");
        for (fi, made) in pcurves.iter().enumerate() {
            assert!(ahead.ahead.done.contains_key(&fi), "face {fi}");
            assert_eq!(&format!("{:?}", ahead.face_in_order(fi)), made, "face {fi}");
        }
        assert_eq!(gaps(&ahead), gaps(&alone));
        let finished = |asm: Assembly<'_>| format!("{:?}", asm.finish(0, "box".into(), vec![faces.clone()], Kind::Solid));
        assert_eq!(finished(parts(Some(beside)).0), finished(parts(None).0));
    }
}

/// Many faces at the same edges wait on each other in a chain, each on the one before it alone,
/// and are still the faces made face by face.
#[test]
fn faces_at_one_edge_wait_in_a_chain() {
    let (mut ahead, _) = box_parts(Some(&Threads as &dyn Beside)).unwrap();
    let again = ahead.faces[0].clone();
    ahead.faces.extend(std::iter::repeat_n(again, 200));
    let n = ahead.faces.len();
    let (waits, after) = ahead.waits();
    assert_eq!(waits[6], 4, "the first copy waits on the box's four faces beside face 0");
    for fi in 7..n {
        assert_eq!((waits[fi], &after[fi - 1]), (1, &vec![fi]), "face {fi}");
    }
    let mut alone = ahead.clone();
    ahead.faces_ahead();
    assert_eq!(ahead.ahead.done.len(), n);
    for fi in 0..n {
        assert_eq!(format!("{:?}", ahead.face_in_order(fi)), format!("{:?}", alone.face_pcurves(fi)), "face {fi}");
    }
}

/// Where nothing runs the faces ahead, nothing is made ahead.
#[test]
fn without_a_beside_no_face_is_made_ahead() {
    let (mut asm, _) = box_parts(None).unwrap();
    asm.faces_ahead();
    assert!(asm.ahead.done.is_empty());
}
