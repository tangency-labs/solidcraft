//! Curved parts against gaps worked out by hand, signed distances at edges and corners, and
//! placements near contact against the solids' intersection.
use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};

use cad_geom::det::DetMath;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
use solidcraft_kernel::{
    Body, BoolOp, PointClass, boolean, box_solid, cylinder, fillet, loft, measure_mass, revolve_whole, sphere, torus, transform_matrix,
};
use solidcraft_math::prelude::*;

use super::*;

type Mat = [[f64; 4]; 4];

/// The touch band (mm).
const TOUCH: f64 = 2e-5;
const IDENTITY: Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
const GAPS: [f64; 6] = [5.0, 1.0, 0.01, 0.0, -0.01, -1.0];

/// Column-major: the images of x, y, z, then the shift.
fn frame(x: Vec3, y: Vec3, z: Vec3, at: Vec3) -> Mat {
    [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [at.x, at.y, at.z, 1.0]]
}

fn shift(by: Vec3) -> Mat {
    frame(Vec3::X, Vec3::Y, Vec3::Z, by)
}

fn rot_x(a: f64) -> Mat {
    let (s, c) = a.det_sin_cos();
    frame(Vec3::X, Vec3::new(0.0, c, s), Vec3::new(0.0, -s, c), Vec3::ZERO)
}

fn rot_y(a: f64) -> Mat {
    let (s, c) = a.det_sin_cos();
    frame(Vec3::new(c, 0.0, -s), Vec3::Y, Vec3::new(s, 0.0, c), Vec3::ZERO)
}

fn turn(m: &Mat, v: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * v.x + m[1][0] * v.y + m[2][0] * v.z,
        m[0][1] * v.x + m[1][1] * v.y + m[2][1] * v.z,
        m[0][2] * v.x + m[1][2] * v.y + m[2][2] * v.z,
    )
}

fn apply(m: &Mat, p: Vec3) -> Vec3 {
    turn(m, p) + Vec3::new(m[3][0], m[3][1], m[3][2])
}

fn mul(a: &Mat, b: &Mat) -> Mat {
    let col = |i: usize| Vec3::new(b[i][0], b[i][1], b[i][2]);
    frame(turn(a, col(0)), turn(a, col(1)), turn(a, col(2)), apply(a, col(3)))
}

fn moved(m: &Mat, by: Vec3) -> Mat {
    let mut out = *m;
    out[3] = [m[3][0] + by.x, m[3][1] + by.y, m[3][2] + by.z, 1.0];
    out
}

/// The inverse of a rigid placement.
fn inverse(m: &Mat) -> Mat {
    let (x, y, z) = (Vec3::new(m[0][0], m[0][1], m[0][2]), Vec3::new(m[1][0], m[1][1], m[1][2]), Vec3::new(m[2][0], m[2][1], m[2][2]));
    let t = Vec3::new(m[3][0], m[3][1], m[3][2]);
    frame(Vec3::new(x.x, y.x, z.x), Vec3::new(x.y, y.y, z.y), Vec3::new(x.z, y.z, z.z), Vec3::new(-x.dot(t), -y.dot(t), -z.dot(t)))
}

fn cut(a: &Body, b: &Body) -> Body {
    boolean(a, b, BoolOp::Cut).unwrap().unwrap()
}

fn join(a: &Body, b: &Body) -> Body {
    boolean(a, b, BoolOp::Union).unwrap().unwrap()
}

/// Four vertical holes of radius 1.5 through `b` at its corners, `inset` in from the box's sides.
fn with_holes(b: Body, lo: Vec3, hi: Vec3, inset: f64) -> Body {
    let mut out = b;
    for (x, y) in [(lo.x + inset, lo.y + inset), (hi.x - inset, lo.y + inset), (lo.x + inset, hi.y - inset), (hi.x - inset, hi.y - inset)] {
        out = cut(&out, &cylinder(Vec3::new(x, y, lo.z - 1.0), Vec3::Z, 1.5, hi.z - lo.z + 2.0).unwrap());
    }
    out
}

/// The solid turned about z from a polygon in the xz plane (x the radius).
fn turned(points: &[(f64, f64)]) -> Body {
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let v = |p: (f64, f64)| Vec2::new(p.0, p.1);
    let segs = (0..points.len()).map(|i| Seg2::Line { a: v(points[i]), b: v(points[(i + 1) % points.len()]) }).collect();
    revolve_whole(&xz, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], Vec2::ZERO, Vec2::Y, TAU).unwrap().remove(0)
}

fn read(b: &Body) -> Curved {
    curved(b).expect("read as a curved part")
}

/// A pair of parts and where the second stands for each gap asked (worked out by hand).
struct Case {
    name: &'static str,
    a: Body,
    b: Body,
    place: Box<dyn Fn(f64) -> Mat>,
    gaps: Vec<f64>,
}

/// The lowest height of a box's corners once placed.
fn lowest_corner(m: &Mat, lo: Vec3, hi: Vec3) -> f64 {
    (0..8)
        .map(|k| {
            let pick = |bit: usize, l: f64, h: f64| if k & bit == 0 { l } else { h };
            apply(m, Vec3::new(pick(1, lo.x, hi.x), pick(2, lo.y, hi.y), pick(4, lo.z, hi.z))).z
        })
        .fold(f64::INFINITY, f64::min)
}

/// Seven pairs of parts with curved faces; the filleted block and the lofted bulb are not read.
fn curved_cases() -> Vec<Case> {
    let mut out = Vec::new();
    {
        let (lo, hi) = (Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 10.0));
        let seat = with_holes(cut(&box_solid(lo, hi).unwrap(), &turned(&[(0.0, 2.0), (10.0, 12.0), (0.0, 12.0)])), lo, hi, 2.5);
        let pin = join(&sphere(Vec3::ZERO, 3.0).unwrap(), &cylinder(Vec3::ZERO, Vec3::Z, 3.0, 15.0).unwrap());
        let s45 = (PI / 4.0).det_sin();
        out.push(Case {
            name: "ball pin in cone seat",
            a: seat,
            b: pin,
            place: Box::new(move |g| shift(Vec3::new(0.0, 0.0, 2.0 + (3.0 + g) / s45))),
            gaps: GAPS.to_vec(),
        });
    }
    {
        let (lo, hi) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 10.0));
        let edges = [Vec3::new(10.0, 0.0, 10.0), Vec3::new(20.0, 10.0, 10.0), Vec3::new(10.0, 20.0, 10.0), Vec3::new(0.0, 10.0, 10.0)];
        let block = with_holes(fillet(&box_solid(lo, hi).unwrap(), &edges, 3.0).unwrap(), lo, hi, 5.0);
        let rod = cylinder(Vec3::new(0.0, 0.0, -12.0), Vec3::Z, 4.0, 20.0).unwrap();
        let (s, c) = 20f64.to_radians().det_sin_cos();
        let (n, u) = (Vec3::new(s, 0.0, c), Vec3::new(c, 0.0, -s));
        out.push(Case {
            name: "filleted block, tilted rod",
            a: block,
            b: rod,
            place: Box::new(move |g| frame(-n, Vec3::Y, u, Vec3::new(17.0, 10.0, 7.0) + n * (7.0 + g))),
            gaps: GAPS.to_vec(),
        });
    }
    {
        let (lo, hi) = (Vec3::new(-20.0, -20.0, -5.0), Vec3::new(20.0, 20.0, 0.0));
        let plate = with_holes(box_solid(lo, hi).unwrap(), lo, hi, 3.0);
        let ring = torus(Vec3::ZERO, 10.0, 2.0).unwrap();
        out.push(Case {
            name: "tilted torus on plate",
            a: plate,
            b: ring,
            place: Box::new(move |g| moved(&rot_x(30f64.to_radians()), Vec3::new(0.0, 0.0, 7.0 + g))),
            gaps: GAPS.to_vec(),
        });
    }
    {
        let (lo, hi) = (Vec3::new(-20.0, -20.0, -4.0), Vec3::new(20.0, 20.0, 0.0));
        let base = with_holes(box_solid(lo, hi).unwrap(), lo, hi, 3.0);
        let (blo, bhi) = (Vec3::new(-10.0, -10.0, -2.0), Vec3::new(10.0, 10.0, 2.0));
        let top = with_holes(box_solid(blo, bhi).unwrap(), blo, bhi, 3.0);
        let tilt = mul(&rot_x(3f64.to_radians()), &rot_y(2f64.to_radians()));
        let lowest = lowest_corner(&tilt, blo, bhi);
        out.push(Case {
            name: "plates tilted 3 and 2 deg",
            a: base,
            b: top,
            place: Box::new(move |g| moved(&tilt, Vec3::new(0.0, 0.0, g - lowest))),
            gaps: GAPS.to_vec(),
        });
    }
    {
        let at = |z: f64, r: f64| (Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y }, Loop2::circle(Vec2::ZERO, r));
        let bulb = loft(&[at(0.0, 5.0), at(10.0, 7.0), at(20.0, 5.0)]).unwrap();
        let pin = cylinder(Vec3::new(0.0, -10.0, 0.0), Vec3::Y, 1.5, 20.0).unwrap();
        out.push(Case {
            name: "spline bulb, pin",
            a: bulb,
            b: pin,
            place: Box::new(move |g| shift(Vec3::new(8.5 + g, 0.0, 10.0))),
            gaps: GAPS.to_vec(),
        });
    }
    {
        let (lo, hi) = (Vec3::new(-8.0, -8.0, -8.0), Vec3::new(8.0, 8.0, 0.0));
        let socket = with_holes(cut(&box_solid(lo, hi).unwrap(), &sphere(Vec3::ZERO, 5.0).unwrap()), lo, hi, 2.0);
        let ball = sphere(Vec3::ZERO, 4.9).unwrap();
        out.push(Case {
            name: "ball in socket (4.9 in 5)",
            a: socket,
            b: ball,
            place: Box::new(move |g| shift(Vec3::new(0.0, 0.0, g - 0.1))),
            gaps: vec![0.1, 0.05, 0.01, 0.0, -0.01, -1.0],
        });
    }
    {
        let (lo, hi) = (Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 20.0));
        let bored = with_holes(cut(&box_solid(lo, hi).unwrap(), &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap()), lo, hi, 2.0);
        let pin = cylinder(Vec3::new(0.0, 0.0, 2.0), Vec3::Z, 4.95, 16.0).unwrap();
        out.push(Case {
            name: "pin in bore (4.95 in 5)",
            a: bored,
            b: pin,
            place: Box::new(move |g| shift(Vec3::new(0.05 - g, 0.0, 0.0))),
            gaps: vec![0.05, 0.02, 0.01, 0.0, -0.01, -1.0],
        });
    }
    out
}

/// Pairs meeting at edges, corners and rims.
fn edge_cases() -> Vec<Case> {
    let mut out = Vec::new();
    let near = vec![2.0, 0.3, 0.01, 0.0, -0.01, -0.3];
    let bored = || {
        cut(
            &box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 20.0)).unwrap(),
            &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap(),
        )
    };
    let cube = || box_solid(Vec3::new(-5.0, -5.0, -5.0), Vec3::new(5.0, 5.0, 5.0)).unwrap();
    // A cube's corner over a plate, the cube turned about x and then y.
    {
        let plate = box_solid(Vec3::new(-30.0, -30.0, -4.0), Vec3::new(30.0, 30.0, 0.0)).unwrap();
        let tilt = mul(&rot_y(35f64.to_radians()), &rot_x(40f64.to_radians()));
        let lowest = lowest_corner(&tilt, Vec3::new(-5.0, -5.0, -5.0), Vec3::new(5.0, 5.0, 5.0));
        out.push(Case {
            name: "cube corner over plate",
            a: plate,
            b: cube(),
            place: Box::new(move |g| moved(&tilt, Vec3::new(1.0, 2.0, g - lowest))),
            gaps: near.clone(),
        });
    }
    // A pin (radius 3) whose end faces a wall (x <= 0), its axis tilted 12 degrees off the wall's
    // normal: the rim's nearest point is r sin 12 nearer than the end's centre.
    {
        let wall = box_solid(Vec3::new(-10.0, -20.0, -20.0), Vec3::new(0.0, 20.0, 20.0)).unwrap();
        let pin = cylinder(Vec3::ZERO, Vec3::Z, 3.0, 10.0).unwrap();
        let b = 12f64.to_radians();
        let u = Vec3::new(-b.det_cos(), 0.0, b.det_sin());
        let x = Vec3::new(b.det_sin(), 0.0, b.det_cos());
        let y = u.cross(x);
        out.push(Case {
            name: "tilted pin rim at wall",
            a: wall,
            b: pin,
            place: Box::new(move |g| frame(x, y, u, Vec3::new(g + 3.0 * b.det_sin(), 1.0, 2.0) - u * 10.0)),
            gaps: near.clone(),
        });
    }
    // A pin (radius 2, length 8) tilted 10 degrees in a bore of radius 5: its top rim's outermost
    // point is d + L sin b + r cos b from the bore's axis.
    {
        let b = 10f64.to_radians();
        let reach = 8.0 * b.det_sin() + 2.0 * b.det_cos();
        let pin = cylinder(Vec3::ZERO, Vec3::Z, 2.0, 8.0).unwrap();
        out.push(Case {
            name: "tilted pin in bore",
            a: bored(),
            b: pin,
            place: Box::new(move |g| moved(&rot_y(b), Vec3::new(5.0 - g - reach, 0.0, 5.0))),
            gaps: vec![1.0, 0.3, 0.01, 0.0, -0.01, -0.3],
        });
    }
    // The same pin straight, its side against the bore's.
    {
        let pin = cylinder(Vec3::ZERO, Vec3::Z, 2.0, 8.0).unwrap();
        out.push(Case {
            name: "straight pin in bore",
            a: bored(),
            b: pin,
            place: Box::new(move |g| shift(Vec3::new(3.0 - g, 0.0, 5.0))),
            gaps: vec![1.0, 0.3, 0.01, 0.0, -0.01, -0.3],
        });
    }
    // A countersunk head (a cone from radius 3 at z = 3 to 6 at z = 6) in a plate (z -0.5 to 5.5)
    // with a hole of radius 3 whose top is countersunk (radius z + 0.5 from z = 2.5 to 5.5), slid
    // sideways by d: gap (0.5 - d) / sqrt 2, touching at d = 0.5.
    {
        let plate = box_solid(Vec3::new(-20.0, -20.0, -0.5), Vec3::new(20.0, 20.0, 5.5)).unwrap();
        let plate = cut(&plate, &cylinder(Vec3::new(0.0, 0.0, -1.5), Vec3::Z, 3.0, 9.0).unwrap());
        let plate = cut(&plate, &turned(&[(0.0, 1.5), (2.0, 1.5), (6.5, 6.0), (0.0, 6.0)]));
        let head = turned(&[(0.0, 3.0), (3.0, 3.0), (6.0, 6.0), (0.0, 6.0)]);
        out.push(Case {
            name: "countersunk head slid sideways",
            a: plate,
            b: head,
            place: Box::new(move |g| shift(Vec3::new(0.5 - g * 2f64.sqrt(), 0.0, 0.0))),
            gaps: vec![0.3, 0.1, 0.01, 0.0, -0.01, -0.1],
        });
    }
    // Two cubes edge across edge: one turned 45 degrees about x (its top edge along x at
    // z = 5 sqrt 2), the other 45 about y over it (its bottom edge along y).
    {
        let h = 5.0 * 2f64.sqrt();
        let a = transform_matrix(&cube(), rot_x(PI / 4.0)).unwrap();
        out.push(Case {
            name: "cube edges crossed",
            a,
            b: cube(),
            place: Box::new(move |g| moved(&rot_y(PI / 4.0), Vec3::new(0.7, -0.4, 2.0 * h + g))),
            gaps: near.clone(),
        });
    }
    // A ball (radius 3) over a cube's edge and over its corner, along their outward bisectors.
    {
        let ball = || sphere(Vec3::ZERO, 3.0).unwrap();
        let edge = Vec3::new(1.0, 1.0, 0.0) * FRAC_1_SQRT_2;
        out.push(Case {
            name: "ball at cube edge",
            a: cube(),
            b: ball(),
            place: Box::new(move |g| shift(Vec3::new(5.0, 5.0, 1.3) + edge * (3.0 + g))),
            gaps: near.clone(),
        });
        let corner = Vec3::new(1.0, 1.0, 1.0) / 3f64.sqrt();
        out.push(Case {
            name: "ball at cube corner",
            a: cube(),
            b: ball(),
            place: Box::new(move |g| shift(Vec3::new(5.0, 5.0, 5.0) + corner * (3.0 + g))),
            gaps: near,
        });
    }
    out
}

/// Why `got` is wrong for the gap `g` (`None` where it is right): clear only for a gap, at most
/// [`GAP_EPS`] above the hand's figure and, when exact, within the hand's rounding below it; an
/// overlap only for an overlap; undecided only where the parts touch.
fn wrong(got: CurvedContact, g: f64) -> Option<String> {
    let ok = match got {
        CurvedContact::Clear { gap, exact } => g > TOUCH && gap <= g + 1e-9 && (!exact || gap >= g - 1e-7),
        CurvedContact::Overlap { depth } => g < -TOUCH && depth > TOUCH,
        CurvedContact::Undecided => g.abs() <= TOUCH,
    };
    (!ok).then(|| format!("gap {g}: {got:?}"))
}

/// Each case at each of its gaps, both ways round; the names in `refused` must not be read.
fn run(cases: Vec<Case>, refused: &[&str]) {
    let mut bad = Vec::new();
    for case in cases {
        let (a, b) = (curved(&case.a), curved(&case.b));
        if refused.contains(&case.name) {
            assert!(a.is_none() || b.is_none(), "{} should be refused", case.name);
            continue;
        }
        let (Some(a), Some(b)) = (a, b) else {
            bad.push(format!("{}: not read", case.name));
            continue;
        };
        for g in &case.gaps {
            let m = (case.place)(*g);
            if let Some(why) = wrong(a.contact(&IDENTITY, &b, &m, TOUCH), *g) {
                bad.push(format!("{}: {why}", case.name));
            }
            if let Some(why) = wrong(b.contact(&IDENTITY, &a, &inverse(&m), TOUCH), *g) {
                bad.push(format!("{} (swapped): {why}", case.name));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn curved_pairs_at_their_gaps() {
    run(curved_cases(), &["filleted block, tilted rod", "spline bulb, pin"]);
}

#[test]
fn edges_corners_and_rims() {
    run(edge_cases(), &[]);
}

#[test]
fn placed_both_ways() {
    // Both parts moved: only where they stand against each other counts.
    let a = read(&box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    let b = read(&torus(Vec3::ZERO, 6.0, 1.5).unwrap());
    let base = mul(&rot_x(0.3), &rot_y(-0.7));
    let rest = moved(&rot_x(PI / 2.0), Vec3::new(5.0, 5.0, 10.0 + 6.0 + 1.5 + 0.25));
    let by = Vec3::new(3.0, -2.0, 1.0);
    let got = a.contact(&moved(&base, by), &b, &moved(&mul(&base, &rest), by), TOUCH);
    assert!(wrong(got, 0.25).is_none(), "{got:?}");
}

/// Two cubes of 10 side by side, `g` apart: the gap at least is within [`GAP_EPS`] of `g` where they
/// are further apart than the touch band, and never more than `g` within it, where the contact is
/// undecided.
#[test]
fn gap_at_least_bounds_the_gap_also_in_the_touch_band() {
    let cube = read(&box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap());
    for g in [1.0, 1e-3, 1e-5, 1e-7, 0.0] {
        let at = shift(Vec3::new(10.0 + g, 2.0, -1.0));
        let (low, through) = cube.gap_at_least(&IDENTITY, &cube, &at, TOUCH).unwrap();
        assert!(through, "{g}");
        assert!(low <= g && low >= 0.0, "{g}: {low}");
        if g > TOUCH {
            assert!(low >= g - 2.0 * GAP_EPS, "{g}: {low}");
        } else {
            assert_eq!(cube.contact(&IDENTITY, &cube, &at, TOUCH), CurvedContact::Undecided, "{g}");
        }
    }
}

#[test]
fn one_inside_the_other() {
    let big = read(&box_solid(Vec3::new(-10.0, -10.0, -10.0), Vec3::new(10.0, 10.0, 10.0)).unwrap());
    let ball = read(&sphere(Vec3::ZERO, 2.0).unwrap());
    let inside = big.contact(&IDENTITY, &ball, &shift(Vec3::new(1.0, 2.0, 3.0)), TOUCH);
    assert!(matches!(inside, CurvedContact::Overlap { depth } if depth > 2.9), "{inside:?}");
    let around = ball.contact(&IDENTITY, &big, &shift(Vec3::new(-1.0, -2.0, -3.0)), TOUCH);
    assert!(matches!(around, CurvedContact::Overlap { .. }), "{around:?}");
    // In a closed cavity the ball is clear of the walls.
    let hollow = read(&cut(&box_solid(Vec3::new(-10.0, -10.0, -10.0), Vec3::new(10.0, 10.0, 10.0)).unwrap(), &sphere(Vec3::ZERO, 6.0).unwrap()));
    let held = hollow.contact(&IDENTITY, &ball, &shift(Vec3::new(1.0, 0.0, 0.0)), TOUCH);
    assert!(wrong(held, 3.0).is_none(), "{held:?}");
}

#[test]
fn not_rigid_is_undecided() {
    let a = read(&box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap());
    let mirror = frame(-Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(5.0, 0.0, 0.0));
    assert_eq!(a.contact(&IDENTITY, &a, &mirror, TOUCH), CurvedContact::Undecided);
}

#[test]
fn signs_at_edges_and_corners() {
    let cube = read(&box_solid(Vec3::new(-5.0, -5.0, -5.0), Vec3::new(5.0, 5.0, 5.0)).unwrap());
    let d = |p: Vec3| cube.signed_distance(p).unwrap();
    // Faces, edges and corners, from outside and inside.
    assert!((d(Vec3::new(0.0, 0.0, 7.0)) - 2.0).abs() < 1e-12);
    assert!((d(Vec3::new(0.0, 0.0, 4.0)) + 1.0).abs() < 1e-12);
    assert!((d(Vec3::new(6.0, 6.0, 0.0)) - 2f64.sqrt()).abs() < 1e-12);
    assert!((d(Vec3::new(6.0, 6.0, 6.0)) - 3f64.sqrt()).abs() < 1e-12);
    assert!((d(Vec3::new(4.0, 4.0, 4.0)) + 1.0).abs() < 1e-12);
    assert!((d(Vec3::new(4.5, 4.0, 0.0)) + 0.5).abs() < 1e-12);
    // Points whose nearest point is an edge or a corner, just outside and just inside.
    for k in [1e-3, 1e-6] {
        assert!(d(Vec3::new(5.0 + k, 5.0 + k, 1.0)) > 0.0);
        assert!(d(Vec3::new(5.0 + k, 5.0 + k, 5.0 + k)) > 0.0);
        assert!(d(Vec3::new(5.0 - k, 5.0 - k, 5.0 - k)) < 0.0);
        assert!(d(Vec3::new(5.0 + k, 4.0, 5.0 + 2.0 * k)) > 0.0);
    }
    // A bore: its rim is convex seen from above the top.
    let bored = read(&cut(
        &box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap(),
        &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap(),
    ));
    let e = |p: Vec3| bored.signed_distance(p).unwrap();
    assert!((e(Vec3::new(3.0, 0.0, 5.0)) - 2.0).abs() < 1e-12);
    assert!((e(Vec3::new(6.0, 0.0, 5.0)) + 1.0).abs() < 1e-12);
    assert!((e(Vec3::new(4.0, 0.0, 11.0)) - 2f64.sqrt()).abs() < 1e-12);
    assert!(e(Vec3::new(5.0 + 1e-6, 0.0, 10.0 - 1e-6)) < 0.0);
    assert!(e(Vec3::new(5.0 - 1e-6, 0.0, 10.0 + 1e-6)) > 0.0);
    // On the bore's axis every point of a circle is nearest.
    assert!((e(Vec3::new(0.0, 0.0, 5.0)) - 5.0).abs() < 1e-12);
    // A ball and a torus, at their centres too.
    let ball = read(&sphere(Vec3::new(1.0, 2.0, 3.0), 2.0).unwrap());
    assert!((ball.signed_distance(Vec3::new(1.0, 2.0, 6.0)).unwrap() - 1.0).abs() < 1e-12);
    assert!((ball.signed_distance(Vec3::new(1.0, 2.0, 3.0)).unwrap() + 2.0).abs() < 1e-12);
    let ring = read(&torus(Vec3::ZERO, 10.0, 2.0).unwrap());
    assert!((ring.signed_distance(Vec3::new(0.0, 11.0, 0.0)).unwrap() + 1.0).abs() < 1e-12);
    assert!((ring.signed_distance(Vec3::new(0.0, 0.0, 0.0)).unwrap() - 8.0).abs() < 1e-12);
}

#[test]
fn refuses_what_it_cannot_bound() {
    let at = |z: f64, r: f64| (Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y }, Loop2::circle(Vec2::ZERO, r));
    assert!(curved(&loft(&[at(0.0, 5.0), at(10.0, 7.0), at(20.0, 5.0)]).unwrap()).is_none());
    // A cylinder cut by a slanted plane has an elliptic edge.
    let slab = transform_matrix(
        &box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap(),
        moved(&rot_x(0.4), Vec3::new(0.0, 0.0, 6.0)),
    )
    .unwrap();
    assert!(curved(&cut(&cylinder(Vec3::ZERO, Vec3::Z, 3.0, 10.0).unwrap(), &slab)).is_none());
}

/// A repeatable run of numbers in 0..1.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Whether the two solids share volume, the second placed by `m`; `None` where the kernel's
/// intersection fails.
fn shares_volume(a: &Body, b: &Body, m: &Mat) -> Option<bool> {
    let pb = transform_matrix(b, *m).ok()?;
    match boolean(a, &pb, BoolOp::Intersect).ok()? {
        None => Some(false),
        Some(s) => Some(measure_mass(&s).ok()?.volume > 0.0),
    }
}

#[test]
fn near_contact_against_the_solids() {
    // A few placements of each pair near contact: every clear one shares no volume, every overlap
    // does.
    let mut n = Numbers(0x9e37_79b9_7f4a_7c15);
    let (mut bad, mut compared) = (Vec::new(), 0);
    for case in curved_cases().into_iter().chain(edge_cases()) {
        let (Some(a), Some(b)) = (curved(&case.a), curved(&case.b)) else { continue };
        for _ in 0..4 {
            let g = 0.02 * (n.next() - 0.5);
            let jiggle = mul(&rot_x(0.01 * (n.next() - 0.5)), &rot_y(0.01 * (n.next() - 0.5)));
            let m = mul(&(case.place)(g), &jiggle);
            let got = a.contact(&IDENTITY, &b, &m, TOUCH);
            let Some(shared) = shares_volume(&case.a, &case.b, &m) else { continue };
            compared += usize::from(got != CurvedContact::Undecided);
            match got {
                CurvedContact::Clear { .. } if shared => bad.push(format!("{}: clear but shared, {got:?}", case.name)),
                CurvedContact::Overlap { .. } if !shared => bad.push(format!("{}: overlap but none shared, {got:?}", case.name)),
                _ => {}
            }
        }
    }
    assert!(compared > 0, "no placement was compared with the solids");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// What the contract allows for parts whose boundaries are `truth` apart at least (`None` where it
/// holds): clear never above the truth and, when exact, within [`GAP_EPS`] below it; an overlap only
/// for parts within the touch band or overlapping.
fn broken(got: CurvedContact, truth: f64) -> Option<String> {
    match got {
        CurvedContact::Clear { gap, exact } if gap > truth => Some(format!("gap {gap}, true {truth} (over by {:e}, exact {exact})", gap - truth)),
        CurvedContact::Clear { gap, exact: true } if gap + GAP_EPS < truth - 1e-12 => Some(format!("exact gap {gap}, true {truth}")),
        CurvedContact::Overlap { .. } if truth > TOUCH => Some(format!("overlap for parts {truth} apart")),
        _ => None,
    }
}

/// Two rings (core radius 10, tube 2, axes along z), the second moved by (12, 0, h): the cores'
/// shadows cross at (6, ±8), where the cores are h apart, so the rings are h - 4 apart there, off
/// the plane of the two axes.
#[test]
fn rings_side_by_side_stacked() {
    let ring = read(&torus(Vec3::ZERO, 10.0, 2.0).unwrap());
    let mut bad = Vec::new();
    for h in [7.0, 5.0, 4.5, 4.1, 4.01] {
        for (a, b) in [(&IDENTITY, shift(Vec3::new(12.0, 0.0, h))), (&shift(Vec3::new(12.0, 0.0, h)), IDENTITY)] {
            if let Some(why) = broken(ring.contact(a, &ring, &b, TOUCH), h - 4.0) {
                bad.push(format!("h {h}: {why}"));
            }
        }
    }
    let got = ring.contact(&IDENTITY, &ring, &shift(Vec3::new(12.0, 0.0, 3.5)), TOUCH);
    assert!(!matches!(got, CurvedContact::Clear { .. }), "overlapping by 0.5: {got:?}");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A block of 100 m with a bore (radius 5) and a ball (4.9) whose centre is 9e-8 off the bore's
/// axis: near enough to coaxial for a tolerance relative to the part's size, not for the gap.
#[test]
fn ball_nearly_coaxial_in_a_large_part() {
    let (lo, hi) = (Vec3::new(-5e4, -5e4, 0.0), Vec3::new(5e4, 5e4, 20.0));
    let block = read(&cut(&box_solid(lo, hi).unwrap(), &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap()));
    let ball = read(&sphere(Vec3::ZERO, 4.9).unwrap());
    let mut bad = Vec::new();
    for (d, dir) in [(9e-8, Vec3::X), (9e-8, Vec3::Y), (9e-8, Vec3::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2, 0.0)), (1e-3, Vec3::X)] {
        let got = block.contact(&IDENTITY, &ball, &shift(Vec3::new(0.0, 0.0, 10.0) + dir * d), TOUCH);
        if let Some(why) = broken(got, 0.1 - d) {
            bad.push(format!("{d} along {dir:?}: {why}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The ball 1e-3 off the axis of that bore: coaxial in no tolerance (the control).
#[test]
fn ball_off_axis_in_a_large_part() {
    let (lo, hi) = (Vec3::new(-5e4, -5e4, 0.0), Vec3::new(5e4, 5e4, 20.0));
    let block = read(&cut(&box_solid(lo, hi).unwrap(), &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap()));
    let ball = read(&sphere(Vec3::ZERO, 4.9).unwrap());
    let got = block.contact(&IDENTITY, &ball, &shift(Vec3::new(1e-3, 0.0, 10.0)), TOUCH);
    assert!(broken(got, 0.1 - 1e-3).is_none(), "{got:?}");
}

/// A ball (radius 2) 0.01 over the rim (radius 1) of a hole in a plate of 10 m, its centre 4e-7 off
/// the hole's axis: along the rim the distance changes by about that much.
#[test]
fn ball_over_the_rim_of_a_large_plate() {
    let (lo, hi) = (Vec3::new(-5e3, -5e3, -10.0), Vec3::new(5e3, 5e3, 0.0));
    let plate = read(&cut(&box_solid(lo, hi).unwrap(), &cylinder(Vec3::new(0.0, 0.0, -11.0), Vec3::Z, 1.0, 12.0).unwrap()));
    let ball = read(&sphere(Vec3::ZERO, 2.0).unwrap());
    let d = 4e-7;
    let h = (2.01f64 * 2.01 - (1.0 - d) * (1.0 - d)).sqrt();
    let truth = ((1.0 - d) * (1.0 - d) + h * h).sqrt() - 2.0;
    let mut bad = Vec::new();
    for k in 0..8 {
        let a = TAU * f64::from(k) / 8.0;
        let got = plate.contact(&IDENTITY, &ball, &shift(Vec3::new(a.det_cos() * d, a.det_sin() * d, h)), TOUCH);
        if let Some(why) = broken(got, truth) {
            bad.push(format!("toward {a:.3}: {why}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A ball (4.9) in a bore (5) cut by a tool that starts 10 m away, so the bore's frame may sit
/// there, the ball's centre a hair off the axis: one test of "on the axis" for all of the search.
#[test]
fn ball_by_a_bore_axis_far_from_its_frame() {
    let tool = cylinder(Vec3::new(0.0, 0.0, -1e4), Vec3::Z, 5.0, 2e4).unwrap();
    let block = read(&cut(&box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 20.0)).unwrap(), &tool));
    let ball = read(&sphere(Vec3::ZERO, 4.9).unwrap());
    let mut bad = Vec::new();
    for off in [3e-10, 1e-10, 1e-9, 3e-9, 0.0, 1e-6] {
        let got = block.contact(&IDENTITY, &ball, &shift(Vec3::new(off, 0.0, 10.0)), TOUCH);
        if let Some(why) = broken(got, 0.1 - off) {
            bad.push(format!("{off:e} off: {why}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A block whose bore touches its side: the top and bottom faces end in cusps where the rim meets the
/// side. Those corners have no normal; points by them are signed by their faces or left unsigned,
/// never signed wrong.
#[test]
fn signs_by_cusps_against_the_kernel() {
    let body = cut(
        &box_solid(Vec3::new(-5.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap(),
        &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap(),
    );
    let bad = wrong_signs(&body, &read(&body), 0x5eed);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Points around each edge and vertex of `part` (read from `body`), 1e-3 to 0.3 away, whose
/// signed distance disagrees with the kernel's classification, or is further than the feature.
fn wrong_signs(body: &Body, part: &Curved, seed: u64) -> Vec<String> {
    let mut n = Numbers(seed);
    let topology = body.topology();
    let mut around: Vec<Vec3> = (0..topology.vertex_count()).filter_map(|v| body.vertex_point(v)).collect();
    for e in 0..body.edge_count() {
        let faces: Vec<_> = topology.edge_uses(e).unwrap().map(|u| u.face).collect();
        if faces[0] != faces[1] {
            let c = body.edge_curve(e).unwrap();
            let [from, to] = c.interval();
            around.extend([0.21, 0.5, 0.83].iter().filter_map(|t| c.point(from + (to - from) * t)));
        }
    }
    let (mut bad, mut unsigned, mut total) = (Vec::new(), 0, 0);
    for q in around {
        // The kernel's own points of a traced edge lie a little off the circle it is read as.
        let off = part.signed_distance(q).map_or(1e-6, f64::abs);
        for r in [1e-3, 1e-2, 0.3] {
            for _ in 0..3 {
                let dir = Vec3::new(n.next() - 0.5, n.next() - 0.5, n.next() - 0.5).normalized().unwrap_or(Vec3::Z);
                let p = q + dir * r;
                let class = body.classify_point(p).unwrap();
                total += 1;
                let Some(d) = part.signed_distance(p) else {
                    unsigned += 1;
                    continue;
                };
                let ok = match class {
                    PointClass::Inside => d < 0.0,
                    PointClass::Outside => d > 0.0,
                    PointClass::OnBoundary => true,
                };
                if !ok || d.abs() > r + off + 1e-12 {
                    bad.push(format!("{p:?} ({r} from {q:?}): {d}, kernel {class:?}"));
                }
            }
        }
    }
    eprintln!("{total} points, {unsigned} unsigned");
    if 4 * unsigned > total {
        bad.push(format!("{unsigned} of {total} points unsigned"));
    }
    bad
}

/// Signs at edges and corners against the kernel: a boss on a plate (a concave circular edge), a
/// bore meeting a countersink (concave where they meet, convex at the top), and a boss through a
/// block's side and over its top (saddle corners: two concave edges and a convex one).
#[test]
fn signs_at_curved_edges_against_the_kernel() {
    let boss = join(
        &box_solid(Vec3::new(-10.0, -10.0, -5.0), Vec3::new(10.0, 10.0, 0.0)).unwrap(),
        &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 3.0, 6.0).unwrap(),
    );
    let sunk = cut(
        &cut(
            &box_solid(Vec3::new(-20.0, -20.0, -0.5), Vec3::new(20.0, 20.0, 5.5)).unwrap(),
            &cylinder(Vec3::new(0.0, 0.0, -1.5), Vec3::Z, 3.0, 9.0).unwrap(),
        ),
        &turned(&[(0.0, 1.5), (2.0, 1.5), (6.5, 6.0), (0.0, 6.0)]),
    );
    let saddle = join(
        &box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap(),
        &cylinder(Vec3::new(10.0, 0.0, -2.0), Vec3::Z, 3.0, 14.0).unwrap(),
    );
    let mut bad = Vec::new();
    for (name, body) in [("boss on plate", boss), ("countersunk bore", sunk), ("boss through side", saddle)] {
        let part = read(&body);
        bad.extend(wrong_signs(&body, &part, 0x0ddb_a11e).into_iter().map(|w| format!("{name}: {w}")));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Gaps worked out by hand where the nearest points lie by a sphere's pole, a cylinder's and a
/// torus's seams (all the way round), a cone's apex, and inside a torus's tube.
#[test]
fn trimming_near_poles_seams_apexes_and_tubes() {
    let mut bad = Vec::new();
    let mut check = |name: &str, got: CurvedContact, truth: f64| {
        if let Some(why) = broken(got, truth).or_else(|| (!matches!(got, CurvedContact::Clear { exact: true, .. })).then(|| format!("{got:?}"))) {
            bad.push(format!("{name}: {why}"));
        }
    };
    let ball = read(&sphere(Vec3::ZERO, 1.0).unwrap());
    // A dome (half a ball of 5) upright and tilted, a ball of 1 over its pole and a hair off it.
    let dome = cut(&sphere(Vec3::ZERO, 5.0).unwrap(), &box_solid(Vec3::new(-6.0, -6.0, -6.0), Vec3::new(6.0, 6.0, 0.0)).unwrap());
    for tilt in [0.0, 0.7] {
        let part = read(&transform_matrix(&dome, rot_x(tilt)).unwrap());
        let up = turn(&rot_x(tilt), Vec3::Z);
        let side = turn(&rot_x(tilt), Vec3::X);
        for dx in [0.0, 1e-9, 1e-6, 1e-3] {
            for g in [0.01, 0.3] {
                let c = up * (6.0 + g) + side * dx;
                check(
                    &format!("dome tilted {tilt}, ball {dx} off its pole, {g} over"),
                    part.contact(&IDENTITY, &ball, &shift(c), TOUCH),
                    c.len() - 6.0,
                );
            }
        }
    }
    // A pin of radius 3 and a ring (10, 2), a ball beside each all the way round.
    let pin = read(&cylinder(Vec3::ZERO, Vec3::Z, 3.0, 10.0).unwrap());
    let ring = read(&torus(Vec3::ZERO, 10.0, 2.0).unwrap());
    for k in 0..72 {
        let th = TAU * f64::from(k) / 72.0;
        let out = Vec3::new(th.det_cos(), th.det_sin(), 0.0);
        check(&format!("ball by the pin at {th:.3}"), pin.contact(&IDENTITY, &ball, &shift(out * 4.05 + Vec3::Z * 5.0), TOUCH), 0.05);
        let phi = TAU * f64::from(k % 12) / 12.0;
        let around = out * phi.det_cos() + Vec3::Z * phi.det_sin();
        check(&format!("ball by the ring at {th:.3}, {phi:.3}"), ring.contact(&IDENTITY, &ball, &shift(out * 10.0 + around * 3.05), TOUCH), 0.05);
    }
    // A cone point down (apex at the origin, half-angle 45), upright and tilted 0.3, a plate under
    // its apex and a ball under it a hair off the axis.
    let cone = turned(&[(0.0, 0.0), (5.0, 5.0), (0.0, 5.0)]);
    let plate = read(&box_solid(Vec3::new(-10.0, -10.0, -5.0), Vec3::new(10.0, 10.0, 0.0)).unwrap());
    for tilt in [0.0, 0.3] {
        let part = read(&transform_matrix(&cone, rot_y(tilt)).unwrap());
        for g in [0.01, 0.3] {
            check(&format!("cone tilted {tilt} {g} over a plate"), plate.contact(&IDENTITY, &part, &shift(Vec3::Z * g), TOUCH), g);
            for dx in [0.0, 1e-9, 1e-6] {
                let c = Vec3::new(dx, 0.0, -1.0 - g);
                check(&format!("cone tilted {tilt}, ball {dx} off, {g} under"), part.contact(&IDENTITY, &ball, &shift(c), TOUCH), c.len() - 1.0);
            }
        }
    }
    // A rod (radius 5) with a groove (a ring of 5 and 1 cut from it), a ball of 0.5 on the groove's
    // core circle and a hair in from it: its nearest points are the inner half of the tube.
    let rod = cut(&cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap(), &torus(Vec3::new(0.0, 0.0, 10.0), 5.0, 1.0).unwrap());
    let rod = read(&rod);
    let small = read(&sphere(Vec3::ZERO, 0.5).unwrap());
    for th in [0.0f64, 1.0, 2.5, 4.0] {
        let out = Vec3::new(th.det_cos(), th.det_sin(), 0.0);
        for off in [0.0, 1e-12, 1e-9, 1e-6, 0.1] {
            let c = out * (5.0 - off) + Vec3::Z * 10.0;
            check(&format!("ball {off} in from the groove's core at {th}"), rod.contact(&IDENTITY, &small, &shift(c), TOUCH), 0.5 - off);
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// -------------------------------------------------------------------------------------------------
// The gap's bracket, swept across the tolerances

/// Results against exact truths: dangerous answers, exact gaps outside the documented bracket
/// (never above the truth, at most [`GAP_EPS`] below it), and the spread of truth - gap.
struct Tally {
    n: usize,
    inexact: usize,
    undecided: usize,
    worst_below: f64,
    worst_above: f64,
    slowest: f64,
    bad: Vec<String>,
}

impl Tally {
    fn new() -> Self {
        Self { n: 0, inexact: 0, undecided: 0, worst_below: f64::NEG_INFINITY, worst_above: f64::NEG_INFINITY, slowest: 0.0, bad: Vec::new() }
    }

    /// `truth`: the signed least distance between the boundaries (negative: overlapping by at least
    /// that much; for a part held inside another, the negative of its depth).
    fn add(&mut self, name: &str, got: CurvedContact, truth: f64, secs: f64) {
        self.n += 1;
        self.slowest = self.slowest.max(secs);
        match got {
            CurvedContact::Clear { gap, exact } => {
                self.worst_above = self.worst_above.max(gap - truth);
                if gap > truth || truth < -TOUCH {
                    self.bad.push(format!("{name}: clear {gap}, true {truth} (exact {exact})"));
                }
                if exact {
                    self.worst_below = self.worst_below.max(truth - gap);
                    if truth - gap > GAP_EPS * 1.000_001 + 8.0 * f64::EPSILON * truth.abs() {
                        self.bad.push(format!("{name}: exact gap {gap} is {:e} below the true {truth}", truth - gap));
                    }
                } else {
                    self.inexact += 1;
                }
            }
            CurvedContact::Overlap { depth } if truth > TOUCH => self.bad.push(format!("{name}: overlap {depth} for parts {truth} apart")),
            CurvedContact::Overlap { .. } => {}
            CurvedContact::Undecided => {
                self.undecided += 1;
                if truth.abs() > 10.0 * TOUCH {
                    self.bad.push(format!("{name}: undecided, true {truth}"));
                }
            }
        }
    }

    fn report(&self, what: &str) -> Vec<String> {
        eprintln!(
            "{what}: {} placements, {} inexact, {} undecided; worst gap - truth {:e}, worst truth - exact gap {:e}; slowest {:.4} s",
            self.n, self.inexact, self.undecided, self.worst_above, self.worst_below, self.slowest
        );
        self.bad.clone()
    }
}

fn timed(f: impl FnOnce() -> CurvedContact) -> (CurvedContact, f64) {
    let t = std::time::Instant::now();
    let got = f();
    (got, t.elapsed().as_secs_f64())
}

/// A ball of 4.9 in a bore of 5, its centre off the axis by 0 to 1e-6 (across the tolerance
/// for taking it as on the axis) in eight directions; in a 40 mm block, a 2 m block, and a block whose bore
/// was cut by a tool starting 10 m away. True gap 0.1 less the offset.
#[test]
fn bracket_ball_in_bore_across_on_line() {
    let mut t = Tally::new();
    let ball = read(&sphere(Vec3::ZERO, 4.9).unwrap());
    let blocks = [
        ("40 mm block", box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap(), -1.0, 22.0),
        ("2 m block", box_solid(Vec3::new(-1e3, -1e3, 0.0), Vec3::new(1e3, 1e3, 20.0)).unwrap(), -1.0, 22.0),
        ("tool from 10 m", box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap(), -1e4, 2e4),
    ];
    for (name, block, z0, len) in blocks {
        let part = read(&cut(&block, &cylinder(Vec3::new(0.0, 0.0, z0), Vec3::Z, 5.0, len).unwrap()));
        for off in [0.0, 1e-12, 1e-11, 5e-11, 1e-10, 1.5e-10, 2.5e-10, 3e-10, 5e-10, 1e-9, 3e-9, 1e-8, 1e-7, 1e-6] {
            for k in 0..8 {
                let a = TAU * f64::from(k) / 8.0 + 0.1;
                let c = Vec3::new(a.det_cos() * off, a.det_sin() * off, 10.0);
                let (got, s) = timed(|| part.contact(&IDENTITY, &ball, &shift(c), TOUCH));
                t.add(&format!("{name}, off {off:e} at {a:.2}"), got, 0.1 - off, s);
            }
        }
    }
    let bad = t.report("ball in bore");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The same in a block turned by random rotations and moved 1.2 m: coordinates off the axes.
#[test]
fn bracket_ball_in_a_turned_bore() {
    let mut t = Tally::new();
    let ball = read(&sphere(Vec3::ZERO, 4.9).unwrap());
    let block = cut(
        &box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap(),
        &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap(),
    );
    let mut n = Numbers(0x7777_1111_2222_3333);
    for _ in 0..20 {
        let m = moved(&mul(&rot_y(n.next() * PI), &mul(&rot_x(n.next() * TAU), &rot_y(n.next() * TAU))), Vec3::new(1234.5, -987.25, 321.125));
        let part = read(&transform_matrix(&block, m).unwrap());
        for off in [0.0, 1e-10, 2.5e-10, 4e-10, 1e-9, 1e-7] {
            let c = apply(&m, Vec3::new(off, 0.0, 10.0));
            let (got, s) = timed(|| part.contact(&IDENTITY, &ball, &shift(c), TOUCH));
            t.add(&format!("turned block, off {off:e}"), got, 0.1 - off, s);
        }
    }
    let bad = t.report("ball in a turned bore");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A ball of 2 seated 0.01 over a hole's rim (radius 1), its centre off the rim's axis by 0 to 1e-6
/// (across the tolerance for measuring an edge at its ends), in a 100 mm and a 10 m plate.
#[test]
fn bracket_ball_on_rim_across_flat() {
    let mut t = Tally::new();
    let ball = read(&sphere(Vec3::ZERO, 2.0).unwrap());
    for (name, half) in [("100 mm plate", 50.0), ("10 m plate", 5e3)] {
        let plate = cut(
            &box_solid(Vec3::new(-half, -half, -10.0), Vec3::new(half, half, 0.0)).unwrap(),
            &cylinder(Vec3::new(0.0, 0.0, -11.0), Vec3::Z, 1.0, 12.0).unwrap(),
        );
        let plate = read(&plate);
        for d in [0.0, 1e-12, 1e-11, 5e-11, 1e-10, 2e-10, 2.5e-10, 3e-10, 5e-10, 1e-9, 1e-8, 1e-7, 1e-6] {
            let h = (2.01f64 * 2.01 - (1.0 - d) * (1.0 - d)).sqrt();
            let truth = ((1.0 - d) * (1.0 - d) + h * h).sqrt() - 2.0;
            for k in 0..8 {
                let a = TAU * f64::from(k) / 8.0;
                let c = Vec3::new(a.det_cos() * d, a.det_sin() * d, h);
                let (got, s) = timed(|| plate.contact(&IDENTITY, &ball, &shift(c), TOUCH));
                t.add(&format!("{name}, off {d:e} toward {a:.2}"), got, truth, s);
            }
        }
    }
    let bad = t.report("ball on a rim");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// -------------------------------------------------------------------------------------------------
// Nearly parallel axes

/// The least of a convex function over `lo..hi`: a sweep, then golden sections about the best.
fn least(f: impl Fn(f64) -> f64, lo: f64, hi: f64) -> f64 {
    let n = 4000;
    let step = (hi - lo) / f64::from(n);
    let (mut best, mut at) = (f64::INFINITY, lo);
    for k in 0..=n {
        let x = lo + step * f64::from(k);
        let v = f(x);
        if v < best {
            (best, at) = (v, x);
        }
    }
    let (mut a, mut b) = ((at - step).max(lo), (at + step).min(hi));
    for _ in 0..200 {
        let (m1, m2) = (a + (b - a) * 0.381_966, a + (b - a) * 0.618_034);
        if f(m1) < f(m2) { b = m2 } else { a = m1 }
    }
    best.min(f(0.5 * (a + b)))
}

/// Two rods (radius 3, length 40) crossing at their middles at an angle from 0 to 0.1 rad, `g` apart
/// along the line square to both (true gap g), and a pin (radius 2, length 8) tilted by the angle
/// about its middle on a bore's axis (radius 5: true gap 5 - 4 sin a - 2 cos a): exact and quick
/// across the whole window between parallel and crossed.
#[test]
fn nearly_parallel_cylinders_across_the_window() {
    let mut t = Tally::new();
    let rod = read(&cylinder(Vec3::new(0.0, 0.0, -20.0), Vec3::Z, 3.0, 40.0).unwrap());
    let bored = read(&cut(
        &box_solid(Vec3::new(-10.0, -10.0, -10.0), Vec3::new(10.0, 10.0, 10.0)).unwrap(),
        &cylinder(Vec3::new(0.0, 0.0, -11.0), Vec3::Z, 5.0, 22.0).unwrap(),
    ));
    let pin = read(&cylinder(Vec3::new(0.0, 0.0, -4.0), Vec3::Z, 2.0, 8.0).unwrap());
    for a in [0.0, 1e-13, 1e-12, 5e-12, 1e-11, 1e-10, 1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 5e-5, 9.9e-5, 1.01e-4, 3e-4, 1e-3, 1e-2, 0.1] {
        for g in [0.5, 0.01, 1e-4] {
            let m = moved(&rot_x(a), Vec3::new(6.0 + g, 0.0, 0.0));
            let (got, s) = timed(|| rod.contact(&IDENTITY, &rod, &m, TOUCH));
            eprintln!("rods at {a:e}, {g} apart: {got:?} in {:.4} ms", s * 1e3);
            t.add(&format!("rods at {a:e}, {g} apart"), got, g, s);
        }
        let (got, s) = timed(|| bored.contact(&IDENTITY, &pin, &rot_x(a), TOUCH));
        eprintln!("pin tilted {a:e} in bore: {got:?} in {:.4} ms", s * 1e3);
        t.add(&format!("pin tilted {a:e}"), got, 5.0 - (4.0 * a.det_sin() + 2.0 * a.det_cos()), s);
    }
    let mut bad = t.report("nearly parallel cylinders");
    if t.inexact > 0 {
        bad.push(format!("{} inexact", t.inexact));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A rod (radius 5) through a ring (10, 2), on its axis and a little off it, turned by an angle
/// across the window between parallel and crossed: exact and quick. True gap: the least distance
/// from the ring's core circle to the rod's axis, less both radii.
#[test]
fn nearly_parallel_rod_through_a_ring() {
    let mut t = Tally::new();
    let ring = read(&torus(Vec3::ZERO, 10.0, 2.0).unwrap());
    let thick = read(&cylinder(Vec3::new(0.0, 0.0, -20.0), Vec3::Z, 5.0, 40.0).unwrap());
    for a in [0.0, 1e-12, 1e-11, 1e-10, 1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2] {
        for off in [0.0, 1e-6, 0.5] {
            let m = moved(&rot_x(a), Vec3::new(off, 0.0, 0.0));
            let (o, d) = (apply(&m, Vec3::ZERO), turn(&m, Vec3::Z));
            let core = |u: f64| (Vec3::new(10.0 * u.det_cos(), 10.0 * u.det_sin(), 0.0) - o).cross(d).len();
            let truth = least(core, -PI, PI) - 7.0;
            let (got, s) = timed(|| ring.contact(&IDENTITY, &thick, &m, TOUCH));
            eprintln!("rod through the ring at {a:e}, {off} off: {got:?} in {:.4} ms", s * 1e3);
            t.add(&format!("rod through the ring at {a:e}, {off} off"), got, truth, s);
        }
    }
    let mut bad = t.report("rod through a ring");
    if t.inexact > 0 {
        bad.push(format!("{} inexact", t.inexact));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Large parts made by the kernel are read though no more than 1e-4 mm may be strayed on them: a plate
/// 8 m across with a filleted and a chamfered hole, and a drum 3 m across with its rims rounded.
#[test]
fn large_kernel_parts_are_read() {
    let plate = box_solid(Vec3::new(-4000.0, -4000.0, -500.0), Vec3::new(4000.0, 4000.0, 0.0)).unwrap();
    let hole = |x: f64| cylinder(Vec3::new(x, 0.0, -600.0), Vec3::Z, 400.0, 700.0).unwrap();
    let plate = cut(&cut(&plate, &hole(-1500.0)), &hole(1500.0));
    let plate = fillet(&plate, &[Vec3::new(-1100.0, 0.0, 0.0)], 100.0).unwrap();
    let plate = solidcraft_kernel::chamfer(&plate, &[Vec3::new(1900.0, 0.0, 0.0)], 100.0).unwrap();
    let drum = cylinder(Vec3::ZERO, Vec3::Z, 1500.0, 2000.0).unwrap();
    let drum = fillet(&drum, &[Vec3::new(1500.0, 0.0, 0.0), Vec3::new(1500.0, 0.0, 2000.0)], 200.0).unwrap();
    let (plate, drum) = (read(&plate), read(&drum));
    for g in [5.0, 2e-3] {
        let got = plate.contact(&IDENTITY, &drum, &shift(Vec3::new(0.0, 2000.0, g)), 1e-3);
        assert!(matches!(got, CurvedContact::Clear { gap, .. } if (gap - g).abs() < 1e-8), "{g}: {got:?}");
    }
}

/// Cones in the same window: a rod (radius 3, length 30) beside a taper (a cone from radius 4 at z = -20 to 2 at z = 20) with its axis turned from
/// the taper's by the angle, and a rod laid along the taper's side, turned by the angle about the
/// line from the taper to it. Along the side the nearest points make a line, or nearly.
#[test]
fn nearly_parallel_cones_measured() {
    let mut t = Tally::new();
    let taper = read(&turned(&[(0.0, -20.0), (4.0, -20.0), (2.0, 20.0), (0.0, 20.0)]));
    let rod = read(&cylinder(Vec3::new(0.0, 0.0, -15.0), Vec3::Z, 3.0, 30.0).unwrap());
    let cs = 0.05f64.det_atan().det_cos();
    let (along, out) = (Vec3::new(-0.05 * cs, 0.0, cs), Vec3::new(cs, 0.0, 0.05 * cs));
    let to_cone = |p: Vec3| (p.x.det_hypot(p.y) - (3.0 - p.z * 0.05)) * cs;
    // The least distance from the taper to the rod's bottom rim (the nearest, beside it).
    let rim = |m: &Mat| least(|u| to_cone(apply(m, Vec3::new(3.0 * u.det_cos(), 3.0 * u.det_sin(), -15.0))), -PI, PI);
    for a in [0.0f64, 1e-12, 1e-11, 1e-10, 1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3] {
        for g in [0.3, 1e-3] {
            let m = moved(&rot_y(a), Vec3::new(3.75 + 3.0 + g / cs, 0.0, 0.0));
            let truth = rim(&m);
            let (got, s) = timed(|| taper.contact(&IDENTITY, &rod, &m, TOUCH));
            eprintln!("rod beside the taper at {a:e}, {g} off: {got:?} in {:.4} ms", s * 1e3);
            t.add(&format!("rod beside the taper at {a:e}, {g} off"), got, truth, s);
            let d = along * a.det_cos() - Vec3::Y * a.det_sin();
            let o = Vec3::new(3.0, 0.0, 0.0) + out * (3.0 + g);
            let m = frame(out, d.cross(out), d, o);
            let truth = least(|s| to_cone(o + d * s), -15.0, 15.0) - 3.0;
            let (got, s) = timed(|| taper.contact(&IDENTITY, &rod, &m, TOUCH));
            eprintln!("rod along the taper at {a:e}, {g} off: {got:?} in {:.4} ms", s * 1e3);
            t.add(&format!("rod along the taper at {a:e}, {g} off"), got, truth, s);
        }
    }
    let mut bad = t.report("nearly parallel cones");
    if t.inexact > 0 {
        bad.push(format!("{} inexact", t.inexact));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A screw's cone in a countersunk hole moved across, a plug in a seat of the same taper pushed in,
/// and a pin in a bore, the first of each with its axis turned by a small angle. Where they first
/// touch is worked out in the plane both axes lie in, from the ends of the cones there. Clear, exactly
/// and with the search through, up to 2e-4 before that, by no more than the way left; not clear past it.
#[test]
fn nested_with_nearly_one_axis() {
    let plate = cut(
        &box_solid(Vec3::new(-20.0, -20.0, -0.5), Vec3::new(20.0, 20.0, 5.5)).unwrap(),
        &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 3.0, 7.0).unwrap(),
    );
    let plate = read(&solidcraft_kernel::chamfer(&plate, &[Vec3::new(3.0, 0.0, 5.5)], 3.0).unwrap());
    let screw = read(&turned(&[(0.0, 0.0), (3.0, 0.0), (6.0, 3.0), (0.0, 3.0)]));
    let block = |hole: &Body, top: f64| read(&cut(&box_solid(Vec3::new(-15.0, -15.0, 0.0), Vec3::new(15.0, 15.0, top)).unwrap(), hole));
    let seat = block(&turned(&[(0.0, 5.0), (3.0, 5.0), (6.2, 21.0), (0.0, 21.0)]), 20.0);
    let plug = read(&turned(&[(0.0, 0.0), (3.0, 0.0), (6.0, 15.0), (0.0, 15.0)]));
    let bore = block(&cylinder(Vec3::new(0.0, 0.0, 5.0), Vec3::Z, 5.0, 26.0).unwrap(), 30.0);
    let pin = read(&cylinder(Vec3::ZERO, Vec3::Z, 4.9, 30.0).unwrap());
    let (diag, slope) = (0.25 * PI, 0.2f64.det_atan());
    let mut bad = Vec::new();
    for t in [0.0f64, 1e-12, 1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3, 1e-2] {
        let (sn, cs) = t.det_sin_cos();
        // The screw's lower rim against the hole's cone, and the hole's rim against the screw's.
        let screw_to = |k: f64| (3.5 + k * 3.0 * sn - 3.0 * cs).min(6.0 - k * 3.0 * sn - (2.5 + 3.0 * cs) * (diag - k * t).det_tan());
        let mut cases = vec![
            ("screw, plate one way", &screw, 3.0, &plate, Vec3::X, screw_to(1.0)),
            ("screw, plate the other", &screw, 3.0, &plate, -Vec3::X, screw_to(-1.0)),
            ("plug", &plug, 6.0, &seat, Vec3::Z, (16.0 - 3.0 * sn - 15.0 * cs).min((6.0 + 15.0 * sn) / (slope + t).det_tan() - 14.0 - 15.0 * cs)),
        ];
        if t < 5e-3 {
            cases.push(("pin", &pin, 15.0, &bore, Vec3::Z, 10.0 - 4.9 * sn));
        }
        for (name, first, height, second, way, far) in cases {
            for left in [0.5 * far, 1e-2, 1e-3, 2e-4] {
                let (got, through) = first.contact_searched(&moved(&rot_y(t), Vec3::Z * height), second, &shift(way * (far - left)), TOUCH);
                if !matches!(got, CurvedContact::Clear { gap, exact: true } if gap <= left && gap >= 0.01 * left) || !through {
                    bad.push(format!("{name} at {t:e}, {left} left: {got:?} {through}"));
                }
            }
            for past in [1e-3, 1e-2] {
                let got = first.contact(&moved(&rot_y(t), Vec3::Z * height), second, &shift(way * (far + past)), TOUCH);
                if matches!(got, CurvedContact::Clear { .. }) {
                    bad.push(format!("{name} at {t:e}, {past} past: {got:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Parts with rounded rims, one axis turned by a small angle from the other's: a drum in a hole with a
/// rounded rim, and a ring round a taper and on another ring. Exact, with the search through; and as
/// near as with the axes one, but for what the turn moves them.
#[test]
fn rounded_with_nearly_one_axis() {
    let drum = fillet(&cylinder(Vec3::ZERO, Vec3::Z, 3.9, 6.0).unwrap(), &[Vec3::new(3.9, 0.0, 0.0), Vec3::new(3.9, 0.0, 6.0)], 1.0).unwrap();
    let (drum, rim) = (read(&drum), read(&rim_plate()));
    let taper = read(&turned(&[(0.0, -20.0), (4.0, -20.0), (2.0, 20.0), (0.0, 20.0)]));
    let ring = read(&torus(Vec3::ZERO, 5.0, 1.0).unwrap());
    let mut bad = Vec::new();
    for (name, first, second, by) in [
        ("drum in the hole", &drum, &rim, Vec3::Z * -3.0),
        ("drum in the hole's rim", &drum, &rim, Vec3::Z * -0.5),
        ("drum aside", &drum, &rim, Vec3::new(0.05, 0.02, -1.0)),
        ("ring round the taper", &ring, &taper, Vec3::Z * 3.0),
        ("ring round the taper aside", &ring, &taper, Vec3::new(0.6, 0.0, 3.0)),
        ("ring over a ring", &ring, &ring, Vec3::Z * 2.02),
        ("ring over a ring aside", &ring, &ring, Vec3::new(0.3, 0.0, 2.05)),
    ] {
        let gap = |t: f64| match first.contact_searched(&moved(&rot_y(t), by), second, &IDENTITY, TOUCH) {
            (CurvedContact::Clear { gap, exact: true }, true) => Some(gap),
            _ => None,
        };
        let Some(level) = gap(0.0) else {
            bad.push(format!("{name}: not told"));
            continue;
        };
        for t in [1e-12, 1e-11, 1e-10, 1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3] {
            if !gap(t).is_some_and(|g| (g - level).abs() <= 8.0 * t + 2.0 * GAP_EPS) {
                bad.push(format!("{name} at {t:e}: {:?} for {level}", gap(t)));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// -------------------------------------------------------------------------------------------------
// Parts rounded by the kernel, and other shapes against exact distances

/// The signed distance from (rho, z) to the rectangle [r0, r1] x [z0, z1] (negative inside).
fn rect_sd(rho: f64, z: f64, r0: f64, r1: f64, z0: f64, z1: f64) -> f64 {
    let (cx, cz, hx, hz) = (0.5 * (r0 + r1), 0.5 * (z0 + z1), 0.5 * (r1 - r0), 0.5 * (z1 - z0));
    let (qx, qz) = ((rho - cx).abs() - hx, (z - cz).abs() - hz);
    qx.max(0.0).det_hypot(qz.max(0.0)) + qx.max(qz).min(0.0)
}

/// The edge midpoints of the box of half-size `h` about the origin.
fn box_edges(h: f64) -> Vec<Vec3> {
    let mut mids = Vec::new();
    for (i, j) in [(0, 1), (0, 2), (1, 2)] {
        for s1 in [-h, h] {
            for s2 in [-h, h] {
                let mut p = [0.0; 3];
                p[i] = s1;
                p[j] = s2;
                mids.push(Vec3::new(p[0], p[1], p[2]));
            }
        }
    }
    mids
}

/// Ordinary parts rounded or chamfered with the kernel's own `fillet` and `chamfer` are read: the
/// seams of their tori come as splines and are read as the circles round the tube they are.
#[test]
fn kernel_fillets_and_chamfers_are_read() {
    let parts = [
        (
            "filleted cylinder",
            fillet(&cylinder(Vec3::ZERO, Vec3::Z, 8.0, 6.0).unwrap(), &[Vec3::new(8.0, 0.0, 0.0), Vec3::new(8.0, 0.0, 6.0)], 2.0).unwrap(),
        ),
        (
            "block with every edge filleted",
            fillet(&box_solid(Vec3::new(-5.0, -5.0, -5.0), Vec3::new(5.0, 5.0, 5.0)).unwrap(), &box_edges(5.0), 1.5).unwrap(),
        ),
        (
            "block with its vertical edges filleted",
            fillet(
                &box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 5.0)).unwrap(),
                &[Vec3::new(10.0, 10.0, 2.5), Vec3::new(-10.0, 10.0, 2.5), Vec3::new(10.0, -10.0, 2.5), Vec3::new(-10.0, -10.0, 2.5)],
                2.0,
            )
            .unwrap(),
        ),
        ("plate with a filleted hole rim", rim_plate()),
        ("chamfered pin", solidcraft_kernel::chamfer(&cylinder(Vec3::ZERO, Vec3::Z, 3.0, 10.0).unwrap(), &[Vec3::new(3.0, 0.0, 10.0)], 0.5).unwrap()),
        (
            "chamfered hole",
            solidcraft_kernel::chamfer(
                &cut(
                    &box_solid(Vec3::new(-20.0, -20.0, -5.0), Vec3::new(20.0, 20.0, 0.0)).unwrap(),
                    &cylinder(Vec3::new(0.0, 0.0, -6.0), Vec3::Z, 4.0, 7.0).unwrap(),
                ),
                &[Vec3::new(4.0, 0.0, 0.0)],
                1.0,
            )
            .unwrap(),
        ),
    ];
    let refused: Vec<&str> = parts.iter().filter(|(_, b)| curved(b).is_none()).map(|(n, _)| *n).collect();
    assert!(refused.is_empty(), "not read: {refused:?}");
}

/// A plate (40 x 40 x 5, top at z = 0) with a hole of radius 4 whose rim is rounded by 1 with the
/// kernel's fillet: a quarter of a ring (5, 1) about z at z = -1.
fn rim_plate() -> Body {
    let plate = cut(
        &box_solid(Vec3::new(-20.0, -20.0, -5.0), Vec3::new(20.0, 20.0, 0.0)).unwrap(),
        &cylinder(Vec3::new(0.0, 0.0, -6.0), Vec3::Z, 4.0, 7.0).unwrap(),
    );
    fillet(&plate, &[Vec3::new(4.0, 0.0, 0.0)], 1.0).unwrap()
}

/// A ball over the filleted rim of a hole, its centre on the hole's axis (the nearest points make a
/// circle on the round: true gap from the ring's core, hypot(5, h + 1) - 1 - 1.5) and off it
/// against the solids' intersection, the round's seam included.
#[test]
fn ball_on_a_filleted_rim() {
    let body = rim_plate();
    let plate = read(&body);
    let ball_body = sphere(Vec3::ZERO, 1.5).unwrap();
    let ball = read(&ball_body);
    let mut t = Tally::new();
    for h in [0.5, 1.0, 1.4, 1.6] {
        let truth = 5.0f64.det_hypot(h + 1.0) - 2.5;
        let (got, s) = timed(|| plate.contact(&IDENTITY, &ball, &shift(Vec3::new(0.0, 0.0, h)), TOUCH));
        t.add(&format!("ball on the axis at {h}"), got, truth, s);
    }
    let mut bad = t.report("ball over a filleted rim");
    let (mut n, mut compared) = (Numbers(0x51de_5eed), 0);
    for _ in 0..60 {
        let (a, r, h) = (n.next() * TAU, 0.6 + 0.5 * n.next(), 1.0 + 0.6 * n.next());
        let m = shift(Vec3::new(r * a.det_cos(), r * a.det_sin(), h));
        let got = plate.contact(&IDENTITY, &ball, &m, TOUCH);
        let Some(shared) = shares_volume(&body, &ball_body, &m) else { continue };
        compared += usize::from(got != CurvedContact::Undecided);
        match got {
            CurvedContact::Clear { .. } if shared => bad.push(format!("{m:?}: clear but shared, {got:?}")),
            CurvedContact::Overlap { .. } if !shared => bad.push(format!("{m:?}: overlap but none shared, {got:?}")),
            _ => {}
        }
    }
    assert!(compared > 0, "no placement was compared with the solids");
    bad.extend(wrong_signs(&body, &plate, 0x00f1_11e7));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A cylinder (radius 8, height 6) with both rims rounded by 2: made with the kernel's fillet,
/// turned from its section, and that cut to 270 degrees. Signed distances against the rounded
/// rectangle turned about the axis, and a ball of 0.7 placed about it.
#[test]
fn rounded_drums_against_their_section() {
    let (big, hgt, r) = (8.0, 6.0, 2.0);
    let filleted = fillet(&cylinder(Vec3::ZERO, Vec3::Z, big, hgt).unwrap(), &[Vec3::new(big, 0.0, 0.0), Vec3::new(big, 0.0, hgt)], r).unwrap();
    let drum = {
        let (c, a) = (big - r, hgt - r);
        let v = Vec2::new;
        let segs = vec![
            Seg2::Line { a: v(0.0, 0.0), b: v(c, 0.0) },
            Seg2::Arc { center: v(c, r), radius: r, start: -0.5 * PI, sweep: 0.5 * PI },
            Seg2::Line { a: v(big, r), b: v(big, a) },
            Seg2::Arc { center: v(c, a), radius: r, start: 0.0, sweep: 0.5 * PI },
            Seg2::Line { a: v(c, hgt), b: v(0.0, hgt) },
            Seg2::Line { a: v(0.0, hgt), b: v(0.0, 0.0) },
        ];
        let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        revolve_whole(&xz, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], Vec2::ZERO, Vec2::Y, TAU).unwrap().remove(0)
    };
    let sector = cut(&drum, &box_solid(Vec3::new(0.0, 0.0, -1.0), Vec3::new(big + 1.0, big + 1.0, hgt + 1.0)).unwrap());
    let sd = |p: Vec3| rect_sd(p.x.det_hypot(p.y), p.z, -big + r, big - r, r, hgt - r) - r;
    let ball = read(&sphere(Vec3::ZERO, 0.7).unwrap());
    let mut bad = Vec::new();
    for (name, body, lo) in [("drum by fillet", filleted, 0.0), ("drum", drum, 0.0), ("270 degree drum", sector, 0.5 * PI + 0.05)] {
        let part = read(&body);
        let hi = TAU - 0.05;
        let mut n = Numbers(0xfeed_beef_1234_5678);
        let (mut unsigned, mut t) = (0, Tally::new());
        for i in 0..1500 {
            let th = lo + (hi - lo) * n.next();
            let rho = match i % 4 {
                0 => big - r,
                1 => big,
                _ => n.next() * (big + 3.0),
            };
            let z = match i % 5 {
                0 => r,
                1 => hgt - r,
                2 => 0.0,
                _ => -2.0 + n.next() * (hgt + 4.0),
            };
            let p = Vec3::new(rho * th.det_cos(), rho * th.det_sin(), z);
            let truth = sd(p);
            // In the sector an inside point may be nearer a cut face: only its sign is checked.
            let cut_inside = lo > 0.0 && truth < 0.0;
            match part.signed_distance(p) {
                None => unsigned += 1,
                Some(d) => {
                    let ok = if cut_inside { d <= 0.0 && d >= truth - 1e-9 } else { (d - truth).abs() <= 1e-9 || truth.abs() < 1e-9 };
                    if !ok {
                        bad.push(format!("{name}: {p:?}: {d}, true {truth}"));
                    }
                }
            }
            if i % 2 == 0 && truth > -0.5 && truth < 2.5 && !(lo > 0.0 && truth < 0.7) {
                let tr = if truth < -0.7 { truth + 0.7 } else { truth - 0.7 };
                let (got, s) = timed(|| part.contact(&IDENTITY, &ball, &shift(p), TOUCH));
                t.add(&format!("{name}: ball at {p:?}"), got, tr, s);
            }
        }
        eprintln!("{name}: {unsigned} of 1500 points unsigned");
        bad.extend(t.report(&format!("{name} against a ball")));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A box (half-size 5) with every edge rounded by 1.5 with the kernel's fillet (its corners eighths
/// of balls bounded by three arcs): signed distances at random points and at points whose foot is
/// a tangent line or a junction, against the exact rounded box; a ball of 1 placed about it.
#[test]
fn rounded_box_against_the_exact_one() {
    let (h, r) = (5.0, 1.5);
    let part = read(&fillet(&box_solid(Vec3::new(-h, -h, -h), Vec3::new(h, h, h)).unwrap(), &box_edges(h), r).unwrap());
    let sd = |p: Vec3| {
        let q = Vec3::new(p.x.abs() - (h - r), p.y.abs() - (h - r), p.z.abs() - (h - r));
        Vec3::new(q.x.max(0.0), q.y.max(0.0), q.z.max(0.0)).len() + q.x.max(q.y).max(q.z).min(0.0) - r
    };
    let k = h - r;
    let mut n = Numbers(0x1234_5678_9abc_def1);
    let pick = |n: &mut Numbers| -> Vec3 {
        let mut one = || {
            let u = n.next();
            let s = if n.next() < 0.5 { -1.0 } else { 1.0 };
            if u < 0.3 {
                s * k
            } else if u < 0.4 {
                s * h
            } else if u < 0.5 {
                s * (k + 1e-9)
            } else {
                (n.next() - 0.5) * 2.0 * (h + 3.0)
            }
        };
        Vec3::new(one(), one(), one())
    };
    let (mut bad, mut unsigned) = (Vec::new(), 0);
    for _ in 0..2000 {
        let p = pick(&mut n);
        let truth = sd(p);
        match part.signed_distance(p) {
            None => unsigned += 1,
            Some(d) if (d - truth).abs() > 1e-9 && truth.abs() >= 1e-9 => bad.push(format!("{p:?}: {d}, true {truth}")),
            Some(_) => {}
        }
    }
    eprintln!("rounded box: {unsigned} of 2000 points unsigned");
    let ball = read(&sphere(Vec3::ZERO, 1.0).unwrap());
    let mut t = Tally::new();
    for i in 0..600 {
        let c = pick(&mut n);
        let s0 = sd(c);
        if s0.abs() > 3.0 {
            continue;
        }
        let truth = if s0 < -1.0 { s0 + 1.0 } else { s0 - 1.0 };
        let (got, s) = timed(|| part.contact(&IDENTITY, &ball, &shift(c), TOUCH));
        t.add(&format!("ball #{i} at {c:?}"), got, truth, s);
    }
    bad.extend(t.report("rounded box against a ball"));
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A washer (outer radius 10, hole 4, thick 3): flat faces with a hole; it cut to 270 degrees
/// (arcs over half a turn); and both scaled to a part 0.01 mm across. A ball placed over the kept
/// sector, its gap from the rectangle turned about the axis.
#[test]
fn washers_whole_cut_and_tiny() {
    let mut bad = Vec::new();
    for scale in [1.0, 5e-4] {
        let (ro, ri, th, br) = (10.0 * scale, 4.0 * scale, 3.0 * scale, scale);
        let washer =
            cut(&cylinder(Vec3::ZERO, Vec3::Z, ro, th).unwrap(), &cylinder(Vec3::new(0.0, 0.0, -scale), Vec3::Z, ri, th + 2.0 * scale).unwrap());
        let sector = cut(&washer, &box_solid(Vec3::new(0.0, 0.0, -scale), Vec3::new(ro + scale, ro + scale, th + scale)).unwrap());
        let ball = read(&sphere(Vec3::ZERO, br).unwrap());
        for (name, body, lo) in [("washer", washer, 0.0), ("270 degree washer", sector, 0.5 * PI + 0.02)] {
            let part = read(&body);
            let mut t = Tally::new();
            let mut n = Numbers(0x00ab_cdef_0123_4567);
            for i in 0..600 {
                let a = lo + (TAU - 0.02 - lo) * n.next();
                let near = [1e-9, 1e-6, 1e-3, 0.3][i % 4];
                let rho = match i % 6 {
                    0 => 0.0,
                    1 => ri - br - scale * near,
                    2 => ro + br + scale * near,
                    3 => ri + n.next() * (ro - ri),
                    _ => n.next() * (ro + 3.0 * br),
                };
                let z = match i % 5 {
                    0 => th + br + scale * near,
                    1 => -br - scale * 1e-3,
                    _ => (n.next() - 0.5) * (th + 6.0 * br) + 0.5 * th,
                };
                let c = Vec3::new(rho * a.det_cos(), rho * a.det_sin(), z);
                let sd = rect_sd(rho, z, ri, ro, 0.0, th);
                if lo > 0.0 && sd < br {
                    continue;
                }
                let truth = if sd < -br { sd + br } else { sd - br };
                // A tiny part's touch band is wide against it: undecided is right well past it.
                if scale < 1.0 && truth.abs() <= 1e3 * TOUCH * scale {
                    continue;
                }
                let (got, s) = timed(|| part.contact(&IDENTITY, &ball, &shift(c), TOUCH));
                t.add(&format!("{name} x{scale}: ball at {c:?}"), got, truth, s);
            }
            bad.extend(t.report(&format!("{name} x{scale} against a ball")));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Two rings with parallel axes, unequal, the second moved sideways by d and up by h: the true gap
/// from the cores (the least distance between two circles in parallel planes, swept and refined),
/// less both tubes.
#[test]
fn rings_side_by_side_against_their_cores() {
    let mut t = Tally::new();
    let cases: [(f64, f64, f64, f64); 6] =
        [(10.0, 2.0, 6.0, 1.5), (10.0, 2.0, 10.0, 2.0), (8.0, 1.0, 5.0, 1.0), (10.0, 2.0, 4.0, 1.0), (6.0, 1.5, 9.0, 1.0), (12.0, 3.0, 5.0, 0.5)];
    for (b1, s1, b2, s2) in cases {
        let ra = read(&torus(Vec3::ZERO, b1, s1).unwrap());
        let rb = read(&torus(Vec3::ZERO, b2, s2).unwrap());
        for d in [0.0, 0.5, (b1 - b2).abs(), (b1 - b2).abs() + 1e-6, b1 + b2 - 1e-6, b1 + b2, b1 + b2 + 1e-6, 0.7 * (b1 + b2), 1.3 * (b1 + b2)] {
            for h in [0.0, 0.5 * (s1 + s2), s1 + s2 + 0.01, s1 + s2 + 1e-4, 2.0 * (s1 + s2), -(s1 + s2) - 0.3] {
                let core = |u: f64| ((d + b2 * u.det_cos()).det_hypot(b2 * u.det_sin()) - b1).det_hypot(h);
                let truth = least(core, -PI, PI) - s1 - s2;
                // Equal rings on one another share their whole surface: undecided is right there.
                if truth.abs() < 1e-3 || (b1 == b2 && s1 == s2 && d < 1e-3 && h == 0.0) {
                    continue;
                }
                let (got, s) = timed(|| ra.contact(&IDENTITY, &rb, &shift(Vec3::new(d, 0.0, h)), TOUCH));
                t.add(&format!("rings ({b1},{s1}) and ({b2},{s2}) at d {d}, h {h}"), got, truth, s);
            }
        }
    }
    let bad = t.report("rings side by side");
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A long rod (radius 1.5) about a ring (10, 2) at random angles and places, measured from either
/// part: the true gap is the least distance from the ring's core circle to the rod's axis less both
/// radii (the rod is long enough that its ends are never the nearest).
#[test]
fn rods_by_rings_at_any_angle() {
    let rod = read(&cylinder(Vec3::new(0.0, 0.0, -100.0), Vec3::Z, 1.5, 200.0).unwrap());
    let ring = read(&torus(Vec3::ZERO, 10.0, 2.0).unwrap());
    let mut n = Numbers(0x2b1d_70c5_0000_0001);
    let mut t = Tally::new();
    for i in 0..400 {
        let d = loop {
            let v = Vec3::new(n.next() - 0.5, n.next() - 0.5, n.next() - 0.5);
            if let Some(u) = v.normalized() {
                break u;
            }
        };
        // Some nearly along the ring's axis, through its hole.
        let d = if i % 4 == 0 { (Vec3::Z + d * (1e-3 * n.next())).normalized().unwrap() } else { d };
        let c = Vec3::new((n.next() - 0.5) * 28.0, (n.next() - 0.5) * 28.0, (n.next() - 0.5) * 12.0);
        let x = d.any_perp();
        let m = frame(x, d.cross(x), d, c);
        let core = |u: f64| (Vec3::new(10.0 * u.det_cos(), 10.0 * u.det_sin(), 0.0) - c).cross(d).len();
        let truth = least(core, -PI, PI) - 3.5;
        if truth.abs() < 1e-3 {
            continue;
        }
        let (got, s) = timed(|| ring.contact(&IDENTITY, &rod, &m, TOUCH));
        t.add(&format!("#{i}: rod placed {m:?}, from the ring"), got, truth, s);
        let (got, s) = timed(|| rod.contact(&m, &ring, &IDENTITY, TOUCH));
        t.add(&format!("#{i}: rod placed {m:?}, from the rod"), got, truth, s);
    }
    let mut bad = t.report("rods by rings");
    if t.inexact > 0 {
        bad.push(format!("{} inexact", t.inexact));
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
