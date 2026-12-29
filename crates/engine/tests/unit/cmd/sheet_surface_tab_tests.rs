//! Tab on a sheet made from surfaces (#8325, #6748): a closed sketch on a flat panel's face adds
//! its region to that panel, through the thickness. These are the cases of the flat-first Tab
//! (#8326), the spec for the rebuild.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn flat(s: &mut Session) -> Value {
    run(s, "sheet.flat_pattern", json!({}))
}

fn bbox(s: &mut Session) -> Value {
    run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone()
}

fn contains(s: &Session, p: [f64; 3]) -> bool {
    s.model
        .state()
        .bodies
        .first()
        .is_some_and(|b| b.body.classify_point(cad_values::Vec3::new(p[0], p[1], p[2])).ok() == Some(solidcraft_kernel::PointClass::Inside))
}

/// A rectangle sketch named `name` on the face at `face`, from the corners `a` to `b` (on that
/// face, the body's coordinates).
fn face_rectangle(s: &mut Session, name: &str, face: [f64; 3], a: [f64; 3], b: [f64; 3]) {
    run(s, "sketch.create", json!({"plane": {"face": face}, "name": name}));
    let plane = s.model.state().sketches.last().map(|ss| ss.plane).unwrap_or_else(|| panic!("no sketch"));
    let local = |p: [f64; 3]| plane.to_local(cad_values::Vec3::new(p[0], p[1], p[2]));
    let (p0, p1) = (local(a), local(b));
    run(s, "sketch.rectangle.two_point", json!({"p0": [p0.x, p0.y], "p1": [p1.x, p1.y]}));
    run(s, "sketch.finish", json!({}));
}

/// The issue's example: a 2 mm rule, a 100 x 60 base on XY (its top face z = 2), and a 40 x 40
/// profile on its top face over the y = 60 edge by 10 mm (sketch `Ear`).
fn tab_sketch(s: &mut Session) {
    run(s, "sheet.manage_rules", json!({"name": "S2", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": "0.4", "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Base"}));
    face_rectangle(s, "Ear", [50.0, 30.0, 2.0], [30.0, 50.0, 2.0], [70.0, 90.0, 2.0]);
}

fn refused(s: &mut Session, p: Value, want: &str) {
    let before = s.doc.to_json();
    let e = s.execute("sheet.tab", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{p}: not refused"));
    assert!(e.contains(want), "{p}: {e}");
    assert_eq!(s.doc.to_json(), before, "{p}: a refused tab leaves the design as it was");
}

#[test]
fn a_tab_joins_the_sheet_and_unfolds_with_it() {
    let mut s = crate::session();
    tab_sketch(&mut s);
    // Flange on that sketch still makes a sheet of its own.
    let mut flange = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap_or_else(|e| panic!("{e}")));
    flange.refresh();
    assert_eq!(run(&mut flange, "sheet.flange", json!({"sketch": "Ear"}))["created_bodies"], json!(["Body2"]));
    // Tab: the 40 x 30 past the edge joins the same body.
    let r = run(&mut s, "sheet.tab", json!({"sketch": "Ear"}));
    assert_eq!((r["created_bodies"].clone(), r["changed_bodies"].clone()), (json!([]), json!(["Body1"])));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(&mut s) - 7200.0 * 2.0).abs() < 1e-6, "{}", volume(&mut s));
    let f = flat(&mut s);
    assert_eq!(f["flat_size_mm"], json!([100.0, 90.0, 2.0]));
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "one piece");
    assert_eq!(f["outline"][0].as_array().map(Vec::len), Some(8), "{}", f["outline"]);
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert_eq!(solidcraft_io::read_dxf(&dxf).map(|g| g.len()).ok(), Some(8));
    // The tab's far edge takes a flange; the sheet still unfolds in one piece.
    run(&mut s, "sheet.flange", json!({"edges": [[50, 90, 2]], "height": 15}));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(1));
    let with_flange = volume(&mut s);
    // Undo, redo and reopening keep it.
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - 14400.0).abs() < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap_or_else(|e| panic!("{e}")));
    reopened.refresh();
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{:?}", reopened.model.results);
    assert!((volume(&mut reopened) - with_flange).abs() < 1e-6);
}

#[test]
fn a_tab_on_a_folded_wall_and_tabs_that_are_refused() {
    let mut s = crate::session();
    tab_sketch(&mut s);
    // The base sketch lies on the bottom face: its profile is the base already.
    refused(&mut s, json!({"sketch": "Base"}), solidcraft_doc::sheet::TAB_ADDS_NOTHING);
    // A 20 mm wall up from the y = 0 edge.
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 2]], "height": 20}));
    let before = volume(&mut s);
    let b = bbox(&mut s);
    let (y0, top) = (b["min"][1].as_f64().unwrap_or(f64::NAN), b["max"][2].as_f64().unwrap_or(f64::NAN));
    // A 20 x 10 lug on the wall's outer face over its top edge.
    face_rectangle(&mut s, "Lug", [50.0, y0, top - 8.0], [40.0, y0, top - 5.0], [60.0, y0, top + 10.0]);
    let r = run(&mut s, "sheet.tab", json!({"sketch": "Lug"}));
    assert_eq!(r["changed_bodies"], json!(["Body1"]));
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(&mut s) - before - 200.0 * 2.0).abs() < 1e-3, "{}", volume(&mut s) - before);
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(1));
    // Folded, the lug stands above the wall.
    assert!(contains(&s, [50.0, y0 + 1.0, top + 9.0]));
    // Refused: apart from the face's outline, into a bend, off the sheet, adding nothing.
    face_rectangle(&mut s, "Apart", [50.0, 30.0, 2.0], [30.0, 70.0, 2.0], [70.0, 90.0, 2.0]);
    refused(&mut s, json!({"sketch": "Apart"}), solidcraft_doc::sheet::TAB_APART);
    face_rectangle(&mut s, "Bend", [50.0, 30.0, 2.0], [30.0, -2.0, 2.0], [70.0, 10.0, 2.0]);
    refused(&mut s, json!({"sketch": "Bend"}), solidcraft_doc::sheet::TAB_IN_BEND);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Above"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 50], "p1": [70, 90]}));
    run(&mut s, "sketch.finish", json!({}));
    refused(&mut s, json!({"sketch": "Above"}), solidcraft_doc::sheet::TAB_OFF_SHEET);
    refused(&mut s, json!({"sketch": "Apart", "body": "Nope"}), "not a sheet metal body");
    run(&mut s, "sheet.unfold", json!({}));
    refused(&mut s, json!({"sketch": "Ear"}), "refold the sheet");
}

/// Which panel a tab joins is never a matter of the panels' or sheets' order (#6748): two plates
/// side by side in one plane, 10 mm apart, and a profile over the gap touching both is refused,
/// with the design as it was; one touching only the second joins the second.
#[test]
fn a_tab_two_sheets_would_take_is_refused() {
    let mut s = crate::session();
    run(&mut s, "sheet.manage_rules", json!({"name": "S2", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": "0.4", "active": true}));
    for (name, x0) in [("A", 0.0), ("B", 110.0)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [x0, 0.0], "p1": [x0 + 100.0, 60.0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": name}));
    }
    assert_eq!(s.model.state().bodies.len(), 2);
    let before = volume(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Both"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [95, 20], "p1": [115, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    refused(&mut s, json!({"sketch": "Both"}), solidcraft_doc::sheet::TAB_SEVERAL);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "One"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, 20], "p1": [230, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "sheet.tab", json!({"sketch": "One"}));
    assert_eq!(r["changed_bodies"], json!(["Body2"]));
    assert!((volume(&mut s) - before - 20.0 * 20.0 * 2.0).abs() < 1e-6, "{}", volume(&mut s) - before);
}

#[test]
fn hostile_tab_params_never_panic() {
    let mut s = crate::session();
    tab_sketch(&mut s);
    for p in [
        json!({"sketch": null}),
        json!({"sketch": 1e308}),
        json!({"sketch": -1}),
        json!({"sketch": [1, 2]}),
        json!({"sketch": "Ear", "profiles": "bogus"}),
        json!({"sketch": "Ear", "profiles": [99]}),
        json!({"sketch": "Ear", "profiles": [{"point": [1e308, -1e308]}]}),
        json!({"sketch": "Ear", "body": 5}),
        json!({"sketch": "Ear", "body": ""}),
        json!({"sketch": "Ear", "name": "x".repeat(10_000)}),
        json!({"sketch": "Ear", "participants": ["*"]}),
        json!([1, 2, 3]),
        json!("tab"),
    ] {
        // A refusal is fine; a panic the session caught (an internal error) is not.
        if let Err(crate::EngineError::Internal(_, msg)) = s.execute("sheet.tab", &p) {
            panic!("sheet.tab {p} panicked: {msg}");
        }
    }
}

/// Issue #22259's part: the 2 mm rule (R 2, K 0.4), a 100 x 60 base, a 90 degree flange 20 high
/// on its y = 60 edge, and, where `cut`, a box cut [40, 55, -1] 20 x 6 x 7 that takes the whole
/// bend over x 40..60 with the base's last millimetre and the flange's first 2 mm. Volume:
/// 11200 + 100 x 3 pi + 3200 = 15342.478, less 40 + 60 pi + 80 for the cut = 15033.982.
fn gap_part(s: &mut Session, cut: bool) {
    run(s, "sheet.manage_rules", json!({"name": "S2", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": "0.4", "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Base"}));
    run(s, "sheet.flange", json!({"edges": [[50, 60, 2]], "height": 20, "angle": "90 deg"}));
    if cut {
        run(s, "solid.box", json!({"corner": [40, 55, -1], "length": 20, "width": 6, "height": 7, "operation": "cut"}));
    }
}

/// A rectangle sketch `name` on the base's top face (z = 2), from `a` to `b`.
fn top_rectangle(s: &mut Session, name: &str, a: [f64; 2], b: [f64; 2]) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
    run(s, "sketch.rectangle.two_point", json!({"p0": a, "p1": b}));
    run(s, "sketch.finish", json!({}));
}

/// A tab in the gap where a cut took the bend away (#22259) fills what the cut took there, as a
/// tab fills a hole cut inside its panel: what it gives back of the bend rides flat with the
/// base. The flange's inner face is y = 58, the bend's tangent line on the base y = 56, and its
/// allowance pi / 2 x (2 + 0.4 x 2) = 4.398, so the flat is 56 + 4.398 + 16 = 76.398 long.
#[test]
fn a_tab_fills_the_gap_a_cut_took_out_of_a_bend() {
    let mut s = crate::session();
    gap_part(&mut s, true);
    let cut = volume(&mut s);
    assert!((cut - 15033.982).abs() < 1e-3, "{cut}");
    // To the flange's inner face and beyond it, short of where the bend's far side began:
    // 10 x 1 of the base and 10 x 3 of the bend, flat, through 2 mm.
    top_rectangle(&mut s, "Gap", [45.0, 50.0], [55.0, 59.0]);
    let r = run(&mut s, "sheet.tab", json!({"sketch": "Gap"}));
    assert_eq!(r["changed_bodies"], json!(["Body1"]));
    assert_eq!(s.model.state().bodies.len(), 1);
    let with = volume(&mut s);
    assert!((with - cut - 80.0).abs() < 1e-3, "{}", with - cut);
    let f = flat(&mut s);
    assert_eq!(f["outline"].as_array().map(Vec::len), Some(1), "one piece: {}", f["outline"]);
    let size = f["flat_size_mm"].as_array().cloned().unwrap_or_default();
    let size: Vec<f64> = size.iter().filter_map(Value::as_f64).collect();
    assert!(size.len() == 3 && (size[0] - 100.0).abs() < 1e-6 && (size[1] - 76.398).abs() < 1e-3, "{size:?}");
    // Folded, it lies flat with the base: in the wall's thickness, not standing up with it.
    assert!(contains(&s, [50.0, 58.5, 1.0]));
    assert!(!contains(&s, [50.0, 59.5, 1.0]));
    // Undo, redo and reopening keep it.
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - cut).abs() < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    assert!((volume(&mut s) - with).abs() < 1e-6);
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap_or_else(|e| panic!("{e}")));
    reopened.refresh();
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{:?}", reopened.model.results);
    assert!((volume(&mut reopened) - with).abs() < 1e-6);

    // Clear of the bend that is left, up to the flange's inner face: 16 x 1 and 16 x 2.
    let mut s = crate::session();
    gap_part(&mut s, true);
    top_rectangle(&mut s, "Short", [42.0, 55.0], [58.0, 58.0]);
    run(&mut s, "sheet.tab", json!({"sketch": "Short"}));
    assert!((volume(&mut s) - cut - 96.0).abs() < 1e-3, "{}", volume(&mut s) - cut);
}

/// What a tab in that gap cannot fill yet is refused, the design as it was (#22259): past the
/// bend's far side, where the flat would join the flange; touching the bend that is left, which
/// would bend with it; on into the flange; and apart from the base. With no cut, the bend is
/// whole, and the same tab reaches into it.
#[test]
fn tabs_a_cut_bend_cannot_take_are_refused() {
    let mut s = crate::session();
    gap_part(&mut s, true);
    for (name, a, b, want) in [
        ("Far", [45.0, 55.0], [55.0, 62.0], solidcraft_doc::sheet::TAB_PAST_BEND),
        ("Wide", [40.0, 55.0], [60.0, 57.5], solidcraft_doc::sheet::TAB_IN_BEND),
        ("Long", [45.0, 50.0], [55.0, 70.0], solidcraft_doc::sheet::TAB_PAST_BEND),
        ("Apart", [45.0, 57.0], [55.0, 58.0], solidcraft_doc::sheet::TAB_APART),
    ] {
        top_rectangle(&mut s, name, a, b);
        refused(&mut s, json!({"sketch": name}), want);
    }
    let mut s = crate::session();
    gap_part(&mut s, false);
    top_rectangle(&mut s, "Gap", [45.0, 50.0], [55.0, 59.0]);
    refused(&mut s, json!({"sketch": "Gap"}), solidcraft_doc::sheet::TAB_IN_BEND);
}

/// Where the bend of [`gap_part`]'s flange ends on the flange's side in the flat: its tangent line
/// on the base, y = 56, and its allowance, pi / 2 x (2 + 0.4 x 2).
const GAP_FAR: f64 = 56.0 + std::f64::consts::FRAC_PI_2 * 2.8;

/// A cut made in the flat: the sheet unfolded, a box through it from `a` to `b` (the flat's
/// coordinates, the base's own), and refolded.
fn flat_cut(s: &mut Session, a: [f64; 2], b: [f64; 2]) {
    run(s, "sheet.unfold", json!({}));
    run(s, "solid.box", json!({"corner": [a[0], a[1], -1], "length": b[0] - a[0], "width": b[1] - a[1], "height": 4, "operation": "cut"}));
    run(s, "sheet.refold", json!({}));
}

/// A closed polygon sketch `name` on the base's top face (z = 2), through `points`.
fn top_polygon(s: &mut Session, name: &str, points: &[[f64; 2]]) {
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
    let mut closed = points.to_vec();
    closed.extend(points.first().copied());
    run(s, "sketch.line", json!({"points": closed}));
    run(s, "sketch.finish", json!({}));
}

/// A gap tab may end past the flange's outer face (y = 60), where the base's own trim ends, as
/// long as it ends short of the bend's far side (#22259): what it gives back there is the bend's,
/// riding flat with the base, not the base's outline as well. 10 x 1 of the base and 10 x 4.2 of
/// the bend, through 2 mm: +104.
#[test]
fn a_gap_tab_may_end_past_the_flanges_outer_face() {
    let mut s = crate::session();
    gap_part(&mut s, true);
    let cut = volume(&mut s);
    top_rectangle(&mut s, "Gap", [45.0, 50.0], [55.0, 60.2]);
    run(&mut s, "sheet.tab", json!({"sketch": "Gap"}));
    assert!((volume(&mut s) - cut - 104.0).abs() < 1e-3, "{}", volume(&mut s) - cut);
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(1));
    // Flat with the base, 0.1 mm past the flange's outer face, under where the cut stopped it.
    assert!(contains(&s, [50.0, 60.1, 1.0]));
    assert!(!contains(&s, [50.0, 60.1, 3.0]));
}

/// What a tab leaves of a cut it fills stays cut, however small (#22259): here a 0.05 x 0.1
/// corner of the cut that the tab's outline goes round. The tab gives back 0.05 x 0.4 and
/// 4.95 x 0.5 of the base, and 10 x 4 of base and bend: 42.495 mm2, through 2 mm.
#[test]
fn a_tab_leaves_what_it_does_not_cover_of_a_cut_however_small() {
    let mut s = crate::session();
    gap_part(&mut s, true);
    let cut = volume(&mut s);
    let lobe = [[40.0, 55.1], [40.05, 55.1], [40.05, 50.0], [55.0, 50.0], [55.0, 59.0], [45.0, 59.0], [45.0, 55.5], [40.0, 55.5]];
    top_polygon(&mut s, "Round", &lobe);
    run(&mut s, "sheet.tab", json!({"sketch": "Round"}));
    assert!((volume(&mut s) - cut - 84.99).abs() < 1e-3, "{}", volume(&mut s) - cut);
    assert!(!contains(&s, [40.025, 55.05, 1.0]));
    assert!(contains(&s, [40.025, 55.3, 1.0]));
}

/// A gap tab that ends on the bend's far side, or that runs past it where the cut stopped there,
/// is refused as running past the bend (#22259), not as reaching into it.
#[test]
fn a_gap_tab_to_the_bends_far_side_is_refused_as_past_it() {
    let mut s = crate::session();
    gap_part(&mut s, true);
    top_rectangle(&mut s, "OnFar", [45.0, 50.0], [55.0, GAP_FAR]);
    refused(&mut s, json!({"sketch": "OnFar"}), solidcraft_doc::sheet::TAB_PAST_BEND);
    // A cut in the flat that takes the bend over x 40..60 and stops at its far side.
    let mut s = crate::session();
    gap_part(&mut s, false);
    flat_cut(&mut s, [40.0, 55.0], [60.0, GAP_FAR]);
    top_rectangle(&mut s, "Into", [45.0, 50.0], [55.0, 65.0]);
    refused(&mut s, json!({"sketch": "Into"}), solidcraft_doc::sheet::TAB_PAST_BEND);
}

/// A tab over a cut across the bend at its end (#22259). Stopping short of the bend that is left,
/// it fills the cut under it: past the base's side it adds 10 x 7.5, less the bend relief that
/// opens there (the rule's: 2 wide, from 1 inside the tangent line y = 56), 75 - 2 x 2.5 = 70
/// mm2, and 10 x 2.5 of the cut, through 2 mm. Running on to the bend that is left (x = 20), what
/// it would give back joins that bend and would bend with it: refused, the design as it was.
/// Before tabs filled such cuts, that tab built (+140) with the part of it inside the base's
/// outline missing, without saying so.
#[test]
fn a_tab_over_a_cut_at_a_bends_end_fills_it_or_is_refused() {
    let mut s = crate::session();
    gap_part(&mut s, false);
    flat_cut(&mut s, [-1.0, 55.0], [20.0, GAP_FAR + 2.0]);
    let cut = volume(&mut s);
    top_rectangle(&mut s, "Side", [-10.0, 50.0], [10.0, 57.5]);
    run(&mut s, "sheet.tab", json!({"sketch": "Side"}));
    assert!((volume(&mut s) - cut - 2.0 * (70.0 + 25.0)).abs() < 1e-3, "{}", volume(&mut s) - cut);
    assert!(contains(&s, [-5.0, 52.0, 1.0]));
    assert!(contains(&s, [5.0, 55.5, 1.0]));

    let mut s = crate::session();
    gap_part(&mut s, false);
    flat_cut(&mut s, [-1.0, 55.0], [20.0, GAP_FAR + 2.0]);
    top_rectangle(&mut s, "Long", [-10.0, 50.0], [20.0, 57.5]);
    refused(&mut s, json!({"sketch": "Long"}), solidcraft_doc::sheet::TAB_IN_BEND);
}

/// A tab in the gap that touches the bend that is left is refused (#22259), also when it runs
/// off the base as well, where it adds material whatever the cut does: it is not built with its
/// part in the gap missing. The design is as it was.
#[test]
fn a_gap_tab_that_cannot_fill_the_cut_is_refused_though_it_runs_off_the_base() {
    let mut s = crate::session();
    gap_part(&mut s, true);
    top_rectangle(&mut s, "Down", [45.0, -10.0], [60.0, 57.5]);
    refused(&mut s, json!({"sketch": "Down"}), solidcraft_doc::sheet::TAB_IN_BEND);
}

/// A gap tab that ends on the bend's far side is refused as running past the bend (#22259), also
/// where the cut and the tab run on past the bend's end (x = 0): the cut keeps only what it takes
/// of the sheet, so what the tab gives back runs along the far side from the bend's end. The same
/// tab from the base's side is refused the same way.
#[test]
fn a_gap_tab_to_the_far_side_past_the_bends_end_is_refused_as_past_it() {
    for (name, from) in [("Side", 0.0), ("Past", -10.0)] {
        let mut s = crate::session();
        gap_part(&mut s, false);
        flat_cut(&mut s, [-1.0, 55.0], [20.0, GAP_FAR]);
        top_rectangle(&mut s, name, [from, 50.0], [10.0, GAP_FAR]);
        refused(&mut s, json!({"sketch": name}), solidcraft_doc::sheet::TAB_PAST_BEND);
    }
}

/// A rectangle sketch named `name` on the plane x = 100 (y and z its axes), from y0 to y1 and z0
/// to z1.
fn end_rectangle(s: &mut Session, name: &str, (y0, y1): (f64, f64), (z0, z1): (f64, f64)) {
    run(s, "sketch.create", json!({"plane": {"origin": [100, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": name}));
    run(s, "sketch.line", json!({"points": [[y0, z0], [y1, z0], [y1, z1], [y0, z1]], "closed": true}));
    run(s, "sketch.finish", json!({}));
}

/// Issue #23742's part: a 1.6 mm rule (R 1, K 0.48), a 110 x 60 plate with a 10 x 50 notch out
/// of its x = 110 end, a 40 mm wall on its y = 0 edge, a 40 mm panel at 45 degrees on the wall's
/// top leaning in over the plate, and a 30 mm end wall on the notch's x = 100 edge, under the
/// slanted panel. A tab on the end wall's face up past its top, at y 15..28, stays under the
/// slanted panel's metal, whose inner face is at z 52.737 over y = 15: it builds up to z 52.7,
/// though the slanted panel's box holds it; past the metal, at 52.8, it is refused.
#[test]
fn a_tab_under_a_slanted_panel_builds_and_one_into_its_metal_is_refused() {
    let mut s = crate::session();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "1.6 mm", "bend_radius": "1 mm", "k_factor": 0.48, "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [110, 0], [110, 10], [100, 10], [100, 60], [0, 60]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 0]], "height": "40 mm", "angle": "90 deg", "position": "inside", "flip": true}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0.8, 40]], "height": "40 mm", "angle": "45 deg", "position": "inside"}));
    run(&mut s, "sheet.flange", json!({"edges": [[100, 35, 0]], "height": "30 mm", "angle": "90 deg", "position": "inside", "flip": true}));
    let before = volume(&mut s);
    end_rectangle(&mut s, "Into", (15.0, 28.0), (25.0, 52.8));
    refused(&mut s, json!({"sketch": "Into"}), solidcraft_doc::sheet::TAB_OVERLAPS);
    end_rectangle(&mut s, "Under", (15.0, 28.0), (25.0, 52.7));
    let r = run(&mut s, "sheet.tab", json!({"sketch": "Under"}));
    assert_eq!(r["changed_bodies"], json!(["Body1"]));
    assert!((volume(&mut s) - before - 13.0 * 22.7 * 1.6).abs() < 1e-3, "{}", volume(&mut s) - before);
    assert!(contains(&s, [99.2, 20.0, 52.0]));
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(1));
}

/// Issue #24365's part: a 1.6 mm rule (R 1, K 0.48), a 101 x 60 plate with a 1 x 40 notch out of
/// its x = 101 end, a 40 mm wall on its y = 0 edge bent at R 10 (its inner face a quarter circle
/// of R 10 about y = z = 11.6), and a 30 mm end wall on the notch's x = 100 edge. A tab on the end
/// wall's face, widening it to y 5 into the hollow inside the R 10 bend, has its corner (5, 5)
/// 0.67 clear of the bend's metal: it builds, though the bend zone's box holds it. From (4, 4),
/// 0.75 into the metal, it is refused.
#[test]
fn a_tab_in_the_hollow_of_a_bend_builds_and_one_into_its_metal_is_refused() {
    let mut s = crate::session();
    run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": "1.6 mm", "bend_radius": "1 mm", "k_factor": 0.48, "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [101, 0], [101, 20], [100, 20], [100, 60], [0, 60]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(
        &mut s,
        "sheet.flange",
        json!({"edges": [[50, 0, 0]], "height": "40 mm", "angle": "90 deg", "radius": "10 mm", "position": "inside", "flip": true}),
    );
    run(&mut s, "sheet.flange", json!({"edges": [[100, 40, 0]], "height": "30 mm", "angle": "90 deg", "position": "inside", "flip": true}));
    let before = volume(&mut s);
    end_rectangle(&mut s, "Into", (4.0, 25.0), (4.0, 25.0));
    refused(&mut s, json!({"sketch": "Into"}), solidcraft_doc::sheet::TAB_OVERLAPS);
    end_rectangle(&mut s, "Hollow", (5.0, 25.0), (5.0, 25.0));
    let r = run(&mut s, "sheet.tab", json!({"sketch": "Hollow"}));
    assert_eq!(r["changed_bodies"], json!(["Body1"]));
    assert!((volume(&mut s) - before - 15.0 * 20.0 * 1.6).abs() < 1e-3, "{}", volume(&mut s) - before);
    assert!(contains(&s, [99.2, 5.5, 5.5]));
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(1));
}

/// Regression for #34870: a 45-degree edge flange and a 90-degree edge flange meet at a closed
/// corner (`JointKind::Rip`). A tab on the flat of the 45-degree flange (20 mm clear of its bend)
/// carrying the flange out to x = 0 across the closed-corner rip edge must build instead of being
/// refused as reaching into a bend (`TAB_IN_BEND`), while a tab that extends into the 90-degree
/// flange's metal must still be refused as overlapping (`TAB_OVERLAPS`).
#[test]
fn a_tab_extending_a_flange_across_a_closed_corner_rip_builds() {
    let mut s = crate::session();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "S25", "thickness": "2.5 mm", "bend_radius": "2.5 mm", "k_factor": 0.44, "gap": "0.2 mm", "corner_relief_shape": "round", "corner_relief": "8 mm", "active": true}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [200, 100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "flip": true}));
    run(
        &mut s,
        "sheet.flange",
        json!({"type": "edge", "edges": [[100, 0, 0]], "height": "42.43 mm", "angle": "45 deg", "position": "inside", "flip": true, "name": "Diagonal"}),
    );
    run(
        &mut s,
        "sheet.flange",
        json!({"type": "edge", "edges": [[0, 50, 0]], "height": "30 mm", "angle": "90 deg", "position": "inside", "flip": true, "name": "End"}),
    );
    let before = volume(&mut s);
    let diag_plane =
        json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, -std::f64::consts::FRAC_1_SQRT_2, -std::f64::consts::FRAC_1_SQRT_2]});

    // Control 1: a tab that actually reaches into the 45-degree flange's bend is still refused.
    run(&mut s, "sketch.create", json!({"plane": diag_plane, "name": "IntoBend"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, -2], "p1": [30, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    refused(&mut s, json!({"sketch": "IntoBend"}), solidcraft_doc::sheet::TAB_IN_BEND);

    // Control 2: a rectangle wholly inside the existing 45-degree flange adds no material.
    run(&mut s, "sketch.create", json!({"plane": diag_plane, "name": "Inside"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [2.7, 20], "p1": [4, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    refused(&mut s, json!({"sketch": "Inside"}), solidcraft_doc::sheet::TAB_ADDS_NOTHING);

    // Control 3a: carrying Diagonal across the closed-corner rip far enough to overlap End in the
    // flat pattern (`flat_apart`) is refused as overlapping (`TAB_OVERLAPS`).
    run(&mut s, "sketch.create", json!({"plane": diag_plane, "name": "OverlapFlat"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-25, 15], "p1": [3, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    refused(&mut s, json!({"sketch": "OverlapFlat"}), solidcraft_doc::sheet::TAB_OVERLAPS);

    // Main case (#34870): carrying the 45-degree flange across the closed-corner rip edge to x = 0
    // at y = 20..30 (20 mm clear of the bend) builds and adds `width * 10 * 2.5` mm^3, where
    // `width = 2.5 + 0.2 / sqrt(2)` is the exact rip setback from x = 0.
    run(&mut s, "sketch.create", json!({"plane": diag_plane, "name": "T"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 20], "p1": [3, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let r = run(&mut s, "sheet.tab", json!({"sketch": "T"}));
    assert_eq!(r["changed_bodies"], json!(["Body1"]));
    let expected_added = (2.5 + 0.2 * std::f64::consts::FRAC_1_SQRT_2) * 10.0 * 2.5;
    let delta = volume(&mut s) - before;
    assert!((delta - expected_added).abs() < 1e-2, "delta={delta:.6}, expected={expected_added:.6}");
    solidcraft_kernel::check_kept(&s.model.state().body("Body1").unwrap().body).unwrap();
    assert_eq!(flat(&mut s)["outline"].as_array().map(Vec::len), Some(1));

    // Control 3b: now that Diagonal occupies x in [0, 2.64] beneath End's miter, carrying End
    // across its closed-corner rip into Diagonal's metal in 3D (`clear_folded`, while clear in
    // the flat) is refused as overlapping (`TAB_OVERLAPS`).
    let end_plane = json!({"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, -1]});
    run(&mut s, "sketch.create", json!({"plane": end_plane, "name": "Overlap3D"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-22, 12], "p1": [-5, 22]}));
    run(&mut s, "sketch.finish", json!({}));
    refused(&mut s, json!({"sketch": "Overlap3D"}), solidcraft_doc::sheet::TAB_OVERLAPS);
}

/// Regression control for #34870: with an open corner (two edge flanges separated by a wide corner
/// gap on a `JointKind::Rip`), a tab carried across the rip far enough to touch the neighbouring
/// flange in the flat must still be refused as overlapping (`TAB_OVERLAPS`).
#[test]
fn a_tab_across_an_open_corner_rip_touching_the_neighbouring_flange_in_the_flat_is_refused() {
    let mut s = crate::session();
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "S25Open", "thickness": "2.5 mm", "bend_radius": "2.5 mm", "k_factor": 0.44, "gap": "3 mm", "corner_relief_shape": "round", "corner_relief": "8 mm", "active": true}),
    );
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [200, 100]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "flip": true}));
    run(
        &mut s,
        "sheet.flange",
        json!({"type": "edge", "edges": [[100, 0, 0]], "height": "42.43 mm", "angle": "45 deg", "position": "inside", "flip": true, "name": "Diagonal"}),
    );
    run(
        &mut s,
        "sheet.flange",
        json!({"type": "edge", "edges": [[0, 50, 0]], "height": "30 mm", "angle": "90 deg", "position": "inside", "flip": true, "name": "End"}),
    );
    // Confirm the corner really is an open-corner rip with the 3 mm gap.
    {
        let st = s.model.state();
        let has_open_rip = st.surface_sheets[0].sheet.joints.iter().any(|j| {
            matches!(
                j.kind,
                solidcraft_feature_sheet_metal::JointKind::Rip(solidcraft_feature_sheet_metal::Rip {
                    lap: solidcraft_feature_sheet_metal::Lap::Miter { gap }
                        | solidcraft_feature_sheet_metal::Lap::Overlap { gap, .. },
                    ..
                }) if gap >= 2.9
            )
        });
        assert!(has_open_rip, "expected an open-corner rip with a 3 mm gap");
    }
    let diag_plane =
        json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, -std::f64::consts::FRAC_1_SQRT_2, -std::f64::consts::FRAC_1_SQRT_2]});
    // Extending Diagonal across the 3 mm open-corner rip to x = -25 stays clear of End in 3D
    // (Diagonal runs beneath End's mitered edge), yet overlaps End in the flat pattern: `flat_apart`
    // must refuse it with `TAB_OVERLAPS`.
    run(&mut s, "sketch.create", json!({"plane": diag_plane, "name": "OpenOverlapFlat"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-25, 15], "p1": [10, 25]}));
    run(&mut s, "sketch.finish", json!({}));
    refused(&mut s, json!({"sketch": "OpenOverlapFlat"}), solidcraft_doc::sheet::TAB_OVERLAPS);
}

/// Regression for #40861: a small flange on a tab's tip stays on that tip when the tab moves.
#[test]
fn an_edge_flange_on_a_tab_tip_stays_on_the_tab_when_the_tab_moves() {
    let mut s = crate::session();
    run(&mut s, "sheet.manage_rules", json!({"name": "S2", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": "0.4", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [200, 200]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[100, 200, 2]], "height": 60}));
    let b = bbox(&mut s);
    let (y0, top) = (b["max"][1].as_f64().unwrap_or(f64::NAN), b["max"][2].as_f64().unwrap_or(f64::NAN));
    // 30 mm wide, 15 mm past the wall's free edge, in the plane of its outer face (issue #40861). Drawn on
    // the face itself, the sketch would hold the face's outline too, which cannot be moved.
    let outer = json!({"origin": [0, y0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": outer, "name": "Tab"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [85.0, top - 5.0], "p1": [115.0, top + 15.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.tab", json!({"sketch": "Tab"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[100.0, y0, top + 15.0]], "height": 15}));
    let before = volume(&mut s);
    // The tab ends at `top` + 15 and the flange, 2 mm thick below that, reaches y0 + 13.
    let on_tip = |x: f64| [x, y0 + 7.0, top + 14.0];
    assert!(contains(&s, on_tip(100.0)), "tip flange should stand on the tab, not the wall");
    run(&mut s, "sketch.edit", json!({"sketch": "Tab"}));
    run(&mut s, "sketch.move", json!({"entities": ["l1", "l2", "l3", "l4"], "translate": [-60, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    let after = volume(&mut s);
    assert!((after - before).abs() < 0.1, "moving the tab must not jump the tip flange onto the wall: before {before} mm³, after {after} mm³");
    assert!(contains(&s, on_tip(40.0)), "after the tab moves −60 mm in X the tip flange should follow the tab");
}

/// A plate 130 x 40 mm with three tabs of one sketch (`Tabs`), 16 mm wide, over its back edge, and a
/// flange 20 mm high on the middle one's end (#43503).
fn three_tabs(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [130, 40]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Base"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Tabs"}));
    for x in [12, 56, 100] {
        outline(s, x, 16);
    }
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.tab", json!({"sketch": "Tabs"}));
    run(s, "sheet.flange", json!({"edges": [[64, 52, 2.5]], "height": 20, "angle": 90}));
}

fn outline(s: &mut Session, x: i32, w: i32) {
    run(s, "sketch.line", json!({"points": [[x, 38], [x + w, 38], [x + w, 52], [x, 52]], "closed": true}));
}

/// Where the faces higher than 6 mm stand, along the plate: the flange's wall.
fn flange_at(s: &mut Session) -> [f64; 2] {
    let b = bbox(s);
    assert!(b["max"][2].as_f64().is_some_and(|z| z > 15.0), "no flange stands: {b}");
    let body = s.model.state().bodies[0].name.clone();
    let faces = run(s, "model.faces", json!({"body": body}));
    let xs: Vec<f64> = faces["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["centroid"][2].as_f64().is_some_and(|z| z > 6.0))
        .filter_map(|f| f["centroid"][0].as_f64())
        .collect();
    [xs.iter().copied().fold(f64::MAX, f64::min), xs.iter().copied().fold(f64::MIN, f64::max)]
}

fn errors(s: &Session) -> Vec<(String, String)> {
    s.model.results.iter().filter_map(|r| Some((r.name.clone(), r.error.clone()?.to_string()))).collect()
}

/// The names of the walls feature `F4` (the tab) made.
fn tab_walls(s: &Session) -> std::collections::BTreeSet<String> {
    let state = s.model.state();
    let body = state.bodies.first().unwrap_or_else(|| panic!("no body"));
    solidcraft_doc::naming::face_names(body).iter().filter(|n| n.starts_with("F4:")).cloned().collect()
}

/// #43503: a flange on one of three tabs stays on it, whichever other outline of the tabs' sketch goes,
/// comes or is drawn anew; and it goes nowhere else when its own outline goes.
#[test]
fn a_flange_on_a_tab_stays_there_when_another_outline_of_the_sketch_changes() {
    type Edit = fn(&mut Session);
    let edits: [(&str, Edit); 4] = [
        ("the first goes", |s| drop(run(s, "sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4"]})))),
        ("the last goes", |s| drop(run(s, "sketch.delete", json!({"entities": ["l9", "l10", "l11", "l12"]})))),
        ("one more comes", |s| outline(s, 80, 10)),
        ("the first is drawn last", |s| {
            run(s, "sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4"]}));
            outline(s, 12, 16);
        }),
    ];
    for (what, edit) in edits {
        let mut s = crate::session();
        three_tabs(&mut s);
        let at = flange_at(&mut s);
        assert!(at[0] >= 56.0 && at[1] <= 72.0, "the flange stands on the middle tab: {at:?}");
        run(&mut s, "sketch.edit", json!({"sketch": "Tabs"}));
        edit(&mut s);
        run(&mut s, "sketch.finish", json!({}));
        assert_eq!(errors(&s), [], "{what}");
        let now = flange_at(&mut s);
        assert!((now[0] - at[0]).abs() < 1e-6 && (now[1] - at[1]).abs() < 1e-6, "{what}: the flange went from {at:?} to {now:?}");
    }
    let mut s = crate::session();
    three_tabs(&mut s);
    run(&mut s, "sketch.edit", json!({"sketch": "Tabs"}));
    run(&mut s, "sketch.delete", json!({"entities": ["l5", "l6", "l7", "l8"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(errors(&s).len(), 1, "the flange whose tab is gone says so, and stands on no other: {:?}", errors(&s));
}

/// A flange on the end of a wall beside a tab at the wall's corner stays on its side of the tab when the
/// tab moves in from the corner and parts that end in two.
#[test]
fn a_flange_beside_a_tab_stays_on_its_side_when_the_tab_parts_the_edge() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [300, 300]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"type": "base", "sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[120, 300, 0]], "height": 90}));
    let wall = json!({"origin": [0, 300, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": wall, "name": "Tab"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, -80], "p1": [40, -107.5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.tab", json!({"sketch": "Tab"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[170, 300, -87.5]], "height": 8}));
    let far = |s: &mut Session| {
        let body = s.model.state().bodies[0].name.clone();
        let r = run(s, "model.faces", json!({"body": body}));
        let faces = r["faces"].as_array().cloned().unwrap_or_default();
        faces
            .iter()
            .filter(|f| f["name"].as_str() == Some("F6:far"))
            .filter_map(|f| f["centroid"][0].as_f64())
            .map(|x| x.round() as i64)
            .collect::<Vec<_>>()
    };
    assert_eq!((errors(&s), far(&mut s)), (vec![], vec![170]), "from the tab's side at 40 to the plate's at 300");
    run(&mut s, "sketch.edit", json!({"sketch": "Tab"}));
    run(&mut s, "sketch.move", json!({"entities": ["l1", "l2", "l3", "l4"], "translate": [60, 0]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!((errors(&s), far(&mut s)), (vec![], vec![200]), "from the tab's side at 100 to the plate's at 300");
}

/// What stands on the flange of a tab stays too: its faces are named after the line of the tab it stands
/// on, not after the first of the lines in one row.
#[test]
fn a_flange_on_a_tabs_flange_stays_when_another_outline_of_the_sketch_goes() {
    let mut s = crate::session();
    three_tabs(&mut s);
    run(&mut s, "sheet.flange", json!({"edges": [[64, 52, 20]], "height": 10, "angle": 90}));
    let (at, was) = (flange_at(&mut s), bbox(&mut s));
    // 10 mm out from the first flange's inner side, which is 2.5 mm inside the tab's end at 52.
    assert!(was["max"][1].as_f64().is_some_and(|y| (y - 59.5).abs() < 1e-6), "the second flange stands out from the first: {was}");
    run(&mut s, "sketch.edit", json!({"sketch": "Tabs"}));
    run(&mut s, "sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(errors(&s), []);
    assert_eq!((flange_at(&mut s), bbox(&mut s)), (at, was));
}

/// A tab pasted with its sketch and its flange: the copy's walls carry the copy's number, and its flange
/// stays on its tab when another outline of the copied sketch goes.
#[test]
fn a_pasted_tab_names_its_walls_after_its_own_sketch() {
    let mut s = crate::session();
    three_tabs(&mut s);
    let all: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    run(&mut s, "timeline.copy", json!({"features": all}));
    let reply = run(&mut s, "timeline.paste", json!({"translate": [0, 100, 0]}));
    assert_eq!(errors(&s), [], "{reply}");
    let tabs: Vec<u64> = s
        .doc
        .features
        .iter()
        .filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SheetTab { named_by_sketch: true, .. }))
        .map(|f| f.id)
        .collect();
    assert_eq!(tabs.len(), 2, "{reply}");
    let stands_on = |s: &Session| {
        let wall = format!(":far:F{}:side:l7", tabs[1]);
        s.model.state().bodies.iter().any(|b| solidcraft_doc::naming::face_names(b).iter().any(|n| n.ends_with(&wall)))
    };
    assert!(stands_on(&s), "the copy's flange stands on the copy's tab");
    let before = volume(&mut s);
    let sketch = reply["pasted"].as_array().into_iter().flatten().filter_map(|p| p["name"].as_str()).find(|n| n.contains("Tabs")).map(str::to_string);
    run(&mut s, "sketch.edit", json!({"sketch": sketch}));
    run(&mut s, "sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4"]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(errors(&s), []);
    assert!(stands_on(&s), "and stays there");
    // The first tab stood 16 x 12 mm out of the plate, 2.5 mm thick.
    assert!((before - volume(&mut s) - 16.0 * 12.0 * 2.5).abs() < 1e-6);
}

/// Each wall a tab adds is named after its sketch's curve, a round one too, and keeps that name when
/// another outline goes.
#[test]
fn a_tabs_walls_are_named_after_the_curves_of_its_sketch() {
    let mut s = crate::session();
    three_tabs(&mut s);
    // The line inside the plate makes no wall, and the flange stands where the one of `l7` was.
    let walls = |ks: &[u32]| ks.iter().map(|k| format!("F4:side:l{k}")).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(tab_walls(&s), walls(&[2, 3, 4, 6, 8, 10, 11, 12]));
    run(&mut s, "sketch.edit", json!({"sketch": "Tabs"}));
    run(&mut s, "sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4"]}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 40], "radius": 8}));
    run(&mut s, "sketch.finish", json!({}));
    let now = tab_walls(&s);
    assert!(now.is_superset(&walls(&[6, 8, 10, 11, 12])), "{now:?}");
    let round: Vec<&String> = now.iter().filter(|n| !walls(&[6, 8, 10, 11, 12]).contains(*n)).collect();
    assert!(!round.is_empty() && round.iter().all(|n| n.starts_with("F4:side:")), "{now:?}");
}

/// The plate's sketch and the sketches of two tabs all have an `l3`: each wall has a name of its own.
#[test]
fn tabs_of_two_sketches_with_the_same_ids_keep_their_walls_apart() {
    let mut s = crate::session();
    three_tabs(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "More"}));
    run(&mut s, "sketch.line", json!({"points": [[20, 2], [60, 2], [60, -10], [20, -10]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.tab", json!({"sketch": "More"}));
    let state = s.model.state();
    let names = solidcraft_doc::naming::face_names(&state.bodies[0]);
    let mut sorted: Vec<&String> = names.iter().collect();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len(), "{names:?}");
    assert!(names.iter().any(|n| n == "F7:side:l3") && names.iter().any(|n| n == "F4:side:l3"), "{names:?}");
    assert!(names.iter().all(|n| !n.contains(":face:")), "{names:?}");
}

/// A tab saved before its walls were named after its sketch opens and rebuilds with the names later
/// steps were saved with.
#[test]
fn a_tab_saved_without_the_field_keeps_the_names_it_had() {
    let mut s = crate::session();
    three_tabs(&mut s);
    let want = volume(&mut s);
    let at = flange_at(&mut s);
    let mut doc = solidcraft_doc::Document::from_json(s.doc.to_json().as_str()).unwrap();
    for f in doc.features.iter().map(|f| f.id).collect::<Vec<_>>() {
        if let solidcraft_doc::FeatureKind::SheetTab { named_by_sketch, .. } = &mut doc.feature_mut(f).unwrap().kind {
            assert!(*named_by_sketch, "a new tab is named after its sketch");
            *named_by_sketch = false;
        }
        // The flange's edge as 0.76.0 saves it.
        for name in &mut doc.feature_mut(f).unwrap().edge_names {
            *name = name.replace("F4:side:l7", "F4:face:8");
        }
    }
    let mut old = crate::session_new(doc);
    assert_eq!(errors(&old), []);
    assert!((volume(&mut old) - want).abs() < 1e-6);
    assert_eq!(flange_at(&mut old), at);
    assert!(tab_walls(&old).iter().all(|n| n.starts_with("F4:face:")), "{:?}", tab_walls(&old));
}

/// `sheet-tab-flanges-0.76.0.sc` was saved by the released SolidCraft 0.76.0: a plate of
/// 130 × 40 × 2.5 mm with three tabs of 16 × 14 mm from one sketch, then flanges on the middle tab, on
/// the first tab and on two edges of the plate. Editing its Tab and pressing OK without a change
/// leaves every face with its name, in its place. With the middle tab made 20 mm long, 3 mm of it past
/// where it ended, that tab's flange goes 3 mm out, no other flange moves, and the sheet has
/// 16 × 3 × 2.5 = 120 mm³ more.
#[test]
fn editing_a_tab_saved_by_0_76_0_leaves_the_flanges_after_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-tab-flanges-0.76.0.sc");
    let ok = |s: &mut Session| drop(run(s, "timeline.redefine", json!({"feature": "Tab", "command": "sheet.tab", "params": {"sketch": "Tabs"}})));
    let faces = |s: &mut Session| -> std::collections::BTreeMap<String, [f64; 3]> {
        let faces = run(s, "model.faces", json!({"body": "Plate"}));
        let at = |f: &Value, k: usize| f["centroid"][k].as_f64().unwrap();
        faces["faces"].as_array().unwrap().iter().map(|f| (f["name"].as_str().unwrap().to_string(), [at(f, 0), at(f, 1), at(f, 2)])).collect()
    };
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path}));
    let (before, solid) = (faces(&mut s), volume(&mut s));
    let ends = ["F5:far", "F6:far", "F7:far:F2:side:l1", "F8:far:F2:side:l4"];
    assert!(ends.iter().all(|end| before.contains_key(*end)), "{:?}", before.keys());

    ok(&mut s);
    assert_eq!(errors(&s), []);
    let after = faces(&mut s);
    assert_eq!(after.keys().collect::<Vec<_>>(), before.keys().collect::<Vec<_>>());
    assert!(after.iter().all(|(name, at)| near(*at, before[name])), "{after:?}, not {before:?}");
    assert!((volume(&mut s) - solid).abs() < 1e-6);

    run(&mut s, "parameters.change", json!({"name": "tab_depth", "expression": "20 mm"}));
    ok(&mut s);
    assert_eq!(errors(&s), []);
    let after = faces(&mut s);
    for end in ends {
        let [x, y, z] = before[end];
        let out = if end == "F5:far" { 3.0 } else { 0.0 };
        assert!(near(after[end], [x, y + out, z]), "{end}: {:?}, was {:?}", after[end], before[end]);
    }
    let grown = volume(&mut s) - solid;
    assert!((grown - 120.0).abs() < 1e-6, "{grown} mm³ more, not 120");
}

/// An edge flange keeps its edge when the base sketch moves; the saved name must decide, not the pick point.
#[test]
fn an_edge_flange_on_a_base_plate_stays_on_its_edge_when_the_sketch_moves() {
    let mut s = crate::session();
    run(&mut s, "sheet.manage_rules", json!({"name": "S2", "thickness": "2 mm", "bend_radius": "2 mm", "k_factor": "0.4", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({ "p0": [0, 0], "p1": [300, 200] }));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({ "sketch": "Base" }));
    run(&mut s, "sheet.flange", json!({ "type": "edge", "edges": [[150, 200, 0]], "height": 20 }));
    let before = volume(&mut s);
    run(&mut s, "sketch.edit", json!({ "sketch": "Base" }));
    run(&mut s, "sketch.move", json!({ "entities": ["l1", "l2", "l3", "l4"], "translate": [150, 100] }));
    run(&mut s, "sketch.finish", json!({}));
    let after = volume(&mut s);
    assert!((after - before).abs() < 0.1, "moving the base sketch must not jump the back-edge flange: before {before} mm³, after {after} mm³");
}
