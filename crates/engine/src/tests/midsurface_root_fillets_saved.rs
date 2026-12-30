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

/// `s` rebuilt whole, with no feature failing.
fn rebuild(s: &mut Session) {
    run(s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// The area and centre of the one face of `body`.
fn place(s: &mut Session, body: &str) -> [f64; 4] {
    let listed = run(s, "model.faces", json!({"body": body}));
    let faces = listed["faces"].as_array().unwrap();
    assert_eq!(faces.len(), 1, "{body}: {faces:?}");
    let c = |i: usize| faces[0]["centroid"][i].as_f64().unwrap();
    [faces[0]["area"].as_f64().unwrap(), c(0), c(1), c(2)]
}

fn check(s: &mut Session, wanted: &[(&str, [f64; 4])], what: &str) {
    for (body, want) in wanted {
        let got = place(s, body);
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "{what}, {body}: {got:?} against {want:?}");
    }
}

/// #34068: 0.69.0 ended each wall's sheet at the root fillets: the plate's in two of `46.5 x 60` beside a
/// gap under the rib, the rib's `18 x 60` above them, 6660 mm2 in all. A Midsurface made now carries them
/// to the sharp corner, where they meet: the plate's `50 x 60` either side of the rib's `22 x 60`, 7320 mm2.
/// The saved design keeps the sheets later steps were made from, also when its Midsurface is redefined
/// without a word on the fillets, and has the joined ones when it is asked for them.
#[test]
fn a_midsurface_of_a_filleted_rib_saved_by_0_69_0_keeps_its_sheets_until_asked() {
    let old = [1080.0, 2790.0, 2790.0];
    let mut fresh = Session::default();
    filleted_rib_midsurface(&mut fresh, 60.0);
    near(&areas(&mut fresh), &[1320.0, 3000.0, 3000.0], "built here");

    let mut s = opened("midsurface-filleted-rib-through-0.69.0.sc");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    near(&areas(&mut s), &old, "opened");
    rebuild(&mut s);
    near(&areas(&mut s), &old, "rebuilt");
    let id = s.doc.features.last().unwrap().id;
    let redefine = |s: &mut Session, params: serde_json::Value| {
        run(s, "timeline.redefine", json!({"feature": id, "command": "surface.midsurface", "params": params}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    };
    redefine(&mut s, json!({"body": "Plate", "max_thickness": 6}));
    near(&areas(&mut s), &old, "redefined");
    redefine(&mut s, json!({"body": "Plate", "max_thickness": 6, "bridge_root_fillets": true}));
    near(&areas(&mut s), &areas(&mut fresh), "asked for");
}

/// A rib that stops 20 short of the plate's back edge ends inside the plate's sheet. One made now stands
/// on that sheet, whole under it, as with sharp roots: the plate's `100 x 60`, the rib's `22 x 40`. One
/// saved by 0.69.0 opens and rebuilds unchanged: the plate's sheet less the `7 x 40` under the rib and
/// its fillets, the rib's `18 x 40` above them.
#[test]
fn a_midsurface_of_a_rib_that_stops_short_saved_by_0_69_0_keeps_its_sheets() {
    let want = [18.0 * 40.0, 6000.0 - 7.0 * 40.0];
    let mut fresh = Session::default();
    filleted_rib_midsurface(&mut fresh, 40.0);
    near(&areas(&mut fresh), &[22.0 * 40.0, 6000.0], "built here");

    let mut s = opened("midsurface-filleted-rib-short-0.69.0.sc");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    rebuild(&mut s);
    near(&areas(&mut s), &want, "rebuilt");
}

/// Saved by 0.70.0 with an Offset by 5 of the plate's left sheet, of the rib's and of the plate's right
/// one, each Offset is still of its sheet, on the same side, once the design is built again and after the
/// rib is made 10 higher. The plate's halfway plane is z = 2 and the rib's x = 50.
#[test]
fn offsets_of_sheets_saved_by_0_70_0_stay_on_them() {
    // The rib's sheet runs from the fillets' top, z = 6, to its own.
    let want = |rib: f64| {
        [
            ("Left", [2790.0, 23.25, 30.0, 7.0]),
            ("Rib", [(rib - 2.0) * 60.0, 55.0, 30.0, 6.0 + (rib - 2.0) / 2.0]),
            ("Right", [2790.0, 76.75, 30.0, 7.0]),
        ]
    };
    let mut s = opened("midsurface-filleted-rib-offset-sheets-0.70.0.sc");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    rebuild(&mut s);
    check(&mut s, &want(20.0), "rebuilt");
    let rib = s.doc.features[1].id;
    run(&mut s, "timeline.edit", json!({"feature": rib, "set": {"height": 30}}));
    check(&mut s, &want(30.0), "with a higher rib");
}

/// Saved by 0.70.0: a 110 x 60 x 4 plate with a rib 3 thick at x = 35, a hole of radius 3 through it and
/// its roots rounded 2, and an Offset by 5 of the plate's right sheet (x from 38.5 to 110). The Offset stays
/// above the plate, z = 7.
#[test]
fn an_offset_beside_a_drilled_rib_saved_by_0_70_0_stays_on_its_side() {
    let mut s = opened("midsurface-drilled-rib-offset-0.70.0.sc");
    rebuild(&mut s);
    check(&mut s, &[("Off", [71.5 * 60.0, 74.25, 30.0, 7.0])], "rebuilt");
}

/// A 110 x 60 x 4 plate with ribs 3 thick and `h` high at x = 45 and 95 and a third across them at y = 30,
/// four of the eight roots of the first two rounded 1.
fn crossing_ribs(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(s, "solid.box", json!({"length": 110, "width": 60, "height": 4, "body_name": "B"}));
    for (corner, length, width) in [([43.5, 0.0, 4.0], 3, 60), ([93.5, 0.0, 4.0], 3, 60), ([0.0, 28.5, 4.0], 110, 3)] {
        let rib = json!({"corner": corner, "length": length, "width": width, "height": "h", "operation": "join", "targets": ["B"]});
        run(s, "solid.box", rib);
    }
    run(
        s,
        "solid.fillet",
        json!({"body": "B", "radius": 1, "edges": [[43.5, 46, 4], [93.5, 46, 4], [93.5, 14, 4], [43.5, 14, 4]], "tangent_chain": false}),
    );
    run(s, "surface.midsurface", json!({"body": "B", "body_name": "Mid", "max_thickness": 7}));
}

/// An Offset by 5 of one of the plate's sheets, in the corner of two of [`crossing_ribs`], stays on that
/// sheet when the ribs' height changes: saved by 0.70.0, of the sheet that ends where the
/// fillet starts, `42.5 x 30`; made now, of the one carried to the rib's middle, `45 x 30`.
#[test]
fn an_offset_between_crossing_ribs_stays_on_its_sheet_when_they_grow() {
    let mut saved = opened("midsurface-crossing-ribs-offset-0.70.0.sc");
    let mut fresh = Session::default();
    crossing_ribs(&mut fresh);
    run(&mut fresh, "surface.offset", json!({"faces": [[21.25, 15, 2]], "distance": 5, "body_name": "Off"}));
    let made = place(&mut fresh, "Off");
    assert!((made[0] - 45.0 * 30.0).abs() < 1e-6 && (made[1] - 22.5).abs() < 1e-6 && ((made[3] - 2.0).abs() - 5.0).abs() < 1e-6, "{made:?}");
    for h in [20, 22, 25, 30, 40] {
        for s in [&mut saved, &mut fresh] {
            run(s, "parameters.change", json!({"name": "h", "expression": format!("{h} mm")}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{h}: {:?}", s.model.results);
        }
        check(&mut saved, &[("Off", [42.5 * 30.0, 21.25, 15.0, 7.0])], &format!("saved, ribs {h} high"));
        check(&mut fresh, &[("Off", made)], &format!("made now, ribs {h} high"));
    }
}
