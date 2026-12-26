//! A body's display plan as a viewport reads it (docs/design/kernel-layer.md §3, "the mesh
//! shape"): every face's triangulation in its own parameters, the shared edge nodes fixed in 3D,
//! and the surfaces to evaluate it on, so a GPU can evaluate the surfaces itself. Data only: the
//! kernel decides where the nodes go and evaluates its own plan on the CPU; a viewport reads a
//! plan through [`DisplayPlan`] and evaluates the [`PlanSurface`] forms in its shader.
//!
//! A kernel that hands its applications a display plan implements [`DisplayPlan`] for its own
//! plan type, giving its surfaces as borrowed views ([`PlanSurface`]), so no plan is copied to
//! reach the viewport. A kernel without one gives none, and the viewport draws its CPU mesh.

use cad_values::Vec3;

use crate::list;

/// One face's share of a display plan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FacePlan {
    /// The B-rep face (index in the body's face order).
    pub face: u32,
    /// Index into the plan's surfaces ([`DisplayPlan::surface`]); `None` when every position and
    /// normal is given.
    pub surface: Option<u32>,
    /// Parameters of every vertex.
    pub uv: Vec<[f64; 2]>,
    /// Positions of the first `fixed.len()` vertices: the shared edge nodes, used exactly as
    /// they are so the neighbouring face gets bit-identical boundary points.
    pub fixed: Vec<Vec3>,
    /// Normals of every vertex, only for faces without an evaluable surface.
    pub normals: Vec<Vec3>,
    /// The face is reversed against its surface: normals point the other way.
    pub flip: bool,
    /// Counter-clockwise seen from outside (orientation already applied).
    pub triangles: Vec<[u32; 3]>,
    /// The face's boundary nodes at a pole of higher order, with the normal each gets.
    pub poles: Vec<PoleNode>,
}

impl FacePlan {
    /// The rule of node `k` if the plan names it a pole of higher order.
    #[must_use]
    pub fn pole(&self, k: usize) -> Option<PoleRule> {
        self.poles
            .iter()
            .find(|p| p.node as usize == k)
            .map(|p| p.rule)
    }

    /// Triangle `t` is on this face's own nodes (the evaluated mesh keeps only those).
    #[must_use]
    pub fn has_nodes(&self, t: &[u32; 3]) -> bool {
        t.iter().all(|&i| (i as usize) < self.uv.len())
    }
}

/// A boundary node of a face where its surface has no normal, with the normal it gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoleNode {
    /// The node's index in [`FacePlan::uv`].
    pub node: u32,
    /// What its triangles get there.
    pub rule: PoleRule,
}

/// The normal a [`PoleNode`] gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PoleRule {
    /// One copy of the node per incident triangle, with the surface's limit normal along that
    /// triangle's direction into the pole.
    Limit {
        /// The parameter the pole is collapsed along (0: u, 1: v): along it every value is the
        /// pole point.
        along: usize,
        /// How near a pole a point is taken as one: the face's, as the planner classified it.
        reach: f64,
    },
    /// One vertex, with the area-weighted mean of the normals of the face's triangles at the
    /// pole point: the kernel refused the limit.
    Averaged,
}

/// A rational B-spline curve of a display plan, borrowed from the plan: homogeneous control
/// points `[x·w, y·w, z·w, w]`. Outside its domain it continues as the polynomial of the end
/// span.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanCurve<'a> {
    /// The degree.
    pub degree: usize,
    /// The knot vector (`ctrl.len() + degree + 1` knots).
    pub knots: &'a [f64],
    /// The homogeneous control points.
    pub ctrl: &'a [[f64; 4]],
}

/// A surface of a display plan, borrowed from the plan, in the form a GPU evaluator reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlanSurface<'a> {
    /// `origin + u·du + v·dv`.
    Plane {
        /// The point at `(0, 0)`.
        origin: Vec3,
        /// The step per unit `u`.
        du: Vec3,
        /// The step per unit `v`.
        dv: Vec3,
    },
    /// A rational tensor B-spline; control point `(i, j)` is `ctrl[j·count[0] + i]`.
    Nurbs {
        /// The degree along `u` and along `v`.
        degree: [usize; 2],
        /// The knot vectors along `u` and along `v`.
        knots: [&'a [f64]; 2],
        /// The control points along `u` and along `v`.
        count: [usize; 2],
        /// The homogeneous control points `[x·w, y·w, z·w, w]`.
        ctrl: &'a [[f64; 4]],
        /// Whether it closes on itself along each direction.
        closed: [bool; 2],
    },
    /// `profile(u)` turned by the angle `v` (right-handed) about the axis through `origin`
    /// along the unit `axis`, then mapped by the affine `transform` (row-major 3×4); with
    /// `swap` the parameters are exchanged first (the surface is evaluated at `(v, u)`).
    Revolved {
        /// The curve turned.
        profile: PlanCurve<'a>,
        /// A point on the axis.
        origin: Vec3,
        /// The unit axis direction.
        axis: Vec3,
        /// The affine map applied after the turn (row-major 3×4).
        transform: [[f64; 4]; 3],
        /// The parameters are exchanged first.
        swap: bool,
    },
}

/// A rational B-spline curve of a display plan, owned ([`PlanCurve`] is the borrowed view).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Curve {
    /// The degree.
    pub degree: usize,
    /// The knot vector (`ctrl.len() + degree + 1` knots).
    pub knots: Vec<f64>,
    /// The homogeneous control points `[x·w, y·w, z·w, w]`.
    pub ctrl: Vec<[f64; 4]>,
}

impl Curve {
    /// The curve as a borrowed view.
    #[must_use]
    pub fn view(&self) -> PlanCurve<'_> {
        PlanCurve {
            degree: self.degree,
            knots: &self.knots,
            ctrl: &self.ctrl,
        }
    }
}

/// A surface of a display plan, owned ([`PlanSurface`] is the borrowed view); the fields mean
/// what [`PlanSurface`]'s do.
#[derive(Clone, Debug, PartialEq)]
pub enum Surface {
    /// `origin + u·du + v·dv`.
    Plane {
        /// The point at `(0, 0)`.
        origin: Vec3,
        /// The step per unit `u`.
        du: Vec3,
        /// The step per unit `v`.
        dv: Vec3,
    },
    /// A rational tensor B-spline; control point `(i, j)` is `ctrl[j·count[0] + i]`.
    Nurbs {
        /// The degree along `u` and along `v`.
        degree: [usize; 2],
        /// The knot vectors along `u` and along `v`.
        knots: [Vec<f64>; 2],
        /// The control points along `u` and along `v`.
        count: [usize; 2],
        /// The homogeneous control points `[x·w, y·w, z·w, w]`.
        ctrl: Vec<[f64; 4]>,
        /// Whether it closes on itself along each direction.
        closed: [bool; 2],
    },
    /// `profile(u)` turned by the angle `v` about the axis through `origin` along the unit
    /// `axis`, then mapped by `transform` (row-major 3×4); with `swap` the parameters are
    /// exchanged first.
    Revolved {
        /// The curve turned.
        profile: Curve,
        /// A point on the axis.
        origin: Vec3,
        /// The unit axis direction.
        axis: Vec3,
        /// The affine map applied after the turn (row-major 3×4).
        transform: [[f64; 4]; 3],
        /// The parameters are exchanged first.
        swap: bool,
    },
}

impl Surface {
    /// The surface as a borrowed view.
    #[must_use]
    pub fn view(&self) -> PlanSurface<'_> {
        match self {
            Self::Plane { origin, du, dv } => PlanSurface::Plane {
                origin: *origin,
                du: *du,
                dv: *dv,
            },
            Self::Nurbs {
                degree,
                knots,
                count,
                ctrl,
                closed,
            } => PlanSurface::Nurbs {
                degree: *degree,
                knots: [&knots[0], &knots[1]],
                count: *count,
                ctrl,
                closed: *closed,
            },
            Self::Revolved {
                profile,
                origin,
                axis,
                transform,
                swap,
            } => PlanSurface::Revolved {
                profile: profile.view(),
                origin: *origin,
                axis: *axis,
                transform: *transform,
                swap: *swap,
            },
        }
    }
}

/// A body's display tessellation as plain data: every face's triangulation in its own
/// parameters, the surfaces to evaluate it on, and the shared edge nodes. The kernel plans and
/// evaluates it; an application holds it, hands it back to the kernel and reads it through
/// [`DisplayPlan`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TessPlan {
    /// The faces' surfaces.
    pub surfaces: Vec<Surface>,
    /// Each face's share of the plan, in the body's face order.
    pub faces: Vec<FacePlan>,
    /// B-rep edges as polylines (the shared edge nodes), in the body's edge order.
    pub edges: Vec<Vec<Vec3>>,
    /// Per edge: the faces it bounds.
    pub edge_faces: Vec<Vec<u32>>,
}

impl TessPlan {
    /// The bytes this plan holds on the heap: every list by its capacity, and each face's
    /// parameters, nodes and triangles, each surface's knots and control points and each edge's
    /// polyline and face list. The plan itself (`size_of::<TessPlan>()`) is not included: it sits
    /// where its owner keeps it. For a cache with a byte budget, as `Brep::heap_bytes` is for a
    /// record.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        let surfaces = self.surfaces.iter().fold(list(&self.surfaces), |n, s| {
            n.saturating_add(s.heap_bytes())
        });
        let faces = self.faces.iter().fold(list(&self.faces), |n, f| {
            n.saturating_add(list(&f.uv))
                .saturating_add(list(&f.fixed))
                .saturating_add(list(&f.normals))
                .saturating_add(list(&f.triangles))
                .saturating_add(list(&f.poles))
        });
        let edges = self
            .edges
            .iter()
            .fold(list(&self.edges), |n, e| n.saturating_add(list(e)));
        let edge_faces = self
            .edge_faces
            .iter()
            .fold(list(&self.edge_faces), |n, f| n.saturating_add(list(f)));
        surfaces
            .saturating_add(faces)
            .saturating_add(edges)
            .saturating_add(edge_faces)
    }
}

impl Surface {
    /// The bytes this surface holds on the heap: a spline's knots and control points.
    fn heap_bytes(&self) -> usize {
        match self {
            Self::Plane { .. } => 0,
            Self::Nurbs { knots, ctrl, .. } => list(&knots[0])
                .saturating_add(list(&knots[1]))
                .saturating_add(list(ctrl)),
            Self::Revolved { profile, .. } => {
                list(&profile.knots).saturating_add(list(&profile.ctrl))
            }
        }
    }
}

impl DisplayPlan for TessPlan {
    fn surface_count(&self) -> usize {
        self.surfaces.len()
    }
    fn surface(&self, i: usize) -> Option<PlanSurface<'_>> {
        self.surfaces.get(i).map(Surface::view)
    }
    fn faces(&self) -> &[FacePlan] {
        &self.faces
    }
    fn edges(&self) -> &[Vec<Vec3>] {
        &self.edges
    }
    fn edge_faces(&self) -> &[Vec<u32>] {
        &self.edge_faces
    }
}

/// A body's display plan as a viewport reads it: its surfaces, each face's share, and its edges.
/// The kernel's own plan type implements it, so a viewport names no kernel type to draw it.
pub trait DisplayPlan: Send + Sync + std::fmt::Debug {
    /// How many surfaces the plan has ([`FacePlan::surface`] indexes them).
    fn surface_count(&self) -> usize;
    /// Surface `i`, `None` past the last.
    fn surface(&self, i: usize) -> Option<PlanSurface<'_>>;
    /// Each face's share of the plan, in the body's face order.
    fn faces(&self) -> &[FacePlan];
    /// B-rep edges as polylines (the shared edge nodes), in the body's edge order.
    fn edges(&self) -> &[Vec<Vec3>];
    /// Per edge: the faces it bounds.
    fn edge_faces(&self) -> &[Vec<u32>];
    /// Every face's vertices, counted.
    fn vertex_count(&self) -> usize {
        self.faces().iter().map(|f| f.uv.len()).sum()
    }
    /// Which of the body's `faces` faces have triangles in the plan's mesh, without
    /// evaluating it.
    fn faces_with_triangles(&self, faces: usize) -> Vec<bool> {
        let mut has = vec![false; faces];
        for f in self.faces() {
            if f.triangles.iter().any(|t| f.has_nodes(t))
                && let Some(h) = has.get_mut(f.face as usize)
            {
                *h = true;
            }
        }
        has
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The heap a plan holds: each face's parameters, fixed nodes, normals, triangles and poles,
    /// each spline surface's knots and control points, and each edge's polyline and face list,
    /// every list by its capacity.
    #[test]
    fn heap_bytes_counts_faces_surfaces_and_edges() {
        let face = FacePlan {
            face: 0,
            surface: Some(1),
            uv: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            fixed: vec![Vec3::ZERO],
            normals: Vec::new(),
            flip: false,
            triangles: vec![[0, 1, 2]],
            poles: Vec::new(),
        };
        let nurbs = Surface::Nurbs {
            degree: [1, 1],
            knots: [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
            count: [2, 2],
            ctrl: vec![[0.0, 0.0, 0.0, 1.0]; 4],
            closed: [false, false],
        };
        let plane = Surface::Plane {
            origin: Vec3::ZERO,
            du: Vec3::X,
            dv: Vec3::Y,
        };
        let plan = TessPlan {
            surfaces: vec![plane, nurbs],
            faces: vec![face],
            edges: vec![vec![Vec3::ZERO, Vec3::X]],
            edge_faces: vec![vec![0]],
        };
        let surfaces = 2 * size_of::<Surface>() + 8 * 8 + 4 * 32;
        let faces = size_of::<FacePlan>() + 3 * 16 + 24 + 12;
        let edges = size_of::<Vec<Vec3>>() + 2 * 24 + size_of::<Vec<u32>>() + 4;
        assert_eq!(plan.heap_bytes(), surfaces + faces + edges);
        assert_eq!(TessPlan::default().heap_bytes(), 0);
    }

    /// A plan of one plane face, as a kernel's own plan type would give it.
    #[derive(Debug)]
    struct OnePlane {
        faces: Vec<FacePlan>,
    }

    impl DisplayPlan for OnePlane {
        fn surface_count(&self) -> usize {
            1
        }
        fn surface(&self, i: usize) -> Option<PlanSurface<'_>> {
            (i == 0).then_some(PlanSurface::Plane {
                origin: Vec3::ZERO,
                du: Vec3::X,
                dv: Vec3::Y,
            })
        }
        fn faces(&self) -> &[FacePlan] {
            &self.faces
        }
        fn edges(&self) -> &[Vec<Vec3>] {
            &[]
        }
        fn edge_faces(&self) -> &[Vec<u32>] {
            &[]
        }
    }

    #[test]
    fn a_plan_is_read_through_the_trait() {
        let face = FacePlan {
            surface: Some(0),
            uv: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            triangles: vec![[0, 1, 2], [0, 1, 3]],
            poles: vec![PoleNode {
                node: 2,
                rule: PoleRule::Averaged,
            }],
            ..FacePlan::default()
        };
        let plan: &dyn DisplayPlan = &OnePlane { faces: vec![face] };
        assert_eq!(plan.vertex_count(), 3);
        assert_eq!(plan.surface_count(), 1);
        assert!(matches!(plan.surface(0), Some(PlanSurface::Plane { .. })));
        assert_eq!(plan.surface(1), None);
        let f = &plan.faces()[0];
        assert_eq!(f.pole(2), Some(PoleRule::Averaged));
        assert_eq!(f.pole(0), None);
        assert!(f.has_nodes(&[0, 1, 2]));
        assert!(!f.has_nodes(&[0, 1, 3]));
    }
}
