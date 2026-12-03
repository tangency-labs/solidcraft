//! The sweeps against their closed forms (moved from SolidCraft's `crates/smlib` sweep tests):
//! each case's volume (relative 1e-9, or within the tolerance its walls are approximated to),
//! a refused draft corner's reason, a planar sheet's one face. Then the arcs of a profile on one
//! circle: the queries and the join an application's one-wall rule is built on, and their
//! refusals. They run under the rig's fix set
//! (SolidCraft's preset, `solidcraft_fixes.rs`), as SolidCraft's rig ran them: with every fix off, a quarter
//! torus's volume is 1.3e-9 off its closed form.
// TODO(d0b44726f): the cases with arcs (extrude_circle*, sweep_circle_*, loft_two_circles,
// planar_faces_with_a_hole, the joins) take the kernel's arcs as exact circles, at bound 0 by
// their label until the kernel proves it.
// The closed forms use square roots and tangents; the tests compute them, not ops. The case
// table's helpers index and panic as tests do; a sheet's area is kept in its case though ops
// measures no area yet.
#![allow(
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    dead_code
)]
use solidcore::math::det;

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

mod common;

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcore_ops::sweep::{
    arcs_on_one_circle, curve_sweep, curves_meet, extrude, face_section, join_arcs,
    join_profile_arcs, loft, loft_sheet, loft_to_point, loft_to_point_tangent,
    loft_to_point_through, planar_faces, project_curves, revolve, screw_sweep, sweep_placed,
    sweep_stations, Affine, CornerRefusal, Curve, DraftCorner, Ends, Join, PathCheck, SweepFrame,
    SweepRoute, Verdict,
};
use solidcore_ops::sweep::{
    loft_end_frames, loft_leaving, loft_with_ends, screw_sweep_faces_with, screw_sweep_with,
    LoftEnd, LoftEndAt, LoftLeave, ScrewSweepOptions, ScrewWalls,
};
use solidcore_ops::{make_box, Body, CheckLevel, Contract, Error};

const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
    Curve::Line { start: a, end: b }
}

/// The closed polygon through `pts`.
fn polygon(pts: &[[f64; 3]]) -> Vec<Curve> {
    (0..pts.len())
        .map(|i| line(pts[i], pts[(i + 1) % pts.len()]))
        .collect()
}

/// The square of side `s` from `(x, y)` in the plane z = `z`.
fn square(x: f64, y: f64, s: f64, z: f64) -> Vec<Curve> {
    polygon(&[[x, y, z], [x + s, y, z], [x + s, y + s, z], [x, y + s, z]])
}

/// The circle of `radius` about `axis` through `center`, from `reference`.
fn circle(center: [f64; 3], axis: [f64; 3], reference: [f64; 3], radius: f64) -> Curve {
    Curve::Arc {
        center,
        axis,
        reference,
        radius,
        start: 0.0,
        end: TAU,
    }
}

/// An arc of radius 5 about the z axis from `reference`, from `start` to `end`.
fn arc5(reference: [f64; 3], start: f64, end: f64) -> Curve {
    Curve::Arc {
        center: [0.0; 3],
        axis: Z,
        reference,
        radius: 5.0,
        start,
        end,
    }
}

/// The circle of radius 5 about the z axis as two half arcs in one frame.
fn halves() -> Vec<Curve> {
    vec![
        arc5([1.0, 0.0, 0.0], 0.0, PI),
        arc5([1.0, 0.0, 0.0], PI, TAU),
    ]
}

/// The circle of radius 5 about the z axis as a quarter from +x and three quarters from +y.
fn two_frames() -> Vec<Curve> {
    vec![
        arc5([1.0, 0.0, 0.0], 0.0, FRAC_PI_2),
        arc5([0.0, 1.0, 0.0], 0.0, 3.0 * FRAC_PI_2),
    ]
}

/// The upper half disc of radius 5 about the z axis, its arc in two quarters.
fn half_disc() -> Vec<Curve> {
    vec![
        arc5([1.0, 0.0, 0.0], 0.0, FRAC_PI_2),
        arc5([1.0, 0.0, 0.0], FRAC_PI_2, PI),
        line([-5.0, 0.0, 0.0], [5.0, 0.0, 0.0]),
    ]
}

/// The rectangle from x = 5 to 8 and z = 0 to 4 in the plane y = 0: area 12, centroid at x 6.5.
fn ring_section() -> Vec<Curve> {
    polygon(&[
        [5.0, 0.0, 0.0],
        [8.0, 0.0, 0.0],
        [8.0, 0.0, 4.0],
        [5.0, 0.0, 4.0],
    ])
}

fn translate(t: [f64; 3]) -> Affine {
    Affine {
        m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        t,
    }
}

fn scale_up(s: f64, z: f64) -> Affine {
    Affine {
        m: [[s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, 1.0]],
        t: [0.0, 0.0, z],
    }
}

#[derive(Clone, Debug)]
enum Op {
    PlanarFaces(Vec<Curve>),
    Extrude(Vec<Curve>, [f64; 3], f64, f64, DraftCorner, bool),
    Revolve(Vec<Curve>, [f64; 3], [f64; 3], f64, bool),
    Sweep(Vec<Curve>, Vec<Curve>, SweepFrame, bool),
    Loft(Vec<Vec<Curve>>, u32, bool),
    LoftToPoint(Vec<Curve>, [f64; 3]),
    /// A loft from the first section through the rest (stations) to the apex, at the parameters.
    LoftToPointThrough(Vec<Vec<Curve>>, [f64; 3], Vec<f64>),
    Stations(Vec<Curve>, Vec<Affine>, Ends),
    Screw(Vec<Curve>, [f64; 3], [f64; 3], f64, f64, f64),
    /// A screw sweep with a radial law.
    ScrewRadial(
        Vec<Curve>,
        [f64; 3],
        [f64; 3],
        f64,
        f64,
        Vec<(f64, f64)>,
        f64,
    ),
}

/// What a case must give.
#[derive(Clone, Debug)]
enum Expect {
    /// A solid of this volume (relative 1e-9).
    Volume(f64),
    /// A solid of this volume within this relative error (walls approximated within a tolerance).
    About(f64, f64),
    /// A sheet of this area (relative 1e-9).
    Sheet(f64),
    /// A drafted corner refused for this reason, wherever.
    Corner(CornerRefusal),
}

struct Case {
    op: Op,
    expect: Expect,
}

/// The frustum of a pyramid or cone: h/3 (A1 + A2 + sqrt(A1 A2)).
fn frustum(a1: f64, a2: f64, h: f64) -> f64 {
    h / 3.0 * (a1 + a2 + (a1 * a2).sqrt())
}

fn case(name: &str) -> Case {
    let c = |op, expect| Case { op, expect };
    let rect = polygon(&[
        [0.0, 0.0, 0.0],
        [30.0, 0.0, 0.0],
        [30.0, 20.0, 0.0],
        [0.0, 20.0, 0.0],
    ]);
    let theta = 5f64.to_radians();
    let disc = || vec![circle([0.0; 3], Z, [1.0, 0.0, 0.0], 5.0)];
    match name {
        // A square of 10 with a hole of radius 2: 100 - 4π.
        "planar_faces_with_a_hole" => {
            let mut loops = square(0.0, 0.0, 10.0, 0.0);
            loops.push(circle([5.0, 5.0, 0.0], Z, [1.0, 0.0, 0.0], 2.0));
            c(Op::PlanarFaces(loops), Expect::Sheet(100.0 - 4.0 * PI))
        }
        // V = A h.
        "extrude_rectangle" => c(
            Op::Extrude(rect, Z, 10.0, 0.0, DraftCorner::default(), true),
            Expect::Volume(6000.0),
        ),
        // V = π r² h.
        "extrude_circle" => c(
            Op::Extrude(disc(), Z, 10.0, 0.0, DraftCorner::default(), true),
            Expect::Volume(250.0 * PI),
        ),
        // A circle drawn in two halves (split where another sketch curve ends on it), the
        // pieces in the circle's own frame. Ops sweeps the arcs as given, a wall each; joining
        // them into one wall is the application's rule (see `a_circle_in_pieces_joins_...`).
        "extrude_circle_in_two_halves" => c(
            Op::Extrude(halves(), Z, 10.0, 0.0, DraftCorner::default(), true),
            Expect::Volume(250.0 * PI),
        ),
        // The same circle as a quarter and three quarters each in its own frame, swept as given:
        // two walls.
        "extrude_circle_in_two_frames" => c(
            Op::Extrude(two_frames(), Z, 10.0, 0.0, DraftCorner::default(), true),
            Expect::Volume(250.0 * PI),
        ),
        // A half disc whose arc is drawn in two quarters, closed by its diameter, swept as given.
        // V = π r² h / 2.
        "extrude_half_disc_split_arc" => c(
            Op::Extrude(half_disc(), Z, 10.0, 0.0, DraftCorner::default(), true),
            Expect::Volume(125.0 * PI),
        ),
        // Leaning in by θ, the walls' offsets overlap at the corners and are trimmed where they
        // cross, under every rule: the frustum from side 20 to 20 - 2 h tanθ.
        "extrude_square_drafted_round" => {
            let top = 20.0 - 2.0 * 10.0 * det::tan(theta);
            c(
                Op::Extrude(
                    square(0.0, 0.0, 20.0, 0.0),
                    Z,
                    10.0,
                    theta,
                    DraftCorner::Round,
                    true,
                ),
                Expect::Volume(frustum(400.0, top * top, 10.0)),
            )
        }
        "extrude_square_drafted_curvature" => {
            let top = 20.0 - 2.0 * 10.0 * det::tan(theta);
            c(
                Op::Extrude(
                    square(0.0, 0.0, 20.0, 0.0),
                    Z,
                    10.0,
                    theta,
                    DraftCorner::Curvature,
                    true,
                ),
                Expect::Volume(frustum(400.0, top * top, 10.0)),
            )
        }
        // No corner: the cone frustum from radius 5 to 5 - h tanθ.
        "extrude_circle_drafted" => {
            let r2 = 5.0 - 10.0 * det::tan(theta);
            c(
                Op::Extrude(disc(), Z, 10.0, theta, DraftCorner::default(), true),
                Expect::Volume(frustum(PI * 25.0, PI * r2 * r2, 10.0)),
            )
        }
        // A strip 2 wide leaning in 10° over 10: the long walls meet across the short ones
        // (10 tan 10° > 1) before the far end, and the section closes there along its ridge:
        // the hip roof, ∫ (a - 2tz)(b - 2tz) dz to z* = b / 2t, V = b² (3a - b) / 12t.
        "extrude_draft_wall_closes" => c(
            Op::Extrude(
                polygon(&[
                    [0.0, 0.0, 0.0],
                    [20.0, 0.0, 0.0],
                    [20.0, 2.0, 0.0],
                    [0.0, 2.0, 0.0],
                ]),
                Z,
                10.0,
                10f64.to_radians(),
                DraftCorner::Curvature,
                true,
            ),
            Expect::Volume(4.0 * (3.0 * 20.0 - 2.0) / (12.0 * det::tan(10f64.to_radians()))),
        ),
        // The same strip leaning in so that its long walls meet just at the far end
        // (10 tan θ = 1): the far end would pinch to the ridge, so it is refused.
        "extrude_draft_ridge_on_far_end" => c(
            Op::Extrude(
                polygon(&[
                    [0.0, 0.0, 0.0],
                    [20.0, 0.0, 0.0],
                    [20.0, 2.0, 0.0],
                    [0.0, 2.0, 0.0],
                ]),
                Z,
                10.0,
                det::atan(0.1f64),
                DraftCorner::Curvature,
                true,
            ),
            Expect::Corner(CornerRefusal::WallCloses),
        ),
        // Pappus: A · θ x̄ = 12 · θ · 6.5.
        "revolve_rectangle_full" => c(
            Op::Revolve(ring_section(), [0.0; 3], Z, TAU, true),
            Expect::Volume(12.0 * TAU * 6.5),
        ),
        "revolve_rectangle_quarter" => c(
            Op::Revolve(ring_section(), [0.0; 3], Z, FRAC_PI_2, true),
            Expect::Volume(12.0 * FRAC_PI_2 * 6.5),
        ),
        // π r² L, along two lines end to end.
        "sweep_circle_straight" => c(
            Op::Sweep(
                vec![circle([0.0; 3], Z, [1.0, 0.0, 0.0], 2.0)],
                vec![
                    line([0.0; 3], [0.0, 0.0, 6.0]),
                    line([0.0, 0.0, 6.0], [0.0, 0.0, 10.0]),
                ],
                SweepFrame::Follow,
                true,
            ),
            Expect::Volume(PI * 4.0 * 10.0),
        ),
        // A quarter of a torus: π r² · R θ.
        "sweep_circle_along_an_arc" => c(
            Op::Sweep(
                vec![circle(
                    [10.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0],
                    [1.0, 0.0, 0.0],
                    1.0,
                )],
                vec![Curve::Arc {
                    center: [0.0; 3],
                    axis: Z,
                    reference: [1.0, 0.0, 0.0],
                    radius: 10.0,
                    start: 0.0,
                    end: FRAC_PI_2,
                }],
                SweepFrame::Follow,
                true,
            ),
            Expect::Volume(PI * 10.0 * FRAC_PI_2),
        ),
        // A bent path (a line, then a tangent quarter arc): the exact sweep piece by piece, a
        // cylinder into a quarter torus, π r² times the path's length, 10 + 10 π/2.
        "sweep_along_a_bent_path" => c(
            Op::Sweep(
                vec![circle([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0)],
                vec![
                    line([0.0; 3], [10.0, 0.0, 0.0]),
                    Curve::Arc {
                        center: [10.0, 10.0, 0.0],
                        axis: Z,
                        reference: [0.0, -1.0, 0.0],
                        radius: 10.0,
                        start: 0.0,
                        end: FRAC_PI_2,
                    },
                ],
                SweepFrame::Follow,
                true,
            ),
            Expect::Volume(PI * (10.0 + 10.0 * FRAC_PI_2)),
        ),
        // A 4 x 3 rectangle round a closed 60 x 40 rounded rectangle (corner radius 8), from the
        // middle of its bottom line: no caps, the walls closing on each other. Pappus: A L, with
        // A = 12 and L = 2 (44 + 24) + 4 (π/2) 8.
        "sweep_round_a_closed_path" => {
            let arc = |c: [f64; 3], r: [f64; 3]| Curve::Arc {
                center: c,
                axis: Z,
                reference: r,
                radius: 8.0,
                start: 0.0,
                end: FRAC_PI_2,
            };
            let path = vec![
                line([0.0, -20.0, 0.0], [22.0, -20.0, 0.0]),
                arc([22.0, -12.0, 0.0], [0.0, -1.0, 0.0]),
                line([30.0, -12.0, 0.0], [30.0, 12.0, 0.0]),
                arc([22.0, 12.0, 0.0], [1.0, 0.0, 0.0]),
                line([22.0, 20.0, 0.0], [-22.0, 20.0, 0.0]),
                arc([-22.0, 12.0, 0.0], [0.0, 1.0, 0.0]),
                line([-30.0, 12.0, 0.0], [-30.0, -12.0, 0.0]),
                arc([-22.0, -12.0, 0.0], [-1.0, 0.0, 0.0]),
                line([-22.0, -20.0, 0.0], [0.0, -20.0, 0.0]),
            ];
            c(
                Op::Sweep(
                    polygon(&[
                        [0.0, -22.0, -1.5],
                        [0.0, -18.0, -1.5],
                        [0.0, -18.0, 1.5],
                        [0.0, -22.0, 1.5],
                    ]),
                    path,
                    SweepFrame::Follow,
                    true,
                ),
                Expect::About(12.0 * (2.0 * (44.0 + 24.0) + 16.0 * PI), 1e-4),
            )
        }
        // The frustum of a square pyramid: side 20 to 10 over 10.
        "loft_two_squares" => c(
            Op::Loft(
                vec![square(0.0, 0.0, 20.0, 0.0), square(5.0, 5.0, 10.0, 10.0)],
                1,
                true,
            ),
            Expect::Volume(frustum(400.0, 100.0, 10.0)),
        ),
        // The cone frustum: radius 5 to 3 over 10.
        "loft_two_circles" => c(
            Op::Loft(
                vec![
                    disc(),
                    vec![circle([0.0, 0.0, 10.0], Z, [1.0, 0.0, 0.0], 3.0)],
                ],
                1,
                true,
            ),
            Expect::Volume(frustum(25.0 * PI, 9.0 * PI, 10.0)),
        ),
        // A h / 3.
        "loft_to_point_pyramid" => c(
            Op::LoftToPoint(square(0.0, 0.0, 10.0, 0.0), [5.0, 5.0, 6.0]),
            Expect::Volume(200.0),
        ),
        // Through the square halved at half height: the pyramid's own station, so the pyramid,
        // A h / 3.
        "loft_to_point_through_pyramid" => c(
            Op::LoftToPointThrough(
                vec![square(0.0, 0.0, 10.0, 0.0), square(2.5, 2.5, 5.0, 3.0)],
                [5.0, 5.0, 6.0],
                vec![0.0, 0.5, 1.0],
            ),
            Expect::Volume(200.0),
        ),
        // A circle of radius 5 through the circle of 2.5 halfway to an apex 10 up: the cone,
        // pi r^2 h / 3.
        "loft_to_point_through_cone" => c(
            Op::LoftToPointThrough(
                vec![
                    vec![circle([0.0; 3], Z, [1.0, 0.0, 0.0], 5.0)],
                    vec![circle([0.0, 0.0, 5.0], Z, [1.0, 0.0, 0.0], 2.5)],
                ],
                [0.0, 0.0, 10.0],
                vec![0.0, 0.5, 1.0],
            ),
            Expect::Volume(PI * 25.0 * 10.0 / 3.0),
        ),
        // A square of 2 carried up 10: 40.
        "sweep_stations_prism" => c(
            Op::Stations(
                square(-1.0, -1.0, 2.0, 0.0),
                vec![
                    translate([0.0; 3]),
                    translate([0.0, 0.0, 5.0]),
                    translate([0.0, 0.0, 10.0]),
                ],
                Ends::Capped,
            ),
            Expect::Volume(40.0),
        ),
        // Scaled by s = 1 + z/10 on the way: ∫ (2 s)² dz = 4 · 10 · (2³ - 1) / 3.
        "sweep_stations_scaled" => c(
            Op::Stations(
                square(-1.0, -1.0, 2.0, 0.0),
                vec![scale_up(1.0, 0.0), scale_up(1.5, 5.0), scale_up(2.0, 10.0)],
                Ends::Capped,
            ),
            Expect::Volume(4.0 * 10.0 * 7.0 / 3.0),
        ),
        // A square thread 1 x 1 from radius 5 to 6, pitch 2, two turns: Pappus along the screw
        // motion (its rise lies in the profile's plane), A · 2π x̄ · turns, the walls within the
        // tolerance of the screw surfaces.
        "screw_sweep_square_thread" => c(
            Op::Screw(
                polygon(&[
                    [5.0, 0.0, 0.0],
                    [6.0, 0.0, 0.0],
                    [6.0, 0.0, 1.0],
                    [5.0, 0.0, 1.0],
                ]),
                [0.0; 3],
                Z,
                2.0,
                2.0,
                1e-5,
            ),
            Expect::About(TAU * 5.5 * 2.0, 1e-5),
        ),
        // The same thread moved out by 0 to 1 over its two turns, linearly: Pappus with the
        // centroid at 5.5 + t/2, A · 2π · turns · (5.5 + 1/2).
        "screw_sweep_radial_taper" => c(
            Op::ScrewRadial(
                polygon(&[
                    [5.0, 0.0, 0.0],
                    [6.0, 0.0, 0.0],
                    [6.0, 0.0, 1.0],
                    [5.0, 0.0, 1.0],
                ]),
                [0.0; 3],
                Z,
                2.0,
                2.0,
                vec![(0.0, 0.0), (2.0, 1.0)],
                1e-5,
            ),
            Expect::About(TAU * 2.0 * 6.0, 1e-5),
        ),
        _ => panic!("{name}"),
    }
}

fn run(op: &Op) -> solidcore_ops::Result<Body> {
    match op {
        Op::PlanarFaces(l) => planar_faces(l),
        Op::Extrude(p, d, dist, draft, corner, cap) => extrude(p, *d, *dist, *draft, *corner, *cap),
        Op::Revolve(p, o, a, angle, cap) => revolve(p, *o, *a, *angle, *cap),
        Op::Sweep(p, path, frame, cap) => sweep_placed(p, path, *frame, *cap).map(|(b, _, _)| b),
        Op::Loft(s, d, cap) => loft(s, *d, *cap),
        Op::LoftToPoint(s, apex) => loft_to_point(s, *apex),
        Op::LoftToPointThrough(s, apex, params) => loft_to_point_through(s, *apex, params),
        Op::Stations(p, s, e) => sweep_stations(p, s, *e),
        Op::Screw(p, o, a, pitch, turns, tol) => screw_sweep(p, *o, *a, *pitch, *turns, None, *tol),
        Op::ScrewRadial(p, o, a, pitch, turns, law, tol) => {
            screw_sweep(p, *o, *a, *pitch, *turns, Some(law), *tol)
        }
    }
}

/// The rig's fix set, SolidCraft's preset (`solidcraft_fixes.rs`), on the calling thread's
/// kernel. The setting is thread-local, so every test thread sets it: a `Once` would give the
/// rig's set to the first thread only.
fn rig_fixes() {
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
}

fn check(name: &str) {
    rig_fixes();
    let c = case(name);
    let got = run(&c.op);
    match (&c.expect, got) {
        (Expect::Volume(v), Ok(b)) => {
            let got = b.volume(1e-8).unwrap();
            assert!(rel(got, *v) < 1e-9, "{name}: volume {got} vs {v}");
        }
        (Expect::About(v, e), Ok(b)) => {
            let got = b.volume(1e-8).unwrap();
            assert!(
                rel(got, *v) < *e,
                "{name}: volume {got} vs {v} (within {e})"
            );
        }
        (Expect::Sheet(_), Ok(b)) => {
            assert_eq!(b.counts().unwrap()[0], 1, "{name}: one planar face");
        }
        (Expect::Corner(why), Err(Error::DraftCornerRefused { why: got, at })) => {
            assert_eq!(&got, why, "{name}");
            assert!(at.is_some(), "{name}: the corner's point");
        }
        (want, got) => panic!("{name}: want {want:?}, got {got:?}"),
    }
}

/// A square thread with joined walls: its two flanks one face each across the half turns its
/// cylinder walls come in, the same solid as its pieces (the same volume, every cylinder piece),
/// and `screw_sweep` is the pieces.
#[test]
fn screw_sweep_joined_walls_are_the_pieces_solid() {
    let thread = polygon(&[
        [5.0, 0.0, 0.0],
        [6.0, 0.0, 0.0],
        [6.0, 0.0, 1.0],
        [5.0, 0.0, 1.0],
    ]);
    let made = |walls| {
        let options = ScrewSweepOptions {
            law: None,
            tolerance: 1e-5,
            walls,
        };
        screw_sweep_with(&thread, [0.0; 3], Z, 2.0, 2.0, &options).unwrap()
    };
    let (pieces, joined) = (made(ScrewWalls::Pieces), made(ScrewWalls::Joined));
    let plain = screw_sweep(&thread, [0.0; 3], Z, 2.0, 2.0, None, 1e-5).unwrap();
    assert_eq!(plain.counts().unwrap(), pieces.counts().unwrap());
    // 4 half turns of 4 walls and 2 caps; then 4 of the 2 cylinders, 2 flanks and 2 caps
    assert_eq!(pieces.counts().unwrap()[0], 18);
    assert_eq!(joined.counts().unwrap()[0], 12);
    let (vp, vj) = (pieces.volume(1e-8).unwrap(), joined.volume(1e-8).unwrap());
    assert!(rel(vp, vj) < 1e-9, "pieces {vp}, joined {vj}");
}

/// A screw sweep's faces come with their profile curves: the trapezoid's four segments each
/// have walls among the body's faces (the trimmed ones included, the turns overlap), and only
/// the two caps have no index.
#[test]
fn screw_sweep_faces_list_each_face_with_its_profile_curve() {
    let section = polygon(&[
        [8.0, 0.0, -0.3],
        [8.0, 0.0, 0.3],
        [6.0, 0.0, 0.85],
        [6.0, 0.0, -0.85],
    ]);
    let options = ScrewSweepOptions {
        law: None,
        tolerance: 1e-5,
        walls: ScrewWalls::Pieces,
    };
    let (body, curves) = screw_sweep_faces_with(&section, [0.0; 3], Z, 1.6, 8.0, &options).unwrap();
    assert_eq!(
        curves.len(),
        body.counts().unwrap()[0],
        "one entry per face"
    );
    assert_eq!(curves.iter().filter(|c| c.is_none()).count(), 2, "the caps");
    assert!(curves.iter().flatten().all(|&k| k < 4), "{curves:?}");
    for k in 0..4 {
        assert!(
            curves.contains(&Some(k)),
            "curve {k} has no wall: {curves:?}"
        );
    }
    let plain = screw_sweep_with(&section, [0.0; 3], Z, 1.6, 8.0, &options).unwrap();
    assert_eq!(
        plain.counts().unwrap(),
        body.counts().unwrap(),
        "the same body"
    );
}

/// A screw sweep's walls go into the record as their definitions (`sweep` faces on their nets)
/// and come back with them as their labels: a body built from the record writes the very same
/// record again, and its volume is the sweep's own.
#[test]
fn screw_sweep_walls_cross_the_record_as_their_definitions() {
    use solidcore_record::brep::Surface;
    let thread = polygon(&[[7.2, 0.0, 0.5], [8.5, 0.0, 0.0], [8.5, 0.0, 1.0]]);
    let options = ScrewSweepOptions {
        law: None,
        tolerance: 1e-5,
        walls: ScrewWalls::Joined,
    };
    let made = screw_sweep_with(&thread, [0.0; 3], Z, 1.25, 3.0, &options).unwrap();
    let (record, _) = made.to_record().unwrap();
    let sweeps = record
        .faces
        .iter()
        .filter(|f| matches!(f.surface, Surface::Sweep { .. }))
        .count();
    assert!(sweeps >= 2, "the flanks are sweep faces: {sweeps}");
    assert!(
        record
            .faces
            .iter()
            .filter(|f| matches!(f.surface, Surface::Sweep { .. }))
            .all(|f| f.nurbs.is_some()),
        "each on its net"
    );
    record.validate().unwrap();
    let (back, _) = Body::from_record(&record, true).unwrap();
    let (again, _) = back.to_record().unwrap();
    assert_eq!(again, record, "the record written again is the same");
    let (v0, v1) = (made.volume(1e-8).unwrap(), back.volume(1e-8).unwrap());
    assert!(rel(v0, v1) < 1e-12, "made {v0}, read back {v1}");
}

/// A square thread cut into a rod of its pitch circle's radius: each flank crosses the rod's
/// cylinder at one profile parameter, so it meets the cylinder along exact helix edges, its trims
/// on the flank straight lines (2 points) and its 3D curves the flank net's own rational iso
/// curves. The volume is the rod's less the groove's part inside it, by Pappus's theorem for a
/// screw motion: 0.2 x 0.4 of the tooth at centroid radius 4.1 over the turns.
#[test]
fn screw_sweep_meets_a_coaxial_cylinder_along_exact_helices() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_record::brep::{Curve2, Surface};
    let tooth = polygon(&[
        [4.0, 0.0, 0.5],
        [4.4, 0.0, 0.5],
        [4.4, 0.0, 0.9],
        [4.0, 0.0, 0.9],
    ]);
    let options = ScrewSweepOptions {
        law: None,
        tolerance: 1e-5,
        walls: ScrewWalls::Joined,
    };
    let (turns, pitch, height) = (3.0, 1.0, 6.0);
    let groove = screw_sweep_with(&tooth, [0.0; 3], Z, pitch, turns, &options).unwrap();
    let rod = solidcore_ops::make_cylinder([0.0; 3], 4.2, height).unwrap();
    let cut = boolean(rod, groove, BooleanOp::Subtract).unwrap().unwrap();
    let want = PI * 4.2 * 4.2 * height - 0.2 * 0.4 * TAU * 4.1 * turns;
    let got = cut.volume(1e-9).unwrap();
    assert!(rel(got, want) < 1e-7, "volume {got}, want {want}");
    let (record, _) = cut.to_record().unwrap();
    let mut straight = 0;
    for f in record
        .faces
        .iter()
        .filter(|f| matches!(f.surface, Surface::Sweep { .. }))
    {
        for l in &f.loops {
            let solidcore_record::brep::Loop::Edges { edges } = l else {
                continue;
            };
            for u in edges {
                let points = match &u.pcurve {
                    Curve2::Spline { points, .. } => points.len(),
                    Curve2::RationalSpline { homogeneous, .. } => homogeneous.len(),
                };
                let on_rod = record.edges[u.edge as usize].uses.iter().any(|w| {
                    matches!(
                        record.faces[w.face as usize].surface,
                        Surface::Cylinder { .. }
                    )
                });
                let helix = matches!(
                    record.edges[u.edge as usize]
                        .nurbs
                        .as_ref()
                        .unwrap_or(&record.edges[u.edge as usize].curve),
                    solidcore_record::brep::Curve::RationalSpline { .. }
                );
                if on_rod && points == 2 && helix {
                    straight += 1;
                }
            }
        }
    }
    assert!(
        straight >= 2,
        "the flanks meet the rod along straight trims: {straight}"
    );
}

/// #22577: a thread's V along a whole rod, pitch 1.25 at SolidCraft's tolerance (a
/// ten-thousandth of the pitch). 1000 turns are within the turns' bound but take more spans
/// than the kernel allows (eight a half turn at this tolerance), and the refusal is the
/// kernel's, with its reason, not a bare argument error.
#[test]
fn screw_sweep_turns_are_bounded_by_its_spans() {
    let thread = polygon(&[[7.2, 0.0, 0.5], [8.5, 0.0, 0.0], [8.5, 0.0, 1.0]]);
    let refusal = screw_sweep(&thread, [0.0; 3], Z, 1.25, 1000.0, None, 1.25e-4).err();
    assert!(
        matches!(
            refusal,
            Some(Error::Refused {
                reason: "too many turns for the tolerance: more spans than a screw sweep takes",
                ..
            })
        ),
        "{refusal:?}"
    );
}

#[test]
fn screw_sweep_of_turns_that_overlap_cuts_their_union() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    // The issue's trapezoid, its axis along x: eight turns of pitch 1.6 about the origin
    // (-1, 0, 0), cut from a tube of radii 7 and 12 along the first ten units of the axis.
    let section = polygon(&[
        [-1.3, 0.0, 8.0],
        [-0.7, 0.0, 8.0],
        [-0.15, 0.0, 6.0],
        [-1.85, 0.0, 6.0],
    ]);
    let coil = screw_sweep(
        &section,
        [-1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        1.6,
        8.0,
        None,
        1.6e-4,
    )
    .unwrap();
    let tube = revolve(
        &polygon(&[
            [0.0, 0.0, 7.0],
            [10.0, 0.0, 7.0],
            [10.0, 0.0, 12.0],
            [0.0, 0.0, 12.0],
        ]),
        [0.0; 3],
        [1.0, 0.0, 0.0],
        TAU,
        true,
    )
    .unwrap();
    let cut = boolean(tube, coil, BooleanOp::Subtract).unwrap().unwrap();
    // The coil's volume per unit of axis in r in [7, 8] is (2 pi / 1.6) times the integral of
    // its width times r: no two of its turns overlap there.
    let r_integral = |a: f64, b: f64| {
        let f = |r: f64| 2.5 * r * r - (0.55 / 3.0) * r * r * r;
        f(b) - f(a)
    };
    let want = PI * 95.0 * 10.0 - (TAU / 1.6) * 10.0 * r_integral(7.0, 8.0);
    let got = cut.volume(1e-10).unwrap();
    assert!((got - want).abs() <= 1e-9 * want, "{got} vs {want}");
}

macro_rules! cases {
    ($($m:ident),* $(,)?) => {$(
        #[test]
        fn $m() {
            check(stringify!($m));
        }
    )*};
}

cases!(
    planar_faces_with_a_hole,
    extrude_rectangle,
    extrude_circle,
    extrude_circle_in_two_halves,
    extrude_circle_in_two_frames,
    extrude_half_disc_split_arc,
    extrude_square_drafted_round,
    extrude_square_drafted_curvature,
    extrude_circle_drafted,
    extrude_draft_wall_closes,
    extrude_draft_ridge_on_far_end,
    revolve_rectangle_full,
    revolve_rectangle_quarter,
    sweep_circle_straight,
    sweep_circle_along_an_arc,
    sweep_along_a_bent_path,
    sweep_round_a_closed_path,
    loft_two_squares,
    loft_two_circles,
    loft_to_point_pyramid,
    loft_to_point_through_pyramid,
    loft_to_point_through_cone,
    sweep_stations_prism,
    sweep_stations_scaled,
    screw_sweep_square_thread,
    screw_sweep_radial_taper,
);

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

/// The faces of a body.
fn faces(b: &Body) -> usize {
    b.counts().unwrap()[0]
}

/// The tolerance arcs are joined to here.
const JOIN: f64 = 1e-6;

#[test]
fn joining_profile_arcs_preserves_a_single_circles_seam() {
    let profile = vec![arc5([1.0, 0.0, 0.0], 0.7, 0.7 + TAU)];
    assert_eq!(join_profile_arcs(&profile).unwrap(), profile);
}

#[test]
fn joining_profile_arcs_preserves_nurbs_data() {
    let profile = vec![
        Curve::Nurbs {
            degree: 2,
            points: vec![
                [0.0, 0.0, 0.0, 1.0],
                [2.0, 3.0, 0.0, 0.5],
                [4.0, 0.0, 0.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        },
        line([4.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    ];
    assert_eq!(join_profile_arcs(&profile).unwrap(), profile);
}

#[test]
fn joining_profile_arcs_keeps_closed_loops_separate() {
    // Both separated and coincident loops keep their own complete turn.
    for x in [0.0, 20.0] {
        let mut second = halves();
        for c in &mut second {
            if let Curve::Arc { center, .. } = c {
                center[0] = x;
            }
        }
        let profile = [halves(), second].concat();
        let expected = vec![
            circle([0.0; 3], Z, [1.0, 0.0, 0.0], 5.0),
            circle([x, 0.0, 0.0], Z, [1.0, 0.0, 0.0], 5.0),
        ];
        assert_eq!(join_profile_arcs(&profile).unwrap(), expected);
    }
}

#[test]
fn joining_profile_arcs_preserves_circles_that_drift_between_pieces() {
    let tol = solidcore_ops::sweep::zone_tolerance().unwrap();
    let profile: Vec<_> = (0..6)
        .map(|i| Curve::Arc {
            center: [0.9 * tol * f64::from(i), 0.0, 0.0],
            axis: Z,
            reference: [1.0, 0.0, 0.0],
            radius: 1.0,
            start: 0.5 * f64::from(i),
            end: 0.5 * f64::from(i + 1),
        })
        .collect();
    assert_eq!(join_profile_arcs(&profile).unwrap(), profile);
}

#[test]
fn an_uncertified_wraparound_join_keeps_the_original_profile_order() {
    // Valid arcs with identical definitions can have an accumulated-angle error bound
    // larger than the zone tolerance. An optional join must leave that profile alone.
    let start: f64 = 999_999.0;
    let radius = 100_000.0;
    let arc = |a, b| Curve::Arc {
        center: [0.0; 3],
        axis: Z,
        reference: [1.0, 0.0, 0.0],
        radius,
        start: a,
        end: b,
    };
    let arcs = vec![arc(start, start + 0.25), arc(start + 0.25, start + 0.5)];
    let tol = solidcore_ops::sweep::zone_tolerance().unwrap();
    assert!(join_arcs(&arcs, Join::Open, tol).is_err());
    let point = |t: f64| [radius * det::cos(t), radius * det::sin(t), 0.0];
    let profile = vec![
        arcs[1].clone(),
        line(point(start + 0.5), point(start)),
        arcs[0].clone(),
    ];
    for i in 0..profile.len() {
        assert!(
            curves_meet(&profile[i], &profile[(i + 1) % profile.len()], tol)
                .unwrap()
                .is_yes()
        );
    }
    assert_eq!(join_profile_arcs(&profile).unwrap(), profile);
}

#[test]
fn a_circle_in_pieces_joins_into_one_circle_that_sweeps_one_wall() {
    rig_fixes();
    // Two halves in one frame, closed at the frame's start: the full circle from angle 0.
    let joined = join_arcs(&halves(), Join::ClosedAtFrameStart, JOIN).unwrap();
    let Curve::Arc {
        start, end, radius, ..
    } = joined
    else {
        panic!("{joined:?}")
    };
    assert_eq!((start, end, radius), (0.0, TAU, 5.0));
    let b = extrude(&[joined], Z, 10.0, 0.0, DraftCorner::default(), true).unwrap();
    assert_eq!(faces(&b), 3, "one wall and two caps");
    assert!(rel(b.volume(1e-8).unwrap(), 250.0 * PI) < 1e-9);
    // A quarter and three quarters in two frames, the seam in the middle of the longer: on the
    // first's frame, a quarter turn plus half of three quarters.
    let joined = join_arcs(&two_frames(), Join::ClosedAtMiddleOfLongest, JOIN).unwrap();
    let Curve::Arc {
        start,
        end,
        reference,
        ..
    } = joined
    else {
        panic!("{joined:?}")
    };
    assert_eq!(reference, [1.0, 0.0, 0.0]);
    assert!(
        (start - 5.0 * PI / 4.0).abs() < 1e-15 && (end - start - TAU).abs() < 1e-15,
        "{start} {end}"
    );
    let b = extrude(&[joined], Z, 10.0, 0.0, DraftCorner::default(), true).unwrap();
    assert_eq!(faces(&b), 3);
    // Swept as given, the two frames make two walls.
    let given = extrude(&two_frames(), Z, 10.0, 0.0, DraftCorner::default(), true).unwrap();
    assert_eq!(faces(&given), 4);
}

#[test]
fn an_open_run_of_arcs_joins_into_one_arc() {
    rig_fixes();
    let d = half_disc();
    let joined = join_arcs(&d[..2], Join::Open, JOIN).unwrap();
    let Curve::Arc { start, end, .. } = joined else {
        panic!("{joined:?}")
    };
    assert_eq!(start, 0.0);
    assert!((end - PI).abs() < 1e-15);
    let b = extrude(
        &[joined, d[2].clone()],
        Z,
        10.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    assert_eq!(faces(&b), 4, "the curved wall, the flat one and two caps");
    assert!(rel(b.volume(1e-8).unwrap(), 125.0 * PI) < 1e-9);
}

/// An arc in the plane z = 0 about the z axis (`turn` +1) or against it (-1), from the x axis.
fn arc_about(center: [f64; 2], turn: f64, radius: f64, start: f64, end: f64) -> Curve {
    Curve::Arc {
        center: [center[0], center[1], 0.0],
        axis: [0.0, 0.0, turn],
        reference: [1.0, 0.0, 0.0],
        radius,
        start,
        end,
    }
}

/// The area a profile of lines and arcs in the plane z = 0 bounds, its holes running
/// clockwise: Green's theorem, half the integral of x dy - y dx round every curve, exactly.
fn area_bounded(profile: &[Curve]) -> f64 {
    let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    profile
        .iter()
        .map(|c| match c {
            Curve::Line { start, end } => 0.5 * cross([start[0], start[1]], [end[0], end[1]]),
            Curve::Arc {
                center,
                axis,
                reference,
                radius,
                start,
                end,
            } => {
                let (u, s) = (reference, axis[2]);
                let v = [-u[1] * s, u[0] * s];
                let at = |t: f64| {
                    [
                        radius * (det::cos(t) * u[0] + det::sin(t) * v[0]),
                        radius * (det::cos(t) * u[1] + det::sin(t) * v[1]),
                    ]
                };
                let (p, q) = (at(*start), at(*end));
                let chord = [q[0] - p[0], q[1] - p[1]];
                0.5 * (cross([center[0], center[1]], chord) + radius * radius * s * (end - start))
            }
            Curve::Nurbs { .. } => panic!("{c:?}"),
        })
        .sum()
}

/// #9216: three holes of a profile touch at one point, where a circle and a line are tangent
/// to the outer circle: the r 3.5 hole below the line and the two slits between the line and
/// the r 60 circle either side. The sketch solver left the r 3.5 circle 2.6e-8 off the point,
/// so the curves end there up to 2.6e-8 apart. The r 3.5 hole is one loop with the slit it
/// touches, so its wall is one full cylinder whose seam edge stands at the point, 2.6e-8 from
/// the vertex there; the slits' tips stand beside the seam on walls of their own. 0.27.0 built
/// this extrusion; face test 36 refused it.
#[test]
fn holes_touching_at_a_tangent_point_extrude_to_a_valid_solid() {
    rig_fixes();
    let p = [
        arc_about(
            [0.0, 0.0],
            1.0,
            60.0,
            -4.440892098500626e-16,
            0.8410686705679303,
        ),
        line([40.0, 44.721359549995796, 0.0], [40.0, 60.0, 0.0]),
        line([40.0, 60.0, 0.0], [39.2, 60.0, 0.0]),
        line([39.2, 60.0, 0.0], [39.2, 45.424222613050844, 0.0]),
        arc_about([0.0, 0.0], 1.0, 60.0, 0.8588172718823294, FRAC_PI_2),
        arc_about([0.0, 0.0], 1.0, 60.0, FRAC_PI_2, 2.282775381707464),
        line([-39.2, 45.424222613050844, 0.0], [-39.2, 60.0, 0.0]),
        line([-39.2, 60.0, 0.0], [-40.0, 60.0, 0.0]),
        line([-40.0, 60.0, 0.0], [-40.0, 44.721359549995796, 0.0]),
        arc_about([0.0, 0.0], 1.0, 60.0, 2.300523983021863, PI),
        arc_about([0.0, 0.0], 1.0, 60.0, PI, 4.211519448788037),
        line(
            [-28.81130658186081, -52.629921271516494, 0.0],
            [-2.0648102791373195, -67.27181102503482, 0.0],
        ),
        arc_about(
            [2.589620916414858e-08, -63.50000000057623],
            1.0,
            4.3,
            4.211519448787992,
            5.213258512796999,
        ),
        line(
            [2.0648103340060695, -67.27181102335074, 0.0],
            [28.81130662478856, -52.629921248016466, 0.0],
        ),
        arc_about([0.0, 0.0], 1.0, 60.0, 5.213258512796996, TAU),
        arc_about(
            [0.0, 0.0],
            -1.0,
            59.2,
            -10.494704755967625,
            -5.213258512796996,
        ),
        arc_about(
            [0.0, 0.0],
            -1.0,
            59.2,
            -5.213258512796996,
            -4.712388980792504,
        ),
        arc_about(
            [0.0, 0.0],
            -1.0,
            59.2,
            -4.712388980792504,
            -4.211519448788038,
        ),
        arc_about([0.0, 0.0], 1.0, 60.0, 4.375000755112054, 4.671916535172597),
        arc_about([0.0, 0.0], 1.0, 60.0, 4.671916535172597, 4.71238898038469),
        line(
            [-1.1021821192326178e-14, -60.0, 0.0],
            [-2.4979991726557813, -60.0, 0.0],
        ),
        arc_about(
            [2.589620916414858e-08, -63.50000000057623],
            1.0,
            4.3,
            2.1906671803402036,
            3.591648595026369,
        ),
        line(
            [-3.8718178779954653, -65.37056839523703, 0.0],
            [-19.861421682738087, -56.6173465356728, 0.0],
        ),
        arc_about([0.0, 0.0], 1.0, 60.0, 4.7528614264124105, 5.04977720647299),
        line(
            [19.861421728918845, -56.61734651947255, 0.0],
            [3.871817931313502, -65.3705683920792, 0.0],
        ),
        arc_about(
            [2.589620916414858e-08, -63.50000000057623],
            1.0,
            4.3,
            5.833129366558602,
            7.234110780429176,
        ),
        line(
            [2.4979992244482014, -60.0, 0.0],
            [2.589620712709006e-08, -60.00000000057623, 0.0],
        ),
        arc_about(
            [2.589620916414858e-08, -63.50000000057623],
            -1.0,
            3.5,
            -7.853981633974484,
            -5.2132585127969975,
        ),
        arc_about(
            [2.589620916414858e-08, -63.50000000057623],
            -1.0,
            3.5,
            -5.2132585127969975,
            -4.211519448787993,
        ),
        arc_about(
            [2.589620916414858e-08, -63.50000000057623],
            -1.0,
            3.5,
            -4.211519448787993,
            -1.5707963267948974,
        ),
        arc_about([0.0, 0.0], 1.0, 60.0, 4.712388980816293, 4.7528614264124105),
    ];
    let open = |run: &[usize]| {
        let pieces: Vec<Curve> = run.iter().map(|&i| p[i].clone()).collect();
        join_arcs(&pieces, Join::Open, JOIN).unwrap()
    };
    let c = |i: usize| p[i].clone();
    // The arcs on one circle joined as SolidCraft joins them (one wall per circle): the outer
    // loop, the r 59.2 hole (a whole circle), the two slits and, in the second slit's loop
    // (which runs round the r 3.5 hole from the point it touches), the r 3.5 circle.
    let profile = [
        c(1),
        c(2),
        c(3),
        open(&[4, 5]),
        c(6),
        c(7),
        c(8),
        open(&[9, 10]),
        c(11),
        c(12),
        c(13),
        open(&[14, 0]),
        join_arcs(&p[15..18], Join::ClosedAtFrameStart, JOIN).unwrap(),
        open(&[18, 19]),
        c(20),
        c(21),
        c(22),
        c(24),
        c(25),
        c(26),
        open(&[27, 28, 29]),
        open(&[30, 23]),
    ];
    let b = extrude(&profile, Z, 3.0, 0.0, DraftCorner::default(), true).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // A wall per curve and two caps; an edge up each wall's join and round each cap; on each
    // cap twelve vertices round the outside, the r 59.2 circle's seam vertex, and seven round
    // the slits and the r 3.5 circle, which share the point they touch at.
    assert_eq!(b.counts().unwrap(), [24, 66, 40]);
    assert_eq!(b.to_record().unwrap().0.shells.len(), 1);
    let want = 3.0 * area_bounded(&p);
    assert!(rel(b.volume(1e-10).unwrap(), want) < 1e-9, "{want}");
}

/// #24569: the inside of a 58.3 x 67.3 frame less an L-shaped strip and a slot, with two r 5
/// circles cut out that touch the frame's sides from inside, at x = 0 and x = 58.3. The outer
/// loop runs up each side to the point a circle touches, round that circle, and on up the side;
/// the strip ends 5e-12 short of the right side, as the sketch solver left it. Each profile
/// (both circles, only the right one, only the left one), with the circles given clockwise or
/// counterclockwise and the list starting at the frame or at a circle (so the loop also arrives
/// at the touch point along a circle), extruded 20 is one closed solid of 20 times the area the
/// profile bounds with the circles cut out, not added. Every case is run before any fails.
#[test]
fn a_loop_round_circles_touching_its_sides_from_inside_cuts_them_out() {
    rig_fixes();
    let (y, r) = (45.3, 5.0);
    let slot = [
        arc_about([29.15, 45.3], -1.0, 6.0, PI, TAU),
        line([35.15, 45.3, 0.0], [35.15, 20.3, 0.0]),
        arc_about([29.15, 20.3], -1.0, 6.0, 0.0, PI),
        line([23.15, 20.3, 0.0], [23.15, 45.3, 0.0]),
    ];
    // The profile, its circles turning `turn` (-1 clockwise, +1 counterclockwise) from the
    // point they touch, and the index of its first circle.
    let profile = |left: bool, right: bool, turn: f64| {
        let mut p = vec![
            line([0.0, 0.0, 0.0], [24.0, 0.0, 0.0]),
            line([24.0, 0.0, 0.0], [24.0, 8.0, 0.0]),
            line([24.0, 8.0, 0.0], [53.3, 8.0, 0.0]),
            line([53.3, 8.0, 0.0], [53.3, 37.3, 0.0]),
            line([53.3, 37.3, 0.0], [58.29999999999493, 37.3, 0.0]),
        ];
        if right {
            p.push(line([58.29999999999493, 37.3, 0.0], [58.3, y, 0.0]));
            p.push(arc_about([58.3 - r, y], turn, r, 0.0, TAU));
            p.push(line([58.3, y, 0.0], [58.3, 67.3, 0.0]));
        } else {
            p.push(line([58.29999999999493, 37.3, 0.0], [58.3, 67.3, 0.0]));
        }
        p.push(line([58.3, 67.3, 0.0], [0.0, 67.3, 0.0]));
        if left {
            p.push(line([0.0, 67.3, 0.0], [0.0, y, 0.0]));
            p.push(arc_about([r, y], turn, r, PI, 3.0 * PI));
            p.push(line([0.0, y, 0.0], [0.0, 0.0, 0.0]));
        } else {
            p.push(line([0.0, 67.3, 0.0], [0.0, 0.0, 0.0]));
        }
        p.extend(slot.iter().cloned());
        let first = if right { 6 } else { 8 };
        (p, first)
    };
    let mut failed = Vec::new();
    for (left, right) in [(true, true), (false, true), (true, false)] {
        // The area with the circles cut out: clockwise circles are holes in Green's theorem.
        let want = 20.0 * area_bounded(&profile(left, right, -1.0).0);
        for turn in [-1.0, 1.0] {
            for from_circle in [false, true] {
                let (mut p, first) = profile(left, right, turn);
                if from_circle {
                    p.rotate_left(first);
                }
                let case =
                    format!("left {left}, right {right}, turn {turn}, from circle {from_circle}");
                let b = match extrude(&p, Z, 20.0, 0.0, DraftCorner::default(), true) {
                    Ok(b) => b,
                    Err(e) => {
                        failed.push(format!("{case}: {e:?}"));
                        continue;
                    }
                };
                let report = b.check(CheckLevel::All).unwrap();
                if !report.is_valid() {
                    failed.push(format!("{case}: {}", report.text));
                    continue;
                }
                // A wall per curve and two caps; round each cap an edge per curve, and up the
                // walls an edge at each of the profile's points (the outer loop's 8, a point per
                // circle, the slot's 4) and one more where each circle closes on itself; each
                // point on both caps.
                let circles = usize::from(left) + usize::from(right);
                let (curves, points) = (p.len(), 12 + circles);
                let counts = b.counts().unwrap();
                let shells = b.to_record().unwrap().0.shells.len();
                let want_counts = [curves + 2, 2 * curves + points + circles, 2 * points];
                if counts != want_counts || shells != 1 {
                    failed.push(format!("{case}: counts {counts:?}, shells {shells}"));
                    continue;
                }
                let got = b.volume(1e-10).unwrap();
                // Written to accept, so a NaN volume fails.
                let close = rel(got, want) < 1e-9;
                if !close {
                    failed.push(format!("{case}: volume {got}, want {want}"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn arcs_on_one_circle_and_curves_meeting_are_answered_certified() {
    rig_fixes();
    let [a, b] = <[Curve; 2]>::try_from(halves()).unwrap();
    let one = arcs_on_one_circle(&a, &b, JOIN).unwrap().unwrap();
    assert_eq!((one.circle, one.frame), (Verdict::Yes, Verdict::Yes));
    let [p, q] = <[Curve; 2]>::try_from(two_frames()).unwrap();
    let other = arcs_on_one_circle(&p, &q, JOIN).unwrap().unwrap();
    assert_eq!((other.circle, other.frame), (Verdict::Yes, Verdict::No));
    // A line is no arc.
    assert_eq!(
        arcs_on_one_circle(&a, &line([0.0; 3], [1.0, 0.0, 0.0]), JOIN).unwrap(),
        None
    );
    assert_eq!(curves_meet(&a, &b, JOIN).unwrap(), Verdict::Yes);
    assert_eq!(curves_meet(&b, &b, JOIN).unwrap(), Verdict::No);
}

#[test]
fn a_moved_arc_is_refused() {
    rig_fixes();
    // The second half moved off the circle by 1e-3: on another circle, and not joined.
    let moved = Curve::Arc {
        center: [1e-3, 0.0, 0.0],
        axis: Z,
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start: PI,
        end: TAU,
    };
    let [a, _] = <[Curve; 2]>::try_from(halves()).unwrap();
    let off = arcs_on_one_circle(&a, &moved, JOIN).unwrap().unwrap();
    assert_eq!(off.circle, Verdict::No);
    assert_eq!(
        join_arcs(&[a.clone(), moved], Join::ClosedAtFrameStart, JOIN),
        Err(Error::Argument)
    );
    // Four halves meet round the run but turn twice: no closed join drops a turn.
    let twice = [
        halves(),
        vec![
            arc5([1.0, 0.0, 0.0], TAU, 3.0 * PI),
            arc5([1.0, 0.0, 0.0], 3.0 * PI, 2.0 * TAU),
        ],
    ]
    .concat();
    assert_eq!(
        join_arcs(&twice, Join::ClosedAtFrameStart, JOIN),
        Err(Error::Argument)
    );
    // A line in the run.
    assert_eq!(
        join_arcs(&[a, line([0.0; 3], [1.0, 0.0, 0.0])], Join::Open, JOIN),
        Err(Error::Argument)
    );
}

/// A disc of radius 1 about the x axis through the origin.
fn rod() -> Vec<Curve> {
    vec![circle([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0)]
}

#[test]
fn a_path_left_undecided_is_refused_naming_its_piece() {
    rig_fixes();
    // Two lines whose ends are exactly the path gap (1e-9) apart: the kernel cannot decide
    // whether they meet, so it cannot prove the path straight, round or end to end. With
    // `Follow` that is refused, not fitted by the curve sweep.
    let path = vec![
        line([0.0; 3], [5.0, 0.0, 0.0]),
        line([5.0, 1e-9, 0.0], [10.0, 1e-9, 0.0]),
    ];
    let got = sweep_placed(&rod(), &path, SweepFrame::Follow, true);
    assert_eq!(
        got.err(),
        Some(Error::PathUndecided {
            piece: 1,
            check: PathCheck::Gap
        })
    );
}

#[test]
fn a_path_whose_pieces_do_not_meet_is_refused_before_the_curve_sweep() {
    rig_fixes();
    // A line, then a quarter arc starting 1e-4 off its end: no exact shape, and the curve
    // sweep would join across the gap. Refused at join 0, in both frames.
    let path = vec![
        line([0.0; 3], [10.0, 0.0, 0.0]),
        Curve::Arc {
            center: [10.0, 10.0 + 1e-4, 0.0],
            axis: Z,
            reference: [0.0, -1.0, 0.0],
            radius: 10.0,
            start: 0.0,
            end: FRAC_PI_2,
        },
    ];
    for frame in [SweepFrame::Follow, SweepFrame::Translate] {
        let got = sweep_placed(&rod(), &path, frame, true);
        assert_eq!(got.err(), Some(Error::PathGap { join: 0 }), "{frame:?}");
    }
}

#[test]
fn the_route_taken_is_reported() {
    rig_fixes();
    let route = |path: &[Curve], frame| sweep_placed(&rod(), path, frame, true).unwrap().2;
    let straight = [
        line([0.0; 3], [4.0, 0.0, 0.0]),
        line([4.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
    ];
    assert_eq!(route(&straight, SweepFrame::Follow), SweepRoute::Line);
    let quarter = [Curve::Arc {
        center: [0.0, 10.0, 0.0],
        axis: Z,
        reference: [0.0, -1.0, 0.0],
        radius: 10.0,
        start: 0.0,
        end: FRAC_PI_2,
    }];
    assert_eq!(route(&quarter, SweepFrame::Follow), SweepRoute::Arc);
    let bent = [
        line([0.0; 3], [10.0, 0.0, 0.0]),
        Curve::Arc {
            center: [10.0, 10.0, 0.0],
            axis: Z,
            reference: [0.0, -1.0, 0.0],
            radius: 10.0,
            start: 0.0,
            end: FRAC_PI_2,
        },
    ];
    assert_eq!(route(&bent, SweepFrame::Follow), SweepRoute::Segments);
    // A quadratic B-spline path: the curve sweep, in either frame.
    let spline = [Curve::Nurbs {
        degree: 2,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [5.0, 0.0, 0.0, 1.0],
            [10.0, 3.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    }];
    assert_eq!(
        route(&spline, SweepFrame::Follow),
        SweepRoute::Curve(SweepFrame::Follow)
    );
    assert_eq!(
        route(&spline, SweepFrame::Translate),
        SweepRoute::Curve(SweepFrame::Translate)
    );
}

#[test]
fn a_closed_path_whose_ends_are_almost_meeting_is_refused() {
    rig_fixes();
    // sweep_round_a_closed_path with its closing join opened by 1e-7: neither closed to the path
    // gap nor apart by more than 1e-6, so not stitched shut.
    let Op::Sweep(profile, mut path, frame, cap) = case("sweep_round_a_closed_path").op else {
        panic!()
    };
    let n = path.len();
    path[n - 1] = line([-22.0, -20.0, 0.0], [-1e-7, -20.0, 0.0]);
    assert_eq!(
        sweep_placed(&profile, &path, frame, cap).err(),
        Some(Error::PathGap { join: n - 1 })
    );
}

/// The closed foot profile in the plane y = 21 (x across the path at x = -0.25, z up): a
/// pentagon, drawn as its five sides or, `split`, as ten lines with the bottom split three times
/// and the two 45 degree chamfers split once and twice (the upper chamfer's points sit 0.25 along
/// it either side of the path, as a sketch offset leaves them).
fn foot_profile(split: bool) -> Vec<Curve> {
    let s = 0.25 * std::f64::consts::FRAC_1_SQRT_2;
    let c = 0.7 + 0.25 * (2f64.sqrt() - 1.0);
    let pts: Vec<[f64; 2]> = if split {
        vec![
            [-1.25, 0.0],
            [-0.25, 0.0],
            [2.6, 0.0],
            [2.15 + c, 0.0],
            [2.15 + c - s, s],
            [2.15, c],
            [2.15, c + 1.8],
            [-0.25 + s, c + 4.2 - s],
            [-0.25, c + 4.2],
            [-1.25, c + 5.2],
        ]
    } else {
        vec![
            [-1.25, 0.0],
            [2.15 + c, 0.0],
            [2.15, c],
            [2.15, c + 1.8],
            [-1.25, c + 5.2],
        ]
    };
    let pts: Vec<[f64; 3]> = pts.iter().map(|p| [p[0], 21.0, p[1]]).collect();
    polygon(&pts)
}

/// The 42 mm square with corners of radius 4 about (3.75, 3.75) and the other three corners
/// of a 34 mm square from it, z = 0, starting half way along its side x = -0.25 and running
/// counter-clockwise seen from below (down that side first).
fn rounded_square_path() -> Vec<Curve> {
    let arc = |center: [f64; 2], reference: [f64; 2]| Curve::Arc {
        center: [center[0], center[1], 0.0],
        axis: Z,
        reference: [reference[0], reference[1], 0.0],
        radius: 4.0,
        start: 0.0,
        end: FRAC_PI_2,
    };
    vec![
        line([-0.25, 21.0, 0.0], [-0.25, 3.75, 0.0]),
        arc([3.75, 3.75], [-1.0, 0.0]),
        line([3.75, -0.25, 0.0], [37.75, -0.25, 0.0]),
        arc([37.75, 3.75], [0.0, -1.0]),
        line([41.75, 3.75, 0.0], [41.75, 37.75, 0.0]),
        arc([37.75, 37.75], [1.0, 0.0]),
        line([37.75, 41.75, 0.0], [3.75, 41.75, 0.0]),
        arc([3.75, 37.75], [0.0, 1.0]),
        line([-0.25, 37.75, 0.0], [-0.25, 21.0, 0.0]),
    ]
}

/// A 41.5 x 41.5 x 35 box cut by the foot profile swept round its rounded square path.
fn box_cut_by_the_foot(split: bool) -> Body {
    let (tool, _, route) = sweep_placed(
        &foot_profile(split),
        &rounded_square_path(),
        SweepFrame::Follow,
        true,
    )
    .unwrap();
    assert_eq!(route, SweepRoute::Curve(SweepFrame::Follow));
    let bin = make_box([0.0; 3], [41.5, 41.5, 35.0]).unwrap();
    solidcore_ops::boolean::boolean(bin, tool, solidcore_ops::boolean::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// T-2272: a profile's run of collinear lines sweeps as one line. The curve sweep joins the
/// profile with one knot span per line and makes a face only where it turns a corner, so the
/// upper chamfer's three lines (3.14, 0.25 and 1.41 mm) were one face whose parameter speed
/// jumped 12.6 and 5.7 times at its hidden knots. Round each corner the box's side crosses that
/// face from where it grazes it (the chamfer's circle of radius 3.75 about the corner's centre,
/// the distance to the side) to its top, across both creases, and the boolean fitted that trim
/// with near-kinks: SMLib's check refused 8 of them (test 13, a radius of curvature of 9e-6
/// against 1.2e-4). Split or not, the profile is the same pentagon, so the cut is the same
/// solid: it passes the check and has the volume and the faces of the unsplit profile's cut.
#[test]
fn a_run_of_collinear_profile_lines_sweeps_as_one_line() {
    rig_fixes();
    let split = box_cut_by_the_foot(true);
    let report = split.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let whole = box_cut_by_the_foot(false);
    assert!(whole.check(CheckLevel::All).unwrap().is_valid());
    let (v_split, v_whole) = (split.volume(1e-12).unwrap(), whole.volume(1e-12).unwrap());
    assert!(rel(v_split, v_whole) < 1e-9, "{v_split} against {v_whole}");
    assert_eq!(split.counts().unwrap(), whole.counts().unwrap());
}

/// The profile of #24492's sweep where it reaches the last corner, square to +x in the plane
/// x = -233.719: a 27 x 12.3 rectangle (y from -117 to -90, z from 248.7 to 261) with its corner
/// at y = -90, z = 248.7 cut by a 45 degree side 10 x 10, from (-100, 248.7) to (-90, 258.7).
fn slanted_profile() -> Vec<Curve> {
    let x = -233.719;
    polygon(&[
        [x, -97.0, 261.0],
        [x, -117.0, 261.0],
        [x, -117.0, 248.7],
        [x, -100.0, 248.7],
        [x, -90.0, 258.7],
        [x, -90.0, 261.0],
    ])
}

/// The slanted profile swept along the path of #24492's last run, 1 mm above the profile's top
/// at y = -97, z = 262: along +x from x = -233.719 to x = -204, drawn as one line or (`split`)
/// as the 7.719 mm lead SolidCraft's sweep along edges adds before a corner and the 22 mm edge
/// after it, then a quarter circle of radius 10 about (-204, -87, 262) as a rational B-spline (so
/// the path is no chain of lines and arcs and takes the curve sweep). Then what lies behind the
/// corner's mitre is taken away: the plane through the corner (-226, -97, 262) and the ends of
/// the slanted wall's measured trim, (-233, -90, 258.7) and (-223, -100, 248.7), which crosses
/// that wall across the split's joint at x = -226.
fn slanted_sweep_cut_back(split: bool) -> Body {
    let (y, z) = (-97.0, 262.0);
    let quarter = Curve::Nurbs {
        degree: 2,
        points: vec![
            [-204.0, y, z, 1.0],
            [-194.0, y, z, std::f64::consts::FRAC_1_SQRT_2],
            [-194.0, y + 10.0, z, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    };
    let mut path = if split {
        vec![
            line([-233.719, y, z], [-226.0, y, z]),
            line([-226.0, y, z], [-204.0, y, z]),
        ]
    } else {
        vec![line([-233.719, y, z], [-204.0, y, z])]
    };
    path.push(quarter);
    let (tool, _, route) =
        sweep_placed(&slanted_profile(), &path, SweepFrame::Follow, true).unwrap();
    assert_eq!(route, SweepRoute::Curve(SweepFrame::Follow));
    // the mitre plane: through the corner c, spanned by e1 and e2 (unit, square to each other)
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let unit = |a: [f64; 3]| {
        let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        [a[0] / l, a[1] / l, a[2] / l]
    };
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let c = [-226.0, y, z];
    let (p1, p2) = ([-233.0, -90.0, 258.7], [-223.0, -100.0, 248.7]);
    let normal = unit(cross(sub(p2, p1), sub(c, p1)));
    let e1 = unit(sub(p2, p1));
    let e2 = cross(normal, e1);
    let at = |s: f64, t: f64| {
        [
            c[0] + s * e1[0] + t * e2[0],
            c[1] + s * e1[1] + t * e2[1],
            c[2] + s * e1[2] + t * e2[2],
        ]
    };
    // towards the side of the plane the path starts on
    let to_start = sub([-233.719, y, z], c);
    let side = normal[0] * to_start[0] + normal[1] * to_start[1] + normal[2] * to_start[2];
    let behind = extrude(
        &polygon(&[
            at(-100.0, -100.0),
            at(100.0, -100.0),
            at(100.0, 100.0),
            at(-100.0, 100.0),
        ]),
        normal.map(|n| n * side.signum()),
        100.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    solidcore_ops::boolean::boolean(tool, behind, solidcore_ops::boolean::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// #24492: a path's run of collinear lines sweeps as one line. The curve sweep joins its path
/// with one knot span per piece, so a 7.719 mm line and a 22 mm line in a row swept walls whose
/// parameter speed jumped 2.85 times at the hidden knot: smooth in space, creased in their own
/// UV. The mitre crosses the crease at x = -226; on the top face (z = 261) its trim ended on the
/// crease with a near-kink there, and SMLib's check refused it (test 13, a radius of curvature of
/// 1.8e-5 against 1e-4). In SolidCraft the same crease refused the slanted wall's trim.
///
/// Split or not, the path is the same line and arc, so both are the same solid, and that solid
/// is known in closed form. The profile (area A = 27 x 12.3 - 50 = 282.1, its centroid at
/// yc = (332.1 (-103.5) - 50 (-280 / 3)) / A) lies wholly at y < -89.281, so the mitre
/// x + y = -323 cuts every point of it on the straight part, taking a length of -89.281 - y
/// there. By Pappus: V = A (29.719 + (pi / 2)(-87 - yc) - (-89.281 - yc)). The faces are the
/// profile's six sides along the line and along the arc, the mitre and the end cap (14); the
/// edges are the mitre's, the joint section's and the end cap's six each and the six sides'
/// two lengthwise edges each (30); the vertices are the three sections' six each (18).
#[test]
fn a_run_of_collinear_path_lines_sweeps_as_one_line() {
    rig_fixes();
    let area = 27.0 * 12.3 - 50.0;
    let yc = (332.1 * -103.5 - 50.0 * (-280.0 / 3.0)) / area;
    let volume = area * (29.719 + FRAC_PI_2 * (-87.0 - yc) - (-89.281 - yc));
    for split in [true, false] {
        let body = slanted_sweep_cut_back(split);
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "split {split}: {report}");
        let v = body.volume(1e-12).unwrap();
        assert!(rel(v, volume) < 1e-9, "split {split}: {v} against {volume}");
        assert_eq!(body.counts().unwrap(), [14, 30, 18], "split {split}");
    }
}

/// The faces of a 10 mm box named by record index through its `Order`: the plane z = 5 (its
/// normal at length 2) sections the four side faces in one curve each, at z = 5, and misses the
/// top and bottom; an index past the record's faces and a normal of no length are refused.
#[test]
fn a_box_s_record_faces_section_at_their_index() {
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (record, order) = b.to_record().unwrap();
    assert_eq!(record.faces.len(), 6);
    let mut cut = 0;
    for i in 0..6 {
        match face_section(&b, &order, i, [0.0, 0.0, 5.0], [0.0, 0.0, 2.0], 1e-6) {
            Ok(curves) => {
                assert_eq!(curves.len(), 1, "face {i}");
                let Curve::Nurbs { points, .. } = &curves[0].0 else {
                    panic!("face {i}: {:?}", curves[0].0)
                };
                assert!(points.iter().all(|p| (p[2] / p[3] - 5.0).abs() < 1e-9));
                cut += 1;
            }
            Err(e) => assert_eq!(e, Error::Empty, "face {i}"),
        }
    }
    assert_eq!(cut, 4);
    let at = |i, n| face_section(&b, &order, i, [0.0, 0.0, 5.0], n, 1e-6);
    assert_eq!(at(6, Z), Err(Error::Argument), "an index past the faces");
    assert_eq!(
        at(0, [0.0; 3]),
        Err(Error::Argument),
        "a normal of no length"
    );
}

/// A segment over a 10 mm box projected down (the direction at length 3) lands on two record
/// faces, the top at z = 10 and the bottom at z = 0: a parallel projection onto a face is onto
/// that face's own surface (`SmBrep::CreateParallelProjectionCurves`), whatever lies between;
/// the side faces take none of it. An index past the record's faces and a direction of no length
/// are refused.
#[test]
fn a_segment_projects_onto_a_box_s_record_face_at_its_index() {
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let (_, order) = b.to_record().unwrap();
    let seg = [line([2.0, 3.0, 20.0], [8.0, 3.0, 20.0])];
    let landed: Vec<_> = (0..6)
        .filter_map(|i| project_curves(&b, &order, i, &seg, [0.0, 0.0, -3.0], 1e-6).ok())
        .collect();
    assert_eq!(landed.len(), 2, "the top and the bottom");
    let mut heights: Vec<f64> = landed
        .iter()
        .map(|on_face| {
            let Curve::Nurbs { points, .. } = &on_face[0].0 else {
                panic!("{:?}", on_face[0].0)
            };
            let z = points[0][2] / points[0][3];
            assert!(points.iter().all(|p| (p[2] / p[3] - z).abs() < 1e-9));
            z
        })
        .collect();
    heights.sort_by(f64::total_cmp);
    assert!(
        (heights[0] - 0.0).abs() < 1e-9 && (heights[1] - 10.0).abs() < 1e-9,
        "{heights:?}"
    );
    let at = |i, d| project_curves(&b, &order, i, &seg, d, 1e-6);
    assert_eq!(at(6, Z), Err(Error::Argument), "an index past the faces");
    assert_eq!(
        at(0, [0.0; 3]),
        Err(Error::Argument),
        "a direction of no length"
    );
}

/// The x range of record face `face`'s corners.
fn corners_x(record: &solidcore_record::brep::Brep, face: usize) -> [f64; 2] {
    let xs: Vec<f64> = record
        .edges
        .iter()
        .filter(|e| e.uses.iter().any(|u| u.face as usize == face))
        .flat_map(|e| e.vertices)
        .map(|v| record.vertices[v as usize].point[0])
        .collect();
    [
        xs.iter().copied().fold(f64::INFINITY, f64::min),
        xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    ]
}

/// Two lines from x = 0 to 5 and on to 10 at height `z`, the corners at `y`.
fn two_lines(y: [f64; 3], z: f64) -> Vec<Curve> {
    vec![
        line([0.0, y[0], z], [5.0, y[1], z]),
        line([5.0, y[1], z], [10.0, y[2], z]),
    ]
}

/// A sheet lofted through three sections of two lines each, whose corners move differently from
/// one section to the next (the middle one unevenly, so each column's chords differ), is one
/// skin: its two faces share the seam between them (tangency-labs/solidcraft#14048, where each
/// column skinned on its own took parameters of its own and the seams parted). Each face is
/// traced to its one column, the face between the first lines lying over x 0…5 and the other
/// over x 5…10: curves `k`, `2 + k` and `4 + k`.
#[test]
fn a_loft_sheet_s_columns_share_their_seams() {
    let sections = [
        two_lines([0.0, 0.0, 0.0], 0.0),
        two_lines([1.0, 6.0, 3.0], 5.0),
        two_lines([0.0, 2.0, 0.0], 10.0),
    ];
    let (b, sources) = loft_sheet(&sections, 2).unwrap();
    assert_eq!(b.counts().unwrap(), [2, 7, 6], "two faces sharing one seam");
    let (record, _) = b.to_record().unwrap();
    assert_eq!(record.edges.iter().filter(|e| e.uses.len() == 1).count(), 6);
    let sources = sources.expect("traced");
    assert_eq!(sources.len(), 2, "{sources:?}");
    for (f, curves) in sources.into_iter().enumerate() {
        let k = curves.first().copied().unwrap_or(9) % 2;
        assert_eq!(curves, [k, 2 + k, 4 + k], "face {f}");
        let want = [5.0 * k as f64, 5.0 * k as f64 + 5.0];
        let got = corners_x(&record, f);
        assert!(
            (got[0] - want[0]).abs() < 1e-9 && (got[1] - want[1]).abs() < 1e-9,
            "face {f}, column {k}: x {got:?}"
        );
    }
}

/// Two sections, each a line drawn as two halves of equal length, lofted as one sheet: each
/// section's halves continue each other at the same speed, so the skin has no corner there and
/// the flat strip is one face, traced to all four curves.
#[test]
fn a_loft_sheet_face_across_columns_is_traced_to_each() {
    let sections = [two_lines([0.0; 3], 0.0), two_lines([0.0; 3], 5.0)];
    let (b, sources) = loft_sheet(&sections, 1).unwrap();
    assert_eq!(b.counts().unwrap(), [1, 4, 4]);
    assert_eq!(sources, Some(vec![vec![0, 1, 2, 3]]));
}

/// Squares of side 10, 8 and 10 at z = 0, 5 and 10 lofted as one sheet: a closed band of four
/// faces, one for each side and traced to that side in every section, joined at the four corner
/// seams; only the two squares are free.
#[test]
fn a_loft_sheet_through_closed_sections_is_a_band() {
    let sections = [
        square(0.0, 0.0, 10.0, 0.0),
        square(1.0, 1.0, 8.0, 5.0),
        square(0.0, 0.0, 10.0, 10.0),
    ];
    let (b, sources) = loft_sheet(&sections, 2).unwrap();
    assert_eq!(b.counts().unwrap(), [4, 12, 8]);
    let (record, _) = b.to_record().unwrap();
    assert_eq!(record.edges.iter().filter(|e| e.uses.len() == 1).count(), 8);
    let sources = sources.expect("traced");
    let mut sides: Vec<usize> = sources
        .iter()
        .map(|curves| {
            let k = curves.first().copied().unwrap_or(99);
            assert_eq!(curves, &[k, 4 + k, 8 + k], "one side in every section");
            k
        })
        .collect();
    sides.sort_unstable();
    assert_eq!(sides, [0, 1, 2, 3], "one side a face: {sources:?}");
}

/// A square lofted to the square turned 45° (its corners at the first one's side midpoints) is a
/// band of four twisted walls, each between one side of each section; every side is used once.
#[test]
fn a_loft_sheet_to_a_turned_square_is_a_band() {
    let diamond = polygon(&[
        [5.0, 0.0, 5.0],
        [10.0, 5.0, 5.0],
        [5.0, 10.0, 5.0],
        [0.0, 5.0, 5.0],
    ]);
    let (b, sources) = loft_sheet(&[square(0.0, 0.0, 10.0, 0.0), diamond], 1).unwrap();
    assert_eq!(b.counts().unwrap(), [4, 12, 8]);
    let sources = sources.expect("traced");
    for curves in &sources {
        assert!(
            curves.len() == 2 && curves[0] < 4 && curves[1] >= 4,
            "one side of each section: {sources:?}"
        );
    }
    let mut all = sources.concat();
    all.sort_unstable();
    assert_eq!(all, (0..8).collect::<Vec<_>>());
}

/// A loft sheet needs two sections or more, of one count of curves, and a degree of 1 to 3.
#[test]
fn a_loft_sheet_refuses_bad_sections() {
    let one = two_lines([0.0; 3], 0.0);
    let other = two_lines([1.0; 3], 5.0);
    assert_eq!(
        loft_sheet(std::slice::from_ref(&one), 1).err(),
        Some(Error::Argument)
    );
    assert_eq!(
        loft_sheet(&[one.clone(), other[..1].to_vec()], 1).err(),
        Some(Error::Argument),
        "counts differ"
    );
    assert_eq!(
        loft_sheet(&[one.clone(), other.clone()], 0).err(),
        Some(Error::Argument)
    );
    assert_eq!(
        loft_sheet(&[one.clone(), other.clone()], 4).err(),
        Some(Error::Argument)
    );
    assert_eq!(
        loft_sheet(&[vec![], vec![]], 1).err(),
        Some(Error::Argument)
    );
}

/// A loft's end square to its section's plane, with `weight`.
fn square_end(weight: f64) -> LoftEnd {
    LoftEnd::Square { weight }
}

/// The valid solid `loft_with_ends` makes of `sections`.
fn lofted(sections: &[Vec<Curve>], ends: [LoftEnd; 2]) -> Body {
    rig_fixes();
    let b = loft_with_ends(sections, true, ends).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    b
}

/// A circle-to-slot loft has exact, mixed-degree rims. The match splits the circle
/// over the four original slot segments; it must close with independent planar caps.
#[test]
fn planar_g1_circle_to_slot_keeps_the_original_caps() {
    use solidcore_ops::stitch::{open_edges, sew};
    use solidcore_ops::sweep::{loft_sheet_planar_g1, LoftSection};
    use solidcore_record::{Loop2, Plane, Seg2, Vec2, Vec3};

    rig_fixes();
    let section = |y, z, segs| LoftSection {
        plane: Plane {
            origin: Vec3::new(0.0, y, z),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        },
        segs,
    };
    let v = Vec2::new;
    let a = section(0.0, 0.0, Loop2::circle(v(0.0, 0.0), 10.0).segs);
    let b = section(
        6.0,
        30.0,
        vec![
            Seg2::Line {
                a: v(-10.0, -8.0),
                b: v(10.0, -8.0),
            },
            Seg2::Arc {
                center: v(10.0, 0.0),
                radius: 8.0,
                start: -FRAC_PI_2,
                sweep: PI,
            },
            Seg2::Line {
                a: v(10.0, 8.0),
                b: v(-10.0, 8.0),
            },
            Seg2::Arc {
                center: v(-10.0, 0.0),
                radius: 8.0,
                start: FRAC_PI_2,
                sweep: PI,
            },
        ],
    );
    let cap = |s: &LoftSection| {
        let curves = s
            .segs
            .iter()
            .map(|seg| Curve::from_seg2(seg, &s.plane).unwrap())
            .collect::<Vec<_>>();
        planar_faces(&curves).unwrap()
    };
    let caps = [cap(&a), cap(&b)];
    for (end, sections) in [(0, [a.clone(), b.clone()]), (1, [b, a])] {
        let (record, sources) = loft_sheet_planar_g1(&sections, end, 0.0, true).unwrap();
        assert_eq!(record.faces.len(), 4);
        assert_eq!(sources.len(), record.faces.len());
        let mut seen = [false; 4];
        for (face, sources) in record.faces.iter().zip(sources) {
            let [solidcore_record::brep::Loop::Edges { edges }] = face.loops.as_slice() else {
                panic!("expected one edge loop per wall");
            };
            let mut slot_rims = edges.iter().filter_map(|edge| {
                let [a, b] = record.edges[edge.edge as usize]
                    .vertices
                    .map(|v| record.vertices[v as usize].point);
                ((a[2] - 30.0).abs() < 1e-10 && (b[2] - 30.0).abs() < 1e-10).then_some((a, b))
            });
            let (a, b) = slot_rims.next().unwrap();
            assert!(slot_rims.next().is_none());
            // The slot's four endpoint pairs uniquely identify its source segments.
            let slot = [(0.0, -2.0), (10.0, 6.0), (0.0, 14.0), (-10.0, 6.0)]
                .iter()
                .position(|&(x, y)| {
                    (a[0] + b[0] - 2.0 * x).abs() < 1e-10 && (a[1] + b[1] - 2.0 * y).abs() < 1e-10
                })
                .unwrap();
            assert!(!std::mem::replace(&mut seen[slot], true));
            let expected = if end == 0 { [0, slot + 1] } else { [slot, 4] };
            assert_eq!(sources, expected, "sources for slot segment {slot}");
        }
        let (sheet, _) = Body::from_record(&record, true).unwrap();
        assert_slot_rims(&sheet, &open_edges(&sheet).unwrap());
        let sewn = sew(&[&sheet, &caps[0], &caps[1]], 1e-5).unwrap();
        assert!(sewn.closed && sewn.open_edges.is_empty());
        assert!(sewn.body.check(CheckLevel::All).unwrap().is_valid());
    }
}

/// Supporting planes may intersect the other rim even when both finite caps
/// are separate. Do not require a nonzero projection on the free plane's normal.
#[test]
fn planar_g1_keeps_caps_when_their_supporting_planes_cross() {
    use solidcore_ops::stitch::sew;
    use solidcore_ops::sweep::{loft_sheet_planar_g1, LoftSection};
    use solidcore_record::{Loop2, Plane, Vec2, Vec3};

    rig_fixes();
    let rect = |w: f64| {
        Loop2::polygon(&[
            Vec2::new(-2.0, -w),
            Vec2::new(2.0, -w),
            Vec2::new(2.0, w),
            Vec2::new(-2.0, w),
        ])
        .segs
    };
    let a = LoftSection {
        plane: Plane {
            origin: Vec3::ZERO,
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        },
        segs: rect(2.0),
    };
    let cap = |s: &LoftSection| {
        planar_faces(
            &s.segs
                .iter()
                .map(|g| Curve::from_seg2(g, &s.plane).unwrap())
                .collect::<Vec<_>>(),
        )
        .unwrap()
    };
    let ca = cap(&a);
    for z in [18.749, 18.751] {
        let b = LoftSection {
            plane: Plane {
                origin: Vec3::new(0.0, 25.0, z),
                x: Vec3::new(1.0, 0.0, 0.0),
                y: Vec3::new(0.0, 0.8, 0.6),
            },
            segs: rect(2.5),
        };
        let cb = cap(&b);
        for crown in [0.0, 3.0] {
            let (record, _) =
                loft_sheet_planar_g1(&[a.clone(), b.clone()], 0, crown, true).unwrap();
            let (sheet, _) = Body::from_record(&record, true).unwrap();
            let sewn = sew(&[&sheet, &ca, &cb], 1e-5).unwrap();
            assert!(sewn.closed && sewn.open_edges.is_empty());
            assert!(sewn.body.check(CheckLevel::All).unwrap().is_valid());
        }
    }
}

/// Check the entire exported rim, not just the vertices that met during stitching.
fn assert_slot_rims(sheet: &Body, rims: &[usize]) {
    use solidcore::curve::curve::CurveKind;
    use solidcore::curve::from_parameters::from_parameters;
    use solidcore::nurbs::certificate::{on_circle, turn_about_axis, OnCircle};
    use solidcore::{Kernel, Vec3};

    let k = Kernel::default();
    let (r, _) = sheet.to_record().unwrap();
    assert_eq!(r.shells.len(), 1);
    let mut angles = [0.0_f64; 3];
    let mut line_levels = Vec::new();
    for &i in rims {
        let e = &r.edges[i];
        let input = solidcore_convert::curve(e.parameters()).unwrap();
        let edge = from_parameters(&k, &input, e.interval).unwrap();
        let CurveKind::BSpline(spline) = edge.curve.kind() else {
            panic!("expected a spline rim")
        };
        let curve = spline.gw_nurb().unwrap();
        let [a, b] = e.vertices.map(|j| {
            let [x, y, z] = r.vertices[j as usize].point;
            Vec3::new(x, y, z)
        });
        if (a.z - 30.0).abs() < 1e-10 && (a.y - b.y).abs() < 1e-10 && (a.x - b.x).abs() > 19.0 {
            // Positive weights put the entire trim in this segment's capsule.
            assert!(curve.cpts().iter().all(|q| {
                let p = q.to_euclid();
                q.w > 0.0
                    && (p.y - a.y).abs() < 1e-10
                    && (p.z - 30.0).abs() < 1e-10
                    && p.x.abs() <= 10.0 + 1e-10
            }));
            assert!((a.x.abs() - 10.0).abs() < 1e-10 && (b.x.abs() - 10.0).abs() < 1e-10);
            line_levels.push(a.y);
        } else {
            let (j, c, radius) = if a.z.abs() < 1e-10 {
                (0, Vec3::ZERO, 10.0)
            } else if a.x > 0.0 {
                (1, Vec3::new(10.0, 6.0, 30.0), 8.0)
            } else {
                (2, Vec3::new(-10.0, 6.0, 30.0), 8.0)
            };
            assert_eq!(
                on_circle(&k, curve, c, Vec3::Z, radius, 1e-10).unwrap(),
                OnCircle::Within
            );
            let turn = turn_about_axis(curve, c, Vec3::Z, e.interval)
                .unwrap()
                .unwrap();
            let (da, db) = (a - c, b - c);
            angles[j] += (turn * det::atan2(da.cross(db).z, da.dot(db))).rem_euclid(TAU);
        }
    }
    assert_eq!(rims.len(), 8);
    line_levels.sort_by(f64::total_cmp);
    assert_eq!(line_levels.len(), 2);
    for (got, want) in line_levels.into_iter().zip([-2.0, 14.0]) {
        assert!((got - want).abs() < 1e-10);
    }
    for (got, want) in angles.into_iter().zip([TAU, PI, PI]) {
        assert!((got - want).abs() < 1e-10, "sweep {got} != {want}");
    }
}

/// Two equal squares, one above the other: every point's straight way to the next section is
/// square to the planes already, so with weight 1 at both ends each row's Hermite cubic is that
/// straight way and the loft is the box, its four flat walls planes.
#[test]
fn a_loft_square_at_both_ends_between_stacked_squares_is_the_box() {
    let sections = [square(0.0, 0.0, 10.0, 0.0), square(0.0, 0.0, 10.0, 7.0)];
    let b = lofted(&sections, [square_end(1.0); 2]);
    assert!(rel(b.volume(1e-8).unwrap(), 700.0) < 1e-9);
    assert_eq!(faces(&b), 6);
    let m = b.mass_properties(1e-8).unwrap();
    assert!(rel(m.area, 2.0 * 100.0 + 4.0 * 70.0) < 1e-9, "{}", m.area);
}

/// The square of side 10 at z = 0 lofted to its copy moved 6 along x at z = 8, both ends
/// square to their planes: every row's chord is 10, so with the weights 1.2 and 0.6 a corner's
/// row is the cubic Bezier with z = 0, 4, 6, 8 and x = 0, 0, 6, 6 (the legs at the ends are
/// weight * chord / 3 along z). z rises all the way (z' = 12 - 12 v + 6 v^2 > 0), so every
/// section at a height is the square moved by x(z): the volume is the box's, 800, and the
/// centre's x is 5 + (the integral of x z' dv) / 8 with x = 6 (3 v^2 - 2 v^3), which is
/// 6 (12 - 15 + 8.4 - 2) / 8 = 2.55. A free loft is the sheared box, its centre at x = 8.
#[test]
fn a_loft_square_at_both_ends_between_shifted_squares_has_its_closed_form_centre() {
    let sections = [square(0.0, 0.0, 10.0, 0.0), square(6.0, 0.0, 10.0, 8.0)];
    let b = lofted(&sections, [square_end(1.2), square_end(0.6)]);
    let m = b.mass_properties(1e-8).unwrap();
    assert!(rel(m.volume, 800.0) < 1e-8, "{}", m.volume);
    for (got, want) in m.centroid.into_iter().zip([7.55, 5.0, 4.0]) {
        assert!((got - want).abs() < 1e-7, "{:?}", m.centroid);
    }
    // The two walls across y are flat (planes); the two along it are the curved ones.
    assert_eq!(faces(&b), 6);
    // One square end: a quadratic row, z = 0, w c / 2, 8 and x = 0, 0, 6, so with weight 0.8
    // z' = 8 and x = 6 v^2: the centre's x is 5 + 6 / 3.
    let b = lofted(&sections, [square_end(0.8), LoftEnd::Free]);
    let m = b.mass_properties(1e-8).unwrap();
    assert!(rel(m.volume, 800.0) < 1e-8, "{}", m.volume);
    assert!((m.centroid[0] - 7.0).abs() < 1e-7, "{:?}", m.centroid);
    let b = lofted(&sections, [LoftEnd::Free, square_end(0.8)]);
    let m = b.mass_properties(1e-8).unwrap();
    assert!((m.centroid[0] - 9.0).abs() < 1e-7, "{:?}", m.centroid);
}

/// Three equal circles on one axis, the first end square with weight 1: the rows through the
/// three sections at their chord-length parameters with the straight way's speed at the start
/// are the straight rows, so the loft is the cylinder.
#[test]
fn a_loft_square_at_one_end_through_three_stacked_circles_is_the_cylinder() {
    let ring = |z: f64| vec![circle([0.0, 0.0, z], Z, [1.0, 0.0, 0.0], 5.0)];
    let b = lofted(
        &[ring(0.0), ring(5.0), ring(12.0)],
        [square_end(1.0), LoftEnd::Free],
    );
    assert!(rel(b.volume(1e-8).unwrap(), 25.0 * PI * 12.0) < 1e-9);
    let b = lofted(&[ring(0.0), ring(5.0), ring(12.0)], [square_end(1.0); 2]);
    assert!(rel(b.volume(1e-8).unwrap(), 25.0 * PI * 12.0) < 1e-9);
}

/// Sections with a hole: the outline and the hole leave square to the plane alike, so two
/// equal stacked frames make the box with its passage.
#[test]
fn a_loft_square_at_both_ends_keeps_a_section_s_hole() {
    let frame = |z: f64| {
        let mut loops = square(0.0, 0.0, 10.0, z);
        loops.extend(polygon(&[
            [3.0, 3.0, z],
            [3.0, 7.0, z],
            [7.0, 7.0, z],
            [7.0, 3.0, z],
        ]));
        loops
    };
    let b = lofted(&[frame(0.0), frame(7.0)], [square_end(1.0); 2]);
    assert!(rel(b.volume(1e-8).unwrap(), (100.0 - 16.0) * 7.0) < 1e-9);
    assert_eq!(faces(&b), 10);
}

/// A larger weight carries the walls further out square to the ends before they turn: between
/// a small and a large stacked square the volume falls with the first end's weight (the walls
/// stay at the small square for longer) and grows with the last's, and each is the closed form
/// of its rows. A corner's row runs from the
/// half-side 5 to 10 over the height 12: with the weights a and b its half-side over v is the
/// cubic 5 + 5 (3 v^2 - 2 v^3) (the legs along z move no x) and its height the Bezier
/// 0, a c / 3, 12 - b c / 3, 12 with c = sqrt(12^2 + 2 * 5^2) the corners' chord; the volume is
/// the integral of (2 half-side)^2 z' dv.
#[test]
fn a_loft_s_end_weights_shape_it_as_their_closed_form() {
    let centred = |half: f64, z: f64| square(-half, -half, 2.0 * half, z);
    let sections = [centred(5.0, 0.0), centred(10.0, 12.0)];
    let c = (144.0_f64 + 50.0).sqrt();
    let closed_form = |a: f64, b: f64| {
        let (z1, z2) = (a * c / 3.0, 12.0 - b * c / 3.0);
        let n = 4000;
        let f = |v: f64| {
            let half = 5.0 + 5.0 * (3.0 * v * v - 2.0 * v * v * v);
            let dz = 3.0
                * ((1.0 - v) * (1.0 - v) * z1
                    + 2.0 * (1.0 - v) * v * (z2 - z1)
                    + v * v * (12.0 - z2));
            4.0 * half * half * dz
        };
        // Simpson's rule: the integrand is a polynomial of degree 8, far inside its reach.
        let sum: f64 = (0..=n)
            .map(|i| {
                let w = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                w * f(f64::from(i) / f64::from(n))
            })
            .sum();
        sum / (3.0 * f64::from(n))
    };
    let volume = |a: f64, b: f64| {
        lofted(&sections, [square_end(a), square_end(b)])
            .volume(1e-8)
            .unwrap()
    };
    for (a, b) in [(1.0, 1.0), (0.4, 1.0), (1.8, 1.0), (1.0, 0.4), (1.0, 1.8)] {
        assert!(rel(volume(a, b), closed_form(a, b)) < 1e-8, "{a} {b}");
    }
    assert!(volume(0.4, 1.0) > volume(1.0, 1.0) && volume(1.0, 1.0) > volume(1.8, 1.0));
    assert!(volume(1.0, 0.4) < volume(1.0, 1.0) && volume(1.0, 1.0) < volume(1.0, 1.8));
}

/// What `loft_with_ends` refuses: no square end, a weight that is not a number above 0, and an
/// end with no side to leave to (the next section in the end section's own plane).
#[test]
fn a_loft_s_hostile_ends_are_refused() {
    rig_fixes();
    let stacked = [square(0.0, 0.0, 10.0, 0.0), square(0.0, 0.0, 10.0, 7.0)];
    let refused = |sections: &[Vec<Curve>], ends| loft_with_ends(sections, true, ends).is_err();
    assert!(matches!(
        loft_with_ends(&stacked, true, [LoftEnd::Free; 2]),
        Err(Error::Argument)
    ));
    for weight in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            loft_with_ends(&stacked, true, [square_end(weight), LoftEnd::Free]),
            Err(Error::Argument)
        ));
        assert!(refused(&stacked, [LoftEnd::Free, square_end(weight)]));
    }
    assert!(refused(&stacked[..1], [square_end(1.0); 2]));
    // Side by side in one plane: neither end has a side to leave to.
    let beside = [square(0.0, 0.0, 10.0, 0.0), square(20.0, 0.0, 10.0, 0.0)];
    assert!(refused(&beside, [square_end(1.0), LoftEnd::Free]));
    assert!(refused(&beside, [LoftEnd::Free, square_end(1.0)]));
}

/// The side of its section's plane an apex rises to, `true` along the plane's normal: either
/// side of the plane z = 5, and of the same plane turned over. An apex in the plane, within
/// `APEX_OFF_PLANE` of it, or not finite is refused, and so is any apex of a plane whose axes
/// are parallel.
#[test]
fn an_apex_rises_to_the_side_of_its_sections_plane_it_is_proved_on() {
    use solidcore_ops::sweep::{apex_above, APEX_OFF_PLANE};
    use solidcore_record::{Plane, Vec3};
    let plane = Plane {
        origin: Vec3::new(1.0, 2.0, 5.0),
        ..Plane::XY
    };
    let over = Plane {
        y: Vec3::new(0.0, -1.0, 0.0),
        ..plane
    };
    assert_eq!(apex_above(&plane, Vec3::new(4.0, -3.0, 15.0)), Ok(true));
    assert_eq!(apex_above(&plane, Vec3::new(4.0, -3.0, -15.0)), Ok(false));
    assert_eq!(apex_above(&over, Vec3::new(4.0, -3.0, 15.0)), Ok(false));
    for apex in [
        Vec3::new(4.0, -3.0, 5.0),
        Vec3::new(4.0, -3.0, 5.0 + APEX_OFF_PLANE / 2.0),
        Vec3::new(4.0, -3.0, f64::NAN),
    ] {
        assert_eq!(apex_above(&plane, apex), Err(Error::Argument), "{apex:?}");
    }
    let flat = Plane {
        y: Vec3::new(1.0, 0.0, 0.0),
        ..plane
    };
    assert_eq!(
        apex_above(&flat, Vec3::new(4.0, -3.0, 15.0)),
        Err(Error::Argument)
    );
}

/// A loft to a point through a station that bulges out (the base square again, half way up):
/// a closed solid fuller than the pyramid (200) and inside the prism over the base (600). Rows of
/// different counts, an apex in the base's plane, a single row, and parameters that do not run
/// from 0 to 1 by increasing steps, one a row, are refused.
#[test]
fn loft_to_point_through_a_bulge_and_its_refusals() {
    rig_fixes();
    let base = square(0.0, 0.0, 10.0, 0.0);
    let apex = [5.0, 5.0, 6.0];
    let half = [0.0, 0.5, 1.0];
    let bulge = [base.clone(), square(0.0, 0.0, 10.0, 3.0)];
    let v = loft_to_point_through(&bulge, apex, &half)
        .unwrap()
        .volume(1e-8)
        .unwrap();
    assert!(v > 200.0 && v < 600.0, "volume {v}");
    let fewer = vec![
        line([2.5, 2.5, 3.0], [7.5, 7.5, 3.0]),
        line([7.5, 7.5, 3.0], [2.5, 2.5, 3.0]),
    ];
    let refused = |sections: &[Vec<Curve>], apex: [f64; 3], params: &[f64]| {
        loft_to_point_through(sections, apex, params).err() == Some(Error::Argument)
    };
    assert!(refused(&[base.clone(), fewer], apex, &half), "counts");
    assert!(
        refused(&bulge, [5.0, 5.0, 0.0], &half),
        "apex in the base's plane"
    );
    assert!(refused(&[base], apex, &[0.0, 1.0]), "one row");
    for params in [
        &[0.0, 1.0][..],
        &[0.0, 0.5, 0.9],
        &[0.1, 0.5, 1.0],
        &[0.0, 0.0, 1.0],
        &[0.0, f64::NAN, 1.0],
    ] {
        assert!(refused(&bulge, apex, params), "{params:?}");
    }
}

/// A square whose corners take different weights from the two lines that meet there (each line
/// weight 1 at its start and 2 at its end), through the same square halved at half height, to
/// the apex: neighbouring walls meet on the same curves because each corner keeps one ratio of
/// weights through the rows, so the walls stitch into the plain pyramid, A h / 3 = 200.
#[test]
fn loft_to_point_through_corners_of_different_weights_stitch() {
    rig_fixes();
    let weighted = |pts: [[f64; 3]; 4]| -> Vec<Curve> {
        (0..4)
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % 4]);
                Curve::Nurbs {
                    degree: 1,
                    points: vec![[a[0], a[1], a[2], 1.0], [b[0], b[1], b[2], 2.0]],
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                }
            })
            .collect()
    };
    let base = weighted([
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ]);
    let half = weighted([
        [2.5, 2.5, 3.0],
        [7.5, 2.5, 3.0],
        [7.5, 7.5, 3.0],
        [2.5, 7.5, 3.0],
    ]);
    let b = loft_to_point_through(&[base, half], [5.0, 5.0, 6.0], &[0.0, 0.5, 1.0]).unwrap();
    assert!(
        b.check(CheckLevel::All).unwrap().is_valid(),
        "a closed valid solid"
    );
    let v = b.volume(1e-8).unwrap();
    assert!(rel(v, 200.0) < 1e-9, "volume {v} vs 200");
}

/// A circle swept along a line, at a small radius and far from the origin: the record it writes
/// opens again (tangency-labs/solidcore#3377, where a cap plane was written with axes off square
/// by 1e-15 to 1e-14 and `from_record` refused it).
#[test]
fn a_swept_circle_s_record_opens_again() {
    let (s, c) = det::sin_cos(15f64.to_radians());
    let mut failed = Vec::new();
    for (r, start, dir) in [
        (1.0, [0.0, 0.0, 0.0], [c, s, 0.0]),
        (0.01, [0.0, 0.0, 0.0], [c, s, 0.0]),
        (1.0, [10010.0, 9997.58, 10.0], [0.0, 1.0, 0.0]),
    ] {
        let end = [0, 1, 2].map(|i| start[i] + 10.0 * dir[i]);
        let circle = Curve::Arc {
            center: start,
            axis: dir,
            reference: [0.0, 0.0, 1.0],
            radius: r,
            start: 0.0,
            end: TAU,
        };
        let (body, _, _) =
            sweep_placed(&[circle], &[line(start, end)], SweepFrame::Follow, true).unwrap();
        let (record, _) = body.to_record().unwrap();
        let again = Body::from_record(&record, true).and_then(|(back, _)| {
            let (second, _) = back.to_record()?;
            Body::from_record(&second, true).map(|_| second)
        });
        match again {
            Ok(second) if second == record => {}
            Ok(_) => failed.push(format!("r {r} from {start:?}: the second record differs")),
            Err(e) => failed.push(format!("r {r} from {start:?}: {e:?}")),
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A swept circle saved before #21509 squared the record's plane axes: its cap planes' v axes
/// are off square by about 1.36e-14 times their size (tangency-labs/solidcraft#21752). The
/// record opens, as the same solid, and the record it writes again opens too.
#[test]
fn a_swept_circle_saved_with_its_caps_off_square_opens() {
    use solidcore_record::brep::Surface;
    let start = [10010.0, 9997.58, 10.0];
    let circle = Curve::Arc {
        center: start,
        axis: [0.0, 1.0, 0.0],
        reference: Z,
        radius: 1.0,
        start: 0.0,
        end: TAU,
    };
    let end = [start[0], start[1] + 10.0, start[2]];
    let (body, _, _) =
        sweep_placed(&[circle], &[line(start, end)], SweepFrame::Follow, true).unwrap();
    let (mut record, _) = body.to_record().unwrap();
    let mut skewed = 0;
    for face in &mut record.faces {
        if let Surface::Plane { u_axis, v_axis, .. } = &mut face.surface {
            let size = (0..3).map(|i| v_axis[i] * v_axis[i]).sum::<f64>().sqrt();
            for i in 0..3 {
                v_axis[i] += 1.36e-14 * size * u_axis[i];
            }
            skewed += 1;
        }
    }
    assert_eq!(skewed, 2, "the two caps");
    let (back, _) = Body::from_record(&record, true).unwrap();
    assert!(back.check(CheckLevel::All).unwrap().is_valid());
    let (again, _) = back.to_record().unwrap();
    assert_eq!(
        (again.faces.len(), again.edges.len(), again.vertices.len()),
        (
            record.faces.len(),
            record.edges.len(),
            record.vertices.len()
        )
    );
    Body::from_record(&again, true).unwrap();
    let (v, w) = (body.volume(1e-9).unwrap(), back.volume(1e-9).unwrap());
    assert!(rel(v, w) < 1e-9, "volume {w} vs {v}");
}

/// A profile's runs of arcs on one circle are found and joined as [`join_arcs`] joins them: a
/// circle in two halves of one frame is the full circle from its frame's start; two frames
/// close at the middle of the longer; an open run in a loop with a line is one arc and the line
/// stays; a profile with no such run is as given.
#[test]
fn the_runs_of_a_profile_join_as_join_arcs_joins_them() {
    rig_fixes();
    let whole = solidcore_ops::sweep::join_circle_runs(&halves(), JOIN).unwrap();
    assert_eq!(
        whole,
        [join_arcs(&halves(), Join::ClosedAtFrameStart, JOIN).unwrap()]
    );
    let framed = solidcore_ops::sweep::join_circle_runs(&two_frames(), JOIN).unwrap();
    assert_eq!(
        framed,
        [join_arcs(&two_frames(), Join::ClosedAtMiddleOfLongest, JOIN).unwrap()]
    );
    let d = half_disc();
    let open = solidcore_ops::sweep::join_circle_runs(&d, JOIN).unwrap();
    assert_eq!(
        open,
        [join_arcs(&d[..2], Join::Open, JOIN).unwrap(), d[2].clone()]
    );
    let square = [
        line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        line([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]),
        line([1.0, 1.0, 0.0], [0.0, 1.0, 0.0]),
        line([0.0, 1.0, 0.0], [0.0, 0.0, 0.0]),
    ];
    assert_eq!(
        solidcore_ops::sweep::join_circle_runs(&square, JOIN).unwrap(),
        square
    );
    assert!(solidcore_ops::sweep::join_circle_runs(&[], JOIN).is_err());
}

/// A circle in two halves lofted to a point above its centre is a cone: the base and a ruled
/// wall on each half, volume pi r^2 h / 3; a half disc's arc gets a ruled wall and its line a
/// triangle.
#[test]
fn a_curved_section_lofts_to_a_point_as_a_cone() {
    rig_fixes();
    let cone = loft_to_point(&halves(), [0.0, 0.0, 10.0]).unwrap();
    assert_eq!(faces(&cone), 3, "the base and two walls");
    assert!(rel(cone.volume(1e-8).unwrap(), 250.0 * PI / 3.0) < 1e-7);
    let half = loft_to_point(&half_disc(), [0.0, 0.0, 10.0]).unwrap();
    assert_eq!(faces(&half), 4, "the base, two ruled walls and a triangle");
    assert!(rel(half.volume(1e-8).unwrap(), 125.0 * PI / 3.0) < 1e-7);
}

/// A loft to a point with a tangent tip is a dome: its sections are the base scaled about the
/// apex's foot by sqrt(1 - (z / h)^2), so its volume is 2/3 of the base's area times the height.
/// A circle of radius 5 to a point 5 above its centre is the hemisphere, 2/3 pi 5^3, a wall on
/// each half; a half disc's line gets a curved wall too; a square of side 10 to a point 6 up is
/// 2/3 x 100 x 6 = 400, over its centre, off it, and beside the square. An apex in the base's
/// plane is refused, as the pointed loft refuses it.
#[test]
fn a_loft_to_a_point_with_a_tangent_tip_is_a_dome() {
    rig_fixes();
    let dome = loft_to_point_tangent(&halves(), [0.0, 0.0, 5.0]).unwrap();
    assert_eq!(faces(&dome), 3, "the base and two walls");
    assert!(rel(dome.volume(1e-8).unwrap(), 2.0 / 3.0 * PI * 125.0) < 1e-7);
    let half = loft_to_point_tangent(&half_disc(), [0.0, 0.0, 5.0]).unwrap();
    assert_eq!(faces(&half), 4, "the base and three walls");
    assert!(rel(half.volume(1e-8).unwrap(), PI * 125.0 / 3.0) < 1e-7);
    let base = square(0.0, 0.0, 10.0, 0.0);
    for apex in [[5.0, 5.0, 6.0], [8.0, 3.0, 6.0], [14.0, 5.0, -6.0]] {
        let b = loft_to_point_tangent(&base, apex).unwrap();
        assert_eq!(faces(&b), 5, "the base and four walls, to {apex:?}");
        assert!(rel(b.volume(1e-8).unwrap(), 400.0) < 1e-7, "to {apex:?}");
    }
    assert_eq!(
        loft_to_point_tangent(&base, [5.0, 5.0, 0.0]).err(),
        Some(Error::Argument)
    );
}

/// A tapered duct of squares lofts with flat sides: six faces, every one a plane (the skin would
/// make the sides bilinear B-spline surfaces), and the frustum's volume.
#[test]
fn a_loft_of_two_squares_has_planar_sides() {
    rig_fixes();
    let b = loft(
        &[square(0.0, 0.0, 20.0, 0.0), square(5.0, 5.0, 10.0, 10.0)],
        1,
        true,
    )
    .unwrap();
    assert_eq!(faces(&b), 6);
    let (record, _) = b.to_record().unwrap();
    assert!(
        record.faces.iter().all(|f| matches!(
            f.surface,
            solidcore_record::brep::Surface::Plane { .. }
                | solidcore_record::brep::Surface::PlaneThrough { .. }
        )),
        "every face a plane"
    );
    assert!(rel(b.volume(1e-8).unwrap(), 7000.0 / 3.0) < 1e-9);
}

/// The flanged sections of #11759, on the planes x = `X`, half as wide as `W` and 4.8 high: a
/// line along the bottom and up the right, a quadratic Bézier over the top through (0, 3.4),
/// and a line down the left. The skin's chord-length parameters across them follow the jump
/// from 32 to 50.8 wide, so the control points of every line straight along x (the top's
/// middle, the lines' middles) go 0, ~9, ~5, 12.6: the net turns back on itself by 180°
/// inside a face, though x grows all the way along the loft, and SMLib's check refused it
/// (`Bad NonMonotonic CPts`). The net refined across the sections no longer turns back.
#[test]
fn a_loft_whose_net_turns_back_across_uneven_sections_is_valid() {
    const X: [f64; 4] = [0.0, 6.182971801232, 9.715335, 12.617678882943];
    const W: [f64; 4] = [12.354, 16.0, 25.4, 25.4];
    rig_fixes();
    let section = |x: f64, w: f64| {
        let p = |y: f64, z: f64| [x, y, z];
        vec![
            line(p(-w, -2.4), p(w, -2.4)),
            line(p(w, -2.4), p(w, 2.4)),
            Curve::Nurbs {
                degree: 2,
                points: [p(w, 2.4), p(0.0, 3.4), p(-w, 2.4)]
                    .map(|[x, y, z]| [x, y, z, 1.0])
                    .to_vec(),
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            },
            line(p(-w, 2.4), p(-w, -2.4)),
        ]
    };
    let sections: Vec<Vec<Curve>> = X.iter().zip(W).map(|(&x, w)| section(x, w)).collect();
    let b = loft(&sections, 3, true).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
}

/// The sections of tangency-labs/solidcore#3457 on the planes x = 0, 100, 200 and 300, each
/// in the sketch frame (y, z): a circle of radius 40, an upright ellipse (half axes 25 across,
/// 80 up), a flat slot (arc centres at y = -50 and 50, width 70) and a small upright ellipse
/// (10 across, 30 up), each ellipse as four conic quarters. They are matched as SolidCraft
/// matches them ([`match_loft_sections`]): every section in four segments, the slot's corners
/// paired with the ellipses' quarter points, and lofted cubic across them. One interior row
/// of the skin's control net, along the sections, turned back on itself, though no line
/// across the sections did, so the net was not refined and SMLib's check refused it
/// (`Bad NonMonotonic CPts`). The net refined across the sections no longer turns back.
///
/// The skin takes each section's four segments as one unit of its parameter each. A quarter
/// circle or a quarter ellipse is one rational quadratic span, a line one span, and the
/// slot's half circles two spans each (a half circle is no single rational quadratic span
/// with positive weights), so the slot's arcs, its second and fourth segments, break at their
/// middles, 1 1/2 and 3 1/2, besides the four joints. The
/// union of the breaks is six spans round every section, joined G1 and not more, and the
/// skin's faces are split there: six side faces and the two caps, 8 faces, 18 edges (six
/// seams and six rim edges at each cap) and 12 vertices (six on each cap).
#[test]
fn a_loft_from_a_circle_through_upright_ellipses_and_a_flat_slot_is_valid() {
    use solidcore_ops::sweep::{match_loft_sections, LoftSection};
    use solidcore_record::{Loop2, Plane, Seg2, Vec2, Vec3};

    rig_fixes();
    let v = Vec2::new;
    let plane = |x: f64| Plane {
        origin: Vec3::new(x, 0.0, 0.0),
        x: Vec3::new(0.0, 1.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    // The ellipse of half axes `across` and `up` from its top, counter-clockwise, in four
    // conic quarters (each with its corner as the apex, weight 1 / sqrt 2).
    let ellipse = |up: f64, across: f64| {
        let q = [v(0.0, up), v(-across, 0.0), v(0.0, -up), v(across, 0.0)];
        (0..4)
            .map(|i| {
                let (a, b) = (q[i], q[(i + 1) % 4]);
                Seg2::Conic {
                    a,
                    apex: v(a.x + b.x, a.y + b.y),
                    b,
                    w: std::f64::consts::FRAC_1_SQRT_2,
                }
            })
            .collect::<Vec<_>>()
    };
    let slot = vec![
        Seg2::Line {
            a: v(-50.0, -35.0),
            b: v(50.0, -35.0),
        },
        Seg2::Arc {
            center: v(50.0, 0.0),
            radius: 35.0,
            start: -FRAC_PI_2,
            sweep: PI,
        },
        Seg2::Line {
            a: v(50.0, 35.0),
            b: v(-50.0, 35.0),
        },
        Seg2::Arc {
            center: v(-50.0, 0.0),
            radius: 35.0,
            start: FRAC_PI_2,
            sweep: PI,
        },
    ];
    let given = [
        (plane(0.0), Loop2::circle(v(0.0, 0.0), 40.0).segs),
        (plane(100.0), ellipse(80.0, 25.0)),
        (plane(200.0), slot),
        (plane(300.0), ellipse(30.0, 10.0)),
    ]
    .map(|(plane, segs)| LoftSection { plane, segs });
    let matched = match_loft_sections(&given, 64).unwrap().unwrap();
    let sections: Vec<Vec<Curve>> = matched
        .iter()
        .zip(&given)
        .map(|(m, g)| {
            m.segs
                .iter()
                .map(|s| Curve::from_seg2(s, &g.plane).unwrap())
                .collect()
        })
        .collect();
    assert!(sections.iter().all(|s| s.len() == 4));
    let b = loft(&sections, 3, true).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(b.counts().unwrap(), [8, 18, 12]);
}

/// The profile of #22184 placed by `p`: a cubic Bézier from (-30, -20) to (30, 15) through
/// the controls (-10, 20) and its last 0.05 mm from its end at 225 degrees (`leg`; the
/// issue's ordinary profile has (18, 12)), then two lines back.
fn bezier_profile(p: impl Fn(f64, f64) -> [f64; 3], leg: [f64; 2]) -> Vec<Curve> {
    let ctrl = [[-30.0, -20.0], [-10.0, 20.0], leg, [30.0, 15.0]];
    vec![
        Curve::Nurbs {
            degree: 3,
            points: ctrl
                .iter()
                .map(|&[y, z]| {
                    let q = p(y, z);
                    [q[0], q[1], q[2], 1.0]
                })
                .collect(),
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        },
        Curve::Line {
            start: p(30.0, 15.0),
            end: p(30.0, -20.0),
        },
        Curve::Line {
            start: p(30.0, -20.0),
            end: p(-30.0, -20.0),
        },
    ]
}

/// The last control of #22184's Bézier: 0.05 mm from its end at 225 degrees, so its radius
/// of curvature falls to 1.2e-4 mm there.
fn sharp_leg() -> [f64; 2] {
    let ang = 225.0_f64.to_radians();
    [30.0 + 0.05 * det::cos(ang), 15.0 + 0.05 * det::sin(ang)]
}

/// A profile whose cubic Bézier turns sharply at its end (#22184), extruded 10 mm: a closed
/// solid of the profile's area times 10. By Green's theorem the area is 1559.6287689399
/// mm^2 (the Bézier's part of the integral exactly, by five-point Gauss on its degree-5
/// integrand), so 15596.287689399 mm^3.
#[test]
fn a_profile_bezier_that_turns_sharply_at_its_end_extrudes_to_a_solid() {
    rig_fixes();
    let profile = bezier_profile(|y, z| [2.0, y, z], sharp_leg());
    let body = extrude(
        &profile,
        [1.0, 0.0, 0.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .expect("the extrude is a solid");
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    let v = body.volume(1e-10).unwrap();
    assert!((v - 15596.287689399).abs() <= 1e-6, "{v}");
    // the Bézier is cut at its sharp end: two caps, the two lines' walls and at least two
    // of the Bézier's
    assert!(body.counts().unwrap()[0] >= 6);
}

/// The same profile in the XZ plane, 40 mm out along X (x from 10 to 70), turned a whole
/// turn about Z: by Pappus the volume is 2 pi times the region's moment about the axis, its
/// integral of x, by Green's theorem the integral of x^2 / 2 dz round the loop: -85750 along
/// the line x = 70, 0 along the line z = -20, and 13963.00720844239 along the Bézier
/// (five-point Gauss, exact on its degree-8 integrand): 71786.9927915576 mm^3 in all, so
/// 451050.978354522 mm^3.
#[test]
fn a_profile_bezier_that_turns_sharply_at_its_end_revolves_to_a_solid() {
    rig_fixes();
    let profile = bezier_profile(|y, z| [y + 40.0, 0.0, z], sharp_leg());
    let body = revolve(&profile, [0.0; 3], Z, TAU, true).expect("the revolve is a solid");
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    let v = body.volume(1e-10).unwrap();
    assert!(
        (v - 451050.978354522).abs() <= 1e-9 * 451050.978354522,
        "{v}"
    );
}

/// The issue's ordinary profile (last control (18, 12)) is not cut: its extrusion has a wall
/// per curve and two caps.
#[test]
fn a_profile_bezier_with_an_ordinary_end_extrudes_one_wall_per_curve() {
    rig_fixes();
    let profile = bezier_profile(|y, z| [2.0, y, z], [18.0, 12.0]);
    let body = extrude(
        &profile,
        [1.0, 0.0, 0.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .expect("the extrude is a solid");
    assert_eq!(body.counts().unwrap()[0], 5);
}

/// #22184's profile traversed the other way round: its Bézier starts with the sharp turn.
fn reversed(profile: Vec<Curve>) -> Vec<Curve> {
    profile
        .into_iter()
        .rev()
        .map(|c| match c {
            Curve::Nurbs {
                degree,
                mut points,
                knots,
            } => {
                // the knots 0, 0, 0, 0, 1, 1, 1, 1 read the same backwards
                points.reverse();
                Curve::Nurbs {
                    degree,
                    points,
                    knots,
                }
            }
            Curve::Line { start, end } => Curve::Line {
                start: end,
                end: start,
            },
            arc @ Curve::Arc { .. } => arc,
        })
        .collect()
}

/// The issue's plate: 100 x 80, 2 mm thick, its top face the plane x = 2 that the profiles
/// above lie in (y in [-30, 30] and z in [-20, 20] inside it); 16000 mm^3.
fn plate() -> Body {
    make_box([0.0, -50.0, -40.0], [2.0, 100.0, 80.0]).unwrap()
}

/// The same profile with its Bézier's sharp turn at its start: the same closed solid,
/// 15596.287689399 mm^3 (the area does not depend on the direction the loop is read).
#[test]
fn a_profile_bezier_that_turns_sharply_at_its_start_extrudes_to_a_solid() {
    rig_fixes();
    let profile = reversed(bezier_profile(|y, z| [2.0, y, z], sharp_leg()));
    let body = extrude(
        &profile,
        [1.0, 0.0, 0.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .expect("the extrude is a solid");
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    let v = body.volume(1e-10).unwrap();
    assert!((v - 15596.287689399).abs() <= 1e-6, "{v}");
}

/// #22184's Join: the profile extruded 10 mm off the plate's top and united with it, a valid
/// solid of 16000 + 15596.287689399 mm^3 (the extrusion touches the plate only on its cap).
#[test]
fn a_profile_bezier_that_turns_sharply_at_its_end_joins_its_plate() {
    rig_fixes();
    let profile = bezier_profile(|y, z| [2.0, y, z], sharp_leg());
    let tool = extrude(
        &profile,
        [1.0, 0.0, 0.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let joined = solidcore_ops::boolean::boolean(plate(), tool, solidcore_ops::BooleanOp::Union)
        .expect("the union is a solid")
        .expect("the union is not empty");
    assert!(joined.check(CheckLevel::All).unwrap().is_valid());
    let v = joined.volume(1e-10).unwrap();
    assert!((v - 31596.287689399).abs() <= 1e-6, "{v}");
}

/// #22184's Cut: the profile extruded 2 mm into the plate and subtracted, through it; a
/// valid solid of 16000 - 2 x 1559.6287689399 = 12880.7424621202 mm^3.
#[test]
fn a_profile_bezier_that_turns_sharply_at_its_end_cuts_through_its_plate() {
    rig_fixes();
    let profile = bezier_profile(|y, z| [2.0, y, z], sharp_leg());
    let tool = extrude(
        &profile,
        [-1.0, 0.0, 0.0],
        2.0,
        0.0,
        DraftCorner::Curvature,
        true,
    )
    .unwrap();
    let cut = solidcore_ops::boolean::boolean(plate(), tool, solidcore_ops::BooleanOp::Subtract)
        .expect("the cut is a solid")
        .expect("the cut is not empty");
    assert!(cut.check(CheckLevel::All).unwrap().is_valid());
    let v = cut.volume(1e-10).unwrap();
    assert!((v - 12880.7424621202).abs() <= 1e-6, "{v}");
}

/// A closed `2a` x `2b` rounded rectangle (corner radius `r`) about the origin in z = 0, from
/// the middle of its bottom line.
fn rounded_rectangle(a: f64, b: f64, r: f64) -> Vec<Curve> {
    let arc = |c: [f64; 3], reference: [f64; 3]| Curve::Arc {
        center: c,
        axis: Z,
        reference,
        radius: r,
        start: 0.0,
        end: FRAC_PI_2,
    };
    let (x, y) = (a - r, b - r);
    vec![
        line([0.0, -b, 0.0], [x, -b, 0.0]),
        arc([x, -y, 0.0], [0.0, -1.0, 0.0]),
        line([a, -y, 0.0], [a, y, 0.0]),
        arc([x, y, 0.0], [1.0, 0.0, 0.0]),
        line([x, b, 0.0], [-x, b, 0.0]),
        arc([-x, y, 0.0], [0.0, 1.0, 0.0]),
        line([-a, y, 0.0], [-a, -y, 0.0]),
        arc([-x, -y, 0.0], [-1.0, 0.0, 0.0]),
        line([-x, -b, 0.0], [0.0, -b, 0.0]),
    ]
}

/// A `2w` x `h` rectangle in the plane x = 0 standing on z = 0, centred on y = `y`.
fn across(y: f64, w: f64, h: f64) -> Vec<Curve> {
    polygon(&[
        [0.0, y - w, 0.0],
        [0.0, y + w, 0.0],
        [0.0, y + w, h],
        [0.0, y - w, h],
    ])
}

/// A closed sweep's solid: exact (relative 1e-9) and valid, and the route it took.
fn closed_sweep(name: &str, profile: &[Curve], path: &[Curve], want: f64) -> (Body, SweepRoute) {
    let (b, _, route) = sweep_placed(profile, path, SweepFrame::Follow, true)
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let got = b.volume(1e-8).unwrap();
    assert!(rel(got, want) < 1e-9, "{name}: volume {got} vs {want}");
    assert!(
        b.check(CheckLevel::All).unwrap().is_valid(),
        "{name}: valid"
    );
    (b, route)
}

/// A 4 x 1 rectangle swept round a closed 40 x 20 rounded rectangle of corner radius 2,
/// 2 each side of the path, so its inner edge lies on the corner arcs' centres: at each corner
/// the inner wall closes to that edge (zero inner radius) and the walls either side end on
/// it. A solid of the profile's area times the path's length (Pappus: the centroid on the
/// path), `4 (2 (40 - 4) + 2 (20 - 4) + 4 pi)`, with the walls of the 4 profile edges along
/// the 9 pieces less the 4 corners' inner walls: 32 faces. Its neighbours: inner radius 1e-6
/// either way, the outside one still a solid; 0.1 past the centres the inner wall turns back
/// through itself, and the sweep is refused with that reach and the corner radius.
#[test]
fn a_closed_sweep_whose_inner_edge_lies_on_the_corner_centres_is_a_solid() {
    rig_fixes();
    let path = rounded_rectangle(20.0, 10.0, 2.0);
    let length = 2.0 * (40.0 - 4.0) + 2.0 * (20.0 - 4.0) + 4.0 * PI;
    let (b, route) = closed_sweep(
        "on the centres",
        &across(-10.0, 2.0, 1.0),
        &path,
        4.0 * length,
    );
    assert_eq!(route, SweepRoute::Segments);
    assert!(rel(4.0 * length, 466.265_48) < 1e-8);
    assert_eq!(faces(&b), 32);
    for w in [1.9, 1.999_999] {
        let want = 2.0 * w * length;
        closed_sweep(
            &format!("half width {w}"),
            &across(-10.0, w, 1.0),
            &path,
            want,
        );
    }
    let past = sweep_placed(&across(-10.0, 2.1, 1.0), &path, SweepFrame::Follow, true);
    past_corner(&past, 1, 2.1, 2.0);
}

/// Corner radii 0.5 to 5 with the profile's inner edge on the corner centres (half width the
/// corner radius, height 1): `2 r L` with `L = 2 (40 - 2 r) + 2 (20 - 2 r) + 2 pi r`.
#[test]
fn closed_sweeps_to_the_corner_centres_at_every_corner_radius_are_solids() {
    rig_fixes();
    for r in [0.5, 1.0, 3.0, 5.0] {
        let length = 2.0 * (40.0 - 2.0 * r) + 2.0 * (20.0 - 2.0 * r) + TAU * r;
        let path = rounded_rectangle(20.0, 10.0, r);
        closed_sweep(
            &format!("radius {r}"),
            &across(-10.0, r, 1.0),
            &path,
            2.0 * r * length,
        );
    }
}

/// A 4 x 1 profile whose two outer corners are rounded (radius `p` = 0.25), its inner edge on
/// the corner centres of the rounded rectangle above. Along the lines it sweeps its area
/// `A = 4 - 2 (1 - pi/4) p^2`, round the 4 quarter corners (one turn in all) its first moment
/// about the corner centres: the rectangle's `4 * 2 = 8` less each spandrel's, the spandrel's
/// area times 4 (its outer side) less its moment about that side, `p^3 (5/6 - pi/4)` (the
/// square's `p^3 / 2` less the quarter disc's `(pi p^2 / 4) (p - 4 p / (3 pi))`).
#[test]
fn closed_sweep_of_a_profile_with_rounded_corners_to_the_corner_centres_is_a_solid() {
    rig_fixes();
    let p = 0.25;
    let (y0, y1, h) = (-8.0, -12.0, 1.0);
    // inner edge at y = -8 (the centres), outer at y = -12 with its corners rounded
    let fillet = |c: [f64; 3], reference: [f64; 3]| Curve::Arc {
        center: c,
        axis: [1.0, 0.0, 0.0],
        reference,
        radius: p,
        start: 0.0,
        end: FRAC_PI_2,
    };
    let profile = vec![
        line([0.0, y0, 0.0], [0.0, y0, h]),
        line([0.0, y0, h], [0.0, y1 + p, h]),
        fillet([0.0, y1 + p, h - p], [0.0, 0.0, 1.0]),
        line([0.0, y1, h - p], [0.0, y1, p]),
        fillet([0.0, y1 + p, p], [0.0, -1.0, 0.0]),
        line([0.0, y1 + p, 0.0], [0.0, y0, 0.0]),
    ];
    let spandrel = (1.0 - PI / 4.0) * p * p;
    let area = 4.0 * h - 2.0 * spandrel;
    let moment = 4.0 * h * 2.0 - 2.0 * (spandrel * 4.0 - p * p * p * (5.0 / 6.0 - PI / 4.0));
    let lines = 2.0 * (40.0 - 4.0) + 2.0 * (20.0 - 4.0);
    let path = rounded_rectangle(20.0, 10.0, 2.0);
    closed_sweep(
        "rounded profile",
        &profile,
        &path,
        area * lines + TAU * moment,
    );
}

/// Other closed paths with the profile's inner edge on the arcs' centres: a circle of radius 3
/// (whole, and in two halves) and an equilateral triangle of side 10 rounded by radius 2 (its
/// three arcs turning a third of a turn each). A `2 r` x 1 rectangle: along the lines its area
/// `2 r`, round the arcs (one turn in all) its moment `2 r^2` about the centres.
#[test]
fn closed_sweeps_round_circles_and_rounded_polygons_to_the_centres_are_solids() {
    rig_fixes();
    let r = 3.0;
    let profile = across(-r, r, 1.0);
    let half = |reference: [f64; 3]| Curve::Arc {
        center: [0.0; 3],
        axis: Z,
        reference,
        radius: r,
        start: 0.0,
        end: PI,
    };
    let whole = [circle([0.0; 3], Z, [0.0, -1.0, 0.0], r)];
    closed_sweep("circle", &profile, &whole, TAU * 2.0 * r * r);
    let halves = [half([0.0, -1.0, 0.0]), half([0.0, 1.0, 0.0])];
    closed_sweep("two halves", &profile, &halves, TAU * 2.0 * r * r);

    // The triangle's corners (0, 0), (s, 0), (s/2, s sqrt 3 / 2), the path r outside it from
    // the middle of its bottom side.
    let (s, r) = (10.0, 2.0);
    let corner = [[0.0, 0.0], [s, 0.0], [s / 2.0, s * 3f64.sqrt() / 2.0]];
    let out = |i: usize, deg: f64| {
        let (c, t) = (corner[i % 3], deg.to_radians());
        [c[0] + r * det::cos(t), c[1] + r * det::sin(t), 0.0]
    };
    let turn = |i: usize, deg: f64| Curve::Arc {
        center: [corner[i][0], corner[i][1], 0.0],
        axis: Z,
        reference: [det::cos(deg.to_radians()), det::sin(deg.to_radians()), 0.0],
        radius: r,
        start: 0.0,
        end: TAU / 3.0,
    };
    let path = vec![
        line([s / 2.0, -r, 0.0], out(1, -90.0)),
        turn(1, -90.0),
        line(out(1, 30.0), out(2, 30.0)),
        turn(2, 30.0),
        line(out(2, 150.0), out(0, 150.0)),
        turn(0, 150.0),
        line(out(0, 270.0), [s / 2.0, -r, 0.0]),
    ];
    let profile = polygon(&[
        [s / 2.0, -2.0 * r, 0.0],
        [s / 2.0, 0.0, 0.0],
        [s / 2.0, 0.0, 1.0],
        [s / 2.0, -2.0 * r, 1.0],
    ]);
    closed_sweep(
        "rounded triangle",
        &profile,
        &path,
        2.0 * r * 3.0 * s + TAU * 2.0 * r * r,
    );
}

/// The profile with a 2 x 0.5 hole about the path, round the same rounded rectangle: each
/// loop sweeps a tube closing on itself, and the hole's is taken from the outline's. Its area
/// `4 - 1` times the path's length (both loops' centroids on the path).
#[test]
fn a_ring_swept_round_a_closed_path_to_the_corner_centres_is_a_solid() {
    rig_fixes();
    let path = rounded_rectangle(20.0, 10.0, 2.0);
    let length = 2.0 * (40.0 - 4.0) + 2.0 * (20.0 - 4.0) + 4.0 * PI;
    let mut profile = across(-10.0, 2.0, 1.0);
    profile.extend(polygon(&[
        [0.0, -11.0, 0.25],
        [0.0, -11.0, 0.75],
        [0.0, -9.0, 0.75],
        [0.0, -9.0, 0.25],
    ]));
    let (_, route) = closed_sweep("ring", &profile, &path, 3.0 * length);
    assert_eq!(route, SweepRoute::Segments);
}

/// tangency-labs/solidcore#3382: a rectangle, 2 to 5 from an axis and 4 along it, turned about
/// that axis by a partial angle `theta`. Each of its two flat ring faces has the area
/// `theta / 2 * (5^2 - 2^2)`, and each of their pcurves is the exact drop of its edge: a line's
/// is of degree 1, an arc's the rational quadratic of the arc. Main fitted the far arc of one
/// ring face where a control point of its surface of revolution lay outside the face's plane
/// (120, 135, 240 and 300 degrees, 2 and 4 radians); that fit is a cubic of 73 to 193 control
/// points, and the face's area estimate was off by 1.7e-7 to 1.1e-6 relative. The other angles
/// keep every control point inside (30, 45, 60, 90, 180 and 270 degrees). Both about the y axis
/// through the origin and about an axis of length 3 along (1, 2, 2) through (1000, -200, 50).
/// The body has one shell, six faces (two rings, two walls, two end caps), twelve edges and
/// eight vertices, and checks valid.
///
/// The area is the integrator's estimate held to `accuracy`, not a proved bound
/// (`MassPropertiesEstimate`); the exact drops read within 4e-14 and the fits beyond 1e-7, so
/// 1e-10 tells them apart, and the pcurves' degree is the check that does not rest on it.
#[test]
fn a_partial_revolve_s_annular_faces_have_the_sector_area_at_every_angle() {
    use solidcore_record::brep::{Curve2, Loop};
    rig_fixes();
    let s5 = 5.0_f64.sqrt();
    // (base point, axis, unit direction from the axis to the profile)
    let places: [([f64; 3], [f64; 3], [f64; 3]); 2] = [
        ([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        (
            [1.0e3, -2.0e2, 5.0e1],
            [1.0, 2.0, 2.0],
            [2.0 / s5, -1.0 / s5, 0.0],
        ),
    ];
    let accuracy = 1e-10;
    let degrees = [
        30.0_f64, 45.0, 60.0, 90.0, 120.0, 135.0, 180.0, 240.0, 270.0, 300.0,
    ];
    for (base, axis, out) in places {
        let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        let along = axis.map(|a| a / len);
        let at = |r: f64, h: f64| [0, 1, 2].map(|i| base[i] + r * out[i] + h * along[i]);
        let profile = polygon(&[at(2.0, 0.0), at(5.0, 0.0), at(5.0, 4.0), at(2.0, 4.0)]);
        for theta in degrees.map(f64::to_radians).into_iter().chain([2.0, 4.0]) {
            let case = format!("base {base:?}, theta {theta}");
            let body = revolve(&profile, base, axis, theta, true)
                .unwrap_or_else(|e| panic!("{case}: {e:?}"));
            assert!(body.check(CheckLevel::All).unwrap().is_valid(), "{case}");
            assert_eq!(body.counts().unwrap(), [6, 12, 8], "{case}");
            let (record, order) = body.to_record().unwrap();
            assert_eq!(record.shells.len(), 1, "{case}");
            let exact = theta / 2.0 * (25.0 - 4.0);
            let mut rings = 0;
            for f in 0..record.faces.len() {
                let Some(n) = body.face_plane_normal(&order, f).unwrap() else {
                    continue;
                };
                let across: f64 = (0..3).map(|i| n.value[i] * along[i]).sum();
                if across.abs() < 0.5 {
                    continue; // an end cap
                }
                rings += 1;
                for ring in &record.faces[f].loops {
                    let Loop::Edges { edges } = ring else {
                        panic!("{case}, face {f}: a vertex loop");
                    };
                    for e in edges {
                        let (exact_drop, what) = match &e.pcurve {
                            Curve2::Spline { knots, points } => {
                                (knots.len() == points.len() + 2, "spline")
                            }
                            Curve2::RationalSpline { knots, homogeneous } => {
                                let degree = knots.len() - homogeneous.len() - 1;
                                (degree == 1 || degree == 2, "rational spline")
                            }
                        };
                        assert!(
                            exact_drop,
                            "{case}, face {f}, edge {}: its pcurve is a fitted {what}",
                            e.edge
                        );
                    }
                }
                let area = body.face_centroid(&order, f, accuracy).unwrap().area;
                assert!(
                    (area - exact).abs() <= accuracy * exact,
                    "{case}, face {f}: area {area}, exact {exact}, off by {:e}",
                    (area - exact) / exact
                );
            }
            assert_eq!(rings, 2, "{case}");
        }
    }
}

/// The closed outline of a centred 45 x 26.6 rectangle with R3 corners in z = 90, from
/// (-19.5, -13.3) along its front edge in +x (tangency-labs/solidcore#3294).
fn r3_perimeter() -> Vec<Curve> {
    let z = 90.0;
    let arc = |x: f64, y: f64, reference: [f64; 3]| Curve::Arc {
        center: [x, y, z],
        axis: Z,
        reference,
        radius: 3.0,
        start: 0.0,
        end: FRAC_PI_2,
    };
    vec![
        line([-19.5, -13.3, z], [19.5, -13.3, z]),
        arc(19.5, -10.3, [0.0, -1.0, 0.0]),
        line([22.5, -10.3, z], [22.5, 10.3, z]),
        arc(19.5, 10.3, [1.0, 0.0, 0.0]),
        line([19.5, 13.3, z], [-19.5, 13.3, z]),
        arc(-19.5, 10.3, [0.0, 1.0, 0.0]),
        line([-22.5, 10.3, z], [-22.5, -10.3, z]),
        arc(-19.5, -10.3, [-1.0, 0.0, 0.0]),
    ]
}

/// The section of tangency-labs/solidcore#3294 in the plane x = -19.5, its (y, z) corners: it
/// starts on the path at y = -13.3 and reaches in to y = -9.7, 3.6 from the path.
fn r3_lip() -> Vec<Curve> {
    let yz = [
        [-13.3, 90.0],
        [-9.7, 90.0],
        [-11.3, 88.4],
        [-11.3, 87.2],
        [-9.7, 87.2],
        [-9.7, 86.4],
        [-13.3, 82.8],
    ];
    polygon(&yz.map(|[y, z]| [-19.5, y, z]))
}

/// The refusal of a section reaching `reach` in from the path round its arc `piece` of
/// `radius` (to 1e-12, the reach and radius computed from the inputs' doubles).
fn past_corner(
    got: &Result<(Body, [Affine; 3], SweepRoute), Error>,
    piece: usize,
    reach: f64,
    radius: f64,
) {
    match got {
        Err(Error::SectionPastCorner {
            piece: p,
            reach: d,
            radius: r,
        }) => {
            assert_eq!(*p, piece, "the arc");
            assert!((d - reach).abs() < 1e-12, "reach {d} vs {reach}");
            assert!((r - radius).abs() < 1e-12, "radius {r} vs {radius}");
        }
        _ => panic!("want refused past arc {piece}: {}", built(got)),
    }
}

/// What a sweep gave, for a failing assertion.
fn built(got: &Result<(Body, [Affine; 3], SweepRoute), Error>) -> String {
    match got {
        Ok((b, _, route)) => format!(
            "built by {route:?}, volume {}, check valid {}",
            b.volume(1e-8).unwrap(),
            b.check(CheckLevel::All).unwrap().is_valid()
        ),
        Err(e) => format!("refused: {e:?}"),
    }
}

/// A section reaching further in than a corner of its closed path is round
/// (tangency-labs/solidcore#3294: 3.6 in, R3 corners; tangency-labs/solidcraft#23824: a
/// rectangle 2.1 or 3 each side of a path with R2 corners). Round each corner the section's
/// part past the corner's centre turns back through the walls beside it: no solid, so the
/// sweep is refused, also by the curve sweep alone (SolidCraft's route round a closed path).
#[test]
fn a_section_reaching_past_a_closed_paths_corner_centres_is_refused() {
    rig_fixes();
    let got = sweep_placed(&r3_lip(), &r3_perimeter(), SweepFrame::Follow, true);
    past_corner(&got, 1, 3.6, 3.0);
    let got = curve_sweep(
        &r3_lip(),
        &r3_perimeter(),
        SweepFrame::Follow,
        true,
        Contract::Closed,
    )
    .map(|(b, placed)| (b, placed, SweepRoute::Curve(SweepFrame::Follow)));
    past_corner(&got, 1, 3.6, 3.0);
    let path = rounded_rectangle(20.0, 10.0, 2.0);
    for w in [2.1, 3.0] {
        let got = sweep_placed(&across(-10.0, w, 1.0), &path, SweepFrame::Follow, true);
        past_corner(&got, 1, w, 2.0);
    }
}

/// tangency-labs/solidcraft#23824 kept upright: round the closed 40 x 20 rectangle with R2
/// corners in z = 0, an up direction square to the path's plane (`+z` or `-z`) turns the
/// section with the path exactly as [`SweepFrame::Follow`] does. A `2w` x 1 rectangle centred
/// on the path with `w` = 2.1 or 3 reaches past the corner centres, by `sweep_placed` and by
/// `curve_sweep`: refused at the first corner (piece 1) with reach `w` and radius 2, where it
/// built before with the Pappus volume `2 w L` (the overlap counted twice). With `w` = 1.9 it
/// is the solid of `2 w L`, `L = 2 (40 - 4) + 2 (20 - 4) + 4 pi` (Pappus: the centroid on the
/// path), and valid.
#[test]
fn an_upright_section_reaching_past_a_closed_paths_corner_centres_is_refused() {
    rig_fixes();
    let path = rounded_rectangle(20.0, 10.0, 2.0);
    let length = 2.0 * (40.0 - 4.0) + 2.0 * (20.0 - 4.0) + 4.0 * PI;
    for up in [Z, [0.0, 0.0, -1.0]] {
        let frame = SweepFrame::Upright(up);
        for w in [2.1, 3.0] {
            let got = sweep_placed(&across(-10.0, w, 1.0), &path, frame, true);
            past_corner(&got, 1, w, 2.0);
            let got = curve_sweep(&across(-10.0, w, 1.0), &path, frame, true, Contract::Closed)
                .map(|(b, placed)| (b, placed, SweepRoute::Curve(frame)));
            past_corner(&got, 1, w, 2.0);
        }
        let w = 1.9;
        let (b, _, _) = sweep_placed(&across(-10.0, w, 1.0), &path, frame, true)
            .unwrap_or_else(|e| panic!("up {up:?}, half width {w}: {e:?}"));
        let want = 2.0 * w * length;
        let got = b.volume(1e-8).unwrap();
        assert!(rel(got, want) < 1e-6, "up {up:?}: volume {got} vs {want}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "up {up:?}");
    }
}

/// An open path of a line, an R2 quarter turn and a line, a `2w` x 1 rectangle centred on it:
/// with `w` = 2.1 its inner side passes the corner's centre and the sweep is refused; with
/// `w` = 1.9 it is the solid of the profile's area times the path's length (Pappus),
/// `2 w (10 + pi + 18)`.
#[test]
fn an_open_sweep_whose_section_reaches_past_a_corner_centre_is_refused() {
    rig_fixes();
    let path = [
        line([0.0, -10.0, 0.0], [10.0, -10.0, 0.0]),
        Curve::Arc {
            center: [10.0, -8.0, 0.0],
            axis: Z,
            reference: [0.0, -1.0, 0.0],
            radius: 2.0,
            start: 0.0,
            end: FRAC_PI_2,
        },
        line([12.0, -8.0, 0.0], [12.0, 10.0, 0.0]),
    ];
    let got = sweep_placed(&across(-10.0, 2.1, 1.0), &path, SweepFrame::Follow, true);
    past_corner(&got, 1, 2.1, 2.0);
    let (b, _, route) = sweep_placed(&across(-10.0, 1.9, 1.0), &path, SweepFrame::Follow, true)
        .expect("half width 1.9 builds");
    assert_eq!(route, SweepRoute::Segments);
    let want = 2.0 * 1.9 * (28.0 + PI);
    let got = b.volume(1e-8).unwrap();
    assert!(rel(got, want) < 1e-9, "volume {got} vs {want}");
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    // the 4 profile edges' walls along the 3 pieces and the 2 caps; the profile's 4 edges at
    // the 4 sections and 4 rails along each piece; its 4 corners at the 4 sections
    assert_eq!(b.counts().unwrap(), [14, 28, 16]);
    let got = curve_sweep(
        &across(-10.0, 2.1, 1.0),
        &path,
        SweepFrame::Follow,
        true,
        Contract::Closed,
    )
    .map(|(b, placed)| (b, placed, SweepRoute::Curve(SweepFrame::Follow)));
    past_corner(&got, 1, 2.1, 2.0);
}

/// Along an open path of a line, an R3 quarter turn, a line, an R1.5 quarter turn and a line,
/// a 4 x 1 rectangle reaching 2 in passes the second turn's centre (by 0.5) and not the
/// first's: refused at piece 3 after being carried round the first turn.
#[test]
fn a_section_carried_round_one_corner_is_refused_at_a_tighter_one() {
    rig_fixes();
    let quarter = |c: [f64; 3], reference: [f64; 3], radius: f64| Curve::Arc {
        center: c,
        axis: Z,
        reference,
        radius,
        start: 0.0,
        end: FRAC_PI_2,
    };
    let path = [
        line([0.0, -10.0, 0.0], [10.0, -10.0, 0.0]),
        quarter([10.0, -7.0, 0.0], [0.0, -1.0, 0.0], 3.0),
        line([13.0, -7.0, 0.0], [13.0, 5.0, 0.0]),
        quarter([11.5, 5.0, 0.0], [1.0, 0.0, 0.0], 1.5),
        line([11.5, 6.5, 0.0], [0.0, 6.5, 0.0]),
    ];
    let got = sweep_placed(&across(-10.0, 2.0, 1.0), &path, SweepFrame::Follow, true);
    past_corner(&got, 3, 2.0, 1.5);
}

/// Round the R2 rounded rectangle: a disc of radius 2.5 centred on the path (a pipe, its
/// furthest point inside the circle) is refused with reach 2.5; a section with two points past
/// the centres, 2.5 and 2.2 in, is refused with the further, 2.5; a 2w x 1 rectangle with
/// w = 2.000001, 1e-6 past the centres and so within the corner band (about 1.4e-5), is not
/// refused for its reach. Round a circle in two halves (arcs about one axis, a revolve) a
/// section wholly past the centre is not refused for its reach either.
#[test]
fn a_pipe_and_a_stepped_section_are_refused_with_their_furthest_reach() {
    rig_fixes();
    let path = rounded_rectangle(20.0, 10.0, 2.0);
    let disc = [circle(
        [0.0, -10.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        2.5,
    )];
    let got = sweep_placed(&disc, &path, SweepFrame::Follow, true);
    past_corner(&got, 1, 2.5, 2.0);
    let stepped = polygon(&[
        [0.0, -10.0, 0.0],
        [0.0, -7.5, 0.0],
        [0.0, -7.8, 1.0],
        [0.0, -10.0, 1.0],
    ]);
    let got = sweep_placed(&stepped, &path, SweepFrame::Follow, true);
    past_corner(&got, 1, 2.5, 2.0);
    let got = sweep_placed(
        &across(-10.0, 2.000_001, 1.0),
        &path,
        SweepFrame::Follow,
        true,
    );
    assert!(
        !matches!(got, Err(Error::SectionPastCorner { .. })),
        "{}",
        built(&got)
    );
    let half = |reference: [f64; 3]| Curve::Arc {
        center: [0.0; 3],
        axis: Z,
        reference,
        radius: 3.0,
        start: 0.0,
        end: PI,
    };
    let halves = [half([0.0, -1.0, 0.0]), half([0.0, 1.0, 0.0])];
    let beyond = polygon(&[
        [0.0, 1.0, 0.0],
        [0.0, 2.0, 0.0],
        [0.0, 2.0, 1.0],
        [0.0, 1.0, 1.0],
    ]);
    let got = curve_sweep(&beyond, &halves, SweepFrame::Follow, true, Contract::Closed)
        .map(|(b, placed)| (b, placed, SweepRoute::Curve(SweepFrame::Follow)));
    assert!(
        !matches!(got, Err(Error::SectionPastCorner { .. })),
        "{}",
        built(&got)
    );
}

/// The lip of tangency-labs/solidcore#3294 round its perimeter, both moved by a million in x and
/// y: still refused with reach 3.6 (to 1e-8, the coordinates' rounding) and radius 3.
#[test]
fn a_section_past_a_corner_far_from_the_origin_is_refused() {
    rig_fixes();
    let far = 1e6;
    let moved = |c: &Curve| match c {
        Curve::Line { start, end } => Curve::Line {
            start: [start[0] + far, start[1] + far, start[2]],
            end: [end[0] + far, end[1] + far, end[2]],
        },
        Curve::Arc {
            center,
            axis,
            reference,
            radius,
            start,
            end,
        } => Curve::Arc {
            center: [center[0] + far, center[1] + far, center[2]],
            axis: *axis,
            reference: *reference,
            radius: *radius,
            start: *start,
            end: *end,
        },
        other @ Curve::Nurbs { .. } => panic!("not moved: {other:?}"),
    };
    let lip: Vec<Curve> = r3_lip().iter().map(moved).collect();
    let path: Vec<Curve> = r3_perimeter().iter().map(moved).collect();
    match sweep_placed(&lip, &path, SweepFrame::Follow, true) {
        Err(Error::SectionPastCorner {
            piece,
            reach,
            radius,
        }) => {
            assert_eq!(piece, 1);
            assert!((reach - 3.6).abs() < 1e-8, "{reach}");
            assert!((radius - 3.0).abs() < 1e-8, "{radius}");
        }
        got => panic!("{}", built(&got)),
    }
}

/// The hexagon of tangency-labs/solidcraft#24712, circumradius 20 in the plane y = 0 (x, z),
/// corners as the sketch solver left them (up to 1.4e-10 off the exact ones), or exact.
fn hexagon_24712(exact: bool) -> [[f64; 3]; 6] {
    let xz = if exact {
        let s = 20.0 * (PI / 3.0).sin();
        [
            [s, -10.0],
            [s, 10.0],
            [0.0, 20.0],
            [-s, 10.0],
            [-s, -10.0],
            [0.0, -20.0],
        ]
    } else {
        [
            [17.320508075768473, -10.00000000013016],
            [17.320508075769897, 9.999999999991259],
            [2.320731563091557e-11, 20.000000000133557],
            [-17.320508075785835, 10.000000000098659],
            [-17.320508075828922, -10.00000000002355],
            [-6.130231604787143e-11, -20.00000000013283],
        ]
    };
    xz.map(|[x, z]| [x, 0.0, z])
}

/// tangency-labs/solidcraft#24712: a hexagon of circumradius 20 with a hole of diameter 22,
/// swept along a line of 15 in y, a quarter turn of radius 20 about x up to z = 20 and a line
/// of 15 in z. The turn's axis, x through (0, 15, 20), touches the hexagon's top corner. With
/// the corners the sketch solver left (that corner 1.3e-10 above the axis), as with exact
/// ones, it is the solid of the profile's area times the way its centroid goes (Pappus):
/// `A 30 + A (20 - zc) pi / 2`, the area and centroid from the corners (shoelace).
/// The hexagon's 6 sides and the hole's circle sweep a wall along each of the 3 pieces, with
/// the 2 caps 23 faces; the 7 profile edges at the 4 sections and a rail per profile vertex
/// along each piece, but none round the turn for the corner on its axis, 28 + 20 = 48 edges;
/// the 7 vertices at the 4 sections, the corner on the axis one vertex at both ends of the
/// turn, 27.
#[test]
fn a_hexagon_touching_a_turns_axis_sweeps_along_line_turn_line() {
    rig_fixes();
    let path = line_turn_line_24712([0.0; 3]);
    for exact in [true, false] {
        let corners = hexagon_24712(exact);
        let (mut twice_area, mut moment) = (0.0, 0.0);
        for i in 0..6 {
            let (a, b) = (corners[i], corners[(i + 1) % 6]);
            let cross = a[0] * b[2] - b[0] * a[2];
            twice_area += cross;
            moment += cross * (a[2] + b[2]);
        }
        let hexagon = twice_area / 2.0;
        let zc_hexagon = moment / (3.0 * twice_area);
        let area = hexagon - PI * 121.0;
        let zc = hexagon * zc_hexagon / area;
        let want = area * 30.0 + area * (20.0 - zc) * FRAC_PI_2;
        let mut profile = polygon(&corners);
        profile.push(circle([0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], 11.0));
        let got = sweep_placed(&profile, &path, SweepFrame::Follow, true);
        let Ok((b, _, route)) = &got else {
            panic!("exact corners {exact}: {}", built(&got));
        };
        assert_eq!(*route, SweepRoute::Segments, "exact corners {exact}");
        let check = b.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "exact corners {exact}: {check:?}");
        assert_eq!(b.counts().unwrap(), [23, 48, 27], "exact corners {exact}");
        let volume = b.volume(1e-10).unwrap();
        assert!(
            rel(volume, want) < 1e-9,
            "exact corners {exact}: volume {volume} vs {want}"
        );
    }
}

/// The path of tangency-labs/solidcraft#24712 moved by `s`: a line of 15 in y, a quarter turn
/// of radius 20 about x up to z = 20, a line of 15 in z.
fn line_turn_line_24712(s: [f64; 3]) -> [Curve; 3] {
    let at = |p: [f64; 3]| [p[0] + s[0], p[1] + s[1], p[2] + s[2]];
    [
        line(at([0.0, 0.0, 0.0]), at([0.0, 15.0, 0.0])),
        Curve::Arc {
            center: at([0.0, 15.0, 20.0]),
            axis: [1.0, 0.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: 20.0,
            start: 0.0,
            end: FRAC_PI_2,
        },
        line(at([0.0, 35.0, 20.0]), at([0.0, 35.0, 35.0])),
    ]
}

/// tangency-labs/solidcraft#24712's case a million from the origin in x, y and z: the solver's
/// corners (rounded there to 1.2e-10) still leave the top one off the turn's axis, and moving
/// it onto the axis must close the cones there too: a valid solid with the counts the case has
/// at the origin, 23 faces, 48 edges and 27 vertices.
#[test]
fn a_hexagon_touching_a_turns_axis_far_from_the_origin_sweeps() {
    rig_fixes();
    let s = [1e6; 3];
    let corners = hexagon_24712(false).map(|c| [c[0] + s[0], c[1] + s[1], c[2] + s[2]]);
    let mut profile = polygon(&corners);
    profile.push(circle(s, [0.0, -1.0, 0.0], [1.0, 0.0, 0.0], 11.0));
    let got = sweep_placed(&profile, &line_turn_line_24712(s), SweepFrame::Follow, true);
    let Ok((b, _, route)) = &got else {
        panic!("{}", built(&got));
    };
    assert_eq!(*route, SweepRoute::Segments);
    let check = b.check(CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check:?}");
    assert_eq!(b.counts().unwrap(), [23, 48, 27]);
}

/// A 10 x (30 + d) rectangle in the plane y = 0, x from 0 to 10 and z from -10 to 20 + d,
/// along tangency-labs/solidcraft#24712's path: its top side lies on the turn's axis and its
/// sides x = 0 and x = 10 are square to the axis, so round the turn they sweep quarter discs
/// (the plane the rotational sweep trims), each closing to its top corner on the axis. With
/// d = 0 and d = 1.3e-10 (the top corners a hair past the axis, as a solver leaves them) a
/// solid of the area times the way its centroid goes (Pappus), `A 30 + A (20 - zc) pi / 2`
/// with `A = 10 (30 + d)` and `zc = 5 + d / 2`. The 4 sides' walls along the 3 pieces but
/// none round the turn for the top side, with the 2 caps, 13 faces; the 4 sides at the 4
/// sections, the top side one edge at both ends of the turn, and a rail per corner along each
/// line and per bottom corner round the turn, 15 + 10 = 25 edges; the 4 corners at the 4
/// sections, the top two one vertex at both ends of the turn, 14 vertices.
#[test]
fn a_side_square_to_a_turns_axis_ending_on_it_sweeps_a_quarter_disc() {
    rig_fixes();
    for d in [0.0, 1.3e-10] {
        let top = 20.0 + d;
        let profile = polygon(&[
            [0.0, 0.0, -10.0],
            [10.0, 0.0, -10.0],
            [10.0, 0.0, top],
            [0.0, 0.0, top],
        ]);
        let got = sweep_placed(
            &profile,
            &line_turn_line_24712([0.0; 3]),
            SweepFrame::Follow,
            true,
        );
        let Ok((b, _, route)) = &got else {
            panic!("d {d}: {}", built(&got));
        };
        assert_eq!(*route, SweepRoute::Segments, "d {d}");
        let check = b.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "d {d}: {check:?}");
        assert_eq!(b.counts().unwrap(), [13, 25, 14], "d {d}");
        let area = 10.0 * (top + 10.0);
        let zc = (top - 10.0) / 2.0;
        let want = area * 30.0 + area * (20.0 - zc) * FRAC_PI_2;
        let volume = b.volume(1e-10).unwrap();
        assert!(rel(volume, want) < 1e-9, "d {d}: volume {volume} vs {want}");
    }
}

/// Round the closed R2 rounded rectangle a 2w x 1 rectangle centred on the path, w = 2 -
/// 1.2e-5: its inner edge passes 1.2e-5 short of each corner arc's axis, inside the corner's
/// band (about 1.4e-5) and outside the sweep's tolerance (1e-5). Such an end is not moved
/// onto the axis (only one within the tolerance is): the solid of the profile's area times
/// the path's length (Pappus), `2 w (2 (40 - 4) + 2 (20 - 4) + 4 pi)`.
#[test]
fn a_closed_sweep_whose_inner_edge_is_in_the_corner_band_is_a_solid() {
    rig_fixes();
    let w = 2.0 - 1.2e-5;
    let length = 2.0 * (40.0 - 4.0) + 2.0 * (20.0 - 4.0) + 4.0 * PI;
    let (_, route) = closed_sweep(
        "in the band",
        &across(-10.0, w, 1.0),
        &rounded_rectangle(20.0, 10.0, 2.0),
        2.0 * w * length,
    );
    assert_eq!(route, SweepRoute::Segments);
}

/// The ends of a sweep whose path comes back onto the plane it left: a triangle with legs 0.3
/// and 0.7 on the plane x = 0, drawn again 0.22 along its short leg, shares the triangle 0.08
/// wide between the two; half a millimetre along, the two are apart. The section is its
/// segments in order, and one left open is no region.
#[test]
fn ends_back_to_back_share_area_only_where_the_section_overlaps_itself() {
    use solidcore_ops::sweep::ends_back_to_back;
    use solidcore_record::{Plane, Seg2, Vec2, Vec3};
    let corners = [
        Vec2::new(-12.0, 1.25),
        Vec2::new(-12.0, 0.95),
        Vec2::new(-11.3, 1.25),
    ];
    let tri: Vec<Seg2> = (0..3)
        .map(|i| Seg2::Line {
            a: corners[i],
            b: corners[(i + 1) % 3],
        })
        .collect();
    let at = |y: f64| Plane {
        origin: Vec3::new(0.0, y, 0.0),
        x: Vec3::new(0.0, 0.0, -1.0),
        y: Vec3::new(0.0, 1.0, 0.0),
    };
    assert_eq!(
        ends_back_to_back(&tri, &at(0.0), &at(-0.22)).unwrap(),
        Some(true)
    );
    assert_eq!(
        ends_back_to_back(&tri, &at(0.0), &at(-0.5)).unwrap(),
        Some(false)
    );
    assert_eq!(
        ends_back_to_back(&tri[..2], &at(0.0), &at(-0.22)).unwrap(),
        None
    );
}

/// The frames the angle and strength of a loft act on, for the 100 x 100 square on z = 0 lofted
/// to the circle of radius 30 at height 80 (four arcs from -45 degrees, each over one side):
/// at the middle of the side x = 50 the ruled wall leaves towards the circle's point (30, 0,
/// 80) at the speed of that chord, square to the plane's normal +Z and the side's outward
/// normal +X; at that circle point it leaves back down the same chord, the normal -Z.
#[test]
fn loft_end_frames_read_the_free_skin_at_its_ends() {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let square = polygon(&[
        [50.0, -50.0, 0.0],
        [50.0, 50.0, 0.0],
        [-50.0, 50.0, 0.0],
        [-50.0, -50.0, 0.0],
    ]);
    let circle: Vec<Curve> = (0..4)
        .map(|q| Curve::Arc {
            center: [0.0, 0.0, 80.0],
            axis: Z,
            reference: [s, -s, 0.0],
            radius: 30.0,
            start: f64::from(q) * FRAC_PI_2,
            end: f64::from(q + 1) * FRAC_PI_2,
        })
        .collect();
    let middle = LoftEndAt {
        curve: 0,
        fraction: 0.5,
    };
    let [bottom, top] = loft_end_frames(&[square, circle], 1, true, [middle; 2]).unwrap();
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9);
    let chord = (20.0f64 * 20.0 + 80.0 * 80.0).sqrt();
    let up = [-20.0 / chord, 0.0, 80.0 / chord];
    assert!(near(bottom.foot, [50.0, 0.0, 0.0]), "{bottom:?}");
    assert!(near(bottom.leaving, up), "{bottom:?}");
    // The wall is ruled between a line (weights 1) and a rational quarter arc, whose weight at
    // its middle is (1 + cos 45°) / 2. A ruled rational wall leaves its first section at the
    // chord times the far weight over the near one.
    let weight = 0.5 * (1.0 + (0.5 * FRAC_PI_2).cos());
    assert!((bottom.speed - chord * weight).abs() < 1e-9, "{bottom:?}");
    assert!((bottom.tangent[1].abs() - 1.0).abs() < 1e-9, "{bottom:?}");
    assert_eq!(bottom.normal.map(|n| near(n, Z)), Some(true), "{bottom:?}");
    assert_eq!(
        bottom.outward.map(|n| near(n, [1.0, 0.0, 0.0])),
        Some(true),
        "{bottom:?}"
    );
    assert!(near(top.foot, [30.0, 0.0, 80.0]), "{top:?}");
    assert!(near(top.leaving, [-up[0], 0.0, -up[2]]), "{top:?}");
    assert_eq!(
        top.normal.map(|n| near(n, [0.0, 0.0, -1.0])),
        Some(true),
        "{top:?}"
    );
    assert_eq!(
        top.outward.map(|n| near(n, [1.0, 0.0, 0.0])),
        Some(true),
        "{top:?}"
    );
}

/// A short loft of two circles of radius 0.8, 2 apart, with both ends turned 80 degrees inward
/// at strength 2.9: the walls bulge in by well over 1 half way (a cubic leaving at 2.9 times the
/// chord, turned 80 degrees, bulges by a quarter of that), past the axis, so the circles of the
/// loft between shrink through a point and turn over. Its walls are not proved regular and the
/// loft is refused, naming both ends; at 20 degrees and strength 1.2 the bulge is about 0.2 and
/// the loft builds.
#[test]
fn a_loft_whose_end_angle_and_strength_fold_its_walls_is_refused() {
    let ring = |z: f64| vec![circle([0.0, 0.0, z], Z, [1.0, 0.0, 0.0], 0.8)];
    let sections = [ring(0.0), ring(2.0)];
    let leave = |deg: f64, strength: f64| LoftLeave {
        angle: -deg.to_radians(),
        strength,
    };
    let folded = loft_leaving(&sections, 1, true, [leave(80.0, 2.9); 2]);
    let reason = match folded {
        Err(Error::Refused { reason, .. }) => reason,
        other => panic!("{:?}", other.err()),
    };
    assert!(
        reason.contains("fold") && reason.contains("both"),
        "{reason}"
    );
    let mild = loft_leaving(&sections, 1, true, [leave(20.0, 1.2); 2]).unwrap();
    assert!(mild.check(CheckLevel::All).unwrap().is_valid());
}

/// Matched sections keep their pairing through the skin where their planes turn: a square on
/// z = 0 from its corner (10, -10, 0) and a square on a plane tilted about x, wound the same
/// way about its normal and given from the corner a quarter turn on (the match's connector
/// there). The skin of matched sections joins each corner to the corner given in the same
/// place, by an edge; it does not move the second start to the corner nearest the first, as
/// the skin of unmatched sections does. Tilted 30 degrees above the first square, and tilted
/// 40 degrees beside it (the step between the centroids, (0, 40, 6), leaves the first plane
/// upwards and the second below its normal, where the skin of unmatched sections turns the
/// second loop round).
#[test]
fn matched_sections_on_turned_planes_keep_their_starts_through_the_skin() {
    for (degrees, offset) in [(30.0f64, [0.0, 0.0, 20.0]), (40.0, [0.0, 40.0, 6.0])] {
        let (c, s) = (degrees.to_radians().cos(), degrees.to_radians().sin());
        let tilted = |x: f64, y: f64| [x + offset[0], y * c + offset[1], y * s + offset[2]];
        let corners = [
            [10.0, -10.0, 0.0],
            [10.0, 10.0, 0.0],
            [-10.0, 10.0, 0.0],
            [-10.0, -10.0, 0.0],
        ];
        let given = [
            tilted(8.0, 8.0),
            tilted(-8.0, 8.0),
            tilted(-8.0, -8.0),
            tilted(8.0, -8.0),
        ];
        let b = loft_leaving(
            &[polygon(&corners), polygon(&given)],
            1,
            true,
            [LoftLeave::default(); 2],
        )
        .unwrap();
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "tilted {degrees}: not a valid body"
        );
        let (record, _) = b.to_record().unwrap();
        let near = |p: [f64; 3], q: [f64; 3]| (0..3).all(|i| (p[i] - q[i]).abs() < 1e-6);
        for (from, to) in corners.into_iter().zip(given) {
            let joined = record.edges.iter().any(|e| {
                let [a, b] = e.vertices.map(|j| record.vertices[j as usize].point);
                (near(a, from) && near(b, to)) || (near(a, to) && near(b, from))
            });
            assert!(joined, "tilted {degrees}: no edge joins {from:?} to {to:?}");
        }
    }
}

/// Creases along the connector edges of a sheet lofted through a circle (z = 0), a closed
/// spline (z = 10) and a square (z = 20), four runs each meeting at the square's corners
/// (10, 10)-wise: the circle's quarters and the spline's four cubics are tangent there, the
/// square has its corners. Each connector runs straight up (its three points share x and y), so
/// the walls' tangent planes at a station differ only in their tangents along the sections.
///
/// The spline's tangents at the joints are turned 30 degrees from the circle's and its cubics
/// leave and reach them at very different speeds (handle lengths 3 to 14), so their speed
/// ratios there (0.6 to 1.17) differ from the circle's (1). The joints are matched among the
/// circle and the spline (tangent there) and the square is left as it is: with `L_k(u)` the
/// across basis of section `k` (`S(u, v) = sum L_k(u) Q_k(v)`, `L_k(u_m) = delta`), the walls'
/// tangents either side are `S_v- = sum L_k Q_k'-` and `S_v+ = tau S_v- + L_s(u) E`, `tau` the
/// matched ratio and `E = Q_s'+ - tau Q_s'-` the square's corner, so the walls meet at
/// `angle(S_v-, tau S_v- + L_s(u) E)` (both horizontal here). At the circle and the spline
/// `L_s = 0`: no crease. At the square the corner's 90 degrees. Ruled across (degree 1), `L_s`
/// is 0 on the whole span between the circle and the spline: no crease there at all. Quadratic
/// across, `L_s` is the square's Lagrange quadratic, about -1/8 half way between the circle and
/// the spline, and the crease there is about `atan(|L_s E| / |S_v|)` (some degrees): the profile
/// is printed, not asserted, as no construction of the global skin removes it.
#[test]
fn smooth_sections_beside_a_cornered_one_are_matched_at_its_corners() {
    use solidcore::topology::edge;
    use solidcore_ops::sweep::{loft_runs, LoftCurve, LoftRunSection};
    let c = std::f64::consts::FRAC_1_SQRT_2;
    let joints = [[10.0, -10.0], [10.0, 10.0], [-10.0, 10.0], [-10.0, -10.0]];
    let next = |k: usize| joints[(k + 1) % 4];
    // The circle of radius 10 sqrt 2 through the joints, in rational quarters.
    let apexes = [[20.0, 0.0], [0.0, 20.0], [-20.0, 0.0], [0.0, -20.0]];
    let circle: Vec<LoftCurve> = (0..4)
        .map(|k| {
            let (a, b, m) = (joints[k], next(k), apexes[k]);
            LoftCurve {
                degree: 2,
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                points: vec![
                    [a[0], a[1], 0.0, 1.0],
                    [c * m[0], c * m[1], 0.0, c],
                    [b[0], b[1], 0.0, 1.0],
                ],
            }
        })
        .collect();
    // The spline through the joints, its tangents turned 30 degrees, its handles uneven.
    let tangent = |k: usize| {
        let phi = (-45.0 + 90.0 * k as f64 + 90.0 + 30.0_f64).to_radians();
        [det::cos(phi), det::sin(phi)]
    };
    let (out, back) = ([3.0, 14.0, 4.0, 12.0], [12.0, 4.0, 13.0, 5.0]);
    let spline: Vec<LoftCurve> = (0..4)
        .map(|k| {
            let (a, b) = (joints[k], next(k));
            let (ta, tb) = (tangent(k), tangent((k + 1) % 4));
            LoftCurve {
                degree: 3,
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                points: vec![
                    [a[0], a[1], 10.0, 1.0],
                    [a[0] + out[k] * ta[0], a[1] + out[k] * ta[1], 10.0, 1.0],
                    [b[0] - back[k] * tb[0], b[1] - back[k] * tb[1], 10.0, 1.0],
                    [b[0], b[1], 10.0, 1.0],
                ],
            }
        })
        .collect();
    let square: Vec<LoftCurve> = (0..4)
        .map(|k| {
            let (a, b) = (joints[k], next(k));
            LoftCurve {
                degree: 1,
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: vec![[a[0], a[1], 20.0, 1.0], [b[0], b[1], 20.0, 1.0]],
            }
        })
        .collect();
    let sections: Vec<LoftRunSection> = [circle, spline, square]
        .into_iter()
        .map(|pieces| LoftRunSection {
            pieces,
            joins: vec![false; 4],
        })
        .collect();
    let runs = loft_runs(&sections, true, true).unwrap();
    let curves: Vec<Vec<Curve>> = runs
        .iter()
        .map(|s| {
            s.iter()
                .map(|r| Curve::Nurbs {
                    degree: r.curve.degree,
                    points: r
                        .curve
                        .points
                        .iter()
                        .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3], h[3]])
                        .collect(),
                    knots: r.curve.knots.clone(),
                })
                .collect()
        })
        .collect();
    for degree in [1, 2] {
        let (body, _) = loft_sheet(&curves, degree).unwrap();
        let (k, b) = common::kernel_copy(&body);
        // (height, angle in degrees) at 21 stations of every edge running up between walls
        let mut profile: Vec<(f64, f64)> = Vec::new();
        for &e in b.edge_list() {
            if edge::faces(&b, e, None).unwrap().len() != 2 {
                continue;
            }
            let curve = edge::curve(&b, e).unwrap().unwrap();
            let interval = edge::interval(&b, e).unwrap();
            let at = |t: f64| curve.evaluate_point(&k, interval.evaluate(t)).unwrap();
            if (at(0.0).z - at(1.0).z).abs() < 1e-6 {
                continue;
            }
            for i in 0..=20 {
                let p = at(f64::from(i) / 20.0);
                profile.push((p.z, common::wall_angle(&k, &b, e, p).to_degrees()));
            }
        }
        profile.sort_by(|x, y| x.0.total_cmp(&y.0));
        eprintln!(
            "degree {degree}: the walls' angle along the connectors (z, degrees): {profile:?}"
        );
        let (mut at_smooth, mut at_corner) = (0, 0);
        for &(z, angle) in &profile {
            if z.abs() < 1e-7 || (z - 10.0).abs() < 1e-7 {
                at_smooth += 1;
                assert!(angle < 1e-6, "degree {degree}: {angle} degrees at z = {z}");
            } else if (z - 20.0).abs() < 1e-7 {
                at_corner += 1;
                assert!(
                    (angle - 90.0).abs() < 1e-6,
                    "degree {degree}: {angle} at the square"
                );
            } else if degree == 1 && z < 10.0 {
                assert!(
                    angle < 1e-6,
                    "ruled: {angle} degrees at z = {z}, between smooth ones"
                );
            }
        }
        assert!(at_smooth > 0 && at_corner > 0, "{profile:?}");
    }
}

/// #25994: cosine-spaced wing sections with an extra fit point 40 mm from the
/// trailing edge. Nearby but distinct chord knots must not be moved: doing so
/// introduces creases and made the released loft refuse its control net.
#[test]
// The section points are the repro's airfoil coordinates; one of them is near pi/6 by chance.
#[allow(clippy::approx_constant)]
fn uneven_wing_fit_knots_preserve_a_closed_loft() {
    use solidcore_ops::sweep::{loft_runs, LoftCurve, LoftRunSection};
    rig_fixes();
    let points: &[&[[f64; 2]]] = &[
        &[
            [300.0, 0.5],
            [299.8814, 0.5249],
            [299.5258, 0.5996],
            [298.9338, 0.7237],
            [298.1063, 0.8966],
            [297.0446, 1.1173],
            [295.7504, 1.3849],
            [294.2257, 1.6981],
            [292.473, 2.0553],
            [290.495, 2.4548],
            [288.2949, 2.8948],
            [285.8761, 3.3732],
            [283.2424, 3.8878],
            [280.398, 4.4364],
            [277.3475, 5.0163],
            [274.0956, 5.6252],
            [270.6475, 6.2604],
            [267.0086, 6.9192],
            [263.1847, 7.5988],
            [260.0, 8.155],
            [259.1818, 8.2964],
            [255.0063, 9.0093],
            [250.6648, 9.7346],
            [246.164, 10.4694],
            [241.5113, 11.211],
            [236.7138, 11.9563],
            [231.7792, 12.7027],
            [226.7153, 13.4473],
            [221.5301, 14.1873],
            [216.2318, 14.9199],
            [210.8288, 15.6424],
            [205.3296, 16.3519],
            [199.7429, 17.0458],
            [194.0775, 17.7214],
            [188.3425, 18.376],
            [182.5468, 19.007],
            [176.6997, 19.6119],
            [170.8103, 20.1879],
            [164.8881, 20.7327],
            [158.9423, 21.2437],
            [152.9823, 21.7186],
            [147.0177, 22.1551],
            [141.0577, 22.5508],
            [135.1119, 22.9038],
            [129.1897, 23.2119],
            [123.3003, 23.4733],
            [117.4532, 23.6847],
            [111.6575, 23.833],
            [105.9225, 23.9145],
            [100.2571, 23.9288],
            [94.6704, 23.8755],
            [89.1712, 23.7544],
            [83.7682, 23.5659],
            [78.4699, 23.3105],
            [73.2847, 22.9891],
            [68.2208, 22.603],
            [63.2862, 22.1537],
            [58.4887, 21.643],
            [53.836, 21.0731],
            [49.3352, 20.4463],
            [44.9937, 19.7655],
            [40.8182, 19.0335],
            [36.8153, 18.2535],
            [32.9914, 17.4288],
            [29.3525, 16.563],
            [25.9044, 15.6596],
            [22.6525, 14.7225],
            [19.602, 13.7553],
            [16.7576, 12.7618],
            [14.1239, 11.7458],
            [11.7051, 10.7109],
            [9.505, 9.6608],
            [7.527, 8.5987],
            [5.7743, 7.5278],
            [4.2496, 6.4513],
            [2.9554, 5.3716],
            [1.8937, 4.2913],
            [1.0662, 3.2125],
            [0.4742, 2.1368],
            [0.1186, 1.0656],
            [0.0, 0.0],
            [0.1186, -1.0419],
            [0.4742, -2.0421],
            [1.0662, -3.0002],
            [1.8937, -3.9156],
            [2.9554, -4.7878],
            [4.2496, -5.6164],
            [5.7743, -6.4008],
            [7.527, -7.1405],
            [9.505, -7.8351],
            [11.7051, -8.4841],
            [14.1239, -9.0872],
            [16.7576, -9.6443],
            [19.602, -10.1551],
            [22.6525, -10.6196],
            [25.9044, -11.0379],
            [29.3525, -11.4104],
            [32.9914, -11.7376],
            [36.8153, -12.0199],
            [40.8182, -12.2583],
            [44.9937, -12.4538],
            [49.3352, -12.6076],
            [53.836, -12.7211],
            [58.4887, -12.796],
            [63.2862, -12.8341],
            [68.2208, -12.8372],
            [73.2847, -12.8077],
            [78.4699, -12.7478],
            [83.7682, -12.6598],
            [89.1712, -12.5464],
            [94.6704, -12.4101],
            [100.2571, -12.2536],
            [105.9225, -12.0797],
            [111.6575, -11.891],
            [117.4532, -11.6901],
            [123.3003, -11.4774],
            [129.1897, -11.2432],
            [135.1119, -10.9884],
            [141.0577, -10.7151],
            [147.0177, -10.4254],
            [152.9823, -10.1215],
            [158.9423, -9.8054],
            [164.8881, -9.4789],
            [170.8103, -9.1441],
            [176.6997, -8.8025],
            [182.5468, -8.456],
            [188.3425, -8.1059],
            [194.0775, -7.7538],
            [199.7429, -7.401],
            [205.3296, -7.0486],
            [210.8288, -6.6979],
            [216.2318, -6.3498],
            [221.5301, -6.0052],
            [226.7153, -5.6652],
            [231.7792, -5.3304],
            [236.7138, -5.0016],
            [241.5113, -4.6795],
            [246.164, -4.3647],
            [250.6648, -4.058],
            [255.0063, -3.7599],
            [259.1818, -3.4711],
            [260.0, -3.4142],
            [263.1847, -3.192],
            [267.0086, -2.9234],
            [270.6475, -2.6658],
            [274.0956, -2.4198],
            [277.3475, -2.1861],
            [280.398, -1.9651],
            [283.2424, -1.7575],
            [285.8761, -1.5639],
            [288.2949, -1.3849],
            [290.495, -1.2209],
            [292.473, -1.0727],
            [294.2257, -0.9405],
            [295.7504, -0.825],
            [297.0446, -0.7265],
            [298.1063, -0.6454],
            [298.9338, -0.582],
            [299.5258, -0.5365],
            [299.8814, -0.5091],
            [300.0, -0.5],
        ],
        &[
            [298.8333, 0.5],
            [298.7164, 0.5246],
            [298.3657, 0.5982],
            [297.782, 0.7206],
            [296.9659, 0.891],
            [295.919, 1.1087],
            [294.6428, 1.3725],
            [293.1393, 1.6813],
            [291.4109, 2.0335],
            [289.4604, 2.4274],
            [287.2908, 2.8613],
            [284.9056, 3.333],
            [282.3085, 3.8404],
            [279.5036, 4.3812],
            [276.4955, 4.9531],
            [273.2887, 5.5534],
            [269.8885, 6.1797],
            [266.3001, 6.8292],
            [262.5294, 7.4993],
            [258.8333, 8.1438],
            [258.5821, 8.1872],
            [254.4646, 8.8901],
            [250.1833, 9.6052],
            [245.7451, 10.3297],
            [241.1569, 11.0608],
            [236.4261, 11.7958],
            [231.5601, 12.5317],
            [226.5665, 13.2658],
            [221.4533, 13.9954],
            [216.2286, 14.7177],
            [210.9006, 15.43],
            [205.4778, 16.1295],
            [199.9687, 16.8137],
            [194.382, 17.4798],
            [188.7266, 18.1252],
            [183.0114, 18.7473],
            [177.2455, 19.3436],
            [171.438, 19.9115],
            [165.598, 20.4485],
            [159.7347, 20.9523],
            [153.8576, 21.4205],
            [147.9758, 21.8508],
            [142.0986, 22.2409],
            [136.2354, 22.5888],
            [130.3954, 22.8925],
            [124.5878, 23.1502],
            [118.8219, 23.3585],
            [113.1067, 23.5045],
            [107.4513, 23.5848],
            [101.8646, 23.5988],
            [96.3555, 23.546],
            [90.9327, 23.4265],
            [85.6047, 23.2405],
            [80.38, 22.9885],
            [75.2668, 22.6715],
            [70.2733, 22.2907],
            [65.4072, 21.8475],
            [60.6764, 21.3437],
            [56.0882, 20.7816],
            [51.65, 20.1635],
            [47.3688, 19.492],
            [43.2513, 18.7701],
            [39.304, 18.0008],
            [35.5332, 17.1875],
            [31.9448, 16.3336],
            [28.5446, 15.4427],
            [25.3379, 14.5185],
            [22.3297, 13.5647],
            [19.5249, 12.5849],
            [16.9278, 11.583],
            [14.5426, 10.5624],
            [12.373, 9.5268],
            [10.4224, 8.4794],
            [8.6941, 7.4234],
            [7.1906, 6.3618],
            [5.9143, 5.2971],
            [4.8674, 4.2318],
            [4.0514, 3.1679],
            [3.4676, 2.1071],
            [3.1169, 1.0508],
            [3.0, 0.0],
            [3.1169, -1.0274],
            [3.4676, -2.0138],
            [4.0514, -2.9585],
            [4.8674, -3.8612],
            [5.9143, -4.7214],
            [7.1906, -5.5385],
            [8.6941, -6.312],
            [10.4224, -7.0415],
            [12.373, -7.7265],
            [14.5426, -8.3665],
            [16.9278, -8.9614],
            [19.5249, -9.5107],
            [22.3297, -10.0145],
            [25.3379, -10.4726],
            [28.5446, -10.8852],
            [31.9448, -11.2527],
            [35.5332, -11.5753],
            [39.304, -11.8538],
            [43.2513, -12.089],
            [47.3688, -12.2819],
            [51.65, -12.4336],
            [56.0882, -12.5457],
            [60.6764, -12.6196],
            [65.4072, -12.6573],
            [70.2733, -12.6605],
            [75.2668, -12.6315],
            [80.38, -12.5725],
            [85.6047, -12.4859],
            [90.9327, -12.3742],
            [96.3555, -12.2399],
            [101.8646, -12.0858],
            [107.4513, -11.9144],
            [113.1067, -11.7284],
            [118.8219, -11.5305],
            [124.5878, -11.3208],
            [130.3954, -11.09],
            [136.2354, -10.8389],
            [142.0986, -10.5695],
            [147.9758, -10.284],
            [153.8576, -9.9845],
            [159.7347, -9.6729],
            [165.598, -9.3511],
            [171.438, -9.021],
            [177.2455, -8.6844],
            [183.0114, -8.3428],
            [188.7266, -7.9977],
            [194.382, -7.6506],
            [199.9687, -7.3028],
            [205.4778, -6.9555],
            [210.9006, -6.6097],
            [216.2286, -6.2666],
            [221.4533, -5.927],
            [226.5665, -5.5917],
            [231.5601, -5.2617],
            [236.4261, -4.9376],
            [241.1569, -4.6201],
            [245.7451, -4.3098],
            [250.1833, -4.0075],
            [254.4646, -3.7136],
            [258.5821, -3.4289],
            [258.8333, -3.4114],
            [262.5294, -3.1538],
            [266.3001, -2.889],
            [269.8885, -2.6351],
            [273.2887, -2.3926],
            [276.4955, -2.1621],
            [279.5036, -1.9443],
            [282.3085, -1.7397],
            [284.9056, -1.5488],
            [287.2908, -1.3723],
            [289.4604, -1.2107],
            [291.4109, -1.0645],
            [293.1393, -0.9343],
            [294.6428, -0.8204],
            [295.919, -0.7233],
            [296.9659, -0.6433],
            [297.782, -0.5808],
            [298.3657, -0.536],
            [298.7164, -0.509],
            [298.8333, -0.5],
        ],
        &[
            [297.6667, 0.5],
            [297.5514, 0.5242],
            [297.2057, 0.5968],
            [296.6301, 0.7174],
            [295.8256, 0.8854],
            [294.7934, 1.1],
            [293.5351, 1.3602],
            [292.0528, 1.6645],
            [290.3488, 2.0117],
            [288.4257, 2.4001],
            [286.2867, 2.8277],
            [283.9351, 3.2928],
            [281.3745, 3.793],
            [278.6092, 4.3261],
            [275.6434, 4.8898],
            [272.4818, 5.4817],
            [269.1295, 6.099],
            [265.5917, 6.7393],
            [261.874, 7.3999],
            [257.9823, 8.078],
            [257.6667, 8.1324],
            [253.9228, 8.7709],
            [249.7019, 9.4758],
            [245.3262, 10.19],
            [240.8026, 10.9107],
            [236.1384, 11.6352],
            [231.3409, 12.3606],
            [226.4177, 13.0843],
            [221.3765, 13.8035],
            [216.2254, 14.5155],
            [210.9724, 15.2176],
            [205.626, 15.9072],
            [200.1945, 16.5816],
            [194.6865, 17.2381],
            [189.1108, 17.8743],
            [183.4761, 18.4875],
            [177.7914, 19.0753],
            [172.0656, 19.635],
            [166.3078, 20.1644],
            [160.5272, 20.661],
            [154.7328, 21.1224],
            [148.9338, 21.5465],
            [143.1395, 21.931],
            [137.3588, 22.2738],
            [131.6011, 22.5731],
            [125.8753, 22.827],
            [120.1906, 23.0323],
            [114.5559, 23.1761],
            [108.9802, 23.2551],
            [103.4722, 23.2688],
            [98.0407, 23.2166],
            [92.6942, 23.0987],
            [87.4413, 22.9151],
            [82.2902, 22.6666],
            [77.249, 22.3539],
            [72.3258, 21.9783],
            [67.5282, 21.5412],
            [62.864, 21.0445],
            [58.3405, 20.4902],
            [53.9648, 19.8807],
            [49.7439, 19.2185],
            [45.6843, 18.5067],
            [41.7927, 17.7481],
            [38.075, 16.9462],
            [34.5372, 16.1043],
            [31.1848, 15.2258],
            [28.0233, 14.3146],
            [25.0575, 13.3741],
            [22.2921, 12.4081],
            [19.7316, 11.4202],
            [17.38, 10.414],
            [15.2409, 9.3928],
            [13.3179, 8.3602],
            [11.6139, 7.319],
            [10.1316, 6.2723],
            [8.8733, 5.2226],
            [7.8411, 4.1722],
            [7.0366, 3.1233],
            [6.461, 2.0774],
            [6.1153, 1.036],
            [6.0, 0.0],
            [6.1153, -1.013],
            [6.461, -1.9854],
            [7.0366, -2.9169],
            [7.8411, -3.8069],
            [8.8733, -4.655],
            [10.1316, -5.4606],
            [11.6139, -6.2232],
            [13.3179, -6.9425],
            [15.2409, -7.6179],
            [17.38, -8.249],
            [19.7316, -8.8355],
            [22.2921, -9.3772],
            [25.0575, -9.8739],
            [28.0233, -10.3256],
            [31.1848, -10.7325],
            [34.5372, -11.0949],
            [38.075, -11.413],
            [41.7927, -11.6877],
            [45.6843, -11.9197],
            [49.7439, -12.1099],
            [53.9648, -12.2597],
            [58.3405, -12.3702],
            [62.864, -12.4433],
            [67.5282, -12.4805],
            [72.3258, -12.4838],
            [77.249, -12.4553],
            [82.2902, -12.3973],
            [87.4413, -12.312],
            [92.6942, -12.202],
            [98.0407, -12.0698],
            [103.4722, -11.9179],
            [108.9802, -11.749],
            [114.5559, -11.5658],
            [120.1906, -11.3708],
            [125.8753, -11.1643],
            [131.6011, -10.9369],
            [137.3588, -10.6894],
            [143.1395, -10.424],
            [148.9338, -10.1426],
            [154.7328, -9.8474],
            [160.5272, -9.5404],
            [166.3078, -9.2233],
            [172.0656, -8.898],
            [177.7914, -8.5662],
            [183.4761, -8.2295],
            [189.1108, -7.8895],
            [194.6865, -7.5474],
            [200.1945, -7.2046],
            [205.626, -6.8623],
            [210.9724, -6.5216],
            [216.2254, -6.1834],
            [221.3765, -5.8487],
            [226.4177, -5.5183],
            [231.3409, -5.193],
            [236.1384, -4.8736],
            [240.8026, -4.5607],
            [245.3262, -4.2549],
            [249.7019, -3.9569],
            [253.9228, -3.6673],
            [257.6667, -3.4086],
            [257.9823, -3.3867],
            [261.874, -3.1156],
            [265.5917, -2.8546],
            [269.1295, -2.6043],
            [272.4818, -2.3653],
            [275.6434, -2.1382],
            [278.6092, -1.9235],
            [281.3745, -1.7218],
            [283.9351, -1.5337],
            [286.2867, -1.3598],
            [288.4257, -1.2005],
            [290.3488, -1.0564],
            [292.0528, -0.928],
            [293.5351, -0.8158],
            [294.7934, -0.7201],
            [295.8256, -0.6413],
            [296.6301, -0.5796],
            [297.2057, -0.5355],
            [297.5514, -0.5089],
            [297.6667, -0.5],
        ],
        &[
            [296.5, 0.5],
            [296.3864, 0.5239],
            [296.0456, 0.5954],
            [295.4782, 0.7143],
            [294.6852, 0.8799],
            [293.6677, 1.0914],
            [292.4275, 1.3478],
            [290.9663, 1.6478],
            [289.2866, 1.99],
            [287.3911, 2.3727],
            [285.2826, 2.7942],
            [282.9646, 3.2525],
            [280.4406, 3.7455],
            [277.7148, 4.271],
            [274.7914, 4.8266],
            [271.675, 5.4099],
            [268.3705, 6.0183],
            [264.8832, 6.6494],
            [261.2187, 7.3004],
            [257.3826, 7.9687],
            [256.5, 8.1206],
            [253.381, 8.6516],
            [249.2204, 9.3464],
            [244.9072, 10.0503],
            [240.4483, 10.7606],
            [235.8507, 11.4746],
            [231.1217, 12.1896],
            [226.2689, 12.9028],
            [221.2997, 13.6116],
            [216.2222, 14.3133],
            [211.0443, 15.0052],
            [205.7742, 15.6848],
            [200.4203, 16.3494],
            [194.991, 16.9965],
            [189.4949, 17.6234],
            [183.9407, 18.2278],
            [178.3372, 18.807],
            [172.6932, 19.3586],
            [167.0177, 19.8803],
            [161.3197, 20.3696],
            [155.6081, 20.8243],
            [149.8919, 21.2421],
            [144.1803, 21.621],
            [138.4823, 21.9589],
            [132.8068, 22.2537],
            [127.1628, 22.5038],
            [121.5593, 22.706],
            [116.0051, 22.8477],
            [110.509, 22.9255],
            [105.0797, 22.9388],
            [99.7258, 22.8872],
            [94.4557, 22.7708],
            [89.2778, 22.5898],
            [84.2003, 22.3447],
            [79.2311, 22.0363],
            [74.3783, 21.666],
            [69.6493, 21.235],
            [65.0517, 20.7453],
            [60.5928, 20.1987],
            [56.2796, 19.5978],
            [52.119, 18.9451],
            [48.1174, 18.2433],
            [44.2813, 17.4955],
            [40.6168, 16.7049],
            [37.1295, 15.8749],
            [33.825, 15.0089],
            [30.7086, 14.1106],
            [27.7852, 13.1835],
            [25.0594, 12.2312],
            [22.5354, 11.2574],
            [20.2174, 10.2655],
            [18.1089, 9.2589],
            [16.2134, 8.2409],
            [14.5337, 7.2146],
            [13.0725, 6.1828],
            [11.8323, 5.148],
            [10.8148, 4.1127],
            [10.0218, 3.0787],
            [9.4544, 2.0478],
            [9.1136, 1.0212],
            [9.0, 0.0],
            [9.1136, -0.9985],
            [9.4544, -1.9571],
            [10.0218, -2.8752],
            [10.8148, -3.7526],
            [11.8323, -4.5885],
            [13.0725, -5.3827],
            [14.5337, -6.1345],
            [16.2134, -6.8435],
            [18.1089, -7.5093],
            [20.2174, -8.1314],
            [22.5354, -8.7096],
            [25.0594, -9.2436],
            [27.7852, -9.7333],
            [30.7086, -10.1787],
            [33.825, -10.5798],
            [37.1295, -10.9371],
            [40.6168, -11.2508],
            [44.2813, -11.5216],
            [48.1174, -11.7504],
            [52.119, -11.938],
            [56.2796, -12.0857],
            [60.5928, -12.1948],
            [65.0517, -12.2669],
            [69.6493, -12.3037],
            [74.3783, -12.3071],
            [79.2311, -12.2792],
            [84.2003, -12.2221],
            [89.2778, -12.1381],
            [94.4557, -12.0298],
            [99.7258, -11.8996],
            [105.0797, -11.75],
            [110.509, -11.5837],
            [116.0051, -11.4033],
            [121.5593, -11.2112],
            [127.1628, -11.0077],
            [132.8068, -10.7837],
            [138.4823, -10.5399],
            [144.1803, -10.2784],
            [149.8919, -10.0012],
            [155.6081, -9.7104],
            [161.3197, -9.4078],
            [167.0177, -9.0954],
            [172.6932, -8.7749],
            [178.3372, -8.448],
            [183.9407, -8.1163],
            [189.4949, -7.7812],
            [194.991, -7.4442],
            [200.4203, -7.1065],
            [205.7742, -6.7692],
            [211.0443, -6.4334],
            [216.2222, -6.1002],
            [221.2997, -5.7704],
            [226.2689, -5.4449],
            [231.1217, -5.1244],
            [235.8507, -4.8096],
            [240.4483, -4.5013],
            [244.9072, -4.2],
            [249.2204, -3.9063],
            [253.381, -3.621],
            [256.5, -3.4056],
            [257.3826, -3.3444],
            [261.2187, -3.0773],
            [264.8832, -2.8202],
            [268.3705, -2.5735],
            [271.675, -2.3381],
            [274.7914, -2.1142],
            [277.7148, -1.9027],
            [280.4406, -1.7039],
            [282.9646, -1.5186],
            [285.2826, -1.3472],
            [287.3911, -1.1902],
            [289.2866, -1.0483],
            [290.9663, -0.9218],
            [292.4275, -0.8112],
            [293.6677, -0.7169],
            [294.6852, -0.6392],
            [295.4782, -0.5785],
            [296.0456, -0.5349],
            [296.3864, -0.5087],
            [296.5, -0.5],
        ],
        &[
            [295.3333, 0.5],
            [295.2213, 0.5235],
            [294.8855, 0.5941],
            [294.3264, 0.7112],
            [293.5448, 0.8743],
            [292.5421, 1.0827],
            [291.3198, 1.3354],
            [289.8799, 1.631],
            [288.2245, 1.9682],
            [286.3564, 2.3453],
            [284.2785, 2.7607],
            [281.9941, 3.2123],
            [279.5067, 3.6981],
            [276.8204, 4.2159],
            [273.9393, 4.7633],
            [270.8681, 5.3381],
            [267.6115, 5.9377],
            [264.1748, 6.5595],
            [260.5633, 7.201],
            [256.7828, 7.8595],
            [255.3333, 8.1085],
            [252.8393, 8.5324],
            [248.7389, 9.217],
            [244.4883, 9.9106],
            [240.094, 10.6105],
            [235.563, 11.314],
            [230.9026, 12.0185],
            [226.12, 12.7213],
            [221.2229, 13.4197],
            [216.2189, 14.1111],
            [211.1161, 14.7929],
            [205.9224, 15.4625],
            [200.6461, 16.1173],
            [195.2955, 16.7549],
            [189.879, 17.3726],
            [184.4053, 17.968],
            [178.883, 18.5387],
            [173.3209, 19.0822],
            [167.7276, 19.5961],
            [162.1121, 20.0782],
            [156.4833, 20.5262],
            [150.85, 20.9378],
            [145.2212, 21.3111],
            [139.6057, 21.6439],
            [134.0125, 21.9343],
            [128.4503, 22.1807],
            [122.928, 22.3798],
            [117.4543, 22.5192],
            [112.0379, 22.5958],
            [106.6873, 22.6087],
            [101.4109, 22.5578],
            [96.2172, 22.443],
            [91.1144, 22.2644],
            [86.1104, 22.0227],
            [81.2133, 21.7187],
            [76.4307, 21.3536],
            [71.7703, 20.9288],
            [67.2394, 20.446],
            [62.8451, 19.9073],
            [58.5944, 19.315],
            [54.494, 18.6716],
            [50.5505, 17.9799],
            [46.77, 17.2428],
            [43.1585, 16.4636],
            [39.7218, 15.6455],
            [36.4653, 14.792],
            [33.394, 13.9066],
            [30.513, 12.9929],
            [27.8266, 12.0544],
            [25.3393, 11.0946],
            [23.0548, 10.117],
            [20.9769, 9.1249],
            [19.1088, 8.1217],
            [17.4535, 7.1102],
            [16.0135, 6.0933],
            [14.7912, 5.0735],
            [13.7885, 4.0531],
            [13.007, 3.0341],
            [12.4478, 2.0181],
            [12.112, 1.0064],
            [12.0, 0.0],
            [12.112, -0.984],
            [12.4478, -1.9287],
            [13.007, -2.8336],
            [13.7885, -3.6982],
            [14.7912, -4.5221],
            [16.0135, -5.3048],
            [17.4535, -6.0457],
            [19.1088, -6.7445],
            [20.9769, -7.4007],
            [23.0548, -8.0138],
            [25.3393, -8.5837],
            [27.8266, -9.11],
            [30.513, -9.5927],
            [33.394, -10.0317],
            [36.4653, -10.4271],
            [39.7218, -10.7793],
            [43.1585, -11.0885],
            [46.77, -11.3555],
            [50.5505, -11.5811],
            [54.494, -11.7661],
            [58.5944, -11.9117],
            [62.8451, -12.0194],
            [67.2394, -12.0905],
            [71.7703, -12.1269],
            [76.4307, -12.1304],
            [81.2133, -12.103],
            [86.1104, -12.0468],
            [91.1144, -11.9643],
            [96.2172, -11.8576],
            [101.4109, -11.7294],
            [106.6873, -11.5822],
            [112.0379, -11.4184],
            [117.4543, -11.2407],
            [122.928, -11.0516],
            [128.4503, -10.8511],
            [134.0125, -10.6306],
            [139.6057, -10.3904],
            [145.2212, -10.1329],
            [150.85, -9.8598],
            [156.4833, -9.5734],
            [162.1121, -9.2753],
            [167.7276, -8.9676],
            [173.3209, -8.6519],
            [178.883, -8.3299],
            [184.4053, -8.0031],
            [189.879, -7.673],
            [195.2955, -7.341],
            [200.6461, -7.0083],
            [205.9224, -6.676],
            [211.1161, -6.3453],
            [216.2189, -6.017],
            [221.2229, -5.6921],
            [226.12, -5.3714],
            [230.9026, -5.0557],
            [235.563, -4.7456],
            [240.094, -4.4419],
            [244.4883, -4.145],
            [248.7389, -3.8558],
            [252.8393, -3.5747],
            [255.3333, -3.4026],
            [256.7828, -3.3022],
            [260.5633, -3.0391],
            [264.1748, -2.7857],
            [267.6115, -2.5428],
            [270.8681, -2.3108],
            [273.9393, -2.0903],
            [276.8204, -1.8819],
            [279.5067, -1.6861],
            [281.9941, -1.5035],
            [284.2785, -1.3346],
            [286.3564, -1.18],
            [288.2245, -1.0402],
            [289.8799, -0.9155],
            [291.3198, -0.8066],
            [292.5421, -0.7136],
            [293.5448, -0.6371],
            [294.3264, -0.5773],
            [294.8855, -0.5344],
            [295.2213, -0.5086],
            [295.3333, -0.5],
        ],
        &[
            [294.1667, 0.5],
            [294.0563, 0.5232],
            [293.7254, 0.5927],
            [293.1745, 0.708],
            [292.4045, 0.8688],
            [291.4165, 1.0741],
            [290.2122, 1.323],
            [288.7934, 1.6142],
            [287.1624, 1.9464],
            [285.3218, 2.318],
            [283.2744, 2.7271],
            [281.0236, 3.1721],
            [278.5728, 3.6506],
            [275.926, 4.1607],
            [273.0873, 4.7001],
            [270.0612, 5.2663],
            [266.8525, 5.857],
            [263.4663, 6.4696],
            [259.908, 7.1015],
            [256.1831, 7.7503],
            [254.1667, 8.096],
            [252.2975, 8.4132],
            [248.2575, 9.0876],
            [244.0693, 9.7709],
            [239.7397, 10.4604],
            [235.2753, 11.1534],
            [230.6834, 11.8474],
            [225.9712, 12.5397],
            [221.1461, 13.2277],
            [216.2157, 13.9088],
            [211.1879, 14.5805],
            [206.0706, 15.2401],
            [200.8719, 15.8852],
            [195.5999, 16.5132],
            [190.2632, 17.1217],
            [184.87, 17.7082],
            [179.4289, 18.2704],
            [173.9485, 18.8057],
            [168.4375, 19.312],
            [162.9046, 19.7868],
            [157.3586, 20.2281],
            [151.8081, 20.6335],
            [146.2621, 21.0011],
            [140.7292, 21.3289],
            [135.2182, 21.6149],
            [129.7378, 21.8575],
            [124.2967, 22.0536],
            [118.9035, 22.1908],
            [113.5667, 22.2661],
            [108.2948, 22.2787],
            [103.0961, 22.2284],
            [97.9788, 22.1151],
            [92.9509, 21.939],
            [88.0206, 21.7008],
            [83.1955, 21.4011],
            [78.4832, 21.0413],
            [73.8913, 20.6226],
            [69.427, 20.1468],
            [65.0973, 19.6159],
            [60.9092, 19.0322],
            [56.8691, 18.3981],
            [52.9836, 17.7164],
            [49.2587, 16.9901],
            [45.7003, 16.2223],
            [42.3141, 15.4162],
            [39.1055, 14.5751],
            [36.0794, 13.7027],
            [33.2407, 12.8023],
            [30.5939, 11.8775],
            [28.1431, 10.9318],
            [25.8923, 9.9685],
            [23.8449, 8.991],
            [22.0043, 8.0024],
            [20.3733, 7.0057],
            [18.9545, 6.0038],
            [17.7502, 4.9989],
            [16.7622, 3.9935],
            [15.9921, 2.9895],
            [15.4412, 1.9884],
            [15.1104, 0.9916],
            [15.0, 0.0],
            [15.1104, -0.9696],
            [15.4412, -1.9004],
            [15.9921, -2.792],
            [16.7622, -3.6439],
            [17.7502, -4.4557],
            [18.9545, -5.2269],
            [20.3733, -5.9569],
            [22.0043, -6.6455],
            [23.8449, -7.2921],
            [25.8923, -7.8963],
            [28.1431, -8.4578],
            [30.5939, -8.9765],
            [33.2407, -9.4521],
            [36.0794, -9.8847],
            [39.1055, -10.2744],
            [42.3141, -10.6215],
            [45.7003, -10.9263],
            [49.2587, -11.1894],
            [52.9836, -11.4117],
            [56.8691, -11.5941],
            [60.9092, -11.7378],
            [65.0973, -11.8439],
            [69.427, -11.9142],
            [73.8913, -11.9501],
            [78.4832, -11.9537],
            [83.1955, -11.9268],
            [88.0206, -11.8716],
            [92.9509, -11.7904],
            [97.9788, -11.6854],
            [103.0961, -11.5593],
            [108.2948, -11.4143],
            [113.5667, -11.2531],
            [118.9035, -11.0781],
            [124.2967, -10.8919],
            [129.7378, -10.6946],
            [135.2182, -10.4774],
            [140.7292, -10.2409],
            [146.2621, -9.9873],
            [151.8081, -9.7184],
            [157.3586, -9.4363],
            [162.9046, -9.1428],
            [168.4375, -8.8398],
            [173.9485, -8.5288],
            [179.4289, -8.2117],
            [184.87, -7.8899],
            [190.2632, -7.5648],
            [195.5999, -7.2378],
            [200.8719, -6.9101],
            [206.0706, -6.5829],
            [211.1879, -6.2571],
            [216.2157, -5.9338],
            [221.1461, -5.6138],
            [225.9712, -5.298],
            [230.6834, -4.987],
            [235.2753, -4.6816],
            [239.7397, -4.3825],
            [244.0693, -4.0901],
            [248.2575, -3.8052],
            [252.2975, -3.5283],
            [254.1667, -3.3995],
            [256.1831, -3.26],
            [259.908, -3.0008],
            [263.4663, -2.7513],
            [266.8525, -2.512],
            [270.0612, -2.2835],
            [273.0873, -2.0664],
            [275.926, -1.8611],
            [278.5728, -1.6682],
            [281.0236, -1.4884],
            [283.2744, -1.3221],
            [285.3218, -1.1698],
            [287.1624, -1.032],
            [288.7934, -0.9093],
            [290.2122, -0.8019],
            [291.4165, -0.7104],
            [292.4045, -0.6351],
            [293.1745, -0.5762],
            [293.7254, -0.5339],
            [294.0563, -0.5085],
            [294.1667, -0.5],
        ],
        &[
            [293.0, 0.5],
            [292.8913, 0.5228],
            [292.5653, 0.5913],
            [292.0227, 0.7049],
            [291.2641, 0.8632],
            [290.2909, 1.0655],
            [289.1045, 1.3106],
            [287.7069, 1.5974],
            [286.1003, 1.9246],
            [284.2871, 2.2906],
            [282.2703, 2.6936],
            [280.0531, 3.1318],
            [277.6389, 3.6032],
            [275.0315, 4.1056],
            [272.2352, 4.6368],
            [269.2543, 5.1945],
            [266.0935, 5.7763],
            [262.7579, 6.3796],
            [259.2526, 7.0021],
            [255.5833, 7.641],
            [253.0, 8.0832],
            [251.7558, 8.2939],
            [247.776, 8.9582],
            [243.6504, 9.6312],
            [239.3853, 10.3102],
            [234.9877, 10.9929],
            [230.4643, 11.6764],
            [225.8224, 12.3582],
            [221.0693, 13.0358],
            [216.2125, 13.7066],
            [211.2597, 14.3681],
            [206.2188, 15.0178],
            [201.0977, 15.6531],
            [195.9044, 16.2716],
            [190.6473, 16.8709],
            [185.3346, 17.4485],
            [179.9747, 18.0021],
            [174.5761, 18.5293],
            [169.1474, 19.0278],
            [163.6971, 19.4955],
            [158.2338, 19.93],
            [152.7662, 20.3292],
            [147.3029, 20.6912],
            [141.8526, 21.0139],
            [136.4239, 21.2956],
            [131.0253, 21.5343],
            [125.6654, 21.7273],
            [120.3527, 21.8624],
            [115.0956, 21.9364],
            [109.9023, 21.9487],
            [104.7812, 21.899],
            [99.7403, 21.7872],
            [94.7875, 21.6137],
            [89.9307, 21.3788],
            [85.1776, 21.0835],
            [80.5357, 20.7289],
            [76.0123, 20.3163],
            [71.6147, 19.8475],
            [67.3496, 19.3244],
            [63.224, 18.7493],
            [59.2442, 18.1246],
            [55.4167, 17.453],
            [51.7474, 16.7375],
            [48.2421, 15.981],
            [44.9065, 15.1868],
            [41.7457, 14.3583],
            [38.7648, 13.4987],
            [35.9685, 12.6117],
            [33.3611, 11.7006],
            [30.9469, 10.7689],
            [28.7297, 9.82],
            [26.7129, 8.857],
            [24.8997, 7.8832],
            [23.2931, 6.9013],
            [21.8955, 5.9142],
            [20.7091, 4.9244],
            [19.7359, 3.934],
            [18.9773, 2.9449],
            [18.4347, 1.9588],
            [18.1087, 0.9768],
            [18.0, 0.0],
            [18.1087, -0.9551],
            [18.4347, -1.872],
            [18.9773, -2.7503],
            [19.7359, -3.5895],
            [20.7091, -4.3893],
            [21.8955, -5.149],
            [23.2931, -5.8682],
            [24.8997, -6.5465],
            [26.7129, -7.1835],
            [28.7297, -7.7787],
            [30.9469, -8.3319],
            [33.3611, -8.8429],
            [35.9685, -9.3115],
            [38.7648, -9.7378],
            [41.7457, -10.1217],
            [44.9065, -10.4637],
            [48.2421, -10.764],
            [51.7474, -11.0233],
            [55.4167, -11.2424],
            [59.2442, -11.4222],
            [63.224, -11.5638],
            [67.3496, -11.6685],
            [71.6147, -11.7378],
            [76.0123, -11.7733],
            [80.5357, -11.777],
            [85.1776, -11.7506],
            [89.9307, -11.6964],
            [94.7875, -11.6165],
            [99.7403, -11.5133],
            [104.7812, -11.3891],
            [109.9023, -11.2464],
            [115.0956, -11.0878],
            [120.3527, -10.9155],
            [125.6654, -10.7323],
            [131.0253, -10.538],
            [136.4239, -10.3242],
            [141.8526, -10.0915],
            [147.3029, -9.8417],
            [152.7662, -9.5771],
            [158.2338, -9.2993],
            [163.6971, -9.0103],
            [169.1474, -8.7119],
            [174.5761, -8.4058],
            [179.9747, -8.0935],
            [185.3346, -7.7767],
            [190.6473, -7.4566],
            [195.9044, -7.1346],
            [201.0977, -6.812],
            [206.2188, -6.4897],
            [211.2597, -6.169],
            [216.2125, -5.8506],
            [221.0693, -5.5356],
            [225.8224, -5.2246],
            [230.4643, -4.9184],
            [234.9877, -4.6176],
            [239.3853, -4.3231],
            [243.6504, -4.0352],
            [247.776, -3.7547],
            [251.7558, -3.482],
            [253.0, -3.3964],
            [255.5833, -3.2178],
            [259.2526, -2.9626],
            [262.7579, -2.7169],
            [266.0935, -2.4813],
            [269.2543, -2.2563],
            [272.2352, -2.0424],
            [275.0315, -1.8403],
            [277.6389, -1.6504],
            [280.0531, -1.4733],
            [282.2703, -1.3095],
            [284.2871, -1.1595],
            [286.1003, -1.0239],
            [287.7069, -0.903],
            [289.1045, -0.7973],
            [290.2909, -0.7072],
            [291.2641, -0.633],
            [292.0227, -0.575],
            [292.5653, -0.5334],
            [292.8913, -0.5084],
            [293.0, -0.5],
        ],
        &[
            [291.8333, 0.5],
            [291.7263, 0.5225],
            [291.4053, 0.5899],
            [290.8708, 0.7018],
            [290.1237, 0.8577],
            [289.1653, 1.0568],
            [287.9969, 1.2982],
            [286.6205, 1.5807],
            [285.0381, 1.9029],
            [283.2525, 2.2632],
            [281.2662, 2.6601],
            [279.0826, 3.0916],
            [276.7049, 3.5558],
            [274.1371, 4.0505],
            [271.3832, 4.5736],
            [268.4474, 5.1227],
            [265.3345, 5.6956],
            [262.0494, 6.2897],
            [258.5973, 6.9026],
            [254.9836, 7.5318],
            [251.8333, 8.07],
            [251.214, 8.1747],
            [247.2946, 8.8288],
            [243.2314, 9.4914],
            [239.031, 10.1601],
            [234.7, 10.8323],
            [230.2451, 11.5053],
            [225.6736, 12.1767],
            [220.9925, 12.8439],
            [216.2093, 13.5044],
            [211.3316, 14.1557],
            [206.367, 14.7954],
            [201.3234, 15.4209],
            [196.2089, 16.0299],
            [191.0314, 16.62],
            [185.7992, 17.1887],
            [180.5205, 17.7338],
            [175.2038, 18.2529],
            [169.8573, 18.7437],
            [164.4895, 19.2041],
            [159.109, 19.6319],
            [153.7243, 20.0249],
            [148.3438, 20.3813],
            [142.976, 20.6989],
            [137.6296, 20.9762],
            [132.3128, 21.2112],
            [127.0341, 21.4011],
            [121.8019, 21.534],
            [116.6244, 21.6067],
            [111.5099, 21.6187],
            [106.4663, 21.5696],
            [101.5018, 21.4594],
            [96.624, 21.2883],
            [91.8409, 21.0569],
            [87.1598, 20.7659],
            [82.5882, 20.4165],
            [78.1334, 20.0101],
            [73.8023, 19.5483],
            [69.6019, 19.033],
            [65.5388, 18.4665],
            [61.6193, 17.8511],
            [57.8497, 17.1896],
            [54.236, 16.4848],
            [50.7839, 15.7397],
            [47.4988, 14.9574],
            [44.3859, 14.1414],
            [41.4502, 13.2948],
            [38.6962, 12.4211],
            [36.1284, 11.5238],
            [33.7508, 10.6061],
            [31.5671, 9.6715],
            [29.5809, 8.7231],
            [27.7952, 7.7639],
            [26.2129, 6.7969],
            [24.8364, 5.8247],
            [23.6681, 4.8499],
            [22.7096, 3.8744],
            [21.9625, 2.9003],
            [21.4281, 1.9291],
            [21.1071, 0.962],
            [21.0, 0.0],
            [21.1071, -0.9406],
            [21.4281, -1.8437],
            [21.9625, -2.7087],
            [22.7096, -3.5352],
            [23.6681, -4.3228],
            [24.8364, -5.071],
            [26.2129, -5.7794],
            [27.7952, -6.4475],
            [29.5809, -7.0749],
            [31.5671, -7.6611],
            [33.7508, -8.2061],
            [36.1284, -8.7094],
            [38.6962, -9.1709],
            [41.4502, -9.5908],
            [44.3859, -9.969],
            [47.4988, -10.3059],
            [50.7839, -10.6017],
            [54.236, -10.8573],
            [57.8497, -11.0731],
            [61.6193, -11.2503],
            [65.5388, -11.3898],
            [69.6019, -11.4931],
            [73.8023, -11.5614],
            [78.1334, -11.5966],
            [82.5882, -11.6002],
            [87.1598, -11.5744],
            [91.8409, -11.5211],
            [96.624, -11.4426],
            [101.5018, -11.3411],
            [106.4663, -11.2189],
            [111.5099, -11.0786],
            [116.6244, -10.9224],
            [121.8019, -10.753],
            [127.0341, -10.5726],
            [132.3128, -10.3815],
            [137.6296, -10.1711],
            [142.976, -9.942],
            [148.3438, -9.6962],
            [153.7243, -9.4357],
            [159.109, -9.1623],
            [164.4895, -8.8778],
            [169.8573, -8.5841],
            [175.2038, -8.2827],
            [180.5205, -7.9754],
            [185.7992, -7.6634],
            [191.0314, -7.3484],
            [196.2089, -7.0314],
            [201.3234, -6.7138],
            [206.367, -6.3966],
            [211.3316, -6.0808],
            [216.2093, -5.7675],
            [220.9925, -5.4573],
            [225.6736, -5.1511],
            [230.2451, -4.8497],
            [234.7, -4.5537],
            [239.031, -4.2637],
            [243.2314, -3.9803],
            [247.2946, -3.7041],
            [251.214, -3.4357],
            [251.8333, -3.3931],
            [254.9836, -3.1756],
            [258.5973, -2.9243],
            [262.0494, -2.6825],
            [265.3345, -2.4505],
            [268.4474, -2.229],
            [271.3832, -2.0185],
            [274.1371, -1.8195],
            [276.7049, -1.6325],
            [279.0826, -1.4582],
            [281.2662, -1.2969],
            [283.2525, -1.1493],
            [285.0381, -1.0158],
            [286.6205, -0.8968],
            [287.9969, -0.7927],
            [289.1653, -0.704],
            [290.1237, -0.6309],
            [290.8708, -0.5738],
            [291.4053, -0.5329],
            [291.7263, -0.5082],
            [291.8333, -0.5],
        ],
        &[
            [290.6667, 0.5],
            [290.5613, 0.5221],
            [290.2452, 0.5885],
            [289.7189, 0.6987],
            [288.9834, 0.8521],
            [288.0396, 1.0482],
            [286.8892, 1.2858],
            [285.534, 1.5639],
            [283.976, 1.8811],
            [282.2178, 2.2359],
            [280.2621, 2.6266],
            [278.1121, 3.0514],
            [275.771, 3.5083],
            [273.2427, 3.9954],
            [270.5311, 4.5103],
            [267.6405, 5.051],
            [264.5755, 5.6149],
            [261.341, 6.1998],
            [257.9419, 6.8032],
            [254.3838, 7.4226],
            [250.6723, 8.0555],
            [250.6667, 8.0564],
            [246.8131, 8.6994],
            [242.8125, 9.3517],
            [238.6767, 10.01],
            [234.4123, 10.6717],
            [230.026, 11.3342],
            [225.5247, 11.9952],
            [220.9157, 12.652],
            [216.2061, 13.3022],
            [211.4034, 13.9434],
            [206.5152, 14.573],
            [201.5492, 15.1888],
            [196.5134, 15.7883],
            [191.4156, 16.3691],
            [186.2638, 16.929],
            [181.0664, 17.4655],
            [175.8314, 17.9764],
            [170.5672, 18.4596],
            [165.282, 18.9127],
            [159.9843, 19.3338],
            [154.6824, 19.7206],
            [149.3846, 20.0713],
            [144.0995, 20.384],
            [138.8353, 20.6568],
            [133.6003, 20.888],
            [128.4028, 21.0748],
            [123.2511, 21.2055],
            [118.1533, 21.277],
            [113.1174, 21.2886],
            [108.1515, 21.2402],
            [103.2633, 21.1315],
            [98.4606, 20.963],
            [93.751, 20.735],
            [89.1419, 20.4483],
            [84.6407, 20.1042],
            [80.2544, 19.7039],
            [75.99, 19.249],
            [71.8542, 18.7416],
            [67.8535, 18.1836],
            [63.9944, 17.5777],
            [60.2828, 16.9262],
            [56.7247, 16.2321],
            [53.3257, 15.4984],
            [50.0911, 14.7281],
            [47.0261, 13.9245],
            [44.1356, 13.0908],
            [41.424, 12.2305],
            [38.8957, 11.3469],
            [36.5546, 10.4433],
            [34.4046, 9.523],
            [32.4489, 8.5891],
            [30.6906, 7.6447],
            [29.1327, 6.6925],
            [27.7774, 5.7352],
            [26.627, 4.7753],
            [25.6833, 3.8149],
            [24.9477, 2.8557],
            [24.4215, 1.8994],
            [24.1054, 0.9472],
            [24.0, 0.0],
            [24.1054, -0.9262],
            [24.4215, -1.8153],
            [24.9477, -2.667],
            [25.6833, -3.4809],
            [26.627, -4.2564],
            [27.7774, -4.9931],
            [29.1327, -5.6906],
            [30.6906, -6.3485],
            [32.4489, -6.9663],
            [34.4046, -7.5436],
            [36.5546, -8.0802],
            [38.8957, -8.5758],
            [41.424, -9.0304],
            [44.1356, -9.4438],
            [47.0261, -9.8163],
            [50.0911, -10.1481],
            [53.3257, -10.4395],
            [56.7247, -10.6912],
            [60.2828, -10.9038],
            [63.9944, -11.0784],
            [67.8535, -11.2159],
            [71.8542, -11.3176],
            [75.99, -11.3851],
            [80.2544, -11.4198],
            [84.6407, -11.4235],
            [89.1419, -11.3982],
            [93.751, -11.3459],
            [98.4606, -11.2687],
            [103.2633, -11.1689],
            [108.1515, -11.0487],
            [113.1174, -10.9107],
            [118.1533, -10.7571],
            [123.2511, -10.5904],
            [128.4028, -10.413],
            [133.6003, -10.2249],
            [138.8353, -10.0179],
            [144.0995, -9.7925],
            [149.3846, -9.5506],
            [154.6824, -9.2943],
            [159.9843, -9.0252],
            [165.282, -8.7453],
            [170.5672, -8.4563],
            [175.8314, -8.1597],
            [181.0664, -7.8572],
            [186.2638, -7.5502],
            [191.4156, -7.2401],
            [196.5134, -6.9282],
            [201.5492, -6.6156],
            [206.5152, -6.3035],
            [211.4034, -5.9927],
            [216.2061, -5.6843],
            [220.9157, -5.379],
            [225.5247, -5.0777],
            [230.026, -4.781],
            [234.4123, -4.4897],
            [238.6767, -4.2042],
            [242.8125, -3.9254],
            [246.8131, -3.6536],
            [250.6667, -3.3898],
            [250.6723, -3.3894],
            [254.3838, -3.1334],
            [257.9419, -2.8861],
            [261.341, -2.648],
            [264.5755, -2.4197],
            [267.6405, -2.2017],
            [270.5311, -1.9945],
            [273.2427, -1.7987],
            [275.771, -1.6147],
            [278.1121, -1.4431],
            [280.2621, -1.2844],
            [282.2178, -1.1391],
            [283.976, -1.0076],
            [285.534, -0.8905],
            [286.8892, -0.7881],
            [288.0396, -0.7008],
            [288.9834, -0.6289],
            [289.7189, -0.5727],
            [290.2452, -0.5323],
            [290.5613, -0.5081],
            [290.6667, -0.5],
        ],
        &[
            [289.5, 0.5],
            [289.3962, 0.5218],
            [289.0851, 0.5871],
            [288.5671, 0.6955],
            [287.843, 0.8466],
            [286.914, 1.0395],
            [285.7816, 1.2734],
            [284.4475, 1.5471],
            [282.9139, 1.8593],
            [281.1831, 2.2085],
            [279.258, 2.593],
            [277.1416, 3.0111],
            [274.8371, 3.4609],
            [272.3483, 3.9402],
            [269.6791, 4.4471],
            [266.8337, 4.9792],
            [263.8165, 5.5342],
            [260.6325, 6.1099],
            [257.2866, 6.7037],
            [253.7841, 7.3134],
            [250.1305, 7.9363],
            [249.5, 8.0424],
            [246.3317, 8.57],
            [242.3935, 9.212],
            [238.3224, 9.8599],
            [234.1246, 10.5111],
            [229.8068, 11.1632],
            [225.3759, 11.8137],
            [220.8389, 12.4601],
            [216.2028, 13.1],
            [211.4752, 13.731],
            [206.6634, 14.3507],
            [201.775, 14.9567],
            [196.8178, 15.5467],
            [191.7997, 16.1183],
            [186.7285, 16.6692],
            [181.6122, 17.1972],
            [176.459, 17.7],
            [171.2771, 18.1754],
            [166.0745, 18.6213],
            [160.8595, 19.0357],
            [155.6405, 19.4163],
            [150.4255, 19.7614],
            [145.2229, 20.069],
            [140.041, 20.3374],
            [134.8878, 20.5648],
            [129.7715, 20.7486],
            [124.7003, 20.8771],
            [119.6822, 20.9473],
            [114.725, 20.9586],
            [109.8366, 20.9108],
            [105.0248, 20.8037],
            [100.2972, 20.6376],
            [95.6611, 20.413],
            [91.1241, 20.1307],
            [86.6932, 19.7918],
            [82.3754, 19.3977],
            [78.1776, 18.9498],
            [74.1065, 18.4501],
            [70.1683, 17.9008],
            [66.3695, 17.3042],
            [62.7159, 16.6628],
            [59.2134, 15.9795],
            [55.8675, 15.2571],
            [52.6835, 14.4987],
            [49.6663, 13.7076],
            [46.8209, 12.8869],
            [44.1517, 12.0399],
            [41.6629, 11.1701],
            [39.3584, 10.2805],
            [37.242, 9.3745],
            [35.3169, 8.4551],
            [33.5861, 7.5254],
            [32.0525, 6.5881],
            [30.7184, 5.6457],
            [29.586, 4.7008],
            [28.657, 3.7553],
            [27.9329, 2.8111],
            [27.4149, 1.8698],
            [27.1038, 0.9324],
            [27.0, 0.0],
            [27.1038, -0.9117],
            [27.4149, -1.787],
            [27.9329, -2.6254],
            [28.657, -3.4265],
            [29.586, -4.19],
            [30.7184, -4.9152],
            [32.0525, -5.6019],
            [33.5861, -6.2495],
            [35.3169, -6.8577],
            [37.242, -7.426],
            [39.3584, -7.9543],
            [41.6629, -8.4422],
            [44.1517, -8.8898],
            [46.8209, -9.2969],
            [49.6663, -9.6636],
            [52.6835, -9.9903],
            [55.8675, -10.2772],
            [59.2134, -10.5251],
            [62.7159, -10.7345],
            [66.3695, -10.9064],
            [70.1683, -11.0419],
            [74.1065, -11.1422],
            [78.1776, -11.2087],
            [82.3754, -11.243],
            [86.6932, -11.2468],
            [91.1241, -11.222],
            [95.6611, -11.1706],
            [100.2972, -11.0948],
            [105.0248, -10.9967],
            [109.8366, -10.8786],
            [114.725, -10.7428],
            [119.6822, -10.5918],
            [124.7003, -10.4278],
            [129.7715, -10.2533],
            [134.8878, -10.0684],
            [140.041, -9.8647],
            [145.2229, -9.643],
            [150.4255, -9.4051],
            [155.6405, -9.1529],
            [160.8595, -8.8882],
            [166.0745, -8.6128],
            [171.2771, -8.3284],
            [176.459, -8.0367],
            [181.6122, -7.739],
            [186.7285, -7.437],
            [191.7997, -7.1319],
            [196.8178, -6.825],
            [201.775, -6.5175],
            [206.6634, -6.2103],
            [211.4752, -5.9046],
            [216.2028, -5.6011],
            [220.8389, -5.3007],
            [225.3759, -5.0043],
            [229.8068, -4.7124],
            [234.1246, -4.4257],
            [238.3224, -4.1448],
            [242.3935, -3.8704],
            [246.3317, -3.603],
            [249.5, -3.3863],
            [250.1305, -3.3431],
            [253.7841, -3.0912],
            [257.2866, -2.8479],
            [260.6325, -2.6136],
            [263.8165, -2.389],
            [266.8337, -2.1745],
            [269.6791, -1.9706],
            [272.3483, -1.7779],
            [274.8371, -1.5968],
            [277.1416, -1.428],
            [279.258, -1.2718],
            [281.1831, -1.1288],
            [282.9139, -0.9995],
            [284.4475, -0.8843],
            [285.7816, -0.7835],
            [286.914, -0.6976],
            [287.843, -0.6268],
            [288.5671, -0.5715],
            [289.0851, -0.5318],
            [289.3962, -0.508],
            [289.5, -0.5],
        ],
        &[
            [288.3333, 0.5],
            [288.2312, 0.5214],
            [287.925, 0.5857],
            [287.4152, 0.6924],
            [286.7026, 0.841],
            [285.7884, 1.0309],
            [284.674, 1.261],
            [283.3611, 1.5303],
            [281.8518, 1.8375],
            [280.1485, 2.1811],
            [278.2539, 2.5595],
            [276.1711, 2.9709],
            [273.9032, 3.4134],
            [271.4539, 3.8851],
            [268.827, 4.3838],
            [266.0268, 4.9074],
            [263.0576, 5.4535],
            [259.9241, 6.02],
            [256.6313, 6.6043],
            [253.1843, 7.2041],
            [249.5888, 7.817],
            [248.3333, 8.028],
            [245.8502, 8.4406],
            [241.9746, 9.0723],
            [237.968, 9.7098],
            [233.8369, 10.3505],
            [229.5877, 10.9921],
            [225.2271, 11.6321],
            [220.7621, 12.2681],
            [216.1996, 12.8978],
            [211.547, 13.5186],
            [206.8116, 14.1283],
            [202.0008, 14.7246],
            [197.1223, 15.305],
            [192.1838, 15.8674],
            [187.1931, 16.4094],
            [182.1581, 16.9289],
            [177.0867, 17.4236],
            [171.9869, 17.8913],
            [166.867, 18.33],
            [161.7348, 18.7375],
            [156.5986, 19.112],
            [151.4664, 19.4514],
            [146.3464, 19.754],
            [141.2467, 20.018],
            [136.1753, 20.2417],
            [131.1402, 20.4224],
            [126.1495, 20.5487],
            [121.211, 20.6176],
            [116.3325, 20.6286],
            [111.5217, 20.5813],
            [106.7863, 20.4758],
            [102.1337, 20.3122],
            [97.5713, 20.0911],
            [93.1063, 19.8131],
            [88.7457, 19.4795],
            [84.4964, 19.0914],
            [80.3653, 18.6506],
            [76.3587, 18.1587],
            [72.4831, 17.618],
            [68.7446, 17.0307],
            [65.149, 16.3994],
            [61.7021, 15.7268],
            [58.4093, 15.0158],
            [55.2758, 14.2694],
            [52.3066, 13.4907],
            [49.5063, 12.6829],
            [46.8795, 11.8493],
            [44.4302, 10.9932],
            [42.1623, 10.1177],
            [40.0794, 9.226],
            [38.1848, 8.3212],
            [36.4816, 7.4061],
            [34.9723, 6.4836],
            [33.6594, 5.5562],
            [32.5449, 4.6263],
            [31.6307, 3.6958],
            [30.9181, 2.7665],
            [30.4083, 1.8401],
            [30.1021, 0.9176],
            [30.0, 0.0],
            [30.1021, -0.8972],
            [30.4083, -1.7586],
            [30.9181, -2.5837],
            [31.6307, -3.3722],
            [32.5449, -4.1235],
            [33.6594, -4.8373],
            [34.9723, -5.5131],
            [36.4816, -6.1505],
            [38.1848, -6.7491],
            [40.0794, -7.3085],
            [42.1623, -7.8284],
            [44.4302, -8.3087],
            [46.8795, -8.7492],
            [49.5063, -9.1499],
            [52.3066, -9.5109],
            [55.2758, -9.8325],
            [58.4093, -10.115],
            [61.7021, -10.359],
            [65.149, -10.5652],
            [68.7446, -10.7345],
            [72.4831, -10.868],
            [76.3587, -10.9668],
            [80.3653, -11.0323],
            [84.4964, -11.0662],
            [88.7457, -11.0701],
            [93.1063, -11.0458],
            [97.5713, -10.9954],
            [102.1337, -10.9209],
            [106.7863, -10.8245],
            [111.5217, -10.7084],
            [116.3325, -10.575],
            [121.211, -10.4265],
            [126.1495, -10.2653],
            [131.1402, -10.0937],
            [136.1753, -9.9118],
            [141.2467, -9.7116],
            [146.3464, -9.4935],
            [151.4664, -9.2595],
            [156.5986, -9.0115],
            [161.7348, -8.7512],
            [166.867, -8.4803],
            [171.9869, -8.2006],
            [177.0867, -7.9136],
            [182.1581, -7.6209],
            [187.1931, -7.3238],
            [192.1838, -7.0237],
            [197.1223, -6.7218],
            [202.0008, -6.4193],
            [206.8116, -6.1172],
            [211.547, -5.8164],
            [216.1996, -5.5179],
            [220.7621, -5.2225],
            [225.2271, -4.9308],
            [229.5877, -4.6437],
            [233.8369, -4.3617],
            [237.968, -4.0854],
            [241.9746, -3.8155],
            [245.8502, -3.5524],
            [248.3333, -3.3828],
            [249.5888, -3.2968],
            [253.1843, -3.049],
            [256.6313, -2.8096],
            [259.9241, -2.5792],
            [263.0576, -2.3582],
            [266.0268, -2.1472],
            [268.827, -1.9466],
            [271.4539, -1.7571],
            [273.9032, -1.579],
            [276.1711, -1.4129],
            [278.2539, -1.2593],
            [280.1485, -1.1186],
            [281.8518, -0.9914],
            [283.3611, -0.878],
            [284.674, -0.7789],
            [285.7884, -0.6944],
            [286.7026, -0.6248],
            [287.4152, -0.5703],
            [287.925, -0.5313],
            [288.2312, -0.5078],
            [288.3333, -0.5],
        ],
        &[
            [287.1667, 0.5],
            [287.0662, 0.5211],
            [286.7649, 0.5843],
            [286.2634, 0.6893],
            [285.5623, 0.8355],
            [284.6628, 1.0223],
            [283.5663, 1.2486],
            [282.2746, 1.5136],
            [280.7896, 1.8158],
            [279.1138, 2.1537],
            [277.2498, 2.526],
            [275.2006, 2.9307],
            [272.9692, 3.366],
            [270.5595, 3.83],
            [267.975, 4.3206],
            [265.2199, 4.8356],
            [262.2986, 5.3729],
            [259.2156, 5.9301],
            [255.9759, 6.5049],
            [252.5846, 7.0949],
            [249.047, 7.6978],
            [247.1667, 8.0131],
            [245.3688, 8.3112],
            [241.5556, 8.9326],
            [237.6137, 9.5597],
            [233.5492, 10.1899],
            [229.3685, 10.8211],
            [225.0783, 11.4506],
            [220.6852, 12.0762],
            [216.1964, 12.6955],
            [211.6188, 13.3062],
            [206.9598, 13.906],
            [202.2266, 14.4924],
            [197.4268, 15.0634],
            [192.5679, 15.6165],
            [187.6577, 16.1497],
            [182.7039, 16.6606],
            [177.7143, 17.1471],
            [172.6968, 17.6072],
            [167.6594, 18.0386],
            [162.61, 18.4394],
            [157.5566, 18.8077],
            [152.5072, 19.1415],
            [147.4698, 19.439],
            [142.4524, 19.6986],
            [137.4628, 19.9185],
            [132.5089, 20.0961],
            [127.5987, 20.2202],
            [122.7399, 20.2879],
            [117.9401, 20.2986],
            [113.2069, 20.2519],
            [108.5478, 20.148],
            [103.9703, 19.9869],
            [99.4814, 19.7691],
            [95.0884, 19.4956],
            [90.7982, 19.1671],
            [86.6175, 18.7852],
            [82.553, 18.3513],
            [78.611, 17.8673],
            [74.7979, 17.3351],
            [71.1197, 16.7572],
            [67.5821, 16.136],
            [64.1907, 15.4741],
            [60.9511, 14.7745],
            [57.8681, 14.04],
            [54.9468, 13.2738],
            [52.1917, 12.479],
            [49.6072, 11.6588],
            [47.1974, 10.8163],
            [44.9661, 9.9549],
            [42.9168, 9.0775],
            [41.0528, 8.1872],
            [39.377, 7.2869],
            [37.8921, 6.3792],
            [36.6004, 5.4667],
            [35.5039, 4.5517],
            [34.6044, 3.6362],
            [33.9033, 2.7219],
            [33.4017, 1.8104],
            [33.1005, 0.9028],
            [33.0, 0.0],
            [33.1005, -0.8828],
            [33.4017, -1.7303],
            [33.9033, -2.5421],
            [34.6044, -3.3179],
            [35.5039, -4.0571],
            [36.6004, -4.7594],
            [37.8921, -5.4243],
            [39.377, -6.0515],
            [41.0528, -6.6405],
            [42.9168, -7.1909],
            [44.9661, -7.7025],
            [47.1974, -8.1751],
            [49.6072, -8.6086],
            [52.1917, -9.0029],
            [54.9468, -9.3582],
            [57.8681, -9.6747],
            [60.9511, -9.9527],
            [64.1907, -10.1929],
            [67.5821, -10.3959],
            [71.1197, -10.5626],
            [74.7979, -10.694],
            [78.611, -10.7913],
            [82.553, -10.856],
            [86.6175, -10.8894],
            [90.7982, -10.8934],
            [95.0884, -10.8696],
            [99.4814, -10.8202],
            [103.9703, -10.747],
            [108.5478, -10.6523],
            [113.2069, -10.5382],
            [117.9401, -10.4071],
            [122.7399, -10.2611],
            [127.5987, -10.1027],
            [132.5089, -9.9341],
            [137.4628, -9.7553],
            [142.4524, -9.5584],
            [147.4698, -9.344],
            [152.5072, -9.114],
            [157.5566, -8.8701],
            [162.61, -8.6141],
            [167.6594, -8.3478],
            [172.6968, -8.0728],
            [177.7143, -7.7906],
            [182.7039, -7.5027],
            [187.6577, -7.2106],
            [192.5679, -6.9155],
            [197.4268, -6.6186],
            [202.2266, -6.3211],
            [206.9598, -6.024],
            [211.6188, -5.7283],
            [216.1964, -5.4347],
            [220.6852, -5.1442],
            [225.0783, -4.8574],
            [229.3685, -4.575],
            [233.5492, -4.2977],
            [237.6137, -4.026],
            [241.5556, -3.7606],
            [245.3688, -3.5019],
            [247.1667, -3.3792],
            [249.047, -3.2504],
            [252.5846, -3.0068],
            [255.9759, -2.7714],
            [259.2156, -2.5448],
            [262.2986, -2.3275],
            [265.2199, -2.1199],
            [267.975, -1.9227],
            [270.5595, -1.7363],
            [272.9692, -1.5611],
            [275.2006, -1.3978],
            [277.2498, -1.2467],
            [279.1138, -1.1084],
            [280.7896, -0.9833],
            [282.2746, -0.8718],
            [283.5663, -0.7743],
            [284.6628, -0.6911],
            [285.5623, -0.6227],
            [286.2634, -0.5692],
            [286.7649, -0.5308],
            [287.0662, -0.5077],
            [287.1667, -0.5],
        ],
        &[
            [286.0, 0.5],
            [285.9012, 0.5207],
            [285.6049, 0.5829],
            [285.1115, 0.6861],
            [284.4219, 0.8299],
            [283.5372, 1.0136],
            [282.4587, 1.2363],
            [281.1881, 1.4968],
            [279.7275, 1.794],
            [278.0792, 2.1264],
            [276.2457, 2.4924],
            [274.23, 2.8904],
            [272.0353, 3.3186],
            [269.665, 3.7749],
            [267.1229, 4.2573],
            [264.413, 4.7638],
            [261.5396, 5.2922],
            [258.5072, 5.8401],
            [255.3206, 6.4054],
            [251.9849, 6.9857],
            [248.5053, 7.5786],
            [246.0, 7.9977],
            [244.8873, 8.1818],
            [241.1367, 8.7929],
            [237.2594, 9.4095],
            [233.2615, 10.0294],
            [229.1493, 10.65],
            [224.9294, 11.2691],
            [220.6084, 11.8843],
            [216.1932, 12.4933],
            [211.6907, 13.0939],
            [207.108, 13.6836],
            [202.4524, 14.2603],
            [197.7313, 14.8217],
            [192.9521, 15.3657],
            [188.1224, 15.8899],
            [183.2497, 16.3923],
            [178.3419, 16.8707],
            [173.4067, 17.323],
            [168.4519, 17.7472],
            [163.4853, 18.1413],
            [158.5147, 18.5034],
            [153.5481, 18.8316],
            [148.5933, 19.124],
            [143.6581, 19.3792],
            [138.7503, 19.5954],
            [133.8776, 19.7699],
            [129.0479, 19.8918],
            [124.2687, 19.9582],
            [119.5476, 19.9685],
            [114.892, 19.9225],
            [110.3093, 19.8201],
            [105.8068, 19.6615],
            [101.3916, 19.4472],
            [97.0706, 19.178],
            [92.8507, 18.8548],
            [88.7385, 18.479],
            [84.7406, 18.0521],
            [80.8633, 17.5758],
            [77.1127, 17.0523],
            [73.4947, 16.4837],
            [70.0151, 15.8726],
            [66.6794, 15.2215],
            [63.4928, 14.5332],
            [60.4604, 13.8106],
            [57.587, 13.0569],
            [54.8771, 12.275],
            [52.335, 11.4682],
            [49.9647, 10.6395],
            [47.77, 9.7921],
            [45.7543, 8.929],
            [43.9208, 8.0533],
            [42.2725, 7.1676],
            [40.8119, 6.2748],
            [39.5413, 5.3772],
            [38.4628, 4.4772],
            [37.5781, 3.5766],
            [36.8885, 2.6774],
            [36.3951, 1.7808],
            [36.0988, 0.888],
            [36.0, 0.0],
            [36.0988, -0.8683],
            [36.3951, -1.7019],
            [36.8885, -2.5004],
            [37.5781, -3.2635],
            [38.4628, -3.9907],
            [39.5413, -4.6815],
            [40.8119, -5.3356],
            [42.2725, -5.9525],
            [43.9208, -6.5319],
            [45.7543, -7.0733],
            [47.77, -7.5766],
            [49.9647, -8.0416],
            [52.335, -8.468],
            [54.8771, -8.8559],
            [57.587, -9.2055],
            [60.4604, -9.5169],
            [63.4928, -9.7905],
            [66.6794, -10.0268],
            [70.0151, -10.2266],
            [73.4947, -10.3906],
            [77.1127, -10.52],
            [80.8633, -10.6159],
            [84.7406, -10.6796],
            [88.7385, -10.7126],
            [92.8507, -10.7167],
            [97.0706, -10.6935],
            [101.3916, -10.6449],
            [105.8068, -10.5731],
            [110.3093, -10.4801],
            [114.892, -10.3681],
            [119.5476, -10.2392],
            [124.2687, -10.0958],
            [129.0479, -9.9401],
            [133.8776, -9.7744],
            [138.7503, -9.5987],
            [143.6581, -9.4052],
            [148.5933, -9.1945],
            [153.5481, -8.9684],
            [158.5147, -8.7287],
            [163.4853, -8.4771],
            [168.4519, -8.2153],
            [173.4067, -7.9449],
            [178.3419, -7.6675],
            [183.2497, -7.3845],
            [188.1224, -7.0974],
            [192.9521, -6.8072],
            [197.7313, -6.5154],
            [202.4524, -6.223],
            [207.108, -5.9309],
            [211.6907, -5.6401],
            [216.1932, -5.3515],
            [220.6084, -5.0659],
            [224.9294, -4.784],
            [229.1493, -4.5064],
            [233.2615, -4.2337],
            [237.2594, -3.9666],
            [241.1367, -3.7057],
            [244.8873, -3.4513],
            [246.0, -3.3755],
            [248.5053, -3.2041],
            [251.9849, -2.9646],
            [255.3206, -2.7331],
            [258.5072, -2.5104],
            [261.5396, -2.2967],
            [264.413, -2.0927],
            [267.1229, -1.8988],
            [269.665, -1.7155],
            [272.0353, -1.5433],
            [274.23, -1.3827],
            [276.2457, -1.2341],
            [278.0792, -1.0981],
            [279.7275, -0.9751],
            [281.1881, -0.8655],
            [282.4587, -0.7697],
            [283.5372, -0.6879],
            [284.4219, -0.6206],
            [285.1115, -0.568],
            [285.6049, -0.5303],
            [285.9012, -0.5076],
            [286.0, -0.5],
        ],
    ];
    let sections: Vec<LoftRunSection> = points
        .iter()
        .enumerate()
        .map(|(i, pts)| {
            let xy: Vec<_> = pts
                .iter()
                .map(|p| solidcore::math::Vec2::new(p[0], p[1]))
                .collect();
            let spans = solidcore::curve::fit_projection::fit_beziers(&xy, false).unwrap();
            let y = i as f64 * 10.0;
            let mut pieces: Vec<_> = spans
                .iter()
                .map(|span| LoftCurve {
                    degree: 3,
                    knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    points: span.iter().map(|p| [p.x, y, p.y, 1.0]).collect(),
                })
                .collect();
            let mut joins = vec![true; pieces.len()];
            joins[0] = false;
            pieces.push(LoftCurve {
                degree: 1,
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: [pts.last().unwrap(), pts.first().unwrap()]
                    .iter()
                    .map(|p| [p[0], y, p[1], 1.0])
                    .collect(),
            });
            joins.push(false);
            LoftRunSection { pieces, joins }
        })
        .collect();
    let runs = loft_runs(&sections, true, true).unwrap();
    let curves: Vec<Vec<Curve>> = runs
        .iter()
        .map(|s| {
            s.iter()
                .map(|r| Curve::Nurbs {
                    degree: r.curve.degree,
                    knots: r.curve.knots.clone(),
                    points: r
                        .curve
                        .points
                        .iter()
                        .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3], h[3]])
                        .collect(),
                })
                .collect()
        })
        .collect();
    let body = loft(&curves, 3, true).unwrap();
    let (_kernel, brep) = common::kernel_copy(&body);
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&brep).unwrap());
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert_eq!(
        faces(&body),
        4,
        "one smooth spline wall, the trailing edge and two caps"
    );
    // Released 0.53.0's independently recorded volume from the public repro.
    assert!(rel(body.volume(1e-8).unwrap(), 760024.7407) < 1e-6);
}
