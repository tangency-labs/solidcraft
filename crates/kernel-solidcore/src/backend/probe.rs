//! solidcore's body probes, tolerances and surface evaluation ([`Probes`]): one
//! `solidcore_ops::Body::probe` session per call, its answers the kernel's own.

use solidcore_ops::probe::{Classifier, Probe, SurfaceEvaluator, zone_tolerance_for_size};
use solidcore_ops::wall_scan as ops_wall;
use solidcore_record::brep::Surface;
use solidcraft_kernel_api::{BackendError, BodyProbe, PointMaterial, ProbeHit, Probes, SplineNet, WallQuery, WallRun, WallScan, WallVerdict};

use super::Solidcore;
use crate::body::Body;
use crate::{KernelError, Result};

/// A solidcore probe seen through the interface.
struct Session<'p, 's>(&'p mut Probe<'s>);

impl BodyProbe for Session<'_, '_> {
    fn zone_tolerance(&mut self) -> f64 {
        self.0.zone_tolerance()
    }

    fn ray_hits(&mut self, origin: [f64; 3], direction: [f64; 3]) -> Option<Vec<ProbeHit>> {
        let hits = self.0.ray_hits(origin, direction)?;
        Some(hits.into_iter().map(|h| ProbeHit { face: h.face, point: h.point, distance: h.distance }).collect())
    }

    fn outward_normal(&mut self, face: usize, p: [f64; 3]) -> Option<[f64; 3]> {
        self.0.outward_normal(face, p)
    }

    fn lies_on_face(&mut self, face: usize, p: [f64; 3], tolerance: f64) -> bool {
        self.0.lies_on_face(face, p, tolerance)
    }

    fn classifier(&mut self) -> Box<dyn PointMaterial + '_> {
        Box::new(Material(self.0.classifier()))
    }

    fn wall_scan(&mut self, q: &WallQuery) -> Option<WallScan> {
        let q = ops_wall::WallQuery {
            faces: q.faces.clone(),
            origin: q.origin,
            x: q.x,
            y: q.y,
            section_axis: q.section_axis,
            reach: q.reach,
            front: q.front,
            points: q.points.clone(),
            lines: q.lines.clone(),
        };
        let s = ops_wall::wall_scan(self.0, &q)?;
        Some(WallScan {
            thickness: s.thickness,
            tube: s.tube,
            taper: s.taper,
            points: s.points.into_iter().map(verdict).collect(),
            exits: s.exits,
            lines: s
                .lines
                .into_iter()
                .map(|runs| runs.into_iter().map(|r| WallRun { from: r.from, verdict: verdict(r.verdict) }).collect())
                .collect(),
        })
    }
}

/// A solidcore wall verdict seen through the interface.
fn verdict(v: ops_wall::WallVerdict) -> WallVerdict {
    match v {
        ops_wall::WallVerdict::Flat => WallVerdict::Flat,
        ops_wall::WallVerdict::RootRadius => WallVerdict::RootRadius,
        ops_wall::WallVerdict::CornerRadius => WallVerdict::CornerRadius,
        ops_wall::WallVerdict::Behind => WallVerdict::Behind,
        ops_wall::WallVerdict::Off => WallVerdict::Off,
        ops_wall::WallVerdict::Open => WallVerdict::Open,
        ops_wall::WallVerdict::Proud => WallVerdict::Proud,
    }
}

/// A solidcore classifier seen through the interface.
struct Material<'s>(Classifier<'s>);

impl PointMaterial for Material<'_> {
    fn material_at(&mut self, p: [f64; 3], tolerance: f64) -> Option<bool> {
        self.0.material_at(p, tolerance)
    }
}

/// A probe of a body another kernel holds, by that kernel ([`solidcraft_kernel_api::HeldBody::probe`]):
/// its session on its own form, or the refusal "not supported" naming the kernel when it gives
/// none. The body is never read back as a solidcore record to be probed here: that would answer
/// for solidcore, not for the kernel holding it.
fn held_probe<T>(held: &dyn solidcraft_kernel_api::HeldBody, call: &'static str, f: impl FnOnce(&mut dyn BodyProbe) -> T) -> Result<T> {
    let mut f = Some(f);
    let mut out = None;
    let answered = held.probe(call, &mut |p: &mut dyn BodyProbe| {
        if let Some(f) = f.take() {
            out = Some(f(p));
        }
    });
    let kernel = held.backend();
    match answered {
        None => {
            let none = BackendError::Unsupported(format!("{call} on a body {kernel} holds: {kernel} gives no probe session"));
            Err(crate::failure::of_held(call, none))
        }
        Some(Err(e)) => Err(crate::failure::of_held(call, e)),
        Some(Ok(())) => out.ok_or_else(|| KernelError::Failed(format!("{call}: {kernel} answered without opening a probe session"))),
    }
}

impl Probes for Solidcore {
    type SurfaceEval = SurfaceEvaluator;

    fn zone_tolerance_for_size(&self, size: f64) -> f64 {
        zone_tolerance_for_size(size)
    }

    fn probe<T>(&self, body: &Body, call: &'static str, f: impl FnOnce(&mut dyn BodyProbe) -> T) -> Result<T> {
        if let Some(held) = body.held_body() {
            return held_probe(held, call, f);
        }
        let form = body.ops_body().ok_or_else(|| KernelError::Invalid(format!("{call}: the body has no exact form to probe")))?;
        let (ops, order) = &*form;
        ops.probe(order, call, |p| f(&mut Session(p))).map_err(|e| crate::body::ops_failure(call, e))
    }

    fn surface_eval(&self, surface: &Surface) -> Option<SurfaceEvaluator> {
        SurfaceEvaluator::new(surface)
    }

    fn surface_derivs(&self, surface: &SurfaceEvaluator, u: f64, v: f64) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
        surface.derivs(u, v)
    }

    fn surface_project(&self, surface: &SurfaceEvaluator, p: [f64; 3], accept: f64) -> Option<[f64; 2]> {
        surface.project(p, accept)
    }

    fn surface_net(&self, surface: &SurfaceEvaluator) -> Option<SplineNet> {
        surface.net().map(|n| SplineNet { degree: n.degree, count: n.count, knots: n.knots, ctrl: n.ctrl })
    }
}

#[cfg(test)]
mod tests {
    use solidcore_record::Vec3;
    use solidcore_record::brep::{Curve, Surface};
    use solidcraft_kernel_api::{Curves, Probes};

    use crate::backend::Solidcore;

    /// A ray along x through a 2 mm cube meets two faces, at x = 0 and x = 2, each facing out
    /// against or along the ray; the hit points lie on their faces; the centre is in the
    /// material and a point past the cube is not.
    #[test]
    fn a_ray_through_a_cube_meets_two_faces_that_face_out() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 2.0)).unwrap();
        let k = Solidcore;
        let (hits, normals, on, inside, outside, tol) = k
            .probe(&b, "probe test", |p| {
                let hits = p.ray_hits([-1.0, 1.0, 1.0], [1.0, 0.0, 0.0]).unwrap();
                let normals: Vec<_> = hits.iter().map(|h| p.outward_normal(h.face.unwrap(), h.point)).collect();
                let on = hits.iter().all(|h| p.lies_on_face(h.face.unwrap(), h.point, 1e-6));
                let tol = p.zone_tolerance();
                let mut c = p.classifier();
                (hits, normals, on, c.material_at([1.0, 1.0, 1.0], tol), c.material_at([5.0, 1.0, 1.0], tol), tol)
            })
            .unwrap();
        assert_eq!(hits.len(), 2, "{hits:?}");
        let mut xs: Vec<f64> = hits.iter().map(|h| h.point[0]).collect();
        xs.sort_by(f64::total_cmp);
        assert!((xs[0] - 0.0).abs() < 1e-9 && (xs[1] - 2.0).abs() < 1e-9, "{xs:?}");
        for (h, n) in hits.iter().zip(&normals) {
            let n = n.unwrap();
            let want = if h.point[0] < 1.0 { -1.0 } else { 1.0 };
            assert!((n[0] / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() - want).abs() < 1e-9, "{n:?}");
        }
        assert!(on);
        assert_eq!(inside, Some(true));
        assert_eq!(outside, Some(false));
        assert!(tol > 0.0 && tol < 1e-3);
        assert!(k.probe(&b, "probe test", |p| p.ray_hits([0.0; 3], [0.0; 3])).unwrap().is_none(), "a ray of no direction is refused");
    }

    /// A probe that panics inside the kernel's session comes back as the kernel's internal
    /// failure, not as a plain one, and the body stays usable for the next probe.
    #[test]
    fn a_panicking_probe_is_an_internal_failure() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 2.0)).unwrap();
        let k = Solidcore;
        let made = k.probe::<u8>(&b, "probe test", |_| panic!("probe test panic"));
        assert!(matches!(&made, Err(crate::KernelError::Internal(m)) if m.contains("probe test")), "{made:?}");
        assert!(k.probe(&b, "probe test", |p| p.zone_tolerance()).unwrap() > 0.0);
    }

    /// The zone tolerance of a 100 mm model is 1e-5 mm, a plane evaluates to its point and axes
    /// and projects a point onto its parameters, and a line's points are where its parameter says.
    #[test]
    fn sizes_surfaces_and_curves_evaluate_exactly() {
        let k = Solidcore;
        assert_eq!(k.zone_tolerance_for_size(100.0), 1e-5);
        let plane = Surface::Plane { origin: [1.0, 2.0, 3.0], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
        let e = k.surface_eval(&plane).unwrap();
        let (p, du, dv) = k.surface_derivs(&e, 2.0, 3.0).unwrap();
        assert_eq!((p, du, dv), ([3.0, 5.0, 3.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        let uv = k.surface_project(&e, [3.0, 5.0, 7.0], 1e-6).unwrap();
        assert!((uv[0] - 2.0).abs() < 1e-9 && (uv[1] - 3.0).abs() < 1e-9, "{uv:?}");
        assert!(k.surface_net(&e).is_none(), "a plane has no B-spline net");
        let line = Curve::Line { start: [0.0, 0.0, 0.0], end: [2.0, 0.0, 0.0] };
        assert_eq!(k.curve_points(&line, &[0.0, 0.5, f64::NAN]).unwrap(), vec![Some([0.0, 0.0, 0.0]), Some([1.0, 0.0, 0.0]), None]);
    }

    /// Through the probe, a wall scan of a 100x100x10 box's top face reads its centre as flat,
    /// one 10 mm wall.
    #[test]
    fn wall_scan_reaches_solidcore_through_the_probe() {
        use solidcraft_kernel_api::{WallQuery, WallVerdict};
        let b = crate::box_solid(Vec3::new(-50.0, -50.0, 0.0), Vec3::new(50.0, 50.0, 10.0)).unwrap();
        let scan = Solidcore
            .probe(&b, "wall scan", |p| {
                let top = p.ray_hits([0.0, 0.0, 20.0], [0.0, 0.0, -1.0])?.iter().min_by(|a, b| a.distance.total_cmp(&b.distance))?.face?;
                let q = WallQuery {
                    faces: vec![top],
                    origin: [0.0, 0.0, 10.0],
                    x: [1.0, 0.0, 0.0],
                    y: [0.0, -1.0, 0.0],
                    section_axis: [1.0, 0.0, 0.0],
                    reach: 50.0,
                    front: 5.0,
                    points: vec![[0.0, 0.0]],
                    lines: vec![],
                };
                p.wall_scan(&q)
            })
            .unwrap()
            .unwrap();
        assert_eq!(scan.points, vec![WallVerdict::Flat]);
        assert!((scan.thickness - 10.0).abs() < 1e-9, "{scan:?}");
    }
}
