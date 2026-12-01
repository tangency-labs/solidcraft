use super::*;
use crate::scenario::Harness;
use serde_json::json;

fn with_box() -> Harness {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h
}

fn open(h: &mut Harness) {
    h.app.start("fab.slice");
    h.frames(3);
}

fn form(h: &mut Harness) -> &mut Fab {
    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(Kind::Fab(k)) => k.as_mut(),
        _ => panic!("no Slice for Laser / CNC window"),
    }
}

fn shown(label: &str) -> bool {
    crate::scenario::rect_of(&format!("dialog:row:{label}")).is_some()
}

#[test]
fn the_ribbon_opens_the_window_and_close_shuts_it() {
    let mut h = with_box();
    open(&mut h);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Fab(_))));
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.inputs.is_empty()), "one solid body: nothing to pick");
    assert!(shown("Sheet thickness"));
    // It slices at once on opening (the result or the refusal comes back from another thread).
    let began = std::time::Instant::now();
    while h.app.fab.result.is_none() {
        assert!(began.elapsed().as_secs() < 30, "no slicing came back");
        h.frames(1);
    }
    form(&mut h).thickness = "4 mm".into();
    h.step(&json!({"widget": "Close"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none());
    assert!(!h.app.fab.working() && h.app.fab.result.is_none(), "closing drops the slicing");
    // The next window starts from these settings.
    open(&mut h);
    assert_eq!(form(&mut h).thickness, "4 mm");
}

#[test]
fn a_programmatic_slice_opens_no_window() {
    let mut h = with_box();
    let _ = h.app.run("fab.slice", json!({}));
    h.frames(2);
    assert!(h.app.dialog.is_none());
}

#[test]
fn each_style_sends_the_settings_it_reads() {
    let h = Harness::new();
    let app = &h.app;
    let mut k = Fab::new(&app.session.doc);
    let p = params(app, &k, &[]).unwrap();
    for (key, want) in [
        ("style", json!("stacked")),
        ("axis", json!("Z")),
        ("thickness", json!(3.0)),
        ("play", json!(0.2)),
        ("dowels", json!(2)),
        ("dowel_diameter", json!(6.0)),
        ("guide_outline", json!(true)),
        ("wall", json!(4.0)),
        ("machine", json!("laser")),
        ("kerf", json!(0.15)),
        ("sheet_width", json!(600.0)),
        ("sheet_height", json!(400.0)),
        ("gap", json!(3.0)),
        ("labels", json!(true)),
        ("sheets", json!(true)),
        ("geometry", json!(true)),
    ] {
        assert_eq!(p[key], want, "{key} in {p}");
    }
    for key in ["spacing", "count", "rod_diameter", "plate_margin", "tool_diameter", "body"] {
        assert!(p.get(key).is_none(), "stacked layers send no {key}: {p}");
    }

    k.style = ROD;
    k.axis = 0;
    let p = params(app, &k, &[]).unwrap();
    assert_eq!(
        (p["axis"].clone(), p["rod_diameter"].clone(), p["spacing"].clone(), p["count"].clone()),
        (json!("X"), json!(8.0), json!(0.0), json!(0))
    );
    assert!(p.get("dowels").is_none() && p.get("plate_margin").is_none());

    k.style = 2;
    k.axis = 2;
    let p = params(app, &k, &[]).unwrap();
    assert_eq!(p["style"], "base");
    assert_eq!(p["axis"], "Y", "a base plate is sliced across X or Y");
    assert_eq!(p["plate_margin"], 10.0);

    k.style = WAFFLE;
    k.spacing = "12".into();
    k.count = "5".into();
    let p = params(app, &k, &[]).unwrap();
    assert!(p.get("axis").is_none() && p.get("plate_margin").is_none(), "{p}");
    assert_eq!((p["spacing"].clone(), p["count"].clone()), (json!(12.0), json!(5)));

    k.machine = 1;
    let p = params(app, &k, &[]).unwrap();
    assert_eq!(p["machine"], "cnc");
    assert_eq!(p["tool_diameter"], 3.175);
    assert!(p.get("kerf").is_none());

    k.count = "2.5".into();
    assert!(matches!(params(app, &k, &[]), Err(Problem::Field(e)) if e.starts_with("Number of slices:")));
    k.count = "0".into();
    k.thickness = "3 +".into();
    assert!(matches!(params(app, &k, &[]), Err(Problem::Field(e)) if e.starts_with("Sheet thickness:")));
}

/// Keep sends nothing (the command's default), Drop all only `loose`, Drop below `loose` and its
/// area; the area row shows only for Drop below.
#[test]
fn the_loose_pieces_choice_sends_only_the_keys_it_reads() {
    let mut h = with_box();
    open(&mut h);
    assert!(shown("Loose pieces") && !shown("Smallest piece kept"));
    let p = {
        let k = form(&mut h).clone();
        params(&h.app, &k, &[])
    }
    .unwrap();
    assert!(p.get("loose").is_none() && p.get("loose_area").is_none(), "{p}");
    form(&mut h).loose = 2;
    h.frames(2);
    assert!(!shown("Smallest piece kept"));
    let p = {
        let k = form(&mut h).clone();
        params(&h.app, &k, &[])
    }
    .unwrap();
    assert_eq!(p["loose"], "drop_all");
    assert!(p.get("loose_area").is_none(), "{p}");
    form(&mut h).loose = 1;
    form(&mut h).loose_area = "2.5 cm²".into();
    h.frames(2);
    assert!(shown("Smallest piece kept"));
    let p = {
        let k = form(&mut h).clone();
        params(&h.app, &k, &[])
    }
    .unwrap();
    assert_eq!((p["loose"].clone(), p["loose_area"].clone()), (json!("drop_below"), json!(250.0)));
    form(&mut h).loose_area = "lots".into();
    assert!(matches!({ let k = form(&mut h).clone(); params(&h.app, &k, &[]) }, Err(Problem::Field(e)) if e.starts_with("Smallest piece kept:")));
}

#[test]
fn the_form_takes_as_many_dowels_as_the_recipe() {
    let h = Harness::new();
    let app = &h.app;
    let mut k = Fab::new(&app.session.doc);
    k.dowels = "64".into();
    assert_eq!(params(app, &k, &[]).unwrap()["dowels"], json!(64));
}

#[test]
fn lengths_follow_the_design_unit() {
    let mut h = Harness::new();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    let mut k = Fab::new(&h.app.session.doc);
    assert!(k.thickness.ends_with(" in"), "{}", k.thickness);
    let p = params(&h.app, &k, &[]).unwrap();
    assert!((p["thickness"].as_f64().unwrap() - 3.0).abs() < 1e-9, "{p}");
    assert!((p["sheet_width"].as_f64().unwrap() - 600.0).abs() < 1e-9, "{p}");
    k.thickness = "0.25".into();
    let p = params(&h.app, &k, &[]).unwrap();
    assert!((p["thickness"].as_f64().unwrap() - 6.35).abs() < 1e-9, "{p}");
}

#[test]
fn several_bodies_ask_which_to_slice() {
    let mut h = with_box();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "base": [100, 0, 0], "operation": "new"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    open(&mut h);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.len(), 1, "a body pick");
    assert_eq!(h.app.fab.problem, Some(Problem::PickBody));
    assert!(h.app.fab.result.is_none(), "nothing is sliced until a body is picked");
    let name = crate::open_meshing::session_world(&h.app.session).bodies[0].name.clone();
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Body { name: name.clone() });
    let (k, inputs) = (form(&mut h).clone(), h.app.dialog.as_ref().unwrap().inputs.clone());
    assert_eq!(params(&h.app, &k, &inputs).unwrap()["body"], json!(name));
}

#[test]
fn the_rows_follow_the_style_and_the_machine() {
    let mut h = with_box();
    open(&mut h);
    assert!(shown("Stacking axis") && shown("Dowel holes") && shown("Dowel diameter") && shown("Kerf") && shown("Material around holes"));
    assert!(!shown("Rod diameter") && !shown("Slice spacing") && !shown("Number of slices") && !shown("Plate margin") && !shown("Bit diameter"));
    form(&mut h).style = ROD;
    h.frames(2);
    assert!(shown("Rod axis") && shown("Rod diameter") && shown("Slice spacing") && shown("Number of slices"));
    assert!(!shown("Dowel holes") && !shown("Plate margin"));
    form(&mut h).style = 3;
    h.frames(2);
    assert!(shown("Slicing axis") && shown("Plate margin") && !shown("Rod diameter"));
    form(&mut h).style = WAFFLE;
    form(&mut h).machine = 1;
    h.frames(2);
    assert!(!shown("Slicing axis") && !shown("Rod axis") && !shown("Stacking axis") && !shown("Plate margin"));
    assert!(shown("Bit diameter") && !shown("Kerf"));
}

#[test]
fn a_new_style_starts_on_its_own_axis() {
    let mut h = with_box();
    open(&mut h);
    assert_eq!(form(&mut h).axis, 2);
    h.step(&json!({"widget": "Stacked layers"})).unwrap();
    h.step(&json!({"widget": "Slices on a rod"})).unwrap();
    h.frames(2);
    assert_eq!((form(&mut h).style, form(&mut h).axis), (ROD, 0));
}

fn result() -> Value {
    json!({
        "body": "Body1", "style": "rod", "thickness": 3.0, "count": 9,
        "parts": [
            {"name": "S1", "kind": "slice", "copies": 6, "area_mm2": 1.0, "width_mm": 1.0, "height_mm": 1.0},
            {"name": "R", "kind": "spacer", "copies": 3, "area_mm2": 1.0, "width_mm": 1.0, "height_mm": 1.0}
        ],
        "warnings": [
            {"code": "no_material", "message": "No material at X = 12.5 mm: that slice is left out", "axis": "X", "at": 12.5},
            {"code": "falls_apart", "message": "S1 falls apart into 2 pieces", "part": "S1", "pieces": 2},
            {"code": "dowels_short", "message": "Room for 1 of 2 dowel holes in every layer", "placed": 1, "wanted": 2},
            {"code": "rod_hub", "message": "S2: …", "part": "S2"},
            {"code": "gaps_not_whole", "message": "…", "thickness": 3.0},
            {"code": "never_cross", "message": "The two sets of slices never cross: nothing holds them together"},
            {"code": "something_new", "message": "Something new"}
        ],
        "sheet_size": [600.0, 400.0],
        "sheets": [{"parts": ["S1"], "cuts": 1, "engraved": 0}, {"parts": ["R"], "cuts": 1, "engraved": 0}]
    })
}

#[test]
fn the_summary_counts_parts_by_kind_and_sheets() {
    let h = Harness::new();
    let mut v = result();
    assert_eq!(summary(&h.app, &v), "9 parts (6 slices, 3 spacer rings) on 2 sheets");
    v["parts"] = json!([
        {"name": "S1", "kind": "slice", "copies": 4},
        {"name": "Base", "kind": "plate", "copies": 1}
    ]);
    v["count"] = json!(5);
    v["sheets"] = json!([{"parts": []}]);
    assert_eq!(summary(&h.app, &v), "5 parts (4 slices, 1 plate) on 1 sheet");
    v["sheets"] = json!([]);
    assert_eq!(summary(&h.app, &v), "5 parts (4 slices, 1 plate)");
    // one part reads as one
    v["parts"] = json!([{"name": "S1", "kind": "slice", "copies": 1}]);
    v["count"] = json!(1);
    v["sheets"] = json!([{"parts": []}]);
    assert_eq!(summary(&h.app, &v), "1 part (1 slice) on 1 sheet");
}

#[test]
fn warnings_are_worded_by_their_code() {
    let h = Harness::new();
    let lines = warnings(&h.app, &result());
    let mm = |v: f64| crate::prefs::show_mm(&h.app, v, 1);
    assert_eq!(
        lines,
        [
            format!("No material at X = {}: that slice is left out", mm(12.5)).as_str(),
            "S1 falls apart into 2 pieces",
            "Room for 1 of 2 dowel holes in every layer",
            "S2: the rod misses it, so it gets a hub around the rod",
            format!("The gaps between slices are not a whole number of sheets: use a spacing that is a multiple of {} for exact spacers", mm(3.0))
                .as_str(),
            "The two sets of slices never cross: nothing holds them together",
            "… and 1 more",
        ]
    );
    let mut v = result();
    v["warnings"] = json!([{"code": "never_cross", "message": "x"}, {"code": "something_new", "message": "Something new"}]);
    assert_eq!(warnings(&h.app, &v), ["The two sets of slices never cross: nothing holds them together", "Something new"]);
    v["warnings"] = json!([
        {"code": "loose_dropped", "message": "x", "part": "L3", "pieces": 1, "area": 900.0},
        {"code": "loose_dropped", "message": "x", "part": "L4", "pieces": 2, "area": 2400.0}
    ]);
    let mm2 = |v: f64| crate::prefs::show_mm(&h.app, v, 2);
    assert_eq!(
        warnings(&h.app, &v),
        [format!("L3: 1 loose piece ({}) was left out", mm2(900.0)), format!("L4: 2 loose pieces ({}) were left out", mm2(2400.0))]
    );
}

#[test]
fn warnings_follow_the_language() {
    let mut h = Harness::new();
    h.app.preferences.language = "de".into();
    let lines = warnings(&h.app, &result());
    assert_ne!(lines[1], "S1 falls apart into 2 pieces");
    assert!(lines[1].contains("S1") && lines[1].contains('2'), "{}", lines[1]);
}

#[test]
fn a_part_too_big_for_the_sheet_is_worded_by_the_window() {
    let mut h = Harness::new();
    let mut v = result();
    v["sheets_error"] = json!("fab.slice: L1 (100.2 x 60.2 mm) does not fit on a 80 x 80 mm sheet with a 5 mm margin");
    v["does_not_fit"] =
        json!({"part": "L1", "width_mm": 100.15, "height_mm": 60.15, "sheet_width_mm": 80.0, "sheet_height_mm": 80.0, "margin_mm": 5.0});
    let mm = |v: f64| crate::prefs::show_mm(&h.app, v, 1);
    let want = format!(
        "L1 ({} x {}) does not fit on a {} x {} sheet with a {} margin: use a bigger sheet",
        mm(100.15),
        mm(60.15),
        mm(80.0),
        mm(80.0),
        mm(5.0)
    );
    assert_eq!(sheets_error(&h.app, &v).as_deref(), Some(want.as_str()));
    h.app.preferences.language = "de".into();
    let de = sheets_error(&h.app, &v).unwrap();
    assert!(de.contains("L1") && de != want, "{de}");
    // a router's part keeps half the bit more from each edge, and the message says so
    h.app.preferences.language = "en".into();
    v["does_not_fit"]["tool_diameter_mm"] = json!(6.0);
    let mm = |v: f64| crate::prefs::show_mm(&h.app, v, 1);
    let want = format!(
        "L1 ({} x {}) does not fit on a {} x {} sheet with a {} margin plus half the {} bit at each edge: use a bigger sheet",
        mm(100.15),
        mm(60.15),
        mm(80.0),
        mm(80.0),
        mm(5.0),
        mm(6.0)
    );
    assert_eq!(sheets_error(&h.app, &v).as_deref(), Some(want.as_str()));
    let bit = mm(6.0);
    for language in ["ar", "de", "he", "ja", "ko", "vi", "zh"] {
        h.app.preferences.language = language.into();
        let text = sheets_error(&h.app, &v).unwrap();
        assert!(text.contains("L1") && text.contains(&bit) && text != want, "{language}: {text}");
    }
    // any other reason is the command's own words
    v["does_not_fit"] = Value::Null;
    v["sheets_error"] = json!("fab.slice: too much to cut: parts");
    assert_eq!(sheets_error(&h.app, &v).as_deref(), Some("fab.slice: too much to cut: parts"));
}

#[test]
fn the_export_stem_drops_the_sheet_extension() {
    assert_eq!(stem("/tmp/a/vase-sheets.dxf"), "/tmp/a/vase-sheets");
    assert_eq!(stem("C:\\x\\Vase.SVG"), "C:\\x\\Vase");
    assert_eq!(stem("/tmp/plain"), "/tmp/plain");
}

#[test]
fn shapes_place_every_copy_and_fill_every_sheet() {
    let square = json!([[0, 0], [10, 0], [10, 10], [0, 10]]);
    let at = |z: f64| json!({"origin": [0, 0, z], "u": [1, 0, 0], "v": [0, 1, 0], "n": [0, 0, 1]});
    let v = json!({
        "thickness": 2.0,
        "parts": [{"name": "L1", "kind": "slice", "copies": 2, "rings": [square], "places": [at(1.0), at(3.0)]},
                  {"name": "P", "kind": "plate", "copies": 1, "rings": [square], "places": [at(-5.0)]}],
        "sheets": [{"cut_rings": [square, [[2, 2], [4, 2], [4, 4], [2, 4]]]}]
    });
    let (plates, fills, copies) = shapes(&v);
    assert_eq!(plates.len(), 3);
    assert_eq!(copies, 3);
    assert_eq!(plates.iter().filter(|(_, slice)| *slice).count(), 2);
    let volume: f64 = plates.iter().map(|(m, _)| m.measure().volume).sum();
    assert!((volume - 3.0 * 200.0).abs() < 1e-6, "{volume}");
    let area: f64 = fills[0].iter().map(|[a, b, c]| ((*b - *a).cross(*c - *a) * 0.5).abs()).sum();
    assert!((area - 96.0).abs() < 1e-6, "{area}");
}

#[test]
fn the_sheets_view_takes_the_flat_camera() {
    let mut h = with_box();
    open(&mut h);
    assert!(!crate::dialogs_sheet::flat_active(&h.app));
    h.step(&json!({"widget": "Sheets"})).unwrap();
    h.frames(2);
    assert!(sheets_active(&h.app) && crate::dialogs_sheet::flat_active(&h.app));
    assert_eq!(crate::navigation_bar_view::canvas_caps(&h.app), crate::navigation::NavCaps { orbit: false, pick: false });
}

fn wait_ready(h: &mut Harness) {
    let began = std::time::Instant::now();
    while h.app.fab.busy() || h.app.fab.result.is_none() {
        assert!(began.elapsed().as_secs() < 60, "no slicing came back");
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.frames(1);
    }
    h.frames(2);
}

#[test]
fn a_closed_window_leaves_its_slicing_among_the_bounded_detached_jobs() {
    let mut h = with_box();
    open(&mut h);
    wait_ready(&mut h);
    // A slicing still running when the window closes.
    let (slicing_tx, slicing_rx) = std::sync::mpsc::channel::<Computed>();
    let progress = Arc::new(Progress::default());
    h.app.fab.running = Some(((json!({}), 0), slicing_rx));
    h.app.fab.progress = Some(progress.clone());
    h.step(&json!({"widget": "Close"})).unwrap();
    h.frames(2);
    assert!(progress.is_cancelled() && h.app.fab.running.is_none(), "closing asks the slicing to stop");
    // It counts with the previews left behind: with two of them running, a new job waits.
    assert!(h.app.preview.room());
    let (other_tx, other_rx) = std::sync::mpsc::channel::<()>();
    h.app.preview.leave_behind(other_rx, &Progress::default());
    assert!(!h.app.preview.room(), "the closed window's slicing still counts");
    drop(slicing_tx);
    assert!(h.app.preview.room(), "until its thread ends");
    drop(other_tx);
}

#[test]
fn sheets_written_after_the_window_closed_are_told_on_the_status_line() {
    let mut h = with_box();
    open(&mut h);
    wait_ready(&mut h);
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.fab.exporting = Some(rx);
    h.step(&json!({"widget": "Close"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none() && h.app.fab.exporting.is_some(), "the writing goes on");
    tx.send(Err("the disk is full".to_string())).unwrap();
    h.frames(2);
    assert!(h.app.fab.exporting.is_none());
    let (text, _, error) = h.app.status.clone().expect("a status line");
    assert!(error && text.contains("the disk is full"), "{text}");
    // A writing that went well says where the files are.
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.fab.exporting = Some(rx);
    tx.send(Ok(json!({"files": [{"path": "/sheets/box-sheet1.dxf"}]}))).unwrap();
    h.frames(2);
    let (text, _, error) = h.app.status.clone().expect("a status line");
    assert!(!error && text.starts_with("Wrote 1 file to") && text.contains("sheets"), "{text}");
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.fab.exporting = Some(rx);
    tx.send(Ok(json!({"files": [{"path": "/sheets/box-sheet1.dxf"}, {"path": "/sheets/box-sheet1.svg"}]}))).unwrap();
    h.frames(2);
    let (text, _, _) = h.app.status.clone().expect("a status line");
    assert!(text.starts_with("Wrote 2 files to"), "{text}");
}

#[test]
fn a_bad_field_holds_the_export_until_it_is_mended() {
    let mut h = with_box();
    open(&mut h);
    wait_ready(&mut h);
    assert!(crate::scenario::count_of("fab:ready") == Some(1.0));
    let thickness = form(&mut h).thickness.clone();
    form(&mut h).thickness = "x".into();
    h.frames(2);
    // The last parts stay drawn, but Export sheets… would write settings the form no longer shows.
    assert!(h.app.fab.problem.is_some() && h.app.fab.result.is_some());
    assert!(crate::scenario::count_of("fab:ready") == Some(0.0), "the export is held");
    form(&mut h).thickness = thickness;
    wait_ready(&mut h);
    assert!(h.app.fab.problem.is_none() && crate::scenario::count_of("fab:ready") == Some(1.0));
}

#[test]
fn a_sphere_shows_its_parts_assembled_then_its_sheets() {
    let mut h = Harness::new();
    h.app.run("solid.sphere", json!({"radius": 40})).unwrap();
    open(&mut h);
    wait_ready(&mut h);
    let v = h.app.fab.result.clone().unwrap().unwrap_or_else(|e| panic!("{e}"));
    assert!(v["count"].as_u64().unwrap_or(0) > 5, "{}", v["count"]);
    assert!(!h.app.fab.plates.is_empty() && h.app.preview.active, "the parts are drawn assembled");
    assert_eq!(h.app.preview.effective_replaced(), [v["body"].as_str().unwrap().to_string()], "in place of the body");
    assert!(crate::scenario::count_of("fab:ready") == Some(1.0));
    // A change waits for the settings to settle, then slices again.
    let before = h.app.fab.generation;
    form(&mut h).thickness = "6 mm".into();
    h.frames(1);
    assert!(h.app.fab.busy());
    // Export sheets… writes only what is shown: it waits for the change to be sliced.
    h.frames(1);
    assert!(h.app.fab.busy() && crate::scenario::count_of("fab:ready") == Some(0.0), "the export is held");
    wait_ready(&mut h);
    assert!(h.app.fab.generation > before);
    assert_eq!(h.app.fab.result.as_ref().unwrap().as_ref().unwrap()["thickness"], 6.0);
    h.step(&json!({"widget": "Sheets"})).unwrap();
    h.frames(3);
    assert!(!h.app.preview.active, "the sheets view draws no parts in 3D");
    assert!(!h.app.fab.fills.is_empty() && h.app.flat_view.fitted, "the sheets are framed");
}

#[test]
fn a_preview_short_of_the_parts_says_how_many_it_shows() {
    let mut h = Harness::new();
    h.app.run("solid.sphere", json!({"radius": 40})).unwrap();
    open(&mut h);
    wait_ready(&mut h);
    let total = h.app.fab.copies;
    assert!(total > 5 && h.app.fab.plates.len() == total, "every part is drawn: {} of {total}", h.app.fab.plates.len());
    assert!(crate::scenario::rects("dialog:status:The view shows").is_empty(), "no partial line while every part is drawn");
    // past MAX_TRIANGLES the plates stop short of the copies: the window says so
    h.app.fab.plates.truncate(total - 2);
    h.frames(2);
    let line = format!("dialog:status:The view shows {} of {total} parts", total - 2);
    assert!(crate::scenario::rect_of(&line).is_some(), "{:?}", crate::scenario::rects("dialog:status:"));
}

/// The Sheets view frames every sheet whole, the caption gap above the top one and a margin
/// round all; one sheet or many.
#[test]
fn the_sheets_frame_holds_every_sheet_and_the_top_caption() {
    let (w, h) = (600.0, 400.0);
    for count in [1, 2, 5] {
        let (lo, hi) = super::sheets_frame(w, h, count);
        let pitch = h * 1.12;
        let bottom = -((count - 1) as f64) * pitch;
        assert!(lo.0 < 0.0 && hi.0 > w, "{count}: {lo:?} {hi:?}");
        assert!(lo.1 < bottom, "{count}: the last sheet's bottom is inside");
        assert!(hi.1 >= h + 0.12 * h, "{count}: the top caption's gap is inside");
    }
    assert_eq!(super::sheets_frame(w, h, 0), super::sheets_frame(w, h, 1));
}

/// The "Slicing…" line comes and goes above the fields while a changed thickness is sliced
/// again: the field being typed in keeps the keyboard, so the next keys go on into it and not to
/// the app's shortcuts (the ribbon jumped to Manage, 2026-11-28).
#[test]
fn the_thickness_field_keeps_the_keyboard_while_it_is_sliced_again() {
    let mut h = with_box();
    open(&mut h);
    wait_ready(&mut h);
    let row = crate::scenario::rect_of("dialog:row:Sheet thickness").expect("the Sheet thickness row");
    let at = egui::pos2(row.right() - 8.0, row.center().y);
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(2);
    let field = h.ctx.memory(|m| m.focused()).expect("a click in Sheet thickness takes the keyboard");
    form(&mut h).thickness.clear();
    h.frames(1);
    h.step(&json!({"text": "4"})).unwrap();
    h.frames(1);
    assert_eq!(form(&mut h).thickness, "4");
    // Past the pause the change is sliced: the line comes, then the result.
    let began = std::time::Instant::now();
    let mut saw_busy = false;
    while !saw_busy || h.app.fab.busy() {
        assert!(began.elapsed().as_secs() < 60, "no slicing came back");
        saw_busy |= h.app.fab.busy();
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(field), "the field lost the keyboard while it was sliced");
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.frames(1);
    }
    h.frames(2);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(field), "the field lost the keyboard when the result came in");
    h.step(&json!({"text": "."})).unwrap();
    h.step(&json!({"text": "5"})).unwrap();
    h.frames(1);
    assert_eq!(form(&mut h).thickness, "4.5", "the next keys go on into the field");
}

/// Enter in a field of the window takes the typed value, as clicking elsewhere does, and leaves
/// the window open: it has no OK for Enter to run, and the change is sliced again.
#[test]
fn enter_in_a_field_keeps_the_window_and_slices_the_value() {
    let mut h = with_box();
    open(&mut h);
    wait_ready(&mut h);
    let row = crate::scenario::rect_of("dialog:row:Sheet thickness").expect("the Sheet thickness row");
    let at = egui::pos2(row.right() - 8.0, row.center().y);
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(2);
    assert!(h.ctx.memory(|m| m.focused()).is_some(), "a click in Sheet thickness takes the keyboard");
    form(&mut h).thickness.clear();
    h.frames(1);
    h.step(&json!({"text": "5"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Fab(_))), "Enter closed the window");
    assert_eq!(form(&mut h).thickness, "5");
    let began = std::time::Instant::now();
    while h.app.fab.result.as_ref().and_then(|r| r.as_ref().ok()).is_none_or(|r| r["thickness"] != 5.0) {
        assert!(began.elapsed().as_secs() < 60, "the typed thickness was not sliced");
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.frames(1);
    }
    assert!(h.app.dialog.is_some(), "the window stays open after the slicing");
}
