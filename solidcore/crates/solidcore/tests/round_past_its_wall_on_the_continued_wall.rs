//! A round bigger than the wall it rolls on keeps the wall's far edge (`docs/generic-blend.md`
//! §3.4, #2541, #30466): the ball stays tangent to the face it keeps and passes through the
//! wall's bottom edge, so that edge and the face beyond it stay where they are. Before
//! #30466 it was built on the wall continued past the rim, which swallowed the bottom edge.
//!
//! The plate is 100 x 100 x 10, its top edge at x = 0 rounded r (L = 100, t = 10). Every
//! expected value is closed form, from the section:
//! up to r = (L² + t²) / 2t = 505 the ball touches the top face at xc = sqrt(r² - (r - t)²)
//! and passes through the bottom edge (0, 0): the material above that arc goes. (Past it
//! the top is too narrow as well; that round is not built this way yet.)
//!
//! The 2 mm disc wall (R13 x 2, r 2.5) is the plate's section turned about the disc's axis,
//! by Pappus. The 40 x 30 x 10 box of #30466 is the plate's section on each of its top
//! edges. A round a hair past its wall (within the tolerance) is trimmed at its crease as
//! before, a round breaking into a hollow is refused, and one ending on a curved face is left
//! to the cliff overflow, which cuts it by that face continued.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::blend::fillet_executive::api::{fillet_edges, fillet_edges_rolling_past};
use solidcore::blend::fillet_executive::NoRoomReason;
use solidcore::boolean::api_brep::{boolean_difference, boolean_intersection};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::offset::offset_faces::OffsetFacesExecutive;
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::surface::surface::p4::NoObject;
use solidcore::surface::surface::p5::DropPointOptions;
use solidcore::topology::brep::p1::regions;
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::{edge, face, vertex, EdgeId, FaceId};
use solidcore::{Brep, Kernel, SolidError};
use std::f64::consts::PI;

/// The plate's length across the round, its thickness, and its length along the edge.
const L: f64 = 100.0;
const T: f64 = 10.0;
const W: f64 = 100.0;

/// Every flag on, as SolidCraft's backend runs blends.
fn kernel() -> Kernel {
    Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    }
}

fn pick(k: &Kernel, b: &Brep, q: [f64; 3]) -> EdgeId {
    let q = Point3::new(q[0], q[1], q[2]);
    b.edges()
        .ids()
        .filter_map(|e| {
            edge_closest_point(k, b, e, q)
                .ok()
                .map(|c| (e, c.closest.distance))
        })
        .filter(|&(_, d)| d <= 0.1)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("edge")
        .0
}

/// A round (`fillet_edges` with SolidCraft's arguments: G1, thumbweight 1) of the edge
/// through `at`.
fn round(k: &mut Kernel, b: &mut Brep, at: [f64; 3], r: f64) -> solidcore::Result<()> {
    let e = pick(k, b, at);
    fillet_edges(k, b, &[e], r, 1, 1, 1.0)
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-8, &attrs).unwrap()
}

/// `∫ sqrt(r² - u²) du` from 0 to `u`.
fn quarter(u: f64, r: f64) -> f64 {
    (u * (r * r - u * u).sqrt() + r * r * det::asin(u / r)) / 2.0
}

/// The regimes' bound, r = (L² + t²) / 2t: the ball touching the top face and the bottom
/// edge touches the top face at its far edge.
fn bound() -> f64 {
    (L * L + T * T) / (2.0 * T)
}

/// The area a section `wide` across and `t` thick loses to a round of `r` past its wall, up
/// to the bound: the ball of centre (xc, t - r), xc = sqrt(r² - (r - t)²), touches the top
/// at xc and passes through the bottom edge (0, 0), and the region above its arc goes:
/// xc t - (xc (t - r) + ∫ from -xc to 0 of sqrt(r² - u²) du) = xc r - ∫ from 0 to xc.
fn lost_keeping_the_edge(t: f64, r: f64) -> f64 {
    let xc = (r * r - (r - t) * (r - t)).sqrt();
    xc * r - quarter(xc, r)
}

/// The plate up to the bound ([`lost_keeping_the_edge`]).
fn tangent_to_top(r: f64) -> f64 {
    L * T * W - W * lost_keeping_the_edge(T, r)
}

/// A section `t` thick on the wall continued below it (the crease trim, for a round that
/// passes the rim within the tolerance): the ball of centre (r, t - r) crosses the bottom at
/// xm = r - sqrt(r² - (r - t)²); the section loses the whole thickness up to xm and the
/// region above the arc from there to x = r.
fn lost_on_continued_wall(t: f64, r: f64) -> f64 {
    let xm = r - (r * r - (r - t) * (r - t)).sqrt();
    t * xm + r * (r - xm) - quarter(r - xm, r)
}

fn plate(k: &mut Kernel) -> Brep {
    create_box(k, Point3::new(0.0, 0.0, 0.0), L, W, T).unwrap()
}

/// One lump, a manifold solid, `check_brep` clean at Level2, `faces` faces and the volume
/// `want` to `rel`.
fn holds(k: &mut Kernel, b: &mut Brep, faces: usize, want: f64, rel: f64) {
    let infinite = b.infinite_region();
    let lumps = regions(b, None)
        .unwrap()
        .into_iter()
        .filter(|r| Some(*r) != infinite)
        .count();
    assert_eq!(lumps, 1, "one lump");
    assert!(is_manifold_solid(b).unwrap(), "a manifold solid");
    let check = check_brep(k, b, CheckLevel::Level2).unwrap();
    assert!(check.lines().is_empty(), "check_brep: {:?}", check.lines());
    assert_eq!(b.faces().ids().count(), faces, "faces");
    let v = volume(k, b);
    assert!((v - want).abs() <= rel * want, "{v} vs {want}");
}

/// The round's face: the one face not on a plane.
fn round_face(k: &Kernel, b: &Brep) -> FaceId {
    let mut found = None;
    for f in b.faces().ids() {
        let s = face::p2::surface(b, f).unwrap().unwrap();
        if !s.is_planar(k, 1e-9).unwrap().is_planar {
            assert!(found.is_none(), "one round face");
            found = Some(f);
        }
    }
    found.expect("a round face")
}

/// The round's surface at its point nearest `p`: the point's distance and the unit normal.
fn on_round(k: &Kernel, b: &Brep, p: Point3) -> (f64, Vec3) {
    let f = round_face(k, b);
    let s = face::p2::surface(b, f).unwrap().unwrap();
    let domain = s.natural_uv_domain_with_nurb(k).unwrap();
    let dropped = s
        .drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())
        .unwrap();
    assert!(dropped.success);
    let n = s
        .evaluate_normal(
            k,
            dropped.result_uv,
            solidcore::nurbs::knots::Side::Left,
            solidcore::nurbs::knots::Side::Left,
        )
        .unwrap();
    (dropped.gap, n.unitize().unwrap())
}

/// The distance from `p` to the body's nearest edge.
fn to_nearest_edge(k: &Kernel, b: &Brep, p: Point3) -> f64 {
    b.edges()
        .ids()
        .filter_map(|e| edge_closest_point(k, b, e, p).ok())
        .map(|c| c.closest.distance)
        .fold(f64::INFINITY, f64::min)
}

/// The plate up to the bound: the closed form to 1e-9, six faces (the wall is gone), the
/// round tangent to the top face along x = xc (normals within 1e-9 rad) and through the
/// bottom edge, which is still an edge of the body.
#[test]
fn a_round_up_to_the_bound_is_tangent_to_the_top_and_keeps_the_bottom_edge() {
    assert!((bound() - 505.0).abs() < 1e-12);
    for r in [20.0, 50.0, 90.0, 100.0, 154.7, 200.0, 400.0, 500.0] {
        let mut k = kernel();
        let mut b = plate(&mut k);
        round(&mut k, &mut b, [0.0, 50.0, T], r).unwrap();
        holds(&mut k, &mut b, 6, tangent_to_top(r), 1e-9);
        let xc = (r * r - (r - T) * (r - T)).sqrt();
        for y in [10.0, 50.0, 90.0] {
            // tangent to the top face where it meets it
            let (gap, n) = on_round(&k, &b, Point3::new(xc, y, T));
            assert!(
                gap <= 1e-9 * r,
                "r {r}: tangent line off the round by {gap}"
            );
            let angle = det::asin(n.cross(Vec3::new(0.0, 0.0, 1.0)).length());
            assert!(angle <= 1e-9, "r {r}: normals {angle} rad apart");
            // through the bottom edge, which stays
            let bottom = Point3::new(0.0, y, 0.0);
            let (gap, _) = on_round(&k, &b, bottom);
            assert!(gap <= 1e-9 * r, "r {r}: bottom edge off the round by {gap}");
            let d = to_nearest_edge(&k, &b, bottom);
            assert!(d <= 1e-9, "r {r}: the bottom edge moved by {d}");
        }
    }
}

/// #30466: a 40 x 30 x 10 box, one top edge rounded 1.2, 1.5 and 2 times the box's height,
/// on the long edge (y = 0, 40 long, the top 30 across) and on the short one (x = 0, 30
/// long, the top 40 across). Each keeps its bottom edge: the plate's section
/// ([`lost_keeping_the_edge`]) over the edge's length, the closed form to 1e-9, six faces,
/// and the bottom edge still an edge of the body from end to end.
#[test]
fn a_box_edge_rounded_past_its_height_keeps_the_bottom_edge() {
    let (length, width, height) = (40.0, 30.0, 10.0);
    for r in [12.0, 15.0, 20.0] {
        // (pick, bottom edge's points, the edge's length)
        let long = (
            [20.0, 0.0, height],
            [[0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [40.0, 0.0, 0.0]],
            length,
        );
        let short = (
            [0.0, 15.0, height],
            [[0.0, 0.0, 0.0], [0.0, 15.0, 0.0], [0.0, 30.0, 0.0]],
            width,
        );
        for (at, bottom, along) in [long, short] {
            let mut k = kernel();
            let mut b =
                create_box(&mut k, Point3::new(0.0, 0.0, 0.0), length, width, height).unwrap();
            round(&mut k, &mut b, at, r).unwrap();
            let want = length * width * height - along * lost_keeping_the_edge(height, r);
            holds(&mut k, &mut b, 6, want, 1e-9);
            for p in bottom {
                let p = Point3::new(p[0], p[1], p[2]);
                let d = to_nearest_edge(&k, &b, p);
                assert!(d <= 1e-9, "r {r} at {at:?}: the bottom edge moved by {d}");
                let (gap, _) = on_round(&k, &b, p);
                assert!(
                    gap <= 1e-9 * r,
                    "r {r} at {at:?}: bottom edge off the round by {gap}"
                );
            }
        }
    }
}

/// The disc R13 x 2, its top rim rounded r 2.5 (rig `190-fillet-disc-rim-past-its-2mm-wall`):
/// the plate's section turned about the axis. The ball touches the top at
/// sqrt(2rt - t²) = sqrt 6 inside the rim and passes through the bottom rim; the solid loses
/// 2π ∫ ρ dA over the region above that arc (`w` from the tangent point):
/// (R - xc)(r xc - ∫₀^xc sqrt(r² - w²) dw) + r xc²/2 + ((r - t)³ - r³)/3.
#[test]
fn the_disc_round_keeps_its_bottom_rim() {
    let (big, t, r) = (13.0_f64, 2.0_f64, 2.5_f64);
    let xc = (r * r - (r - t) * (r - t)).sqrt();
    let lost = (big - xc) * (r * xc - quarter(xc, r))
        + r * xc * xc / 2.0
        + ((r - t) * (r - t) * (r - t) - r * r * r) / 3.0;
    let want = PI * big * big * t - 2.0 * PI * lost;
    assert!((want - 965.536_758_055_394).abs() < 1e-9, "{want}");
    let mut k = kernel();
    let mut b = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), big, t).unwrap();
    round(&mut k, &mut b, [0.0, big, t], r).unwrap();
    holds(&mut k, &mut b, 3, want, 1e-9);
}

/// What a turned wall of radius `big` and height `t` loses to a round of `r` past it that keeps
/// its far rim, by [`the_disc_round_keeps_its_bottom_rim`]'s integral: 2π ∫ ρ dA above the arc,
/// `w` from the tangent point, at ρ = `big` + xc - w about a hole and `big` - xc + w on a disc.
fn lost_turned(big: f64, t: f64, r: f64, hole: bool) -> f64 {
    let xc = (r * r - (r - t) * (r - t)).sqrt();
    let side = if hole { 1.0 } else { -1.0 };
    let moment = r * xc * xc / 2.0 + ((r - t) * (r - t) * (r - t) - r * r * r) / 3.0;
    2.0 * PI * ((big + side * xc) * lost_keeping_the_edge(t, r) - side * moment)
}

/// #31932: the wall of a hole keeps the surface of the cylinder it was cut with, as far as that
/// ran past the plate, and a disc's that of the bar it was cut from; the round on either rim is
/// the same whatever it was. A 30 x 30 plate with a hole, the floor of a tub with one, and a
/// disc: each `t` thick, the cylinder of radius `big` from z = `from` to `to`. Before, the
/// cylinder that ran far past the rim gave the round on the continued wall: 827.975 mm³ in place
/// of 835.783 on the first plate.
#[test]
fn a_turned_round_is_the_same_however_long_its_wall_s_cylinder_was() {
    let first = (900.0 - PI * 16.0) - lost_turned(4.0, 1.0, 2.0, true);
    assert!((first - 835.782_961_922_809).abs() < 1e-9, "{first}");
    let slab = |k: &mut Kernel, half: f64, z: f64, h: f64| {
        create_box(k, Point3::new(-half, -half, z), 2.0 * half, 2.0 * half, h).unwrap()
    };
    for (big, t, r) in [
        (4.0_f64, 1.0_f64, 2.0_f64),
        (1.5, 0.8, 2.0),
        (6.0, 3.0, 4.0),
    ] {
        for (from, to) in [(-1.0, 4.0), (-50.0, 4.0), (-1.0, 50.0), (-50.0, 50.0)] {
            for (body, z) in [("plate", 0.0), ("plate", t), ("tub", 0.0), ("tub", t)]
                .into_iter()
                .chain([("disc", 0.0), ("disc", t)])
            {
                let mut k = kernel();
                let hole = body != "disc";
                // a ball past the disc's axis is not built this way
                if !hole && big <= (2.0 * r * t - t * t).sqrt() + r {
                    continue;
                }
                let mut a = slab(&mut k, 15.0, 0.0, if body == "tub" { 8.0 } else { t });
                let (mut want, mut faces) = (900.0 * t, 7);
                if body == "tub" {
                    let room = slab(&mut k, 13.0, t, 10.0);
                    a = boolean_difference(&mut k, a, room).unwrap();
                    (want, faces) = (900.0 * 8.0 - 676.0 * (8.0 - t), 12);
                }
                let c = create_cylinder(&mut k, Point3::new(0.0, 0.0, from), big, to - from);
                let mut b = if hole {
                    want -= PI * big * big * t;
                    boolean_difference(&mut k, a, c.unwrap()).unwrap()
                } else {
                    (want, faces) = (PI * big * big * t, 3);
                    boolean_intersection(&mut k, a, c.unwrap()).unwrap()
                };
                round(&mut k, &mut b, [big, 0.0, z], r).unwrap();
                let case = format!("{body} R{big} x {t}, r {r} at z {z}, from {from} to {to}");
                let v = volume(&k, &mut b);
                want -= lost_turned(big, t, r, hole);
                assert!((v - want).abs() <= 1e-9 * want, "{case}: {v} vs {want}");
                holds(&mut k, &mut b, faces, want, 1e-9);
                let d = to_nearest_edge(&k, &b, Point3::new(0.0, big, t - z));
                assert!(d <= 1e-9, "{case}: the far rim moved by {d}");
            }
        }
    }
}

/// Rig `fillets/5158`: #1467's 40 x 20 x 10 box, its top edge on the 10 mm face rounded
/// r 10.01. The round on the continued wall passes 5e-6 inside the bottom edge, within the
/// body's tolerance, so it is trimmed at its crease as before: the section on the
/// continued wall over the edge's 40 mm.
#[test]
fn a_round_a_hair_past_its_wall_is_trimmed_at_its_crease() {
    let r = 10.01_f64;
    let inside = (r * r + (r - 10.0) * (r - 10.0)).sqrt() - r;
    assert!(inside < 1e-5, "{inside}");
    let mut k = kernel();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 20.0, 10.0).unwrap();
    round(&mut k, &mut b, [20.0, 0.0, 10.0], r).unwrap();
    let want = 40.0 * 20.0 * 10.0 - 40.0 * lost_on_continued_wall(10.0, r);
    holds(&mut k, &mut b, 6, want, 1e-9);
}

/// The volume and face count of a build, or its error.
fn outcome(k: &mut Kernel, mut b: Brep, at: [f64; 3], r: f64) -> Result<(f64, usize), String> {
    match round(k, &mut b, at, r) {
        Ok(()) => Ok((volume(k, &mut b), b.faces().ids().count())),
        Err(e) => Err(format!("{e:?}")),
    }
}

/// Rig `fillets/5236`: the end rim of a cylinder r 10 rounded r 10, a hemispherical end.
#[test]
fn a_round_taking_a_whole_end_face_is_a_hemisphere() {
    let mut k = kernel();
    let body = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 30.0).unwrap();
    let (v, faces) = outcome(&mut k, body, [0.0, 10.0, 30.0], 10.0).expect("built");
    // the cylinder to 20 and the half ball
    let want = PI * 100.0 * 20.0 + 2.0 / 3.0 * PI * 1000.0;
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    assert_eq!(faces, 3);
}

/// #2299: R7 on the outer top edge of a box shelled by 2 breaks through the roof into the
/// hollow behind, and is refused with the fit of `wr707_round_breaking_through.rs`.
#[test]
fn a_round_breaking_into_a_hollow_is_refused() {
    let mut k = kernel();
    let outer = create_box(&mut k, Point3::new(-52.0, -32.0, 0.0), 104.0, 64.0, 42.0).unwrap();
    let inner = create_box(&mut k, Point3::new(-50.0, -30.0, -1.0), 100.0, 60.0, 41.0).unwrap();
    let mut b = boolean_difference(&mut k, outer, inner).unwrap();
    let err = round(&mut k, &mut b, [0.0, 32.0, 42.0], 7.0).expect_err("refused");
    let SolidError::FilletRefused { reason, fit, .. } = err else {
        panic!("{err:?}");
    };
    assert_eq!(reason, Some(NoRoomReason::BreaksThrough));
    let limit = 2.0 * 2.0_f64.sqrt() / (2.0_f64.sqrt() - 1.0);
    assert!((fit.size - (limit - 0.01)).abs() <= 1e-4, "{}", fit.size);
}

/// A 10 x 20 x 30 block with a hole of radius 12 about (5, 30) cut into its far end, its top
/// edge x = 10, z = 30 rounded past the 10 mm top. The round ends on the cylindrical end,
/// which cuts it by its cylinder continued past the block (#26203): with SolidCraft's
/// arguments it builds one sound solid (its volume, in closed form, is
/// `issue_2401_refusal_sizes`' `an_overflow_past_a_cylindrical_end_is_cut_by_the_cylinder_continued`).
#[test]
fn a_round_ending_on_a_curved_face_is_cut_by_it_continued() {
    for r in [12.0, 10.01] {
        let mut k = kernel();
        let body = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0, 30.0).unwrap();
        let c = create_cylinder(&mut k, Point3::new(5.0, 30.0, -1.0), 12.0, 32.0).unwrap();
        let mut body = boolean_difference(&mut k, body, c).unwrap();
        round(&mut k, &mut body, [10.0, 9.0, 30.0], r).unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        let infinite = body.infinite_region();
        let lumps = regions(&body, None)
            .unwrap()
            .into_iter()
            .filter(|g| Some(*g) != infinite)
            .count();
        assert_eq!(lumps, 1, "r {r}: one lump");
        assert!(is_manifold_solid(&body).unwrap(), "r {r}: a manifold solid");
        let check = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
        assert!(
            check.lines().is_empty(),
            "r {r}: check_brep: {:?}",
            check.lines()
        );
    }
}

/// A round rolling past (`fillet_edges_rolling_past`, how fillets saved before #30466 build) of
/// the edge through `at`.
fn round_rolling_past(k: &mut Kernel, b: &mut Brep, at: [f64; 3], r: f64) -> solidcore::Result<()> {
    let e = pick(k, b, at);
    fillet_edges_rolling_past(k, b, &[e], r, 1, 1, 1.0)
}

/// Rolling past, the plate's round is on the wall continued below the plate and trimmed at its
/// crease with the bottom, swallowing the bottom edge: the section loses
/// [`lost_on_continued_wall`], the ball of centre (r, t - r) crossing the bottom at
/// xm = r - sqrt(r² - (r - t)²).
#[test]
fn rolling_past_the_plate_round_is_on_the_continued_wall() {
    for r in [20.0, 50.0, 90.0] {
        let mut k = kernel();
        let mut b = plate(&mut k);
        round_rolling_past(&mut k, &mut b, [0.0, 50.0, T], r).unwrap();
        holds(
            &mut k,
            &mut b,
            6,
            L * T * W - W * lost_on_continued_wall(T, r),
            1e-9,
        );
    }
}

/// Rolling past, #30466's 40 x 30 x 10 box loses [`lost_on_continued_wall`] over the edge's
/// length, and its bottom edge moves in to xm = r - sqrt(r² - (r - 10)²).
#[test]
fn rolling_past_a_box_edge_swallows_the_bottom_edge() {
    for r in [12.0, 15.0, 20.0] {
        for (at, along, gone) in [
            ([20.0, 0.0, 10.0], 40.0, [20.0, 0.0, 0.0]),
            ([0.0, 15.0, 10.0], 30.0, [0.0, 15.0, 0.0]),
        ] {
            let mut k = kernel();
            let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
            round_rolling_past(&mut k, &mut b, at, r).unwrap();
            holds(
                &mut k,
                &mut b,
                6,
                12000.0 - along * lost_on_continued_wall(10.0, r),
                1e-9,
            );
            let xm = r - (r * r - (r - 10.0) * (r - 10.0)).sqrt();
            let d = to_nearest_edge(&k, &b, Point3::new(gone[0], gone[1], gone[2]));
            assert!(
                (d - xm).abs() <= 1e-9,
                "r {r} at {at:?}: the bottom edge is {d} in, not {xm}"
            );
        }
    }
}

/// Rolling past, the disc R13 x 2 rounded r 2.5 is the plate's section on the continued wall
/// turned about the axis (957.6922389452784).
#[test]
fn rolling_past_the_disc_round_is_on_the_continued_wall() {
    let (big, t, r) = (13.0_f64, 2.0_f64, 2.5_f64);
    let s = 3.125 * PI / 2.0 - (0.5 * 6.0_f64.sqrt() / 2.0 + 3.125 * det::asin(0.2_f64));
    let removed = PI * (58.75 * 2.0 - 21.0 * s - (12.5 - (15.625 - 0.125) / 3.0));
    let continued = 338.0 * PI - removed;
    assert!(
        (continued - 957.692_238_945_278_4).abs() < 1e-9,
        "{continued}"
    );
    let mut k = kernel();
    let mut b = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), big, t).unwrap();
    round_rolling_past(&mut k, &mut b, [0.0, big, t], r).unwrap();
    holds(&mut k, &mut b, 3, continued, 1e-9);
}

/// The plane face whose vertices are all at height `z`.
fn face_at_height(b: &Brep, z: f64) -> FaceId {
    b.faces()
        .ids()
        .find(|&f| {
            face::p2::surface(b, f).unwrap().is_some_and(|s| {
                s.is_kind_of(solidcore::surface::plane::Plane::TYPE)
                    .unwrap()
            }) && face::p4::edges(b, f, None, false, None)
                .unwrap()
                .into_iter()
                .all(|e| {
                    let (s, _) = edge::start_end_vertices(b, e).unwrap();
                    (vertex::point(b, s.unwrap()).unwrap().z - z).abs() < 1e-6
                })
        })
        .expect("a face at that height")
}

/// Offset Face / Move Face rolls a round it moves again in a session of its own, which rolls
/// past (#30466: a session nobody asks keeps no edge, as designs saved before the choice were
/// built). #30466's box with its top front edge rounded r 8, which fits the 10 mm front, then
/// the top offset by -4: the round follows the top and is now bigger than the 6 mm front, so it
/// rolls past on the front continued, swallowing the bottom edge: the 40 x 30 x 6 box less
/// [`lost_on_continued_wall`] at t = 6 over the 40.
#[test]
fn a_round_a_moved_face_makes_too_big_rolls_past_when_it_is_rolled_again() {
    let r = 8.0;
    let mut k = kernel();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
    round(&mut k, &mut b, [20.0, 0.0, 10.0], r).unwrap();
    let top = face_at_height(&b, 10.0);
    let mut ex = OffsetFacesExecutive::new();
    let moved = ex.offset_faces(&mut k, &mut b, &[top], -4.0);
    assert!(
        moved.is_ok(),
        "{moved:?}: {:?} {}",
        ex.refusal(),
        ex.reason()
    );
    assert_eq!(ex.followed_blends(), 1, "the round followed the top");
    holds(
        &mut k,
        &mut b,
        6,
        7200.0 - 40.0 * lost_on_continued_wall(6.0, r),
        1e-9,
    );
}
