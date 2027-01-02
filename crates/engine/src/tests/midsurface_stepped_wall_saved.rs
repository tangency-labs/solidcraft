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
/// versions have the floor thickened down, away from the walls: 2563.218 mm³. Their sheets are joined
/// as each version joined them, so a rebuild and an edit of the Midsurface say nothing and change
/// nothing. Asked for `straight_on`, 0.76.0's has a seam join other sheets and the floor faces up:
/// 0.4 x 0.4 of each thin length lies in the floor, 2558.9636 mm³.
#[test]
fn a_stepped_walls_thickened_midsurface_saved_by_0_75_0_and_0_76_0_rebuilds_as_it_was() {
    let slab = |s: &mut Session, want: f64, what: &str| {
        let made = run(s, "inspect.measure", json!({"bodies": ["Slab"]}));
        let volume = made["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - want).abs() < 1e-6, "{what}: {volume} against {want}");
    };
    let saved = 0.4 * 6_408.045;
    for (version, one_way) in [("0.75.0", false), ("0.76.0", true)] {
        let file = format!("src/tests/fixtures/midsurface-stepped-wall-thickened-{version}.sc");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        slab(&mut opened, saved, &format!("{version}, shown at first"));
        let said = opened.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{version}: {said}");
        slab(&mut opened, saved, &format!("{version}, after the rebuild"));

        let how = |s: &Session| {
            let found = s.doc.features.iter().find_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::SurfaceMidsurface { body, max_thickness, faces_one_way, straight_on, .. } => {
                    Some((f.name.clone(), body.clone(), max_thickness.to_string(), [*faces_one_way, *straight_on]))
                }
                _ => None,
            });
            found.unwrap()
        };
        let (step, body, max, saved_way) = how(&opened);
        assert_eq!(saved_way, [one_way, false], "{version}");
        let mut params = json!({"body": body.unwrap().to_string(), "max_thickness": max});
        run(&mut opened, "timeline.redefine", json!({"feature": step, "command": "surface.midsurface", "params": params}));
        assert_eq!(how(&opened).3, saved_way, "{version}, edited");
        slab(&mut opened, saved, &format!("{version}, edited"));
        if one_way {
            params["straight_on"] = json!(true);
            run(&mut opened, "timeline.redefine", json!({"feature": step, "command": "surface.midsurface", "params": params}));
            slab(&mut opened, saved - 0.16 * 26.59, &format!("{version}, asked for straight on"));
        }
    }
}

/// `midsurface-nearly-flat-floors-fillet-0.76.0.sc` was saved by the 0.76.0 CLI (#43010): two floors
/// 50 x 60 x 4, the right one turned down by 0.05 degrees, and a wall 3 thick and 22 high on the
/// edge between them, combined left, wall, right, with a Midsurface, a Thicken of it by 1, half each
/// way, and the 100 mm edge along the front of the floor's underside rounded by 0.2. 2·50·60 +
/// 60·21.5 + 60·½·0.5²·tan(0.05°) mm³ less (1 - π/4)·0.2²·100. The Fillet picked that edge on the
/// sheets as 0.76.0 joined them: joined another way the rebuild does not find it.
#[test]
fn a_fillet_on_a_thickened_midsurface_saved_by_0_76_0_still_rebuilds() {
    let want = 7_290.0 + 7.5 * 0.05_f64.to_radians() - (1.0 - std::f64::consts::FRAC_PI_4) * 4.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/midsurface-nearly-flat-floors-fillet-0.76.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    for when in ["shown at first", "after the rebuild"] {
        let made = run(&mut opened, "inspect.measure", json!({"bodies": ["Slab"]}));
        let volume = made["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - want).abs() < 1e-5, "{when}: {volume} against {want}");
        let said = opened.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently") && !said.contains("can't be rebuilt"), "{when}: {said}");
    }
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// `midsurface-nearly-flat-floors-post-0.76.0.sc` was saved by the 0.76.0 CLI (#43010): the floors
/// above turned by 0.03 degrees and combined right, wall, left, with a Midsurface, a Thicken of it by
/// 1, half each way, and a post 2 in radius and 3 long under the edge the two floors share, its axis
/// at the floor's front. Under the wall's half the turned floor's top lies at z = 0.5/cos a - x·tan a,
/// and the turned underside takes ∫x·tan a over a quarter of the post's circle from it: 7290 +
/// 60·(tan a/8 - (1/cos a - 1)/4) + 12π - 8/3·tan a mm³. That Thicken left the shared edge beside the
/// line the undersides meet in. A rebuild and an edit of the Thicken leave it there and say nothing;
/// only a new Thicken puts it on the line.
#[test]
fn a_thickened_midsurface_saved_by_0_76_0_keeps_the_edge_its_floors_share() {
    let (sin, cos) = cad_geom::det::sin_cos(0.03_f64.to_radians());
    let tan = sin / cos;
    let want = 7_290.0 + 60.0 * (0.125 * tan - 0.25 * (1.0 / cos - 1.0)) + 12.0 * std::f64::consts::PI - 8.0 / 3.0 * tan;
    let slab = |s: &mut Session, when: &str| {
        let made = run(s, "inspect.measure", json!({"bodies": ["Slab"]}));
        let volume = made["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((volume - want).abs() < 1e-5, "{when}: {volume} against {want}");
    };
    let thickens = |s: &Session| -> Vec<(String, bool)> {
        let one = |f: &solidcraft_doc::Feature| match &f.kind {
            solidcraft_doc::FeatureKind::Thicken { creases_meet, .. } => Some((f.name.clone(), *creases_meet)),
            _ => None,
        };
        s.doc.features.iter().filter_map(one).collect()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/midsurface-nearly-flat-floors-post-0.76.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    slab(&mut opened, "shown at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently") && !said.contains("can't be rebuilt"), "{said}");
    slab(&mut opened, "after the rebuild");

    let saved = thickens(&opened);
    let [(step, false)] = saved.as_slice() else { panic!("{saved:?}") };
    let params = json!({"bodies": ["Mid"], "thickness": "1 mm", "symmetric": true, "body_name": "Slab"});
    run(&mut opened, "timeline.redefine", json!({"feature": step, "command": "surface.thicken", "params": params}));
    slab(&mut opened, "edited");
    run(&mut opened, "surface.thicken", json!({"bodies": ["Mid"], "thickness": 1, "symmetric": true, "body_name": "New"}));
    let ways: Vec<bool> = thickens(&opened).into_iter().map(|(_, meet)| meet).collect();
    assert_eq!(ways, [false, true]);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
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
            assert!(!said.contains("failed") && !said.contains("came out differently"), "{version}, {when}: {said}");
        }
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{version}: {:?}", opened.model.results);
    }
}
