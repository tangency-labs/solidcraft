//! A flat region folded back onto its surface: the inverse of the development for the exact class.
//!
//! A flat point `p` of a chart placed by a rigid motion `M`, mirrored by `R (x, y) = (x, -y)` or
//! not (`p = M(R^m(chart))`, as [`crate::develop::tangent`]), folds to the chart's lift of
//! `param(R^m M⁻¹ p)` at the depth asked. A mirrored flat's loops wind the other way about the
//! surface's natural normal, so a folded face reverses them and is used against that normal. A plane's flat lies on one frame in space
//! ([`flat_frame`]). On a cylinder a flat line folds to a ruling when its angle span is within
//! the tolerance, and to a parallel when its height span is; any other line is a helix, an arc
//! is not a circle of the surface, and both belong to the certified fold, which this module
//! refuses ([`DevelopFailure::NoExactImage`]). A developable's offset has the same rulings, so
//! the fold at a depth is the same construction on the coaxial cylinder.
//!
//! Upstream: none (not in SMLib).
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §4-2
//! (isometries and developable surfaces); H. Pottmann, J. Wallner, *Computational Line
//! Geometry* (2001), §6.1 (a developable's offset has the same rulings); N. J. Higham,
//! *Accuracy and Stability of Numerical Algorithms* (2002), §3.1 (`γ_n`).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`FoldedEdge`]       | (none)   |
//! | [`FoldedFace`]       | (none)   |
//! | [`fold_point`]       | (none)   |
//! | [`flat_frame`]       | (none)   |
//! | [`fold_face`]        | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion.
#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing comparisons, kept as written

use crate::develop::chart::Chart;
use crate::develop::rigid::Rigid2;
use crate::develop::DevelopFailure;
use crate::eval::{Curve, Frame, Surface};
use crate::math::{Point2, Point3, Vec2, Vec3, TWO_PI};
use crate::nurbs::math::gamma;
use crate::prism::profile::Seg2;
use crate::{Result, SolidError};

const OP: &str = "develop::fold";

fn fail(failure: DevelopFailure) -> SolidError {
    SolidError::develop(OP, failure)
}

/// `R`: the mirror `(x, y) -> (x, -y)` when `mirrored`.
fn mirror(p: Point2, mirrored: bool) -> Point2 {
    if mirrored {
        Vec2::new(p.x, -p.y)
    } else {
        p
    }
}

/// One edge of a folded face: its curve, its interval on it, its two vertices (at the interval's
/// start and end), whether its loop runs along it, and the proved distance of the flat edge's fold from it.
#[derive(Clone, Debug, PartialEq)]
pub struct FoldedEdge {
    /// The edge's curve on the surface.
    pub curve: Curve,
    /// The edge's interval on `curve`.
    pub interval: [f64; 2],
    /// The vertex indices at the interval's start and end.
    pub vertices: [u32; 2],
    /// Whether the loop runs along the curve's direction.
    pub forward: bool,
    /// The proved distance of the flat edge's fold from `curve`.
    pub bound: f64,
}

/// A flat region folded onto its surface: the surface at the depth asked, the parameter box of
/// the loops, the vertices, the edges, each loop as indices into `edges`, in order (outer
/// counter-clockwise about the surface's natural normal), and the side the flat's `+z` folds to.
#[derive(Clone, Debug, PartialEq)]
pub struct FoldedFace {
    /// The surface at the depth asked.
    pub surface: Surface,
    /// The parameter box of the loops, `[[u min, u max], [v min, v max]]`.
    pub domain: [[f64; 2]; 2],
    /// The vertices.
    pub vertices: Vec<[f64; 3]>,
    /// The edges.
    pub edges: Vec<FoldedEdge>,
    /// Each loop as indices into `edges`, in order.
    pub loops: Vec<Vec<u32>>,
    /// Whether the flat's `+z` side folds to the surface's natural normal side (false for a
    /// mirrored flat: the face is used against its surface's normal).
    pub forward: bool,
}

/// The point of the surface `at` along its natural normal that the flat point `p` of `chart`,
/// placed by `placement` (`mirrored` or not), folds to.
///
/// # Errors
/// `NotFinite` for a non-finite input; the chart's refusals.
pub fn fold_point(
    chart: &Chart,
    placement: &Rigid2,
    mirrored: bool,
    p: Point2,
    at: f64,
) -> Result<Point3> {
    if !(p.x.is_finite() && p.y.is_finite() && at.is_finite()) {
        return Err(fail(DevelopFailure::NotFinite));
    }
    let uv = chart.param(mirror(placement.inverse().point(p), mirrored), 0.0)?;
    chart.lift(uv, at)
}

/// The frame in space that a plane's flat lies on at depth `at`: a segment of the flat is placed
/// by it exactly. A mirrored flat's frame has its normal against the plane's.
///
/// # Errors
/// `NotExactClass` unless the chart's surface is a plane; `NotFinite`.
pub fn flat_frame(chart: &Chart, placement: &Rigid2, mirrored: bool, at: f64) -> Result<Frame> {
    if !matches!(
        chart.surface(),
        Surface::Plane { .. } | Surface::PlaneThrough { .. }
    ) {
        return Err(fail(DevelopFailure::NotExactClass));
    }
    let o = fold_point(chart, placement, mirrored, Vec2::new(0.0, 0.0), at)?;
    let px = fold_point(chart, placement, mirrored, Vec2::new(1.0, 0.0), at)?;
    let py = fold_point(chart, placement, mirrored, Vec2::new(0.0, 1.0), at)?;
    // The chart is an isometry and the placement rigid: both differences are unit and square to rounding.
    Ok(Frame {
        origin: o.to_array(),
        x_axis: (px - o).to_array(),
        y_axis: (py - o).to_array(),
    })
}

/// The loops of a flat region (outer counter-clockwise in the flat) on a cylinder chart, placed by
/// `placement` and `mirrored` or not, folded onto the cylinder at depth `at`: each edge a ruling
/// or a parallel within half the `tolerance` (the convention of an exact pcurve), and each join
/// within half of it in space.
///
/// # Errors
/// `NotFinite`, `NoLoops`, `NeutralRadius`, `VertexGap`, `EdgeNoLength`; `NoExactImage` for a
/// surface that is no cylinder, a segment that is no line, a line that is neither ruling nor
/// parallel, or a region round the whole cylinder. A mirrored loop's edges are counted in its
/// reversed order.
pub fn fold_face(
    chart: &Chart,
    placement: &Rigid2,
    mirrored: bool,
    loops: &[Vec<Seg2>],
    at: f64,
    tolerance: f64,
) -> Result<FoldedFace> {
    if !(at.is_finite() && tolerance.is_finite() && tolerance > 0.0) {
        return Err(fail(DevelopFailure::NotFinite));
    }
    if loops.is_empty() || loops.iter().any(Vec::is_empty) {
        return Err(fail(DevelopFailure::NoLoops));
    }
    let Surface::Cylinder { frame, radius } = chart.surface() else {
        return Err(fail(DevelopFailure::NoExactImage));
    };
    let r_at = radius + at;
    if !(r_at > 0.0) {
        return Err(fail(DevelopFailure::NeutralRadius { radius: r_at }));
    }
    let x = Vec3::from_array(frame.x_axis);
    let y = Vec3::from_array(frame.y_axis);
    let z = x.cross(y);
    let o = Vec3::from_array(frame.origin);
    let inv = placement.inverse();
    // The chart's own segments; a mirrored flat's loops reversed, to wind as the unmirrored do.
    let chart_loops: Vec<Vec<Seg2>> = loops
        .iter()
        .map(|segs| {
            let to_chart = |s: &Seg2| {
                let Seg2::Line { a, b } = inv.seg(s) else {
                    return None;
                };
                let (a, b) = (mirror(a, mirrored), mirror(b, mirrored));
                Some(if mirrored {
                    Seg2::Line { a: b, b: a }
                } else {
                    Seg2::Line { a, b }
                })
            };
            let mapped: Option<Vec<Seg2>> = if mirrored {
                segs.iter().rev().map(to_chart).collect()
            } else {
                segs.iter().map(to_chart).collect()
            };
            mapped.ok_or_else(|| fail(DevelopFailure::NoExactImage))
        })
        .collect::<Result<_>>()?;
    let half = tolerance / 2.0;
    // `param`'s division, the difference, the product with `r_at` and the comparison's halving.
    let g = 1.0 + gamma(4);
    // A join's: `param`'s division, the difference, the product with `r_at`, the sum and the halving.
    let g_join = 1.0 + gamma(5);
    let no_image = || fail(DevelopFailure::NoExactImage);
    let index = |i: usize| u32::try_from(i).map_err(|_| fail(DevelopFailure::NotFinite));

    let mut vertices: Vec<[f64; 3]> = Vec::new();
    let mut edges: Vec<FoldedEdge> = Vec::new();
    let mut out_loops: Vec<Vec<u32>> = Vec::new();
    let (mut u_lo, mut u_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut v_lo, mut v_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (li, segs) in chart_loops.iter().enumerate() {
        let n = segs.len();
        let base = vertices.len();
        let mut list: Vec<u32> = Vec::new();
        for (i, seg) in segs.iter().enumerate() {
            let Seg2::Line { a, b } = *seg else {
                return Err(no_image());
            };
            let next = if i + 1 < n { i + 1 } else { 0 };
            let Some(Seg2::Line { a: a_next, .. }) = segs.get(next).copied() else {
                return Err(no_image());
            };
            let [ua, va] = chart.param(a, 0.0)?;
            let [ub, vb] = chart.param(b, 0.0)?;
            // The edge ends at `lift(b)`, the next starts at `lift(a_next)`: their distance on the
            // cylinder of `r_at` is at most the arc plus the height between them.
            let [un, vn] = chart.param(a_next, 0.0)?;
            let gap = (r_at * (ub - un).abs() + (vb - vn).abs()) * g_join;
            if !(gap <= half) {
                return Err(fail(DevelopFailure::VertexGap {
                    loop_index: li,
                    edge: next,
                    gap,
                }));
            }
            let (du, dv) = (ub - ua, vb - va);
            let start = chart.lift([ua, va], at)?;
            let end = chart.lift([ub, vb], at)?;
            vertices.push(start.to_array());
            u_lo = u_lo.min(ua);
            u_hi = u_hi.max(ua);
            v_lo = v_lo.min(va);
            v_hi = v_hi.max(va);
            let (s, e) = (index(base + i)?, index(base + next)?);
            let edge = if du == 0.0 && dv == 0.0 {
                return Err(fail(DevelopFailure::EdgeNoLength));
            } else if r_at * du.abs() * g <= half {
                FoldedEdge {
                    curve: Curve::Line {
                        start: start.to_array(),
                        end: end.to_array(),
                    },
                    interval: [0.0, 1.0],
                    vertices: [s, e],
                    forward: true,
                    bound: r_at * du.abs() * g,
                }
            } else if dv.abs() * g <= half && du.abs() < TWO_PI {
                let forward = ub > ua;
                FoldedEdge {
                    curve: Curve::Circle {
                        frame: Frame {
                            origin: (o + z * va).to_array(),
                            x_axis: frame.x_axis,
                            y_axis: frame.y_axis,
                        },
                        radius: r_at,
                    },
                    interval: [ua.min(ub), ua.max(ub)],
                    // A record edge's vertices stand at its interval's min and max.
                    vertices: if forward { [s, e] } else { [e, s] },
                    forward,
                    bound: dv.abs() * g,
                }
            } else {
                return Err(no_image());
            };
            list.push(index(edges.len())?);
            edges.push(edge);
        }
        out_loops.push(list);
    }
    if !((u_hi - u_lo) < TWO_PI) {
        return Err(no_image());
    }
    Ok(FoldedFace {
        surface: Surface::Cylinder {
            frame: frame.clone(),
            radius: r_at,
        },
        domain: [[u_lo, u_hi], [v_lo, v_hi]],
        vertices,
        edges,
        loops: out_loops,
        forward: !mirrored,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::develop::DevelopFailure;
    use crate::math::{Vec2, HALF_PI};
    use crate::prism::profile::Seg2;

    fn bend() -> Surface {
        Surface::Cylinder {
            frame: Frame {
                origin: [0.0, 20.0, 5.0],
                x_axis: [0.0, 0.0, -1.0],
                y_axis: [1.0, 0.0, 0.0],
            },
            radius: 5.0,
        }
    }
    fn rect(x1: f64, y1: f64) -> Vec<Seg2> {
        let p = [
            Vec2::new(0.0, 0.0),
            Vec2::new(x1, 0.0),
            Vec2::new(x1, y1),
            Vec2::new(0.0, y1),
        ];
        (0..4)
            .map(|i| Seg2::Line {
                a: p[i],
                b: p[(i + 1) % 4],
            })
            .collect()
    }
    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-12)
    }

    /// A flat rectangle of the neutral width folds onto a quarter cylinder: two parallels, two rulings.
    #[test]
    fn a_flat_rectangle_folds_onto_a_quarter_cylinder() {
        let chart = Chart::of(&bend(), 0.5).unwrap();
        let w = 5.5 * HALF_PI;
        let f = fold_face(
            &chart,
            &Rigid2::IDENTITY,
            false,
            &[rect(w, 20.0)],
            0.0,
            1e-6,
        )
        .unwrap();
        assert_eq!(f.surface, bend());
        let d = f.domain;
        assert!((d[0][0]).abs() <= 1e-12 && (d[0][1] - HALF_PI).abs() <= 1e-12);
        assert!((d[1][0]).abs() <= 1e-12 && (d[1][1] - 20.0).abs() <= 1e-12);
        assert_eq!(f.loops, vec![vec![0, 1, 2, 3]]);
        let want = [
            [0.0, 20.0, 0.0],
            [5.0, 20.0, 5.0],
            [5.0, 0.0, 5.0],
            [0.0, 0.0, 0.0],
        ];
        assert_eq!(f.vertices.len(), 4);
        for (v, w) in f.vertices.iter().zip(want) {
            assert!(near(*v, w), "{v:?} {w:?}");
        }
        let e = &f.edges;
        match &e[0].curve {
            Curve::Circle { radius, .. } => assert_eq!(*radius, 5.0),
            c => panic!("{c:?}"),
        }
        assert!(e[0].forward && e[0].vertices == [0, 1]);
        assert!(e[0].interval[0].abs() <= 1e-12 && (e[0].interval[1] - HALF_PI).abs() <= 1e-12);
        assert!(matches!(e[1].curve, Curve::Line { .. }) && e[1].vertices == [1, 2]);
        match &e[2].curve {
            Curve::Circle { frame, .. } => assert!(near(frame.origin, [0.0, 0.0, 5.0])),
            c => panic!("{c:?}"),
        }
        assert!(!e[2].forward && e[2].vertices == [3, 2]);
        assert!(matches!(e[3].curve, Curve::Line { .. }) && e[3].vertices == [3, 0]);
        assert!(e.iter().all(|e| e.bound <= 1e-12));
    }

    /// A fold at a depth lies on the coaxial cylinder of radius R + at; a depth to the axis is refused.
    #[test]
    fn a_fold_at_a_depth_is_the_coaxial_cylinder() {
        let chart = Chart::of(&bend(), 0.5).unwrap();
        let w = 5.5 * HALF_PI;
        let f = fold_face(
            &chart,
            &Rigid2::IDENTITY,
            false,
            &[rect(w, 20.0)],
            1.0,
            1e-6,
        )
        .unwrap();
        assert!(matches!(&f.surface, Surface::Cylinder { radius, .. } if *radius == 6.0));
        assert!(near(f.vertices[1], [6.0, 20.0, 5.0]));
        let e = fold_face(
            &chart,
            &Rigid2::IDENTITY,
            false,
            &[rect(w, 20.0)],
            -5.0,
            1e-6,
        )
        .unwrap_err();
        assert_eq!(
            e.develop_failure(),
            Some(&DevelopFailure::NeutralRadius { radius: 0.0 })
        );
    }

    /// A flat placed by a motion folds where the motion puts it.
    #[test]
    fn a_placed_flat_folds_where_its_placement_puts_it() {
        let chart = Chart::of(&bend(), 0.5).unwrap();
        let w = 5.5 * HALF_PI;
        let pl = Rigid2::shifted(Vec2::new(30.0, 0.0));
        let l: Vec<Seg2> = rect(w, 20.0).iter().map(|s| pl.seg(s)).collect();
        let f = fold_face(&chart, &pl, false, &[l], 0.0, 1e-6).unwrap();
        let want = [
            [0.0, 20.0, 0.0],
            [5.0, 20.0, 5.0],
            [5.0, 0.0, 5.0],
            [0.0, 0.0, 0.0],
        ];
        for (v, w) in f.vertices.iter().zip(want) {
            assert!(near(*v, w), "{v:?} {w:?}");
        }
        let p = fold_point(&chart, &pl, false, Vec2::new(30.0, 0.0), 0.0).unwrap();
        assert!(near(p.to_array(), [0.0, 20.0, 0.0]));
    }

    /// A slanted line, an arc and a plane chart are the certified fold's, refused here.
    #[test]
    fn a_slanted_line_and_an_arc_are_the_certified_folds() {
        let chart = Chart::of(&bend(), 0.5).unwrap();
        let w = 5.5 * HALF_PI;
        let tri = vec![
            Seg2::Line {
                a: Vec2::new(0.0, 0.0),
                b: Vec2::new(w, 0.0),
            },
            Seg2::Line {
                a: Vec2::new(w, 0.0),
                b: Vec2::new(0.0, 20.0),
            },
            Seg2::Line {
                a: Vec2::new(0.0, 20.0),
                b: Vec2::new(0.0, 0.0),
            },
        ];
        let e = fold_face(&chart, &Rigid2::IDENTITY, false, &[tri], 0.0, 1e-6).unwrap_err();
        assert_eq!(e.develop_failure(), Some(&DevelopFailure::NoExactImage));
        let arc = Seg2::Arc {
            center: Vec2::new(0.0, 0.0),
            radius: 1.0,
            start: 0.0,
            sweep: HALF_PI,
        };
        let e = fold_face(&chart, &Rigid2::IDENTITY, false, &[vec![arc]], 0.0, 1e-6).unwrap_err();
        assert_eq!(e.develop_failure(), Some(&DevelopFailure::NoExactImage));
        let plane = Surface::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        };
        let pc = Chart::of(&plane, 0.0).unwrap();
        let e = fold_face(&pc, &Rigid2::IDENTITY, false, &[rect(1.0, 1.0)], 0.0, 1e-6).unwrap_err();
        assert_eq!(e.develop_failure(), Some(&DevelopFailure::NoExactImage));
    }

    /// A plane's flat frame is its frame in space at the depth; a cylinder has none.
    #[test]
    fn a_planes_flat_frame_is_its_frame_in_space() {
        let plane = Surface::Plane {
            origin: [1.0, 2.0, 3.0],
            u_axis: [0.0, 2.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        };
        let chart = Chart::of(&plane, 0.0).unwrap();
        let f = flat_frame(&chart, &Rigid2::IDENTITY, false, 0.5).unwrap();
        assert!(near(f.origin, [1.5, 2.0, 3.0]));
        assert!(near(f.x_axis, [0.0, 1.0, 0.0]));
        assert!(near(f.y_axis, [0.0, 0.0, 1.0]));
        let f = flat_frame(&chart, &Rigid2::turn(HALF_PI), false, 0.5).unwrap();
        assert!(near(f.x_axis, [0.0, 0.0, -1.0]));
        assert!(near(f.y_axis, [0.0, 1.0, 0.0]));
        let cyl = Chart::of(&bend(), 0.5).unwrap();
        let e = flat_frame(&cyl, &Rigid2::IDENTITY, false, 0.0).unwrap_err();
        assert_eq!(e.develop_failure(), Some(&DevelopFailure::NotExactClass));
    }

    /// A loop whose last segment stops short of its first start is a vertex gap before edge 0.
    #[test]
    fn an_open_loop_is_a_vertex_gap() {
        let chart = Chart::of(&bend(), 0.5).unwrap();
        let mut l = rect(5.5 * HALF_PI, 20.0);
        l[3] = Seg2::Line {
            a: Vec2::new(0.0, 20.0),
            b: Vec2::new(0.0, 0.1),
        };
        let e = fold_face(&chart, &Rigid2::IDENTITY, false, &[l], 0.0, 1e-6).unwrap_err();
        assert!(matches!(
            e.develop_failure(),
            Some(DevelopFailure::VertexGap {
                loop_index: 0,
                edge: 0,
                ..
            })
        ));
    }
    /// A join within half the tolerance in the flat of a thin neutral chart opens past it on the
    /// cylinder folded at another depth: the gap is measured in space.
    #[test]
    fn a_join_is_measured_on_the_folded_cylinder() {
        let chart = Chart::of(&bend(), -4.999).unwrap();
        let mut l = rect(0.001 * HALF_PI, 1.0);
        l[0] = Seg2::Line {
            a: Vec2::new(2.5e-7, 0.0),
            b: Vec2::new(0.001 * HALF_PI, 0.0),
        };
        // 2.5e-7 in the flat is 2.5e-4 of angle, about 1.25e-3 on the cylinder of radius 5.
        let e = fold_face(&chart, &Rigid2::IDENTITY, false, &[l], 0.0, 1e-6).unwrap_err();
        assert!(
            matches!(
                e.develop_failure(),
                Some(DevelopFailure::VertexGap {
                    loop_index: 0,
                    edge: 0,
                    gap
                }) if *gap > 1e-3
            ),
            "{e:?}"
        );
    }

    /// A mirrored flat folds onto the chart's mirror image, its loop reversed to wind about the
    /// natural normal, the face used against that normal.
    #[test]
    fn a_mirrored_flat_folds_reversed_against_the_normal() {
        let chart = Chart::of(&bend(), 0.5).unwrap();
        let w = 5.5 * HALF_PI;
        let f = fold_face(&chart, &Rigid2::IDENTITY, true, &[rect(w, 20.0)], 0.0, 1e-6).unwrap();
        assert!(!f.forward);
        let d = f.domain;
        assert!(d[0][0].abs() <= 1e-12 && (d[0][1] - HALF_PI).abs() <= 1e-12);
        assert!((d[1][0] + 20.0).abs() <= 1e-12 && d[1][1].abs() <= 1e-12);
        let want = [
            [0.0, 20.0, 0.0],
            [0.0, 40.0, 0.0],
            [5.0, 40.0, 5.0],
            [5.0, 20.0, 5.0],
        ];
        assert_eq!(f.vertices.len(), 4);
        for (v, w) in f.vertices.iter().zip(want) {
            assert!(near(*v, w), "{v:?} {w:?}");
        }
        let p = fold_point(&chart, &Rigid2::IDENTITY, true, Vec2::new(w, 20.0), 0.0).unwrap();
        assert!(near(p.to_array(), [5.0, 40.0, 5.0]));
    }
}
