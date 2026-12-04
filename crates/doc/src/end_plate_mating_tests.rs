use super::*;
use crate::end_cap::Direction;
use crate::end_plate::tests::{add_member, bounds, connector, e, end_at, rect, tube, tube_doc};
use crate::end_plate::{End, Hole, Mating, Plate, end_frame};
use serde_json::json;

/// An I-beam column section, 200 deep and wide, web 8, flanges 12 (root radius 8).
fn column() -> serde_json::Value {
    json!({"kind": "i_beam", "height": "200", "width": "200", "web": "8", "flange": "12"})
}

/// A 40 square tube turned 90°, so its plate's x is world Z.
fn turned() -> serde_json::Value {
    json!({"angle": "90"})
}

fn hole(x: f64, y: f64) -> Hole {
    Hole { x: e(&x.to_string()), y: e(&y.to_string()), vertical: false }
}

/// Mating holes Ø18, round, no chamfers.
fn mating() -> Mating {
    Mating { hole: Some(e("18")), slot: e("0"), hole_top: e("0"), hole_bottom: e("0") }
}

fn evaluated(doc: &Document) -> std::sync::Arc<ModelState> {
    let mut model = crate::Model::new();
    model.evaluate(doc);
    model.state()
}

/// Adds `EP-1` on `ends` (inward, Mating Surface on) and returns its id.
fn add_connector(doc: &mut Document, st: &ModelState, ends: Vec<End>, plate: Plate, holes: Vec<Hole>) -> u64 {
    let mut kind = connector(doc, st, ends, plate, holes, None, Direction::Inward);
    let FeatureKind::FrameEndPlate { mating: m, .. } = &mut kind else { panic!() };
    *m = Some(mating());
    doc.add_feature(kind, None).unwrap()
}

/// The mating report of connector `fid`, which must evaluate without an error, and its warning.
fn report_of(doc: &Document, fid: u64) -> (MatingReport, Option<String>) {
    let mut model = crate::Model::new();
    model.evaluate(doc);
    let r = model.result(fid).unwrap();
    assert!(r.error.is_none(), "{:?}", r.error);
    (r.state.mating_report(fid).unwrap().clone(), r.warning.clone())
}

/// The kinds and check lines of connector `fid`; the lines are its warning too.
fn kinds_of(doc: &Document, fid: u64) -> (Vec<MatingKind>, Vec<String>) {
    let (report, warning) = report_of(doc, fid);
    assert_eq!(warning, crate::eval::import_warning(&report.lines));
    (report.kinds, report.lines)
}

/// Column `C` along Y at x 600, turned so a flange faces −X at x 500, and the beam `B` along X
/// from the origin to `to`.
fn beam_onto_column(to: f64, beam_extra: serde_json::Value) -> (Document, std::sync::Arc<ModelState>) {
    let mut doc = Document::new("mating");
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", turned());
    add_member(&mut doc, [[0.0, 0.0], [to, 0.0]], tube(), "B", beam_extra);
    let st = evaluated(&doc);
    let c = bounds(&st, "C");
    assert!((c.min.x - 500.0).abs() < 1e-6 && (c.min.z + 100.0).abs() < 1e-6, "{c:?}");
    (doc, st)
}

/// Whether body `name` has a planar face that `test` takes.
fn has_face(st: &ModelState, name: &str, test: impl Fn(&Plane) -> bool) -> bool {
    let b = &st.body(name).unwrap().body;
    (0..b.face_count()).any(|i| b.planar_face(i).is_some_and(|p| test(&p)))
}

#[test]
fn a_beam_onto_a_column_flange_finds_the_flange_and_its_web_behind() {
    let (mut doc, st) = beam_onto_column(500.0, turned());
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fr = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end).unwrap();
    assert!(along(Vec3::ZERO, Vec3::Z, fr.plane.x).abs() > 1.0 - 1e-9, "the plate's x runs across the flange: {:?}", fr.plane);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(0.0, 30.0), hole(50.0, 30.0)]);
    let (report, _) = report_of(&doc, fid);
    let (kinds, lines) = kinds_of(&doc, fid);
    assert_eq!(kinds.len(), 1, "{lines:?}");
    let k = &kinds[0];
    assert!(k.label.contains("flange"), "{}", k.label);
    assert_eq!(k.ends, vec![1]);
    assert!((k.thickness - 12.0).abs() < 1e-6 && !k.tube && !k.taper && k.gap.abs() < 1e-6, "{k:?}");
    assert_eq!(k.plate_to_plate, None);
    assert_eq!(k.holes[0].state, HoleState::Behind);
    assert_eq!(k.holes[1].state, HoleState::Clear);
    // Evaluation scans no lines, so no clearance; the editor's scan gives both.
    assert!(k.lines.is_empty() && k.holes[1].clearance.is_none());
    let scanned = report.scanned(0).unwrap();
    assert!(!scanned.lines.is_empty() && scanned.lines.len() <= 64);
    assert_eq!(scanned.holes[0].clearance, None);
    // The web (8) and its root radii (8) reach 12 from the middle: the rim at 41 clears it by 29,
    // read along the nearest line, which runs up to half the lines' 5.6 apart off the hole's row.
    let c = scanned.holes[1].clearance.unwrap();
    assert!((29.0..29.2).contains(&c), "{c}");
    assert_eq!(lines, vec!["EP-1.1: hole 1 sits on structure behind".to_string()]);
}

#[test]
fn two_columns_one_with_a_stiffener_are_two_kinds() {
    let mut doc = Document::new("mating");
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C1", turned());
    add_member(&mut doc, [[-100.0, -300.0], [-100.0, 300.0]], column(), "C2", turned());
    // A stiffener between C2's flanges, 30 thick across the column, under the plate (the grid
    // over the plate is 20 apart).
    let stiffener =
        serde_json::from_value(json!({"type": "box", "corner": [-189, 15, -90], "length": "178", "width": "30", "height": "180"})).unwrap();
    let sid = doc.add_feature(stiffener, None).unwrap();
    let st = evaluated(&doc);
    let made = st.bodies.iter().find(|b| b.feature == sid).unwrap().name.clone();
    let join = serde_json::from_value(json!({"type": "combine", "target": "C2", "tools": [made], "operation": "join"})).unwrap();
    doc.add_feature(join, None).unwrap();
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", turned());
    let st = evaluated(&doc);
    assert!(st.body("C2").is_some() && st.bodies.iter().all(|b| b.feature != sid), "the stiffener joined C2");
    let ends = vec![end_at(&doc, &st, "B", Vec3::X, 0.0, 1), end_at(&doc, &st, "B", Vec3::X, 500.0, 2)];
    let fid = add_connector(&mut doc, &st, ends, rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(50.0, 0.0), hole(-50.0, 0.0)]);
    let (kinds, lines) = kinds_of(&doc, fid);
    assert_eq!(kinds.len(), 2, "{lines:?}");
    let mut ends: Vec<Vec<u32>> = kinds.iter().map(|k| k.ends.clone()).collect();
    ends.sort();
    assert_eq!(ends, vec![vec![1], vec![2]]);
    for k in &kinds {
        assert!(k.label.contains("flange") && (k.thickness - 12.0).abs() < 1e-6, "{k:?}");
        assert!(k.holes.iter().all(|h| h.state == HoleState::Clear), "{:?}", k.holes);
    }
}

#[test]
fn a_gap_of_3_mm_still_finds_the_face_and_says_so() {
    let (mut doc, st) = beam_onto_column(497.0, json!({"angle": "90", "gap": "3"}));
    let end = end_at(&doc, &st, "B", Vec3::X, 497.0, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(50.0, 30.0)]);
    let (kinds, lines) = kinds_of(&doc, fid);
    assert_eq!(kinds.len(), 1, "{lines:?}");
    assert!((kinds[0].gap - 3.0).abs() < 1e-6, "{}", kinds[0].gap);
    assert_eq!(kinds[0].holes[0].state, HoleState::Clear);
    assert_eq!(lines, vec!["EP-1.1: plate is 3 mm off the face".to_string()]);
}

#[test]
fn nothing_behind_is_an_info_line_and_no_error() {
    let (mut doc, st) = tube_doc();
    let end = end_at(&doc, &st, "T", Vec3::X, 600.0, 2);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![hole(0.0, 0.0)]);
    let (kinds, lines) = kinds_of(&doc, fid);
    assert!(kinds.is_empty());
    assert_eq!(lines, vec!["EP-1.2: nothing behind this plate".to_string()]);
}

#[test]
fn a_mating_body_later_in_the_timeline_is_not_a_candidate() {
    let mut doc = Document::new("mating");
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", turned());
    let st = evaluated(&doc);
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(50.0, 30.0)]);
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", turned());
    let (kinds, lines) = kinds_of(&doc, fid);
    assert!(evaluated(&doc).body("C").is_some());
    assert!(kinds.is_empty());
    assert_eq!(lines, vec!["EP-1.1: nothing behind this plate".to_string()]);
}

#[test]
fn a_plate_too_tall_for_a_channel_web_runs_onto_the_root_radius() {
    // A channel 200 deep, flanges 12, root radius 8: its web is flat for 160 between the radii.
    let channel = json!({"kind": "channel", "height": "200", "width": "75", "web": "8", "flange": "12"});
    let mut doc = Document::new("mating");
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], channel, "C", json!({}));
    let st = evaluated(&doc);
    let c = bounds(&st, "C");
    assert!((c.max.x - c.min.x - 75.0).abs() < 1e-6 && (c.max.z - 100.0).abs() < 1e-6, "{c:?}");
    // It opens towards −X, its web on the +X side: the beam comes in onto the inside of the web.
    let web = c.max.x - 8.0;
    assert!(has_face(&st, "C", |p| (p.origin.x - web).abs() < 1e-6 && p.normal().x < -0.999));
    add_member(&mut doc, [[0.0, 0.0], [web, 0.0]], tube(), "B", turned());
    let st = evaluated(&doc);
    let end = end_at(&doc, &st, "B", Vec3::X, web, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-85.0, 85.0, -30.0, 30.0, 10.0), vec![hole(0.0, 0.0)]);
    let (kinds, lines) = kinds_of(&doc, fid);
    assert_eq!(kinds.len(), 1, "{lines:?}");
    assert!(kinds[0].label.contains("web"), "{}", kinds[0].label);
    assert_eq!(kinds[0].holes[0].state, HoleState::Clear);
    assert_eq!(lines, vec!["EP-1.1: the plate runs onto the root radius, so it can't sit flat".to_string()]);
}

#[test]
fn a_tapered_flange_is_clear_with_taper_washers() {
    // A taper flange channel turned so a flange faces −X at x 500; its flanges reach 100 from the
    // web, thickest at the web.
    let channel = json!({"kind": "channel", "height": "200", "width": "100", "web": "10", "flange": "14", "flange_slope": "5"});
    let mut doc = Document::new("mating");
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], channel, "C", turned());
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", turned());
    let st = evaluated(&doc);
    let c = bounds(&st, "C");
    assert!((c.min.x - 500.0).abs() < 1e-6 && (c.max.z - c.min.z - 100.0).abs() < 1e-6, "{c:?}");
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fr = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end).unwrap();
    // The web lies along the bottom (z −50 to −40, root radius 10): a hole at z 10 is on the
    // flange, clear of both.
    assert!(has_face(&st, "C", |p| (p.origin.z + 40.0).abs() < 1e-6 && p.normal().z > 0.999));
    let x = 10.0 * along(Vec3::ZERO, Vec3::Z, fr.plane.x).signum();
    let fid = add_connector(&mut doc, &st, vec![end], rect(-80.0, 80.0, -40.0, 40.0, 10.0), vec![hole(x, 0.0)]);
    let (kinds, lines) = kinds_of(&doc, fid);
    assert_eq!(kinds.len(), 1, "{lines:?}");
    let k = &kinds[0];
    assert!(k.taper && k.label.contains("flange"), "{k:?}");
    assert_eq!(k.holes[0].state, HoleState::Clear);
    assert!(lines.contains(&"EP-1.1: taper washers needed".to_string()), "{lines:?}");
}

#[test]
fn a_root_radius_narrower_than_the_grid_is_still_a_plate_conflict() {
    // A channel 200 deep, flanges 12, root radius 10: flat for 78 each side of the middle, the
    // radius to 88, then the flange. A plate 190 tall puts grid rows 19 apart at 76 (flat) and 95
    // (on the flange): the radius between them is seen only by the plate's own lines.
    let channel = json!({"kind": "channel", "height": "200", "width": "75", "web": "8", "flange": "12", "root_radius": "10"});
    let mut doc = Document::new("mating");
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], channel, "C", json!({}));
    let st = evaluated(&doc);
    let web = bounds(&st, "C").max.x - 8.0;
    add_member(&mut doc, [[0.0, 0.0], [web, 0.0]], tube(), "B", turned());
    let st = evaluated(&doc);
    let end = end_at(&doc, &st, "B", Vec3::X, web, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-95.0, 95.0, -30.0, 30.0, 10.0), vec![hole(0.0, 0.0)]);
    let (kinds, lines) = kinds_of(&doc, fid);
    assert_eq!(kinds.len(), 1, "{lines:?}");
    assert!(!kinds[0].plate_on.contains(&WallVerdict::RootRadius), "the grid misses it: {:?}", kinds[0].plate_on);
    assert!(lines.contains(&"EP-1.1: the plate runs onto the root radius, so it can't sit flat".to_string()), "{lines:?}");
}
