//! The display mesh a kernel hands the applications built on it (docs/design/kernel-layer.md §3,
//! "the mesh shape"): an indexed triangle mesh with its edge polylines and how each edge is
//! drawn. Data and presentation only: what a mesh measures (volume, a ray's hits, inside) is the
//! kernel's, never decided from a display mesh. A kernel and its applications name the same type,
//! so an application that talks to its kernel through an interface needs no kernel crate for it;
//! `solidcore-tess` re-exports it under its own paths. The display plan a GPU evaluates is here too,
//! as data a viewport reads ([`plan`]).
//!
//! Like `cad-values`, this crate computes no geometric quantity (clippy `disallowed-methods`,
//! this crate's `clippy.toml`).
#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

use cad_values::Vec3;
use serde::{Deserialize, Serialize};

pub mod guide;
pub mod plan;
pub mod tolerance;

pub use guide::{DisplayGuide, DisplayGuidePoint, GuidedMesh};
pub use plan::{DisplayPlan, FacePlan, PlanCurve, PlanSurface, PoleNode, PoleRule, TessPlan};
pub use tolerance::{DISPLAY_ANGLE, MeshTolerance};

/// The bytes a list of `T` holds on the heap, by its capacity.
pub(crate) fn list<T>(v: &Vec<T>) -> usize {
    v.capacity().saturating_mul(size_of::<T>())
}

/// Counts accepted by a consumer of display buffers and their face labels.
#[derive(Clone, Copy, Debug)]
pub struct MeshBufferLimits {
    /// Maximum vertex positions and normals.
    pub positions: usize,
    /// Maximum indexed triangles.
    pub triangles: usize,
    /// Maximum edge polylines.
    pub edges: usize,
    /// Maximum total points across all edge polylines.
    pub stations: usize,
    /// Exclusive upper bound on face labels.
    pub faces: usize,
    /// An explicit label for unowned whole-surface display, allowed by the
    /// consumer's authoritative source rather than inferred from the buffers.
    pub unowned_face: Option<u32>,
}

/// An indexed triangle mesh with per-vertex normals, a face id per triangle (the B-rep face it
/// came from) and edge polylines (B-rep edges for display and picking, or mesh outlines).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Mesh {
    /// Vertex positions.
    pub positions: Vec<Vec3>,
    /// Vertex normals, one per position.
    pub normals: Vec<Vec3>,
    /// Triangles as vertex index triples (counter-clockwise seen from outside).
    pub triangles: Vec<[u32; 3]>,
    /// B-rep face index per triangle.
    pub tri_face: Vec<u32>,
    /// Edge polylines; mesh outlines have `display_only_edges` set.
    pub edges: Vec<Vec<Vec3>>,
    /// These polylines belong to a triangle mesh, not selectable B-rep edges. Rebuilt with
    /// the display mesh; never part of the saved design's geometry.
    #[serde(skip)]
    pub display_only_edges: bool,
    /// Per edge: a seam between two pieces of the same smooth surface (not drawn).
    #[serde(default)]
    pub seams: Vec<bool>,
    /// Joins inside one smooth surface, omitted in the standard shaded view.
    #[serde(skip)]
    pub smooth_edges: Vec<bool>,
    /// Joins with a common tangent plane, including fillet boundaries. Empty or missing
    /// entries keep the standard presentation. Authored splits are never tangent here.
    #[serde(skip)]
    pub tangent_edges: Vec<bool>,
    /// Display-protected boundaries: certified current creases or authored splits.
    /// Overrides coarse seam fits; not a geometric/topological authority.
    #[serde(skip)]
    pub sharp_edges: Vec<bool>,
    /// Per edge: the B-rep faces it bounds (one or two).
    #[serde(default)]
    pub edge_faces: Vec<Vec<u32>>,
}

impl Mesh {
    /// Whether every triangle has one normal at its three corners (a mesh of flat facets, such
    /// as an imported STL), so its simplified levels are lit flat too
    /// (`cad_geom::simplify::Level::smoothed` is for the other meshes). Normals are compared as
    /// the renderer does: as `f32`, with `-0.0` and `0.0` the same.
    #[must_use]
    pub fn is_flat_lit(&self) -> bool {
        self.triangles.iter().all(|t| {
            let n = |i: u32| {
                self.normals
                    .get(i as usize)
                    .map(|n| n.to_f32().map(|x| (x + 0.0).to_bits()))
            };
            n(t[0]) == n(t[1]) && n(t[1]) == n(t[2])
        })
    }

    /// Validate only buffer sizes, finite coordinates, indices and metadata
    /// shape. This performs no geometric measurement or construction.
    #[must_use]
    pub fn buffers_within(&self, limits: MeshBufferLimits) -> bool {
        let finite =
            |point: &Vec3| point.x.is_finite() && point.y.is_finite() && point.z.is_finite();
        let valid_face =
            |face: u32| (face as usize) < limits.faces || limits.unowned_face == Some(face);
        self.positions.len() <= limits.positions
            && self.normals.len() == self.positions.len()
            && self.triangles.len() <= limits.triangles
            && self.tri_face.len() == self.triangles.len()
            && self.edges.len() <= limits.edges
            && [
                self.seams.len(),
                self.smooth_edges.len(),
                self.tangent_edges.len(),
                self.sharp_edges.len(),
                self.edge_faces.len(),
            ]
            .into_iter()
            .all(|count| count <= self.edges.len())
            && self
                .edges
                .iter()
                .try_fold(0usize, |sum, edge| {
                    sum.checked_add(edge.len())
                        .filter(|&sum| sum <= limits.stations)
                })
                .is_some()
            && self.positions.iter().all(finite)
            && self.normals.iter().all(finite)
            && self
                .triangles
                .iter()
                .flatten()
                .all(|&vertex| (vertex as usize) < self.positions.len())
            && self.tri_face.iter().copied().all(valid_face)
            && self.edges.iter().flatten().all(finite)
            && self
                .edge_faces
                .iter()
                .all(|faces| faces.len() <= 2 && faces.iter().copied().all(valid_face))
    }

    /// Indexed corners in drawing order.
    #[must_use]
    pub fn triangle_indices(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// Append one display triangle together with its source face label.
    pub fn push_triangle(&mut self, corners: [u32; 3], face: u32) {
        self.triangles.push(corners);
        self.tri_face.push(face);
    }

    /// Keep and relabel triangles by source face. On error both buffers stay intact.
    pub fn remap_faces<E>(
        &mut self,
        mut map: impl FnMut(u32) -> Result<Option<u32>, E>,
    ) -> Result<(), E> {
        let mut triangles = Vec::new();
        let mut faces = Vec::new();
        for (&triangle, &source) in self.triangles.iter().zip(&self.tri_face) {
            if let Some(face) = map(source)? {
                triangles.push(triangle);
                faces.push(face);
            }
        }
        self.triangles = triangles;
        self.tri_face = faces;
        Ok(())
    }

    /// The number of triangles stored in the mesh.
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    /// Visibility in shaded edge presentation, independent of selection/topology.
    #[must_use]
    pub fn shaded_edge_visible(&self, index: usize) -> bool {
        self.edge_visible(index) && !self.smooth_edges.get(index).copied().unwrap_or(false)
    }

    /// Shaded edges with tangent joins hidden. Selection and wireframe keep every edge
    /// they had before, including the hidden joins.
    #[must_use]
    pub fn sharp_edge_visible(&self, index: usize) -> bool {
        self.shaded_edge_visible(index) && !self.tangent_edges.get(index).copied().unwrap_or(false)
    }

    /// Visibility in wireframe, including triangle-mesh outlines without B-rep identities.
    #[must_use]
    pub fn edge_visible(&self, index: usize) -> bool {
        !self.seams.get(index).copied().unwrap_or(false)
            || self.sharp_edges.get(index).copied().unwrap_or(false)
    }

    /// Whether edge `index` can be picked: a visible B-rep edge, not a mesh outline.
    #[must_use]
    pub fn edge_pickable(&self, index: usize) -> bool {
        !self.display_only_edges && self.edge_visible(index)
    }

    /// Edges bounding face `f`.
    #[must_use]
    pub fn face_edges(&self, f: u32) -> Vec<usize> {
        self.edge_faces
            .iter()
            .enumerate()
            .filter(|(_, fs)| fs.contains(&f))
            .map(|(i, _)| i)
            .collect()
    }

    /// The corners of triangle `t`, `None` where an index is out of range.
    #[must_use]
    pub fn tri(&self, t: &[u32; 3]) -> Option<[Vec3; 3]> {
        Some([
            *self.positions.get(t[0] as usize)?,
            *self.positions.get(t[1] as usize)?,
            *self.positions.get(t[2] as usize)?,
        ])
    }

    /// Corners for painting one face, in mesh order and in the caller's display frame.
    /// Reject mismatched face tags or a bad corner rather than returning a partial fill.
    pub fn face_facets(&self, face: u32, place: impl Fn(Vec3) -> Vec3) -> Option<Vec<[Vec3; 3]>> {
        if self.triangles.len() != self.tri_face.len() {
            return None;
        }
        let mut facets = Vec::new();
        for (indices, &owner) in self.triangles.iter().zip(&self.tri_face) {
            if owner == face {
                facets.push(self.tri(indices)?.map(&place));
            }
        }
        Some(facets)
    }

    /// Face `f` alone, for painting it: its triangles, in order, with the corners they use and
    /// their normals. A triangle with an index out of range is left out.
    #[must_use]
    pub fn only_face(&self, f: u32) -> Mesh {
        let mut face = Mesh::default();
        // Where each corner used went.
        let mut kept = std::collections::HashMap::new();
        for (t, _) in (self.triangles.iter().zip(&self.tri_face)).filter(|(_, face)| **face == f) {
            if self.tri(t).is_none() {
                continue;
            }
            face.triangles.push(t.map(|i| {
                *kept.entry(i).or_insert_with(|| {
                    face.positions.extend(self.positions.get(i as usize));
                    face.normals.extend(self.normals.get(i as usize));
                    face.positions.len().saturating_sub(1) as u32
                })
            }));
            face.tri_face.push(f);
        }
        face
    }

    /// Each side of the triangles once, by its two corners: a side two triangles share is one
    /// entry, though a display mesh may give every triangle corners of its own, and a side of no
    /// length is left out. Triangles with an index out of range are skipped.
    #[must_use]
    pub fn triangle_sides(&self) -> Vec<[Vec3; 2]> {
        let key = |p: Vec3| [p.x, p.y, p.z].map(|v| (v + 0.0).to_bits());
        let mut seen = std::collections::HashSet::with_capacity(self.triangles.len() * 2);
        let mut out = Vec::with_capacity(self.triangles.len() * 3 / 2);
        for t in &self.triangles {
            let Some([a, b, c]) = self.tri(t) else {
                continue;
            };
            for (p, q) in [(a, b), (b, c), (c, a)] {
                let (kp, kq) = (key(p), key(q));
                if kp != kq && seen.insert(if kp < kq { (kp, kq) } else { (kq, kp) }) {
                    out.push([p, q]);
                }
            }
        }
        out
    }

    /// The bytes this mesh holds on the heap: every list by its capacity, each edge's polyline
    /// and face list too. The mesh itself (`size_of::<Mesh>()`) is not included: it sits where
    /// its owner keeps it. For a cache with a byte budget, as `Brep::heap_bytes` is for a record.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        let edges = self
            .edges
            .iter()
            .fold(list(&self.edges), |n, e| n.saturating_add(list(e)));
        let edge_faces = self
            .edge_faces
            .iter()
            .fold(list(&self.edge_faces), |n, f| n.saturating_add(list(f)));
        list(&self.positions)
            .saturating_add(list(&self.normals))
            .saturating_add(list(&self.triangles))
            .saturating_add(list(&self.tri_face))
            .saturating_add(edges)
            .saturating_add(list(&self.seams))
            .saturating_add(list(&self.smooth_edges))
            .saturating_add(list(&self.tangent_edges))
            .saturating_add(list(&self.sharp_edges))
            .saturating_add(edge_faces)
    }

    /// How many B-rep faces have triangles: fewer than the body's faces when one could not
    /// be meshed.
    #[must_use]
    pub fn faces_with_triangles(&self) -> usize {
        self.tri_face
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: MeshBufferLimits = MeshBufferLimits {
        positions: 3,
        triangles: 1,
        edges: 2,
        stations: 3,
        faces: 8,
        unowned_face: None,
    };

    fn fixture() -> Mesh {
        Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            triangles: vec![[0, 1, 2]],
            tri_face: vec![7],
            edges: vec![vec![Vec3::ZERO, Vec3::X], vec![Vec3::Y]],
            seams: vec![true],
            smooth_edges: vec![false, true],
            sharp_edges: vec![true],
            edge_faces: vec![vec![6, 7], vec![7]],
            ..Mesh::default()
        }
    }

    /// Three triangles of faces 7 and 3 on five corners: each face alone has its own triangles on
    /// the corners they use and no other, a shared one once, and a face the mesh has not is empty.
    /// A triangle that names a corner the mesh has not is left out.
    #[test]
    fn one_face_alone_keeps_its_triangles_and_corners() {
        let mut mesh = fixture();
        mesh.positions.extend([Vec3::Z, Vec3::new(1.0, 1.0, 1.0)]);
        mesh.normals.extend([Vec3::X, Vec3::Y]);
        mesh.triangles.extend([[1, 4, 3], [3, 4, 2], [0, 1, 9]]);
        mesh.tri_face.extend([3, 3, 7]);
        let corners =
            |m: &Mesh| -> Vec<[Vec3; 3]> { m.triangles.iter().filter_map(|t| m.tri(t)).collect() };
        for (face, own, used) in [
            (7, 0..1, vec![0, 1, 2]),
            (3, 1..3, vec![1, 4, 3, 2]),
            (4, 0..0, vec![]),
        ] {
            let alone = mesh.only_face(face);
            assert_eq!(corners(&alone), corners(&mesh)[own], "face {face}");
            let of =
                |from: &[Vec3]| -> Vec<Vec3> { used.iter().map(|i: &usize| from[*i]).collect() };
            assert_eq!(
                (&alone.positions, &alone.normals),
                (&of(&mesh.positions), &of(&mesh.normals)),
                "face {face}"
            );
            assert_eq!(alone.tri_face.len(), alone.triangles.len());
            assert!(alone.tri_face.iter().all(|f| *f == face) && alone.edges.is_empty());
        }
    }

    /// The heap a mesh holds is every list's capacity times its item's size, and each edge's
    /// polyline and face list on top: the fixture's 3 positions and 3 normals (24 bytes each),
    /// one triangle (12) and its face (4), two edge polylines (3 points) and their two face lists
    /// (3 labels), and 4 edge flags.
    #[test]
    fn heap_bytes_counts_every_list_by_its_capacity() {
        let mesh = fixture();
        let polyline = size_of::<Vec<Vec3>>();
        let labels = size_of::<Vec<u32>>();
        let expected = 6 * 24 + 12 + 4 + (2 * polyline + 3 * 24) + (2 * labels + 3 * 4) + 4;
        assert_eq!(mesh.heap_bytes(), expected);
        let mut roomy = mesh.clone();
        roomy.positions.reserve_exact(100);
        roomy.tangent_edges.reserve_exact(2);
        assert_eq!(
            roomy.heap_bytes(),
            expected + (roomy.positions.capacity() - 3) * 24 + roomy.tangent_edges.capacity(),
            "spare capacity is held too"
        );
        assert_eq!(Mesh::default().heap_bytes(), 0);
    }

    #[test]
    fn face_facets_select_and_place_only_the_requested_face() {
        let mut mesh = fixture();
        mesh.push_triangle([2, 1, 0], 6);
        assert_eq!(
            mesh.face_facets(6, |p| p + Vec3::Z),
            Some(vec![[Vec3::Y + Vec3::Z, Vec3::X + Vec3::Z, Vec3::Z]])
        );
        assert_eq!(mesh.face_facets(5, |p| p), Some(vec![]));
        mesh.push_triangle([0, 1, 3], 6);
        assert!(mesh.face_facets(6, |p| p).is_none());
        assert_eq!(mesh.tri_face.pop(), Some(6));
        assert!(mesh.face_facets(7, |p| p).is_none());
    }

    /// A side two triangles share is listed once, though each triangle has corners of its own
    /// (as a mesh body's display mesh does), and a side of no length is left out.
    #[test]
    fn triangle_sides_lists_each_side_once() {
        let (a, b, c, d) = (Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y);
        let mesh = Mesh {
            positions: vec![a, b, c, a, c, d, a, a, b],
            triangles: vec![[0, 1, 2], [3, 4, 5], [6, 7, 8], [0, 1, 99]],
            ..Mesh::default()
        };
        let sides = mesh.triangle_sides();
        assert_eq!(
            sides.len(),
            5,
            "the square's four sides and its diagonal: {sides:?}"
        );
        assert!(
            sides.iter().any(|s| *s == [c, a] || *s == [a, c]),
            "the shared diagonal"
        );
    }

    #[test]
    fn sharp_edge_style_hides_only_known_tangent_joins_and_keeps_them_pickable() {
        let mut mesh = fixture();
        assert!(mesh.sharp_edge_visible(0), "unclassified boundary");
        assert!(!mesh.sharp_edge_visible(1), "already hidden by smoothness");
        mesh.tangent_edges = vec![true];
        assert!(!mesh.sharp_edge_visible(0));
        assert!(mesh.shaded_edge_visible(0) && mesh.edge_pickable(0));
        assert!(mesh.buffers_within(LIMITS));
        mesh.tangent_edges.extend([false, false]);
        assert!(!mesh.buffers_within(LIMITS));
    }

    #[test]
    fn display_buffer_limits_check_each_count_and_preserve_optional_metadata() {
        let mesh = fixture();
        assert!(mesh.buffers_within(LIMITS));
        for limits in [
            MeshBufferLimits {
                positions: 2,
                ..LIMITS
            },
            MeshBufferLimits {
                triangles: 0,
                ..LIMITS
            },
            MeshBufferLimits { edges: 1, ..LIMITS },
            MeshBufferLimits {
                stations: 2,
                ..LIMITS
            },
            MeshBufferLimits { faces: 7, ..LIMITS },
        ] {
            assert!(!mesh.buffers_within(limits));
        }
        let mut optional = mesh.clone();
        optional.seams.clear();
        optional.smooth_edges.clear();
        optional.sharp_edges.clear();
        optional.edge_faces.clear();
        assert!(optional.buffers_within(LIMITS));
        assert!(Mesh::default().buffers_within(MeshBufferLimits {
            positions: 0,
            triangles: 0,
            edges: 0,
            stations: 0,
            faces: 0,
            unowned_face: None
        }));
        optional.triangles[0] = [0, 0, 0];
        assert!(
            optional.buffers_within(LIMITS),
            "geometric regularity is not a buffer property"
        );
    }

    #[test]
    fn display_buffer_limits_refuse_nonfinite_indices_and_malformed_metadata() {
        for defect in 0..13 {
            let mut mesh = fixture();
            match defect {
                0 => mesh.positions[1].x = f64::NAN,
                1 => mesh.normals[1].y = f64::INFINITY,
                2 => mesh.edges[0][1].z = f64::NEG_INFINITY,
                3 => {
                    mesh.normals.pop();
                }
                4 => mesh.triangles[0][2] = 3,
                5 => {
                    mesh.tri_face.clear();
                }
                6 => mesh.tri_face[0] = 8,
                7 => mesh.seams.extend([false, false]),
                8 => mesh.smooth_edges.push(false),
                9 => mesh.sharp_edges.extend([false, false]),
                10 => mesh.edge_faces.push(vec![]),
                11 => mesh.edge_faces[0].push(6),
                _ => mesh.edge_faces[0][1] = 8,
            }
            assert!(!mesh.buffers_within(LIMITS), "defect {defect}");
        }
    }

    #[test]
    fn display_buffer_limits_require_explicit_whole_surface_label_permission() {
        let mut mesh = fixture();
        mesh.tri_face[0] = u32::MAX;
        mesh.edge_faces[0][1] = u32::MAX;
        assert!(!mesh.buffers_within(LIMITS));
        let permitted = MeshBufferLimits {
            unowned_face: Some(u32::MAX),
            ..LIMITS
        };
        assert!(mesh.buffers_within(permitted));
        mesh.tri_face[0] = 8;
        assert!(!mesh.buffers_within(permitted));
        mesh.tri_face[0] = u32::MAX;
        mesh.edge_faces[0][1] = 8;
        assert!(!mesh.buffers_within(permitted));
    }
}
