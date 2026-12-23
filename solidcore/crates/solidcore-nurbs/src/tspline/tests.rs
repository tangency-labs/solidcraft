use super::*;

/// A small deterministic generator (a 64-bit LCG), for reproducible random surfaces.
struct Lcg(u64);
impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A tensor surface with random control points in a 10 mm cube and weights in [0.5, 1.5].
fn random_surface(seed: u64, ku: Vec<f64>, kv: Vec<f64>, degree: [usize; 2]) -> Tensor {
    let mut rng = Lcg(seed);
    let n = (ku.len() - degree[0] - 1) * (kv.len() - degree[1] - 1);
    let ctrl = (0..n)
        .map(|_| {
            let p = Vec3::new(rng.unit(), rng.unit(), rng.unit()) * 10.0;
            HPoint::weighted(p, 0.5 + rng.unit())
        })
        .collect();
    Tensor {
        degree,
        knots: [ku, kv],
        ctrl,
    }
}

/// A tensor surface's domain `[[s₀, s₁], [t₀, t₁]]`.
fn tensor_domain(n: &Tensor) -> [[f64; 2]; 2] {
    let [cs, ct] = n.count().unwrap();
    [
        [n.knots[0][n.degree[0]], n.knots[0][cs]],
        [n.knots[1][n.degree[1]], n.knots[1][ct]],
    ]
}

/// A tensor surface's point at `(s, t)` ([`crate::tensor::point`]).
fn tensor_eval(n: &Tensor, s: f64, t: f64) -> Vec3 {
    let count = n.count().unwrap();
    let [x, y, z] = crate::tensor::point(n.degree, &n.knots, count, &n.ctrl, [s, t], |h| {
        [h.x, h.y, h.z, h.w]
    })
    .unwrap();
    Vec3::new(x, y, z)
}

/// The knot `u` inserted once along `dir` into every row of control points
/// ([`crate::knot_cut::insert_knot`]).
fn insert_knot(n: &Tensor, dir: Dir, u: f64) -> Tensor {
    let [cs, ct] = n.count().unwrap();
    let d = dir.pick(0, 1);
    let (along, lines) = dir.pick((cs, ct), (ct, cs));
    let at = |i: usize, j: usize| n.ctrl[j * cs + i];
    let mut knots = Vec::new();
    let mut rows = Vec::new();
    for line in 0..lines {
        let row: Vec<[f64; 4]> = (0..along)
            .map(|k| {
                if dir == Dir::S {
                    at(k, line)
                } else {
                    at(line, k)
                }
            })
            .map(|h| [h.x, h.y, h.z, h.w])
            .collect();
        let (k, r) = crate::knot_cut::insert_knot(n.degree[d], &n.knots[d], &row, u).unwrap();
        knots = k;
        rows.push(
            r.into_iter()
                .map(|c| HPoint {
                    x: c[0],
                    y: c[1],
                    z: c[2],
                    w: c[3],
                })
                .collect::<Vec<_>>(),
        );
    }
    let len = rows[0].len();
    let ctrl = match dir {
        Dir::S => rows.concat(),
        Dir::T => (0..len)
            .flat_map(|j| rows.iter().map(move |r| r[j]))
            .collect(),
    };
    let mut all = n.knots.clone();
    all[d] = knots;
    Tensor {
        degree: n.degree,
        knots: all,
        ctrl,
    }
}

fn uniform(n: usize) -> Vec<f64> {
    (0..n).map(|k| k as f64).collect()
}

fn col(i: usize, j0: usize, j1: usize) -> Segment {
    Segment::Column { i, j0, j1 }
}
fn row(j: usize, i0: usize, i1: usize) -> Segment {
    Segment::Row { j, i0, i1 }
}

/// 7 × 7 lines, row 3 only from column 0 to column 3: one T-junction at (3, 3) whose
/// extension runs along s.
fn t_mesh() -> TMesh {
    let mut segs: Vec<Segment> = (0..7).map(|i| col(i, 0, 6)).collect();
    segs.extend([0, 1, 2, 4, 5, 6].map(|j| row(j, 0, 6)));
    segs.push(row(3, 0, 3));
    TMesh::from_segments(uniform(7), uniform(7), &segs).unwrap()
}

fn random_points(seed: u64, n: usize) -> (Vec<Vec3>, Vec<f64>) {
    let mut rng = Lcg(seed);
    let pts = (0..n)
        .map(|_| Vec3::new(rng.unit(), rng.unit(), rng.unit()) * 10.0)
        .collect();
    let w = (0..n).map(|_| 0.5 + rng.unit()).collect();
    (pts, w)
}

fn t_spline(seed: u64) -> TSpline {
    let mesh = t_mesh();
    let (pts, w) = random_points(seed, mesh.vertices().len());
    TSpline::new(mesh, [3, 3], &pts, &w).unwrap()
}

/// A clamped bicubic NURBS with uneven interior knots, as a T-spline.
fn tensor_spline(seed: u64) -> (Tensor, TSpline) {
    let ku = vec![0.0, 0.0, 0.0, 0.0, 0.2, 0.45, 0.5, 0.8, 1.0, 1.0, 1.0, 1.0];
    let kv = vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.6, 1.0, 1.0, 1.0, 1.0];
    let n = random_surface(seed, ku, kv, [3, 3]);
    let ts = TSpline::from_tensor(&n).unwrap();
    (n, ts)
}

fn grid_params(dom: [[f64; 2]; 2], k: usize) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for i in 0..=k {
        for j in 0..=k {
            let s = dom[0][0] + (dom[0][1] - dom[0][0]) * i as f64 / k as f64;
            let t = dom[1][0] + (dom[1][1] - dom[1][0]) * j as f64 / k as f64;
            out.push((s, t));
        }
    }
    out
}

fn max_deviation(a: &TSpline, b: &TSpline) -> f64 {
    assert_eq!(a.domain(), b.domain());
    grid_params(a.domain(), 60)
        .into_iter()
        .map(|(s, t)| a.eval(s, t).unwrap().dist(b.eval(s, t).unwrap()))
        .fold(0.0, f64::max)
}

#[test]
fn tmesh_validation_refuses_malformed_meshes() {
    let frame = |extra: &[Segment]| -> Vec<Segment> {
        let mut s = vec![col(0, 0, 4), col(4, 0, 4), row(0, 0, 4), row(4, 0, 4)];
        s.extend_from_slice(extra);
        s
    };
    let full: Vec<Segment> = (1..4).flat_map(|k| [col(k, 0, 4), row(k, 0, 4)]).collect();
    assert!(TMesh::from_segments(uniform(5), uniform(5), &frame(&full)).is_ok());
    // A dangling edge, an L-shaped corner, an open boundary, an empty line.
    let mut dangling = full.clone();
    dangling.push(col(2, 0, 4));
    dangling.retain(|s| *s != row(2, 0, 4));
    dangling.push(row(2, 0, 1));
    dangling.push(row(2, 3, 4));
    assert!(
        TMesh::from_segments(uniform(5), uniform(5), &frame(&dangling)).is_ok(),
        "T-junctions on both sides are fine"
    );
    let dangling_edge = frame(&[
        col(1, 0, 4),
        col(3, 0, 4),
        row(1, 0, 4),
        row(2, 0, 4),
        row(3, 0, 1),
        col(2, 0, 3),
    ]);
    assert!(
        TMesh::from_segments(uniform(5), uniform(5), &dangling_edge).is_err(),
        "edge ending inside a face"
    );
    let mut l_shape = frame(&[
        col(1, 0, 4),
        col(2, 0, 4),
        col(3, 0, 4),
        row(1, 0, 4),
        row(3, 0, 4),
    ]);
    l_shape.push(row(2, 0, 2));
    l_shape.retain(|s| *s != col(2, 0, 4));
    l_shape.extend([col(2, 0, 2), col(2, 3, 4)]);
    assert!(
        TMesh::from_segments(uniform(5), uniform(5), &l_shape).is_err(),
        "L-shaped face corner"
    );
    assert!(
        TMesh::from_segments(uniform(5), uniform(5), &full).is_err(),
        "no outer rectangle"
    );
    let mut empty = frame(&full);
    empty.retain(|s| *s != col(2, 0, 4));
    assert!(
        TMesh::from_segments(uniform(5), uniform(5), &empty).is_err(),
        "a column without edges"
    );
    assert!(TMesh::from_segments(
        vec![0.0, 1.0, f64::NAN, 3.0, 4.0],
        uniform(5),
        &frame(&full)
    )
    .is_err());
    assert!(
        TMesh::from_segments(vec![0.0, 2.0, 1.0, 3.0, 4.0], uniform(5), &frame(&full)).is_err()
    );
    assert!(TMesh::from_segments(uniform(5), uniform(5), &[col(9, 0, 4)]).is_err());
    assert!(TMesh::from_segments(uniform(5), uniform(5), &[col(1, 3, 3)]).is_err());
    assert!(matches!(
        TMesh::tensor(uniform(MAX_INDEX_LINES + 1), uniform(2)),
        Err(SplineError::TooLarge(_))
    ));
    assert!(matches!(
        TMesh::tensor(uniform(2048), uniform(2048)),
        Err(SplineError::TooLarge(_))
    ));
    assert!(TMesh::tensor(uniform(1), uniform(3)).is_err());
}

#[test]
fn local_knot_vectors_are_read_off_rays() {
    let ts = t_spline(1);
    let m = ts.mesh();
    assert!(
        m.vertex_at(4, 3).is_none(),
        "(4, 3) lies on a column edge only"
    );
    assert!(m.vertex_at(3, 3).is_some(), "the T-junction is a vertex");
    let knots = |i, j| {
        let k = m.vertex_at(i, j).unwrap();
        let (s, t) = ts.local_knots(k).unwrap();
        (s.to_vec(), t.to_vec())
    };
    assert_eq!(
        knots(2, 3),
        (vec![0.0, 1.0, 2.0, 3.0, 4.0], vec![1.0, 2.0, 3.0, 4.0, 5.0])
    );
    assert_eq!(knots(3, 4).1, vec![2.0, 3.0, 4.0, 5.0, 6.0]);
    // The ray down column 4 passes (4, 3), which carries no row edge.
    assert_eq!(knots(4, 4).1, vec![1.0, 2.0, 4.0, 5.0, 6.0]);
    assert_eq!(knots(4, 2).1, vec![0.0, 1.0, 2.0, 4.0, 5.0]);
    // Rays leaving the mesh repeat the boundary line.
    assert_eq!(
        knots(0, 0),
        (vec![0.0, 0.0, 0.0, 1.0, 2.0], vec![0.0, 0.0, 0.0, 1.0, 2.0])
    );
    assert_eq!(knots(6, 5).1, vec![2.0, 4.0, 5.0, 6.0, 6.0]);
}

#[test]
fn regular_tspline_is_the_tensor_nurbs_surface() {
    for (seed, degree, ku, kv) in [
        (
            2,
            [3, 3],
            vec![0.0, 0.0, 0.0, 0.0, 0.2, 0.45, 0.5, 0.8, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.6, 1.0, 1.0, 1.0, 1.0],
        ),
        (
            3,
            [3, 1],
            vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.4, 1.0, 1.0],
        ),
        (
            4,
            [5, 3],
            vec![0.0; 6]
                .into_iter()
                .chain([0.3, 0.7])
                .chain([1.0; 6])
                .collect(),
            vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
        ),
    ] {
        let n = random_surface(seed, ku, kv, degree);
        let ts = TSpline::from_tensor(&n).unwrap();
        assert!(ts.mesh().is_regular() && ts.is_analysis_suitable());
        assert_eq!(ts.domain(), tensor_domain(&n));
        let worst = grid_params(tensor_domain(&n), 40)
            .into_iter()
            .map(|(s, t)| ts.eval(s, t).unwrap().dist(tensor_eval(&n, s, t)))
            .fold(0.0, f64::max);
        assert!(
            worst < 1e-12,
            "degree {degree:?}: T-spline differs from NURBS by {worst}"
        );
        assert_eq!(
            ts.to_tensor().unwrap(),
            n,
            "NURBS → T-spline → NURBS is exact"
        );
    }
    // An unclamped NURBS is clamped on the way in (same surface).
    let n = random_surface(5, uniform(10), uniform(9), [3, 3]);
    let ts = TSpline::from_tensor(&n).unwrap();
    let worst = grid_params(tensor_domain(&n), 30)
        .into_iter()
        .map(|(s, t)| ts.eval(s, t).unwrap().dist(tensor_eval(&n, s, t)))
        .fold(0.0, f64::max);
    assert!(worst < 1e-12, "unclamped: {worst}");
    assert!(
        TSpline::from_tensor(&random_surface(6, uniform(9), uniform(9), [2, 3])).is_err(),
        "even degree"
    );
}

#[test]
fn blending_functions_sum_to_one_with_t_junctions() {
    let ts = t_spline(1);
    assert!(ts.is_analysis_suitable());
    let n = ts.mesh().vertices().len();
    let mut worst = 0.0f64;
    for (s, t) in grid_params(ts.domain(), 64) {
        let sum: f64 = (0..n).map(|k| ts.blending(k, s, t).unwrap()).sum();
        worst = worst.max((sum - 1.0).abs());
    }
    assert!(worst < 1e-14, "partition of unity off by {worst}");
}

#[test]
fn derivatives_match_finite_differences() {
    let ts = t_spline(9);
    let h = 1e-6;
    let mut worst = 0.0f64;
    for (s, t) in grid_params([[1.05, 4.95], [1.05, 4.95]], 17) {
        let [_, ds, dt] = ts.derivs(s, t).unwrap();
        let fs = (ts.eval(s + h, t).unwrap() - ts.eval(s - h, t).unwrap()) / (2.0 * h);
        let ft = (ts.eval(s, t + h).unwrap() - ts.eval(s, t - h).unwrap()) / (2.0 * h);
        worst = worst.max((ds - fs).len()).max((dt - ft).len());
    }
    assert!(worst < 1e-6, "derivative error {worst}");
    assert!(ts.normal(3.0, 3.0).unwrap().is_some());
}

#[test]
fn analysis_suitability_follows_t_junction_extensions() {
    assert!(tensor_spline(1).1.is_analysis_suitable());
    let ext = t_mesh().extensions([3, 3]);
    assert_eq!(
        ext,
        vec![Extension {
            dir: Dir::S,
            at: 3,
            range: [2, 5],
            from: (3, 3)
        }]
    );
    assert!(t_mesh().is_analysis_suitable([3, 3]));
    // Row 4 stops at column 4 (extension along s over columns 3..7 on row 4: column 5 has no
    // edge there) and column 5 stops at row 3 (extension along t over rows 2..6 on column 5):
    // they cross at (5, 4).
    let mut segs: Vec<Segment> = [0, 1, 2, 3, 4, 6, 7, 8]
        .iter()
        .map(|&i| col(i, 0, 8))
        .collect();
    segs.push(col(5, 0, 3));
    segs.extend([0, 1, 2, 3, 5, 6, 7, 8].map(|j| row(j, 0, 8)));
    segs.push(row(4, 0, 4));
    let m = TMesh::from_segments(uniform(9), uniform(9), &segs).unwrap();
    let ext = m.extensions([3, 3]);
    assert!(ext.contains(&Extension {
        dir: Dir::S,
        at: 4,
        range: [3, 7],
        from: (4, 4)
    }));
    assert!(ext.contains(&Extension {
        dir: Dir::T,
        at: 5,
        range: [2, 6],
        from: (5, 3)
    }));
    assert!(!m.is_analysis_suitable([3, 3]));
    // Refining it does not repair it (only suitable T-splines are kept suitable), but stays exact.
    let (pts, w) = random_points(4, m.vertices().len());
    let ts = TSpline::new(m, [3, 3], &pts, &w).unwrap();
    let r = ts
        .refine(&[Cut::S {
            s: 2.5,
            t0: 2.0,
            t1: 3.0,
        }])
        .unwrap();
    assert!(max_deviation(&ts, &r) < 1e-12);
}

#[test]
fn a_cut_across_the_domain_is_boehm_knot_insertion() {
    let (n, ts) = tensor_spline(4);
    let r = ts
        .refine(&[
            Cut::S {
                s: 0.33,
                t0: 0.0,
                t1: 1.0,
            },
            Cut::T {
                t: 0.75,
                s0: 0.0,
                s1: 1.0,
            },
        ])
        .unwrap();
    assert!(r.mesh().is_regular());
    let want = insert_knot(&insert_knot(&n, Dir::S, 0.33), Dir::T, 0.75);
    let got = r.to_tensor().unwrap();
    assert_eq!(got.knots, want.knots);
    let worst = got
        .ctrl
        .iter()
        .zip(&want.ctrl)
        .map(|(a, b)| (*a - *b).xyz().len() + (a.w - b.w).abs())
        .fold(0.0, f64::max);
    assert!(worst < 1e-12, "control points differ by {worst}");
}

#[test]
fn local_refinement_keeps_the_surface() {
    let (_, ts) = tensor_spline(7);
    let before = ts.mesh().vertices().len();
    let r = ts
        .refine(&[Cut::S {
            s: 0.33,
            t0: 0.3,
            t1: 0.6,
        }])
        .unwrap();
    let dev = max_deviation(&ts, &r);
    eprintln!(
        "local cut: {} → {} vertices, AS {}, max deviation {dev:e}",
        before,
        r.mesh().vertices().len(),
        r.is_analysis_suitable()
    );
    assert!(dev < 1e-12, "deviation {dev}");
    assert!(
        r.mesh().vertices().len() <= before + 4,
        "a one-face cut stays local"
    );
    assert!(r.is_analysis_suitable());
    // Refining again near the new T-junctions, and across them.
    let r2 = r
        .refine(&[
            Cut::T {
                t: 0.45,
                s0: 0.2,
                s1: 0.45,
            },
            Cut::S {
                s: 0.39,
                t0: 0.3,
                t1: 0.45,
            },
        ])
        .unwrap();
    let dev2 = max_deviation(&ts, &r2);
    eprintln!(
        "second refinement: {} vertices, max deviation {dev2:e}",
        r2.mesh().vertices().len()
    );
    assert!(dev2 < 1e-12, "deviation {dev2}");
    assert!(
        r2.is_analysis_suitable(),
        "refinement keeps analysis-suitability"
    );
    let n2 = r2.mesh().vertices().len();
    let pu = grid_params(r2.domain(), 50)
        .into_iter()
        .map(|(s, t)| ((0..n2).map(|k| r2.blending(k, s, t).unwrap()).sum::<f64>() - 1.0).abs())
        .fold(0.0, f64::max);
    assert!(
        pu < 1e-14,
        "partition of unity after refinement off by {pu}"
    );
    // A rational T-spline with T-junctions.
    let t = t_spline(3);
    let r3 = t
        .refine(&[
            Cut::S {
                s: 2.5,
                t0: 2.0,
                t1: 4.0,
            },
            Cut::T {
                t: 3.5,
                s0: 3.0,
                s1: 5.0,
            },
        ])
        .unwrap();
    let dev3 = max_deviation(&t, &r3);
    eprintln!(
        "rational T-spline: {} → {} vertices, max deviation {dev3:e}",
        t.mesh().vertices().len(),
        r3.mesh().vertices().len()
    );
    assert!(dev3 < 1e-12, "deviation {dev3}");
}

#[test]
fn random_local_refinements_keep_the_surface() {
    let mut rng = Lcg(42);
    let mut worst = 0.0f64;
    let mut vertices = 0;
    for round in 0..40 {
        let (_, ts) = tensor_spline(round);
        let mut cur = ts.clone();
        for _ in 0..=(rng.unit() * 3.0) as usize {
            let v = 0.05 + 0.9 * (rng.unit() * 40.0).round() / 40.0;
            let a = (rng.unit() * 8.0).round() / 10.0;
            let b = (a + 0.1 + (rng.unit() * 5.0).round() / 10.0).min(1.0);
            let cut = if rng.unit() < 0.5 {
                Cut::S { s: v, t0: a, t1: b }
            } else {
                Cut::T { t: v, s0: a, s1: b }
            };
            cur = cur
                .refine(&[cut])
                .unwrap_or_else(|e| panic!("round {round}: {cut:?}: {e}"));
        }
        assert!(
            cur.is_analysis_suitable(),
            "round {round}: refinement keeps analysis-suitability"
        );
        vertices += cur.mesh().vertices().len() - ts.mesh().vertices().len();
        worst = worst.max(max_deviation(&ts, &cur));
    }
    eprintln!(
        "random refinements: max deviation {worst:e}, {vertices} vertices added over 40 rounds"
    );
    assert!(worst < 1e-12, "deviation {worst}");
}

fn check_patches(ts: &TSpline, patches: &[BezierPatch]) -> f64 {
    let [ds, dt] = ts.domain();
    let area: f64 = patches
        .iter()
        .map(|p| (p.s[1] - p.s[0]) * (p.t[1] - p.t[0]))
        .sum();
    assert!(
        (area - (ds[1] - ds[0]) * (dt[1] - dt[0])).abs() < 1e-12,
        "the patches tile the domain"
    );
    let mut worst = 0.0f64;
    for p in patches {
        for (s, t) in grid_params([p.s, p.t], 6) {
            worst = worst.max(p.eval(s, t).unwrap().dist(ts.eval(s, t).unwrap()));
        }
    }
    worst
}

#[test]
fn bezier_extraction_reproduces_the_surface() {
    let ts = t_spline(5);
    let patches = ts.bezier_elements().unwrap();
    let dev = check_patches(&ts, &patches);
    eprintln!(
        "Bézier extraction, T-junction mesh: {} patches, max deviation {dev:e}",
        patches.len()
    );
    assert!(dev < 1e-12);
    let (n, tensor) = tensor_spline(8);
    let patches = tensor.bezier_elements().unwrap();
    assert_eq!(patches.len(), 5 * 3, "one patch per pair of knot spans");
    assert!(check_patches(&tensor, &patches) < 1e-12);
    let _ = n;
    let refined = tensor
        .refine(&[
            Cut::S {
                s: 0.33,
                t0: 0.3,
                t1: 0.6,
            },
            Cut::T {
                t: 0.45,
                s0: 0.2,
                s1: 0.45,
            },
        ])
        .unwrap();
    let patches = refined.bezier_elements().unwrap();
    let dev = check_patches(&refined, &patches);
    eprintln!(
        "Bézier extraction, refined: {} patches, max deviation {dev:e}",
        patches.len()
    );
    assert!(dev < 1e-12);
}

/// A tensor with a control that is not finite, or a weight that is not positive, is refused when
/// it is counted, clamped or turned into a T-spline, even where clamping has nothing to cut.
#[test]
fn a_tensor_with_a_bad_control_is_refused() {
    let good = Tensor {
        degree: [1, 1],
        knots: [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
        ctrl: vec![HPoint::weighted(Vec3::ZERO, 1.0); 4],
    };
    assert!(good.clamped().is_ok());
    for bad in [
        HPoint {
            x: f64::NAN,
            ..HPoint::weighted(Vec3::ZERO, 1.0)
        },
        HPoint {
            w: 0.0,
            ..HPoint::weighted(Vec3::ZERO, 1.0)
        },
    ] {
        let mut t = good.clone();
        t.ctrl[1] = bad;
        assert!(
            t.count().is_err() && t.clamped().is_err() && TSpline::from_tensor(&t).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn hostile_tspline_input_is_refused() {
    let mesh = t_mesh();
    let n = mesh.vertices().len();
    let (pts, w) = random_points(1, n);
    assert!(TSpline::new(mesh.clone(), [3, 3], &pts, &w).is_ok());
    let mut bad = pts.clone();
    bad[3] = Vec3::new(f64::NAN, 0.0, 0.0);
    assert!(TSpline::new(mesh.clone(), [3, 3], &bad, &w).is_err());
    let mut bw = w.clone();
    bw[0] = 0.0;
    assert!(TSpline::new(mesh.clone(), [3, 3], &pts, &bw).is_err());
    bw[0] = f64::INFINITY;
    assert!(TSpline::new(mesh.clone(), [3, 3], &pts, &bw).is_err());
    assert!(TSpline::new(mesh.clone(), [3, 3], &pts[1..], &w[1..]).is_err());
    assert!(matches!(
        TSpline::new(mesh.clone(), [2, 3], &pts, &w),
        Err(SplineError::Unsupported(_))
    ));
    assert!(TSpline::new(mesh.clone(), [0, 3], &pts, &w).is_err());
    assert!(TSpline::new(mesh.clone(), [9, 3], &pts, &w).is_err());
    // Degree 5 needs the three outermost lines each way complete; row 3 is not, so a mesh
    // whose row 2 stops short is refused.
    let mut segs: Vec<Segment> = (0..7).map(|i| col(i, 0, 6)).collect();
    segs.extend([0, 1, 3, 4, 5, 6].map(|j| row(j, 0, 6)));
    segs.push(row(2, 0, 3));
    let short_frame = TMesh::from_segments(uniform(7), uniform(7), &segs).unwrap();
    let (p6, w6) = random_points(3, short_frame.vertices().len());
    assert!(TSpline::new(short_frame.clone(), [3, 3], &p6, &w6).is_ok());
    assert!(TSpline::new(short_frame, [5, 5], &p6, &w6).is_err());
    // A row of knots repeated so often that a blending function is empty.
    let m = TMesh::tensor(vec![0.0, 0.0, 0.0, 1.0, 2.0], uniform(5)).unwrap();
    let (p, w5) = random_points(2, 25);
    assert!(TSpline::new(m, [3, 3], &p, &w5).is_err());
    // An empty domain.
    let m = TMesh::tensor(vec![0.0, 1.0, 1.0, 2.0], uniform(4)).unwrap();
    assert!(TSpline::new(m, [3, 3], &p[..16], &w5[..16]).is_err());

    let ts = TSpline::new(mesh, [3, 3], &pts, &w).unwrap();
    for (s, t) in [
        (f64::NAN, 2.0),
        (2.0, f64::INFINITY),
        (0.5, 2.0),
        (2.0, 5.5),
    ] {
        assert!(
            ts.eval(s, t).is_err() && ts.derivs(s, t).is_err() && ts.blending(0, s, t).is_err()
        );
    }
    assert!(ts.blending(n + 5, 2.0, 2.0).is_err());
    for cut in [
        Cut::S {
            s: f64::NAN,
            t0: 1.0,
            t1: 2.0,
        },
        Cut::S {
            s: 2.5,
            t0: 2.0,
            t1: 1.0,
        },
        Cut::S {
            s: 2.5,
            t0: 2.0,
            t1: f64::INFINITY,
        },
        Cut::S {
            s: 0.5,
            t0: 1.0,
            t1: 2.0,
        },
        Cut::T {
            t: 5.0,
            s0: 1.0,
            s1: 2.0,
        },
        Cut::T {
            t: 9.0,
            s0: 1.0,
            s1: 2.0,
        },
        Cut::S {
            s: 2.5,
            t0: 8.0,
            t1: 9.0,
        },
    ] {
        assert!(ts.refine(&[cut]).is_err(), "{cut:?}");
    }
    assert!(matches!(
        ts.refine(&vec![
            Cut::S {
                s: 2.5,
                t0: 1.0,
                t1: 2.0
            };
            5000
        ]),
        Err(SplineError::TooLarge(_))
    ));
    // Refining the same line twice is a no-op the second time.
    let a = ts
        .refine(&[Cut::S {
            s: 2.5,
            t0: 1.0,
            t1: 5.0,
        }])
        .unwrap();
    let b = a
        .refine(&[Cut::S {
            s: 2.5,
            t0: 1.0,
            t1: 5.0,
        }])
        .unwrap();
    assert_eq!(a, b);
}

/// A cubic cage over 100 × 60, its corner at the origin.
fn cage(spans: [usize; 2]) -> TSpline {
    TSpline::flat_cage([100.0, 60.0], spans, 3).unwrap()
}

/// `ts` with vertex `k` moved by `by`, its frame points taking their share.
fn lifted(ts: &TSpline, k: usize, by: Vec3) -> TSpline {
    let mut delta = vec![Vec3::ZERO; ts.points().len()];
    delta[k] = by;
    ts.edge_shares(&mut delta);
    let points: Vec<Vec3> = ts
        .points()
        .iter()
        .zip(&delta)
        .map(|(p, d)| *p + *d)
        .collect();
    TSpline::new(ts.mesh().clone(), ts.degree(), &points, &ts.weights()).unwrap()
}

/// A cubic cage of 4 × 3 squares shows 5 × 4 points, joined by 4 · 4 lines along s and 5 · 3
/// along t; the frame line at each side, hidden, makes 7 × 6 points in all. Its 12 squares are the
/// spans, each named by its middle; the surface is the rectangle, evenly parametrised.
#[test]
fn a_flat_cage_is_its_rectangle_with_a_hidden_frame() {
    let ts = cage([4, 3]);
    assert_eq!(ts.points().len(), 7 * 6);
    assert_eq!(ts.frame_vertices().iter().filter(|h| !**h).count(), 5 * 4);
    assert_eq!(ts.cage_lines().len(), 4 * 4 + 5 * 3);
    let squares = ts.cage_squares().unwrap();
    assert_eq!(squares.len(), 12);
    assert!(squares
        .iter()
        .any(|q| q.at == [1.5, 2.5] && q.outline.len() == 4));
    for (s, t) in grid_params(ts.domain(), 12) {
        let p = ts.eval(s, t).unwrap();
        let want = Vec3::new(25.0 * s, 20.0 * t, 0.0);
        assert!(p.dist(want) < 1e-12, "({s}, {t}) → {p:?}");
    }
}

/// The edge of the surface is the curve of the cage's edge points alone, through its corners.
/// Lifting a corner by 10 lifts the surface's corner by 10; lifting the middle edge point lifts
/// the edge there by 10 · 2/3 (a uniform cubic's weight at its knot); lifting the point inside it
/// leaves the edge where it was. Grid lines −1…5 each way, vertex (i, j) number 7j + i: the corner
/// is vertex (1, 1), number 8; the edge point (2, 0) is (3, 1), number 10; the point inside it is
/// (3, 2), number 17.
#[test]
fn the_edge_is_the_curve_of_the_cage_edge_points() {
    let ts = cage([4, 4]);
    let up = Vec3::new(0.0, 0.0, 10.0);
    for (k, s, z) in [(8, 0.0, 10.0), (10, 2.0, 20.0 / 3.0), (17, 2.0, 0.0)] {
        let p = lifted(&ts, k, up).eval(s, 0.0).unwrap();
        assert!(
            (p.z - z).abs() < 1e-12,
            "vertex {k}: the edge at ({s}, 0) is at {p:?}, not z = {z}"
        );
    }
}

/// Splitting a square puts a cross in it and nowhere else: its middle and a point on each side, 5
/// points, and its 4 quarters in place of it, 19 squares. The other points stay; the new ones are
/// on the cage, halfway along the sides and in the middle. The flat surface stays flat. Merging the
/// quarters gives back the cage before the split.
#[test]
fn a_split_stays_in_its_square_and_merging_its_quarters_undoes_it() {
    let ts = cage([4, 4]);
    let r = ts.split_squares(&[[1.5, 1.5]]).unwrap();
    assert_eq!(r.points().len(), ts.points().len() + 5);
    assert_eq!(r.cage_squares().unwrap().len(), 19);
    let after = r.points();
    assert!(
        ts.points().iter().all(|p| after.contains(p)),
        "every point stays where it was"
    );
    // Square [1, 2] × [1, 2] of a 100 × 60 cage of 4 × 4: x = 25·s, y = 15·t.
    for at in [
        Vec3::new(37.5, 15.0, 0.0),
        Vec3::new(37.5, 22.5, 0.0),
        Vec3::new(25.0, 22.5, 0.0),
    ] {
        assert!(after.contains(&at), "a new point at {at:?}");
    }
    for (s, t) in grid_params(r.domain(), 16) {
        assert!(r.eval(s, t).unwrap().z.abs() < 1e-12);
    }
    let quarters = [[1.25, 1.25], [1.75, 1.25], [1.25, 1.75], [1.75, 1.75]];
    assert_eq!(r.merge_squares(&quarters).unwrap(), ts);
    assert!(
        ts.split_squares(&[[1.0, 1.5]]).is_err(),
        "a point on a grid line is in no square"
    );
    assert!(ts.split_squares(&[[9.0, 1.5]]).is_err());
}

/// A square on the cage's edge has its new lines carried across the hidden frame band: one hidden
/// point more for each edge it is on, beside the 5 the user sees. Its new middle point then moves
/// like any point inside the cage: lifted by 10, the surface rises there and its edge, all four
/// sides, stays at z = 0. Merging the quarters gives back the cage. The corner square [0, 1]²
/// (two edges), [1, 2] × [0, 1] (the bottom) and [3, 4] × [2, 3] (the right side) of a 4 × 4 grid
/// over 100 × 60: the middle of the square holding (s, t) is at (25·s, 15·t).
#[test]
fn a_split_on_the_edge_keeps_the_edge_when_its_middle_moves() {
    let ts = cage([4, 4]);
    for (at, hidden) in [([0.5, 0.5], 2), ([1.5, 0.5], 1), ([3.5, 2.5], 1)] {
        let r = ts.split_squares(&[at]).unwrap();
        assert_eq!(r.points().len(), ts.points().len() + 5 + hidden, "{at:?}");
        let here = Vec3::new(25.0 * at[0], 15.0 * at[1], 0.0);
        let middle = r.points().iter().position(|p| *p == here).unwrap();
        let up = lifted(&r, middle, Vec3::new(0.0, 0.0, 10.0));
        assert!(
            up.eval(at[0], at[1]).unwrap().z > 1.0,
            "{at:?}: the middle rises"
        );
        for k in 0..=40 {
            let u = f64::from(k) / 10.0;
            for (s, t) in [(u, 0.0), (u, 4.0), (0.0, u), (4.0, u)] {
                let z = up.eval(s, t).unwrap().z;
                assert!(
                    z.abs() < 1e-12,
                    "{at:?}: the edge at ({s}, {t}) moved to z = {z}"
                );
            }
        }
        let quarters = [[-0.25, -0.25], [0.25, -0.25], [-0.25, 0.25], [0.25, 0.25]]
            .map(|[ds, dt]| [at[0] + ds, at[1] + dt]);
        assert_eq!(r.merge_squares(&quarters).unwrap(), ts, "{at:?}");
    }
}

/// Merging a 2 × 2 block takes out the one point inside it: 16 squares become 13. Squares that make
/// no rectangle, or one square alone, are refused.
#[test]
fn a_merge_takes_two_or_more_squares_that_make_a_rectangle() {
    let ts = cage([4, 4]);
    let m = ts
        .merge_squares(&[[0.5, 0.5], [1.5, 0.5], [0.5, 1.5], [1.5, 1.5]])
        .unwrap();
    assert_eq!(m.points().len(), ts.points().len() - 1);
    assert_eq!(m.cage_squares().unwrap().len(), 13);
    assert!(
        ts.merge_squares(&[[0.5, 0.5], [1.5, 1.5]]).is_err(),
        "corner to corner"
    );
    assert!(
        ts.merge_squares(&[[0.5, 0.5], [1.5, 0.5], [0.5, 1.5]])
            .is_err(),
        "an L of three"
    );
    assert!(ts.merge_squares(&[[0.5, 0.5]]).is_err());
}

/// The grid lines carried across give one tensor surface, the same as the T-spline with its
/// T-junctions.
#[test]
fn as_one_tensor_is_regular_and_the_same_surface() {
    let split = cage([4, 4]).split_squares(&[[1.5, 1.5]]).unwrap();
    let ts = lifted(&split, 30, Vec3::new(0.0, 0.0, 7.0));
    assert!(!ts.mesh().is_regular());
    let one = ts.as_one_tensor();
    assert!(one.mesh().is_regular());
    assert!(max_deviation(&ts, &one) < 1e-10);
}
