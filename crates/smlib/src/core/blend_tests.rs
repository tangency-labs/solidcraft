//! Fillets and chamfers on solidcore, against closed forms: every result exports to a record that
//! validates.
//!
//! The bodies are solidcore's own boxes and cylinders.

use cad_geom::det::DetMath;
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::sync::mpsc;
use std::time::Duration;

use super::blend::{Corners, blend, blend_dropping, blend_holes, chamfer_sides, fillet_variable};
use super::boolean::boolean;
use super::{Body, counts, make_box, make_cylinder, to_arrays, volume};
use crate::export::native;
use crate::{Blend, BooleanOp, ChamferSecond, Error, Turn};

/// A case longer than this is a hang.
const TIMEOUT: Duration = Duration::from_secs(300);

/// How near a pick point must be.
const TOL: f64 = 0.01;

#[derive(Clone, Copy, Debug)]
enum Shape {
    Box([f64; 3], [f64; 3]),
    Cylinder([f64; 3], f64, f64),
    /// A box (corner, size) less a cylinder along z (base centre, radius, height).
    Holed([f64; 3], [f64; 3], [f64; 3], f64, f64),
}

impl Shape {
    fn core(self) -> Body {
        match self {
            Shape::Box(o, s) => make_box(o, s),
            Shape::Cylinder(o, r, h) => make_cylinder(o, r, h),
            Shape::Holed(o, s, c, r, h) => {
                boolean(&make_box(o, s).unwrap(), &make_cylinder(c, r, h).unwrap(), BooleanOp::Subtract).map(|b| b.unwrap())
            }
        }
        .unwrap()
    }
}

#[derive(Clone, Debug)]
enum Op {
    /// `Brep::blend` of one kind, one size for every edge.
    Blend(Shape, Blend, Vec<[f64; 3]>, f64),
    /// `Brep::chamfer_sides`.
    Sides(Shape, Vec<[f64; 3]>, f64, ChamferSecond, [f64; 3]),
    /// `Brep::blend_setback` of rounds: edges, radius, corners, setbacks.
    Setback(Shape, Vec<[f64; 3]>, f64, Vec<[f64; 3]>, Vec<f64>),
    /// `Brep::fillet_variable`: edge point, start, degree, knots, radii.
    Variable(Shape, [f64; 3], [f64; 3], usize, Vec<f64>, Vec<f64>),
}

/// What a case must give.
#[derive(Clone, Debug)]
enum Expect {
    /// A body of this volume (relative 1e-9).
    Volume(f64),
    /// A body of this volume to this relative accuracy.
    Near(f64, f64),
    /// A body whose volume lies strictly between these.
    Between(f64, f64),
    /// This error.
    Fails(Error),
}

struct Case {
    op: Op,
    expect: Expect,
}

/// A 30 x 20 x 10 block from the origin.
const BLOCK: Shape = Shape::Box([0.0; 3], [30.0, 20.0, 10.0]);
const ABC: f64 = 6000.0;
/// Its top front edge, along x at y = 0, z = 10, 30 long.
const TOP_FRONT: [f64; 3] = [15.0, 0.0, 10.0];

/// The cross-section a round of radius r takes from a right-angled edge: (1 - π/4) r².
fn spandrel(r: f64) -> f64 {
    (1.0 - PI / 4.0) * r * r
}

fn case(name: &str) -> Case {
    let c = |op, expect| Case { op, expect };
    let r = 2.0;
    match name {
        // abc - (1 - π/4) r² L.
        "fillet_one_edge" => c(Op::Blend(BLOCK, Blend::Round, vec![TOP_FRONT], r), Expect::Volume(ABC - spandrel(r) * 30.0)),
        // Every edge rounded at r, the corners spheres: (a-2r)(b-2r)(c-2r) + 2r Σ(faces less
        // 2r) + πr² Σ(edges less 2r) + 4/3 πr³.
        "fillet_all_edges" => {
            let (a, b, h) = (30.0 - 2.0 * r, 20.0 - 2.0 * r, 10.0 - 2.0 * r);
            let v = a * b * h + 2.0 * r * (a * b + b * h + h * a) + PI * r * r * (a + b + h) + 4.0 / 3.0 * PI * r * r * r;
            let mut edges = Vec::new();
            for (y, z) in [(0.0, 0.0), (20.0, 0.0), (0.0, 10.0), (20.0, 10.0)] {
                edges.push([15.0, y, z]);
            }
            for (x, z) in [(0.0, 0.0), (30.0, 0.0), (0.0, 10.0), (30.0, 10.0)] {
                edges.push([x, 10.0, z]);
            }
            for (x, y) in [(0.0, 0.0), (30.0, 0.0), (0.0, 20.0), (30.0, 20.0)] {
                edges.push([x, y, 5.0]);
            }
            c(Op::Blend(BLOCK, Blend::Round, edges, r), Expect::Volume(v))
        }
        // The curvature section's default thumbweight is equal area (fork 6148773): on the
        // round's rails it takes off what the ball's circle does, abc - (1 - π/4) r² L.
        "fillet_curvature_one_edge" => {
            c(Op::Blend(BLOCK, Blend::Curvature, vec![TOP_FRONT], r), Expect::Volume(ABC - (1.0 - PI / 4.0) * r * r * 30.0))
        }
        // abc - d² L / 2.
        "chamfer_one_edge" => c(Op::Blend(BLOCK, Blend::Chamfer, vec![TOP_FRONT], r), Expect::Volume(ABC - r * r * 30.0 / 2.0)),
        // abc - d1 d2 L / 2: 2 back along the top (the face leaning most along +z), 3 down the
        // front.
        "chamfer_two_distances" => {
            c(Op::Sides(BLOCK, vec![TOP_FRONT], 2.0, ChamferSecond::Distance(3.0), [0.0, 0.0, 1.0]), Expect::Volume(ABC - 2.0 * 3.0 * 30.0 / 2.0))
        }
        // 2 back along the top, at 30° to it: d tan 30° down the front.
        "chamfer_distance_angle" => c(
            Op::Sides(BLOCK, vec![TOP_FRONT], 2.0, ChamferSecond::Angle(PI / 6.0), [0.0, 0.0, 1.0]),
            Expect::Volume(ABC - 2.0 * 2.0 * (PI / 6.0).det_tan() * 30.0 / 2.0),
        ),
        // A 5 mm cylinder 10 high, its top rim rounded at 1. Pappus: the spandrel (1 - π/4) r²,
        // its centroid (10 - 3π)/(12 - 3π) r in from the rim, swept round the axis.
        "fillet_cylinder_rim" => {
            let (big, h, r) = (5.0, 10.0, 1.0);
            let inset = (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI) * r;
            c(
                Op::Blend(Shape::Cylinder([0.0; 3], big, h), Blend::Round, vec![[0.0, big, h]], r),
                Expect::Volume(PI * big * big * h - 2.0 * PI * (big - inset) * spandrel(r)),
            )
        }
        // The three edges at the corner (30, 20, 10) rounded at r, the corner set back 4 along
        // each. Without a setback the corner is a sphere's octant, and the block keeps
        // abc - (1 - π/4) r² Σ(L - r) - (1 - π/6) r³; the setback changes only what lies within
        // s + r of the corner, a cube of side s + r.
        "setback_corner" => {
            let s = 4.0;
            let plain = ABC - spandrel(r) * (30.0 + 20.0 + 10.0 - 3.0 * r) - (1.0 - PI / 6.0) * r * r * r;
            let near = (s + r) * (s + r) * (s + r);
            c(
                Op::Setback(BLOCK, vec![[15.0, 20.0, 10.0], [30.0, 10.0, 10.0], [30.0, 20.0, 5.0]], r, vec![[30.0, 20.0, 10.0]], vec![s]),
                Expect::Between(plain - near, plain + near),
            )
        }
        // The top front edge rounded from 1 at x = 0 to 3 at x = 30, linearly, each section
        // square to the edge a quarter circle: abc - (1 - π/4) ∫ r(x)² dx
        // = abc - (1 - π/4) L (r0² + r0 r1 + r1²) / 3. The round is a B-spline surface fitted to
        // those sections, which both kernels build 2.5e-7 short of it (and within 1e-9 of each
        // other), within the solver's fitting tolerance.
        // The union of the balls, r from 1 to 3 along the 30 mm edge: in each plane across the
        // edge, the area between the corner and where each ray from it first enters a ball
        // (Gauss-Legendre in the ray's angle, Simpson along the edge, converged to 1e-8 of the
        // body), 27.857434; the balls' great circles would take (1 - π/4) L (r0² + r0 r1 + r1²) / 3,
        // 27.898239.
        "fillet_variable_linear" => {
            c(Op::Variable(BLOCK, TOP_FRONT, [0.0, 0.0, 10.0], 1, vec![0.0, 0.0, 1.0, 1.0], vec![1.0, 3.0]), Expect::Near(ABC - 27.857434, 1e-6))
        }
        // A round of 12 on a 10 mm cube's top front edge is larger than either face beside it:
        // the fork builds it over the cliffs, on the faces' continuations, and cuts away all of
        // the cube outside the round's cylinder (axis y = 12, z = -2, radius 12). What stays is
        // 10 times the square's part inside that circle, ∫ (√(144 - u²) - 2) du over
        // u = y - 12 from -√140 to -2: 72 (asin(√140/12) - asin(1/6)) - 2 (√140 - 2).
        "fillet_over_a_cliff" => {
            let w = 140f64.sqrt();
            let area = 72.0 * ((w / 12.0).det_asin() - (1.0f64 / 6.0).det_asin()) - 2.0 * (w - 2.0);
            c(Op::Blend(Shape::Box([0.0; 3], [10.0; 3]), Blend::Round, vec![[5.0, 0.0, 10.0]], 12.0), Expect::Volume(10.0 * area))
        }
        // A round of 6 on the top rim of a cylinder of radius 5 is wider than the cylinder.
        "fillet_too_large" => {
            c(Op::Blend(Shape::Cylinder([0.0; 3], 5.0, 10.0), Blend::Round, vec![[0.0, 5.0, 10.0]], 6.0), Expect::Fails(Error::NoRoom))
        }
        "pick_near_nothing" => {
            c(Op::Blend(BLOCK, Blend::Round, vec![TOP_FRONT, [100.0, 100.0, 100.0]], r), Expect::Fails(Error::NoMatch { point: 1 }))
        }
        // A 20 mm cube with a hole of radius 5 along z whose wall touches the face y = 0 along
        // x = 10 (#1390): a 3 mm chamfer of the hole's top rim runs out of that face where the
        // rim meets it tangentially: the top face narrows to a point at (10, 0, 20). The tangent chain the app
        // blends is picked: the rim at 135° and 315° round the hole (away from the cylinder's
        // seam at 0° and the face at 270°), and the two pieces of the top's front edge, which the
        // rim runs on tangentially into at (10, 0, 20).
        "chamfer_hole_rim_touching_a_face" => {
            let d = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
            c(
                Op::Blend(
                    Shape::Holed([0.0; 3], [20.0; 3], [10.0, 5.0, -1.0], 5.0, 22.0),
                    Blend::Chamfer,
                    vec![[10.0 - d, 5.0 + d, 20.0], [10.0 + d, 5.0 - d, 20.0], [5.0, 0.0, 20.0], [15.0, 0.0, 20.0]],
                    3.0,
                ),
                // the hole's wall touches the face y = 0 along the line x = 10: the top narrows
                // between them, widest beside the chamfer at the front edge's far end (20, 0, 20),
                // sqrt(10^2 + 5^2) - 5 from the rim
                Expect::Fails(Error::FaceClosesToPoint { at: Some([10.0, 0.0, 20.0]), walls_gap: Some(nine_places(125f64.sqrt() - 5.0)) }),
            )
        }
        // √3 from all three edges at the corner (0, 0, 10).
        "pick_ambiguous" => c(Op::Blend(BLOCK, Blend::Round, vec![[-1.0, -1.0, 11.0]], r), Expect::Fails(Error::Ambiguous { point: 0 })),
        _ => panic!("{name}"),
    }
}

/// The tolerance a case picks with: the ambiguous point lies √3 from its edges.
fn tolerance(name: &str) -> f64 {
    if name == "pick_ambiguous" { 5.0 } else { TOL }
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

#[derive(Debug, PartialEq)]
struct Measured {
    volume: f64,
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

fn on_core(name: &str, c: &Case) -> crate::Result<Body> {
    let tol = tolerance(name);
    match &c.op {
        Op::Blend(s, kind, points, size) => blend(&s.core(), *kind, points, &[*size], tol, &[], &[], Corners::Filled),
        Op::Sides(s, points, d, second, first) => chamfer_sides(&s.core(), points, tol, *d, *second, *first),
        Op::Setback(s, points, size, corners, setbacks) => {
            blend(&s.core(), Blend::Round, points, &vec![*size; points.len()], tol, corners, setbacks, Corners::Filled)
        }
        Op::Variable(s, point, start, degree, knots, radii) => fillet_variable(&s.core(), *point, tol, *start, *degree, knots, radii),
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

/// `x` rounded to nine decimal places.
fn nine_places(x: f64) -> f64 {
    (x * 1e9).round() / 1e9
}

/// `e` without the size solidcore names for a blend too large ([`Error::TooLarge`]): the C++
/// kernel's [`Error::NoRoom`], which the capi here does not size.
fn without_size(e: Error) -> Error {
    match e {
        Error::TooLarge { .. } => Error::NoRoom,
        // the width is a closest-point solve's: compared to nine places
        Error::FaceClosesToPoint { at, walls_gap } => Error::FaceClosesToPoint { at, walls_gap: walls_gap.map(nine_places) },
        Error::CornerUnsupported { .. } => Error::CornerUnsupported { why: None, at: None },
        e => e,
    }
}

/// Checks a kernel's result against the case's closed form; what it measured, or its error.
fn judge(name: &str, who: &str, expect: &Expect, got: Got) -> Got {
    match (expect, &got) {
        (Expect::Fails(e), Err(g)) => assert_eq!(&without_size(g.clone()), e, "{name}: {who} failed otherwise"),
        (Expect::Fails(e), Ok(m)) => panic!("{name}: {who} gave {m:?}, expected {e:?}"),
        (_, Err(g)) => panic!("{name}: {who} failed: {g}"),
        (Expect::Volume(v), Ok(m)) => assert!(rel(m.volume, *v) < 1e-9, "{name}: {who} volume {} vs analytic {v}", m.volume),
        (Expect::Near(v, within), Ok(m)) => assert!(rel(m.volume, *v) < *within, "{name}: {who} volume {} vs analytic {v}", m.volume),
        (Expect::Between(lo, hi), Ok(m)) => assert!(*lo < m.volume && m.volume < *hi, "{name}: {who} volume {} not in ({lo}, {hi})", m.volume),
    }
    got
}

fn solidcore_case(name: &'static str) -> Got {
    timed(name, move || {
        let c = case(name);
        let got = on_core(name, &c).map(|body| {
            let v = volume(&body, 1e-8).unwrap_or_else(|e| panic!("{name}: volume: {e}"));
            let n = counts(&body).unwrap();
            let (rec, _) = native(&to_arrays(&body).unwrap()).unwrap_or_else(|e| panic!("{name}: record: {e:?}"));
            solidcore_ops::record_check::validate(&rec).unwrap_or_else(|e| panic!("{name}: record: {e}"));
            Measured { volume: v, counts: n, kinds: kinds(&rec) }
        });
        judge(name, "solidcore", &c.expect, got)
    })
}

macro_rules! cases {
    ($($m:ident $(: $ign:meta)?),* $(,)?) => {$(
        mod $m {
            #[test]
            $(#[$ign])?
            fn solidcore_matches_the_closed_form() {
                let _ = super::solidcore_case(stringify!($m));
            }
        }
    )*};
}

cases!(
    fillet_one_edge,
    fillet_all_edges,
    fillet_curvature_one_edge,
    chamfer_one_edge,
    chamfer_two_distances,
    chamfer_distance_angle,
    fillet_cylinder_rim,
    setback_corner,
    fillet_variable_linear,
    fillet_over_a_cliff,
    fillet_too_large,
    chamfer_hole_rim_touching_a_face,
    pick_near_nothing,
    pick_ambiguous,
);

/// A cornered radius law builds, and a chamfer pick that misses still reports no match.
#[test]
fn cornered_variable_fillet_builds_and_chamfer_pick_reports_no_match() {
    let r = timed("cornered_fillet_and_missing_chamfer_edge", || {
        let b = BLOCK.core();
        // 1 to 2 and back to 1: a corner at the middle.
        let bent = fillet_variable(&b, TOP_FRONT, TOL, [0.0, 0.0, 10.0], 1, &[0.0, 0.0, 0.5, 1.0, 1.0], &[1.0, 2.0, 1.0]).map(|_| ());
        // A pick that fails still says so first.
        let far = chamfer_sides(&b, &[[100.0; 3]], TOL, 2.0, ChamferSecond::Distance(3.0), [0.0, 0.0, 1.0]).err();
        (bent, far)
    });
    assert_eq!(r.0, Ok(()));
    assert_eq!(r.1, Some(Error::NoMatch { point: 0 }));
}

/// #199's bar, 14 x 6 x 10, its four upright edges rounded: past r 3 (a full round of the 6 mm
/// ends) the two rounds on each end would cross. solidcore refuses it with the largest radius that
/// builds and its edge (`SolidError::FilletRefused`): 3, and a
/// point halfway up an upright edge; an equal chamfer of the 4 mm rib's top edges past 2, as its
/// distance.
#[test]
fn a_blend_too_large_is_refused_with_the_largest_size_that_fits() {
    let bar = Shape::Box([14.0, 0.0, 0.0], [14.0, 6.0, 10.0]);
    let uprights = [[14.0, 0.0, 5.0], [28.0, 0.0, 5.0], [14.0, 6.0, 5.0], [28.0, 6.0, 5.0]];
    for r in [3.001, 3.5] {
        let start = std::time::Instant::now();
        let e = timed("fit_199", move || blend(&bar.core(), Blend::Round, &uprights, &[r], TOL, &[], &[], Corners::Filled).map(|_| ()).unwrap_err());
        eprintln!("bar uprights r {r} refused in {:?}", start.elapsed());
        let Error::TooLarge { size, kind, at: Some(at), .. } = e else { panic!("{r}: {e:?}") };
        assert!((size - 3.0).abs() < 1e-9 && kind == crate::FitKind::Radius, "{r}: {size} {kind:?}");
        assert!(uprights.iter().any(|p| (0..3).all(|i| (p[i] - at[i]).abs() < 1e-9)), "{r}: {at:?}");
    }
    let rib = Shape::Box([0.0; 3], [40.0, 4.0, 20.0]);
    let top = [[20.0, 0.0, 20.0], [20.0, 4.0, 20.0]];
    let start = std::time::Instant::now();
    let e = timed("fit_1080", move || blend(&rib.core(), Blend::Chamfer, &top, &[3.0], TOL, &[], &[], Corners::Filled).map(|_| ()).unwrap_err());
    eprintln!("rib chamfer d 3 refused in {:?}", start.elapsed());
    let Error::TooLarge { size, kind, at: Some(_), .. } = e else { panic!("{e:?}") };
    assert!((size - 2.0).abs() < 1e-12 && kind == crate::FitKind::Distance, "{size} {kind:?}");
}

/// A round refused as too large names a size it was built at, and that size builds: issue1557's
/// block (25 x 25 x 10, its bottom edges rounded 2) with an upright edge rounded 85.355339. The
/// kernel's estimate, 24.99 (the 25 mm face less its fit margin), builds here, so it is the size
/// named, now as one solidcore built. The time of the refusal with the sizes tried is printed
/// beside the time of the kernel's estimate alone.
#[test]
fn a_refused_round_names_a_size_that_builds() {
    let block = Shape::Box([0.0; 3], [25.0, 25.0, 10.0]).core();
    let bottom = [[12.5, 0.0, 0.0], [25.0, 12.5, 0.0], [12.5, 25.0, 0.0], [0.0, 12.5, 0.0]];
    let rounded = blend(&block, Blend::Round, &bottom, &[2.0], TOL, &[], &[], Corners::Filled).unwrap();
    let edge = [[25.0, 0.0, 6.0]];
    let refuse = |r: f64| blend(&rounded, Blend::Round, &edge, &[r], TOL, &[], &[], Corners::Filled).map(|_| ()).unwrap_err();
    let ((estimated, alone), (e, sized)) = std::thread::scope(|scope| {
        let h_est = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let start = std::time::Instant::now();
                let estimated = solidcore_ops::with_estimated_sizes(|| refuse(85.355339));
                (estimated, start.elapsed())
            })
            .expect("spawn estimated refusal worker");
        let start = std::time::Instant::now();
        let e = refuse(85.355339);
        let sized = start.elapsed();
        (h_est.join().unwrap(), (e, sized))
    });
    eprintln!("issue1557 refusal: estimate alone {alone:?} ({estimated}); sizes tried {sized:?} ({e})");
    let Error::TooLarge { size: estimate, builds: false, .. } = estimated else { panic!("{estimated:?}") };
    let Error::TooLarge { size, kind: crate::FitKind::Radius, builds: true, .. } = e else { panic!("{e:?}") };
    assert!(size == estimate && (size - 24.99).abs() < 1e-9, "{size} {estimate}");
    let start = std::time::Instant::now();
    blend(&rounded, Blend::Round, &edge, &[size], TOL, &[], &[], Corners::Filled).unwrap();
    eprintln!("issue1557: the named size alone builds in {:?}", start.elapsed());
}

/// A blend too large reaches SolidCraft's error with ops' reason as ops gives it
/// ([`solidcore_ops::blend::session_refusal`]), one case per reason a SolidCraft blend of
/// boxes and cylinders gives, each the kernel's or ops' own case of that reason
/// (solidcore's `wr696_fit_sizes.rs`): the L's inner edge past its
/// floor's far edge, a square top chamfered across, a bossed can's rim past the boss, both
/// edges of a narrow end, a cube's corner. The collapsed offset's is solidcraft-kernel's
/// `a_ball_as_wide_as_the_round_it_rolls_on_is_refused_saying_why`. ops' thin wall
/// (`BreaksThrough`) builds with SolidCraft's fixes, and the rest reach SolidCraft only from
/// bodies these shapes do not make. These held before the refusals were ops' too: the case
/// pins that they still do.
#[test]
fn each_room_reason_reaches_the_refusal_as_ops_gives_it() {
    use crate::{FitKind as K, RoomReason as R};
    let union = |a: Shape, b: Shape| boolean(&a.core(), &b.core(), BooleanOp::Union).unwrap().unwrap();
    let rim = |r: f64, z: f64| [r * 100f64.to_radians().det_cos(), r * 100f64.to_radians().det_sin(), z];
    #[allow(clippy::type_complexity)]
    let cases: Vec<(&str, Body, Blend, Vec<[f64; 3]>, f64, R, K, [f64; 2])> = vec![
        // the floor beside the wall is 18 wide and the wall 8 high over it. Past 8 the round rolls
        // onto the wall's top edge (tangency-labs/solidcraft#41435: from the first hair past it),
        // and its rail on the floor runs `sqrt(r^2 - (r - 8)^2) = sqrt(16 r - 64)` from the wall:
        // to the floor's far edge at r 24.25. At 30 it leaves the floor: refused, naming 24.25 less the margin
        (
            "l_wall",
            union(Shape::Box([0.0; 3], [20.0, 20.0, 2.0]), Shape::Box([0.0; 3], [2.0, 20.0, 10.0])),
            Blend::Round,
            vec![[2.0, 10.0, 2.0]],
            30.0,
            R::RailLeavesFace,
            K::Radius,
            [24.23, 24.25],
        ),
        // the chamfers take the whole top of a 10 cube at its depth 5, less the margin, as
        // their distance (a can's rim chamfered across its top builds a cone, #17198). At 5
        // itself they build the pyramid the top shrinks to; past it, at 5.5, they are refused
        (
            "square_top",
            Shape::Box([0.0; 3], [10.0; 3]).core(),
            Blend::Chamfer,
            vec![[5.0, 0.0, 10.0], [10.0, 5.0, 10.0], [5.0, 10.0, 10.0], [0.0, 5.0, 10.0]],
            5.5,
            R::FaceConsumed,
            K::Distance,
            [0.0, 5.0],
        ),
        // the bands meet at 7.5, a full round of the 15 wide end
        (
            "narrow_end",
            Shape::Box([0.0; 3], [80.0, 15.0, 20.0]).core(),
            Blend::Round,
            vec![[80.0, 0.0, 10.0], [80.0, 15.0, 10.0]],
            7.6,
            R::BandsOverlap,
            K::Radius,
            [7.49, 7.5],
        ),
        // the corner takes each edge's whole length at 20, less the margin
        (
            "cube_corner",
            Shape::Box([0.0; 3], [20.0; 3]).core(),
            Blend::Round,
            vec![[10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]],
            20.0,
            R::CornersTakeWholeEdge,
            K::Radius,
            [19.98, 20.0],
        ),
    ];
    for (name, body, kind, points, size, reason, fit, [lo, hi]) in cases {
        let e = timed(name, move || blend(&body, kind, &points, &[size], TOL, &[], &[], Corners::Filled).map(|_| ()).err());
        let Some(e) = e else { panic!("{name}: built") };
        let Error::TooLarge { size, kind, at: Some(_), why: Some(why), .. } = e else { panic!("{name}: {e:?}") };
        assert_eq!((why, kind), (reason, fit), "{name}");
        assert!(size > lo && size < hi, "{name}: {size} outside ({lo}, {hi})");
    }
    // The bossed can's rim, which ran into the boss (`RunsIntoMaterial`, fit 4.3), builds since
    // tangency-labs/solidcore#3466: the round keeps its radius and the boss's wall, carried on
    // down, cuts it off. The cylinder (r 7, 48.2 tall) and boss (r 2.7, 2 tall) less, outside
    // the boss's column, the R6.9 round's depth 6.9 - sqrt(6.9^2 - (rho - 0.1)^2) at the
    // distance rho from the axis (midpoint, 400000 points over rho in [2.7, 7]).
    let bossed = union(Shape::Cylinder([0.0; 3], 7.0, 48.2), Shape::Cylinder([0.0, 0.0, 48.2], 2.7, 2.0));
    let built = timed("boss", move || blend(&bossed, Blend::Round, &[rim(7.0, 48.2)], &[6.9], TOL, &[], &[], Corners::Filled).unwrap());
    let n = 400_000_u32;
    let mut taken = 0.0;
    for i in 0..n {
        let rho = 2.7 + 4.3 * (f64::from(i) + 0.5) / f64::from(n);
        taken += rho * (6.9 - (6.9 * 6.9 - (rho - 0.1) * (rho - 0.1)).sqrt());
    }
    taken *= 2.0 * PI * 4.3 / f64::from(n);
    let expected = PI * 49.0 * 48.2 + PI * 2.7 * 2.7 * 2.0 - taken;
    let v = volume(&built, 1e-10).unwrap();
    assert!((v - expected).abs() <= 1e-6 * expected, "boss: {v}, expected {expected}");
}

/// The 4 mm rib's two top edges chamfered 3 mm along the top at 45 degrees (`chamfer_sides`):
/// the setbacks are equal, 3 on each face, so the chamfer is the equal chamfer of
/// `a_blend_too_large_is_refused_with_the_largest_size_that_fits`, whose bands meet at 2.
/// Refused naming 2 as a distance (the kernel's fit read through the chamfer's definition,
/// `FilletSession::chamfer_fit`); the named distance builds and 2.01 is refused. (Before the
/// refusals were ops', only an equal-distance chamfer was sized: this one was a bare no room.)
#[test]
fn a_distance_angle_chamfer_with_equal_setbacks_too_large_names_its_distance() {
    const RIB: Shape = Shape::Box([0.0; 3], [40.0, 4.0, 20.0]);
    const TOP: [[f64; 3]; 2] = [[20.0, 0.0, 20.0], [20.0, 4.0, 20.0]];
    let sides = |d: f64| chamfer_sides(&RIB.core(), &TOP, TOL, d, ChamferSecond::Angle(PI / 4.0), [0.0, 0.0, 1.0]);
    let e = timed("angle_fit", move || sides(3.0).map(|_| ()).unwrap_err());
    let Error::TooLarge { size, kind: crate::FitKind::Distance, at: Some(_), why: Some(crate::RoomReason::BandsOverlap), .. } = e else {
        panic!("{e:?}")
    };
    assert!((size - 2.0).abs() < 1e-9, "{size}");
    timed("angle_fit_builds", move || sides(size).unwrap());
    let above = timed("angle_fit_above", move || sides(2.01).map(|_| ()).unwrap_err());
    assert!(matches!(above, Error::TooLarge { kind: crate::FitKind::Distance, .. }), "{above:?}");
}

/// A setback shorter than where the rails of its corner's rounds cross: the 60 x 40 x 20 box's
/// corner (60, 40, 20) with its three edges rounded 5, set back 1. The kernel refuses it naming
/// 5, the farthest the rails cross an edge from the vertex (solidcore's
/// `a_setback_asked_that_does_not_fit_or_stops_short_is_refused`), as `rails_cross` and as
/// `least`; a setback of 5 passes that test only, so it is not named as building
/// (`builds: false`). The kernel's 8 builds.
#[test]
fn a_setback_short_of_where_the_rails_cross_names_the_least() {
    const BOX: Shape = Shape::Box([0.0; 3], [60.0, 40.0, 20.0]);
    const EDGES: [[f64; 3]; 3] = [[30.0, 40.0, 20.0], [60.0, 20.0, 20.0], [60.0, 40.0, 10.0]];
    let set_back = |s: f64| blend(&BOX.core(), Blend::Round, &EDGES, &[5.0], TOL, &[[60.0, 40.0, 20.0]], &[s], Corners::Filled);
    let e = timed("rails_cross", move || set_back(1.0).map(|_| ()).unwrap_err());
    let Error::SetbackTooShort { least, at: Some(at), builds: false, rails_cross: Some(cross) } = e else { panic!("{e:?}") };
    assert!((cross - 5.0).abs() < 1e-9, "{cross}");
    assert_eq!(least.to_bits(), cross.to_bits());
    assert_eq!(at, [60.0, 40.0, 20.0]);
    timed("rails_cross_builds", move || set_back(8.0).unwrap());
}

/// A knife edge (the cusp of `knife_edge_chamfers`' profile: an arc of radius 21 running out
/// tangent into the top line) chamfered past its arc: the arc is a quarter circle, so its far
/// end, `(TIP - R, -R)`, is `R sqrt 2 = 29.70` from the tip in a straight line, and no distance
/// round it reaches farther (200 is past the circle's diameter too). Refused as a blend with no
/// room on its faces, its line leaving the face it runs along, at the knife edge's middle
/// (solidcraft#32866); no other size is built in its place. 29 builds the closed form of
/// `knife_edge_chamfers`: the triangle tip, top foot, arc foot (`d^3 / 4R`) less the arc's
/// circular segment, `R^2 / 2 (phi - sin phi)`, `phi = 2 asin(d / 2R)`, over the height. (The
/// ball's convention built 200 short of the whole part, naming 184.03, #15250.)
#[test]
fn a_knife_edge_chamfer_past_its_arc_is_refused() {
    use super::sweep::extrude;
    use crate::sweeps::{Curve, DraftCorner};
    const R: f64 = 21.0;
    const TIP: f64 = 62.0 + 1.0 / 6.0;
    const H: f64 = 10.0;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let profile = [
        line([0.0, 0.0], [0.0, -R]),
        line([0.0, -R], [TIP - R, -R]),
        Curve::Arc { center: [TIP, -R, 0.0], axis: [0.0, 0.0, -1.0], reference: [1.0, 0.0, 0.0], radius: R, start: PI, end: 1.5 * PI },
        line([TIP, 0.0], [0.0, 0.0]),
    ];
    let tip = [TIP, 0.0, H / 2.0];
    for d in [200.0, 30.0] {
        let part = extrude(&profile, [0.0, 0.0, 1.0], H, 0.0, DraftCorner::Curvature, true).unwrap();
        let e = timed("knife_past_arc", move || blend(&part, Blend::Chamfer, &[tip], &[d], TOL, &[], &[], Corners::Filled).map(|_| ()).unwrap_err());
        let Error::Refused(solidcore_ops::Error::NoRoomBecause {
            why: crate::RoomReason::RailLeavesFace,
            said: None,
            at: Some(solidcore_ops::RefusedAt::Edge(at)),
            ..
        }) = e
        else {
            panic!("d {d}: {e:?}")
        };
        assert!(at.iter().zip(tip).all(|(a, t)| (a - t).abs() < 1e-9), "d {d}: at {at:?}");
    }
    let part = extrude(&profile, [0.0, 0.0, 1.0], H, 0.0, DraftCorner::Curvature, true).unwrap();
    let cut = timed("knife_29_builds", move || blend(&part, Blend::Chamfer, &[tip], &[29.0], TOL, &[], &[], Corners::Filled).unwrap());
    let d = 29.0_f64;
    let phi = 2.0 * (d / (2.0 * R)).det_asin();
    let before = (TIP - R) * R * H + R * R * (1.0 - PI / 4.0) * H;
    let want = before - (d * d * d / (4.0 * R) - 0.5 * R * R * (phi - phi.det_sin())) * H;
    let v = volume(&cut, 1e-8).unwrap();
    assert!((v - want).abs() < 1e-9 * want, "{v} vs {want}");
}

/// A cliff overflow the fork refuses too (solidcore#960): the
/// three edges at a 20 mm cube's corner rounded r20, their fillet's boundary on two faces'
/// surfaces, has no room, as on the fork, not "not supported": too large, the largest radius that
/// builds 19.99 (the whole edge less solidcore's fit margin), which builds.
#[test]
fn a_cliff_overflow_the_fork_refuses_has_no_room() {
    let corner = [[10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]];
    let r = timed("cliff_refused", move || {
        blend(&Shape::Box([0.0; 3], [20.0; 3]).core(), Blend::Round, &corner, &[20.0; 3], TOL, &[], &[], Corners::Filled).map(|_| ()).unwrap_err()
    });
    let Error::TooLarge { size, kind: crate::FitKind::Radius, at: Some(_), .. } = r else { panic!("{r:?}") };
    assert!((size - 19.99).abs() < 1e-9, "{size}");
    timed("cliff_fit", move || {
        blend(&Shape::Box([0.0; 3], [20.0; 3]).core(), Blend::Round, &corner, &[size; 3], TOL, &[], &[], Corners::Filled).unwrap()
    });
}

/// Two chamfers that overlap (#18178): a 40 high disc of radius 14.5 with a hole of radius 10 off
/// centre by 2, so its top ring is 2.5 wide at the narrowest place. A 1.5 chamfer on the outer
/// circle and on the hole's rim alone each builds, and together their contact lines on the top
/// cross there (1.5 + 1.5 > 2.5): refused as too large for the faces, not as "not a closed solid".
#[test]
fn chamfers_that_overlap_are_too_large_not_a_non_solid() {
    let ring = || {
        let disc = make_cylinder([0.0; 3], 14.5, 40.0).unwrap();
        let hole = make_cylinder([2.0, 0.0, -1.0], 10.0, 42.0).unwrap();
        boolean(&disc, &hole, BooleanOp::Subtract).unwrap().unwrap()
    };
    let (outer, rim) = ([-14.5, 0.0, 40.0], [2.0, 10.0, 40.0]);
    timed("overlap_alone", move || {
        blend(&ring(), Blend::Chamfer, &[outer], &[1.5], TOL, &[], &[], Corners::Filled).unwrap();
        blend(&ring(), Blend::Chamfer, &[rim], &[1.5], TOL, &[], &[], Corners::Filled).unwrap();
    });
    let both = timed("overlap_both", move || {
        blend(&ring(), Blend::Chamfer, &[outer, rim], &[1.5; 2], TOL, &[], &[], Corners::Filled).map(|_| ()).unwrap_err()
    });
    assert!(overlap_refusal(&both), "{both:?}");
}

/// The refusal of blends whose contact lines on a face they share cross: unsized, or sized with
/// the bands' reason.
fn overlap_refusal(e: &Error) -> bool {
    matches!(e, Error::NoRoom | Error::TooLarge { why: Some(crate::RoomReason::BandsOverlap), .. })
}

/// The capi's `overflow_goes_first` (fork 241f7ba): R21 on a 20 cube's edge takes all of both faces
/// that edge lies on, and rounds with it on other edges go after it. With R5 on the corner's other
/// two edges the R21 takes those whole, and their own rounds are built too (#33887): the R21's alone,
/// 20 (F(w) - F(1) - (w - 1)) with F the integral of sqrt(441 - u²) and w = sqrt(440), less what each
/// R5 takes off inside its circle, the integral over 0 < y < 5 of c (20 - z), c = 5 - sqrt(25 - (5 - y)²)
/// and z = 21 - sqrt(441 - (y - 21)²) (the two don't meet: z(5) = 7.4). With R5 on
/// the back upright that upright's round runs above the R21 cylinder, taking the corner's piece
/// over it too (Simpson on 4000 spans, against a bound of its quartic end edge's tolerance).
#[test]
fn overflow_goes_first() {
    let f = |u: f64| 0.5 * (u * (441.0 - u * u).sqrt() + 441.0 * (u / 21.0).det_asin());
    let w = 440f64.sqrt();
    let alone = 20.0 * (f(w) - f(1.0) - (w - 1.0));
    let strip = |t: f64| {
        let y = 15.0 + 5.0 * t.det_sin();
        let zc = 21.0 - (441.0 - (y - 21.0) * (y - 21.0)).sqrt();
        5.0 * (1.0 - t.det_cos()) * (20.0 - zc) * 5.0 * t.det_cos()
    };
    let (n, h) = (4000, 0.5 * PI / 4000.0);
    let mut sum = strip(0.0) + strip(0.5 * PI);
    for i in 1..n {
        sum += f64::from(if i % 2 == 1 { 4 } else { 2 }) * strip(f64::from(i) * h);
    }
    let corner = sum * h / 3.0;
    assert!((corner - 106.612_300_588).abs() < 1e-6, "{corner}");
    // y = 5 (1 - sin t), from the circle's y at z = 20 to 5
    let top = (1.0 - (21.0 - w) / 5.0).det_asin();
    let end = |t: f64| {
        let y = 5.0 * (1.0 - t.det_sin());
        let z = 21.0 - (441.0 - (y - 21.0) * (y - 21.0)).max(0.0).sqrt();
        5.0 * (1.0 - t.det_cos()) * (20.0 - z) * 5.0 * t.det_cos()
    };
    let h = top / f64::from(n);
    let mut taken = end(0.0) + end(top);
    for i in 1..n {
        taken += f64::from(if i % 2 == 1 { 4 } else { 2 }) * end(f64::from(i) * h);
    }
    let taken = taken * h / 3.0;
    assert!((taken - 27.203_329).abs() < 1e-6, "{taken}");
    let cases: [(&[[f64; 3]], &[f64], &[bool], f64, f64); 2] = [
        (&[[10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]], &[21.0, 5.0, 5.0], &[false; 3], alone - 2.0 * taken, 1e-7 * alone),
        (&[[10.0, 0.0, 0.0], [0.0, 20.0, 10.0]], &[21.0, 5.0], &[false, false], alone - corner, 0.02),
    ];
    for (points, sizes, dropped, want, bound) in cases {
        let got = timed("overflow_first", move || {
            let (b, d) = blend_dropping(&Shape::Box([0.0; 3], [20.0; 3]).core(), Blend::Round, Turn::Mitre, points, sizes, 1.0).unwrap();
            native(&to_arrays(&b).unwrap()).unwrap();
            (volume(&b, 1e-8).unwrap(), d)
        });
        println!("overflow first {sizes:?}: {:.9}, expected {want:.9}", got.0);
        assert_eq!(got.1, dropped, "{sizes:?}");
        assert!((got.0 - want).abs() <= bound, "{sizes:?}: {} vs {want}", got.0);
    }
}

/// The capi's `rounds_at_a_concave_face_corner_are_mitred` (WR-642,
/// fork 4f06e72): each edge loses (convex) or gains (concave) the spandrel r²(1 - π/4) along its
/// length, and in the quadrant beyond both walls the mitred rounds take or add r³(5/3 - π/2): a
/// 60 x 40 x 10 plate's 30 x 20 x 5 pocket rim at r2 (15 faces) and r5 (11), a 60 x 60 x 5 plate's
/// 20 x 20 x 15 boss root at r4 (15). And the pocket rim chamfered 5.5, past the pocket's depth:
/// 21000 - (50 d² + 4/3 d³).
#[test]
fn rounds_at_a_concave_face_corner_are_mitred() {
    let made = |a: Body, b: Body, op| boolean(&a, &b, op).unwrap().unwrap();
    let pocket =
        || made(make_box([0.0; 3], [60.0, 40.0, 10.0]).unwrap(), make_box([15.0, 10.0, 5.0], [30.0, 20.0, 6.0]).unwrap(), BooleanOp::Subtract);
    let boss = || made(make_box([0.0; 3], [60.0, 60.0, 5.0]).unwrap(), make_box([20.0, 20.0, 5.0], [20.0, 20.0, 15.0]).unwrap(), BooleanOp::Union);
    let rim = [[30.0, 10.0, 10.0], [30.0, 30.0, 10.0], [15.0, 20.0, 10.0], [45.0, 20.0, 10.0]];
    let root = [[30.0, 20.0, 5.0], [40.0, 30.0, 5.0], [30.0, 40.0, 5.0], [20.0, 30.0, 5.0]];
    let want = |v0: f64, length: f64, r: f64, sign: f64| v0 + sign * (length * r * r * (1.0 - PI / 4.0) + 4.0 * r * r * r * (5.0 / 3.0 - PI / 2.0));
    for (body, edges, r, v, faces) in [
        (pocket(), rim, 2.0, want(21000.0, 100.0, 2.0, -1.0), 15),
        (pocket(), rim, 5.0, want(21000.0, 100.0, 5.0, -1.0), 11),
        (boss(), root, 4.0, want(24000.0, 80.0, 4.0, 1.0), 15),
    ] {
        let b = blend(&body, Blend::Round, &edges, &[r], 0.1, &[], &[], Corners::Filled).unwrap();
        native(&to_arrays(&b).unwrap()).unwrap();
        let got = volume(&b, 1e-12).unwrap();
        println!("mitred r{r}: {} faces, {got:.9}, expected {v:.9}", counts(&b).unwrap()[0]);
        assert_eq!(counts(&b).unwrap()[0], faces, "r{r}");
        assert!(rel(got, v) < 2e-8, "r{r}: {got} vs {v}");
    }
    // Through the flat arrays, as bodies reach a blend in the app (pocket_chamfer_on_a_boolean_body).
    let d = 5.5;
    let flat = super::from_arrays(&to_arrays(&pocket()).unwrap()).unwrap();
    let b = blend(&flat, Blend::Chamfer, &rim, &[d], 0.1, &[], &[], Corners::Filled).unwrap();
    let (got, v) = (volume(&b, 1e-8).unwrap(), 21000.0 - (50.0 * d * d + 4.0 / 3.0 * d * d * d));
    println!("mitred chamfer {d}: {got:.9}, expected {v:.9}");
    assert!(rel(got, v) < 1e-8, "{got} vs {v}");
}

/// A 40 x 30 x 10 plate with a 10 x 10 x 5 boss on it (x 15..25, y 10..20), the boss's four base
/// edges rounded at r 1: at each upright boss edge two concave rounds turn round the sharp convex
/// edge. Each base edge gains the spandrel A = (1 - π/4) r² along its 10, and each corner the
/// rounds' part beyond both walls, whose section's first moment about the upright edge is
/// M = (5/6 - π/4) r³: mitred, 8 M in all; swept, the section revolved a quarter turn at each,
/// 2π M, the corner a horn torus of radii r, r. Swept with unequal radii, or along a pocket's floor
/// (its upright edges sharp and concave), is refused with solidcore's reason.
#[test]
fn rounds_turning_round_a_boss_edge_mitred_or_swept() {
    let made = |a: Body, b: Body, op| boolean(&a, &b, op).unwrap().unwrap();
    let boss =
        move || made(make_box([0.0; 3], [40.0, 30.0, 10.0]).unwrap(), make_box([15.0, 10.0, 10.0], [10.0, 10.0, 5.0]).unwrap(), BooleanOp::Union);
    let pocket =
        move || made(make_box([0.0; 3], [40.0, 30.0, 10.0]).unwrap(), make_box([10.0, 10.0, 5.0], [20.0, 10.0, 6.0]).unwrap(), BooleanOp::Subtract);
    const BASE: [[f64; 3]; 4] = [[20.0, 10.0, 10.0], [25.0, 15.0, 10.0], [20.0, 20.0, 10.0], [15.0, 15.0, 10.0]];
    const RIM: [[f64; 3]; 4] = [[20.0, 10.0, 5.0], [30.0, 15.0, 5.0], [20.0, 20.0, 5.0], [10.0, 15.0, 5.0]];
    let r = 1.0;
    let rounded =
        move |body: Body, at: [[f64; 3]; 4], turn, sizes: [f64; 4]| blend_dropping(&body, Blend::Round, turn, &at, &sizes, 0.1).map(|(b, _)| b);
    // solidcore's tori, and the record's kinds of surface: its torus is a ring torus, so a horn
    // torus's face there is its exact rational form.
    let measured = |b: &Body| {
        use solidcore::surface::surface::p2::SurfaceKind;
        let (rec, _) = native(&to_arrays(b).unwrap()).unwrap();
        rec.validate().unwrap();
        let mut tori = Vec::new();
        {
            let g = b.kernel();
            for f in solidcore::query::api_queries::get_faces(&g).unwrap() {
                if let Some(s) = solidcore::topology::face::p2::surface(&g, f).unwrap()
                    && let SurfaceKind::Torus(t) = s.kind()
                {
                    tori.push((t.major_radius(), t.minor_radius()));
                }
            }
        }
        (volume(b, 1e-10).unwrap(), counts(b).unwrap()[0], tori, kinds(&rec))
    };
    let (mitre, swept) =
        timed("turn", move || (rounded(boss(), BASE, Turn::Mitre, [r; 4]).unwrap(), rounded(boss(), BASE, Turn::Swept, [r; 4]).unwrap()));
    let (vm, fm, tm, km) = measured(&mitre);
    let (vs, fs, ts, ks) = measured(&swept);
    println!("mitre: {vm:.9}, {fm} faces {km:?}; swept: {vs:.9}, {fs} faces {ks:?}, tori {ts:?}");
    let (a, m) = (spandrel(r), (5.0 / 6.0 - PI / 4.0) * r * r * r);
    let base = 12500.0 + 40.0 * a;
    assert!(rel(vm, base + 8.0 * m) < 1e-9, "mitre {vm} vs {}", base + 8.0 * m);
    assert!(rel(vs, base + 2.0 * PI * m) < 1e-9, "swept {vs} vs {}", base + 2.0 * PI * m);
    assert_eq!((fm, tm.len(), km.get("rational_spline")), (15, 0, None));
    assert_eq!((fs, ts.len(), ks.get("rational_spline")), (19, 4, Some(&4)));
    assert!(ts.iter().all(|(major, minor)| (major - r).abs() < 1e-12 && (minor - r).abs() < 1e-12), "{ts:?}");
    // Swept is for rounds only.
    assert_eq!(blend_dropping(&boss(), Blend::Chamfer, Turn::Swept, &BASE, &[r; 4], 0.1).err(), Some(Error::Argument));
    let unequal = timed("turn unequal", move || rounded(boss(), BASE, Turn::Swept, [1.0, 1.5, 1.0, 1.5]).err());
    let rim = timed("turn rim", move || rounded(pocket(), RIM, Turn::Swept, [r; 4]).err());
    println!("unequal: {unequal:?}\nrim: {rim:?}");
    assert!(
        matches!(&unequal, Some(Error::TurnRefused { room: false, why, at: Some(_) }) if why.starts_with("a swept turn is built between constant rounds of one radius")),
        "{unequal:?}"
    );
    assert!(
        matches!(&rim, Some(Error::TurnRefused { room: true, why, at: Some(_) }) if why.contains("round that edge at a radius of at least 1 first")),
        "{rim:?}"
    );
}

/// Solidcore alone: edge attributes across a cliff overflow. A 40 x 30 x 10 block notched below its
/// top at (40, 0), its front and right top edges rounded r8 (their rails run off over the notch).
/// The back and left top edges are each trimmed 8 by those rounds: (0, 30)-(32, 30) and (0, 8)-(0, 30)
/// at z = 10, and each piece keeps its edge's attribute (`Behavior::Copy`), as on the fork.
#[test]
fn an_edge_tag_crosses_a_cliff_overflow() {
    use solidcore::blend::fillet_executive::session::FilletSession;
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::geom::attribute::{Attribute, Behavior};
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::{Brep, EdgeId, edge, vertex};
    use solidcore::{EntityRef, Kernel, Point3};
    fn between(b: &Brep, a: Point3, q: Point3) -> Option<EdgeId> {
        b.edges().ids().find(|&e| {
            let (s, t) = edge::start_end_vertices(b, e).unwrap();
            let (s, t) = (vertex::point(b, s.unwrap()).unwrap(), vertex::point(b, t.unwrap()).unwrap());
            (s.distance(a) < 1e-6 && t.distance(q) < 1e-6) || (s.distance(q) < 1e-6 && t.distance(a) < 1e-6)
        })
    }
    let p = Point3::new;
    let mut k = Kernel::default();
    k.fixes.fillet_trace_reaches_rails = true;
    let block = create_box(&mut k, Point3::ZERO, 40.0, 30.0, 10.0).unwrap();
    let notch = create_box(&mut k, p(35.0, -1.0, -1.0), 6.0, 6.0, 4.0).unwrap();
    let mut b = boolean_difference(&mut k, block, notch).unwrap();
    const ID: u64 = 0x7000_0001;
    let edge_at = |b: &Brep, a, q| between(b, a, q).unwrap();
    for (a, q, v) in [(p(0.0, 30.0, 10.0), p(40.0, 30.0, 10.0), 1), (p(0.0, 0.0, 10.0), p(0.0, 30.0, 10.0), 2)] {
        let e = edge_at(&b, a, q);
        b.add_attribute(EntityRef::Edge(e), Attribute::long(ID, v, Behavior::Copy)).unwrap();
    }
    let rounds = [edge_at(&b, p(0.0, 0.0, 10.0), p(40.0, 0.0, 10.0)), edge_at(&b, p(40.0, 0.0, 10.0), p(40.0, 30.0, 10.0))];
    let mut s = FilletSession::new(&mut k, &mut b).unwrap();
    s.prepare_constant_radius_edges(&mut k, &rounds, 8.0, 1, 1, 1.0).unwrap();
    s.do_fillet(&mut k).unwrap();
    drop(s);
    b.refresh_cached_topology();
    for (a, q, which) in [(p(0.0, 30.0, 10.0), p(32.0, 30.0, 10.0), "back"), (p(0.0, 8.0, 10.0), p(0.0, 30.0, 10.0), "left")] {
        let e = edge_at(&b, a, q);
        assert!(b.entity_attributes(EntityRef::Edge(e)).iter().any(|(_, x)| x.attribute_id() == ID), "the {which} edge lost its attribute");
    }
}

/// Solidcore alone: the pocket rim chamfered 5.5, as WR-642's own test
/// does it, on the body the boolean gives (with the operand's exact UV trims, WR-361):
/// 21000 - (50 d² + 4/3 d³) = 19265.666666667 (the fork, and the same body through the flat
/// arrays). Before WR-654's B-spline run-on it was refused: error 3, Corner Edge Computation
/// Failure (solidcore#1981).
#[test]
fn pocket_chamfer_on_a_boolean_body() {
    use solidcore::blend::fillet_executive::session::FilletSession;
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::{EdgeId, edge, vertex};
    use solidcore::{Kernel, Point3};
    let p = Point3::new;
    let mut k = Kernel::default();
    k.fixes.fillet_trace_reaches_rails = true;
    let plate = create_box(&mut k, Point3::ZERO, 60.0, 40.0, 10.0).unwrap();
    let cut = create_box(&mut k, p(15.0, 10.0, 5.0), 30.0, 20.0, 6.0).unwrap();
    let mut b = boolean_difference(&mut k, plate, cut).unwrap();
    let c = [p(15.0, 10.0, 10.0), p(45.0, 10.0, 10.0), p(45.0, 30.0, 10.0), p(15.0, 30.0, 10.0)];
    let on = |x: Point3, a: Point3, q: Point3| x.distance(a) < 1e-9 || x.distance(q) < 1e-9;
    let ids: Vec<EdgeId> = (0..4)
        .map(|i| {
            let (a, q) = (c[i], c[(i + 1) % 4]);
            b.edges()
                .ids()
                .find(|&e| {
                    let (s, t) = edge::start_end_vertices(&b, e).unwrap();
                    on(vertex::point(&b, s.unwrap()).unwrap(), a, q) && on(vertex::point(&b, t.unwrap()).unwrap(), a, q) && s != t
                })
                .unwrap()
        })
        .collect();
    let mut s = FilletSession::new(&mut k, &mut b).unwrap();
    s.prepare_constant_radius_edges(&mut k, &ids, 5.5, 0, 1, 1.0).unwrap();
    let r = s.do_fillet(&mut k);
    assert!(r.is_ok(), "{} {}", s.error_info().code, s.error_info().comment);
    drop(s);
    b.refresh_cached_topology();
    let v = volume(&Body::from_kernel(b), 1e-8).unwrap();
    let d: f64 = 5.5;
    assert!(rel(v, 21000.0 - (50.0 * d * d + 4.0 / 3.0 * d * d * d)) < 1e-8, "{v}");
}

/// A Ø20 x 20 cylinder with a Ø2 x 4 blind hole in its top face, and a Ø20 x 5 cap joined on top:
/// the cap seals the hole into a void inside one solid (tangency-labs/solidcraft#18287). A 2 mm
/// chamfer or round on the top or the bottom rim keeps the void: two shells, the void's three
/// faces untouched (4 planes, 2 cylinders, and the chamfer's cone or the round's torus as a
/// rational spline), and the record validates (the solid's region lists its outer shell first).
/// Pappus for the rim: the chamfer takes the triangle d²/2, its centroid d/3 in from the rim; the
/// round takes the spandrel, its centroid (10 - 3π)/(12 - 3π) r in.
#[test]
fn a_blend_on_a_cap_that_seals_a_hole_keeps_the_void() {
    let (big, d) = (10.0, 2.0);
    let sealed = move || {
        let body = make_cylinder([0.0; 3], big, 20.0).unwrap();
        let hole = make_cylinder([-4.0, 0.0, 16.0], 1.0, 4.0).unwrap();
        let body = boolean(&body, &hole, BooleanOp::Subtract).unwrap().unwrap();
        let cap = make_cylinder([0.0, 0.0, 20.0], big, 5.0).unwrap();
        boolean(&body, &cap, BooleanOp::Union).unwrap().unwrap()
    };
    let whole = PI * big * big * 25.0 - PI * 4.0;
    let chamfer_inset = d / 3.0;
    let round_inset = (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI) * d;
    for (kind, area, inset) in [(Blend::Chamfer, d * d / 2.0, chamfer_inset), (Blend::Round, spandrel(d), round_inset)] {
        for z in [25.0, 0.0] {
            let b = timed("sealed_cap_rim", move || blend(&sealed(), kind, &[[0.0, -big, z]], &[d], TOL, &[], &[], Corners::Filled).unwrap());
            let v = volume(&b, 1e-10).unwrap();
            let want = whole - 2.0 * PI * (big - inset) * area;
            assert!(rel(v, want) < 1e-9, "{kind:?} at z {z}: volume {v}, want {want}");
            let (rec, _) = native(&to_arrays(&b).unwrap()).unwrap_or_else(|e| panic!("{kind:?} at z {z}: record: {e:?}"));
            solidcore_ops::record_check::validate(&rec).unwrap_or_else(|e| panic!("{kind:?} at z {z}: record: {e}"));
            assert_eq!(rec.shells.len(), 2, "{kind:?} at z {z}");
            assert_eq!(rec.regions.iter().filter(|r| r.void).count(), 1, "{kind:?} at z {z}");
            assert_eq!(counts(&b).unwrap(), [7, 8, 5], "{kind:?} at z {z}");
            let face = if matches!(kind, Blend::Chamfer) { "cone" } else { "rational_spline" };
            let surfaces = BTreeMap::from([("cylinder".to_owned(), 2), ("plane".to_owned(), 4), (face.to_owned(), 1)]);
            assert_eq!(kinds(&rec), surfaces, "{kind:?} at z {z}");
        }
    }
}

/// The second corner lies halfway along the vertical edge, 10 mm from either vertex.
/// It misses both with a small pick radius and ties them with a larger one.
#[test]
fn setback_corner_pick_reports_the_failed_point() {
    let b = Shape::Box([0.0; 3], [60.0, 40.0, 20.0]).core();
    let edges = [[30.0, 40.0, 20.0], [60.0, 20.0, 20.0], [60.0, 40.0, 10.0]];
    let corners = [[60.0, 40.0, 20.0], [60.0, 40.0, 10.0]];
    let pick = |tol| blend_holes(&b, Blend::Round, &edges, &[5.0; 3], tol, &corners, &[8.0; 2], Corners::Open).err();
    assert_eq!(pick(0.1), Some(Error::NoMatch { point: 1 }));
    assert_eq!(pick(11.0), Some(Error::Ambiguous { point: 1 }));
}

/// The corner of r5 rounds at (60, 40, 20) on a 60 x 40 x 20 box, set back 8 and left open: the
/// box's six faces and the three rounds (9 faces, 27 edges, 19 vertices), a sheet, and one hole
/// of nine edges, chained end to start, each beside a face of the sheet. The marked corner is the
/// blend corner's Setback (tangency-labs/solidcore#2988), whose sections and face curves are one
/// edge each; the N x N patch it replaced split each in two (12 edges, 30 and 22).
#[test]
fn a_setback_corner_left_open_returns_its_hole() {
    let edges = [[30.0, 40.0, 20.0], [60.0, 20.0, 20.0], [60.0, 40.0, 10.0]];
    let (open, holes) = timed("setback_open", move || {
        let b = Shape::Box([0.0; 3], [60.0, 40.0, 20.0]).core();
        blend_holes(&b, Blend::Round, &edges, &[5.0; 3], 0.1, &[[60.0, 40.0, 20.0]], &[8.0], Corners::Open).unwrap()
    });
    assert_eq!(counts(&open).unwrap(), [9, 27, 19]);
    assert!(!super::is_manifold_solid(&open).unwrap());
    let [hole] = holes.as_slice() else { panic!("one corner: {holes:?}") };
    assert_eq!(hole.edges.len(), 9);
    let flat = to_arrays(&open).unwrap();
    let (rec, _) = native(&flat).unwrap();
    solidcore_ops::record_check::validate(&rec).unwrap();
    let ends = &flat.ints[&crate::flat::EDGE_VERTICES];
    let end = |h: &crate::HoleEdge, last: bool| ends[2 * h.edge + usize::from(h.forward == last)];
    for (k, h) in hole.edges.iter().enumerate() {
        let next = &hole.edges[(k + 1) % 9];
        assert_eq!(end(h, true), end(next, false), "edge {k} ends where the next starts");
        assert!(h.face < 9);
    }
    // A corner where an edge is not rounded builds no setback, and the refusal names it.
    let refused = timed("setback_open_refused", move || {
        let b = Shape::Box([0.0; 3], [60.0, 40.0, 20.0]).core();
        blend_holes(&b, Blend::Round, &edges[..2], &[5.0; 2], 0.1, &[[60.0, 40.0, 20.0]], &[8.0], Corners::Open).err()
    });
    assert_eq!(refused, Some(Error::CornerRefused { corner: 0 }));
}

/// A curvature-continuous round at the equal-area thumbweight takes off what the ball's circle
/// does, r² (cot(α/2) - (π - α)/2) per unit length on a wedge α (solidcore#2261): on a 40 x 30 x 20
/// box with its top back edge chamfered 5, r 2 along the chamfer's top edge (α 135°) takes
/// 0.0860579227 per mm, along the bottom front edge (α 90°) 0.8584073464. Both in one call are
/// built, each with its own in either order and G2 to its faces (#13930); this corner is refused.
#[test]
fn a_curvature_round_takes_each_wedges_equal_area_in_one_call() {
    let r = 2.0;
    let cut = |alpha: f64| r * r * (1.0 / (alpha / 2.0).det_tan() - (PI - alpha) / 2.0);
    let chamfered =
        blend(&Shape::Box([0.0; 3], [40.0, 30.0, 20.0]).core(), Blend::Chamfer, &[[20.0, 30.0, 20.0]], &[5.0], TOL, &[], &[], Corners::Filled)
            .unwrap();
    let v0 = volume(&chamfered, 1e-8).unwrap();
    assert!(rel(v0, 23500.0) < 1e-9, "{v0}");
    let (a, b) = ([20.0, 25.0, 20.0], [20.0, 0.0, 0.0]);
    let want = 40.0 * cut(0.75 * PI) + 40.0 * cut(0.5 * PI);
    let corner = [a, [40.0, 27.5, 17.5]];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(6);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let chamfered = &chamfered;
                let cut = &cut;
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let task = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            match task {
                                0 | 1 => {
                                    let (at, alpha) = if task == 0 { (a, 0.75 * PI) } else { (b, 0.5 * PI) };
                                    let round = blend(chamfered, Blend::Curvature, &[at], &[r], TOL, &[], &[], Corners::Filled).unwrap();
                                    let (rec, _) = native(&to_arrays(&round).unwrap()).unwrap();
                                    solidcore_ops::record_check::validate(&rec).unwrap();
                                    let removed = v0 - volume(&round, 1e-8).unwrap();
                                    assert!(rel(removed, 40.0 * cut(alpha)) < 1e-6, "{removed} vs {}", 40.0 * cut(alpha));
                                }
                                2 | 3 => {
                                    let both = if task == 2 { [a, b] } else { [b, a] };
                                    let round = blend(chamfered, Blend::Curvature, &both, &[r], TOL, &[], &[], Corners::Filled).unwrap();
                                    let (rec, _) = native(&to_arrays(&round).unwrap()).unwrap();
                                    solidcore_ops::record_check::validate(&rec).unwrap();
                                    let removed = v0 - volume(&round, 1e-8).unwrap();
                                    assert!(rel(removed, want) < 1e-6, "{both:?}: {removed} vs {want}");
                                    let (_, order) = round.to_record().unwrap();
                                    let tol = solidcore_ops::continuity::ContinuityTolerances {
                                        gap_mm: 1e-3,
                                        angle_rad: PI / 180.0,
                                        curvature_per_mm: 1e-2,
                                        curvature_change_per_mm2: 1e-3,
                                        curvature_change_rate_per_mm3: 1e-4,
                                    };
                                    let report = round.continuity_report(&order, &[], 9, tol).unwrap();
                                    let rails: Vec<_> =
                                        report.seams.iter().filter(|s| s.order_at_stations >= Some(1)).map(|s| s.order_at_stations).collect();
                                    assert_eq!(rails.len(), 4, "{both:?}: {rails:?}");
                                    assert!(rails.iter().all(|o| *o >= Some(2)), "{both:?}: every rail G2: {rails:?}");
                                }
                                4 => {
                                    assert!(blend(chamfered, Blend::Curvature, &corner, &[r], TOL, &[], &[], Corners::Filled).is_err());
                                }
                                5 => {
                                    // Edges of one wedge go together.
                                    let two =
                                        blend(chamfered, Blend::Curvature, &[b, [20.0, 0.0, 20.0]], &[r], TOL, &[], &[], Corners::Filled).unwrap();
                                    assert!(rel(v0 - volume(&two, 1e-8).unwrap(), 80.0 * cut(0.5 * PI)) < 1e-6);
                                }
                                _ => break,
                            }
                        }
                    })
                    .expect("spawn curvature round worker")
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    // A pick that misses is still named first.
    assert_eq!(blend(&chamfered, Blend::Curvature, &[[90.0; 3]], &[r], TOL, &[], &[], Corners::Filled).err(), Some(Error::NoMatch { point: 0 }));
}

/// A variable round is the union of its balls (solidcore#2262).
/// Along the 30 mm top front edge: a law of one radius 2 takes the constant round's
/// (1 - π/4) 4 · 30 = 25.752220; 1 to 3, the balls' union's 27.857434 (the great circles would take
/// 27.898239), either way along the edge. Both come out 5.3e-5 of that over, as on the C++
/// kernel: the solver's surface fit. A law whose radius climbs faster than a rolling ball can
/// follow (1 to 4 within a mm) folds its balls over one another: refused, not built.
#[test]
fn a_variable_round_is_the_union_of_its_balls() {
    let b = BLOCK.core();
    let removed = |radii: &[f64], start: [f64; 3]| {
        let r = fillet_variable(&b, TOP_FRONT, TOL, start, 1, &[0.0, 0.0, 1.0, 1.0], radii).unwrap();
        let (rec, _) = native(&to_arrays(&r).unwrap()).unwrap();
        solidcore_ops::record_check::validate(&rec).unwrap();
        ABC - volume(&r, 1e-8).unwrap()
    };
    let constant = removed(&[2.0, 2.0], [0.0, 0.0, 10.0]);
    assert!(rel(constant, (1.0 - PI / 4.0) * 4.0 * 30.0) < 1e-4, "{constant}");
    let linear = removed(&[1.0, 3.0], [0.0, 0.0, 10.0]);
    assert!(rel(linear, 27.857434) < 1e-4, "{linear}");
    assert!(rel(removed(&[1.0, 3.0], [30.0, 0.0, 10.0]), linear) < 1e-8);
    let steep = [0.0, 0.0, 0.0, 0.0, 0.02, 0.04, 1.0, 1.0, 1.0, 1.0];
    let folds = fillet_variable(&b, TOP_FRONT, TOL, [0.0, 0.0, 10.0], 3, &steep, &[1.0, 1.0, 4.0, 4.0, 4.0, 4.0]).err();
    assert!(matches!(folds, Some(Error::Refused(solidcore_ops::Error::NoRoomBecause { why: crate::RoomReason::BallsFold, .. }))), "{folds:?}");
    // A pick that misses is still named first.
    assert_eq!(fillet_variable(&b, [90.0; 3], TOL, [0.0; 3], 1, &[0.0, 0.0, 1.0, 1.0], &[1.0, 3.0]).err(), Some(Error::NoMatch { point: 0 }));
}

/// The capi's argument checks, before any kernel call.
#[test]
fn hostile_arguments_are_refused() {
    let b = BLOCK.core();
    let none = Corners::Filled;
    assert_eq!(blend(&b, Blend::Round, &[], &[1.0], TOL, &[], &[], none).err(), Some(Error::Argument));
    assert_eq!(blend(&b, Blend::Round, &[[f64::NAN; 3]], &[1.0], TOL, &[], &[], none).err(), Some(Error::Argument));
    assert_eq!(blend(&b, Blend::Round, &[TOP_FRONT], &[-1.0], TOL, &[], &[], none).err(), Some(Error::Argument));
    assert_eq!(blend(&b, Blend::Round, &[TOP_FRONT], &[1.0], 0.0, &[], &[], none).err(), Some(Error::Argument));
    assert_eq!(blend(&b, Blend::Round, &[TOP_FRONT], &[f64::INFINITY], TOL, &[], &[], none).err(), Some(Error::Argument));
    // A chamfer's corners are bevelled, which builds no setback.
    assert_eq!(blend(&b, Blend::Chamfer, &[TOP_FRONT], &[1.0], TOL, &[[0.0, 0.0, 10.0]], &[1.0], none).err(), Some(Error::Unsupported));
    assert_eq!(fillet_variable(&b, TOP_FRONT, TOL, [0.0; 3], 1, &[0.0, 1.0], &[1.0, 2.0]).err(), Some(Error::Argument));
    // A radius that pinches to nothing inside the edge.
    assert_eq!(fillet_variable(&b, TOP_FRONT, TOL, [0.0; 3], 1, &[0.0, 0.0, 0.5, 1.0, 1.0], &[1.0, 0.0, 1.0]).err(), Some(Error::Unsupported));
    assert_eq!(chamfer_sides(&b, &[TOP_FRONT], TOL, 1.0, ChamferSecond::Angle(4.0), [0.0, 0.0, 1.0]).err(), Some(Error::Argument));
    assert_eq!(chamfer_sides(&b, &[TOP_FRONT], TOL, 1.0, ChamferSecond::Distance(1.0), [0.0; 3]).err(), Some(Error::Argument));
}

/// A setback longer than an edge at its corner leaves no room, before any blend is made.
#[test]
fn a_setback_past_an_edge_has_no_room() {
    let r = timed("setback_long", || {
        let b = BLOCK.core();
        let corner = [[15.0, 20.0, 10.0], [30.0, 10.0, 10.0], [30.0, 20.0, 5.0]];
        blend(&b, Blend::Round, &corner, &[2.0; 3], TOL, &[[30.0, 20.0, 10.0]], &[10.0], Corners::Filled).err()
    });
    assert_eq!(r, Some(Error::NoRoom));
}

/// The body blended is never changed.
#[test]
fn the_body_stays_as_it_was() {
    let r = timed("operand", || {
        let b = BLOCK.core();
        let _ = blend(&b, Blend::Round, &[TOP_FRONT], &[2.0], TOL, &[], &[], Corners::Filled);
        (counts(&b).unwrap(), volume(&b, 1e-8).unwrap())
    });
    assert_eq!(r.0, [6, 12, 8]);
    assert!(rel(r.1, ABC) < 1e-12, "{}", r.1);
}

/// The chamfer's first distance goes on the face leaning most along `first`: 2 along the top and
/// 3 down the front for +z, the other way round for -y. The volumes are the same; the centroid
/// tells them apart. The removed prism's section is the triangle with legs t (back along the
/// top, in y) and f (down the front, in z) at the edge (y = 0, z = 10), centroid
/// (t/3, 10 - f/3), area t f / 2: the block keeps ȳ = (6000·10 - 15 t f · t/3) / (6000 - 15 t f)
/// and z̄ = (6000·5 - 15 t f (10 - f/3)) / (6000 - 15 t f).
#[test]
fn the_first_distance_goes_on_the_face_along_first() {
    for (first, top, front) in [([0.0, 0.0, 1.0], 2.0, 3.0), ([0.0, -1.0, 0.0], 3.0, 2.0)] {
        let r = timed("sides_first", move || {
            let b = BLOCK.core();
            chamfer_sides(&b, &[TOP_FRONT], TOL, 2.0, ChamferSecond::Distance(3.0), first).and_then(|c| super::mass_properties(&c, 1e-8))
        });
        let m = r.unwrap_or_else(|e| panic!("{first:?}: {e}"));
        let cut = 15.0 * top * front;
        let y = (6000.0 * 10.0 - cut * top / 3.0) / (6000.0 - cut);
        let z = (6000.0 * 5.0 - cut * (10.0 - front / 3.0)) / (6000.0 - cut);
        assert!(rel(m.volume, 6000.0 - cut) < 1e-9, "{first:?}: volume {}", m.volume);
        assert!((m.centroid[1] - y).abs() < 1e-7 && (m.centroid[2] - z).abs() < 1e-7, "{first:?}: centroid {:?} vs ({y}, {z})", m.centroid);
    }
}

/// The capi's `knife_edge_chamfers` (fork e96898d): a 10 high extrusion of the profile whose arc
/// of radius R = 21 runs out tangent into its top line at the tip x = 62 1/6 (a knife edge, a
/// cusp), chamfered d at the tip. Each distance is the straight line from the tip to its foot on
/// its face, as on any other edge: d back along the top line, and the chord d round the arc,
/// `phi = 2 asin(d / 2R)` round its axis, `d^2 / 2R` below the top. The chamfer is the line
/// between the feet; it takes the triangle tip, top foot, arc foot (`d^3 / 4R`) less the arc's
/// circular segment R²/2 (phi - sin phi): at d = 2 it is 0.0953 wide and takes 0.0634704 (each
/// to 1e-12). (The capi took the contacts of the ball of radius d, 13 back along the top at 2,
/// 250 times as much.) Mirrored in x too.
#[test]
fn knife_edge_chamfers() {
    use super::sweep::extrude;
    use super::transform::transform;
    use crate::sweeps::{Curve, DraftCorner};

    const R: f64 = 21.0;
    const TIP: f64 = 62.0 + 1.0 / 6.0;
    const H: f64 = 10.0;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let profile = [
        line([0.0, 0.0], [0.0, -R]),
        line([0.0, -R], [TIP - R, -R]),
        Curve::Arc { center: [TIP, -R, 0.0], axis: [0.0, 0.0, -1.0], reference: [1.0, 0.0, 0.0], radius: R, start: PI, end: 1.5 * PI },
        line([TIP, 0.0], [0.0, 0.0]),
    ];
    let part = extrude(&profile, [0.0, 0.0, 1.0], H, 0.0, DraftCorner::Curvature, true).unwrap();
    let before = (TIP - R) * R * H + R * R * (1.0 - PI / 4.0) * H;
    assert!((volume(&part, 1e-8).unwrap() - before).abs() < 1e-9 * before);
    for d in [1.0, 2.0, 5.0] {
        let phi = 2.0 * (d / (2.0 * R)).det_asin();
        let (fx, fy) = (TIP - d * (1.0 - (d / (2.0 * R)).det_powi(2)).sqrt(), -d * d / (2.0 * R));
        let removed = (d * d * d / (4.0 * R) - 0.5 * R * R * (phi - phi.det_sin())) * H;
        if d == 2.0 {
            assert!((removed - 0.634_704_412_793_465_8).abs() < 1e-12 * 0.64);
            assert!(((fx - (TIP - d)).det_hypot(fy) - 0.095_265_116_979_569_55).abs() < 1e-12 * 0.1);
        }
        for mirrored in [false, true] {
            let sx = if mirrored { -1.0 } else { 1.0 };
            let m = [[sx, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
            let body = transform(&part, &m).unwrap();
            let tip = [sx * TIP, 0.0, H / 2.0];
            let cut = blend(&body, Blend::Chamfer, &[tip], &[d], TOL, &[], &[], Corners::Filled).unwrap();
            let v = volume(&cut, 1e-8).unwrap();
            let want = before - removed;
            assert!((v - want).abs() < 1e-9 * want, "d {d} mirrored {mirrored}: {v} vs {want}");
            native(&to_arrays(&cut).unwrap()).unwrap();
        }
    }
}

/// The part from SolidCraft #871: a plate with a narrower block on top and a window through both.
fn part_871() -> Body {
    let (a, b) = (12.74437365538526, 22.69275963366936);
    let at = |lo: [f64; 3], hi: [f64; 3]| make_box(lo, [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]).unwrap();
    let joined = boolean(&at([9.5, 8.0, 0.0], [23.5, 29.5, 10.0]), &at([9.5, a, 10.0], [23.5, b, 20.0]), BooleanOp::Union).unwrap().unwrap();
    boolean(&joined, &at([9.5, 14.0, 7.0], [23.5, 19.2, 14.1]), BooleanOp::Subtract).unwrap().unwrap()
}

/// The 12 edges round each of the part's two end faces.
fn edges_871() -> Vec<[f64; 3]> {
    let yz = [
        (12.74437365538526, 15.0),
        (10.37218682769263, 10.0),
        (8.0, 5.0),
        (18.75, 0.0),
        (29.5, 5.0),
        (26.09637981683468, 10.0),
        (22.69275963366936, 15.0),
        (17.71856664452731, 20.0),
        (16.6, 7.0),
        (14.0, 10.55),
        (16.6, 14.100000000000001),
        (19.200000000000003, 10.55),
    ];
    [23.5, 9.5].iter().flat_map(|x| yz.iter().map(move |(y, z)| [*x, *y, *z])).collect()
}

/// #871's rounds at r 0.5 fit (the wall between the window and the block's side is 1.26 thick):
/// 38 faces, and the closed form `issue_871_tests::rounds_that_fit_are_closed` derives. At r 1 they
/// overlap, which is refused.
#[test]
fn rounds_on_the_871_part() {
    let p = part_871();
    let e = edges_871();
    let sizes = |r: f64| vec![r; e.len()];
    let part_volume = 14.0 * (21.5 * 10.0 + (22.69275963366936 - 12.74437365538526) * 10.0 - 5.2 * 7.1);
    let exact = part_volume - 2.0 * (2.0 * (21.5 + 20.0) + 2.0 * (5.2 + 7.1)) * spandrel(0.5);
    let fit = blend(&p, Blend::Round, &e, &sizes(0.5), TOL, &[], &[], Corners::Filled).unwrap();
    let (v, n) = (volume(&fit, 1e-8).unwrap(), counts(&fit).unwrap());
    let refused = blend(&p, Blend::Round, &e, &sizes(1.0), TOL, &[], &[], Corners::Filled).map(|_| ()).unwrap_err();
    assert_eq!(without_size(refused), Error::NoRoom);
    assert_eq!(n[0], 38);
    assert!((v - exact).abs() < 1e-3, "{v} vs {exact}");
}

/// The fork's `tabbed_plate_rounds_mitred_on_the_arcs_continuation`: a plate 2 thick, its outline an
/// R25 arc to the sides x = +-4 of a tab whose top is 4 wide with R2 corners, every top edge of the
/// outline rounded r 0.5. The arc's round and the tab side's are mitred on the arc wall's
/// continuation. Removed: the outline's area less the area of the outline moved in by
/// d = r (1 - cos phi), at the height r sin phi into the round (midpoint rule, 8192 steps; the area
/// by Green's theorem).
#[test]
fn tabbed_plate_rounds_mitred_on_the_arcs_continuation() {
    use super::sweep::extrude;
    use crate::sweeps::{Curve, DraftCorner};
    const Z: [f64; 3] = [0.0, 0.0, 1.0];
    let theta = (4.0_f64 / 25.0).det_acos();
    let y = 609.0_f64.sqrt();
    let cy = 280.0 / 9.0;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let arc = |c: [f64; 2], radius, start, end| Curve::Arc { center: [c[0], c[1], 0.0], axis: Z, reference: [1.0, 0.0, 0.0], radius, start, end };
    let outline = [
        arc([0.0, 0.0], 25.0, PI - theta, 2.0 * PI + theta),
        line([4.0, y], [4.0, cy]),
        arc([2.0, cy], 2.0, 0.0, PI / 2.0),
        line([2.0, cy + 2.0], [-2.0, cy + 2.0]),
        arc([-2.0, cy], 2.0, PI / 2.0, PI),
        line([-4.0, cy], [-4.0, y]),
    ];
    let area = |da: f64, dt: f64| {
        let (big, rho) = (25.0 - da, 2.0 - dt);
        let tab = rho * rho * PI + 2.0 * rho * (2.0 + cy) + 4.0 * (cy + rho);
        let yc = (big * big - (4.0 - dt) * (4.0 - dt)).sqrt();
        let at = yc.det_atan2(4.0 - dt);
        0.5 * (big * big * (PI + 2.0 * at) + tab) + (4.0 - dt) * (cy - yc)
    };
    let (r, dphi) = (0.5, (PI / 2.0) / 8192.0);
    let want: f64 = (0..8192)
        .map(|i| {
            let phi = (f64::from(i) + 0.5) * dphi;
            let d = r * (1.0 - phi.det_cos());
            (area(0.0, 0.0) - area(d, d)) * r * phi.det_cos() * dphi
        })
        .sum();
    let top = [
        [0.0, -25.0, 2.0],
        [4.0, 27.8945, 2.0],
        [3.41421356, 32.5253247, 2.0],
        [0.0, cy + 2.0, 2.0],
        [-3.41421356, 32.5253247, 2.0],
        [-4.0, 27.8945, 2.0],
    ];
    let plate = extrude(&outline, Z, 2.0, 0.0, DraftCorner::default(), true).unwrap();
    assert!(rel(volume(&plate, 1e-8).unwrap(), 2.0 * area(0.0, 0.0)) < 1e-10);
    let round = blend(&plate, Blend::Round, &top, &[r; 6], TOL, &[], &[], Corners::Filled).unwrap();
    let removed = volume(&plate, 1e-8).unwrap() - volume(&round, 1e-8).unwrap();
    assert!(rel(removed, want) < 1e-6, "removed {removed}, expected {want}");
    let (rec, _) = native(&to_arrays(&round).unwrap()).unwrap();
    solidcore_ops::record_check::validate(&rec).unwrap();
    assert!(super::is_manifold_solid(&round).unwrap());
    assert!(super::check(&round, crate::check::CheckLevel::All).unwrap().is_valid());
}

/// Face and edge tags (`Brep::tagged`) through blends: a 20 x 30 x 10 box tagged as operand 0,
/// with one blend on its top front edge (y = 0, z = 10), leaves the bottom and back as they were,
/// trims the top, front and both sides, and makes the blend face.
mod history {
    use solidcore_record::brep::history::Change;

    use crate::history::Raw;
    use crate::{Blend, Brep};

    fn one_edge(kind: Blend, size: f64) -> Raw {
        let a = Brep::make_box([0.0; 3], [20.0, 30.0, 10.0]).unwrap().tagged(0).unwrap();
        let edge = [[10.0, 0.0, 10.0]];
        let core = super::blend(a.core(), kind, &edge, &[size], super::TOL, &[], &[], super::Corners::Filled).unwrap();
        Brep::made_core(core).history().unwrap()
    }

    fn check(kind: Blend, size: f64) {
        let h = one_edge(kind, size);
        let mut changes: Vec<Change> = h.faces.iter().map(|f| f.change).collect();
        changes.sort_by_key(|c| *c as u8);
        let want = [Change::Kept, Change::Kept, Change::Modified, Change::Modified, Change::Modified, Change::Modified, Change::Generated];
        assert_eq!(changes, want, "{kind:?}: {h:?}");
    }

    /// A 2 mm round on the top front edge of a box: the top and front are trimmed, the round is
    /// new.
    #[test]
    fn tags_cross_a_fillet() {
        check(Blend::Round, 2.0);
    }

    /// A 2 mm chamfer on the same edge: the same faces kept, trimmed and made as the round.
    #[test]
    fn tags_cross_a_chamfer() {
        check(Blend::Chamfer, 2.0);
    }
}

/// A ledge between two parabolas that thins to nothing at (−10, −10); its straight rim chamfered 1 mm
/// runs off the ledge before the corner, where solidcore's Nx1 corner has no topology to make.
#[test]
fn a_chamfer_ending_where_its_face_comes_to_a_point_is_refused_with_a_reason() {
    use super::sweep::extrude;
    use crate::sweeps::{Curve, DraftCorner};
    let para = |a: [f64; 2], c: [f64; 2], b: [f64; 2], t: f64| -> [f64; 2] {
        let w = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
        [a[0] * w[0] + c[0] * w[1] + b[0] * w[2], a[1] * w[0] + c[1] * w[1] + b[1] * w[2]]
    };
    let (a3, c3, b3) = ([-12.5, -12.5], [12.5, -12.5], [12.5, 12.5]);
    // Where the outer parabola crosses y = -10 (t0) and, by symmetry, x = 10 (1 - t0).
    let (mut lo, mut hi) = (0.0, 0.5);
    for _ in 0..80 {
        let m = 0.5 * (lo + hi);
        if para(a3, c3, b3, m)[1] < -10.0 { lo = m } else { hi = m }
    }
    let (t0, t1) = (0.5 * (lo + hi), 1.0 - 0.5 * (lo + hi));
    // The piece t0..t1 of the parabola as a quadratic Bezier: its end tangents meet at the control point.
    let d = |t: f64| [2.0 * ((1.0 - t) * (c3[0] - a3[0]) + t * (b3[0] - c3[0])), 2.0 * ((1.0 - t) * (c3[1] - a3[1]) + t * (b3[1] - c3[1]))];
    let (p0, p1, d0, d1) = (para(a3, c3, b3, t0), para(a3, c3, b3, t1), d(t0), d(t1));
    let s = ((p1[0] - p0[0]) * d1[1] - (p1[1] - p0[1]) * d1[0]) / (d0[0] * d1[1] - d0[1] * d1[0]);
    let ctrl = [p0[0] + d0[0] * s, p0[1] + d0[1] * s];
    let z = 0.0;
    let nurbs = |pts: [[f64; 2]; 3], z: f64| Curve::Nurbs {
        degree: 2,
        points: vec![[pts[0][0], pts[0][1], z, 1.0], [pts[1][0], pts[1][1], z, 1.0], [pts[2][0], pts[2][1], z, 1.0]],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    };
    let line = |a: [f64; 2], b: [f64; 2], z: f64| Curve::Line { start: [a[0], a[1], z], end: [b[0], b[1], z] };
    let lower = vec![
        line([-10.0, -10.0], p0, z),
        nurbs([p0, ctrl, p1], z),
        line(p1, [10.0, 10.0], z),
        line([10.0, 10.0], [-10.0, 10.0], z),
        line([-10.0, 10.0], [-10.0, -10.0], z),
    ];
    let upper = vec![
        nurbs([[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0]], 10.0),
        line([10.0, 10.0], [-10.0, 10.0], 10.0),
        line([-10.0, 10.0], [-10.0, -10.0], 10.0),
    ];
    let base = extrude(&lower, [0.0, 0.0, 1.0], 10.0, 0.0, DraftCorner::default(), true).unwrap();
    let top = extrude(&upper, [0.0, 0.0, 1.0], 10.0, 0.0, DraftCorner::default(), true).unwrap();
    let body = boolean(&base, &top, BooleanOp::Union).unwrap().unwrap();
    // The ledge's straight rim: the side y = -10 from the corner to the outer parabola, at z = 10.
    let side = [0.5 * (-10.0 + p0[0]), -10.0, 10.0];
    let e = blend(&body, Blend::Chamfer, &[side], &[1.0], TOL, &[], &[], Corners::Filled).map(|_| ()).unwrap_err();
    // No room, the rail leaving its face (main: Status(1001)); a chamfer's words name no rolling
    // ball, nor the kernel's note of it, which speaks of a round's.
    assert!(matches!(e, Error::Refused(solidcore_ops::Error::NoRoomBecause { why: crate::RoomReason::RailLeavesFace, said: None, .. })), "{e:?}");
    assert!(!e.to_string().contains("ball"), "{e}");
    // The wide part of the ledge takes the chamfer: one face more, 0.5 mm² along ~14 mm of parabola.
    let mid = para(a3, c3, b3, 0.5);
    let chamfered = blend(&body, Blend::Chamfer, &[[mid[0], mid[1], 10.0]], &[1.0], TOL, &[], &[], Corners::Filled).unwrap();
    assert_eq!(counts(&chamfered).unwrap()[0], counts(&body).unwrap()[0] + 1);
    let removed = volume(&body, 1e-7).unwrap() - volume(&chamfered, 1e-7).unwrap();
    assert!(removed > 5.0 && removed < 9.0, "removed {removed}");
}

/// #3982: an open geometric bound must survive even when the blend's
/// corners cannot be built below that bound. Do not advertise that bound as a
/// successfully built radius, or discard it on the way to the caller.
#[test]
fn a_fillet_keeps_its_geometric_limit_when_the_corner_does_not_build() {
    let refused = super::blend::refused(
        "fillet",
        solidcore_ops::Error::TooLarge {
            size: 0.0,
            kind: crate::FitKind::Radius,
            at: Some([16.034, 0.271, 3.0]),
            face: Some([15.887935, 0.625, 1.5]),
            why: Some(crate::RoomReason::BallDoesNotFit),
            builds: false,
            below: Some(0.5),
        },
        None,
    );
    let text = refused.to_string();
    assert!(text.contains("edge at (16.034, 0.271, 3.000)"), "{text}");
    assert!(text.contains("face containing (15.888, 0.625, 1.500)"), "{text}");
    assert!(text.contains("geometry limits the radius to 0.5"), "{text}");
    assert!(text.contains("a smaller size may still fail at corners"), "{text}");
    assert!(!text.contains("it builds at"), "{text}");
    // A curvature bound alone proves no successful trial radius.
    assert!(!text.contains("largest radius that fits"), "{text}");
}

/// #34272: a blend whose face building finds no radial sector of an edge for a new face's edge
/// use reaches the caller with ops' words for it, not as SMLib's bare "SMLib failed (status
/// 1001)", and its status is still 1001 for the readers of the number (`generic_status`).
#[test]
fn a_blend_whose_new_edge_use_finds_no_radial_sector_keeps_ops_words() {
    let refused = super::blend::refused("fillet", solidcore_ops::Error::NoSectorForNewEdgeuse, None);
    assert_eq!(refused, Error::Refused(solidcore_ops::Error::NoSectorForNewEdgeuse));
    let text = refused.to_string();
    assert!(text.starts_with("solidcore failed (status 1001): ") && text.contains("no radial sector"), "{text}");
    let Error::Refused(ops) = &refused else { panic!("{refused:?}") };
    assert_eq!(ops.generic_status(), Some(1001));
}

/// [`timed`] with the chamfers on its worker thread made by the ball
/// (`solidcore_ops::chamfers_as_before`), as designs saved before a knife edge's distances
/// were measured along its faces were built.
fn timed_by_ball<T: Send + 'static>(name: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
    timed(name, move || {
        let _by_ball = solidcore_ops::chamfers_as_before(true);
        f()
    })
}

/// By the ball, as main built it before the distances were measured along the faces (main's test,
/// unchanged but for the setting):
/// A knife edge (the cusp of `knife_edge_chamfers`' profile: an arc of radius 21 running out
/// tangent into the top line) chamfered 200: refused naming the distance at which the chord
/// takes the whole part, TIP² / R = 184.033 (its far bottom corner, the chord pivoting about
/// the point opposite the tip), less the fit margin (a thousand edge tolerances). A knife
/// edge's chamfer has no wedge, so its solver keeps no chamfer definition; its offsets are its
/// distance (the chord between the contacts of the ball of that radius), so the radius that
/// fits is the distance that fits (`FilletSession::chamfer_fit`). The named distance builds
/// the closed form's chamfer: the sliver at the far bottom corner that the chord through
/// (0, -2R) and the flat contact (-2 sqrt(R d), 0), from the tip, cuts off (#15250).
#[test]
fn a_knife_edge_chamfer_too_large_names_its_distance_by_the_ball() {
    use super::sweep::extrude;
    use crate::sweeps::{Curve, DraftCorner};
    const R: f64 = 21.0;
    const TIP: f64 = 62.0 + 1.0 / 6.0;
    const H: f64 = 10.0;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let profile = [
        line([0.0, 0.0], [0.0, -R]),
        line([0.0, -R], [TIP - R, -R]),
        Curve::Arc { center: [TIP, -R, 0.0], axis: [0.0, 0.0, -1.0], reference: [1.0, 0.0, 0.0], radius: R, start: PI, end: 1.5 * PI },
        line([TIP, 0.0], [0.0, 0.0]),
    ];
    let part = extrude(&profile, [0.0, 0.0, 1.0], H, 0.0, DraftCorner::Curvature, true).unwrap();
    let again = extrude(&profile, [0.0, 0.0, 1.0], H, 0.0, DraftCorner::Curvature, true).unwrap();
    let tip = [TIP, 0.0, H / 2.0];
    let e =
        timed_by_ball("knife_fit", move || blend(&again, Blend::Chamfer, &[tip], &[200.0], TOL, &[], &[], Corners::Filled).map(|_| ()).unwrap_err());
    let Error::TooLarge { size: d, kind: crate::FitKind::Distance, at: Some(at), .. } = e else { panic!("{e:?}") };
    let closed = TIP * TIP / R - 0.01;
    assert!((d - closed).abs() < 1e-9, "{d}");
    assert!((0..3).all(|i| (at[i] - tip[i]).abs() < 1e-9), "{at:?}");
    let cut = timed_by_ball("knife_fit_builds", move || blend(&part, Blend::Chamfer, &[tip], &[d], TOL, &[], &[], Corners::Filled).unwrap());
    let s = (R * d).sqrt();
    let kept = 0.5 * (R * TIP / s - R) * (TIP - s) * H;
    let v = volume(&cut, 1e-8).unwrap();
    // the sliver's bound is the contact solve's, as in solidcore's
    // `the_distance_named_builds_the_sliver_the_chord_keeps`: its legs lie on exact faces, so
    // the error is in the chord; each station's Newton stops at `1e-9 * max(1, |m|)`
    // (`fillet_section/section.rs`, `solve_tol`), m the ball's centre (TIP - 2s, -d, z), so the
    // volume moves by at most `solve_tol * hypotenuse * H` (3.5e-9 absolute, 7e-4 of the sliver)
    let hypotenuse = ((TIP - s).det_powi(2) + (R * TIP / s - R).det_powi(2)).sqrt();
    let centre = ((TIP - 2.0 * s).det_powi(2) + d * d + H * H).sqrt();
    let solve_tol = 1.0e-9 * centre.max(1.0);
    assert!((v - kept).abs() <= solve_tol * hypotenuse * H, "{v} vs {kept}");
    // the sliver's volume goes as the square of what the named distance falls short of
    // TIP² / R, so its check is ill-conditioned; d = 100 keeps 611.83, well conditioned
    let third = extrude(&profile, [0.0, 0.0, 1.0], H, 0.0, DraftCorner::Curvature, true).unwrap();
    let cut = timed_by_ball("knife_100_builds", move || blend(&third, Blend::Chamfer, &[tip], &[100.0], TOL, &[], &[], Corners::Filled).unwrap());
    let s = (R * 100.0_f64).sqrt();
    let kept = 0.5 * (R * TIP / s - R) * (TIP - s) * H;
    let v = volume(&cut, 1e-8).unwrap();
    assert!((v - kept).abs() < 1e-9 * v, "{v} vs {kept}");
}

/// By the ball, as main built it before the distances were measured along the faces (main's test,
/// unchanged but for the setting):
/// The knife edge of `a_knife_edge_chamfer_too_large_names_its_distance` chamfered 200: the
/// reason is an overflow that keeps nothing, not corners that take the whole edge (the knife
/// edge's ends have no corners), and the distance named is where the chord takes all the
/// part, `TIP² / R` (its far bottom corner, at x = -TIP, y = -R from the tip, the chord
/// pivoting about the point opposite the tip, so `d = R (TIP / (2R - R))²`), less the fit
/// margin (#15250).
#[test]
fn a_knife_edge_chamfer_wider_than_the_part_keeps_nothing_by_the_ball() {
    use super::sweep::extrude;
    use crate::sweeps::{Curve, DraftCorner};
    const R: f64 = 21.0;
    const TIP: f64 = 62.0 + 1.0 / 6.0;
    const H: f64 = 10.0;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let profile = [
        line([0.0, 0.0], [0.0, -R]),
        line([0.0, -R], [TIP - R, -R]),
        Curve::Arc { center: [TIP, -R, 0.0], axis: [0.0, 0.0, -1.0], reference: [1.0, 0.0, 0.0], radius: R, start: PI, end: 1.5 * PI },
        line([TIP, 0.0], [0.0, 0.0]),
    ];
    let part = extrude(&profile, [0.0, 0.0, 1.0], H, 0.0, DraftCorner::Curvature, true).unwrap();
    let tip = [TIP, 0.0, H / 2.0];
    let e = timed_by_ball("knife_keeps_nothing", move || {
        blend(&part, Blend::Chamfer, &[tip], &[200.0], TOL, &[], &[], Corners::Filled).map(|_| ()).unwrap_err()
    });
    let Error::TooLarge { size: d, kind: crate::FitKind::Distance, at: Some(_), why, .. } = e else { panic!("{e:?}") };
    assert_eq!(why, Some(crate::RoomReason::OverflowKeepsNothing));
    assert_ne!(why, Some(crate::RoomReason::CornersTakeWholeEdge));
    let closed = TIP * TIP / R - 0.01;
    assert!((d - closed).abs() < 1e-9, "{d} vs {closed}");
}

/// By the ball, as main built it before the distances were measured along the faces (main's test,
/// unchanged but for the setting):
/// The capi's `knife_edge_chamfers` (fork e96898d): a 10 high extrusion of the profile whose arc
/// of radius R = 21 runs out tangent into its top line at the tip x = 62 1/6 (a knife edge, a
/// cusp), chamfered d at the tip. No ball lies d back along both faces there; the chamfer is the
/// chord between the contacts of the ball of radius d, sqrt(4 R d) back on the flat face and where
/// the line from the arc's axis to the ball's centre meets the wall. It takes the triangle flat
/// contact, tip, wall contact less the wall's circular segment R²/2 (b - sin b),
/// b = acos((R - d)/(R + d)): at d = 2 the chord is 3.822 wide and takes 159.23645 (each to
/// 1e-12). Mirrored in x too.
#[test]
fn knife_edge_chamfers_by_the_ball() {
    // as designs saved before a knife edge's distances were measured along its faces
    let _by_ball = solidcore_ops::chamfers_as_before(true);
    use super::sweep::extrude;
    use super::transform::transform;
    use crate::sweeps::{Curve, DraftCorner};

    const R: f64 = 21.0;
    const TIP: f64 = 62.0 + 1.0 / 6.0;
    const H: f64 = 10.0;
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let profile = [
        line([0.0, 0.0], [0.0, -R]),
        line([0.0, -R], [TIP - R, -R]),
        Curve::Arc { center: [TIP, -R, 0.0], axis: [0.0, 0.0, -1.0], reference: [1.0, 0.0, 0.0], radius: R, start: PI, end: 1.5 * PI },
        line([TIP, 0.0], [0.0, 0.0]),
    ];
    let part = extrude(&profile, [0.0, 0.0, 1.0], H, 0.0, DraftCorner::Curvature, true).unwrap();
    let before = (TIP - R) * R * H + R * R * (1.0 - PI / 4.0) * H;
    assert!((volume(&part, 1e-8).unwrap() - before).abs() < 1e-9 * before);
    for d in [1.0, 2.0, 5.0] {
        let flat = TIP - (4.0 * R * d).sqrt();
        let (wx, wy) = (TIP - (4.0 * R * d).sqrt() * R / (R + d), -R + (R - d) * R / (R + d));
        let triangle = 0.5 * ((TIP - flat) * wy).abs();
        let b = ((R - d) / (R + d)).det_acos();
        let removed = (triangle - 0.5 * R * R * (b - b.det_sin())) * H;
        if d == 2.0 {
            assert!((removed - 159.236_450_742_901_18).abs() < 1e-12 * 159.24);
            assert!(((wx - flat).det_hypot(wy) - 3.822_132_343_623_634_7).abs() < 1e-12 * 3.83);
        }
        for mirrored in [false, true] {
            let sx = if mirrored { -1.0 } else { 1.0 };
            let m = [[sx, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
            let body = transform(&part, &m).unwrap();
            let tip = [sx * TIP, 0.0, H / 2.0];
            let cut = blend(&body, Blend::Chamfer, &[tip], &[d], TOL, &[], &[], Corners::Filled).unwrap();
            let v = volume(&cut, 1e-8).unwrap();
            let want = before - removed;
            assert!((v - want).abs() < 1e-9 * want, "d {d} mirrored {mirrored}: {v} vs {want}");
            native(&to_arrays(&cut).unwrap()).unwrap();
        }
    }
}

/// PR #37330 / #36057: drafted trays rounded on the chamfer's upper edge chain through
/// `solidcraft-smlib` (using `judged_as_kept` / `to_native_ordered`), covering the #36057
/// tray plus all PR #37330 review regressions that built on main (0.69.0 / 0.70.0).
#[test]
fn issue_36057_drafted_trays_keep_main_builds_through_native_record() {
    use super::sweep::extrude;
    use crate::sweeps::{Curve, DraftCorner};
    use cad_geom::det::DetMath;

    let cases = [
        // #36057 original case:
        (50.0f64, 35.0f64, 10.0f64, 2.0f64, 5.0f64, 2.0f64, 0.2f64, 69_727.277_860),
        // PR #37330 review regressions (all three from set 1 + box from set 2):
        (30.0, 30.0, 8.0, 2.0, 4.0, 1.5, 0.2, 28_700.832_358),
        (50.0, 35.0, 10.0, 2.0, 8.0, 1.19, 0.4, 69_817.180_787),
        (30.0, 30.0, 8.0, 0.8, 5.0, 1.5, 0.4, 28_478.344_198),
        (20.0, 15.0, 15.0, 2.0, 4.0, 0.8, 0.36, 18_307.532_863),
    ];
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(cases.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let cases = &cases;
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        solidcore_ops::session::certifying(false, || {
                            let rt = |b: Body| -> Body {
                                let made = crate::Brep::made_core(b);
                                let (rec, order) = made.to_native_ordered().unwrap();
                                let uncertified = made.unchecked_faces(&order).unwrap();
                                crate::Brep::from_record_unchecked(&rec, true, &uncertified).unwrap().body
                            };
                            loop {
                                let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some(&(hx, hy, h, draft_deg, upright_r, chamfer_d, round_r, expected_vol)) = cases.get(idx) else { break };
                                let profile = [
                                    Curve::Line { start: [-hx, -hy, 0.0], end: [hx, -hy, 0.0] },
                                    Curve::Line { start: [hx, -hy, 0.0], end: [hx, hy, 0.0] },
                                    Curve::Line { start: [hx, hy, 0.0], end: [-hx, hy, 0.0] },
                                    Curve::Line { start: [-hx, hy, 0.0], end: [-hx, -hy, 0.0] },
                                ];
                                let draft = draft_deg.to_radians();
                                let tray = rt(extrude(&profile, [0.0, 0.0, 1.0], h, -draft, DraftCorner::Curvature, true).unwrap());
                                let dz_mid = (h * 0.5) * draft.det_tan();
                                let uprights = [
                                    [hx + dz_mid, hy + dz_mid, h * 0.5],
                                    [hx + dz_mid, -(hy + dz_mid), h * 0.5],
                                    [-(hx + dz_mid), hy + dz_mid, h * 0.5],
                                    [-(hx + dz_mid), -(hy + dz_mid), h * 0.5],
                                ];
                                let rounded = rt(blend(&tray, Blend::Round, &uprights, &[upright_r], TOL, &[], &[], Corners::Filled).unwrap());
                                let bottom_seed = solidcore_ops::pick::edges(&rounded, &[[0.0, -hy, 0.0]], TOL).unwrap().unwrap()[0];
                                let bottom_chain =
                                    solidcore_ops::tangent_chain(&rounded, None, &[bottom_seed], &[], 5.0_f64.to_radians()).unwrap().members;
                                let chamfered = rt(super::blend::blend_dropping_edges(
                                    &rounded,
                                    Blend::Chamfer,
                                    Turn::Mitre,
                                    &bottom_chain,
                                    &vec![chamfer_d; bottom_chain.len()],
                                )
                                .unwrap()
                                .0);
                                let top_y = -(hy + chamfer_d * draft.det_sin());
                                let top_z = chamfer_d * draft.det_cos();
                                let top_seed = solidcore_ops::pick::edges(&chamfered, &[[0.0, top_y, top_z]], TOL).unwrap().unwrap()[0];
                                let top_chain =
                                    solidcore_ops::tangent_chain(&chamfered, None, &[top_seed], &[], 5.0_f64.to_radians()).unwrap().members;
                                let done = super::blend::blend_dropping_edges(
                                    &chamfered,
                                    Blend::Round,
                                    Turn::Mitre,
                                    &top_chain,
                                    &vec![round_r; top_chain.len()],
                                )
                                .unwrap_or_else(|e| panic!("{hx}x{hy} h={h} d={draft_deg} R={upright_r} C={chamfer_d} r={round_r} failed: {e:?}"))
                                .0;
                                let v = volume(&done, 1e-8).unwrap();
                                assert!(
                                    (v - expected_vol).abs() < 1e-4,
                                    "{hx}x{hy} h={h} d={draft_deg} R={upright_r} C={chamfer_d} r={round_r}: {v:.6} vs {expected_vol:.6}"
                                );
                                native(&to_arrays(&done).unwrap()).unwrap();
                            }
                        });
                    })
                    .expect("spawn drafted tray worker")
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}
