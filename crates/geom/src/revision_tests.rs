use serde_json::json;

use super::*;
use crate::prelude::*;
use solidcore_record::Vec2;

/// A fresh id, as the design's random ids are: never one handed out before in this run.
fn fresh() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1 << 40);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Adds a row with a fresh id: its id.
fn add(record: &mut RevisionRecord, sheet: Option<u64>) -> Result<u64> {
    let id = fresh();
    record.add(sheet, id).map(|()| id)
}

/// Adds a tag with a fresh id: its id.
fn add_tag(record: &mut RevisionRecord, row: u64) -> Result<u64> {
    let id = fresh();
    record.add_tag(row, id, 77, [10.0, 20.0]).map(|()| id)
}

fn labels(record: &RevisionRecord) -> Vec<&str> {
    record.rows().iter().map(|r| r.revision.as_str()).collect()
}

/// Revisions are numbered, never lettered: 1, 2, 3, or from 0. A record in letters is refused.
#[test]
fn revisions_are_numbered_from_1_or_0() {
    let mut record = RevisionRecord::default();
    for _ in 0..3 {
        add(&mut record, None).unwrap();
    }
    assert_eq!(labels(&record), ["1", "2", "3"]);
    let mut zero = RevisionRecord { numbering: Numbering { start: 0 }, ..RevisionRecord::default() };
    add(&mut zero, None).unwrap();
    add(&mut zero, None).unwrap();
    assert_eq!(labels(&zero), ["0", "1"]);
    let lettered = serde_json::from_value::<RevisionRecord>(json!({"numbering": "letters", "rows": []}));
    assert!(lettered.is_err());
}

/// An issued revision is never given out again: the next follows the highest number, typed or
/// given, and past `u64` nothing is given out.
#[test]
fn the_next_revision_is_never_one_given_out_before() {
    let mut record = RevisionRecord::default();
    let a = add(&mut record, None).unwrap();
    record.set(a, Field::Revision, "7").unwrap();
    add(&mut record, None).unwrap();
    assert_eq!(labels(&record), ["7", "8"]);
    let mut numbered = RevisionRecord::default();
    let first = add(&mut numbered, None).unwrap();
    numbered.set(first, Field::Revision, &(u64::MAX - 1).to_string()).unwrap();
    add(&mut numbered, None).unwrap();
    assert_eq!(numbered.rows()[1].revision, u64::MAX.to_string());
    assert_eq!(add(&mut numbered, None).unwrap_err().0, "no revision follows the highest one");
}

#[test]
fn a_row_is_added_with_its_revision_only_and_typed_text_is_kept() {
    let mut record = RevisionRecord::default();
    let a = add(&mut record, None).unwrap();
    let row = &record.rows()[0];
    assert_eq!(
        (row.revision.as_str(), row.description.as_str(), row.designer.as_str(), row.checker.as_str(), row.date.as_str()),
        ("1", "", "", "", "")
    );
    record.set(a, Field::Description, "First issue\nfor tender").unwrap();
    record.set(a, Field::Checker, "J. Smith").unwrap();
    // A typed revision is kept, and the next follows it.
    record.set(a, Field::Revision, "3").unwrap();
    add(&mut record, None).unwrap();
    assert_eq!(record.rows()[1].revision, "4");
    // Typed text that isn't a number is kept, and doesn't move the next one.
    let mut numbered = RevisionRecord::default();
    let first = add(&mut numbered, None).unwrap();
    numbered.set(first, Field::Revision, "Issue 1").unwrap();
    add(&mut numbered, None).unwrap();
    assert_eq!(numbered.rows()[1].revision, "1");
    for (field, text, message) in [
        (Field::Revision, "1\n2", "a label is one line of at most 4096 bytes"),
        (Field::Date, "\u{0}", "a cell's text has no control character but a line break"),
        (Field::Description, &"x".repeat(4097), "a cell's text is at most 4096 bytes"),
    ] {
        assert_eq!(record.set(a, field, text), Err(Invalid(message)));
    }
    assert_eq!(record.set(99, Field::Date, "x"), Err(Invalid("no row has that id")));
}

#[test]
fn hiding_and_deleting_keep_the_issued_history() {
    let mut record = RevisionRecord::default();
    let one = add(&mut record, None).unwrap();
    let two = add(&mut record, None).unwrap();
    record.set(one, Field::Description, "First").unwrap();
    record.issue(one, None).unwrap();
    record.set(one, Field::Description, "First, corrected").unwrap();
    record.issue(two, None).unwrap();
    record.hide(one, true).unwrap();
    record.delete(two).unwrap();
    let issued: Vec<_> = record.issued().iter().map(|r| (r.revision.as_str(), r.description.as_str())).collect();
    assert_eq!(issued, [("1", "First"), ("2", "")], "copies as they read when issued");
    // An issued revision is never given out again, though its row is gone.
    add(&mut record, None).unwrap();
    assert_eq!(labels(&record), ["1", "3"]);
    // A deleted row that was never issued gives its revision back.
    let mut fresh = RevisionRecord::default();
    add(&mut fresh, None).unwrap();
    let gone = add(&mut fresh, None).unwrap();
    fresh.delete(gone).unwrap();
    add(&mut fresh, None).unwrap();
    assert_eq!(labels(&fresh), ["1", "2"]);
    // An id in use is refused: a row's, an issued copy's whose row is gone, or a tag's.
    let tag = add_tag(&mut record, one).unwrap();
    for taken in [one, two, tag] {
        assert_eq!(record.add(None, taken), Err(Invalid("that id is taken")), "{taken}");
    }
    assert_eq!(record.add_tag(one, tag, 77, [0.0, 0.0]), Err(Invalid("that id is taken")));
    assert_eq!(record.delete(two), Err(Invalid("no row has that id")));
    assert_eq!(record.issue(two, None), Err(Invalid("no row has that id")));
}

#[test]
fn deleting_a_row_reports_its_tags_which_keep_what_they_showed() {
    let mut record = RevisionRecord::default();
    let one = add(&mut record, None).unwrap();
    let two = add(&mut record, None).unwrap();
    let a = add_tag(&mut record, one).unwrap();
    let b = add_tag(&mut record, two).unwrap();
    let c = add_tag(&mut record, two).unwrap();
    record.tags.iter_mut().find(|t| t.id == c).unwrap().text = Some("2*".into());
    let shown = |record: &RevisionRecord| record.tags().iter().map(|t| record.tag_text(t)).collect::<Vec<_>>();
    assert_eq!(shown(&record), [TagText::Revision("1".into()), TagText::Revision("2".into()), TagText::Override("2*".into())]);
    // A tag follows its row's revision as it is retyped.
    record.set(one, Field::Revision, "1A").unwrap();
    assert_eq!(record.tag_text(&record.tags()[0]), TagText::Revision("1A".into()));
    assert_eq!(record.delete(two).unwrap().tags, [b, c]);
    assert_eq!(shown(&record), [TagText::Revision("1A".into()), TagText::Lost("2".into()), TagText::Lost("2*".into())]);
    assert_eq!(record.tags().len(), 3, "never removed");
    assert_eq!(record.delete(one).unwrap().tags, [a]);
    assert_eq!(add_tag(&mut record, one), Err(Invalid("no row has that id")));
    assert_eq!(record.tags()[0].size_mm, 8.3);
    record.validate().unwrap();
}

#[test]
fn the_title_block_and_the_table_read_the_same_fields() {
    let mut record = RevisionRecord::default();
    let one = add(&mut record, None).unwrap();
    let two = add(&mut record, None).unwrap();
    for (id, designer, date) in [(one, "A. Lee", "2026-10-01"), (two, "B. Ode", "2026-10-26")] {
        record.set(id, Field::Designer, designer).unwrap();
        record.set(id, Field::Date, date).unwrap();
    }
    // The newest row, hidden or not, answers a title block's revision keys.
    record.hide(two, true).unwrap();
    let newest = record.newest(None).unwrap();
    assert_eq!((newest.field("revision"), newest.field("designer"), newest.field("date")), (Some("2"), Some("B. Ode"), Some("2026-10-26")));
    assert_eq!(newest.field("checker"), Some(""), "nothing filled in for a person");
    assert_eq!(newest.field("mass"), None);
    // The table shows the rows not hidden, each field by the same function.
    let rows = record.table_rows(None);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, crate::ids::encode(one));
    for f in Field::ALL {
        assert_eq!(rows[0].fields.get(f.key()).map(String::as_str), record.rows()[0].field(f.key()));
    }
    // Laid out by the sheet table: five columns, the heading at the top.
    let layout = table().layout(&rows, Vec2::new(400.0, 280.0), &|t, cap| t.chars().count() as f64 * 0.6 * cap).unwrap();
    let headings: Vec<_> = layout.heading.cells.iter().map(|c| c.lines[0].text.as_str()).collect();
    assert_eq!(headings, ["Revision", "Description", "Designer", "Checker", "Date"]);
    let row: Vec<_> = layout.rows[0].cells.iter().map(|c| c.lines.first().map_or("", |l| l.text.as_str())).collect();
    assert_eq!(row, ["1", "", "A. Lee", "", "2026-10-01"]);
    assert!(layout.heading.rect.min.y > layout.rows[0].rect.min.y);
}

#[test]
fn a_record_per_sheet_numbers_each_sheet_apart() {
    let mut record = RevisionRecord { per_sheet: true, ..RevisionRecord::default() };
    for sheet in [1, 1, 2, 1] {
        add(&mut record, Some(sheet)).unwrap();
    }
    assert_eq!(labels(&record), ["1", "2", "1", "3"]);
    assert_eq!(record.newest(Some(2)).unwrap().revision, "1");
    assert_eq!(record.newest(Some(9)), None);
    assert_eq!(record.table_rows(Some(1)).len(), 3);
    assert_eq!(add(&mut record, None), Err(Invalid("a row has a sheet when the record is kept per sheet, and only then")));
    assert_eq!(add(&mut RevisionRecord::default(), Some(1)), Err(Invalid("a row has a sheet when the record is kept per sheet, and only then")));
}

#[test]
fn a_record_round_trips_through_json_and_damaged_ones_are_refused() {
    let mut record = RevisionRecord { numbering: Numbering { start: 0 }, ..RevisionRecord::default() };
    let a = add(&mut record, None).unwrap();
    let b = add(&mut record, None).unwrap();
    let version = |change: &str| ModelVersion { path: "parts/bracket.solidcraft".into(), change: change.into() };
    record.issue(a, None).unwrap();
    record.issue(b, Some(version("3f2a9c1e"))).unwrap();
    add_tag(&mut record, a).unwrap();
    // The issued copies keep the model version they were issued against; the row has none.
    let versions: Vec<_> = record.issued().iter().map(|r| r.model_version.clone()).collect();
    assert_eq!((versions, record.rows()[1].model_version.clone()), (vec![None, Some(version("3f2a9c1e"))], None));
    let c = add(&mut record, None).unwrap();
    for bad in [version("x\ny"), ModelVersion { path: "x\ny".into(), change: "c".into() }] {
        assert_eq!(record.issue(c, Some(bad)), Err(Invalid("a label is one line of at most 4096 bytes")));
    }
    assert_eq!(record.issued().len(), 2, "a refused version issues nothing");
    // Once for each row, and its copy is counted with it.
    assert_eq!(record.issue(a, None), Err(Invalid("a row is issued once: make a new revision")));
    assert_eq!(record.ids().filter(|id| *id == a).count(), 1);
    record.delete(a).unwrap();
    assert_eq!(record.ids().filter(|id| *id == a).count(), 1, "the copy keeps its id with its row gone");
    // A tag still bound, beside the one that has lost its row and answers for it itself.
    add_tag(&mut record, b).unwrap();
    let json = serde_json::to_value(&record).unwrap();
    assert_eq!(json["numbering"], json!({"start": 0}));
    let id = json!(crate::ids::encode(a));
    assert_eq!(
        (&json["issued"][0]["id"], &json["tags"][0]["row"], &json["issued"][0]["sheet"]),
        (&id, &id, &json!(null)),
        "ids as every drawing writes them"
    );
    let back: RevisionRecord = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(back, record);
    back.validate().unwrap();
    assert_eq!(serde_json::to_value(RevisionRecord::default()).unwrap()["numbering"], json!({"start": 1}));
    for path in ["", "/rows/0", "/issued/0", "/tags/0"] {
        let mut bad = json.clone();
        bad.pointer_mut(path).unwrap().as_object_mut().unwrap().insert("colour".into(), json!(1));
        assert!(serde_json::from_value::<RevisionRecord>(bad).is_err(), "{path}");
    }
    let damaged = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut v = json.clone();
        change(&mut v);
        serde_json::from_value::<RevisionRecord>(v).unwrap().validate()
    };
    let ids = "each row and tag has its own id";
    for (change, message) in [
        (&(|v: &mut serde_json::Value| v["numbering"] = json!({"start": 2})) as &dyn Fn(&mut serde_json::Value), "numbers start at 0 or 1"),
        (&|v| v["tags"][0]["id"] = v["rows"][0]["id"].clone(), ids),
        (&|v| v["rows"] = json!([v["rows"][0], v["rows"][0]]), ids),
        (&|v| v["rows"][0]["sheet"] = json!(crate::ids::encode(3)), "a row has a sheet when the record is kept per sheet, and only then"),
        (&|v| v["tags"][0]["size_mm"] = json!(0.5), "a tag's side is 1 to 50 mm"),
        (&|v| v["tags"][0]["size_mm"] = json!(50.001), "a tag's side is 1 to 50 mm"),
        (&|v| v["tags"][0]["at"] = json!([6000.0, 0.0]), "a tag is on paper"),
        (&|v| v["tags"][1]["row"] = json!(crate::ids::encode(99)), "a tag is bound to a row"),
        (&|v| v["rows"] = json!([]), "a tag is bound to a row"),
        (&|v| v["rows"][0]["revision"] = json!("A\nB"), "a label is one line of at most 4096 bytes"),
        (&|v| v["issued"][0]["date"] = json!("\u{1}"), "a cell's text has no control character but a line break"),
        (&|v| v["tags"][0]["text"] = json!("x\ny"), "a label is one line of at most 4096 bytes"),
        (&|v| v["issued"][1]["model_version"]["change"] = json!("x\ny"), "a label is one line of at most 4096 bytes"),
        (&|v| v["issued"][1]["id"] = v["issued"][0]["id"].clone(), "a row is issued once"),
        (&|v| v["tags"][0]["id"] = v["issued"][1]["id"].clone(), "each row and tag has its own id"),
        (&|v| v["rows"] = json!(vec![json!({"id": crate::ids::encode(1), "revision": "A"}); 1001]), "a record has at most 1000 rows"),
    ] {
        assert_eq!(damaged(change), Err(Invalid(message)), "{message}");
    }
}

#[test]
fn the_caps_hold() {
    let mut record = RevisionRecord::default();
    for _ in 0..MAX_ROWS {
        add(&mut record, None).unwrap();
    }
    assert_eq!(add(&mut record, None), Err(Invalid("a record has at most 1000 rows")));
    assert_eq!(record.rows().last().unwrap().revision, "1000");
    let first = record.rows()[0].id;
    for _ in 0..MAX_ISSUED {
        add_tag(&mut record, first).unwrap();
    }
    // The copies of rows long deleted, as a record that has lived a while holds them.
    let mut json = serde_json::to_value(&record).unwrap();
    let copy = |i: usize| json!({"id": crate::ids::encode(u64::MAX / 2 + i as u64), "revision": "1"});
    json["issued"] = (0..MAX_ISSUED).map(copy).collect();
    let mut record: RevisionRecord = serde_json::from_value(json).unwrap();
    assert_eq!(record.issue(first, None), Err(Invalid("a record's issued history holds at most 10,000 entries")));
    assert_eq!(add_tag(&mut record, first), Err(Invalid("a record has at most 10,000 tags")));
    record.validate().unwrap();
}

/// A tag's place, size and text keep their rules through an edit, which changes nothing when refused.
#[test]
fn a_tags_edit_keeps_its_rules() {
    let mut record = RevisionRecord::default();
    let row = add(&mut record, None).unwrap();
    let tag = add_tag(&mut record, row).unwrap();
    record.edit_tag(tag, |t| t.at = [100.0, 50.0]).unwrap();
    assert_eq!(record.tags()[0].at, [100.0, 50.0]);
    let before = record.clone();
    for (bad, why) in [
        (&(|t: &mut Tag| t.at = [f64::NAN, 0.0]) as &dyn Fn(&mut Tag), "a tag is on paper"),
        (&|t: &mut Tag| t.at = [0.0, 5001.0], "a tag is on paper"),
        (&|t: &mut Tag| t.sheet = 0, "a tag is on a sheet"),
        (&|t: &mut Tag| t.size_mm = 0.5, "a tag's side is 1 to 50 mm"),
        (&|t: &mut Tag| t.size_mm = f64::INFINITY, "a tag's side is 1 to 50 mm"),
        (&|t: &mut Tag| t.text = Some("x\ny".into()), "a label is one line of at most 4096 bytes"),
    ] {
        assert_eq!(record.edit_tag(tag, |t| bad(t)), Err(Invalid(why)), "{why}");
    }
    assert_eq!(record, before);
    assert_eq!(record.edit_tag(9, |_| ()), Err(Invalid("no tag has that id")));
    assert_eq!(record.delete_tag(9), Err(Invalid("no tag has that id")));
    assert_eq!(record.add_tag(row, fresh(), 77, [f64::INFINITY, 0.0]), Err(Invalid("a tag is on paper")));
    record.delete_tag(tag).unwrap();
    assert!(record.tags().is_empty());
}

const BOX: [[f64; 2]; 4] = [[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]];

/// A cloud's rules, each at its bounds: the corners, paper, the arc size, the least area, a
/// crossing outline, what it is on, its row and its id. The drawing measures its sides and its arcs.
#[test]
fn a_clouds_rules_hold_at_their_bounds() {
    let mut record = RevisionRecord::default();
    let row = add(&mut record, None).unwrap();
    let mut try_add = |points: &[[f64; 2]], arc_mm: f64| record.add_cloud(row, fresh(), CloudOn::Sheet(7), points.to_vec(), arc_mm);
    assert_eq!(try_add(&BOX[..2], 10.0), Err(Invalid("a cloud's outline has 3 to 200 corners")));
    assert_eq!(try_add(&BOX[..3], 10.0), Ok(()));
    let ring =
        |n: usize| (0..n).map(|k| Vec2::from_angle(k as f64 * std::f64::consts::TAU / n as f64) * 100.0).map(|p| [p.x, p.y]).collect::<Vec<_>>();
    assert_eq!(try_add(&ring(200), 1.0), Ok(()));
    assert_eq!(try_add(&ring(201), 1.0), Err(Invalid("a cloud's outline has 3 to 200 corners")));
    assert_eq!(try_add(&[[0.0, 0.0], [f64::NAN, 0.0], [0.0, 5.0]], 10.0), Err(Invalid("a cloud is on paper")));
    assert_eq!(try_add(&[[0.0, 0.0], [5000.1, 0.0], [0.0, 5.0]], 10.0), Err(Invalid("a cloud is on paper")));
    for (arc_mm, ok) in [(0.99, false), (1.0, true), (50.0, true), (50.01, false), (f64::NAN, false), (f64::INFINITY, false)] {
        let added = try_add(&BOX, arc_mm);
        assert_eq!(added.is_ok(), ok, "{arc_mm}: {added:?}");
    }
    // A sliver 100 mm long closes 50 mm² per mm of height: 0.019 mm high is 0.95 mm².
    assert_eq!(try_add(&[[0.0, 0.0], [100.0, 0.0], [50.0, 0.019]], 10.0), Err(Invalid("a cloud closes at least 1 mm²")));
    assert_eq!(try_add(&[[0.0, 0.0], [100.0, 0.0], [50.0, 0.0200001]], 10.0), Ok(()));
    assert_eq!(try_add(&[[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]], 10.0), Err(Invalid("a cloud closes at least 1 mm²")));
    // Its first side, y = x, and its third, (20, 0) to (0, 30), cross at (12, 12); it closes 100 mm².
    let bow_tie = [[0.0, 0.0], [20.0, 20.0], [20.0, 0.0], [0.0, 30.0]];
    assert_eq!(try_add(&bow_tie, 10.0), Err(Invalid("a cloud's outline never crosses itself")));
    assert_eq!(record.add_cloud(row, fresh(), CloudOn::View(0), BOX.to_vec(), 10.0), Err(Invalid("a cloud is on a sheet or a view")));
    assert_eq!(record.add_cloud(fresh(), fresh(), CloudOn::Sheet(7), BOX.to_vec(), 10.0), Err(Invalid("no row has that id")));
    assert_eq!(record.add_cloud(row, row, CloudOn::Sheet(7), BOX.to_vec(), 10.0), Err(Invalid("that id is taken")));
    record.validate().unwrap();
}

/// A row's delete leaves its clouds showing the revision they had. An edit keeps a cloud's rules.
/// A cloud's id is its own. A record with clouds round-trips, and one with none writes none.
#[test]
fn a_rows_delete_leaves_its_clouds_and_edits_keep_their_rules() {
    let mut record = RevisionRecord::default();
    let one = add(&mut record, None).unwrap();
    let two = add(&mut record, None).unwrap();
    assert!(serde_json::to_value(&record).unwrap().get("clouds").is_none(), "none written while there are none");
    let (a, b) = (fresh(), fresh());
    record.add_cloud(one, a, CloudOn::Sheet(7), BOX.to_vec(), 10.0).unwrap();
    record.add_cloud(two, b, CloudOn::View(8), BOX.to_vec(), 5.0).unwrap();
    assert_eq!(record.add_tag(one, a, 77, [0.0, 0.0]), Err(Invalid("that id is taken")));
    assert_eq!(record.add(None, b), Err(Invalid("that id is taken")));
    assert_eq!(record.cloud_text(&record.clouds()[1]), TagText::Revision("2".into()));
    let lost = record.delete(two).unwrap();
    assert_eq!((lost.tags, lost.clouds), (vec![], vec![b]));
    assert_eq!(record.cloud_text(&record.clouds()[1]), TagText::Lost("2".into()));
    record.validate().unwrap();
    // An edit that breaks a rule leaves the cloud as it was.
    assert_eq!(record.edit_cloud(a, |c| c.points.truncate(2)), Err(Invalid("a cloud's outline has 3 to 200 corners")));
    assert_eq!(record.clouds()[0].points.len(), 4);
    record.edit_cloud(a, |c| c.arc_mm = 20.0).unwrap();
    assert_eq!(record.edit_cloud(9, |_| {}), Err(Invalid("no cloud has that id")));
    let json = serde_json::to_value(&record).unwrap();
    assert_eq!(json["clouds"][1]["on"], json!({"view": crate::ids::encode(8)}));
    let back: RevisionRecord = serde_json::from_value(json).unwrap();
    assert_eq!(back, record);
    record.delete_clouds(&[a]);
    assert_eq!(record.delete_cloud(a), Err(Invalid("no cloud has that id")));
    record.delete_cloud(b).unwrap();
    assert!(record.clouds().is_empty());
}

/// Random corners, crossing or not, of any size and arc size: the rules decide without a panic. The
/// arcs of those kept are the drawing's paper code's, fuzzed there.
#[test]
fn fuzzed_clouds_never_panic_the_rules() {
    use crate::bspline::tests::Lcg;
    let mut rng = Lcg(0xc10d);
    const NUMBERS: [f64; 8] = [0.0, -1.0, 1e-300, 0.05, 4999.0, 5001.0, f64::NAN, f64::INFINITY];
    let mut kept = 0;
    for round in 0..3000 {
        let n = [0, 1, 2, 3, 4, 7, 50, 201][round % 8];
        let number = |rng: &mut Lcg| if round % 5 == 0 { NUMBERS[(rng.unit() * 8.0) as usize % 8] } else { rng.unit() * 100.0 };
        let points: Vec<[f64; 2]> = (0..n).map(|_| [number(&mut rng), number(&mut rng)]).collect();
        let arc_mm = [0.5, 1.0, 10.0, 50.0, f64::NAN][round % 5];
        let cloud = Cloud { id: 1, row: 2, on: CloudOn::View(3), points, arc_mm, lost: None };
        kept += usize::from(cloud.check().is_ok());
    }
    assert!(kept > 0, "some outlines are kept");
}
