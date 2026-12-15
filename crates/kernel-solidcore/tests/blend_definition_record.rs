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
        assert!(matches!(record.faces[i].nurbs, Some(Surface::Spline { .. } | Surface::RationalSpline { .. })), "face {i} has its net");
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
