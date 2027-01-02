//! Bodies built face by face on the record (`docs/native-brep.md`): an operation that rebuilds
//! part of a body from its own topology (an emboss on a cylinder, a raised band, a deleted face
//! healed by its neighbours) takes the body's record apart into an [`Assembly`], takes faces away,
//! adds faces bounded by new or existing edges, and hands the assembly to a kernel, which finishes
//! it into a record in canonical order (pcurves for every new use, the record's own for every use
//! kept, edge uses, regions and shells) and makes the body. The assembly is plain record values
//! and its edits here are plain bookkeeping on them; finishing it is the kernel's.
//!
//! Faces keep the record's convention as the operation gives them: each face's loops are seen
//! from the side the material is not on (the outward side), the outer loop counter-clockwise
//! and holes clockwise there; the kernel stores them relative to the surface's natural normal, as
//! the record does.

use std::collections::BTreeMap;

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Curve, Curve2, Loop, Region, Shared, Shell, Surface, Vertex};

/// Why an assembly could not be taken apart or edited, in the words the kernel's refusal gives
/// (`rebuilding the B-rep: ...`).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct AssemblyError(pub String);

fn invalid(m: impl std::fmt::Display) -> AssemblyError {
    AssemblyError(format!("rebuilding the B-rep: {m}"))
}

type Result<T> = std::result::Result<T, AssemblyError>;

impl From<AssemblyError> for crate::error::KernelError {
    /// The assembly's refusal as the operation's failure, in its words.
    fn from(e: AssemblyError) -> crate::error::KernelError {
        crate::error::KernelError::Failed(e.0)
    }
}

/// One edge of the assembly: its curve on `interval`, from `vertices[0]` to `vertices[1]`.
#[derive(Clone, Debug)]
pub struct AEdge {
    pub curve: Curve,
    /// The NURBS form the edge's parameter is on, as the record's `Edge::nurbs`.
    pub nurbs: Option<Shared<Curve>>,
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
pub struct AUse {
    pub edge: u32,
    pub forward: bool,
    pub given: Option<Shared<Curve2>>,
}

/// One face of the assembly: its surface, whether its natural normal points out of the
/// material, its loops (outer first) seen from outside, and the shell it belongs to (a shell of
/// the source record, or one added by [`Assembly::cavity`], by index).
#[derive(Clone, Debug)]
pub struct AFace {
    pub surface: Surface,
    /// The NURBS form the face's parameters are on, as the record's `Face::nurbs`: its domain,
    /// pcurves and `natural_out` are about this surface when it is given.
    pub nurbs: Option<Shared<Surface>>,
    pub natural_out: bool,
    pub loops: Vec<Vec<AUse>>,
    pub shell: usize,
    /// The source record's face whose surface and parameter box this face keeps.
    pub domain: Option<[[f64; 2]; 2]>,
}

/// A body taken apart: vertices, edges and faces that a kernel's assembling (the router's `assemble`) builds into a record.
#[derive(Clone, Debug)]
pub struct Assembly {
    pub tolerance: f64,
    pub vertices: Vec<Vertex>,
    pub edges: Vec<AEdge>,
    /// `None`: a face taken away.
    pub faces: Vec<Option<AFace>>,
    /// Vertex loops by face, each with its original position among the face's loops.
    vertex_loops: BTreeMap<usize, Vec<(usize, u32)>>,
    /// The source's regions and those of the cavities added, by shell index (shells keep their
    /// indices; a shell left with no face is dropped).
    regions: Vec<Region>,
    shells: usize,
}

/// A finished record, with where each face of the assembly went in it (`None`: taken away).
pub struct Finished {
    pub record: Brep,
    pub faces: Vec<Option<usize>>,
    /// For each edge of the record, the assembly edge it is.
    pub edges: Vec<usize>,
}

impl Assembly {
    /// The record `b` taken apart, every face and edge as it is (face i and edge i of the
    /// assembly are the record's). Only face shells: a record with wire or vertex shells is not
    /// rebuilt here.
    pub fn from_record(b: &Brep) -> Result<Assembly> {
        let assembly = Self::keeping_vertex_loops(b)?;
        if !assembly.vertex_loops.is_empty() {
            return Err(invalid("a vertex loop"));
        }
        Ok(assembly)
    }

    /// Take a record apart for an edit that preserves vertex loops on surviving faces.
    pub fn keeping_vertex_loops(b: &Brep) -> Result<Assembly> {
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
    pub fn move_vertex_loops(&mut self, from: usize, into: usize) {
        if let Some(loops) = self.vertex_loops.remove(&from) {
            self.vertex_loops.entry(into).or_default().extend(loops);
        }
    }

    /// Drop the vertex loops of face `f` at the vertices `at` holds for.
    pub fn drop_vertex_loops(&mut self, f: usize, at: impl Fn(u32) -> bool) {
        if let Some(loops) = self.vertex_loops.get_mut(&f) {
            loops.retain(|(_, v)| !at(*v));
        }
    }

    /// A new shell round a void in the material that shell `beside` bounds, with no face yet:
    /// its index. `None` where not exactly one region of material has that shell.
    pub fn cavity(&mut self, beside: usize) -> Option<usize> {
        let shell = self.shells;
        let (new, beside) = (u32::try_from(shell).ok()?, u32::try_from(beside).ok()?);
        let mut around = self.regions.iter_mut().skip(1).filter(|r| !r.void && r.shells.contains(&beside));
        let (Some(region), None) = (around.next(), around.next()) else { return None };
        region.shells.push(new);
        self.regions.push(Region { shells: vec![new], void: true });
        self.shells += 1;
        Some(shell)
    }

    /// A new vertex at `p`.
    pub fn vertex(&mut self, p: Vec3) -> Result<u32> {
        if !p.is_finite() {
            return Err(invalid("a vertex off the finite range"));
        }
        self.vertices.push(Vertex { point: [p.x, p.y, p.z], tolerance: self.tolerance });
        index(self.vertices.len() - 1)
    }

    /// A vertex's point.
    pub fn point(&self, v: u32) -> Option<Vec3> {
        self.vertices.get(v as usize).map(|v| Vec3::from(v.point))
    }

    /// A new edge on `curve` over `interval`, from `a` to `b`.
    pub fn edge(&mut self, curve: Curve, interval: [f64; 2], a: u32, b: u32) -> Result<u32> {
        self.edges.push(AEdge { curve, nurbs: None, interval, vertices: [a, b], tolerance: self.tolerance, source: None, of: Vec::new() });
        index(self.edges.len() - 1)
    }

    /// A new straight edge from vertex `a` to vertex `b` (t from 0 to 1).
    pub fn line(&mut self, a: u32, b: u32) -> Result<u32> {
        let (Some(p), Some(q)) = (self.point(a), self.point(b)) else { return Err(invalid("vertex reference")) };
        let d = p - q;
        if (d.x * d.x + d.y * d.y + d.z * d.z).sqrt() <= self.tolerance {
            return Err(invalid("a line of no length"));
        }
        self.edge(Curve::Line { start: [p.x, p.y, p.z], end: [q.x, q.y, q.z] }, [0.0, 1.0], a, b)
    }

    /// Record that edge `e` is (a piece of, or the moved) edge `of` of the assembly: the source
    /// edges under `of` are under `e`.
    pub fn piece(&mut self, e: u32, of: u32) {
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
    pub fn face(&mut self, face: AFace) {
        self.faces.push(Some(face));
    }

    /// Where an edge use starts and ends (in the loop's direction).
    pub fn ends(&self, u: &AUse) -> Option<(u32, u32)> {
        let e = self.edges.get(u.edge as usize)?;
        let [a, b] = e.vertices;
        Some(if u.forward { (a, b) } else { (b, a) })
    }

    /// The vertex loops by face, each with its original position among the face's loops.
    pub fn vertex_loops(&self) -> &BTreeMap<usize, Vec<(usize, u32)>> {
        &self.vertex_loops
    }

    /// The source's regions and those of the cavities added, by shell index.
    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// How many shells the source had, and the cavities added (shells keep their indices).
    pub fn shells(&self) -> usize {
        self.shells
    }
}

/// Reverse a loop: the same edges, the other way round.
pub fn reverse(l: &mut [AUse]) {
    l.reverse();
    for u in l {
        u.forward = !u.forward;
    }
}

fn index(i: usize) -> Result<u32> {
    u32::try_from(i).map_err(|_| invalid("too many items"))
}
