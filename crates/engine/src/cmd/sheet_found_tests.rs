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
    let both = format!("this fits 2 sheet metal bodies, {} and {}: ", bodies[0], bodies[1]);
    assert!(refused.contains(&both) && refused.ends_with("`body`"), "{id}: {refused}");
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

/// Two sheets side by side, each with an edge of its own where they touch: a point there lies on
/// both edges, and nothing in it says which sheet is meant.
#[test]
fn a_flange_picked_where_edges_of_two_sheets_coincide_asks_for_the_body() {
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

/// The two plates `Drawn`, 100 x 60, and `Beside`, from `x` on and made first where `beside_first`.
fn plates_in_a_row(x: f64, beside_first: bool) -> Session {
    let mut s = design();
    let drawn = |s: &mut Session| plate(s, "Drawn", 0.0, [0.0, 0.0], [100.0, 60.0]);
    if !beside_first {
        drawn(&mut s);
    }
    plate(&mut s, "Beside", 0.0, [x, 0.0], [x + 100.0, 60.0]);
    if beside_first {
        drawn(&mut s);
    }
    s
}

/// The features that bend a sheet along a line.
const ON_A_LINE: [(&str, &str); 2] = [("sheet.fold", "{}"), ("sheet.jog", r#"{"offset": 15}"#)];

/// `points` as a line to bend along, with `more` parameters.
fn along(points: [[f64; 3]; 2], more: &str) -> Value {
    let mut p: Value = serde_json::from_str(more).unwrap();
    p["points"] = json!(points);
    p
}

/// A line drawn along one sheet that ends at the edge it shares with the sheet beside it, or runs
/// on 5 mm over that one, bends the sheet it is drawn on, whichever was made first. 0.72.0 took the
/// older one.
#[test]
fn a_line_that_ends_at_or_just_over_the_next_sheet_bends_its_own() {
    for (id, more) in ON_A_LINE {
        for (x, end) in [(100.0, 100.0), (100.0, 105.0), (101.0, 105.0)] {
            for beside_first in [false, true] {
                let mut s = plates_in_a_row(x, beside_first);
                let line = along([[0.0, 30.0, 2.0], [end, 30.0, 2.0]], more);
                assert_eq!(changed(&mut s, id, line), json!(["Drawn"]), "{id}, plates from {x}, a line to {end}, {beside_first}");
            }
        }
    }
}

/// The same with the two sheets in different components: the active component's own is not bent for
/// the 5 mm of the line on it, whichever was made first.
#[test]
fn a_line_bends_its_own_sheet_beside_one_of_the_active_component() {
    for (id, more) in ON_A_LINE {
        for inner_first in [true, false] {
            for (active, ends, bent) in [("root", [0.0, 105.0], "Inside"), ("Inner", [95.0, 200.0], "Outside")] {
                let mut s = design();
                let outside = |s: &mut Session| plate(s, "Outside", 0.0, [100.0, 0.0], [200.0, 60.0]);
                if !inner_first {
                    outside(&mut s);
                }
                run(&mut s, "component.create", json!({"name": "Inner", "activate": true}));
                plate(&mut s, "Inside", 0.0, [0.0, 0.0], [100.0, 60.0]);
                run(&mut s, "component.activate", json!({"component": "root"}));
                if inner_first {
                    outside(&mut s);
                }
                run(&mut s, "component.activate", json!({"component": active}));
                let line = along(ends.map(|x| [x, 30.0, 2.0]), more);
                assert_eq!(changed(&mut s, id, line), json!([bent]), "{id}, {active} active, inner first: {inner_first}");
            }
        }
    }
}

/// A line on a sheet's top face, part of it under a smaller cover that rests there, bends the
/// sheet: the cover holds less than half of the line.
#[test]
fn a_line_that_runs_under_a_cover_bends_the_sheet_it_is_drawn_on() {
    for (id, more) in ON_A_LINE {
        let mut s = design();
        plate(&mut s, "Cover", 2.0, [30.0, 10.0], [70.0, 50.0]);
        plate(&mut s, "Drawn", 0.0, [0.0, 0.0], [100.0, 60.0]);
        assert_eq!(changed(&mut s, id, along([[0.0, 30.0, 2.0], [100.0, 30.0, 2.0]], more)), json!(["Drawn"]), "{id}");
    }
}

/// A line that lies on two sheets alike bends the one the fixed point is on, either of them, and
/// the feature names that body, for it keeps the side that stays and not the point.
#[test]
fn a_fixed_point_says_which_of_two_sheets_a_line_bends() {
    for (id, more) in ON_A_LINE {
        for (body, z) in [("Lower", 0.0), ("Upper", 4.0)] {
            let mut s = design();
            plate(&mut s, "Lower", 0.0, [0.0, 0.0], [100.0, 60.0]);
            plate(&mut s, "Upper", 2.0, [0.0, 0.0], [100.0, 60.0]);
            let mut line = along([[40.0, 0.0, 2.0], [40.0, 60.0, 2.0]], more);
            line["fixed"] = json!([20, 30, z]);
            assert_eq!(changed(&mut s, id, line), json!([body]), "{id}");
            let made = s.doc.features.last().unwrap().id;
            assert_eq!(names(&s.doc, made), json!(body), "{id}");
            assert!(evaluated(&s.doc).results.iter().all(|r| r.error.is_none()), "{id}: it builds again");
        }
        // One sheet alone under the line needs no name.
        let mut s = side_by_side();
        let mut line = along([[40.0, 0.0, 2.0], [40.0, 60.0, 2.0]], more);
        line["fixed"] = json!([20, 30, 2]);
        assert_eq!(changed(&mut s, id, line), json!(["Near"]), "{id}");
        assert_eq!(names(&s.doc, s.doc.features.last().unwrap().id), Value::Null, "{id}");
    }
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

/// An outline says which sheet it is drawn on across components too: `Near`, a sheet of the
/// active component itself, lies in the outline's plane, but `Far`, of a component inside it, is
/// the one with metal in the outline.
#[test]
fn a_perforations_outline_finds_the_sheet_of_another_component_it_is_drawn_on() {
    let mut s = design();
    run(&mut s, "component.create", json!({"name": "Inner", "activate": true}));
    plate(&mut s, "Far", 0.0, [150.0, 0.0], [250.0, 60.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    plate(&mut s, "Near", 0.0, [0.0, 0.0], [100.0, 60.0]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 2, "name": "Field"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [170, 10], "p1": [230, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    let field = json!({"diameter": 5, "pitch": 10, "margin": 2, "cut": "model", "sketch": "Field"});
    assert_eq!(changed(&mut s, "sheet.perforate", field), json!(["Far"]));
}

/// The design of `s` as a version before #24409 has it, with the feature `name` naming neither a
/// body nor its edges and taking its sheet by the sheets' order, and that feature.
fn by_order(s: &Session, name: &str) -> (solidcraft_doc::Document, u64) {
    let mut doc = (*s.doc).clone();
    let id = doc.find_feature(name).unwrap().id;
    let f = doc.feature_mut(id).unwrap();
    let mut kind = serde_json::to_value(&f.kind).unwrap();
    kind.as_object_mut().unwrap().remove("body");
    f.kind = serde_json::from_value(kind).unwrap();
    f.edge_names.clear();
    f.sheet_by_order = true;
    (doc, id)
}

/// `doc` evaluated.
fn evaluated(doc: &solidcraft_doc::Document) -> solidcraft_doc::Model {
    let mut model = solidcraft_doc::Model::default();
    model.evaluate(doc);
    model
}

/// The body the feature `id` of `doc` names.
fn names(doc: &solidcraft_doc::Document, id: u64) -> Value {
    serde_json::to_value(&doc.feature(id).unwrap().kind).unwrap()["body"].clone()
}

/// The versions before #24409 looked at the edges of every sheet's outline before those a cut
/// left inside a panel (#25042). `Plate`, with a wall along y = 100, is the older sheet, and a cut
/// in the flat across the wall's bend left it an edge from (150, 80) to (200, 80). `Plug` lies in
/// that corner, 1 mm off that edge. A saved flange picked on `Plug`'s edge took `Plug`, and stays
/// on it.
#[test]
fn a_saved_flange_beside_an_edge_a_cut_left_in_an_older_sheet_stays_on_its_own() {
    let mut s = design();
    plate(&mut s, "Plate", 0.0, [0.0, 0.0], [200.0, 100.0]);
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[100, 100, 2]], "height": 30}));
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "solid.box", json!({"corner": [150, 80, -1], "length": 51, "width": 80, "height": 4, "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    plate(&mut s, "Plug", 0.0, [152.0, 81.0], [198.0, 95.0]);
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[175, 81, 2]], "height": 15, "name": "Lip"}));
    let (doc, lip) = by_order(&s, "Lip");
    let model = evaluated(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let panels = |body: &str| model.state().surface_sheets.iter().find(|x| x.body == body).unwrap().sheet.panels.len();
    assert_eq!([panels("Plate"), panels("Plug")], [2, 2]);
    // `Plug`'s edge is the nearer, so the flange needs no body to stay there.
    let (kept, named) = doc.with_sheet_bodies(&model).unwrap();
    assert!(!named && !kept.feature(lip).unwrap().sheet_by_order);
    assert_eq!(names(&kept, lip), Value::Null);
}

/// A saved perforation that took the newest sheet, `Far`, is not tied to `Near` where `Far`
/// fails to build: it takes `Far` again once that is mended, and names it from then on.
#[test]
fn a_saved_feature_is_named_no_sheet_while_one_before_it_fails() {
    let mut s = side_by_side();
    run(&mut s, "sheet.perforate", json!({"diameter": 5, "pitch": 20, "margin": 10, "cut": "model", "body": "Far", "name": "Holes"}));
    let (doc, holes) = by_order(&s, "Holes");
    let mut broken = doc.clone();
    let far = s.model.state().body("Far").unwrap().feature;
    let plate = broken.feature_mut(far).unwrap();
    let mut kind = serde_json::to_value(&plate.kind).unwrap();
    kind["sketch"] = json!(9999);
    plate.kind = serde_json::from_value(kind).unwrap();
    let model = evaluated(&broken);
    assert!(model.results.iter().any(|r| r.id == far && r.error.is_some()), "{:?}", model.results);
    assert!(broken.with_sheet_bodies(&model).is_none());
    let (kept, named) = doc.with_sheet_bodies(&evaluated(&doc)).unwrap();
    assert!(named && !kept.feature(holes).unwrap().sheet_by_order);
    assert_eq!(names(&kept, holes), json!("Far"));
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
