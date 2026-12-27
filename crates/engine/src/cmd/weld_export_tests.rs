use super::*;
use solidcraft_derive::json;
use solidcraft_doc::weld::{WeldNdt, WeldSettings};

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
    let side = json!({"size": {"a": 4.0}, "spans": {"count": 5, "length_mm": 40.0, "pitch_mm": 100.0}, "deposited_length_mm": 200.0});
    let with = |name: &str| {
        let mut side = side.clone();
        side["side"] = json!(name);
        side
    };
    let expected = json!({
        "id": 12, "number": 3, "label": null, "weld_type": "fillet", "process": "135", "position": "PB", "wps": "WPS-014",
        "execution_class": null, "quality": "ISO 5817-C", "ndt": {"methods": {"MT": 10.0, "VT": 100.0}, "note": null},
        "filler": "ISO 14341-A G 3Si1", "tail_text": null, "joint_length_mm": null, "deposited_length_mm": 400.0,
        "passes": [1, 2, 3], "layer_count": 3, "pass_total": 6, "sides": [with("arrow"), with("other")],
        "status": null, "status_reason": null,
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
                  ndt_pt_percent,ndt_mt_percent,ndt_ut_percent,ndt_rt_percent,ndt_note,filler,tail_text,status,status_reason,size_h2_mm,size_o_mm";
    let rows = records(text);
    assert_eq!(rows[0], header.split(',').collect::<Vec<_>>());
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
    // Both sides of one weld: the same id, the weld's values on each row, each side's own deposit.
    let (arrow, other) = (named(&rows[2]), named(&rows[3]));
    assert_eq!((arrow["side"].as_str(), other["side"].as_str()), ("arrow", "other"));
    for row in [&arrow, &other] {
        let got: Vec<&str> =
            ["id", "number", "side_count", "weld_type", "size_a_mm", "spans_count", "spans_length_mm", "spans_pitch_mm", "deposited_length_mm"]
                .map(|column| row[column].as_str())
                .to_vec();
        assert_eq!(got, ["12", "3", "2", "fillet", "4.0", "5", "40.0", "100.0", "200.0"]);
        let got: Vec<&str> =
            ["passes", "layer_count", "pass_total", "process", "position", "wps", "quality", "filler"].map(|column| row[column].as_str()).to_vec();
        assert_eq!(got, ["1;2;3", "3", "6", "135", "PB", "WPS-014", "ISO 5817-C", "ISO 14341-A G 3Si1"]);
        let ndt: Vec<&str> =
            ["ndt_vt_percent", "ndt_pt_percent", "ndt_mt_percent", "ndt_ut_percent", "ndt_rt_percent"].map(|column| row[column].as_str()).to_vec();
        assert_eq!(ndt, ["100.0", "", "10.0", "", ""]);
        assert_eq!((row["joint_length_mm"].as_str(), row["execution_class"].as_str(), row["status_reason"].as_str()), ("", "", ""));
    }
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

/// A continuous fillet on the arrow side: no spans, so no deposited length, for the weld or its
/// side; a continuous weld may cover only part of its joint.
#[test]
fn a_continuous_fillet_has_no_deposited_length() {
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

/// A weld on the other side only is one side and one row, named `other`, with its own deposit.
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
    assert_eq!((&sides[0]["side"], &sides[0]["deposited_length_mm"], &weld["deposited_length_mm"]), (&json!("other"), &json!(75.0), &json!(75.0)));
    let reply = run(&mut s, json!({"format": "csv"}));
    assert_eq!(reply["rows"], json!(1));
    let rows = records(reply["text"].as_str().unwrap());
    assert_eq!(rows.len(), 2, "the header and exactly one row");
    let row: BTreeMap<&str, &str> = rows[0].iter().map(String::as_str).zip(rows[1].iter().map(String::as_str)).collect();
    assert_eq!((row["id"], row["side"], row["side_count"], row["deposited_length_mm"]), ("7", "other", "1", "75.0"));
}

/// The CSV's columns only ever grow at the end. Every size key and NDT method a record can hold
/// has its column, so a key or method added to the records fails here until it is given one, and
/// the header test above keeps the columns of version 1 where they are.
#[test]
fn every_size_key_and_ndt_method_has_a_column_and_the_first_columns_stay() {
    for key in solidcraft_doc::weld::SIZE_KEYS {
        assert!(SIZE_COLUMNS.contains(key) || LATER_SIZE_COLUMNS.contains(key), "size key `{key}` has no CSV column: add it after the last column");
    }
    for method in solidcraft_doc::weld::NDT_METHODS {
        assert!(NDT_COLUMNS.contains(method), "NDT method `{method}` has no CSV column: add it after the last column");
    }
    assert_eq!(NDT_COLUMNS[..5], ["VT", "PT", "MT", "UT", "RT"]);
    assert_eq!(SIZE_COLUMNS[..13], ["a", "z", "z1", "z2", "h", "s", "d", "w", "t", "l", "e", "c", "n"]);
    assert_eq!(LATER_SIZE_COLUMNS[..2], ["h2", "o"]);
}

/// W54: asked for, the list fills each weld's status as weld.status gives it, and `statuses` keeps
/// only welds that stand so; left out, those columns stay empty and nothing is built.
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
