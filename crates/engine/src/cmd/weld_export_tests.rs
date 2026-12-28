use super::*;
use solidcraft_derive::json;
use solidcraft_doc::weld::{WeldNdt, WeldOtherSide, WeldSection};

fn run(s: &mut Session, p: Value) -> Value {
    s.execute(CMD, &p).unwrap_or_else(|e| panic!("{CMD}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute(CMD, &p).unwrap_err().to_string()
}

fn weld(s: &mut Session, id: u64, number: u32, settings: WeldSettings) {
    settings.validate().unwrap();
    s.doc_mut().welds.push(WeldRecord {
        id,
        number,
        label: None,
        settings,
        symbol: None,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
    });
}

/// A fillet on both sides of its joint, five 40 mm elements a side, with every manufacturing field
/// set and three layers of passes.
fn two_sided() -> WeldSettings {
    WeldSettings {
        size: [("a".to_string(), 4.)].into_iter().collect(),
        spans: Some(WeldSpans { count: 5, length_mm: 40., pitch_mm: 100. }),
        both_sides: true,
        passes: vec![1, 2, 3],
        process: Some("135".into()),
        position: Some("PB".into()),
        wps: Some("WPS-014".into()),
        quality: Some("ISO 5817-C".into()),
        ndt: Some(WeldNdt { methods: [("VT".to_string(), 100.), ("MT".to_string(), 10.)].into_iter().collect(), note: None }),
        filler: Some("ISO 14341-A G 3Si1".into()),
        ..WeldSettings::default()
    }
}

fn spot() -> WeldSettings {
    WeldSettings {
        weld_type: "spot".into(),
        size: [("d".to_string(), 5.)].into_iter().collect(),
        process: Some("21".into()),
        ..WeldSettings::default()
    }
}

/// A session with the two-sided fillet as W3 and a spot weld as W1, saved in that order.
fn welded() -> Session {
    let mut s = Session::default();
    weld(&mut s, 12, 3, two_sided());
    weld(&mut s, 13, 1, spot());
    s
}

/// The fields of a CSV text, record by record: quoted fields with doubled quotes, as the list writes them.
fn records(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut field, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            ('"', _) => quoted = !quoted,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ => field.push(c),
        }
    }
    rows
}

#[test]
fn the_json_list_holds_each_weld_with_its_sides_and_null_for_what_no_record_holds() {
    let mut s = welded();
    let before = (s.is_dirty(), s.undo.len(), s.doc.welds.clone());
    let reply = run(&mut s, json!({}));
    assert_eq!((&reply["format"], &reply["welds"], reply.get("rows"), reply.get("path")), (&json!("json"), &json!(2), None, None), "{reply}");
    let list: Value = serde_json::from_str(reply["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        (&list["format"], &list["version"], &list["units"]),
        (&json!("solidcraft.weld_qa"), &json!(1), &json!({"length": "mm", "ndt": "percent"}))
    );
    // In number order, not the order saved.
    let welds = list["welds"].as_array().unwrap();
    assert_eq!(welds.iter().map(|w| &w["number"]).collect::<Vec<_>>(), [&json!(1), &json!(3)]);
    // (no picks: nothing is laid, so what it deposits is not known)
    let side = json!({"size": {"a": 4.0}, "spans": {"count": 5, "length_mm": 40.0, "pitch_mm": 100.0}, "deposited_length_mm": null});
    let with = |name: &str| {
        let mut side = side.clone();
        side["side"] = json!(name);
        side
    };
    let expected = json!({
        "id": 12, "number": 3, "label": null, "weld_type": "fillet", "process": "135", "position": "PB", "wps": "WPS-014",
        "execution_class": null, "quality": "ISO 5817-C", "ndt": {"methods": {"MT": 10.0, "VT": 100.0}, "note": null},
        "filler": "ISO 14341-A G 3Si1", "tail_text": null, "root_insert": null, "joint_length_mm": null, "deposited_length_mm": null,
        "passes": [1, 2, 3], "layer_count": 3, "pass_total": 6, "sides": [with("arrow"), with("other")],
        "status": null, "status_reason": null, "density_kg_m3": null, "mass_kg": null, "spots_or_studs": null, "symbol_standard": "iso2553_2019_a",
        "field_weld": false, "all_around": false, "symbol_look": null, "bead_colour": null, "finishing": null, "symbol_text": null, "three_sides": false,
    });
    assert_eq!(welds[1], expected);
    // A continuous weld on one side with nothing else entered: every key is there, and null.
    let spot = &welds[0];
    assert_eq!(spot.as_object().unwrap().keys().collect::<Vec<_>>(), expected.as_object().unwrap().keys().collect::<Vec<_>>());
    for key in ["label", "position", "wps", "execution_class", "quality", "ndt", "filler", "tail_text", "joint_length_mm", "deposited_length_mm"] {
        assert!(spot[key].is_null(), "{key}: {spot}");
    }
    for key in ["passes", "layer_count", "pass_total", "status", "status_reason"] {
        assert!(spot[key].is_null(), "{key}: {spot}");
    }
    assert_eq!(spot["sides"], json!([{"side": "arrow", "size": {"d": 5.0}, "spans": null, "deposited_length_mm": null}]));
    assert_eq!((&spot["weld_type"], &spot["process"]), (&json!("spot"), &json!("21")));
    // Nothing was built or changed.
    assert!((s.is_dirty(), s.undo.len(), s.doc.welds.clone()) == before);
}

#[test]
fn the_csv_list_has_one_row_a_side_in_fixed_columns() {
    let mut s = welded();
    let reply = run(&mut s, json!({"format": "csv"}));
    assert_eq!((&reply["format"], &reply["welds"], &reply["rows"]), (&json!("csv"), &json!(2), &json!(3)), "{reply}");
    let text = reply["text"].as_str().unwrap();
    let header = "id,number,label,side,side_count,weld_type,size_a_mm,size_z_mm,size_z1_mm,size_z2_mm,size_h_mm,size_s_mm,size_d_mm,\
                  size_w_mm,size_t_mm,size_l_mm,size_e_mm,size_c_mm,size_n,spans_count,spans_length_mm,spans_pitch_mm,joint_length_mm,\
                  deposited_length_mm,passes,layer_count,pass_total,process,position,wps,execution_class,quality,ndt_vt_percent,\
                  ndt_pt_percent,ndt_mt_percent,ndt_ut_percent,ndt_rt_percent,ndt_note,filler,tail_text,status,status_reason,size_h2_mm,\
                  density_kg_m3,mass_kg,symbol_standard,field_weld,all_around,symbol_colour,symbol_line_width_pt,symbol_font,\
                  symbol_font_size_pt,bead_colour,finishing,three_sides";
    let rows = records(text);
    assert_eq!(rows[0], header.split(',').chain(["spots_or_studs", "symbol_text", "run_sizes_mm"]).chain(["root_insert"]).collect::<Vec<_>>());
    assert!(text.starts_with("\"id\",\"number\"") && text.ends_with("\"\"\n") && !text.contains('\r'), "{text}");
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|row| row.len() == rows[0].len()));
    let named = |row: &[String]| -> BTreeMap<String, String> { rows[0].iter().cloned().zip(row.iter().cloned()).collect() };
    let spot = named(&rows[1]);
    assert_eq!((spot["id"].as_str(), spot["side"].as_str(), spot["side_count"].as_str(), spot["size_d_mm"].as_str()), ("13", "arrow", "1", "5.0"));
    // Empty, never zero, for what the record does not hold.
    for column in ["label", "size_a_mm", "spans_count", "joint_length_mm", "deposited_length_mm", "passes", "layer_count", "ndt_vt_percent", "status"]
    {
        assert_eq!(spot[column], "", "{column}");
    }
    // Both sides of one weld: the same id, the weld's values on each row; no deposit, as nothing is laid.
    let (arrow, other) = (named(&rows[2]), named(&rows[3]));
    assert_eq!((arrow["side"].as_str(), other["side"].as_str()), ("arrow", "other"));
    for row in [&arrow, &other] {
        let got: Vec<&str> =
            ["id", "number", "side_count", "weld_type", "size_a_mm", "spans_count", "spans_length_mm", "spans_pitch_mm", "deposited_length_mm"]
                .map(|column| row[column].as_str())
                .to_vec();
        assert_eq!(got, ["12", "3", "2", "fillet", "4.0", "5", "40.0", "100.0", ""]);
        let got: Vec<&str> =
            ["passes", "layer_count", "pass_total", "process", "position", "wps", "quality", "filler"].map(|column| row[column].as_str()).to_vec();
        assert_eq!(got, ["1;2;3", "3", "6", "135", "PB", "WPS-014", "ISO 5817-C", "ISO 14341-A G 3Si1"]);
        let ndt: Vec<&str> =
            ["ndt_vt_percent", "ndt_pt_percent", "ndt_mt_percent", "ndt_ut_percent", "ndt_rt_percent"].map(|column| row[column].as_str()).to_vec();
        assert_eq!(ndt, ["100.0", "", "10.0", "", ""]);
        assert_eq!((row["joint_length_mm"].as_str(), row["execution_class"].as_str(), row["status_reason"].as_str()), ("", "", ""));
    }
}

/// W878: an insert to order is in the list, in words with its material and dimensions.
#[test]
fn a_root_insert_is_in_the_list_w878() {
    let mut s = Session::default();
    let settings = WeldSettings {
        weld_type: "butt".into(),
        size: [("h".to_string(), 1.)].into_iter().collect(),
        root_insert: Some("consumable".into()),
        root_insert_note: Some("3 mm 308L".into()),
        ..WeldSettings::default()
    };
    weld(&mut s, 1, 1, settings);
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    assert_eq!(list["welds"][0]["root_insert"], "consumable insert 3 mm 308L");
    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let at = rows[0].iter().position(|heading| heading == "root_insert").unwrap();
    assert_eq!(rows[1][at], "consumable insert 3 mm 308L");
}


/// Text goes out as entered: other scripts, separators and quotes stay in their field,
/// and a field a spreadsheet would run as a formula is written as text.
#[test]
fn text_is_kept_as_entered_and_formulas_are_written_as_text() {
    let mut s = Session::default();
    let settings = WeldSettings {
        process: Some("522+15".into()),
        wps: Some("=HYPERLINK(\"http://x\")".into()),
        tail_text: Some("Naht \"A\", 2. Lage; prüfen 溶接".into()),
        filler: Some("-G 3Si1".into()),
        ndt: Some(WeldNdt { methods: BTreeMap::new(), note: Some("@see sheet 2".into()) }),
        ..WeldSettings::default()
    };
    weld(&mut s, 1, 1, settings);
    s.doc_mut().welds[0].label = Some("+7".into());
    let text = run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap().to_string();
    let rows = records(&text);
    assert_eq!(rows.len(), 2, "{text}");
    let row: BTreeMap<&str, &str> = rows[0].iter().map(String::as_str).zip(rows[1].iter().map(String::as_str)).collect();
    assert_eq!(row["process"], "522+15", "it starts with a digit, so no spreadsheet runs it");
    assert_eq!(row["wps"], "'=HYPERLINK(\"http://x\")");
    assert_eq!(row["tail_text"], "Naht \"A\", 2. Lage; prüfen 溶接");
    assert_eq!(row["filler"], "'-G 3Si1");
    assert_eq!(row["ndt_note"], "'@see sheet 2");
    // A plain number is a number to a spreadsheet too, so it is left as it is.
    assert_eq!(row["label"], "+7");
    assert!(text.contains("\"'=HYPERLINK(\"\"http://x\"\")\""), "{text}");
    // The JSON holds the same text with nothing put before it.
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let weld = &list["welds"][0];
    assert_eq!((&weld["process"], &weld["wps"], &weld["label"]), (&json!("522+15"), &json!("=HYPERLINK(\"http://x\")"), &json!("+7")));
    assert_eq!(weld["ndt"], json!({"methods": {}, "note": "@see sheet 2"}));
    assert_eq!(weld["tail_text"], json!("Naht \"A\", 2. Lage; prüfen 溶接"));
}

#[test]
fn filters_narrow_the_list_and_a_weld_that_does_not_exist_is_refused() {
    let mut s = welded();
    weld(&mut s, 14, 2, WeldSettings { process: Some("131-D".into()), ..WeldSettings::default() });
    let numbers = |s: &mut Session, p: Value| -> Vec<u64> {
        let list: Value = serde_json::from_str(run(s, p)["text"].as_str().unwrap()).unwrap();
        list["welds"].as_array().unwrap().iter().map(|w| w["number"].as_u64().unwrap()).collect()
    };
    assert_eq!(numbers(&mut s, json!({})), [1, 2, 3]);
    assert_eq!(numbers(&mut s, json!({"ids": [12, 13]})), [1, 3]);
    assert_eq!(numbers(&mut s, json!({"numbers": [2]})), [2]);
    assert_eq!(numbers(&mut s, json!({"process": ["131-D", "21"]})), [1, 2]);
    assert_eq!(numbers(&mut s, json!({"process": ["131"]})), [] as [u64; 0], "the process as saved, not its start");
    assert_eq!(numbers(&mut s, json!({"weld_type": ["fillet"]})), [2, 3]);
    assert_eq!(numbers(&mut s, json!({"weld_type": ["fillet"], "process": ["135"]})), [3]);
    assert_eq!(numbers(&mut s, json!({"ids": []})), [] as [u64; 0]);
    for (p, why) in [
        (json!({"ids": [99]}), "no weld has the identity 99"),
        (json!({"numbers": [7]}), "there is no weld W7"),
        (json!({"weld_type": ["braze"]}), "`braze` is not a weld type"),
        (json!({"bom": true}), "`bom` is for csv only"),
        (json!({"path": "welds.txt"}), "must end in .csv or .json"),
        (json!({"ids": vec![12; MAX_WELDS + 1]}), "at most"),
    ] {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    for hostile in [json!({"format": "xml"}), json!({"sides": true}), json!({"ids": [-1]}), json!({"numbers": "all"}), json!({"path": 3})] {
        assert!(s.execute(CMD, &hostile).is_err(), "{hostile}");
    }
}

#[test]
fn a_path_takes_the_file_and_its_ending_the_format() {
    let dir = std::env::temp_dir().join(format!("solidcraft-weld-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = welded();
    let csv = dir.join("welds.CSV").to_string_lossy().into_owned();
    let reply = run(&mut s, json!({"path": csv, "bom": true}));
    assert_eq!((&reply["format"], &reply["path"], reply.get("text"), &reply["rows"]), (&json!("csv"), &json!(csv), None, &json!(3)), "{reply}");
    let written = std::fs::read(&csv).unwrap();
    assert!(written.starts_with(&[0xEF, 0xBB, 0xBF, b'"', b'i', b'd', b'"']), "a byte order mark, then the header");
    let plain = run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap().to_string();
    assert_eq!(written.get(3..), Some(plain.as_bytes()), "without the mark the file is the same text");
    let named = dir.join("welds.json").to_string_lossy().into_owned();
    assert_eq!(run(&mut s, json!({"path": named}))["format"], json!("json"));
    let list: Value = serde_json::from_slice(&std::fs::read(&named).unwrap()).unwrap();
    assert_eq!(list["welds"].as_array().unwrap().len(), 2);
    // The format given wins over the ending.
    let other = dir.join("welds.txt").to_string_lossy().into_owned();
    assert_eq!(run(&mut s, json!({"path": other, "format": "json"}))["format"], json!("json"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_design_without_welds_gives_an_empty_list() {
    let mut s = Session::default();
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    assert_eq!(list["welds"], json!([]));
    let reply = run(&mut s, json!({"format": "csv"}));
    assert_eq!((&reply["welds"], &reply["rows"]), (&json!(0), &json!(0)));
    assert_eq!(records(reply["text"].as_str().unwrap()).len(), 1, "the header alone");
}

/// A web 60 long (y -30 to 30) standing on a base 40 long (y -20 to 20), and the picks of a fillet
/// between the web's side at x = 4 and the base's top.
fn overhanging_web() -> (Session, Value) {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":60,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
    s.execute("solid.box", &json!({"length":8,"width":60,"height":32,"corner":[-4,-30,8],"operation":"new","body_name":"Web"})).unwrap();
    let state = s.model.state();
    let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
    let side = web.face_hits_by_ray([20.0, 0.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
    let top = base.face_hits_by_ray([20.0, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
    let line = serde_json::json!([{"face":side.point,"body":"Web","index":side.face}, {"face":top.point,"body":"Base","index":top.face}]);
    (s, line)
}

fn near(value: &Value, want: f64) -> bool {
    value.as_f64().is_some_and(|v| (v - want).abs() < 1e-6 * want)
}

/// W100: an intermittent weld deposits the lengths laid, not its count times their length. Lengths of
/// 10 at a pitch of 15 along a joint of 40 start at 0, 15 and 30. Arrow side: the second left out,
/// the third set to 5 long: 10 + 5 = 15. Other side: the third set to start at 35, cut at the
/// joint's end: 10 + 10 + 5 = 25. Together 40, not 2 x 3 x 10 = 60, and the beads weigh as much:
/// 12.5 mm² x 40 mm at 7850 kg/m³. The web runs past the base at both ends, and there the kernel ends a joint 0.00002 inside
/// the face that stops: the joint is 39.99996 long.
#[test]
fn an_intermittent_fillet_deposits_the_lengths_laid() {
    const JOINT: f64 = 40.0 - 2.0 * 0.00002;
    let (mut s, line) = overhanging_web();
    let weld = serde_json::json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":true,"face":"flat","both_sides":true,"density":7850,
        "picks":{"line":line}});
    s.execute("weld.create", &weld).unwrap();
    let settings = &mut s.doc_mut().welds[0].settings;
    settings.spans = Some(WeldSpans { count: 3, length_mm: 10., pitch_mm: 15. });
    settings.sections = vec![
        WeldSection { number: 2, skip: true, ..WeldSection::default() },
        WeldSection { number: 3, length: Some(5.), ..WeldSection::default() },
        WeldSection { number: 3, other_side: true, start: Some(35.), ..WeldSection::default() },
    ];
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let weld = &list["welds"][0];
    let other = 10.0 + 10.0 + (JOINT - 35.0);
    assert!(near(&weld["sides"][0]["deposited_length_mm"], 15.0) && near(&weld["sides"][1]["deposited_length_mm"], other), "{weld}");
    assert!(near(&weld["joint_length_mm"], JOINT) && near(&weld["deposited_length_mm"], 15.0 + other), "{weld}");
    assert!(near(&weld["mass_kg"], 12.5 * JOINT * 1e-9 * 7850.0), "{weld}");
    // (in the table a person reads, 40.0 and 25.0)
    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let at = rows[0].iter().position(|column| column == "joint_length_mm").unwrap();
    assert_eq!((rows[1][at].as_str(), rows[2][at + 1].as_str()), ("40.0", "25.0"));
}







/// W101, W106: the same fillet (legs 5 on both sides, throat 3.54, joint of 40) with a throat with
/// penetration of 5 deposits no more metal and no longer a weld: 1000 mm³ at 7850 kg/m³ and 40 a side,
/// though the beads the session holds for the view have the fused root in them.
#[test]
fn a_fillet_s_penetration_is_not_in_its_mass_or_its_lengths() {
    let (mut s, line) = overhanging_web();
    let weld = serde_json::json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":true,"face":"flat","both_sides":true,"density":7850,
        "picks":{"line":line}});
    s.execute("weld.create", &weld).unwrap();
    for deep in [false, true] {
        if deep {
            s.doc_mut().welds[0].settings.size.insert("s".into(), 5.);
        }
        let drawn: f64 = s.weld_beads().iter().map(|bead| bead.body.volume_at(1e-9).unwrap()).sum();
        assert_eq!(drawn > 1001.0, deep, "with penetration {deep}: {drawn} mm³ drawn");
        let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
        let weld = &list["welds"][0];
        assert!(near(&weld["mass_kg"], 0.00785), "with penetration {deep}: {weld}");
        assert!(near(&weld["joint_length_mm"], 40.0) && near(&weld["deposited_length_mm"], 80.0), "with penetration {deep}: {weld}");
    }
}

/// W639: the metal an edge weld melts of its plates is not in its mass either. Two plates of 3, 120 long, flat face: each
/// melted 2, so 4 wide and 0.2 high, 96 mm³ at 7850 kg/m³. With `s` 2 as much is drawn as 4 x 2 x 120 = 960 mm³.
#[test]
fn an_edge_weld_s_thickness_is_not_in_its_mass_w639() {
    let mut s = Session::default();
    for (name, x) in [("One", 0), ("Two", 3)] {
        let plate = serde_json::json!({"length":3,"width":120,"height":40,"corner":[x,0,0],"operation":"new","body_name":name});
        s.execute("solid.box", &plate).unwrap();
    }
    let (index, _) = s.model.state().body("One").unwrap().body.nearest_edge([3.0, 60.0, 40.0].into(), 1e-6).unwrap().unwrap();
    let line = serde_json::json!([{"edge":[3,60,40],"body":"One","index":index}]);
    s.execute("weld.create", &serde_json::json!({"weld_type":"edge","face":"flat","density":7850,"picks":{"line":line}})).unwrap();
    for (size, want) in [(None, 96.0), (Some(2.0), 960.0)] {
        s.doc_mut().welds[0].settings.size = size.map(|size| ("s".to_owned(), size)).into_iter().collect();
        let drawn: f64 = s.weld_beads().iter().map(|bead| bead.body.volume_at(1e-9).unwrap()).sum();
        assert!((drawn - want).abs() < 1e-3, "s {size:?}: {drawn} mm³ drawn");
        let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
        let weld = &list["welds"][0];
        assert!(near(&weld["mass_kg"], 96.0 * 1e-9 * 7850.0) && near(&weld["deposited_length_mm"], 120.0), "s {size:?}: {weld}");
    }
}


/// A continuous fillet that does not build (no picks): its lengths are not known, for the weld or
/// its side.
#[test]
fn a_continuous_fillet_that_does_not_build_has_no_lengths() {
    let mut s = Session::default();
    weld(&mut s, 1, 1, WeldSettings { process: Some("135".into()), ..WeldSettings::default() });
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let weld = &list["welds"][0];
    assert_eq!((&weld["weld_type"], &weld["joint_length_mm"], &weld["deposited_length_mm"]), (&json!("fillet"), &Value::Null, &Value::Null));
    assert_eq!(weld["sides"], json!([{"side": "arrow", "size": {"a": 3.0}, "spans": null, "deposited_length_mm": null}]));
    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    assert_eq!(rows.len(), 2);
    let row: BTreeMap<&str, &str> = rows[0].iter().map(String::as_str).zip(rows[1].iter().map(String::as_str)).collect();
    assert_eq!((row["side"], row["side_count"], row["weld_type"], row["size_a_mm"]), ("arrow", "1", "fillet", "3.0"));
    for column in ["spans_count", "spans_length_mm", "spans_pitch_mm", "joint_length_mm", "deposited_length_mm"] {
        assert_eq!(row[column], "", "{column}");
    }
}

/// pg2 group 5b: a weld with no layout saved lists the passes its beads were laid in by
/// themselves: a fillet of leg 12 in GMAW, past the single-pass fillet of 10 in PB (AWS
/// D1.1:2025 Table 5.3), laid 1, 2.
#[test]
fn a_weld_laid_in_passes_by_itself_lists_its_passes() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":60,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"})).unwrap();
    s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"})).unwrap();
    let state = s.model.state();
    let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
    let side = web.face_hits_by_ray([20.0, 0.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
    let top = base.face_hits_by_ray([20.0, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
    let line = serde_json::json!([{"face":side.point,"body":"Web","index":side.face}, {"face":top.point,"body":"Base","index":top.face}]);
    let weld = serde_json::json!({"weld_type":"fillet","size":{"z":12},"size_by_leg":true,"face":"flat","process":"135","picks":{"line":line}});
    s.execute("weld.create", &weld).unwrap();
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let weld = &list["welds"][0];
    assert_eq!((&weld["passes"], &weld["layer_count"], &weld["pass_total"]), (&json!([1, 2]), &json!(2), &json!(3)), "{list}");
}

/// Check of w410: an uneven X laid in 8 passes on the arrow side and 1 on the other lists each side's own, in
/// the JSON and in its CSV row; it listed the arrow side's for both.
#[test]
fn an_other_side_laid_in_other_passes_lists_its_own_w475() {
    let mut s = Session::default();
    weld(&mut s, 7, 1, WeldSettings { weld_type: "butt".into(), both_sides: true, ..WeldSettings::default() });
    let notices = vec![WeldNotice::PassLayout { layout: vec![1, 2, 2, 3] }, WeldNotice::OtherSidePasses { layout: vec![1], limit: None }];
    let built = BuiltWeld { bodies: Vec::new(), notices };
    let listed = entry(&s.doc.welds[0], Some(&built), None, None, None);
    let json = serde_json::to_value(&listed).unwrap();
    assert_eq!((&json["passes"], &json["pass_total"]), (&json!([1, 2, 2, 3]), &json!(8)), "{json}");
    assert_eq!((json["sides"][0].get("passes"), &json["sides"][1]["passes"]), (None, &json!([1])), "{json}");
    let rows = records(&csv(&[listed]).0);
    let at = |name: &str| rows[0].iter().position(|column| column == name).unwrap();
    let of = |row: usize| ["passes", "layer_count", "pass_total"].map(|name| rows[row][at(name)].clone());
    assert_eq!((of(1), of(2)), (["1;2;2;3", "4", "8"].map(String::from), ["1", "1", "1"].map(String::from)));
}

/// B29-3: a weld with a weld of its own on the other side lists that side's own size, not the arrow
/// side's twice.
#[test]
fn the_other_side_s_own_weld_lists_its_own_size() {
    let sized = |a: f64| WeldSettings { size: [("a".to_string(), a)].into_iter().collect(), ..WeldSettings::default() };
    let mut s = Session::default();
    weld(&mut s, 7, 1, WeldSettings { both_sides: true, other_side: Some(WeldOtherSide::of(&sized(3.))), ..sized(5.) });
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let sides = &list["welds"][0]["sides"];
    assert_eq!((sides[0]["size"]["a"].as_f64(), sides[1]["size"]["a"].as_f64()), (Some(5.), Some(3.)), "{sides}");
}

/// W533: a5 on both sides, the other side's bead drawn at half of it: each side lists the size it is built at.
#[test]
fn each_side_lists_the_size_it_is_built_at_w533() {
    let mut s = Session::default();
    weld(&mut s, 7, 1, WeldSettings { both_sides: true, size: [("a".to_string(), 5.)].into_iter().collect(), ..WeldSettings::default() });
    let half = WeldNotice::SizeReduced { share: 0.5 };
    let notices = vec![half.clone(), WeldNotice::SideSizes { arrow: Vec::new(), other: vec![half] }];
    let entry = entry(&s.doc.welds[0], Some(&BuiltWeld { bodies: Vec::new(), notices }), None, None, None);
    let listed: Vec<_> = entry.sides.iter().map(|side| (side.side, side.weld_type.clone(), side.size["a"])).collect();
    assert_eq!(listed, [("arrow", None, 5.), ("other", None, 2.5)]);
}



/// W568: the list counts the spots and the studs that are there: four spots with the second ticked off are three, and
/// two once the builder left one more out; three studs are three. A weld that does not build has no count, never 0.
#[test]
fn spots_and_studs_are_counted_w568() {
    let mut s = Session::default();
    for (name, height, z) in [("Lo", 1.5, 0.0), ("Up", 1.5, 1.5), ("Deck", 10.0, 100.0)] {
        let block = serde_json::json!({"length":150,"width":40,"height":height,"corner":[0.0,0.0,z],"operation":"new","body_name":name});
        run_command(&mut s, "solid.box", block);
    }
    let state = s.model.state();
    let row = |name: &str, x: &[f64], z: f64| -> Vec<Value> {
        let index = state.body(name).unwrap().body.nearest_face([x[0], 20.0, z].into()).unwrap().1;
        x.iter().map(|x| serde_json::json!({"face":[x, 20.0, z],"body":name,"index":index})).collect()
    };
    let spots = row("Up", &[20.0, 50.0, 80.0, 110.0], 3.0);
    let spots = serde_json::json!({"weld_type":"spot","size":{"d":5},"sections":[{"number":2,"skip":true}],"picks":{"point":spots}});
    run_command(&mut s, "weld.create", spots);
    let studs = row("Deck", &[25.0, 75.0, 125.0], 110.0);
    run_command(&mut s, "weld.create", serde_json::json!({"weld_type":"stud","size":{"d":12},"process":"783","picks":{"point":studs}}));
    weld(&mut s, 99, 9, spot());
    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let column = rows[0].iter().position(|name| name == "spots_or_studs").unwrap();
    assert_eq!(rows[1..].iter().map(|row| row[column].as_str()).collect::<Vec<_>>(), ["3", "3", ""]);
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let listed: Vec<&Value> = list["welds"].as_array().unwrap().iter().map(|weld| &weld["spots_or_studs"]).collect();
    assert_eq!(listed, [&json!(3), &json!(3), &Value::Null]);
    let record = s.doc.welds[0].clone();
    let world = s.world_state().unwrap();
    let mut laid = s.weld_laid_on(record.id, &world).unwrap();
    laid.notices.push(WeldNotice::SpotLeftOut { spot: 1, why: String::new() });
    assert_eq!(record.settings.spots_or_studs_laid(&laid), Some(2));
}

/// W496: five tacks a side, of which 3 are there on the arrow side and 4 on the other: each side lists its own.
#[test]
fn tacks_left_out_are_not_listed_w496() {
    let size = [("l".to_string(), 20.), ("n".to_string(), 5.)].into_iter().collect();
    let tacks = WeldSettings { weld_type: "tack".into(), tack_mode: "count".into(), size, both_sides: true, ..WeldSettings::default() };
    assert!(counts_tacks(&tacks) && !counts_tacks(&WeldSettings { tack_mode: "pitch".into(), ..tacks.clone() }));
    let mut s = Session::default();
    weld(&mut s, 1, 1, tacks);
    let listed = |notices: Vec<WeldNotice>| {
        let entry = entry(&s.doc.welds[0], Some(&BuiltWeld { bodies: Vec::new(), notices }), None, None, None);
        entry.sides.iter().map(|side| side.size.get("n").copied()).collect::<Vec<_>>()
    };
    assert_eq!(listed(Vec::new()), [Some(5.), Some(5.)]);
    assert_eq!(listed(vec![WeldNotice::TacksLaid { asked: [5, 5], there: [3, 4] }]), [Some(3.), Some(4.)]);
}

/// W574: what the list says of tacks, a seam's lengths, spots, studs and layers is what is laid, in a design in mm and in
/// one in inches, where every size is typed in inches. Five tacks of 10 on a joint of 150, π 10 18 / 6 = 94.2478 mm3 each,
/// weigh 5 · 94.2478 mm3 at 7850 kg/m³; behind the web five with the second left out are 4. Three seam lengths of 10 every
/// 25 are six marks each and deposit 30; four spots are six marks each; three studs a collar each; bead rows on a second
/// layer two bodies, 60 · 42 · 2 and the rows' 4504.3352 mm3.
#[test]
fn point_welds_and_layers_list_what_is_laid_in_both_units_w574() {
    let mut off: Vec<String> = Vec::new();
    for (unit, mm) in [("mm", 1.0), ("in", 25.4)] {
        let mut s = Session::default();
        for (name, corner, [length, width, height]) in [
            ("Base", [0.0, 0.0, 0.0], [150.0, 60.0, 8.0]),
            ("Web", [0.0, 26.0, 8.0], [150.0, 8.0, 40.0]),
            ("Lo", [0.0, 100.0, 0.0], [150.0, 40.0, 1.5]),
            ("Up", [0.0, 100.0, 1.5], [150.0, 40.0, 1.5]),
            ("Deck", [0.0, 200.0, 0.0], [150.0, 60.0, 10.0]),
            ("Pad", [0.0, 300.0, 0.0], [60.0, 42.0, 10.0]),
        ] {
            let block = serde_json::json!({"length":length,"width":width,"height":height,"corner":corner,"operation":"new","body_name":name});
            run_command(&mut s, "solid.box", block);
        }
        run_command(&mut s, "document.units", serde_json::json!({"units":unit}));
        let state = s.model.state();
        let on = |name: &str, p: [f64; 3]| {
            let (_, index) = state.body(name).unwrap().body.nearest_face(p.into()).unwrap();
            serde_json::json!({"face":p,"body":name,"index":index})
        };
        let row = |name: &str, x: &[f64], y: f64, z: f64| x.iter().map(|&x| on(name, [x, y, z])).collect::<Vec<_>>();
        let tacks = serde_json::json!({"l":10.0 / mm,"n":5});
        let steel = 7850.0;
        // (the weld; its bodies and mm3 together; what its one side lists)
        let front = 5.0 * 30.0 * std::f64::consts::PI;
        let welds = [
            (
                "tacks",
                serde_json::json!({"weld_type":"tack","tack_mode":"count","size":tacks,"density":steel,
                    "picks":{"line":[on("Web", [75.0, 26.0, 30.0]), on("Base", [75.0, 10.0, 8.0])]}}),
                (5, front),
                vec![("/size/n", 5.0), ("/size/l", 10.0)],
            ),
            (
                "tacks, one left out",
                serde_json::json!({"weld_type":"tack","tack_mode":"count","size":tacks,"density":steel,"sections":[{"number":2,"skip":true}],
                    "picks":{"line":[on("Web", [75.0, 34.0, 30.0]), on("Base", [75.0, 50.0, 8.0])]}}),
                (4, 0.8 * front),
                vec![("/size/n", 4.0), ("/size/l", 10.0)],
            ),
            (
                "seam lengths",
                serde_json::json!({"weld_type":"seam","size":{"w":5.0 / mm},"spans":{"count":3,"length_mm":10,"pitch_mm":25},
                    "picks":{"line":row("Up", &[20.0, 82.0], 110.0, 3.0)}}),
                (18, 3.0 * 4.448_852),
                vec![("/size/w", 5.0), ("/spans/count", 3.0), ("/spans/pitch_mm", 25.0), ("/deposited_length_mm", 30.0)],
            ),
            (
                "spots",
                serde_json::json!({"weld_type":"spot","size":{"d":5.0 / mm},"picks":{"point":row("Up", &[20.0, 50.0, 80.0, 110.0], 130.0, 3.0)}}),
                (24, 4.0 * 1.298_852),
                vec![("/size/d", 5.0)],
            ),
            (
                "studs",
                serde_json::json!({"weld_type":"stud","size":{"d":12.0 / mm},"process":"783",
                    "picks":{"point":row("Deck", &[25.0, 75.0, 125.0], 230.0, 10.0)}}),
                (3, 3.0 * 294.198_789),
                vec![("/size/d", 12.0)],
            ),
            (
                "bead rows in two layers",
                serde_json::json!({"weld_type":"surfacing","size":{"t":2.0 / mm,"w":10.0 / mm,"n":2},"overlap":4.0 / mm,
                    "picks":{"area":[on("Pad", [5.0, 305.0, 10.0])]}}),
                (2, 5040.0 + 4504.335),
                vec![("/size/n", 2.0), ("/size/t", 2.0), ("/size/w", 10.0)],
            ),
        ];
        for (what, weld, (count, volume), listed) in welds {
            let what = format!("{what}, {unit}");
            let id = match s.execute("weld.create", &weld) {
                Ok(made) => made["id"].as_u64().unwrap(),
                Err(e) => {
                    off.push(format!("{what}: refused: {e}"));
                    continue;
                }
            };
            let number = s.doc.welds.iter().find(|w| w.id == id).unwrap().number;
            let beads: Vec<f64> = s
                .weld_beads()
                .iter()
                .filter(|bead| bead.name.starts_with(&format!("W{number} ")))
                .map(|bead| bead.body.volume_at(1e-9).unwrap())
                .collect();
            let laid: f64 = beads.iter().sum();
            if beads.len() != count || (laid - volume).abs() > 1e-4 * volume {
                off.push(format!("{what}: {} bodies, {laid} mm3, for {count} and {volume}", beads.len()));
            }
            let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
            let entry = list["welds"].as_array().unwrap().iter().find(|w| w["id"] == id).unwrap().clone();
            let side = &entry["sides"][0];
            for (at, want) in listed {
                if !side.pointer(at).is_some_and(|value| near(value, want)) {
                    off.push(format!("{what}: {at} of {side}, not {want}"));
                }
            }
            if weld.get("density").is_some() && !entry["mass_kg"].as_f64().is_some_and(|kg| (kg - volume * 1e-9 * steel).abs() < 1e-4 * kg) {
                off.push(format!("{what}: {} kg for {}", entry["mass_kg"], volume * 1e-9 * steel));
            }
        }
    }
    assert!(off.is_empty(), "{} off:\n{}", off.len(), off.join("\n"));
}

/// W34: a weld over a contact area is the parts' own metal, melted or pressed: with a density set it weighs 0 as
/// filler, though 0.4 mm of the parts are drawn as the weld.
#[test]
fn a_contact_surface_weld_weighs_nothing_as_filler() {
    let (mut s, area) = overhanging_web();
    s.execute("weld.create", &json!({"weld_type":"interface","density":7850,"picks":{"area":area}})).unwrap();
    assert!(!s.weld_beads().is_empty());
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    assert_eq!((&list["welds"][0]["mass_kg"], &list["welds"][0]["density_kg_m3"]), (&json!(0.0), &json!(7850.0)));
}

/// W478: a side continuous beside an intermittent one lists no row of its own, the other its own.
#[test]
fn each_side_lists_its_own_lengths_w478() {
    let mut s = Session::default();
    let other = WeldOtherSide { spans: Some(Some(WeldSpans { count: 3, length_mm: 20., pitch_mm: 40. })), ..WeldOtherSide::default() };
    weld(&mut s, 7, 1, WeldSettings { both_sides: true, other_side: Some(other), ..WeldSettings::default() });
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let sides = &list["welds"][0]["sides"];
    assert_eq!((&sides[0]["spans"], &sides[1]["spans"]["count"], &sides[1]["spans"]["length_mm"]), (&Value::Null, &json!(3), &json!(20.)), "{sides}");
}

/// A weld on the other side only is one side and one row, named `other`; with no picks nothing is
/// laid, and its deposit is not guessed from the row saved.
#[test]
fn a_plug_filled_full_against_its_depth_lists_no_depth_w486() {
    let settings = WeldSettings { weld_type: "plug".into(), size: [("s".to_string(), 5.)].into_iter().collect(), ..WeldSettings::default() };
    assert!(reads_beads(&settings), "its beads tell what its hole takes");
    let mut s = Session::default();
    weld(&mut s, 1, 1, settings);
    let record = &s.doc.welds[0];
    for (full, listed) in [(false, Some(5.)), (true, None)] {
        let notices = if full { vec![WeldNotice::PlugDrawn { full, flat: false }] } else { Vec::new() };
        let entry = entry(record, Some(&BuiltWeld { bodies: Vec::new(), notices }), None, None, None);
        assert_eq!(entry.sides[0].size.get("s").copied(), listed, "full {full}");
    }
}

#[test]
fn a_weld_on_the_other_side_alone_is_one_other_row() {
    let mut s = Session::default();
    let settings =
        WeldSettings { side: "other".into(), spans: Some(WeldSpans { count: 3, length_mm: 25., pitch_mm: 60. }), ..WeldSettings::default() };
    weld(&mut s, 7, 1, settings);
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let weld = &list["welds"][0];
    let sides = weld["sides"].as_array().unwrap();
    assert_eq!(sides.len(), 1, "{sides:?}");
    assert_eq!((&sides[0]["side"], &sides[0]["deposited_length_mm"], &weld["deposited_length_mm"]), (&json!("other"), &Value::Null, &Value::Null));
    let reply = run(&mut s, json!({"format": "csv"}));
    assert_eq!(reply["rows"], json!(1));
    let rows = records(reply["text"].as_str().unwrap());
    assert_eq!(rows.len(), 2, "the header and exactly one row");
    let row: BTreeMap<&str, &str> = rows[0].iter().map(String::as_str).zip(rows[1].iter().map(String::as_str)).collect();
    assert_eq!((row["id"], row["side"], row["side_count"], row["deposited_length_mm"]), ("7", "other", "1", ""));
}

const JIS: &str = "jis_z_3021_2016";

/// The numbers of weld `id` twice in one form, "arrow a=3 5x40@100; other z=4": as its symbol has them (in mm, before a
/// standard writes them its way), and as `weld.export` lists them. A From/To is `L` and its length; tacks, which have no
/// sign, are the words of the tail.
fn told_twice(s: &mut Session, id: u64) -> [String; 2] {
    use solidcraft_feature_weld::symbol_drawing::{Kind, Size};
    let settings = s.doc.welds.iter().find(|w| w.id == id).unwrap().settings.clone();
    let notices = s.weld_notices(id).map(|told| told.to_vec()).unwrap_or_default();
    let symbol = settings.symbol_in_view(None, &notices, || [None; 2], 1.0).unwrap();
    let list: Value = serde_json::from_str(run(s, json!({"ids": [id]}))["text"].as_str().unwrap()).unwrap();
    let weld = &list["welds"][0];
    let rows = weld["sides"].as_array().unwrap();
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    let number = |v: &Value| v.as_f64().map_or_else(|| "none".to_owned(), |v| round(v).to_string());

    if settings.weld_type == "tack" {
        let size = &rows[0]["size"];
        // (JIS: the count in brackets behind the length, the pitch as it is and by its name)
        if settings.symbol_standard == JIS {
            let count = if size["n"].is_null() { String::new() } else { format!("({})", number(&size["n"])) };
            let pitch = if size["e"].is_null() { String::new() } else { format!(", pitch {}", number(&size["e"])) };
            return [symbol.tail.unwrap_or_default(), format!("tack {}{count}{pitch}", number(&size["l"]))];
        }
        let gap = || round(size["e"].as_f64().unwrap() - size["l"].as_f64().unwrap());
        let count = if size["n"].is_null() { String::new() } else { format!("{}×", number(&size["n"])) };
        let space = if size["e"].is_null() { String::new() } else { format!(" ({})", gap()) };
        return [symbol.tail.unwrap_or_default(), format!("tack {count}{}{space}", number(&size["l"]))];
    }
    let mut signs = Vec::new();
    for (name, sign) in [("arrow", &symbol.arrow_side), ("other", &symbol.other_side)] {
        let Some(sign) = sign.as_ref().filter(|sign| !matches!(sign.kind, Kind::BackingRun | Kind::BackingStrip)) else { continue };
        let one = match sign.kind {
            Kind::Seam | Kind::ResistanceSeam => "w",
            Kind::Surfacing => "t",
            Kind::Plug | Kind::Edge => "s",
            _ => "d",
        };
        let sizes = match sign.size {
            None => Vec::new(),
            Some(Size::Leg(v)) => vec![("z", v)],
            Some(Size::Throat(v)) => vec![("a", v)],
            Some(Size::ButtPenetration(v)) => vec![("s", v)],
            Some(Size::DeepPenetrationThroat { total_mm, nominal_mm }) => vec![("s", total_mm), ("a", nominal_mm)],
            Some(Size::UnequalLegs { first_mm, second_mm }) => vec![("z1", first_mm), ("z2", second_mm)],
            Some(Size::Nominal(v)) => vec![(one, v)],
            Some(size @ Size::Hole { .. }) => size.parts(),
        };
        let mut words = vec![name.to_owned()];
        words.extend(sizes.into_iter().map(|(key, v)| format!("{key}={}", round(v))));
        words.extend(match (sign.length_mm, sign.intermittent) {
            (Some(l), Some(row)) => Some(format!("{}x{}@{}", row.count.unwrap_or(0), round(l), round(row.pitch_mm))),
            (Some(l), None) => Some(format!("L{}", round(l))),
            _ => None,
        });
        signs.push(words.join(" "));
    }
    let mut listed = Vec::new();
    for row in rows {
        // the sizes a sign of this type gives, in its order (a fillet's in one of its forms)
        let keys: &[&str] = match row.get("weld_type").unwrap_or(&weld["weld_type"]).as_str().unwrap() {
            "fillet" if !row["size"]["z1"].is_null() => &["z1", "z2"],
            "fillet" => &["s", "a", "z"],
            "seam" => &["w"],
            "surfacing" => &["t"],
            "spot" | "stud" => &["d"],
            _ => &["s"],
        };
        let mut words = vec![row["side"].as_str().unwrap().to_owned()];
        words.extend(keys.iter().filter(|key| !row["size"][**key].is_null()).map(|key| format!("{key}={}", number(&row["size"][*key]))));
        let spans = &row["spans"];
        if !spans.is_null() {
            words.push(format!("{}x{}@{}", number(&spans["count"]), number(&spans["length_mm"]), number(&spans["pitch_mm"])));
        } else if settings.extent.is_some() {
            words.push(format!("L{}", number(&row["deposited_length_mm"])));
        }
        listed.push(words.join(" "));
    }
    [signs.join("; "), listed.join("; ")]
}



/// W575: two tacks at points are "tack 2×5" on the symbol; the list gives their length and no count, as it does by
/// `size_n` for tacks counted.
#[test]
#[ignore = "known: w575.md, finding 3"]
fn tacks_at_points_are_counted_in_the_list_w575() {
    let mut s = Session::default();
    let points = r#"{"weld_type":"tack","tack_mode":"points","size":{"l":5},"picks":{"point":[{"point":[0,0,0]},{"point":[9,0,0]}]}}"#;
    weld(&mut s, 1, 1, serde_json::from_str(points).unwrap());
    let [sign, listed] = told_twice(&mut s, 1);
    assert_eq!((sign.as_str(), listed.as_str()), ("tack 2×5", "tack 2×5"));
}

/// The CSV's columns only ever grow at the end. Every size key and NDT method a record can hold
/// has its column, so a key or method added to the records fails here until it is given one, and
/// the header test above keeps the columns of version 1 where they are.
#[test]
fn every_size_key_and_ndt_method_has_a_column_and_the_first_columns_stay() {
    for key in solidcraft_doc::weld::SIZE_KEYS {
        assert!(SIZE_COLUMNS.contains(key) || LATER_SIZE_COLUMNS.contains(key), "size key `{key}` has no CSV column: add it after the last column (not to LATER_SIZE_COLUMNS)");
    }
    for method in solidcraft_doc::weld::NDT_METHODS {
        assert!(NDT_COLUMNS.contains(method), "NDT method `{method}` has no CSV column: add it after the last column");
    }
    assert_eq!(NDT_COLUMNS[..5], ["VT", "PT", "MT", "UT", "RT"]);
    assert_eq!(SIZE_COLUMNS[..13], ["a", "z", "z1", "z2", "h", "s", "d", "w", "t", "l", "e", "c", "n"]);
    assert_eq!(LATER_SIZE_COLUMNS, ["h2"]);
}

/// W54: asked for, the list fills each weld's status as weld.status gives it, and `statuses` keeps
/// only welds that stand so; left out, those columns stay empty.
#[test]
fn the_status_is_filled_when_asked_for_and_filters_the_list() {
    let mut s = Session::default();
    run_command(&mut s, "solid.box", json!({"length":42,"width":40,"height":8,"corner":[-30,-20,0],"operation":"new","body_name":"Base"}));
    run_command(&mut s, "solid.box", json!({"length":8,"width":40,"height":32,"corner":[-4,-20,8],"operation":"new","body_name":"Web"}));
    let state = s.model.state();
    let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
    let side = web.face_hits_by_ray([20.0, 0.0, 20.0], [-1.0, 0.0, 0.0]).unwrap().into_iter().find(|h| (h.point[0] - 4.0).abs() < 1e-6).unwrap();
    let top = base.face_hits_by_ray([8.0, 0.0, 50.0], [0.0, 0.0, -1.0]).unwrap().into_iter().find(|h| (h.point[2] - 8.0).abs() < 1e-6).unwrap();
    let built = run_command(
        &mut s,
        "weld.create",
        json!({"weld_type":"fillet","size":{"z":4},"process":"135","picks":{"line":[
            {"face":side.point,"body":"Web","index":side.face},
            {"face":top.point,"body":"Base","index":top.face}
        ]}}),
    )["id"]
        .as_u64()
        .unwrap();
    // A weld with no picks, which weld.status cannot find on any part.
    weld(&mut s, 99, 7, spot());
    let statuses = run_command(&mut s, "weld.status", json!({}));
    let expected = |id: u64| statuses["welds"].as_array().unwrap().iter().find(|w| w["id"] == id).cloned().unwrap();
    assert_eq!(expected(built)["status"], "built", "{statuses}");
    let other = expected(99);
    assert_ne!(other["status"], "built", "{statuses}");

    let before = s.doc.clone();
    let plain = run(&mut s, json!({}));
    let list: Value = serde_json::from_str(plain["text"].as_str().unwrap()).unwrap();
    assert!(list["welds"].as_array().unwrap().iter().all(|w| w["status"].is_null() && w["status_reason"].is_null()), "{list}");

    let filled = run(&mut s, json!({"with_status": true}));
    let list: Value = serde_json::from_str(filled["text"].as_str().unwrap()).unwrap();
    let welds = list["welds"].as_array().unwrap();
    assert_eq!(welds.len(), 2, "{list}");
    let of = |id: u64| welds.iter().find(|w| w["id"] == id).unwrap();
    assert_eq!(of(built)["status"], "built");
    assert!(of(built)["status_reason"].is_null(), "{list}");
    assert_eq!(of(99)["status"], other["status"]);
    assert_eq!(of(99)["status_reason"], other["why"]);
    assert_eq!(s.doc, before, "nothing saved");

    let only_built = run(&mut s, json!({"statuses": ["built"], "format": "csv"}));
    assert_eq!(only_built["welds"], 1, "{only_built}");
    let rows = records(only_built["text"].as_str().unwrap());
    let column = rows[0].iter().position(|name| name == "status").unwrap();
    assert_eq!(rows[1][column], "built");
    assert_eq!(rows[1][0], built.to_string());
    let rest = run(&mut s, json!({"statuses": [other["status"]], "numbers": [7]}));
    assert_eq!(rest["welds"], 1, "{rest}");
    assert_eq!(run(&mut s, json!({"statuses": [other["status"]], "ids": [built]}))["welds"], 0);
    assert!(refused(&mut s, json!({"statuses": ["mended"]})).contains("mended"));
    assert_eq!(s.doc, before, "nothing saved");
}

fn run_command(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}
