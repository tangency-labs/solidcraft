//! A Repair Part that patched a flat face with a hole in it, saved by 0.69.0 (#37221).
use super::*;

/// `repair-flat-face-with-a-hole-0.69.0.sc`, saved by SolidCraft 0.69.0: a STEP part, a 20 x 20 x 10 mm plate
/// with a 6 mm hole and no bottom face, and a Repair Part that patches its holes.
///
/// 0.69.0 drew the bottom over the hole and a dome in it, 3689.35 mm³ in 12 faces. The plate is
/// 20·20·10 − 9π·10 = 3717.26 mm³ in 7: its bottom is one face with a hole. The part is a component linked
/// to its STEP file, so the open shows the rebuilt one and says so.
#[test]
fn a_flat_face_with_a_hole_repaired_by_0_69_0_comes_back_whole() {
    #[track_caller]
    fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        assert_eq!((bodies[0]["faces"].as_u64(), bodies[0]["closed"].as_bool()), (Some(faces), Some(true)), "{when}: {m}");
        assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{when}: {m}");
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/repair-flat-face-with-a-hole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 3_689.352_591_826_445;
    holds(&mut s, "shown as saved", saved, 12);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("shown as rebuilt, not kept as saved"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", 4000.0 - 90.0 * std::f64::consts::PI, 7);
}
