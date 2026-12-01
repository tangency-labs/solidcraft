//! Bodies built face by face on the schema 4 record: an operation that rebuilds part of a body
//! from its own topology (an emboss on a cylinder, a raised band, a deleted face healed by its
//! neighbours) starts from the body's record, takes faces away, adds faces bounded by new or
//! existing edges, and finishes into a record in canonical order (docs/native-brep.md): pcurves
//! from the record's one routine ([`solidcore_ops::pcurve`]) for every new use, the
//! record's own for every use kept, edge uses, regions and shells. The body is that record.
//!
//! Faces keep the record's convention as the operation gives them: each face's loops are seen
//! from the side the material is not on (the outward side), the outer loop counter-clockwise
//! and holes clockwise there; [`Assembly::finish`] stores them relative to the surface's natural
//! normal, as the record does.

use std::collections::BTreeMap;

use solidcore_ops::pcurve::{EdgeUse, pcurves_within};
use solidcore_record::Vec3;
use solidcore_record::brep::{
    Brep, Curve, Curve2, Edge, Face, Frame, Loop, Natural, OrientedEdge, OrientedFace, Region, Shell, Surface, VERSION, Vertex,
};
use solidcraft_geom::brep::form;
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::history::{EdgeOrigin, FaceProv};
use crate::{KernelError, Result};

fn invalid(m: impl std::fmt::Display) -> KernelError {
    KernelError::Failed(format!("rebuilding the B-rep: {m}"))
}

/// One edge of the assembly: its curve on `interval`, from `vertices[0]` to `vertices[1]`.
#[derive(Clone, Debug)]
pub(crate) struct AEdge {
    pub curve: Curve,
    /// The NURBS form the edge's parameter is on, as the record's `Edge::nurbs`.
    pub nurbs: Option<Curve>,
    pub interval: [f64; 2],
    pub vertices: [u32; 2],
    pub tolerance: f64,
    /// The source record's edge this edge is, kept as it was.
    pub source: Option<usize>,
    /// The source record's edges this new edge is (a piece of, or the moved) edge of.
    pub of: Vec<usize>,
}

/// One use of an edge in a face's loop: the loop runs along it from its start (`forward`) or
/// from its end, with the source record's pcurve where the use is one the record had.
#[derive(Clone, Debug)]
pub(crate) struct AUse {
    pub edge: u32,
    pub forward: bool,
    pub given: Option<Curve2>,
}

/// One face of the assembly: its surface, whether its natural normal points out of the
/// material, its loops (outer first) seen from outside, and the shell it belongs to (a shell of
/// the source record, by index).
#[derive(Clone, Debug)]
pub(crate) struct AFace {
    pub surface: Surface,
    /// The NURBS form the face's parameters are on, as the record's `Face::nurbs`: its domain,
    /// pcurves and `natural_out` are about this surface when it is given.
    pub nurbs: Option<Surface>,
    pub natural_out: bool,
    pub loops: Vec<Vec<AUse>>,
    pub shell: usize,
    /// The source record's face whose surface and parameter box this face keeps.
    pub domain: Option<[[f64; 2]; 2]>,
}

/// A body taken apart: vertices, edges and faces that [`Assembly::finish`] builds into a record.
#[derive(Clone, Debug)]
pub(crate) struct Assembly {
    pub tolerance: f64,
    pub vertices: Vec<Vertex>,
    pub edges: Vec<AEdge>,
    /// `None`: a face taken away.
    pub faces: Vec<Option<AFace>>,
    /// Vertex loops by face, each with its original position among the face's loops.
    vertex_loops: BTreeMap<usize, Vec<(usize, u32)>>,
    /// The source's regions, by shell index (shells keep their indices; a shell left with no
    /// face is dropped).
    regions: Vec<Region>,
    shells: usize,
}

/// A finished record, with where each face of the assembly went in it (`None`: taken away).
pub(crate) struct Finished {
    pub record: Brep,
    pub faces: Vec<Option<usize>>,
    /// For each edge of the record, the assembly edge it is.
    pub edges: Vec<usize>,
}

impl Assembly {
    /// The record `b` taken apart, every face and edge as it is (face i and edge i of the
    /// assembly are the record's). Only face shells: a record with wire or vertex shells is not
    /// rebuilt here.
    pub(crate) fn from_record(b: &Brep) -> Result<Assembly> {
        let assembly = Self::keeping_vertex_loops(b)?;
        if !assembly.vertex_loops.is_empty() {
            return Err(invalid("a vertex loop"));
        }
        Ok(assembly)
    }

    /// Take a record apart for an edit that preserves vertex loops on surviving faces.
    pub(crate) fn keeping_vertex_loops(b: &Brep) -> Result<Assembly> {
        let mut faces: Vec<Option<AFace>> = vec![None; b.faces.len()];
        let mut vertex_loops: BTreeMap<usize, Vec<(usize, u32)>> = BTreeMap::new();
        for (s, shell) in b.shells.iter().enumerate() {
            let Shell::Faces { faces: uses, wires } = shell else { return Err(invalid("a wire or vertex shell")) };
            if !wires.is_empty() {
                return Err(invalid("wire edges inside a shell"));
            }
            for of in uses {
                let f = b.faces.get(of.face as usize).ok_or_else(|| invalid("face reference"))?;
                let mut loops = Vec::with_capacity(f.loops.len());
                for (position, l) in f.loops.iter().enumerate() {
                    let edges = match l {
                        Loop::Edges { edges } => edges,
                        Loop::Vertex { vertex } => {
                            vertex_loops.entry(of.face as usize).or_default().push((position, *vertex));
                            continue;
                        }
                    };
                    let mut lp: Vec<AUse> = edges.iter().map(|u| AUse { edge: u.edge, forward: u.forward, given: Some(u.pcurve.clone()) }).collect();
                    // Stored about the natural normal; the assembly sees loops from outside.
                    if !of.forward {
                        reverse(&mut lp);
                    }
                    loops.push(lp);
                }
                let slot = faces.get_mut(of.face as usize).ok_or_else(|| invalid("face reference"))?;
                if slot.is_some() {
                    return Err(invalid("a face used by two shells"));
                }
                *slot = Some(AFace {
                    surface: f.surface.clone(),
                    nurbs: f.nurbs.clone(),
                    natural_out: of.forward,
                    loops,
                    shell: s,
                    domain: Some(f.domain),
                });
            }
        }
        if faces.iter().any(Option::is_none) {
            return Err(invalid("a face no shell uses"));
        }
        let edges = b
            .edges
            .iter()
            .enumerate()
            .map(|(i, e)| AEdge {
                curve: e.curve.clone(),
                nurbs: e.nurbs.clone(),
                interval: e.interval,
                vertices: e.vertices,
                tolerance: e.tolerance,
                source: Some(i),
                of: Vec::new(),
            })
            .collect();
        Ok(Assembly {
            tolerance: b.tolerance,
            vertices: b.vertices.clone(),
            edges,
            faces,
            vertex_loops,
            regions: b.regions.clone(),
            shells: b.shells.len(),
        })
    }

    /// Move the vertex loops of a face into the face it joined.
    pub(crate) fn move_vertex_loops(&mut self, from: usize, into: usize) {
        if let Some(loops) = self.vertex_loops.remove(&from) {
            self.vertex_loops.entry(into).or_default().extend(loops);
        }
    }

    /// A new vertex at `p`.
    pub(crate) fn vertex(&mut self, p: Vec3) -> Result<u32> {
        if !p.is_finite() {
            return Err(invalid("a vertex off the finite range"));
        }
        self.vertices.push(Vertex { point: [p.x, p.y, p.z], tolerance: self.tolerance });
        index(self.vertices.len() - 1)
    }

    /// A vertex's point.
    pub(crate) fn point(&self, v: u32) -> Option<Vec3> {
        self.vertices.get(v as usize).map(|v| Vec3::from(v.point))
    }

    /// A new edge on `curve` over `interval`, from `a` to `b`.
    pub(crate) fn edge(&mut self, curve: Curve, interval: [f64; 2], a: u32, b: u32) -> Result<u32> {
        self.edges.push(AEdge { curve, nurbs: None, interval, vertices: [a, b], tolerance: self.tolerance, source: None, of: Vec::new() });
        index(self.edges.len() - 1)
    }

    /// A new straight edge from vertex `a` to vertex `b` (t from 0 to 1).
    pub(crate) fn line(&mut self, a: u32, b: u32) -> Result<u32> {
        let (Some(p), Some(q)) = (self.point(a), self.point(b)) else { return Err(invalid("vertex reference")) };
        if p.dist(q) <= self.tolerance {
            return Err(invalid("a line of no length"));
        }
        self.edge(Curve::Line { start: [p.x, p.y, p.z], end: [q.x, q.y, q.z] }, [0.0, 1.0], a, b)
    }

    /// Record that edge `e` is (a piece of, or the moved) edge `of` of the assembly: the source
    /// edges under `of` are under `e`.
    pub(crate) fn piece(&mut self, e: u32, of: u32) {
        let roots: Vec<usize> = match self.edges.get(of as usize) {
            Some(x) => x.source.map(|s| vec![s]).unwrap_or_else(|| x.of.clone()),
            None => Vec::new(),
        };
        if let Some(x) = self.edges.get_mut(e as usize) {
            for r in roots {
                if !x.of.contains(&r) {
                    x.of.push(r);
                }
            }
        }
    }

    /// A new face.
    pub(crate) fn face(&mut self, face: AFace) {
        self.faces.push(Some(face));
    }

    /// Where an edge use starts and ends (in the loop's direction).
    pub(crate) fn ends(&self, u: &AUse) -> Option<(u32, u32)> {
        let e = self.edges.get(u.edge as usize)?;
        let [a, b] = e.vertices;
        Some(if u.forward { (a, b) } else { (b, a) })
    }

    /// The record of the faces left and added, in canonical order (`Brep::canonical`), checked:
    /// each face's loops stored relative to its surface's natural normal with their pcurves and
    /// parameter box, shells and regions as the source's (a region whose outer shell lost every
    /// face is gone).
    pub(crate) fn finish(&self) -> Result<Finished> {
        // The faces left and added, in assembly order, each in its shell.
        let kept: Vec<usize> = self.faces.iter().enumerate().filter(|(_, f)| f.is_some()).map(|(i, _)| i).collect();
        let mut by_shell: Vec<Vec<u32>> = vec![Vec::new(); self.shells];
        let mut faces: Vec<Face> = Vec::with_capacity(kept.len());
        let mut sides: Vec<bool> = Vec::with_capacity(kept.len());
        let formed = self.formed()?;
        for (k, &i) in kept.iter().enumerate() {
            let f = self.faces.get(i).and_then(Option::as_ref).ok_or_else(|| invalid("face reference"))?;
            by_shell.get_mut(f.shell).ok_or_else(|| invalid("shell reference"))?.push(index(k)?);
            faces.push(self.stored(i, f, &formed)?);
            sides.push(f.natural_out);
        }
        let shells = by_shell
            .iter()
            .map(|members| {
                let faces =
                    members.iter().map(|&k| Ok(OrientedFace { face: k, forward: *sides.get(k as usize).ok_or_else(|| invalid("face reference"))? }));
                Ok(Shell::Faces { faces: faces.collect::<Result<_>>()?, wires: Vec::new() })
            })
            .collect::<Result<Vec<_>>>()?;
        let used = |s: u32| by_shell.get(s as usize).is_some_and(|f| !f.is_empty());
        let mut regions: Vec<Region> = Vec::new();
        for region in &self.regions {
            // A bounded region whose outer shell went is gone (its faces were all taken away).
            if regions.is_empty() || region.shells.first().is_some_and(|s| used(*s)) {
                regions.push(Region { shells: region.shells.iter().copied().filter(|s| used(*s)).collect(), void: region.void });
            }
        }
        let edges = self.edges.iter().zip(&formed.edges).map(|(a, f)| Edge {
            nurbs: f.nurbs.clone(),
            curve: f.label.clone(),
            interval: f.interval,
            vertices: a.vertices,
            tolerance: a.tolerance,
            uses: Vec::new(),
        });
        let loose =
            Brep { version: VERSION, tolerance: self.tolerance, regions, shells, faces, edges: edges.collect(), vertices: self.vertices.clone() };
        let part = loose.canonical().map_err(invalid)?;
        solidcore_ops::record_check::agreement(&part.brep).map_err(invalid)?;
        let mut face_map: Vec<Option<usize>> = vec![None; self.faces.len()];
        for (c, &k) in part.faces.iter().enumerate() {
            if let Some(slot) = kept.get(k as usize).and_then(|i| face_map.get_mut(*i)) {
                *slot = Some(c);
            }
        }
        Ok(Finished { record: part.brep, faces: face_map, edges: part.edges.iter().map(|e| *e as usize).collect() })
    }

    /// Which faces and edges go on a NURBS form, and theirs. A cylinder, cone, sphere, torus or
    /// revolution face without one takes one where none of its uses brings its own pcurve (those
    /// are on its label's parameters); an edge without one takes one (a circle about such a
    /// face's axis labelled on its frame, `form::edge`) where none of its uses brings a pcurve
    /// and every face it bounds is a plane, a spline or on a form.
    fn formed(&self) -> Result<Formed> {
        let takes: Vec<bool> = self
            .faces
            .iter()
            .map(|f| {
                f.as_ref()
                    .is_some_and(|f| f.nurbs.is_none() && form::frame_of(&f.surface).is_some() && f.loops.iter().flatten().all(|u| u.given.is_none()))
            })
            .collect();
        let n = self.edges.len();
        let (mut frames, mut open, mut given): (Vec<Vec<Frame>>, Vec<bool>, Vec<bool>) = (vec![Vec::new(); n], vec![true; n], vec![false; n]);
        for (f, takes) in self.faces.iter().zip(&takes) {
            let Some(f) = f else { continue };
            let on_form = f.nurbs.is_some()
                || *takes
                || matches!(
                    f.surface,
                    Surface::Plane { .. } | Surface::PlaneThrough { .. } | Surface::Spline { .. } | Surface::RationalSpline { .. }
                );
            let frame = if *takes { form::frame_of(&f.surface) } else { None };
            for u in f.loops.iter().flatten() {
                let e = u.edge as usize;
                if u.given.is_some()
                    && let Some(g) = given.get_mut(e)
                {
                    *g = true;
                }
                if !on_form && let Some(o) = open.get_mut(e) {
                    *o = false;
                }
                if let (Some(fr), Some(slot)) = (&frame, frames.get_mut(e)) {
                    slot.push(fr.clone());
                }
            }
        }
        let mut edges = Vec::with_capacity(n);
        for (i, a) in self.edges.iter().enumerate() {
            let free = a.nurbs.is_none() && !given.get(i).copied().unwrap_or(true) && open.get(i).copied().unwrap_or(false);
            let fr = frames.get(i).map(Vec::as_slice).unwrap_or(&[]);
            edges.push(match (free, form::edge(&a.curve, a.interval, fr, self.tolerance)) {
                (true, Some((label, iv, Some((nurbs, interval))))) => {
                    FormedEdge { label: label.clone(), label_interval: iv, nurbs: Some(nurbs), interval }
                }
                // A kept edge's interval is on its form where it has one (a circle's arc length):
                // its label's (the circle's angles) is what the face forms are measured on.
                _ => FormedEdge {
                    label: a.curve.clone(),
                    label_interval: solidcore_ops::label::curve_interval(&a.curve, a.nurbs.as_ref(), a.interval).unwrap_or(a.interval),
                    nurbs: a.nurbs.clone(),
                    interval: a.interval,
                },
            });
        }
        Ok(Formed { faces: takes, edges })
    }

    /// Face `i` as the record stores it: its loops relative to its surface's natural normal, each
    /// use with its pcurve (the record's own where the use kept one), on its NURBS form (its own,
    /// or the one [`Assembly::formed`] gives it, over its boundary's extent), and its parameter box.
    fn stored(&self, i: usize, f: &AFace, formed: &Formed) -> Result<Face> {
        let loops: Vec<Vec<AUse>> = f
            .loops
            .iter()
            .map(|l| {
                let mut l = l.clone();
                if !f.natural_out {
                    reverse(&mut l);
                }
                l
            })
            .collect();
        let uses: Vec<Vec<EdgeUse<'_>>> = loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|u| {
                        let e = self.edges.get(u.edge as usize).ok_or_else(|| invalid("edge reference"))?;
                        let fe = formed.edges.get(u.edge as usize).ok_or_else(|| invalid("edge reference"))?;
                        Ok(EdgeUse {
                            edge: u.edge,
                            curve: fe.nurbs.as_ref().unwrap_or(&fe.label),
                            interval: fe.interval,
                            forward: u.forward,
                            tolerance: e.tolerance,
                            given: u.given.as_ref(),
                        })
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<_>>()?;
        // A face taking a form: its form over its boundary's extent on its label.
        let (nurbs, kept) = if formed.faces.get(i).copied().unwrap_or(false) {
            let boundary: Vec<Vec<(&Curve, [f64; 2], bool)>> = loops
                .iter()
                .map(|l| l.iter().filter_map(|u| formed.edges.get(u.edge as usize).map(|e| (&e.label, e.label_interval, u.forward))).collect())
                .collect();
            let extent = form::extent(&f.surface, &boundary).ok_or_else(|| invalid(format!("face {i}: its boundary is not on its surface")))?;
            let (n, d) = form::surface(&f.surface, extent).ok_or_else(|| invalid(format!("face {i}: more than one turn")))?;
            (Some(n), Some(d))
        } else {
            (f.nurbs.clone(), f.domain)
        };
        let on = nurbs.as_ref().unwrap_or(&f.surface);
        let pcurves = pcurves_within(on, &uses, self.tolerance, kept).map_err(|e| invalid(format!("face {i}: {e}")))?;
        let domain = domain_of(on, &pcurves, kept).ok_or_else(|| invalid(format!("face {i}: no parameter box")))?;
        let mut edge_loops = loops.iter().zip(&pcurves).map(|(l, pc)| Loop::Edges {
            edges: l.iter().zip(pc).map(|(u, pcurve)| OrientedEdge { edge: u.edge, forward: u.forward, pcurve: pcurve.clone() }).collect(),
        });
        let mut stored = Vec::new();
        for &(position, vertex) in self.vertex_loops.get(&i).into_iter().flatten() {
            let preceding = position.saturating_sub(stored.len());
            stored.extend(edge_loops.by_ref().take(preceding));
            stored.push(Loop::Vertex { vertex });
        }
        stored.extend(edge_loops);
        Ok(Face { nurbs, surface: f.surface.clone(), domain, loops: stored })
    }
}

/// What [`Assembly::formed`] decides: which faces take a NURBS form, and each edge's label (a
/// circle relabelled on a face's frame), its interval there, and its form with its interval.
struct Formed {
    faces: Vec<bool>,
    edges: Vec<FormedEdge>,
}

struct FormedEdge {
    label: Curve,
    /// The edge's interval on `label` (angles on a circle), not on its form.
    label_interval: [f64; 2],
    nurbs: Option<Curve>,
    interval: [f64; 2],
}

/// Reverse a loop: the same edges, the other way round.
fn reverse(l: &mut [AUse]) {
    l.reverse();
    for u in l {
        u.forward = !u.forward;
    }
}

fn index(i: usize) -> Result<u32> {
    u32::try_from(i).map_err(|_| invalid("too many items"))
}

/// A face's parameter box: the source face's where it kept it, else the box of its pcurves'
/// control points (which holds the curves), inside the surface's natural domain.
fn domain_of(surface: &Surface, pcurves: &[Vec<Curve2>], kept: Option<[[f64; 2]; 2]>) -> Option<[[f64; 2]; 2]> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for c in pcurves.iter().flatten() {
        let points: Vec<[f64; 2]> = match c {
            Curve2::Spline { points, .. } => points.clone(),
            Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().map(|h| [h[0] / h[2], h[1] / h[2]]).collect(),
        };
        for p in points {
            for d in 0..2 {
                if let (Some(l), Some(h), Some(x)) = (lo.get_mut(d), hi.get_mut(d), p.get(d)) {
                    *l = l.min(*x);
                    *h = h.max(*x);
                }
            }
        }
    }
    if let Some(k) = kept {
        // The source's box, grown to hold any loop the face has now.
        for d in 0..2 {
            if let (Some(l), Some(h), Some(r)) = (lo.get_mut(d), hi.get_mut(d), k.get(d)) {
                *l = l.min(r[0]);
                *h = h.max(r[1]);
            }
        }
    }
    let natural = solidcore_ops::label::surface_natural(surface);
    let mut out = [[0.0; 2]; 2];
    for d in 0..2 {
        let (mut a, mut b) = (*lo.get(d)?, *hi.get(d)?);
        if !(a.is_finite() && b.is_finite()) {
            return None;
        }
        match natural.get(d)? {
            Natural::Periodic => b = b.min(a + std::f64::consts::TAU),
            Natural::Range(x, y) => {
                a = a.max(*x);
                b = b.min(*y);
            }
        }
        if !(a < b) {
            return None;
        }
        *out.get_mut(d)? = [a, b];
    }
    Some(out)
}

/// The body of `finished`, built from the one operand `from`, with the history whose faces are
/// `faces` (in the assembly's face order, taken-away faces skipped): each kept edge the operand
/// edge it is, each re-made one the operand edges it is a piece of, each new one where its two
/// faces meet ([`crate::record::of_faces`]). The body is the finished record, so its faces and
/// edges are numbered as the record's.
pub(crate) fn body_with_history(finished: Finished, assembly: &Assembly, from: &Body, faces: Vec<FaceProv>) -> Result<Body> {
    // The provenance of each record face, from the assembly's face order.
    let mut provs: Vec<Option<FaceProv>> = vec![None; finished.record.faces.len()];
    let mut given = faces.into_iter();
    for k in finished.faces.iter().flatten() {
        let p = given.next().ok_or_else(|| invalid("history: fewer faces than the body"))?;
        *provs.get_mut(*k).ok_or_else(|| invalid("history: face"))? = Some(p);
    }
    let faces: Option<Vec<FaceProv>> = provs.into_iter().collect();
    let edges: Vec<Vec<EdgeOrigin>> = finished
        .edges
        .iter()
        .map(|a| match assembly.edges.get(*a) {
            Some(AEdge { source: Some(edge), .. }) => crate::record::pieces_of(0, [*edge]),
            Some(AEdge { of, .. }) => crate::record::pieces_of(0, of.iter().copied()),
            None => Vec::new(),
        })
        .collect();
    let body = Body::from_record(finished.record)?;
    Ok(crate::record::attach(body, &crate::record::counts(&[from]), faces, &edges))
}

/// Whether the face `face` of `b` has its natural normal out of the material.
pub(crate) fn natural_out(b: &Brep, face: usize) -> Option<bool> {
    b.shells.iter().find_map(|s| match s {
        Shell::Faces { faces, .. } => faces.iter().find(|f| f.face as usize == face).map(|f| f.forward),
        _ => None,
    })
}
