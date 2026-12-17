//! A profile picked by the curves around it, and a sketch on the cap such a profile makes, keep
//! working when the sketch's outline is edited so that no profile is bounded by exactly those
//! curves any more: a line that splits the region, a side deleted and drawn again, a notch
//! trimmed into the outline. The feature falls back to the best match and warns; it no longer
//! fails and takes its body (and everything after it) with it.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::MeshGeom;

use crate::Session;

const HOLE: f64 = std::f64::consts::PI * 16.0 * 10.0;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &Session) -> f64 {
    s.model.state().bodies.iter().map(|b| b.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap().measure().volume).sum()
}

fn result(s: &Session, name: &str) -> (Option<String>, Option<String>) {
    let id = s.doc.find_feature(name).unwrap().id;
    let r = s.model.result(id).unwrap();
    (r.error.clone(), r.warning.clone())
}

/// A 40 × 20 plate with a hole: the outline `l1`–`l4` (its width is the parameter `W`) and a
/// circle, the region between them picked by a point and extruded 10 mm.
fn plate() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 10], "radius": 4}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "W"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"point": [10, 10]}], "name": "E1"}));
    assert_eq!(result(&s, "E1"), (None, None));
    assert!((volume(&s) - (8000.0 - HOLE)).abs() < 0.5, "{}", volume(&s));
    s
}

fn edit(s: &mut Session, steps: &[(&str, Value)]) {
    run(s, "sketch.edit", json!({"sketch": "S1"}));
    for (id, p) in steps {
        run(s, id, p.clone());
    }
    run(s, "sketch.finish", json!({}));
}

fn assert_survives(s: &Session, feature: &str, expected: f64, says: &str) {
    let (error, warning) = result(s, feature);
    assert_eq!(error, None, "{feature} keeps its body");
    let warning = warning.unwrap_or_default();
    assert!(warning.contains(says), "{feature}: {warning}");
    assert_eq!(s.model.state().bodies.len(), 1);
    assert!((volume(s) - expected).abs() < 0.5, "{feature}: volume {} (expected {expected})", volume(s));
}

/// A line across the picked region cuts it in two: both pieces together are the region that was
/// picked, so the plate keeps its whole volume (with its hole, which stays a hole).
#[test]
fn an_extrude_survives_a_line_splitting_its_profile() {
    for x in [20, 15] {
        let mut s = plate();
        edit(&mut s, &[("sketch.line", json!({"points": [[x, 0], [x, 20]]}))]);
        assert_survives(&s, "E1", 8000.0 - HOLE, "is cut by another curve now; using the 2 pieces inside it");
    }
}

/// A side deleted and drawn again is a new curve: the profile that shares the other three sides
/// is the plate, and the warning names the side that went and the one that came.
#[test]
fn an_extrude_survives_a_side_deleted_and_drawn_again() {
    for (side, line) in [("l2", [[40, 0], [40, 20]]), ("l3", [[40, 20], [0, 20]])] {
        let mut s = plate();
        edit(&mut s, &[("sketch.delete", json!({"entities": [side]})), ("sketch.line", json!({"points": line}))]);
        assert_survives(&s, "E1", 8000.0 - HOLE, &format!("`{side}` no longer on it"));
        assert!(result(&s, "E1").1.unwrap().contains("shares 3 of its 4 curves"));
    }
}

/// A notch trimmed out of the top side adds curves to the outline: the profile still has all four
/// sides and takes the notch with it.
#[test]
fn an_extrude_survives_a_notch_trimmed_into_its_outline() {
    let mut s = plate();
    edit(
        &mut s,
        &[("sketch.line", json!({"points": [[10, 20], [10, 25], [20, 25], [20, 20]]})), ("sketch.trim", json!({"curve": "l3", "at": [15, 20]}))],
    );
    assert_survives(&s, "E1", 8000.0 + 500.0 - HOLE, "using the profile that shares 4 of its 4 curves");
}

/// Dimension edits still match exactly, with no warning; an outline replaced altogether matches
/// nothing, and that is still an error rather than a guess.
#[test]
fn exact_matches_stay_quiet_and_nothing_plausible_is_an_error() {
    let mut s = plate();
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "60 mm"}));
    assert_eq!(result(&s, "E1"), (None, None));
    assert!((volume(&s) - (12000.0 - HOLE)).abs() < 0.5);
    edit(
        &mut s,
        &[("sketch.delete", json!({"entities": ["l1", "l2", "l3", "l4"]})), ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [50, 20]}))],
    );
    let (error, _) = result(&s, "E1");
    assert!(error.is_some_and(|e| e.contains("no profile of S1 is bounded by exactly")));
    assert!(s.model.state().bodies.is_empty());
}

/// The public example of #9368: a 40 x 20 rectangle with a circle tangent to its top and bottom
/// (radius 10 at (20, 10)), or a ring offset 1 mm around a circle of radius 9 with `offset`.
/// `Gauche` is the region left of the circle, `Disque` (joined) the disc or the ring.
fn rectangle_and_circle(offset: bool) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 10], "radius": if offset { 9 } else { 10 }}));
    if offset {
        run(&mut s, "sketch.offset", json!({"curves": ["c1"], "distance": 1, "side": [20, 25]}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"point": [3, 10]}], "name": "Gauche"}));
    let disque = if offset { [20.0, 19.5] } else { [20.0, 15.0] };
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"point": disque}], "operation": "join", "name": "Disque"}));
    s
}

/// A line from the top side to the circle cuts a sliver off the left region and gives the circle
/// more arcs: the disc is still the same region, so it is found without a word, and the left region
/// is still found, as its two pieces.
#[test]
fn an_extrude_survives_a_line_ending_on_a_circle_split_by_tangents() {
    let mut s = rectangle_and_circle(false);
    edit(&mut s, &[("sketch.line", json!({"points": [[14, 20], [14, 18]]}))]);
    assert_eq!(result(&s, "Disque"), (None, None));
    let (error, warning) = result(&s, "Gauche");
    assert_eq!(error, None);
    assert!(warning.unwrap_or_default().contains("2 pieces"));
    assert!((volume(&s) - 5570.6).abs() < 0.5, "volume {}", volume(&s));
}

/// Same sketch with a ring offset from a circle: the loops name the offset's output. The line
/// cuts the left region (its closed loop is taken as two pieces, with a warning), and the ring,
/// only given more arcs, is found as it was.
#[test]
fn an_extrude_with_an_offset_curve_survives_a_line_splitting_its_profile() {
    let mut s = rectangle_and_circle(true);
    edit(&mut s, &[("sketch.line", json!({"points": [[14, 20], [14, 18]]}))]);
    let (error, warning) = result(&s, "Gauche");
    assert_eq!(error, None);
    assert!(warning.unwrap_or_default().contains("2 pieces"));
    assert_eq!(result(&s, "Disque"), (None, None));
    assert!((volume(&s) - 3026.2).abs() < 0.5, "volume {}", volume(&s));
}

/// A block `E1` with a sketch `S2` on its top cap and a hole cut from it, `E2`.
fn block_with_hole() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "40 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": "W"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "name": "E1"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 10]}, "name": "S2"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "3 mm", "direction": "negative", "operation": "cut", "name": "E2"}));
    for f in ["E1", "S2", "E2"] {
        assert_eq!(result(&s, f).0, None, "{f}");
    }
    s
}

fn hole_volume() -> f64 {
    std::f64::consts::PI * 9.0 * 3.0
}

fn assert_hole_follows(s: &Session, block: f64, sketch_warns: bool) {
    let (error, warning) = result(s, "S2");
    assert_eq!(error, None, "S2 keeps its face");
    if sketch_warns {
        let warning = warning.unwrap_or_default();
        assert!(warning.contains("the face this sketch sits on, the top cap of E1"), "{warning}");
        assert!(warning.contains("using the top cap of E1 as it is now"), "{warning}");
    }
    assert_eq!(result(s, "E2").0, None, "the hole after it is still cut");
    let id = s.doc.find_feature("S2").unwrap().id;
    let plane = s.model.state().sketch(id).unwrap().plane;
    assert!((plane.origin.z - 10.0).abs() < 1e-9, "{plane:?}");
    assert!((volume(s) - (block - hole_volume())).abs() < 0.5, "volume {} (expected {})", volume(s), block - hole_volume());
}

/// The base sketch cut by a line still makes one block with one top cap.
#[test]
fn a_sketch_on_a_cap_survives_a_line_splitting_the_base_profile() {
    let mut s = block_with_hole();
    edit(&mut s, &[("sketch.line", json!({"points": [[20, 0], [20, 20]]}))]);
    assert_hole_follows(&s, 8000.0, false);
}

/// A side of the base sketch deleted and drawn again: the cap is bounded by a new curve.
#[test]
fn a_sketch_on_a_cap_survives_a_base_side_deleted_and_drawn_again() {
    let mut s = block_with_hole();
    edit(&mut s, &[("sketch.delete", json!({"entities": ["l2"]})), ("sketch.line", json!({"points": [[40, 0], [40, 20]]}))]);
    assert_hole_follows(&s, 8000.0, true);
    assert!(result(&s, "S2").1.unwrap().contains("`l2` no longer around it"));
}

/// A corner notch trimmed into the base sketch.
#[test]
fn a_sketch_on_a_cap_survives_a_notch_trimmed_into_the_base_outline() {
    let mut s = block_with_hole();
    edit(
        &mut s,
        &[
            ("sketch.line", json!({"points": [[0, 15], [5, 15], [5, 20]]})),
            ("sketch.trim", json!({"curve": "l4", "at": [0, 18]})),
            ("sketch.trim", json!({"curve": "l3", "at": [2, 20]})),
        ],
    );
    assert_hole_follows(&s, 8000.0 - 25.0 * 10.0, true);
}

/// The base extrude picked by a point (stored by its curves) and the sketch on its cap both
/// survive the outline being edited.
#[test]
fn a_picked_profile_and_the_sketch_on_its_cap_survive_together() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"point": [10, 10]}], "name": "E1"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 10]}, "name": "S2"}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "3 mm", "direction": "negative", "operation": "cut", "name": "E2"}));
    edit(&mut s, &[("sketch.delete", json!({"entities": ["l2"]})), ("sketch.line", json!({"points": [[40, 0], [40, 20]]}))]);
    assert!(result(&s, "E1").1.is_some_and(|w| w.contains("`l2` no longer on it")));
    assert_hole_follows(&s, 8000.0, true);
    // Saved and opened again, it evaluates the same way.
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    assert_hole_follows(&reopened, 8000.0, true);
}

/// The halves of the lens (upper picks) and of the lower crescent (lower picks).
const TWIN_PICKS: [[f64; 2]; 4] = [[-1.26, 19.7], [1.26, 19.7], [-0.5, 16.5], [0.5, 16.5]];

/// Two circles of radius `r` 0.6 mm apart and a fixed line through both centres, drawn on from
/// below and ending just above the lower circle: on r = 3.04 mm the line cuts the lens and the
/// lower crescent into mirror twins, which the curves around them can't tell apart.
fn twin_sketch(r: &str) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": r}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "s"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 19.4], "radius": 3.04}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": "2*r"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 20], "radius": 3.04}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c2"], "type": "diameter", "value": "2*r"}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c1.center", "fixed": true}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c2.center", "fixed": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, 1.75], [0, 22.5]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1", "fixed": true}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// [`twin_sketch`] with the regions at `picks` picked by points and extruded 2 mm as `E`.
fn twin_regions(r: &str, picks: &[[f64; 2]]) -> Session {
    let mut s = twin_sketch(r);
    let profiles: Vec<Value> = picks.iter().map(|p| json!({"point": p})).collect();
    run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": profiles, "distance": 2, "name": "E"}));
    assert_eq!(result(&s, "E").0, None, "E builds on r = {r}");
    s
}

/// The radius grows until the line's end lies inside the lens, so the line no longer cuts it and
/// the sketch has other regions. The extrude still builds the regions under its points: the lens
/// once (both its halves were picked) and the two halves of the crescent, as an extrude made on
/// the new radius does (#22390).
#[test]
fn twin_regions_picked_by_points_follow_a_change_of_the_regions() {
    let mut s = twin_regions("3.04 mm", &TWIN_PICKS);
    let saved = serde_json::to_value(&s.doc.find_feature("E").unwrap().kind).unwrap().to_string();
    assert!(saved.contains("\"points\""), "the picks are saved by their points: {saved}");
    let before = volume(&s);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "3.45 mm"}));
    assert_eq!(result(&s, "E").0, None);
    let changed = volume(&s);
    let built = volume(&twin_regions("3.45 mm", &TWIN_PICKS[1..]));
    assert!((changed - built).abs() < 1e-3, "{changed} after the change, {built} built so (before {before})");
    assert!(changed > before, "the regions grew with r: {before} to {changed}");
}

/// The profile indices of the regions under `points` in sketch `s`, as a script or an importer
/// that matched the regions itself gives them.
fn indices_at(s: &Session, points: &[[f64; 2]]) -> Vec<usize> {
    let id = s.doc.find_feature("s").unwrap().id;
    let st = s.model.state();
    let profiles = &st.sketch(id).unwrap().profiles;
    points.iter().map(|p| solidcraft_sketch::profile_at_point(profiles, solidcraft_kernel::api::record::Vec2::new(p[0], p[1])).unwrap()).collect()
}

/// The same twins picked by their indices, as Maverick's translator picks them: after the change
/// the extrude builds the regions an extrude made on the new radius builds, with no error.
#[test]
fn twin_regions_picked_by_index_follow_a_change_of_the_regions() {
    let mut s = twin_sketch("3.04 mm");
    let indices = indices_at(&s, &TWIN_PICKS);
    assert_eq!(indices.iter().collect::<std::collections::BTreeSet<_>>().len(), 4, "four regions: {indices:?}");
    run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": indices, "distance": 2, "name": "E"}));
    assert_eq!(result(&s, "E").0, None);
    let saved = serde_json::to_value(&s.doc.find_feature("E").unwrap().kind).unwrap().to_string();
    assert!(saved.contains("\"sided_curves\""), "the picks are saved by the sides of their curves: {saved}");
    assert_eq!(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), *s.doc, "the saved picks reopen");
    let before = volume(&s);
    let by_points = volume(&twin_regions("3.04 mm", &TWIN_PICKS));
    assert!((before - by_points).abs() < 1e-3, "{before} by index, {by_points} by points");
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "3.45 mm"}));
    assert_eq!(result(&s, "E").0, None);
    let changed = volume(&s);
    let built = volume(&twin_regions("3.45 mm", &TWIN_PICKS[1..]));
    assert!((changed - built).abs() < 1e-3, "{changed} after the change, {built} built so (before {before})");
}

/// A ring between two fixed circles at the origin, `c1` (radius 12) and `c2` (radius 4), a fixed
/// line `l1` up the y axis from inside `c2` to (0, 14.5), and a circle `c3` of radius `r` with
/// its centre fixed at (0, 11), crossing `c1`. The line cuts the ring open into a C, which lies
/// on both sides of it, and cuts the part of `c3` inside `c1` into mirror twins. On r = 5 mm it
/// ends inside the part of `c3` outside `c1`; on r = 3 mm it runs through it and cuts it in two.
fn slit_ring(r: &str) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": r}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "s"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 12}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 4}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c2", "fixed": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, 2], [0, 14.5]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1", "fixed": true}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 11], "radius": 5}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c3"], "type": "diameter", "value": "2*r"}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c3.center", "fixed": true}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The C and the two twins inside `c1` and `c3`.
const SLIT_RING_PICKS: [[f64; 2]; 3] = [[-8.0, 0.0], [-1.0, 9.5], [1.0, 9.5]];

/// The C and both twins picked by index. The C lies on both sides of `l1`, and the pick is still
/// saved by the sides of its curves, where it was saved by its indices: after the change cuts the
/// region above `c1` in two, which moves the indices after it, the extrude builds the same three
/// regions, not a half of that region. The twins are exactly the part of `c3` the C lacks, so
/// together they are the whole ring, 2 mm deep, on either radius.
#[test]
fn twins_picked_by_index_beside_a_region_on_both_sides_of_a_line_follow_a_change() {
    let ring = std::f64::consts::PI * (12.0 * 12.0 - 4.0 * 4.0) * 2.0;
    let mut s = slit_ring("5 mm");
    let indices = indices_at(&s, &SLIT_RING_PICKS);
    assert_eq!(indices.iter().collect::<std::collections::BTreeSet<_>>().len(), 3, "three regions: {indices:?}");
    run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": indices, "distance": 2, "name": "E"}));
    assert_eq!(result(&s, "E").0, None);
    let saved = serde_json::to_value(&s.doc.find_feature("E").unwrap().kind).unwrap().to_string();
    assert!(saved.contains("\"sided_curves\"") && saved.contains("\"both\""), "saved by the sides of their curves: {saved}");
    assert_eq!(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), *s.doc, "the saved picks reopen");
    assert!((volume(&s) - ring).abs() < 0.5, "{} on r = 5 mm (expected {ring})", volume(&s));
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "3 mm"}));
    assert_ne!(indices_at(&s, &SLIT_RING_PICKS), indices, "the change moves the indices");
    assert_eq!(result(&s, "E"), (None, None));
    assert!((volume(&s) - ring).abs() < 0.5, "{} on r = 3 mm (expected {ring})", volume(&s));
}

/// Older designs saved twins by ordinal. A dimension edit can insert regions before those
/// ordinals. The radius change leaves the selected C and twins forming the same complete ring.
#[test]
fn legacy_twin_extrude_keeps_its_regions_when_a_sketch_dimension_changes() {
    use solidcraft_doc::{Document, FeatureKind, ProfileSel};

    let ring = std::f64::consts::PI * (12.0 * 12.0 - 4.0 * 4.0) * 2.0;
    let mut s = slit_ring("5 mm");
    let indices = indices_at(&s, &SLIT_RING_PICKS);
    run(&mut s, "solid.extrude", json!({"sketch":"s","profiles":indices,"distance":2,"name":"E"}));
    let id = s.doc.find_feature("E").unwrap().id;
    let FeatureKind::Extrude { profiles, .. } = &mut s.doc_mut().feature_mut(id).unwrap().kind else {
        panic!("E is an extrude");
    };
    *profiles = ProfileSel::Indices { indices };
    let mut s = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
    let original = s.doc.clone();
    assert!((volume(&s) - ring).abs() < 0.5);

    run(&mut s, "sketch.edit", json!({"sketch":"s"}));
    run(&mut s, "parameters.change", json!({"name":"r","expression":"3 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    assert!((volume(&s) - ring).abs() < 0.5, "volume {} (expected {ring})", volume(&s));

    let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!((volume(&reopened) - ring).abs() < 0.5);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, original);

    run(&mut s, "sketch.edit", json!({"sketch":"s"}));
    run(&mut s, "parameters.change", json!({"name":"r","expression":"3 mm"}));
    run(&mut s, "sketch.cancel", json!({}));
    assert_eq!(s.doc, original);
}

/// A fixed circle `c1` (radius 10) cut in half by a fixed line `l1`, and a circle `c2` of radius
/// `r2` with its centre fixed at (3, 10). On r2 = 2 mm `c2` cuts `c1` but not `l1`: only the right
/// half touches it, so the curves around the right half (`c1`, `l1`, `c2`) name it alone.
fn half_and_bite(r2: &str) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "r2", "expression": r2}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "s"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, -15], [0, 15]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l1", "fixed": true}));
    run(&mut s, "sketch.circle.center", json!({"center": [3, 10], "radius": 2}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c2"], "type": "diameter", "value": "2*r2"}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c2.center", "fixed": true}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// #23291: the right half, picked by a point or by its index, is saved by its curves and the side
/// of each it lies on. On r2 = 4 mm `c2` crosses `l1` too, so both halves are bounded by `c1`,
/// `l1` and `c2`; the extrude still builds the right half (the one right of `l1`), as an extrude
/// made on 4 mm does, where it failed with "2 profiles of s are bounded by exactly the curves".
#[test]
fn a_region_a_change_makes_a_twin_of_another_keeps_building() {
    let built = {
        let mut s = half_and_bite("4 mm");
        run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": [{"point": [5, 0]}], "distance": 2, "name": "E"}));
        volume(&s)
    };
    for by_index in [false, true] {
        let mut s = half_and_bite("2 mm");
        let profiles = if by_index { json!(indices_at(&s, &[[5.0, 0.0]])) } else { json!([{"point": [5, 0]}]) };
        run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": profiles, "distance": 2, "name": "E"}));
        assert_eq!(result(&s, "E").0, None);
        let saved = serde_json::to_value(&s.doc.find_feature("E").unwrap().kind).unwrap().to_string();
        assert!(saved.contains("\"curves\"") && saved.contains("\"sides\""), "saved by its curves and their sides: {saved}");
        assert_eq!(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), *s.doc, "the saved pick reopens");
        let before = volume(&s);
        run(&mut s, "parameters.change", json!({"name": "r2", "expression": "4 mm"}));
        assert_eq!(result(&s, "E").0, None, "by index: {by_index}");
        let changed = volume(&s);
        assert!((changed - built).abs() < 1e-3, "by index: {by_index}: {changed} after the change, {built} built so (before {before})");
        assert!(changed < before, "the bite grew into the right half: {before} to {changed}");
    }
}

/// The area (mm²) of the lens inside a circle of radius 20 and one of radius 10 whose centres are
/// 25 mm apart, worked out once, to 1e-9, from the closed form for two circles of radii r1, r2 at
/// distance d: r1² acos((d² + r1² - r2²) / (2 d r1)) + r2² acos((d² + r2² - r1²) / (2 d r2)) -
/// sqrt((r1 + r2 - d)(d + r1 - r2)(d - r1 + r2)(d + r1 + r2)) / 2.
const LENS: f64 = 52.241930206;

/// A circle `c1` (radius 20 at the origin) crossed at its top by a circle `c2` (radius 10 at
/// (0, 25)), and a circle `c3` (radius 3) whose centre lies 6.5 mm below `c2`'s and `d` to its
/// right. On d = 20 mm `c3` stands apart; on d = 8 mm it covers the right corner of the lens inside
/// both circles and cuts it into two pieces, both inside `c1` and inside `c2`.
fn lens_and_moving_circle(d: &str) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": d}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "s"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 25], "radius": 10}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c2", "fixed": true}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 18.5], "radius": 3}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c3"], "type": "diameter", "value": "6 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c2.center", "c3.center"], "type": "distance_x", "value": "d"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c2.center", "c3.center"], "type": "distance_y", "value": "6.5 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The lens of [`lens_and_moving_circle`], picked by its index, is saved by the sides of its
/// curves (inside `c1`, inside `c2`: the regions beside it have the same curves). When `c3` moves
/// in and cuts it, both pieces lie inside `c1` and inside `c2`: no profile lies so exactly, and
/// neither piece is a better match than the other. Together they are the lens, so the extrude
/// builds both, with a note, where it failed "unknown profile inside c1, inside c2".
#[test]
fn a_sided_pick_cut_into_pieces_builds_its_pieces() {
    let mut s = lens_and_moving_circle("20 mm");
    let lens = indices_at(&s, &[[0.0, 17.5]]);
    run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": lens, "distance": 2, "name": "E"}));
    assert_eq!(result(&s, "E"), (None, None));
    let saved = serde_json::to_value(&s.doc.find_feature("E").unwrap().kind).unwrap().to_string();
    assert!(saved.contains("\"sided_curves\""), "the pick is saved by the sides of its curves: {saved}");
    let expected = LENS * 2.0;
    assert!((volume(&s) - expected).abs() < 0.05, "volume {} (expected {expected})", volume(&s));
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "8 mm"}));
    let (error, warning) = result(&s, "E");
    assert_eq!(error, None, "the extrude keeps its body");
    let warning = warning.unwrap_or_default();
    assert!(warning.contains("is cut by another curve now; using the 2 pieces inside it"), "{warning}");
    assert!((volume(&s) - expected).abs() < 0.05, "volume {} (expected {expected})", volume(&s));
}

/// The lens of two circles (`c1` radius 20, `c2` radius 10, centres 25 mm apart along the
/// direction (0.6, 0.8)) with a circle `c3` of radius 0.5 inside it, a hole of the lens; all three
/// follow `c1`'s centre, which lies `t` right of the origin and 30 mm above it. Three fixed lines
/// `l1`–`l3` stand near (50, 30): on t = 120 mm they cross only each other, far from the
/// circles; on t = 50 mm all three run right across the lens and cross inside it, so they cut it
/// into seven pieces, one of them a small triangle bounded by the three lines alone.
fn lens_with_island_and_lines(t: &str) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "t", "expression": t}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "s"}));
    run(&mut s, "sketch.circle.center", json!({"center": [120, 30], "radius": 20}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": "40 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "c1.center"], "type": "distance_x", "value": "t"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "c1.center"], "type": "distance_y", "value": "30 mm"}));
    run(&mut s, "sketch.circle.center", json!({"center": [135, 50], "radius": 10}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c2"], "type": "diameter", "value": "20 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1.center", "c2.center"], "type": "distance_x", "value": "15 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1.center", "c2.center"], "type": "distance_y", "value": "20 mm"}));
    run(&mut s, "sketch.circle.center", json!({"center": [131.52, 45.36], "radius": 0.5}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c3"], "type": "diameter", "value": "1 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1.center", "c3.center"], "type": "distance_x", "value": "11.52 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1.center", "c3.center"], "type": "distance_y", "value": "15.36 mm"}));
    for (id, points) in [("l1", [[47.6, 51.8], [71.6, 33.8]]), ("l2", [[54.0, 42.0], [67.6, 46.8]]), ("l3", [[60.4, 37.2], [61.2, 51.6]])] {
        run(&mut s, "sketch.line", json!({"points": points}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": id, "fixed": true}));
    }
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The lens of [`lens_with_island_and_lines`], picked by its index, is saved by the sides of its
/// curves. When it moves onto the lines, they cut it into seven pieces; the middle triangle
/// touches neither `c1` nor `c2` but shares its lines with the pieces around it, so it is taken
/// too, and the extrude is the whole lens again, where it had a hole in the middle. The disc inside
/// `c3`, a hole of the lens when it was picked, touches no curve of the pieces around it and stays
/// a hole.
#[test]
fn a_sided_pick_cut_into_pieces_keeps_a_middle_piece_and_its_island_hole() {
    let mut s = lens_with_island_and_lines("120 mm");
    let lens = indices_at(&s, &[[129.9, 43.2]]);
    run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": lens, "distance": 2, "name": "E"}));
    assert_eq!(result(&s, "E"), (None, None));
    let saved = serde_json::to_value(&s.doc.find_feature("E").unwrap().kind).unwrap().to_string();
    assert!(saved.contains("\"sided_curves\""), "the pick is saved by the sides of its curves: {saved}");
    let expected = (LENS - std::f64::consts::PI * 0.25) * 2.0;
    assert!((volume(&s) - expected).abs() < 0.05, "volume {} (expected {expected})", volume(&s));
    run(&mut s, "parameters.change", json!({"name": "t", "expression": "50 mm"}));
    let (error, warning) = result(&s, "E");
    assert_eq!(error, None, "the extrude keeps its body");
    let warning = warning.unwrap_or_default();
    assert!(warning.contains("is cut by another curve now; using the 7 pieces inside it (islands inside it stay holes)"), "{warning}");
    assert!((volume(&s) - expected).abs() < 0.05, "volume {} (expected {expected})", volume(&s));
}

/// [`half_and_bite`] with a fixed line `l2` from (2, 5) to (12, 5): on r2 = 2 mm it ends inside the
/// right half; on r2 = 5.5 mm its end lies inside `c2`, which crosses `l1`, so the line cuts the
/// right half into a piece above it (bounded by `c1`, `c2` and `l2`, not `l1`) and one below.
/// The right half, picked by its index, is saved by its curves and their sides; after the change
/// those curves bound twins (the left half, and the pieces of `c2` inside `c1`), and none lies on
/// the saved sides. The extrude builds both pieces, as an extrude of the right half made on
/// 5.5 mm without the line does, where it failed "profiles of s are bounded by exactly the curves".
#[test]
fn a_curve_pick_with_sides_cut_into_pieces_builds_its_pieces() {
    let built = {
        let mut s = half_and_bite("5.5 mm");
        run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": [{"point": [5, 0]}], "distance": 2, "name": "E"}));
        volume(&s)
    };
    let mut s = half_and_bite("2 mm");
    run(&mut s, "sketch.edit", json!({"sketch": "s"}));
    run(&mut s, "sketch.line", json!({"points": [[2, 5], [12, 5]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "l2", "fixed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let half = indices_at(&s, &[[5.0, 0.0]]);
    run(&mut s, "solid.extrude", json!({"sketch": "s", "profiles": half, "distance": 2, "name": "E"}));
    assert_eq!(result(&s, "E"), (None, None));
    let saved = serde_json::to_value(&s.doc.find_feature("E").unwrap().kind).unwrap().to_string();
    assert!(saved.contains("\"curves\"") && saved.contains("\"sides\"") && !saved.contains("l2"), "saved by its curves and their sides: {saved}");
    run(&mut s, "parameters.change", json!({"name": "r2", "expression": "5.5 mm"}));
    let (error, warning) = result(&s, "E");
    assert_eq!(error, None, "the extrude keeps its body");
    let warning = warning.unwrap_or_default();
    assert!(warning.contains("is cut by another curve now; using the 2 pieces inside it"), "{warning}");
    let changed = volume(&s);
    assert!((changed - built).abs() < 1e-3, "{changed} after the change, {built} built so");
}

/// A stopper sliver: a circle `c1` of radius 23.6, a caliber circle `c3` (diameter `cal`) centred
/// on a construction circle of radius 23.4, and a degree-5 spline `s1` from `c1` to `c3`, tangent
/// to `c3`. The sliver between the three, picked by index with exact regions, is extruded 2 mm.
fn stopper(cal: &str, pick: Value) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "cal", "expression": cal}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "stopper"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 23.6, "connect": false}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 23.4, "connect": false}));
    run(&mut s, "sketch.construction", json!({"curves": ["c2"], "value": true}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 23.4], "radius": 3.04, "connect": false}));
    let points = [
        [-2.279998, 23.489606],
        [-2.300298, 23.673073],
        [-2.327935, 24.032397],
        [-2.33052, 24.548565],
        [-2.250822, 25.187984],
        [-1.944833, 25.866119],
        [-1.43092, 26.250652],
        [-0.818066, 26.405556],
        [-0.292248, 26.44],
        [0.0, 26.44],
    ];
    run(&mut s, "sketch.spline.control_point_5", json!({"points": points}));
    run(&mut s, "sketch.point", json!({"point": [-3.039998, 23.403385], "connect": false, "id": "q4"}));
    for (a, b) in [("c1.center", "origin"), ("c2.center", "origin"), ("c3.center", "c2"), ("q4", "c3"), ("q4", "c1"), ("p1", "c1"), ("p10", "c3")] {
        run(&mut s, "sketch.constraint.coincident", json!({"a": a, "b": b}));
    }
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["origin", "c3.center"], "mode": "vertical"}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["c3.center", "p10"], "mode": "vertical"}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": "s1", "b": "c3"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": "47.2 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c2"], "type": "diameter", "value": "46.8 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c3"], "type": "diameter", "value": "cal"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["q4", "p1"], "type": "horizontal", "value": "cal / 8"}));
    run(&mut s, "sketch.finish", json!({}));
    let mut extrude = json!({"sketch": "stopper", "operation": "new", "name": "E", "distance": "2 mm"});
    if let (Some(e), Some(p)) = (extrude.as_object_mut(), pick.as_object()) {
        e.extend(p.clone());
    }
    run(&mut s, "solid.extrude", extrude);
    assert_eq!(result(&s, "E"), (None, None));
    s
}

/// The spline is kept as many pieces, and the curves saved for the sliver name it once per piece
/// on the sliver's edge. A bigger caliber moves the sliver along the spline, so it touches a
/// different number of pieces; no other curve cuts the spline there. The sliver is found by the
/// order of its curves round it, `c1`, `s1`, `c3`, never as the region across the spline, which
/// is bounded by the same three curves the other way round.
#[test]
fn an_extrude_keeps_a_sliver_on_a_spline_whose_pieces_change_with_a_parameter() {
    let mut s = stopper("6.08 mm", json!({"profiles": [3], "exact_regions": true}));
    let built = volume(&s);
    assert!((built - 2.0 * 1.0539).abs() < 1e-2, "the sliver, 1.054 mm² by 2 mm: {built}");
    for cal in ["6.83 mm", "8.1 mm", "4.98 mm"] {
        run(&mut s, "parameters.change", json!({"name": "cal", "expression": cal}));
        assert_eq!(result(&s, "E"), (None, None), "cal {cal}");
        // The sliver now: the region on `c1` left of the caliber circle (the region across the
        // spline lies right of it, and the lens between the spline and `c3` doesn't touch `c1`).
        let inspected = run(&mut s, "sketch.inspect", json!({"sketch": "stopper"}));
        let sliver: Vec<f64> = inspected["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["curves"].as_array().unwrap().iter().any(|c| c == "c1") && p["centroid_sketch"][0].as_f64().unwrap() < -1.0)
            .map(|p| p["area_mm2"].as_f64().unwrap())
            .collect();
        assert_eq!(sliver.len(), 1, "cal {cal}: {inspected}");
        if cal == "6.83 mm" {
            // A command's pick stays exact: the saved list names no profile exactly now.
            let saved = match &s.doc.features.last().unwrap().kind {
                solidcraft_doc::FeatureKind::Extrude { profiles, .. } => profiles.clone(),
                k => panic!("{k:?}"),
            };
            let sketch = &s.model.state().sketches[0];
            assert!(solidcraft_doc::profile_selection_indices(sketch, &saved).is_err(), "{saved:?}");
            assert!(solidcraft_doc::profile_selection_indices_lenient(sketch, &saved).is_ok());
        }
        let changed = volume(&s);
        // The measure is of the mesh: a thousandth of the volume covers its chords.
        assert!((changed - 2.0 * sliver[0]).abs() < 2e-3 * changed, "cal {cal}: {changed}, the sliver is {} mm²", sliver[0]);
    }
}

/// A 40 x 20 x 10 block and a sketch `S2` on its bottom with three circles of radius 3, all cut
/// through by `Holes`, `holes` of the circles picked by their curves (`picks`).
fn block_with_three_holes(picks: Value, holes: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "name": "E1"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S2"}));
    for x in [10, 20, 30] {
        run(&mut s, "sketch.circle.center", json!({"center": [x, 10], "radius": 3}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S2", "distance": "10 mm", "operation": "cut", "profiles": picks, "name": "Holes"}));
    assert_eq!(result(&s, "Holes"), (None, None));
    assert!((volume(&s) - (8000.0 - holes * HOLE_3)).abs() < 0.5, "{}", volume(&s));
    s
}

const HOLE_3: f64 = std::f64::consts::PI * 9.0 * 10.0;

fn edit_s2(s: &mut Session, deleted: &[&str]) {
    run(s, "sketch.edit", json!({"sketch": "S2"}));
    run(s, "sketch.delete", json!({"entities": deleted}));
    run(s, "sketch.finish", json!({}));
}

/// A circle deleted from the sketch a cut picks it in: the cut leaves that loop out with a warning
/// that names it, and the other circles still cut. Deleting every picked circle is still an error.
#[test]
fn a_cut_leaves_out_a_circle_deleted_from_its_sketch() {
    for picks in [json!([["c1"], ["c2"], ["c3"]]), json!([["c1"], {"point": [20, 10]}, ["c3"]])] {
        let mut s = block_with_three_holes(picks.clone(), 3.0);
        edit_s2(&mut s, &["c1"]);
        let (error, warning) = result(&s, "Holes");
        assert_eq!(error, None, "{picks}");
        let warning = warning.unwrap_or_default();
        assert!(
            warning.contains("no profile of S2 is bounded by exactly `c1` any more (each of those curves deleted or made construction)"),
            "{picks}: {warning}"
        );
        assert!((volume(&s) - (8000.0 - 2.0 * HOLE_3)).abs() < 0.5, "{picks}: {}", volume(&s));
    }
    let mut s = block_with_three_holes(json!([["c1"], ["c2"]]), 2.0);
    edit_s2(&mut s, &["c1", "c2"]);
    let (error, _) = result(&s, "Holes");
    let error = error.unwrap_or_default();
    assert!(error.contains("no profile of S2 is bounded by exactly the curves [\"c1\"]"), "{error}");
}

/// A quadrilateral `l1`-`l4` (bottom, right, left, sloped top) whose sloped side `l4` makes the angle `A`
/// with the bottom `l1` and ends on the right side; extruded 5 mm, picked by index (saved by its curves and their sides). With
/// `split` the right side is drawn as two lines, `l2` and `l5`, meeting halfway up, bent 0.5 mm out.
fn sloped_quad(a: &str, split: bool) -> Session {
    sloped_quad_picked(a, split)
}

fn sloped_quad_picked(a: &str, split: bool) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "A", "expression": a}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "s"}));
    let top = if split { 1.35 } else { 2.7 };
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [0, 0]], "connect": false}));
    let bend = if split { 0.5 } else { 0.0 };
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [bend, top]], "connect": false}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 0], [-20, 10]], "connect": false}));
    run(&mut s, "sketch.line", json!({"points": [[-20, 10], [bend, 2.7]], "connect": false}));
    let mut joins = vec![("l1.end", "l2.start"), ("l1.start", "l3.start"), ("l3.end", "l4.start"), ("origin", "l1.end")];
    if split {
        run(&mut s, "sketch.line", json!({"points": [[bend, 1.35], [bend, 2.7]], "connect": false}));
        joins.extend([("l2.end", "l5.start"), ("l5.end", "l4.end")]);
    } else {
        joins.push(("l2.end", "l4.end"));
    }
    for (a, b) in joins {
        run(&mut s, "sketch.constraint.coincident", json!({"a": a, "b": b}));
    }
    let rights: &[&str] = if split { &["l5", "l3"] } else { &["l2", "l3"] };
    for line in rights {
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": line, "mode": "vertical"}));
    }
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "horizontal"}));
    if split {
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l2.end"], "type": "distance_x", "value": "0.5 mm"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l2.end"], "type": "distance_y", "value": "1.35 mm"}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "distance", "value": "20 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l3"], "type": "distance", "value": "10 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l4", "l1"], "type": "angle", "value": "A"}));
    run(&mut s, "sketch.finish", json!({}));
    let inside = indices_at(&s, &[[-10.0, 2.0]]);
    run(&mut s, "solid.extrude", json!({"sketch": "s", "distance": "5 mm", "profiles": inside, "name": "E1"}));
    s
}

/// A steeper `l4` ends below `l1`, so it crosses `l1` and the region splits into a triangle that lies
/// where the quadrilateral did and a sliver below `l1`. Each shares three of the four saved curves
/// (with the right side drawn as two lines, the sliver can share as many as the triangle, or more),
/// so the curves alone tie or pick the sliver; the saved sides do not: the sliver lies on the other
/// side of `l1` and `l4`. The extrude takes the triangle, with a note, and goes back to the
/// quadrilateral at the old angle.
#[test]
fn a_pick_whose_region_splits_off_a_sliver_keeps_the_piece_on_the_same_sides() {
    // 30 degrees: the sliver is the smaller piece; 60: it is the larger one (area 71 against 29), and
    // still loses, since neither size nor nearness decides it, the sides do.
    for (degrees, cot, split) in [(30, 3f64.sqrt(), false), (30, 3f64.sqrt(), true), (60, 1.0 / 3f64.sqrt(), false), (60, 1.0 / 3f64.sqrt(), true)] {
        let triangle = 0.5 * (10.0 * cot) * 10.0 * 5.0;
        let mut s = sloped_quad("20 deg", split);
        assert_eq!(result(&s, "E1"), (None, None), "split {split}, {degrees} deg");
        let saved = serde_json::to_value(&s.doc.find_feature("E1").unwrap().kind).unwrap().to_string();
        assert!(saved.contains("\"sides\""), "the pick is saved with its sides: {saved}");
        let quad = volume(&s);
        run(&mut s, "parameters.change", json!({"name": "A", "expression": format!("{degrees} deg")}));
        let (error, warning) = result(&s, "E1");
        assert_eq!(error, None, "the extrude keeps its body (split {split}, {degrees} deg)");
        assert!(warning.unwrap_or_default().contains("no profile of s"), "a note says the profile changed (split {split}, {degrees} deg)");
        let tolerance = if split { 5.0 } else { 0.05 };
        assert!((volume(&s) - triangle).abs() < tolerance, "volume {} (expected {triangle}, split {split})", volume(&s));
        run(&mut s, "parameters.change", json!({"name": "A", "expression": "20 deg"}));
        assert_eq!(result(&s, "E1"), (None, None), "split {split}, {degrees} deg");
        assert!((volume(&s) - quad).abs() < 1e-6, "split {split}, {degrees} deg");
    }
}

/// What the sides decide is saved with the design: the small shape built at 30 degrees builds the
/// same after the design is written and read again, at 30 degrees and back at 20.
#[test]
fn a_pick_that_kept_the_piece_on_its_sides_builds_the_same_after_save_and_reopen() {
    let mut s = sloped_quad("20 deg", false);
    let quad = volume(&s);
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "30 deg"}));
    let triangle = volume(&s);
    assert!((triangle - 0.5 * (10.0 * 3f64.sqrt()) * 10.0 * 5.0).abs() < 0.05, "{triangle}");
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(result(&again, "E1").0, None);
    assert!((volume(&again) - triangle).abs() < 1e-6, "{}", volume(&again));
    run(&mut again, "parameters.change", json!({"name": "A", "expression": "20 deg"}));
    assert_eq!(result(&again, "E1"), (None, None));
    assert!((volume(&again) - quad).abs() < 1e-6);
}

/// Take the saved sides out of every pick of a design, as designs saved before they existed have it.
fn without_sides(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("sides");
            map.values_mut().for_each(without_sides);
        }
        Value::Array(items) => items.iter_mut().for_each(without_sides),
        _ => {}
    }
}

/// A design saved without sides: when its region splits into a sliver and a triangle that tie on
/// the curves they share, nothing says which one was meant, and that stays an error: no guess.
#[test]
fn a_pick_without_saved_sides_whose_region_splits_into_a_tie_stays_refused() {
    let s = sloped_quad("20 deg", false);
    let mut json: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    without_sides(&mut json);
    assert!(!json.to_string().contains("\"sides\""));
    let mut old = crate::session_new(solidcraft_doc::Document::from_json(&json.to_string()).unwrap());
    assert_eq!(result(&old, "E1"), (None, None));
    run(&mut old, "parameters.change", json!({"name": "A", "expression": "30 deg"}));
    let (error, _) = result(&old, "E1");
    assert!(error.is_some_and(|e| e.contains("no profile of s is bounded by exactly")), "refused");
}

/// A size that turns the sketch over (a negative angle) keeps working as before: the pick has no
/// region on its sides, so none is dropped wrongly and the old rules decide.
#[test]
fn a_pick_with_saved_sides_still_builds_when_a_size_turns_the_sketch_over() {
    let mut s = sloped_quad("20 deg", false);
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "-20 deg"}));
    let (error, warning) = result(&s, "E1");
    assert_eq!(error, None, "{warning:?}");
}

/// A 20 x 10 rectangle whose corner angle is the parameter `H`, its region picked by a point and
/// extruded 5 mm; its right side is then deleted and drawn again.
fn rectangle_with_a_redrawn_side() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "90 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    for line in [[[0, 0], [20, 0]], [[20, 0], [20, 10]], [[20, 10], [0, 10]], [[0, 0], [0, 10]]] {
        run(&mut s, "sketch.line", json!({"points": line, "connect": false}));
    }
    for (a, b) in [("l1.end", "l2.start"), ("l2.end", "l3.start"), ("l3.end", "l4.end"), ("l1.start", "l4.start"), ("origin", "l1.start")] {
        run(&mut s, "sketch.constraint.coincident", json!({"a": a, "b": b}));
    }
    for line in ["l1", "l3"] {
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": line, "mode": "horizontal"}));
    }
    for (line, value) in [("l1", "20 mm"), ("l3", "20 mm"), ("l4", "10 mm")] {
        run(&mut s, "sketch.dimension", json!({"entities": [line], "type": "distance", "value": value}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": ["l4", "l1"], "type": "angle", "value": "H"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "5 mm", "profiles": [{"point": [10, 5]}], "name": "E1"}));
    assert!((volume(&s) - 1000.0).abs() < 0.5, "{}", volume(&s));
    edit(&mut s, &[("sketch.delete", json!({"entities": ["l2"]})), ("sketch.line", json!({"points": [[20, 0], [20, 10]]}))]);
    s
}

/// A negative size turns the whole sketch over, so every line changes side. The only region with
/// three of the four saved curves is the picked one, and it stays: the sides do not drop it.
#[test]
fn a_pick_in_a_sketch_turned_over_by_a_negative_size_still_builds() {
    let mut s = rectangle_with_a_redrawn_side();
    assert!((volume(&s) - 1000.0).abs() < 0.5, "{}", volume(&s));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "-90 deg"}));
    let (error, _) = result(&s, "E1");
    assert_eq!(error, None, "the extrude keeps its body");
    assert!((volume(&s) - 1000.0).abs() < 0.5, "{}", volume(&s));
}

/// A strip of a disc between two fixed parallel lines `l1` and `l2`, a third line `l3` at height
/// `H` across them, closed by an arc `a1` around the origin and the rim `c1` (radius 15); a chord
/// through the disc keeps the rest of it from being one region. The region is picked by its five
/// curves and extruded 10 mm.
fn strip_cut_by_a_rising_line() -> Session {
    strip_with_a_bump(None)
}

/// The sketch of [`strip_with_a_bump`], drawn as the sketch `name` (the same curve names in each).
fn draw_the_strip(s: &mut Session, name: &str, miss: Option<f64>) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 15}));
    run(s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
    for (id, points) in [("l1", [[-6, 8], [-14, 16]]), ("l2", [[-3, 3], [-16, 16]])] {
        run(s, "sketch.line", json!({"points": points}));
        run(s, "sketch.constraint.fix", json!({"entity": id, "fixed": true}));
    }
    run(s, "sketch.line", json!({"points": [[8, 6], [-6, 6]]}));
    run(s, "sketch.line", json!({"points": [[-14.866069, -2], [14.866069, -2]]}));
    run(s, "sketch.constraint.fix", json!({"entity": "l4", "fixed": true}));
    run(s, "sketch.dimension", json!({"entities": ["origin", "l3.start"], "type": "distance_y", "value": "H"}));
    run(s, "sketch.constraint.coincident", json!({"a": "l3.end", "b": "l2"}));
    run(s, "sketch.constraint.horizontal_vertical", json!({"line": "l3", "mode": "horizontal"}));
    run(s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [8, 6], "end": [-6, 8], "clockwise": false}));
    for (a, b) in [("a1.start", "l3.start"), ("a1.end", "l1.start"), ("a1.center", "origin")] {
        run(s, "sketch.constraint.coincident", json!({"a": a, "b": b}));
    }
    if let Some(m) = miss {
        run(s, "sketch.arc.center_point", json!({"center": [6, -2.0 + m], "start": [7.5, -2.0 + m], "end": [4.5, -2.0 + m], "clockwise": false}));
        run(s, "sketch.constraint.fix", json!({"entity": "a2", "fixed": true}));
    }
    run(s, "sketch.finish", json!({}));
}

/// [`strip_cut_by_a_rising_line`], and with `miss` a fixed arc `a2` on the chord `l4`, its ends
/// `miss` mm off the line (the pick does not touch it).
fn strip_with_a_bump(miss: Option<f64>) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "6 mm"}));
    draw_the_strip(&mut s, "S1", miss);
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"curves": ["c1", "l2", "l3", "a1", "l1"]}], "name": "E1"}));
    assert!((volume(&s) - 507.2).abs() < 1.0, "{}", volume(&s));
    s
}

/// Raising `l3` from 6 to 9 mm across the fixed line `l1` (at x = -7 there) cuts the arc off the
/// region, and the five curves that bounded it now bound the rest of the disc too. That region is
/// on the other side of the saved curves: the strip between the lines, above `l3`, is the pick.
/// Its area, worked out from the figure (corners (-9, 9), (-7, 9), the rim ends of `l1` and `l2`
/// and the rim arc between them), is 4.18 mm², so 41.8 mm³.
#[test]
fn a_strip_whose_line_rises_across_its_neighbour_stays_the_strip() {
    let mut s = strip_cut_by_a_rising_line();
    from_an_older_file(&mut s);
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "9 mm"}));
    let (error, _) = result(&s, "E1");
    assert_eq!(error, None, "the extrude keeps its body");
    assert!((volume(&s) - 41.8).abs() < 0.5, "{}", volume(&s));
}

/// The same strip with an arc whose ends miss the chord `l4` by a hair: the pieces of the rest of
/// the disc along `l4` lie on no curve to the tolerance, but each piece carries its curve's name,
/// so that region is still seen to lie on the other side of the saved curves.
#[test]
fn a_strip_stays_the_strip_when_the_rest_of_the_disc_misses_a_chord_by_a_hair() {
    for miss in [0.0, 1e-8, 2e-7, -2e-7] {
        let mut s = strip_with_a_bump(Some(miss));
        from_an_older_file(&mut s);
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "9 mm"}));
        let (error, _) = result(&s, "E1");
        assert_eq!(error, None, "miss {miss}: the extrude keeps its body");
        assert!((volume(&s) - 41.8).abs() < 0.5, "miss {miss}: {}", volume(&s));
    }
}

/// The same strip in a design made now: after the edit two parts of the region are left, and the
/// geometry does not say which one was meant, so the extrude is refused with both parts named and
/// builds again when the size goes back.
#[test]
fn a_strip_pick_made_now_is_refused_when_two_parts_are_left() {
    let mut s = strip_cut_by_a_rising_line();
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "9 mm"}));
    let (error, _) = result(&s, "E1");
    let error = error.unwrap_or_default();
    assert!(error.contains("two parts") && error.contains("pick again"), "{error:?}");
    // Each part is named by its own outline: the strip, and the rest of the disc.
    let (strip, rest) = ("`c1`, `l1`, `l2`, `l3`", "`a1`, `l3`");
    assert!(
        error.ends_with(&format!("one bounded by {strip}, the other by {rest}; pick again"))
            || error.ends_with(&format!("one bounded by {rest}, the other by {strip}; pick again")),
        "{error:?}"
    );
    assert!(s.model.state().bodies.is_empty(), "a body was built");
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "6 mm"}));
    assert_eq!(result(&s, "E1").0, None);
    assert!((volume(&s) - 507.2).abs() < 1.0, "{}", volume(&s));
}

/// The strip as a design file of the last release, which has no `before_two_parts` on its pick:
/// opened by this build it is marked as an older pick, builds the strip (41.8) after the edit, and
/// saved and opened again in the current format it still does. A pick made now saves nothing of
/// the kind and is refused for the same edit, also after it is saved and opened again.
#[test]
fn a_strip_saved_by_the_last_release_opens_and_keeps_its_choice() {
    let edit = |s: &mut Session| run(s, "parameters.change", json!({"name": "H", "expression": "9 mm"}));
    let mut older = strip_cut_by_a_rising_line();
    from_an_older_file(&mut older);
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&older.doc.to_json()).unwrap());
    for s in [&mut older, &mut again] {
        edit(s);
        assert_eq!(result(s, "E1").0, None);
        assert!((volume(s) - 41.8).abs() < 0.5, "{}", volume(s));
    }
    let made_now = strip_cut_by_a_rising_line();
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&made_now.doc.to_json()).unwrap());
    edit(&mut reopened);
    let error = result(&reopened, "E1").0.unwrap_or_default();
    assert!(error.contains("two parts") && error.contains("pick again"), "{error:?}");
}

/// The strip's pick saved in the other form that tells sides, `sided_curves` (the curves and sides
/// of its loop in one list), as a file of the last release holds it.
fn strip_picked_by_sides(s: &mut Session) {
    let id = s.doc.find_feature("E1").unwrap().id;
    let mut kind = serde_json::to_value(&s.doc.find_feature("E1").unwrap().kind).unwrap();
    let pick = &mut kind["profiles"];
    assert_eq!(pick["type"], "curves", "{pick}");
    let sides = pick["sides"].take();
    assert!(sides.as_array().is_some_and(|loops| !loops.is_empty()), "the pick saves its sides: {pick}");
    *pick = json!({"type": "sided_curves", "loops": sides});
    s.doc_mut().feature_mut(id).unwrap().kind = serde_json::from_value(kind).unwrap();
}

/// The same for a pick that is saved as `sided_curves`: opened from a design of the last release
/// the strip builds the strip after the edit (41.8), and saved and opened again it still does; the
/// pick made now is refused for the same edit.
#[test]
fn a_sided_pick_saved_by_the_last_release_opens_and_keeps_its_choice() {
    let edit = |s: &mut Session| run(s, "parameters.change", json!({"name": "H", "expression": "9 mm"}));
    let mut older = strip_cut_by_a_rising_line();
    strip_picked_by_sides(&mut older);
    from_an_older_file(&mut older);
    let mut again = crate::session_new(solidcraft_doc::Document::from_json(&older.doc.to_json()).unwrap());
    for s in [&mut older, &mut again] {
        edit(s);
        assert_eq!(result(s, "E1").0, None);
        assert!((volume(s) - 41.8).abs() < 0.5, "{}", volume(s));
    }
    let mut made_now = strip_cut_by_a_rising_line();
    strip_picked_by_sides(&mut made_now);
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&made_now.doc.to_json()).unwrap());
    edit(&mut reopened);
    let error = result(&reopened, "E1").0.unwrap_or_default();
    assert!(error.contains("two parts") && error.contains("pick again"), "{error:?}");
}

/// A command cannot ask for the older choice: the mark of a pick from an older design is set by the
/// format step of an opened design alone. The strip extruded with explicit sided loops and the mark
/// is a pick made now (refused for two parts after the edit, also reopened); a pick made in an
/// opened older design is a pick made now too, while the older one in it keeps its choice.
#[test]
fn a_new_sided_pick_cannot_request_the_older_two_parts_choice() {
    let edit = |s: &mut Session| run(s, "parameters.change", json!({"name": "H", "expression": "9 mm"}));
    let loops = json!([[
        {"curve": "a1", "side": "inside"}, {"curve": "c1", "side": "inside"}, {"curve": "l1", "side": "left"},
        {"curve": "l2", "side": "right"}, {"curve": "l3", "side": "right"}
    ]]);
    let mut s = strip_cut_by_a_rising_line();
    run(
        &mut s,
        "solid.extrude",
        json!({"distance": "10 mm", "profiles": {"type": "sided_curves", "before_two_parts": true, "loops": loops}, "name": "E2"}),
    );
    let kind = serde_json::to_value(&s.doc.find_feature("E2").unwrap().kind).unwrap().to_string();
    assert!(!kind.contains("before_two_parts"), "the pick made by the command is not marked: {kind}");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut reopened] {
        edit(s);
        let error = result(s, "E2").0.unwrap_or_default();
        assert!(error.contains("two parts") && error.contains("pick again"), "{error:?}");
    }
    // A pick made in an opened older design.
    let mut older = strip_cut_by_a_rising_line();
    from_an_older_file(&mut older);
    run(&mut older, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"curves": ["c1", "l2", "l3", "a1", "l1"]}], "name": "E2"}));
    edit(&mut older);
    assert_eq!(result(&older, "E1").0, None, "the older pick keeps its choice");
    let error = result(&older, "E2").0.unwrap_or_default();
    assert!(error.contains("two parts") && error.contains("pick again"), "the new pick is refused: {error:?}");
}

/// An edit that gives a typed pick cannot ask for the older choice either, also as an entry of a
/// mixed pick, and a reopened design keeps the answer; an edit of something else in a feature that
/// holds a real older pick leaves its mark (and its choice) alone.
#[test]
fn a_typed_profile_edit_cannot_request_the_older_two_parts_choice() {
    let marked =
        |s: &Session, name: &str| serde_json::to_value(&s.doc.find_feature(name).unwrap().kind).unwrap().to_string().contains("before_two_parts");
    let loops = json!([[
        {"curve": "a1", "side": "inside"}, {"curve": "c1", "side": "inside"}, {"curve": "l1", "side": "left"},
        {"curve": "l2", "side": "right"}, {"curve": "l3", "side": "right"}
    ]]);
    let sided = json!({"type": "sided_curves", "before_two_parts": true, "loops": loops});
    let mut s = strip_cut_by_a_rising_line();
    strip_picked_by_sides(&mut s);
    from_an_older_file(&mut s);
    assert!(marked(&s, "E1"));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"curves": ["c1", "l2", "l3", "a1", "l1"]}], "name": "E2"}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"curves": ["c1", "l2", "l3", "a1", "l1"]}], "name": "E3"}));
    run(&mut s, "timeline.edit", json!({"feature": "E2", "set": {"profiles": sided}}));
    run(&mut s, "timeline.edit", json!({"feature": "E3", "set": {"profiles": {"type": "mixed", "picks": [sided]}}}));
    assert!(!marked(&s, "E2") && !marked(&s, "E3"), "a typed pick given by an edit is made now");
    // An unrelated edit of the feature with the real older pick.
    run(&mut s, "timeline.edit", json!({"feature": "E1", "set": {"extent.distance": "10.5 mm"}}));
    assert!(marked(&s, "E1"), "the older pick keeps its mark");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut reopened] {
        assert!(marked(s, "E1") && !marked(s, "E2") && !marked(s, "E3"));
        run(s, "parameters.change", json!({"name": "H", "expression": "9 mm"}));
        assert_eq!(result(s, "E1").0, None, "the older pick keeps its choice");
        for name in ["E2", "E3"] {
            let error = result(s, name).0.unwrap_or_default();
            assert!(error.contains("two parts") && error.contains("pick again"), "{name}: {error:?}");
        }
    }
}

/// The older pick's mark belongs to the pick in its own sketch: the same curve names in another
/// sketch are another pick, made now. An edit that moves the extrude to that sketch clears the
/// mark (and the older choice with it), as it does after the design is saved and opened again.
#[test]
fn a_pick_moved_to_another_sketch_cannot_keep_the_older_two_parts_choice() {
    let marked =
        |s: &Session, name: &str| serde_json::to_value(&s.doc.find_feature(name).unwrap().kind).unwrap().to_string().contains("before_two_parts");
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "6 mm"}));
    draw_the_strip(&mut s, "S1", None);
    draw_the_strip(&mut s, "S2", None);
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "S1", "distance": "10 mm", "profiles": [{"curves": ["c1", "l2", "l3", "a1", "l1"]}], "name": "E1"}),
    );
    strip_picked_by_sides(&mut s);
    from_an_older_file(&mut s);
    assert!(marked(&s, "E1"));
    // An unrelated edit of the feature with the real older pick, in its own sketch.
    run(&mut s, "timeline.edit", json!({"feature": "E1", "set": {"extent.distance": "10.5 mm"}}));
    assert!(marked(&s, "E1"), "the older pick keeps its mark in its own sketch");
    run(&mut s, "timeline.edit", json!({"feature": "E1", "set": {"extent.distance": "10 mm"}}));
    let other = s.doc.find_feature("S2").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": "E1", "set": {"sketch": other}}));
    assert!(!marked(&s, "E1"), "the same pick in another sketch is made now");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut reopened] {
        assert!(!marked(s, "E1"));
        run(s, "parameters.change", json!({"name": "H", "expression": "9 mm"}));
        let error = result(s, "E1").0.unwrap_or_default();
        assert!(error.contains("two parts") && error.contains("pick again"), "{error:?}");
    }
}

/// A 20 × 10 outline of loose lines `l1`..`l4` (`l1` along the bottom), the inside picked by a
/// point and extruded 5 mm; then the sketch is edited as `steps` say.
fn loose_outline(sides: &[[[f64; 2]; 2]], steps: &[(&str, Value)]) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    for line in sides {
        run(&mut s, "sketch.line", json!({"points": line, "connect": false}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "5 mm", "profiles": [{"point": [10, 5]}], "name": "E1"}));
    assert!((volume(&s) - 1000.0).abs() < 0.5, "{}", volume(&s));
    edit(&mut s, steps);
    s
}

const OUTLINE: [[[f64; 2]; 2]; 4] = [[[0., 0.], [20., 0.]], [[20., 0.], [20., 10.]], [[20., 10.], [0., 10.]], [[0., 10.], [0., 0.]]];

fn move_end(point: &str, to: [f64; 2]) -> (&'static str, Value) {
    ("sketch.move_point", json!({"point": point, "to": to}))
}

fn new_line(points: [[f64; 2]; 2]) -> (&'static str, Value) {
    ("sketch.line", json!({"points": points, "connect": false}))
}

fn delete(ids: &[&str]) -> (&'static str, Value) {
    ("sketch.delete", json!({"entities": ids}))
}

/// A sketch turned over shows its lines on the other side while no two of them cross: the pick
/// keeps its region, with a warning, whether one side or both were drawn again.
#[test]
fn a_turned_over_outline_with_sides_drawn_again_keeps_its_region() {
    let turned = [move_end("l3.start", [20., -10.]), move_end("l3.end", [0., -10.]), move_end("l4.start", [0., -10.]), move_end("l4.end", [0., 0.])];
    let mut right = vec![delete(&["l2"])];
    right.extend(turned.clone());
    right.push(new_line([[20., -10.], [20., 0.]]));
    let mut both = vec![delete(&["l2", "l4"])];
    both.extend(turned[..2].iter().cloned());
    both.extend([new_line([[20., -10.], [20., 0.]]), new_line([[0., -10.], [0., 0.]])]);
    for steps in [right, both] {
        let s = loose_outline(&OUTLINE, &steps);
        let (error, warning) = result(&s, "E1");
        assert_eq!(error, None);
        assert!(warning.is_some(), "the changed outline is said");
        assert!((volume(&s) - 1000.0).abs() < 0.5, "{}", volume(&s));
    }
}

/// Where two of the shared lines cross, end in the middle of one another or run past each other
/// the outline is not turned over, it is another shape: the region on the other side of the saved
/// lines is not the picked one: the turned-over rule does not take it. The pick then builds what
/// the older choice built, with its warning, and is never refused.
#[test]
fn shared_lines_that_cross_do_not_make_a_turned_over_outline() {
    let right = new_line([[20., -10.], [20., 0.]]);
    let slope = |end: [f64; 2]| vec![delete(&["l2", "l4"]), move_end("l3.start", [20., -10.]), move_end("l3.end", end), right.clone()];
    let mut tip_cut = slope([0., 10.]);
    tip_cut.push(new_line([[12., 1.], [12., -9.]]));
    // The older choice is the area the sloped side closes against the bottom and the right side: the
    // triangle (10, 0), (20, 0), (20, -10) of 1/2 x 10 x 10 = 50 mm². Cut by the line at x = 12, it
    // is the piece left of the line, (10, 0), (12, 0), (12, -2) of 1/2 x 2 x 2 = 2 mm² (the side
    // runs down 1 for every 1 across). All 5 mm thick.
    for (name, steps, sides, area) in [
        ("a triangle whose sloped side crosses the bottom", slope([0., 10.]), OUTLINE.to_vec(), 50.0),
        ("a side that ends in the middle of the bottom", slope([10., 0.]), OUTLINE.to_vec(), 50.0),
        ("the triangle with its tip cut off", tip_cut, OUTLINE.to_vec(), 2.0),
    ] {
        let s = loose_outline(&sides, &steps);
        let (error, warning) = result(&s, "E1");
        assert_eq!(error, None, "{name}: refused");
        assert!(warning.is_some_and(|w| w.contains("any more")), "{name}: built without the warning");
        assert!((volume(&s) - area * 5.0).abs() < 0.01, "{name}: built {}, expected {}", volume(&s), area * 5.0);
    }
}

/// A circle in the outline keeps its side when the sketch is turned over and the lines change
/// theirs: the pick keeps its region with the hole.
#[test]
fn a_turned_over_outline_keeps_the_hole_of_its_region() {
    let hole = std::f64::consts::PI * 4.0 * 5.0;
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    for line in OUTLINE {
        run(&mut s, "sketch.line", json!({"points": line, "connect": false}));
    }
    run(&mut s, "sketch.circle.center", json!({"center": [10, 5], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "5 mm", "profiles": [{"point": [3, 5]}], "name": "E1"}));
    assert!((volume(&s) - (1000.0 - hole)).abs() < 0.5, "{}", volume(&s));
    edit(
        &mut s,
        &[
            delete(&["l2"]),
            move_end("l3.start", [20., -10.]),
            move_end("l3.end", [0., -10.]),
            move_end("l4.start", [0., -10.]),
            move_end("l4.end", [0., 0.]),
            move_end("c1.center", [10., -5.]),
            new_line([[20., -10.], [20., 0.]]),
        ],
    );
    let (error, _) = result(&s, "E1");
    assert_eq!(error, None);
    assert!((volume(&s) - (1000.0 - hole)).abs() < 0.5, "{}", volume(&s));
}

/// A wall drawn again through two bends and a short diagonal across a corner: the region with the
/// three saved sides and the new wall is still the pick (3 saved, 4 new curves), not the corner
/// piece the diagonal cut off (2 saved, 1 new). The wall's bends cancel, so the area is the
/// rectangle's 200 mm² less the corner's 0.5 mm².
#[test]
fn a_wall_drawn_again_and_a_corner_cut_keeps_the_main_region() {
    let steps = [
        delete(&["l2"]),
        new_line([[20., 0.], [21., 3.]]),
        new_line([[21., 3.], [19., 7.]]),
        new_line([[19., 7.], [20., 10.]]),
        new_line([[0., 1.], [1., 0.]]),
    ];
    let s = loose_outline(&OUTLINE, &steps);
    let (error, _) = result(&s, "E1");
    assert_eq!(error, None, "{:?}", result(&s, "E1"));
    assert!((volume(&s) - 199.5 * 5.0).abs() < 0.5, "{}", volume(&s));
}

/// A saved arc moved so that it crosses the saved line it used to meet only at its end: the shared
/// curves run through each other, so the cap beside them is not the picked region and the extrude
/// is refused instead of building it.
#[test]
fn a_saved_arc_moved_across_a_saved_line_is_refused_not_capped() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    for line in [[[0., 0.], [20., 0.]], [[20., 0.], [20., 10.]], [[0., 10.], [0., 0.]]] {
        run(&mut s, "sketch.line", json!({"points": line, "connect": false}));
    }
    run(&mut s, "sketch.arc.center_point", json!({"center": [10, 0], "start": [20, 10], "end": [0, 10], "clockwise": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "5 mm", "profiles": [{"point": [10, 3]}], "name": "E1"}));
    assert!(volume(&s) > 100.0, "{}", volume(&s));
    edit(&mut s, &[delete(&["l2", "l3"]), ("sketch.move_point", json!({"point": "a1.center", "to": [10., 5.]}))]);
    let (error, _) = result(&s, "E1");
    assert!(error.is_some(), "built {} {:?}", volume(&s), result(&s, "E1"));
}

/// Nothing deleted: five lines drawn as a notch over the right wall and a short diagonal across a
/// corner cut the outline into pieces. The pick takes the pieces together (the whole outline,
/// 200 mm²) and never just the corner piece, which has two saved curves and one new.
#[test]
fn a_notch_over_a_wall_and_a_cut_corner_do_not_leave_the_corner() {
    let steps = [
        new_line([[20., 1.], [18., 1.]]),
        new_line([[18., 1.], [18., 4.]]),
        new_line([[18., 4.], [16., 4.]]),
        new_line([[16., 4.], [16., 7.]]),
        new_line([[16., 7.], [20., 7.]]),
        new_line([[0., 1.], [1., 0.]]),
    ];
    let s = loose_outline(&OUTLINE, &steps);
    let (error, _) = result(&s, "E1");
    assert_eq!(error, None, "{:?}", result(&s, "E1"));
    assert!((volume(&s) - 1000.0).abs() < 0.5, "{}", volume(&s));
}

/// A closed polygon `l1`…`ln` on XY whose every corner is dimensioned from the origin; `dims`
/// replaces the written value of a corner's coordinate (`(corner, "x" | "y", expression)`).
fn dimensioned_polygon(points: &[[f64; 2]], parameter: (&str, &str), dims: &[(usize, &str, &str)], profile: Value) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": parameter.0, "expression": parameter.1}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    let n = points.len();
    for i in 0..n {
        run(&mut s, "sketch.line", json!({"points": [points[i], points[(i + 1) % n]], "connect": false}));
    }
    for i in 0..n {
        run(&mut s, "sketch.constraint.coincident", json!({"a": format!("l{}.end", i + 1), "b": format!("l{}.start", (i + 1) % n + 1)}));
    }
    for (i, p) in points.iter().enumerate() {
        for (axis, written) in [("x", p[0]), ("y", p[1])] {
            let value = dims.iter().find(|d| d.0 == i && d.1 == axis).map_or(format!("{written} mm"), |d| d.2.to_string());
            run(
                &mut s,
                "sketch.dimension",
                json!({"entities": ["origin", format!("l{}.start", i + 1)], "type": format!("distance_{axis}"), "value": value}),
            );
        }
    }
    run(&mut s, "sketch.finish", json!({}));
    // A profile that names its type is a whole pick (by the sides of its curves); any other is one entry.
    if profile.get("type").is_some() {
        run(&mut s, "solid.extrude", json!({"distance": "5 mm", "profiles": profile, "exact_regions": true, "name": "E1"}));
    } else {
        run(&mut s, "solid.extrude", json!({"distance": "5 mm", "profiles": [profile], "name": "E1"}));
    }
    s
}

/// The pick by the sides of the first `n` lines of a polygon drawn counter-clockwise.
fn sided(n: usize) -> Value {
    json!({"type": "sided_curves", "loops": [(1..=n).map(|i| json!({"curve": format!("l{i}"), "side": "left"})).collect::<Vec<_>>()]})
}

/// The design as the last release saved it, and opened again by this build: its file has no
/// `before_two_parts` on any pick and does not list the format step that adds it, so opening it
/// runs that step. Every pick of the opened design that saves its sides comes back marked as one
/// from an older file.
fn from_an_older_file(s: &mut Session) {
    fn strip(value: &mut Value) -> usize {
        match value {
            Value::Object(map) => usize::from(map.remove("before_two_parts").is_some()) + map.values_mut().map(strip).sum::<usize>(),
            Value::Array(items) => items.iter_mut().map(strip).sum(),
            _ => 0,
        }
    }
    fn marked(value: &Value) -> usize {
        match value {
            Value::Object(map) => usize::from(map.get("before_two_parts") == Some(&Value::Bool(true))) + map.values().map(marked).sum::<usize>(),
            Value::Array(items) => items.iter().map(marked).sum(),
            _ => 0,
        }
    }
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(strip(&mut file), 0, "a pick made now saves no before_two_parts");
    let pending = file["format_pending"].as_array_mut().expect("the design lists its pending format changes");
    let listed = pending.len();
    pending.retain(|name| !name.as_str().is_some_and(|name| name.contains("pick-two-parts-left")));
    assert_eq!(pending.len() + 1, listed, "the design lists the step that marks older picks");
    let opened = solidcraft_doc::Document::from_json(&file.to_string()).expect("an older design with a sided pick opens");
    let kind = serde_json::to_value(&opened.find_feature("E1").unwrap().kind).unwrap();
    assert!(marked(&kind) > 0, "opening it marks the pick as one from an older file: {kind}");
    *s = crate::session_new(opened);
}

/// A size change leaves the pick with no region the new rules can tell: the program builds the
/// region it chose before them, and says so. Never a refusal for a design that built with a warning.
fn assert_older_choice_warns(s: &mut Session, name: &str, expression: &str, area: f64) {
    run(s, "parameters.change", json!({"name": name, "expression": expression}));
    let (error, warning) = result(s, "E1");
    assert_eq!(error, None, "{name} = {expression}: refused");
    let warning = warning.unwrap_or_default();
    assert!(
        warning.contains("is bounded by exactly") && warning.contains("any more"),
        "{name} = {expression}: built without the warning: {warning:?}"
    );
    assert!((volume(s) - area * 5.0).abs() < 0.01, "{name} = {expression}: built {}, expected {}", volume(s), area * 5.0);
}

/// A waist whose left wall is pulled past the corner it met: the picked region comes apart, and the
/// pick still builds the part the older rule took, with its warning.
#[test]
fn a_waist_pulled_apart_builds_the_older_choice_with_its_warning() {
    let points = [[60., 60.], [100., 60.], [85., 80.], [100., 100.], [60., 100.], [75., 80.]];
    let curves = json!(["l1", "l2", "l3", "l4", "l5", "l6"]);
    for profile in [json!({"curves": curves}), json!({"point": [80, 65]})] {
        // The two bends cross where the tips (75, 80) and (W, 80) have passed each other: each
        // crossing closes a triangle of base 75 - W with its apex 20 t above or below the tips' line,
        // t = (75 - W) / (115 - W) from where the lower bends meet. The pick keeps both triangles.
        for (size, w) in [("74 mm", 74.0), ("70 mm", 70.0)] {
            let mut s = dimensioned_polygon(&points, ("W", "85 mm"), &[(2, "x", "W")], profile.clone());
            from_an_older_file(&mut s);
            let area = 20.0 * (75.0 - w) * (75.0 - w) / (115.0 - w);
            assert_older_choice_warns(&mut s, "W", size, area);
        }
    }
}

/// A depth given again to an older design's Extrude (`timeline.redefine`) leaves its region as it
/// was: the pick is the same one, so the region pulled apart by a later size still builds the older
/// choice with its warning, and is not refused as a new pick is.
#[test]
fn an_older_extrude_given_its_depth_again_keeps_the_older_choice_of_its_region() {
    let points = [[60., 60.], [100., 60.], [85., 80.], [100., 100.], [60., 100.], [75., 80.]];
    for w in [74.0, 70.0] {
        let mut s = dimensioned_polygon(&points, ("W", "85 mm"), &[(2, "x", "W")], sided(6));
        from_an_older_file(&mut s);
        // The depth is given with the pick as the first profile of the sketch, which is the region
        // the waist is until a size pulls it apart.
        let params = json!({"sketch": "S1", "profiles": [0], "distance": 7, "operation": "new", "exact_regions": true});
        run(&mut s, "timeline.redefine", json!({"feature": "E1", "command": "solid.extrude", "params": params}));
        run(&mut s, "parameters.change", json!({"name": "W", "expression": format!("{w} mm")}));
        let (error, warning) = result(&s, "E1");
        assert_eq!(error, None, "W = {w}: refused");
        assert!(warning.unwrap_or_default().contains("any more"), "W = {w}: built without the warning");
        let area = 20.0 * (75.0 - w) * (75.0 - w) / (115.0 - w);
        assert!((volume(&s) - area * 7.0).abs() < 0.01, "W = {w}: built {}, expected {}", volume(&s), area * 7.0);
    }
}

/// The design is saved with the pick it had when it was drawn, not the older choice a size change
/// made it take: saved and opened again it holds the same pick and builds the same body with the
/// same warning.
#[test]
fn a_design_whose_pick_took_the_older_choice_reopens_the_same() {
    let points = [[60., 60.], [100., 60.], [85., 80.], [100., 100.], [60., 100.], [75., 80.]];
    let curves = json!(["l1", "l2", "l3", "l4", "l5", "l6"]);
    let mut s = dimensioned_polygon(&points, ("W", "85 mm"), &[(2, "x", "W")], json!({"curves": curves}));
    from_an_older_file(&mut s);
    let picked = serde_json::to_value(&s.doc.find_feature("E1").unwrap().kind).unwrap();
    assert_older_choice_warns(&mut s, "W", "74 mm", 20.0 * 1.0 / 41.0);
    assert_eq!(serde_json::to_value(&s.doc.find_feature("E1").unwrap().kind).unwrap(), picked, "the saved pick is not rewritten");
    let reopened = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    assert_eq!(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), *s.doc, "the saved design reopens");
    assert_eq!(result(&reopened, "E1"), result(&s, "E1"));
    assert!((volume(&reopened) - volume(&s)).abs() < 1e-9, "{} against {}", volume(&reopened), volume(&s));
}

/// The same design saved to a file and opened again, in the open document and in a new one, with the
/// model saved in the file and rebuilt: the saved pick is the one it was drawn with, and it builds the older choice with
/// its warning, 5 x 20/41 mm³.
#[test]
fn a_saved_file_whose_pick_took_the_older_choice_opens_the_same() {
    let points = [[60., 60.], [100., 60.], [85., 80.], [100., 100.], [60., 100.], [75., 80.]];
    let curves = json!(["l1", "l2", "l3", "l4", "l5", "l6"]);
    let mut s = dimensioned_polygon(&points, ("W", "85 mm"), &[(2, "x", "W")], json!({"curves": curves}));
    from_an_older_file(&mut s);
    let kind = |s: &Session| serde_json::to_value(&s.doc.find_feature("E1").unwrap().kind).unwrap();
    let picked = kind(&s);
    assert_older_choice_warns(&mut s, "W", "74 mm", 20.0 / 41.0);
    let warning = result(&s, "E1");
    let dir = std::env::temp_dir().join(format!("solidcraft-older-choice-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("design.solidcraft").to_string_lossy().to_string();
    s.execute("file.save", &json!({"path": path})).unwrap_or_else(|e| panic!("the save fails: {e}"));
    run(&mut s, "file.new", json!({}));
    run(&mut s, "doc.open", json!({"path": path}));
    let cold_path = dir.join("cold.solidcraft").to_string_lossy().to_string();
    let mut again = crate::session();
    run(&mut again, "doc.open", json!({"path": path}));
    again.execute("file.save", &json!({"path": cold_path, "cache": false})).unwrap_or_else(|e| panic!("the save without a model fails: {e}"));
    // Both opens ask not to take a model kept by an earlier open here, so only the file can give one:
    // the normal file's saved model is taken, and the file that saved none is built again.
    for (cold, file) in [(false, &path), (true, &cold_path)] {
        let mut back = crate::session();
        run(&mut back, "doc.open", json!({"path": file, "reuse_import": false}));
        let label = if cold { "rebuilt" } else { "saved model" };
        if cold {
            assert!(back.model.recomputed > 0, "{label}: the features are built again");
        } else {
            assert_eq!(back.model.recomputed, 0, "{label}: the saved model is taken");
        }
        assert_eq!(kind(&back), picked, "{label}: the saved pick is the one drawn");
        assert_eq!(result(&back, "E1"), warning, "{label}");
        assert!((volume(&back) - 5.0 * 20.0 / 41.0).abs() < 1e-6, "{label}: {}", volume(&back));
    }
    assert_eq!(kind(&s), picked, "opened in the same document");
    assert_eq!(result(&s, "E1"), warning);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A half disc picked by its point, a line drawn under it, and then a cut across its own half: the
/// pick stays the half it was (half of the disc, 10 mm thick), as the rules that read the saved
/// sides give it, and never the half the older choice takes.
#[test]
fn a_half_disc_whose_other_half_and_then_its_own_half_are_cut_stays_the_half() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.line", json!({"points": [[-12, 0], [12, 0]], "connect": false}));
    run(&mut s, "sketch.line", json!({"points": [[-12, -5], [12, -5]], "connect": false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"point": [0, 5]}], "name": "E1"}));
    let half = std::f64::consts::PI * 100.0 / 2.0 * 10.0;
    assert!((volume(&s) - half).abs() < 0.5, "{}", volume(&s));
    edit(&mut s, &[new_line([[0., 0.], [0., 5.]]), new_line([[0., 5.], [4., 13.]])]);
    assert_eq!(result(&s, "E1").0, None, "{:?}", result(&s, "E1"));
    assert!((volume(&s) - half).abs() < 0.5, "built {}", volume(&s));
}

/// A rectangle cut by a line and then turned over by a negative angle: no region keeps the saved
/// sides, so the pick builds the pieces the older choice built (the whole rectangle), and says so.
#[test]
fn a_rectangle_cut_by_a_line_and_turned_over_builds_the_older_choice_with_its_warning() {
    for cut in [5.0, 10.0] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "H", "expression": "90 deg"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
        for l in [[[0, 0], [20, 0]], [[20, 0], [20, 10]], [[20, 10], [0, 10]], [[0, 0], [0, 10]]] {
            run(&mut s, "sketch.line", json!({"points": l, "connect": false}));
        }
        for (a, b) in [("l1.end", "l2.start"), ("l2.end", "l3.start"), ("l3.end", "l4.end"), ("l1.start", "l4.start"), ("origin", "l1.start")] {
            run(&mut s, "sketch.constraint.coincident", json!({"a": a, "b": b}));
        }
        for l in ["l1", "l3"] {
            run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": l, "mode": "horizontal"}));
        }
        for (l, v) in [("l1", "20 mm"), ("l3", "20 mm"), ("l4", "10 mm")] {
            run(&mut s, "sketch.dimension", json!({"entities": [l], "type": "distance", "value": v}));
        }
        run(&mut s, "sketch.dimension", json!({"entities": ["l4", "l1"], "type": "angle", "value": "H"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": "5 mm", "profiles": [{"point": [10, 5]}], "name": "E1"}));
        edit(&mut s, &[new_line([[cut, -20.], [cut, 20.]])]);
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "-90 deg"}));
        let (error, warning) = result(&s, "E1");
        assert_eq!(error, None, "cut at {cut}: refused");
        assert!(warning.is_some_and(|w| w.contains("is cut by another curve now")), "cut at {cut}: built without the warning");
        assert!((volume(&s) - 1000.0).abs() < 0.5, "cut at {cut}: {}", volume(&s));
    }
}

/// The plate of `a_plate_whose_end_is_lowered...`: 20 wide, 10 high, its right end `(80, H)` lowered to `H`.
fn lowered_plate(profile: Value) -> Session {
    dimensioned_polygon(&[[60., 60.], [80., 60.], [80., 70.], [60., 70.]], ("H", "70 mm"), &[(2, "y", "H")], profile)
}

/// The triangle the sloped top closes with the bottom edge and the left wall, 5 mm thick, once the
/// right end is below the bottom edge (shoelace: base 200 / (70 - H) mm, height 10 mm).
fn triangle_volume(h: f64) -> f64 {
    0.5 * 10.0 * (200.0 / (70.0 - h)) * 5.0
}

/// The saved pick of the two kinds that tell sides, and by point (which is saved by curves).
fn picks(n: usize) -> Vec<Value> {
    let curves: Vec<String> = (1..=n).map(|i| format!("l{i}")).collect();
    vec![json!({"curves": curves}), sided(n), json!({"point": [65, 62]})]
}

/// A plate whose right end is lowered below the bottom edge: the right side and the top cross the
/// bottom edge, and the saved curves alone close the triangle on their saved sides, with the piece
/// folded over past the corner beside it. The pick takes the triangle, and goes back to the whole
/// plate when the end is raised.
#[test]
fn a_plate_whose_end_is_lowered_below_its_bottom_edge_keeps_the_triangle_and_comes_back() {
    for profile in picks(4) {
        let mut s = lowered_plate(profile.clone());
        assert!((volume(&s) - 1000.0).abs() < 1e-6, "drawn: {}", volume(&s));
        for h in [59.99, 58.5, 40.0] {
            run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
            let (error, _) = result(&s, "E1");
            assert_eq!(error, None, "{profile} at {h}: refused");
            assert!((volume(&s) - triangle_volume(h)).abs() < 0.01, "{profile} at {h}: built {}, expected {}", volume(&s), triangle_volume(h));
            run(&mut s, "parameters.change", json!({"name": "H", "expression": "70 mm"}));
            assert_eq!(result(&s, "E1"), (None, None), "{profile} back from {h}");
            assert!((volume(&s) - 1000.0).abs() < 1e-6, "{profile} back from {h}: {}", volume(&s));
        }
    }
}

/// A plate whose right side is five short lines, the top corner lowered below the bottom edge: the
/// side turns over and the piece folded past the corner has seven of the eight curves, but the part
/// the pick means is the triangle the other three close. One part is left, so it is taken, and the
/// warning names the five lines that left. A pick from an older file takes it the same way.
#[test]
fn a_side_of_five_short_lines_turned_over_builds_the_part_that_is_left_with_its_warning() {
    let points = [[60., 60.], [80., 60.], [80.6, 62.], [81., 64.], [81., 66.], [80.6, 68.], [80., 70.], [60., 70.]];
    let rows: Vec<(usize, String)> = (1..=4).map(|k| (k + 1, format!("60 mm + (H - 60 mm) * {k}/5"))).collect();
    let mut dims: Vec<(usize, &str, &str)> = rows.iter().map(|(i, e)| (*i, "y", e.as_str())).collect();
    dims.push((6, "y", "H"));
    for profile in picks(8) {
        for older in [false, true] {
            for h in [58.5, 40.0] {
                let mut s = dimensioned_polygon(&points, ("H", "70 mm"), &dims, profile.clone());
                if older {
                    from_an_older_file(&mut s);
                }
                run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
                let (error, warning) = result(&s, "E1");
                let label = format!("{profile}, older {older}, H {h}");
                assert_eq!(error, None, "{label}: refused");
                let warning = warning.unwrap_or_default();
                assert!(
                    warning.contains("past a corner") && ["l2", "l3", "l4", "l5", "l6"].iter().all(|id| warning.contains(id)),
                    "{label}: {warning:?}"
                );
                assert!((volume(&s) - triangle_volume(h)).abs() < 0.01, "{label}: built {}, expected {}", volume(&s), triangle_volume(h));
            }
        }
    }
}

/// A waist pulled apart leaves two real parts of the picked region. A new pick is refused and asks
/// for a new pick (it never builds one of the two, however much larger it is); a pick from an older
/// file builds what it built before, with its warning.
#[test]
fn a_waist_pulled_apart_refuses_a_new_pick_and_asks_for_another() {
    let points = [[60., 60.], [100., 60.], [85., 80.], [100., 100.], [60., 100.], [75., 80.]];
    for profile in [json!({"curves": ["l1", "l2", "l3", "l4", "l5", "l6"]}), sided(6)] {
        for size in ["74 mm", "70 mm"] {
            let mut s = dimensioned_polygon(&points, ("W", "85 mm"), &[(2, "x", "W")], profile.clone());
            run(&mut s, "parameters.change", json!({"name": "W", "expression": size}));
            let (error, warning) = result(&s, "E1");
            let error = error.unwrap_or_default();
            assert!(error.contains("two parts") && error.contains("pick again"), "{profile} at {size}: {error:?} {warning:?}");
            assert!(s.model.state().bodies.is_empty(), "{profile} at {size}: a body was built");
        }
    }
}

/// The region of a sketch that a size edit turned over keeps its pick once the size goes back.
#[test]
fn a_waist_pick_refused_for_two_parts_builds_again_when_the_size_goes_back() {
    let points = [[60., 60.], [100., 60.], [85., 80.], [100., 100.], [60., 100.], [75., 80.]];
    let mut s = dimensioned_polygon(&points, ("W", "85 mm"), &[(2, "x", "W")], sided(6));
    let whole = volume(&s);
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "74 mm"}));
    assert!(result(&s, "E1").0.is_some());
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "85 mm"}));
    assert_eq!(result(&s, "E1"), (None, None));
    assert!((volume(&s) - whole).abs() < 1e-6, "{} against {whole}", volume(&s));
}

/// A disc and a chord across it: the chord's ends are held by two construction lines of length `A`
/// from two fixed points, and a fixed point 5 mm from the chord gives it a side. The large piece of
/// the disc is picked by the sides of its circle and the chord.
fn chord_across_a_disc() -> Session {
    let mut s = crate::session();
    let k = |name: &str| format!("sketch.constraint.{name}");
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "60 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
    run(&mut s, &k("fix"), json!({"entity": "c1", "fixed": true}));
    run(&mut s, "sketch.point", json!({"point": [0, 110]}));
    run(&mut s, &k("fix"), json!({"entity": "p1", "fixed": true}));
    run(&mut s, "sketch.point", json!({"point": [200, 110]}));
    run(&mut s, &k("fix"), json!({"entity": "p2", "fixed": true}));
    run(&mut s, "sketch.line", json!({"points": [[60, 110], [140, 110]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 110], [60, 110]], "construction": true}));
    run(&mut s, &k("coincident"), json!({"a": "l2.start", "b": "p1"}));
    run(&mut s, &k("coincident"), json!({"a": "l2.end", "b": "l1.start"}));
    run(&mut s, &k("horizontal_vertical"), json!({"line": "l2", "mode": "horizontal"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "type": "length", "value": "A"}));
    run(&mut s, "sketch.line", json!({"points": [[200, 110], [140, 110]], "construction": true}));
    run(&mut s, &k("coincident"), json!({"a": "l3.start", "b": "p2"}));
    run(&mut s, &k("coincident"), json!({"a": "l3.end", "b": "l1.end"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l3"], "type": "length", "value": "A"}));
    run(&mut s, "sketch.point", json!({"point": [100, 115]}));
    run(&mut s, &k("fix"), json!({"entity": "p3", "fixed": true}));
    run(&mut s, "sketch.dimension", json!({"entities": ["p3", "l1"], "type": "distance", "value": "5 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": "right"}]]});
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
    );
    s
}

/// A line that turns round while no pick shows the turn is not a turn the pick can follow: the edit
/// is refused as before the walk, and the body stays as it was.
#[test]
fn a_size_that_turns_a_chord_round_is_refused_when_the_pick_does_not_show_the_turn() {
    for path in [&["95", "140"][..], &["95", "120"], &["99.9", "127"], &["99.9", "140"], &["127"]] {
        let mut s = chord_across_a_disc();
        let drawn = volume(&s);
        let mut last = drawn;
        let mut shown = result(&s, "E1");
        for (n, size) in path.iter().enumerate() {
            let outcome = s.execute("parameters.change", &json!({"name": "A", "expression": format!("{size} mm")}));
            if n + 1 < path.len() {
                outcome.unwrap_or_else(|e| panic!("{path:?}: {size} refused: {e}"));
                last = volume(&s);
                shown = result(&s, "E1");
            } else {
                let error = outcome.err().map(|e| e.to_string()).unwrap_or_default();
                assert!(error.contains("the values were not changed"), "{path:?}: {size} was accepted: {error:?}");
                assert!((volume(&s) - last).abs() < 1e-6, "{path:?}: the body changed to {}", volume(&s));
                assert_eq!(result(&s, "E1"), shown, "{path:?}: the feature keeps what it showed");
            }
        }
    }
}

/// The tangent shape: a line held tangent to a small circle by a size H, closing the disc's large
/// piece. H goes up through the point where the line turns and comes back: the turn shows in the
/// region on the way out and the way back, so both edits are accepted, and the pick is the large
/// piece again at the size it was drawn.
#[test]
fn a_line_that_turns_with_its_size_and_turns_back_is_followed_by_the_pick() {
    const SHAPE: &str = include_str!("profile_fallback_tangent.json");
    let commands: Vec<Value> = serde_json::from_str(SHAPE).unwrap();
    let build = || {
        let mut s = crate::session();
        for c in &commands {
            run(&mut s, c["command"].as_str().unwrap(), c["params"].clone());
        }
        s
    };
    let mut s = build();
    let drawn = volume(&s);
    assert_eq!(result(&s, "Extrude1"), (None, None));
    for h in ["18.7", "19", "22", "26", "30", "32"] {
        run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
        assert_eq!(result(&s, "Extrude1").0, None, "H {h}: refused");
        let way_out = result(&s, "Sketch1").1.unwrap_or_default();
        assert!(way_out.contains("l3 turned round"), "H {h}: the way out does not say the line turned: {way_out:?}");
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "10 mm"}));
        assert_eq!(result(&s, "Extrude1"), (None, None), "back from {h}");
        assert_eq!(result(&s, "Sketch1"), (None, None), "back from {h}: the sketch is as drawn but says it turned");
        assert!((volume(&s) - drawn).abs() < 1e-6, "back from {h}: {} against {drawn}", volume(&s));
    }
}

/// The same disc and chord, with the chord's ends held by sizes along x from the origin: `A` to its
/// start and `200 mm - A` to its end, which swap places when `A` passes 100 mm. Nothing in it names
/// a side of the line to the solver, so the solve cannot tell that the line turned round. `tie`
/// says how the chord is kept level and gets a side: `level` (a level line alone), `fixed` (a fixed
/// point 5 mm from it) or `free` (a level line and a point 5 mm from it, put 100 mm along). `piece`
/// is the side of the chord that is picked with the inside of the circle: `right` the large piece,
/// `left` the cap.
fn chord_held_by_distances(tie: &str, piece: &str) -> Session {
    let mut s = crate::session();
    let k = |name: &str| format!("sketch.constraint.{name}");
    let level = |s: &mut Session| {
        run(s, &k("horizontal_vertical"), json!({"line": "l1", "mode": "horizontal"}));
    };
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "60 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
    run(&mut s, &k("fix"), json!({"entity": "c1", "fixed": true}));
    run(&mut s, "sketch.line", json!({"points": [[60, 110], [140, 110]]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "distance_x", "value": "A"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "distance_y", "value": "110 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.end"], "type": "distance_x", "value": "200 mm - A"}));
    match tie {
        "level" => level(&mut s),
        "fixed" => {
            run(&mut s, "sketch.point", json!({"point": [100, 115]}));
            run(&mut s, &k("fix"), json!({"entity": "p1", "fixed": true}));
            run(&mut s, "sketch.dimension", json!({"entities": ["p1", "l1"], "type": "distance", "value": "5 mm"}));
        }
        _ => {
            level(&mut s);
            run(&mut s, "sketch.point", json!({"point": [100, 115]}));
            run(&mut s, "sketch.dimension", json!({"entities": ["origin", "p1"], "type": "distance_x", "value": "100 mm"}));
            run(&mut s, "sketch.dimension", json!({"entities": ["p1", "l1"], "type": "distance", "value": "5 mm"}));
        }
    }
    run(&mut s, "sketch.finish", json!({}));
    let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": piece}]]});
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
    );
    s
}

/// The design written out and opened again, as a person saves and reopens it.
fn reopened(s: &mut Session) {
    let opened = solidcraft_doc::Document::from_json(&s.doc.to_json()).expect("the design opens again");
    *s = crate::session_new(opened);
}

/// The same chord kept off level by nothing but its distance from a fixed point: nothing proves it
/// passed through zero length, and the edit goes through as it did before the turned-line rule,
/// with the other piece.
#[test]
fn a_size_that_turns_a_chord_nothing_holds_level_is_let_through() {
    for (piece, other) in [("right", "left"), ("left", "right")] {
        let mut s = chord_held_by_distances("fixed", piece);
        run(&mut s, "parameters.change", json!({"name": "A", "expression": "140 mm"}));
        let kept = volume(&chord_held_by_distances("fixed", other));
        assert!((volume(&s) - kept).abs() < 1e-3, "{piece}: the body is {}, the other piece is {kept}", volume(&s));
        assert_eq!(result(&s, "E1"), (None, None), "{piece}");
    }
}

/// A triangle whose one side is turned about a fixed corner by an angle size, the rest following
/// as lengths allow, picked as a region (by index, and by the sides of its three lines).
fn turned_triangle(pick: &str) -> Session {
    let mut s = crate::session();
    let k = |name: &str| format!("sketch.constraint.{name}");
    run(&mut s, "parameters.add", json!({"name": "P", "expression": "30 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "construction": true, "connect": false}));
    for points in [[[0, 0], [35, 20]], [[35, 20], [10, 30]], [[10, 30], [0, 0]]] {
        run(&mut s, "sketch.line", json!({"points": points, "connect": false}));
    }
    run(&mut s, &k("coincident"), json!({"a": "l1.start", "b": "origin"}));
    run(&mut s, &k("fix"), json!({"entity": "l1", "fixed": true}));
    for (a, b) in [("l2.start", "origin"), ("l2.end", "l3.start"), ("l3.end", "l4.start"), ("l4.end", "origin")] {
        run(&mut s, &k("coincident"), json!({"a": a, "b": b}));
    }
    for (line, size) in [("l2", "40 mm"), ("l3", "26 mm"), ("l4", "32 mm")] {
        run(&mut s, "sketch.dimension", json!({"entities": [line], "type": "length", "value": size}));
    }
    run(&mut s, "sketch.dimension", json!({"entities": ["l1", "l2"], "type": "angle", "value": "P"}));
    run(&mut s, "sketch.finish", json!({}));
    let profiles = match pick {
        "index" => json!([0]),
        _ => json!({"type": "sided_curves", "loops": [[
            {"curve": "l2", "side": "left"}, {"curve": "l3", "side": "left"}, {"curve": "l4", "side": "left"}
        ]]}),
    };
    run(&mut s, "solid.extrude", json!({"sketch": "S1", "profiles": profiles, "distance": "10 mm", "operation": "new", "name": "E1"}));
    s
}

/// A whole figure swung round by an angle size past a half turn is the same figure: every point
/// of it keeps its side of every line, so no line turned round against the others and nothing is
/// refused. (The test of a turned line asks whether the line's direction reversed, which a
/// rotation does for all of them.)
#[test]
fn a_figure_swung_round_by_an_angle_size_past_a_half_turn_is_not_a_turned_line() {
    for pick in ["index", "sides"] {
        let mut s = turned_triangle(pick);
        let area = volume(&s);
        assert!(area > 1.0, "{pick}: the triangle builds");
        for size in ["100", "170", "100", "170", "30", "350", "10"] {
            let outcome = s.execute("parameters.change", &json!({"name": "P", "expression": format!("{size} deg")}));
            outcome.unwrap_or_else(|e| panic!("{pick}: {size} deg was refused: {e}"));
            assert!((volume(&s) - area).abs() < 1e-3, "{pick}: {size} deg: the body is {} not {area}", volume(&s));
            assert_eq!(result(&s, "E1"), (None, None), "{pick}: {size} deg: the feature says nothing");
        }
    }
}

/// The centre of the body, `(x, y)` in the sketch's plane.
fn middle(s: &Session) -> (f64, f64) {
    let state = s.model.state();
    let body = state.bodies.first().expect("a body");
    let c = body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap().measure().centroid;
    (c.x, c.y)
}

/// The same diameter swung round the circle's middle by an angle size from a fixed line (its length
/// kept, its middle on the circle's) is not reversed through itself: the half it picks turns with
/// it, at any angle, over the half turn and back. Nothing is refused.
#[test]
fn a_diameter_swung_round_the_middle_by_an_angle_size_takes_its_half_with_it() {
    for piece in ["right", "left"] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "P", "expression": "10 deg"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
        run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
        run(&mut s, "sketch.line", json!({"points": [[60, 100], [140, 100]]}));
        run(&mut s, "sketch.constraint.midpoint", json!({"line": "l1", "point": "c1.center"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "80 mm"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 100], [20, 100]], "construction": true, "connect": false}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "l2", "fixed": true}));
        run(&mut s, "sketch.dimension", json!({"entities": ["l2", "l1"], "type": "angle", "value": "P"}));
        run(&mut s, "sketch.finish", json!({}));
        let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": piece}]]});
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
        );
        let half = volume(&s);
        assert!((half - 4500.0 * std::f64::consts::PI).abs() < 1.0, "{piece}: the half is {half}");
        for size in [170.0_f64, 100.0, 170.0, 30.0, 190.0, 350.0, 10.0] {
            let outcome = s.execute("parameters.change", &json!({"name": "P", "expression": format!("{size} deg")}));
            outcome.unwrap_or_else(|e| panic!("{piece}: {size} deg was refused: {e}"));
            assert!((volume(&s) - half).abs() < 1e-3, "{piece}: {size} deg: the body is {}", volume(&s));
            assert_eq!(result(&s, "E1"), (None, None), "{piece}: {size} deg: the feature says nothing");
            // The right half lies on the side of the line's right-hand normal, the left on the other.
            let (sin, cos) = size.to_radians().det_sin_cos();
            let toward = if piece == "right" { 1.0 } else { -1.0 };
            let (x, y) = (100.0 + toward * sin * 40.0 / std::f64::consts::PI, 100.0 - toward * cos * 40.0 / std::f64::consts::PI);
            let now = middle(&s);
            assert!((now.0 - x).abs() < 1e-2 && (now.1 - y).abs() < 1e-2, "{piece}: {size} deg: the half is at {now:?}, not ({x}, {y})");
        }
    }
}

/// The same diameter swung round the circle's middle with no angle and no level line: its ends are
/// held by four sizes along the axes, `(A, 100 - H)` and `(200 - A, 100 + H)` with `H` the
/// distance that keeps the length 80, so `A` from 60.1 to 139.9 turns the line a half turn about
/// the middle without its length ever changing. The half it picks turns with it, in one step or over
/// sizes already taken; nothing is refused.
#[test]
fn a_diameter_swung_round_the_middle_by_coordinates_takes_its_half_with_it() {
    let paths: [&[&str]; 4] = [&["139.9"], &["80", "139.9"], &["100", "139.9"], &["120", "100", "70", "139.9"]];
    for piece in ["right", "left"] {
        for path in paths {
            let mut s = crate::session();
            run(&mut s, "parameters.add", json!({"name": "A", "expression": "60.1 mm"}));
            run(&mut s, "parameters.add", json!({"name": "H", "expression": "sqrt((40 mm)^2 - (A - 100 mm)^2)"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
            run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
            run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
            run(&mut s, "sketch.line", json!({"points": [[60.1, 97.2], [139.9, 102.8]]}));
            for (point, kind, value) in [
                ("l1.start", "distance_x", "A"),
                ("l1.start", "distance_y", "100 mm - H"),
                ("l1.end", "distance_x", "200 mm - A"),
                ("l1.end", "distance_y", "100 mm + H"),
            ] {
                run(&mut s, "sketch.dimension", json!({"entities": ["origin", point], "type": kind, "value": value}));
            }
            run(&mut s, "sketch.finish", json!({}));
            let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": piece}]]});
            run(
                &mut s,
                "solid.extrude",
                json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
            );
            let half = volume(&s);
            assert!((half - 4500.0 * std::f64::consts::PI).abs() < 1.0, "{piece} {path:?}: the half is {half}");
            for size in path {
                let outcome = s.execute("parameters.change", &json!({"name": "A", "expression": format!("{size} mm")}));
                outcome.unwrap_or_else(|e| panic!("{piece} {path:?}: {size} was refused: {e}"));
                assert!((volume(&s) - half).abs() < 1e-3, "{piece} {path:?}: {size}: the body is {}", volume(&s));
                assert_eq!(result(&s, "E1"), (None, None), "{piece} {path:?}: {size}: the feature says nothing");
                // The half lies on its side of the line, from the start (A, 100 - H) to the end
                // (200 - A, 100 + H): the right-hand normal for `right`, the other for `left`.
                let a: f64 = size.parse().expect("a number");
                let h = (1600.0 - (a - 100.0) * (a - 100.0)).sqrt();
                let toward = if piece == "right" { 1.0 } else { -1.0 } * 40.0 / std::f64::consts::PI / 80.0;
                let (x, y) = (100.0 + toward * 2.0 * h, 100.0 - toward * (200.0 - 2.0 * a));
                let now = middle(&s);
                assert!((now.0 - x).abs() < 1e-2 && (now.1 - y).abs() < 1e-2, "{piece} {path:?}: {size}: the half is at {now:?}, not ({x}, {y})");
            }
        }
    }
}

/// The same diameter swung round the middle by sizes along the axes whose formula,
/// `H = sqrt((A - 60 mm) * (139 mm - A) + (0.25 mm)^2)`, keeps the line long all the way (about 78 to
/// 80 mm) but gives it a different length at every size: from `A` = 60 to 139 mm the line turns a
/// half turn about the middle. The half it picks turns with it, in one step or over a size already
/// taken; nothing is refused. Nothing in the finished sketch tells this from a line whose ends pass
/// through each other, so it is the edit as it was before the turned-line rule: let through.
#[test]
fn a_diameter_swung_round_the_middle_by_a_formula_that_never_shrinks_it_takes_its_half_with_it() {
    let paths: [&[&str]; 3] = [&["139"], &["100", "139"], &["80", "139"]];
    for piece in ["right", "left"] {
        for path in paths {
            let mut s = crate::session();
            run(&mut s, "parameters.add", json!({"name": "A", "expression": "60 mm"}));
            run(&mut s, "parameters.add", json!({"name": "H", "expression": "sqrt((A - 60 mm) * (139 mm - A) + (0.25 mm)^2)"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
            run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
            run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
            run(&mut s, "sketch.line", json!({"points": [[60, 99.75], [140, 100.25]]}));
            for (point, kind, value) in [
                ("l1.start", "distance_x", "A"),
                ("l1.start", "distance_y", "100 mm - H"),
                ("l1.end", "distance_x", "200 mm - A"),
                ("l1.end", "distance_y", "100 mm + H"),
            ] {
                run(&mut s, "sketch.dimension", json!({"entities": ["origin", point], "type": kind, "value": value}));
            }
            run(&mut s, "sketch.finish", json!({}));
            let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": piece}]]});
            run(
                &mut s,
                "solid.extrude",
                json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
            );
            let half = volume(&s);
            assert!((half - 4500.0 * std::f64::consts::PI).abs() < 1.0, "{piece} {path:?}: the half is {half}");
            for size in path {
                let outcome = s.execute("parameters.change", &json!({"name": "A", "expression": format!("{size} mm")}));
                outcome.unwrap_or_else(|e| panic!("{piece} {path:?}: {size} was refused: {e}"));
                assert!((volume(&s) - half).abs() < 1e-3, "{piece} {path:?}: {size}: the body is {}", volume(&s));
                assert_eq!(result(&s, "E1"), (None, None), "{piece} {path:?}: {size}: the feature says nothing");
                // The line runs from (A, 100 - H) to (200 - A, 100 + H); the half lies on the right-hand
                // normal of that for `right`, on the other side for `left`.
                let a: f64 = size.parse().expect("a number");
                let h = ((a - 60.0) * (139.0 - a) + 0.0625).sqrt();
                let (dx, dy) = (200.0 - 2.0 * a, 2.0 * h);
                let reach = if piece == "right" { 1.0 } else { -1.0 } * 40.0 / std::f64::consts::PI / dx.det_hypot(dy);
                let (x, y) = (100.0 + reach * dy, 100.0 - reach * dx);
                let now = middle(&s);
                assert!((now.0 - x).abs() < 1e-2 && (now.1 - y).abs() < 1e-2, "{piece} {path:?}: {size}: the half is at {now:?}, not ({x}, {y})");
            }
        }
    }
}

/// A diameter of a circle, held at its middle and angled by `P` to a level construction line whose
/// ends sizes along x put at `A` and `200 mm - A`, so they swap places when `A` passes 100 mm.
/// `piece` is the half picked, by its side of the diameter; `hold` is what keeps the line level.
fn diameter_angled_to_a_level_line(piece: &str, hold: &str) -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "A", "expression": "60 mm"}));
    run(&mut s, "parameters.add", json!({"name": "P", "expression": "10 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
    run(&mut s, "sketch.line", json!({"points": [[60, 100], [140, 100]]}));
    run(&mut s, "sketch.constraint.midpoint", json!({"line": "l1", "point": "c1.center"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "80 mm"}));
    run(&mut s, "sketch.line", json!({"points": [[60, 20], [140, 20]], "construction": true, "connect": false}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l2.start"], "type": "distance_x", "value": "A"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l2.start"], "type": "distance_y", "value": "20 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l2.end"], "type": "distance_x", "value": "200 mm - A"}));
    // What keeps `l2` level: its own constraint, the two ends at one height, or a fixed line.
    let fixed = |s: &mut Session, points: Value| {
        run(s, "sketch.line", json!({"points": points, "construction": true, "connect": false}));
        run(s, "sketch.constraint.fix", json!({"entity": "l3", "fixed": true}));
    };
    match hold {
        "horizontal" => {
            run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l2", "mode": "horizontal"}));
        }
        "equal height" => {
            run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l2.end"], "type": "distance_y", "value": "20 mm"}));
        }
        "parallel" => {
            fixed(&mut s, json!([[60, 0], [140, 0]]));
            run(&mut s, "sketch.constraint.parallel", json!({"a": "l2", "b": "l3"}));
        }
        "perpendicular" => {
            fixed(&mut s, json!([[0, 0], [0, 80]]));
            run(&mut s, "sketch.constraint.perpendicular", json!({"a": "l2", "b": "l3"}));
        }
        _ => {
            fixed(&mut s, json!([[-300, 20], [500, 20]]));
            run(&mut s, "sketch.constraint.coincident", json!({"a": "l2.end", "b": "l3"}));
        }
    }
    run(&mut s, "sketch.dimension", json!({"entities": ["l2", "l1"], "type": "angle", "value": "P"}));
    run(&mut s, "sketch.finish", json!({}));
    let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": piece}]]});
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
    );
    s
}

/// A diameter of a circle held at an angle to a construction line, `l2`, whose own ends are held by
/// sizes along x from the origin (`A` to its start, `200 mm - A` to its end, on a level line): the
/// pick is the circle's inside with the `piece` side of `l1`. A size that makes `l2`'s ends pass
/// through each other turns `l2` round and `l1` with it, as a size does that turns the diameter
/// itself round: its picked half would be the other half. An angle size from a line that turns round
/// is no swing of the line, so the edit is refused and the body stays; the angle reference's own
/// size, `A`, taken short of the crossing, is no turn and is let through.
#[test]
fn a_size_that_turns_round_the_line_a_diameter_is_angled_to_is_refused() {
    let paths: [&[(&str, bool)]; 3] = [&[("140", false)], &[("95", true), ("140", false)], &[("95", true), ("70", true), ("140", false)]];
    for piece in ["right", "left"] {
        for path in paths {
            let mut s = diameter_angled_to_a_level_line(piece, "horizontal");
            let mut was = middle(&s);
            let mut shown = result(&s, "E1");
            let name = format!("{piece} {path:?}");
            for (size, taken) in path {
                let outcome = s.execute("parameters.change", &json!({"name": "A", "expression": format!("{size} mm")}));
                if *taken {
                    outcome.unwrap_or_else(|e| panic!("{name}: {size} was refused: {e}"));
                    was = middle(&s);
                    shown = result(&s, "E1");
                } else {
                    let error = outcome.err().map(|e| e.to_string()).unwrap_or_default();
                    assert!(error.contains("the values were not changed"), "{name}: {size} was accepted: {error:?}, the half is at {:?}", middle(&s));
                    let now = middle(&s);
                    assert!((now.0 - was.0).abs() < 1e-6 && (now.1 - was.1).abs() < 1e-6, "{name}: {size}: the body moved to {now:?} from {was:?}");
                    assert_eq!(result(&s, "E1"), shown, "{name}: {size}: the feature keeps what it showed");
                }
            }
        }
    }
}

/// The same turn in a design saved before the turned-line rule. The edit was refused then, so the
/// older pick has no result to keep: it is asked too, and the edit is refused.
#[test]
fn an_older_file_is_refused_a_turn_it_was_refused_before_the_rule() {
    for hold in ["horizontal", "equal height", "parallel", "perpendicular", "on a line"] {
        for piece in ["right", "left"] {
            let mut s = diameter_angled_to_a_level_line(piece, hold);
            from_an_older_file(&mut s);
            let was = middle(&s);
            let shown = result(&s, "E1");
            let outcome = s.execute("parameters.change", &json!({"name": "A", "expression": "140 mm"}));
            let error = outcome.err().map(|e| e.to_string()).unwrap_or_default();
            assert!(error.contains("the region picked from it does not show the turn"), "{hold}, {piece}: {error:?}, at {:?}", middle(&s));
            let now = middle(&s);
            assert!((now.0 - was.0).abs() < 1e-6 && (now.1 - was.1).abs() < 1e-6, "{hold}, {piece}: moved to {now:?} from {was:?}");
            assert_eq!(result(&s, "E1"), shown, "{hold}, {piece}: the feature keeps what it showed");
        }
    }
}

/// The diameter angled to a line that a size of its own swings round (an angle from the sketch's
/// +X) is swung with it: `R` from 10 to 190 degrees turns the construction line `l2` a half turn
/// and the diameter, kept at 30 degrees to it, with it, about the circle's middle. Whichever half
/// the pick names, its half is the point opposite where it was, and nothing is refused.
#[test]
fn a_diameter_angled_to_a_line_that_an_angle_size_swings_round_takes_its_half_with_it() {
    for piece in ["right", "left"] {
        for path in [&["190"][..], &["100", "190"][..], &["170", "10", "190"][..]] {
            let mut s = crate::session();
            run(&mut s, "parameters.add", json!({"name": "R", "expression": "10 deg"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
            run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
            run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
            run(&mut s, "sketch.line", json!({"points": [[60, 100], [140, 100]]}));
            run(&mut s, "sketch.constraint.midpoint", json!({"line": "l1", "point": "c1.center"}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "80 mm"}));
            run(&mut s, "sketch.line", json!({"points": [[10, 10], [50, 10]], "construction": true, "connect": false}));
            run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l2.start"], "type": "distance_x", "value": "10 mm"}));
            run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l2.start"], "type": "distance_y", "value": "10 mm"}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "type": "length", "value": "40 mm"}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "type": "angle", "value": "R"}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l2", "l1"], "type": "angle", "value": "30 deg"}));
            run(&mut s, "sketch.finish", json!({}));
            let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": piece}]]});
            run(
                &mut s,
                "solid.extrude",
                json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
            );
            let half = volume(&s);
            assert!((half - 4500.0 * std::f64::consts::PI).abs() < 1.0, "{piece} {path:?}: the half is {half}");
            let start = middle(&s);
            for size in path {
                let outcome = s.execute("parameters.change", &json!({"name": "R", "expression": format!("{size} deg")}));
                outcome.unwrap_or_else(|e| panic!("{piece} {path:?}: {size} deg was refused: {e}"));
                assert!((volume(&s) - half).abs() < 1e-3, "{piece} {path:?}: {size} deg: the body is {}", volume(&s));
                assert_eq!(result(&s, "E1"), (None, None), "{piece} {path:?}: {size} deg: the feature says nothing");
            }
            let end = middle(&s);
            assert!(
                (end.0 - (200.0 - start.0)).abs() < 1e-2 && (end.1 - (200.0 - start.1)).abs() < 1e-2,
                "{piece} {path:?}: the half is at {end:?}, not opposite {start:?}"
            );
        }
    }
}

/// A diameter angled to a construction line, `l2`, that sizes along the axes swing round the
/// circle's middle without it ever shrinking: its ends are `(A, 100 - H)` and `(200 - A, 100 + H)`,
/// `H = sqrt(1600 mm^2 - (A - 100 mm)^2)`, so `A` from 60.1 to 139.9 turns it a half turn and the
/// diameter at 30 degrees to it follows. Nothing holds `l2` level, so the solve names no line as
/// having passed through zero length and the finished sketches show no reversal through it: the
/// edit goes through, both halves, in one step or over a size already taken.
#[test]
fn a_diameter_angled_to_a_line_that_sizes_along_the_axes_swing_round_takes_its_half_with_it() {
    for piece in ["right", "left"] {
        for path in [&["139.9"][..], &["100", "139.9"][..], &["80", "120", "139.9"][..]] {
            let mut s = crate::session();
            run(&mut s, "parameters.add", json!({"name": "A", "expression": "60.1 mm"}));
            run(&mut s, "parameters.add", json!({"name": "H", "expression": "sqrt(1600 mm^2 - (A - 100 mm)^2)"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
            run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
            run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
            run(&mut s, "sketch.line", json!({"points": [[66.85891579, 77.60204167], [133.14108421, 122.39795833]]}));
            run(&mut s, "sketch.constraint.midpoint", json!({"line": "l1", "point": "c1.center"}));
            run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "type": "length", "value": "80 mm"}));
            run(&mut s, "sketch.line", json!({"points": [[60.1, 97.17334], [139.9, 102.82666]], "construction": true, "connect": false}));
            for (point, kind, value) in [
                ("l2.start", "distance_x", "A"),
                ("l2.start", "distance_y", "100 mm - H"),
                ("l2.end", "distance_x", "200 mm - A"),
                ("l2.end", "distance_y", "100 mm + H"),
            ] {
                run(&mut s, "sketch.dimension", json!({"entities": ["origin", point], "type": kind, "value": value}));
            }
            run(&mut s, "sketch.dimension", json!({"entities": ["l2", "l1"], "type": "angle", "value": "30 deg"}));
            run(&mut s, "sketch.finish", json!({}));
            let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": piece}]]});
            run(
                &mut s,
                "solid.extrude",
                json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
            );
            let half = volume(&s);
            assert!((half - 4500.0 * std::f64::consts::PI).abs() < 1.0, "{piece} {path:?}: the half is {half}");
            for size in path {
                let outcome = s.execute("parameters.change", &json!({"name": "A", "expression": format!("{size} mm")}));
                outcome.unwrap_or_else(|e| panic!("{piece} {path:?}: {size} was refused: {e}"));
                assert!((volume(&s) - half).abs() < 1e-3, "{piece} {path:?}: {size}: the body is {}", volume(&s));
                assert_eq!(result(&s, "E1"), (None, None), "{piece} {path:?}: {size}: the feature says nothing");
                // The diameter stays at 30 degrees to `l2`; the half lies on the right-hand normal of
                // its direction for `right`, on the other side for `left`, 40 / pi from the middle.
                let at: f64 = size.parse().expect("a number");
                let h = (1600.0 - (at - 100.0) * (at - 100.0)).sqrt();
                let (sin, cos) = ((2.0 * h).det_atan2(200.0 - 2.0 * at) + std::f64::consts::FRAC_PI_6).det_sin_cos();
                let reach = if piece == "right" { 1.0 } else { -1.0 } * 40.0 / std::f64::consts::PI;
                let (x, y) = (100.0 + reach * sin, 100.0 - reach * cos);
                let now = middle(&s);
                assert!((now.0 - x).abs() < 1e-2 && (now.1 - y).abs() < 1e-2, "{piece} {path:?}: {size}: the half is at {now:?}, not ({x}, {y})");
            }
        }
    }
}

/// The design written out with the length parameter `name` set to `mm` millimetres and opened
/// again, as an older release left it: the sizes were taken before this build's rules, which
/// refuse a size that turns the line round.
fn saved_with_length(s: &mut Session, name: &str, mm: f64) {
    fn set(value: &mut Value, name: &str, mm: f64) -> usize {
        match value {
            Value::Object(map) => {
                let own = map.get("name").and_then(Value::as_str) == Some(name) && map.get("expr").is_some_and(Value::is_string);
                if own {
                    let text = if map.get("unit").and_then(Value::as_str) == Some("mm") { format!("{mm}") } else { format!("{mm} mm") };
                    map.insert("expr".into(), Value::String(text));
                }
                usize::from(own) + map.values_mut().map(|v| set(v, name, mm)).sum::<usize>()
            }
            Value::Array(items) => items.iter_mut().map(|v| set(v, name, mm)).sum(),
            _ => 0,
        }
    }
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(set(&mut file, name, mm), 1, "the design has one parameter {name}");
    *s = crate::session_new(solidcraft_doc::Document::from_json(&file.to_string()).expect("the design opens"));
}

/// An older file saved with the chord's size past the circle's middle holds its pick as the
/// release that saved it built it: the line points the other way and "right of it" is the other
/// piece. Nothing in the file says which way the line pointed when the pick was made, so a size
/// given to it later builds the piece the pick's words name now, with no refusal, as it did: the
/// cap of the circle for "right", the rest for "left".
#[test]
fn an_older_file_saved_with_the_chord_past_the_middle_builds_its_words_when_the_size_is_changed() {
    let (r, d, depth) = (30.0_f64, 10.0_f64, 10.0);
    let cap = (r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt()) * depth;
    let rest = std::f64::consts::PI * r * r * depth - cap;
    for (piece, expected) in [("right", cap), ("left", rest)] {
        let mut s = chord_held_by_distances("level", piece);
        from_an_older_file(&mut s);
        saved_with_length(&mut s, "A", 120.0);
        run(&mut s, "parameters.change", json!({"name": "A", "expression": "140 mm"}));
        let (error, _) = result(&s, "E1");
        assert_eq!(error, None, "{piece}: refused");
        // The body is a mesh of the circle, a little under its exact area.
        assert!((volume(&s) - expected).abs() < expected * 1e-4, "{piece}: built {}, the words name {expected}", volume(&s));
    }
}

/// A pick given again to an older design's Extrude is the same pick only when it names the same
/// curves on the same sides. The line's other side is another pick: it is made now, so it is
/// judged as a new pick is. A depth alone keeps the older pick.
#[test]
fn an_older_extrude_given_the_other_side_of_its_line_is_a_new_pick() {
    let redefine = |s: &mut Session, piece: &str| {
        let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": piece}]]});
        let params = json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "12 mm", "operation": "new"});
        run(s, "timeline.redefine", json!({"feature": "E1", "command": "solid.extrude", "params": params}));
    };
    let marked =
        |s: &Session| serde_json::to_value(&s.doc.find_feature("E1").unwrap().kind).unwrap().to_string().contains("\"before_two_parts\":true");
    let mut s = chord_held_by_distances("level", "right");
    from_an_older_file(&mut s);
    assert!(marked(&s), "the older file's pick is marked");
    redefine(&mut s, "right");
    assert!(marked(&s), "the same pick given again keeps its mark");
    redefine(&mut s, "left");
    assert!(!marked(&s), "the other side of the line is a new pick");
}

/// A plate drawn as eight lines `l1`–`l8` (its right side as five short ones), every
/// corner placed by sizes along x and y from the origin, the pick the plate's left side. The height
/// `H` is the y of the corner `l6` ends at.
fn zigzag_plate(pick: &str) -> Session {
    let mut s = crate::session();
    let corners = [[10.0, 10.0], [40.0, 10.0], [40.6, 13.0], [40.2, 16.0], [40.6, 19.0], [40.2, 22.0], [40.0, 25.0], [10.0, 25.0]];
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "25 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    for k in 0..corners.len() {
        run(&mut s, "sketch.line", json!({"points": [corners[k], corners[(k + 1) % corners.len()]], "connect": false}));
    }
    for k in 0..corners.len() {
        run(&mut s, "sketch.constraint.coincident", json!({"a": format!("l{}.end", k + 1), "b": format!("l{}.start", (k + 1) % corners.len() + 1)}));
    }
    for (k, [x, y]) in corners.iter().enumerate() {
        let y = if k == 6 { "H".to_string() } else { format!("{y} mm") };
        run(
            &mut s,
            "sketch.dimension",
            json!({"entities": ["origin", format!("l{}.start", k + 1)], "type": "distance_x", "value": format!("{x} mm")}),
        );
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", format!("l{}.start", k + 1)], "type": "distance_y", "value": y}));
    }
    run(&mut s, "sketch.finish", json!({}));
    let profiles = match pick {
        "index" => json!([0]),
        _ => json!({"type": "sided_curves", "loops": [(1..=8).map(|k| json!({"curve": format!("l{k}"), "side": "left"})).collect::<Vec<_>>()]}),
    };
    run(&mut s, "solid.extrude", json!({"sketch": "S1", "profiles": profiles, "distance": "10 mm", "operation": "new", "name": "E1"}));
    s
}

/// Dropping the corner of a line below the other end of the plate turns the line `l6` round, and
/// nothing proves it passed through zero length: the value is taken. A pick made now says two parts
/// of the region are left; the same pick from an older file keeps what it always built, the part of
/// the plate that is left, and says so.
#[test]
fn a_zigzag_plate_older_files_keep_what_they_built_when_a_line_turns_round() {
    let mut s = zigzag_plate("sides");
    assert!(volume(&s) > 1.0, "the plate builds");
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "8.5 mm"}));
    let (error, _) = result(&s, "E1");
    let error = error.expect("a new pick says why it cannot build");
    assert!(error.contains("two parts of the region"), "{error}");

    let mut s = zigzag_plate("sides");
    from_an_older_file(&mut s);
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "8.5 mm"}));
    let (error, warning) = result(&s, "E1");
    assert_eq!(error, None, "the older file builds");
    assert!(warning.is_some(), "and says the pick found no exact profile any more");
}

/// A pick of one piece of a circle cut by a chord keeps that piece when the chord's ends pass each
/// other: "right of the line" was the large piece while the line pointed right, and stays the large
/// piece once the line, the same points on the page, points left. The cap and the rest are told
/// apart by their centres, and the sizes can be taken in one step, past the chord's no longer
/// cutting the circle (at 120 it lies inside it and the pick builds the whole disc with a note), or
/// with the design saved and opened again at that size, where the pick holds only its words.
#[test]
fn a_sided_chord_pick_keeps_its_piece_when_its_endpoints_exchange() {
    let (r, h, depth) = (30.0_f64, 10.0_f64, 10.0);
    let q = (r * r - h * h).sqrt();
    let cap_area = r * r * (h / r).det_acos() - h * q;
    let rest_area = std::f64::consts::PI * r * r - cap_area;
    let moment = 2.0 * q * q * q / 3.0;
    // `right` is the large piece below the chord while the line points right.
    let pieces = [("right", rest_area * depth, 100.0 - moment / rest_area), ("left", cap_area * depth, 100.0 + moment / cap_area)];
    let paths: [&[(&str, bool)]; 6] = [
        &[("140", false)],
        &[("95", false), ("140", false)],
        &[("120", false), ("140", false)],
        &[("120", true), ("140", false)],
        &[("95", true), ("120", false), ("140", false)],
        &[("70", false), ("80", true), ("140", false)],
    ];
    let mut failures = Vec::new();
    for (tie, (piece, volume_of_piece, y_of_piece)) in ["level", "free"].into_iter().flat_map(|tie| pieces.map(|piece| (tie, piece))) {
        for path in paths {
            let mut s = chord_held_by_distances(tie, piece);
            let name = format!("{tie} {piece} {path:?}");
            assert!((volume(&s) - volume_of_piece).abs() < 5.0, "{name}: starts as {}", volume(&s));
            let mut refused = None;
            for (size, reopen) in path {
                match s.execute("parameters.change", &json!({"name": "A", "expression": format!("{size} mm")})) {
                    Ok(_) if *reopen => reopened(&mut s),
                    Ok(_) => {}
                    Err(e) => {
                        refused = Some(format!("{size} was refused: {e}"));
                        break;
                    }
                }
            }
            if let Some(why) = refused {
                failures.push(format!("{name}: {why}"));
                continue;
            }
            let (error, _) = result(&s, "E1");
            let (x, y) = middle(&s);
            let right = error.is_none() && (volume(&s) - volume_of_piece).abs() < 5.0 && (x - 100.0).abs() < 1e-2 && (y - y_of_piece).abs() < 1e-2;
            if !right {
                failures.push(format!(
                    "{name}: error {error:?}, volume {} (the piece is {volume_of_piece}), at ({x}, {y}) (not (100, {y_of_piece}))",
                    volume(&s)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{} of 24 paths lose their piece:\n{}", failures.len(), failures.join("\n"));
}

/// The words follow the line through undo and redo, through a save at the turned size, and through a
/// new pick made after the turn: a pick made of the piece while the line points left is that piece,
/// and an edit that changes nothing leaves it.
#[test]
fn a_chord_pick_that_followed_its_line_is_undone_redone_and_picked_again() {
    let mut s = chord_held_by_distances("level", "right");
    let drawn = volume(&s);
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "140 mm"}));
    assert!((volume(&s) - drawn).abs() < 5.0, "followed: {} against {drawn}", volume(&s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(result(&s, "E1"), (None, None), "undone");
    assert!((volume(&s) - drawn).abs() < 5.0, "undone: {}", volume(&s));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(result(&s, "E1").0, None, "redone");
    assert!((volume(&s) - drawn).abs() < 5.0, "redone: {}", volume(&s));
    reopened(&mut s);
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "60 mm"}));
    assert!((volume(&s) - drawn).abs() < 5.0, "back to the drawn size: {}", volume(&s));
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "140 mm"}));

    // The line points left now, and "right of it" is the cap: picked anew, it stays the cap.
    let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": "right"}]]});
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E2"}),
    );
    let cap = volume(&chord_held_by_distances("level", "left"));
    let both = volume(&s);
    assert!((both - drawn - cap).abs() < 5.0, "the new pick is the cap: {both}");
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "140 mm"}));
    assert!((volume(&s) - both).abs() < 1e-6, "unchanged by a no-op edit: {}", volume(&s));
}

/// A level chord that moves through the circle's middle and past it has not turned round, though the
/// centre is then on its other side: the pick keeps its words, on the diameter too.
#[test]
fn a_chord_that_moves_past_the_middle_without_turning_keeps_its_side() {
    for piece in ["right", "left"] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "B", "expression": "110 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
        run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
        run(&mut s, "sketch.line", json!({"points": [[60, 110], [140, 110]]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "distance_x", "value": "60 mm"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "distance_y", "value": "B"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.end"], "type": "distance_x", "value": "140 mm"}));
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "horizontal"}));
        run(&mut s, "sketch.finish", json!({}));
        let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": piece}]]});
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
        );
        for size in [100.0, 90.0, 110.0] {
            run(&mut s, "parameters.change", json!({"name": "B", "expression": format!("{size} mm")}));
            assert_eq!(result(&s, "E1"), (None, None), "{piece} {size}");
            let (_, y) = middle(&s);
            assert_eq!(y > size, piece == "left", "{piece} {size}: at y {y}");
        }
    }
}

/// A level diameter whose ends pass each other: the circle's centre lies on it and tells nothing,
/// and the picked half stays where it was.
#[test]
fn a_diameter_whose_ends_pass_each_other_keeps_its_half() {
    for piece in ["right", "left"] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "A", "expression": "60 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
        run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
        run(&mut s, "sketch.constraint.fix", json!({"entity": "c1", "fixed": true}));
        run(&mut s, "sketch.line", json!({"points": [[60, 100], [140, 100]]}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "distance_x", "value": "A"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "distance_y", "value": "100 mm"}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.end"], "type": "distance_x", "value": "200 mm - A"}));
        run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "horizontal"}));
        run(&mut s, "sketch.finish", json!({}));
        let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": piece}]]});
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
        );
        for size in ["140 mm", "60 mm", "140 mm"] {
            run(&mut s, "parameters.change", json!({"name": "A", "expression": size}));
            assert_eq!(result(&s, "E1"), (None, None), "{piece} {size}");
            let (_, y) = middle(&s);
            assert_eq!(y > 100.0, piece == "left", "{piece} {size}: at y {y}");
        }
    }
}

/// The chord plumb instead of level, the chord drawn as two lines in a row, and the circle drawn as
/// two arcs: the same piece is kept when the chord's ends pass each other. Two lines on one line,
/// or two arcs on one circle, have no side to save, so those shapes are picked by a point.
#[test]
fn a_sided_chord_pick_keeps_its_piece_plumb_or_drawn_in_two_parts() {
    let k = |name: &str| format!("sketch.constraint.{name}");
    for shape in ["plumb", "two lines", "two arcs"] {
        for piece in ["right", "left"] {
            let mut s = crate::session();
            run(&mut s, "parameters.add", json!({"name": "A", "expression": "60 mm"}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
            let mut pick = Vec::new();
            if shape == "two arcs" {
                for ends in [[[100, 130], [100, 70]], [[100, 70], [100, 130]]] {
                    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [100, 100], "start": ends[0], "end": ends[1]}));
                    let id = arc["curves"][0].as_str().unwrap().to_string();
                    run(&mut s, &k("fix"), json!({"entity": id, "fixed": true}));
                    pick.push(json!({"curve": id, "side": "left"}));
                }
            } else {
                run(&mut s, "sketch.circle.center", json!({"center": [100, 100], "radius": 30}));
                run(&mut s, &k("fix"), json!({"entity": "c1", "fixed": true}));
                pick.push(json!({"curve": "c1", "side": "inside"}));
            }
            let (across, along) = if shape == "plumb" { ("distance_x", "distance_y") } else { ("distance_y", "distance_x") };
            let off = if shape == "plumb" { "90 mm" } else { "110 mm" };
            let points = match shape {
                "plumb" => json!([[90, 60], [90, 140]]),
                "two lines" => json!([[60, 110], [100, 110], [140, 110]]),
                _ => json!([[60, 110], [140, 110]]),
            };
            run(&mut s, "sketch.line", json!({"points": points}));
            let mut ends = vec![("l1.start", "A"), ("l1.end", "200 mm - A")];
            let mut lines = vec!["l1"];
            if shape == "two lines" {
                ends = vec![("l1.start", "A"), ("l1.end", "100 mm"), ("l2.end", "200 mm - A")];
                lines.push("l2");
            }
            for (end, at) in ends {
                run(&mut s, "sketch.dimension", json!({"entities": ["origin", end], "type": along, "value": at}));
            }
            run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": across, "value": off}));
            for line in lines {
                let mode = if shape == "plumb" { "vertical" } else { "horizontal" };
                run(&mut s, &k("horizontal_vertical"), json!({"line": line, "mode": mode}));
                pick.push(json!({"curve": line, "side": piece}));
            }
            run(&mut s, "sketch.finish", json!({}));
            let pick = match (shape, piece) {
                ("plumb", _) => json!({"type": "sided_curves", "loops": [pick]}),
                (_, "right") => json!([{"point": [100, 80]}]),
                _ => json!([{"point": [100, 120]}]),
            };
            run(
                &mut s,
                "solid.extrude",
                json!({"sketch": "S1", "profiles": pick, "exact_regions": true, "distance": "10 mm", "operation": "new", "name": "E1"}),
            );
            let drawn = volume(&s);
            assert_eq!(drawn > 4500.0 * std::f64::consts::PI, piece == "right", "{shape} {piece}: drawn as {drawn}");
            for size in ["140", "60", "120", "140"] {
                run(&mut s, "parameters.change", json!({"name": "A", "expression": format!("{size} mm")}));
                if size != "120" {
                    assert_eq!(result(&s, "E1").0, None, "{shape} {piece} {size}");
                    assert!((volume(&s) - drawn).abs() < 5.0, "{shape} {piece} {size}: {} against {drawn}", volume(&s));
                }
            }
        }
    }
}

/// A design written by the build before this change, after the chord's ends had passed each other
/// and at the size where the line no longer cuts the circle (`profile_fallback_reversed_chord.json`:
/// `chord_held_by_distances("level", "right")` with A set to 120). Its words cannot tell whether the
/// pick was made before the turn or after it, so they are left alone: it opens and builds at each
/// size as that build built it. An edit that gives the same words leaves it that pick (as for any
/// older design's pick), so it still builds as before; after another piece is picked, the next
/// pick follows its line.
#[test]
fn a_design_saved_after_its_chord_turned_keeps_the_results_it_had() {
    let open = || {
        let saved = include_str!("profile_fallback_reversed_chord.json");
        crate::session_new(solidcraft_doc::Document::from_json(saved).expect("the older design opens"))
    };
    let (r, h, depth) = (30.0_f64, 10.0_f64, 10.0);
    let q = (r * r - h * h).sqrt();
    let cap = (r * r * (h / r).det_acos() - h * q) * depth;
    let disc = std::f64::consts::PI * r * r * depth;
    let s = open();
    assert_eq!(result(&s, "E1").0, None, "it opens with its body");
    assert!(result(&s, "E1").1.is_some(), "and the note it was saved with");
    assert!((volume(&s) - disc).abs() < 5.0, "the whole disc: {}", volume(&s));
    for (size, expected) in [("60 mm", disc - cap), ("140 mm", cap)] {
        let mut s = open();
        run(&mut s, "parameters.change", json!({"name": "A", "expression": size}));
        assert!((volume(&s) - expected).abs() < 5.0, "{size}: {} (before this change {expected})", volume(&s));
    }
    let picked_again = |sides: &[&str]| {
        let mut s = open();
        run(&mut s, "parameters.change", json!({"name": "A", "expression": "140 mm"}));
        for side in sides {
            let pick = json!({"type": "sided_curves", "loops": [[{"curve": "c1", "side": "inside"}, {"curve": "l1", "side": side}]]});
            run(&mut s, "timeline.edit", json!({"feature": "E1", "set": {"profiles": pick}}));
        }
        assert!((volume(&s) - cap).abs() < 5.0, "picked {sides:?} at 140 mm: {}", volume(&s));
        run(&mut s, "parameters.change", json!({"name": "A", "expression": "60 mm"}));
        volume(&s)
    };
    let same_words = picked_again(&["right"]);
    assert!((same_words - (disc - cap)).abs() < 5.0, "the same words are the same pick: {same_words}");
    let after_another = picked_again(&["left", "right"]);
    assert!((after_another - cap).abs() < 5.0, "picked anew, the piece is followed: {after_another}");
}
