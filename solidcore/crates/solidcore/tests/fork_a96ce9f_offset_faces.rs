//! WR-615 (the fork's tangency-labs/smlib a96ce9f, 607d617, 758829c): moving a face
//! along its normal, the tangent blends on it follow (`SmOffsetFacesExecutive`,
//! `offset::offset_faces::OffsetFacesExecutive`): the body is
//! blend(move(unblend(body))). The cases are the fork's capi tests
//! (`capi/tests/ops_kernel.cpp`):
//! - tangency-labs/solidcraft#3468: a 60 x 40 x 10 plate with a boss r 10, 10 high, at
//!   (30, 20), its foot rounded r 2, the wall moved out by 1 and in by 1 and 3:
//!   24000 + pi R^2 10 + 2 pi (R + d) A for R = 11, 9, 7, with A = r^2 (1 - pi/4) and
//!   d = r^3 (5/6 - pi/4) / A (Pappus), nine faces;
//! - a 60 x 40 x 20 block, its top front edge rounded r 2, the top up and down by 1:
//!   2400 (20 +- 1) - 60 A, seven faces;
//! - tangency-labs/solidcraft#3468's boxes: a 40 x 30 x 20 box with one edge rounded r 3,
//!   the face beside the round (the wall beside a vertical round, the top beside a top
//!   round) out by 2, seven faces, on the box as built and on a copy its caller names.
//!
//! Beside them, tangency-labs/solidcraft#17598: a block cut from an imported part around
//! a corner patch whose edges meet at a pole, its bottom moved down.
//!
//! Pinned SMLib's face move (`FaceuseOffset` and `SmBrep::LocalOperation`, unchanged)
//! keeps the round where it was and builds a step on it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use std::f64::consts::PI;

use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::boolean::api_brep::{boolean_difference, boolean_union};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::object::ObjectRef;
use solidcore::mass::integrator::properties::{brep_volume, face_area, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::offset::offset_faces::{OffsetFacesExecutive, OffsetFacesRefusal};
use solidcore::primitive::api_primitives::{
    create_box, create_box_on, create_cone, create_cylinder,
};
use solidcore::query::api_queries::brep_is_manifold_solid;
use solidcore::surface::plane::Plane;
use solidcore::topology::api_files::read_brep_from_file;
use solidcore::topology::brep::p1 as bp1;
use solidcore::topology::brep::p10::TopologyEnv;
use solidcore::topology::brep::p2::ArenaNotifyState;
use solidcore::topology::brep::p3;
use solidcore::topology::face::p2 as face2;
use solidcore::topology::topology::NotifyRecords;
use solidcore::topology::{edge, vertex, Brep, EdgeId, FaceId, NamingScheme};
use solidcore::Kernel;

/// The volume at the integration tolerance 1e-9.
fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-9, &attrs).unwrap()
}

fn near(got: f64, want: f64, rel: f64) -> bool {
    (got - want).abs() <= rel * want.abs()
}

/// The corner region of a round's section, r^2 (1 - pi/4), for r 2.
fn corner() -> f64 {
    4.0 * (1.0 - PI / 4.0)
}

/// The vertices of `f`'s edges.
fn face_points(b: &Brep, f: FaceId) -> Vec<Point3> {
    let mut out = Vec::new();
    for e in solidcore::topology::face::p4::edges(b, f, None, false, None).unwrap() {
        let (s, t) = edge::start_end_vertices(b, e).unwrap();
        for v in [s, t].into_iter().flatten() {
            out.push(vertex::point(b, v).unwrap());
        }
    }
    out
}

fn is_plane(b: &Brep, f: FaceId) -> bool {
    face2::surface(b, f)
        .unwrap()
        .unwrap()
        .is_kind_of(Plane::TYPE)
        .unwrap()
}

/// The edge of `b` whose two vertices satisfy `on`.
fn edge_where(b: &Brep, on: impl Fn(Point3) -> bool) -> EdgeId {
    b.edges()
        .ids()
        .find(|&e| {
            let (s, t) = edge::start_end_vertices(b, e).unwrap();
            [s, t]
                .into_iter()
                .flatten()
                .all(|v| on(vertex::point(b, v).unwrap()))
        })
        .unwrap()
}

/// The plate with the boss and its foot round, and the boss's wall.
fn boss_with_foot_round(k: &mut Kernel) -> (Brep, FaceId) {
    let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 10.0).unwrap();
    let boss = create_cylinder(k, Vec3::new(30.0, 20.0, 10.0), 10.0, 10.0).unwrap();
    let mut b = boolean_union(k, plate, boss).unwrap();
    let foot = b
        .edges()
        .ids()
        .find(|&e| {
            let v = edge::start_vertex(&b, e).unwrap().unwrap();
            edge::is_closed(&b, e).unwrap() && (vertex::point(&b, v).unwrap().z - 10.0).abs() < 1e-9
        })
        .unwrap();
    fillet_edges(k, &mut b, &[foot], 2.0, 1, 1, 1.0).unwrap();
    // the wall: the curved face whose vertices are at radius 10 above z 11.9
    let wall = *b
        .face_list()
        .iter()
        .find(|&&f| {
            !is_plane(&b, f)
                && face_points(&b, f).iter().all(|p| {
                    (det::powi(p.x - 30.0, 2) + det::powi(p.y - 20.0, 2)).sqrt() > 9.99
                        && p.z > 11.9
                })
        })
        .unwrap();
    (b, wall)
}

/// 3468's body with the boss's wall moved by `d`: its volume and face count.
fn moved_wall(d: f64) -> (f64, usize) {
    let mut k = Kernel::default();
    let (mut b, wall) = boss_with_foot_round(&mut k);
    let mut ex = OffsetFacesExecutive::new();
    let r = ex.offset_faces(&mut k, &mut b, &[wall], d);
    assert!(r.is_ok(), "{r:?}: {:?} {}", ex.refusal(), ex.reason());
    assert_eq!(ex.followed_blends(), 1);
    assert!(brep_is_manifold_solid(&b).unwrap());
    (volume(&k, &mut b), b.face_list().len())
}

/// The plate and a boss of radius `r` with its r 2 foot round.
fn boss_of(r: f64) -> f64 {
    let centroid = 8.0 * (5.0 / 6.0 - PI / 4.0) / corner();
    24000.0 + PI * r * r * 10.0 + 2.0 * PI * (r + centroid) * corner()
}

#[test]
fn the_formula_is_the_forks() {
    assert!(near(boss_of(11.0), 27863.06545197909, 1e-12));
}

#[test]
fn the_foot_round_follows_the_wall_out() {
    let (v, faces) = moved_wall(1.0);
    assert!(
        near(v, boss_of(11.0), 1e-9),
        "volume {v}, expected {}",
        boss_of(11.0)
    );
    assert_eq!(faces, 9);
}

#[test]
fn the_foot_round_follows_the_wall_in() {
    for (d, r) in [(-1.0, 9.0), (-3.0, 7.0)] {
        let (v, faces) = moved_wall(d);
        assert!(
            near(v, boss_of(r), 1e-9),
            "d {d}: volume {v}, expected {}",
            boss_of(r)
        );
        assert_eq!(faces, 9, "d {d}");
    }
}

#[test]
fn the_top_front_round_follows_the_top() {
    for up in [1.0, -1.0] {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 20.0).unwrap();
        let e = edge_where(&b, |p| p.y.abs() < 1e-6 && (p.z - 20.0).abs() < 1e-6);
        fillet_edges(&mut k, &mut b, &[e], 2.0, 1, 1, 1.0).unwrap();
        let top = *b
            .face_list()
            .iter()
            .find(|&&f| {
                is_plane(&b, f) && face_points(&b, f).iter().all(|p| (p.z - 20.0).abs() < 1e-6)
            })
            .unwrap();
        let mut ex = OffsetFacesExecutive::new();
        let r = ex.offset_faces(&mut k, &mut b, &[top], up);
        assert!(
            r.is_ok(),
            "up {up}: {r:?}: {:?} {}",
            ex.refusal(),
            ex.reason()
        );
        assert_eq!(ex.followed_blends(), 1);
        let want = 2400.0 * (20.0 + up) - 60.0 * corner();
        let v = volume(&k, &mut b);
        assert!(near(v, want, 1e-9), "up {up}: volume {v}, expected {want}");
        assert_eq!(b.face_list().len(), 7, "up {up}");
    }
}

/// `SmApiBrepCopy` of `b` whose caller names the copy's objects in key domain `domain`
/// (`NamingScheme::Caller`, as SolidCraft's bodies and the difftest's SolidCraft cases are).
fn caller_named_copy(k: &mut Kernel, b: &Brep, domain: u64) -> Brep {
    let key = |entity, domain: u64| {
        let r = p3::topology_ref(0, entity);
        ObjectRef {
            type_code: r.type_code,
            key: ObjectKey(domain + r.type_code as u64 * 1_000_000 + (r.key.0 & 0xffff_ffff)),
        }
    };
    let target_key = |entity| key(entity, domain);
    let mut state = ArenaNotifyState::new(&Brep::new());
    let mut env = state.env(None);
    env.key_of = &target_key;
    let copy = p3::api_brep_copy(k, &mut env, Some(b), &|entity| key(entity, 0)).unwrap();
    assert_eq!(copy.naming(), NamingScheme::Caller);
    copy
}

/// tangency-labs/solidcraft#3468's boxes (the `3468-offset-face-next-to-fillet` cases): a
/// 40 x 30 x 20 box with the edge whose vertices satisfy `on_edge` rounded r 3, and the plane
/// face whose vertices satisfy `on_face` moved out by 2, on the box as built or on a copy its
/// caller names (`caller_named`). Its volume and face count.
fn box_face_beside_round(
    on_edge: impl Fn(Point3) -> bool,
    on_face: impl Fn(Point3) -> bool,
    caller_named: bool,
) -> (f64, usize) {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0).unwrap();
    if caller_named {
        b = caller_named_copy(&mut k, &b, 100_000_000);
    }
    let e = edge_where(&b, on_edge);
    fillet_edges(&mut k, &mut b, &[e], 3.0, 1, 1, 1.0).unwrap();
    let face = *b
        .face_list()
        .iter()
        .find(|&&f| is_plane(&b, f) && face_points(&b, f).into_iter().all(&on_face))
        .unwrap();
    let mut ex = OffsetFacesExecutive::new();
    let r = ex.offset_faces(&mut k, &mut b, &[face], 2.0);
    assert!(r.is_ok(), "{r:?}: {:?} {}", ex.refusal(), ex.reason());
    assert_eq!(ex.followed_blends(), 1);
    assert!(brep_is_manifold_solid(&b).unwrap());
    (volume(&k, &mut b), b.face_list().len())
}

/// The box's round follows the face beside it, keeping r 3: the box grows by 2 across the
/// face, less the corner region 3^2 (1 - pi/4) along the round. The fork (tangency-labs/smlib
/// 7178777, `smlib_offset_faces`) takes the round off exactly and builds both, seven faces,
/// within 2e-9 and 7e-10 of these volumes. A body its caller names takes the round off as
/// one named by the kernel: the new sharp edge's curve is owned under the identity its edge
/// has once the curve is installed, which `ValidateGeometry` compares.
#[test]
fn a_box_round_follows_the_face_beside_it() {
    let corner = 9.0 * (1.0 - PI / 4.0);
    for caller_named in [false, true] {
        let side = box_face_beside_round(
            |p| (p.x - 40.0).abs() < 1e-6 && p.y.abs() < 1e-6,
            |p| (p.x - 40.0).abs() < 1e-6,
            caller_named,
        );
        let top = box_face_beside_round(
            |p| p.y.abs() < 1e-6 && (p.z - 20.0).abs() < 1e-6,
            |p| (p.z - 20.0).abs() < 1e-6,
            caller_named,
        );
        for ((v, faces), want, what) in [
            (
                side,
                42.0 * 30.0 * 20.0 - corner * 20.0,
                "the wall beside a vertical round",
            ),
            (
                top,
                40.0 * 30.0 * 22.0 - corner * 40.0,
                "the top beside a top round",
            ),
        ] {
            assert!(
                near(v, want, 1e-9),
                "{what}, caller named {caller_named}: volume {v}, expected {want}"
            );
            assert_eq!(faces, 7, "{what}, caller named {caller_named}");
        }
    }
}

#[test]
fn a_face_without_blends_moves_as_the_local_operation_moves_it() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    let top = *b
        .face_list()
        .iter()
        .find(|&&f| face_points(&b, f).iter().all(|p| (p.z - 10.0).abs() < 1e-6))
        .unwrap();
    let mut ex = OffsetFacesExecutive::new();
    ex.offset_faces(&mut k, &mut b, &[top], 2.0).unwrap();
    assert_eq!(ex.followed_blends(), 0);
    assert_eq!(ex.refusal(), OffsetFacesRefusal::None);
    assert!(near(volume(&k, &mut b), 1200.0, 1e-9));
    assert_eq!(b.face_list().len(), 6);
}

/// A 5 x 4 x 3 block the kernel cut from the part of tangency-labs/solidcraft#17598
/// (`CADGenBench` task 215, imported from STEP; `data/issue_17598_pole_corner_patch.smb`)
/// around a three-sided corner patch: a B-spline whose one side closes to a pole, where
/// two of its edges end, one of them on a plane beside it.
fn pole_corner_block(k: &mut Kernel) -> Brep {
    let data = include_bytes!("data/issue_17598_pole_corner_patch.smb").to_vec();
    let mut attributes = AttributeStore::default();
    let mut records = NotifyRecords::new();
    let key = solidcore::topology::loopuse::notify_ref;
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &key,
        records: &mut records,
        next_key: 1 << 50,
    };
    let mut b = read_brep_from_file(k, Some(data), false, false, &mut env).unwrap();
    b.refresh_cached_topology();
    b
}

/// The faces, edges, vertices and shells of `b`.
fn counts(k: &mut Kernel, b: &Brep) -> (usize, usize, usize, usize) {
    (
        bp1::faces(b, None).unwrap().len(),
        bp1::edges(b, None).unwrap().len(),
        bp1::vertices(b, None).unwrap().len(),
        bp1::shells(k, b, None).unwrap().len(),
    )
}

/// tangency-labs/solidcraft#17598: every face of the block moved by the local operation
/// failed with "a kept edge use, nor its mate, has an offset", whichever face it was. The
/// patch keeps its surface and is rebuilt from its own loops; its edge on the plane runs
/// into the pole at v = 0, and dropped again from the lifted edge its trim curve ended at
/// the pole at v = 0.0113, so its middle no longer matched the original's and the kept
/// edge had no offset. Moving the bottom down 0.2 leaves the patch and every edge as they
/// were, and the block grows by the bottom's area times 0.2: its walls stand square on
/// it (measured 7.6e-10 off).
#[test]
fn a_face_moved_beside_a_corner_patch_with_a_pole_keeps_the_patchs_edges() {
    let mut k = Kernel::default();
    let mut b = pole_corner_block(&mut k);
    assert_eq!(counts(&mut k, &b), (13, 31, 20, 2));
    let bottom: Vec<FaceId> = b
        .face_list()
        .iter()
        .copied()
        .filter(|&f| face_points(&b, f).iter().all(|p| (p.z - 11.0).abs() < 1e-9))
        .collect();
    assert_eq!(bottom.len(), 1);
    assert!(is_plane(&b, bottom[0]));
    let before = volume(&k, &mut b);
    let area = face_area(&k, &mut b, bottom[0], 1e-9).unwrap();
    let mut ex = OffsetFacesExecutive::new();
    ex.offset_faces(&mut k, &mut b, &bottom, 0.2).unwrap();
    assert_eq!(ex.refusal(), OffsetFacesRefusal::None);
    assert!(brep_is_manifold_solid(&b).unwrap());
    assert_eq!(counts(&mut k, &b), (13, 31, 20, 2));
    let got = volume(&k, &mut b);
    let want = before + 0.2 * area;
    assert!(near(got, want, 1e-8), "volume {got}, want {want}");
}

/// A 20 x 20 x 5 plate with a hole r 3 through it, its top moved up 1 by the local
/// operation: the hole's wall keeps its surface and is rebuilt from its own loops, its
/// seam used twice; each use keeps its own trim curve, not the other side's, and the
/// plate is 20 x 20 x 6 less the hole.
#[test]
fn a_top_moved_beside_a_hole_keeps_the_holes_seam() {
    let mut k = Kernel::default();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 5.0).unwrap();
    let tool = create_cylinder(&mut k, Point3::new(10.0, 10.0, -1.0), 3.0, 7.0).unwrap();
    let mut b = boolean_difference(&mut k, plate, tool).unwrap();
    let before = counts(&mut k, &b);
    let top: Vec<FaceId> = b
        .face_list()
        .iter()
        .copied()
        .filter(|&f| face_points(&b, f).iter().all(|p| (p.z - 5.0).abs() < 1e-9))
        .collect();
    assert_eq!(top.len(), 1);
    let mut ex = OffsetFacesExecutive::new();
    ex.offset_faces(&mut k, &mut b, &top, 1.0).unwrap();
    assert!(brep_is_manifold_solid(&b).unwrap());
    assert_eq!(counts(&mut k, &b), before);
    let want = 20.0 * 20.0 * 6.0 - PI * 9.0 * 6.0;
    let got = volume(&k, &mut b);
    assert!(near(got, want, 1e-9), "volume {got}, want {want}");
}

#[test]
fn no_faces_or_no_distance_is_invalid() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
    let f = b.face_list()[0];
    let mut ex = OffsetFacesExecutive::new();
    assert!(ex.offset_faces(&mut k, &mut b, &[], 1.0).is_err());
    assert!(ex.offset_faces(&mut k, &mut b, &[f], 0.0).is_err());
    assert!(ex.offset_faces(&mut k, &mut b, &[f], f64::NAN).is_err());
}

/// A cylinder of radius `radius` and height `height` on the XY plane, its top edge rounded
/// `round`.
fn rim_rounded(k: &mut Kernel, radius: f64, height: f64, round: f64) -> Brep {
    let mut b = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), radius, height).unwrap();
    let rim = b
        .edges()
        .ids()
        .find(|&e| {
            let v = edge::start_vertex(&b, e).unwrap().unwrap();
            edge::is_closed(&b, e).unwrap()
                && (vertex::point(&b, v).unwrap().z - height).abs() < 1e-9
        })
        .unwrap();
    fillet_edges(k, &mut b, &[rim], round, 1, 1, 1.0).unwrap();
    b
}

/// The top of a rim-rounded cylinder at `z`: the plane face there with the most edges (a
/// boss's foot on the round is a plane there too).
fn top_at(b: &Brep, z: f64) -> FaceId {
    b.face_list()
        .iter()
        .copied()
        .filter(|&f| is_plane(b, f) && face_points(b, f).iter().all(|p| (p.z - z).abs() < 1e-9))
        .max_by_key(|&f| face_points(b, f).len())
        .unwrap()
}

/// A cylinder of radius `radius` and height `height`, its top edge rounded `round`: the
/// round leaves out the r x r square at the rim (its centroid at R - r/2) less the quarter
/// disc of the round's section (its centroid at R - r + 4r/(3 pi)), each turned about the
/// axis (Pappus).
fn rim_rounded_volume(radius: f64, height: f64, round: f64) -> f64 {
    let (big, r) = (radius, round);
    PI * big * big * height
        - 2.0
            * PI
            * (r * r * (big - r / 2.0) - (PI * r * r / 4.0) * (big - r + 4.0 * r / (3.0 * PI)))
}

/// What a rim round of radius `round` on a cylinder of radius `radius` leaves out under its
/// top plane, over the part of a region whose angular width at radius rho is `width(rho)`:
/// the integral over rho in [lo, hi] (within the round, R - r <= lo < hi <= R) of
/// (r - sqrt(r^2 - (rho - (R - r))^2)) width(rho) rho, by the midpoint rule after
/// rho = hi - (hi - lo) u^2 (which takes the square-root end at hi out of the integrand).
fn round_gap(radius: f64, round: f64, lo: f64, hi: f64, width: impl Fn(f64) -> f64) -> f64 {
    let inner = radius - round;
    let n = 200_000;
    let mut sum = 0.0;
    for i in 0..n {
        let u = (f64::from(i) + 0.5) / f64::from(n);
        let rho = hi - (hi - lo) * u * u;
        let drho = 2.0 * (hi - lo) * u / f64::from(n);
        let gap = round - (round * round - det::powi(rho - inner, 2)).max(0.0).sqrt();
        sum += gap * width(rho) * rho * drho;
    }
    sum
}

/// A cylinder r 20, 60 high, its rim rounded r 2, with a 4 wide notch cut through the rim
/// at +Y down to z 50 (x in [-2, 2], y from 16 out), its top moved up 2 (#22810). The cut
/// leaves the round in two pieces split at its seam, between the notch's walls, on the top
/// and the cylinder; they come off together, the cylinder continued on itself. The result
/// is the part modelled 2 taller: the rounded cylinder 62 high less the notch, 12 deep
/// inside the round's contact circle (rho 18) and down to the round outside it.
#[test]
fn a_rim_round_a_notch_cuts_follows_the_top() {
    let mut k = Kernel::default();
    let part = rim_rounded(&mut k, 20.0, 60.0, 2.0);
    let notch = create_box(&mut k, Point3::new(-2.0, 16.0, 50.0), 4.0, 6.0, 11.0).unwrap();
    let mut b = boolean_difference(&mut k, part, notch).unwrap();
    let top = top_at(&b, 60.0);
    let mut ex = OffsetFacesExecutive::new();
    let r = ex.offset_faces(&mut k, &mut b, &[top], 2.0);
    assert!(r.is_ok(), "{r:?}: {:?} {}", ex.refusal(), ex.reason());
    assert_eq!(ex.followed_blends(), 2);
    assert!(brep_is_manifold_solid(&b).unwrap());
    // the notch's footprint in the disc: x in [-2, 2], 16 <= y <= sqrt(400 - x^2)
    let footprint = 2.0 * 396f64.sqrt() + 400.0 * det::asin(0.1) - 64.0;
    let gap = round_gap(20.0, 2.0, 18.0, 20.0, |rho| 2.0 * det::asin(2.0 / rho));
    let want = rim_rounded_volume(20.0, 62.0, 2.0) - (12.0 * footprint - gap);
    let got = volume(&k, &mut b);
    assert!(near(got, want, 1e-9), "volume {got}, want {want}");
}

/// The same cylinder with a hole r 2 at x 17 down to z 50, its wall cutting the round (it
/// spans rho 15 to 19 across the contact circle at rho 18), the top moved up 2 (#22810).
/// The round is one face whose top rail and ends the hole's wall cuts: it comes off alone,
/// the hole's wall continued up to the sharp top. The part modelled 2 taller: the rounded
/// cylinder 62 high less the hole, 12 deep but where the round dips under the top.
#[test]
fn a_rim_round_a_hole_cuts_follows_the_top() {
    let mut k = Kernel::default();
    let part = rim_rounded(&mut k, 20.0, 60.0, 2.0);
    let tool = create_cylinder(&mut k, Point3::new(17.0, 0.0, 50.0), 2.0, 11.0).unwrap();
    let mut b = boolean_difference(&mut k, part, tool).unwrap();
    let top = top_at(&b, 60.0);
    let mut ex = OffsetFacesExecutive::new();
    let r = ex.offset_faces(&mut k, &mut b, &[top], 2.0);
    assert!(r.is_ok(), "{r:?}: {:?} {}", ex.refusal(), ex.reason());
    assert_eq!(ex.followed_blends(), 1);
    assert!(brep_is_manifold_solid(&b).unwrap());
    // the hole's angular width at rho: rho^2 + 17^2 - 34 rho cos(phi) <= 4
    let gap = round_gap(20.0, 2.0, 18.0, 19.0, |rho| {
        2.0 * det::acos(((rho * rho + 285.0) / (34.0 * rho)).clamp(-1.0, 1.0))
    });
    let want = rim_rounded_volume(20.0, 62.0, 2.0) - (PI * 4.0 * 12.0 - gap);
    let got = volume(&k, &mut b);
    assert!(near(got, want, 1e-9), "volume {got}, want {want}");
}

/// #18277's script: a cylinder r 1, 3 high, its rim rounded r 0.1, a hole r 0.12 at x 0.85
/// down to z 2 reaching into the round (rho 0.73 to 0.97, the contact circle at 0.9), the
/// top moved up 0.8.
#[test]
fn a_small_hole_into_the_rim_round_follows_the_top_up() {
    let mut k = Kernel::default();
    let part = rim_rounded(&mut k, 1.0, 3.0, 0.1);
    let tool = create_cylinder(&mut k, Point3::new(0.85, 0.0, 2.0), 0.12, 1.5).unwrap();
    let mut b = boolean_difference(&mut k, part, tool).unwrap();
    let top = top_at(&b, 3.0);
    let mut ex = OffsetFacesExecutive::new();
    let r = ex.offset_faces(&mut k, &mut b, &[top], 0.8);
    assert!(r.is_ok(), "{r:?}: {:?} {}", ex.refusal(), ex.reason());
    assert!(brep_is_manifold_solid(&b).unwrap());
    let (c, h) = (0.85, 0.12);
    let gap = round_gap(1.0, 0.1, 0.9, c + h, |rho| {
        2.0 * det::acos(((rho * rho + c * c - h * h) / (2.0 * c * rho)).clamp(-1.0, 1.0))
    });
    let want = rim_rounded_volume(1.0, 3.8, 0.1) - (PI * h * h * 1.8 - gap);
    let got = volume(&k, &mut b);
    assert!(near(got, want, 1e-9), "volume {got}, want {want}");
}

/// #18277's script as SolidCraft runs it: the same part, but the hole off the cylinder's
/// seam. SolidCraft starts a cylinder's circle 0.6131 rad round from +X and puts the hole at
/// +X; here the seam stays at +X and the hole goes round by -0.6131 rad (and to two more
/// places), and its tool stops at the top (z 2 to 3) as the script's does. The round's
/// seam then stays in the face, and splits each of its rails into two edges at the seam's
/// ends: one contact line in two pieces, which the face move took for a blend it could not
/// put back. The part is the one above turned about the axis, so its volume is the same:
/// the rounded cylinder 3.8 high less the hole, 1.8 deep but where the round dips under
/// the top.
#[test]
fn a_small_hole_into_the_rim_round_off_its_seam_follows_the_top_up() {
    let (c, h) = (0.85, 0.12);
    let gap = round_gap(1.0, 0.1, 0.9, c + h, |rho| {
        2.0 * det::acos(((rho * rho + c * c - h * h) / (2.0 * c * rho)).clamp(-1.0, 1.0))
    });
    let want = rim_rounded_volume(1.0, 3.8, 0.1) - (PI * h * h * 1.8 - gap);
    for at in [-0.6131, PI / 2.0, PI] {
        let mut k = Kernel::default();
        let part = rim_rounded(&mut k, 1.0, 3.0, 0.1);
        let centre = Point3::new(c * det::cos(at), c * det::sin(at), 2.0);
        let tool = create_cylinder(&mut k, centre, h, 1.0).unwrap();
        let mut b = boolean_difference(&mut k, part, tool).unwrap();
        let top = top_at(&b, 3.0);
        let mut ex = OffsetFacesExecutive::new();
        let r = ex.offset_faces(&mut k, &mut b, &[top], 0.8);
        assert!(
            r.is_ok(),
            "at {at}: {r:?}: {:?} {}",
            ex.refusal(),
            ex.reason()
        );
        assert_eq!(ex.followed_blends(), 1, "at {at}");
        assert!(brep_is_manifold_solid(&b).unwrap(), "at {at}");
        let got = volume(&k, &mut b);
        assert!(near(got, want, 1e-9), "at {at}: volume {got}, want {want}");
    }
}

/// The rim-rounded cylinder r 20, 60 high, rim round r 2, with `feature` joined on its top
/// (standing across the round's contact circle at rho 18), the top moved by `distance`
/// (#22810): the top's plane with the feature's underside on it.
fn feature_on_the_rim_round_moved(feature: Brep, k: &mut Kernel, distance: f64) -> Brep {
    let part = rim_rounded(k, 20.0, 60.0, 2.0);
    let mut b = boolean_union(k, part, feature).unwrap();
    // the top: of the plane faces at z 60, the largest (the feature's underside past the
    // contact circle lies there too, facing down)
    let at_top: Vec<FaceId> = b
        .face_list()
        .iter()
        .copied()
        .filter(|&f| {
            is_plane(&b, f) && face_points(&b, f).iter().all(|p| (p.z - 60.0).abs() < 1e-9)
        })
        .collect();
    let mut areas: Vec<(f64, FaceId)> = at_top
        .into_iter()
        .map(|f| (face_area(k, &mut b, f, 1e-9).unwrap(), f))
        .collect();
    areas.sort_by(|x, y| y.0.total_cmp(&x.0));
    let top = areas[0].1;
    let mut ex = OffsetFacesExecutive::new();
    let r = ex.offset_faces(k, &mut b, &[top], distance);
    assert!(r.is_ok(), "{r:?}: {:?} {}", ex.refusal(), ex.reason());
    assert_eq!(ex.followed_blends(), 1);
    assert!(brep_is_manifold_solid(&b).unwrap());
    b
}

/// #22810's script: a boss r 2, 5 high, at x 17 on the top of the rim-rounded cylinder (it
/// spans rho 15 to 19 across the round's contact circle at rho 18, its underside overhanging
/// the round past it), the top moved up 2. The result is the part modelled 2 taller with
/// the boss's top where it was: the rounded cylinder 62 high (Pappus, `rim_rounded_volume`)
/// and the boss standing on the plane z 62, 3 high, overhanging the round as before:
/// pi 20^2 62 - 2 pi [r^2 (R - r/2) - (pi r^2/4)(R - r + 4r/(3 pi))] + pi 2^2 3
/// = 77806.037 + 37.699 = 77843.736.
#[test]
fn a_boss_standing_on_the_rim_round_follows_the_top_up() {
    let want = rim_rounded_volume(20.0, 62.0, 2.0) + PI * 4.0 * 3.0;
    assert!(near(want, 77_843.736, 1e-8), "the closed form {want}");
    // on the round's seam (at +X), and turned off it: SolidCraft's script, whose cylinders
    // start their circles 0.6131 rad round from +X, and a quarter turn
    for at in [0.0, -0.6131, PI / 2.0] {
        let mut k = Kernel::default();
        let centre = Point3::new(17.0 * det::cos(at), 17.0 * det::sin(at), 60.0);
        let boss = create_cylinder(&mut k, centre, 2.0, 5.0).unwrap();
        let mut b = feature_on_the_rim_round_moved(boss, &mut k, 2.0);
        let got = volume(&k, &mut b);
        assert!(near(got, want, 1e-9), "at {at}: volume {got}, want {want}");
    }
}

/// The same boss with the top moved down 1: the part modelled 1 lower, the boss 6 high
/// standing on the plane z 59.
#[test]
fn a_boss_standing_on_the_rim_round_follows_the_top_down() {
    let mut k = Kernel::default();
    let boss = create_cylinder(&mut k, Point3::new(17.0, 0.0, 60.0), 2.0, 5.0).unwrap();
    let mut b = feature_on_the_rim_round_moved(boss, &mut k, -1.0);
    let want = rim_rounded_volume(20.0, 59.0, 2.0) + PI * 4.0 * 6.0;
    let got = volume(&k, &mut b);
    assert!(near(got, want, 1e-9), "volume {got}, want {want}");
}

/// A pad 4 x 4, 5 high, x 15 to 19 and y -2 to 2, on the same top (its far corners at rho
/// sqrt(19^2 + 2^2) = 19.1, inside the rim, past the contact circle), the top moved up 2:
/// the rounded cylinder 62 high and the pad 3 high, 16 x 3 = 48.
#[test]
fn a_pad_standing_on_the_rim_round_follows_the_top_up() {
    let mut k = Kernel::default();
    let pad = create_box(&mut k, Point3::new(15.0, -2.0, 60.0), 4.0, 4.0, 5.0).unwrap();
    let mut b = feature_on_the_rim_round_moved(pad, &mut k, 2.0);
    let want = rim_rounded_volume(20.0, 62.0, 2.0) + 48.0;
    let got = volume(&k, &mut b);
    assert!(near(got, want, 1e-9), "volume {got}, want {want}");
}

/// Two pins of radius 0.07 and length 0.14 hanging from the bottom of a 4 x 4 x 1 block
/// (corner at (-2, -2, 0)), their axes at x 1.5 and y -`y` and +`y`, so they overlap in a
/// lens when `y` < 0.07.
fn block_with_two_pins(k: &mut Kernel, y: f64) -> Brep {
    let block = create_box(k, Point3::new(-2.0, -2.0, 0.0), 4.0, 4.0, 1.0).unwrap();
    let pin = create_cylinder(k, Point3::new(1.5, -y, -0.14), 0.07, 0.14).unwrap();
    let other = create_cylinder(k, Point3::new(1.5, y, -0.14), 0.07, 0.14).unwrap();
    let b = boolean_union(k, block, pin).unwrap();
    boolean_union(k, b, other).unwrap()
}

/// The area two circles of radius `r` with centres `2 y` apart have in common (a lens of
/// half-width `sqrt(r^2 - y^2)`): two circular segments of half-angle `acos(y / r)`,
/// 2 r^2 acos(y / r) - 2 y sqrt(r^2 - y^2); none for circles apart (`y` >= `r`).
fn lens(r: f64, y: f64) -> f64 {
    if y >= r {
        return 0.0;
    }
    2.0 * r * r * det::acos(y / r) - 2.0 * y * (r * r - y * y).sqrt()
}

/// tangency-labs/solidcraft#24992: the block's bottom (z 0) moved `d` along its outward
/// normal (down for `d` > 0), the pins staying as they are. The bottom then lies at
/// z -`d`: the block is 4 x 4 x (1 + `d`) and the pins stand 0.14 - `d` below it, their
/// section the two disks less the lens they share:
/// 16 (1 + d) + (0.14 - d) (2 pi r^2 - lens).
fn bottom_moved_past_two_pins(y: f64, d: f64) {
    let r = 0.07;
    let section = 2.0 * PI * r * r - lens(r, y);
    // the kernel SolidCraft runs (every fix on)
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let mut b = block_with_two_pins(&mut k, y);
    let before = volume(&k, &mut b);
    let built = 16.0 + 0.14 * section;
    // the body built is the closed form (the check of the check)
    assert!(
        near(before, built, 1e-9),
        "y {y}: built {before}, want {built}"
    );
    let bottom: Vec<FaceId> = b
        .face_list()
        .iter()
        .copied()
        .filter(|&f| is_plane(&b, f) && face_points(&b, f).iter().all(|p| p.z.abs() < 1e-9))
        .collect();
    assert_eq!(bottom.len(), 1, "y {y}: the block's bottom");
    let mut ex = OffsetFacesExecutive::new();
    let moved = ex.offset_faces(&mut k, &mut b, &bottom, d);
    assert!(
        moved.is_ok(),
        "y {y}, d {d}: {moved:?}: {:?} {}",
        ex.refusal(),
        ex.reason()
    );
    assert!(brep_is_manifold_solid(&b).unwrap(), "y {y}, d {d}");
    let want = 16.0 * (1.0 + d) + (0.14 - d) * section;
    let got = volume(&k, &mut b);
    assert!(
        near(got, want, 1e-9),
        "y {y}, d {d}: volume {got}, want {want}"
    );
}

/// #24992's script: the pins overlap by 0.00001 (y 0.069995) and by 0.000002 (y 0.069999),
/// the bottom moved out 0.07: 17.12 + 0.07 (2 pi 0.07^2 - lens) = 17.122155. The boolean
/// takes pins this close for touching: the bottom's outline round them passes one vertex
/// twice, between the pins, within its tolerance of both. The move split that vertex in two,
/// one per pin, as if the pins' sides moved apart, and the two outlines on the moved bottom
/// then ran along each other: refused as walls that would meet along a line. The sides stay
/// where they are and still touch at the moved bottom, so the vertex stays one.
#[test]
fn a_bottom_moves_out_past_two_pins_overlapping_by_a_hair() {
    let want = 17.12 + 0.07 * (2.0 * PI * 0.0049 - lens(0.07, 0.069995));
    assert!((want - 17.122155).abs() < 1e-6, "the closed form {want}");
    for y in [0.069995, 0.069999] {
        bottom_moved_past_two_pins(y, 0.07);
    }
}

/// The same pins overlapping by 0.00001, the bottom moved in 0.05: the block 4 x 4 x 0.95
/// and the pins 0.19 long.
#[test]
fn a_bottom_moves_in_past_two_pins_overlapping_by_a_hair() {
    bottom_moved_past_two_pins(0.069995, -0.05);
}

/// Beside them, the overlaps and the gap the move already built (0.00002 and 0.0002
/// overlap, 0.00002 apart), which must keep building.
#[test]
fn a_bottom_moves_out_past_two_pins_overlapping_or_apart() {
    for y in [0.06999, 0.0699, 0.07001] {
        bottom_moved_past_two_pins(y, 0.07);
    }
}

/// tangency-labs/solidcraft#25355: the pins touch exactly (y 0.07), side to side along the
/// line x 1.5, y 0, and share no area, so the bottom moved out 0.07 leaves
/// 4 x 4 x 1.07 + 2 pi 0.07^2 0.07 = 17.12 + 0.0021551326 = 17.1221551326 (and moved in 0.05,
/// 16 x 0.95 + 2 pi 0.07^2 0.19). The move was refused before anything changed: the boolean
/// splits each pin's side in two at the touch, so at the touch on the bottom four cylinder
/// faces meet, two pieces of each pin's cylinder, and the extension reach had no bound for a
/// corner of three quadrics unless every two are parallel.
#[test]
fn a_bottom_moves_past_two_pins_that_touch() {
    let want = 17.12 + 0.07 * 2.0 * PI * 0.0049;
    assert!(
        (want - 17.122_155_132_6).abs() < 1e-9,
        "the closed form {want}"
    );
    assert!(
        lens(0.07, 0.07).abs() < 1e-18,
        "touching pins share no area"
    );
    bottom_moved_past_two_pins(0.07, 0.07);
    bottom_moved_past_two_pins(0.07, -0.05);
}

/// #25285's review: a wall across the touch that the operation moves too is checked on its new
/// surface. The touching pins of #25355 with the bottom and the first pin's side (about
/// y -0.07) moved in 0.01: the bottom rises to z 0.01 and that side to radius 0.06, so the
/// pins part by 0.01 at the moved bottom and both stand from z -0.14 to z 0.01, 0.15 long:
/// 16 x 0.99 + 0.15 pi (0.07^2 + 0.06^2) = 15.84 + 0.15 pi 0.0085 = 15.8440055306.
#[test]
fn a_bottom_moved_in_with_one_touching_pins_side_parts_the_pins() {
    let want = 16.0 * 0.99 + 0.15 * PI * (0.0049 + 0.0036);
    assert!(
        (want - 15.844_005_530_6).abs() < 1e-9,
        "the closed form {want}"
    );
    // the kernel SolidCraft runs (every fix on)
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    };
    let mut b = block_with_two_pins(&mut k, 0.07);
    let bottom = b
        .face_list()
        .iter()
        .copied()
        .filter(|&f| is_plane(&b, f) && face_points(&b, f).iter().all(|p| p.z.abs() < 1e-9));
    // the first pin's side: its faces lie at y <= 0, the touch at y 0 included
    let side = b.face_list().iter().copied().filter(|&f| {
        let points = face_points(&b, f);
        !is_plane(&b, f) && points.iter().all(|p| p.y <= 1e-9) && points.iter().any(|p| p.y < -1e-9)
    });
    let moved: Vec<FaceId> = bottom.chain(side).collect();
    assert!(
        moved.len() >= 2,
        "the bottom and the first pin's side: {moved:?}"
    );
    let mut ex = OffsetFacesExecutive::new();
    let done = ex.offset_faces(&mut k, &mut b, &moved, -0.01);
    assert!(done.is_ok(), "{done:?}: {:?} {}", ex.refusal(), ex.reason());
    assert!(brep_is_manifold_solid(&b).unwrap());
    // the pins part, so the moved bottom (z 0.01) is bounded by three loops: the block's
    // outline and one round each pin, which no longer touch
    let top = b
        .face_list()
        .iter()
        .copied()
        .find(|&f| is_plane(&b, f) && face_points(&b, f).iter().all(|p| (p.z - 0.01).abs() < 1e-9))
        .unwrap();
    let fu = face2::upward_faceuse(&b, top).unwrap().unwrap();
    let loops = b.faceuse(fu).unwrap().loopuses.len();
    assert_eq!(loops, 3, "the moved bottom's loops");
    let got = volume(&k, &mut b);
    assert!(near(got, want, 1e-9), "volume {got}, want {want}");
}

/// The area of the disc of radius `r` about the origin that has y < `f`: the disc less the
/// circle's segment past the chord at `f`.
fn disc_behind(r: f64, f: f64) -> f64 {
    if f >= r {
        return PI * r * r;
    }
    r * r * (PI - det::acos(f / r)) + f * (r * r - f * f).sqrt()
}

/// The integral of `area` from `lo` to `hi`, by Simpson's rule in `t` with
/// `z = lo + (hi - lo) (1 - cos t) / 2`, which takes a square root's end smoothly.
fn swept_area(lo: f64, hi: f64, area: impl Fn(f64) -> f64) -> f64 {
    let n = 2000_u32;
    let step = PI / f64::from(n);
    let sum: f64 = (0..=n)
        .map(|i| {
            let t = f64::from(i) * step;
            let z = lo + (hi - lo) * (1.0 - det::cos(t)) / 2.0;
            let weight = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            weight * area(z) * det::sin(t)
        })
        .sum();
    sum * step / 3.0 * (hi - lo) / 2.0
}

/// A cone of radius 25 to 10, 50 high, less the boxes `cuts` (corner and size).
fn cut_cone(k: &mut Kernel, cuts: &[[f64; 6]]) -> Brep {
    let mut b = create_cone(k, Point3::new(0.0, 0.0, 0.0), 25.0, 10.0, 50.0).unwrap();
    for &[x, y, z, l, w, h] in cuts {
        let tool = create_box(k, Point3::new(x, y, z), l, w, h).unwrap();
        b = boolean_difference(k, b, tool).unwrap();
    }
    b
}

/// The plane face of `b` at height `z` moved by `d`: the volume and the number of faces.
fn plane_moved(k: &mut Kernel, b: &mut Brep, z: f64, d: f64) -> (f64, usize) {
    let f = top_at(b, z);
    let mut ex = OffsetFacesExecutive::new();
    let done = ex.offset_faces(k, b, &[f], d);
    assert!(done.is_ok(), "by {d}: {done:?}: {}", ex.reason());
    assert!(brep_is_manifold_solid(b).unwrap(), "by {d}");
    (volume(k, b), b.face_list().len())
}

/// tangency-labs/solidcraft#38156: the cone of [`cut_cone`] with a flat at y = f, x = f or
/// x = -f (the seam lies at +x), its top moved up by d. The radius at z is 25 - 0.3 z, so the
/// top leaves the flat at z = (25 - f) / 0.3 and the flat ends there in a tip. The part is the
/// cone 50 + d high cut by the same box: the disc behind the flat, over the height. Past the tip
/// it has four faces: the cone, the top, the bottom and the flat. (Short of it the move is the
/// local operation's, which keeps the cone in two faces at its seam.)
#[test]
fn a_cones_top_moved_past_a_flat_leaves_the_flat_in_a_tip() {
    for (f, d) in [
        (8.0, 5.0),
        (8.0, 12.0),
        (8.0, 16.0),
        (8.0, 20.0),
        (6.64, 12.0),
        (5.0, 20.0),
    ] {
        let tip: f64 = (25.0 - f) / 0.3;
        let end = 50.0 + d;
        let area = |z: f64| disc_behind(25.0 - 0.3 * z, f);
        let want = swept_area(0.0, tip.min(end), area) + swept_area(tip.min(end), end, area);
        for (side, cut) in [
            ("y", [-40.0, f, -5.0, 80.0, 80.0, 80.0]),
            ("-x", [-80.0 - f, -40.0, -5.0, 80.0, 80.0, 80.0]),
            ("x", [f, -40.0, -5.0, 80.0, 80.0, 80.0]),
        ] {
            // (a top that still reaches the flat beside the seam is another case)
            if side == "x" && tip > end {
                continue;
            }
            let mut k = Kernel::default();
            let mut b = cut_cone(&mut k, &[cut]);
            let (got, faces) = plane_moved(&mut k, &mut b, 50.0, d);
            assert!(
                near(got, want, 1e-8),
                "{side} {f} by {d}: {got}, want {want}"
            );
            if tip < end {
                assert_eq!(faces, 4, "{side} {f} by {d}");
            }
        }
    }
}

/// tangency-labs/solidcraft#38156, the parts beside it, each top moved from 50 to 66:
/// - a flat that starts at z = 20 on a shelf: the whole disc up to 20, then as above;
/// - two flats, at y = 8 and y = -8: twice the disc behind one, less the whole disc;
/// - a hole of radius 2 down the axis: as above less 4 pi 66.
#[test]
fn a_cones_top_moved_past_a_shelf_two_flats_or_beside_a_hole() {
    let radius = |z: f64| 25.0 - 0.3 * z;
    let tip = 17.0 / 0.3;
    let whole = |z: f64| PI * radius(z) * radius(z);
    let one = |z: f64| disc_behind(radius(z), 8.0);
    let two = |z: f64| 2.0 * one(z) - whole(z);
    let flat = [-40.0, 8.0, -5.0, 80.0, 80.0, 80.0];

    let mut k = Kernel::default();
    let mut b = cut_cone(&mut k, &[[-40.0, 8.0, 20.0, 80.0, 80.0, 80.0]]);
    let (got, faces) = plane_moved(&mut k, &mut b, 50.0, 16.0);
    let above = swept_area(tip, 66.0, whole);
    let want = swept_area(0.0, 20.0, whole) + swept_area(20.0, tip, one) + above;
    assert!(near(got, want, 1e-8), "a shelf: {got}, want {want}");
    assert_eq!(faces, 5, "a shelf");

    let mut b = cut_cone(&mut k, &[flat, [-40.0, -88.0, -5.0, 80.0, 80.0, 80.0]]);
    let (got, _) = plane_moved(&mut k, &mut b, 50.0, 16.0);
    let want = swept_area(0.0, tip, two) + above;
    assert!(near(got, want, 1e-8), "two flats: {got}, want {want}");

    let b = cut_cone(&mut k, &[flat]);
    let drill = create_cylinder(&mut k, Point3::new(0.0, 0.0, -5.0), 2.0, 60.0).unwrap();
    let mut b = boolean_difference(&mut k, b, drill).unwrap();
    let (got, faces) = plane_moved(&mut k, &mut b, 50.0, 16.0);
    let want = swept_area(0.0, tip, one) + above - PI * 4.0 * 66.0;
    assert!(near(got, want, 1e-8), "a hole: {got}, want {want}");
    assert_eq!(faces, 5, "a hole");
}

/// tangency-labs/solidcraft#38156: the same cone and flat with a pin of radius 3 on its top, which
/// moves from 50 to 66. It closes over a pin 1, 3 or 10 high: the part is the one without a pin.
/// A pin 20 high stands out of the new top by 4: 36 pi more.
#[test]
fn a_cones_top_moved_past_a_flat_closes_over_a_pin_it_passes() {
    let radius = |z: f64| 25.0 - 0.3 * z;
    let tip = 17.0 / 0.3;
    let bare = swept_area(0.0, tip, |z| disc_behind(radius(z), 8.0))
        + swept_area(tip, 66.0, |z| PI * radius(z) * radius(z));
    for (high, want) in [
        (1.0, bare),
        (3.0, bare),
        (10.0, bare),
        (20.0, bare + 36.0 * PI),
    ] {
        let mut k = Kernel::default();
        let cone = cut_cone(&mut k, &[[-40.0, 8.0, -5.0, 80.0, 80.0, 80.0]]);
        let foot = Point3::new(0.0, -2.0, 45.0);
        let pin = create_cylinder(&mut k, foot, 3.0, 5.0 + high).unwrap();
        let mut b = boolean_union(&mut k, cone, pin).unwrap();
        let (got, _) = plane_moved(&mut k, &mut b, 50.0, 16.0);
        assert!(near(got, want, 1e-8), "{high} high: {got}, want {want}");
    }
}

/// The same (#38156) with a tube of radius 3 and bore 2, 20 high, on the top. Moved by 16 the top
/// goes round it, whole: 4 mm of it stand out, and the bore stays open down to the old top at 50.
/// With a hole across it, a slot in it or a step on it below the new top, the piece would fill the
/// bore, so the move is refused, naming the reach of the flat (6.666, as below). So is a pin with a
/// step on the way, whose thinner end would stand in a gap.
#[test]
fn a_cones_top_moved_past_a_flat_never_fills_the_bore_of_a_tube_on_it() {
    let radius = |z: f64| 25.0 - 0.3 * z;
    let tip = 17.0 / 0.3;
    let bare = swept_area(0.0, tip, |z| disc_behind(radius(z), 8.0))
        + swept_area(tip, 66.0, |z| PI * radius(z) * radius(z));
    let round = |k: &mut Kernel, r: f64, z: f64, high: f64| {
        create_cylinder(k, Point3::new(0.0, -2.0, z), r, high).unwrap()
    };
    for kind in ["plain", "cross hole", "slot", "step", "stepped pin"] {
        let mut k = Kernel::default();
        let mut tube = match kind {
            "step" | "stepped pin" => {
                let (wide, thin) = (
                    round(&mut k, 3.0, 45.0, 10.0),
                    round(&mut k, 2.5, 50.0, 20.0),
                );
                boolean_union(&mut k, wide, thin).unwrap()
            }
            _ => round(&mut k, 3.0, 45.0, 25.0),
        };
        if kind != "stepped pin" {
            let bore = round(&mut k, 2.0, 50.0, 30.0);
            tube = boolean_difference(&mut k, tube, bore).unwrap();
        }
        // a square hole through both walls, or a slot down from the tube's end through one
        let cut = match kind {
            "cross hole" => Some([-0.5, -10.0, 57.0, 1.0, 20.0, 2.0]),
            "slot" => Some([-0.5, -2.0, 57.0, 1.0, 20.0, 20.0]),
            _ => None,
        };
        if let Some([x, y, z, dx, dy, dz]) = cut {
            let tool = create_box(&mut k, Point3::new(x, y, z), dx, dy, dz).unwrap();
            tube = boolean_difference(&mut k, tube, tool).unwrap();
        }
        let cone = cut_cone(&mut k, &[[-40.0, 8.0, -5.0, 80.0, 80.0, 80.0]]);
        let mut b = boolean_union(&mut k, cone, tube).unwrap();
        if kind == "plain" {
            let (got, _) = plane_moved(&mut k, &mut b, 50.0, 16.0);
            let want = bare + PI * (9.0 * 4.0 - 4.0 * 20.0);
            assert!(near(got, want, 1e-8), "{got}, want {want}");
            continue;
        }
        let f = top_at(&b, 50.0);
        let mut ex = OffsetFacesExecutive::new();
        assert!(
            ex.offset_faces(&mut k, &mut b, &[f], 16.0).is_err(),
            "{kind}"
        );
        assert!(
            ex.reason().contains("after 6.666 mm"),
            "{kind}: {}",
            ex.reason()
        );
    }
}

/// tangency-labs/solidcraft#38156, inward: a block of 80 x 80 from z = -20 to 50 with a pocket
/// of radius 10 at z = 0 to 25 at z = 50, flat at y = 8, its floor sunk by 10. The radius at z
/// is 10 + 0.3 z, so the floor leaves the flat at z = -2 / 0.3.
#[test]
fn a_tapered_pockets_floor_sunk_past_a_flat_leaves_the_flat_in_a_tip() {
    let mut k = Kernel::default();
    let block = create_box(&mut k, Point3::new(-40.0, -40.0, -20.0), 80.0, 80.0, 70.0).unwrap();
    let plug = create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 25.0, 50.0).unwrap();
    let beyond = create_box(&mut k, Point3::new(-40.0, 8.0, -5.0), 80.0, 80.0, 80.0).unwrap();
    let plug = boolean_difference(&mut k, plug, beyond).unwrap();
    let mut b = boolean_difference(&mut k, block, plug).unwrap();
    let (got, faces) = plane_moved(&mut k, &mut b, 0.0, -10.0);
    let area = |z: f64| disc_behind(10.0 + 0.3 * z, 8.0);
    let tip = -2.0 / 0.3;
    let want = 448_000.0 - swept_area(-10.0, tip, area) - swept_area(tip, 50.0, area);
    assert!(near(got, want, 1e-8), "{got}, want {want}");
    assert_eq!(faces, 9);
}

/// tangency-labs/solidcraft#38156: past the cone's own tip (at 25 / 0.3 = 83.33, 33.33 above
/// the top) there is no top to make, and the refusal names how far the top still reaches the
/// flat: 17 / 0.3 - 50 = 6.666.
#[test]
fn a_cones_top_moved_past_its_tip_is_refused_naming_the_reach_of_its_flat() {
    let mut k = Kernel::default();
    let mut b = cut_cone(&mut k, &[[-40.0, 8.0, -5.0, 80.0, 80.0, 80.0]]);
    let f = top_at(&b, 50.0);
    let mut ex = OffsetFacesExecutive::new();
    assert!(ex.offset_faces(&mut k, &mut b, &[f], 40.0).is_err());
    assert!(ex.reason().contains("after 6.666 mm"), "{}", ex.reason());
}

/// The area of the disc of radius `r` about the origin that has x < `f` and y < `g`. With the
/// corner (`f`, `g`) in the disc: the sector round from the flat y = g to x = f, and the two
/// triangles on each side of the corner's line. With it outside, the flats cut off two segments
/// that do not overlap.
fn disc_in_corner(r: f64, f: f64, g: f64) -> f64 {
    if f * f + g * g >= r * r {
        return disc_behind(r, f) + disc_behind(r, g) - PI * r * r;
    }
    let sector = (PI - det::acos(f / r) + det::asin(g / r)) * r * r / 2.0;
    sector + f * (r * r - f * f).sqrt() / 2.0 + g * (r * r - g * g).sqrt() / 2.0 + f * g
}

/// tangency-labs/solidcraft#38686: the cone of [`cut_cone`] flat at x = 5 and at y = 5. Its top's
/// corner at (5, 5) leaves the cone at 25 - 0.3 z = 5 sqrt 2, 9.763 above the top. From there the
/// cone comes back between the flats: six faces with the bottom, where the old move kept the
/// corner sharp (24494.553 at 12 and 24898.918 at 16, too much).
#[test]
fn a_cones_top_moved_past_the_corner_of_two_flats_keeps_the_cone_between_them() {
    let out = (25.0 - 50.0_f64.sqrt()) / 0.3;
    let area = |z: f64| disc_in_corner(25.0 - 0.3 * z, 5.0, 5.0);
    for d in [5.0, 9.0, 12.0, 16.0] {
        let end = 50.0 + d;
        let want = swept_area(0.0, out.min(end), area) + swept_area(out.min(end), end, area);
        let mut k = Kernel::default();
        let mut b = cut_cone(
            &mut k,
            &[
                [5.0, -40.0, -5.0, 80.0, 80.0, 80.0],
                [-40.0, 5.0, -5.0, 80.0, 80.0, 80.0],
            ],
        );
        let (got, _) = plane_moved(&mut k, &mut b, 50.0, d);
        assert!(near(got, want, 1e-8), "by {d}: {got}, want {want}");
    }
}

/// tangency-labs/solidcraft#38686: the same cone flat at x = 5 with a hole of radius 2 about
/// (5, 0), which the flat runs into: the top's edge on the flat ends on the hole at (5, 2) and
/// (5, -2), and both corners leave the cone at 25 - 0.3 z = sqrt 29, 15.383 above the top. The
/// flat ends there and the cone runs on to the hole. As the same part made at its full height.
#[test]
fn a_cones_top_moved_past_a_flat_that_cuts_a_hole_ends_on_the_hole() {
    let mut k = Kernel::default();
    let b = cut_cone(&mut k, &[[5.0, -40.0, -5.0, 80.0, 80.0, 80.0]]);
    let drill = create_cylinder(&mut k, Point3::new(5.0, 0.0, -5.0), 2.0, 60.0).unwrap();
    let mut b = boolean_difference(&mut k, b, drill).unwrap();
    let (got, _) = plane_moved(&mut k, &mut b, 50.0, 17.0);
    // the same part made at its full height
    let mut whole = create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), 25.0, 4.9, 67.0).unwrap();
    let beyond = create_box(&mut k, Point3::new(5.0, -40.0, -5.0), 80.0, 80.0, 80.0).unwrap();
    whole = boolean_difference(&mut k, whole, beyond).unwrap();
    let drill = create_cylinder(&mut k, Point3::new(5.0, 0.0, -5.0), 2.0, 80.0).unwrap();
    let mut whole = boolean_difference(&mut k, whole, drill).unwrap();
    let want = volume(&k, &mut whole);
    assert!(near(got, want, 1e-8), "{got}, want {want}");
}

/// tangency-labs/solidcraft#38686: at the sunk floor of a tapered pocket with a post on it that a
/// flat side runs into, the piece is not made: the move past the place is refused, naming how far
/// the floor can go, where it was built wrong. The pocket's radius is 10 + 0.3 z, and the corners
/// at (5, 2) and (5, -2) leave it at sqrt 29, 15.383 below the floor.
#[test]
fn a_pockets_floor_with_a_post_moved_past_its_corner_is_refused_naming_the_reach() {
    let mut k = Kernel::default();
    let block = create_box(&mut k, Point3::new(-40.0, -40.0, -30.0), 80.0, 80.0, 80.0).unwrap();
    let plug = create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 25.0, 50.0).unwrap();
    let beyond = create_box(&mut k, Point3::new(5.0, -40.0, -5.0), 80.0, 80.0, 80.0).unwrap();
    let plug = boolean_difference(&mut k, plug, beyond).unwrap();
    let post = create_cylinder(&mut k, Point3::new(5.0, 0.0, -5.0), 2.0, 80.0).unwrap();
    let plug = boolean_difference(&mut k, plug, post).unwrap();
    let mut b = boolean_difference(&mut k, block, plug).unwrap();
    let f = top_at(&b, 0.0);
    let mut ex = OffsetFacesExecutive::new();
    assert!(ex.offset_faces(&mut k, &mut b, &[f], -16.0).is_err());
    assert!(ex.reason().contains("after 15.382 mm"), "{}", ex.reason());
}

/// tangency-labs/solidcraft#38686: the cone of [`cut_cone`] with a notch past x = 4 and y = 3,
/// whose corner leaves the cone at 25 - 0.3 z = 5, 16.67 above the top, and with a slot past
/// x = 4 from y = -3 to 3, whose two corners do so there too. Each top moves from 50 to 68, where
/// the radius is 4.6. Above that place the notch takes nothing more; the slot is wider than the
/// cone is past its end wall, so it takes all past x = 4. The notch is the disc less itself behind
/// either flat; the slot is what is past x = 4 less two such notches, at y = 3 and at y = -3.
#[test]
fn a_cones_top_moved_past_a_notch_or_a_slot_closes_over_it() {
    let whole = |r: f64| PI * r * r;
    // past x = 4 and y = 3, and past x = 4 with y between -3 and 3
    let notch =
        |r: f64| whole(r) - disc_behind(r, 4.0) - disc_behind(r, 3.0) + disc_in_corner(r, 4.0, 3.0);
    let slot = |r: f64| whole(r) - disc_behind(r, 4.0) - 2.0 * notch(r);
    let past_end = |r: f64| whole(r) - disc_behind(r, 4.0);
    let out = 20.0 / 0.3;
    let cone = swept_area(0.0, 68.0, |z| whole(25.0 - 0.3 * z));
    for (what, cut, gone) in [
        (
            "a notch",
            [4.0, 3.0, -5.0, 80.0, 80.0, 80.0],
            swept_area(0.0, out, |z| notch(25.0 - 0.3 * z)),
        ),
        (
            "a slot",
            [4.0, -3.0, -5.0, 80.0, 6.0, 80.0],
            swept_area(0.0, out, |z| slot(25.0 - 0.3 * z))
                + swept_area(out, 68.0, |z| past_end(25.0 - 0.3 * z)),
        ),
    ] {
        let mut k = Kernel::default();
        let mut b = cut_cone(&mut k, &[cut]);
        let (got, _) = plane_moved(&mut k, &mut b, 50.0, 18.0);
        let want = cone - gone;
        assert!(near(got, want, 1e-8), "{what}: {got}, want {want}");
    }
}

/// The same (#38686) where a square hole through the top runs out of the cone's side: the hole
/// of side a stands at -(x + a) .. -x and y = -a/2 .. a/2, and the top's new disc is wider than
/// where the hole's two outer corners leave the cone. The part is the raised cone cut by the
/// same box.
#[test]
fn a_cones_top_moved_past_a_square_hole_that_runs_out_of_its_side() {
    for (r0, r1, h, x, a, d) in [
        (16.8, 6.95, 26.96, 1.187, 2.545, 8.883),
        (11.64, 7.45, 19.64, 3.043, 3.639, 17.213),
        (11.02, 5.52, 20.4, 1.547, 2.573, 12.163),
    ] {
        let mut k = Kernel::default();
        let mut holed = |top: f64, height: f64| {
            let cone = create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), r0, top, height).unwrap();
            let at = Point3::new(-x - a, -a / 2.0, -50.0);
            let tool = create_box(&mut k, at, a, a, 250.0).unwrap();
            boolean_difference(&mut k, cone, tool).unwrap()
        };
        let mut b = holed(r1, h);
        let mut raised = holed(r1 + (r1 - r0) / h * d, h + d);
        let want = volume(&k, &mut raised);
        let (got, _) = plane_moved(&mut k, &mut b, h, d);
        assert!(near(got, want, 1e-8), "{x}: {got}, want {want}");
    }
}

/// The same (#38686) where a flat ends between two others. The cone of [`cut_cone`] has two
/// upright flats at 4 from its axis, 50 degrees to either side of +y, which meet at
/// y = 4 / cos 50 = 6.223, and between them a flat y = 5 + (z - 50) / 5 that leans out. The top's
/// edge on it closes where it reaches 6.223, at z = 56.114. From there the top has the corner of
/// the two upright flats, which itself leaves the cone (25 - 0.3 z = 6.223) at z = 62.59. The part
/// is the raised cone cut by the same three planes.
#[test]
fn a_cones_top_moved_past_the_end_of_a_flat_between_two_flats() {
    for d in [5.0, 8.0, 12.0, 14.0] {
        let mut k = Kernel::default();
        let mut cut = |height: f64| {
            let origin = Point3::new(0.0, 0.0, 0.0);
            let mut b = create_cone(&mut k, origin, 25.0, 25.0 - 0.3 * height, height).unwrap();
            let (sin, cos) = (
                det::sin(50.0_f64.to_radians()),
                det::cos(50.0_f64.to_radians()),
            );
            for (out, on) in [
                (
                    Vec3::new(sin, cos, 0.0),
                    Vec3::new(4.0 * sin, 4.0 * cos, 0.0),
                ),
                (
                    Vec3::new(-sin, cos, 0.0),
                    Vec3::new(-4.0 * sin, 4.0 * cos, 0.0),
                ),
                (Vec3::new(0.0, 5.0, -1.0), Vec3::new(0.0, 5.0, 50.0)),
            ] {
                // a block of side 400 on the outer side of the plane
                let z = out.unitize().unwrap();
                let x = Vec3::new(0.0, 0.0, 1.0).cross(z).unitize().unwrap();
                let y = z.cross(x);
                let mut frame = Axis2Placement::default();
                frame.set_canonical(on - (x + y) * 200.0, x, y).unwrap();
                let tool = create_box_on(&mut k, &frame, 400.0, 400.0, 400.0).unwrap();
                b = boolean_difference(&mut k, b, tool).unwrap();
            }
            b
        };
        let (mut b, mut raised) = (cut(50.0), cut(50.0 + d));
        let want = volume(&k, &mut raised);
        let (got, _) = plane_moved(&mut k, &mut b, 50.0, d);
        assert!(near(got, want, 1e-8), "by {d}: {got}, want {want}");
    }
}
