use super::*;
use solidcraft_derive::json;
use solidcraft_doc::weld::{WeldNdt, WeldOtherSide, WeldSection, WeldSettings};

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
        review: None,
        tests: Vec::new(),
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
    let side = json!({
        "weld_type": "fillet", "groove": null, "penetration": null, "size": {"a": 4.0},
        "spans": {"count": 5, "length_mm": 40.0, "pitch_mm": 100.0}, "deposited_length_mm": null
    });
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
        "field_weld": false, "all_around": false, "symbol_look": null, "bead_colour": null, "finishing": null, "symbol_text": null, "three_sides": false, "review": null, "treatment": null,
        "root": null, "back_run_after": null, "root_gap_mm": null, "root_height_mm": null,
    });
    assert_eq!(welds[1], expected);
    // A continuous weld on one side with nothing else entered: every key is there, and null.
    let spot = &welds[0];
    assert_eq!(spot.as_object().unwrap().keys().collect::<Vec<_>>(), expected.as_object().unwrap().keys().collect::<Vec<_>>());
    for key in ["label", "position", "wps", "execution_class", "quality", "ndt", "filler", "tail_text", "joint_length_mm", "deposited_length_mm"] {
        assert!(spot[key].is_null(), "{key}: {spot}");
    }
    for key in ["passes", "layer_count", "pass_total", "status", "status_reason", "root", "back_run_after", "root_gap_mm", "root_height_mm"] {
        assert!(spot[key].is_null(), "{key}: {spot}");
    }
    assert_eq!(
        spot["sides"],
        json!([{"side": "arrow", "weld_type": "spot", "groove": null, "penetration": null, "size": {"d": 5.0}, "spans": null, "deposited_length_mm": null}])
    );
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
                  ndt_pt_percent,ndt_mt_percent,ndt_ut_percent,ndt_rt_percent,ndt_note,filler,tail_text,status,status_reason,size_h2_mm,size_o_mm,\
                  side_weld_type,\
                  density_kg_m3,mass_kg,symbol_standard,field_weld,all_around,symbol_colour,symbol_line_width_pt,symbol_font,\
                  symbol_font_size_pt,bead_colour,finishing,three_sides";
    let rows = records(text);
    // (the groove and root columns stand after all others, keeping every earlier column's position)
    let others = rows[0].len() - 6;
    assert_eq!(rows[0][others..], ["groove", "penetration", "root", "back_run_after", "root_gap_mm", "root_height_mm"]);
    assert_eq!(
        rows[0][..others],
        header
            .split(',')
            .chain(["spots_or_studs", "symbol_text", "run_sizes_mm", "review", "root_insert", "preheat", "pwht", "low_hydrogen"])
            .collect::<Vec<_>>()
    );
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

/// A weld to GOST 2.312-72 has no symbol until the joint standard's number and the weld's code are given: the reply and the
/// status say which is not, and the list has no text. With both the list gives the text the symbol is drawn with, on
/// each row of the CSV.
#[test]
fn a_gost_weld_names_the_text_it_lacks_and_lists_the_text_of_its_symbol() {
    let mut s = Session::default();
    let gost = serde_json::json!({"symbol_standard":"gost_2_312_72","size":{"z":5},"joint_standard":"5264-80"});
    let p = crate::tests::tee_weld(&mut s, 0, gost);
    let made = s.execute("weld.create", &p).unwrap();
    let missing = "Symbol standard: GOST 2.312-72 has no symbol for this weld: the weld code is not given.";
    assert!(made["notes"].as_array().unwrap().contains(&json!(missing)), "{made}");
    let id = made["id"].as_u64().unwrap();
    let status = s.execute("weld.status", &serde_json::json!({"id": id})).unwrap();
    assert!(status["welds"][0]["notices"].as_array().unwrap().contains(&json!(missing)), "{status}");
    let listed = |s: &mut Session, p: Value| -> Value { serde_json::from_str(run(s, p)["text"].as_str().unwrap()).unwrap() };
    assert!(listed(&mut s, json!({}))["welds"][0]["symbol_text"].is_null());

    let mut p = p;
    (p["replace"], p["weld_code"]) = (id.into(), "Т1".into());
    let made = s.execute("weld.create", &p).unwrap();
    assert!(!made.to_string().contains("has no symbol"), "{made}");
    assert_eq!(listed(&mut s, json!({}))["welds"][0]["symbol_text"], json!("ГОСТ 5264-80-Т1-◺5"));
    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let column = rows[0].iter().position(|name| name == "symbol_text").unwrap();
    assert_eq!(rows[1][column], "ГОСТ 5264-80-Т1-◺5");
}

/// W39's treatment in both lists: what the weld holds, and nothing for what it does not.
#[test]
fn the_treatment_is_listed() {
    let mut s = Session::default();
    let treatment = solidcraft_doc::weld::WeldTreatment { preheat: Some("min 100 °C".into()), pwht: None, low_hydrogen: true };
    weld(&mut s, 1, 1, WeldSettings { treatment: Some(treatment), ..WeldSettings::default() });
    weld(&mut s, 2, 2, WeldSettings::default());
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    assert_eq!(list["welds"][0]["treatment"], json!({"preheat": "min 100 °C", "pwht": null, "low_hydrogen": true}));
    assert!(list["welds"][1]["treatment"].is_null());
    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let at = |name: &str| rows[0].iter().position(|heading| heading == name).unwrap();
    let treatment = |row: &[String]| [row[at("preheat")].clone(), row[at("pwht")].clone(), row[at("low_hydrogen")].clone()];
    assert_eq!(
        [treatment(&rows[0]), treatment(&rows[1]), treatment(&rows[2])],
        [["preheat", "pwht", "low_hydrogen"], ["min 100 °C", "", "true"], ["", "", ""]]
    );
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

/// W57, W71: the inspection sheet has one row a weld, a weld on both sides and one with nothing planned
/// too. The web is 60 x 32 x 8 and the base 60 x 40 x 8: each 8 thick. The base has no material given, so
/// none is listed; the fields of the test's record are there, and empty.
#[test]
fn the_inspection_sheet_has_a_row_a_weld_and_an_empty_test_record_w57() {
    let (mut s, line) = overhanging_web();
    s.execute("material.assign", &json!({"bodies": ["Web"], "material": "Aluminum"})).unwrap();
    let fillet = serde_json::json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":true,"face":"flat","both_sides":true,"process":"135","quality":"ISO 5817-C",
        "ndt":{"methods":{"VT":100,"MT":10}},"picks":{"line":line}});
    s.execute("weld.create", &fillet).unwrap();
    weld(&mut s, 99, 7, spot());
    let before = s.doc.clone();
    let reply = run(&mut s, json!({"report": "inspection"}));
    let sheet: Value = serde_json::from_str(reply["text"].as_str().unwrap()).unwrap();
    assert_eq!((&sheet["format"], &sheet["version"], &reply["welds"]), (&json!("solidcraft.weld_inspection"), &json!(1), &json!(2)));
    assert_eq!(sheet["design"], json!(s.doc.name));
    let (joint, bare) = (&sheet["welds"][0], &sheet["welds"][1]);
    let planned = [&joint["quality"], &joint["process"], &joint["ndt"]["methods"]];
    assert_eq!(planned, [&json!("ISO 5817-C"), &json!("135"), &json!({"MT": 10.0, "VT": 100.0})]);
    let qa: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    assert_eq!([&joint["sides"], &bare["sides"]], [&qa["welds"][0]["sides"], &qa["welds"][1]["sides"]], "the QA list's sizes");
    let parts = joint["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 2, "{joint}");
    assert!(parts.contains(&json!({"name": "Web", "material": "Aluminum", "thickness_mm": 8.0})), "{joint}");
    assert!(parts.contains(&json!({"name": "Base", "material": null, "thickness_mm": 8.0})), "{joint}");
    assert_eq!((&bare["number"], &bare["quality"], &bare["ndt"], &bare["parts"]), (&json!(7), &Value::Null, &Value::Null, &json!([])));
    for weld in [joint, bare] {
        let record = weld["test_record"].as_object().unwrap();
        assert!(record.len() == 10 && record.values().all(Value::is_null), "{weld}");
    }

    let reply = run(&mut s, json!({"report": "inspection", "format": "csv"}));
    assert_eq!((&reply["welds"], &reply["rows"]), (&json!(2), &json!(2)), "one row a weld, not a side");
    let rows = records(reply["text"].as_str().unwrap());
    let header = "design,id,number,label,weld_type,other_side_weld_type,arrow_side_size,other_side_size,quality,execution_class,ndt_vt_percent,\
                  ndt_pt_percent,ndt_mt_percent,ndt_ut_percent,ndt_rt_percent,ndt_note,position,wps,status,status_reason,process,parts,material,\
                  thickness_mm,component_manufacturer,testing_body,joint_type,imperfections,imperfection_location,extent_tested,test_devices,\
                  result,tester,test_date";
    assert_eq!(rows[0], header.split(',').collect::<Vec<_>>());
    let named = |row: &[String]| -> BTreeMap<String, String> { rows[0].iter().cloned().zip(row.iter().cloned()).collect() };
    let (joint, bare) = (named(&rows[1]), named(&rows[2]));
    let sizes = [&joint["arrow_side_size"], &joint["other_side_size"], &bare["arrow_side_size"], &bare["other_side_size"]];
    assert_eq!(sizes, ["z 5.0", "z 5.0", "d 5.0", ""]);
    assert_eq!((joint["ndt_mt_percent"].as_str(), joint["thickness_mm"].as_str(), joint["tester"].as_str()), ("10.0", "8.0;8.0", ""));
    assert_eq!((bare["weld_type"].as_str(), bare["parts"].as_str(), bare["material"].as_str(), bare["quality"].as_str()), ("spot", "", "", ""));
    assert_eq!((joint["design"].as_str(), bare["design"].as_str()), (s.doc.name.as_str(), s.doc.name.as_str()));
    assert_eq!(s.doc, before, "nothing saved");
    assert!(s.execute(CMD, &json!({"report": "bom"})).is_err());
    // a suppressed weld says so without `with_status`; the other one's status was not asked for
    s.doc_mut().welds.last_mut().unwrap().suppressed = true;
    let reply = run(&mut s, json!({"report": "inspection"}));
    let sheet: Value = serde_json::from_str(reply["text"].as_str().unwrap()).unwrap();
    assert_eq!((&sheet["welds"][0]["status"], &sheet["welds"][1]["status"]), (&Value::Null, &json!("suppressed")));
}

/// W57 with W834: a side with runs of two sizes gives both on the sheet, not the smallest alone.
#[test]
fn the_inspection_sheet_gives_each_size_of_a_side_w57() {
    let size = |a: f64| BTreeMap::from([("a".to_owned(), a)]);
    let run = |a, long| RunSize { size: size(a), deposited_length_mm: Some(long) };
    let side = Side {
        side: "arrow",
        weld_type: "fillet".to_owned(),
        groove: None,
        penetration: None,
        size: size(1.4),
        spans: None,
        deposited_length_mm: Some(204.0),
        passes: None,
        runs: Some(vec![run(1.4, 104.0), run(3.0, 100.0)]),
    };
    assert_eq!(reports::size(&[side], "arrow"), "a 1.4;(a1.4 104;a3 100)");
}

/// W57: the filler list, one row a process and filler. The fillet of legs 5 on both sides of the joint of
/// 40 lays 80, 1000 mm³, 0.00785 kg at 7850 kg/m³. The second of that filler does not build and has no
/// density: it is counted as missing in both sums, which stay as they are. The spot weld has neither, so its
/// sums are not known, never 0. The suppressed weld lays nothing and is left out.
#[test]
fn the_filler_list_adds_up_what_is_known_w57() {
    let (mut s, line) = overhanging_web();
    let fillet = serde_json::json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":true,"face":"flat","both_sides":true,"density":7850,
        "process":"135","filler":"ISO 14341-A G 3Si1","picks":{"line":line}});
    let built = s.execute("weld.create", &fillet).unwrap()["id"].as_u64().unwrap();
    weld(&mut s, 112, 12, two_sided());
    weld(&mut s, 113, 13, spot());
    weld(&mut s, 114, 14, two_sided());
    s.doc_mut().welds.last_mut().unwrap().suppressed = true;
    let reply = run(&mut s, json!({"report": "filler"}));
    let list: Value = serde_json::from_str(reply["text"].as_str().unwrap()).unwrap();
    assert_eq!((&list["format"], &reply["welds"]), (&json!("solidcraft.weld_filler"), &json!(3)));
    let fillers = list["fillers"].as_array().unwrap();
    assert_eq!(fillers.len(), 2, "{list}");
    let (wire, none) = (&fillers[0], &fillers[1]);
    assert_eq!((&wire["filler"], &wire["ids"], &wire["weld_count"]), (&json!("ISO 14341-A G 3Si1"), &json!([built, 112]), &json!(2)));
    assert_eq!(wire["numbers"], json!([s.doc.welds[0].number, 12]));
    assert!(near(&wire["deposited_length_mm"], 80.0) && near(&wire["mass_kg"], 0.00785), "{wire}");
    assert_eq!((&wire["welds_without_length"], &wire["welds_without_mass"]), (&json!(1), &json!(1)));
    assert_eq!(
        (&none["process"], &none["filler"], &none["deposited_length_mm"], &none["mass_kg"]),
        (&json!("21"), &Value::Null, &Value::Null, &Value::Null)
    );
    let reply = run(&mut s, json!({"report": "filler", "format": "csv"}));
    assert_eq!(reply["rows"], json!(2));
    let rows = records(reply["text"].as_str().unwrap());
    let header = "process,filler,ids,numbers,weld_count,deposited_length_mm,welds_without_length,mass_kg,welds_without_mass";
    assert_eq!(rows[0], header.split(',').collect::<Vec<_>>());
    assert_eq!(rows[2], ["21", "", "113", "13", "1", "", "1", "", "1"]);
}

/// W56: the weld table, one row a weld and in JSON the totals. The fillet of the filler list: 80 long, 0.00785 kg. The second
/// one does not build and the spot has no density: named as without mass, their sums never 0. The parts are weighed as in the
/// bill of materials and the weld metal added to them; a list of one weld says nothing of the parts.
#[test]
fn the_weld_table_adds_the_weld_metal_to_the_parts_w56() {
    let (mut s, line) = overhanging_web();
    let fillet = serde_json::json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":true,"face":"flat","both_sides":true,"density":7850,
        "process":"135","filler":"ISO 14341-A G 3Si1","picks":{"line":line}});
    let built = s.execute("weld.create", &fillet).unwrap()["id"].as_u64().unwrap();
    let first = s.doc.welds[0].number;
    weld(&mut s, 112, 12, two_sided());
    weld(&mut s, 113, 13, spot());
    weld(&mut s, 114, 14, two_sided());
    s.doc_mut().welds.last_mut().unwrap().suppressed = true;
    let list = |s: &mut Session, p: Value| -> Value { serde_json::from_str(run(s, p)["text"].as_str().unwrap()).unwrap() };
    let table = list(&mut s, json!({"report": "table"}));
    assert_eq!(table["format"], "solidcraft.weld_table");
    let listed: Vec<u64> = table["welds"].as_array().unwrap().iter().filter_map(|weld| weld["number"].as_u64()).collect();
    assert_eq!(listed, [u64::from(first), 12, 13]);
    let types = table["types"].as_array().unwrap();
    assert_eq!(types.len(), 2, "{table}");
    assert_eq!((&types[0]["weld_type"], &types[0]["numbers"]), (&json!("fillet"), &json!([first, 12])));
    assert!(near(&types[0]["deposited_length_mm"], 80.0) && near(&types[0]["mass_kg"], 0.00785), "{table}");
    assert_eq!((&types[0]["welds_without_length"], &types[1]["mass_kg"]), (&json!(1), &Value::Null));
    assert_eq!(table["fillers"].as_array().map(Vec::len), Some(2));
    let grams = |s: &mut Session| s.execute("assembly.bom", &json!({"mass": true})).unwrap()["total_mass_g"].as_f64().unwrap();
    let (parts, weight) = (grams(&mut s) / 1000.0, &table["weight"]);
    assert!(near(&weight["parts_kg"], parts) && near(&weight["weld_metal_kg"], 0.00785) && near(&weight["total_kg"], parts + 0.00785), "{weight}");
    assert_eq!((&weight["welds_in_parts"], &weight["welds_without_mass"]), (&json!([]), &json!([12, 13])));
    let one = list(&mut s, json!({"report": "table", "ids": [built]}));
    assert!(near(&one["weight"]["weld_metal_kg"], 0.00785), "{one}");
    assert_eq!((&one["weight"]["parts_kg"], &one["weight"]["total_kg"]), (&Value::Null, &Value::Null));

    let reply = run(&mut s, json!({"report": "table", "format": "csv"}));
    assert_eq!(reply["rows"], json!(3));
    let rows = records(reply["text"].as_str().unwrap());
    let row: BTreeMap<&str, &str> = rows[0].iter().map(String::as_str).zip(rows[3].iter().map(String::as_str)).collect();
    let got = ["number", "weld_type", "arrow_side_size", "other_side_size", "process", "mass_kg", "counted_in_parts"].map(|column| row[column]);
    assert_eq!(got, ["13", "spot", "d 5.0", "", "21", "", "false"]);
}

/// W56: a weld converted to bodies is weighed with the parts: its metal is not added a second time.
#[test]
fn a_converted_weld_is_weighed_once_w56() {
    let (mut s, line) = overhanging_web();
    let fillet = serde_json::json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":true,"face":"flat","density":7850,"picks":{"line":line}});
    let id = s.execute("weld.create", &fillet).unwrap()["id"].as_u64().unwrap();
    let weight = |s: &mut Session| -> Value {
        let table: Value = serde_json::from_str(run(s, json!({"report": "table"}))["text"].as_str().unwrap()).unwrap();
        table["weight"].clone()
    };
    let before = weight(&mut s);
    s.execute("weld.to_bodies", &json!({"ids": [id]})).unwrap();
    let after = weight(&mut s);
    assert_eq!((&after["welds_in_parts"], &after["weld_metal_kg"]), (&json!([s.doc.welds[0].number]), &Value::Null), "{after}");
    assert!(after["parts_kg"].as_f64() > before["parts_kg"].as_f64(), "{before} {after}");
    assert_eq!(after["total_kg"], after["parts_kg"]);
}

/// W56: the bill of materials says nothing of welds unless asked. Then its part rows are the same, and beside them stand
/// the weld, 80 long (as above), and three masses in grams: the parts', the weld metal's 7.85 and both together. A CSV
/// has the welds in a second file.
#[test]
fn the_bill_of_materials_lists_the_welds_when_asked_w56() {
    let (mut s, line) = overhanging_web();
    let fillet = serde_json::json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":true,"face":"flat","both_sides":true,"density":7850,
        "picks":{"line":line}});
    s.execute("weld.create", &fillet).unwrap();
    let file = std::env::temp_dir().join(format!("solidcraft-bom-welds-{}.csv", std::process::id()));
    let beside = file.with_file_name(format!("solidcraft-bom-welds-{}-welds.csv", std::process::id()));
    let plain = s.execute("assembly.bom", &json!({"mass": true})).unwrap();
    assert!(plain.get("welds").is_none());
    let asked = json!({"mass": true, "welds": true, "path": file.to_string_lossy()});
    let bom = s.execute("assembly.bom", &asked).unwrap();
    assert_eq!((&bom["rows"], &bom["total_mass_g"]), (&plain["rows"], &plain["total_mass_g"]));
    let (welds, parts) = (&bom["welds"], plain["total_mass_g"].as_f64().unwrap());
    assert_eq!(welds["rows"].as_array().map(Vec::len), Some(1));
    assert!(near(&welds["rows"][0]["deposited_length_mm"], 80.0) && near(&welds["rows"][0]["sizes"][0]["z"], 5.0), "{welds}");
    assert!(near(&welds["parts_mass_g"], parts) && near(&welds["weld_mass_g"], 7.85) && near(&welds["total_mass_g"], parts + 7.85), "{welds}");
    assert_eq!(bom["welds_path"].as_str(), Some(&*beside.to_string_lossy()));
    let (of_parts, of_welds) = (std::fs::read_to_string(&file).unwrap(), std::fs::read_to_string(&beside).unwrap());
    let _ = (std::fs::remove_file(&file), std::fs::remove_file(&beside));
    assert!(!of_parts.contains("fillet") && records(&of_welds)[1][2] == "fillet", "{of_welds}");
}

/// H83: a design with that weld (7.85 g) linked and placed twice: its weld is listed under the design's own welds, of which there
/// are none, and weighs 15.7 g; so in the second file. With its file gone the list says so and the parts stand as they were.
#[test]
fn the_welds_of_a_linked_design_are_in_the_bill_of_materials_h83() {
    let dir = std::env::temp_dir().join(format!("solidcraft-bom-linked-welds-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (source, file) = (dir.join("frame.sc"), dir.join("list.csv"));
    let (mut frame, line) = overhanging_web();
    let fillet = serde_json::json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":true,"face":"flat","both_sides":true,"density":7850,
        "picks":{"line":line}});
    frame.execute("weld.create", &fillet).unwrap();
    frame.execute("file.save", &json!({"path": source.to_string_lossy()})).unwrap();
    let mut s = Session::default();
    let link = s.execute("component.insert_design", &json!({"path": source.to_string_lossy(), "name": "Frame"})).unwrap();
    s.execute("occurrence.copy", &json!({"component": link["component"], "translate": [200, 0, 0]})).unwrap();
    let asked = json!({"mass": true, "welds": true, "path": file.to_string_lossy()});
    // (the second time from what is kept)
    for _ in 0..2 {
        let bom = s.execute("assembly.bom", &asked).unwrap();
        let (welds, parts) = (&bom["welds"], bom["total_mass_g"].as_f64().unwrap());
        let part = &welds["linked"][0];
        assert_eq!((&welds["rows"], &part["design"], &part["quantity"]), (&json!([]), &json!("Frame"), &json!(2)), "{welds}");
        assert!(near(&part["rows"][0]["deposited_length_mm"], 80.0) && near(&part["weld_mass_g"], 7.85), "{welds}");
        assert!(near(&welds["weld_mass_g"], 15.7) && near(&welds["total_mass_g"], parts + 15.7), "{welds}");
        let text = std::fs::read_to_string(bom["welds_path"].as_str().unwrap()).unwrap();
        let rows = records(&text);
        assert_eq!((rows.len(), rows[1][2].as_str()), (2, "fillet"), "{text}");
        assert_eq!(rows[1].iter().rev().take(2).map(|field| field.as_str()).collect::<Vec<_>>(), ["2", "Frame"], "{text}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
    let bom = s.execute("assembly.bom", &json!({"welds": true})).unwrap();
    let welds = &bom["welds"];
    assert!(welds.get("linked").is_none() && welds["linked_unread"][0].as_str().is_some_and(|why| why.starts_with("Frame: ")), "{welds}");
    assert!(welds["weld_mass_g"].is_null(), "{welds}");
}

/// W71: one lot a WPS. The fillet on both sides of the joint of 40 is 80 long: MT 10 % is 8, VT 100 % is 80. The second
/// weld of that WPS is not built: its length is not known, so whether the lot reaches 900 mm is not known either, which it
/// is for the first weld alone. The spot has no WPS, no length and no test; the suppressed weld is left out.
#[test]
fn the_ndt_lots_add_up_what_is_to_be_tested_for_each_wps_w71() {
    let (mut s, line) = overhanging_web();
    s.execute("weld.execution_class", &json!({"class": "EXC3"})).unwrap();
    let fillet = serde_json::json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":true,"face":"flat","both_sides":true,"wps":"WPS-014",
        "ndt":{"methods":{"VT":100,"MT":10}},"picks":{"line":line}});
    let built = s.execute("weld.create", &fillet).unwrap()["id"].as_u64().unwrap();
    weld(&mut s, 112, 12, two_sided());
    weld(&mut s, 113, 13, spot());
    weld(&mut s, 114, 14, two_sided());
    s.doc_mut().welds.last_mut().unwrap().suppressed = true;
    let before = s.doc.clone();
    let reply = run(&mut s, json!({"report": "ndt_lots"}));
    let list: Value = serde_json::from_str(reply["text"].as_str().unwrap()).unwrap();
    assert_eq!((&list["format"], &list["execution_class"]), (&json!("solidcraft.weld_ndt_lots"), &json!("EXC3")));
    let lots = list["lots"].as_array().unwrap();
    assert_eq!(lots.len(), 2, "{list}");
    let (none, lot) = (&lots[0], &lots[1]);
    assert_eq!((&lot["wps"], &lot["ids"], &lot["welds_without_length"]), (&json!("WPS-014"), &json!([built, 112]), &json!(1)));
    assert!(near(&lot["weld_length_mm"], 80.0) && near(&lot["to_test_mm"]["MT"], 8.0) && near(&lot["to_test_mm"]["VT"], 80.0), "{lot}");
    assert_eq!(lot["numbers"], json!([s.doc.welds[0].number, 12]));
    assert_eq!((&lot["shorter_than_900_mm"], &lot["welds_without_ndt"]), (&Value::Null, &json!(0)));
    let bare = [&none["wps"], &none["weld_length_mm"], &none["shorter_than_900_mm"], &none["to_test_mm"], &none["welds_without_ndt"]];
    assert_eq!(bare, [&Value::Null, &Value::Null, &Value::Null, &json!({}), &json!(1)]);

    let reply = run(&mut s, json!({"report": "ndt_lots", "format": "csv", "ids": [built]}));
    let rows = records(reply["text"].as_str().unwrap());
    let header = "wps,execution_class,ids,numbers,weld_count,weld_length_mm,welds_without_length,shorter_than_900_mm,welds_without_ndt,\
                  vt_to_test_mm,pt_to_test_mm,mt_to_test_mm,ut_to_test_mm,rt_to_test_mm";
    assert_eq!(rows[0], header.split(',').collect::<Vec<_>>());
    assert_eq!((rows.len(), rows[1][1].as_str(), rows[1][7].as_str(), rows[1][10].as_str()), (2, "EXC3", "true", ""));
    assert_eq!(s.doc, before, "nothing saved");
}

/// W71: a groove welded 600 long from both sides is 600 to test; with a fillet of 600 behind it 1200, as are two fillets.
#[test]
fn a_groove_welded_from_both_sides_is_one_length_to_test_w71() {
    let side = |weld_type: &str, length| Side {
        side: "arrow",
        weld_type: weld_type.to_owned(),
        groove: None,
        penetration: None,
        size: BTreeMap::new(),
        spans: None,
        deposited_length_mm: length,
        passes: None,
        runs: None,
    };
    let both = |weld_type: &str, other: Option<&str>, length| {
        reports::test_length(&[side(weld_type, Some(600.0)), side(other.unwrap_or(weld_type), length)])
    };
    assert_eq!(both("butt", None, Some(600.0)), Some(600.0));
    assert_eq!(both("butt", Some("fillet"), Some(600.0)), Some(1200.0));
    assert_eq!(both("fillet", None, Some(600.0)), Some(1200.0));
    assert_eq!(both("fillet", None, None), None);
}

/// W54: the list of a weldment drawn as a component. Post is in Frame, which is in Cart; Loose is in the design itself.
/// W1 is on Post, W2 on Loose, W3 on both: Cart and Frame each list W1 and W3, the design all three.
#[test]
fn the_list_is_narrowed_to_the_welds_of_a_component_w54() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"corner":[50,0,0],"operation":"new","body_name":"Loose"})).unwrap();
    s.execute("component.create", &json!({"name":"Cart","activate":false})).unwrap();
    s.execute("component.create", &json!({"name":"Frame","parent":"Cart"})).unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"operation":"new","body_name":"Post"})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    let world = s.world_state().unwrap();
    let named = |is: &str| world.bodies.iter().find(|b| b.name.starts_with(is)).unwrap().name.clone();
    let (post, loose) = (named("Post"), named("Loose"));
    for (number, on) in [(1, vec![&post]), (2, vec![&loose]), (3, vec![&post, &loose])] {
        let picks: Vec<_> = on.into_iter().map(|body| serde_json::json!({"body":body,"face":[0,0,0],"index":0})).collect();
        let picks = serde_json::from_value(serde_json::json!({ "line": picks })).unwrap();
        let settings =
            WeldSettings { weld_type: "fillet".into(), size: [("a".to_string(), 3.)].into_iter().collect(), picks, ..WeldSettings::default() };
        weld(&mut s, 10 + u64::from(number), number, settings);
    }
    let frame = s.doc.components.iter().find(|c| c.name == "Frame").unwrap().id.to_string();
    for (component, want) in [("Cart", vec![1, 3]), ("Frame", vec![1, 3]), (&*frame, vec![1, 3]), ("root", vec![1, 2, 3])] {
        let list = run(&mut s, serde_json::json!({ "components": [component] }));
        let list: Value = serde_json::from_str(list["text"].as_str().unwrap()).unwrap();
        let numbers: Vec<_> = list["welds"].as_array().unwrap().iter().map(|weld| weld["number"].as_u64().unwrap()).collect();
        assert_eq!(numbers, want, "{component}");
    }
    assert!(refused(&mut s, json!({"components": ["Nope"]})).contains("no component `Nope`"));
    let names: Vec<String> = s.welded_components().into_iter().map(|(_, name)| name).collect();
    assert_eq!(names, ["Cart", "Frame"]);
    for (component, _) in s.welded_components() {
        assert_eq!(s.welds_in_component(component).into_iter().collect::<Vec<_>>(), [11, 13]);
    }
}

/// H35: of two welds one is on Post, in Cart, the other on a body deleted since. Cart lists the first and names the second;
/// the whole design lists both and warns of nothing.
#[test]
fn a_weld_whose_part_is_gone_is_named_beside_a_component_s_list_h35() {
    let mut s = Session::default();
    s.execute("component.create", &json!({"name":"Cart"})).unwrap();
    s.execute("solid.box", &json!({"length":10,"width":10,"height":10,"operation":"new","body_name":"Post"})).unwrap();
    s.execute("component.activate", &json!({"component":0})).unwrap();
    let world = s.world_state().unwrap();
    let post = world.bodies.iter().find(|b| b.name.starts_with("Post")).unwrap().name.clone();
    for (number, body) in [(1, post.as_str()), (2, "Gone")] {
        let picks = serde_json::from_value(serde_json::json!({"line":[{"body":body,"face":[0,0,0],"index":0}]})).unwrap();
        let settings =
            WeldSettings { weld_type: "fillet".into(), size: [("a".to_string(), 3.)].into_iter().collect(), picks, ..WeldSettings::default() };
        weld(&mut s, 10 + u64::from(number), number, settings);
    }
    let cart = run(&mut s, json!({"components": ["Cart"]}));
    let told = cart["param_warnings"][0].as_str().unwrap_or_default();
    assert!(cart["welds"] == 1 && told.ends_with("in no component's list: W2"), "{cart}");
    let all = run(&mut s, json!({"components": ["root"]}));
    assert!(all["welds"] == 2 && all["param_warnings"].is_null(), "{all}");
}

/// H35: the fillet with a penetration of 5 of W101 above, suppressed and then made a body: listed as such, over 40 a side. Its
/// mass is still that of the metal laid (1000 mm³, 0.00785 kg), and none while it is suppressed.
#[test]
fn a_suppressed_or_converted_weld_with_penetration_keeps_its_mass_and_lengths_h35() {
    let (mut s, line) = overhanging_web();
    let weld = serde_json::json!({"weld_type":"fillet","size":{"z":5,"s":5},"size_by_leg":true,"face":"flat","both_sides":true,"density":7850,
        "picks":{"line":line}});
    s.execute("weld.create", &weld).unwrap();
    for state in ["suppressed", "converted"] {
        s.doc_mut().welds[0].suppressed = state == "suppressed";
        if state == "converted" {
            s.execute("weld.to_bodies", &json!({})).unwrap();
        }
        let list: Value = serde_json::from_str(run(&mut s, json!({"with_status": true}))["text"].as_str().unwrap()).unwrap();
        let weld = &list["welds"][0];
        assert_eq!(weld["status"], state, "{weld}");
        let mass = if state == "suppressed" { weld["mass_kg"].is_null() } else { near(&weld["mass_kg"], 0.00785) };
        assert!(mass && near(&weld["deposited_length_mm"], 80.0), "{state}: {weld}");
    }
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

/// W570: a weld round a tab 20 x 6 in a slot 20.6 x 6.6 in a plate 10 thick, made by command in a design in millimetres
/// and in inches: weld.status says it is built, the beads drawn and the mass listed are the volume worked out by hand,
/// and the symbol gives the depth asked and, round a flush tab, the all-around mark. The gap is 15.96 mm2: 159.6 mm3
/// through, 63.84 4 deep, 101.346 a quarter of an inch deep; under a tab 2 below the top 120 x 2 more, 399.6, and
/// 50.673 an eighth of an inch deep. A flat edge weld 3 wide is (23.3 x 9.3 - 17.3 x 3.3) x 0.2 = 31.92 mm3, one an eighth
/// of an inch wide (23.475 x 9.475 - 17.125 x 3.125) x 0.2 = 33.782. An edge weld's symbol has no number for its width: the one
/// it can have is the thickness s of its weld metal (ISO 2553:2019 5.10, W639).
#[test]
fn a_weld_round_a_tab_is_built_drawn_and_listed_alike_in_both_units_w570() {
    use serde_json::json;
    use solidcraft_feature_weld::symbol_drawing::Size;
    let rows = [
        ("mm", "butt", 10.0, json!({}), 159.6, None),
        ("mm", "butt", 10.0, json!({"size":{"h":1,"s":4},"penetration":"partial"}), 63.84, Some(4.0)),
        ("in", "butt", 10.0, json!({}), 159.6, None),
        ("in", "butt", 10.0, json!({"size":{"h":"1 mm","s":0.25},"penetration":"partial"}), 101.346, Some(6.35)),
        ("in", "butt", 10.0, json!({"size":{"h":"1 mm","s":"4 mm"},"penetration":"partial"}), 63.84, Some(4.0)),
        ("mm", "edge", 10.0, json!({"size":{"w":3}}), 31.92, None),
        ("in", "edge", 10.0, json!({"size":{"w":"1/8"}}), 33.782, None),
        ("mm", "plug", 8.0, json!({}), 399.6, None),
        ("mm", "plug", 8.0, json!({"size":{"s":3}}), 47.88, Some(3.0)),
        ("in", "plug", 8.0, json!({"size":{"s":0.125}}), 50.673, Some(3.175)),
        ("mm", "plug", 14.0, json!({}), 159.6, None),
    ];
    let mut wrong = Vec::new();
    for (units, kind, top, asked, want, size) in rows {
        let what = format!("{kind}, {units}, the tab up to {top}, {asked}");
        let mut s = Session::default();
        for (name, lo, hi, how) in [
            ("Plate", [-50.0, -40.0, 0.0], [50.0, 40.0, 10.0], json!({"operation":"new","body_name":"Plate"})),
            ("Slot", [-10.3, -3.3, -1.0], [10.3, 3.3, 11.0], json!({"operation":"cut","targets":["Plate"]})),
            ("Tab", [-10.0, -3.0, -20.0], [10.0, 3.0, top], json!({"operation":"new","body_name":"Tab"})),
        ] {
            let mut p = json!({"name":name,"corner":lo,"length":hi[0] - lo[0],"width":hi[1] - lo[1],"height":hi[2] - lo[2]});
            p.as_object_mut().unwrap().extend(how.as_object().unwrap().clone());
            s.execute("solid.box", &p).unwrap();
        }
        if units == "in" {
            s.execute("document.units", &json!({"units":"in"})).unwrap();
        }
        let world = s.world_state().unwrap();
        let pick = |name: &str, p: [f64; 3]| {
            let (_, index) = world.body(name).unwrap().body.nearest_face(p.into()).unwrap();
            json!({"body":name,"index":index,"face":p})
        };
        let group = match kind {
            "butt" => "groove",
            "edge" => "line",
            _ => "hole",
        };
        // (a proud tab's top is another weld's: its slot by the wall)
        let picks = if top > 10.0 {
            json!([pick("Plate", [4.0, 3.3, 5.0])])
        } else {
            json!([pick("Plate", [30.0, 8.0, 10.0]), pick("Tab", [4.0, 1.0, top])])
        };
        let mut weld = json!({"weld_type":kind,"face":"flat","density":7850,"picks":{group:picks}});
        weld.as_object_mut().unwrap().extend(asked.as_object().unwrap().clone());
        if let Err(why) = s.execute("weld.create", &weld) {
            wrong.push(format!("{what}: refused: {why}"));
            continue;
        }
        let status = s.execute("weld.status", &json!({})).unwrap();
        let drawn: f64 = s.weld_beads().iter().map(|bead| bead.body.volume_at(1e-9).unwrap()).sum();
        let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
        let listed = &list["welds"][0];
        let symbol = s.doc.welds[0].symbol.clone().unwrap();
        let shown = symbol.arrow_side.as_ref().and_then(|side| side.size);
        let depth = match shown {
            Some(Size::ButtPenetration(v) | Size::Nominal(v)) => Some(v),
            _ => None,
        };
        let round = kind != "plug";
        for (holds, told) in [
            (status["welds"][0]["status"] == "built", format!("status {status}")),
            ((drawn - want).abs() < 1e-3, format!("{drawn} mm3 drawn, not {want}")),
            (near(&listed["mass_kg"], want * 1e-9 * 7850.0), format!("{want} mm3 listed as {}", listed["mass_kg"])),
            (listed["all_around"] == json!(round) && symbol.all_round == round, format!("all around: {listed}, {symbol:?}")),
            (
                shown.is_some() == size.is_some() && depth.zip(size).is_none_or(|(a, b): (f64, f64)| (a - b).abs() < 1e-9),
                format!("the symbol's size {shown:?}, not {size:?}"),
            ),
        ] {
            if !holds {
                wrong.push(format!("{what}: {told}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// W883: a fillet by command round a rod's foot (its rim), or on a bar's four foot edges, is all around with no
/// `all_around` given, and its symbol has the circle; with `false` given it has none, nor on one foot edge alone.
#[test]
fn a_closed_chain_by_command_is_all_around_by_itself_w883() {
    let mut wrong = Vec::new();
    let sides = [[0.0, -20.0, 0.0], [20.0, 0.0, 0.0], [0.0, 20.0, 0.0], [-20.0, 0.0, 0.0]];
    for (what, round, places, given, want) in [
        ("a rod", true, &[[20.0, 0.0, 0.0]][..], Value::Null, true),
        ("a rod, kept off", true, &[[20.0, 0.0, 0.0]][..], json!(false), false),
        ("a bar's four edges", false, &sides[..], Value::Null, true),
        ("a bar's one edge", false, &sides[..1], Value::Null, false),
    ] {
        let mut s = Session::default();
        let plate = json!({"name":"Plate","corner":[-60,-60,-10],"length":120,"width":120,"height":10,"operation":"new","body_name":"Plate"});
        s.execute("solid.box", &plate).unwrap();
        if round {
            let rod = json!({"name":"Post","base":[0,0,0],"radius":20,"height":50,"operation":"new","body_name":"Post"});
            s.execute("solid.cylinder", &rod).unwrap();
        } else {
            let bar = json!({"name":"Post","corner":[-20,-20,0],"length":40,"width":40,"height":50,"operation":"new","body_name":"Post"});
            s.execute("solid.box", &bar).unwrap();
        }
        let world = s.world_state().unwrap();
        let post = &world.body("Post").unwrap().body;
        let line: Vec<Value> =
            places.iter().map(|&p: &[f64; 3]| json!({"body":"Post","index":post.nearest_edge(p.into(), 0.1).unwrap().unwrap().0,"edge":p})).collect();
        let mut weld = json!({"weld_type":"fillet","face":"flat","size":{"a":3},"picks":{"line":line}});
        if !given.is_null() {
            weld["all_around"] = given;
        }
        if let Err(why) = s.execute("weld.create", &weld) {
            wrong.push(format!("{what}: refused: {why}"));
            continue;
        }
        let made = &s.doc.welds[0];
        let circle = made.symbol.as_ref().map(|symbol| symbol.all_round);
        if (made.settings.all_around, circle) != (want, Some(want)) {
            wrong.push(format!("{what}: all around {}, circle {circle:?}, not {want}", made.settings.all_around));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// W979p: Weld Like This from a fillet on one edge of a bar, which is open, to a rod's foot is all around, with the circle; to
/// another bar's one edge it is not. From a rod whose mark was taken off, the next rod has none either.
#[test]
fn a_weld_like_another_is_all_around_where_its_own_joint_closes_w979p() {
    let mut s = Session::default();
    let plate = json!({"name":"Plate","corner":[-60,-60,-10],"length":360,"width":120,"height":10,"operation":"new","body_name":"Plate"});
    s.execute("solid.box", &plate).unwrap();
    for (name, x) in [("RodA", 0), ("RodB", 80)] {
        let rod = json!({"name":name,"base":[x,0,0],"radius":20,"height":50,"operation":"new","body_name":name});
        s.execute("solid.cylinder", &rod).unwrap();
    }
    for (name, x) in [("BarA", 140), ("BarB", 220)] {
        let bar = json!({"name":name,"corner":[x,-20,0],"length":40,"width":40,"height":50,"operation":"new","body_name":name});
        s.execute("solid.box", &bar).unwrap();
    }
    let world = s.world_state().unwrap();
    let line = |body: &str, at: [f64; 3]| {
        let index = world.body(body).unwrap().body.nearest_edge(at.into(), 0.1).unwrap().unwrap().0;
        json!({"line":[{"body":body,"index":index,"edge":at}]})
    };
    let (rod_a, rod_b) = (line("RodA", [20.0, 0.0, 0.0]), line("RodB", [100.0, 0.0, 0.0]));
    let (bar_a, bar_b) = (line("BarA", [160.0, -20.0, 0.0]), line("BarB", [240.0, -20.0, 0.0]));
    let made = |s: &Session| {
        let weld = s.doc.welds.last().unwrap();
        (weld.id, weld.settings.all_around, weld.symbol.as_ref().map(|symbol| symbol.all_round))
    };
    s.execute("weld.create", &json!({"weld_type":"fillet","face":"flat","size":{"a":3},"picks":bar_a})).unwrap();
    let (open, around, _) = made(&s);
    assert!(!around, "one edge of a bar");
    s.execute("weld.like", &json!({"id":open,"picks":bar_b})).unwrap();
    assert_eq!((made(&s).1, made(&s).2), (false, Some(false)), "another bar's one edge");
    s.execute("weld.like", &json!({"id":open,"picks":rod_a})).unwrap();
    assert_eq!((made(&s).1, made(&s).2), (true, Some(true)), "a rod's foot");
    s.execute("edit.undo", &json!({})).unwrap();
    let off = json!({"weld_type":"fillet","face":"flat","size":{"a":3},"all_around":false,"picks":rod_a});
    s.execute("weld.create", &off).unwrap();
    let kept_off = made(&s).0;
    s.execute("weld.like", &json!({"id":kept_off,"picks":rod_b})).unwrap();
    assert_eq!((made(&s).1, made(&s).2), (false, Some(false)), "taken off on the rod it copies");
}

/// H129: a stud of 10 picked, its plate clicked beside it at 10 and once more at 60 from it: that place is a stud of the size typed,
/// a weld of its own where that is 8, one weld with the picked one where it is 10. So is a fixed point there.
#[test]
fn a_place_beside_a_picked_stud_of_another_size_is_a_weld_of_its_own_h129() {
    let mut s = Session::default();
    let plate = json!({"name":"Plate","corner":[-60,-20,-8],"length":120,"width":40,"height":8,"operation":"new","body_name":"Plate"});
    s.execute("solid.box", &plate).unwrap();
    s.execute("solid.cylinder", &json!({"name":"A","base":[-40,0,0],"radius":5,"height":20,"operation":"new","body_name":"A"})).unwrap();
    let world = s.world_state().unwrap();
    let side = |body: &str, at: [f64; 3]| {
        let index = world.body(body).unwrap().body.nearest_face(at.into()).unwrap().1;
        json!({"body":body,"index":index,"face":at})
    };
    let (stud, near, far) = (side("A", [-35.0, 0.0, 10.0]), side("Plate", [-30.0, 0.0, 0.0]), side("Plate", [20.0, 0.0, 0.0]));
    let clicked = json!({"ring":[&stud],"area":[&near, &far]});
    let fixed = json!({"ring":[&stud],"area":[&near],"point":[{"point":[20, 0, 0]}]});
    for (picks, typed, sizes) in [(&clicked, 8, vec![8.0, 10.0]), (&clicked, 10, vec![10.0]), (&fixed, 8, vec![8.0, 10.0])] {
        // (with its preview drawn, as in the panel)
        let p = json!({"weld_type":"stud","size":{"d":typed},"picks":picks});
        let (settings, on) = s.weld_preview_plan(&p).unwrap().unwrap();
        s.keep_weld_preview(settings, &on, s.weld_preview(&p).unwrap(), Vec::new().into());
        s.execute("weld.create", &p).unwrap();
        let list = s.execute("weld.export", &json!({})).unwrap();
        let list: Value = serde_json::from_str(list["text"].as_str().unwrap()).unwrap();
        let mut listed: Vec<f64> = list["welds"].as_array().unwrap().iter().filter_map(|w| w["sides"][0]["size"]["d"].as_f64()).collect();
        listed.sort_by(f64::total_cmp);
        assert!(listed.len() == sizes.len() && listed.iter().zip(&sizes).all(|(d, own)| (d - own).abs() < 1e-6), "{typed}: {listed:?}");
        s.execute("edit.undo", &json!({})).unwrap();
    }
}

/// W979x: one weld.create on a stud of 10 and one of 8 makes a weld each, and the list gives each its own size; on two of 10 it
/// makes one.
#[test]
fn studs_of_two_sizes_are_a_weld_each_with_its_own_size_w979x() {
    let mut s = Session::default();
    let plate = json!({"name":"Plate","corner":[-60,-20,-8],"length":120,"width":40,"height":8,"operation":"new","body_name":"Plate"});
    s.execute("solid.box", &plate).unwrap();
    for (name, x, radius) in [("A", -40, 5), ("B", 0, 4), ("C", 40, 5)] {
        let stud = json!({"name":name,"base":[x,0,0],"radius":radius,"height":20,"operation":"new","body_name":name});
        s.execute("solid.cylinder", &stud).unwrap();
    }
    let world = s.world_state().unwrap();
    let side = |body: &str, at: [f64; 3]| {
        let index = world.body(body).unwrap().body.nearest_face(at.into()).unwrap().1;
        json!({"body":body,"index":index,"face":at})
    };
    let (a, b, c) = (side("A", [-35.0, 0.0, 10.0]), side("B", [4.0, 0.0, 10.0]), side("C", [45.0, 0.0, 10.0]));
    for (picks, sizes) in [([&a, &b], vec![10.0, 8.0]), ([&a, &c], vec![10.0])] {
        s.execute("weld.create", &json!({"weld_type":"stud","size":{"d":5},"picks":{"ring":picks}})).unwrap();
        let list = s.execute("weld.export", &json!({})).unwrap();
        let list: Value = serde_json::from_str(list["text"].as_str().unwrap()).unwrap();
        let listed: Vec<f64> = list["welds"].as_array().unwrap().iter().filter_map(|w| w["sides"][0]["size"]["d"].as_f64()).collect();
        assert!(listed.len() == sizes.len() && listed.iter().zip(&sizes).all(|(d, own)| (d - own).abs() < 1e-6), "{listed:?}");
        s.execute("edit.undo", &json!({})).unwrap();
    }
}

/// N7: a fillet along a sketched circle of radius 20, 125.66 round: a From/To of 60 from 100 on runs on over the circle's start and
/// has 60 / 125.66 = 0.4775 of the whole one's metal, as the one of 60 from 10 on. It stopped at the start.
#[test]
fn a_from_to_on_a_sketched_ring_runs_on_over_its_start_n7() {
    let mut s = Session::default();
    let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let circle = s.execute("sketch.circle.center", &json!({"center":[0,0],"radius":20})).unwrap()["curves"][0].clone();
    s.execute("sketch.finish", &json!({})).unwrap();
    let mut metal = |extent: Value| {
        let p = json!({"weld_type":"fillet","face":"flat","size":{"a":3},"extent":extent,"path":{"sketch":sketch,"curves":[circle]}});
        s.execute("weld.create", &p).unwrap();
        let volume: f64 = s.weld_beads().iter().map(|b| b.body.volume_at(1e-6).unwrap()).sum();
        s.execute("edit.undo", &json!({})).unwrap();
        volume
    };
    let whole = metal(Value::Null);
    for from in [10, 100] {
        let share = metal(json!([from, 60])) / whole;
        assert!((share - 0.4775).abs() < 0.005, "from {from}: {share}");
    }
}

/// W979p: a fillet by command along a sketched rectangle, by its four lines or as a contour, is all around with the circle in
/// its symbol; along three of the lines it is not, nor with `false` given. A length of it is on a closed path, with no circle.
/// The same by weld.like. A surfacing layer over the contour has none.
#[test]
fn a_weld_along_a_closed_sketch_path_is_all_around_by_itself_w979p() {
    let mut s = Session::default();
    let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let lines = s.execute("sketch.line", &json!({"points":[[0, 0], [40, 0], [40, 30], [0, 30], [0, 0]]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    let four = lines["curves"].as_array().unwrap().clone();
    assert_eq!(four.len(), 4);
    let along = |curves: &[Value]| json!({"sketch":sketch,"curves":curves});
    let contour = json!({"sketch":sketch,"profiles":[0]});
    let fillet = |path: &Value| json!({"weld_type":"fillet","face":"flat","size":{"z":3},"path":path});
    let with = |mut weld: Value, key: &str, value: Value| {
        weld[key] = value;
        weld
    };
    let mut wrong = Vec::new();
    let mut check = |s: &mut Session, cmd: &str, what: &str, p: Value, want: (bool, bool)| {
        if let Err(why) = s.execute(cmd, &p) {
            wrong.push(format!("{what}: refused: {why}"));
            return;
        }
        let weld = s.doc.welds.last().unwrap();
        let got = (weld.settings.all_around, weld.symbol.as_ref().is_some_and(|symbol| symbol.all_round));
        if got != want {
            wrong.push(format!("{what}: all around and circle {got:?}, not {want:?}"));
        }
    };
    check(&mut s, "weld.create", "three lines", fillet(&along(&four[..3])), (false, false));
    check(&mut s, "weld.create", "off", with(fillet(&contour), "all_around", json!(false)), (false, false));
    let (open, off) = (s.doc.welds[0].id, s.doc.welds[1].id);
    check(&mut s, "weld.create", "four lines", fillet(&along(&four)), (true, true));
    check(&mut s, "weld.create", "the contour", fillet(&contour), (true, true));
    check(&mut s, "weld.create", "a length of it", with(fillet(&contour), "extent", json!([5, 20])), (true, false));
    check(&mut s, "weld.create", "a layer", json!({"weld_type":"surfacing","size":{"t":2},"path":contour}), (false, false));
    check(&mut s, "weld.like", "like the open one", json!({"id":open,"path":contour}), (true, true));
    check(&mut s, "weld.like", "like the one kept off", json!({"id":off,"path":along(&four)}), (false, false));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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

/// W100, W101, W102: a flat fillet of legs 5 on both sides of a web 60 long (y -30 to 30) on a base
/// 40 long (y -20 to 20) has a joint of 40, deposits 40 a side and 80 in all, and at 7850 kg/m³
/// weighs 2 x 12.5 mm² x 40 mm = 1000 mm³ = 1e-6 m³, 0.00785 kg. On one side, a From/To of 20 from 5
/// deposits 20, one from 30 stops at the joint's end after 10. Suppressed, no bead lies there to
/// weigh; the joint stays as long.
/// W62: a web 40 long bevelled 5 x 45° at its +x foot, welded from both sides, is the bevel and a
/// fillet behind the web, each as long as it is laid: the bevel 40, the fillet 30, cut short by a rib
/// 10 wide that stands behind the web at its end. A symbol given with that weld is kept as given (W470).
#[test]
fn a_continuous_fillet_lists_its_lengths_its_mass_and_its_symbol() {
    let (mut s, line) = overhanging_web();
    let weld = serde_json::json!({"weld_type":"fillet","size":{"z":5},"size_by_leg":true,"face":"flat","both_sides":true,"density":7850,
        "field_weld":true,"bead_colour":[0,128,255],"symbol_look":{"font":"monospace","line_width":2},"picks":{"line":line}});
    s.execute("weld.create", &weld).unwrap();
    let listed = |s: &mut Session| -> Value {
        let list: Value = serde_json::from_str(run(s, json!({}))["text"].as_str().unwrap()).unwrap();
        list["welds"][0].clone()
    };

    let weld = listed(&mut s);
    assert!(near(&weld["joint_length_mm"], 40.0) && near(&weld["deposited_length_mm"], 80.0), "{weld}");
    assert!(weld["sides"].as_array().unwrap().iter().all(|side| near(&side["deposited_length_mm"], 40.0)), "{weld}");
    assert!(near(&weld["density_kg_m3"], 7850.0) && near(&weld["mass_kg"], 0.00785), "{weld}");
    assert_eq!((&weld["field_weld"], &weld["all_around"], &weld["bead_colour"]), (&json!(true), &json!(false), &json!([0, 128, 255])));
    assert_eq!(weld["symbol_look"], json!({"font": "monospace", "line_width": 2.0}));
    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let row: BTreeMap<&str, &str> = rows[0].iter().map(String::as_str).zip(rows[2].iter().map(String::as_str)).collect();
    let got = ["side", "field_weld", "all_around", "symbol_colour", "symbol_line_width_pt", "symbol_font", "bead_colour"].map(|column| row[column]);
    assert_eq!(got, ["other", "true", "false", "", "2.0", "monospace", "#0080FF"]);
    assert!((row["mass_kg"].parse::<f64>().unwrap() - 0.00785).abs() < 1e-8, "the weld's, on each row: {row:?}");

    s.doc_mut().welds[0].settings.both_sides = false;
    for (extent, want) in [([5.0, 20.0], 20.0), ([30.0, 20.0], 10.0)] {
        s.doc_mut().welds[0].settings.extent = Some(extent);
        let weld = listed(&mut s);
        // (the kernel ends a stretch cut at a part's end 1e-5 mm inside it: 1e-4 mm allowed, and its mass)
        let within = |value: &Value, want: f64, by: f64| value.as_f64().is_some_and(|v| (v - want).abs() < by);
        let kg_per_mm = 12.5 * 1e-9 * 7850.0;
        assert!(within(&weld["joint_length_mm"], 40.0, 1e-4) && within(&weld["deposited_length_mm"], want, 1e-4), "{extent:?}: {weld}");
        assert!(within(&weld["mass_kg"], want * kg_per_mm, 1e-4 * kg_per_mm), "{extent:?}: {weld}");
    }
    s.doc_mut().welds[0].suppressed = true;
    let weld = listed(&mut s);
    assert!(near(&weld["joint_length_mm"], 40.0) && weld["mass_kg"].is_null(), "{weld}");

    let mut s = Session::default();
    for (name, corner, [length, width, height]) in
        [("Base", [-30, -20, 0], [60, 40, 8]), ("Web", [-4, -20, 8], [8, 40, 32]), ("Rib", [-24, 10, 8], [20, 10, 20])]
    {
        let block = serde_json::json!({"length":length,"width":width,"height":height,"corner":corner,"operation":"new","body_name":name});
        s.execute("solid.box", &block).unwrap();
    }
    s.execute("solid.chamfer", &json!({"body":"Web","edges":[[4, 0, 8]],"distance":5})).unwrap();
    let state = s.model.state();
    let pick = |name: &str, p: [f64; 3]| {
        let (_, index) = state.body(name).unwrap().body.nearest_face(p.into()).unwrap();
        serde_json::json!({"face":p,"body":name,"index":index})
    };
    let groove = [pick("Web", [1.5, 0.0, 10.5]), pick("Base", [15.0, 0.0, 8.0])];
    let weld = serde_json::json!({"weld_type":"butt","both_sides":true,"face":"flat","process":"141","picks":{"groove":groove}});
    s.execute("weld.create", &weld).unwrap();
    let mut own = s.doc.welds[0].symbol.clone().unwrap();
    own.tail = Some("by hand".into());
    let mut with_symbol = weld.clone();
    with_symbol["symbol"] = serde_json::to_value(&own).unwrap();
    s.doc_mut().welds.clear();
    s.execute("weld.create", &with_symbol).unwrap();
    assert!(s.doc.welds[0].settings.other_side.is_some(), "the fillet behind the web");
    assert_eq!(s.doc.welds[0].symbol, Some(own));
    let weld = listed(&mut s);
    let laid = [&weld["sides"][0]["deposited_length_mm"], &weld["sides"][1]["deposited_length_mm"]];
    assert!(near(&weld["joint_length_mm"], 40.0) && near(laid[0], 40.0) && near(laid[1], 30.0), "{weld}");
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
    assert_eq!(
        weld["sides"],
        json!([{"side": "arrow", "weld_type": "fillet", "groove": null, "penetration": null, "size": {"a": 3.0}, "spans": null, "deposited_length_mm": null}])
    );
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

/// B29-U1: an other side of another weld type is listed as that type, in the JSON and in its CSV row.
#[test]
fn the_other_side_s_own_weld_lists_its_own_type_w455() {
    use solidcraft_doc::weld::WeldOtherSide;
    let mut s = Session::default();
    let tacks = WeldOtherSide { weld_type: "tack".into(), size: [("l".to_string(), 5.), ("e".to_string(), 40.)].into(), ..WeldOtherSide::default() };
    weld(&mut s, 7, 1, WeldSettings { both_sides: true, other_side: Some(tacks), ..WeldSettings::default() });
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let sides = &list["welds"][0]["sides"];
    assert_eq!((&sides[0]["weld_type"], &sides[1]["weld_type"], &sides[1]["size"]["l"]), (&json!("fillet"), &json!("tack"), &json!(5.)), "{sides}");
    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let column = rows[0].iter().position(|name| name == "side_weld_type").unwrap();
    assert_eq!((rows[1][column].as_str(), rows[2][column].as_str()), ("fillet", "tack"));
}

/// B29-3: a weld with a weld of its own on the other side lists that side's own size, not the arrow
/// side's twice.
#[test]
fn the_other_side_s_own_weld_lists_its_own_size() {
    use solidcraft_doc::weld::WeldOtherSide;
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
    assert_eq!(listed, [("arrow", "fillet".to_owned(), 5.), ("other", "fillet".to_owned(), 2.5)]);
}

/// W834: a part 50 x 20 x 20 with a tongue 50 x 20 x 2 beside it, an a 3 with a flat face at its two ends, x 0 and x 100,
/// each 20 long. The tongue's end is 2 high, so its legs are 2: a 1.41, listed as 1.4. The row gives the smallest size and
/// both with their lengths, 20 + 20 = 40. The metal is counted once: legs of 3 √2 make 9 mm², legs of 2 make 2 mm²,
/// (9 + 2) x 20 = 220 mm³ at 8000 kg/m³ = 0.00176 kg.
#[test]
fn a_weld_of_two_sizes_lists_both_with_their_lengths_w834() {
    let mut s = Session::default();
    for block in [
        serde_json::json!({"length":200,"width":100,"height":10,"corner":[-50, -50, -10],"operation":"new","body_name":"Plate"}),
        serde_json::json!({"length":50,"width":20,"height":20,"corner":[0, -10, 0],"operation":"new","body_name":"Step"}),
        serde_json::json!({"length":50,"width":20,"height":2,"corner":[50, -10, 0],"operation":"join","targets":["Step"]}),
    ] {
        run_command(&mut s, "solid.box", block);
    }
    let state = s.model.state();
    let pick = |name: &str, p: [f64; 3]| {
        let index = state.body(name).unwrap().body.nearest_face(p.into()).unwrap().1;
        serde_json::json!({"face":p,"body":name,"index":index})
    };
    let line = [pick("Step", [0.0, 0.0, 10.0]), pick("Plate", [-5.0, 0.0, 0.0]), pick("Step", [100.0, 0.0, 1.0]), pick("Plate", [105.0, 0.0, 0.0])];
    run_command(&mut s, "weld.create", serde_json::json!({"weld_type":"fillet","size":{"a":3},"face":"flat","density":8000,"picks":{"line":line}}));
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let weld = &list["welds"][0];
    let side = &weld["sides"][0];
    assert!(near(&side["size"]["a"], 1.4) && near(&weld["deposited_length_mm"], 40.0), "{weld}");
    let runs = side["runs"].as_array().unwrap_or_else(|| panic!("no runs: {weld}"));
    assert!(runs.len() == 2 && near(&runs[0]["size"]["a"], 3.0) && near(&runs[1]["size"]["a"], 1.4), "{weld}");
    assert!(runs.iter().all(|run| near(&run["deposited_length_mm"], 20.0)), "{weld}");
    assert!(weld["mass_kg"].as_f64().is_some_and(|mass| (mass - 0.00176).abs() < 0.01 * 0.00176), "{weld}");
    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let column = rows[0].iter().position(|name| name == "run_sizes_mm").unwrap();
    assert_eq!((rows.len(), rows[1][column].as_str()), (2, "a3 20;a1.4 20"));
    // (weld.status says the same)
    let status = run_command(&mut s, "weld.status", serde_json::json!({}));
    assert!(status["welds"][0]["notices"].to_string().contains("Its runs are drawn with a 3.00 mm and a 1.41 mm."), "{status}");
}

/// W834: a 5 on both sides of two joints, told by hand: the arrow side at half of it on the first joint and whole on the
/// second, the other side whole on the first and at 0.4 of it on the second. Each joint has both its sizes, 2.5 and 5, then
/// 5 and 2; each side lists its own two. An other side all at 0.4 of it is 2 at both joints and lists one size.
#[test]
fn each_side_of_a_weld_of_several_sizes_has_its_own_w834() {
    let s = WeldSettings { both_sides: true, size: [("a".to_string(), 5.)].into_iter().collect(), ..WeldSettings::default() };
    let told = |shares: [f64; 2]| -> WeldNotice {
        let runs = shares.map(|share| (serde_json::from_value(serde_json::json!([{"face":[0, 0, 0],"body":"A","index":0}])).unwrap(), share));
        WeldNotice::RunSizes { runs: runs.to_vec() }
    };
    let least = |share: f64| WeldNotice::SizeReduced { share };
    let near = vec![least(0.5), told([0.5, 1.0])];
    for (far, sizes) in [(vec![least(0.4), told([1.0, 0.4])], [5., 2.]), (vec![least(0.4)], [2., 2.])] {
        let sides = WeldNotice::SideSizes { arrow: near.clone(), other: far.clone() };
        let notices: Vec<WeldNotice> = near.iter().cloned().chain(far).chain([sides]).collect();
        let joints: Vec<(f64, f64)> = s
            .runs_of_sizes(None, &notices)
            .iter()
            .map(|(run, told)| run.as_built(told, 1.0))
            .map(|is| (is.size["a"], is.other_side.as_ref().map_or(is.size["a"], |other| other.size["a"])))
            .collect();
        assert_eq!(joints, [(2.5, sizes[0]), (5., sizes[1])]);
        let [arrow, other] = sizes_of_runs(&s, &[], &BuiltWeld { bodies: Vec::new(), notices }, None);
        assert_eq!(runs_text(arrow.as_ref()), "a2.5;a5");
        assert_eq!(runs_text(other.as_ref()), if sizes[0] == sizes[1] { "" } else { "a5;a2" });
    }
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
    use solidcraft_doc::weld::WeldOtherSide;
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

/// The JSON's sides and the CSV's rows of the list of `s`, each side's type, sizes and length: the CSV's to 0.01 mm, as it
/// is written there. The JSON's is a sum of stretches of the joint, returned to 1e-6 mm (three stretches of 40 can add up to
/// 119.99999999999999).
fn sides_listed(s: &mut Session) -> Vec<(String, Value, Option<f64>)> {
    let list: Value = serde_json::from_str(run(s, json!({}))["text"].as_str().unwrap()).unwrap();
    let sides: Vec<_> = list["welds"][0]["sides"]
        .as_array()
        .unwrap()
        .iter()
        .map(|side| (side["weld_type"].as_str().unwrap().to_string(), side["size"].clone(), side["deposited_length_mm"].as_f64()))
        .collect();
    let all: Option<f64> = sides.iter().map(|side| side.2).sum();
    assert_eq!(list["welds"][0]["deposited_length_mm"].as_f64(), all, "{list}");
    let rows = records(run(s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let column = |name: &str| rows[0].iter().position(|n| n == name).unwrap();
    for (row, (weld_type, size, length)) in rows[1..].iter().zip(&sides) {
        assert_eq!(&row[column("side_weld_type")], weld_type);
        assert_eq!(row[column("size_a_mm")].parse::<f64>().ok(), size["a"].as_f64());
        assert_eq!(row[column("deposited_length_mm")].parse::<f64>().ok(), length.map(|mm| (mm * 100.).round() / 100.));
    }
    assert_eq!(rows.len(), sides.len() + 1);
    sides.into_iter().map(|(weld_type, size, length)| (weld_type, size, length.map(|mm| (mm * 1e6).round() / 1e6))).collect()
}

/// #39390: each side of a weld whose sides differ is listed with its own type and sizes.
#[test]
fn each_side_is_listed_with_its_own_type_and_sizes() {
    let mut s = Session::default();
    let size = |key: &str, mm: f64| BTreeMap::from([(key.to_string(), mm)]);
    let other_side = Some(WeldOtherSide { weld_type: "butt".into(), size: size("h", 1.), ..WeldOtherSide::default() });
    weld(&mut s, 1, 1, WeldSettings { size: size("a", 5.), both_sides: true, other_side, ..WeldSettings::default() });
    assert_eq!(sides_listed(&mut s), [("fillet".to_string(), json!({"a": 5.0}), None), ("butt".to_string(), json!({"h": 1.0}), None)]);
}

/// A web standing along the middle of a 300 mm long base, with the weld `weld` (over a flat fillet
/// of throat 5) in the corner between them.
fn tee(weld: Value) -> Session {
    let mut s = Session::default();
    run_command(&mut s, "solid.box", json!({"length": 300, "width": 200, "height": 10, "corner": [0, -100, 0], "body_name": "Base"}));
    let web = json!({"length": 300, "width": 10, "height": 60, "corner": [0, -5, 10], "operation": "new", "body_name": "Web"});
    run_command(&mut s, "solid.box", web);
    let state = s.model.state();
    let (web, base) = (&state.body("Web").unwrap().body, &state.body("Base").unwrap().body);
    let side = web.face_hits_by_ray([150., 50., 40.], [0., -1., 0.]).unwrap().into_iter().find(|h| (h.point[1] - 5.).abs() < 1e-6).unwrap();
    let top = base.face_hits_by_ray([150., 50., 80.], [0., 0., -1.]).unwrap().into_iter().find(|h| (h.point[2] - 10.).abs() < 1e-6).unwrap();
    let mut params = json!({"weld_type": "fillet", "face": "flat", "size": {"a": 5}, "picks": {"line": [
        {"face": side.point, "body": "Web", "index": side.face},
        {"face": top.point, "body": "Base", "index": top.face}
    ]}});
    params.as_object_mut().unwrap().extend(weld.as_object().unwrap().clone());
    run_command(&mut s, "weld.create", params);
    s
}

/// #39390: the deposited length is what is laid on the joint, 300 mm long here: a length left out
/// or cut off at the joint's end or by From/To counts for nothing, one set on its own for its own.
#[test]
fn the_deposited_length_is_the_one_laid_on_the_joint() {
    let row = |count: u32| json!({"count": count, "length_mm": 40, "pitch_mm": 60});
    let uneven = json!({"weld_type": "fillet", "face": "flat", "size": {"a": 3}});
    for (what, weld, want) in [
        // 40 + 60 + 40 + 40: the second left out, the third 60 long.
        ("edited", json!({"spans": row(5), "sections": [{"number": 2, "skip": true}, {"number": 3, "length": 60}]}), vec![(5.0, 180.0)]),
        // The sixth would start at 300, the joint's end.
        ("past the end", json!({"spans": row(6)}), vec![(5.0, 200.0)]),
        // 0 to 40 and 60 to 100.
        ("From/To", json!({"spans": row(5), "extent": [0, 100]}), vec![(5.0, 80.0)]),
        ("both sides", json!({"spans": row(3), "both_sides": true}), vec![(5.0, 120.0), (5.0, 120.0)]),
        (
            "left out on the other side",
            json!({"spans": row(3), "both_sides": true, "sections": [{"number": 2, "skip": true, "other_side": true}]}),
            vec![(5.0, 120.0), (5.0, 80.0)],
        ),
        ("other side alone", json!({"spans": row(3), "side": "other"}), vec![(5.0, 120.0)]),
        ("uneven", json!({"spans": row(6), "both_sides": true, "other_side": uneven}), vec![(5.0, 200.0), (3.0, 200.0)]),
    ] {
        let mut s = tee(weld);
        let want: Vec<_> = want.into_iter().map(|(a, length)| ("fillet".to_string(), json!({"a": a}), Some(length))).collect();
        assert_eq!(sides_listed(&mut s), want, "{what}");
    }
}

/// #39390: a length that isn't known is empty: a weld on no part, one a gusset stands in, and one
/// whose part is gone, still drawn as it last built.
#[test]
fn a_length_that_is_not_known_is_left_empty() {
    let spans = Some(WeldSpans { count: 5, length_mm: 40., pitch_mm: 60. });
    let mut lost = Session::default();
    weld(&mut lost, 1, 1, WeldSettings { spans, ..WeldSettings::default() });
    let mut suppressed = tee(json!({"spans": {"count": 5, "length_mm": 40, "pitch_mm": 60}}));
    assert_eq!(sides_listed(&mut suppressed)[0].2, Some(200.0));
    suppressed.doc_mut().welds[0].suppressed = true;
    let mut crossed = tee(json!({"spans": {"count": 5, "length_mm": 40, "pitch_mm": 60}}));
    let gusset = json!({"length": 10, "width": 40, "height": 40, "corner": [15, 5, 10], "operation": "new", "body_name": "Gusset"});
    run_command(&mut crossed, "solid.box", gusset);
    let row = || json!({"spans": {"count": 5, "length_mm": 40, "pitch_mm": 60}});
    let mut converted = tee(row());
    run_command(&mut converted, "weld.to_bodies", json!({}));
    assert_eq!(converted.converted_welds().len(), 1);
    let mut gone = tee(row());
    let drawn = |s: &Session| s.with_weld_beads(s.world_state().unwrap());
    drawn(&gone);
    run_command(&mut gone, "solid.remove", json!({"bodies": ["Web"]}));
    drawn(&gone);
    assert!(gone.weld_shows_last_good(gone.doc.welds[0].id));
    for (what, s) in [("lost", &mut lost), ("crossed", &mut crossed), ("gone", &mut gone)] {
        assert_eq!(sides_listed(s).iter().map(|side| side.2).collect::<Vec<_>>(), [None], "{what}");
    }
    // One suppressed, or made into bodies, still says how long it is on its joint, 5 x 40, beside its
    // status (H35): only its mass goes while it is suppressed.
    for (what, s) in [("suppressed", &mut suppressed), ("converted", &mut converted)] {
        assert_eq!(sides_listed(s).iter().map(|side| side.2).collect::<Vec<_>>(), [Some(200.0)], "{what}");
    }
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

/// W575: the symbol and the list give the same sizes, lengths, counts and sides for every type and in every
/// standard, as saved (nothing is laid here: no picks); and the CSV rows hold what the JSON does.
#[test]
fn the_symbol_and_the_list_give_every_type_the_same_numbers_w575() {
    let rows = [
        (r#"{"size":{"a":4}}"#, "arrow a=4"),
        (r#"{"size":{"z":6},"size_by_leg":true}"#, "arrow z=6"),
        (r#"{"size":{"a":4,"s":7}}"#, "arrow s=7 a=4"),
        (r#"{"size":{"z1":4,"z2":6}}"#, "arrow z1=4 z2=6"),
        (r#"{"side":"other"}"#, "other a=3"),
        (r#"{"both_sides":true,"spans":{"count":3,"length_mm":20,"pitch_mm":50}}"#, "arrow a=3 3x20@50; other a=3 3x20@50"),
        (r#"{"both_sides":true,"staggered":true,"spans":{"count":3,"length_mm":20,"pitch_mm":50}}"#, "arrow a=3 3x20@50; other a=3 3x20@50"),
        (
            r#"{"both_sides":true,"spans":{"count":3,"length_mm":20,"pitch_mm":50},"other_side":{"weld_type":"fillet","size":{"z":7},"size_by_leg":true,"spans":null}}"#,
            "arrow a=3 3x20@50; other z=7",
        ),
        (
            r#"{"both_sides":true,"other_side":{"weld_type":"butt","groove":"bevel","penetration":"partial","size":{"h":1,"s":2}}}"#,
            "arrow a=3; other s=2",
        ),
        (r#"{"weld_type":"butt","size":{"h":1}}"#, "arrow"),
        (r#"{"weld_type":"butt","size":{"h":1},"root":"backing_run"}"#, "arrow"),
        (r#"{"weld_type":"butt","penetration":"partial","size":{"h":1,"s":4}}"#, "arrow s=4"),
        (r#"{"weld_type":"butt","groove":"x","penetration":"partial","size":{"h":1,"s":4},"both_sides":true}"#, "arrow s=4; other s=4"),
        (r#"{"weld_type":"butt","size":{"h":1},"spans":{"count":2,"length_mm":50,"pitch_mm":80}}"#, "arrow 2x50@80"),
        // (an edge weld's sign gives its thickness, never its width: W583)
        (r#"{"weld_type":"edge","size":{"w":4}}"#, "arrow"),
        (r#"{"weld_type":"edge","size":{"w":4,"s":2},"spans":{"count":4,"length_mm":20,"pitch_mm":40}}"#, "arrow s=2 4x20@40"),
        (r#"{"weld_type":"plug","size":{"h":1}}"#, "arrow"),
        (r#"{"weld_type":"plug","penetration":"partial","size":{"s":5}}"#, "arrow s=5"),
        (r#"{"weld_type":"spot","size":{"d":5}}"#, "arrow d=5"),
        (r#"{"weld_type":"seam","size":{"w":4}}"#, "arrow w=4"),
        (r#"{"weld_type":"seam","size":{"w":4},"side":"other","spans":{"count":3,"length_mm":40,"pitch_mm":100}}"#, "other w=4 3x40@100"),
        (r#"{"weld_type":"stud","size":{"d":8}}"#, "arrow d=8"),
        (r#"{"weld_type":"surfacing","size":{"t":3}}"#, "arrow t=3"),
        (r#"{"weld_type":"tack","size":{"l":5,"e":40}}"#, "tack 5 (35)"),
        (r#"{"weld_type":"tack","tack_mode":"count","size":{"l":5,"n":4}}"#, "tack 4×5"),
    ];
    let mut s = Session::default();
    let mut wrong = Vec::new();
    let mut id = 0;
    for (settings, want) in rows {
        for standard in solidcraft_doc::weld::SYMBOL_STANDARDS {
            id += 1;
            let read: WeldSettings = serde_json::from_str(settings).unwrap();
            weld(&mut s, id, u32::try_from(id).unwrap(), WeldSettings { symbol_standard: (*standard).into(), ..read });
            let [sign, listed] = told_twice(&mut s, id);
            let want = match want {
                "tack 5 (35)" if *standard == JIS => "tack 5, pitch 40",
                "tack 4×5" if *standard == JIS => "tack 5(4)",
                want => want,
            };
            if sign != want || listed != want {
                wrong.push(format!("{standard} {settings}\n    symbol {sign}\n    list   {listed}\n    wants  {want}"));
            }
        }
    }
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let csv = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let sides = list["welds"].as_array().unwrap().iter().flat_map(|weld| weld["sides"].as_array().unwrap().iter().map(move |side| (weld, side)));
    let mut count = 1;
    for ((weld, side), row) in sides.zip(csv.iter().skip(1)) {
        count += 1;
        let cell = |name: &str| csv[0].iter().position(|column| column == name).map_or("no such column", |at| row[at].as_str());
        let text = |v: &Value| v.as_str().map_or_else(|| if v.is_null() { String::new() } else { v.to_string() }, str::to_owned);
        let mut pairs = vec![
            ("id".to_owned(), text(&weld["id"])),
            ("side".to_owned(), text(&side["side"])),
            ("weld_type".to_owned(), text(&weld["weld_type"])),
            ("side_weld_type".to_owned(), text(&side["weld_type"])),
            ("symbol_standard".to_owned(), text(&weld["symbol_standard"])),
            ("spans_count".to_owned(), text(&side["spans"]["count"])),
            ("spans_length_mm".to_owned(), text(&side["spans"]["length_mm"])),
            ("spans_pitch_mm".to_owned(), text(&side["spans"]["pitch_mm"])),
            ("groove".to_owned(), text(&side["groove"])),
            ("penetration".to_owned(), text(&side["penetration"])),
            ("root".to_owned(), text(&weld["root"])),
            ("back_run_after".to_owned(), text(&weld["back_run_after"])),
            ("root_gap_mm".to_owned(), text(&weld["root_gap_mm"])),
            ("root_height_mm".to_owned(), text(&weld["root_height_mm"])),
        ];
        for key in SIZE_COLUMNS.iter().chain(&LATER_SIZE_COLUMNS) {
            pairs.push((if *key == "n" { "size_n".to_owned() } else { format!("size_{key}_mm") }, text(&side["size"][*key])));
        }
        wrong.extend(pairs.iter().filter(|(name, want)| cell(name) != want).map(|(name, want)| format!("CSV {name}: {}, not {want}", cell(name))));
    }
    assert_eq!(csv.len(), count, "a row a side");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// W575: and as they are built: on a T joint 40 long with 8 mm of base beside its web. Two of five lengths at a pitch of 20 fit; a
/// From/To of 20 from 30 is 10 long; a throat of 12 does not fit and all three give the size drawn. The status of each is
/// built.
#[test]
fn a_built_weld_has_the_same_numbers_on_its_symbol_and_in_the_list_w575() {
    let on_a_tee = [
        (serde_json::json!({"size":{"a":3}}), Some("arrow a=3")),
        (serde_json::json!({"size":{"z":5}}), Some("arrow z=5")),
        (serde_json::json!({"size":{"z1":4,"z2":6},"face":"flat"}), Some("arrow z1=4 z2=6")),
        (serde_json::json!({"size":{"a":3,"s":5}}), Some("arrow s=5 a=3")),
        (serde_json::json!({"size":{"a":3},"side":"other"}), Some("other a=3")),
        (serde_json::json!({"size":{"a":3},"both_sides":true}), Some("arrow a=3; other a=3")),
        (serde_json::json!({"size":{"a":3},"both_sides":true,"other_side":{"weld_type":"fillet","size":{"z":4}}}), Some("arrow a=3; other z=4")),
        (serde_json::json!({"size":{"a":3},"spans":{"count":2,"length_mm":10,"pitch_mm":20}}), Some("arrow a=3 2x10@20")),
        (serde_json::json!({"size":{"a":3},"spans":{"count":5,"length_mm":10,"pitch_mm":20}}), Some("arrow a=3 2x10@20")),
        (
            serde_json::json!({"size":{"a":3},"both_sides":true,"staggered":true,"spans":{"count":2,"length_mm":8,"pitch_mm":20}}),
            Some("arrow a=3 2x8@20; other a=3 2x8@20"),
        ),
        (serde_json::json!({"size":{"a":3},"extent":["5 mm","20 mm"]}), Some("arrow a=3 L20")),
        (serde_json::json!({"size":{"a":3},"extent":["30 mm","20 mm"]}), Some("arrow a=3 L10")),
        (serde_json::json!({"size":{"a":3},"symbol_standard":"aws_a2_4_2020"}), Some("arrow a=3")),
        (serde_json::json!({"size":{"a":12}}), None),
    ];
    let mut s = Session::default();
    let mut welds: Vec<(Value, Option<&str>)> = Vec::new();
    for (n, (set, want)) in (0_u32..).zip(on_a_tee) {
        welds.push((crate::tests::tee_weld(&mut s, n, set), want));
    }
    // apart from the tees: two lapped sheets, two plates 1 mm apart, a line on a sketch
    let mut block = |name: &str, corner: [f64; 3], size: [f64; 3]| {
        let block = serde_json::json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name});
        s.execute("solid.box", &block).unwrap();
    };
    block("Lower", [500.0, -30.0, 0.0], [100.0, 60.0, 1.0]);
    block("Upper", [500.0, -30.0, 1.0], [100.0, 60.0, 1.0]);
    block("PlateA", [700.0, 0.0, 0.0], [59.5, 90.0, 10.0]);
    block("PlateB", [760.5, 0.0, 0.0], [59.5, 90.0, 10.0]);
    welds.push((serde_json::json!({"weld_type":"spot","process":"21","size":{"d":5},"picks":{"point":[{"point":[520,0,2]}]}}), Some("arrow d=5")));
    let world = s.world_state().unwrap();
    let edge = |name: &str, at: [f64; 3]| {
        let index = world.body(name).unwrap().body.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0;
        serde_json::json!({"body":name,"index":index,"edge":at})
    };
    let groove = [edge("PlateA", [759.5, 20.0, 10.0]), edge("PlateB", [760.5, 20.0, 10.0])];
    welds.push((serde_json::json!({"weld_type":"butt","groove":"square","face":"flat","size":{"h":1},"picks":{"groove":groove}}), Some("arrow")));
    let sketch = s.execute("sketch.create", &serde_json::json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    let line = s.execute("sketch.line", &serde_json::json!({"points":[[1000, 0], [1040, 0]]})).unwrap();
    s.execute("sketch.finish", &serde_json::json!({})).unwrap();
    let path = serde_json::json!({"sketch":sketch,"curves":line["curves"]});
    welds.push((serde_json::json!({"weld_type":"fillet","size":{"z":6},"face":"flat","path":path}), Some("arrow z=6")));

    let mut wrong = Vec::new();
    for (p, want) in &welds {
        let made = match s.execute("weld.create", p) {
            Ok(made) => made,
            Err(why) => {
                wrong.push(format!("{p}: {why}"));
                continue;
            }
        };
        let id = made["id"].as_u64().unwrap();
        let [sign, listed] = told_twice(&mut s, id);
        let as_wanted = want.map_or(sign != "arrow a=12" && sign.starts_with("arrow a="), |want| sign == want);
        if !as_wanted || sign != listed {
            wrong.push(format!("{p}\n    symbol {sign}\n    list   {listed}\n    wants  {want:?}"));
        }
        let status = s.execute("weld.status", &serde_json::json!({"id": id})).unwrap();
        if status["welds"][0]["status"] != "built" {
            wrong.push(format!("{p}: {status}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), welds.len(), wrong.join("\n"));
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
        assert!(
            SIZE_COLUMNS.contains(key) || LATER_SIZE_COLUMNS.contains(key),
            "size key `{key}` has no CSV column: add it after the last column (not to LATER_SIZE_COLUMNS)"
        );
    }
    for method in solidcraft_doc::weld::NDT_METHODS {
        assert!(NDT_COLUMNS.contains(method), "NDT method `{method}` has no CSV column: add it after the last column");
    }
    assert_eq!(NDT_COLUMNS[..5], ["VT", "PT", "MT", "UT", "RT"]);
    assert_eq!(SIZE_COLUMNS[..13], ["a", "z", "z1", "z2", "h", "s", "d", "w", "t", "l", "e", "c", "n"]);
    assert_eq!(LATER_SIZE_COLUMNS[..2], ["h2", "o"]);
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

/// Non-groove weld types store internal defaults (`groove: "v"`, `penetration: "full"`, `root: "as_welded"`):
/// all six groove/root fields must be `null` in JSON and empty in the six trailing CSV cells.
#[test]
fn non_groove_welds_leave_groove_and_root_fields_empty() {
    let mut s = Session::default();
    let cases = [
        WeldSettings::default(),
        // Stale groove/root values stored on non-butt records must still be suppressed by the butt gate.
        WeldSettings { root: "backing_run".into(), back_run_after: true, root_gap: Some(2.0), root_height: Some(1.0), ..WeldSettings::default() },
        WeldSettings { root: "melt_through".into(), root_height: Some(1.0), ..WeldSettings::default() },
        WeldSettings { weld_type: "edge".into(), size: BTreeMap::new(), ..WeldSettings::default() },
        WeldSettings { weld_type: "plug".into(), penetration: "partial".into(), size: [("s".into(), 5.0)].into(), ..WeldSettings::default() },
        spot(),
        WeldSettings { weld_type: "seam".into(), size: [("w".into(), 4.0)].into(), ..WeldSettings::default() },
        WeldSettings { weld_type: "stud".into(), size: [("d".into(), 8.0)].into(), ..WeldSettings::default() },
        WeldSettings { weld_type: "surfacing".into(), size: [("t".into(), 3.0)].into(), ..WeldSettings::default() },
        WeldSettings { weld_type: "tack".into(), size: [("l".into(), 5.0), ("e".into(), 40.0)].into(), ..WeldSettings::default() },
        WeldSettings { weld_type: "interface".into(), size: BTreeMap::new(), ..WeldSettings::default() },
    ];
    let count = cases.len();
    for (i, settings) in cases.into_iter().enumerate() {
        let n = u32::try_from(i + 1).unwrap();
        weld(&mut s, u64::from(n), n, settings);
    }
    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    for entry in list["welds"].as_array().unwrap() {
        for key in ["root", "back_run_after", "root_gap_mm", "root_height_mm"] {
            assert!(entry[key].is_null(), "{} {key}: {entry}", entry["weld_type"]);
        }
        for side in entry["sides"].as_array().unwrap() {
            for key in ["groove", "penetration"] {
                assert!(side[key].is_null(), "{} side {key}: {side}", entry["weld_type"]);
            }
        }
    }
    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let tail = rows[0].len() - 6;
    assert_eq!(rows[0][tail..], GROOVE_AND_ROOT_COLUMNS);
    assert_eq!(rows.len(), count + 1);
    for row in &rows[1..] {
        assert_eq!(row[tail..], ["", "", "", "", "", ""], "{row:?}");
    }
}

/// Butt welds export groove preparation and root settings in both JSON and CSV, with `back_run_after`
/// gated on `backing_run`, `root_height_mm` gated on `melt_through`, and explicit zero `root_gap_mm` preserved.
#[test]
fn butt_groove_penetration_and_root_fields_are_exported_in_json_and_csv() {
    let mut s = Session::default();
    let butt = || WeldSettings { weld_type: "butt".into(), size: [("h".into(), 1.0)].into(), ..WeldSettings::default() };
    // W1: partial V-groove, as_welded root, 2 mm root gap.
    weld(
        &mut s,
        1,
        1,
        WeldSettings {
            groove: "v".into(),
            penetration: "partial".into(),
            size: [("h".into(), 1.0), ("s".into(), 4.0)].into(),
            root: "as_welded".into(),
            root_gap: Some(2.0),
            ..butt()
        },
    );
    // W2: full bevel, backing_run with back_run_after: true, explicit 0 mm root gap.
    weld(&mut s, 2, 2, WeldSettings { groove: "bevel".into(), root: "backing_run".into(), back_run_after: true, root_gap: Some(0.0), ..butt() });
    // W3: full V-groove, backing_run with back_run_after: false, no root gap.
    weld(&mut s, 3, 3, WeldSettings { root: "backing_run".into(), back_run_after: false, ..butt() });
    // W4: full V-groove, melt_through with root_height 1.5 mm.
    weld(&mut s, 4, 4, WeldSettings { root: "melt_through".into(), root_height: Some(1.5), ..butt() });
    // W5: full V-groove, melt_through with no root_height given.
    weld(&mut s, 5, 5, WeldSettings { root: "melt_through".into(), root_height: None, ..butt() });

    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let welds = list["welds"].as_array().unwrap();
    let expected_json = [
        (json!("v"), json!("partial"), json!("as_welded"), Value::Null, json!(2.0), Value::Null),
        (json!("bevel"), json!("full"), json!("backing_run"), json!(true), json!(0.0), Value::Null),
        (json!("v"), json!("full"), json!("backing_run"), json!(false), Value::Null, Value::Null),
        (json!("v"), json!("full"), json!("melt_through"), Value::Null, Value::Null, json!(1.5)),
        (json!("v"), json!("full"), json!("melt_through"), Value::Null, Value::Null, Value::Null),
    ];
    for (i, (groove, pen, root, after, gap, height)) in expected_json.into_iter().enumerate() {
        let w = &welds[i];
        let side = &w["sides"][0];
        assert_eq!(
            (&side["groove"], &side["penetration"], &w["root"], &w["back_run_after"], &w["root_gap_mm"], &w["root_height_mm"]),
            (&groove, &pen, &root, &after, &gap, &height),
            "W{}: {w}",
            i + 1
        );
    }

    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let tail = rows[0].len() - 6;
    assert_eq!(rows[0][tail..], GROOVE_AND_ROOT_COLUMNS);
    let expected_csv = [
        ["v", "partial", "as_welded", "", "2.0", ""],
        ["bevel", "full", "backing_run", "true", "0.0", ""],
        ["v", "full", "backing_run", "false", "", ""],
        ["v", "full", "melt_through", "", "", "1.5"],
        ["v", "full", "melt_through", "", "", ""],
    ];
    for (i, want) in expected_csv.into_iter().enumerate() {
        assert_eq!(rows[i + 1][tail..], want, "CSV W{}", i + 1);
    }
}

/// Values are read from `as_built`: a sized flare groove exports `partial` penetration even when `full` is saved,
/// and a root stripped by the builder exports `as_welded` with `back_run_after` and `root_height_mm` cleared.
#[test]
fn as_built_groove_and_root_overrides_are_reflected_in_export() {
    let mut s = Session::default();
    let butt = || WeldSettings { weld_type: "butt".into(), size: [("h".into(), 1.0)].into(), ..WeldSettings::default() };
    weld(&mut s, 1, 1, WeldSettings { groove: "flare_v".into(), penetration: "full".into(), ..butt() });
    weld(&mut s, 2, 2, WeldSettings { root: "backing_run".into(), back_run_after: true, ..butt() });
    weld(&mut s, 3, 3, WeldSettings { root: "melt_through".into(), root_height: Some(1.5), ..butt() });

    let flare = entry(
        &s.doc.welds[0],
        Some(&BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::FlareDepth { asked: None, built: 3.0 }] }),
        None,
        None,
        None,
    );
    assert_eq!(flare.sides[0].groove.as_deref(), Some("flare_v"));
    assert_eq!(flare.sides[0].penetration.as_deref(), Some("partial"));

    let no_mitre_back =
        "No root bead is laid: the back of this seam lies inside the section, where it cannot be welded from. The weld is laid from outside only.";
    let no_back = entry(
        &s.doc.welds[1],
        Some(&BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::Curved(no_mitre_back.to_owned())] }),
        None,
        None,
        None,
    );
    assert_eq!(no_back.root.as_deref(), Some("as_welded"));
    assert_eq!(no_back.back_run_after, None);

    let no_bore_root = "No root bead is laid: the back of this seam lies in the bore between the walls, where it cannot be welded from. The weld is laid from outside only.";
    let no_bore =
        entry(&s.doc.welds[2], Some(&BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::Curved(no_bore_root.to_owned())] }), None, None, None);
    assert_eq!(no_bore.root.as_deref(), Some("as_welded"));
    assert_eq!(no_bore.root_height_mm, None);

    // A double groove (`x`) on a sketch path is welded from both faces: backing_run becomes as_welded.
    weld(
        &mut s,
        4,
        4,
        WeldSettings {
            groove: "x".into(),
            root: "backing_run".into(),
            back_run_after: true,
            path: Some(solidcraft_doc::weld::WeldPath { sketch: 1, curves: vec!["c1".into()], contours: Vec::new() }),
            size: [("t".into(), 10.0)].into(),
            ..butt()
        },
    );
    let double_path = entry(&s.doc.welds[3], None, None, None, None);
    assert_eq!(double_path.root.as_deref(), Some("as_welded"));
    assert_eq!(double_path.back_run_after, None);

    // A two-sided butt whose other side could not build (as_built clears both_sides) still resets backing_run.
    weld(&mut s, 5, 5, WeldSettings { both_sides: true, root: "backing_run".into(), back_run_after: true, ..butt() });
    let dropped_other = entry(
        &s.doc.welds[4],
        Some(&BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::OtherSideNotBuilt { why: "no room".into() }] }),
        None,
        None,
        None,
    );
    assert_eq!(dropped_other.sides.len(), 1);
    assert_eq!(dropped_other.root.as_deref(), Some("as_welded"));
    assert_eq!(dropped_other.back_run_after, None);

    // Mixed fillet-arrow / butt-other whose arrow side could not build: weld_type stays "fillet",
    // so weld-level root and gap fields stay None even though `as_built` holds the surviving butt other side.
    weld(
        &mut s,
        6,
        6,
        WeldSettings {
            weld_type: "fillet".into(),
            both_sides: true,
            size: [("a".into(), 5.0)].into(),
            other_side: Some(solidcraft_doc::weld::WeldOtherSide {
                weld_type: "butt".into(),
                groove: "v".into(),
                penetration: "full".into(),
                size: [("h".into(), 1.0)].into(),
                ..solidcraft_doc::weld::WeldOtherSide::default()
            }),
            ..WeldSettings::default()
        },
    );
    let fillet_dropped_arrow = entry(
        &s.doc.welds[5],
        Some(&BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::ArrowSideNotBuilt { why: "no room".into() }] }),
        None,
        None,
        None,
    );
    assert_eq!(fillet_dropped_arrow.weld_type, "fillet");
    assert_eq!(fillet_dropped_arrow.sides.len(), 1);
    assert_eq!(fillet_dropped_arrow.sides[0].side, "other");
    assert_eq!(fillet_dropped_arrow.sides[0].groove.as_deref(), Some("v"));
    assert_eq!(fillet_dropped_arrow.sides[0].penetration.as_deref(), Some("full"));
    assert_eq!(fillet_dropped_arrow.root, None);
    assert_eq!(fillet_dropped_arrow.back_run_after, None);
    assert_eq!(fillet_dropped_arrow.root_gap_mm, None);
    assert_eq!(fillet_dropped_arrow.root_height_mm, None);

    // Mixed butt-arrow / fillet-other whose arrow side could not build: weld_type stays "butt",
    // so weld-level root and gap fields are preserved from `as_built` instead of dropped.
    weld(
        &mut s,
        7,
        7,
        WeldSettings {
            both_sides: true,
            groove: "v".into(),
            penetration: "full".into(),
            root: "backing_permanent".into(),
            root_gap: Some(2.0),
            other_side: Some(solidcraft_doc::weld::WeldOtherSide {
                weld_type: "fillet".into(),
                size: [("a".into(), 4.0)].into(),
                ..solidcraft_doc::weld::WeldOtherSide::default()
            }),
            ..butt()
        },
    );
    let butt_dropped_arrow = entry(
        &s.doc.welds[6],
        Some(&BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::ArrowSideNotBuilt { why: "no room".into() }] }),
        None,
        None,
        None,
    );
    assert_eq!(butt_dropped_arrow.weld_type, "butt");
    assert_eq!(butt_dropped_arrow.sides.len(), 1);
    assert_eq!(butt_dropped_arrow.sides[0].side, "other");
    assert_eq!(butt_dropped_arrow.sides[0].groove, None);
    assert_eq!(butt_dropped_arrow.sides[0].penetration, None);
    assert_eq!(butt_dropped_arrow.root.as_deref(), Some("backing_permanent"));
    assert_eq!(butt_dropped_arrow.back_run_after, None);
    assert_eq!(butt_dropped_arrow.root_gap_mm, Some(2.0));
    assert_eq!(butt_dropped_arrow.root_height_mm, None);
}

/// Double-sided welds export each side's own groove and penetration in JSON and CSV, while weld-level
/// root fields repeat on both CSV rows and stay null/empty when the arrow side is not a butt weld.
#[test]
fn double_sided_welds_export_each_sides_groove_and_penetration() {
    let mut s = Session::default();
    let butt = || WeldSettings { weld_type: "butt".into(), size: [("h".into(), 1.0)].into(), ..WeldSettings::default() };
    // W1: double-sided X-groove, partial penetration, 2 mm root gap (same on both sides).
    weld(
        &mut s,
        1,
        1,
        WeldSettings {
            groove: "x".into(),
            penetration: "partial".into(),
            size: [("h".into(), 1.0), ("s".into(), 4.0)].into(),
            both_sides: true,
            root_gap: Some(2.0),
            ..butt()
        },
    );
    // W2: butt bevel on arrow side, fillet on other side.
    weld(
        &mut s,
        2,
        2,
        WeldSettings {
            groove: "bevel".into(),
            both_sides: true,
            root_gap: Some(1.0),
            other_side: Some(WeldOtherSide { weld_type: "fillet".into(), size: [("a".into(), 3.0)].into(), ..WeldOtherSide::default() }),
            ..butt()
        },
    );
    // W3: fillet on arrow side, partial bevel butt on other side.
    weld(
        &mut s,
        3,
        3,
        WeldSettings {
            both_sides: true,
            other_side: Some(WeldOtherSide {
                weld_type: "butt".into(),
                groove: "bevel".into(),
                penetration: "partial".into(),
                size: [("h".into(), 1.0), ("s".into(), 2.0)].into(),
                ..WeldOtherSide::default()
            }),
            ..WeldSettings::default()
        },
    );
    // W4: asymmetric double-sided butt (partial V on arrow side, full bevel on other side).
    weld(
        &mut s,
        4,
        4,
        WeldSettings {
            groove: "v".into(),
            penetration: "partial".into(),
            size: [("h".into(), 1.0), ("s".into(), 3.0)].into(),
            both_sides: true,
            other_side: Some(WeldOtherSide {
                weld_type: "butt".into(),
                groove: "bevel".into(),
                penetration: "full".into(),
                size: [("h".into(), 1.0)].into(),
                ..WeldOtherSide::default()
            }),
            ..butt()
        },
    );
    // W5: both_sides butt with backing_run + back_run_after: other side replaces root bead -> as_welded, back_run_after null.
    weld(&mut s, 5, 5, WeldSettings { both_sides: true, root: "backing_run".into(), back_run_after: true, ..butt() });
    // W6: both_sides butt with melt_through + root_height: other side replaces root bead -> as_welded, root_height_mm null.
    weld(&mut s, 6, 6, WeldSettings { both_sides: true, root: "melt_through".into(), root_height: Some(1.5), ..butt() });
    // W7: both_sides butt with backing_permanent: backing-strip roots stay unchanged.
    weld(&mut s, 7, 7, WeldSettings { both_sides: true, root: "backing_permanent".into(), ..butt() });

    let list: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    let welds = list["welds"].as_array().unwrap();
    // W1
    assert_eq!((&welds[0]["root"], &welds[0]["root_gap_mm"]), (&json!("as_welded"), &json!(2.0)));
    assert_eq!((&welds[0]["sides"][0]["groove"], &welds[0]["sides"][0]["penetration"]), (&json!("x"), &json!("partial")));
    assert_eq!((&welds[0]["sides"][1]["groove"], &welds[0]["sides"][1]["penetration"]), (&json!("x"), &json!("partial")));
    // W2
    assert_eq!((&welds[1]["root"], &welds[1]["root_gap_mm"]), (&json!("as_welded"), &json!(1.0)));
    assert_eq!((&welds[1]["sides"][0]["groove"], &welds[1]["sides"][0]["penetration"]), (&json!("bevel"), &json!("full")));
    assert_eq!((&welds[1]["sides"][1]["groove"], &welds[1]["sides"][1]["penetration"]), (&Value::Null, &Value::Null));
    // W3
    assert_eq!((&welds[2]["root"], &welds[2]["root_gap_mm"]), (&Value::Null, &Value::Null));
    assert_eq!((&welds[2]["sides"][0]["groove"], &welds[2]["sides"][0]["penetration"]), (&Value::Null, &Value::Null));
    assert_eq!((&welds[2]["sides"][1]["groove"], &welds[2]["sides"][1]["penetration"]), (&json!("bevel"), &json!("partial")));
    // W4
    assert_eq!((&welds[3]["root"], &welds[3]["root_gap_mm"]), (&json!("as_welded"), &Value::Null));
    assert_eq!((&welds[3]["sides"][0]["groove"], &welds[3]["sides"][0]["penetration"]), (&json!("v"), &json!("partial")));
    assert_eq!((&welds[3]["sides"][1]["groove"], &welds[3]["sides"][1]["penetration"]), (&json!("bevel"), &json!("full")));
    // W5 & W6
    for w in [&welds[4], &welds[5]] {
        assert_eq!((&w["root"], &w["back_run_after"], &w["root_height_mm"]), (&json!("as_welded"), &Value::Null, &Value::Null), "{w}");
    }
    // W7
    assert_eq!(
        (&welds[6]["root"], &welds[6]["back_run_after"], &welds[6]["root_height_mm"]),
        (&json!("backing_permanent"), &Value::Null, &Value::Null)
    );

    let rows = records(run(&mut s, json!({"format": "csv"}))["text"].as_str().unwrap());
    let tail = rows[0].len() - 6;
    assert_eq!(rows[0][tail..], GROOVE_AND_ROOT_COLUMNS);
    let expected_csv = [
        ["x", "partial", "as_welded", "", "2.0", ""],
        ["x", "partial", "as_welded", "", "2.0", ""],
        ["bevel", "full", "as_welded", "", "1.0", ""],
        ["", "", "as_welded", "", "1.0", ""],
        ["", "", "", "", "", ""],
        ["bevel", "partial", "", "", "", ""],
        ["v", "partial", "as_welded", "", "", ""],
        ["bevel", "full", "as_welded", "", "", ""],
        ["v", "full", "as_welded", "", "", ""],
        ["v", "full", "as_welded", "", "", ""],
        ["v", "full", "as_welded", "", "", ""],
        ["v", "full", "as_welded", "", "", ""],
        ["v", "full", "backing_permanent", "", "", ""],
        ["v", "full", "backing_permanent", "", "", ""],
    ];
    assert_eq!(rows.len(), expected_csv.len() + 1);
    for (i, want) in expected_csv.into_iter().enumerate() {
        assert_eq!(rows[i + 1][tail..], want, "row {}", i + 1);
    }
}

/// The inspection JSON embeds `Side`, so butt sides carry `groove` and `penetration` while non-butt
/// sides leave them `null`, matching QA JSON; inspection CSV columns remain unchanged.
#[test]
fn inspection_json_carries_side_groove_and_penetration() {
    let mut s = Session::default();
    weld(&mut s, 1, 1, WeldSettings::default());
    weld(
        &mut s,
        2,
        2,
        WeldSettings {
            weld_type: "butt".into(),
            groove: "bevel".into(),
            penetration: "partial".into(),
            size: [("h".into(), 1.0), ("s".into(), 4.0)].into(),
            ..WeldSettings::default()
        },
    );
    let sheet: Value = serde_json::from_str(run(&mut s, json!({"report": "inspection"}))["text"].as_str().unwrap()).unwrap();
    let qa: Value = serde_json::from_str(run(&mut s, json!({}))["text"].as_str().unwrap()).unwrap();
    assert_eq!(sheet["welds"][0]["sides"], qa["welds"][0]["sides"]);
    assert_eq!(sheet["welds"][1]["sides"], qa["welds"][1]["sides"]);
    assert_eq!((&sheet["welds"][0]["sides"][0]["groove"], &sheet["welds"][0]["sides"][0]["penetration"]), (&Value::Null, &Value::Null));
    assert_eq!((&sheet["welds"][1]["sides"][0]["groove"], &sheet["welds"][1]["sides"][0]["penetration"]), (&json!("bevel"), &json!("partial")));
    let csv = records(run(&mut s, json!({"report": "inspection", "format": "csv"}))["text"].as_str().unwrap());
    assert_eq!(csv[0].last().map(String::as_str), Some("test_date"));
}
