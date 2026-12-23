use super::*;

/// The design of `midsurface-filleted-rib-*-0.69.0.sc` (#34068): a 100 x 60 x 4 plate with a rib 3 thick
/// and 20 high standing on it from its front edge for `length`, both long roots rounded 2, and a
/// Midsurface of it (Mid) of walls up to 7 thick.
fn filleted_rib_midsurface(s: &mut Session, length: f64) {
    run(s, "solid.box", json!({"length": 100, "width": 60, "height": 4, "body_name": "Plate"}));
    let rib = json!({"corner": [48.5, 0, 4], "length": 3, "width": length, "height": 20, "operation": "join", "targets": ["Plate"]});
    run(s, "solid.box", rib);
    let y = length / 2.0;
    run(s, "solid.fillet", json!({"body": "Plate", "radius": 2, "edges": [[48.5, y, 4], [51.5, y, 4]]}));
    run(s, "surface.midsurface", json!({"body": "Plate", "body_name": "Mid", "name": "Mid", "max_thickness": 7}));
}

/// The areas of the Midsurface's faces, smallest first.
fn areas(s: &mut Session) -> Vec<f64> {
    let listed = run(s, "model.faces", json!({"body": "Mid"}));
    let mut areas: Vec<f64> = listed["faces"].as_array().unwrap().iter().map(|f| f["area"].as_f64().unwrap()).collect();
    areas.sort_by(f64::total_cmp);
    areas
}

fn near(got: &[f64], want: &[f64], what: &str) {
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| rel(*g, *w) < 1e-9), "{what}: {got:?} against {want:?}");
}

fn opened(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// #34068: 0.69.0 ended each wall's sheet at the root fillets: the plate's in two of `46.5 x 60` beside a
/// gap under the rib, the rib's `18 x 60` above them, 6660 mm2 in all. This build carries them to the
/// sharp corner, where they meet: the plate's `50 x 60` either side of the rib's `22 x 60`, 7320 mm2. The
/// saved design is shown as saved, the open says it came out differently, and Undo shows it rebuilt.
#[test]
fn a_midsurface_of_a_filleted_rib_saved_by_0_69_0_is_rebuilt_to_the_sharp_corner() {
    let total = |s: &mut Session| areas(s).iter().sum::<f64>();
    let mut fresh = Session::default();
    filleted_rib_midsurface(&mut fresh, 60.0);
    assert!(rel(total(&mut fresh), 7320.0) < 1e-9, "built here: {:?}", areas(&mut fresh));

    let mut s = opened("midsurface-filleted-rib-through-0.69.0.sc");
    near(&areas(&mut s), &[1080.0, 2790.0, 2790.0], "shown as 0.69.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    near(&areas(&mut s), &[1080.0, 2790.0, 2790.0], "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    near(&areas(&mut s), &areas(&mut fresh), "rebuilt");
}

/// A rib that stops 20 short of the plate's back edge would end inside the plate's sheet, where the two
/// cannot be sewn: it is built as 0.69.0 built it, the plate's sheet less the `7 x 40` under the rib and
/// its fillets, the rib's `18 x 40` above them, and a saved one opens unchanged.
#[test]
fn a_midsurface_of_a_rib_that_stops_short_saved_by_0_69_0_keeps_its_sheets() {
    let want = [18.0 * 40.0, 6000.0 - 7.0 * 40.0];
    let mut fresh = Session::default();
    filleted_rib_midsurface(&mut fresh, 40.0);
    near(&areas(&mut fresh), &want, "built here");

    let mut s = opened("midsurface-filleted-rib-short-0.69.0.sc");
    near(&areas(&mut s), &want, "shown as 0.69.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    near(&areas(&mut s), &want, "rebuilt");
}

/// Each sheet of a Midsurface keeps its number where the root fillets are now bridged (#34068): saved by
/// 0.70.0 with an Offset by 5 of the plate's left sheet, of the rib's and of the plate's right one, in
/// that order, each Offset is still of the sheet it was made of once the design is built again, and after
/// the rib is made 10 higher. The plate's halfway plane is z = 2 and the rib's x = 50.
#[test]
fn an_offset_of_one_sheet_saved_by_0_70_0_stays_on_that_sheet() {
    let place = |s: &mut Session, body: &str| -> [f64; 4] {
        let listed = run(s, "model.faces", json!({"body": body}));
        let faces = listed["faces"].as_array().unwrap();
        assert_eq!(faces.len(), 1, "{body}: {faces:?}");
        let c = |i: usize| faces[0]["centroid"][i].as_f64().unwrap();
        [faces[0]["area"].as_f64().unwrap(), c(0), c(1), c(2)]
    };
    let check = |s: &mut Session, want: [(&str, [f64; 4]); 3], what: &str| {
        for (body, want) in want {
            let got = place(s, body);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "{what}, {body}: {got:?} against {want:?}");
        }
    };
    let rebuilt = |rib: f64| {
        [
            ("Left", [50.0 * 60.0, 25.0, 30.0, 7.0]),
            ("Rib", [(rib + 2.0) * 60.0, 55.0, 30.0, 2.0 + (rib + 2.0) / 2.0]),
            ("Right", [50.0 * 60.0, 75.0, 30.0, 7.0]),
        ]
    };
    let mut s = opened("midsurface-filleted-rib-offset-sheets-0.70.0.sc");
    let saved = [("Left", [2790.0, 23.25, 30.0, 7.0]), ("Rib", [1080.0, 55.0, 30.0, 15.0]), ("Right", [2790.0, 76.75, 30.0, 7.0])];
    check(&mut s, saved, "shown as 0.70.0 saved it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    check(&mut s, rebuilt(20.0), "rebuilt");
    let rib = s.doc.features[1].id;
    run(&mut s, "timeline.edit", json!({"feature": rib, "set": {"height": 30}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    check(&mut s, rebuilt(30.0), "with a higher rib");
}
