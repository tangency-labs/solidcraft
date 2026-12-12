//! Test-only surfaces for the certified development class: developable B-splines with closed
//! forms (cones, a cylinder over an ellipse, a tangent developable), and surfaces that do not
//! lie flat (a sphere patch, a saddle, a roof with a crease).
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart. No recursion.

use crate::eval::Surface;
use crate::math::det;

/// `1/√2`: the weight of a conic's middle control point (a quarter circle).
pub(crate) const W: f64 = core::f64::consts::FRAC_1_SQRT_2;

/// Quarter-circle knots of a degree-2 span: three controls, one span.
const QUARTER: [f64; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

/// The homogeneous controls of a quarter circle `p0 → p1 → p2` (weights 1, `W`, 1).
pub(crate) fn conic(p0: [f64; 3], p1: [f64; 3], p2: [f64; 3]) -> [[f64; 4]; 3] {
    [
        [p0[0], p0[1], p0[2], 1.0],
        [p1[0] * W, p1[1] * W, p1[2] * W, W],
        [p2[0], p2[1], p2[2], 1.0],
    ]
}

/// The net of a ruling between two rows of controls: column `i` holds `row0[i]` at v = 0 and
/// `row1[i]` at v = 1.
fn ruled_net(row0: &[[f64; 4]], row1: &[[f64; 4]]) -> Vec<Vec<[f64; 4]>> {
    row0.iter()
        .zip(row1.iter())
        .map(|(a, b)| vec![*a, *b])
        .collect()
}

/// A rational B-spline surface with the given knots and homogeneous net.
fn rational(u_knots: Vec<f64>, v_knots: Vec<f64>, homogeneous: Vec<Vec<[f64; 4]>>) -> Surface {
    Surface::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    }
}

/// The right circular cone of radius 1 at the origin and half angle 0.4, as a ruled rational
/// surface over the quarter's knots (its net is the quarter's conic in u and the two rulings'
/// ends in v).
fn right_cone_net() -> Vec<Vec<[f64; 4]>> {
    let r0 = 1.0;
    let r1 = 1.0 + 2.0 * det::tan(0.4);
    ruled_net(
        &conic([r0, 0.0, 0.0], [r0, r0, 0.0], [0.0, r0, 0.0]),
        &conic([r1, 0.0, 2.0], [r1, r1, 2.0], [0.0, r1, 2.0]),
    )
}

/// The right circular cone of radius 1 and half angle 0.4 over a quarter turn.
pub(crate) fn right_cone() -> Surface {
    rational(QUARTER.to_vec(), vec![0.0, 0.0, 1.0, 1.0], right_cone_net())
}

/// One row of the half turn at radius `r` and height `z`: the quarter's three controls, then the
/// second quarter's middle (weight `W`) and end.
fn half_row(r: f64, z: f64) -> [[f64; 4]; 5] {
    let c = conic([r, 0.0, z], [r, r, z], [0.0, r, z]);
    [
        c[0],
        c[1],
        c[2],
        [-r * W, r * W, z * W, W],
        [-r, 0.0, z, 1.0],
    ]
}

/// The right circular cone over a half turn (u knots of two spans).
pub(crate) fn half_cone() -> Surface {
    let r0 = 1.0;
    let r1 = 1.0 + 2.0 * det::tan(0.4);
    rational(
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        vec![0.0, 0.0, 1.0, 1.0],
        ruled_net(&half_row(r0, 0.0), &half_row(r1, 2.0)),
    )
}

/// The right circular cone of [`right_cone`], every control moved by (1000, 2000, -500).
pub(crate) fn moved_cone() -> Surface {
    let net = right_cone_net()
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|h| {
                    [
                        h[0] + 1000.0 * h[3],
                        h[1] + 2000.0 * h[3],
                        h[2] - 500.0 * h[3],
                        h[3],
                    ]
                })
                .collect()
        })
        .collect();
    rational(QUARTER.to_vec(), vec![0.0, 0.0, 1.0, 1.0], net)
}

/// An oblique cone: the base circle of radius 2 at height 0 and an apex at (1.5, 0, 4), the
/// second row half way from the base circle to the apex.
pub(crate) fn oblique_cone() -> Surface {
    let row0 = conic([2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0]);
    let row1: Vec<[f64; 4]> = row0
        .iter()
        .map(|&[h0, h1, h2, w]| {
            [
                0.5 * h0 + 0.5 * w * 1.5,
                0.5 * h1,
                0.5 * h2 + 0.5 * w * 4.0,
                w,
            ]
        })
        .collect();
    rational(
        QUARTER.to_vec(),
        vec![0.0, 0.0, 1.0, 1.0],
        ruled_net(&row0, &row1),
    )
}

/// A right circular cylinder over an ellipse (semi-axes 3 and 2), as a ruled rational surface
/// of height 5.
pub(crate) fn elliptic_cylinder() -> Surface {
    rational(
        QUARTER.to_vec(),
        vec![0.0, 0.0, 1.0, 1.0],
        ruled_net(
            &conic([3.0, 0.0, 0.0], [3.0, 2.0, 0.0], [0.0, 2.0, 0.0]),
            &conic([3.0, 0.0, 5.0], [3.0, 2.0, 5.0], [0.0, 2.0, 5.0]),
        ),
    )
}

/// The Bézier controls of the tangent developable's cubic `c(u) + l c'(u)`, `c = (u, u², 2u³/3)`.
fn tangent_bezier(l: f64) -> [[f64; 3]; 4] {
    let ax = [l, 1.0, 0.0, 0.0];
    let ay = [0.0, 2.0 * l, 1.0, 0.0];
    let az = [0.0, 0.0, 2.0 * l, 2.0 / 3.0];
    let bez = |a: [f64; 4]| {
        [
            a[0],
            a[0] + a[1] / 3.0,
            a[0] + 2.0 * a[1] / 3.0 + a[2] / 3.0,
            a[0] + a[1] + a[2] + a[3],
        ]
    };
    let [x0, x1, x2, x3] = bez(ax);
    let [y0, y1, y2, y3] = bez(ay);
    let [z0, z1, z2, z3] = bez(az);
    [[x0, y0, z0], [x1, y1, z1], [x2, y2, z2], [x3, y3, z3]]
}

/// The tangent developable `c(u) + l c'(u)` of the twisted cubic `c = (u, u², 2u³/3)` for two
/// rulings `l0` and `l1` (a cubic Bézier surface in u, linear in v).
pub(crate) fn tangent_developable(l0: f64, l1: f64) -> Surface {
    let c0 = tangent_bezier(l0);
    let c1 = tangent_bezier(l1);
    Surface::Spline {
        u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: c0
            .iter()
            .zip(c1.iter())
            .map(|(a, b)| vec![*a, *b])
            .collect(),
    }
}

/// A sphere of radius 2, one octant, as a rational quadratic patch with knots on the quarter.
pub(crate) fn sphere_octant() -> Surface {
    let l = [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let ws = [1.0, W, 1.0];
    let net = l
        .iter()
        .zip(ws.iter())
        .map(|(&li, &wi)| {
            l.iter()
                .zip(ws.iter())
                .map(|(&lj, &wj)| {
                    let w = wi * wj;
                    [
                        2.0 * lj.0 * li.0 * w,
                        2.0 * lj.0 * li.1 * w,
                        2.0 * lj.1 * w,
                        w,
                    ]
                })
                .collect()
        })
        .collect();
    rational(QUARTER.to_vec(), QUARTER.to_vec(), net)
}

/// The bilinear saddle `z = u v` over the unit square.
pub(crate) fn saddle() -> Surface {
    Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [1.0, 1.0, 1.0]],
        ],
    }
}

/// A roof: two planes meeting along the knot line u = 1 at an angle.
pub(crate) fn roof() -> Surface {
    Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[1.0, 0.0, 1.0], [1.0, 1.0, 1.0]],
            vec![[2.0, 0.0, 0.0], [2.0, 1.0, 0.0]],
        ],
    }
}

/// The half cone of [`half_cone`] with its v range cut at 0.5 as well: the middle row of each
/// u control is the average of its two (the surface is linear in v, so the cut is exact). Its
/// knot lines u = 1 and v = 1/2 meet at (1, 1/2).
pub(crate) fn half_cone_cut_in_v() -> Surface {
    let r0 = 1.0;
    let r1 = 1.0 + 2.0 * det::tan(0.4);
    let (low, high) = (half_row(r0, 0.0), half_row(r1, 2.0));
    let net = low
        .iter()
        .zip(high.iter())
        .map(|(a, b)| {
            let mid = [
                0.5 * (a[0] + b[0]),
                0.5 * (a[1] + b[1]),
                0.5 * (a[2] + b[2]),
                0.5 * (a[3] + b[3]),
            ];
            vec![*a, mid, *b]
        })
        .collect();
    rational(
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        vec![0.0, 0.0, 0.5, 1.0, 1.0],
        net,
    )
}

/// A plane folded back on itself along u = 1: degree 1 in u, its two pieces the same plane z = 0
/// with opposite normals (u knots [0, 0, 1, 2, 2]).
pub(crate) fn folded_plane() -> Surface {
    Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        ],
    }
}

/// [`moved_cone`] moved a further (1e5, 0, 0), with one inner control bumped by 1e-6 along z
/// (times its weight): no longer a cone.
pub(crate) fn far_bumped_cone() -> Surface {
    let Surface::RationalSpline {
        u_knots,
        v_knots,
        mut homogeneous,
    } = moved_cone()
    else {
        unreachable!("moved_cone is rational")
    };
    for row in &mut homogeneous {
        for h in row.iter_mut() {
            h[0] += 1e5 * h[3];
        }
    }
    if let Some(h) = homogeneous.get_mut(1).and_then(|r| r.get_mut(1)) {
        h[2] += 1e-6 * h[3];
    }
    Surface::RationalSpline {
        u_knots,
        v_knots,
        homogeneous,
    }
}

/// A plane z = 0 whose right piece turns over along part of its knot line u = 1 (the review's net):
/// degree 1 in u, the right piece's normal along the line proportional to (v - 1/4), so it agrees
/// with the left piece's above v = 1/4, at the line's middle among them, and opposes it below.
pub(crate) fn partly_folded_plane() -> Surface {
    Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![
            vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            vec![[0.75, 0.0, 0.0], [1.75, 1.0, 0.0]],
        ],
    }
}

/// The double cover of the cone `z² = x² + y²`: `(u² − v², 2uv, u² + v²)` on `[−1, 1]²`, singular
/// at the origin only (a Bézier net of quadratics, one span each way).
pub(crate) fn double_cone_cover() -> Surface {
    let a = [1.0, -1.0, 1.0];
    let b = [-1.0, 0.0, 1.0];
    Surface::Spline {
        u_knots: vec![-1.0, -1.0, -1.0, 1.0, 1.0, 1.0],
        v_knots: vec![-1.0, -1.0, -1.0, 1.0, 1.0, 1.0],
        points: (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| [a[i] - a[j], 2.0 * b[i] * b[j], a[i] + a[j]])
                    .collect()
            })
            .collect(),
    }
}
