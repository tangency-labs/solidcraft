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

use solidcore_record::brep::{self, Brep};
use solidcraft_kernel_api::{HeldEdge, HeldFace, HeldLoop, HeldRegion, HeldShell, HeldTopology};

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

/// The canonical index of each of a kernel's ids ([`canonical`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Numbering {
    pub faces: HashMap<u64, u32>,
    pub edges: HashMap<u64, u32>,
    pub vertices: HashMap<u64, u32>,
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

    let mut topology = Topology {
        faces: Vec::with_capacity(face_order.walked.len()),
        edges: Vec::with_capacity(edge_order.walked.len()),
        vertices: vertex_order.walked.len(),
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
    Ok((topology, Numbering { faces: face_order.of, edges: edge_order.of, vertices: vertex_order.of }))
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
            assert_eq!(plain.edge_faces(0), crate::history::faces_of(&record.edges[0]), "{what}");
            assert_eq!(held.held_record_reads(), Some((false, 0)), "{what}");
        }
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
