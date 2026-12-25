//! Secondary Operations (#35112): a sheet's metal ends at the feature, what comes after it is done
//! to the formed part, and the flat pattern is the one from before it.

use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

const T: f64 = 1.5;
const FLAT: &str = "sheet.flat_pattern";
const END: &str = "sheet.secondary_operations";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn refused(s: &mut Session, id: &str, p: Value) -> String {
    s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_default()
}

/// A 60 x 40 x 1.5 sheet, `Plate`, its corner at the origin and its top at z = 1.5.
fn plate() -> Session {
    let mut s = crate::session();
    run(&mut s, "sheet.manage_rules", json!({"name": "Shop", "active": true, "thickness": T, "k_factor": 0.44, "bend_radius": T}));
    base(&mut s, "Plate", 0.0);
    s
}

fn base(s: &mut Session, name: &str, x: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 60.0, 40]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"type": "base", "sketch": name, "body_name": name}));
}

fn volume(s: &Session, name: &str) -> f64 {
    let st = s.model.state();
    let b = st.body(name).unwrap_or_else(|| panic!("no body {name}"));
    solidcraft_kernel::measure(&b.body).unwrap().volume
}

fn near(got: f64, want: f64) -> bool {
    (got - want).abs() < 1e-6 * want
}

fn warning(reply: &Value) -> &str {
    reply["warning"].as_str().unwrap_or("")
}

/// The circles cut in the flat, by radius.
fn circles(flat: &Value) -> Vec<f64> {
    let shapes = flat["cutout_shapes"].as_array().cloned().unwrap_or_default();
    shapes.iter().filter_map(|x| x.get("circle")).filter_map(|x| x["radius"].as_f64()).collect()
}

/// A 0.3 mm round on the top edge of the outline, which a sheet has no place for, stays in the
/// body after Secondary Operations, and the flat, the DXF and the bend table are the sheet's from
/// before it, also in the design saved and opened again.
#[test]
fn a_rounded_outline_edge_stays_in_the_body_and_the_flat_stays_the_sheets() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[30, 40, T]], "height": 20}));
    let (sheet, flat) = (volume(&s, "Plate"), run(&mut s, FLAT, json!({})));
    let dxf = run(&mut s, "sheet.export_dxf", json!({}));
    let round = json!({"edges": [[30, 0, T]], "radius": 0.3});
    assert!(refused(&mut s, "solid.fillet", round.clone()).contains("rounds an edge of the sheet's outline"), "a live sheet keeps no such round");
    let end = run(&mut s, END, json!({"name": "After Bending"}));
    assert!(warning(&end).contains("nothing after it needs it yet"), "{end}");
    let reply = run(&mut s, "solid.fillet", round);
    assert_eq!(warning(&reply), "", "{reply}");
    let want = sheet - (1.0 - PI / 4.0) * 0.3 * 0.3 * 60.0;
    assert!(near(volume(&s, "Plate"), want), "{} vs {want}", volume(&s, "Plate"));
    assert_eq!(run(&mut s, FLAT, json!({})), flat);
    assert_eq!(run(&mut s, "sheet.export_dxf", json!({}))["dxf"], dxf["dxf"]);
    // With the round after it, it says nothing.
    let id = end["feature"].as_u64().unwrap();
    assert_eq!(s.model.result(id).unwrap().warning, None);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("part.sc");
    run(&mut s, "file.save", json!({"path": path}));
    let mut back = crate::session();
    run(&mut back, "doc.open", json!({"path": path}));
    assert!(near(volume(&back, "Plate"), want), "{} vs {want}", volume(&back, "Plate"));
    assert_eq!(run(&mut back, FLAT, json!({})), flat);
}

/// A hole through the sheet after Secondary Operations is drilled in the formed part: the flat has
/// none and the hole says so. Moved before, it is in the blank and says nothing. A pocket that
/// stops inside the sheet, beside it, is no hole in the blank either way.
#[test]
fn a_hole_through_the_sheet_after_forming_says_it_is_not_in_the_blank() {
    let mut s = plate();
    let whole = volume(&s, "Plate");
    run(&mut s, END, json!({}));
    let hole = run(&mut s, "solid.hole", json!({"position": [20, 20, T], "diameter": 5, "name": "Drilled"}));
    assert!(warning(&hole).contains("`Plate`: Drilled is cut after forming, so it isn't in the flat pattern"), "{hole}");
    assert!(near(volume(&s, "Plate"), whole - PI * 6.25 * T));
    assert!(circles(&run(&mut s, FLAT, json!({}))).is_empty());
    let pocket = json!({"base": [40, 20, T - 0.5], "radius": 4, "height": 5, "operation": "cut"});
    let reply = run(&mut s, "solid.cylinder", pocket);
    assert_eq!(warning(&reply), "", "{reply}");
    assert!(near(volume(&s, "Plate"), whole - PI * (6.25 * T + 16.0 * 0.5)));

    run(&mut s, "timeline.reorder", json!({"feature": "Drilled", "before": "SecondaryOperations1"}));
    assert_eq!(s.model.result(hole["feature"].as_u64().unwrap()).unwrap().warning, None);
    assert_eq!(circles(&run(&mut s, FLAT, json!({}))), [2.5]);
    assert!(near(volume(&s, "Plate"), whole - PI * (6.25 * T + 16.0 * 0.5)));
}

/// A perforation kept in the flat pattern comes off the measured volume hole by hole, and a cut made
/// in the formed part takes some of those holes with the metal: each hole left still comes off, one
/// whose metal is gone no longer does, and the flat pattern keeps the whole field. On the 60 x 40
/// plate, holes of 2 mm every 10 mm start 2 mm in: 6 columns by 4 rows. The 20 mm notch at the left
/// takes the 2 columns at x = 2 and 12.
#[test]
fn a_cut_in_a_perforated_part_takes_the_holes_in_it_off_the_measure() {
    let mut s = plate();
    run(&mut s, "sheet.perforate", json!({"diameter": 2, "pitch": 10, "margin": 1, "pattern": "square", "cut": "annotate"}));
    let measured = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let holes = |n: f64| n * PI * T;
    assert!(near(measured(&mut s), 60.0 * 40.0 * T - holes(24.0)), "{}", measured(&mut s));
    let flat = run(&mut s, FLAT, json!({}));
    run(&mut s, END, json!({}));
    let notch = json!({"corner": [-1, -1, -1], "length": 21, "width": 42, "height": 4, "operation": "cut"});
    run(&mut s, "solid.box", notch);
    assert!(near(measured(&mut s), 40.0 * 40.0 * T - holes(16.0)), "{}", measured(&mut s));
    assert_eq!(run(&mut s, FLAT, json!({})), flat);
    // Drilled out one at a time, the next hole goes too.
    run(&mut s, "solid.hole", json!({"position": [22, 2, T], "diameter": 3}));
    assert!(near(measured(&mut s), (1600.0 - PI * 2.25) * T - holes(15.0)), "{}", measured(&mut s));
}

/// In a part placed twice, the body is named as the view shows it, with its placement.
#[test]
fn a_part_placed_twice_takes_the_name_the_view_shows() {
    let mut s = crate::session();
    run(&mut s, "sheet.manage_rules", json!({"name": "Shop", "active": true, "thickness": T, "k_factor": 0.44, "bend_radius": T}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    base(&mut s, "Plate", 0.0);
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 100, 0]}));
    run(&mut s, END, json!({"body": "Plate (Part:2)"}));
    assert!(s.model.state().surface_sheets.iter().all(|x| x.secondary.is_some()));
}

/// What a sheet can't hold is ordinary work on the formed part: a gusset joined on, and
/// a second sheet metal body goes on as one.
#[test]
fn after_it_the_body_is_a_solid_and_other_sheets_go_on() {
    let mut s = plate();
    base(&mut s, "Other", 100.0);
    run(&mut s, "sheet.flange", json!({"edges": [[30, 40, T]], "height": 20}));
    let (sheet, flat) = (volume(&s, "Plate"), run(&mut s, FLAT, json!({"body": "Plate"})));
    run(&mut s, END, json!({"body": "Plate"}));
    // The gusset stands on the base, short of the bend.
    let reply = run(&mut s, "solid.box", json!({"corner": [28, 20, T], "length": 4, "width": 10, "height": 6, "operation": "join"}));
    assert_eq!(warning(&reply), "", "{reply}");
    assert!(near(volume(&s, "Plate"), sheet + 240.0), "{}", volume(&s, "Plate"));
    assert_eq!(run(&mut s, FLAT, json!({"body": "Plate"})), flat);

    let other = volume(&s, "Other");
    run(&mut s, "sheet.flange", json!({"edges": [[130, 40, T]], "height": 20}));
    assert!(volume(&s, "Other") > other * 1.3);
    run(&mut s, "solid.hole", json!({"position": [130, 20, T], "diameter": 5}));
    assert_eq!(circles(&run(&mut s, FLAT, json!({"body": "Other"}))), [2.5]);
    assert_eq!(run(&mut s, FLAT, json!({"body": "Plate"})), flat);
}

/// Its sheet goes with the body when it is moved or copied, and the copy is past it too.
#[test]
fn moved_and_mirrored_bodies_keep_their_flat() {
    let mut s = plate();
    run(&mut s, "sheet.flange", json!({"edges": [[30, 40, T]], "height": 20}));
    let size = run(&mut s, FLAT, json!({}))["flat_size_mm"].clone();
    run(&mut s, END, json!({}));
    run(&mut s, "solid.fillet", json!({"edges": [[30, 0, T]], "radius": 0.3}));
    let rounded = volume(&s, "Plate");
    run(&mut s, "solid.mirror", json!({"bodies": ["Plate"], "plane": {"origin": [-10, 0, 0], "normal": [1, 0, 0]}}));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    for name in &names {
        assert!(near(volume(&s, name), rounded), "{name}: {}", volume(&s, name));
        assert_eq!(run(&mut s, FLAT, json!({"body": name}))["flat_size_mm"], size, "{name}");
        assert!(refused(&mut s, "sheet.unfold", json!({"body": name})).contains("ends at SecondaryOperations1"), "{name}");
    }
}

/// What it can't end, and what can't come after it, says what to do.
#[test]
fn what_cannot_go_there_says_why() {
    let mut s = plate();
    run(&mut s, "solid.box", json!({"corner": [0, 100, 0], "length": 5, "width": 5, "height": 5, "body_name": "Block"}));
    assert!(refused(&mut s, END, json!({"body": "Block"})).contains("Block"));
    run(&mut s, "sheet.unfold", json!({}));
    assert!(refused(&mut s, END, json!({})).contains("is laid flat: refold it"));
    run(&mut s, "sheet.refold", json!({}));
    run(&mut s, END, json!({}));
    assert!(refused(&mut s, END, json!({})).contains("ends its sheet metal at SecondaryOperations1 already"));
    let before = volume(&s, "Plate");
    for (id, p) in [("sheet.flange", json!({"edges": [[30, 40, T]], "height": 20, "name": "Lip"})), ("sheet.unfold", json!({"name": "Lip"}))] {
        let e = refused(&mut s, id, p);
        assert!(e.contains("the sheet metal of `Plate` ends at SecondaryOperations1: put Lip before it"), "{id}: {e}");
    }
    assert_eq!(volume(&s, "Plate"), before);
}
