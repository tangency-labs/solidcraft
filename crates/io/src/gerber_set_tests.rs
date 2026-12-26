use super::*;

const GERBER: &str = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,0.1*%\nD10*\nX0Y0D02*\nX1000000Y0D01*\nM02*\n";
const DRILL: &str = "M48\nMETRIC\nT1C0.8\n%\nT1\nX1.0Y1.0\nM30\n";

fn set(files: &[(&str, &str)]) -> GerberSet {
    classify_set("board".into(), files.iter().map(|(n, t)| (n.to_string(), t.as_bytes().to_vec())).collect())
}

fn roles(s: &GerberSet) -> Vec<(&str, SetRole)> {
    s.files.iter().map(|f| (f.name.as_str(), f.role)).collect()
}

/// KiCad, EasyEDA, Protel-style and Eagle names each give their layer.
#[test]
fn file_names_give_the_layers() {
    for (name, role) in [
        ("board-F_Cu.gbr", SetRole::TopCopper),
        ("board-B_Cu.gbr", SetRole::BottomCopper),
        ("board-F_Mask.gbr", SetRole::TopMask),
        ("board-B_Silkscreen.gbr", SetRole::BottomSilk),
        ("board-Edge_Cuts.gbr", SetRole::Outline),
        ("board-F_Paste.gbr", SetRole::Other),
        ("board-In1_Cu.gbr", SetRole::Other),
        ("Gerber_TopSolderMaskLayer.GTS", SetRole::TopMask),
        ("Gerber_BoardOutlineLayer.GKO", SetRole::Outline),
        ("Gerber_BottomSilkscreenLayer.GBO", SetRole::BottomSilk),
        ("board.GTL", SetRole::TopCopper),
        ("board.GM1", SetRole::Outline),
        ("board.cmp", SetRole::TopCopper),
        ("board.sts", SetRole::BottomMask),
        ("notes.gbr", SetRole::Other),
    ] {
        assert_eq!(roles(&set(&[(name, GERBER)])), [(name, role)], "{name}");
        // The picker shows every file whose extension gives its layer.
        if role != SetRole::Other && name.rsplit_once('.').is_some_and(|(_, e)| e != "gbr") {
            assert!(BOARD_EXTENSIONS.contains(&ext_of(name).as_str()), "{name}");
        }
    }
    for ext in
        ["gtl", "gbl", "gts", "gbs", "gto", "gbo", "gko", "gm1", "gml", "cmp", "sol", "stc", "sts", "plc", "pls", "dim", "drl", "gbrjob", "zip"]
    {
        assert!(BOARD_EXTENSIONS.contains(&ext), "{ext}");
    }
}

/// A file's own X2 file function wins over its name; Excellon is a drill whatever its name.
#[test]
fn what_a_file_says_wins_over_its_name() {
    let top = format!("%TF.FileFunction,Copper,L1,Top*%\n{GERBER}");
    let profile = format!("G04 #@! TF.FileFunction,Profile,NP*\n{GERBER}");
    let s = set(&[("a-B_Cu.gbr", &top), ("odd.gbr", &profile), ("holes.txt", DRILL), ("readme.txt", "hello"), ("x.pdf", "%PDF\0")]);
    assert_eq!(roles(&s), [("a-B_Cu.gbr", SetRole::TopCopper), ("odd.gbr", SetRole::Outline), ("holes.txt", SetRole::Drill)]);
    // KiCad's drill files carry X2 attributes in their Excellon header: still drills.
    let kicad = format!(
        "M48
; #@! TF.FileFunction,Plated,1,2,PTH
{}",
        &DRILL[4..]
    );
    assert_eq!(roles(&set(&[("board-PTH.drl", &kicad)])), [("board-PTH.drl", SetRole::Drill)]);
}

/// Another command may follow the file function on its line, as the format allows: the layer is
/// still the one the function names, not "other" because of what came after the `*`.
#[test]
fn a_file_function_followed_by_more_commands_on_its_line_still_gives_the_layer() {
    let top = format!("%TF.FileFunction,Copper,L1,Top*%%TF.FilePolarity,Positive*%\n{GERBER}");
    let bottom_mask = format!("%TF.FileFunction,Soldermask,Bot*%%TF.FilePolarity,Negative*%{GERBER}");
    let silk = "G04 #@! TF.FileFunction,Legend,Top*%FSLAX46Y46*%%MOMM*%\nD10*\nM02*\n".to_string();
    let s = set(&[("a.gbr", &top), ("b.gbr", &bottom_mask), ("c.gbr", &silk)]);
    assert_eq!(roles(&s), [("a.gbr", SetRole::TopCopper), ("b.gbr", SetRole::BottomMask), ("c.gbr", SetRole::TopSilk)]);
}

/// A board's files picked among many others (a Downloads folder) are still found: pictures and
/// documents are left unread, and a folder with more files than a set has is not refused.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_boards_files_among_many_others_are_found() {
    let dir = std::env::temp_dir().join(format!("solidcraft-gerber-set-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    for i in 0..MAX_SET_FILES + 20 {
        std::fs::write(dir.join(format!("photo{i:03}.jpg")), "jpeg").unwrap();
    }
    std::fs::write(dir.join("board.GKO"), GERBER).unwrap();
    std::fs::write(dir.join("board.DRL"), DRILL).unwrap();
    let s = read_gerber_set(&dir.join("board.GKO").to_string_lossy()).unwrap();
    assert_eq!(roles(&s), [("board.DRL", SetRole::Drill), ("board.GKO", SetRole::Outline)]);
    let _ = std::fs::remove_dir_all(dir);
}

/// Files that are not a board's do not use up the set's file count, even when they come first
/// in the folder: notes, other boards' zips and unknown files before the board's own.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn other_files_sorting_first_do_not_hide_the_board() {
    let dir = std::env::temp_dir().join(format!("solidcraft-gerber-set-first-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    for i in 0..MAX_SET_FILES + 20 {
        std::fs::write(dir.join(format!("a{i:03}.zip")), "PK").unwrap();
        std::fs::write(dir.join(format!("b{i:03}.txt")), "notes").unwrap();
        std::fs::write(dir.join(format!("c{i:03}.dat")), "data").unwrap();
    }
    std::fs::write(dir.join("zboard.GKO"), GERBER).unwrap();
    std::fs::write(dir.join("zboard.DRL"), DRILL).unwrap();
    let s = read_gerber_set(&dir.join("zboard.GKO").to_string_lossy()).unwrap();
    assert_eq!(roles(&s), [("zboard.DRL", SetRole::Drill), ("zboard.GKO", SetRole::Outline)]);
    let _ = std::fs::remove_dir_all(dir);
}

/// The job file names the layers of files that don't say, and gives thickness and finish.
#[test]
fn the_job_file_names_layers_and_gives_thickness_and_finish() {
    let job = r#"{"GeneralSpecs": {"BoardThickness": 0.8, "Finish": "ENIG"},
        "FilesAttributes": [{"Path": "x1.gbr", "FileFunction": "SolderMask,Bot"}, {"Path": "x2.gbr", "FileFunction": "Profile"}]}"#;
    let s = set(&[("board-job.gbrjob", job), ("x1.gbr", GERBER), ("x2.gbr", GERBER)]);
    assert_eq!(roles(&s), [("x1.gbr", SetRole::BottomMask), ("x2.gbr", SetRole::Outline)]);
    assert_eq!(s.job, Some(BoardJob { thickness: Some(0.8), finish: Some("ENIG".into()) }));
}

/// Two files for one layer: the first is used and the other is left out, with a warning.
#[test]
fn a_layer_is_one_file() {
    let s = set(&[("a.GTL", GERBER), ("b-F_Cu.gbr", GERBER), ("c.drl", DRILL), ("d.drl", DRILL)]);
    assert_eq!(roles(&s), [("a.GTL", SetRole::TopCopper), ("b-F_Cu.gbr", SetRole::Other), ("c.drl", SetRole::Drill), ("d.drl", SetRole::Drill)]);
    assert!(s.warnings.iter().any(|w| w.contains("a.GTL and b-F_Cu.gbr")), "{:?}", s.warnings);
}

/// A zip's files are read by their path inside it; Mac metadata copies and folders are not.
#[test]
fn a_zip_is_read_by_its_entries() {
    let mut bytes = Vec::new();
    {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
        let opts = zip::write::SimpleFileOptions::default();
        for (name, text) in [("gerber/board.GKO", GERBER), ("gerber/board.DRL", DRILL), ("__MACOSX/gerber/._board.GKO", GERBER)] {
            assert!(z.start_file(name, opts).is_ok());
            assert!(std::io::Write::write_all(&mut z, text.as_bytes()).is_ok());
        }
        assert!(z.add_directory("gerber/", opts).is_ok());
        assert!(z.finish().is_ok());
    }
    let entries = zip_entries(&bytes).unwrap_or_default();
    let s = classify_set("b.zip".into(), entries);
    assert_eq!(roles(&s), [("gerber/board.GKO", SetRole::Outline), ("gerber/board.DRL", SetRole::Drill)]);
}

/// A board file larger than a file may be is left out of the set with a warning naming it, instead
/// of its layer going missing without a word; files that are not a board's are not mentioned.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_board_file_left_out_for_its_size_is_named_in_the_warnings() {
    let big = format!("{GERBER}{}", " ".repeat(MAX_DRAWING_BYTES));
    let expected = [format!("1 board file(s) larger than {} MB were left out: board.GTL", MAX_DRAWING_BYTES >> 20)];

    let dir = std::env::temp_dir().join(format!("solidcraft-gerber-set-large-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("board.GKO"), GERBER).unwrap();
    std::fs::write(dir.join("board.GTL"), &big).unwrap();
    std::fs::write(dir.join("board.jpg"), &big).unwrap();
    let s = read_gerber_set(&dir.to_string_lossy()).unwrap();
    assert_eq!(roles(&s), [("board.GKO", SetRole::Outline)]);
    assert_eq!(s.warnings, expected);

    let zip_path = dir.join("board.zip");
    {
        let mut z = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, text) in [("board.GKO", GERBER), ("board.GTL", big.as_str()), ("notes.pdf", big.as_str())] {
            assert!(z.start_file(name, opts).is_ok());
            assert!(std::io::Write::write_all(&mut z, text.as_bytes()).is_ok());
        }
        assert!(z.finish().is_ok());
    }
    let s = read_gerber_set(&zip_path.to_string_lossy()).unwrap();
    assert_eq!(roles(&s), [("board.GKO", SetRole::Outline)]);
    assert_eq!(s.warnings, expected);
    let _ = std::fs::remove_dir_all(dir);
}

/// Gerber X2 plated and non-plated drill files classify as drills from their own attribute
/// (both extended command and comment form) or from `.gbrjob`, and `read_drill_file` sends them
/// to the Gerber drill reader while Excellon files still go to `read_excellon`.
#[test]
fn gerber_x2_drill_files_classify_and_read_as_drills() {
    let pth = "%TF.FileFunction,Plated,1,2,PTH,Drill*%\n%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,1.0*%\nD10*\nX5000000Y5000000D03*\nM02*\n";
    let npth = "G04 #@! TF.FileFunction,NonPlated,1,2,NPTH,Drill*\n%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,2.0*%\nD10*\nX10000000Y5000000D03*\nM02*\n";
    let job = r#"{"FilesAttributes": [{"Path": "plain.gbr", "FileFunction": "Plated,1,2,PTH,Drill"}]}"#;
    let plain = "%FSLAX46Y46*%\n%MOMM*%\n%ADD10C,1.5*%\nD10*\nX2000000Y3000000D03*\nM02*\n";
    let s = set(&[("board-PTH-drl.gbr", pth), ("board-NPTH-drl.gbr", npth), ("board.gbrjob", job), ("plain.gbr", plain)]);
    assert_eq!(roles(&s), [("board-PTH-drl.gbr", SetRole::Drill), ("board-NPTH-drl.gbr", SetRole::Drill), ("plain.gbr", SetRole::Drill)]);
    let d_pth = read_drill_file(pth).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(d_pth.hits, [crate::DrillHit { at: solidcraft_values::Vec2::new(5.0, 5.0), diameter: 1.0, plated: Some(true), via: None }]);
    let d_npth = read_drill_file(npth).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(d_npth.hits, [crate::DrillHit { at: solidcraft_values::Vec2::new(10.0, 5.0), diameter: 2.0, plated: Some(false), via: None }]);
    let d_plain = read_drill_file(plain).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(d_plain.hits, [crate::DrillHit { at: solidcraft_values::Vec2::new(2.0, 3.0), diameter: 1.5, plated: None, via: None }]);
    // KiCad Excellon with a `TF.FileFunction,Plated` comment still reads as Excellon,
    // including BOM-prefixed, lowercase, and commented `M48` headers.
    for header in ["M48", "\u{feff}M48", "m48", "M48 ; Excellon header"] {
        let kicad = format!("{header}\n; #@! TF.FileFunction,Plated,1,2,PTH\n{}", &DRILL[4..]);
        let d_exc = read_drill_file(&kicad).unwrap_or_else(|e| panic!("{header:?}: {e}"));
        assert_eq!(d_exc.hits.len(), 1, "{header:?}");
        assert_eq!(d_exc.hits[0].diameter, 0.8, "{header:?}");
    }
    // Job file plating is retained on `SetFile` for drill layers without an in-file attribute.
    let npth_job = r#"{"FilesAttributes": [{"Path": "plain.gbr", "FileFunction": "NonPlated,1,2,NPTH,Drill"}]}"#;
    let s_npth = set(&[("board.gbrjob", npth_job), ("plain.gbr", plain)]);
    assert_eq!(s_npth.file("plain.gbr").and_then(|f| f.plated), Some(false));
}

/// Bytes that are not a zip, a bad job file or binary files are refused or left out, never a panic.
#[test]
fn hostile_sets_never_panic() {
    assert!(zip_entries(b"PK\x03\x04garbage").is_err());
    assert!(zip_entries(&[]).is_err());
    let s = set(&[("a.gbrjob", "{\"GeneralSpecs\": {\"BoardThickness\": -1, \"Finish\": 7}, \"FilesAttributes\": 3}"), ("b.gbr", "%FS\0")]);
    assert!(s.files.is_empty() && s.job == Some(BoardJob::default()));
}
