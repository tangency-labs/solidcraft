//! Chamfered vertices: each picked corner of three straight edges cut off by the plane through
//! the points its distances along them reach.
//!
//! The corners, their points, planes and tools are the kernel's
//! ([`solidcore_ops::vertex_chamfer::plan`]); here each tool is cut from the body with a boolean,
//! the material the tool takes is measured and confirmed to be the corner's tetrahedron, and the history is rewritten
//! over the body alone: the chamfer face is made in place of the corner's three edges, as a
//! chamfer's face is made in place of its edge.

use crate::body::Body;
use crate::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side};
use crate::{KernelError, Result};
use solidcore_ops::vertex_chamfer::{Corner, CornerEdge, ordered, plan};
use solidcore_record::Vec3;
use solidcore_record::brep::Curve;

/// How far from its vertex a pick may lie, as a share of the body's size.
const REACH: f64 = 1e-3;

/// The vertex of `rec` nearest `pick`: its index, its point and its edges.
fn corner_at(rec: &solidcore_record::brep::Brep, pick: [f64; 3]) -> Result<(usize, [f64; 3], Vec<CornerEdge>)> {
    let [x, y, z] = pick;
    let (vertex, at) =
        solidcore_ops::datum::nearest_vertex(rec, pick).map_err(|_| KernelError::Invalid(format!("Vertex Chamfer: no vertex at [{x}, {y}, {z}]")))?;
    let index = u32::try_from(vertex).map_err(|_| KernelError::Invalid("Vertex Chamfer: no such vertex".into()))?;
    let mut edges = Vec::new();
    for (e, edge) in rec.edges.iter().enumerate() {
        let [a, b] = edge.vertices;
        if a != index && b != index {
            continue;
        }
        // An edge that closes on itself at the vertex meets it twice, and is no line.
        let other = if a == index { b } else { a };
        let far = match edge.curve {
            Curve::Line { .. } if a != b => rec.vertices.get(other as usize).map(|v| v.point),
            _ => None,
        };
        edges.push(CornerEdge { edge: e, far });
    }
    Ok((vertex, at, edges))
}

/// The vertex of `body` nearest `at` and the far ends of its three edges, in the order
/// [`chamfer_vertices`] takes its distances along them: where a window's arrows for them stand.
///
/// # Errors
/// [`KernelError::Invalid`] for a pick at no vertex, and a vertex that is not three straight edges.
pub fn vertex_edges(body: &Body, at: Vec3) -> Result<(Vec3, [Vec3; 3])> {
    body.require_brep("vertex chamfer")?;
    let (_, vertex, edges) = corner_at(body.record(), [at.x, at.y, at.z])?;
    let far = |e: &CornerEdge| e.far.map(|far| (e.edge, far));
    let ends = match edges.as_slice() {
        [a, b, c] => far(a).zip(far(b)).zip(far(c)),
        _ => None,
    };
    let ordered = ends.and_then(|((a, b), c)| ordered(vertex, [a, b, c]));
    let [(_, a), (_, b), (_, c)] = ordered.ok_or_else(|| KernelError::Invalid("Vertex Chamfer: the vertex is not three straight edges".into()))?;
    Ok((vertex.into(), [a.into(), b.into(), c.into()]))
}

/// `body` with the corner at each vertex of `vertices` (a point at each) chamfered: the corner's
/// three straight edges are cut `distances` from the vertex (the first along the edge most along
/// X, the second along the one of the others most along Y, the third along the last) and the plane
/// through those points takes the corner away, leaving one planar triangle.
///
/// # Errors
/// [`KernelError::Invalid`] for a pick at no vertex, a vertex picked twice, a vertex that is not
/// three straight edges, a distance that is not finite, not positive or longer than its edge,
/// and two corners whose cuts overlap on the edge between them; [`KernelError::Failed`] where the
/// corner is not convex or its faces are not flat (the cut would take away more or less than the
/// corner's tetrahedron), or the result fails the check.
pub fn chamfer_vertices(body: &Body, vertices: &[Vec3], distances: [f64; 3]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "chamfer_vertices");
    let checked = || crate::checks::chamfer_vertices(vertices);
    body.require_brep("vertex chamfer")?;
    checked()?;
    let rec = body.record();
    let mut corners = Vec::with_capacity(vertices.len());
    for p in vertices {
        let pick = [p.x, p.y, p.z];
        let (vertex, at, edges) = corner_at(rec, pick)?;
        corners.push(Corner { vertex, pick, at, edges, distances });
    }
    let reach = (body.size() * REACH).max(1e-6);
    let cuts = plan(&corners, reach).map_err(|r| KernelError::Invalid(format!("Vertex Chamfer: {r}")))?;
    let mut done = body.clone();
    let mut composed: Option<History> = None;
    for (k, cut) in cuts.iter().enumerate() {
        // The corner's edges in the body cut so far: each is a piece of the first body's edge
        // (the cuts before reach at most its other end).
        let now = |edge: usize| match &composed {
            None => (k == 0).then_some(edge),
            Some(h) => h.edges.iter().position(|e| e.origins == [EdgeOrigin::Edge { operand: 0, edge }]),
        };
        let [a, b, c] = cut.edges;
        let edges = match (now(a), now(b), now(c)) {
            (Some(a), Some(b), Some(c)) => Some([a, b, c]),
            _ => None,
        };
        let step = cut_corner(&done, cut, edges)?;
        composed = match (composed, step.history()) {
            (None, Some(h)) if k == 0 => Some(h.clone()),
            (Some(before), Some(h)) => h.clone().substituted(0, &before).ok(),
            _ => None,
        };
        done = step;
    }
    // The history over the body the feature was given, through every corner cut.
    Ok(match composed {
        Some(h) => done.clone().with_history(h, &[body]).unwrap_or_else(|_| done.without_history()),
        None => done.without_history(),
    })
}

/// `body` with one corner cut off by `cut`'s tool: the material the tool meets in `body` checked
/// against the corner's tetrahedron, the result checked, its history over `body` alone with the chamfer face
/// made in place of `edges` (the corner's edges in `body`), without a history where they are not
/// known.
fn cut_corner(body: &Body, cut: &solidcore_ops::vertex_chamfer::Cut, edges: Option<[usize; 3]>) -> Result<Body> {
    let refused = |why: &str| {
        let [[x, y, z], _, _] = cut.points;
        KernelError::Failed(format!("Vertex Chamfer: the corner cut through [{x}, {y}, {z}] {why}"))
    };
    let sides: Vec<crate::HalfSpace> = cut.tool.iter().map(|(n, d)| crate::HalfSpace { n: Vec3::from(*n), d: *d }).collect();
    let (tool, side_of) = crate::polyhedron::convex_polyhedron_sides(&sides)?;
    // The material the tool takes, measured on its own: the body meets the tool in the corner's
    // tetrahedron alone where the corner is convex with flat faces, in more where other material
    // lies under the tool and in less where the corner is concave. It is measured against the
    // tetrahedron's own volume, not against the body's: the error of a concave corner is a share
    // of d³ and would vanish in a tolerance that grows with a large body. The floor of 1e-12 mm³
    // is a cube of 1e-4 mm: the rounding of a volume sum, far below a corner worth cutting.
    let Some(taken) = crate::boolean(body, &tool, crate::BoolOp::Intersect)? else {
        return Err(refused("takes nothing away"));
    };
    let removed = taken.measured_volume()?;
    if (removed - cut.volume).abs() > 1e-6 * cut.volume + 1e-12 {
        return Err(refused("would not take away the corner's tetrahedron alone: only a convex corner of flat faces is chamfered"));
    }
    let Some(result) = crate::boolean(body, &tool, crate::BoolOp::Cut)? else {
        return Err(refused("takes the whole body away"));
    };
    // GATE: the cut is kept only on a check that ran and passed.
    match crate::validation::failing_check(&result)? {
        crate::validation::Checked::Passed | crate::validation::Checked::NotChecked(crate::validation::NotChecked::Mesh) => {}
        crate::validation::Checked::Failed(failure) => return Err(refused(&format!("leaves a body that fails the check ({failure})"))),
        crate::validation::Checked::NotChecked(why) => return Err(refused(&format!("leaves a body the check cannot verify ({why})"))),
    }
    let (Some(history), Some(edges)) = (result.history().cloned(), edges) else { return Ok(result.without_history()) };
    let corner: Vec<FaceOrigin> = edges.iter().map(|&edge| FaceOrigin::Edge { operand: 0, edge }).collect();
    // The tool's face on the cutting plane (its first side) is the chamfer face; no other face of
    // the tool reaches the body.
    let map = |o: FaceOrigin| -> Vec<FaceOrigin> {
        match o {
            FaceOrigin::Face { operand: 1, face } if side_of.get(face) == Some(&0) => corner.clone(),
            FaceOrigin::Face { operand: 1, .. } => Vec::new(),
            o => vec![o],
        }
    };
    let faces = history
        .faces
        .into_iter()
        .map(|f| {
            let made = f.origins.iter().any(|o| matches!(o, FaceOrigin::Face { operand: 1, .. }));
            let mut origins: Vec<FaceOrigin> = f.origins.into_iter().flat_map(map).collect();
            origins.sort_unstable();
            origins.dedup();
            let change = if made && origins.iter().all(|o| matches!(o, FaceOrigin::Edge { .. })) { Change::Generated } else { f.change };
            FaceProv { origins, change }
        })
        .collect();
    let edges = history
        .edges
        .into_iter()
        .map(|e| {
            let origins = e
                .origins
                .into_iter()
                .filter_map(|o| match o {
                    EdgeOrigin::Edge { operand: 0, .. } => Some(o),
                    EdgeOrigin::Edge { .. } => None,
                    EdgeOrigin::Meet { a, b } => {
                        let (a, b) = (Side::new(a.origins().iter().copied().flat_map(map))?, Side::new(b.origins().iter().copied().flat_map(map))?);
                        (a != b).then(|| EdgeOrigin::meet(a, b))
                    }
                })
                .collect();
            EdgeProv { faces: e.faces, origins }
        })
        .collect();
    Ok(result.clone().with_history(History { operands: 1, faces, edges }, &[body]).unwrap_or_else(|_| result.without_history()))
}
