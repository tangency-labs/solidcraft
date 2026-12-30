use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::geom::{MeshGeom as _, Vec3Geom as _};

use super::*;
use crate::dialogs::{Kind, apply_commands, edge_sel};
use crate::preselect_tests::thread_face;
use crate::scenario::{self, Harness};
use solidcraft_theme::Tokens;

/// A thread dialog on an 8 mm shaft 10 mm long, the face picked, in a window tall enough for
/// every row without scrolling the fields.
fn shaft() -> Harness {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":1600}));
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"radius":4,"height":10})).unwrap();
    h.app.session.selection = vec![thread_face(&h.app, "Body1")];
    h.step(&json!({"start":"solid.thread"})).unwrap();
    h.frames(2);
    h
}

#[test]
fn a_new_thread_leaves_the_flank_layout_out_and_an_edit_keeps_its_saved_layout() {
    for continuous in [false, true] {
        let mut h = shaft();
        h.app.session.selection = vec![thread_face(&h.app, "Body1")];
        h.app.dialog = crate::dialogs::Dialog::for_command(&h.app, "solid.thread");
        // Continuous flanks are the command's default, so a new thread's dialog never sends the field.
        assert_eq!(params(&h).get("continuous_flanks"), None);
        // A saved thread (an old design's has the historical layout) keeps its layout when edited.
        h.app.run("solid.thread", json!({"face": [4,0,5], "designation": "M8", "continuous_flanks": continuous})).unwrap();
        let saved = h.app.session.doc.features.last().unwrap().clone();
        let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.thread").unwrap();
        crate::dialogs_thread::reopen(&mut d, &h.app.session, &saved);
        assert_eq!(d.extra["continuous_flanks"], json!(continuous));
    }
}

fn click(h: &mut Harness, handles: &[&str]) {
    for handle in handles {
        h.step(&json!({"click":{"handle":handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
    }
    h.frames(2);
}

pub(crate) fn choose(h: &mut Harness, row: &str, choice: &str) {
    click(h, &[&format!("dialog:{row}"), &format!("dialog:{row}:{choice}")]);
}

/// Choose `choice` in the long list of the dropdown `row` (the Series lists, a series' sizes),
/// scrolling the list, as a person would, until the choice is in view: each turn of the mouse
/// wheel, over the choice's own column at the list's middle height (the list's clip spans the
/// window's width: a list that scrolls only up and down is not clipped across), brings it to the
/// list's middle and is followed until its smoothing ends, so the click never lands on moving
/// content. In view is the whole of its height inside the list's visible part. The Hole dialog's
/// tests and the thread tests of `preselect_tests` choose with it too.
pub(crate) fn choose_listed(h: &mut Harness, row: &str, choice: &str) {
    click(h, &[&format!("dialog:{row}")]);
    let target = format!("dialog:{row}:{choice}");
    // Where the list and the option were at each turn, for the refusal below.
    let mut seen = Vec::new();
    for _ in 0..16 {
        let list = scenario::rect_of(&format!("dialog:list:{row}")).unwrap_or_else(|| panic!("the {row} list is open"));
        let at = scenario::rect_of(&target).unwrap_or_else(|| panic!("{target} is listed"));
        if list.y_range().contains(at.top()) && list.y_range().contains(at.bottom()) {
            click(h, &[&target]);
            return;
        }
        seen.push((list, at.center().y));
        h.call("ui.scroll", json!({"x":at.center().x,"y":list.center().y,"delta":list.center().y - at.center().y}));
        h.frames(2);
        for _ in 0..120 {
            if h.ctx.input(|input| !input.is_scrolling()) {
                break;
            }
            h.frames(1);
        }
    }
    panic!("{target} could not be brought into the {row} list's view (the list's visible part and the option's middle at each turn: {seen:?})");
}

fn type_in(h: &mut Harness, row: &str, text: &str) {
    click(h, &[&format!("dialog:{row}")]);
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":text})).unwrap();
    h.frames(2);
}

fn params(h: &Harness) -> serde_json::Value {
    apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0).1
}

fn options(h: &Harness) -> Options {
    match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Thread { options, .. } => options.clone(),
        k => panic!("{k:?}"),
    }
}

/// A dense row of the dialog, the same height as every other row.
fn shown(row: &str) -> bool {
    let rect = scenario::rect_of(&format!("dialog:row:{row}"));
    if let Some(rect) = rect {
        assert_eq!(rect.height(), Tokens::get().control_height, "{row}");
    }
    rect.is_some()
}

/// Every option of the command, set in the dialog, reaches it under the command's names.
#[test]
fn every_option_reaches_the_command() {
    let mut h = shaft();
    let untouched = params(&h);
    assert_eq!(
        untouched.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["faces", "single_face_selection"],
        "default thread options stay out of the command: {untouched}"
    );
    choose_listed(&mut h, "thread.series", "thread.series.trapezoidal");
    // The Size list writes a trapezoidal size as ISO 2902 does, a space after the symbol: Tr 20x4.
    choose_listed(&mut h, "Size", "Tr 20x4");
    assert_eq!(params(&h)["designation"], "Tr 20x4", "a new size takes its standard pitch");
    type_in(&mut h, "Designation", "Tr20x2");
    choose_listed(&mut h, "Size", "Tr 20x4");
    choose(&mut h, "Hand", "Left");
    choose(&mut h, "thread.interleaved_grooves", "2");
    choose(&mut h, "Extent", "Length");
    type_in(&mut h, "Length", "6 mm");
    click(&mut h, &["dialog:Modeled"]);
    choose(&mut h, "End", "ui.fade");
    type_in(&mut h, "Fade Length", "1.5 mm");
    choose(&mut h, "Chamfer", "Start");
    type_in(&mut h, "Chamfer Angle", "30 deg");
    type_in(&mut h, "Chamfer Depth", "0.5 mm");
    let mut p = params(&h);
    p.as_object_mut().unwrap().remove("faces");
    p.as_object_mut().unwrap().remove("single_face_selection");
    assert_eq!(
        p,
        json!({
            "designation": "Tr 20x4", "series": "trapezoidal", "hand": "left", "starts": 2, "extent": "length", "length": "6 mm",
            "ease_out": "1.5 mm", "tip": "start", "chamfer_angle": "30 deg", "chamfer_depth": "0.5 mm",
            "modeled": true,
        })
    );
    // An empty fade length is ISO 3508's standard runout; a square end has none.
    click(&mut h, &["dialog:Fade Length"]);
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"key":"Backspace"})).unwrap();
    h.frames(2);
    choose(&mut h, "Hand", "Both");
    let p = params(&h);
    assert_eq!((&p["ease_out"], &p["hand"]), (&json!("standard"), &json!("both")));
    choose(&mut h, "End", "thread.end_square");
    assert!(params(&h).get("ease_out").is_none());
}

/// Buttress rows only for the buttress forms, the length only with a Length extent, the Up To
/// pick only with an Up To extent, the chamfer only with a chamfered tip, sizes only for the
/// forms with a size list.
#[test]
fn only_the_fields_that_apply_are_shown() {
    let mut h = shaft();
    for row in ["thread.series", "Size", "Designation", "Hand", "thread.interleaved_grooves", "Extent", "Chamfer"] {
        assert!(shown(row), "{row}");
    }
    for row in ["Steep Flank", "Length", "End", "Fade Length", "Chamfer Angle", "Chamfer Depth"] {
        assert!(!shown(row), "{row}");
    }
    let inputs = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect::<Vec<_>>();
    assert_eq!(inputs(&h), ["Cylindrical face"], "a full thread with plain ends starts at no end in particular");

    choose_listed(&mut h, "thread.series", "thread.series.buttress_metric");
    assert!(shown("Steep Flank") && shown("Size"));
    choose(&mut h, "Steep Flank", "Start");
    assert_eq!(params(&h)["steep_flank"], "start");
    choose_listed(&mut h, "thread.series", "thread.series.buttress_inch");
    assert!(shown("Steep Flank") && shown("Size") && !shown("Pitch"), "a size list of ANSI B1.9's preferred sizes for the inch buttress");
    assert_eq!(params(&h)["steep_flank"], "start");
    choose_listed(&mut h, "thread.series", "thread.series.acme");
    assert!(!shown("Steep Flank") && shown("Size") && !shown("Pitch"), "an Acme size names its threads per inch");
    assert!(params(&h).get("steep_flank").is_none(), "the steep flank is a buttress option");

    choose(&mut h, "Extent", "Up to");
    assert_eq!(inputs(&h), ["Cylindrical face", START_END, UP_TO]);
    assert!(!shown("Length"));
    choose(&mut h, "Extent", "Length");
    assert_eq!(inputs(&h), ["Cylindrical face", START_END]);
    assert!(shown("Length"));
    choose(&mut h, "Extent", "Full");
    assert_eq!(inputs(&h), ["Cylindrical face"]);
    click(&mut h, &["dialog:Modeled"]);
    choose(&mut h, "End", "ui.fade");
    assert_eq!(inputs(&h), ["Cylindrical face", START_END], "a runout starts at an end");
    assert!(shown("Fade Length"));
    choose(&mut h, "Chamfer", "Start");
    assert!(shown("Chamfer Angle") && shown("Chamfer Depth"));
    let p = params(&h);
    assert!(p.get("chamfer_angle").is_none() && p.get("chamfer_depth").is_none(), "empty values take ISO 4753's: {p}");
}

#[test]
fn cosmetic_thread_clears_fade_even_when_ends_are_collapsed() {
    let mut h = shaft();
    assert!(!shown("End"));
    click(&mut h, &["dialog:Modeled"]);
    choose(&mut h, "End", "ui.fade");
    type_in(&mut h, "Fade Length", "1 mm");
    assert_eq!(params(&h)["ease_out"], "1 mm");
    click(&mut h, &["dialog:section:Ends"]);
    click(&mut h, &["dialog:Modeled"]);
    assert!(params(&h).get("ease_out").is_none());
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect::<Vec<_>>(), ["Cylindrical face"]);
    click(&mut h, &["dialog:section:Ends"]);
    assert!(!shown("End"));
    assert!(!shown("Fade Length"));
    click(&mut h, &["dialog:Modeled"]);
    assert!(shown("End"));
    assert!(!shown("Fade Length"));
    assert!(params(&h).get("ease_out").is_none());
    choose(&mut h, "End", "ui.fade");
    assert_eq!(params(&h)["ease_out"], "standard", "the previous explicit fade length must not return");
}

/// A full taper still has a direction. The selected rim is optional, reaches the modelled
/// preview and the command, and can be changed when the thread is edited (#33154).
#[test]
fn a_full_taper_thread_keeps_its_start_side_through_preview_and_edit() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":1400}));
    h.app.home.open = false;
    h.app.run("solid.box", json!({"corner":[-30,-30,0],"length":60,"width":60,"height":20,"body_name":"Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"base":[0,0,-1],"radius":10,"height":22,"operation":"cut","targets":["Plate"]})).unwrap();
    h.app.session.selection = vec![thread_face(&h.app, "Plate")];
    h.step(&json!({"start":"solid.thread"})).unwrap();
    h.frames(2);
    type_in(&mut h, "Designation", "1/2-14 NPT");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), ["Cylindrical face", START_END]);
    assert_eq!(d.active, 0, "the optional pick does not take the next click");
    assert!(params(&h).get("from").is_none(), "without a rim the face pick still decides");

    let pick_rim = |h: &mut Harness, z: f64| {
        let at = scenario::rect_of(&format!("dialog:field:{START_END}")).expect("Start side picker").center();
        h.step(&json!({"click":[at.x,at.y]})).unwrap();
        let rim = edge_sel(&h.app.session, Vec3::new(10.0, 0.0, z)).unwrap();
        let d = h.app.dialog.as_mut().unwrap();
        assert_eq!(d.active, 1);
        d.pick(&h.app.session, rim);
        h.frames(2);
    };
    pick_rim(&mut h, 20.0);
    let p = params(&h);
    assert_eq!(p["from"], json!([10.0, 0.0, 20.0]));
    assert!(p.get("extent").is_none() && p.get("length").is_none());
    let mut preview = h.app.dialog.take().unwrap();
    preview.extra.insert("modeled".into(), json!(true));
    let commands = crate::dialogs::preview_commands(&h.app, &preview).unwrap();
    let [(command, args)] = commands.as_slice() else { panic!("expected one thread preview: {commands:?}") };
    assert_eq!(command, "solid.thread");
    assert_eq!(args["modeled"], true);
    assert_eq!(args["from"], p["from"]);

    let id = h.app.run("solid.thread", p).unwrap()["feature"].as_u64().unwrap();
    h.app.edit_feature(id);
    h.frames(2);
    assert_eq!(params(&h)["params"]["from"], json!([10.0, 0.0, 20.0]));
    pick_rim(&mut h, 0.0);
    assert_eq!(params(&h)["params"]["from"], json!([10.0, 0.0, 0.0]));
}

/// The picks: the end the thread starts from, and a plane or a face to run up to.
#[test]
fn the_start_end_and_up_to_picks_reach_the_command() {
    let mut h = shaft();
    choose(&mut h, "Extent", "Length");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.inputs[1].label, d.active), (START_END, 0), "the optional pick does not take the next click");
    let top = edge_sel(&h.app.session, Vec3::new(4.0, 0.0, 10.0)).expect("the top edge");
    let Sel::Edge { point, .. } = top else { panic!("{top:?}") };
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![top];
    assert_eq!(params(&h)["from"], json!([point.x, point.y, point.z]));

    choose(&mut h, "Extent", "Up to");
    let p = params(&h);
    assert_eq!(p["extent"], "up_to");
    assert!(p.get("up_to").is_none() && p.get("length").is_none());
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.inputs[d.active].label, UP_TO, "the new pick is the active one");
    d.inputs[2].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    assert_eq!(params(&h)["up_to"], "XY");
    let face = crate::dialogs::face_sel(&h.app.session, Vec3::new(0.0, 0.0, 0.0)).expect("the bottom face");
    let Sel::Face { point, .. } = face.clone() else { panic!("{face:?}") };
    h.app.dialog.as_mut().unwrap().inputs[2].items = vec![face];
    assert_eq!(params(&h)["up_to"], json!([point.x, point.y, point.z]));
    choose(&mut h, "Extent", "Full");
    let p = params(&h);
    assert!(p.get("extent").is_none() && p.get("up_to").is_none() && p.get("from").is_none(), "{p}");
}

/// A form change keeps a manual size's diameter where the new form lists it, and the other
/// options; a form without that size, or a size the face chose, goes back to the face's size.
#[test]
fn a_form_change_keeps_what_still_applies() {
    let mut h = shaft();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Thread { designation, .. } if designation == "M8"));
    choose(&mut h, "Hand", "Left");
    choose(&mut h, "thread.interleaved_grooves", "3");
    choose(&mut h, "Extent", "Length");
    type_in(&mut h, "Length", "4 mm");
    click(&mut h, &["dialog:Modeled"]);
    choose(&mut h, "End", "ui.fade");
    let kept = options(&h);

    choose_listed(&mut h, "thread.series", "thread.series.trapezoidal");
    assert!(params(&h).get("designation").is_none(), "the face's metric size is not carried to another form");
    choose_listed(&mut h, "Size", "Tr 20x4");
    choose_listed(&mut h, "thread.series", "thread.series.buttress_metric");
    assert_eq!(params(&h)["designation"], "S20x4", "20 mm is a buttress size too");
    choose_listed(&mut h, "thread.series", "thread.series.trapezoidal");
    choose_listed(&mut h, "Size", "Tr 8x1.5");
    choose_listed(&mut h, "thread.series", "thread.series.buttress_metric");
    assert!(params(&h).get("designation").is_none(), "8 mm is not a buttress size");
    choose_listed(&mut h, "thread.series", "thread.series.iso_metric_coarse");
    h.frames(2);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Thread { designation, .. } if designation == "M8"), "the face's size again");
    let now = options(&h);
    assert_eq!(Options { series: kept.series, ..now.clone() }, kept);
    let p = params(&h);
    assert_eq!((&p["hand"], &p["starts"], &p["length"], &p["ease_out"]), (&json!("left"), &json!(3), &json!("4 mm"), &json!("standard")));
}

/// Unified offers the shared UNC/UNF sizes by their full designation, including the pitch;
/// displaying an authored class must keep it in the command and saved dialog.
#[test]
fn unified_form_offers_catalogue_sizes_and_keeps_an_authored_class() {
    let mut h = shaft();
    choose_listed(&mut h, "thread.series", "thread.series.unc");
    assert_eq!(options(&h).series, ThreadItem::Unc);
    assert_eq!(params(&h)["series"], "unc");
    assert!(params(&h).get("designation").is_none(), "the Unified face size is automatic");
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Thread { designation, .. } if designation == "5/16-18 UNC"));
    click(&mut h, &["dialog:Automatic size"]);
    // The Unified sizes are the UNC and UNF series' lists: #10-32 UNF is in the UNF series' list.
    choose_listed(&mut h, "thread.series", "thread.series.unf");
    choose_listed(&mut h, "Size", "#10-32 UNF");
    assert_eq!(params(&h)["designation"], "#10-32 UNF");
    type_in(&mut h, "Designation", "5/16-24 UNF-2A");
    h.frames(2);
    assert_eq!(params(&h)["designation"], "5/16-24 UNF-2A");
    let (command, args) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    h.app.run(&command, args).unwrap();
    let saved = h.app.session.doc.features.last().unwrap().clone();
    let mut dialog = crate::dialogs::Dialog::for_command(&h.app, "solid.thread").unwrap();
    crate::dialogs_thread::reopen(&mut dialog, &h.app.session, &saved);
    assert!(matches!(dialog.kind, Kind::Thread { designation, options, .. } if designation == "5/16-24 UNF-2A" && options.series == ThreadItem::Unf));
}

/// An ISO metric class typed after the size stays through a size or pitch change (the Size list,
/// and the fine series for another pitch, keep it where the new size takes it), and reaches the
/// command and the reopened dialog.
#[test]
fn metric_form_keeps_an_authored_class() {
    let mut h = shaft();
    type_in(&mut h, "Designation", "M8-6g");
    assert_eq!(params(&h)["designation"], "M8-6g");
    choose_listed(&mut h, "Size", "M3");
    assert_eq!(params(&h)["designation"], "M3-6g", "a new size starts with its coarse pitch");
    type_in(&mut h, "Designation", "M8-6g");
    choose_listed(&mut h, "thread.series", "thread.series.iso_metric_fine");
    assert_eq!(params(&h)["designation"], "M8x1-6g");
    let (command, args) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    h.app.run(&command, args).unwrap();
    assert_eq!(h.app.session.model.state().threads[0].designation, "M8x1-6g");
    let saved = h.app.session.doc.features.last().unwrap().clone();
    let mut dialog = crate::dialogs::Dialog::for_command(&h.app, "solid.thread").unwrap();
    crate::dialogs_thread::reopen(&mut dialog, &h.app.session, &saved);
    assert!(matches!(dialog.kind, Kind::Thread { designation, .. } if designation == "M8x1-6g"));
}

/// The dialog shows the command's own error text for options it cannot build.
#[test]
fn the_command_error_is_what_the_dialog_shows() {
    let mut h = shaft();
    type_in(&mut h, "Designation", "Q7");
    let (command, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let saved = h.app.session.doc.to_json();
    let expected = h.app.session.execute(&command, &params).expect_err("Q7 is no thread").to_string();
    assert_eq!(h.app.session.doc.to_json(), saved);
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().expect("the dialog stays open");
    assert!(d.error.as_deref().is_some_and(|e| expected.contains(e) || e.contains(&expected)), "{:?} vs {expected}", d.error);
}

/// The Series lists are the thread catalogue's: its 31 series in its order, each labelled by its
/// own message (`thread.series.<its key>`) under its group's heading, every one offered by the
/// Thread dialog, the square thread among them and Custom last. The Designation field's example
/// is the series' size nearest 20 mm. A designation reads as its series' size: a lead names the
/// pitch, and a metric size is no trapezoidal one; the Size lists give M8 ISO 261's pitches.
#[test]
fn the_series_lists_are_the_catalogues_under_its_groups() {
    crate::i18n::install();
    let catalogue = solidcraft_kernel::threads::items();
    assert_eq!(catalogue.len(), 31);
    assert_eq!(catalogue.last().map(|c| (c.item, c.group)), Some((ThreadItem::Custom, ThreadGroup::Custom)));
    for c in &catalogue {
        let label = series_label(c.item);
        assert_eq!(label, format!("thread.series.{}", threads::series_key(c.item)));
        assert_ne!(solidcraft_ui_text::tr_by_id(label), label, "{label}: a message of its own");
        assert_ne!(solidcraft_ui_text::tr_by_id(group_label(c.group)), group_label(c.group), "{}", c.group_name);
        assert_eq!(group_of(c.item), Some(c.group));
    }
    let mut h = shaft();
    click(&mut h, &["dialog:thread.series"]);
    for c in &catalogue {
        assert!(scenario::handle_at(&format!("dialog:thread.series:{}", series_label(c.item))).is_some(), "{}", c.name);
    }
    click(&mut h, &["dialog:thread.series"]);
    // ISO 2902 writes a trapezoidal size with a space after the symbol: Tr 20x4.
    assert_eq!(example(ThreadItem::Trapezoidal, false), "Tr 20x4");
    assert_eq!(example(ThreadItem::IsoMetricCoarse, false), "M20");
    // ANSI B1.9's preferred inch buttress size nearest 20 mm: 3/4 in (19.05 mm), its first pitch 10
    // threads per inch.
    assert_eq!(example(ThreadItem::ButtressInch, false), "3/4-10 BUTT");
    let read = |text: &str| thread(text).map(|t| (t.major_diameter, t.pitch));
    assert_eq!(read("Tr40x14(P7)"), Some((40.0, 7.0)), "a two-start lead 14 names pitch 7");
    assert!(thread("M10x1").filter(|t| t.series == ThreadItem::Trapezoidal).is_none());
    // ISO 261 gives M8 a coarse pitch of 1.25 mm and fine pitches of 1 and 0.75 mm.
    let m8: Vec<f64> = [ThreadItem::IsoMetricCoarse, ThreadItem::IsoMetricFine]
        .into_iter()
        .flat_map(|series| numbers(series, false).iter().filter(|n| (n.major - 8.0).abs() < 1e-9).map(|n| n.pitch).collect::<Vec<_>>())
        .collect();
    assert_eq!(m8, [1.25, 1.0, 0.75]);
}

/// The pipe threads: a G 1/2 shaft and an Rc 1/2 hole size themselves by the form, list their
/// sizes by designation without a pitch, and offer one start turning one way.
#[test]
fn pipe_forms_size_the_face_with_one_start_turning_one_way() {
    let size = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Thread { designation, .. } => designation.clone(),
        k => panic!("{k:?}"),
    };
    let open = |hole: bool| {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1600,"height":1400}));
        h.app.home.open = false;
        if hole {
            h.app.run("solid.box", json!({"corner":[-20,-20,0],"length":40,"width":40,"height":12,"body_name":"Body1"})).unwrap();
            h.app.run("solid.cylinder", json!({"base":[0,0,-1],"radius":9.2,"height":14,"body_name":"Bore"})).unwrap();
            h.app.run("solid.combine", json!({"target":"Body1","tools":["Bore"],"operation":"cut"})).unwrap();
        } else {
            h.app.run("solid.cylinder", json!({"radius":20.955 / 2.0,"height":15})).unwrap();
        }
        h.app.session.selection = vec![thread_face(&h.app, "Body1")];
        h.step(&json!({"start":"solid.thread"})).unwrap();
        h.frames(2);
        h
    };
    let mut h = open(false);
    choose_listed(&mut h, "thread.series", "thread.series.bspp_g");
    assert_eq!(size(&h), "G 1/2");
    assert!(shown("Size") && shown("Hand") && !shown("Pitch") && !shown("thread.interleaved_grooves"));
    choose(&mut h, "Hand", "Left");
    let p = params(&h);
    assert_eq!((&p["series"], &p["hand"]), (&json!("bspp_g"), &json!("left")));
    choose_listed(&mut h, "thread.series", "thread.series.bspt_r");
    assert_eq!(size(&h), "R 1/2");
    choose_listed(&mut h, "thread.series", "thread.series.npt");
    assert_eq!(params(&h)["series"], json!("npt"));
    // A hand of both, from a form that has it, turns right on a pipe thread.
    choose_listed(&mut h, "thread.series", "thread.series.iso_metric_coarse");
    choose(&mut h, "Hand", "Both");
    choose_listed(&mut h, "thread.series", "thread.series.bspp_g");
    assert!(params(&h).get("hand").is_none(), "right, the default");

    // The Rp form's sizes are the BSPT series' in a hole, which lists Rc 1/2 and Rp 1/2 (ISO 7-1).
    let mut h = open(true);
    choose_listed(&mut h, "thread.series", "thread.series.bspt_r");
    assert_eq!(size(&h), "Rc 1/2", "ISO 7-1 writes the internal taper thread Rc");
    let has_side = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs.iter().any(|i| i.label == START_END);
    assert!(has_side(&h), "the automatic Rc size is tapered");
    let mut automatic = params(&h);
    assert!(automatic.get("designation").is_none());
    choose_listed(&mut h, "Size", "Rp 1/2");
    assert_eq!(size(&h), "Rp 1/2");
    assert!(!has_side(&h), "Rp in the same series is parallel");
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    h.app.session.execute(&cmd, &p).unwrap_or_else(|e| panic!("Rp 1/2 in its hole: {e}"));

    // An automatic thread must recover its start before the dialog refills the picks.
    let mut h = open(true);
    automatic["from"] = json!([9.2, 0.0, 12.0]);
    let id = h.app.run("solid.thread", automatic).unwrap()["feature"].as_u64().unwrap();
    h.app.edit_feature(id);
    h.frames(2);
    assert_eq!(params(&h)["params"]["from"], json!([9.2, 0.0, 12.0]));
}

/// The face's size follows the form.
#[test]
fn the_face_size_follows_the_form() {
    let mut h = shaft();
    let shown_size = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Thread { designation, .. } => designation.clone(),
        k => panic!("{k:?}"),
    };
    assert_eq!(shown_size(&h), "M8");
    choose_listed(&mut h, "thread.series", "thread.series.trapezoidal");
    h.frames(2);
    // ISO 2902 writes a trapezoidal size with a space after the symbol: Tr 8x1.5.
    assert_eq!(shown_size(&h), "Tr 8x1.5");
    assert!(params(&h).get("designation").is_none(), "the face's size stays automatic");
}

/// Editing a saved thread reopens every option it was made with, and OK gives them back.
#[test]
fn a_saved_thread_reopens_with_every_option() {
    for (made, picks) in [
        (
            json!({"designation":"S20x4","steep_flank":"start","hand":"left","starts":2,"length":"12 mm","from":[10,0,20],"modeled":true,
                "ease_out":"1 mm","tip":"start","chamfer_angle":"30 deg","chamfer_depth":"0.5 mm"}),
            vec!["Cylindrical face", START_END],
        ),
        (json!({"designation":"M20","from":[10,0,20],"up_to":[10,0,5]}), vec!["Cylindrical face", START_END, UP_TO]),
        (json!({"designation":"M20","up_to":"XY","from":[10,0,20]}), vec!["Cylindrical face", START_END, UP_TO]),
        (json!({"designation":"M20","length":"8 mm","offset":"3 mm","from":[10,0,20]}), vec!["Cylindrical face", START_END]),
    ] {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1600,"height":1400}));
        h.app.run("solid.cylinder", json!({"radius":10,"height":20})).unwrap();
        let Sel::Face { point, .. } = thread_face(&h.app, "Body1") else { panic!("a face") };
        let mut command = made.clone();
        command["face"] = json!([point.x, point.y, point.z]);
        let id = h.app.run("solid.thread", command).unwrap_or_else(|e| panic!("{made}: {e}"))["feature"].as_u64().unwrap();
        h.app.edit_feature(id);
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs.iter().map(|i| i.label).collect::<Vec<_>>(), picks, "{made}");
        let p = params(&h)["params"].clone();
        for (key, value) in made.as_object().unwrap() {
            match key.as_str() {
                "from" | "up_to" if value.is_array() => {
                    let near = |a: &Value, b: &Value| (0..3).all(|i| (a[i].as_f64().unwrap() - b[i].as_f64().unwrap()).abs() < 0.5);
                    assert!(near(&p[key], value), "{key}: {} vs {value}", p[key]);
                }
                _ => assert_eq!(&p[key], value, "{key} in {p}"),
            }
        }
        let extent = if made.get("length").is_some() { "length" } else { "up_to" };
        assert_eq!(p["extent"], extent);
        if made["designation"] == "S20x4" {
            assert_eq!(p["series"], "buttress_metric", "the series is saved resolved");
            assert!(shown("Steep Flank") && shown("Chamfer Angle") && shown("Fade Length"));
        }
        let (cmd, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
        h.app.session.execute(&cmd, &params).unwrap_or_else(|e| panic!("{made}: OK on the reopened dialog: {e}"));
    }
}

/// A Thread of an older design that takes its series from its designation's words reopens in the
/// series it is built in now: threaded `Size` with no form, it opened trapezoidal with Size at
/// Tr20x4, and with Size changed to M20 it is the ISO metric coarse M20, which the Series row shows,
/// so OK without changes keeps that thread, saving its series and dropping the mark.
#[test]
fn an_older_designs_thread_reopens_in_the_series_its_designation_comes_to() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"Size","expression":"Tr20x4","unit":"text"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius":10,"height":30})).unwrap();
    let id = h.app.run("solid.thread", json!({"face":[10,0,15],"designation":"Size"})).unwrap()["feature"].as_u64().unwrap();
    // What the last release, format 75, wrote: no pending changes, and no series.
    let mut old: serde_json::Value = serde_json::from_str(&h.app.session.doc.to_json()).unwrap();
    old["format"] = json!("solidcraft/75");
    old.as_object_mut().unwrap().remove("format_pending");
    for f in old["features"].as_array_mut().unwrap().iter_mut().filter(|f| f["type"] == "thread") {
        f.as_object_mut().unwrap().remove("series");
    }
    *h.app = crate::SolveApp::new(Session::new(Document::from_json(&old.to_string()).unwrap()), crate::Services::default());
    h.app.run("parameters.change", json!({"name":"Size","expression":"M20"})).unwrap();
    let m20 = |h: &Harness| {
        let state = h.app.session.model.state();
        state.threads.iter().any(|t| t.feature == id && t.series == ThreadItem::IsoMetricCoarse && (t.major_diameter - 20.0).abs() < 1e-9)
    };
    assert!(m20(&h), "{:?}", h.app.session.model.state().threads);
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(matches!(&d.kind, Kind::Thread { designation, options, .. } if designation == "Size" && options.series == ThreadItem::IsoMetricCoarse));
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    let FeatureKind::Thread { series, series_from_designation, .. } = &h.app.session.doc.feature(id).unwrap().kind else { panic!("Thread") };
    assert_eq!((*series, *series_from_designation), (ThreadItem::IsoMetricCoarse, false));
    assert!(m20(&h), "{:?}", h.app.session.model.state().threads);
}

/// A tapped hole of a design saved by 0.52.0 reopens in the Hole window with the drill it was saved
/// with, 1/4-28 UNF at that release's 5.45 mm, which the thread service would not take for the size
/// with no class (its drill is 5.4102 mm), whether its thread is written as the size or given by
/// the text parameter `Size`: the drill field shows 5.45 mm, OK without changes sends it, and the
/// hole keeps it, drilled 5.45 mm across and saved with its mark.
#[test]
fn an_older_designs_tapped_hole_keeps_its_drill_through_ok() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"Size","expression":"1/4-28 UNF","unit":"text"})).unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})).unwrap();
    h.app.run("solid.box", json!({"corner":[40,0,0],"length":20,"width":20,"height":10,"body_name":"Driven","operation":"new"})).unwrap();
    let literal = json!({"position":[10,10,10],"direction":[0,0,-1],"thread":"1/4-28 UNF","targets":["Plate"]});
    let literal = h.app.run("solid.hole", literal).unwrap()["feature"].as_u64().unwrap();
    let driven = json!({"position":[50,10,10],"direction":[0,0,-1],"thread":"Size","targets":["Driven"]});
    let driven = h.app.run("solid.hole", driven).unwrap()["feature"].as_u64().unwrap();
    // What 0.52.0, format 75, wrote: no pending changes, and its own table's drill for 1/4-28 UNF.
    let mut old: serde_json::Value = serde_json::from_str(&h.app.session.doc.to_json()).unwrap();
    old["format"] = json!("solidcraft/75");
    old.as_object_mut().unwrap().remove("format_pending");
    for f in old["features"].as_array_mut().unwrap().iter_mut().filter(|f| f["type"] == "hole") {
        f["diameter"] = json!("5.45 mm");
    }
    *h.app = crate::SolveApp::new(Session::new(Document::from_json(&old.to_string()).unwrap()), crate::Services::default());
    for (id, body, x) in [(literal, "Plate", 10.0), (driven, "Driven", 50.0)] {
        let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
        let Kind::Hole { opts, .. } = &d.kind else { panic!("expected Hole") };
        assert_eq!(opts.drill.as_deref(), Some("5.45 mm"), "{body}: the drill field shows the saved drill");
        let commands = apply_commands(&h.app, &d).unwrap();
        assert_eq!(commands[0].1["params"]["diameter"], json!("5.45 mm"), "{body}: OK sends it");
        for (cmd, p) in commands {
            h.app.run(&cmd, p).unwrap();
        }
        let FeatureKind::Hole { diameter, saved_drill_for, .. } = &h.app.session.doc.feature(id).unwrap().kind else { panic!("Hole") };
        assert_eq!((diameter.as_str(), saved_drill_for.as_deref()), ("5.45 mm", Some("1/4-28 UNF")), "{body}");
        // Measured: the bore's wall is the cylinder 5.45 mm across.
        let state = crate::open_meshing::session_world(&h.app.session);
        let drilled = &state.bodies.iter().find(|b| b.name == body).unwrap().body;
        let wall = solidcraft_engine::kernel::cylinder_face_at(drilled, Vec3::new(x + 5.45 / 2.0, 10.0, 5.0)).unwrap();
        assert!(wall.internal && (2.0 * wall.radius - 5.45).abs() < 1e-8, "{body}: {} mm across", 2.0 * wall.radius);
    }
}

/// Four separate cylindrical faces on an extruded boss and its circular-pattern copies.
fn patterned_shafts() -> (Harness, Vec<Sel>) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"radius":30,"height":3,"body_name":"Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":3,"name":"PostSketch"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[20,0],"radius":3})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance":10,"operation":"join","targets":["Plate"],"name":"Post"})).unwrap();
    h.app.run("solid.pattern.circular", json!({"features":["Post"],"axis":"Z","count":4,"name":"Posts"})).unwrap();
    let topology = h.app.run("model.faces", json!({"body":"Plate"})).unwrap();
    let picks = topology["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|face| face["cylinder"]["radius"].as_f64().is_some_and(|r| (r - 3.0).abs() < 1e-8))
        .map(|face| serde_json::from_value(json!({"type":"face","body":"Plate","index":face["index"],"point":face["point"]})).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(picks.len(), 4);
    (h, picks)
}

/// Ordinary clicks replace the previous face when Thread starts with zero or one selected face.
#[test]
fn ordinary_thread_face_clicks_replace_the_previous_face() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius":4,"height":10,"body_name":"First"})).unwrap();
    h.app.run("solid.cylinder", json!({"base":[30,0,0],"radius":10,"height":10,"body_name":"Second"})).unwrap();
    let first = thread_face(&h.app, "First");
    let second = thread_face(&h.app, "Second");
    for selection in [vec![], vec![first.clone()]] {
        let expected: Vec<_> = selection.first().cloned().into_iter().collect();
        h.app.session.selection = selection;
        h.app.start("solid.thread");
        let d = h.app.dialog.as_ref().unwrap();
        assert!(!d.inputs[0].multi);
        assert_eq!(d.inputs[0].items, expected);
        for pick in [first.clone(), second.clone(), second.clone()] {
            let Sel::Face { body, index, point } = &pick else { panic!("face") };
            let hit = crate::viewport::Hit::Face { body: body.clone(), index: *index, point: *point };
            crate::viewport::dialog_pick(&mut h.app, &hit, pick.clone());
            let d = h.app.dialog.as_ref().unwrap();
            assert!(!d.inputs[0].multi);
            assert_eq!(d.inputs[0].items, vec![pick]);
        }
        let d = h.app.dialog.as_ref().unwrap();
        assert!(matches!(&d.kind, Kind::Thread { designation, .. } if designation == "M20"));
        let commands = apply_commands(&h.app, d).unwrap();
        assert!(commands[0].1.get("face").is_none());
        assert_eq!(commands[0].1["faces"][0]["body"], "Second");
        assert_eq!(commands[0].1["single_face_selection"], true);
        crate::dialogs::cancel(&mut h.app);
    }
}

/// Three 8 mm shafts along x (0, 30, 60), the view fitted, and the Thread window open with no
/// face in it.
fn three_shafts_thread() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, x) in [("First", 0.0), ("Second", 30.0), ("Third", 60.0)] {
        h.app.run("solid.cylinder", json!({"base":[x,0,0],"radius":4,"height":10,"body_name":name})).unwrap();
    }
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.app.session.selection.clear();
    h.step(&json!({"start":"solid.thread"})).unwrap();
    h.frames(2);
    h
}

/// The bodies of the Thread window's faces, and whether the input takes several.
fn thread_faces(h: &Harness) -> (Vec<String>, bool) {
    let d = h.app.dialog.as_ref().unwrap();
    let bodies = d.inputs[0]
        .items
        .iter()
        .map(|s| match s {
            Sel::Face { body, .. } => body.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    (bodies, d.inputs[0].multi)
}

/// A click in the view on the side of the shaft at `x`, with `modifier` held.
fn click_shaft(h: &mut Harness, x: f64, modifier: Option<&str>) -> (Vec<String>, bool) {
    let mut step = json!({"click": {"world": [x, -4.0, 5.0]}});
    if let Some(m) = modifier {
        step[m] = json!(true);
    }
    h.step(&step).unwrap();
    thread_faces(h)
}

fn names(bodies: &[&str]) -> Vec<String> {
    bodies.iter().map(|b| b.to_string()).collect()
}

/// Ctrl+click and Shift+click on another shaft in the view add its face to the open Thread
/// window, as a box with the add key does, so one Thread threads them all; a plain click still
/// replaces the one face (#29692). An add click of the first face, or of the face already in,
/// keeps a single-face thread.
#[test]
fn an_add_click_in_the_view_adds_a_face_to_the_open_thread() {
    let mut h = three_shafts_thread();
    assert_eq!(click_shaft(&mut h, 0.0, Some("ctrl")), (names(&["First"]), false), "the first face, even with Ctrl");
    assert_eq!(click_shaft(&mut h, 0.0, Some("ctrl")), (names(&["First"]), false), "the same face stays");
    assert_eq!(click_shaft(&mut h, 30.0, None), (names(&["Second"]), false), "a plain click replaces the face");
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["single_face_selection"], true);
    assert_eq!(click_shaft(&mut h, 0.0, Some("ctrl")), (names(&["Second", "First"]), true));
    assert_eq!(click_shaft(&mut h, 60.0, Some("shift")), (names(&["Second", "First", "Third"]), true));
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let bodies: Vec<&str> = commands[0].1["faces"].as_array().unwrap().iter().map(|f| f["body"].as_str().unwrap()).collect();
    assert_eq!(bodies, ["Second", "First", "Third"]);
    assert!(commands[0].1.get("single_face_selection").is_none());
    // A face already in comes out again on an add click.
    assert_eq!(click_shaft(&mut h, 0.0, Some("ctrl")), (names(&["Second", "Third"]), true));
    crate::dialogs::cancel(&mut h.app);
}

/// An add pick the face input refuses (an edge) leaves the one face single, so the next plain
/// click still replaces it (#29692).
#[test]
fn a_refused_add_pick_keeps_the_thread_to_one_face() {
    let mut h = three_shafts_thread();
    assert_eq!(click_shaft(&mut h, 0.0, None), (names(&["First"]), false));
    let edge = edge_sel(&h.app.session, Vec3::new(34.0, 0.0, 10.0)).unwrap();
    let mut d = h.app.dialog.take().unwrap();
    d.add_thread_face(&h.app.session, &edge);
    h.app.dialog = Some(d);
    assert_eq!(thread_faces(&h), (names(&["First"]), false));
    assert_eq!(click_shaft(&mut h, 30.0, None), (names(&["Second"]), false));
    crate::dialogs::cancel(&mut h.app);
}

/// A face chosen with the add key from the Select Other list adds to Thread's faces, as an add
/// click in the view does (#29692).
#[test]
fn a_face_added_from_select_other_joins_the_threads_faces() {
    let mut h = three_shafts_thread();
    assert_eq!(click_shaft(&mut h, 0.0, None), (names(&["First"]), false));
    h.step(&json!({"hold": {"world": [30.0, -4.0, 5.0]}})).unwrap();
    let rows = crate::select_other::describe(&h.app)["rows"].clone();
    let row =
        rows.as_array().unwrap().iter().position(|r| r["sel"]["type"] == "face" && r["sel"]["body"] == "Second").unwrap_or_else(|| panic!("{rows}"));
    crate::select_other::choose(&mut h.app, row, true, false).unwrap();
    assert_eq!(thread_faces(&h), (names(&["First", "Second"]), true));
    crate::dialogs::cancel(&mut h.app);
}

/// A Ø150 shaft, past ISO metric coarse's last size, takes the size the thread service fits to it
/// automatically, as any face does: ISO 261's 150 mm size at its coarsest pitch, 8 mm (ISO 261
/// lists 8, 6, 4, 3 and 2 mm at 150 mm), M150x8. The next face's automatic size replaces it, while
/// a typed one stays.
#[test]
fn a_large_shafts_automatic_size_gives_way_to_the_next_faces_but_a_typed_one_stays() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius":75,"height":10,"body_name":"Big"})).unwrap();
    h.app.run("solid.cylinder", json!({"base":[200,0,0],"radius":10,"height":10,"body_name":"Small"})).unwrap();
    let big = thread_face(&h.app, "Big");
    let small = thread_face(&h.app, "Small");
    let designation = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Thread { designation, suggested, .. } => (designation.clone(), suggested.clone()),
        _ => panic!("Thread"),
    };
    let pick = |h: &mut Harness, sel: &Sel| {
        let Sel::Face { body, index, point } = sel else { panic!("face") };
        let hit = crate::viewport::Hit::Face { body: body.clone(), index: *index, point: *point };
        crate::viewport::dialog_pick(&mut h.app, &hit, sel.clone());
    };
    h.app.session.selection = vec![big.clone()];
    h.app.start("solid.thread");
    assert_eq!(designation(&h), ("M150x8".to_string(), Some("M150x8".to_string())));
    pick(&mut h, &small);
    assert_eq!(designation(&h), ("M20".to_string(), Some("M20".to_string())));
    pick(&mut h, &big);
    assert_eq!(designation(&h).0, "M150x8");
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(commands[0].1.get("designation").is_none(), "the large shaft's size is automatic too");
    pick(&mut h, &small);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(commands[0].1.get("designation").is_none());
    if let Kind::Thread { designation, suggested, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *designation = "M12".into();
        *suggested = None;
    }
    pick(&mut h, &big);
    pick(&mut h, &small);
    assert_eq!(designation(&h).0, "M12");
    crate::dialogs::cancel(&mut h.app);
}

/// Marquee replacement keeps one face until an explicit add enables grouped selection.
#[test]
fn thread_box_selection_keeps_one_face_until_explicit_add() {
    let (mut h, picks) = patterned_shafts();
    h.app.session.selection.clear();
    for added in [vec![picks[1].clone()], picks[..2].to_vec()] {
        let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.thread").unwrap();
        d.take_box(&h.app.session, picks[..2].to_vec(), false);
        assert!(!d.inputs[0].multi);
        assert_eq!(d.inputs[0].items, picks[..1]);
        d.take_box(&h.app.session, picks[2..].to_vec(), false);
        assert!(!d.inputs[0].multi);
        assert_eq!(d.inputs[0].items, picks[2..3]);
        d.take_box(&h.app.session, picks[..2].to_vec(), false);
        d.take_box(&h.app.session, added, true);
        assert!(d.inputs[0].multi);
        assert_eq!(d.inputs[0].items, picks[..2]);
        d.pick(&h.app.session, picks[2].clone());
        assert_eq!(d.inputs[0].items, picks[..3]);
        d.pick(&h.app.session, picks[2].clone());
        assert_eq!(d.inputs[0].items, picks[..2]);
        let commands = apply_commands(&h.app, &d).unwrap();
        assert_eq!(commands[0].1["faces"].as_array().unwrap().len(), 2);
        d.take_box(&h.app.session, picks[2..].to_vec(), false);
        assert_eq!(d.inputs[0].items, picks[2..]);
        // Start/Up To inputs keep their existing single-selection contract.
        let Kind::Thread { options, designation, .. } = &mut d.kind else { panic!("Thread") };
        options.extent = UP_TO_EXTENT;
        sync_inputs(&mut d.inputs, &mut d.active, options, designation, &h.app.session.doc, &mut Default::default());
        let up_to = d.inputs.iter().position(|i| i.label == UP_TO).unwrap();
        d.active = up_to;
        d.take_box(&h.app.session, picks[..2].to_vec(), false);
        assert!(!d.inputs[up_to].multi);
        assert_eq!(d.inputs[up_to].items.len(), 1);
    }
}

/// Older saved groups have no target body domain but still keep every selected face when edited.
#[test]
fn a_legacy_multi_face_thread_reopens_in_group_selection_mode() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius":4,"height":10,"body_name":"First"})).unwrap();
    h.app.run("solid.cylinder", json!({"base":[30,0,0],"radius":4,"height":10,"body_name":"Second"})).unwrap();
    let faces = ["First", "Second"]
        .into_iter()
        .map(|body| match thread_face(&h.app, body) {
            Sel::Face { point, .. } => json!({"body":body,"point":point}),
            _ => panic!("face"),
        })
        .collect::<Vec<_>>();
    let id = h.app.run("solid.thread", json!({"faces":faces,"designation":"M8"})).unwrap()["feature"].as_u64().unwrap();
    let doc = std::sync::Arc::make_mut(&mut h.app.session.doc);
    let FeatureKind::Thread { target_bodies, .. } = &mut doc.feature_mut(id).unwrap().kind else { panic!("Thread") };
    target_bodies.clear();
    let saved = h.app.session.doc.to_json();
    *h.app = crate::SolveApp::new(Session::new(Document::from_json(&saved).unwrap()), crate::Services::default());
    assert_eq!(h.app.session.model.state().threads.len(), 2);
    h.app.edit_feature(id);
    h.frames(2);
    let d = h.app.dialog.take().unwrap();
    assert!(d.inputs[0].multi);
    assert_eq!(d.inputs[0].items.len(), 2);
    assert!(h.app.session.model.state().threads.is_empty(), "editing shows the model before the Thread");
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].1["params"]["faces"].as_array().unwrap().len(), 2);
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert_eq!(h.app.session.model.state().threads.len(), 2);
    assert!(h.app.session.model.state().threads.iter().all(|thread| thread.feature == id));
}

/// Opening Thread keeps every preselected boss and sends their shared options in one command.
#[test]
fn all_preselected_pattern_faces_receive_the_threads_options() {
    let (mut h, picks) = patterned_shafts();
    h.app.session.selection = picks.clone();
    h.app.start("solid.thread");
    let d = h.app.dialog.as_mut().unwrap();
    assert!(d.inputs[0].multi);
    assert_eq!(d.inputs[0].items.len(), 4);
    let Kind::Thread { designation, suggested, length, options, .. } = &mut d.kind else { panic!("Thread") };
    *designation = "M6x0.75".into();
    *suggested = None;
    *length = "6 mm".into();
    options.extent = LENGTH;
    options.hand = ThreadHand::Left;
    options.starts = 1;
    d.extra.insert("modeled".into(), json!(true));
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands.len(), 1);
    let (command, params) = &commands[0];
    assert_eq!(command, "solid.thread");
    assert!(params.get("face").is_none());
    assert_eq!(params["faces"].as_array().unwrap().len(), 4);
    for (face, pick) in params["faces"].as_array().unwrap().iter().zip(&picks) {
        let Sel::Face { body, point, .. } = pick else { panic!("face") };
        assert_eq!(*face, json!({"body":body,"point":[point.x, point.y, point.z]}));
    }
    assert_eq!(params["designation"], "M6x0.75");
    assert_eq!(params["length"], "6 mm");
    assert_eq!(params["hand"], "left");
    assert!(params.get("starts").is_none(), "the single-start default stays omitted");
    assert_eq!(params["modeled"], true);
}

/// One OK creates one saved feature for four threads, undone and redone together.
#[test]
fn a_thread_on_four_pattern_faces_applies_and_undoes_as_one_operation() {
    let volume = |app: &crate::SolveApp| app.session.model.state().body("Plate").unwrap().mesh().measure().volume;
    for modeled in [false, true] {
        let (mut h, picks) = patterned_shafts();
        h.app.session.selection = picks.clone();
        h.app.start("solid.thread");
        let mut d = h.app.dialog.take().unwrap();
        let Kind::Thread { designation, suggested, .. } = &mut d.kind else { panic!("Thread") };
        *designation = "M6x0.75".into();
        *suggested = None;
        if modeled {
            d.extra.insert("modeled".into(), json!(true));
        }
        let before = h.app.session.doc.to_json();
        let smooth_volume = volume(&h.app);
        let markings = if modeled { 0 } else { 4 };
        let undo = h.app.session.undo.len();
        let features = h.app.session.doc.features.len();
        crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
        assert_eq!(h.app.session.doc.features.len(), features + 1);
        let feature = h.app.session.doc.features.last().unwrap();
        let id = feature.id;
        let saved_kind = feature.kind.clone();
        let FeatureKind::Thread { additional_faces, target_bodies, modeled: saved_modeled, .. } = &feature.kind else { panic!("Thread") };
        assert_eq!(*saved_modeled, modeled);
        assert_eq!(additional_faces.len(), 3);
        assert_eq!(target_bodies.iter().map(|n| n.as_ref()).collect::<Vec<&str>>(), ["Plate"; 4]);
        let threads = h.app.session.model.state().threads.clone();
        assert_eq!(threads.len(), markings);
        let threaded_volume = volume(&h.app);
        if modeled {
            assert!(smooth_volume - threaded_volume > 1.0, "modeled threads remove material");
        } else {
            assert!((smooth_volume - threaded_volume).abs() < 1e-6, "cosmetic threads keep the solid");
        }
        for thread in &threads {
            assert_eq!(thread.designation, "M6x0.75");
            assert_eq!(thread.feature, id, "all markings belong to one timeline feature");
        }
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let saved = h.app.session.doc.to_json();
        let reopened = Session::new(Document::from_json(&saved).unwrap());
        assert_eq!(reopened.model.state().threads.len(), markings);
        assert_eq!(reopened.doc.features.len(), features + 1);
        let reopened_app = crate::SolveApp::new(reopened, crate::Services::default());
        assert!((volume(&reopened_app) - threaded_volume).abs() < 1e-6, "saving preserves the threaded shape");
        let reopened_dialog = crate::dialogs::for_feature(&reopened_app, id, None).unwrap();
        assert_eq!(reopened_dialog.inputs[0].items.len(), 4);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before);
        assert!(h.app.session.model.state().threads.is_empty());
        assert!((volume(&h.app) - smooth_volume).abs() < 1e-6, "one undo restores the smooth shafts");
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.model.state().threads.len(), markings);
        assert_eq!(h.app.session.doc.feature(id).unwrap().kind, saved_kind);
        assert!((volume(&h.app) - threaded_volume).abs() < 1e-6, "one redo restores the threaded shape");
    }
}

/// A later invalid face leaves none of the preceding cosmetic threads in the document.
#[test]
fn an_invalid_face_cannot_partially_apply_a_thread_batch() {
    let (mut h, mut picks) = patterned_shafts();
    h.app.session.selection = picks.clone();
    h.app.start("solid.thread");
    h.app.dialog.as_mut().unwrap().take_box(&h.app.session, picks.clone(), true);
    let mut d = h.app.dialog.take().unwrap();
    let Kind::Thread { designation, suggested, .. } = &mut d.kind else { panic!("Thread") };
    *designation = "M6x0.75".into();
    *suggested = None;
    let topology = h.app.run("model.faces", json!({"body":"Plate"})).unwrap();
    let plate = topology["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|face| face["cylinder"]["radius"].as_f64().is_some_and(|r| (r - 30.0).abs() < 1e-8))
        .unwrap();
    picks.push(serde_json::from_value(json!({"type":"face","body":"Plate","index":plate["index"],"point":plate["point"]})).unwrap());
    d.inputs[0].items = picks;
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    assert!(crate::dialogs::run_dialog(&mut h.app, &d).is_err());
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(h.app.session.model.state().threads.is_empty());
}

/// Editing the grouped feature restores every face and can add or remove its members.
#[test]
fn editing_a_grouped_thread_reopens_adds_and_removes_faces() {
    let (mut h, picks) = patterned_shafts();
    h.app.session.selection = picks[..2].to_vec();
    h.app.start("solid.thread");
    h.app.dialog.as_mut().unwrap().take_box(&h.app.session, picks[..2].to_vec(), true);
    let mut d = h.app.dialog.take().unwrap();
    let Kind::Thread { designation, suggested, .. } = &mut d.kind else { panic!("Thread") };
    *designation = "M6x0.75".into();
    *suggested = None;
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    let features = h.app.session.doc.features.len();
    assert_eq!(h.app.session.model.state().threads.len(), 2);
    for selected in [picks.clone(), vec![picks[0].clone()]] {
        let previous = h.app.session.model.state().threads.len();
        let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
        assert!(d.inputs[0].multi);
        assert_eq!(d.inputs[0].items.len(), previous);
        d.take_box(&h.app.session, selected.clone(), false);
        let commands = apply_commands(&h.app, &d).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].0, "timeline.redefine");
        assert_eq!(commands[0].1["feature"], id);
        let params = &commands[0].1["params"];
        assert!(params.get("face").is_none(), "an edited body-qualified group retains its identity domain");
        assert_eq!(params["faces"].as_array().unwrap().len(), selected.len());
        h.app.session.execute(&commands[0].0, &commands[0].1).unwrap();
        assert_eq!(h.app.session.doc.features.len(), features);
        let state = h.app.session.model.state();
        assert_eq!(state.threads.len(), selected.len());
        assert!(state.threads.iter().all(|thread| thread.feature == id));
        let reopened = crate::dialogs::for_feature(&h.app, id, None).unwrap();
        assert!(reopened.inputs[0].multi, "a saved group keeps its selection mode with one member");
        assert_eq!(reopened.inputs[0].items.len(), selected.len());
    }
}

/// Repeated points on the same selected face create one feature, not duplicate markings.
#[test]
fn duplicate_face_picks_create_only_one_thread_command() {
    let mut h = shaft();
    let d = h.app.dialog.as_mut().unwrap();
    let mut duplicate = d.inputs[0].items[0].clone();
    if let Sel::Face { point, .. } = &mut duplicate {
        point.z = 5.0;
    }
    d.inputs[0].items.push(duplicate);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands.len(), 1);
    assert!(commands[0].1.get("face").is_none());
    assert_eq!(commands[0].1["faces"].as_array().unwrap().len(), 1);
    assert_eq!(commands[0].1["single_face_selection"], true);
}

/// A full history still retains the state before every thread of the operation.
#[test]
fn a_thread_batch_keeps_its_start_when_the_undo_history_is_full() {
    let (mut h, picks) = patterned_shafts();
    h.app.session.selection = picks.clone();
    h.app.start("solid.thread");
    h.app.dialog.as_mut().unwrap().take_box(&h.app.session, picks.clone(), true);
    let mut d = h.app.dialog.take().unwrap();
    let Kind::Thread { designation, suggested, .. } = &mut d.kind else { panic!("Thread") };
    *designation = "M6x0.75".into();
    *suggested = None;
    let before = h.app.session.doc.to_json();
    let earlier = h.app.session.undo.last().unwrap().clone();
    // Exercise the engine's 200-step history without computing 200 extra features.
    h.app.session.undo.resize(200, earlier);
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert_eq!(h.app.session.undo.len(), 200);
    assert_eq!(h.app.session.model.state().threads.len(), 4);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(h.app.session.model.state().threads.is_empty());
}

/// Editing after an upstream move resolves every saved face name, including the Up To slot.
#[test]
fn a_grouped_thread_reopens_named_faces_after_its_shafts_move() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"shift","expression":"0 mm"})).unwrap();
    h.app.run("solid.cylinder", json!({"base":["shift",0,0],"radius":3,"height":10,"body_name":"First"})).unwrap();
    h.app.run("solid.cylinder", json!({"base":["shift + 30 mm",0,0],"radius":3,"height":10,"body_name":"Second"})).unwrap();
    h.app.run("solid.cylinder", json!({"base":["shift",30,0],"radius":3,"height":10,"body_name":"Limit"})).unwrap();
    let id = h
        .app
        .run(
            "solid.thread",
            json!({
                "faces":[{"body":"First","point":[3,0,2]},{"body":"Second","point":[33,0,2]}],"designation":"M6x0.75","from":[3,0,0],"up_to":[0,30,10]
            }),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let names = h.app.session.doc.feature(id).unwrap().face_names.clone();
    assert_eq!(names.len(), 3, "primary face, Up To face, then the second shaft");
    assert!(names.iter().all(|name| !name.is_empty()));
    h.app.run("parameters.change", json!({"name":"shift","expression":"50 mm"})).unwrap();
    assert!(h.app.session.model.results.iter().all(|result| result.error.is_none()));
    let feature = h.app.session.doc.feature(id).unwrap();
    assert_eq!(feature.face_names, names);
    let FeatureKind::Thread { face, additional_faces, .. } = &feature.kind else { panic!("Thread") };
    assert_eq!(face.0.x, 3.0, "the saved point remains at its original location");
    assert_eq!(additional_faces[0].0.x, 33.0);
    let saved = h.app.session.doc.to_json();
    *h.app = crate::SolveApp::new(Session::new(Document::from_json(&saved).unwrap()), crate::Services::default());
    let features = h.app.session.doc.features.len();
    h.app.edit_feature(id);
    h.frames(2);
    let d = h.app.dialog.take().expect("the saved group can be edited");
    assert_eq!(d.inputs[0].items.len(), 2);
    for (pick, expected) in d.inputs[0].items.iter().zip(["First", "Second"]) {
        let Sel::Face { body, point, .. } = pick else { panic!("face") };
        assert_eq!(body, expected, "the Up To name cannot stand for an added shaft");
        assert!(point.x >= 47.0 - 1e-6, "the pick follows its moved source, not its saved coordinate");
    }
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].0, "timeline.redefine");
    let params = &commands[0].1["params"];
    assert_eq!(params["faces"].as_array().unwrap().len(), 2);
    assert!(params["up_to"][0].as_f64().unwrap() >= 47.0 - 1e-6, "Up To follows its own name too");
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert_eq!(h.app.session.doc.features.len(), features);
    let state = h.app.session.model.state();
    assert_eq!(state.threads.len(), 2);
    for (thread, (body, x)) in state.threads.iter().zip([("First", 50.0), ("Second", 80.0)]) {
        assert_eq!(thread.feature, id);
        assert_eq!(thread.body, body);
        assert!((thread.axis_point.x - x).abs() < 1e-6);
    }
}

/// Reopening an unchanged group preserves its exact saved picks through name reprojection.
#[test]
fn an_unchanged_grouped_thread_edit_keeps_its_exact_saved_parameters() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius":3,"height":10,"body_name":"First"})).unwrap();
    h.app.run("solid.cylinder", json!({"base":[30,0,0],"radius":3,"height":10,"body_name":"Second"})).unwrap();
    let points = ["First", "Second"]
        .into_iter()
        .map(|body| match thread_face(&h.app, body) {
            Sel::Face { point, .. } => json!({"body":body,"point":point}),
            other => panic!("expected a cylindrical face: {other:?}"),
        })
        .collect::<Vec<_>>();
    let id = h.app.run("solid.thread", json!({"faces":points,"designation":"M6x0.75"})).unwrap()["feature"].as_u64().unwrap();
    let before = h.app.session.doc.feature(id).unwrap().kind.clone();
    let saved = h.app.session.doc.to_json();
    *h.app = crate::SolveApp::new(Session::new(Document::from_json(&saved).unwrap()), crate::Services::default());
    h.app.edit_feature(id);
    h.frames(2);
    let d = h.app.dialog.take().expect("the unchanged group can be edited");
    assert_eq!(d.inputs[0].items.len(), 2);
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert_eq!(h.app.session.doc.feature(id).unwrap().kind, before, "a no-op edit preserves every saved floating-point value");
}

/// A single selected face retains its body even when another cylinder occupies the same place.
#[test]
fn a_single_thread_face_keeps_the_selected_body_when_shafts_coincide() {
    let mut h = Harness::new();
    for body in ["A", "B"] {
        h.app.run("solid.cylinder", json!({"radius":4,"height":8,"body_name":body,"operation":"new"})).unwrap();
    }
    h.app.session.selection = vec![thread_face(&h.app, "B")];
    h.app.start("solid.thread");
    let d = h.app.dialog.take().unwrap();
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert_eq!(h.app.session.model.state().threads.iter().map(|thread| thread.body.as_str()).collect::<Vec<_>>(), ["B"]);
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.run("body.rename", json!({"body":"B","name":"Renamed"})).unwrap();
    let saved = h.app.session.doc.to_json();
    *h.app = crate::SolveApp::new(Session::new(Document::from_json(&saved).unwrap()), crate::Services::default());
    h.app.edit_feature(id);
    h.frames(2);
    let d = h.app.dialog.take().unwrap();
    assert!(!d.inputs[0].multi, "a single selected face still replaces on a click after reopening");
    assert!(matches!(&d.inputs[0].items[..], [Sel::Face { body, .. }] if body == "Renamed"));
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert_eq!(h.app.session.model.state().threads.iter().map(|thread| thread.body.as_str()).collect::<Vec<_>>(), ["Renamed"]);
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    d.take_box(&h.app.session, vec![thread_face(&h.app, "A")], true);
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert_eq!(h.app.session.model.state().threads.iter().map(|thread| thread.body.as_str()).collect::<Vec<_>>(), ["Renamed", "A"]);
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(d.inputs[0].multi, "explicitly adding a face switches the saved selection mode");
}

/// Editing an older point-only thread also retains the body of its replacement face.
#[test]
fn editing_a_legacy_thread_can_select_a_coincident_body() {
    let mut h = Harness::new();
    for body in ["A", "B"] {
        h.app.run("solid.cylinder", json!({"radius":4,"height":8,"body_name":body,"operation":"new"})).unwrap();
    }
    let id = h.app.run("solid.thread", json!({"face":[4,0,2],"designation":"M8"})).unwrap()["feature"].as_u64().unwrap();
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(!d.inputs[0].multi);
    d.take_box(&h.app.session, vec![thread_face(&h.app, "B")], false);
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert_eq!(h.app.session.model.state().threads.iter().map(|thread| thread.body.as_str()).collect::<Vec<_>>(), ["B"]);
    assert!(!crate::dialogs::for_feature(&h.app, id, None).unwrap().inputs[0].multi);
}

/// Cold edit and rename preserve each body's identity, even where two source bodies coincide.
#[test]
fn grouped_thread_dialog_preserves_coincident_body_identities_and_missing_slots() {
    let mut h = Harness::new();
    for body in ["A", "B"] {
        h.app.run("solid.cylinder", json!({"radius":4,"height":8,"body_name":body,"operation":"new"})).unwrap();
    }
    let id = h.app.run("solid.thread", json!({"faces":[{"body":"B","point":[4,0,2]},{"body":"A","point":[4,0,2]}],"designation":"M8"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("body.rename", json!({"body":"B","name":"Renamed"})).unwrap();
    let saved = h.app.session.doc.to_json();
    *h.app = crate::SolveApp::new(Session::new(Document::from_json(&saved).unwrap()), crate::Services::default());
    h.app.edit_feature(id);
    h.frames(2);
    let mut d = h.app.dialog.take().unwrap();
    let commands = apply_commands(&h.app, &d).unwrap();
    let faces = commands[0].1["params"]["faces"].as_array().unwrap();
    assert_eq!(faces.iter().map(|p| p["body"].as_str().unwrap()).collect::<Vec<_>>(), ["Renamed", "A"]);
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert_eq!(h.app.session.model.state().threads.iter().map(|t| t.body.as_str()).collect::<Vec<_>>(), ["Renamed", "A"]);
    d.inputs[0].items.truncate(1);
    let commands = apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].1["params"]["faces"].as_array().unwrap().len(), 1);
    assert_eq!(commands[0].1["params"]["faces"][0]["body"], "Renamed");
    // An unresolved saved slot remains visible and blocks Apply, rather than dropping a face.
    let mut broken: serde_json::Value = serde_json::from_str(&saved).unwrap();
    broken["features"].as_array_mut().unwrap().last_mut().unwrap()["face_names"][1] = json!("missing");
    let app = crate::SolveApp::new(Session::new(Document::from_json(&broken.to_string()).unwrap()), crate::Services::default());
    let d = crate::dialogs::for_feature(&app, id, None).unwrap();
    assert_eq!(d.inputs[0].items.len(), 2, "the failed saved reference is not silently dropped");
    assert!(apply_commands(&app, &d).is_err());
}

/// End can be chosen with or without an offset, and stays End when both ends become free.
#[test]
fn thread_end_chamfer_is_available_with_and_without_offset() {
    let mut h = shaft();
    choose(&mut h, "Chamfer", "End");
    assert_eq!(params(&h)["tip"], "end");
    assert!(shown("Chamfer Angle") && shown("Chamfer Depth"));
    choose(&mut h, "Chamfer", "None");
    type_in(&mut h, "Offset", "2 mm");
    choose(&mut h, "Chamfer", "End");
    let p = params(&h);
    assert_eq!((&p["tip"], &p["offset"]), (&json!("end"), &json!("2 mm")));
    type_in(&mut h, "Offset", "0 mm");
    assert_eq!(params(&h)["tip"], "end");
}

/// A stud is chamfered at both ends: the Chamfer row's Both sends the command's `tip: both`, and
/// its Start goes back to the start alone (#20629). Both is a choice of the row, not a check box.
#[test]
fn a_thread_can_be_chamfered_at_both_ends() {
    let mut h = shaft();
    choose(&mut h, "Chamfer", "Start");
    assert_eq!(params(&h)["tip"], "start");
    choose(&mut h, "Chamfer", "Both");
    assert_eq!(params(&h)["tip"], "both");
    assert_eq!(options(&h).tip, ThreadTip::Both);
    assert!(crate::scenario::handle_at("dialog:Chamfer both ends").is_none(), "Both is the row's own choice, no check box");
    choose(&mut h, "Chamfer", "Start");
    assert_eq!(params(&h)["tip"], "start");
    choose(&mut h, "Chamfer", "None");
    assert!(params(&h).get("tip").is_none());
}

/// #23145: a typed offset goes into the command and a blank one stays out, and with one the end to
/// start from can be picked even on a Full thread. An offset that comes to 0 is none, as the
/// command takes it; one that can't be worked out, or is negative, counts as given.
#[test]
fn an_offset_is_sent_only_when_typed_and_asks_for_the_start_end() {
    let mut doc = Document::default();
    doc.set_param("lead_in", "0 mm", Some("mm"), None).unwrap();
    let mut o = Options::default();
    let mut p = json!({});
    put_params(&mut p, "", &o, &[]);
    assert_eq!(p.get("offset"), None, "{p}");
    assert!(!o.starts_at_an_end(&doc, "M8"));
    for none in ["  ", "0", "0 mm", "0 in", "lead_in"] {
        o.offset = none.into();
        assert!(!o.has_offset(&doc) && !o.starts_at_an_end(&doc, "M8"), "`{none}` is no offset");
    }
    for given in ["4 mm", "-1 mm", "no_such_param"] {
        o.offset = given.into();
        assert!(o.has_offset(&doc) && o.starts_at_an_end(&doc, "M8"), "`{given}` is an offset");
    }
    o.offset = "4 mm".into();
    let mut p = json!({});
    put_params(&mut p, "", &o, &[]);
    assert_eq!(p["offset"], "4 mm");
}

/// Review of #23145: with an offset the start lies inside the face, which no chamfer reaches, so
/// the Chamfer row offers no Start. Both still sends `tip: both`, which chamfers the free
/// far end on this stud. An offset
/// of 0 is none: the start-end pick stays away and Start chamfers the start again.
#[test]
fn a_chamfer_with_an_offset_is_the_far_ends_and_a_zero_offset_is_none() {
    let inputs = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.label).collect::<Vec<_>>();
    let mut h = shaft();
    type_in(&mut h, "Offset", "0 mm");
    assert_eq!(inputs(&h), ["Cylindrical face"], "an offset of 0 starts at no end in particular");
    choose(&mut h, "Chamfer", "Start");
    assert_eq!(params(&h)["tip"], "start");
    choose(&mut h, "Chamfer", "None");
    type_in(&mut h, "Offset", "2 mm");
    assert_eq!(inputs(&h), ["Cylindrical face", START_END], "an offset starts at an end");
    click(&mut h, &["dialog:Chamfer"]);
    for (choice, offered) in [("None", true), ("Start", false), ("End", true), ("Both", true)] {
        assert_eq!(scenario::handle_at(&format!("dialog:Chamfer:{choice}")).is_some(), offered, "{choice} with an offset");
    }
    click(&mut h, &["dialog:Chamfer:Both"]);
    assert!(shown("Chamfer Angle") && shown("Chamfer Depth"));
    click(&mut h, &["dialog:Modeled"]);
    let (cmd, mut p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!((&p["tip"], &p["offset"]), (&json!("both"), &json!("2 mm")), "{p}");
    // From the top of the 10 mm shaft: the thread runs z 8 down to 0, whose end is free.
    p["from"] = json!([0, 0, 10]);
    h.app.session.execute(&cmd, &p).unwrap_or_else(|e| panic!("{p}: {e}"));
}

/// Review of #23317: clearing the offset brings back the chamfer the user chose. A Start chosen
/// before the offset is typed is sent with it as `tip: both`, but the window keeps the user's
/// Start, so an offset of 0 (none) sends `tip: start` again.
#[test]
fn clearing_the_offset_brings_back_the_chosen_start_chamfer() {
    let mut h = shaft();
    choose(&mut h, "Chamfer", "Start");
    type_in(&mut h, "Offset", "2 mm");
    assert_eq!(params(&h)["tip"], "both");
    assert_eq!(options(&h).tip, ThreadTip::Start, "the window keeps the user's choice");
    type_in(&mut h, "Offset", "0 mm");
    assert_eq!(params(&h)["tip"], "start");
    assert_eq!(options(&h).tip, ThreadTip::Start);
}

/// Review of #23317: the offset is a length like the thread's own, so a bare number in an inch
/// design is inches (sent with its unit), not millimetres.
#[test]
fn an_offset_typed_in_an_inch_design_is_inches() {
    let mut h = shaft();
    h.app.run("document.units", json!({ "units": "in" })).unwrap();
    h.frames(2);
    type_in(&mut h, "Offset", "0.1");
    assert_eq!(params(&h)["offset"], "0.1 in");
}

/// #4087 (review): a clearance is a length like the offset, so a bare number in an inch design is
/// inches (sent with its unit), not millimetres.
#[test]
fn a_clearance_typed_in_an_inch_design_is_inches() {
    let mut h = shaft();
    h.app.run("document.units", json!({ "units": "in" })).unwrap();
    h.frames(2);
    click(&mut h, &["dialog:Modeled"]);
    type_in(&mut h, "ui.thread_clearance", "0.01");
    assert_eq!(params(&h)["clearance"], "0.01 in");
}

/// A tapped hole's Series row offers the thread catalogue's Unified series beside UNC and UNF:
/// UNEF lists the catalogue's 25 sizes, 1/4-32 UNEF among them. Its Class row offers the classes
/// the service gives the size in a hole, 2B and 3B (ASME B1.1 gives 1B to UNC and UNF from 1/4 in
/// only), and a class shows the hole it allows under the drill, from the service's minor diameter
/// limits; for 1/4-20 UNC class 2B, ASME B1.1's 0.196 to 0.207 in. The class is saved with the
/// hole, comes back when it is edited, and None takes it off again.
#[test]
fn a_tapped_hole_lists_the_catalogues_unef_sizes_and_shows_its_classs_hole() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":1400}));
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})).unwrap();
    h.app.session.selection = vec![Sel::Face { body: "Plate".into(), index: 5, point: Vec3::new(10.0, 10.0, 10.0) }];
    h.app.dialog = crate::dialogs::Dialog::for_command(&h.app, "solid.hole");
    h.frames(3);
    choose(&mut h, "Hole Tap Type", "Tapped");
    choose_listed(&mut h, "thread.series", "thread.series.unef");
    assert_eq!(sizes(ThreadItem::Unef, true).len(), 25);
    choose_listed(&mut h, "Size", "1/4-32 UNEF");
    assert_eq!(params(&h)["thread"], "1/4-32 UNEF");
    assert_eq!(params(&h)["thread_class"], "", "no class: an empty one, so an edit takes a saved one off");

    click(&mut h, &["dialog:thread.class"]);
    for (class, offered) in [("None", true), ("2B", true), ("3B", true), ("1B", false), ("2A", false)] {
        assert_eq!(scenario::handle_at(&format!("dialog:thread.class:{class}")).is_some(), offered, "{class}");
    }
    click(&mut h, &["dialog:thread.class:2B"]);
    assert_eq!(params(&h)["thread_class"], "2B");
    let unef = thread("1/4-32 UNEF").unwrap();
    let line = class_band(&unef, "2B").expect("the service's 2B minor diameter limits");
    assert!(scenario::rect_of(&format!("dialog:status:{line}")).is_some(), "`{line}` under the drill");
    assert_eq!(class_band(&unef, "1B"), None, "no line for a class the service has no limits for");
    let quarter = thread("1/4-20 UNC").unwrap();
    assert_eq!(class_band(&quarter, "2B").as_deref(), Some("Class 2B: hole 4.978 to 5.258 mm (0.196 to 0.207 in)"));
    let m8 = class_band(&thread("M8").unwrap(), "6H").expect("ISO 965-1's 6H");
    assert!(m8.starts_with("Class 6H: hole 6.647 to ") && m8.ends_with(" mm"), "a metric class reads in millimetres alone: {m8}");

    // Saved with the hole, back when it is edited, and taken off by None.
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let id = h.app.run(&cmd, p).unwrap()["feature"].as_u64().unwrap();
    let class_of = |h: &Harness| match &h.app.session.doc.feature(id).unwrap().kind {
        FeatureKind::Hole { thread, thread_class, .. } => (thread.clone(), thread_class.clone()),
        k => panic!("{k:?}"),
    };
    assert_eq!(class_of(&h), (Some("1/4-32 UNEF".to_string()), Some("2B".to_string())));
    h.app.dialog = None;
    h.app.edit_feature(id);
    h.frames(2);
    assert_eq!(params(&h)["params"]["thread_class"], "2B", "the saved class comes back");
    choose(&mut h, "thread.class", "None");
    let d = h.app.dialog.take().unwrap();
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap();
    assert_eq!(class_of(&h), (Some("1/4-32 UNEF".to_string()), None));
}

/// A Unified thread's Class row offers the classes the thread service gives its size for the
/// side of the face picked: 1A, 2A and 3A for 1/4-20 UNC on a shaft. A class is the command's
/// `class`, the designation staying the size's, and shows its limits of size: ASME B1.1 gives
/// 1/4-20 UNC-2A a major diameter of 0.2408 to 0.2489 in and a pitch diameter of 0.2127 to
/// 0.2164 in. None takes the class off again.
#[test]
fn a_unified_threads_class_is_its_faces_and_shows_its_limits() {
    let mut h = shaft();
    choose_listed(&mut h, "thread.series", "thread.series.unc");
    click(&mut h, &["dialog:Automatic size"]);
    choose_listed(&mut h, "Size", "1/4-20 UNC");
    assert_eq!(params(&h)["designation"], "1/4-20 UNC");
    assert!(scenario::rect_of("dialog:row:thread.limits_major").is_none(), "no class, no limits");
    click(&mut h, &["dialog:thread.class"]);
    for (class, offered) in [("None", true), ("1A", true), ("2A", true), ("3A", true), ("1B", false), ("2B", false), ("3B", false)] {
        assert_eq!(scenario::handle_at(&format!("dialog:thread.class:{class}")).is_some(), offered, "{class}: a shaft's classes");
    }
    click(&mut h, &["dialog:thread.class:2A"]);
    let p = params(&h);
    assert_eq!((&p["designation"], &p["class"]), (&json!("1/4-20 UNC"), &json!("2A")), "{p}");
    assert!(scenario::rect_of("dialog:row:thread.limits_major").is_some() && scenario::rect_of("dialog:row:thread.limits_pitch").is_some());
    assert!(h.widget("6.116 to 6.322 mm").is_some(), "the major diameter, 0.2408 to 0.2489 in");
    assert!(h.widget("5.403 to 5.497 mm").is_some(), "the pitch diameter, 0.2127 to 0.2164 in");
    choose(&mut h, "thread.class", "None");
    let p = params(&h);
    assert_eq!(p["designation"], "1/4-20 UNC");
    assert!(p.get("class").is_none(), "a new thread with no class gives none: {p}");
    assert!(scenario::rect_of("dialog:row:thread.limits_major").is_none());
}

/// The Thread dialog offers the Whitworth series and its sizes, and a BSW size's classes as the
/// thread service gives them for the face's side: on a shaft, the four fits of BS 84 and the
/// federal handbook a screw takes, close, medium, free and loose. The class chosen is the
/// command's `class`, and under it stand the service's limits of size for the screw.
#[test]
fn the_thread_dialog_offers_a_bsw_size_and_its_classes() {
    let mut h = shaft();
    choose_listed(&mut h, "thread.series", "thread.series.whitworth_bsw");
    assert_eq!(options(&h).series, ThreadItem::WhitworthBsw);
    assert_eq!(params(&h)["series"], "whitworth_bsw");
    assert!(
        matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Thread { designation, .. } if designation == "5/16 BSW"),
        "5/16 in (7.9375 mm) fits the 8 mm shaft"
    );
    choose_listed(&mut h, "Size", "1/4 BSW");
    assert_eq!(params(&h)["designation"], "1/4 BSW");
    let classes = thread("1/4 BSW").unwrap().classes_on(false);
    assert_eq!(classes, ["close (class 3)", "medium (class 2)", "free (class 1 1/2)", "loose (class 1)"], "a screw's fits");
    click(&mut h, &["dialog:thread.class"]);
    for class in &classes {
        assert!(scenario::handle_at(&format!("dialog:thread.class:{class}")).is_some(), "{class}");
    }
    click(&mut h, &["dialog:thread.class:medium (class 2)"]);
    let p = params(&h);
    assert_eq!((&p["series"], &p["designation"], &p["class"]), (&json!("whitworth_bsw"), &json!("1/4 BSW"), &json!("medium (class 2)")), "{p}");
    let limits = threads::class_limits_mm("1/4 BSW", "medium (class 2)", false).expect("the handbook's limits for the screw");
    let (low, high) = (limits.pitch_min.expect("its smallest pitch diameter"), limits.pitch_max.expect("its largest"));
    assert!(low < high && high < 6.35, "{limits:?}");
    assert!(h.widget(&format!("{low:.3} to {high:.3} mm")).is_some(), "the pitch diameter's limits under the class");
    // The class goes with a size of another series that has no class of that name.
    choose_listed(&mut h, "thread.series", "thread.series.unc");
    assert!(params(&h).get("class").is_none());
}

/// A class chosen for a size is not sent when the size goes back to automatic: the command takes a
/// class only with its designation. The Class row then shows none, and choosing one keeps the size
/// (#35314).
#[test]
fn a_class_is_not_sent_once_the_size_is_automatic_again() {
    let mut h = shaft();
    choose_listed(&mut h, "thread.series", "thread.series.unc");
    click(&mut h, &["dialog:Automatic size"]);
    choose_listed(&mut h, "Size", "1/4-20 UNC");
    click(&mut h, &["dialog:thread.class"]);
    click(&mut h, &["dialog:thread.class:2A"]);
    assert_eq!(params(&h)["class"], "2A");
    click(&mut h, &["dialog:Automatic size"]);
    let p = params(&h);
    assert!(p.get("designation").is_none() && p.get("class").is_none(), "{p}");
    assert!(options(&h).class.is_none(), "the Class row shows none with the size automatic");
    click(&mut h, &["dialog:thread.class"]);
    click(&mut h, &["dialog:thread.class:2A"]);
    let p = params(&h);
    assert_eq!(p["class"], "2A", "{p}");
    assert!(p["designation"].is_string(), "choosing a class keeps the size: {p}");
}

/// The Hole dialog offers the Pg series for a tapped hole and its sizes: Pg 9 (DIN 40430, 15.2 mm,
/// 18 threads per inch, an 80° rounded thread) is drilled with the Pg rule's drill, its minor
/// diameter 13.86 mm rounded half up to 0.1 mm: 13.9 mm. A pipe and sealing thread's size names no
/// diameter, so its diameter and pitch are shown; Pg gives no tolerance class, so there is no Class
/// row. OK drills the hole that size.
#[test]
fn the_hole_dialog_offers_a_pg_size() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":1400}));
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})).unwrap();
    h.app.session.selection = vec![Sel::Face { body: "Plate".into(), index: 5, point: Vec3::new(10.0, 10.0, 10.0) }];
    h.app.dialog = crate::dialogs::Dialog::for_command(&h.app, "solid.hole");
    h.frames(3);
    choose(&mut h, "Hole Tap Type", "Tapped");
    assert!(hole_series().contains(&ThreadItem::Pg), "a Pg thread is a hole's too");
    choose_listed(&mut h, "thread.series", "thread.series.pg");
    assert_eq!(params(&h)["thread"], "Pg 7", "a new series starts at its first size");
    choose_listed(&mut h, "Size", "Pg 9");
    let p = params(&h);
    assert_eq!(p["thread"], "Pg 9");
    assert!(p.get("thread_class").is_none() && p.get("diameter").is_none(), "no class, and the service's drill: {p}");
    assert!(!shown("thread.class"), "Pg gives no tolerance class");
    let drill = default_drill("Pg 9").unwrap();
    assert!((drill - 13.9).abs() < 1e-9, "the Pg rule: {drill}");
    assert!(h.widget("13.9 mm").is_some(), "the drill field shows the service's drill");
    assert!(h.widget("15.200 mm, 80°").is_some() && h.widget("1.4111 mm (18 TPI)").is_some(), "its diameter and pitch");
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    h.app.run(&cmd, p).unwrap();
    let world = crate::open_meshing::session_world(&h.app.session);
    assert_eq!(world.threads.len(), 1);
    assert_eq!(world.threads[0].designation, "Pg 9");
    let body = &world.bodies[0].body;
    let face = solidcraft_engine::kernel::cylinder_face_at(body, Vec3::new(10.0 + drill / 2.0, 10.0, 5.0)).expect("the drilled wall");
    assert!(face.internal && (2.0 * face.radius - drill).abs() < 1e-8, "{face:?}");
}

/// A knuckle thread's round form is no polygon a groove can be cut with: its sizes say they can
/// only be cosmetic, in the Thread dialog and in the Hole dialog, the louder while Modeled is
/// ticked, and the command refuses to cut one.
#[test]
fn a_knuckle_size_says_it_can_only_be_cosmetic() {
    let note = || scenario::rect_of("dialog:status:thread.cosmetic_only").is_some();
    let mut h = shaft();
    assert!(!note());
    choose_listed(&mut h, "thread.series", "thread.series.knuckle");
    assert!(note(), "a knuckle size can only be cosmetic");
    let (command, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let saved = h.app.session.doc.to_json();
    h.app.session.execute(&command, &p).unwrap_or_else(|e| panic!("a cosmetic knuckle thread: {e}"));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), saved);
    click(&mut h, &["dialog:Modeled"]);
    assert!(note(), "still said with Modeled ticked");
    let (command, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert!(h.app.session.execute(&command, &p).is_err(), "the command refuses to cut a knuckle thread");
    choose_listed(&mut h, "thread.series", "thread.series.iso_metric_coarse");
    assert!(!note());

    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":1400}));
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})).unwrap();
    h.app.session.selection = vec![Sel::Face { body: "Plate".into(), index: 5, point: Vec3::new(10.0, 10.0, 10.0) }];
    h.app.dialog = crate::dialogs::Dialog::for_command(&h.app, "solid.hole");
    h.frames(3);
    choose(&mut h, "Hole Tap Type", "Tapped");
    if hole_series().contains(&ThreadItem::Knuckle) {
        choose_listed(&mut h, "thread.series", "thread.series.knuckle");
        assert!(note(), "a tapped hole's knuckle size can only be cosmetic too");
    }
}

/// A tapped hole lists the series whose threads the service makes in a hole and drills, ISO metric
/// and the Unified, pipe, Pg and Whitworth series among them. BSPT lists its R threads, which are
/// a shaft's: a hole lists the same sizes as ISO 7-1 writes the hole's threads, Rc (taper) and Rp
/// (parallel), and is drilled with the service's drill.
#[test]
fn a_tapped_hole_lists_the_series_with_internal_threads() {
    let hole = hole_series();
    for series in [
        ThreadItem::IsoMetricCoarse,
        ThreadItem::IsoMetricFine,
        ThreadItem::Unc,
        ThreadItem::Unf,
        ThreadItem::Unef,
        ThreadItem::BsppG,
        ThreadItem::BsptR,
        ThreadItem::Npt,
        ThreadItem::Pg,
        ThreadItem::WhitworthBsw,
    ] {
        assert!(hole.contains(&series), "{series:?}");
        let first = sizes(series, true).first().cloned().unwrap_or_else(|| panic!("{series:?} lists sizes"));
        assert!(check_hole_thread(&first).is_ok() && default_drill(&first).is_some(), "{first}");
    }
    let shafts = sizes(ThreadItem::BsptR, false);
    let holes = sizes(ThreadItem::BsptR, true);
    assert!(shafts.iter().any(|s| s == "R 1/2") && !shafts.iter().any(|s| s.starts_with("Rc ")), "{shafts:?}");
    assert!(holes.iter().any(|s| s == "Rc 1/2") && holes.iter().any(|s| s == "Rp 1/2") && !holes.iter().any(|s| s == "R 1/2"), "{holes:?}");
    assert!(check_hole_thread("R 1/2").is_err_and(|e| e.contains("Rc 1/2")), "the refusal names the hole's thread");
    assert_eq!(default_drill("R 1/2"), None);
}

/// A Hole dialog on the top face of a 20 x 20 x 10 mm plate, the tap type Tapped, in a window tall
/// enough for every row.
fn tapped_hole() -> Harness {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":1400}));
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"})).unwrap();
    h.app.session.selection = vec![Sel::Face { body: "Plate".into(), index: 5, point: Vec3::new(10.0, 10.0, 10.0) }];
    h.app.dialog = crate::dialogs::Dialog::for_command(&h.app, "solid.hole");
    h.frames(3);
    choose(&mut h, "Hole Tap Type", "Tapped");
    h
}

/// The Hole dialog's Series row offers exactly the catalogue's series that have internal threads,
/// as the catalogue gives its series' sides, in its order: Custom among them, and no series of
/// external threads alone.
#[test]
fn the_hole_dialog_offers_exactly_the_series_with_internal_threads() {
    let catalogue = solidcraft_kernel::threads::items();
    let internal: Vec<ThreadItem> = catalogue.iter().filter(|c| c.sides.internal).map(|c| c.item).collect();
    assert_eq!(hole_series().to_vec(), internal);
    assert!(internal.contains(&ThreadItem::Custom), "a custom thread has an internal side too");
    let mut h = tapped_hole();
    click(&mut h, &["dialog:thread.series"]);
    for c in &catalogue {
        let offered = scenario::handle_at(&format!("dialog:thread.series:{}", series_label(c.item))).is_some();
        assert_eq!(offered, c.sides.internal, "{}", c.name);
    }
    click(&mut h, &["dialog:thread.series"]);
}

/// A tapped hole of the Custom series is made from the Thread dialog's custom rows, in place of the
/// Size list: Profile, Diameter and Pitch, starting at the size chosen before (M5: a 60° V 5 mm
/// across at M5's coarse pitch, 0.8 mm, ISO 261). A trapezoidal 12 x 3 makes `Custom Tr12x3`, which
/// is drilled to its internal thread's basic minor diameter, ISO 2904's D1 = d - P = 12 - 3 = 9 mm:
/// no drill table has it. OK drills the hole; editing it brings its rows back, and a custom
/// designation typed fills them.
#[test]
fn a_custom_tapped_hole_is_made_from_its_rows_and_drilled_to_its_minor_diameter() {
    let mut h = tapped_hole();
    choose_listed(&mut h, "thread.series", "thread.series.custom");
    for row in ["thread.profile", "thread.diameter", "thread.pitch", "Designation", "Tap drill diameter"] {
        assert!(shown(row), "{row}");
    }
    for row in ["Size", "Nominal diameter", "thread.class", "thread.angle"] {
        assert!(!shown(row), "{row}");
    }
    assert_eq!(params(&h)["thread"], "Custom 5x0.8x60", "the rows start at the M5 chosen before");
    choose(&mut h, "thread.profile", "thread.profile.trapezoidal");
    type_in(&mut h, "thread.diameter", "12 mm");
    type_in(&mut h, "thread.pitch", "3 mm");
    let p = params(&h);
    assert_eq!(p["thread"], "Custom Tr12x3", "{p}");
    assert!(p.get("diameter").is_none() && p.get("thread_class").is_none(), "the thread service's drill, and no class: {p}");
    assert!(h.widget("9 mm").is_some(), "the drill field shows D1");
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let id = h.app.run(&cmd, p).unwrap()["feature"].as_u64().unwrap();
    let world = crate::open_meshing::session_world(&h.app.session);
    assert_eq!(world.threads.len(), 1);
    assert_eq!(world.threads[0].designation, "Custom Tr12x3");
    let face = solidcraft_engine::kernel::cylinder_face_at(&world.bodies[0].body, Vec3::new(14.5, 10.0, 5.0)).expect("the drilled wall");
    assert!(face.internal && (2.0 * face.radius - 9.0).abs() < 1e-8, "{face:?}");

    // Edited, the hole is a Custom series' again, with its rows.
    h.app.dialog = None;
    h.app.edit_feature(id);
    h.frames(2);
    let rows = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Hole { opts, .. } => (opts.thread_series, opts.custom_rows.clone()),
        k => panic!("{k:?}"),
    };
    let (series, custom) = rows(&h);
    let custom = custom.expect("the Custom series' rows");
    assert_eq!((series, custom.profile, custom.diameter.as_str(), custom.pitch.as_str()), (ThreadItem::Custom, 2, "12 mm", "3 mm"));
    assert_eq!(params(&h)["params"]["thread"], "Custom Tr12x3");
    type_in(&mut h, "Designation", "custom 10 x 1.5 x 60");
    let custom = rows(&h).1.expect("the rows of the designation typed");
    assert_eq!((custom.profile, custom.diameter.as_str(), custom.pitch.as_str()), (0, "10 mm", "1.5 mm"));
}

/// The Custom series makes a thread off the standards' lists from rows of its own, in place of the
/// Size list and the Class row: a Profile, the Diameter and the Pitch, and the Angle of a V at an
/// angle. On the 8 mm shaft they start at a 60° V of the face's 8 mm with the coarse pitch of the
/// ISO metric size nearest it, M8's 1.25 mm (ISO 261), and make the designation the Designation
/// row shows and the command gets, with the series `custom`. A buttress profile has a steep flank;
/// an angle over 90° is refused with the thread service's reason, under the rows, by OK and by the
/// command given its designation; a row that is no length is refused by OK. A custom designation typed fills the rows,
/// and the saved thread reopens with them.
#[test]
fn a_custom_thread_is_made_from_its_profile_diameter_and_pitch() {
    let mut h = shaft();
    choose_listed(&mut h, "thread.series", "thread.series.custom");
    assert_eq!(options(&h).series, ThreadItem::Custom);
    for row in ["thread.profile", "thread.diameter", "thread.pitch", "Designation", "Hand", "thread.interleaved_grooves"] {
        assert!(shown(row), "{row}");
    }
    for row in ["Size", "thread.class", "thread.angle", "Steep Flank"] {
        assert!(!shown(row), "{row}");
    }
    assert!(scenario::handle_at("dialog:Automatic size").is_none(), "a custom thread has no sizes to fit the face from");
    let p = params(&h);
    assert_eq!((&p["series"], &p["designation"]), (&json!("custom"), &json!("Custom 8x1.25x60")), "{p}");
    choose(&mut h, "thread.profile", "thread.profile.v_angle");
    assert!(shown("thread.angle"));
    assert_eq!(params(&h)["designation"], "Custom 8x1.25x60", "a V at an angle starts at 60°");
    type_in(&mut h, "thread.angle", "90 deg");
    type_in(&mut h, "thread.pitch", "1 mm");
    assert_eq!(params(&h)["designation"], "Custom 8x1x90");

    // A buttress profile's steep flank reaches the command, which takes it.
    choose(&mut h, "thread.profile", "thread.profile.buttress_3_30");
    assert!(shown("Steep Flank") && !shown("thread.angle"));
    choose(&mut h, "Steep Flank", "Start");
    let (command, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!((&p["designation"], &p["steep_flank"]), (&json!("Custom S8x1"), &json!("start")), "{p}");
    let saved = h.app.session.doc.to_json();
    h.app.session.execute(&command, &p).unwrap_or_else(|e| panic!("a custom buttress thread: {e}"));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), saved);

    // An angle over 90°: the thread service writes no designation of it, and its reason is under
    // the rows and refuses OK; the command refuses the designation typed for the same reason.
    choose(&mut h, "thread.profile", "thread.profile.v_angle");
    type_in(&mut h, "thread.angle", "95 deg");
    let why = threads::custom_designation(CustomProfile::V(95.0), 8.0, 1.0).unwrap_err();
    assert!(scenario::rect_of(&format!("dialog:status:{why}")).is_some(), "`{why}` under the rows");
    let not_ok = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(not_ok.contains(&why), "{not_ok}");
    let mut p = p;
    p["designation"] = json!("Custom 8x1x95");
    p.as_object_mut().unwrap().remove("steep_flank");
    let refused = h.app.session.execute(&command, &p).unwrap_err().to_string();
    assert!(refused.contains(&why), "{refused}");
    assert_eq!(h.app.session.doc.to_json(), saved);
    // A row that is no length makes no designation, and OK is refused.
    type_in(&mut h, "thread.diameter", "8 kg");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    type_in(&mut h, "thread.diameter", "8 mm");
    type_in(&mut h, "thread.angle", "90");
    assert_eq!(params(&h)["designation"], "Custom 8x1x90");

    // A custom designation typed fills the rows.
    type_in(&mut h, "Designation", "custom tr 8 x 1.5");
    let rows = options(&h).custom.unwrap();
    assert_eq!((rows.profile, rows.diameter.as_str(), rows.pitch.as_str()), (2, "8 mm", "1.5 mm"));
    assert!(!shown("thread.angle") && shown("thread.profile"));

    // Made, then edited: the saved custom thread reopens with its rows.
    type_in(&mut h, "Designation", "Custom 8x1x90");
    let (command, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let id = h.app.run(&command, p).unwrap()["feature"].as_u64().unwrap();
    assert_eq!(h.app.session.model.state().threads[0].designation, "Custom 8x1x90");
    h.app.dialog = None;
    h.app.edit_feature(id);
    h.frames(2);
    assert_eq!(options(&h).series, ThreadItem::Custom);
    let rows = options(&h).custom.unwrap();
    assert_eq!((rows.profile, rows.angle.as_str(), rows.diameter.as_str(), rows.pitch.as_str()), (V_AT_AN_ANGLE, "90 deg", "8 mm", "1 mm"));
    assert!(shown("thread.angle") && !shown("Size") && !shown("thread.class"));
    let p = params(&h)["params"].clone();
    assert_eq!((&p["series"], &p["designation"]), (&json!("custom"), &json!("Custom 8x1x90")), "{p}");
}

/// Review of #23155: the Custom series' rows hold a custom thread's numbers to the six places the
/// thread service holds them to, so a row left as it is keeps its number. Reopened, `Custom
/// Tr8x1.500001` fills the Pitch row with 1.500001 mm, and a new diameter alone keeps that pitch
/// and with it ISO 2904's crest clearance for a pitch over 1.5 mm, 0.25 mm (a pitch of 1.5 mm
/// takes 0.15 mm, which would move the external root by 0.2 mm). A V at an angle typed keeps its
/// diameter and its angle through a new pitch.
#[test]
fn a_custom_threads_rows_keep_its_numbers_to_six_places() {
    let mut h = shaft();
    let Sel::Face { point, .. } = thread_face(&h.app, "Body1") else { panic!("a face") };
    let made = json!({"face":[point.x, point.y, point.z], "series":"custom", "designation":"Custom Tr8x1.500001"});
    let id = h.app.run("solid.thread", made).unwrap()["feature"].as_u64().unwrap();
    h.app.dialog = None;
    h.app.edit_feature(id);
    h.frames(2);
    let rows = options(&h).custom.unwrap();
    assert_eq!((rows.profile, rows.diameter.as_str(), rows.pitch.as_str()), (2, "8 mm", "1.500001 mm"));
    type_in(&mut h, "thread.diameter", "9 mm");
    assert_eq!(params(&h)["params"]["designation"], "Custom Tr9x1.500001", "the Pitch row was left as it was");

    // A V at an angle typed: its diameter and its angle stay through a new pitch.
    type_in(&mut h, "Designation", "Custom 8.000001x1.25x47.123456");
    let rows = options(&h).custom.unwrap();
    assert_eq!((rows.profile, rows.diameter.as_str(), rows.angle.as_str()), (V_AT_AN_ANGLE, "8.000001 mm", "47.123456 deg"));
    type_in(&mut h, "thread.pitch", "1 mm");
    assert_eq!(params(&h)["params"]["designation"], "Custom 8.000001x1x47.123456");
}

#[test]
fn thread_dialog_sends_the_original_expression_and_leaves_validation_to_the_command() {
    for source in ["size_name", "size_name + ''"] {
        let mut h = shaft();
        h.app.run("parameters.add", json!({"name":"size_name","expression":"M8","unit":"text"})).unwrap();
        let d = h.app.dialog.as_mut().unwrap();
        let Kind::Thread { designation, suggested, .. } = &mut d.kind else { panic!("expected Thread") };
        *designation = source.into();
        *suggested = None;
        for commands in [
            crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(),
            apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(),
        ] {
            assert_eq!(commands[0].1["designation"], source);
        }
        h.app.run("parameters.change", json!({"name":"size_name","expression":"unknown_size"})).unwrap();
        for commands in [
            crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(),
            apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap(),
        ] {
            assert_eq!(commands[0].1["designation"], source);
            let error = h.app.session.execute(&commands[0].0, &commands[0].1).unwrap_err().to_string();
            // The thread service's refusal of the size the parameter comes to.
            assert!(error.contains("unknown thread `unknown_size`"), "{error}");
        }
    }
}

/// The Thread window builds every series of the thread service's catalogue on each kind of face it
/// takes, with nothing but the window's own parameters (no `from`): a free shaft (both ends free,
/// where a taper thread was refused, asking for `from`), a shaft standing on a block, and a hole
/// through a plate. Each face is 14 mm and the size the one of the series nearest a 10 mm shaft or
/// an 18 mm hole, so most faces are not the size chosen. Modelled, except the knuckle thread, whose
/// round form is cosmetic only (it takes the size nearest the face); Custom has no sizes to pick.
#[test]
fn every_series_builds_from_the_window_on_a_free_shaft_a_shaft_on_a_block_and_a_hole() {
    let open = |shape: usize| {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1600,"height":1400}));
        h.app.home.open = false;
        let run = |h: &mut Harness, cmd: &str, p: serde_json::Value| h.app.run(cmd, p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
        match shape {
            0 => run(&mut h, "solid.cylinder", json!({"radius":7,"height":20,"body_name":"Body1"})),
            1 => {
                run(&mut h, "solid.box", json!({"corner":[-20,-20,0],"length":40,"width":40,"height":10,"body_name":"Body1"}));
                run(&mut h, "solid.cylinder", json!({"base":[0,0,10],"radius":7,"height":20,"operation":"join","targets":["Body1"]}))
            }
            _ => {
                run(&mut h, "solid.box", json!({"corner":[-20,-20,0],"length":40,"width":40,"height":20,"body_name":"Body1"}));
                run(&mut h, "solid.cylinder", json!({"base":[0,0,-1],"radius":7,"height":22,"body_name":"Bore"}));
                run(&mut h, "solid.combine", json!({"target":"Body1","tools":["Bore"],"operation":"cut"}))
            }
        };
        h.app.session.selection = vec![thread_face(&h.app, "Body1")];
        h.step(&json!({"start":"solid.thread"})).unwrap();
        h.frames(2);
        h
    };
    let mut failed = Vec::new();
    let mut built = 0;
    for c in catalogue().iter().filter(|c| c.item != ThreadItem::Custom) {
        let key = serde_json::to_value(c.item).unwrap().as_str().unwrap().to_string();
        for (shape, place) in ["a free shaft", "a shaft on a block", "a hole"].into_iter().enumerate() {
            let internal = shape == 2;
            if !(if internal { c.sides.internal } else { c.sides.external }) {
                continue;
            }
            // A cosmetic thread changes no face, so it keeps the size check: the size nearest the face.
            let modeled = c.profile != ThreadProfile::Round;
            let want = match (modeled, internal) {
                (false, _) => 14.0,
                (true, true) => 18.0,
                (true, false) => 10.0,
            };
            let Some(size) = sizes(c.item, internal)
                .iter()
                .filter_map(|d| threads::read_thread(d).ok().map(|t| (d.clone(), (t.major_diameter - want).abs())))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(d, _)| d)
            else {
                failed.push(format!("{key} on {place}: the window lists no size"));
                continue;
            };
            let mut h = open(shape);
            choose_listed(&mut h, "thread.series", &format!("thread.series.{key}"));
            if modeled {
                click(&mut h, &["dialog:Modeled"]);
            }
            let d = h.app.dialog.as_mut().unwrap();
            if let Kind::Thread { designation, .. } = &mut d.kind {
                *designation = size.clone();
            }
            let made = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).map_err(|e| format!("{e:?}")).and_then(|mut commands| {
                let (cmd, p) = commands.remove(0);
                assert_eq!(p.get("modeled").and_then(serde_json::Value::as_bool).unwrap_or(false), modeled, "{key} {size}: {p}");
                h.app.session.execute(&cmd, &p).map_err(|e| format!("{e} ({p})"))
            });
            match made {
                Ok(_) => built += 1,
                Err(e) => failed.push(format!("{key} {size} on {place}: {e}")),
            }
        }
    }
    assert!(failed.is_empty(), "{} built, {} failed:\n{}", built, failed.len(), failed.join("\n"));
    assert!(built >= 40, "{built}");
}

/// Wait for the preview to be done and `done` to hold of the window.
fn wait_preview(h: &mut Harness, done: &dyn Fn(&Harness) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while std::time::Instant::now() < deadline && !done(h) {
        h.frames(2);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(done(h), "preview: active={} busy={} error={:?}", h.app.preview.active, h.app.preview.busy, h.app.preview.error);
}

fn built(h: &Harness) -> bool {
    !h.app.preview.busy && h.app.preview.active && h.app.preview.error.is_none() && h.app.preview.report.is_some()
}

/// A Thread window on a 10 mm shaft 30 mm long, picked `z` along it, Modeled, with `designation`.
fn shaft_window(designation: &str, z: f64) -> Harness {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":1600}));
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"radius":5,"height":30})).unwrap();
    let mut pick = thread_face(&h.app, "Body1");
    if let Sel::Face { point, .. } = &mut pick {
        point.z = z;
    }
    h.app.session.selection = vec![pick];
    h.step(&json!({"start":"solid.thread"})).unwrap();
    click(&mut h, &["dialog:Modeled"]);
    if let Kind::Thread { designation: d, suggested, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *d = designation.into();
        *suggested = None;
    }
    h
}

/// A modelled thread on a face of another size just builds: no refusal and no button, and one line
/// in the window says the face was resized. Picked midway up a free shaft, a 1/2 NPT starts at
/// the nearer end by itself.
#[test]
fn a_modelled_thread_on_the_wrong_size_builds_and_the_window_says_it_resized() {
    for designation in ["M8", "1/2 NPT"] {
        let mut h = shaft_window(designation, 16.0);
        wait_preview(&mut h, &built);
        h.frames(2);
        assert!(scenario::rect_of("dialog:thread_resized").is_some(), "{designation}: no note");
        let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
        h.app.session.execute(&cmd, &p).unwrap_or_else(|e| panic!("{designation}: {e}"));
        assert!(matches!(h.app.session.doc.features.last().map(|f| &f.kind), Some(FeatureKind::Thread { fit_face: true, .. })));
    }
    // A face already at the thread's size has nothing to say.
    let mut h = shaft_window("M10", 16.0);
    wait_preview(&mut h, &built);
    h.frames(2);
    assert!(scenario::rect_of("dialog:thread_resized").is_none());
}

/// A saved thread edited to another size builds the same way, and says so.
#[test]
fn editing_a_modelled_thread_to_another_size_resizes_and_says_so() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":1600}));
    h.app.home.open = false;
    h.app.run("solid.cylinder", json!({"radius":5,"height":10})).unwrap();
    h.app.run("solid.thread", json!({"face":[5,0,5],"designation":"M8","modeled":true})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(id);
    h.settle();
    h.frames(30);
    if let Some(Kind::Thread { designation, suggested, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *designation = "M12".into();
        *suggested = None;
    }
    wait_preview(&mut h, &built);
    h.frames(2);
    assert!(scenario::rect_of("dialog:thread_resized").is_some(), "{:?}", h.app.preview.report);
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(cmd, "timeline.redefine");
    h.app.session.execute(&cmd, &p).unwrap_or_else(|e| panic!("{e}"));
}

/// Regression for #29900: entering a length parameter (`ScrewDiameter`) in the Custom Diameter
/// field of a custom tapped hole must keep the parameter expression on apply, recompute the
/// designation, tap drill and modeled thread when `ScrewDiameter` changes, survive parameter
/// renames and save/reload, and reopen with the parameter expression intact (even when the
/// parameter is later changed to a value the thread service refuses).
#[test]
fn custom_tapped_hole_keeps_diameter_parameter_expression_through_apply_change_and_reopen() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":1400}));
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name":"ScrewDiameter","expression":"15 mm"})).unwrap();
    h.app.run("solid.box", json!({"length":40,"width":40,"height":12,"body_name":"Plate"})).unwrap();
    h.app.session.selection = vec![Sel::Face { body: "Plate".into(), index: 5, point: Vec3::new(20.0, 20.0, 12.0) }];
    h.app.dialog = crate::dialogs::Dialog::for_command(&h.app, "solid.hole");
    h.frames(3);
    choose(&mut h, "Hole Tap Type", "Tapped");
    if let Some(Kind::Hole { opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        opts.modeled = true;
    }
    h.frames(2);

    choose_listed(&mut h, "thread.series", "thread.series.custom");
    type_in(&mut h, "thread.pitch", "2 mm");
    type_in(&mut h, "thread.diameter", "ScrewDiameter");

    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let authored = p["thread"].as_str().expect("thread param").to_string();
    assert!(authored.contains("ScrewDiameter"), "expected parameter reference in thread designation, got `{authored}`");
    assert_eq!(p["modeled"], json!(true));
    let hole_cmd = cmd.clone();
    let mut drill_p = p.clone();
    let id = h.app.run(&cmd, p).unwrap()["feature"].as_u64().unwrap();

    let check_hole = |h: &Harness, want_desig: &str, want_param: &str| -> f64 {
        let FeatureKind::Hole { thread: Some(source), modeled: true, .. } = &h.app.session.doc.feature(id).unwrap().kind else {
            panic!("expected modeled tapped hole");
        };
        assert!(source.contains(want_param), "expected `{want_param}` in `{source}`");
        let evaluated = h.app.session.doc.eval_thread_designation(source, &h.app.session.doc.param_values().0);
        let parsed = threads::read_thread(&evaluated).expect("valid custom thread");
        assert_eq!(parsed.designation, want_desig);
        let world = crate::open_meshing::session_world(&h.app.session);
        assert!(world.threads.is_empty(), "modeled tapped hole cuts helical geometry instead of a cosmetic marking");
        solidcraft_engine::kernel::measure(&world.bodies[0].body).unwrap().volume
    };
    let vol_15 = check_hole(&h, "Custom 15x2x60", "ScrewDiameter");

    // Changing ScrewDiameter recomputes the custom designation and modeled thread.
    h.app.run("parameters.change", json!({"name":"ScrewDiameter","expression":"20 mm"})).unwrap();
    let vol_20 = check_hole(&h, "Custom 20x2x60", "ScrewDiameter");
    assert!(vol_20 < vol_15 - 1000.0, "larger tapped hole should remove more material: vol_20={vol_20}, vol_15={vol_15}");

    // Drill-only control at the same 20 mm custom size proves the modeled helical groove was
    // actually cut on rebuild, not only the larger tap drill.
    let mut control = Harness::new();
    control.app.run("solid.box", json!({"length":40,"width":40,"height":12,"body_name":"Plate"})).unwrap();
    drill_p["modeled"] = json!(false);
    drill_p["thread"] = json!("Custom 20x2x60");
    control.app.run(&hole_cmd, drill_p).unwrap();
    let control_world = crate::open_meshing::session_world(&control.app.session);
    let vol_20_drill_only = solidcraft_engine::kernel::measure(&control_world.bodies[0].body).unwrap().volume;
    assert!(
        vol_20 < vol_20_drill_only - 10.0,
        "modeled thread groove must remove more material than a drill-only control: modeled={vol_20}, drill_only={vol_20_drill_only}"
    );

    // Reopening the hole preserves the Custom series and the ScrewDiameter expression.
    let rows = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Hole { opts, .. } => (opts.thread_series, opts.custom_rows.clone()),
        k => panic!("{k:?}"),
    };
    h.app.dialog = None;
    h.app.edit_feature(id);
    h.frames(2);
    let (series, custom) = rows(&h);
    let custom = custom.expect("custom rows on reopen");
    assert_eq!(series, ThreadItem::Custom);
    assert_eq!((custom.profile, custom.diameter.as_str(), custom.pitch.as_str()), (0, "ScrewDiameter", "2 mm"));

    // Renaming the parameter rewrites the stored expression and reopens with the new name.
    h.app.dialog = None;
    h.app.run("parameters.rename", json!({"name":"ScrewDiameter","new_name":"BoltDiameter"})).unwrap();
    let _ = check_hole(&h, "Custom 20x2x60", "BoltDiameter");
    h.app.edit_feature(id);
    h.frames(2);
    let custom = rows(&h).1.expect("custom rows after rename");
    assert_eq!(custom.diameter.as_str(), "BoltDiameter");

    // Even if the parameter changes to a value refused by the thread service, reopening keeps
    // Series = Custom and the parameter name so the user can see and fix it, and fixing the
    // parameter while the dialog stays open clears the refusal warning live.
    h.app.dialog = None;
    h.app.run("parameters.change", json!({"name":"BoltDiameter","expression":"1 mm"})).unwrap();
    h.app.edit_feature(id);
    h.frames(2);
    let (series, custom) = rows(&h);
    let custom = custom.expect("custom rows when parameter is refused");
    assert_eq!(series, ThreadItem::Custom);
    assert_eq!(custom.diameter.as_str(), "BoltDiameter");
    assert!(custom.refusal.is_some(), "expected thread service refusal for 1 mm x 2 mm");

    h.app.run("parameters.change", json!({"name":"BoltDiameter","expression":"20 mm"})).unwrap();
    h.frames(2);
    let custom = rows(&h).1.expect("custom rows after live parameter fix");
    assert!(custom.refusal.is_none(), "refusal warning should clear live when parameter becomes valid: {:?}", custom.refusal);
}

/// Custom thread rows keep parameter expressions in inch designs (evaluating lengths in mm), for
/// compound expressions in diameter, pitch and V angle, for leading `=` formulas, spaced inch
/// marks (`ShaftD + 0.01 "`), unitless parameters later changed to lengths, buttress profiles, and
/// leave hand-authored non-6-place `number(...)` designations untouched.
#[test]
fn custom_thread_rows_preserve_expressions_across_units_profiles_and_thread_dialog() {
    let mut h = shaft();
    h.app.run("parameters.add", json!({"name":"ShaftD","expression":"8 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name":"UnitlessD","expression":"8"})).unwrap();
    h.app.run("parameters.add", json!({"name":"ThreadPitch","expression":"1.25 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name":"FlankAngle","expression":"45 deg"})).unwrap();

    // Switch design units to inches and verify Custom Diameter still resolves in mm.
    h.app.session.doc_mut().units = "in".into();
    choose_listed(&mut h, "thread.series", "thread.series.custom");
    choose(&mut h, "thread.profile", "thread.profile.v_angle");
    type_in(&mut h, "thread.diameter", "ShaftD + 0 mm");
    type_in(&mut h, "thread.pitch", "ThreadPitch");
    type_in(&mut h, "thread.angle", "FlankAngle");

    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let desig = p["designation"].as_str().expect("designation").to_string();
    assert!(desig.contains("ShaftD") && desig.contains("ThreadPitch") && desig.contains("FlankAngle"), "{desig}");
    let id = h.app.run(&cmd, p).unwrap()["feature"].as_u64().unwrap();
    let t = &h.app.session.model.state().threads[0];
    assert_eq!(t.designation, "Custom 8x1.25x45");
    assert!((t.major_diameter - 8.0).abs() < 1e-9);
    assert!((t.pitch - 1.25).abs() < 1e-9);

    // Reopening recovers all three expressions intact.
    h.app.dialog = None;
    h.app.edit_feature(id);
    h.frames(2);
    let rows = options(&h).custom.expect("custom rows on thread reopen");
    assert_eq!(
        (rows.profile, rows.diameter.as_str(), rows.pitch.as_str(), rows.angle.as_str()),
        (V_AT_AN_ANGLE, "ShaftD + 0 mm", "ThreadPitch", "FlankAngle")
    );

    // Leading formula marker (`=ShaftD`) and spaced inch mark (`ShaftD + 0.01 "`) compose into
    // valid words expressions that evaluate cleanly in Apply.
    type_in(&mut h, "thread.diameter", "=ShaftD");
    let eq_desig = params(&h)["params"]["designation"].as_str().expect("eq designation").to_string();
    assert!(!eq_desig.contains("=ShaftD"), "leading `=` must not be embedded in number(): {eq_desig}");
    assert_eq!(threads::read_thread(&evaluated_designation(&h.app.session.doc, &eq_desig)).unwrap().designation, "Custom 8x1.25x45");

    type_in(&mut h, "thread.diameter", "ShaftD + 0.01 \"");
    let in_desig = params(&h)["params"]["designation"].as_str().expect("spaced inch designation").to_string();
    let parsed_in = threads::read_thread(&evaluated_designation(&h.app.session.doc, &in_desig)).unwrap();
    assert!((parsed_in.major_diameter - 8.254).abs() < 1e-6, "expected 8.254 mm, got {}", parsed_in.major_diameter);

    // A unitless parameter (`UnitlessD = 8`) stored from a length row stays in mm even when it
    // later becomes a length (`0.5 in` -> 12.7 mm, not 0.5 mm) in an inch design.
    type_in(&mut h, "thread.diameter", "UnitlessD");
    let ul_desig = params(&h)["params"]["designation"].as_str().expect("unitless designation").to_string();
    assert_eq!(threads::read_thread(&evaluated_designation(&h.app.session.doc, &ul_desig)).unwrap().designation, "Custom 8x1.25x45");
    h.app.run("parameters.change", json!({"name":"UnitlessD","expression":"0.5 in"})).unwrap();
    let parsed_len = threads::read_thread(&evaluated_designation(&h.app.session.doc, &ul_desig)).unwrap();
    assert!((parsed_len.major_diameter - 12.7).abs() < 1e-6, "expected 12.7 mm, got {}", parsed_len.major_diameter);

    // Hand-authored custom expressions with non-6-place precision (e.g. `number(D, 0)`) are not
    // parsed into CustomRows so their precision is never silently rewritten to 6 places.
    assert!(CustomRows::of("'Custom ' + number(UnitlessD, 0) + 'x1x60'").is_none());

    // Parametric custom buttress thread still shows the Steep Flank row.
    choose(&mut h, "thread.profile", "thread.profile.buttress_3_30");
    assert!(shown("Steep Flank"), "parametric custom buttress must show Steep Flank");
}

#[test]
fn the_thread_and_hole_dialogs_offer_camera_filter() {
    crate::i18n::install();
    assert_eq!(solidcraft_ui_text::tr_by_id(series_label(ThreadItem::CameraFilter)), "Camera filter (ISO 1948)");
    let listed = sizes(ThreadItem::CameraFilter, false);
    assert_eq!(listed.len(), 28);
    assert_eq!(listed.first().map(String::as_str), Some("M13.5x0.5"));
    assert_eq!(listed.last().map(String::as_str), Some("M122x1"));

    let mut h = shaft();
    choose_listed(&mut h, "thread.series", "thread.series.camera_filter");
    choose_listed(&mut h, "Size", "M52x0.75");
    let p = params(&h);
    assert_eq!(p["series"], "camera_filter");
    assert_eq!(p["designation"], "M52x0.75");

    let mut hole = tapped_hole();
    assert!(hole_series().contains(&ThreadItem::CameraFilter));
    choose_listed(&mut hole, "thread.series", "thread.series.camera_filter");
    choose_listed(&mut hole, "Size", "M52x0.75");
    let hp = params(&hole);
    assert_eq!(hp["thread"], "M52x0.75");
    assert!(hole.widget("51.2 mm").is_some(), "ISO 2306 drill 51.2 mm for M52x0.75");
}

/// Picking the saved thread size already picked brings its rows back after a failed row edit
/// (#6134 review): with `Ten` picked, the Diameter row is given an unknown parameter, which leaves
/// the designation as it was; picking `Ten` again must put `10 mm` back in the row. Before the fix
/// a pick of the size already picked was ignored, and the broken text stayed.
#[test]
fn picking_a_saved_size_restores_rows_a_failed_edit_left_broken() {
    let mut h = tapped_hole();
    h.app.preferences.thread_sizes = serde_json::from_value(json!([{"name": "Ten", "designation": "Custom 10x1.5x60"}])).unwrap();
    choose_listed(&mut h, "thread.series", "thread.series.custom");
    click(&mut h, &["dialog:section:thread.saved_sizes.title"]);
    choose(&mut h, "thread.saved_sizes.size", "Ten");
    type_in(&mut h, "thread.diameter", "no_such_parameter");
    let rows = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Hole { opts, .. } => opts.custom_rows.clone().expect("the Custom series' rows"),
        k => panic!("{k:?}"),
    };
    assert_eq!(rows(&h).diameter, "no_such_parameter", "the failed edit is in the row");
    choose(&mut h, "thread.saved_sizes.size", "Ten");
    let r = rows(&h);
    assert_eq!((r.diameter.as_str(), r.pitch.as_str()), ("10 mm", "1.5 mm"), "the saved size's rows are back");
    assert_eq!(params(&h)["thread"], "Custom 10x1.5x60");
}

/// A saved size changed elsewhere is taken, never overwritten with the rows' older value (#6134
/// review): with `Ten` picked and its rows untouched, another tab saves `Ten` as 12 x 1.75. The
/// rows must take 12 mm and the dialog's thread follow it, and the size must not count as
/// modified, so Overwrite stays off. Before the fix the rows kept 10 mm, counted as modified
/// against the new value, and Overwrite wrote 10 x 1.5 back. An edit made here is still offered
/// to overwrite the size.
#[test]
fn a_saved_size_changed_elsewhere_fills_untouched_rows_instead_of_being_overwritten() {
    let mut h = tapped_hole();
    h.app.preferences.thread_sizes = serde_json::from_value(json!([{"name": "Ten", "designation": "Custom 10x1.5x60"}])).unwrap();
    choose_listed(&mut h, "thread.series", "thread.series.custom");
    click(&mut h, &["dialog:section:thread.saved_sizes.title"]);
    choose(&mut h, "thread.saved_sizes.size", "Ten");
    let rows = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Hole { opts, .. } => opts.custom_rows.clone().expect("the Custom series' rows"),
        k => panic!("{k:?}"),
    };
    assert_eq!(rows(&h).diameter, "10 mm");
    h.app.preferences.thread_sizes = serde_json::from_value(json!([{"name": "Ten", "designation": "Custom 12x1.75x60"}])).unwrap();
    h.frames(2);
    let r = rows(&h);
    assert_eq!((r.diameter.as_str(), r.pitch.as_str()), ("12 mm", "1.75 mm"), "the newer value fills the untouched rows");
    assert_eq!(params(&h)["thread"], "Custom 12x1.75x60");
    assert_eq!(r.saved_as.as_deref(), Some("Custom 12x1.75x60"), "the size is not modified here");
    type_in(&mut h, "thread.diameter", "14 mm");
    h.frames(2);
    assert_eq!(rows(&h).diameter, "14 mm", "an edit made here stays");
    assert_ne!(rows(&h).saved_as.as_deref(), Some("Custom 14x1.75x60"), "and is still an edit to offer to overwrite");
}

/// The three follow-ups of CodeRabbit's review of the stale-size fix (#6134 review). Each picks
/// `Ten`, lets another tab save `Ten` as 12 x 1.75, and checks what the dialog does.
fn ten_picked(stored: &str) -> Harness {
    let mut h = tapped_hole();
    h.app.preferences.thread_sizes = serde_json::from_value(json!([{"name": "Ten", "designation": stored}])).unwrap();
    choose_listed(&mut h, "thread.series", "thread.series.custom");
    click(&mut h, &["dialog:section:thread.saved_sizes.title"]);
    choose(&mut h, "thread.saved_sizes.size", "Ten");
    h
}

fn custom_rows_of(h: &Harness) -> CustomRows {
    match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Hole { opts, .. } => *opts.custom_rows.clone().expect("the Custom series' rows"),
        k => panic!("{k:?}"),
    }
}

fn saved_ten(h: &Harness) -> String {
    let sizes = serde_json::to_value(&h.app.preferences.thread_sizes).unwrap();
    sizes.as_array().into_iter().flatten().find(|s| s["name"] == "Ten").and_then(|s| s["designation"].as_str()).unwrap_or_default().to_string()
}

/// A parameter typed in a row is an edit even while it has the same value: the newer size must not
/// replace it, and the dialog keeps the parameter (before the fix the rows' numbers matched the
/// size's, so the refresh wrote 12 mm over `D`).
#[test]
fn a_parameter_in_a_row_is_kept_when_the_saved_size_changes_elsewhere() {
    let mut h = ten_picked("Custom 10x1.5x60");
    h.app.run("parameters.add", json!({"name": "D", "expression": "10 mm"})).unwrap();
    type_in(&mut h, "thread.diameter", "D");
    h.frames(2);
    h.app.preferences.thread_sizes = serde_json::from_value(json!([{"name": "Ten", "designation": "Custom 12x1.75x60"}])).unwrap();
    h.frames(2);
    assert_eq!(custom_rows_of(&h).diameter, "D", "the parameter stays");
}

/// A size stored in another spelling (`custom  10 x 1.5 x 60`, which the library accepts) is the
/// same size as the rows it fills: they count as untouched, take the newer value, and Overwrite
/// writes nothing back (before the fix the spelling counted as an edit, and Overwrite wrote
/// 10 x 1.5 over the newer size).
#[test]
fn a_size_saved_in_another_spelling_still_refreshes_and_is_not_overwritten() {
    let mut h = ten_picked("custom  10 x 1.5 x 60");
    assert_eq!(custom_rows_of(&h).diameter, "10 mm");
    h.app.preferences.thread_sizes = serde_json::from_value(json!([{"name": "Ten", "designation": "Custom 12x1.75x60"}])).unwrap();
    h.frames(2);
    assert_eq!(custom_rows_of(&h).diameter, "12 mm", "the newer value fills the untouched rows");
    h.step(&json!({"click": {"handle": "dialog:thread.saved_sizes:overwrite"}})).unwrap();
    h.frames(2);
    assert_eq!(saved_ten(&h), "Custom 12x1.75x60", "Overwrite writes nothing back");
}

/// A Designation typed that the rows can't show is an edit too: rows that still make the size's
/// numbers must not let the newer size write over it (before the fix only the rows were
/// compared, so the refresh replaced the typed Designation).
#[test]
fn a_designation_typed_over_a_picked_size_is_kept_when_the_size_changes_elsewhere() {
    let mut h = ten_picked("Custom 10x1.5x60");
    if let Some(Kind::Hole { opts, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        opts.thread = "Shop thread 7".into();
    }
    h.frames(2);
    assert_eq!(custom_rows_of(&h).diameter, "10 mm", "the rows can't show the typed Designation");
    h.app.preferences.thread_sizes = serde_json::from_value(json!([{"name": "Ten", "designation": "Custom 12x1.75x60"}])).unwrap();
    h.frames(2);
    let thread = match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Hole { opts, .. } => opts.thread.clone(),
        k => panic!("{k:?}"),
    };
    assert_eq!(thread, "Shop thread 7", "the typed Designation stays");
}

/// A size deleted and saved again under the same name is another size: rows filled from the old
/// one keep their numbers until it is picked (before the fix the refresh looked the name up and
/// took the new size's 12 x 1.75).
#[test]
fn a_size_saved_again_after_a_delete_needs_a_new_pick() {
    let mut h = ten_picked("Custom 10x1.5x60");
    assert!(h.app.preferences.thread_sizes.remove("Ten"));
    h.app.preferences.thread_sizes.save("Ten", Some("Custom 12x1.75x60".into())).unwrap();
    h.frames(2);
    assert_eq!(custom_rows_of(&h).diameter, "10 mm", "the rows keep the size they were filled from");
    assert_eq!(params(&h)["thread"], "Custom 10x1.5x60");
    choose(&mut h, "thread.saved_sizes.size", "Ten");
    h.frames(2);
    assert_eq!(custom_rows_of(&h).diameter, "12 mm", "a new pick takes the new size");
}

/// Another tab deletes the size picked here and saves a different one under its name; this tab
/// reloads the preference. The rows keep the size they were filled from: the new size has another
/// stamp, which the reload keeps (with the round-4 counter held in memory, the reload reset it
/// and the rows took 12 x 1.75).
#[test]
fn a_size_saved_again_in_another_tab_is_not_followed_after_a_reload() {
    let mut h = ten_picked("Custom 10x1.5x60");
    let mut other: crate::thread_sizes::Library = serde_json::from_value(serde_json::to_value(&h.app.preferences.thread_sizes).unwrap()).unwrap();
    assert!(other.remove("Ten"));
    other.save("Ten", Some("Custom 12x1.75x60".into())).unwrap();
    h.app.preferences.thread_sizes = serde_json::from_value(serde_json::to_value(&other).unwrap()).unwrap();
    h.frames(2);
    assert_eq!(custom_rows_of(&h).diameter, "10 mm", "the rows keep the size they were filled from");
    choose(&mut h, "thread.saved_sizes.size", "Ten");
    h.frames(2);
    assert_eq!(custom_rows_of(&h).diameter, "12 mm", "a new pick takes the new size");
}

/// A size picked after an unrelated deletion here still follows an overwrite made in another tab
/// and reloaded (with the round-4 counter, the pick remembered one deletion, the reload reset the
/// library's count to none, and the rows never took the new value).
#[test]
fn a_size_picked_after_a_deletion_follows_an_overwrite_after_a_reload() {
    let mut h = tapped_hole();
    h.app.preferences.thread_sizes = serde_json::from_value(json!([
        {"name": "Ten", "designation": "Custom 10x1.5x60"},
        {"name": "Eight", "designation": "Custom 8x1.25x60"}
    ]))
    .unwrap();
    assert!(h.app.preferences.thread_sizes.remove("Eight"));
    choose_listed(&mut h, "thread.series", "thread.series.custom");
    click(&mut h, &["dialog:section:thread.saved_sizes.title"]);
    choose(&mut h, "thread.saved_sizes.size", "Ten");
    h.frames(2);
    assert_eq!(custom_rows_of(&h).diameter, "10 mm");
    let mut stored = serde_json::to_value(&h.app.preferences.thread_sizes).unwrap();
    stored[0]["designation"] = json!("Custom 12x1.75x60");
    h.app.preferences.thread_sizes = serde_json::from_value(stored).unwrap();
    h.frames(2);
    assert_eq!(custom_rows_of(&h).diameter, "12 mm", "the overwrite made elsewhere is taken");
}

/// With Saved sizes collapsed, a size changed elsewhere still fills untouched rows, so OK applies
/// the newer thread (before the fix the collapsed section returned before the check).
#[test]
fn a_collapsed_saved_sizes_section_still_takes_a_size_changed_elsewhere() {
    let mut h = ten_picked("Custom 10x1.5x60");
    click(&mut h, &["dialog:section:thread.saved_sizes.title"]);
    h.app.preferences.thread_sizes = serde_json::from_value(json!([{"name": "Ten", "designation": "Custom 12x1.75x60"}])).unwrap();
    h.frames(2);
    assert_eq!(params(&h)["thread"], "Custom 12x1.75x60");
}

/// #36317: the Series, Designation and Class rows of a thread had no tooltip, while the first rows
/// of the hole dialog did. A host that records each row's help shows they all carry one now.
#[test]
fn the_thread_rows_of_the_hole_dialog_carry_a_tooltip() {
    use crate::dialogs::tool_body::Picks;
    use solidcraft_ui_intent::form::Field;

    #[derive(Default)]
    struct Host(Vec<(String, Option<String>)>);
    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {
            panic!("these rows pick nothing")
        }
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            self.0.extend(fields.iter().map(|f| (f.id.to_string(), f.help.map(str::to_string))));
        }
    }

    let mut host = Host::default();
    let offered: Vec<ThreadItem> = catalogue().iter().map(|c| c.item).collect();
    let mut series = offered[0];
    series_row(&mut host, "thread_series", &offered, &mut series);
    let mut designation = String::from("M8");
    designation_text(&mut host, "thread_designation", &mut designation, "");
    let mut class = None;
    class_choice(&mut host, "thread_class", &["6H".to_string()], &mut class, false);
    assert_eq!(host.0.len(), 3, "{:?}", host.0);
    for (id, help) in &host.0 {
        assert!(help.as_deref().is_some_and(|h| !h.is_empty()), "the {id} row has no tooltip");
    }
}

/// #41268: with a typed length, the thread's Length is pulled at an arrow that starts where the
/// thread does and runs the way it runs: from the end the pick lies near or the end picked to
/// start from, moved in by the Offset, on a shaft and in a hole, for a new thread and in Edit
/// Feature.
#[test]
fn a_threads_length_is_pulled_at_an_arrow_from_where_it_starts() {
    // Internal, where along the face it is picked, an edge to start from, the Offset, and where
    // the thread then starts and which way it runs.
    let cases = [
        (false, 27.0, None, "", 30.0, -1.0),
        (false, 3.0, None, "5 mm", 5.0, 1.0),
        (false, 27.0, Some(0.0), "", 0.0, 1.0),
        (true, 27.0, None, "2 mm", 28.0, -1.0),
    ];
    for (internal, picked, from, offset, z, way) in cases {
        let case = format!("internal {internal}, picked at {picked}, from {from:?}, offset {offset:?}");
        let mut h = Harness::new();
        h.app.home.open = false;
        if internal {
            h.app.run("solid.box", json!({"corner":[-10,-10,0],"length":20,"width":20,"height":30})).unwrap();
        }
        let radius = if internal { 3.4 } else { 4.0 };
        let operation = if internal { "cut" } else { "new" };
        h.app.run("solid.cylinder", json!({"radius":radius,"height":30,"operation":operation})).unwrap();
        h.call("ui.view", json!({"view":"iso"}));
        h.call("ui.view", json!({"view":"fit"}));
        let Sel::Face { body, index, .. } = thread_face(&h.app, "Body1") else { panic!("a face") };
        h.app.session.selection = vec![Sel::Face { body, index, point: Vec3::new(radius, 0.0, picked) }];
        h.step(&json!({"start":"solid.thread"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.as_mut().unwrap().primary().is_none(), "the whole face has no length to pull");
        let Kind::Thread { options, length, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("Thread") };
        options.extent = LENGTH;
        options.offset = offset.into();
        *length = "6 mm".into();
        h.frames(2);
        if let Some(end) = from {
            let edge = edge_sel(&h.app.session, Vec3::new(radius, 0.0, end)).unwrap();
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs.iter_mut().find(|i| i.label == START_END).unwrap().items = vec![edge];
        }
        let pull = |h: &mut Harness, mm: f64| {
            h.frames(3);
            let (at, dir) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            let dir = dir.unwrap_or_else(|| panic!("{case}: a direction"));
            // The pick lies on the displayed face, a hair inside the exact cylinder.
            assert!((at.z - z).abs() < 1e-6 && (at - Vec3::new(radius, 0.0, z)).len() < 0.05 && (dir.z - way).abs() < 1e-9, "{case}: {at:?} {dir:?}");
            let to = at + dir * mm;
            h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [to.x, to.y, to.z]}], "ctrl": true})).unwrap();
            let doc = h.app.session.doc.clone();
            let (label, kind, text) = h.app.dialog.as_mut().unwrap().primary().unwrap();
            let pulled = crate::length_input::eval(&doc, text, kind).unwrap();
            assert!(label == "Length" && (pulled - mm).abs() < 0.5, "{case}: {label} pulled to {mm} mm: {pulled}");
            *text = format!("{mm} mm");
            h.step(&json!({"widget": "OK"})).unwrap();
            assert!(h.app.dialog.is_none(), "{case}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.as_ref()));
            // The thread built runs from the arrow's start to its tip.
            let state = h.app.session.model.state();
            let t = state.threads.last().unwrap();
            let ends = [t.start, t.end].map(|s| t.axis_point.z + t.axis.z * s);
            for end in [z, z + way * mm] {
                assert!(ends.iter().any(|e| (e - end).abs() < 1e-6), "{case}: {ends:?}, not to {end}");
            }
        };
        pull(&mut h, 12.0);
        let id = h.app.session.doc.features.last().unwrap().id;
        h.app.edit_feature(id);
        pull(&mut h, 20.0);
    }
}

/// #41268: picked in the middle of a shaft with two free ends, a thread has no start until one is
/// picked: its Length can be typed in the view, and there is nothing to pull.
#[test]
fn a_thread_with_no_start_yet_has_no_length_arrow() {
    let mut h = shaft();
    let Some(Sel::Face { point, .. }) = h.app.dialog.as_mut().unwrap().inputs[0].items.first_mut() else { panic!("a face") };
    *point = Vec3::new(4.0, 0.0, 5.0);
    let Kind::Thread { options, length, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("Thread") };
    options.extent = LENGTH;
    *length = "4 mm".into();
    h.frames(3);
    let (at, dir) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!((at - Vec3::new(4.0, 0.0, 5.0)).len() < 1e-6 && dir.is_none(), "{at:?} {dir:?}");
    assert!(h.app.dialog.as_mut().unwrap().primary().is_some());
}
