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
    join_profile_arcs, loft, loft_row_params, loft_sheet, loft_to_point, loft_to_point_tangent,
    loft_to_point_through, planar_faces, project_curves, project_curves_past_face,
    project_curves_with_turns, revolve, screw_sweep, sweep_along_open_path, sweep_placed,
    sweep_stations, Affine, CornerRefusal, Curve, DraftCorner, Ends, Join, PathCheck, SweepFrame,
    SweepRoute, Verdict,
};
use solidcore_ops::sweep::{
    loft_end_frames, loft_leaving, loft_sheet_with_ends, loft_with_ends, screw_sweep_faces_with,
    screw_sweep_with, LoftEnd, LoftEndAt, LoftLeave, ScrewSweepOptions, ScrewWalls,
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
        // (10 tan θ = 1): it closes there into its ridge with no far cap, the hip
        // roof at t = 0.1, 4 (60 - 2) / 1.2 = 580 / 3.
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
            Expect::Volume(580.0 / 3.0),
        ),
        // A 30 x 30 square with its corner (30, 30) cut back 1 along both sides, leaning in
        // 45°: the bevel's wall closes at d = 1 / (2 - √2) = 1 + √2 / 2 (the inset sides
        // x = y = 30 - d meet on its inset x + y = 59 - d√2) while the square is still open.
        // To exactly that height the far cap would pinch: refused there (#29957).
        "extrude_draft_pinch_on_far_end" => c(
            Op::Extrude(
                polygon(&[
                    [0.0, 0.0, 0.0],
                    [30.0, 0.0, 0.0],
                    [30.0, 29.0, 0.0],
                    [29.0, 30.0, 0.0],
                    [0.0, 30.0, 0.0],
                ]),
                Z,
                1.0 + 0.5 * std::f64::consts::SQRT_2,
                0.25 * PI,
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
                let points = match &*u.pcurve {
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
                        .as_deref()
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

/// A coil whose section is one closed cubic spline with its first span straight along the
/// wall of a rod of radius 11 (#37418), coiled about the rod's axis at pitch 4 and bulging
/// 1.5 into the rod (`s = -1`) or out of it (`s = 1`), at radius 11 + s x and height z: the
/// straight span (0, 0) to (0, 1), then the cubics (0, 1) (0, 1.6) (1.5, 1.6) (1.5, 0.5) and
/// (1.5, 0.5) (1.5, -0.6) (0, -0.6) (0, 0) in (x, z).
///
/// By hand: round the section, its area is `A = -∮ x dz` and its moment about the wall
/// `M = -∮ x²/2 dz`; the straight span has x = 0. On the first cubic x = 1.5 (3t² - 2t³) and
/// dz/dt = 1.8 - 3.6t - 1.5t², so ∫ x dz = 1.5 (-0.76) and ∫ x²/2 dz = 1.125 (-1481/2100).
/// The second is its mirror in z = 0.5. So A = 2.28 and M = 2.25 · 1481/2100. A coil of
/// angle θ that meets no turn of itself holds `θ ∫ r dA = θ (11 A + s M)` (Pappus). The coil
/// outside the rod only touches it along the wall, and the coil inside lies within it.
#[test]
fn a_coil_of_a_spline_section_lying_along_a_rod_is_joined_and_cut() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let section = |s: f64| {
        let x = [0.0, 0.0, 0.0, 0.0, 0.0, 1.5, 1.5, 1.5, 0.0, 0.0];
        let z = [
            0.0,
            1.0 / 3.0,
            2.0 / 3.0,
            1.0,
            1.6,
            1.6,
            0.5,
            -0.6,
            -0.6,
            0.0,
        ];
        [Curve::Nurbs {
            degree: 3,
            points: x
                .iter()
                .zip(z)
                .map(|(x, z)| [11.0 + s * x, 0.0, z, 1.0])
                .collect(),
            knots: vec![
                0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0,
            ],
        }]
    };
    let (area, moment) = (2.28, 2.25 * 1481.0 / 2100.0);
    let rod = PI * 121.0 * 8.0;
    for turns in [0.2, 0.9] {
        for (s, op) in [
            (-1.0, BooleanOp::Subtract),
            (-1.0, BooleanOp::Intersect),
            (1.0, BooleanOp::Union),
        ] {
            let coil = screw_sweep(&section(s), [0.0; 3], Z, 4.0, turns, None, 1e-5).unwrap();
            let held = TAU * turns * (11.0 * area + s * moment);
            let want = match op {
                BooleanOp::Subtract => rod - held,
                BooleanOp::Intersect => held,
                BooleanOp::Union => rod + held,
            };
            let body = solidcore_ops::make_cylinder([0.0, 0.0, -1.5], 11.0, 8.0).unwrap();
            let got = boolean(body, coil, op).unwrap().unwrap();
            let got = got.volume(1e-9).unwrap();
            assert!(
                rel(got, want) < 1e-6,
                "{turns} {s} {op:?}: {got}, want {want}"
            );
        }
    }
}

/// `a` and `b` combined by `op` as the application combines them: a contact read one way is read
/// the other way where the check refuses the result.
fn settled(
    a: &Body,
    b: &Body,
    op: solidcore_ops::boolean::BooleanOp,
) -> solidcore_ops::Result<Option<Body>> {
    solidcore_ops::session::settling_contacts(
        || solidcore_ops::boolean::boolean(a.copy()?, b.copy()?, op),
        |made| match made {
            Ok(Some(body)) => body.check(CheckLevel::All).is_ok_and(|r| r.is_valid()),
            Ok(None) => true,
            Err(_) => false,
        },
    )
}

/// A round wire coiled about a rod's axis so that it touches the rod's surface (#36481): wire
/// radius 1 about radius 10 in a rod of radius 11 (inside, along one helix), and about radius 12
/// (outside). A section square to the axis sweeps its area times its rise, so the wire's volume
/// is π times its rise there; the join is the rod alone or the two together, the common part the wire
/// or nothing.
#[test]
fn a_coil_that_touches_a_rod_joins_and_meets_it_by_closed_form() {
    use solidcore_ops::boolean::BooleanOp;
    let (pitch, height) = (4.0, 6.0);
    let options = ScrewSweepOptions {
        law: None,
        tolerance: 1e-5,
        walls: ScrewWalls::Joined,
    };
    let rod_volume = PI * 121.0 * height;
    // the wire's circle square to the axis, and in a plane through it (Pappus: its area times the
    // way its middle goes about the axis)
    for (turns, across) in [(0.2, true), (0.9, true), (0.2, false), (0.9, false)] {
        let wire_volume = |middle: f64| {
            if across {
                PI * pitch * turns
            } else {
                PI * TAU * middle * turns
            }
        };
        for (middle, op, want, faces) in [
            (10.0, BooleanOp::Union, rod_volume, 3),
            (10.0, BooleanOp::Subtract, rod_volume - wire_volume(10.0), 6),
            (10.0, BooleanOp::Intersect, wire_volume(10.0), 3),
            (12.0, BooleanOp::Union, rod_volume + wire_volume(12.0), 6),
            (12.0, BooleanOp::Subtract, rod_volume, 3),
            (12.0, BooleanOp::Intersect, 0.0, 0),
        ] {
            let normal = if across { Z } else { [1.0, 0.0, 0.0] };
            let wire = [circle([0.0, middle, 0.0], normal, [0.0, 1.0, 0.0], 1.0)];
            let coil = screw_sweep_with(&wire, [0.0; 3], Z, pitch, turns, &options).unwrap();
            let rod = solidcore_ops::make_cylinder([0.0, 0.0, -1.0], 11.0, height).unwrap();
            let case =
                format!("{turns} turns about radius {middle}, across the axis {across}, {op:?}");
            let made = settled(&rod, &coil, op).unwrap_or_else(|e| panic!("{case}: {e}"));
            let Some(made) = made else {
                assert_eq!(want, 0.0, "{case}: nothing left");
                continue;
            };
            let report = made.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {}", report.text);
            let got = made.volume(1e-9).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * rod_volume,
                "{case}: {got}, want {want}"
            );
            // no slivers along the contact: the rod's three faces, the wire's three, and at the
            // most one more where the helix splits a wall
            let found = made.to_record().unwrap().0.faces.len();
            assert!(
                (faces..=faces + 1).contains(&found),
                "{case}: {found} faces, want {faces}"
            );
        }
    }
}

/// #36481: whole turns of a round wire cut out of a rod they touch from inside. The check refuses
/// what the exact helix of the contact gives here ("Bad Infinite Region"), and the cut is built
/// from the contact as the general intersection traces it. By hand: the wire's section square to
/// the axis rises `pitch * turns`, so the cut takes `pi r^2 pitch turns` from the rod.
#[test]
fn whole_turns_of_a_coil_that_touches_a_rod_from_inside_are_cut_out_of_it() {
    use solidcore_ops::boolean::BooleanOp;
    let options = ScrewSweepOptions {
        law: None,
        tolerance: 1e-5,
        walls: ScrewWalls::Joined,
    };
    for (radius, height, middle, wire, pitch, turns) in [
        (
            7.255,
            5.033135220057119,
            5.58191073621677,
            1.6730892637832295,
            3.8049764179919383,
            1.0,
        ),
        (
            6.248,
            11.020968660121204,
            5.295787490238009,
            0.9522125097619913,
            3.5582718202986103,
            2.0,
        ),
    ] {
        let section = [circle([0.0, middle, 1.0], Z, [1.0, 0.0, 0.0], wire)];
        let coil = screw_sweep_with(&section, [0.0; 3], Z, pitch, turns, &options).unwrap();
        let rod = solidcore_ops::make_cylinder([0.0; 3], radius, height).unwrap();
        let made = settled(&rod, &coil, BooleanOp::Subtract).unwrap().unwrap();
        let report = made.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{turns} turns: {}", report.text);
        let want = PI * (radius * radius * height - wire * wire * pitch * turns);
        let got = made.volume(1e-9).unwrap();
        assert!(
            (got - want).abs() < 1e-7 * want,
            "{turns} turns: {got}, want {want}"
        );
    }
}

/// `body` as its record gives it back.
fn kept(body: &Body) -> Body {
    Body::from_record(&body.to_record().unwrap().0, true)
        .unwrap()
        .0
}

/// What an operation as the application runs it is told of each answer it asks about, in order,
/// and what it settles on: the record's faces and edges, the volume and the check. The check is of
/// the body its record gives back (as an application keeps a body), or says why there is none.
fn decisions(a: &Body, b: &Body, op: solidcore_ops::boolean::BooleanOp) -> Vec<String> {
    let said = std::cell::RefCell::new(Vec::new());
    let made = solidcore_ops::session::settling_contacts(
        || solidcore_ops::boolean::boolean(a.copy()?, b.copy()?, op),
        |made| {
            let (stands, words) = match made {
                Ok(Some(body)) => {
                    let report = kept(body).check(CheckLevel::All).unwrap();
                    (report.is_valid(), format!("checked: {}", report.text))
                }
                Ok(None) => (true, "nothing left".to_owned()),
                Err(e) => (false, format!("refused: {e}")),
            };
            said.borrow_mut().push(words);
            stands
        },
    );
    let mut said = said.into_inner();
    said.push(match made {
        Ok(Some(body)) => {
            let record = body.to_record().unwrap().0;
            let check = kept(&body).check(CheckLevel::All).unwrap().text;
            let (faces, edges) = (record.faces.len(), record.edges.len());
            let volume = body.volume(1e-9).unwrap();
            format!("made: {faces} faces, {edges} edges, volume {volume:?}, check {check:?}")
        }
        Ok(None) => "made: nothing".to_owned(),
        Err(e) => format!("made: refused, {e}"),
    });
    said
}

/// Coils and triangular threads that touch a rod, miss it by a hair or bite into it by one, from
/// inside and outside: every answer on the way (what the check says of it, or why it is refused)
/// and the body settled on are the same on one thread (a token that counts its polls keeps all
/// work on the calling one) as with the checks and the boolean's preparation shared out.
#[test]
fn a_coil_or_thread_that_nearly_touches_a_rod_is_decided_alike_on_one_thread_and_many() {
    use solidcore_ops::boolean::BooleanOp;
    use solidcore_ops::cancel::{within, CancelToken};
    let options = ScrewSweepOptions {
        law: None,
        tolerance: 1e-5,
        walls: ScrewWalls::Joined,
    };
    let mut cases = 0;
    for (i, &(radius, pitch, turns)) in [(7.0, 3.0, 1.0), (11.0, 4.0, 0.3), (9.5, 2.5, 1.6)]
        .iter()
        .enumerate()
    {
        let rod =
            solidcore_ops::make_cylinder([0.0, 0.0, -1.5], radius, pitch * turns + 3.0).unwrap();
        for (j, gap) in [0.0, 1e-6, -1e-4].into_iter().enumerate() {
            // (inside and outside in turns, so that each gap and each rod has both)
            let inside = (i + j) % 2 == 0;
            let side = if inside { -1.0 } else { 1.0 };
            // (the point the tool reaches nearest to the rod's wall, `gap` short of it)
            let reach = radius + side * gap;
            let tool = if i % 2 == 0 {
                vec![circle(
                    [0.0, reach + side * 0.8, 0.0],
                    Z,
                    [1.0, 0.0, 0.0],
                    0.8,
                )]
            } else {
                polygon(&[
                    [0.0, reach, 0.0],
                    [0.0, reach + side * 0.9, 0.7],
                    [0.0, reach + side * 0.9, -0.7],
                ])
            };
            let coil = screw_sweep_with(&tool, [0.0; 3], Z, pitch, turns, &options).unwrap();
            let op = if inside {
                BooleanOp::Subtract
            } else {
                BooleanOp::Union
            };
            let many = decisions(&rod, &coil, op);
            let one = within(&CancelToken::after_polls(u64::MAX), || {
                decisions(&rod, &coil, op)
            });
            assert_eq!(
                many, one,
                "radius {radius}, pitch {pitch}, {turns} turns, gap {gap:e}, inside {inside}"
            );
            cases += 1;
        }
    }
    assert_eq!(cases, 9);
}

/// #36481: a coil whose section is a closed spline with a straight side of length 1 lying along
/// the rod's wall. The two share a strip, not a line, so the exact helix of a touching contact is
/// not for them: the answer, a refusal included, is the one the general intersection gives, which
/// plain `boolean` asks for. That those are right is what
/// [`a_coil_of_a_spline_section_lying_along_a_rod_is_joined_and_cut`] checks. By hand: the section's area is `A` and its first moment about its straight side
/// `S` (Green's theorem over the three cubics), and Pappus gives the coil
/// `2 pi turns (11 A -+ S)`.
#[test]
fn a_coil_with_a_straight_side_along_the_rod_is_no_single_touch() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let options = ScrewSweepOptions {
        law: None,
        tolerance: 1e-5,
        walls: ScrewWalls::Joined,
    };
    let (radius, height, pitch) = (11.0, 8.0, 4.0);
    let (area, moment) = (57.0 / 25.0, 4443.0 / 2800.0);
    for turns in [0.2, 0.9] {
        for inside in [true, false] {
            let side = if inside { -1.0 } else { 1.0 };
            let points = [
                [0.0, 0.0],
                [0.0, 1.0 / 3.0],
                [0.0, 2.0 / 3.0],
                [0.0, 1.0],
                [0.0, 1.6],
                [1.5, 1.6],
                [1.5, 0.5],
                [1.5, -0.6],
                [0.0, -0.6],
                [0.0, 0.0],
            ]
            .iter()
            .map(|[off, z]| [0.0, radius + side * off, *z, 1.0])
            .collect();
            let section = [Curve::Nurbs {
                degree: 3,
                points,
                knots: vec![
                    0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0,
                ],
            }];
            let coil = screw_sweep_with(&section, [0.0; 3], Z, pitch, turns, &options).unwrap();
            let want = TAU * turns * (radius * area + side * moment);
            let got = coil.volume(1e-9).unwrap();
            assert!(
                (got - want).abs() < 1e-6 * want,
                "{turns} turns, inside {inside}: the coil holds {got}, want {want}"
            );
            let rod = solidcore_ops::make_cylinder([0.0, 0.0, -1.5], radius, height).unwrap();
            for op in [BooleanOp::Union, BooleanOp::Subtract, BooleanOp::Intersect] {
                let case = format!("{turns} turns, inside {inside}, {op:?}");
                let volume = |made: solidcore_ops::Result<Option<Body>>| {
                    made.map(|b| b.map_or(0.0, |b| b.volume(1e-9).unwrap()))
                };
                let general = volume(boolean(rod.copy().unwrap(), coil.copy().unwrap(), op));
                let got = volume(settled(&rod, &coil, op));
                assert_eq!(
                    got.as_ref().ok(),
                    general.as_ref().ok(),
                    "{case}: {got:?}, {general:?}"
                );
            }
        }
    }
}

/// A fine thread's tooth cut from an annulus whose bore its flanks start on. The tooth is
/// brep-bench's fine thread with sharp crests (a bar 0.9 wide screwed past a rod at pitch 1)
/// seen in one half-plane: past radius 4.5 it is |ζ| ≤ 0.05 - acos(4.5 / ρ) / 2π about its
/// middle, out to the crest at 4.5 / cos 18°, each flank the curve (4.5 / cos φ, ±(0.05 - φ /
/// 2π)) for φ in [0, 18°], fitted through 41 points (to 4e-14). It is carried on inward to
/// radius 4.4 by two lines, so its flanks start on the bore of the annulus (radii 4.5 and 5.2):
/// square to the radius there, they leave the bore by 4.5 φ² / 2, within 1e-5 of it for the
/// first 0.003 of a turn of φ.
///
/// Over each turn the cut takes the tooth's part beyond the bore turned once about the axis
/// (Pappus): 2π ∫ ρ w(ρ) dρ over [4.5, ρc] with w = 0.1 - acos(4.5 / ρ) / π, and
/// ∫ ρ acos(a / ρ) dρ = ρ² acos(a / ρ) / 2 - a √(ρ² - a²) / 2.
///
/// Every layout of the walls is cut right, at every length: half-turn faces at 1 and 3 turns,
/// joined walls at a quarter, a half, three quarters of a turn, 1, 3, 6 and 22 turns, and at a
/// half, three quarters, 1 and 3 turns with the annulus turned a radian about the axis (its
/// seams elsewhere; on main a radian left the bodies with sliver faces the check refuses). A
/// quarter turn spun a radian is still refused by name, as on main (below). The flank's
/// walls meet the bore along the vertex's own helix (the screw section of a profile end on the
/// cylinder, `surface::procedural_sweep::cylinder_section`); the general intersection traced
/// helices about 5e-5 off it, and the merge then read the long joined flank as coincident with
/// the bore (one turn returned the annulus untouched, three to 22 turns bodies 4.4e-3 to 8.7e-3
/// off, all passing the check). The same tooth with straight flanks, which leave the bore at a
/// clear angle, is cut right joined too.
#[test]
fn a_joined_screw_wall_starting_on_the_other_body_is_cut_by_its_closed_form() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let spline = |c: solidcore_record::brep::Curve| match c {
        solidcore_record::brep::Curve::Spline { knots, points } => Curve::Nurbs {
            degree: knots.len() - points.len() - 1,
            points: points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
            knots,
        },
        other => panic!("not a spline: {other:?}"),
    };
    let crest = 0.05 * TAU;
    let flank = |up: bool| -> Curve {
        let mut points: Vec<[f64; 3]> = (0..=40)
            .map(|i| {
                let phi = crest * f64::from(i) / 40.0;
                let z = if up {
                    -0.45 - phi / TAU
                } else {
                    -0.55 + phi / TAU
                };
                [4.5 / phi.cos(), 0.0, z]
            })
            .collect();
        if !up {
            points.reverse();
        }
        spline(solidcore_ops::curve_fit::ep_curve(&points, 3).unwrap().0)
    };
    let fine = vec![
        line([4.4, 0.0, -0.55], [4.4, 0.0, -0.45]),
        line([4.4, 0.0, -0.45], [4.5, 0.0, -0.45]),
        flank(true),
        flank(false),
        line([4.5, 0.0, -0.55], [4.4, 0.0, -0.55]),
    ];
    let (a, rc) = (4.5_f64, 4.5 / crest.cos());
    let moment = rc * rc * (a / rc).acos() / 2.0 - a * (rc * rc - a * a).sqrt() / 2.0;
    let fine_turn = TAU * (0.1 * (rc * rc - a * a) / 2.0 - moment / PI);
    let straight = polygon(&[
        [4.4, 0.0, -0.55],
        [4.5, 0.0, -0.55],
        [4.7, 0.0, -0.5],
        [4.5, 0.0, -0.45],
        [4.4, 0.0, -0.45],
    ]);
    // the triangle (4.5, -0.55), (4.7, -0.5), (4.5, -0.45): area 0.01, centroid radius 13.7 / 3
    let straight_turn = TAU * 0.01 * 13.7 / 3.0;
    let cut = |tooth: &[Curve], turns: f64, walls, spin: f64| {
        let options = ScrewSweepOptions {
            law: None,
            tolerance: 1e-6,
            walls,
        };
        let teeth = screw_sweep_with(tooth, [0.0; 3], Z, 1.0, turns, &options).unwrap();
        let outer = solidcore_ops::make_cylinder([0.0, 0.0, -2.0], 5.2, turns + 4.0).unwrap();
        let inner = solidcore_ops::make_cylinder([0.0, 0.0, -3.0], 4.5, turns + 6.0).unwrap();
        let annulus = boolean(outer, inner, BooleanOp::Subtract).unwrap().unwrap();
        if spin != 0.0 {
            annulus
                .transform(&solidcore_ops::affine::rotation([0.0; 3], Z, spin).unwrap())
                .unwrap();
        }
        let before = annulus.volume(1e-10).unwrap();
        boolean(annulus, teeth, BooleanOp::Subtract).map(|r| {
            let r = r.unwrap();
            let report = r.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{}", report.text);
            before - r.volume(1e-10).unwrap()
        })
    };
    for (name, tooth, per_turn, turns, walls, spin) in [
        ("fine", &fine, fine_turn, 1.0, ScrewWalls::Pieces, 0.0),
        ("fine", &fine, fine_turn, 3.0, ScrewWalls::Pieces, 0.0),
        ("fine", &fine, fine_turn, 0.5, ScrewWalls::Joined, 0.0),
        ("fine", &fine, fine_turn, 0.75, ScrewWalls::Joined, 0.0),
        ("fine", &fine, fine_turn, 1.0, ScrewWalls::Joined, 0.0),
        ("fine", &fine, fine_turn, 3.0, ScrewWalls::Joined, 0.0),
        ("fine", &fine, fine_turn, 6.0, ScrewWalls::Joined, 0.0),
        ("fine", &fine, fine_turn, 22.0, ScrewWalls::Joined, 0.0),
        ("fine", &fine, fine_turn, 3.0, ScrewWalls::Joined, 1.0),
        ("fine", &fine, fine_turn, 1.0, ScrewWalls::Joined, 1.0),
        ("fine", &fine, fine_turn, 0.75, ScrewWalls::Joined, 1.0),
        ("fine", &fine, fine_turn, 0.5, ScrewWalls::Joined, 1.0),
        ("fine", &fine, fine_turn, 0.25, ScrewWalls::Joined, 0.0),
        (
            "straight",
            &straight,
            straight_turn,
            1.0,
            ScrewWalls::Joined,
            0.0,
        ),
        (
            "straight",
            &straight,
            straight_turn,
            3.0,
            ScrewWalls::Joined,
            0.0,
        ),
    ] {
        let removed = cut(tooth, turns, walls, spin)
            .unwrap_or_else(|e| panic!("{name} {turns} turns {walls:?} spun {spin}: {e:?}"));
        let want = per_turn * turns;
        assert!(
            rel(removed, want) < 1e-6,
            "{name} {turns} turns {walls:?} spun {spin}: removed {removed}, want {want}"
        );
    }
    // A quarter turn spun a radian: a wall that short is a half-turn piece's size, so it keeps
    // the general intersection (saved designs' face names), and that is refused by name, as on
    // main; the closed form for it is a follow-up
    assert!(
        matches!(
            cut(&fine, 0.25, ScrewWalls::Joined, 1.0),
            Err(Error::ResultBoundsNoMaterial)
        ),
        "a quarter turn spun a radian: refused by name, not built"
    );
}

/// A box and a short bar screwed about a rod's axis, everything they pass through
/// (`swept_volume` under a screw), cut from the rod: brep-bench's swept/box-screwed-inside-a-rod
/// and swept/short-bar-screwed-through-rod, whose values cad-kernel and OCCT agree on. The swept
/// volume unites the tool with the screw prism of each face it carries out, and neighbouring
/// prisms share their screw walls exactly (one definition, one net), walls of many turns read
/// as coincident with surfaces of extrusion. That coincidence is correct, and these cuts are
/// built, not refused as the hugging wall above is.
#[test]
fn screw_prisms_sharing_their_walls_are_cut_not_refused() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::swept_volume::{swept_volume, Motion};
    let screwed = |body: &Body, from: f64, to: f64, per_turn: f64| {
        let turn = |d: f64| d * PI / 180.0;
        body.transform(&solidcore_ops::affine::rotation([0.0; 3], Z, turn(from)).unwrap())
            .unwrap();
        body.transform(
            &solidcore_ops::affine::translation([0.0, 0.0, per_turn * from / 360.0]).unwrap(),
        )
        .unwrap();
        swept_volume(
            body,
            &Motion::Screw {
                point: [0.0; 3],
                axis: Z,
                angle: turn(to - from),
                rise: per_turn * (to - from) / 360.0,
            },
        )
        .unwrap()
    };
    for (name, tool, from, to, per_turn, volume, area) in [
        (
            "box screwed inside a rod",
            make_box([2.5, -0.5, 2.0], [1.0, 1.0, 1.0]).unwrap(),
            0.0,
            720.0,
            4.0,
            1_522.316_218_895,
            961.137_488_154_5,
        ),
        (
            "short bar screwed through a rod",
            make_box([4.0, -1.5, -1.0], [8.0, 3.0, 2.0]).unwrap(),
            -90.0,
            1350.0,
            6.0,
            1_326.863_560_359_268_4,
            882.290_972_524_117,
        ),
    ] {
        let rod = solidcore_ops::make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
        let swept = screwed(&tool, from, to, per_turn);
        let r = boolean(rod, swept, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
            .unwrap();
        let (v, a) = (r.volume(1e-10).unwrap(), r.area(1e-10).unwrap());
        assert!(
            rel(v, volume) < 1e-6 && rel(a, area) < 1e-6,
            "{name}: volume {v} (bench {volume}), area {a} (bench {area})"
        );
    }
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

/// Regression for #34613: a 3 x H rectangular section (r in [6, 9], z in [0, H]) coiled
/// 3 turns about Z must build as a single valid manifold solid with the exact volume whether
/// the pitch sits just under or just over the section's height (including within 2e-5 of H
/// and right on the 1e-5 arrangement/stitch boundary).
#[test]
fn screw_sweep_pitch_within_tolerance_of_section_height_builds() {
    let section = polygon(&[
        [6.0, 0.0, 0.0],
        [9.0, 0.0, 0.0],
        [9.0, 0.0, 1.0],
        [6.0, 0.0, 1.0],
    ]);
    for &walls in &[ScrewWalls::Pieces, ScrewWalls::Joined] {
        for &pitch in &[
            0.9_f64, 0.999, 0.9999, 0.99998, 0.999985, 0.9999899, 0.99999, 0.999995, 1.0, 1.000005,
            1.00001, 1.000015, 1.00002, 1.1,
        ] {
            let tol = (pitch * 1e-4).clamp(1e-6, 1e-2);
            let options = ScrewSweepOptions {
                law: None,
                tolerance: tol,
                walls,
            };
            let (body, curves) =
                screw_sweep_faces_with(&section, [0.0; 3], Z, pitch, 3.0, &options).unwrap_or_else(
                    |e| panic!("{walls:?} pitch {pitch}: screw_sweep_faces_with failed: {e:?}"),
                );
            assert!(
                body.is_manifold_solid().unwrap(),
                "{walls:?} pitch {pitch}: coil is not a manifold solid"
            );
            assert_eq!(
                body.solid_count().unwrap(),
                1,
                "{walls:?} pitch {pitch}: expected 1 solid"
            );
            assert_eq!(
                curves.len(),
                body.counts().unwrap()[0],
                "{walls:?} pitch {pitch}: face-to-curve map length mismatch"
            );
            // Turns within B-rep tolerance (1e-5) fuse into one solid of axial height H + 2*pitch;
            // turns past 1e-5 stay separate with total swept height 3*H.
            let want = if pitch - 1.0 <= 1e-5 {
                45.0 * (1.0 + 2.0 * pitch) * PI
            } else {
                135.0 * PI
            };
            let got = body.volume(1e-9).unwrap();
            assert!(
                (got - want).abs() <= 1e-7 * want,
                "{walls:?} pitch {pitch}: volume {got} vs expected {want}"
            );
        }
    }

    // Section height 0.5 exercises multi-turn shift rounding right on the 1e-5 boundary (0.49999).
    let half = polygon(&[
        [6.0, 0.0, 0.0],
        [9.0, 0.0, 0.0],
        [9.0, 0.0, 0.5],
        [6.0, 0.0, 0.5],
    ]);
    for &pitch in &[0.49998_f64, 0.49999, 0.5, 0.50001, 0.50002] {
        let tol = (pitch * 1e-4).clamp(1e-6, 1e-2);
        let options = ScrewSweepOptions {
            law: None,
            tolerance: tol,
            walls: ScrewWalls::Pieces,
        };
        let (body, curves) = screw_sweep_faces_with(&half, [0.0; 3], Z, pitch, 3.0, &options)
            .unwrap_or_else(|e| panic!("H=0.5 pitch {pitch}: failed: {e:?}"));
        assert!(
            body.is_manifold_solid().unwrap(),
            "H=0.5 pitch {pitch}: coil is not a manifold solid"
        );
        assert_eq!(body.solid_count().unwrap(), 1);
        assert_eq!(curves.len(), body.counts().unwrap()[0]);
        let want = if pitch - 0.5 <= 1e-5 {
            45.0 * (0.5 + 2.0 * pitch) * PI
        } else {
            67.5 * PI
        };
        let got = body.volume(1e-9).unwrap();
        assert!(
            (got - want).abs() <= 1e-7 * want,
            "H=0.5 pitch {pitch}: volume {got} vs expected {want}"
        );
    }
}

/// Regression for #38452: a 1 x h section (r in [20, 21]) whose pitch p is well under h, coiled
/// fewer turns than h / p, so the walls of the first and last turn are cut at different heights
/// where they meet. Over N >= 1 turns, the half-plane at one angle holds n = floor(N) or
/// floor(N) + 1 copies of the section, each p above the last: together one rectangle
/// h + (n - 1) p tall. n averages N around a turn, so the union is h + (N - 1) p tall on average,
/// and its volume is that height times 2 pi times the integral of r dr from 20 to 21 (20.5),
/// which is 41 pi (h + (N - 1) p).
#[test]
fn screw_sweep_of_deeply_overlapping_turns_builds_their_union() {
    for (h, pitch, turns) in [
        (10.0_f64, 1.0_f64, 1.5_f64),
        (10.0, 4.0, 1.0),
        (10.0, 4.99, 1.5),
        (10.0, 3.0, 2.0),
        (1.0, 0.3, 1.0),
    ] {
        let section = polygon(&[
            [20.0, 0.0, 0.0],
            [21.0, 0.0, 0.0],
            [21.0, 0.0, h],
            [20.0, 0.0, h],
        ]);
        let body = screw_sweep(&section, [0.0; 3], Z, pitch, turns, None, 1e-4)
            .unwrap_or_else(|e| panic!("h {h} pitch {pitch} turns {turns}: {e:?}"));
        assert!(
            body.is_manifold_solid().unwrap(),
            "h {h} pitch {pitch} turns {turns}: not a manifold solid"
        );
        assert_eq!(body.solid_count().unwrap(), 1);
        let want = 41.0 * PI * (h + (turns - 1.0) * pitch);
        let got = body.volume(1e-9).unwrap();
        assert!(
            (got - want).abs() <= 1e-7 * want,
            "h {h} pitch {pitch} turns {turns}: volume {got} vs expected {want}"
        );
    }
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
    extrude_draft_pinch_on_far_end,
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

/// A straight tooth whose corner sits just off the bore it is cut from, joined over three turns:
/// 3e-7 (within the tolerance, so its section is the corner's helix) and 2e-6 (past it, so the
/// flanks cross the bore at an angle just inside the corner's ends). Wherever the closed-form
/// section takes the pair, the cut is right; wherever it leaves it to the general intersection
/// (a crossing near the end of a face's range), the joined-wall backstop decides on the same
/// faces' domains the section was asked on. Either way the cut is right or refused by name,
/// never wrong: each turn removes the tooth's part beyond the bore turned once (Pappus), the
/// clipped polygon's first moment about the axis times 2π.
#[test]
fn a_joined_tooth_cornered_just_off_the_bore_is_cut_right_or_refused() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    // ∫∫ x dA of a simple polygon in the (x, z) half-plane, by its edges
    let moment = |pts: &[[f64; 2]]| -> f64 {
        let n = pts.len();
        (0..n)
            .map(|i| {
                let ([x0, z0], [x1, z1]) = (pts[i], pts[(i + 1) % n]);
                (x0 * z1 - x1 * z0) * (x0 + x1)
            })
            .sum::<f64>()
            / 6.0
    };
    for off in [3e-7, 2e-6] {
        let c = 4.5 + off;
        let tooth = polygon(&[
            [4.4, 0.0, -0.55],
            [c, 0.0, -0.55],
            [4.7, 0.0, -0.5],
            [c, 0.0, -0.45],
            [4.4, 0.0, -0.45],
        ]);
        // the tooth beyond the bore x = 4.5, counter-clockwise in (x, z)
        let beyond = [
            [4.5, -0.55],
            [c, -0.55],
            [4.7, -0.5],
            [c, -0.45],
            [4.5, -0.45],
        ];
        let per_turn = TAU * moment(&beyond).abs();
        let turns = 3.0;
        let options = ScrewSweepOptions {
            law: None,
            tolerance: 1e-6,
            walls: ScrewWalls::Joined,
        };
        let teeth = screw_sweep_with(&tooth, [0.0; 3], Z, 1.0, turns, &options).unwrap();
        let outer = solidcore_ops::make_cylinder([0.0, 0.0, -2.0], 5.2, turns + 4.0).unwrap();
        let inner = solidcore_ops::make_cylinder([0.0, 0.0, -3.0], 4.5, turns + 6.0).unwrap();
        let annulus = boolean(outer, inner, BooleanOp::Subtract).unwrap().unwrap();
        let before = annulus.volume(1e-10).unwrap();
        match boolean(annulus, teeth, BooleanOp::Subtract) {
            Ok(Some(cut)) => {
                let report = cut.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "corner off by {off}: {}", report.text);
                let removed = before - cut.volume(1e-10).unwrap();
                let want = per_turn * turns;
                assert!(
                    rel(removed, want) < 1e-6,
                    "corner off by {off}: removed {removed}, want {want}"
                );
            }
            Err(Error::Refused { .. } | Error::ResultBoundsNoMaterial | Error::LoopLeftOpen(_)) => {
            }
            other => panic!("corner off by {off}: {other:?}"),
        }
    }
}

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

/// The path of a line and a quarter arc of radius 10 about z, tangent where they meet.
fn line_then_arc() -> Vec<Curve> {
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
    ]
}

/// Two lines along x that turn by 5e-7 where they meet, the second ending 5e-6 off the first's
/// line, are one line to the zone tolerance: a 2 x 2 square sweeps one wall a side between two
/// caps, ends where the path ends, by its motion and by the body's corners, and has the volume of
/// its sections square to x, `4 * 20`. In both frames.
#[test]
fn a_path_of_nearly_collinear_lines_is_one_line_to_its_end() {
    rig_fixes();
    let path = [
        line([0.0; 3], [10.0, 0.0, 0.0]),
        line([10.0, 0.0, 0.0], [20.0, 5e-6, 0.0]),
    ];
    let square = across(0.0, 1.0, 2.0);
    for frame in [SweepFrame::Follow, SweepFrame::Translate] {
        let (b, placed, route) = sweep_placed(&square, &path, frame, true).unwrap();
        assert_eq!(route, SweepRoute::Line, "{frame:?}");
        assert_eq!(faces(&b), 6, "{frame:?}");
        let end = placed[2].t;
        let off = [end[0] - 20.0, end[1] - 5e-6, end[2]];
        assert!(off.iter().all(|x| x.abs() < 1e-12), "{frame:?}: {end:?}");
        let v = b.volume(1e-8).unwrap();
        assert!(rel(v, 80.0) < 1e-9, "{frame:?}: {v}");
        let (record, _) = b.to_record().unwrap();
        for (y, z) in [(-1.0, 0.0), (1.0, 0.0), (1.0, 2.0), (-1.0, 2.0)] {
            let there = |p: &[f64; 3]| {
                let off = [p[0] - 20.0, p[1] - y - 5e-6, p[2] - z];
                off.iter().all(|x| x.abs() < 1e-9)
            };
            assert!(
                record.vertices.iter().any(|v| there(&v.point)),
                "{frame:?} {y} {z}: {:?}",
                record.vertices
            );
        }
    }
}

/// [`sweep_along_open_path`] is `sweep_placed`'s own exact sweep along a line, an arc, and a line
/// into an arc: the same bytes and placements. It gives none for a path `sweep_placed` sweeps
/// another way: a corner, a spline, a closed loop, an arc or a line into an arc the section only
/// moves along, lines that run back along themselves, and a path left undecided (`sweep_placed`
/// refuses that one). An up direction that is not finite is refused.
#[test]
fn the_exact_open_sweep_is_the_one_sweep_placed_takes() {
    rig_fixes();
    let open = |path: &[Curve], frame| {
        sweep_along_open_path(&rod(), path, frame, true, Contract::Proved).unwrap()
    };
    let straight = vec![line([0.0; 3], [10.0, 0.0, 0.0])];
    let bent = line_then_arc();
    let quarter = vec![Curve::Arc {
        center: [0.0, 10.0, 0.0],
        axis: Z,
        reference: [0.0, -1.0, 0.0],
        radius: 10.0,
        start: 0.0,
        end: FRAC_PI_2,
    }];
    for (path, frame) in [
        (&straight, SweepFrame::Follow),
        (&straight, SweepFrame::Translate),
        (&quarter, SweepFrame::Follow),
        (&bent, SweepFrame::Follow),
    ] {
        let (b, placed) = open(path, frame).unwrap();
        let (whole, motions, _) = sweep_placed(&rod(), path, frame, true).unwrap();
        assert_eq!(b.to_smb(false).unwrap(), whole.to_smb(false).unwrap());
        assert_eq!(placed, motions);
    }
    let corner = vec![
        line([0.0; 3], [10.0, 0.0, 0.0]),
        line([10.0, 0.0, 0.0], [10.0, 10.0, 0.0]),
    ];
    let spline = vec![Curve::Nurbs {
        degree: 2,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [5.0, 0.0, 0.0, 1.0],
            [10.0, 3.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    }];
    // two lines exactly the path gap (1e-9) apart
    let undecided = vec![
        line([0.0; 3], [5.0, 0.0, 0.0]),
        line([5.0, 1e-9, 0.0], [10.0, 1e-9, 0.0]),
    ];
    // back along itself
    let back = vec![
        line([0.0; 3], [10.0, 0.0, 0.0]),
        line([10.0, 0.0, 0.0], [5.0, 0.0, 0.0]),
    ];
    for (path, frame) in [
        (&corner, SweepFrame::Follow),
        (&back, SweepFrame::Follow),
        (&back, SweepFrame::Translate),
        (&spline, SweepFrame::Follow),
        (&rounded_rectangle(20.0, 10.0, 2.0), SweepFrame::Follow),
        (&quarter, SweepFrame::Translate),
        (&bent, SweepFrame::Translate),
        (&undecided, SweepFrame::Follow),
    ] {
        assert!(open(path, frame).is_none(), "{frame:?} {path:?}");
    }
    let nan = SweepFrame::Upright([0.0, f64::NAN, 1.0]);
    assert_eq!(
        sweep_along_open_path(&rod(), &straight, nan, true, Contract::Proved).err(),
        Some(Error::Argument)
    );
}

/// A section reaching past the centre of an open path's arc makes no solid, but an open one is
/// swept as a sheet. The line from z = 0 to 2 at y = 2, along 10 of line and a quarter arc of
/// radius 1.5 about (10, 1.5): a plane 10 long, and, half a unit past the centre, a quarter of a
/// cylinder of radius 0.5, `2 (10 + 0.5 pi / 2)` of area. The 4 x 2 rectangle round the path is
/// refused as a solid, with its reach of 2.
#[test]
fn a_sheet_past_the_centre_of_an_arc_is_swept_where_a_solid_is_refused() {
    rig_fixes();
    let path = [
        line([0.0; 3], [10.0, 0.0, 0.0]),
        Curve::Arc {
            center: [10.0, 1.5, 0.0],
            axis: Z,
            reference: [0.0, -1.0, 0.0],
            radius: 1.5,
            start: 0.0,
            end: FRAC_PI_2,
        },
    ];
    let upright = [line([0.0, 2.0, 0.0], [0.0, 2.0, 2.0])];
    let (b, placed, route) = sweep_placed(&upright, &path, SweepFrame::Follow, false).unwrap();
    assert_eq!(route, SweepRoute::Segments);
    assert_eq!(faces(&b), 2);
    let area = b.area(1e-8).unwrap();
    assert!(rel(area, 20.0 + 0.5 * PI) < 1e-9, "{area}");
    let end = placed[2].t;
    let off = [end[0] - 11.5, end[1] - 1.5, end[2]];
    assert!(off.iter().all(|x| x.abs() < 1e-12), "{end:?}");
    let got = sweep_placed(&across(0.0, 2.0, 2.0), &path, SweepFrame::Follow, true);
    past_corner(&got, 1, 2.0, 1.5);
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

/// A 41.5 x 41.5 x 35 box cut by the foot profile swept round its rounded square path by the
/// curve sweep (`sweep_placed` takes the exact sweep piece by piece round a closed path of lines
/// and arcs; this is the curve sweep's joining of the profile's lines).
fn box_cut_by_the_foot(split: bool) -> Body {
    let (tool, _) = curve_sweep(
        &foot_profile(split),
        &rounded_square_path(),
        SweepFrame::Follow,
        true,
        Contract::Proved,
    )
    .unwrap();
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

/// Two quarter-meridians revolve into hemispheres sharing the radius-5 equator.
/// Starting at either pole swaps their creation order; both selected faces must retain
/// the equator, whose rational control points have z = 0.
#[test]
fn hemisphere_sections_keep_the_shared_equator_in_both_orders() {
    rig_fixes();
    for pole in [-1.0, 1.0] {
        let arc = |start, end| Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, pole, 0.0],
            reference: [0.0, 0.0, pole],
            radius: 5.0,
            start,
            end,
        };
        let profile = [
            arc(0.0, FRAC_PI_2),
            arc(FRAC_PI_2, PI),
            line([0.0, 0.0, -5.0 * pole], [0.0, 0.0, 5.0 * pole]),
        ];
        let body = revolve(&profile, [0.0; 3], Z, TAU, true).unwrap();
        let (record, order) = body.to_record().unwrap();
        assert_eq!(record.faces.len(), 2, "two hemispheres, pole {pole}");
        let all = solidcore_ops::sweep::body_sections(&body, &order, [0.0; 3], Z, 1e-6).unwrap();
        for face in 0..2 {
            let curves = face_section(&body, &order, face, [0.0; 3], Z, 1e-6).unwrap();
            assert!(!curves.is_empty(), "pole {pole}, face {face}");
            assert_eq!(
                all.iter().filter(|(index, _, _)| *index == face).count(),
                curves.len()
            );
            for (curve, _) in curves {
                let Curve::Nurbs { points, .. } = curve else {
                    panic!("expected rational equator")
                };
                assert!(points.iter().all(|p| p[2].abs() < 1e-9));
                assert!(points.iter().any(|p| p[0].abs() + p[1].abs() > 1.0));
            }
        }
    }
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

/// The control points of a NURBS curve, made cartesian (the record keeps them weighted).
fn cartesian(c: &Curve) -> Vec<[f64; 3]> {
    let Curve::Nurbs { points, .. } = c else {
        panic!("expected a NURBS curve, got {c:?}")
    };
    points
        .iter()
        .map(|p| [p[0] / p[3], p[1] / p[3], p[2] / p[3]])
        .collect()
}

/// The ends of a clamped NURBS curve: its first and last control points.
fn curve_ends(c: &Curve) -> [[f64; 3]; 2] {
    let p = cartesian(c);
    [p[0], p[p.len() - 1]]
}

/// The z range of a clamped NURBS curve's ends, lower first.
fn ends_z(c: &Curve) -> [f64; 2] {
    let [a, b] = curve_ends(c);
    [a[2].min(b[2]), a[2].max(b[2])]
}

/// The round wall of radius 20 about z from z = 0 to 50 (a sheet, face 0), revolved through
/// `angle` from +x toward +y.
fn round_wall(angle: f64) -> (Body, solidcore_convert::brep::Order) {
    let b = revolve(
        &[line([20.0, 0.0, 0.0], [20.0, 0.0, 50.0])],
        [0.0; 3],
        Z,
        angle,
        false,
    )
    .unwrap();
    let (_, order) = b.to_record().unwrap();
    (b, order)
}

/// A line at x = 0, y = 40 from z = 40 up to z = 60 projected along -y onto a round wall of
/// radius 20 up to z = 50 meets the wall where x² + y² = 400 with x = 0: y = 20 in front (and
/// y = -20 behind). On the face it stops at the wall's top edge, z = 50; continued on the wall's
/// cylinder it runs on to the line's own end, z = 60, along the generator x = 0, y = 20, and is
/// not cut. The piece behind is continued the same way, at y = -20 (the near side is the
/// caller's to judge).
#[test]
fn a_line_past_a_round_wall_s_top_goes_on_along_its_cylinder() {
    let (b, order) = round_wall(TAU);
    let seg = [line([0.0, 40.0, 40.0], [0.0, 40.0, 60.0])];
    let pieces = project_curves_past_face(&b, &order, 0, &seg, [0.0, -1.0, 0.0], 1e-6).unwrap();
    assert_eq!(pieces.len(), 2, "in front and behind: {pieces:?}");
    for side in [20.0, -20.0] {
        let p = pieces
            .iter()
            .find(|p| (curve_ends(&p.on_face[0].0)[0][1] - side).abs() < 1e-6)
            .unwrap_or_else(|| panic!("no piece at y = {side}: {pieces:?}"));
        assert_eq!(p.on_face.len(), 1);
        let on = ends_z(&p.on_face[0].0);
        assert!(
            (on[0] - 40.0).abs() < 1e-6 && (on[1] - 50.0).abs() < 1e-6,
            "on the face: {on:?}"
        );
        let whole = &p.whole.as_ref().expect("continued").0;
        let z = ends_z(whole);
        assert!(
            (z[0] - 40.0).abs() < 1e-6 && (z[1] - 60.0).abs() < 1e-6,
            "continued: {z:?}"
        );
        for q in cartesian(whole) {
            assert!(
                q[0].abs() < 1e-6 && (q[1] - side).abs() < 1e-6,
                "on the generator: {q:?}"
            );
        }
        assert!(!p.cut, "it reaches the line's end");
    }
    // a line wholly on the face is continued to the same ends
    let seg = [line([0.0, 40.0, 10.0], [0.0, 40.0, 30.0])];
    let pieces = project_curves_past_face(&b, &order, 0, &seg, [0.0, -1.0, 0.0], 1e-6).unwrap();
    for p in &pieces {
        let z = ends_z(&p.whole.as_ref().expect("continued").0);
        assert!(
            (z[0] - 10.0).abs() < 1e-6 && (z[1] - 30.0).abs() < 1e-6,
            "{z:?}"
        );
        assert!(!p.cut);
    }
    // what the projection onto the face alone refuses, this refuses too
    assert_eq!(
        project_curves_past_face(&b, &order, 1, &seg, [0.0, -1.0, 0.0], 1e-6),
        Err(Error::Argument),
        "an index past the faces"
    );
    assert_eq!(
        project_curves_past_face(&b, &order, 0, &seg, [0.0; 3], 1e-6),
        Err(Error::Argument),
        "a direction of no length"
    );
}

/// A line at y = 40, z = 25 from x = -30 to 30 projected along -y onto the half wall of radius
/// 20 on the +y side meets it in the half circle x² + y² = 400, y >= 0, at z = 25. Its ends,
/// (±20, 0, 25), are where the wall turns away seen along y (its outline): continued on the
/// cylinder past them, the projection would turn back onto the far side, so it stops there,
/// at a fold and not cut, though the line runs on to x = ±30.
///
/// A fold is found to its conditioning only: the curves are within ε = 1e-6 of the true
/// projection, and near the outline a move ε square to the wall moves the grazing point
/// √(2Rε) = √(4e-5) ≈ 6.3e-3 round the circle (R = 20). So each end is within 6.4e-3 of y = 0,
/// and, as y²/(2R) ≤ 1e-6, within 1e-6 of x = ±20.
#[test]
fn a_projection_past_a_round_wall_s_edge_stops_where_the_wall_turns_away() {
    let (b, order) = round_wall(PI);
    let seg = [line([-30.0, 40.0, 25.0], [30.0, 40.0, 25.0])];
    let pieces = project_curves_past_face(&b, &order, 0, &seg, [0.0, -1.0, 0.0], 1e-6).unwrap();
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    let p = &pieces[0];
    let whole = &p.whole.as_ref().expect("continued").0;
    let mut xs: Vec<f64> = curve_ends(whole)
        .iter()
        .map(|q| {
            assert!(
                q[1].abs() < 6.4e-3 && (q[2] - 25.0).abs() < 1e-6,
                "an end at the outline: {q:?}"
            );
            q[0]
        })
        .collect();
    xs.sort_by(f64::total_cmp);
    assert!(
        (xs[0] + 20.0).abs() < 1e-6 && (xs[1] - 20.0).abs() < 1e-6,
        "{xs:?}"
    );
    assert!(!p.cut, "a fold is no cut");
}

/// Lines at z = 25 projected onto the whole cylinder of radius 20, which closes on itself at
/// (20, 0). From (-30, 40) to (5, 40) along -y the projection runs round the outline at
/// (-20, 0): each side of it is a piece of its own, the near one from there to (5, √375) and the
/// far one to (5, -√375). From (40, -30) to (40, 30) along -x it runs across where the cylinder
/// closes: the near side comes in two pieces that meet there, between (0, -20) and (0, 20). No
/// piece turns from one side to the other, and none is cut: every end is the line's, the
/// outline, or where another piece goes on.
#[test]
fn a_projection_round_a_whole_cylinder_keeps_each_side_apart() {
    let (b, order) = round_wall(TAU);
    let h = 375f64.sqrt();
    // The outline is found to sqrt(2 R 1e-6) along the wall, as on the half wall above.
    let near = 6.4e-3;
    for (from, to, dir, want) in [
        (
            [-30.0, 40.0, 25.0],
            [5.0, 40.0, 25.0],
            [0.0, -1.0, 0.0],
            [[-20.0, 0.0], [5.0, h]],
        ),
        (
            [40.0, -30.0, 25.0],
            [40.0, 30.0, 25.0],
            [-1.0, 0.0, 0.0],
            [[0.0, -20.0], [0.0, 20.0]],
        ),
    ] {
        let seg = [line(from, to)];
        let pieces = project_curves_past_face(&b, &order, 0, &seg, dir, 1e-6).unwrap();
        // How far toward the line a point is: above 0 on the near side.
        let toward = |q: [f64; 3]| -(q[0] * dir[0] + q[1] * dir[1]);
        let mut near_ends = Vec::new();
        for p in &pieces {
            assert!(!p.cut, "{p:?}");
            let made = match &p.whole {
                Some((c, _)) => vec![c],
                None => p.on_face.iter().map(|(c, _)| c).collect(),
            };
            for c in made {
                let sides: Vec<f64> = cartesian(c).into_iter().map(toward).collect();
                assert!(
                    sides.iter().all(|s| *s > -near) || sides.iter().all(|s| *s < near),
                    "one side only: {sides:?}"
                );
                if sides.iter().sum::<f64>() > 0.0 {
                    near_ends.extend(curve_ends(c).map(|q| [q[0], q[1]]));
                }
            }
        }
        // The near side's ends, less those where two pieces meet.
        let apart = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]).abs().max((p[1] - q[1]).abs());
        let loose: Vec<[f64; 2]> = near_ends
            .iter()
            .enumerate()
            .filter(|(i, p)| {
                !near_ends
                    .iter()
                    .enumerate()
                    .any(|(j, q)| j != *i && apart(**p, *q) < near)
            })
            .map(|(_, p)| *p)
            .collect();
        assert_eq!(loose.len(), 2, "{near_ends:?}");
        for w in want {
            assert!(
                loose.iter().any(|p| apart(*p, w) < near),
                "{w:?} in {loose:?}"
            );
        }
    }
}

/// Circles projected along -y onto the whole wall of radius 20 (its top at z = 50), from in front
/// of it, starting at each quarter of the circle in turn. Radius 8 about (0, 50): on the face the
/// lower half; continued, the whole circle, closed, its points on the cylinder, z 42 to 58.
/// A circle of radius r about (x, z) with x - r < -20 < x: the wall's outline x = -20 cuts it at
/// z ± √(r² - (x + 20)²), and the near part between is one curve from the one to the other over
/// x + r, its height z - r to z + r, wherever on it the circle starts, past the face's edge as well
/// as on it. Radius 10 about (-15, 45) passes the top too; radius 12.444 about (-8.975, 30) and
/// 4.049 about (-16.484, 24.065) stay on the face, and their fitted projections pass the outline
/// without ever running exactly along y. Nothing is cut.
#[test]
fn a_circle_over_a_round_wall_s_edge_goes_on_right_round() {
    let (b, order) = round_wall(TAU);
    for reference in [[1.0, 0.0, 0.0], Z, [-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]] {
        for (at, radius, closed) in [
            ([0.0, 40.0, 50.0], 8.0, true),
            ([-15.0, 40.0, 45.0], 10.0, false),
            ([-8.975, 40.0, 30.0], 12.444, false),
            ([-8.975, 40.0, 20.0], 12.444, false),
            ([-8.975, 40.0, 37.0], 12.444, false),
            ([-16.484, 40.0, 24.065], 4.049, false),
        ] {
            let seg = [circle(at, [0.0, -1.0, 0.0], reference, radius)];
            let what = format!("radius {radius} from {reference:?}");
            let pieces =
                project_curves_past_face(&b, &order, 0, &seg, [0.0, -1.0, 0.0], 1e-6).unwrap();
            assert!(pieces.iter().all(|p| !p.cut), "{what}: {pieces:?}");
            let near: Vec<&Curve> = pieces
                .iter()
                .map(|p| &p.whole.as_ref().expect("continued").0)
                .filter(|c| cartesian(c).iter().map(|q| q[1]).sum::<f64>() > 0.0)
                .collect();
            assert_eq!(near.len(), 1, "{what}: {pieces:?}");
            let mut z = [f64::INFINITY, f64::NEG_INFINITY];
            let mut far_x = f64::NEG_INFINITY;
            for c in &near {
                let Curve::Nurbs { knots, points, .. } = c else {
                    panic!("expected a NURBS curve, got {c:?}")
                };
                let (from, to) = (knots[0], knots[knots.len() - 1]);
                let read = solidcore_ops::eval_curve::ExactCurve::read(
                    &solidcore_record::brep::Curve::RationalSpline {
                        knots: knots.clone(),
                        homogeneous: points
                            .iter()
                            .map(|p| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]])
                            .collect(),
                    },
                )
                .unwrap();
                for i in 0..=400 {
                    let p = read
                        .point(from + (to - from) * f64::from(i) / 400.0)
                        .unwrap();
                    let q = [p.x, p.y, p.z];
                    assert!((q[0].hypot(q[1]) - 20.0).abs() < 1e-5, "{what}: {q:?}");
                    assert!(q[1] > -6.4e-3, "{what}: {q:?}");
                    let off = (q[0] - at[0]).hypot(q[2] - at[2]) - radius;
                    assert!(off.abs() < 1e-5, "{what}: {q:?}");
                    z = [z[0].min(q[2]), z[1].max(q[2])];
                    far_x = far_x.max(q[0]);
                }
            }
            assert!(
                (z[0] - at[2] + radius).abs() < 1e-2 && (z[1] - at[2] - radius).abs() < 1e-2,
                "{what}: {z:?}"
            );
            assert!((far_x - at[0] - radius).abs() < 1e-2, "{what}: {far_x}");
            // the ends no other end meets
            let ends: Vec<[f64; 3]> = near.iter().flat_map(|c| curve_ends(c)).collect();
            let loose: Vec<[f64; 3]> = ends
                .iter()
                .enumerate()
                .filter(|(i, p)| {
                    !ends
                        .iter()
                        .enumerate()
                        .any(|(j, q)| j != *i && (0..3).all(|n| (p[n] - q[n]).abs() < 1e-5))
                })
                .map(|(_, p)| *p)
                .collect();
            assert_eq!(loose.len(), if closed { 0 } else { 2 }, "{what}: {ends:?}");
            let across: f64 = radius * radius - (at[0] + 20.0) * (at[0] + 20.0);
            for q in loose {
                assert!(
                    (q[0] + 20.0).abs() < 1e-5
                        && ((q[2] - at[2]).abs() - across.sqrt()).abs() < 1e-2,
                    "{what}: {q:?}"
                );
            }
        }
    }
}

/// The wall of radius 20 closes on itself on its near side, 35.13 degrees from the outline (in a
/// frame where the projection runs along -y, at x = 16.357, y = 11.508), the kernel's fit as close
/// as an app's (1e-6) or as coarse as its for a body of 75 (7.5e-5). In that frame, from y = 40:
///
/// - The line from (0, 30) to (19, 65), x and z, passes the top (z = 50) at x = 10.86 and the
///   seam at z = 60.13: it goes on to its own end, (19, 65), on the near side, and is not cut.
/// - The circle of radius 21.33 about (8.886, 39.376): the outline x = 20 cuts it at
///   z = 39.376 ± √(21.33² − 11.114²) = 39.376 ± 18.206, that is 21.170 and 57.582, and the near
///   part runs from the one to the other over x = 8.886 − 21.33, not cut.
/// - The circle of radius 7 about (16, 25), all of it on the wall: from 25 ± √33 on the outline
///   over x = 9. That about (-16, 25), away from the seam, is its mirror image.
/// - The circle of radius 2.839 about (-17.261, 49.072) reaches 0.1 past the outline and crosses
///   it just under the top, at 49.072 ± √(2.839² − 2.739²) = 49.072 ± 0.747: the outline cuts off
///   the short piece of its far side that lies on the wall.
#[test]
fn a_projection_past_a_round_wall_s_edge_goes_on_over_its_seam() {
    let (b, order) = round_wall(TAU);
    let (s, c) = 11.508f64.atan2(16.357).sin_cos();
    // The frame turned so that its (16.357, 11.508) is the wall's (20, 0), and back.
    let turned = |p: [f64; 3]| [p[0] * c + p[1] * s, p[1] * c - p[0] * s, p[2]];
    let back = |p: [f64; 3]| [p[0] * c - p[1] * s, p[1] * c + p[0] * s, p[2]];
    let dir = turned([0.0, -1.0, 0.0]);
    let ring = |x: f64, z: f64, radius: f64| {
        circle(turned([x, 40.0, z]), dir, turned([1.0, 0.0, 0.0]), radius)
    };
    let rise = 33f64.sqrt();
    let cut_line = line(turned([0.0, 40.0, 30.0]), turned([19.0, 40.0, 65.0]));
    for tolerance in [1e-6, 7.5e-5] {
        for (what, seg, ends) in [
            ("line", cut_line.clone(), [[0.0, 30.0], [19.0, 65.0]]),
            (
                "wide circle",
                ring(8.886, 39.376, 21.33),
                [[20.0, 21.170], [20.0, 57.582]],
            ),
            (
                "circle over the seam",
                ring(16.0, 25.0, 7.0),
                [[20.0, 25.0 - rise], [20.0, 25.0 + rise]],
            ),
            (
                "circle on the other side",
                ring(-16.0, 25.0, 7.0),
                [[-20.0, 25.0 - rise], [-20.0, 25.0 + rise]],
            ),
            (
                "circle at the top",
                ring(-17.261, 49.072, 2.839),
                [[-20.0, 48.325], [-20.0, 49.819]],
            ),
        ] {
            let what = format!("{what} at {tolerance}");
            let pieces = project_curves_past_face(&b, &order, 0, &[seg], dir, tolerance).unwrap();
            let near: Vec<_> = pieces
                .iter()
                .filter(|p| {
                    let on = cartesian(&p.on_face[0].0);
                    on.iter().map(|q| back(*q)[1]).sum::<f64>() > 0.0
                })
                .collect();
            assert_eq!(near.len(), 1, "{what}: {pieces:?}");
            assert!(!near[0].cut, "{what}: {pieces:?}");
            for (c, _) in &near[0].on_face {
                let y: f64 = cartesian(c).iter().map(|q| back(*q)[1]).sum();
                assert!(y > 0.0, "{what}: a far piece with the near one: {pieces:?}");
            }
            let whole = &near[0].whole.as_ref().expect("continued").0;
            // The outline is found to sqrt(2 R tolerance) along the wall.
            let graze = 1.1 * (40.0 * tolerance).sqrt();
            for q in cartesian(whole) {
                let y = back(q)[1];
                assert!(y > -4.0 * graze, "{what}: near side only: {:?}", back(q));
            }
            let mut got = curve_ends(whole).map(back);
            got.sort_by(|p, q| p[2].total_cmp(&q[2]));
            for (g, w) in got.iter().zip(ends) {
                assert!(
                    (g[0] - w[0]).abs() < 1e-2 && (g[2] - w[1]).abs() < 3e-2,
                    "{what}: {got:?}"
                );
            }
        }
    }
}

/// The turns of the circles of radius 7 about (±16, 25) of
/// [`a_projection_past_a_round_wall_s_edge_goes_on_over_its_seam`]: the two points where each meets
/// the outline, (±20, 25 ± √33), on whichever of the pieces cut at the seam they lie. That about
/// (0, 25), between the outlines, has none, and the curves are those of [`project_curves`].
#[test]
fn a_projection_onto_a_round_wall_says_where_it_turns_at_the_outline() {
    let (b, order) = round_wall(TAU);
    let (s, c) = 11.508f64.atan2(16.357).sin_cos();
    let turned = |p: [f64; 3]| [p[0] * c + p[1] * s, p[1] * c - p[0] * s, p[2]];
    let back = |p: [f64; 3]| [p[0] * c - p[1] * s, p[1] * c + p[0] * s, p[2]];
    let dir = turned([0.0, -1.0, 0.0]);
    let rise = 33f64.sqrt();
    for tolerance in [1e-6f64, 7.5e-5] {
        for (x, want) in [(16.0, 2), (-16.0, 2), (0.0, 0)] {
            let ring = [circle(
                turned([x, 40.0, 25.0]),
                dir,
                turned([1.0, 0.0, 0.0]),
                7.0,
            )];
            let made = project_curves_with_turns(&b, &order, 0, &ring, dir, tolerance).unwrap();
            let plain = project_curves(&b, &order, 0, &ring, dir, tolerance).unwrap();
            let same: Vec<_> = made.iter().map(|(c, i, _)| (c.clone(), *i)).collect();
            assert_eq!(same, plain);
            let mut at = Vec::new();
            for (curve, interval, turns) in &made {
                let Curve::Nurbs { points, knots, .. } = curve else {
                    panic!("{curve:?}")
                };
                let homogeneous = points
                    .iter()
                    .map(|q| [q[0] * q[3], q[1] * q[3], q[2] * q[3], q[3]])
                    .collect();
                let eval = solidcore_ops::eval_curve::ExactCurve::new(
                    &solidcore_record::brep::Curve::RationalSpline {
                        knots: knots.clone(),
                        homogeneous,
                    },
                )
                .unwrap();
                for &t in turns {
                    assert!(interval[0] < t && t < interval[1], "{t} in {interval:?}");
                    let p = eval.point(t).unwrap();
                    at.push(back([p.x, p.y, p.z]));
                }
            }
            at.sort_by(|p, q| p[2].total_cmp(&q[2]));
            assert_eq!(at.len(), want, "x {x} at {tolerance}: {at:?}");
            let graze = 4.0 * (40.0 * tolerance).sqrt();
            for (p, z) in at.iter().zip([25.0 - rise, 25.0 + rise]) {
                assert!(
                    (p[0].abs() - 20.0).abs() < 1e-3
                        && p[1].abs() < graze
                        && (p[2] - z).abs() < 3e-2,
                    "x {x} at {tolerance}: {at:?}"
                );
            }
        }
    }
}

/// The parabola y = 100 (x - 6)² from x = 0 to 10 at z = 10 (as a Bézier: (0, 3600), (5, -2400),
/// (10, 1600)) projected along -z onto the flat sheet x 0..6.5, y 0..100 at z = 0. On the sheet
/// it runs from x = 5 (y = 100) through its vertex to x = 6.5; its tangent swings from one side
/// of y to the other within a fiftieth of its length, but a plane never folds, so continued it
/// goes on to both its ends, (0, 3600) and (10, 1600), and is not cut.
#[test]
fn a_sharp_turn_of_the_source_on_a_plane_is_no_fold() {
    let b = planar_faces(&polygon(&[
        [0.0, 0.0, 0.0],
        [6.5, 0.0, 0.0],
        [6.5, 100.0, 0.0],
        [0.0, 100.0, 0.0],
    ]))
    .unwrap();
    let (_, order) = b.to_record().unwrap();
    let seg = [Curve::Nurbs {
        degree: 2,
        points: vec![
            [0.0, 3600.0, 10.0, 1.0],
            [5.0, -2400.0, 10.0, 1.0],
            [10.0, 1600.0, 10.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    }];
    let pieces = project_curves_past_face(&b, &order, 0, &seg, [0.0, 0.0, -1.0], 1e-6).unwrap();
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    let mut ends = curve_ends(&pieces[0].whole.as_ref().expect("continued").0);
    ends.sort_by(|p, q| p[0].total_cmp(&q[0]));
    for (got, want) in ends.iter().zip([[0.0, 3600.0, 0.0], [10.0, 1600.0, 0.0]]) {
        assert!(
            got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5),
            "{got:?} vs {want:?}"
        );
    }
    assert!(!pieces[0].cut, "it reaches both ends");
}

/// A span in the plane: a line's two ends, or a Bézier's control points.
type Span = Vec<[f64; 2]>;

/// A case's name, its curve's spans, how many of them are on the face (0 where that depends on where
/// a closed curve is cut), and the ends of an open one, by y.
type SpanCase = (&'static str, Vec<Span>, usize, Option<[[f64; 2]; 2]>);

/// A curve of several spans above the flat sheet 0..10 square, projected along -z, some of its spans
/// off the sheet altogether: a plane has no limit, so what is on the sheet goes on over those spans
/// to the curve's own ends, not cut. Every point of the curve, dropped to z = 0, is on it.
#[test]
fn a_projection_past_an_edge_goes_on_over_the_spans_that_miss_the_face() {
    let b = planar_faces(&square(0.0, 0.0, 10.0, 0.0)).unwrap();
    let (_, order) = b.to_record().unwrap();
    // The circle of radius 8 about (16, 5) in four Béziers from the angle `from`: it reaches
    // x = 8 on the sheet's side.
    let ring = |from: f64| -> Vec<Span> {
        (0..4)
            .map(|q| {
                let at = |a: f64, r: f64, along: f64| {
                    let (s, c) = a.sin_cos();
                    [16.0 + r * c - along * s, 5.0 + r * s + along * c]
                };
                let (a, z) = (
                    from + f64::from(q) * FRAC_PI_2,
                    from + f64::from(q + 1) * FRAC_PI_2,
                );
                let k = 8.0 * 0.552_284_75;
                vec![
                    at(a, 8.0, 0.0),
                    at(a, 8.0, k),
                    at(z, 8.0, -k),
                    at(z, 8.0, 0.0),
                ]
            })
            .collect()
    };
    let cases: Vec<SpanCase> = vec![
        (
            "turns past the edge",
            vec![
                vec![[5.0, 5.0], [8.0, 6.0], [11.0, 8.0], [13.0, 9.0]],
                vec![[13.0, 9.0], [15.0, 10.0], [15.0, 14.0], [12.0, 16.0]],
            ],
            1,
            Some([[5.0, 5.0], [12.0, 16.0]]),
        ),
        (
            "starts past the edge",
            vec![
                vec![[12.0, 16.0], [15.0, 14.0], [15.0, 10.0], [13.0, 9.0]],
                vec![[13.0, 9.0], [11.0, 8.0], [8.0, 6.0], [5.0, 5.0]],
            ],
            1,
            Some([[5.0, 5.0], [12.0, 16.0]]),
        ),
        (
            "comes back",
            vec![
                vec![[5.0, 3.0], [8.0, 3.0], [11.0, 2.0], [13.0, 3.0]],
                vec![[13.0, 3.0], [15.0, 4.0], [15.0, 7.0], [13.0, 8.0]],
                vec![[13.0, 8.0], [11.0, 9.0], [8.0, 8.0], [5.0, 8.0]],
            ],
            2,
            Some([[5.0, 3.0], [5.0, 8.0]]),
        ),
        (
            "straight spans with corners",
            vec![
                vec![[5.0, 5.0], [13.0, 5.0]],
                vec![[13.0, 5.0], [13.0, 9.0]],
                vec![[13.0, 9.0], [5.0, 9.0]],
            ],
            2,
            Some([[5.0, 5.0], [5.0, 9.0]]),
        ),
        ("ring, two spans on the face", ring(0.0), 0, None),
        ("ring, one span on the face", ring(0.25 * PI), 0, None),
    ];
    let mut wrong = Vec::new();
    for (what, spans, on_face, ends) in cases {
        let seg: Vec<Curve> = spans
            .iter()
            .map(|s| match s.as_slice() {
                [a, z] => line([a[0], a[1], 10.0], [z[0], z[1], 10.0]),
                s => Curve::Nurbs {
                    degree: s.len() - 1,
                    points: s.iter().map(|q| [q[0], q[1], 10.0, 1.0]).collect(),
                    knots: [vec![0.0; s.len()], vec![1.0; s.len()]].concat(),
                },
            })
            .collect();
        let made = project_curves_past_face(&b, &order, 0, &seg, [0.0, 0.0, -1.0], 1e-6).unwrap();
        if made.len() != 1 || made[0].cut || made[0].whole.is_none() {
            wrong.push(format!("{what}: {made:?}"));
            continue;
        }
        if on_face > 0 && made[0].on_face.len() != on_face {
            wrong.push(format!("{what}: {} on the face", made[0].on_face.len()));
        }
        let (Curve::Nurbs { points, knots, .. }, [lo, hi]) = made[0].whole.as_ref().unwrap() else {
            panic!("expected a NURBS curve, got {made:?}")
        };
        let whole = solidcore_record::brep::Curve::RationalSpline {
            knots: knots.clone(),
            homogeneous: points
                .iter()
                .map(|p| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]])
                .collect(),
        };
        for s in &spans {
            for i in 0..=20 {
                // de Casteljau
                let (t, mut q) = (f64::from(i) / 20.0, s.clone());
                while q.len() > 1 {
                    q = q
                        .windows(2)
                        .map(|w| [0, 1].map(|n| w[0][n] + t * (w[1][n] - w[0][n])))
                        .collect();
                }
                let p = [q[0][0], q[0][1], 0.0];
                let near = solidcore_ops::curve::closest_point(&whole, p, 1e-9)
                    .unwrap()
                    .expect("a nearest point");
                if near.distance > 1e-5 {
                    wrong.push(format!("{what}: {p:?} is {} off", near.distance));
                }
            }
        }
        let read = solidcore_ops::eval_curve::ExactCurve::read(&whole).unwrap();
        let mut got = [*lo, *hi].map(|t| {
            let p = read.point(t).unwrap();
            [p.x, p.y, p.z]
        });
        got.sort_by(|p, q| p[1].total_cmp(&q[1]));
        match ends {
            Some(ends) => {
                for (g, w) in got.iter().zip(ends) {
                    if (g[0] - w[0]).abs().max((g[1] - w[1]).abs()) > 1e-5 {
                        wrong.push(format!("{what}: ends {got:?}"));
                    }
                }
            }
            None => {
                if (0..3).any(|n| (got[0][n] - got[1][n]).abs() > 1e-5) {
                    wrong.push(format!("{what}: not closed, {got:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A line of length 1 (x = 4, y = 5, z 1..2) projected 80 degrees off square onto the flat sheet
/// 0..10 square at z = 0: a point at height z lands at x = 4 + z tan 80°, so it runs from
/// x = 9.671 on the sheet to 15.343, 5.671 long, more than five times the line. A plane has no
/// limit to be cut at.
#[test]
fn a_projection_far_off_square_onto_a_plane_reaches_its_end() {
    let b = planar_faces(&square(0.0, 0.0, 10.0, 0.0)).unwrap();
    let (_, order) = b.to_record().unwrap();
    let seg = [line([4.0, 5.0, 1.0], [4.0, 5.0, 2.0])];
    let (sin, cos) = (80.0 * PI / 180.0).sin_cos();
    let pieces = project_curves_past_face(&b, &order, 0, &seg, [sin, 0.0, -cos], 1e-6).unwrap();
    assert_eq!(pieces.len(), 1, "{pieces:?}");
    let [p, q] = curve_ends(&pieces[0].whole.as_ref().expect("continued").0);
    let (lo, hi) = (p[0].min(q[0]), p[0].max(q[0]));
    let tan = sin / cos;
    assert!(
        (lo - (4.0 + tan)).abs() < 1e-5 && (hi - (4.0 + 2.0 * tan)).abs() < 1e-5,
        "{lo} {hi}"
    );
    assert!(!pieces[0].cut, "it reaches the line's end");
}

/// A line at x = 0, y = 40 from z = 5 up to z = 30 projected along -y onto the cone wall from
/// radius 20 at z = 0 to radius 10 at z = 10 (apex at z = 20) meets it where y = 20 - z. Past the
/// wall's top it goes on along the cone, but a cone is never continued past its apex: it stops
/// there, short of the line's end, and is cut.
#[test]
fn a_projection_past_a_cone_s_edge_is_cut_at_its_apex() {
    let b = revolve(
        &[line([20.0, 0.0, 0.0], [10.0, 0.0, 10.0])],
        [0.0; 3],
        Z,
        TAU,
        false,
    )
    .unwrap();
    let (_, order) = b.to_record().unwrap();
    let seg = [line([0.0, 40.0, 5.0], [0.0, 40.0, 30.0])];
    let pieces = project_curves_past_face(&b, &order, 0, &seg, [0.0, -1.0, 0.0], 1e-6).unwrap();
    let p = pieces
        .iter()
        .find(|p| curve_ends(&p.on_face[0].0)[0][1] > 0.0)
        .unwrap_or_else(|| panic!("no piece in front: {pieces:?}"));
    let on = ends_z(&p.on_face[0].0);
    assert!(
        (on[0] - 5.0).abs() < 1e-6 && (on[1] - 10.0).abs() < 1e-6,
        "on the face: {on:?}"
    );
    let whole = &p.whole.as_ref().expect("continued").0;
    let z = ends_z(whole);
    assert!(
        (z[0] - 5.0).abs() < 1e-6 && z[1] > 10.0 + 1e-3 && z[1] <= 20.0 + 1e-6,
        "{z:?}"
    );
    for q in cartesian(whole) {
        assert!(
            q[0].abs() < 1e-6 && (q[1] - (20.0 - q[2])).abs() < 1e-6,
            "on the cone: {q:?}"
        );
    }
    assert!(p.cut, "short of the line's end at z = 30");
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

/// A half-disc on a block, in a radial plane about Z. The block extends `width` inwards
/// from the half-disc's diameter at `distance`; positive angles turn towards +Y.
fn radial_loft_section(radius: f64, width: f64, distance: f64, angle: f64) -> Vec<Curve> {
    let (sin, cos) = det::sin_cos(angle);
    let point = |r: f64, z: f64| [r * cos, r * sin, z];
    vec![
        line(point(distance, radius), point(distance - width, radius)),
        line(
            point(distance - width, radius),
            point(distance - width, -radius),
        ),
        line(point(distance - width, -radius), point(distance, -radius)),
        Curve::Arc {
            center: point(distance, 0.0),
            axis: [sin, -cos, 0.0],
            reference: [cos, sin, 0.0],
            radius,
            start: -FRAC_PI_2,
            end: FRAC_PI_2,
        },
    ]
}

/// A ruling at radius r sweeps a triangle, so V = |sin(theta)| integral r dA.
/// The block's first moment is 2*R*w*(d-w/2); the half-disc's is
/// (pi*R^2/2)*d + 2*R^3/3. For R=4, w=6, d=40 their sum is
/// M = 40*(48+8*pi)-144+128/3 = 2823.9763158 mm^3. Thus at 30,60,90,120 degrees
/// V = 1411.9881579, 2445.6352292, 2823.9763158, 2445.6352292 mm^3.
#[test]
fn turned_solid_lofts_pair_the_half_disc_with_the_half_disc() {
    use solidcore_ops::sweep::{loft_with, LoftOptions};
    rig_fixes();
    let moment = 40.0 * (48.0 + 8.0 * PI) - 144.0 + 128.0 / 3.0;
    for sign in [-1.0, 1.0] {
        for (degrees, sine) in [
            (30.0, 0.5),
            (60.0, 3.0_f64.sqrt() / 2.0),
            (90.0, 1.0),
            (120.0, 3.0_f64.sqrt() / 2.0),
        ] {
            let angle = sign * degrees * PI / 180.0;
            let sections = [
                radial_loft_section(4.0, 6.0, 40.0, 0.0),
                radial_loft_section(4.0, 6.0, 40.0, angle),
            ];
            let expected = moment * sine;
            let turns_matched = LoftOptions {
                turns_matched: true,
                ..LoftOptions::default()
            };
            for (matched, body) in [
                ("not", loft(&sections, 1, true)),
                ("on turns", loft_with(&sections, 1, true, turns_matched)),
                (
                    "all",
                    loft_leaving(&sections, 1, true, [LoftLeave::default(); 2], false),
                ),
            ] {
                let body = body.unwrap();
                assert!(body.check(CheckLevel::All).unwrap().is_valid());
                let got = body.volume(1e-9).unwrap();
                assert!(
                    (got - expected).abs() < 1e-4,
                    "angle {angle}, matched {matched}: {got} vs {expected}"
                );
            }
        }
    }
}

/// The issue's R=5, w=5, d=50: M = 50*(50+12.5*pi)-125+250/3
/// = 4421.8287418 mm^3. A larger neighbour (R=8,w=8,d=70) gives
/// 70*(128+32*pi)-512+1024/3 = 15826.5008774 mm^3. Neither is a revolution:
/// these are the triangles swept by the ruled walls between paired section points.
#[test]
fn quarter_turn_solid_lofts_keep_their_radial_first_moments() {
    rig_fixes();
    for (radius, width, distance, expected) in [
        (
            5.0,
            5.0,
            50.0,
            50.0 * (50.0 + 12.5 * PI) - 125.0 + 250.0 / 3.0,
        ),
        (
            8.0,
            8.0,
            70.0,
            70.0 * (128.0 + 32.0 * PI) - 512.0 + 1024.0 / 3.0,
        ),
    ] {
        let sections = [
            radial_loft_section(radius, width, distance, 0.0),
            radial_loft_section(radius, width, distance, FRAC_PI_2),
        ];
        let got = loft(&sections, 1, true).unwrap().volume(1e-9).unwrap();
        assert!(
            (got - expected).abs() < 1e-4,
            "R={radius}: {got} vs {expected}"
        );
    }
}

/// Three sections at 0,60,120 degrees with degree-one walls sweep two disjoint
/// triangular sectors: V = 2*sin(60)*M = sqrt(3)*M = 4891.2704584 mm^3,
/// where M is the first moment derived above. The same holds turning the other way.
#[test]
fn three_turned_sections_keep_their_pairing_through_both_spans() {
    rig_fixes();
    let expected = 3.0_f64.sqrt() * (40.0 * (48.0 + 8.0 * PI) - 144.0 + 128.0 / 3.0);
    for sign in [-1.0, 1.0] {
        let sections =
            [0.0, PI / 3.0, 2.0 * PI / 3.0].map(|a| radial_loft_section(4.0, 6.0, 40.0, sign * a));
        let got = loft(&sections, 1, true).unwrap().volume(1e-9).unwrap();
        assert!(
            (got - expected).abs() < 1e-4,
            "turn {sign}: {got} vs {expected}"
        );
    }
}

/// Parallel copies of the r4 section, 10 mm apart: V = 10*A = 480+80*pi.
/// Automatic alignment and keeping the caller's correspondence give identical records.
#[test]
fn parallel_half_disc_sections_keep_the_same_solid_record() {
    rig_fixes();
    let lower = radial_loft_section(4.0, 6.0, 40.0, 0.0);
    let mut upper = lower.clone();
    for curve in &mut upper {
        match curve {
            Curve::Line { start, end } => {
                start[1] += 10.0;
                end[1] += 10.0;
            }
            Curve::Arc { center, .. } => center[1] += 10.0,
            Curve::Nurbs { .. } => panic!("the synthetic section has only lines and an arc"),
        }
    }
    let sections = [lower, upper];
    let automatic = loft(&sections, 1, true).unwrap();
    let kept = loft_leaving(&sections, 1, true, [LoftLeave::default(); 2], false).unwrap();
    let expected = 480.0 + 80.0 * PI;
    assert!((automatic.volume(1e-9).unwrap() - expected).abs() < 1e-4);
    assert_eq!(
        automatic.to_record().unwrap().0,
        kept.to_record().unwrap().0
    );
}

/// A loft at degree 1 between two 40 by 40 squares 20 apart, each with a circular hole of
/// radius 5 on the axis, is the block less the straight bore: 32000 - 500 pi. A circle has no
/// corner, so where each is drawn from (its reference direction) or which way round it runs
/// must not twist the bore; a top circle drawn from +y gave 30952.80 (found by SCX's truth
/// catalogue).
#[test]
fn a_loft_between_holed_squares_keeps_a_straight_bore_wherever_its_circles_start() {
    rig_fixes();
    let truth = 32000.0 - 500.0 * PI;
    let side = |z: f64| {
        polygon(&[
            [-20.0, -20.0, z],
            [20.0, -20.0, z],
            [20.0, 20.0, z],
            [-20.0, 20.0, z],
        ])
    };
    for (axis, reference) in [
        ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
        ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [-0.6, 0.8, 0.0]),
    ] {
        let mut bottom = side(0.0);
        bottom.push(circle([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], 5.0));
        let mut top = side(20.0);
        top.push(circle([0.0, 0.0, 20.0], axis, reference, 5.0));
        let b = loft(&[bottom, top], 1, true).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let v = b.volume(1e-9).unwrap();
        assert!(
            (v - truth).abs() <= 1e-6 * truth,
            "top circle about {axis:?} from {reference:?}: {v} against {truth}"
        );
    }
}

/// A ruled loft between two circles of radius R = 5 about the z axis, at z = -5 and z = 5, the
/// upper drawn from +y (a quarter turn on from the lower, drawn from +x). With
/// `align_circle_seams` false each circle keeps its start, so the point P at angle θ below is
/// joined straight to Q at θ + 90° above: a hyperboloid of one sheet. P and Q are square to each
/// other and both R from the axis, so at height fraction t the ruling's point is R√((1-t)² + t²)
/// from it, and the volume is ∫ π R² ((1-t)² + t²) · 10 dt over [0, 1] = 10 π R² · 2/3 =
/// 500π/3, its waist R/√2 at z = 0. The default, which starts the upper circle where the lower
/// one starts (tangency-labs/solidcraft#33724), gives the cylinder, 10 π R² = 250π.
#[test]
fn a_ruled_loft_between_circles_a_quarter_turn_apart_keeps_its_twist_when_asked() {
    use solidcore_ops::sweep::{loft_with, LoftOptions};
    rig_fixes();
    let lower = || {
        vec![circle(
            [0.0, 0.0, -5.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            5.0,
        )]
    };
    let upper = || {
        vec![circle(
            [0.0, 0.0, 5.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
            5.0,
        )]
    };
    let as_drawn = LoftOptions {
        align_circle_seams: false,
        ..LoftOptions::default()
    };
    let hyperboloid = 500.0 * PI / 3.0;
    let b = loft_with(&[lower(), upper()], 1, true, as_drawn).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let v = b.volume(1e-9).unwrap();
    assert!(
        (v - hyperboloid).abs() <= 1e-6 * hyperboloid,
        "the hyperboloid: {v} against {hyperboloid}"
    );
    let cylinder = 250.0 * PI;
    for b in [
        loft(&[lower(), upper()], 1, true).unwrap(),
        loft_with(&[lower(), upper()], 1, true, LoftOptions::default()).unwrap(),
        // sections matched on their turns: these are parallel, so the circles line up as before
        loft_with(
            &[lower(), upper()],
            1,
            true,
            LoftOptions {
                turns_matched: true,
                ..LoftOptions::default()
            },
        )
        .unwrap(),
    ] {
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let v = b.volume(1e-9).unwrap();
        assert!(
            (v - cylinder).abs() <= 1e-6 * cylinder,
            "the default lines the circles up: {v} against {cylinder}"
        );
    }
}

/// An L chain, (-1, 0) to (0, 0) to (0, -1) on the plane through the origin with x = X and
/// y = (0, `off`, 1) normalised, swept open along the straight spline through (0, 0, 0),
/// (0, 0, 5) and (0, 0, 10). The first leg, square to the path, sweeps a band of area 10; the
/// second runs along the path (exactly, or 1e-10 off), so its wall has no width. Both sweeps
/// returned the first leg's band alone, the second leg dropped with no word (found by SCX's
/// truth catalogue); now they refuse, naming the leg along the path. The first leg alone is
/// still the band.
#[test]
fn a_sheet_sweep_with_a_leg_along_its_path_is_refused() {
    rig_fixes();
    let path = vec![Curve::Nurbs {
        degree: 2,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 5.0, 1.0],
            [0.0, 0.0, 10.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    }];
    for off in [1e-10_f64, 0.0] {
        let n = (1.0 + off * off).sqrt();
        let at = |u: f64, v: f64| [u, v * off / n, v / n];
        let chain = vec![
            line(at(-1.0, 0.0), at(0.0, 0.0)),
            line(at(0.0, 0.0), at(0.0, -1.0)),
        ];
        let refused = |r: Result<(), Error>, how: &str| match r {
            Err(Error::Refused { reason, .. }) => {
                assert!(
                    reason.contains("runs along the path"),
                    "{how} off {off}: {reason}"
                );
            }
            other => panic!("{how} off {off}: the dropped leg must be refused, got {other:?}"),
        };
        refused(
            curve_sweep(&chain, &path, SweepFrame::Follow, false, Contract::Closed).map(|_| ()),
            "curve_sweep",
        );
        refused(
            sweep_placed(&chain, &path, SweepFrame::Follow, false).map(|_| ()),
            "sweep_placed",
        );
    }
    let leg = vec![line([-1.0, 0.0, 0.0], [0.0, 0.0, 0.0])];
    let (band, _) = curve_sweep(&leg, &path, SweepFrame::Follow, false, Contract::Closed).unwrap();
    assert!(band.check(CheckLevel::All).unwrap().is_valid());
    let area = band.area(1e-9).unwrap();
    assert!((area - 10.0).abs() <= 1e-6, "{area}");
}

/// The path up the y axis 10, a half turn of radius 5 about (5, 10), down x = 10 to y = 5 - d,
/// a quarter turn of radius 5 back to y = -d and along y = -d to x = -10: it comes back past its
/// start, `d` below it. Its length is `30 + d + 7.5 pi`.
fn back_loop(d: f64) -> Vec<Curve> {
    vec![
        line([0.0; 3], [0.0, 10.0, 0.0]),
        Curve::Arc {
            center: [5.0, 10.0, 0.0],
            axis: [0.0, 0.0, -1.0],
            reference: [-1.0, 0.0, 0.0],
            radius: 5.0,
            start: 0.0,
            end: PI,
        },
        line([10.0, 10.0, 0.0], [10.0, 5.0 - d, 0.0]),
        Curve::Arc {
            center: [5.0, 5.0 - d, 0.0],
            axis: [0.0, 0.0, -1.0],
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: 0.0,
            end: FRAC_PI_2,
        },
        line([5.0, -d, 0.0], [-10.0, -d, 0.0]),
    ]
}

/// A disc of radius `r` at the origin swept along [`back_loop`] `d = 1.1 r`, capped. Square to
/// the path the disc stays at y = 0, `d - r` clear of the returning tube, and the solid is the
/// tube, `pi r^2 L`. Leaning 60 degrees (its normal (sin 60, cos 60, 0)) its point
/// `r (cos 60, -sin 60, 0)` lies at y = -0.866 r, within `r` of the returning tube's axis: the
/// start cap lies inside the tube and the walls cross, though the solid built passed its check
/// (found by SCX's truth catalogue). Both sweeps refuse it now.
#[test]
fn a_leaning_disc_swept_into_its_own_return_is_refused() {
    rig_fixes();
    for r in [0.5, 1.0] {
        let d = 1.1 * r;
        let path = back_loop(d);
        let square = vec![circle([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], r)];
        let (tube, _) =
            curve_sweep(&square, &path, SweepFrame::Follow, true, Contract::Closed).unwrap();
        let truth = PI * r * r * (30.0 + d + 7.5 * PI);
        let v = tube.volume(1e-9).unwrap();
        assert!(
            (v - truth).abs() <= 1e-6 * truth,
            "r {r}: {v} against {truth}"
        );
        // sin 60 and cos 60
        let (s, c) = (0.866_025_403_784_438_6, 0.5);
        let leaning = vec![circle([0.0; 3], [s, c, 0.0], [0.0, 0.0, 1.0], r)];
        let refused = |got: Result<(), Error>, how: &str| match got {
            Err(Error::Refused { operation, reason }) => {
                assert_eq!(operation, "sweep", "{how} r {r}");
                assert!(reason.contains("runs into itself"), "{how} r {r}: {reason}");
            }
            other => panic!("{how} r {r}: the crossing sweep must be refused, got {other:?}"),
        };
        refused(
            curve_sweep(&leaning, &path, SweepFrame::Follow, true, Contract::Closed).map(|_| ()),
            "curve_sweep",
        );
        refused(
            sweep_placed(&leaning, &path, SweepFrame::Follow, true).map(|_| ()),
            "sweep_placed",
        );
    }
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
    LoftEnd::Square {
        weight,
        order: 1,
        by_control_points: false,
    }
}

/// The valid solid `loft_with_ends` makes of `sections`.
fn lofted(sections: &[Vec<Curve>], ends: [LoftEnd; 2]) -> Body {
    rig_fixes();
    let b = loft_with_ends(sections, true, ends, false).unwrap();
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

/// A loft square at both ends between circles of two radii has a crease of a few degrees along
/// each of its circles' quarter points: the points between them leave faster. A plate across it is
/// cut by it and joined to it all the same, and the join is larger than the cut by the loft.
#[test]
fn a_loft_square_at_both_ends_between_two_circles_cuts_and_joins_a_plate() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let ring = |z: f64, r: f64| vec![circle([0.0, 0.0, z], Z, [1.0, 0.0, 0.0], r)];
    for [low, high, height] in [
        [2.0, 4.5, 3.0],
        [2.0, 6.0, 5.5],
        [3.0, 1.0, 3.0],
        [4.0, 1.5, 3.0],
    ] {
        let loft = || lofted(&[ring(0.0, low), ring(height, high)], [square_end(1.0); 2]);
        let plate = || make_box([-30.0, -30.0, 1.0], [60.0, 60.0, 1.6]).unwrap();
        let volume = |op| {
            let made = boolean(plate(), loft(), op).unwrap().unwrap();
            let report = made.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{low} to {high}: {}", report.text);
            made.volume(1e-8).unwrap()
        };
        let (cut, join) = (volume(BooleanOp::Subtract), volume(BooleanOp::Union));
        let own = loft().volume(1e-8).unwrap();
        assert!(
            (join - cut - own).abs() < 1e-4,
            "{low} to {high}: {join} - {cut} is not {own}"
        );
    }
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

/// A circle of radius 2 (z = 0) lofted to one of radius 4.5 (z = 3) on its axis with square ends
/// is round (tangency-labs/solidcraft#38055): every point leaves at the speed
/// c = sqrt(2.5^2 + 3^2) = sqrt(15.25), and the wall is one meridian turned about the axis. Each
/// coordinate of it is one Hermite interpolant, so with S(t) the one from 0 to 1 with no slope
/// at a square end, r = 2 + 2.5 S and z = c (t - S) + 3 S. The volume is
///
/// ```text
/// pi int r^2 dz = pi ((3 - c) int r^2 dS + c int r^2 dt)
///               = pi (3 * 133/12 + c (int r^2 dt - 133/12)),  int r^2 dS = (4.5^3 - 2^3) / 7.5
/// ```
///
/// - both ends G1, S = 3 t^2 - 2 t^3, int r^2 dt = 4 + 10/2 + 6.25 * 13/35: the bracket is 5/21,
///   107.378982 mm^3;
/// - the first end alone, S = t^2, int r^2 dt = 4 + 10/3 + 6.25/5: -5/2;
/// - the last end alone, S = 2 t - t^2, int r^2 dt = 4 + 10 * 2/3 + 6.25 * 8/15: 35/12;
/// - both ends G2, S the cubic spline 9/2 t^3 - 27/2 (t - 1/3)+^3 + 27/2 (t - 2/3)+^3,
///   int r^2 dt = 4 + 10/2 + 6.25 * 1021/2520: 905/2016.
///
/// By control points, both ends G1 gave 107.528526 mm^3.
#[test]
fn a_loft_with_square_ends_between_coaxial_circles_is_round() {
    let ring = |z: f64, r: f64| vec![circle([0.0, 0.0, z], Z, [1.0, 0.0, 0.0], r)];
    let sections = [ring(0.0, 2.0), ring(3.0, 4.5)];
    let end = |order: usize, by_control_points: bool| LoftEnd::Square {
        weight: 1.0,
        order,
        by_control_points,
    };
    let volume = |ends| lofted(&sections, ends).volume(1e-9).unwrap();
    let c = 15.25_f64.sqrt();
    for (ends, bracket) in [
        ([end(1, false), end(1, false)], 5.0 / 21.0),
        ([end(1, false), LoftEnd::Free], -2.5),
        ([LoftEnd::Free, end(1, false)], 35.0 / 12.0),
        ([end(2, false), end(2, false)], 905.0 / 2016.0),
    ] {
        let (got, want) = (volume(ends), PI * (33.25 + c * bracket));
        assert!(rel(got, want) < 1e-8, "{ends:?}: {got} for {want}");
    }
    let before = volume([end(1, true), end(1, true)]);
    assert!((before - 107.528_526).abs() < 1e-5, "{before}");
}

/// A square end that fixes more derivatives (G2 and G3, #20545): where the straight way from
/// each point to the next section is square to the planes, it leaves at the straight way's speed
/// with no bend and no change of bend, so it meets every condition, and the interpolant of each
/// row is unique in its spline space, which holds the straight line. Two stacked squares make
/// the box and three stacked circles the cylinder, as with a tangent alone, at every order.
#[test]
fn a_loft_square_end_of_order_two_or_three_keeps_the_straight_loft() {
    let order = |weight: f64, order: usize| LoftEnd::Square {
        weight,
        order,
        by_control_points: false,
    };
    let sections = [square(0.0, 0.0, 10.0, 0.0), square(0.0, 0.0, 10.0, 7.0)];
    let ring = |z: f64| vec![circle([0.0, 0.0, z], Z, [1.0, 0.0, 0.0], 5.0)];
    let rings = [ring(0.0), ring(5.0), ring(12.0)];
    for ends in [
        [order(1.0, 2), order(1.0, 2)],
        [order(1.0, 3), order(1.0, 3)],
        [order(1.0, 2), LoftEnd::Free],
        [order(1.0, 1), order(1.0, 3)],
        [LoftEnd::Free, order(1.0, 3)],
    ] {
        let b = lofted(&sections, ends);
        assert!(rel(b.volume(1e-8).unwrap(), 700.0) < 1e-9, "{ends:?}");
        assert_eq!(faces(&b), 6);
        let b = lofted(&rings, ends);
        assert!(
            rel(b.volume(1e-8).unwrap(), 25.0 * PI * 12.0) < 1e-9,
            "{ends:?}"
        );
    }
    // Between a small and a large square the walls leave and arrive square at every order,
    // each order a valid solid of its own volume.
    let centred = |half: f64, z: f64| square(-half, -half, 2.0 * half, z);
    let flare = [centred(5.0, 0.0), centred(10.0, 12.0)];
    let volumes: Vec<f64> = (1..=3)
        .map(|o| lofted(&flare, [order(1.0, o); 2]).volume(1e-8).unwrap())
        .collect();
    assert!(
        volumes.windows(2).all(|w| (w[0] - w[1]).abs() > 1e-6),
        "{volumes:?}"
    );
}

/// `loft_sheet_with_ends` is `loft_with_ends`'s skin without its caps (#20545): between two
/// squares of side 10 stacked 7 apart, square ends of any order keep the four straight walls
/// (area 4 x 10 x 7 = 280, the skin's spline space holds the straight rows), each traced to its
/// side in both sections; between a small and a large square each order gives a sheet of its
/// own, the walls of the solid `loft_with_ends` makes. It refuses what `loft_with_ends` refuses.
#[test]
fn a_loft_sheet_with_square_ends_is_the_loft_s_skin() {
    rig_fixes();
    let order = |weight: f64, order: usize| LoftEnd::Square {
        weight,
        order,
        by_control_points: false,
    };
    let stacked = [square(0.0, 0.0, 10.0, 0.0), square(0.0, 0.0, 10.0, 7.0)];
    for ends in [
        [order(1.0, 1), LoftEnd::Free],
        [order(1.0, 2), order(1.0, 2)],
        [LoftEnd::Free, order(0.5, 3)],
    ] {
        let (b, sources) = loft_sheet_with_ends(&stacked, ends, false).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{ends:?}");
        assert!(rel(b.area(1e-8).unwrap(), 280.0) < 1e-9, "{ends:?}");
        let mut sides: Vec<Vec<usize>> = sources.expect("traced");
        sides.sort();
        assert_eq!(
            sides,
            [vec![0, 4], vec![1, 5], vec![2, 6], vec![3, 7]],
            "{ends:?}"
        );
    }
    let centred = |half: f64, z: f64| square(-half, -half, 2.0 * half, z);
    let flare = [centred(5.0, 0.0), centred(10.0, 12.0)];
    let mut areas = Vec::new();
    for o in 1..=3 {
        let (sheet, _) = loft_sheet_with_ends(&flare, [order(1.0, o); 2], false).unwrap();
        let solid = lofted(&flare, [order(1.0, o); 2]);
        let caps = 10.0 * 10.0 + 20.0 * 20.0;
        let area = sheet.area(1e-9).unwrap();
        assert!(
            rel(area + caps, solid.area(1e-9).unwrap()) < 1e-7,
            "order {o}"
        );
        areas.push(area);
    }
    assert!(
        areas.windows(2).all(|w| (w[0] - w[1]).abs() > 1e-6),
        "{areas:?}"
    );
    assert!(matches!(
        loft_sheet_with_ends(&stacked, [LoftEnd::Free; 2], false),
        Err(Error::Argument)
    ));
    for bad in [
        order(0.0, 1),
        order(f64::NAN, 2),
        order(1.0, 0),
        order(1.0, 4),
    ] {
        assert!(matches!(
            loft_sheet_with_ends(&stacked, [bad, LoftEnd::Free], false),
            Err(Error::Argument)
        ));
    }
}

/// Square ends on open planar curved sections (tangency-labs/solidcore#3738):
/// - two stacked quarter-circle arcs keep the exact quarter-cylinder area `(pi / 2) * r * h` and
///   exact sheet topology (1 shell, 1 face, 4 edges, 4 vertices) at orders 1 to 3;
/// - an open cubic spline on z = 0 lofted to an open arc on z = 50 builds at G1, G2 and G3 and
///   leaves/arrives strictly along +z (square to its plane), with vanishing higher cross-section
///   derivatives at G2 and G3;
/// - a tilted 160-degree rational arc lying entirely in z > 0 whose middle control point dips
///   below z = 0 still sends the z = 0 square end in +z (toward the curve's arc-length centroid,
///   not its control polygon mean);
/// - non-planar open curves, straight-line sections (spanning no unique plane), coplanar open
///   arcs (no side to leave to), and drafted ends on open arcs are refused.
#[test]
fn an_open_planar_loft_sheet_with_square_ends_leaves_square_to_its_planes() {
    use solidcore_ops::eval_surface::ExactSurface;

    rig_fixes();
    let sq = |weight: f64, order: usize| LoftEnd::Square {
        weight,
        order,
        by_control_points: false,
    };
    let quarter = |z: f64| {
        vec![Curve::Arc {
            center: [0.0, 0.0, z],
            axis: Z,
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: 0.0,
            end: FRAC_PI_2,
        }]
    };
    let stacked = [quarter(0.0), quarter(7.0)];
    let want_area = FRAC_PI_2 * 5.0 * 7.0;
    for ends in [
        [sq(1.0, 1), LoftEnd::Free],
        [LoftEnd::Free, sq(1.0, 1)],
        [sq(1.0, 2), sq(1.0, 2)],
        [sq(1.0, 3), LoftEnd::Free],
    ] {
        let (b, sources) = loft_sheet_with_ends(&stacked, ends, false).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{ends:?}");
        assert!(rel(b.area(1e-8).unwrap(), want_area) < 1e-9, "{ends:?}");
        let (rec, _) = b.to_record().unwrap();
        assert_eq!(
            (
                rec.shells.len(),
                rec.faces.len(),
                rec.edges.len(),
                rec.vertices.len()
            ),
            (1, 1, 4, 4),
            "{ends:?}"
        );
        assert_eq!(sources, Some(vec![vec![0, 1]]), "{ends:?}");
    }

    // Open cubic spline on z = 0 lofted to a 1.7 rad (> pi/2) circular arc on z = 50.
    // Because the arc exceeds a quarter turn, its NURBS form has two rational quadratic spans
    // joined at a G1 double knot, so the sheet splits into 2 faces sharing 1 interior ruling edge
    // (1 shell, 2 faces, 7 edges, 6 vertices), both traced to curves [0, 1].
    let spline_z0 = vec![Curve::Nurbs {
        degree: 3,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [15.0, 8.0, 0.0, 1.0],
            [30.0, -4.0, 0.0, 1.0],
            [40.0, 5.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    }];
    let arc_z50 = vec![Curve::Arc {
        center: [20.0, -10.0, 50.0],
        axis: Z,
        reference: [1.0, 0.0, 0.0],
        radius: 25.0,
        start: 0.7,
        end: 2.4,
    }];
    let pair = [spline_z0.clone(), arc_z50.clone()];
    for (ends, check_start_order, check_end_order) in [
        ([sq(1.0, 1), LoftEnd::Free], Some(1usize), None),
        ([LoftEnd::Free, sq(1.0, 1)], None, Some(1usize)),
        ([sq(1.0, 1), sq(1.0, 1)], Some(1), Some(1)),
        ([sq(1.0, 2), LoftEnd::Free], Some(2), None),
        ([LoftEnd::Free, sq(1.0, 2)], None, Some(2)),
        ([sq(1.0, 3), LoftEnd::Free], Some(3), None),
        ([LoftEnd::Free, sq(1.0, 3)], None, Some(3)),
    ] {
        let (b, sources) = loft_sheet_with_ends(&pair, ends, false).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{ends:?}");
        let (rec, _) = b.to_record().unwrap();
        assert_eq!(
            (
                rec.shells.len(),
                rec.faces.len(),
                rec.edges.len(),
                rec.vertices.len()
            ),
            (1, 2, 7, 6),
            "{ends:?}"
        );
        assert_eq!(sources, Some(vec![vec![0, 1], vec![0, 1]]), "{ends:?}");
        for wall in &rec.faces {
            let surface = ExactSurface::new(&wall.surface).unwrap();
            let [[u0, u1], [v0, v1]] = wall.domain;
            for step in 0..=4 {
                let v = v0 + (v1 - v0) * f64::from(step) / 4.0;
                if let Some(order) = check_start_order {
                    let [du, duu, duuu] = surface
                        .spline_line_derivatives([u0, v], [1.0, 0.0])
                        .unwrap();
                    assert!(du.z > 0.0, "{ends:?} step {step}: {du:?}");
                    assert!(
                        du.x.hypot(du.y) <= 1e-9 * du.z,
                        "{ends:?} step {step}: {du:?}"
                    );
                    if order >= 2 {
                        assert!(
                            duu.x.hypot(duu.y).hypot(duu.z) <= 1e-8 * du.z,
                            "{ends:?} step {step}: {duu:?}"
                        );
                    }
                    if order >= 3 {
                        assert!(
                            duuu.x.hypot(duuu.y).hypot(duuu.z) <= 1e-7 * du.z,
                            "{ends:?} step {step}: {duuu:?}"
                        );
                    }
                }
                if let Some(order) = check_end_order {
                    let [du, duu, duuu] = surface
                        .spline_line_derivatives([u1, v], [1.0, 0.0])
                        .unwrap();
                    assert!(du.z > 0.0, "{ends:?} step {step}: {du:?}");
                    assert!(
                        du.x.hypot(du.y) <= 1e-9 * du.z,
                        "{ends:?} step {step}: {du:?}"
                    );
                    if order >= 2 {
                        assert!(
                            duu.x.hypot(duu.y).hypot(duu.z) <= 1e-8 * du.z,
                            "{ends:?} step {step}: {duu:?}"
                        );
                    }
                    if order >= 3 {
                        assert!(
                            duuu.x.hypot(duuu.y).hypot(duuu.z) <= 1e-7 * du.z,
                            "{ends:?} step {step}: {duuu:?}"
                        );
                    }
                }
            }
        }
    }

    // Two open planar splines (spline + spline) on parallel planes also build with G1.
    let spline_z50 = vec![Curve::Nurbs {
        degree: 3,
        points: vec![
            [0.0, 3.0, 50.0, 1.0],
            [14.0, 12.0, 50.0, 1.0],
            [28.0, 1.0, 50.0, 1.0],
            [40.0, 7.0, 50.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    }];
    let (spline_pair, spline_sources) =
        loft_sheet_with_ends(&[spline_z0, spline_z50], [sq(1.0, 1), LoftEnd::Free], false).unwrap();
    assert!(spline_pair.check(CheckLevel::All).unwrap().is_valid());
    let (srec, _) = spline_pair.to_record().unwrap();
    assert_eq!(
        (
            srec.shells.len(),
            srec.faces.len(),
            srec.edges.len(),
            srec.vertices.len()
        ),
        (1, 1, 4, 4)
    );
    assert_eq!(spline_sources, Some(vec![vec![0, 1]]));

    // Wide 160-degree rational arc on a 45-degree plane (z = x): every point of the arc lies in
    // z >= 11 - 10 / sqrt(2) > 3.9, while its middle control point sits at z < -29 (so the
    // control-polygon mean lies at z < 0). The square end at z = 0 must still leave in +z.
    let half = 80.0_f64.to_radians();
    let (cos_h, sin_h) = (det::cos(half), det::sin(half));
    let inv_sqrt2 = std::f64::consts::FRAC_1_SQRT_2;
    let r = 10.0;
    let c = 11.0;
    let p_end_x = c - r * cos_h * inv_sqrt2;
    let p_apex_x = c - (r / cos_h) * inv_sqrt2;
    assert!(p_apex_x < -20.0 && (2.0 * p_end_x + p_apex_x) / 3.0 < 0.0);
    let tilted_wide_arc = vec![Curve::Nurbs {
        degree: 2,
        points: vec![
            [p_end_x, r * sin_h, p_end_x, 1.0],
            [p_apex_x, 0.0, p_apex_x, cos_h],
            [p_end_x, -r * sin_h, p_end_x, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    }];
    let (tilted, _) = loft_sheet_with_ends(
        &[quarter(0.0), tilted_wide_arc],
        [sq(1.0, 1), LoftEnd::Free],
        false,
    )
    .unwrap();
    assert!(tilted.check(CheckLevel::All).unwrap().is_valid());
    let (rec, _) = tilted.to_record().unwrap();
    assert_eq!(
        (
            rec.shells.len(),
            rec.faces.len(),
            rec.edges.len(),
            rec.vertices.len()
        ),
        (1, 1, 4, 4)
    );
    let surf = ExactSurface::new(&rec.faces[0].surface).unwrap();
    let [[u0, _], [v0, v1]] = rec.faces[0].domain;
    for step in 0..=4 {
        let v = v0 + (v1 - v0) * f64::from(step) / 4.0;
        let (_, du, _) = surf.derivs(u0, v).unwrap();
        assert!(
            du.z > 0.0 && du.x.hypot(du.y) <= 1e-9 * du.z,
            "tilted wide arc must leave z = 0 in +z at step {step}: {du:?}"
        );
    }

    // Refusals: straight line (no unique plane), non-planar 3D spline, coplanar open arcs (no
    // side to leave to), and a drafted end on open arcs (needs a closed section).
    let refusal_reason = |res: solidcore_ops::Result<_>| match res {
        Err(Error::Refused { reason, .. }) => reason,
        other => panic!("expected Error::Refused, got {other:?}"),
    };
    let straight = vec![line([0.0, 0.0, 0.0], [40.0, 0.0, 0.0])];
    assert_eq!(
        refusal_reason(loft_sheet_with_ends(
            &[straight, arc_z50.clone()],
            [sq(1.0, 1), LoftEnd::Free],
            false
        )),
        "an end square to its section needs planar sections"
    );
    let non_planar = vec![Curve::Nurbs {
        degree: 3,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [15.0, 8.0, 3.0, 1.0],
            [30.0, -4.0, -2.0, 1.0],
            [40.0, 5.0, 4.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    }];
    assert_eq!(
        refusal_reason(loft_sheet_with_ends(
            &[non_planar, arc_z50],
            [sq(1.0, 1), LoftEnd::Free],
            false
        )),
        "an end square to its section needs planar sections"
    );
    let shifted_arc_z0 = vec![Curve::Arc {
        center: [20.0, 0.0, 0.0],
        axis: Z,
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start: 0.0,
        end: FRAC_PI_2,
    }];
    assert_eq!(
        refusal_reason(loft_sheet_with_ends(
            &[quarter(0.0), shifted_arc_z0],
            [sq(1.0, 1), LoftEnd::Free],
            false
        )),
        "the next section's centre lies in the end section's plane: no side to leave to"
    );
    let drafted = LoftEnd::Drafted {
        angle: 0.1,
        weight: 1.0,
        order: 1,
    };
    assert_eq!(
        refusal_reason(loft_sheet_with_ends(
            &stacked,
            [drafted, LoftEnd::Free],
            false
        )),
        "a drafted end needs a closed section"
    );
}

/// What `loft_with_ends` refuses: no square end, a weight that is not a number above 0, and an
/// end with no side to leave to (the next section in the end section's own plane).
#[test]
fn a_loft_s_hostile_ends_are_refused() {
    rig_fixes();
    let stacked = [square(0.0, 0.0, 10.0, 0.0), square(0.0, 0.0, 10.0, 7.0)];
    let refused =
        |sections: &[Vec<Curve>], ends| loft_with_ends(sections, true, ends, false).is_err();
    assert!(matches!(
        loft_with_ends(&stacked, true, [LoftEnd::Free; 2], false),
        Err(Error::Argument)
    ));
    for weight in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            loft_with_ends(&stacked, true, [square_end(weight), LoftEnd::Free], false),
            Err(Error::Argument)
        ));
        assert!(refused(&stacked, [LoftEnd::Free, square_end(weight)]));
    }
    assert!(refused(&stacked[..1], [square_end(1.0); 2]));
    // An order outside 1 to 3.
    for order in [0, 4, usize::MAX] {
        assert!(matches!(
            loft_with_ends(
                &stacked,
                true,
                [
                    LoftEnd::Square {
                        weight: 1.0,
                        order,
                        by_control_points: false
                    },
                    LoftEnd::Free
                ],
                false
            ),
            Err(Error::Argument)
        ));
    }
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

/// #15860: the rows of a loft to a point are placed by the distances between their centres and
/// the apex. Two squares centred on the z axis at heights 0 and 10 (their corners' mean), apex at
/// z 30: the lengths 10 and 20 give 0, 1/3, 1. A row centred off the axis counts its slanted
/// distance: centres (0, 0, 0), (3, 0, 4), apex (3, 0, 9) give lengths 5 and 5, so 0, 1/2, 1.
/// No row, an empty row, an apex at the last centre (a zero length) and a non-finite coordinate
/// are refused.
/// Rows far from the origin keep their spacing (#34991 review): two rows of 8192 points at
/// z = M + d and M + 2 d and the apex at M + 3 d, with M = 2^29 mm and d = 2^-12 mm, are evenly
/// spaced, so 0, 1/2, 1. A centre summed in world coordinates rounds the first row to M + d/2
/// and gives about 0, 0.6, 1.
#[test]
fn loft_rows_far_from_the_origin_keep_their_spacing() {
    let m = 536_870_912.0;
    let d = 1.0 / 4096.0;
    let row = |z: f64| vec![[0.0, 0.0, z]; 8192];
    let params = loft_row_params(&[row(m + d), row(m + 2.0 * d)], [0.0, 0.0, m + 3.0 * d]).unwrap();
    assert_eq!(params, vec![0.0, 0.5, 1.0]);
}

/// Rows whose distances differ only in their last bits are refused, not given one parameter
/// twice (#34991 review): single points at z = 0, 0.8249422188897616 and 0.8249422188897617 and
/// the apex at z = 1.5449414806032167 are strictly apart, but both inner rows divide to
/// 0.5339634084830618.
#[test]
fn loft_rows_that_round_to_one_parameter_are_refused() {
    let row = |z: f64| vec![[0.0, 0.0, z]];
    let params = loft_row_params(
        &[
            row(0.0),
            row(0.824_942_218_889_761_6),
            row(0.824_942_218_889_761_7),
        ],
        [0.0, 0.0, 1.544_941_480_603_216_7],
    );
    assert!(params.is_err(), "{params:?}");
}

#[test]
fn loft_rows_are_spaced_by_the_distances_between_their_centres() {
    let square = |c: [f64; 3], h: f64| -> Vec<[f64; 3]> {
        [(-h, -h), (h, -h), (h, h), (-h, h)]
            .iter()
            .map(|&(x, y)| [c[0] + x, c[1] + y, c[2]])
            .collect()
    };
    let near = |got: &[f64], want: &[f64]| {
        got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1e-15)
    };
    let cone = loft_row_params(
        &[square([0.0; 3], 15.0), square([0.0, 0.0, 10.0], 10.0)],
        [0.0, 0.0, 30.0],
    )
    .unwrap();
    assert!(near(&cone, &[0.0, 1.0 / 3.0, 1.0]), "{cone:?}");
    let slant = loft_row_params(
        &[square([0.0; 3], 4.0), square([3.0, 0.0, 4.0], 2.0)],
        [3.0, 0.0, 9.0],
    )
    .unwrap();
    assert!(near(&slant, &[0.0, 0.5, 1.0]), "{slant:?}");
    let refused = |rows: &[Vec<[f64; 3]>], apex: [f64; 3]| {
        loft_row_params(rows, apex).err() == Some(Error::Argument)
    };
    assert!(refused(&[], [0.0, 0.0, 1.0]), "no row");
    assert!(
        refused(&[square([0.0; 3], 1.0), vec![]], [0.0, 0.0, 1.0]),
        "an empty row"
    );
    assert!(
        refused(
            &[square([0.0; 3], 1.0), square([0.0, 0.0, 5.0], 1.0)],
            [0.0, 0.0, 5.0]
        ),
        "apex at the last centre"
    );
    assert!(
        refused(&[square([0.0; 3], 1.0)], [0.0, 0.0, f64::NAN]),
        "non-finite apex"
    );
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

/// A loft from a face to a section that shares a straight line with it, as lofting from the top
/// of a block to a sketch on its back face, whose top edge lies on the block's top edge
/// (tangency-labs/solidcore#3676). The wall paired between the two segments on that line runs
/// from one segment to the other along the line itself: it has no area. The skin built it as a
/// face whose normal is zero everywhere, which the check refused ("the binormal stays zero after
/// every step-off") and a boolean with the loft failed on ("`Vec3::angle_between`: invalid input:
/// zero-length vector").
///
/// The loft is the solid the other walls and the two sections bound, which meet along the line.
/// Its volume is the closed form of the ruled solid, by the divergence theorem over its bilinear
/// walls and planar caps (the wall of no area adds nothing). The top is x in [0, 10], y in
/// [0, 6] at z = 10; the back section spans x in [from, to], z in [0, 10] at y = 0, so both
/// share the line y = 0, z = 10. Each loft has five faces (the two sections, the slanted wall and
/// the two ends) and one shell; each of the two edges on the line is split where the other ends:
/// - from -1 to 10: 315; from 1 to 10: 285 (one end shared: ten edges, seven vertices);
/// - from 1 to 9: 270 (no end shared: eleven edges, eight vertices).
///
/// Two segments on the line of the same length (from -1 to 9, or the same edge) are
/// `a_loft_between_sections_that_share_a_side_has_no_wall_on_it`'s.
///
/// Joined to the block it was lofted from (x from the smaller of `from` and 0 to 10, y in
/// [0, 6], z in [0, 10]), whose top and back faces carry the two sections, the loft lies inside
/// the block (each wall is a bilinear patch in the hull of its corners, which the block holds),
/// so the union is the block: six faces, twelve edges, eight vertices, its volume.
///
/// A shape like the report's has five corners on top, one of them 0.01 off the shared line, and a
/// back section from x = -0.4 whose left edge has a corner 0.01 below its top: six faces (four
/// walls), thirteen edges, nine vertices and 14763083/60000, the same closed form.
#[test]
fn a_loft_between_sections_that_share_a_line_has_no_wall_on_it() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    rig_fixes();
    let top = polygon(&[
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 6.0, 10.0],
        [0.0, 6.0, 10.0],
    ]);
    let well_made = |b: &Body, case: &str, counts: [usize; 3], volume: f64| {
        assert_eq!(b.counts().unwrap(), counts, "{case}");
        assert_eq!(b.to_record().unwrap().0.shells.len(), 1, "{case}");
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {}", report.text);
        assert!(rel(b.volume(1e-8).unwrap(), volume) < 1e-9, "{case}");
    };
    for (from, to, volume, counts) in [
        (-1.0, 10.0, 315.0, [5, 10, 7]),
        (1.0, 10.0, 285.0, [5, 10, 7]),
        (1.0, 9.0, 270.0, [5, 11, 8]),
    ] {
        let case = format!("back from x = {from} to {to}");
        let back = polygon(&[
            [from, 0.0, 10.0],
            [to, 0.0, 10.0],
            [to, 0.0, 0.0],
            [from, 0.0, 0.0],
        ]);
        let b = loft(&[top.clone(), back], 1, true).unwrap_or_else(|e| panic!("{case}: {e}"));
        well_made(&b, &case, counts, volume);
        let x0 = f64::min(from, 0.0);
        let block = make_box([x0, 0.0, 0.0], [10.0 - x0, 6.0, 10.0]).unwrap();
        let joined = boolean(block, b, BooleanOp::Union)
            .unwrap_or_else(|e| panic!("{case}, joined: {e}"))
            .unwrap_or_else(|| panic!("{case}, joined: nothing"));
        well_made(
            &joined,
            &format!("{case}, joined"),
            [6, 12, 8],
            (10.0 - x0) * 60.0,
        );
    }
    let top = polygon(&[
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 6.0, 10.0],
        [6.0, 6.0, 10.0],
        [0.0, 0.01, 10.0],
    ]);
    let back = polygon(&[
        [-0.4, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 0.0, 0.0],
        [-0.4, 0.0, 0.0],
        [-0.4, 0.0, 9.99],
    ]);
    let b = loft(&[top, back], 1, true).unwrap_or_else(|e| panic!("five corners: {e}"));
    well_made(&b, "five corners", [6, 13, 9], 14_763_083.0 / 60_000.0);
}

/// Two sections standing on one line, the shorter base inside the longer one
/// (tangency-labs/solidcraft#40869). The wall between the bases has no area and is left out, and
/// the longer base is split where the shorter one ends, so the caps meet along the line. In these
/// cases a corner on the line comes out of the skin one unit in the last place beside it, where
/// the stitch did not look for the base to split: "the result is not a closed solid".
///
/// Volumes by the divergence theorem over the ruled walls (the caps' planes hold the origin and
/// add nothing): triangles 8 high on bases of 10 and 8, 96; with one end shared, 304/3; trapezoids
/// 8 high with a top of 2, 416/3. Half discs of radius `R` = 5 and `r` = 4 about one centre: at
/// `u` of the way and angle `t` the wall's integrand is `R r (R - u (R - r)) sin t`, so the volume
/// is 1/3 * 20 * 9/2 * 2 = 60. The faces are the two caps and the walls that have an area.
#[test]
fn a_loft_between_sections_of_two_lengths_on_one_line_closes() {
    rig_fixes();
    let flat = |pts: &[[f64; 2]]| -> Vec<Curve> {
        polygon(&pts.iter().map(|p| [p[0], p[1], 0.0]).collect::<Vec<_>>())
    };
    let up = |pts: &[[f64; 2]]| -> Vec<Curve> {
        polygon(&pts.iter().map(|p| [p[0], 0.0, p[1]]).collect::<Vec<_>>())
    };
    let half = |axis: [f64; 3], radius: f64| {
        vec![
            line([-radius, 0.0, 0.0], [radius, 0.0, 0.0]),
            Curve::Arc {
                center: [0.0; 3],
                axis,
                reference: [1.0, 0.0, 0.0],
                radius,
                start: 0.0,
                end: PI,
            },
        ]
    };
    let ten = [[-5.0, 0.0], [5.0, 0.0], [0.0, 8.0]];
    let top_ten = [[-5.0, 0.0], [5.0, 0.0], [1.0, 8.0], [-1.0, 8.0]];
    let top_eight = [[-4.0, 0.0], [4.0, 0.0], [1.0, 8.0], [-1.0, 8.0]];
    for (case, first, second, count, volume) in [
        (
            "triangles",
            flat(&ten),
            up(&[[-4.0, 0.0], [4.0, 0.0], [0.0, 8.0]]),
            4,
            96.0,
        ),
        (
            "triangles sharing an end",
            flat(&ten),
            up(&[[-4.0, 0.0], [5.0, 0.0], [0.0, 8.0]]),
            4,
            304.0 / 3.0,
        ),
        ("trapezoids", flat(&top_ten), up(&top_eight), 5, 416.0 / 3.0),
        (
            "half discs",
            half(Z, 5.0),
            half([0.0, -1.0, 0.0], 4.0),
            3,
            60.0,
        ),
    ] {
        for sections in [
            [first.clone(), second.clone()],
            [second.clone(), first.clone()],
        ] {
            let leaves = [LoftLeave::default(); 2];
            let b = loft_leaving(&sections, 1, true, leaves, false)
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(faces(&b), count, "{case}");
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {}", report.text);
            assert!(rel(b.volume(1e-8).unwrap(), volume) < 1e-9, "{case}");
        }
    }
}

/// Lofts between sections on planes that meet in the x axis, a side of each on that axis
/// (tangency-labs/solidcraft#25582). The wall between those sides has no area and is not made; the
/// caps meet along the axis. Where a side is as long as its partner, or their middles differ, no
/// face can be made there, and the loft failed with a bare status 1001; only two sections of
/// lines with flat walls took another way.
///
/// Volumes: two equal sections of height `h(x)` over the axis, turned by `a`, hold a triangle of
/// `h^2 sin a / 2` at every x. So two half discs of radius 5 hold `250/3 sin a`, and a 20 by 10
/// rectangle with one corner rounded by 3 holds `(1700 + 147 + 63 pi / 2 + 18) / 2` at 90 degrees.
/// The others are the ruled solid's by the divergence theorem (the caps' planes hold the origin and
/// add nothing): the quadrilateral 10 and 6 high to its mirror image 940/3, triangles of different
/// width whose bases are not centred on each other 70, half discs of 5 and 4 whose centres are 1
/// apart 60. Three equal squares at 0, 45 and 90 degrees are 10 wide, and in between a quadratic
/// through (1, 0), (1, 1)/sqrt 2 and (0, 1), whose sector is (4 sqrt 2 - 1)/6: 1000 times that.
#[test]
fn a_loft_between_sections_that_share_a_side_has_no_wall_on_it() {
    rig_fixes();
    let turned = |p: [f64; 2], a: f64| [p[0], p[1] * det::cos(a), p[1] * det::sin(a)];
    let lines = |pts: &[[f64; 2]], a: f64| -> Vec<Curve> {
        polygon(&pts.iter().map(|&p| turned(p, a)).collect::<Vec<_>>())
    };
    let half = |x: f64, radius: f64, a: f64| {
        vec![
            line([x - radius, 0.0, 0.0], [x + radius, 0.0, 0.0]),
            Curve::Arc {
                center: [x, 0.0, 0.0],
                axis: [0.0, -det::sin(a), det::cos(a)],
                reference: [1.0, 0.0, 0.0],
                radius,
                start: 0.0,
                end: PI,
            },
        ]
    };
    let rounded = |a: f64| {
        let side = |p, q| line(turned(p, a), turned(q, a));
        vec![
            side([-10.0, 0.0], [10.0, 0.0]),
            side([10.0, 0.0], [10.0, 7.0]),
            Curve::Arc {
                center: turned([7.0, 7.0], a),
                axis: [0.0, -det::sin(a), det::cos(a)],
                reference: [1.0, 0.0, 0.0],
                radius: 3.0,
                start: 0.0,
                end: FRAC_PI_2,
            },
            side([7.0, 10.0], [-10.0, 10.0]),
            side([-10.0, 10.0], [-10.0, 0.0]),
        ]
    };
    let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let (left, right) = (
        [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 6.0]],
        [[0.0, 0.0], [10.0, 0.0], [10.0, 6.0], [0.0, 10.0]],
    );
    let wide = [[-5.0, 0.0], [4.0, 0.0], [1.0, 8.0]];
    let narrow = [[-3.0, 0.0], [3.0, 0.0], [1.0, 7.0]];
    let up = FRAC_PI_2;
    // the sections, the degree, the faces and the volume
    let mut cases = Vec::new();
    for degrees in [30.0, 90.0, 150.0] {
        let a = degrees * PI / 180.0;
        cases.push((
            format!("half discs at {degrees}"),
            vec![half(0.0, 5.0, 0.0), half(0.0, 5.0, a)],
            1,
            3,
            250.0 / 3.0 * det::sin(a),
        ));
    }
    cases.extend([
        (
            "half discs of 5 and 4".to_string(),
            vec![half(0.0, 5.0, 0.0), half(1.0, 4.0, up)],
            1,
            3,
            60.0,
        ),
        (
            "rounded rectangles".to_string(),
            vec![rounded(0.0), rounded(up)],
            1,
            6,
            0.5 * (1865.0 + 31.5 * PI),
        ),
        (
            "a twisted far wall".to_string(),
            vec![lines(&left, 0.0), lines(&right, up)],
            1,
            5,
            940.0 / 3.0,
        ),
        (
            "bases not centred".to_string(),
            vec![lines(&wide, 0.0), lines(&narrow, up)],
            1,
            4,
            70.0,
        ),
        (
            "three squares".to_string(),
            vec![
                lines(&square, 0.0),
                lines(&square, PI / 4.0),
                lines(&square, up),
            ],
            2,
            5,
            1000.0 * (4.0 * 2f64.sqrt() - 1.0) / 6.0,
        ),
    ]);
    for (case, sections, degree, count, volume) in cases {
        let back: Vec<Vec<Curve>> = sections.iter().rev().cloned().collect();
        for sections in [sections, back] {
            let b = loft_leaving(&sections, degree, true, [LoftLeave::default(); 2], false)
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(faces(&b), count, "{case}");
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{case}: {}", report.text);
            let got = b.volume(1e-8).unwrap();
            assert!(rel(got, volume) < 1e-7, "{case}: {got} vs {volume}");
        }
    }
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

/// Two equal 20 x 10 rectangles on planes 45 degrees apart that share one long side on the
/// planes' common line (the x axis) loft to a wedge (T-156): the shared side is no side (the caps
/// meet along it), the short sides are triangles from the shared corners, the far side a
/// rectangle. Each section across x is the triangle (0, 0), (10, 0), 10 (cos 45, sin 45), so
/// V = 20 * 1/2 * 10 * 10 * sin 45. It failed with a bare status 1001: the shared side's two
/// lines are one, the planar sides were not taken, and the skin could not make a face of it.
#[test]
fn a_loft_between_sections_sharing_an_edge_on_their_planes_common_line_is_a_wedge() {
    rig_fixes();
    let (c, s) = (det::cos(PI / 4.0), det::sin(PI / 4.0));
    let bottom = polygon(&[
        [0.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [20.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ]);
    let top = polygon(&[
        [0.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [20.0, 10.0 * c, 10.0 * s],
        [0.0, 10.0 * c, 10.0 * s],
    ]);
    for degree in [1, 3] {
        let b = loft(&[bottom.clone(), top.clone()], degree, true).unwrap();
        assert_eq!(faces(&b), 5, "two caps, two triangles, one rectangle");
        let (record, _) = b.to_record().unwrap();
        assert!(
            record.faces.iter().all(|f| matches!(
                f.surface,
                solidcore_record::brep::Surface::Plane { .. }
                    | solidcore_record::brep::Surface::PlaneThrough { .. }
            )),
            "every face a plane"
        );
        let want = 20.0 * 0.5 * 10.0 * 10.0 * s;
        assert!(rel(b.volume(1e-8).unwrap(), want) < 1e-9, "degree {degree}");
        // and its area: the two caps, the far side 20 x 2 * 10 sin 22.5, the two triangles
        let area = 2.0 * 200.0 + 20.0 * 2.0 * 10.0 * det::sin(PI / 8.0) + 2.0 * 0.5 * 100.0 * s;
        assert!(rel(b.area(1e-9).unwrap(), area) < 1e-9, "degree {degree}");
    }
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

/// Circles of radii `r` about the z axis at heights `z`, lofted smooth, with its volume.
#[track_caller]
fn stacked_circles(z: &[f64], r: &[f64]) -> (Body, f64) {
    rig_fixes();
    let sections: Vec<Vec<Curve>> = z
        .iter()
        .zip(r)
        .map(|(&z, &r)| vec![circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r)])
        .collect();
    let b = loft(&sections, 3, true).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let v = b.volume(1e-9).unwrap();
    (b, v)
}

/// The volume of the solid of revolution whose rim passes radius `r[i]` at height `z[i]`, and
/// between two heights runs as a cubic in both, with the derivatives there `s` times 1 in the
/// height and `m` in the radius (over the height's own parameter). `m` is at an inner height
/// the harmonic mean of the slopes `d` of the straight lines on either side, or 0 where one rises
/// and the other falls, and at an end `(3 d - m) / 2`, `m` the slope at the next height. `s` is
/// 1 at the ends and, at an inner height, the root of the steeper slope there (of the corners of
/// the circles' squares, which move sqrt 2 times as far), from 1 to 2.4 and to 3 times the flatter
/// slope over `m`. Simpson's rule in 2000 steps a piece.
fn hermite_revolution(z: &[f64], r: &[f64]) -> f64 {
    let n = z.len();
    let d: Vec<f64> = (1..n)
        .map(|i| (r[i] - r[i - 1]) / (z[i] - z[i - 1]))
        .collect();
    let (mut m, mut s) = (vec![0.0; n], vec![1.0; n]);
    for i in 1..n - 1 {
        let (a, b) = (d[i - 1], d[i]);
        let mut most = 2.4;
        if a * b > 0.0 {
            m[i] = 2.0 * a * b / (a + b);
            most = f64::min(most, 3.0 * a.abs().min(b.abs()) / m[i].abs());
        }
        s[i] = (2.0_f64.sqrt() * a.abs().max(b.abs()))
            .sqrt()
            .clamp(1.0, most);
    }
    m[0] = (3.0 * d[0] - m[1]) / 2.0;
    m[n - 1] = (3.0 * d[n - 2] - m[n - 2]) / 2.0;
    let mut volume = 0.0;
    for i in 1..n {
        let h = z[i] - z[i - 1];
        let (r0, r1, a, b) = (r[i - 1], r[i], s[i - 1] * h, s[i] * h);
        let ring = |t: f64| {
            let u = 1.0 - t;
            let radius = r0 * (1.0 + 2.0 * t) * u * u
                + m[i - 1] * a * t * u * u
                + r1 * t * t * (3.0 - 2.0 * t)
                - m[i] * b * t * t * u;
            let rise = 6.0 * h * t * u + a * u * (1.0 - 3.0 * t) - b * t * (2.0 - 3.0 * t);
            radius * radius * rise
        };
        let steps = 2000;
        for j in 0..steps {
            let (a, b) = (
                f64::from(j) / f64::from(steps),
                f64::from(j + 1) / f64::from(steps),
            );
            volume += PI * (b - a) / 6.0 * (ring(a) + 4.0 * ring(0.5 * (a + b)) + ring(b));
        }
    }
    volume
}

/// tangency-labs/solidcraft#38194: circles of very different radii close above each other. The
/// skin spaced by the sections' motion went up, down and up again between them, through the
/// planes of the sections and itself, so the middles of the sections lay outside the body, and
/// nothing said so. Now every section's middle is inside, just past its rim is outside, and the
/// volume is that of the solid of revolution the skin is meant to be ([`hermite_revolution`]).
#[test]
fn a_loft_between_close_circles_of_very_different_size_does_not_fold_back() {
    let z = [0.0, 1.184637, 2.395514, 5.098547];
    let r = [8.471436, 26.839209, 4.137695, 7.776229];
    let (b, v) = stacked_circles(&z, &r);
    let truth = hermite_revolution(&z, &r);
    assert!((v - truth).abs() < 1e-6 * truth, "{v} against {truth}");
    for i in [1, 2] {
        for (x, inside) in [(0.0, true), (0.99 * r[i], true), (1.01 * r[i], false)] {
            let class = b.classify_point([x, 0.0, z[i]]).unwrap();
            assert_eq!(
                class == solidcore_ops::PointClass::Inside,
                inside,
                "{x} at section {i}: {class:?}"
            );
        }
    }
}

/// Between the second and third of these circles the radius of the skin spaced by the sections'
/// motion fell below 0 and came back: the wall shrank to a point twice, and was a solid that
/// hung together there by nothing. The radius now stays between those of the two sections.
#[test]
fn a_loft_does_not_shrink_to_a_point_between_circles() {
    let z = [0.0, 20.0, 30.0, 31.0, 41.0];
    let r = [5.0, 5.0, 10.0, 2.0, 10.0];
    let (_, v) = stacked_circles(&z, &r);
    let truth = hermite_revolution(&z, &r);
    assert!((v - truth).abs() < 1e-6 * truth, "{v} against {truth}");
}

/// A thin tube through four circles that move far sideways between close planes. The wall made
/// again leaned at the sections, where the tube thins from 2.8 to 0.4 mm in the first step: between
/// the second and third it thinned on to nothing and past it, and the bore lay 0.19 mm outside
/// the block all round. Walls that meet the sections square keep the thickness between those of
/// the sections. Between two of them a radius is then `r0 + (r1 - r0) (3 t^2 - 2 t^3)`, the
/// height the cubic whose derivatives are the gap at the ends of the stack and 2.4 times it at an
/// inner section (the root of the steepest step, 16 and 22 times as far sideways as up, is over
/// that limit), and the volume `PI` times the integral of `R^2 - r^2` over the height. Every slice
/// is a ring about one middle, which the sideways way does not change.
#[test]
fn a_thin_tube_s_bore_stays_inside_it_between_circles_far_apart() {
    rig_fixes();
    let at = [
        [0.0, 0.0, 0.0],
        [37.452, 3.353, 2.3418],
        [5.494, 12.972, 15.6782],
        [34.778, 19.073, 17.0248],
    ];
    let outer = [6.774, 9.6355, 11.3348, 10.9746];
    let inner = [4.015425, 9.25008, 10.881408, 10.535616];
    let sections: Vec<Vec<Curve>> = (0..4)
        .map(|i| {
            [outer[i], inner[i]]
                .map(|r| circle(at[i], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r))
                .to_vec()
        })
        .collect();
    let b = loft(&sections, 3, true).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let rises = [1.0, 2.4, 2.4, 1.0];
    let mut truth = 0.0;
    for i in 0..3 {
        let gap = at[i + 1][2] - at[i][2];
        let slab = |t: f64| {
            let u = 1.0 - t;
            let part = t * t * (3.0 - 2.0 * t);
            let size = |r: [f64; 4]| r[i] + (r[i + 1] - r[i]) * part;
            let rise =
                6.0 * t * u + rises[i] * u * (1.0 - 3.0 * t) - rises[i + 1] * t * (2.0 - 3.0 * t);
            PI * (size(outer).powi(2) - size(inner).powi(2)) * rise * gap
        };
        let steps = 1000;
        for j in 0..steps {
            let at = |j: f64| slab(j / f64::from(steps));
            let j = f64::from(j);
            truth += (at(j) + 4.0 * at(j + 0.5) + at(j + 1.0)) / (6.0 * f64::from(steps));
        }
    }
    let v = b.volume(1e-9).unwrap();
    assert!((v - truth).abs() < 1e-6 * truth, "{v} against {truth}");
}

/// A loft whose skin does neither keeps it: the cubic through the sections, spaced by the lengths
/// of the straight steps between the circles' rims. The volume is `PI` times the integral of
/// `r(t)^2 z'(t)` over that spline in `r` and `z`, solved apart from the kernel.
#[test]
fn a_loft_between_circles_that_neither_folds_nor_pinches_is_as_it_was() {
    let (_, v) = stacked_circles(&[0.0, 10.0, 20.0, 21.0, 31.0], &[10.0, 3.0, 8.0, 10.0, 8.0]);
    let truth = 5524.476234249724;
    assert!((v - truth).abs() < 1e-6 * truth, "{v} against {truth}");
}

/// A square bore half as wide as the square block round it, both on the same three planes, the
/// block's middle moving far sideways. The skin spaced by the sections' motion or by the planes
/// passes an end plane or turns inside out, so both walls are made again. Leaning each by its
/// own steps, the bore ran out of the block between the planes by up to a tenth of its size.
/// Leaning alike, every slice is one mix of the whole sections, so the bore takes a quarter of
/// the area of each: the volume is 3/4 of the integral of `(2 h)^2 dz` over the block's half
/// side `h` and the height `z`, both cubics between two planes. Their derivatives over the
/// height are, at the middle plane, the mean of the steps' `d` on either side, each weighted by
/// the other's speed (that of the block's farthest corner), and `(3 d - m) / 2` at an end, `m`
/// the middle one. The middle one is taken longer by the root of the greater speed, to 2.4
/// times and to 3 times the lesser speed over that of the middle derivative.
#[test]
fn a_loft_s_bore_stays_inside_its_block_between_sections() {
    rig_fixes();
    // Each plane's height, the block's middle along x there and its half side.
    for sections in [
        [[0.0, 0.0, 12.0], [1.0, -10.0, 3.0], [11.0, 3.0, 3.0]],
        [[0.0, 0.0, 12.0], [1.0, 12.0, 3.0], [16.0, -1.0, 3.0]],
    ] {
        let loops: Vec<Vec<Curve>> = sections
            .iter()
            .map(|&[z, x, h]| {
                let mut both = square(x - h, -h, 2.0 * h, z);
                both.extend(square(x - 0.5 * h, -0.5 * h, h, z));
                both
            })
            .collect();
        let b = loft(&loops, 3, true).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());

        // Over the height: how fast the middle and the half side change, and the farthest corner.
        let step = |i: usize| {
            let ([z0, x0, h0], [z1, x1, h1]) = (sections[i], sections[i + 1]);
            [(x1 - x0) / (z1 - z0), (h1 - h0) / (z1 - z0)]
        };
        let speed = |[x, h]: [f64; 2]| f64::hypot(x.abs() + h.abs(), h);
        let (d, e) = (step(0), step(1));
        let (g, l) = (speed(d), speed(e));
        let middle = [0, 1].map(|c| (d[c] * l + e[c] * g) / (g + l));
        let longer = g
            .max(l)
            .sqrt()
            .min(2.4)
            .min(3.0 * g.min(l) / speed(middle))
            .max(1.0);
        let slopes = [
            1.5 * d[1] - 0.5 * middle[1],
            middle[1] * longer,
            1.5 * e[1] - 0.5 * middle[1],
        ];
        let rises = [1.0, longer, 1.0];
        let mut truth = 0.0;
        for i in [0, 1] {
            let ([z0, _, h0], [z1, _, h1]) = (sections[i], sections[i + 1]);
            let gap = z1 - z0;
            let slab = |t: f64| {
                let u = 1.0 - t;
                let half = h0 * (1.0 + 2.0 * t) * u * u
                    + h1 * (3.0 - 2.0 * t) * t * t
                    + gap * t * u * (slopes[i] * u - slopes[i + 1] * t);
                let rise = 6.0 * t * u + rises[i] * u * (1.0 - 3.0 * t)
                    - rises[i + 1] * t * (2.0 - 3.0 * t);
                3.0 * half * half * rise * gap
            };
            let steps = 1000;
            for j in 0..steps {
                let at = |j: f64| slab(j / f64::from(steps));
                let j = f64::from(j);
                truth += (at(j) + 4.0 * at(j + 0.5) + at(j + 1.0)) / (6.0 * f64::from(steps));
            }
        }
        let v = b.volume(1e-9).unwrap();
        assert!((v - truth).abs() < 1e-6 * truth, "{v} against {truth}");
    }
}

/// A thin zigzag band of 142 corners on five planes, each section the same outline times its half
/// width `h`. With every second corner left out the outline crosses itself 40 times, and a wall
/// looked at so was taken for one that runs through itself. This one does not, and keeps the
/// skin it had: the outline's area at half width 1, `0.144`, times the integral of `h(t)^2 z'(t)`
/// over the cubic through the five `h` and `z`, spaced by the mean distance the corners move,
/// solved apart from the kernel (main built 8131.98 of the corners rounded to 1e-6).
#[test]
fn a_loft_of_thin_sections_with_many_corners_is_as_it_was() {
    rig_fixes();
    let z = [0.0, 32.5913, 68.7281, 89.97, 118.7136];
    let h = [12.4595, 19.7268, 30.4562, 17.0861, 27.4571];
    let middle = |i: u32| {
        let i = f64::from(i);
        [-1.0 + i / 35.0, 0.7 * det::sin(1.3 * i)]
    };
    let outline: Vec<[f64; 2]> = (0..=70)
        .map(|i| (i, 0.036))
        .chain((0..=70).rev().map(|i| (i, -0.036)))
        .map(|(i, up)| [middle(i)[0], middle(i)[1] + up])
        .collect();
    assert_eq!(outline.len(), 142);
    let sections: Vec<Vec<Curve>> = z
        .iter()
        .zip(h)
        .map(|(&z, h)| {
            let corners: Vec<[f64; 3]> = outline.iter().map(|p| [h * p[0], h * p[1], z]).collect();
            polygon(&corners)
        })
        .collect();
    let b = loft(&sections, 3, true).unwrap();
    let v = b.volume(1e-9).unwrap();
    let truth = 8132.0248;
    assert!((v - truth).abs() < 2e-5 * truth, "{v} against {truth}");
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

/// solidcraft#33619 (found by SCX's truth catalogue, brett19): the 10 x 4 rectangle with a V
/// notch from its top edge down to (5, 1), extruded 1 with a 45 degree draft inward and
/// curvature-keeping corners. Each section at height z is the profile with every edge moved in
/// by z (mitred corners): its area is A(z) = A - P z + K z^2, K the sum over the corners of
/// cot(a / 2), a each corner's inside angle (negative at a reflex corner). The notch's tip runs
/// down its bisector at sqrt(10) per unit and the base up at 1, so they meet at
/// s = 1 / (1 + sqrt 10), where the section splits into two quadrilaterals, the two sides of
/// the notch, which go on to the top: below s the profile's A = 37, P = 26 + 2 sqrt 10,
/// K = 1 + 2 (sqrt 10 - 1) / 3; above it each part is a trapezoid of height 4 - 2 s with its
/// own A, P and K = 2 + 2 sqrt 10 / 3. The volume is the integral of A(z): 22.495725. The walk
/// followed the notch's walls on through the base, one self-crossing section to the top
/// (21.6516, the bow tie between them counted out). Ten faces: the bottom, the two tops and the
/// seven walls, the base's a pentagon pinched at the split. The profile run the other way
/// round gives the same.
#[test]
fn a_drafted_notch_that_splits_the_section_extrudes_to_both_parts() {
    rig_fixes();
    let r10 = 10f64.sqrt();
    let s = 1.0 / (1.0 + r10);
    let piece = |a: f64, per: f64, k: f64, h: f64| a * h - per * h * h / 2.0 + k * h * h * h / 3.0;
    let below = piece(37.0, 26.0 + 2.0 * r10, 1.0 + 2.0 * (r10 - 1.0) / 3.0, s);
    let height = 4.0 - 2.0 * s;
    let x_top = (12.0 + s - r10 * s) / 3.0;
    let area = height * ((5.0 - s) + (x_top - s)) / 2.0;
    let per = (5.0 - s) + height + (x_top - s) + height * r10 / 3.0;
    let want = below + 2.0 * piece(area, per, 2.0 + 2.0 * r10 / 3.0, 1.0 - s);
    assert!((want - 22.495_725).abs() < 1e-6, "{want}");
    let pts = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 4.0, 0.0],
        [6.0, 4.0, 0.0],
        [5.0, 1.0, 0.0],
        [4.0, 4.0, 0.0],
        [0.0, 4.0, 0.0],
    ];
    let mut reversed = pts;
    reversed.reverse();
    for (label, profile) in [("ccw", polygon(&pts)), ("cw", polygon(&reversed))] {
        let body = extrude(
            &profile,
            Z,
            1.0,
            45f64.to_radians(),
            DraftCorner::Curvature,
            true,
        )
        .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {}", report.text);
        let v = body.volume(1e-10).unwrap();
        assert!((v - want).abs() <= 1e-9 * want, "{label}: {v} vs {want}");
        assert_eq!(body.counts().unwrap()[0], 10, "{label}");
    }
}

/// #33901 review: the 20 x 4 rectangle with the same V notch at x = 5 and at x = 15, drafted
/// as above. Both tips reach the base at the same height s = 1 / (1 + sqrt 10), so the
/// section splits twice there, into three parts: after the first split the other tip is on
/// a stretch of the base already, at the height the search starts from. Below s the
/// profile's A = 80 - 2 * 3 = 74, P = 44 + 4 sqrt 10 and K = 4 + 4 (sqrt 10 - 1) / 3 - 2 * 3
/// (four right corners, four notch tops, two reflex tips). Above it the outer parts are the
/// single notch's trapezoid, and the middle one is a trapezoid of the same height 4 - 2 s
/// with its base 10 at the split points and its top `2 x_top` between the two notches' sides,
/// with `P = 10 + 2 x_top + 2 (4 - 2 s) sqrt 10 / 3` and K = 4 sqrt 10 / 3 (two corners of each
/// kind of the outer parts' slanted side). Before, the second tip was skipped and its walls
/// ran on through the base: two parts, one crossing itself. Fourteen faces: the bottom, the
/// three tops and the ten walls.
#[test]
fn two_equal_drafted_notches_split_the_section_into_three_parts() {
    rig_fixes();
    let r10 = 10f64.sqrt();
    let s = 1.0 / (1.0 + r10);
    let piece = |a: f64, per: f64, k: f64, h: f64| a * h - per * h * h / 2.0 + k * h * h * h / 3.0;
    let below = piece(
        74.0,
        44.0 + 4.0 * r10,
        4.0 + 4.0 * (r10 - 1.0) / 3.0 - 6.0,
        s,
    );
    let height = 4.0 - 2.0 * s;
    let x_top = (12.0 + s - r10 * s) / 3.0;
    let outer_area = height * ((5.0 - s) + (x_top - s)) / 2.0;
    let outer_per = (5.0 - s) + height + (x_top - s) + height * r10 / 3.0;
    let outer = piece(outer_area, outer_per, 2.0 + 2.0 * r10 / 3.0, 1.0 - s);
    let middle_area = height * (10.0 + 2.0 * x_top) / 2.0;
    let middle_per = 10.0 + 2.0 * x_top + 2.0 * height * r10 / 3.0;
    let middle = piece(middle_area, middle_per, 4.0 * r10 / 3.0, 1.0 - s);
    let want = below + 2.0 * outer + middle;
    let pts = [
        [0.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [20.0, 4.0, 0.0],
        [16.0, 4.0, 0.0],
        [15.0, 1.0, 0.0],
        [14.0, 4.0, 0.0],
        [6.0, 4.0, 0.0],
        [5.0, 1.0, 0.0],
        [4.0, 4.0, 0.0],
        [0.0, 4.0, 0.0],
    ];
    let mut reversed = pts;
    reversed.reverse();
    for (label, profile) in [("ccw", polygon(&pts)), ("cw", polygon(&reversed))] {
        let body = extrude(
            &profile,
            Z,
            1.0,
            45f64.to_radians(),
            DraftCorner::Curvature,
            true,
        )
        .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {}", report.text);
        let v = body.volume(1e-10).unwrap();
        assert!((v - want).abs() <= 1e-9 * want, "{label}: {v} vs {want}");
        assert_eq!(body.counts().unwrap()[0], 14, "{label}");
    }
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
            for (f, face) in record.faces.iter().enumerate() {
                let Some(n) = body.face_plane_normal(&order, f).unwrap() else {
                    continue;
                };
                let across: f64 = (0..3).map(|i| n.value[i] * along[i]).sum();
                if across.abs() < 0.5 {
                    continue; // an end cap
                }
                rings += 1;
                for ring in &face.loops {
                    let Loop::Edges { edges } = ring else {
                        panic!("{case}, face {f}: a vertex loop");
                    };
                    for e in edges {
                        let (exact_drop, what) = match &*e.pcurve {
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
    let [bottom, top] = loft_end_frames(&[square, circle], 1, true, [middle; 2], false).unwrap();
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
    let folded = loft_leaving(&sections, 1, true, [leave(80.0, 2.9); 2], false);
    let reason = match folded {
        Err(Error::Refused { reason, .. }) => reason,
        other => panic!("{:?}", other.err()),
    };
    assert!(
        reason.contains("fold") && reason.contains("both"),
        "{reason}"
    );
    let mild = loft_leaving(&sections, 1, true, [leave(20.0, 1.2); 2], false).unwrap();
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
            false,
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
    let runs = loft_runs(&sections, true, true, true).unwrap();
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

/// The cubic Béziers (one a span) of the centripetal Catmull-Rom spline through `fit`, its
/// ends mirrored (`P(-1) = 2 P(0) - P(1)`), as SolidCraft's 3D sketch spline hands a path to
/// the sweep: between `P1` and `P2` the points `P1`, `P1 + m1 h / 3`, `P2 - m2 h / 3`, `P2`,
/// with the knots `t(i+1) = t(i) + |P(i+1) - P(i)|^(1/2)`, `h = t2 - t1` and
/// `m1 = (P1 - P0) / (t1 - t0) - (P2 - P0) / (t2 - t0) + (P2 - P1) / (t2 - t1)` (`m2` the same
/// one point on).
fn catmull_rom_beziers(fit: &[[f64; 3]]) -> Vec<[[f64; 3]; 4]> {
    let comb = |terms: &[([f64; 3], f64)]| -> [f64; 3] {
        let mut out = [0.0; 3];
        for (p, w) in terms {
            for (o, x) in out.iter_mut().zip(p) {
                *o += w * x;
            }
        }
        out
    };
    let n = fit.len();
    let at = |i: isize| -> [f64; 3] {
        if i < 0 {
            comb(&[(fit[0], 2.0), (fit[1], -1.0)])
        } else if (i as usize) < n {
            fit[i as usize]
        } else {
            comb(&[(fit[n - 1], 2.0), (fit[n - 2], -1.0)])
        }
    };
    let step = |a: [f64; 3], b: [f64; 3]| {
        let d = comb(&[(b, 1.0), (a, -1.0)]);
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().sqrt()
    };
    (0..n - 1)
        .map(|k| {
            let k = k as isize;
            let (p0, p1, p2, p3) = (at(k - 1), at(k), at(k + 1), at(k + 2));
            let (a, h, c) = (step(p0, p1), step(p1, p2), step(p2, p3));
            // m1 and m2, each as weights of its three points
            let m1 = comb(&[
                (p1, 1.0 / a - 1.0 / h),
                (p0, 1.0 / (a + h) - 1.0 / a),
                (p2, 1.0 / h - 1.0 / (a + h)),
            ]);
            let m2 = comb(&[
                (p2, 1.0 / h - 1.0 / c),
                (p1, 1.0 / (h + c) - 1.0 / h),
                (p3, 1.0 / c - 1.0 / (h + c)),
            ]);
            [
                p1,
                comb(&[(p1, 1.0), (m1, h / 3.0)]),
                comb(&[(p2, 1.0), (m2, -h / 3.0)]),
                p2,
            ]
        })
        .collect()
}

/// The length of the cubic Bézier `b`: Simpson's rule on its speed over 2000 intervals (the
/// speed is smooth and stays above zero on these spans; the rule's error is far below 1e-9
/// of the length).
fn bezier_length(b: &[[f64; 3]; 4]) -> f64 {
    let speed = |s: f64| {
        let w = [
            3.0 * (1.0 - s) * (1.0 - s),
            6.0 * (1.0 - s) * s,
            3.0 * s * s,
        ];
        let along = |i: usize| -> f64 { (0..3).map(|j| w[j] * (b[j + 1][i] - b[j][i])).sum() };
        (0..3).map(|i| along(i) * along(i)).sum::<f64>().sqrt()
    };
    let n = 2000;
    let mut sum = speed(0.0) + speed(1.0);
    for i in 1..n {
        sum += speed(f64::from(i) / f64::from(n)) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    sum / (3.0 * f64::from(n))
}

/// tangency-labs/solidcraft#20501: a circle of radius 2 along a 3D spline whose tightest bend
/// (radius 2.624, where its last span starts) lies between the circle's radius and its control
/// polygon's corners (2 sqrt(2) = 2.83, the circle a rational quadratic of four arcs). The tube
/// does not fold, but the row of a corner control point steps back inside the bend, and the
/// check's control-net test refused the wall (`NotSolidBecause(Invalid)`). The sweep now reads
/// that wall with knots inserted along the profile (the same surface, its net nearer to it).
///
/// The sections are discs square to the path and centred on it, and their radius is below the
/// path's smallest radius of curvature, so no two of them meet: the volume is the disc's area
/// times the path's length, `pi r^2 L`, whatever the frame turns the disc by. The same at a
/// quarter and at four times the size and far from the origin; a radius of 1 builds as it
/// did; a radius of 3, past the bend, folds through itself and stays refused.
#[test]
fn a_circle_along_a_spline_with_a_bend_between_its_radius_and_its_control_polygon_builds() {
    const FIT: [[f64; 3]; 10] = [
        [0.0, 0.0, 0.0],
        [0.0, 6.45, 0.0],
        [-4.3408, 10.85, -0.7195],
        [-32.8404, 10.85, -5.4436],
        [-48.625, -5.15, -8.06],
        [-48.625, -139.2158, -8.06],
        [-62.3017, -153.15, -5.3933],
        [-85.7631, -153.15, -0.8188],
        [-89.655, -149.1848, -0.06],
        [-89.655, -145.18, -0.06],
    ];
    rig_fixes();
    let tube = |radius: f64, scale: f64, by: f64| {
        let fit: Vec<[f64; 3]> = FIT.iter().map(|p| p.map(|x| x * scale + by)).collect();
        let spans = catmull_rom_beziers(&fit);
        let length: f64 = spans.iter().map(bezier_length).sum();
        let path: Vec<Curve> = spans
            .iter()
            .map(|b| Curve::Nurbs {
                degree: 3,
                points: b.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            })
            .collect();
        // the path sets out along +y: the circle lies in the plane square to it there
        let r = radius * scale;
        let profile = [circle([by, by, by], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], r)];
        (
            sweep_placed(&profile, &path, SweepFrame::Follow, true),
            PI * r * r * length,
        )
    };
    // the helpers' length of the path, against one computed apart from them (the midpoint rule
    // on the same spans, 20000 steps a span): L = 254.7384982
    let (_, unit) = tube(1.0, 1.0, 0.0);
    assert!(rel(unit, PI * 254.738_498_2) < 1e-9, "pi L = {unit}");
    for (radius, scale, by) in [
        (2.0, 1.0, 0.0),
        (2.0, 0.25, 0.0),
        (2.0, 4.0, 0.0),
        (2.0, 1.0, 5000.0),
        (1.0, 1.0, 0.0),
    ] {
        let what = format!("radius {radius} at scale {scale}, moved by {by}");
        let (made, expected) = tube(radius, scale, by);
        let (body, _, route) = made.unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert_eq!(route, SweepRoute::Curve(SweepFrame::Follow), "{what}");
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{what}: {}", report.text);
        let got = body.volume(1e-8).unwrap();
        assert!(
            rel(got, expected) < 1e-6,
            "{what}: volume {got} vs {expected}"
        );
    }
    let (folded, _) = tube(3.0, 1.0, 0.0);
    assert!(folded.is_err(), "a radius past the tightest bend folds");
}

/// Regression for #30054: revolving a profile by 359.995°..359.9999° (leaving a slit wider than
/// the part's tolerance, between 0.00005 mm and 0.003 mm) must build a valid closed solid with
/// two flat end caps rather than snapping the sweep circles closed to 360° while leaving the
/// caps open.
#[test]
fn near_full_turn_revolve_builds_valid_solid_with_expected_volume() {
    rig_fixes();
    let circle_profile = [Curve::Arc {
        center: [30.0, 0.0, 0.0],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: 8.0,
        start: 0.0,
        end: 2.0 * PI,
    }];
    for angle_deg in [359.99_f64, 359.995, 359.998, 359.999, 359.9999, 360.0] {
        let body = revolve(
            &circle_profile,
            [0.0; 3],
            [0.0, 0.0, 1.0],
            angle_deg.to_radians(),
            true,
        )
        .unwrap_or_else(|e| panic!("circle angle={angle_deg}° failed: {e:?}"));
        let check = body.check(CheckLevel::All).unwrap();
        assert!(
            check.is_valid(),
            "circle angle={angle_deg}°: {}",
            check.text
        );
        assert!(
            body.is_manifold_solid().unwrap(),
            "circle angle={angle_deg}° not manifold"
        );
        let want = 2.0 * PI * PI * 30.0 * 64.0 * (angle_deg / 360.0);
        let got = body.volume(1e-8).unwrap();
        assert!(
            (got - want).abs() <= 1e-7 * want,
            "circle angle={angle_deg}°: volume {got:.12} != expected {want:.12}"
        );
        if angle_deg < 359.99999 {
            assert_eq!(
                body.to_record().unwrap().0.faces.len(),
                3,
                "circle angle={angle_deg}° should have torus + 2 end caps"
            );
        }
    }

    // 16 x 16 square centred at x = 30, z = 0 in the XZ plane.
    let sq_pts = [
        [22.0, 0.0, -8.0],
        [38.0, 0.0, -8.0],
        [38.0, 0.0, 8.0],
        [22.0, 0.0, 8.0],
    ];
    let square_profile: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: sq_pts[i],
            end: sq_pts[(i + 1) % 4],
        })
        .collect();
    for angle_deg in [359.99_f64, 359.995, 359.999, 359.9999, 360.0] {
        let body = revolve(
            &square_profile,
            [0.0; 3],
            [0.0, 0.0, 1.0],
            angle_deg.to_radians(),
            true,
        )
        .unwrap_or_else(|e| panic!("square angle={angle_deg}° failed: {e:?}"));
        let check = body.check(CheckLevel::All).unwrap();
        assert!(
            check.is_valid(),
            "square angle={angle_deg}°: {}",
            check.text
        );
        assert!(
            body.is_manifold_solid().unwrap(),
            "square angle={angle_deg}° not manifold"
        );
        let want = 2.0 * PI * 30.0 * 256.0 * (angle_deg / 360.0);
        let got = body.volume(1e-8).unwrap();
        assert!(
            (got - want).abs() <= 1e-7 * want,
            "square angle={angle_deg}°: volume {got:.12} != expected {want:.12}"
        );
        if angle_deg < 359.99999 {
            assert_eq!(
                body.to_record().unwrap().0.faces.len(),
                6,
                "square angle={angle_deg}° should have 4 side faces + 2 end caps"
            );
        }
    }

    // Slanted trapezoid (cones + annular planes) and a cubic B-spline profile at 359.999° and
    // 359.9999° also build valid closed solids with expected Pappus volume.
    let trap_pts = [
        [20.0, 0.0, -5.0],
        [34.0, 0.0, -5.0],
        [30.0, 0.0, 7.0],
        [24.0, 0.0, 7.0],
    ];
    let trap_profile: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: trap_pts[i],
            end: trap_pts[(i + 1) % 4],
        })
        .collect();
    // Trapezoid area = 0.5 * (14 + 6) * 12 = 120, centroid x = 27.0 -> full Pappus volume
    // 2 * pi * 27 * 120 = 6480 * pi.
    for angle_deg in [359.999_f64, 359.9999] {
        let body = revolve(
            &trap_profile,
            [0.0; 3],
            [0.0, 0.0, 1.0],
            angle_deg.to_radians(),
            true,
        )
        .unwrap_or_else(|e| panic!("trapezoid angle={angle_deg}° failed: {e:?}"));
        let check = body.check(CheckLevel::All).unwrap();
        assert!(
            check.is_valid(),
            "trapezoid angle={angle_deg}°: {}",
            check.text
        );
        assert!(body.is_manifold_solid().unwrap());
        let want = 2.0 * PI * 27.0 * 120.0 * (angle_deg / 360.0);
        let got = body.volume(1e-8).unwrap();
        assert!(
            (got - want).abs() <= 1e-7 * want,
            "trapezoid angle={angle_deg}°: volume {got:.12} != expected {want:.12}"
        );
    }

    // 359.99999° still closes to the full torus (slit 5.2e-6 mm < tolerance).
    let closed_body = revolve(
        &circle_profile,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        359.99999_f64.to_radians(),
        true,
    )
    .unwrap();
    assert!(closed_body.check(CheckLevel::All).unwrap().is_valid());
    let full_want = 2.0 * PI * PI * 30.0 * 64.0;
    let closed_vol = closed_body.volume(1e-8).unwrap();
    assert!((closed_vol - full_want).abs() <= 1e-7 * full_want);
}

/// #23886: the horizontal disc has area pi and normal travel pitch * turns.
/// Rotation stays in its plane, so the Jacobian is pitch/TAU; the lift, not
/// the centroid helix length, supplies the volume (pi * 0.5 * 280/360).
#[test]
fn issue_23886_square_disc_screw_is_a_valid_solid() {
    let profile = [Curve::Arc {
        center: [10.0, 0.0, 0.0],
        axis: Z,
        reference: [1.0, 0.0, 0.0],
        radius: 1.0,
        start: 0.0,
        end: TAU,
    }];
    for walls in [ScrewWalls::Pieces, ScrewWalls::Joined] {
        let options = ScrewSweepOptions {
            law: None,
            tolerance: 1e-4,
            walls,
        };
        let body = screw_sweep_with(&profile, [0.0; 3], Z, 0.5, 280.0 / 360.0, &options).unwrap();
        assert!(body.check(CheckLevel::Basic).unwrap().is_valid());
        assert_eq!(body.check_solid(), Ok(()));
        let expected = PI * 0.5 * (280.0 / 360.0);
        let got = body.volume(1e-10).unwrap();
        assert!(
            (got - expected).abs() <= expected * 1e-9,
            "volume {got}, expected {expected}"
        );
    }
}

/// Regression for #30032: revolving a half-disc of radius 15000 mm whose straight side runs along
/// Z from Z = 0 to Z = 30000 (lowest point at the origin) must build a valid closed solid matching
/// `4/3 pi r^3`, just as `solid.sphere` does.
#[test]
fn large_revolved_half_disc_with_south_pole_at_origin_builds() {
    rig_fixes();
    let r = 15000.0;
    let profile = [
        Curve::Line {
            start: [0.0, 0.0, 2.0 * r],
            end: [0.0, 0.0, 0.0],
        },
        Curve::Arc {
            center: [0.0, 0.0, r],
            axis: [0.0, -1.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: r,
            start: 0.0,
            end: PI,
        },
    ];
    let body = revolve(&profile, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 2.0 * PI, true)
        .expect("revolving r=15000 half-disc with south pole at origin must succeed");
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "check failed: {}", report.text);
    assert!(body.is_manifold_solid().unwrap(), "must be manifold solid");
    let vol = body.volume(1e-9).unwrap();
    let want = (4.0 / 3.0) * PI * r * r * r;
    assert!(
        (vol - want).abs() <= 1e-8 * want,
        "volume {vol} != expected {want}"
    );
}

/// Rotation about Z preserves z = 0, so all three reported profiles sweep zero volume.
#[test]
fn revolve_circle_normal_to_plane_refuses_whole_turn() {
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let circle = vec![circle([5.0, 0.0, 0.0], Z, [1.0, 0.0, 0.0], 1.0)];
    let square = polygon(&[
        [4.0, -1.0, 0.0],
        [6.0, -1.0, 0.0],
        [6.0, 1.0, 0.0],
        [4.0, 1.0, 0.0],
    ]);
    for (profile, angle) in [(&circle, FRAC_PI_2), (&square, TAU), (&circle, TAU)] {
        let result = revolve(profile, [0.0; 3], Z, angle, true);
        match result {
            Err(error) => assert_eq!(error, Error::AxisNormalToProfile),
            Ok(_) => panic!("a planar zero-volume turn must be refused"),
        }
    }
}

/// Affine knot changes preserve the parabolic sections and their corner pairing.
#[test]
fn loft_parabolic_sections_ignore_knot_span() {
    fn section(h: f64, a: f64, z: f64, scaled: bool) -> Vec<Curve> {
        let span = if scaled {
            2.0 * det::sqrt(h * h + a * a)
        } else {
            1.0
        };
        vec![
            Curve::Nurbs {
                degree: 2,
                points: vec![[-h, 0.0, z, 1.0], [0.0, 2.0 * a, z, 1.0], [h, 0.0, z, 1.0]],
                knots: vec![0.0, 0.0, 0.0, span, span, span],
            },
            Curve::Line {
                start: [h, 0.0, z],
                end: [-h, 0.0, z],
            },
        ]
    }
    // Keep the unit/unit and scaled/scaled cases, and vary either section alone.
    // Affine knot scaling leaves every geometric expectation below unchanged.
    for (first_scaled, second_scaled) in
        [(false, false), (true, true), (false, true), (true, false)]
    {
        let body = loft(
            &[
                section(20.0, 12.0, 0.0, first_scaled),
                section(12.0, 18.0, 25.0, second_scaled),
            ],
            3,
            true,
        )
        .unwrap();
        assert_eq!(body.check(CheckLevel::All).unwrap().failures, 0);
        let (record, order) = body.to_record().unwrap();
        assert_eq!(record.faces.len(), 4);
        // A(z) is quadratic: Simpson's rule is exact, with A = 320, 320, 288.
        assert!((body.volume(1e-9).unwrap() - 23600.0 / 3.0).abs() < 1e-5);
        let mut areas = Vec::new();
        for i in 0..record.faces.len() {
            if matches!(
                solidcore_ops::datum::face_analytic(&record, i),
                Ok(solidcore_ops::datum::Analytic::Plane { .. })
            ) {
                areas.push(body.face_area(&order, i, 1e-9).unwrap());
            }
        }
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), 3);
        for (actual, expected) in areas.iter().zip([288.0, 320.0, 800.0]) {
            assert!((actual - expected).abs() < 1e-6);
        }
    }
}

/// A circular meridian meets the axis at a pole and the flat end at a circular rim.
#[test]
fn full_revolve_closes_a_circular_arc_at_the_axis() {
    use solidcore::surface::surface::SurfaceKind;
    use solidcore_ops::eval_surface::ExactSurface;
    use solidcore_record::brep::Surface;

    rig_fixes();
    let shift = 1e-10_f64;
    let center_x = 4.0 + shift;
    let profile = [
        line([0.0; 3], [4.0, 0.0, 0.0]),
        line([4.0, 0.0, 0.0], [4.0, 2.0, 0.0]),
        Curve::Arc {
            center: [center_x, -3.0, 0.0],
            axis: Z,
            reference: [1.0, 0.0, 0.0],
            radius: shift.hypot(5.0),
            start: 5.0_f64.atan2(-shift),
            end: 3.0_f64.atan2(-center_x),
        },
    ];
    let body = revolve(&profile, [0.0; 3], [1.0, 0.0, 0.0], TAU, true).unwrap();
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(body.is_manifold_solid().unwrap());
    // The revolved arc has a seam from its pole to its rim. The rim bounds the flat disc.
    assert_eq!(body.counts().unwrap(), [2, 2, 2]);
    {
        let native = body.kernel();
        let revolved = native
            .face_list()
            .iter()
            .filter(|&&id| {
                native
                    .face(id)
                    .unwrap()
                    .surface
                    .as_ref()
                    .is_some_and(|s| matches!(s.kind(), SurfaceKind::SurfOfRevolution(_)))
            })
            .count();
        assert_eq!(revolved, 1, "the arc sweeps a surface of revolution");
    }
    let (record, _) = body.to_record().unwrap();
    assert_eq!(record.shells.len(), 1);
    let wall = record
        .faces
        .iter()
        .find(|face| matches!(face.surface, Surface::RationalSpline { .. }))
        .expect("the revolved wall exports its rational surface");
    let surface = ExactSurface::new(&wall.surface).unwrap();
    let [[u0, u1], [v0, v1]] = wall.domain;
    // At one boundary corner the circumference collapses to a point on the X axis.
    // The local profile radius is at most 5 mm. This bound allows evaluation rounding
    // and is smaller than the radial discrepancy in the input.
    let rounding = 32.0 * f64::EPSILON * 5.0;
    assert!([[u0, v0], [u0, v1], [u1, v0], [u1, v1]]
        .into_iter()
        .any(|uv| {
            surface.pole(uv).unwrap().into_iter().any(|pole| pole)
                && surface
                    .point(uv)
                    .is_some_and(|p| p.y.hypot(p.z) <= rounding)
        }));
    // Integrate pi * (sqrt(25 - x*x) - 3)^2 from 0 to 4 for the unshifted meridian.
    // The shift changes its height by at most 1.34e-10 mm (maximum slope 4/3),
    // and the squared radius by at most 4.01 times that. The volume change is
    // below 7e-9 mm^3, within the bound for the requested 1e-9 relative accuracy.
    let expected = PI * (236.0 / 3.0 - 75.0 * 0.8_f64.asin());
    let volume = body.volume(1e-9).unwrap();
    assert!(
        (volume - expected).abs() < 1e-8 * expected,
        "{volume} != {expected}"
    );
}

/// The chord is the rotation axis. The first arc endpoint is exact, while the
/// other falls short of its joint by 1e-10 mm in the input circle's coordinates.
#[test]
fn full_revolve_closes_a_circular_arc_with_two_axis_ends() {
    use solidcore::surface::surface::SurfaceKind;
    use solidcore_ops::eval_surface::ExactSurface;

    rig_fixes();
    let profile = [
        Curve::Arc {
            center: [0.0; 3],
            axis: Z,
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: 0.0,
            end: PI / 2.0 - 2e-11,
        },
        line([0.0, 5.0, 0.0], [5.0, 0.0, 0.0]),
    ];
    let body = revolve(&profile, [5.0, 0.0, 0.0], [-1.0, 1.0, 0.0], TAU, true).unwrap();
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    assert!(body.is_manifold_solid().unwrap());
    // The chord sweeps no face. The wall has a single seam between its two poles.
    assert_eq!(body.counts().unwrap(), [1, 1, 2]);
    {
        let native = body.kernel();
        let face = native.face(*native.face_list().first().unwrap()).unwrap();
        assert!(matches!(
            face.surface.as_ref().unwrap().kind(),
            SurfaceKind::SurfOfRevolution(_)
        ));
    }
    let (record, _) = body.to_record().unwrap();
    assert_eq!(record.shells.len(), 1);
    let wall = record.faces.first().unwrap();
    let [[u0, u1], [v0, v1]] = wall.domain;
    let surface = ExactSurface::new(&wall.surface).unwrap();
    let rounding = 32.0 * f64::EPSILON * 5.0;
    let poles = [[u0, v0], [u0, v1], [u1, v0], [u1, v1]].map(|uv| {
        assert!(surface.pole(uv).unwrap().into_iter().any(|pole| pole));
        let p = surface.point(uv).unwrap();
        assert!((p.x + p.y - 5.0).abs() <= rounding && p.z.abs() <= rounding);
        p
    });
    // Projection cannot increase the distance to the joint. The shortened
    // endpoint misses it by at most the missing arc length, 5 * 2e-11 mm.
    assert!(poles.iter().any(|p| (p.x - 5.0).abs() <= rounding));
    assert!(poles.iter().any(|p| (p.y - 5.0).abs() <= 1e-10 + rounding));

    // At distance x along the chord from its midpoint, the radius is
    // sqrt(25 - x*x) - d with d = 5/sqrt(2). Integrate pi times its square
    // from -d to d. The missing end angle affects only the pole within the
    // body tolerance, smaller than the accuracy bound for the volume.
    let d = 5.0 / 2.0_f64.sqrt();
    let expected = 25.0 * PI * d * (5.0 / 3.0 - PI / 2.0);
    let volume = body.volume(1e-9).unwrap();
    assert!(
        (volume - expected).abs() < 1e-8 * expected,
        "{volume} != {expected}"
    );
}

/// Regression for #30535: revolving a whole circle (or closed square) lying in a plane square
/// to the axis a full turn must be refused, matching partial turns and never returning a
/// broken zero-volume body.
#[test]
fn full_turn_revolve_of_circle_about_normal_axis_is_refused() {
    rig_fixes();
    let circle_xy = [Curve::Arc {
        center: [5.0, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 1.0,
        start: 0.0,
        end: 2.0 * PI,
    }];
    assert!(
        revolve(&circle_xy, [0.0; 3], [0.0, 0.0, 1.0], PI / 2.0, true).is_err(),
        "quarter-turn circle in z=0 about Z must be refused"
    );
    assert!(
        revolve(&circle_xy, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true).is_err(),
        "full-turn capped circle in z=0 about Z must be refused"
    );
    assert!(
        revolve(&circle_xy, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, false).is_err(),
        "full-turn uncapped circle in z=0 about Z must be refused"
    );

    let square_xy = [
        Curve::Line {
            start: [4.0, -1.0, 0.0],
            end: [6.0, -1.0, 0.0],
        },
        Curve::Line {
            start: [6.0, -1.0, 0.0],
            end: [6.0, 1.0, 0.0],
        },
        Curve::Line {
            start: [6.0, 1.0, 0.0],
            end: [4.0, 1.0, 0.0],
        },
        Curve::Line {
            start: [4.0, 1.0, 0.0],
            end: [4.0, -1.0, 0.0],
        },
    ];
    assert!(
        revolve(&square_xy, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true).is_err(),
        "full-turn square in z=0 about Z must be refused"
    );

    // Positive control: same circle in XZ plane revolves cleanly into a torus.
    let circle_xz = [Curve::Arc {
        center: [5.0, 0.0, 0.0],
        axis: [0.0, 1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: 1.0,
        start: 0.0,
        end: 2.0 * PI,
    }];
    let torus = revolve(&circle_xz, [0.0; 3], [0.0, 0.0, 1.0], 2.0 * PI, true)
        .expect("torus circle in XZ about Z must succeed");
    let report = torus.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "torus check failed: {}", report.text);
    assert!(torus.is_manifold_solid().unwrap());
    let vol = torus.volume(1e-8).unwrap();
    let want = 2.0 * PI * PI * 5.0;
    assert!(
        (vol - want).abs() <= 1e-6 * want,
        "torus volume {vol} != expected {want}"
    );
}

/// #32255: the issue's ring (10 to 30 from Z, 20 high) turned within 1.1459e-4 degrees of a whole
/// turn or of none. Its inner wall, 10 from the axis along its whole length, comes back
/// 2 * 10 * sin(delta / 2) from where it started, delta being the turn's distance from none or a
/// whole turn. That is within the surface check's tolerance 2e-5 (the two boundaries' zone
/// tolerances, 1e-5 each) from delta = 2 asin(1e-6) = 1.1459155902616e-4 degrees down, where the
/// wall's face would be refused as coincident at its seam, so the turn is refused by name with
/// the angle that builds, rounded outward: 359.999885 or 0.000115. The neighbours outside build
/// valid solids of (angle / 360) * pi * (30^2 - 10^2) * 20 = angle * 400 pi / 9: 359.999885
/// (the wall comes back 2.0071e-5), the issue's 359.9995 and 0.0005, and 359.99 and 0.01. Far from
/// the origin only the turns near none are built here; the near-whole ones are in
/// [`a_revolve_just_short_of_a_whole_turn_far_from_the_origin_is_a_checked_solid`].
#[test]
fn a_revolve_whose_wall_comes_back_inside_the_tolerance_is_refused() {
    rig_fixes();
    let gap = |deg: f64| 20.0 * det::sin(0.5 * deg.to_radians()).abs();
    let mut wrong = Vec::new();
    for (place, at) in [[0.0; 3], [100000.0, -200000.0, 50000.0]]
        .into_iter()
        .enumerate()
    {
        let [x, y, z] = at;
        let ring = polygon(&[
            [x + 10.0, y, z],
            [x + 30.0, y, z],
            [x + 30.0, y, z + 20.0],
            [x + 10.0, y, z + 20.0],
        ]);
        for (deg, want_builds) in [
            (359.9999_f64, 359.999885),
            (359.99995, 359.999885),
            (0.0001, 0.000115),
            (0.00005, 0.000115),
        ] {
            match revolve(&ring, at, Z, deg.to_radians(), true) {
                Err(Error::TurnClosesInsideTolerance {
                    distance,
                    gap: got,
                    builds,
                    ..
                }) if rel(distance, 10.0) < 1e-9
                    && rel(got, gap(deg)) < 1e-6
                    && rel(builds, want_builds) < 1e-12 => {}
                other => wrong.push(format!(
                    "{at:?} {deg} deg: {:?}, want the refusal at 10 with {} and {want_builds}",
                    other.map(|_| "a body"),
                    gap(deg)
                )),
            }
        }
        let near_whole: &[f64] = if place == 0 {
            &[359.999885, 359.9995, 359.99]
        } else {
            &[]
        };
        for &deg in near_whole.iter().chain(&[0.0005, 0.01]) {
            let want = deg * 400.0 * PI / 9.0;
            match revolve(&ring, at, Z, deg.to_radians(), true) {
                Ok(body) => {
                    let check = body.check(CheckLevel::All).unwrap();
                    let manifold = body.is_manifold_solid().unwrap();
                    let got = body.volume(1e-8).unwrap();
                    if !check.is_valid() || !manifold || rel(got, want) > 1e-7 {
                        wrong.push(format!(
                            "{at:?} {deg} deg: valid {}, manifold {manifold}, volume {got} by \
                             hand {want}: {}",
                            check.is_valid(),
                            check.text
                        ));
                    }
                }
                Err(e) => wrong.push(format!("{at:?} {deg} deg: {e:?}, want a solid of {want}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #32255: the same ring turned to just short of a whole turn far from the origin is the solid it
/// is at the origin: six faces, and a volume of turn * 400 pi / 9 by Pappus. Its walls leave a
/// slit of 2 r sin(delta / 2) between the start and the end, delta being what the turn lacks of a
/// whole one: from 2.6e-5 to 5.2e-4 here, past the tolerance 2e-5 at which two edges are one. The
/// check refused these bodies ("Face crosses Seam"), because it took a slit of up to
/// 1e-6 sqrt(1 + 200000) = 4.5e-4 there for a closed wall.
#[test]
fn a_revolve_just_short_of_a_whole_turn_far_from_the_origin_is_a_checked_solid() {
    rig_fixes();
    // About Z, and about an axis that no coordinate axis is square to.
    let axes = [
        ([1.0, 0.0, 0.0], Z),
        (
            [3.0 / 7.0, -6.0 / 7.0, 2.0 / 7.0],
            [2.0 / 7.0, 3.0 / 7.0, 6.0 / 7.0],
        ),
    ];
    let mut wrong = Vec::new();
    for at in [[0.0; 3], [2000.0; 3], [100000.0, -200000.0, 50000.0]] {
        for (out, up) in axes {
            let corner = |r: f64, h: f64| -> [f64; 3] {
                std::array::from_fn(|i| at[i] + r * out[i] + h * up[i])
            };
            let ring = polygon(&[
                corner(10.0, 0.0),
                corner(30.0, 0.0),
                corner(30.0, 20.0),
                corner(10.0, 20.0),
            ]);
            for deg in [359.999_f64, 359.9995, 359.9998, 359.99985] {
                let body = match revolve(&ring, at, up, deg.to_radians(), true) {
                    Ok(body) => body,
                    Err(e) => {
                        wrong.push(format!("{at:?} {up:?} {deg} deg: {e:?}"));
                        continue;
                    }
                };
                let check = body.check(CheckLevel::All).unwrap();
                let faces = body.to_record().unwrap().0.faces.len();
                let (got, want) = (body.volume(1e-9).unwrap(), deg * 400.0 * PI / 9.0);
                if !check.is_valid() || faces != 6 || rel(got, want) > 1e-9 {
                    wrong.push(format!(
                        "{at:?} {up:?} {deg} deg: {faces} faces, volume {got}, want {want}: {}",
                        check.text
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The ring of [`a_revolve_whose_wall_comes_back_inside_the_tolerance_is_refused`] with each edge
/// a B-spline of degree 1 on its two ends, its inner wall's also with unequal weights: the same
/// segments, so the same turns are refused by the same name, and one just clear of them builds
/// the same volume, `turn * 400 pi / 9`.
#[test]
fn a_revolve_of_straight_splines_coming_back_inside_the_tolerance_is_refused() {
    rig_fixes();
    let corners = [
        [10.0, 0.0, 0.0],
        [30.0, 0.0, 0.0],
        [30.0, 0.0, 20.0],
        [10.0, 0.0, 20.0],
    ];
    let ring = |weight: f64| -> Vec<Curve> {
        (0..4)
            .map(|i| {
                let ([ax, ay, az], [bx, by, bz]) = (corners[i], corners[(i + 1) % 4]);
                let w = if i == 3 { weight } else { 1.0 };
                Curve::Nurbs {
                    degree: 1,
                    points: vec![[ax, ay, az, 1.0], [bx, by, bz, w]],
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                }
            })
            .collect()
    };
    for weight in [1.0, 2.0] {
        for (deg, want_builds) in [(359.9999_f64, 359.999885), (0.0001, 0.000115)] {
            match revolve(&ring(weight), [0.0; 3], Z, deg.to_radians(), true) {
                Err(Error::TurnClosesInsideTolerance {
                    distance, builds, ..
                }) => {
                    assert!(rel(distance, 10.0) < 1e-9, "{weight} {deg}: {distance}");
                    assert!(rel(builds, want_builds) < 1e-12, "{weight} {deg}: {builds}");
                }
                other => panic!("{weight} {deg}: {:?}", other.map(|_| "a body")),
            }
        }
    }
    let body = revolve(&ring(1.0), [0.0; 3], Z, 359.99_f64.to_radians(), true).unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    let got = body.volume(1e-8).unwrap();
    assert!(rel(got, 359.99 * 400.0 * PI / 9.0) < 1e-7, "{got}");
}

#[test]
fn partial_revolve_closes_a_spline_at_the_axis() {
    rig_fixes();
    for (gap, angle) in [
        (0.0, 1.2),
        (1e-9, 1.2),
        (1e-6, 40_f64.to_radians()),
        (1e-9, TAU),
    ] {
        let profile = [
            Curve::Nurbs {
                degree: 3,
                points: vec![
                    [gap, 0.0, 8.0, 1.0],
                    [3.0, 0.0, 9.0, 1.0],
                    [6.0, 0.0, 9.0, 1.0],
                    [9.0, 0.0, 8.0, 1.0],
                ],
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            },
            line([9.0, 0.0, 8.0], [9.0, 0.0, 0.0]),
            line([9.0, 0.0, 0.0], [0.0; 3]),
            line([0.0; 3], [gap, 0.0, 8.0]),
        ];
        let body = revolve(&profile, [0.0; 3], Z, angle, true).unwrap();
        let check = body.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "gap {gap}, angle {angle}: {check}");
        assert!(body.is_manifold_solid().unwrap());
        // After closing the gap, r = 9t and z = 8 + 3t(1-t). Integrate angle * r * z dr.
        let expected = angle * 81.0 * 4.25;
        let volume = body.volume(1e-9).unwrap();
        assert!(rel(volume, expected) < 1e-9, "{volume} != {expected}");
    }
}

#[test]
fn partial_revolve_closes_both_ends_of_a_bowed_spline() {
    rig_fixes();
    let gap = 1e-9;
    let profile = [
        Curve::Nurbs {
            degree: 2,
            points: vec![
                [gap, 0.0, 0.0, 1.0],
                [6.0, 0.0, 4.0, 1.0],
                [gap, 0.0, 8.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        },
        line([gap, 0.0, 8.0], [gap, 0.0, 0.0]),
    ];
    let angle = 1.2;
    let body = revolve(&profile, [0.0; 3], Z, angle, true).unwrap();
    let check = body.check(CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
    // r = 12t(1-t), z = 8t. The integral of t²(1-t)² on [0, 1] is 1/30.
    let expected = 0.5 * angle * 144.0 * 8.0 / 30.0;
    let volume = body.volume(1e-9).unwrap();
    assert!(rel(volume, expected) < 1e-9, "{volume} != {expected}");
}

/// A profile edge parallel to the axis at r = 1e-3 leaves a bore of that radius. #31024 reported
/// that such a body fails its check without opt-in fixes. It has the closed volume and passes
/// the check, with trims fitted again as well as with the face's own sides.
#[test]
fn a_bore_a_thousandth_wide_revolves_without_opt_in_fixes() {
    use solidcore_ops::session;

    session::set_thread_fixes([]).unwrap();
    for r in [1e-2, 1e-3, 1e-4] {
        let p = [
            [r, 0.0, -90.0],
            [95.0, 0.0, -20.0],
            [120.0, 0.0, 0.0],
            [r, 0.0, 0.0],
        ];
        let profile: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect();
        let body = revolve(&profile, [0.0; 3], Z, TAU, true).unwrap();
        let check = body.check(CheckLevel::All).unwrap();
        assert!(check.is_valid(), "r={r:e}: {check}");
        assert!(body.is_manifold_solid().unwrap(), "r={r:e}");
        assert_eq!(body.solid_count().unwrap(), 1, "r={r:e}");
        // two frustums, 70 and 20 high, less the bore, 90 long
        let want = (PI * 70.0 / 3.0) * (r * r + 95.0 * r + 95.0 * 95.0)
            + (PI * 20.0 / 3.0) * (95.0 * 95.0 + 95.0 * 120.0 + 120.0 * 120.0)
            - PI * r * r * 90.0;
        let volume = body.volume(1e-7).unwrap();
        assert!(rel(volume, want) < 1e-6, "r={r:e}: {volume} != {want}");
    }
}

#[test]
fn revolve_near_axis_profile_stays_valid_solid() {
    use solidcore_ops::session;

    // Exact revolved volume of [[r, -90], [95, -20], [120, 0], [r, 0]] about Z:
    // two outer frustums (heights 70 and 20) minus the inner bore cylinder (height 90).
    let expected_volume = |r: f64| {
        (PI * 70.0 / 3.0) * (r * r + 95.0 * r + 95.0 * 95.0)
            + (PI * 20.0 / 3.0) * (95.0 * 95.0 + 95.0 * 120.0 + 120.0 * 120.0)
            - PI * r * r * 90.0
    };
    let four_line_profile = |r: f64| -> Vec<Curve> {
        let p = [
            [r, 0.0, -90.0],
            [95.0, 0.0, -20.0],
            [120.0, 0.0, 0.0],
            [r, 0.0, 0.0],
        ];
        (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect()
    };

    // With all opt-in fixes enabled, every radius from 1e-2 down to 0 (straddling the
    // sub-tolerance circle-collapse boundary around tol / (4 * sqrt(2)) ≈ 1.768e-6) must
    // yield one valid manifold solid with the exact Pappus volume (#31024).
    rig_fixes();
    for r in [
        1e-2, 1e-3, 1e-4, 1e-5, 2e-6, 1.768e-6, 1.767e-6, 1.7e-6, 1e-6, 7e-7, 6e-7, 5e-7, 1e-7,
        1e-9, 0.0,
    ] {
        let body = revolve(&four_line_profile(r), [0.0; 3], Z, TAU, true)
            .unwrap_or_else(|e| panic!("revolve failed for r={r:e}: {e:?}"));
        let rep = body.check(CheckLevel::All).unwrap();
        assert!(rep.is_valid(), "revolve invalid for r={r:e}: {}", rep.text);
        assert!(body.is_manifold_solid().unwrap(), "r={r:e} not manifold");
        assert_eq!(body.solid_count().unwrap(), 1, "r={r:e} solid count");
        let vol = body.volume(1e-7).unwrap();
        let want = expected_volume(r);
        assert!(
            rel(vol, want) < 1e-6,
            "r={r:e}: volume {vol} != expected {want}"
        );
    }

    // A closed 3-line triangle with a single vertex inside the collapse band (no vertical
    // axis edge and no planar cap) must also snap both slanted cones cleanly to the axis.
    for r in [1e-4, 1e-6, 5e-7, 0.0] {
        let p = [[r, 0.0, 0.0], [20.0, 0.0, -10.0], [20.0, 0.0, 10.0]];
        let tri: Vec<Curve> = (0..3)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 3],
            })
            .collect();
        let body = revolve(&tri, [0.0; 3], Z, TAU, true)
            .unwrap_or_else(|e| panic!("triangle revolve failed for r={r:e}: {e:?}"));
        let rep = body.check(CheckLevel::All).unwrap();
        assert!(
            rep.is_valid(),
            "triangle revolve invalid for r={r:e}: {}",
            rep.text
        );
        assert!(
            body.is_manifold_solid().unwrap(),
            "tri r={r:e} not manifold"
        );
        assert_eq!(body.solid_count().unwrap(), 1, "tri r={r:e} solid count");
        // Cylinder of radius 20, height 20 minus two frustums of height 10 from r to 20.
        let frustum = (PI * 10.0 / 3.0) * (r * r + 20.0 * r + 20.0 * 20.0);
        let want = PI * 20.0 * 20.0 * 20.0 - 2.0 * frustum;
        let vol = body.volume(1e-7).unwrap();
        assert!(
            rel(vol, want) < 1e-5,
            "tri r={r:e}: volume {vol} != expected {want}"
        );
    }

    // The sub-tolerance collapse also keeps the revolved solid valid without opt-in fixes.
    session::set_thread_fixes([]).unwrap();
    for r in [1.7e-6, 1e-6, 5e-7, 0.0] {
        let body = revolve(&four_line_profile(r), [0.0; 3], Z, TAU, true)
            .unwrap_or_else(|e| panic!("no-fixes revolve failed for r={r:e}: {e:?}"));
        let rep = body.check(CheckLevel::All).unwrap();
        assert!(
            rep.is_valid(),
            "no-fixes revolve invalid for r={r:e}: {}",
            rep.text
        );
        assert!(body.is_manifold_solid().unwrap());
        assert_eq!(body.solid_count().unwrap(), 1);
        let vol = body.volume(1e-7).unwrap();
        let want = expected_volume(r);
        assert!(
            rel(vol, want) < 1e-6,
            "no-fixes r={r:e}: volume {vol} != expected {want}"
        );
    }
}

/// #31025: circular rims of round holes extruded through a planar plate must be bounded
/// against their coaxial cylinder walls in closed form (`0` bisection pieces) rather than
/// falling through to ~2,460-piece bisection per rim.
#[test]
fn extruded_round_hole_rims_bound_against_cylinder_walls_in_zero_pieces() {
    use solidcore::curve::curve::p2::CurveKind;
    use solidcore::query::curve_surface_gap::curve_face_gap_bound_within_counted;
    use solidcore::topology::{edge, edgeuse::p3::fit_tolerance};
    use solidcore_ops::session;

    rig_fixes();

    let plate = |w: f64, h: f64, n: usize| {
        let mut curves = vec![
            Curve::Line {
                start: [0.0, 0.0, 0.0],
                end: [w, 0.0, 0.0],
            },
            Curve::Line {
                start: [w, 0.0, 0.0],
                end: [w, h, 0.0],
            },
            Curve::Line {
                start: [w, h, 0.0],
                end: [0.0, h, 0.0],
            },
            Curve::Line {
                start: [0.0, h, 0.0],
                end: [0.0, 0.0, 0.0],
            },
        ];
        let (dx, dy) = (w / (n as f64 + 1.0), h / (n as f64 + 1.0));
        for i in 1..=n {
            for j in 1..=n {
                curves.push(Curve::Arc {
                    center: [i as f64 * dx, j as f64 * dy, 0.0],
                    axis: [0.0, 0.0, -1.0],
                    reference: [1.0, 0.0, 0.0],
                    radius: 3.0,
                    start: 0.0,
                    end: TAU,
                });
            }
        }
        curves
    };

    for (w, h, n) in [
        (600.0, 300.0, 1usize),
        (600.0, 300.0, 3),
        (600.0, 300.0, 10),
    ] {
        let profile = plate(w, h, n);
        let body = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            10.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let chk = body.check(CheckLevel::All).unwrap();
        assert!(chk.is_valid(), "{w}x{h} {n}x{n}: {}", chk.text);
        let holes = n * n;
        assert_eq!(body.counts().unwrap()[0], 6 + holes);
        let want = w * h * 10.0 - (holes as f64) * PI * 9.0 * 10.0;
        let vol = body.volume(1e-8).unwrap();
        assert!(
            (vol - want).abs() <= 1e-6 * want,
            "{w}x{h} {n}x{n}: vol={vol} != want={want}"
        );
        // Every circular rim edge against its coaxial Cone face must prove its gap in 0 pieces.
        let mut checked_cone_rims = 0usize;
        session::with_body("rims", &body, |k, brep| {
            for e in brep.edge_list().to_vec() {
                let rec = brep.edge(e)?.clone();
                let Some(CurveKind::Ellipse(circle)) =
                    rec.curve.as_ref().map(solidcore::curve::curve::Curve::kind)
                else {
                    continue;
                };
                let fit = fit_tolerance(k, brep, e)?;
                for f in edge::faces(brep, e, None)? {
                    let is_cone = brep.face(f)?.surface.as_ref().is_some_and(|s| {
                        matches!(s.kind(), solidcore::surface::surface::SurfaceKind::Cone(_))
                    });
                    if !is_cone {
                        continue;
                    }
                    let (gap, pieces) = curve_face_gap_bound_within_counted(
                        k,
                        brep,
                        f,
                        circle.base(),
                        [rec.interval.min(), rec.interval.max()],
                        1e-3 * fit,
                        [rec.tolerance, f64::INFINITY],
                    )?;
                    assert_eq!(
                        pieces, 0,
                        "{w}x{h} {n}x{n}: rim {e:?} against cone {f:?} fell back to {pieces} bisection pieces (gap={gap:?})"
                    );
                    assert!(
                        gap.is_some_and(|g| g <= rec.tolerance),
                        "{w}x{h} {n}x{n}: rim {e:?} gap {gap:?} exceeded tol {}",
                        rec.tolerance
                    );
                    checked_cone_rims += 1;
                }
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(checked_cone_rims, 2 * holes);
    }
}

/// #31030: uncapped linear sweeps orient every wall along `t x d`, regardless of whether
/// `linear_sweep_arc_is_cylinder` is enabled, which direction the arc or circle is swept,
/// or which curve of a multi-curve loop is listed first.
#[test]
fn open_arc_and_circle_extrude_walls_follow_tangent_cross_sweep_direction() {
    use solidcore::kernel::UpstreamFixes;
    use solidcore_ops::session;

    let normal_at = |sheet: &Body, p: [f64; 3]| {
        let faces = sheet.own_order();
        (0..faces.faces.len())
            .find_map(|f| sheet.face_normal_at_point(&faces, f, p).unwrap())
            .unwrap_or_else(|| panic!("no face at {p:?}"))
            .value
    };

    // 1. "D" loop: CCW half circle from (5, 0) to (-5, 0) + diameter line (-5, 0) -> (5, 0).
    //    For sweep +z: t x d points out of the D (+y on arc top, -y on diameter).
    //    For sweep -z: t x d points into the D (-y on arc top, +y on diameter).
    let half_arc = Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start: 0.0,
        end: PI,
    };
    let q1 = Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start: 0.0,
        end: FRAC_PI_2,
    };
    let q2 = Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start: FRAC_PI_2,
        end: PI,
    };
    let diameter = Curve::Line {
        start: [-5.0, 0.0, 0.0],
        end: [5.0, 0.0, 0.0],
    };

    for fixes in [
        &[][..],
        &["linear_sweep_arc_is_cylinder"][..],
        UpstreamFixes::NAMES,
    ] {
        session::set_thread_fixes(fixes.iter().copied()).unwrap();
        for (tag, profile) in [
            ("arc, line", vec![half_arc.clone(), diameter.clone()]),
            ("line, arc", vec![diameter.clone(), half_arc.clone()]),
            (
                "two arcs, line",
                vec![q1.clone(), q2.clone(), diameter.clone()],
            ),
            (
                "line, two arcs",
                vec![diameter.clone(), q1.clone(), q2.clone()],
            ),
        ] {
            for dz in [1.0_f64, -1.0] {
                let sheet = extrude(
                    &profile,
                    [0.0, 0.0, dz],
                    4.0,
                    0.0,
                    DraftCorner::Curvature,
                    false,
                )
                .unwrap();
                let chk = sheet.check(CheckLevel::All).unwrap();
                assert!(
                    chk.is_valid(),
                    "fixes={fixes:?} {tag} dz={dz}: {}",
                    chk.text
                );
                let on_arc = normal_at(&sheet, [0.0, 5.0, 2.0 * dz]);
                let on_line = normal_at(&sheet, [1.0, 0.0, 2.0 * dz]);
                assert!(
                    (on_arc[1] - dz).abs() < 1e-6,
                    "fixes={fixes:?} {tag} dz={dz}: arc normal {on_arc:?}, expected y={dz:+.1}"
                );
                assert!(
                    (on_line[1] + dz).abs() < 1e-6,
                    "fixes={fixes:?} {tag} dz={dz}: line normal {on_line:?}, expected y={:+.1}",
                    -dz
                );
            }
        }

        // 2. Single quarter arc and single full circle: all four (arc axis sign x sweep sign)
        //    combinations must face t x d = (axis_z * dz) * r_hat.
        for (kind, end_angle) in [("quarter arc", FRAC_PI_2), ("full circle", TAU)] {
            for axis_z in [1.0_f64, -1.0] {
                let arc = Curve::Arc {
                    center: [0.0; 3],
                    axis: [0.0, 0.0, axis_z],
                    reference: [1.0, 0.0, 0.0],
                    radius: 5.0,
                    start: 0.0,
                    end: end_angle,
                };
                for dz in [1.0_f64, -1.0] {
                    let sheet = extrude(
                        std::slice::from_ref(&arc),
                        [0.0, 0.0, dz],
                        4.0,
                        0.0,
                        DraftCorner::Curvature,
                        false,
                    )
                    .unwrap();
                    let chk = sheet.check(CheckLevel::All).unwrap();
                    assert!(
                        chk.is_valid(),
                        "fixes={fixes:?} {kind} axis_z={axis_z} dz={dz}: {}",
                        chk.text
                    );
                    let mid_angle = 0.5 * end_angle;
                    let r_x = det::cos(mid_angle);
                    let r_y = axis_z * det::sin(mid_angle);
                    let pt = [5.0 * r_x, 5.0 * r_y, 2.0 * dz];
                    let n = normal_at(&sheet, pt);
                    let want = axis_z * dz;
                    let radial = n[0] * r_x + n[1] * r_y;
                    assert!(
                        (radial - want).abs() < 1e-6,
                        "fixes={fixes:?} {kind} axis_z={axis_z} dz={dz}: normal {n:?}, radial={radial:+.4}, expected {want:+.1}"
                    );
                }
            }
        }
    }
}

#[test]
fn issue_36175_curve_sweep_along_offset_corner_and_gently_curved_rounded_rect() {
    solidcore_ops::session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let r = 3.8_f64;
    let k = r * 4.0 * (2.0_f64.sqrt() - 1.0) / 3.0;
    let bez = |p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], p3: [f64; 2]| Curve::Nurbs {
        degree: 3,
        points: vec![
            [p0[0], p0[1], 29.0, 1.0],
            [p1[0], p1[1], 29.0, 1.0],
            [p2[0], p2[1], 29.0, 1.0],
            [p3[0], p3[1], 29.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let profile = polygon(&[
        [0.0, -20.0, 29.0],
        [0.0, -18.8, 29.0],
        [0.0, -18.8, 33.0],
        [0.0, -20.0, 33.0],
    ]);
    // Exact ring volume for 52x40 outer (r=5) minus 49.6x37.6 inner (r=3.8), height 4:
    // 823.90 mm³ (cubic Bezier quarter-circle approximation adds +0.016 mm³).
    let expected = 823.9168_f64;

    // 1. Sub-micron endpoint offsets on 3 corners (as produced by shelling a two-step block).
    let eps0 = 3.0e-7_f64;
    let eps1 = 1.6e-7_f64;
    let path_offset = vec![
        line([0.0, -18.8, 29.0], [21.0, -18.8, 29.0]),
        bez(
            [21.0, -18.8 + eps0],
            [21.0 + k, -18.8],
            [24.8, -15.0 - k],
            [24.8 - eps1, -15.0],
        ),
        line([24.8, -15.0, 29.0], [24.8, 15.0, 29.0]),
        bez(
            [24.8 - eps0, 15.0],
            [24.8, 15.0 + k],
            [21.0 + k, 18.8],
            [21.0, 18.8 - eps1],
        ),
        line([21.0, 18.8, 29.0], [-21.0, 18.8, 29.0]),
        bez(
            [-21.0, 18.8],
            [-21.0 - k, 18.8],
            [-24.8, 15.0 + k],
            [-24.8, 15.0],
        ),
        line([-24.8, 15.0, 29.0], [-24.8, -15.0, 29.0]),
        bez(
            [-24.8 + eps0, -15.0],
            [-24.8, -15.0 - k],
            [-21.0 - k, -18.8],
            [-21.0, -18.8 + eps1],
        ),
        line([-21.0, -18.8, 29.0], [0.0, -18.8, 29.0]),
    ];
    let (body, _) = curve_sweep(
        &profile,
        &path_offset,
        SweepFrame::Follow,
        true,
        Contract::Proved,
    )
    .unwrap();
    let vol = body.volume(1e-6).unwrap();
    let (rec, _) = body.to_record().unwrap();
    assert!(
        (vol - expected).abs() < 0.05,
        "offset-corner sweep volume {vol} vs expected {expected}"
    );
    assert_eq!(rec.faces.len(), 36);

    // 2. Gently curved (2e-6 mm sagitta) straight sides kept inside a single curved piece.
    let path_gently_curved = vec![
        line([0.0, -18.8, 29.0], [21.0, -18.8, 29.0]),
        bez(
            [21.0, -18.8],
            [21.0 + k, -18.8],
            [24.8, -15.0 - k],
            [24.8, -15.0],
        ),
        bez(
            [24.8, -15.0],
            [24.8 - 2e-6, -5.0],
            [24.8 - 2e-6, 5.0],
            [24.8, 15.0],
        ),
        bez(
            [24.8, 15.0],
            [24.8, 15.0 + k],
            [21.0 + k, 18.8],
            [21.0, 18.8],
        ),
        bez(
            [21.0, 18.8],
            [7.0, 18.8 - 2e-6],
            [-7.0, 18.8 - 2e-6],
            [-21.0, 18.8],
        ),
        bez(
            [-21.0, 18.8],
            [-21.0 - k, 18.8],
            [-24.8, 15.0 + k],
            [-24.8, 15.0],
        ),
        line([-24.8, 15.0, 29.0], [-24.8, -15.0, 29.0]),
        bez(
            [-24.8, -15.0],
            [-24.8, -15.0 - k],
            [-21.0 - k, -18.8],
            [-21.0, -18.8],
        ),
        bez(
            [-21.0, -18.8],
            [-14.0, -18.8 + 2e-6],
            [-7.0, -18.8 + 2e-6],
            [0.0, -18.8],
        ),
    ];
    let (body2, _) = curve_sweep(
        &profile,
        &path_gently_curved,
        SweepFrame::Follow,
        true,
        Contract::Proved,
    )
    .unwrap();
    let vol2 = body2.volume(1e-6).unwrap();
    assert!(
        (vol2 - expected).abs() < 0.05,
        "gently-curved-side sweep volume {vol2} vs expected {expected}"
    );
}

/// #31048. The tangents at the join point in different directions for both a right
/// angle and a turn of atan(1/10). The same corner can be inside one degree-one spline.
#[test]
fn a_sweep_turning_with_a_bent_linear_path_is_refused_by_name() {
    rig_fixes();
    let join = [10.0, 0.0, 0.0];
    let right = [line([0.0; 3], join), line(join, [10.0, 10.0, 0.0])];
    let shallow = [line([0.0; 3], join), line(join, [20.0, 1.0, 0.0])];
    let spline = [Curve::Nurbs {
        degree: 1,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [10.0, 0.0, 0.0, 1.0],
            [10.0, 10.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
    }];
    let straight = [line([0.0; 3], join), line(join, [20.0, 0.0, 0.0])];
    for frame in [SweepFrame::Follow, SweepFrame::Upright(Z)] {
        sweep_placed(&rod(), &straight, frame, true).unwrap();
    }
    for path in [&right[..], &shallow[..], &spline[..]] {
        for frame in [SweepFrame::Follow, SweepFrame::Upright(Z)] {
            let e = sweep_placed(&rod(), path, frame, true).unwrap_err();
            assert!(!e.is_generic_kernel_failure(), "{frame:?} {path:?}: {e:?}");
            assert!(
                matches!(e, Error::Refused { reason, .. } if reason.contains("straight path")),
                "{frame:?} {path:?}: {e}"
            );
            let code = solidcore_ops::session::take_failure_code().unwrap();
            assert_eq!(code.call, "sweep");
            assert_ne!(code.kind, solidcore_ops::FailureCode::OPS);
        }
    }
}

/// #31048: the calls of the issue reach ops with the kernel's refusal still on them, so each is
/// refused by name and not as a bare status.
#[test]
fn a_capped_turn_about_an_axis_square_to_its_profile_is_refused_by_name() {
    rig_fixes();
    let disc = vec![circle(
        [5.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        1.0,
    )];
    for angle in [FRAC_PI_2, TAU] {
        let e = revolve(&disc, [0.0; 3], [0.0, 0.0, 1.0], angle, true).unwrap_err();
        assert_eq!(e, Error::AxisNormalToProfile, "angle {angle}");
    }
}

#[test]
fn a_loft_from_a_holed_section_to_a_plain_one_is_refused_by_name() {
    rig_fixes();
    let mut holed = square(-5.0, -5.0, 10.0, 0.0);
    holed.push(circle([0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], 2.0));
    let e = loft(&[holed, square(-5.0, -5.0, 10.0, 10.0)], 1, true).unwrap_err();
    assert_eq!(e, Error::SectionLayersDiffer { first: 2, this: 1 });
}

/// #31749: a full-turn revolve of a right triangle or rectangle leaving a tiny hole
/// (`0.0001..0.0005` mm in radius) far from the origin (`(50_000, 50_000, 0)` and
/// `(100_000, -200_000, 50_000)`) must build one valid solid (`CheckLevel::All`) matching
/// the exact Pappus volume, without `status 1005` or `SmTrimmingTools::Test #3 Loop Orientation`.
#[test]
fn issue_31749_revolve_tiny_hole_far_from_origin() {
    use solidcore_ops::session;

    struct Placement<'a> {
        label: &'a str,
        origin: [f64; 3],
        x_dir: [f64; 3],
        y_dir: [f64; 3],
        axis_dir: [f64; 3],
        radii: &'a [f64],
    }

    let origin0 = [0.0, 0.0, 0.0];
    let mid = [50_000.0, 50_000.0, 0.0];
    let far = [100_000.0, -200_000.0, 50_000.0];

    let placements = [
        Placement {
            label: "origin-z",
            origin: origin0,
            x_dir: [1.0, 0.0, 0.0],
            y_dir: [0.0, 0.0, -1.0],
            axis_dir: [0.0, 0.0, 1.0],
            radii: &[0.0002],
        },
        Placement {
            label: "50k-z",
            origin: mid,
            x_dir: [1.0, 0.0, 0.0],
            y_dir: [0.0, 0.0, -1.0],
            axis_dir: [0.0, 0.0, 1.0],
            radii: &[0.00015, 0.0002, 0.0003, 0.0005, 0.001],
        },
        Placement {
            label: "far-z",
            origin: far,
            x_dir: [1.0, 0.0, 0.0],
            y_dir: [0.0, 0.0, -1.0],
            axis_dir: [0.0, 0.0, 1.0],
            radii: &[0.00015, 0.0002, 0.0003, 0.0005, 0.001],
        },
        Placement {
            label: "far-x",
            origin: far,
            x_dir: [0.0, 1.0, 0.0],
            y_dir: [1.0, 0.0, 0.0],
            axis_dir: [1.0, 0.0, 0.0],
            radii: &[0.0001, 0.0002, 0.0003],
        },
    ];

    let lift = |o: [f64; 3], x: [f64; 3], y: [f64; 3], u: f64, v: f64| -> [f64; 3] {
        [
            o[0] + u * x[0] + v * y[0],
            o[1] + u * x[1] + v * y[1],
            o[2] + u * x[2] + v * y[2],
        ]
    };

    let profiles: &[(&str, &[[f64; 2]], f64, f64)] = &[
        (
            "triangle",
            &[[0.0, 0.0], [15.0, 0.0], [0.0, -20.0]],
            150.0,
            5.0,
        ),
        (
            "rectangle",
            &[[0.0, 0.0], [15.0, 0.0], [15.0, -20.0], [0.0, -20.0]],
            300.0,
            7.5,
        ),
    ];

    let mut failures = Vec::new();
    let fix_sets: [(&str, Vec<&str>); 2] = [
        ("solidcraft", solidcraft_fixes::solidcraft_fix_names()),
        ("all_on", solidcore::kernel::UpstreamFixes::NAMES.to_vec()),
    ];
    for (fix_label, fixes) in &fix_sets {
        session::set_thread_fixes(fixes.iter().copied()).unwrap();
        for &(pname, pts2, area, centroid) in profiles {
            for p in &placements {
                for &r in p.radii {
                    let pts3: Vec<[f64; 3]> = pts2
                        .iter()
                        .map(|&[u, v]| lift(p.origin, p.x_dir, p.y_dir, u + r, v))
                        .collect();
                    let profile = polygon(&pts3);
                    let want_vol = TAU * (r + centroid) * area;
                    let tag = format!("fixes={fix_label} {pname} {} r={r}", p.label);
                    match revolve(&profile, p.origin, p.axis_dir, TAU, true) {
                        Ok(body) => {
                            let chk = body.check(CheckLevel::All).unwrap();
                            if !chk.is_valid() {
                                failures.push(format!("{tag}: invalid:\n{}", chk.text));
                                continue;
                            }
                            let solids = body.solid_count().unwrap();
                            if solids != 1 {
                                failures.push(format!("{tag}: solids={solids}, want 1"));
                                continue;
                            }
                            let vol = body.volume(1e-7).unwrap();
                            if !vol.is_finite() || (vol - want_vol).abs() > 1e-9 * want_vol {
                                failures.push(format!("{tag}: vol={vol:.9}, want={want_vol:.9}"));
                            }
                        }
                        Err(e) => failures.push(format!("{tag}: err={e:?}")),
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "#31749 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn planar_faces_single_loop_off_origin_sliver_with_sub_tolerance_gap() {
    let thin = |z: f64, gap: f64| {
        vec![
            line([0.0, 0.0, z], [7.0, 0.0, z]),
            line([7.0, 0.0, z], [7.0, 1e-4, z]),
            line([7.0, 1e-4, z], [0.0, gap, z]),
        ]
    };
    let wide = |z: f64, gap: f64| {
        vec![
            line([0.0, 0.0, z], [7.0, 0.0, z]),
            line([7.0, 0.0, z], [3.0, 4.0, z]),
            line([3.0, 4.0, z], [0.0, gap, z]),
        ]
    };
    for (label, curves) in [
        ("thin z=0 gap=5e-6", thin(0.0, 5e-6)),
        ("thin z=21 gap=0", thin(21.0, 0.0)),
        ("wide z=21 gap=5e-6", wide(21.0, 5e-6)),
        ("thin z=21 gap=5e-6", thin(21.0, 5e-6)),
        ("thin z=1e4 gap=5e-6", thin(1e4, 5e-6)),
    ] {
        let body = planar_faces(&curves).unwrap_or_else(|e| panic!("{label}: {e:?}"));
        let chk = body.check(CheckLevel::All).unwrap();
        assert!(chk.is_valid(), "{label}: invalid:\n{}", chk.text);
    }
}

/// The half-disc has area pi*r^2/2 and centroid radius g + 4*r/(3*pi).
/// Pappus therefore gives 4*pi*r^3/3 + pi^2*r^2*g, independent of placement.
#[test]
fn revolve_half_disc_near_axis_is_translation_invariant() {
    rig_fixes();
    for origin in [[0.0; 3], [1000.0; 3], [100000.0, -200000.0, 50000.0]] {
        for gap in [0.00002, 0.00003, 0.0001] {
            let [x, y, z] = origin;
            let radius = 15.0;
            let profile = vec![
                Curve::Arc {
                    center: [x + gap, y, z + radius],
                    axis: [0.0, -1.0, 0.0],
                    reference: [0.0, 0.0, -1.0],
                    radius,
                    start: 0.0,
                    end: PI,
                },
                line([x + gap, y, z + 2.0 * radius], [x + gap, y, z]),
            ];
            let body = revolve(&profile, origin, Z, TAU, true)
                .unwrap_or_else(|e| panic!("origin={origin:?}, gap={gap}: {e:?}"));
            let report = body.check(CheckLevel::All).unwrap();
            assert!(
                report.is_valid(),
                "origin={origin:?}, gap={gap}: {}",
                report.text
            );
            assert!(body.is_manifold_solid().unwrap());
            assert_eq!(body.solid_count().unwrap(), 1);
            let expected = 4.0 * PI * radius.powi(3) / 3.0 + PI * PI * radius * radius * gap;
            let volume = body.volume(1e-7).unwrap();
            assert!(
                rel(volume, expected) < 1e-9,
                "origin={origin:?}, gap={gap}: volume={volume}, expected={expected}"
            );
        }
    }
}

/// Moving all sections of a loft together by any rigid translation must produce the exact same
/// solid (same volume and surface area), including mixed non-rational (square) and rational
/// (circle) sections (#33625).
#[test]
fn issue_33625_loft_volume_is_invariant_under_translation() {
    let sections_at = |shift: [f64; 3]| -> Vec<Vec<Curve>> {
        let [dx, dy, dz] = shift;
        let sq = |hw: f64, z: f64| {
            polygon(&[
                [dx + hw, dy - hw, dz + z],
                [dx + hw, dy + hw, dz + z],
                [dx - hw, dy + hw, dz + z],
                [dx - hw, dy - hw, dz + z],
            ])
        };
        let circle_quarters = |r: f64, z: f64| -> Vec<Curve> {
            (0..4)
                .map(|i| Curve::Arc {
                    center: [dx, dy, dz + z],
                    axis: Z,
                    reference: [1.0, 0.0, 0.0],
                    radius: r,
                    start: f64::from(i) * FRAC_PI_2,
                    end: f64::from(i + 1) * FRAC_PI_2,
                })
                .collect()
        };
        vec![sq(2.0, 0.0), circle_quarters(2.0, 10.0), sq(6.0, 16.0)]
    };

    let shifts = [
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 60.0],
        [0.0, 0.0, -8.0],
        [0.0, 0.0, -16.0],
        [0.0, 0.0, 1000.0],
        [500.0, -300.0, 1000.0],
    ];

    // 1. Exact #33625 case: degree-2 capped loft.
    let mut base: Option<(f64, f64)> = None;
    for &shift in &shifts {
        let body = loft(&sections_at(shift), 2, true)
            .unwrap_or_else(|e| panic!("loft deg=2 shift={shift:?}: {e:?}"));
        let chk = body.check(CheckLevel::All).unwrap();
        assert!(chk.is_valid(), "loft deg=2 shift={shift:?}:\n{}", chk.text);
        let vol = body.volume(1e-7).unwrap();
        let area = body.area(1e-7).unwrap();
        match base {
            None => base = Some((vol, area)),
            Some((v0, a0)) => {
                assert!(
                    (vol - v0).abs() <= 1e-7 * v0,
                    "loft deg=2 shift={shift:?}: vol={vol:.9} vs origin vol={v0:.9}"
                );
                assert!(
                    (area - a0).abs() <= 1e-7 * a0,
                    "loft deg=2 shift={shift:?}: area={area:.9} vs origin area={a0:.9}"
                );
            }
        }
    }

    // 2. Conditioned loft (`loft_leaving`, which computes parameters via `sweep::skin_ends`).
    let leaves = [
        LoftLeave {
            angle: 0.0,
            strength: 1.2,
        },
        LoftLeave {
            angle: 0.0,
            strength: 1.0,
        },
    ];
    let mut base_leave: Option<(f64, f64)> = None;
    for &shift in &shifts {
        let body = loft_leaving(&sections_at(shift), 3, true, leaves, false)
            .unwrap_or_else(|e| panic!("loft_leaving shift={shift:?}: {e:?}"));
        let chk = body.check(CheckLevel::All).unwrap();
        assert!(
            chk.is_valid(),
            "loft_leaving shift={shift:?}:\n{}",
            chk.text
        );
        let vol = body.volume(1e-7).unwrap();
        let area = body.area(1e-7).unwrap();
        match base_leave {
            None => base_leave = Some((vol, area)),
            Some((v0, a0)) => {
                assert!(
                    (vol - v0).abs() <= 1e-7 * v0,
                    "loft_leaving shift={shift:?}: vol={vol:.9} vs origin vol={v0:.9}"
                );
                assert!(
                    (area - a0).abs() <= 1e-7 * a0,
                    "loft_leaving shift={shift:?}: area={area:.9} vs origin area={a0:.9}"
                );
            }
        }
    }
}

use solidcore_ops::sweep::loft_strip_without_area;

/// A sheet loft's strip has no area where a curve and the matched curve of the next section lie
/// on one straight line: an L moved along its first leg (that leg's copies both on the x axis),
/// found as section 0, curve 0, also as a degree-1 NURBS and with the copies overlapping or
/// apart along the line, and within the tolerance of it. Moved along z, just past the tolerance, or
/// an arc (never on a line, even twice the same), every strip has area. Skinned at a higher
/// degree, only a whole column on the line has none.
#[test]
fn loft_strip_without_area_finds_curves_on_one_line() {
    let ell = |dx: f64| {
        vec![
            line([dx, 0.0, 0.0], [dx + 10.0, 0.0, 0.0]),
            line([dx + 10.0, 0.0, 0.0], [dx + 10.0, 10.0, 0.0]),
        ]
    };
    assert_eq!(
        loft_strip_without_area(&[ell(0.0), ell(10.0)], 1, 1e-6),
        Some((0, 0))
    );
    assert_eq!(
        loft_strip_without_area(&[ell(0.0), ell(3.0)], 1, 1e-6),
        Some((0, 0))
    );
    assert_eq!(
        loft_strip_without_area(&[ell(0.0), ell(30.0)], 1, 1e-6),
        Some((0, 0))
    );
    let up = |z: f64| {
        vec![
            line([0.0, 0.0, z], [10.0, 0.0, z]),
            line([10.0, 0.0, z], [10.0, 10.0, z]),
        ]
    };
    assert_eq!(loft_strip_without_area(&[up(0.0), up(30.0)], 1, 1e-6), None);
    // Ruled, the second strip of three sections: sections 1 and 2. Skinned at degree 2 across
    // all three, the first section's leg 30 above the others bends that strip off the line: it
    // has area. Three copies of the leg on the x axis: the whole column, section 0.
    assert_eq!(
        loft_strip_without_area(&[up(30.0), ell(0.0), ell(10.0)], 1, 1e-6),
        Some((1, 0))
    );
    assert_eq!(
        loft_strip_without_area(&[up(30.0), ell(0.0), ell(10.0)], 2, 1e-6),
        None
    );
    assert_eq!(
        loft_strip_without_area(&[ell(0.0), ell(10.0), ell(20.0)], 2, 1e-6),
        Some((0, 0))
    );
    let nurbs = |dx: f64| Curve::Nurbs {
        degree: 1,
        points: vec![[dx, 0.0, 0.0, 1.0], [dx + 10.0, 0.0, 0.0, 1.0]],
        knots: vec![0.0, 0.0, 1.0, 1.0],
    };
    assert_eq!(
        loft_strip_without_area(&[vec![nurbs(0.0)], vec![nurbs(10.0)]], 1, 1e-6),
        Some((0, 0))
    );
    // Within the tolerance of the line, and just past it.
    assert_eq!(
        loft_strip_without_area(
            &[
                vec![line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0])],
                vec![line([10.0, 5e-7, 0.0], [20.0, 5e-7, 0.0])]
            ],
            1,
            1e-6
        ),
        Some((0, 0))
    );
    assert_eq!(
        loft_strip_without_area(
            &[
                vec![line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0])],
                vec![line([10.0, 4e-6, 0.0], [20.0, 4e-6, 0.0])]
            ],
            1,
            1e-6
        ),
        None
    );
    let arc = || vec![arc5([1.0, 0.0, 0.0], 0.0, PI)];
    assert_eq!(loft_strip_without_area(&[arc(), arc()], 1, 1e-6), None);
}

/// A sheet loft whose section slides along one of its own straight lines
/// (tangency-labs/solidcraft#32998): the strip between that line's two copies is a line, so it
/// gets no face, and the strips beside it are made and traced as they are without it. It failed
/// with a bare status 1001. An L slid by `d` along its first leg leaves the 10 by `d` strip of the
/// second (also where the legs differ in length: 10 by 8), at degree 2 through three of them the
/// 10 by 20 one; a staircase slid along its treads leaves its two risers' strips, 5 by 4 and 7 by
/// 4, and a U slid along its middle its two sides', apart. Two squares hinged on their common
/// side leave two triangles of 50 and the far side, 10 by 10 sqrt 2. Two sections on one line
/// have no strip with an area, and are still refused.
#[test]
fn a_loft_sheet_leaves_out_a_strip_on_a_line() {
    // the sections, the degree, the area and the columns that make a face
    type Case = (&'static str, Vec<Vec<Curve>>, u32, f64, Vec<usize>);
    rig_fixes();
    let chain = |pts: &[[f64; 2]], d: f64| -> Vec<Curve> {
        pts.windows(2)
            .map(|w| line([w[0][0] + d, w[0][1], 0.0], [w[1][0] + d, w[1][1], 0.0]))
            .collect()
    };
    let ell = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
    let short = [[0.0, 0.0], [8.0, 0.0], [8.0, 10.0]];
    let stairs = [
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 5.0],
        [20.0, 5.0],
        [20.0, 12.0],
    ];
    let u = [[0.0, 10.0], [0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
    let base = polygon(&[
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ]);
    let up = polygon(&[
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 0.0, 10.0],
        [0.0, 0.0, 10.0],
    ]);
    let cases: Vec<Case> = vec![
        (
            "an L by its leg",
            vec![chain(&ell, 0.0), chain(&ell, 10.0)],
            1,
            100.0,
            vec![1],
        ),
        (
            "an L by less",
            vec![chain(&ell, 0.0), chain(&ell, 3.0)],
            1,
            30.0,
            vec![1],
        ),
        (
            "an L back over its leg",
            vec![chain(&ell, 0.0), chain(&ell, -4.0)],
            1,
            40.0,
            vec![1],
        ),
        (
            "legs of two lengths",
            vec![chain(&ell, 0.0), chain(&short, 10.0)],
            1,
            80.0,
            vec![1],
        ),
        (
            "three Ls",
            vec![chain(&ell, 0.0), chain(&ell, 10.0), chain(&ell, 20.0)],
            2,
            200.0,
            vec![1],
        ),
        (
            "stairs",
            vec![chain(&stairs, 0.0), chain(&stairs, 4.0)],
            1,
            48.0,
            vec![1, 3],
        ),
        (
            "a U by its middle",
            vec![chain(&u, 0.0), chain(&u, 3.0)],
            1,
            60.0,
            vec![0, 2],
        ),
        (
            "a hinge",
            vec![base, up],
            1,
            100.0 + 100.0 * 2f64.sqrt(),
            vec![1, 2, 3],
        ),
    ];
    for (case, sections, degree, area, columns) in cases {
        let n = sections[0].len();
        let (b, sources) = loft_sheet(&sections, degree).unwrap_or_else(|e| panic!("{case}: {e}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{case}: {}", report.text);
        assert!(rel(b.area(1e-9).unwrap(), area) < 1e-9, "{case}");
        let mut made: Vec<usize> = Vec::new();
        for curves in sources.unwrap_or_else(|| panic!("{case}: not traced")) {
            let k = curves[0];
            let column: Vec<usize> = (0..sections.len()).map(|s| s * n + k).collect();
            assert_eq!(curves, column, "{case}");
            made.push(k);
        }
        made.sort_unstable();
        assert_eq!(made, columns, "{case}: the strips with an area");
    }
    let on_x = |d: f64| vec![line([d, 0.0, 0.0], [d + 10.0, 0.0, 0.0])];
    assert!(loft_sheet(&[on_x(0.0), on_x(10.0)], 1).is_err());
}

/// Where a strip on a line is left out and one wall is left, that wall is the loft's only one, so
/// the check for a loft that folds (tangency-labs/solidcraft#33629) judges it. An L whose second
/// leg runs down where the first section's runs up: every ruling between the two legs passes the
/// line of the first ones, and the loft is refused as folding. Two half discs of radius 5 hinged
/// on their straight side: the wall between the arcs narrows to a point at both ends without
/// folding, and builds. It is `(5 cos t, 5 (1 - u) sin t, 5 u sin t)`, so its area is 25 times the
/// integral of `sqrt(2 - x^2)` over x from -1 to 1, 25 (1 + pi / 2). Two lines on one line have no
/// strip with an area. Run the other way, or centred on the first, the second one can still get a
/// face (where a direction of the surface vanishes, the kernel does not take it for a curve): then
/// the full check, which a caller asks for, refuses the sheet.
#[test]
fn a_loft_sheet_left_with_one_wall_is_refused_only_where_that_wall_folds() {
    rig_fixes();
    let ell = |x: f64, leg: f64| {
        vec![
            line([x, 0.0, 0.0], [x + 10.0, 0.0, 0.0]),
            line([x + 10.0, 0.0, 0.0], [x + 10.0, leg, 0.0]),
        ]
    };
    assert_eq!(
        loft_sheet(&[ell(0.0, 10.0), ell(10.0, -4.0)], 1).err(),
        Some(Error::Refused {
            operation: "loft",
            reason: "the loft's walls fold",
        })
    );
    let half = |axis: [f64; 3]| {
        vec![
            line([-5.0, 0.0, 0.0], [5.0, 0.0, 0.0]),
            Curve::Arc {
                center: [0.0; 3],
                axis,
                reference: [1.0, 0.0, 0.0],
                radius: 5.0,
                start: 0.0,
                end: PI,
            },
        ]
    };
    let (b, sources) = loft_sheet(&[half(Z), half([0.0, -1.0, 0.0])], 1).unwrap();
    assert_eq!(sources, Some(vec![vec![1, 3]]));
    assert!(rel(b.area(1e-9).unwrap(), 25.0 * (1.0 + FRAC_PI_2)) < 1e-6);
    let on_x = |a: f64, b: f64| vec![line([a, 0.0, 0.0], [b, 0.0, 0.0])];
    for second in [on_x(10.0, 0.0), on_x(20.0, 10.0), on_x(2.0, 8.0)] {
        if let Ok((b, _)) = loft_sheet(&[on_x(0.0, 10.0), second.clone()], 1) {
            let sound = b
                .check(CheckLevel::All)
                .is_ok_and(|report| report.is_valid());
            assert!(!sound, "a sheet on one line, to {second:?}");
        }
    }
}

/// A loft sheet between two opposite-running coplanar lines forms a self-crossing
/// bowtie ruled surface (`S(u, v) = (1 - u) * L0(v) + u * L1(v)` with `S_u × S_v = 0`
/// along `u = 0.5`) and must be refused rather than returning an invalid zero-area face (#33629).
#[test]
fn issue_33629_loft_sheet_refuses_self_crossing_bowtie() {
    let assert_fold_refused = |label: &str, sections: &[Vec<Curve>], degree: u32| {
        let err = loft_sheet(sections, degree)
            .expect_err(&format!("{label}: folded loft_sheet must be refused"));
        assert!(
            matches!(
                err,
                Error::Refused {
                    operation: "loft",
                    reason: "the loft's walls fold",
                }
            ),
            "{label}: expected loft fold refusal, got {err:?}"
        );
    };

    let a = vec![line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0])];
    let b_opposite = vec![line([10.0, 0.0, 5.0], [0.0, 0.0, 5.0])];
    assert_fold_refused("opposite coplanar lines", &[a.clone(), b_opposite], 1);

    // Parallel opposite lines shifted out of plane still pinch along u = 0.5.
    let b_shifted_opposite = vec![line([10.0, 1.0, 5.0], [0.0, 1.0, 5.0])];
    assert_fold_refused(
        "opposite parallel lines shifted in Y",
        &[a.clone(), b_shifted_opposite],
        1,
    );

    // Angled coplanar crossing lines fold along 80u + 20v = 50 inside (0,1)^2.
    let b_angled_crossing = vec![line([10.0, 0.0, 5.0], [0.0, 0.0, 3.0])];
    assert_fold_refused(
        "angled coplanar crossing lines",
        &[a.clone(), b_angled_crossing],
        1,
    );

    // Asymmetric opposite lines where both profiles exceed body tolerance (~1e-5) while
    // the pinch lies very near the u = 0 boundary (u = 1e-3 / (1e-3 + 1e3) ~= 1e-6).
    let a_short = vec![line([0.0, 0.0, 0.0], [1e-3, 0.0, 0.0])];
    let b_wide_opposite = vec![line([1000.0, 0.0, 5.0], [0.0, 0.0, 5.0])];
    assert_fold_refused(
        "asymmetric opposite lines folding near u=0",
        &[a_short, b_wide_opposite],
        1,
    );

    // 3-section degree-2 loft folding across opposite middle section.
    let c_same = vec![line([0.0, 0.0, 10.0], [10.0, 0.0, 10.0])];
    let b_mid_opposite = vec![line([10.0, 0.0, 5.0], [0.0, 0.0, 5.0])];
    assert_fold_refused(
        "degree-2 loft folding through opposite middle section",
        &[a.clone(), b_mid_opposite, c_same],
        2,
    );

    // Non-planar ruled loft between opposite-running parabolas folds along v = 0.5.
    let para_a = vec![Curve::Nurbs {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [5.0, 2.0, 0.0, 1.0],
            [10.0, 0.0, 0.0, 1.0],
        ],
    }];
    let para_b_opp = vec![Curve::Nurbs {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points: vec![
            [10.0, 0.0, 5.0, 1.0],
            [5.0, 2.0, 5.0, 1.0],
            [0.0, 0.0, 5.0, 1.0],
        ],
    }];
    assert_fold_refused(
        "non-planar opposite parabolas folding at midpoint",
        &[para_a, para_b_opp],
        1,
    );

    // Positive control 1: parallel same-direction lines build a valid 10 x 5 = 50 rectangle.
    let b_same = vec![line([0.0, 0.0, 5.0], [10.0, 0.0, 5.0])];
    let (rect, _) = loft_sheet(&[a.clone(), b_same], 1).expect("parallel lines should loft");
    let chk = rect.check(CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "parallel sheet invalid:\n{}", chk.text);
    let area = rect.area(1e-9).unwrap();
    assert!((area - 50.0).abs() < 1e-6, "expected area 50.0, got {area}");

    // Positive control 2: 90-degree skew lines build a valid regular hyperbolic paraboloid saddle.
    let b_skew = vec![line([0.0, 0.0, 5.0], [0.0, 10.0, 5.0])];
    let (saddle, _) = loft_sheet(&[a.clone(), b_skew], 1).expect("90-deg skew lines should loft");
    let chk = saddle.check(CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "skew saddle invalid:\n{}", chk.text);

    // Positive control 3: two lines sharing a start corner build a valid right triangle (area 50).
    let b_tri = vec![line([0.0, 0.0, 0.0], [0.0, 10.0, 0.0])];
    let (tri, _) = loft_sheet(&[a, b_tri], 1).expect("shared-corner triangle should loft");
    let chk = tri.check(CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "triangle sheet invalid:\n{}", chk.text);
    let tri_area = tri.area(1e-9).unwrap();
    assert!(
        (tri_area - 50.0).abs() < 1e-6,
        "expected triangle area 50.0, got {tri_area}"
    );

    // Positive control 4: closed Ends::Joined rectangular ring whose top/bottom planar
    // annulus faces use a legitimate seam bridge edge twice in opposite directions.
    let ring = vec![
        line([26.0, 0.0, -4.0], [34.0, 0.0, -4.0]),
        line([34.0, 0.0, -4.0], [34.0, 0.0, 4.0]),
        line([34.0, 0.0, 4.0], [26.0, 0.0, 4.0]),
        line([26.0, 0.0, 4.0], [26.0, 0.0, -4.0]),
    ];
    let m = 97_usize;
    let stations: Vec<Affine> = (0..m)
        .map(|i| {
            let a = TAU * (i as f64) / ((m - 1) as f64);
            let (s, c) = a.sin_cos();
            Affine {
                m: [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]],
                t: [0.0, 0.0, 0.0],
            }
        })
        .collect();
    let ring_body = sweep_stations(&ring, &stations, Ends::Joined)
        .expect("closed Ends::Joined planar annulus ring should build");
    let chk = ring_body.check(CheckLevel::All).unwrap();
    assert!(chk.is_valid(), "joined ring invalid:\n{}", chk.text);
    let ring_vol = ring_body.volume(1e-9).unwrap();
    let want_vol = 64.0 * TAU * 30.0;
    assert!(
        ((ring_vol - want_vol) / want_vol).abs() < 1e-5,
        "expected joined ring volume {want_vol}, got {ring_vol}"
    );
}

/// A loft between an outline and the same outline turned about the x axis. A line that crosses the
/// axis makes a wall of two triangles that touch there, one of them the other way up: refused also
/// with other walls beside it, as a sheet and as a solid (tangency-labs/solidcraft#41818). Lines
/// that end on the axis or stay on one side of it build, with the areas of flat quadrilaterals
/// and triangles.
#[test]
#[allow(clippy::disallowed_methods)] // the test's sections and closed forms
fn a_loft_whose_line_crosses_the_line_it_turns_about_is_refused_beside_other_walls() {
    let turn = 0.625_f64;
    let section = |p: &[[f64; 2]], a: f64| -> Vec<Curve> {
        let at = |q: &[f64; 2]| [q[0], q[1] * a.cos(), q[1] * a.sin()];
        p.windows(2).map(|w| line(at(&w[0]), at(&w[1]))).collect()
    };
    // the wall of a line from (0, y0) to (dx, y1) on one side of the axis: a trapezoid with the
    // parallel sides 2 y sin(a / 2)
    let wall = |dx: f64, y0: f64, y1: f64| {
        let (s, c) = (turn / 2.0).sin_cos();
        s * (y0 + y1).abs() * dx.hypot((y1 - y0) * c)
    };
    let refused = |r: Result<Body, Error>, what: &str| {
        let e = r.expect_err(what);
        assert!(
            matches!(
                e,
                Error::Refused {
                    operation: "loft",
                    reason: "the loft's walls fold"
                }
            ),
            "{what}: {e:?}"
        );
    };
    for outline in [
        vec![[-12.0, -2.8], [-11.0, 1.9], [-7.0, 5.0]],
        vec![[-7.0, 5.0], [-11.0, 1.9], [-12.0, -2.8]],
        vec![[-15.0, 3.0], [-12.0, 2.8], [-11.0, -0.1], [-7.0, -5.0]],
    ] {
        let two = [section(&outline, 0.0), section(&outline, turn)];
        refused(loft_sheet(&two, 1).map(|r| r.0), "two sections");
        let three = [&two[..], &[section(&outline, 2.0 * turn)]].concat();
        refused(loft_sheet(&three, 1).map(|r| r.0), "three sections");
    }
    let box_at = |low: f64| {
        let corners = [[0.0, low], [10.0, low], [10.0, 6.0], [0.0, 6.0], [0.0, low]];
        [section(&corners, 0.0), section(&corners, turn)]
    };
    refused(loft(&box_at(-1.0), 1, true), "a solid across the axis");
    let solid = loft(&box_at(1.0), 1, true).expect("a solid beside the axis");
    let want = 10.0 * 0.5 * turn.sin() * (36.0 - 1.0);
    let got = solid.volume(1e-9).unwrap();
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");

    for (outline, want) in [
        (
            [[-12.0, 0.5], [-11.0, 1.9], [-7.0, 5.0]],
            wall(1.0, 0.5, 1.9) + wall(4.0, 1.9, 5.0),
        ),
        (
            [[-12.0, -2.8], [-11.0, 0.0], [-7.0, 5.0]],
            wall(1.0, 2.8, 0.0) + wall(4.0, 0.0, 5.0),
        ),
    ] {
        let (sheet, _) = loft_sheet(&[section(&outline, 0.0), section(&outline, turn)], 1)
            .expect("no line crosses the axis");
        let got = sheet.area(1e-9).unwrap();
        assert!((got - want).abs() < 1e-6, "{got} vs {want}");
    }

    // a step whose edge turns round between the sections still builds
    let step = |x: f64, w: f64, h: f64| -> Vec<Curve> {
        let p = [[10.0, 0.0], [10.0, h], [w, h], [w, 10.0]];
        p.windows(2)
            .map(|q| line([x, q[0][0], q[0][1]], [x, q[1][0], q[1][1]]))
            .collect()
    };
    loft_sheet(&[step(0.0, 8.0, 5.0), step(30.0, 12.0, 7.0)], 1).expect("a step");
}

/// brep-bench's bars screwed through a rod, built as its runner builds them: a rod of radius 5
/// from z = 0 to 20 less the screw sweeps (6 a turn about z) of the bar's section by y = 0 and of
/// its faces z = ±1, and the bar where it stops, the bar 4 ≤ x ≤ 12, −1 ≤ z ≤ 1 and `y0` ≤ y ≤ `y1`. The faces' walls of the
/// tip's edge x = 4 touch the root cylinder of radius 4 along a helix, beyond half a turn: the
/// screw-wall rule (`screw_edge_run`) refused them, though the cut was right before it. Its
/// walls are straight sections' and pass it. Closed forms: the bench's
/// (`swept/short-bar-screwed-through-rod`, `square-bar-screwed-through-rod`) and its kernels'
/// agreement (`square-bar-screwed-partway-up-rod`, to 3e-11).
#[test]
#[allow(clippy::disallowed_methods)] // the test's placement and closed forms, not ops computing geometry
fn bars_screwed_through_a_rod_as_brep_bench_builds_them_are_cut_not_refused() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let lead = 6.0;
    for (name, (y0, y1), start, stop, want) in [
        (
            "short bar",
            (-1.5, 1.5),
            -90.0,
            1350.0,
            1_326.863_560_359_268_4,
        ),
        (
            "square bar",
            (-8.0, 8.0),
            -90.0,
            1350.0,
            1_300.550_213_182_866_9,
        ),
        ("partway", (-8.0, 8.0), -120.0, 600.0, 1_431.585_742_257),
    ] {
        let turned = |p: [f64; 3]| {
            let a: f64 = start * PI / 180.0;
            let (s, c) = (det::sin(a), det::cos(a));
            [
                c * p[0] - s * p[1],
                s * p[0] + c * p[1],
                p[2] + lead * start / 360.0,
            ]
        };
        let rect = |pts: [[f64; 3]; 4]| -> Vec<Curve> {
            (0..4)
                .map(|i| Curve::Line {
                    start: turned(pts[i]),
                    end: turned(pts[(i + 1) % 4]),
                })
                .collect()
        };
        let (x0, x1, z0, z1) = (4.0, 12.0, -1.0, 1.0);
        let mut rod = solidcore_ops::make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
        for section in [
            rect([[x0, 0.0, z0], [x1, 0.0, z0], [x1, 0.0, z1], [x0, 0.0, z1]]),
            rect([[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]]),
            rect([[x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0]]),
        ] {
            let tool = screw_sweep(
                &section,
                [0.0; 3],
                [0.0, 0.0, 1.0],
                lead,
                (stop - start) / 360.0,
                None,
                6e-4,
            )
            .unwrap();
            rod = boolean(rod, tool, BooleanOp::Subtract)
                .unwrap_or_else(|e| panic!("{name}: {e:?}"))
                .unwrap();
        }
        // the bar where it stops (inside the rod partway up; above it otherwise)
        let bar = make_box([x0, y0, z0], [x1 - x0, y1 - y0, z1 - z0]).unwrap();
        bar.transform(
            &solidcore_ops::affine::rotation([0.0; 3], [0.0, 0.0, 1.0], stop * PI / 180.0).unwrap(),
        )
        .unwrap();
        bar.transform(
            &solidcore_ops::affine::translation([0.0, 0.0, lead * stop / 360.0]).unwrap(),
        )
        .unwrap();
        if let Some(r) = boolean(rod.copy().unwrap(), bar, BooleanOp::Subtract)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
        {
            rod = r;
        }
        let report = rod.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{name}: {}", report.text);
        let v = rod.volume(1e-10).unwrap();
        assert!(
            (v - want).abs() <= 1e-6 * want,
            "{name}: {v} against {want}"
        );
    }
}

/// brep-bench's short bar screwed through a rod (above), its face z = 1 drawn with the tip's
/// edge bowed: a cubic from (4.045, 1.5) to (4.045, -1.5) through (4, 0), tangent to the radius
/// 4 there, so the face's wall still touches the root cylinder along a helix past half a turn.
/// The section is freeform, so the screw-wall rule (`screw_edge_run`) reads it and the cut is
/// refused by name, as main refuses it, and alike however the cubic's weights are stored: none,
/// all equal (a polynomial stored as rational), or symmetric weights 1, 3, 3, 1 (a rational
/// cubic, no conic). Only the geometry of a section, a line or an arc of a circle, passes the
/// rule, never the storage of its weights.
#[test]
#[allow(clippy::disallowed_methods)] // the test's placement, not ops computing geometry
fn a_freeform_tip_screwed_through_a_rod_is_refused_whatever_its_weights() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    let (lead, start, stop) = (6.0, -90.0_f64, 1350.0_f64);
    let turned = |p: [f64; 3]| {
        let a: f64 = start * PI / 180.0;
        let (s, c) = (det::sin(a), det::cos(a));
        [
            c * p[0] - s * p[1],
            s * p[0] + c * p[1],
            p[2] + lead * start / 360.0,
        ]
    };
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line {
        start: turned(a),
        end: turned(b),
    };
    let (x0, x1, z0, z1, y0, y1) = (4.0, 12.0, -1.0, 1.0, -1.5, 1.5);
    let root = vec![
        line([x0, 0.0, z0], [x1, 0.0, z0]),
        line([x1, 0.0, z0], [x1, 0.0, z1]),
        line([x1, 0.0, z1], [x0, 0.0, z1]),
        line([x0, 0.0, z1], [x0, 0.0, z0]),
    ];
    let tool = |section: &[Curve]| {
        screw_sweep(
            section,
            [0.0; 3],
            [0.0, 0.0, 1.0],
            lead,
            (stop - start) / 360.0,
            None,
            6e-4,
        )
        .unwrap()
    };
    let rod = solidcore_ops::make_cylinder([0.0; 3], 5.0, 20.0).unwrap();
    let rod = boolean(rod, tool(&root), BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    // the ends at x = 4 + 2.25 k; the middle control points' x so the curve passes (4, 0) at
    // t = 1/2: with weights 1, w, w, 1 the point there is (2 a + 6 w b) / (2 + 6 w) = 4
    let k = 0.02;
    let a = x0 + 2.25 * k;
    for (name, w, stored) in [
        ("polynomial", 1.0, 1.0),
        ("weights all 2", 1.0, 2.0),
        ("weights 1, 3, 3, 1", 3.0, 1.0),
    ] {
        let b = (4.0 * (2.0 + 6.0 * w) - 2.0 * a) / (6.0 * w);
        let weights = [stored, w * stored, w * stored, stored];
        let points: Vec<[f64; 4]> = [[a, y1, z1], [b, 0.5, z1], [b, -0.5, z1], [a, y0, z1]]
            .iter()
            .zip(weights)
            .map(|(&p, w)| {
                let [x, y, z] = turned(p);
                [x, y, z, w]
            })
            .collect();
        let face = vec![
            line([a, y0, z1], [x1, y0, z1]),
            line([x1, y0, z1], [x1, y1, z1]),
            line([x1, y1, z1], [a, y1, z1]),
            Curve::Nurbs {
                degree: 3,
                points,
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            },
        ];
        let got = boolean(rod.copy().unwrap(), tool(&face), BooleanOp::Subtract);
        assert!(
            matches!(
                &got,
                Err(Error::Refused { operation, .. }) if operation.contains("screw_edge_run")
            ),
            "{name}: refused by the screw-wall rule, not {:?}",
            got.as_ref().map(|r| r.as_ref().map(|b| b.volume(1e-10)))
        );
    }
}

use solidcore_ops::sweep::join_loft_piece_parts;

/// Bézier pieces of different degrees, end to end, are one B-spline of the highest degree: a
/// line from the origin to (10, 0, 0), then a quarter of the circle of radius 10 about
/// (10, 10, 0) as a rational quadratic, give one quadratic through the line's middle and the
/// quarter's end, its weights met at the joint.
#[test]
fn loft_piece_parts_of_different_degrees_join_into_one_curve() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let line = vec![[0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0, 1.0]];
    // Homogeneous: the corner (20, 0, 0) of weight 1/√2.
    let quarter = vec![
        [10.0, 0.0, 0.0, 1.0],
        [20.0 * w, 0.0, 0.0, w],
        [20.0, 10.0, 0.0, 1.0],
    ];
    let Curve::Nurbs {
        degree,
        points,
        knots,
    } = join_loft_piece_parts(&[line, quarter]).unwrap()
    else {
        panic!("a NURBS curve")
    };
    assert_eq!(degree, 2);
    assert_eq!(points.len(), 5);
    assert_eq!(knots.len(), points.len() + degree + 1);
    let at = |i: usize| [points[i][0], points[i][1], points[i][2]];
    assert_eq!(at(0), [0.0, 0.0, 0.0]);
    assert!(
        (at(1)[0] - 5.0).abs() < 1e-12 && (points[1][3] - 1.0).abs() < 1e-12,
        "{:?}",
        points[1]
    );
    assert_eq!(at(2), [10.0, 0.0, 0.0]);
    assert!(
        (at(3)[0] - 20.0).abs() < 1e-12 && (points[3][3] - w).abs() < 1e-12,
        "{:?}",
        points[3]
    );
    assert_eq!(at(4), [20.0, 10.0, 0.0]);
    assert!(join_loft_piece_parts(&[]).is_err());
    assert!(join_loft_piece_parts(&[vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, -1.0]]]).is_err());
    // A coordinate that is not a number, or infinite.
    assert!(
        join_loft_piece_parts(&[vec![[f64::NAN, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]]]).is_err()
    );
    assert!(
        join_loft_piece_parts(&[vec![[0.0, f64::INFINITY, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]]])
            .is_err()
    );
    // Weights that meet only when the second piece's are scaled past the range of the numbers.
    let heavy = vec![[0.0, 0.0, 0.0, 1e200], [1e200, 0.0, 0.0, 1e200]];
    let light = vec![[1.0, 0.0, 0.0, 1.0], [2e200, 0.0, 0.0, 1e200]];
    assert!(join_loft_piece_parts(&[heavy, light]).is_err());
    // A finite line alone comes back as it was.
    let Curve::Nurbs { points, .. } =
        join_loft_piece_parts(&[vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]]]).unwrap()
    else {
        panic!("a NURBS curve")
    };
    assert_eq!(points, vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]]);
    // Three lines through (0,0,0), (1,0,0), (L,0,0), (L,1,0): the last spans a width of 1
    // after the knot at L. At L = 1e17 that width is lost in rounding (L + 1 is L), leaving
    // the last line no knot span, and the join is refused; at L = 1e9 every knot stands apart.
    let lines = |l: f64| {
        let p = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [l, 0.0, 0.0],
            [l, 1.0, 0.0],
        ];
        (0..3)
            .map(|i| {
                vec![
                    [p[i][0], p[i][1], p[i][2], 1.0],
                    [p[i + 1][0], p[i + 1][1], p[i + 1][2], 1.0],
                ]
            })
            .collect::<Vec<_>>()
    };
    assert!(join_loft_piece_parts(&lines(1e17)).is_err());
    let Curve::Nurbs { knots, .. } = join_loft_piece_parts(&lines(1e9)).unwrap() else {
        panic!("a NURBS curve")
    };
    let mut breaks = knots.clone();
    breaks.dedup();
    assert_eq!(breaks.len(), 4, "{knots:?}");
}

/// The four sections of a ring of `n` circles of radius `r` round the Z axis at radius `big_r`:
/// circle `k` at angle `2πk/n`, square to the ring (its axis along the ring's tangent there),
/// started at its outer point, so each is the first turned about Z (tangency-labs/solidcraft#34056).
fn ring_sections(n: usize, big_r: f64, r: f64) -> Vec<Vec<Curve>> {
    (0..n)
        .map(|k| {
            let a = TAU * k as f64 / n as f64;
            let (c, s) = (det::cos(a), det::sin(a));
            vec![circle(
                [big_r * c, big_r * s, 0.0],
                [-s, c, 0.0],
                [c, s, 0.0],
                r,
            )]
        })
        .collect()
}

/// The unit-scale closed curve `(a(u), b(u))` a closed loft through [`ring_sections`] turns each
/// section's points along: the periodic cubic spline on `n` uniform knots through the points
/// `(cos 2πk/n, sin 2πk/n)` at them. Every section is the first turned about Z and the closing
/// step is as long as the others, so the chord-length parameters are uniform; a column of a
/// section's control point `(ρ c, ρ s, ζ, w)` (homogeneous) interpolated periodically is
/// `(ρ a(u), ρ b(u), ζ, w)`, since the interpolation is linear and a constant stays itself. On
/// uniform knots the periodic interpolant of a Fourier mode is that mode scaled: control points
/// `λ (cos 2πk/n, sin 2πk/n)` with `λ = 6 / (4 + 2 cos 2π/n)` (at a knot the cubic B-splines weigh
/// `(1, 4, 1) / 6`; de Boor, A Practical Guide to Splines, ch. IV). Returns the point and its
/// derivative in `u ∈ [0, n)` (one unit a span).
fn ring_spline(n: usize, u: f64) -> ([f64; 2], [f64; 2]) {
    let lambda = 6.0 / (4.0 + 2.0 * det::cos(TAU / n as f64));
    let span = (u.floor() as usize).min(n - 1);
    let t = u - span as f64;
    // the uniform cubic B-spline's pieces on a span and their derivatives
    let b = [
        (1.0 - t).powi(3) / 6.0,
        (3.0 * t.powi(3) - 6.0 * t * t + 4.0) / 6.0,
        (-3.0 * t.powi(3) + 3.0 * t * t + 3.0 * t + 1.0) / 6.0,
        t.powi(3) / 6.0,
    ];
    let db = [
        -(1.0 - t).powi(2) / 2.0,
        (9.0 * t * t - 12.0 * t) / 6.0,
        (-9.0 * t * t + 6.0 * t + 3.0) / 6.0,
        t * t / 2.0,
    ];
    let (mut p, mut d) = ([0.0; 2], [0.0; 2]);
    for m in 0..4 {
        let k = (span + n + m - 1) % n;
        let a = TAU * k as f64 / n as f64;
        let c = [lambda * det::cos(a), lambda * det::sin(a)];
        for i in 0..2 {
            p[i] += b[m] * c[i];
            d[i] += db[m] * c[i];
        }
    }
    (p, d)
}

/// The area and volume of the closed loft through [`ring_sections`]`(n, R, r)`, from
/// [`ring_spline`]: the skin is `S(u, φ) = (ρ(φ) a(u), ρ(φ) b(u), z(φ))` with `ρ = R + r cos φ`,
/// `z = r sin φ` (the section circle, whatever its parameterisation). Its volume by the
/// divergence theorem with the field `(0, 0, z)` is `|∫ z ρ ρ' dφ| · |∮ (a b' − a' b) du| =
/// π R r² · 2 A`, `A` the area the curve `(a, b)` encloses (the exact torus, `A = π`, gives
/// `2π² R r²`); `A` is a polynomial of degree 5 on each span, so three Gauss points a span
/// integrate it exactly. The area is `∫∫ ρ √(z'² (a'² + b'²) + ρ'² (a' b − a b')²) dφ du`, by
/// Gauss–Legendre on 16 pieces of every span and on 64 pieces of the circle (smooth integrands:
/// below 1e-9 relative, far under the tests' tolerance).
fn ring_area_volume(n: usize, big_r: f64, r: f64) -> (f64, f64) {
    let gauss = |f: &mut dyn FnMut(f64, f64), lo: f64, hi: f64| {
        let g = [
            (-0.774_596_669_241_483_4, 5.0 / 9.0),
            (0.0, 8.0 / 9.0),
            (0.774_596_669_241_483_4, 5.0 / 9.0),
        ];
        for (x, w) in g {
            f(lo + (hi - lo) * (x + 1.0) / 2.0, w * (hi - lo) / 2.0);
        }
    };
    let mut enclosed = 0.0;
    for span in 0..n {
        gauss(
            &mut |u, w| {
                let (p, d) = ring_spline(n, u);
                enclosed += w * (p[0] * d[1] - d[0] * p[1]) / 2.0;
            },
            span as f64,
            span as f64 + 1.0,
        );
    }
    let volume = PI * big_r * r * r * 2.0 * enclosed;
    let pieces: usize = 64;
    let mut area = 0.0;
    // (the square root is not a polynomial in u: 16 pieces a span)
    for piece_u in 0..n * 16 {
        gauss(
            &mut |u, wu| {
                let (p, d) = ring_spline(n, u);
                for piece in 0..pieces {
                    let lo = TAU * piece as f64 / pieces as f64;
                    gauss(
                        &mut |phi, wp| {
                            let (rho, drho, dz) = (
                                big_r + r * det::cos(phi),
                                -r * det::sin(phi),
                                r * det::cos(phi),
                            );
                            let turn = d[0] * p[1] - p[0] * d[1];
                            area += wu
                                * wp
                                * rho
                                * (dz * dz * (d[0] * d[0] + d[1] * d[1])
                                    + drho * drho * turn * turn)
                                    .sqrt();
                        },
                        lo,
                        lo + TAU / pieces as f64,
                    );
                }
            },
            piece_u as f64 / 16.0,
            (piece_u + 1) as f64 / 16.0,
        );
    }
    (area, volume)
}

/// #34056: a closed loft through four R5 circles round a ring of radius 50 is a ring solid with
/// no free edge and one face, smooth through every section and through its seam at the first, whose volume and area are those of the periodic cubic interpolation of the
/// circles' points ([`ring_area_volume`]); with more sections it converges on the torus
/// (`2π² R r²` = 24674.011 mm³, `4π² R r` = 9869.604 mm²). The closed sheet has the same faces
/// and no free edge either.
#[test]
fn closed_loft_through_a_ring_of_circles_is_the_periodic_skin() {
    let (big_r, r) = (50.0, 5.0);
    let torus = (4.0 * PI * PI * big_r * r, 2.0 * PI * PI * big_r * r * r);
    let mut errors = Vec::new();
    for n in [4, 8, 16] {
        let sections = ring_sections(n, big_r, r);
        let ring = loft_with_ends(&sections, true, [LoftEnd::Closed; 2], false)
            .unwrap_or_else(|e| panic!("{n}: {e:?}"));
        let (area, volume) = ring_area_volume(n, big_r, r);
        let (v, a) = (ring.volume(1e-10).unwrap(), ring.area(1e-10).unwrap());
        assert!(
            rel(v, volume) < 1e-6 && rel(a, area) < 1e-6,
            "{n}: volume {v} ({volume}), area {a} ({area})"
        );
        assert!(
            solidcore_ops::stitch::open_edges(&ring).unwrap().is_empty(),
            "{n}: a free edge"
        );
        // one face, closed both ways: the sections are interior knots of the cubic across them
        // and the seam closes with value, slope and curvature (periodic interpolation), so no edge
        // is left between faces; the area and volume above are the C2 periodic spline's
        assert_eq!(ring.counts().unwrap()[0], 1, "{n}: one face");
        let (sheet, _) = loft_sheet_with_ends(&sections, [LoftEnd::Closed; 2], false)
            .unwrap_or_else(|e| panic!("{n}: {e:?}"));
        assert!(
            solidcore_ops::stitch::open_edges(&sheet)
                .unwrap()
                .is_empty(),
            "{n}: the sheet has a free edge"
        );
        assert!(
            rel(sheet.area(1e-10).unwrap(), area) < 1e-6,
            "{n}: sheet area"
        );
        errors.push((rel(v, torus.1), rel(a, torus.0)));
    }
    // fourth order in the spacing: each halving cuts the error at least eightfold
    for w in errors.windows(2) {
        assert!(w[1].0 * 8.0 < w[0].0 && w[1].1 * 8.0 < w[0].1, "{errors:?}");
    }
    assert!(errors[2].0 < 1e-4 && errors[2].1 < 1e-4, "{errors:?}");
}

/// #34056: what a closed loft refuses, each by name: two sections (they close only onto
/// themselves), and a last section that faces back from the first. Circles on the planes
/// x = 0, x = 10 and y = 5: the third faces back from the second (the step (−5, 5, 0) leaves
/// x = 10 against its normal +x and arrives at y = 5 along +y), so the skin turns it round;
/// the closing step (−5, −5, 0) then leaves it along its turned normal −y and arrives at the
/// first against +x, so the first, paired with the second as given, would fold the skin.
#[test]
fn closed_loft_refuses_two_sections_and_a_fold_at_the_close() {
    let refused = |r: Result<Body, Error>, words: &str| match r {
        Err(Error::Refused { reason, .. }) => assert!(reason.contains(words), "{reason}"),
        other => panic!("{other:?}"),
    };
    let x = [1.0, 0.0, 0.0];
    let y = [0.0, 1.0, 0.0];
    let two = vec![
        vec![circle([0.0; 3], Z, x, 1.0)],
        vec![circle([0.0, 0.0, 10.0], Z, x, 1.0)],
    ];
    let _ = solidcore_ops::session::take_failure_code();
    refused(
        loft_with_ends(&two, true, [LoftEnd::Closed; 2], false),
        "three sections",
    );
    // the refusal keeps the kernel's code, not ops' own
    let code = solidcore_ops::session::take_failure_code().unwrap();
    assert_ne!(code.kind, solidcore_ops::FailureCode::OPS, "{code}");
    refused(
        loft_sheet_with_ends(&two, [LoftEnd::Closed; 2], false).map(|(b, _)| b),
        "three sections",
    );
    let code = solidcore_ops::session::take_failure_code().unwrap();
    assert_ne!(code.kind, solidcore_ops::FailureCode::OPS, "{code}");
    let folds = vec![
        vec![circle([0.0; 3], x, y, 1.0)],
        vec![circle([10.0, 0.0, 0.0], x, y, 1.0)],
        vec![circle([5.0, 5.0, 0.0], y, x, 1.0)],
    ];
    refused(
        loft_with_ends(&folds, true, [LoftEnd::Closed; 2], false),
        "faces back",
    );
    // two of a ring's sections 2e-6 apart, less than their knots can be
    let mut near = ring_sections(4, 50.0, 5.0);
    near.insert(1, vec![circle([50.0, 2e-6, 0.0], y, x, 5.0)]);
    refused(
        loft_sheet_with_ends(&near, [LoftEnd::Closed; 2], false).map(|(b, _)| b),
        "too near each other",
    );
}

/// #34056: a closed loft through sections with holes is refused for now, by name: each loop
/// closes into a shell of its own, and the shells are not yet one solid with the hole facing in
/// (four R5 rings round R2 holes measured 23954.6 + 3832.8 mm³, the hole's skin counted as
/// material, where `6405π` = 20121.9 is right).
#[test]
fn closed_loft_through_sections_with_holes_is_refused() {
    let sections: Vec<Vec<Curve>> = ring_sections(4, 50.0, 5.0)
        .into_iter()
        .zip(ring_sections(4, 50.0, 2.0))
        .map(|(outer, inner)| outer.into_iter().chain(inner).collect())
        .collect();
    match loft_with_ends(&sections, true, [LoftEnd::Closed; 2], false) {
        Err(Error::Refused { reason, .. }) => assert!(reason.contains("holes"), "{reason}"),
        other => panic!("{other:?}"),
    }
}

/// A closed ring solid through `sections`, checked: no free edge, and valid at every level.
fn checked_ring(sections: &[Vec<Curve>], what: &str) -> Body {
    let ring = loft_with_ends(sections, true, [LoftEnd::Closed; 2], false)
        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
    assert!(
        solidcore_ops::stitch::open_edges(&ring).unwrap().is_empty(),
        "{what}: a free edge"
    );
    let report = ring.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{what}: {}", report.text);
    ring
}

/// #34056: a large ring closes as a small one does. Eight circles round rings of radius 50, 1000
/// and 5000, thick (a tenth of the ring's radius) and thin (R5): the volume and the area are the
/// closed form's ([`ring_area_volume`]) to the same relative accuracy at every size.
#[test]
fn a_closed_loft_is_as_exact_when_it_is_large() {
    for big_r in [50.0, 1000.0, 5000.0] {
        for r in [5.0, big_r / 10.0] {
            let what = format!("R {big_r}, r {r}");
            let ring = checked_ring(&ring_sections(8, big_r, r), &what);
            let (area, volume) = ring_area_volume(8, big_r, r);
            let (v, a) = (ring.volume(1e-10).unwrap(), ring.area(1e-10).unwrap());
            assert!(
                rel(v, volume) < 1e-6 && rel(a, area) < 1e-6,
                "{what}: volume {v} ({volume}), area {a} ({area})"
            );
        }
    }
}

/// #34056: a section whose start, or whose vertices, lie a hair round from the other sections'.
/// Four circles of radius `r` round a ring ten times as large, one of them drawn as four arcs,
/// `d r` of arc on either way: all four vertices moved (its seam is then a hair from the others'
/// quarter points), or the second vertex alone; and drawn as one rational quadratic on the four
/// quarters whose second knot is `d` past the others' quarter (two sections' breaks a hair apart).
/// The section is the same circle each time, only its points pair up to about `d` radians further
/// round. The volume moves with `d²`: by 0.065 d² of the ring's of [`ring_area_volume`] with the
/// whole circle turned, by less with a part of it (integrated numerically for each). `d²` is at
/// most 4e-6 here, so the ring is held to 1e-6 throughout. The odd section is the second, and at
/// two of the distances also the first and the last, on both sides of the step that closes the
/// ring; and the ring is made at a twentieth and at thirty times the size.
///
/// Where the breaks were kept apart, the skin had a crease at each of them, a sliver between,
/// and the check refused the ring at some distances and not at others.
#[test]
fn a_closed_loft_builds_with_a_vertex_a_hair_from_the_others() {
    // section `k` at angle 2πk/4: its circle about the ring's tangent from the outer point
    let frame = |k: usize| [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]][k];
    let arcs = |k: usize, size: f64, at: [f64; 5]| -> Vec<Curve> {
        let [c, s] = frame(k);
        at.windows(2)
            .map(|w| Curve::Arc {
                center: [50.0 * size * c, 50.0 * size * s, 0.0],
                axis: [-s, c, 0.0],
                reference: [c, s, 0.0],
                radius: 5.0 * size,
                start: w[0],
                end: w[1],
            })
            .collect()
    };
    // the same circle as one curve: its quarters' square corners between their ends, and the end
    // of the first quarter at the parameter `first`
    let quarters = |k: usize, size: f64, first: f64| -> Vec<Curve> {
        let [c, s] = frame(k);
        let around = [
            (1.0, 0.0),
            (1.0, -1.0),
            (0.0, -1.0),
            (-1.0, -1.0),
            (-1.0, 0.0),
            (-1.0, 1.0),
            (0.0, 1.0),
            (1.0, 1.0),
            (1.0, 0.0),
        ];
        vec![Curve::Nurbs {
            degree: 2,
            points: around
                .iter()
                .enumerate()
                .map(|(i, (out, up))| {
                    let w = if i % 2 == 0 {
                        1.0
                    } else {
                        std::f64::consts::FRAC_1_SQRT_2
                    };
                    let rho = size * (50.0 + 5.0 * out);
                    [rho * c, rho * s, 5.0 * size * up, w]
                })
                .collect(),
            knots: vec![
                0.0, 0.0, 0.0, first, first, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0,
            ],
        }]
    };
    let q = FRAC_PI_2;
    let check = |size: f64, odd: usize, turn: f64| {
        let (_, volume) = ring_area_volume(4, 50.0 * size, 5.0 * size);
        for (what, section) in [
            (
                "every vertex",
                arcs(odd, size, [0.0, q, 2.0 * q, 3.0 * q, TAU].map(|a| a + turn)),
            ),
            (
                "one vertex",
                arcs(odd, size, [0.0, q + turn, 2.0 * q, 3.0 * q, TAU]),
            ),
            ("one break", quarters(odd, size, 1.0 + turn)),
        ] {
            let mut sections = ring_sections(4, 50.0 * size, 5.0 * size);
            sections[odd] = section;
            let what = format!("{what}, {turn:e} round, section {odd}, size {size}");
            let v = checked_ring(&sections, &what).volume(1e-10).unwrap();
            assert!(rel(v, volume) < 1e-6, "{what}: volume {v} ({volume})");
        }
    };
    for d in [2e-10, 1e-8, 2e-8, 6e-8, 2e-7, 2e-6, 2e-5, 2e-4, 2e-3] {
        check(1.0, 1, d);
        check(1.0, 1, -d);
    }
    for d in [2e-7, 2e-3] {
        for (size, odd) in [(1.0, 0), (1.0, 3), (0.05, 1), (30.0, 1)] {
            check(size, odd, d);
            check(size, odd, -d);
        }
    }
}

/// #34056, #33625: where a closed loft lies does not change its shape, and the spacing kept for
/// lofts made before #33625 changes nothing in it: there was no closed loft then. A ring through
/// circles and squares in turn: a circle's control points have weights and a square's have none, so
/// measured between homogeneous control points the steps are equal only round the origin.
#[test]
fn a_closed_loft_has_one_shape_wherever_it_lies() {
    let ring = |by: [f64; 3], homogeneous: bool| -> f64 {
        let sections: Vec<Vec<Curve>> = (0..4)
            .map(|k| {
                let a = TAU * f64::from(k) / 4.0;
                let (c, s) = (det::cos(a), det::sin(a));
                let centre = [by[0] + 50.0 * c, by[1] + 50.0 * s, by[2]];
                if k % 2 == 0 {
                    return vec![circle(centre, [-s, c, 0.0], [c, s, 0.0], 5.0)];
                }
                // a square on its corners, from the outermost one the way the circles go (down)
                let corner =
                    |out: f64, up: f64| [centre[0] + out * c, centre[1] + out * s, centre[2] + up];
                let corners = [
                    corner(5.0, 0.0),
                    corner(0.0, -5.0),
                    corner(-5.0, 0.0),
                    corner(0.0, 5.0),
                ];
                (0..4)
                    .map(|i| line(corners[i], corners[(i + 1) % 4]))
                    .collect()
            })
            .collect();
        let made = loft_with_ends(&sections, true, [LoftEnd::Closed; 2], homogeneous)
            .unwrap_or_else(|e| panic!("{by:?}: {e:?}"));
        made.volume(1e-10).unwrap()
    };
    let near = ring([0.0; 3], false);
    for (by, homogeneous) in [
        ([300.0, -200.0, 1000.0], false),
        ([300.0, -200.0, 1000.0], true),
        ([0.0; 3], true),
    ] {
        let v = ring(by, homogeneous);
        assert!(
            rel(v, near) < 1e-8,
            "moved by {by:?}, homogeneous {homogeneous}: {v}, {near} at the origin"
        );
    }
}

/// #34056: a half ring closes whichever way it is turned. Circles at 0, 90 and 180 degrees round
/// an axis: the last lies in the first one's plane, facing the other way, so the closing step
/// lies in both planes and rounding alone says which side of them it leaves on. It was refused as
/// folding for about one direction in three.
///
/// The skin is [`ring_sections`]' with the curve `(a, b)` the periodic cubic spline through
/// `(1, 0), (0, 1), (−1, 0)`, its steps in the chords' proportion `√2, √2, 2`. Its second
/// derivatives at the three, for steps of those lengths, are `(−3√2/2, 0, 3√2/2)` and
/// `(6√2 − 3, −9 − 3√2, 6√2 − 3) / 7`: `a` is odd about the middle section and `b` even, which
/// leaves one equation for the first and two for the second. The area it encloses,
/// `½ ∮ (a b' − a' b)` over its spans, is `A = (79 + 52√2) / 70 = 2.179130`; the volume is
/// `2 π R r² A`.
#[test]
fn a_closed_loft_through_half_a_ring_closes_whichever_way_it_is_turned() {
    let (big_r, r) = (50.0, 5.0);
    let volume = TAU * big_r * r * r * (79.0 + 52.0 * 2f64.sqrt()) / 70.0;
    for by in [[0.0; 3], [312.7, -204.1, 1000.3]] {
        for step in 0..36 {
            let turned = TAU * f64::from(step) / 36.0;
            let sections: Vec<Vec<Curve>> = (0..3)
                .map(|k| {
                    let a = turned + FRAC_PI_2 * f64::from(k);
                    let (c, s) = (det::cos(a), det::sin(a));
                    vec![circle(
                        [by[0] + big_r * c, by[1] + big_r * s, by[2]],
                        [-s, c, 0.0],
                        [c, s, 0.0],
                        r,
                    )]
                })
                .collect();
            let what = format!("turned {step} x 10 degrees, moved by {by:?}");
            let v = checked_ring(&sections, &what).volume(1e-10).unwrap();
            assert!(rel(v, volume) < 1e-6, "{what}: volume {v} ({volume})");
        }
    }
}

/// #34056: a closed loft is the same ring whichever of its sections is given first and whichever
/// way each is drawn. The half ring of the last test, of circles of R5 and of squares (corners 5
/// out along the radius and the axis: area 50), given from each of its three sections on, each
/// section drawn either way round. The step across the ring lies in the planes of both its ends and
/// tells nothing of which way they face: taken between two sections, not last, it turned one by
/// rounding, or started it on the wrong side, and the loft was refused as folding or twisted. The
/// first section is also moved 1e-8 off the common plane, either way. `R A_s 2 A`, `A_s` the
/// section's area, by the divergence theorem as in [`ring_area_volume`].
#[test]
fn a_closed_loft_is_one_ring_whichever_section_comes_first() {
    let (big_r, r) = (50.0, 5.0);
    let around = 2.0 * big_r * (79.0 + 52.0 * 2f64.sqrt()) / 70.0;
    // The section at `k` quarter turns, `off` along its normal, drawn the other way if `turned`.
    let section = |k: i32, round: bool, off: f64, turned: bool| -> Vec<Curve> {
        let a = FRAC_PI_2 * f64::from(k);
        let (c, s) = (det::cos(a), det::sin(a));
        let centre = [big_r * c - off * s, big_r * s + off * c, 0.0];
        let way = if turned { -1.0 } else { 1.0 };
        if round {
            return vec![circle(centre, [-way * s, way * c, 0.0], [c, s, 0.0], r)];
        }
        let corner = |out: f64, up: f64| [centre[0] + out * c, centre[1] + out * s, up];
        let corners = [
            corner(r, 0.0),
            corner(0.0, -way * r),
            corner(-r, 0.0),
            corner(0.0, way * r),
        ];
        polygon(&corners)
    };
    for round in [true, false] {
        let area = if round { PI * r * r } else { 2.0 * r * r };
        for first in 0..3 {
            for drawn in 0..8 {
                for off in [0.0, 1e-8, -1e-8] {
                    let sections: Vec<Vec<Curve>> = (0..3)
                        .map(|i| (first + i) % 3)
                        .map(|k| {
                            let off = if k == 0 { off } else { 0.0 };
                            section(k, round, off, (drawn >> k) & 1 == 1)
                        })
                        .collect();
                    let what = format!("round {round}, from {first}, drawn {drawn:03b}, {off} off");
                    let v = checked_ring(&sections, &what).volume(1e-10).unwrap();
                    let want = area * around;
                    assert!(rel(v, want) < 1e-6, "{what}: volume {v} ({want})");
                }
            }
        }
    }
}

/// The area enclosed by the periodic cubic spline through `points`, its steps as long as the
/// chords between them (the closing one too): with second derivatives `m` at the points, solving
/// `h₋ m₋ / 6 + (h₋ + h₊) m / 3 + h₊ m₊ / 6 = (p₊ − p) / h₊ − (p − p₋) / h₋` round the points, a
/// span is `(m₀ (h − t)³ + m₁ t³) / 6h + (p₀/h − m₀ h/6)(h − t) + (p₁/h − m₁ h/6) t`, and
/// `½ (a b' − a' b)`, of degree 5 on it, is integrated exactly by three Gauss points.
fn closed_spline_area(points: &[[f64; 2]]) -> f64 {
    let n = points.len();
    let next = |i: usize| (i + 1) % n;
    let steps: Vec<f64> = (0..n)
        .map(|i| {
            let (p, q) = (points[i], points[next(i)]);
            ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt()
        })
        .collect();
    // the equations, each with its two right-hand sides, solved by elimination: every row's
    // diagonal is twice the rest of it, so no exchange of rows is needed
    let mut rows = vec![vec![0.0; n + 2]; n];
    for (i, row) in rows.iter_mut().enumerate() {
        let (before, h0, h1) = ((i + n - 1) % n, steps[(i + n - 1) % n], steps[i]);
        row[before] += h0 / 6.0;
        row[i] += (h0 + h1) / 3.0;
        row[next(i)] += h1 / 6.0;
        for k in 0..2 {
            row[n + k] =
                (points[next(i)][k] - points[i][k]) / h1 - (points[i][k] - points[before][k]) / h0;
        }
    }
    for i in 0..n {
        let pivot = rows[i].clone();
        for (j, row) in rows.iter_mut().enumerate() {
            let by = row[i] / pivot[i];
            if j != i {
                for (x, p) in row.iter_mut().zip(&pivot) {
                    *x -= by * p;
                }
            }
        }
    }
    let m = |i: usize, k: usize| rows[i][n + k] / rows[i][i];
    let mut area = 0.0;
    for (i, &h) in steps.iter().enumerate() {
        let j = next(i);
        for (x, w) in [
            (-0.774_596_669_241_483_4, 5.0 / 9.0),
            (0.0, 8.0 / 9.0),
            (0.774_596_669_241_483_4, 5.0 / 9.0),
        ] {
            let t = h * (x + 1.0) / 2.0;
            let s = h - t;
            let at = |k: usize| {
                let (from, to) = (
                    points[i][k] / h - m(i, k) * h / 6.0,
                    points[j][k] / h - m(j, k) * h / 6.0,
                );
                (
                    (m(i, k) * s.powi(3) + m(j, k) * t.powi(3)) / (6.0 * h) + from * s + to * t,
                    (m(j, k) * t * t - m(i, k) * s * s) / (2.0 * h) - from + to,
                )
            };
            let ((a, da), (b, db)) = (at(0), at(1));
            area += w * h / 2.0 * (a * db - da * b) / 2.0;
        }
    }
    area
}

/// #34056: a closed loft closes from any angle, with any number of sections and any spacing, at
/// any size, and across the corner the last and the first section's planes make. Circles and
/// squares on their corners round an axis, at the angles given: each section is the first turned
/// about the axis, so every point of it goes along the periodic cubic spline `(a, b)` through the
/// unit circle's points at those angles, scaled by its distance `ρ` from the axis, and every
/// step between sections is `ρ` times that curve's chord ([`closed_spline_area`]'s spacing). The
/// volume is `2 A ∫∫ ρ dρ dz` over the section, `A` the area the curve encloses: `2 A R` times
/// the section's area, `π r²` or the square's `2 r²`. (Every curve here turns one way about the
/// axis, no nearer to it than 0.29 of the ring, so the skin does not meet itself.) The spline is
/// checked against the half ring's closed form first.
#[test]
fn a_closed_loft_closes_from_any_angle_at_any_size() {
    let unit = |degrees: &[f64]| -> Vec<[f64; 2]> {
        degrees
            .iter()
            .map(|a| [det::cos(a.to_radians()), det::sin(a.to_radians())])
            .collect()
    };
    let half = (79.0 + 52.0 * 2f64.sqrt()) / 70.0;
    assert!(rel(closed_spline_area(&unit(&[0.0, 90.0, 180.0])), half) < 1e-14);
    let rings: [&[f64]; 11] = [
        &[0.0, 90.0, 180.0],
        &[0.0, 60.0, 180.0],
        &[0.0, 45.0, 90.0, 180.0],
        &[0.0, 30.0, 120.0, 180.0],
        &[0.0, 85.0, 170.0],
        &[0.0, 100.0, 190.0],
        &[0.0, 80.0, 200.0],
        &[0.0, 90.0, 180.0, 270.0],
        &[0.0, 90.0, 200.0, 270.0],
        &[0.0, 30.0, 90.0, 180.0, 250.0],
        &[0.0, 20.0, 100.0, 160.0, 215.0, 300.0],
    ];
    for degrees in rings {
        let area = closed_spline_area(&unit(degrees));
        for scale in [0.05, 1.0, 30.0] {
            let (big_r, r) = (50.0 * scale, 5.0 * scale);
            for round in [true, false] {
                let sections: Vec<Vec<Curve>> = unit(degrees)
                    .iter()
                    .map(|[c, s]| {
                        let centre = [big_r * c, big_r * s, 0.0];
                        if round {
                            return vec![circle(centre, [-s, *c, 0.0], [*c, *s, 0.0], r)];
                        }
                        let corner = |out: f64, up: f64| {
                            [centre[0] + out * c, centre[1] + out * s, centre[2] + up]
                        };
                        let corners = [
                            corner(r, 0.0),
                            corner(0.0, -r),
                            corner(-r, 0.0),
                            corner(0.0, r),
                        ];
                        (0..4)
                            .map(|i| line(corners[i], corners[(i + 1) % 4]))
                            .collect()
                    })
                    .collect();
                let what = format!("{degrees:?}, scale {scale}, round {round}");
                let volume = 2.0 * area * big_r * r * r * if round { PI } else { 2.0 };
                let v = checked_ring(&sections, &what).volume(1e-10).unwrap();
                assert!(rel(v, volume) < 1e-6, "{what}: volume {v} ({volume})");
            }
        }
    }
}

/// #36318: a side of a closed profile that is a cubic spline of 200 control points along a
/// straight line, one of them raised `h`: extruded, the wall follows the narrow bump. It came
/// out as a plane, the bump lost, with nothing said. A control point raised `h` adds the area
/// `h` times its basis function's integral, the span of its knots over 4 (`4 s / 4 = s` for
/// knots `s` apart), so the volume grows by `h s` times the height.
#[test]
fn a_narrow_bump_in_a_straight_spline_side_is_extruded() {
    rig_fixes();
    let (n, length, height) = (200_usize, 8.0, 10.0);
    let last = n - 3;
    let step = length / last as f64;
    let mut knots = vec![0.0; 3];
    // (`length * i / last`, not `step * i`, whose last is not `length` to the bit)
    knots.extend((0..=last).map(|i| length * i as f64 / last as f64));
    knots.extend([length; 3]);
    for h in [0.0, 0.3, 0.03] {
        let points = (0..n)
            .map(|i| {
                let x = (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
                [x, if i == 71 { h } else { 0.0 }, 0.0, 1.0]
            })
            .collect();
        let line = |start: [f64; 3], end: [f64; 3]| Curve::Line { start, end };
        let profile = [
            Curve::Nurbs {
                degree: 3,
                points,
                knots: knots.clone(),
            },
            line([length, 0.0, 0.0], [length, -4.0, 0.0]),
            line([length, -4.0, 0.0], [0.0, -4.0, 0.0]),
            line([0.0, -4.0, 0.0], [0.0; 3]),
        ];
        let b = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            height,
            0.0,
            DraftCorner::default(),
            true,
        )
        .unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{h}");
        assert_eq!(b.counts().unwrap()[0], 6, "{h}");
        let want = (length * 4.0 + h * step) * height;
        let got = b.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-7, "{h}: {got}, not {want}");
    }
}

/// #32256: drafts whose far cap is about as narrow as the tolerance. The square's, 0.00002
/// across, is kept only with the walls' edges matched within the tolerance itself; the general
/// outline's, narrower still, closes only as any faces' edges are matched. Each is a valid solid
/// of its closed form's volume, built uncertified, as the application builds by default.
#[test]
fn a_draft_to_a_cap_about_as_narrow_as_the_tolerance_is_a_solid() {
    let side = 30.00002;
    let general = polygon(&[
        [18.5606, 0.0, 0.0],
        [7.59116, 14.18025, 0.0],
        [-20.75719, 7.47851, 0.0],
        [-21.41966, -11.10091, 0.0],
        [7.16943, -17.39444, 0.0],
    ]);
    let parts = [
        (
            square(0.0, 0.0, side, 0.0),
            20.0,
            det::atan(0.75),
            6_000.012_000_008,
        ),
        (
            general,
            6.56,
            64.769_337_945_107_8_f64.to_radians(),
            2_103.334_469_870,
        ),
    ];
    for (profile, height, draft, want) in parts {
        for corner in [DraftCorner::Curvature, DraftCorner::Tangent] {
            let what = format!("{} sides, {corner:?}", profile.len());
            let (body, report) = solidcore_ops::session::certifying(false, || {
                let body = extrude(&profile, Z, height, draft, corner, true)
                    .unwrap_or_else(|e| panic!("{what}: {e}"));
                let report = body.check(CheckLevel::All).unwrap();
                (body, report)
            });
            assert!(report.is_valid(), "{what}: {report:?}");
            let got = body.volume(1e-9).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{what}: {got} against {want}"
            );
        }
    }
}

/// #38068: a box lofted between two 8 by 8 squares 5 apart, one side of each a cubic along its
/// straight line that runs evenly to 3/4 of its parameter and then up to `0.2 * 4 / 9` ahead
/// (control points at 8 times the means of three neighbouring knots, the fifth moved on by 0.2,
/// whose basis function reaches 4/9). Its trims on the flat ends were even all along, 0.089 mm
/// off it, and a fine mesh was refused. The volume is `8 * 8 * 5`, whatever the pace.
#[test]
fn a_loft_s_flat_ends_are_trimmed_at_their_edges_parameters() {
    use solidcore_ops::pcurve::{eval, surface_points, EdgePointEval};
    use solidcore_record::brep::Loop;
    rig_fixes();
    let section = |z: f64| {
        let xs = [0.0, 2.0, 4.0, 20.0 / 3.0, 22.0 / 3.0 + 0.2, 8.0];
        vec![
            Curve::Nurbs {
                degree: 3,
                points: xs.map(|x| [x, 0.0, z, 1.0]).to_vec(),
                knots: vec![0.0, 0.0, 0.0, 0.0, 0.75, 0.75, 1.0, 1.0, 1.0, 1.0],
            },
            line([8.0, 0.0, z], [8.0, 8.0, z]),
            line([8.0, 8.0, z], [0.0, 8.0, z]),
            line([0.0, 8.0, z], [0.0, 0.0, z]),
        ]
    };
    let b = loft(&[section(0.0), section(5.0)], 1, true).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let volume = b.volume(1e-10).unwrap();
    assert!((volume - 320.0).abs() < 1e-7, "{volume}");
    let (record, _) = b.to_record().unwrap();
    let apart = |a: [f64; 3], b: [f64; 3]| {
        (0..3)
            .map(|i| (a[i] - b[i]) * (a[i] - b[i]))
            .sum::<f64>()
            .sqrt()
    };
    // how far the edges run from an even pace: the loft must have kept it for this to test it
    let mut uneven = 0.0_f64;
    for (f, face) in record.faces.iter().enumerate() {
        for ring in &face.loops {
            let Loop::Edges { edges } = ring else {
                panic!("face {f}: a vertex loop");
            };
            for u in edges {
                let edge = &record.edges[u.edge as usize];
                let curve = EdgePointEval::new(edge.parameters()).unwrap();
                let [t0, t1] = edge.interval;
                let (a, z) = (curve.point(t0).unwrap(), curve.point(t1).unwrap());
                for i in 0..=96 {
                    let along = f64::from(i) / 96.0;
                    let t = (t0 + (t1 - t0) * along).min(t1);
                    let on_edge = curve.point(t).unwrap();
                    let uv = eval(&u.pcurve, t).unwrap();
                    let lifted = surface_points(face.parameters(), &[uv]).unwrap()[0];
                    let gap = apart(lifted, on_edge);
                    assert!(
                        gap <= record.tolerance,
                        "face {f}, edge {}, t = {t}: {gap} mm",
                        u.edge
                    );
                    let even = [0, 1, 2].map(|i| a[i] + (z[i] - a[i]) * along);
                    uneven = uneven.max(apart(on_edge, even));
                }
            }
        }
    }
    assert!((uneven - 0.2 * 4.0 / 9.0).abs() < 1e-4, "{uneven}");
}

/// Where a ring of the tests below lies: round Z at the origin, or its axis leant 33 degrees from
/// Z and its middle moved, so that no wall lies along an axis. The place of a point `p`, or of a
/// direction (`moved` false).
fn ring_place(leant: bool, moved: bool, [x, y, z]: [f64; 3]) -> [f64; 3] {
    if !leant {
        return [x, y, z];
    }
    let (c, s) = (det::cos(33f64.to_radians()), det::sin(33f64.to_radians()));
    let by = if moved {
        [312.7, -204.1, 100.3]
    } else {
        [0.0; 3]
    };
    [x + by[0], c * y - s * z + by[1], s * y + c * z + by[2]]
}

/// The section of a ring at `degrees` round its axis: the outline through `corners`, each its
/// distance from the axis and its height, placed by [`ring_place`].
fn ring_outline(leant: bool, degrees: f64, corners: &[[f64; 2]]) -> Vec<Curve> {
    let (c, s) = (
        det::cos(degrees.to_radians()),
        det::sin(degrees.to_radians()),
    );
    let points: Vec<[f64; 3]> = corners
        .iter()
        .map(|[out, up]| ring_place(leant, true, [out * c, out * s, *up]))
        .collect();
    polygon(&points)
}

/// The closed ring solid through `sections`, checked ([`checked_ring`]), whose walls are those of
/// the closed sheet through them, which is not asked whether its straight walls cross: that check
/// refuses or keeps a ring, and changes nothing in it.
fn ring_with_its_sheets_walls(sections: &[Vec<Curve>], what: &str) -> Body {
    let ring = checked_ring(sections, what);
    let (sheet, _) = loft_sheet_with_ends(sections, [LoftEnd::Closed; 2], false)
        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
    let (a, of_sheet) = (ring.area(1e-10).unwrap(), sheet.area(1e-10).unwrap());
    assert!(
        rel(a, of_sheet) < 1e-8,
        "{what}: area {a}, sheet {of_sheet}"
    );
    ring
}

/// #34056: a closed loft whose walls pass through each other is made again so that they do not. A
/// block 30 by 30 with a groove 15 deep, at 0, 90, 180 and 270 degrees round an axis 100 from its
/// middle, the groove open away from the axis or towards it, its floor `w` wide and its mouth 10
/// wider. The open loft through the same sections is refused.
///
/// The steps between the sections are all but equal, so the floor's width goes along the periodic
/// cubic spline on uniform knots. Through `w + d, w, w, w` its second derivatives at the four are
/// `d (−9/2, 3, −3/2, 3)` (from `m₋ + 4 m + m₊ = 6 (y₋ − 2 y + y₊)` at each), so a span `t` past the
/// second it is `w + d (((1 − t)³ − (1 − t)) / 2 − (t³ − t) / 4)`, least at `t = 1/3`: `w − d/9`.
/// For 10, 0.5, 0.5, 0.5 that is −0.556: the floor's ends pass each other and the groove's sides
/// cross. For 10, 1.2, 1.2, 1.2 it is 0.222, the groove stays open and its walls are left alone.
#[test]
fn a_closed_loft_whose_walls_cross_is_made_again_where_the_open_one_is_refused() {
    let sections = |widths: [f64; 4], first: usize, scale: f64, out: bool, leant: bool| {
        (0..4)
            .map(|i| (first + i) % 4)
            .map(|k| {
                let w = widths[k] / 2.0;
                let corners = [
                    [-15.0, -15.0],
                    [15.0, -15.0],
                    [15.0, -w - 5.0],
                    [0.0, -w],
                    [0.0, w],
                    [15.0, w + 5.0],
                    [15.0, 15.0],
                    [-15.0, 15.0],
                ]
                .map(|[x, up]| {
                    let x = if out { x } else { -x };
                    [scale * (100.0 + x), scale * up]
                });
                ring_outline(leant, 90.0 * k as f64, &corners)
            })
            .collect::<Vec<_>>()
    };
    for out in [true, false] {
        for (scale, leant, starts) in [
            (1.0, false, 4),
            (1.0, true, 1),
            (0.05, false, 1),
            (30.0, false, 1),
        ] {
            for first in 0..starts {
                let what = format!("outward {out}, x{scale}, leant {leant}, from {first}");
                let crossing = sections([10.0, 0.5, 0.5, 0.5], first, scale, out, leant);
                ring_that_does_not_cross_itself(&crossing, &what);
                if first == 0 {
                    let open = loft(&crossing, 3, true).map(|_| ()).expect_err(&what);
                    assert!(
                        solidcore_ops::sweep::is_walls_cross(&open),
                        "{what}: {open}"
                    );
                }
                let narrow = sections([10.0, 1.2, 1.2, 1.2], first, scale, out, leant);
                ring_with_its_sheets_walls(&narrow, &format!("{what}, 1.2 wide"));
            }
        }
    }
}

/// A closed ring solid through the flat `sections`, checked ([`checked_ring`]), no face of which
/// runs through another: neither along an edge nor at 24 planes between each two sections.
fn ring_that_does_not_cross_itself(sections: &[Vec<Curve>], what: &str) -> Body {
    let ring = checked_ring(sections, what);
    let (_, order) = ring.to_record().unwrap();
    let crossing = ring.first_crossing(&order).unwrap();
    assert!(crossing.is_none(), "{what}: {crossing:?}");
    let planes: Vec<([f64; 3], [f64; 3])> = sections
        .iter()
        .chain(sections.first())
        .map(|section| {
            let corner = |i: usize| match &section[i] {
                Curve::Line { start, .. } => *start,
                other => panic!("{what}: a side that is no line: {other:?}"),
            };
            let [a, b, c] = [corner(0), corner(1), corner(2)];
            let [u, v] = [b, c].map(|p| [p[0] - a[0], p[1] - a[1], p[2] - a[2]]);
            let normal = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let size = normal.iter().map(|x| x * x).sum::<f64>().sqrt();
            (a, normal.map(|x| x / size))
        })
        .collect();
    assert!(!ring.crosses_between(&planes, 24).unwrap(), "{what}");
    ring
}

/// The volume of the ring through upright squares of the sides `sizes` at 0, 90, 180 and 270
/// degrees, their middles `big_r` from the axis, as a closed loft is made again.
///
/// At each place round the ring the section is `C + a A + b B z` for `a`, `b` from −1 to 1: `C` its
/// middle, `A` half its side outwards, `B` half its side up. So the volume is the integral of the
/// determinant of `(C′ + a A′ + b B′ z, A, B z)`, of which `a` and `b` drop out:
/// `4 ∫ B (A × C′)_z`. `C`, `A` and `B` are cubic on each span, given by their values and
/// derivatives at its ends; five Gauss points integrate the product, of degree 8, exactly.
///
/// A span is as long as the next, so 1 here. `C` is the periodic cubic spline through the four
/// middles: from `m₋ + 4 m + m₊ = 3 (C₊ − C₋)` and `m₋ + m₊ = 0` its derivative is `3/2 big_r` along
/// the ring. That of `(A, B)` is the mean of the steps that arrive and leave, each weighted by how
/// far a corner moves in the other.
fn remade_squares_volume(big_r: f64, sizes: [f64; 4]) -> f64 {
    let out = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    // each section's `(A, B)`, its middle and the middle's derivative
    let half = |k: usize| {
        let s = sizes[k % 4] / 2.0;
        [s * out[k % 4][0], s * out[k % 4][1], s]
    };
    let middle = |k: usize| out[k % 4].map(|x| big_r * x);
    let along = |k: usize| out[(k + 1) % 4].map(|x| 1.5 * big_r * x);
    let step = |k: usize| {
        let (p, q) = (half(k), half(k + 1));
        let d = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        (d, d.iter().map(|x| x * x).sum::<f64>().sqrt())
    };
    let slope = |k: usize| {
        let ((before, a), (after, b)) = (step(k + 3), step(k));
        [0, 1, 2].map(|i| (b * before[i] + a * after[i]) / (a + b))
    };
    let at = |p: f64, q: f64, m: f64, n: f64, t: f64| {
        let u = 1.0 - t;
        p * u * u * (1.0 + 2.0 * t) + q * t * t * (3.0 - 2.0 * t) + m * t * u * u - n * t * t * u
    };
    let rate = |p: f64, q: f64, m: f64, n: f64, t: f64| {
        let u = 1.0 - t;
        6.0 * t * u * (q - p) + m * u * (1.0 - 3.0 * t) - n * t * (2.0 - 3.0 * t)
    };
    let (near, far) = (10f64 / 7.0, 70f64.sqrt());
    let [inner, outer] = [-2.0, 2.0].map(|x| (5.0 + x * near.sqrt()).sqrt() / 3.0);
    let [heavy, light] = [13.0, -13.0].map(|x| (322.0 + x * far) / 900.0);
    let gauss = [
        (0.0, 128.0 / 225.0),
        (inner, heavy),
        (-inner, heavy),
        (outer, light),
        (-outer, light),
    ];
    let mut volume = 0.0;
    for k in 0..4 {
        let (p, q, m, n) = (half(k), half(k + 1), slope(k), slope(k + 1));
        let (c, d, e, f) = (middle(k), middle(k + 1), along(k), along(k + 1));
        for (x, weight) in gauss {
            let t = (1.0 + x) / 2.0;
            let [a0, a1, b] = [0, 1, 2].map(|i| at(p[i], q[i], m[i], n[i], t));
            let [c0, c1] = [0, 1].map(|i| rate(c[i], d[i], e[i], f[i], t));
            volume += weight / 2.0 * 4.0 * b * (a0 * c1 - a1 * c0);
        }
    }
    volume
}

/// #34056: a closed loft between squares of very different size does not fold. By the spline of the
/// groove above, the side of the ring through 20, 1, 1, 1 falls to `1 − 19/9`, below 0: the wall
/// shrank to nothing twice on the way round and lay inside out between. Made again it is a ring of
/// the volume derived in [`remade_squares_volume`], whichever section is given first.
#[test]
fn a_closed_loft_between_squares_of_very_different_size_does_not_fold() {
    // (four alike: `A` turns by the derivative 1 and `C` by 3/2 of the unit ring's quarter, and the
    // integral of their product over it is 29/20: `4 · 5 · 5 · 50 · 4 · 29/20`)
    let even = remade_squares_volume(50.0, [10.0; 4]);
    assert!(rel(even, 29_000.0) < 1e-12, "{even}");
    for sizes in [
        [20.0, 1.0, 1.0, 1.0],
        [20.0, 1.0, 1.0, 20.0],
        [40.0, 1.0, 1.0, 1.0],
    ] {
        for (scale, leant, starts) in [
            (1.0, false, 4),
            (1.0, true, 1),
            (0.05, false, 1),
            (30.0, false, 1),
        ] {
            let volume = remade_squares_volume(50.0 * scale, sizes.map(|s| s * scale));
            for first in 0..starts {
                let sections: Vec<Vec<Curve>> = (0..4)
                    .map(|i| (first + i) % 4)
                    .map(|k| {
                        let h = scale * sizes[k] / 2.0;
                        let corners = [[-h, -h], [h, -h], [h, h], [-h, h]]
                            .map(|[x, up]| [scale * 50.0 + x, up]);
                        ring_outline(leant, 90.0 * k as f64, &corners)
                    })
                    .collect();
                let what = format!("{sizes:?}, x{scale}, leant {leant}, from {first}");
                let ring = ring_that_does_not_cross_itself(&sections, &what);
                let v = ring.volume(1e-10).unwrap();
                assert!(rel(v, volume) < 1e-6, "{what}: volume {v} ({volume})");
            }
        }
    }
}

/// #34056: a closed loft through circles about one axis, 10, 20 and 10 in radius at the heights 0, 5
/// and 10, is a ring round that axis: it comes back down inside itself, which is no crossing, and
/// it is not refused. With steps of `√125`, `√125` and 10 and the second derivatives `a, b, a` of
/// the radius, `a + 2 b = −60/125` and `(10/6 + (10 + √125)/3) a + √125 b / 6 = 10/√125`, so
/// `a` = 0.1721 and halfway down the inside, at the height 5, the radius is
/// `10 − 10² a / 8` = 7.85.
#[test]
fn a_closed_loft_that_comes_back_inside_itself_is_a_ring() {
    let sections: Vec<Vec<Curve>> = [(0.0, 10.0), (5.0, 20.0), (10.0, 10.0)]
        .into_iter()
        .map(|(z, r)| vec![circle([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], r)])
        .collect();
    let ring = checked_ring(&sections, "about one axis");
    for (x, inside) in [
        (0.0, false),
        (7.7, false),
        (8.0, true),
        (19.9, true),
        (20.1, false),
    ] {
        let class = ring.classify_point([x, 0.0, 5.0]).unwrap();
        assert_eq!(
            class == solidcore_ops::PointClass::Inside,
            inside,
            "{x} from the axis: {class:?}"
        );
    }
}

/// #34056: a closed loft that no spacing makes sound is refused in the open loft's words. Four
/// level squares, up on one side and down on the other: along a closed way the height turns
/// at a top, and there a wall of level sections turns inside out. And one square at three heights:
/// the wall comes back down on itself and encloses nothing.
#[test]
fn a_closed_loft_that_folds_however_it_is_made_is_refused() {
    let level = |x: f64, z: f64| {
        polygon(&[
            [x - 5.0, -5.0, z],
            [x + 5.0, -5.0, z],
            [x + 5.0, 5.0, z],
            [x - 5.0, 5.0, z],
        ])
    };
    let over = [
        level(0.0, 0.0),
        level(0.0, 10.0),
        level(40.0, 10.0),
        level(40.0, 0.0),
    ];
    let stack = [level(0.0, 0.0), level(0.0, 10.0), level(0.0, 20.0)];
    for (sections, what) in [(&over[..], "up and down"), (&stack[..], "a stack")] {
        let e = loft_with_ends(sections, true, [LoftEnd::Closed; 2], false)
            .map(|_| ())
            .expect_err(what);
        assert!(solidcore_ops::sweep::is_walls_cross(&e), "{what}: {e}");
    }
}

/// #34056: a closed surface loft through sections drawn across themselves is built as they are, as
/// the open one is: the limaçon `r = 1 + 2 cos t`, a cubic spline of one piece, whose inner loop its
/// own outline winds round twice, at 0, 90, 180 and 270 degrees round an axis. No spacing of the
/// sections can change that, so the check on the walls must not take it for theirs. Nothing is made
/// again and nothing is said of it.
#[test]
fn a_closed_surface_loft_through_sections_that_cross_themselves_builds() {
    let sides = 24_usize;
    let mut knots = vec![0.0; 3];
    knots.extend((0..=sides - 2).map(|i| i as f64));
    knots.extend([(sides - 2) as f64; 3]);
    for (scale, leant) in [(1.0, false), (1.0, true), (0.05, false)] {
        let sections: Vec<Vec<Curve>> = (0..4)
            .map(|k| {
                let turn = 90.0 * f64::from(k);
                let (c, s) = (det::cos(turn.to_radians()), det::sin(turn.to_radians()));
                // (`sides + 1` control points, the last the first)
                let points = (0..=sides)
                    .map(|i| {
                        let t = TAU * (i % sides) as f64 / sides as f64;
                        let r = 5.0 * (1.0 + 2.0 * det::cos(t));
                        let out = 50.0 + r * det::cos(t);
                        let [x, y, z] = [out * c, out * s, r * det::sin(t)].map(|x| scale * x);
                        let [x, y, z] = ring_place(leant, true, [x, y, z]);
                        [x, y, z, 1.0]
                    })
                    .collect();
                vec![Curve::Nurbs {
                    degree: 3,
                    points,
                    knots: knots.clone(),
                }]
            })
            .collect();
        let what = format!("x{scale}, leant {leant}");
        let ends = [LoftEnd::Closed; 2];
        let ((sheet, _), found) =
            solidcore_ops::sweep::loft_sheet_with_ends_noted(&sections, ends, false)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert_eq!(
            found,
            solidcore_ops::sweep::LoftWallsFound::Nothing,
            "{what}"
        );
        assert!(
            solidcore_ops::stitch::open_edges(&sheet)
                .unwrap()
                .is_empty(),
            "{what}: a free edge"
        );
        let report = sheet.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{what}: {}", report.text);
    }
}

/// #34056: a groove that narrows and widens again round a closed loft, 10 and 0.5 wide in turn at
/// its floor, stays open and builds. The block of the last test with the groove outward: its width
/// is `5.25 + 4.75 f(u)` with `f` the periodic cubic spline through `1, −1, 1, −1` on uniform
/// knots (every step is as long as the next by symmetry), which turns only at the sections, so the
/// width stays between 0.5 and 10. Over the section `(x, z)` the volume is `(R + x)` times
/// `∮ (a b' − a' b) du = 2 A`, `A = 61/20` for four sections, and `f` drops out of the groove's
/// share, since that integrand is the same on every span and `f` changes sign from each to the
/// next: `2 A (30 · 30 R − 5.25 (15 R + 15² / 2) − (2/3) (15² R / 2 + 15³ / 3))`.
#[test]
fn a_closed_loft_through_a_groove_that_narrows_and_widens_builds() {
    let big_r = 100.0;
    let groove = 5.25 * (15.0 * big_r + 112.5) + 2.0 / 3.0 * (112.5 * big_r + 1125.0);
    let volume = 61.0 / 10.0 * (900.0 * big_r - groove);
    for leant in [false, true] {
        let sections: Vec<Vec<Curve>> = [5.0, 0.25, 5.0, 0.25]
            .into_iter()
            .enumerate()
            .map(|(k, w)| {
                let corners = [
                    [85.0, -15.0],
                    [115.0, -15.0],
                    [115.0, -w - 5.0],
                    [100.0, -w],
                    [100.0, w],
                    [115.0, w + 5.0],
                    [115.0, 15.0],
                    [85.0, 15.0],
                ];
                ring_outline(leant, 90.0 * k as f64, &corners)
            })
            .collect();
        let what = format!("leant {leant}");
        let v = ring_with_its_sheets_walls(&sections, &what)
            .volume(1e-10)
            .unwrap();
        assert!(rel(v, volume) < 1e-6, "{what}: volume {v} ({volume})");
    }
}

/// The section at `degrees` round the axis of a ring, 50 from it to where they join: a half disc of
/// radius 5, away from the axis, on a block 5 by 10. Drawn from its curve `first` on, one after the
/// other: under the block, round, over it, down its back. Placed by [`ring_place`].
fn half_round(leant: bool, degrees: f64, first: usize) -> Vec<Curve> {
    let (c, s) = (
        det::cos(degrees.to_radians()),
        det::sin(degrees.to_radians()),
    );
    let at = |x: f64, up: f64| ring_place(leant, true, [(50.0 + x) * c, (50.0 + x) * s, up]);
    let mut curves = vec![
        line(at(-5.0, -5.0), at(0.0, -5.0)),
        Curve::Arc {
            center: at(0.0, 0.0),
            axis: ring_place(leant, false, [s, -c, 0.0]),
            reference: ring_place(leant, false, [c, s, 0.0]),
            radius: 5.0,
            start: -FRAC_PI_2,
            end: FRAC_PI_2,
        },
        line(at(0.0, 5.0), at(-5.0, 5.0)),
        line(at(-5.0, 5.0), at(-5.0, -5.0)),
    ];
    curves.rotate_left(first);
    curves
}

/// `R S + M` of [`half_round`]: its area 50 + 12.5 π, and its moment about its own middle line,
/// 2/3 · 5³ − 5² / 2 · 10.
fn half_round_moment() -> f64 {
    50.0 * (50.0 + 12.5 * PI) + 250.0 / 3.0 - 125.0
}

/// #34056: ordinary rings close, few sections or many: level squares and strips, whose tops and
/// bottoms are flat rings, sharp corners, corners that point in, a line beside an arc. Each section
/// is the first turned about the axis, so the volume is `2 A ∫∫ ρ dρ dz` over it, `A` the area of
/// the periodic cubic spline through the unit circle's points there ([`closed_spline_area`]):
/// `2 A (R S + M)`, `S` the section's area and `M` its moment about its own middle line. Every wall
/// of such a ring turns right round with it, and no two of them cross.
#[test]
fn ordinary_rings_close_with_their_volume() {
    let big_r = 50.0;
    let star: Vec<[f64; 2]> = (0..10)
        .map(|i| {
            let a = TAU * f64::from(i) / 10.0;
            let r = if i % 2 == 0 { 8.0 } else { 2.0 };
            [r * det::cos(a), r * det::sin(a)]
        })
        .collect();
    let level = |x: f64, z: f64| vec![[-x, -z], [x, -z], [x, z], [-x, z]];
    let outlines: [(&str, Vec<[f64; 2]>); 8] = [
        ("square", level(5.0, 5.0)),
        ("flat strip", level(10.0, 0.5)),
        ("upright strip", level(0.5, 10.0)),
        ("triangle", vec![[-5.0, -5.0], [5.0, -5.0], [0.0, 8.0]]),
        ("sliver", vec![[-10.0, 0.0], [10.0, -0.5], [10.0, 0.5]]),
        ("star", star),
        (
            "corner in",
            vec![
                [-8.0, -8.0],
                [8.0, -8.0],
                [8.0, -4.0],
                [-4.0, -4.0],
                [-4.0, 8.0],
                [-8.0, 8.0],
            ],
        ),
        (
            "slot open upwards",
            vec![
                [-8.0, -8.0],
                [8.0, -8.0],
                [8.0, 8.0],
                [1.0, 8.0],
                [1.0, -4.0],
                [-1.0, -4.0],
                [-1.0, 8.0],
                [-8.0, 8.0],
            ],
        ),
    ];
    for n in [3, 4, 5, 8] {
        let degrees: Vec<f64> = (0..n)
            .map(|k| 360.0 * f64::from(k) / f64::from(n))
            .collect();
        let unit: Vec<[f64; 2]> = degrees
            .iter()
            .map(|a| [det::cos(a.to_radians()), det::sin(a.to_radians())])
            .collect();
        let around = 2.0 * closed_spline_area(&unit);
        for leant in [false, true] {
            for (name, outline) in &outlines {
                let what = format!("{name}, {n} sections, leant {leant}");
                let (mut area, mut moment) = (0.0, 0.0);
                for (i, p) in outline.iter().enumerate() {
                    let q = outline[(i + 1) % outline.len()];
                    let cross = p[0] * q[1] - q[0] * p[1];
                    area += cross / 2.0;
                    moment += (p[0] + q[0]) * cross / 6.0;
                }
                let corners: Vec<[f64; 2]> =
                    outline.iter().map(|[x, up]| [big_r + x, *up]).collect();
                let sections: Vec<Vec<Curve>> = degrees
                    .iter()
                    .map(|a| ring_outline(leant, *a, &corners))
                    .collect();
                let ring = ring_with_its_sheets_walls(&sections, &what);
                let (v, volume) = (
                    ring.volume(1e-10).unwrap(),
                    around * (big_r * area + moment),
                );
                assert!(rel(v, volume) < 1e-6, "{what}: volume {v} ({volume})");
                assert_eq!(faces(&ring), outline.len(), "{what}: a face a side");
            }
            let what = format!("half round, {n} sections, leant {leant}");
            let sections: Vec<Vec<Curve>> =
                degrees.iter().map(|a| half_round(leant, *a, 0)).collect();
            let v = ring_with_its_sheets_walls(&sections, &what)
                .volume(1e-10)
                .unwrap();
            let volume = around * half_round_moment();
            assert!(rel(v, volume) < 1e-6, "{what}: volume {v} ({volume})");
        }
    }
}

/// #34056: which curve a section is drawn from does not change a closed solid loft: each is started
/// where it lies nearest the one before with the two laid over each other, not where they lie nearest
/// in space. There a point's counterpart a third of a turn on is √3 times its distance from the
/// axis away, and the back of the block is nearer to it than that. The half disc has as much of the
/// curve's range as the back, so the second of three sections was started half a loop on: a
/// valid solid of area 9602.1 with the round side running into the back, where the ring's is
/// 10002.5 (integrated on the skin of the volume below).
#[test]
fn a_closed_loft_starts_its_sections_alike_whichever_curve_is_drawn_first() {
    for n in [3_usize, 4, 5, 8] {
        let degrees: Vec<f64> = (0..n).map(|k| 360.0 * k as f64 / n as f64).collect();
        let unit: Vec<[f64; 2]> = degrees
            .iter()
            .map(|a| [det::cos(a.to_radians()), det::sin(a.to_radians())])
            .collect();
        let volume = 2.0 * closed_spline_area(&unit) * half_round_moment();
        for (leant, by) in [(false, 0), (false, 1), (true, 2), (true, 3)] {
            let sections: Vec<Vec<Curve>> = degrees
                .iter()
                .enumerate()
                .map(|(k, a)| half_round(leant, *a, k * by % 4))
                .collect();
            let what = format!("{n} sections, leant {leant}, each {by} curves on");
            let v = checked_ring(&sections, &what).volume(1e-10).unwrap();
            assert!(rel(v, volume) < 1e-6, "{what}: volume {v} ({volume})");
            // drawn alike they are matched as they come, and stay so
            if by == 0 {
                let ends = [LoftEnd::Closed; 2];
                let (kept, _) =
                    solidcore_ops::sweep::loft_with_ends_noted(&sections, true, ends, false, true)
                        .unwrap();
                let v = kept.volume(1e-10).unwrap();
                assert!(rel(v, volume) < 1e-6, "{what}, matched: {v} ({volume})");
            }
        }
    }
}

/// #34056: a ring that waves, in and out and up and down from each section to the next, closes: a
/// level strip 8 by 4 at the radii 40 and 60 and the heights 6 and −6 in turn. By symmetry every
/// step is as long as the next for each corner, so the knots are uniform, and a point `(x, ζ)` of
/// the section goes along `P + x Q` at the height `Z + ζ`, `P` the spline through the sections'
/// middles and `Q` that through the unit circle's points. So the volume is
/// `∫∫∮ Q × (P' + x Q') du dx dζ = 32 ∮ Q × P' du` (the strip lies evenly about x = 0), and with
/// `A` the area of a closed curve that is `32 (A(P + Q) − A(P − Q)) / 2`.
#[test]
fn a_waving_ring_closes_with_its_volume() {
    for n in [4, 6] {
        let radius = |k: usize| if k.is_multiple_of(2) { 40.0 } else { 60.0 };
        let round = |by: f64| -> f64 {
            let points: Vec<[f64; 2]> = (0..n)
                .map(|k| {
                    let a = TAU * k as f64 / n as f64;
                    [
                        (radius(k) + by) * det::cos(a),
                        (radius(k) + by) * det::sin(a),
                    ]
                })
                .collect();
            closed_spline_area(&points)
        };
        let volume = 32.0 * (round(1.0) - round(-1.0)) / 2.0;
        for leant in [false, true] {
            let sections: Vec<Vec<Curve>> = (0..n)
                .map(|k| {
                    let (r, up) = (radius(k), if k % 2 == 0 { 6.0 } else { -6.0 });
                    let corners = [
                        [r - 4.0, up - 2.0],
                        [r + 4.0, up - 2.0],
                        [r + 4.0, up + 2.0],
                        [r - 4.0, up + 2.0],
                    ];
                    ring_outline(leant, 360.0 * k as f64 / n as f64, &corners)
                })
                .collect();
            let what = format!("{n} sections, leant {leant}");
            let v = ring_with_its_sheets_walls(&sections, &what)
                .volume(1e-10)
                .unwrap();
            assert!(rel(v, volume) < 1e-6, "{what}: volume {v} ({volume})");
        }
    }
}

/// The circle of radius 5 about (`x`, `y`, 0) in as many arcs as `pieces` says, the first from
/// `turn` round from +x.
fn round_hole(x: f64, y: f64, turn: f64, pieces: usize) -> Vec<Curve> {
    let step = TAU / pieces as f64;
    (0..pieces)
        .map(|i| Curve::Arc {
            center: [x, y, 0.0],
            axis: Z,
            reference: [1.0, 0.0, 0.0],
            radius: 5.0,
            start: turn + step * i as f64,
            end: turn + step * (i + 1) as f64,
        })
        .collect()
}

/// Arcs of one circle stay apart where another loop of the region touches their joint, and join
/// everywhere else: a circle touched at one point is whole with its seam there, one touched at
/// two is two arcs.
#[test]
fn the_arcs_of_a_region_stay_apart_where_its_loops_touch() {
    use solidcore_ops::sweep::{join_circle_runs, join_circle_runs_of_region};
    rig_fixes();
    // holes in a row, touching at x = 25 and 35, each circle in halves from its left or right
    let row: Vec<Curve> = [(20.0, PI), (30.0, 0.0), (40.0, 0.0)]
        .into_iter()
        .flat_map(|(x, turn)| round_hole(x, 15.0, turn, 2))
        .collect();
    assert_eq!(join_circle_runs(&row, JOIN).unwrap().len(), 3);
    let joined = join_circle_runs_of_region(&row, JOIN).unwrap();
    let ends: Vec<[f64; 2]> = joined
        .iter()
        .map(|c| match c {
            Curve::Arc {
                center, start, end, ..
            } => [center[0] + 5.0 * start.cos(), end - start],
            _ => panic!("not an arc: {c:?}"),
        })
        .collect();
    let want = [[25.0, TAU], [35.0, PI], [25.0, PI], [35.0, TAU]];
    assert_eq!(ends.len(), want.len(), "{ends:?}");
    for (got, want) in ends.iter().zip(want) {
        let off = (got[0] - want[0]).abs().max((got[1] - want[1]).abs());
        assert!(off < 1e-12, "{ends:?}");
    }
    // a single circle in pieces is joined as without the region
    let alone = halves();
    assert_eq!(
        join_circle_runs_of_region(&alone, JOIN).unwrap(),
        join_circle_runs(&alone, JOIN).unwrap()
    );
}

/// A 60 x 30 x 5 plate with round holes of radius 5 that touch, each circle drawn in arcs that
/// start at a touching point or away from it, is a valid solid of 5 (1800 - 25 pi n).
#[test]
fn an_extruded_plate_with_touching_round_holes_is_valid() {
    use solidcore_ops::sweep::join_circle_runs_of_region;
    rig_fixes();
    let rim = polygon(&[
        [0.0, 0.0, 0.0],
        [60.0, 0.0, 0.0],
        [60.0, 30.0, 0.0],
        [0.0, 30.0, 0.0],
    ]);
    let rows: [&[(f64, f64)]; 3] = [
        &[(20.0, 15.0), (30.0, 15.0)],
        &[(20.0, 15.0), (30.0, 15.0), (40.0, 15.0)],
        &[(20.0, 10.0), (30.0, 10.0), (20.0, 20.0)],
    ];
    for holes in rows {
        for turn in [0.0, FRAC_PI_2, PI] {
            let mut curves = rim.clone();
            for &(x, y) in holes {
                curves.extend(round_hole(x, y, turn, 4));
            }
            let curves = join_circle_runs_of_region(&curves, JOIN).unwrap();
            let body = extrude(&curves, Z, 5.0, 0.0, DraftCorner::default(), true).unwrap();
            let report = body.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{holes:?} {turn}: {}", report.text);
            let want = 5.0 * (1800.0 - 25.0 * PI * holes.len() as f64);
            let got = body.volume(1e-9).unwrap();
            assert!(rel(got, want) < 1e-9, "{holes:?} {turn}: {got}, not {want}");
        }
    }
}

/// A round hole about (`x`, `y`) of radius `r`, clockwise as a hole's outline runs, from the
/// angle `turn` in one piece or, with `other`, in two with their second joint there.
fn hole_of(x: f64, y: f64, r: f64, turn: f64, other: Option<f64>) -> Vec<Curve> {
    let arc = |start: f64, end: f64| Curve::Arc {
        center: [x, y, 0.0],
        axis: [0.0, 0.0, -1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: -start,
        end: -end,
    };
    match other {
        None => vec![arc(turn, turn - TAU)],
        Some(other) => vec![arc(turn, other), arc(other, turn - TAU)],
    }
}

/// Holes that touch in a 70 x 44 x 5 plate (tangency-labs/solidcraft#40877): a slot, a circle and
/// a circle in a corner, a rectangle, a circle on its side and a circle on that, and a circle on
/// the long side of a slot. The walls leave a touching line in one direction there, and a circle
/// may touch a line between its ends. Each is a valid solid of 5 times the area left.
#[test]
fn an_extruded_plate_with_uneven_touching_holes_is_valid() {
    use solidcore_ops::sweep::join_circle_runs_of_region;
    rig_fixes();
    let rim = polygon(&[
        [0.0, 0.0, 0.0],
        [70.0, 0.0, 0.0],
        [70.0, 44.0, 0.0],
        [0.0, 44.0, 0.0],
    ]);
    // a slot along x, clockwise from its lower left, its left end in two arcs where `cut`
    let slot = |x: f64, y: f64, to: f64, r: f64, cut: bool| {
        let end = |x: f64, start: f64, end: f64| Curve::Arc {
            center: [x, y, 0.0],
            axis: [0.0, 0.0, -1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start,
            end,
        };
        let line = |from: [f64; 2], to: [f64; 2]| Curve::Line {
            start: [from[0], from[1], 0.0],
            end: [to[0], to[1], 0.0],
        };
        let mut curves = if cut {
            vec![end(x, FRAC_PI_2, PI), end(x, PI, 1.5 * PI)]
        } else {
            vec![end(x, FRAC_PI_2, 1.5 * PI)]
        };
        curves.push(line([x, y + r], [to, y + r]));
        curves.push(end(to, -FRAC_PI_2, FRAC_PI_2));
        curves.push(line([to, y - r], [x, y - r]));
        curves
    };
    let slot_area = |long: f64, r: f64| PI * r * r + 2.0 * r * long;
    let (x, y) = (34.667_007_210_752_12, 28.866_459_914_355_563);
    let uneven = [
        slot(41.701_007_210_752_12, y, 46.928_007_210_752_12, 1.584, true),
        hole_of(x, y, 5.45, 0.0, Some(-FRAC_PI_2)),
        hole_of(x, 20.225_459_914_355_56, 3.191, FRAC_PI_2, None),
    ];
    let (left, right) = (13.911_713_442_741_004, 20.299_713_442_741);
    let (low, high) = (26.097_231_495_004_703, 30.139_231_495_004_704);
    let (cx, cy) = (8.291_713_442_741_003, 28.118_231_495_004_704);
    let (dx, dy) = (8.173_730_560_174_375_f64, 38.475_559_530_720_346_f64);
    let up = (dy - cy).atan2(dx - cx);
    let boxed = [
        polygon(&[
            [left, low, 0.0],
            [left, high, 0.0],
            [right, high, 0.0],
            [right, low, 0.0],
        ]),
        hole_of(cx, cy, 5.62, up, None),
        hole_of(dx, dy, 4.738, up - PI, None),
    ];
    let long = [
        slot(20.0, 20.0, 40.0, 3.0, false),
        hole_of(29.0, 27.0, 4.0, 0.3, None),
    ];
    let square = |r: f64| PI * r * r;
    let cases = [
        (
            uneven.concat(),
            slot_area(5.227, 1.584) + square(5.45) + square(3.191),
        ),
        (
            boxed.concat(),
            (right - left) * (high - low) + square(5.62) + square(4.738),
        ),
        (long.concat(), slot_area(20.0, 3.0) + square(4.0)),
    ];
    for (i, (holes, area)) in cases.into_iter().enumerate() {
        let curves = [rim.clone(), holes].concat();
        let curves = join_circle_runs_of_region(&curves, JOIN).unwrap();
        let body = extrude(&curves, Z, 5.0, 0.0, DraftCorner::default(), true).unwrap();
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{i}: {}", report.text);
        let want = 5.0 * (3080.0 - area);
        let got = body.volume(1e-9).unwrap();
        assert!(rel(got, want) < 1e-9, "{i}: {got}, not {want}");
    }
}

/// #41732: a closed profile (two lines and a cubic) swept along a cubic edge is the same solid
/// from whichever corner its loop is drawn. The wall is skinned over the whole loop, so its two
/// ends meet at that corner: a sample a rounding past the loop's end gave the last end another
/// slope there (paths 1 and 2 from A), and where the corner nearly stands still on the inside of
/// the path's bend, slopes scaled to it folded the net (path 3 from B and C). The volumes are
/// the profile's height integrated over the swept area (from the issue).
#[test]
fn a_swept_profile_is_the_same_solid_from_any_start_corner() {
    rig_fixes();
    let cubic = |points: [[f64; 3]; 4]| Curve::Nurbs {
        degree: 3,
        points: points.map(|[x, y, z]| [x, y, z, 1.0]).to_vec(),
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let (a, b, c) = ([2.25, -30.0, 34.0], [9.0, -30.0, 34.0], [9.0, -30.0, 40.0]);
    let top = cubic([c, [7.0, -30.0, 38.0], [2.25, -30.0, 36.0], a]);
    let mut outline = [line(a, b), line(b, c), top];
    for (second, third, expected) in [
        ([4.5, -24.0], [9.0, -18.0], 456.674),
        ([4.5, -24.0], [6.0, -18.0], 408.592),
        ([2.25, -24.0], [9.0, -18.0], 451.925),
        ([2.25, -24.0], [6.75, -18.0], 415.302),
    ] {
        let path = [[2.25, -30.0], second, third, [9.0, -12.0]].map(|[x, y]| [x, y, 34.0]);
        let mut volumes = Vec::new();
        for start in ["A", "B", "C"] {
            let label = format!("along {path:?} from {start}");
            let (body, _, _) = sweep_placed(&outline, &[cubic(path)], SweepFrame::Follow, true)
                .unwrap_or_else(|e| panic!("{label}: {e}"));
            let report = body.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report:?}");
            let record = body.to_record().unwrap().0;
            assert_eq!((record.faces.len(), record.edges.len()), (5, 9), "{label}");
            let volume = body.volume(1e-6).unwrap();
            assert!(
                (volume - expected).abs() < 0.01,
                "{label}: {volume}, not {expected}"
            );
            volumes.push(volume);
            outline.rotate_left(1);
        }
        for volume in &volumes {
            assert!((volume - volumes[0]).abs() < 1e-3, "{volumes:?}");
        }
    }
}
