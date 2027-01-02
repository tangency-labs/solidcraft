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

/// #8734: the same with another outline standing on the bottom side, which the pick lists once for
/// each of the three pieces the box parts it into. The pick was lost for that.
#[test]
fn an_extrude_beside_another_outline_survives_a_side_deleted_and_drawn_again() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [10, -5], [20, -5], [20, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"point": [10, 10]}], "name": "E1"}));
    assert_eq!(result(&s, "E1"), (None, None));
    assert!((volume(&s) - 8000.0).abs() < 1e-6, "{}", volume(&s));
    edit(&mut s, &[("sketch.delete", json!({"entities": ["l2"]})), ("sketch.line", json!({"points": [[40, 0], [40, 20]]}))]);
    assert_survives(&s, "E1", 8000.0, "`l2` no longer on it");
    assert!(result(&s, "E1").1.unwrap().contains("shares 3 of its 4 curves"));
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
/// the sketch has other regions. The extrude still builds the regions picked: the lens once (both
/// its halves were picked) and the two halves of the crescent, as an extrude made on the new
/// radius does (#22390). The points are saved as the sides of the curves each region lies on.
#[test]
fn twin_regions_picked_by_points_follow_a_change_of_the_regions() {
    let mut s = twin_regions("3.04 mm", &TWIN_PICKS);
    let saved = serde_json::to_value(&s.doc.find_feature("E").unwrap().kind).unwrap().to_string();
    assert!(saved.contains("\"sided_curves\""), "the picks are saved by the sides of their curves (#35324): {saved}");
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

/// #35324: two concentric circles, `c1` of diameter d + 2 and `c2` of diameter d + 6, and two rays
/// `l1`, `l2` from the centre 22.5° apart. The ring sector between the circles and the rays is
/// picked by a point at radius 6.5. Its twin (the rest of the ring) is bounded by the same four
/// curves, so the pick is saved by the side of each it lies on. As d grows past 11 mm `c1` passes
/// the picked point; the extrude still builds the ring sector, where it silently took the pie
/// sector inside `c1` that now lies under the point. The ring sector is 22.5/360 = 1/16 of the
/// ring between radii (d + 2)/2 and (d + 6)/2, extruded 16 mm:
/// 16 · π/16 · ((d + 6)² − (d + 2)²)/4 = π (2d + 8), so 81.68, 93.62, 94.88 and 103.67 mm³ for
/// d = 9, 10.9, 11.1 and 12.5.
#[test]
fn a_point_picked_twin_keeps_its_region_when_a_curve_moves_past_the_point() {
    let mut s = crate::session();
    let script = [
        ("parameters.add", json!({"name": "d", "expression": "9 mm"})),
        ("sketch.create", json!({"plane": "XY", "name": "S"})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 5.5})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 7.5})),
        ("sketch.line", json!({"points": [[0, 0], [15, 0]]})),
        ("sketch.line", json!({"points": [[0, 0], [13.8582, 5.74025]]})),
        ("sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": "d + 2 mm"})),
        ("sketch.dimension", json!({"entities": ["c2"], "type": "diameter", "value": "d + 6 mm"})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "S", "profiles": [{"point": [6.37, 1.29]}], "distance": 16, "name": "E", "operation": "new"})),
    ];
    for (id, params) in script {
        run(&mut s, id, params);
    }
    for d in [9.0, 10.9, 11.1, 12.5] {
        run(&mut s, "parameters.change", json!({"name": "d", "expression": format!("{d} mm")}));
        assert_eq!(result(&s, "E"), (None, None), "d = {d}");
        let expected = std::f64::consts::PI * (2.0 * d + 8.0);
        let built = volume(&s);
        assert!((built - expected).abs() < 0.05, "d = {d}: {built} mm³, the ring sector is {expected}");
    }
    let saved = serde_json::to_value(&s.doc.find_feature("E").unwrap().kind).unwrap().to_string();
    assert!(saved.contains("\"sided_curves\""), "saved by the sides of its curves: {saved}");
    assert_eq!(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), *s.doc, "the saved pick reopens");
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

/// #35262: an extrude stored with `whole_boundaries` keeps its body and emits a profile fallback
/// warning when a sketch edit adds a corner line and trims two sides of the loop, matching
/// `ProfileSel::Curves` instead of failing with "unknown complete source profile".
#[test]
fn whole_boundaries_extrude_follows_sketch_trim_with_warning() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Sketch1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 10, "name": "E1", "body_name": "A"}));
    run(
        &mut s,
        "timeline.edit",
        json!({
            "feature": "E1",
            "set": {
                "profiles": {
                    "type": "whole_boundaries",
                    "profiles": [{"outer": ["l1", "l2", "l3", "l4"], "holes": []}]
                }
            }
        }),
    );
    assert_eq!(result(&s, "E1"), (None, None));
    assert!((volume(&s) - 60_000.0).abs() < 1.0, "initial volume: {}", volume(&s));

    // Add diagonal corner line and trim the two corner stubs.
    run(&mut s, "sketch.edit", json!({"sketch": "Sketch1"}));
    run(&mut s, "sketch.line", json!({"points": [[70, 0], [100, 30]]}));
    run(&mut s, "sketch.trim", json!({"curve": "l1", "at": [90, 0]}));
    run(&mut s, "sketch.trim", json!({"curve": "l2", "at": [100, 10]}));
    run(&mut s, "sketch.finish", json!({}));

    let (error, warning) = result(&s, "E1");
    assert_eq!(error, None, "E1 must keep body A after sketch trim");
    let warning = warning.unwrap_or_default();
    assert!(warning.contains("shares 4 of its 4 curves"), "expected fallback warning: {warning}");
    // (100*60 - 0.5*30*30) * 10 = 55_500 mm^3
    assert!((volume(&s) - 55_500.0).abs() < 1.0, "trimmed volume: {}", volume(&s));
}

/// Replaces each value equal to `from` within `v`, and counts them.
fn rename(v: &mut Value, from: &Value, to: &Value) -> usize {
    if v == from {
        *v = to.clone();
        return 1;
    }
    match v {
        Value::Array(items) => items.iter_mut().map(|v| rename(v, from, to)).sum(),
        Value::Object(map) => map.values_mut().map(|v| rename(v, from, to)).sum(),
        _ => 0,
    }
}

/// #15629: a design saved by an older release names a projected face's outline by more curves than
/// the face gives now. The rectangle round the outline and the outline itself were both picked, so
/// the outline is one profile's hole and the other's boundary: both are found again, as the
/// projection's only loop with the curves that are left. With none left, the pick stays refused.
#[test]
fn whole_boundaries_follow_a_face_outline_projected_as_other_curves() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-10, -5, 0], "length": 20, "width": 10, "height": 5, "body_name": "A"}));
    let link = run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, 5]}, "name": "S2"}))["projected"].clone();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-15, -10], "p1": [15, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let sketch = s.doc.find_feature("S2").unwrap().id;
    let state = s.model.state();
    let profiles = &state.sketches.iter().find(|ss| ss.feature == sketch).unwrap().profiles;
    let inner: Vec<String> = {
        let mut ids: Vec<String> = profiles.iter().find(|p| p.hole_curves.is_empty()).unwrap().outer_curves.clone();
        ids.sort();
        ids
    };
    let mut outer = profiles.iter().find(|p| !p.hole_curves.is_empty()).unwrap().outer_curves.clone();
    outer.sort();
    let linked = s.doc.sketch(sketch).unwrap().curves.iter().filter(|c| c.link.as_deref() == link.as_str()).count();
    assert_eq!((inner.len(), outer.len(), linked), (4, 4, 4));
    let picks = |inner: &[String]| json!([{"outer": outer, "holes": [inner]}, {"outer": inner, "holes": []}]);
    run(&mut s, "solid.extrude", json!({"sketch": "S2", "distance": 3, "operation": "new_body", "name": "E2", "body_name": "B"}));
    run(&mut s, "timeline.edit", json!({"feature": "E2", "set": {"profiles": {"type": "whole_boundaries", "profiles": picks(&inner)}}}));
    assert_eq!(result(&s, "E2"), (None, None));
    // 20 x 10 x 5 and 30 x 20 x 3
    assert!((volume(&s) - 2800.0).abs() < 1e-3, "{}", volume(&s));

    let saved_with = |left: usize| {
        let mut names: Vec<String> = inner.iter().take(left).cloned().chain((90..95).map(|n| format!("s{n}"))).collect();
        names.sort();
        let mut design: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        assert_eq!(rename(&mut design, &json!(inner), &json!(names)), 2);
        crate::session_new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap())
    };
    for left in [1, 3] {
        let opened = saved_with(left);
        let (error, warning) = result(&opened, "E2");
        assert_eq!(error, None, "{left} left");
        let warning = warning.unwrap_or_default();
        assert!(warning.contains("draws a picked profile's outline with other curves now"), "{left} left: {warning}");
        assert!((volume(&opened) - 2800.0).abs() < 1e-3, "{left} left: {}", volume(&opened));
    }
    let (error, _) = result(&saved_with(0), "E2");
    assert!(error.unwrap_or_default().contains("complete source profile in S2"));
}

/// The area of the hole of [`plate`] (radius 4) on the plate's side of its right edge, when the
/// hole's centre is `h` inside that edge (negative: outside it).
fn hole_area_inside(h: f64) -> f64 {
    let r: f64 = 4.0;
    let h = h.clamp(-r, r);
    std::f64::consts::PI * r * r - (r * r * (h / r).det_acos() - h * (r * r - h * h).sqrt())
}

/// Places the centre of the circle `c1` at (`X`, 10), `X` = 30 mm as it was picked.
fn dimension_hole(s: &mut Session) {
    run(s, "parameters.change", json!({"name": "X", "expression": "30 mm"}));
    let from_origin = |axis: &str, value: &str| json!({"entities": ["origin", "c1.center"], "type": axis, "value": value});
    edit(s, &[("sketch.dimension", from_origin("distance_x", "X")), ("sketch.dimension", from_origin("distance_y", "10 mm"))]);
}

fn move_hole(s: &mut Session, x: f64) {
    run(s, "parameters.change", json!({"name": "X", "expression": format!("{x} mm")}));
}

fn reopen(s: &Session) -> Session {
    crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())
}

/// A hole of the picked region that a parameter moves over the outline's edge stays out, as a
/// notch (#40937): the region is not the whole plate.
#[test]
fn a_hole_moved_over_the_edge_stays_out_as_a_notch() {
    let mut s = plate();
    dimension_hole(&mut s);
    let saved = serde_json::to_value(&s.doc.find_feature("E1").unwrap().kind).unwrap().to_string();
    assert!(saved.contains(r#""holes":[[["c1"]]]"#), "{saved}");
    // The centre over the edge, on it, outside it, the whole hole outside, and back.
    for x in [38.0, 40.0, 42.0, 50.0, 30.0] {
        move_hole(&mut s, x);
        let expected = (800.0 - hole_area_inside(40.0 - x)) * 10.0;
        for session in [&s, &reopen(&s)] {
            if x == 50.0 || x == 30.0 {
                assert_eq!(result(session, "E1"), (None, None), "X = {x}");
                assert!((volume(session) - expected).abs() < 0.5, "X = {x}: {} (expected {expected})", volume(session));
            } else {
                let says = "using the 1 pieces inside it (islands inside it stay holes); the hole of `c1` stays out";
                assert_survives(session, "E1", expected, says);
            }
        }
    }
}

/// Of two holes, the one that crosses the edge stays out and the other stays a hole.
#[test]
fn a_hole_over_the_edge_leaves_the_other_hole_alone() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 10], "radius": 4}));
    run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"point": [20, 10]}], "name": "E1"}));
    dimension_hole(&mut s);
    move_hole(&mut s, 38.0);
    let expected = (800.0 - hole_area_inside(2.0) - std::f64::consts::PI * 9.0) * 10.0;
    assert_survives(&s, "E1", expected, "using the 1 pieces inside it (islands inside it stay holes); the hole of `c1` stays out");
}

/// A line drawn across the plate after the hole moved over the edge: both halves are taken, and
/// the hole still stays out.
#[test]
fn a_line_across_a_notched_plate_keeps_both_pieces_and_the_notch() {
    let mut s = plate();
    dimension_hole(&mut s);
    move_hole(&mut s, 38.0);
    edit(&mut s, &[("sketch.line", json!({"points": [[20, 0], [20, 20]]}))]);
    let expected = (800.0 - hole_area_inside(2.0)) * 10.0;
    assert_survives(&s, "E1", expected, "using the 2 pieces inside it (islands inside it stay holes); the hole of `c1` stays out");
}

/// A design saved without the picked holes builds as it did: the pieces inside the outline, the
/// hole's among them.
#[test]
fn a_pick_saved_without_its_holes_builds_as_before() {
    let mut s = plate();
    dimension_hole(&mut s);
    move_hole(&mut s, 38.0);
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = file["features"].as_array_mut().unwrap();
    let removed = features.iter_mut().filter_map(|f| f.get_mut("profiles")?.as_object_mut()?.remove("holes")).count();
    assert_eq!(removed, 1);
    let old = crate::session_new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
    assert_survives(&old, "E1", 8000.0, "using the 2 pieces inside it (islands inside it stay holes)");
    assert!(!result(&old, "E1").1.unwrap().contains("stays out"));
}

/// [`plate`]'s pick after its hole moved over the edge, with `change` made to its `holes` as saved.
fn with_saved_holes(s: &Session, change: impl FnOnce(&mut Value)) -> Session {
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = file["features"].as_array_mut().unwrap();
    change(features.iter_mut().find_map(|f| f.get_mut("profiles")?.get_mut("holes")).unwrap());
    crate::session_new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap())
}

/// A release before the picked holes keeps their list as it was when the pick is made again, so
/// it may have fewer entries than the pick has loops: the design opens and builds without it.
#[test]
fn a_hole_list_that_does_not_count_the_loops_is_left_unused() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 10], "radius": 4}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 30], "p1": [10, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    let picks = json!([{"point": [10, 10]}, {"point": [5, 35]}]);
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": picks, "name": "E1"}));
    dimension_hole(&mut s);
    move_hole(&mut s, 38.0);
    let expected = 9000.0 - hole_area_inside(2.0) * 10.0;
    assert!((volume(&s) - expected).abs() < 0.5, "{} (expected {expected})", volume(&s));
    let old = with_saved_holes(&s, |holes| {
        assert_eq!(holes.as_array().unwrap().len(), 2);
        holes.as_array_mut().unwrap().truncate(1);
    });
    let (error, warning) = result(&old, "E1");
    assert_eq!(error, None);
    assert!(!warning.unwrap_or_default().contains("stays out"));
    assert!((volume(&old) - 9000.0).abs() < 0.5, "{}", volume(&old));
}

/// A saved hole with a curve of the loop's own outline (`l2`) is from a list for other loops.
#[test]
fn a_saved_hole_on_the_loops_own_outline_is_left_unused() {
    let mut s = plate();
    dimension_hole(&mut s);
    move_hole(&mut s, 38.0);
    let stale = with_saved_holes(&s, |holes| *holes = json!([[["c1", "l2"]]]));
    assert_survives(&stale, "E1", 8000.0, "using the 2 pieces inside it (islands inside it stay holes)");
    assert!(!result(&stale, "E1").1.unwrap().contains("stays out"));
}

/// A hole made of two circles that overlap bounds three regions when picked, each with both
/// circles around it: all of them stay out when the two move over the edge together, and both
/// circles do when only one moves there and they no longer overlap.
#[test]
fn a_hole_of_two_overlapping_circles_stays_out_over_the_edge() {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({"name": "X", "expression": "30 mm"}));
    run(&mut s, "parameters.change", json!({"name": "X2", "expression": "30 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 7], "radius": 5}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 13], "radius": 5}));
    for (circle, x, y) in [("c1.center", "X", "7 mm"), ("c2.center", "X2", "13 mm")] {
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", circle], "type": "distance_x", "value": x}));
        run(&mut s, "sketch.dimension", json!({"entities": ["origin", circle], "type": "distance_y", "value": y}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "10 mm", "profiles": [{"point": [10, 10]}], "name": "E1"}));
    let saved = serde_json::to_value(&s.doc.find_feature("E1").unwrap().kind).unwrap().to_string();
    assert!(saved.contains(r#""holes":[[["c1","c2"]]]"#), "{saved}");
    move_hole(&mut s, 40.0);
    // The first circle alone on the edge: its half disc and the whole second disc are out.
    let apart = 800.0 - 37.5 * std::f64::consts::PI;
    let says = "using the 1 pieces inside it (islands inside it stay holes); the hole of `c1`, `c2` stays out";
    assert_survives(&s, "E1", apart * 10.0, says);
    run(&mut s, "parameters.change", json!({"name": "X2", "expression": "40 mm"}));
    // Both centres on the edge: half of both discs less their lens is on the plate. Two radius 5
    // discs 6 apart share 50 acos(0.6) - 24.
    let half = 25.0 * std::f64::consts::PI - (50.0 * 0.6f64.det_acos() - 24.0) / 2.0;
    assert_survives(&s, "E1", (800.0 - half) * 10.0, says);
}

/// A plate 40 x 20 x 5 mm (`l1`-`l4`), its near side 10 mm from the centre of the circle `c1`, whose
/// radius is the parameter `r`. The plate alone is picked while `r` is `picked`.
fn plate_beside_a_circle(picked: f64) -> Session {
    let mut s = crate::session();
    set_radius(&mut s, picked);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -10], "p1": [50, 10]}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": picked}));
    run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": "2 * r"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "5 mm", "profiles": [{"point": [30, 0]}], "name": "E1"}));
    s
}

fn set_radius(s: &mut Session, r: f64) {
    run(s, "parameters.change", json!({"name": "r", "expression": format!("{r} mm")}));
}

/// How much of the circle of [`plate_beside_a_circle`] lies on the plate, while it crosses only the
/// near side.
fn circle_on_plate(r: f64) -> f64 {
    if r <= 10.0 { 0.0 } else { r * r * (10.0 / r).det_acos() - 10.0 * (r * r - 100.0).sqrt() }
}

/// A circle beside the picked plate that a parameter makes grow into it cuts a notch, whatever the
/// way there (#41528): the plate used to stay full.
#[test]
fn a_circle_beside_the_plate_that_grows_into_it_cuts_a_notch() {
    let mut s = plate_beside_a_circle(8.0);
    let saved = serde_json::to_value(&s.doc.find_feature("E1").unwrap().kind).unwrap().to_string();
    assert!(saved.contains(r#""beside":[["c1"]]"#), "{saved}");
    for r in [12.0, 14.0, 8.0, 14.0] {
        set_radius(&mut s, r);
        let expected = (800.0 - circle_on_plate(r)) * 5.0;
        for session in [&s, &reopen(&s)] {
            if r == 8.0 {
                assert_eq!(result(session, "E1"), (None, None));
                assert!((volume(session) - expected).abs() < 0.5, "{}", volume(session));
            } else {
                assert_survives(
                    session,
                    "E1",
                    expected,
                    "using the 1 pieces inside it (islands inside it stay holes); what is inside `c1` stays out",
                );
            }
        }
        let built_there = plate_beside_a_circle(r);
        assert!((volume(&built_there) - expected).abs() < 0.5, "r = {r}: {}", volume(&built_there));
    }
    // The whole near side inside the circle: the disc's part between y = -10 and 10 is out.
    set_radius(&mut s, 20.0);
    let part = 10.0 * 300f64.sqrt() + 200.0 * std::f64::consts::FRAC_PI_3 - 200.0;
    assert_survives(&s, "E1", (800.0 - part) * 5.0, "what is inside `c1` stays out");
    // The whole plate inside the circle: its outline is whole again, and it is not dropped.
    set_radius(&mut s, 60.0);
    assert_eq!(result(&s, "E1"), (None, None));
    assert!((volume(&s) - 4000.0).abs() < 0.5, "{}", volume(&s));
}

/// A line drawn across the plate later was not beside it: both its pieces are taken, and the circle
/// still stays out.
#[test]
fn a_line_across_a_plate_beside_a_circle_keeps_both_pieces() {
    let mut s = plate_beside_a_circle(8.0);
    edit(&mut s, &[("sketch.line", json!({"points": [[30, -10], [30, 10]]}))]);
    assert_survives(&s, "E1", 4000.0, "using the 2 pieces inside it (islands inside it stay holes)");
    assert!(!result(&s, "E1").1.unwrap().contains("stays out"));
    set_radius(&mut s, 14.0);
    let expected = (800.0 - circle_on_plate(14.0)) * 5.0;
    assert_survives(&s, "E1", expected, "using the 2 pieces inside it (islands inside it stay holes); what is inside `c1` stays out");
}

/// A design saved without the outlines beside its pick builds as it did, the circle's piece included.
#[test]
fn a_pick_saved_without_the_outlines_beside_it_builds_as_before() {
    let mut s = plate_beside_a_circle(8.0);
    set_radius(&mut s, 14.0);
    let mut file: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = file["features"].as_array_mut().unwrap();
    let removed = features.iter_mut().filter_map(|f| f.get_mut("profiles")?.as_object_mut()?.remove("beside")).count();
    assert_eq!(removed, 1);
    let old = crate::session_new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap());
    assert_survives(&old, "E1", 4000.0, "using the 2 pieces inside it (islands inside it stay holes)");
    assert!(!result(&old, "E1").1.unwrap().contains("stays out"));
}

/// The plate and the circle both picked: what they share is still in the pick when the circle grows.
#[test]
fn a_circle_picked_with_the_plate_keeps_what_they_share() {
    for picks in [json!([{"point": [30, 0]}, {"point": [0, 0]}]), json!([["l1", "l2", "l3", "l4"], {"point": [0, 0]}])] {
        let mut s = crate::session();
        set_radius(&mut s, 8.0);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, -10], "p1": [50, 10]}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 8}));
        run(&mut s, "sketch.dimension", json!({"entities": ["c1"], "type": "diameter", "value": "2 * r"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": "5 mm", "profiles": picks, "name": "E1"}));
        set_radius(&mut s, 14.0);
        let expected = (800.0 + 196.0 * std::f64::consts::PI - circle_on_plate(14.0)) * 5.0;
        assert!((volume(&s) - expected).abs() < 1.0, "{picks}: {} (expected {expected})", volume(&s));
    }
}
