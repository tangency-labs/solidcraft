use super::*;

/// The area of the one body named `name`.
fn area_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let mut found = bodies.iter().filter(|b| b["name"] == name).map(|b| b["area_mm2"].as_f64().unwrap());
    let area = found.next().unwrap_or_else(|| panic!("no body {name}: {m}"));
    assert!(found.next().is_none(), "two bodies {name}");
    area
}

/// The colours of the faces painted on the body named `name`.
fn painted(s: &Session, name: &str) -> Vec<[u8; 3]> {
    let state = s.model.state();
    s.doc.face_colors(state.body(name).unwrap()).into_iter().map(|(_, look)| look.color).collect()
}

/// #35723: `blend-surface-seam-in-a-rims-gap-0.69.0.sc`, saved by SolidCraft 0.69.0, holds an
/// imported tube (Tube, a STEP file of two half cylinders of radius 8 and 10 long, their axes
/// 1e-6 apart, so each vertex lies half way between the ends of the two arcs that meet there), a
/// cylinder of radius 8 whose bottom stands 10 above the tube (Upper), and a Blend Surface between
/// the two rims (Joint), its seam picked at the tube's vertex. The blend's first and last stations
/// then fall in the 1e-6 between the arcs' ends. 0.69.0 read them back along the last arc, so its
/// blend was folded, 680.11 mm². This build reads them at the vertex (the make family's pending
/// result version, `make-blend-surface-seam-in-a-rims-gap.txt`): both walls run straight up at
/// radius 8, so the blend is the cylinder between the rims, `2π · 8 · 10`.
///
/// Two later steps pick Joint's face: Grown, its offset by 0.02 (`2π · 8.02 · 10`), and a colour.
/// Opened, the design is shown as saved, and the rebuild says both came out differently. The
/// folded sheet does not come back the same from a saved copy, so Joint is shown as rebuilt at
/// once; Grown is kept as saved, and Undo shows it rebuilt. The offset and the colour are still
/// on the blend's face.
#[test]
fn a_blend_folded_at_an_imported_rims_seam_saved_by_0_69_0_says_it_came_out_differently() {
    let (joint, grown) = (2.0 * PI * 8.0 * 10.0, 2.0 * PI * 8.02 * 10.0);
    let red = [0xcc, 0x33, 0x00];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/blend-surface-seam-in-a-rims-gap-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let areas = |s: &mut Session, when: &str, want: [f64; 2]| {
        let got = [area_of(s, "Joint"), area_of(s, "Grown")];
        assert!((got[0] - want[0]).abs() < 1e-3 && (got[1] - want[1]).abs() < 1e-3, "{when}: {got:?} against {want:?}");
        assert_eq!(painted(s, "Joint"), vec![red], "{when}: the colour is on the blend's face");
    };
    let (joint_saved, grown_saved) = (680.1126, 680.8498);
    areas(&mut opened, "shown as 0.69.0 saved them", [joint_saved, grown_saved]);
    let said = opened.settle_recheck(true);
    let about =
        |body: &str| said.iter().find(|line| line.starts_with(&format!("{body} came out differently"))).unwrap_or_else(|| panic!("{body}: {said:?}"));
    assert!(about("Joint").contains("it is shown as rebuilt"), "{said:?}");
    assert!(about("Grown").contains("Undo shows the rebuilt one"), "{said:?}");
    assert_eq!(said.len(), 2, "nothing about the imported tube or the cylinder: {said:?}");
    areas(&mut opened, "the blend rebuilt, its offset kept as saved", [joint, grown_saved]);
    run(&mut opened, "edit.undo", json!({}));
    // (the blend's surface runs through 41 stations: its area is right to 1e-6 of itself)
    areas(&mut opened, "both rebuilt", [joint, grown]);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
