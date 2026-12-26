use std::path::{Path, PathBuf};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};

use super::{CheckStepParams, StepCheckResult, StepCheckRowId, StepCheckStatus, StepFileCheck};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

/// What a file states for one of its parts.
struct Stated {
    part: &'static str,
    volume: Option<f64>,
    area: Option<f64>,
    centre: Option<[f64; 3]>,
}

/// The plate of [`frame`], 40 × 4 × 20 from the origin: 40 · 4 · 20 = 3200 mm³,
/// 2 (160 + 800 + 80) = 2080 mm² and its centre at half of each side.
const PLATE: Stated = Stated { part: "Plate", volume: Some(3200.0), area: Some(2080.0), centre: Some([20.0, 2.0, 10.0]) };
/// Its posts, 4 × 30 × 4: 480 mm³ and 2 (120 + 16 + 120) = 512 mm².
const POST: Stated = Stated { part: "Post", volume: Some(480.0), area: Some(512.0), centre: Some([2.0, 15.0, 2.0]) };

fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-check-step-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    dir
}

/// SolidCraft's own export of an assembly: a plate and two posts, which are one part placed twice.
/// The writer states no check values.
fn frame() -> String {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 4.0, 20.0)).unwrap();
    let post = box_solid(Vec3::ZERO, Vec3::new(4.0, 30.0, 4.0)).unwrap();
    let at = |x: f64, y: f64, z: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]];
    let part = |name: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: name.into(), body, color: None }],
        children: Vec::new(),
    };
    let assembly = ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: "Frame".into(),
        bodies: Vec::new(),
        children: vec![(1, at(0.0, 0.0, 0.0), "Plate-1".into()), (2, at(10.0, 4.0, 8.0), "Post-1".into()), (2, at(26.0, 4.0, 8.0), "Post-2".into())],
    };
    step_export_products(&[assembly, part("Plate", &plate), part("Post", &post)], 0, &StepHeader::default()).unwrap_or_else(|e| panic!("{e}"))
}

/// `text` with the validation properties another program would write for `parts` added to it.
fn stating(text: &str, parts: &[Stated]) -> String {
    // From the product to its formation, its definition and its shape: each names the one before.
    let id = |needle: &str, last: &str| -> String {
        let found = |l: &&str| l.split_once('=').is_some_and(|(_, e)| e.trim_start().starts_with(needle) && e.contains(last));
        let line = text.lines().find(found).unwrap_or_else(|| panic!("no {needle} with {last} in {text}"));
        line.split('=').next().unwrap_or_default().trim().to_string()
    };
    let mut added = String::from(
        "#90000=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#90001))REPRESENTATION_CONTEXT('',''));\n#90001=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n\
         #90002=DERIVED_UNIT((#90003));\n#90003=DERIVED_UNIT_ELEMENT(#90001,3.);\n\
         #90004=DERIVED_UNIT((#90005));\n#90005=DERIVED_UNIT_ELEMENT(#90001,2.);\n",
    );
    for (n, stated) in parts.iter().enumerate() {
        let product = id("PRODUCT(", &format!("'{}'", stated.part));
        let formation = id("PRODUCT_DEFINITION_FORMATION(", &format!(",{product})"));
        let definition = id("PRODUCT_DEFINITION(", &format!(",{formation},"));
        let shape = id("PRODUCT_DEFINITION_SHAPE(", &format!(",{definition})"));
        let at = 90010 + 10 * n;
        let mut items = Vec::new();
        if let Some(volume) = stated.volume {
            items.push((at + 3, format!("MEASURE_REPRESENTATION_ITEM('volume measure',VOLUME_MEASURE({volume:?}),#90002)")));
        }
        if let Some(area) = stated.area {
            items.push((at + 4, format!("MEASURE_REPRESENTATION_ITEM('surface area measure',AREA_MEASURE({area:?}),#90004)")));
        }
        if let Some([x, y, z]) = stated.centre {
            items.push((at + 5, format!("CARTESIAN_POINT('centre point',({x:?},{y:?},{z:?}))")));
        }
        let list = items.iter().map(|(id, _)| format!("#{id}")).collect::<Vec<_>>().join(",");
        added += &format!(
            "#{at}=PROPERTY_DEFINITION('geometric validation property','',{shape});\n#{}=REPRESENTATION('',({list}),#90000);\n\
             #{}=PROPERTY_DEFINITION_REPRESENTATION(#{at},#{});\n",
            at + 1,
            at + 2,
            at + 1
        );
        for (id, item) in items {
            added += &format!("#{id}={item};\n");
        }
    }
    let end = text.rfind("ENDSEC;").unwrap_or_else(|| panic!("{text}"));
    format!("{}{added}{}", &text[..end], &text[end..])
}

/// `text` with the first face of its first closed shell taken out of the shell's list.
fn without_a_face(text: &str) -> String {
    let shell = text.find("CLOSED_SHELL(").unwrap_or_else(|| panic!("{text}"));
    let list = shell + text[shell..].find("(#").unwrap_or_else(|| panic!("{text}")) + 1;
    let next = list + text[list..].find(',').unwrap_or_else(|| panic!("{text}")) + 1;
    format!("{}{}", &text[..list], &text[next..])
}

/// The command's reply for a file holding `text`, which matches its schema.
fn check(s: &mut Session, dir: &Path, text: &str) -> StepFileCheck {
    let path = dir.join("checked.step");
    std::fs::write(&path, text).unwrap_or_else(|e| panic!("{e}"));
    let reply = s.execute("file.check_step", &json!({"path": path.to_string_lossy()})).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<StepFileCheck>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, &reply), "{reply} doesn't match {schema}");
    let report: StepFileCheck = serde_json::from_value(reply).unwrap_or_else(|e| panic!("{e}"));
    let ids: Vec<_> = report.rows.iter().map(|r| r.id).collect();
    use StepCheckRowId::{Assemblies, Centre, Design, Edition, Readable, Records, SurfaceArea, Tolerances, Volume};
    assert_eq!(ids, [Readable, Edition, Volume, SurfaceArea, Centre, Records, Assemblies, Tolerances, Design], "every report has every row");
    // What nothing checks yet says so in every report, and the result names it.
    for row in &report.rows[5..] {
        assert!(row.status == StepCheckStatus::NotCheckedYet && row.text.starts_with("Not checked yet: "), "{row:?}");
    }
    let yet = "Not checked yet: records, assemblies, tolerances, comparison with the open design.";
    assert!(report.text.contains(yet) && report.text.contains("second program"), "{}", report.text);
    report
}

fn strict() -> Session {
    Session { param_check: ParamCheck::Strict, ..Session::default() }
}

/// The status of the rows that are checked: readable, edition, volume, surface area, centre.
fn statuses(report: &StepFileCheck) -> [StepCheckStatus; 5] {
    std::array::from_fn(|i| report.rows[i].status)
}

/// A row's parts, parts with a value, and values that match, differ and were not checked.
fn counts(report: &StepFileCheck, row: usize) -> [usize; 5] {
    let v = report.rows[row].values.as_ref().unwrap_or_else(|| panic!("{:?}", report.rows[row]));
    [v.parts, v.parts_with_value, v.matches, v.differs, v.not_checked]
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<CheckStepParams>(), &["path"]);
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("file.check_step", json!({})),
        ("file.check_step", json!({"path": ""})),
        ("file.check_step", json!({"path": "  "})),
        ("file.check_step", json!({"path": 5})),
        ("file.check_step", json!({"path": null})),
        ("file.check_step", json!({"path": "no/such/file.step"})),
        ("file.check_step", json!({"path": "x".repeat(4096)})),
    ]);
}

/// SolidCraft's own export with the values another program would state for it: each part's match,
/// a part placed twice counts once, and the result promises no more than the rows that were
/// checked. The report is about the bytes there are now, not about an earlier read of the file.
#[test]
fn a_file_whose_check_values_match_can_be_checked_again() {
    let dir = folder("match");
    let mut s = strict();
    let text = stating(&frame(), &[PLATE, POST]);
    let report = check(&mut s, &dir, &text);
    assert_eq!(report.result, StepCheckResult::CanBeCheckedAgain, "{report:?}");
    assert_eq!(statuses(&report), [StepCheckStatus::Passed; 5], "{report:?}");
    for row in 2..5 {
        assert_eq!(counts(&report, row), [2, 2, 2, 0, 0], "{report:?}");
        let values = report.rows[row].values.as_ref().unwrap();
        assert!((values.limit_percent - 0.1).abs() < 1e-12, "{values:?}");
        // The parts are boxes, whose figures are exact.
        assert!(values.largest_deviation.as_ref().unwrap().percent.unwrap() < 1e-9, "{values:?}");
    }
    assert_eq!((report.protocol.as_deref(), report.edition), (Some("AP242"), Some(1)), "the edition the writer declares");
    let checks = report.checks.as_ref().unwrap();
    assert_eq!((checks.matches, checks.differs, checks.not_checked, checks.not_stated), (6, 0, 0, 1), "the assembly has no values");
    let said = "The file states the volume of 2 of 2 parts: 2 values match within 0.1 %. The largest deviation is ";
    assert!(report.rows[2].text.starts_with(said), "{}", report.rows[2].text);

    // The same path, with a volume 2 % too large: 480 · 1.02.
    let large = check(&mut s, &dir, &stating(&frame(), &[PLATE, Stated { volume: Some(489.6), ..POST }]));
    assert_ne!(large.content_sha256, report.content_sha256);
    use StepCheckStatus::{Failed, Passed};
    assert_eq!((large.result, statuses(&large)), (StepCheckResult::Failed, [Passed, Passed, Failed, Passed, Passed]), "{large:?}");
    assert_eq!(counts(&large, 2), [2, 2, 1, 1, 0], "{large:?}");
    let off = large.rows[2].values.as_ref().unwrap().largest_deviation.as_ref().unwrap();
    assert_eq!(off.path, ["Frame", "Post"]);
    // 9.6 of the 489.6 the file states.
    assert!((off.deviation - 9.6).abs() < 1e-6 && (off.percent.unwrap() - 100.0 * 9.6 / 489.6).abs() < 1e-6, "{off:?}");
    assert!(large.text.starts_with("The check failed: volume."), "{}", large.text);
}

/// The acceptance test of #40826: a face taken out of the file leaves its part open, so the part
/// has no volume, area or centre to match, and the check fails.
#[test]
fn a_file_with_a_face_removed_fails() {
    let dir = folder("face");
    let report = check(&mut strict(), &dir, &without_a_face(&stating(&frame(), &[PLATE, POST])));
    use StepCheckStatus::{Failed, Passed};
    assert_eq!((report.result, statuses(&report)), (StepCheckResult::Failed, [Failed, Passed, Failed, Failed, Failed]), "{report:?}");
    for row in 2..5 {
        assert_eq!(counts(&report, row), [2, 2, 1, 0, 1], "one of the two parts is still whole: {report:?}");
        assert!(report.rows[row].text.contains("did not come in whole"), "{report:?}");
    }
}

/// A body the file lists and does not hold, or holds as a solid of a kind that isn't read, is a
/// body that didn't come in: the check fails and names the part. That part counts, with nothing
/// stated for it, though nothing of it was read.
#[test]
fn a_file_that_lost_a_body_fails() {
    let dir = folder("lost");
    let mut s = strict();
    let good = stating(&frame(), &[PLATE]);
    let without = |entity: &str| -> String {
        let kept: Vec<&str> = good.lines().filter(|l| !l.contains(entity)).collect();
        assert_eq!(kept.len() + 1, good.lines().count(), "one {entity}");
        kept.join("\n")
    };
    let solid = "MANIFOLD_SOLID_BREP('Post',";
    for (text, why) in [
        (without(solid), "it lists are missing"),
        (without("ADVANCED_BREP_SHAPE_REPRESENTATION('Post',"), "it is missing"),
        (good.replace(solid, "CSG_SOLID('Post',"), "given as CSG_SOLID"),
    ] {
        let report = check(&mut s, &dir, &text);
        use StepCheckStatus::{Failed, Incomplete, Passed};
        let expected = [Failed, Passed, Incomplete, Incomplete, Incomplete];
        assert_eq!((report.result, statuses(&report)), (StepCheckResult::Failed, expected), "{report:?}");
        assert!(report.rows[0].text.contains("'Post'") && report.rows[0].text.contains(why), "{report:?}");
        for row in 2..5 {
            assert_eq!(counts(&report, row), [2, 1, 1, 0, 0], "{report:?}");
        }
    }
}

/// A file that states no values has nothing to match, and the report never says that it does.
#[test]
fn a_file_without_check_values_never_matches() {
    let dir = folder("none");
    let mut s = strict();
    let report = check(&mut s, &dir, &frame());
    use StepCheckStatus::{Failed, NoCheckValues, Passed};
    assert_eq!(report.result, StepCheckResult::NoCheckValues, "{report:?}");
    assert_eq!(statuses(&report), [Passed, Passed, NoCheckValues, NoCheckValues, NoCheckValues], "{report:?}");
    assert!(report.text.starts_with("No check values: ") && !report.text.contains("match"), "{}", report.text);
    for row in 2..5 {
        assert_eq!(counts(&report, row), [2, 0, 0, 0, 0], "{report:?}");
        assert!(report.rows[row].text.starts_with("No check values: "), "{report:?}");
    }
    // Without values the missing face shows in the read alone, and that is enough to fail.
    let open = check(&mut s, &dir, &without_a_face(&frame()));
    assert_eq!((open.result, open.rows[0].status, open.rows[2].status), (StepCheckResult::Failed, Failed, NoCheckValues), "{open:?}");
}

/// Values for some of the parts, or only some of the values, are no whole check: the rows say for
/// how many parts, and the result says that something is left.
#[test]
fn a_file_with_some_check_values_is_incomplete() {
    let dir = folder("some");
    let mut s = strict();
    use StepCheckStatus::{Incomplete, NoCheckValues, Passed};
    let one = check(&mut s, &dir, &stating(&frame(), &[POST]));
    assert_eq!((one.result, statuses(&one)), (StepCheckResult::Incomplete, [Passed, Passed, Incomplete, Incomplete, Incomplete]), "{one:?}");
    assert_eq!(counts(&one, 2), [2, 1, 1, 0, 0], "{one:?}");
    assert!(one.rows[2].text.starts_with("The file states the volume of 1 of 2 parts: 1 value matches within 0.1 %."), "{one:?}");

    let volumes = [Stated { area: None, centre: None, ..PLATE }, Stated { area: None, centre: None, ..POST }];
    let volumes = check(&mut s, &dir, &stating(&frame(), &volumes));
    let expected = [Passed, Passed, Passed, NoCheckValues, NoCheckValues];
    assert_eq!((volumes.result, statuses(&volumes)), (StepCheckResult::Incomplete, expected), "{volumes:?}");
    assert!(volumes.text.contains("surface area, centre."), "{}", volumes.text);

    // An edition no one knows, with every value right.
    let text = stating(&frame(), &[PLATE, POST]).replace("442 1 1 4", "442 99 1 4");
    let unknown = check(&mut s, &dir, &text);
    assert_eq!((unknown.result, statuses(&unknown)), (StepCheckResult::Incomplete, [Passed, Incomplete, Passed, Passed, Passed]), "{unknown:?}");
    assert_eq!((unknown.protocol.as_deref(), unknown.edition), (Some("AP242"), None));
}

/// A file of closed surfaces, whose area and centre match, has no solid and so no volume to check:
/// the result doesn't say that the volume of every part matches.
#[test]
fn a_file_without_a_solid_is_incomplete() {
    let dir = folder("surfaces");
    let mut text = stating(&frame(), &[Stated { volume: None, ..PLATE }, Stated { volume: None, ..POST }])
        .replace("'surface area measure'", "'independent surface area measure'")
        .replace("'centre point'", "'surface centre point'");
    for part in ["Plate", "Post"] {
        let solid = format!("MANIFOLD_SOLID_BREP('{part}',");
        let at = text.find(&solid).unwrap_or_else(|| panic!("no {solid} in {text}"));
        let shell = at + solid.len();
        let end = shell + text[shell..].find(')').unwrap();
        text = format!("{}SHELL_BASED_SURFACE_MODEL('{part}',({}){}", &text[..at], &text[shell..end], &text[end..]);
    }
    let report = check(&mut strict(), &dir, &text);
    use StepCheckStatus::{NotChecked, Passed};
    assert_eq!((report.result, statuses(&report)), (StepCheckResult::Incomplete, [Passed, Passed, NotChecked, Passed, Passed]), "{report:?}");
    assert_eq!((counts(&report, 2), counts(&report, 3)), ([0; 5], [2, 2, 2, 0, 0]), "{report:?}");
    assert!(report.text.contains("not for every part: volume.") && !report.text.contains("match"), "{}", report.text);
}

/// A value that wasn't read may be any: no row passes, or says that the file states none, as long
/// as there is one. That goes for an entry that is no reference or leads nowhere, for a property
/// without its values, and for what comes after the most values that are read.
#[test]
fn a_value_that_was_not_read_is_never_said_to_be_none() {
    let dir = folder("unread");
    let mut s = strict();
    use StepCheckStatus::{Incomplete, Passed};
    let unread = [Passed, Passed, Incomplete, Incomplete, Incomplete];
    let good = stating(&frame(), &[PLATE, POST]);
    let nothing = Stated { part: "Plate", volume: None, area: None, centre: None };
    let bare = stating(&frame(), &[nothing]);
    for (from, to, matches) in [
        (&good, "(#90013,#90014,#90015,7.)", 6),
        (&good, "(#90013,#90014,#90015,#99999)", 6),
        (&bare, "(7.)", 0),
        (&bare, "(#99999)", 0),
        (&bare, "()", 0),
    ] {
        let list = if matches > 0 { "(#90013,#90014,#90015)" } else { "()" };
        let text = from.replace(&format!("#90011=REPRESENTATION('',{list},"), &format!("#90011=REPRESENTATION('',{to},"));
        let report = check(&mut s, &dir, &text);
        assert_eq!((report.result, statuses(&report)), (StepCheckResult::Incomplete, unread), "{to}: {report:?}");
        assert!(report.rows[2].text.ends_with(" The file has check values that were not read, and a volume may be one of them."), "{report:?}");
        let checks = report.checks.as_ref().unwrap();
        assert_eq!((checks.matches, checks.differs, checks.not_checked), (matches, 0, 1), "{to}: {report:?}");
    }

    // The most figures kept are 50,000, here all centres: the volume and the area come after them.
    let ids = 100_000..150_000;
    let list: String = ids.clone().map(|id| format!("#{id},")).collect();
    let points: String = ids.map(|id| format!("#{id}=CARTESIAN_POINT('centre point',(20.,2.,10.));\n")).collect();
    let text = good.replace("(#90013,#90014,#90015)", &format!("({list}#90013,#90014)")).replace("#90010=", &format!("{points}#90010="));
    let long = check(&mut s, &dir, &text);
    assert_eq!((long.result, statuses(&long)), (StepCheckResult::Incomplete, unread), "{:?}", long.rows);
    let said = "No volume was read for any part. The file has check values that were not read, and a volume may be one of them.";
    assert_eq!(long.rows[2].text, said);
    assert_eq!(counts(&long, 2), [2, 0, 0, 0, 0], "{:?}", long.rows);
}

/// A STEP file is known by the start the reader takes: comments and white space may stand before
/// its first keyword, and before the semicolon after it.
#[test]
fn a_file_with_a_comment_before_its_header_is_a_step_file() {
    let dir = folder("start");
    let mut s = strict();
    let good = stating(&frame(), &[PLATE, POST]);
    for start in ["ISO-10303-21 ;", "/* sent by a supplier */\nISO-10303-21;", "\u{feff} ISO-10303-21\n/* */;", "iso-10303-21;"] {
        let report = check(&mut s, &dir, &good.replacen("ISO-10303-21;", start, 1));
        assert_eq!(report.result, StepCheckResult::CanBeCheckedAgain, "{start:?}: {report:?}");
    }
}

/// A damaged file gets a report, never a crash and never a good result; what is no STEP file, or
/// isn't there, is refused.
#[test]
fn a_damaged_file_gets_a_report_and_no_crash() {
    let dir = folder("damaged");
    let mut s = strict();
    let good = stating(&frame(), &[PLATE, POST]);
    let end = good.rfind("ENDSEC;").unwrap_or_else(|| panic!("{good}"));
    let mut damaged: Vec<String> = [20, good.len() / 4, good.len() / 2, end - 7].iter().map(|at| good[..*at].to_owned()).collect();
    damaged.push(good.replace("ADVANCED_FACE(", "ADVANCED_FACE(("));
    damaged.push(good.replace("CARTESIAN_POINT('',(", "CARTESIAN_POINT('',(1e999,"));
    damaged.push(good.replace("CLOSED_SHELL(", "CLOSED_SHELL_(("));
    damaged.push(good.replace("MANIFOLD_SOLID_BREP(", "NO_SUCH_THING("));
    damaged.push("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n".into());
    for text in &damaged {
        let report = check(&mut s, &dir, text);
        assert!(report.result == StepCheckResult::Failed && report.rows[0].status == StepCheckStatus::Failed, "{report:?}");
    }
    // Nothing of an unread file is said to be checked.
    let cut = check(&mut s, &dir, &damaged[1]);
    assert_eq!(statuses(&cut)[1..], [StepCheckStatus::NotChecked; 4], "{cut:?}");
    assert!(cut.checks.is_none() && cut.rows[0].text.starts_with("The file could not be read: "), "{cut:?}");

    let mut refused = |path: &Path| s.execute("file.check_step", &json!({"path": path.to_string_lossy()})).unwrap_err().to_string();
    for (name, bytes) in [("empty.step", &b""[..]), ("text.step", b"solid block\nendsolid block\n"), ("bytes.step", &[0xff, 0x00, 0x80, 0x1b])] {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{e}"));
        assert!(refused(&path).contains("not a STEP file"), "{name}: {}", refused(&path));
    }
    assert!(refused(&dir.join("gone.step")).contains("gone.step"));
}

/// The check reads nothing of the open design, so a model that a drag has left behind its sketch is
/// not worked out for it.
#[test]
fn a_model_left_stale_is_not_evaluated() {
    let dir = folder("stale");
    let mut s = strict();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [25, 20]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 5})),
        ("sketch.edit", json!({"sketch": "Sketch1", "restore_marker": false})),
        ("sketch.drag", json!({"entity": "l1.start", "from": [5, 5], "to": [4, 5], "live": true})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    assert!(s.model.is_stale());
    s.evaluations = 0;
    check(&mut s, &dir, &frame());
    assert_eq!((s.model.is_stale(), s.evaluations), (true, 0));
}

/// The check leaves the open design as it is, whatever the file is: its features, its undo and redo
/// lists, whether it counts as changed, its file and its selection.
#[test]
fn the_open_design_stays_as_it_is() {
    let dir = folder("design");
    let mut s = strict();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "corner": [0, 0, 0]}));
    let design = dir.join("block.sc").to_string_lossy().to_string();
    run(&mut s, "file.save_as", json!({"path": design}));
    let export = dir.join("export.step");
    run(&mut s, "file.export_step", json!({"path": export.to_string_lossy()}));
    let export = std::fs::read_to_string(&export).unwrap_or_else(|e| panic!("{e}"));

    let state = |s: &Session| (s.doc.clone(), s.undo.len(), s.redo.len(), s.is_dirty(), s.revision, s.path.clone(), s.selection.clone());
    for edited in [false, true] {
        if edited {
            run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
            run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
            run(&mut s, "edit.undo", json!({}));
        }
        let before = state(&s);
        assert_eq!((before.3, before.2 > 0), (edited, edited), "saved, or changed since with a step to redo");
        for text in [export.clone(), stating(&frame(), &[PLATE, POST]), without_a_face(&frame()), "ISO-10303-21;\nDATA;".into()] {
            check(&mut s, &dir, &text);
            assert!(state(&s) == before, "the check changed the open design");
        }
        assert!(s.execute("file.check_step", &json!({"path": design})).is_err(), "a design is no STEP file");
        assert!(state(&s) == before, "a refused check changed the open design");
    }
}
