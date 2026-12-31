//! The Continuity Analysis toolbar tool (#770): the button shades every seam, a click on an edge
//! pins its numbers, the button again turns the analysis off, and a legend names the colours.
//! Also the labels of the other analysis markers (Mass Center, Minimum Radius).

use super::*;

fn marks() -> Vec<String> {
    MARKS.with(|m| m.borrow().iter().map(|(_, label)| label.clone()).collect())
}

/// The button measures every edge of the shown bodies and leaves the tool picking edges; a
/// click on an edge pins its class and numbers without dropping the other seams; the button
/// again clears the shading and ends the tool. Without bodies it starts nothing.
#[test]
fn the_button_shades_every_seam_pins_an_edge_and_turns_off() {
    let mut h = crate::scenario::Harness::new();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert!(h.app.tool.is_none() && h.app.session.continuity.is_empty(), "nothing to measure");
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert_eq!(h.app.session.continuity.len(), 12, "every edge of the box");
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("inspect.continuity"));
    h.step(&json!({"click": {"world": [10, 0, 20]}})).unwrap();
    assert_eq!(marks(), ["Crease 90.000\u{b0}"], "{:?}", h.app.status);
    assert_eq!(h.app.session.continuity.len(), 12, "the clicked edge is measured again, not added twice");
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert!(h.app.session.continuity.is_empty() && h.app.tool.is_none());
    h.frame();
    assert!(marks().is_empty(), "the markers go with the tool");
}

/// A round's tangent seam reads Tangent with its curvature jump (1 / 4 mm against the flat side).
#[test]
fn a_tangent_seam_is_labelled_with_its_curvature_jump() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[20, 0, 10]], "radius": 4})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    // The seam where the round meets the front face (y = 0), halfway up.
    h.step(&json!({"click": {"world": [16, 0, 10]}})).unwrap();
    let labels = marks();
    assert_eq!(labels.len(), 1, "{labels:?} {:?}", h.app.status);
    assert!(labels[0].starts_with("Tangent 0.000\u{b0} \u{394}k 0.2500/mm"), "{labels:?}");
}

/// The legend shows while seams are shaded and goes with the analysis.
#[test]
fn the_legend_shows_while_seams_are_shaded() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.viewport_status_details = false;
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.settle();
    assert!(crate::scenario::rect_of("continuity_legend").is_none());
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    h.frame();
    let legend = crate::scenario::rect_of("continuity_legend").expect("the legend is drawn");
    assert!(legend.height() > 4.0 * 18.0, "four rows: {legend:?}");
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    h.frame();
    assert!(crate::scenario::rect_of("continuity_legend").is_none(), "gone with the analysis");
}

/// Mass Center's marker reads the centre's coordinates in the design's units, as Design
/// Properties does, not only its name (#15233).
#[test]
fn the_mass_center_marker_shows_its_coordinates() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 40})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.center_of_mass"})).unwrap();
    h.frame();
    let at = |v: f64| crate::prefs::show_mm_bare(&h.app, v);
    let unit = crate::prefs::unit_scale(&h.app.session.doc.units).1;
    let want = format!("Center of mass ({}, {}, {}) {unit}", at(10.0), at(5.0), at(20.0));
    assert_eq!(marks(), [want], "{:?}", h.app.status);
}

/// While the tool runs, only what its click takes lights up under the pointer: an edge, never
/// the face around it, whose outline would paint over the seam colours.
#[test]
fn only_edges_light_up_under_the_tool() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    h.step(&json!({"move": {"world": [10, 10, 20]}})).unwrap();
    assert_eq!(h.app.viewport.hover, None, "the top face is not lit");
    h.step(&json!({"move": {"world": [10, 0, 20]}})).unwrap();
    assert!(matches!(h.app.viewport.hover, Some(Hit::Edge { .. })), "{:?}", h.app.viewport.hover);
}

/// Sheet `name`: the line from `from` to `to` extruded `height` along Z.
fn sheet(h: &mut crate::scenario::Harness, name: &str, from: [f64; 2], to: [f64; 2], height: f64) {
    let sketch = format!("{name} path");
    h.app.run("sketch.create", json!({"plane": "XY", "name": sketch})).unwrap();
    let drawn = h.app.run("sketch.line", json!({"points": [from, to]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let params = json!({"sketch": sketch, "curves": drawn["created"]["curves"], "distance": height, "body_name": name});
    h.app.run("surface.extrude", params).unwrap();
}

/// A click in the middle of what the Continuity tool's card published as `id`.
fn click_card(h: &mut crate::scenario::Harness, id: &str) {
    let at = crate::scenario::rect_of(id).unwrap_or_else(|| panic!("no {id}")).center();
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
}

/// Two surface bodies that are not joined (#40197): a click in the first field, on one body and on
/// the other measures the seam between them as the command does, pins its numbers and the open
/// piece's length, lists both in the details, and leaves the design as it was. Without a field
/// picked a click measures an edge inside one body, as before.
#[test]
fn two_fields_measure_the_seam_between_two_bodies() {
    let mut h = crate::scenario::Harness::new();
    sheet(&mut h, "Side", [0.0, 0.0], [20.0, 0.0], 8.0);
    sheet(&mut h, "Top", [20.0, 0.0], [32.0, 0.0], 5.0);
    h.settle();
    let undo = h.app.session.undo.len();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    h.frame();
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("inspect.continuity"));
    assert_eq!(between(), Between::EMPTY);
    // The fields stay clear of the ribbon, of the panels along the left and of the window's edge.
    h.frame();
    let card = crate::scenario::rect_of("continuity_between").expect("the fields show with the tool");
    let covers: Vec<egui::Rect> = h.app.shell.cards.iter().copied().chain(crate::shell::left_panels(&h.app)).collect();
    assert!(covers.len() > 1 && covers.iter().all(|r| !card.intersects(*r)), "{card:?} over {covers:?}");
    let gap = crate::ui_kit::Container::for_layout(h.app.ui.layout, crate::ui_kit::Surface::Feature).gap();
    let view = h.app.viewport.rect.expect("the view is drawn");
    assert!(gap > 0.0 && card.right() <= view.right() - gap + 0.5, "{card:?} at the edge of {view:?}");
    // A face is not taken until a field asks for a body.
    let face = Hit::Face { body: "Side".into(), index: 0, point: Vec3::new(10.0, 0.0, 4.0) };
    assert!(!crate::pick_policy::tool_takes(&h.app, "inspect.continuity", &face));
    click_card(&mut h, "continuity_between:0");
    assert_eq!(between().active, Some(0));
    assert!(crate::pick_policy::tool_takes(&h.app, "inspect.continuity", &face));
    h.step(&json!({"click": {"world": [10, 0, 4]}})).unwrap();
    assert_eq!(between().sides[0], Some(BetweenSide { body: "Side".into(), edge: None }), "{:?}", h.app.status);
    assert_eq!(between().active, Some(1), "the other field is next");
    assert!(h.app.session.continuity.is_empty(), "nothing to measure with one body");
    h.step(&json!({"click": {"world": [27, 0, 2.5]}})).unwrap();
    assert_eq!(between().active, None);
    assert_eq!((h.app.session.continuity.len(), h.app.session.continuity_open.len()), (1, 1), "{:?}", h.app.status);
    let labels = marks();
    assert_eq!(labels.len(), 2, "{labels:?}");
    assert!(labels[1].starts_with("Open 3"), "{labels:?}");

    // The same numbers as the command, asked either way.
    let shown = h.app.session.continuity[0].clone();
    let v = h.app.run("inspect.continuity", json!({"between": ["Top", "Side"]})).unwrap();
    assert_eq!(v["seams"][0]["length_mm"], json!(shown.details.length_mm));
    assert_eq!(v["seams"][0]["gap_mm"]["value"], json!(shown.details.gap_mm));
    assert_eq!(h.app.session.undo.len(), undo, "no undo step");

    // The button again turns it off, and starts with empty fields the next time.
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert!(!h.app.session.continuity_shown() && h.app.tool.is_none());
    h.frame();
    assert!(crate::scenario::rect_of("continuity_between").is_none(), "the card goes with the tool");
}

/// Two bodies selected before the tool starts are measured at once, and so is a free edge of each;
/// the search distance in the fields and in the details is one setting.
#[test]
fn selected_bodies_are_measured_when_the_tool_starts() {
    use solidcraft_engine::Sel;
    let mut h = crate::scenario::Harness::new();
    sheet(&mut h, "Side", [0.0, 0.0], [20.0, 0.0], 8.0);
    sheet(&mut h, "Top", [20.3, 0.0], [32.0, 0.0], 8.0);
    h.settle();
    h.app.session.selection = vec![Sel::Body { name: "Side".into() }, Sel::Body { name: "Top".into() }];
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert_eq!(h.app.session.continuity.len(), 1, "{:?}", h.app.status);
    assert!((h.app.session.continuity[0].details.gap_mm - 0.3).abs() < 1e-9);
    assert_eq!(marks(), [format!("Gap {}", crate::prefs::show_mm(&h.app, 0.3, 1))]);
    // Closer than the slit nothing is one seam. Both bodies' edges then are outline, none asked for.
    BETWEEN.with(|b| b.borrow_mut().search_mm = 0.1);
    measure_between(&mut h.app);
    assert_eq!((h.app.session.continuity.len(), h.app.session.continuity_open.len()), (0, 0), "{:?}", h.app.status);
    h.app.run("inspect.continuity", json!({"clear": true})).unwrap();
    h.app.tool = None;

    let edge = |h: &crate::scenario::Harness, body: &str, at: Vec3| {
        let st = h.app.session.world_state().unwrap();
        let index =
            solidcraft_engine::kernel::pick_open_edges(&st.body(body).unwrap().body, &[solidcraft_engine::kernel::EdgePick::Point(at)]).unwrap()[0];
        Sel::Edge { body: body.into(), index, point: at }
    };
    h.app.session.selection = vec![edge(&h, "Side", Vec3::new(20.0, 0.0, 4.0)), edge(&h, "Top", Vec3::new(20.3, 0.0, 4.0))];
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert!(between().sides.iter().flatten().all(|side| side.edge.is_some()), "{:?}", between());
    assert_eq!(h.app.session.continuity.len(), 1, "{:?}", h.app.status);
    BETWEEN.with(|b| b.borrow_mut().search_mm = 0.1);
    measure_between(&mut h.app);
    assert_eq!((h.app.session.continuity.len(), h.app.session.continuity_open.len()), (0, 2), "the picked edges are open");

    // The details edit the same measurement: a wider search finds the seam again.
    let effect = h.app.session.status_items().into_iter().find(|item| item.command == "inspect.continuity").unwrap();
    let details = crate::viewport_details::description(&h.app, &effect);
    assert_eq!(details.findings.len(), 2, "{:?}", details.findings.iter().map(|f| &f.value).collect::<Vec<_>>());
    assert!(details.findings.iter().all(|f| f.warning && f.value.starts_with("Open 8")), "{:?}", details.findings[0].value);
    let search = details.settings.iter().find(|s| s.id == "search").expect("a search distance").value.clone();
    let crate::ui_kit::DetailValue::Length { value, units, decimals } = search else { panic!("a length") };
    assert!((value - 0.1).abs() < 1e-12);
    let wider = crate::ui_kit::DetailValue::Length { value: 0.4, units, decimals };
    let owner = crate::viewport_status::identity(&effect);
    crate::viewport_details::dispatch(&mut h.app, &egui::Context::default(), &owner, crate::ui_kit::DetailEvent::Change("search".into(), wider));
    assert_eq!((h.app.session.continuity.len(), h.app.session.continuity_open.len()), (1, 0), "{:?}", h.app.status);
    assert!((between().search_mm - 0.4).abs() < 1e-12, "the fields follow");
}

/// The Continuity details' setting `id` typed as `to`.
fn set_detail(h: &mut crate::scenario::Harness, id: &str, to: f64) {
    use crate::ui_kit::{DetailEvent, DetailValue};
    let effect = h.app.session.status_items().into_iter().find(|item| item.command == "inspect.continuity").unwrap();
    let details = crate::viewport_details::description(&h.app, &effect);
    let mut typed = details.settings.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("no {id}")).value.clone();
    match &mut typed {
        DetailValue::Length { value, .. }
        | DetailValue::SmallLength { value, .. }
        | DetailValue::Number { value, .. }
        | DetailValue::Quantity { value, .. }
        | DetailValue::Angle(value) => *value = to,
        _ => panic!("{id} is no number"),
    }
    let owner = crate::viewport_status::identity(&effect);
    crate::viewport_details::dispatch(&mut h.app, &egui::Context::default(), &owner, DetailEvent::Change(id.into(), typed));
}

/// The two bodies Side and Top, 0.3 mm apart, selected before the tool starts.
fn start_with_a_slit(h: &mut crate::scenario::Harness) {
    use solidcraft_engine::Sel;
    h.app.session.selection = vec![Sel::Body { name: "Side".into() }, Sel::Body { name: "Top".into() }];
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    assert_eq!(h.app.session.continuity.len(), 1, "{:?}", h.app.status);
    assert_eq!(marks(), [format!("Gap {}", crate::prefs::show_mm(&h.app, 0.3, 1))]);
}

/// What the details set for the two bodies holds at the next search distance, also after one at
/// which nothing was found, and the numbers pinned are those of the last measurement: a slit of
/// 0.3 mm is no gap within a tolerance of 0.5. Another pair starts with the command's own settings.
#[test]
fn settings_from_the_details_hold_and_the_pinned_numbers_follow() {
    let mut h = crate::scenario::Harness::new();
    sheet(&mut h, "Side", [0.0, 0.0], [20.0, 0.0], 8.0);
    sheet(&mut h, "Top", [20.3, 0.0], [32.0, 0.0], 8.0);
    sheet(&mut h, "Far", [0.0, 30.0], [20.0, 30.0], 8.0);
    h.settle();
    start_with_a_slit(&mut h);
    set_detail(&mut h, "gap", 0.5);
    set_detail(&mut h, "samples", 9.0);
    let labels = marks();
    assert!(labels.len() == 1 && !labels[0].starts_with("Gap"), "{labels:?}");
    set_detail(&mut h, "search", 0.1);
    assert!(!h.app.session.continuity_shown() && marks().is_empty(), "nothing within 0.1: {:?}", marks());
    assert!((between().search_mm - 0.1).abs() < 1e-12, "the fields follow though nothing was found");
    BETWEEN.with(|b| b.borrow_mut().search_mm = 0.4);
    measure_between(&mut h.app);
    let [seam] = h.app.session.continuity.as_slice() else { panic!("{:?}", h.app.status) };
    assert_eq!((seam.details.samples, seam.details.gap_tolerance_mm), (9, 0.5));
    assert_eq!(marks(), labels);
    fill_between(&mut h.app, 1, BetweenSide { body: "Far".into(), edge: None });
    assert_eq!(between().settings, [None; 6]);
}

/// A body the analysis of everything shown refuses does not keep two selected ones from being
/// measured.
#[test]
fn selected_bodies_are_measured_beside_a_mesh_body() {
    let mut h = crate::scenario::Harness::new();
    let path = h.dir.join("block.stl");
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
    h.app.run("file.save_mesh", json!({"path": path})).unwrap();
    h.app.run("file.new", json!({})).unwrap();
    sheet(&mut h, "Side", [0.0, 0.0], [20.0, 0.0], 8.0);
    sheet(&mut h, "Top", [20.3, 0.0], [32.0, 0.0], 8.0);
    h.app.run("file.insert_mesh", json!({"path": path})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.settle();
    assert!(h.app.run("inspect.continuity", json!({})).is_err(), "a mesh body among those shown");
    start_with_a_slit(&mut h);
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("inspect.continuity"));
}

/// The same part of one edge left open beside each of two bodies is two rows of the details, and
/// each edits its own measurement.
#[test]
fn a_piece_open_beside_two_bodies_is_two_records() {
    let mut h = crate::scenario::Harness::new();
    sheet(&mut h, "Side", [0.0, 0.0], [20.0, 0.0], 8.0);
    sheet(&mut h, "Top", [20.0, 0.0], [32.0, 0.0], 5.0);
    sheet(&mut h, "Rib", [20.0, 0.0], [20.0, 12.0], 5.0);
    h.settle();
    for other in ["Top", "Rib"] {
        h.app.run("inspect.continuity", json!({"between": ["Side", other], "add": true})).unwrap();
    }
    assert_eq!(h.app.session.continuity_open.len(), 2, "{:?}", h.app.status);
    let effect = h.app.session.status_items().into_iter().find(|item| item.command == "inspect.continuity").unwrap();
    let details = crate::viewport_details::description(&h.app, &effect);
    let samples = details.settings.iter().find(|s| s.id == "samples").expect("the stations").value.clone();
    let mut edited = Vec::new();
    for piece in details.findings.iter().filter(|f| f.value.starts_with("Open 3")) {
        h.app.viewport_status.selected_record = Some(piece.id.clone());
        let params = crate::viewport_details::edit_params(&h.app, &effect, "samples", &samples).unwrap();
        edited.push(params["between"].clone());
    }
    assert_eq!(edited.len(), 2, "{edited:?}");
    assert!(edited.contains(&json!(["Side", "Top"])) && edited.contains(&json!(["Side", "Rib"])), "{edited:?}");
}

/// What the next change in the Continuity details measures again: two bodies, or one body's edges.
fn edited_next(h: &crate::scenario::Harness) -> serde_json::Value {
    let effect = h.app.session.status_items().into_iter().find(|item| item.command == "inspect.continuity").unwrap();
    let details = crate::viewport_details::description(&h.app, &effect);
    let samples = &details.settings.iter().find(|s| s.id == "samples").expect("the stations").value;
    let params = crate::viewport_details::edit_params(&h.app, &effect, "samples", samples).unwrap();
    if params["between"].is_null() { params["edges"].clone() } else { params["between"].clone() }
}

/// With two measurements shown, a change in the details stays with the one it was made to
/// (#40234). Measured again its records come last, and a gap tolerance of 0.5 drops the 0.3 mm that
/// Side goes on past Top: the details then took the first record there was, of the other two bodies.
#[test]
fn a_change_in_the_details_stays_with_its_measurement() {
    let mut h = crate::scenario::Harness::new();
    sheet(&mut h, "Side", [0.0, 0.0], [20.0, 0.0], 8.0);
    sheet(&mut h, "Top", [20.0, 0.0], [32.0, 0.0], 7.7);
    sheet(&mut h, "Far", [0.0, 30.0], [20.0, 30.0], 8.0);
    sheet(&mut h, "Next", [20.0, 30.0], [32.0, 30.0], 8.0);
    h.settle();
    let (near, far) = (json!(["Side", "Top"]), json!(["Far", "Next"]));
    let measure = |h: &mut crate::scenario::Harness, order: [&serde_json::Value; 2]| {
        h.app.run("inspect.continuity", json!({"clear": true})).unwrap();
        h.app.viewport_status.selected_record = None;
        for between in order {
            h.app.run("inspect.continuity", json!({"between": between, "add": true})).unwrap();
        }
        assert_eq!((h.app.session.continuity.len(), h.app.session.continuity_open.len()), (2, 1), "{:?}", h.app.status);
    };

    // The open piece of the second measurement, chosen in the list, is gone.
    measure(&mut h, [&far, &near]);
    let effect = h.app.session.status_items().into_iter().find(|item| item.command == "inspect.continuity").unwrap();
    let piece = crate::viewport_details::description(&h.app, &effect).findings.swap_remove(0);
    assert!(piece.value.starts_with("Open 0.3"), "{:?}", piece.value);
    h.app.viewport_status.selected_record = Some(piece.id);
    assert_eq!(edited_next(&h), near);
    set_detail(&mut h, "gap", 0.5);
    assert_eq!((h.app.session.continuity.len(), h.app.session.continuity_open.len()), (2, 0), "{:?}", h.app.status);
    let after_gap = edited_next(&h);

    // The first record, chosen by nobody, comes last after any change.
    let settings = [("gap", 0.002), ("angle", 1.0), ("curvature", 0.02), ("samples", 9.0), ("search", 0.4)];
    let after = settings.map(|(id, to)| {
        measure(&mut h, [&near, &far]);
        assert_eq!(edited_next(&h), near);
        set_detail(&mut h, id, to);
        (id, edited_next(&h))
    });
    assert_eq!((after_gap, after), (near.clone(), settings.map(|(id, _)| (id, near.clone()))));

    // A seam inside one body the same.
    h.app.run("inspect.continuity", json!({"clear": true})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "origin": [0, 60, 0], "body_name": "Block"})).unwrap();
    h.app.run("inspect.continuity", json!({"body": "Block"})).unwrap();
    h.app.viewport_status.selected_record = None;
    let seam = edited_next(&h);
    set_detail(&mut h, "samples", 9.0);
    assert_eq!(edited_next(&h), seam);
}

/// The fields and the numbers pinned belong to the design they were made in: another one starts
/// without them, and they are back with its tool; where the tool ends with the switch they go too.
#[test]
fn the_fields_stay_with_their_design() {
    let mut h = crate::scenario::Harness::new();
    sheet(&mut h, "Side", [0.0, 0.0], [20.0, 0.0], 8.0);
    sheet(&mut h, "Top", [20.3, 0.0], [32.0, 0.0], 8.0);
    h.settle();
    start_with_a_slit(&mut h);
    let (fields, labels) = (between(), marks());
    h.app.preferences.keep_work_on_tab_switch = true;
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    assert_eq!((between(), marks()), (Between::EMPTY, Vec::new()), "the other design has no such bodies");
    crate::documents::switch(&mut h.app, 0);
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("inspect.continuity"));
    assert_eq!((between(), marks()), (fields, labels));
    h.app.preferences.keep_work_on_tab_switch = false;
    for tab in [1, 0] {
        crate::documents::switch(&mut h.app, tab);
        assert!(h.app.tool.is_none());
        assert_eq!((between(), marks()), (Between::EMPTY, Vec::new()));
    }
}

/// Sheet Side, 40 by 20, and sheet Hood lofted from its upper edge with the same curvature (G2) and
/// no more: its curvature's change jumps most inside the seam. Stitched into Skin or left apart.
fn side_and_hood(stitched: bool) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    sheet(&mut h, "Side", [0.0, 0.0], [40.0, 0.0], 20.0);
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 36, "name": "Rail"})).unwrap();
    let rail = h.app.run("sketch.spline.fit_point", json!({"points": [[0, 2], [12, 8], [28, 10], [40, 4]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sections = json!([{"body": "Side", "edges": [[20, 0, 20]]}, {"sketch": "Rail", "curves": rail["created"]["curves"]}]);
    h.app.run("surface.loft", json!({"sections": sections, "continuity": ["g2", "g0"], "body_name": "Hood"})).unwrap();
    if stitched {
        h.app.run("surface.stitch", json!({"bodies": ["Side", "Hood"], "allow_open": true, "body_name": "Skin"})).unwrap();
        h.app.run("inspect.continuity", json!({"edges": [[20, 0, 20]]})).unwrap();
    } else {
        h.app.run("inspect.continuity", json!({"between": ["Side", "Hood"]})).unwrap();
    }
    h.settle();
    h
}

/// The Continuity details as they show now.
fn details_now(h: &crate::scenario::Harness) -> crate::ui_kit::Details {
    let effect = h.app.session.status_items().into_iter().find(|item| item.command == "inspect.continuity").unwrap();
    crate::viewport_details::description(&h.app, &effect)
}

/// The value and the unit the details show for the setting `id`.
fn shown_quantity(h: &crate::scenario::Harness, id: &str) -> (f64, String) {
    match details_now(h).settings.into_iter().find(|s| s.id == id).unwrap_or_else(|| panic!("no {id}")).value {
        crate::ui_kit::DetailValue::Quantity { value, suffix, .. } => (value, suffix),
        _ => panic!("{id} is no quantity"),
    }
}

/// The limits of G3 and G4 in the details (#44727), inside a body and between two: they start at
/// the command's defaults, the row names the highest order met with what limits it and where, and
/// moving only the G3 limit across the largest jump moves the order as the command does.
#[test]
fn a_g3_limit_in_the_details_moves_the_order_as_the_command_does() {
    for stitched in [true, false] {
        let mut h = side_and_hood(stitched);
        assert_eq!(shown_quantity(&h, "curvature_change"), (1e-3, " /mm\u{b2}".into()));
        assert_eq!(shown_quantity(&h, "curvature_change_rate"), (1e-4, " /mm\u{b3}".into()));
        let row = h.app.session.continuity_details().remove(0);
        let most = row.curvature_change_jump_per_mm2;
        let place = (row.curvature_change_jump_fraction * 100.0).round();
        let [finding] = details_now(&h).findings.try_into().unwrap_or_else(|_| panic!("one row"));
        assert_eq!(finding.value, format!("G2 \u{b7} {most:.3} /mm\u{b2} \u{b7} {place}%"));
        assert!(!finding.warning, "a smooth seam is no finding");
        let tip = finding.tip.unwrap();
        assert!(tip.contains("Curvature change (G3)") && tip.contains("limit of 0.001 /mm\u{b2}"), "{tip}");
        for (limit, order) in [(most * 0.999, "g2"), (most * 1.001, "g3")] {
            set_detail(&mut h, "curvature_change", limit);
            let shown = h.app.session.continuity_details().remove(0);
            assert_eq!(shown.tolerances(), [1e-3, 1.0, 0.01, limit, 1e-4], "only the G3 limit moves");
            assert_eq!(shown.order.as_deref(), Some(order), "{limit} beside {most}");
            assert!(details_now(&h).findings[0].value.starts_with(&order.to_uppercase()));
            let mut call = if stitched { json!({"edges": [[20, 0, 20]]}) } else { json!({"between": ["Side", "Hood"]}) };
            call["curvature_change_tolerance_per_mm2"] = json!(limit);
            let reply = h.app.run("inspect.continuity", call).unwrap();
            let seam = if stitched { &reply["bodies"][0]["edges"][0] } else { &reply["seams"][0] };
            assert_eq!(seam["order"], order, "the command");
        }
    }
}

/// The gap limit is shown to its own size (#44727), not as 0.00 with the two decimals lengths have
/// at first, also in inches and past the eight places lengths have at most; a limit those decimals
/// show keeps them.
#[test]
fn a_small_gap_limit_is_shown_as_it_is() {
    let mut h = side_and_hood(true);
    h.app.viewport_status.open_key = Some(crate::viewport_status::identity(&h.app.session.status_items()[0]));
    assert_eq!(h.app.preferences.length_decimals, 2);
    for (units, limit, shown) in [
        ("mm", 1e-3, "0.001"),
        ("mm", 0.0125, "0.0125"),
        ("mm", 0.5, "0.50"),
        ("in", 1e-3, "0.0000394"),
        ("m", 1e-6, "0.000000001"),
        ("m", 1e-10, "1.00e-13"),
    ] {
        h.app.session.doc_mut().units = units.into();
        set_detail(&mut h, "gap", limit);
        h.settle();
        assert_eq!(h.app.session.continuity_details()[0].gap_tolerance_mm, limit);
        let text = format!("{shown} {units}");
        assert!(h.widget_near(&text, "Gap").is_some(), "{limit} mm reads {text}");
    }
}

/// A change of the display unit keeps the limits as they are in the model and converts what is
/// shown and typed; measuring again with other stations keeps all five.
#[test]
fn the_limits_hold_through_a_change_of_unit_and_of_stations() {
    for stitched in [true, false] {
        let mut h = side_and_hood(stitched);
        for (id, to) in [("gap", 0.002), ("angle", 2.0), ("curvature", 0.03), ("curvature_change", 0.3), ("curvature_change_rate", 0.05)] {
            set_detail(&mut h, id, to);
        }
        let limits = [0.002, 2.0, 0.03, 0.3, 0.05];
        let held = |h: &crate::scenario::Harness| h.app.session.continuity_details().remove(0).tolerances();
        assert_eq!(held(&h), limits);
        h.app.session.doc_mut().units = "in".into();
        assert_eq!(held(&h), limits, "the unit alone changes nothing");
        let (change, unit) = shown_quantity(&h, "curvature_change");
        assert!((change - 0.3 * 25.4 * 25.4).abs() < 1e-9 && unit == " /in\u{b2}", "{change}{unit}");
        let (rate, unit) = shown_quantity(&h, "curvature_change_rate");
        assert!((rate - 0.05 * 25.4 * 25.4 * 25.4).abs() < 1e-9 && unit == " /in\u{b3}", "{rate}{unit}");
        set_detail(&mut h, "samples", 9.0);
        assert_eq!(held(&h), limits, "other stations");
        assert_eq!(h.app.session.continuity_details()[0].samples, 9);
        set_detail(&mut h, "curvature_change", 25.4 * 25.4);
        set_detail(&mut h, "curvature_change_rate", 25.4 * 25.4 * 25.4);
        for (got, want) in held(&h).into_iter().zip([0.002, 2.0, 0.03, 1.0, 1.0]) {
            assert!((got - want).abs() < 1e-12, "{got} for {want}");
        }
    }
}

/// A click on a seam's row, not only on its button, selects the faces on both sides and marks
/// where the seam is limited, with the tool and without it; the mark goes with the analysis.
#[test]
fn a_click_on_a_row_shows_both_sides_and_the_limiting_place() {
    for (stitched, bodies) in [(true, ["Skin", "Skin"]), (false, ["Side", "Hood"])] {
        let mut h = side_and_hood(stitched);
        assert!(h.app.tool.is_none());
        let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
        h.app.viewport_status.open_key = Some(owner);
        h.frames(3);
        assert!(crate::viewport_details::located(&h.app).is_none());
        let id = details_now(&h).findings[0].id.clone();
        // The settings stand above the list, which scrolls.
        let over = crate::scenario::rect_of("viewport_status:card").unwrap().center();
        h.step(&json!({"call": "ui.scroll", "params": {"x": over.x, "y": over.y, "delta": -900}})).unwrap();
        h.settle();
        let row = crate::scenario::rect_of(&format!("details:finding:{id}")).expect("the row is published");
        assert!(crate::scenario::rect_of("viewport_status:card").unwrap().contains(row.center()), "scrolled into view");
        h.step(&json!({"click": [row.left() + 30.0, row.center().y]})).unwrap();
        h.frames(2);
        let sides: Vec<_> = h
            .app
            .session
            .selection
            .iter()
            .filter_map(|s| if let solidcraft_engine::Sel::Face { body, index, .. } = s { Some((body.as_str(), *index)) } else { None })
            .collect();
        let faces = h.app.session.continuity_details().remove(0).faces;
        assert_eq!(sides, [(bodies[0], faces[0]), (bodies[1], faces[1])]);
        let limit = h.app.session.continuity_details().remove(0).limit.unwrap();
        let (at, label) = crate::viewport_details::located(&h.app).expect("the place is marked");
        assert_eq!([at.x, at.y, at.z], limit.at);
        assert_eq!(label, details_now(&h).findings[0].value);
        assert!(details_now(&h).findings[0].selected);
        h.settle();
        let view = h.app.viewport.rect.unwrap();
        let card = crate::scenario::rect_of("viewport_status:card").expect("the card stays open");
        let marker = crate::viewport::projection(&h.app, view).to_screen(at).unwrap();
        assert!(view.contains(marker) && !card.contains(marker), "{marker:?} is beside the card {card:?}");
        h.app.run("inspect.continuity", json!({"clear": true})).unwrap();
        assert!(crate::viewport_details::located(&h.app).is_none());
    }
}

/// A station without derivatives, at the tip of a cone, is named beside the order and not counted
/// as a failure, and each measurement again asks for all the stations: those read are one less.
#[test]
fn unread_stations_are_named_and_asked_for_again() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XZ"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [10, 0], [0, 20], [0, 0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.revolve", json!({"axis": "Z", "angle": 90})).unwrap();
    h.app.run("inspect.continuity", json!({})).unwrap();
    let edge = h.app.session.continuity_details().into_iter().find(|row| row.unmeasured_samples > 0).expect("an edge ends at the tip").edge;
    h.app.run("inspect.continuity", json!({"edges": [{"index": edge}]})).unwrap();
    for _ in 0..2 {
        let row = h.app.session.continuity_details().remove(0);
        assert_eq!((row.samples, row.unmeasured_samples), (32, 1));
        let finding = details_now(&h).findings.remove(0);
        assert!(finding.value.starts_with("G0 ") && finding.value.ends_with(" 32/33"), "{}", finding.value);
        assert!(finding.tip.unwrap().contains("1 of 33 stations"));
        set_detail(&mut h, "angle", 3.0);
    }
}

/// An edge no station of which was read is a row of its own that says so, without a warning; it
/// goes to its place, and a change measures that edge again.
#[test]
fn an_edge_that_could_not_be_measured_is_no_failure() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.app.run("inspect.continuity", json!({"edges": [[10, 0, 0]], "samples": 5})).unwrap();
    // No design of our own has such an edge: the measured one is listed as an imported one would be.
    let row = h.app.session.continuity.remove(0).details;
    let tolerances = solidcraft_engine::kernel::ContinuityTolerances {
        gap_mm: 1e-3,
        angle_deg: 1.0,
        curvature_per_mm: 0.01,
        curvature_change_per_mm2: 0.2,
        curvature_change_rate_per_mm3: 0.3,
    };
    let world = h.app.session.world_state().unwrap();
    let edge = solidcraft_engine::ContinuityUnmeasured::of(world.body(&row.body).unwrap(), row.edge, 5, tolerances);
    h.app.session.continuity_unmeasured.push(edge);
    h.settle();
    let [finding] = details_now(&h).findings.try_into().unwrap_or_else(|_| panic!("one row"));
    assert_eq!((finding.value.as_str(), finding.warning, finding.target), ("Not measured", false, true));
    let effect = h.app.session.status_items().remove(0);
    let owner = crate::viewport_status::identity(&effect);
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, crate::ui_kit::DetailEvent::Target(finding.id));
    assert_eq!(h.app.session.selection.len(), 2, "both faces");
    assert!(crate::viewport_details::located(&h.app).is_none(), "nothing was measured, so no place is worst");
    set_detail(&mut h, "samples", 7.0);
    assert!(h.app.session.continuity_unmeasured.is_empty(), "measured again, it has an order");
    let row = h.app.session.continuity_details().remove(0);
    assert_eq!((row.samples, row.tolerances()), (7, [1e-3, 1.0, 0.01, 0.2, 0.3]));
}

/// A seam between two bodies that could not be measured is a row of its own, not an open piece: it
/// names both edges, warns of nothing, leads to the faces on both sides, and measures the two bodies
/// again. No design of our own has one: the measured seam is listed as an imported one would be.
#[test]
fn a_seam_between_bodies_not_measured_is_listed_without_a_warning() {
    let mut h = side_and_hood(false);
    let row = h.app.session.continuity.remove(0).details;
    let world = h.app.session.world_state().unwrap();
    let bodies = ["Side", "Hood"].map(|name| world.body(name).unwrap());
    let tolerances = solidcraft_engine::kernel::ContinuityTolerances::default();
    let seam = solidcraft_engine::ContinuityUnmeasured::between(bodies, row.edge, row.between.clone().unwrap(), 5, tolerances);
    h.app.session.continuity_unmeasured.push(seam);
    h.settle();
    let finding = details_now(&h).findings.into_iter().find(|finding| finding.value == "Not measured").expect("its row");
    assert!(!finding.warning && finding.target);
    assert!(finding.label.contains("Side") && finding.label.contains("Hood"), "{}", finding.label);
    let owner = crate::viewport_status::identity(&h.app.session.status_items().remove(0));
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, crate::ui_kit::DetailEvent::Target(finding.id));
    let sides: Vec<_> = h
        .app
        .session
        .selection
        .iter()
        .filter_map(|s| if let solidcraft_engine::Sel::Face { body, .. } = s { Some(body.clone()) } else { None })
        .collect();
    assert_eq!(sides, ["Side", "Hood"]);
    assert_eq!(edited_next(&h), json!(["Side", "Hood"]));
    set_detail(&mut h, "samples", 7.0);
    assert!(h.app.session.continuity_unmeasured.is_empty(), "measured again, it has an order");
    assert_eq!(h.app.session.continuity_details()[0].samples, 7);
}

/// With the tool's numbers pinned, the seam picked in the list has one label where it is limited: the
/// number pinned there gives way to what the row says, the open piece's stays.
#[test]
fn a_picked_seam_has_one_label_where_its_number_is_pinned() {
    let mut h = crate::scenario::Harness::new();
    sheet(&mut h, "Side", [0.0, 0.0], [20.0, 0.0], 8.0);
    sheet(&mut h, "Top", [20.3, 0.0], [32.0, 0.0], 5.0);
    h.settle();
    h.app.session.selection = ["Side", "Top"].map(|name| solidcraft_engine::Sel::Body { name: name.into() }).to_vec();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    let pinned = super::shown_marks(&h.app);
    assert_eq!(pinned.len(), 2, "the seam's gap and the open length: {pinned:?}");
    let owner = crate::viewport_status::identity(&h.app.session.status_items()[0]);
    let row = details_now(&h).findings.into_iter().find(|finding| finding.value.starts_with("Gap")).unwrap();
    crate::viewport_details::dispatch(&mut h.app, &h.ctx, &owner, crate::ui_kit::DetailEvent::Target(row.id));
    assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), Some("inspect.continuity"), "the tool stays");
    let shown = super::shown_marks(&h.app);
    assert_eq!(shown, [(pinned[0].0, row.value), pinned[1].clone()]);
}

/// The numbers pinned are the last measurement's: the 3 mm left open by an earlier one along other
/// edges of the same two bodies stay in the list and are not pinned again.
#[test]
fn only_the_last_measurements_open_pieces_are_pinned() {
    let mut h = crate::scenario::Harness::new();
    sheet(&mut h, "Side", [0.0, 0.0], [20.0, 0.0], 8.0);
    sheet(&mut h, "Top", [20.0, 0.0], [32.0, 0.0], 5.0);
    let measure = |h: &mut crate::scenario::Harness, side: i32, top: i32| {
        let between = json!([{"body": "Side", "edges": [[side, 0, 3]]}, {"body": "Top", "edges": [[top, 0, 3]]}]);
        let reply = h.app.run("inspect.continuity", json!({"between": between, "add": true})).unwrap();
        super::pin_between(&h.app, &reply);
    };
    measure(&mut h, 20, 20);
    assert_eq!((h.app.session.continuity_open.len(), marks().len()), (1, 2), "the seam and its open piece");
    measure(&mut h, 0, 32);
    let open = |length: f64| super::open_label(&h.app, length);
    assert_eq!(h.app.session.continuity_open.len(), 3);
    assert_eq!(marks(), [open(8.0), open(5.0)]);
}

/// What the analysis cannot take is not put in a field, and the status line says why.
#[test]
fn a_solid_is_no_side_of_a_seam_between_bodies() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"})).unwrap();
    h.settle();
    h.step(&json!({"start": "inspect.continuity"})).unwrap();
    h.frame();
    click_card(&mut h, "continuity_between:1");
    h.step(&json!({"click": {"world": [10, 10, 20]}})).unwrap();
    assert_eq!(between().sides, [None, None]);
    assert!(format!("{:?}", h.app.status).contains("no open edge"), "{:?}", h.app.status);
    assert_eq!(h.app.session.continuity.len(), 12, "the seams shown stay");
}

/// Minimum Radius takes a click on a 3D sketch curve in an open sketch and marks its radius: 13 mm
/// for an arc 1 high over a chord of 10, (25 + 1)/2.
#[test]
fn minimum_radius_marks_a_clicked_3d_sketch_curve() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create3d", json!({})).unwrap();
    h.app.run("sketch.arc3d", json!({"start": [25, 0, 8], "through": [30, 0, 9], "end": [35, 0, 8]})).unwrap();
    h.call("ui.view", json!({"view": "home"}));
    h.settle();
    h.step(&json!({"start": "inspect.minimum_radius"})).unwrap();
    h.step(&json!({"click": {"world": [30, 0, 9]}})).unwrap();
    assert_eq!(marks(), ["R min 13.00 mm"], "{:?}", h.app.status);
}
