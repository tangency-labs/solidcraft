//! The mesh path: a body meshed as a mesh in its own right, for mesh bodies, mesh export (STL,
//! OBJ, 3MF, PLY) and analysis meshers, never for display. Every face goes through constrained
//! Delaunay with an equilateral lattice of seeds, refinement for sag and side length, and
//! Ruppert shaping; it is slow by design.

use std::collections::{BTreeSet, HashMap};

use solidcore_record::{Vec3, brep};

use crate::hash::BitsMap;
use crate::mesher::{Planar, Purpose, Shape, Sides, plan_at};
use crate::tolerance::ToleranceRules;
use crate::vec::VecExt;
use crate::{MeshTolerance, PlanStats, RefusedFace, Result, TessError, TessPlan};

/// The smallest angle the mesh path aims for unless asked otherwise (degrees).
pub const MESH_MIN_ANGLE: f64 = 25.0;

/// The largest smallest angle the mesh path takes (degrees): the bound of the Ruppert refinement
/// its 3D shaping runs (Delaunay refinement on the surface, a point at the 3D circumcentre of
/// each triangle sharper than the angle). Asked for more than about 30°, that refinement may not
/// end: each point it adds can make new triangles sharper than the angle. spade only makes the
/// first triangulation in (u, v), which the shaping then refines; this bound is the shaping's.
pub const MAX_MESH_MIN_ANGLE: f64 = 30.0;

/// How the mesh path ([`mesh()`]) meshes a body. Plain data: a size that varies from point to
/// point is passed to [`mesh()`] beside it, as a function.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshSpec {
    /// The farthest a facet or an edge segment may stand off the surface or curve it stands for
    /// (mm), as [`MeshTolerance::chord`]: never finer than a millionth of the body.
    pub chord: f64,
    /// The longest triangle side asked (mm). `None`: a fifth of the body's extent (twice the
    /// largest distance of a vertex or an edge's point from their centroid), the longest side the
    /// display allows. A curved face takes less where its curvature asks for less.
    pub size: Option<f64>,
    /// The smallest angle Ruppert refinement aims for (degrees, more than 0 and at most
    /// [`MAX_MESH_MIN_ANGLE`]). A corner of the boundary sharper than it keeps its angle.
    pub min_angle: f64,
}

impl MeshSpec {
    /// `chord`, no size asked and [`MESH_MIN_ANGLE`].
    #[must_use]
    pub const fn chord(chord: f64) -> Self {
        MeshSpec {
            chord,
            size: None,
            min_angle: MESH_MIN_ANGLE,
        }
    }
}

/// The mesh of `b`, a body of size `size` (its box diagonal, as [`crate::plan`] takes it), to
/// `spec`, as a plan the CPU evaluates ([`TessPlan::evaluate`] for a mesh with each face's own
/// normals, [`TessPlan::welded`] for one whose faces share their vertices).
///
/// **Not for display**: for mesh bodies, mesh export (STL, OBJ, 3MF, PLY) and analysis meshers.
/// Every face, planar ones included, goes through constrained Delaunay in its own (u, v): seeds
/// of an equilateral lattice a side apart in 3D, refined where a triangle sags off the surface
/// by more than `spec.chord` or has a side longer than 1.5 times the side asked there, then
/// shaped by its triangles in 3D (Delaunay refinement on the surface: flips by the 3D angles,
/// and a point at the 3D circumcentre of each triangle sharper than `spec.min_angle`, longer
/// than asked or off the surface). It is slow by design; [`crate::plan`] is the display's.
///
/// A face's side is `spec.size` where its curvature asks for no less, and less where
/// `size_at` asks for less at a point (a value that is not finite and positive asks for nothing
/// there). Every edge is sampled once, its segments no longer than the side of either face it
/// bounds or than `size_at` asks at their middles, and both faces take its nodes, so the mesh
/// is closed wherever the B-rep is. Where shaping would add a point that encroaches on a
/// boundary side (Ruppert's rule), the side's edge takes a node at its middle instead, and every
/// face of the edge is planned again with it, until no face asks for one.
///
/// What the plan's stats name: [`PlanStats::unshaped`], each face left short of its shape (a
/// triangle sharper than `spec.min_angle`, or a bound that stopped the shaping: its points, the
/// rounds of splitting sides, a side on no edge kept whole), with its smallest angle in
/// 3D; [`PlanStats::over_tolerance`], faces limited by a bound or measured outside the chord
/// tolerance with a displaced shared boundary, as on the display path; and
/// [`PlanStats::edges_capped`], each edge a bound of its sampling stopped. Faces are planned in
/// parallel where there are several, each on its own, and collected in the record's order: the
/// plan is the same for any number of threads.
///
/// # Errors
/// [`TessError::Invalid`] for a `spec` out of range (a chord or size that is not a positive
/// length, an angle outside (0, [`MAX_MESH_MIN_ANGLE`]]). [`TessError::Failed`] naming the first
/// face that could not be meshed and why: nothing is filled leniently and no face is left out.
pub fn mesh(
    b: &brep::Brep,
    spec: &MeshSpec,
    size: f64,
    size_at: Option<&(dyn Fn(Vec3) -> f64 + Sync)>,
) -> Result<(TessPlan, PlanStats)> {
    mesh_with_planar(b, spec, PlanarFaces::Shaped, size, size_at)
}

/// How the mesh path ([`mesh_with_planar`]) meshes a face that lies on a plane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlanarFaces {
    /// As every face ([`mesh()`]): seeds a side apart, refinement and shaping to the smallest
    /// angle.
    #[default]
    Shaped,
    /// As few triangles as the boundary allows (#24520): any triangulation of a flat face's
    /// boundary is exact, so the face takes no size, no interior points and no shaping, and an
    /// edge between two flat faces no node past its ends (a box is 12 triangles). A curved
    /// neighbour still sets the nodes of the edges it shares, so the mesh stays closed. For
    /// print exports, where the count matters more than the triangles' shape.
    Compact,
}

/// How the mesh path ([`mesh_with_planar`]) meshes a face that does not lie on a plane (#25950).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CurvedFaces {
    /// As [`mesh()`]: refined to the chord and the size asked, then shaped to the smallest angle.
    #[default]
    Shaped,
    /// Refined to the chord and the size asked alone, with no shaping to an angle: no point is
    /// added for a triangle only because it is sharp, nor a side split because a point would
    /// stand too near it. Every facet stays within the chord asked of the surface, in far
    /// fewer triangles on a narrow or long face (a 0.75 mm sheet 900 mm long, bent 60 degrees:
    /// 934 instead of 4,714). For print exports, where the count matters more than the
    /// triangles' shape.
    Chord,
}

/// How the mesh path meshes each kind of face: those on a plane ([`PlanarFaces`]) and the
/// curved ones ([`CurvedFaces`]). A [`PlanarFaces`] alone leaves the curved faces shaped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FaceModes {
    /// How a face on a plane is meshed.
    pub planar: PlanarFaces,
    /// How a curved face is meshed.
    pub curved: CurvedFaces,
}

impl From<PlanarFaces> for FaceModes {
    fn from(planar: PlanarFaces) -> Self {
        FaceModes {
            planar,
            curved: CurvedFaces::Shaped,
        }
    }
}

/// [`mesh()`], with its faces on a plane and its curved faces meshed as `faces` says (a
/// [`PlanarFaces`] alone: the curved faces shaped).
///
/// # Errors
/// As [`mesh()`].
pub fn mesh_with_planar(
    b: &brep::Brep,
    spec: &MeshSpec,
    faces: impl Into<FaceModes>,
    size: f64,
    size_at: Option<&(dyn Fn(Vec3) -> f64 + Sync)>,
) -> Result<(TessPlan, PlanStats)> {
    let FaceModes { planar, curved } = faces.into();
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(spec.chord) {
        return Err(TessError::Invalid(format!(
            "mesh: a chord of {} mm",
            spec.chord
        )));
    }
    if let Some(side) = spec.size
        && !positive(side)
    {
        return Err(TessError::Invalid(format!("mesh: a size of {side} mm")));
    }
    let angle_in_range = spec.min_angle > 0.0 && spec.min_angle <= MAX_MESH_MIN_ANGLE;
    if !angle_in_range {
        return Err(TessError::Invalid(format!(
            "mesh: a smallest angle of {} degrees, outside (0, {MAX_MESH_MIN_ANGLE}]",
            spec.min_angle
        )));
    }
    let (tol, _) = MeshTolerance::chord(spec.chord).rules(size);
    let field = size_at.map(|f| move |p: solidcore::Vec3| f(solidcore_convert::record_vec3(p)));
    let shape = Shape {
        min_angle: spec.min_angle,
        side: spec.size,
        sides: Sides::Split,
        planar: match planar {
            PlanarFaces::Shaped => Planar::Shaped,
            PlanarFaces::Compact => Planar::Compact,
        },
        curved,
        size_at: field
            .as_ref()
            .map(|f| f as &(dyn Fn(solidcore::Vec3) -> f64 + Sync)),
    };
    let (plan, stats) = plan_at(b, tol, None, Purpose::Mesh(shape))?;
    if let Some(left_out) = stats.unmeshed.first() {
        return Err(TessError::Failed(format!(
            "mesh: face {}: {}",
            left_out.face, left_out.reason
        )));
    }
    Ok((plan, stats))
}

/// A plan's mesh with its faces joined ([`TessPlan::welded`]): one vertex for each point the
/// faces share.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeldedMesh {
    /// Vertex positions.
    pub positions: Vec<Vec3>,
    /// Triangles as vertex index triples (counter-clockwise seen from outside).
    pub triangles: Vec<[u32; 3]>,
    /// The B-rep face index of each triangle.
    pub tri_face: Vec<u32>,
    /// Each B-rep edge's nodes as vertex indices, in the record's edge order.
    pub edges: Vec<Vec<u32>>,
}

impl TessPlan {
    /// The mesh with its faces joined, for formats and meshers that need the vertices shared:
    /// each face's boundary node (a shared edge node, at its exact position, bit for bit the
    /// same in every face that runs the edge) is one vertex however many faces run it, numbered
    /// where the first face in the record's order meets it, and every other point is its face's
    /// own. No normals: a face's are [`TessPlan::evaluate`]'s. Returns the mesh and the faces
    /// left out of it, each with why (the surface does not evaluate at one of its nodes), as
    /// [`TessPlan::evaluate`] leaves them out.
    ///
    /// # Errors
    /// [`TessError::TooManyVertices`] for a mesh with more vertices than a `u32` index names:
    /// none is numbered past `u32::MAX`, so no two vertices share an index.
    pub fn welded(&self) -> Result<(WeldedMesh, Vec<RefusedFace>)> {
        self.welded_with_parallel(self.parallel_eval())
    }

    pub(crate) fn welded_with_parallel(
        &self,
        parallel: bool,
    ) -> Result<(WeldedMesh, Vec<RefusedFace>)> {
        let evaluated = crate::par::map("face welding evaluation", &self.faces, parallel, |f| {
            let nodes = self.nodes(f);
            Ok((nodes.positions, nodes.failure))
        });
        let mut total_tris = 0usize;
        let mut est_verts = 0usize;
        let mut est_shared = 0usize;
        for (f, res) in self.faces.iter().zip(&evaluated) {
            if let Ok((positions, None)) = res {
                let nodes = positions.len();
                let valid = f
                    .triangles
                    .iter()
                    .filter(|t| t.iter().all(|&i| (i as usize) < nodes))
                    .count();
                total_tris = total_tris.saturating_add(valid);
                let shared_n = f.fixed.len().min(nodes);
                est_shared = est_shared.saturating_add(shared_n / 2);
                est_verts = est_verts.saturating_add(nodes - shared_n);
            }
        }
        let mut out = WeldedMesh::default();
        let _ = out
            .positions
            .try_reserve(est_verts.saturating_add(est_shared));
        let _ = out.triangles.try_reserve_exact(total_tris);
        let _ = out.tri_face.try_reserve_exact(total_tris);
        let _ = out.edges.try_reserve_exact(self.edges.len());
        let mut refused = Vec::new();
        // The shared nodes so far, by position bit for bit (-0.0 as 0.0). Only looked up: the
        // numbering follows the faces' order.
        let mut shared: BitsMap<[u64; 3], u32> = BitsMap::default();
        let _ = shared.try_reserve(est_shared);
        let key = |p: Vec3| [p.x, p.y, p.z].map(|x| (x + 0.0).to_bits());
        let push = |positions: &mut Vec<Vec3>, p: Vec3| -> Result<u32> {
            let i = vertex_index(positions.len())?;
            positions.push(p);
            Ok(i)
        };
        let shared_id = |shared: &mut BitsMap<[u64; 3], u32>,
                         positions: &mut Vec<Vec3>,
                         p: Vec3|
         -> Result<u32> {
            if let Some(id) = shared.get(&key(p)) {
                return Ok(*id);
            }
            let id = push(positions, p)?;
            shared.insert(key(p), id);
            Ok(id)
        };
        // The triangles with every corner on a face's boundary: the only ones a twin can have.
        let mut rims = Vec::new();
        for (f, res) in self.faces.iter().zip(evaluated) {
            let (positions, failure) = match res {
                Ok(pair) => pair,
                Err(e) => {
                    refused.push(RefusedFace {
                        face: f.face as usize,
                        reason: e.to_string(),
                    });
                    continue;
                }
            };
            if let Some(reason) = failure {
                refused.push(RefusedFace {
                    face: f.face as usize,
                    reason,
                });
                continue;
            }
            let mut ids: Vec<u32> = Vec::with_capacity(positions.len());
            for (k, p) in positions.iter().enumerate() {
                let id = if k < f.fixed.len() {
                    shared_id(&mut shared, &mut out.positions, *p)?
                } else {
                    push(&mut out.positions, *p)?
                };
                ids.push(id);
            }
            for t in &f.triangles {
                let corner = |i: u32| ids.get(i as usize).copied();
                if let (Some(a), Some(b), Some(c)) = (corner(t[0]), corner(t[1]), corner(t[2])) {
                    if t.iter().all(|&i| (i as usize) < f.fixed.len()) {
                        rims.push(out.triangles.len());
                    }
                    out.triangles.push([a, b, c]);
                    out.tri_face.push(f.face);
                }
            }
        }
        cancel_twins(&mut out, &rims);
        for e in &self.edges {
            let line = e
                .iter()
                .map(|p| shared_id(&mut shared, &mut out.positions, *p))
                .collect::<Result<Vec<u32>>>()?;
            out.edges.push(line);
        }
        Ok((out, refused))
    }
}

/// The height over the shortest side of a triangle [`cancel_twins`] may take out: three nodes on
/// one line to within rounding (the crescent's tip, #33085), whose middle node lies on the
/// longest side, are far flatter. A thin patch two faces share on purpose is not: each of its
/// triangles has a corner of about a right angle, so its height is about its shortest side
/// however thin the patch is (#34285 review).
const TWIN_FLAT: f64 = 1e-3;

/// Takes out each pair of triangles of two faces on the same three vertices run opposite ways.
/// Three nodes of an edge two faces share can lie on one line to within the rounding of each
/// face's (u, v) (three nodes 0.00001 mm apart at a thin crescent's tip, #33085): each face then
/// sees the middle node on its own side and fills the sliver between the three. The two copies
/// bound nothing, and each of their sides is used by the other copy where the faces' other
/// triangles use it too, so the mesh is closed only without both. `rims`: the triangles with
/// every corner on a face's boundary, the only ones a face shares with another.
///
/// A pair is taken out only where each of its two faces keeps another triangle: a face whose
/// only triangle is one of the pair stays as it is, so no face the plan evaluated leaves the
/// mesh without a refusal naming it (#34285 review). And only a flat one, whose height is at most
/// [`TWIN_FLAT`] of its shortest side, so it bounds no area: two faces that really share a patch
/// the other way round (a plan given two-sided, through [`TessPlan::from_data`]), however thin,
/// keep both copies (#34285 review).
pub(crate) fn cancel_twins(out: &mut WeldedMesh, rims: &[usize]) {
    // flat: its height over the longest side at most TWIN_FLAT times its shortest side, in
    // squares: (twice its area)^2 = longest^2 height^2 <= TWIN_FLAT^2 longest^2 shortest^2
    let flat = |t: [u32; 3]| {
        let at = |i: u32| out.positions.get(i as usize).copied();
        let (Some(a), Some(b), Some(c)) = (at(t[0]), at(t[1]), at(t[2])) else {
            return false;
        };
        let sides = [(b - a).dot(b - a), (c - b).dot(c - b), (a - c).dot(a - c)];
        let longest = sides.iter().copied().fold(0.0, f64::max);
        let shortest = sides.iter().copied().fold(f64::INFINITY, f64::min);
        let n = (b - a).cross(c - a);
        n.dot(n) <= TWIN_FLAT * TWIN_FLAT * longest * shortest
    };
    // A triangle by its corners from the smallest, in its own turn.
    let turned = |t: [u32; 3]| {
        if t[0] <= t[1] && t[0] <= t[2] {
            t
        } else if t[1] <= t[2] {
            [t[1], t[2], t[0]]
        } else {
            [t[2], t[0], t[1]]
        }
    };
    // every candidate not yet matched, per key: more than two faces can meet on one triple
    let mut seen: HashMap<[u32; 3], Vec<usize>> = HashMap::new();
    let mut gone: BTreeSet<usize> = BTreeSet::new();
    // the triangles each face still has
    let mut left: HashMap<u32, usize> = HashMap::new();
    for &face in &out.tri_face {
        *left.entry(face).or_default() += 1;
    }
    for &i in rims {
        let (Some(&t), Some(&face)) = (out.triangles.get(i), out.tri_face.get(i)) else {
            continue;
        };
        if !flat(t) {
            continue;
        }
        let key = turned(t);
        let twin = [key[0], key[2], key[1]];
        let spare = |f: u32| left.get(&f).is_some_and(|&n| n > 1);
        let partner = if spare(face) {
            seen.get_mut(&twin).and_then(|open| {
                let at = open
                    .iter()
                    .position(|&j| out.tri_face.get(j).is_some_and(|&g| g != face && spare(g)))?;
                // taken out by its place, no second pass over the bucket (#34285 review): the
                // slot is left as no triangle, which the search above passes over
                let slot = open.get_mut(at)?;
                Some(std::mem::replace(slot, usize::MAX))
            })
        } else {
            None
        };
        if let Some(j) = partner {
            for f in [Some(face), out.tri_face.get(j).copied()]
                .into_iter()
                .flatten()
            {
                if let Some(n) = left.get_mut(&f) {
                    *n = n.saturating_sub(1);
                }
            }
            gone.insert(i);
            gone.insert(j);
            continue;
        }
        seen.entry(key).or_default().push(i);
    }
    if gone.is_empty() {
        return;
    }
    let mut at = 0usize;
    out.triangles.retain(|_| {
        at += 1;
        !gone.contains(&(at - 1))
    });
    let mut at = 0usize;
    out.tri_face.retain(|_| {
        at += 1;
        !gone.contains(&(at - 1))
    });
}

/// The index of the vertex after `numbered` others, or [`TessError::TooManyVertices`] where a
/// `u32` cannot name it.
fn vertex_index(numbered: usize) -> Result<u32> {
    u32::try_from(numbered).map_err(|_| TessError::TooManyVertices {
        vertices: numbered.saturating_add(1),
    })
}

#[cfg(test)]
mod welded_tests {
    use super::*;

    /// The vertex past `u32::MAX` is an error naming the count, not a second vertex numbered
    /// `u32::MAX` (as the index was capped before). Only where `usize` holds a count past
    /// `u32::MAX` (64-bit targets): on 32-bit ones no such count exists.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn a_vertex_past_u32_max_is_an_error_not_a_capped_index() {
        assert_eq!(vertex_index(0), Ok(0));
        assert_eq!(vertex_index(u32::MAX as usize), Ok(u32::MAX));
        let past = u32::MAX as usize + 1;
        assert_eq!(
            vertex_index(past),
            Err(TessError::TooManyVertices { vertices: past + 1 })
        );
        let message = vertex_index(past).unwrap_err().to_string();
        assert!(message.contains(&u32::MAX.to_string()), "{message}");
    }

    #[test]
    fn parallel_welded_matches_serial_bit_for_bit() {
        use crate::{EvalSurface, FacePlan};
        use solidcore::Vec3 as K;

        let w = std::f64::consts::FRAC_1_SQRT_2;
        let nurbs = EvalSurface::nurbs(
            [2, 1],
            [vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
            [3, 2],
            vec![
                [1.0, 0.0, 0.0, 1.0],
                [w, w, 0.0, w],
                [0.0, 1.0, 0.0, 1.0],
                [1.0, 0.0, 2.0, 1.0],
                [w, w, 2.0 * w, w],
                [0.0, 1.0, 2.0, 1.0],
            ],
        );
        let degenerate = EvalSurface::Plane {
            origin: (K::ZERO).into(),
            du: (K::ZERO).into(),
            dv: (K::ZERO).into(),
        };
        let shared_a = Vec3::new(1.0, 0.0, 0.0);
        let shared_b = Vec3::new(0.0, 1.0, 0.0);
        let grid_uv: Vec<[f64; 2]> = (0..64u32)
            .map(|k| [f64::from(k % 8) / 7.0, f64::from(k / 8) / 7.0])
            .collect();
        let mut tris = Vec::new();
        for r in 0..7u32 {
            for c in 0..7u32 {
                let i = r * 8 + c;
                tris.push([i, i + 1, i + 8]);
                tris.push([i + 1, i + 9, i + 8]);
            }
        }
        let mut faces = Vec::new();
        for fi in 0..8u32 {
            faces.push(FacePlan {
                face: fi,
                surface: Some(u32::from(fi == 4)),
                uv: grid_uv.clone(),
                fixed: vec![shared_a, shared_b],
                normals: vec![],
                flip: false,
                triangles: tris.clone(),
                poles: vec![],
            });
        }
        let plan = TessPlan {
            surfaces: vec![nurbs, degenerate],
            faces,
            edges: vec![vec![shared_a, shared_b]],
            edge_faces: vec![vec![0, 1]],
        };
        assert!(plan.parallel_eval());
        let (serial_mesh, serial_refused) = plan.welded_with_parallel(false).unwrap();
        let (par_mesh, par_refused) = plan.welded_with_parallel(true).unwrap();
        let (auto_mesh, auto_refused) = plan.welded().unwrap();
        assert_eq!(serial_refused.len(), 1);
        assert_eq!(serial_refused[0].face, 4);
        assert_eq!(serial_refused, par_refused);
        assert_eq!(serial_refused, auto_refused);
        let bits = |vs: &[Vec3]| -> Vec<[u64; 3]> {
            vs.iter()
                .map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()])
                .collect()
        };
        for other in [&par_mesh, &auto_mesh] {
            assert_eq!(bits(&serial_mesh.positions), bits(&other.positions));
            assert_eq!(serial_mesh.triangles, other.triangles);
            assert_eq!(serial_mesh.tri_face, other.tri_face);
            assert_eq!(serial_mesh.edges, other.edges);
        }
    }
}
