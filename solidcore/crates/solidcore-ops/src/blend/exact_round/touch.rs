//! The record of a blend whose strips just touch on a plane face
//! ([`solidcore::blend::exact_round::touch`]): both contacts split at the touch, which is one
//! vertex of theirs, the face's loops walked anew through it, and the face divided where the
//! touches cut it apart, as the fillet sessions leave them.
//!
//! At a touch the face is two cusps, one each side of the point between the two contacts. A walk
//! with the face on its left comes into a cusp's tip along one contact and leaves along the
//! other: so at every touch the two uses that end there exchange the uses that follow them. A
//! touch between two loops makes them one loop that passes the vertex twice; two touches of one
//! hole with the outline cut the face apart between them.
//!
//! Every piece of a divided face is the input's face: a kernel split hands a face's attributes
//! to both sides, and `on_kernel` gives them to every face with that source. Which piece is
//! listed first says nothing: names tell pieces apart by the faces around them.
//!
//! No recursion.

use super::rim::use_at;
use super::{chain, end_of, Rounded};
use solidcore::blend::exact_round::chain::EdgeShape;
use solidcore::blend::exact_round::{self as x, touch as t};
use solidcore::eval as k;
use solidcore::Kernel;
use solidcore_convert::{curve2, record_curve, record_curve2};
use solidcore_record::brep::{
    self as r, Edge, Face, Loop, OrientedEdge, OrientedFace, Shell, Vertex,
};
use std::collections::{BTreeMap, BTreeSet};

fn idx(n: usize) -> Option<u32> {
    u32::try_from(n).ok()
}

/// A point where two strips on the plane face `face` (of the input) touch.
#[derive(Clone, Copy, Debug)]
pub(super) struct Touch {
    pub face: u32,
    pub at: x::V3,
}

/// `made` (whose contacts still run past each other at `touches`) with each touch a vertex of
/// both contacts and the faces' loops anew, as built on `made`'s record; `None` where a touch is
/// not that of two contacts of `made`, or its face does not come apart cleanly.
pub(super) fn split(k: &Kernel, made: &Rounded, touches: &[Touch]) -> Option<Rounded> {
    let rec = &made.record;
    let mut out = rec.clone();
    let tol = x::made_tolerance(rec.tolerance);
    // each contact's cuts, and each face's vertices where its boundary passes twice
    let mut cuts: BTreeMap<u32, Vec<(f64, u32)>> = BTreeMap::new();
    let mut pinched: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for touch in touches {
        let face = made.faces.iter().position(|s| *s == Some(touch.face))?;
        let (ends, inside) = through(rec, face, touch.at, tol)?;
        let vertex = match (ends.as_slice(), inside.as_slice()) {
            ([], &[(a, s), (b, t)]) => {
                let v = idx(out.vertices.len())?;
                out.vertices.push(Vertex {
                    point: touch.at,
                    tolerance: tol,
                });
                cuts.entry(a).or_default().push((s, v));
                cuts.entry(b).or_default().push((t, v));
                v
            }
            // one contact's own vertex: the other is cut where that is
            (&[v], &[(e, _)]) => {
                let p = rec.vertices.get(v as usize)?.point;
                let t = with_shape(rec.edges.get(e as usize)?, |s| t::edge_parameter(s, p, tol))?;
                cuts.entry(e).or_default().push((t, v));
                v
            }
            _ => return None,
        };
        if !pinched.entry(idx(face)?).or_default().insert(vertex) {
            return None;
        }
    }
    for &(f, l, p) in &made.bare {
        if cuts.contains_key(&use_at(rec, (f, l as usize, p as usize))?.edge) {
            return None;
        }
    }
    for (&e, at) in &mut cuts {
        // (an edge of the input is no contact)
        if made.edges.get(e as usize)?.is_some() {
            return None;
        }
        cut_edge(rec, &mut out, e, at, tol)?;
    }
    let mut pieces_of = Vec::new();
    for (&f, vertices) in &pinched {
        let mut pieces = walk_anew(k, &out, f, vertices)?.into_iter();
        let whole = out.faces.get_mut(f as usize)?;
        whole.loops = pieces.next()?;
        let whole = whole.clone();
        for loops in pieces {
            let face = idx(out.faces.len())?;
            out.faces.push(Face {
                loops,
                ..whole.clone()
            });
            let Shell::Faces { faces, .. } = out.shells.first_mut()? else {
                return None;
            };
            let forward = faces.iter().find(|o| o.face == f)?.forward;
            faces.push(OrientedFace { face, forward });
            pieces_of.push(f);
        }
    }
    let mut split = chain::finish(rec, out, &[], &[], Vec::new())?;
    // (the one shell lists the pieces after the record's faces, so they come in this order)
    let mut pieces_of = pieces_of.into_iter();
    for source in split.faces.iter_mut().filter(|s| s.is_none()) {
        *source = Some(pieces_of.next()?);
    }
    Some(split)
}

/// `read` of the edge as the kernel's plain data.
fn with_shape<T>(e: &Edge, read: impl FnOnce(&EdgeShape<'_>) -> Option<T>) -> Option<T> {
    let curve = solidcore_convert::curve(&e.curve).ok()?;
    let form = match &e.nurbs {
        Some(n) => Some(solidcore_convert::curve(n).ok()?),
        None => None,
    };
    read(&EdgeShape {
        curve: &curve,
        form: form.as_ref(),
        interval: e.interval,
        vertices: e.vertices,
    })
}

/// The vertices of `face` at `p`, and its edges that pass through `p` between their ends, each
/// with its parameter there; `None` where `p` is too near a vertex to be apart from it.
#[allow(clippy::type_complexity)]
fn through(rec: &r::Brep, face: usize, p: x::V3, tol: f64) -> Option<(Vec<u32>, Vec<(u32, f64)>)> {
    let (mut ends, mut inside) = (Vec::new(), Vec::new());
    for l in &rec.faces.get(face)?.loops {
        let Loop::Edges { edges } = l else {
            return None;
        };
        for u in edges {
            let e = rec.edges.get(u.edge as usize)?;
            let Some(at) = with_shape(e, |s| t::edge_parameter(s, p, tol)) else {
                continue;
            };
            let mut at_end = false;
            for v in e.vertices {
                if t::at_vertex(p, rec.vertices.get(v as usize)?.point, tol)? {
                    at_end = true;
                    ends.push(v);
                }
            }
            if !at_end {
                inside.push((u.edge, at));
            }
        }
    }
    ends.sort_unstable();
    ends.dedup();
    Some((ends, inside))
}

/// Edge `e` of `rec` cut in `out` at the parameters and vertices `at`, with its uses' pcurves:
/// the first piece in its place, the others after the last edge.
fn cut_edge(
    rec: &r::Brep,
    out: &mut r::Brep,
    e: u32,
    at: &mut [(f64, u32)],
    tol: f64,
) -> Option<()> {
    let old = rec.edges.get(e as usize)?;
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    let form = match &old.nurbs {
        Some(n) => Some(solidcore_convert::curve(n).ok()?),
        None => None,
    };
    let last = (old.interval[1], old.vertices[1]);
    let mut from = (old.interval[0], old.vertices[0]);
    let mut pieces: Vec<(u32, [f64; 2])> = Vec::with_capacity(at.len() + 1);
    for &(t, v) in at.iter().chain(std::iter::once(&last)) {
        let span = [from.0, t];
        let point = |v: u32| out.vertices.get(v as usize).map(|v| v.point);
        if !x::interval_has_length(span) || t::at_vertex(point(from.1)?, point(v)?, tol)? {
            return None;
        }
        let piece = Edge {
            curve: old.curve.clone(),
            nurbs: match &form {
                Some(form) => Some(record_curve(t::cut_form(form, span)?).ok()?),
                None => None,
            },
            interval: span,
            vertices: [from.1, v],
            tolerance: old.tolerance,
            uses: Vec::new(),
        };
        let i = if pieces.is_empty() {
            *out.edges.get_mut(e as usize)? = piece;
            e
        } else {
            let i = idx(out.edges.len())?;
            out.edges.push(piece);
            i
        };
        pieces.push((i, span));
        from = (t, v);
    }
    let mut on: Vec<u32> = old.uses.iter().map(|u| u.face).collect();
    on.sort_unstable();
    on.dedup();
    for f in on {
        for l in &mut out.faces.get_mut(f as usize)?.loops {
            let Loop::Edges { edges } = l else {
                continue;
            };
            let Some(p) = edges.iter().position(|u| u.edge == e) else {
                continue;
            };
            let old = edges.remove(p);
            let whole = curve2(&old.pcurve);
            let mut uses = pieces
                .iter()
                .map(|&(edge, span)| {
                    Some(OrientedEdge {
                        edge,
                        forward: old.forward,
                        pcurve: record_curve2(t::cut_pcurve(&whole, span)?),
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            if !old.forward {
                uses.reverse();
            }
            edges.splice(p..p, uses);
        }
    }
    Some(())
}

/// The loops of `f` walked anew where its boundary passes `pinched` twice, as the faces they
/// bound: each an outer loop, then the loops inside it. The record's outer loops run
/// anticlockwise on the surface and its inner ones clockwise.
fn walk_anew(k: &Kernel, out: &r::Brep, f: u32, pinched: &BTreeSet<u32>) -> Option<Vec<Vec<Loop>>> {
    let mut uses: Vec<&OrientedEdge> = Vec::new();
    let mut next: Vec<usize> = Vec::new();
    for l in &out.faces.get(f as usize)?.loops {
        let Loop::Edges { edges } = l else {
            return None;
        };
        let first = uses.len();
        uses.extend(edges);
        next.extend(first + 1..uses.len());
        next.push(first);
    }
    for v in pinched {
        let ending: Vec<usize> = uses
            .iter()
            .enumerate()
            .filter(|(_, u)| end_of(&out.edges, u) == Some(*v))
            .map(|(i, _)| i)
            .collect();
        let &[a, b] = ending.as_slice() else {
            return None;
        };
        next.swap(a, b);
    }
    let pcurves: Vec<(k::Curve2, bool)> = uses
        .iter()
        .map(|u| (curve2(&u.pcurve), u.forward))
        .collect();
    let mut walked = vec![false; uses.len()];
    let (mut outer, mut inner) = (Vec::new(), Vec::new());
    for first in 0..uses.len() {
        if *walked.get(first)? {
            continue;
        }
        let (mut walk, mut at) = (Vec::new(), first);
        while !std::mem::replace(walked.get_mut(at)?, true) {
            walk.push(at);
            at = *next.get(at)?;
        }
        let on = on_surface(&pcurves, &walk)?;
        // (a cancellation here is met again by the way tried next)
        if k::pcurve::loop_is_clockwise(k, &on).ok()?? {
            inner.push(walk);
        } else {
            outer.push((t::Outline::new(&on)?, walk));
        }
    }
    let to_loop = |walk: &[usize]| -> Option<Loop> {
        let edges = walk
            .iter()
            .map(|i| uses.get(*i).map(|u| (*u).clone()))
            .collect::<Option<_>>()?;
        Some(Loop::Edges { edges })
    };
    // the largest first
    outer.sort_by(|(a, _), (b, _)| b.larger_than(a).cmp(&a.larger_than(b)));
    let mut faces = outer
        .iter()
        .map(|(_, walk)| Some(vec![to_loop(walk)?]))
        .collect::<Option<Vec<_>>>()?;
    for walk in &inner {
        let on = on_surface(&pcurves, walk)?;
        // the smallest piece it lies in; one piece holds them all
        let mut home = 0;
        if outer.len() > 1 {
            let mut found = None;
            for (i, (outline, _)) in outer.iter().enumerate() {
                if outline.holds(&on)? {
                    found = Some(i);
                }
            }
            home = found?;
        }
        faces.get_mut(home)?.push(to_loop(walk)?);
    }
    (!faces.is_empty()).then_some(faces)
}

/// The pcurves of the uses `walk`, each with whether the loop runs along it.
fn on_surface<'a>(
    pcurves: &'a [(k::Curve2, bool)],
    walk: &[usize],
) -> Option<Vec<(&'a k::Curve2, bool)>> {
    walk.iter()
        .map(|i| pcurves.get(*i).map(|(c, forward)| (c, *forward)))
        .collect()
}
