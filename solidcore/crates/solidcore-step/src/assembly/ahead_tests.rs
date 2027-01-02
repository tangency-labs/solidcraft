//! Faces' pcurves made ahead ([`Assembly::faces_ahead`]): the record is the one made face by face,
//! whatever runs the faces ahead, and a face whose numbers moved after it was made ahead is made
//! again in order. And a face copied apart from the rest ([`Assembly::face_alone`]) is made as it
//! is on a copy of them all.

use super::super::{Assembly, Bound, Kind, Solid};
use crate::read::R;
use crate::topology::Beside;
use solidcore_ops::cancel::{CancelToken, within};
use solidcore_ops::pcurve::{TrimFace, Trims};
use solidcore_record::brep::{Curve as BCurve, Curve2, Surface as BSurface};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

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

/// A kernel that gives a use with no pcurve the one of [`under_parabolas`], counts the faces it
/// is asked for, and cancels the read at the `at`-th of them.
struct CancelsAt {
    token: CancelToken,
    at: usize,
    asked: AtomicUsize,
}

impl Trims for CancelsAt {
    fn trims(&self, face: &TrimFace<'_>) -> std::result::Result<Vec<Vec<Curve2>>, String> {
        if self.asked.fetch_add(1, SeqCst) + 1 == self.at {
            self.token.cancel();
        }
        let parabola = || Curve2::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![[0.0, 0.0], [0.5, 0.0], [1.0, 1.0]] };
        Ok(face.loops.iter().map(|l| l.iter().map(|u| u.pcurve.clone().unwrap_or_else(parabola)).collect()).collect())
    }
}

/// `n` faces apart from each other, each the part under v = u² of a bilinear patch over a 1.79 mm
/// square with one corner 0.41 mm up: two of its sides run along the patch's, the third has no
/// pcurve in closed form. With `lens`, three flat faces after them, the last one between a line and
/// an arc within the tolerance of it: a read leaves that one out.
fn under_parabolas<'t>(n: usize, lens: bool, trims: &'t dyn Trims, beside: Option<&'t dyn Beside>) -> (Assembly<'t>, Vec<(u32, bool)>) {
    let mut asm = Assembly::new(1e-6, Some(trims));
    asm.beside = beside;
    let mut shell = Vec::new();
    for k in 0..n {
        let x = 2.9 * k as f64;
        let at = [[x, 0.0, 0.0], [x + 1.79, 0.0, 0.0], [x + 1.79, 1.79, 0.41]];
        let v = at.map(|p| asm.add_vertex(p).unwrap());
        let line = |a: usize, b: usize| BCurve::Line { start: at[a], end: at[b] };
        let over = BCurve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: vec![at[0], [x + 1.79 / 3.0, 0.0, 0.0], [x + 3.58 / 3.0, 1.79 / 3.0, 0.0], at[2]],
        };
        let uses = vec![
            asm.add_edge(1, line(0, 1), [0.0, 1.0], [v[0], v[1]]).unwrap(),
            asm.add_edge(2, line(1, 2), [0.0, 1.0], [v[1], v[2]]).unwrap(),
            (asm.add_edge(3, over, [0.0, 1.0], [v[0], v[2]]).unwrap().0, false),
        ];
        let patch = BSurface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![vec![at[0], [x, 1.79, 0.0]], vec![at[1], at[2]]],
        };
        shell.push((asm.add_face(k as u64 + 1, patch, vec![Bound::Edges(uses)], Some(0), true).unwrap(), true));
    }
    if lens {
        // Its two edges, each also a side of a flat triangle, one on each side of them.
        let at = [[0.0, 7.3, 0.0], [1.7, 7.3, 0.0], [0.6, 5.9, 0.0], [0.6, 8.4, 0.0]];
        let v = at.map(|p| asm.add_vertex(p).unwrap());
        let mut edge = |id, curve, a: usize, b: usize| asm.add_edge(id, curve, [0.0, 1.0], [v[a], v[b]]).unwrap().0;
        let line = |a: usize, b: usize| BCurve::Line { start: at[a], end: at[b] };
        let arc = BCurve::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![at[0], [0.85, 7.3 - 4e-7, 0.0], at[1]] };
        let (arc, straight) = (edge(4, arc, 0, 1), edge(5, line(0, 1), 0, 1));
        let below = vec![(arc, false), (edge(6, line(0, 2), 0, 2), true), (edge(7, line(2, 1), 2, 1), true)];
        let above = vec![(straight, true), (edge(8, line(1, 3), 1, 3), true), (edge(9, line(3, 0), 3, 0), true)];
        for (k, uses) in [below, above, vec![(arc, true), (straight, false)]].into_iter().enumerate() {
            let plane = BSurface::Plane { origin: at[0], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
            shell.push((asm.add_face((n + k) as u64 + 1, plane, vec![Bound::Edges(uses)], Some(0), true).unwrap(), true));
        }
    }
    (asm, shell)
}

/// A read cancelled while its faces' pcurves are made finishes the faces being made, one for each
/// worker, and starts no other: the faces the workers leave are not made in order either. The
/// workers' threads run under no token of their own, as the kernel's threads that make them do.
/// So too where the faces are first made in turn, to see whether a face between two edges that
/// lie on each other can be left out.
#[test]
fn a_cancelled_read_makes_no_more_faces() {
    const N: usize = 60;
    let read = |lens: bool, beside: Option<&dyn Beside>, at: usize| {
        let trims = CancelsAt { token: CancelToken::new(), at, asked: AtomicUsize::new(0) };
        let (asm, shell) = under_parabolas(N, lens, &trims, beside);
        let made = within(&trims.token, || asm.finish(0, String::new(), vec![shell], Kind::Model));
        (made.map(|s| s.brep.faces.len()), trims.asked.load(SeqCst))
    };
    let cancelled = Err("STEP import cancelled".to_owned());
    for (beside, workers) in [(None, 1), (Some(&InTurn as &dyn Beside), 1), (Some(&Threads), super::COPIES)] {
        assert_eq!(read(false, beside, usize::MAX), (Ok(N), N));
        let (made, asked) = read(false, beside, 5);
        assert!((5..5 + workers).contains(&asked), "{asked} of {N} faces made on {workers} threads, cancelled in the 5th");
        assert_eq!(made, cancelled);
    }
    assert_eq!(read(true, None, usize::MAX), (Ok(N + 2), 2 * N));
    assert_eq!(read(true, None, 5), (cancelled, 5));
}

/// Wherever a read is cancelled it stops there: it is polled again only on its way out, less than
/// once a face, so no pass over the faces goes on. A token that is never cancelled changes nothing.
#[test]
fn a_read_stops_at_the_poll_that_finds_it_cancelled() {
    const N: usize = 9;
    let read = |token: &CancelToken| {
        let trims = CancelsAt { token: CancelToken::new(), at: usize::MAX, asked: AtomicUsize::new(0) };
        let (asm, shell) = under_parabolas(N, false, &trims, None);
        within(token, || asm.finish(0, String::new(), vec![shell], Kind::Model)).map(|s| format!("{s:?}"))
    };
    let counted = CancelToken::after_polls(u64::MAX);
    assert_eq!(read(&counted), read(&CancelToken::new()));
    for at in 1..=counted.polls().unwrap() {
        let token = CancelToken::after_polls(at);
        // (after the faces, the check that finds it cancelled words it)
        let refused = read(&token).unwrap_err();
        assert!(refused.contains("cancelled") && !refused.contains("pcurves failed"), "at poll {at}: {refused}");
        let polls = token.polls().unwrap();
        assert!(polls < at + N as u64, "{polls} polls, cancelled at {at}");
    }
}

/// Where nothing runs the faces ahead, nothing is made ahead.
#[test]
fn without_a_beside_no_face_is_made_ahead() {
    let (mut asm, _) = box_parts(None).unwrap();
    asm.faces_ahead();
    assert!(asm.ahead.done.is_empty());
}

/// A face copied with its own edges and vertices alone ([`Assembly::face_alone`]) gives, bit for
/// bit, what a copy of the whole assembly gives: its pcurves, its side, its loops, the numbers of
/// its edges and vertices and the gaps noted, and then, in the assembly's own numbers, a whole
/// spline's seam from one of its corners. The box has 8 vertices and 12 edges, so what the seam
/// adds is vertex 8 and edge 12 in both. Two planes lie off, so tolerances move on the way, and
/// each face starts from what the faces before it raised.
#[test]
fn a_face_copied_alone_is_made_as_on_a_copy_of_the_whole_assembly() {
    let (mut asm, _) = box_parts(None).unwrap();
    for (fi, axis, off) in [(1, 2, 1e-4), (5, 0, 3e-4)] {
        let BSurface::Plane { origin, .. } = &mut asm.faces[fi].surface else { panic!("a plane") };
        origin[axis] += off;
    }
    for fi in 0..6 {
        let Bound::Edges(rim) = asm.faces[fi].loops[0].clone() else { panic!("face {fi}: an edge loop") };
        let mut whole = asm.clone();
        let face = &mut whole.faces[fi];
        (face.outer, face.extent, face.given) = (Some(0), None, None);
        // The copy of one face starts without the distance the faces before it left.
        whole.off_a_face = 0.0;
        let mut alone = asm.face_alone(fi, std::slice::from_ref(&rim)).unwrap_or_else(|| panic!("face {fi}: a copy"));
        assert_eq!([alone.record.faces.len(), alone.record.edges.len(), alone.record.vertices.len()], [1, 4, 4], "face {fi}");
        assert_eq!(format!("{:?}", alone.record.face_pcurves(0)), format!("{:?}", whole.face_pcurves(fi)), "face {fi}: pcurves");
        assert_eq!(alone.record.faces[0].forward, whole.faces[fi].forward, "face {fi}: side");
        assert_eq!(alone.record.off_a_face.to_bits(), whole.off_a_face.to_bits(), "face {fi}: farthest edge");

        // The copy's items stand in the order of the assembly's numbers.
        let mut edges: Vec<u32> = rim.iter().map(|u| u.0).collect();
        edges.sort_unstable();
        let mut vertices: Vec<u32> = edges.iter().flat_map(|&e| asm.edges[e as usize].vertices).collect();
        vertices.sort_unstable();
        vertices.dedup();
        for (i, &e) in edges.iter().enumerate() {
            let (a, w) = (&alone.record.edges[i], &whole.edges[e as usize]);
            assert_eq!(a.vertices.map(|v| vertices[v as usize]), w.vertices, "face {fi}: edge {e}");
            let bits = [a.tolerance, a.pcurve_tolerance].map(f64::to_bits);
            assert_eq!(bits, [w.tolerance, w.pcurve_tolerance].map(f64::to_bits), "face {fi}: edge {e}");
            let raised = alone.record.raised_edges.get(&(i as u32)).map(|gap| gap.to_bits());
            assert_eq!(raised, whole.raised_edges.get(&e).map(|gap| gap.to_bits()), "face {fi}: edge {e}");
        }
        for (i, &v) in vertices.iter().enumerate() {
            let (a, w) = (&alone.record.vertices[i], &whole.vertices[v as usize]);
            assert_eq!(a.point, w.point, "face {fi}: vertex {v}");
            assert_eq!(a.tolerance.to_bits(), w.tolerance.to_bits(), "face {fi}: vertex {v}");
        }

        // A closed patch between a pole at the face's highest corner and one 2 mm above it.
        let corner = *vertices.last().unwrap_or_else(|| panic!("face {fi}: a corner"));
        let [x, y, z] = asm.vertices[corner as usize].point;
        let patch = BSurface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
            v_knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
            points: [[1.0, 0.0], [-1.0, 1.0], [-1.0, -1.0], [1.0, 0.0]]
                .into_iter()
                .map(|[dx, dy]: [f64; 2]| vec![[x, y, z], [x + dx, y + dy, z + 1.0], [x, y, z + 2.0]])
                .collect(),
        };
        let at = alone.vertex(corner).unwrap_or_else(|| panic!("face {fi}: its corner"));
        let (mut ours, _) = alone.record.whole_spline(&patch, &[Bound::Vertex(at)]).unwrap_or_else(|e| panic!("face {fi}: alone: {e}"));
        let (mut theirs, _) = whole.whole_spline(&patch, &[Bound::Vertex(corner)]).unwrap_or_else(|e| panic!("face {fi}: whole: {e}"));
        assert_eq!(theirs, [Bound::Edges(vec![(12, true), (12, false)])], "face {fi}");
        ours.extend(alone.record.faces[0].loops.iter().cloned());
        theirs.extend(whole.faces[fi].loops.iter().cloned());
        let (ours, new_edges, new_vertices) = alone.written(ours).unwrap_or_else(|e| panic!("face {fi}: written: {e}"));
        assert_eq!(ours, theirs, "face {fi}: bounds");
        assert_eq!([new_edges.len(), new_vertices.len()], [1, 1], "face {fi}");
        let (a, w) = (&new_edges[0], &whole.edges[12]);
        assert_eq!((&a.curve, a.interval, a.vertices, a.origin), (&w.curve, w.interval, w.vertices, w.origin), "face {fi}: seam");
        assert_eq!(w.vertices, [corner, 8], "face {fi}: seam");
        assert_eq!((a.tolerance, a.pcurve_tolerance), (w.tolerance, w.pcurve_tolerance), "face {fi}: seam");
        assert_eq!((new_vertices[0].point, new_vertices[0].tolerance), (whole.vertices[8].point, whole.vertices[8].tolerance), "face {fi}: pole");

        asm.face_pcurves(fi).unwrap_or_else(|e| panic!("face {fi}: {e}"));
    }
    assert_eq!(asm.raised_edges.len(), 7, "the edges of the two faces that lie off");
}
