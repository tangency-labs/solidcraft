use super::*;
use crate::basis::basis_derivatives;

/// A small deterministic generator (a 64-bit LCG), for reproducible cages.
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

/// `(cos 2πk/n, sin 2πk/n)`.
fn direction(n: usize, k: usize) -> (f64, f64) {
    let x = std::f64::consts::TAU * (k % n) as f64 / n as f64;
    (det::cos(x), det::sin(x))
}

/// The cage round one star point `p` of valence `n` at the origin, in sector coordinates: sector
/// `k`'s point `(i, j)` (`i, j ≥ 0`) lies at `i d_k + j d_(k+1)`, `d_k` the unit vector at `2πk/n`,
/// and `(i, 0)` of sector `k` is `(0, i)` of sector `k − 1`. Points and rings are made as the
/// squares need them, in a fixed order; `p` is point 0.
struct Star {
    n: usize,
    net: StarNet,
    xy: Vec<(f64, f64)>,
    ids: BTreeMap<(usize, i64, i64), usize>,
    verts: BTreeMap<(usize, i64, i64), usize>,
}

impl Star {
    fn new(n: usize) -> Star {
        let mut s = Star {
            n,
            net: StarNet::default(),
            xy: Vec::new(),
            ids: BTreeMap::new(),
            verts: BTreeMap::new(),
        };
        s.point(0, 0, 0);
        s
    }

    /// The canonical sector and position of sector `k`'s `(i, j)`, and the quarter turns from
    /// sector `k`'s frame to the canonical one (a direction `d` of sector `k`, numbered
    /// `+u, +v, −u, −v`, is direction `d + rot` there).
    fn canon(&self, k: usize, i: i64, j: i64) -> (usize, i64, i64, i64) {
        let n = self.n;
        let (mut k, mut i, mut j, mut rot) = (k % n, i, j, 0);
        for _ in 0..4 {
            if i == 0 && j == 0 {
                return (0, 0, 0, rot);
            }
            if j < 0 {
                k = (k + n - 1) % n;
                (i, j) = (-j, i);
                rot += 1;
            } else if i <= 0 {
                k = (k + 1) % n;
                (i, j) = (j, -i);
                rot -= 1;
            } else {
                return (k, i, j, rot);
            }
        }
        panic!("({i}, {j}) lies in no sector")
    }

    fn point(&mut self, k: usize, i: i64, j: i64) -> usize {
        let (k, i, j, _) = self.canon(k, i, j);
        if let Some(&id) = self.ids.get(&(k, i, j)) {
            return id;
        }
        let id = self.xy.len();
        let (c0, s0) = direction(self.n, k);
        let (c1, s1) = direction(self.n, k + 1);
        let (fi, fj) = (i as f64, j as f64);
        self.xy.push((fi * c0 + fj * c1, fi * s0 + fj * s1));
        self.ids.insert((k, i, j), id);
        id
    }

    /// A point made already.
    fn id(&self, k: usize, i: i64, j: i64) -> usize {
        let (k, i, j, _) = self.canon(k, i, j);
        self.ids[&(k, i, j)]
    }

    /// The vertex at sector `k`'s `(i, j)`, its ring in its canonical frame, and the turn.
    fn vertex(&mut self, k: usize, i: i64, j: i64) -> (usize, i64) {
        let (k, i, j, rot) = self.canon(k, i, j);
        if let Some(&v) = self.verts.get(&(k, i, j)) {
            return (v, rot);
        }
        let n = self.n;
        let (spokes, faces): (Vec<usize>, Vec<usize>) = if (i, j) == (0, 0) {
            let spokes = (0..n).map(|l| self.point(l, 1, 0)).collect();
            let faces = (0..n).map(|l| self.point(l, 1, 1)).collect();
            (spokes, faces)
        } else {
            let spokes =
                [(1, 0), (0, 1), (-1, 0), (0, -1)].map(|(a, b)| self.point(k, i + a, j + b));
            let faces =
                [(1, 1), (-1, 1), (-1, -1), (1, -1)].map(|(a, b)| self.point(k, i + a, j + b));
            (spokes.to_vec(), faces.to_vec())
        };
        let centre = self.point(k, i, j);
        let v = self.net.vertices.len();
        self.net.vertices.push(StarVertex {
            centre,
            spokes,
            faces,
        });
        self.verts.insert((k, i, j), v);
        (v, rot)
    }

    /// The square `[i, i+1] × [j, j+1]` of sector `k`, corner 0 at `(i, j)`.
    fn square(&mut self, k: usize, i: i64, j: i64) {
        let mut corners = [Corner::default(); 4];
        for (c, (a, b)) in [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)]
            .into_iter()
            .enumerate()
        {
            let (vertex, rot) = self.vertex(k, a, b);
            let sector = if self.net.vertices[vertex].centre == 0 {
                k % self.n
            } else {
                (c as i64 + rot).rem_euclid(4) as usize
            };
            corners[c] = Corner { vertex, sector };
        }
        self.net.squares.push(StarSquare { corners });
    }

    /// The net with each point placed by `f(index, x, y)`.
    fn finish(&self, mut f: impl FnMut(usize, f64, f64) -> HPoint) -> StarNet {
        let mut net = self.net.clone();
        net.points = self
            .xy
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| f(i, x, y))
            .collect();
        net
    }
}

fn grid(n: usize, squares: &[(usize, i64, i64)]) -> Star {
    let mut s = Star::new(n);
    for &(k, i, j) in squares {
        s.square(k, i, j);
    }
    s
}

/// The `n` squares round the star point.
fn star_squares(n: usize) -> Vec<(usize, i64, i64)> {
    (0..n).map(|k| (k, 0, 0)).collect()
}

/// The star squares and, in each sector, the regular squares across their two far sides.
fn with_neighbours(n: usize) -> Vec<(usize, i64, i64)> {
    (0..n)
        .flat_map(|k| [(k, 0, 0), (k, 1, 0), (k, 0, 1)])
        .collect()
}

/// A smooth positive weight field (between 0.7 and 1.3).
fn smooth_weight(x: f64, y: f64) -> f64 {
    1.0 + 0.3 * det::sin(0.7 * x + 0.3) * det::cos(0.5 * y)
}

/// Points moved by a seeded unsymmetric jitter onto an unsymmetric bump, with smooth weights when
/// `rational`.
fn bumpy(seed: u64, rational: bool) -> impl FnMut(usize, f64, f64) -> HPoint {
    let mut rng = Lcg(seed);
    move |_, x, y| {
        let x = x + 0.1 * (rng.unit() - 0.5);
        let y = y + 0.1 * (rng.unit() - 0.5);
        let z =
            0.2 * x * x - 0.1 * x * y + 0.15 * y * y - 0.05 * x * x * x + 0.1 * (rng.unit() - 0.5);
        let w = if rational { smooth_weight(x, y) } else { 1.0 };
        HPoint::weighted(Vec3::new(x, y, z), w)
    }
}

fn max_abs(h: HPoint) -> f64 {
    h.x.abs().max(h.y.abs()).max(h.z.abs()).max(h.w.abs())
}

fn assert_g1(surface: &StarSurface, spokes: usize) {
    let res = g1_residual(surface).unwrap();
    assert_eq!(res.len(), spokes);
    for r in &res {
        assert!(
            r.shared,
            "edge {}: the two faces' boundaries differ",
            r.edge
        );
        assert!(
            r.within_floor(),
            "edge {}: residual {:?} above floor {:?}",
            r.edge,
            r.residual,
            r.floor
        );
    }
}

fn assert_c2(surface: &StarSurface, edges: usize) {
    let jumps = c2_jumps(surface).unwrap();
    assert_eq!(jumps.len(), edges);
    for (e, j) in &jumps {
        assert!(
            j.within_floor(),
            "edge {e}: C2 jump {:?} above floor {:?}",
            j.jump,
            j.floor
        );
    }
}

/// The uniform cubic B-spline's four functions at `t ∈ [0, 1]`.
fn uniform(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    let t2 = t * t;
    let t3 = t2 * t;
    [
        s * s * s / 6.0,
        (3.0 * t3 - 6.0 * t2 + 4.0) / 6.0,
        (-3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0) / 6.0,
        t3 / 6.0,
    ]
}

/// A face at `(u, v)` of `[0, 9]²`, homogeneous.
fn eval_face(face: &StarFace, u: f64, v: f64) -> HPoint {
    let (fu, nu) = basis_derivatives(&STAR_KNOTS, 3, 8, u, 0).unwrap();
    let (fv, nv) = basis_derivatives(&STAR_KNOTS, 3, 8, v, 0).unwrap();
    let mut s = HPoint::ZERO;
    for (a, na) in nu.iter().enumerate() {
        for (b, nb) in nv.iter().enumerate() {
            s += face.net[fu + a][fv + b] * (na[0] * nb[0]);
        }
    }
    s
}

/// Valence 4 everywhere, through the same code path (Steps 1, 2 and 5 at valence 4, every edge
/// 3a): every face is the uniform bicubic B-spline of its 4 × 4 block, evaluated independently by
/// its closed-form functions. Rational too (homogeneous). The tolerance: the face's coefficients
/// are within their bounds of the exact construction's, which is the uniform spline, and the
/// functions are a partition of unity, so the face's surface is within the largest bound `B`; the
/// face's evaluation rounds by at most `γ_41 M` (each function from NURBS Book A2.3 in 3 levels of
/// at most 4 roundings on non-negative terms, `γ_12`; a product, and a sum of 16), `M` the largest
/// coordinate of the face and the block; the reference by at most `(γ_140 + γ_17 + γ_6) M` (each
/// closed-form function within `γ_8 · 13/6` absolutely, summed over the 4 × 4 products; the sum of
/// 16; `t = u/9` within one rounding, moving the point by at most `6Mu`). So `B + γ_256 M`.
#[test]
fn regular_cage_reproduces_the_uniform_bicubic() {
    for rational in [false, true] {
        let mut specs = with_neighbours(4);
        specs.push((0, 1, 1));
        specs.push((2, 1, 1));
        let star = grid(4, &specs);
        let net = star.finish(bumpy(7, rational));
        let surface = build(&net).unwrap();
        assert_eq!(surface.faces.len(), specs.len());
        assert!(surface.edges.iter().all(|e| e.kind == EdgeKind::Regular));
        assert!(g1_residual(&surface).unwrap().is_empty());
        for (face, &(k, i, j)) in surface.faces.iter().zip(&specs) {
            let block: Vec<Vec<HPoint>> = (0..4)
                .map(|a| {
                    (0..4)
                        .map(|b| net.points[star.id(k, i - 1 + a, j - 1 + b)])
                        .collect()
                })
                .collect();
            let mut m: f64 = block
                .iter()
                .flatten()
                .map(|&p| max_abs(p))
                .fold(0.0, f64::max);
            let mut bound: f64 = 0.0;
            for a in 0..8 {
                for b in 0..8 {
                    m = m.max(max_abs(face.net[a][b]));
                    bound = bound.max(max_abs(face.bound(a, b).unwrap()));
                }
            }
            let tol = bound + gamma(256) * m;
            for su in 0..=12 {
                for sv in 0..=12 {
                    let (u, v) = (0.75 * su as f64, 0.75 * sv as f64);
                    let got = eval_face(face, u, v);
                    let (nu, nv) = (uniform(u / 9.0), uniform(v / 9.0));
                    let mut want = HPoint::ZERO;
                    for (a, na) in nu.iter().enumerate() {
                        for (b, nb) in nv.iter().enumerate() {
                            want += block[a][b] * (na * nb);
                        }
                    }
                    assert!(
                        max_abs(got - want) <= tol,
                        "square {:?} at ({u}, {v}): {got:?} against {want:?} (tolerance {tol})",
                        (k, i, j)
                    );
                }
            }
            assert_eq!(face.tensor().count().unwrap(), [8, 8]);
        }
        // Along the four spokes from the centre, across the star squares' far sides (8), along
        // the spokes between the neighbours (4), and round the two outer squares (4).
        assert_c2(&surface, 20);
    }
}

/// S3: flat starts stay flat bit for bit, and their star points have a tangent plane, the plane
/// of the cage.
#[test]
fn flat_star_points_stay_flat() {
    for n in [3, 5, 6] {
        for jitter in [0.0, 0.1] {
            let mut rng = Lcg(11 + n as u64);
            let net = grid(n, &with_neighbours(n)).finish(|_, x, y| {
                let x = x + jitter * (rng.unit() - 0.5);
                let y = y + jitter * (rng.unit() - 0.5);
                HPoint::weighted(Vec3::new(x, y, 0.0), 1.0)
            });
            let surface = build(&net).unwrap();
            for face in &surface.faces {
                assert!(
                    face.net.iter().flatten().all(|h| h.z == 0.0),
                    "valence {n}: a coefficient left the plane"
                );
            }
            assert_g1(&surface, n);
            assert_c2(&surface, 3 * n);
            let normal = surface.vertices[0].star.unwrap().normal.unwrap();
            assert!(normal.x == 0.0 && normal.y == 0.0 && normal.z != 0.0);
            assert!(surface.without_tangent_plane().is_empty());
        }
    }
}

/// S4: valences 3 to 8 on seeded unsymmetric cages: G1 across every spoke and C2 across every 3a
/// edge, to their floors; faces beside a spoke share its coefficients bit for bit. Valence 4 is
/// no star point (no star edges, no star frame): the regular case is
/// `regular_cage_reproduces_the_uniform_bicubic`'s.
#[test]
fn seeded_star_points_join_g1_and_c2() {
    for n in (3..=8).filter(|&n| n != 4) {
        for (seed, rational) in [(100 + n as u64, false), (200 + n as u64, true)] {
            let net = grid(n, &with_neighbours(n)).finish(bumpy(seed, rational));
            let surface = build(&net).unwrap();
            assert_eq!(surface.faces.len(), 3 * n);
            let star_edges = surface
                .edges
                .iter()
                .filter(|e| e.kind == EdgeKind::OneStar)
                .count();
            assert_eq!(star_edges, n);
            assert_g1(&surface, n);
            assert_c2(&surface, 3 * n);
            assert!(surface.vertices[0].star.unwrap().normal.is_some());
        }
    }
}

/// Step 5 inside the face (FP §2.8, module notes): on every side whose edge has an end not of
/// valence 4, the columns through Greville 4 and 5 of that side's frame are C2 at the double knot 3,
/// `b_a2 = ½ b_a1 + b_a4 − ½ b_a5`. Valences 3 to 8 (one-star edges) and two adjacent star points
/// (a both-star edge). The floor: the face's `b_a2` is that combination computed from the same
/// stored coefficients, its factors `±½`, `1` exact, so two roundings of its sum, `γ_2 (½|b_a1| +
/// |b_a4| + ½|b_a5|)`; the test's residual adds three more of its four terms: within `γ_6` of the
/// terms' magnitudes. Flipping the row with the column (`½ b51 + b55 − ½ b54`) leaves
/// `3/2 (b55 − b54)` here: a sharp curvature ripple round `(3, 3)` of every star face.
#[test]
fn step_five_columns_are_c2_at_the_inner_knot() {
    let mut surfaces: Vec<(String, StarSurface)> = Vec::new();
    for n in (3..=8).filter(|&n| n != 4) {
        for (seed, rational) in [(300 + n as u64, false), (400 + n as u64, true)] {
            let net = grid(n, &with_neighbours(n)).finish(bumpy(seed, rational));
            surfaces.push((format!("valence {n}, seed {seed}"), build(&net).unwrap()));
        }
    }
    surfaces.push(("two star points".into(), build(&two_stars(31)).unwrap()));
    for (what, surface) in &surfaces {
        let mut checked = 0;
        for (fi, face) in surface.faces.iter().enumerate() {
            for (c, &e) in face.sides.iter().enumerate() {
                if surface.edges[e].kind == EdgeKind::Regular {
                    continue;
                }
                for a in [3, 4] {
                    let b = |j: usize| face.local(c, a, j).unwrap().0;
                    let (b1, b2, b4, b5) = (b(1), b(2), b(3), b(4));
                    let r = b2 - b1 * 0.5 - b4 + b5 * 0.5;
                    let floor = (abs(b2) + abs(b1) + abs(b4) + abs(b5)) * gamma(6);
                    assert!(
                        within(r, floor),
                        "{what}, face {fi}, side {c}, column at Greville {}: not C2 at the knot 3, \
                         residual {r:?} over {floor:?}",
                        GREVILLE[a]
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 0, "{what}: no side with a star end");
    }
}

/// `det` of four homogeneous points with a running bound: zero exactly when the points they
/// stand for are coplanar.
fn det4(p: [(HPoint, HPoint); 4]) -> Est {
    let e = |h: HPoint, b: HPoint| {
        [
            Est { v: h.x, e: b.x },
            Est { v: h.y, e: b.y },
            Est { v: h.z, e: b.z },
            Est { v: h.w, e: b.w },
        ]
    };
    let rows = p.map(|(h, b)| e(h, b));
    let det3 = |r: [[Est; 3]; 3]| {
        let [[a, b, c], [d, f, g], [h, i, k]] = r;
        let m0 = f.times(k).minus(g.times(i));
        let m1 = d.times(k).minus(g.times(h));
        let m2 = d.times(i).minus(f.times(h));
        a.times(m0)
            .minus(b.times(m1))
            .minus(c.times(m2).times(Est { v: -1.0, e: 0.0 }))
    };
    let minor = |col: usize| {
        let pick = |r: [Est; 4]| {
            let v: Vec<Est> = r
                .iter()
                .enumerate()
                .filter(|(c, _)| *c != col)
                .map(|(_, x)| *x)
                .collect();
            [v[0], v[1], v[2]]
        };
        det3([pick(rows[1]), pick(rows[2]), pick(rows[3])])
    };
    let r0 = rows[0];
    let a = r0[0].times(minor(0)).minus(r0[1].times(minor(1)));
    let b = r0[3].times(minor(3)).minus(r0[2].times(minor(2)));
    a.minus(b)
}

/// S4: a valence-6 higher-order saddle (spoke points alternately up and down, seeded): every spoke
/// curve is certified not planar, so no flat spot is forced at the star point (PF09 Lemma 5).
#[test]
fn valence_six_saddle_has_no_flat_spot() {
    let mut rng = Lcg(66);
    let net = grid(6, &star_squares(6)).finish(|_, x, y| {
        let x = x + 0.05 * (rng.unit() - 0.5);
        let y = y + 0.05 * (rng.unit() - 0.5);
        let z = 0.1 * (x * x * x - 3.0 * x * y * y) + 0.02 * (rng.unit() - 0.5);
        HPoint::weighted(Vec3::new(x, y, z), 1.0)
    });
    let surface = build(&net).unwrap();
    assert_g1(&surface, 6);
    for e in &surface.edges {
        if e.kind != EdgeKind::OneStar {
            continue;
        }
        let face = &surface.faces[e.faces[0].unwrap()];
        let c = face
            .corners
            .iter()
            .position(|c| (c.vertex, c.sector) == e.ends[0])
            .unwrap();
        let at = |a: usize| {
            let (h, s) = face.local(c, a, 0).unwrap();
            (h, s.bound())
        };
        let d = det4([at(0), at(2), at(4), at(7)]);
        assert!(
            d.v.abs() > d.e * (1.0 + gamma(16)),
            "a spoke curve is planar: {} within {}",
            d.v,
            d.e
        );
    }
}

/// The cage round two adjacent star points, `p` (valence 3, point 0) and `q` (valence 5, point 1),
/// and the two squares on their shared edge: `A = (p, q, a2, a3)` above, `B = (q, p, b2, b3)` below
/// (rings checked by hand: each square's corners, and both ends of each edge, agree).
fn two_stars(seed: u64) -> StarNet {
    let xy = [
        (0.0, 0.0),
        (1.0, 0.0),
        (1.0, 1.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (1.0, -1.0),
        (-1.0, 0.0),
        (1.866, -0.5),
        (1.866, 0.5),
        (1.866, -1.5),
        (2.732, 0.0),
        (1.866, 1.5),
        (1.0, 2.0),
        (1.9, 2.5),
        (0.0, 2.0),
        (-1.0, 1.0),
        (0.0, -2.0),
        (-1.0, -1.0),
        (1.0, -2.0),
        (1.866, -2.5),
    ];
    let mut rng = Lcg(seed);
    let points = xy
        .iter()
        .map(|&(x, y)| {
            let x = x + 0.05 * (rng.unit() - 0.5);
            let y = y + 0.05 * (rng.unit() - 0.5);
            let z = 0.25 * x * x - 0.1 * x * y + 0.2 * y * y + 0.03 * (rng.unit() - 0.5);
            HPoint::weighted(Vec3::new(x, y, z), 1.0)
        })
        .collect();
    let v = |centre: usize, spokes: &[usize], faces: &[usize]| StarVertex {
        centre,
        spokes: spokes.to_vec(),
        faces: faces.to_vec(),
    };
    let c = |vertex: usize, sector: usize| Corner { vertex, sector };
    StarNet {
        points,
        vertices: vec![
            v(0, &[1, 3, 4], &[2, 6, 5]),
            v(1, &[0, 5, 7, 8, 2], &[4, 9, 10, 11, 3]),
            v(2, &[11, 12, 3, 1], &[13, 14, 0, 8]),
            v(3, &[2, 14, 6, 0], &[12, 15, 4, 1]),
            v(4, &[5, 0, 6, 16], &[1, 3, 17, 18]),
            v(5, &[9, 1, 4, 18], &[7, 0, 16, 19]),
        ],
        squares: vec![
            StarSquare {
                corners: [c(0, 0), c(1, 4), c(2, 2), c(3, 3)],
            },
            StarSquare {
                corners: [c(1, 0), c(0, 2), c(4, 0), c(5, 1)],
            },
        ],
    }
}

/// S8: two star points one edge apart (valences 3 and 5): the shared edge is built by (8) from
/// both ends, once, and both faces carry the same coefficients bit for bit; G1 at the floor.
#[test]
fn adjacent_star_points_share_their_edge() {
    let surface = build(&two_stars(8)).unwrap();
    let shared: Vec<&StarEdge> = surface
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::BothStar)
        .collect();
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0].faces, [Some(0), Some(1)]);
    assert_eq!(
        surface
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::OneStar)
            .count(),
        4
    );
    assert_g1(&surface, 1);
    let (a, b) = (&surface.faces[0], &surface.faces[1]);
    for k in 0..8 {
        let x = a.net[k][0];
        let y = b.net[7 - k][0];
        assert_eq!(
            [x.x, x.y, x.z, x.w].map(f64::to_bits),
            [y.x, y.y, y.z, y.w].map(f64::to_bits),
            "coefficient {k} of the shared edge"
        );
    }
    let lambda = shared[0].lambda;
    assert_eq!(lambda[0], 2.0 * det::cos(std::f64::consts::TAU / 3.0));
    assert_eq!(lambda[3], -2.0 * det::cos(std::f64::consts::TAU / 5.0));
}

/// S16: a ring folded flat onto a line builds, and reports no tangent plane at its star point.
#[test]
fn folded_ring_has_no_tangent_plane() {
    let mut rng = Lcg(16);
    let net = grid(5, &star_squares(5)).finish(|_, x, _| {
        let x = x + 0.05 * (rng.unit() - 0.5);
        HPoint::weighted(Vec3::new(x, 0.0, 0.0), 1.0)
    });
    let surface = build(&net).unwrap();
    assert_eq!(surface.without_tangent_plane(), vec![0]);
    assert_g1(&surface, 5);
}

/// Translating every cage point translates every coefficient, to their rounding: the exact
/// construction is linear in the homogeneous points, and the translated point `(w(p + t), w)` is
/// `P + w (t, 0)`, so `C' = C + W t` with `W` the coefficient's exact weight. So `|c' − c − ĉ_w t|
/// ≤ B(c') + B(c) + |t| B_w(c)` plus the test's own three roundings, `γ_3 (|c'| + |c| + |ĉ_w t|)`.
/// The cage's coordinates are multiples of 2⁻²⁰ below 16 and its weights multiples of 2⁻⁸, and `t`
/// is a multiple of 2⁻², so `p + t`, `p w` and `(p + t) w` are exact and the translated cage is
/// exactly `P + w (t, 0)`.
#[test]
fn translation_moves_every_coefficient() {
    let t = Vec3::new(3.25, -1.5, 2.0);
    let star = grid(5, &with_neighbours(5));
    let fine = |x: f64| (x * 1048576.0).round() / 1048576.0;
    let mut rng = Lcg(21);
    let mut placed = Vec::new();
    let net = star.finish(|_, x, y| {
        let x = fine(x + 0.1 * (rng.unit() - 0.5));
        let y = fine(y + 0.1 * (rng.unit() - 0.5));
        let z = fine(0.2 * x * x - 0.1 * x * y + 0.1 * (rng.unit() - 0.5));
        let w = (smooth_weight(x, y) * 256.0).round() / 256.0;
        placed.push((Vec3::new(x, y, z), w));
        HPoint::weighted(Vec3::new(x, y, z), w)
    });
    let mut moved = net.clone();
    moved.points = placed
        .iter()
        .map(|&(p, w)| HPoint::weighted(p + t, w))
        .collect();
    let (a, b) = (build(&net).unwrap(), build(&moved).unwrap());
    for (fa, fb) in a.faces.iter().zip(&b.faces) {
        for i in 0..8 {
            for j in 0..8 {
                let (c, d) = (fa.net[i][j], fb.net[i][j]);
                let (bc, bd) = (fa.bound(i, j).unwrap(), fb.bound(i, j).unwrap());
                for (x, y, tx, ex, ey) in [
                    (c.x, d.x, t.x, bc.x, bd.x),
                    (c.y, d.y, t.y, bc.y, bd.y),
                    (c.z, d.z, t.z, bc.z, bd.z),
                ] {
                    let off = y - x - c.w * tx;
                    let floor = ex
                        + ey
                        + tx.abs() * bc.w
                        + gamma(3) * (x.abs() + y.abs() + (c.w * tx).abs());
                    assert!(
                        off.abs() <= floor,
                        "coefficient ({i}, {j}) moved by {off} beyond {floor}"
                    );
                }
            }
        }
    }
}

/// S5: valence 16 builds as the others; valences 2 and 17 are refused as malformed, naming the
/// point.
#[test]
fn valence_limits() {
    let net = grid(16, &star_squares(16)).finish(bumpy(5, false));
    assert_g1(&build(&net).unwrap(), 16);
    for n in [2, 17] {
        let net = grid(n, &star_squares(n)).finish(bumpy(5, false));
        match build(&net) {
            Err(SplineError::Invalid(msg)) => assert!(
                msg.contains(&format!("the point 0 has {n} spokes")),
                "{msg}"
            ),
            other => panic!("valence {n}: expected a refusal, got {other:?}"),
        }
    }
}

/// S18: a linear cage gets bilinear faces through its corners, without FP.
#[test]
fn linear_cage_is_bilinear() {
    let net = grid(5, &star_squares(5)).finish(bumpy(18, false));
    let faces = build_linear(&net).unwrap();
    assert_eq!(faces.len(), 5);
    for (t, sq) in faces.iter().zip(&net.squares) {
        let p = |c: usize| net.points[net.vertices[sq.corners[c].vertex].centre];
        assert_eq!(t.degree, [1, 1]);
        assert_eq!(t.ctrl, vec![p(0), p(1), p(3), p(2)]);
        assert_eq!(t.count().unwrap(), [2, 2]);
    }
}

/// Hostile nets are refused with a cause, never a panic.
#[test]
fn malformed_nets_are_refused() {
    let good = grid(5, &star_squares(5)).finish(bumpy(3, false));
    assert!(build(&good).is_ok());
    let mut cases = Vec::new();
    let mut bad = good.clone();
    bad.squares[0].corners[1].vertex = 999;
    cases.push(bad);
    let mut bad = good.clone();
    bad.vertices[0].spokes[2] = 999;
    cases.push(bad);
    let mut bad = good.clone();
    bad.squares[0].corners[0].sector = 1;
    cases.push(bad);
    let mut bad = good.clone();
    bad.squares[0].corners[2].sector = 7;
    cases.push(bad);
    let mut bad = good.clone();
    bad.points[3].x = f64::NAN;
    cases.push(bad);
    let mut bad = good.clone();
    bad.points[3].w = -1.0;
    cases.push(bad);
    let mut bad = good.clone();
    bad.vertices[1].faces.pop();
    cases.push(bad);
    let mut bad = good.clone();
    let first = bad.squares[0];
    bad.squares.push(first);
    cases.push(bad);
    let mut bad = good.clone();
    bad.vertices[0].faces.swap(0, 1);
    cases.push(bad);
    for (i, net) in cases.iter().enumerate() {
        assert!(build(net).is_err(), "case {i} built");
    }
    // Coordinates near the largest number: refused as too large or built, never a panic.
    let mut huge = good;
    huge.points[5] = HPoint {
        x: 1.0e308,
        y: -1.0e308,
        z: 1.0e308,
        w: 1.0,
    };
    let _ = build(&huge);
}
