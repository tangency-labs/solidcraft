//! A body's topology in indices: faces, edges and vertices numbered by their position in scx's
//! live id order ([`crate::scx::Ids`]), the numbers every name, pick and history is built on.

use solidcraft_kernel_api::HeldHistory;
use solidcraft_kernel_api::history::{EdgeOrigin, EdgeProv, FaceProv, History};

use crate::{KernelError, Result};

/// A body's topology in scx's id order: each face's loops, each edge's vertices and the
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
    /// Per bounded region that is empty space, the faces of the shell round it.
    pub voids: Vec<Vec<u32>>,
}

/// A face's loop in scx's id order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopoLoop {
    /// Edges in order round the loop, each with whether the loop runs along it.
    Edges(Vec<(u32, bool)>),
    /// One vertex.
    Vertex(u32),
}

/// An edge in scx's id order.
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

fn bad(what: &str) -> KernelError {
    KernelError::Invalid(format!("a held body's topology: {what}"))
}

/// The topology of scx body `b`, numbered by `ids`: each face's loops, each edge's vertices and
/// its uses (face by face, loop by loop, in loop order), and the counts of vertices, lumps and
/// shells.
pub fn of_scx(b: &scx_brep::Brep, ids: &crate::scx::Ids) -> Topology {
    let at = |i: Option<usize>| u32::try_from(i.unwrap_or(usize::MAX)).unwrap_or(u32::MAX);
    let mut edges: Vec<TopoEdge> = crate::scx::edges_of(b)
        .map(|e| TopoEdge { vertices: [at(ids.vertex_index(e.start().id())), at(ids.vertex_index(e.end().id()))], uses: Vec::new() })
        .collect();
    let mut faces = Vec::with_capacity(b.faces().len());
    for (fi, face) in b.faces().enumerate() {
        let mut loops = Vec::new();
        for (li, lp) in face.loops().enumerate() {
            let mut run = Vec::with_capacity(lp.len());
            // The vertex of a use with no edge index: the pole a collapsed edge closes the loop at.
            let mut pole = None;
            for u in lp.uses() {
                let rec = u.record();
                let Some(e) = ids.edge_index(rec.edge) else {
                    pole = pole.or(Some(at(ids.vertex_index(u.edge().start().id()))));
                    continue;
                };
                let position = run.len();
                run.push((at(Some(e)), matches!(rec.sense, scx_num::frame::Sense::Forward)));
                if let Some(edge) = edges.get_mut(e) {
                    edge.uses.push(TopoUse { face: at(Some(fi)), r#loop: at(Some(li)), position: at(Some(position)) });
                }
            }
            loops.push(match pole {
                Some(v) if run.is_empty() => TopoLoop::Vertex(v),
                _ => TopoLoop::Edges(run),
            });
        }
        faces.push(loops);
    }
    let shells: Vec<_> = b.shells().collect();
    Topology {
        faces,
        edges,
        vertices: b.vertices().len(),
        material_regions: b.lumps().count(),
        shells: shells.len(),
        // A void shell whose every face has material behind it is the far side of a solid's
        // shell (the outside region's, or a cavity's): only the material side counts. An open
        // sheet has one shell on both sides. A closed sheet (no material on either side) has a
        // void shell on each side of its one set of faces and counts once, by its inner side, as
        // main's record holds it (#31037): the side not in the outside region or, inside another
        // closed sheet, the later of the two.
        face_shells: shells
            .iter()
            .filter(|s| {
                s.faces().next().is_some()
                    && (s.region().is_solid()
                        || s.faces().any(|(f, side)| {
                            let far = f.shell(side.other());
                            let inner = || !s.region().is_outside() && (far.region().is_outside() || far.id() < s.id());
                            !far.region().is_solid() && (far.id() == s.id() || inner())
                        }))
            })
            .count(),
        voids: void_faces_of(b, ids),
    }
}

/// The faces round each bounded void region of `b`, in region order: those of its outer shell, not
/// of a piece inside the void. The regions are walked from the outside in, across faces: every way
/// in from outside crosses a region's outer shell, so the shell a region is first reached by is it.
fn void_faces_of(b: &scx_brep::Brep, ids: &crate::scx::Ids) -> Vec<Vec<u32>> {
    if !b.regions().any(|r| !r.is_outside() && !r.is_solid()) {
        return Vec::new();
    }
    let mut entered: std::collections::BTreeMap<scx_brep::RegionId, Option<scx_brep::ShellId>> = std::collections::BTreeMap::new();
    let mut next: Vec<_> = b.regions().filter(|r| r.is_outside()).collect();
    entered.extend(next.iter().map(|r| (r.id(), None)));
    while let Some(region) = next.pop() {
        for (face, side) in region.shells().flat_map(scx_brep::Shell::faces) {
            let far = face.shell(side.other());
            if let std::collections::btree_map::Entry::Vacant(slot) = entered.entry(far.region().id()) {
                slot.insert(Some(far.id()));
                next.push(far.region());
            }
        }
    }
    b.regions()
        .filter(|r| !r.is_outside() && !r.is_solid())
        .filter_map(|r| {
            let outer = entered.get(&r.id()).copied().flatten()?;
            let shell = r.shells().find(|s| s.id() == outer)?;
            Some(shell.faces().filter_map(|(f, _)| ids.face_index(f.id()).and_then(|i| u32::try_from(i).ok())).collect())
        })
        .collect()
}

/// A body's topology in indices ([`Topology`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyTopology<'a> {
    Held(&'a Topology),
}

/// One edge's uses ([`BodyTopology::edge_uses`]), face by face.
#[derive(Clone, Debug)]
pub enum Uses<'a> {
    Held(std::slice::Iter<'a, TopoUse>),
}

impl Iterator for Uses<'_> {
    type Item = TopoUse;

    fn next(&mut self) -> Option<TopoUse> {
        match self {
            Uses::Held(it) => it.next().copied(),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Uses::Held(it) => it.size_hint(),
        }
    }
}

impl ExactSizeIterator for Uses<'_> {}

impl<'a> BodyTopology<'a> {
    /// How many faces.
    pub fn face_count(self) -> usize {
        match self {
            BodyTopology::Held(t) => t.faces.len(),
        }
    }

    /// How many edges.
    pub fn edge_count(self) -> usize {
        match self {
            BodyTopology::Held(t) => t.edges.len(),
        }
    }

    /// How many vertices.
    pub fn vertex_count(self) -> usize {
        match self {
            BodyTopology::Held(t) => t.vertices,
        }
    }

    /// How many bounded material regions (lumps): regions past the infinite one that are not
    /// voids.
    pub fn material_region_count(self) -> usize {
        match self {
            BodyTopology::Held(t) => t.material_regions,
        }
    }

    /// How many shells, of every kind.
    pub fn shell_count(self) -> usize {
        match self {
            BodyTopology::Held(t) => t.shells,
        }
    }

    /// How many shells of faces (not a wire or a lone vertex).
    pub fn face_shell_count(self) -> usize {
        match self {
            BodyTopology::Held(t) => t.face_shells,
        }
    }

    /// The faces round each closed void of the body: those of the outer shell of each bounded
    /// region that is empty space.
    pub fn void_faces(self) -> Vec<Vec<u32>> {
        match self {
            BodyTopology::Held(t) => t.voids.clone(),
        }
    }

    /// How many places round the faces' loops there are, over every face: each edge of an edge
    /// loop, and one for a loop of one vertex.
    pub fn loop_places(self) -> usize {
        match self {
            BodyTopology::Held(t) => t.faces.iter().flatten().map(|l| if let TopoLoop::Edges(edges) = l { edges.len() } else { 1 }).sum(),
        }
    }

    /// Edge `e`'s uses: face, loop and position of each, the primary use first. `None` past the
    /// edges.
    pub fn edge_uses(self, e: usize) -> Option<Uses<'a>> {
        match self {
            BodyTopology::Held(t) => t.edges.get(e).map(|e| Uses::Held(e.uses.iter())),
        }
    }

    /// Edge `e`'s start and end vertices.
    pub fn edge_vertices(self, e: usize) -> Option<[u32; 2]> {
        match self {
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

/// A held body's history ([`HeldHistory`], each face and edge by its index) as a [`History`]:
/// each face and edge put at its index, each edge's faces read from the body's topology. An error
/// names what does not hold: an operand count that is not the history's, a face or edge listed
/// twice, one the topology does not have or one it has that the history leaves out. What it
/// gives is checked as every history is ([`crate::history::BodyHistory::check`]) by whoever
/// keeps it.
pub fn history_of_held(h: &HeldHistory, topology: BodyTopology<'_>) -> Result<History> {
    let slot_of = |id: u64, what: &str| usize::try_from(id).map_err(|_| bad(&format!("{what} {id} past an index")));
    let mut faces: Vec<Option<FaceProv>> = vec![None; topology.face_count()];
    for (id, prov) in &h.faces {
        let slot =
            faces.get_mut(slot_of(*id, "face")?).ok_or_else(|| bad(&format!("the history names face {id}, which the topology does not have")))?;
        if slot.is_some() {
            return Err(bad(&format!("the history lists face {id} twice")));
        }
        *slot = Some(prov.clone());
    }
    let faces = faces.into_iter().collect::<Option<Vec<_>>>().ok_or_else(|| bad("the history leaves a face out"))?;

    let mut edges: Vec<Option<Vec<EdgeOrigin>>> = vec![None; topology.edge_count()];
    for (id, origins) in &h.edges {
        let slot =
            edges.get_mut(slot_of(*id, "edge")?).ok_or_else(|| bad(&format!("the history names edge {id}, which the topology does not have")))?;
        if slot.is_some() {
            return Err(bad(&format!("the history lists edge {id} twice")));
        }
        *slot = Some(origins.clone());
    }
    let edges = edges
        .into_iter()
        .enumerate()
        .map(|(e, origins)| origins.map(|origins| EdgeProv { faces: topology.edge_faces(e), origins }))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| bad("the history leaves an edge out"))?;
    Ok(History { operands: h.operands, faces, edges })
}

#[cfg(test)]
mod tests {
    use solidcraft_values::Vec3;

    /// A 40 mm cube with a closed 20 mm void, and a 5 mm ball loose inside the void: the void's
    /// faces are the six round it, not the cube's outside or the ball's. A solid cube has none.
    #[test]
    fn a_void_has_the_faces_of_its_outer_shell() {
        let cube = |half: f64| crate::box_solid(Vec3::new(-half, -half, -half), Vec3::new(half, half, half)).unwrap();
        assert!(cube(20.0).topology().void_faces().is_empty());
        let hollow = crate::boolean(&cube(20.0), &cube(10.0), crate::BoolOp::Cut).unwrap().unwrap();
        let ball = crate::sphere(Vec3::ZERO, 5.0).unwrap();
        for body in [hollow.clone(), crate::boolean(&hollow, &ball, crate::BoolOp::Union).unwrap().unwrap()] {
            let voids = body.topology().void_faces();
            assert_eq!(voids.iter().map(Vec::len).collect::<Vec<_>>(), vec![6]);
            // Each wall of the void is 20 mm square; the cube's faces are 40 mm square.
            for &f in &voids[0] {
                let area = body.face_area(usize::try_from(f).unwrap()).unwrap().unwrap();
                assert!((area - 400.0).abs() < 1e-6, "face {f}: {area}");
            }
        }
    }
}
