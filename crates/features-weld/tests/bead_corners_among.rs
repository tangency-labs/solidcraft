//! Beads of one weld on several parts (`beads_among`): a gusset standing on a plate against a
//! square post, three separate bodies, with a bead on each pair (gusset and plate, gusset and
//! post, post and plate) meeting in the inside corner at the gusset's foot. The corner is
//! built by the inside-corner rules (`generic-blend.md` §2.5, Corners: joined as they are
//! at 90 degrees), found where the joints' ends meet, not at a vertex the parts share (they
//! share none). The flat beads' volume is the closed form, and every part is the same after,
//! in its file bytes. The weld built again on the parts saved and read back is the same: its
//! faces, its volume and its section faces' records (T32).
//!
//! The volume: each flat bead is a prism of the right triangle of legs `L`; two of them meet
//! in `{a, b, c >= 0: a + b <= L, b + c <= L}` (`L^3 / 3`), all three in
//! `{a + b, b + c, a + c <= L}` (`L^3 / 4`), so the union is
//! `L^2 / 2 (45 + 35 + 12) - 3 L^3 / 3 + L^3 / 4` = 1494 for `L` 6. The beads are planes,
//! on which the volume's rule is exact, so it is held to the accuracy asked.

#![allow(clippy::unwrap_used, clippy::panic)] // test

use solidcore::blend::foot_blend::FootBlend;
use solidcore::curve::curve::Curve;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::{Kernel, KernelOptions, UpstreamFixes};
use solidcore::mass::integrator::properties::{PropertyAttributes, brep_volume};
use solidcore::math::Point3;
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::primitive::api_primitives::create_box;
use solidcore::query::api_queries::edge_closest_point;
use solidcore::surface::procedural_blend::BlendRef;
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
use solidcore::topology::api_files::{read_brep_from_file, write_brep_to_file};
use solidcore::topology::brep::p10::TopologyEnv;
use solidcore::topology::brep_data_write::FromBrepEnv;
use solidcore::topology::edge;
use solidcore::topology::topology::NotifyRecords;
use solidcore::topology::{Brep, EdgeId, EdgeuseId, FaceId};
use solidcraft_features_weld::weld_bead::{BeadEnd, BeadJoint, beads_among};

const L: f64 = 6.0;

/// The volume's accuracy asked, relative.
const ACCURACY: f64 = 1e-9;

const SQUARE: [BeadEnd; 2] = [BeadEnd::Square; 2];

/// The parts' places in the list given to `beads_among`.
const PLATE: usize = 0;
const POST: usize = 1;
const GUSSET: usize = 2;

fn kernel() -> Kernel {
    let mut k = Kernel::new(&KernelOptions::default());
    let mut f = UpstreamFixes::default();
    for &name in UpstreamFixes::NAMES {
        if name != "geometric_g2_continuity" {
            *f.flag_mut(name).unwrap() = true;
        }
    }
    k.fixes = f;
    k
}

fn block(k: &mut Kernel, at: [f64; 3], size: [f64; 3]) -> Brep {
    create_box(k, Point3::new(at[0], at[1], at[2]), size[0], size[1], size[2]).unwrap()
}

/// The plate (top at `z = 0`), the post (its face `x = 15` toward the gusset) and the
/// gusset (`y` from -3 to 3, its end on the post's face, its foot on the plate).
fn parts(k: &mut Kernel) -> Vec<Brep> {
    vec![
        block(k, [-40.0, -40.0, -6.0], [110.0, 80.0, 6.0]),
        block(k, [-15.0, -15.0, 0.0], [30.0, 30.0, 50.0]),
        block(k, [15.0, -3.0, 0.0], [45.0, 6.0, 35.0]),
    ]
}

/// The edge of `b` nearest `p`.
fn edge_at(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
    let q = Point3::new(p[0], p[1], p[2]);
    let mut best = (f64::INFINITY, None);
    for &e in b.edge_list() {
        if let Ok(c) = edge_closest_point(k, b, e, q) {
            if c.closest.distance < best.0 {
                best = (c.closest.distance, Some(e));
            }
        }
    }
    best.1.unwrap()
}

/// The face of `b` that the edges nearest `p` and `q` share.
fn face_at(k: &Kernel, b: &Brep, p: [f64; 3], q: [f64; 3]) -> FaceId {
    let a = edge::faces(b, edge_at(k, b, p), None).unwrap();
    let c = edge::faces(b, edge_at(k, b, q), None).unwrap();
    let shared: Vec<FaceId> = a.into_iter().filter(|f| c.contains(f)).collect();
    assert_eq!(shared.len(), 1, "{p:?} {q:?}");
    *shared.first().unwrap()
}

fn line(a: [f64; 3], b: [f64; 3]) -> Box<Curve> {
    Box::new(Curve::from(create_line_segment(Point3::new(a[0], a[1], a[2]), Point3::new(b[0], b[1], b[2])).unwrap()))
}

/// The three joints on the gusset's `+y` side, all starting at the corner `(15, 3, 0)`.
fn joints(k: &Kernel, parts: &[Brep]) -> Vec<BeadJoint> {
    let top = face_at(k, parts.get(PLATE).unwrap(), [0.0, -40.0, 0.0], [0.0, 40.0, 0.0]);
    let post = face_at(k, parts.get(POST).unwrap(), [15.0, 0.0, 0.0], [15.0, 0.0, 50.0]);
    let side = face_at(k, parts.get(GUSSET).unwrap(), [37.0, 3.0, 0.0], [37.0, 3.0, 35.0]);
    vec![
        BeadJoint::Faces { bodies: [GUSSET, PLATE], faces: [side, top], joint: line([15.0, 3.0, 0.0], [60.0, 3.0, 0.0]) },
        BeadJoint::Faces { bodies: [GUSSET, POST], faces: [side, post], joint: line([15.0, 3.0, 0.0], [15.0, 3.0, 35.0]) },
        BeadJoint::Faces { bodies: [POST, PLATE], faces: [post, top], joint: line([15.0, 3.0, 0.0], [15.0, 15.0, 0.0]) },
    ]
}

/// The weld across the three parts, at `sagitta`.
fn weld(k: &mut Kernel, parts: &mut [Brep], sagitta: f64) -> Brep {
    let joints = joints(k, parts);
    let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
    let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
    beads_among(k, &mut refs, &joints, &sizes, sagitta, &[], SQUARE).unwrap()
}

fn smb(k: &Kernel, b: &Brep) -> Vec<u8> {
    let store = AttributeStore::new();
    let records = NotifyRecords::new();
    let env = FromBrepEnv {
        attributes: &store,
        key_of: &|e| b.owner_identity(e),
        records: &records,
        curve_key: &|_: EdgeId| ObjectKey(0),
        uv_curve_key: &|_: EdgeuseId| ObjectKey(0),
        surface_key: &|_: FaceId| ObjectKey(0),
    };
    write_brep_to_file(k, Some(b), &env, true).unwrap()
}

/// `bytes` (a text .smb, as [`smb`] writes it) read back as a body.
fn load(k: &mut Kernel, bytes: &[u8]) -> Brep {
    let fresh = Brep::new();
    let mut store = AttributeStore::new();
    let mut records = NotifyRecords::new();
    let key_of = |e| fresh.owner_identity(e);
    let mut env = TopologyEnv { all_attributes: &[], attributes: &mut store, key_of: &key_of, records: &mut records, next_key: 1 << 50 };
    let mut b = read_brep_from_file(k, Some(bytes.to_vec()), true, false, &mut env).unwrap();
    b.refresh_cached_topology();
    b
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes { store: &store, key_of: &key_of };
    brep_volume(k, b, ACCURACY, &attrs).unwrap()
}

/// The section faces' records, as JSON, sorted.
fn records(k: &Kernel, body: &Brep) -> Vec<String> {
    use solidcore::surface::procedural_blend::convert::foot_blend_to_record;
    let mut out: Vec<String> = body
        .face_list()
        .iter()
        .filter_map(|&f| body.face(f).ok()?.surface.clone())
        .filter(|s| matches!(s.procedural_blend(), Some(BlendRef::FootBlend { .. })))
        .map(|s| serde_json::to_string(&foot_blend_to_record(k, &s).unwrap()).unwrap())
        .collect();
    out.sort();
    out
}

/// One weld across a plate, a post and a gusset (three bodies): the three beads meet in the
/// inside corner at the gusset's foot, joined as they are; the flat body's volume is the
/// closed form 1494, and no part changes.
#[test]
fn a_gusset_on_a_plate_against_a_post_is_one_weld_across_three_parts() {
    let mut k = kernel();
    let mut parts = parts(&mut k);
    let before: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
    let mut body = weld(&mut k, &mut parts, 0.0);
    let after: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
    assert!(before == after, "a part changed");
    let want = L * L / 2.0 * (45.0 + 35.0 + 12.0) - L * L * L + L * L * L / 4.0;
    let v = volume(&k, &mut body);
    println!("three parts, flat beads: volume {v}, closed form {want}");
    assert!((v - want).abs() <= 10.0 * ACCURACY * want, "{v} {want}");
    // each joint read on its own pair of parts keeps the foot blend's definition
    assert_eq!(records(&k, &body).len(), 3);
    let joints = joints(&k, &parts);
    for j in &joints {
        let BeadJoint::Faces { bodies: [a, b], faces: [fa, fb], joint } = j else {
            panic!("a joint of two faces");
        };
        FootBlend::of_faces(&k, parts.get(*a).unwrap(), *fa, parts.get(*b).unwrap(), *fb, joint).unwrap();
    }
}

/// A joint naming a part not given is refused as invalid input before anything is built.
#[test]
fn a_part_not_given_is_refused() {
    let mut k = kernel();
    let mut parts = parts(&mut k);
    let mut joints = joints(&k, &parts);
    if let Some(BeadJoint::Faces { bodies, .. }) = joints.first_mut() {
        bodies[1] = 7;
    }
    let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
    let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
    let err = beads_among(&mut k, &mut refs, &joints, &sizes, 0.0, &[], SQUARE).err().unwrap();
    assert!(format!("{err:?}").contains("a part that is not given"), "{err:?}");
}

/// T32: the weld built again on the parts saved as .smb and read back is the same: as many
/// faces, the same volume to the accuracy asked, and the same records of its section faces
/// (flat, convex and concave), so a weld rebuilt from its record and the parts finds the body
/// it found before.
#[test]
fn a_weld_across_parts_rebuilds_the_same_on_the_parts_read_back() {
    for h in [0.0, 1.0, -0.5] {
        let mut k = kernel();
        let mut parts = parts(&mut k);
        let mut first = weld(&mut k, &mut parts, h);
        let saved: Vec<Vec<u8>> = parts.iter().map(|p| smb(&k, p)).collect();
        drop(parts);
        let mut k2 = kernel();
        let mut back: Vec<Brep> = saved.iter().map(|b| load(&mut k2, b)).collect();
        let mut again = weld(&mut k2, &mut back, h);
        assert_eq!(first.face_list().len(), again.face_list().len(), "h {h}: the faces");
        let (v1, v2) = (volume(&k, &mut first), volume(&k2, &mut again));
        println!("h {h}: volume {v1}, read back {v2}");
        assert!((v1 - v2).abs() <= 10.0 * ACCURACY * v1, "h {h}: {v1} {v2}");
        let (r1, r2) = (records(&k, &first), records(&k2, &again));
        assert_eq!(r1.len(), 3, "h {h}");
        assert!(r1 == r2, "h {h}: the section faces' records differ");
    }
}

/// Joint ends chained within the fit tolerance (0.009 apart, the outer two 0.0127 apart) are
/// one group whatever the joints' order, and refused there as not all within the tolerance of
/// each other: listed either way round, the same refusal at the corner, before any bead.
#[test]
fn ends_linked_within_the_tolerance_are_grouped_whatever_their_order() {
    let mut k = kernel();
    let mut parts = parts(&mut k);
    let mut joints = joints(&k, &parts);
    // the gusset-and-plate joint starts 0.009 along +x, the post-and-plate one 0.009 along -y
    if let Some(BeadJoint::Faces { joint, .. }) = joints.get_mut(0) {
        *joint = line([15.009, 3.0, 0.0], [60.0, 3.0, 0.0]);
    }
    if let Some(BeadJoint::Faces { joint, .. }) = joints.get_mut(2) {
        *joint = line([15.0, 2.991, 0.0], [15.0, 15.0, 0.0]);
    }
    let sizes = vec![ChamferSize::Distances([L; 2]); joints.len()];
    for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
        let listed: Vec<BeadJoint> = order.iter().map(|&i| joints.get(i).unwrap().clone()).collect();
        let mut refs: Vec<&mut Brep> = parts.iter_mut().collect();
        let err = beads_among(&mut k, &mut refs, &listed, &sizes, 0.0, &[], SQUARE).err().unwrap();
        assert!(format!("{err:?}").contains("BeadsMeetAtVertex"), "{order:?}: {err:?}");
    }
}
