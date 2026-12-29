//! Native face parameters mapped into the common kernel evaluator.
use crate::{Result, TessError};
use solidcore::eval::plan::EvalSurface;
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

/// A face's surface, in its own (u, v): its parameters (a definition's net, for a blend or sweep
/// face) as the evaluator takes them, whatever the size of their net.
pub(super) fn eval_face(face: &brep::Face) -> Result<(EvalSurface, Params)> {
    eval_surface(face.parameters(), face.domain)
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

    /// A rational net evaluates in its own (u, v) (`Params::Same`), through the one evaluator
    /// every face uses, and a ragged one is refused. The net is bilinear in (u, v) per span:
    /// `(2u, 3v, u + v)` at (0.7, 0.2) is (1.4, 0.6, 0.9).
    #[test]
    fn screw_net_keeps_the_original_uv_chart() {
        let u_knots = vec![0.0, 0.0, 0.5, 1.0, 1.0];
        let v_knots = vec![0.0, 0.0, 1.0, 1.0];
        let row = |u: f64| vec![[2.0 * u, 0.0, u, 1.0], [2.0 * u, 3.0, u + 1.0, 1.0]];
        let mut homogeneous = vec![row(0.0), row(0.5), row(1.0)];
        let net = |homogeneous: Vec<Vec<[f64; 4]>>| brep::Surface::RationalSpline {
            u_knots: u_knots.clone(),
            v_knots: v_knots.clone(),
            homogeneous,
        };
        let (surface, params) = eval_surface(&net(homogeneous.clone()), [[0.0, 1.0], [0.0, 1.0]]).unwrap();
        assert_eq!(params, Params::Same);
        let (point, _) = surface.eval(0.7, 0.2);
        let expected = solidcore::eval::vec::v3([1.4, 0.6, 0.9]);
        assert!(solidcore::Vec3::from(point).dist(expected) < 1e-12, "{point:?}");
        homogeneous[1].pop();
        assert!(eval_surface(&net(homogeneous), [[0.0, 1.0], [0.0, 1.0]]).is_err());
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
