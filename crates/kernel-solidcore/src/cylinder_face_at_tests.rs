//! [`cylinder_face_at`] against the implementation it replaced (#27955), which copied the body's
//! mesh out of the cache that keeps it and measured the point's distance from every triangle.
//! The answer is the same to the bit (the face's cylinder, extent and side, or none) for seeded
//! random points and for edge cases, with a small part of the triangles measured and no copy.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use std::thread::LocalKey;

use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;

use super::{CylinderFace, Faces, TRIANGLES_MEASURED, cylinder_extent, cylinder_face_at, cylinder_of, held_cylinder};
use crate::body::Body;
use crate::{BoolOp, DisplayShare, boolean, box_solid, cylinder};

thread_local! {
    /// Triangles the old implementation measured the point's distance from.
    static OLD_MEASURED: Cell<usize> = const { Cell::new(0) };
}

/// `cylinder_face_at` before #27955, as it was but for its counter: a copy of the body's mesh,
/// every triangle measured.
fn old_cylinder_face_at(b: &Body, p: Vec3) -> Option<CylinderFace> {
    let size = b.size();
    let tol = (size * 1e-3).max(1e-3);
    let mesh = b.mesh(&crate::display_tolerance(size)).ok()?;
    // Each face's distance from the point (its nearest triangle).
    let mut near: HashMap<u32, f64> = HashMap::new();
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        let Some([a, bb, c]) = mesh.tri(t) else { continue };
        OLD_MEASURED.with(|n| n.set(n.get() + 1));
        let d = solidcraft_geom::compare::closest_on_triangle(p, a, bb, c).dist(p);
        near.entry(*f).and_modify(|x| *x = x.min(d)).or_insert(d);
    }
    let nearest = near.values().copied().fold(f64::INFINITY, f64::min);
    if nearest > size * 0.05 {
        return None;
    }
    let held = b.held_body().is_some();
    let faces = (!held).then(|| Faces::new(b, b.record(), (size * 1e-4).max(1e-6) * 10.0));
    let mut candidates: Vec<(u32, f64)> = near.into_iter().filter(|(_, d)| *d <= nearest + tol).collect();
    candidates.sort_by_key(|(f, _)| *f);
    let eps = (size * 1e-12).max(1e-12);
    let mut best: Option<(f64, Option<CylinderFace>)> = None;
    for (face, d) in candidates {
        let cylinder = match &faces {
            Some(faces) => {
                cylinder_of(faces, face as usize).map(|(axis, o, r, internal)| CylinderFace { internal, ..cylinder_extent(&mesh, face, axis, o, r) })
            }
            None => held_cylinder(b, &mesh, face),
        };
        let (off, cyl) = match cylinder {
            Some(c) => (d.min(c.off(p)), Some(c)),
            None => (d, None),
        };
        if best.as_ref().is_none_or(|(bo, best_cyl)| off < *bo - eps || ((off - *bo).abs() <= eps && best_cyl.is_none() && cyl.is_some())) {
            best = Some((off, cyl));
        }
    }
    best?.1
}

/// What `f` gives, and how far it moved `counter`.
fn counted<T>(counter: &'static LocalKey<Cell<usize>>, f: impl FnOnce() -> T) -> (T, usize) {
    let before = counter.with(Cell::get);
    let out = f();
    (out, counter.with(Cell::get) - before)
}

/// Both implementations at `p`: the same answer to the bit (`Debug` prints every float so that
/// it reads back to the same bits, and tells -0.0 from 0.0), with the triangles each measured.
fn same(b: &Body, p: Vec3, what: &str) -> (Option<CylinderFace>, usize, usize) {
    let (old, before) = counted(&OLD_MEASURED, || old_cylinder_face_at(b, p));
    let (new, after) = counted(&TRIANGLES_MEASURED, || cylinder_face_at(b, p));
    assert_eq!(format!("{new:?}"), format!("{old:?}"), "{what}: at {p:?}");
    (new, before, after)
}

/// A seeded xorshift generator: the same points on every run.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    fn index(&mut self, len: usize) -> usize {
        ((self.unit() * len as f64) as usize).min(len - 1)
    }

    fn jitter(&mut self, r: f64) -> Vec3 {
        Vec3::new(self.range(-r, r), self.range(-r, r), self.range(-r, r))
    }
}

/// A 120 × 80 × 12 plate with eight holes through it along z, of four radii, and one along x
/// through its side.
fn drilled_plate() -> Body {
    let mut plate = box_solid(Vec3::ZERO, Vec3::new(120.0, 80.0, 12.0)).unwrap();
    for i in 0..4 {
        for j in 0..2 {
            let at = Vec3::new(15.0 + 30.0 * f64::from(i), 20.0 + 40.0 * f64::from(j), -1.0);
            let hole = cylinder(at, Vec3::Z, 2.0 + 0.5 * f64::from(i), 14.0).unwrap();
            plate = boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap();
        }
    }
    let across = cylinder(Vec3::new(-1.0, 40.0, 6.0), Vec3::X, 3.0, 122.0).unwrap();
    boolean(&plate, &across, BoolOp::Cut).unwrap().unwrap()
}

/// A d10 shaft on a d16 collar (the thread tests' part).
fn shaft_on_collar() -> Body {
    let collar = cylinder(Vec3::ZERO, Vec3::Z, 8.0, 10.0).unwrap();
    let shaft = cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::Z, 5.0, 25.0).unwrap();
    boolean(&collar, &shaft, BoolOp::Union).unwrap().unwrap()
}

/// Two d10 cylinders end to end: one cylinder, perhaps in two faces, whose triangles meet at
/// z = 10 at equal distances.
fn stacked() -> Body {
    let low = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let high = cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::Z, 5.0, 10.0).unwrap();
    boolean(&low, &high, BoolOp::Union).unwrap().unwrap()
}

/// A tube: a shaft's outside and a hole's inside on one axis.
fn tube() -> Body {
    let outside = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
    let inside = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 6.0, 22.0).unwrap();
    boolean(&outside, &inside, BoolOp::Cut).unwrap().unwrap()
}

/// `plate` turned and moved, showing `plate`'s display placed (a part's placed copy).
fn placed_copy(plate: &Body) -> Body {
    let (angle, shift) = (0.7f64, Vec3::new(50.0, -20.0, 5.0));
    let (c, s) = (angle.cos(), angle.sin());
    let t = [[c, s, 0., 0.], [-s, c, 0., 0.], [0., 0., 1., 0.], [shift.x, shift.y, shift.z, 1.]];
    crate::transform(plate, shift, Vec3::ZERO, Vec3::Z, angle).unwrap().with_display_share(&DisplayShare::new(plate.clone()), t)
}

/// `b` moved by `shift`.
fn moved(b: &Body, shift: Vec3) -> Body {
    crate::transform(b, shift, Vec3::ZERO, Vec3::Z, 0.0).unwrap()
}

/// The bodies the parity tests probe, each with its seed.
fn bodies() -> Vec<(&'static str, Body, u64)> {
    let plate = drilled_plate();
    vec![
        ("drilled plate", plate.clone(), 0x2795_5001),
        ("shaft on collar", shaft_on_collar(), 0x2795_5002),
        ("stacked cylinders", stacked(), 0x2795_5003),
        ("tube", tube(), 0x2795_5004),
        ("placed copy", placed_copy(&plate), 0x2795_5005),
        // Within the reach boxes skip triangles at.
        ("plate far from the origin", moved(&plate, Vec3::new(5e7, -3e7, 1e7)), 0x2795_5006),
    ]
}

/// `b` as the loopback kernel holds it, when that kernel is built.
#[cfg(feature = "backend-loopback")]
fn held(b: &Body) -> Vec<(&'static str, Body)> {
    vec![("held plate", crate::loopback::hold(Body::from_record_unheld(b.record().clone()).unwrap()))]
}

/// `b` as the loopback kernel holds it, when that kernel is built.
#[cfg(not(feature = "backend-loopback"))]
fn held(_: &Body) -> Vec<(&'static str, Body)> {
    Vec::new()
}

/// The tolerance [`cylinder_face_at`] takes faces within.
fn tol_of(b: &Body) -> f64 {
    (b.size() * 1e-3).max(1e-3)
}

/// Points about `b`: near its mesh's corners, on and near its triangles (walls, rims, faces), and
/// anywhere in its box and a little past it.
fn probes(b: &Body, seed: u64, n: usize) -> Vec<Vec3> {
    let m = b.mesh(&crate::display_tolerance(b.size())).unwrap();
    let tol = tol_of(b);
    let inf = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let (lo, hi) = m.positions.iter().fold((inf, -inf), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let pad = (hi - lo) * 0.1;
    let mut rng = Rng(seed);
    let on_triangle = |rng: &mut Rng| {
        let t = m.triangles[rng.index(m.triangles.len())];
        let [a, bb, c] = m.tri(&t).unwrap();
        let (u, v) = (rng.unit(), rng.unit());
        let (u, v) = if u + v > 1.0 { (1.0 - u, 1.0 - v) } else { (u, v) };
        a + (bb - a) * u + (c - a) * v
    };
    (0..n)
        .map(|k| match k % 4 {
            0 => m.positions[rng.index(m.positions.len())] + rng.jitter(2.0 * tol),
            1 => on_triangle(&mut rng) + rng.jitter(tol),
            2 => on_triangle(&mut rng),
            _ => Vec3::new(rng.range(lo.x - pad.x, hi.x + pad.x), rng.range(lo.y - pad.y, hi.y + pad.y), rng.range(lo.z - pad.z, hi.z + pad.z)),
        })
        .collect()
}

/// Seeded random points about plates, shafts, a tube, a placed copy and a plate far from the
/// origin find the same face, cylinder and side as before, or none as before.
#[test]
fn random_points_find_what_they_found_before() {
    let (mut some, mut internal, mut none) = (0, 0, 0);
    for (what, b, seed) in bodies() {
        for p in probes(&b, seed, 160) {
            match same(&b, p, what).0 {
                Some(c) if c.internal => internal += 1,
                Some(_) => some += 1,
                None => none += 1,
            }
        }
    }
    // The points reach holes, shafts and none.
    assert!(internal > 50 && some > 50 && none > 50, "{internal} holes, {some} shafts, {none} none");
}

/// The cases at the edges: a mesh's corners and the points `tol` off them (faces exactly at the
/// tolerance of the nearest), triangles' centres and sides' midpoints (two faces at one distance),
/// holes' axes (every wall triangle at one distance), the body's box corners, a point exactly as
/// far off the body as it is still found at and one just past that, and points that are not
/// finite, huge or exactly at the reach boxes skip triangles within.
#[test]
fn edge_cases_find_what_they_found_before() {
    for (what, b, _) in bodies() {
        let m = b.mesh(&crate::display_tolerance(b.size())).unwrap();
        let tol = tol_of(&b);
        let mut points = Vec::new();
        for (i, t) in m.triangles.iter().enumerate().step_by(23) {
            let [a, bb, c] = m.tri(t).unwrap();
            points.extend([a, (a + bb) * 0.5, (a + bb + c) * (1.0 / 3.0)]);
            if i % 3 == 0 {
                for d in [Vec3::X, Vec3::Y, Vec3::Z] {
                    points.extend([a + d * tol, a - d * tol]);
                }
            }
        }
        let inf = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let (lo, hi) = m.positions.iter().fold((inf, -inf), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        let mid = (lo + hi) * 0.5;
        points.extend([lo, hi, mid, Vec3::new(lo.x, hi.y, mid.z)]);
        let far = b.size() * 0.05;
        points.extend([
            Vec3::new(mid.x, mid.y, hi.z + far),
            Vec3::new(mid.x, mid.y, hi.z + far * (1.0 + 1e-12)),
            Vec3::new(mid.x, mid.y, hi.z + 2.0 * far),
        ]);
        for p in points {
            same(&b, p, what);
        }
    }
    // Holes' axes, at mid-depth and in the plate's faces.
    let plate = drilled_plate();
    for i in 0..4 {
        for j in 0..2 {
            for z in [0.0, 6.0, 12.0] {
                same(&plate, Vec3::new(15.0 + 30.0 * f64::from(i), 20.0 + 40.0 * f64::from(j), z), "on a hole's axis");
            }
        }
    }
    // Exactly on rims, and the stacked cylinders' join all round.
    let stacked = stacked();
    for k in 0..16 {
        let (s, c) = (f64::from(k) * std::f64::consts::PI / 8.0).sin_cos();
        same(&plate, Vec3::new(15.0 + 2.0 * c, 20.0 + 2.0 * s, 12.0), "on a rim");
        same(&plate, Vec3::new(105.0 + 3.5 * c, 60.0 + 3.5 * s, 0.0), "on a rim");
        same(&stacked, Vec3::new(5.0 * c, 5.0 * s, 10.0), "at the join");
    }
    let odd = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300, 1e9, 1e8, -1e8];
    for x in odd {
        for p in [Vec3::new(x, 40.0, 6.0), Vec3::new(15.0, x, 6.0), Vec3::new(15.0, 20.0, x), Vec3::new(x, x, x)] {
            same(&plate, p, "an odd point");
        }
    }
}

/// A body past the reach boxes skip triangles within is answered by measuring every triangle,
/// as before; a body within it skips most.
#[test]
fn far_from_the_origin_every_triangle_is_measured() {
    let plate = drilled_plate();
    let wall = Vec3::new(15.0 + 2.0, 20.0, 6.0);
    for (shift, skips) in [(Vec3::new(5e7, -3e7, 1e7), true), (Vec3::new(3e8, 0.0, 0.0), false)] {
        let (_, before, after) = same(&moved(&plate, shift), wall + shift, "far");
        assert_eq!(after * 10 < before, skips, "{shift:?}: {before} → {after}");
        if !skips {
            // Every triangle, and the two the reach was measured from.
            assert_eq!(after, before + 2);
        }
    }
}

/// On walls, faces and rims of the drilled plate a point measures a tenth of the triangles or
/// fewer.
#[test]
fn a_point_measures_far_fewer_triangles() {
    let plate = drilled_plate();
    let m = plate.mesh(&crate::display_tolerance(plate.size())).unwrap();
    let (mut before, mut after) = (0, 0);
    let mut rng = Rng(0x2795_5100);
    for _ in 0..40 {
        let t = m.triangles[rng.index(m.triangles.len())];
        let [a, bb, c] = m.tri(&t).unwrap();
        let (_, b, n) = same(&plate, (a + bb + c) * (1.0 / 3.0), "a triangle's centre");
        before += b;
        after += n;
    }
    let all = m.triangles.iter().zip(&m.tri_face).filter(|(t, _)| m.tri(t).is_some()).count();
    assert_eq!(before, 40 * all, "the old implementation measured every triangle");
    assert!(after * 10 <= before, "{before} → {after}");
}

/// [`Body::mesh_shared`] gives the mesh [`Body::mesh`] gives, to the bit, from each place a mesh
/// comes from (the recent meshes, a body's memo, a placed copy's original, a mesh body); a body
/// keeping its meshes gives the kept mesh itself, where `mesh` copies it.
#[test]
fn the_shared_mesh_is_the_mesh() {
    let plate = drilled_plate();
    let kept = plate.keeping_meshes();
    let tol = crate::display_tolerance(plate.size());
    let solid = plate.mesh(&tol).unwrap();
    let mesh_body = crate::mesh_body(&solid.positions, &solid.triangles).unwrap();
    let bodies = [
        vec![("plate", plate.clone()), ("keeping meshes", kept.clone()), ("placed copy", placed_copy(&plate)), ("mesh body", mesh_body)],
        held(&plate),
    ];
    for (what, b) in bodies.into_iter().flatten() {
        let t = crate::display_tolerance(b.size());
        let shared = b.mesh_shared(&t).unwrap();
        assert_eq!(format!("{:?}", *shared), format!("{:?}", b.mesh(&t).unwrap()), "{what}");
    }
    let (a, b) = (kept.mesh_shared(&tol).unwrap(), kept.mesh_shared(&tol).unwrap());
    assert!(Arc::ptr_eq(&a, &b), "the kept mesh, not a copy");
    assert_ne!(kept.mesh(&tol).unwrap().positions.as_ptr(), a.positions.as_ptr(), "`mesh` gives a copy of its own");
}

/// A body another kernel holds answers from the cylinders its kernel gives, as before.
#[cfg(feature = "backend-loopback")]
#[test]
fn a_held_body_finds_what_it_found_before() {
    for (what, b) in held(&drilled_plate()) {
        assert!(b.held_body().is_some());
        for p in probes(&b, 0x2795_5200, 80) {
            same(&b, p, what);
        }
    }
}

/// The triangles measured before and after on plates and a shaft, and the mesh copied per call.
/// `cargo test -p solidcraft-kernel-solidcore --lib cylinder_face_at_counts -- --ignored --nocapture`
#[test]
#[ignore = "bench: prints the counts"]
fn cylinder_face_at_counts() {
    let plate = drilled_plate();
    // The mesh memo tests' plate: 300 × 200 × 3 with a rod along its edge and twelve holes.
    let mut big = box_solid(Vec3::ZERO, Vec3::new(300.0, 200.0, 3.0)).unwrap();
    big = boolean(&big, &cylinder(Vec3::new(0.0, 0.0, 3.0), Vec3::X, 4.0, 300.0).unwrap(), BoolOp::Union).unwrap().unwrap();
    for k in 0..12 {
        let hole = cylinder(Vec3::new(20.0 + 22.0 * f64::from(k), 100.0, -1.0), Vec3::Z, 2.6, 5.0).unwrap();
        big = boolean(&big, &hole, BoolOp::Cut).unwrap().unwrap();
    }
    let shaft = shaft_on_collar();
    let scenarios = [
        ("plate: a hole's wall", &plate, Vec3::new(17.0, 20.0, 6.0)),
        ("plate: a hole's rim", &plate, Vec3::new(105.0, 63.5, 12.0)),
        ("plate: the top face", &plate, Vec3::new(60.0, 30.0, 12.0)),
        ("plate: the hole along x", &plate, Vec3::new(60.0, 40.0, 9.0)),
        ("plate: off the body", &plate, Vec3::new(60.0, 40.0, 40.0)),
        ("big plate: a hole's wall", &big, Vec3::new(20.0 + 22.0 * 5.0 + 2.6, 100.0, 1.5)),
        ("big plate: the rod", &big, Vec3::new(150.0, 0.0, 7.0)),
        ("shaft on collar: the shaft", &shaft, Vec3::new(5.0, 0.0, 20.0)),
    ];
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---:|---:|---:|");
    for (what, b, p) in scenarios {
        let (_, before, after) = same(b, p, what);
        println!("| {what} (triangles measured) | {before} | {after} | {:.1}× |", before as f64 / after.max(1) as f64);
    }
    for (what, b) in [("plate", &plate), ("big plate", &big)] {
        let kept = b.keeping_meshes();
        let t = crate::display_tolerance(b.size());
        let shared = kept.mesh_shared(&t).unwrap();
        let copied = usize::from(kept.mesh(&t).unwrap().positions.as_ptr() != shared.positions.as_ptr()) * shared.triangles.len();
        let again = usize::from(!Arc::ptr_eq(&shared, &kept.mesh_shared(&t).unwrap())) * shared.triangles.len();
        println!("| {what}: mesh copied per call (triangles) | {copied} | {again} | — |");
    }
}
