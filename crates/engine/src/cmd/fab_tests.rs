//! Slice for Laser / CNC through its commands: each style on solids with answers worked out by
//! hand, refusals, parameter changes and the exported files read back.

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// A 100 x 60 x 40 box from the origin, named Block.
fn block() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 40, "corner": [0, 0, 0], "body_name": "Block"}));
    s
}

/// A ball of radius 50 standing on the XY plane (centre at z = 50).
fn ball() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 50, "center": [0, 0, 50], "body_name": "Ball"}));
    s
}

fn names(r: &Value) -> Vec<String> {
    r["parts"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect()
}

fn part<'a>(r: &'a Value, name: &str) -> &'a Value {
    r["parts"].as_array().unwrap().iter().find(|p| p["name"] == name).unwrap_or_else(|| panic!("no part {name} in {:?}", names(r)))
}

fn codes(r: &Value) -> Vec<String> {
    r["warnings"].as_array().unwrap().iter().map(|w| w["code"].as_str().unwrap().to_string()).collect()
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn stacked_layers_of_a_box_are_one_sheet_thick_and_full_size() {
    let mut s = block();
    let undo = s.undo.len();
    let r = run(&mut s, "fab.slice", json!({"thickness": 4, "dowels": 2}));
    assert_eq!(names(&r), (1..=10).map(|i| format!("L{i}")).collect::<Vec<_>>());
    assert_eq!(r["count"], 10);
    for p in r["parts"].as_array().unwrap() {
        assert!(close(p["width_mm"].as_f64().unwrap(), 100.0, 0.02), "{p}");
        assert!(close(p["height_mm"].as_f64().unwrap(), 60.0, 0.02), "{p}");
        // two dowel holes of 6 mm + 0.2 play: 6000 - 2 π 3.1² (inscribed polygons: a little more)
        let a = p["area_mm2"].as_f64().unwrap();
        let holes = 2.0 * std::f64::consts::PI * 3.1 * 3.1;
        assert!(a > 6000.0 - holes - 0.01 && a < 6000.0 - holes + 0.5, "{a}");
    }
    assert!(!r["sheets"].as_array().unwrap().is_empty());
    let placed: usize = r["sheets"].as_array().unwrap().iter().map(|sh| sh["parts"].as_array().unwrap().len()).sum();
    assert_eq!(placed, 10);
    assert_eq!(s.undo.len(), undo, "slicing changes nothing");
}

#[test]
fn every_style_slices_a_ball() {
    for style in ["stacked", "rod", "base", "back", "waffle"] {
        let mut s = ball();
        let r = run(&mut s, "fab.slice", json!({"style": style, "thickness": 3, "count": 5}));
        assert!(r["count"].as_u64().unwrap() >= 5, "{style}: {r}");
        assert!(r["sheets_error"].is_null(), "{style}: {r}");
        let kinds: Vec<&str> = r["parts"].as_array().unwrap().iter().map(|p| p["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds.contains(&"plate"), style == "base" || style == "back", "{style}: {kinds:?}");
        assert_eq!(kinds.contains(&"spacer"), style == "rod", "{style}: {kinds:?}");
        for p in r["parts"].as_array().unwrap() {
            assert!(p["area_mm2"].as_f64().unwrap() > 0.0, "{style}: {p}");
        }
    }
}

#[test]
fn a_waffle_box_is_slotted_half_way() {
    let mut s = block();
    let r = run(&mut s, "fab.slice", json!({"style": "waffle", "thickness": 3, "count": 3, "play": 0.2, "sheets": false}));
    let mut n = names(&r);
    n.sort();
    assert_eq!(n, ["X1", "X2", "X3", "Y1", "Y2", "Y3"]);
    // an X slice is 60 x 40 less three slots 3.2 wide from the top to half height (+ half the play)
    let want = 60.0 * 40.0 - 3.0 * 3.2 * (20.0 + 0.1);
    assert!(close(part(&r, "X1")["area_mm2"].as_f64().unwrap(), want, 0.05), "{}", part(&r, "X1"));
    let want = 100.0 * 40.0 - 3.0 * 3.2 * (20.0 + 0.1);
    assert!(close(part(&r, "Y1")["area_mm2"].as_f64().unwrap(), want, 0.05), "{}", part(&r, "Y1"));
    assert!(r["sheets"].as_array().unwrap().is_empty());
}

#[test]
fn rod_slices_get_spacer_rings_in_every_gap() {
    let mut s = block();
    let r = run(&mut s, "fab.slice", json!({"style": "rod", "axis": "X", "thickness": 3, "spacing": 12, "rod_diameter": 8, "geometry": true}));
    let slices: Vec<&Value> = r["parts"].as_array().unwrap().iter().filter(|p| p["kind"] == "slice").collect();
    assert_eq!(slices.len(), 9);
    for p in &slices {
        assert_eq!(p["rings"].as_array().unwrap().len(), 2, "the rod hole: {}", p["name"]);
    }
    let spacer = r["parts"].as_array().unwrap().iter().find(|p| p["kind"] == "spacer").unwrap();
    // 9 mm gaps, three sheets each, eight gaps
    assert_eq!(spacer["copies"], 24);
    assert_eq!(spacer["places"].as_array().unwrap().len(), 24);
    assert!(!codes(&r).contains(&"gaps_not_whole".to_string()), "{r}");
}

#[test]
fn base_and_back_plates_have_a_slot_for_every_tab() {
    for style in ["base", "back"] {
        for axis in ["X", "Y"] {
            let mut s = ball();
            let r = run(&mut s, "fab.slice", json!({"style": style, "axis": axis, "thickness": 3, "count": 5, "play": 0.2, "geometry": true}));
            let plate = r["parts"].as_array().unwrap().iter().find(|p| p["kind"] == "plate").unwrap();
            assert_eq!(plate["name"], if style == "base" { "Base plate" } else { "Back plate" });
            // two tabs per slice, one slot each
            assert_eq!(plate["rings"].as_array().unwrap().len() - 1, 10, "{style} {axis}");
            for hole in plate["rings"].as_array().unwrap().iter().skip(1) {
                let pts: Vec<[f64; 2]> = serde_json::from_value(hole.clone()).unwrap();
                let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[0]), b.max(p[0])));
                let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p[1]), b.max(p[1])));
                assert!(close((x1 - x0).min(y1 - y0), 3.2, 0.01), "slot width = thickness + play");
            }
        }
    }
}

#[test]
fn a_body_that_falls_apart_names_its_pieces() {
    // a U: the block with a channel cut down to z = 10 across its middle
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 40, "width": 80, "height": 40, "corner": [30, -10, 10], "operation": "cut", "targets": ["Block"]}));
    let r = run(&mut s, "fab.slice", json!({"thickness": 5, "dowels": 0}));
    let n = names(&r);
    assert!(n.contains(&"L1".to_string()) && n.contains(&"L2".to_string()), "{n:?}");
    for i in 3..=8 {
        assert!(n.contains(&format!("L{i}a")) && n.contains(&format!("L{i}b")), "{n:?}");
    }
    assert_eq!(codes(&r).iter().filter(|c| *c == "falls_apart").count(), 6);
    let w = r["warnings"].as_array().unwrap().iter().find(|w| w["code"] == "falls_apart").unwrap();
    assert_eq!(w["pieces"], 2);
    assert!(w["message"].as_str().unwrap().contains("falls apart"));
}

/// The block with two channels cut down to z = 10 across it: layers L3 to L8 fall apart into
/// three pieces, 30 x 60 (1800 mm²), 25 x 60 (1500 mm²) and 15 x 60 (900 mm²), nothing holding
/// them (stacked layers hold nothing).
fn three_piece_block() -> Session {
    let mut s = block();
    for x in [30, 70] {
        run(&mut s, "solid.box", json!({"length": 15, "width": 80, "height": 40, "corner": [x, -10, 10], "operation": "cut", "targets": ["Block"]}));
    }
    s
}

fn warnings<'a>(r: &'a Value, code: &str) -> Vec<&'a Value> {
    r["warnings"].as_array().unwrap().iter().filter(|w| w["code"] == code).collect()
}

/// Keep (the default) leaves every piece a part; drop_all leaves only each layer's largest piece,
/// one warning a layer in the plural; drop_below leaves out only the pieces under its area, one
/// a layer, in the singular.
#[test]
fn loose_pieces_are_kept_or_left_out_as_asked() {
    let mut s = three_piece_block();
    let base = json!({"thickness": 5, "dowels": 0, "sheets": false});
    let with = |extra: Value| {
        let mut p = base.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    let keep = run(&mut s, "fab.slice", base.clone());
    assert_eq!(keep, run(&mut s, "fab.slice", with(json!({"loose": "keep", "loose_area": 5000}))));
    assert_eq!(names(&keep).len(), 2 + 6 * 3, "{:?}", names(&keep));
    assert!(warnings(&keep, "loose_dropped").is_empty());
    assert_eq!(warnings(&keep, "falls_apart").len(), 6);

    let all = run(&mut s, "fab.slice", with(json!({"loose": "drop_all"})));
    assert_eq!(names(&all), (1..=8).map(|i| format!("L{i}")).collect::<Vec<_>>());
    assert!(warnings(&all, "falls_apart").is_empty());
    let w = warnings(&all, "loose_dropped");
    assert_eq!(w.len(), 6);
    assert_eq!((w[0]["part"].as_str(), w[0]["pieces"].as_u64()), (Some("L3"), Some(2)));
    assert!(close(w[0]["area"].as_f64().unwrap(), 2400.0, 1.0), "{}", w[0]);
    assert_eq!(w[0]["message"], "L3: 2 loose pieces (2400 mm²) were left out");

    let below = run(&mut s, "fab.slice", with(json!({"loose": "drop_below", "loose_area": 1000})));
    let n = names(&below);
    assert_eq!(n.len(), 2 + 6 * 2, "{n:?}");
    assert!(n.contains(&"L3a".to_string()) && n.contains(&"L3b".to_string()) && !n.contains(&"L3c".to_string()), "{n:?}");
    let w = warnings(&below, "loose_dropped");
    assert_eq!(w.len(), 6);
    assert_eq!(w[0]["pieces"], 1);
    assert_eq!(w[0]["message"], "L3: 1 loose piece (900 mm²) was left out");
    assert_eq!(warnings(&below, "falls_apart")[0]["pieces"], 2);
}

/// A bad `loose` or `loose_area` is refused; drop_below needs its area.
#[test]
fn bad_loose_values_are_refused() {
    let mut s = three_piece_block();
    for (p, want) in [
        (json!({"loose": "drop_some"}), "drop_some"),
        (json!({"loose": "drop_below"}), "`loose` drop_below needs `loose_area`"),
        (json!({"loose": "drop_below", "loose_area": 0}), "`loose_area` is out of range: it must be more than 0"),
        (json!({"loose": "drop_below", "loose_area": -5}), "`loose_area` is out of range"),
        (json!({"loose": "drop_below", "loose_area": "big"}), "invalid type: string \"big\""),
    ] {
        let e = s.execute("fab.slice", &p).unwrap_err().to_string();
        assert!(e.contains(want), "{p}: {e}");
    }
}

#[test]
fn the_parts_follow_a_parameter_change() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": "H", "corner": [0, 0, 0], "body_name": "Block"}));
    let r = run(&mut s, "fab.slice", json!({"thickness": 4, "sheets": false}));
    assert_eq!(r["count"], 10);
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "20 mm"}));
    let r = run(&mut s, "fab.slice", json!({"thickness": 4, "sheets": false}));
    assert_eq!(r["count"], 5);
}

#[test]
fn refusals_say_which_setting_and_change_nothing() {
    let mut s = block();
    let undo = s.undo.len();
    for (p, word) in [
        (json!({"thickness": -1}), "thickness"),
        (json!({"thickness": 0}), "thickness"),
        (json!({"style": "origami"}), "origami"),
        (json!({"style": "base", "axis": "Z"}), "axis"),
        (json!({"kerf": -0.5}), "kerf"),
        (json!({"sheet_width": 0}), "sheet_width"),
        (json!({"count": "lots"}), "lots"),
        (json!({"body": "Nope"}), "Nope"),
    ] {
        let e = s.execute("fab.export_sheets", &p).unwrap_err().to_string();
        assert!(e.contains(word), "{p}: {e}");
    }
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn an_out_of_range_setting_names_its_range() {
    let mut s = block();
    for (cmd, p, want) in [
        ("fab.slice", json!({"thickness": 0}), "`thickness` is out of range: it must be more than 0 and at most 1000 mm"),
        (
            "fab.export_sheets",
            json!({"margin": 300}),
            "`margin` is out of range: it must be 0 to 10000 mm and less than half the sheet's width and height",
        ),
        ("fab.export_sheets", json!({"sheet_width": 0}), "`sheet_width` is out of range: it must be more than 0 and at most 10000 mm"),
    ] {
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains(want), "{p}: {e}");
    }
}

#[test]
fn a_part_bigger_than_the_sheet_is_named() {
    let mut s = block();
    let r = run(&mut s, "fab.slice", json!({"thickness": 4, "sheet_width": 80, "sheet_height": 80}));
    let e = r["sheets_error"].as_str().unwrap();
    assert!(e.contains("L1") && e.contains("does not fit") && e.ends_with(": use a bigger sheet"), "{e}");
    assert!(r["sheets"].as_array().unwrap().is_empty());
    // the same as data: the 100 x 60 layer grown by half the 0.15 kerf on each side
    let f = &r["does_not_fit"];
    assert_eq!(f["part"], "L1", "{f}");
    assert!(close(f["width_mm"].as_f64().unwrap(), 100.15, 1e-4) && close(f["height_mm"].as_f64().unwrap(), 60.15, 1e-4), "{f}");
    assert_eq!((f["sheet_width_mm"].as_f64(), f["sheet_height_mm"].as_f64(), f["margin_mm"].as_f64()), (Some(80.0), Some(80.0), Some(5.0)), "{f}");
    assert!(f["tool_diameter_mm"].is_null(), "{f}");
    // a router keeps the margin plus half its bit from each edge: the 100 x 60 layer fits a
    // 112 mm square sheet by the 5 mm margin alone, not with half a 6 mm bit added
    let r = run(&mut s, "fab.slice", json!({"thickness": 4, "machine": "cnc", "tool_diameter": 6, "sheet_width": 112, "sheet_height": 112}));
    let e = r["sheets_error"].as_str().unwrap();
    assert!(e.contains("L1") && e.ends_with("sheet with a 5 mm margin plus half the 6 mm bit at each edge: use a bigger sheet"), "{e}");
    let f = &r["does_not_fit"];
    assert_eq!((f["margin_mm"].as_f64(), f["tool_diameter_mm"].as_f64()), (Some(5.0), Some(6.0)), "{f}");
    let r = run(&mut s, "fab.slice", json!({"thickness": 4, "machine": "cnc", "tool_diameter": 6, "sheet_width": 118, "sheet_height": 118}));
    assert!(r["sheets_error"].is_null() && r["does_not_fit"].is_null(), "{r}");
    let r = run(&mut s, "fab.slice", json!({"thickness": 4}));
    assert!(r["sheets_error"].is_null() && r["does_not_fit"].is_null(), "{r}");
    let e = s.execute("fab.export_sheets", &json!({"thickness": 4, "sheet_width": 80, "sheet_height": 80})).unwrap_err().to_string();
    assert!(e.contains("does not fit") && e.ends_with(": use a bigger sheet"), "{e}");
}

#[test]
fn a_section_that_does_not_close_fails_naming_the_plane_and_the_gap() {
    use solidcraft_kernel::fab::{Axis, FlatError};
    let (_, ss) = super::settings(&Default::default());
    let e = super::refusal("fab.slice", &FlatError::OpenSection { axis: Axis::Z, at: 12.5, gap: 0.25 }, None, &ss);
    assert!(matches!(e, crate::EngineError::Other(_)), "{e}");
    let e = e.to_string();
    assert!(e.starts_with("fab.slice: slicing the body failed: ") && e.contains("Z = 12.500 mm") && e.contains("0.250 mm"), "{e}");
}

#[test]
fn an_empty_design_has_nothing_to_slice() {
    let mut s = Session::default();
    let e = s.execute("fab.slice", &json!({})).unwrap_err().to_string();
    assert!(e.contains("the design has no body to slice"), "{e}");
}

#[test]
fn several_bodies_need_a_name() {
    let mut s = block();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "operation": "new", "body_name": "Other"}));
    let e = s.execute("fab.slice", &json!({})).unwrap_err().to_string();
    assert!(e.contains("give `body`"), "{e}");
    let r = run(&mut s, "fab.slice", json!({"body": "Other", "thickness": 2, "sheets": false}));
    assert_eq!(r["body"], "Other");
    assert_eq!(r["count"], 5);
}

/// The entities of one layer in a DXF text: (layer, entity type) pairs from the ENTITIES section.
fn dxf_layers(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let start = lines.iter().position(|l| *l == "ENTITIES").unwrap();
    let mut out = Vec::new();
    let mut kind = String::new();
    for w in lines[start + 1..].chunks(2) {
        if let [code, value] = w {
            if *code == "0" {
                kind = (*value).to_string();
            } else if *code == "8" && !kind.is_empty() {
                out.push(((*value).to_string(), kind.clone()));
            }
        }
    }
    out
}

#[test]
fn exported_sheets_read_back_with_cuts_red_and_engraving_blue() {
    let mut s = block();
    let dir = std::env::temp_dir().join(format!("solidcraft-fab-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stem = dir.join("block").to_string_lossy().to_string();
    let r = run(&mut s, "fab.export_sheets", json!({"thickness": 4, "path": stem, "kerf": 0.2}));
    let files = r["files"].as_array().unwrap();
    assert_eq!(files.len(), 2 * r["sheets"].as_u64().unwrap() as usize);
    assert_eq!(files[0]["format"], "dxf");
    assert!(files[0]["path"].as_str().unwrap().ends_with("block-sheet1.dxf"));
    assert!(files[1]["path"].as_str().unwrap().ends_with("block-sheet1.svg"));
    let dxf = std::fs::read_to_string(files[0]["path"].as_str().unwrap()).unwrap();
    let ents = dxf_layers(&dxf);
    let cuts = ents.iter().filter(|(l, _)| l == "CUT").count();
    let engraved = ents.iter().filter(|(l, _)| l == "ENGRAVE").count();
    assert_eq!(ents.iter().filter(|(l, _)| l == "SHEET").count(), 0, "no sheet outline");
    // ten layers, each an outline and two dowel holes; each named
    assert_eq!(cuts, 30, "{ents:?}");
    assert!(engraved >= 10, "{engraved}");
    // the cut outlines are the parts grown by half the kerf each side: 100.2 x 60.2; no outline is
    // the 600 x 400 sheet
    let sizes = outline_sizes(solidcraft_io::read_dxf(&dxf).unwrap());
    assert!(!sizes.iter().any(|&(w, h)| close(w, 600.0, 1e-9) && close(h, 400.0, 1e-9)), "{sizes:?}");
    let (w, h) = largest(&sizes);
    // the nesting may turn a part by 90°
    assert!(close(w.max(h), 100.2, 1e-3) && close(w.min(h), 60.2, 1e-3), "{w} x {h}");
    let svg = std::fs::read_to_string(files[1]["path"].as_str().unwrap()).unwrap();
    assert!(svg.contains(r#"width="600mm" height="400mm""#));
    assert!(svg.contains(r##"stroke="#ff0000""##) && svg.contains(r##"stroke="#0000ff""##));
    assert!(svg.contains("L1"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn exporting_fewer_sheets_to_the_same_path_removes_the_older_ones_past_them() {
    let mut s = block();
    let dir = std::env::temp_dir().join(format!("solidcraft-fab-again-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stem = dir.join("block").to_string_lossy().to_string();
    // a 200 x 100 sheet holds one 100 x 60 layer, so each layer is a sheet
    let export = |s: &mut Session, thickness: f64| {
        run(s, "fab.export_sheets", json!({"thickness": thickness, "path": stem, "sheet_width": 200, "sheet_height": 100, "dowels": 0}))
    };
    let first = export(&mut s, 10.0);
    let second = export(&mut s, 20.0);
    let (n1, n2) = (first["sheets"].as_u64().unwrap(), second["sheets"].as_u64().unwrap());
    assert!(n1 > n2 && n2 > 0, "{n1} then {n2} sheets");
    assert_eq!(first["removed"], 0);
    // both formats of every sheet past the new last one
    assert_eq!(second["removed"].as_u64().unwrap(), 2 * (n1 - n2));
    for ext in ["dxf", "svg"] {
        assert!(std::path::Path::new(&format!("{stem}-sheet{n2}.{ext}")).exists());
        for n in n2 + 1..=n1 {
            assert!(!std::path::Path::new(&format!("{stem}-sheet{n}.{ext}")).exists(), "sheet {n}.{ext} is left");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_path_the_texts_come_back_and_a_router_cuts_true_size() {
    let mut s = block();
    let r = run(
        &mut s,
        "fab.export_sheets",
        json!({"thickness": 10, "machine": "cnc", "tool_diameter": 6, "formats": ["svg"], "labels": false, "dowels": 0}),
    );
    let files = r["files"].as_array().unwrap();
    assert!(files.iter().all(|f| f["format"] == "svg" && f["path"].is_null()));
    let svg = files[0]["text"].as_str().unwrap();
    // four 100 x 60 layers, no holes, no names, nothing engraved
    assert_eq!(svg.matches("<path").count(), r["count"].as_u64().unwrap() as usize);
    // a router cuts the outline at its size (its tool only relieves the inside corners)
    let (w, h) = largest(&outline_sizes(solidcraft_io::read_svg(svg).unwrap()));
    assert!(close(w.max(h), 100.0, 1e-3) && close(w.min(h), 60.0, 1e-3), "{w} x {h}");
}

/// The sizes of the closed outlines in a drawing read back. The readers give each polyline as its
/// segments in order, so a closed outline is a run of segments back to its first point.
fn outline_sizes(geoms: Vec<solidcraft_io::Geom2>) -> Vec<(f64, f64)> {
    let mut sizes = Vec::new();
    let mut run: Vec<solidcraft_kernel::fab::Vec2> = Vec::new();
    for g in geoms {
        let solidcraft_io::Geom2::Line(a, b) = g else {
            run.clear();
            continue;
        };
        if run.last() != Some(&a) {
            run = vec![a];
        }
        run.push(b);
        if run.len() > 3 && run.first() == Some(&b) {
            let (xs, ys) = (run.iter().map(|p| p.x), run.iter().map(|p| p.y));
            let (x0, y0) = (xs.clone().fold(f64::MAX, f64::min), ys.clone().fold(f64::MAX, f64::min));
            sizes.push((xs.fold(f64::MIN, f64::max) - x0, ys.fold(f64::MIN, f64::max) - y0));
            run.clear();
        }
    }
    sizes
}

/// The size with the largest area.
fn largest(sizes: &[(f64, f64)]) -> (f64, f64) {
    sizes.iter().copied().fold((0.0, 0.0), |a, s| if s.0 * s.1 > a.0 * a.1 { s } else { a })
}

#[test]
fn the_slicing_settings_reach_the_kernel_with_their_defaults() {
    let p: crate::schema::fab::FabSettingsParams = serde_json::from_value(json!({"style": "rod"})).unwrap();
    let (fs, ss) = super::settings(&p);
    assert_eq!(fs.axis, solidcraft_kernel::fab::Axis::X);
    assert_eq!(fs.thickness, 3.0);
    assert_eq!(ss.width, 600.0);
    assert_eq!(ss.machine, solidcraft_kernel::fab::Machine::Laser { kerf: 0.15 });
    let p: crate::schema::fab::FabSettingsParams = serde_json::from_value(json!({"machine": "cnc"})).unwrap();
    let (fs, ss) = super::settings(&p);
    assert_eq!(fs.axis, solidcraft_kernel::fab::Axis::Z);
    assert_eq!(ss.machine, solidcraft_kernel::fab::Machine::Router { tool_diameter: 3.175 });
}

/// The words the params text gives as a default: after `default` in the clause that starts with
/// `start`, up to the next comma or bracket.
fn documented_default(start: &str) -> String {
    let doc = settings_doc!();
    let clause = doc.split(';').map(str::trim).find(|c| c.starts_with(start)).unwrap_or_else(|| panic!("no `{start}` in: {doc}"));
    let (_, words) = clause.split_once("default ").unwrap_or_else(|| panic!("no default in `{clause}`"));
    words.split([',', ')']).next().unwrap_or_default().trim().to_string()
}

/// Each default the params text states is the one a slicing starts from: the recipe's, through
/// `solidcraft_kernel::fab`, and for the axis the one `settings` picks for the style.
#[test]
fn the_params_text_states_the_recipes_defaults() {
    use solidcraft_kernel::fab::{DEFAULT_KERF, DEFAULT_SETTINGS as D, DEFAULT_SHEETS as S, DEFAULT_TOOL_DIAMETER};
    for (start, value) in [
        ("thickness?", D.thickness.to_string()),
        ("play?", D.play.to_string()),
        ("rod_diameter?", D.rod_diameter.to_string()),
        ("dowels?", D.dowels.to_string()),
        ("dowel_diameter?", D.dowel_diameter.to_string()),
        ("wall?", D.wall.to_string()),
        ("plate_margin?", D.plate_margin.to_string()),
        ("guide_outline?", D.guide_outline.to_string()),
        ("kerf?", DEFAULT_KERF.to_string()),
        ("tool_diameter?", DEFAULT_TOOL_DIAMETER.to_string()),
        ("sheet_width?, sheet_height?", format!("{} x {}", S.width, S.height)),
        ("gap?", S.gap.to_string()),
        ("margin?", S.margin.to_string()),
        ("labels?", S.labels.to_string()),
        ("label_height?", S.label_height.to_string()),
    ] {
        assert_eq!(documented_default(start), value, "{start}");
    }
    let settings = |p: Value| super::settings(&serde_json::from_value(p).unwrap());
    let style = documented_default("style?");
    assert_eq!(settings(json!({"style": style})).0.style, D.style, "style: {style}");
    let machine = documented_default("machine?");
    assert_eq!(settings(json!({"machine": machine})).1.machine, S.machine, "machine: {machine}");
    for (start, style) in [("axis?", "stacked"), ("rod:", "rod"), ("base and back:", "base"), ("base and back:", "back")] {
        let axis = documented_default(start);
        assert_eq!(settings(json!({"style": style, "axis": axis})).0.axis, settings(json!({"style": style})).0.axis, "{style}: {axis}");
    }
}

/// A design whose only feature imports a 20 mm cube from the origin as the mesh body `Mesh`: 8
/// corners, 12 triangles facing out, `extra` triangles added and the triangles at `drop` left out.
fn mesh_cube(extra: &[[u32; 3]], drop: &[usize]) -> Session {
    let positions: Vec<f64> = (0..8u32).flat_map(|i| [i & 1, (i >> 1) & 1, (i >> 2) & 1].map(|b| 20.0 * f64::from(b))).collect();
    let cube: [[u32; 3]; 12] =
        [[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
    let triangles: Vec<u32> = cube.iter().enumerate().filter(|(i, _)| !drop.contains(i)).map(|(_, t)| t).chain(extra).flatten().copied().collect();
    let mut doc = solidcraft_doc::Document::default();
    doc.add_feature(
        solidcraft_doc::FeatureKind::MeshImport {
            file: "cube.stl".into(),
            meshes: vec![solidcraft_doc::MeshData {
                name: "Mesh".into(),
                positions: positions.into(),
                triangles: triangles.into(),
                color: None,
                corner_normals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    Session::new(doc)
}

/// A mesh body is sliced like a solid one: picked as the only body or by name, its defects
/// reported; a gap wider than `mesh_gap` refuses naming the plane, the gap and the setting, and a
/// wide enough `mesh_gap` closes it.
#[test]
fn a_mesh_body_is_sliced_and_its_defects_and_gaps_are_worded() {
    let mut s = mesh_cube(&[], &[]);
    let r = run(&mut s, "fab.slice", json!({"thickness": 4, "dowels": 0, "sheets": false}));
    assert_eq!((r["body"].as_str(), r["count"].as_u64()), (Some("Mesh"), Some(5)), "{r}");
    assert!(close(part(&r, "L1")["area_mm2"].as_f64().unwrap(), 400.0, 1e-6), "{r}");
    assert!(codes(&r).is_empty(), "{r}");
    let named = run(&mut s, "fab.slice", json!({"body": "Mesh", "thickness": 4, "dowels": 0, "sheets": false}));
    assert_eq!(names(&named), names(&r));

    // a duplicate of the first triangle: ignored and reported, the parts the same
    let mut s = mesh_cube(&[[0, 2, 1]], &[]);
    let r = run(&mut s, "fab.slice", json!({"thickness": 4, "dowels": 0, "sheets": false}));
    assert_eq!(codes(&r), ["mesh_repaired"], "{r}");
    let w = &r["warnings"][0];
    assert_eq!(w["duplicates"], 1, "{w}");
    assert_eq!(w["message"], "The mesh has defects; slicing worked around them: 1 duplicate triangles ignored", "{w}");
    assert!(close(part(&r, "L1")["area_mm2"].as_f64().unwrap(), 400.0, 1e-6), "{r}");

    // a side triangle missing: at height z its gap is 20 - z mm wide
    let mut s = mesh_cube(&[], &[4]);
    for p in [json!({"thickness": 4, "mesh_gap": 0}), json!({"thickness": 4})] {
        let e = s.execute("fab.slice", &p).unwrap_err();
        assert!(matches!(e, crate::EngineError::BadParams { .. }), "{p}: {e}");
        let e = e.to_string();
        assert!(
            e.contains("the mesh is open where the slice at Z = ")
                && e.contains("set mesh_gap to at least ")
                && e.ends_with(" mm or repair the mesh"),
            "{p}: {e}"
        );
    }
    let r = run(&mut s, "fab.slice", json!({"thickness": 4, "dowels": 0, "mesh_gap": 25, "sheets": false}));
    assert_eq!(r["count"], 5, "{r}");
    assert!(close(part(&r, "L1")["area_mm2"].as_f64().unwrap(), 400.0, 1e-6), "{r}");
    let closed: Vec<&Value> = r["warnings"].as_array().unwrap().iter().filter(|w| w["code"] == "gaps_closed").collect();
    assert_eq!(closed.len(), 5, "{r}");
    let messages: Vec<&str> = closed.iter().map(|w| w["message"].as_str().unwrap()).collect();
    assert!(
        messages.iter().all(|m| m.starts_with("Slice at Z = ")
            && m.contains("the mesh is open there; closed 1 gap (")
            && m.ends_with(" mm) with a straight line")),
        "{messages:?}"
    );
    assert!(messages.iter().any(|m| m.contains("closed 1 gap (18.00 mm) with a straight line")), "{messages:?}");
    let e = s.execute("fab.slice", &json!({"mesh_gap": -1})).unwrap_err().to_string();
    assert!(e.contains("`mesh_gap` is out of range: it must be "), "{e}");
}
