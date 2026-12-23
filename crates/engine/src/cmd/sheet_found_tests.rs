//! The sheet that a feature naming no body works on (#24409): the one its pick lies on, or lies
//! nearest to. It is never a matter of the order the sheets were made in: where two fit, the
//! feature is refused, and asks for the body.

use super::*;

/// A sheet `name`, 2 mm thick, from `p0` to `p1` and from `z` up.
fn plate(s: &mut Session, name: &str, z: f64, p0: [f64; 2], p1: [f64; 2]) {
    let sketch = format!("{name}Sketch");
    run(s, "sketch.create", json!({"plane": "XY", "offset": z, "name": sketch}));
    run(s, "sketch.rectangle.two_point", json!({"p0": p0, "p1": p1}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": sketch, "body_name": name}));
}

/// A design with a 2 mm rule bent to a 2 mm radius.
fn design() -> Session {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Two", "thickness": 2, "bend_radius": 2, "k_factor": 0.44, "active": true}));
    s
}

/// Two 100 x 60 plates side by side, 50 apart: `Near`, then `Far`.
fn side_by_side() -> Session {
    let mut s = design();
    plate(&mut s, "Near", 0.0, [0.0, 0.0], [100.0, 60.0]);
    plate(&mut s, "Far", 0.0, [150.0, 0.0], [250.0, 60.0]);
    s
}

/// The bodies a command changed.
fn changed(s: &mut Session, id: &str, p: Value) -> Value {
    run(s, id, p)["changed_bodies"].clone()
}

/// `id` with `p` is refused, naming both `bodies` and asking for the `body`, and leaves no feature;
/// with the first named it works, and changes that one alone.
fn refused_until_named(s: &mut Session, id: &str, p: Value, bodies: [&str; 2]) {
    let before = s.doc.features.len();
    let refused = s.execute(id, &p).unwrap_err().to_string();
    let both = format!("this fits 2 sheet metal bodies, {} and {}: pick one as its `body`", bodies[0], bodies[1]);
    assert!(refused.contains(&both), "{id}: {refused}");
    assert_eq!(s.doc.features.len(), before, "{id}: the refused feature is not kept");
    let mut named = p;
    named["body"] = json!(bodies[0]);
    assert_eq!(changed(s, id, named), json!([bodies[0]]), "{id}");
}

/// #24409: a tray `Bot` (a 100 x 40 plate with a 20 mm flange) under a lid `Top`, 2 mm over the
/// flange's end. The middle of the lid's lower long edge, (0, 22, 22), lies on `Top`, and 2.83 mm
/// from the outer edge of `Bot`'s flange's end, at (0, 20, 20): within reach of it (twice the 2 mm
/// thickness), and `Bot` is the older sheet. A flange and a hem picked there go on `Top`.
#[test]
fn a_flange_and_a_hem_go_on_the_sheet_their_edge_is_on() {
    for (id, p) in
        [("sheet.flange", json!({"type": "edge", "edges": [[0, 22, 22]], "height": 10})), ("sheet.hem", json!({"edges": [[0, 22, 22]], "length": 8}))]
    {
        let mut s = design();
        plate(&mut s, "Bot", 0.0, [-50.0, -20.0], [50.0, 20.0]);
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[0, 20, 2]], "height": 20, "body": "Bot"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 24, "name": "Lid"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-48, -22], "p1": [48, 22]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Lid", "flip": true, "body_name": "Top"}));
        let top = s.model.state().body("Top").unwrap().feature;
        assert_eq!(changed(&mut s, id, p), json!(["Top"]), "{id}");
        let names = &s.doc.features.last().unwrap().edge_names;
        assert!(names.first().is_some_and(|n| n.starts_with(&format!("F{top}:"))), "{id}: the edge is `Top`'s: {names:?}");
    }
}

/// An edge two sheets share is on both, whichever was made first.
#[test]
fn a_flange_on_an_edge_two_sheets_share_asks_for_the_body() {
    let mut s = design();
    plate(&mut s, "Near", 0.0, [0.0, 0.0], [100.0, 60.0]);
    plate(&mut s, "Beside", 0.0, [100.0, 0.0], [200.0, 60.0]);
    refused_until_named(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[100, 30, 2]], "height": 10}), ["Near", "Beside"]);
}

/// A line between two stacked sheets lies on a face of each.
#[test]
fn a_fold_on_a_line_between_two_sheets_asks_for_the_body() {
    let mut s = design();
    plate(&mut s, "Lower", 0.0, [0.0, 0.0], [100.0, 60.0]);
    plate(&mut s, "Upper", 2.0, [0.0, 0.0], [100.0, 60.0]);
    refused_until_named(&mut s, "sheet.fold", json!({"points": [[40, 0, 2], [40, 60, 2]]}), ["Lower", "Upper"]);
}

/// A perforation and an unfold with nothing picked fit every sheet: they took the newest and the
/// last. An unfold still needs no body where one sheet alone isn't flat yet, nor a refold where one
/// alone is.
#[test]
fn a_perforation_and_an_unfold_ask_for_the_body_where_two_sheets_fit() {
    let mut s = side_by_side();
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 60, 2]], "height": 10}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[200, 60, 2]], "height": 10}));
    refused_until_named(&mut s, "sheet.perforate", json!({"diameter": 5, "pitch": 20, "margin": 10, "cut": "model"}), ["Near", "Far"]);
    refused_until_named(&mut s, "sheet.unfold", json!({}), ["Near", "Far"]);
    assert_eq!(changed(&mut s, "sheet.unfold", json!({})), json!(["Far"]));
    refused_until_named(&mut s, "sheet.refold", json!({}), ["Near", "Far"]);
    assert_eq!(changed(&mut s, "sheet.refold", json!({})), json!(["Far"]));
}

/// An outline drawn on a sheet's face, and a fixed point on it, say which sheet: `Near`, though
/// `Far` is the newer one and lies in the same plane.
#[test]
fn a_perforations_outline_and_an_unfolds_fixed_point_find_their_sheet() {
    let mut s = side_by_side();
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 60, 2]], "height": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2, "name": "Field"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 10], "p1": [80, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    let field = json!({"diameter": 5, "pitch": 10, "margin": 2, "cut": "model", "sketch": "Field"});
    assert_eq!(changed(&mut s, "sheet.perforate", field), json!(["Near"]));
    assert_eq!(changed(&mut s, "sheet.unfold", json!({"fixed": [50, 30, 2]})), json!(["Near"]));
}

/// A design saved by 0.69.1: a plate `Near`, then a plate `Far` with a flange, a perforation cut
/// into the solid and an unfold, none of which names a body. The perforation took the newest
/// sheet and the unfold the last, `Far` both times. It opens the same, whether its saved model
/// holds or it is evaluated again, and the two features name `Far` from then on; the flange's edge
/// finds its sheet by itself.
#[test]
fn a_design_saved_by_0_69_1_names_the_sheets_its_features_took() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("no-body-named.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/sheet-no-body-named-0.69.1.sc")).unwrap();
    for file in [path.clone(), crate::tests::retagged(&path, dir.path())] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{file:?}: {said:?}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let body = |name: &str| serde_json::to_value(&s.doc.find_feature(name).unwrap().kind).unwrap()["body"].clone();
        assert_eq!([body("EdgeFlange1"), body("Perforate1"), body("Unfold1")], [Value::Null, json!("Far"), json!("Far")]);
        assert!(s.doc.features.iter().all(|f| !f.sheet_by_order));
        // `Near` is whole. `Far` is its 100 x 60 plate and the flange's flat: 16 mm of flange past
        // the bend (20 less the radius and the thickness), and the bend's π/2 (2 + 0.44 · 2) at
        // the neutral line, all 2 mm thick, less its holes.
        let volumes = |s: &Session| ["Near", "Far"].map(|n| solidcraft_kernel::measure_mass(&s.model.state().body(n).unwrap().body).unwrap().volume);
        let [near, far] = volumes(&s);
        assert!(rel(near, 100.0 * 60.0 * 2.0) < 1e-9, "{near}");
        let st = s.model.state();
        let sheet = |n: &str| st.surface_sheets.iter().find(|x| x.body == n).unwrap();
        assert!(sheet("Near").perforations.is_empty() && !sheet("Near").unfolded);
        assert!(sheet("Far").perforations.len() == 1 && sheet("Far").unfolded);
        assert!(far < 100.0 * (60.0 + 16.0 + PI / 2.0 * 2.88) * 2.0, "{far}: `Far` holds the holes");
    }
}
