//! A body's display tessellation, ready to evaluate: every face's triangulation in its own
//! parameters, with the surfaces to evaluate it on in the kernel's plan-evaluator form
//! ([`solidcore::eval::plan`]). The CPU evaluates it ([`TessPlan::evaluate`]); a GPU evaluates
//! the same plan in a compute shader.

use solidcore::eval::plan::EvalSurface;
use solidcore_record::Vec3;

use crate::Mesh;

/// One face's share of a [`TessPlan`]: data a viewport reads too, in `cad-mesh` (re-exported
/// here under its old path).
pub use cad_mesh::FacePlan;

/// A body's display tessellation, ready to evaluate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TessPlan {
    /// The faces' surfaces, in the plan evaluator's form.
    pub surfaces: Vec<EvalSurface>,
    /// Each face's share of the plan, in the body's face order.
    pub faces: Vec<FacePlan>,
    /// B-rep edges as polylines (the shared edge nodes), in the body's edge order.
    pub edges: Vec<Vec<Vec3>>,
    /// Per edge: the faces it bounds.
    pub edge_faces: Vec<Vec<u32>>,
}

/// The plan as a viewport reads it: its surfaces borrowed in the neutral form a GPU evaluates
/// ([`cad_mesh::PlanSurface`]), nothing copied.
impl cad_mesh::DisplayPlan for TessPlan {
    fn surface_count(&self) -> usize {
        self.surfaces.len()
    }

    fn surface(&self, i: usize) -> Option<cad_mesh::PlanSurface<'_>> {
        use cad_mesh::{PlanCurve, PlanSurface};
        Some(match self.surfaces.get(i)? {
            EvalSurface::Plane { origin, du, dv } => PlanSurface::Plane {
                origin: *origin,
                du: *du,
                dv: *dv,
            },
            EvalSurface::Nurbs {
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
            EvalSurface::Revolved {
                profile,
                origin,
                axis,
                transform,
                swap,
            } => PlanSurface::Revolved {
                profile: PlanCurve {
                    degree: profile.degree,
                    knots: &profile.knots,
                    ctrl: &profile.ctrl,
                },
                origin: *origin,
                axis: *axis,
                transform: *transform,
                swap: *swap,
            },
        })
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

impl TessPlan {
    /// The plan as plain data ([`cad_mesh::TessPlan`]), every value copied as it is.
    #[must_use]
    pub fn to_data(&self) -> cad_mesh::TessPlan {
        cad_mesh::TessPlan {
            surfaces: data_surfaces(&self.surfaces),
            faces: self.faces.clone(),
            edges: self.edges.clone(),
            edge_faces: self.edge_faces.clone(),
        }
    }

    /// [`TessPlan::to_data`], the faces and edges moved rather than copied.
    #[must_use]
    pub fn into_data(self) -> cad_mesh::TessPlan {
        cad_mesh::TessPlan {
            surfaces: data_surfaces(&self.surfaces),
            faces: self.faces,
            edges: self.edges,
            edge_faces: self.edge_faces,
        }
    }

    /// A plan from its plain data ([`TessPlan::to_data`]), every value copied as it is: a
    /// plan sent through `to_data` and back is equal to itself.
    #[must_use]
    pub fn from_data(d: &cad_mesh::TessPlan) -> Self {
        Self {
            surfaces: eval_surfaces(&d.surfaces),
            faces: d.faces.clone(),
            edges: d.edges.clone(),
            edge_faces: d.edge_faces.clone(),
        }
    }
}

/// Surfaces in the plan evaluator's form as plain data, every value copied as it is.
fn data_surfaces(surfaces: &[EvalSurface]) -> Vec<cad_mesh::plan::Surface> {
    use cad_mesh::plan::{Curve, Surface};
    surfaces
        .iter()
        .map(|s| match s {
            EvalSurface::Plane { origin, du, dv } => Surface::Plane {
                origin: *origin,
                du: *du,
                dv: *dv,
            },
            EvalSurface::Nurbs {
                degree,
                knots,
                count,
                ctrl,
                closed,
            } => Surface::Nurbs {
                degree: *degree,
                knots: knots.clone(),
                count: *count,
                ctrl: ctrl.clone(),
                closed: *closed,
            },
            EvalSurface::Revolved {
                profile,
                origin,
                axis,
                transform,
                swap,
            } => Surface::Revolved {
                profile: Curve {
                    degree: profile.degree,
                    knots: profile.knots.clone(),
                    ctrl: profile.ctrl.clone(),
                },
                origin: *origin,
                axis: *axis,
                transform: *transform,
                swap: *swap,
            },
        })
        .collect()
}

/// Plain-data surfaces in the plan evaluator's form ([`data_surfaces`] undone), every value
/// copied as it is.
fn eval_surfaces(surfaces: &[cad_mesh::plan::Surface]) -> Vec<EvalSurface> {
    use cad_mesh::plan::Surface;
    use solidcore::eval::plan::EvalCurve;
    surfaces
        .iter()
        .map(|s| match s {
            Surface::Plane { origin, du, dv } => EvalSurface::Plane {
                origin: *origin,
                du: *du,
                dv: *dv,
            },
            Surface::Nurbs {
                degree,
                knots,
                count,
                ctrl,
                closed,
            } => EvalSurface::Nurbs {
                degree: *degree,
                knots: knots.clone(),
                count: *count,
                ctrl: ctrl.clone(),
                closed: *closed,
            },
            Surface::Revolved {
                profile,
                origin,
                axis,
                transform,
                swap,
            } => EvalSurface::Revolved {
                profile: EvalCurve {
                    degree: profile.degree,
                    knots: profile.knots.clone(),
                    ctrl: profile.ctrl.clone(),
                },
                origin: *origin,
                axis: *axis,
                transform: *transform,
                swap: *swap,
            },
        })
        .collect()
}

/// Minimum total vertices across faces to evaluate faces in parallel (thread wakeup overhead).
const PARALLEL_EVAL_VERTICES: usize = 2048;
/// Minimum vertices on curved (non-planar) faces to evaluate in parallel.
const PARALLEL_CURVED_VERTICES: usize = 256;

/// One face's evaluated result before sequential concatenation into the mesh.
enum EvaluatedFace {
    Ok {
        positions: Vec<Vec3>,
        normals: Vec<Vec3>,
        triangles: Option<Vec<[u32; 3]>>,
    },
    Refused(crate::RefusedFace),
}

/// One face's nodes as the mesh has them ([`TessPlan::nodes`]).
pub(crate) struct FaceNodes {
    /// Each node's position.
    pub(crate) positions: Vec<Vec3>,
    /// Each node's normal (turned with the face).
    pub(crate) normals: Vec<Vec3>,
    /// The kernel's form of the face's surface, where a node needed it.
    pub(crate) kernel: Option<solidcore::eval::EvalSurface>,
    /// The first node the kernel's evaluator refuses, and why.
    pub(crate) failure: Option<String>,
}

impl TessPlan {
    /// Face `f`'s node positions and normals as [`TessPlan::evaluate`] gives them, before its
    /// pole rules: each node evaluated on the face's surface (a shared edge node's own point
    /// kept), the kernel's form of the surface where a node needed it, and the first node the
    /// kernel's evaluator refuses, if one does (the face is then left out of the mesh).
    pub(crate) fn nodes(&self, f: &FacePlan) -> FaceNodes {
        let surface = f.surface.and_then(|i| self.surfaces.get(i as usize));
        // At a degenerate point (a cone's apex, a sphere's pole) the kernel's exact limit
        // normal, from the second partials; the kernel's form of the face is made only when a
        // vertex of it needs one.
        let mut kernel: Option<solidcore::eval::EvalSurface> = None;
        let (mut positions, mut normals) = (
            Vec::with_capacity(f.uv.len()),
            Vec::with_capacity(f.uv.len()),
        );
        // The first node the kernel's evaluator refuses, with its reason: the face is refused
        // there, not meshed with a normal made up for it. Its pole nodes have their own rule
        // in [`TessPlan::evaluate`] ([`crate::pole::apply`]).
        let mut failure: Option<String> = None;
        let mut mid: Option<[f64; 2]> = None;
        for (k, uv) in f.uv.iter().enumerate() {
            let (p, n) = match surface {
                Some(s) => {
                    let (regular, reach) = s.regular_within(uv[0], uv[1]);
                    match regular {
                        Some(pn) if reach == 0.0 => pn,
                        regular => {
                            let ks =
                                kernel.get_or_insert_with(|| crate::mesher::poles::kernel_form(s));
                            // A pole as far as the coordinates tell; any other node keeps the
                            // normal it had, and each node its point.
                            let mid = *mid.get_or_insert_with(|| middle(f));
                            let limit = crate::pole::beside(ks, *uv, mid, reach, regular.is_some())
                                .map(solidcore_convert::record_vec3);
                            if let Some((p, n)) = regular {
                                (p, limit.unwrap_or(n))
                            } else {
                                match ks.eval(uv[0], uv[1]) {
                                    Ok(pn) => {
                                        let (p, n) = solidcore_convert::record_pair(pn);
                                        (p, limit.unwrap_or(n))
                                    }
                                    Err(e) => {
                                        if failure.is_none()
                                            && !f.poles.iter().any(|p| p.node as usize == k)
                                        {
                                            failure = Some(format!(
                                                "node {k} at ({}, {}): {}",
                                                uv[0],
                                                uv[1],
                                                crate::eval_message(e)
                                            ));
                                        }
                                        s.eval(uv[0], uv[1])
                                    }
                                }
                            }
                        }
                    }
                }
                None => (Vec3::ZERO, f.normals.get(k).copied().unwrap_or(Vec3::Z)),
            };
            let p = f.fixed.get(k).copied().unwrap_or(p);
            positions.push(p);
            normals.push(if f.flip { -n } else { n });
        }
        FaceNodes {
            positions,
            normals,
            kernel,
            failure,
        }
    }

    /// Whether evaluating this plan's faces is large enough to pay for waking worker threads.
    pub(crate) fn parallel_eval(&self) -> bool {
        self.parallel_eval_of(&self.faces)
    }

    /// [`TessPlan::parallel_eval`] for `faces` on this plan's surfaces.
    fn parallel_eval_of(&self, faces: &[FacePlan]) -> bool {
        if faces.len() <= 1 {
            return false;
        }
        let mut total = 0usize;
        let mut curved = 0usize;
        for f in faces {
            let n = f.uv.len();
            total = total.saturating_add(n);
            if total >= PARALLEL_EVAL_VERTICES {
                return true;
            }
            let is_curved = f
                .surface
                .and_then(|i| self.surfaces.get(i as usize))
                .is_some_and(|s| !matches!(s, EvalSurface::Plane { .. }));
            if is_curved {
                curved = curved.saturating_add(n);
                if curved >= PARALLEL_CURVED_VERTICES {
                    return true;
                }
            }
        }
        false
    }

    /// Evaluate one face's nodes and pole rules independently of other faces.
    fn evaluate_face(&self, f: &FacePlan) -> EvaluatedFace {
        let surface = f.surface.and_then(|i| self.surfaces.get(i as usize));
        let FaceNodes {
            mut positions,
            mut normals,
            mut kernel,
            failure,
        } = self.nodes(f);
        if let Some(reason) = failure {
            return EvaluatedFace::Refused(crate::RefusedFace {
                face: f.face as usize,
                reason,
            });
        }
        // At the poles of higher order the plan names: one copy per triangle with its limit
        // normal, or the mean of the triangles' normals, by the kernel's evaluator.
        let mut triangles = None;
        if let Some(s) = surface
            && !f.poles.is_empty()
        {
            let at_poles: Vec<usize> = f
                .poles
                .iter()
                .map(|p| p.node as usize)
                .filter(|&k| k < f.fixed.len())
                .collect();
            let k = kernel.get_or_insert_with(|| crate::mesher::poles::kernel_form(s));
            match crate::pole::apply(k, f, &at_poles, positions, normals) {
                Ok((p, n, t)) => {
                    (positions, normals) = (p, n);
                    triangles = Some(t);
                }
                // A normal the rule cannot give refuses the face, nothing substituted.
                Err(reason) => {
                    return EvaluatedFace::Refused(crate::RefusedFace {
                        face: f.face as usize,
                        reason,
                    });
                }
            }
        }
        EvaluatedFace::Ok {
            positions,
            normals,
            triangles,
        }
    }

    /// Evaluate on the CPU into an indexed mesh (vertices are shared within a face, not
    /// across faces, so creases keep their own normals), with the faces left out of it.
    #[must_use]
    pub fn evaluate(&self) -> (Mesh, Vec<crate::RefusedFace>) {
        self.evaluate_with_parallel(self.parallel_eval())
    }

    /// [`TessPlan::evaluate`] of a plan held as plain data ([`TessPlan::to_data`]): the same
    /// mesh, with only the surfaces copied into the evaluator's form (the faces and edges, the
    /// bulk of a plan, are read where they are).
    #[must_use]
    pub fn evaluate_data(d: &cad_mesh::TessPlan) -> (Mesh, Vec<crate::RefusedFace>) {
        let on = TessPlan {
            surfaces: eval_surfaces(&d.surfaces),
            ..TessPlan::default()
        };
        on.evaluate_parts(
            &d.faces,
            &d.edges,
            &d.edge_faces,
            on.parallel_eval_of(&d.faces),
        )
    }

    pub(crate) fn evaluate_with_parallel(&self, parallel: bool) -> (Mesh, Vec<crate::RefusedFace>) {
        self.evaluate_parts(&self.faces, &self.edges, &self.edge_faces, parallel)
    }

    /// The mesh of `faces` on this plan's surfaces, with `edges` and `edge_faces` as its
    /// edges ([`TessPlan::evaluate`]).
    fn evaluate_parts(
        &self,
        faces: &[FacePlan],
        edges: &[Vec<Vec3>],
        edge_faces: &[Vec<u32>],
        parallel: bool,
    ) -> (Mesh, Vec<crate::RefusedFace>) {
        let evaluated = crate::par::map("face evaluation", faces, parallel, |f| {
            Ok(self.evaluate_face(f))
        });
        let mut total_verts = 0usize;
        let mut total_tris = 0usize;
        for (f, res) in faces.iter().zip(&evaluated) {
            if let Ok(EvaluatedFace::Ok {
                positions,
                triangles,
                ..
            }) = res
            {
                let nodes = positions.len();
                let Some(end) = total_verts.checked_add(nodes) else {
                    continue;
                };
                if u32::try_from(end).is_err() {
                    continue;
                }
                total_verts = end;
                let tris = triangles.as_deref().unwrap_or(&f.triangles);
                let valid = tris
                    .iter()
                    .filter(|t| t.iter().all(|&i| (i as usize) < nodes))
                    .count();
                total_tris = total_tris.saturating_add(valid);
            }
        }
        let mut out = Mesh::default();
        let _ = out.positions.try_reserve_exact(total_verts);
        let _ = out.normals.try_reserve_exact(total_verts);
        let _ = out.triangles.try_reserve_exact(total_tris);
        let _ = out.tri_face.try_reserve_exact(total_tris);
        let mut refused = Vec::new();
        for (f, res) in faces.iter().zip(evaluated) {
            let (positions, normals, triangles) = match res {
                Ok(EvaluatedFace::Ok {
                    positions,
                    normals,
                    triangles,
                }) => (positions, normals, triangles),
                Ok(EvaluatedFace::Refused(r)) => {
                    refused.push(r);
                    continue;
                }
                Err(e) => {
                    refused.push(crate::RefusedFace {
                        face: f.face as usize,
                        reason: e.to_string(),
                    });
                    continue;
                }
            };
            let base = out.positions.len();
            let nodes = positions.len();
            // Every index the face's triangles take must fit the mesh's u32 indices: a face past
            // them is refused, never numbered at u32::MAX.
            if base
                .checked_add(nodes)
                .is_none_or(|end| u32::try_from(end).is_err())
            {
                refused.push(crate::RefusedFace {
                    face: f.face as usize,
                    reason: format!("its vertices lie past the mesh's {} index", u32::MAX),
                });
                continue;
            }
            out.positions.extend(positions);
            out.normals.extend(normals);
            let tris = triangles.as_deref().unwrap_or(&f.triangles);
            for t in tris {
                if t.iter().all(|&i| (i as usize) < nodes) {
                    let at = |i: u32| u32::try_from(base + i as usize).unwrap_or(u32::MAX);
                    out.triangles.push([at(t[0]), at(t[1]), at(t[2])]);
                    out.tri_face.push(f.face);
                }
            }
        }
        out.edges = edges.to_vec();
        out.edge_faces = edge_faces.to_vec();
        (out, refused)
    }

    /// Vertices across all faces.
    pub fn vertex_count(&self) -> usize {
        self.faces.iter().map(|f| f.uv.len()).sum()
    }

    /// This plan for the body moved by the rotation and translation `m` (by columns, the
    /// translation in `m[3]`): the same parameters and triangles on the moved surfaces, so a
    /// part placed many times is planned once. Only for proper rigid motions (a reflection
    /// would turn the triangles inside out; the caller checks).
    #[must_use]
    pub fn transformed(&self, m: &[[f64; 4]; 4]) -> TessPlan {
        Self::transformed_parts(
            &self.surfaces,
            &self.faces,
            &self.edges,
            &self.edge_faces,
            m,
        )
    }

    /// [`TessPlan::transformed`] of a plan held as plain data ([`TessPlan::to_data`]), as
    /// plain data: only the surfaces are copied on the way (the moved faces and edges are
    /// made once, straight from `d`'s).
    #[must_use]
    pub fn transformed_data(d: &cad_mesh::TessPlan, m: &[[f64; 4]; 4]) -> cad_mesh::TessPlan {
        Self::transformed_parts(
            &eval_surfaces(&d.surfaces),
            &d.faces,
            &d.edges,
            &d.edge_faces,
            m,
        )
        .into_data()
    }

    /// The plan of `surfaces`, `faces`, `edges` and `edge_faces` moved by `m`
    /// ([`TessPlan::transformed`]).
    fn transformed_parts(
        surfaces: &[EvalSurface],
        faces: &[FacePlan],
        edges: &[Vec<Vec3>],
        edge_faces: &[Vec<u32>],
        m: &[[f64; 4]; 4],
    ) -> TessPlan {
        let vector = |v: Vec3| {
            Vec3::new(
                m[0][0] * v.x + m[1][0] * v.y + m[2][0] * v.z,
                m[0][1] * v.x + m[1][1] * v.y + m[2][1] * v.z,
                m[0][2] * v.x + m[1][2] * v.y + m[2][2] * v.z,
            )
        };
        let point = |p: Vec3| vector(p) + Vec3::new(m[3][0], m[3][1], m[3][2]);
        let surfaces = surfaces
            .iter()
            .map(|s| match s {
                EvalSurface::Plane { origin, du, dv } => EvalSurface::Plane {
                    origin: point(*origin),
                    du: vector(*du),
                    dv: vector(*dv),
                },
                EvalSurface::Nurbs {
                    degree,
                    knots,
                    count,
                    ctrl,
                    closed,
                } => EvalSurface::Nurbs {
                    degree: *degree,
                    // An affine map keeps a surface closed or open.
                    closed: *closed,
                    knots: knots.clone(),
                    count: *count,
                    // Homogeneous: the translation scales with the weight.
                    ctrl: ctrl
                        .iter()
                        .map(|c| {
                            let q = vector(Vec3::new(c[0], c[1], c[2]))
                                + Vec3::new(m[3][0], m[3][1], m[3][2]) * c[3];
                            [q.x, q.y, q.z, c[3]]
                        })
                        .collect(),
                },
                EvalSurface::Revolved {
                    profile,
                    origin,
                    axis,
                    transform,
                    swap,
                } => {
                    // `m` (as rows) after the surface's own affine map.
                    let r = |i: usize| m.map(|col| col.get(i).copied().unwrap_or(0.0));
                    let rows = [r(0), r(1), r(2)];
                    let t = transform;
                    let composed = rows.map(|row| {
                        let mut out = [0.0; 4];
                        for (j, slot) in out.iter_mut().enumerate() {
                            *slot = row
                                .iter()
                                .zip(t)
                                .map(|(r, tk)| r * tk.get(j).copied().unwrap_or(0.0))
                                .sum::<f64>()
                                + if j == 3 { row[3] } else { 0.0 };
                        }
                        out
                    });
                    EvalSurface::Revolved {
                        profile: profile.clone(),
                        origin: *origin,
                        axis: *axis,
                        transform: composed,
                        swap: *swap,
                    }
                }
            })
            .collect();
        let faces = faces
            .iter()
            .map(|f| FacePlan {
                fixed: f.fixed.iter().map(|p| point(*p)).collect(),
                normals: f.normals.iter().map(|n| vector(*n)).collect(),
                ..f.clone()
            })
            .collect();
        TessPlan {
            surfaces,
            faces,
            edges: edges
                .iter()
                .map(|e| e.iter().map(|p| point(*p)).collect())
                .collect(),
            edge_faces: edge_faces.to_vec(),
        }
    }
}

/// The middle of the parameters of `f`'s nodes: on the face's side of a pole it reaches.
fn middle(f: &FacePlan) -> [f64; 2] {
    [0, 1].map(|d| {
        let (lo, hi) =
            f.uv.iter()
                .filter_map(|q| q.get(d))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(*x), hi.max(*x))
                });
        0.5 * (lo + hi)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vec::VecExt as _;
    use cad_mesh::DisplayPlan as _;
    use solidcore::eval::plan::EvalCurve;
    use solidcore::math::det;

    fn close(a: Vec3, b: Vec3, tol: f64) -> bool {
        a.dist(b) <= tol
    }

    fn line(a: Vec3, b: Vec3) -> EvalCurve {
        EvalCurve {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            ctrl: vec![[a.x, a.y, a.z, 1.0], [b.x, b.y, b.z, 1.0]],
        }
    }

    /// A moved plan evaluates to the plan's points moved, on a rational spline surface (the
    /// translation scales with each weight) and a revolved one (composed with its own map).
    #[test]
    fn a_transformed_plan_evaluates_to_the_moved_points() {
        let (c, s) = (det::cos(0.6f64), det::sin(0.6f64));
        // Turned about z by 0.6 rad, then moved: by columns.
        let m = [
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [5.0, -2.0, 7.0, 1.0],
        ];
        let apply =
            |p: Vec3| Vec3::new(c * p.x - s * p.y + 5.0, s * p.x + c * p.y - 2.0, p.z + 7.0);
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
        let revolved = EvalSurface::Revolved {
            profile: line(Vec3::new(2.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 1.0)),
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            transform: [
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 0.0, -1.0, 2.0],
                [0.0, 1.0, 0.0, 3.0],
            ],
            swap: false,
        };
        let face = |i: u32| FacePlan {
            face: i,
            surface: Some(i),
            uv: vec![[0.1, 0.2], [0.7, 0.4], [0.3, 0.9]],
            fixed: vec![Vec3::new(1.0, 2.0, 3.0)],
            triangles: vec![[0, 1, 2]],
            ..Default::default()
        };
        let plan = TessPlan {
            surfaces: vec![nurbs, revolved],
            faces: vec![face(0), face(1)],
            edges: vec![vec![Vec3::new(1.0, 1.0, 1.0)]],
            edge_faces: vec![vec![0, 1]],
        };
        let (a, b) = (plan.evaluate().0, plan.transformed(&m).evaluate().0);
        assert_eq!(a.triangles, b.triangles);
        for (p, q) in a.positions.iter().zip(&b.positions) {
            assert!(close(apply(*p), *q, 1e-12), "{p:?} -> {q:?}");
        }
        for (n, k) in a.normals.iter().zip(&b.normals) {
            assert!(close(apply(*n) - apply(Vec3::ZERO), *k, 1e-12));
        }
        assert!(close(apply(a.edges[0][0]), b.edges[0][0], 1e-12));
    }

    /// The weights and corners of a quarter circle of radius 1 from +X to +Y, as a rational arc.
    const QUARTER: [[f64; 3]; 3] = {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        [[1.0, 0.0, 1.0], [1.0, 1.0, w], [0.0, 1.0, 1.0]]
    };

    /// The point of [`QUARTER`] at `t`.
    fn on_quarter(t: f64) -> [f64; 2] {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t) * w, t * t);
        [(a + b) / (a + b + c), (b + c) / (a + b + c)]
    }

    /// The tip of a small cone and the poles of a small ball have their exact normals wherever the
    /// plan is placed: a cone of radius `r` and height `h` has the normal `(h cos a, h sin a, r)`,
    /// made unit, on its whole ruling at the angle `a`, its tip too, and a ball its radius. 13 m out
    /// the points of the tip's row agree to 1e-12 mm, thousands of roundings of the cone's own size,
    /// and the tangent along the row was taken for one: normals up to 180 degrees off. A node beside
    /// the tip, by a rounding of the knots (a cone read from STEP can have its first knot at -3e-16)
    /// or by that of the node's own place, had them too.
    #[test]
    fn a_tip_has_its_exact_normals_however_far_the_plan_is_placed() {
        let (r, h) = (1.5, 2.1);
        let quarter = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        // Its tip at the end of `v`, but for knots that are a rounding past it.
        let cone = |past: [f64; 2]| {
            let ctrl = [(r, 0.0), (0.0, h)]
                .iter()
                .flat_map(|(r, z)| QUARTER.map(|[x, y, w]| [r * x * w, r * y * w, z * w, w]))
                .collect();
            let v = vec![-1.0, -1.0, past[0], past[1]];
            EvalSurface::nurbs([2, 1], [quarter.clone(), v], [3, 2], ctrl)
        };
        // From the south pole (v = 0) to the north pole (v = 1), the equator halfway.
        let meridian = [[0.0, -1.0], [1.0, -1.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let ball_ctrl = meridian
            .iter()
            .zip([1.0, QUARTER[1][2], 1.0, QUARTER[1][2], 1.0])
            .flat_map(|([d, z], m)| {
                QUARTER
                    .map(|[x, y, w]| [r * d * x * w * m, r * d * y * w * m, r * z * w * m, w * m])
            })
            .collect();
        let half = vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        let ball = EvalSurface::nurbs([2, 2], [quarter.clone(), half], [3, 5], ball_ctrl);
        let us = [0.0, 0.1, 0.37, 0.5, 0.8, 1.0];
        let face = |surface: u32, flip: bool, vs: &[f64]| FacePlan {
            surface: Some(surface),
            uv: vs.iter().flat_map(|v| us.map(|u| [u, *v])).collect(),
            flip,
            ..Default::default()
        };
        for far in [0.0f64, 1e2, 1e3, 13447.6, 1e5, 1e6] {
            // Beside the tip by the rounding of a coordinate and by more, up to the middle.
            let beside: Vec<f64> = (0..52)
                .map(|k| -f64::EPSILON * far.max(h) * det::powi(2.0, k))
                .filter(|v| *v > -0.5)
                .chain([-0.5])
                .collect();
            let plan = TessPlan {
                surfaces: vec![
                    cone([0.0, 0.0]),
                    cone([3e-16, 3e-16]),
                    ball.clone(),
                    cone([0.0, 3e-16]),
                ],
                faces: vec![
                    face(0, false, &[0.0, -0.5]),
                    face(1, true, &[0.0, -0.5]),
                    face(0, false, &beside),
                    face(2, true, &[0.0, 0.25, 0.5, 0.9, 1.0]),
                    face(3, false, &[0.0, -0.5]),
                ],
                ..Default::default()
            };
            for angle in [0.0f64, 0.7, 2.3] {
                // Turned about (0, 0.6, 0.8), then moved: by columns.
                let (c, s) = (det::cos(angle), det::sin(angle));
                let axis = Vec3::new(0.0, 0.6, 0.8);
                let turn = |v: Vec3| v * c + axis.cross(v) * s + axis * (axis.dot(v) * (1.0 - c));
                let [x, y, z] = [Vec3::X, Vec3::Y, Vec3::Z].map(turn);
                let m = [
                    [x.x, x.y, x.z, 0.0],
                    [y.x, y.y, y.z, 0.0],
                    [z.x, z.y, z.z, 0.0],
                    [0.14 * far, -far, 0.003 * far, 1.0],
                ];
                let placed = plan.transformed(&m);
                for (f, face) in placed.faces.iter().enumerate() {
                    let normals = placed.nodes(face).normals;
                    assert_eq!(normals.len(), face.uv.len());
                    for (n, [u, v]) in normals.iter().zip(&face.uv) {
                        let [x, y] = on_quarter(*u);
                        let outward = if f == 3 {
                            // (d from the axis, z along it)
                            let [z, d] = on_quarter((2.0 * v - 1.0).abs());
                            let (d, z) = (z, if *v < 0.5 { -d } else { d });
                            Vec3::new(d * x, d * y, z)
                        } else {
                            Vec3::new(h * x, h * y, r) * (1.0 / (h * h + r * r).sqrt())
                        };
                        let exact = turn(if face.flip { -outward } else { outward });
                        // At a pole only the tangent across it counts: right to the rounding of the
                        // coordinates over the size. Beside the cone's tip, at `d` of the ruling, the
                        // one along the circle is `1.4 r d` long or longer. The rounding of a
                        // difference of two control points, twice `6 * 0.5 (1 + 2 sqrt(3))` epsilons
                        // of the coordinate, counts twice in it (degree 2), and with that of the sums
                        // it is under 100 epsilons. A tangent within its rounding is not used; a
                        // longer one is turned by no more than their ratio.
                        let exactly = 1e-12 + 4e-15 * far;
                        let turned = 100.0 * f64::EPSILON * far.max(h) / (1.4 * r * v.abs());
                        let within = if f == 2 && turned < 4.0 {
                            turned.min(1.0)
                        } else {
                            exactly
                        };
                        assert!(
                            close(*n, exact, within),
                            "face {f} at ({u}, {v:e}), {far} mm out, turned {angle}: {n:?}, exact {exact:?}"
                        );
                    }
                }
            }
        }
    }

    /// A face that is very thin but valid is no pole: a strip of 10 mm by 1e-6 mm, flat, round a
    /// quarter of a cylinder, and flat narrowing to a tenth, keeps its own normals near the origin
    /// and 1 km out, where the two long sides are only thousands of roundings of a coordinate apart.
    #[test]
    fn a_very_thin_face_keeps_its_normals_near_and_far() {
        let (thin, r) = (1e-6, 5.0);
        let ends = vec![0.0, 0.0, 1.0, 1.0];
        let quarter = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let us = [0.0, 0.3, 0.5, 1.0];
        let uv: Vec<[f64; 2]> = us
            .iter()
            .flat_map(|u| [0.0, 0.5, 1.0].map(|v| [*u, v]))
            .collect();
        for far in [0.0f64, 1e3, 13447.6, 1e5, 1e6] {
            let at = Vec3::new(0.14 * far, -far, 0.003 * far);
            let strip = |end: f64| {
                let ctrl = [[0.0, 0.0], [10.0, 0.0], [0.0, thin], [10.0, end]]
                    .map(|[x, y]| [at.x + x, at.y + 0.6 * y, at.z + 0.8 * y, 1.0]);
                EvalSurface::nurbs([1, 1], [ends.clone(), ends.clone()], [2, 2], ctrl.to_vec())
            };
            let round = [0.0, thin].into_iter().flat_map(|z| {
                QUARTER.map(|[x, y, w]| [(at.x + r * x) * w, (at.y + r * y) * w, (at.z + z) * w, w])
            });
            let (narrowest, round) = (0.1 * thin, round.collect());
            let plan = TessPlan {
                surfaces: vec![
                    strip(thin),
                    EvalSurface::nurbs([2, 1], [quarter.clone(), ends.clone()], [3, 2], round),
                    strip(narrowest),
                ],
                ..Default::default()
            };
            for (surface, what, width) in [
                (0, "flat", thin),
                (1, "round", thin),
                (2, "narrowing", narrowest),
            ] {
                let face = FacePlan {
                    surface: Some(surface),
                    uv: uv.clone(),
                    ..Default::default()
                };
                for (n, [u, v]) in plan.nodes(&face).normals.iter().zip(&uv) {
                    let [x, y] = on_quarter(*u);
                    let exact = if surface == 1 {
                        Vec3::new(x, y, 0.0)
                    } else {
                        Vec3::new(0.0, -0.8, 0.6)
                    };
                    // Half a rounding of a coordinate at either side, in each of its three
                    // coordinates, turns it by twice their length over the width at most.
                    let within = 1e-9 + 2.0 * 3f64.sqrt() * f64::EPSILON * far / width;
                    assert!(
                        close(*n, exact, within),
                        "{what}, {far} mm out, at ({u}, {v}): {n:?}, exact {exact:?}"
                    );
                }
            }
        }
    }

    /// A face with a very short knot span is no pole either. Over the span a partial is as short
    /// against its rounding as at one, but the points along it lie as far apart as ever: a flat face
    /// 1 mm wide that narrows to 0.1 mm, its first span 1e-9 of the width, keeps the normals that
    /// its partials give, on its own side.
    #[test]
    fn a_very_short_knot_span_is_no_pole() {
        for (at, span) in [
            (Vec3::ZERO, 1e-13),
            (Vec3::new(140.0, -990.0, 30.0), 1e-11),
            (Vec3::new(14000.0, -99000.0, 300.0), 1e-9),
        ] {
            let knots = [
                vec![0.0, 0.0, 0.0, span, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            ];
            // Along `u` the points at the means of two knots each: the parameter is the length.
            let ctrl = [(1.0, 0.0), (0.1, 10.0)]
                .into_iter()
                .flat_map(|(width, along)| {
                    [0.0, 0.5 * span, 0.5 * (1.0 + span), 1.0]
                        .map(|t| [at.x + width * t, at.y + along, at.z, 1.0])
                })
                .collect();
            let plan = TessPlan {
                surfaces: vec![EvalSurface::nurbs([2, 1], knots, [4, 2], ctrl)],
                ..Default::default()
            };
            let us = [0.0, 0.5 * span, span, 0.3, 1.0];
            let face = FacePlan {
                surface: Some(0),
                uv: us
                    .iter()
                    .flat_map(|u| [0.0, 0.5, 1.0].map(|v| [*u, v]))
                    .collect(),
                ..Default::default()
            };
            for (n, [u, v]) in plan.nodes(&face).normals.iter().zip(&face.uv) {
                let own = plan.surfaces[0].regular(*u, *v).map(|(_, n)| n);
                assert_eq!(own, Some(*n), "at ({u:e}, {v}), {at:?}");
                assert!(n.z > 0.9, "at ({u:e}, {v}), {at:?}: {n:?}");
            }
        }
    }

    /// Weights that differ very much are no pole: a flat face of 10 mm that narrows from 1e-5 mm to
    /// 1e-6 mm, one long side with 20000 times the weight of the other, has its own normal at every
    /// corner. The coordinates count as they are, not with the largest weight over the least.
    #[test]
    fn very_different_weights_are_no_pole() {
        let (y, w) = (-99000.0, 20000.0);
        let corners = [
            (14000.0, y, 1.0),
            (14010.0, y, 1.0),
            (14000.0, y + 1e-5, w),
            (14010.0, y + 1e-6, w),
        ];
        let ctrl = corners.map(|(x, y, w)| [x * w, y * w, 300.0 * w, w]);
        let ends = vec![0.0, 0.0, 1.0, 1.0];
        let plan = TessPlan {
            surfaces: vec![EvalSurface::nurbs(
                [1, 1],
                [ends.clone(), ends],
                [2, 2],
                ctrl.to_vec(),
            )],
            ..Default::default()
        };
        let face = FacePlan {
            surface: Some(0),
            uv: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.5, 0.5]],
            ..Default::default()
        };
        for (n, uv) in plan.nodes(&face).normals.iter().zip(&face.uv) {
            assert!(close(*n, Vec3::Z, 1e-9), "at {uv:?}: {n:?}");
        }
    }

    #[test]
    fn evaluate_uses_fixed_points_and_drops_bad_indices() {
        let plan = TessPlan {
            surfaces: vec![EvalSurface::Plane {
                origin: Vec3::ZERO,
                du: Vec3::X,
                dv: Vec3::Y,
            }],
            faces: vec![FacePlan {
                face: 3,
                surface: Some(0),
                uv: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                fixed: vec![Vec3::new(0.0, 0.0, 1e-9)],
                normals: vec![],
                flip: true,
                triangles: vec![[0, 1, 2], [0, 1, 7]],
                poles: vec![],
            }],
            edges: vec![],
            edge_faces: vec![],
        };
        let m = plan.evaluate().0;
        assert_eq!(m.positions.len(), 3);
        assert_eq!(
            m.positions.first().copied(),
            Some(Vec3::new(0.0, 0.0, 1e-9))
        );
        assert_eq!(m.triangles, vec![[0, 1, 2]]);
        assert_eq!(m.tri_face, vec![3]);
        assert!(m.normals.iter().all(|n| close(*n, -Vec3::Z, 1e-12)));
        // Faces with triangles, counted without evaluating, are the faces the mesh has: not a
        // face whose only triangle is off its nodes, nor one with none, nor one out of range.
        let mut plan = plan;
        let only = |face: u32, triangles: Vec<[u32; 3]>| FacePlan {
            face,
            uv: vec![[0.0, 0.0]; 3],
            triangles,
            ..Default::default()
        };
        plan.faces.extend([
            only(0, vec![[0, 1, 9]]),
            only(1, vec![]),
            only(2, vec![[2, 1, 0]]),
            only(7, vec![[0, 1, 2]]),
        ]);
        let has = plan.faces_with_triangles(5);
        let mut evaluated = vec![false; 5];
        for f in plan.evaluate().0.tri_face {
            if let Some(h) = evaluated.get_mut(f as usize) {
                *h = true;
            }
        }
        assert_eq!(has, evaluated);
        assert_eq!(has, vec![false, false, true, true, false]);
    }

    #[test]
    fn parallel_evaluate_matches_serial_bit_for_bit() {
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
        let revolved = EvalSurface::Revolved {
            profile: line(Vec3::new(2.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 1.0)),
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            transform: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            swap: false,
        };
        let plane = EvalSurface::Plane {
            origin: Vec3::ZERO,
            du: Vec3::X,
            dv: Vec3::Y,
        };
        let degenerate = EvalSurface::Plane {
            origin: Vec3::ZERO,
            du: Vec3::ZERO,
            dv: Vec3::ZERO,
        };
        let grid_uv: Vec<[f64; 2]> = (0..64u32)
            .map(|k| {
                let u = f64::from(k % 8) / 7.0;
                let v = f64::from(k / 8) / 7.0;
                [u, v]
            })
            .collect();
        let mut grid_tris = Vec::new();
        for r in 0..7u32 {
            for c in 0..7u32 {
                let i = r * 8 + c;
                grid_tris.push([i, i + 1, i + 8]);
                grid_tris.push([i + 1, i + 9, i + 8]);
            }
        }
        // Include an out-of-range triangle index to verify filtering matches too.
        grid_tris.push([0, 1, 999]);
        let mut faces = Vec::new();
        for fi in 0..10u32 {
            let surface = match fi {
                3 | 7 => Some(3),
                0 | 2 | 4 | 6 => Some(0),
                1 | 5 | 8 => Some(1),
                _ => Some(2),
            };
            faces.push(FacePlan {
                face: fi,
                surface,
                uv: grid_uv.clone(),
                fixed: vec![Vec3::new(f64::from(fi), 0.25, -0.5)],
                normals: vec![],
                flip: fi % 2 == 1,
                triangles: grid_tris.clone(),
                poles: vec![],
            });
        }
        let plan = TessPlan {
            surfaces: vec![nurbs, revolved, plane, degenerate],
            faces,
            edges: vec![vec![Vec3::new(0.0, 0.25, -0.5), Vec3::new(1.0, 0.25, -0.5)]],
            edge_faces: vec![vec![0, 1]],
        };
        assert!(plan.parallel_eval());
        let (serial_mesh, serial_refused) = plan.evaluate_with_parallel(false);
        let (par_mesh, par_refused) = plan.evaluate_with_parallel(true);
        let (auto_mesh, auto_refused) = plan.evaluate();
        assert_eq!(serial_refused.len(), 2);
        assert_eq!(serial_refused[0].face, 3);
        assert_eq!(serial_refused[1].face, 7);
        assert_eq!(serial_refused, par_refused);
        assert_eq!(serial_refused, auto_refused);
        let bits = |vs: &[Vec3]| -> Vec<[u64; 3]> {
            vs.iter()
                .map(|v| [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()])
                .collect()
        };
        for other in [&par_mesh, &auto_mesh] {
            assert_eq!(bits(&serial_mesh.positions), bits(&other.positions));
            assert_eq!(bits(&serial_mesh.normals), bits(&other.normals));
            assert_eq!(serial_mesh.triangles, other.triangles);
            assert_eq!(serial_mesh.tri_face, other.tri_face);
            assert_eq!(serial_mesh.edges, other.edges);
            assert_eq!(serial_mesh.edge_faces, other.edge_faces);
        }
    }
}
