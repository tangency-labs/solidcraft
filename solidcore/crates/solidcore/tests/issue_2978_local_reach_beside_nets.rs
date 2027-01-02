//! The local operation's reach beside bare B-spline nets: planes moved beside the walls of
//! `Solids/extrusion.smb`, two of which are extrusions with no analytic label (of a cubic
//! B-spline and of a rational curve of lines and an arc; the reader makes its other faces
//! planes and cylinders), build sound bodies of their closed-form volumes instead of being
//! refused as `ReachUncertified`; so does the base of `Solids/pyramid.smb` moved up,
//! beside sides stored as bare B-spline nets; and
//! the planes moved over the curved nets of `Solids/nurb_fillet.smb` (the cases whose
//! extension can leave a body that is no manifold solid) are built sound or refused with
//! the input left as it came in, never returned unsound. A surface of revolution with no
//! analytic label (a Bézier profile turned 90°) moved out beside its caps and half-planes
//! builds the sound body of its Pappus volume, and a half-plane moved past the turn's end,
//! which the executive does not turn on, is refused.
//!
//! Each case but the revolution's is a goldens case of `topology.brep_local_operation`, made as its runner makes
//! it: a face's surface replaced by the plane through the point at the middle of its UV
//! domain, moved `offset` along the surface's normal there, the normal tilted by `tilt`.
//!
//! The solids are the upstream test files, read when the pinned upstream checkout is
//! present (the tests are skipped otherwise, as in CI's test job).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::math::det;

#[path = "support/offset_fixture.rs"]
mod offset_fixture;

use offset_fixture::Notifications;
use solidcore::error::offset::OffsetFailure;
use solidcore::error::Reason;
use solidcore::geom::attribute::AttributeStore;
use solidcore::mass::integrator::properties::{brep_volume_default, face_area, face_centroid};
use solidcore::math::{Point3, Vec3};
use solidcore::nurbs::knots::Side;
use solidcore::surface::plane::Plane;
use solidcore::surface::surface::Surface;
use solidcore::topology::brep::local_operation::local_operation;
use solidcore::topology::brep::p1 as bp1;
use solidcore::topology::brep::p10::TopologyEnv;
use solidcore::topology::brep::p7::read_from_file;
use solidcore::topology::database_io::FileType;
use solidcore::topology::face::p2 as face_ops;
use solidcore::topology::topology::NotifyRecords;
use solidcore::topology::FaceId;
use solidcore::{Brep, CancelToken, Kernel};

/// The upstream test file `Solids/<name>`, or `None` without the upstream checkout.
fn solid(k: &mut Kernel, name: &str) -> Option<Brep> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../upstream/TestFiles/pt_TestFiles/Solids")
        .join(name);
    let Ok(bytes) = std::fs::read(&path) else {
        assert!(
            std::env::var_os("SOLIDCORE_REQUIRE_UPSTREAM").is_none(),
            "SOLIDCORE_REQUIRE_UPSTREAM is set and the upstream test file is missing: {}",
            path.display()
        );
        eprintln!("unavailable upstream test file: {}", path.display());
        return None;
    };
    let mut b = Brep::new_with_infinite_region().unwrap();
    let mut records = NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    let key = solidcore::topology::loopuse::notify_ref;
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &key,
        records: &mut records,
        next_key: 1 << 50,
    };
    read_from_file(k, &mut b, bytes, FileType::Ascii, false, &mut env).unwrap();
    b.use_arena_naming().unwrap();
    Some(b)
}

/// The plane the goldens runner gives face `index` (`GetFaces` order): through the point
/// at the middle of its UV domain moved `offset` along the normal there, the normal plus
/// `tilt`: the face, and the plane's origin and normal.
fn plane_for(
    k: &Kernel,
    b: &Brep,
    index: usize,
    offset: f64,
    tilt: [f64; 3],
) -> (FaceId, (Point3, Vec3)) {
    let face = bp1::faces(b, None).unwrap()[index];
    let surface = face_ops::surface(b, face).unwrap().unwrap();
    let uv = b.face(face).unwrap().uv_domain.evaluate(0.5, 0.5);
    let p = surface.evaluate_point(k, uv).unwrap();
    let n = surface
        .evaluate_normal(k, uv, Side::Left, Side::Left)
        .unwrap();
    let origin = Point3::new(p.x + n.x * offset, p.y + n.y * offset, p.z + n.z * offset);
    let normal = Vec3::new(n.x + tilt[0], n.y + tilt[1], n.z + tilt[2]);
    (face, (origin, normal))
}

/// `b`'s faces `moves` (index, offset, tilt) given their planes by a local operation; the
/// planes' origins and normals.
fn moved(
    k: &mut Kernel,
    b: &mut Brep,
    moves: &[(usize, f64, [f64; 3])],
) -> solidcore::Result<Vec<(Point3, Vec3)>> {
    let (faces, planes): (Vec<FaceId>, Vec<(Point3, Vec3)>) = moves
        .iter()
        .map(|&(i, offset, tilt)| plane_for(k, b, i, offset, tilt))
        .unzip();
    let surfaces = planes
        .iter()
        .map(|&(o, n)| Surface::from(Plane::from_normal(o, n)))
        .collect();
    let mut notifications = Notifications::new(b);
    local_operation(k, b, &faces, surfaces, &mut notifications.context())?;
    Ok(planes)
}

/// The face of `b` whose surface's point at the middle of its domain is at height `z`, and
/// whose normal there is along z (a cap of the extrusion).
fn cap_at(k: &Kernel, b: &Brep, z: f64) -> FaceId {
    let caps: Vec<FaceId> = bp1::faces(b, None)
        .unwrap()
        .into_iter()
        .filter(|&f| {
            let s = face_ops::surface(b, f).unwrap().unwrap();
            let uv = b.face(f).unwrap().uv_domain.evaluate(0.5, 0.5);
            let p = s.evaluate_point(k, uv).unwrap();
            let n = s.evaluate_normal(k, uv, Side::Left, Side::Left).unwrap();
            (p.z - z).abs() < 1e-9 && n.x.abs() < 1e-9 && n.y.abs() < 1e-9
        })
        .collect();
    assert_eq!(caps.len(), 1, "{caps:?}");
    caps[0]
}

/// The integrators' accuracy, and the agreement asked of two integrals at it.
const ACCURACY: f64 = 1e-6;
/// The accuracy the revolution's volumes are integrated at (against Pappus).
const TIGHT: f64 = 1e-10;
const AGREE: f64 = 1e-5;

/// The volume of the manifold solid `b`, integrated at [`ACCURACY`].
fn volume(k: &mut Kernel, b: &mut Brep) -> solidcore::Result<f64> {
    brep_volume_default(k, b, ACCURACY)
}

/// Walls of the extrusion (z from 0 to 10) moved onto planes, the caps kept: the result
/// is the prism over its bottom cap, ten times the cap's area, and sound, and each new wall
/// stands on its plane (at least four of the body's vertices on it, two at each cap).
fn walls_moved_build_their_prism(moves: &[(usize, f64, [f64; 3])]) {
    let mut k = Kernel::default();
    let Some(mut b) = solid(&mut k, "extrusion.smb") else {
        return;
    };
    let faces = bp1::faces(&b, None).unwrap().len();
    let planes = moved(&mut k, &mut b, moves).unwrap();
    for (o, n) in planes {
        let n = n * (1.0 / n.length());
        let on: Vec<f64> = b
            .vertex_list()
            .iter()
            .map(|&v| solidcore::topology::vertex::point(&b, v).unwrap())
            .filter(|p| (*p - o).dot(n).abs() <= b.tolerance())
            .map(|p| p.z)
            .collect();
        let at = |z: f64| {
            on.iter()
                .filter(|&&h| (h - z).abs() <= b.tolerance())
                .count()
        };
        assert!(at(0.0) >= 2 && at(10.0) >= 2, "{on:?}");
    }
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    assert_eq!(bp1::faces(&b, None).unwrap().len(), faces);
    let v = volume(&mut k, &mut b).unwrap();
    let bottom = cap_at(&k, &b, 0.0);
    let want = 10.0 * face_area(&k, &mut b, bottom, ACCURACY).unwrap();
    assert!((v - want).abs() <= AGREE * want, "{v} vs {want}");
}

/// gen0000: the quarter cylinder wall (face 4) given its tangent plane moved out 1.14, and
/// the cubic wall (face 2) its tangent plane at its middle. Each new plane meets the caps,
/// the flat wall beside them and the rational wall (face 5, an extrusion), whose ruled
/// extension past its end the moved planes reach.
#[test]
fn two_walls_given_planes_out_build_the_prism_of_their_profile() {
    walls_moved_build_their_prism(&[(4, 1.143_604_136_567_873_7, [0.0; 3]), (2, 0.0, [0.0; 3])]);
}

/// gen0021: the same two walls, both moved out (0.20 and 0.55).
#[test]
fn two_walls_moved_out_build_the_prism_of_their_profile() {
    walls_moved_build_their_prism(&[
        (4, 0.202_101_138_781_204_4, [0.0; 3]),
        (2, 0.548_365_023_570_791_1, [0.0; 3]),
    ]);
}

/// gen0048: the cubic wall (face 2) given its tangent plane at its middle.
#[test]
fn a_cubic_wall_given_its_tangent_plane_builds_the_prism_of_its_profile() {
    walls_moved_build_their_prism(&[(2, 0.0, [0.0; 3])]);
}

/// gen0041: the top cap (face 1) moved down 0.16 and tilted. The walls keep their surfaces
/// and meet it along their rulings (the two extrusions as nets); the body is the solid over the
/// bottom cap under the tilted plane, whose volume is the cap's area times the plane's
/// height over the cap's centroid (the height is linear), and sound.
#[test]
fn a_top_moved_down_and_tilted_holds_its_height_over_the_centroid() {
    let mut k = Kernel::default();
    let Some(mut b) = solid(&mut k, "extrusion.smb") else {
        return;
    };
    let bottom = cap_at(&k, &b, 0.0);
    let (area, centroid) = face_centroid(&k, &mut b, bottom, ACCURACY).unwrap();
    let tilt = [
        -0.095_716_453_310_687_6,
        0.014_193_158_954_830_198,
        -0.155_603_183_282_545_88,
    ];
    let planes = moved(&mut k, &mut b, &[(1, -0.163_195_178_504_810_47, tilt)]).unwrap();
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    // the plane's height over the centroid: (x − o)·n = 0 solved for z
    let (o, n) = planes[0];
    let height = o.z - ((centroid.x - o.x) * n.x + (centroid.y - o.y) * n.y) / n.z;
    let want = area * height;
    let v = volume(&mut k, &mut b).unwrap();
    assert!((v - want).abs() <= AGREE * want, "{v} vs {want}");
}

/// gen0076: the base of `Solids/pyramid.smb` (a plane) moved up 1.31 toward the apex. Two
/// of the sides are nets off their planes by the rounding of their stored points (single
/// precision: 1.9e-6); the base meets them on their nets. What is left is the pyramid above
/// the new base, similar to the old one: the volume times `((h − d) / h)³`, `h` the apex's
/// height over the old base, `d` the move.
#[test]
fn a_pyramid_base_moved_up_leaves_the_similar_pyramid_above_it() {
    let mut k = Kernel::default();
    let Some(mut b) = solid(&mut k, "pyramid.smb") else {
        return;
    };
    let before = volume(&mut k, &mut b).unwrap();
    let h = b
        .vertex_list()
        .iter()
        .map(|&v| solidcore::topology::vertex::point(&b, v).unwrap().z)
        .fold(f64::NEG_INFINITY, f64::max);
    let planes = moved(&mut k, &mut b, &[(0, 1.308_567_886_431_627_2, [0.0; 3])]).unwrap();
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    let d = planes[0].0.z;
    assert!(d > 1.3 && d < 1.31, "{d}");
    let want = before * det::powi((h - d) / h, 3);
    let v = volume(&mut k, &mut b).unwrap();
    assert!((v - want).abs() <= AGREE * want, "{v} vs {want}");
}

/// The cases of `Solids/nurb_fillet.smb` that can leave a non-manifold body once the plane
/// beside its curved nets has a reach: built only as a manifold solid of positive volume,
/// or refused with the input as it came in (its volume, faces and edges).
fn sound_or_refused_unchanged(moves: &[(usize, f64, [f64; 3])]) {
    let mut k = Kernel::default();
    let Some(mut b) = solid(&mut k, "nurb_fillet.smb") else {
        return;
    };
    let before = (
        volume(&mut k, &mut b).unwrap(),
        bp1::faces(&b, None).unwrap().len(),
        b.edge_list().len(),
    );
    match moved(&mut k, &mut b, moves) {
        Ok(_) => {
            assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
            assert!(volume(&mut k, &mut b).unwrap() > 0.0);
        }
        Err(e) => {
            // a refusal of the local operation, not an internal failure rolled back
            assert_eq!(e.kind(), solidcore::error::ErrorKind::Unsupported, "{e}");
            assert!(
                matches!(e.failure().map(|f| &f.reason), Some(Reason::Offset(_))),
                "not an offset refusal: {e}"
            );
            let after = (
                volume(&mut k, &mut b).unwrap(),
                bp1::faces(&b, None).unwrap().len(),
                b.edge_list().len(),
            );
            assert_eq!(after, before, "{e}");
        }
    }
}

/// `nurb_fillet_face0_same` (and its `attributed_` twin): face 0 given its tangent plane.
#[test]
fn a_curved_net_given_its_tangent_plane_is_sound_or_refused_unchanged() {
    sound_or_refused_unchanged(&[(0, 0.0, [0.0; 3])]);
}

/// `nurb_fillet_face4_same` (and its `attributed_` twin): face 4 given its tangent plane.
#[test]
fn another_curved_net_given_its_tangent_plane_is_sound_or_refused_unchanged() {
    sound_or_refused_unchanged(&[(4, 0.0, [0.0; 3])]);
}

/// `fc0004`: faces 16 and 0 given tilted planes, 16's moved in 1.21.
#[test]
fn two_curved_nets_given_tilted_planes_are_sound_or_refused_unchanged() {
    sound_or_refused_unchanged(&[
        (
            16,
            -1.212_618_021_690_697_2,
            [
                -0.227_499_561_725_195_12,
                -0.119_235_175_885_283_43,
                0.212_040_256_859_765_76,
            ],
        ),
        (
            0,
            0.0,
            [
                0.195_822_407_983_586_08,
                -0.180_816_552_666_528_46,
                -0.250_316_266_099_896_8,
            ],
        ),
    ]);
}

/// `fc0006`: face 13 given its own tangent plane, which is the plane it lies on: the local
/// operation moves nothing and hands back the body it was given, a manifold solid of the
/// input's volume. WR-531's point caps (a sphere about a vertex with one edge) belong to
/// shells and offsets; built here they made the operation fail (`SM_ERR`, 1001, from
/// `CreateArcFromPoints`), whatever plane it was given (`fc0000`, `fc0008`, `fc0025`).
#[test]
fn a_flat_face_given_its_own_plane_leaves_the_body_unchanged() {
    let mut k = Kernel::default();
    let Some(mut b) = solid(&mut k, "nurb_fillet.smb") else {
        return;
    };
    let before = (
        volume(&mut k, &mut b).unwrap(),
        bp1::faces(&b, None).unwrap().len(),
        b.edge_list().len(),
        b.vertex_list().len(),
    );
    moved(&mut k, &mut b, &[(13, 0.0, [0.0; 3])]).unwrap();
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    let after = (
        volume(&mut k, &mut b).unwrap(),
        bp1::faces(&b, None).unwrap().len(),
        b.edge_list().len(),
        b.vertex_list().len(),
    );
    assert_eq!((after.1, after.2, after.3), (before.1, before.2, before.3));
    assert!(
        (after.0 - before.0).abs() <= AGREE * before.0,
        "{after:?} vs {before:?}"
    );
}

/// Sam-47515301's quarter revolution on #13722, as SolidCraft built it: the profile
/// `r = B(15, 21, 20, 15)`, `z = 90 t` (a cubic Bézier over `t` in [0, 1]) closed along the
/// axis and by the caps `z = 0` and `z = 90`, turned 90° about z. Its five faces: the
/// surface of revolution (no analytic label: a net), the two caps and the two half-planes
/// at either end of the turn.
const REVOLVED_QUARTER: &[u8] = include_bytes!("data/issue_13722_revolved_bezier_quarter.smb");

/// [`REVOLVED_QUARTER`], read as SolidCraft reads it.
fn revolved_quarter(k: &mut Kernel) -> Brep {
    let mut attributes = AttributeStore::default();
    let mut records = NotifyRecords::new();
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &solidcore::topology::loopuse::notify_ref,
        records: &mut records,
        next_key: 1 << 50,
    };
    let mut b = solidcore::topology::api_files::read_brep_from_file(
        k,
        Some(REVOLVED_QUARTER.to_vec()),
        false,
        false,
        &mut env,
    )
    .unwrap();
    b.refresh_cached_topology();
    b
}

/// The faces of `b` whose surface is a surface of revolution.
fn revolutions(b: &Brep) -> Vec<FaceId> {
    bp1::faces(b, None)
        .unwrap()
        .into_iter()
        .filter(|&f| {
            matches!(
                face_ops::surface(b, f).unwrap().unwrap().kind(),
                solidcore::surface::surface::SurfaceKind::SurfOfRevolution(_)
            )
        })
        .collect()
}

/// The quarter's volume by Pappus: `θ ∬ r dA` over the profile, by Green's theorem
/// `θ ∫ r²/2 dz` along its outer side (the axis `r = 0` and the caps `dz = 0` add nothing),
/// for the side moved `d` along its outward normal `(z', −r') / |c'|` and cut by the caps
/// (where it ends inside a cap, its tangent line on to the cap: the executive's ruled
/// extension of the moved surface past its profile's ends). Integrated in plain f64 by
/// 40-point Gauss–Legendre over 400 pieces, independently of the kernel; the cut parameters
/// by bisection. `d = 0` is the input's volume, `θ ∫ r² 45 dt` in closed form.
fn pappus(d: f64) -> f64 {
    const R: [f64; 4] = [15.0, 21.0, 20.0, 15.0];
    const Z: [f64; 4] = [0.0, 30.0, 60.0, 90.0];
    let theta = std::f64::consts::FRAC_PI_2;
    let bez = |c: [f64; 4], t: f64| {
        let s = 1.0 - t;
        c[0] * s * s * s + 3.0 * c[1] * t * s * s + 3.0 * c[2] * t * t * s + c[3] * t * t * t
    };
    let dbez = |c: [f64; 4], t: f64| {
        let s = 1.0 - t;
        3.0 * ((c[1] - c[0]) * s * s + 2.0 * (c[2] - c[1]) * t * s + (c[3] - c[2]) * t * t)
    };
    let ddr =
        |t: f64| 6.0 * ((R[2] - 2.0 * R[1] + R[0]) * (1.0 - t) + (R[3] - 2.0 * R[2] + R[1]) * t);
    // the moved side `(R, Z)(t)` and `Z'(t)` (z'' = 0: z is linear in t)
    let side = |t: f64| {
        let (rp, zp) = (dbez(R, t), dbez(Z, t));
        let l = det::hypot(rp, zp);
        (bez(R, t) + d * zp / l, bez(Z, t) - d * rp / l)
    };
    let side_dz = |t: f64| {
        let (rp, zp) = (dbez(R, t), dbez(Z, t));
        let l = det::hypot(rp, zp);
        let dl = rp * ddr(t) / l;
        zp - d * (ddr(t) * l - rp * dl) / (l * l)
    };
    let cut = |target: f64| {
        let (mut lo, mut hi) = (-0.2_f64, 1.2_f64);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if side(mid).1 < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    // Gauss–Legendre nodes and weights (Newton on P_40)
    let n = 40;
    let mut nodes = Vec::new();
    for i in 1..=n {
        let mut x = det::cos(std::f64::consts::PI * (f64::from(i) - 0.25) / (f64::from(n) + 0.5));
        let mut dp = 1.0;
        for _ in 0..100 {
            let (mut p0, mut p1) = (1.0, x);
            for k in 2..=n {
                let k = f64::from(k);
                (p0, p1) = (p1, ((2.0 * k - 1.0) * x * p1 - (k - 1.0) * p0) / k);
            }
            dp = f64::from(n) * (x * p1 - p0) / (x * x - 1.0);
            let dx = p1 / dp;
            x -= dx;
            if dx.abs() < 1e-17 {
                break;
            }
        }
        nodes.push((x, 2.0 / ((1.0 - x * x) * dp * dp)));
    }
    let quad = |f: &dyn Fn(f64) -> f64, a: f64, b: f64| {
        let m = 400;
        let h = (b - a) / f64::from(m);
        (0..m)
            .map(|j| {
                let c = a + (f64::from(j) + 0.5) * h;
                nodes
                    .iter()
                    .map(|&(x, w)| w * f(c + 0.5 * h * x))
                    .sum::<f64>()
                    * 0.5
                    * h
            })
            .sum::<f64>()
    };
    let (t0, t1) = (cut(0.0), cut(90.0));
    let (a, b) = (t0.max(0.0), t1.min(1.0));
    let mut v = theta * quad(&|t| det::powi(side(t).0, 2) / 2.0 * side_dz(t), a, b);
    // a tangent line on from an end of the side to the cap it ends inside: R linear in Z
    for (end, cap, inside) in [(0.0, 0.0, t0 < 0.0), (1.0, 90.0, t1 > 1.0)] {
        if inside {
            let (r0, z0) = side(end);
            let slope = dbez(R, end) / dbez(Z, end);
            let f = |z: f64| det::powi(r0 + (z - z0) * slope, 3) / (6.0 * slope);
            v += theta
                * if end == 0.0 {
                    f(z0) - f(cap)
                } else {
                    f(cap) - f(z0)
                };
        }
    }
    v
}

/// The revolution of [`REVOLVED_QUARTER`] moved out 1.5 (Sam's Offset Face): beside the caps
/// and the half-planes, which keep their surfaces, the moved surface of revolution is a net
/// with a certified reach (its sides round the axis taken on as the turn continued, only as
/// far as the executive's surfaces hold within the tolerance), not refused as
/// `ReachUncertified` as on main. The body is a sound manifold solid of the profile moved
/// out turned 90°: its volume is [`pappus`]'s within the moved surface's own construction
/// bound (its generator's offset is made within the B-rep's tolerance: the volume moves by
/// at most that times the moved face's area) and the integrator's accuracy.
fn revolution_moved_builds_its_pappus_volume(d: f64) {
    let mut k = Kernel::default();
    let mut b = revolved_quarter(&mut k);
    let before = brep_volume_default(&k, &mut b, TIGHT).unwrap();
    assert!(
        (before - pappus(0.0)).abs() <= 10.0 * TIGHT * before,
        "{before} vs {}",
        pappus(0.0)
    );
    let faces = revolutions(&b);
    assert_eq!(faces.len(), 1);
    let tolerance = b.tolerance();
    let mut exec = solidcore::offset::offset_faces::OffsetFacesExecutive::new();
    exec.offset_faces(&mut k, &mut b, &faces, d).unwrap();
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    let check = solidcore::topology::brep::validation::check_brep(
        &mut k,
        &mut b,
        solidcore::topology::brep::validation::CheckLevel::Level2,
    )
    .unwrap();
    assert!(check.is_valid(), "{check:?}");
    assert_eq!(bp1::faces(&b, None).unwrap().len(), 5);
    let moved = revolutions(&b);
    assert_eq!(moved.len(), 1);
    let area = face_area(&k, &mut b, moved[0], ACCURACY).unwrap();
    let v = brep_volume_default(&k, &mut b, TIGHT).unwrap();
    let want = pappus(d);
    // the generator's offset is made within the tolerance, so the moved face is within it of
    // the exact offset and the volume within its area times it; and the integrator's
    // accuracy. An offset `δ` past the tolerance moves the volume by about `area δ`, over it.
    let bound = area * tolerance + 10.0 * TIGHT * want;
    assert!((v - want).abs() <= bound, "{v} vs {want} (bound {bound})");
}

/// Out 1.5, as on #13722: the moved side meets both caps on its own face.
#[test]
fn a_revolved_spline_moved_out_builds_its_pappus_volume() {
    revolution_moved_builds_its_pappus_volume(1.5);
}

/// A half-plane at an end of the turn moved out: the kept surface of revolution would have
/// to be turned on 1.5 past its side round the axis to meet it, which the executive does
/// not build. The meeting is proved on the turn continued but not within the tolerance of
/// the side, so the reach is refused (`ReachUncertified`), never a body short of the meeting.
#[test]
fn a_half_plane_moved_past_a_revolutions_turn_is_refused() {
    let mut k = Kernel::default();
    let mut b = revolved_quarter(&mut k);
    // the half-plane x = 0 (the turn's end at 90°)
    let end = bp1::faces(&b, None)
        .unwrap()
        .into_iter()
        .find(|&f| {
            let s = face_ops::surface(&b, f).unwrap().unwrap();
            let uv = b.face(f).unwrap().uv_domain.evaluate(0.5, 0.5);
            let p = s.evaluate_point(&k, uv).unwrap();
            let n = s.evaluate_normal(&k, uv, Side::Left, Side::Left).unwrap();
            p.x.abs() < 1e-9 && n.y.abs() < 1e-9 && n.z.abs() < 1e-9
        })
        .unwrap();
    let mut exec = solidcore::offset::offset_faces::OffsetFacesExecutive::new();
    let e = exec.offset_faces(&mut k, &mut b, &[end], 1.5).unwrap_err();
    assert!(
        matches!(
            e.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::ReachUncertified { .. }))
        ),
        "{e:?}"
    );
}

/// A certified upper bound on the distance of `p` from the plane through `o` with unit
/// normal `n`: the f64 value plus the rounding of its dot product (`γ_3` of the terms' sizes,
/// and the subtraction's).
fn plane_gap(p: Point3, o: Point3, n: Vec3) -> f64 {
    let d = p - o;
    let size = (d.x * n.x).abs() + (d.y * n.y).abs() + (d.z * n.z).abs();
    let terms = (p.x.abs() + o.x.abs()) * n.x.abs()
        + (p.y.abs() + o.y.abs()) * n.y.abs()
        + (p.z.abs() + o.z.abs()) * n.z.abs();
    d.dot(n).abs() + 8.0 * f64::EPSILON * (size + terms)
}

/// The one face of `b` on the plane through `o` with normal `n` (its surface's point and
/// normal at the middle of its domain on that plane), and that every vertex of it and every
/// edge of it lie on the plane within the B-rep's tolerance: a vertex by [`plane_gap`], an
/// edge by every control point of its curve's NURBS form (its weights positive, so the
/// curve lies in their convex hull, as near the plane as the farthest of them).
fn plane_face_lies_on_its_plane(k: &Kernel, b: &Brep, o: Point3, n: Vec3) {
    use solidcore::curve::curve::CurveKind;
    let n = n * (1.0 / n.length());
    let tol = b.tolerance();
    let on: Vec<FaceId> = bp1::faces(b, None)
        .unwrap()
        .into_iter()
        .filter(|&f| {
            let s = face_ops::surface(b, f).unwrap().unwrap();
            let uv = b.face(f).unwrap().uv_domain.evaluate(0.5, 0.5);
            let p = s.evaluate_point(k, uv).unwrap();
            let m = s.evaluate_normal(k, uv, Side::Left, Side::Left).unwrap();
            plane_gap(p, o, n) <= tol && m.dot(n).abs() >= 1.0 - 1e-12
        })
        .collect();
    assert_eq!(on.len(), 1, "faces on the plane through {o:?}: {on:?}");
    let face = on[0];
    for v in solidcore::topology::face::p4::vertices(b, face, None, false, None).unwrap() {
        let p = solidcore::topology::vertex::point(b, v).unwrap();
        assert!(plane_gap(p, o, n) <= tol, "vertex {v:?} at {p:?}");
    }
    for e in solidcore::topology::face::p4::edges(b, face, None, false, None).unwrap() {
        let curve = solidcore::topology::edge::curve(b, e).unwrap().unwrap();
        let form = match curve.kind() {
            CurveKind::BSpline(c) => c.canonical(),
            CurveKind::Ellipse(c) => c.base().canonical(),
            CurveKind::Line(c) => c.base_with_nurb().unwrap().canonical(),
            other => panic!("edge {e:?}: a curve with no NURBS form: {other:?}"),
        }
        .unwrap();
        assert!(form.weights.iter().all(|&w| w > 0.0), "edge {e:?}");
        for &p in &form.control_points {
            assert!(plane_gap(p, o, n) <= tol, "edge {e:?}: control point {p:?}");
        }
    }
}

/// The cases of `Solids/revolution.smb` (four surfaces of revolution with no analytic label,
/// their profile pieces, between two caps) whose planes main refused as `ReachUncertified`
/// and that now have a certified reach beside the revolutions: `built`, a sound manifold
/// solid (`check_brep` level 2) with one face on each new plane, every vertex and every
/// edge of it certified on that plane ([`plane_face_lies_on_its_plane`]); otherwise refused
/// for an edge whose new faces meet only the other way (solidcraft#39008), with the input left as
/// it came in (its volume, faces and edges).
fn revolution_built_sound_or_refused_unchanged(moves: &[(usize, f64, [f64; 3])], built: bool) {
    let mut k = Kernel::default();
    let Some(mut b) = solid(&mut k, "revolution.smb") else {
        return;
    };
    let before = (
        volume(&mut k, &mut b).unwrap(),
        bp1::faces(&b, None).unwrap().len(),
        b.edge_list().len(),
    );
    match moved(&mut k, &mut b, moves) {
        Ok(planes) => {
            assert!(built, "built where a refusal was expected");
            assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
            let check = solidcore::topology::brep::validation::check_brep(
                &mut k,
                &mut b,
                solidcore::topology::brep::validation::CheckLevel::Level2,
            )
            .unwrap();
            assert!(check.is_valid(), "{check:?}");
            assert!(volume(&mut k, &mut b).unwrap() > 0.0);
            for (o, n) in planes {
                plane_face_lies_on_its_plane(&k, &b, o, n);
            }
        }
        Err(e) => {
            assert!(!built, "refused: {e}");
            // (the one case refused: an offset edge ends, not an uncertified reach)
            assert!(
                matches!(
                    e.failure().map(|f| &f.reason),
                    Some(Reason::Offset(OffsetFailure::FacesApart { .. }))
                ),
                "{e:?}"
            );
            let after = (
                volume(&mut k, &mut b).unwrap(),
                bp1::faces(&b, None).unwrap().len(),
                b.edge_list().len(),
            );
            assert_eq!(after, before, "{e}");
        }
    }
}

/// `gen0009` of `topology.brep_local_operation`: three revolution faces given planes, one
/// tilted, built.
#[test]
fn three_revolution_faces_given_planes_build_a_sound_solid() {
    revolution_built_sound_or_refused_unchanged(
        &[
            (2, -0.448_550_426_245_376_55, [0.0; 3]),
            (0, 0.923_223_920_212_509_9, [0.0; 3]),
            (
                3,
                -0.796_674_521_950_179,
                [
                    -0.222_731_639_538_988_28,
                    -0.077_993_583_261_715_68,
                    -0.016_536_445_744_678_385,
                ],
            ),
        ],
        true,
    );
}

/// `gen0012`'s moves: one revolution face given two planes and another a tilted one.
const GEN0012: [(usize, f64, [f64; 3]); 3] = [
    (2, -0.536_542_413_140_470_6, [0.0; 3]),
    (2, -1.250_163_666_404_037_9, [0.0; 3]),
    (
        1,
        0.0,
        [
            0.019_211_488_598_403_77,
            0.247_784_794_496_732_8,
            0.166_922_271_536_784_85,
        ],
    ),
];

/// `gen0012`: refused with the input unchanged. Its moves are refused at every share of them that was
/// tried, from a fiftieth on, mostly as an edge that vanishes (`SM_ERR_OFFSET_EDGE_VANISHES`); with
/// the whole of the tilt an edge is refused before that: its new faces cross the other way only.
#[test]
fn a_revolution_face_given_two_planes_is_refused_unchanged() {
    revolution_built_sound_or_refused_unchanged(&GEN0012, false);
}

/// The polls at the end of `gen0012`'s local operation that
/// [`a_revolution_refusal_cancelled_late_comes_back_cancelled`] cancels at.
const LAST_POLLS: u64 = 64;

/// Four fifths of `gen0012`'s moves, whose local operation is refused by its gap pass (the whole of
/// them is refused before it), cancelled at each of its last [`LAST_POLLS`] polls
/// (`CancelToken::after_polls`), comes back cancelled every time: a gap pass cancelled after
/// an edge closed to a point is never turned into the refusal of that edge
/// (`SM_ERR_OFFSET_EDGE_VANISHES`). The loop gaps are closed at the end of the operation,
/// just before its refusal: of the 5914 polls the whole moves took when they came to it, the one
/// at 5912 was inside a gap pass after a squeeze.
#[test]
fn a_revolution_refusal_cancelled_late_comes_back_cancelled() {
    let run = |token: CancelToken| -> Option<solidcore::Result<()>> {
        let mut k = Kernel::default();
        let mut b = solid(&mut k, "revolution.smb")?;
        let (faces, planes): (Vec<FaceId>, Vec<(Point3, Vec3)>) = GEN0012
            .iter()
            .map(|&(i, offset, tilt)| plane_for(&k, &b, i, 0.8 * offset, tilt.map(|t| 0.8 * t)))
            .unzip();
        let surfaces = planes
            .iter()
            .map(|&(o, n)| Surface::from(Plane::from_normal(o, n)))
            .collect();
        k.set_cancel_token(token);
        let mut notifications = Notifications::new(&mut b);
        Some(local_operation(
            &mut k,
            &mut b,
            &faces,
            surfaces,
            &mut notifications.context(),
        ))
    };
    let counter = CancelToken::after_polls(u64::MAX);
    let Some(uncancelled) = run(counter.clone()) else {
        return;
    };
    let e = uncancelled.unwrap_err();
    assert!(e.is_offset_edge_vanishes(), "{e:?}");
    let polls = counter.polls().unwrap();
    assert!(polls > 0, "the operation polls for cancellation");
    for n in polls.saturating_sub(LAST_POLLS - 1).max(1)..=polls {
        let e = run(CancelToken::after_polls(n)).unwrap().unwrap_err();
        assert!(e.is_cancelled(), "cancelled at poll {n} of {polls}: {e:?}");
    }
}

/// `gen0050`: two neighbouring revolution faces given planes, moved out, built.
#[test]
fn two_revolution_faces_given_planes_build_a_sound_solid() {
    revolution_built_sound_or_refused_unchanged(
        &[
            (0, 0.701_236_569_338_806_1, [0.0; 3]),
            (1, 1.302_451_597_675_177_4, [0.0; 3]),
        ],
        true,
    );
}

/// The closed C2 cubic through `points` (taken round, each chord's parameter length its
/// length over the first's), as Bézier spans joined at knots of multiplicity 3, in z = 0:
/// the periodic fit spline a sketch makes. Each span is the Hermite cubic of its chord and
/// the second derivatives `m` solving the cyclic system
/// `h_(i−1) m_(i−1) + 2 (h_(i−1) + h_i) m_i + h_i m_(i+1) = 6 (Δ_i / h_i − Δ_(i−1) / h_(i−1))`.
fn closed_fit_spline(points: &[(f64, f64)]) -> solidcore::curve::curve::Curve {
    use solidcore::nurbs::b_spline_curve::BSplineCurve;
    use solidcore::nurbs::crv_basic::Curve as NurbCurve;
    use solidcore::nurbs::math::CPoint;
    let n = points.len();
    let at = |i: usize| points[i % n];
    let h: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b) = (at(i), at(i + 1));
            det::hypot(b.0 - a.0, b.1 - a.1)
        })
        .collect();
    // the cyclic system, x and y as two right-hand sides, by Gaussian elimination
    let mut rows: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            let p = (i + n - 1) % n;
            let mut row = vec![0.0; n + 2];
            row[p] += h[p];
            row[i] += 2.0 * (h[p] + h[i]);
            row[(i + 1) % n] += h[i];
            let (a, b, c) = (at(p), at(i), at(i + 1));
            row[n] = 6.0 * ((c.0 - b.0) / h[i] - (b.0 - a.0) / h[p]);
            row[n + 1] = 6.0 * ((c.1 - b.1) / h[i] - (b.1 - a.1) / h[p]);
            row
        })
        .collect();
    for c in 0..n {
        let pivot = rows[c].clone();
        for row in rows.iter_mut().skip(c + 1) {
            let f = row[c] / pivot[c];
            for (x, p) in row.iter_mut().zip(&pivot) {
                *x -= f * p;
            }
        }
    }
    let mut m = vec![(0.0, 0.0); n];
    for r in (0..n).rev() {
        let row = &rows[r];
        let (mut x, mut y) = (row[n], row[n + 1]);
        for (a, mj) in row.iter().zip(&m).skip(r + 1).take(n - r - 1) {
            x -= a * mj.0;
            y -= a * mj.1;
        }
        m[r] = (x / row[r], y / row[r]);
    }
    let mut pw = Vec::new();
    let mut knots = vec![0.0; 4];
    let mut t = 0.0;
    for i in 0..n {
        let (a, b, (ma, mb)) = (at(i), at(i + 1), (m[i], m[(i + 1) % n]));
        let s = h[i] * h[i] / 6.0;
        let chord = (b.0 - a.0, b.1 - a.1);
        let t0 = (
            chord.0 - (2.0 * ma.0 + mb.0) * s,
            chord.1 - (2.0 * ma.1 + mb.1) * s,
        );
        let t1 = (
            chord.0 + (ma.0 + 2.0 * mb.0) * s,
            chord.1 + (ma.1 + 2.0 * mb.1) * s,
        );
        if i == 0 {
            pw.push(CPoint::new(a.0, a.1, 0.0, 1.0));
        }
        pw.push(CPoint::new(a.0 + t0.0 / 3.0, a.1 + t0.1 / 3.0, 0.0, 1.0));
        pw.push(CPoint::new(b.0 - t1.0 / 3.0, b.1 - t1.1 / 3.0, 0.0, 1.0));
        pw.push(CPoint::new(b.0, b.1, 0.0, 1.0));
        t += h[i] / h[0];
        knots.extend(std::iter::repeat_n(t, if i + 1 == n { 4 } else { 3 }));
    }
    solidcore::curve::curve::Curve::from(BSplineCurve::from_nurb(
        NurbCurve::new(pw, 3, knots).unwrap(),
        3,
        false,
    ))
}

/// tangency-labs/solidcraft#18510: the top of a 1 mm extrusion of a closed fit spline
/// through eight points, 1000 wide, offset up 0.4. The wall is the spline's extrusion, a
/// net closed round its seam; the top's reach beside it is the plane's trace meeting it,
/// proved by Krawczyk's boxes. Near the seam Newton's root, carried from piece to piece,
/// lands on the net's parameters a period or more off the knots: a box there was not
/// enclosed at all (or, wholly past an end, from the seam all the way to it), and the top
/// was refused for want of a certified bound. It builds the prism 1.4 tall: 1.4 times the
/// volume, sound.
#[test]
fn a_closed_spline_extrusions_top_offsets_beside_its_seam() {
    use solidcore::offset::offset_faces::OffsetFacesExecutive;
    let points = [
        (500.0, 0.0),
        (379.0, 75.7),
        (0.0, 90.0),
        (-379.0, 75.7),
        (-500.0, 0.0),
        (-329.0, -65.7),
        (0.0, -110.0),
        (329.0, -65.7),
    ];
    let mut k = Kernel::default();
    let outline = closed_fit_spline(&points);
    let mut b = solidcore::sweep::api_brep::create_linear_sweep(
        &mut k,
        &[Some(&outline)],
        Vec3::Z,
        1.0,
        true,
    )
    .unwrap();
    let before = volume(&mut k, &mut b).unwrap();
    let top = cap_at(&k, &b, 1.0);
    let mut ex = OffsetFacesExecutive::new();
    let r = ex.offset_faces(&mut k, &mut b, &[top], 0.4);
    assert!(r.is_ok(), "{r:?}: {:?} {}", ex.refusal(), ex.reason());
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    let after = volume(&mut k, &mut b).unwrap();
    let want = 1.4 * before;
    assert!((after - want).abs() <= AGREE * want, "{after} vs {want}");
}

/// #29696: a boss on a spline extrusion makes two four-face vertices when its foot
/// crosses the rim. Only the exposed top rises; the boss top and the underside of
/// the overhang stay at their old heights.
#[test]
fn raising_a_spline_extrusions_top_keeps_its_boss_and_overhang() {
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::offset::offset_faces::OffsetFacesExecutive;
    use solidcore::primitive::api_primitives::create_cylinder;
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};

    let outline = closed_fit_spline(&[
        (30.0, 0.0),
        (22.7, 15.1),
        (0.0, 18.0),
        (-22.7, 15.1),
        (-30.0, 0.0),
        (-19.7, -13.1),
        (0.0, -22.0),
        (19.7, -13.1),
    ]);
    let radius = 1.9;
    let disk = std::f64::consts::PI * (radius * radius);
    // Green's integral (x dy - y dx)/2 along the eight Hermite cubics.
    let base_area = 1_874.442_151_437_679;
    // The part of the disk outside the profile: the circle arc and the cubic pieces
    // between their two crossings (x = ±0.644522417, y = -21.987341840 for y = -20.2).
    for (y, overhang) in [(-20.0, 0.0), (-20.2, 0.086_537_511_98)] {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let base = solidcore::sweep::api_brep::create_linear_sweep(
            &mut k,
            &[Some(&outline)],
            Vec3::Z,
            25.0,
            true,
        )
        .unwrap();
        let boss = create_cylinder(&mut k, Point3::new(0.0, y, 25.0), radius, 3.8).unwrap();
        let mut b = boolean_union(&mut k, base, boss).unwrap();
        b.refresh_cached_topology();
        let tops: Vec<_> = offset_fixture::planar_faces_at(&k, &b, 2, 25.0)
            .into_iter()
            .filter(|&f| face_area(&k, &mut b, f, TIGHT).unwrap() > disk)
            .collect();
        assert_eq!(tops.len(), 1, "the exposed top");
        let tolerance = b.tolerance();
        let mut ex = OffsetFacesExecutive::new();
        let moved = ex.offset_faces(&mut k, &mut b, &tops, 1.8);
        assert!(moved.is_ok(), "y={y}: {moved:?}, {}", ex.reason());
        assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
        assert_eq!(b.face_list().len(), if overhang > 0.0 { 6 } else { 5 });
        assert_eq!(
            solidcore::query::api_queries::brep_material_census(&b).unwrap(),
            (1, 0)
        );
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "{check:?}");

        // The contour of a horizontal face is unchanged by the vertical move.
        let cap_area = |b: &mut Brep, z| {
            let f = cap_at(&k, b, z);
            face_area(&k, b, f, TIGHT).unwrap()
        };
        let area_tol = 2.0 * std::f64::consts::PI * radius * tolerance;
        for (z, want) in [(0.0, base_area), (26.8, base_area - disk + overhang)] {
            let got = cap_area(&mut b, z);
            assert!(
                (got - want).abs() <= area_tol,
                "y={y}, z={z}: {got} vs {want}"
            );
        }
        let boss_top = cap_at(&k, &b, 28.8);
        let (area, centre) = face_centroid(&k, &mut b, boss_top, TIGHT).unwrap();
        assert!(
            (area - disk).abs() <= area_tol,
            "boss top: {area} vs {disk}"
        );
        assert!(
            (centre - Point3::new(0.0, y, 28.8)).length() <= tolerance,
            "{centre:?}"
        );
        if overhang > 0.0 {
            let got = cap_area(&mut b, 25.0);
            assert!(
                (got - overhang).abs() <= area_tol,
                "underside {got} vs {overhang}"
            );
        }
        let want = 26.8 * base_area + (3.8 - 1.8) * disk + 1.8 * overhang;
        let got = brep_volume_default(&k, &mut b, TIGHT).unwrap();
        assert!(
            (got - want).abs() <= 1.8 * area_tol + TIGHT * want,
            "y={y}: {got} vs {want}"
        );
    }
}

/// A profile of the kind of `Solids/extrusion.smb`'s, built here, in z = 0: from (0, 0) the
/// cubic B-spline to (10, 4) (the file's own, polynomial), the lines to (10, 8) and (8, 10),
/// and back the file's rational curve of a line to (2, 10), a quarter circle of radius 2 about
/// (2, 8) and a line down to (0, 0) (quadratic, its arc's middle weight √2/2).
fn extrusion_profile() -> Vec<solidcore::curve::curve::Curve> {
    use solidcore::nurbs::b_spline_curve::BSplineCurve;
    use solidcore::nurbs::crv_basic::Curve as NurbCurve;
    use solidcore::nurbs::math::CPoint;
    let curve = |pw: Vec<CPoint>, p: usize, knots: Vec<f64>| {
        solidcore::curve::curve::Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(pw, p, knots).unwrap(),
            3,
            false,
        ))
    };
    let point = |x: f64, y: f64| CPoint::new(x, y, 0.0, 1.0);
    let line = |a: (f64, f64), b: (f64, f64)| {
        curve(
            vec![point(a.0, a.1), point(b.0, b.1)],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
    };
    let end = 4.366_348_726_731_37;
    let cubic = curve(
        vec![
            point(0.0, 0.0),
            point(0.656_147_615_478_865_8, 0.750_518_685_111_373_4),
            point(3.0, 4.0),
            point(6.0, 0.0),
            point(9.0, 3.0),
            point(10.0, 4.0),
        ],
        3,
        vec![
            0.0,
            0.0,
            0.0,
            0.0,
            1.495_348_781_221_22,
            2.684_555_896_223_941,
            end,
            end,
            end,
            end,
        ],
    );
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let (a, b, c, d) = (
        7.897_082_456_191_729,
        10.897_082_456_191_73,
        12.427_816_185_652_09,
        16.427_816_185_652_09,
    );
    let back = curve(
        vec![
            point(8.0, 10.0),
            point(5.0, 10.0),
            point(2.0, 10.0),
            CPoint::new(0.0, 10.0 * w, 0.0, w),
            point(0.0, 8.0),
            point(0.0, 4.0),
            point(0.0, 0.0),
        ],
        2,
        vec![a, a, a, b, b, c, c, d, d, d],
    );
    vec![
        cubic,
        line((10.0, 4.0), (10.0, 8.0)),
        line((10.0, 8.0), (8.0, 10.0)),
        back,
    ]
}

/// gen0032 of `topology.brep_local_operation`, on a profile of its kind built here
/// ([`extrusion_profile`], extruded 10): the cubic wall given its tangent plane at its middle
/// and the top raised 0.93. The rational wall and the line x = 10 run on to the new plane and
/// the top, so the body is the prism of the profile cut by the tangent line, as high as the new
/// top: the polygon of the tangent line's points on x = 0 and x = 10, (10, 8), (8, 10) and
/// (0, 10), less the corner the arc rounds off, `4 − π`. Taken about the origin, the rational
/// wall's partials were enclosed too wide to decide where the top meets it by the arc's end, and
/// the top was refused as `ReachUncertified`; enclosed about a point by the box, it is decided.
#[test]
fn a_cubic_wall_given_its_tangent_plane_under_a_raised_top_builds_the_prism_of_its_profile() {
    let mut k = Kernel::default();
    let profile = extrusion_profile();
    let curves: Vec<Option<&solidcore::curve::curve::Curve>> = profile.iter().map(Some).collect();
    let mut b =
        solidcore::sweep::api_brep::create_linear_sweep(&mut k, &curves, Vec3::Z, 10.0, true)
            .unwrap();
    // the cubic's wall: the one face whose middle is below y = 4, inside 0 < x < 10
    let walls: Vec<(FaceId, (Point3, Vec3))> = (0..bp1::faces(&b, None).unwrap().len())
        .map(|i| plane_for(&k, &b, i, 0.0, [0.0; 3]))
        .filter(|(_, (o, _))| o.y < 3.9 && o.x > 0.1 && o.x < 9.9)
        .collect();
    assert_eq!(walls.len(), 1, "{walls:?}");
    let (wall, (o, n)) = walls[0];
    let top = cap_at(&k, &b, 10.0);
    let height = 10.0 + 0.932_839_061_484_709_3;
    let surfaces = vec![
        Surface::from(Plane::from_normal(o, n)),
        Surface::from(Plane::from_normal(Point3::new(5.0, 5.0, height), Vec3::Z)),
    ];
    let mut notifications = Notifications::new(&mut b);
    let r = local_operation(
        &mut k,
        &mut b,
        &[wall, top],
        surfaces,
        &mut notifications.context(),
    );
    drop(notifications);
    assert!(r.is_ok(), "{r:?}");
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    // the tangent line in z = 0: (p − o)·n = 0 at x = 0 and x = 10
    let on_line = |x: f64| Point3::new(x, o.y - (x - o.x) * n.x / n.y, 0.0);
    let polygon = [
        on_line(0.0),
        on_line(10.0),
        Point3::new(10.0, 8.0, 0.0),
        Point3::new(8.0, 10.0, 0.0),
        Point3::new(0.0, 10.0, 0.0),
    ];
    let twice: f64 = (0..polygon.len())
        .map(|i| {
            let (p, q) = (polygon[i], polygon[(i + 1) % polygon.len()]);
            p.x * q.y - q.x * p.y
        })
        .sum();
    let want = height * (0.5 * twice - (4.0 - std::f64::consts::PI));
    let v = volume(&mut k, &mut b).unwrap();
    assert!((v - want).abs() <= AGREE * want, "{v} vs {want}");
}
