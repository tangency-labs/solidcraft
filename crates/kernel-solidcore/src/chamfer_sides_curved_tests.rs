//! Two-distance and distance-angle chamfers of curved edges: a circular rim between a planar
//! face and a cylinder or cone, convex (a cylinder's top) and concave (a boss's foot), and a
//! hole's rim. Each chamfer's cross-section is a triangle revolved about the axis, so its volume
//! is the triangle's area times the path of its centroid (Pappus).

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::Seg2Geom;

use crate::build::{box_solid, extrude};
use crate::extrude_tapered;
use crate::{Body, BoolOp, ChamferSide, boolean, chamfer, chamfer_sides};

const TOL: f64 = 1e-3;

fn volume(b: &Body) -> f64 {
    b.volume_at(TOL).unwrap()
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// A cylinder of radius 10 and height 20 standing on XY, its seam at `seam`.
fn cylinder(seam: f64) -> Body {
    let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, 10.0, seam), holes: vec![] };
    extrude(&Plane::XY, &[region], 0.0, 20.0).unwrap().pop().unwrap()
}

/// The volume of the ring swept by the triangle `(r, z)` corners about the Z axis.
fn ring(t: [(f64, f64); 3]) -> f64 {
    let [(r0, z0), (r1, z1), (r2, z2)] = t;
    let area = 0.5 * ((r1 - r0) * (z2 - z0) - (r2 - r0) * (z1 - z0)).abs();
    2.0 * PI * (r0 + r1 + r2) / 3.0 * area
}

fn sound(b: &Body) {
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    assert_eq!(b.lumps().unwrap().len(), 1);
}

const RIM: Vec3 = Vec3 { x: 10.0, y: 0.0, z: 20.0 };

#[test]
fn cylinder_rim_by_two_distances() {
    for seam in [0.0, crate::build::SEAM_ANGLE] {
        let c = cylinder(seam);
        let base = volume(&c);
        // 2 across the top (the face facing up), 3 down the wall.
        let out = chamfer_sides(&c, &[RIM], 2.0, ChamferSide::Distance(3.0), false).unwrap();
        sound(&out);
        let removed = ring([(10.0, 20.0), (8.0, 20.0), (10.0, 17.0)]);
        assert!((removed - 56.0 * PI).abs() < 1e-9);
        assert!(rel(volume(&out), base - removed) < 1e-5, "seam {seam}: {} vs {}", volume(&out), base - removed);
        // Cone faces in place of the rim, as the equal chamfer's.
        assert_eq!(out.face_count(), chamfer(&c, &[RIM], 2.0).unwrap().face_count());
    }
}

#[test]
fn cylinder_rim_by_distance_and_angle() {
    let c = cylinder(0.0);
    let base = volume(&c);
    // 2 across the top at 30° from it: down the wall 2·tan 30° (the faces are square).
    let out = chamfer_sides(&c, &[RIM], 2.0, ChamferSide::Angle(30f64.to_radians()), false).unwrap();
    sound(&out);
    let d2 = 2.0 * 30f64.to_radians().det_tan();
    let expected = base - ring([(10.0, 20.0), (8.0, 20.0), (10.0, 20.0 - d2)]);
    assert!(rel(volume(&out), expected) < 1e-5, "{} vs {expected}", volume(&out));
}

#[test]
fn cylinder_rim_flipped() {
    let c = cylinder(0.0);
    let base = volume(&c);
    // Flipped: the wall is the first face, 2 down it and 3 across the top.
    let out = chamfer_sides(&c, &[RIM], 2.0, ChamferSide::Distance(3.0), true).unwrap();
    sound(&out);
    let expected = base - ring([(10.0, 20.0), (7.0, 20.0), (10.0, 18.0)]);
    assert!((base - expected - 54.0 * PI).abs() < 1e-9);
    assert!(rel(volume(&out), expected) < 1e-5, "{} vs {expected}", volume(&out));
    // At 60° from the wall: across the top 2·tan 60°.
    let out = chamfer_sides(&c, &[RIM], 2.0, ChamferSide::Angle(60f64.to_radians()), true).unwrap();
    let d2 = 2.0 * 60f64.to_radians().det_tan();
    let expected = base - ring([(10.0, 20.0), (10.0 - d2, 20.0), (10.0, 18.0)]);
    assert!(rel(volume(&out), expected) < 1e-5, "{} vs {expected}", volume(&out));
}

/// The bottom rim, as a box's bottom edge: the bottom faces down, so the wall is the first face.
#[test]
fn cylinder_bottom_rim_takes_the_wall_first() {
    let c = cylinder(0.0);
    let base = volume(&c);
    let out = chamfer_sides(&c, &[Vec3::new(10.0, 0.0, 0.0)], 2.0, ChamferSide::Distance(3.0), false).unwrap();
    sound(&out);
    let expected = base - ring([(10.0, 0.0), (7.0, 0.0), (10.0, 2.0)]);
    assert!(rel(volume(&out), expected) < 1e-5, "{} vs {expected}", volume(&out));
}

#[test]
fn equal_distances_are_unchanged() {
    let c = cylinder(0.0);
    let base = volume(&c);
    let equal = chamfer(&c, &[RIM], 2.0).unwrap();
    let expected = base - ring([(10.0, 20.0), (8.0, 20.0), (10.0, 18.0)]);
    assert!(rel(volume(&equal), expected) < 1e-5, "{} vs {expected}", volume(&equal));
    // Two equal distances, and 45° on square faces, are the same chamfer.
    for side in [ChamferSide::Distance(2.0), ChamferSide::Angle(PI / 4.0)] {
        let out = chamfer_sides(&c, &[RIM], 2.0, side, false).unwrap();
        assert!(rel(volume(&out), volume(&equal)) < 1e-7, "{side:?}: {} vs {}", volume(&out), volume(&equal));
        assert_eq!(out.face_count(), equal.face_count());
    }
}

/// A 40 × 40 × 10 plate with a hole of radius 5 through it at (20, 20).
fn holed_plate() -> Body {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 10.0)).unwrap();
    let hole = crate::build::cylinder(Vec3::new(20.0, 20.0, -5.0), Vec3::Z, 5.0, 20.0).unwrap();
    boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap()
}

/// What a chamfer `d` takes off the rim of a ball's pocket of radius `r` centred in a plate's
/// top, `gap` from the plate's side. At the depth `z` the chamfer's cone has the radius `r + d`
/// on the top falling to `r cos(t)` at `r sin(t)`, the chord `d` from the rim round the ball
/// (`t = 2 asin(d / 2r)`), and the ball `sqrt(r² − z²)`: their discs, both cut off at the side,
/// summed over the depth by Simpson's rule.
fn open_pocket_chamfer(r: f64, gap: f64, d: f64) -> f64 {
    let disc = |rho: f64| {
        let past = if rho > gap { rho * rho * (gap / rho).det_acos() - gap * (rho * rho - gap * gap).sqrt() } else { 0.0 };
        std::f64::consts::PI * rho * rho - past
    };
    let (sin, cos) = (2.0 * (d / (2.0 * r)).det_asin()).det_sin_cos();
    let n = 20_000;
    let step = r * sin / f64::from(n);
    (0..=n)
        .map(|i| {
            let weight = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            let z = step * f64::from(i);
            let cone = r + d + (r * cos - r - d) * z / (r * sin);
            weight * step / 3.0 * (disc(cone) - disc((r * r - z * z).sqrt()))
        })
        .sum()
}

/// #32021: the rim of a ball's pocket that opens through a plate's side, chamfered at sizes
/// whose edge on the ball still ends on the side. Sizes scattered between ones that build were
/// refused as "not a closed solid".
#[test]
fn a_chamfer_of_a_ball_pocket_open_at_a_plate_s_side_builds_at_every_size() {
    let configs: [(f64, f64, &[f64]); 4] = [
        (5.0, 4.0, &[2.3, 2.5, 2.75]),
        (7.5, 6.5, &[1.9, 2.2, 2.3, 2.5, 2.6, 2.8, 2.9, 3.0]),
        (8.0, 7.0, &[2.0, 3.0]),
        (10.0, 8.0, &[3.6, 4.0, 4.1, 4.2, 4.5, 4.6, 4.7, 4.9, 5.0, 5.1, 5.3, 5.5]),
    ];
    let sides = [(1.0_f64, 0.0_f64), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];
    let plate = box_solid(Vec3::new(-30.0, -20.0, 0.0), Vec3::new(30.0, 20.0, 20.0)).unwrap();
    // Precompute Simpson integral once per (r, gap, d) instead of repeating it 4x across sides.
    let expected_removed: Vec<Vec<f64>> =
        configs.iter().map(|&(r, gap, sizes)| sizes.iter().map(|&d| open_pocket_chamfer(r, gap, d)).collect()).collect();

    struct PocketBase {
        cfg_idx: usize,
        x: f64,
        y: f64,
        pocketed: Body,
        rim: Vec<Vec3>,
        faces: usize,
        before: f64,
    }
    let pocket_specs: Vec<(usize, f64, f64)> = (0..configs.len()).flat_map(|ci| sides.into_iter().map(move |(x, y)| (ci, x, y))).collect();
    let pocket_slots: Vec<std::sync::Mutex<Option<PocketBase>>> = (0..pocket_specs.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(cfg_idx, x, y)) = pocket_specs.get(idx) else { break };
                            let (r, gap, _) = configs[cfg_idx];
                            let c = Vec3::new(x * (30.0 - gap), y * (20.0 - gap), 20.0);
                            let pocketed = boolean(&plate, &crate::build::sphere(c, r).unwrap(), BoolOp::Cut).unwrap().unwrap();
                            // a pick every 20 degrees takes each of the arcs the rim is split into
                            let rim: Vec<Vec3> = (0..18)
                                .map(|i| {
                                    let (sin, cos) = (f64::from(i) * 20.0 + 7.0).to_radians().det_sin_cos();
                                    c + Vec3::new(r * cos, r * sin, 0.0)
                                })
                                .filter(|p| p.x.abs() < 30.0 && p.y.abs() < 20.0)
                                .collect();
                            let faces = crate::chamfer(&pocketed, &rim, 1.0).unwrap().face_count();
                            let before = crate::measure(&pocketed).unwrap().volume;
                            *pocket_slots[idx].lock().unwrap() = Some(PocketBase { cfg_idx, x, y, pocketed, rim, faces, before });
                        }
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
    let bases: Vec<PocketBase> = pocket_slots.into_iter().map(|s| s.into_inner().unwrap().unwrap()).collect();
    let mut jobs: Vec<(usize, usize)> = Vec::new();
    for (base_idx, base) in bases.iter().enumerate() {
        for size_idx in 0..configs[base.cfg_idx].2.len() {
            jobs.push((base_idx, size_idx));
        }
    }
    let next_job = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let j = next_job.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(base_idx, size_idx)) = jobs.get(j) else { break };
                            let base = &bases[base_idx];
                            let (r, gap, sizes) = configs[base.cfg_idx];
                            let d = sizes[size_idx];
                            let case = format!("ball {r}, {gap} from the side at ({}, {}), chamfer {d}", base.x, base.y);
                            let b = crate::chamfer(&base.pocketed, &base.rim, d).unwrap_or_else(|e| panic!("{case}: {e}"));
                            assert!(b.validity().is_empty(), "{case}: {:?}", b.validity());
                            let (v, want) = (crate::measure(&b).unwrap().volume, base.before - expected_removed[base.cfg_idx][size_idx]);
                            assert!((v - want).abs() < 1e-5, "{case}: {v} vs {want}");
                            assert_eq!(b.face_count(), base.faces, "{case}");
                        }
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
}

#[test]
fn hole_rim() {
    let p = holed_plate();
    let base = volume(&p);
    let rim = Vec3::new(25.0, 20.0, 10.0);
    // 2 across the top, away from the hole, and 3 down its wall: a countersink.
    let out = chamfer_sides(&p, &[rim], 2.0, ChamferSide::Distance(3.0), false).unwrap();
    sound(&out);
    let removed = ring([(5.0, 10.0), (7.0, 10.0), (5.0, 7.0)]);
    assert!((removed - 34.0 * PI).abs() < 1e-9);
    assert!(rel(volume(&out), base - removed) < 1e-5, "{} vs {}", volume(&out), base - removed);
    // Flipped, at 30° from the hole's wall.
    let out = chamfer_sides(&p, &[rim], 2.0, ChamferSide::Angle(30f64.to_radians()), true).unwrap();
    sound(&out);
    let d2 = 2.0 * 30f64.to_radians().det_tan();
    let expected = base - ring([(5.0, 10.0), (5.0 + d2, 10.0), (5.0, 8.0)]);
    assert!(rel(volume(&out), expected) < 1e-5, "{} vs {expected}", volume(&out));
}

/// A concave rim: the foot of a boss of radius 5 standing 10 high on a 40 × 40 × 5 plate.
#[test]
fn boss_foot_fills() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 5.0)).unwrap();
    let boss = crate::build::cylinder(Vec3::new(20.0, 20.0, 5.0), Vec3::Z, 5.0, 10.0).unwrap();
    let b = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
    let base = volume(&b);
    let foot = Vec3::new(25.0, 20.0, 5.0);
    // The equal chamfer fills a ring.
    let equal = chamfer(&b, &[foot], 2.0).unwrap();
    let filled = ring([(5.0, 5.0), (7.0, 5.0), (5.0, 7.0)]);
    assert!(rel(volume(&equal), base + filled) < 1e-5, "{} vs {}", volume(&equal), base + filled);
    // 2 across the plate (facing up), 3 up the boss.
    let out = chamfer_sides(&b, &[foot], 2.0, ChamferSide::Distance(3.0), false).unwrap();
    sound(&out);
    let filled = ring([(5.0, 5.0), (7.0, 5.0), (5.0, 8.0)]);
    assert!(rel(volume(&out), base + filled) < 1e-5, "{} vs {}", volume(&out), base + filled);
    // 2 up the boss at 30° from it.
    let out = chamfer_sides(&b, &[foot], 2.0, ChamferSide::Angle(30f64.to_radians()), true).unwrap();
    sound(&out);
    let d2 = 2.0 * 30f64.to_radians().det_tan();
    let filled = ring([(5.0, 5.0), (5.0 + d2, 5.0), (5.0, 7.0)]);
    assert!(rel(volume(&out), base + filled) < 1e-5, "{} vs {}", volume(&out), base + filled);
}

/// A frustum's top rim, between the top and a cone: the faces meet at 90° + the taper.
#[test]
fn cone_rim() {
    let taper = 10f64.to_radians();
    let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, 10.0, 0.0), holes: vec![] };
    let f = extrude_tapered(&Plane::XY, &region, 20.0, 1.0, -taper, crate::DraftCorner::default()).unwrap();
    let base = volume(&f);
    let top = 10.0 - 20.0 * taper.det_tan();
    let rim = Vec3::new(top, 0.0, 20.0);
    // Down the cone's slant, away from the top: (sin, −cos) of the taper.
    let down = |d: f64| (top + d * taper.det_sin(), 20.0 - d * taper.det_cos());
    // The cone is meshed less closely than the cylinder: compare what the chamfer takes away
    // (within the mesh's error, about 1e-3 of it at this tolerance).
    let out = chamfer_sides(&f, &[rim], 2.0, ChamferSide::Distance(3.0), false).unwrap();
    sound(&out);
    let removed = ring([(top, 20.0), (top - 2.0, 20.0), down(3.0)]);
    assert!(rel(base - volume(&out), removed) < 3e-3, "{} vs {removed}", base - volume(&out));
    // By an angle: the triangle edge–A–B has φ = 90° + taper at the edge and 40° at A.
    let a = 40f64.to_radians();
    let phi = PI / 2.0 + taper;
    let d2 = 2.0 * a.det_sin() / (phi + a).det_sin();
    let out = chamfer_sides(&f, &[rim], 2.0, ChamferSide::Angle(a), false).unwrap();
    sound(&out);
    let removed = ring([(top, 20.0), (top - 2.0, 20.0), down(d2)]);
    assert!(rel(base - volume(&out), removed) < 3e-3, "{} vs {removed}", base - volume(&out));
    // The equal chamfer, as before.
    let out = chamfer(&f, &[rim], 2.0).unwrap();
    let removed = ring([(top, 20.0), (top - 2.0, 20.0), down(2.0)]);
    assert!(rel(base - volume(&out), removed) < 3e-3, "{} vs {removed}", base - volume(&out));
}

/// A frustum of radius 6 falling to 3 over 4 up, standing on XY. Its top rim's faces meet at
/// `w` with `cos w = -0.6`, `sin w = 0.8`, so a chamfer 1 along one face at `a` from it is
/// `t = sin a / sin(w + a) = sin a / (0.8 cos a - 0.6 sin a)` along the other.
fn steep_frustum() -> Body {
    let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, 6.0, 0.0), holes: vec![] };
    extrude_tapered(&Plane::XY, &region, 4.0, 1.0, (-0.75f64).det_atan(), crate::DraftCorner::default()).unwrap()
}

/// The second setback of a chamfer 1 along one face of a wedge `w` (above) at `a` from it.
fn other_setback(a: f64) -> f64 {
    a.det_sin() / (0.8 * a.det_cos() - 0.6 * a.det_sin())
}

/// A cone's rim chamfered by an angle so small that the other setback is under a thousand edge
/// tolerances (0.0022 and 0.011), and just over (0.022): each is the angle asked. The section is
/// a triangle turned about the axis, down the cone along `(0.6, -0.8)`.
#[test]
fn a_cone_rim_keeps_a_small_angle() {
    let f = steep_frustum();
    let base = volume(&f);
    let rim = Vec3::new(3.0, 0.0, 4.0);
    for degrees in [0.1f64, 0.5, 1.0] {
        let a = degrees.to_radians();
        let t = other_setback(a);
        for (flip, triangle) in [(false, [(3.0, 4.0), (2.0, 4.0), (3.0 + 0.6 * t, 4.0 - 0.8 * t)]), (true, [(3.0, 4.0), (3.6, 3.2), (3.0 - t, 4.0)])]
        {
            let out = chamfer_sides(&f, &[rim], 1.0, ChamferSide::Angle(a), flip).unwrap();
            sound(&out);
            let (got, want) = (base - volume(&out), ring(triangle));
            assert!((got - want).abs() < 1e-5, "{degrees} {flip}: {got} vs {want}");
        }
    }
}

/// The same cone standing on a plate: the concave rim at its foot, of the same wedge, fills the
/// ring between the plate, 1 out from the rim, and the cone.
#[test]
fn a_cone_s_foot_keeps_a_small_angle() {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 40.0, 5.0)).unwrap();
    let region = Region2 { outer: Loop2::circle_from(Vec2::new(20.0, 20.0), 6.0, 0.0), holes: vec![] };
    let up = Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY };
    let boss = extrude_tapered(&up, &region, 4.0, 1.0, (-0.75f64).det_atan(), crate::DraftCorner::default()).unwrap();
    let b = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
    let base = volume(&b);
    let a = 0.1f64.to_radians();
    let t = other_setback(a);
    let out = chamfer_sides(&b, &[Vec3::new(26.0, 20.0, 5.0)], 1.0, ChamferSide::Angle(a), false).unwrap();
    sound(&out);
    let (got, want) = (volume(&out) - base, ring([(6.0, 5.0), (7.0, 5.0), (6.0 - 0.6 * t, 5.0 + 0.8 * t)]));
    assert!((got - want).abs() < 1e-5, "{got} vs {want}");
}

/// A cone with its tip at the centre of a ball of radius 5, inside it: they meet on the circle of
/// radius 3 at height 4. Chamfered 2 down the cone, to `(1.8, 2.4)`, 3 along it from the tip, at
/// `a` from it: the chamfer's line meets the ball `l` on, `9 + 6 l cos a + l^2 = 25`. What is
/// left is the cone below the foot, the frustum up to the ball at `(rho, z)` and the ball's cap
/// above it, of height `h = 5 - z`; the whole was `50 pi / 3`.
#[test]
fn a_cone_in_a_ball_keeps_a_small_angle() {
    let ball = crate::build::sphere(Vec3::ZERO, 5.0).unwrap();
    let cone = crate::build::revolve_about_axis(Vec3::ZERO, -Vec3::Z, &[[0.0, 0.0], [6.0, 8.0], [0.0, 8.0]]).pop().unwrap();
    let b = boolean(&ball, &cone, BoolOp::Intersect).unwrap().unwrap();
    let base = volume(&b);
    for degrees in [0.114591f64, 0.229183, 0.343773, 0.429715, 0.859407] {
        let a = degrees.to_radians();
        let (sin, cos) = (a.det_sin(), a.det_cos());
        let l = -3.0 * cos + (9.0 * cos * cos + 16.0).sqrt();
        let (rho, z) = (1.8 + l * (0.6 * cos - 0.8 * sin), 2.4 + l * (0.8 * cos + 0.6 * sin));
        let h = 5.0 - z;
        let left = PI / 3.0 * (1.8 * 1.8 * 2.4 + (z - 2.4) * (1.8 * 1.8 + 1.8 * rho + rho * rho) + h * h * (15.0 - h));
        let out = chamfer_sides(&b, &[Vec3::new(3.0, 0.0, 4.0)], 2.0, ChamferSide::Angle(a), true).unwrap();
        sound(&out);
        let (got, want) = (base - volume(&out), 50.0 * PI / 3.0 - left);
        assert!((got - want).abs() < 1e-5, "{degrees}: {got} vs {want}");
    }
}

/// A cylinder of radius `r` and height `1.2 r` under a cone falling from `r` to `r / 2` over
/// `0.8 r`. Their seams differ, so the rim where they meet is two arcs, whose measured wedges
/// need not agree to the last bits: both are chamfered at the one wedge they have.
///
/// Up the cone the faces run along `(-2.5, 4) / L`, `L = sqrt(22.25)`, and down the cylinder
/// along `(0, -1)`, in radius and height. The chamfer `c` up the cone and `y` down the cylinder
/// takes the triangle `(r, z)`, `(r, z - y)`, `(r - 2.5 c / L, z + 4 c / L)` turned about the
/// axis: of area `1.25 c y / L`, its centre at the radius `r - 2.5 c / (3 L)`.
#[test]
fn a_rim_of_two_arcs_between_a_cylinder_and_a_cone_keeps_a_short_setback() {
    let l = 22.25f64.sqrt();
    for r in [5.0, 10.0] {
        let z = 1.2 * r;
        let cylinder = crate::build::cylinder(Vec3::ZERO, Vec3::Z, r, z).unwrap();
        let section = [[0.0, 0.0], [r, 0.0], [r / 2.0, 0.8 * r], [0.0, 0.8 * r]];
        let cone = crate::build::revolve_about_axis(Vec3::new(0.0, 0.0, z), -Vec3::Z, &section).pop().unwrap();
        let b = boolean(&cylinder, &cone, BoolOp::Union).unwrap().unwrap();
        let base = volume(&b);
        let pick = Vec3::new(r * 0.5f64.det_cos(), r * 0.5f64.det_sin(), z);
        // 0.25 up the cone (the face facing up), and flipped, 0.25 down the cylinder
        for (flip, c, y) in [(false, 0.25, 0.00125), (true, 0.00125, 0.25)] {
            let out = chamfer_sides(&b, &[pick], 0.25, ChamferSide::Distance(0.00125), flip).unwrap();
            sound(&out);
            let want = ring([(r, z), (r, z - y), (r - 2.5 * c / l, z + 4.0 * c / l)]);
            let got = base - volume(&out);
            assert!((got - want).abs() < 1e-5, "{r} {flip}: {got} vs {want}");
        }
    }
}

/// A cylinder's seam is smooth: no edge there to chamfer. (The rim chamfers too large for the
/// faces, past the bottom, past the wall and of an elliptical rim are the rig's
/// fillets/2893-chamfer-* cases; the seam's place is the kernel's, so it stays here.)
#[test]
fn too_large_or_unsupported_is_refused() {
    let c = cylinder(0.0);
    assert!(chamfer_sides(&c, &[Vec3::new(10.0, 0.0, 10.0)], 2.0, ChamferSide::Distance(3.0), false).is_err());
}

/// The top loop of a plate with rounded corners: lines and quarter circles, planar and
/// cylindrical walls, chamfered all round (every edge of the loop picked).
#[test]
fn rounded_plate_top_loop() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let corners = [Vec3::new(0.0, 0.0, 5.0), Vec3::new(40.0, 0.0, 5.0), Vec3::new(40.0, 30.0, 5.0), Vec3::new(0.0, 30.0, 5.0)];
    let b = crate::fillet(&b, &corners, 5.0).unwrap();
    let base = volume(&b);
    let k = 5.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let picks = [
        Vec3::new(20.0, 0.0, 10.0),
        Vec3::new(40.0, 15.0, 10.0),
        Vec3::new(20.0, 30.0, 10.0),
        Vec3::new(0.0, 15.0, 10.0),
        Vec3::new(k, k, 10.0),
        Vec3::new(40.0 - k, k, 10.0),
        Vec3::new(40.0 - k, 30.0 - k, 10.0),
        Vec3::new(k, 30.0 - k, 10.0),
    ];
    // Every pick is taken on the plate as given: cutting the lines first used to leave the arcs'
    // picks nearest to the new chamfer faces' edges, which were cut instead (corner wedges).
    let out = chamfer_sides(&b, &picks, 2.0, ChamferSide::Distance(3.0), false).unwrap();
    sound(&out);
    // 100 of straight sides with the triangle (2 × 3) and four quarter rings about the corners.
    let removed = 100.0 * 3.0 + ring([(5.0, 10.0), (3.0, 10.0), (5.0, 7.0)]);
    assert!(rel(base - volume(&out), removed) < 2e-3, "{} vs {removed}", base - volume(&out));
    // Flipped: 2 down the walls, 3 across the top.
    let out = chamfer_sides(&b, &picks, 2.0, ChamferSide::Distance(3.0), true).unwrap();
    sound(&out);
    let removed = 100.0 * 3.0 + ring([(5.0, 10.0), (2.0, 10.0), (5.0, 8.0)]);
    assert!(rel(base - volume(&out), removed) < 2e-3, "{} vs {removed}", base - volume(&out));
    // Equal distances: as the equal chamfer.
    let equal = chamfer(&b, &picks, 2.0).unwrap();
    let out = chamfer_sides(&b, &picks, 2.0, ChamferSide::Distance(2.0), false).unwrap();
    assert!(rel(volume(&out), volume(&equal)) < 1e-9);
}

/// A smooth oval of four cubic Béziers (no lines or arcs) round the origin, 40 × 28, extruded 10.
fn bezier_oval() -> (Body, f64) {
    let (a, b, k) = (20.0, 14.0, 0.5523);
    let q = |x: f64, y: f64| Vec2::new(x, y);
    let segs = vec![
        Seg2::Cubic { p0: q(a, 0.0), p1: q(a, b * k), p2: q(a * k, b), p3: q(0.0, b) },
        Seg2::Cubic { p0: q(0.0, b), p1: q(-a * k, b), p2: q(-a, b * k), p3: q(-a, 0.0) },
        Seg2::Cubic { p0: q(-a, 0.0), p1: q(-a, -b * k), p2: q(-a * k, -b), p3: q(0.0, -b) },
        Seg2::Cubic { p0: q(0.0, -b), p1: q(a * k, -b), p2: q(a, -b * k), p3: q(a, 0.0) },
    ];
    let perimeter = segs.iter().map(Seg2::length).sum();
    let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
    (extrude(&Plane::XY, &[region], 0.0, 10.0).unwrap().pop().unwrap(), perimeter)
}

/// The volume a chamfer `across` the top and `down` the wall takes off a convex outline of length
/// `perimeter` extruded square: at depth h the wall moves in by w = across·(1 − h/down), and the
/// strip between a convex loop and its offset by w has area perimeter·w − π w².
fn rim_volume(perimeter: f64, across: f64, down: f64) -> f64 {
    perimeter * across * down / 2.0 - PI * across * across * down / 3.0
}

#[test]
fn spline_outline_rim_by_two_distances() {
    let (oval, perimeter) = bezier_oval();
    let base = volume(&oval);
    // The whole rim, as a pick takes it: the four Béziers' tangent chain.
    let rim = crate::tangent_chain(&oval, &[Vec3::new(14.6, 10.2, 10.0)]).unwrap();
    assert_eq!(rim.len(), 4);
    // 1 across the top, 7 down the wall; flipped, 1 down the wall and 7 across the top;
    // and by an angle: 2 across the top at 60° from it, 2·tan 60° down the square wall.
    std::thread::scope(|scope| {
        let h_d1 = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, || {
                let out = chamfer_sides(&oval, &rim, 1.0, ChamferSide::Distance(7.0), false).unwrap();
                sound(&out);
                let expected = base - rim_volume(perimeter, 1.0, 7.0);
                assert!(rel(volume(&out), expected) < 1e-4, "flip false: {} vs {expected}", volume(&out));
            })
            .unwrap();
        let h_d2 = std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, || {
                let out = chamfer_sides(&oval, &rim, 1.0, ChamferSide::Distance(7.0), true).unwrap();
                sound(&out);
                let expected = base - rim_volume(perimeter, 7.0, 1.0);
                assert!(rel(volume(&out), expected) < 1e-4, "flip true: {} vs {expected}", volume(&out));
            })
            .unwrap();
        let out = chamfer_sides(&oval, &rim, 2.0, ChamferSide::Angle(60f64.to_radians()), false).unwrap();
        sound(&out);
        let expected = base - rim_volume(perimeter, 2.0, 2.0 * 60f64.to_radians().det_tan());
        assert!(rel(volume(&out), expected) < 1e-4, "{} vs {expected}", volume(&out));
        h_d1.join().unwrap();
        h_d2.join().unwrap();
    });
}
