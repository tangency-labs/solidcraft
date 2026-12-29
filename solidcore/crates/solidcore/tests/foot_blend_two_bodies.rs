//! A weld bead between two separate bodies (#15130): `FootBlend::of_faces` reads each foot's
//! side from its own face (the side along which the face holds a step from the root) and
//! refuses faces that do not meet in an inside corner, and `FootBlend::toes_on_bodies` proves
//! the strip from the root to each toe on its own body's face over the whole joint. A plate
//! standing on a plate (T joint), a plate lapped on a plate, a rod standing on a plate, a plate
//! standing on a pocket's floor (a face whose outer use runs against its surface) and one on a
//! cavity's floor (a face whose outer side is a void inside the body), each two bodies, 6 mm
//! legs: the flat bead's volume is the closed form, its edges lie in the joint's corner, and
//! both bodies are the same after, in their file bytes and in memory. Small legs on the tee are
//! proved too, and so is a rod sunk into the plate, whose face's edge past the root is in the
//! leg's reach but off the strip. A toe in a notch of the base, a hole in the base between the
//! stations, a pocket in the rod's face on the strip (also where the first leg the fit's search
//! tries is left unproved), and a web too low for the leg (a station with no toe) are refused
//! with the leg that fits; two plates butted flush, and a face that leaves the joint away from
//! the corner, meet in no corner; a joint off one of the faces, or over a hole in it, the same
//! face twice, and a face on a region the kernel is unsure of are refused. Two parts made by
//! booleans (some edge uses without their uv curves, which a classification on the part would
//! make in it) keep their file whether the bead is built or refused. A web too low for the leg
//! with a hole in it is refused with the leg its strip holds, not the one its feet are found
//! at; a hole past the weld's span refuses nothing; a cancelled strip proof stops at its next
//! pair. A web longer than the base it stands on is joined to it where its foot lies on the base,
//! the joint said to be cut short there.
//!
//! The tolerances: a bead's edges lie within [`WELD_FIT_TOLERANCE`] of the exact toes and
//! root (its section face is fitted to it); the plates' beads are planes, on which the
//! volume's Gauss-Kronrod rule is exact, so their volume is held to the accuracy asked
//! (relative); the rod's bead's section face is within the deviation the fit certifies of the
//! exact cone (`FootBlend::section_bound`; the fit tolerance where none is certified), so its
//! volume is within that deviation times the face's area (Pappus) and the accuracy asked. A
//! leg's fit is the largest leg that holds, less the halving's bracket `1e-7 (1 + hi)` and the
//! face's tolerance (the fit named keeps the toe on the face itself), and at most the face's
//! zone tolerance (`1e-5`, a toe within it of the boundary is on the face) or the strip's
//! margin (the fit tolerance, at the toe) past the distance to the boundary.

#![allow(clippy::unwrap_used, clippy::panic)] // test

use solidcore::blend::foot_blend::{FootBlend, WELD_FIT_TOLERANCE};
use solidcore::curve::curve::Curve;
use solidcore::error::{ErrorKind, FitMeasure, SolidError};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::{Kernel, KernelOptions, UpstreamFixes};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::Point3;
use solidcore::primitive::api_curves::{create_circle, create_line_segment};
use solidcore::primitive::api_primitives::{create_box, create_cylinder, create_sphere};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::topology::api_files::write_brep_to_file;
use solidcore::topology::brep::p1::tessellate_boundaries;
use solidcore::topology::brep_data_write::FromBrepEnv;
use solidcore::topology::edge;
use solidcore::topology::topology::NotifyRecords;
use solidcore::topology::{Brep, EdgeId, EdgeuseId, FaceId};

const LEG: f64 = 6.0;

/// How far a bead's edges may lie from the exact toes and root: the fit tolerance.
const SLACK: f64 = WELD_FIT_TOLERANCE;

/// The volume's accuracy asked, relative.
const ACCURACY: f64 = 1e-9;

/// The halving's bracket on a leg's fit near `leg` (`FootBlend::toes_on_bodies`).
fn bracket(leg: f64) -> f64 {
    1e-7 * (1.0 + leg)
}

/// The face's zone tolerance: a toe within it of the face's boundary is on the face.
const ZONE: f64 = 1e-5;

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
    create_box(
        k,
        Point3::new(at[0], at[1], at[2]),
        size[0],
        size[1],
        size[2],
    )
    .unwrap()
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

/// Both bodies as file bytes and as they are in memory.
fn state(k: &Kernel, a: &Brep, b: &Brep) -> (Vec<u8>, Vec<u8>, String, String) {
    (smb(k, a), smb(k, b), format!("{a:?}"), format!("{b:?}"))
}

fn volume(k: &Kernel, b: &mut Brep, accuracy: f64) -> f64 {
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    brep_volume(k, b, accuracy, &attrs).unwrap()
}

fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
    Curve::from(
        create_line_segment(Point3::new(a[0], a[1], a[2]), Point3::new(b[0], b[1], b[2])).unwrap(),
    )
}

/// The bead of `face1` of `body1` and `face2` of `body2` along `joint`, 6 mm legs, flat, its
/// toes checked on both bodies; both bodies asserted the same after. Its volume, and whether
/// every point of its edges passes `corner`.
fn bead(
    k: &mut Kernel,
    (body1, face1): (&Brep, FaceId),
    (body2, face2): (&Brep, FaceId),
    joint: &Curve,
    corner: impl Fn(Point3) -> bool,
    accuracy: f64,
) -> (f64, bool) {
    let before = state(k, body1, body2);
    let blend = FootBlend::of_faces(k, body1, face1, body2, face2, joint).unwrap();
    blend
        .toes_on_bodies(k, [body1, body2], [LEG, LEG], &[])
        .unwrap();
    let mut body = blend.body(k, [LEG, LEG], 0.0, WELD_FIT_TOLERANCE).unwrap();
    assert!(state(k, body1, body2) == before, "a part changed");
    let points = tessellate_boundaries(k, &body, 2.0).unwrap().points;
    let inside = !points.is_empty() && points.iter().all(|&p| corner(p));
    (volume(k, &mut body, accuracy), inside)
}

/// A web 10 thick and 50 high standing at x = 45 on a base 100 by 100, 10 thick: the web's
/// face at x = 45 and the base's top.
fn tee(k: &mut Kernel) -> (Brep, FaceId, Brep, FaceId) {
    let base = block(k, [0.0; 3], [100.0, 100.0, 10.0]);
    let web = block(k, [45.0, 0.0, 10.0], [10.0, 100.0, 50.0]);
    let side = face_at(k, &web, [45.0, 50.0, 10.0], [45.0, 0.0, 35.0]);
    let top = face_at(k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    (web, side, base, top)
}

#[test]
fn a_plate_standing_on_a_plate_gets_its_bead_in_the_corner() {
    let mut k = kernel();
    let (web, side, base, top) = tee(&mut k);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let (v, inside) = bead(
        &mut k,
        (&web, side),
        (&base, top),
        &joint,
        |p| {
            (39.0 - SLACK..=45.0 + SLACK).contains(&p.x)
                && (10.0 - SLACK..=16.0 + SLACK).contains(&p.z)
        },
        ACCURACY,
    );
    assert!(inside, "the bead left the corner");
    assert!((v - 1800.0).abs() <= ACCURACY * 1800.0, "{v}");
}

#[test]
fn a_plate_lapped_on_a_plate_gets_its_bead_in_the_corner() {
    let mut k = kernel();
    let lower = block(&mut k, [0.0; 3], [100.0, 50.0, 10.0]);
    let upper = block(&mut k, [0.0, 40.0, 10.0], [100.0, 50.0, 10.0]);
    let front = face_at(&k, &upper, [50.0, 40.0, 10.0], [0.0, 40.0, 15.0]);
    let top = face_at(&k, &lower, [50.0, 0.0, 10.0], [0.0, 25.0, 10.0]);
    let joint = line([0.0, 40.0, 10.0], [100.0, 40.0, 10.0]);
    let (v, inside) = bead(
        &mut k,
        (&upper, front),
        (&lower, top),
        &joint,
        |p| {
            (34.0 - SLACK..=40.0 + SLACK).contains(&p.y)
                && (10.0 - SLACK..=16.0 + SLACK).contains(&p.z)
        },
        ACCURACY,
    );
    assert!(inside, "the bead left the corner");
    assert!((v - 1800.0).abs() <= ACCURACY * 1800.0, "{v}");
}

/// A wide ring's feet are proved over pieces as long as its curve allows, not a quarter of the leg: a
/// rod of radius 100 on a plate, legs 4, a quarter of the turn. A piece may be
/// sqrt(0.75 x 4 x 100) / 8 = 2.165 long: 157.1 / 2.165 = 72.6, so at most 2 (72.6 + 4) = 153 pieces
/// on the two sides, one more for each stretch between stations, where a quarter of the leg, 1, takes
/// 300 and more. Each has its chain, and none is halved.
#[test]
fn a_wide_ring_s_feet_are_proved_over_longer_pieces() {
    let mut k = kernel();
    let plate = block(&mut k, [0.0; 3], [300.0, 300.0, 10.0]);
    let centre = Point3::new(150.0, 150.0, 10.0);
    let rod = create_cylinder(&mut k, centre, 100.0, 50.0).unwrap();
    let side = face_at(&k, &rod, [250.0, 150.0, 10.0], [250.0, 150.0, 60.0]);
    let top = face_at(&k, &plate, [150.0, 0.0, 10.0], [0.0, 150.0, 10.0]);
    let joint = Curve::from(create_circle(centre, 100.0).unwrap());
    let blend = FootBlend::of_faces(&k, &rod, side, &plate, top, &joint).unwrap();
    let turn = blend.interval();
    let quarter = [turn.min(), turn.evaluate(0.25)];
    let proof = blend.prove_feet(&k, [4.0; 2], quarter).unwrap();
    assert!((100..=153).contains(&proof.pieces), "{proof:?}");
    assert_eq!(proof.chains, proof.pieces, "{proof:?}");
    assert_eq!(proof.halvings, 0, "{proof:?}");
}

/// The rod's foot is a closed joint: the bead runs round it in one piece of the foot blend
/// (built in four segments), its volume the triangle's 18 mm² swept round radius 17 (Pappus).
#[test]
fn a_rod_standing_on_a_plate_gets_its_bead_round_its_foot() {
    let mut k = kernel();
    let plate = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 50.0).unwrap();
    let side = face_at(&k, &rod, [65.0, 50.0, 10.0], [65.0, 50.0, 60.0]);
    let top = face_at(&k, &plate, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = Curve::from(create_circle(Point3::new(50.0, 50.0, 10.0), 15.0).unwrap());
    let (v, inside) = bead(
        &mut k,
        (&rod, side),
        (&plate, top),
        &joint,
        |p| {
            let (dx, dy) = (p.x - 50.0, p.y - 50.0);
            let r = (dx * dx + dy * dy).sqrt();
            (15.0 - SLACK..=21.0 + SLACK).contains(&r)
                && (10.0 - SLACK..=16.0 + SLACK).contains(&p.z)
        },
        1e-6,
    );
    assert!(inside, "the bead left the corner");
    let tau = 2.0 * std::f64::consts::PI;
    let pappus = 18.0 * tau * 17.0;
    // the section face: the hypotenuse, 6 sqrt 2, swept round its middle's radius 18; the
    // face's net within the deviation the fit certifies of the exact cone (else within the fit
    // tolerance), so the volume within that deviation times the face's area, and the
    // integration's accuracy asked
    let face = 6.0 * 2.0_f64.sqrt() * tau * 18.0;
    let blend = FootBlend::of_faces(&k, &rod, side, &plate, top, &joint).unwrap();
    let deviation = blend
        .section_bound(&k, [LEG, LEG], 0.0, WELD_FIT_TOLERANCE)
        .unwrap()
        .unwrap_or(WELD_FIT_TOLERANCE);
    let bound = deviation * face + 1e-6 * pappus;
    assert!(
        (v - pappus).abs() <= bound,
        "{v} against {pappus}, {bound} (deviation {deviation})"
    );
}

/// A web 3 thick and 30 high on a plate, both moved by `(ox, oy)`: its sides are one cubic each,
/// an S from (-30, 0) to (30, 0) with the control points (-10, 12) and (10, -12). The web, its
/// face at the S through the origin, the plate, its top, and the web's foot on that face.
fn s_web(k: &mut Kernel, [ox, oy]: [f64; 2]) -> (Brep, FaceId, Brep, FaceId, Curve) {
    use solidcore::math::Vec3;
    use solidcore::primitive::api_curves::create_curve;
    use solidcore::sweep::api_brep::create_linear_sweep;
    let s = |dy: f64, back: bool| {
        let mut points = [(-30.0, 0.0), (-10.0, 12.0), (10.0, -12.0), (30.0, 0.0)]
            .map(|(x, y): (f64, f64)| Point3::new(ox + x, oy + y + dy, 0.0));
        if back {
            points.reverse();
        }
        Curve::from(create_curve(&points).unwrap())
    };
    let sides = [
        s(0.0, false),
        line([ox + 30.0, oy, 0.0], [ox + 30.0, oy + 3.0, 0.0]),
        s(3.0, true),
        line([ox - 30.0, oy + 3.0, 0.0], [ox - 30.0, oy, 0.0]),
    ];
    let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
    let web = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 30.0, true).unwrap();
    let plate = block(k, [ox - 50.0, oy - 30.0, -8.0], [100.0, 60.0, 8.0]);
    let side = face_at(k, &web, [ox, oy, 0.0], [ox - 30.0, oy, 15.0]);
    let top = face_at(k, &plate, [ox, oy - 30.0, 0.0], [ox - 50.0, oy, 0.0]);
    let foot = edge_at(k, &web, [ox, oy, 0.0]);
    let joint = edge::curve(&web, foot).unwrap().unwrap().clone();
    (web, side, plate, top, joint)
}

/// The feet of a bead along an S-shaped web (throat 3: legs 3 sqrt 2) are proved, at the origin
/// and away from it, one chain a piece. The web's foot stands straight above the root, so its
/// place along the curve is known at once and only its height is not: widening both alike never
/// closed the proof's box, and the bead was refused as not certified.
#[test]
fn the_feet_along_an_s_shaped_web_are_proved() {
    let legs = [3.0 * 2.0_f64.sqrt(); 2];
    for at in [[0.0, 0.0], [650.0, -550.0]] {
        let mut k = kernel();
        let (web, side, plate, top, joint) = s_web(&mut k, at);
        let blend = FootBlend::of_faces(&k, &web, side, &plate, top, &joint).unwrap();
        let over = blend.interval();
        let proof = blend
            .prove_feet(&k, legs, [over.min(), over.max()])
            .unwrap_or_else(|e| panic!("at {at:?}: {e}"));
        assert!(
            proof.pieces > 0 && proof.chains == proof.pieces,
            "at {at:?}: {proof:?}"
        );
    }
}

/// The bead along the S-shaped web, legs 3 sqrt 2. By hand: the section is a triangle of 9 mm2
/// in the plane square to the S. Swept along a plane curve it fills `9 L` less its first moment
/// times the curve's whole turning, which is 0 here: the S leaves and arrives along (20, 12).
/// With `x' = 60` and `y' = 216 s^2 - 18` for `s` from -1/2 to 1/2, `L` is the integral of
/// `sqrt(60^2 + y'^2)`, 62.08467, so the volume is 558.762. The section face, 6 wide, has the
/// area `6 L` in the same way, and is fitted within the fit tolerance.
#[test]
fn a_bead_along_an_s_shaped_web_has_the_swept_triangle_s_volume() {
    let length = 62.084_665;
    let legs = [3.0 * 2.0_f64.sqrt(); 2];
    let want = 9.0 * length;
    let slack = WELD_FIT_TOLERANCE * 6.0 * length + 1e-6 * want;
    for at in [[0.0, 0.0], [650.0, -550.0]] {
        let mut k = kernel();
        let (web, side, plate, top, joint) = s_web(&mut k, at);
        let blend = FootBlend::of_faces(&k, &web, side, &plate, top, &joint).unwrap();
        blend
            .toes_on_bodies(&k, [&web, &plate], legs, &[])
            .unwrap_or_else(|e| panic!("the toes at {at:?}: {e}"));
        let mut body = blend
            .body(&mut k, legs, 0.0, WELD_FIT_TOLERANCE)
            .unwrap_or_else(|e| panic!("the bead at {at:?}: {e}"));
        let v = volume(&k, &mut body, 1e-6);
        assert!((v - want).abs() <= slack, "at {at:?}: {v} not {want}");
    }
}

/// A notch cut into the base from its edge to behind the web (x from -1 to 30, y from 40 to 60):
/// a leg of 20 along the base puts the toes in it, off the base's top but on its plane. The legs
/// stay as asked, as over every opening under a toe (#24180, 24 Dec 2026): 1 wide between two
/// stations and with one in it, 60 long, and out at the joint's end too. The bead is the same, 6 x
/// 20 / 2 along the 100 = 6000 mm3, told once with a point of the notch's rim. The notch is part of
/// the top's outer boundary, not a hole (#24180 W19 item 2). Cut so all along: refused with the leg
/// that fits, 15 (to the cut's side at x = 30), which builds and tells of nothing. Both bodies
/// unchanged.
#[test]
fn an_opening_of_the_other_body_under_a_toe_keeps_the_legs_asked() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    for (from, to) in [
        (40.0, 60.0),
        (51.0, 52.0),
        (49.5, 50.5),
        (20.0, 80.0),
        (60.0, 101.0),
    ] {
        let (web, side, base, _) = tee(&mut k);
        let cut = block(&mut k, [-1.0, from, -1.0], [31.0, to - from, 12.0]);
        let base = boolean_difference(&mut k, base, cut).unwrap();
        let top = face_at(&k, &base, [60.0, 0.0, 10.0], [100.0, 50.0, 10.0]);
        let (v, notices) = told(&mut k, (web, side), (base, top), &joint, 20.0)
            .unwrap_or_else(|e| panic!("y {from} to {to}: {e:?}"));
        assert!((v - 6000.0).abs() <= 1e-6 * 6000.0, "y {from} to {to}: {v}");
        let [p] = notices[..] else {
            panic!("y {from} to {to}: {notices:?}");
        };
        assert!(
            (25.0..=30.0 + SLACK).contains(&p.x)
                && (from - SLACK..=to + SLACK).contains(&p.y)
                && (p.z - 10.0).abs() < SLACK,
            "{p:?}"
        );
    }
    let (web, side, base, _) = tee(&mut k);
    let cut = block(&mut k, [-1.0, -1.0, -1.0], [31.0, 102.0, 12.0]);
    let base = boolean_difference(&mut k, base, cut).unwrap();
    let top = face_at(&k, &base, [60.0, 0.0, 10.0], [100.0, 50.0, 10.0]);
    let before = state(&k, &web, &base);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let err = blend
        .toes_on_bodies(&k, [&web, &base], [LEG, 20.0], &[])
        .unwrap_err();
    let fit = err.fit().unwrap();
    assert_eq!(fit.measure, FitMeasure::Leg, "{err}");
    assert!(
        fit.size >= 15.0 - bracket(15.0) - ZONE && fit.size <= 15.0 + ZONE + SLACK,
        "{}",
        fit.size
    );
    assert!(state(&k, &web, &base) == before, "a part changed");
    let (_, notices) = told(&mut k, (web, side), (base, top), &joint, fit.size).unwrap();
    assert!(notices.is_empty(), "{notices:?}");
}

/// A web that crosses the base at an angle, 0.4 and 0.8 along x for each 1 along y, and on past both
/// sides: the bead on either side of it ends along the base's sides, y = 0 and y = 100, though a square end
/// would hang over the one (by 2.23 and 3.75) and stop short of the other. Its toe reaches both sides,
/// 6 sqrt(1 + lean^2) from the web along them. Cut by two planes the same way, it is its section along the
/// joint: 6 x 6 / 2 x 100 sqrt(1 + lean^2), 1938.66 and 2305.12 mm3. The legs stay and nothing is told.
#[test]
fn a_bead_ends_along_the_side_of_a_plate_crossed_at_an_angle() {
    use solidcore::blend::foot_blend::BeadEnd;
    use solidcore::blend::weld_bead::{beads_among_with_notices, BeadJoint, OutsideCorner};
    use solidcore::math::Vec3;
    use solidcore::surface::procedural_blend::chamfer::ChamferSize;
    use solidcore::sweep::api_brep::create_linear_sweep;
    let mut k = kernel();
    for (lean, x, way) in [
        (0.4, 30.0, -1.0),
        (0.4, 40.0, 1.0),
        (0.8, 30.0, -1.0),
        (0.8, 40.0, 1.0),
    ] {
        // the web's foot from y -20 to 120, 10 along x, its sides through (30, 0) and (40, 0)
        let at = |x: f64, y: f64| [x + lean * y, y, 10.0];
        let corners = [
            at(30.0, -20.0),
            at(40.0, -20.0),
            at(40.0, 120.0),
            at(30.0, 120.0),
        ];
        let sides: Vec<Curve> = (0..4)
            .map(|j| line(corners[j], corners[(j + 1) % 4]))
            .collect();
        let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        let up = Vec3::new(0.0, 0.0, 1.0);
        let mut web = create_linear_sweep(&mut k, &refs, up, 40.0, true).unwrap();
        let mut base = block(&mut k, [0.0; 3], [140.0, 100.0, 10.0]);
        let [cx, cy, _] = at(x, -20.0);
        let side = face_at(&k, &web, at(x, 50.0), [cx, cy, 30.0]);
        let top = face_at(&k, &base, [70.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
        let joints = [BeadJoint::Faces {
            bodies: [0, 1],
            faces: [side, top],
            joint: Box::new(line(at(x, 0.0), at(x, 100.0))),
        }];
        let before = state(&k, &web, &base);
        let (mut body, notices) = beads_among_with_notices(
            &mut k,
            &mut [&mut web, &mut base],
            &joints,
            &[ChamferSize::Distances([LEG, LEG])],
            0.0,
            &[],
            [BeadEnd::Square; 2],
            OutsideCorner::Wrap,
        )
        .unwrap_or_else(|e| panic!("lean {lean}, x {x}: {e:?}"));
        assert!(state(&k, &web, &base) == before, "a part changed");
        assert!(notices.is_empty(), "lean {lean}, x {x}: {notices:?}");
        let points = tessellate_boundaries(&k, &body, 2.0).unwrap().points;
        assert!(points
            .iter()
            .all(|p| (-SLACK..=100.0 + SLACK).contains(&p.y)));
        let stretch = (1.0 + lean * lean).sqrt();
        for y in [0.0, 100.0] {
            let toe = Point3::new(x + lean * y + way * LEG * stretch, y, 10.0);
            assert!(
                points.iter().any(|p| p.distance(toe) < 2.0 * SLACK),
                "{toe:?}"
            );
        }
        let (v, want) = (volume(&k, &mut body, ACCURACY), 1800.0 * stretch);
        assert!((v - want).abs() <= 1e-5 * want, "{v} not {want}");
    }
}

/// The bead of `beads_among` between face `side` of `web` and face `top` of `base` along `joint`,
/// legs 6 up the web and `leg` along the base: its volume, and the points it is told of.
fn told(
    k: &mut Kernel,
    (mut web, side): (Brep, FaceId),
    (mut base, top): (Brep, FaceId),
    joint: &Curve,
    leg: f64,
) -> Result<(f64, Vec<Point3>), SolidError> {
    use solidcore::blend::foot_blend::BeadEnd;
    use solidcore::blend::weld_bead::{
        beads_among_with_notices, BeadJoint, BeadNotice, OutsideCorner,
    };
    use solidcore::surface::procedural_blend::chamfer::ChamferSize;
    let joints = [BeadJoint::Faces {
        bodies: [0, 1],
        faces: [side, top],
        joint: Box::new(joint.clone()),
    }];
    let (mut body, notices) = beads_among_with_notices(
        k,
        &mut [&mut web, &mut base],
        &joints,
        &[ChamferSize::Distances([LEG, leg])],
        0.0,
        &[],
        [BeadEnd::Square; 2],
        OutsideCorner::Wrap,
    )?;
    let at = notices.into_iter().map(|n| match n {
        BeadNotice::ToeNotProved {
            joint: 0,
            at: Some(at),
        } => at,
        other => panic!("{other:?}"),
    });
    let at = at.collect();
    Ok((volume(k, &mut body, ACCURACY), at))
}

/// Between two parts a tapered end's toe is read under its leg law too, between the stations as at
/// them: legs 6 up the web and 20 along the base, both ends tapered over the bead's height,
/// 120 / sqrt(436) = 5.747, so the toe at y is 3.480 (100 - y) from the joint. The base cut back to 15
/// from the joint (x = 30), from y 95 up: over the cut from 17.40 at y 95 until y 95.69, between
/// the stations at 93.75 and 96.875; the legs stay and one place comes back. From y 96 up the toe is
/// at 13.92 or less, on the base: nothing, where the full legs would be over the cut.
#[test]
fn a_tapered_end_s_toe_between_two_parts_is_read_under_its_leg_law() {
    use solidcore::blend::foot_blend::BeadEnd;
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    for (from, open) in [(95.0, true), (96.0, false)] {
        let (web, side, base, _) = tee(&mut k);
        let cut = block(&mut k, [-1.0, from, -1.0], [31.0, 6.0, 12.0]);
        let base = boolean_difference(&mut k, base, cut).unwrap();
        let top = face_at(&k, &base, [60.0, 0.0, 10.0], [100.0, 50.0, 10.0]);
        let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
        let (legs, ends) = ([LEG, 20.0], [BeadEnd::Taper; 2]);
        let read = blend
            .toes_on_bodies_except(&k, [&web, &base], legs, &[], ends, &|_| false)
            .unwrap_or_else(|e| panic!("cut from y {from}: {e:?}"));
        assert_eq!(read.past, open, "cut from y {from}: {read:?}");
        let places = read.places.unwrap_or_default();
        assert_eq!(
            places.len(),
            usize::from(open),
            "cut from y {from}: {places:?}"
        );
        for p in places {
            assert!(
                (27.59..=30.0 + SLACK).contains(&p.x)
                    && (95.0 - SLACK..=95.7).contains(&p.y)
                    && (p.z - 10.0).abs() < SLACK,
                "{p:?}"
            );
        }
    }
}

/// A slit 1 wide through the base across the joint (x from -1 to 60, y from 51 to 52), between two
/// stations: it cuts the root itself, so it is no opening under the toe and the bead is refused, as
/// before.
#[test]
fn a_slit_across_the_joint_is_no_opening_under_the_toe() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (web, side, base, _) = tee(&mut k);
    let slit = block(&mut k, [-1.0, 51.0, -1.0], [61.0, 1.0, 12.0]);
    let base = boolean_difference(&mut k, base, slit).unwrap();
    let top = face_at(&k, &base, [80.0, 0.0, 10.0], [100.0, 50.0, 10.0]);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let got = blend.toes_on_bodies(&k, [&web, &base], [LEG, LEG], &[]);
    assert!(got.is_err());
}

/// A cut-out of the base flush with the web's side (its edge at x = 45, on the joint) from y 51 to
/// 59, between two of the stations [`FootBlend::of_faces`] reads (every 10): the root is on that
/// edge, but 8 mm of the bead would hang beside the web in the air. It cuts the joint: refused, as is
/// a span from y 53 to 57 inside it and one from y 40 to 55 that ends in it. A span up to it (y 20
/// to 51) builds at the legs asked, with nothing told. Cut out to x = 42, 3 from the joint, it is an
/// opening under the toe of legs 6: built and told, 18 mm2 along the 100 = 1800 mm3.
#[test]
fn a_cut_out_flush_with_the_web_cuts_the_joint() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let length = joint.natural_interval();
    let span = |a: f64, b: f64| [[length.evaluate(a / 100.0), length.evaluate(b / 100.0)]];
    let cut_to = |k: &mut Kernel, x: f64| {
        let (web, side, base, _) = tee(k);
        let cut = block(k, [-1.0, 51.0, -1.0], [x + 1.0, 8.0, 12.0]);
        let base = boolean_difference(k, base, cut).unwrap();
        let top = face_at(k, &base, [80.0, 0.0, 10.0], [100.0, 50.0, 10.0]);
        ((web, side), (base, top))
    };
    let ((web, side), (base, top)) = cut_to(&mut k, 45.0);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let toes = |within: &[[f64; 2]]| blend.toes_on_bodies(&k, [&web, &base], [LEG, LEG], within);
    assert!(toes(&[]).is_err());
    assert!(toes(&span(53.0, 57.0)).is_err());
    assert!(toes(&span(40.0, 55.0)).is_err());
    toes(&span(20.0, 51.0)).unwrap();
    let (web, base) = cut_to(&mut k, 42.0);
    let (v, at) = told(&mut k, web, base, &joint, LEG).unwrap();
    assert!((v - 1800.0).abs() <= 1e-6 * 1800.0, "{v}");
    assert_eq!(at.len(), 1, "{at:?}");
}

/// The same cut-out closed: a slot of the base flush with the web's side (x from 30 to 45), y 51 to
/// 59, that does not reach the base's edge, so its rim is a loop of its own, a hole. 8 mm of the bead
/// would hang beside the web in the air: refused, as are a span from y 53 to 57, with no rim of the slot
/// under legs 6, and one from y 40 to 55 that ends in it. A span up to it builds. Its side 1 from the
/// joint (x from 30 to 44), it is a hole under the toe, built over: 18 mm2 along the 100 = 1800 mm3.
/// A web from y 51 on, with the slot at its very start (y 51 to 55, 4 mm of its bead in the air,
/// between the places read at 51 and 55.9): refused, and built from 55 on.
#[test]
fn a_closed_slot_flush_with_the_web_cuts_the_joint() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let length = joint.natural_interval();
    let span = |a: f64, b: f64| [[length.evaluate(a / 100.0), length.evaluate(b / 100.0)]];
    let slot_to = |k: &mut Kernel, x: f64, long: f64| {
        let (web, side, base, _) = tee(k);
        let slot = block(k, [30.0, 51.0, -1.0], [x - 30.0, long, 12.0]);
        let base = boolean_difference(k, base, slot).unwrap();
        let top = face_at(k, &base, [80.0, 0.0, 10.0], [100.0, 50.0, 10.0]);
        ((web, side), (base, top))
    };
    let ((web, side), (base, top)) = slot_to(&mut k, 45.0, 8.0);
    let before = state(&k, &web, &base);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let toes = |within: &[[f64; 2]]| blend.toes_on_bodies(&k, [&web, &base], [LEG, LEG], within);
    assert!(toes(&[]).is_err());
    assert!(toes(&span(53.0, 57.0)).is_err());
    assert!(toes(&span(40.0, 55.0)).is_err());
    toes(&span(20.0, 51.0)).unwrap();
    assert!(state(&k, &web, &base) == before, "a part changed");
    let (web, base) = slot_to(&mut k, 44.0, 8.0);
    let (v, at) = told(&mut k, web, base, &joint, LEG).unwrap();
    assert!((v - 1800.0).abs() <= 1e-6 * 1800.0, "{v}");
    assert!(at.is_empty(), "{at:?}");
    let (_, (base, top)) = slot_to(&mut k, 45.0, 4.0);
    let web = block(&mut k, [45.0, 51.0, 10.0], [10.0, 49.0, 50.0]);
    let side = face_at(&k, &web, [45.0, 75.0, 10.0], [45.0, 51.0, 35.0]);
    let joint = line([45.0, 51.0, 10.0], [45.0, 100.0, 10.0]);
    let length = joint.natural_interval();
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let toes = |within: &[[f64; 2]]| blend.toes_on_bodies(&k, [&web, &base], [LEG, LEG], within);
    assert!(toes(&[]).is_err());
    toes(&[[length.evaluate(4.0 / 49.0), length.max()]]).unwrap();
}

/// The cut-out open to the base's edge and at the web's very end: a base from y = -20 to 100, cut
/// away for x up to 45 (the web's side) from y = 0, where the web starts, to 8. The first 8 mm of
/// the bead would hang in the air: refused, and built from y = 8 on, 18 mm2 along 92 = 1656 mm3. A
/// base whose end leans 45 degrees and passes through the web's end (y = x - 45) cuts nothing.
#[test]
fn a_cut_out_that_starts_at_the_joint_s_own_end_cuts_it() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::math::Vec3;
    use solidcore::sweep::api_brep::create_linear_sweep;
    let mut k = kernel();
    let (web, side, _, _) = tee(&mut k);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let length = joint.natural_interval();
    let base = block(&mut k, [0.0, -20.0, 0.0], [100.0, 120.0, 10.0]);
    let cut = block(&mut k, [-1.0, 0.0, -1.0], [46.0, 8.0, 12.0]);
    let base = boolean_difference(&mut k, base, cut).unwrap();
    let top = face_at(&k, &base, [80.0, -20.0, 10.0], [100.0, 50.0, 10.0]);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let toes = |within: &[[f64; 2]]| blend.toes_on_bodies(&k, [&web, &base], [LEG, LEG], within);
    assert!(toes(&[]).is_err());
    toes(&[[length.evaluate(0.08), length.max()]]).unwrap();

    let corners = [
        [0.0, -45.0, 0.0],
        [100.0, 55.0, 0.0],
        [100.0, 100.0, 0.0],
        [0.0, 100.0, 0.0],
    ];
    let sides: Vec<Curve> = (0..4)
        .map(|j| line(corners[j], corners[(j + 1) % 4]))
        .collect();
    let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
    let up = Vec3::new(0.0, 0.0, 1.0);
    let leaning = create_linear_sweep(&mut k, &refs, up, 10.0, true).unwrap();
    let end = face_at(&k, &leaning, [100.0, 80.0, 10.0], [50.0, 100.0, 10.0]);
    let blend = FootBlend::of_faces(&k, &web, side, &leaning, end, &joint).unwrap();
    blend
        .toes_on_bodies(&k, [&web, &leaning], [LEG, LEG], &[])
        .unwrap();

    let from = line([45.0, 8.0, 10.0], [45.0, 100.0, 10.0]);
    let (v, at) = told(&mut k, (web, side), (base, top), &from, LEG).unwrap();
    assert!((v - 1656.0).abs() <= 1e-6 * 1656.0, "{v}");
    assert!(at.is_empty(), "{at:?}");
}

/// A web standing at a slant beside a plate's edge: its foot runs from (10, 10) to (26, 90) on a
/// plate from x = 0 up, and a leg of 15 toward that edge leaves the plate, and the plane its top lies on,
/// over the first part of the joint. The edge runs at a slant along all of the joint: refused with the
/// leg that fits its narrow end, 10 x sqrt(16^2 + 80^2) / 80 = 10.198 square to the joint, and from
/// legs of 30, past the edge everywhere, with the same. That builds, 6 x 10.198 / 2 along 81.584 =
/// 2496 mm3, and tells of nothing.
#[test]
fn a_toe_past_the_plate_s_edge_along_a_slanted_joint_gets_the_leg_that_fits() {
    use solidcore::math::Vec3;
    use solidcore::sweep::api_brep::create_linear_sweep;
    let mut k = kernel();
    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let sides = [
        line([10.0, 10.0, 10.0], [20.0, 10.0, 10.0]),
        line([20.0, 10.0, 10.0], [36.0, 90.0, 10.0]),
        line([36.0, 90.0, 10.0], [26.0, 90.0, 10.0]),
        line([26.0, 90.0, 10.0], [10.0, 10.0, 10.0]),
    ];
    let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
    let web = create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 40.0, true).unwrap();
    let side = face_at(&k, &web, [18.0, 50.0, 10.0], [10.0, 10.0, 30.0]);
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [100.0, 50.0, 10.0]);
    let joint = line([10.0, 10.0, 10.0], [26.0, 90.0, 10.0]);
    let fits = 10.0 * (256.0_f64 + 6400.0).sqrt() / 80.0;
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let mut leg = 0.0;
    for asked in [15.0, 30.0] {
        let err = blend
            .toes_on_bodies(&k, [&web, &base], [LEG, asked], &[])
            .unwrap_err();
        leg = err.fit().unwrap().size;
        assert!(
            (leg - fits).abs() < 1e-3,
            "legs of {asked}: {leg} not {fits}"
        );
    }
    let (v, at) = told(&mut k, (web, side), (base, top), &joint, leg).unwrap();
    assert!((v - 2496.0).abs() <= 0.25, "{v}");
    assert!(at.is_empty(), "{at:?}");
}

/// Two plates butted flush, tops level: the joint lies on both tops, but no foot heads to
/// the other face's outer side, so there is no corner for a bead.
#[test]
fn plates_butted_flush_meet_in_no_corner() {
    let mut k = kernel();
    let a = block(&mut k, [0.0; 3], [50.0, 100.0, 10.0]);
    let b = block(&mut k, [50.0, 0.0, 0.0], [50.0, 100.0, 10.0]);
    let ta = face_at(&k, &a, [25.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let tb = face_at(&k, &b, [75.0, 0.0, 10.0], [100.0, 50.0, 10.0]);
    let joint = line([50.0, 0.0, 10.0], [50.0, 100.0, 10.0]);
    let got = FootBlend::of_faces(&k, &a, ta, &b, tb, &joint);
    assert!(
        matches!(&got, Err(SolidError::InvalidInput { .. }))
            && format!("{got:?}").contains("inside corner"),
        "{got:?}"
    );
}

/// The web's face at x = 45 and the base's bottom: the joint along the web's foot is not on
/// the bottom.
#[test]
fn a_joint_off_one_of_the_faces_is_refused() {
    let mut k = kernel();
    let (web, side, base, _) = tee(&mut k);
    let bottom = face_at(&k, &base, [50.0, 0.0, 0.0], [0.0, 50.0, 0.0]);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let got = FootBlend::of_faces(&k, &web, side, &base, bottom, &joint);
    assert!(
        matches!(&got, Err(SolidError::InvalidInput { .. }))
            && format!("{got:?}").contains("does not lie on both faces"),
        "{got:?}"
    );
}

/// A web 10 thick standing on a pocket's floor: a base 100 by 100, 10 thick, with a pocket
/// 60 by 60, 5 deep (its floor at z = 5, x and y from 20 to 80), the web at x = 45 over the
/// pocket's length. The floor is the cutter's face, its outer use against its surface: the
/// face's outward normal is the surface's turned. Read unturned, the web's foot would head
/// into the floor's material and the corner be refused. The bead is 18 by 60.
#[test]
fn a_plate_standing_on_a_pocket_floor_gets_its_bead_in_the_corner() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use solidcore::topology::edgeuse::p1::faceuse_orientation;
    use solidcore::topology::face::p2::outer_faceuse;
    let mut k = kernel();
    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let cutter = block(&mut k, [20.0, 20.0, 5.0], [60.0, 60.0, 6.0]);
    let base = boolean_difference(&mut k, base, cutter).unwrap();
    let web = block(&mut k, [45.0, 20.0, 5.0], [10.0, 60.0, 30.0]);
    let side = face_at(&k, &web, [45.0, 50.0, 5.0], [45.0, 20.0, 20.0]);
    let floor = face_at(&k, &base, [50.0, 20.0, 5.0], [20.0, 50.0, 5.0]);
    let fu = outer_faceuse(&base, floor).unwrap().unwrap();
    assert_eq!(
        faceuse_orientation(&base, fu).unwrap(),
        OrientType::Opposite,
        "the floor's outer use runs with its surface: not the case this test is for"
    );
    let joint = line([45.0, 20.0, 5.0], [45.0, 80.0, 5.0]);
    let (v, inside) = bead(
        &mut k,
        (&web, side),
        (&base, floor),
        &joint,
        |p| {
            (39.0 - SLACK..=45.0 + SLACK).contains(&p.x)
                && (5.0 - SLACK..=11.0 + SLACK).contains(&p.z)
        },
        ACCURACY,
    );
    assert!(inside, "the bead left the corner");
    assert!((v - 1080.0).abs() <= ACCURACY * 1080.0, "{v}");
}

/// A hole through the base (x from 40 to 44, y from 41 to 49) under the bead's strip on it,
/// between the stations (every 10 along the joint) where the toes and the sides are read: the
/// toes at x = 39 are on the base's top and the root beside it, and the strip runs over the hole.
/// The hole doesn't cross the joint, so the root and the throat are whole: the bead is built over
/// it (#24180 W19 item 2), the triangle of legs 6 along the 100 (1800), and neither part changes.
#[test]
fn a_hole_under_the_strip_is_built_over() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (web, side, base, _) = tee(&mut k);
    let hole = block(&mut k, [40.0, 41.0, -1.0], [4.0, 8.0, 12.0]);
    let base = boolean_difference(&mut k, base, hole).unwrap();
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let before = state(&k, &web, &base);
    let (v, inside) = bead(
        &mut k,
        (&web, side),
        (&base, top),
        &joint,
        |p| {
            (39.0 - SLACK..=45.0 + SLACK).contains(&p.x)
                && (10.0 - SLACK..=16.0 + SLACK).contains(&p.z)
        },
        ACCURACY,
    );
    assert!(inside, "the bead left the corner");
    assert!((v - 1800.0).abs() <= ACCURACY * 1800.0, "{v}");
    assert!(state(&k, &web, &base) == before, "a part changed");
}

/// The strip query refuses spans it cannot use before it answers for faces with no hole
/// (`CodeRabbit` on #29090): on the whole tee, a span that is not a number, one turned round, one
/// past the joint's ends and two that overlap are each invalid input; none (the whole joint) and
/// spans in order are answered.
#[test]
fn the_strip_query_refuses_spans_it_cannot_use_on_faces_with_no_hole() {
    let mut k = kernel();
    let (web, side, base, top) = tee(&mut k);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let mid = 0.5 * (lo + hi);
    for within in [
        vec![[f64::NAN, hi]],
        vec![[hi, lo]],
        vec![[lo, hi + (hi - lo)]],
        vec![[lo, mid], [0.5 * (lo + mid), hi]],
    ] {
        let got = blend.strips_over_holes(&k, [&web, &base], [LEG, LEG], &within);
        assert!(
            got.as_ref()
                .is_err_and(|e| e.kind() == ErrorKind::InvalidInput),
            "{within:?}: {got:?}"
        );
    }
    for within in [vec![], vec![[lo, mid], [mid, hi]]] {
        assert_eq!(
            blend
                .strips_over_holes(&k, [&web, &base], [LEG, LEG], &within)
                .unwrap(),
            [false, false],
            "{within:?}"
        );
    }
}

/// Which toe lies over a hole (#24180 W19 item 2): the hole under the strip of the test above is
/// under the base's toe (the second side), not the web's; a whole tee has none, so the bead built
/// there tells of no hole.
#[test]
fn the_hole_under_the_strip_is_found_on_its_side() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (web, side, base, top) = tee(&mut k);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let whole = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    assert_eq!(
        whole
            .strips_over_holes(&k, [&web, &base], [LEG, LEG], &[])
            .unwrap(),
        [false, false]
    );
    let hole = block(&mut k, [40.0, 41.0, -1.0], [4.0, 8.0, 12.0]);
    let base = boolean_difference(&mut k, base, hole).unwrap();
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let before = state(&k, &web, &base);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    assert_eq!(
        blend
            .strips_over_holes(&k, [&web, &base], [LEG, LEG], &[])
            .unwrap(),
        [false, true]
    );
    assert!(state(&k, &web, &base) == before, "a part changed");
}

/// The joint between a web's side and its base is the web's foot (x = 45, z = 10, y from 0 to 100)
/// and nothing else, though the base's edges at y = 0 and y = 100 and the web's upright edges each
/// touch the other face at an end; a web standing 1 above the base has none.
#[test]
fn a_tee_has_one_joint_and_a_web_above_its_base_none() {
    use solidcore::blend::weld_bead::joints_found_between;
    let mut k = kernel();
    let (web, side, base, top) = tee(&mut k);
    let found = joints_found_between(&k, &web, side, &base, top).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    let joint = found.first().unwrap();
    assert!(joint.cut_short.is_none(), "{joint:?}");
    let over = joint.curve.natural_interval();
    let mut ends = [over.min(), over.max()].map(|t| joint.curve.evaluate_point(&k, t).unwrap());
    ends.sort_by(|p, q| p.y.total_cmp(&q.y));
    for (end, y) in ends.iter().zip([0.0, 100.0]) {
        assert!(end.distance(Point3::new(45.0, y, 10.0)) <= ZONE, "{ends:?}");
    }
    let above = block(&mut k, [45.0, 0.0, 11.0], [10.0, 100.0, 50.0]);
    let side = face_at(&k, &above, [45.0, 50.0, 11.0], [45.0, 0.0, 36.0]);
    let found = joints_found_between(&k, &above, side, &base, top).unwrap();
    assert!(found.is_empty(), "{found:?}");
}

/// A round hole through the base on the joint (radius 5 about x = 45, y = 50) cuts it: the web's
/// foot lies on the base from y = 0 to 45 and from 55 to 100, two stretches. A hole that cuts the
/// joint is a gap, not a hole under the toe (one hole, one notice: the ruling on #29090): each
/// stretch's bead is built, and no toe is told to lie over a hole. (A hole cutting the joint line
/// at a slant gives no stretch at all, as before: `of_faces` reads no step beside the root at the
/// cut, so such a weld is refused before any toe is asked.)
#[test]
fn a_hole_cutting_the_joint_is_a_gap_not_a_hole_under_the_toe() {
    use solidcore::blend::weld_bead::joints_found_between;
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (web, side, base, _) = tee(&mut k);
    let hole = create_cylinder(&mut k, Point3::new(45.0, 50.0, -1.0), 5.0, 12.0).unwrap();
    let base = boolean_difference(&mut k, base, hole).unwrap();
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let found = joints_found_between(&k, &web, side, &base, top).unwrap();
    assert_eq!(found.len(), 2, "{found:?}");
    for joint in &found {
        let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint.curve).unwrap();
        blend
            .toes_on_bodies(&k, [&web, &base], [LEG, LEG], &[])
            .unwrap();
        assert_eq!(
            blend
                .strips_over_holes(&k, [&web, &base], [LEG, LEG], &[])
                .unwrap(),
            [false, false]
        );
    }
}

/// A hole through the base (x from 38 to 44, y from 44 to 56) that a station's toe, at x = 39,
/// lands in: the toe is over the hole, on the face once its holes are ignored, and the bead is
/// built over it.
#[test]
fn a_toe_inside_a_hole_at_a_station_is_built_over() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (web, side, base, _) = tee(&mut k);
    let hole = block(&mut k, [38.0, 44.0, -1.0], [6.0, 12.0, 12.0]);
    let base = boolean_difference(&mut k, base, hole).unwrap();
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    blend
        .toes_on_bodies(&k, [&web, &base], [LEG, LEG], &[])
        .unwrap();
}

/// A boss standing on the base on the strip (x from 40 to 44, y from 41 to 49, 5 high): its rim
/// on the base's top is concave, so it is no hole, and the bead, which would run into it, is
/// still refused with the leg that fits.
#[test]
fn a_boss_on_the_strip_is_still_refused() {
    use solidcore::boolean::api_brep::boolean_union;
    let mut k = kernel();
    let (web, side, base, _) = tee(&mut k);
    let boss = block(&mut k, [40.0, 41.0, 10.0], [4.0, 8.0, 5.0]);
    let base = boolean_union(&mut k, base, boss).unwrap();
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let err = blend
        .toes_on_bodies(&k, [&web, &base], [LEG, LEG], &[])
        .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::FilletTooLarge, "{err}");
}

/// A rod only 3 high standing on the plate, legs 6: the toe up the rod runs past its top. The
/// rod's side has its top circle as a loop too, but that loop runs round the cylinder (it is not
/// measured as a hole), so the toe past it is still off the face and the bead is refused, with a
/// leg no longer than the rod.
#[test]
fn a_toe_past_a_short_rod_s_end_is_still_refused() {
    let mut k = kernel();
    let plate = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 3.0).unwrap();
    let side = face_at(&k, &rod, [65.0, 50.0, 10.0], [65.0, 50.0, 13.0]);
    let top = face_at(&k, &plate, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = Curve::from(create_circle(Point3::new(50.0, 50.0, 10.0), 15.0).unwrap());
    let blend = FootBlend::of_faces(&k, &rod, side, &plate, top, &joint).unwrap();
    let err = blend
        .toes_on_bodies(&k, [&rod, &plate], [LEG, LEG], &[])
        .unwrap_err();
    let fit = err.fit().unwrap_or_else(|| panic!("no fit: {err:?}"));
    assert!(fit.size <= 3.0 + ZONE + SLACK, "{}", fit.size);
}

/// Which loops of a face are holes (#24180 W19 item 2): a hole through the base and a pocket in it
/// are (inner loops, clockwise, every rim edge proved convex all along); a boss standing on the
/// base is not (its rim is concave), nor is anything on a rod's side face, nor a dimple in it
/// whose rim's convexity is not proved (neither face planar). A toe over the hole is on the face once
/// the face's holes are ignored, and not before; away from the hole the answer is the same.
#[test]
fn faces_tell_their_holes_from_bosses_and_ends() {
    use solidcore::blend::foot_blend::bead_end::{
        dropped, face_holds, face_holds_over_holes, hole_loops,
    };
    use solidcore::boolean::api_brep::{boolean_difference, boolean_union};
    use solidcore::topology::face::p2::surface;
    let mut k = kernel();
    let top_of = |k: &Kernel, b: &Brep| face_at(k, b, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let hole = block(&mut k, [40.0, 41.0, -1.0], [4.0, 8.0, 12.0]);
    let mut holed = boolean_difference(&mut k, base, hole).unwrap();
    let top = top_of(&k, &holed);
    assert_eq!(hole_loops(&k, &mut holed, top).unwrap().len(), 1, "a hole");
    let uv = |k: &Kernel, b: &Brep, p: [f64; 3]| {
        let s = surface(b, top).unwrap().unwrap().clone();
        let domain = s.natural_uv_domain_with_nurb(k).unwrap();
        dropped(k, &s, &domain, Point3::new(p[0], p[1], p[2]), None)
            .unwrap()
            .unwrap()
    };
    let over = uv(&k, &holed, [42.0, 45.0, 10.0]);
    assert!(
        !face_holds(&k, &mut holed, top, over).unwrap(),
        "in the hole"
    );
    assert!(
        face_holds_over_holes(&k, &mut holed, top, over).unwrap(),
        "holes ignored"
    );
    // away from the hole, ignoring holes changes nothing
    for p in [[20.0, 20.0, 10.0], [150.0, 50.0, 10.0]] {
        let at = uv(&k, &holed, p);
        assert_eq!(
            face_holds_over_holes(&k, &mut holed, top, at).unwrap(),
            face_holds(&k, &mut holed, top, at).unwrap(),
            "{p:?}"
        );
    }

    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let pocket = block(&mut k, [40.0, 41.0, 5.0], [4.0, 8.0, 6.0]);
    let mut pocketed = boolean_difference(&mut k, base, pocket).unwrap();
    let top = top_of(&k, &pocketed);
    assert_eq!(
        hole_loops(&k, &mut pocketed, top).unwrap().len(),
        1,
        "a pocket"
    );

    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let boss = block(&mut k, [40.0, 41.0, 10.0], [4.0, 8.0, 5.0]);
    let mut bossed = boolean_union(&mut k, base, boss).unwrap();
    let top = top_of(&k, &bossed);
    assert!(
        hole_loops(&k, &mut bossed, top).unwrap().is_empty(),
        "a boss is no hole"
    );

    // round ones (a bolt hole, a stud): a rim on a cylinder is read from its axis
    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let bore = create_cylinder(&mut k, Point3::new(50.0, 50.0, -1.0), 3.0, 12.0).unwrap();
    let mut bored = boolean_difference(&mut k, base, bore).unwrap();
    let top = top_of(&k, &bored);
    assert_eq!(
        hole_loops(&k, &mut bored, top).unwrap().len(),
        1,
        "a round hole"
    );
    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let stud = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 3.0, 5.0).unwrap();
    let mut studded = boolean_union(&mut k, base, stud).unwrap();
    let top = top_of(&k, &studded);
    assert!(
        hole_loops(&k, &mut studded, top).unwrap().is_empty(),
        "a stud is no hole"
    );

    let mut rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 50.0).unwrap();
    let side = face_at(&k, &rod, [65.0, 50.0, 10.0], [65.0, 50.0, 60.0]);
    assert!(
        hole_loops(&k, &mut rod, side).unwrap().is_empty(),
        "a rod's side has none"
    );

    // a dimple in the rod's side (a ball cut into it): neither face of its rim is planar, so the
    // rim's convexity is not proved and the dimple stays in the face's normal check
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 50.0).unwrap();
    let ball = create_sphere(&mut k, Point3::new(50.0, 66.0, 30.0), 4.0).unwrap();
    let mut dimpled = boolean_difference(&mut k, rod, ball).unwrap();
    let side = face_at(&k, &dimpled, [65.0, 50.0, 10.0], [65.0, 50.0, 60.0]);
    assert!(
        hole_loops(&k, &mut dimpled, side).unwrap().is_empty(),
        "a dimple in a curved face is not proved a hole"
    );
}

/// The hole under the web's foot (x from 40 to 50, y from 40 to 60): the joint crosses it,
/// so the base's top holds neither side of the root there.
#[test]
fn a_joint_over_a_hole_in_one_of_the_faces_is_refused() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (web, side, base, _) = tee(&mut k);
    let hole = block(&mut k, [40.0, 40.0, -1.0], [10.0, 20.0, 12.0]);
    let base = boolean_difference(&mut k, base, hole).unwrap();
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let got = FootBlend::of_faces(&k, &web, side, &base, top, &joint);
    assert!(
        matches!(&got, Err(SolidError::InvalidInput { .. }))
            && format!("{got:?}").contains("does not lie on both faces"),
        "{got:?}"
    );
}

/// A block hanging beside the base (x from 100 to 110, z from -40 to 10), its face at x =
/// 100 meeting the base's top along the top's edge: that face leaves the joint downward, away
/// from the top's outer side, so the two faces meet in an outside corner (the base's own edge
/// continued), not an inside one.
#[test]
fn a_face_leaving_the_joint_away_from_the_corner_is_refused() {
    let mut k = kernel();
    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let hang = block(&mut k, [100.0, 0.0, -40.0], [10.0, 100.0, 50.0]);
    let face = face_at(&k, &hang, [100.0, 50.0, 10.0], [100.0, 0.0, -15.0]);
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = line([100.0, 0.0, 10.0], [100.0, 100.0, 10.0]);
    let got = FootBlend::of_faces(&k, &hang, face, &base, top, &joint);
    assert!(
        matches!(&got, Err(SolidError::InvalidInput { .. }))
            && format!("{got:?}").contains("inside corner"),
        "{got:?}"
    );
}

/// The base's top as both faces.
#[test]
fn the_same_face_twice_is_refused() {
    let mut k = kernel();
    let (_, _, base, top) = tee(&mut k);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let got = FootBlend::of_faces(&k, &base, top, &base, top, &joint);
    assert!(
        matches!(&got, Err(SolidError::InvalidInput { .. }))
            && format!("{got:?}").contains("the same face twice"),
        "{got:?}"
    );
}

/// A web on the floor of a cavity: a block 100 by 100, 50 high, with a closed cavity 60 by 60,
/// 30 high inside it (its floor at z = 10), a web 10 thick at x = 45 over the cavity's length.
/// The floor's outer use bounds the cavity, a void that is not the infinite region: it has
/// an outer side. The bead is 18 by 60.
#[test]
fn a_plate_standing_on_a_cavity_floor_gets_its_bead_in_the_corner() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let block_ = block(&mut k, [0.0; 3], [100.0, 100.0, 50.0]);
    let cavity = block(&mut k, [20.0, 20.0, 10.0], [60.0, 60.0, 30.0]);
    let base = boolean_difference(&mut k, block_, cavity).unwrap();
    let web = block(&mut k, [45.0, 20.0, 10.0], [10.0, 60.0, 20.0]);
    let side = face_at(&k, &web, [45.0, 50.0, 10.0], [45.0, 20.0, 20.0]);
    let floor = face_at(&k, &base, [50.0, 20.0, 10.0], [20.0, 50.0, 10.0]);
    let joint = line([45.0, 20.0, 10.0], [45.0, 80.0, 10.0]);
    let (v, inside) = bead(
        &mut k,
        (&web, side),
        (&base, floor),
        &joint,
        |p| {
            (39.0 - SLACK..=45.0 + SLACK).contains(&p.x)
                && (10.0 - SLACK..=16.0 + SLACK).contains(&p.z)
        },
        ACCURACY,
    );
    assert!(inside, "the bead left the corner");
    assert!((v - 1080.0).abs() <= ACCURACY * 1080.0, "{v}");
}

/// Small legs on the tee, down to a tenth of a millimetre (the smallest a body builds is far
/// below): the strip's proof starts from the edges' and the joint's spans and halves only
/// where it needs to, so it finishes as the leg shrinks.
#[test]
fn small_legs_on_the_tee_are_proved_on_the_faces() {
    let mut k = kernel();
    let (web, side, base, top) = tee(&mut k);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    for leg in [0.5, 0.2, 0.1] {
        blend
            .toes_on_bodies(&k, [&web, &base], [leg, leg], &[])
            .unwrap_or_else(|e| panic!("leg {leg}: {e}"));
    }
}

/// The cavity's floor again, with the cavity's region marked unsure (`UNSURE`, 2): the
/// floor's outer use is on a region the kernel cannot classify, so `of_faces` refuses it
/// (`UnsureRegion`) rather than reading it as void or as material.
#[test]
fn a_face_on_a_region_the_kernel_is_unsure_of_is_refused() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::topology::brep::p1::regions;
    let mut k = kernel();
    let block_ = block(&mut k, [0.0; 3], [100.0, 100.0, 50.0]);
    let cavity = block(&mut k, [20.0, 20.0, 10.0], [60.0, 60.0, 30.0]);
    let mut base = boolean_difference(&mut k, block_, cavity).unwrap();
    let infinite = base.infinite_region();
    let mut changed = 0;
    for r in regions(&base, None).unwrap() {
        if Some(r) != infinite && base.region(r).unwrap().is_void() == 1 {
            base.region_mut(r).unwrap().set_is_void(2);
            changed += 1;
        }
    }
    assert_eq!(changed, 1, "the cavity is the one void besides the outside");
    let web = block(&mut k, [45.0, 20.0, 10.0], [10.0, 60.0, 20.0]);
    let side = face_at(&k, &web, [45.0, 50.0, 10.0], [45.0, 20.0, 20.0]);
    let floor = face_at(&k, &base, [50.0, 20.0, 10.0], [20.0, 50.0, 10.0]);
    let joint = line([45.0, 20.0, 10.0], [45.0, 80.0, 10.0]);
    let got = FootBlend::of_faces(&k, &web, side, &base, floor, &joint);
    assert!(
        matches!(&got, Err(SolidError::UnsureRegion { .. })),
        "{got:?}"
    );
}

/// A web only 3 high on the base, legs 6: up the web's face the foot runs off its surface at
/// every station, so no toe is found there. Refused as the build refuses it (`toes_on_bodies`
/// takes `body`'s refusal for a station with no toe), with the largest leg whose toes and
/// strip hold on the faces, searched down from 3 (the web's top, where its feet are found):
/// 3 less the halving's bracket and the face's tolerance; that leg passes. Both faces are
/// planes: no strip is enclosed here (`FootBlend::strip_cover`).
#[test]
fn a_station_with_no_toe_is_refused_with_the_leg_that_fits() {
    let mut k = kernel();
    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let web = block(&mut k, [45.0, 0.0, 10.0], [10.0, 100.0, 3.0]);
    let side = face_at(&k, &web, [45.0, 50.0, 10.0], [45.0, 0.0, 11.5]);
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let err = blend
        .toes_on_bodies(&k, [&web, &base], [LEG, LEG], &[])
        .unwrap_err();
    assert!(format!("{err:?}").contains("NoToeAtLeg"), "{err:?}");
    let fit = err.fit().unwrap_or_else(|| panic!("no fit: {err:?}"));
    assert_eq!(fit.measure, FitMeasure::Leg, "{err}");
    assert!(
        fit.size >= 3.0 - bracket(3.0) - ZONE && fit.size <= 3.0 + ZONE,
        "{}",
        fit.size
    );
    blend
        .toes_on_bodies(&k, [&web, &base], [fit.size, LEG], &[])
        .unwrap();
}

/// A rod sunk 2 into the plate (its foot at z = 8, below the plate's top): the rod's face goes
/// on past the joint on the side away from the bead, and its bottom edge lies 2 below the root,
/// inside the leg's reach but not on the strip. On a curved support that edge is told off the
/// strip by the strip's enclosure (`FootBlend::strip_cover`), not refused.
#[test]
fn an_edge_of_a_curved_face_beyond_the_root_is_not_on_the_strip() {
    let mut k = kernel();
    let plate = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 8.0), 15.0, 52.0).unwrap();
    let side = face_at(&k, &rod, [65.0, 50.0, 8.0], [65.0, 50.0, 60.0]);
    let top = face_at(&k, &plate, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = Curve::from(create_circle(Point3::new(50.0, 50.0, 10.0), 15.0).unwrap());
    let blend = FootBlend::of_faces(&k, &rod, side, &plate, top, &joint).unwrap();
    blend
        .toes_on_bodies(&k, [&rod, &plate], [LEG, LEG], &[])
        .unwrap();
}

/// A web sunk 3 into the base, both 100 long: the web's lower edge runs beside the joint, 3 behind
/// the root, with the joint's own ends, inside the reach of the legs of 6 but not on the strip.
/// The bead is built with square and with tapered ends. By hand: 18 mm2 over 100 is 1800 mm3; a
/// taper is as long as the bead is high, 6 / sqrt 2, and keeps a third of its length's section,
/// so two leave 18 (100 - 4/3 x 6 / sqrt 2) = 1698.18 mm3.
#[test]
fn an_edge_beside_the_joint_behind_the_root_is_not_on_the_strip() {
    use solidcore::blend::foot_blend::BeadEnd;
    use solidcore::blend::weld_bead::{beads_among, BeadJoint};
    use solidcore::surface::procedural_blend::chamfer::ChamferSize;
    let mut k = kernel();
    let mut base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let mut web = block(&mut k, [45.0, 0.0, 7.0], [10.0, 100.0, 53.0]);
    let side = face_at(&k, &web, [45.0, 50.0, 7.0], [45.0, 0.0, 35.0]);
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let tapered = 18.0 * (100.0 - 4.0 / 3.0 * LEG / 2.0_f64.sqrt());
    for (end, want) in [(BeadEnd::Square, 1800.0), (BeadEnd::Taper, tapered)] {
        let joints = [BeadJoint::Faces {
            bodies: [0, 1],
            faces: [side, top],
            joint: Box::new(joint.clone()),
        }];
        let sizes = [ChamferSize::Distances([LEG, LEG])];
        let mut parts = [&mut web, &mut base];
        let mut body =
            beads_among(&mut k, &mut parts, &joints, &sizes, 0.0, &[], [end; 2]).unwrap();
        let v = volume(&k, &mut body, ACCURACY);
        assert!((v - want).abs() <= 1e-5 * want, "{end:?}: {v} not {want}");
    }
}

/// A plate 6 thick lapped on a longer one, legs 6: the toe lies on the upper plate's own top edge,
/// 6 from the root, which runs beside the joint with the joint's ends. The strip ends at that edge,
/// so it is on the face.
#[test]
fn a_leg_as_long_as_the_face_is_high_is_proved_on_it() {
    let mut k = kernel();
    let lower = block(&mut k, [0.0; 3], [100.0, 50.0, 10.0]);
    let upper = block(&mut k, [0.0, 40.0, 10.0], [100.0, 50.0, LEG]);
    let front = face_at(&k, &upper, [50.0, 40.0, 10.0], [0.0, 40.0, 13.0]);
    let top = face_at(&k, &lower, [50.0, 0.0, 10.0], [0.0, 25.0, 10.0]);
    let joint = line([0.0, 40.0, 10.0], [100.0, 40.0, 10.0]);
    let blend = FootBlend::of_faces(&k, &upper, front, &lower, top, &joint).unwrap();
    blend
        .toes_on_bodies(&k, [&upper, &lower], [LEG, LEG], &[])
        .unwrap();
}

/// A pocket cut into the rod's face on the strip (x from 48 to 52, y from 62 to 68, z from 11 to
/// 14): its rim on the rod's face is convex, a hole in the face that doesn't cross the joint, so
/// the bead is built over it (#24180 W19 item 2): a hole under the toe on a curved support.
#[test]
fn a_pocket_in_a_curved_face_on_the_strip_is_built_over() {
    pocket_built_over(11.0);
}

/// The same pocket with its lower edge 2.99 from the root, where the strip's proof once stopped
/// deciding at the first leg the fit's search tried: built over too.
#[test]
fn a_pocket_at_the_first_leg_tried_is_built_over() {
    pocket_built_over(12.99);
}

/// The rod of the tests above with a pocket cut into its face from `bottom` to 14 (x from 48 to
/// 52, y from 62 to 68), legs 6: the toes hold, the pocket ignored as a hole; both bodies
/// unchanged.
fn pocket_built_over(bottom: f64) {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let plate = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 15.0, 50.0).unwrap();
    let pocket = block(&mut k, [48.0, 62.0, bottom], [4.0, 6.0, 14.0 - bottom]);
    let rod = boolean_difference(&mut k, rod, pocket).unwrap();
    let side = face_at(&k, &rod, [35.0, 50.0, 10.0], [35.0, 50.0, 60.0]);
    let top = face_at(&k, &plate, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = Curve::from(create_circle(Point3::new(50.0, 50.0, 10.0), 15.0).unwrap());
    let before = state(&k, &rod, &plate);
    let blend = FootBlend::of_faces(&k, &rod, side, &plate, top, &joint).unwrap();
    blend
        .toes_on_bodies(&k, [&rod, &plate], [LEG, LEG], &[])
        .unwrap();
    assert!(state(&k, &rod, &plate) == before, "a part changed");
}

/// Two parts made by booleans, which leave some edge uses without their uv curves (saved as
/// none) that the kernel makes on demand when a point is classified on a face: an L of walls
/// (x in [0, 50], y in [0, 10] and x in [0, 10], y in [0, 50], 40 high) standing on a separate
/// floor ([-60, 60]^2 x [-10, 0], with a stub [40, 60]^2 x [0, 5] on its top). The walls' face
/// at y = 10 and the floor's top meet along y = 10, z = 0. Both parts keep their file and their
/// state through `of_faces`, `toes_on_bodies` and `body` where the bead is built (x from 20 to
/// 45), and through `of_faces` where it is refused (the joint run on to x = 70, past the walls'
/// end): each side is read on a copy of its part.
#[test]
fn parts_made_by_booleans_are_only_read_whether_the_bead_is_built_or_refused() {
    use solidcore::boolean::api_brep::boolean_union;
    let mut k = kernel();
    let a = block(&mut k, [0.0; 3], [50.0, 10.0, 40.0]);
    let b = block(&mut k, [0.0; 3], [10.0, 50.0, 40.0]);
    let walls = boolean_union(&mut k, a, b).unwrap();
    let plate = block(&mut k, [-60.0, -60.0, -10.0], [120.0, 120.0, 10.0]);
    let stub = block(&mut k, [40.0, 40.0, 0.0], [20.0, 20.0, 5.0]);
    let floor = boolean_union(&mut k, plate, stub).unwrap();
    let without = [&walls, &floor]
        .iter()
        .any(|p| String::from_utf8_lossy(&smb(&k, p)).contains(" 9999999 "));
    assert!(
        without,
        "every edge use of both parts has its uv curve: the test checks nothing"
    );
    let side = face_at(&k, &walls, [30.0, 10.0, 0.0], [30.0, 10.0, 40.0]);
    let top = face_at(&k, &floor, [0.0, -60.0, 0.0], [-60.0, 0.0, 0.0]);
    let before = state(&k, &walls, &floor);
    let joint = line([20.0, 10.0, 0.0], [45.0, 10.0, 0.0]);
    let blend = FootBlend::of_faces(&k, &walls, side, &floor, top, &joint).unwrap();
    assert!(
        state(&k, &walls, &floor) == before,
        "a part changed in of_faces"
    );
    blend
        .toes_on_bodies(&k, [&walls, &floor], [LEG, LEG], &[])
        .unwrap();
    assert!(
        state(&k, &walls, &floor) == before,
        "a part changed in toes_on_bodies"
    );
    blend
        .body(&mut k, [LEG, LEG], 0.0, WELD_FIT_TOLERANCE)
        .unwrap();
    assert!(
        state(&k, &walls, &floor) == before,
        "a part changed in body"
    );
    let past = line([20.0, 10.0, 0.0], [70.0, 10.0, 0.0]);
    let got = FootBlend::of_faces(&k, &walls, side, &floor, top, &past);
    assert!(
        got.is_err(),
        "the joint past the walls' end was not refused"
    );
    assert!(
        state(&k, &walls, &floor) == before,
        "a part changed in a refused of_faces: {got:?}"
    );
}

/// A fault reading a face's edge is `joints_between`'s error in either order, not fewer joints or
/// none (#26408): the tee's web foot given a B-spline line and a zero-length interval, which the
/// curve does not trim to. Both orders give the trim's own error.
#[test]
fn a_fault_trimming_a_face_s_edge_is_the_joints_error_in_either_order() {
    use solidcore::blend::weld_bead::joints_between;
    use solidcore::error::EntityRef;
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::geom::object::ObjectRef;
    use solidcore::nurbs::b_spline_curve::BSplineCurve;
    use solidcore::nurbs::b_spline_curve_n_lib::TrimMode;
    use solidcore::topology::edge::NotifyEnv;

    let mut k = kernel();
    let (mut web, side, base, top) = tee(&mut k);
    let foot = edge_at(&k, &web, [45.0, 50.0, 10.0]);
    let curve = Curve::from(
        BSplineCurve::create_line_segment(
            3,
            Point3::new(45.0, 0.0, 10.0),
            Point3::new(45.0, 100.0, 10.0),
        )
        .unwrap(),
    );
    let middle = curve.natural_interval().evaluate(0.5);
    let point = Extent1d::from_min_max(middle, middle);
    let mut records = NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    let key_of = |_: EntityRef| ObjectRef {
        type_code: 0,
        key: ObjectKey(1),
    };
    let mut env = NotifyEnv {
        records: &mut records,
        attributes: &mut attributes,
        context: None,
        key_of: &key_of,
    };
    edge::replace_3d_curve(&mut web, foot, Some(curve.clone()), &mut env).unwrap();
    edge::set_interval(&mut web, foot, &point).unwrap();
    let (mut trimmed, mut asked) = (curve, point);
    let want = trimmed.trim(&k, &mut asked, TrimMode::Silent).unwrap_err();
    assert_eq!(
        joints_between(&k, &web, side, &base, top).unwrap_err(),
        want
    );
    assert_eq!(
        joints_between(&k, &base, top, &web, side).unwrap_err(),
        want
    );
}

/// A web only 3 high with a hole through it from 1 to 2 above the base (y from 41 to 49),
/// legs 6: no toe up the web at 6, and the leg its feet are found at, 3, puts the web's strip
/// over the hole. The hole doesn't cross the joint, so the strip is built over it (#24180 W19
/// item 2): refused as a station with no toe, with the leg the web's height allows, 3, which a
/// retry passes; both bodies unchanged.
#[test]
fn a_station_with_no_toe_names_a_leg_the_faces_hold() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let web = block(&mut k, [45.0, 0.0, 10.0], [10.0, 100.0, 3.0]);
    let hole = block(&mut k, [44.0, 41.0, 11.0], [12.0, 8.0, 1.0]);
    let web = boolean_difference(&mut k, web, hole).unwrap();
    let side = face_at(&k, &web, [45.0, 50.0, 10.0], [45.0, 0.0, 11.5]);
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let before = state(&k, &web, &base);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let err = blend
        .toes_on_bodies(&k, [&web, &base], [LEG, LEG], &[])
        .unwrap_err();
    assert!(format!("{err:?}").contains("NoToeAtLeg"), "{err:?}");
    let fit = err.fit().unwrap_or_else(|| panic!("no fit: {err:?}"));
    assert_eq!(fit.measure, FitMeasure::Leg, "{err}");
    assert!(
        fit.size >= 3.0 - bracket(3.0) - ZONE && fit.size <= 3.0 + ZONE + SLACK,
        "{}",
        fit.size
    );
    blend
        .toes_on_bodies(&k, [&web, &base], [fit.size, LEG], &[])
        .unwrap();
    assert!(state(&k, &web, &base) == before, "a part changed");
}

/// A hole through the base under the strip's middle (x from 40 to 44, y from 45 to 55) and a
/// weld over the first 30 of the joint only: the strip is proved over that span, its point on
/// the face at the span's middle, so the hole past the span refuses nothing. Over the whole
/// joint the hole is under the strip, and the bead is built over it (#24180 W19 item 2).
#[test]
fn a_hole_past_the_weld_s_span_does_not_refuse_it() {
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let (web, side, base, _) = tee(&mut k);
    let hole = block(&mut k, [40.0, 45.0, -1.0], [4.0, 10.0, 12.0]);
    let base = boolean_difference(&mut k, base, hole).unwrap();
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let before = state(&k, &web, &base);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let (lo, hi) = (blend.interval().min(), blend.interval().max());
    let span = [lo, lo + 0.3 * (hi - lo)];
    blend
        .toes_on_bodies(&k, [&web, &base], [LEG, LEG], &[span])
        .unwrap();
    blend
        .toes_on_bodies(&k, [&web, &base], [LEG, LEG], &[])
        .unwrap();
    assert!(state(&k, &web, &base) == before, "a part changed");
}

/// A cancelled strip proof stops at its next pair: on the tee (two planes: no strip is
/// enclosed, and nothing else of the foot blend polls the kernel's token) the call's last
/// poll is the strip proof's own, and cancelled there the call returns the foot blend's
/// cancellation.
#[test]
fn a_cancelled_strip_proof_stops_at_its_next_pair() {
    use solidcore::kernel::CancelToken;
    let mut k = kernel();
    let (web, side, base, top) = tee(&mut k);
    let joint = line([45.0, 0.0, 10.0], [45.0, 100.0, 10.0]);
    let blend = FootBlend::of_faces(&k, &web, side, &base, top, &joint).unwrap();
    let counting = CancelToken::after_polls(u64::MAX);
    k.set_cancel_token(counting.clone());
    blend
        .toes_on_bodies(&k, [&web, &base], [LEG, LEG], &[])
        .unwrap();
    let total = counting.polls().unwrap();
    assert!(total > 0, "the call polls nothing");
    k.set_cancel_token(CancelToken::after_polls(total));
    let got = blend.toes_on_bodies(&k, [&web, &base], [LEG, LEG], &[]);
    assert!(
        matches!(
            got,
            Err(SolidError::Cancelled {
                operation: "blend::foot_blend"
            })
        ),
        "{got:?}"
    );
}

/// A part that ends before the edge welded along it does (T208): a web 140 long, y from -20 to
/// 120, standing on a base 100 long. Its foot lies on the base's top from y = 0 to 100 only; that
/// stretch is the one joint, in either order of the faces, said to be cut short: 100 of the edge's
/// 140, its ends at y = 0 and y = 100 (inside the base by up to three times the zone tolerance: a
/// point that near the base's end is on its top, and a cut end is pulled back by twice it). A web overhanging one end only
/// (y from 30 to 130) gives its stretch from 30 to 100. A web on the base whole is not cut short;
/// neither part changes.
#[test]
fn a_joint_past_a_part_s_end_is_cut_short_at_that_end() {
    use solidcore::blend::weld_bead::joints_found_between;
    let mut k = kernel();
    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let top = face_at(&k, &base, [50.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    for (from, to, cut) in [
        (-20.0, 120.0, true),
        (30.0, 130.0, true),
        (0.0, 100.0, false),
    ] {
        let web = block(&mut k, [45.0, from, 10.0], [10.0, to - from, 50.0]);
        let side = face_at(
            &k,
            &web,
            [45.0, 0.5 * (from + to), 10.0],
            [45.0, from, 35.0],
        );
        let before = state(&k, &web, &base);
        let (lo, hi) = (from.max(0.0), to.min(100.0));
        for (name, found) in [
            (
                "web first",
                joints_found_between(&k, &web, side, &base, top).unwrap(),
            ),
            (
                "base first",
                joints_found_between(&k, &base, top, &web, side).unwrap(),
            ),
        ] {
            assert_eq!(found.len(), 1, "{from} {name}: {found:?}");
            let joint = found.first().unwrap();
            let interval = joint.curve.natural_interval();
            let at = [
                joint.curve.evaluate_point(&k, interval.min()).unwrap(),
                joint.curve.evaluate_point(&k, interval.max()).unwrap(),
            ]
            .map(|p| {
                assert!(
                    (p.x - 45.0).abs() <= 1e-9 && (p.z - 10.0).abs() <= 1e-9,
                    "{from} {name}: {p:?}"
                );
                p.y
            });
            // an end is where the base ends when it is not one of the web's own ends
            if let Some(c) = joint.cut_short {
                let base_ends = at.map(|y| (y - from).abs() > 1.0 && (y - to).abs() > 1.0);
                assert_eq!(c.ends, base_ends, "{from} {name}: {at:?}");
            }
            // a cut end lies inside the base, by up to twice the zone tolerance (a point within it
            // past the boundary counts as on the face, and the end is pulled back by twice that)
            let mut ys = at;
            ys.sort_by(f64::total_cmp);
            let [y0, y1] = ys;
            assert!(
                (y0 - lo).abs() <= 3.0 * ZONE && (y1 - hi).abs() <= 3.0 * ZONE,
                "{from} {name}: {ys:?}"
            );
            match joint.cut_short {
                Some(c) => {
                    assert!(cut, "{from} {name}: cut short {c:?}");
                    assert!(
                        (c.length - (hi - lo)).abs() <= 6.0 * ZONE
                            && (c.edge_length - (to - from)).abs() <= 1e-9,
                        "{from} {name}: {c:?}"
                    );
                }
                None => assert!(!cut, "{from} {name}: not cut short"),
            }
        }
        assert!(state(&k, &web, &base) == before, "{from}: a part changed");
    }
}

/// Two more parts ending mid-weld (T208, #27265 review), in either order of the faces. A base ending
/// at x = 45 under a web standing past both its ends (y from -20 to 120): the base's top edge lies
/// on the web's side whole, and the web's foot on the base's top from y = 0 to 100. That is one
/// joint, the base's edge, not cut short. A web from y = 0 to 140 on a base from y = 138: only the
/// web's last station lies on the base, and the joint from y = 138 to 140 is still found, cut short
/// at the base's end only (2 of 140).
#[test]
fn a_joint_found_from_both_faces_or_at_one_station_is_found_once() {
    use solidcore::blend::weld_bead::joints_found_between;
    let mut k = kernel();
    let base = block(&mut k, [0.0; 3], [45.0, 100.0, 10.0]);
    let top = face_at(&k, &base, [20.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    let web = block(&mut k, [45.0, -20.0, 10.0], [10.0, 140.0, 50.0]);
    let side = face_at(&k, &web, [45.0, 50.0, 10.0], [45.0, -20.0, 35.0]);
    for found in [
        joints_found_between(&k, &web, side, &base, top).unwrap(),
        joints_found_between(&k, &base, top, &web, side).unwrap(),
    ] {
        let [joint] = found.as_slice() else {
            panic!("one joint: {found:?}");
        };
        assert!(joint.cut_short.is_none(), "{joint:?}");
        let interval = joint.curve.natural_interval();
        let mut ys =
            [interval.min(), interval.max()].map(|t| joint.curve.evaluate_point(&k, t).unwrap().y);
        ys.sort_by(f64::total_cmp);
        assert!(
            ys[0].abs() <= 1e-9 && (ys[1] - 100.0).abs() <= 1e-9,
            "{ys:?}"
        );
    }

    let base = block(&mut k, [0.0, 138.0, 0.0], [100.0, 100.0, 10.0]);
    let top = face_at(&k, &base, [50.0, 138.0, 10.0], [0.0, 188.0, 10.0]);
    let web = block(&mut k, [45.0, 0.0, 10.0], [10.0, 140.0, 50.0]);
    let side = face_at(&k, &web, [45.0, 70.0, 10.0], [45.0, 0.0, 35.0]);
    for found in [
        joints_found_between(&k, &web, side, &base, top).unwrap(),
        joints_found_between(&k, &base, top, &web, side).unwrap(),
    ] {
        let [joint] = found.as_slice() else {
            panic!("one joint: {found:?}");
        };
        let Some(cut) = joint.cut_short else {
            panic!("cut short: {joint:?}");
        };
        let interval = joint.curve.natural_interval();
        let ys =
            [interval.min(), interval.max()].map(|t| joint.curve.evaluate_point(&k, t).unwrap().y);
        assert_eq!(cut.ends, ys.map(|y| y < 139.0), "{ys:?}");
        let mut sorted = ys;
        sorted.sort_by(f64::total_cmp);
        assert!(
            (sorted[0] - 138.0).abs() <= 3.0 * ZONE && (sorted[1] - 140.0).abs() <= 1e-9,
            "{ys:?}"
        );
        assert!(
            (cut.length - 2.0).abs() <= 6.0 * ZONE && (cut.edge_length - 140.0).abs() <= 1e-9,
            "{cut:?}"
        );
    }
}

/// A gap in a joint is told from a part's end (#24180 W19). A web from y = 0 to 140 on a base from
/// y = 0 to 100 with a slot through it under the web's foot (y from 30 to 50): the web's foot lies
/// on the base from y = 0 to 30 and from 50 to 100, two joints cut short. The ends at the slot, at
/// y = 30 and 50, face another stretch of the same edge: a gap. The end at y = 100 is where the
/// base ends, and y = 0 is the web's own end, neither a gap.
#[test]
fn a_joint_cut_at_a_slot_tells_the_gap_from_the_part_s_end() {
    use solidcore::blend::weld_bead::joints_found_between;
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    let base = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
    let slot = block(&mut k, [40.0, 30.0, -1.0], [20.0, 20.0, 12.0]);
    let base = boolean_difference(&mut k, base, slot).unwrap();
    let top = face_at(&k, &base, [20.0, 10.0, 10.0], [0.0, 10.0, 10.0]);
    let web = block(&mut k, [45.0, 0.0, 10.0], [10.0, 140.0, 50.0]);
    let side = face_at(&k, &web, [45.0, 70.0, 10.0], [45.0, 0.0, 35.0]);
    for (name, found) in [
        (
            "web first",
            joints_found_between(&k, &web, side, &base, top).unwrap(),
        ),
        (
            "base first",
            joints_found_between(&k, &base, top, &web, side).unwrap(),
        ),
    ] {
        assert_eq!(found.len(), 2, "{name}: {found:?}");
        for joint in &found {
            let Some(cut) = joint.cut_short else {
                panic!("{name}: cut short: {joint:?}");
            };
            let interval = joint.curve.natural_interval();
            let ys = [interval.min(), interval.max()]
                .map(|t| joint.curve.evaluate_point(&k, t).unwrap().y);
            let at_slot = ys.map(|y| (y - 30.0).abs() < 1.0 || (y - 50.0).abs() < 1.0);
            let at_base_end = ys.map(|y| (y - 100.0).abs() < 1.0);
            assert_eq!(cut.gaps, at_slot, "{name}: {ys:?} {cut:?}");
            let part_ends = [0, 1].map(|i| cut.ends[i] && !cut.gaps[i]);
            assert_eq!(part_ends, at_base_end, "{name}: {ys:?} {cut:?}");
        }
    }
}

/// A slot through the base narrower than the step the joint is read at (100 / 64 = 1.5625) cuts it
/// all the same, in either order of the faces (#31817). The web's foot runs along x = 45 from y = 0
/// to 100:
/// - y from 31.4 to 32.4, between the stations at 31.25 and 32.8125: joints 31.4 and
///   100 - 32.4 = 67.6 long;
/// - y from 31.25 to 32.8125, a station on each side of the slot: 31.25 and 67.1875;
/// - y from 31.4 to 32.4 but x only up to 45, so the slot is flush with the web's side, on the
///   bead's side of it, and the line runs along its edge: 31.4 and 67.6, as in the first;
/// - y from 31.4 to 32.4 and x from 45 on, under the web: the bead's side is whole, one joint, 100.
#[test]
fn a_slot_narrower_than_the_step_between_two_stations_cuts_the_joint() {
    use solidcore::blend::weld_bead::joints_found_between;
    use solidcore::boolean::api_brep::boolean_difference;
    let mut k = kernel();
    for (name, lo, size, lengths) in [
        ("in one step", [40.0, 31.4], [20.0, 1.0], vec![31.4, 67.6]),
        (
            "at the step's ends",
            [40.0, 31.25],
            [20.0, 1.5625],
            vec![31.25, 67.1875],
        ),
        ("flush", [35.0, 31.4], [10.0, 1.0], vec![31.4, 67.6]),
        ("under the web", [45.0, 31.4], [10.0, 1.0], vec![100.0]),
    ] {
        let (web, side, base, _) = tee(&mut k);
        let slot = block(&mut k, [lo[0], lo[1], -1.0], [size[0], size[1], 12.0]);
        let base = boolean_difference(&mut k, base, slot).unwrap();
        let top = face_at(&k, &base, [20.0, 10.0, 10.0], [0.0, 10.0, 10.0]);
        for found in [
            joints_found_between(&k, &web, side, &base, top).unwrap(),
            joints_found_between(&k, &base, top, &web, side).unwrap(),
        ] {
            assert_eq!(found.len(), lengths.len(), "{name}: {found:?}");
            let mut got = Vec::new();
            for joint in &found {
                let over = joint.curve.natural_interval();
                let ys =
                    [over.min(), over.max()].map(|t| joint.curve.evaluate_point(&k, t).unwrap().y);
                got.push((ys[1] - ys[0]).abs());
                let Some(cut) = joint.cut_short else {
                    assert_eq!(lengths.len(), 1, "{name}: not cut short: {joint:?}");
                    continue;
                };
                // the end at the slot faces the other stretch; the other end is the web's own
                let at_slot = ys.map(|y| y > 1.0 && y < 99.0);
                assert_eq!((cut.ends, cut.gaps), (at_slot, at_slot), "{name}: {ys:?}");
                assert!((cut.edge_length - 100.0).abs() <= 1e-9, "{name}: {cut:?}");
            }
            got.sort_by(f64::total_cmp);
            for (length, expected) in got.iter().zip(&lengths) {
                assert!(
                    (length - expected).abs() <= 3.0 * ZONE,
                    "{name}: {got:?} for {lengths:?}"
                );
            }
        }
    }
}

/// A round foot is cut as a straight one is: a rod of radius 10 at (50, 50) on a plate, in either
/// order of the faces. A slot 4 wide takes `20 asin(0.2)` = 4.027 of the foot's 62.832:
/// - across from the seam (x = 60), the rest is two pieces of 29.402 that meet at the seam;
/// - over the seam, it is one piece of 58.805;
/// - a plate that ends at x = 56 holds all but `20 acos(0.6)` = 18.546: one piece of 44.286.
///
/// The first is built: one sound body, joined at the seam. Its section is 18 mm2 with its centre at
/// radius 12 round `2 (pi - asin 0.2)`: 1270.18 mm3 where its ends are square to the foot, and 7.32
/// more at each end that runs on along the slot's side.
#[test]
fn a_round_foot_over_a_slot_gets_one_bead_up_to_it() {
    use solidcore::blend::foot_blend::BeadEnd;
    use solidcore::blend::weld_bead::{beads_among, joints_found_between, BeadJoint};
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::surface::procedural_blend::chamfer::ChamferSize;
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    let mut k = kernel();
    for (name, at, size, lengths) in [
        (
            "across from the seam",
            [25.0, 48.0],
            [20.0, 4.0],
            vec![29.402, 29.402],
        ),
        ("over the seam", [55.0, 48.0], [20.0, 4.0], vec![58.805]),
        ("past the plate", [56.0, -1.0], [50.0, 102.0], vec![44.286]),
    ] {
        let plate = block(&mut k, [0.0; 3], [100.0, 100.0, 10.0]);
        let cut = block(&mut k, [at[0], at[1], -1.0], [size[0], size[1], 12.0]);
        let mut plate = boolean_difference(&mut k, plate, cut).unwrap();
        let top = face_at(&k, &plate, [20.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
        let mut rod = create_cylinder(&mut k, Point3::new(50.0, 50.0, 10.0), 10.0, 50.0).unwrap();
        let side = face_at(&k, &rod, [60.0, 50.0, 10.0], [60.0, 50.0, 60.0]);
        let found = joints_found_between(&k, &rod, side, &plate, top).unwrap();
        let other = joints_found_between(&k, &plate, top, &rod, side).unwrap();
        for found in [&found, &other] {
            let got: Vec<f64> = found.iter().map(|j| j.cut_short.unwrap().length).collect();
            assert_eq!(got.len(), lengths.len(), "{name}: {got:?}");
            for (length, expected) in got.iter().zip(&lengths) {
                assert!((length - expected).abs() <= 1e-3, "{name}: {got:?}");
            }
        }
        if found.len() != 2 {
            continue;
        }
        let joints: Vec<BeadJoint> = found
            .iter()
            .map(|j| BeadJoint::Faces {
                bodies: [0, 1],
                faces: [side, top],
                joint: Box::new(j.curve.clone()),
            })
            .collect();
        let sizes = [ChamferSize::Distances([LEG, LEG]); 2];
        let ends = [BeadEnd::Square; 2];
        let mut parts = [&mut rod, &mut plate];
        let mut body = beads_among(&mut k, &mut parts, &joints, &sizes, 0.0, &[], ends).unwrap();
        // a lump is two shells, its outside and its inside
        assert_eq!(body.shells().len(), 2, "{name}: not joined at the seam");
        let checked = check_brep(&mut k, &mut body, CheckLevel::Level2).unwrap();
        let fails: Vec<String> = checked.failures().map(|r| format!("{r:?}")).collect();
        assert!(fails.is_empty(), "{name}: {fails:?}");
        let v = volume(&k, &mut body, 1e-6);
        assert!((1269.0..=1286.0).contains(&v), "{name}: {v}");
    }
}

/// Joints of the two faces that overlap only in part are refused by `joints_between` in either
/// order (#26408). A base ending at x = 45 and a web standing beyond it at x = 45, touching it
/// along the line x = 45, z = 10: the base's top edge and the web's foot both lie on that line
/// along y from 0 to 100, found from both faces as one joint. The web's foot shortened to y from
/// 0 to 60 (its interval set over that stretch) lies all along the base's edge, a joint over its
/// whole 100: it is that joint, found once. The base's edge shortened too, to y from 40 to 100,
/// neither lies all along the other: they overlap from 40 to 60, in part.
#[test]
fn joints_overlapping_only_in_part_are_refused_in_either_order() {
    use solidcore::blend::weld_bead::joints_between;
    use solidcore::geom::extent1d::Extent1d;
    let mut k = kernel();
    let mut base = block(&mut k, [0.0; 3], [45.0, 100.0, 10.0]);
    let mut web = block(&mut k, [45.0, 0.0, 10.0], [10.0, 100.0, 50.0]);
    let side = face_at(&k, &web, [45.0, 50.0, 10.0], [45.0, 0.0, 35.0]);
    let top = face_at(&k, &base, [20.0, 0.0, 10.0], [0.0, 50.0, 10.0]);
    for joints in [
        joints_between(&k, &web, side, &base, top).unwrap(),
        joints_between(&k, &base, top, &web, side).unwrap(),
    ] {
        assert_eq!(joints.len(), 1, "one joint found from both faces");
    }
    // the edge on the joint's line, kept over the 60 at its end at y = 0 or the 60 at y = 100
    let shorten = |k: &Kernel, body: &mut Brep, at_start: bool| {
        let e = edge_at(k, body, [45.0, 50.0, 10.0]);
        let whole = edge::interval(body, e).unwrap();
        let curve = edge::curve(body, e).unwrap().unwrap().clone();
        let from_y0 = curve.evaluate_point(k, whole.min()).unwrap().y.abs() < 1e-9;
        let (t0, t1) = (whole.min(), whole.max());
        let kept = 0.6 * (t1 - t0);
        let part = if from_y0 == at_start {
            Extent1d::from_min_max(t0, t0 + kept)
        } else {
            Extent1d::from_min_max(t1 - kept, t1)
        };
        edge::set_interval(body, e, &part).unwrap();
    };
    shorten(&k, &mut web, true);
    for joints in [
        joints_between(&k, &web, side, &base, top).unwrap(),
        joints_between(&k, &base, top, &web, side).unwrap(),
    ] {
        let [joint] = joints.as_slice() else {
            panic!("one joint, the longer: {}", joints.len());
        };
        let over = joint.natural_interval();
        let ends = [over.min(), over.max()].map(|t| joint.evaluate_point(&k, t).unwrap());
        assert!((ends[0].distance(ends[1]) - 100.0).abs() < 1e-9, "{ends:?}");
    }
    shorten(&k, &mut base, false);
    for got in [
        joints_between(&k, &web, side, &base, top),
        joints_between(&k, &base, top, &web, side),
    ] {
        assert!(
            matches!(
                &got,
                Err(SolidError::InvalidInput {
                    reason: "joints of the two faces that overlap only in part",
                    ..
                })
            ),
            "{got:?}"
        );
    }
}
