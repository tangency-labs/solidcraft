//! The loads on a body at one instant against hand-worked numbers: the cut of a hanging mass, of
//! a uniformly turning arm and of anisotropic bodies, wrenches moved between points, frames and
//! springs, and bolt groups (moved here with the mechanics from `motion.load_case`, #24244).

use crate::Vec3;

use crate::Mat3;
use crate::loads::*;

const G: f64 = 9806.65;

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn vec_close(a: Vec3, b: Vec3, tol: f64) -> bool {
    close(a.x, b.x, tol) && close(a.y, b.y, tol) && close(a.z, b.z, tol)
}

fn down() -> Vec3 {
    Vec3::new(0.0, 0.0, -G)
}

fn at_rest() -> Motion {
    Motion { acceleration: Vec3::ZERO, omega: Vec3::ZERO, alpha: Vec3::ZERO }
}

fn body(mass: f64, center: Vec3, principal: [f64; 3]) -> Body {
    Body { mass, center, inertia: Mat3::diagonal(Vec3::new(principal[0], principal[1], principal[2])) }
}

// ---- Wrenches and cuts ----

#[test]
fn a_hanging_mass_is_held_by_its_weight() {
    // 2 kg at rest under gravity, nothing else on it: the cut holds m·g up (mN: kg·mm/s²).
    let b = body(2.0, Vec3::new(0.0, 0.0, -50.0), [1.0, 1.0, 1.0]);
    let cut = cut_wrench(&b, &at_rest(), down(), &[]);
    assert!(vec_close(cut.force, Vec3::new(0.0, 0.0, 2.0 * G), 1e-9), "{cut:?}");
    assert!(vec_close(cut.moment, Vec3::ZERO, 1e-9), "{cut:?}");
    // 19.6133 N.
    assert!(close(cut.force.z * 1e-3, 19.6133, 1e-9));
    // Another load of 5 N down on it adds to what the cut holds; one of 5 N up lessens it.
    let load = Wrench::force_at(b.center, Vec3::new(0.0, 0.0, -5000.0));
    assert!(close(cut_wrench(&b, &at_rest(), down(), &[load]).force.z, 2.0 * G + 5000.0, 1e-9));
    let lift = Wrench::force_at(b.center, Vec3::new(0.0, 0.0, 5000.0));
    assert!(close(cut_wrench(&b, &at_rest(), down(), &[lift]).force.z, 2.0 * G - 5000.0, 1e-9));
}

#[test]
fn a_load_off_the_centre_puts_its_moment_on_the_cut() {
    // 1 kg, a 1 N (1000 mN) downward load 10 mm to the side of the centre: its moment about the centre
    // is (10, 0, 0) × (0, 0, −1000) = (0, 10000, 0), so the cut gives (0, −10000, 0).
    let b = body(1.0, Vec3::ZERO, [1.0, 1.0, 1.0]);
    let load = Wrench::force_at(Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -1000.0));
    let cut = cut_wrench(&b, &at_rest(), Vec3::ZERO, &[load]);
    assert!(vec_close(cut.force, Vec3::new(0.0, 0.0, 1000.0), 1e-9), "{cut:?}");
    assert!(vec_close(cut.moment, Vec3::new(0.0, -10000.0, 0.0), 1e-9), "{cut:?}");
    // A couple applied to the body acts at any point: it is taken off the cut whole.
    let couple = Wrench::new(Vec3::new(3.0, 4.0, 5.0), Vec3::ZERO, Vec3::new(0.0, 0.0, 70.0));
    let cut = cut_wrench(&b, &at_rest(), Vec3::ZERO, &[couple]);
    assert!(vec_close(cut.moment, Vec3::new(0.0, 0.0, -70.0), 1e-9), "{cut:?}");
}

#[test]
fn an_arm_turning_uniformly_is_held_by_a_centripetal_force() {
    // 1 kg centred 100 mm from a vertical axis, turning at 10 rad/s, no gravity: its centre
    // accelerates at ω²·r = 10000 mm/s² towards the axis, so the cut gives 10000 mN (10 N) towards it.
    let omega = Vec3::new(0.0, 0.0, 10.0);
    let a = point_acceleration(Vec3::ZERO, omega, Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0));
    assert!(vec_close(a, Vec3::new(-10000.0, 0.0, 0.0), 1e-9), "{a:?}");
    let b = body(1.0, Vec3::new(100.0, 0.0, 0.0), [1.0, 1.0, 1.0]);
    let cut = cut_wrench(&b, &Motion { acceleration: a, omega, alpha: Vec3::ZERO }, Vec3::ZERO, &[]);
    assert!(vec_close(cut.force, Vec3::new(-10000.0, 0.0, 0.0), 1e-9), "{cut:?}");
    assert!(vec_close(cut.moment, Vec3::ZERO, 1e-9), "{cut:?}");
    // Referred to a point 50 mm to the side of the centre, the same force has a moment
    // (100, −50, 0) × (−10000, 0, 0) = (0, 0, −500000) mN·mm.
    let at_cut = cut.at(Vec3::new(0.0, 50.0, 0.0));
    assert!(vec_close(at_cut.force, cut.force, 1e-9));
    assert!(vec_close(at_cut.moment, Vec3::new(0.0, 0.0, -500000.0), 1e-6), "{at_cut:?}");
    // The opposite wrench, the one the far side feels, is its negative.
    let back = at_cut.negated();
    assert!(vec_close(back.force, Vec3::new(10000.0, 0.0, 0.0), 1e-9) && vec_close(back.moment, Vec3::new(0.0, 0.0, 500000.0), 1e-6));
}

#[test]
fn an_unbalanced_body_adds_its_gyroscopic_and_angular_acceleration_terms() {
    // I = diag(1, 2, 3) kg·mm², ω = (2, 2, 0): I ω = (2, 4, 0) and ω × Iω = (0, 0, 2·4 − 2·2) = (0, 0, 4).
    let b = body(1.0, Vec3::ZERO, [1.0, 2.0, 3.0]);
    let spinning = Motion { acceleration: Vec3::ZERO, omega: Vec3::new(2.0, 2.0, 0.0), alpha: Vec3::ZERO };
    let cut = cut_wrench(&b, &spinning, Vec3::ZERO, &[]);
    assert!(vec_close(cut.moment, Vec3::new(0.0, 0.0, 4.0), 1e-12), "{cut:?}");
    // α = (1, 1, 1) adds I α = (1, 2, 3).
    let speeding = Motion { alpha: Vec3::new(1.0, 1.0, 1.0), ..spinning };
    let cut = cut_wrench(&b, &speeding, Vec3::ZERO, &[]);
    assert!(vec_close(cut.moment, Vec3::new(1.0, 2.0, 7.0), 1e-12), "{cut:?}");
}

#[test]
fn a_point_of_a_turning_body_accelerates_by_the_three_terms() {
    // Reference at 5 m/s² along x; α = (0, 0, 2), ω = (0, 0, 3), r = (4, 0, 0):
    // α × r = (0, 8, 0), ω × (ω × r) = (−36, 0, 0).
    let a = point_acceleration(Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 0.0, 2.0), Vec3::new(4.0, 0.0, 0.0));
    assert!(vec_close(a, Vec3::new(-31.0, 8.0, 0.0), 1e-12), "{a:?}");
}

#[test]
fn wrenches_move_between_points_and_add_up() {
    // A force (0, 0, 10) at (1, 0, 0) is, at the origin, the same force with a moment (1, 0, 0) × (0, 0, 10) = (0, −10, 0).
    let w = Wrench::force_at(Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 10.0));
    let at_origin = w.at(Vec3::ZERO);
    assert!(vec_close(at_origin.moment, Vec3::new(0.0, -10.0, 0.0), 1e-12), "{at_origin:?}");
    // And back again.
    assert!(vec_close(at_origin.at(w.point).moment, Vec3::ZERO, 1e-12));
    // Two equal and opposite forces 2 apart along x make a couple (2, 0, 0) × (0, 0, 10) = (0, −20, 0).
    let pair = Wrench::force_at(Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 10.0)).plus(Wrench::force_at(Vec3::ZERO, Vec3::new(0.0, 0.0, -10.0)));
    assert!(vec_close(pair.force, Vec3::ZERO, 1e-12) && vec_close(pair.moment, Vec3::new(0.0, -20.0, 0.0), 1e-12), "{pair:?}");
}

// ---- Points, frames and springs ----

#[test]
fn a_point_of_a_turning_body_moves_with_it() {
    // v = (1, 0, 0), ω = (0, 0, 2), r = (0, 3, 0): ω × r = (−6, 0, 0).
    let v = point_velocity(Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 3.0, 0.0));
    assert!(vec_close(v, Vec3::new(-5.0, 0.0, 0.0), 1e-12), "{v:?}");
    // The moment to turn it: I = diag(1, 2, 3), ω = (2, 2, 0), α = (1, 1, 1): I α + ω × I ω = (1, 2, 7).
    let m = euler_moment(&Mat3::diagonal(Vec3::new(1.0, 2.0, 3.0)), Vec3::new(2.0, 2.0, 0.0), Vec3::new(1.0, 1.0, 1.0));
    assert!(vec_close(m, Vec3::new(1.0, 2.0, 7.0), 1e-12), "{m:?}");
}

#[test]
fn a_frame_is_made_square_from_its_z_and_x() {
    // z along (0, 0, 2) and an x leaning toward z: x is made square to z, y = z × x.
    let Some([x, y, z]) = orthonormal(Vec3::new(0.0, 0.0, 2.0), Vec3::new(3.0, 0.0, 4.0)) else { panic!("no frame") };
    assert!(vec_close(x, Vec3::X, 1e-12) && vec_close(y, Vec3::Y, 1e-12) && vec_close(z, Vec3::Z, 1e-12), "{x:?} {y:?} {z:?}");
    assert!(orthonormal(Vec3::ZERO, Vec3::X).is_none() && orthonormal(Vec3::Z, Vec3::new(0.0, 0.0, 5.0)).is_none());
    // A vector's components along the frame, and unit vectors.
    assert_eq!(components(Vec3::new(1.0, 2.0, 3.0), [Vec3::Y, Vec3::Z, Vec3::X]), [2.0, 3.0, 1.0]);
    assert!(vec_close(unit(Vec3::new(0.0, 3.0, 4.0)), Vec3::new(0.0, 0.6, 0.8), 1e-12));
    assert_eq!(unit(Vec3::ZERO), Vec3::ZERO);
}

#[test]
fn a_springs_line_runs_from_its_first_point_to_its_second() {
    // 50 mm along x, the second end moving away at 2 mm/s and sideways: it stretches at 2 mm/s.
    let Some((n, len, rate)) = spring_line(Vec3::ZERO, Vec3::new(50.0, 0.0, 0.0), Vec3::ZERO, Vec3::new(2.0, 7.0, 0.0)) else { panic!("no line") };
    assert!(vec_close(n, Vec3::X, 1e-12) && close(len, 50.0, 1e-12) && close(rate, 2.0, 1e-12));
    assert!(spring_line(Vec3::X, Vec3::X, Vec3::ZERO, Vec3::ZERO).is_none());
}

// ---- Bolt groups ----

/// The four corners of a 100 × 100 mm square about the interface's origin.
const SQUARE: [[f64; 2]; 4] = [[50.0, 50.0], [-50.0, 50.0], [-50.0, -50.0], [50.0, -50.0]];

fn all_close(got: &[f64], want: &[f64]) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(a, b)| close(*a, *b, 1e-9 * (1.0 + b.abs())))
}

#[test]
fn a_symmetric_bolt_group_shares_a_pull_equally() {
    let split = distribute(&SQUARE, [0.0, 0.0, 4000.0], [0.0; 3]);
    assert!(all_close(&split.axial, &[1000.0; 4]), "{split:?}");
    assert!(split.shear.iter().all(|s| s == &[0.0, 0.0]));
    assert!(split.bending_carried && split.torsion_carried);
    // A shear of 400 N along x: 100 N on each.
    let split = distribute(&SQUARE, [400.0, -200.0, 0.0], [0.0; 3]);
    assert!(split.shear.iter().all(|s| close(s[0], 100.0, 1e-9) && close(s[1], -50.0, 1e-9)), "{split:?}");
}

#[test]
fn a_symmetric_bolt_group_carries_bending_by_m_y_over_sum_y_squared() {
    // About x: M = 400 N·m = 400000 N·mm, Σy² = 4·50² = 10000, so 40 N per mm: ±2000 N at y = ±50.
    let split = distribute(&SQUARE, [0.0; 3], [400_000.0, 0.0, 0.0]);
    assert!(all_close(&split.axial, &[2000.0, 2000.0, -2000.0, -2000.0]), "{split:?}");
    // About y the pull follows −x: the moment (0, M, 0) lifts the bolts at x = −50.
    let split = distribute(&SQUARE, [0.0; 3], [0.0, 400_000.0, 0.0]);
    assert!(all_close(&split.axial, &[-2000.0, 2000.0, 2000.0, -2000.0]), "{split:?}");
    // The bolt forces give back the moment: Σ y·N = Mx and −Σ x·N = My.
    let mx: f64 = SQUARE.iter().zip(&split.axial).map(|(p, n)| p[1] * n).sum();
    let my: f64 = SQUARE.iter().zip(&split.axial).map(|(p, n)| -p[0] * n).sum();
    assert!(close(mx, 0.0, 1e-6) && close(my, 400_000.0, 1e-6), "{mx} {my}");
}

#[test]
fn a_symmetric_bolt_group_carries_torsion_by_t_r_over_sum_r_squared() {
    // T = 100 N·m = 100000 N·mm, Σr² = 4·5000 = 20000: 5 N per mm of radius, 353.55 N at 70.71 mm,
    // along the perpendicular (−y, x) of each radius.
    let split = distribute(&SQUARE, [0.0; 3], [0.0, 0.0, 100_000.0]);
    let want: Vec<[f64; 2]> = SQUARE.iter().map(|p| [-5.0 * p[1], 5.0 * p[0]]).collect();
    for (got, want) in split.shear.iter().zip(&want) {
        assert!(close(got[0], want[0], 1e-9) && close(got[1], want[1], 1e-9), "{split:?}");
    }
    assert!(close(shear_size(split.shear[0]), 353.5533905932738, 1e-9));
    // The shears give back the torque.
    let t: f64 = SQUARE.iter().zip(&split.shear).map(|(p, s)| p[0] * s[1] - p[1] * s[0]).sum();
    assert!(close(t, 100_000.0, 1e-6), "{t}");
    assert!(split.axial.iter().all(|n| n.abs() < 1e-12));
}

#[test]
fn a_wrench_off_the_group_centroid_is_moved_to_it_first() {
    // The same square 100 mm along x: a 4000 N pull at the origin is 4000 N and a moment 400000 N·mm
    // about the centroid, so the bolts at x = 150 carry −1000 N and those at x = 50 carry 3000 N.
    let moved: Vec<[f64; 2]> = SQUARE.iter().map(|p| [p[0] + 100.0, p[1]]).collect();
    let split = distribute(&moved, [0.0, 0.0, 4000.0], [0.0; 3]);
    assert!(all_close(&split.axial, &[-1000.0, 3000.0, 3000.0, -1000.0]), "{split:?}");
    // The total is the pull and the moment about the origin is zero.
    assert!(close(split.axial.iter().sum::<f64>(), 4000.0, 1e-9));
    let my: f64 = moved.iter().zip(&split.axial).map(|(p, n)| -p[0] * n).sum();
    assert!(close(my, 0.0, 1e-6), "{my}");
}

#[test]
fn a_line_of_bolts_cannot_carry_bending_about_the_line_and_one_bolt_no_torsion() {
    let line = [[-50.0, 0.0], [0.0, 0.0], [50.0, 0.0]];
    // About y, across the line: carried, 50000 N·mm over Σx² = 5000 is 10 N per mm.
    let split = distribute(&line, [0.0, 0.0, 0.0], [0.0, 50_000.0, 0.0]);
    assert!(all_close(&split.axial, &[500.0, 0.0, -500.0]), "{split:?}");
    assert!(split.bending_carried);
    // About x, along the line: nothing resists it.
    let split = distribute(&line, [0.0, 0.0, 300.0], [1000.0, 0.0, 0.0]);
    assert!(!split.bending_carried, "{split:?}");
    assert!(all_close(&split.axial, &[100.0; 3]));
    let one = distribute(&[[10.0, 20.0]], [30.0, 40.0, 50.0], [0.0, 0.0, 1000.0]);
    assert_eq!(one.shear, vec![[30.0, 40.0]]);
    assert!(!one.torsion_carried && !one.bending_carried);
    assert_eq!(one.axial, vec![50.0]);
    // No bolt, no forces.
    let none = distribute(&[], [1.0; 3], [1.0; 3]);
    assert!(none.axial.is_empty() && none.shear.is_empty());
    // An unsymmetric group (an L of three) keeps Σ N = F_z and the moments it was given.
    let l = [[0.0, 0.0], [100.0, 0.0], [0.0, 100.0]];
    let split = distribute(&l, [0.0, 0.0, 900.0], [60_000.0, -30_000.0, 0.0]);
    assert!(split.bending_carried);
    let (mut n, mut mx, mut my) = (0.0, 0.0, 0.0);
    for (p, a) in l.iter().zip(&split.axial) {
        n += a;
        mx += p[1] * a;
        my += -p[0] * a;
    }
    assert!(close(n, 900.0, 1e-9) && close(mx, 60_000.0, 1e-6) && close(my, -30_000.0, 1e-6), "{n} {mx} {my}");
}

/// Three bolts projected onto the same point, (0.1, 0.7) mm: they have no spread, so they cannot
/// carry a torsion. The mean of 0.1 + 0.1 + 0.1 over three is not 0.1 in floating point (it is
/// 0.10000000000000002), which left the bolts a spread of 10⁻¹⁷ mm and a torsion that was
/// carried; as offsets from the first bolt the spread is exactly zero. The pull and the shear
/// are shared in three: 90/3 = 30 N, (30, 60)/3 = (10, 20) N.
#[test]
fn bolts_that_coincide_cannot_carry_torsion_whatever_the_rounding_of_their_mean() {
    let same = [[0.1, 0.7]; 3];
    let split = distribute(&same, [30.0, 60.0, 90.0], [0.0, 0.0, 1000.0]);
    assert!(!split.torsion_carried, "{split:?}");
    assert!(all_close(&split.axial, &[30.0; 3]), "{split:?}");
    assert_eq!(split.shear, vec![[10.0, 20.0]; 3]);
}

/// Bolts 10⁻¹² mm from one another (what projecting one point twice leaves) have a spread of 10⁻²⁴
/// mm², far under the floor `(1e-9 mm)²` per bolt: they carry no torsion and the shear is shared
/// in three, (30, 60)/3 = (10, 20) N, with no twist added. No pull and no bending is put on them:
/// a bending moment would meet the same null direction and is not what this tests.
#[test]
fn bolts_a_hair_apart_cannot_carry_torsion() {
    let hair = [[0.1, 0.7], [0.1 + 1e-12, 0.7], [0.1, 0.7 - 1e-12]];
    let split = distribute(&hair, [30.0, 60.0, 0.0], [0.0, 0.0, 1000.0]);
    assert!(!split.torsion_carried, "{split:?}");
    for s in &split.shear {
        assert!(close(s[0], 10.0, 1e-9) && close(s[1], 20.0, 1e-9), "{split:?}");
    }
    // Far apart (1 mm) the same moment is carried: T/Σr² twist, so the shears differ.
    let apart = [[0.1, 0.7], [1.1, 0.7], [0.1, 1.7]];
    assert!(distribute(&apart, [30.0, 60.0, 0.0], [0.0, 0.0, 1000.0]).torsion_carried);
}
