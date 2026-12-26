//! WR-605 (the fork's tangency-labs/smlib 52bfef0): `SmBrep::DeleteFilletFace` takes a
//! four-sided fillet only (`SmFilletRemoval::CollectFilletTopology`), so a round all the
//! way round a boss's foot, whose rails are closed edges with one vertex each and no
//! ends, cannot be removed. The fork's `SmRingFilletRemoval` (formerly the opt-in
//! `UpstreamFixes::fillet_removal_takes_ring_fillets`, now the only path) removes it: the
//! sharp edge is the intersection of the plate's top and the boss's wall (the circle r 10), and the body is the plate and the
//! boss again, 24000 + 1000 pi = 27141.592653590, eight faces, check clean. The fork's
//! probe gave the same. As 661f79c (WR-607), the shells are joined by the glue instead of
//! `JoinShellsAtVertex`. A copy its caller names (`NamingScheme::Caller`) gives the same, check clean.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::math::det;

#[path = "support/offset_fixture.rs"]
mod offset_fixture;

use offset_fixture::volume;
use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::blend::fillet_removal::delete_fillet_face;
use solidcore::blend::fillet_removal::ring::RingFilletRemoval;
use solidcore::boolean::api_brep::{boolean_intersection, boolean_union};
use solidcore::geom::attribute::ObjectKey;
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::object::ObjectRef;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_primitives::{
    create_box, create_cylinder, create_sphere, create_torus,
};
use solidcore::query::api_queries::brep_is_manifold_solid;
use solidcore::surface::plane::Plane;
use solidcore::surface::surface::SurfaceKind;
use solidcore::topology::brep::is_outward_solid;
use solidcore::topology::brep::p2::ArenaNotifyState;
use solidcore::topology::brep::p3;
use solidcore::topology::brep::seam_turn::turn_seam;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::face::p2 as face2;
use solidcore::topology::{edge, vertex, Brep, EdgeId, FaceId, NamingScheme};
use solidcore::Kernel;

/// 24000 + 1000 pi: the 60 x 40 x 10 plate and the boss r 10, 10 high.
const PLATE_AND_BOSS: f64 = 24000.0 + 1000.0 * std::f64::consts::PI;

/// The plate with the boss on it at (30, 20), the boss's foot rounded r 2.
fn boss_with_foot_round(k: &mut Kernel) -> Brep {
    let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 10.0).unwrap();
    let boss = create_cylinder(k, Vec3::new(30.0, 20.0, 10.0), 10.0, 10.0).unwrap();
    let mut b = boolean_union(k, plate, boss).unwrap();
    // the foot: the closed edge at z 10
    let foot = b
        .edges()
        .ids()
        .find(|&e| {
            let v = edge::start_vertex(&b, e).unwrap().unwrap();
            edge::is_closed(&b, e).unwrap() && (vertex::point(&b, v).unwrap().z - 10.0).abs() < 1e-9
        })
        .unwrap();
    fillet_edges(k, &mut b, &[foot], 2.0, 1, 1, 1.0).unwrap();
    b
}

/// `SmApiBrepCopy` of `b` whose caller names the copy's objects in key domain `domain`
/// (`NamingScheme::Caller`, as SolidCraft's bodies are).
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

/// The round: the face that is neither a plane nor on the boss's wall's cylinder
/// (radius 10 at its points at z 15).
fn round(b: &Brep) -> FaceId {
    let curved: Vec<FaceId> = b
        .face_list()
        .iter()
        .copied()
        .filter(|&f| {
            !face2::surface(b, f)
                .unwrap()
                .unwrap()
                .is_kind_of(Plane::TYPE)
                .unwrap()
        })
        .collect();
    // the wall reaches z 20, the round stays below 12
    *curved
        .iter()
        .find(|&&f| vertex_heights(b, f).iter().all(|&z| z < 12.0 + 1e-9))
        .unwrap()
}

/// The heights of the vertices of `f`'s edges.
fn vertex_heights(b: &Brep, f: FaceId) -> Vec<f64> {
    let edges = solidcore::topology::face::p4::edges(b, f, None, false, None).unwrap();
    let mut out = Vec::new();
    for e in edges {
        let (s, t) = edge::start_end_vertices(b, e).unwrap();
        for v in [s, t].into_iter().flatten() {
            out.push(vertex::point(b, v).unwrap().z);
        }
    }
    out
}

/// `DeleteFilletFace` of the boss's foot round.
fn remove_round() -> (Kernel, Brep, solidcore::Result<()>, usize) {
    let mut k = Kernel::default();
    let mut b = boss_with_foot_round(&mut k);
    let faces_before = b.face_list().len();
    let f = round(&b);
    b.set_editing_enabled(true);
    let r = delete_fillet_face(&mut k, &mut b, f, None);
    (k, b, r, faces_before)
}

/// The removal succeeded and gave the plate and the boss back.
fn assert_plate_and_boss(k: &mut Kernel, b: &mut Brep) {
    assert_eq!(b.face_list().len(), 8);
    assert!(brep_is_manifold_solid(b).unwrap());
    let v = volume(k, b).unwrap();
    assert!(
        (v - PLATE_AND_BOSS).abs() <= 1e-6 * PLATE_AND_BOSS,
        "volume {v}, expected {PLATE_AND_BOSS}"
    );
    let lines = check_brep(k, b, CheckLevel::Level2).unwrap().lines();
    assert!(lines.is_empty(), "{lines:?}");
}

#[test]
fn ring_fillet_is_removed_to_the_sharp_edge() {
    let (mut k, mut b, r, _) = remove_round();
    r.unwrap();
    assert_plate_and_boss(&mut k, &mut b);
}

/// On a copy its caller names, the sharp edge's and the side edges' new curves are owned
/// under the identity each edge has once its curve is installed, which the check compares.
#[test]
fn ring_fillet_is_removed_on_a_body_its_caller_names() {
    let mut k = Kernel::default();
    let rounded = boss_with_foot_round(&mut k);
    let mut b = caller_named_copy(&mut k, &rounded, 100_000_000);
    let f = round(&b);
    b.set_editing_enabled(true);
    delete_fillet_face(&mut k, &mut b, f, None).unwrap();
    assert_plate_and_boss(&mut k, &mut b);
}

/// T-7756: the boss's wall with its seam turned `quarters` quarter turns (exact axes) after the
/// foot was rounded (as a fillet at a pipe's other end rebuilds its wall): the wall's new seam
/// meets the round's lower rail away from the round's own seam and splits it in two arcs. The
/// removal joins the two arcs once the round has gone and gives the plate and the boss back,
/// 24000 + 1000 pi, eight faces, check clean, as for the rail in one piece.
fn remove_round_with_wall_seam_turned(quarters: u32) {
    let mut k = Kernel::default();
    let mut b = boss_with_foot_round(&mut k);
    let f = round(&b);
    // the boss's wall: on a cylinder, its points above the round (to z 20)
    let wall = b
        .face_list()
        .iter()
        .copied()
        .find(|&g| {
            g != f
                && matches!(
                    face2::surface(&b, g).unwrap().unwrap().kind(),
                    SurfaceKind::Cone(_)
                )
        })
        .unwrap();
    let surface = face2::surface(&b, wall).unwrap().unwrap().clone();
    let SurfaceKind::Cone(cone) = surface.kind() else {
        panic!("the wall is a cylinder");
    };
    let from = *cone.rev().position();
    let (ex, ey) = (from.x_axis(), from.y_axis());
    let x = match quarters % 4 {
        1 => ey,
        2 => -ex,
        3 => -ey,
        _ => panic!("a turn off the seam"),
    };
    let to = Axis2Placement::new(from.origin(), x, from.z_axis().cross(x));
    let mut turned = surface.clone();
    turned
        .transform(&k, &Axis2Placement::from_to(&from, &to), None)
        .unwrap();
    b.set_editing_enabled(true);
    turn_seam(&mut k, &mut b, wall, turned).unwrap();
    b.refresh_cached_topology();

    // the round's lower rail is now two open edges against the wall
    let split: Vec<EdgeId> = solidcore::topology::face::p4::edges(&b, f, None, false, None)
        .unwrap()
        .into_iter()
        .filter(|&e| {
            edge::faces(&b, e, None).unwrap().contains(&wall) && !edge::is_closed(&b, e).unwrap()
        })
        .collect();
    assert_eq!(
        split.len(),
        2,
        "the lower rail split at the wall's seam: {split:?}"
    );
    assert!(RingFilletRemoval::is_ring(&k, &mut b, Some(f), 2.0).unwrap());

    delete_fillet_face(&mut k, &mut b, f, None).unwrap();
    assert_plate_and_boss(&mut k, &mut b);
}

#[test]
fn ring_fillet_is_removed_when_its_rail_is_split_at_the_walls_seam() {
    remove_round_with_wall_seam_turned(1);
}

/// A half turn: the joined rail starts opposite the other rail's start, so their middles are
/// half a turn apart and their tangents there point opposite ways though the rails run the
/// same way round. The rails' directions are compared across from each other.
#[test]
fn ring_fillet_is_removed_when_its_rail_is_split_half_a_turn_round() {
    remove_round_with_wall_seam_turned(2);
}

#[test]
fn ring_fillet_is_removed_when_its_rail_is_split_three_quarters_round() {
    remove_round_with_wall_seam_turned(3);
}

/// The one closed edge whose vertex lies at this radius and height.
fn rim(b: &Brep, radius: f64, z: f64) -> EdgeId {
    let rims: Vec<_> = b
        .edge_list()
        .iter()
        .copied()
        .filter(|&e| {
            if !edge::is_closed(b, e).unwrap() {
                return false;
            }
            let v = edge::start_vertex(b, e).unwrap().unwrap();
            let p = vertex::point(b, v).unwrap();
            (p.z - z).abs() < 1e-6 && (det::hypot(p.x, p.y) - radius).abs() < 1e-6
        })
        .collect();
    let [edge] = rims.as_slice() else {
        panic!("expected one rim of radius {radius} at z {z}, got {rims:?}");
    };
    *edge
}

fn round_and_restore_rim(
    k: &mut Kernel,
    b: &mut Brep,
    radius: f64,
    z: f64,
    fillet_radius: f64,
    expected_volume: f64,
) {
    let faces = b.face_list().len();
    let sharp = rim(b, radius, z);
    fillet_edges(k, b, &[sharp], fillet_radius, 1, 1, 1.0).unwrap();
    let rounds: Vec<_> = b
        .face_list()
        .to_vec()
        .into_iter()
        .filter(|&f| RingFilletRemoval::is_ring(k, b, Some(f), 2.0).unwrap())
        .collect();
    let [round] = rounds.as_slice() else {
        panic!("expected one ring fillet, got {rounds:?}");
    };
    assert!(volume(k, b).unwrap() < expected_volume - 0.1);

    b.set_editing_enabled(true);
    delete_fillet_face(k, b, *round, None).unwrap();

    assert_eq!(b.face_list().len(), faces);
    assert!(is_outward_solid(k, b).unwrap());
    assert!(edge::is_manifold(b, rim(b, radius, z)).unwrap());
    let lines = check_brep(k, b, CheckLevel::Level2).unwrap().lines();
    assert!(lines.is_empty(), "{lines:?}");
    let measured = volume(k, b).unwrap();
    assert!(
        (measured - expected_volume).abs() <= 1e-6,
        "volume {measured}, expected {expected_volume}"
    );
}

/// The spherical seam ends on the round. The sharp rim is below that end.
#[test]
fn ring_fillet_is_removed_beside_a_spherical_seam() {
    let mut k = Kernel::default();
    let stem = create_cylinder(&mut k, Point3::ZERO, 4.0, 6.0).unwrap();
    let sphere = create_sphere(&mut k, Point3::new(0.0, 0.0, 3.0), 5.0).unwrap();
    let clip = create_box(&mut k, Point3::new(-6.0, -6.0, 6.0), 12.0, 12.0, 3.0).unwrap();
    let cap = boolean_intersection(&mut k, sphere, clip).unwrap();
    let mut post = boolean_union(&mut k, stem, cap).unwrap();

    // The cylinder contributes 96π and the spherical cap of height 2 contributes 52π/3.
    let expected = 340.0 * std::f64::consts::PI / 3.0;
    round_and_restore_rim(&mut k, &mut post, 4.0, 6.0, 1.0, expected);
}

/// A torus has a circular seam in the meridian plane as well.
#[test]
fn ring_fillet_is_removed_beside_a_toroidal_seam() {
    let mut k = Kernel::default();
    let torus = create_torus(&mut k, Point3::ZERO, 6.0, 2.0).unwrap();
    let clip = create_box(&mut k, Point3::new(-9.0, -9.0, 0.0), 18.0, 18.0, 3.0).unwrap();
    let mut half = boolean_intersection(&mut k, torus, clip).unwrap();

    // The upper half takes half the tube's area around a circle of radius 6.
    let expected = 24.0 * det::powi(std::f64::consts::PI, 2);
    round_and_restore_rim(&mut k, &mut half, 8.0, 0.0, 0.5, expected);
}
