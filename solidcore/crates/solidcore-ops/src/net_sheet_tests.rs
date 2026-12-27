//! solidcraft#32924's coverage matrix at the operation: each net's sheet against its closed
//! form (points, normals, areas, topology), its record against the net bit for bit, and each
//! refusal by its code.

use super::*;
use crate::eval_surface::ExactSurface;
use crate::query::Query;
use crate::surface_cvs::face_surface_net;
use std::f64::consts::{FRAC_1_SQRT_2, PI};

const TOL: f64 = 1e-9;

/// A net of `rows` along u, each a list of points along v.
fn net(rows: &[&[[f64; 3]]]) -> Vec<Vec<[f64; 3]>> {
    rows.iter().map(|r| r.to_vec()).collect()
}

fn built(
    degree: [usize; 2],
    knots: Option<[Vec<f64>; 2]>,
    points: &[Vec<[f64; 3]>],
    weights: Option<&[Vec<f64>]>,
) -> (Record, NetSheet) {
    sheet_from_net(degree, knots, points, weights).unwrap_or_else(|e| panic!("{} ({e})", e.code()))
}

fn refused(
    degree: [usize; 2],
    knots: Option<[Vec<f64>; 2]>,
    points: &[Vec<[f64; 3]>],
    weights: Option<&[Vec<f64>]>,
) -> &'static str {
    match sheet_from_net(degree, knots, points, weights) {
        Ok(_) => panic!("built"),
        Err(e) => e.code(),
    }
}

fn point(r: &Record, uv: [f64; 2]) -> [f64; 3] {
    let s = ExactSurface::new(&r.faces[0].surface).unwrap();
    let p = s.point(uv).unwrap();
    [p.x, p.y, p.z]
}

fn near(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= tol)
}

fn area(r: &Record) -> f64 {
    Body::from_record(r, true).unwrap().0.area(1e-8).unwrap()
}

fn outward(r: &Record, uv: [f64; 2]) -> [f64; 3] {
    let n = Query::new(r).face_normal(0, uv).unwrap();
    [n.x, n.y, n.z]
}

fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|x| x.to_bits()).collect()
}

const LONG: f64 = 67_108_864.0;

fn rectangle(u0: f64, u1: f64, v1: f64, width: f64, height: f64) -> Surface {
    Surface::Spline {
        u_knots: vec![u0, u0, u1, u1],
        v_knots: vec![0.0, 0.0, v1, v1],
        points: net(&[
            &[[0.0, 0.0, 0.0], [0.0, height, 0.0]],
            &[[width, 0.0, 0.0], [width, height, 0.0]],
        ]),
    }
}

#[test]
fn rectangle_keeps_its_area_and_parameters_across_knot_scales() {
    for (u0, u1, v1) in [
        (0.0, 1.0, 1.0),
        (0.0, LONG, 1.0),
        (0.0, 1.0, LONG),
        (0.0, LONG, LONG),
        (0.0, 1e9, 1.0),
        (0.0, 1e-6, 1.0),
        (0.0, 1.0, 1e-6),
        (0.0, 1e-6, 1e-6),
        (-LONG / 2.0, LONG / 2.0, 1.0),
        (1000.0, 1000.0 + LONG, 1.0),
        (0.0, 1e12, 1.0),
    ] {
        let surface = rectangle(u0, u1, v1, 4.0, 7.0);
        let (r, facts) = sheet_from_surface(&surface)
            .unwrap_or_else(|e| panic!("u = {u0}..{u1}, v = 0..{v1}: {e:?}"));
        assert_eq!(r.faces.len(), 1);
        assert_eq!(facts.knots[0], [u0, u0, u1, u1]);
        assert_eq!(facts.knots[1], [0.0, 0.0, v1, v1]);
        let (b, _) = Body::from_record(&r, false).unwrap();
        for level in [crate::CheckLevel::Geometry, crate::CheckLevel::All] {
            let report = b.check(level).unwrap();
            assert!(report.is_valid(), "{report:?}");
        }
        let a = b.area(1e-8).unwrap();
        assert!((a - 28.0).abs() < 1e-8, "{a}");
        let uv = [u0 + (u1 - u0) * 0.25, v1 * 0.5];
        assert!(near(point(&r, uv), [1.0, 3.5, 0.0], TOL));
        assert!(near(outward(&r, uv), [0.0, 0.0, 1.0], TOL));
        let (_, su, sv) = ExactSurface::new(&r.faces[0].surface)
            .unwrap()
            .derivs(uv[0], uv[1])
            .unwrap();
        assert!((su.x * (u1 - u0) - 4.0).abs() < TOL);
        assert!((sv.y * v1 - 7.0).abs() < TOL);
    }
}

#[test]
fn scaled_rectangle_queries_use_the_original_parameters() {
    for (u, v) in [(LONG, 1.0), (1.0, LONG), (LONG, LONG)] {
        let (r, _) = sheet_from_surface(&rectangle(0.0, u, v, 4.0, 7.0)).unwrap();
        let (b, order) = Body::from_record(&r, false).unwrap();
        let (lo, hi) = b.bounds().unwrap();
        assert!(near(lo, [0.0; 3], TOL) && near(hi, [4.0, 7.0, 0.0], TOL));

        let p = solidcore_record::Vec3::new(1.0, 3.5, 2.0);
        let (uv, distance) = Query::new(&r).face_foot(0, p, [0.5 * u, 0.25 * v]).unwrap();
        assert!(near(point(&r, uv), [1.0, 3.5, 0.0], TOL), "{uv:?}");
        assert!((distance - 2.0).abs() < TOL);
        let hit = b
            .face_hit_by_ray(&order, [p.x, p.y, p.z], [0.0, 0.0, -1.0])
            .unwrap()
            .unwrap();
        assert!(near(hit.point, [1.0, 3.5, 0.0], TOL));
        assert!(near(point(&r, hit.uv), hit.point, TOL));
    }
}

#[test]
fn scaled_sheets_distinguish_collapsed_nets_from_a_boundary_pole() {
    for u in [1.0, LONG] {
        for (width, height) in [(4.0, 0.0), (0.0, 7.0), (0.0, 0.0)] {
            assert!(matches!(
                sheet_from_surface(&rectangle(0.0, u, 1.0, width, height)),
                Err(NetSheetRefusal::Degenerate)
            ));
        }
        let patch = |points| Surface::Spline {
            u_knots: vec![0.0, 0.0, u, u],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points,
        };
        let line = patch(net(&[
            &[[0.0; 3], [1.0, 2.0, 3.0]],
            &[[2.0, 4.0, 6.0], [3.0, 6.0, 9.0]],
        ]));
        assert!(matches!(
            sheet_from_surface(&line),
            Err(NetSheetRefusal::Degenerate)
        ));
        let triangle = patch(net(&[&[[0.0; 3], [4.0, 0.0, 0.0]], &[[0.0, 7.0, 0.0]; 2]]));
        let (r, facts) = sheet_from_surface(&triangle).unwrap();
        assert_eq!(facts.poles, [Side::UMax]);
        assert!((area(&r) - 14.0).abs() < 1e-8);
    }
}

#[test]
fn invalid_knot_ranges_are_refused_before_evaluation() {
    for end in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let fault = if end == 0.0 {
            NetFault::EmptyDomain
        } else {
            NetFault::Knots
        };
        for (u, v) in [(end, 1.0), (1.0, end)] {
            assert!(matches!(
                sheet_from_surface(&rectangle(0.0, u, v, 4.0, 7.0)),
                Err(NetSheetRefusal::Net(e)) if e == fault
            ));
        }
    }
}

#[test]
fn curved_sheets_keep_their_shape_on_long_intervals() {
    let linear = vec![0.0, 0.0, LONG, LONG];
    // A saddle z = xy / 4.
    let saddle = net(&[
        &[[0.0; 3], [0.0, 7.0, 0.0]],
        &[[4.0, 0.0, 0.0], [4.0, 7.0, 7.0]],
    ]);
    let (r, _) = built(
        [1, 1],
        Some([linear.clone(), linear.clone()]),
        &saddle,
        None,
    );
    let mid = [LONG / 2.0; 2];
    assert!(near(point(&r, mid), [2.0, 3.5, 1.75], TOL));

    // A quadratic with an interior knot at the midpoint, z = x² / 4.
    let quadratic = vec![0.0, 0.0, 0.0, LONG / 2.0, LONG, LONG, LONG];
    let parabola = [(0.0, 0.0), (1.0, 0.0), (3.0, 2.0), (4.0, 4.0)]
        .map(|(x, z)| vec![[x, 0.0, z], [x, 7.0, z]]);
    let (r, _) = built([2, 1], Some([quadratic, linear.clone()]), &parabola, None);
    for x in [1.0, 2.0, 3.0] {
        let p = point(&r, [x * LONG / 4.0, LONG / 2.0]);
        assert!(near(p, [x, 3.5, x * x / 4.0], TOL));
    }

    // A rational quarter cylinder of radius 4 and height 7.
    let circle = vec![0.0, 0.0, 0.0, LONG, LONG, LONG];
    let cylinder = net(&[
        &[[4.0, 0.0, 0.0], [4.0, 0.0, 7.0]],
        &[[4.0, 4.0, 0.0], [4.0, 4.0, 7.0]],
        &[[0.0, 4.0, 0.0], [0.0, 4.0, 7.0]],
    ]);
    let h = FRAC_1_SQRT_2;
    let weights = [vec![1.0; 2], vec![h; 2], vec![1.0; 2]];
    let (r, _) = built([2, 1], Some([circle, linear]), &cylinder, Some(&weights));
    assert!(near(point(&r, mid), [4.0 * h, 4.0 * h, 3.5], TOL));
    assert!(near(outward(&r, mid), [h, h, 0.0], TOL));
    assert!((area(&r) - 14.0 * PI).abs() < 1e-6);

    // Bicubic Bézier patch with z = x³.
    let cubic = vec![0.0, 0.0, 0.0, 0.0, LONG, LONG, LONG, LONG];
    let patch = [0.0, 1.0, 2.0, 3.0].map(|x| {
        [0.0, 1.0, 2.0, 3.0]
            .map(|y| [x, y, if x == 3.0 { 27.0 } else { 0.0 }])
            .to_vec()
    });
    let (r, _) = built([3, 3], Some([cubic.clone(), cubic]), &patch, None);
    assert!(near(point(&r, mid), [1.5, 1.5, 3.375], TOL));
}

/// M1, I1, I2, I4: a plane of 2 × 2 points is its square, 100 mm², four edges and four vertices,
/// facing +z (∂S/∂u × ∂S/∂v); its record is the net bit for bit, and it reads back untrimmed,
/// the same way up, with the same net.
#[test]
fn a_plane_net_is_its_square_bit_for_bit() {
    let p = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        &[[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]],
    ]);
    let (r, s) = built([1, 1], None, &p, None);
    assert!((area(&r) - 100.0).abs() < 1e-6);
    assert_eq!((s.facts.edges, s.facts.vertices), (4, 4));
    assert_eq!(
        (s.facts.closed, s.facts.poles.clone()),
        ([false, false], Vec::new())
    );
    assert_eq!(s.clamped_input, [false, false]);
    assert!(near(outward(&r, [0.5, 0.5]), [0.0, 0.0, 1.0], TOL));
    let Surface::Spline {
        points,
        u_knots,
        v_knots,
    } = &r.faces[0].surface
    else {
        panic!("a spline face")
    };
    assert_eq!(points, &p);
    assert_eq!(
        (bits(u_knots), bits(v_knots)),
        (bits(&[0.0, 0.0, 1.0, 1.0]), bits(&[0.0, 0.0, 1.0, 1.0]))
    );
    let read = face_surface_net(&r, 0, MAX_NET_POINTS).unwrap();
    assert!(!read.trimmed && read.same_sense == Some(true) && !read.rational);
    let flat: Vec<[f64; 3]> = p.iter().flatten().copied().collect();
    assert_eq!(read.net.points, flat);
}

/// M2: the hyperbolic paraboloid of four corners, z = 5uv: S(0.5, 0.5) = (5, 5, 1.25).
#[test]
fn a_bilinear_net_is_its_hyperbolic_paraboloid() {
    let p = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        &[[10.0, 0.0, 0.0], [10.0, 10.0, 5.0]],
    ]);
    let (r, _) = built([1, 1], None, &p, None);
    assert!(near(point(&r, [0.5, 0.5]), [5.0, 5.0, 1.25], TOL));
}

/// M3: a bicubic Bézier net with P(i, j) = (i, j, 27 [i = 3]) is S = (3u, 3v, 27u³): its x and y
/// by linear precision, its z the last Bernstein polynomial. S(0.5, 0.5) = (1.5, 1.5, 3.375).
#[test]
fn a_bicubic_bezier_net_is_its_polynomial() {
    let p: Vec<Vec<[f64; 3]>> = (0..4)
        .map(|i| {
            (0..4)
                .map(|j| [f64::from(i), f64::from(j), if i == 3 { 27.0 } else { 0.0 }])
                .collect()
        })
        .collect();
    let (r, s) = built([3, 3], None, &p, None);
    assert_eq!(
        s.knots[0],
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        "clamped uniform: a Bézier"
    );
    assert!(near(point(&r, [0.5, 0.5]), [1.5, 1.5, 3.375], TOL));
    assert!(near(point(&r, [0.2, 0.9]), [0.6, 2.7, 27.0 * 0.008], TOL));
}

/// M4: given knots are the face's: a quadratic on [0, 0, 0, 0.3, 1, 1, 1] whose points are the
/// Greville abscissae times 10 (x) and t₁t₂ products times 10 (z) is S = (10u, 5v, 10u²):
/// S(0.3, 0) = (3, 0, 0.9), S(0.6, 1) = (6, 5, 3.6).
#[test]
fn given_knots_are_the_face_s_knots() {
    let (x, z) = ([0.0, 1.5, 6.5, 10.0], [0.0, 0.0, 3.0, 10.0]);
    let p: Vec<Vec<[f64; 3]>> = (0..4)
        .map(|i| vec![[x[i], 0.0, z[i]], [x[i], 5.0, z[i]]])
        .collect();
    let u = vec![0.0, 0.0, 0.0, 0.3, 1.0, 1.0, 1.0];
    let (r, s) = built(
        [2, 1],
        Some([u.clone(), vec![0.0, 0.0, 1.0, 1.0]]),
        &p,
        None,
    );
    assert_eq!(bits(&s.knots[0]), bits(&u));
    assert!(near(point(&r, [0.3, 0.0]), [3.0, 0.0, 0.9], TOL));
    assert!(near(point(&r, [0.6, 1.0]), [6.0, 5.0, 3.6], TOL));
    assert!(
        s.facts.creases.is_empty(),
        "a single knot of a quadratic is no crease"
    );
}

/// R1: a quarter cylinder of radius 10 and height 20 (degree 2 × 1, weights 1, √½, 1): area
/// 100π = 314.159265 mm², S(0.5, v) = (5√2, 5√2, 20v), the outward normal (√½, √½, 0); the
/// record is the products x·w bit for bit.
#[test]
fn a_rational_quarter_cylinder_is_exact() {
    let h = FRAC_1_SQRT_2;
    let p = net(&[
        &[[10.0, 0.0, 0.0], [10.0, 0.0, 20.0]],
        &[[10.0, 10.0, 0.0], [10.0, 10.0, 20.0]],
        &[[0.0, 10.0, 0.0], [0.0, 10.0, 20.0]],
    ]);
    let w = vec![vec![1.0, 1.0], vec![h, h], vec![1.0, 1.0]];
    let (r, s) = built([2, 1], None, &p, Some(&w));
    assert!(s.rational);
    assert!((area(&r) - 100.0 * PI).abs() < 1e-4, "{}", area(&r));
    assert!(near(
        point(&r, [0.5, 0.25]),
        [10.0 * h, 10.0 * h, 5.0],
        1e-9
    ));
    assert!(near(outward(&r, [0.5, 0.5]), [h, h, 0.0], 1e-9));
    let Surface::RationalSpline { homogeneous, .. } = &r.faces[0].surface else {
        panic!("rational")
    };
    for (i, row) in homogeneous.iter().enumerate() {
        for (j, c) in row.iter().enumerate() {
            let (q, wt) = (p[i][j], w[i][j]);
            assert_eq!(
                bits(c),
                bits(&[q[0] * wt, q[1] * wt, q[2] * wt, wt]),
                "({i}, {j})"
            );
        }
    }
}

/// R2: a sphere octant of radius 10 (rows of the equator's quarter circle, at 45° and at the
/// pole, weights wᵢwⱼ): area 50π = 157.079633 mm², S(0.5, 0.5) = (5, 5, 5√2). u runs from the
/// equator to the pole and v round the equator, so ∂S/∂u × ∂S/∂v points into the sphere: the
/// face's normal there is minus the point over 10 (for P = r(cos φ cos θ, cos φ sin θ, sin φ),
/// ∂P/∂φ × ∂P/∂θ = −r cos φ · P). Its last u row is one point, so that side is a pole with no
/// edge: three edges, three vertices.
#[test]
fn a_sphere_octant_has_a_pole_and_no_edge_there() {
    let (r0, h) = (10.0, FRAC_1_SQRT_2);
    let p = net(&[
        &[[r0, 0.0, 0.0], [r0, r0, 0.0], [0.0, r0, 0.0]],
        &[[r0, 0.0, r0], [r0, r0, r0], [0.0, r0, r0]],
        &[[0.0, 0.0, r0], [0.0, 0.0, r0], [0.0, 0.0, r0]],
    ]);
    let wi = [1.0, h, 1.0];
    let w: Vec<Vec<f64>> = wi
        .iter()
        .map(|a| wi.iter().map(|b| a * b).collect())
        .collect();
    let (r, s) = built([2, 2], None, &p, Some(&w));
    assert_eq!(s.facts.poles, vec![Side::UMax]);
    assert_eq!((s.facts.edges, s.facts.vertices), (3, 3));
    assert!((area(&r) - 50.0 * PI).abs() < 1e-4, "{}", area(&r));
    let at = [5.0, 5.0, 10.0 * h];
    assert!(near(point(&r, [0.5, 0.5]), at, 1e-9));
    assert!(near(
        outward(&r, [0.5, 0.5]),
        [-at[0] / r0, -at[1] / r0, -at[2] / r0],
        1e-9
    ));
}

/// M6: a degree-1 net with an interior knot of multiplicity 1 (= its degree) is creased there,
/// and the crease is allowed: the sheet is made and the crease reported.
#[test]
fn a_crease_is_built_and_reported() {
    let p = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 4.0, 0.0]],
        &[[5.0, 0.0, 0.0], [5.0, 4.0, 0.0]],
        &[[5.0, 0.0, 5.0], [5.0, 4.0, 5.0]],
    ]);
    let (r, s) = built(
        [1, 1],
        Some([vec![0.0, 0.0, 0.5, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]]),
        &p,
        None,
    );
    assert_eq!(
        s.facts.creases,
        vec![Crease {
            direction: 0,
            value: 0.5,
            multiplicity: 1
        }]
    );
    assert!((area(&r) - 40.0).abs() < 1e-6);
    // the body check finds the crease (allowed): a check that dropped kink findings would say 0
    assert!(s.facts.kink_findings > 0, "{:?}", s.facts);
}

/// M7: a cubic on uniform knots 0…7 is clamped to its domain [3, 4] by knot insertion: the face's net is
/// the Bézier net of that span, B0 = (P0 + 4P1 + P2)/6, B1 = (2P1 + P2)/3, B2 = (P1 + 2P2)/3,
/// B3 = (P1 + 4P2 + P3)/6, and the reply says the knots were clamped.
#[test]
fn unclamped_knots_are_clamped_to_the_same_surface() {
    let x = [0.0, 6.0, 12.0, 30.0];
    let z = [0.0, 6.0, -6.0, 12.0];
    let p: Vec<Vec<[f64; 3]>> = (0..4)
        .map(|i| vec![[x[i], 0.0, z[i]], [x[i], 10.0, z[i]]])
        .collect();
    let u: Vec<f64> = (0..8).map(f64::from).collect();
    let (r, s) = built([3, 1], Some([u, vec![0.0, 0.0, 1.0, 1.0]]), &p, None);
    assert_eq!(s.clamped_input, [true, false]);
    assert_eq!(s.knots[0], vec![3.0, 3.0, 3.0, 3.0, 4.0, 4.0, 4.0, 4.0]);
    let b = |a: [f64; 4]| {
        [
            a[0] * x[0] + a[1] * x[1] + a[2] * x[2] + a[3] * x[3],
            a[0] * z[0] + a[1] * z[1] + a[2] * z[2] + a[3] * z[3],
        ]
    };
    let want = [
        b([1.0 / 6.0, 4.0 / 6.0, 1.0 / 6.0, 0.0]),
        b([0.0, 2.0 / 3.0, 1.0 / 3.0, 0.0]),
        b([0.0, 1.0 / 3.0, 2.0 / 3.0, 0.0]),
        b([0.0, 1.0 / 6.0, 4.0 / 6.0, 1.0 / 6.0]),
    ];
    let Surface::Spline { points, .. } = &r.faces[0].surface else {
        panic!("a spline")
    };
    for (i, w) in want.iter().enumerate() {
        assert!(
            (points[i][0][0] - w[0]).abs() < 1e-12 && (points[i][0][2] - w[1]).abs() < 1e-12,
            "{i}: {:?} {w:?}",
            points[i][0]
        );
    }
}

/// M8: a full circle of radius 10 in nine points (knots with double interior knots), extruded
/// 20 along v: area 2π·10·20 = 1256.637061 mm², closed along u with one seam edge used twice:
/// three edges, two vertices.
#[test]
fn a_full_circle_net_closes_on_one_seam() {
    let h = FRAC_1_SQRT_2;
    let ring = [
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
        [-1.0, 1.0],
        [-1.0, 0.0],
        [-1.0, -1.0],
        [0.0, -1.0],
        [1.0, -1.0],
        [1.0, 0.0],
    ];
    let p: Vec<Vec<[f64; 3]>> = ring
        .iter()
        .map(|[a, b]| vec![[10.0 * a, 10.0 * b, 0.0], [10.0 * a, 10.0 * b, 20.0]])
        .collect();
    let w: Vec<Vec<f64>> = (0..9)
        .map(|i| {
            if i % 2 == 0 {
                vec![1.0, 1.0]
            } else {
                vec![h, h]
            }
        })
        .collect();
    let u = vec![
        0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
    ];
    let (r, s) = built([2, 1], Some([u, vec![0.0, 0.0, 1.0, 1.0]]), &p, Some(&w));
    assert_eq!(s.facts.closed, [true, false]);
    assert_eq!((s.facts.edges, s.facts.vertices), (3, 2));
    assert!((area(&r) - 400.0 * PI).abs() < 1e-3, "{}", area(&r));
}

/// M10: a bilinear net whose last u row is one point is the triangle (0,0,0), (10,0,0),
/// (0,10,0): area 50, a pole at `u_max`, three edges, three vertices.
#[test]
fn a_collapsed_row_is_a_pole() {
    let p = net(&[
        &[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        &[[0.0, 10.0, 0.0], [0.0, 10.0, 0.0]],
    ]);
    let (r, s) = built([1, 1], None, &p, None);
    assert_eq!(s.facts.poles, vec![Side::UMax]);
    assert_eq!((s.facts.edges, s.facts.vertices), (3, 3));
    assert!((area(&r) - 50.0).abs() < 1e-6);
}

/// M11–M16: every refusal by its code, before anything is made of the net where it can be.
#[test]
fn refusals_have_their_codes() {
    let square = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        &[[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]],
    ]);
    let k = || vec![0.0, 0.0, 1.0, 1.0];
    // 257 × 256 = 65 792 points, past 65 536
    let big: Vec<Vec<[f64; 3]>> = (0..257)
        .map(|i| {
            (0..256)
                .map(|j| [f64::from(i), f64::from(j), 0.0])
                .collect()
        })
        .collect();
    assert_eq!(refused([1, 1], None, &big, None), "too_many_points");
    let long: Vec<Vec<[f64; 3]>> = (0..=MAX_LINE_POINTS)
        .map(|i| vec![[i as f64, 0.0, 0.0], [i as f64, 1.0, 0.0]])
        .collect();
    assert_eq!(refused([1, 1], None, &long, None), "too_many_points");
    assert_eq!(refused([2, 1], None, &square, None), "count");
    assert_eq!(refused([0, 1], None, &square, None), "degree");
    assert_eq!(refused([17, 1], None, &square, None), "degree");
    assert_eq!(
        refused([1, 1], Some([vec![0.0, 1.0, 1.0], k()]), &square, None),
        "knot_count"
    );
    assert_eq!(
        refused([1, 1], Some([vec![0.0, 1.0, 0.5, 1.0], k()]), &square, None),
        "knots"
    );
    assert_eq!(
        refused([1, 1], Some([vec![0.0; 4], k()]), &square, None),
        "empty_domain"
    );
    let mut far = square.clone();
    far[1][1][2] = 1e10;
    assert_eq!(refused([1, 1], None, &far, None), "point");
    let mut nan = square.clone();
    nan[0][1][0] = f64::NAN;
    assert_eq!(refused([1, 1], None, &nan, None), "point");
    assert_eq!(
        refused(
            [1, 1],
            None,
            &square,
            Some(&[vec![1.0, 1.0], vec![1.0, 0.0]])
        ),
        "weight"
    );
    assert_eq!(
        refused([1, 1], None, &square, Some(&[vec![1.0, 1.0]])),
        "ragged"
    );
    let ragged = net(&[&[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]], &[[10.0, 0.0, 0.0]]]);
    assert_eq!(refused([1, 1], None, &ragged, None), "ragged");
    let three = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 4.0, 0.0]],
        &[[5.0, 0.0, 0.0], [5.0, 4.0, 0.0]],
        &[[9.0, 0.0, 0.0], [9.0, 4.0, 0.0]],
    ]);
    assert_eq!(
        refused(
            [1, 1],
            Some([vec![0.0, 0.0, 0.5, 0.5 + 1e-14, 1.0], k()]),
            &three,
            None
        ),
        "knots_too_close"
    );
    let four = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 4.0, 0.0]],
        &[[3.0, 0.0, 0.0], [3.0, 4.0, 0.0]],
        &[[6.0, 0.0, 0.0], [6.0, 4.0, 0.0]],
        &[[9.0, 0.0, 0.0], [9.0, 4.0, 0.0]],
    ]);
    assert_eq!(
        refused(
            [1, 1],
            Some([vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0], k()]),
            &four,
            None
        ),
        "split_knot"
    );
    // every point on one line: no area
    let line = net(&[
        &[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]],
        &[[10.0, 0.0, 0.0], [15.0, 0.0, 0.0]],
    ]);
    assert_eq!(refused([1, 1], None, &line, None), "degenerate");
    // the middle u row one point: the net collapses inside the surface
    let pinched = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        &[[5.0, 5.0, 0.0], [5.0, 5.0, 0.0]],
        &[[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]],
    ]);
    assert_eq!(refused([1, 1], None, &pinched, None), "internal_pole");
}

/// M17, I4: a sheet's net read back (`face_surface_net`) and given again makes the same record:
/// a polynomial net bit for bit at once.
#[test]
fn a_net_read_back_makes_the_same_record() {
    let p: Vec<Vec<[f64; 3]>> = (0..5)
        .map(|i| {
            (0..4)
                .map(|j| {
                    [
                        1.1 * f64::from(i),
                        0.7 * f64::from(j),
                        0.3 / (1.0 + f64::from(i * j)),
                    ]
                })
                .collect()
        })
        .collect();
    let u = vec![0.0, 0.0, 0.0, 0.2, 0.7, 1.0, 1.0, 1.0];
    let (r, _) = built(
        [2, 3],
        Some([u, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]]),
        &p,
        None,
    );
    let read = face_surface_net(&r, 0, MAX_NET_POINTS).unwrap();
    let rows: Vec<Vec<[f64; 3]>> = read
        .net
        .points
        .chunks(read.net.cols)
        .map(<[_]>::to_vec)
        .collect();
    let (again, _) = built(read.net.degree, Some(read.net.knots.clone()), &rows, None);
    assert_eq!(again.faces[0].surface, r.faces[0].surface);
}

/// Q8, the exactness claim's open case: a rational coefficient that rounds onto a power of two
/// (here x·w onto 128) can come back one step lower after its first read (the kernel's
/// Euclidean net divides by the weight); that value is no power of two, so the next round trip
/// gives it again, bit for bit. Each round trip gives back the whole net as `model.control_net`
/// reads it (every point and weight, its knots) and builds again from that: every other
/// coefficient comes back as it was the first time.
#[test]
fn a_rational_round_trip_is_exact_but_on_a_power_of_two_once() {
    let (x, w) = (13.620532604247336_f64, 9.397576711507254_f64);
    let p = net(&[
        &[[x, 0.0, 0.0], [0.0, 10.0, 0.0]],
        &[[10.0, 0.0, 0.0], [10.0, 10.0, 3.0]],
    ]);
    let weights = vec![vec![w, 1.5], vec![0.75, 1.0]];
    let homogeneous = |r: &Record| -> Vec<Vec<[f64; 4]>> {
        let Surface::RationalSpline { homogeneous, .. } = &r.faces[0].surface else {
            panic!("rational")
        };
        homogeneous.clone()
    };
    let again = |r: &Record| -> Record {
        let read = face_surface_net(r, 0, MAX_NET_POINTS).unwrap().net;
        let rows: Vec<Vec<[f64; 3]>> = read.points.chunks(read.cols).map(<[_]>::to_vec).collect();
        let weights: Vec<Vec<f64>> = read.weights.chunks(read.cols).map(<[_]>::to_vec).collect();
        built(read.degree, Some(read.knots.clone()), &rows, Some(&weights)).0
    };
    let (r1, _) = built([1, 1], None, &p, Some(&weights));
    assert_eq!(homogeneous(&r1)[0][0][0], 128.0);
    let r2 = again(&r1);
    assert_eq!(
        homogeneous(&r2)[0][0][0].to_bits(),
        128.0_f64.to_bits() - 1,
        "one step below 128"
    );
    let r3 = again(&r2);
    let all_bits = |h: &[Vec<[f64; 4]>]| {
        h.iter()
            .flatten()
            .flat_map(|c| bits(c))
            .collect::<Vec<u64>>()
    };
    assert_eq!(
        all_bits(&homogeneous(&r3)),
        all_bits(&homogeneous(&r2)),
        "a fixed point after one round trip"
    );
    let (a, b) = (homogeneous(&r1), homogeneous(&r2));
    for (i, (ra, rb)) in a.iter().zip(&b).enumerate() {
        for (j, (ca, cb)) in ra.iter().zip(rb).enumerate() {
            if (i, j) == (0, 0) {
                assert_eq!(bits(&ca[1..]), bits(&cb[1..]), "(0, 0)'s y, z and w");
            } else {
                assert_eq!(bits(ca), bits(cb), "({i}, {j})");
            }
        }
    }
}

/// Fable finding 1: knots the kernel's constructors would move are refused rather than built on
/// other knots, by the kernel's own rule (closer than its parameter tolerance, 1.2e-8); knots
/// 2e-8 apart are kept, and the face built on them has the knots given bit for bit.
#[test]
fn knots_the_kernel_would_move_are_refused_and_kept_knots_are_the_faces() {
    let three = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 4.0, 0.0]],
        &[[5.0, 0.0, 0.0], [5.0, 4.0, 0.0]],
        &[[9.0, 0.0, 0.0], [9.0, 4.0, 0.0]],
    ]);
    let k = || vec![0.0, 0.0, 1.0, 1.0];
    assert_eq!(
        refused(
            [1, 1],
            Some([vec![0.0, 0.0, 0.5, 0.5 + 1e-9, 1.0], k()]),
            &three,
            None
        ),
        "knots_too_close"
    );
    let four = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 4.0, 0.0]],
        &[[3.0, 0.0, 0.0], [3.0, 4.0, 0.0]],
        &[[6.0, 0.0, 0.0], [6.0, 4.0, 0.0]],
        &[[9.0, 0.0, 0.0], [9.0, 4.0, 0.0]],
    ]);
    let given = vec![0.0, 0.0, 0.5, 0.5 + 2e-8, 1.0, 1.0];
    let (r, s) = built([1, 1], Some([given.clone(), k()]), &four, None);
    assert_eq!(bits(&s.knots[0]), bits(&given));
    let Surface::Spline { u_knots, .. } = &r.faces[0].surface else {
        panic!("polynomial")
    };
    assert_eq!(bits(u_knots), bits(&given));
}

/// Fable finding 4: a record surface given straight to `sheet_from_surface` meets the same
/// checks as a net: unclamped knots, a point past the coordinate bound and knots the kernel
/// would move are each refused by their code, nothing built.
#[test]
fn a_record_surface_is_checked_before_it_is_built() {
    let square = |u_knots: Vec<f64>, far: f64| Surface::Spline {
        u_knots,
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: net(&[
            &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            &[[far, 0.0, 0.0], [10.0, 10.0, 0.0]],
        ]),
    };
    let code = |s: &Surface| sheet_from_surface(s).map(|_| ()).unwrap_err().code();
    assert_eq!(code(&square(vec![0.0, 0.5, 1.0, 1.5], 10.0)), "knots");
    assert_eq!(code(&square(vec![0.0, 0.0, 1.0, 1.0], 2e9)), "point");
    assert_eq!(code(&square(vec![0.0, 0.0, 1.0, 1.0], f64::NAN)), "point");
    let rational = Surface::RationalSpline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        homogeneous: vec![
            vec![[0.0, 0.0, 0.0, 1.0], [0.0, 10.0, 0.0, 1.0]],
            vec![[10.0, 0.0, 0.0, 0.0], [10.0, 10.0, 0.0, 1.0]],
        ],
    };
    assert_eq!(code(&rational), "weight");
    let ragged = Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![vec![[0.0; 3], [0.0, 10.0, 0.0]], vec![[10.0, 0.0, 0.0]]],
    };
    assert_eq!(code(&ragged), "ragged");
}

/// M14: a net that doubles back on itself (its u rows go out 10 mm and come back, turning by
/// nearly 180°) is refused by the body check's monotone-net test (B-spline surface test 5) as
/// `invalid_sheet`: the body check catches a net folded this sharply, not every surface that
/// crosses itself (solidcraft#32924's known limit).
#[test]
fn a_net_that_doubles_back_is_refused_by_the_body_check() {
    let folded = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        &[[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]],
        &[[0.0, 0.0, 1.0], [0.0, 10.0, 1.0]],
    ]);
    assert_eq!(refused([2, 1], None, &folded, None), "invalid_sheet");
}

/// #13619: any B-spline surface of the record becomes a one-face sheet on its whole box; another
/// surface is refused by its code.
#[test]
fn a_record_surface_becomes_a_sheet() {
    let surface = Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: net(&[
            &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            &[[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]],
        ]),
    };
    let (r, facts) = sheet_from_surface(&surface).unwrap();
    assert_eq!(r.faces.len(), 1);
    assert_eq!(r.faces[0].surface, surface);
    assert_eq!(facts.edges, 4);
    let plane = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    assert_eq!(sheet_from_surface(&plane).unwrap_err().code(), "not_spline");
}

/// A box far longer one way than the other (u over [0, 0.01], v over [0, 100000]) still has its
/// four sides told apart: each edge's side is read from its pcurve on the record, not from a
/// tolerance scaled by the longer range (`CodeRabbit` on solidcraft#32946). No pole, four edges.
#[test]
fn a_long_thin_box_has_four_sides_and_no_pole() {
    let p = net(&[
        &[[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        &[[10.0, 0.0, 0.0], [10.0, 10.0, 0.0]],
    ]);
    let (r, s) = built(
        [1, 1],
        Some([vec![0.0, 0.0, 0.01, 0.01], vec![0.0, 0.0, 1e5, 1e5]]),
        &p,
        None,
    );
    assert_eq!(s.facts.poles, Vec::<Side>::new());
    assert_eq!(s.facts.closed, [false, false]);
    assert_eq!((s.facts.edges, s.facts.vertices), (4, 4));
    assert!((area(&r) - 100.0).abs() < 1e-9, "{}", area(&r));
}

#[test]
fn short_unit_speed_sides_retain_their_tangents() {
    crate::make_box([0.; 3], [10., 10., 1e-8]).unwrap();
    let side = 3e-5;
    let (r, _) = sheet_from_surface(&rectangle(0., side, side, side, side)).unwrap();
    assert!(near(outward(&r, [side / 2.; 2]), [0., 0., 1.], TOL));
}

#[test]
fn intersect_and_imprint_across_long_intervals() {
    for span in [1., 2e6, LONG] {
        let (r, _) = sheet_from_surface(&rectangle(0., span, span, 4., 7.)).unwrap();
        let sheet = || Body::from_record(&r, false).unwrap().0;
        let tool = || crate::make_box([1., -1., -1.], [1., 9., 2.]).unwrap();
        // Two parallel cuts at x = 1 and x = 2 leave a 1 by 7 strip.
        let cut = crate::boolean::boolean(sheet(), tool(), crate::BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        assert!((cut.area(1e-8).unwrap() - 7.0).abs() < 1e-8);
        let (imprint, changed) = crate::boolean::imprint(sheet(), tool()).unwrap();
        assert!(changed);
        assert_eq!(imprint.to_record().unwrap().0.faces.len(), 3);
        assert!((imprint.area(1e-8).unwrap() - 28.0).abs() < 1e-8);
    }
}

#[test]
fn a_thickened_octant_keeps_its_volume_on_long_intervals() {
    // Two rational quarter turns, with u around Z and v towards the pole.
    let h = FRAC_1_SQRT_2;
    let weights = [1., h, 1.].map(|a| vec![a, a * h, a]);
    let quarter = [(1., 0.), (1., 1.), (0., 1.)];
    let points = quarter.map(|(x, y)| {
        quarter
            .map(|(a, b)| [5. * a * x, 5. * a * y, 5. * b])
            .to_vec()
    });
    let knots = vec![0., 0., 0., LONG, LONG, LONG];
    let (r, _) = built(
        [2, 2],
        Some([knots.clone(), knots]),
        &points,
        Some(&weights),
    );
    let b = Body::from_record(&r, false).unwrap().0;
    crate::thicken(&b, 0.5, false).unwrap();
    let volume = b.volume(1e-7).unwrap();
    // One eighth of the shell between radii 5 and 11/2.
    let expected = 331.0 * PI / 48.0;
    assert!((volume - expected).abs() < expected * 1e-7, "{volume}");
}

#[test]
fn knot_insertion_preserves_the_cone_tip_normal_and_offset() {
    use solidcore::geom::vector2d::Point2;
    use solidcore::nurbs::knots::Side as KnotSide;
    use solidcore::nurbs::math::{CPoint, NOW};
    use solidcore::nurbs::srf_basic::{Direction, Surface as Net};
    use solidcore::nurbs::srf_tool::p1::insert_knots;

    // Quadratic profile with ends on a radius 1000 circle at angles
    // 0, 0.51, 1.139 and 1.7 radians and controls at the tangent crossings.
    let apex = CPoint::new(69300.7, 81900.3, 57450., NOW);
    let rows = [
        (70300., 81900.),
        (70300., 82160.67477164656),
        (70172.74450764575, 82388.1772468829),
        (70013.9421847478, 82672.07793253659),
        (69718.5029285058, 82808.21544736481),
        (69456.84992041855, 82928.78436133185),
        (69171.15550570448, 82891.66481045246),
    ]
    .map(|(x, y)| vec![CPoint::new(x, y, 56700., NOW), apex]);
    let knots = vec![0., 0., 0., 30., 30., 67., 67., 100., 100., 100.];
    let net = Net::new(rows.to_vec(), 2, 1, knots, vec![0., 0., 50., 50.]).unwrap();
    let (a, b) = (0.1234 * 100., (0.1234 + 1e-5) * 100.);
    let refined = insert_knots(&net, &[a, a, b, b], Direction::U).unwrap();
    let cone = KernelSurface::from(BSplineSurface::from_nurb(refined.clone(), false));
    let k = Kernel::default();
    // The normal is constant on a ruling, including its limit at the tip.
    for u in [a, (a + b) / 2., b] {
        let normal = |v| {
            let n = cone
                .evaluate_normal(&k, Point2::new(u, v), KnotSide::Left, KnotSide::Left)
                .unwrap();
            [n.x, n.y, n.z]
        };
        for v in [50., 50_f64.next_down(), 50. - 1e-10] {
            assert!(near(normal(v), normal(0.), 5e-9), "u = {u}, v = {v}");
        }
    }
    let surface = Surface::Spline {
        u_knots: refined.u_knots().to_vec(),
        v_knots: refined.v_knots().to_vec(),
        points: refined
            .rows()
            .map(|row| row.iter().map(|p| [p.x, p.y, p.z]).collect())
            .collect(),
    };
    let (record, _) = sheet_from_surface(&surface).unwrap();
    let body = Body::from_record(&record, false).unwrap().0;
    crate::offset_sheet(&body, 20.).unwrap();
    assert!(body.check(crate::CheckLevel::All).unwrap().is_valid());
}

#[test]
fn extract_patch_preserves_the_cone_tip_normal_and_offset() {
    use solidcore::geom::vector2d::Point2;
    use solidcore::nurbs::geom::Rectangle;
    use solidcore::nurbs::knots::Side as KnotSide;
    use solidcore::nurbs::math::{CPoint, NOW};
    use solidcore::nurbs::srf_basic::{Direction, Surface as Net};
    use solidcore::nurbs::srf_tool::p1::{extract_patch, insert_knots};

    // Quadratic profile on a radius 1000 circle (angles 0, 0.51, 1.139, 1.7).
    let apex = CPoint::new(770.7, 910.3, 1380., NOW);
    let rows = [
        (1770., 910.),
        (1770., 1170.674771646561),
        (1642.7445076457511, 1398.1772468829076),
        (1483.9421847477865, 1682.0779325365927),
        (1188.5029285058004, 1818.2154473648138),
        (926.8499204185445, 1938.7843613318576),
        (641.1555057044753, 1901.6648104524686),
    ]
    .map(|(x, y)| vec![CPoint::new(x, y, 630., NOW), apex]);
    let knots = vec![0., 0., 0., 300., 300., 670., 670., 1000., 1000., 1000.];
    let net = Net::new(rows.to_vec(), 2, 1, knots, vec![0., 0., 50., 50.]).unwrap();
    let (a, b) = (0.1234 * 1000., (0.1234 + 1e-5) * 1000.);
    let refined = insert_knots(&net, &[a, a, b, b], Direction::U).unwrap();
    let trimmed = extract_patch(&refined, Rectangle::new(30., 903., 0., 50.)).unwrap();
    assert_ne!(
        trimmed.cpt(0, trimmed.m()).unwrap(),
        trimmed.cpt(trimmed.n(), trimmed.m()).unwrap(),
    );
    let cone = KernelSurface::from(BSplineSurface::from_nurb(trimmed.clone(), false));
    let k = Kernel::default();
    for u in [a, (a + b) / 2., b] {
        let normal = |v| {
            let n = cone
                .evaluate_normal(&k, Point2::new(u, v), KnotSide::Left, KnotSide::Left)
                .unwrap();
            [n.x, n.y, n.z]
        };
        for v in [50., 50_f64.next_down()] {
            assert!(near(normal(v), normal(0.), 5e-9), "u = {u}, v = {v}");
        }
    }
    let surface = Surface::Spline {
        u_knots: trimmed.u_knots().to_vec(),
        v_knots: trimmed.v_knots().to_vec(),
        points: trimmed
            .rows()
            .map(|row| row.iter().map(|p| [p.x, p.y, p.z]).collect())
            .collect(),
    };
    let (record, _) = sheet_from_surface(&surface).unwrap();
    let body = Body::from_record(&record, false).unwrap().0;
    crate::offset_sheet(&body, 20.).unwrap();
    assert!(body.check(crate::CheckLevel::All).unwrap().is_valid());
}
