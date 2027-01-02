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

fn eval_with(model: &mut crate::Model, doc: &Document) -> std::sync::Arc<ModelState> {
    model.evaluate(doc);
    model.state()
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

/// Reads the mating report and state of connector `fid` from an already-evaluated `model`,
/// asserting no error and that its warning matches the report's check lines.
fn read_evaluated(model: &crate::Model, fid: u64) -> (MatingReport, std::sync::Arc<ModelState>) {
    let r = model.result(fid).unwrap();
    assert!(r.error.is_none(), "{:?}", r.error);
    let report = r.state.mating_report(fid).unwrap().clone();
    assert_eq!(r.warning, crate::eval::import_warning(&report.lines));
    (report, r.state.clone())
}

/// Evaluates `doc` on `model` and returns the mating report and state of connector `fid`.
fn eval_connector(model: &mut crate::Model, doc: &Document, fid: u64) -> (MatingReport, std::sync::Arc<ModelState>) {
    model.evaluate(doc);
    read_evaluated(model, fid)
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
fn beam_onto_column(to: f64, beam_extra: serde_json::Value) -> (Document, crate::Model, std::sync::Arc<ModelState>) {
    let mut doc = Document::new("mating");
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", turned());
    add_member(&mut doc, [[0.0, 0.0], [to, 0.0]], tube(), "B", beam_extra);
    let mut model = crate::Model::new();
    let st = eval_with(&mut model, &doc);
    let c = bounds(&st, "C");
    assert!((c.min.x - 500.0).abs() < 1e-6 && (c.min.z + 100.0).abs() < 1e-6, "{c:?}");
    (doc, model, st)
}

/// Whether body `name` has a planar face that `test` takes.
fn has_face(st: &ModelState, name: &str, test: impl Fn(&Plane) -> bool) -> bool {
    let b = &st.body(name).unwrap().body;
    (0..b.face_count()).any(|i| b.planar_face(i).is_some_and(|p| test(&p)))
}

#[test]
fn a_beam_onto_a_column_flange_finds_the_flange_and_its_web_behind() {
    let (mut doc, mut model, st) = beam_onto_column(500.0, turned());
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fr = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end).unwrap();
    assert!(along(Vec3::ZERO, Vec3::Z, fr.plane.x).abs() > 1.0 - 1e-9, "the plate's x runs across the flange: {:?}", fr.plane);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(0.0, 30.0), hole(50.0, 30.0)]);
    let (report, _) = eval_connector(&mut model, &doc, fid);
    let (kinds, lines) = (&report.kinds, &report.lines);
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
    // Scanned in shares side by side, the lines are those of one scan of them all.
    SERIAL_SCANS.set(true);
    let one_scan = report.scanned(0).unwrap();
    SERIAL_SCANS.set(false);
    assert_eq!(one_scan, scanned);
    assert_eq!(scanned.holes[0].clearance, None);
    // The web (8) and its root radii (8) reach 12 from the middle: the rim at 41 clears it by 29,
    // read along the nearest line, which runs up to half the lines' 5.6 apart off the hole's row.
    let c = scanned.holes[1].clearance.unwrap();
    assert!((29.0..29.2).contains(&c), "{c}");
    assert_eq!(lines, &vec!["EP-1.1: hole 1 sits on structure behind".to_string()]);
    assert_eq!(&k.checks, lines, "the kind's own lines");
}

#[test]
fn two_columns_one_with_a_stiffener_are_two_kinds() {
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C1", turned());
    add_member(&mut doc, [[-100.0, -300.0], [-100.0, 300.0]], column(), "C2", turned());
    // A stiffener between C2's flanges, 30 thick across the column, under the plate (the grid
    // over the plate is 20 apart).
    let stiffener =
        serde_json::from_value(json!({"type": "box", "corner": [-189, 15, -90], "length": "178", "width": "30", "height": "180"})).unwrap();
    let sid = doc.add_feature(stiffener, None).unwrap();
    let st = eval_with(&mut model, &doc);
    let made = st.bodies.iter().find(|b| b.feature == sid).unwrap().name.clone();
    let join = serde_json::from_value(json!({"type": "combine", "target": "C2", "tools": [made], "operation": "join"})).unwrap();
    doc.add_feature(join, None).unwrap();
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", turned());
    let st = eval_with(&mut model, &doc);
    assert!(st.body("C2").is_some() && st.bodies.iter().all(|b| b.feature != sid), "the stiffener joined C2");
    let ends = vec![end_at(&doc, &st, "B", Vec3::X, 0.0, 1), end_at(&doc, &st, "B", Vec3::X, 500.0, 2)];
    let fid = add_connector(&mut doc, &st, ends, rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(50.0, 0.0), hole(-50.0, 0.0)]);
    let (report, _) = eval_connector(&mut model, &doc, fid);
    let (kinds, lines) = (report.kinds, report.lines);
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
    let (mut doc, mut model, st) = beam_onto_column(497.0, json!({"angle": "90", "gap": "3"}));
    let end = end_at(&doc, &st, "B", Vec3::X, 497.0, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(50.0, 30.0)]);
    let (report, _) = eval_connector(&mut model, &doc, fid);
    let (kinds, lines) = (report.kinds, report.lines);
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
    let mut model = crate::Model::new();
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", turned());
    let st = eval_with(&mut model, &doc);
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(50.0, 30.0)]);
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", turned());
    let (report, _) = eval_connector(&mut model, &doc, fid);
    assert!(model.state().body("C").is_some());
    assert!(report.kinds.is_empty());
    assert_eq!(report.lines, vec!["EP-1.1: nothing behind this plate".to_string()]);
}

#[test]
fn a_plate_too_tall_for_a_channel_web_runs_onto_the_root_radius() {
    // A channel 200 deep, flanges 12, root radius 8: its web is flat for 160 between the radii.
    let channel = json!({"kind": "channel", "height": "200", "width": "75", "web": "8", "flange": "12"});
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], channel, "C", json!({}));
    let st = eval_with(&mut model, &doc);
    let c = bounds(&st, "C");
    assert!((c.max.x - c.min.x - 75.0).abs() < 1e-6 && (c.max.z - 100.0).abs() < 1e-6, "{c:?}");
    // It opens towards −X, its web on the +X side: the beam comes in onto the inside of the web.
    let web = c.max.x - 8.0;
    assert!(has_face(&st, "C", |p| (p.origin.x - web).abs() < 1e-6 && p.normal().x < -0.999));
    add_member(&mut doc, [[0.0, 0.0], [web, 0.0]], tube(), "B", turned());
    let st = eval_with(&mut model, &doc);
    let end = end_at(&doc, &st, "B", Vec3::X, web, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-85.0, 85.0, -30.0, 30.0, 10.0), vec![hole(0.0, 0.0)]);
    let (report, _) = eval_connector(&mut model, &doc, fid);
    let (kinds, lines) = (report.kinds, report.lines);
    assert_eq!(kinds.len(), 1, "{lines:?}");
    assert!(kinds[0].label.contains("web"), "{}", kinds[0].label);
    assert_eq!(kinds[0].holes[0].state, HoleState::Clear);
    assert_eq!(lines, vec!["EP-1.1: the plate runs onto the root radius, so it can't sit flat".to_string()]);
}

#[test]
fn a_long_slots_side_over_the_web_is_on_structure_behind() {
    // A slot 70 long along the plate's x, its centreline from -50 to 20: its middle (-15) and the
    // outer halves of its round ends, where the rim is sampled (x -59 to -50 and 20 to 29), all
    // clear the web and its radii (12 either side of the middle), but its straight sides cross them.
    let (mut doc, mut model, st) = beam_onto_column(500.0, turned());
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let mut kind = connector(&doc, &st, vec![end], rect(-80.0, 80.0, -60.0, 60.0, 10.0), vec![hole(-15.0, 30.0)], None, Direction::Inward);
    let FeatureKind::FrameEndPlate { mating: m, .. } = &mut kind else { panic!() };
    *m = Some(Mating { slot: e("70"), ..mating() });
    let fid = doc.add_feature(kind, None).unwrap();
    let (report, _) = eval_connector(&mut model, &doc, fid);
    assert_eq!(report.kinds[0].holes[0].state, HoleState::Behind, "{:?}", report.lines);
}

#[test]
fn a_tapered_flange_is_clear_with_taper_washers() {
    // A taper flange channel turned so a flange faces −X at x 500; its flanges reach 100 from the
    // web, thickest at the web.
    let channel = json!({"kind": "channel", "height": "200", "width": "100", "web": "10", "flange": "14", "flange_slope": "5"});
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], channel, "C", turned());
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", turned());
    let st = eval_with(&mut model, &doc);
    let c = bounds(&st, "C");
    assert!((c.min.x - 500.0).abs() < 1e-6 && (c.max.z - c.min.z - 100.0).abs() < 1e-6, "{c:?}");
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fr = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end).unwrap();
    // The web lies along the bottom (z −50 to −40, root radius 10): a hole at z 10 is on the
    // flange, clear of both.
    assert!(has_face(&st, "C", |p| (p.origin.z + 40.0).abs() < 1e-6 && p.normal().z > 0.999));
    let x = 10.0 * along(Vec3::ZERO, Vec3::Z, fr.plane.x).signum();
    let fid = add_connector(&mut doc, &st, vec![end], rect(-80.0, 80.0, -40.0, 40.0, 10.0), vec![hole(x, 0.0)]);
    let (report, _) = eval_connector(&mut model, &doc, fid);
    let (kinds, lines) = (report.kinds, report.lines);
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
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], channel, "C", json!({}));
    let st = eval_with(&mut model, &doc);
    let web = bounds(&st, "C").max.x - 8.0;
    add_member(&mut doc, [[0.0, 0.0], [web, 0.0]], tube(), "B", turned());
    let st = eval_with(&mut model, &doc);
    let end = end_at(&doc, &st, "B", Vec3::X, web, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-95.0, 95.0, -30.0, 30.0, 10.0), vec![hole(0.0, 0.0)]);
    let (report, _) = eval_connector(&mut model, &doc, fid);
    let (kinds, lines) = (report.kinds, report.lines);
    assert_eq!(kinds.len(), 1, "{lines:?}");
    assert!(!kinds[0].plate_on.contains(&WallVerdict::RootRadius), "the grid misses it: {:?}", kinds[0].plate_on);
    assert!(lines.contains(&"EP-1.1: the plate runs onto the root radius, so it can't sit flat".to_string()), "{lines:?}");
}

// Cutting the holes, shared bolts and plate to plate.

/// Mating holes of `hole` Ø, round, with the chamfers `top` (on the face) and `bottom` (where the
/// hole leaves the member).
fn mating_of(hole: &str, top: &str, bottom: &str) -> Mating {
    Mating { hole: Some(e(hole)), slot: e("0"), hole_top: e(top), hole_bottom: e(bottom) }
}

/// Adds Endplate Connector `mark` on `ends` with `mating`, and returns its id.
#[allow(clippy::too_many_arguments)]
fn add_type(
    doc: &mut Document,
    st: &ModelState,
    mark: &str,
    ends: Vec<End>,
    plate: Plate,
    holes: Vec<Hole>,
    mating: Mating,
    direction: Direction,
) -> u64 {
    let mut kind = connector(doc, st, ends, plate, holes, None, direction);
    let FeatureKind::FrameEndPlate { mating: m, mark: k, .. } = &mut kind else { panic!() };
    (*m, *k) = (Some(mating), mark.into());
    doc.add_feature(kind, None).unwrap()
}

fn volume_of(st: &ModelState, name: &str) -> f64 {
    crate::end_plate::tests::volume(&st.body(name).unwrap_or_else(|| panic!("no body {name}")).body)
}

/// Whether `got` is `want` within 1e-3 of it.
fn near(got: f64, want: f64) -> bool {
    (got - want).abs() <= 1e-3 * want.abs()
}

/// A Ø22 hole's ring taken off by a 45° chamfer `d` wide: the triangle d × d / 2 turned round the
/// hole at its centroid's radius, 11 + d/3.
fn ring(d: f64) -> f64 {
    std::f64::consts::PI * (11.0 * d * d + d * d * d / 3.0)
}

/// Four Ø22 holes beside the web of `beam_onto_column`'s flange (the web and its radii reach 12
/// from the middle, the flange 100).
fn four_holes() -> Vec<Hole> {
    vec![hole(50.0, 30.0), hole(-50.0, 30.0), hole(50.0, -30.0), hole(-50.0, -30.0)]
}

#[test]
fn a_column_flange_loses_exactly_the_hole_volume() {
    let (mut doc, mut model, st) = beam_onto_column(500.0, turned());
    let before = volume_of(&st, "C");
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fid =
        add_type(&mut doc, &st, "EP-1", vec![end], rect(-80.0, 80.0, -60.0, 60.0, 10.0), four_holes(), mating_of("22", "0", "0"), Direction::Inward);
    let (report, after) = eval_connector(&mut model, &doc, fid);
    assert!(report.lines.is_empty(), "{:?}", report.lines);
    assert!(report.kinds[0].holes.iter().all(|h| h.state == HoleState::Clear), "{:?}", report.kinds[0].holes);
    let lost = before - volume_of(&after, "C");
    let want = 4.0 * std::f64::consts::PI * 11.0 * 11.0 * 12.0;
    assert!(near(lost, want), "{lost} vs {want}");
}

#[test]
fn a_box_column_is_cut_through_both_walls() {
    let rhs = json!({"kind": "rect_tube", "width": "200", "height": "200", "wall": "10"});
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], rhs, "C", turned());
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", turned());
    let st = eval_with(&mut model, &doc);
    assert!((bounds(&st, "C").min.x - 500.0).abs() < 1e-6);
    let before = volume_of(&st, "C");
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fid =
        add_type(&mut doc, &st, "EP-1", vec![end], rect(-80.0, 80.0, -60.0, 60.0, 10.0), four_holes(), mating_of("22", "0", "0"), Direction::Inward);
    let (report, after) = eval_connector(&mut model, &doc, fid);
    assert!(report.lines.is_empty(), "{:?}", report.lines);
    assert!(report.kinds[0].tube && (report.kinds[0].thickness - 10.0).abs() < 1e-6, "{:?}", report.kinds[0]);
    // Across a tube's hollow, the editor's lines scanned in shares side by side read as one scan
    // of them all: each line decides the hollows it crosses for itself.
    let split = report.scanned(0).unwrap();
    SERIAL_SCANS.set(true);
    let one_scan = report.scanned(0).unwrap();
    SERIAL_SCANS.set(false);
    assert_eq!(split, one_scan);
    let lost = before - volume_of(&after, "C");
    let want = 2.0 * 4.0 * std::f64::consts::PI * 11.0 * 11.0 * 10.0;
    assert!(near(lost, want), "{lost} vs {want}");
}

#[test]
fn chamfers_cut_on_the_entry_face_and_the_far_side() {
    let (mut doc, mut model, st) = beam_onto_column(500.0, turned());
    let before = volume_of(&st, "C");
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fid =
        add_type(&mut doc, &st, "EP-1", vec![end], rect(-80.0, 80.0, -60.0, 60.0, 10.0), four_holes(), mating_of("22", "2", "1"), Direction::Inward);
    let (_, after) = eval_connector(&mut model, &doc, fid);
    let lost = before - volume_of(&after, "C");
    let want = 4.0 * (std::f64::consts::PI * 11.0 * 11.0 * 12.0 + ring(2.0) + ring(1.0));
    assert!(near(lost, want), "{lost} vs {want}");
    // Each where it belongs: the first mm of the flange (x 500 to 501, the face) loses the wider
    // top chamfer's cone, the last (511 to 512, where the holes leave) the bottom one's. Through
    // a millimetre from the chamfer's wide end, 13 - s (top) or 12 - s (bottom), less the Ø22:
    // ∫ π((w − s)² − 121) ds.
    let slab_lost = |x0: f64| {
        let slab = solidcraft_kernel::box_solid(Vec3::new(x0, -200.0, -150.0), Vec3::new(x0 + 1.0, 200.0, 150.0)).unwrap();
        let cut = |st: &ModelState| {
            let b = solidcraft_kernel::boolean(&st.body("C").unwrap().body, &slab, BoolOp::Intersect).unwrap().unwrap();
            crate::end_plate::tests::volume(&b)
        };
        cut(&st) - cut(&after)
    };
    let cone = |w: f64| std::f64::consts::PI * ((w * w * w - (w - 1.0) * (w - 1.0) * (w - 1.0)) / 3.0 - 121.0);
    let (face, back) = std::thread::scope(|s| {
        let h = s.spawn(|| slab_lost(500.0));
        let back = slab_lost(511.0);
        (h.join().unwrap(), back)
    });
    let hole = std::f64::consts::PI * 121.0;
    assert!(near(face, 4.0 * (hole + cone(13.0))), "entry face: {face} vs {}", 4.0 * (hole + cone(13.0)));
    assert!(near(back, 4.0 * (hole + cone(12.0))), "far side: {back} vs {}", 4.0 * (hole + cone(12.0)));
}

#[test]
fn a_hole_over_a_tubes_diaphragm_stops_at_the_wall() {
    // An RHS 200 × 200 × 10 column with a diaphragm 30 thick across its inside under hole 1
    // (plate y 15 to 45): holes 2 and 3 go through both walls, hole 1 only through the near one,
    // the diaphragm and the far wall left whole.
    let rhs = json!({"kind": "rect_tube", "width": "200", "height": "200", "wall": "10"});
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], rhs, "C", turned());
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", turned());
    let st = eval_with(&mut model, &doc);
    let fr = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end_at(&doc, &st, "B", Vec3::X, 500.0, 1)).unwrap();
    let y = if along(Vec3::ZERO, Vec3::Y, fr.plane.y) > 0.0 { 15 } else { -45 };
    let diaphragm = json!({"type": "box", "corner": [510, y, -90], "length": "180", "width": "30", "height": "180"});
    let sid = doc.add_feature(serde_json::from_value(diaphragm).unwrap(), None).unwrap();
    let made = eval_with(&mut model, &doc).bodies.iter().find(|b| b.feature == sid).unwrap().name.clone();
    let join = json!({"type": "combine", "target": "C", "tools": [made], "operation": "join"});
    doc.add_feature(serde_json::from_value(join).unwrap(), None).unwrap();
    let st = eval_with(&mut model, &doc);
    let before = volume_of(&st, "C");
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let holes = vec![hole(50.0, 30.0), hole(50.0, -30.0), hole(-50.0, -30.0)];
    let fid = add_type(&mut doc, &st, "EP-1", vec![end], rect(-80.0, 80.0, -60.0, 60.0, 10.0), holes, mating_of("22", "0", "0"), Direction::Inward);
    let (report, after) = eval_connector(&mut model, &doc, fid);
    assert!(report.kinds[0].tube, "{:?}", report.kinds[0]);
    assert_eq!(report.kinds[0].holes.iter().map(|h| h.state).collect::<Vec<_>>(), vec![HoleState::Behind, HoleState::Clear, HoleState::Clear]);
    assert_eq!(report.lines, vec!["EP-1.1: hole 1 sits on structure behind".to_string()]);
    let lost = before - volume_of(&after, "C");
    let want = std::f64::consts::PI * 121.0 * 10.0 * (2.0 * 2.0 + 1.0);
    assert!(near(lost, want), "{lost} vs {want}");
}

#[test]
fn another_connectors_face_plate_is_bolted_to_not_cut() {
    // EP-1 (outward) on A's end at 500 with a face plate: end plate 500 to 510, face plate 510 to
    // 522. B starts at 532 and EP-2's outward plate (522 to 532) meets the face plate.
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "A", json!({}));
    add_member(&mut doc, [[532.0, 0.0], [1000.0, 0.0]], tube(), "B", json!({}));
    let st = eval_with(&mut model, &doc);
    let end = end_at(&doc, &st, "A", Vec3::X, 500.0, 1);
    let face = crate::end_plate::FacePlate { plate: rect(-50.0, 50.0, -50.0, 50.0, 12.0), slot: e("0") };
    let kind = connector(&doc, &st, vec![end], rect(-40.0, 40.0, -40.0, 40.0, 10.0), corners(), Some(face), Direction::Outward);
    let first = doc.add_feature(kind, None).unwrap();
    let st = eval_with(&mut model, &doc);
    let fp = volume_of(&st, "EP-1.1 FP");
    let end = end_at(&doc, &st, "B", Vec3::X, 532.0, 1);
    let second = add_type(&mut doc, &st, "EP-2", vec![end], rect(-40.0, 40.0, -40.0, 40.0, 10.0), corners(), mating(), Direction::Outward);
    let (report, after_second) = eval_connector(&mut model, &doc, second);
    assert!(report.lines.is_empty(), "{:?}", report.lines);
    assert_eq!(report.kinds[0].plate_to_plate.as_deref(), Some("EP-1.1 FP"));
    assert!(report.kinds[0].holes.iter().all(|h| h.state == HoleState::Shared), "{:?}", report.kinds[0].holes);
    assert!((volume_of(&after_second, "EP-1.1 FP") - fp).abs() < 1e-6);
    let first_r = model.result(first).unwrap();
    assert!(first_r.error.is_none(), "{:?}", first_r.error);
    assert!(first_r.state.body("EP-1.1 FP").is_some());
}

#[test]
fn beams_on_both_sides_of_a_web_share_bolts() {
    // An upright I-column: its web stands across X at x 596 to 604, flat for 80 either side of
    // the middle; a beam onto each side of it.
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", json!({}));
    add_member(&mut doc, [[0.0, 0.0], [596.0, 0.0]], tube(), "B1", turned());
    add_member(&mut doc, [[1200.0, 0.0], [604.0, 0.0]], tube(), "B2", turned());
    let st = eval_with(&mut model, &doc);
    assert!(has_face(&st, "C", |p| (p.origin.x - 596.0).abs() < 1e-6 && p.normal().x < -0.999));
    let before = volume_of(&st, "C");
    let holes = || vec![hole(40.0, 25.0), hole(-40.0, 25.0), hole(40.0, -25.0), hole(-40.0, -25.0)];
    let plate = || rect(-60.0, 60.0, -40.0, 40.0, 10.0);
    let end = end_at(&doc, &st, "B1", Vec3::X, 596.0, 1);
    let first = add_type(&mut doc, &st, "EP-1", vec![end], plate(), holes(), mating(), Direction::Inward);
    let end = end_at(&doc, &st, "B2", Vec3::X, 604.0, 1);
    let second = add_type(&mut doc, &st, "EP-2", vec![end], plate(), holes(), mating(), Direction::Inward);
    model.evaluate(&doc);
    let (r1, st1) = read_evaluated(&model, first);
    assert!(r1.lines.is_empty() && r1.kinds[0].holes.iter().all(|h| h.state == HoleState::Clear), "{:?} {:?}", r1.lines, r1.kinds);
    let (r2, st2) = read_evaluated(&model, second);
    assert!(r2.lines.is_empty(), "{:?}", r2.lines);
    assert!(r2.kinds[0].holes.iter().all(|h| h.state == HoleState::Shared), "{:?}", r2.kinds[0].holes);
    // Cut once, by the first; the second cuts nothing.
    let after_first = volume_of(&st1, "C");
    let after = volume_of(&st2, "C");
    let want = 4.0 * std::f64::consts::PI * 9.0 * 9.0 * 8.0;
    assert!(near(before - after_first, want), "{} vs {want}", before - after_first);
    assert!((after - after_first).abs() < 1e-6, "{after} vs {after_first}");
}

#[test]
fn beams_drawn_to_a_webs_middle_bolt_to_the_web_not_each_others_ends() {
    // As above, but both beams drawn to the column's middle (x 600) and not fitted: each runs 4
    // into the web, so each plate does too, and the beams' ends meet inside it. Each plate bolts
    // to the web face it runs through, never to the other beam's end (a 40 square ring 600 long,
    // every hole off it); the second's holes are the first's.
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", json!({}));
    add_member(&mut doc, [[0.0, 0.0], [600.0, 0.0]], tube(), "B1", turned());
    add_member(&mut doc, [[1200.0, 0.0], [600.0, 0.0]], tube(), "B2", turned());
    let st = eval_with(&mut model, &doc);
    let before = volume_of(&st, "C");
    let holes = || vec![hole(40.0, 25.0), hole(-40.0, 25.0), hole(40.0, -25.0), hole(-40.0, -25.0)];
    let plate = || rect(-60.0, 60.0, -40.0, 40.0, 10.0);
    let end = end_at(&doc, &st, "B1", Vec3::X, 600.0, 1);
    let first = add_type(&mut doc, &st, "EP-1", vec![end], plate(), holes(), mating(), Direction::Inward);
    let end = end_at(&doc, &st, "B2", Vec3::X, 600.0, 1);
    let second = add_type(&mut doc, &st, "EP-2", vec![end], plate(), holes(), mating(), Direction::Inward);
    model.evaluate(&doc);
    let (r1, st1) = read_evaluated(&model, first);
    let (r2, st2) = read_evaluated(&model, second);
    for (report, mark, state) in [(&r1, "EP-1", HoleState::Clear), (&r2, "EP-2", HoleState::Shared)] {
        assert!(report.kinds[0].label.ends_with("web") && (report.kinds[0].thickness - 8.0).abs() < 1e-6, "{:?}", report.kinds);
        assert_eq!(report.lines, vec![format!("{mark}.1: plate runs 4 mm into {}; turn on Fit Ends", report.kinds[0].label)]);
        assert!(report.kinds[0].holes.iter().all(|h| h.state == state), "{mark}: {:?}", report.kinds[0].holes);
    }
    // Cut once, by the first, through the web.
    let after_first = volume_of(&st1, "C");
    let want = 4.0 * std::f64::consts::PI * 9.0 * 9.0 * 8.0;
    assert!(near(before - after_first, want), "{} vs {want}", before - after_first);
    assert!((volume_of(&st2, "C") - after_first).abs() < 1e-6);
}

/// The column's web at x 596..604 and beam `B1` drawn to its middle (x 600, not fitted), with
/// `B2` drawn to `b2` from the other side and `stiffener` when some; EP-1 on B1 (120 x 80, Ø18 holes at ±40, ±25).
fn drawn_into_the_web(b2: Option<f64>, stiffener: Option<FeatureKind>) -> (Document, crate::Model, u64, f64) {
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", json!({}));
    add_member(&mut doc, [[0.0, 0.0], [600.0, 0.0]], tube(), "B1", turned());
    if let Some(x) = b2 {
        add_member(&mut doc, [[1200.0, 0.0], [x, 0.0]], tube(), "B2", turned());
    }
    if let Some(k) = stiffener {
        doc.add_feature(k, None).unwrap();
    }
    let st = eval_with(&mut model, &doc);
    let before = volume_of(&st, "C");
    let holes = vec![hole(40.0, 25.0), hole(-40.0, 25.0), hole(40.0, -25.0), hole(-40.0, -25.0)];
    let end = end_at(&doc, &st, "B1", Vec3::X, 600.0, 1);
    let fid = add_type(&mut doc, &st, "EP-1", vec![end], rect(-60.0, 60.0, -40.0, 40.0, 10.0), holes, mating(), Direction::Inward);
    (doc, model, fid, before)
}

/// EP-1 of [`drawn_into_the_web`] bolts to the web (its flat, 160 by the column's 600), clear,
/// says it runs 4 into it, and cuts its four holes through it.
fn bolts_to_the_web(doc: &Document, model: &mut crate::Model, fid: u64, before: f64) {
    let (report, after) = eval_connector(model, doc, fid);
    let k = &report.kinds[0];
    assert!(k.label.ends_with("web") && (k.thickness - 8.0).abs() < 1e-6, "{:?}", report.kinds);
    assert_eq!(report.lines, vec![format!("EP-1.1: plate runs 4 mm into {}; turn on Fit Ends", k.label)]);
    assert!(k.holes.iter().all(|h| h.state == HoleState::Clear), "{:?}", k.holes);
    let outer = k.outline.first().unwrap();
    let extent = |i: usize| {
        let (lo, hi) = outer.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p[i]), hi.max(p[i])));
        hi - lo
    };
    let mut extents = [extent(0), extent(1)];
    extents.sort_by(f64::total_cmp);
    assert!((extents[0] - 160.0).abs() < 1e-3 && (extents[1] - 600.0).abs() < 1e-3, "{extents:?}");
    let want = 4.0 * std::f64::consts::PI * 9.0 * 9.0 * 8.0;
    let lost = before - volume_of(&after, "C");
    assert!(near(lost, want), "{lost} vs {want}");
}

#[test]
fn a_beam_drawn_to_a_webs_middle_alone_bolts_to_the_web() {
    let (doc, mut model, fid, before) = drawn_into_the_web(None, None);
    bolts_to_the_web(&doc, &mut model, fid, before);
}

#[test]
fn a_beam_drawn_to_a_webs_middle_past_another_beams_end_bolts_to_the_web() {
    // B2 ends 2 into the web, nearer the plate's outer face than the web face it runs through.
    let (doc, mut model, fid, before) = drawn_into_the_web(Some(598.0), None);
    bolts_to_the_web(&doc, &mut model, fid, before);
}

/// A box stiffener on the column's web, from x `x0` to 596 (the web's face towards B1), y 36..56,
/// z ±100: under the plate's edge (y to 40), clear of its holes.
fn stiffener(x0: f64) -> FeatureKind {
    FeatureKind::Box {
        corner: crate::point_expr(Vec3::new(x0, 36.0, -100.0)),
        length: e(&(596.0 - x0).to_string()),
        width: e("20"),
        height: e("200"),
        operation: crate::Operation::NewBody,
        centred: false,
        turn: None,
    }
}

#[test]
fn a_beam_drawn_to_a_webs_middle_past_another_beams_end_and_a_stiffener_bolts_to_the_web() {
    // The plate meets the stiffener's face 9 behind its outer face, the web's 4 behind, and B2's
    // end in it: the web it runs through, not the deeper stiffener, decides against B2's end.
    let (doc, mut model, fid, before) = drawn_into_the_web(Some(600.0), Some(stiffener(591.0)));
    bolts_to_the_web(&doc, &mut model, fid, before);
}

#[test]
fn a_fitted_plate_clipping_a_stiffener_still_bolts_to_the_web() {
    // B1 fitted to the web (x 596); a 6 thick stiffener on the web (x 590..596, y 36..56) runs
    // under the plate's edge (y to 40), clear of its holes. The plate clips it, but the web face
    // isn't inside it: the web stays the mating face.
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", json!({}));
    add_member(&mut doc, [[0.0, 0.0], [596.0, 0.0]], tube(), "B1", turned());
    doc.add_feature(stiffener(590.0), None).unwrap();
    let st = eval_with(&mut model, &doc);
    let stiff = st.bodies.iter().find(|b| b.name != "C" && b.name != "B1").map(|b| b.name.clone()).unwrap();
    assert!(has_face(&st, &stiff, |p| (p.origin.x - 590.0).abs() < 1e-6 && p.normal().x < -0.999));
    let before = volume_of(&st, "C");
    let holes = vec![hole(40.0, 25.0), hole(-40.0, 25.0), hole(40.0, -25.0), hole(-40.0, -25.0)];
    let end = end_at(&doc, &st, "B1", Vec3::X, 596.0, 1);
    let fid = add_type(&mut doc, &st, "EP-1", vec![end], rect(-60.0, 60.0, -40.0, 40.0, 10.0), holes, mating(), Direction::Inward);
    let (report, after) = eval_connector(&mut model, &doc, fid);
    assert!(report.lines.is_empty(), "{:?} {:?}", report.lines, report.kinds);
    assert!(report.kinds[0].label.ends_with("web") && (report.kinds[0].thickness - 8.0).abs() < 1e-6, "{:?}", report.kinds);
    assert!(report.kinds[0].holes.iter().all(|h| h.state == HoleState::Clear), "{:?}", report.kinds[0].holes);
    let want = 4.0 * std::f64::consts::PI * 9.0 * 9.0 * 8.0;
    let lost = before - volume_of(&after, "C");
    assert!(near(lost, want), "{lost} vs {want}");
}

#[test]
fn one_connectors_ends_on_both_sides_of_a_web_cut_its_holes_once() {
    // As above, but one connector on both beams: the second end's holes are the first's. The
    // pattern has a hole off the middle (15, 0), so an end read with the wrong hand would miss it.
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", json!({}));
    add_member(&mut doc, [[0.0, 0.0], [596.0, 0.0]], tube(), "B1", turned());
    add_member(&mut doc, [[1200.0, 0.0], [604.0, 0.0]], tube(), "B2", turned());
    let st = eval_with(&mut model, &doc);
    let before = volume_of(&st, "C");
    let holes = vec![hole(40.0, 25.0), hole(-40.0, 25.0), hole(40.0, -25.0), hole(-40.0, -25.0), hole(15.0, 0.0)];
    let ends = vec![end_at(&doc, &st, "B1", Vec3::X, 596.0, 1), end_at(&doc, &st, "B2", Vec3::X, 604.0, 2)];
    let fid = add_type(&mut doc, &st, "EP-1", ends, rect(-60.0, 60.0, -40.0, 40.0, 10.0), holes, mating(), Direction::Inward);
    let (report, after) = eval_connector(&mut model, &doc, fid);
    assert!(report.lines.is_empty(), "{:?}", report.lines);
    let state = |end: u32| report.kinds.iter().find(|k| k.ends.contains(&end)).map(|k| k.holes.iter().map(|h| h.state).collect::<Vec<_>>());
    assert_eq!(state(1), Some(vec![HoleState::Clear; 5]), "{:?}", report.kinds);
    assert_eq!(state(2), Some(vec![HoleState::Shared; 5]), "{:?}", report.kinds);
    let lost = before - volume_of(&after, "C");
    let want = 5.0 * std::f64::consts::PI * 9.0 * 9.0 * 8.0;
    assert!(near(lost, want), "{lost} vs {want}");
}

#[test]
fn one_connectors_ends_on_both_flanges_of_a_column_cut_both() {
    // Beams onto both flanges of the turned column (faces at x 500 and 700), one connector, the
    // same holes on one axis: each flange is cut through its own 12, neither hole shared.
    let (mut doc, mut model, _) = beam_onto_column(500.0, turned());
    add_member(&mut doc, [[1200.0, 0.0], [700.0, 0.0]], tube(), "B2", turned());
    let st = eval_with(&mut model, &doc);
    let before = volume_of(&st, "C");
    let ends = vec![end_at(&doc, &st, "B", Vec3::X, 500.0, 1), end_at(&doc, &st, "B2", Vec3::X, 700.0, 2)];
    let fid = add_type(&mut doc, &st, "EP-1", ends, rect(-80.0, 80.0, -60.0, 60.0, 10.0), four_holes(), mating_of("22", "0", "0"), Direction::Inward);
    // Run parallel evaluation and serial-scan fresh evaluation concurrently for exact parity.
    let ((report, after), (serial, serial_after)) = std::thread::scope(|s| {
        let h = s.spawn(|| {
            SERIAL_SCANS.set(true);
            let mut serial_model = crate::Model::new();
            let res = eval_connector(&mut serial_model, &doc, fid);
            SERIAL_SCANS.set(false);
            res
        });
        let par = eval_connector(&mut model, &doc, fid);
        (par, h.join().unwrap())
    });
    let (kinds, lines) = (report.kinds, report.lines);
    assert!(lines.is_empty(), "{lines:?}");
    assert!(kinds.iter().all(|k| k.holes.iter().all(|h| h.state == HoleState::Clear)), "{kinds:?}");
    let lost = before - volume_of(&after, "C");
    let want = 2.0 * 4.0 * std::f64::consts::PI * 11.0 * 11.0 * 12.0;
    assert!(near(lost, want), "{lost} vs {want}");
    let serial_lost = before - volume_of(&serial_after, "C");
    assert_eq!((&serial.kinds, &serial.lines), (&kinds, &lines));
    assert!((serial_lost - lost).abs() < 1e-9 * lost, "{serial_lost} vs {lost}");
}

#[test]
fn many_long_slots_are_sampled_within_the_scans_cap() {
    // 32 holes with 300 slots: sides 5 apart would ask 32 × 2 × 59 points, past the kernel's
    // 4096; the sides take fewer instead and the face is still checked.
    let (mut doc, mut model, st) = beam_onto_column(500.0, turned());
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let holes = (0..32).map(|i| hole(-70.0 + 20.0 * f64::from(i % 8), -45.0 + 30.0 * f64::from(i / 8))).collect();
    let mut plate = rect(-80.0, 80.0, -60.0, 60.0, 10.0);
    plate.hole = Some(e("4"));
    let mut kind = connector(&doc, &st, vec![end], plate, holes, None, Direction::Inward);
    let FeatureKind::FrameEndPlate { mating: m, .. } = &mut kind else { panic!() };
    *m = Some(Mating { hole: Some(e("4")), slot: e("300"), ..mating() });
    let fid = doc.add_feature(kind, None).unwrap();
    let (report, _) = eval_connector(&mut model, &doc, fid);
    assert_eq!(report.kinds.len(), 1, "{:?}", report.lines);
    assert!(!report.lines.iter().any(|l| l.contains("couldn't check the mating face")), "{:?}", report.lines);
}

/// An L of 40 tubes named `L`, mitred at (600, 0), and its two mitred ends (numbers 1 and 2).
fn mitred_pair() -> (Document, crate::Model, std::sync::Arc<ModelState>, Vec<End>) {
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    let lines = [[[0.0, 0.0], [600.0, 0.0]], [[600.0, 0.0], [600.0, 400.0]]];
    let sketch = doc.add_feature(crate::end_plate::tests::lines_sketch(&lines), None).unwrap();
    let member = doc.add_feature(crate::end_plate::tests::member_kind(sketch, tube(), "L", json!({"corner": "mitre"})), None).unwrap();
    let st = eval_with(&mut model, &doc);
    let dir = Vec3::new(1.0, 1.0, 0.0).normalized().unwrap();
    let names: Vec<String> = st.bodies.iter().filter(|b| b.feature == member).map(|b| b.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    let ends = names.iter().zip(1..).map(|(n, i)| end_at(&doc, &st, n, dir, 600.0 * dir.x, i)).collect();
    (doc, model, st, ends)
}

#[test]
fn a_mitred_pair_of_one_type_bolts_plate_to_plate() {
    let (mut doc, mut model, st, ends) = mitred_pair();
    // The holes suit the mirror: the plates face each other, x one way on one and the other way
    // on the other.
    let holes = vec![hole(15.0, 15.0), hole(-15.0, 15.0), hole(15.0, -15.0), hole(-15.0, -15.0)];
    let m = Mating { hole: None, ..mating() };
    let fid = add_type(&mut doc, &st, "EP-1", ends, rect(-30.0, 30.0, -30.0, 30.0, 5.0), holes, m, Direction::Inward);
    let (report, st) = eval_connector(&mut model, &doc, fid);
    assert!(report.lines.is_empty(), "{:?}", report.lines);
    let mut partners: Vec<_> = report.kinds.iter().map(|k| k.plate_to_plate.clone()).collect();
    partners.sort();
    assert_eq!(partners, vec![Some("EP-1.1".to_string()), Some("EP-1.2".to_string())]);
    for k in &report.kinds {
        assert!(k.holes.iter().all(|h| h.state == HoleState::Shared), "{:?}", k.holes);
    }
    // Neither plate is cut: each keeps its own four Ø18 holes.
    let plate = (60.0 * 60.0 - 4.0 * std::f64::consts::PI * 81.0) * 5.0;
    for name in ["EP-1.1", "EP-1.2"] {
        assert!(near(volume_of(&st, name), plate), "{name}: {}", volume_of(&st, name));
    }
}

/// Tube `A` along X from the origin with a square end at x 500, and tube `B` at 30° from (520, 0)
/// trimmed flat to the plane x = 520: an angled end facing A's. `EP-1` (outward, its outer face
/// at 510) on A's end with `ep1` holes, then `EP-2` (outward onto it) on B's with `ep2`. Their ids.
fn square_meets_angled(ep1: Vec<Hole>, ep2: Vec<Hole>) -> (Document, crate::Model, u64, u64) {
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "A", json!({}));
    let (s, c) = cad_geom::det::sin_cos(30f64.to_radians());
    let b = add_member(&mut doc, [[520.0, 0.0], [520.0 + 400.0 * c, 400.0 * s]], tube(), "B", json!({}));
    let trim = json!({"type": "frame_trim", "members": [{"feature": b, "line": "l1"}],
        "to": [{"type": "plane", "plane": {"type": "offset", "distance": "520", "base": {"type": "origin", "name": "YZ"}}}]});
    doc.add_feature(serde_json::from_value(trim).unwrap(), None).unwrap();
    let st = eval_with(&mut model, &doc);
    let plate = || rect(-40.0, 40.0, -40.0, 40.0, 10.0);
    let end = end_at(&doc, &st, "A", Vec3::X, 500.0, 1);
    let first = add_type(&mut doc, &st, "EP-1", vec![end], plate(), ep1, mating(), Direction::Outward);
    let st = eval_with(&mut model, &doc);
    let end = end_at(&doc, &st, "B", Vec3::X, 520.0, 1);
    let fr = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end).unwrap();
    assert!((fr.variant.tilt - 30f64.to_radians()).abs() < 1e-6, "an angled end: {:?}", fr.variant);
    let second = add_type(&mut doc, &st, "EP-2", vec![end], plate(), ep2, mating(), Direction::Outward);
    (doc, model, first, second)
}

fn corners() -> Vec<Hole> {
    vec![hole(25.0, 25.0), hole(-25.0, 25.0), hole(25.0, -25.0), hole(-25.0, -25.0)]
}

#[test]
fn a_square_end_meeting_an_angled_end_reports_a_missing_hole() {
    let mut ep2 = corners();
    ep2.push(hole(0.0, 0.0));
    let (doc, mut model, _, second) = square_meets_angled(corners(), ep2);
    let (report, _) = eval_connector(&mut model, &doc, second);
    assert_eq!(report.kinds.len(), 1, "{:?}", report.lines);
    assert_eq!(report.kinds[0].plate_to_plate.as_deref(), Some("EP-1.1"));
    let states: Vec<HoleState> = report.kinds[0].holes.iter().map(|h| h.state).collect();
    assert_eq!(states, [vec![HoleState::Shared; 4], vec![HoleState::NoPartner]].concat());
    assert_eq!(report.lines, vec!["EP-2.1: EP-1.1 has no hole here".to_string()]);
}

#[test]
fn two_connectors_bolting_to_each_other_do_not_loop() {
    let (doc, mut model, first, second) = square_meets_angled(corners(), corners());
    model.evaluate(&doc);
    // The earlier sees nothing (the later plate is not there yet); the later checks against it.
    let (r1, _) = read_evaluated(&model, first);
    assert_eq!((r1.kinds, r1.lines), (Vec::new(), vec!["EP-1.1: nothing behind this plate".to_string()]));
    let (r2, st) = read_evaluated(&model, second);
    assert!(r2.lines.is_empty(), "{:?}", r2.lines);
    assert!(r2.kinds[0].holes.iter().all(|h| h.state == HoleState::Shared), "{:?}", r2.kinds[0].holes);
    // Neither plate is cut.
    let plate = (80.0 * 80.0 - 4.0 * std::f64::consts::PI * 81.0) * 10.0;
    for name in ["EP-1.1", "EP-2.1"] {
        assert!(near(volume_of(&st, name), plate), "{name}: {}", volume_of(&st, name));
    }
}

#[test]
fn a_left_handed_end_reads_and_cuts_an_asymmetric_pattern_where_it_lies() {
    // Beam B between two columns, end 1 (at x 0) and end 2 (at x 500) of opposite hands. Each
    // column has a stiffener behind its flange on one side of the web only, where plate x 55
    // lands at both ends (the same place on the profile): hole 1 is over it, hole 2 at -30
    // clear. Both ends read alike: one kind.
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C1", turned());
    add_member(&mut doc, [[-100.0, -300.0], [-100.0, 300.0]], column(), "C2", turned());
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", turned());
    let st = eval_with(&mut model, &doc);
    let ends = vec![end_at(&doc, &st, "B", Vec3::X, 0.0, 1), end_at(&doc, &st, "B", Vec3::X, 500.0, 2)];
    let frames: Vec<EndFrame> = ends.iter().map(|e| end_frame(&doc, &doc.evaluation_values(), 0, &st, e).unwrap()).collect();
    assert_eq!(frames[0].hand, -frames[1].hand);
    let side = along(Vec3::ZERO, Vec3::Z, frames[0].plane.x).signum();
    assert_eq!(along(Vec3::ZERO, Vec3::Z, frames[1].plane.x).signum(), side);
    for (column, inside) in [("C1", 512.0), ("C2", -188.0)] {
        let z = if side > 0.0 { 40.0 } else { -70.0 };
        let stiffener = json!({"type": "box", "corner": [inside, -100, z], "length": "176", "width": "200", "height": "30"});
        let sid = doc.add_feature(serde_json::from_value(stiffener).unwrap(), None).unwrap();
        let made = eval_with(&mut model, &doc).bodies.iter().find(|b| b.feature == sid).unwrap().name.clone();
        let join = json!({"type": "combine", "target": column, "tools": [made], "operation": "join"});
        doc.add_feature(serde_json::from_value(join).unwrap(), None).unwrap();
    }
    let st = eval_with(&mut model, &doc);
    let before = [volume_of(&st, "C1"), volume_of(&st, "C2")];
    let holes = vec![hole(55.0, 0.0), hole(-30.0, 0.0)];
    let fid = add_type(&mut doc, &st, "EP-1", ends, rect(-80.0, 80.0, -60.0, 60.0, 10.0), holes, mating(), Direction::Inward);
    let (report, st) = eval_connector(&mut model, &doc, fid);
    assert_eq!(report.kinds.len(), 1, "{:?}", report.lines);
    assert_eq!(report.kinds[0].ends, vec![1, 2]);
    assert_eq!(report.kinds[0].holes.iter().map(|h| h.state).collect::<Vec<_>>(), vec![HoleState::Behind, HoleState::Clear]);
    assert_eq!(report.lines, vec!["EP-1.1, EP-1.2: hole 1 sits on structure behind".to_string()]);
    // Each column loses both Ø18 holes through its flange; the one over the stiffener stops at
    // the flange, the stiffener left whole.
    let want = std::f64::consts::PI * 81.0 * 2.0 * 12.0;
    for (name, was) in ["C1", "C2"].iter().zip(before) {
        let lost = was - volume_of(&st, name);
        assert!(near(lost, want), "{name}: {lost} vs {want}");
    }
}

#[test]
fn an_outward_plate_cuts_the_face_it_stands_on() {
    // The beam stops 10 short of the flange; the outward plate fills the gap.
    let (mut doc, mut model, st) = beam_onto_column(490.0, turned());
    let before = volume_of(&st, "C");
    let end = end_at(&doc, &st, "B", Vec3::X, 490.0, 1);
    let fid =
        add_type(&mut doc, &st, "EP-1", vec![end], rect(-80.0, 80.0, -60.0, 60.0, 10.0), four_holes(), mating_of("22", "0", "0"), Direction::Outward);
    let (report, after) = eval_connector(&mut model, &doc, fid);
    assert!(report.lines.is_empty() && report.kinds[0].gap.abs() < 1e-6, "{:?} {:?}", report.lines, report.kinds);
    let lost = before - volume_of(&after, "C");
    let want = 4.0 * std::f64::consts::PI * 11.0 * 11.0 * 12.0;
    assert!(near(lost, want), "{lost} vs {want}");
}

/// The loops [`beside`] gives the inward 120 x 120 plate of tube `B` drawn along X to `to`, with
/// column `C` (not turned: its flange tips face −X at x 500, its web at x 596) along Y at x 600.
fn beside_tube_to(to: f64) -> Vec<Vec<[f64; 2]>> {
    beside_of(json!({}), to, 60.0)
}

/// The loops [`beside`] gives the inward plate `half` each way of tube `B` drawn along X to `to`,
/// with column `C` along Y at x 600, turned by `turn`.
fn beside_of(turn: serde_json::Value, to: f64, half: f64) -> Vec<Vec<[f64; 2]>> {
    let mut doc = Document::new("mating");
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", turn);
    add_member(&mut doc, [[0.0, 0.0], [to, 0.0]], tube(), "B", turned());
    let st = evaluated(&doc);
    let end = end_at(&doc, &st, "B", Vec3::X, to, 1);
    let fr = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end).unwrap();
    let kind = connector(&doc, &st, vec![end], rect(-half, half, -half, half, 10.0), vec![hole(0.0, 0.0)], None, Direction::Inward);
    let fid = doc.add_feature(kind, None).unwrap();
    beside(&doc, &st, doc.feature(fid).unwrap(), &fr, 0.0, [-half, -half, half, half], 10.0)
}

/// Each loop's extent across and up the plate.
fn extents(loops: &[Vec<[f64; 2]>]) -> Vec<[f64; 2]> {
    let span =
        |l: &Vec<[f64; 2]>, i: usize| l.iter().map(|p| p[i]).fold(f64::NEG_INFINITY, f64::max) - l.iter().map(|p| p[i]).fold(f64::INFINITY, f64::min);
    let mut out: Vec<[f64; 2]> = loops.iter().map(|l| [span(l, 0), span(l, 1)]).collect();
    out.sort_by(|a, b| a[0].total_cmp(&b[0]));
    out
}

/// A tube trimmed to a column's flange tips, its web 96 behind (past the Mating Surface's 10):
/// beside the plate lie the column's faces that face it, the web between its root radii (160 by
/// the column's 600) and the two flange tips beside the plate (12 by 600).
#[test]
fn beside_a_plate_trimmed_to_the_flange_tips_lie_the_web_and_the_tips() {
    let extents = extents(&beside_tube_to(500.0));
    let want = [[12.0, 600.0], [12.0, 600.0], [160.0, 600.0]];
    assert_eq!(extents.len(), 3, "{extents:?}");
    assert!(extents.iter().zip(want).all(|(a, b)| (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3), "{extents:?}");
}

/// A plate on a column's flange, 200 each way so the far flange's inside (188 behind) is in reach:
/// only the flange it sits on, its far flange hidden behind it.
#[test]
fn beside_a_plate_on_a_flange_lies_the_flange_not_the_far_flange_behind_it() {
    let extents = extents(&beside_of(turned(), 500.0, 100.0));
    assert_eq!(extents.len(), 1, "{extents:?}");
    assert!((extents[0][0] - 200.0).abs() < 1e-3 && (extents[0][1] - 600.0).abs() < 1e-3, "{extents:?}");
}

/// Nothing faces the plate within its larger side (120): nothing beside it.
#[test]
fn beside_a_plate_with_nothing_in_reach_lies_nothing() {
    assert!(beside_tube_to(370.0).is_empty(), "the tips 130 away, past the plate's 120");
    let (mut doc, st) = tube_doc();
    let end = end_at(&doc, &st, "T", Vec3::X, 600.0, 2);
    let fr = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end).unwrap();
    let kind = connector(&doc, &st, vec![end], rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![hole(0.0, 0.0)], None, Direction::Inward);
    let fid = doc.add_feature(kind, None).unwrap();
    assert!(beside(&doc, &st, doc.feature(fid).unwrap(), &fr, 0.0, [-40.0, -40.0, 40.0, 40.0], 10.0).is_empty());
}

/// A plate 220 wide across both flange toes of a column (not turned: its toes face −X at x 500,
/// 12 by 600 each, at world z −100..−88 and 88..100; plate x is world Z): the mating face is both
/// toes, coplanar faces of one body. Ø6 holes on either toe read clear and are cut through the
/// flange (200 deep); one between the toes, over the web 96 behind, sits off the member.
#[test]
fn a_plate_across_both_flange_toes_bolts_to_both() {
    let mut doc = Document::new("mating");
    let mut model = crate::Model::new();
    add_member(&mut doc, [[600.0, -300.0], [600.0, 300.0]], column(), "C", json!({}));
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", turned());
    let st = eval_with(&mut model, &doc);
    let before = volume_of(&st, "C");
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let holes = vec![hole(-94.0, 0.0), hole(94.0, 0.0), hole(0.0, 0.0)];
    let fid = add_type(&mut doc, &st, "EP-1", vec![end], rect(-110.0, 110.0, -60.0, 60.0, 10.0), holes, mating_of("6", "0", "0"), Direction::Inward);
    let (report, _) = eval_connector(&mut model, &doc, fid);
    assert_eq!(report.kinds.len(), 1, "{:?}", report.lines);
    let k = &report.kinds[0];
    let states: Vec<HoleState> = k.holes.iter().map(|h| h.state).collect();
    assert_eq!(states, vec![HoleState::Clear, HoleState::Clear, HoleState::Off], "{:?}", report.lines);
    assert_eq!(report.lines, vec!["EP-1.1: hole 3 sits off the member".to_string()]);
    let want = [[12.0, 600.0], [12.0, 600.0]];
    let got = extents(&k.outline);
    assert!(got.len() == 2 && got.iter().zip(want).all(|(a, b)| (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3), "{got:?}");
    // Without the hole between the toes, the column loses exactly the two holes through its toes.
    change_type(&mut doc, fid, |_, holes| holes.truncate(2));
    let (_, after) = eval_connector(&mut model, &doc, fid);
    let lost = before - volume_of(&after, "C");
    let want = 2.0 * std::f64::consts::PI * 3.0 * 3.0 * 200.0;
    assert!(near(lost, want), "{lost} vs {want}");
}

/// Connector `fid`'s plate and holes, changed by `change`.
fn change_type(doc: &mut Document, fid: u64, change: impl FnOnce(&mut Plate, &mut Vec<Hole>)) {
    let Some(FeatureKind::FrameEndPlate { plate, holes, .. }) = doc.feature_mut(fid).map(|f| &mut f.kind) else { panic!() };
    change(plate, holes);
}

#[test]
fn a_wall_scan_is_given_again_for_the_same_body_and_query_and_asked_again_when_either_changes() {
    let (mut doc, _, st) = beam_onto_column(500.0, turned());
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(0.0, 30.0), hole(50.0, 30.0)]);
    let mut model = crate::Model::new();
    let report = |model: &mut crate::Model, doc: &Document| {
        model.evaluate(doc);
        let r = model.result(fid).unwrap();
        assert!(r.error.is_none(), "{:?}", r.error);
        (r.state.mating_report(fid).unwrap().clone(), model.state_before(fid).body("C").unwrap().body.clone())
    };
    WALL_SCANS.set(0);
    let (first, column) = report(&mut model, &doc);
    assert_eq!(WALL_SCANS.get(), 1);
    // A thicker inward plate asks the same of the very same column: given again.
    change_type(&mut doc, fid, |p, _| p.thickness = e("12"));
    let (thicker, same) = report(&mut model, &doc);
    assert!(same.same_shape(&column));
    assert_eq!(WALL_SCANS.get(), 1);
    assert_eq!((&thicker.kinds, &thicker.lines), (&first.kinds, &first.lines));
    // Another model builds the column afresh: another body, scanned again, to the same report.
    let (fresh, other) = report(&mut crate::Model::new(), &doc);
    assert!(!other.same_shape(&column));
    assert_eq!(WALL_SCANS.get(), 2);
    assert_eq!((&fresh.kinds, &fresh.lines), (&first.kinds, &first.lines));
    // A hole moved asks something else: scanned again.
    change_type(&mut doc, fid, |_, h| h[1] = hole(45.0, 30.0));
    let (moved, _) = report(&mut model, &doc);
    assert_eq!(WALL_SCANS.get(), 3);
    assert_eq!(moved.kinds.len(), 1);
    // The editor's scan lines: asked once, then given again (one after another here, so they
    // are counted on this thread).
    SERIAL_SCANS.set(true);
    let lines = moved.scanned(0).unwrap();
    assert_eq!(WALL_SCANS.get(), 4);
    assert_eq!(moved.scanned(0).unwrap(), lines);
    assert_eq!(WALL_SCANS.get(), 4);
    SERIAL_SCANS.set(false);
}

#[test]
fn a_copy_scanned_side_by_side_keeps_the_unchecked_faces_and_scans_the_same() {
    let (mut doc, mut model, st) = beam_onto_column(500.0, turned());
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(0.0, 30.0), hole(50.0, 30.0)]);
    let (report, _) = eval_connector(&mut model, &doc, fid);
    let src = &report.sources[0];
    // As a column built with "Certify geometry" off reports some of its faces.
    let marked = src.body.clone().with_unchecked_faces(vec![0, 2]);
    let copy = copy_of(&marked).unwrap();
    assert!(!copy.same_shape(&marked));
    assert_eq!(copy.unchecked_faces(), vec![0, 2]);
    let q = WallQuery { points: vec![[0.0, 30.0], [50.0, 30.0]], lines: vec![([-90.0, 0.0], [90.0, 0.0])], ..src.query.clone() };
    let scan = |b: &kernel::Body| kernel::probe::probe(b, "test", |p| p.wall_scan(&q)).unwrap().unwrap();
    assert_eq!(scan(&copy), scan(&marked));
}

/// A mating body another kernel holds is scanned by that kernel or not at all: one whose kernel
/// gives no probe session is never copied out as a record, and its refusal is passed on by the
/// wall scan, not read as no wall. A real miss (a face the body has not) is still no wall.
#[test]
fn a_held_mating_body_whose_kernel_refuses_the_scan_is_a_refusal_not_no_wall() {
    #[derive(Debug)]
    struct Loopback(kernel::api::record::brep::Brep);
    impl kernel::api::HeldBody for Loopback {
        fn backend(&self) -> kernel::api::BackendId {
            kernel::api::BackendId("loopback")
        }
        fn export(&self) -> Result<kernel::api::Exported, kernel::api::BackendError> {
            Ok(kernel::api::Exported { record: self.0.clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }
    let (mut doc, mut model, st) = beam_onto_column(500.0, turned());
    let end = end_at(&doc, &st, "B", Vec3::X, 500.0, 1);
    let fid = add_connector(&mut doc, &st, vec![end], rect(-60.0, 60.0, -60.0, 60.0, 10.0), vec![hole(0.0, 30.0), hole(50.0, 30.0)]);
    let (report, _) = eval_connector(&mut model, &doc, fid);
    let src = &report.sources[0];
    let q = WallQuery { points: vec![[0.0, 30.0], [50.0, 30.0]], lines: Vec::new(), ..src.query.clone() };
    let held = kernel::Body::held(std::sync::Arc::new(Loopback(src.body.try_record().unwrap().clone())));
    assert!(copy_of(&held).is_none(), "a held body was copied out as a record");
    for copy in [false, true] {
        let e = scan_wall(&held, &q, copy).unwrap_err().to_string();
        assert!(e.contains("not supported") && e.contains("loopback"), "{e}");
    }
    let past = WallQuery { faces: vec![usize::MAX / 2], ..q.clone() };
    assert!(scan_wall(&src.body, &past, false).unwrap().is_none(), "a real miss reads as no wall");
    assert!(scan_wall(&src.body, &q, false).unwrap().is_some());
}
