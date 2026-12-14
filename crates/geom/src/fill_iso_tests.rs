use super::*;
use crate::linkage::surface_jet;
use cad_geom::det::DetMath;
use solidcraft_kernel_api::record::brep::{Curve, Frame, Surface};
use solidcraft_kernel_services::eval_surface::ExactSurface;

/// solidcore's surface evaluator behind kernel-api's trait, which [`surface_jet`] takes.
struct Exact<'a>(&'a ExactSurface);

impl solidcraft_kernel_api::eval::SurfaceEval for Exact<'_> {
    fn point(&self, uv: [f64; 2]) -> Option<Vec3> {
        self.0.point(uv)
    }
    fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        self.0.derivs(u, v)
    }
    fn partials(&self, u: f64, v: f64) -> Option<solidcraft_kernel_api::eval::Partials> {
        self.0.partials(u, v)
    }
    fn domain(&self) -> solidcraft_kernel_api::eval::ParamDomain {
        let solidcraft_kernel_services::eval_surface::Domain { range, period } = self.0.domain();
        solidcraft_kernel_api::eval::ParamDomain { range, period }
    }
    fn project(&self, p: Vec3, near: Option<[f64; 2]>, accept: f64) -> Option<[f64; 2]> {
        self.0.project(p, near, accept)
    }
    fn form(&self) -> solidcraft_kernel_api::eval::SurfaceForm<'_> {
        use solidcraft_kernel_api::eval::{FormFrame as F, SurfaceForm as S};
        use solidcraft_kernel_services::eval_surface::{Form, FormFrame};
        let frame = |f: FormFrame| F { origin: f.origin, x: f.x, y: f.y, z: f.z };
        match self.0.form() {
            Form::Plane { origin, du, dv } => S::Plane { origin, du, dv },
            Form::Cylinder { frame: f, radius } => S::Cylinder { frame: frame(f), radius },
            Form::Cone { frame: f, radius_at_origin, slope } => S::Cone { frame: frame(f), radius_at_origin, slope },
            Form::Sphere { frame: f, radius } => S::Sphere { frame: frame(f), radius },
            Form::Torus { frame: f, major, minor, tube } => S::Torus { frame: frame(f), major, minor, tube },
            Form::Nurbs { degree, knots, count, ctrl } => S::Nurbs { degree, knots, count, ctrl },
            Form::Other => S::Other,
        }
    }
}

/// A homogeneous point of an edge.
fn eval_edge_h(e: &IsoEdge, t: f64) -> SplineResult<HPoint> {
    Space::new(e.degree, e.knots.clone())?.eval(&e.homogeneous(), t, 0)
}

const R: f64 = 10.0;
/// The window's half-widths in longitude and latitude.
const ALPHA: f64 = 0.5;
const BETA: f64 = 0.35;

fn spec() -> IsoSpec<'static> {
    IsoSpec { tol: 1e-6, angle_tol: 0.05f64.to_radians(), crown: 0.0, corner_turn: 1f64.to_radians(), points: &[], strengths: &[] }
}

/// The arc of the circle about `frame`'s z of radius `r` from angle `a0` to `a1`, on its NURBS
/// form (rational quadratic quarter arcs, as SMLib holds circles); run backwards when `reverse`.
fn arc(frame: Frame, r: f64, [a0, a1]: [f64; 2], reverse: bool) -> IsoEdge {
    let (form, [t0, t1]) = solidcraft_kernel_api::forms::curve(&Curve::Circle { frame, radius: r }, [a0, a1]).unwrap();
    let Curve::RationalSpline { knots, homogeneous } = form else { panic!("a circle's form is rational") };
    let h: Vec<HPoint> = homogeneous.iter().map(|h| HPoint { x: h[0], y: h[1], z: h[2], w: h[3] }).collect();
    let p = knots.len() - h.len() - 1;
    let (mut knots, mut h) = segment(p, &knots, &h, t0, t1).unwrap();
    if reverse {
        knots = knots.iter().rev().map(|k| t0 + t1 - k).collect();
        h.reverse();
    }
    IsoEdge { degree: p, knots, points: h.iter().map(|q| q.project().unwrap()).collect(), weights: Some(h.iter().map(|q| q.w).collect()) }
}

fn frame(origin: Vec3, x: Vec3, y: Vec3) -> Frame {
    Frame { origin: [origin.x, origin.y, origin.z], x_axis: [x.x, x.y, x.z], y_axis: [y.x, y.y, y.z] }
}

/// A window in a sphere of radius `R` about the origin: longitudes `±ALPHA`, latitudes `±BETA`;
/// the bottom latitude east, the east meridian up, the top latitude west, the west meridian down.
fn window() -> Vec<IsoEdge> {
    let radial = |u: f64| Vec3::new(u.det_cos(), u.det_sin(), 0.0);
    let latitude = |v: f64| frame(Vec3::Z * (R * v.det_sin()), Vec3::X, Vec3::Y);
    let meridian = |u: f64| frame(Vec3::ZERO, radial(u), Vec3::Z);
    vec![
        arc(latitude(-BETA), R * BETA.det_cos(), [-ALPHA, ALPHA], false),
        arc(meridian(ALPHA), R, [-BETA, BETA], false),
        arc(latitude(BETA), R * BETA.det_cos(), [-ALPHA, ALPHA], true),
        arc(meridian(-ALPHA), R, [-BETA, BETA], true),
    ]
}

/// The sphere round the window, met with continuity `order` (1 … 4): its outward normal, the way
/// it leaves into the window, and its jet.
fn sphere_beside(edges: &[IsoEdge], order: usize) -> impl FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String> + '_ {
    let sphere = ExactSurface::new(&Surface::Sphere { frame: frame(Vec3::ZERO, Vec3::X, Vec3::Y), radius: R }).unwrap();
    move |k, ts| {
        let e = &edges[k];
        ts.iter()
            .map(|t| {
                let p = eval_edge_h(e, *t).unwrap().project().unwrap();
                let uv = [p.y.det_atan2(p.x), (p.z / R).clamp(-1.0, 1.0).det_asin()];
                let (_, su, sv) = sphere.derivs(uv[0], uv[1]).unwrap();
                let normal = su.cross(sv).normalized().unwrap();
                let leave = match k {
                    0 => sv.normalized().unwrap(),
                    1 => su.normalized().unwrap() * -1.0,
                    2 => sv.normalized().unwrap() * -1.0,
                    _ => su.normalized().unwrap(),
                };
                let jet = (order >= 2).then(|| surface_jet(&Exact(&sphere), uv, normal, leave, order).unwrap());
                Ok(Some(Across { leave, normal, bend: None, jet }))
            })
            .collect()
    }
}

/// How far the fill strays from the sphere, over a grid of each patch.
fn off_sphere(fill: &IsoFill) -> f64 {
    let mut worst = 0.0f64;
    for p in &fill.patches {
        for i in 0..=16 {
            for j in 0..=16 {
                let q = p.surface.eval(i as f64 / 16.0, j as f64 / 16.0).unwrap();
                worst = worst.max((q.len() - R).abs());
            }
        }
    }
    worst
}

/// The fill's one patch as a surface record, to be evaluated independently of the fill.
fn record(fill: &IsoFill) -> ExactSurface {
    let s = &fill.patches[0].surface;
    let [nu, nv] = s.count();
    let homogeneous = (0..nu).map(|i| (0..nv).map(|j| s.point(i, j)).map(|h| [h.x, h.y, h.z, h.w]).collect()).collect();
    let [u_knots, v_knots] = s.knots().clone();
    ExactSurface::new(&Surface::RationalSpline { u_knots, v_knots, homogeneous }).unwrap()
}

/// The largest jump of order `k` (2 … 4) across the window's edges, clear of the corners: the
/// fill's linkage curves (its exact partials across each edge) against the sphere's jet of order
/// `k`, per unit length of their foot, as `crate::linkage` defines it.
fn jump(fill: &IsoFill, edges: &[IsoEdge], k: usize) -> f64 {
    let surface = record(fill);
    let mut beside = sphere_beside(edges, k);
    let mut worst = 0.0f64;
    for (side, edge) in edges.iter().enumerate() {
        let [a, b] = edge.domain();
        for i in 1..40 {
            let f = i as f64 / 40.0;
            if !(CORNER_SHARE..=1.0 - CORNER_SHARE).contains(&f) {
                continue;
            }
            let across = beside(side, &[a + (b - a) * f]).unwrap()[0].unwrap();
            let (uv, (du, dv, sign)) = station_on(side, f);
            let d = surface.partials(uv[0], uv[1]).unwrap();
            let c: Vec<Vec3> = (1..=k).map(|m| d[m * du][m * dv] * sign.det_powi(m as i32)).collect();
            let (n, t, w) = (across.normal, across.normal.cross(across.leave), across.leave);
            let x: Vec<[f64; 2]> = c.iter().map(|d| [d.dot(t), d.dot(w)]).collect();
            let want = across.jet.unwrap().targets(&x).unwrap()[k - 2];
            let foot = (c[0] - n * c[0].dot(n)).len();
            worst = worst.max(((n.dot(c[k - 1]) - want) / foot.det_powi(k as i32)).abs());
        }
    }
    worst
}

/// A window in a sphere, bounded by four circular arcs (rational edges), filled G1 … G4. Each
/// fill of order n holds its jumps of orders 2 … n, by its own report and by an independent
/// reading of its record; the jump of order n + 1 it leaves to its energy is many times larger.
/// (The sphere itself is not in the fill's space, whose weights are a Coons blend and the
/// sphere's a product, so the orders a fill is not asked for do leave jumps.)
#[test]
fn a_sphere_window_on_rational_arcs_holds_each_order_asked_and_not_the_next() {
    let edges = window();
    for order in 1..=4 {
        let fill = iso_fill(&edges, &mut sphere_beside(&edges, order), &spec()).unwrap();
        let a = fill.achieved;
        let measured: Vec<f64> = (2..=4).map(|k| jump(&fill, &edges, k)).collect();
        eprintln!(
            "G{order}: degree {}, {} control points a side, normals within {:.2e}°, reported jumps {:?}, read off the record (G2, G3, G4) {measured:?}, off the sphere {:.2e}",
            fill.patches[0].surface.degree()[0],
            fill.patches[0].surface.count()[0],
            a.normal_deviation.to_degrees(),
            a.jumps,
            off_sphere(&fill)
        );
        assert!(a.normal_deviation <= spec().angle_tol);
        // Each order held within the angle tolerance over the window's size, by the fill's own
        // report and by the independent reading of its record (at other stations, so within
        // twice that).
        let size = {
            let mut all = edges.iter().flat_map(|e| e.points.iter().copied());
            let first = all.next().unwrap();
            let (lo, hi) = all.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
            lo.dist(hi)
        };
        for k in 2..=order {
            let (reported, read) = (turn(a.jumps[k], k, size), turn(measured[k - 2], k, size));
            assert!(reported <= spec().angle_tol, "G{order}: order {k} reported {reported:e}");
            assert!(read <= 2.0 * spec().angle_tol, "G{order}: order {k} read {read:e}");
        }
        if (2..4).contains(&order) {
            let (held, next) = (measured[order - 2], measured[order - 1]);
            assert!(next > 10.0 * held.max(1e-12), "G{order} leaves order {} to the energy: {next:e} vs {held:e}", order + 1);
        }
        // Not the sphere (nothing asks for it), but a cap over the window, not a dent.
        assert!(off_sphere(&fill) < 0.05 * R, "G{order} near the sphere: {}", off_sphere(&fill));
    }
}

#[test]
fn hostile_edges_are_refused() {
    let edges = window();
    let ok = |e: &[IsoEdge]| iso_fill(e, &mut sphere_beside(e, 2), &spec());
    let mut bad = edges.clone();
    bad[1].weights = Some(vec![-1.0; bad[1].points.len()]);
    assert!(ok(&bad).is_err(), "a negative weight");
    let mut bad = edges.clone();
    bad[1].weights = Some(vec![1.0]);
    assert!(ok(&bad).is_err(), "a weight count that does not match");
    let mut bad = edges.clone();
    if let Some(w) = bad[0].weights.as_mut() {
        w[0] = f64::NAN;
    }
    assert!(ok(&bad).is_err(), "a weight that is not a number");
    // One edge's start weight doubled alone (its curve changes, and its corner disagrees).
    let mut bad = edges.clone();
    if let Some(w) = bad[0].weights.as_mut() {
        w[0] *= 2.0;
    }
    assert!(matches!(ok(&bad), Err(SplineError::Unsupported(_))), "corner weights that cannot agree");
    // A jet above G4.
    let mut beside = sphere_beside(&edges, 4);
    let mut too_high = |k: usize, ts: &[f64]| -> Result<Vec<Option<Across>>, String> {
        let mut got = beside(k, ts)?;
        for a in got.iter_mut().flatten() {
            if let Some(j) = a.jet.as_mut() {
                j.order = 5;
            }
        }
        Ok(got)
    };
    assert!(iso_fill(&edges, &mut too_high, &spec()).is_err());
}

/// The rational basis's derivatives (the Leibniz rule on `w N N = R W`) against central
/// differences of the derivative one order lower, on the sphere window's patch.
#[test]
fn a_rational_patch_s_derivatives_are_its_differences() {
    let edges = window();
    let q = Quilt::new(&edges, &loop_sides(&edges, spec().corner_turn).0, false, &[Vec::new(), Vec::new()], 3).unwrap();
    let p = &q.patches[0];
    assert!(p.rational);
    let (u, v, h) = (0.3, 0.6, 1e-5);
    for (du, dv) in [(1, 0), (0, 1), (2, 0), (0, 2), (1, 1), (3, 0), (0, 3)] {
        let exact = p.eval(u, v, du, dv).unwrap();
        let (lu, lv) = if du > 0 { (du - 1, dv) } else { (du, dv - 1) };
        let (a, b) = if du > 0 { ((u + h, v), (u - h, v)) } else { ((u, v + h), (u, v - h)) };
        let differences = (p.eval(a.0, a.1, lu, lv).unwrap() - p.eval(b.0, b.1, lu, lv).unwrap()) * (0.5 / h);
        assert!(exact.dist(differences) < 1e-5 * exact.len().max(1.0), "∂({du}, {dv}): {exact:?} vs {differences:?}");
    }
}

/// The four quarter arcs of the circle of radius `r` about z at height `z`, on their NURBS form.
fn circle_quarters(z: f64, r: f64) -> Vec<IsoEdge> {
    let f = frame(Vec3::Z * z, Vec3::X, Vec3::Y);
    let q = std::f64::consts::FRAC_PI_2;
    (0..4).map(|k| arc(f.clone(), r, [k as f64 * q, (k + 1) as f64 * q], false)).collect()
}

/// Neighbours given by a normal and a leave direction at each point of the loop.
fn beside_by<'a>(
    edges: &'a [IsoEdge],
    frame_at: impl Fn(Vec3) -> (Vec3, Vec3) + 'a,
) -> impl FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String> + 'a {
    move |k, ts| {
        ts.iter()
            .map(|t| {
                let p = eval_edge_h(&edges[k], *t).map_err(|e| e.to_string())?.project().ok_or("a point at infinity")?;
                let (normal, leave) = frame_at(p);
                Ok(Some(Across { leave, normal, bend: None, jet: None }))
            })
            .collect()
    }
}

#[test]
fn a_spoke_compares_normal_curvature_with_different_parameter_speeds() {
    // Both patches have height (x² + k y²)/2. Along y = 0 the transverse curvature
    // is k / sqrt(1 + x²), independent of the shear and speed of their parameters.
    let panel = |direction: f64, speed: f64, shear: f64, k: f64| {
        let space = Space::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let net = (0..3)
            .flat_map(|j| {
                (0..3).map(move |i| {
                    let u = i as f64 * 0.5;
                    let v = j as f64 * 0.5;
                    let origin = if direction > 0.0 { 0.0 } else { 1.0 };
                    let offset = direction * u + shear * v;
                    let uu = if i == 2 { 1.0 } else { 0.0 };
                    let vv = if j == 2 { 1.0 } else { 0.0 };
                    let x2 = origin * (origin + 2.0 * offset) + uu + 2.0 * direction * shear * u * v + shear * shear * vv;
                    Vec3::new(origin + offset, speed * v, 0.5 * (x2 + k * speed * speed * vv))
                })
            })
            .collect();
        let basis = TensorBasis::new([2, 2], [space.knots().to_vec(), space.knots().to_vec()], vec![1.0; 9]).unwrap();
        Patch { spaces: [space.clone(), space], net, basis, rational: false, pole: false }
    };
    let seam = Seam { a: (0, 0), b: (1, 0), alpha: [0.0; 2], beta: [1.0; 2], ends: [SpokeEnd::Inner(0), SpokeEnd::Inner(1)] };
    for (curvature, expected) in [(0.25, 0.0), (0.75, -0.5)] {
        let mut quilt = Quilt {
            patches: vec![panel(1.0, 2.0, -0.5, 0.25), panel(-1.0, -3.0, 1.5, curvature)],
            slots: vec![(0..9).map(Some).collect(), (9..18).map(Some).collect()],
            unknowns: 18,
            pieces: Vec::new(),
            spokes: vec![seam],
            inner: Vec::new(),
            layout: Layout::Centre,
        };
        for t in [0.15, 0.5, 0.85] {
            let (row, measured) = seam.curvature_row(&quilt, t, [0.5, 0.5], true).unwrap().unwrap();
            let difference: f64 = row.terms.iter().map(|term| term.along.dot(quilt.patches[term.patch].at(term.i, term.j))).sum();
            let expected = expected / (1.0 + t * t).sqrt();
            assert!((difference - expected).abs() < 1e-12, "{t}: {difference} vs {expected}");
            assert!((measured - expected).abs() < 1e-12);
        }
        let current: Vec<_> = quilt.patches.iter().flat_map(|p| p.net.iter().copied()).collect();
        let conditions: Vec<_> = (1..=5).map(|i| seam.curvature_row(&quilt, i as f64 / 6.0, [0.5, 0.5], true).unwrap().unwrap().0).collect();
        let energy: Vec<_> = quilt.patches.iter().map(|p| energy(p, 2).unwrap()).collect();
        let corrected = solve_spoke_correction(&mut quilt, &[], &current, &conditions, &energy, 1e-12, current[0]).unwrap();
        quilt.set(&corrected);
        assert_eq!(&current[..6], &corrected[..6]);
        assert_eq!(&current[9..15], &corrected[9..15]);
        assert!(spoke_curvature_jumps(&quilt, 23, SPOKE_CHECK_MARGIN).unwrap().peak < 1e-6);
    }
}

#[test]
fn a_fast_normal_turn_is_distinguished_from_a_fold() {
    let space = Space::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
    let basis = TensorBasis::new([2, 2], [space.knots().to_vec(), space.knots().to_vec()], vec![1.0; 9]).unwrap();
    // The turn is halfway between two grid samples. In the first surface x = u keeps
    // the Jacobian nonzero everywhere. With x constant it vanishes at the turn.
    let turn = 11.5 / FOLD_SAMPLES as f64;
    let heights = [0.0, -100.0 * turn, 100.0 * (1.0 - 2.0 * turn)];
    let net = |width: f64| (0..3).flat_map(|j| (0..3).map(move |i| Vec3::new(width * i as f64 / 2.0, j as f64 / 2.0, heights[i]))).collect();
    let mut patch = Patch { spaces: [space.clone(), space], net: net(1.0), basis, rational: false, pole: false };
    let before = patch.normal(11.0 / FOLD_SAMPLES as f64, 0.5).unwrap();
    let after = patch.normal(12.0 / FOLD_SAMPLES as f64, 0.5).unwrap();
    assert!(before.dot(after) < 0.0, "the coarse grid sees an obtuse angle");
    assert!(!folds(&patch), "a regular parabolic panel turns through more than 90° in one grid interval");
    patch.net = net(0.0);
    assert!(folds(&patch), "the two sides of the planar fold have opposite normals");
}

#[test]
fn a_narrow_sector_does_not_limit_the_other_sectors_step() {
    let space = Space::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
    let basis = TensorBasis::new([2, 2], [space.knots().to_vec(), space.knots().to_vec()], vec![1.0; 9]).unwrap();
    let plane = Patch {
        spaces: [space.clone(), space],
        net: (0..9).map(|id| Vec3::new((id % 3) as f64 * 0.5, (id / 3) as f64 * 0.5, 0.0)).collect(),
        basis,
        rational: false,
        pole: false,
    };
    let mut quilt = Quilt {
        patches: vec![plane.clone(), plane],
        slots: vec![(0..9).map(Some).collect(), (9..18).map(Some).collect()],
        unknowns: 18,
        pieces: Vec::new(),
        spokes: Vec::new(),
        inner: Vec::new(),
        layout: Layout::Centre,
    };
    let original: Vec<_> = quilt.patches.iter().flat_map(|p| p.net.iter().copied()).collect();
    let mut candidate = original.clone();
    candidate[4].x = -4.0;
    candidate[13].z = 0.125;
    quilt.set(&candidate);
    assert!(folds(&quilt.patches[0]));
    assert!(!folds(&quilt.patches[1]));
    let accepted = regular_spoke_step(&mut quilt, &original, &candidate, &valid_iso_candidate);
    assert!(accepted[4].x > candidate[4].x && accepted[4].x < original[4].x);
    assert_eq!(accepted[13], candidate[13]);
    quilt.set(&accepted);
    assert!(!quilt.patches.iter().any(folds));
}

fn record_surface(surface: &NurbsSurface) -> Surface {
    Surface::RationalSpline {
        u_knots: surface.knots()[0].clone(),
        v_knots: surface.knots()[1].clone(),
        homogeneous: (0..surface.count()[0])
            .map(|i| (0..surface.count()[1]).map(|j| surface.point(i, j)).map(|h| [h.x, h.y, h.z, h.w]).collect())
            .collect(),
    }
}

fn valid_iso_candidate(surface: &NurbsSurface) -> bool {
    solidcraft_kernel_services::form_fill::regularity::valid_surface(&record_surface(surface))
}

/// Whether any patch of the fill folds (its normal reverses between neighbouring samples).
fn any_fold(fill: &IsoFill) -> bool {
    fill.patches.iter().any(|p| {
        let s = ExactSurface::new(&record_surface(&p.surface)).unwrap();
        let n = 48;
        let normal = |i: usize, j: usize| {
            let (_, su, sv) = s.derivs(i as f64 / n as f64, j as f64 / n as f64).unwrap();
            su.cross(sv).normalized()
        };
        (0..=n).any(|i| {
            (0..=n).any(|j| {
                let Some(a) = normal(i, j) else { return false };
                [(i + 1, j), (i, j + 1)].iter().any(|&(k, l)| k <= n && l <= n && normal(k, l).is_some_and(|b| a.dot(b) <= 0.0))
            })
        })
    })
}

/// A tube's end: the circle in four quarter arcs, G1 to the tube's wall (its normal radial, the
/// wall going on upwards). Every vertex of the loop is smooth: the cross derivative of a side
/// there is the next side's tangent, along the edge itself.
#[test]
fn a_tube_end_capped_g1_holds_the_wall_and_does_not_fold() {
    let edges = circle_quarters(30.0, 10.0);
    let radial = |p: Vec3| (Vec3::new(p.x, p.y, 0.0).normalized().unwrap(), Vec3::Z);
    let s = IsoSpec { tol: 2e-5, ..spec() };
    let fill = iso_fill(&edges, &mut beside_by(&edges, radial), &s).unwrap();
    eprintln!("tube end g1: {} patches, {:?}", fill.patches.len(), fill.achieved);
    assert!(fill.achieved.normal_excess <= s.angle_tol);
    assert!(!any_fold(&fill), "the cap folds");
    // No corner of the loop: four patches round it and one inside, none with a flat corner
    // (two derivatives parallel), which a patch on the circle's own quarters would have.
    assert_eq!(fill.patches.len(), 5, "the ring and the inner patch");
    for (k, p) in fill.patches.iter().enumerate() {
        for c in [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]] {
            let (angle, ..) = corner_angle(p, c);
            assert!(angle > 0.5 && angle < 179.5, "patch {k}: a flat corner at {c:?}: {angle}°");
        }
    }
    // A crown fills the middle out of the tube, the inner patch whole.
    let crowned = iso_fill(&edges, &mut beside_by(&edges, radial), &IsoSpec { crown: 0.1, ..s }).unwrap();
    let top = |f: &IsoFill| f.patches[4].surface.eval(0.5, 0.5).unwrap().z;
    assert!(top(&crowned) > top(&fill) + 0.5, "{} {}", top(&crowned), top(&fill));
}

#[test]
fn a_round_fill_with_mixed_boundary_orders_keeps_the_exact_rim() {
    let edges = circle_quarters(6.0, 8.0);
    let sphere = ExactSurface::new(&Surface::Sphere { frame: frame(Vec3::ZERO, Vec3::X, Vec3::Y), radius: R }).unwrap();
    let mut across = |k: usize, ts: &[f64]| {
        ts.iter()
            .map(|&t| {
                if k == 0 {
                    return Ok(None);
                }
                let p = eval_edge_h(&edges[k], t).unwrap().project().unwrap();
                let uv = [p.y.det_atan2(p.x), (p.z / R).det_asin()];
                let (_, su, sv) = sphere.derivs(uv[0], uv[1]).unwrap();
                let normal = su.cross(sv).normalized().unwrap();
                let leave = sv.normalized().unwrap();
                let jet = (k > 1).then(|| surface_jet(&Exact(&sphere), uv, normal, leave, 2).unwrap());
                Ok(Some(Across { normal, leave, bend: None, jet }))
            })
            .collect()
    };
    let fill = iso_fill(&edges, &mut across, &spec()).unwrap();
    assert_eq!(fill.patches.len(), 5);
    assert!(fill.achieved.normal_excess <= spec().angle_tol);
    assert!(!any_fold(&fill));
    for patch in &fill.patches {
        for side in &patch.sides {
            let IsoSide::Edge { edge, from, to, uv: [a, b] } = *side else { continue };
            for f in [0.0, 0.13, 0.5, 0.87, 1.0] {
                let rim = eval_edge_h(&edges[edge], from + (to - from) * f).unwrap().project().unwrap();
                let point = patch.surface.eval(a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f).unwrap();
                assert!(rim.dist(point) < 1e-10);
            }
        }
    }
}

/// The angle (degrees) between a patch's two derivatives at a corner of its square, and their
/// lengths.
fn corner_angle(p: &IsoPatch, uv: [f64; 2]) -> (f64, f64, f64) {
    let s = ExactSurface::new(&Surface::RationalSpline {
        u_knots: p.surface.knots()[0].clone(),
        v_knots: p.surface.knots()[1].clone(),
        homogeneous: (0..p.surface.count()[0])
            .map(|i| (0..p.surface.count()[1]).map(|j| p.surface.point(i, j)).map(|h| [h.x, h.y, h.z, h.w]).collect())
            .collect(),
    })
    .unwrap();
    let (_, su, sv) = s.derivs(uv[0], uv[1]).unwrap();
    let cos = su.dot(sv) / (su.len() * sv.len());
    (cos.clamp(-1.0, 1.0).det_acos().to_degrees(), su.len(), sv.len())
}

/// Loops of five to eight sides about a centre on a wavy rim: at the centre every
/// patch has a proper corner (its two derivatives neither vanishing nor parallel). Parametric C1
/// across the spokes cannot give that for N other than a multiple of four: it asks the spokes'
/// tangents at the centre `d_{k−1} + d_{k+1} = 0`, which only `d = 0` meets.
#[test]
fn patches_about_a_centre_have_proper_corners_there() {
    for n in 5..=8usize {
        let corners: Vec<Vec3> = (0..n)
            .map(|k| {
                let a = 0.3 + k as f64 * std::f64::consts::TAU / n as f64;
                Vec3::new(20.0 * a.det_cos(), 20.0 * a.det_sin(), 3.0 * (2.0 * a).det_sin())
            })
            .collect();
        // Quadratic edges bowed up out of the rim's surface.
        let edges: Vec<IsoEdge> = (0..n)
            .map(|k| {
                let (a, b) = (corners[k], corners[(k + 1) % n]);
                IsoEdge { degree: 2, knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![a, (a + b) * 0.5 + Vec3::Z * 2.0, b], weights: None }
            })
            .collect();
        let mut g0 = |_k: usize, ts: &[f64]| -> Result<Vec<Option<Across>>, String> { Ok(vec![None; ts.len()]) };
        let fill = iso_fill(&edges, &mut g0, &IsoSpec { tol: 2e-5, ..spec() }).unwrap();
        let worst = fill
            .patches
            .iter()
            .map(|p| corner_angle(p, [1.0, 1.0]))
            .fold((180.0f64, f64::MAX), |(a, l), (b, x, y)| (a.min(b).min(180.0 - b), l.min(x).min(y)));
        eprintln!("{n} sides: at the centre the patches' corners are at least {:.2}° from flat, derivatives at least {:.3e} long", worst.0, worst.1);
        assert!(worst.0 > 0.5 && worst.1 > 1e-3, "{n} sides: a flat corner at the centre {worst:?}");
    }
}

/// Half a round post's side, as SMLib holds it: its half circles are each two arcs, split at the
/// cylinder's seam (35.12° round), so the loop has six edges but four corners. The seam vertices,
/// where the loop runs straight on, are not corners of the region: one patch on four sides, each
/// edge a straight line on its stretch of a side, and no flat corner.
#[test]
fn a_loop_whose_edges_run_straight_on_at_seams_is_one_patch_on_its_corners() {
    let seam = 35.12f64.to_radians();
    let h = std::f64::consts::FRAC_PI_2;
    let (bottom, top) = (frame(Vec3::ZERO, Vec3::X, Vec3::Y), frame(Vec3::Z * 20.0, Vec3::X, Vec3::Y));
    let line = |a: Vec3, b: Vec3| IsoEdge { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![a, b], weights: None };
    let edges = vec![
        arc(bottom.clone(), 10.0, [seam, h], false),
        line(Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 20.0)),
        arc(top.clone(), 10.0, [seam, h], true),
        arc(top, 10.0, [-h, seam], true),
        line(Vec3::new(0.0, -10.0, 20.0), Vec3::new(0.0, -10.0, 0.0)),
        arc(bottom, 10.0, [-h, seam], false),
    ];
    let mut g0 = |_k: usize, ts: &[f64]| -> Result<Vec<Option<Across>>, String> { Ok(vec![None; ts.len()]) };
    let fill = iso_fill(&edges, &mut g0, &IsoSpec { tol: 2e-5, ..spec() }).unwrap();
    assert_eq!(fill.patches.len(), 1, "four corners, one patch");
    let sides = &fill.patches[0].sides;
    assert_eq!(sides.len(), 6, "every edge on the patch's boundary");
    // Round the square, each edge from where the one before it ends.
    let uv = |s: &IsoSide| match s {
        IsoSide::Edge { uv, .. } | IsoSide::Spoke { uv, .. } => *uv,
    };
    for (a, b) in sides.iter().zip(sides.iter().cycle().skip(1)) {
        assert_eq!(uv(a)[1], uv(b)[0], "{sides:?}");
    }
    assert!(!any_fold(&fill), "the patch folds");
    // Its corners are the loop's four, none flat.
    for c in [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]] {
        let (angle, ..) = corner_angle(&fill.patches[0], c);
        assert!(angle > 0.5 && angle < 179.5, "a flat corner at {c:?}: {angle}°");
    }
}

/// A crown fills the middle out to the side the neighbours' normals face, whichever way the
/// patch itself is parameterised: the sphere window, its neighbours' normals outward, rises away
/// from the centre; given them inward, it sinks.
#[test]
fn a_crown_fills_out_to_the_side_the_neighbours_face() {
    let edges = window();
    let middle = |f: &IsoFill| f.patches[0].surface.eval(0.5, 0.5).unwrap().len();
    let plain = middle(&iso_fill(&edges, &mut sphere_beside(&edges, 1), &spec()).unwrap());
    let crowned = IsoSpec { crown: 0.1, ..spec() };
    let out = middle(&iso_fill(&edges, &mut sphere_beside(&edges, 1), &crowned).unwrap());
    let mut inward = {
        let mut beside = sphere_beside(&edges, 1);
        move |k: usize, ts: &[f64]| -> Result<Vec<Option<Across>>, String> {
            Ok(beside(k, ts)?.into_iter().map(|a| a.map(|a| Across { normal: a.normal * -1.0, ..a })).collect())
        }
    };
    let sunk = middle(&iso_fill(&edges, &mut inward, &crowned).unwrap());
    eprintln!("the window's middle {plain:.4} from the centre, crowned {out:.4}, crowned to inward neighbours {sunk:.4}");
    assert!(out > plain + 0.1 && sunk < plain - 0.1, "{plain} {out} {sunk}");
}

/// The same loop fills to the same bits every time, about a centre and in a ring (a design is
/// rebuilt on reading it back, and must come back the same surface).
#[test]
fn a_fill_is_the_same_to_the_last_bit_every_time() {
    let tube = circle_quarters(30.0, 10.0);
    let radial = |p: Vec3| (Vec3::new(p.x, p.y, 0.0).normalized().unwrap(), Vec3::Z);
    let s = IsoSpec { tol: 2e-5, ..spec() };
    let ring = |_: usize| iso_fill(&tube, &mut beside_by(&tube, radial), &s).unwrap();
    let corners: Vec<Vec3> =
        (0..6).map(|k| Vec3::new((k as f64 * 1.047).det_cos(), (k as f64 * 1.047).det_sin(), 0.0) * 20.0 + Vec3::Z * (k % 2) as f64).collect();
    let hexagon: Vec<IsoEdge> = (0..6)
        .map(|k| {
            let (a, b) = (corners[k], corners[(k + 1) % 6]);
            IsoEdge { degree: 2, knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![a, (a + b) * 0.5 + Vec3::Z * 2.0, b], weights: None }
        })
        .collect();
    let mut g0 = |_k: usize, ts: &[f64]| -> Result<Vec<Option<Across>>, String> { Ok(vec![None; ts.len()]) };
    let centre = |g0: &mut dyn FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String>| iso_fill(&hexagon, g0, &s).unwrap();
    let (a, b) = (ring(0), ring(1));
    assert_eq!(a.patches, b.patches, "the ring");
    let (a, b) = (centre(&mut g0), centre(&mut g0));
    assert_eq!(a.patches, b.patches, "about a centre");
}

#[test]
fn a_zero_unknown_g0_patch_measures_guides_before_accepting_the_initial_surface() {
    let corners = [Vec3::new(0.0, 0.0, 2.0), Vec3::new(10.0, 0.0, 2.0), Vec3::new(10.0, 10.0, 2.0), Vec3::new(0.0, 10.0, 2.0)];
    let edges = (0..4)
        .map(|i| IsoEdge { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![corners[i], corners[(i + 1) % 4]], weights: None })
        .collect::<Vec<_>>();
    let (sides, _) = loop_sides(&edges, 1f64.to_radians());
    let quilt = Quilt::new(&edges, &sides, false, &[Vec::new(), Vec::new()], 1).unwrap();
    assert_eq!(quilt.unknowns, 0);
    let points = [Vec3::new(5.0, 5.0, 3.0)];
    let (quilt, report, _) = solve(quilt, &[], &IsoSpec { points: &points, ..spec() }, &valid_iso_candidate).unwrap();
    assert!((report.point_deviation - 1.0).abs() < 1e-10, "an unsolved guide cannot be reported as zero error");
    assert!((quilt.patches[0].eval(0.5, 0.5, 0, 0).unwrap().z - 2.0).abs() < 1e-10);
    let fill = iso_fill(&edges, &mut |_, ts| Ok(vec![None; ts.len()]), &IsoSpec { points: &points, ..spec() }).unwrap();
    assert!(fill.achieved.point_deviation <= spec().tol);
    assert!(fill.patches[0].surface.eval(0.5, 0.5).unwrap().dist(points[0]) <= spec().tol);
    assert!(fill.patches[0].surface.degree().iter().all(|p| *p >= 2));
    for guide in [points[0], Vec3::new(5.7, 4.6, 3.0)] {
        let fill = iso_fill(&edges, &mut |_, ts| Ok(vec![None; ts.len()]), &IsoSpec { points: &[guide], ..spec() }).unwrap();
        let p = &fill.patches[0];
        assert!(fill.achieved.point_deviation <= spec().tol);
        assert!(!any_fold(&fill));
        for (side, edge) in edges.iter().enumerate() {
            for i in 0..=24 {
                let t = i as f64 / 24.0;
                let (uv, _) = station_on(side, t);
                assert!(p.surface.eval(uv[0], uv[1]).unwrap().dist(eval_edge_h(edge, t).unwrap().project().unwrap()) < 1e-10);
            }
        }
    }
}

#[test]
fn a_crowned_fill_cannot_report_a_pre_crown_guide_measurement() {
    let corners = [Vec3::ZERO, Vec3::X * 10.0, Vec3::new(10.0, 10.0, 0.0), Vec3::Y * 10.0];
    let edges = (0..4)
        .map(|i| IsoEdge { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![corners[i], corners[(i + 1) % 4]], weights: None })
        .collect::<Vec<_>>();
    let result = iso_fill(&edges, &mut |_, ts| Ok(vec![None; ts.len()]), &IsoSpec { points: &[Vec3::new(5.0, 5.0, 3.0)], crown: 0.05, ..spec() });
    assert!(matches!(result, Err(SplineError::Invalid(message)) if message.contains("crowned fill")));
}

#[test]
fn a_square_g1_cap_leaves_incompatible_corner_conditions_out_and_stays_regular() {
    let corners = [Vec3::new(0.0, 0.0, 2.0), Vec3::new(10.0, 0.0, 2.0), Vec3::new(10.0, 10.0, 2.0), Vec3::new(0.0, 10.0, 2.0)];
    let edges = (0..4)
        .map(|i| IsoEdge { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![corners[i], corners[(i + 1) % 4]], weights: None })
        .collect::<Vec<_>>();
    let normals = [-Vec3::Y, Vec3::X, Vec3::Y, -Vec3::X];
    for guide in [Vec3::new(5.0, 5.0, 7.0), Vec3::new(5.3, 4.8, 3.0)] {
        let mut across = |k: usize, ts: &[f64]| Ok(vec![Some(Across { normal: normals[k], leave: Vec3::Z, bend: None, jet: None }); ts.len()]);
        let fill = iso_fill(&edges, &mut across, &IsoSpec { points: &[guide], ..spec() }).unwrap();
        assert!(fill.achieved.point_deviation <= spec().tol);
        assert!(fill.achieved.normal_deviation <= spec().angle_tol);
        assert!(!any_fold(&fill), "a corner conflict must not pinch the surface");
        let p = &fill.patches[0];
        for (side, normal) in normals.iter().enumerate() {
            for i in 0..37 {
                let t = CLASH_SHARE + (1.0 - 2.0 * CLASH_SHARE) * (i as f64 + 0.37) / 37.0;
                let (uv, _) = station_on(side, t);
                let (_, u, v) = p.surface.derivs(uv).unwrap();
                let actual = u.cross(v).normalized().unwrap();
                assert!(actual.dot(*normal).abs().clamp(0.0, 1.0).det_acos() <= spec().angle_tol, "side {side}, t={t}");
            }
        }
        for uv in [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]] {
            let (angle, u, v) = corner_angle(p, uv);
            assert!((angle - 90.0).abs() < 1e-6 && u > 1.0 && v > 1.0, "{angle}, {u}, {v}");
        }
        for (side, edge) in edges.iter().enumerate() {
            for i in 0..=24 {
                let t = i as f64 / 24.0;
                let (uv, _) = station_on(side, t);
                assert!(p.surface.eval(uv[0], uv[1]).unwrap().dist(eval_edge_h(edge, t).unwrap().project().unwrap()) < 1e-10);
            }
        }
    }
    let corner = Asked::near(1, [(Some(0), 0.02), (None, 1.0)]);
    assert_eq!(corner.order(), 0, "G1 is incompatible with both fixed corner tangents");
    assert!(!corner.held);
    let transition = Asked::near(1, [(Some(0), 1.5 * CLASH_SHARE), (None, 1.0)]);
    assert_eq!(transition.order(), 1);
    assert!(transition.fade > 0.0 && transition.fade < 1.0 && transition.held);
}

/// A fill is the same wherever the loop is: the tube end G1 (rational arcs) and a square through
/// a guide point, built about the origin and again a metre and a kilometre away, are the same
/// surfaces moved. Solved about the world origin, the far tube ends came out 0.005 mm and 7 mm off.
#[test]
fn a_fill_far_from_the_origin_is_the_fill_near_it_moved() {
    let q = std::f64::consts::FRAC_PI_2;
    let square = [Vec3::new(0.0, 0.0, 2.0), Vec3::new(10.0, 0.0, 2.0), Vec3::new(10.0, 10.0, 2.0), Vec3::new(0.0, 10.0, 2.0)];
    let fill = |shift: Vec3, guided: bool| -> IsoFill {
        if guided {
            let edges: Vec<IsoEdge> = (0..4)
                .map(|i| IsoEdge {
                    degree: 1,
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![square[i] + shift, square[(i + 1) % 4] + shift],
                    weights: None,
                })
                .collect();
            let points = [Vec3::new(5.7, 4.6, 3.0) + shift];
            iso_fill(&edges, &mut |_, ts| Ok(vec![None; ts.len()]), &IsoSpec { points: &points, ..spec() }).unwrap()
        } else {
            let f = frame(shift + Vec3::Z * 30.0, Vec3::X, Vec3::Y);
            let edges: Vec<IsoEdge> = (0..4).map(|k| arc(f.clone(), 10.0, [k as f64 * q, (k + 1) as f64 * q], false)).collect();
            let radial = move |p: Vec3| {
                let r = p - shift;
                (Vec3::new(r.x, r.y, 0.0).normalized().unwrap(), Vec3::Z)
            };
            iso_fill(&edges, &mut beside_by(&edges, radial), &IsoSpec { tol: 2e-5, ..spec() }).unwrap()
        }
    };
    for guided in [false, true] {
        let near = fill(Vec3::ZERO, guided);
        for d in [1e3, 1e6] {
            let shift = Vec3::new(d, -0.7 * d, 0.3 * d);
            let far = fill(shift, guided);
            assert_eq!(far.patches.len(), near.patches.len());
            let mut worst = 0.0f64;
            for (a, b) in far.patches.iter().zip(&near.patches) {
                for i in 0..=8 {
                    for j in 0..=8 {
                        let (u, v) = (i as f64 / 8.0, j as f64 / 8.0);
                        worst = worst.max((a.surface.eval(u, v).unwrap() - shift).dist(b.surface.eval(u, v).unwrap()));
                    }
                }
            }
            eprintln!("guided {guided}, {d} mm away: the fill is {worst:e} from the near one moved");
            assert!(worst < 1e-4, "guided {guided}, {d} mm away: {worst}");
        }
    }
}
