//! A round's definition crosses through the body's record: the round on a bore's rim (a plane
//! square to a cylinder's axis, the exact circle class) is written as its definition with its net,
//! read back and rebuilt as the same record, and a later operation on the body builds.

// The adapter's own tests and examples, written against the router's name for it.
extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Surface};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::*;

/// The faces of a record that are blends by their definition.
fn blends(record: &Brep) -> Vec<usize> {
    record.faces.iter().enumerate().filter(|(_, f)| matches!(f.surface, Surface::Blend { .. })).map(|(i, _)| i).collect()
}

fn rounded_bore() -> Body {
    let block = box_solid(Vec3::ZERO, Vec3::new(30.0, 30.0, 10.0)).unwrap();
    let bore = cylinder(Vec3::new(15.0, 15.0, 0.0), Vec3::Z, 5.0, 10.0).unwrap();
    let drilled = boolean(&block, &bore, BoolOp::Cut).unwrap().unwrap();
    fillet(&drilled, &[Vec3::new(20.0, 15.0, 10.0)], 0.3).unwrap()
}

/// The round's faces are blends by their definition, each with its net as its form; the record
/// written, read back and rebuilt in the kernel is the same record.
#[test]
fn a_rounds_definition_survives_save_reopen_and_rebuild() {
    let body = rounded_bore();
    let record = brep_record(&body).unwrap();
    let faces = blends(&record);
    assert!(!faces.is_empty(), "the round is written by its definition");
    for &i in &faces {
        assert!(matches!(record.faces[i].nurbs.as_deref(), Some(Surface::Spline { .. } | Surface::RationalSpline { .. })), "face {i} has its net");
    }
    let reopened = decode_native_body(&encode_native_body(&body).unwrap()).unwrap();
    assert_eq!(brep_record(&reopened).unwrap(), record, "saved and opened, number for number");
    let rebuilt = body_from_smlib(&smlib_body(&reopened).unwrap()).unwrap();
    let again = brep_record(&rebuilt).unwrap();
    assert_eq!(blends(&again), faces, "rebuilt, the same faces are blends");
    for &i in &faces {
        assert_eq!(again.faces[i].surface, record.faces[i].surface, "face {i}'s definition, unchanged");
    }
}

/// A body whose round came back from its record takes later operations: a shell open at the top.
#[test]
fn a_body_rebuilt_from_its_record_takes_a_shell() {
    let body = rounded_bore();
    let reopened = decode_native_body(&encode_native_body(&body).unwrap()).unwrap();
    let rebuilt = body_from_smlib(&smlib_body(&reopened).unwrap()).unwrap();
    let shelled = shell(&rebuilt, &[Vec3::new(2.0, 2.0, 0.0)], 1.0).unwrap();
    assert!(shelled.validity().is_empty(), "{:?}", shelled.validity());
}

/// A ray onto the round meets one of its blend faces, evaluated on its net: halfway around the
/// rim's torus (bore radius 5, round 0.3), at 45° between the top and the bore, the point is on
/// the round and the normal its outward one there, into the bore and up.
#[test]
fn a_ray_onto_the_round_meets_its_blend_face_with_its_normal() {
    let body = rounded_bore();
    let faces = blends(&brep_record(&body).unwrap());
    let h = 0.5f64.sqrt();
    let normal = Vec3::new(-h, 0.0, h);
    let point = Vec3::new(15.0 + 5.3 - 0.3 * h, 15.0, 9.7 + 0.3 * h);
    let hit = body.fire_ray(point + normal * 10.0, normal * -1.0).unwrap().expect("the ray meets the round");
    assert!(faces.contains(&hit.face), "face {} is not one of the blends {faces:?}", hit.face);
    assert!((hit.point - point).len() < 1e-6, "{hit:?}");
    assert!((hit.normal - normal).len() < 1e-6, "{hit:?}");
    assert!((hit.depth - 10.0).abs() < 1e-6, "{hit:?}");
}

#[test]
fn issue_32211_fillet_large_block_near_origin_passes_surface_test_10() {
    let edges = |c: [f64; 3]| {
        let [x, y, z] = c;
        vec![
            Vec3::new(x + 30_000.0, y, z),
            Vec3::new(x + 30_000.0, y, z + 25_000.0),
            Vec3::new(x + 30_000.0, y + 40_000.0, z),
            Vec3::new(x + 30_000.0, y + 40_000.0, z + 25_000.0),
            Vec3::new(x, y + 20_000.0, z),
            Vec3::new(x, y + 20_000.0, z + 25_000.0),
            Vec3::new(x + 60_000.0, y + 20_000.0, z),
            Vec3::new(x + 60_000.0, y + 20_000.0, z + 25_000.0),
            Vec3::new(x, y, z + 12_500.0),
            Vec3::new(x, y + 40_000.0, z + 12_500.0),
            Vec3::new(x + 60_000.0, y, z + 12_500.0),
            Vec3::new(x + 60_000.0, y + 40_000.0, z + 12_500.0),
        ]
    };
    let expected_removed = |a: f64, b: f64, c: f64, r: f64| -> f64 {
        let pi = std::f64::consts::PI;
        let straight = 4.0 * (a + b + c - 6.0 * r) * (1.0 - pi / 4.0) * r * r;
        let corners = (8.0 - (4.0 / 3.0) * pi) * r * r * r;
        straight + corners
    };
    let box_vol = 60_000.0 * 40_000.0 * 25_000.0;
    let matches_removed = |got_vol: f64, want_removed: f64| -> bool {
        let got_removed = box_vol - got_vol;
        got_vol.is_finite() && (got_removed - want_removed).abs() <= 1e-6 * want_removed
    };
    let cases = [
        ("corner 0 r=2", [0.0, 0.0, 0.0], 2.0),
        ("corner 10 r=2", [10.0, 10.0, 10.0], 2.0),
        ("corner 100 r=2", [100.0, 100.0, 100.0], 2.0),
        ("corner 1000 r=2", [1000.0, 1000.0, 1000.0], 2.0),
        ("centered r=2", [-30_000.0, -20_000.0, -12_500.0], 2.0),
        ("mid-origin r=2", [-27_402.0, 0.0, 0.0], 2.0),
        ("corner far r=2", [100_000.0, -200_000.0, 50_000.0], 2.0),
        ("corner 0 r=20", [0.0, 0.0, 0.0], 20.0),
    ];
    let mut failures = Vec::new();
    for (label, c, r) in cases {
        let block = box_solid(Vec3::new(c[0], c[1], c[2]), Vec3::new(c[0] + 60_000.0, c[1] + 40_000.0, c[2] + 25_000.0)).unwrap();
        let rounded = fillet(&block, &edges(c), r).unwrap();
        let sb = smlib_body(&rounded).unwrap();
        let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
        if !report.is_valid() {
            failures.push(format!("{label}: {}", report.text));
            continue;
        }
        let want_removed = expected_removed(60_000.0, 40_000.0, 25_000.0, r);
        assert!(!matches_removed(box_vol, want_removed), "{label}: unchanged box must fail");
        let got = sb.volume(1e-7).unwrap();
        if !matches_removed(got, want_removed) {
            let got_removed = box_vol - got;
            failures.push(format!("{label}: removed={got_removed:.6} vs want={want_removed:.6}"));
        }
    }
    assert!(failures.is_empty(), "#32211 failures:\n{}", failures.join("\n"));
}

/// Issue #32292: a small shelled cylinder (r = 0.2, h = 0.3, wall = 0.05) at
/// (100000, -200000, 50000) rounded at r = 0.02 on its outer base edge must pass
/// `CheckLevel::All` (specifically `SmSurfOfRevolution::Test #7 Parameterization`)
/// with the exact analytical volume.
#[test]
fn issue_32292_fillet_small_shelled_cylinder_far_from_origin() {
    let pi = std::f64::consts::PI;
    // Closed-form fillet removal for an outer base round of radius `rf` on a cylinder of
    // radius `r`: cross-section area A = rf^2 * (1 - pi/4), radial moment about outer wall
    // M = rf^3 * (5/6 - pi/4), so by Pappus V_removed = 2*pi * (r*A - M).
    let fillet_removed = |r: f64, rf: f64| -> f64 {
        let area = rf * rf * (1.0 - pi / 4.0);
        let moment = rf * rf * rf * (5.0 / 6.0 - pi / 4.0);
        2.0 * pi * (r * area - moment)
    };
    let cup_expected = |r: f64, h: f64, w: f64| -> f64 { pi * r * r * h - pi * (r - w) * (r - w) * (h - w) };
    // Sanity-check the analytical formula against the issue's closed form (~0.01992219200254764).
    let issue_want = cup_expected(0.2, 0.3, 0.05) - fillet_removed(0.2, 0.02);
    assert!((issue_want - 0.019_922_192_002_547_64).abs() < 1e-14, "{issue_want}");

    let far = Vec3::new(100_000.0, -200_000.0, 50_000.0);
    // Unit tilted axis (1, 2, 2)/3 and an orthogonal unit radial direction (2, -2, 1)/3.
    let tilted_axis = Vec3::new(1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0);
    let tilted_rad = Vec3::new(2.0 / 3.0, -2.0 / 3.0, 1.0 / 3.0);
    let z_rad = Vec3::new(0.6, 0.8, 0.0);

    let cases = [
        ("origin", Vec3::new(0.0, 0.0, 0.0), Vec3::Z, z_rad, 0.2, 0.3, 0.05, 0.02),
        ("far", far, Vec3::Z, z_rad, 0.2, 0.3, 0.05, 0.02),
        ("far_xy", Vec3::new(100_000.0, -200_000.0, 0.0), Vec3::Z, z_rad, 0.2, 0.3, 0.05, 0.02),
        ("far_tilted", far, tilted_axis, tilted_rad, 0.2, 0.3, 0.05, 0.02),
        ("far_smaller", far, Vec3::Z, z_rad, 0.05, 0.08, 0.01, 0.005),
    ];
    let mut failures = Vec::new();
    for (label, base, axis, rad_dir, r, h, w, rf) in cases {
        let removed = fillet_removed(r, rf);
        let cup_vol = cup_expected(r, h, w);
        let want_vol = cup_vol - removed;
        let matches_removed = |got: f64| got.is_finite() && ((cup_vol - got) - removed).abs() <= 1e-6 * removed;
        // Sanity-check that an un-filleted cup fails the removed-volume check.
        assert!(!matches_removed(cup_vol), "{label}: un-filleted cup must fail removal check");

        let cyl = cylinder(base, axis, r, h).unwrap();
        let top = base + axis * h;
        let cup = shell(&cyl, &[top], w).unwrap();
        let cup_sb = smlib_body(&cup).unwrap();
        let cup_report = cup_sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
        if !cup_report.is_valid() {
            failures.push(format!("{label}: cup check failed: {}", cup_report.text));
            continue;
        }
        let edge_pt = base + rad_dir * r;
        let rounded = match fillet(&cup, &[edge_pt], rf) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{label}: fillet failed: {e}"));
                continue;
            }
        };
        let sb = smlib_body(&rounded).unwrap();
        let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
        if !report.is_valid() {
            failures.push(format!("{label}: check failed: {}", report.text));
            continue;
        }
        let got = sb.volume(1e-9).unwrap();
        if !matches_removed(got) || (got - want_vol).abs() > 1e-6 * removed {
            failures.push(format!("{label}: vol={got:.15} vs want={want_vol:.15} (removed={:.15} vs {removed:.15})", cup_vol - got));
        }
    }
    assert!(failures.is_empty(), "#32292 failures:\n{}", failures.join("\n"));
}

/// A 30 x 30 x 10 block with a radius 5 bore, its top rim rounded 2. The round is a torus, and
/// so is its image in a shell, in an offset of the whole solid and in STEP. Each volume is the
/// block and the bore, less the round's spandrel (1 - π/4) r² turned about the bore's axis, its
/// centroid (10 - 3π)/(12 - 3π) r out from the bore (Pappus). The shell's cavity is the block
/// less 1 on each closed side, about a radius 6 bore whose round is 1; the offset by 0.5 is the
/// block grown by 0.5 all round, about a radius 4.5 bore whose round is 2.5.
#[test]
fn a_bore_rims_round_is_a_torus_through_shell_offset_and_step() {
    use std::f64::consts::PI;
    let solid = |side: f64, height: f64, bore: f64, r: f64| {
        let out = bore + (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI) * r;
        (side * side - PI * bore * bore) * height - (1.0 - PI / 4.0) * r * r * 2.0 * PI * out
    };
    let tori = |b: &Body| face_kinds(b).into_iter().filter(|k| *k == FaceKind::Torus).count();
    let check = |name: &str, b: &Body, volume: f64| {
        assert!(b.validity().is_empty(), "{name}: {:?}", b.validity());
        let got = measure(b).unwrap().volume;
        assert!((got - volume).abs() < 1e-6 * volume, "{name}: volume {got}, want {volume}");
    };

    let block = box_solid(Vec3::ZERO, Vec3::new(30.0, 30.0, 10.0)).unwrap();
    let bore = cylinder(Vec3::new(15.0, 15.0, 0.0), Vec3::Z, 5.0, 10.0).unwrap();
    let drilled = boolean(&block, &bore, BoolOp::Cut).unwrap().unwrap();
    let body = fillet(&drilled, &[Vec3::new(20.0, 15.0, 10.0)], 2.0).unwrap();
    let whole = solid(30.0, 10.0, 5.0, 2.0);
    check("round", &body, whole);
    let faces = tori(&body);
    assert!(faces > 0, "{:?}", face_kinds(&body));

    let reopened = decode_native_body(&encode_native_body(&body).unwrap()).unwrap();
    assert_eq!(tori(&reopened), faces, "saved and opened");

    let shelled = shell(&reopened, &[Vec3::new(2.0, 2.0, 0.0)], 1.0).unwrap();
    check("shell", &shelled, whole - solid(28.0, 9.0, 6.0, 1.0));
    assert_eq!(tori(&shelled), 2 * faces, "shell: {:?}", face_kinds(&shelled));

    let grown = offset_solid(&reopened, 0.5, false).unwrap();
    check("offset", &grown, solid(31.0, 11.0, 4.5, 2.5));
    assert_eq!(tori(&grown), faces, "offset: {:?}", face_kinds(&grown));

    let step = step_export_bodies(&[ExportBody { name: "block".into(), body: &body, color: None }], &StepHeader::default()).unwrap();
    assert_eq!(step.matches("TOROIDAL_SURFACE(").count(), faces, "STEP");
    check("STEP", &step_import(&step).unwrap().bodies[0].body, whole);
}
