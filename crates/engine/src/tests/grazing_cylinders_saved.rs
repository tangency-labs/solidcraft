use super::*;

/// The volume and area of the design's one body.
#[track_caller]
fn measured(s: &mut Session, when: &str) -> (f64, f64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    (m["total"]["volume_mm3"].as_f64().unwrap(), m["total"]["area_mm2"].as_f64().unwrap())
}

/// Designs with two cylinders of radius 5 and length 30 that cross at right angles, their axes
/// 9.99 apart, saved by SolidCraft 0.69.0 (what they share) and 0.70.0 (the two joined). Both
/// open with nothing said, and the rebuild moves the rim onto the curve the walls cross in: the
/// area, 5e-5 mm² off as saved, is then right to 1e-6.
///
/// What the two share has the volume 0.00157001087952 and the area 0.62816141182 (the integrals
/// of `issue_3781_grazing_cylinders`), and the two joined have twice a cylinder's less that:
/// 1500 pi - 0.00157001087952 and 700 pi - 0.62816141182.
#[test]
fn grazing_cylinders_saved_by_0_69_0_and_0_70_0_open_and_rebuild() {
    let (volume, area) = (0.001_570_010_879_52, 0.628_161_411_82);
    for (name, v, a) in [("intersect-0.69.0", volume, area), ("join-0.70.0", 1500.0 * PI - volume, 700.0 * PI - area)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/grazing-cylinders-{name}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert_eq!(s.model.recomputed, 0, "{name}: the saved bodies are shown, nothing is rebuilt");
        assert!(s.rechecking(), "{name}: the rebuild beside them is still to come");
        let saved = measured(&mut s, name);
        assert!(rel(saved.0, v) < 2e-8 && (saved.1 - a).abs() < 6e-5, "{name} as saved: {saved:?} against {v} and {a}");
        let said = s.settle_recheck(true);
        assert!(said.is_empty(), "{name}: {said:?}");
        let rebuilt = measured(&mut s, name);
        assert!(rel(rebuilt.0, v) < 2e-9 && (rebuilt.1 - a).abs() < 1e-6, "{name} rebuilt: {rebuilt:?} against {v} and {a}");
    }
}
