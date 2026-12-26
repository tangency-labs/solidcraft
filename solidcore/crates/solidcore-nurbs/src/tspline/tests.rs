use super::start::Role;
use super::unfold::RimPlace;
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
///
/// With weights other than 1 the rule is homogeneous (`edge_shares`): the edge's
/// weighted point at `(2, 0)` gains `N ΔB_e`, `N = 2/3` the edge point's column's weight there and
/// `ΔB_e` the change of its weighted point, and nothing from the point inside. So a lift by 10 of
/// the edge point of weight `w_e` puts the edge at `z = 10 w_e N / D`, `D = Σ w_k B_k(2, 0)` the
/// denominator there; doubling its weight puts it at `(S D + N B_e) / (D + N w_e)`, `S` the edge's
/// point before; lifting the point inside or doubling its weight leaves the edge where it was.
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

    let weights: Vec<f64> = (0..ts.points().len())
        .map(|k| 0.5 + 0.25 * (k % 5) as f64)
        .collect();
    let heavy = TSpline::new(ts.mesh().clone(), [3, 3], &ts.points(), &weights).unwrap();
    let n = 2.0 / 3.0;
    let d: f64 = (0..weights.len())
        .map(|k| weights[k] * heavy.blending(k, 2.0, 0.0).unwrap())
        .sum();
    let before = heavy.eval(2.0, 0.0).unwrap();
    let z = lifted(&heavy, 10, up).eval(2.0, 0.0).unwrap().z;
    let want = 10.0 * weights[10] * n / d;
    assert!((z - want).abs() < 1e-12, "the edge at z = {z}, not {want}");
    assert!(lifted(&heavy, 17, up).eval(2.0, 0.0).unwrap().z.abs() < 1e-12);
    let doubled = |k: usize| {
        let r = heavy.weighted_by(&[k], WeightChange::By(2.0)).unwrap();
        let mut points = heavy.points();
        for &(f, p) in &r.moved {
            points[f] = p;
        }
        TSpline::new(heavy.mesh().clone(), [3, 3], &points, &r.weights).unwrap()
    };
    let b = heavy.homogeneous()[10];
    let want = (before * d + b.xyz() * n) / (d + n * b.w);
    let got = doubled(10).eval(2.0, 0.0).unwrap();
    assert!(max_coord(got - want) < 1e-12, "{got:?}, not {want:?}");
    let got = doubled(17).eval(2.0, 0.0).unwrap();
    assert!(max_coord(got - before) < 1e-12, "{got:?}, not {before:?}");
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
/// no rectangle, or one square alone, are refused. A merge that an attached side's rule would undo
/// is refused with a tip; with no side the same two squares merge, one line fewer.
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

    // With side T0 attached, its band reaches across this cage, and the attach rule carries a
    // column that stops inside it out to the frame: two middle squares side by side lose only part
    // of the line at s = 2, which the rule puts back, so the merge is refused with its tip, not kept
    // as a no-op. The whole band of squares either side of that line merges.
    let t0 = [(0, Side::T0, 0)];
    let r = ts.merge_squares_ruled(&[(0, [1.5, 1.5]), (0, [2.5, 1.5])], &t0);
    assert!(
        matches!(&r, Err(SplineError::Invalid(m)) if m.contains("can't be merged on their own") && m.contains("s = 2") && m.contains("Tip:")),
        "{r:?}"
    );
    let band: Vec<(usize, [f64; 2])> = (0..4)
        .flat_map(|j| {
            [
                (0, [1.5, f64::from(j) + 0.5]),
                (0, [2.5, f64::from(j) + 0.5]),
            ]
        })
        .collect();
    let (m, _) = ts.merge_squares_ruled(&band, &t0).unwrap();
    assert!(m.cage_lines().len() < ts.cage_lines().len());
    let (plain, _) = ts
        .merge_squares_ruled(&[(0, [1.5, 1.5]), (0, [2.5, 1.5])], &[])
        .unwrap();
    assert_eq!(plain.cage_lines().len(), ts.cage_lines().len() - 1);
}

/// Split in two (the `cage::split_two` module notes), on a 4 × 4 cage over 100 × 60 (point (s, t)
/// at (25·s, 15·t)). A row of three squares running along t, s from 1 to 2 and t from 0 to 3:
/// lengthwise, one column at s = 1.5 from t = 0 to 3, its 4 points halfway along the squares'
/// sides and one hidden in the frame band below the edge, 3 squares more; crosswise, three rows
/// at t = 0.5, 1.5, 2.5 from s = 1 to 2, 2 points each, none in a band. A lone square of a cage
/// over 60 × 100 (15 × 25 squares) runs along its longer sides, along t: lengthwise a column,
/// crosswise a row, 2 points each. The ring of 4 charts of 2 × 2 squares round a hole: its 8
/// squares beside the rim (t from 0 to 1), lengthwise across the joins, gain one full row at
/// t = 0.5 in every chart, 8 points round (shared on the joins), no column, no T-junction. A
/// 2 × 2 block (50 × 30) runs along s, the longer way: lengthwise, rows at t = 0.5 and 1.5 from
/// s = 0 to 2, 3 points and one in the frame band each; crosswise as many, in columns. An L of 3 of
/// its squares runs along s too, its short row one point less. The whole of the 60 × 100 cage cut
/// crosswise gains a row in each of its 4 rows and no column.
#[test]
fn a_split_in_two_cuts_along_or_across_the_row_the_squares_make() {
    let ts = cage([4, 4]);
    let column: Vec<(usize, [f64; 2])> = (0..3).map(|j| (0, [1.5, f64::from(j) + 0.5])).collect();
    let (along, report) = ts
        .split_squares_in_two(&column, RowCut::Lengthwise)
        .unwrap();
    assert_eq!(report, SplitReport::default());
    assert_eq!(along.points().len(), ts.points().len() + 5);
    assert_eq!(along.cage_squares().unwrap().len(), 16 + 3);
    assert_eq!(
        along.mesh().t_knots(),
        ts.mesh().t_knots(),
        "no row is added"
    );
    for y in [0.0, 15.0, 30.0, 45.0] {
        assert!(
            along.points().contains(&Vec3::new(37.5, y, 0.0)),
            "a point at (37.5, {y})"
        );
    }
    let (across, _) = ts.split_squares_in_two(&column, RowCut::Crosswise).unwrap();
    assert_eq!(across.points().len(), ts.points().len() + 6);
    assert_eq!(
        across.mesh().s_knots(),
        ts.mesh().s_knots(),
        "no column is added"
    );
    for y in [7.5, 22.5, 37.5] {
        for x in [25.0, 50.0] {
            assert!(
                across.points().contains(&Vec3::new(x, y, 0.0)),
                "a point at ({x}, {y})"
            );
        }
    }

    let tall = TSpline::flat_cage([60.0, 100.0], [4, 4], 3).unwrap();
    let lone = [(0, [2.5, 2.5])];
    let (along, _) = tall
        .split_squares_in_two(&lone, RowCut::Lengthwise)
        .unwrap();
    let (across, _) = tall.split_squares_in_two(&lone, RowCut::Crosswise).unwrap();
    for (r, new) in [
        (&along, [[37.5, 50.0], [37.5, 75.0]]),
        (&across, [[30.0, 62.5], [45.0, 62.5]]),
    ] {
        assert_eq!(r.points().len(), tall.points().len() + 2);
        for [x, y] in new {
            assert!(
                r.points().contains(&Vec3::new(x, y, 0.0)),
                "a point at ({x}, {y})"
            );
        }
    }

    let round = ring(4, 2, &[-1.0, 0.0, 1.0, 2.0, 3.0]);
    let rim: Vec<(usize, [f64; 2])> = (0..4)
        .flat_map(|k| [(k, [0.5, 0.5]), (k, [1.5, 0.5])])
        .collect();
    let (along, _) = round
        .split_squares_in_two(&rim, RowCut::Lengthwise)
        .unwrap();
    assert_eq!(along.points().len(), round.points().len() + 8);
    assert_eq!(along.cage_squares().unwrap().len(), 16 + 8);
    for k in 0..4 {
        let m = along.chart_mesh(k).unwrap();
        assert_eq!(
            m.s_knots(),
            round.chart_mesh(k).unwrap().s_knots(),
            "chart {k}"
        );
        let y = m.t_knots().iter().position(|&v| v == 0.5).unwrap();
        assert!(
            (0..2).all(|i| m.row_edge(i, y)),
            "chart {k}: the row runs its whole width"
        );
    }
    assert!(along.is_analysis_suitable());

    let block = [[0.5, 0.5], [1.5, 0.5], [0.5, 1.5], [1.5, 1.5]].map(|q| (0, q));
    for (picks, more) in [(&block[..], 8), (&block[..3], 7)] {
        let (along, _) = ts.split_squares_in_two(picks, RowCut::Lengthwise).unwrap();
        let (across, _) = ts.split_squares_in_two(picks, RowCut::Crosswise).unwrap();
        assert_eq!(along.points().len(), ts.points().len() + more);
        assert_eq!(across.points().len(), ts.points().len() + more);
        assert_eq!(along.mesh().s_knots(), ts.mesh().s_knots(), "rows only");
        assert_eq!(across.mesh().t_knots(), ts.mesh().t_knots(), "columns only");
    }
    let all: Vec<(usize, [f64; 2])> = tall
        .cage_squares()
        .unwrap()
        .iter()
        .map(|q| (q.chart, q.at))
        .collect();
    let (doubled, _) = tall.split_squares_in_two(&all, RowCut::Crosswise).unwrap();
    assert_eq!(doubled.cage_squares().unwrap().len(), 32);
    assert_eq!(doubled.mesh().s_knots(), tall.mesh().s_knots());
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

/// Frames per side. A cubic grid of lines −1…5 each way with no
/// frame line at S1 (a side to be joined): the domain reaches that side's last column, `[0, 5] ×
/// [0, 4]`; the functions anchored there read no line past it (the last line repeated, where a
/// sheet side's functions read the frame line); its vertices are not frame points. The counts are
/// checked, and such a T-spline has no tensor form of its own and attaches no side there. Refining
/// it keeps its surface (sampled short of s = 5, where its denominator vanishes until a join gives
/// the rays their knots) and its frames. Transposing the grid moves the counts with the sides, and
/// twice gives them back.
#[test]
fn a_side_without_frame_lines_has_the_domain_reach_it() {
    let lines: Vec<f64> = (0..7).map(|k| f64::from(k) - 1.0).collect();
    let mesh = TMesh::tensor(lines.clone(), lines).unwrap();
    let (pts, w) = random_points(4, mesh.vertices().len());
    let ctrl = weighted_points(&pts, &w).unwrap();
    let frames = [1, 0, 1, 1];
    let ts = TSpline::with_frames(mesh.clone(), [3, 3], frames, ctrl.clone()).unwrap();
    assert_eq!(ts.frames(), frames);
    assert_eq!(ts.domain(), [[0.0, 5.0], [0.0, 4.0]]);
    let hidden = ts.frame_vertices();
    for (k, &(i, j)) in ts.mesh().vertices().iter().enumerate() {
        let (ks, _) = ts.local_knots(k).unwrap();
        match i {
            6 => assert_eq!(ks, &[3.0, 4.0, 5.0, 5.0, 5.0][..], "no line past the side"),
            1 => assert_eq!(ks, &[-1.0, -1.0, 0.0, 1.0, 2.0][..], "the frame line at S0"),
            _ => {}
        }
        assert_eq!(hidden[k], i == 0 || j == 0 || j == 6, "vertex ({i}, {j})");
    }
    assert_eq!(
        TSpline::with_frames(mesh.clone(), [3, 3], sheet_frames([3, 3]), ctrl.clone()).unwrap(),
        TSpline::from_homogeneous(mesh.clone(), [3, 3], ctrl.clone()).unwrap()
    );
    assert!(TSpline::with_frames(mesh.clone(), [3, 3], [2, 1, 1, 1], ctrl.clone()).is_err());
    assert!(TSpline::with_frames(mesh, [3, 3], [1, 0, 1, 2], ctrl).is_err());
    assert!(matches!(ts.to_tensor(), Err(SplineError::Unsupported(_))));
    assert!(ts.attach_rule(&[(Side::S1, 0)]).is_err());

    let r = ts
        .refine(&[
            Cut::S {
                s: 2.5,
                t0: -1.0,
                t1: 5.0,
            },
            Cut::T {
                t: 1.5,
                s0: -1.0,
                s1: 5.0,
            },
        ])
        .unwrap();
    assert_eq!(r.frames(), frames);
    assert_eq!(r.domain(), ts.domain());
    assert!(r.points().len() > ts.points().len());
    let worst = grid_params([[0.0, 4.75], [0.0, 4.0]], 24)
        .into_iter()
        .map(|(s, t)| r.eval(s, t).unwrap().dist(ts.eval(s, t).unwrap()))
        .fold(0.0, f64::max);
    assert!(worst < 1e-10, "refinement moved the surface by {worst}");

    let g = &ts.mesh().grid;
    let turned = g.transposed();
    assert_eq!(turned.frames, [1, 1, 1, 0]);
    assert_eq!(&turned.transposed(), g);
}

// Atlases: several charts joined side to side.

/// The lines `a, a + 1, …, b`.
fn lines(a: i32, b: i32) -> Vec<f64> {
    (a..=b).map(f64::from).collect()
}

/// A chart with every line complete on the given lines, every value saved.
fn tensor_chart(s: &[f64], t: &[f64]) -> ChartDef {
    let (ns, nt) = (s.len(), t.len());
    let mut segments: Vec<Segment> = (0..ns).map(|i| col(i, 0, nt - 1)).collect();
    segments.extend((0..nt).map(|j| row(j, 0, ns - 1)));
    ChartDef {
        s: s.iter().map(|&v| Some(v)).collect(),
        t: t.iter().map(|&v| Some(v)).collect(),
        segments,
    }
}

/// A full-tensor chart's points in its vertex order (row by row), `at(s, t)` each.
fn chart_points_of(def: &ChartDef, at: impl Fn(f64, f64) -> HPoint) -> Vec<HPoint> {
    let mut out = Vec::new();
    for t in def.t.iter().flatten() {
        for s in def.s.iter().flatten() {
            out.push(at(*s, *t));
        }
    }
    out
}

/// The uncut cubic T-spline on lines −1…7 each way (9 × 9 points, weights 1) and its point at the
/// grid point `(s, t)`.
fn uncut(seed: u64) -> (TSpline, Vec<Vec3>) {
    let mesh = TMesh::tensor(lines(-1, 7), lines(-1, 7)).unwrap();
    let (pts, _) = random_points(seed, 81);
    let ts = TSpline::new(mesh, [3, 3], &pts, &[1.0; 81]).unwrap();
    (ts, pts)
}

fn uncut_point(pts: &[Vec3], s: f64, t: f64) -> HPoint {
    let (i, j) = ((s + 1.0) as usize, (t + 1.0) as usize);
    HPoint::weighted(pts[j * 9 + i], 1.0)
}

/// The rounding floor of two evaluations of one cubic sum of `n` terms by different paths (test
/// bound, derived): de Boor's recurrence has non-negative terms, so each univariate basis value
/// and its `k`-th derivative is within `γ_{3p}` of its exact value times the sum of the magnitudes
/// of its terms, which for unit-spaced knots is at most `(2p)^k`; the product of two adds one
/// rounding, and the sum of `n` terms `c_m B_m` is within `γ_n Σ|c_m| (2p)^k` of exact. So each
/// evaluation is within `γ_K (2p)^k Σ|c_m|` of the exact value, `K = n + 6p + 1`, and two of them
/// within twice that. A coordinate bound becomes a length with `√3 < 2`; with weights 1 the
/// numerator is the point (the denominator is 1 to the same rounding), which doubles it once more.
fn two_paths(ts: &TSpline, k: i32) -> f64 {
    let n = ts.points().len();
    let sum: f64 = ts
        .points()
        .iter()
        .map(|p| p.x.abs() + p.y.abs() + p.z.abs())
        .sum();
    let scale = (0..k).fold(1.0, |acc, _| acc * 6.0);
    8.0 * cad_geom::interval::gamma(n + 6 * 3 + 1) * scale * sum
}

/// The homogeneous numerator at `(s, t)` of chart `chart` and its first and second derivatives
/// along `dir`, read on its extended chart from the given sides of the knots.
fn numerator_jet(
    ts: &TSpline,
    chart: usize,
    s: f64,
    t: f64,
    dir: Dir,
    sides: [Limit; 2],
) -> [Vec3; 3] {
    let ext = &ts.atlas.as_ref().unwrap().ext[chart].spline;
    let mut acc = [Vec3::ZERO; 3];
    for (b, c) in ext.blends.iter().zip(&ext.ctrl) {
        let ns = local_basis(&b.sv, s, sides[0], 2);
        let nt = local_basis(&b.tv, t, sides[1], 2);
        let v = match dir {
            Dir::S => [ns[0] * nt[0], ns[1] * nt[0], ns[2] * nt[0]],
            Dir::T => [ns[0] * nt[0], ns[0] * nt[1], ns[0] * nt[2]],
        };
        for (a, x) in acc.iter_mut().zip(v) {
            *a += c.xyz() * x;
        }
    }
    acc
}

/// The uncut cage cut along the full column s = 3 into two charts joined there.
fn cut_in_two(pts: &[Vec3]) -> TSpline {
    let a = tensor_chart(&lines(-1, 3), &lines(-1, 7));
    let b = tensor_chart(&lines(3, 7), &lines(-1, 7));
    let points = [&a, &b].map(|d| chart_points_of(d, |s, t| uncut_point(pts, s, t)));
    let join = Join {
        a: (0, Side::S1),
        b: (1, Side::S0),
    };
    TSpline::from_chart_points([3, 3], &[a, b], &[join], &points).unwrap()
}

/// S2: one chart cut in two along a full line is the same surface. The knots are small integers,
/// so every running sum is exact and each chart's extended chart is the uncut grid line for line,
/// with its vertices in the same order: on each side's own half-open domain (the same sides of the
/// knots as the uncut T-spline reads) the sums are the same numbers in the same order, so the
/// points are equal bit for bit. Across the join the two charts read the two pieces of the spline
/// (the left chart from the left, the right from the right): the value and the first and second
/// derivatives across agree to the two paths' rounding (C2). The derived knots are `None` in the
/// charts as saved, and the saved form builds the same atlas.
#[test]
fn an_atlas_cut_along_a_full_line_is_the_uncut_surface() {
    let (one, pts) = uncut(11);
    let two = cut_in_two(&pts);
    assert_eq!(two.chart_count(), 2);
    assert_eq!(
        two.points().len(),
        81,
        "the points on the join are one each"
    );
    assert_eq!(two.chart_frames(0), Some([1, 0, 1, 1]));
    assert_eq!(two.chart_domain(1), Some([[3.0, 6.0], [0.0, 6.0]]));
    for (s, t) in grid_params([[0.0, 6.0], [0.0, 6.0]], 24) {
        let chart = usize::from(s >= 3.0);
        let p = two.eval_in(chart, s, t).unwrap();
        assert_eq!(p, one.eval(s, t).unwrap(), "({s}, {t}) on chart {chart}");
    }
    let bound: Vec<f64> = (0..3).map(|k| two_paths(&one, k)).collect();
    let mut jumps = [0.0f64; 3];
    for k in 0..=24 {
        let t = 6.0 * f64::from(k) / 24.0;
        let left = numerator_jet(&two, 0, 3.0, t, Dir::S, [Limit::Left, Limit::Right]);
        let right = numerator_jet(&two, 1, 3.0, t, Dir::S, [Limit::Right, Limit::Right]);
        for (j, (a, b)) in jumps.iter_mut().zip(left.iter().zip(&right)) {
            *j = j.max(a.dist(*b));
        }
    }
    for (k, (j, b)) in jumps.iter().zip(&bound).enumerate() {
        assert!(
            j <= b,
            "derivative {k} jumps by {j} across the join (floor {b})"
        );
    }
    let defs = two.chart_defs();
    assert!(
        defs[1].t.iter().skip(1).all(Option::is_none),
        "B's rows are carried from A"
    );
    assert_eq!(defs[1].s[0], Some(3.0), "each chart saves its origin");
    assert!(defs[0].s.iter().chain(&defs[0].t).all(Option::is_some));
    let again =
        TSpline::from_charts([3, 3], &defs, two.joins(), two.homogeneous().to_vec()).unwrap();
    assert_eq!(again, two);
    // One chart without joins is the plain T-spline, bit for bit.
    let plain = TSpline::from_charts([3, 3], &one.chart_defs(), &[], one.homogeneous().to_vec());
    assert_eq!(plain.unwrap(), one);
}

/// A cut cage (and a turned join): the uncut cage cut into four charts round the
/// valence-4 point (3, 3), the lower right one saved turned by a quarter (its s the uncut t, its t
/// minus the uncut s), so its join to the lower left chart turns and its join to the upper right
/// chart runs the opposite way. The charts' extended charts hold the diagonal chart at the corner.
/// The unturned charts' copies are the uncut grid line for line, so they are the uncut surface bit
/// for bit; the turned chart reads it to the two paths' rounding ([`two_paths`]). Across the
/// turned join the value and the derivatives across agree to that rounding, the first derivative
/// negated with the turned parameter.
#[test]
fn four_charts_round_a_regular_corner_are_the_uncut_surface() {
    let (one, pts) = uncut(12);
    let a = tensor_chart(&lines(-1, 3), &lines(-1, 3));
    let b = tensor_chart(&lines(-1, 3), &lines(-7, -3));
    let c = tensor_chart(&lines(-1, 3), &lines(3, 7));
    let d = tensor_chart(&lines(3, 7), &lines(3, 7));
    let at = |s: f64, t: f64| uncut_point(&pts, s, t);
    let points = [
        chart_points_of(&a, at),
        chart_points_of(&b, |sb, tb| at(-tb, sb)),
        chart_points_of(&c, at),
        chart_points_of(&d, at),
    ];
    let joins = [
        Join {
            a: (0, Side::S1),
            b: (1, Side::T1),
        },
        Join {
            a: (0, Side::T1),
            b: (2, Side::T0),
        },
        Join {
            a: (2, Side::S1),
            b: (3, Side::S0),
        },
        Join {
            a: (1, Side::S1),
            b: (3, Side::T0),
        },
    ];
    let four = TSpline::from_chart_points([3, 3], &[a, b, c, d], &joins, &points).unwrap();
    assert_eq!(four.points().len(), 81);
    assert!(four.is_analysis_suitable());
    let bound = two_paths(&one, 0);
    let mut worst = 0.0f64;
    for (s, t) in grid_params([[0.0, 6.0], [0.0, 6.0]], 24) {
        let want = one.eval(s, t).unwrap();
        let (chart, u, v) = match (s < 3.0, t < 3.0) {
            (true, true) => (0, s, t),
            (false, true) => (1, t, -s),
            (true, false) => (2, s, t),
            (false, false) => (3, s, t),
        };
        let got = four.eval_in(chart, u, v).unwrap();
        if chart == 1 {
            worst = worst.max(got.dist(want));
        } else {
            assert_eq!(got, want, "({s}, {t}) on chart {chart}");
        }
    }
    assert!(
        worst <= bound,
        "the turned chart is {worst} off (floor {bound})"
    );
    // Across the turned join s = 3, t in [0, 3): chart 0 from the left in s, chart 1 from below in
    // its t (= −s), so from the side s > 3.
    let mut jumps = [0.0f64; 3];
    for k in 0..12 {
        let t = 3.0 * f64::from(k) / 12.0;
        let left = numerator_jet(&four, 0, 3.0, t, Dir::S, [Limit::Left, Limit::Right]);
        let right = numerator_jet(&four, 1, t, -3.0, Dir::T, [Limit::Right, Limit::Left]);
        let turned = [right[0], -right[1], right[2]];
        for (j, (x, y)) in jumps.iter_mut().zip(left.iter().zip(&turned)) {
            *j = j.max(x.dist(*y));
        }
    }
    for (k, j) in jumps.iter().enumerate() {
        let floor = two_paths(&one, k as i32);
        assert!(
            *j <= floor,
            "derivative {k} jumps by {j} across the turned join"
        );
    }
    // The faces: one tensor face per chart, corners keyed by their sheet-wide points, the corner
    // (3, 3) one key for all four.
    let faces = four.sheet_faces().unwrap();
    assert_eq!(faces.len(), 4);
    let keys: std::collections::BTreeSet<u32> = faces
        .iter()
        .flat_map(|f| f.sides.iter().flatten().map(|p| p.key))
        .collect();
    assert_eq!(keys.len(), 9, "the four faces' corners are 9 sheet points");
}

/// S19: a quarter-turned join needs one degree both ways, and a chart joined to its own adjacent
/// side (or the same side) is refused.
#[test]
fn a_turned_join_of_mixed_degree_and_an_adjacent_self_join_are_refused() {
    let a = tensor_chart(&lines(-1, 3), &lines(0, 3));
    let b = tensor_chart(&lines(0, 3), &lines(-7, -3));
    let turned = Join {
        a: (0, Side::S1),
        b: (1, Side::T1),
    };
    let r = TSpline::from_charts([3, 1], &[a.clone(), b], &[turned], Vec::new());
    assert!(
        matches!(&r, Err(SplineError::Invalid(m)) if m.contains("one degree")),
        "{r:?}"
    );
    for side in [Side::T0, Side::S0] {
        let own = Join {
            a: (0, Side::S0),
            b: (0, side),
        };
        let r = TSpline::from_charts([3, 3], std::slice::from_ref(&a), &[own], Vec::new());
        assert!(
            matches!(&r, Err(SplineError::Invalid(m)) if m.contains("opposite")),
            "{r:?}"
        );
    }
}

/// S20: a split whose side lies on a join carries its line across, through the neighbour's square
/// to its far side: one more point there (by the split rule, halfway along that side), its point
/// on the join shared. Merging the four quarters takes the split and its carry out together and
/// gives the atlas back bit for bit, also after the carried point was moved.
#[test]
fn a_split_on_a_join_carries_its_line_and_merging_takes_both_out() {
    let (_, pts) = uncut(13);
    let two = cut_in_two(&pts);
    let split = two.split_squares_in(&[(0, [2.5, 1.5])]).unwrap();
    assert_eq!(split.points().len(), 81 + 5 + 1);
    let b = split.chart_mesh(1).unwrap();
    let (x4, y) = (
        b.s_knots().iter().position(|&v| v == 4.0).unwrap(),
        b.t_knots().iter().position(|&v| v == 1.5).unwrap(),
    );
    assert!(
        b.row_edge(0, y) && !b.row_edge(x4, y),
        "the carry crosses one square of B"
    );
    let far = split.chart_points(1).unwrap()[b.vertex_at(x4, y).unwrap()];
    // The split rule's point: from (4, 1) a half of the way to (4, 2).
    let half = pts[2 * 9 + 5] + (pts[3 * 9 + 5] - pts[2 * 9 + 5]) * 0.5;
    assert_eq!(
        split.points()[far],
        half,
        "the carried point is halfway along its side"
    );
    let quarters = [[2.25, 1.25], [2.75, 1.25], [2.25, 1.75], [2.75, 1.75]].map(|q| (0, q));
    assert_eq!(split.merge_squares_in(&quarters).unwrap(), two);
    let mut ctrl = split.homogeneous().to_vec();
    ctrl[far] = HPoint::weighted(half + Vec3::new(0.0, 0.0, 3.0), 1.0);
    let moved = TSpline::from_charts([3, 3], &split.chart_defs(), split.joins(), ctrl).unwrap();
    assert_eq!(moved.merge_squares_in(&quarters).unwrap(), two);
}

/// A carry crossed later: after the split carried row 1.5 into B, B's two squares beside the
/// join on either side of it are split, so B's column 3.5 crosses the carry (and their rows carry
/// back into A). Merging A's square back takes each line out of B up to its first crossing, at
/// s = 3.5, which becomes a T-junction. S21: squares on both sides of a join are not merged.
#[test]
fn a_crossed_carry_goes_up_to_the_crossing_and_joins_are_not_merged_across() {
    let (_, pts) = uncut(14);
    let two = cut_in_two(&pts);
    let split = two.split_squares_in(&[(0, [2.5, 1.5])]).unwrap();
    let crossed = split
        .split_squares_in(&[(1, [3.5, 1.25]), (1, [3.5, 1.75])])
        .unwrap();
    let a_squares: Vec<(usize, [f64; 2])> = crossed
        .cage_squares()
        .unwrap()
        .into_iter()
        .filter(|q| q.chart == 0 && (2.0..3.0).contains(&q.at[0]) && (1.0..2.0).contains(&q.at[1]))
        .map(|q| (0, q.at))
        .collect();
    assert_eq!(
        a_squares.len(),
        6,
        "the carries back cut two of A's quarters"
    );
    let merged = crossed.merge_squares_in(&a_squares).unwrap();
    let a = merged.chart_mesh(0).unwrap();
    assert_eq!(a.s_knots(), two.chart_mesh(0).unwrap().s_knots());
    assert_eq!(a.t_knots(), two.chart_mesh(0).unwrap().t_knots());
    let b = merged.chart_mesh(1).unwrap();
    let find = |k: &[f64], v: f64| k.iter().position(|&x| x == v).unwrap();
    let (x3, x35) = (find(b.s_knots(), 3.0), find(b.s_knots(), 3.5));
    for v in [1.25, 1.5, 1.75] {
        let y = find(b.t_knots(), v);
        assert!(!b.row_edge(x3, y), "row {v} is out of the join");
        assert!(b.row_edge(x35, y), "row {v} stays past the crossing");
    }
    let r = two.merge_squares_in(&[(0, [2.5, 0.5]), (1, [3.5, 0.5])]);
    assert!(
        matches!(&r, Err(SplineError::Invalid(m)) if m.contains("join")),
        "{r:?}"
    );
}

/// The ring of `charts` charts of `spans` squares round each (columns 0…spans), cubic, one square
/// across the domain between frame rows at −1 and 2: chart k's side S1 joined to chart k + 1's S0,
/// the last to the first. Its points lie on an annulus, by the column round it and the row.
pub(super) fn ring(charts: usize, spans: i32, rows: &[f64]) -> TSpline {
    let defs: Vec<ChartDef> = (0..charts)
        .map(|_| tensor_chart(&lines(0, spans), rows))
        .collect();
    let joins: Vec<Join> = (0..charts)
        .map(|k| Join {
            a: (k, Side::S1),
            b: ((k + 1) % charts, Side::S0),
        })
        .collect();
    let round = charts as f64 * f64::from(spans);
    let points: Vec<Vec<HPoint>> = defs
        .iter()
        .enumerate()
        .map(|(k, d)| {
            chart_points_of(d, |s, t| {
                let a = (k as f64 * f64::from(spans) + s) / round;
                // Corners of a square ring: a closed polygon of the four sides, unit-free.
                let (x, y) = match (4.0 * a) as u32 {
                    0 => (8.0 * a - 1.0, -1.0),
                    1 => (1.0, 8.0 * (a - 0.25) - 1.0),
                    2 => (1.0 - 8.0 * (a - 0.5), 1.0),
                    _ => (-1.0, 1.0 - 8.0 * (a - 0.75)),
                };
                let r = 3.0 + t;
                HPoint::weighted(Vec3::new(r * x, r * y, 0.5 * t * t), 1.0)
            })
        })
        .collect();
    TSpline::from_chart_points([3, 3], &defs, &joins, &points).unwrap()
}

/// S22: rings. Four charts of two squares round a hole, and one chart of eight squares joined to
/// itself, build; their points close round the ring (one per class: 8 columns × 4 rows); the
/// surface is C2 across every join, the closing one included, to the two paths' rounding; and the
/// knots saved once and carried round close within their floor (the saved form builds the same
/// atlas). Merging five squares of the one-chart ring leaves four round, which the ring rule
/// refuses, naming the ring.
#[test]
fn rings_of_charts_close_round_their_hole() {
    let rows = [-1.0, 0.0, 1.0, 2.0];
    for (charts, spans) in [(4, 2), (1, 8)] {
        let ts = ring(charts, spans, &rows);
        assert_eq!(ts.points().len(), 8 * 4, "{charts} charts");
        for k in 0..charts {
            let next = (k + 1) % charts;
            let mut jumps = [0.0f64; 3];
            for j in 0..=8 {
                let t = f64::from(j) / 8.0;
                let here = numerator_jet(
                    &ts,
                    k,
                    f64::from(spans),
                    t,
                    Dir::S,
                    [Limit::Left, Limit::Right],
                );
                let there = numerator_jet(&ts, next, 0.0, t, Dir::S, [Limit::Right, Limit::Right]);
                for (x, (a, b)) in jumps.iter_mut().zip(here.iter().zip(&there)) {
                    *x = x.max(a.dist(*b));
                }
            }
            for (d, x) in jumps.iter().enumerate() {
                let floor = two_paths(&ts, d as i32);
                assert!(
                    *x <= floor,
                    "{charts} charts: derivative {d} jumps by {x} at join {k}"
                );
            }
        }
        let again = TSpline::from_charts(
            [3, 3],
            &ts.chart_defs(),
            ts.joins(),
            ts.homogeneous().to_vec(),
        );
        assert_eq!(again.unwrap(), ts);
        // One face per chart, the ring closed by keys: each face's side at s₁ is the next face's side
        // at s₀, the same two points on the same line, so it is one edge (on one chart, a seam).
        let faces = ts.sheet_faces().unwrap();
        assert_eq!(faces.len(), charts);
        for (k, f) in faces.iter().enumerate() {
            let next = &faces[(k + 1) % charts];
            let keys = |side: &[sheet::SidePoint]| side.iter().map(|p| p.key).collect::<Vec<u32>>();
            assert_eq!(
                keys(&f.sides[1]),
                keys(&next.sides[3]),
                "{charts} charts, face {k}"
            );
            assert_eq!(f.lines[1], next.lines[3]);
        }
    }
    let one = ring(1, 8, &rows);
    let five: Vec<(usize, [f64; 2])> = (0..5).map(|k| (0, [f64::from(k) + 0.5, 0.5])).collect();
    let r = one.merge_squares_in(&five);
    assert!(
        matches!(&r, Err(SplineError::Invalid(m)) if m.contains("a ring of charts needs at least 5 squares round it")),
        "{r:?}"
    );
}

/// S23: a ring saved with four squares round, and closing-join knots that disagree beyond their
/// floor, are refused, naming the ring or the join.
#[test]
fn a_short_ring_and_disagreeing_closing_knots_are_refused() {
    let rows = [-1.0, 0.0, 1.0, 2.0];
    let short = TSpline::from_charts(
        [3, 3],
        &[tensor_chart(&lines(0, 4), &rows)],
        &[Join {
            a: (0, Side::S1),
            b: (0, Side::S0),
        }],
        vec![HPoint::weighted(Vec3::ZERO, 1.0); 16],
    );
    assert!(
        matches!(&short, Err(SplineError::Invalid(m)) if m.contains("a ring of charts needs at least 5 squares round it")),
        "{short:?}"
    );
    let ts = ring(4, 2, &rows);
    let mut defs = ts.chart_defs();
    defs[3].t = [-1.0, 0.0, 1.25, 2.0].map(Some).to_vec();
    let r = TSpline::from_charts([3, 3], &defs, ts.joins(), ts.homogeneous().to_vec());
    assert!(
        matches!(&r, Err(SplineError::Invalid(m)) if m.contains("join")),
        "{r:?}"
    );
    // Just under and just over the floor, non-dyadic: a ring of two charts of three squares, A's
    // rows saved as below, B's saved as carried from them onto its origin 1000. Carried from A,
    // row 2 is 1000 + (0.3 − (−0.35)) with the bound `γ₂(1000 + 0.3 + 0.35)(1 + γ₄)²`, about 1.95
    // ulps of 1000 (ulp 2⁻⁴³); the other way the check's bound is `γ₂(0.35 + 2·1000)…`, about 3.9
    // ulps, against a gap of at most 1.5. So B's row 2 one ulp above the carried value is
    // accepted and eight ulps above it is refused, naming the join.
    let a_rows = [-0.35, 0.0, 0.3, 0.7, 1.15];
    let carried: Vec<f64> = a_rows.iter().map(|&a| 1000.0 + (a - a_rows[0])).collect();
    let pair = |b_rows: &[f64]| {
        let charts = [
            tensor_chart(&lines(0, 3), &a_rows),
            tensor_chart(&lines(0, 3), b_rows),
        ];
        let joins = [
            Join {
                a: (0, Side::S1),
                b: (1, Side::S0),
            },
            Join {
                a: (1, Side::S1),
                b: (0, Side::S0),
            },
        ];
        TSpline::from_charts(
            [3, 3],
            &charts,
            &joins,
            vec![HPoint::weighted(Vec3::ZERO, 1.0); 30],
        )
    };
    let ulps = |x: f64, n: usize| (0..n).fold(x, |y, _| cad_geom::interval::next_up(y));
    assert!(pair(&carried).is_ok());
    let mut under = carried.clone();
    under[2] = ulps(under[2], 1);
    let r = pair(&under);
    assert!(r.is_ok(), "one ulp off: {r:?}");
    let mut over = carried;
    over[2] = ulps(over[2], 8);
    let r = pair(&over);
    assert!(
        matches!(&r, Err(SplineError::Invalid(m)) if m.contains("join")),
        "eight ulps off: {r:?}"
    );
}

/// The edit of a ring whose knots are carried round it non-dyadically, through origins of
/// different sizes (A's rows 0, 0.1, 0.2, 0.3; B's and C's origins 1000, D's 0; the rest carried):
/// D's rows come back a few ulps off A's, within their bounds, so a split in A beside the join to
/// D carries its row into D, finds every other row there already, and the result is the atlas its
/// saved form builds.
#[test]
fn a_ring_edit_with_carried_knots_round_trips() {
    let rows = |origin: f64| -> Vec<Option<f64>> { vec![Some(origin), None, None, None] };
    let chart = |t: Vec<Option<f64>>| {
        let mut d = tensor_chart(&lines(0, 2), &[0.0, 0.1, 0.2, 0.3]);
        d.t = t;
        d
    };
    let mut a = tensor_chart(&lines(0, 2), &[0.0, 0.1, 0.2, 0.3]);
    a.t = [0.0, 0.1, 0.2, 0.3].map(Some).to_vec();
    let defs = [
        a,
        chart(rows(1000.0)),
        chart(rows(1000.0)),
        chart(rows(0.0)),
    ];
    let joins: Vec<Join> = (0..4)
        .map(|k| Join {
            a: (k, Side::S1),
            b: ((k + 1) % 4, Side::S0),
        })
        .collect();
    let ts = TSpline::from_charts(
        [3, 3],
        &defs,
        &joins,
        vec![HPoint::weighted(Vec3::ZERO, 1.0); 32],
    )
    .unwrap();
    let edited = ts.split_squares_in(&[(0, [0.5, 0.15])]).unwrap();
    assert_eq!(
        edited.chart_mesh(3).unwrap().t_knots().len(),
        5,
        "D gains the carried row and no other"
    );
    let again = TSpline::from_charts(
        [3, 3],
        &edited.chart_defs(),
        edited.joins(),
        edited.homogeneous().to_vec(),
    );
    assert_eq!(again.unwrap(), edited);
}

/// A join turned by half a turn: the uncut cage cut along s = 3, its right half saved turned (its
/// s minus the uncut s, its t minus the uncut t), so the two joined sides are both S1 and run
/// opposite ways. The left chart's extended chart is the uncut grid line for line (bit for bit);
/// the turned chart reads the uncut surface to the two paths' rounding.
#[test]
fn a_half_turned_join_is_the_uncut_surface() {
    let (one, pts) = uncut(16);
    let a = tensor_chart(&lines(-1, 3), &lines(-1, 7));
    let b = tensor_chart(&lines(-7, -3), &lines(-7, 1));
    let points = [
        chart_points_of(&a, |s, t| uncut_point(&pts, s, t)),
        chart_points_of(&b, |sb, tb| uncut_point(&pts, -sb, -tb)),
    ];
    let join = Join {
        a: (0, Side::S1),
        b: (1, Side::S1),
    };
    let two = TSpline::from_chart_points([3, 3], &[a, b], &[join], &points).unwrap();
    assert_eq!(two.points().len(), 81);
    let bound = two_paths(&one, 0);
    for (s, t) in grid_params([[0.0, 6.0], [0.0, 6.0]], 24) {
        let want = one.eval(s, t).unwrap();
        if s < 3.0 {
            assert_eq!(two.eval_in(0, s, t).unwrap(), want, "({s}, {t})");
        } else {
            let off = two.eval_in(1, -s, -t).unwrap().dist(want);
            assert!(off <= bound, "({s}, {t}) is {off} off (floor {bound})");
        }
    }
}

/// Finding 3 of the M1a review: the suitability test and the closure read the same T-junctions.
/// Three charts in a row, the middle one a square wide; a split in the right chart leaves T-junctions
/// two charts from the left one. The atlas is not suitable exactly when the closure adds lines, and
/// what it closes is suitable.
#[test]
fn suitability_and_the_closure_agree_on_an_atlas() {
    let (_, pts) = uncut(17);
    let a = tensor_chart(&lines(-1, 2), &lines(-1, 7));
    let b = tensor_chart(&lines(2, 3), &lines(-1, 7));
    let c = tensor_chart(&lines(3, 7), &lines(-1, 7));
    let points = [&a, &b, &c].map(|d| chart_points_of(d, |s, t| uncut_point(&pts, s, t)));
    let joins = [
        Join {
            a: (0, Side::S1),
            b: (1, Side::S0),
        },
        Join {
            a: (1, Side::S1),
            b: (2, Side::S0),
        },
    ];
    let three = TSpline::from_chart_points([3, 3], &[a, b, c], &joins, &points).unwrap();
    assert!(three.is_analysis_suitable());
    assert_eq!(three.closed_to_suitable().unwrap().1, Vec::new());
    for square in [[4.5, 3.5], [3.5, 3.5]] {
        let split = three.split_squares_in(&[(2, square)]).unwrap();
        let (closed, added) = split.closed_to_suitable().unwrap();
        assert_eq!(split.is_analysis_suitable(), added.is_empty(), "{square:?}");
        assert!(closed.is_analysis_suitable(), "{square:?}");
    }
}

/// One split square's extensions meet at its middle, so a split cage is not analysis-
/// suitable (by the code's count); closing it adds lines, its points placed
/// by the split rule, and keeps every point it had. A suitable cage is closed already, and the
/// attach rule leaves it as the rule alone would. On seeded sequences of plain splits the attach
/// rule (which closes first) never says `Unsupported` (a regression check, not the proof: refining
/// a suitable T-spline to a suitable T-mesh gives nested spaces, Scott et al. 2012). An atlas
/// closes the same way, read on its extended charts, its closure lines carried across its joins.
#[test]
fn a_split_cage_is_closed_to_suitability_before_it_attaches() {
    let split = cage([4, 4]).split_squares(&[[1.5, 1.5]]).unwrap();
    assert!(!split.is_analysis_suitable());
    let (closed, added) = split.closed_to_suitable().unwrap();
    assert!(closed.is_analysis_suitable() && !added.is_empty());
    let after = closed.points();
    assert!(split.points().iter().all(|p| after.contains(p)));
    assert!(added
        .iter()
        .all(|l| l.chart == 0 && l.range[0] < l.range[1]));
    let flat = cage([4, 4]);
    assert_eq!(
        flat.closed_to_suitable().unwrap(),
        (flat.clone(), Vec::new())
    );
    let (ruled, none) = flat.attach_rule_closed(&[(Side::T0, 2)]).unwrap();
    assert!(none.is_empty());
    assert_eq!(ruled, flat.attach_rule(&[(Side::T0, 2)]).unwrap());
    let mut rng = Lcg(77);
    for round in 0..8 {
        let mut ts = cage([4, 3]);
        for _ in 0..=(rng.unit() * 3.0) as usize {
            let squares = ts.cage_squares().unwrap();
            let k = ((rng.unit() * squares.len() as f64) as usize).min(squares.len() - 1);
            ts = ts.split_squares(&[squares[k].at]).unwrap();
        }
        let r = ts.attach_rule(&[(Side::T0, 2), (Side::S0, 1)]);
        assert!(
            r.as_ref().is_ok_and(TSpline::is_analysis_suitable),
            "round {round}: {r:?}"
        );
    }
    let (_, pts) = uncut(15);
    let atlas = cut_in_two(&pts)
        .split_squares_in(&[(0, [1.5, 1.5])])
        .unwrap();
    assert!(!atlas.is_analysis_suitable());
    let (closed, added) = atlas.closed_to_suitable().unwrap();
    assert!(closed.is_analysis_suitable() && !added.is_empty());
    assert_eq!(closed.chart_count(), 2);
}

/// S25: hostile atlases are refused with their cause, never a panic: chart indices out of range, a
/// side joined twice, joined sides with different numbers of lines across, an open fan of three
/// charts round an inner corner (not yet built), a star point (not yet built), charts not joined to
/// each other, a closed sheet, a value that is not a number, a value missing, too many charts, the
/// wrong number of points, a point a join shares given two places, and a derived knot out of
/// order.
#[test]
fn hostile_atlases_are_refused() {
    let a = tensor_chart(&lines(-1, 3), &lines(-1, 3));
    let b = tensor_chart(&lines(3, 7), &lines(-1, 3));
    let join = |x: usize, sx: Side, y: usize, sy: Side| Join {
        a: (x, sx),
        b: (y, sy),
    };
    let zeros = |n: usize| vec![HPoint::weighted(Vec3::ZERO, 1.0); n];
    let refused = |charts: &[ChartDef], joins: &[Join], n: usize, what: &str| {
        let r = TSpline::from_charts([3, 3], charts, joins, zeros(n));
        assert!(r.is_err(), "{what}: {r:?}");
        r.err().map(|e| e.to_string()).unwrap_or_default()
    };
    let ab = [a.clone(), b.clone()];
    assert!(
        TSpline::from_charts([3, 3], &ab, &[join(0, Side::S1, 1, Side::S0)], zeros(45)).is_ok()
    );
    refused(
        &ab,
        &[join(0, Side::S1, 5, Side::S0)],
        45,
        "a chart out of range",
    );
    refused(
        &ab,
        &[
            join(0, Side::S1, 1, Side::S0),
            join(0, Side::S1, 1, Side::T0),
        ],
        45,
        "a side joined twice",
    );
    let short = tensor_chart(&lines(3, 7), &lines(-1, 2));
    refused(
        &[a.clone(), short],
        &[join(0, Side::S1, 1, Side::S0)],
        45,
        "unequal sides",
    );
    let c = tensor_chart(&lines(-1, 3), &lines(3, 7));
    let m = refused(
        &[a.clone(), b.clone(), c.clone()],
        &[
            join(0, Side::S1, 1, Side::S0),
            join(0, Side::T1, 2, Side::T0),
        ],
        65,
        "an open fan of three",
    );
    assert!(
        m.contains("not yet built") && m.contains("the point"),
        "S26: a slit names its point: {m}"
    );
    // Three charts closed round a point: a and b and c, c's S1 glued to b's T1 turned. A star
    // point of valence 3, 3 squares from every sheet side on unit squares: it builds. Its points:
    // 3 · 25, less 5 per join for the 15 pairs of points the three joins glue, but for one: the
    // star point lies on all three joins, so its third pair is one point already. 75 − 14 = 61.
    let three = [a.clone(), b.clone(), c.clone()];
    let star_joins = [
        join(0, Side::S1, 1, Side::S0),
        join(0, Side::T1, 2, Side::T0),
        join(2, Side::S1, 1, Side::T1),
    ];
    assert_eq!(
        TSpline::point_count([3, 3], &three, &star_joins).unwrap(),
        61
    );
    let star = TSpline::from_charts([3, 3], &three, &star_joins, zeros(61));
    let star = star.unwrap_or_else(|e| panic!("a star point: {e}"));
    assert_eq!(star.star_points().len(), 1);
    assert_eq!(star.star_points()[0].valence, 3);
    let m = refused(&three, &star_joins, 60, "a star point's cage a point short");
    assert!(m.contains("control points"), "{m}");
    refused(&ab, &[], 50, "two charts not joined");
    let ring_all = tensor_chart(&lines(0, 5), &lines(0, 5));
    refused(
        &[ring_all],
        &[
            join(0, Side::S1, 0, Side::S0),
            join(0, Side::T1, 0, Side::T0),
        ],
        25,
        "a closed sheet",
    );
    let mut nan = a.clone();
    nan.s[2] = Some(f64::NAN);
    refused(&[nan], &[], 25, "a value that is not a number");
    let mut gap = b.clone();
    gap.s[2] = None;
    refused(
        &[a.clone(), gap],
        &[join(0, Side::S1, 1, Side::S0)],
        45,
        "a value missing",
    );
    let many: Vec<ChartDef> = (0..=MAX_CHARTS).map(|_| a.clone()).collect();
    refused(&many, &[], 25, "too many charts");
    refused(&ab, &[join(0, Side::S1, 1, Side::S0)], 44, "a point short");
    // B with a row at t = 1.5 that stops short of the join (so it is B's own, saved), given 0.5:
    // below the row before it, which is carried from A as 1.
    let mut segments: Vec<Segment> = (0..5).map(|i| col(i, 0, 5)).collect();
    segments.extend([0, 1, 2, 4, 5].map(|j| row(j, 0, 4)));
    segments.push(row(3, 2, 4));
    let out_of_order = ChartDef {
        s: lines(3, 7).into_iter().map(Some).collect(),
        t: vec![Some(-1.0), None, None, Some(0.5), None, None],
        segments,
    };
    let m = refused(
        &[a.clone(), out_of_order],
        &[join(0, Side::S1, 1, Side::S0)],
        48,
        "a derived knot out of order",
    );
    assert!(m.contains("out of order"), "{m}");
    let points = [zeros(25), zeros(25)];
    let mut twice = points.clone();
    twice[1][0] = HPoint::weighted(Vec3::new(1.0, 0.0, 0.0), 1.0);
    assert!(
        TSpline::from_chart_points([3, 3], &ab, &[join(0, Side::S1, 1, Side::S0)], &points).is_ok()
    );
    let r = TSpline::from_chart_points([3, 3], &ab, &[join(0, Side::S1, 1, Side::S0)], &twice);
    assert!(r.is_err(), "a shared point given two places");
    // Seeded junk joins never panic.
    let mut rng = Lcg(99);
    let sides = Side::ALL;
    for _ in 0..200 {
        let mut pick = || (rng.unit() * 3.0) as usize;
        let joins: Vec<Join> = (0..3)
            .map(|_| {
                let (x, y, sx, sy) = (pick(), pick(), pick(), pick());
                join(x, sides[sx % 4], y, sides[sy % 4])
            })
            .collect();
        let _ = TSpline::from_charts(
            [3, 3],
            &[a.clone(), b.clone(), c.clone()],
            &joins,
            zeros(65),
        );
    }
}

// Star points in an atlas.

/// The n-gon start's polygon vertex `k`, as `polygon_cage` places it.
fn polygon_vertex(n: usize, size: [f64; 2], k: usize) -> Vec3 {
    let a = std::f64::consts::TAU * (k % n) as f64 / n as f64;
    let (c, s) = (cad_geom::det::cos(a), cad_geom::det::sin(a));
    Vec3::new(size[0] / 2.0 * -s + 0.0, size[1] / 2.0 * c, 0.0)
}

/// `ts` rebuilt with every cage point moved by a seeded unsymmetric jitter of up to `by` along x
/// and y and `2 by` along z, weights 1.
fn jittered(ts: &TSpline, seed: u64, by: f64) -> TSpline {
    let mut rng = Lcg(seed);
    let ctrl: Vec<HPoint> = ts
        .points()
        .iter()
        .map(|p| {
            let d = Vec3::new(rng.unit() - 0.5, rng.unit() - 0.5, 2.0 * (rng.unit() - 0.5)) * by;
            HPoint::weighted(*p + d, 1.0)
        })
        .collect();
    TSpline::from_charts(ts.degree(), &ts.chart_defs(), ts.joins(), ctrl).unwrap()
}

/// The largest coordinate of a difference.
fn max_coord(v: Vec3) -> f64 {
    v.x.abs().max(v.y.abs()).max(v.z.abs())
}

/// A star face's numerator (its point, weights 1) and its first two derivatives across its side
/// `u = 9` at `(9, v)`, per unit of a chart whose square is `d` wide (`(9/d)^r`), with each one's
/// floor: per coefficient its counted rounding bound ([`star::StarFace::bound`]) plus the
/// evaluation's own rounding (de Boor's non-negative recurrence within `γ_{3p}` of its terms'
/// magnitudes, a product and a sum of 64 terms: within `γ_83 |c|` per coefficient), through the
/// magnitudes of the basis values, doubled to cover the bound's own sum.
fn star_side_jet(face: &star::StarFace, v: f64, d: f64) -> ([Vec3; 3], [f64; 3]) {
    let scale = [1.0, 9.0 / d, 81.0 / (d * d)];
    let side_v = if v >= 9.0 { Limit::Left } else { Limit::Right };
    let mut jet = [Vec3::ZERO; 3];
    let mut floor = [0.0; 3];
    for (a, (row, knots_u)) in face.net.iter().zip(star::STAR_KNOTS.windows(5)).enumerate() {
        let bu = local_basis(knots_u, 9.0, Limit::Left, 2);
        for (b, (c, knots_v)) in row.iter().zip(star::STAR_KNOTS.windows(5)).enumerate() {
            let bv = local_basis(knots_v, v, side_v, 0)[0];
            let bound = face.bound(a, b).unwrap();
            let size = bound.x.max(bound.y).max(bound.z)
                + cad_geom::interval::gamma(83) * (c.x.abs() + c.y.abs() + c.z.abs());
            for (((j, fl), n), sc) in jet.iter_mut().zip(floor.iter_mut()).zip(&bu).zip(scale) {
                let f = n * bv * sc;
                *j += c.xyz() * f;
                *fl += 2.0 * f.abs() * size;
            }
        }
    }
    (jet, floor)
}

/// The cage points of the star squares' corners, but the star points themselves.
fn ring_points(ts: &TSpline) -> Vec<usize> {
    let data = &ts.atlas.as_ref().unwrap().star;
    let stars: Vec<usize> = data.stars.iter().map(|s| s.point).collect();
    let mut out: Vec<usize> = data
        .squares
        .iter()
        .flat_map(|q| q.corners)
        .filter(|p| !stars.contains(p))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The n-gon starts (valences 3, 5 and 6) are flat: every coefficient of every face,
/// star faces and core rectangles alike, has `z` exactly 0, since each is an affine combination of
/// points with `z = 0.0` and a sum of `±0` terms from `0` is `0`. Each kite's far cage corner is the
/// polygon's vertex bit for bit (the kite map at `(1, 1)`). The sheet's edge along each sheet side
/// lies on the polygon's side: each column's three rows across it are points of one kite map affine
/// along it (linear precision puts their combination on the side), so the edge point is an affine
/// combination of collinear points; the computed point is off the computed line by at most the two
/// evaluation paths' rounding ([`two_paths`], which also covers the points' own placing, `γ_6` of
/// their sizes). G1 across every spoke at its floor (`star.rs`'s derived residual floor). With two
/// spans per sector the star point stands exactly 2 squares from the sheet's side, its frame line at
/// the spacing: it builds.
#[test]
fn polygon_starts_are_flat_polygons_with_one_star_point() {
    let size = [40.0, 30.0];
    for n in [3usize, 5, 6] {
        let ts = TSpline::polygon_cage(n, size, 3, 3).unwrap();
        let stars = ts.star_points();
        assert_eq!(stars.len(), 1);
        assert_eq!((stars[0].valence, stars[0].spacing), (n, 1.0));
        assert!(stars[0].tangent_plane && ts.star_notes().is_empty());
        assert_eq!(ts.points()[stars[0].point], Vec3::ZERO);
        assert_edges_pair(&ts);
        let faces = ts.sheet_faces().unwrap();
        assert_eq!(
            faces.len(),
            3 * n,
            "two core rectangles and a star face per kite"
        );
        for f in &faces {
            let [nu, nv] = f.surface.count();
            for i in 0..nu {
                for j in 0..nv {
                    assert_eq!(
                        f.surface.point(i, j).z,
                        0.0,
                        "n = {n}: a coefficient off the plane"
                    );
                }
            }
        }
        let floor = two_paths(&ts, 0);
        for k in 0..n {
            let mesh = ts.chart_mesh(k).unwrap();
            let ids = ts.chart_points(k).unwrap();
            let corner = mesh
                .vertices()
                .iter()
                .position(|&(i, j)| mesh.s_knots()[i] == 3.0 && mesh.t_knots()[j] == 3.0)
                .unwrap();
            let apex = polygon_vertex(n, size, k + 1);
            assert_eq!(ts.points()[ids[corner]], apex, "kite {k}'s corner");
            let middle = (polygon_vertex(n, size, k) + apex) * 0.5;
            let along = apex - middle;
            for x in 0..=12 {
                let p = ts.eval_in(k, 3.0, 3.0 * x as f64 / 12.0).unwrap();
                let q = p - middle;
                let c = Vec3::new(
                    q.y * along.z - q.z * along.y,
                    q.z * along.x - q.x * along.z,
                    q.x * along.y - q.y * along.x,
                );
                let norm = |v: Vec3| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
                let off = norm(c) / norm(along);
                assert!(
                    off <= floor,
                    "n = {n}, kite {k}: the edge is {off} off its side"
                );
            }
        }
        let res = star::g1_residual(ts.star_surface().unwrap()).unwrap();
        assert_eq!(res.len(), n);
        assert!(res.iter().all(|r| r.shared && r.within_floor()), "n = {n}");
    }
    let two = TSpline::polygon_cage(5, size, 2, 3).unwrap();
    assert_eq!(two.star_points()[0].valence, 5);
    let r = TSpline::polygon_cage(5, size, 1, 3);
    assert!(
        matches!(&r, Err(SplineError::Invalid(m)) if m.contains("(Z)")),
        "{r:?}"
    );
    assert!(TSpline::polygon_cage(2, size, 3, 3).is_err());
    assert!(TSpline::polygon_cage(MAX_VALENCE + 1, size, 3, 3).is_err());
    assert!(matches!(
        TSpline::polygon_cage(8, size, 50, 3),
        Err(SplineError::TooLarge(_))
    ));
}

/// S4: pentagon and hexagon starts moved by seeded unsymmetric jitter. G1 across every spoke at
/// its floor. `eval_in` on a star square is its face: the sheet's star face evaluated by the NURBS
/// code agrees with it to the two paths' rounding (both sum the same 64 coefficients with
/// non-negative bases: `8 γ_83 Σ|c|`). C2 across each star square's two far sides (3a edges, both
/// ends of valence 4; FP Lemma 1 with rule (Z)): the star face's value and first two derivatives
/// across, against the core's read on the chart's extended chart, within the star face's floor
/// ([`star_side_jet`]) plus the core's ([`two_paths`]).
#[test]
fn star_cages_join_smoothly_and_evaluate_on_their_faces() {
    for (n, seed) in [(5usize, 41u64), (6, 42)] {
        let ts = jittered(
            &TSpline::polygon_cage(n, [40.0, 30.0], 3, 3).unwrap(),
            seed,
            1.0,
        );
        let surface = ts.star_surface().unwrap();
        let res = star::g1_residual(surface).unwrap();
        assert_eq!(res.len(), n);
        for r in &res {
            assert!(
                r.shared && r.within_floor(),
                "n = {n}, edge {}: {:?} over {:?}",
                r.edge,
                r.residual,
                r.floor
            );
        }
        let data = &ts.atlas.as_ref().unwrap().star;
        let faces = ts.sheet_faces().unwrap();
        let first = faces.len() - data.squares.len();
        for (k, q) in data.squares.iter().enumerate() {
            let [[s0, s1], [t0, t1]] = q.rect;
            let net: f64 = surface.faces[k]
                .net
                .iter()
                .flatten()
                .map(|c| c.x.abs() + c.y.abs() + c.z.abs())
                .sum();
            let floor = 8.0 * cad_geom::interval::gamma(83) * net;
            for (a, b) in [(0.25, 0.25), (0.5, 0.75), (0.9, 0.1)] {
                let (s, t) = (s0 + a * (s1 - s0), t0 + b * (t1 - t0));
                let here = ts.eval_in(q.chart, s, t).unwrap();
                let there = faces[first + k].surface.eval(9.0 * a, 9.0 * b).unwrap();
                assert!(max_coord(here - there) <= floor, "square {k} at ({a}, {b})");
            }
            // C2 across its side u = 9 (s = s1) into the chart's core.
            let d = s1 - s0;
            for v in [0.2, 0.5, 0.8] {
                let t = t0 + v * (t1 - t0);
                let (star_jet, star_floor) = star_side_jet(&surface.faces[k], 9.0 * v, d);
                let core = numerator_jet(&ts, q.chart, s1, t, Dir::S, [Limit::Right, Limit::Right]);
                let orders = star_jet.iter().zip(&core).zip(&star_floor);
                for (r, ((&a, &b), &f)) in (0i32..).zip(orders) {
                    let jump = max_coord(a - b);
                    let floor = f + two_paths(&ts, r);
                    assert!(
                        jump <= floor,
                        "n = {n}, square {k}, v = {v}: order {r} jumps {jump} over {floor}"
                    );
                }
            }
        }
    }
}

/// The cage points of a saved design's hexagonal cap (its upper T-spline sheet, weights 1): six
/// charts of 4 × 4 points round one valence-6 star point at the origin, three of its sides fitted
/// at G2 to the ends of three pipes, in the order the points first appear (chart 0 row by row, then
/// each next chart's points not yet seen).
const PIPE_CAP: [[f64; 3]; 73] = [
    [0.0, 0.0, 12.249183490107978],
    [-4.330127018922193, 7.5, 10.689460135681852],
    [-7.327002130024695, 11.99712587520781, 0.0],
    [-9.324918870759696, 14.995209792013018, -7.126306757121235],
    [-9.993961480112231, 0.007265242329426686, 11.016867061242657],
    [-12.1205856693359, 7.771714290384611, 7.983567830751794],
    [-14.324065215417301, 11.332284467325008, -0.5247315130570108],
    [-12.837999883172351, 8.376860049318578, -4.098005023368172],
    [
        -20.001738308094946,
        -6.0580880589800046e-15,
        11.006528116297273,
    ],
    [-19.99942056396833, 7.774136037827755, 7.987014145733589],
    [-20.00057943603168, 11.329862719881865, -0.528177828038806],
    [-19.999034273280504, 8.38089629505715, -4.092261165065181],
    [
        -26.666636294370246,
        -0.0048434948862945545,
        10.999466578346146,
    ],
    [-25.25429490451656, 7.775750536123184, 7.989367991717299],
    [-23.782604505647978, 11.328248221586435, -0.5305316740225151],
    [-24.776920106896966, 8.383587125549532, -4.088338088425666],
    [-4.3301270189221945, -7.499999999999999, 10.689460135681852],
    [-11.992493407906563, -7.800775259702319, 7.948963924277577],
    [-19.993626203651836, -7.774136037827735, 7.986873389077317],
    [-25.35320991954146, -7.7563765565780125, 8.012765694898112],
    [-6.560607535503172, -11.336029175484883, 0.0],
    [-13.822071165366822, -11.230571074713, -0.3863158871601186],
    [-20.02375687729774, -11.329862719881904, -0.5276148014136971],
    [-24.06318650939377, -11.396057149994506, -0.6241224867457577],
    [-8.047594546557155, -13.893381959141468, -7.126306757121235],
    [-13.202724113934408, -9.466646398733305, -5.643646179216954],
    [-19.740219512475324, -8.380896295057076, -4.0985482957123756],
    [
        -25.137671728268682,
        -7.6570628926062545,
        -3.0432406796829334,
    ],
    [4.956382619295865, -8.631707656069642, 11.025309701527954],
    [-0.7318052246665973, -14.265081199389249, 7.980753617323362],
    [-2.897149724082539, -17.657381966418047, -0.5219172996285781],
    [-0.923627460244853, -15.135911158538667, -4.102695379082227],
    [10.001390613792656, -17.32328930327408, 11.00662661247368],
    [3.2669371608341886, -21.206649018740848, 7.986981313674787],
    [0.18851460112288754, -22.98636651149152, -0.5281449959800035],
    [2.7411583387795737, -21.50941109678098, -4.092315885163185],
    [13.359166821619889, -23.106552157735777, 10.993608327077665],
    [5.934619569558255, -25.83806920175567, 7.991320742140126],
    [2.243769999536295, -26.53531457142675, -0.5324844244453425],
    [5.187439124335097, -25.764591561354337, -4.085083504387621],
    [
        8.660254037844386,
        -1.7763568394002505e-15,
        10.689460135681852,
    ],
    [12.950737246328812, -6.710725325568437, 7.9180075765648175],
    [16.727500383995146, -13.42324222229543, 7.9865122364304915],
    [19.26573814473168, -17.93904482469805, 8.034245949549215],
    [14.677243542435555, -0.7556947796417566, 0.0],
    [16.831630384867, -7.135862442917191, -0.27093313659437873],
    [19.83095399197435, -11.693586826080427, -0.5262686870027996],
    [21.754482842713966, -14.580029306858679, -0.7041852540816782],
    [18.688569878829664, -1.2594912994029266, -7.126306757121235],
    [17.45499060662081, -6.4470790746705875, -6.905351866297621],
    [17.05024959232171, -12.714420916799307, -4.113268002075441],
    [17.611700272177682, -18.555204856995875, -2.16775757344867],
    [5.034868277591086, 8.688579320694933, 11.024712099496982],
    [12.692766452047062, 6.44693375639898, 7.980952818000353],
    [16.706621908726873, 6.266303080491258, -0.5221165003055691],
    [13.527692200764337, 6.686673358268279, -4.1023633779539095],
    [10.000000000000004, 17.323706609693495, 11.006617692198086],
    [16.73259930123493, 13.43237387877332, 7.986984287099985],
    [19.81194893680799, 11.656642893749385, -0.5281479694052013],
    [17.258069098002302, 13.12828296482428, -4.092310929454522],
    [13.310087814939282, 23.067663999673613, 10.994027542408027],
    [19.425821200693512, 18.09359867236252, 7.991181003696671],
    [21.88216695552873, 15.245938057248496, -0.5323446860018869],
    [19.74498702949428, 17.42979722253879, -4.085316401793379],
    [-0.7877770635657075, 14.30138611005754, 7.920198784011709],
    [3.2674006987650905, 21.195848136585305, 7.986544944107667],
    [5.970852540318957, 25.839067986339867, 8.03270882667121],
    [
        -2.7131611260967365,
        17.522125131611933,
        -0.27910036435097485,
    ],
    [0.18805106319201095, 23.029152733694335, -0.5263905974359093],
    [2.1221925227178424, 26.525651276157344, -0.6984559779000247],
    [-2.530263232947839, 17.171684193062735, -6.816043562780358],
    [2.741930901997742, 21.032953085843804, -4.111934916445095],
    [6.256726991961464, 25.51914489719229, -2.230406975597652],
];

/// The pipe cap as saved: chart `k`'s side `S0` joined to chart `k + 1`'s `T0` round the star
/// point, every chart's lines read from chart 0 through the joins.
fn pipe_cap() -> TSpline {
    let segments: Vec<Segment> = (0..4)
        .map(|i| col(i, 0, 3))
        .chain((0..4).map(|j| row(j, 0, 3)))
        .collect();
    let carried = |t_saved: bool| ChartDef {
        s: vec![Some(0.0), None, None, None],
        t: if t_saved {
            lines(0, 3).into_iter().map(Some).collect()
        } else {
            vec![Some(0.0), None, None, None]
        },
        segments: segments.clone(),
    };
    let mut charts = vec![tensor_chart(&lines(0, 3), &lines(0, 3))];
    charts.extend((1..5).map(|_| carried(true)));
    charts.push(carried(false));
    let joins: Vec<Join> = (0..6)
        .map(|k| Join {
            a: (k, Side::S0),
            b: ((k + 1) % 6, Side::T0),
        })
        .collect();
    let ctrl = PIPE_CAP
        .iter()
        .map(|&[x, y, z]| HPoint::weighted(Vec3::new(x, y, z), 1.0))
        .collect();
    TSpline::from_charts([3, 3], &charts, &joins, ctrl).unwrap()
}

/// A weights-1 star face's largest principal curvature `|κ|` at `(u, v)` and its point, from its
/// net's first and second derivatives; `None` where the face is singular.
fn star_face_curvature(face: &star::StarFace, u: f64, v: f64) -> Option<(f64, [f64; 2], Vec3)> {
    let (fu, nu) = crate::basis::basis_derivatives(&star::STAR_KNOTS, 3, 8, u, 2)?;
    let (fv, nv) = crate::basis::basis_derivatives(&star::STAR_KNOTS, 3, 8, v, 2)?;
    // d[i][j]: the derivative i times along u and j times along v.
    let mut d = [[[0.0f64; 3]; 3]; 3];
    for (a, na) in nu.iter().enumerate() {
        for (b, nb) in nv.iter().enumerate() {
            let c = face.net[fu + a][fv + b].xyz();
            for (i, row) in d.iter_mut().enumerate() {
                for (j, x) in row.iter_mut().enumerate() {
                    if i + j <= 2 {
                        let f = na[i] * nb[j];
                        x[0] += c.x * f;
                        x[1] += c.y * f;
                        x[2] += c.z * f;
                    }
                }
            }
        }
    }
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (su, sv) = (d[1][0], d[0][1]);
    let n = [
        su[1] * sv[2] - su[2] * sv[1],
        su[2] * sv[0] - su[0] * sv[2],
        su[0] * sv[1] - su[1] * sv[0],
    ];
    let len = dot(n, n).sqrt();
    if len.is_nan() || len <= 0.0 {
        return None;
    }
    let n = n.map(|x| x / len);
    let (e, f, g) = (dot(su, su), dot(su, sv), dot(sv, sv));
    let (l, m, nn) = (dot(d[2][0], n), dot(d[1][1], n), dot(d[0][2], n));
    let area = e * g - f * f;
    let h = (e * nn - 2.0 * f * m + g * l) / (2.0 * area);
    let k = (l * nn - m * m) / area;
    let split = (h * h - k).max(0.0).sqrt();
    let p = d[0][0];
    Some((
        h.abs() + split,
        [h + split, h - split],
        Vec3::new(p[0], p[1], p[2]),
    ))
}

/// A saved design's hexagonal pipe cap (one valence-6 star point, three sides fitted to pipes at
/// G2) could be thickened by 0.5 mm but not by 1 mm, refused at a curvature radius of 0.65 mm
/// inside a star face, about 5.5 mm from the star point, on a sheet whose cage turns gently. The
/// star faces must curve like their cage: no principal curvature above 3 times the largest
/// discrete (three-point circle) curvature of the charts' cage lines. That is a sanity bound, not a
/// certified one: a cubic's curvature follows its control polygon's on the polygon's scale, and
/// FP's spokes overshoot it somewhat (their curvature is not continuous across the spoke). The Step
/// 5 index slip (`star.rs` module notes) gave a ripple round `(3, 3)` of every star
/// face of nearly 8 times the cage's largest curvature here.
#[test]
fn pipe_cap_star_faces_curve_like_their_cage() {
    let ts = pipe_cap();
    let stars = ts.star_points();
    assert_eq!(stars.len(), 1);
    assert_eq!(stars[0].valence, 6);
    let pts = ts.points();
    let mut cage: (f64, String) = (0.0, String::new());
    for k in 0..6 {
        let ids = ts.chart_points(k).unwrap();
        assert_eq!(ids.len(), 16, "chart {k} is 4 × 4 points");
        let at = |s: usize, t: usize| pts[ids[t * 4 + s]];
        for line in 0..4 {
            for first in 0..2 {
                for (what, [a, b, c]) in [
                    ("row", [0, 1, 2].map(|x| at(first + x, line))),
                    ("column", [0, 1, 2].map(|x| at(line, first + x))),
                ] {
                    let (ab, bc, ca) = (b - a, c - b, a - c);
                    let len = |v: Vec3| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
                    let cross = Vec3::new(
                        ab.y * ca.z - ab.z * ca.y,
                        ab.z * ca.x - ab.x * ca.z,
                        ab.x * ca.y - ab.y * ca.x,
                    );
                    let kappa = 2.0 * len(cross) / (len(ab) * len(bc) * len(ca));
                    if kappa > cage.0 {
                        cage = (kappa, format!("chart {k}, {what} {line} from {first}"));
                    }
                }
            }
        }
    }
    let surface = ts.star_surface().unwrap();
    assert_eq!(surface.faces.len(), 6);
    let mut per_face = Vec::new();
    let mut worst: (f64, String) = (0.0, String::new());
    for (fi, face) in surface.faces.iter().enumerate() {
        let mut most = 0.0f64;
        for su in 0..=36 {
            for sv in 0..=36 {
                let (u, v) = (0.25 * su as f64, 0.25 * sv as f64);
                let Some((kappa, [k1, k2], p)) = star_face_curvature(face, u, v) else {
                    continue;
                };
                most = most.max(kappa);
                if kappa > worst.0 {
                    worst = (
                        kappa,
                        format!(
                            "face {fi} at (u, v) = ({u}, {v}), point {p}, principal curvatures \
                             {k1:.4} and {k2:.4} (radius {:.3} mm)",
                            1.0 / kappa
                        ),
                    );
                }
            }
        }
        per_face.push(format!("{most:.4}"));
    }
    assert!(
        worst.0 <= 3.0 * cage.0,
        "a star face curves at {:.4}, more than 3 × the cage's largest curvature {:.4} ({}): {}; \
         largest per face: {}",
        worst.0,
        cage.0,
        cage.1,
        worst.1,
        per_face.join(", ")
    );
}

/// Star faces follow their sectors, the wrap from the last sector to the first included: on a
/// hexagon start lifted onto a 3-fold symmetric bump, sector `k + 2`'s star face is sector `k`'s
/// turned by 120°, coefficient by coefficient. The two sectors' cage points agree after the turn to
/// the rounding of the kite map, the turn and the lift, a few ulps of the cage's size `M`, and FP's
/// factors are below 10 in magnitude summed over a few dozen points; the allowance, `10⁻⁹ M`, is
/// far above that. A ring point read from the wrong sector, or a ring turned the wrong way, moves
/// coefficients by a good part of a span.
#[test]
fn star_faces_turn_with_their_sectors() {
    let lift = |x: f64, y: f64| 0.01 * (x * x + y * y) + 0.0005 * (x * x * x - 3.0 * x * y * y);
    let flat = TSpline::polygon_cage(6, [40.0, 40.0], 3, 3).unwrap();
    let ctrl: Vec<HPoint> = flat
        .points()
        .iter()
        .map(|p| HPoint::weighted(Vec3::new(p.x, p.y, lift(p.x, p.y)), 1.0))
        .collect();
    let size = ctrl
        .iter()
        .map(|h| h.x.abs().max(h.y.abs()).max(h.z.abs()))
        .fold(0.0, f64::max);
    let ts = TSpline::from_charts(flat.degree(), &flat.chart_defs(), flat.joins(), ctrl).unwrap();
    let surface = ts.star_surface().unwrap();
    let mut by_sector: Vec<Option<&star::StarFace>> = vec![None; 6];
    for face in &surface.faces {
        let c = face.corners[0];
        assert_eq!(
            surface.vertices[c.vertex].valence, 6,
            "square {}: the star point is not its corner 0",
            face.square
        );
        by_sector[c.sector] = Some(face);
    }
    let turn = std::f64::consts::TAU / 3.0;
    let (cos, sin) = (cad_geom::det::cos(turn), cad_geom::det::sin(turn));
    let tol = 1e-9 * size;
    for k in 0..6 {
        let (a, b) = (by_sector[k].unwrap(), by_sector[(k + 2) % 6].unwrap());
        let mut worst = (0.0f64, (0, 0));
        for i in 0..8 {
            for j in 0..8 {
                let (p, q) = (a.net[i][j].xyz(), b.net[i][j].xyz());
                let turned = Vec3::new(cos * p.x - sin * p.y, sin * p.x + cos * p.y, p.z);
                let off = max_coord(turned - q);
                if off > worst.0 {
                    worst = (off, (i, j));
                }
            }
        }
        assert!(
            worst.0 <= tol,
            "sector {}'s star face is not sector {k}'s turned by 120°: coefficient {:?} is {} off \
             (allowance {tol})",
            (k + 2) % 6,
            worst.1,
            worst.0
        );
    }
}

/// Moving the star point moves the surface there by `n/(n + 5)` of the move (FP (5):
/// its own factor in the Catmull–Clark limit point, the faces' corner coefficient `b00`, which is
/// the surface there: the clamped corner's only function), to the two corner coefficients' counted
/// bounds and the test's subtractions. A split outside the rings is a plain split; a split in them
/// splits the rings round the star point (its spacing halves, the result is analysis-suitable and
/// keeps (Z)), and merging them back gives the cage back bit for bit, on a cage whose weights are
/// not 1 (from 0.9 to 1.1: a split places its points' weights, a merge drops
/// them and keeps every other weighted point as it was).
#[test]
fn moving_a_star_point_and_splitting_round_it() {
    let n = 5;
    let base = jittered(
        &TSpline::polygon_cage(n, [40.0, 30.0], 4, 3).unwrap(),
        17,
        0.5,
    );
    let star = base.star_points()[0];
    let by = 2.0;
    let mut ctrl = base.homogeneous().to_vec();
    ctrl[star.point] = HPoint::weighted(base.points()[star.point] + Vec3::new(0.0, 0.0, by), 1.0);
    let moved = TSpline::from_charts([3, 3], &base.chart_defs(), base.joins(), ctrl).unwrap();
    let (a, b) = (
        base.eval_in(0, 0.0, 0.0).unwrap(),
        moved.eval_in(0, 0.0, 0.0).unwrap(),
    );
    let bound = |ts: &TSpline| ts.star_surface().unwrap().faces[0].bound(0, 0).unwrap();
    let (ea, eb) = (bound(&base), bound(&moved));
    let want = by * n as f64 / (n as f64 + 5.0);
    // Each coordinate is the coefficient's over its weight (within its bound of 1): within the
    // coordinate's bound and the coordinate times the weight's bound (doubled for `1/(1 − e)`).
    let g = cad_geom::interval::gamma(3);
    let floor = |x: f64, y: f64, ex: f64, ey: f64| {
        ex + ey + 2.0 * (x.abs() * ea.w + y.abs() * eb.w) + g * (x.abs() + y.abs() + want)
    };
    assert!(((b.z - a.z) - want).abs() <= floor(a.z, b.z, ea.z, eb.z));
    assert!((b.x - a.x).abs() <= floor(a.x, b.x, ea.x, eb.x));
    assert!((b.y - a.y).abs() <= floor(a.y, b.y, ea.y, eb.y));

    let squares = base.cage_squares().unwrap();
    let ring = |c: usize, at: [f64; 2]| {
        squares
            .iter()
            .find(|q| q.chart == c && q.at == at)
            .unwrap()
            .star
    };
    assert_eq!(
        ring(0, [2.5, 2.5]),
        Some(star.point),
        "a square of the rings"
    );
    assert_eq!(ring(0, [3.5, 0.5]), None, "a square outside them");
    let (plain, report) = base.split_squares_report(&[(0, [3.5, 3.5])]).unwrap();
    assert!(report.round_star.is_empty());
    assert_eq!(plain.star_points()[0].spacing, 1.0);

    let ctrl = base
        .points()
        .iter()
        .enumerate()
        .map(|(k, p)| HPoint::weighted(*p, 1.0 + 0.05 * ((k % 5) as f64 - 2.0)))
        .collect();
    let heavy = TSpline::from_charts([3, 3], &base.chart_defs(), base.joins(), ctrl).unwrap();
    let (split, report) = heavy.split_squares_report(&[(0, [0.5, 0.5])]).unwrap();
    let after = split.star_points()[0];
    assert_eq!(report.round_star, vec![after.point]);
    assert_eq!(after.spacing, 0.5);
    assert!(split.is_analysis_suitable());
    let merged = split.merge_squares_in(&[(0, [0.25, 0.25])]).unwrap();
    assert_eq!(merged.chart_defs(), heavy.chart_defs());
    assert_eq!(merged.homogeneous(), heavy.homogeneous());
    // Merging squares of the rings that no ring split made is refused, naming the star point.
    let r = base.merge_squares_in(&[(0, [0.5, 0.5]), (0, [1.5, 0.5])]);
    assert!(
        matches!(&r, Err(SplineError::Invalid(m)) if m.contains(&format!("star point {}", star.point))),
        "{r:?}"
    );
}

/// Several squares split at once are read on the cage as picked, before any is split. On five
/// kites of 4 × 4 squares: two squares of the star point's rings split them once, as one does; two
/// squares on either side of a join (chart 0's side t = 0 is chart 4's s = 0) are both split,
/// though either one's line crosses the join through the other's middle; and the order of the
/// picks, or one picked twice, changes nothing.
#[test]
fn squares_split_together_are_the_ones_picked() {
    let base = TSpline::polygon_cage(5, [40.0, 30.0], 4, 3).unwrap();
    let split = |picks: &[(usize, [f64; 2])]| base.split_squares_report(picks).unwrap();
    let same = |a: &TSpline, b: &TSpline| {
        assert_eq!(a.chart_defs(), b.chart_defs());
        assert_eq!(a.homogeneous(), b.homogeneous());
    };
    let (one, _) = split(&[(0, [0.5, 0.5])]);
    let (rings, report) = split(&[(0, [0.5, 0.5]), (0, [1.5, 0.5]), (2, [0.5, 1.5])]);
    same(&one, &rings);
    assert_eq!(report.round_star.len(), 1, "one ring split");

    let across = [(0, [3.5, 0.5]), (4, [0.5, 3.5])];
    let (both, report) = split(&across);
    assert!(report.round_star.is_empty());
    for (chart, [s, t]) in across {
        let quarters = both
            .cage_squares()
            .unwrap()
            .into_iter()
            .filter(|q| q.chart == chart && (q.at[0] - s).abs() < 0.5 && (q.at[1] - t).abs() < 0.5)
            .count();
        assert_eq!(quarters, 4, "the square of chart {chart}");
    }
    let (again, _) = split(&[across[1], across[0], across[1]]);
    same(&both, &again);

    let (mixed, _) = split(&[(0, [0.5, 0.5]), across[0], (1, [1.5, 0.5]), across[1]]);
    assert_eq!(mixed.star_points()[0].spacing, 0.5);
}

/// The n-gon's charts with the given lines and their joins (a test cage that may break rule (Z)),
/// and their number of points.
fn kites(n: usize, lines: &[f64]) -> (Vec<ChartDef>, Vec<Join>, usize) {
    let defs = vec![tensor_chart(lines, lines); n];
    let joins: Vec<Join> = (0..n)
        .map(|k| Join {
            a: (k, Side::S0),
            b: ((k + 1) % n, Side::T0),
        })
        .collect();
    let count = TSpline::point_count([3, 3], &defs, &joins).unwrap();
    (defs, joins, count)
}

/// S7: rule (Z) broken in saved data is refused, naming the star point and which part of the rule:
/// a T-junction inside its rings; the star point 1 square from the sheet's side; 2 squares with the
/// frame line not at the spacing. The n-gon start never makes them.
#[test]
fn rule_z_breaches_are_refused_naming_the_star_point() {
    let zeros = |n: usize| vec![HPoint::weighted(Vec3::ZERO, 1.0); n];
    let refused = |r: SplineResult<TSpline>, part: &str| {
        let Err(SplineError::Invalid(m)) = &r else {
            panic!("{part}: {r:?}");
        };
        assert!(
            m.contains("rule (Z)") && m.contains("star point") && m.contains(part),
            "{m}"
        );
    };
    let (defs, joins, count) = kites(5, &[0.0, 1.0, 2.0]);
    refused(
        TSpline::from_charts([3, 3], &defs, &joins, zeros(count)),
        "sheet's side",
    );
    let (defs, joins, count) = kites(5, &[0.0, 1.0, 2.0, 2.5]);
    refused(
        TSpline::from_charts([3, 3], &defs, &joins, zeros(count)),
        "sheet's side",
    );
    let (defs, joins, count) = kites(5, &[0.0, 1.0, 2.0, 3.0]);
    assert!(
        TSpline::from_charts([3, 3], &defs, &joins, zeros(count)).is_ok(),
        "S10"
    );
    // A column at s = 1.5 from t = 1 to t = 2 in chart 0: two T-junctions in its rings.
    let base = TSpline::polygon_cage(5, [40.0, 30.0], 4, 3).unwrap();
    let mut defs = base.chart_defs();
    let s = vec![0.0, 1.0, 1.5, 2.0, 3.0, 4.0, 5.0];
    let t = lines(0, 5);
    let mut segments: Vec<Segment> = [0, 1, 3, 4, 5, 6].iter().map(|&i| col(i, 0, 5)).collect();
    segments.push(col(2, 1, 2));
    segments.extend((0..6).map(|j| row(j, 0, 6)));
    defs[0] = ChartDef {
        s: s.iter().map(|&v| Some(v)).collect(),
        t: t.iter().map(|&v| Some(v)).collect(),
        segments: segments.clone(),
    };
    let mesh = TMesh::from_segments(s.clone(), t.clone(), &segments).unwrap();
    let old = base.chart_mesh(0).unwrap();
    let old_ids = base.chart_points(0).unwrap();
    let chart0: Vec<HPoint> = mesh
        .vertices()
        .iter()
        .map(|&(i, j)| {
            let k = old
                .vertices()
                .iter()
                .position(|&(a, b)| old.s_knots()[a] == s[i] && old.t_knots()[b] == t[j]);
            k.map_or_else(
                || HPoint::weighted(Vec3::new(1.5, 1.5, 0.0), 1.0),
                |k| base.homogeneous()[old_ids[k]],
            )
        })
        .collect();
    let mut points = vec![chart0];
    for c in 1..5 {
        let ids = base.chart_points(c).unwrap();
        points.push(ids.iter().map(|&g| base.homogeneous()[g]).collect());
    }
    refused(
        TSpline::from_chart_points([3, 3], &defs, base.joins(), &points),
        "3 × 3 squares",
    );
}

/// Two star points sharing an edge, valences 3 and 5 (six charts; the edge between them
/// a whole side of two charts one square wide). One face per star square: 3 + 5 sectors, two
/// squares holding both star points; the shared edge is FP's (8) from both ends; G1 across every
/// spoke at its floor. Their rings overlap, so a split in one's rings splits both (one cluster).
#[test]
fn two_star_points_share_an_edge_and_split_as_one_cluster() {
    let t5 = lines(0, 4);
    let a = tensor_chart(&[0.0, 1.0], &t5); // P1 at (0, 0), P2 at (1, 0); top a sheet side
    let b = tensor_chart(&[0.0, 1.0], &lines(-1, 3)); // P1 at (0, 3), P2 at (1, 3); bottom a sheet side
    let c = tensor_chart(&lines(-4, 0), &t5); // P1 at (0, 0)
    let d = tensor_chart(&lines(1, 5), &t5); // P2 at (1, 0)
    let e = tensor_chart(&t5, &t5); // P2 at (0, 0)
    let f = tensor_chart(&t5, &t5); // P2 at (0, 0)
    let join = |x: usize, sx: Side, y: usize, sy: Side| Join {
        a: (x, sx),
        b: (y, sy),
    };
    let defs = [a, b, c, d, e, f];
    let joins = [
        join(0, Side::S0, 2, Side::S1),
        join(0, Side::S1, 3, Side::S0),
        join(0, Side::T0, 1, Side::T1),
        join(1, Side::S0, 2, Side::T0),
        join(1, Side::S1, 5, Side::T0),
        join(3, Side::T0, 4, Side::S0),
        join(4, Side::T0, 5, Side::S0),
    ];
    let count = TSpline::point_count([3, 3], &defs, &joins).unwrap();
    let mut rng = Lcg(8);
    let ctrl: Vec<HPoint> = (0..count)
        .map(|_| HPoint::weighted(Vec3::new(rng.unit(), rng.unit(), rng.unit()) * 10.0, 1.0))
        .collect();
    let ts = TSpline::from_charts([3, 3], &defs, &joins, ctrl).unwrap();
    let mut valences: Vec<usize> = ts.star_points().iter().map(|s| s.valence).collect();
    valences.sort_unstable();
    assert_eq!(valences, vec![3, 5]);
    let surface = ts.star_surface().unwrap();
    assert_eq!(surface.faces.len(), 6, "one face per star square");
    assert_eq!(
        surface
            .edges
            .iter()
            .filter(|e| e.kind == star::EdgeKind::BothStar)
            .count(),
        1
    );
    let res = star::g1_residual(surface).unwrap();
    assert_eq!(res.len(), 7, "3 + 5 spokes, one of them shared");
    assert!(res.iter().all(|r| r.shared && r.within_floor()));
    assert_edges_pair(&ts);
    // S9: a split in P1's rings (chart C's square at P1) splits both star points' rings.
    let (split, report) = ts.split_squares_report(&[(2, [-0.5, 0.5])]).unwrap();
    let mut after = split.star_points();
    after.sort_by_key(|s| s.valence);
    let mut named = report.round_star.clone();
    named.sort_unstable();
    let mut want: Vec<usize> = after.iter().map(|s| s.point).collect();
    want.sort_unstable();
    assert_eq!(named, want, "one ring split of both");
    assert!(after.iter().all(|s| s.spacing == 0.5));
}

/// The number of ring splits a forced line needs is counted before anything
/// changes. A line at `d/4` from the star point lands on a ring line after 2; one at `3d/40` clears
/// the rings after `⌈log₂ 40⌉ = 6`; one at `3d · 2⁻³⁰⁰` needs 300, which would pass `MAX_POINTS`
/// and is refused naming the size. End to end: a split just outside the rings leaves a T-junction
/// whose line the closure carries into them; the closure first splits the rings once (the line at
/// `d/2` then lands on a ring line) and says so.
#[test]
fn forced_lines_split_the_rings_first_counted_in_advance() {
    let ts = TSpline::polygon_cage(5, [40.0, 30.0], 6, 3).unwrap();
    let p = ts.star_points()[0].point;
    let atlas = ts.atlas.as_ref().unwrap();
    let k = |w: f64| atlas.ring_splits_for(ts.homogeneous(), 0, true, (w, 0.0), [2.0, 3.0]);
    assert_eq!(k(0.25).unwrap().map(|x| x.1), Some(2));
    assert_eq!(k(0.075).unwrap().map(|x| x.1), Some(6));
    assert_eq!(k(0.5).unwrap().map(|x| x.1), Some(1));
    assert_eq!(
        atlas
            .ring_splits_for(ts.homogeneous(), 0, true, (0.5, 0.0), [4.0, 5.0])
            .unwrap(),
        None,
        "outside the rings"
    );
    let far = (0..300).fold(3.0, |x, _| x * 0.5);
    let r = k(far);
    assert!(
        matches!(&r, Err(SplineError::TooLarge(m)) if m.contains(&MAX_POINTS.to_string()) && m.contains(&format!("star point {p}"))),
        "{r:?}"
    );
    let split = ts.split_squares_in(&[(0, [3.5, 0.5])]).unwrap();
    assert!(split.star_points()[0].spacing == 1.0, "a plain split");
    let (closed, report) = split.closed_to_suitable_report().unwrap();
    assert_eq!(report.round_star, vec![closed.star_points()[0].point]);
    assert_eq!(closed.star_points()[0].spacing, 0.5);
    assert!(closed.is_analysis_suitable());
}

/// A ring of coincident points (every star square's corner on the star
/// point) builds and says there is no tangent plane there. A linear star cage has no star squares
/// (the `star_atlas` module notes): each chart is one face, and the square at the star point is
/// bilinear, its middle the mean of its four corners to the rounding of a sum of four (`γ_8` of
/// their magnitudes; the hat functions are exactly `1/2` at the middle). A split there is a plain
/// split, a cage point then inside that square's side, and it builds. The range of ring points' weights is in
/// [`a_ring_points_weight_range_is_its_nearest_limit`].
#[test]
fn degenerate_linear_and_star_cages() {
    let base = TSpline::polygon_cage(5, [40.0, 30.0], 3, 3).unwrap();
    let p = base.star_points()[0].point;
    let mut ctrl = base.homogeneous().to_vec();
    for k in ring_points(&base) {
        ctrl[k] = ctrl[p];
    }
    let flat = TSpline::from_charts([3, 3], &base.chart_defs(), base.joins(), ctrl).unwrap();
    assert!(!flat.star_points()[0].tangent_plane);
    let notes = flat.star_notes();
    assert!(
        notes.len() == 1
            && notes[0].contains("no tangent plane")
            && notes[0].contains(&format!("star point {p}"))
    );

    let linear = TSpline::polygon_cage(5, [40.0, 30.0], 2, 1).unwrap();
    assert_eq!(linear.star_points()[0].valence, 5);
    assert!(linear.star_surface().is_none());
    assert_eq!(linear.sheet_faces().unwrap().len(), 5, "one face per chart");
    assert_edges_pair(&linear);
    for k in 0..5 {
        let mesh = linear.chart_mesh(k).unwrap();
        let ids = linear.chart_points(k).unwrap();
        let at = |s: f64, t: f64| {
            let v = mesh
                .vertices()
                .iter()
                .position(|&(i, j)| mesh.s_knots()[i] == s && mesh.t_knots()[j] == t)
                .unwrap();
            linear.points()[ids[v]]
        };
        let mid = linear.eval_in(k, 0.5, 0.5).unwrap();
        let corners = [at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(0.0, 1.0)];
        let mean = (corners[0] + corners[1] + corners[2] + corners[3]) * 0.25;
        let size: f64 = corners
            .iter()
            .map(|c| c.x.abs() + c.y.abs() + c.z.abs())
            .sum();
        assert!(max_coord(mid - mean) <= cad_geom::interval::gamma(8) * size);
    }
    let (split, report) = linear.split_squares_report(&[(0, [0.5, 0.5])]).unwrap();
    assert!(report.round_star.is_empty(), "no rings in a linear cage");
    assert_edges_pair(&split);
}

/// `ts` with the picked points' weights times `f` (`weighted_by`), the frame points moved, built
/// again.
fn reweighted(ts: &TSpline, picks: &[usize], f: f64) -> SplineResult<TSpline> {
    let r = ts.weighted_by(picks, WeightChange::By(f))?;
    let mut points = ts.points();
    for &(k, p) in &r.moved {
        points[k] = p;
    }
    let ctrl = points
        .iter()
        .zip(&r.weights)
        .map(|(p, w)| HPoint::weighted(*p, *w))
        .collect();
    TSpline::from_charts(ts.degree(), &ts.chart_defs(), ts.joins(), ctrl)
}

/// A pentagon start of two spans per sector: the face point
/// `(1, 1)` of chart 0 is a ring point of the star point and the point inside the edge points
/// `(2, 1)` and `(1, 2)`, the frame points `(3, 1)` and `(1, 3)` beyond them. By hand: along each
/// line the knots are even, `[1, 2, 3, 3, 3]`, `[0, 1, 2, 3, 3]` and `[−1, 0, 1, 2, 3]` for the
/// frame, edge and inner points, so at the edge `u = 2` their cubics are `1/4`, `7/12` and `1/6`, and
/// the frame point takes `b = −(1/6)/(1/4) = −2/3` of the inner weight's change: scaling its weight
/// 1 by `f` leaves those two frame weights at `1 − 2/3 (f − 1)`, which reaches the least weight
/// `1/8` at `f − 1 = (7/8)(3/2) = 21/16`, `f = 37/16`. The corner frame `(3, 3)` takes `b` of `(3, 1)`'s
/// change, `1 + 4/9 (f − 1)`, in the range for `f` from `1 − 63/32 < 0` to `1 + 63/4`; the two
/// frame weights reach 8 only at `f = 1 − 21/2 < 0`; the picked weight `f` itself is in the range
/// for `f` from `1/8` to `8`. So the weights' range bounds `f` to `[1/8, 37/16]`. Each star face's
/// weight coefficient is affine in `f` (FP's map is linear in the cage weights), so its root follows
/// from its values at `f = 1` and `f = 17/16`, read from two builds. The range's ends are the nearer
/// limits, each to the rounding the range certifies: a factor at either end is accepted and builds,
/// one a millionth past it is refused, by a weight outside the range (naming the point, or for a
/// frame point the edge point beyond which it lies) or, naming the star point, by a star face's
/// weight (FP's map is not convex).
///
/// The back-toward rule, on the middle point `(3, 3)` of a flat 4 × 4 cage (no frame point takes a
/// share of it): at the greatest weight 8, a few ulps below it (7.999999999999861, where a drag
/// clamped), and at an imported 20, the range is `[1/(8w), 1]`: down to the least weight, and no
/// further up. Halving is accepted (20 to 10 is back toward the range), a factor just above 1 is
/// refused.
#[test]
fn a_ring_points_weight_range_is_its_nearest_limit() {
    let ts = TSpline::polygon_cage(5, [40.0, 30.0], 2, 3).unwrap();
    let mesh = ts.chart_mesh(0).unwrap();
    let at = |ij: (usize, usize)| {
        let v = mesh.vertices().iter().position(|&x| x == ij).unwrap();
        ts.chart_points(0).unwrap()[v]
    };
    let k = at((1, 1));
    let least = |t: &TSpline| -> Vec<f64> {
        t.star_surface()
            .unwrap()
            .faces
            .iter()
            .flat_map(|f| f.net.iter().flatten().map(|h| h.w))
            .collect()
    };
    let (w0, w1) = (
        least(&ts),
        least(&reweighted(&ts, &[k], 17.0 / 16.0).unwrap()),
    );
    let (mut star_hi, mut star_lo) = (f64::INFINITY, 0.0_f64);
    for (a, b) in w0.iter().zip(&w1) {
        let slope = (b - a) * 16.0;
        if slope < 0.0 {
            star_hi = star_hi.min(1.0 + a / -slope);
        } else if slope > 0.0 {
            star_lo = star_lo.max(1.0 - a / slope);
        }
    }
    let hi = star_hi.min(37.0 / 16.0);
    let lo = star_lo.max(MIN_WEIGHT);
    let range = ts.weight_range(&[k]).unwrap();
    assert!(
        range.max <= hi * (1.0 + 1e-10) && range.max >= hi * (1.0 - 1e-9),
        "{range:?} against {hi} (star faces {star_hi})"
    );
    assert!(
        range.min >= lo * (1.0 - 1e-10) && range.min <= lo * (1.0 + 1e-9),
        "{range:?} against {lo} (star faces {star_lo})"
    );
    let star = format!("star point {}", ts.star_points()[0].point);
    let edges = [at((2, 1)), at((1, 2))].map(|e| format!("point {e} at"));
    let refused = |r: SplineResult<TSpline>| match r {
        Err(SplineError::Unsupported(m)) => {
            m.contains("not provably positive") && m.contains(&star)
        }
        Err(SplineError::Invalid(m)) => {
            m.contains("outside 1/8 to 8")
                && (m.contains(&format!("point {k} at")) || edges.iter().any(|e| m.contains(e)))
        }
        _ => false,
    };
    assert!(reweighted(&ts, &[k], range.max).is_ok());
    assert!(reweighted(&ts, &[k], range.min).is_ok());
    assert!(
        refused(reweighted(&ts, &[k], hi * (1.0 + 1e-6))),
        "past {hi}"
    );
    assert!(
        refused(reweighted(&ts, &[k], lo * (1.0 - 1e-6))),
        "below {lo}"
    );
    assert!(
        ts.weight_range(&[ts.star_points()[0].point, k, k]).is_err(),
        "a point picked twice"
    );

    let flat = TSpline::flat_cage([100.0, 60.0], [4, 4], 3).unwrap();
    let middle = 7 * 3 + 3;
    for w in [MAX_WEIGHT, 7.999999999999861, 20.0] {
        let mut weights = flat.weights();
        weights[middle] = w;
        let heavy = TSpline::new(flat.mesh().clone(), [3, 3], &flat.points(), &weights).unwrap();
        let r = heavy.weight_range(&[middle]).unwrap();
        let lowest = MIN_WEIGHT / w;
        assert!((1.0..=1.0 + 1e-12).contains(&r.max), "{w}: {r:?}");
        assert!(
            r.min >= lowest && r.min <= lowest * (1.0 + 1e-9),
            "{w}: {r:?} against {lowest}"
        );
        assert!(heavy
            .weighted_by(&[middle], WeightChange::By(r.min))
            .is_ok());
        assert!(heavy.weighted_by(&[middle], WeightChange::By(0.5)).is_ok());
        assert!(heavy
            .weighted_by(&[middle], WeightChange::By(1.0 + 1e-9))
            .is_err());
    }
}

/// The sheet's sides and the star points as `net` lists them: a pentagon start has ten sheet sides,
/// two per kite, each from the middle of a polygon side to a vertex or back, with `spans + 1` cage
/// points along it; a plain T-spline has its four sides and no star point.
#[test]
fn sheet_sides_and_star_points_are_listed() {
    let ts = TSpline::polygon_cage(5, [40.0, 30.0], 3, 3).unwrap();
    let sides = ts.sheet_sides();
    assert_eq!(sides.len(), 10);
    assert!(sides
        .iter()
        .all(|s| s.points.len() == 4 && matches!(s.side, Side::S1 | Side::T1)));
    let flat = TSpline::flat_cage([10.0, 10.0], [2, 3], 3).unwrap();
    assert!(flat.star_points().is_empty());
    let sides = flat.sheet_sides();
    assert_eq!(sides.len(), 4);
    assert_eq!(
        sides.iter().map(|s| s.points.len()).collect::<Vec<_>>(),
        vec![4, 4, 3, 3]
    );
}

/// The sheet's faces close up: every edge, by its two point keys and its line, is used by two
/// faces, or by one when it lies on the sheet's side, both its ends there (cage points of
/// [`TSpline::sheet_sides`], or face corners past the cage points, which are not cage points).
fn assert_edges_pair(ts: &TSpline) {
    let faces = ts.sheet_faces().unwrap();
    let side: Vec<u32> = ts
        .sheet_sides()
        .iter()
        .flat_map(|s| s.points.iter().map(|&p| p as u32))
        .collect();
    assert_faces_pair(&faces, ts.homogeneous().len(), &side);
}

/// Every edge of `faces` (by its two point keys and its line) is used by two faces, or by one
/// when both its points are on the sheet's side (`side`, the cage points there) or are no cage
/// points (keys from `count`, the number of cage points, up).
pub(super) fn assert_faces_pair(faces: &[sheet::SheetFace], count: usize, side: &[u32]) {
    let mut uses: std::collections::BTreeMap<(u32, u32, u32), usize> =
        std::collections::BTreeMap::new();
    for f in faces {
        for (on, &line) in f.sides.iter().zip(&f.lines) {
            for w in on.windows(2) {
                let (a, b) = (w[0].key, w[1].key);
                *uses.entry((a.min(b), a.max(b), line)).or_default() += 1;
            }
        }
    }
    let edge = |k: u32| side.contains(&k) || k as usize >= count;
    for (&(a, b, line), &n) in &uses {
        assert!(
            n == 2 || (n == 1 && edge(a) && edge(b)),
            "the edge ({a}, {b}) on line {line} is used {n} times"
        );
    }
}

/// A pentagon of unit squares, 4 spans per kite, with kite 0 cut at `s = 2` and kite 4 at `t = 2`,
/// along lines parallel to the spoke between them, one line across it: seven charts, the star
/// point in the cut kites' near parts.
fn cut_kites() -> (Vec<ChartDef>, Vec<Join>) {
    let five = lines(0, 5);
    let defs = vec![
        tensor_chart(&lines(0, 2), &five),
        tensor_chart(&lines(2, 5), &five),
        tensor_chart(&five, &five),
        tensor_chart(&five, &five),
        tensor_chart(&five, &five),
        tensor_chart(&five, &lines(0, 2)),
        tensor_chart(&five, &lines(2, 5)),
    ];
    let join = |x: usize, sx: Side, y: usize, sy: Side| Join {
        a: (x, sx),
        b: (y, sy),
    };
    let joins = vec![
        join(0, Side::S1, 1, Side::S0),
        join(5, Side::T1, 6, Side::T0),
        join(0, Side::S0, 2, Side::T0),
        join(2, Side::S0, 3, Side::T0),
        join(3, Side::S0, 4, Side::T0),
        join(4, Side::S0, 5, Side::T0),
        join(5, Side::S0, 0, Side::T0),
        join(6, Side::S0, 1, Side::T0),
    ];
    (defs, joins)
}

/// Faces pair across joins: the cut kite near the star point has its side at
/// `t = 2` broken at the star square's corner line (a cage point), the far part is one face, and
/// the break is carried across the join, so every inner edge is two faces'.
#[test]
fn faces_pair_across_joins_where_a_kite_is_cut() {
    let (defs, joins) = cut_kites();
    let count = TSpline::point_count([3, 3], &defs, &joins).unwrap();
    let mut rng = Lcg(31);
    let ctrl: Vec<HPoint> = (0..count)
        .map(|_| HPoint::weighted(Vec3::new(rng.unit(), rng.unit(), rng.unit()) * 10.0, 1.0))
        .collect();
    let ts = TSpline::from_charts([3, 3], &defs, &joins, ctrl).unwrap();
    assert_eq!(ts.star_points()[0].valence, 5);
    assert_edges_pair(&ts);
}

/// Ring splits along a carry's whole path. Five charts: the valence-3 star point of
/// `hostile_atlases_are_refused` with its first chart's side `S0`, 3 squares from it, joined to
/// a further chart (and one more above that, so the corner there is regular). A split 4.5 squares
/// from the star point in that further chart leaves a T-junction whose line the closure carries to
/// the join and on into the star point's chart, where it would split a ring square 1.5 squares
/// from the star point: one ring split first (`1.5 ≥ 3 · d/2`), then the line goes in outside the
/// new rings.
#[test]
fn forced_lines_are_followed_across_joins() {
    let a = tensor_chart(&lines(0, 3), &lines(-1, 3));
    let b = tensor_chart(&lines(3, 7), &lines(-1, 3));
    let c = tensor_chart(&lines(0, 3), &lines(3, 7));
    let d = tensor_chart(&lines(-4, 0), &lines(-1, 3));
    let e = tensor_chart(&lines(-4, 0), &lines(3, 7));
    let join = |x: usize, sx: Side, y: usize, sy: Side| Join {
        a: (x, sx),
        b: (y, sy),
    };
    let defs = [a, b, c, d, e];
    let joins = [
        join(0, Side::S1, 1, Side::S0),
        join(0, Side::T1, 2, Side::T0),
        join(2, Side::S1, 1, Side::T1),
        join(3, Side::S1, 0, Side::S0),
        join(3, Side::T1, 4, Side::T0),
        join(4, Side::S1, 2, Side::S0),
    ];
    let count = TSpline::point_count([3, 3], &defs, &joins).unwrap();
    let mut rng = Lcg(32);
    let ctrl: Vec<HPoint> = (0..count)
        .map(|_| HPoint::weighted(Vec3::new(rng.unit(), rng.unit(), rng.unit()) * 10.0, 1.0))
        .collect();
    let ts = TSpline::from_charts([3, 3], &defs, &joins, ctrl).unwrap();
    assert_eq!(ts.star_points()[0].valence, 3);
    let split = ts.split_squares_in(&[(3, [-1.5, 1.5])]).unwrap();
    assert_eq!(split.star_points()[0].spacing, 1.0, "a plain split");
    let (closed, report) = split.closed_to_suitable_report().unwrap();
    let p = closed.star_points()[0].point;
    assert!(!report.round_star.is_empty() && report.round_star.iter().all(|&q| q == p));
    assert!(closed.is_analysis_suitable());
}

/// A ring split closes only its own T-junctions, so splitting and merging round
/// the star point is the identity whichever order a plain split elsewhere comes in: (i) a plain
/// split first, then the ring split and its merge; (ii) the ring split, then the plain split, then
/// the merge.
#[test]
fn ring_splits_leave_other_splits_alone() {
    let base = TSpline::polygon_cage(5, [40.0, 30.0], 6, 3).unwrap();
    let plain = base.split_squares_in(&[(0, [4.5, 4.5])]).unwrap();
    let (split, _) = plain.split_squares_report(&[(0, [0.5, 0.5])]).unwrap();
    let merged = split.merge_squares_in(&[(0, [0.25, 0.25])]).unwrap();
    assert_eq!(merged.chart_defs(), plain.chart_defs(), "(i)");
    assert_eq!(merged.homogeneous(), plain.homogeneous(), "(i)");
    let (split, _) = base.split_squares_report(&[(0, [0.5, 0.5])]).unwrap();
    let later = split.split_squares_in(&[(0, [4.5, 4.5])]).unwrap();
    let merged = later.merge_squares_in(&[(0, [0.25, 0.25])]).unwrap();
    assert_eq!(merged.chart_defs(), plain.chart_defs(), "(ii)");
    assert_eq!(merged.homogeneous(), plain.homogeneous(), "(ii)");
}

/// A ring split's real point count against the estimate, with the star point 2
/// squares from the sheet's side. In each kite the 2 × 2 squares at the star point become 4 × 4:
/// `5² − 3² = 16` new points, and the 4 new lines that end on the edge rows go on across the frame
/// band, 4 more; the 2 new points on each spoke are two kites' points, so the n-gon gains
/// `20 n − 2 n = 18 n`, within the estimate of 20 per sector (`RING_SPLIT_POINTS`).
#[test]
fn a_ring_split_adds_the_points_it_is_counted_with() {
    let ts = TSpline::polygon_cage(5, [40.0, 30.0], 2, 3).unwrap();
    let split = ts.ring_split(&[0]).unwrap();
    let added = split.homogeneous().len() - ts.homogeneous().len();
    assert_eq!(added, 18 * 5);
    assert!(added <= 20 * 5);
}

/// A merge round a star point after a point of its rings has moved: the merge
/// reads the cage's lines, drops the split's points wherever they are, and keeps the others where
/// they are, so it gives the cage before the split back.
#[test]
fn a_ring_merge_after_a_move_drops_the_moved_point() {
    let base = jittered(
        &TSpline::polygon_cage(5, [40.0, 30.0], 4, 3).unwrap(),
        17,
        0.5,
    );
    let (split, _) = base.split_squares_report(&[(0, [0.5, 0.5])]).unwrap();
    let mesh = split.chart_mesh(0).unwrap();
    let v = mesh
        .vertices()
        .iter()
        .position(|&(i, j)| mesh.s_knots()[i] == 0.5 && mesh.t_knots()[j] == 0.5)
        .unwrap();
    let g = split.chart_points(0).unwrap()[v];
    let mut ctrl = split.homogeneous().to_vec();
    ctrl[g] = HPoint::weighted(split.points()[g] + Vec3::new(0.0, 0.0, 1.0), 1.0);
    let moved = TSpline::from_charts([3, 3], &split.chart_defs(), split.joins(), ctrl).unwrap();
    let merged = moved.merge_squares_in(&[(0, [0.25, 0.25])]).unwrap();
    assert_eq!(merged.chart_defs(), base.chart_defs());
    assert_eq!(merged.homogeneous(), base.homogeneous());
}

/// A star point at its charts' high corner is on the sheet at any spacing `w` of the lines: across
/// its square, 9 w / w is past 9 for some `w` (0.96 among them), where no blending function
/// reaches. Five kites that meet at (3 w, 3 w), every cage point at one place: the sheet is there.
/// So it is where they meet at (0, 0), there and a hair before it, which rounds to 9 as well.
#[test]
fn a_star_square_evaluates_at_its_high_corner_at_any_spacing() {
    let place = Vec3::new(3.0, -2.0, 5.0);
    let mut past = 0;
    for k in 1..200 {
        let w = 0.01 * f64::from(k);
        for grid in [[0.0, w, 2.0 * w, 3.0 * w], [-3.0 * w, -2.0 * w, -w, 0.0]] {
            let (defs, _, count) = kites(5, &grid);
            let joins: Vec<Join> = (0..5)
                .map(|k| Join {
                    a: (k, Side::S1),
                    b: ((k + 1) % 5, Side::T1),
                })
                .collect();
            let ctrl = vec![HPoint::weighted(place, 1.0); count];
            let ts = TSpline::from_charts([3, 3], &defs, &joins, ctrl).unwrap();
            let wide = grid[3] - grid[2];
            past += usize::from(9.0 * wide / wide > 9.0);
            for end in [grid[3], grid[3] - 1e-300] {
                let at = ts.eval_in(0, end, end);
                assert!(
                    at.as_ref().is_ok_and(|p| p.dist(place) < 1e-9),
                    "w = {w}, at {end}: {at:?}"
                );
            }
        }
    }
    assert!(past > 0, "a spacing that rounds past 9 is among them");
}

/// The start of a rectangle 100 × 60 of 8 × 6 squares with a V notch in its top side, `depth` of the
/// way down at x = 50 and 50 wide, its outline held, with its roles; the plane is turned by `turn`.
fn notched_start(depth: f64, turn: fn(Vec3) -> Vec3) -> (TSpline, Vec<Role>) {
    let flat = cage([8, 6]);
    let points: Vec<Vec3> = flat
        .points()
        .iter()
        .map(|p| {
            let down = depth * (1.0 - (p.x - 50.0).abs() / 25.0).max(0.0);
            turn(Vec3::new(p.x, p.y * (1.0 - down), 0.0))
        })
        .collect();
    let notched = TSpline::new(flat.mesh().clone(), [3, 3], &points, &flat.weights()).unwrap();
    let mut held = notched.frame_vertices();
    for side in Side::ALL {
        for c in notched.side_columns(0, side).unwrap() {
            held[c.edge] = true;
        }
    }
    let roles = notched.locked_roles(&held).unwrap();
    (notched.start_solve(&roles).unwrap(), roles)
}

/// The least of `n · (S_s × S_t)` over 33 × 33 places.
fn least_turn(ts: &TSpline, n: Vec3) -> f64 {
    grid_params(ts.domain(), 32)
        .into_iter()
        .map(|(s, t)| {
            let [_, ds, dt] = ts.derivs(s, t).unwrap();
            n.dot(ds.cross(dt))
        })
        .fold(f64::INFINITY, f64::min)
}

/// A flat start that folds is opened: round a deep notch, where the smooth start runs out over
/// the outline, it is given back with no fold, its held points where they were, and in
/// its plane, whether that is x and y or a tilted one. A shallow notch has no fold, and
/// one with a point raised off its plane is not flat: both are left alone, as is a fold when the
/// caller cancels.
#[test]
fn a_flat_start_that_folds_is_opened_in_its_plane() {
    // 3-4-5 turns about x, then z
    let tilt = |p: Vec3| {
        let q = Vec3::new(p.x, 0.6 * p.y - 0.8 * p.z, 0.8 * p.y + 0.6 * p.z);
        Vec3::new(0.8 * q.x - 0.6 * q.y, 0.6 * q.x + 0.8 * q.y, q.z)
    };
    let (none, go) = (|_: RimPlace| None, || false);
    for turn in [(|p| p) as fn(Vec3) -> Vec3, tilt] {
        let n = turn(Vec3::new(0.0, 0.0, 1.0));
        let (start, roles) = notched_start(0.9, turn);
        assert!(least_turn(&start, n) < 0.0, "the start does not fold");
        let open = start.unfolded(&roles, 1e-9, &none, &go).unwrap().unwrap();
        assert!(least_turn(&open, n) > 0.0, "still folded");
        for ((a, b), r) in start.points().iter().zip(open.points()).zip(&roles) {
            assert!(n.dot(b).abs() < 1e-9, "{b:?} left the plane");
            assert!(*r == Role::Free || *a == b, "a held point moved");
        }
        assert_eq!(start.unfolded(&roles, 1e-9, &none, &|| true).unwrap(), None);

        let (gentle, roles) = notched_start(0.2, turn);
        assert!(least_turn(&gentle, n) > 0.0);
        assert_eq!(gentle.unfolded(&roles, 1e-9, &none, &go).unwrap(), None);
    }
    let (start, roles) = notched_start(0.9, |p| p);
    let k = roles.iter().position(|r| *r == Role::Free).unwrap();
    let raised = lifted(&start, k, Vec3::new(0.0, 0.0, 1.0));
    assert_eq!(raised.unfolded(&roles, 1e-9, &none, &go).unwrap(), None);
}

/// A fold too narrow for evenly spaced places is seen: `S = (s + 47 t(1 − t)(s³/3 − 7s²/16 + 5s/48),
/// t)` on the unit square keeps the square's outline, and its determinant, `1 + 47 t(1 − t)(s² −
/// 7s/8 + 5/48)`, is `−77/3072` at (7/16, 1/2) and at least 1/48 at every eighth. With 40 for 47 it
/// is above zero everywhere, and is not told as a fold.
#[test]
fn a_fold_between_the_checked_places_is_seen() {
    for (k, folded) in [(47.0, true), (40.0, false)] {
        let mut ctrl = Vec::new();
        for j in 0..4 {
            // t(1 − t) = (0, 1/3, 1/3, 0) in cubic Bernstein form
            let lift = if j == 1 || j == 2 { k / 3.0 } else { 0.0 };
            // s³/3 − 7s²/16 + 5s/48, likewise: s, s², s³ are (0, 1/3, 2/3, 1), (0, 0, 1/3, 1), (0, 0, 0, 1)
            let bump = [
                0.0,
                5.0 / 144.0,
                10.0 / 144.0 - 7.0 / 48.0,
                1.0 / 3.0 - 7.0 / 16.0 + 5.0 / 48.0,
            ];
            for (i, b) in bump.into_iter().enumerate() {
                let x = i as f64 / 3.0 + lift * b;
                ctrl.push(HPoint::weighted(Vec3::new(x, f64::from(j) / 3.0, 0.0), 1.0));
            }
        }
        let clamped = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let ts = TSpline::from_tensor(&Tensor {
            degree: [3, 3],
            knots: [clamped.clone(), clamped],
            ctrl,
        })
        .unwrap();
        for (s, t) in grid_params(ts.domain(), 8) {
            let [_, ds, dt] = ts.derivs(s, t).unwrap();
            assert!(ds.cross(dt).z > 0.02, "folded at a checked place");
        }
        assert_eq!(ts.folds_flat(1e-9).unwrap(), folded, "{k}");
    }
}
