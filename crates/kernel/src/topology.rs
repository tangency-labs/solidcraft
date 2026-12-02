//! A held body's topology numbered into the record's canonical order, with no record
//! (`docs/design/kernel-layer.md` §4, "Stage 2").
//!
//! A kernel gives its body's topology in its own ids ([`HeldTopology`]). [`canonical`] walks it
//! the way the record's canonical order is defined (`docs/native-brep.md`, "Canonical order")
//! and numbers faces, edges and vertices as they are first met. The walk is the one that orders
//! an exported record, so the numbers are the ones that record would have: a name built on them
//! is the name the record would give, whichever kernel holds the body and however it orders its
//! lists.

use std::collections::HashMap;

use solidcore_record::brep::history::{EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History};
use solidcore_record::brep::{self, Brep};
use solidcraft_kernel_api::{HeldEdge, HeldFace, HeldHistory, HeldLoop, HeldRegion, HeldShell, HeldTopology};

use crate::{KernelError, Result};

/// A body's topology in canonical indices: each face's loops, each edge's vertices and the
/// places it is used. No geometry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Topology {
    /// Per face, its loops in stored order.
    pub faces: Vec<Vec<TopoLoop>>,
    /// Per edge, its vertices and its uses.
    pub edges: Vec<TopoEdge>,
    /// How many vertices the body has.
    pub vertices: usize,
    /// How many bounded material regions (lumps) the body has: regions past the infinite one
    /// that are not voids.
    pub material_regions: usize,
    /// How many shells the body has, of every kind, in every region.
    pub shells: usize,
    /// How many of them are shells of faces (not a wire or a lone vertex).
    pub face_shells: usize,
}

/// A face's loop in canonical indices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopoLoop {
    /// Edges in order round the loop, each with whether the loop runs along it.
    Edges(Vec<(u32, bool)>),
    /// One vertex.
    Vertex(u32),
}

/// An edge in canonical indices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopoEdge {
    /// Its start and end vertices.
    pub vertices: [u32; 2],
    /// Where loops use it: face, loop and position in the loop, in the order the canonical walk
    /// meets them.
    pub uses: Vec<TopoUse>,
}

/// One place a loop uses an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TopoUse {
    pub face: u32,
    pub r#loop: u32,
    pub position: u32,
}

/// The canonical index of each of a kernel's ids ([`canonical`]), and the kernel's id of each
/// canonical index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Numbering {
    pub faces: HashMap<u64, u32>,
    pub edges: HashMap<u64, u32>,
    pub vertices: HashMap<u64, u32>,
    /// Per canonical face index, the kernel's id of the face.
    pub face_ids: Vec<u64>,
    /// Per canonical edge index, the kernel's id of the edge.
    pub edge_ids: Vec<u64>,
    /// Per canonical vertex index, the kernel's id of the vertex.
    pub vertex_ids: Vec<u64>,
}

impl Numbering {
    /// The kernel's id of canonical face `face`; `None` past the body's faces.
    pub fn face_id(&self, face: usize) -> Option<u64> {
        self.face_ids.get(face).copied()
    }

    /// The kernel's id of canonical edge `edge`; `None` past the body's edges.
    pub fn edge_id(&self, edge: usize) -> Option<u64> {
        self.edge_ids.get(edge).copied()
    }

    /// The kernel's id of canonical vertex `vertex`; `None` past the body's vertices.
    pub fn vertex_id(&self, vertex: usize) -> Option<u64> {
        self.vertex_ids.get(vertex).copied()
    }
}

/// Numbers in order of first appearance.
struct Order {
    of: HashMap<u64, u32>,
    walked: Vec<u64>,
}

impl Order {
    fn new() -> Order {
        Order { of: HashMap::new(), walked: Vec::new() }
    }

    fn meet(&mut self, id: u64) -> Result<()> {
        if !self.of.contains_key(&id) {
            let next = u32::try_from(self.walked.len()).map_err(|_| bad("more items than an index holds"))?;
            self.of.insert(id, next);
            self.walked.push(id);
        }
        Ok(())
    }

    fn index(&self, id: u64, what: &str) -> Result<u32> {
        self.of.get(&id).copied().ok_or_else(|| bad(&format!("the walk does not reach {what} {id}")))
    }
}

fn bad(what: &str) -> KernelError {
    KernelError::Invalid(format!("a held body's topology: {what}"))
}

/// `t` numbered into canonical order: the topology in canonical indices, and the index of each
/// of the kernel's ids. An error names what does not hold: an id listed twice, a face, edge or
/// vertex used but not listed, or one listed that the walk does not reach.
pub fn canonical(t: &HeldTopology) -> Result<(Topology, Numbering)> {
    let faces: HashMap<u64, &HeldFace> = unique(t.faces.iter().map(|f| (f.id, f)), "face")?;
    let edges: HashMap<u64, &HeldEdge> = unique(t.edges.iter().map(|e| (e.id, e)), "edge")?;

    // Faces in order of first appearance, walking regions, shells, oriented faces; each face
    // walked backwards when it is first met reversed.
    let mut face_order = Order::new();
    let mut backwards = HashMap::new();
    for shell in t.regions.iter().flat_map(|r: &HeldRegion| &r.shells) {
        if let HeldShell::Faces { faces: oriented, .. } = shell {
            for &(id, forward) in oriented {
                if !faces.contains_key(&id) {
                    return Err(bad(&format!("a shell uses face {id}, which is not listed")));
                }
                backwards.entry(id).or_insert(!forward);
                face_order.meet(id)?;
            }
        }
    }
    if face_order.walked.len() != faces.len() {
        return Err(bad("a face no shell uses"));
    }

    // Edges in order of first appearance, walking faces, loops in stored order, oriented edges
    // (from the last to the first in a face walked backwards), then wires walking shells.
    let mut edge_order = Order::new();
    for id in &face_order.walked {
        let back = backwards.get(id).copied().unwrap_or(false);
        for l in faces.get(id).map(|f| f.loops.as_slice()).unwrap_or_default() {
            if let HeldLoop::Edges(list) = l {
                let mut walk: Vec<u64> = list.iter().map(|&(e, _)| e).collect();
                if back {
                    walk.reverse();
                }
                for e in walk {
                    edge_order.meet(e)?;
                }
            }
        }
    }
    for shell in t.regions.iter().flat_map(|r| &r.shells) {
        let wires = match shell {
            HeldShell::Faces { wires, .. } => wires.as_slice(),
            HeldShell::Wire { edges } => edges.as_slice(),
            HeldShell::Vertex { .. } => &[],
        };
        for &e in wires {
            edge_order.meet(e)?;
        }
    }
    for &e in &edge_order.walked {
        if !edges.contains_key(&e) {
            return Err(bad(&format!("a loop or wire uses edge {e}, which is not listed")));
        }
    }
    if edge_order.walked.len() != edges.len() {
        return Err(bad("an edge no loop or wire uses"));
    }

    // Vertices in order of first appearance, walking edges (start, then end), then vertex loops
    // walking faces and loops, then vertex shells.
    let mut vertex_order = Order::new();
    for e in &edge_order.walked {
        for &v in edges.get(e).map(|e| e.vertices.as_slice()).unwrap_or_default() {
            vertex_order.meet(v)?;
        }
    }
    for id in &face_order.walked {
        for l in faces.get(id).map(|f| f.loops.as_slice()).unwrap_or_default() {
            if let HeldLoop::Vertex(v) = l {
                vertex_order.meet(*v)?;
            }
        }
    }
    for shell in t.regions.iter().flat_map(|r| &r.shells) {
        if let HeldShell::Vertex { vertex } = shell {
            vertex_order.meet(*vertex)?;
        }
    }

    // Each shell once: one shell bounds the regions on both its sides, so it is listed in each,
    // and is told by the least face, edge or vertex id it holds, whatever order each listing
    // gives them in (a face, an edge or a vertex belongs to one shell).
    let shells: std::collections::HashSet<(u8, Option<u64>)> = t
        .regions
        .iter()
        .flat_map(|r| &r.shells)
        .map(|s| match s {
            HeldShell::Faces { faces, wires } => (0, faces.iter().map(|f| f.0).min().or_else(|| wires.iter().copied().min())),
            HeldShell::Wire { edges } => (1, edges.iter().copied().min()),
            HeldShell::Vertex { vertex } => (2, Some(*vertex)),
        })
        .collect();
    let mut topology = Topology {
        faces: Vec::with_capacity(face_order.walked.len()),
        edges: Vec::with_capacity(edge_order.walked.len()),
        vertices: vertex_order.walked.len(),
        material_regions: t.regions.iter().skip(1).filter(|r| !r.void).count(),
        shells: shells.len(),
        face_shells: shells.iter().filter(|(kind, _)| *kind == 0).count(),
    };
    for e in &edge_order.walked {
        let held = edges.get(e).ok_or_else(|| bad("an edge lost"))?;
        let vertices = [vertex_order.index(held.vertices[0], "vertex")?, vertex_order.index(held.vertices[1], "vertex")?];
        topology.edges.push(TopoEdge { vertices, uses: Vec::new() });
    }
    for (f, id) in face_order.walked.iter().enumerate() {
        let face = u32::try_from(f).map_err(|_| bad("more faces than an index holds"))?;
        let back = backwards.get(id).copied().unwrap_or(false);
        let mut loops = Vec::new();
        for (l, held) in faces.get(id).map(|f| f.loops.as_slice()).unwrap_or_default().iter().enumerate() {
            let r#loop = u32::try_from(l).map_err(|_| bad("more loops than an index holds"))?;
            loops.push(match held {
                HeldLoop::Edges(list) => {
                    let mut out = Vec::with_capacity(list.len());
                    for &(e, forward) in list {
                        out.push((edge_order.index(e, "edge")?, forward));
                    }
                    // An edge's uses are listed as the walk meets them: backwards round a face
                    // walked backwards.
                    let mut at: Vec<usize> = (0..out.len()).collect();
                    if back {
                        at.reverse();
                    }
                    for p in at {
                        let position = u32::try_from(p).map_err(|_| bad("a loop longer than an index holds"))?;
                        if let Some(te) = out.get(p).and_then(|&(edge, _)| topology.edges.get_mut(edge as usize)) {
                            te.uses.push(TopoUse { face, r#loop, position });
                        }
                    }
                    TopoLoop::Edges(out)
                }
                HeldLoop::Vertex(v) => TopoLoop::Vertex(vertex_order.index(*v, "vertex")?),
            });
        }
        topology.faces.push(loops);
    }
    Ok((
        topology,
        Numbering {
            faces: face_order.of,
            edges: edge_order.of,
            vertices: vertex_order.of,
            face_ids: face_order.walked,
            edge_ids: edge_order.walked,
            vertex_ids: vertex_order.walked,
        },
    ))
}

/// A body's topology as naming reads it ([`crate::Body::topology`]): the record's, borrowed,
/// for a body solidcore holds (or another kernel's that gives no topology: that read is counted),
/// or the one its kernel gave, numbered into canonical order ([`canonical`]). The same faces,
/// edges, vertices and uses in the same order either way, so a name built on it is the same.
#[derive(Clone, Copy, Debug)]
pub enum BodyTopology<'a> {
    Record(&'a Brep),
    Held(&'a Topology),
}

/// One edge's uses ([`BodyTopology::edge_uses`]), in the record's order.
#[derive(Clone, Debug)]
pub enum Uses<'a> {
    Record(std::slice::Iter<'a, brep::EdgeUseRef>),
    Held(std::slice::Iter<'a, TopoUse>),
}

impl Iterator for Uses<'_> {
    type Item = TopoUse;

    fn next(&mut self) -> Option<TopoUse> {
        match self {
            Uses::Record(it) => it.next().map(|u| TopoUse { face: u.face, r#loop: u.r#loop, position: u.position }),
            Uses::Held(it) => it.next().copied(),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Uses::Record(it) => it.size_hint(),
            Uses::Held(it) => it.size_hint(),
        }
    }
}

impl ExactSizeIterator for Uses<'_> {}

impl<'a> BodyTopology<'a> {
    /// How many faces.
    pub fn face_count(self) -> usize {
        match self {
            BodyTopology::Record(r) => r.faces.len(),
            BodyTopology::Held(t) => t.faces.len(),
        }
    }

    /// How many edges.
    pub fn edge_count(self) -> usize {
        match self {
            BodyTopology::Record(r) => r.edges.len(),
            BodyTopology::Held(t) => t.edges.len(),
        }
    }

    /// How many vertices.
    pub fn vertex_count(self) -> usize {
        match self {
            BodyTopology::Record(r) => r.vertices.len(),
            BodyTopology::Held(t) => t.vertices,
        }
    }

    /// How many bounded material regions (lumps): regions past the infinite one that are not
    /// voids.
    pub fn material_region_count(self) -> usize {
        match self {
            BodyTopology::Record(r) => r.material_regions().len(),
            BodyTopology::Held(t) => t.material_regions,
        }
    }

    /// How many shells, of every kind.
    pub fn shell_count(self) -> usize {
        match self {
            BodyTopology::Record(r) => r.shells.len(),
            BodyTopology::Held(t) => t.shells,
        }
    }

    /// How many shells of faces (not a wire or a lone vertex).
    pub fn face_shell_count(self) -> usize {
        match self {
            BodyTopology::Record(r) => r.shells.iter().filter(|s| matches!(s, brep::Shell::Faces { .. })).count(),
            BodyTopology::Held(t) => t.face_shells,
        }
    }

    /// How many places round the faces' loops there are, over every face: each edge of an edge
    /// loop, and one for a loop of one vertex.
    pub fn loop_places(self) -> usize {
        match self {
            BodyTopology::Record(r) => {
                r.faces.iter().flat_map(|f| &f.loops).map(|l| if let brep::Loop::Edges { edges } = l { edges.len() } else { 1 }).sum()
            }
            BodyTopology::Held(t) => t.faces.iter().flatten().map(|l| if let TopoLoop::Edges(edges) = l { edges.len() } else { 1 }).sum(),
        }
    }

    /// Edge `e`'s uses: face, loop and position of each, the primary use first. `None` past the
    /// edges.
    pub fn edge_uses(self, e: usize) -> Option<Uses<'a>> {
        match self {
            BodyTopology::Record(r) => r.edges.get(e).map(|e| Uses::Record(e.uses.iter())),
            BodyTopology::Held(t) => t.edges.get(e).map(|e| Uses::Held(e.uses.iter())),
        }
    }

    /// Edge `e`'s start and end vertices.
    pub fn edge_vertices(self, e: usize) -> Option<[u32; 2]> {
        match self {
            BodyTopology::Record(r) => r.edges.get(e).map(|e| e.vertices),
            BodyTopology::Held(t) => t.edges.get(e).map(|e| e.vertices),
        }
    }

    /// The faces of edge `e`'s two uses, in use order, when it has exactly two; `None` for a
    /// wire, boundary or non-manifold edge, or past the edges.
    pub fn edge_face_pair(self, e: usize) -> Option<[u32; 2]> {
        let mut uses = self.edge_uses(e)?;
        if uses.len() != 2 {
            return None;
        }
        Some([uses.next()?.face, uses.next()?.face])
    }

    /// Face `f`'s edge loops in stored order, each its edges in order round it with whether the
    /// loop runs along each; a loop of one vertex is left out. `None` past the faces.
    pub fn face_edge_loops(self, f: usize) -> Option<Vec<Vec<(u32, bool)>>> {
        match self {
            BodyTopology::Record(r) => Some(
                r.faces
                    .get(f)?
                    .loops
                    .iter()
                    .filter_map(|l| match l {
                        brep::Loop::Edges { edges } => Some(edges.iter().map(|u| (u.edge, u.forward)).collect()),
                        brep::Loop::Vertex { .. } => None,
                    })
                    .collect(),
            ),
            BodyTopology::Held(t) => Some(
                t.faces
                    .get(f)?
                    .iter()
                    .filter_map(|l| match l {
                        TopoLoop::Edges(edges) => Some(edges.clone()),
                        TopoLoop::Vertex(_) => None,
                    })
                    .collect(),
            ),
        }
    }

    /// Face `f`'s loops in stored order, a loop of one vertex included. `None` past the faces.
    pub fn face_loops(self, f: usize) -> Option<Vec<TopoLoop>> {
        match self {
            BodyTopology::Record(r) => Some(
                r.faces
                    .get(f)?
                    .loops
                    .iter()
                    .map(|l| match l {
                        brep::Loop::Edges { edges } => TopoLoop::Edges(edges.iter().map(|u| (u.edge, u.forward)).collect()),
                        brep::Loop::Vertex { vertex } => TopoLoop::Vertex(*vertex),
                    })
                    .collect(),
            ),
            BodyTopology::Held(t) => t.faces.get(f).cloned(),
        }
    }

    /// The faces edge `e` bounds: each once, in the order of its uses. Empty past the edges.
    pub fn edge_faces(self, e: usize) -> Vec<usize> {
        let mut faces: Vec<usize> = Vec::with_capacity(2);
        for u in self.edge_uses(e).into_iter().flatten() {
            if !faces.contains(&(u.face as usize)) {
                faces.push(u.face as usize);
            }
        }
        faces
    }
}

/// A held body's history ([`HeldHistory`]) in canonical indices: each face and edge of the body
/// put at its index in `result` (the walk of the body's topology, [`canonical`]), each origin
/// renumbered through its operand's walk (`None`: a solidcore operand, whose ids are its record
/// indices already), and each edge's faces read from the body's topology. An error names what
/// does not hold: an operand count that is not the history's, a face or edge listed twice, one
/// the topology does not have or one it has that the history leaves out, an origin on an
/// operand past the operands or on an id its operand does not have. What it gives is checked as
/// every history is ([`crate::history::BodyHistory::check`]) by whoever keeps it.
pub fn renumber_history(h: &HeldHistory, result: &Numbering, topology: BodyTopology<'_>, operands: &[Option<&Numbering>]) -> Result<History> {
    if operands.len() != h.operands {
        return Err(bad(&format!("a history over {} operands, given {}", h.operands, operands.len())));
    }
    let numbering = |operand: usize| operands.get(operand).copied().ok_or_else(|| bad(&format!("an origin on operand {operand}, past the operands")));
    let index = |map: Option<&HashMap<u64, u32>>, id: usize, what: &str| -> Result<usize> {
        match map {
            None => Ok(id),
            Some(map) => {
                let id = u64::try_from(id).map_err(|_| bad("an id past 64 bits"))?;
                map.get(&id).map(|&i| i as usize).ok_or_else(|| bad(&format!("an origin on {what} {id}, which its operand does not have")))
            }
        }
    };
    let face_origin = |o: FaceOrigin| -> Result<FaceOrigin> {
        Ok(match o {
            FaceOrigin::Face { operand, face } => FaceOrigin::Face { operand, face: index(numbering(operand)?.map(|n| &n.faces), face, "face")? },
            FaceOrigin::Offset { operand, face } => FaceOrigin::Offset { operand, face: index(numbering(operand)?.map(|n| &n.faces), face, "face")? },
            FaceOrigin::Edge { operand, edge } => FaceOrigin::Edge { operand, edge: index(numbering(operand)?.map(|n| &n.edges), edge, "edge")? },
            other @ (FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. }) => other,
        })
    };

    let mut faces: Vec<Option<FaceProv>> = vec![None; topology.face_count()];
    for (id, prov) in &h.faces {
        let at = result.faces.get(id).ok_or_else(|| bad(&format!("the history names face {id}, which the topology does not have")))?;
        let slot = faces.get_mut(*at as usize).ok_or_else(|| bad("a face past the topology's"))?;
        if slot.is_some() {
            return Err(bad(&format!("the history lists face {id} twice")));
        }
        let origins = prov.origins.iter().map(|&o| face_origin(o)).collect::<Result<Vec<_>>>()?;
        *slot = Some(FaceProv { origins, change: prov.change });
    }
    let faces = faces.into_iter().collect::<Option<Vec<_>>>().ok_or_else(|| bad("the history leaves a face out"))?;

    let mut edges: Vec<Option<Vec<EdgeOrigin>>> = vec![None; topology.edge_count()];
    for (id, origins) in &h.edges {
        let at = result.edges.get(id).ok_or_else(|| bad(&format!("the history names edge {id}, which the topology does not have")))?;
        let slot = edges.get_mut(*at as usize).ok_or_else(|| bad("an edge past the topology's"))?;
        if slot.is_some() {
            return Err(bad(&format!("the history lists edge {id} twice")));
        }
        let origins = origins
            .iter()
            .map(|o| match o {
                EdgeOrigin::Edge { operand, edge } => {
                    Ok(EdgeOrigin::Edge { operand: *operand, edge: index(numbering(*operand)?.map(|n| &n.edges), *edge, "edge")? })
                }
                EdgeOrigin::Meet { a, b } => Ok(EdgeOrigin::meet(a.try_map(face_origin)?, b.try_map(face_origin)?)),
            })
            .collect::<Result<Vec<_>>>()?;
        *slot = Some(origins);
    }
    let edges = edges
        .into_iter()
        .enumerate()
        .map(|(e, origins)| origins.map(|origins| EdgeProv { faces: topology.edge_faces(e), origins }))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| bad("the history leaves an edge out"))?;
    Ok(History { operands: h.operands, faces, edges })
}

/// `items` by id, an error when an id is listed twice.
fn unique<'a, T>(items: impl Iterator<Item = (u64, &'a T)>, what: &str) -> Result<HashMap<u64, &'a T>> {
    let mut out = HashMap::new();
    for (id, item) in items {
        if out.insert(id, item).is_some() {
            return Err(bad(&format!("{what} {id} is listed twice")));
        }
    }
    Ok(out)
}

/// A record's topology as a kernel would give it, its ids the record's own indices: what the
/// loopback kernel answers ([`crate::loopback`]), and what the walk is checked against.
pub fn of_record(r: &Brep) -> HeldTopology {
    let id = |i: u32| u64::from(i);
    let regions = r
        .regions
        .iter()
        .map(|region| HeldRegion {
            void: region.void,
            shells: region
                .shells
                .iter()
                .filter_map(|&s| r.shells.get(s as usize))
                .map(|shell| match shell {
                    brep::Shell::Faces { faces, wires } => HeldShell::Faces {
                        faces: faces.iter().map(|f| (id(f.face), f.forward)).collect(),
                        wires: wires.iter().map(|&e| id(e)).collect(),
                    },
                    brep::Shell::Wire { edges } => HeldShell::Wire { edges: edges.iter().map(|&e| id(e)).collect() },
                    brep::Shell::Vertex { vertex } => HeldShell::Vertex { vertex: id(*vertex) },
                })
                .collect(),
        })
        .collect();
    let faces = r
        .faces
        .iter()
        .zip(0u64..)
        .map(|(f, i)| HeldFace {
            id: i,
            loops: f
                .loops
                .iter()
                .map(|l| match l {
                    brep::Loop::Edges { edges } => HeldLoop::Edges(edges.iter().map(|e| (id(e.edge), e.forward)).collect()),
                    brep::Loop::Vertex { vertex } => HeldLoop::Vertex(id(*vertex)),
                })
                .collect(),
        })
        .collect();
    let edges = r.edges.iter().zip(0u64..).map(|(e, i)| HeldEdge { id: i, vertices: e.vertices.map(id) }).collect();
    HeldTopology { regions, faces, edges }
}

/// A record's topology in its own indices, as [`canonical`] gives a held body's.
pub fn record_topology(r: &Brep) -> Topology {
    Topology {
        faces: r
            .faces
            .iter()
            .map(|f| {
                f.loops
                    .iter()
                    .map(|l| match l {
                        brep::Loop::Edges { edges } => TopoLoop::Edges(edges.iter().map(|e| (e.edge, e.forward)).collect()),
                        brep::Loop::Vertex { vertex } => TopoLoop::Vertex(*vertex),
                    })
                    .collect()
            })
            .collect(),
        edges: r
            .edges
            .iter()
            .map(|e| TopoEdge {
                vertices: e.vertices,
                uses: e.uses.iter().map(|u| TopoUse { face: u.face, r#loop: u.r#loop, position: u.position }).collect(),
            })
            .collect(),
        vertices: r.vertices.len(),
        material_regions: r.material_regions().len(),
        shells: r.shells.len(),
        face_shells: r.shells.iter().filter(|s| matches!(s, brep::Shell::Faces { .. })).count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::Vec3;

    /// `t` as another kernel might give it: its own ids (not the record's indices) and its lists
    /// in another order.
    fn scrambled(t: &HeldTopology) -> HeldTopology {
        let id = |i: u64| 1_000_003 * i + 17;
        let mut faces: Vec<HeldFace> = t
            .faces
            .iter()
            .map(|f| HeldFace {
                id: id(f.id),
                loops: f
                    .loops
                    .iter()
                    .map(|l| match l {
                        HeldLoop::Edges(list) => HeldLoop::Edges(list.iter().map(|&(e, d)| (id(e), d)).collect()),
                        HeldLoop::Vertex(v) => HeldLoop::Vertex(id(*v)),
                    })
                    .collect(),
            })
            .collect();
        faces.reverse();
        let mut edges: Vec<HeldEdge> = t.edges.iter().map(|e| HeldEdge { id: id(e.id), vertices: e.vertices.map(id) }).collect();
        let third = edges.len() / 3;
        edges.rotate_left(third);
        let regions = t
            .regions
            .iter()
            .map(|r| HeldRegion {
                void: r.void,
                shells: r
                    .shells
                    .iter()
                    .map(|s| match s {
                        HeldShell::Faces { faces, wires } => HeldShell::Faces {
                            faces: faces.iter().map(|&(f, d)| (id(f), d)).collect(),
                            wires: wires.iter().map(|&e| id(e)).collect(),
                        },
                        HeldShell::Wire { edges } => HeldShell::Wire { edges: edges.iter().map(|&e| id(e)).collect() },
                        HeldShell::Vertex { vertex } => HeldShell::Vertex { vertex: id(*vertex) },
                    })
                    .collect(),
            })
            .collect();
        HeldTopology { regions, faces, edges }
    }

    fn bodies() -> Vec<(&'static str, crate::Body)> {
        let lo = Vec3::new(0.0, 0.0, 0.0);
        let boxed = crate::box_solid(lo, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let tool = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 0.0), 4.0).unwrap();
        vec![("box", boxed), ("cylinder", tool), ("drilled box", drilled), ("ball", ball)]
    }

    /// A record's topology given by another kernel in its own ids and order is numbered back
    /// into exactly the record's order: every face, edge and vertex the index the record gives
    /// it, every loop and use as the record has them.
    #[test]
    fn a_held_topology_is_numbered_as_its_record() {
        for (what, body) in bodies() {
            let record = body.record();
            let held = of_record(record);
            let (plain, numbering) = canonical(&held).unwrap();
            assert_eq!(plain, record_topology(record), "{what}");
            assert!(numbering.faces.iter().all(|(&id, &i)| id == u64::from(i)), "{what}: faces keep their record index");
            let (topology, numbering) = canonical(&scrambled(&held)).unwrap();
            assert_eq!(topology, record_topology(record), "{what}: in another kernel's ids and order");
            assert_eq!(numbering.edges.len(), record.edges.len(), "{what}");
            assert_eq!(numbering.vertices.len(), record.vertices.len(), "{what}");
        }
    }

    /// A kernel that gives a record's topology in its own ids and order, and the record only
    /// when it is read.
    #[derive(Debug)]
    struct Scrambled(Brep);

    impl solidcraft_kernel_api::HeldBody for Scrambled {
        fn backend(&self) -> solidcraft_kernel_api::BackendId {
            solidcraft_kernel_api::BackendId("scrambled")
        }
        fn export(&self) -> std::result::Result<solidcraft_kernel_api::Exported, solidcraft_kernel_api::BackendError> {
            Ok(solidcraft_kernel_api::Exported { record: self.0.clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<HeldTopology, solidcraft_kernel_api::BackendError>> {
            Some(Ok(scrambled(&of_record(&self.0))))
        }
    }

    /// A kernel that gives a body's topology and the surface of each face in its own ids and
    /// order, and the record only when it is read.
    #[derive(Debug)]
    struct Surfaced(crate::Body);

    impl solidcraft_kernel_api::HeldBody for Surfaced {
        fn backend(&self) -> solidcraft_kernel_api::BackendId {
            solidcraft_kernel_api::BackendId("surfaced")
        }
        fn export(&self) -> std::result::Result<solidcraft_kernel_api::Exported, solidcraft_kernel_api::BackendError> {
            Ok(solidcraft_kernel_api::Exported { record: self.0.record().clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<HeldTopology, solidcraft_kernel_api::BackendError>> {
            Some(Ok(scrambled(&of_record(self.0.record()))))
        }
        fn tolerance(&self) -> Option<f64> {
            Some(self.0.tolerance())
        }
        fn vertex_point(&self, vertex: u64) -> Option<std::result::Result<[f64; 3], solidcraft_kernel_api::BackendError>> {
            let vertex = usize::try_from(vertex.checked_sub(17)? / 1_000_003).ok()?;
            self.0.vertex_point(vertex).map(|p| Ok([p.x, p.y, p.z]))
        }
        fn face_surface(&self, face: u64) -> Option<std::result::Result<solidcraft_kernel_api::HeldSurface, solidcraft_kernel_api::BackendError>> {
            // the inverse of `scrambled`'s ids
            let face = usize::try_from(face.checked_sub(17)? / 1_000_003).ok()?;
            Some(Ok(match crate::surface_kind::face_surface(&self.0, face) {
                Some(s) => crate::surface_kind::to_held(s),
                None => crate::surface_kind::held_label(&self.0, face),
            }))
        }
        fn face_plane(
            &self,
            face: u64,
        ) -> Option<std::result::Result<Option<solidcraft_kernel_api::HeldPlane>, solidcraft_kernel_api::BackendError>> {
            let face = usize::try_from(face.checked_sub(17)? / 1_000_003).ok()?;
            let arr = |v: Vec3| [v.x, v.y, v.z];
            Some(Ok(self.0.planar_face(face).map(|p| solidcraft_kernel_api::HeldPlane { origin: arr(p.origin), x: arr(p.x), y: arr(p.y) })))
        }
        fn edge_curve(
            &self,
            edge: u64,
        ) -> Option<std::result::Result<Box<dyn solidcraft_kernel_api::HeldCurve>, solidcraft_kernel_api::BackendError>> {
            let edge = usize::try_from(edge.checked_sub(17)? / 1_000_003).ok()?;
            self.0.edge_curve(edge).map(|c| Ok(Box::new(Curved(c)) as Box<dyn solidcraft_kernel_api::HeldCurve>))
        }
        fn edge_tolerance(&self, edge: u64) -> Option<std::result::Result<f64, solidcraft_kernel_api::BackendError>> {
            let edge = usize::try_from(edge.checked_sub(17)? / 1_000_003).ok()?;
            self.0.edge_tolerance(edge).map(Ok)
        }
        fn vertex_tolerance(&self, vertex: u64) -> Option<std::result::Result<f64, solidcraft_kernel_api::BackendError>> {
            let vertex = usize::try_from(vertex.checked_sub(17)? / 1_000_003).ok()?;
            self.0.vertex_tolerance(vertex).map(Ok)
        }
    }

    /// An edge curve [`Surfaced`] gives: its body's, in the record's parameter.
    #[derive(Debug)]
    struct Curved(crate::EdgeCurve);

    impl solidcraft_kernel_api::HeldCurve for Curved {
        fn interval(&self) -> [f64; 2] {
            self.0.interval()
        }
        fn point(&self, t: f64) -> Option<[f64; 3]> {
            self.0.point(t).map(|p| [p.x, p.y, p.z])
        }
        fn tangent(&self, t: f64) -> Option<[f64; 3]> {
            self.0.tangent(t).map(|p| [p.x, p.y, p.z])
        }
        fn kind(&self) -> solidcraft_kernel_api::HeldCurveKind {
            self.0.kind().to_held()
        }
        fn exact(&self) -> Option<solidcraft_kernel_api::EdgeExact> {
            self.0.exact()
        }
    }

    /// A held body's faces lie on the surfaces and planes its kernel gives, found by their ids in
    /// its topology, with no record read: the same surface, kind and plane, face by face, as the
    /// record's, the same vertex points and tolerances, the same edge curves, tolerances,
    /// distances and middles, and the same tolerance and count of lumps.
    #[test]
    fn a_held_body_gives_its_face_surfaces_and_planes_without_its_record() {
        let mut all = bodies();
        all.push(("torus", crate::torus(Vec3::new(0.0, 0.0, 0.0), 10.0, 2.0).unwrap()));
        for (what, body) in all {
            let held = crate::Body::held(std::sync::Arc::new(Surfaced(body.clone())));
            for f in 0..=body.face_count() {
                let want = crate::surface_kind::face_surface(&body, f);
                assert_eq!(crate::surface_kind::face_surface(&held, f), want, "{what}: face {f}");
                assert_eq!(crate::surface_kind::face_surface_kind(&held, f), crate::face_surface_kind(&body, f), "{what}: face {f}");
                assert_eq!(crate::FaceSurfaceKind::of_found(&held, f, want), crate::face_surface_kind(&body, f), "{what}: face {f}");
                assert_eq!(held.planar_face(f), body.planar_face(f), "{what}: face {f}");
                assert_eq!(crate::face_label(&held, f), crate::face_label(&body, f), "{what}: face {f}");
            }
            for v in 0..=body.record().vertices.len() {
                assert_eq!(held.vertex_point(v), body.vertex_point(v), "{what}: vertex {v}");
                assert_eq!(held.vertex_tolerance(v), body.vertex_tolerance(v), "{what}: vertex {v}");
            }
            let probe = Vec3::new(3.0, -4.0, 5.0);
            for e in 0..=body.edge_count() {
                assert_eq!(held.edge_tolerance(e), body.edge_tolerance(e), "{what}: edge {e}");
                let (h, b) = (held.edge_curve(e), body.edge_curve(e));
                assert_eq!(h.is_some(), b.is_some(), "{what}: edge {e}");
                if let (Some(h), Some(b)) = (h, b) {
                    let [t0, t1] = b.interval();
                    assert_eq!(h.interval(), [t0, t1], "{what}: edge {e}");
                    assert_eq!(h.kind(), b.kind(), "{what}: edge {e}");
                    for k in 0..=8 {
                        let t = t0 + (t1 - t0) * f64::from(k) / 8.0;
                        assert_eq!(h.point(t), b.point(t), "{what}: edge {e} at {t}");
                        assert_eq!(h.tangent(t), b.tangent(t), "{what}: edge {e} at {t}");
                    }
                }
                let distance = |b: &crate::Body| crate::curvature_comb::edge_distance(b, e, probe).unwrap();
                assert_eq!(distance(&held), distance(&body), "{what}: edge {e}");
                let middle = |b: &crate::Body| crate::curvature_comb::edge_middle(b, e).unwrap();
                assert_eq!(middle(&held), middle(&body), "{what}: edge {e}");
            }
            let near = |b: &crate::Body| crate::curvature_comb::comb_edge_near(b, probe).unwrap();
            assert_eq!(near(&held), near(&body), "{what}");
            assert_eq!(held.tolerance().to_bits(), body.tolerance().to_bits(), "{what}");
            assert_eq!(held.material_region_count(), body.material_region_count(), "{what}");
            assert_eq!(held.material_region_count(), body.record().material_regions().len(), "{what}");
            assert_eq!(held.topology().shell_count(), body.record().shells.len(), "{what}");
            assert_eq!(held.shell_count(), body.shell_count(), "{what}");
            assert_eq!(held.held_record_reads(), Some((false, 0)), "{what}");
            // The circle an edge lies on is the same too (a straight edge's test for one reads
            // the body's size, which the record gives when its kernel gives no box).
            for e in 0..=body.edge_count() {
                assert_eq!(crate::edge_circle(&held, e), crate::edge_circle(&body, e), "{what}: edge {e}");
            }
        }
    }

    /// A kernel that gives a record's topology and the history that made it in its own ids and
    /// order, and the record only when it is read.
    #[derive(Debug)]
    struct Historied {
        record: Brep,
        history: Option<HeldHistory>,
    }

    impl solidcraft_kernel_api::HeldBody for Historied {
        fn backend(&self) -> solidcraft_kernel_api::BackendId {
            solidcraft_kernel_api::BackendId("historied")
        }
        fn export(&self) -> std::result::Result<solidcraft_kernel_api::Exported, solidcraft_kernel_api::BackendError> {
            Ok(solidcraft_kernel_api::Exported { record: self.record.clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<HeldTopology, solidcraft_kernel_api::BackendError>> {
            Some(Ok(scrambled(&of_record(&self.record))))
        }
        fn history(&self) -> Option<std::result::Result<HeldHistory, solidcraft_kernel_api::BackendError>> {
            self.history.clone().map(Ok)
        }
    }

    /// `h` as a kernel holding its result in the ids [`scrambled`] gives would report it: the
    /// result's faces and edges by those ids, in reverse order, and the origins on each operand
    /// whose ids are scrambled too (`scrambled_operands`) by its ids.
    fn held_history(h: &History, scrambled_operands: &[bool]) -> HeldHistory {
        let id = |i: usize| 1_000_003 * i + 17;
        let on = |operand: usize, i: usize| if scrambled_operands.get(operand).copied().unwrap_or(false) { id(i) } else { i };
        let face = |o: FaceOrigin| match o {
            FaceOrigin::Face { operand, face } => FaceOrigin::Face { operand, face: on(operand, face) },
            FaceOrigin::Offset { operand, face } => FaceOrigin::Offset { operand, face: on(operand, face) },
            FaceOrigin::Edge { operand, edge } => FaceOrigin::Edge { operand, edge: on(operand, edge) },
            other => other,
        };
        let faces = h
            .faces
            .iter()
            .enumerate()
            .map(|(i, f)| (id(i) as u64, FaceProv { origins: f.origins.iter().map(|&o| face(o)).collect(), change: f.change }))
            .rev()
            .collect();
        let edges = h
            .edges
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let origins = e
                    .origins
                    .iter()
                    .map(|o| match o {
                        EdgeOrigin::Edge { operand, edge } => EdgeOrigin::Edge { operand: *operand, edge: on(*operand, *edge) },
                        EdgeOrigin::Meet { a, b } => {
                            EdgeOrigin::meet(a.try_map(|o| Ok::<_, ()>(face(o))).unwrap(), b.try_map(|o| Ok::<_, ()>(face(o))).unwrap())
                        }
                    })
                    .collect();
                (id(i) as u64, origins)
            })
            .rev()
            .collect();
        HeldHistory { operands: h.operands, faces, edges }
    }

    /// A held body's history, given in its kernel's ids over operands in theirs, is renumbered
    /// into exactly the history the record has, with no record read; a history over the wrong
    /// operands, or one leaving a face out, is refused.
    #[test]
    fn a_held_history_in_kernel_ids_is_renumbered_into_the_records() {
        let boxed = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let tool = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let want = drilled.history().expect("a cut reports its history").clone();
        let hold =
            |record: &Brep, history: Option<HeldHistory>| crate::Body::held(std::sync::Arc::new(Historied { record: record.clone(), history }));

        let over_solidcore = hold(drilled.record(), Some(held_history(&want, &[false, false])));
        assert_eq!(over_solidcore.kernel_history(Some(&[&boxed, &tool])).unwrap().unwrap(), want);
        assert_eq!(over_solidcore.held_record_reads(), Some((false, 0)));

        let (held_box, held_tool) = (hold(boxed.record(), None), hold(tool.record(), None));
        let over_held = hold(drilled.record(), Some(held_history(&want, &[true, true])));
        assert_eq!(over_held.kernel_history(Some(&[&held_box, &held_tool])).unwrap().unwrap(), want);
        assert_eq!(over_held.held_record_reads(), Some((false, 0)));
        assert_eq!(held_box.held_record_reads(), Some((false, 0)));
        let tool_in_record_ids = hold(drilled.record(), Some(held_history(&want, &[true, false])));
        assert!(tool_in_record_ids.kernel_history(Some(&[&held_box, &held_tool])).unwrap().is_err(), "the held tool's kernel has no such ids");

        assert!(over_solidcore.kernel_history(Some(&[&boxed])).unwrap().is_err(), "one operand short");
        let mut short = held_history(&want, &[false, false]);
        short.faces.pop();
        assert!(
            hold(drilled.record(), Some(short))
                .kernel_history(Some(&[&boxed, &tool]))
                .unwrap()
                .is_err_and(|e| e.to_string().contains("leaves a face out"))
        );
        assert!(boxed.kernel_history(None).is_none(), "a solidcore body's history is its own");
    }

    /// A held body's topology view answers as its record's does, edge by edge, and reads no
    /// record; a solidcore body's view is its record's.
    #[test]
    fn a_held_body_gives_its_topology_without_its_record() {
        for (what, body) in bodies() {
            let record = body.record().clone();
            let held = crate::Body::held(std::sync::Arc::new(Scrambled(record.clone())));
            let (view, plain) = (held.topology(), BodyTopology::Record(&record));
            assert!(matches!(view, BodyTopology::Held(_)), "{what}");
            assert!(matches!(body.topology(), BodyTopology::Record(_)), "{what}");
            assert_eq!(
                (view.face_count(), view.edge_count(), view.vertex_count()),
                (record.faces.len(), record.edges.len(), record.vertices.len()),
                "{what}"
            );
            for e in 0..=record.edges.len() {
                assert_eq!(
                    view.edge_uses(e).map(Iterator::collect::<Vec<_>>),
                    plain.edge_uses(e).map(Iterator::collect::<Vec<_>>),
                    "{what}: edge {e}"
                );
                assert_eq!(view.edge_vertices(e), plain.edge_vertices(e), "{what}: edge {e}");
                assert_eq!(view.edge_face_pair(e), plain.edge_face_pair(e), "{what}: edge {e}");
                assert_eq!(view.edge_faces(e), plain.edge_faces(e), "{what}: edge {e}");
            }
            for f in 0..=record.faces.len() {
                assert_eq!(view.face_edge_loops(f), plain.face_edge_loops(f), "{what}: face {f}");
            }
            assert_eq!(plain.edge_faces(0), crate::history::faces_of(&record.edges[0]), "{what}");
            assert_eq!(held.held_record_reads(), Some((false, 0)), "{what}");
        }
    }

    /// A kernel that gives a record's topology in its own ids and order, and no record: its
    /// export fails.
    #[derive(Debug)]
    struct Unexported(Brep);

    impl solidcraft_kernel_api::HeldBody for Unexported {
        fn backend(&self) -> solidcraft_kernel_api::BackendId {
            solidcraft_kernel_api::BackendId("unexported")
        }
        fn export(&self) -> std::result::Result<solidcraft_kernel_api::Exported, solidcraft_kernel_api::BackendError> {
            Err(solidcraft_kernel_api::BackendError::Exchange("no record here".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<HeldTopology, solidcraft_kernel_api::BackendError>> {
            Some(Ok(scrambled(&of_record(&self.0))))
        }
    }

    /// A query its kernel does not answer reads the record; when the record cannot be made, the
    /// query is refused with why, not answered from the empty record standing in for it.
    #[test]
    fn a_query_whose_record_cannot_be_made_is_refused_with_why() {
        let boxed = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        fn refused<T>(r: &crate::Result<T>) -> bool {
            r.as_ref().is_err_and(|e| e.to_string().contains("no record here"))
        }
        let held = || crate::Body::held(std::sync::Arc::new(Unexported(boxed.record().clone())));
        let probe = Vec3::new(3.0, -4.0, 5.0);
        // Each on a body whose record was never made: the query's own read makes it, and fails.
        let middle = crate::curvature_comb::edge_middle(&held(), 0);
        assert!(refused(&middle), "{middle:?}");
        let distance = crate::curvature_comb::edge_distance(&held(), 0, probe);
        assert!(refused(&distance), "{distance:?}");
        let near = crate::curvature_comb::comb_edge_near(&held(), probe);
        assert!(refused(&near), "{near:?}");
        // And on one whose record was made and failed before it was asked.
        let read = held();
        assert!(read.record().edges.is_empty());
        assert!(refused(&crate::curvature_comb::edge_middle(&read, 0)));
    }

    #[test]
    fn a_held_topology_that_does_not_hold_together_is_refused() {
        let boxed = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let held = of_record(boxed.record());
        let mut twice = held.clone();
        twice.faces.push(twice.faces[0].clone());
        assert!(canonical(&twice).is_err_and(|e| e.to_string().contains("listed twice")));
        let mut loose = held.clone();
        loose.faces.push(HeldFace { id: 99, loops: Vec::new() });
        assert!(canonical(&loose).is_err_and(|e| e.to_string().contains("no shell uses")));
        let mut missing = held.clone();
        missing.edges.pop();
        assert!(canonical(&missing).is_err_and(|e| e.to_string().contains("not listed")));
        let mut extra = held;
        extra.edges.push(HeldEdge { id: 99, vertices: [0, 1] });
        assert!(canonical(&extra).is_err_and(|e| e.to_string().contains("no loop or wire uses")));
    }
}
