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
    IsoSpec {
        tol: 1e-6,
        angle_tol: 0.05f64.to_radians(),
        crown: 0.0,
        crease_free: false,
        corner_turn: 1f64.to_radians(),
        points: &[],
        least_degree: 1,
    }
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
    // One edge's start weight doubled alone: constants cannot make the corners agree. The edge is
    // a curve all the same, so its end weights are evened and the corners agree, unless its
    // degree is the highest already.
    let mut uneven = edges.clone();
    if let Some(w) = uneven[0].weights.as_mut() {
        w[0] *= 2.0;
    }
    assert!(matches!(corner_scales(&uneven), Err(SplineError::Unsupported(_))), "constants cannot do it");
    let sides = loop_sides(&uneven, spec().corner_turn).0;
    assert!(corner_scales(&levelled_edges(&uneven, &sides).unwrap()).is_ok());
    let p = MAX_SPLINE_DEGREE;
    let corners = [Vec3::ZERO, Vec3::X * 10.0, Vec3::new(10.0, 10.0, 0.0), Vec3::Y * 10.0];
    let mut square: Vec<IsoEdge> = (0..4)
        .map(|i| IsoEdge { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![corners[i], corners[(i + 1) % 4]], weights: None })
        .collect();
    let mut knots = vec![0.0; p + 1];
    knots.extend(vec![1.0; p + 1]);
    square[0] = IsoEdge {
        degree: p,
        knots,
        points: (0..=p).map(|i| Vec3::X * (10.0 * i as f64 / p as f64)).collect(),
        weights: Some((0..=p).map(|i| 1.0 + i as f64 / p as f64).collect()),
    };
    let refused = iso_fill(&square, &mut |_, ts| Ok(vec![None; ts.len()]), &spec());
    assert!(matches!(refused, Err(SplineError::Unsupported(m)) if m.contains("cannot be made to agree")), "corner weights that cannot agree");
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

/// Whether any patch of the fill folds (its normal reverses between neighbouring samples).
fn any_fold(fill: &IsoFill) -> bool {
    fill.patches.iter().any(|p| {
        let s = ExactSurface::new(&Surface::RationalSpline {
            u_knots: p.surface.knots()[0].clone(),
            v_knots: p.surface.knots()[1].clone(),
            homogeneous: (0..p.surface.count()[0])
                .map(|i| (0..p.surface.count()[1]).map(|j| p.surface.point(i, j)).map(|h| [h.x, h.y, h.z, h.w]).collect())
                .collect(),
        })
        .unwrap();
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

/// The circle of radius `r` about z at height `z` in `n` equal arcs, each with `breaks` more
/// knots of its own (at places no other arc has them), on its NURBS form.
fn circle_arcs(z: f64, r: f64, n: usize, breaks: usize) -> Vec<IsoEdge> {
    let f = frame(Vec3::Z * z, Vec3::X, Vec3::Y);
    let step = std::f64::consts::TAU / n as f64;
    (0..n)
        .map(|k| {
            let e = arc(f.clone(), r, [k as f64 * step, (k + 1) as f64 * step], false);
            let from = Space::new(e.degree, e.knots.clone()).unwrap();
            let [a, b] = from.domain();
            let extra: Vec<f64> = (0..breaks).map(|i| a + (b - a) * (i as f64 + 0.3 + 0.1 * k as f64) / (breaks as f64 + 1.0)).collect();
            let to = from.refined(&extra).unwrap();
            let h = carried(&from, &e.homogeneous(), &to).unwrap();
            IsoEdge {
                degree: e.degree,
                knots: to.knots().to_vec(),
                points: h.iter().map(|q| q.project().unwrap()).collect(),
                weights: Some(h.iter().map(|q| q.w).collect()),
            }
        })
        .collect()
}

/// A loop with no corner is the ring whatever its edges: a whole circle, two, three, five or six
/// equal arcs of one, or four of 60°, 60°, 120° and 120° (in three orders). Its four sides are cut at
/// quarters of the loop's length, so the ring's patches are of one size: on the four uneven
/// arcs as sides, the fit refined until its equations were too ill-conditioned to solve. Each
/// patch has proper corners, and the wall is held. Before, a loop of four edges only was
/// filled, and these four not (#27981).
#[test]
fn a_loop_with_no_corner_of_any_count_of_edges_is_filled_as_a_ring() {
    let radial = |p: Vec3| (Vec3::new(p.x, p.y, 0.0).normalized().unwrap(), Vec3::Z);
    let s = IsoSpec { tol: 2e-5, ..spec() };
    let f = frame(Vec3::Z * 30.0, Vec3::X, Vec3::Y);
    let degree = std::f64::consts::PI / 180.0;
    let uneven = |cuts: [f64; 5]| -> Vec<IsoEdge> { (0..4).map(|k| arc(f.clone(), 10.0, [cuts[k] * degree, cuts[k + 1] * degree], false)).collect() };
    let loops = [
        ("a whole circle", circle_arcs(30.0, 10.0, 1, 0)),
        ("2 arcs", circle_arcs(30.0, 10.0, 2, 0)),
        ("3 arcs", circle_arcs(30.0, 10.0, 3, 0)),
        ("5 arcs", circle_arcs(30.0, 10.0, 5, 0)),
        ("6 arcs", circle_arcs(30.0, 10.0, 6, 0)),
        ("60, 60, 120, 120", uneven([0.0, 60.0, 120.0, 240.0, 360.0])),
        ("120, 60, 60, 120", uneven([0.0, 120.0, 180.0, 240.0, 360.0])),
        ("60, 60, 120, 120 from 30", uneven([30.0, 90.0, 150.0, 270.0, 390.0])),
    ];
    for (name, edges) in &loops {
        let fill = iso_fill(edges, &mut beside_by(edges, radial), &s).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(fill.patches.len(), 5, "{name}: the ring and the inner patch");
        assert!(fill.achieved.normal_excess <= s.angle_tol, "{name}: {:?}", fill.achieved);
        assert!(!any_fold(&fill), "{name}: the cap folds");
        for (k, p) in fill.patches.iter().enumerate() {
            for c in [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]] {
                let (angle, ..) = corner_angle(p, c);
                assert!(angle > 0.5 && angle < 179.5, "{name}, patch {k}: a flat corner at {c:?}: {angle}°");
            }
        }
    }
}

/// Each side's knots stay in its own ring patch: the inner patch holds only the refinement's
/// breaks, so edges of many knots each (as intersection curves are) give a fill of a few
/// thousand free points. A whole circle of many knots is cut on its own knots: cut at quarters
/// of its parameter, slivers of a span beside a knot made the equations singular. In one space round the ring, the inner patch held every side's knots
/// and their mirror images both ways: 4 × 2 × 40 breaks, the square of that, refused as too
/// large (#27981).
#[test]
fn a_ring_on_edges_of_many_knots_keeps_each_side_s_knots_to_its_own_patch() {
    let radial = |p: Vec3| (Vec3::new(p.x, p.y, 0.0).normalized().unwrap(), Vec3::Z);
    let s = IsoSpec { tol: 2e-5, ..spec() };
    for (name, edges) in [("4 arcs", circle_arcs(30.0, 10.0, 4, 40)), ("a whole circle", circle_arcs(30.0, 10.0, 1, 40))] {
        let fill = iso_fill(&edges, &mut beside_by(&edges, radial), &s).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(fill.patches.len(), 5, "{name}");
        let inner = &fill.patches[4].surface;
        assert!(inner.count()[0] < 40 && inner.count()[1] < 40, "{name}: the inner patch holds no side's knots: {:?}", inner.count());
        assert!(fill.achieved.normal_excess <= s.angle_tol, "{name}: {:?}", fill.achieved);
        assert!(!any_fold(&fill), "{name}: the cap folds");
    }
}

/// The circle x² + y² = 20² lifted onto the cylinder x² + (z − R)² = R², as one closed cubic of
/// Hermite spans (ends and end derivatives the curve's own), its knots tripled: forty even spans,
/// four of them cut again 0.005 of a span from their start, as a fitted intersection curve's
/// knots are uneven.
fn hole_on_a_cylinder(radius: f64) -> IsoEdge {
    let at = |a: f64| {
        let (x, y) = (20.0 * a.det_cos(), 20.0 * a.det_sin());
        let root = (radius * radius - x * x).sqrt();
        (Vec3::new(x, y, radius - root), Vec3::new(-y, x, -x * y / root))
    };
    let h = std::f64::consts::TAU / 40.0;
    let mut breaks: Vec<f64> = (0..=40).map(|i| f64::from(i) * h).chain((0..4).map(|q| (f64::from(q) * 10.0 + 5.005) * h)).collect();
    breaks.sort_by(f64::total_cmp);
    let mut points = vec![at(0.0).0];
    let mut knots = vec![0.0; 4];
    for w in breaks.windows(2) {
        let (a, b) = (w[0], w[1]);
        let ((p, dp), (q, dq)) = (at(a), at(b));
        points.extend([p + dp * ((b - a) / 3.0), q - dq * ((b - a) / 3.0), q]);
        knots.extend([b; 3]);
    }
    // The end knot once more, on the last break to the bit.
    knots.extend(breaks.last().copied());
    IsoEdge { degree: 3, knots, points, weights: None }
}

/// A round hole in a cylindrical sheet, filled G1 to the sheet, on an edge of many uneven knots:
/// the control points only the fairing holds made the equations singular to rounding, and the
/// patch was refused (#37152). R = (50² + 8²) / 16 = 160.25, a 100 wide arc rising 8. The hole's
/// sag is R − √(R² − 20²) = 1.253: a flat cap would leave the cylinder by all of it, and the fill,
/// tangent to the wall all round, stays within a tenth of it.
#[test]
fn a_g1_cap_of_a_hole_in_a_cylinder_on_many_knots_follows_the_wall() {
    let radius = 160.25;
    let edges = [hole_on_a_cylinder(radius)];
    let wall = |p: Vec3| {
        let normal = Vec3::new(p.x, 0.0, p.z - radius).normalized().unwrap();
        let inward = Vec3::new(-p.x, -p.y, 0.0);
        (normal, (inward - normal * inward.dot(normal)).normalized().unwrap())
    };
    let s = spec();
    let fill = iso_fill(&edges, &mut beside_by(&edges, wall), &s).unwrap();
    assert_eq!(fill.patches.len(), 5, "the ring and the inner patch");
    assert!(fill.achieved.normal_excess <= s.angle_tol, "{:?}", fill.achieved);
    assert!(!any_fold(&fill), "the cap folds");
    let sag = radius - (radius * radius - 400.0).sqrt();
    for (k, p) in fill.patches.iter().enumerate() {
        for i in 0..=20 {
            for j in 0..=20 {
                let q = p.surface.eval(f64::from(i) / 20.0, f64::from(j) / 20.0).unwrap();
                let off = (q.x.det_powi(2) + (q.z - radius).det_powi(2)).sqrt() - radius;
                assert!(off.abs() < sag / 10.0, "patch {k} at ({i}, {j}): {off} off the cylinder");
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

/// The closed loop of lines through `corners`.
fn closed_lines(corners: &[[f64; 3]]) -> Vec<IsoEdge> {
    let point = |k: usize| {
        let [x, y, z] = corners[k % corners.len()];
        Vec3::new(x, y, z)
    };
    (0..corners.len()).map(|k| IsoEdge { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![point(k), point(k + 1)], weights: None }).collect()
}

/// Edges with nothing asked across them.
fn g0(_k: usize, ts: &[f64]) -> Result<Vec<Option<Across>>, String> {
    Ok(vec![None; ts.len()])
}

/// Six corners round a circle of radius 100, 30 up and down in turn: the sides' middles are a flat
/// regular hexagon, so bilinear patches about its centre join smoothly as they are, and stay
/// bilinear. A patch's middle is the mean of its corners, a loop corner at +-30 and three points
/// at nought: +-7.5.
#[test]
fn bilinear_patches_that_join_stay_bilinear() {
    let corners: Vec<[f64; 3]> = (0..6)
        .map(|k| {
            let a = std::f64::consts::FRAC_PI_3 * f64::from(k);
            [100.0 * a.det_cos(), 100.0 * a.det_sin(), if k % 2 == 0 { 30.0 } else { -30.0 }]
        })
        .collect();
    let fill = iso_fill(&closed_lines(&corners), &mut g0, &spec()).unwrap();
    assert_eq!(fill.patches.len(), 6);
    for patch in &fill.patches {
        assert_eq!(patch.surface.degree(), [1, 1]);
        let z = patch.surface.eval(0.5, 0.5).unwrap().z;
        assert!((z.abs() - 7.5).abs() < 1e-6, "{z}");
    }
}

/// The same square with the middle 1 out and 3 up: bilinear patches halved to 16 spans join within
/// the tolerance (0.75.0 built them so), and are kept. Eight corners of which no bilinear patches
/// join on the finest space, 1.86 degrees apart in 0.75.0, which refused the loop, get degree two.
#[test]
fn bilinear_patches_are_raised_only_when_halving_is_used_up() {
    let shallow = [[-100.0, -100.0, 0.0], [0.0, -101.0, 3.0], [100.0, -100.0, 0.0], [100.0, 100.0, 0.0], [-100.0, 100.0, 0.0]];
    let fill = iso_fill(&closed_lines(&shallow), &mut g0, &spec()).unwrap();
    assert_eq!(fill.patches.len(), 5);
    for patch in &fill.patches {
        assert_eq!((patch.surface.degree(), patch.surface.count()), ([1, 1], [17, 17]));
    }
    let jagged = [
        [56.18, 26.135, 7.216],
        [35.015, 65.095, 28.818],
        [-15.792, 87.334, -19.696],
        [-63.447, 9.895, -17.739],
        [-83.519, -49.148, -10.939],
        [-34.063, -77.899, 24.052],
        [11.789, -96.05, -7.96],
        [73.997, -30.943, -1.427],
    ];
    let fill = iso_fill(&closed_lines(&jagged), &mut g0, &spec()).unwrap();
    assert!(fill.achieved.normal_deviation <= spec().angle_tol, "{:?}", fill.achieved);
    assert!(fill.patches.len() == 8 && fill.patches.iter().all(|p| p.surface.degree() == [2, 2]));
}

/// A fill stopped at any of its checks comes back as stopped, never as a refusal or as a fill, and one
/// that isn't stopped is the same as without the checks. The loop is the one above that is halved four
/// times: at least two checks in each of its five spaces.
#[test]
fn a_fill_stopped_at_any_check_says_so() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let shallow = closed_lines(&[[-100.0, -100.0, 0.0], [0.0, -101.0, 3.0], [100.0, -100.0, 0.0], [100.0, 100.0, 0.0], [-100.0, 100.0, 0.0]]);
    let after = |limit: usize| {
        let asked = AtomicUsize::new(0);
        let fill = iso_fill_until(&shallow, &mut g0, &spec(), &|| asked.fetch_add(1, Ordering::Relaxed) >= limit);
        (fill, asked.into_inner())
    };
    let (whole, checks) = after(usize::MAX);
    assert_eq!(whole.unwrap(), Some(iso_fill(&shallow, &mut g0, &spec()).unwrap()));
    assert!(checks >= 10, "{checks}");
    for limit in 0..checks {
        assert_eq!(after(limit).0, Ok(None), "stopped at check {limit}");
    }
}

/// A square of lines with the middle of one side 2 out and 20 up, five corners: five patches that
/// join smoothly at degree two, on the loop's own lines. The least-bending patches stay within the
/// loop's heights, 0 to 20, as far as they are held to it. Four lines are still one bilinear patch.
#[test]
fn a_loop_of_five_lines_is_filled_about_a_centre() {
    let corners = [[-100.0, -100.0, 0.0], [0.0, -102.0, 20.0], [100.0, -100.0, 0.0], [100.0, 100.0, 0.0], [-100.0, 100.0, 0.0]];
    let fill = iso_fill(&closed_lines(&corners), &mut g0, &IsoSpec { least_degree: 2, ..spec() }).unwrap();
    assert_eq!(fill.patches.len(), 5);
    assert!(fill.achieved.normal_deviation <= spec().angle_tol, "{:?}", fill.achieved);
    let (mut low, mut high) = (f64::MAX, f64::MIN);
    for patch in &fill.patches {
        for i in 0..=20 {
            for j in 0..=20 {
                let z = patch.surface.eval(f64::from(i) / 20.0, f64::from(j) / 20.0).unwrap().z;
                (low, high) = (low.min(z), high.max(z));
            }
        }
    }
    assert!(low > -0.02 && high < 20.02, "{low}..{high}");
    let four = iso_fill(&closed_lines(&[corners[0], corners[1], corners[2], corners[3]]), &mut g0, &spec()).unwrap();
    assert_eq!((four.patches.len(), four.patches[0].surface.degree()), (1, [1, 1]));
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
    let (quilt, report, _) = solve(quilt, &[], &IsoSpec { points: &points, ..spec() }, 1.0, &|| false).unwrap();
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

/// The hole at the blended corner of the crowned plate (#38006): the plate's corner is rounded
/// R40 about (−110, −110), crowned by the cubic (−150, 25), (−115, 30), (−102, 30), (−90, 30)
/// in (x, z) swept along both sides. The loop: the round's arc at z = 25 from (−150, −110, 25)
/// to (−110, −150, 25); up the side on the crown of y's side; the R20 arc at z = 30 from
/// (−70, −90, 30) to (−90, −70, 30); down the side on the crown of x's side. Each slanted side is
/// the crown's curve over a straight line of the plan, so it is the cubic itself in all three
/// coordinates (y = −110 + ⅔·(x + 150)).
fn crown_corner() -> Vec<IsoEdge> {
    let side = [[-150.0, -110.0, 25.0], [-115.0, -260.0 / 3.0, 30.0], [-102.0, -78.0, 30.0], [-90.0, -70.0, 30.0]];
    let cubic = |points: Vec<Vec3>| IsoEdge { degree: 3, knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], points, weights: None };
    let turn = [std::f64::consts::PI, 1.5 * std::f64::consts::PI];
    vec![
        arc(frame(Vec3::new(-110.0, -110.0, 25.0), Vec3::X, Vec3::Y), 40.0, turn, false),
        cubic(side.iter().map(|[x, y, z]| Vec3::new(*y, *x, *z)).collect()),
        arc(frame(Vec3::new(-70.0, -70.0, 30.0), Vec3::X, Vec3::Y), 20.0, turn, true),
        cubic(side.iter().rev().map(|[x, y, z]| Vec3::new(*x, *y, *z)).collect()),
    ]
}

/// The faces round [`crown_corner`], met G2: the crown `z = f(x)` (or `f(y)`) beside the slanted
/// sides, the flat top beside the R20 arc, and nothing (G0) at the R40 arc. On the cubic at `s`,
/// with `r = 1 − s`: `x′ = 3(35r² + 26rs + 12s²)`, `z′ = 15r²`, `x″ = −6(22r + s)`,
/// `z″ = −30r`, so `f′ = z′/x′` and `f″ = (z″x′ − x″z′)/x′³`; the graph's normal is
/// `(−f′, 0, 1)/L`, `L = |(f′, 0, 1)|`, and its second form `f″/L · vₓ²`.
fn crown_beside(edges: &[IsoEdge]) -> impl FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String> + '_ {
    move |k, ts| {
        ts.iter()
            .map(|&t| {
                if k == 0 {
                    return Ok(None);
                }
                let p = eval_edge_h(&edges[k], t).unwrap().project().unwrap();
                // The axis the crown varies along, and its slope and bend there.
                let (axis, slope, bend) = if k == 2 {
                    (Vec3::X, 0.0, 0.0)
                } else {
                    let s = if k == 1 { t } else { 1.0 - t };
                    let r = 1.0 - s;
                    let (dx, dz) = (3.0 * (35.0 * r * r + 26.0 * r * s + 12.0 * s * s), 15.0 * r * r);
                    let (ddx, ddz) = (-6.0 * (22.0 * r + s), -30.0 * r);
                    (if k == 1 { Vec3::Y } else { Vec3::X }, dz / dx, (ddz * dx - ddx * dz) / (dx * dx * dx))
                };
                let length = Vec3::new(slope, 0.0, 1.0).len();
                let normal = (Vec3::Z - axis * slope) * (1.0 / length);
                let cross = normal.cross(edges[k].tangent(t).unwrap()).normalized().unwrap();
                let leave = if cross.dot(Vec3::new(-105.0, -105.0, p.z) - p) < 0.0 { cross * -1.0 } else { cross };
                let (a, b) = (normal.cross(leave).dot(axis), leave.dot(axis));
                let c = bend / length;
                let mut forms = [[0.0; MAX_CONTINUITY + 1]; MAX_CONTINUITY - 1];
                forms[0] = [c * a * a, 2.0 * c * a * b, c * b * b, 0.0, 0.0];
                Ok(Some(Across { leave, normal, bend: None, jet: Some(crate::linkage::Jet { order: 2, forms }) }))
            })
            .collect()
    }
}

/// Where the R40 arc leaves (−150, −110, 25) along −y it curves towards +x by 1/40, and the
/// crown there has the normal `(−1, 0, 7)/√50` (slope 1/7) and no curvature along y: the arc's
/// normal curvature `−1/(40·√50) = −0.0035` is not the face's 0, so no surface holding the arc is
/// G2 to the crown there. At (−90, −70, 30) the crown is level and straight, and the level R20 arc
/// lies on the flat top's plane curving within it: nothing is capped.
#[test]
fn a_g0_edge_that_curves_off_the_face_beside_caps_its_corner_at_g1() {
    let edges = crown_corner();
    let mut beside = crown_beside(&edges);
    let angle = 0.05f64.to_radians();
    let at = beside(3, &[1.0]).unwrap()[0].unwrap();
    let points = edges[0].ring_points();
    let ring = RingEdge { degree: edges[0].degree, knots: &edges[0].knots, points: &points };
    let got = ring.curvature_beside(edges[0].domain()[0], &at.jet.unwrap(), at.normal, at.leave).unwrap();
    assert!(got.out_of_plane < 1e-12, "{got:?}");
    assert!((got.excess - 1.0 / (40.0 * Vec3::new(1.0, 0.0, 7.0).len())).abs() < 1e-12, "{got:?}");
    assert_eq!(edge_agreement(&at, &edges[0], edges[0].domain()[0], 100.0, angle), 1);
    let at = beside(3, &[0.0]).unwrap()[0].unwrap();
    assert_eq!(edge_agreement(&at, &edges[2], edges[2].domain()[1], 100.0, angle), usize::MAX);
}

/// Asked G2 up to the R40 arc's corners, the fit folded its control net along that arc and Stitch
/// refused the patch (#38006). Asked G1 near those corners only, every row and column of the net
/// goes on the way it was going: no leg turns back past a right angle.
#[test]
fn a_patch_capped_at_its_g0_edge_has_a_net_that_does_not_turn_back() {
    let edges = crown_corner();
    let fill = iso_fill_at_edges(&edges, &mut crown_beside(&edges), &spec(), &|| false).unwrap().unwrap();
    assert_eq!(fill.patches.len(), 1);
    assert!(fill.achieved.normal_excess <= spec().angle_tol);
    // The two corners of the R40 arc.
    assert_eq!(fill.achieved.edge_corners, 2);
    let surface = &fill.patches[0].surface;
    let [nu, nv] = surface.count();
    let at = |i: usize, j: usize| surface.point(i, j).project().unwrap();
    let rows = (0..nv).map(|j| (0..nu).map(|i| at(i, j)).collect::<Vec<_>>());
    let columns = (0..nu).map(|i| (0..nv).map(|j| at(i, j)).collect::<Vec<_>>());
    for line in rows.chain(columns) {
        for w in line.windows(3) {
            assert!((w[1] - w[0]).dot(w[2] - w[1]) > 0.0, "the net turns back at {:?}", w[1]);
        }
    }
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
    // Just at CLASH_SHARE the station is held again while the fade is still 0: it is asked G1,
    // since it is checked against the angle tolerance there.
    let edge = Asked::near(1, [(Some(0), CLASH_SHARE), (None, 1.0)]);
    assert!(edge.held && edge.fade == 0.0);
    assert_eq!(edge.order(), 1);
    // A G2 station there is asked G1, not G2: orders of two and up still fade in.
    assert_eq!(Asked::near(2, [(Some(0), CLASH_SHARE), (None, 1.0)]).order(), 1);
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

/// A cap G1 to the walls of a hole of three arcs meeting in one corner (a half circle and two
/// arcs twice its radius), the walls standing square to the loop's plane. At the corner no
/// surface is tangent to both walls, so G1 is left out within [`CLASH_SHARE`] of it; past that
/// it is held, and asked at its full weight. Faded there with the orders above it, the cap
/// missed the walls by 0.125° just past the corner, and was refused (#27981).
#[test]
fn a_cap_g1_on_three_arcs_meeting_in_one_corner_holds_the_walls_past_the_corner() {
    use std::f64::consts::PI;
    let s = IsoSpec { tol: 2e-5, ..spec() };
    let at = |c: Vec3| frame(c + Vec3::Z * 30.0, Vec3::X, Vec3::Y);
    let centres = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(-10.0, 0.0, 0.0)];
    let edges = vec![
        arc(at(centres[0]), 10.0, [0.0, PI], false),
        arc(at(centres[1]), 20.0, [PI, 4.0 * PI / 3.0], false),
        arc(at(centres[2]), 20.0, [-PI / 3.0, 0.0], false),
    ];
    // Each wall's normal points away from its arc's centre; the wall goes on upwards.
    let walls = edges.clone();
    let mut beside = move |k: usize, ts: &[f64]| -> Result<Vec<Option<Across>>, String> {
        ts.iter()
            .map(|t| {
                let p = eval_edge_h(&walls[k], *t).map_err(|e| e.to_string())?.project().ok_or("a point at infinity")?;
                let c = centres[k];
                let normal = Vec3::new(p.x - c.x, p.y - c.y, 0.0).normalized().ok_or("the arc's centre")?;
                Ok(Some(Across { leave: Vec3::Z, normal, bend: None, jet: None }))
            })
            .collect()
    };
    let fill = iso_fill(&edges, &mut beside, &s).unwrap();
    eprintln!("three arcs g1: {} patches, {:?}", fill.patches.len(), fill.achieved);
    assert_eq!(fill.patches.len(), 5, "the ring and the inner patch");
    assert!(fill.achieved.normal_excess <= s.angle_tol, "{:?}", fill.achieved);
    assert!(!any_fold(&fill), "the cap folds");
}

/// The fairing energy is every pair of control points' whose energy is not zero, in the order of
/// a walk over all pairs: looking only at functions that overlap leaves none out.
#[test]
fn the_fairing_energy_looks_at_every_pair_that_overlaps() {
    let spaces = [Space::with_breaks(3, &[0.0, 0.1, 0.3, 0.35, 0.6, 1.0]).unwrap(), Space::with_breaks(2, &[0.0, 0.4, 0.5, 1.0]).unwrap()];
    let side =
        |s: &Space, at: fn(f64) -> Vec3| (0..s.count()).map(|i| HPoint::weighted(at(i as f64 / (s.count() - 1) as f64), 1.0)).collect::<Vec<_>>();
    let [u, v] = &spaces;
    let (c0, c1) = (side(u, |t| Vec3::new(t, 0.0, 0.0)), side(u, |t| Vec3::new(t, 1.0, 0.0)));
    let (d0, d1) = (side(v, |t| Vec3::new(0.0, t, 0.0)), side(v, |t| Vec3::new(1.0, t, 0.0)));
    let patch = coons(spaces.clone(), &c0, &c1, &d0, &d1, false).unwrap();
    let [cu, cv] = patch.counts();
    for (m, binom) in [(2, &[1.0, 2.0, 1.0][..]), (3, &[1.0, 3.0, 3.0, 1.0][..])] {
        let (gu, gv) = (gram(&spaces[0], m).unwrap(), gram(&spaces[1], m).unwrap());
        let mut want = Vec::new();
        for (j, l) in (0..cv).flat_map(|j| (0..cv).map(move |l| (j, l))) {
            for (i, k) in (0..cu).flat_map(|i| (0..cu).map(move |k| (i, k))) {
                let e: f64 = binom.iter().enumerate().map(|(r, b)| b * gu[r][i][k] * gv[m - r][j][l]).sum();
                if e != 0.0 {
                    want.push((i + cu * j, k + cu * l, e.to_bits()));
                }
            }
        }
        let got: Vec<_> = energy_of(&patch, m).unwrap().into_iter().map(|(a, b, e)| (a, b, e.to_bits())).collect();
        assert_eq!(got, want, "order {m}");
        assert!(got.len() < (cu * cv).pow(2) && got.iter().any(|(a, b, _)| a != b));
    }
}

/// Opposite sides of one patch with breaks 2·10⁻⁵ apart (#37171): the side's break moves onto the
/// other's with the same control points, so each of its pieces keeps its shape, and the map says
/// where it went. A simple knot, whose move would bend the curve, and a break farther than
/// [`NEAR_BREAK`] stay.
#[test]
fn a_near_break_of_the_opposite_side_moves_onto_it_without_changing_the_points() {
    // A quadratic of two pieces broken at `x`, the break `m` times over.
    let curve = |x: f64, m: usize| {
        let mut knots = vec![0.0; 3];
        knots.extend(std::iter::repeat_n(x, m));
        knots.extend([1.0; 3]);
        let points = (0..3 + m).map(|i| HPoint::weighted(Vec3::new(i as f64, 0.0, 0.0), 1.0)).collect();
        super::Curve { space: Space::new(2, knots).unwrap(), points }
    };
    let (moved, map) = aligned(&curve(0.5, 2), &curve(0.50002, 2)).unwrap();
    assert_eq!(moved.space.knots(), &[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]);
    assert_eq!(map, [[0.50002, 0.5]]);
    let xs: Vec<f64> = moved.points.iter().map(|h| h.x).collect();
    assert_eq!(xs, [0.0, 1.0, 2.0, 3.0, 4.0]);
    // Half way along the first piece is half way along it still.
    assert!((mapped(&map, 0.50002 / 2.0) - 0.25).abs() < 1e-15);
    assert_eq!(mapped(&map, 1.0), 1.0);
    // With a simple knot in each piece as well (0.25 and 0.8), those go along in proportion, and
    // the curve is the same one all along: at every parameter the point it had before the move.
    let knots = vec![0.0, 0.0, 0.0, 0.25, 0.5009, 0.5009, 0.8, 1.0, 1.0, 1.0];
    let points = (0..7).map(|i| HPoint::weighted(Vec3::new(10.0 * f64::from(i), f64::from(i * i % 5), 0.0), 1.0)).collect();
    let whole = super::Curve { space: Space::new(2, knots).unwrap(), points };
    let (moved, map) = aligned(&curve(0.5, 2), &whole).unwrap();
    assert_eq!(map.len(), 3);
    assert!((moved.space.knots()[3] - 0.25 * 0.5 / 0.5009).abs() < 1e-15 && moved.space.knots()[4] == 0.5);
    assert!((moved.space.knots()[6] - (0.5 + 0.5 * (0.8 - 0.5009) / 0.4991)).abs() < 1e-15);
    for i in 0..=200 {
        let t = f64::from(i) / 200.0;
        let at = |c: &super::Curve, t: f64| c.space.eval(&c.points, t, 0).unwrap();
        let (a, b) = (at(&whole, t), at(&moved, mapped(&map, t)));
        assert!((a.x - b.x).abs() < 1e-12 && (a.y - b.y).abs() < 1e-12, "at {t}: {a:?} against {b:?}");
    }
    for (other, own) in [(curve(0.5, 2), curve(0.50002, 1)), (curve(0.5, 2), curve(0.502, 2))] {
        let (kept, map) = aligned(&other, &own).unwrap();
        assert_eq!(kept.space.knots(), own.space.knots());
        assert!(map.is_empty());
    }
}

/// How far a point of the bowl `z = (x² + y²) / 40` is from its axis at the loop's corners.
const RIM: f64 = 10.0;

/// The corners of a regular loop of `n` sides on the bowl's rim, counter-clockwise from above.
fn bowl_corner(n: usize, k: usize) -> Vec3 {
    let a = 0.3 + (k % n) as f64 * std::f64::consts::TAU / n as f64;
    Vec3::new(RIM * a.det_cos(), RIM * a.det_sin(), RIM * RIM / 40.0)
}

/// The control point with arguments `s`, `t` of the bowl's curve over the straight line from `a`
/// to `b`. The line `L(s) = a + (b − a)s` is linear, so over it `z = |L|²/40` is quadratic, and
/// its polar form (which gives the control points, two successive knots its arguments) is
/// `L(s)·L(t)/40` beside the line's own `L((s + t)/2)`.
fn bowl_point(a: Vec3, b: Vec3, s: f64, t: f64) -> Vec3 {
    let l = |s: f64| a.lerp(b, s);
    let m = l(0.5 * (s + t));
    Vec3::new(m.x, m.y, (l(s).x * l(t).x + l(s).y * l(t).y) / 40.0)
}

/// Side `k` of the bowl's loop of `n` sides, a quadratic on `[from, to]` with a knot at `middle`,
/// which halves that interval but for its rounding.
fn bowl_edge(n: usize, k: usize, [from, middle, to]: [f64; 3]) -> IsoEdge {
    let (a, b) = (bowl_corner(n, k), bowl_corner(n, k + 1));
    IsoEdge {
        degree: 2,
        knots: vec![from, from, from, middle, to, to, to],
        points: [(0.0, 0.0), (0.0, 0.5), (0.5, 1.0), (1.0, 1.0)].map(|(s, t)| bowl_point(a, b, s, t)).to_vec(),
        weights: None,
    }
}

/// Side `k` of the bowl's loop of `n` sides as one rational quadratic piece of weights 1, `c`, `c²`:
/// for any `c` the same curve, run at another speed (NURBS Book §6.5: scaling the weights by the
/// powers of `c` is a linear rational change of the parameter).
fn bowl_rational(n: usize, k: usize, c: f64) -> IsoEdge {
    let (a, b) = (bowl_corner(n, k), bowl_corner(n, k + 1));
    IsoEdge {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points: vec![bowl_point(a, b, 0.0, 0.0), bowl_point(a, b, 0.0, 1.0), bowl_point(a, b, 1.0, 1.0)],
        weights: Some(vec![1.0, c, c * c]),
    }
}

/// The bowl outside the loop, met G1: its normal `(−x/20, −y/20, 1)`, and the way into the loop,
/// to the left of the edge.
fn bowl_beside(edges: &[IsoEdge]) -> impl FnMut(usize, &[f64]) -> Result<Vec<Option<Across>>, String> + '_ {
    move |k, ts| {
        ts.iter()
            .map(|t| {
                let p = eval_edge_h(&edges[k], *t).map_err(|e| e.to_string())?.project().ok_or("a point at infinity")?;
                let normal = Vec3::new(-p.x / 20.0, -p.y / 20.0, 1.0).normalized().ok_or("a normal")?;
                let leave = normal.cross(edges[k].tangent(*t).ok_or("a tangent")?).normalized().ok_or("a direction")?;
                Ok(Some(Across { leave, normal, bend: None, jet: None }))
            })
            .collect()
    }
}

/// Each edge of the loop lies on the fill at its own parameter, along the pcurve each piece
/// of it is given (straight between its points), and the pieces cover the edge from end to end.
fn assert_edges_held(fill: &IsoFill, edges: &[IsoEdge]) {
    let mut covered = vec![0.0; edges.len()];
    for p in &fill.patches {
        for side in &p.sides {
            let IsoSide::Edge { edge, from, to, uv: [a, b], via } = side else { continue };
            covered[*edge] += to - from;
            let mut line = vec![(*from, *a)];
            line.extend(via.iter().copied());
            line.push((*to, *b));
            for ends in line.windows(2) {
                let &[(from, a), (to, b)] = ends else { continue };
                for i in 0..=40 {
                    let x = i as f64 / 40.0;
                    let on = p.surface.eval(a[0] + (b[0] - a[0]) * x, a[1] + (b[1] - a[1]) * x).unwrap();
                    let want = eval_edge_h(&edges[*edge], from + (to - from) * x).unwrap().project().unwrap();
                    assert!(on.dist(want) < 1e-9, "edge {edge} at {x} of [{from}, {to}]: {on:?}, not {want:?}");
                }
            }
        }
    }
    for (e, c) in edges.iter().zip(covered) {
        let [a, b] = e.domain();
        assert!((c - (b - a)).abs() < 1e-12 + 4.0 * f64::EPSILON * b.abs(), "the pieces cover {c} of [{a}, {b}]");
    }
}

/// Loops of six and seven sides whose edges have a knot at their own middle, on intervals that map
/// it to a rounding error over and under a half: refused before as "the knot spaces are invalid",
/// the halves having a knot inside their own ends. Each is filled G1 on the edges themselves,
/// and each edge is cut at its own knot to the bit.
#[test]
fn a_loop_of_edges_with_a_knot_a_rounding_error_off_their_middle_fills() {
    let intervals = [[0.1, 0.4, 0.7], [1.1, 2.4, 3.7]];
    let place = |[a, m, b]: [f64; 3]| (m - a) / (b - a);
    assert!(place(intervals[0]) > 0.5 && place(intervals[1]) < 0.5, "the two sides of a half");
    assert!(intervals.iter().all(|i| (place(*i) - 0.5).abs() < 1e-15));
    for n in [6, 7] {
        let edges: Vec<IsoEdge> = (0..n).map(|k| bowl_edge(n, k, intervals[k % 2])).collect();
        let fill = iso_fill(&edges, &mut bowl_beside(&edges), &spec()).unwrap_or_else(|e| panic!("{n} sides: {e}"));
        assert_eq!(fill.patches.len(), n);
        assert_edges_held(&fill, &edges);
        assert!(fill.achieved.normal_excess <= spec().angle_tol, "{n} sides: {:?}", fill.achieved);
        assert!(!any_fold(&fill), "{n} sides");
        for end in &fill.ends {
            let SpokeEnd::Loop { edge, t } = end[0] else { panic!("a spoke starts on the loop") };
            assert_eq!(t, intervals[edge % 2][1], "cut at the edge's own knot");
        }
    }
}

/// An edge whose parameter runs far from zero stores its middle knot to a unit in the last place
/// of 100000, 1.5e-11, not of its length 0.6: the knot is some 1e-11 of the edge off the
/// middle, more than the unit interval's own rounding, and still the edge's middle. A knot
/// 1e-6 off the middle is another place on any edge, and stays.
#[test]
fn a_middle_knot_stored_coarsely_is_still_where_its_edge_is_cut() {
    let far = [100_000.1, 100_000.4, 100_000.7];
    let off = ((far[1] - far[0]) / (far[2] - far[0]) - 0.5f64).abs();
    assert!(off > BREAK_TOL && off < 1e-10, "{off:e}");
    let edges: Vec<IsoEdge> = (0..6).map(|k| bowl_edge(6, k, if k % 2 == 0 { far } else { [0.0, 0.5, 1.0] })).collect();
    let fill = iso_fill(&edges, &mut bowl_beside(&edges), &spec()).unwrap();
    // Read at a parameter near 100000 an edge's point is good to 1.5e-11 / 0.6 of its 10 mm.
    assert_edges_held(&fill, &edges);
    assert!(fill.achieved.normal_excess <= spec().angle_tol, "{:?}", fill.achieved);
    for end in &fill.ends {
        let SpokeEnd::Loop { edge, t } = end[0] else { panic!("a spoke starts on the loop") };
        assert_eq!(t, edges[edge].knots[3], "cut at the edge's own knot");
    }
    let piece = SidePiece { edge: 0, range: [0.0, 1.0], at: [0.0, 1.0] };
    let other = [bowl_edge(6, 0, [0.0, 0.5 + 1e-6, 1.0])];
    assert_eq!(cut_tol(&piece), BREAK_TOL);
    assert_eq!(edge_param(&other, &piece, 0.5), 0.5);
}

/// A side of two edges that join within a rounding of its middle is cut at the joint, with no
/// sliver of either edge in the other's half. A side that is not cut keeps its joint where it is.
#[test]
fn a_joint_beside_the_middle_of_a_halved_side_is_its_middle() {
    let line = |a: Vec3, b: Vec3| IsoEdge { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![a, b], weights: None };
    for (n, halved) in [(6, true), (4, false)] {
        let (a, b) = (bowl_corner(n, 0), bowl_corner(n, 1));
        let joint = a.lerp(b, 0.5 + 1e-13);
        let mut edges = vec![line(a, joint), line(joint, b)];
        edges.extend((1..n).map(|k| line(bowl_corner(n, k), bowl_corner(n, k + 1))));
        let (sides, cornered) = loop_sides(&edges, spec().corner_turn);
        assert!(cornered && sides.len() == n && sides[0].len() == 2);
        assert_eq!(sides[0][0].at[1] == 0.5, halved, "{sides:?}");
        assert_eq!(sides[0][0].at[1], sides[0][1].at[0]);
    }
}

/// Breaks beside the ends of a curve do not move them, its own knots beside an end are the end,
/// and two of its knots that meet on one break are one where the degree has no room for both.
#[test]
fn snapping_keeps_a_curves_ends_and_its_continuity() {
    let e = 4e-13;
    let curve = |p: usize, knots: Vec<f64>| {
        let space = Space::new(p, knots).unwrap();
        // The line x = t, whose control points are at the Greville abscissae.
        let points = greville(&space).into_iter().map(|t| HPoint::weighted(Vec3::X * t, 1.0)).collect();
        super::Curve { space, points }
    };
    let ends = [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
    // (degree, knots, breaks, the knots after)
    let cases: [(usize, Vec<f64>, Vec<f64>, Vec<f64>); 4] = [
        (2, vec![0.0, 0.0, 0.0, 0.5 + e, 1.0, 1.0, 1.0], vec![e, 0.5, 1.0 - e], ends.to_vec()),
        (2, vec![0.0, 0.0, 0.0, e, 0.5, 1.0 - e, 1.0, 1.0, 1.0], vec![0.5], ends.to_vec()),
        (1, vec![0.0, 0.0, 0.5 - e, 0.5 + e, 1.0, 1.0], vec![0.5], vec![0.0, 0.0, 0.5, 1.0, 1.0]),
        (2, vec![0.0, 0.0, 0.0, 0.25, 1.0, 1.0, 1.0], vec![0.5], vec![0.0, 0.0, 0.0, 0.25, 1.0, 1.0, 1.0]),
    ];
    for (p, knots, breaks, want) in cases {
        let c = curve(p, knots);
        let s = snapped(&c, &breaks).unwrap();
        assert_eq!(s.space.knots(), want);
        assert_eq!((s.points.first(), s.points.last()), (c.points.first(), c.points.last()));
        for i in 0..=50 {
            let t = i as f64 / 50.0;
            assert!((s.space.eval(&s.points, t, 0).unwrap().x - t).abs() < 1e-11, "{want:?} at {t}");
        }
        // And one space holds it beside another curve that breaks there.
        let other = curve(1, vec![0.0, 0.0, 0.5, 1.0, 1.0]);
        let (space, rows) = compatible(&[&c, &other], &[0.5], 3).unwrap();
        assert_eq!(space.domain(), [0.0, 1.0]);
        for row in &rows {
            assert!((space.eval(row, 0.3, 0).unwrap().x - 0.3).abs() < 1e-11);
        }
    }
}

/// An edge whose two end weights differ, evened: the same point at the same parameter all along,
/// one weight at both ends, and its end points to the bit.
#[test]
fn an_edge_with_evened_end_weights_is_the_same_curve_at_every_parameter() {
    let edge = IsoEdge {
        degree: 3,
        knots: vec![0.1, 0.1, 0.1, 0.1, 0.4, 0.4, 0.55, 0.7, 0.7, 0.7, 0.7],
        points: (0..7).map(|i| Vec3::new(i as f64, (i * i % 5) as f64, 1.0 - 0.3 * i as f64)).collect(),
        weights: Some(vec![1.0, 0.6, 1.4, 2.0, 0.9, 1.1, 3.0]),
    };
    let even = edge.levelled().unwrap();
    assert_eq!((even.degree, even.domain()), (4, edge.domain()));
    assert_eq!(even.end_weights(), [1.0, 1.0]);
    assert_eq!((even.points.first(), even.points.last()), (edge.points.first(), edge.points.last()));
    assert!(even.weights.as_ref().unwrap().iter().all(|w| *w > 0.0));
    for i in 0..=300 {
        let t = (0.1 + 0.6 * i as f64 / 300.0).min(0.7);
        let (p, q) = (eval_edge_h(&edge, t).unwrap().project().unwrap(), eval_edge_h(&even, t).unwrap().project().unwrap());
        assert!(p.dist(q) < 1e-12 * 10.0, "at {t}: {p:?} {q:?}");
    }
}

/// Loops of six and seven sides with two rational edges whose end-to-start weight ratios (1.5² and
/// 0.8²) no constants cancel: refused before. The fill holds each edge at its own parameter, and
/// the bowl round it.
#[test]
fn a_loop_of_rational_edges_with_unequal_end_weights_fills() {
    for n in [6, 7] {
        let edges: Vec<IsoEdge> = (0..n)
            .map(|k| match k {
                0 => bowl_rational(n, k, 1.5),
                2 => bowl_rational(n, k, 0.8),
                _ => bowl_edge(n, k, [0.0, 0.5, 1.0]),
            })
            .collect();
        assert!(corner_scales(&edges).is_err(), "constants cannot do it");
        let fill = iso_fill(&edges, &mut bowl_beside(&edges), &spec()).unwrap_or_else(|e| panic!("{n} sides: {e}"));
        assert_eq!(fill.patches.len(), n);
        assert_edges_held(&fill, &edges);
        assert!(fill.achieved.normal_excess <= spec().angle_tol, "{n} sides: {:?}", fill.achieved);
        assert!(!any_fold(&fill), "{n} sides");
    }
}

/// A loop constants alone close (the ratios 1.5² and 1.5⁻² cancel) keeps its edges as they are:
/// the patch is of their own degree, its boundary rows their control points, their weights
/// scaled by one constant an edge (1 on edge 0, 1.5² on the two after it).
#[test]
fn a_loop_constants_close_keeps_its_edges_control_points() {
    let edges = vec![bowl_rational(4, 0, 1.5), bowl_rational(4, 1, 1.0), bowl_rational(4, 2, 1.0 / 1.5), bowl_rational(4, 3, 1.0)];
    let sides = loop_sides(&edges, spec().corner_turn).0;
    assert!(levelled_edges(&edges, &sides).is_none());
    assert!(levelled_edges(&window(), &loop_sides(&window(), spec().corner_turn).0).is_none());
    let quilt = Quilt::new(&edges, &sides, false, &[Vec::new(), Vec::new()], 2).unwrap();
    let patch = &quilt.patches[0];
    assert_eq!((patch.counts(), patch.spaces[0].degree(), patch.spaces[1].degree()), ([3, 3], 2, 2));
    // Row by row the loop's way: side 0 along v = 0, 1 up u = 1, 2 back along v = 1, 3 down u = 0.
    let cells = [[(0, 0), (1, 0), (2, 0)], [(2, 0), (2, 1), (2, 2)], [(2, 2), (1, 2), (0, 2)], [(0, 2), (0, 1), (0, 0)]];
    let weights = [[1.0, 1.5, 2.25], [2.25; 3], [2.25, 1.5, 1.0], [1.0; 3]];
    for ((edge, cells), weights) in edges.iter().zip(cells).zip(weights) {
        for (((i, j), w), p) in cells.into_iter().zip(weights).zip(&edge.points) {
            assert!(patch.at(i, j).dist(*p) < 1e-12 && (patch.weight(i, j) - w).abs() < 1e-13, "({i}, {j})");
        }
    }
}

/// A 10 x 10 square whose bottom and top edges are lines that break at `at`: past it they run
/// `fast[0]` and `fast[1]` times as fast along the bottom and the top, both seen from the left. All
/// four edges have `simple` as their other knots.
fn broken_square(at: f64, fast: [f64; 2], simple: &[f64]) -> Vec<IsoEdge> {
    let edge = |x: &dyn Fn(f64) -> Vec3, breaks: &[f64]| {
        let mut knots: Vec<f64> = simple.iter().chain(breaks).chain(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).copied().collect();
        knots.sort_by(f64::total_cmp);
        // A line's control points are its points half way between the knots each depends on.
        let points = (1..knots.len() - 2).map(|i| x(0.5 * (knots[i] + knots[i + 1]))).collect();
        IsoEdge { degree: 2, knots, points, weights: None }
    };
    let broken = move |fast: f64, y: f64| {
        let x = 10.0 / (1.0 + fast * (1.0 - at) / at);
        move |t: f64| Vec3::new(if t <= at { x * t / at } else { x + (10.0 - x) * (t - at) / (1.0 - at) }, y, 0.0)
    };
    let (bottom, top) = (broken(fast[0], 0.0), broken(fast[1], 10.0));
    vec![
        edge(&bottom, &[at, at]),
        edge(&|t| Vec3::new(10.0, 10.0 * t, 0.0), &[]),
        edge(&|t| top(1.0 - t), &[1.0 - at, 1.0 - at]),
        edge(&|t| Vec3::new(0.0, 10.0 * (1.0 - t), 0.0), &[]),
    ]
}

/// The plane the square lies in, met tangent from all four sides.
fn flat_beside(p: Vec3) -> (Vec3, Vec3) {
    let leave = if p.y < 1e-9 {
        Vec3::Y
    } else if p.x > 10.0 - 1e-9 {
        -Vec3::X
    } else if p.y > 10.0 - 1e-9 {
        -Vec3::Y
    } else {
        Vec3::X
    };
    (Vec3::Z, leave)
}

/// The largest angle (degrees) a fill's normal turns by across the breaks of its patches' spaces
/// that are as many times as the degree.
fn largest_crease(fill: &IsoFill) -> f64 {
    let mut worst = 0.0f64;
    for patch in &fill.patches {
        let s = &patch.surface;
        for d in 0..2 {
            let space = Space::new(s.degree()[d], s.knots()[d].clone()).unwrap();
            for (x, m) in interior_knots(&space) {
                if m < space.degree() {
                    continue;
                }
                for k in 1..40 {
                    let t = f64::from(k) / 40.0;
                    let normal = |x: f64| {
                        let (_, su, sv) = s.derivs(if d == 0 { [x, t] } else { [t, x] }).unwrap();
                        su.cross(sv)
                    };
                    let (a, b) = (normal(x - 1e-9), normal(x + 1e-9));
                    worst = worst.max(a.cross(b).len().det_atan2(a.dot(b)).to_degrees());
                }
            }
        }
    }
    worst
}

/// A crown on a tangent fill whose edges break creases it across the breaks, and kept tangent it
/// does not (#37173): with the edges as fast on both sides of a break, three times as fast past it,
/// and three times on one edge and twice on the other. Past a break off the middle, the crown's own
/// slopes on the two sides differ, so a plain average of the rows beside it, without the speeds,
/// would leave 15 degrees and more there. Where the ratio changes along the break it is followed at
/// the control points, to within the degree Stitch takes. The loop stays to the bit.
#[test]
fn a_crown_kept_tangent_leaves_no_crease_where_the_edges_break() {
    let eighths: Vec<f64> = (1..8).map(|k| f64::from(k) / 8.0).filter(|k| *k != 0.375 && *k != 0.625).collect();
    for (fast, most) in [([1.0, 1.0], 0.05), ([3.0, 3.0], 0.05), ([3.0, 2.0], 1.0)] {
        let edges = broken_square(0.375, fast, &eighths);
        let fill =
            |crown: f64, crease_free: bool| iso_fill(&edges, &mut beside_by(&edges, flat_beside), &IsoSpec { crown, crease_free, ..spec() }).unwrap();
        let (plain, creased, smooth) = (fill(0.0, false), fill(0.2, false), fill(0.2, true));
        let turns = [&plain, &creased, &smooth].map(largest_crease);
        eprintln!("{fast:?}: the normal turns by {turns:?} degrees across the breaks: plain, crowned, crowned and kept tangent");
        assert!(turns[0] < 0.01 && turns[1] > 5.0 && turns[2] < most, "{fast:?}: {turns:?}");
        for i in 0..=20 {
            let x = f64::from(i) / 20.0;
            for uv in [[x, 0.0], [x, 1.0], [0.0, x], [1.0, x]] {
                let at = |f: &IsoFill| f.patches[0].surface.eval(uv[0], uv[1]).unwrap();
                assert_eq!(at(&plain), at(&smooth), "the loop moved at {uv:?}");
            }
        }
        let beside = |f: &IsoFill| f.patches[0].surface.eval(0.7, 0.5).unwrap().z;
        assert!((beside(&smooth) - beside(&creased)).abs() < 0.05 * beside(&creased), "{fast:?}: {} for {}", beside(&smooth), beside(&creased));
    }
}

/// With one break and no other knots, the only row the crown moves is the one on the break: kept
/// tangent there it would be flat. The spaces are refined for it, and it rises.
#[test]
fn a_crown_kept_tangent_is_not_flattened_where_only_the_break_has_room() {
    let edges = broken_square(0.375, [1.0, 1.0], &[]);
    let fill = iso_fill(&edges, &mut beside_by(&edges, flat_beside), &IsoSpec { crown: 0.2, crease_free: true, ..spec() }).unwrap();
    let (rise, turn) = (fill.patches[0].surface.eval(0.5, 0.5).unwrap().z, largest_crease(&fill));
    assert!(rise > 1.0 && turn < 0.05, "risen {rise}, turned {turn} degrees");
}

/// #41578: a round opening of radius 10 whose rim is two half-ellipses lying in two slightly
/// tilted planes meeting at (±10, 0, 20) and rising by `r1` and `r2` at y = ±10. Previously,
/// `foot_gluing` projected the vertical crease kink onto the nearly horizontal radial spoke,
/// yielding a vanishing `alpha` and blowing up the ring into a 214 mm tall dome for a 0.1 mm rise.
/// Each rise pair must now fill with area between π·10² and the two flat half-ellipses' combined
/// area, height near the rim's rise, no folds, and non-flat corners.
#[test]
fn a_nearly_flat_two_curve_round_opening_fills_near_its_rim() {
    // Exact rational quadratic half-ellipse on cylinder x^2 + y^2 = 100 in plane z = 20 + (rise/10)*|y|,
    // built from two quarter-ellipse spans with middle weight cos(45°) = 1/sqrt(2).
    let half_ellipse = |rise: f64, sign_y: f64| -> IsoEdge {
        let r = 10.0_f64;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let z_top = 20.0 + rise;
        let pts = if sign_y > 0.0 {
            vec![Vec3::new(r, 0.0, 20.0), Vec3::new(r, r, z_top), Vec3::new(0.0, r, z_top), Vec3::new(-r, r, z_top), Vec3::new(-r, 0.0, 20.0)]
        } else {
            vec![Vec3::new(-r, 0.0, 20.0), Vec3::new(-r, -r, z_top), Vec3::new(0.0, -r, z_top), Vec3::new(r, -r, z_top), Vec3::new(r, 0.0, 20.0)]
        };
        IsoEdge { degree: 2, knots: vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0], points: pts, weights: Some(vec![1.0, w, 1.0, w, 1.0]) }
    };

    // Exact surface area and z range of a quilt by 6-point Gauss–Legendre quadrature per knot span.
    let measure_quilt = |fill: &IsoFill| -> (f64, f64, f64) {
        let mut area = 0.0;
        let (mut z_min, mut z_max) = (f64::INFINITY, f64::NEG_INFINITY);
        let unique_breaks = |knots: &[f64]| -> Vec<f64> {
            let mut b = knots.to_vec();
            b.dedup_by(|x, y| (*x - *y).abs() <= 1e-12);
            b
        };
        for p in &fill.patches {
            let s = ExactSurface::new(&Surface::RationalSpline {
                u_knots: p.surface.knots()[0].clone(),
                v_knots: p.surface.knots()[1].clone(),
                homogeneous: (0..p.surface.count()[0])
                    .map(|i| (0..p.surface.count()[1]).map(|j| p.surface.point(i, j)).map(|hp| [hp.x, hp.y, hp.z, hp.w]).collect())
                    .collect(),
            })
            .unwrap();
            let ub = unique_breaks(&p.surface.knots()[0]);
            let vb = unique_breaks(&p.surface.knots()[1]);
            for wu in ub.windows(2) {
                let (u0, u1) = (wu[0], wu[1]);
                for wv in vb.windows(2) {
                    let (v0, v1) = (wv[0], wv[1]);
                    for &(xu, wu_g) in &GAUSS6 {
                        let u = 0.5 * (u0 + u1) + 0.5 * (u1 - u0) * xu;
                        for &(xv, wv_g) in &GAUSS6 {
                            let v = 0.5 * (v0 + v1) + 0.5 * (v1 - v0) * xv;
                            let (pt, su, sv) = s.derivs(u, v).unwrap();
                            area += su.cross(sv).len() * 0.25 * (u1 - u0) * (v1 - v0) * wu_g * wv_g;
                            z_min = z_min.min(pt.z);
                            z_max = z_max.max(pt.z);
                        }
                    }
                }
            }
        }
        (area, z_min, z_max)
    };

    let circle_area = std::f64::consts::PI * 100.0;
    for (r1, r2) in [(0.1_f64, 0.1_f64), (1.0, 1.0), (3.0, 1.0), (3.0, 3.0), (6.0, 6.0)] {
        let edges = vec![half_ellipse(r1, 1.0), half_ellipse(r2, -1.0)];
        let mut g0 = |_k: usize, ts: &[f64]| -> Result<Vec<Option<Across>>, String> { Ok(vec![None; ts.len()]) };
        let fill = iso_fill(&edges, &mut g0, &IsoSpec { tol: 2e-5, ..spec() }).unwrap_or_else(|e| panic!("rises {r1}/{r2}: {e}"));
        assert_eq!(fill.patches.len(), 5, "{r1}/{r2}: ring of 5 patches");
        assert_edges_held(&fill, &edges);
        assert!(!any_fold(&fill), "{r1}/{r2}: fill folds");
        let (area, z_min, z_max) = measure_quilt(&fill);
        let max_area = 0.5 * circle_area * ((1.0 + (r1 / 10.0).det_powi(2)).sqrt() + (1.0 + (r2 / 10.0).det_powi(2)).sqrt());
        let rise_max = r1.max(r2);
        let height = z_max - 20.0;
        assert!(area >= circle_area - 1e-3 && area <= max_area + 1e-3, "{r1}/{r2}: area {area} outside [{circle_area}, {max_area}]");
        assert!(z_min >= 20.0 - 1e-3 && height <= rise_max + 1e-2, "{r1}/{r2}: z=[{z_min}, {z_max}]");
    }

    // G1 tangent cap on a radius-10 tube: a tiny off-level perturbation (1e-6 mm or 0.001 mm) must
    // match the level rim's cap height (~4.77 mm) without jumping, and both 2-arc and 4-arc rims
    // at 0.1 mm off level must build smooth tangent domes without freeing the seam into a tall cap.
    let quarter_ellipse = |rise: f64, q: usize| -> IsoEdge {
        let r = 10.0_f64;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let z_top = 20.0 + rise;
        let pts = match q {
            0 => vec![Vec3::new(r, 0.0, 20.0), Vec3::new(r, r, z_top), Vec3::new(0.0, r, z_top)],
            1 => vec![Vec3::new(0.0, r, z_top), Vec3::new(-r, r, z_top), Vec3::new(-r, 0.0, 20.0)],
            2 => vec![Vec3::new(-r, 0.0, 20.0), Vec3::new(-r, -r, z_top), Vec3::new(0.0, -r, z_top)],
            _ => vec![Vec3::new(0.0, -r, z_top), Vec3::new(r, -r, z_top), Vec3::new(r, 0.0, 20.0)],
        };
        IsoEdge { degree: 2, knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: pts, weights: Some(vec![1.0, w, 1.0]) }
    };
    let radial = |p: Vec3| (Vec3::new(p.x, p.y, 0.0).normalized().unwrap(), Vec3::Z);
    let s_g1 = IsoSpec { tol: 2e-5, ..spec() };
    let level_2 = iso_fill(
        &[half_ellipse(0.0, 1.0), half_ellipse(0.0, -1.0)],
        &mut beside_by(&[half_ellipse(0.0, 1.0), half_ellipse(0.0, -1.0)], radial),
        &s_g1,
    )
    .unwrap();
    let (_, _, level_2_zmax) = measure_quilt(&level_2);
    let level_2_h = level_2_zmax - 20.0;
    let q4_0: Vec<IsoEdge> = (0..4).map(|q| quarter_ellipse(0.0, q)).collect();
    let level_4 = iso_fill(&q4_0, &mut beside_by(&q4_0, radial), &s_g1).unwrap();
    let (_, _, level_4_zmax) = measure_quilt(&level_4);
    let level_4_h = level_4_zmax - 20.0;
    for rise in [1e-6_f64, 1e-3, 1e-2, 0.1] {
        let e2 = vec![half_ellipse(rise, 1.0), half_ellipse(rise, -1.0)];
        let f2 = iso_fill(&e2, &mut beside_by(&e2, radial), &s_g1).unwrap_or_else(|e| panic!("2-arc g1 rise={rise}: {e}"));
        assert!(!any_fold(&f2), "2-arc g1 rise={rise} folds");
        let (_, _, zmax2) = measure_quilt(&f2);
        let h2 = zmax2 - 20.0;

        let e4: Vec<IsoEdge> = (0..4).map(|q| quarter_ellipse(rise, q)).collect();
        let f4 = iso_fill(&e4, &mut beside_by(&e4, radial), &s_g1).unwrap_or_else(|e| panic!("4-arc g1 rise={rise}: {e}"));
        assert!(!any_fold(&f4), "4-arc g1 rise={rise} folds");
        let (_, _, zmax4) = measure_quilt(&f4);
        let h4 = zmax4 - 20.0;

        if rise <= 1e-3 {
            assert!((h2 - level_2_h).abs() < 0.05, "2-arc g1 rise={rise}: h={h2} vs level {level_2_h}");
            assert!((h4 - level_4_h).abs() < 0.05, "4-arc g1 rise={rise}: h={h4} vs level {level_4_h}");
        } else {
            assert!((h2 - level_2_h).abs() < 1.5, "2-arc g1 rise={rise}: h={h2} vs level {level_2_h}");
            assert!((h4 - level_4_h).abs() < 1.5, "4-arc g1 rise={rise}: h={h4} vs level {level_4_h}");
        }
    }
}
