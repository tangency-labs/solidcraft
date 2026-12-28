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

/// `midsurface-stepped-wall-thickened-0.75.0.sc` and `-0.76.0.sc` were saved by those versions' CLIs
/// from one part (#43010): a 100 x 60 x 2 floor and on it a wall 60 long, 3 thick and 20 high, 6 thick
/// from y = 13.4 to 46.81, with a Midsurface and a Thicken of it by 0.4 to one side. The floor's
/// sheets are 48.5 x 60 and 47 x 60 + 4.5 x 26.59, the thin lengths' 26.59 x 21: 6408.045 mm². Both
/// versions have the floor thickened down, away from the walls: 2563.218 mm³. 0.75.0's is sewn as it
/// was, so its rebuild says nothing. In 0.76.0's a seam joins other sheets now and the floor faces
/// up: 0.4 x 0.4 of each thin length lies in the floor, 2558.9636 mm³. It is kept as saved, the
/// rebuild says that it came out differently, and Undo shows it rebuilt.
#[test]
fn a_stepped_walls_thickened_midsurface_saved_by_0_75_0_and_0_76_0_is_kept_as_saved() {
    let slab = |s: &mut Session, want: f64, what: &str| {
        let made = run(s, "inspect.measure", json!({"bodies": ["Slab"]}));
        let volume = made["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - want).abs() < 1e-6, "{what}: {volume} against {want}");
    };
    let saved = 0.4 * 6_408.045;
    for (version, rebuilt) in [("0.75.0", None), ("0.76.0", Some(saved - 0.16 * 26.59))] {
        let file = format!("src/tests/fixtures/midsurface-stepped-wall-thickened-{version}.sc");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        slab(&mut opened, saved, &format!("{version}, shown at first"));
        let said = opened.settle_recheck(true).join(" ");
        assert_eq!(said.contains("came out differently"), rebuilt.is_some(), "{version}: {said}");
        slab(&mut opened, saved, &format!("{version}, after the rebuild"));
        if let Some(rebuilt) = rebuilt {
            run(&mut opened, "edit.undo", json!({}));
            slab(&mut opened, rebuilt, &format!("{version}, rebuilt"));
        }
    }
}

/// `midsurface-nearly-flat-floors-0.75.0.sc` and `-0.76.0.sc` were saved by those versions' CLIs from
/// one part (#43010): two floors 50 x 60 x 4, the right one turned down by 0.01 degrees, and a wall
/// 3 thick and 22 high on the edge between them, with a Midsurface and a Thicken of it by 1, half
/// each way: 2·50·60 + 60·(22 - 0.5) mm³ and 60·½·0.5²·tan(0.01°) under the wall. Both open with
/// that shape and keep it through the rebuild, which refuses nothing.
#[test]
fn nearly_flat_floors_thickened_and_saved_by_0_75_0_and_0_76_0_keep_their_shape() {
    let want = 7_290.0 + 7.5 * 0.01_f64.to_radians();
    for version in ["0.75.0", "0.76.0"] {
        let file = format!("src/tests/fixtures/midsurface-nearly-flat-floors-{version}.sc");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        for when in ["shown at first", "after the rebuild"] {
            let made = run(&mut opened, "inspect.measure", json!({"bodies": ["Slab"]}));
            let volume = made["bodies"][0]["volume_mm3"].as_f64().unwrap();
            assert!((volume - want).abs() < 1e-6, "{version}, {when}: {volume} against {want}");
            let said = opened.settle_recheck(true).join(" ");
            assert!(!said.contains("failed"), "{version}, {when}: {said}");
        }
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{version}: {:?}", opened.model.results);
    }
}
