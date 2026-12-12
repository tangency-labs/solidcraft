//! Integration checks on rounded bodies (#21124): `curve_face_gap_bound_within_counted` (and
//! thus `cover_joined_faces`, `heal`, and trim tolerance checks) takes the closed ball-patch bound
//! instead of bisecting corner-patch edges, with zero bisection pieces on rounded corner patches.

use super::*;
use solidcore::Brep;

/// The pyramid on the rectangle (-10, -6, 0) to (10, 6, 0) with its apex at (0, 0, 12)
/// (brep-bench `fillet/rectangular-pyramid-all-edges`).
fn rectangular_pyramid_record() -> r::Brep {
    let points = [
        [-10.0, -6.0, 0.0],
        [10.0, -6.0, 0.0],
        [10.0, 6.0, 0.0],
        [-10.0, 6.0, 0.0],
        [0.0, 0.0, 12.0],
    ];
    let mut faces = vec![vec![3, 2, 1, 0]];
    for i in 0..4 {
        faces.push(vec![i, (i + 1) % 4, 4]);
    }
    polyhedron_record(&points, &faces)
}

/// The kernel's work rounding every edge of `rec` at `radius`.
fn rounded_work(rec: &r::Brep, radius: f64, mode: u8) -> (Kernel, Brep, r::Brep) {
    use crate::blend::{blend_on_body, Blend, BlendOptions, ConcaveTrim, Corners, Turn};
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (mut b, _) = to_kernel(&mut k, rec, true).unwrap();
    let n = b.edge_list().len();
    let list: Vec<usize> = (0..n).collect();
    let each = vec![radius; n];
    let mut crossing = Vec::new();
    let options = BlendOptions {
        turn: if mode == 2 {
            Turn::Swept
        } else {
            Turn::default()
        },
        contract: if mode == 1 {
            crate::Contract::Proved
        } else {
            crate::Contract::Closed
        },
        ..BlendOptions::default()
    };
    let made = blend_on_body(
        &mut k,
        &mut b,
        None,
        Blend::Round,
        &list,
        &each,
        &[],
        &[],
        Corners::Filled,
        options,
        &mut crossing,
        &ConcaveTrim::on(),
    )
    .unwrap();
    assert!(made.is_ok(), "the rounds were refused: {:?}", made.err());
    let (record, _) = to_record(&mut k, &mut b).unwrap();
    (k, b, record)
}

#[derive(Debug)]
struct GapWork {
    edges: usize,
    closed_pieces: usize,
    answered: usize,
    within: usize,
    closed_time: std::time::Duration,
    hook: (u64, u64, u64),
}

fn gap_work(k: &Kernel, b: &Brep) -> GapWork {
    use solidcore::curve::curve::CurveKind;
    use solidcore::surface::surface::SurfaceKind;
    let mut w = GapWork {
        edges: 0,
        closed_pieces: 0,
        answered: 0,
        within: 0,
        closed_time: std::time::Duration::ZERO,
        hook: (0, 0, 0),
    };
    let before = (
        k.work_counters.ball_patch_gap_bounds(),
        k.work_counters.ball_patch_gap_pieces(),
        k.work_counters.face_gap_pieces(),
    );
    for e in b.edge_list().to_vec() {
        let rec = b.edge(e).unwrap();
        let Some(curve) = rec.curve.as_ref() else {
            continue;
        };
        let bs = match curve.kind() {
            CurveKind::BSpline(bs) => bs,
            CurveKind::Ellipse(el) => el.base(),
            _ => continue,
        };
        let range = [rec.interval.min(), rec.interval.max()];
        let tol = rec.tolerance;
        // (cover passes `within / (1 + 4 * EPS)` so `(g + 0) * (1 + 4 * EPS) <= tol` after rounding)
        let enough = tol / (1.0 + 4.0 * f64::EPSILON);
        for f in solidcore::topology::edge::faces(b, e, None).unwrap() {
            let Some(surface) = b.face(f).unwrap().surface.as_ref() else {
                continue;
            };
            if !matches!(surface.kind(), SurfaceKind::BallPatch(_)) {
                continue;
            }
            w.edges += 1;
            // The production entry point used by cover, heal, and trim tolerance checks.
            let t = std::time::Instant::now();
            let (gap, bisect_pieces) =
                solidcore::query::curve_surface_gap::curve_face_gap_bound_within_counted(
                    k,
                    b,
                    f,
                    bs,
                    range,
                    1.0e-3 * tol,
                    [enough, tol],
                )
                .unwrap();
            w.closed_time += t.elapsed();
            assert_eq!(
                bisect_pieces, 0,
                "corner-patch edge {e:?} on face {f:?} fell back to bisection"
            );
            w.within += usize::from(gap.is_some_and(|g| g <= tol));
        }
    }
    w.hook = (
        k.work_counters.ball_patch_gap_bounds() - before.0,
        k.work_counters.ball_patch_gap_pieces() - before.1,
        k.work_counters.face_gap_pieces() - before.2,
    );
    w.answered = usize::try_from(w.hook.0).unwrap();
    w.closed_pieces = usize::try_from(w.hook.1).unwrap();
    w
}

/// Every edge of an octahedron and of a pyramid rounded: every corner-patch edge is certified
/// via `curve_face_gap_bound_within_counted` with zero bisection fallback.
#[test]
fn rounding_every_edge_spares_the_bisection_of_the_corner_patches() {
    for (name, rec, radius, patch_edges) in [
        ("octahedron", octahedron_record(10.0), 2.0, 36),
        ("pyramid", rectangular_pyramid_record(), 1.5, 18),
    ] {
        let (k, b, _) = rounded_work(&rec, radius, 0);
        let w = gap_work(&k, &b);
        eprintln!("COUNTS {name}: {w:?}");
        assert_eq!(w.edges, patch_edges);
        assert_eq!(w.answered, w.edges);
        assert_eq!(w.within, w.edges);
        // Measured 192 closed pieces on 36 octahedron edges (~5.3/edge) and 136 closed pieces on
        // 18 pyramid edges (~7.6/edge), with 0 bisection fallback pieces on either model; ceiling
        // of 8 * edges rejects any bisection-scale piece count regression.
        assert!(w.closed_pieces <= 8 * w.edges, "{} pieces", w.closed_pieces);
        assert_eq!(w.hook.0, w.edges as u64);
        assert_eq!(w.hook.2, 0);
    }
}

/// The kernel's counters of the stitch's cover, read on the rounding call alone.
#[derive(Debug)]
struct CoverCounts {
    ball_bounds: u64,
    ball_pieces: u64,
    face_gap_pieces: u64,
}

fn rounded_cube_counts(sizes: &[f64], turn: crate::blend::Turn) -> (CoverCounts, GapWork) {
    use crate::blend::{blend_on_body, Blend, BlendOptions, ConcaveTrim, Corners};
    let rec = crate::make_box([0.0; 3], [10.0; 3])
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let (mut b, _) = to_kernel(&mut k, &rec, true).unwrap();
    let edges: Vec<usize> = (0..sizes.len()).collect();
    let options = BlendOptions {
        turn,
        ..BlendOptions::default()
    };
    let mut crossing = Vec::new();
    blend_on_body(
        &mut k,
        &mut b,
        None,
        Blend::Round,
        &edges,
        sizes,
        &[],
        &[],
        Corners::Filled,
        options,
        &mut crossing,
        &ConcaveTrim::on(),
    )
    .unwrap()
    .unwrap();
    let c = &k.work_counters;
    let counts = CoverCounts {
        ball_bounds: c.ball_patch_gap_bounds(),
        ball_pieces: c.ball_patch_gap_pieces(),
        face_gap_pieces: c.face_gap_pieces(),
    };
    let w = gap_work(&k, &b);
    (counts, w)
}

/// Two inputs on main that reach a ball patch's cover with the closed form active: mixed-radius
/// corners and swept turns. Every ball-patch edge is covered by the closed bound in 1 piece each.
#[test]
fn a_cube_rounded_by_the_sessions_covers_its_ball_patch_edges_in_one_piece_each() {
    use crate::blend::Turn;
    let mut mixed = vec![1.0; 12];
    mixed[0] = 1.5;
    // Note: on current main, both `mixed radii` and `swept` measure 0 `face_gap_pieces` with the
    // closed bound active (and `mixed radii` previously bisected ~658 non-ball pieces on the older
    // baseline); ceilings below (`1_350` and `50`) ensure any regression where ball-patch edges fall
    // back to bisection (~3,400–4,600 pieces) fails loudly.
    for (name, sizes, turn, non_ball_bisection_ceiling) in [
        ("mixed radii", mixed, Turn::Mitre, 1_350),
        ("swept", vec![1.0; 12], Turn::Swept, 50),
    ] {
        let (c, w) = rounded_cube_counts(&sizes, turn);
        eprintln!("CUBE {name}: {c:?} ; on the result: {w:?}");
        assert!(
            c.ball_bounds > 0,
            "{name}: no ball patch edge reached the closed bound"
        );
        // Measured 1 piece per answered bound (12/12 and 16/16), plus any declined calls if an
        // edge exceeds `enough` before settling (none on these cases).
        assert!(c.ball_pieces <= 3 * c.ball_bounds.max(1) + 40, "{name}");
        assert!(
            c.face_gap_pieces <= non_ball_bisection_ceiling,
            "{name}: {}",
            c.face_gap_pieces
        );
        assert!(
            w.edges > 0 && w.answered == w.edges && w.within == w.edges,
            "{name}: {w:?}"
        );
        assert!(w.closed_pieces <= 2 * w.edges, "{name}: {w:?}");
    }
}

// The two record builders of `tests.rs`, kept private there: copied, not shared, so this file
// adds tests beside the old ones without editing them.

/// The record of the convex polyhedron with corners `points` and faces `faces`, each a cycle
/// of corners counter-clockwise about its outward normal: each face on its plane with the
/// outward normal as the natural one, each edge a line used by its two faces.
fn polyhedron_record(points: &[[f64; 3]], faces: &[Vec<usize>]) -> r::Brep {
    let sub = |p: [f64; 3], q: [f64; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
    let dot = |p: [f64; 3], q: [f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let cross = |p: [f64; 3], q: [f64; 3]| {
        [
            p[1] * q[2] - p[2] * q[1],
            p[2] * q[0] - p[0] * q[2],
            p[0] * q[1] - p[1] * q[0],
        ]
    };
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut uses: Vec<Vec<r::EdgeUseRef>> = Vec::new();
    let mut out = Vec::new();
    for (fi, cycle) in faces.iter().enumerate() {
        // the plane's axes square to each other, not of unit length: (u, v) of a point are its
        // projections over the axes' squared lengths
        let o = points[cycle[0]];
        let u = sub(points[cycle[1]], o);
        let normal = cross(u, sub(points[cycle[2]], o));
        let v = cross(normal, u);
        let uv = |p: [f64; 3]| [dot(sub(p, o), u) / dot(u, u), dot(sub(p, o), v) / dot(v, v)];
        let mut edges = Vec::new();
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for k in 0..cycle.len() {
            let (p, q) = (cycle[k], cycle[(k + 1) % cycle.len()]);
            let (e, forward) = if let Some(e) = ends.iter().position(|&x| x == (q, p)) {
                (e, false)
            } else {
                ends.push((p, q));
                uses.push(Vec::new());
                (ends.len() - 1, true)
            };
            uses[e].push(r::EdgeUseRef {
                face: fi as u32,
                r#loop: 0,
                position: k as u32,
                upper: !forward,
            });
            let (s0, s1) = (uv(points[p]), uv(points[q]));
            for w in [s0, s1] {
                for i in 0..2 {
                    lo[i] = lo[i].min(w[i]);
                    hi[i] = hi[i].max(w[i]);
                }
            }
            edges.push(OrientedEdge {
                edge: e as u32,
                forward,
                pcurve: Curve2::Spline {
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![s0, s1],
                },
            });
        }
        out.push(r::Face {
            surface: r::Surface::Plane {
                origin: o,
                u_axis: u,
                v_axis: v,
            },
            nurbs: None,
            domain: [[lo[0], hi[0]], [lo[1], hi[1]]],
            loops: vec![Loop::Edges { edges }],
        });
    }
    let edges = ends
        .iter()
        .zip(uses)
        .map(|(&(p, q), uses)| r::Edge {
            curve: r::Curve::Line {
                start: points[p],
                end: points[q],
            },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [p as u32, q as u32],
            tolerance: 1e-7,
            uses,
        })
        .collect();
    let region = || r::Region {
        shells: vec![0],
        void: false,
    };
    let rec = r::Brep {
        version: r::VERSION,
        tolerance: 1e-7,
        regions: vec![region(), region()],
        shells: vec![Shell::Faces {
            faces: (0..faces.len() as u32)
                .map(|face| OrientedFace {
                    face,
                    forward: true,
                })
                .collect(),
            wires: Vec::new(),
        }],
        faces: out,
        edges,
        vertices: points
            .iter()
            .map(|&point| r::Vertex {
                point,
                tolerance: 1e-7,
            })
            .collect(),
    };
    rec.canonical().unwrap().brep
}

/// The octahedron `|x| + |y| + |z| <= a`: its six corners on the axes and its eight faces.
fn octahedron_record(a: f64) -> r::Brep {
    // corners 0..6: +x, -x, +y, -y, +z, -z
    let points: Vec<[f64; 3]> = (0..6)
        .map(|i| {
            let mut p = [0.0; 3];
            p[i / 2] = if i % 2 == 0 { a } else { -a };
            p
        })
        .collect();
    let mut faces = Vec::new();
    for sx in [0, 1] {
        for sy in [0, 1] {
            for sz in [0, 1] {
                let (x, y, z) = (sx, 2 + sy, 4 + sz);
                // counter-clockwise about the outward normal: x, y, z where the signs' product
                // is positive
                faces.push(if (sx + sy + sz) % 2 == 0 {
                    vec![x, y, z]
                } else {
                    vec![x, z, y]
                });
            }
        }
    }
    polyhedron_record(&points, &faces)
}
