use super::*;

/// The area of each Midsurface sheet lying flat on the wall's +Y side, the floor beside the wall.
fn floor(s: &mut Session) -> Vec<f64> {
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).filter(|n| n.starts_with("Mid")).collect();
    let mut areas = Vec::new();
    for name in names {
        let listed = run(s, "model.faces", json!({"body": name}));
        for f in listed["faces"].as_array().unwrap() {
            if f["plane_normal"][2].as_f64().unwrap().abs() > 0.5 && f["centroid"][1].as_f64().unwrap() > 0.0 {
                areas.push(f["area"].as_f64().unwrap());
            }
        }
    }
    areas
}

/// `midsurface-wall-twice-as-thick-0.71.0.sc` was saved by the SolidCraft 0.71.0 release CLI from
/// the part of #38813: a 120 x 60 x 2 plate from (0, -30, 0) and on it a wall flush at y = 1.65,
/// 3 thick for 36 mm, 6 thick for 38.4 mm and 3 thick again for 45.6 mm, with a Midsurface whose
/// sheets are left apart. 0.71.0 left part of the floor beside the wall short of the wall's halfway
/// planes: 3096 mm². They lie at y = 3.15 and y = 4.65, so the floor is
/// `120 * 26.85 - 38.4 * 1.5 = 3164.4` (the make family's pending result version,
/// `make-midsurface-floor-beside-a-wall-twice-as-thick.txt`). Opened, the design is shown as saved,
/// the rebuild says the sheet came out differently and keeps it, and Undo shows it rebuilt.
#[test]
fn a_floor_beside_a_stepped_wall_saved_by_0_71_0_is_kept_and_rebuilt_after_undo() {
    let near = |got: &[f64], want: f64, what: &str| assert!(got.len() == 1 && (got[0] - want).abs() < 1e-6, "{what}: {got:?} against {want}");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/midsurface-wall-twice-as-thick-0.71.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(&floor(&mut opened), 3096.0, "shown as 0.71.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    near(&floor(&mut opened), 3096.0, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    near(&floor(&mut opened), 3164.4, "rebuilt");
}
