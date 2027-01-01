//! Faces' pcurves made ahead, together: each face's pcurves ([`Assembly::face_pcurves`]) are
//! made on the caller's [`Beside`](crate::topology::Beside), on copies of the record, in waves (a
//! face goes in the wave after the last earlier face it shares an edge with), and the faces are
//! then taken in order as before. A face's pcurves read, of what earlier faces write, only its
//! own edges' and vertices' tolerances and which of its edges are noted raised ([`Start`]); it
//! writes only those, its own face, whether it was reseamed and counts ([`Wrote`]). So where a
//! face made ahead started from the very numbers (bit for bit) the faces before it in order leave
//! it, it is the face made in order, and what it wrote is taken; else (an earlier face of a later
//! wave that shares only a vertex with it raised that vertex) it is made again in order.

use super::{Assembly, BSurface, Bound, Curve2, FaceB, P3, R};
use std::collections::HashMap;
use std::sync::Mutex;

/// What [`Assembly::face_pcurves`] gives.
pub(super) type Pcurves = R<(Vec<Vec<Curve2>>, [[f64; 2]; 2], bool, Option<BSurface>)>;

/// The numbers of the record a face's pcurves read that earlier faces write: each of its edges'
/// tolerance, pcurve tolerance and the gap it is noted raised for, if it is (as bits), and each of
/// its vertices' tolerance (as bits).
#[derive(Clone, PartialEq, Eq)]
struct Start {
    edges: Vec<(u32, u64, u64, Option<u64>)>,
    vertices: Vec<(u32, u64)>,
}

/// What a face's pcurves wrote: its edges and vertices as [`Start`] holds them, its face, whether
/// it was reseamed, the loops it left touching, the farthest an edge of it lies off it
/// ([`Assembly::off_a_face`]) and the counts it added.
#[derive(Clone)]
struct Wrote {
    end: Start,
    face: FaceB,
    reseamed: bool,
    left_touching: Vec<(u64, P3)>,
    off_a_face: f64,
    counts: [usize; 4],
}

/// A face made ahead: the numbers it started from, its pcurves and what it wrote.
#[derive(Clone)]
struct Done {
    start: Start,
    pcurves: Pcurves,
    wrote: Wrote,
}

/// The faces made ahead ([`Assembly::faces_ahead`]).
#[derive(Clone, Default)]
pub(crate) struct Ahead {
    done: HashMap<usize, Done>,
}

/// The faces being made ahead ([`Assembly::faces_ahead`]): how many earlier faces each still
/// waits on, those that wait on none, what each face made wrote (in the order they were made),
/// what each made, and how many are done.
struct Board {
    waits: Vec<usize>,
    ready: std::collections::BTreeSet<usize>,
    wrote: Vec<(usize, std::sync::Arc<Wrote>)>,
    done: Vec<Option<Done>>,
    finished: usize,
}

/// A face made ahead, put on the [`Board`] when dropped (as not made where its making panicked).
struct Publish<'b> {
    board: &'b Mutex<Board>,
    moved: &'b std::sync::Condvar,
    after: &'b [Vec<usize>],
    fi: usize,
    done: Option<Done>,
}

impl Drop for Publish<'_> {
    fn drop(&mut self) {
        let mut b = self.board.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(d) = self.done.take() {
            b.wrote.push((self.fi, std::sync::Arc::new(d.wrote.clone())));
            if let Some(slot) = b.done.get_mut(self.fi) {
                *slot = Some(d);
            }
        }
        b.finished += 1;
        for &g in self.after.get(self.fi).map_or(&[][..], Vec::as_slice) {
            if let Some(w) = b.waits.get_mut(g) {
                *w = w.saturating_sub(1);
                if *w == 0 {
                    b.ready.insert(g);
                }
            }
        }
        self.moved.notify_all();
    }
}

/// The most copies of the record the faces are made on together.
const COPIES: usize = 8;

impl Assembly<'_> {
    fn start_of(&self, fi: usize) -> Start {
        let (mut edges, mut vertices): (Vec<(u32, u64, u64, Option<u64>)>, Vec<u32>) = (Vec::new(), Vec::new());
        let Some(face) = self.faces.get(fi) else { return Start { edges, vertices: Vec::new() } };
        for l in &face.loops {
            match l {
                Bound::Edges(es) => {
                    for &(e, _) in es {
                        let Some(x) = self.edges.get(e as usize) else { continue };
                        let raised = self.raised_edges.get(&e).map(|gap| gap.to_bits());
                        edges.push((e, x.tolerance.to_bits(), x.pcurve_tolerance.to_bits(), raised));
                        vertices.extend(x.vertices);
                    }
                }
                Bound::Vertex(v) => vertices.push(*v),
            }
        }
        edges.sort_unstable();
        edges.dedup();
        vertices.sort_unstable();
        vertices.dedup();
        let vertices = vertices.into_iter().filter_map(|v| self.vertices.get(v as usize).map(|x| (v, x.tolerance.to_bits()))).collect();
        Start { edges, vertices }
    }

    fn counts(&self) -> [usize; 4] {
        [self.patches_extended, self.sides_in_vertices, self.inner_loops_turned, self.loops_joined]
    }

    /// Face `fi`'s pcurves made here, with the numbers it started from and what it wrote.
    fn made(&mut self, fi: usize) -> Option<Done> {
        let start = self.start_of(fi);
        let (counts, touching) = (self.counts(), self.loops_left_touching.len());
        let off_before = std::mem::replace(&mut self.off_a_face, 0.0);
        let pcurves = self.face_pcurves(fi);
        let off_a_face = std::mem::replace(&mut self.off_a_face, off_before);
        self.off_a_face = self.off_a_face.max(off_a_face);
        let after = self.counts();
        let left_touching = self.loops_left_touching.get(touching..).map(<[_]>::to_vec).unwrap_or_default();
        let wrote = Wrote {
            end: self.start_of(fi),
            face: self.faces.get(fi)?.clone(),
            reseamed: self.reseamed.contains(&fi),
            left_touching,
            off_a_face,
            counts: [0, 1, 2, 3].map(|i| after.get(i).copied().unwrap_or(0).saturating_sub(counts.get(i).copied().unwrap_or(0))),
        };
        Some(Done { start, pcurves, wrote })
    }

    /// What face `fi` wrote, written here.
    fn take(&mut self, fi: usize, wrote: &Wrote) {
        for &(e, tolerance, pcurve_tolerance, raised) in &wrote.end.edges {
            if let Some(x) = self.edges.get_mut(e as usize) {
                (x.tolerance, x.pcurve_tolerance) = (f64::from_bits(tolerance), f64::from_bits(pcurve_tolerance));
            }
            if let Some(gap) = raised {
                self.raised_edges.insert(e, f64::from_bits(gap));
            } else {
                self.raised_edges.remove(&e);
            }
        }
        for &(v, tolerance) in &wrote.end.vertices {
            if let Some(x) = self.vertices.get_mut(v as usize) {
                x.tolerance = f64::from_bits(tolerance);
            }
        }
        if let Some(f) = self.faces.get_mut(fi) {
            *f = wrote.face.clone();
        }
        if wrote.reseamed {
            self.reseamed.insert(fi);
        }
        self.loops_left_touching.extend(wrote.left_touching.iter().copied());
        self.off_a_face = self.off_a_face.max(wrote.off_a_face);
        let [a, b, c, d] = wrote.counts;
        self.patches_extended += a;
        self.sides_in_vertices += b;
        self.inner_loops_turned += c;
        self.loops_joined += d;
    }

    /// How many earlier faces each face waits on, and the later faces that wait on each. A face
    /// waits on the last earlier face at each of its edges, which waited on the one before it
    /// there: so on every earlier face it shares an edge with, in lists that grow with the edges'
    /// uses (every earlier face listed would grow with the square of the faces at one edge).
    fn waits(&self) -> (Vec<usize>, Vec<Vec<usize>>) {
        let n = self.faces.len();
        let mut last: HashMap<u32, usize> = HashMap::new();
        let (mut waits, mut after) = (vec![0usize; n], vec![Vec::new(); n]);
        for (fi, face) in self.faces.iter().enumerate() {
            let mut before: Vec<usize> = Vec::new();
            for l in &face.loops {
                let Bound::Edges(es) = l else { continue };
                before.extend(es.iter().filter_map(|&(e, _)| last.insert(e, fi)).filter(|&h| h != fi));
            }
            before.sort_unstable();
            before.dedup();
            if let Some(w) = waits.get_mut(fi) {
                *w = before.len();
            }
            for h in before {
                if let Some(a) = after.get_mut(h) {
                    a.push(fi);
                }
            }
        }
        (waits, after)
    }

    /// Every face's pcurves made ahead, together, on the caller's
    /// [`Beside`](crate::topology::Beside) ([`Ahead`]). Nothing where there is no `beside`.
    ///
    /// A face is made once every earlier face it shares an edge with is ([`Self::waits`]), on a
    /// copy of the record that has taken what every face made by then wrote: its edges are then as
    /// the faces before it in order leave them. Once the caller's cancel token fires, none is begun.
    pub(super) fn faces_ahead(&mut self) {
        let Some(beside) = self.beside else { return };
        let n = self.faces.len();
        let (waits, after) = self.waits();
        let ready: std::collections::BTreeSet<usize> = (0..n).filter(|&fi| waits.get(fi) == Some(&0)).collect();
        let board = Mutex::new(Board { waits, ready, wrote: Vec::new(), done: (0..n).map(|_| None).collect(), finished: 0 });
        let moved = std::sync::Condvar::new();
        // (the threads `beside` starts run under no token of this crate's)
        let token = solidcore_ops::cancel::current();
        let me: &Assembly<'_> = self;
        beside.each(COPIES.min(n), &|_| {
            // a worker copies the record only while faces are left to make
            if board.lock().unwrap_or_else(std::sync::PoisonError::into_inner).finished >= n {
                return;
            }
            let mut copy = me.clone();
            copy.beside = None;
            let mut taken = 0;
            loop {
                let (fi, news) = {
                    let mut b = board.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    while b.ready.is_empty() {
                        if b.finished >= n {
                            return;
                        }
                        b = moved.wait(b).unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                    // (a worker that stops here leaves its face ready, so none waits on it)
                    if token.as_ref().is_some_and(solidcore_ops::cancel::CancelToken::is_cancelled) {
                        return;
                    }
                    let Some(fi) = b.ready.pop_first() else { continue };
                    let news: Vec<(usize, std::sync::Arc<Wrote>)> = b.wrote.get(taken..).map(<[_]>::to_vec).unwrap_or_default();
                    taken = b.wrote.len();
                    (fi, news)
                };
                for (h, w) in &news {
                    copy.take(*h, w);
                }
                // A face whose making panics is published as not made, so no face waits on it.
                let mut publish = Publish { board: &board, moved: &moved, after: &after, fi, done: None };
                publish.done = copy.made(fi);
            }
        });
        let b = board.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
        let done: HashMap<usize, Done> = b.done.into_iter().enumerate().filter_map(|(fi, d)| d.map(|d| (fi, d))).collect();
        self.ahead = Ahead { done };
    }

    /// Face `fi`'s pcurves, in order: as made ahead where it started from these very numbers,
    /// what it wrote then written here; else made here.
    pub(super) fn face_in_order(&mut self, fi: usize) -> Pcurves {
        if let Some(d) = self.ahead.done.remove(&fi)
            && d.start == self.start_of(fi)
        {
            self.take(fi, &d.wrote);
            return d.pcurves;
        }
        self.face_pcurves(fi)
    }
}

#[cfg(test)]
#[path = "ahead_tests.rs"]
mod tests;
