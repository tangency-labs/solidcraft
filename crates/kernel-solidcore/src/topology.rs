//! A held body's topology numbered into the record's canonical order, with no record
//! (`docs/design/kernel-layer.md` §4, "Stage 2").
//!
//! A kernel gives its body's topology in its own ids ([`HeldTopology`]). [`canonical`] walks it
//! the way the record's canonical order is defined (`docs/native-brep.md`, "Canonical order")
//! and numbers faces, edges and vertices as they are first met. The walk is the one that orders
//! an exported record, so the numbers are the ones that record would have: a name built on them
//! is the name the record would give, whichever kernel holds the body and however it orders its
//! lists.

use solidcore_record::brep::history::{EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side};
use std::collections::HashMap;

use solidcraft_kernel_api::HeldHistory;

use crate::{KernelError, Result};

/// The walk into canonical order and the topology it gives: kernel-api's, under the paths the
/// adapter always used.
pub use solidcraft_kernel_api::topology::{
    BodyTopology, Numbering, TopoEdge, TopoLoop, TopoUse, Topology, TopologyError, Uses, canonical, of_record, record_topology,
};

fn bad(what: &str) -> KernelError {
    KernelError::Invalid(format!("a held body's topology: {what}"))
}

/// A held body's history ([`HeldHistory`]) in canonical indices: each face and edge of the body
/// put at its index in `result` (the walk of the body's topology, [`canonical`]), each origin
/// renumbered through its operand's walk (`None`: a solidcore operand, whose ids are its record
/// indices already), and each edge's faces read from the body's topology. An error names what
/// does not hold: an operand count that is not the history's, a face or edge listed twice, one
/// the topology does not have or one it has that the history leaves out, an origin on an
/// operand past the operands or on an id its operand does not have. What it gives is checked as
/// every history is ([`crate::history::BodyHistory::check`]) by whoever keeps it.
///
/// A history that names faces only (no edge at all, of a body that has edges) gets each edge's
/// origins from the faces on each side ([`edge_origins_from_faces`]), read over the operands'
/// topologies (`operand_topologies`, canonical, as the operands' records number them; `None`
/// where it is not known).
pub fn renumber_history(
    h: &HeldHistory,
    result: &Numbering,
    topology: BodyTopology<'_>,
    operands: &[Option<&Numbering>],
    operand_topologies: &[Option<BodyTopology<'_>>],
) -> Result<History> {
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

    if h.edges.is_empty() && topology.edge_count() > 0 {
        let meets: Vec<HashMap<[usize; 2], Vec<usize>>> = operand_topologies.iter().map(|t| t.map(face_pairs).unwrap_or_default()).collect();
        let together = face_pairs(topology);
        let edges = (0..topology.edge_count())
            .map(|e| EdgeProv { faces: topology.edge_faces(e), origins: edge_origins_from_faces(&faces, topology, &together, &meets, e) })
            .collect();
        return Ok(History { operands: h.operands, faces, edges });
    }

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

/// The faces of edge `e` of `topology`'s two uses, lower index first: the same face twice for a
/// seam (two uses on one face). `None` for an edge without exactly two uses: a sheet's open
/// boundary (one use) is not a seam, and neither is a wire or a non-manifold edge.
fn sides(topology: BodyTopology<'_>, e: usize) -> Option<[usize; 2]> {
    let [f, g] = topology.edge_face_pair(e)?.map(|f| f as usize);
    Some([f.min(g), f.max(g)])
}

/// Each pair of faces of `topology` that meet ([`sides`]), and the edges they meet along.
fn face_pairs(topology: BodyTopology<'_>) -> HashMap<[usize; 2], Vec<usize>> {
    let mut pairs: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
    for e in 0..topology.edge_count() {
        if let Some(pair) = sides(topology, e) {
            pairs.entry(pair).or_default().push(e);
        }
    }
    pairs
}

/// The origins of edge `e` of a body whose history names its faces only (`faces`, in canonical
/// indices), read from the faces on each side of it ([`sides`]), as solidcore's own operations
/// give them: where the two faces each come from one face of the same operand, and those two met
/// along exactly one edge there (`meets`: each operand's [`face_pairs`]; a seam of one face is
/// its own pair), and `e` is the only edge between its two faces in the result (`together`: the
/// result's [`face_pairs`]; two faces that meet again elsewhere after the operation would both
/// carry the one edge), that edge carried on; else, where the two sides have different origins, the
/// meeting of those sides ([`EdgeOrigin::meet`]); else none (a split line between two pieces of
/// one face, a sheet's open boundary, an edge on more than two faces). A kernel whose history names faces and not edges
/// gets its edges named this way.
fn edge_origins_from_faces(
    faces: &[FaceProv],
    topology: BodyTopology<'_>,
    together: &HashMap<[usize; 2], Vec<usize>>,
    meets: &[HashMap<[usize; 2], Vec<usize>>],
    e: usize,
) -> Vec<EdgeOrigin> {
    let Some([f, g]) = sides(topology, e) else { return Vec::new() };
    let (Some(a), Some(b)) = (faces.get(f), faces.get(g)) else { return Vec::new() };
    let alone = together.get(&[f, g]).is_some_and(|edges| edges.len() == 1);
    if alone
        && let ([FaceOrigin::Face { operand, face: fa }], [FaceOrigin::Face { operand: other, face: fb }]) = (&a.origins[..], &b.origins[..])
        && operand == other
        && (fa != fb || f == g)
        && let Some([edge]) = meets.get(*operand).and_then(|m| m.get(&[*fa.min(fb), *fa.max(fb)])).map(Vec::as_slice)
    {
        return vec![EdgeOrigin::Edge { operand: *operand, edge: *edge }];
    }
    match (Side::new(a.origins.iter().copied()), Side::new(b.origins.iter().copied())) {
        (Some(a), Some(b)) if a != b => vec![EdgeOrigin::meet(a, b)],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use solidcore_record::Vec3;
    use solidcore_record::brep::Brep;
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel_api::body_values::{UseCurveInfo, UseCurveKind};
    use solidcraft_kernel_api::{HeldEdge, HeldFace, HeldLoop, HeldRegion, HeldShell, HeldTopology};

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

    /// A history that names faces only gets its edges from the faces on each side: for a drilled
    /// box, exactly the edge origins solidcore's own cut gives (the box's edges carried on, the
    /// hole's rims where the cylinder meets the box's faces, the cylinder's seam carried on).
    #[test]
    fn a_history_of_faces_only_gets_its_edges_from_the_faces_either_side() {
        let boxed = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let tool = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let drilled = crate::boolean(&boxed, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let told = drilled.history().expect("a cut's history").clone();
        let given =
            HeldHistory { operands: 2, faces: told.faces.iter().enumerate().map(|(f, prov)| (f as u64, prov.clone())).collect(), edges: Vec::new() };
        let (_, result) = canonical(&of_record(drilled.record())).unwrap();
        let derived = renumber_history(&given, &result, drilled.topology(), &[None, None], &[Some(boxed.topology()), Some(tool.topology())]).unwrap();
        assert_eq!(derived.faces, told.faces);
        assert_eq!(derived.edges, told.edges);
        // With the operands' topologies unknown, no edge is carried on: each is where its sides meet.
        let blind = renumber_history(&given, &result, drilled.topology(), &[None, None], &[None, None]).unwrap();
        assert!(blind.edges.iter().flat_map(|e| &e.origins).all(|o| matches!(o, EdgeOrigin::Meet { .. })));
        // A history that names some edges and leaves others out is still refused.
        let partial = HeldHistory { edges: vec![(0, Vec::new())], ..given };
        assert!(renumber_history(&partial, &result, drilled.topology(), &[None, None], &[None, None]).is_err());
    }

    /// Two result edges between the same two faces do not both carry the one edge their origin
    /// faces met along: a D-shaped slab's flat and curved walls meet twice, so with those walls
    /// coming from two faces of a box that meet along one edge, both their edges are meetings.
    #[test]
    fn two_edges_between_one_pair_of_faces_are_meetings_not_one_edge_twice() {
        use solidcore_record::brep::history::Change;
        use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
        let boxed = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let d = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: 0.0, sweep: std::f64::consts::PI },
                Seg2::Line { a: Vec2::new(-5.0, 0.0), b: Vec2::new(5.0, 0.0) },
            ],
        };
        let slab = crate::extrude(&Plane::XY, &[Region2 { outer: d, holes: vec![] }], 0.0, 10.0).unwrap().pop().unwrap();
        let st = slab.topology();
        // The slab's flat and curved walls: the one pair of its faces that meet twice.
        let twice_met: Vec<([usize; 2], Vec<usize>)> = face_pairs(st).into_iter().filter(|(_, edges)| edges.len() == 2).collect();
        let [([flat, curved], twice)] = &twice_met[..] else { panic!("one pair of faces meeting twice: {twice_met:?}") };
        let (flat, curved, twice) = (*flat, *curved, twice.clone());
        // Two box faces that meet along one edge, and the rest for the slab's other faces.
        let bt = boxed.topology();
        let [x, y] = bt.edge_faces(0)[..] else { panic!("a box edge between two faces") };
        let mut others = (0..bt.face_count()).filter(|f| *f != x && *f != y);
        let given = HeldHistory {
            operands: 1,
            faces: (0..st.face_count())
                .map(|f| {
                    let from = if f == flat {
                        x
                    } else if f == curved {
                        y
                    } else {
                        others.next().unwrap()
                    };
                    (f as u64, FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face: from }], change: Change::Modified })
                })
                .collect(),
            edges: Vec::new(),
        };
        let (_, result) = canonical(&of_record(slab.record())).unwrap();
        let derived = renumber_history(&given, &result, st, &[None], &[Some(bt)]).unwrap();
        for e in twice {
            assert!(matches!(derived.edges[e].origins[..], [EdgeOrigin::Meet { .. }]), "edge {e}: {:?}", derived.edges[e].origins);
        }
    }

    /// A sheet's open boundary is not a seam: in a cylindrical sheet's face-only history its seam
    /// (two uses on the one face) carries the seam it came from, and its two rims (one use each)
    /// carry nothing, rather than three edges read as seams of one face.
    #[test]
    fn a_sheets_open_rims_are_not_seams_and_its_seam_keeps_its_origin() {
        use solidcore_record::brep::history::Change;
        use solidcore_record::{Plane, Seg2, Vec2};
        let circle = vec![Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: 0.0, sweep: std::f64::consts::TAU }];
        let sheet = crate::surfaces::extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        let st = sheet.topology();
        let given = HeldHistory {
            operands: 1,
            faces: (0..st.face_count())
                .map(|f| (f as u64, FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face: f }], change: Change::Modified }))
                .collect(),
            edges: Vec::new(),
        };
        let (_, result) = canonical(&of_record(sheet.record())).unwrap();
        let derived = renumber_history(&given, &result, st, &[None], &[Some(st)]).unwrap();
        let (mut seams, mut rims) = (0, 0);
        for (e, edge) in derived.edges[..st.edge_count()].iter().enumerate() {
            match st.edge_face_pair(e) {
                Some([f, g]) if f == g => {
                    seams += 1;
                    assert_eq!(edge.origins, vec![EdgeOrigin::Edge { operand: 0, edge: e }], "seam {e}");
                }
                None => {
                    rims += 1;
                    assert!(edge.origins.is_empty(), "rim {e}: {:?}", edge.origins);
                }
                Some(_) => {}
            }
        }
        assert!(seams >= 1 && rims >= 2, "{seams} seams, {rims} rims");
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
        fn use_curve_info(&self, face: u64, loop_index: usize, use_index: usize) -> Option<UseCurveInfo> {
            let face = usize::try_from(face.checked_sub(17)? / 1_000_003).ok()?;
            self.0.use_curve_info(face, loop_index, use_index)
        }
        fn use_curve_uv(&self, face: u64, loop_index: usize, use_index: usize, parameter: f64) -> Option<[f64; 2]> {
            let face = usize::try_from(face.checked_sub(17)? / 1_000_003).ok()?;
            self.0.use_curve_uv(face, loop_index, use_index, parameter)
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
                assert_eq!(crate::face_surface_kind_of_found(&held, f, want), crate::face_surface_kind(&body, f), "{what}: face {f}");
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
            // Its edges within reach of a point on one of them: that edge, measured on the curves
            // its kernel gives. A seam is an edge only solidcore's own search measures.
            for e in (0..body.edge_count()).filter(|&e| crate::curvature_comb::edge_distance(&body, e, probe).unwrap().is_some()) {
                let Some(on) = crate::curvature_comb::edge_middle(&body, e).unwrap() else { continue };
                let found = held.edges_within(on, 1e-6).unwrap();
                assert!(found.iter().any(|&(f, off)| f == e && off <= 1e-6), "{what}: edge {e}: {found:?}");
                assert!(found.iter().all(|&(f, _)| body.edges_within(on, 1e-6).unwrap().iter().any(|&(g, _)| g == f)), "{what}: edge {e}: {found:?}");
            }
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

    #[test]
    fn one_use_keeps_its_edge_parameter_and_weights_without_exporting_a_held_body() {
        use solidcore_record::brep::{Curve2, Loop};

        let body = crate::box_solid(Vec3::new(0., 0., 0.), Vec3::new(1., 1., 1.)).unwrap();
        let mut record = body.record().clone();
        let Loop::Edges { edges } = &mut record.faces[0].loops[0] else { panic!("box edge loop") };
        edges[1].forward = false;
        let edge = edges[1].edge as usize;
        edges[1].pcurve = Curve2::RationalSpline { knots: vec![2., 2., 6., 6.], homogeneous: vec![[0., 0., 1.], [12., 6., 3.]] }.into();
        record.edges[edge].interval = [2., 6.];
        let missing = crate::Body::held(std::sync::Arc::new(Scrambled(record.clone())));
        let native = crate::Body::bare(record, None);
        let held = crate::Body::held(std::sync::Arc::new(Surfaced(native.clone())));
        let kind = UseCurveKind::Spline { knots: 4, controls: 2, rational: true };
        for b in [&native, &held] {
            assert_eq!(b.use_curve_info(0, 0, 1), Some(UseCurveInfo { kind, edge_interval: [2., 6.], interval: Some([2., 6.]) }));
            // At t = 3 the homogeneous point is (3, 1.5, 1.5), even on a reversed use.
            assert_eq!(b.use_curve_uv(0, 0, 1, 3.), Some([2., 1.]));
            assert_eq!(b.use_curve_uv(0, 0, 1, f64::NAN), None);
            assert_eq!(b.use_curve_info(usize::MAX, 0, 1), None);
            assert_eq!(b.use_curve_info(0, usize::MAX, 1), None);
            assert_eq!(b.use_curve_uv(0, 0, usize::MAX, 3.), None);
        }
        assert_eq!(missing.use_curve_info(0, 0, 1), None);
        assert_eq!(missing.use_curve_uv(0, 0, 1, 3.), None);
        assert_eq!(missing.held_record_reads(), Some((false, 0)));
        assert_eq!(held.held_record_reads(), Some((false, 0)));
    }

    #[test]
    fn one_use_rejects_a_collapsed_trim_before_evaluation() {
        use solidcore_record::brep::{Curve2, Loop};

        let mut record = crate::box_solid(Vec3::new(0., 0., 0.), Vec3::new(1., 1., 1.)).unwrap().record().clone();
        let Loop::Edges { edges } = &mut record.faces[0].loops[0] else { panic!("box edge loop") };
        edges[0].pcurve = Curve2::Spline { knots: vec![0., 0., 1., 1.], points: vec![[0., 0.]; 2] }.into();
        let native = crate::Body::bare(record, None);
        assert!(native.use_curve_info(0, 0, 0).is_none());
        assert!(native.use_curve_uv(0, 0, 0, 0.5).is_none());
    }

    #[test]
    fn bounded_face_loops_preserve_order_and_count_uses_across_holes() {
        let body = bodies().into_iter().find(|(name, _)| *name == "drilled box").unwrap().1;
        let held = crate::Body::held(std::sync::Arc::new(Scrambled(body.record().clone())));
        let face = (0..body.face_count()).find(|&f| body.topology().face_loops(f).unwrap().len() == 2).unwrap();
        let expected = body.topology().face_loops(face).unwrap();
        let uses = body.topology().face_edge_loops(face).unwrap().iter().map(Vec::len).sum::<usize>();
        for b in [&body, &held] {
            let t = b.topology();
            assert_eq!(t.region_count(), 2);
            assert_eq!(t.face_loops_bounded(face, 2, uses).as_ref(), Some(&expected));
            assert_eq!(t.face_loops_bounded(face, 1, uses), None);
            assert_eq!(t.face_loops_bounded(face, 2, uses - 1), None);
            assert_eq!(t.face_loops_bounded(usize::MAX, 2, uses), None);
        }
        assert_eq!(held.held_record_reads(), Some((false, 0)));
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

    /// A point on a full circle is on it wherever the circle's edge starts: every half degree
    /// round both rims of a cylinder, and 1 out from each it is 1 away. Points up to 5.6 degrees
    /// (half a sample step) before the edge's start read as up to a chord away from it.
    #[test]
    fn a_point_just_before_a_closed_edges_start_is_on_it() {
        let radius = 10.0;
        let body = crate::cylinder(Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, 0.0, 1.0), radius, 5.0).unwrap();
        let rims: Vec<usize> = (0..body.topology().edge_count())
            .filter(|&e| {
                body.edge_curve(e)
                    .is_some_and(|c| c.point(c.interval()[0]).zip(c.point(c.interval()[1])).is_some_and(|(a, b)| (a - b).length() < 1e-9))
            })
            .collect();
        assert_eq!(rims.len(), 2);
        for e in rims {
            let curve = body.edge_curve(e).unwrap();
            let z = curve.point(curve.interval()[0]).unwrap().z;
            for half in 0..720 {
                let (s, c) = (f64::from(half) * 0.5).to_radians().det_sin_cos();
                for out in [0.0, 1.0] {
                    let p = Vec3::new(1.0 + (radius + out) * c, 2.0 + (radius + out) * s, z);
                    let d = crate::curvature_comb::edge_distance(&body, e, p).unwrap().unwrap();
                    assert!((d - out).abs() < 1e-6, "edge {e} at {} degrees, {out} out: {d}", f64::from(half) * 0.5);
                }
            }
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

    /// No check of a body answers from the empty record that stands in for one that cannot be
    /// made: nothing narrow, loose or crossing is on that, and it is not valid either.
    #[test]
    fn a_check_of_a_body_whose_record_cannot_be_made_is_refused_with_why() {
        use crate::validity::{crosses_between, crossing, loose_edges, narrow_faces, validity};
        let boxed = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        fn refused<T: std::fmt::Debug>(r: std::result::Result<T, String>) {
            assert!(r.as_ref().is_err_and(|e| e.contains("no record here")), "{r:?}");
        }
        // Each on a body whose record was never made: the check's own read makes it, and fails.
        let held = || crate::Body::held(std::sync::Arc::new(Unexported(boxed.record().clone())));
        refused(validity(&held()).record);
        refused(crossing(&held()));
        refused(narrow_faces(&held(), 0.05));
        refused(loose_edges(&held(), 0.01));
        let ends = [0.0, 30.0].map(|z| solidcore_record::Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y });
        refused(crosses_between(&held(), &ends, 3));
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
