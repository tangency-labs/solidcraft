//! tangency-labs/solidcore#1818 under WR-344's mated extended edges (always on):
//! a ruled loft from a 40 x 40 square at z = 0 to a circle r 15 at z = 60 (four curves a
//! section, `create_skin_primitive`), shelled 1 inward open at its top with extended convex
//! edges, merged results and the offset solid made (as SolidCraft's `smlib_shell` calls
//! `SmApiShellBrepFull`).
//!
//! Pinned upstream refuses the shell: the merge fails with `SM_ERR` (1001) in
//! `make_faceuse` (pinned C++ agrees, `offset.offset_executive_p2` case
//! `issue1818_square_to_circle_loft_api_shell_1_top`). With the flag alone, on the fitted
//! side extensions, the difference returned ten faces, no manifold solid, volume 0 (the
//! fork's C API refuses it, `SMLIB_ERR_NOT_SOLID`), and the flag refused it. On the exact
//! side extensions (#2769) the offset of the loft is a closed solid and the flag's shell is
//! a sound body: eleven faces, valid at every check level, a manifold solid facing out,
//! its volume the loft's less the cavity's, measured independently ([`assert_sound`]).
//! solidcore is the reference here, not the fork's refusal. The circle-to-circle loft
//! (a cone frustum r 15) is the control: it shells to the closed form. With loop-gap
//! closure, the vertex splits and the mated edges always enabled, the default fixes build
//! the sound eleven-face shell.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::math::det;

#[path = "support/offset_fixture.rs"]
mod offset_fixture;
#[path = "support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

use offset_fixture::{offset_full, planar_faces_at, volume, Notifications};
use solidcore::curve::curve::Curve;
use solidcore::curve::ellipse::Ellipse;
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::extent1d::Extent1d;
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::face_area;
use solidcore::math::Vec3;
use solidcore::offset::offset_executive::p1::OffsetExecutive;
use solidcore::offset::offset_executive::p2::{OffsetOptions, ShellOptions, ShellOutcome};
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::query::api_queries::brep_is_manifold_solid;
use solidcore::sweep::api_surfaces::create_skin_primitive;
use solidcore::topology::brep::is_outward_solid;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::{Brep, Kernel};
use solidcraft_fixes::solidcraft_fixes;

/// The issue's loft: a 40 x 40 square (or, for the control, a circle r 15) at z = 0 to a
/// circle r 15 at z = 60, each section four curves, the circle's quarter arcs starting at
/// -135 degrees (so the side faces' edges run from the square's corners).
fn loft(k: &mut Kernel, square: bool) -> Brep {
    let mut curves = Vec::new();
    let xy = [[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]];
    for section in 0..2 {
        for (i, point) in xy.iter().enumerate() {
            let c = if square && section == 0 {
                Curve::from(
                    create_line_segment(
                        Vec3::new(point[0], point[1], 0.0),
                        Vec3::new(xy[(i + 1) % 4][0], xy[(i + 1) % 4][1], 0.0),
                    )
                    .unwrap(),
                )
            } else {
                let start = (-135.0 + f64::from(u32::try_from(i).unwrap()) * 90.0)
                    * std::f64::consts::PI
                    / 180.0;
                let frame = Axis2Placement::new(
                    Vec3::new(0.0, 0.0, f64::from(section) * 60.0),
                    Vec3::new(det::cos(start), det::sin(start), 0.0),
                    Vec3::new(-det::sin(start), det::cos(start), 0.0),
                );
                Curve::from(
                    Ellipse::create_canonical_circle(
                        k,
                        &frame,
                        15.0,
                        Some(&Extent1d::from_min_max(0.0, 90.0)),
                        None,
                    )
                    .unwrap(),
                )
            };
            curves.push(c);
        }
    }
    let refs: Vec<_> = curves.iter().map(Some).collect();
    let mut part = create_skin_primitive(k, &[4, 4], &refs, 1, true)
        .unwrap()
        .brep;
    part.refresh_cached_topology();
    part
}

/// The loft shelled 1 inward open at its top (`SmApiShellBrepFull(b, -1, TRUE, TRUE,
/// TRUE, [top])`), under `fixes`.
fn shell(fixes: UpstreamFixes, square: bool) -> (Kernel, ShellOutcome) {
    let mut k = Kernel::default();
    k.fixes.clone_from(&fixes);
    let mut part = loft(&mut k, square);
    assert!(solidcore::topology::integrity::check(&part).is_ok());
    assert!(brep_is_manifold_solid(&part).unwrap());
    let top = planar_faces_at(&k, &part, 2, 60.0);
    assert_eq!(top.len(), 1);
    let mut notes = Notifications::new(&mut part);
    let result = OffsetExecutive::shell_brep(
        &mut k,
        part,
        ShellOptions {
            offset: OffsetOptions {
                distance: -1.0,
                extend_convex_edges: true,
                merge_results: true,
            },
            create_offset_solid: true,
            merge_sheet_side_walls: false,
        },
        &top,
        &mut notes.context(),
    );
    (k, result)
}

/// Default loop-gap closure now reaches the shell difference rather than the old early refusal.
#[test]
fn default_fixes_shell_the_square_to_circle_loft() {
    let (mut k, result) = shell(UpstreamFixes::default(), true);
    assert!(result.input_ownership_transferred());
    assert_sound(&mut k, result.result.unwrap(), "default fixes");
}

/// The shell of the square-to-circle loft is sound: eleven faces, no failure at any check
/// level, a manifold solid facing out, and its volume consistent with the loft's and the
/// cavity's, each measured on its own body.
///
/// **The volume.** The cavity is the loft offset 1 inward at its sides and bottom, open at
/// z = 60. The loft's closed inward offset ([`offset_full`], its top at z = 59) is the
/// cavity less the slab `59 <= z <= 60`, whose volume is the integral of the cavity's
/// section area `A(z)` there. The sections narrow upward (the loft runs from a 40 x 40
/// square to a circle r 15), so the slab lies between `A(60)` (the loft's top disk less the
/// shell's top ring) and `A(59)` (the closed offset's top face): `V(loft) - V(shell) -
/// V(offset)` must lie in `[A(60), A(59)]`, to the integrator's accuracy.
fn assert_sound(k: &mut Kernel, mut wall: Brep, label: &str) {
    wall.refresh_cached_topology();
    for level in [CheckLevel::Level0, CheckLevel::Level1, CheckLevel::Level2] {
        let c = check_brep(k, &mut wall, level).unwrap();
        if std::env::var_os("DIAG_1818").is_some()
            && level == CheckLevel::Level0
            && c.failure_count() > 0
        {
            for f in c.failures() {
                eprintln!(
                    "DIAG_1818 failure: owner={:?} param={:?} val={} tol3d={} name={}",
                    f.owner, f.owner_param, f.value, f.tol3d, f.name
                );
                if let Some(key) = f.owner {
                    let eu_idx = (key.0 & 0xFFFF_FFFF) as u32;
                    for eu_id in solidcore::topology::brep::p2::edgeuses(&wall, None).unwrap() {
                        if eu_id.index() == eu_idx {
                            let eu_rec = wall.edgeuse(eu_id).unwrap();
                            let e_id = eu_rec.edge.unwrap();
                            let e_rec = wall.edge(e_id).unwrap();
                            let f_id = solidcore::topology::edgeuse::p1::face(&wall, eu_id)
                                .unwrap()
                                .unwrap();
                            let face_rec = wall.face(f_id).unwrap();
                            let surf = face_rec.surface.as_ref().unwrap();
                            let s_kind = match surf.kind() {
                                solidcore::surface::surface::p2::SurfaceKind::Plane(_) => "Plane",
                                solidcore::surface::surface::p2::SurfaceKind::Cone(_) => "Cone",
                                solidcore::surface::surface::p2::SurfaceKind::Sphere(_) => "Sphere",
                                solidcore::surface::surface::p2::SurfaceKind::Torus(_) => "Torus",
                                solidcore::surface::surface::p2::SurfaceKind::BSpline(_) => {
                                    "BSpline"
                                }
                                solidcore::surface::surface::p2::SurfaceKind::OffsetSurface(_) => {
                                    "OffsetSurface"
                                }
                                _ => "Other",
                            };
                            let c3_kind = e_rec.curve.as_ref().map(|c| match c.kind() {
                                solidcore::curve::curve::CurveKind::Line(_) => "Line",
                                solidcore::curve::curve::CurveKind::Ellipse(_) => "Ellipse",
                                solidcore::curve::curve::CurveKind::BSpline(_) => "BSpline",
                                _ => "Other",
                            });
                            let vp0 = wall.vertex(e_rec.vertices[0]).unwrap().point;
                            let vp1 = wall.vertex(e_rec.vertices[1]).unwrap().point;
                            let uv_info = eu_rec.uv_trim_curve.as_ref().map(|uv_trim| {
                                let uv_ivl = uv_trim.natural_interval();
                                let uv_start = uv_trim.evaluate_point(k, uv_ivl.min()).unwrap();
                                let uv_end = uv_trim.evaluate_point(k, uv_ivl.max()).unwrap();
                                let p3_at = if f.owner_param.x.is_finite() {
                                    uv_trim
                                        .evaluate_point(k, f.owner_param.x)
                                        .ok()
                                        .and_then(|pt| {
                                            surf.evaluate_point(
                                                k,
                                                solidcore::geom::vector2d::Point2::new(pt.x, pt.y),
                                            )
                                            .ok()
                                        })
                                } else {
                                    None
                                };
                                (uv_ivl, uv_start, uv_end, p3_at)
                            });
                            eprintln!(
                                "DIAG_1818 key_space={} eu={:?} edge={:?} face={:?} surf={} (has_off_def={}) c3={:?} edge_tol={} v0={:?} v1={:?} uv_info={:?}",
                                key.0 >> 32, eu_id, e_id, f_id, s_kind, surf.offset_definition().is_some(), c3_kind, e_rec.tolerance, vp0, vp1, uv_info
                            );
                        }
                    }
                }
            }
        }
        assert!(
            c.is_valid() && c.failure_count() == 0,
            "{label} {level:?}: {:?}",
            c.lines()
        );
    }
    assert!(is_outward_solid(k, &mut wall).unwrap(), "{label}");
    assert_eq!(wall.face_list().len(), 11, "{label}");
    let shell_volume = volume(k, &mut wall).unwrap();
    let ring = planar_faces_at(k, &wall, 2, 60.0);
    assert_eq!(ring.len(), 1, "{label}");
    let ring = face_area(k, &mut wall, ring[0], 1e-10).unwrap();

    let mut k2 = Kernel::default();
    let mut part = loft(&mut k2, true);
    let loft_volume = volume(&k2, &mut part).unwrap();
    let disk = planar_faces_at(&k2, &part, 2, 60.0);
    let disk = face_area(&k2, &mut part, disk[0], 1e-10).unwrap();
    let mut inner = offset_full(&mut k2, &mut part, -1.0).unwrap();
    inner.refresh_cached_topology();
    assert!(brep_is_manifold_solid(&inner).unwrap(), "{label}");
    let inner_volume = volume(&k2, &mut inner).unwrap();
    let top = planar_faces_at(&k2, &inner, 2, 59.0);
    assert_eq!(top.len(), 1, "{label}");
    let a59 = face_area(&k2, &mut inner, top[0], 1e-10).unwrap();
    let a60 = disk - ring;

    let slab = loft_volume - shell_volume - inner_volume;
    // each volume to 1e-6 of itself (the integrator's accuracy)
    let err = 1e-6 * (loft_volume + shell_volume + inner_volume);
    assert!(
        a60 - err <= slab && slab <= a59 + err && a60 < a59,
        "{label}: slab {slab} not in [{a60}, {a59}] (shell {shell_volume})"
    );
}

/// SolidCraft's fixes (`support/solidcraft_fixes.rs`): the same sound body, with loop-gap closure unconditional.
#[test]
fn solidcraft_fixes_shell_the_square_to_circle_loft() {
    let (mut k, result) = shell(solidcraft_fixes(), true);
    assert_sound(&mut k, result.result.unwrap(), "SolidCraft fixes");
}

/// The control: the circle-to-circle loft (a cone frustum, here a cylinder r 15) shells
/// to the closed form.
#[test]
fn mated_offsets_shell_the_circle_control() {
    let analytic = std::f64::consts::PI * (15.0 * 15.0 * 60.0 - 14.0 * 14.0 * 59.0);
    let (k, result) = shell(UpstreamFixes::default(), false);
    let mut wall = result.result.unwrap();
    wall.refresh_cached_topology();
    assert!(solidcore::topology::integrity::check(&wall).is_ok());
    assert!(brep_is_manifold_solid(&wall).unwrap());
    let v = volume(&k, &mut wall).unwrap();
    assert!((v - analytic).abs() < 1e-6 * analytic, "{v} vs {analytic}");
}

/// The difftest operand (`offset.offset_executive_p2`, `issue1818.json`).
const OUT: &str = "fixtures/offset.offset_executive_p2/data/issue1818_square_to_circle_loft.smb";

fn named(e: solidcore::EntityRef, base: u64) -> solidcore::geom::object::ObjectRef {
    use solidcore::EntityRef;
    let (type_code, kind, index) = match e {
        EntityRef::Brep(x) => (16011, 0u64, x.index()),
        EntityRef::Region(x) => (16012, 1, x.index()),
        EntityRef::Shell(x) => (16013, 2, x.index()),
        EntityRef::Faceuse(x) => (16022, 3, x.index()),
        EntityRef::Face(x) => (16002, 4, x.index()),
        EntityRef::Loopuse(x) => (16004, 5, x.index()),
        EntityRef::Loop(x) => (16003, 6, x.index()),
        EntityRef::Edgeuse(x) => (16005, 7, x.index()),
        EntityRef::Edge(x) => (16016, 8, x.index()),
        EntityRef::Vertexuse(x) => (16006, 9, x.index()),
        EntityRef::Vertex(x) => (16021, 10, x.index()),
    };
    solidcore::geom::object::ObjectRef {
        type_code,
        key: solidcore::geom::attribute::ObjectKey(base + 1 + (kind << 32) + u64::from(index)),
    }
}

#[test]
#[ignore = "generator: writes the #1818 fixture file"]
fn write_issue_1818_operand() {
    use solidcore::geom::attribute::{AttributeStore, ObjectKey};
    use solidcore::topology::api_files::{read_brep_from_file, write_brep_to_file};
    use solidcore::topology::brep::p10::TopologyEnv;
    use solidcore::topology::brep_data_write::FromBrepEnv;
    use solidcore::topology::topology::NotifyRecords;
    use solidcore::topology::{EdgeId, EdgeuseId, FaceId};
    let mut k = Kernel::default();
    let b = loft(&mut k, true);
    let store = AttributeStore::new();
    let recs = NotifyRecords::new();
    let key_of = |e| named(e, 0);
    let env = FromBrepEnv {
        attributes: &store,
        key_of: &key_of,
        records: &recs,
        curve_key: &|_: EdgeId| ObjectKey(0),
        uv_curve_key: &|_: EdgeuseId| ObjectKey(0),
        surface_key: &|_: FaceId| ObjectKey(0),
    };
    let bytes = write_brep_to_file(&k, Some(&b), &env, true).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join(OUT);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let mut store2 = AttributeStore::new();
    let mut recs2 = NotifyRecords::new();
    let read_key = |e| named(e, 1 << 40);
    let mut tenv = TopologyEnv {
        all_attributes: &[],
        attributes: &mut store2,
        key_of: &read_key,
        records: &mut recs2,
        next_key: 1 << 50,
    };
    let mut read =
        read_brep_from_file(&mut k, Some(bytes.clone()), true, false, &mut tenv).unwrap();
    read.refresh_cached_topology();
    let open = planar_faces_at(&k, &read, 2, 60.0);
    assert_eq!(open.len(), 1);
    let index = read.face_list().iter().position(|&f| f == open[0]).unwrap();
    eprintln!(
        "ISSUE 1818 wrote {OUT} ({} bytes): faces {} edges {} volume {:?}; open face index {index}",
        bytes.len(),
        read.faces().len(),
        read.edges().len(),
        volume(&k, &mut read)
    );
}
