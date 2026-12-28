//! Display-only smooth joins: which edges the shaded view leaves out because they lie inside one
//! smooth surface (the two faces meet with one tangent plane and one curvature across the edge,
//! G2), and which it must keep because they are a crease or an authored split. A join that is
//! only tangent (G1: a fillet's boundary, a plane tangent to a cylinder) is a feature line and is
//! drawn.
//!
//! One rule for every surface: scx proves the order of contact across the edge
//! (`scx_bodyq::continuity`). The edge is smooth when G2 is proved with the normals within
//! [`ANGLE`] and the curvatures within [`BEND`]; it is a crease where G1 is refuted (a crease far
//! too small to see is both). Smoothness is display-only: the edge keeps its identity, stays
//! pickable and stays in the wireframe, and its faces stay apart (pieces of one surface are
//! [`crate::topo::seam_flags`]'s business). Unknown geometry (nothing proved either way) keeps
//! its existing presentation.
//!
//! A drawing view's tangent edges are wider ([`tangent_joins`]): every join whose faces meet
//! with one tangent plane (G1) at every station, a fillet's boundary included, and never an
//! authored split.
use scx_bodyq::{JoinTolerances, Leaving};
use scx_brep::{Brep, EdgeId};
use solidcraft_geom::Mesh;
use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath as _;
use solidcraft_values::Vec3;

use crate::body::Body;

const MAX_FACES: usize = 50_000;
const MAX_EDGES: usize = 200_000;
/// scx work one body may spend on its joins (scx's budget units).
const WORK: u64 = 1 << 30;
/// Largest angle between the faces' normals, in radians, that still counts as tangent: half a
/// degree. Shading is the visible trace of a join: across a crease of angle θ the lit intensity
/// jumps by at most about θ of its range, and half a degree (0.0087) is under 1%, below the
/// 1–2% step the eye tells apart on a smooth gradient. So a join this close to tangent shows no
/// line in the shading. Exact tangency (fillets, analytic seams) reads 1e-12 or so, far inside
/// it; real creases a model means are degrees. Tangency alone does not hide an edge ([`BEND`]).
/// It is SolidCraft's one angle for smooth: a blend finds nothing to round below it too.
pub(crate) const ANGLE: f64 = 0.5 * std::f64::consts::PI / 180.0;
/// Largest jump of the two faces' normal curvatures across an edge, times the edge's length,
/// that still counts as one smooth surface (G2): [`ANGLE`], the same visibility criterion as
/// for the normals. Continued past the edge, two faces whose curvatures differ by Δκ turn their
/// normals apart by Δκ per mm; the bound keeps that under [`ANGLE`] over the edge's own length
/// (Δκ L), so the join leaves no visible kink in reflections either. A join that is only
/// tangent (G1) is a feature line and stays drawn: a fillet meets its plane with a jump from 0
/// to 1 / radius.
const BEND: f64 = ANGLE;
/// The least angle between the faces' normals, in radians, that is measured as a crease: far
/// above the evaluation's rounding (a tangent join's certified bracket reads 1e-12 or so) and far
/// below any crease a model means.
const CREASE: f64 = 1e-9;

/// What scx proves of one edge. The two verdicts are separate: a join can be too close to
/// tangent to show in the shading (`smooth`) and still be a measured crease (`crease`) — a
/// real edge between two surfaces, kept pickable and apart even where a coarse fit takes its
/// faces for one surface ([`crate::topo::seam_flags`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Join {
    /// G2 proved within [`ANGLE`] and [`BEND`].
    smooth: bool,
    /// G1 refuted: the normals differ by more than [`ANGLE`] somewhere, certified.
    crease: bool,
    /// G1 proved within [`ANGLE`], whatever the curvatures.
    tangent: bool,
}

/// Per edge: smooth (G2, the shaded view leaves it out), sharp (a crease or an authored split,
/// kept) and tangent (G1, not on an authored split: a drawing view's tangent edge).
#[derive(Default)]
struct Flags {
    smooth: Vec<bool>,
    sharp: Vec<bool>,
    tangent: Vec<bool>,
}

pub(crate) fn flags(body: &Body, mesh: &Mesh) -> (Vec<bool>, Vec<bool>) {
    let Flags { smooth, sharp, .. } = classify(body, mesh);
    (smooth, sharp)
}

/// Per edge of `mesh` (the body's edges, in its id order): whether its faces meet with one
/// tangent plane all along it (G1 within [`ANGLE`]), as a fillet's boundary or a plane tangent
/// to a cylinder does, and it is not an authored split. These are the tangent edges a drawing
/// view leaves out or draws as its setting says (#24560); the shaded view leaves out only the
/// smooth (G2) ones among them. Empty where the body's geometry can't be measured.
pub(crate) fn tangent_joins(body: &Body, mesh: &Mesh) -> Vec<bool> {
    classify(body, mesh).tangent
}

/// How the faces either side of edge `e` meet, as scx proves it (`scx_bodyq::join`, PF2663):
/// refutation first, so a crease reads its stations and stops, and only G0 to G2 are proved.
/// Its flags are `scx_bodyq::continuity`'s (the same on all 321 edges of the PF2663 corpus) at
/// a fraction of the cost: no rate past G2 is read. The curvature tolerance is over the edge's
/// exact length (`scx_mass::edge_length`), never a mesh's polyline, so that every mesh of the
/// body reads the same verdict (behaviour decision 24); an edge that can't be measured is
/// given no verdict.
fn join(brep: &Brep, e: EdgeId, budget: &mut scx_num::budget::Budget, stop: &scx_num::budget::Stop) -> Join {
    let Some(edge) = brep.edge(e) else { return Join::default() };
    let Some(length) = scx_mass::RelAccuracy::new(1e-9)
        .ok()
        .and_then(|acc| scx_mass::edge_length(edge, acc, budget, stop).ok())
        .map(|l| l.value)
        .filter(|l| l.is_finite() && *l > 0.)
    else {
        return Join::default();
    };
    let tol = JoinTolerances { gap: brep.resolution().zone(), angle: ANGLE, curvature: BEND / length };
    let Ok(j) = scx_bodyq::join(brep, e, &tol, budget, stop) else { return Join::default() };
    // A crease is any angle past what the evaluation can account for, however small: G1
    // refuted at [`ANGLE`], or a station's certified angle bracket wholly above [`CREASE`]
    // (a witness, as a refutation is). Below `ANGLE` it is smooth to the eye and a crease both.
    Join { smooth: j.smooth(), crease: j.crease(CREASE), tangent: j.tangent() }
}

/// Whether the faces either side of edge `e` are proved to share a tangent plane along it.
pub(crate) fn tangent_join(brep: &Brep, e: EdgeId) -> bool {
    join(brep, e, &mut crate::scx::budget(), &crate::scx::call_stop()).tangent
}

/// Whether the faces either side of edge `e` are proved to meet at a corner: a measured crease, not
/// one too slight to be told from tangent ([`ANGLE`]).
pub(crate) fn sharp_join(brep: &Brep, e: EdgeId) -> bool {
    let join = join(brep, e, &mut crate::scx::budget(), &crate::scx::call_stop());
    join.crease && !join.tangent
}

/// Every edge's [`join`], in the body's edge order: proved once for the body and kept with it,
/// so that its reference mesh, its display plan's mesh and its sampled display share one
/// proof. A run stopped part way is not kept (the next mesh proves them again); `None` then.
fn joins(held: &crate::scx::ScxBody) -> Option<std::sync::Arc<[Join]>> {
    if let Some(kept) = held.joins.get() {
        return Some(kept.clone());
    }
    let (brep, ids) = (held.brep(), held.ids());
    let stop = crate::scx::call_stop();
    let mut budget = scx_num::budget::Budget::new(WORK);
    let mut found = Vec::with_capacity(ids.edges.len());
    for &id in &ids.edges {
        if stop.is_set() {
            return None;
        }
        found.push(join(brep, id, &mut budget, &stop));
    }
    if stop.is_set() {
        return None;
    }
    Some(held.joins.get_or_init(|| found.into()).clone())
}

/// Does the mesh's edge `e` bound the faces the body's edge `e` is used by? A mesh that says
/// otherwise is not this body's, and its edge keeps its presentation.
fn same_faces(brep: &Brep, ids: &crate::scx::Ids, mesh: &Mesh, e: usize) -> bool {
    let (Some(edge), Some(listed)) = (ids.edges.get(e).and_then(|&id| brep.edge(id)), mesh.edge_faces.get(e)) else { return false };
    let mut used: Vec<u32> = edge.fins().filter_map(|f| ids.face_index(f.face)).filter_map(|i| u32::try_from(i).ok()).collect();
    let mut listed = listed.clone();
    used.sort_unstable();
    used.dedup();
    listed.sort_unstable();
    listed.dedup();
    used == listed
}

fn classify(body: &Body, mesh: &Mesh) -> Flags {
    let Ok(held) = body.scx_held() else { return Flags::default() };
    let (brep, ids) = (held.brep(), held.ids());
    if ids.faces.len() > MAX_FACES || mesh.edges.len() > MAX_EDGES {
        return Flags::default();
    }
    let Some(proved) = joins(held) else { return Flags::default() };
    let mut smooth = vec![false; mesh.edges.len()];
    let mut sharp = vec![false; mesh.edges.len()];
    let mut tangent_joins = vec![false; mesh.edges.len()];
    // Edges of one join: the measured edges between the same faces that continue each other.
    let mut joins: Vec<usize> = Vec::new();
    // The mesh's edges are the body's, in its id order.
    for (current, line) in mesh.edges.iter().enumerate().take(ids.edges.len()) {
        let flag = if crate::heal::on_split_line(line, body.split_keep()) {
            sharp.get_mut(current)
        } else if !same_faces(brep, ids, mesh, current) {
            None
        } else {
            joins.push(current);
            let Join { smooth: g2, crease, tangent } = proved.get(current).copied().unwrap_or_default();
            if let (true, Some(flag)) = (g2 && one_kind(brep, ids, current), smooth.get_mut(current)) {
                *flag = true;
            }
            if let (true, Some(flag)) = (tangent, tangent_joins.get_mut(current)) {
                *flag = true;
            }
            crease.then(|| sharp.get_mut(current)).flatten()
        };
        if let Some(flag) = flag {
            *flag = true;
        }
    }
    whole_joins(brep, ids, &joins, &mut smooth);
    Flags { smooth, sharp, tangent: tangent_joins }
}

/// Whether edge `e`'s faces are of one kind: all analytic (plane, cylinder, cone, sphere, torus)
/// or all free-form. Only such a join is hidden as smooth (pieces of one analytic surface, or of
/// one sweep or spline). A free-form face meeting an analytic one with G2 is a curvature-
/// continuous round or loft ending on the part's own faces: a feature line, drawn (the pin's
/// rule, SolidCraft a7fa6d70729 "a G2 round's boundary on a plane or a cylinder is drawn").
fn one_kind(brep: &Brep, ids: &crate::scx::Ids, e: usize) -> bool {
    use scx_surface::Surface;
    let Some(edge) = ids.edges.get(e).and_then(|&id| brep.edge(id)) else { return true };
    let kinds: Vec<Option<bool>> = edge
        .fins()
        .map(|f| {
            brep.face(f.face).map(|face| {
                matches!(face.surface(), Surface::Plane(_) | Surface::Cylinder(_) | Surface::Cone(_) | Surface::Sphere(_) | Surface::Torus(_))
            })
        })
        .collect();
    kinds.windows(2).all(|w| matches!(w, [Some(a), Some(b)] if a == b))
}

/// The most pairs of edge ends [`whole_joins`] compares.
const PAIRS: usize = 2_000_000;

/// One verdict for each join, however the B-rep splits it: the edges in `measured` between the
/// same faces that continue each other at a shared vertex (their curves' tangents there within
/// [`ANGLE`] of one line) are one join, smooth only where every one of its edges is. A seam
/// held as two edges, G2 along one and only near G2 along the other (a G2 corner patch's side
/// next to the face it ends on), is drawn whole, never to a vertex in the middle of the line.
fn whole_joins(brep: &Brep, ids: &crate::scx::Ids, measured: &[usize], smooth: &mut [bool]) {
    let mut work = PAIRS;
    // Per vertex, each measured edge ending there: its faces and its tangent leaving the vertex.
    let mut ends: std::collections::HashMap<scx_brep::VertexId, Vec<(usize, Vec<scx_brep::FaceId>, Vec3)>> = std::collections::HashMap::new();
    for &e in measured {
        let Some(&id) = ids.edges.get(e) else { continue };
        let Some(edge) = brep.edge(id) else { continue };
        let mut faces: Vec<scx_brep::FaceId> = edge.fins().map(|f| f.face).collect();
        faces.sort_unstable();
        faces.dedup();
        for vertex in [edge.start().id(), edge.end().id()] {
            if let Ok(Leaving::Direction(d)) = scx_bodyq::leaving(brep, id, vertex) {
                ends.entry(vertex).or_default().push((e, faces.clone(), Vec3::new(d.x, d.y, d.z)));
            }
        }
    }
    let mut parent: Vec<usize> = (0..smooth.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while let Some(&p) = parent.get(i) {
            if p == i {
                break;
            }
            let up = parent.get(p).copied().unwrap_or(p);
            if let Some(slot) = parent.get_mut(i) {
                *slot = up;
            }
            i = up;
        }
        i
    }
    let cos = ANGLE.det_cos();
    'vertices: for at in ends.values() {
        for (i, (a, fa, da)) in at.iter().enumerate() {
            for (b, fb, db) in at.iter().skip(i + 1) {
                let Some(left) = work.checked_sub(1) else { break 'vertices };
                work = left;
                // Leaving the vertex in opposite directions: one continues the other.
                if a != b && fa == fb && da.dot(*db) <= -cos {
                    let (ra, rb) = (root(&mut parent, *a), root(&mut parent, *b));
                    if let Some(slot) = parent.get_mut(ra) {
                        *slot = rb;
                    }
                }
            }
        }
    }
    let mut whole: std::collections::HashMap<usize, bool> = std::collections::HashMap::new();
    for &e in measured {
        let r = root(&mut parent, e);
        let own = smooth.get(e).copied().unwrap_or(false);
        whole.entry(r).and_modify(|s| *s &= own).or_insert(own);
    }
    for &e in measured {
        let r = root(&mut parent, e);
        if let (Some(slot), Some(&all)) = (smooth.get_mut(e), whole.get(&r)) {
            *slot = all;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use scx_surface::Surface;
    use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};

    fn circle(radius: f64, count: usize) -> Loop2 {
        let step = std::f64::consts::TAU / count as f64;
        let k = 4. / 3. * (step / 4.).det_tan() * radius;
        let point = |angle: f64| Vec2::new(angle.det_cos(), angle.det_sin()) * radius;
        let tangent = |angle: f64| Vec2::new(-angle.det_sin(), angle.det_cos()) * k;
        Loop2 {
            segs: (0..count)
                .map(|i| {
                    let a = i as f64 * step;
                    let b = (i + 1) as f64 * step;
                    let p0 = point(a);
                    let p3 = if i + 1 == count { point(0.) } else { point(b) };
                    Seg2::Cubic { p0, p1: p0 + tangent(a), p2: p3 - tangent(b), p3 }
                })
                .collect(),
        }
    }

    fn ring(count: usize) -> Body {
        crate::extrude(&Plane::XY, &[Region2 { outer: circle(10., count), holes: vec![circle(9., count).reversed()] }], 0., 3.).unwrap().remove(0)
    }

    /// A square sheet with a round hole a closed curve cut (its loop one closed edge) is
    /// classified without a check refusing the closed edge (a panic the guard would catch).
    #[test]
    fn a_hole_of_one_closed_edge_is_classified() {
        let sheet = crate::patch_region(
            &Plane::XY,
            &Region2 {
                outer: Loop2::polygon(&[Vec2::new(-10., -10.), Vec2::new(10., -10.), Vec2::new(10., 10.), Vec2::new(-10., 10.)]),
                holes: vec![],
            },
        )
        .unwrap();
        let ring: Vec<Seg2> = Loop2::circle(Vec2::ZERO, 4.).segs;
        let tool = crate::SplitTool::Curves { plane: Plane::XY, curves: vec![ring], along: None, one_curve: Vec::new() };
        let holed = crate::trim(&sheet, &tool, Vec3::new(9., 9., 0.)).unwrap();
        assert!(holed.scx().unwrap().edges().any(|e| e.start().id() == e.end().id()), "a closed edge");
        let mesh = holed.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        let Flags { smooth, sharp, .. } = classify(&holed, &mesh);
        assert_eq!((smooth.len(), sharp.len()), (mesh.edges.len(), mesh.edges.len()));
    }

    #[test]
    fn periodic_ring_hides_only_whole_smooth_wall_joins() {
        let body = ring(256);
        let mesh = body.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        assert_eq!(mesh.edges.len(), 1536);
        assert_eq!(mesh.smooth_edges.iter().filter(|f| **f).count(), 512);
        for (index, (line, smooth)) in mesh.edges.iter().zip(&mesh.smooth_edges).enumerate() {
            let vertical = (line.first().unwrap().z - line.last().unwrap().z).abs() > 2.9;
            assert_eq!(*smooth, vertical);
            assert!(!(vertical && mesh.sharp_edges[index]), "a tangent join is measured as no crease");
            if !vertical {
                assert!(mesh.shaded_edge_visible(index));
            }
        }
        // Smoothing flags are display-only: the edges and faces keep the body's identities.
        let raw = body.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        assert_eq!(mesh.edges.len(), raw.edges.len());
        assert_eq!(mesh.edge_faces, raw.edge_faces);
        for (a, b) in mesh.edges.iter().zip(&raw.edges) {
            assert_eq!((a.first(), a.last()), (b.first(), b.last()));
        }
        let faces = |m: &Mesh| m.tri_face.iter().copied().collect::<std::collections::BTreeSet<u32>>();
        assert_eq!(faces(&mesh), faces(&raw));
        let moved = crate::transform_matrix(&body, [[1., 0., 0., 0.], [0., 0., 1., 0.], [0., -1., 0., 0.], [30., 20., 10., 1.]]).unwrap();
        assert_eq!(moved.mesh(&crate::MeshTolerance::chord(0.02)).unwrap().smooth_edges.iter().filter(|f| **f).count(), 512);
    }

    #[test]
    fn authored_split_unknown_adjacency_and_exhausted_work_stay_visible() {
        let body = ring(8);
        let mesh = body.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        let index = mesh.smooth_edges.iter().position(|f| *f).unwrap();
        let split = body.clone().with_split_lines(Some(std::sync::Arc::new(vec![mesh.edges[index].clone()])));
        assert!(!flags(&split, &mesh).0[index]);
        let mut unknown = mesh.clone();
        unknown.edge_faces[index].push(999);
        assert!(!flags(&body, &unknown).0[index]);
    }

    /// A G2 corner patch's sides are G2 to their rounds except near the faces they end on: each
    /// side is one join, drawn whole (the 20 mm box's r3 corner). Since tangency-labs/solidcore#2988 the
    /// corner the kernel leaves open is the blend corner's Setback, whose sections are not split, so
    /// each side is one edge (the N x N patch before it held each side as two).
    #[test]
    fn a_g2_corner_s_side_to_its_round_is_drawn_whole() {
        let body = crate::box_solid(Vec3::ZERO, Vec3::new(20., 20., 20.)).unwrap();
        let picks = [Vec3::new(20., 20., 10.), Vec3::new(20., 10., 20.), Vec3::new(10., 20., 20.)];
        // The open corner and its rim, as fillet_g2_corners hands them to scx_repair::patch_loop.
        let case = "patch_loop_g2_box_corner_r3";
        let set_back = [(Vec3::new(20., 20., 20.), crate::corner_g2::DEFAULT_SETBACK_FACTOR * 3.)];
        let open = crate::scx::ops::blend::fillet_setback_open(&body, &picks, 3., &set_back, false).unwrap();
        crate::test_repro::dump(case, &[("box", &body), ("open_corner", &open.sheet)]);
        crate::test_repro::note(case, &format!("rim edges (index, forward) of open_corner: {:?}", open.holes));
        let patched = crate::fill::matched_patch(&open.sheet, &open.holes[0], f64::INFINITY);
        crate::test_repro::note(case, &format!("patch_loop G2: {:?}", patched.as_ref().map(|(_, r)| r.jumps)));
        let g2 = crate::fillet_g2_corners(&body, &picks, 3., &[]).unwrap();
        let mesh = g2.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        let faces: Vec<Surface> = g2.scx().unwrap().faces().map(|f| f.surface().clone()).collect();
        let patch = faces.iter().position(|f| !matches!(f, Surface::Plane(_) | Surface::Cylinder(_))).unwrap() as u32;
        let rounds: Vec<u32> = (0..faces.len() as u32).filter(|f| matches!(faces[*f as usize], Surface::Cylinder(_))).collect();
        assert_eq!(rounds.len(), 3);
        for round in rounds {
            let side: Vec<usize> =
                (0..mesh.edges.len()).filter(|e| mesh.edge_faces[*e].contains(&patch) && mesh.edge_faces[*e].contains(&round)).collect();
            assert_eq!(side.len(), 1, "the Setback's section is one edge (tangency-labs/solidcore#2988): {side:?}");
            assert!(side.iter().all(|e| mesh.shaded_edge_visible(*e)), "the side to round {round} is drawn whole: {side:?}");
        }
    }

    /// The edges' ends are measured too, and a join that is G2 at them stays hidden: the ring's
    /// wall joins, pieces of one cubic spline, are G2 along their whole length, ends included,
    /// so measuring the ends turns none of them visible (#13542).
    #[test]
    fn measuring_the_ends_keeps_a_g2_join_hidden() {
        for count in [8, 16] {
            let body = ring(count);
            let mesh = body.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
            assert_eq!(mesh.edges.len(), 6 * count);
            let vertical: Vec<usize> =
                (0..mesh.edges.len()).filter(|i| (mesh.edges[*i].first().unwrap().z - mesh.edges[*i].last().unwrap().z).abs() > 2.9).collect();
            assert_eq!(vertical.len(), 2 * count);
            for i in vertical {
                assert!(mesh.smooth_edges[i], "{count}: wall join {i} is G2, ends included");
                assert!(!mesh.shaded_edge_visible(i), "{count}: wall join {i}");
            }
        }
    }

    /// An extruded circle of eight cubics whose first cubic leaves its start turned by `degrees`:
    /// the wall join there is a crease of that angle.
    fn creased(degrees: f64) -> (Body, Mesh, usize) {
        let mut outer = circle(10., 8);
        if let Seg2::Cubic { p0, p1, .. } = &mut outer.segs[0] {
            p1.x += (p1.y - p0.y) * degrees.to_radians().det_tan();
        }
        let body = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0., 3.).unwrap().remove(0);
        let mesh = body.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        let crease = mesh
            .edges
            .iter()
            .position(|line| {
                line.first().is_some_and(|p| (p.x - 10.).abs() < 1e-8 && p.y.abs() < 1e-8)
                    && line.last().is_some_and(|p| (p.x - 10.).abs() < 1e-8 && p.y.abs() < 1e-8)
                    && line.first().zip(line.last()).is_some_and(|(a, b)| (a.z - b.z).abs() > 2.9)
            })
            .unwrap();
        (body, mesh, crease)
    }

    #[test]
    fn a_crease_over_half_a_degree_is_visible_and_one_under_it_is_not() {
        let (_, mesh, crease) = creased(1.0);
        // The crease's other end bends differently too: only six joins are one smooth surface.
        assert_eq!(mesh.smooth_edges.iter().filter(|f| **f).count(), 6);
        assert!(!mesh.smooth_edges[crease]);
        assert!(mesh.sharp_edges[crease]);
        assert!(mesh.shaded_edge_visible(crease));
        assert!(mesh.edge_pickable(crease));
        // Too small to see, but measured: not drawn in the shading, still a real edge.
        for degrees in [0.2, 1e-4] {
            let (_, mesh, crease) = creased(degrees);
            assert_eq!(mesh.smooth_edges.iter().filter(|f| **f).count(), 8, "{degrees}");
            assert!(mesh.sharp_edges[crease], "{degrees}");
            assert!(!mesh.shaded_edge_visible(crease), "{degrees}");
            assert!(mesh.edge_visible(crease) && mesh.edge_pickable(crease), "{degrees}: a smooth join is only left undrawn");
        }
    }

    #[test]
    fn actual_authored_split_of_a_curved_ruled_wall_stays_visible() {
        let body = ring(4);
        // Picked by where it is, not by index: the first NURBS face the plane x = 7 crosses
        // (face order is the kernel's numbering, which is not part of the model).
        let boxes = body.face_boxes().unwrap();
        let face = body
            .scx()
            .unwrap()
            .faces()
            .enumerate()
            .position(|(i, face)| matches!(face.surface(), Surface::Nurbs(_)) && boxes[i].min.x < 7. && boxes[i].max.x > 7.)
            .unwrap();
        let tool = crate::SplitTool::Plane(Plane::new(Vec3::new(7., 0., 0.), Vec3::Y, Vec3::Z).unwrap());
        let split = crate::split_faces(&body, &[face], &tool).unwrap();
        assert!(split.face_count() > body.face_count());
        assert!(!split.split_keep().is_empty());
        let mesh = split.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        let authored: Vec<_> =
            mesh.edges.iter().enumerate().filter(|(_, line)| crate::heal::on_split_line(line, split.split_keep())).map(|(i, _)| i).collect();
        assert!(!authored.is_empty());
        for index in authored {
            assert!(!mesh.smooth_edges[index]);
            assert!(mesh.shaded_edge_visible(index));
        }
    }

    #[test]
    fn a_spheres_and_a_cylinders_seams_are_smooth_and_their_rims_creases() {
        let sphere = crate::sphere(Vec3::ZERO, 10.).unwrap();
        let mesh = sphere.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        let (smooth, sharp) = (mesh.smooth_edges.iter().filter(|f| **f).count(), mesh.sharp_edges.iter().filter(|f| **f).count());
        assert!(smooth >= 1 && sharp == 0, "sphere: {smooth} smooth, {sharp} creases");
        let cylinder = crate::cylinder(Vec3::ZERO, Vec3::Z, 8., 20.).unwrap();
        let mesh = cylinder.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        for (i, line) in mesh.edges.iter().enumerate() {
            let vertical = line.first().zip(line.last()).is_some_and(|(a, b)| (a.z - b.z).abs() > 19.);
            assert_eq!(mesh.smooth_edges[i], vertical, "edge {i}");
            assert_eq!(mesh.sharp_edges[i], !vertical, "edge {i}: a rim is a crease");
        }
    }

    /// A box with its top edges and one upright edge rounded: every round meets its faces and
    /// its neighbours tangentially (G1, not G2), so each of those joins is a drawn feature line
    /// but no crease; the box's own edges and the miters are creases.
    #[test]
    fn a_filleted_boxs_tangent_joins_are_drawn_and_its_corners_creases() {
        let block = crate::box_solid(Vec3::ZERO, Vec3::new(20., 20., 10.)).unwrap();
        let picks = [Vec3::new(10., 0., 10.), Vec3::new(20., 10., 10.), Vec3::new(10., 20., 10.), Vec3::new(0., 10., 10.), Vec3::new(20., 20., 5.)];
        let rounded = crate::fillet(&block, &picks, 3.).unwrap();
        let mesh = rounded.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        for (i, line) in mesh.edges.iter().enumerate() {
            let (Some(a), Some(b)) = (line.first(), line.last()) else { panic!("edge {i} has no points") };
            let corner = |p: &Vec3| [p.x, p.y].iter().all(|c| c.abs() < 1e-6 || (c - 20.).abs() < 1e-6);
            // The bottom rim, the three square upright edges, and the miters where two top
            // rounds meet over a square corner are creases.
            let bottom = line.iter().all(|p| p.z.abs() < 1e-6);
            let square_upright = corner(a) && corner(b) && (a.z - b.z).abs() > 1.;
            let miter = (corner(a) && (b.z - 10.).abs() < 1e-6) || (corner(b) && (a.z - 10.).abs() < 1e-6);
            assert!(!mesh.smooth_edges[i] && mesh.shaded_edge_visible(i) && mesh.edge_pickable(i), "edge {i} {a:?}..{b:?} is drawn");
            assert_eq!(mesh.sharp_edges[i], bottom || square_upright || miter, "edge {i} {a:?}..{b:?}: only the box's edges are creases");
        }
    }

    /// A body's join verdicts are proved once and read by each of its meshes (behaviour decision
    /// 24): over the edge's exact length, so whichever mesh is made first, a coarse or a fine
    /// one, the sampled display's or the reference, every mesh's flags are the same.
    #[test]
    fn edge_flags_are_the_same_whichever_mesh_is_made_first() {
        let coarse = crate::MeshTolerance::chord(0.5);
        let fine = crate::MeshTolerance::chord(0.02);
        let flags = |m: &Mesh| (m.smooth_edges.clone(), m.sharp_edges.clone());
        let makers: [fn() -> Body; 2] = [
            || ring(64),
            || {
                let block = crate::box_solid(Vec3::ZERO, Vec3::new(20., 20., 10.)).unwrap();
                let picks = [Vec3::new(10., 0., 10.), Vec3::new(20., 10., 10.), Vec3::new(20., 20., 5.)];
                crate::fillet(&block, &picks, 3.).unwrap()
            },
        ];
        for make in makers {
            let (first, second) = (make(), make());
            assert!(first.scx_held().unwrap().joins.get().is_none(), "nothing proved before a mesh");
            let sampled_first = first.sampled_display(&coarse).unwrap();
            assert!(first.scx_held().unwrap().joins.get().is_some(), "proved with the first mesh, kept with the body");
            let fine_after = first.mesh(&fine).unwrap();
            let fine_first = second.mesh(&fine).unwrap();
            let sampled_after = second.sampled_display(&coarse).unwrap();
            assert_eq!(flags(&fine_after), flags(&fine_first));
            assert_eq!(flags(sampled_first.drawing_mesh()), flags(sampled_after.drawing_mesh()));
            assert_eq!(flags(sampled_first.drawing_mesh()), flags(&fine_first), "the edges are the body's whatever the mesh");
            assert!(fine_first.smooth_edges.iter().chain(&fine_first.sharp_edges).any(|f| *f), "some edge is flagged");
        }
    }

    /// Drawing is its own angle ([`ANGLE`], half a degree), not the tangent chain's 2°: the
    /// upright edges of a prism whose outline turns 1° at every vertex are all drawn, and those of
    /// one turning 0.4° are all hidden.
    #[test]
    fn edge_drawing_still_hides_a_join_only_under_half_a_degree() {
        let uprights = |n: usize| {
            let at = |k: usize| {
                let a = std::f64::consts::TAU * k as f64 / n as f64;
                Vec2::new(20. * a.det_cos(), 20. * a.det_sin())
            };
            let outer = Loop2::polygon(&(0..n).map(at).collect::<Vec<_>>());
            let body = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0., 3.).unwrap().remove(0);
            let mesh = body.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
            let upright: Vec<bool> = mesh
                .edges
                .iter()
                .zip(&mesh.smooth_edges)
                .filter(|(line, _)| line.first().zip(line.last()).is_some_and(|(a, b)| (a.z - b.z).abs() > 1.))
                .map(|(_, smooth)| *smooth)
                .collect();
            assert_eq!(upright.len(), n);
            upright
        };
        assert!(uprights(360).iter().all(|smooth| !smooth), "1° is drawn");
        assert!(uprights(900).iter().all(|smooth| *smooth), "0.4° is hidden");
    }

    /// A plane tangent to a cylinder (a D-shaped prism): one tangent plane, but the curvature
    /// jumps from 0 to 1 / radius, so the join is drawn.
    #[test]
    fn a_plane_tangent_to_a_cylinder_is_drawn() {
        let (a, b, c, d) = (Vec2::new(-5., -5.), Vec2::new(5., -5.), Vec2::new(5., 5.), Vec2::new(-5., 5.));
        let outer = Loop2 {
            segs: vec![
                Seg2::Line { a, b },
                Seg2::Arc { center: Vec2::new(5., 0.), radius: 5., start: -std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::PI },
                Seg2::Line { a: c, b: d },
                Seg2::Line { a: d, b: a },
            ],
        };
        let body = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], 0., 3.).unwrap().remove(0);
        let mesh = body.mesh(&crate::MeshTolerance::chord(0.02)).unwrap();
        let joins: Vec<usize> = (0..mesh.edges.len())
            .filter(|&i| {
                let line = &mesh.edges[i];
                line.first()
                    .zip(line.last())
                    .is_some_and(|(p, q)| (p.x - 5.).abs() < 1e-6 && (p.y.abs() - 5.).abs() < 1e-6 && (p.z - q.z).abs() > 2.9)
            })
            .collect();
        assert_eq!(joins.len(), 2, "{:?}", mesh.edges.iter().map(|l| (l.first(), l.last())).collect::<Vec<_>>());
        for i in joins {
            assert!(!mesh.smooth_edges[i] && !mesh.sharp_edges[i], "edge {i}: tangent, not curvature continuous, no crease");
            assert!(mesh.shaded_edge_visible(i) && mesh.edge_pickable(i));
        }
    }
}
