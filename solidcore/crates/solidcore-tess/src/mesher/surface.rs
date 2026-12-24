//! Native face parameters mapped into the common kernel evaluator.
use crate::{Result, TessError};
use solidcore::eval::plan::{EvalSurface, MAX_EVAL_KNOTS, MAX_EVAL_POINTS, MAX_SPLINE_DEGREE};
use solidcore_record::brep;

pub(crate) use solidcore::eval::surface_plan::Params;

pub(crate) fn eval_surface(
    surface: &brep::Surface,
    domain: [[f64; 2]; 2],
) -> Result<(EvalSurface, Params)> {
    let surface = solidcore_convert::surface(surface)
        .map_err(|error| TessError::Invalid(format!("tessellation: {error}")))?;
    solidcore::eval::surface_plan::eval_surface(&surface, domain)
        .map_err(|error| TessError::Failed(format!("tessellation: {}", crate::eval_message(error))))
}

/// A normal offset of a long screw can need a denser net than a general
/// evaluator accepts. Tessellation still uses the stored net and its UV trims.
pub(super) fn eval_face(face: &brep::Face) -> Result<(EvalSurface, Params)> {
    let parameters = face.parameters();
    if let brep::Surface::Sweep { definition } = &face.surface
        && definition.normal_offset.is_some()
        && let brep::Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } = parameters
        && homogeneous
            .len()
            .saturating_mul(homogeneous.first().map_or(0, Vec::len))
            > MAX_EVAL_POINTS
    {
        return dense_screw_net(u_knots, v_knots, homogeneous)
            .map(|surface| (surface, Params::Same));
    }
    eval_surface(parameters, face.domain)
}

fn dense_screw_net(u: &[f64], v: &[f64], rows: &[Vec<[f64; 4]>]) -> Result<EvalSurface> {
    // At most twice the ordinary evaluator's control storage for one face.
    const MAX_DENSE_SCREW_POINTS: usize = 2 * MAX_EVAL_POINTS;
    let [nu, nv] = [rows.len(), rows.first().map_or(0, Vec::len)];
    let count = nu.saturating_mul(nv);
    if count > MAX_DENSE_SCREW_POINTS || u.len().max(v.len()) > MAX_EVAL_KNOTS {
        return Err(TessError::Failed(format!(
            "tessellation: an offset screw net of {nu} × {nv} points"
        )));
    }
    let degree = |knots: &[f64], dim: usize| {
        knots
            .len()
            .checked_sub(dim + 1)
            .filter(|p| (1..=MAX_SPLINE_DEGREE).contains(p) && *p < dim)
            .ok_or_else(|| TessError::Invalid("tessellation: offset screw net degree".into()))
    };
    let degree = [degree(u, nu)?, degree(v, nv)?];
    if rows.iter().any(|row| row.len() != nv) {
        return Err(TessError::Invalid(
            "tessellation: ragged offset screw net".into(),
        ));
    }
    let mut controls = Vec::new();
    controls.try_reserve_exact(count).map_err(|error| {
        TessError::Failed(format!(
            "tessellation: offset screw net allocation: {error}"
        ))
    })?;
    for column in 0..nv {
        for row in rows {
            controls.push(*row.get(column).ok_or_else(|| {
                TessError::Invalid("tessellation: ragged offset screw net".into())
            })?);
        }
    }
    Ok(EvalSurface::nurbs(
        degree,
        [u.to_vec(), v.to_vec()],
        [nu, nv],
        controls,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::eval::vec::VecExt;

    /// Every face of `b` evaluates, through [`eval_surface`] and its [`Params`], as the kernel's
    /// evaluator ([`solidcore::eval::SurfaceEval`]) evaluates the record, over the face's parameter box: the same
    /// point and the same natural normal. Counts of planes, analytic surfaces and others.
    fn assert_matches_the_record(b: &brep::Brep) -> [usize; 3] {
        let mut kinds = [0; 3];
        for face in &b.faces {
            let kind = match face.surface {
                brep::Surface::Plane { .. } | brep::Surface::PlaneThrough { .. } => 0,
                brep::Surface::Cylinder { .. }
                | brep::Surface::Cone { .. }
                | brep::Surface::Sphere { .. }
                | brep::Surface::Torus { .. } => 1,
                _ => 2,
            };
            let (eval, map) = match eval_surface(face.parameters(), face.domain) {
                Ok(e) => e,
                Err(e) => panic!("not evaluable: {e} ({:?})", face.surface),
            };
            let Ok(reference) = solidcore_convert::surface(face.parameters())
                .map(|s| solidcore::eval::SurfaceEval::new(&s))
            else {
                panic!("the record: {:?}", face.surface)
            };
            let Ok(reference) = reference else {
                panic!("the kernel's evaluator: {:?}", face.surface)
            };
            let [[u0, u1], [v0, v1]] = face.domain;
            for i in 0..=6 {
                for j in 0..=6 {
                    let uv = [
                        u0 + (u1 - u0) * i as f64 / 6.0,
                        v0 + (v1 - v0) * j as f64 / 6.0,
                    ];
                    let q = map.to_eval(uv);
                    let (p, n) = eval.eval(q[0], q[1]);
                    let (p, n) = (solidcore::Vec3::from(p), solidcore::Vec3::from(n));
                    let Some((want, su, sv)) = reference.derivs(uv[0], uv[1]).map(crate::vec::k3) else {
                        panic!("reference at {uv:?}")
                    };
                    assert!(
                        p.dist(want) < 1e-9 * (1.0 + want.len()),
                        "point at {uv:?}: {p:?} vs {want:?}"
                    );
                    if let Some(wn) = su
                        .cross(sv)
                        .normalized()
                        .filter(|_| su.cross(sv).len() > 1e-9 * (su.len() * sv.len()).max(1e-12))
                    {
                        assert!(
                            n.dist(wn) < 1e-6,
                            "normal at {uv:?}: {n:?} vs {wn:?} ({:?})",
                            face.surface
                        );
                    }
                    kinds[kind] += 1;
                }
            }
        }
        kinds
    }

    #[test]
    fn screw_net_keeps_the_original_uv_chart() {
        let u_knots = [0.0, 0.0, 0.5, 1.0, 1.0];
        let v_knots = [0.0, 0.0, 1.0, 1.0];
        let row = |u: f64| vec![[2.0 * u, 0.0, u, 1.0], [2.0 * u, 3.0, u + 1.0, 1.0]];
        let mut rows = [row(0.0), row(0.5), row(1.0)];
        let surface = dense_screw_net(&u_knots, &v_knots, &rows).unwrap();
        let (point, _) = surface.eval(0.7, 0.2);
        let expected = solidcore::eval::vec::v3([1.4, 0.6, 0.9]);
        assert!(solidcore::Vec3::from(point).dist(expected) < 1e-12, "{point:?}");
        rows[1].push([0.0; 4]);
        assert!(matches!(
            dense_screw_net(&u_knots, &v_knots, &rows),
            Err(TessError::Invalid(_))
        ));
    }

    #[test]
    fn primitives_evaluate_like_the_record() {
        // A box from (-1, -2, 0) to (3, 4, 5); a cylinder of radius 2.5 and length 7 from (1, 2, 3)
        // along (0, 1, 1); a sphere of radius 4 about (0, 0, 1); a torus of radii 6 and 1.5.
        let bodies = ["box_offset", "cylinder_tilted", "sphere_r4", "torus_6_1_5"]
            .map(crate::fixtures::fixture);
        let mut kinds = [0; 3];
        for b in bodies {
            for (k, n) in kinds.iter_mut().zip(assert_matches_the_record(&b)) {
                *k += n;
            }
        }
        // Planes and the analytic surfaces (cylinder, sphere, torus) all covered.
        assert!(kinds[0] > 0 && kinds[1] > 0, "{kinds:?}");
    }

    #[test]
    fn transformed_and_mirrored_bodies_evaluate_like_the_record() {
        // A cylinder of radius 2 and length 5 mirrored by x → 3 − x and moved by z → z + 1.
        assert!(
            assert_matches_the_record(&crate::fixtures::fixture("cylinder_r2_h5_mirrored"))
                .iter()
                .sum::<usize>()
                > 0
        );
    }
}
