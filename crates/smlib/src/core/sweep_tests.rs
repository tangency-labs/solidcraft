//! Extrusions, revolutions, sweeps, lofts and planar faces on solidcore, against closed forms:
//! every result exports to a record that validates.
//!
//! The profiles are built straight into solidcore curves from the curve lists.

use cad_geom::det::DetMath;
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::sync::mpsc;
use std::time::Duration;

use super::sweep::{extrude, face_section, loft, loft_to_point, planar_faces, project_curves, revolve, screw_sweep, sweep_placed, sweep_stations};
use super::{Body, area, bounds, counts, make_box, make_cylinder, to_arrays, volume};
use crate::Error;
use crate::export::native;
use crate::sweeps::{Affine, CornerRefusal, Curve, DraftCorner, Ends, SweepFrame};

/// A case longer than this is a hang.
const TIMEOUT: Duration = Duration::from_secs(300);

const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
    Curve::Line { start: a, end: b }
}

/// The closed polygon through `pts`.
fn polygon(pts: &[[f64; 3]]) -> Vec<Curve> {
    (0..pts.len()).map(|i| line(pts[i], pts[(i + 1) % pts.len()])).collect()
}

/// The square of side `s` from `(x, y)` in the plane z = `z`.
fn square(x: f64, y: f64, s: f64, z: f64) -> Vec<Curve> {
    polygon(&[[x, y, z], [x + s, y, z], [x + s, y + s, z], [x, y + s, z]])
}

/// The circle of `radius` about `axis` through `center`, from `reference`.
fn circle(center: [f64; 3], axis: [f64; 3], reference: [f64; 3], radius: f64) -> Curve {
    Curve::Arc { center, axis, reference, radius, start: 0.0, end: TAU }
}

/// An arc of radius 5 about the z axis from `reference`, from `start` to `end`.
fn arc5(reference: [f64; 3], start: f64, end: f64) -> Curve {
    Curve::Arc { center: [0.0; 3], axis: Z, reference, radius: 5.0, start, end }
}

/// The circle of radius 5 about the z axis as two half arcs in one frame.
fn halves() -> Vec<Curve> {
    vec![arc5([1.0, 0.0, 0.0], 0.0, PI), arc5([1.0, 0.0, 0.0], PI, TAU)]
}

/// The circle of radius 5 about the z axis as a quarter from +x and three quarters from +y.
fn two_frames() -> Vec<Curve> {
    vec![arc5([1.0, 0.0, 0.0], 0.0, FRAC_PI_2), arc5([0.0, 1.0, 0.0], 0.0, 3.0 * FRAC_PI_2)]
}

/// The upper half disc of radius 5 about the z axis, its arc in two quarters.
fn half_disc() -> Vec<Curve> {
    vec![arc5([1.0, 0.0, 0.0], 0.0, FRAC_PI_2), arc5([1.0, 0.0, 0.0], FRAC_PI_2, PI), line([-5.0, 0.0, 0.0], [5.0, 0.0, 0.0])]
}

/// The rectangle from x = 5 to 8 and z = 0 to 4 in the plane y = 0: area 12, centroid at x 6.5.
fn ring_section() -> Vec<Curve> {
    polygon(&[[5.0, 0.0, 0.0], [8.0, 0.0, 0.0], [8.0, 0.0, 4.0], [5.0, 0.0, 4.0]])
}

fn translate(t: [f64; 3]) -> Affine {
    Affine { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t }
}

fn scale_up(s: f64, z: f64) -> Affine {
    Affine { m: [[s, 0.0, 0.0], [0.0, s, 0.0], [0.0, 0.0, 1.0]], t: [0.0, 0.0, z] }
}

#[derive(Clone, Debug)]
enum Op {
    PlanarFaces(Vec<Curve>),
    Extrude(Vec<Curve>, [f64; 3], f64, f64, DraftCorner, bool),
    Revolve(Vec<Curve>, [f64; 3], [f64; 3], f64, bool),
    Sweep(Vec<Curve>, Vec<Curve>, SweepFrame, bool),
    Loft(Vec<Vec<Curve>>, u32, bool),
    LoftToPoint(Vec<Curve>, [f64; 3]),
    Stations(Vec<Curve>, Vec<Affine>, Ends),
    Screw(Vec<Curve>, [f64; 3], [f64; 3], f64, f64, f64),
    /// A screw sweep with a radial law.
    ScrewRadial(Vec<Curve>, [f64; 3], [f64; 3], f64, f64, Vec<(f64, f64)>, f64),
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
    let rect = polygon(&[[0.0, 0.0, 0.0], [30.0, 0.0, 0.0], [30.0, 20.0, 0.0], [0.0, 20.0, 0.0]]);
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
        "extrude_rectangle" => c(Op::Extrude(rect, Z, 10.0, 0.0, DraftCorner::default(), true), Expect::Volume(6000.0)),
        // V = π r² h.
        "extrude_circle" => c(Op::Extrude(disc(), Z, 10.0, 0.0, DraftCorner::default(), true), Expect::Volume(250.0 * PI)),
        // A circle drawn in two halves (split where another sketch curve ends on it), the
        // pieces in the circle's own frame: one wall, as the whole circle sweeps (smlib 7dee48f).
        "extrude_circle_in_two_halves" => c(Op::Extrude(halves(), Z, 10.0, 0.0, DraftCorner::default(), true), Expect::Volume(250.0 * PI)),
        // The same circle as a quarter and three quarters each in its own frame: one wall still,
        // its seam in the middle of the longer piece.
        "extrude_circle_in_two_frames" => c(Op::Extrude(two_frames(), Z, 10.0, 0.0, DraftCorner::default(), true), Expect::Volume(250.0 * PI)),
        // A half disc whose arc is drawn in two quarters, closed by its diameter: the quarters
        // sweep one wall. V = π r² h / 2.
        "extrude_half_disc_split_arc" => c(Op::Extrude(half_disc(), Z, 10.0, 0.0, DraftCorner::default(), true), Expect::Volume(125.0 * PI)),
        // Leaning in by θ, the walls' offsets overlap at the corners and are trimmed where they
        // cross, under every rule: the frustum from side 20 to 20 - 2 h tanθ.
        "extrude_square_drafted_round" => {
            let top = 20.0 - 2.0 * 10.0 * theta.det_tan();
            c(Op::Extrude(square(0.0, 0.0, 20.0, 0.0), Z, 10.0, theta, DraftCorner::Round, true), Expect::Volume(frustum(400.0, top * top, 10.0)))
        }
        "extrude_square_drafted_curvature" => {
            let top = 20.0 - 2.0 * 10.0 * theta.det_tan();
            c(Op::Extrude(square(0.0, 0.0, 20.0, 0.0), Z, 10.0, theta, DraftCorner::Curvature, true), Expect::Volume(frustum(400.0, top * top, 10.0)))
        }
        // No corner: the cone frustum from radius 5 to 5 - h tanθ.
        "extrude_circle_drafted" => {
            let r2 = 5.0 - 10.0 * theta.det_tan();
            c(Op::Extrude(disc(), Z, 10.0, theta, DraftCorner::default(), true), Expect::Volume(frustum(PI * 25.0, PI * r2 * r2, 10.0)))
        }
        // A strip 2 wide leaning in 10° over 10: the long walls meet across the short ones
        // (10 tan 10° > 1) before the far end, and the section closes there along its ridge:
        // the hip roof, ∫ (a - 2tz)(b - 2tz) dz to z* = b / 2t, V = b² (3a - b) / 12t.
        "extrude_draft_wall_closes" => c(
            Op::Extrude(
                polygon(&[[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 2.0, 0.0], [0.0, 2.0, 0.0]]),
                Z,
                10.0,
                10f64.to_radians(),
                DraftCorner::Curvature,
                true,
            ),
            Expect::Volume(4.0 * (3.0 * 20.0 - 2.0) / (12.0 * 10f64.to_radians().det_tan())),
        ),
        // The same strip leaning in so that its long walls meet just at the far end
        // (10 tan θ = 1): it closes there into its ridge with no far cap, the hip
        // roof at t = 0.1, 4 (60 - 2) / 1.2 = 580 / 3.
        "extrude_draft_ridge_on_far_end" => c(
            Op::Extrude(
                polygon(&[[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 2.0, 0.0], [0.0, 2.0, 0.0]]),
                Z,
                10.0,
                0.1f64.det_atan(),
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
                polygon(&[[0.0, 0.0, 0.0], [30.0, 0.0, 0.0], [30.0, 29.0, 0.0], [29.0, 30.0, 0.0], [0.0, 30.0, 0.0]]),
                Z,
                1.0 + 0.5 * std::f64::consts::SQRT_2,
                0.25 * std::f64::consts::PI,
                DraftCorner::Curvature,
                true,
            ),
            Expect::Corner(CornerRefusal::WallCloses),
        ),
        // Pappus: A · θ x̄ = 12 · θ · 6.5.
        "revolve_rectangle_full" => c(Op::Revolve(ring_section(), [0.0; 3], Z, TAU, true), Expect::Volume(12.0 * TAU * 6.5)),
        "revolve_rectangle_quarter" => c(Op::Revolve(ring_section(), [0.0; 3], Z, FRAC_PI_2, true), Expect::Volume(12.0 * FRAC_PI_2 * 6.5)),
        // π r² L, along two lines end to end.
        "sweep_circle_straight" => c(
            Op::Sweep(
                vec![circle([0.0; 3], Z, [1.0, 0.0, 0.0], 2.0)],
                vec![line([0.0; 3], [0.0, 0.0, 6.0]), line([0.0, 0.0, 6.0], [0.0, 0.0, 10.0])],
                SweepFrame::Follow,
                true,
            ),
            Expect::Volume(PI * 4.0 * 10.0),
        ),
        // A quarter of a torus: π r² · R θ.
        "sweep_circle_along_an_arc" => c(
            Op::Sweep(
                vec![circle([10.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 1.0)],
                vec![Curve::Arc { center: [0.0; 3], axis: Z, reference: [1.0, 0.0, 0.0], radius: 10.0, start: 0.0, end: FRAC_PI_2 }],
                SweepFrame::Follow,
                true,
            ),
            Expect::Volume(PI * 10.0 * FRAC_PI_2),
        ),
        // A bent path (a line, then a quarter arc) needs the curve sweep: π r² times the path's
        // length, 10 + 10 π/2, within the walls' fit.
        "sweep_along_a_bent_path" => c(
            Op::Sweep(
                vec![circle([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0)],
                vec![
                    line([0.0; 3], [10.0, 0.0, 0.0]),
                    Curve::Arc { center: [10.0, 10.0, 0.0], axis: Z, reference: [0.0, -1.0, 0.0], radius: 10.0, start: 0.0, end: FRAC_PI_2 },
                ],
                SweepFrame::Follow,
                true,
            ),
            Expect::About(PI * (10.0 + 10.0 * FRAC_PI_2), 1e-4),
        ),
        // A 4 x 3 rectangle round a closed 60 x 40 rounded rectangle (corner radius 8), from the
        // middle of its bottom line: no caps, the walls closing on each other. Pappus: A L, with
        // A = 12 and L = 2 (44 + 24) + 4 (π/2) 8.
        "sweep_round_a_closed_path" => {
            let arc = |c: [f64; 3], r: [f64; 3]| Curve::Arc { center: c, axis: Z, reference: r, radius: 8.0, start: 0.0, end: FRAC_PI_2 };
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
                Op::Sweep(polygon(&[[0.0, -22.0, -1.5], [0.0, -18.0, -1.5], [0.0, -18.0, 1.5], [0.0, -22.0, 1.5]]), path, SweepFrame::Follow, true),
                Expect::About(12.0 * (2.0 * (44.0 + 24.0) + 16.0 * PI), 1e-4),
            )
        }
        // The same rectangle with a 2 x 1 hole in its middle round the same path: each loop sweeps
        // a tube closing on itself, the hole's taken from the outline's. Pappus: (12 - 2) L.
        "sweep_a_ring_round_a_closed_path" => {
            let Op::Sweep(mut profile, path, frame, cap) = case("sweep_round_a_closed_path").op else { panic!() };
            profile.extend(polygon(&[[0.0, -21.0, -0.5], [0.0, -21.0, 0.5], [0.0, -19.0, 0.5], [0.0, -19.0, -0.5]]));
            c(Op::Sweep(profile, path, frame, cap), Expect::About(10.0 * (2.0 * (44.0 + 24.0) + 16.0 * PI), 1e-9))
        }
        // The frustum of a square pyramid: side 20 to 10 over 10.
        "loft_two_squares" => {
            c(Op::Loft(vec![square(0.0, 0.0, 20.0, 0.0), square(5.0, 5.0, 10.0, 10.0)], 1, true), Expect::Volume(frustum(400.0, 100.0, 10.0)))
        }
        // The cone frustum: radius 5 to 3 over 10.
        "loft_two_circles" => c(
            Op::Loft(vec![disc(), vec![circle([0.0, 0.0, 10.0], Z, [1.0, 0.0, 0.0], 3.0)]], 1, true),
            Expect::Volume(frustum(25.0 * PI, 9.0 * PI, 10.0)),
        ),
        // A h / 3.
        "loft_to_point_pyramid" => c(Op::LoftToPoint(square(0.0, 0.0, 10.0, 0.0), [5.0, 5.0, 6.0]), Expect::Volume(200.0)),
        // A square of 2 carried up 10: 40.
        "sweep_stations_prism" => c(
            Op::Stations(
                square(-1.0, -1.0, 2.0, 0.0),
                vec![translate([0.0; 3]), translate([0.0, 0.0, 5.0]), translate([0.0, 0.0, 10.0])],
                Ends::Capped,
            ),
            Expect::Volume(40.0),
        ),
        // Scaled by s = 1 + z/10 on the way: ∫ (2 s)² dz = 4 · 10 · (2³ - 1) / 3.
        "sweep_stations_scaled" => c(
            Op::Stations(square(-1.0, -1.0, 2.0, 0.0), vec![scale_up(1.0, 0.0), scale_up(1.5, 5.0), scale_up(2.0, 10.0)], Ends::Capped),
            Expect::Volume(4.0 * 10.0 * 7.0 / 3.0),
        ),
        // A square thread 1 x 1 from radius 5 to 6, pitch 2, two turns: Pappus along the screw
        // motion (its rise lies in the profile's plane), A · 2π x̄ · turns, the walls within the
        // tolerance of the screw surfaces.
        "screw_sweep_square_thread" => c(
            Op::Screw(polygon(&[[5.0, 0.0, 0.0], [6.0, 0.0, 0.0], [6.0, 0.0, 1.0], [5.0, 0.0, 1.0]]), [0.0; 3], Z, 2.0, 2.0, 1e-5),
            Expect::About(TAU * 5.5 * 2.0, 1e-5),
        ),
        // The same thread moved out by 0 to 1 over its two turns, linearly: Pappus with the
        // centroid at 5.5 + t/2, A · 2π · turns · (5.5 + 1/2).
        "screw_sweep_radial_taper" => c(
            Op::ScrewRadial(
                polygon(&[[5.0, 0.0, 0.0], [6.0, 0.0, 0.0], [6.0, 0.0, 1.0], [5.0, 0.0, 1.0]]),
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

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

#[derive(Debug, PartialEq)]
struct Measured {
    /// The volume of a solid, the area of a sheet.
    size: f64,
    counts: [usize; 3],
    kinds: BTreeMap<String, usize>,
}

fn kinds(rec: &solidcore_record::brep::Brep) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for f in &rec.faces {
        let v = serde_json::to_value(&f.surface).unwrap();
        *out.entry(v["kind"].as_str().unwrap_or("?").to_owned()).or_default() += 1;
    }
    out
}

fn on_core(op: &Op) -> crate::Result<Body> {
    match op {
        Op::PlanarFaces(l) => planar_faces(l),
        Op::Extrude(p, d, dist, draft, corner, cap) => extrude(p, *d, *dist, *draft, *corner, *cap),
        Op::Revolve(p, o, a, angle, cap) => revolve(p, *o, *a, *angle, *cap),
        Op::Sweep(p, path, frame, cap) => sweep_placed(p, path, *frame, *cap).map(|(b, _)| b),
        Op::Loft(s, d, cap) => loft(s, *d, *cap, Default::default()),
        Op::LoftToPoint(s, apex) => loft_to_point(s, *apex),
        Op::Stations(p, s, e) => sweep_stations(p, s, *e),
        Op::Screw(p, o, a, pitch, turns, tol) => screw_sweep(p, *o, *a, *pitch, *turns, None, *tol, false),
        Op::ScrewRadial(p, o, a, pitch, turns, law, tol) => screw_sweep(p, *o, *a, *pitch, *turns, Some(law), *tol, false),
    }
}

/// Runs `f` on its own thread: a hang fails the test instead of stopping the run.
fn timed<T: Send + 'static>(name: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    match rx.recv_timeout(TIMEOUT) {
        Ok(v) => v,
        Err(mpsc::RecvTimeoutError::Disconnected) => match worker.join() {
            Err(p) => std::panic::resume_unwind(p),
            Ok(()) => panic!("{name}: no result"),
        },
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("{name}: solidcore hung (no result after {TIMEOUT:?})"),
    }
}

type Got = std::result::Result<Measured, Error>;

/// Checks a kernel's result against the case's closed form; what it measured, or its error.
fn judge(name: &str, who: &str, expect: &Expect, got: Got) -> Got {
    match (expect, &got) {
        (Expect::Corner(why), Err(g)) => {
            assert!(
                matches!(g, Error::Corner { why: w, at, .. } if w == why && at.iter().all(|x| x.is_finite())),
                "{name}: {who} failed otherwise: {g:?}"
            )
        }
        (Expect::Corner(_), Ok(m)) => panic!("{name}: {who} gave {m:?}, expected {expect:?}"),
        (_, Err(g)) => panic!("{name}: {who} failed: {g}"),
        (Expect::Volume(v) | Expect::Sheet(v), Ok(m)) => assert!(rel(m.size, *v) < 1e-9, "{name}: {who} {} vs analytic {v}", m.size),
        (Expect::About(v, within), Ok(m)) => assert!(rel(m.size, *v) < *within, "{name}: {who} {} vs analytic {v}", m.size),
    }
    got
}

fn solidcore_case(name: &'static str) -> Got {
    timed(name, move || {
        let c = case(name);
        let sheet = matches!(c.expect, Expect::Sheet(_));
        let got = on_core(&c.op).map(|body| {
            let size = if sheet { area(&body, 1e-8) } else { volume(&body, 1e-8) }.unwrap_or_else(|e| panic!("{name}: size: {e}"));
            let n = counts(&body).unwrap();
            let (rec, _) = native(&to_arrays(&body).unwrap()).unwrap_or_else(|e| panic!("{name}: record: {e:?}"));
            solidcore_ops::record_check::validate(&rec).unwrap_or_else(|e| panic!("{name}: record: {e}"));
            bounds(&body).unwrap();
            Measured { size, counts: n, kinds: kinds(&rec) }
        });
        judge(name, "solidcore", &c.expect, got)
    })
}

macro_rules! cases {
    ($($m:ident $([$pign:meta])? $(: $ign:meta)?),* $(,)?) => {$(
        mod $m {
            #[test]
            $(#[$ign])?
            fn solidcore_matches_the_closed_form() {
                let _ = super::solidcore_case(stringify!($m));
            }
        }
    )*};
}

// `: ignore = …` cases fail on solidcore.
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
    sweep_a_ring_round_a_closed_path,
    loft_two_squares,
    loft_two_circles,
    loft_to_point_pyramid,
    sweep_stations_prism,
    sweep_stations_scaled,
    screw_sweep_square_thread,
    screw_sweep_radial_taper,
);

/// Arcs of a profile on one circle sweep one wall face (tangency-labs/smlib 7dee48f): a circle
/// in two pieces extrudes to the faces, edges and vertices of the whole circle (two caps and one
/// cylinder: 3 faces, 3 edges with the seam, 2 vertices) and the area 2πr² + 2πrh; a half disc
/// whose arc is in two quarters to its diameter's plane wall and one cylinder (4 faces, 6 edges,
/// 4 vertices) and the area πr² + πrh + 2rh.
#[test]
fn arcs_on_one_circle_sweep_one_wall() {
    let cases = [
        ("extrude_circle_in_two_halves", [3, 3, 2], 50.0 * PI + 100.0 * PI, true),
        ("extrude_circle_in_two_frames", [3, 3, 2], 50.0 * PI + 100.0 * PI, true),
        // solidcore sweeps a partial arc, merged or drawn whole, to a surface of extrusion (a
        // rational spline in the record) where SMLib made a cylinder: one wall still.
        ("extrude_half_disc_split_arc", [4, 6, 4], 25.0 * PI + 50.0 * PI + 100.0, false),
    ];
    let walls = |kinds: &BTreeMap<String, usize>| kinds.iter().filter(|(k, _)| !k.starts_with("plane")).map(|(_, n)| *n).sum::<usize>();
    for (name, want_counts, want_area, cylinder_on_core) in cases {
        let (counts_got, kinds_got, area_got) = timed(name, move || {
            let body = on_core(&case(name).op).unwrap_or_else(|e| panic!("{name}: {e}"));
            let (rec, _) = native(&to_arrays(&body).unwrap()).unwrap();
            (counts(&body).unwrap(), kinds(&rec), area(&body, 1e-8).unwrap())
        });
        assert_eq!(counts_got, want_counts, "{name}: solidcore faces, edges, vertices");
        assert_eq!(walls(&kinds_got), 1, "{name}: solidcore curved walls {kinds_got:?}");
        if cylinder_on_core {
            assert_eq!(kinds_got.get("cylinder"), Some(&1), "{name}: solidcore walls {kinds_got:?}");
        }
        assert!(rel(area_got, want_area) < 1e-9, "{name}: solidcore area {area_got} vs analytic {want_area}");
    }
}

/// tangency-labs/solidcraft#11224: a rectangle swept round a closed rounded rectangle, turning
/// with it, is built exactly, piece by piece: each of the rectangle's four sides sweeps a plane
/// along each of the path's five line pieces (its bottom line is cut where the profile stands),
/// and round each of its four arcs the two sides square to the arcs' axis sweep flat sectors of
/// a ring (planes) and the two along it cylinders, of radius 6 and 10. So 5 · 4 + 4 · 2 = 28
/// planes and 4 · 2 = 8 cylinders, no B-spline wall (the curve sweep fitted every wall as one),
/// and the volume is Pappus' to 1e-9.
#[test]
fn a_closed_path_of_lines_and_arcs_sweeps_planes_and_cylinders() {
    let Op::Sweep(profile, path, frame, cap) = case("sweep_round_a_closed_path").op else { panic!() };
    let body = sweep_placed(&profile, &path, frame, cap).unwrap().0;
    let (rec, _) = native(&to_arrays(&body).unwrap()).unwrap();
    solidcore_ops::record_check::validate(&rec).unwrap();
    let want = BTreeMap::from([("cylinder".to_owned(), 8), ("plane".to_owned(), 28)]);
    assert_eq!(kinds(&rec), want);
    let v = volume(&body, 1e-8).unwrap();
    let pappus = 12.0 * (2.0 * (44.0 + 24.0) + 16.0 * PI);
    assert!(rel(v, pappus) < 1e-9, "{v} against {pappus}");
}

/// The normal-plane groove of #39486 with the application adapter's own export and flat-array
/// import of each body between the operations (the ops test of the same groove goes through
/// `Body::from_record`, another import), refused or not as the application asks it.
///
/// By hand, h=4/(2π), a=1.3, b=1.5, and P=(r+u,-s v,-2+c v). The screw Jacobian
/// is c(r+u)+s h. Each point stays in the ring for an angle 8/h; the bore clips u at
/// L=sqrt(r²-s²v²)-r and the outer section at U=a(1-|v|/b). Integrating from L to U,
/// -b to b gives the expression below. Subtract from π((r+5)²-r²)8. At r=32 it
/// leaves 7875.8770 mm³, and the mirror image as much. Only the fitted tool walls
/// contribute error, bounded by their area times the requested 4e-4 mm tolerance.
fn command_normal_plane_groove(radius: f64, hand: f64) {
    use cad_geom::plane_geom::PlaneGeom;
    use solidcore_ops::boolean::{BooleanOp, boolean};
    use solidcore_ops::{CheckLevel, session};
    use solidcore_record::{Plane, Vec2, Vec3};

    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    let import = |body: Body| {
        let record = native(&to_arrays(&body).unwrap()).unwrap().0;
        let shaft = crate::Brep::from_round_shaft_record(&record, true, &[]).unwrap();
        shaft.unwrap_or_else(|| crate::Brep::from_record(&record, true).unwrap()).body
    };
    let cylinder = |r, z, height| {
        let circle = [Curve::Arc { center: [0.0, 0.0, z], axis: Z, reference: [1.0, 0.0, 0.0], radius: r, start: 0.6131, end: 0.6131 + TAU }];
        import(extrude(&circle, Z, height, 0.0, DraftCorner::default(), true).unwrap())
    };
    let sound = |made: &solidcore_ops::Result<Option<Body>>| match made {
        Ok(Some(body)) => body.check(CheckLevel::All).is_ok_and(|r| r.is_valid()),
        Ok(None) => true,
        Err(_) => false,
    };
    // (no tool here covers its stock, so a cut that leaves nothing is refused, as in the application)
    let left = |made: &solidcore_ops::Result<Option<Body>>| matches!(made, Ok(Some(_)));
    let stands = |made: &solidcore_ops::Result<Option<Body>>| left(made) && sound(made);
    let once = |stock: &Body, tool: &Body| session::settling_contacts(|| boolean(stock.copy()?, tool.copy()?, BooleanOp::Subtract), sound);
    let cut = |stock: &Body, tool: &Body| {
        let made = session::settling_cylinder_boundaries(|| once(stock, tool), |made| !left(made), stands, stands);
        made.unwrap().unwrap()
    };
    let stock = cylinder(radius + 5.0, 0.0, 8.0);
    let bore = cylinder(radius, -1.0, 10.0);
    let ring = import(cut(&stock, &bore));
    let h = 4.0 / TAU;
    let (c, s) = if radius == 32.0 {
        (0.9998021657862524, 0.01989043209985809)
    } else {
        let hypotenuse = radius.det_hypot(h);
        (radius / hypotenuse, h / hypotenuse)
    };
    let plane = Plane::new(Vec3::new(radius, 0.0, -2.0), Vec3::X, Vec3::new(0.0, -hand * s, c)).unwrap();
    let (c, s) = (plane.y.z, -hand * plane.y.y);
    let (a, b) = (1.3, 1.5);
    let points = [[0.0, -b], [a, 0.0], [0.0, b], [-0.5, b], [-0.5, -b]].map(|[u, v]| {
        let p = plane.to_world(Vec2::new(u, v));
        [p.x, p.y, p.z]
    });
    let tool = screw_sweep(&polygon(&points), [0.0; 3], [0.0, 0.0, hand], hand * 4.0, 3.0, None, 4e-4, false).unwrap();
    let bound = tool.area(1e-8).unwrap() * 4e-4;
    let tool = import(tool);
    let result = cut(&ring, &tool);
    let d = (radius * radius - s * s * b * b).sqrt();
    let turned = c * (radius * a * b + a * a * b / 3.0 + s * s * b * b * b / 3.0);
    let risen = s * h * (a * b + 2.0 * radius * b - b * d - radius * radius / s * (s * b / radius).det_asin());
    let removed = 8.0 / h * (turned + risen);
    let want = 8.0 * PI * ((radius + 5.0) * (radius + 5.0) - radius * radius) - removed;
    let got = result.volume(1e-9).unwrap();
    assert!((got - want).abs() <= bound, "r={radius}, hand={hand}: {got} vs {want}");
    assert!(result.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(result.solid_count().unwrap(), 1);
    // where the cut builds as it always has, that is the answer, to the face
    let first = once(&ring, &tool);
    if stands(&first) {
        assert_eq!(result.counts().unwrap(), first.unwrap().unwrap().counts().unwrap(), "r={radius}");
    }
}

/// A bore whose groove was refused, one that always built, and the mirror image of the first, which
/// was refused as a cut that leaves nothing.
#[test]
fn a_normal_plane_groove_cuts_a_bore_its_corners_lie_a_hair_off() {
    command_normal_plane_groove(32.0, 1.0);
    command_normal_plane_groove(31.0, 1.0);
    command_normal_plane_groove(32.0, -1.0);
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9)
}

fn same_motion(a: &Affine, b: &Affine) -> bool {
    a.m.iter().zip(&b.m).all(|(x, y)| near(*x, *y)) && near(a.t, b.t)
}

/// The motions of a quarter turn about the z axis: by 0, π/4 and π/2.
fn quarter_turn() -> [Affine; 3] {
    [0.0, FRAC_PI_2 / 2.0, FRAC_PI_2].map(|a: f64| {
        let (c, s) = (a.det_cos(), a.det_sin());
        Affine { m: [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] }
    })
}

fn straight_up() -> (Vec<Curve>, Vec<Curve>) {
    (vec![circle([0.0; 3], Z, [1.0, 0.0, 0.0], 2.0)], vec![line([0.0; 3], [0.0, 0.0, 10.0])])
}

fn round_z() -> (Vec<Curve>, Vec<Curve>) {
    (
        vec![circle([10.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 1.0)],
        vec![Curve::Arc { center: [0.0; 3], axis: Z, reference: [1.0, 0.0, 0.0], radius: 10.0, start: 0.0, end: FRAC_PI_2 }],
    )
}

fn check_motions(placed: &[Affine; 3], want: &[Affine; 3]) {
    assert!(placed.iter().zip(want).all(|(a, b)| same_motion(a, b)), "{placed:?}, expected {want:?}");
}

/// `sweep_placed`: along a straight path the profile only moves, by none, half and all of the
/// path; along an arc about z it turns with it about the arc's centre, by none, half and all of
/// the arc's angle.
#[test]
fn sweep_placed_reports_the_motions() {
    let (placed, turned) = timed("placed", || {
        let (p, up) = straight_up();
        let (q, arc) = round_z();
        (sweep_placed(&p, &up, SweepFrame::Follow, true).unwrap().1, sweep_placed(&q, &arc, SweepFrame::Follow, true).unwrap().1)
    });
    check_motions(&placed, &[0.0, 5.0, 10.0].map(|z| translate([0.0, 0.0, z])));
    check_motions(&turned, &quarter_turn());
}

/// A path of two lines that turns by 5e-7 where they meet, as rounded coordinates leave a straight
/// one: a square of side 2 sweeps one wall a side (6 faces with the caps) and ends where the path
/// ends, 5e-6 off the first line, by its motion and by the body's corners. Every section square to
/// x is the square, so V = 4 · 20. (A disc would stay the exact cylinder about its own axis, which
/// the kernel keeps to 1e-5.)
#[test]
fn a_sweep_along_two_nearly_collinear_lines_ends_where_its_path_does() {
    let (placed, corners, got, size) = timed("nearly collinear", || {
        let square = polygon(&[[0.0, -1.0, -1.0], [0.0, 1.0, -1.0], [0.0, 1.0, 1.0], [0.0, -1.0, 1.0]]);
        let path = [line([0.0; 3], [10.0, 0.0, 0.0]), line([10.0, 0.0, 0.0], [20.0, 5e-6, 0.0])];
        let (b, placed) = sweep_placed(&square, &path, SweepFrame::Follow, true).unwrap();
        let (rec, _) = native(&to_arrays(&b).unwrap()).unwrap();
        let corners: Vec<[f64; 3]> = rec.vertices.iter().map(|v| v.point).collect();
        (placed, corners, counts(&b).unwrap(), volume(&b, 1e-8).unwrap())
    });
    assert!(near(placed[2].t, [20.0, 5e-6, 0.0]), "{placed:?}");
    for (y, z) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        assert!(corners.iter().any(|p| near(*p, [20.0, y + 5e-6, z])), "{y}, {z}: {corners:?}");
    }
    assert_eq!(got, [6, 12, 8]);
    assert!(rel(size, 80.0) < 1e-9, "{size}");
}

/// A line, then a quarter turn about z of radius 10, turning with the path: a disc of radius 1 is
/// swept exactly piece by piece, a cylinder and a torus between two caps, V = π (10 + 10 π/2). The
/// motions are none, half of the path's length (all of the line, then (5π/2 - 5)/10 of a radian)
/// and all of it.
#[test]
fn a_line_into_an_arc_sweeps_a_cylinder_and_a_torus() {
    let (placed, got, topology, size) = timed("line into arc", || {
        let Op::Sweep(profile, path, frame, cap) = case("sweep_along_a_bent_path").op else { panic!() };
        let (b, placed) = sweep_placed(&profile, &path, frame, cap).unwrap();
        let (rec, _) = native(&to_arrays(&b).unwrap()).unwrap();
        (placed, kinds(&rec), counts(&b).unwrap(), volume(&b, 1e-8).unwrap())
    });
    assert_eq!(got, BTreeMap::from([("cylinder".to_owned(), 1), ("plane".to_owned(), 2), ("torus".to_owned(), 1)]));
    assert_eq!(topology, [4, 5, 3], "three circles and two seams, a corner on each circle");
    assert!(rel(size, PI * (10.0 + 10.0 * FRAC_PI_2)) < 1e-9, "{size}");
    // turned by `a` about z through (10, 10, 0), after the move of 10 along x
    let turned = |a: f64| {
        let (c, s) = (a.det_cos(), a.det_sin());
        Affine { m: [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]], t: [10.0 + 10.0 * s, 10.0 - 10.0 * c, 0.0] }
    };
    check_motions(&placed, &[translate([0.0; 3]), turned((2.5 * PI - 5.0) / 10.0), turned(FRAC_PI_2)]);
}

/// An open line that reaches past the centre of the path's bend is swept as a sheet: from z = 0 to 2
/// at y = 2, along 10 of line and a quarter turn of radius 1.5, a plane 10 long and a quarter of a
/// cylinder of radius 0.5 (the line stands 0.5 past the axis), 2 (10 + 0.5 π/2) of area.
#[test]
fn an_open_line_past_the_centre_of_a_bend_sweeps_a_sheet() {
    let (faces, size) = timed("sheet past a bend", || {
        let bend = Curve::Arc { center: [10.0, 1.5, 0.0], axis: Z, reference: [0.0, -1.0, 0.0], radius: 1.5, start: 0.0, end: FRAC_PI_2 };
        let path = [line([0.0; 3], [10.0, 0.0, 0.0]), bend];
        let (b, _) = sweep_placed(&[line([0.0, 2.0, 0.0], [0.0, 2.0, 2.0])], &path, SweepFrame::Follow, false).unwrap();
        (counts(&b).unwrap()[0], area(&b, 1e-8).unwrap())
    });
    assert_eq!(faces, 2);
    assert!(rel(size, 20.0 + 0.5 * PI) < 1e-9, "{size}");
}

/// A diagonal 10 above a 10 x 10 x 10 box's top, projected down onto the top: the same diagonal
/// at z = 10.
#[test]
fn project_a_line_onto_a_face() {
    let got = timed("project", || {
        let b = make_box([0.0; 3], [10.0; 3]).unwrap();
        project_curves(&b, [5.0, 5.0, 10.0], 0.01, &[line([1.0, 1.0, 20.0], [9.0, 9.0, 20.0])], [0.0, 0.0, -1.0], 1e-6)
    })
    .unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    let Some((Curve::Nurbs { points, .. }, _)) = got.first() else { panic!("{got:?}") };
    let (a, b) = (points[0], points[points.len() - 1]);
    let ends = [[a[0], a[1], a[2]], [b[0], b[1], b[2]]];
    let want = [[1.0, 1.0, 10.0], [9.0, 9.0, 10.0]];
    assert!((near(ends[0], want[0]) && near(ends[1], want[1])) || (near(ends[0], want[1]) && near(ends[1], want[0])), "{ends:?}");
}

/// A point of a section curve: the rational B-spline at `u` (de Boor on the weighted points).
fn at(c: &Curve, u: f64) -> [f64; 3] {
    let Curve::Nurbs { degree, points, knots } = c else { panic!("{c:?}") };
    let p = *degree;
    let span = (p..points.len()).rev().find(|&i| knots[i] <= u).unwrap_or(p);
    let mut d: Vec<[f64; 4]> = (0..=p).map(|j| points[span - p + j]).map(|[x, y, z, w]| [x * w, y * w, z * w, w]).collect();
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = span - p + j;
            let den = knots[i + p + 1 - r] - knots[i];
            let a = if den > 0.0 { (u - knots[i]) / den } else { 0.0 };
            let prev = d[j - 1];
            for (x, q) in d[j].iter_mut().zip(prev) {
                *x = (1.0 - a) * q + a * *x;
            }
        }
    }
    let [x, y, z, w] = d[p];
    [x / w, y / w, z / w]
}

/// `n + 1` points along each section curve over its interval.
fn samples(got: &[(Curve, [f64; 2])], n: usize) -> Vec<Vec<[f64; 3]>> {
    got.iter().map(|(c, [a, b])| (0..=n).map(|i| at(c, a + (b - a) * i as f64 / n as f64)).collect()).collect()
}

/// The length of the section curves, from chords.
fn length(pts: &[Vec<[f64; 3]>]) -> f64 {
    pts.iter().flat_map(|p| p.windows(2)).map(|w| (0..3).map(|i| (w[1][i] - w[0][i]).det_powi(2)).sum::<f64>().sqrt()).sum()
}

/// A loft from a 10 x 10 square at z = 0 to a 6 x 6 one at z = 10 (degree 1): its front wall
/// runs from y = 0 up to y = 2, so the plane z = 5 cuts it in the line from (9, 1, 5) to
/// (1, 1, 5).
fn square_frustum() -> Vec<Vec<Curve>> {
    vec![square(0.0, 0.0, 10.0, 0.0), square(2.0, 2.0, 6.0, 10.0)]
}

#[test]
fn a_lofted_wall_section_is_the_line_across_it() {
    let got = timed("section", || {
        let b = loft(&square_frustum(), 1, true, Default::default()).unwrap();
        face_section(&b, [5.0, 1.0, 5.0], 0.01, [0.0, 0.0, 5.0], [0.0, 0.0, 1.0], 1e-6)
    })
    .unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    let p = samples(&got, 8);
    let ends = [p[0][0], p[0][8]];
    let want = [[9.0, 1.0, 5.0], [1.0, 1.0, 5.0]];
    assert!((near(ends[0], want[0]) && near(ends[1], want[1])) || (near(ends[0], want[1]) && near(ends[1], want[0])), "{ends:?}");
    assert!(p[0].iter().all(|q| (q[1] - 1.0).abs() < 1e-9 && (q[2] - 5.0).abs() < 1e-9), "{p:?}");
}

/// The plane z = 3 through the side of a cylinder of radius 5 and height 10 on the xy plane: the
/// circle of radius 5 at z = 3, 2π·5 long.
#[test]
fn a_cylinder_side_section_is_its_circle() {
    let got = timed("section", || {
        let b = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
        face_section(&b, [5.0, 0.0, 5.0], 0.01, [0.0, 0.0, 3.0], [0.0, 0.0, 1.0], 1e-7)
    })
    .unwrap();
    let p = samples(&got, 2000);
    for q in p.iter().flatten() {
        assert!(((q[0] * q[0] + q[1] * q[1]).sqrt() - 5.0).abs() < 1e-6 && (q[2] - 3.0).abs() < 1e-9, "{q:?}");
    }
    let len = length(&p);
    assert!((len - TAU * 5.0).abs() < 1e-4, "{len} against {}", TAU * 5.0);
}

/// The plane x = 5 through the top of a 10 mm box: the line (5, 0, 10)-(5, 10, 10) across it.
#[test]
fn a_box_top_section_is_the_line_across_it() {
    let got = timed("section", || {
        let b = make_box([0.0; 3], [10.0; 3]).unwrap();
        face_section(&b, [5.0, 5.0, 10.0], 0.01, [5.0, 5.0, 5.0], [1.0, 0.0, 0.0], 1e-7)
    })
    .unwrap();
    let p = samples(&got, 8);
    assert!(p.iter().flatten().all(|q| (q[0] - 5.0).abs() < 1e-9 && (q[2] - 10.0).abs() < 1e-9), "{p:?}");
    let len = length(&p);
    assert!((len - 10.0).abs() < 1e-6, "{len} against 10");
}

/// The capi's argument checks, before any kernel call.
#[test]
fn hostile_arguments_are_refused() {
    let sq = square(0.0, 0.0, 1.0, 0.0);
    let d = DraftCorner::default();
    for dist in [0.0, -1.0, f64::NAN, 1e10] {
        assert_eq!(extrude(&sq, Z, dist, 0.0, d, true).err(), Some(Error::Argument), "distance {dist}");
    }
    assert_eq!(extrude(&sq, Z, 1.0, FRAC_PI_2, d, true).err(), Some(Error::Argument), "a right-angled draft");
    assert_eq!(extrude(&sq, [0.0; 3], 1.0, 0.0, d, true).err(), Some(Error::Argument), "no direction");
    assert_eq!(extrude(&[], Z, 1.0, 0.0, d, true).err(), Some(Error::Argument), "no profile");
    assert_eq!(extrude(&[line([0.0; 3], [0.0; 3])], Z, 1.0, 0.0, d, true).err(), Some(Error::Argument), "a point");
    assert_eq!(extrude(&[line([f64::NAN; 3], [1.0; 3])], Z, 1.0, 0.0, d, true).err(), Some(Error::Argument));
    // A drafted profile is one loop, square to the direction.
    assert_eq!(extrude(&sq[..3], Z, 1.0, 0.1, d, true).err(), Some(Error::Argument), "an open profile");
    assert_eq!(extrude(&sq, [1.0, 0.0, 0.0], 1.0, 0.1, d, true).err(), Some(Error::Argument), "along the profile");
    let bad_arc = Curve::Arc { center: [0.0; 3], axis: Z, reference: Z, radius: 1.0, start: 0.0, end: 1.0 };
    assert_eq!(extrude(&[bad_arc], Z, 1.0, 0.0, d, false).err(), Some(Error::Argument), "reference along the axis");
    let bad_nurbs = Curve::Nurbs { degree: 1, points: vec![[0.0; 4], [1.0, 0.0, 0.0, 1.0]], knots: vec![0.0, 0.0, 1.0, 1.0] };
    assert_eq!(extrude(&[bad_nurbs], Z, 1.0, 0.0, d, false).err(), Some(Error::Argument), "a zero weight");
    let unclamped = Curve::Nurbs { degree: 1, points: vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]], knots: vec![0.0, 0.5, 1.0, 1.0] };
    assert_eq!(extrude(&[unclamped], Z, 1.0, 0.0, d, false).err(), Some(Error::Argument), "unclamped knots");
    assert_eq!(revolve(&sq, [0.0; 3], Z, 0.0, true).err(), Some(Error::Argument), "no angle");
    assert_eq!(revolve(&sq, [0.0; 3], Z, 7.0, true).err(), Some(Error::Argument), "more than a turn");
    assert_eq!(revolve(&sq, [f64::INFINITY; 3], Z, 1.0, true).err(), Some(Error::Argument));
    assert_eq!(loft(std::slice::from_ref(&sq), 1, true, Default::default()).err(), Some(Error::Argument), "one section");
    assert_eq!(loft(&[sq.clone(), sq.clone()], 4, true, Default::default()).err(), Some(Error::Argument), "degree 4");
    assert_eq!(loft_to_point(&sq, [0.5, 0.5, 0.0]).err(), Some(Error::Argument), "apex in the base's plane");
    // A circle lofts to a point above it: the cone, pi r^2 h / 3 (#11216); in its plane it is refused.
    let cone = loft_to_point(&[circle([0.0; 3], Z, [1.0, 0.0, 0.0], 1.0)], Z).unwrap_or_else(|e| panic!("circle base: {e:?}"));
    let v = volume(&cone, 1e-8).unwrap();
    assert!((v - PI / 3.0).abs() < 1e-6 * PI, "circle base: {v}");
    assert_eq!(
        loft_to_point(&[circle([0.0; 3], Z, [1.0, 0.0, 0.0], 1.0)], [0.5, 0.0, 0.0]).err(),
        Some(Error::Argument),
        "circle, apex in its plane"
    );
    let flat = Affine { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]], t: [0.0; 3] };
    assert_eq!(sweep_stations(&sq, &[translate([0.0; 3]), flat], Ends::Capped).err(), Some(Error::Argument), "a singular map");
    assert_eq!(sweep_stations(&sq, &[translate([0.0; 3])], Ends::Capped).err(), Some(Error::Argument), "one station");
    assert_eq!(screw_sweep(&sq, [0.0; 3], Z, 0.0, 1.0, None, 1e-3, false).err(), Some(Error::Argument), "no pitch");
    let past = solidcore_ops::sweep::SCREW_MAX_TURNS + 1.0;
    assert_eq!(screw_sweep(&sq, [0.0; 3], Z, 1.0, past, None, 1e-3, false).err(), Some(Error::Argument), "too many turns");
    assert_eq!(
        screw_sweep(&sq, [0.0; 3], Z, 1.0, 1.0, Some(&[(0.5, 0.0), (0.2, 0.0)]), 1e-3, false).err(),
        Some(Error::Argument),
        "a law going back"
    );
    assert_eq!(screw_sweep(&sq, [0.0; 3], Z, 1.0, 1.0, Some(&[]), 1e-3, false).err(), Some(Error::Argument), "an empty law");
    let b = make_box([0.0; 3], [1.0; 3]).unwrap();
    assert_eq!(project_curves(&b, [0.5; 3], 0.01, &sq, [0.0; 3], 1e-6).err(), Some(Error::Argument), "no direction");
    assert_eq!(project_curves(&b, [0.5; 3], 0.0, &sq, Z, 1e-6).err(), Some(Error::Argument), "no pick tolerance");
    assert_eq!(face_section(&b, [0.5; 3], 0.01, [0.5; 3], [0.0; 3], 1e-6).err(), Some(Error::Argument), "no plane normal");
}

/// Parity: SolidCraft's sweep along a path none of its own exact sweeps takes (a closed path, a
/// corner, a curve) is solidcore-ops', bit for bit: the body's native bytes and the three
/// placements, or a refusal from both. Turning with a closed loop of lines and arcs that is
/// solidcore-ops' exact sweep round it, `sweep_round_closed_path` (tangency-labs/solidcraft#11224);
/// any other, and translated, `curve_sweep` under the capi's contract. Round a closed path the
/// profiles with holes are swept loop by loop in both, the holes' tubes taken away.
#[test]
fn routed_curve_sweeps_are_solidcore_ops() {
    use super::sweep::ops_curves;
    use solidcore_ops::sweep as ops;
    // a w x h rectangle square to the paths' start (0, -20, 0), either way round
    let rect = |w: f64, h: f64, backwards: bool| {
        let (y, z) = (w / 2.0, h / 2.0);
        let mut p = vec![[0.0, -20.0 - y, -z], [0.0, -20.0 + y, -z], [0.0, -20.0 + y, z], [0.0, -20.0 - y, z]];
        if backwards {
            p.reverse();
        }
        polygon(&p)
    };
    let disc = |r: f64, axis: f64| circle([0.0, -20.0, 0.0], [axis, 0.0, 0.0], [0.0, 1.0, 0.0], r);
    let profiles = [
        rect(4.0, 3.0, false),
        [rect(4.0, 3.0, false), rect(2.0, 1.0, true)].concat(),
        [rect(6.0, 3.0, false), rect(1.0, 1.0, false), rect(1.0, 1.0, true)].concat(),
        vec![disc(2.0, 1.0), disc(1.0, -1.0)],
    ];
    let arc8 = |c: [f64; 3], r: [f64; 3]| Curve::Arc { center: c, axis: Z, reference: r, radius: 8.0, start: 0.0, end: FRAC_PI_2 };
    let rounded = vec![
        line([0.0, -20.0, 0.0], [22.0, -20.0, 0.0]),
        arc8([22.0, -12.0, 0.0], [0.0, -1.0, 0.0]),
        line([30.0, -12.0, 0.0], [30.0, 12.0, 0.0]),
        arc8([22.0, 12.0, 0.0], [1.0, 0.0, 0.0]),
        line([22.0, 20.0, 0.0], [-22.0, 20.0, 0.0]),
        arc8([-22.0, 12.0, 0.0], [0.0, 1.0, 0.0]),
        line([-30.0, 12.0, 0.0], [-30.0, -12.0, 0.0]),
        arc8([-22.0, -12.0, 0.0], [-1.0, 0.0, 0.0]),
        line([-22.0, -20.0, 0.0], [0.0, -20.0, 0.0]),
    ];
    let corner = vec![line([0.0, -20.0, 0.0], [20.0, -20.0, 0.0]), line([20.0, -20.0, 0.0], [20.0, 10.0, 0.0])];
    let curve = vec![Curve::Nurbs {
        degree: 3,
        points: vec![[0.0, -20.0, 0.0, 1.0], [10.0, -20.0, 0.0, 1.0], [20.0, -15.0, 5.0, 1.0], [30.0, -5.0, 5.0, 1.0]],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    }];
    let bits = |m: &[Affine; 3]| m.iter().flat_map(|a| a.m.iter().flatten().chain(&a.t).map(|x| x.to_bits()).collect::<Vec<_>>()).collect::<Vec<_>>();
    let ops_bits =
        |m: &[ops::Affine; 3]| m.iter().flat_map(|a| a.m.iter().flatten().chain(&a.t).map(|x| x.to_bits()).collect::<Vec<_>>()).collect::<Vec<_>>();
    let mut swept = 0;
    for path in [&rounded, &corner, &curve] {
        for profile in &profiles {
            for (frame, of) in [(SweepFrame::Follow, ops::SweepFrame::Follow), (SweepFrame::Translate, ops::SweepFrame::Translate)] {
                for cap in [true, false] {
                    let ours = sweep_placed(profile, path, frame, cap);
                    let (curves, along) = (ops_curves(profile), ops_curves(path));
                    let exact = match frame {
                        SweepFrame::Follow => ops::sweep_round_closed_path(&curves, &along, cap),
                        SweepFrame::Translate => Ok(None),
                    };
                    let direct = match exact {
                        Ok(Some(built)) => Ok(built),
                        _ => ops::curve_sweep(&curves, &along, of, cap, solidcore_ops::Contract::Closed),
                    };
                    match (ours, direct) {
                        (Ok((b, m)), Ok((ob, om))) => {
                            assert_eq!(b.to_smb(false).unwrap(), ob.to_smb(false).unwrap(), "{frame:?} {cap} {profile:?} {path:?}");
                            assert_eq!(bits(&m), ops_bits(&om));
                            swept += 1;
                        }
                        (Err(_), Err(_)) => {}
                        (ours, direct) => {
                            panic!("{frame:?} {cap}: {:?} against {:?}", ours.map(|(b, _)| counts(&b)), direct.map(|(b, _)| counts(&b).unwrap()))
                        }
                    }
                }
            }
        }
    }
    assert!(swept >= 24, "{swept} sweeps compared");
}

/// The sides of a tab `long` along +X from `foot`, the middle of its base, `radius` wide either way
/// with a half-round end. A draft that uses that end up is refused: a smaller round goes on as a
/// sharp corner (#38114).
fn half_round_tab([x, y]: [f64; 2], long: f64, radius: f64) -> [Curve; 3] {
    let (end, low, high) = (x + long, y - radius, y + radius);
    [
        line([x, low, 0.0], [end, low, 0.0]),
        Curve::Arc { center: [end, y, 0.0], axis: Z, reference: [1.0, 0.0, 0.0], radius, start: -FRAC_PI_2, end: FRAC_PI_2 },
        line([end, high, 0.0], [x, high, 0.0]),
    ]
}

/// solidcraft#36572: a wall that closes before the far end is refused with the size of what
/// closes, how far from the start, and a distance and a draft that build. Leaning in 45° over 5
/// each part closes as far on as its half width or its radius: the half-round end, of radius 1, of a
/// tab on a square at 1. With a strip 0.2 wide on that square too, the strip closes first, at 0.1,
/// and is the one named, though the kernel refuses the round before it looks at the strip.
#[test]
fn a_wall_that_closes_says_the_lowest_closing_and_what_builds() {
    use crate::sweeps::{ClosingPart, WallClosing};
    let sides = |rest: &[[f64; 3]]| {
        let mut c = vec![line([0.0; 3], [20.0, 0.0, 0.0]), line([20.0, 0.0, 0.0], [20.0, 9.0, 0.0])];
        c.extend(half_round_tab([20.0, 10.0], 5.0, 1.0));
        let ends = std::iter::once([20.0, 11.0, 0.0]).chain(rest.iter().copied()).collect::<Vec<_>>();
        c.extend(ends.windows(2).map(|w| line(w[0], w[1])));
        c
    };
    let square = sides(&[[20.0, 20.0, 0.0], [0.0, 20.0, 0.0], [0.0; 3]]);
    let with_strip = sides(&[[20.0, 20.0, 0.0], [0.2, 20.0, 0.0], [0.2, 40.0, 0.0], [0.0, 40.0, 0.0], [0.0; 3]]);
    let slope = 0.25 * PI;
    for (profile, part, size, depth) in [(square, ClosingPart::Arc, 1.0, 1.0), (with_strip, ClosingPart::Strip, 0.2, 0.1)] {
        let build = |distance: f64, draft: f64| extrude(&profile, Z, distance, draft, DraftCorner::Curvature, true);
        let Err(Error::Corner { why: CornerRefusal::WallCloses, closing: Some(c), .. }) = build(5.0, slope) else { panic!("{part:?}") };
        let WallClosing { distance: Some(distance), draft: Some(draft), .. } = c else { panic!("{c:?}") };
        assert_eq!(c.part, part);
        assert!((c.depth - depth).abs() < 1e-6 && c.size.is_some_and(|s| (s - size).abs() < 1e-6), "{c:?}");
        let gentlest = (depth / 5.0).det_atan() * 180.0 / PI;
        assert!(distance < depth && distance > 0.99 * depth && draft < gentlest && draft > 0.99 * gentlest, "{c:?}");
        assert!(build(distance, slope).is_ok() && build(5.0, draft / 180.0 * PI).is_ok(), "{c:?}");
    }
}

/// solidcraft#36572: at the height a strip closes, its end wall closes and the corner at its foot
/// reaches its other side. Whichever the kernel takes first, for any width beside the strip and any
/// curve the outline starts at, it is the strip that closes: 0.2 wide and leaning in 45°, at 0.1.
#[test]
fn a_strip_is_named_wherever_its_outline_starts() {
    for wide in [2.0, 10.0] {
        for x in [0.0, 20.0] {
            let corners = [[0.0, 0.0], [wide, 0.0], [wide, 20.0], [0.2, 20.0], [0.2, 40.0], [0.0, 40.0]].map(|[u, v]| [x + u, v, 0.0]);
            for first in 0..corners.len() {
                let mut outline: Vec<Curve> = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, b)| line(*a, *b)).collect();
                outline.rotate_left(first);
                for lean in [0.25 * PI, 0.05] {
                    let refused = extrude(&outline, Z, 10.0, lean, DraftCorner::Curvature, true);
                    let at = format!("{wide} wide at {x} from curve {first}, leaning {lean}: {:?}", refused.as_ref().err());
                    let Err(Error::Corner { why: CornerRefusal::WallCloses, closing: Some(c), .. }) = refused else { panic!("{at}") };
                    assert_eq!(c.part, crate::sweeps::ClosingPart::Strip, "{at}");
                    assert!((c.depth * lean.det_tan() - 0.1).abs() < 1e-6 && c.distance.is_some() && c.draft.is_some(), "{at}");
                }
            }
        }
    }
}

/// solidcraft#36572: of the half-round ends of eight tabs, of radii 8 to 1 in the profile's order,
/// the one of radius 1 closes first, though the kernel looks at it last: leaning in 45°, at 1.
#[test]
fn a_draft_that_closes_many_rounds_names_the_smallest() {
    let mut comb = vec![line([0.0; 3], [40.0, 0.0, 0.0])];
    let mut foot = [40.0, 0.0, 0.0];
    for (tab, radius) in (0..8).zip((1..=8).rev()) {
        let (radius, middle) = (f64::from(radius), 10.0 + 20.0 * f64::from(tab));
        comb.push(line(foot, [40.0, middle - radius, 0.0]));
        comb.extend(half_round_tab([40.0, middle], 10.0, radius));
        foot = [40.0, middle + radius, 0.0];
    }
    let top = [40.0, 160.0, 0.0];
    comb.extend([line(foot, top), line(top, [0.0, 160.0, 0.0]), line([0.0, 160.0, 0.0], [0.0; 3])]);
    let build = |distance: f64| extrude(&comb, Z, distance, 0.25 * PI, DraftCorner::Curvature, true);
    let Err(Error::Corner { why: CornerRefusal::WallCloses, closing: Some(c), .. }) = build(20.0) else { panic!("built") };
    assert_eq!(c.part, crate::sweeps::ClosingPart::Arc);
    assert!((c.depth - 1.0).abs() < 1e-6 && c.size.is_some_and(|r| (r - 1.0).abs() < 1e-6), "{c:?}");
    assert!(c.distance.is_some_and(|d| d < 1.0 && build(d).is_ok()), "{c:?}");
}
