//! A body's topology ([`Topologies`]): how many faces, edges and vertices it has, each face's
//! loops (its edges in order round each, and which way the loop runs along each), and each
//! edge's vertices and faces. Indices are the body's canonical order (`docs/native-brep.md`,
//! "Canonical order"), the order names and picks use, whichever kernel holds the body. No
//! geometry: a feature reads a face's boundary here, then asks the kernel about each edge.

use std::collections::HashMap;

use solidcore_record::brep::{self, Brep};

use crate::Backend;
use crate::{HeldEdge, HeldFace, HeldLoop, HeldRegion, HeldShell, HeldTopology};

/// One loop of a face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FaceLoop {
    /// Edges in order round the loop, each with whether the loop runs along it (from its start
    /// vertex to its end).
    Edges(Vec<(usize, bool)>),
    /// A loop of one vertex (the apex of a cone, the pole of a sphere).
    Vertex(usize),
}

impl FaceLoop {
    /// The loop's edges in order; none for a loop of one vertex.
    pub fn edges(&self) -> impl Iterator<Item = usize> + '_ {
        let edges: &[(usize, bool)] = match self {
            FaceLoop::Edges(e) => e,
            FaceLoop::Vertex(_) => &[],
        };
        edges.iter().map(|&(e, _)| e)
    }
}

/// How many faces, edges and vertices a body has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TopologyCounts {
    /// Faces.
    pub faces: usize,
    /// Edges.
    pub edges: usize,
    /// Vertices.
    pub vertices: usize,
}

/// A kernel's reading of its bodies' topology, general to any B-rep kernel.
pub trait Topologies: Backend {
    /// How many faces, edges and vertices `body` has.
    fn topology_counts(&self, body: &Self::Form) -> Result<TopologyCounts, Self::Error>;

    /// Face `face`'s loops in the order the body stores them (for a face of a solid, its outer
    /// loop first). An error past the faces.
    fn face_loops(&self, body: &Self::Form, face: usize) -> Result<Vec<FaceLoop>, Self::Error>;

    /// Edge `edge`'s start and end vertices. An error past the edges.
    fn edge_vertices(&self, body: &Self::Form, edge: usize) -> Result<[usize; 2], Self::Error>;

    /// The faces edge `edge` bounds, each once, in the order of its uses (two for an edge of a
    /// closed manifold solid, one for a sheet's boundary, none for a wire). An error past the
    /// edges.
    fn edge_faces(&self, body: &Self::Form, edge: usize) -> Result<Vec<usize>, Self::Error>;

    /// Face `face`'s edges, each once, in loop order: what a feature walks to read a face's
    /// boundary.
    fn face_edges(&self, body: &Self::Form, face: usize) -> Result<Vec<usize>, Self::Error> {
        let mut out = Vec::new();
        for l in self.face_loops(body, face)? {
            for e in l.edges() {
                if !out.contains(&e) {
                    out.push(e);
                }
            }
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------
// A held body's topology numbered into the record's canonical order, with no record
// (`docs/design/kernel-layer.md` §4, "Stage 2"). A kernel gives its body's topology in its own
// ids ([`HeldTopology`]). [`canonical`] walks it the way the record's canonical order is defined
// (`docs/native-brep.md`, "Canonical order") and numbers faces, edges and vertices as they are
// first met. The walk is the one that orders an exported record, so the numbers are the ones that
// record would have: a name built on them is the name the record would give, whichever kernel
// holds the body and however it orders its lists. Plain combinatorics on the kernel's topology
// and the record's, shared by every build (the stub's held bodies number themselves here too).

/// Why a held body's topology does not number: an id listed twice, an item used but not listed,
/// or one listed that the walk does not reach (`a held body's topology: ...`).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct TopologyError(pub String);

impl From<TopologyError> for crate::error::KernelError {
    /// A topology that does not number, as invalid input in its words.
    fn from(e: TopologyError) -> crate::error::KernelError {
        crate::error::KernelError::Invalid(e.0)
    }
}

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
    /// What each shell holds, each shell once ([`BodyTopology::shells`]).
    pub shell_members: Vec<TopoShell>,
    /// Each region, the infinite one first: its shells (positions in `shell_members`) and
    /// whether it is a void. A region's first shell is its outer one
    /// ([`BodyTopology::open_face_shells`]).
    pub regions: Vec<TopoRegion>,
}

/// A region of a body in canonical indices ([`Topology::regions`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TopoRegion {
    /// Its shells, positions in [`Topology::shell_members`], in stored order.
    pub shells: Vec<u32>,
    /// Whether it is a void (no material).
    pub void: bool,
}

/// What one shell holds, in canonical indices ([`BodyTopology::shells`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopoShell {
    /// Faces, each with whether the shell uses it forward (its normal in the shell is its
    /// surface's natural normal), and the loose edges it holds.
    Faces { faces: Vec<(u32, bool)>, wires: Vec<u32> },
    /// Edges alone.
    Wire { edges: Vec<u32> },
    /// One vertex alone.
    Vertex { vertex: u32 },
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

    fn meet(&mut self, id: u64) -> Result<(), TopologyError> {
        if !self.of.contains_key(&id) {
            let next = u32::try_from(self.walked.len()).map_err(|_| bad("more items than an index holds"))?;
            self.of.insert(id, next);
            self.walked.push(id);
        }
        Ok(())
    }

    fn index(&self, id: u64, what: &str) -> Result<u32, TopologyError> {
        self.of.get(&id).copied().ok_or_else(|| bad(&format!("the walk does not reach {what} {id}")))
    }
}

fn bad(what: &str) -> TopologyError {
    TopologyError(format!("a held body's topology: {what}"))
}

/// `t` numbered into canonical order: the topology in canonical indices, and the index of each
/// of the kernel's ids. An error names what does not hold: an id listed twice, a face, edge or
/// vertex used but not listed, or one listed that the walk does not reach.
pub fn canonical(t: &HeldTopology) -> Result<(Topology, Numbering), TopologyError> {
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
    let shell_key = |s: &HeldShell| -> (u8, Option<u64>) {
        match s {
            HeldShell::Faces { faces, wires } => (0, faces.iter().map(|f| f.0).min().or_else(|| wires.iter().copied().min())),
            HeldShell::Wire { edges } => (1, edges.iter().copied().min()),
            HeldShell::Vertex { vertex } => (2, Some(*vertex)),
        }
    };
    let mut shells = std::collections::HashMap::new();
    let mut shell_members = Vec::new();
    for s in t.regions.iter().flat_map(|r| &r.shells) {
        let key = shell_key(s);
        if shells.contains_key(&key) {
            continue;
        }
        shells.insert(key, u32::try_from(shells.len()).map_err(|_| bad("more shells than 32 bits number"))?);
        let edge = |e: &u64| edge_order.index(*e, "edge");
        shell_members.push(match s {
            HeldShell::Faces { faces, wires } => TopoShell::Faces {
                faces: faces.iter().map(|&(f, forward)| Ok((face_order.index(f, "face")?, forward))).collect::<Result<_, TopologyError>>()?,
                wires: wires.iter().map(edge).collect::<Result<_, _>>()?,
            },
            HeldShell::Wire { edges } => TopoShell::Wire { edges: edges.iter().map(edge).collect::<Result<_, _>>()? },
            HeldShell::Vertex { vertex } => TopoShell::Vertex { vertex: vertex_order.index(*vertex, "vertex")? },
        });
    }
    let mut topology = Topology {
        faces: Vec::with_capacity(face_order.walked.len()),
        edges: Vec::with_capacity(edge_order.walked.len()),
        vertices: vertex_order.walked.len(),
        material_regions: t.regions.iter().skip(1).filter(|r| !r.void).count(),
        shells: shells.len(),
        face_shells: shells.keys().filter(|(kind, _)| *kind == 0).count(),
        shell_members,
        regions: t
            .regions
            .iter()
            .map(|r| {
                let shells =
                    r.shells.iter().map(|s| shells.get(&shell_key(s)).copied().ok_or_else(|| bad("a shell lost"))).collect::<Result<_, _>>()?;
                Ok(TopoRegion { shells, void: r.void })
            })
            .collect::<Result<_, TopologyError>>()?,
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

/// A body's topology as naming reads it (the router's `Body::topology`): the record's, borrowed,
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

    /// All regions in the topology, including the infinite region and any bounded voids.
    pub fn region_count(self) -> usize {
        match self {
            BodyTopology::Record(r) => r.regions.len(),
            BodyTopology::Held(t) => t.regions.len(),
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

    /// What each shell holds, each shell once: its faces with the sense it uses each in and its
    /// loose edges, or its edges, or its vertex. The record's shells in its order for a record;
    /// the shells as the walk first meets them for a topology a kernel gave.
    pub fn shells(self) -> Vec<TopoShell> {
        match self {
            BodyTopology::Record(r) => r.shells.iter().map(record_shell).collect(),
            BodyTopology::Held(t) => t.shell_members.clone(),
        }
    }

    /// Each region, the infinite one first: its shells (positions as in [`BodyTopology::shells`])
    /// and whether it is a void.
    pub fn regions(self) -> Vec<TopoRegion> {
        match self {
            BodyTopology::Record(r) => r.regions.iter().map(|region| TopoRegion { shells: region.shells.clone(), void: region.void }).collect(),
            BodyTopology::Held(t) => t.regions.clone(),
        }
    }

    /// The shells of faces that are not closed: each the first shell of no region past the
    /// infinite one (positions as in [`BodyTopology::shells`]). A body's validity names them.
    pub fn open_face_shells(self) -> Vec<usize> {
        let (first, faces): (Vec<u32>, Vec<bool>) = match self {
            BodyTopology::Record(r) => (
                r.regions.iter().skip(1).filter_map(|region| region.shells.first().copied()).collect(),
                r.shells.iter().map(|s| matches!(s, brep::Shell::Faces { .. })).collect(),
            ),
            BodyTopology::Held(t) => (
                t.regions.iter().skip(1).filter_map(|region| region.shells.first().copied()).collect(),
                t.shell_members.iter().map(|s| matches!(s, TopoShell::Faces { .. })).collect(),
            ),
        };
        faces.into_iter().enumerate().filter(|&(i, face)| face && !u32::try_from(i).is_ok_and(|i| first.contains(&i))).map(|(i, _)| i).collect()
    }

    /// Faces of each bounded material region, in the order used by [`crate::HeldBody::parts`].
    /// Walk every shell of the region in stored order, including those around its voids.
    /// A region with no faces still has a place in the result.
    pub fn material_region_faces(self) -> Vec<Vec<u32>> {
        let faces_of = |shells: &[u32]| {
            let mut out = Vec::new();
            for &s in shells {
                match self {
                    BodyTopology::Record(r) => {
                        if let Some(brep::Shell::Faces { faces, .. }) = r.shells.get(s as usize) {
                            out.extend(faces.iter().map(|f| f.face));
                        }
                    }
                    BodyTopology::Held(t) => {
                        if let Some(TopoShell::Faces { faces, .. }) = t.shell_members.get(s as usize) {
                            out.extend(faces.iter().map(|&(face, _)| face));
                        }
                    }
                }
            }
            out
        };
        match self {
            BodyTopology::Record(r) => r.regions.iter().skip(1).filter(|r| !r.void).map(|r| faces_of(&r.shells)).collect(),
            BodyTopology::Held(t) => t.regions.iter().skip(1).filter(|r| !r.void).map(|r| faces_of(&r.shells)).collect(),
        }
    }

    /// The faces round each closed void of the body: those of the outer shell of each bounded
    /// region that is empty space.
    pub fn void_faces(self) -> Vec<Vec<u32>> {
        let outer: Vec<u32> = match self {
            BodyTopology::Record(r) => {
                r.regions.iter().skip(1).filter(|region| region.void).filter_map(|region| region.shells.first().copied()).collect()
            }
            BodyTopology::Held(t) => {
                t.regions.iter().skip(1).filter(|region| region.void).filter_map(|region| region.shells.first().copied()).collect()
            }
        };
        if outer.is_empty() {
            return Vec::new();
        }
        let shells = self.shells();
        outer
            .into_iter()
            .filter_map(|i| match shells.get(usize::try_from(i).ok()?)? {
                TopoShell::Faces { faces, .. } => Some(faces.iter().map(|&(face, _)| face).collect()),
                TopoShell::Wire { .. } | TopoShell::Vertex { .. } => None,
            })
            .collect()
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

    /// As [`Self::face_loops`], but check both limits before copying any part of the face.
    /// The use limit is shared by all edge loops. A vertex loop only counts towards the loop limit.
    pub fn face_loops_bounded(self, f: usize, max_loops: usize, max_uses: usize) -> Option<Vec<TopoLoop>> {
        match self {
            BodyTopology::Record(r) => {
                let loops = &r.faces.get(f)?.loops;
                if loops.len() > max_loops {
                    return None;
                }
                loops.iter().try_fold(max_uses, |left, wire| match wire {
                    brep::Loop::Edges { edges } => left.checked_sub(edges.len()),
                    brep::Loop::Vertex { .. } => Some(left),
                })?;
            }
            BodyTopology::Held(t) => {
                let loops = t.faces.get(f)?;
                if loops.len() > max_loops {
                    return None;
                }
                loops.iter().try_fold(max_uses, |left, wire| match wire {
                    TopoLoop::Edges(edges) => left.checked_sub(edges.len()),
                    TopoLoop::Vertex(_) => Some(left),
                })?;
            }
        }
        self.face_loops(f)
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

/// `items` by id, an error when an id is listed twice.
fn unique<'a, T>(items: impl Iterator<Item = (u64, &'a T)>, what: &str) -> Result<HashMap<u64, &'a T>, TopologyError> {
    let mut out = HashMap::new();
    for (id, item) in items {
        if out.insert(id, item).is_some() {
            return Err(bad(&format!("{what} {id} is listed twice")));
        }
    }
    Ok(out)
}

/// A record's topology as a kernel would give it, its ids the record's own indices: what the
/// loopback kernel answers, and what the walk is checked against.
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
        shell_members: r.shells.iter().map(record_shell).collect(),
        regions: BodyTopology::Record(r).regions(),
    }
}

/// Record shell `s` in the record's own indices.
fn record_shell(s: &brep::Shell) -> TopoShell {
    match s {
        brep::Shell::Faces { faces, wires } => TopoShell::Faces { faces: faces.iter().map(|f| (f.face, f.forward)).collect(), wires: wires.clone() },
        brep::Shell::Wire { edges } => TopoShell::Wire { edges: edges.clone() },
        brep::Shell::Vertex { vertex } => TopoShell::Vertex { vertex: *vertex },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A solid (outer shell of face 0) with a closed void (shell of faces 1 and 2) and a second
    /// solid inside that void (face 3): only the void's own shell is round it.
    #[test]
    fn a_void_has_the_faces_of_its_outer_shell() {
        let shell = |faces: &[u32]| TopoShell::Faces { faces: faces.iter().map(|&f| (f, true)).collect(), wires: Vec::new() };
        let region = |shells: &[u32], void| TopoRegion { shells: shells.to_vec(), void };
        let t = Topology {
            shell_members: vec![shell(&[0]), shell(&[1, 2]), shell(&[3])],
            regions: vec![region(&[0], false), region(&[0, 1], false), region(&[1, 2], true), region(&[2], false)],
            ..Topology::default()
        };
        assert_eq!(BodyTopology::Held(&t).void_faces(), vec![vec![1, 2]]);
        assert_eq!(BodyTopology::Held(&t).material_region_faces(), vec![vec![0, 1, 2], vec![3]]);
    }

    #[test]
    fn a_region_without_faces_keeps_its_place_among_the_material_regions() {
        let t = Topology {
            shell_members: vec![
                TopoShell::Vertex { vertex: 0 },
                TopoShell::Wire { edges: vec![0] },
                TopoShell::Faces { faces: vec![(3, false), (1, true)], wires: vec![] },
            ],
            regions: vec![TopoRegion::default(), TopoRegion { shells: vec![0, 1], void: false }, TopoRegion { shells: vec![2], void: false }],
            ..Topology::default()
        };
        assert_eq!(BodyTopology::Held(&t).material_region_faces(), vec![vec![], vec![3, 1]]);
    }

    /// One triangular face in a kernel's own ids, listed out of order: numbered as the walk first
    /// meets each (the face, its loop's edges in order, each edge's start then end).
    #[test]
    fn a_held_triangle_numbers_in_walk_order() {
        let t = HeldTopology {
            regions: vec![HeldRegion { shells: vec![HeldShell::Faces { faces: vec![(70, true)], wires: Vec::new() }], void: false }],
            faces: vec![HeldFace { id: 70, loops: vec![HeldLoop::Edges(vec![(13, true), (11, false), (12, true)])] }],
            edges: vec![HeldEdge { id: 11, vertices: [7, 6] }, HeldEdge { id: 12, vertices: [7, 5] }, HeldEdge { id: 13, vertices: [5, 6] }],
        };
        let (topology, numbering) = canonical(&t).unwrap();
        assert_eq!(
            (numbering.face_ids.as_slice(), numbering.edge_ids.as_slice(), numbering.vertex_ids.as_slice()),
            (&[70][..], &[13, 11, 12][..], &[5, 6, 7][..])
        );
        assert_eq!((numbering.face_id(0), numbering.edge_id(1), numbering.vertex_id(3)), (Some(70), Some(11), None));
        let uses = |position| vec![TopoUse { face: 0, r#loop: 0, position }];
        assert_eq!(
            topology,
            Topology {
                faces: vec![vec![TopoLoop::Edges(vec![(0, true), (1, false), (2, true)])]],
                edges: vec![
                    TopoEdge { vertices: [0, 1], uses: uses(0) },
                    TopoEdge { vertices: [2, 1], uses: uses(1) },
                    TopoEdge { vertices: [2, 0], uses: uses(2) },
                ],
                vertices: 3,
                material_regions: 0,
                shells: 1,
                face_shells: 1,
                shell_members: vec![TopoShell::Faces { faces: vec![(0, true)], wires: Vec::new() }],
                regions: vec![TopoRegion { shells: vec![0], void: false }],
            }
        );
        let held = BodyTopology::Held(&topology);
        assert_eq!((held.face_count(), held.edge_count(), held.vertex_count(), held.edge_faces(2)), (1, 3, 3, vec![0]));
        let mut twice = t.clone();
        twice.faces.push(HeldFace { id: 70, loops: Vec::new() });
        assert_eq!(canonical(&twice).err(), Some(TopologyError("a held body's topology: face 70 is listed twice".into())));
    }
}
