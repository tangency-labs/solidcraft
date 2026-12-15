//! # solidcore-tess
//!
//! Geometry made drawable (docs/layers.md §1): the one mesher of solidcore and the applications
//! built on it. Each face of a B-rep record ([`solidcore_record::brep::Brep`]) is triangulated in
//! its own (u, v), every edge sampled once so neighbouring faces share their boundary points
//! exactly, and handed over as a [`TessPlan`]: the parameters and triangles of every face with
//! the surfaces to evaluate them on, in the kernel evaluator's form ([`solidcore::eval`]). The
//! CPU evaluates a plan into a [`Mesh`] ([`TessPlan::evaluate`]); a GPU evaluates the same plan
//! in a compute shader.
//!
//! - [`plan`]: the face planner and its display entry point, at a [`MeshTolerance`];
//! - [`mesh()`]: the mesh path, not for display: every face by constrained Delaunay with lattice
//!   seeds and Ruppert shaping to a [`MeshSpec`], for mesh bodies, mesh export and analysis
//!   meshers, slow by design; [`TessPlan::welded`] joins its faces at their shared vertices;
//! - [`TessPlan`], [`FacePlan`]: the plan, and [`TessPlan::transformed`] for a placed copy;
//! - [`Mesh`]: an indexed triangle mesh with its edge polylines and their display flags;
//! - [`curve_points`]: a free curve's points at a [`MeshTolerance`], by the edge rules;
//! - [`simplify`]: display levels of detail of a large mesh;
//! - [`preview`]: a bounded coarse mesh of a decoded body;
//! - [`eval`]: the plan evaluator's basis, partials and parameters, for clients that evaluate a
//!   plan's forms themselves.
//! - [`ray`]: bounded ray proofs against a record's faces, which face a ray meets first,
//!   certified (picking on the drawn faces);
//! - [`weld_symbol`]: a welding symbol's contour mark and V groove depth, the kernel's
//!   (`solidcraft_feature_weld::weld_symbol`) on the record's plane types.
//!
//! A display mesh decides nothing a model depends on: it is drawn, never measured.
//!
//! Library code never panics, unwraps or indexes on input-derived data: a face the planner
//! cannot mesh is named in its [`PlanStats`], and the rest of the body is meshed.

mod curve;
pub mod eval;
#[cfg(test)]
mod fixtures;
// The mesher's map hasher, cad-geom's (it came from `simplify`'s welding index, which is cad-geom's).
use cad_geom::hash;
mod iso;
mod mesh;
// SolidCraft's mesher, moved here (RFC 0003, item 1.1) and kept in SolidCraft's formatting so it
// reads the same as its history.
#[rustfmt::skip]
mod mesher;
mod par;
mod plan;
mod pole;
pub mod preview;
// Moved from SolidCraft's kernel services and kept in SolidCraft's formatting, as `mesher` is.
#[rustfmt::skip]
pub mod ray;
mod ring;
/// Display levels of detail of a large mesh: cad-geom's ([`cad_geom::simplify`]), under its old path.
pub use cad_geom::simplify;
mod spec;
mod stats;
mod tolerance;
mod vec;

pub use curve::curve_points;
pub use iso::MAX_ISOPARMS;
pub use iso::isoparms;
pub use mesh::Mesh;
pub use mesh::MeshBufferLimits;
pub use mesh::faceted;
pub use mesh::subdivide_flat_edges;
pub use mesher::MAX_ANGLE_BOUNDARY;
pub use mesher::guided::DisplayGuide;
pub use mesher::guided::DisplayGuidePoint;
pub use mesher::guided::GuidedMesh;
pub use mesher::guided::mesh_with_guides;
pub use mesher::plan;
pub use par::guarded;
pub use plan::FacePlan;
pub use plan::TessPlan;
pub use pole::AveragedPole;
pub use pole::PoleNode;
pub use pole::PoleRule;
pub use spec::MAX_MESH_MIN_ANGLE;
pub use spec::MESH_MIN_ANGLE;
pub use spec::MeshSpec;
pub use spec::PlanarFaces;
pub use spec::WeldedMesh;
pub use spec::mesh;
pub use spec::mesh_with_planar;
pub use spec::{CurvedFaces, FaceModes};
pub use stats::Cap;
pub use stats::CappedEdge;
pub use stats::EdgeCap;
pub use stats::OverTolerance;
pub use stats::PlanStats;
pub use stats::RefusedEdge;
pub use stats::RefusedFace;
pub use stats::ShapeLimit;
pub use stats::Unshaped;
pub use tolerance::DISPLAY_ANGLE;
pub use tolerance::MeshTolerance;

/// The plan evaluator's curve and surface forms a [`TessPlan`] holds (its `surfaces`), so a
/// client that builds or reads a plan names them through this crate, not the kernel's.
pub use solidcore::eval::plan::EvalCurve;
pub use solidcore::eval::plan::EvalSurface;
pub use solidcore::eval::plan::SurfaceJet;
pub use solidcore::eval::plan::nurbs_derivs;
/// The vector conversions between the record and the evaluator that plan surfaces are built with.
pub use solidcore_convert::record_vec3;
pub use solidcore_convert::vec3;

/// Why a body could not be planned. The messages are the ones the mesher has always reported.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum TessError {
    /// The record is malformed where the mesher reads it.
    #[error("invalid input: {0}")]
    Invalid(String),
    /// The mesher could not plan it (a face, an edge, a kind not supported yet).
    #[error("the operation failed: {0}")]
    Failed(String),
    /// A panic inside the mesher, caught there.
    #[error("kernel internal error: {0}")]
    Internal(String),
    /// A mesh with more vertices than a `u32` index names ([`TessPlan::welded`]): `vertices`
    /// is the count it had reached when the next one could not be numbered, past `u32::MAX`.
    #[error(
        "the mesh has more than {} vertices, more than a 32-bit index can name (reached {vertices})",
        u32::MAX
    )]
    TooManyVertices {
        /// The vertices numbered or asked for so far (more than `u32::MAX`).
        vertices: usize,
    },
}

/// The mesher's result.
pub type Result<T> = std::result::Result<T, TessError>;

/// A planar fill for display: its vertices and its counter-clockwise triangles.
pub type PlanarFill = (Vec<[f64; 2]>, Vec<[u32; 3]>);

/// Triangulate closed planar boundary loops for display, preserving their holes.
/// The first loop is the outer boundary; remaining loops are holes. The returned
/// vertices are in the same coordinates as the input.
/// # Errors
/// A boundary with fewer than three finite points, more points than the limit, or loops the
/// triangulator cannot fill.
pub fn triangulate_planar(loops: &[Vec<[f64; 2]>]) -> Result<PlanarFill> {
    par::guard("planar triangulation", || {
        if loops.is_empty() {
            return Err(TessError::Invalid(
                "a planar region needs an outer boundary".into(),
            ));
        }
        let mut points = Vec::new();
        let mut ranges = Vec::new();
        for boundary in loops {
            let boundary = if boundary.first() == boundary.last() && boundary.len() > 1 {
                boundary
                    .get(..boundary.len() - 1)
                    .ok_or_else(|| TessError::Invalid("invalid planar boundary".into()))?
            } else {
                boundary.as_slice()
            };
            if boundary.len() < 3 || boundary.iter().flatten().any(|value| !value.is_finite()) {
                return Err(TessError::Invalid(
                    "a planar boundary needs at least three finite points".into(),
                ));
            }
            let start = points.len();
            if boundary.len() > 500_000 - start {
                return Err(TessError::Invalid(
                    "planar boundary exceeds the point limit".into(),
                ));
            }
            points.extend_from_slice(boundary);
            ranges.push(start..points.len());
        }
        let fill = mesher::cdt::Fill {
            seeds: &[],
            refine: None,
            shape: false,
            lenient: false,
            flat: None,
        };
        let (extra, triangles) = mesher::cdt::triangulate_clipped(&points, &ranges, fill)
            .ok_or_else(|| {
                TessError::Invalid("planar boundaries could not be triangulated".into())
            })?;
        points.extend(extra);
        Ok((points, triangles))
    })
}

/// Triangulate the union of planar regions for display, preserving their holes. Each region is
/// its boundary loops (the largest is taken as its outline, the rest as its holes); regions that
/// overlap or abut come back as one surface, with no seam where they meet. The returned vertices
/// are in the same coordinates as the input.
/// # Errors
/// A region without an outline, a boundary with fewer than three finite points, more points than
/// the limit, or loops the triangulator cannot fill.
pub fn triangulate_union(regions: &[Vec<Vec<[f64; 2]>>]) -> Result<PlanarFill> {
    par::guard("planar union", || {
        if regions.is_empty() {
            return Err(TessError::Invalid(
                "a planar union needs at least one region".into(),
            ));
        }
        let mut points: Vec<[f64; 2]> = Vec::new();
        let mut loops: Vec<std::ops::Range<usize>> = Vec::new();
        let mut region_of: Vec<usize> = Vec::new();
        for (index, region) in regions.iter().enumerate() {
            let mut named = 0usize;
            for boundary in region {
                let boundary = if boundary.first() == boundary.last() && boundary.len() > 1 {
                    boundary
                        .get(..boundary.len() - 1)
                        .ok_or_else(|| TessError::Invalid("invalid planar boundary".into()))?
                } else {
                    boundary.as_slice()
                };
                if boundary.len() < 3 || boundary.iter().flatten().any(|value| !value.is_finite()) {
                    return Err(TessError::Invalid(
                        "a planar boundary needs at least three finite points".into(),
                    ));
                }
                let start = points.len();
                if boundary.len() > 500_000 - start {
                    return Err(TessError::Invalid(
                        "planar boundary exceeds the point limit".into(),
                    ));
                }
                points.extend_from_slice(boundary);
                loops.push(start..points.len());
                region_of.push(index);
                named += 1;
            }
            if named == 0 {
                return Err(TessError::Invalid(
                    "a planar region needs an outline".into(),
                ));
            }
        }
        let (extra, triangles) = mesher::cdt::triangulate_union(&points, &loops, &region_of)
            .ok_or_else(|| {
                TessError::Invalid("planar boundaries could not be triangulated".into())
            })?;
        points.extend(extra);
        Ok((points, triangles))
    })
}

/// Why the kernel's evaluator refused a curve or surface, in the words the mesher reports.
pub(crate) fn eval_message(e: solidcore::eval::EvalError) -> String {
    match e {
        solidcore::eval::EvalError::Unsupported(what) => format!("not supported yet: {what}"),
        solidcore::eval::EvalError::Invalid(what)
        | solidcore::eval::EvalError::TooLarge(what)
        | solidcore::eval::EvalError::Unevaluable(what)
        | solidcore::eval::EvalError::Degenerate(what)
        | solidcore::eval::EvalError::OffRange(what) => what,
    }
}

#[cfg(test)]
mod reexport_tests {
    use cad_geom::feature_simplify::{FaceChains, FaceMesh};
    use solidcore_record::Vec3;

    #[test]
    fn planar_region_triangulation_keeps_holes() {
        let loops = vec![
            vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            vec![[3.0, 3.0], [3.0, 7.0], [7.0, 7.0], [7.0, 3.0]],
        ];
        let (points, triangles) = crate::triangulate_planar(&loops).unwrap();
        let area: f64 = triangles
            .iter()
            .map(|triangle| {
                let [a, b, c] = triangle.map(|index| points[index as usize]);
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) * 0.5
            })
            .sum();
        assert!((area - 84.0).abs() < 1e-9, "{area}");
    }

    #[test]
    fn planar_region_triangulation_clips_crossing_and_overlapping_holes() {
        let loops = vec![
            vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
            vec![[8.0, 2.0], [12.0, 2.0], [12.0, 6.0], [8.0, 6.0]],
            vec![[9.0, 4.0], [11.0, 4.0], [11.0, 8.0], [9.0, 8.0]],
        ];
        let (points, triangles) = crate::triangulate_planar(&loops).unwrap();
        let area: f64 = triangles
            .iter()
            .map(|triangle| {
                let [a, b, c] = triangle.map(|index| points[index as usize]);
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) * 0.5
            })
            .sum();
        assert!((area - 90.0).abs() < 1e-9, "{area}");
    }

    /// A plan's surfaces, read through this crate's names alone.
    fn surfaces(plan: &crate::TessPlan) -> &[crate::EvalSurface] {
        &plan.surfaces
    }

    #[test]
    fn a_plans_surfaces_are_built_and_read_through_this_crate() {
        let plane = crate::EvalSurface::Plane {
            origin: Vec3::new(1.0, 2.0, 3.0),
            du: Vec3::new(1.0, 0.0, 0.0),
            dv: Vec3::new(0.0, 1.0, 0.0),
        };
        let crate::EvalSurface::Plane { origin, .. } = &plane else {
            panic!("{plane:?}")
        };
        assert_eq!(*origin, Vec3::new(1.0, 2.0, 3.0));
        let plan = crate::TessPlan {
            surfaces: vec![plane.clone()],
            ..Default::default()
        };
        assert_eq!(surfaces(&plan), [plane]);
    }

    /// A closed mesh made of single triangles with a vertex each (so welding has work to do),
    /// the way a display mesh of many faces looks.
    #[derive(Default)]
    struct Solid {
        positions: Vec<Vec3>,
        triangles: Vec<[u32; 3]>,
        tri_face: Vec<u32>,
    }

    type Pt = [f64; 3];

    impl Solid {
        fn tri(&mut self, face: u32, a: Pt, b: Pt, c: Pt) {
            let base = self.positions.len() as u32;
            self.positions
                .extend([a, b, c].map(|p| Vec3::new(p[0], p[1], p[2])));
            self.triangles.push([base, base + 1, base + 2]);
            self.tri_face.push(face);
        }

        /// A rectangle of `nu` by `nv` cells (each two triangles) from `o`, steps `u` and `v`
        /// (`u x v` points out of the solid), minus the cells `skip` names.
        fn patch(
            &mut self,
            face: u32,
            o: Pt,
            u: Pt,
            v: Pt,
            nu: usize,
            nv: usize,
            skip: &dyn Fn(usize, usize) -> bool,
        ) {
            let at = |i: usize, j: usize| -> Pt {
                let (i, j) = (i as f64, j as f64);
                [
                    o[0] + u[0] * i + v[0] * j,
                    o[1] + u[1] * i + v[1] * j,
                    o[2] + u[2] * i + v[2] * j,
                ]
            };
            for i in 0..nu {
                for j in 0..nv {
                    if skip(i, j) {
                        continue;
                    }
                    let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                    self.tri(face, a, b, c);
                    self.tri(face, a, c, d);
                }
            }
        }

        fn mesh(&self) -> FaceMesh<'_> {
            FaceMesh {
                positions: &self.positions,
                triangles: &self.triangles,
                tri_face: &self.tri_face,
            }
        }
    }

    const S: f64 = 0.25;

    /// A 3 x 3 x 1 plate meshed in cells of 0.25 (many collinear points along every outline) with
    /// a rectangular pocket 0.5 deep cut from its top: the cells `i0..i1` by `j0..j1` of the top.
    /// Faces: 0 bottom, 1 top (with the pocket as a hole), 2 to 5 sides, 6 to 9 pocket walls,
    /// 10 pocket floor. Volume 9 less the pocket's.
    fn plate(i0: usize, i1: usize, j0: usize, j1: usize) -> Solid {
        let mut m = Solid::default();
        let none = |_: usize, _: usize| false;
        let (x0, x1, y0, y1) = (i0 as f64 * S, i1 as f64 * S, j0 as f64 * S, j1 as f64 * S);
        let zf = 1.0 - 2.0 * S;
        m.patch(0, [0.0; 3], [0.0, S, 0.0], [S, 0.0, 0.0], 12, 12, &none);
        m.patch(
            1,
            [0.0, 0.0, 1.0],
            [S, 0.0, 0.0],
            [0.0, S, 0.0],
            12,
            12,
            &|i, j| (i0..i1).contains(&i) && (j0..j1).contains(&j),
        );
        m.patch(2, [0.0; 3], [0.0, 0.0, S], [0.0, S, 0.0], 4, 12, &none);
        m.patch(
            3,
            [3.0, 0.0, 0.0],
            [0.0, S, 0.0],
            [0.0, 0.0, S],
            12,
            4,
            &none,
        );
        m.patch(4, [0.0; 3], [S, 0.0, 0.0], [0.0, 0.0, S], 12, 4, &none);
        m.patch(
            5,
            [0.0, 3.0, 0.0],
            [0.0, 0.0, S],
            [S, 0.0, 0.0],
            4,
            12,
            &none,
        );
        m.patch(
            6,
            [x0, y0, zf],
            [0.0, S, 0.0],
            [0.0, 0.0, S],
            j1 - j0,
            2,
            &none,
        );
        m.patch(
            7,
            [x1, y0, zf],
            [0.0, 0.0, S],
            [0.0, S, 0.0],
            2,
            j1 - j0,
            &none,
        );
        m.patch(
            8,
            [x0, y0, zf],
            [0.0, 0.0, S],
            [S, 0.0, 0.0],
            2,
            i1 - i0,
            &none,
        );
        m.patch(
            9,
            [x0, y1, zf],
            [S, 0.0, 0.0],
            [0.0, 0.0, S],
            i1 - i0,
            2,
            &none,
        );
        m.patch(
            10,
            [x0, y0, zf],
            [S, 0.0, 0.0],
            [0.0, S, 0.0],
            i1 - i0,
            j1 - j0,
            &none,
        );
        m
    }

    /// An eight-sided prism (radius about 2, height 3) whose rims have `k` points along each
    /// side: faces 0 bottom, 1 top, 2 the side, one curved-looking wall of two rows.
    fn prism(k: usize) -> Solid {
        let corners: [[f64; 2]; 8] = [
            [2.0, 1.0],
            [1.0, 2.0],
            [-1.0, 2.0],
            [-2.0, 1.0],
            [-2.0, -1.0],
            [-1.0, -2.0],
            [1.0, -2.0],
            [2.0, -1.0],
        ];
        let n = corners.len() * k;
        let rim = |i: usize, z: f64| -> Pt {
            let (a, b) = (corners[(i / k) % 8], corners[(i / k + 1) % 8]);
            let t = (i % k) as f64 / k as f64;
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, z]
        };
        let mut m = Solid::default();
        for i in 0..n {
            m.tri(0, [0.0, 0.0, 0.0], rim(i + 1, 0.0), rim(i, 0.0));
            m.tri(1, [0.0, 0.0, 3.0], rim(i, 3.0), rim(i + 1, 3.0));
            m.tri(2, rim(i, 0.0), rim(i + 1, 0.0), rim(i + 1, 3.0));
            m.tri(2, rim(i, 0.0), rim(i + 1, 3.0), rim(i, 3.0));
        }
        m
    }

    fn volume(positions: &[Vec3], triangles: &[[u32; 3]]) -> f64 {
        triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| positions[i as usize]);
                let cross = [
                    b.y * c.z - b.z * c.y,
                    b.z * c.x - b.x * c.z,
                    b.x * c.y - b.y * c.x,
                ];
                (a.x * cross[0] + a.y * cross[1] + a.z * cross[2]) / 6.0
            })
            .sum()
    }

    fn area_of(positions: &[Vec3], triangles: &[[u32; 3]], tri_face: &[u32], face: u32) -> f64 {
        triangles
            .iter()
            .zip(tri_face)
            .filter(|(_, f)| **f == face)
            .map(|(t, _)| {
                let [a, b, c] = t.map(|i| positions[i as usize]);
                let (u, v) = (
                    (b.x - a.x, b.y - a.y, b.z - a.z),
                    (c.x - a.x, c.y - a.y, c.z - a.z),
                );
                let n = (
                    u.1 * v.2 - u.2 * v.1,
                    u.2 * v.0 - u.0 * v.2,
                    u.0 * v.1 - u.1 * v.0,
                );
                (n.0 * n.0 + n.1 * n.1 + n.2 * n.2).sqrt() / 2.0
            })
            .sum()
    }

    /// The largest cosine of any triangle's angle: 1 is a sliver.
    fn widest_angle_cosine(positions: &[Vec3], triangles: &[[u32; 3]]) -> f64 {
        let mut worst = -1.0_f64;
        for t in triangles {
            let [p0, p1, p2] = t.map(|i| positions[i as usize]);
            for (o, a, b) in [(p0, p1, p2), (p1, p2, p0), (p2, p0, p1)] {
                let (u, v) = (
                    (a.x - o.x, a.y - o.y, a.z - o.z),
                    (b.x - o.x, b.y - o.y, b.z - o.z),
                );
                let dot = u.0 * v.0 + u.1 * v.1 + u.2 * v.2;
                let lengths = ((u.0 * u.0 + u.1 * u.1 + u.2 * u.2)
                    * (v.0 * v.0 + v.1 * v.1 + v.2 * v.2))
                    .sqrt();
                worst = worst.max(dot / lengths);
            }
        }
        worst
    }

    fn fill(loops: &[Vec<[f64; 2]>]) -> Option<crate::PlanarFill> {
        crate::triangulate_planar(loops).ok()
    }

    fn unknown(_face: u32) -> Option<bool> {
        None
    }

    fn thin(solid: &Solid, tolerance: f64) -> Option<cad_geom::feature_simplify::Simplified> {
        FaceChains::new(&solid.mesh())?.simplify(tolerance, &unknown, &fill)
    }

    /// The plate has 1,024 triangles, almost all of them collinear fans and over-triangulated
    /// flat faces; with nothing moved it keeps 28: two for each flat face, eight for the top.
    /// The surface is the same: its volume, each face's area, its pocket's corners and its
    /// winding (the outward volume stays positive and every edge is shared once each way).
    #[test]
    fn collinear_points_go_and_flat_faces_are_triangulated_again_with_their_holes() {
        let solid = plate(4, 8, 4, 8);
        assert_eq!(solid.triangles.len(), 1024);
        let out = thin(&solid, 0.0).expect("a closed plate thins");
        assert_eq!(
            out.triangles.len(),
            28,
            "two per flat face, eight for the top with its pocket"
        );
        assert!(
            out.deviation < 1e-9,
            "only collinear points went: {}",
            out.deviation
        );
        let faces: std::collections::BTreeSet<u32> = out.tri_face.iter().copied().collect();
        assert_eq!(faces.len(), 11, "every face is kept");
        let v = volume(&out.positions, &out.triangles);
        assert!(
            (v - 8.5).abs() < 1e-9,
            "outward volume 9 less the pocket's 0.5: {v}"
        );
        for (face, area) in [(0, 9.0), (1, 8.0), (2, 3.0), (10, 1.0), (6, 0.5)] {
            let got = area_of(&out.positions, &out.triangles, &out.tri_face, face);
            assert!((got - area).abs() < 1e-9, "face {face}: {got} not {area}");
        }
        // The pocket's four rim corners are still vertices (junctions always stay).
        for corner in [
            [1.0, 1.0, 1.0],
            [2.0, 1.0, 1.0],
            [2.0, 2.0, 1.0],
            [1.0, 2.0, 1.0],
        ] {
            assert!(
                out.positions.iter().any(|p| [p.x, p.y, p.z] == corner),
                "{corner:?} stays"
            );
        }
        // The triangles the top gets are not slivers: no angle within 10 degrees of flat.
        let top: Vec<[u32; 3]> = out
            .triangles
            .iter()
            .zip(&out.tri_face)
            .filter(|(_, f)| **f == 1)
            .map(|(t, _)| *t)
            .collect();
        assert_eq!(top.len(), 8);
        let cos = widest_angle_cosine(&out.positions, &top);
        assert!(cos < 0.9848, "an angle of cosine {cos} is a sliver");
        let again = widest_angle_cosine(&out.positions, &out.triangles);
        assert!(
            again < 0.9999,
            "no triangle of the plate is a sliver: {again}"
        );
    }

    /// A tolerance bigger than the cell moves no junction and still closes the surface; an
    /// outline off its straight line is kept when the tolerance is under how far.
    #[test]
    fn a_tolerance_keeps_junctions_and_a_bump_under_it_goes_while_one_over_it_stays() {
        let solid = plate(4, 8, 4, 8);
        let coarse = thin(&solid, 0.3).expect("thins");
        assert_eq!(coarse.triangles.len(), 28);
        for corner in [
            [0.0, 0.0, 1.0],
            [3.0, 3.0, 1.0],
            [1.0, 1.0, 0.5],
            [2.0, 2.0, 0.5],
        ] {
            assert!(
                coarse.positions.iter().any(|p| [p.x, p.y, p.z] == corner),
                "{corner:?} is a junction"
            );
        }
        let line = |bump: f64| -> Vec<Vec3> {
            (0..=8)
                .map(|i| Vec3::new(f64::from(i), if i == 4 { bump } else { 0.0 }, 0.0))
                .collect()
        };
        let small = cad_geom::feature_simplify::simplify_polyline(&line(0.01), 0.15);
        assert_eq!(
            small.len(),
            2,
            "a bump of 0.01 under a tolerance of 0.15 goes, the ends stay"
        );
        let big = cad_geom::feature_simplify::simplify_polyline(&line(0.2), 0.15);
        assert_eq!(big.len(), 3, "a bump of 0.2 stays, with the ends");
        assert_eq!(big[1], Vec3::new(4.0, 0.2, 0.0));
        let ring: Vec<Vec3> = [
            [0.0, 0.0],
            [1.0, 0.0],
            [2.0, 0.0],
            [2.0, 2.0],
            [0.0, 2.0],
            [0.0, 0.0],
        ]
        .iter()
        .map(|p| Vec3::new(p[0], p[1], 0.0))
        .collect();
        let closed = cad_geom::feature_simplify::simplify_polyline(&ring, 0.01);
        assert_eq!(
            closed.len(),
            5,
            "a closed outline keeps its corners and loses the point between two on a side"
        );
        assert_eq!(closed.first(), closed.last());
    }

    /// A wall of two rows (the side of an eight-sided prism, one face) is rebuilt as a strip
    /// between its thinned rims: 16 triangles for 8 sides, whatever the rims' points.
    #[test]
    fn a_two_row_wall_is_rebuilt_as_a_strip_between_its_thinned_rims() {
        let solid = prism(5);
        assert_eq!(solid.triangles.len(), 8 * 5 * 4);
        let out = thin(&solid, 0.0).expect("a closed prism thins");
        assert_eq!(
            out.triangles.len(),
            6 + 6 + 16,
            "two fans of six, the wall's 16"
        );
        let wall = out.tri_face.iter().filter(|f| **f == 2).count();
        assert_eq!(wall, 16);
        let v = volume(&out.positions, &out.triangles);
        let was = volume(&solid.positions, &solid.triangles);
        assert!(
            (v - was).abs() < 1e-9,
            "{v} against {was}: the same solid, wound the same way"
        );
        assert!(v > 0.0, "outward");
        let (a, b) = (
            area_of(&out.positions, &out.triangles, &out.tri_face, 2),
            area_of(&solid.positions, &solid.triangles, &solid.tri_face, 2),
        );
        assert!((a - b).abs() < 1e-9, "the wall's area is {a}, was {b}");
    }

    /// Two loops of a face that are closer than twice the tolerance keep that face as it is (with
    /// the chains round it); at a tolerance under half the gap the face is thinned.
    #[test]
    fn a_tolerance_over_half_the_gap_between_loops_leaves_the_face_alone() {
        // The pocket's wall is 0.25 from the plate's edge.
        let solid = plate(1, 5, 4, 8);
        let top_of = |out: &cad_geom::feature_simplify::Simplified| {
            out.tri_face.iter().filter(|f| **f == 1).count()
        };
        let small = thin(&solid, 0.05).expect("thins");
        assert_eq!(
            top_of(&small),
            8,
            "twice 0.05 is under the gap of 0.25: the top is thinned"
        );
        let big = thin(&solid, 0.2).expect("thins, with that face left");
        assert!(
            top_of(&big) > 8,
            "twice 0.2 is over the gap: the top keeps its own triangles ({})",
            top_of(&big)
        );
        assert_eq!(
            top_of(&big),
            solid.tri_face.iter().filter(|f| **f == 1).count()
        );
        let v = volume(&big.positions, &big.triangles);
        assert!(
            (v - volume(&solid.positions, &solid.triangles)).abs() < 1e-9,
            "still the same closed solid"
        );
    }

    /// A mesh that is not closed, or has a point that is not a number, is not thinned.
    #[test]
    fn a_mesh_that_is_open_or_not_finite_is_left_alone() {
        let mut open = plate(4, 8, 4, 8);
        open.triangles.pop();
        open.tri_face.pop();
        assert!(FaceChains::new(&open.mesh()).is_none());
        let mut nan = plate(4, 8, 4, 8);
        nan.positions[0] = Vec3::new(f64::NAN, 0.0, 0.0);
        assert!(FaceChains::new(&nan.mesh()).is_none());
        assert!(FaceChains::new(&Solid::default().mesh()).is_none());
        assert!(thin(&plate(4, 8, 4, 8), f64::NAN).is_none());
    }
}
